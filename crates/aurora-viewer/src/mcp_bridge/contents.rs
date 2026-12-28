//! An object's contents through MCP, every change read back from the
//! simulator: `object_contents` (every item with its four permission masks,
//! and the object's own properties), `task_item_permissions` (next owner),
//! `task_item_remove`, `task_item_add` (an agent-inventory item dropped in)
//! and `task_notecard_write` (a notecard from text).
//!
//! Each request first waits for a FRESH listing of the object's contents
//! (RequestTaskInventory, never a cached one: a stale cache is how a script
//! update once landed on the wrong item), acts, then asks for the listing
//! again until the change shows, or answers a timeout. Nothing answers
//! `ok: true` on a send alone.

use super::*;
use aurora_net::build::TaskItem;

/// How long a contents request may take, fetch and read-back together.
const DEADLINE: Duration = Duration::from_secs(15);
/// Between two listings asked while waiting for a change to show.
const RELIST_EVERY: Duration = Duration::from_millis(800);

/// An item of the object's contents, by id or exact name.
#[derive(Debug, Clone)]
pub(super) enum ItemRef {
    Id(Uuid),
    Name(String),
}

impl ItemRef {
    pub(super) fn from_args(item_id: Option<Uuid>, name: Option<String>) -> Result<Self, McpError> {
        match (item_id, name.filter(|n| !n.is_empty())) {
            (Some(id), _) => Ok(Self::Id(id)),
            (None, Some(n)) => Ok(Self::Name(n)),
            (None, None) => Err(McpError::InvalidParams("give `item_id` or the item's exact `name`".into())),
        }
    }

    fn find<'a>(&self, items: &'a [TaskItem]) -> Result<&'a TaskItem, McpError> {
        let items: Vec<&TaskItem> = items.iter().filter(|it| !it.is_folder).collect();
        match self {
            Self::Id(id) => items
                .into_iter()
                .find(|it| it.item_id == *id)
                .ok_or_else(|| McpError::InvalidParams(format!("no item {id} in this object"))),
            Self::Name(n) => {
                let found: Vec<&TaskItem> = items.into_iter().filter(|it| &it.name == n).collect();
                match found[..] {
                    [one] => Ok(one),
                    [] => Err(McpError::InvalidParams(format!("no item named '{n}' in this object"))),
                    _ => Err(McpError::InvalidParams(format!(
                        "{} items are named '{n}': give its item_id (object_contents lists them)",
                        found.len()
                    ))),
                }
            }
        }
    }
}

/// lsl_write_and_compile's arguments, carried out on a fresh listing.
#[derive(Debug, Clone)]
pub(super) struct ScriptWrite {
    pub script_item_id: Option<Uuid>,
    pub script_name: String,
    pub source_code: String,
    pub mono: bool,
    pub compile_target: Option<String>,
    pub running: bool,
    pub if_exists: Option<String>,
    pub experience_id: Option<String>,
}

#[derive(Debug, Clone)]
pub(super) enum ContentsOp {
    List,
    /// The listing is fresh: compile now (handle_mcp_lsl_write answers).
    Script(Box<ScriptWrite>),
    NextOwner {
        item: ItemRef,
        copy: Option<bool>,
        modify: Option<bool>,
        transfer: Option<bool>,
    },
    Remove {
        item: ItemRef,
    },
    Add {
        inventory_item: Uuid,
        running: bool,
        replace: bool,
    },
    Notecard {
        name: String,
        body: String,
        replace: bool,
    },
    /// "Copy to Inventory": the whole contents into a new folder.
    CopyToInventory,
    /// The object's own next-owner permissions.
    ObjectNextOwner {
        copy: Option<bool>,
        modify: Option<bool>,
        transfer: Option<bool>,
    },
}

/// What has to show in a later listing for the change to count as done.
enum Check {
    NextOwner {
        item_id: Uuid,
        mask: u32,
    },
    /// The object's own next-owner permissions (copy / modify / transfer).
    ObjectNextOwner {
        mask: u32,
    },
    /// A script just saved, listed under its exact name.
    Named {
        item_id: Uuid,
        name: String,
    },
    Gone {
        item_id: Uuid,
    },
    /// An item of this name that was not there before.
    Appeared {
        name: String,
        before: HashSet<Uuid>,
    },
}

enum Stage {
    /// Copy to Inventory sent: waiting for folder creation (or failure) and
    /// then for the resolved folder to hold every item.
    Copied {
        request_id: Uuid,
        resolved_folder: Option<Uuid>,
        error: Option<String>,
        names: Vec<String>,
        last_checked_gen: Option<u64>,
    },
    /// Waiting for a fresh listing before acting.
    Fetch { op: ContentsOp, asked: bool },
    /// Waiting for a listing that shows the change.
    Verify { check: Check, summary: Value, last_list: Instant },
    /// A notecard made in agent inventory first; correlated strictly by
    /// `request_id` via `NetEvent::InventoryContentSaved`, then dropped into
    /// the object (after the old one is removed, with `replace`).
    NotecardMade {
        request_id: Uuid,
        name: String,
        bytes: usize,
        replace: bool,
        created_item: Option<Uuid>,
        create_error: Option<String>,
    },
    /// The old item of that name is being removed before the new one goes in.
    RemoveThenAdd {
        old: Uuid,
        inventory_item: Uuid,
        running: bool,
        last_list: Instant,
        note: Value,
    },
}

pub(super) struct PendingContents {
    handle: aurora_net::RegionHandle,
    object_uuid: Uuid,
    local_id: u32,
    started: Instant,
    stage: Stage,
    reply_tx: oneshot::Sender<Result<ViewerResponse, McpError>>,
}

impl McpBridge {
    pub(crate) fn record_contents_copy_created(&mut self, request_id: Uuid, folder: Uuid) {
        let mut matched = false;
        for p in &mut self.pending_contents {
            if let Stage::Copied {
                request_id: id,
                resolved_folder,
                last_checked_gen,
                ..
            } = &mut p.stage
                && *id == request_id
            {
                *resolved_folder = Some(folder);
                *last_checked_gen = None;
                matched = true;
            }
        }
        let owned = self.mcp_owned_copy_requests.remove(&request_id);
        if !matched && owned {
            self.early_copied_folders.insert(request_id, Ok(folder));
        }
    }

    pub(crate) fn record_contents_copy_failed(&mut self, request_id: Uuid, reason: String) {
        for p in &mut self.pending_contents {
            if let Stage::Copied { request_id: id, error, .. } = &mut p.stage
                && *id == request_id
            {
                self.mcp_owned_copy_requests.remove(&request_id);
                *error = Some(reason);
                return;
            }
        }
        if self.mcp_owned_copy_requests.remove(&request_id) {
            self.early_copied_folders.insert(request_id, Err(reason));
        }
    }

    pub(crate) fn record_contents_notecard_saved(&mut self, request_id: Uuid, result: Result<Uuid, String>) -> bool {
        for p in &mut self.pending_contents {
            if let Stage::NotecardMade {
                request_id: rid,
                created_item,
                create_error,
                ..
            } = &mut p.stage
                && *rid == request_id
            {
                self.mcp_owned_notecard_requests.remove(&request_id);
                match result {
                    Ok(item_id) => *created_item = Some(item_id),
                    Err(err) => *create_error = Some(err),
                }
                return true;
            }
        }
        if self.mcp_owned_notecard_requests.remove(&request_id) {
            self.early_notecard_saves.insert(request_id, result);
            return true;
        }
        false
    }
}

fn masks(m: u32) -> Value {
    json!({
        "copy": (m & perm::COPY) != 0,
        "modify": (m & perm::MODIFY) != 0,
        "transfer": (m & perm::TRANSFER) != 0,
        "move": (m & perm::MOVE) != 0,
        "raw": m,
    })
}

fn type_name(asset_type: i8, inv_type: i8) -> &'static str {
    match (asset_type, inv_type) {
        (10, _) | (_, 10) => "script",
        (7, _) => "notecard",
        (6, _) | (_, 6) => "object",
        (20, _) => "animation",
        (21, _) => "gesture",
        (0, _) => "texture",
        (1, _) => "sound",
        (3, _) => "landmark",
        (13, _) | (5, _) => "wearable",
        (49, _) => "mesh",
        (56, _) => "settings",
        (57, _) => "material",
        _ => "other",
    }
}

impl App {
    /// Queue a contents request; `poll_mcp_contents` carries it out.
    pub(super) fn start_mcp_contents(
        &mut self,
        object_local_id: u32,
        op: ContentsOp,
        reply_tx: oneshot::Sender<Result<ViewerResponse, McpError>>,
    ) {
        let (idx, _) = match self.resolve_prim_by_local_id(object_local_id) {
            Ok(v) => v,
            Err(e) => {
                let _ = reply_tx.send(Err(e));
                return;
            }
        };
        let Some((handle, object_uuid)) = self.world.objects.get(idx).map(|o| (o.key.region, o.full_id)) else {
            let _ = reply_tx.send(Err(McpError::InvalidParams(format!(
                "prim with local_id {object_local_id} not found"
            ))));
            return;
        };
        // the object's own properties (owner, group, masks) come with it
        self.send(NetCommand::RequestObjectProperties {
            handle,
            object: object_uuid,
        });
        self.mcp_bridge.pending_contents.push_back(PendingContents {
            handle,
            object_uuid,
            local_id: object_local_id,
            started: Instant::now(),
            stage: Stage::Fetch { op, asked: false },
            reply_tx,
        });
    }

    fn relist(&mut self, object_uuid: Uuid) {
        if let Some(idx) = self.world.objects.index_of_uuid(&object_uuid) {
            self.build.request_contents(&self.world, idx, true);
            self.flush_build();
            if let Some(handle) = self.world.objects.get(idx).map(|o| o.key.region) {
                self.send(NetCommand::RequestObjectProperties {
                    handle,
                    object: object_uuid,
                });
            }
        }
    }

    /// A compiled script's answer, held until a fresh listing shows it under
    /// its exact name (the next tool may look for it by name at once).
    pub(super) fn verify_script_listed(
        &mut self,
        object_uuid: Uuid,
        local_id: u32,
        item_id: Uuid,
        name: String,
        summary: Value,
        reply_tx: oneshot::Sender<Result<ViewerResponse, McpError>>,
    ) {
        self.relist(object_uuid);
        let handle = self
            .world
            .objects
            .index_of_uuid(&object_uuid)
            .and_then(|idx| self.world.objects.get(idx))
            .map(|o| o.key.region)
            .or(self.world.main_region)
            .unwrap_or(0);
        self.mcp_bridge.pending_contents.push_back(PendingContents {
            handle,
            object_uuid,
            local_id,
            started: Instant::now(),
            stage: Stage::Verify {
                check: Check::Named { item_id, name },
                summary,
                last_list: Instant::now(),
            },
            reply_tx,
        });
    }

    fn listing(&self, object_uuid: Uuid) -> Option<&[TaskItem]> {
        self.build
            .contents
            .objects
            .get(&object_uuid)
            .filter(|inv| !inv.loading)
            .map(|inv| inv.items.as_slice())
    }

    pub(crate) fn mcp_on_contents_copy_created(&mut self, request_id: Uuid, folder: Uuid) {
        self.mcp_bridge.record_contents_copy_created(request_id, folder);
    }

    pub(crate) fn mcp_on_contents_copy_failed(&mut self, request_id: Uuid, reason: String) {
        self.mcp_bridge.record_contents_copy_failed(request_id, reason);
    }

    /// Correlates a `NetEvent::InventoryContentSaved` reply for a task notecard
    /// creation directly by its request id (never by scanning inventory by name).
    pub(crate) fn mcp_on_contents_notecard_saved(&mut self, request_id: Uuid, result: Result<Uuid, String>) -> bool {
        self.mcp_bridge.record_contents_notecard_saved(request_id, result)
    }

    /// Every frame: move each contents request on.
    pub(super) fn poll_mcp_contents(&mut self) {
        let now = Instant::now();
        let pending = std::mem::take(&mut self.mcp_bridge.pending_contents);
        for mut p in pending {
            // a box's whole contents may take a while (the window allows 60 s)
            let deadline = if matches!(p.stage, Stage::Copied { .. }) {
                Duration::from_secs(60)
            } else {
                DEADLINE
            };
            if now.duration_since(p.started) > deadline {
                match &p.stage {
                    Stage::Copied { request_id, .. } => {
                        self.mcp_bridge.mcp_owned_copy_requests.remove(request_id);
                        self.mcp_bridge.early_copied_folders.remove(request_id);
                    }
                    Stage::NotecardMade { request_id, .. } => {
                        self.mcp_bridge.mcp_owned_notecard_requests.remove(request_id);
                        self.mcp_bridge.early_notecard_saves.remove(request_id);
                    }
                    _ => {}
                }
                let what = match &p.stage {
                    Stage::Fetch { .. } => "the object's contents never arrived",
                    Stage::Copied { .. } => "the folder was made but not every item arrived in it",
                    Stage::Verify { .. } => "the change was sent but never showed in the object's contents",
                    Stage::NotecardMade { .. } => "the notecard was made but never appeared in inventory",
                    Stage::RemoveThenAdd { .. } => "the old item was never removed",
                };
                let _ = p
                    .reply_tx
                    .send(Err(McpError::Internal(format!("timed out: {what} (object {})", p.local_id))));
                continue;
            }
            match self.step_mcp_contents(&mut p, now) {
                Some(answer) => {
                    let _ = p.reply_tx.send(answer);
                }
                None => self.mcp_bridge.pending_contents.push_back(p),
            }
        }
    }

    /// One step of a request; Some(answer) when it is finished.
    fn step_mcp_contents(&mut self, p: &mut PendingContents, now: Instant) -> Option<Result<ViewerResponse, McpError>> {
        match &mut p.stage {
            Stage::Fetch { op, asked } => {
                if !*asked {
                    *asked = true;
                    // a fresh listing: force, whatever the cache holds
                    if let Some(inv) = self.build.contents.objects.get_mut(&p.object_uuid) {
                        inv.loading = false;
                        inv.requested = None;
                    }
                    self.relist(p.object_uuid);
                    return None;
                }
                let items = self.listing(p.object_uuid)?.to_vec();
                let op = op.clone();
                self.act(p, op, items, now)
            }
            Stage::Verify { check, summary, last_list } => {
                if let Some(items) = self.listing(p.object_uuid) {
                    let done = match check {
                        Check::NextOwner { item_id, mask } => items
                            .iter()
                            .find(|it| it.item_id == *item_id)
                            .map(|it| (it.next_owner_mask & (perm::COPY | perm::MODIFY | perm::TRANSFER)) == *mask),
                        Check::Gone { item_id } => Some(!items.iter().any(|it| it.item_id == *item_id)),
                        Check::ObjectNextOwner { mask } => self
                            .build
                            .props
                            .get(&p.object_uuid)
                            .map(|pr| (pr.next_owner_mask & (perm::COPY | perm::MODIFY | perm::TRANSFER)) == *mask),
                        // listed under its name AND the simulator has said whether it runs
                        Check::Named { item_id, name } => Some(
                            items.iter().any(|it| it.item_id == *item_id && &it.name == name)
                                && self.build.contents.running.contains_key(&(p.object_uuid, *item_id)),
                        ),
                        Check::Appeared { name, before } => Some(
                            items
                                .iter()
                                .any(|it| !it.is_folder && &it.name == name && !before.contains(&it.item_id)),
                        ),
                    };
                    if done == Some(true) {
                        let mut out = summary.clone();
                        if let Check::Appeared { name, before } = check
                            && let Some(new) = items.iter().find(|it| &it.name == name && !before.contains(&it.item_id))
                        {
                            out["item_id"] = json!(new.item_id.to_string());
                            out["type"] = json!(type_name(new.asset_type, new.inv_type));
                        }
                        if let Check::Named { item_id, .. } = check
                            && let Some((running, target)) = self.build.contents.running.get(&(p.object_uuid, *item_id)).copied()
                        {
                            // what the simulator says it is, not what was asked for
                            out["running"] = json!(running);
                            out["mono"] = json!(matches!(target, Some(aurora_net::scripts::CompileTarget::Mono)));
                            out["compile_target"] = json!(target.map(|t| match t {
                                aurora_net::scripts::CompileTarget::Lsl2 => "lsl2",
                                aurora_net::scripts::CompileTarget::Mono => "mono",
                                aurora_net::scripts::CompileTarget::Luau => "luau",
                                aurora_net::scripts::CompileTarget::LslLuau => "lsl_luau",
                            }));
                        }
                        out["ok"] = json!(true);
                        out["verified"] = json!(true);
                        return Some(Ok(ViewerResponse::Json(out)));
                    }
                }
                if now.duration_since(*last_list) >= RELIST_EVERY {
                    *last_list = now;
                    self.relist(p.object_uuid);
                }
                None
            }
            Stage::Copied {
                request_id: _,
                resolved_folder,
                error,
                names,
                last_checked_gen,
            } => {
                if let Some(reason) = error.take() {
                    return Some(Err(McpError::Internal(reason)));
                }
                let folder = (*resolved_folder)?;
                let inv = &self.world.inventory;
                if *last_checked_gen == Some(inv.generation) {
                    return None;
                }
                *last_checked_gen = Some(inv.generation);
                let arrived: Vec<&aurora_net::inventory::InvItem> = if let Some(f) = inv
                    .folders
                    .get(&folder)
                    .filter(|f| f.state == crate::world::inventory::FetchState::Fetched)
                {
                    f.items
                        .iter()
                        .filter_map(|id| inv.items.get(id))
                        .filter(|it| it.parent == folder)
                        .collect()
                } else {
                    inv.items.values().filter(|it| it.parent == folder).collect()
                };
                let mut expected_counts: HashMap<&str, usize> = HashMap::new();
                for n in names.iter() {
                    *expected_counts.entry(n.as_str()).or_default() += 1;
                }
                let mut observed_counts: HashMap<&str, usize> = HashMap::new();
                for it in &arrived {
                    *observed_counts.entry(it.name.as_str()).or_default() += 1;
                }
                if !expected_counts
                    .iter()
                    .all(|(name, &need)| observed_counts.get(name).copied().unwrap_or(0) >= need)
                {
                    return None;
                }
                let items: Vec<Value> = arrived
                    .iter()
                    .map(|it| json!({ "item_id": it.id.to_string(), "name": it.name, "asset_type": it.asset_type }))
                    .collect();
                Some(Ok(ViewerResponse::Json(json!({
                    "ok": true,
                    "verified": true,
                    "folder_id": folder.to_string(),
                    "folder_path": self.inventory_folder_path(folder),
                    "item_count": items.len(),
                    "items": items,
                }))))
            }
            Stage::NotecardMade {
                request_id: _,
                name,
                bytes,
                replace,
                created_item,
                create_error,
            } => {
                if let Some(err) = create_error.take() {
                    return Some(Err(McpError::Internal(format!("Failed to create notecard: {err}"))));
                }
                let made = (*created_item)?;
                let Some(items) = self.listing(p.object_uuid).map(<[TaskItem]>::to_vec) else {
                    if !self.build.contents.objects.get(&p.object_uuid).is_some_and(|inv| inv.loading) {
                        self.relist(p.object_uuid);
                    }
                    return None;
                };
                let (name, bytes, replace) = (name.clone(), *bytes, *replace);
                let note = json!({ "name": name, "bytes": bytes, "inventory_copy": made.to_string() });
                self.add_item(p, made, false, replace, items, note, now)
            }
            Stage::RemoveThenAdd {
                old,
                inventory_item,
                running,
                last_list,
                note,
            } => {
                if let Some(items) = self.listing(p.object_uuid)
                    && !items.iter().any(|it| it.item_id == *old)
                {
                    let (inv_item, running, note) = (*inventory_item, *running, note.clone());
                    let items = items.to_vec();
                    return self.add_item(p, inv_item, running, false, items, note, now);
                }
                if now.duration_since(*last_list) >= RELIST_EVERY {
                    *last_list = now;
                    self.relist(p.object_uuid);
                }
                None
            }
        }
    }

    fn act(
        &mut self,
        p: &mut PendingContents,
        op: ContentsOp,
        items: Vec<TaskItem>,
        now: Instant,
    ) -> Option<Result<ViewerResponse, McpError>> {
        let Some(idx) = self.world.objects.index_of_uuid(&p.object_uuid) else {
            return Some(Err(McpError::InvalidParams(format!("object {} is gone", p.local_id))));
        };
        match op {
            ContentsOp::List => Some(Ok(self.contents_json(p.local_id, p.object_uuid, &items))),
            ContentsOp::Script(w) => {
                // hand the answer over to the compile, which replies when the
                // simulator has saved (and compiled) the script
                let (spare, _) = oneshot::channel();
                let reply_tx = std::mem::replace(&mut p.reply_tx, spare);
                let w = *w;
                self.handle_mcp_lsl_write(
                    p.local_id,
                    Some((p.handle, p.object_uuid)),
                    w.script_item_id,
                    w.script_name,
                    w.source_code,
                    w.mono,
                    w.compile_target,
                    w.running,
                    w.if_exists,
                    w.experience_id,
                    reply_tx,
                );
                // finished here; the spare's answer goes nowhere
                Some(Ok(ViewerResponse::Json(json!({}))))
            }
            ContentsOp::NextOwner {
                item,
                copy,
                modify,
                transfer,
            } => {
                let it = match item.find(&items) {
                    Ok(it) => it.clone(),
                    Err(e) => return Some(Err(e)),
                };
                if it.owner_id != self.world.agent_id {
                    return Some(Err(McpError::PermissionDenied(format!("'{}' is not yours", it.name))));
                }
                if !crate::world::inventory::actions::can_set_task_next_owner(&it, self.world.agent_id) {
                    let owner_mask = crate::world::inventory::actions::task_agent_mask(&it, self.world.agent_id);
                    return Some(Err(McpError::PermissionDenied(format!(
                        "'{}' cannot have its next-owner permissions changed (owner: copy {}, modify {}, transfer {}); requires ownership and Transfer rights",
                        it.name,
                        (owner_mask & perm::COPY) != 0,
                        (owner_mask & perm::MODIFY) != 0,
                        (owner_mask & perm::TRANSFER) != 0
                    ))));
                }
                let next = match crate::world::inventory::actions::next_owner_mask_update(
                    it.next_owner_mask,
                    it.base_mask,
                    copy,
                    modify,
                    transfer,
                ) {
                    Ok(mask) => mask,
                    Err(reason) => return Some(Err(McpError::PermissionDenied(format!("{reason} on '{}'", it.name)))),
                };
                let mut updated = it.clone();
                updated.next_owner_mask = next;
                let (handle, local_id) = {
                    let o = self.world.objects.get(idx)?;
                    (o.key.region, o.key.local_id)
                };
                self.send(NetCommand::Build(BuildCmd::UpdateTaskInventory {
                    handle,
                    local_id,
                    item: Box::new(updated),
                }));
                self.flush_build();
                self.relist(p.object_uuid);
                p.stage = Stage::Verify {
                    check: Check::NextOwner {
                        item_id: it.item_id,
                        mask: next & (perm::COPY | perm::MODIFY | perm::TRANSFER),
                    },
                    summary: json!({
                        "item_id": it.item_id.to_string(),
                        "name": it.name,
                        "next_owner": masks(next),
                    }),
                    last_list: now,
                };
                None
            }
            ContentsOp::ObjectNextOwner { copy, modify, transfer } => {
                let Some(pr) = self.build.props.get(&p.object_uuid).cloned() else {
                    return None; // the properties are on their way
                };
                if pr.owner_id != self.world.agent_id {
                    return Some(Err(McpError::PermissionDenied("this object is not yours".into())));
                }
                if !crate::world::inventory::actions::can_set_object_next_owner(pr.owner_id, pr.owner_mask, self.world.agent_id) {
                    return Some(Err(McpError::PermissionDenied(
                        "this object cannot have its next-owner permissions changed; requires ownership and Transfer rights".into(),
                    )));
                }
                let next = match crate::world::inventory::actions::next_owner_mask_update(
                    pr.next_owner_mask,
                    pr.base_mask,
                    copy,
                    modify,
                    transfer,
                ) {
                    Ok(mask) => mask,
                    Err(reason) => return Some(Err(McpError::PermissionDenied(reason.to_owned()))),
                };
                let (handle, local_id) = {
                    let o = self.world.objects.get(idx)?;
                    (o.key.region, o.key.local_id)
                };
                for (bit, on) in [(perm::COPY, copy), (perm::MODIFY, modify), (perm::TRANSFER, transfer)] {
                    if let Some(on) = on {
                        self.send(NetCommand::Build(BuildCmd::SetPermissions {
                            handle,
                            local_ids: vec![local_id],
                            field: aurora_net::build::perm_field::NEXT_OWNER,
                            set: on,
                            mask: bit,
                        }));
                    }
                }
                self.flush_build();
                self.relist(p.object_uuid);
                p.stage = Stage::Verify {
                    check: Check::ObjectNextOwner {
                        mask: next & (perm::COPY | perm::MODIFY | perm::TRANSFER),
                    },
                    summary: json!({ "object": pr.name, "next_owner": masks(next) }),
                    last_list: now,
                };
                None
            }
            ContentsOp::CopyToInventory => {
                let items: Vec<TaskItem> = items.into_iter().filter(|it| !it.is_folder).collect();
                if items.is_empty() {
                    return Some(Err(McpError::InvalidParams("the object's contents are empty".into())));
                }
                let name = self
                    .build
                    .props
                    .get(&p.object_uuid)
                    .map(|pr| pr.name.clone())
                    .filter(|n| !n.is_empty())?; // its name is on its way
                let names: Vec<String> = items.iter().map(|it| it.name.clone()).collect();
                match self.mcp_copy_contents(p.object_uuid, name, items) {
                    Ok(request_id) => {
                        let (resolved_folder, error) = match self.mcp_bridge.early_copied_folders.remove(&request_id) {
                            Some(Ok(folder)) => (Some(folder), None),
                            Some(Err(err)) => (None, Some(err)),
                            None => (None, None),
                        };
                        p.stage = Stage::Copied {
                            request_id,
                            resolved_folder,
                            error,
                            names,
                            last_checked_gen: None,
                        };
                        None
                    }
                    Err(reason) => Some(Err(McpError::PermissionDenied(reason))),
                }
            }
            ContentsOp::Remove { item } => {
                let it = match item.find(&items) {
                    Ok(it) => it.clone(),
                    Err(e) => return Some(Err(e)),
                };
                self.build.remove_item(&self.world, idx, it.item_id);
                self.flush_build();
                self.relist(p.object_uuid);
                p.stage = Stage::Verify {
                    check: Check::Gone { item_id: it.item_id },
                    summary: json!({ "removed": it.name, "item_id": it.item_id.to_string() }),
                    last_list: now,
                };
                None
            }
            ContentsOp::Add {
                inventory_item,
                running,
                replace,
            } => self.add_item(p, inventory_item, running, replace, items, json!({}), now),
            ContentsOp::Notecard { name, body, replace } => {
                if !replace && items.iter().any(|it| it.name == name) {
                    return Some(Err(McpError::InvalidParams(format!(
                        "'{name}' is already in this object: pass replace: true to replace it"
                    ))));
                }
                let encoded = match aurora_net::inventory::notecard::Notecard::default().encode(&body) {
                    Ok(e) => e,
                    Err(e) => return Some(Err(McpError::InvalidParams(e))),
                };
                let parent = self
                    .world
                    .inventory
                    .folders
                    .values()
                    .find(|f| !f.library && f.info.type_default == 7)
                    .map_or(self.world.inventory.root, |f| f.info.id);
                let request_id = Uuid::new_v4();
                self.mcp_bridge.mcp_owned_notecard_requests.insert(request_id);
                self.send(NetCommand::CreateNotecardItem {
                    request: request_id,
                    parent,
                    name: name.clone(),
                    data: encoded.clone(),
                    permissions: None,
                });
                let (created_item, create_error) = match self.mcp_bridge.early_notecard_saves.remove(&request_id) {
                    Some(Ok(id)) => (Some(id), None),
                    Some(Err(err)) => (None, Some(err)),
                    None => (None, None),
                };
                p.stage = Stage::NotecardMade {
                    request_id,
                    name,
                    bytes: encoded.len(),
                    replace,
                    created_item,
                    create_error,
                };
                None
            }
        }
    }

    /// Drop an agent-inventory item into the object; with `replace`, the item
    /// of the same name already there is removed first (else the simulator
    /// would add "<name> 1" beside it).
    #[allow(clippy::too_many_arguments)]
    fn add_item(
        &mut self,
        p: &mut PendingContents,
        inventory_item: Uuid,
        running: bool,
        replace: bool,
        items: Vec<TaskItem>,
        note: Value,
        now: Instant,
    ) -> Option<Result<ViewerResponse, McpError>> {
        let Some(item) = self.world.inventory.items.get(&inventory_item).cloned() else {
            return Some(Err(McpError::InvalidParams(format!(
                "no item {inventory_item} in your inventory (inventory_search finds it)"
            ))));
        };
        let Some(idx) = self.world.objects.index_of_uuid(&p.object_uuid) else {
            return Some(Err(McpError::InvalidParams(format!("object {} is gone", p.local_id))));
        };
        if let Err(e) = self.check_object_modify_permission(idx) {
            return Some(Err(e));
        }
        // Validate every drop rule (RLVa, worn items, marketplace, attachments,
        // Modify/Transfer/Copy, accepts) BEFORE removing any existing item or dropping.
        let drops = match crate::build::contents_drop::plan(
            &self.world,
            &[inventory_item],
            idx,
            !running,
            crate::build::contents_drop::Target::Panel,
        ) {
            Ok(d) if !d.is_empty() => d,
            Ok(_) => {
                return Some(Err(McpError::InvalidParams(format!("'{}' cannot go into this object", item.name))));
            }
            Err(reason) => {
                return Some(Err(McpError::PermissionDenied(format!(
                    "'{}' cannot go into this object ({reason})",
                    item.name
                ))));
            }
        };
        let matches: Vec<&TaskItem> = items.iter().filter(|it| !it.is_folder && it.name == item.name).collect();
        if matches.len() > 1 {
            return Some(Err(McpError::InvalidParams(format!(
                "{} items named '{}' exist in this object: remove duplicates by item_id before replacing",
                matches.len(),
                item.name
            ))));
        }
        if let Some(old) = matches.first().copied() {
            if !replace {
                return Some(Err(McpError::InvalidParams(format!(
                    "'{}' is already in this object: pass replace: true to replace it",
                    item.name
                ))));
            }
            let old = old.item_id;
            self.build.remove_item(&self.world, idx, old);
            self.flush_build();
            self.relist(p.object_uuid);
            let mut note = note;
            note["replaced"] = json!(old.to_string());
            p.stage = Stage::RemoveThenAdd {
                old,
                inventory_item,
                running,
                last_list: now,
                note,
            };
            return None;
        }
        let before: HashSet<Uuid> = items.iter().map(|it| it.item_id).collect();
        self.build.drop_inventory(&mut self.world, idx, drops);
        self.flush_build();
        self.relist(p.object_uuid);
        let mut summary = note;
        summary["name"] = json!(item.name);
        summary["from_inventory_item"] = json!(inventory_item.to_string());
        p.stage = Stage::Verify {
            check: Check::Appeared { name: item.name, before },
            summary,
            last_list: now,
        };
        None
    }

    fn contents_json(&mut self, local_id: u32, object_uuid: Uuid, items: &[TaskItem]) -> ViewerResponse {
        let handle = self
            .world
            .objects
            .index_of_uuid(&object_uuid)
            .and_then(|i| self.world.objects.get(i))
            .map(|o| o.key.region);
        let list: Vec<Value> = items
            .iter()
            .filter(|it| !it.is_folder)
            .map(|it| {
                let kind = type_name(it.asset_type, it.inv_type);
                let mut v = json!({
                    "item_id": it.item_id.to_string(),
                    "name": it.name,
                    "type": kind,
                    "description": it.description,
                    // nil when the listing does not say (shown as null, never as a creator)
                    "creator_id": (!it.creator_id.is_nil()).then(|| it.creator_id.to_string()),
                    "owner_id": it.owner_id.to_string(),
                    "base": masks(it.base_mask),
                    "owner": masks(it.owner_mask),
                    "group": masks(it.group_mask),
                    "everyone": masks(it.everyone_mask),
                    "next_owner": masks(it.next_owner_mask),
                });
                if kind == "script" {
                    // the simulator's own answer (GetScriptRunning), or null
                    // while it has not come: never a guess
                    match self.build.contents.running.get(&(object_uuid, it.item_id)) {
                        Some((running, _)) => v["running"] = json!(running),
                        None => v["running"] = Value::Null,
                    }
                }
                v
            })
            .collect();
        let unknown_running = list.iter().filter(|v| v.get("running").is_some_and(Value::is_null)).count();
        if unknown_running > 0
            && let Some(handle) = handle
        {
            // ask about the ones not answered yet (the listing asks for 64 at most)
            let missing: Vec<Uuid> = items
                .iter()
                .filter(|it| it.asset_type == 10 && !self.build.contents.running.contains_key(&(object_uuid, it.item_id)))
                .map(|it| it.item_id)
                .collect();
            for item_id in missing {
                self.send(NetCommand::Build(BuildCmd::GetScriptRunning {
                    handle,
                    object_id: object_uuid,
                    item_id,
                }));
            }
        }
        let props = self.build.props.get(&object_uuid);
        ViewerResponse::Json(json!({
            "ok": true,
            "object_local_id": local_id,
            "object_id": object_uuid.to_string(),
            "object": props.map(|p| json!({
                "name": p.name,
                "description": p.description,
                "owner_id": p.owner_id.to_string(),
                // the family properties carry no creator: null rather than a nil key
                "creator_id": (p.full && !p.creator_id.is_nil()).then(|| p.creator_id.to_string()),
                "group_id": p.group_id.to_string(),
                "last_owner_id": p.last_owner_id.to_string(),
                "base": masks(p.base_mask),
                "owner": masks(p.owner_mask),
                "group": masks(p.group_mask),
                "everyone": masks(p.everyone_mask),
                "next_owner": masks(p.next_owner_mask),
                "inventory_serial": p.inventory_serial,
            })),
            "item_count": list.len(),
            "items": list,
            "running_unknown": unknown_running,
            "note": if unknown_running > 0 {
                "running is null where the simulator has not answered yet: call again in a moment"
            } else {
                ""
            },
        }))
    }
}

//! Demo mode: what a simulator answers to the build tools, so that every
//! tab of the build floater can be tried offline (properties of selected
//! objects, contents, land impact, weights, physics data, parcel).

use crate::world::World;
use aurora_llsd::{Llsd, llsd_map};
use aurora_net::NetEvent;
use aurora_net::build::{BuildCmd, ObjectProps, PhysicsParams, TaskItem, perm, perm_field};
use std::collections::{HashMap, HashSet, VecDeque};
use std::time::{Duration, Instant};
use uuid::Uuid;

/// Creator of the demo objects (a demo resident).
const DEMO_CREATOR: Uuid = Uuid::from_u128(0xA0E0_A6E1_0000_0000_0000_0000_0000_0002);
const PERM_ALL: u32 = 0x7fff_ffff;

#[derive(Default)]
pub struct DemoSim {
    props: HashMap<Uuid, ObjectProps>,
    contents: HashMap<Uuid, (i16, Vec<TaskItem>)>,
    running: HashMap<(Uuid, Uuid), (bool, aurora_net::scripts::CompileTarget)>,
    pending_running: HashMap<(Uuid, Uuid), bool>,
    physics: HashMap<Uuid, PhysicsParams>,
    /// The reports of transform edits held for a round trip
    /// (`AURORA_DEMO_BUILD_ECHO`), with when they arrive.
    late_echoes: VecDeque<(Instant, NetEvent)>,
    /// The simulator's undo history of the edited objects (Ctrl+Z /
    /// Ctrl+Y): their placements before each edit, and those undone.
    /// Transform snapshots this rather than `world.objects`, which already
    /// hold the viewer's local echo of the same edit.
    history: HashMap<Uuid, History>,
    /// The inventory folder each object rezzed from inventory came from,
    /// sent back in its ObjectProperties (FolderID) as a simulator does.
    rezzed_from: HashMap<Uuid, Uuid>,
    /// The inventory item each object rezzed from inventory came from,
    /// sent back in its ObjectProperties (ItemID) as a simulator does.
    rezzed_item: HashMap<Uuid, Uuid>,
    /// The object each object rezzed from an object's contents came from,
    /// sent back in its ObjectProperties (FromTaskID).
    rezzed_from_task: HashMap<Uuid, Uuid>,
    /// Groups supplied by creation requests, including an explicitly empty group.
    rezzed_groups: HashMap<Uuid, Uuid>,
    /// Prims made with the Create tool (ObjectAdd): our own work, so their
    /// creator and last owner are us, as on a grid.
    created: HashSet<Uuid>,
    /// What an object item holds (`AURORA_DEMO_DEEP_PERMS`), by item id: a
    /// rez from contents gets it, a save back keeps the copy's contents.
    stored: HashMap<Uuid, Vec<TaskItem>>,
    /// What the child prims of a stored object item hold, in link order.
    stored_links: HashMap<Uuid, Vec<Vec<TaskItem>>>,
    /// The item each object rezzed from a stored item came from.
    stored_copies: HashMap<Uuid, Uuid>,
    /// The child prims of such a copy.
    copy_children: HashMap<Uuid, Vec<Uuid>>,
    /// The parts rezzed together from a coalesced item, by part.
    copy_parts: HashMap<Uuid, Vec<Uuid>>,
    /// What each part of a stored coalesced item holds (several objects
    /// saved as one), in order.
    stored_group: HashMap<Uuid, Vec<Vec<TaskItem>>>,
    /// `AURORA_DEMO_DEEP_PERMS=run-replace` / `run-refuse`, or set by a test.
    pub(crate) deep_in_place: bool,
    pub(crate) deep_refuse: bool,
    /// A coalesced item saved back as a single object (its first part).
    pub(crate) deep_split: bool,
}

/// An object's position, rotation and scale.
type Placement = (glam::Vec3, glam::Quat, glam::Vec3);

/// Updates of one object closer than this are one edit (a drag sends one
/// a frame), as a simulator keeps one undo step for a drag.
const EDIT_GAP: Duration = Duration::from_millis(400);

/// Restating live numbers after a local echo is not a new edit: float noise
/// from the Object tab must not push another undo step of the same pose.
fn same_placement(a: Placement, b: Placement) -> bool {
    super::same_pose(a, b)
}

#[derive(Default)]
struct History {
    undo: Vec<Placement>,
    redo: Vec<Placement>,
    last: Option<Instant>,
    /// Where the simulator holds the object. The viewer moves an object
    /// before it sends the edit, so the world's placement is already the
    /// new one when the edit arrives: noted on ObjectSelect, then kept here.
    placed: Option<Placement>,
}

/// `AURORA_DEMO_BUILD_ECHO=<ms>`: the demo answers a transform edit that
/// long after it was sent, like a simulator a round trip away (issue #1193).
fn echo_delay() -> Option<Duration> {
    static DELAY: std::sync::OnceLock<Option<Duration>> = std::sync::OnceLock::new();
    *DELAY.get_or_init(|| {
        std::env::var("AURORA_DEMO_BUILD_ECHO")
            .ok()
            .and_then(|ms| ms.trim().parse::<u64>().ok())
            .filter(|&ms| ms > 0)
            .map(Duration::from_millis)
    })
}

/// `AURORA_DEMO_CONTENTS_ITEMS=<n>`: `n` items in the demo object's
/// contents instead of the four reference ones, to profile the list at scale.
/// Names carry numbers (natural order); a few lose Copy or Transfer.
fn contents_many() -> Option<usize> {
    std::env::var("AURORA_DEMO_CONTENTS_ITEMS")
        .ok()
        .and_then(|v| v.trim().parse::<usize>().ok())
        .filter(|n| *n > 0)
}

fn demo_contents_many(object: Uuid, n: usize) -> Vec<TaskItem> {
    const KINDS: [(i8, i8, &str); 4] = [(0, 0, "Texture"), (6, 6, "Object"), (7, 7, "Note card"), (10, 10, "Script")];
    (0..n)
        .map(|k| {
            let (asset_type, inv_type, kind) = KINDS[k % KINDS.len()];
            let mut item = demo_item(object, 1_000_000 + k as u128, &format!("{kind} {k}"), asset_type, inv_type);
            match k % 10 {
                3 => item.owner_mask &= !perm::COPY,
                7 => item.owner_mask &= !perm::TRANSFER,
                _ => {}
            }
            item
        })
        .collect()
}

/// The owner a simulator reports for the object `id`: its own when the
/// update names one, else an attachment's wearer (a linked prim of it hangs
/// from its root, which hangs from the avatar), else us.
fn owner_of(world: &World, id: Uuid) -> Uuid {
    world
        .objects
        .index_of_uuid(&id)
        .and_then(|i| {
            let o = world.objects.get(i)?;
            Some(o.owner_id).filter(|owner| !owner.is_nil()).or_else(|| {
                let root = world.objects.get(super::root_of(world, i))?;
                let parent = world.objects.get(world.objects.parent_of(root)?)?;
                parent.is_avatar().then_some(parent.full_id)
            })
        })
        .unwrap_or(crate::demo::DEMO_AGENT)
}

fn demo_item(object: Uuid, n: u128, name: &str, asset_type: i8, inv_type: i8) -> TaskItem {
    TaskItem {
        item_id: Uuid::from_u128(object.as_u128() ^ (0x17E0 << 64) ^ n),
        parent_id: object,
        creator_id: DEMO_CREATOR,
        owner_id: crate::demo::DEMO_AGENT,
        last_owner_id: DEMO_CREATOR,
        base_mask: PERM_ALL,
        owner_mask: PERM_ALL
            & if object == super::replace::demo::id(super::replace::demo::TARGET) {
                u32::MAX
            } else {
                match n {
                    2 => !perm::MODIFY,
                    3 => !perm::COPY,
                    _ => u32::MAX,
                }
            },
        next_owner_mask: perm::MOVE | perm::TRANSFER,
        asset_id: Uuid::from_u128(n),
        asset_type,
        inv_type,
        sale_price: 10,
        name: name.into(),
        description: String::new(),
        creation_date: 1_700_000_000,
        ..Default::default()
    }
}

/// The demo region makes new contents items like a Second Life region
/// (CreateTaskInventoryItem); `AURORA_DEMO_CONTENTS_CAP=0` withdraws the
/// capability, for the RezScript fallback and a disabled "New notecard".
pub fn caps() -> Vec<(String, String)> {
    if std::env::var("AURORA_DEMO_CONTENTS_CAP").is_ok_and(|v| v.trim() == "0") {
        return Vec::new();
    }
    vec![(
        super::contents::CREATE_TASK_ITEM_CAP.to_owned(),
        "demo://create-task-item".to_owned(),
    )]
}

fn script_copy_demo() -> bool {
    std::env::var("AURORA_DEMO_REPLACE_PRIM").is_ok_and(|mode| mode == "script")
}

impl DemoSim {
    /// Ends every object's current edit, as if `EDIT_GAP` had passed: the
    /// next update starts a new undo step (tests, without a sleep).
    #[cfg(test)]
    pub(crate) fn end_edits(&mut self) {
        for h in self.history.values_mut() {
            h.last = None;
        }
    }

    pub fn save_script(
        &mut self,
        target: aurora_net::scripts::ScriptTarget,
        asset: Uuid,
        running: bool,
        compile: aurora_net::scripts::CompileTarget,
    ) {
        if let Some(entry) = self.contents.get_mut(&target.object)
            && let Some(item) = entry.1.iter_mut().find(|i| i.item_id == target.item)
        {
            item.asset_id = asset;
            entry.0 = entry.0.wrapping_add(1);
        }
        self.running.insert((target.object, target.item), (running, compile));
    }
    fn props_of(&mut self, world: &World, id: Uuid) -> &mut ObjectProps {
        let folder_id = self.rezzed_from.get(&id).copied().unwrap_or_default();
        let item_id = self.rezzed_item.get(&id).copied().unwrap_or_default();
        let from_task_id = self.rezzed_from_task.get(&id).copied().unwrap_or_default();
        let group = self.rezzed_groups.get(&id).copied();
        let created = self.created.contains(&id);
        self.props.entry(id).or_insert_with(|| {
            let name = world
                .objects
                .index_of_uuid(&id)
                .and_then(|i| world.objects.get(i))
                .map(|o| {
                    if o.text.is_empty() {
                        aurora_i18n::tr!("common-object-2", value0 = format!("{}", o.key.local_id))
                    } else {
                        o.text.lines().next().unwrap_or("").to_owned()
                    }
                })
                .unwrap_or_else(|| aurora_i18n::tr!("common-object").into());
            let local_id = world
                .objects
                .index_of_uuid(&id)
                .and_then(|i| world.objects.get(i))
                .map(|o| o.key.local_id);
            let (touch_name, sit_name) = local_id.and_then(crate::demo::object_menu::texts).unwrap_or_default();
            let owner_id = owner_of(world, id);
            // the lamp of AURORA_DEMO_OBJECT_EXPORT: mostly our own work
            let creator_id = if created {
                crate::demo::DEMO_AGENT
            } else {
                local_id.and_then(crate::demo::object_export::creator).unwrap_or(DEMO_CREATOR)
            };
            // Violet Wolf's outfit of AURORA_DEMO_INSPECT: named and credited
            let outfit = local_id.and_then(crate::demo::inspect::props);
            let creator_id = outfit.map_or(creator_id, |o| o.2);
            let name = outfit.map_or(name, |o| o.0.to_owned());
            // the market of AURORA_DEMO_AREA_SEARCH: several owners and creators
            let market = local_id.and_then(crate::demo::market::props);
            let (name, owner_id, creator_id, group) = match market {
                Some((name, _, creator, Some(group))) => (name, group, creator, Some(group)),
                Some((name, owner, creator, None)) => (name, owner, creator, group),
                None => (name, owner_id, creator_id, group),
            };
            let description = outfit.map_or_else(String::new, |o| o.1.to_owned());
            ObjectProps {
                object_id: id,
                full: true,
                creator_id,
                owner_id,
                group_id: group.unwrap_or_else(|| {
                    if owner_id == crate::demo::DEMO_AGENT {
                        crate::demo::DEMO_GROUP1
                    } else {
                        Uuid::nil()
                    }
                }),
                last_owner_id: if created { owner_id } else { DEMO_CREATOR },
                creation_date: 1_700_000_000_000_000,
                base_mask: PERM_ALL,
                owner_mask: PERM_ALL,
                group_mask: 0,
                everyone_mask: 0,
                next_owner_mask: perm::MOVE | perm::TRANSFER | perm::COPY | perm::MODIFY,
                sale_type: crate::demo::action_sale_type(id),
                sale_price: 10,
                category: 0,
                inventory_serial: 1,
                item_id,
                folder_id,
                from_task_id,
                name,
                description,
                touch_name: touch_name.into(),
                sit_name: sit_name.into(),
            }
        })
    }

    /// Contents listed by another demo (`demo.rs`'s click-action cubes):
    /// MoveTaskInventory then finds their items.
    pub fn adopt_contents(&mut self, id: Uuid, items: &[TaskItem]) {
        self.contents.entry(id).or_insert_with(|| (1, items.to_vec()));
    }

    fn contents_of(&mut self, id: Uuid) -> &mut (i16, Vec<TaskItem>) {
        if id == super::deep_perms::demo::id(super::deep_perms::demo::CHEST) && !self.contents.contains_key(&id) {
            let (items, stored, links, groups) = super::deep_perms::demo::contents(id);
            self.stored.extend(stored);
            self.stored_links.extend(links);
            self.stored_group.extend(groups);
            self.contents.insert(id, (1, items));
        }
        if id == super::replace::demo::id(super::replace::demo::SOURCE) {
            return self.contents.entry(id).or_insert((1, Vec::new()));
        }
        self.contents.entry(id).or_insert_with(|| {
            if script_copy_demo()
                && (super::replace::demo::id(super::replace::demo::ROOT)..=super::replace::demo::id(super::replace::demo::ROOT + 14))
                    .contains(&id)
            {
                return (
                    1,
                    if id == super::replace::demo::id(super::replace::demo::TARGET) {
                        vec![demo_item(id, 1, aurora_i18n::tr!("build-demo-sim-door-script"), 10, 10)]
                    } else {
                        Vec::new()
                    },
                );
            }
            // A large listing for the Contents list's profiling scenario.
            if let Some(n) = contents_many() {
                return (1, demo_contents_many(id, n));
            }
            let mut items = vec![
                demo_item(id, 1, aurora_i18n::tr!("build-demo-sim-door-script"), 10, 10),
                demo_item(id, 2, aurora_i18n::tr!("build-demo-sim-instructions"), 7, 7),
                demo_item(id, 3, aurora_i18n::tr!("build-demo-sim-light-wood"), 0, 0),
                // an object to drag out onto the land (rez from contents)
                demo_item(id, 4, aurora_i18n::tr!("build-demo-sim-chair"), 6, 6),
            ];
            if std::env::var("AURORA_DEMO_BUILD").is_ok_and(|v| v.starts_with("contents-move-plain,")) {
                items.retain(|i| i.asset_type != 10);
            }
            // a second no-copy item, for the shared move warning
            if std::env::var("AURORA_DEMO_BUILD").is_ok_and(|v| v.starts_with("contents-move-many,")) {
                items[1].owner_mask &= !perm::COPY;
            }
            (1, items)
        })
    }

    fn uuids(world: &World, handle: u64, ids: &[u32]) -> Vec<Uuid> {
        ids.iter()
            .filter_map(|&l| {
                world
                    .objects
                    .index_of(&crate::world::objects::ObjKey {
                        region: handle,
                        local_id: l,
                    })
                    .and_then(|i| world.objects.get(i))
                    .map(|o| o.full_id)
            })
            .collect()
    }

    fn reply_props(&mut self, world: &World, ids: &[Uuid]) -> Vec<NetEvent> {
        let list: Vec<ObjectProps> = ids.iter().map(|id| self.props_of(world, *id).clone()).collect();
        if list.is_empty() {
            Vec::new()
        } else {
            vec![NetEvent::ObjectProperties(list)]
        }
    }

    fn object_updates(&mut self, handle: u64, objects: Vec<aurora_net::objects::ObjectUpdate>) -> NetEvent {
        NetEvent::ObjectUpdates { handle, objects }
    }

    /// Events a simulator would send back for a build command.
    /// The held reports whose round trip is over at `now`, in order.
    pub fn arrived(&mut self, now: Instant) -> Vec<NetEvent> {
        let mut out = Vec::new();
        while self.late_echoes.front().is_some_and(|(at, _)| *at <= now) {
            if let Some((_, ev)) = self.late_echoes.pop_front() {
                out.push(ev);
            }
        }
        out
    }

    pub fn reply(&mut self, world: &World, c: &BuildCmd) -> Vec<NetEvent> {
        match c {
            BuildCmd::Add(p) => {
                let object = crate::demo::build_rez(p);
                self.rezzed_groups.insert(object.full_id, p.group_id);
                self.created.insert(object.full_id);
                vec![NetEvent::ObjectUpdates {
                    handle: p.handle,
                    objects: vec![object],
                }]
            }

            BuildCmd::DeRez {
                handle,
                local_ids,
                destination,
                ..
            } if *destination == aurora_net::build::derez::TRASH || *destination == aurora_net::build::derez::RETURN_TO_OWNER => {
                vec![NetEvent::ObjectsKilled {
                    handle: *handle,
                    local_ids: local_ids.clone(),
                }]
            }
            // Take / Take Copy: one object item per DeRez in the folder asked
            // for, coalesced when it holds several objects, as the simulator
            // does (take separate sends one DeRez per object); a take leaves
            // the world.
            BuildCmd::DeRez {
                handle,
                local_ids,
                destination,
                destination_id,
                ..
            } if *destination == aurora_net::build::derez::TAKE_INTO_AGENT_INVENTORY
                || *destination == aurora_net::build::derez::ACQUIRE_TO_AGENT_INVENTORY =>
            {
                let ids = Self::uuids(world, *handle, local_ids);
                let items = ids
                    .first()
                    .map(|id| aurora_net::inventory::InvItem {
                        id: Uuid::new_v4(),
                        parent: *destination_id,
                        name: self.props_of(world, *id).name.clone(),
                        asset_type: 6,
                        inv_type: 6,
                        flags: if ids.len() > 1 {
                            crate::ui::inventory::OBJECT_HAS_MULTIPLE_ITEMS
                        } else {
                            0
                        },
                        owner: world.agent_id,
                        base_mask: PERM_ALL,
                        owner_mask: PERM_ALL,
                        ..Default::default()
                    })
                    .into_iter()
                    .collect();
                let mut events = vec![NetEvent::InventoryUpdated {
                    bulk: false,
                    folders: Vec::new(),
                    items,
                }];
                if *destination == aurora_net::build::derez::TAKE_INTO_AGENT_INVENTORY {
                    events.push(NetEvent::ObjectsKilled {
                        handle: *handle,
                        local_ids: local_ids.clone(),
                    });
                }
                events
            }
            // Save back to object contents: a copy of the object, as an
            // object item of the destination's contents, which the
            // simulator lists again; the object stays in the world.
            BuildCmd::DeRez {
                handle,
                local_ids,
                destination,
                destination_id,
                ..
            } if *destination == aurora_net::build::derez::SAVE_INTO_TASK_INVENTORY => {
                let ids = Self::uuids(world, *handle, local_ids);
                let Some(id) = ids.first().copied() else {
                    return Vec::new();
                };
                if let Some(events) = self.save_stored(world, &ids, *destination_id) {
                    return events;
                }
                let name = self.props_of(world, id).name.clone();
                let entry = self.contents_of(*destination_id);
                entry.0 = entry.0.wrapping_add(1);
                entry.1.push(TaskItem {
                    item_id: Uuid::new_v4(),
                    parent_id: *destination_id,
                    creator_id: DEMO_CREATOR,
                    owner_id: crate::demo::DEMO_AGENT,
                    last_owner_id: DEMO_CREATOR,
                    base_mask: PERM_ALL,
                    owner_mask: PERM_ALL,
                    next_owner_mask: perm::MOVE | perm::TRANSFER,
                    asset_type: 6,
                    inv_type: 6,
                    name,
                    creation_date: 1_700_000_000,
                    ..Default::default()
                });
                let (serial, items) = entry.clone();
                vec![NetEvent::TaskInventory {
                    object: *destination_id,
                    serial: Some(serial),
                    result: Ok(items),
                }]
            }
            // ObjectDuplicate (Ctrl+D, a shift-drag): a copy of each root
            // with its child prims, new ids, at the simulator's placement of
            // the original plus the offset; the viewer has moved the
            // original already when a shift-drag sends it (#5499).
            BuildCmd::Duplicate {
                handle,
                local_ids,
                offset,
                flags,
                ..
            } => {
                // FLAGS_CREATE_SELECTED comes with the copy only when the
                // viewer asks for it (Ctrl+D), never from the original: a
                // shift-drag's copy arrives unselected
                let selected = crate::build::FLAGS_CREATE_SELECTED;
                let mut objects = Vec::new();
                for &local_id in local_ids {
                    let key = crate::world::objects::ObjKey { region: *handle, local_id };
                    let Some(root) = world.objects.index_of(&key).and_then(|i| world.objects.get(i)) else {
                        continue;
                    };
                    let (position, rotation, scale) =
                        self.history
                            .get(&root.full_id)
                            .and_then(|h| h.placed)
                            .unwrap_or((root.position, root.rotation, root.scale));
                    let mut copy = super::replace::demo_update(root);
                    copy.local_id = crate::demo::next_rez_local_id();
                    copy.full_id = Uuid::new_v4();
                    copy.position = position + *offset;
                    copy.rotation = rotation;
                    copy.scale = scale;
                    copy.update_flags = (copy.update_flags & !selected) | (flags & selected);
                    let props = self.props_of(world, root.full_id).clone();
                    self.props.insert(
                        copy.full_id,
                        ObjectProps {
                            object_id: copy.full_id,
                            ..props
                        },
                    );
                    let parent = copy.local_id;
                    objects.push(copy);
                    for &child in world.objects.children_of(&key) {
                        let Some(o) = world.objects.get(child).filter(|o| !o.is_avatar()) else {
                            continue;
                        };
                        let mut part = super::replace::demo_update(o);
                        part.local_id = crate::demo::next_rez_local_id();
                        part.full_id = Uuid::new_v4();
                        part.parent_id = parent;
                        part.update_flags &= !selected;
                        objects.push(part);
                    }
                }
                log::info!("demo server: ObjectDuplicate of {} prims", objects.len());
                vec![NetEvent::ObjectUpdates { handle: *handle, objects }]
            }
            // worn: it leaves the world (the demo has no inventory item to
            // wear it from)
            BuildCmd::Attach { handle, objects, .. } => vec![NetEvent::ObjectsKilled {
                handle: *handle,
                local_ids: objects.iter().map(|(id, _)| *id).collect(),
            }],
            BuildCmd::SetPhysicsParams {
                handle, local_id, params, ..
            } => {
                if let Some(id) = Self::uuids(world, *handle, &[*local_id]).first() {
                    self.physics.insert(*id, *params);
                }
                Vec::new()
            }
            BuildCmd::Transform { handle, updates } => {
                // A one-axis linkset stretch names every prim itself: the
                // viewer records it as its own step, so the edit closes here
                // and a later move within EDIT_GAP is a step of its own.
                let stretch_packet = updates.len() >= 2 && updates.iter().any(|u| u.scale.is_some()) && updates.iter().all(|u| !u.linked);
                // A stretch step snapshots every prim together: a prim whose
                // change is under the restatement tolerance still takes part
                // in the step the viewer records, and a whole-packet
                // restatement takes none.
                let stretch_step = stretch_packet
                    && updates.iter().any(|update| {
                        let Some(id) = Self::uuids(world, *handle, &[update.local_id]).first().copied() else {
                            return false;
                        };
                        let Some(o) = world.objects.index_of_uuid(&id).and_then(|i| world.objects.get(i)) else {
                            return false;
                        };
                        let before = self
                            .history
                            .get(&id)
                            .and_then(|h| h.placed)
                            .unwrap_or((o.position, o.rotation, o.scale));
                        let after = (
                            update.position.unwrap_or(before.0),
                            update.rotation.unwrap_or(before.1),
                            update.scale.unwrap_or(before.2),
                        );
                        !same_placement(before, after)
                    });
                let mut objects = Vec::new();
                for update in updates {
                    let Some(id) = Self::uuids(world, *handle, &[update.local_id]).first().copied() else {
                        continue;
                    };
                    let Some(o) = world.objects.index_of_uuid(&id).and_then(|i| world.objects.get(i)) else {
                        continue;
                    };
                    // The viewer has already written this edit locally. A real
                    // region snapshots the placement it last accepted, not that echo.
                    let history = self.history.entry(id).or_default();
                    let before = history.placed.unwrap_or((o.position, o.rotation, o.scale));
                    let after = (
                        update.position.unwrap_or(before.0),
                        update.rotation.unwrap_or(before.1),
                        update.scale.unwrap_or(before.2),
                    );
                    let now = Instant::now();
                    if stretch_packet {
                        if stretch_step {
                            history.undo.push(before);
                            history.redo.clear();
                        }
                    } else if !same_placement(before, after) {
                        if history.last.is_none_or(|at| now - at > EDIT_GAP) {
                            history.undo.push(before);
                            history.redo.clear();
                        }
                        history.last = Some(now);
                    } else if history.last.is_some() {
                        // An unchanged packet (a held drag) still shows the
                        // edit alive: the next changed packet is the same step.
                        history.last = Some(now);
                    }
                    let mut o = super::replace::demo_update(o);
                    (o.position, o.rotation, o.scale) = after;
                    history.placed = Some((o.position, o.rotation, o.scale));
                    if stretch_packet {
                        history.last = None;
                    }
                    objects.push(o);
                }
                let echo = self.object_updates(*handle, objects);
                match echo_delay() {
                    Some(delay) => {
                        self.late_echoes.push_back((Instant::now() + delay, echo));
                        Vec::new()
                    }
                    None => vec![echo],
                }
            }
            BuildCmd::Undo { handle, ids, .. } | BuildCmd::Redo { handle, ids, .. } => {
                let redo = matches!(c, BuildCmd::Redo { .. });
                let mut objects = Vec::new();
                for id in ids {
                    let Some(o) = world.objects.index_of_uuid(id).and_then(|i| world.objects.get(i)) else {
                        continue;
                    };
                    let history = self.history.entry(*id).or_default();
                    let (from, to) = if redo {
                        (&mut history.redo, &mut history.undo)
                    } else {
                        (&mut history.undo, &mut history.redo)
                    };
                    let Some((position, rotation, scale)) = from.pop() else {
                        continue;
                    };
                    to.push(history.placed.unwrap_or((o.position, o.rotation, o.scale)));
                    history.placed = Some((position, rotation, scale));
                    history.last = None;
                    let mut o = super::replace::demo_update(o);
                    (o.position, o.rotation, o.scale) = (position, rotation, scale);
                    objects.push(o);
                }
                vec![self.object_updates(*handle, objects)]
            }
            BuildCmd::Delink { handle, local_ids } => {
                let mut objects = Vec::new();
                for id in Self::uuids(world, *handle, local_ids) {
                    // its placements were offsets from the root: stale now
                    self.history.remove(&id);
                    let Some(idx) = world.objects.index_of_uuid(&id) else { continue };
                    let Some(o) = world.objects.get(idx) else { continue };
                    let Some((p, r)) = super::replace::region_transform(world, idx) else {
                        continue;
                    };
                    let mut o = super::replace::demo_update(o);
                    o.parent_id = 0;
                    o.position = p;
                    o.rotation = r;
                    objects.push(o);
                }
                vec![self.object_updates(*handle, objects)]
            }
            BuildCmd::Link { handle, local_ids } => {
                let ids = Self::uuids(world, *handle, local_ids);
                let Some(root) = ids.first().and_then(|id| world.objects.index_of_uuid(id)) else {
                    return Vec::new();
                };
                let Some(ro) = world.objects.get(root) else { return Vec::new() };
                let Some((p, r)) = super::replace::region_transform(world, root) else {
                    return Vec::new();
                };
                let mut objects = Vec::new();
                for id in &ids {
                    // its placements were in the region (or another root's
                    // frame): stale once it is part of this linkset
                    self.history.remove(id);
                    let Some(idx) = world.objects.index_of_uuid(id) else { continue };
                    let Some(o) = world.objects.get(idx) else { continue };
                    let Some((op, or)) = super::replace::region_transform(world, idx) else {
                        continue;
                    };
                    if idx == root {
                        // the root stays where it is in the region: an
                        // ObjectDuplicate copies it from there (not from
                        // where a drag has moved it since)
                        self.history.entry(*id).or_default().placed = Some((op, or, o.scale));
                    }
                    let mut o = super::replace::demo_update(o);
                    o.parent_id = if idx == root { 0 } else { ro.key.local_id };
                    o.position = if idx == root { op } else { r.inverse() * (op - p) };
                    o.rotation = if idx == root { or } else { r.inverse() * or };
                    objects.push(o);
                }
                vec![self.object_updates(*handle, objects)]
            }
            BuildCmd::MoveTaskInventory {
                handle,
                local_id,
                item_id,
                folder_id,
            } => {
                let Some(id) = Self::uuids(world, *handle, &[*local_id]).first().copied() else {
                    return Vec::new();
                };
                let Some(task) = self.contents_of(id).1.iter().find(|i| i.item_id == *item_id).cloned() else {
                    return Vec::new();
                };
                // Offline copy-feedback fixture: retain the no-copy cube so
                // the real observer sees a partial result and times out.
                if task.asset_type == 6 && std::env::var("AURORA_DEMO_ACTIONS").as_deref() == Ok("open-copy-timeout-yes") {
                    return Vec::new();
                }
                let Ok(kind) = super::task_inventory::kind(world, id, &task, true) else {
                    return Vec::new();
                };
                let moving = matches!(kind, super::task_inventory::TransferKind::Move { .. });
                if moving {
                    let inv = self.contents_of(id);
                    inv.1.retain(|i| i.item_id != *item_id);
                    inv.0 = inv.0.wrapping_add(1);
                    let serial = inv.0;
                    self.props_of(world, id).inventory_serial = serial;
                }
                let mut items: Vec<_> = world.inventory.items.values().filter(|i| i.parent == *folder_id).cloned().collect();
                items.push(aurora_net::inventory::InvItem {
                    id: Uuid::new_v4(),
                    parent: *folder_id,
                    name: task.name,
                    desc: task.description,
                    asset_type: task.asset_type as i32,
                    inv_type: task.inv_type as i32,
                    asset_id: task.asset_id,
                    creator: task.creator_id,
                    owner: task.owner_id,
                    last_owner: task.last_owner_id,
                    group_id: task.group_id,
                    group_owned: task.group_owned,
                    base_mask: task.base_mask,
                    owner_mask: task.owner_mask,
                    group_mask: task.group_mask,
                    everyone_mask: task.everyone_mask,
                    next_owner_mask: task.next_owner_mask,
                    created_at: task.creation_date as i64,
                    ..Default::default()
                });
                let mut events = vec![NetEvent::InventoryContents(vec![aurora_net::inventory::FolderContents {
                    folder_id: *folder_id,
                    owner_id: world.agent_id,
                    // A new item advances storage's snapshot version too.
                    version: world
                        .inventory
                        .folders
                        .get(folder_id)
                        .map_or(1, |f| f.info.version.max(0).saturating_add(1)),
                    folders: world
                        .inventory
                        .folders
                        .get(folder_id)
                        .map(|folder| {
                            folder
                                .children
                                .iter()
                                .filter_map(|id| world.inventory.folders.get(id).map(|folder| folder.info.clone()))
                                .collect()
                        })
                        .unwrap_or_default(),
                    items,
                }])];
                if moving {
                    let (serial, items) = self.contents_of(id).clone();
                    events.push(NetEvent::TaskInventory {
                        object: id,
                        serial: Some(serial),
                        result: Ok(items),
                    });
                    events.push(NetEvent::ObjectProperties(vec![self.props_of(world, id).clone()]));
                }
                events
            }
            BuildCmd::RezInventory(rez)
                if !rez.from_task.is_nil() && (self.stored.contains_key(&rez.item.id) || self.stored_group.contains_key(&rez.item.id)) =>
            {
                self.rez_stored(world, rez)
            }
            BuildCmd::RezInventory(rez) => {
                let object = crate::demo::inventory_rez(rez);
                if rez.from_task.is_nil() {
                    self.rezzed_from.insert(object.full_id, rez.item.parent);
                    self.rezzed_item.insert(object.full_id, rez.item.id);
                } else {
                    self.rezzed_from_task.insert(object.full_id, rez.from_task);
                }
                self.rezzed_groups.insert(object.full_id, rez.group);
                vec![self.object_updates(rez.handle, vec![object])]
            }
            BuildCmd::Select { handle, local_ids } => {
                let ids = Self::uuids(world, *handle, local_ids);
                for id in &ids {
                    if let Some(o) = world.objects.index_of_uuid(id).and_then(|i| world.objects.get(i)) {
                        self.history
                            .entry(*id)
                            .or_default()
                            .placed
                            .get_or_insert((o.position, o.rotation, o.scale));
                    }
                }
                self.reply_props(world, &ids)
            }
            BuildCmd::SetName { handle, local_ids, name } => {
                let ids = Self::uuids(world, *handle, local_ids);
                for id in &ids {
                    self.props_of(world, *id).name = name.clone();
                }
                self.reply_props(world, &ids)
            }
            BuildCmd::SetDescription {
                handle,
                local_ids,
                description,
            } => {
                let ids = Self::uuids(world, *handle, local_ids);
                for id in &ids {
                    self.props_of(world, *id).description = description.clone();
                }
                self.reply_props(world, &ids)
            }
            BuildCmd::SetPermissions {
                handle,
                local_ids,
                field,
                set,
                mask,
            } => {
                let ids = Self::uuids(world, *handle, local_ids);
                for id in &ids {
                    let p = self.props_of(world, *id);
                    let m = match *field {
                        perm_field::OWNER => &mut p.owner_mask,
                        perm_field::GROUP => &mut p.group_mask,
                        perm_field::EVERYONE => &mut p.everyone_mask,
                        perm_field::NEXT_OWNER => &mut p.next_owner_mask,
                        _ => &mut p.base_mask,
                    };
                    if *set {
                        *m |= mask;
                    } else {
                        *m &= !mask;
                    }
                }
                self.reply_props(world, &ids)
            }
            BuildCmd::SetNewObjectNextOwner {
                handle,
                local_id,
                modify,
                copy,
                transfer,
            } => {
                let ids = Self::uuids(world, *handle, &[*local_id]);
                for id in &ids {
                    let p = self.props_of(world, *id);
                    for (set, mask) in [(*modify, perm::MODIFY), (*copy, perm::COPY), (*transfer, perm::TRANSFER)] {
                        if set {
                            p.next_owner_mask |= mask;
                        } else {
                            p.next_owner_mask &= !mask;
                        }
                    }
                }
                self.reply_props(world, &ids)
            }
            BuildCmd::SetGroup {
                handle,
                local_ids,
                group_id,
            } => {
                let ids = Self::uuids(world, *handle, local_ids);
                for id in &ids {
                    self.props_of(world, *id).group_id = *group_id;
                }
                self.reply_props(world, &ids)
            }
            BuildCmd::SetOwner {
                handle,
                local_ids,
                group_id,
                ..
            } => {
                let ids = Self::uuids(world, *handle, local_ids);
                for id in &ids {
                    let p = self.props_of(world, *id);
                    p.owner_id = *group_id;
                    p.group_id = *group_id;
                }
                self.reply_props(world, &ids)
            }
            BuildCmd::SetSaleInfo {
                handle,
                local_ids,
                sale_type,
                price,
            } => {
                let ids = Self::uuids(world, *handle, local_ids);
                for id in &ids {
                    let p = self.props_of(world, *id);
                    p.sale_type = *sale_type;
                    p.sale_price = *price;
                }
                self.reply_props(world, &ids)
            }
            BuildCmd::RequestTaskInventory { object_id, .. } => {
                let (serial, mut items) = self.contents_of(*object_id).clone();
                // the demo's stock items are ours; in someone else's object
                // (another avatar's attachment) they are its owner's
                let owner = owner_of(world, *object_id);
                for item in items.iter_mut().filter(|i| i.owner_id == crate::demo::DEMO_AGENT) {
                    item.owner_id = owner;
                }
                let root = TaskItem {
                    item_id: *object_id,
                    is_folder: true,
                    asset_type: 8,
                    inv_type: 8,
                    name: "Contents".into(),
                    ..Default::default()
                };
                let mut all = vec![root];
                all.extend(items);
                vec![NetEvent::TaskInventory {
                    object: *object_id,
                    serial: Some(serial),
                    result: Ok(all),
                }]
            }
            BuildCmd::RezScript {
                handle, local_id, item, ..
            }
            | BuildCmd::UpdateTaskInventory { handle, local_id, item } => {
                let ids = Self::uuids(world, *handle, &[*local_id]);
                let Some(id) = ids.first().copied() else { return Vec::new() };
                let entry = self.contents_of(id);
                let mut it = (**item).clone();
                if it.item_id.is_nil() || world.inventory.items.contains_key(&it.item_id) {
                    it.item_id = Uuid::new_v4();
                }
                let script_id = it.item_id;
                match entry.1.iter_mut().find(|i| i.item_id == it.item_id) {
                    Some(old) => *old = it,
                    None => entry.1.push(it),
                }
                entry.0 = entry.0.wrapping_add(1);
                let serial = entry.0;
                if let BuildCmd::RezScript { enabled, .. } = c {
                    self.running
                        .insert((id, script_id), (*enabled, aurora_net::scripts::CompileTarget::Mono));
                }
                self.props_of(world, id).inventory_serial = serial;
                self.reply_props(world, &ids)
            }
            // CreateTaskInventoryItem: the region writes the new item, a
            // running Mono or Luau script or an empty notecard
            BuildCmd::CreateTaskItem { item, tag, .. } => {
                let id = item.parent_id;
                if world.objects.index_of_uuid(&id).is_none() {
                    return vec![NetEvent::CapReply {
                        tag: *tag,
                        result: Ok(llsd_map! { "success" => false, "message" => "Object not found" }),
                    }];
                }
                let mut it = (**item).clone();
                it.item_id = Uuid::new_v4();
                it.asset_id = Uuid::new_v4();
                let item_id = it.item_id;
                let lua = aurora_net::scripts::is_slua_item(it.flags);
                let script = it.asset_type == super::contents::AT_LSL_TEXT;
                let entry = self.contents_of(id);
                entry.1.push(it);
                entry.0 = entry.0.wrapping_add(1);
                let serial = entry.0;
                if script {
                    let vm = if lua {
                        aurora_net::scripts::CompileTarget::Luau
                    } else {
                        aurora_net::scripts::CompileTarget::Mono
                    };
                    self.running.insert((id, item_id), (true, vm));
                }
                self.props_of(world, id).inventory_serial = serial;
                let mut events = self.reply_props(world, &[id]);
                events.push(NetEvent::CapReply {
                    tag: *tag,
                    result: Ok(llsd_map! { "success" => true, "item_id" => item_id }),
                });
                events
            }
            BuildCmd::RemoveTaskInventory { handle, local_id, item_id } => {
                let ids = Self::uuids(world, *handle, &[*local_id]);
                let Some(id) = ids.first().copied() else { return Vec::new() };
                let entry = self.contents_of(id);
                entry.1.retain(|i| i.item_id != *item_id);
                entry.0 = entry.0.wrapping_add(1);
                let serial = entry.0;
                self.props_of(world, id).inventory_serial = serial;
                self.reply_props(world, &ids)
            }
            BuildCmd::SetScriptRunning {
                object_id,
                item_id,
                running,
                ..
            } => {
                if script_copy_demo() {
                    self.pending_running.insert((*object_id, *item_id), *running);
                } else {
                    self.running
                        .entry((*object_id, *item_id))
                        .or_insert((true, aurora_net::scripts::CompileTarget::Mono))
                        .0 = *running;
                }
                Vec::new()
            }
            BuildCmd::GetScriptRunning { object_id, item_id, .. } => {
                let initial = *object_id != super::replace::demo::id(super::replace::demo::ROOT + 6);
                let (running, compile) = self
                    .running
                    .get(&(*object_id, *item_id))
                    .copied()
                    .unwrap_or((initial, aurora_net::scripts::CompileTarget::Mono));
                // First reply observes the previous state; the next query
                // confirms the asynchronous script-engine operation.
                if let Some(next) = self.pending_running.remove(&(*object_id, *item_id)) {
                    self.running.insert((*object_id, *item_id), (next, compile));
                }
                vec![NetEvent::ScriptRunning {
                    object_id: *object_id,
                    item_id: *item_id,
                    running,
                    compile: Some(compile),
                }]
            }
            // the hover tips' parcel under the pointer
            BuildCmd::ParcelRequest {
                handle,
                sequence,
                west,
                south,
                ..
            } if *sequence == aurora_net::land::HOVERED_PARCEL_SEQ_ID => {
                crate::demo::hover_tips::parcel_at(*west, *south, world.parcel.clone())
                    .map(|parcel| NetEvent::HoverParcel { handle: *handle, parcel })
                    .into_iter()
                    .collect()
            }
            BuildCmd::ParcelRequest {
                handle,
                sequence,
                west,
                south,
                ..
            } if *sequence >= 1_000_000 && std::env::var_os("AURORA_DEMO_PARCEL_VISIBILITY").is_some() => {
                vec![NetEvent::SelectedParcel {
                    handle: *handle,
                    sequence: *sequence,
                    parcel: crate::demo::parcel_visibility::parcel_at(*west, *south),
                }]
            }
            BuildCmd::ParcelRequestById {
                handle,
                sequence,
                local_id,
            } if std::env::var_os("AURORA_DEMO_PARCEL_VISIBILITY").is_some() => crate::demo::parcel_visibility::parcel_by_id(*local_id)
                .map(|parcel| NetEvent::SelectedParcel {
                    handle: *handle,
                    sequence: *sequence,
                    parcel,
                })
                .into_iter()
                .collect(),
            BuildCmd::ParcelRequest {
                handle,
                sequence,
                west,
                south,
                east,
                north,
                ..
            } => match world.parcel.clone() {
                Some(mut p) => {
                    // Explicit offline aggregate fixture: no unique owner, and
                    // an area matching the rectangle must not disable Join.
                    if *sequence >= aurora_net::build::BUILD_PARCEL_SEQ + 1000
                        && std::env::var("AURORA_DEMO_BUILD").is_ok_and(|v| v.starts_with("select-join,"))
                        && (east - west) * (north - south) > 16.0
                    {
                        let p = std::sync::Arc::make_mut(&mut p);
                        p.request_result = aurora_net::land::PARCEL_RESULT_MULTIPLE;
                        p.owner_id = Uuid::nil();
                        p.area = ((east - west) * (north - south)) as i32;
                    }
                    vec![NetEvent::SelectedParcel {
                        handle: *handle,
                        sequence: *sequence,
                        parcel: p,
                    }]
                }
                None => Vec::new(),
            },
            BuildCmd::Cap { cap, body, tag, .. } => vec![NetEvent::CapReply {
                tag: *tag,
                result: Ok(self.cap_reply(world, cap, body)),
            }],
            _ => Vec::new(),
        }
    }

    /// RezObject of a stored object item (`AURORA_DEMO_DEEP_PERMS`): a copy
    /// holding what the item holds, under new item ids, with the item's
    /// name and masks, and its child prims with theirs; `run-refuse`
    /// answers with an alert instead.
    fn rez_stored(&mut self, world: &World, rez: &aurora_net::inventory::rez::RezInventory) -> Vec<NetEvent> {
        if self.deep_refuse || super::deep_perms::demo::refuse() {
            return vec![NetEvent::Alert {
                message: format!(
                    "Can't rez object '{}' at {{ {:.1}, {:.1}, {:.1} }} because the owner of this land does not allow it.",
                    rez.item.name, rez.ray_end.x, rez.ray_end.y, rez.ray_end.z
                ),
            }];
        }
        if let Some(parts) = self.stored_group.get(&rez.item.id).cloned() {
            return self.rez_group(world, rez, parts);
        }
        let object = crate::demo::inventory_rez(rez);
        let id = object.full_id;
        self.rezzed_from_task.insert(id, rez.from_task);
        self.rezzed_groups.insert(id, rez.group);
        self.stored_copies.insert(id, rez.item.id);
        let held = self.stored.get(&rez.item.id).cloned().unwrap_or_default();
        let items = self.adopt(held, id);
        self.contents.insert(id, (1, items));
        let mut objects = vec![object.clone()];
        let mut children = Vec::new();
        for (n, held) in self
            .stored_links
            .get(&rez.item.id)
            .cloned()
            .unwrap_or_default()
            .into_iter()
            .enumerate()
        {
            let child_id = Uuid::new_v4();
            let mut child = object.clone();
            child.full_id = child_id;
            child.local_id = crate::demo::next_rez_local_id();
            child.parent_id = object.local_id;
            // (a child's position is its parent's frame)
            child.position = glam::Vec3::new(0.6 * (n as f32 + 1.0), 0.0, 0.0);
            child.scale = glam::Vec3::splat(0.5);
            let items = self.adopt(held, child_id);
            self.contents.insert(child_id, (1, items));
            children.push(child_id);
            objects.push(child);
        }
        self.copy_children.insert(id, children);
        let item = &rez.item;
        let p = self.props_of(world, id);
        p.name.clone_from(&item.name);
        p.base_mask = item.base_mask;
        p.owner_mask = item.owner_mask;
        p.group_mask = item.group_mask;
        p.everyone_mask = item.everyone_mask;
        p.next_owner_mask = item.next_owner_mask;
        vec![NetEvent::ObjectUpdates {
            handle: rez.handle,
            objects,
        }]
    }

    /// A coalesced item rezzed: one root per part, side by side, each with
    /// its own contents and the item's masks.
    fn rez_group(&mut self, world: &World, rez: &aurora_net::inventory::rez::RezInventory, parts: Vec<Vec<TaskItem>>) -> Vec<NetEvent> {
        let mut objects = Vec::new();
        let mut ids = Vec::new();
        for (n, held) in parts.into_iter().enumerate() {
            let mut object = crate::demo::inventory_rez(rez);
            object.position.x += 1.5 * n as f32;
            let id = object.full_id;
            self.rezzed_from_task.insert(id, rez.from_task);
            self.rezzed_groups.insert(id, rez.group);
            self.stored_copies.insert(id, rez.item.id);
            let items = self.adopt(held, id);
            self.contents.insert(id, (1, items));
            let item = &rez.item;
            let p = self.props_of(world, id);
            p.name.clone_from(&item.name);
            p.base_mask = item.base_mask;
            p.owner_mask = item.owner_mask;
            p.group_mask = item.group_mask;
            p.everyone_mask = item.everyone_mask;
            p.next_owner_mask = item.next_owner_mask;
            ids.push(id);
            objects.push(object);
        }
        for id in &ids {
            self.copy_parts.insert(*id, ids.clone());
        }
        vec![NetEvent::ObjectUpdates {
            handle: rez.handle,
            objects,
        }]
    }

    /// Items of a stored listing in a rezzed prim: new ids, what their
    /// object items hold following them.
    fn adopt(&mut self, held: Vec<TaskItem>, prim: Uuid) -> Vec<TaskItem> {
        let mut items = Vec::new();
        for mut it in held {
            let old = it.item_id;
            it.item_id = Uuid::new_v4();
            it.parent_id = prim;
            if let Some(inner) = self.stored.get(&old).cloned() {
                self.stored.insert(it.item_id, inner);
            }
            if let Some(links) = self.stored_links.get(&old).cloned() {
                self.stored_links.insert(it.item_id, links);
            }
            if let Some(parts) = self.stored_group.get(&old).cloned() {
                self.stored_group.insert(it.item_id, parts);
            }
            items.push(it);
        }
        items
    }

    /// Save back of a copy rezzed from a stored item: a new object item
    /// holding the copy's contents, its child prims' and its masks, next
    /// to the original (as the demo always did), or in its place with
    /// `run-replace`.
    fn save_stored(&mut self, world: &World, ids: &[Uuid], destination: Uuid) -> Option<Vec<NetEvent>> {
        let copy = *ids.first()?;
        let original = *self.stored_copies.get(&copy)?;
        // several objects saved together: one coalesced item (only the
        // first with `deep_split`, as a simulator that kept one)
        let group: Option<Vec<Vec<TaskItem>>> = (ids.len() > 1 && !self.deep_split).then(|| {
            ids.iter()
                .map(|id| self.contents.get(id).map(|c| c.1.clone()).unwrap_or_default())
                .collect()
        });
        let held = self.contents.get(&copy).map(|c| c.1.clone()).unwrap_or_default();
        let links: Vec<Vec<TaskItem>> = self
            .copy_children
            .get(&copy)
            .map(|children| {
                children
                    .iter()
                    .map(|c| self.contents.get(c).map(|c| c.1.clone()).unwrap_or_default())
                    .collect()
            })
            .unwrap_or_default();
        let p = self.props_of(world, copy).clone();
        let in_place = self.deep_in_place || super::deep_perms::demo::replace_in_place();
        let entry = self.contents_of(destination);
        entry.0 = entry.0.wrapping_add(1);
        let existing = entry.1.iter().position(|i| i.item_id == original);
        let mut item = existing.and_then(|i| entry.1.get(i).cloned()).unwrap_or_else(|| TaskItem {
            parent_id: destination,
            creator_id: DEMO_CREATOR,
            owner_id: crate::demo::DEMO_AGENT,
            last_owner_id: DEMO_CREATOR,
            asset_type: 6,
            inv_type: 6,
            creation_date: 1_700_000_000,
            ..Default::default()
        });
        if group.is_some() {
            // a coalesced item keeps its name (the parts each have theirs)
            if existing.is_none() {
                item.name.clone_from(&p.name);
            }
            item.flags |= crate::ui::inventory::OBJECT_HAS_MULTIPLE_ITEMS;
        } else {
            item.name.clone_from(&p.name);
            item.flags &= !crate::ui::inventory::OBJECT_HAS_MULTIPLE_ITEMS;
        }
        item.asset_id = Uuid::new_v4();
        item.base_mask = p.base_mask;
        item.owner_mask = p.owner_mask;
        item.group_mask = p.group_mask;
        item.everyone_mask = p.everyone_mask;
        item.next_owner_mask = p.next_owner_mask;
        match existing {
            Some(i) if in_place => entry.1[i] = item.clone(),
            _ => {
                item.item_id = Uuid::new_v4();
                entry.1.push(item.clone());
            }
        }
        let (serial, items) = entry.clone();
        if let Some(parts) = group {
            self.stored.remove(&item.item_id);
            self.stored_group.insert(item.item_id, parts);
        } else {
            self.stored_group.remove(&item.item_id);
            self.stored.insert(item.item_id, held);
        }
        if !links.is_empty() {
            self.stored_links.insert(item.item_id, links);
        }
        Some(vec![NetEvent::TaskInventory {
            object: destination,
            serial: Some(serial),
            result: Ok(items),
        }])
    }

    /// What a stored object item holds (tests).
    #[cfg(test)]
    pub(crate) fn stored(&self, item: Uuid) -> Option<&Vec<TaskItem>> {
        self.stored.get(&item)
    }

    /// What each part of a stored coalesced item holds (tests).
    #[cfg(test)]
    pub(crate) fn stored_group(&self, item: Uuid) -> Option<&Vec<Vec<TaskItem>>> {
        self.stored_group.get(&item)
    }

    /// What the child prims of a stored object item hold (tests).
    #[cfg(test)]
    pub(crate) fn stored_links(&self, item: Uuid) -> Option<&Vec<Vec<TaskItem>>> {
        self.stored_links.get(&item)
    }

    /// Capability answers: costs from the prim counts, default physics.
    fn cap_reply(&mut self, world: &World, cap: &str, body: &Llsd) -> Llsd {
        let prims_of = |id: &Uuid| {
            world
                .objects
                .index_of_uuid(id)
                .map(|i| super::family(world, i).len() as f64)
                .unwrap_or(1.0)
        };
        match cap {
            "GetObjectCost" => {
                let mut m = Llsd::new_map();
                for v in body["object_ids"].as_array() {
                    let id = v.as_uuid();
                    let n = world
                        .objects
                        .index_of_uuid(&id)
                        .and_then(|i| world.objects.get(i))
                        .and_then(|o| crate::demo::market::land_impact(o.key.local_id))
                        .unwrap_or_else(|| prims_of(&id));
                    m.insert(
                        id.to_string(),
                        llsd_map! {
                            "resource_cost" => 1.0,
                            "linked_set_resource_cost" => n,
                            "physics_cost" => 0.1,
                            "linked_set_physics_cost" => 0.1 * n,
                        },
                    );
                }
                m
            }
            "ResourceCostSelected" => {
                let n: f64 = body["selected_roots"].as_array().iter().map(|v| prims_of(&v.as_uuid())).sum();
                llsd_map! { "selected" => llsd_map! { "streaming" => 0.1 * n, "physics" => 0.1 * n, "simulation" => 0.5 * n } }
            }
            "GetObjectPhysicsData" => {
                let mut m = Llsd::new_map();
                for v in body["object_ids"].as_array() {
                    let d = self.physics.get(&v.as_uuid()).copied().unwrap_or_default();
                    m.insert(
                        v.as_uuid().to_string(),
                        llsd_map! {
                            "PhysicsShapeType" => d.shape_type as i32,
                            "Density" => d.density as f64,
                            "Friction" => d.friction as f64,
                            "Restitution" => d.restitution as f64,
                            "GravityMultiplier" => d.gravity_multiplier as f64,
                        },
                    );
                }
                m
            }
            "ModifyMaterialParams" => llsd_map! { "success" => true },
            _ => Llsd::Undef,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use aurora_net::build::TransformUpdate;
    use glam::Vec3;
    use std::sync::Arc;

    fn world() -> World {
        let mut world = World::new(Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        for event in crate::demo::events().into_iter().chain(crate::demo::selection_cycle_events()) {
            world.apply(event);
        }
        world
    }

    fn apply(world: &mut World, sim: &mut DemoSim, cmd: BuildCmd) {
        for event in sim.reply(world, &cmd) {
            world.apply(event);
        }
    }

    fn prim(world: &World, local_id: u32) -> (Uuid, u32, u64, Placement) {
        let idx = world.objects.index_of_uuid(&crate::demo::action_id(local_id)).unwrap();
        let o = world.objects.get(idx).unwrap();
        (o.full_id, o.key.local_id, o.key.region, (o.position, o.rotation, o.scale))
    }

    /// The viewer writes a stretch locally before MultipleObjectUpdate. The
    /// demo region must still restore the placement it accepted on Select,
    /// so the first Ctrl+Z is not a no-op of the echoed size.
    #[test]
    fn the_first_undo_after_a_local_echo_restores_the_simulators_placement() {
        let mut world = world();
        let (id, local, handle, original) = prim(&world, 99610);
        let mut sim = DemoSim::default();
        apply(
            &mut world,
            &mut sim,
            BuildCmd::Select {
                handle,
                local_ids: vec![local],
            },
        );
        let idx = world.objects.index_of_uuid(&id).unwrap();
        world.objects.get_mut(idx).unwrap().position = original.0 + Vec3::X;
        world.objects.get_mut(idx).unwrap().scale = original.2 * 2.0;
        let echoed = {
            let o = world.objects.get(idx).unwrap();
            (o.position, o.rotation, o.scale)
        };
        apply(
            &mut world,
            &mut sim,
            BuildCmd::Transform {
                handle,
                updates: vec![TransformUpdate {
                    local_id: local,
                    position: Some(echoed.0),
                    rotation: Some(echoed.1),
                    scale: Some(echoed.2),
                    linked: false,
                    uniform: false,
                }],
            },
        );
        apply(
            &mut world,
            &mut sim,
            BuildCmd::Undo {
                handle,
                ids: vec![id],
                group_id: Uuid::nil(),
            },
        );
        let o = world.objects.get(idx).unwrap();
        assert!(
            o.position.abs_diff_eq(original.0, 1e-5),
            "first Ctrl+Z must restore the original, not the local echo {:?}",
            o.position
        );
        assert!(o.scale.abs_diff_eq(original.2, 1e-5), "{:?}", o.scale);
    }

    /// A move right after a linkset stretch is a step of its own, matching
    /// the viewer's stretch step: the first Ctrl+Z restores the stretched
    /// root, the second the original.
    #[test]
    fn a_move_after_a_linkset_stretch_step_is_its_own_undo() {
        let mut world = world();
        let (id, local, handle, original) = prim(&world, 99610);
        let (other_local, other_id) = world
            .objects
            .iter()
            .find(|(_, o)| !o.is_avatar() && o.key.region == handle && o.key.local_id != local)
            .map(|(_, o)| (o.key.local_id, o.full_id))
            .unwrap();
        let mut sim = DemoSim::default();
        apply(
            &mut world,
            &mut sim,
            BuildCmd::Select {
                handle,
                local_ids: vec![local, other_local],
            },
        );
        let stretched = original.2 * 2.0;
        apply(
            &mut world,
            &mut sim,
            BuildCmd::Transform {
                handle,
                updates: vec![
                    TransformUpdate {
                        local_id: local,
                        position: None,
                        rotation: None,
                        scale: Some(stretched),
                        linked: false,
                        uniform: false,
                    },
                    TransformUpdate {
                        local_id: other_local,
                        position: None,
                        rotation: None,
                        scale: Some(stretched),
                        linked: false,
                        uniform: false,
                    },
                ],
            },
        );
        apply(
            &mut world,
            &mut sim,
            BuildCmd::Transform {
                handle,
                updates: vec![TransformUpdate {
                    local_id: local,
                    position: Some(original.0 + Vec3::X),
                    rotation: None,
                    scale: None,
                    linked: true,
                    uniform: false,
                }],
            },
        );
        for want in [stretched, original.2] {
            apply(
                &mut world,
                &mut sim,
                BuildCmd::Undo {
                    handle,
                    ids: vec![id],
                    group_id: Uuid::nil(),
                },
            );
            let o = world.objects.get(world.objects.index_of_uuid(&id).unwrap()).unwrap();
            assert!(o.scale.abs_diff_eq(want, 1e-5), "root scale {:?} want {want:?}", o.scale);
        }
        let o = world.objects.get(world.objects.index_of_uuid(&other_id).unwrap()).unwrap();
        assert!(o.scale.abs_diff_eq(stretched, 1e-5), "the other prim keeps its stretch");
    }

    /// Streaming updates inside EDIT_GAP stay one step: the first Ctrl+Z
    /// restores the original, not a mid-drag size.
    #[test]
    fn streamed_transforms_undo_as_one_step_to_the_original() {
        let mut world = world();
        let (id, local, handle, original) = prim(&world, 99610);
        let mut sim = DemoSim::default();
        apply(
            &mut world,
            &mut sim,
            BuildCmd::Select {
                handle,
                local_ids: vec![local],
            },
        );
        let idx = world.objects.index_of_uuid(&id).unwrap();
        for factor in [1.5, 2.0] {
            world.objects.get_mut(idx).unwrap().scale = original.2 * factor;
            let scale = world.objects.get(idx).unwrap().scale;
            apply(
                &mut world,
                &mut sim,
                BuildCmd::Transform {
                    handle,
                    updates: vec![TransformUpdate {
                        local_id: local,
                        position: None,
                        rotation: None,
                        scale: Some(scale),
                        linked: false,
                        uniform: false,
                    }],
                },
            );
        }
        apply(
            &mut world,
            &mut sim,
            BuildCmd::Undo {
                handle,
                ids: vec![id],
                group_id: Uuid::nil(),
            },
        );
        let o = world.objects.get(idx).unwrap();
        assert!(
            o.scale.abs_diff_eq(original.2, 1e-5),
            "merged drag must restore the original, not the mid-drag size {:?}",
            o.scale
        );
        apply(
            &mut world,
            &mut sim,
            BuildCmd::Undo {
                handle,
                ids: vec![id],
                group_id: Uuid::nil(),
            },
        );
        let o = world.objects.get(idx).unwrap();
        assert!(
            o.scale.abs_diff_eq(original.2, 1e-5),
            "a second Ctrl+Z must not walk through mid-drag sizes {:?}",
            o.scale
        );
    }

    #[test]
    fn a_linkset_stretch_echo_undoes_every_prim_on_the_first_ctrl_z() {
        let mut world = world();
        let mut tool = crate::build::BuildTool::default();
        tool.open_build(crate::build::Tool::Edit);
        let settings = crate::build::BuildSettings::default();
        crate::build::demo::linkset_setup(&mut world, &mut tool, &settings);
        let mut sim = DemoSim::default();
        for cmd in std::mem::take(&mut tool.out) {
            if let aurora_net::NetCommand::Build(cmd) = cmd {
                apply(&mut world, &mut sim, cmd);
            }
        }
        let root_id = crate::demo::action_id(99760);
        let child_id = crate::demo::action_id(99761);
        let root_idx = world.objects.index_of_uuid(&root_id).unwrap();
        let child_idx = world.objects.index_of_uuid(&child_id).unwrap();
        let root_orig = {
            let o = world.objects.get(root_idx).unwrap();
            (o.position, o.rotation, o.scale, o.key)
        };
        let child_orig = {
            let o = world.objects.get(child_idx).unwrap();
            (o.position, o.rotation, o.scale, o.key)
        };
        world.objects.get_mut(root_idx).unwrap().scale = Vec3::new(4.0, 2.0, 2.0);
        world.objects.get_mut(root_idx).unwrap().position += Vec3::X;
        world.objects.get_mut(child_idx).unwrap().position *= Vec3::new(2.0, 1.0, 1.0);
        world.objects.get_mut(child_idx).unwrap().scale = Vec3::new(2.8, 0.8, 0.4);
        let (root_echo, child_echo) = {
            let root = world.objects.get(root_idx).unwrap();
            let child = world.objects.get(child_idx).unwrap();
            (
                (root.position, root.rotation, root.scale),
                (child.position, child.rotation, child.scale),
            )
        };
        apply(
            &mut world,
            &mut sim,
            BuildCmd::Transform {
                handle: root_orig.3.region,
                updates: vec![
                    TransformUpdate {
                        local_id: root_orig.3.local_id,
                        position: Some(root_echo.0),
                        rotation: Some(root_echo.1),
                        scale: Some(root_echo.2),
                        linked: false,
                        uniform: false,
                    },
                    TransformUpdate {
                        local_id: child_orig.3.local_id,
                        position: Some(child_echo.0),
                        rotation: Some(child_echo.1),
                        scale: Some(child_echo.2),
                        linked: false,
                        uniform: false,
                    },
                ],
            },
        );
        apply(
            &mut world,
            &mut sim,
            BuildCmd::Undo {
                handle: root_orig.3.region,
                ids: vec![root_id, child_id],
                group_id: Uuid::nil(),
            },
        );
        let root = world.objects.get(root_idx).unwrap();
        let child = world.objects.get(child_idx).unwrap();
        assert!(
            root.position.abs_diff_eq(root_orig.0, 1e-5) && root.scale.abs_diff_eq(root_orig.2, 1e-5),
            "root {:?} {:?}",
            root.position,
            root.scale
        );
        assert!(
            child.position.abs_diff_eq(child_orig.0, 1e-5) && child.scale.abs_diff_eq(child_orig.2, 1e-5),
            "child {:?} {:?}",
            child.position,
            child.scale
        );
    }

    /// A stretch step snapshots every prim together: a prim whose change is
    /// under the restatement tolerance still takes part in the step, so the
    /// first Ctrl+Z does not pop the prim's older move.
    #[test]
    fn a_linkset_stretch_step_snapshots_every_prim_together() {
        let mut world = world();
        let (id, local, handle, original) = prim(&world, 99610);
        let (other_local, other_id, other_orig) = world
            .objects
            .iter()
            .find(|(_, o)| !o.is_avatar() && o.key.region == handle && o.key.local_id != local)
            .map(|(_, o)| (o.key.local_id, o.full_id, (o.position, o.rotation, o.scale)))
            .unwrap();
        let mut sim = DemoSim::default();
        apply(
            &mut world,
            &mut sim,
            BuildCmd::Select {
                handle,
                local_ids: vec![local, other_local],
            },
        );
        // an earlier move of the root
        let moved_pos = original.0 + Vec3::X;
        let idx = world.objects.index_of_uuid(&id).unwrap();
        world.objects.get_mut(idx).unwrap().position = moved_pos;
        apply(
            &mut world,
            &mut sim,
            BuildCmd::Transform {
                handle,
                updates: vec![TransformUpdate {
                    local_id: local,
                    position: Some(moved_pos),
                    rotation: None,
                    scale: None,
                    linked: true,
                    uniform: false,
                }],
            },
        );
        // the stretch: the root changes under POSE_POS_EPS, the child above it
        let root_after = original.2 + Vec3::X * 1e-5;
        let other_after = other_orig.2 + Vec3::X * 1e-3;
        world.objects.get_mut(idx).unwrap().scale = root_after;
        let oidx = world.objects.index_of_uuid(&other_id).unwrap();
        world.objects.get_mut(oidx).unwrap().scale = other_after;
        apply(
            &mut world,
            &mut sim,
            BuildCmd::Transform {
                handle,
                updates: vec![
                    TransformUpdate {
                        local_id: local,
                        position: Some(moved_pos),
                        rotation: Some(original.1),
                        scale: Some(root_after),
                        linked: false,
                        uniform: false,
                    },
                    TransformUpdate {
                        local_id: other_local,
                        position: Some(other_orig.0),
                        rotation: Some(other_orig.1),
                        scale: Some(other_after),
                        linked: false,
                        uniform: false,
                    },
                ],
            },
        );
        apply(
            &mut world,
            &mut sim,
            BuildCmd::Undo {
                handle,
                ids: vec![id, other_id],
                group_id: Uuid::nil(),
            },
        );
        let o = world.objects.get(world.objects.index_of_uuid(&id).unwrap()).unwrap();
        assert!(
            o.position.abs_diff_eq(moved_pos, 1e-6) && o.scale.abs_diff_eq(original.2, 1e-6),
            "the undo restores the pose before the stretch, not the older move: {:?} {:?}",
            o.position,
            o.scale
        );
        let other = world.objects.get(world.objects.index_of_uuid(&other_id).unwrap()).unwrap();
        assert!(other.scale.abs_diff_eq(other_orig.2, 1e-6), "{:?}", other.scale);
    }

    /// Float noise from restating the live numbers is not a second undo step.
    #[test]
    fn a_restatement_of_the_stretched_pose_is_not_another_undo_step() {
        let mut world = world();
        let (id, local, handle, original) = prim(&world, 99610);
        let mut sim = DemoSim::default();
        apply(
            &mut world,
            &mut sim,
            BuildCmd::Select {
                handle,
                local_ids: vec![local],
            },
        );
        let idx = world.objects.index_of_uuid(&id).unwrap();
        world.objects.get_mut(idx).unwrap().scale = original.2 * 2.0;
        let echoed = world.objects.get(idx).unwrap().scale;
        apply(
            &mut world,
            &mut sim,
            BuildCmd::Transform {
                handle,
                updates: vec![TransformUpdate {
                    local_id: local,
                    position: None,
                    rotation: None,
                    scale: Some(echoed),
                    linked: false,
                    uniform: false,
                }],
            },
        );
        apply(
            &mut world,
            &mut sim,
            BuildCmd::Transform {
                handle,
                updates: vec![TransformUpdate {
                    local_id: local,
                    position: None,
                    rotation: None,
                    scale: Some(echoed + Vec3::splat(1e-5)),
                    linked: true,
                    uniform: false,
                }],
            },
        );
        apply(
            &mut world,
            &mut sim,
            BuildCmd::Undo {
                handle,
                ids: vec![id],
                group_id: Uuid::nil(),
            },
        );
        let o = world.objects.get(idx).unwrap();
        assert!(
            o.scale.abs_diff_eq(original.2, 1e-4),
            "first Ctrl+Z must restore the original, not walk a restatement {:?}",
            o.scale
        );
        apply(
            &mut world,
            &mut sim,
            BuildCmd::Undo {
                handle,
                ids: vec![id],
                group_id: Uuid::nil(),
            },
        );
        let o = world.objects.get(idx).unwrap();
        assert!(
            o.scale.abs_diff_eq(original.2, 1e-4),
            "a second Ctrl+Z must not walk a restatement {:?}",
            o.scale
        );
    }
}

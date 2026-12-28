// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   [Firestorm] llcorehttp/_httppolicy.cpp, llcorehttp/_httppolicy.h,
//     newview/llaisapi.cpp, newview/llaisapi.h, llinventory/llinventory.cpp,
//     llinventory/llinventorydefines.h, newview/llinventorymodel.cpp,
//     newview/llinventorymodel.h, llinventory/llinventorysettings.cpp,
//     llinventory/llinventorysettings.h, newview/lllandmarkactions.cpp,
//     newview/lllandmarkactions.h, llinventory/llnotecard.cpp,
//     llinventory/llnotecard.h, newview/llpreviewnotecard.cpp,
//     newview/llpreviewnotecard.h, newview/llpreviewscript.cpp,
//     newview/llpreviewscript.h, llinventory/llsaleinfo.cpp,
//     llinventory/llsaleinfo.h, newview/llsidepaneliteminfo.cpp,
//     newview/llsidepaneliteminfo.h, llcommon/llstreamtools.cpp,
//     newview/llviewerassetstorage.cpp, newview/llviewerassetstorage.h,
//     newview/llviewerassetupload.cpp, newview/llviewerassetupload.h,
//     newview/llviewerinventory.cpp, newview/llviewerinventory.h,
//     llappearance/llwearabletype.cpp, llappearance/llwearabletype.h
//     Copyright (C) 2010-2026, Linden Research, Inc.
//     originally LGPL 2.1 only
//     with changes by Ansariel Hiller (FS:Ansariel UDP-Msg, inventory over
//     UDP for OpenSim)
//   [Second Life viewer] newview/llappcorehttp.cpp
//     Copyright (C) 2012-2014, Linden Research, Inc.
//     originally LGPL 2.1 only
//   [Second Life viewer] newview/llviewerassetstorage.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Inventory mutations following AISAPI::{CreateInventory, UpdateItem,
//! UpdateCategory, RemoveItem, RemoveCategory, PurgeDescendents} and
//! copy_inventory_item (Firestorm indra/newview, originally LGPL 2.1).
//! Parent changes use LLViewerInventory{Item,Category}::updateParentOnServer
//! (llviewerinventory.cpp): reliable UDP, never an AIS parent_id PATCH.

use super::{FolderContents, InvItem};
use aurora_llsd::{Llsd, llsd_map};
use std::collections::HashMap;
use uuid::Uuid;

/// How long a batch's read-back may take, well under the viewer's own wait
/// for its answer (Auto-sort's two minutes).
const READ_BACK_LIMIT: std::time::Duration = std::time::Duration::from_secs(60);

#[derive(Debug, Clone)]
pub struct CopyItem {
    pub item: Uuid,
    pub owner: Uuid,
    pub parent: Uuid,
    pub name: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct InventoryMove {
    pub id: Uuid,
    pub parent: Uuid,
    pub folder: bool,
}

#[derive(Debug, Clone)]
pub enum Operation {
    Folder {
        id: Uuid,
        parent: Uuid,
        name: String,
        type_default: i32,
    },
    Patch {
        id: Uuid,
        folder: bool,
        body: Llsd,
    },
    Links {
        parent: Uuid,
        links: Vec<crate::outfits::OutfitLink>,
    },
    Delete {
        id: Uuid,
        folder: bool,
    },
    Purge(Uuid),
}

/// What the viewer holds of the items and folders a mutation patches. UDP
/// updates carry the whole record, and the simulator keeps what it is told
/// (`HandleUpdateInventoryFolder`, OpenSim's Scene.PacketHandlers.cs): the
/// session must not guess a parent or a type.
#[derive(Debug, Clone, Default)]
pub struct Known {
    pub items: HashMap<Uuid, super::InvItem>,
    pub folders: HashMap<Uuid, super::InvFolder>,
}

/// One inventory change over the reliable circuit, for grids without AIS,
/// as the Legacy Viewer's `[UDP-Msg]` paths in llviewerinventory.cpp send it.
#[derive(Debug, Clone, PartialEq)]
pub enum UdpEdit {
    CreateFolder {
        id: Uuid,
        parent: Uuid,
        name: String,
        type_default: i8,
    },
    UpdateFolder {
        id: Uuid,
        parent: Uuid,
        name: String,
        type_default: i8,
    },
    UpdateItem(Box<super::InvItem>),
    Link {
        parent: Uuid,
        target: Uuid,
        name: String,
        desc: String,
        folder: bool,
        inv_type: i8,
    },
    RemoveItem(Uuid),
    RemoveFolder(Uuid),
    Purge(Uuid),
}

/// Items read back fifty to a `FetchInventory2` request, one request at a
/// time (LLInventoryModel::fetchItemHttp): a batch of two hundred moves is
/// four requests, never two hundred.
/// Also returns the items a successful answer left out (never those of a
/// request that failed: a busy server is waited for, not given up on).
async fn read_items_in_bulk(http: &reqwest::Client, fetch: &str, owner: Uuid, ids: &[Uuid]) -> (super::ais::ItemReads, Vec<Uuid>) {
    let mut reads = super::ais::ItemReads::default();
    let mut omitted = Vec::new();
    for chunk in ids.chunks(50) {
        let body = super::fetch_items_body(chunk, owner);
        match crate::caps::post_llsd_as(http, fetch, &body, crate::probe::HttpKind::Inventory).await {
            Ok(answer) => {
                let read = super::item_reads(&answer, chunk);
                reads.items.extend(read.items);
                // left out of an answer is weaker than a 404: read again,
                // never taken as deleted (the batch would count it done)
                omitted.extend_from_slice(&read.missing);
                reads.failed.extend(read.missing);
                reads.failed.extend(read.failed);
            }
            Err(error) => {
                log::warn!("auto-sort read-back: {error}");
                reads.failed.extend_from_slice(chunk);
            }
        }
    }
    (reads, omitted)
}

/// Waits until a folder made over the circuit shows in its parent. The
/// simulator handles inventory packets on several threads, and files an item
/// whose folder does not exist yet in a default folder without a word
/// (`Scene.AddInventoryItem`, OpenSim's Scene.Inventory.cs). The Legacy Viewer
/// fills a new folder from the creation's callback; UDP has no answer, so the
/// fetch service stands in for it.
pub(crate) async fn folder_landed(http: &reqwest::Client, fetch_cap: &str, owner: Uuid, parent: Uuid, folder: Uuid) -> bool {
    const RETRIES: u32 = 6;
    for attempt in 0..=RETRIES {
        let body = super::fetch_request_body(&[parent], owner);
        if let Ok(doc) = crate::caps::post_llsd(http, fetch_cap, &body).await
            && super::parse_fetch_response(&doc)
                .iter()
                .any(|contents| contents.folders.iter().any(|f| f.id == folder))
        {
            return true;
        }
        if attempt < RETRIES {
            tokio::time::sleep(std::time::Duration::from_millis(100 << attempt.min(3))).await;
        }
    }
    false
}

/// LLInventoryModel::createNewCategory without AIS (createNewCategoryCoro):
/// the region's `CreateInventoryCategory` capability, whose answer is the
/// folder; only without it, CreateInventoryFolder over the circuit, which
/// has no answer, so the fetch service confirms it (`folder_landed`). The
/// folder's id, as the server made it; None when it was not confirmed.
///
/// `announce` gets the folder as soon as it is confirmed, before anything
/// is put in it: createNewCategoryCoro adds it to the inventory model at
/// once, and an item arriving for a folder the viewer does not know is
/// filed in Lost And Found (LLInventoryModel::updateItem).
#[allow(clippy::too_many_arguments)]
pub(crate) async fn create_folder_without_ais<E, EFut>(
    http: &reqwest::Client,
    create_cap: Option<&str>,
    fetch_cap: &str,
    owner: Uuid,
    id: Uuid,
    parent: Uuid,
    name: &str,
    type_default: i8,
    send_edit: &mut E,
    announce: &(dyn Fn(super::InvFolder) + Sync),
) -> Result<Option<Uuid>, String>
where
    E: FnMut(UdpEdit) -> EFut,
    EFut: std::future::Future<Output = Result<(), String>>,
{
    let made = if let Some(cap) = create_cap {
        let body = llsd_map! {
            "folder_id" => id, "parent_id" => parent, "type" => i32::from(type_default), "name" => name,
        };
        let Ok(reply) = crate::caps::post_llsd(http, cap, &body).await else {
            return Ok(None);
        };
        Some(reply["folder_id"].as_uuid()).filter(|folder| !folder.is_nil())
    } else {
        send_edit(UdpEdit::CreateFolder {
            id,
            parent,
            name: name.to_owned(),
            type_default,
        })
        .await?;
        folder_landed(http, fetch_cap, owner, parent, id).await.then_some(id)
    };
    if let Some(folder) = made {
        announce(super::InvFolder {
            id: folder,
            parent,
            name: name.to_owned(),
            type_default: i32::from(type_default),
            version: 1,
            ..Default::default()
        });
    }
    Ok(made)
}

/// `op` with the folders made before it under the ids the server gave them.
fn remap(op: &Operation, created: &HashMap<Uuid, Uuid>) -> Operation {
    let at = |id: &Uuid| created.get(id).copied().unwrap_or(*id);
    let mut op = op.clone();
    match &mut op {
        Operation::Folder { parent, .. } | Operation::Links { parent, .. } => *parent = at(parent),
        Operation::Patch { id, body, .. } => {
            *id = at(id);
            if body.has("parent_id") {
                let parent = at(&body["parent_id"].as_uuid());
                if let Llsd::Map(fields) = body {
                    fields.insert("parent_id".into(), parent.into());
                }
            }
        }
        Operation::Delete { id, .. } | Operation::Purge(id) => *id = at(id),
    }
    op
}

fn not_on_this_grid() -> String {
    aurora_i18n::tr!("session-inventory-change-not-supported-on-this-grid").into()
}

/// Whether an item field of an AIS patch fits in `UpdateInventoryItem`
/// (LLViewerInventoryItem::packMessage, indra/newview/llviewerinventory.cpp):
/// the permission masks the properties change (LLSidepanelItemInfo::
/// updatePermissions), the sale info (updateSaleInfo) and the flags they set.
/// Numbers must be integers: `as_u32` / `as_i32` read anything else as 0,
/// which would clear every flag or put the item off sale.
fn udp_item_field(key: &str, value: &Llsd) -> bool {
    let integer = |value: &Llsd| matches!(value, Llsd::Integer(_));
    let only = |keys: &[&str]| {
        value
            .as_map()
            .is_some_and(|fields| fields.keys().all(|key| keys.contains(&key.as_str())))
    };
    match key {
        "flags" => integer(value),
        "permissions" => only(&["next_owner_mask", "group_mask", "everyone_mask"]),
        // LLSaleInfo::EForSale: FS_NOT, FS_ORIGINAL, FS_COPY, FS_CONTENTS
        "sale_info" => {
            only(&["sale_type", "sale_price"])
                && (!value.has("sale_type") || integer(&value["sale_type"]) && (0..=3).contains(&value["sale_type"].as_i32()))
        }
        _ => false,
    }
}

/// The UDP messages of an operation, moves apart. AIS metadata (favorites,
/// thumbnails) has no message: such a change fails rather than half apply.
pub(crate) fn udp_edits(op: &Operation, known: &Known) -> Result<Vec<UdpEdit>, String> {
    Ok(match op {
        Operation::Folder {
            id,
            parent,
            name,
            type_default,
        } => vec![UdpEdit::CreateFolder {
            id: *id,
            parent: *parent,
            name: folder_name(name),
            type_default: *type_default as i8,
        }],
        Operation::Patch { id, folder, body } => {
            let Some(fields) = body.as_map() else {
                return Err(not_on_this_grid());
            };
            if fields
                .iter()
                .any(|(key, value)| !matches!(key.as_str(), "parent_id" | "name" | "desc") && (*folder || !udp_item_field(key, value)))
            {
                return Err(not_on_this_grid());
            }
            if !fields.keys().any(|key| key != "parent_id") {
                return Ok(Vec::new());
            }
            // the move comes after this update: send the parent it will have
            let parent = fields.contains_key("parent_id").then(|| body["parent_id"].as_uuid());
            let name = fields.contains_key("name").then(|| body["name"].to_string_value());
            if *folder {
                let Some(known) = known.folders.get(id) else {
                    return Err(not_on_this_grid());
                };
                vec![UdpEdit::UpdateFolder {
                    id: *id,
                    parent: parent.unwrap_or(known.parent),
                    name: name.unwrap_or_else(|| known.name.clone()),
                    type_default: known.type_default as i8,
                }]
            } else {
                let Some(known) = known.items.get(id) else {
                    return Err(not_on_this_grid());
                };
                let mut item = known.clone();
                if let Some(parent) = parent {
                    item.parent = parent;
                }
                if let Some(name) = name {
                    item.name = name;
                }
                if fields.contains_key("desc") {
                    item.desc = body["desc"].to_string_value();
                }
                // update_inventory_item's [UDP-Msg] branch sends the whole
                // item: what the patch leaves out stays as the viewer holds it
                let (masks, sale) = (&body["permissions"], &body["sale_info"]);
                for (key, mask) in [
                    ("next_owner_mask", &mut item.next_owner_mask),
                    ("group_mask", &mut item.group_mask),
                    ("everyone_mask", &mut item.everyone_mask),
                ] {
                    if masks.has(key) {
                        *mask = masks[key].as_u32();
                    }
                }
                if sale.has("sale_type") {
                    item.sale_type = sale["sale_type"].as_i32() as u8;
                }
                if sale.has("sale_price") {
                    item.sale_price = sale["sale_price"].as_i32();
                }
                if fields.contains_key("flags") {
                    item.flags = body["flags"].as_u32();
                }
                vec![UdpEdit::UpdateItem(Box::new(item))]
            }
        }
        Operation::Links { parent, links } => links
            .iter()
            .map(|link| UdpEdit::Link {
                parent: *parent,
                target: link.target,
                name: link.name.clone(),
                desc: link.desc.clone(),
                folder: link.folder,
                inv_type: link.inv_type as i8,
            })
            .collect(),
        // remove_inventory_category's [UDP-Msg] branch: "RemoveInventoryFolder
        // does not remove children, so must clear descendents first"
        Operation::Delete { id, folder: true } => vec![UdpEdit::Purge(*id), UdpEdit::RemoveFolder(*id)],
        Operation::Delete { id, folder: false } => vec![UdpEdit::RemoveItem(*id)],
        Operation::Purge(id) => vec![UdpEdit::Purge(*id)],
    })
}

#[derive(Debug, Clone, Default)]
pub struct Mutation {
    pub operations: Vec<Operation>,
    pub copies: Vec<CopyItem>,
    pub refresh: Vec<Uuid>,
    pub removed: Vec<Uuid>,
    /// Filled by the viewer as the command leaves, for grids without AIS.
    pub known: Known,
    /// Interactive inventory commands can display AIS-created folders before
    /// fetching their contents. Dependent construction jobs keep readback.
    pub defer_folder_contents: bool,
    /// A batch of new folders and moves (Auto-sort): each moved entry is
    /// read back by itself (AIS item and category records), never its
    /// destination's whole contents, which grow to thousands of entries over
    /// a large run and would be sent again with every batch.
    pub confirm_each: bool,
    /// The `FetchInventory2` capability, set by the session for a
    /// `confirm_each` batch: its items are read back fifty to a request
    /// (LLInventoryModel::fetchItemHttp), not one request each.
    pub confirm_with: Option<String>,
}

impl Mutation {
    pub fn move_only(&self) -> bool {
        !self.operations.is_empty() && self.operations.len() <= 2048 && !self.refresh.is_empty() && self.copies.is_empty() && self.operations.iter().all(|op| {
            matches!(op, Operation::Patch { body, .. } if body.as_map().is_some_and(|m| m.len() == 1 && m.contains_key("parent_id")))
        })
    }
}

#[derive(Debug, Clone)]
pub struct Reply {
    pub contents: Vec<FolderContents>,
    /// Empty folders whose creation was acknowledged by AIS.
    pub folders: Vec<super::InvFolder>,
    /// Reliable moves have been queued; server updates reconcile them later.
    pub moves_queued: bool,
    /// Folders to reload if a mutation partially fails, including empty children.
    pub refresh: Vec<Uuid>,
    pub copies: Vec<CopyItem>,
    pub removed: Vec<Uuid>,
    pub created: HashMap<Uuid, Uuid>,
    /// The moved entries as the server now has them (`confirm_each`), for
    /// the inventory to place them without reading their folders.
    pub moved_items: Vec<super::InvItem>,
    pub moved_folders: Vec<super::InvFolder>,
    /// Moves of a `confirm_each` batch the server did not show at their
    /// destination: the batch is answered with what it read (the server's
    /// records, applied as they are) and these are not counted as done.
    pub unconfirmed: Vec<Uuid>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    Updating,
    Copying,
    Verifying,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Progress {
    pub phase: Phase,
    pub completed: usize,
    pub total: usize,
}

pub fn metadata_favorite(on: bool) -> Llsd {
    llsd_map! { "favorite" => if on { llsd_map! { "toggled" => true } } else { Llsd::default() } }
}

pub fn metadata_thumbnail(id: Uuid) -> Llsd {
    llsd_map! { "thumbnail" => if id.is_nil() { Llsd::default() } else { llsd_map! { "asset_id" => id.to_string() } } }
}

/// LLInventoryObject::correctInventoryName (llinventory.cpp): inventory
/// names are ASCII bytes, without pipes, trimmed and limited to 63 bytes.
pub fn folder_name(name: &str) -> String {
    let ascii: String = name
        .bytes()
        .map(|b| {
            if b == b'|' || ((b as i8) < 32 && b != b'\n') {
                ' '
            } else {
                char::from(b)
            }
        })
        .collect();
    ascii.trim().chars().take(63).collect()
}

/// Sequential operations preserve parent-before-child ordering. Client UUIDs
/// for new folders are replaced with the UUIDs actually assigned by AIS.
pub async fn mutate(http: &reqwest::Client, cap: &str, fetch_cap: &str, owner: Uuid, change: Mutation) -> Result<Reply, String> {
    mutate_with_moves(http, cap, fetch_cap, owner, change, |_| async {
        Err(aurora_i18n::tr!("inventory-move-connection-unavailable").into())
    })
    .await
}

pub(crate) async fn mutate_with_moves<F, Fut>(
    http: &reqwest::Client,
    cap: &str,
    fetch_cap: &str,
    owner: Uuid,
    change: Mutation,
    mut send_move: F,
) -> Result<Reply, String>
where
    F: FnMut(InventoryMove) -> Fut,
    Fut: std::future::Future<Output = Result<(), String>>,
{
    mutate_with_progress(http, cap, fetch_cap, owner, change, &mut send_move, |_| {}, &|_| {}).await
}

/// `announce` gets each folder of a batch confirmed entry by entry
/// (Auto-sort) as soon as AIS made it, as [`create_folder_without_ais`]
/// does: its moves go out before the reply, and a snapshot of another folder
/// read meanwhile must find their new parent known, or the entries are
/// repaired into Lost And Found.
#[allow(clippy::too_many_arguments)]
pub(crate) async fn mutate_with_progress<F, Fut, P>(
    http: &reqwest::Client,
    cap: &str,
    fetch_cap: &str,
    owner: Uuid,
    change: Mutation,
    send_move: F,
    progress: P,
    announce: &(dyn Fn(super::InvFolder) + Sync),
) -> Result<Reply, String>
where
    F: FnMut(InventoryMove) -> Fut,
    Fut: std::future::Future<Output = Result<(), String>>,
    P: FnMut(Progress),
{
    let no_udp: Option<fn(UdpEdit) -> std::future::Ready<Result<(), String>>> = None;
    apply(http, cap, None, fetch_cap, owner, change, send_move, no_udp, progress, announce).await
}

/// The same on a grid without AIS: the changes go over the circuit, and the
/// fetch service confirms them as it does for AIS. New folders go through
/// `create_cap` (CreateInventoryCategory) when the region grants it.
#[allow(clippy::too_many_arguments)]
pub(crate) async fn mutate_udp<F, Fut, E, EFut, P>(
    http: &reqwest::Client,
    create_cap: Option<&str>,
    fetch_cap: &str,
    owner: Uuid,
    change: Mutation,
    send_move: F,
    send_edit: E,
    progress: P,
    announce: &(dyn Fn(super::InvFolder) + Sync),
) -> Result<Reply, String>
where
    F: FnMut(InventoryMove) -> Fut,
    Fut: std::future::Future<Output = Result<(), String>>,
    E: FnMut(UdpEdit) -> EFut,
    EFut: std::future::Future<Output = Result<(), String>>,
    P: FnMut(Progress),
{
    apply(
        http,
        "",
        create_cap,
        fetch_cap,
        owner,
        change,
        send_move,
        Some(send_edit),
        progress,
        announce,
    )
    .await
}

/// What an operation asks of AIS, for the log: its kind and, for a patch,
/// the field names (never their values nor the capability).
fn describe(op: &Operation) -> String {
    match op {
        Operation::Folder { .. } => "create folder".into(),
        Operation::Patch { folder, body, .. } => {
            let fields: Vec<_> = body.as_map().into_iter().flat_map(|m| m.keys().map(String::as_str)).collect();
            format!("patch {} [{}]", if *folder { "category" } else { "item" }, fields.join(", "))
        }
        Operation::Links { links, .. } => format!("create {} link(s)", links.len()),
        Operation::Delete { folder, .. } => format!("delete {}", if *folder { "category" } else { "item" }),
        Operation::Purge(_) => "purge folder".into(),
    }
}

/// One AIS request of a mutation. A refusal stops the mutation; its step and
/// the reply's error fields go to the log, the user sees only the status.
async fn ais(req: reqwest::RequestBuilder, body: &Llsd, (index, total, op): (usize, usize, &Operation)) -> Result<Llsd, String> {
    crate::outfits::send_detailed(req, body).await.map_err(|refusal| {
        log::warn!(
            "inventory operation {}/{total} ({}) failed: HTTP {}, error_code={:?}, error_description={:?}",
            index + 1,
            describe(op),
            refusal.status.map_or_else(|| "no reply".into(), |s| s.to_string()),
            refusal.code,
            refusal.description,
        );
        refusal.message
    })
}

#[allow(clippy::too_many_arguments)]
async fn apply<F, Fut, E, EFut, P>(
    http: &reqwest::Client,
    cap: &str,
    create_cap: Option<&str>,
    fetch_cap: &str,
    owner: Uuid,
    change: Mutation,
    mut send_move: F,
    mut udp: Option<E>,
    mut progress: P,
    announce: &(dyn Fn(super::InvFolder) + Sync),
) -> Result<Reply, String>
where
    F: FnMut(InventoryMove) -> Fut,
    Fut: std::future::Future<Output = Result<(), String>>,
    E: FnMut(UdpEdit) -> EFut,
    EFut: std::future::Future<Output = Result<(), String>>,
    P: FnMut(Progress),
{
    // (a delete-only change may read nothing back: a long purge's pieces
    // are settled by their own answers, never by reading the huge folder
    // they empty)
    let deletes_only = !change.operations.is_empty()
        && change.copies.is_empty()
        && change.operations.iter().all(|op| matches!(op, Operation::Delete { .. }));
    if change.operations.len() > 2048 || change.copies.len() > 2048 || change.refresh.is_empty() && !deletes_only {
        return Err(aurora_i18n::tr!("inventory-operations-the-selection-is-empty-or-too-large").into());
    }
    let cap = cap.trim_end_matches('/');
    let mut created = HashMap::new();
    let mut folders = Vec::new();
    let mut moved = false;
    let resolve = |ids: &HashMap<Uuid, Uuid>, id: Uuid| ids.get(&id).copied().unwrap_or(id);
    for (index, op) in change.operations.iter().enumerate() {
        progress(Progress {
            phase: Phase::Updating,
            completed: index,
            total: change.operations.len(),
        });
        if let Some(send_edit) = udp.as_mut() {
            let requested = op;
            let op = &remap(op, &created);
            if let Operation::Folder {
                parent,
                name,
                type_default,
                ..
            } = op
            {
                let Operation::Folder { id, .. } = requested else {
                    unreachable!("remap keeps the kind")
                };
                let name = folder_name(name);
                let made = create_folder_without_ais(
                    http,
                    create_cap,
                    fetch_cap,
                    owner,
                    *id,
                    *parent,
                    &name,
                    *type_default as i8,
                    send_edit,
                    announce,
                )
                .await?;
                let Some(actual) = made else {
                    return Err(aurora_i18n::tr!("inventory-operations-the-server-did-not-confirm-the-new-folder-reload").into());
                };
                created.insert(*id, actual);
                folders.push(super::InvFolder {
                    id: actual,
                    parent: *parent,
                    name,
                    type_default: *type_default,
                    version: 1,
                    ..Default::default()
                });
                continue;
            }
            for edit in udp_edits(op, &change.known)? {
                send_edit(edit).await?;
            }
            // a new folder went its own way above
            match op {
                Operation::Patch { id, folder, body } if body.has("parent_id") => {
                    let parent = body["parent_id"].as_uuid();
                    if id.is_nil() || parent.is_nil() {
                        return Err(aurora_i18n::tr!("inventory-move-invalid-target").into());
                    }
                    send_move(InventoryMove {
                        id: *id,
                        parent,
                        folder: *folder,
                    })
                    .await?;
                    moved = true;
                }
                _ => {}
            }
            continue;
        }
        let step = (index, change.operations.len(), op);
        match op {
            Operation::Folder {
                id,
                parent,
                name,
                type_default,
            } => {
                let parent = resolve(&created, *parent);
                let body = llsd_map! { "categories" => Llsd::Array(vec![llsd_map! {
                    "category_id" => Uuid::nil(), "parent_id" => parent, "name" => folder_name(name), "type_default" => *type_default,
                }]) };
                let reply = ais(http.post(format!("{cap}/category/{parent}?tid={}", Uuid::new_v4())), &body, step).await?;
                let actual = reply["_created_categories"].at(0).as_uuid();
                if actual.is_nil() {
                    return Err(aurora_i18n::tr!("inventory-operations-the-server-did-not-confirm-the-new-folder-reload").into());
                }
                created.insert(*id, actual);
                let folder = super::InvFolder {
                    id: actual,
                    parent,
                    name: folder_name(name),
                    type_default: *type_default,
                    version: 1,
                    ..Default::default()
                };
                if change.confirm_each {
                    announce(folder.clone());
                }
                folders.push(folder);
            }
            Operation::Patch { id, folder, body } => {
                let id = resolve(&created, *id);
                let Some(mut fields) = body.as_map().cloned() else {
                    return Err(aurora_i18n::tr!("inventory-operations-the-selection-is-empty-or-too-large").into());
                };
                if let Some(parent) = fields.remove("parent_id") {
                    let parent = resolve(&created, parent.as_uuid());
                    if id.is_nil() || parent.is_nil() {
                        return Err(aurora_i18n::tr!("inventory-move-invalid-target").into());
                    }
                    send_move(InventoryMove {
                        id,
                        parent,
                        folder: *folder,
                    })
                    .await?;
                    moved = true;
                }
                if !fields.is_empty() {
                    let kind = if *folder { "category" } else { "item" };
                    ais(http.patch(format!("{cap}/{kind}/{id}")), &Llsd::Map(fields), step).await?;
                }
            }
            Operation::Links { parent, links } => {
                let parent = resolve(&created, *parent);
                let body = llsd_map! { "links" => crate::outfits::links_body(links) };
                let response = ais(http.post(format!("{cap}/category/{parent}?tid={}", Uuid::new_v4())), &body, step).await?;
                if response["_created_items"].as_array().len() < links.len()
                    || response["_created_items"].as_array().iter().any(|id| id.as_uuid().is_nil())
                {
                    return Err(aurora_i18n::tr!("inventory-operations-the-server-did-not-confirm-link-creation-no-old").into());
                }
            }
            Operation::Delete { id, folder } => {
                let kind = if *folder { "category" } else { "item" };
                // (already gone, 410 GONE: the delete is done, as
                // llaisapi.cpp's AISAPI::InvokeAISCommandCoro takes it. A
                // piece of a long purge whose answer was lost, or that failed
                // after deleting part of it, is sent again and settles at
                // once. A 404 is no proof: a capability gone stale after a
                // teleport answers it too)
                match crate::outfits::send_detailed(http.delete(format!("{cap}/{kind}/{id}")), &Llsd::new_map()).await {
                    Err(refusal) if refusal.status == Some(410) => {
                        log::debug!("inventory delete of {kind} {id}: already gone");
                    }
                    Err(refusal) => {
                        log::warn!(
                            "inventory operation {}/{} ({}) failed: HTTP {}, error_code={:?}, error_description={:?}",
                            step.0 + 1,
                            step.1,
                            describe(step.2),
                            refusal.status.map_or_else(|| "no reply".into(), |s| s.to_string()),
                            refusal.code,
                            refusal.description,
                        );
                        return Err(refusal.message);
                    }
                    Ok(_) => {}
                }
            }
            Operation::Purge(id) => {
                ais(http.delete(format!("{cap}/category/{id}/children")), &Llsd::new_map(), step).await?;
            }
        }
    }
    let mut refresh: Vec<_> = change.refresh.into_iter().map(|id| resolve(&created, id)).collect();
    refresh.sort();
    refresh.dedup();
    let copies: Vec<_> = change
        .copies
        .into_iter()
        .map(|mut c| {
            c.parent = resolve(&created, c.parent);
            c
        })
        .collect();
    if (change.defer_folder_contents || !copies.is_empty())
        && (!copies.is_empty() || !change.operations.is_empty())
        && change.operations.iter().all(|op| matches!(op, Operation::Folder { .. }))
    {
        // AIS already returned every new folder ID. Item callbacks populate
        // the folders; neither an initial nor a final snapshot gates the copy.
        return Ok(Reply {
            contents: Vec::new(),
            folders,
            moves_queued: false,
            refresh,
            copies,
            removed: change.removed,
            created,
            moved_items: Vec::new(),
            moved_folders: Vec::new(),
            unconfirmed: Vec::new(),
        });
    }
    progress(Progress {
        phase: Phase::Verifying,
        completed: 0,
        total: refresh.len(),
    });
    // Auto-sort's batches: each moved entry read back by itself
    if change.confirm_each
        && udp.is_none()
        && change.operations.iter().all(|op| {
            matches!(op, Operation::Folder { .. })
                || matches!(op, Operation::Patch { body, .. } if body.as_map().is_some_and(|m| m.len() == 1 && m.contains_key("parent_id")))
        })
    {
        let expected: Vec<(Uuid, bool, Uuid)> = change
            .operations
            .iter()
            .filter_map(|op| match op {
                Operation::Patch { id, folder, body } => {
                    Some((resolve(&created, *id), *folder, resolve(&created, body["parent_id"].as_uuid())))
                }
                _ => None,
            })
            .collect();
        let wanted: HashMap<Uuid, Uuid> = expected.iter().map(|(id, _, parent)| (*id, *parent)).collect();
        let mut items: Vec<Uuid> = expected.iter().filter(|(_, folder, _)| !folder).map(|(id, _, _)| *id).collect();
        let mut moved: Vec<Uuid> = expected.iter().filter(|(_, folder, _)| *folder).map(|(id, _, _)| *id).collect();
        // the server's latest record of each entry read, placed or not: the
        // inventory takes them as they are (an entry still in its folder is
        // shown there again, never left where it was only sent)
        let mut item_records: HashMap<Uuid, super::InvItem> = HashMap::new();
        let mut folder_records: HashMap<Uuid, super::InvFolder> = HashMap::new();
        // (the whole read-back ends well before the viewer gives the batch
        // up, so its answer always settles the batch; what is not read by
        // then is answered as unconfirmed)
        let deadline = tokio::time::Instant::now() + READ_BACK_LIMIT;
        // (an item a FetchInventory2 answer leaves out twice is given up:
        // deleted meanwhile, or not readable there; never retried for half
        // a minute)
        let mut omitted: HashMap<Uuid, u32> = HashMap::new();
        let mut given_up: Vec<Uuid> = Vec::new();
        for attempt in 0..=5u32 {
            // (items and folders each within the deadline: what one read
            // gave is kept when the other runs out of time)
            let items_read = async {
                match change.confirm_with.as_deref() {
                    Some(fetch) => read_items_in_bulk(http, fetch, owner, &items).await,
                    None => (super::ais::read_items(http, cap, owner, &items).await, Vec::new()),
                }
            };
            let Ok((mut read_items, left_out)) = tokio::time::timeout_at(deadline, items_read).await else {
                log::warn!("inventory: the read-back of a move ran out of time");
                break;
            };
            let read_folders = match tokio::time::timeout_at(deadline, super::ais::read_folders(http, cap, &moved)).await {
                Ok(read) => read,
                Err(_) => {
                    log::warn!("inventory: the read-back of a move ran out of time");
                    for it in read_items.items {
                        item_records.insert(it.id, it);
                    }
                    break;
                }
            };
            // (an AIS read's 404 is no proof a moved item is gone, a stale
            // capability answers it too: read again, never counted as done)
            read_items.failed.extend(std::mem::take(&mut read_items.missing));
            // a read the server did not answer (busy, throttled): the next
            // attempt waits longer, never hammering it
            let refused = !read_items.failed.is_empty() || read_folders.len() < moved.len();
            for it in read_items.items {
                item_records.insert(it.id, it);
            }
            for f in read_folders {
                folder_records.insert(f.id, f);
            }
            for id in &left_out {
                *omitted.entry(*id).or_default() += 1;
            }
            // only what is not placed yet is read again
            items.retain(|id| item_records.get(id).is_none_or(|it| Some(&it.parent) != wanted.get(id)));
            moved.retain(|id| folder_records.get(id).is_none_or(|f| Some(&f.parent) != wanted.get(id)));
            given_up.extend(items.iter().copied().filter(|id| omitted.get(id).is_some_and(|n| *n >= 2)));
            items.retain(|id| omitted.get(id).is_none_or(|n| *n < 2));
            if items.is_empty() && moved.is_empty() || attempt == 5 {
                break;
            }
            // a move can show a moment after its request: read again, never
            // write again
            let pause = std::time::Duration::from_millis(if refused { 1000 } else { 200 } << attempt.min(3));
            if tokio::time::Instant::now() + pause >= deadline {
                break;
            }
            tokio::time::sleep(pause).await;
        }
        return Ok(Reply {
            contents: Vec::new(),
            folders,
            moves_queued: false,
            refresh,
            copies,
            removed: change.removed,
            created,
            moved_items: item_records.into_values().collect(),
            moved_folders: folder_records.into_values().collect(),
            unconfirmed: items.into_iter().chain(moved).chain(given_up).collect(),
        });
    }
    let mut contents = Vec::new();
    let favorite_changed = change
        .operations
        .iter()
        .any(|op| matches!(op, Operation::Patch { body, .. } if body.has("favorite")));
    let thumbnail_changed = change
        .operations
        .iter()
        .any(|op| matches!(op, Operation::Patch { body, .. } if body.has("thumbnail")));
    // (no answer comes on the circuit: a read shows when a change landed)
    let retries = if udp.is_some() || moved || !created.is_empty() || favorite_changed || thumbnail_changed {
        5
    } else {
        0
    };
    for attempt in 0..=retries {
        contents.clear();
        let mut complete = true;
        for chunk in refresh.chunks(16) {
            let fetched = if favorite_changed || thumbnail_changed {
                // Every sibling's metadata must come from AIS. Overlaying only
                // this mutation onto a legacy listing erases earlier favorites
                // and thumbnails. Thumbnail confirmation must observe its UUID
                // through AIS, allowing propagation delay without another write.
                match super::ais::fetch_folders(http, cap, owner, chunk).await {
                    Ok(fetched) => fetched,
                    Err(_) if thumbnail_changed && attempt < retries => {
                        complete = false;
                        break;
                    }
                    Err(_) if thumbnail_changed => return Err(aurora_i18n::tr!("inventory-thumbnail-save-not-confirmed").into()),
                    Err(_) => return Err(aurora_i18n::tr!("inventory-operations-change-sent-but-could-not-read-it-back-reload").into()),
                }
            } else {
                let doc = crate::caps::post_llsd(http, fetch_cap, &super::fetch_request_body(chunk, owner))
                    .await
                    .map_err(|_| aurora_i18n::tr!("inventory-operations-change-sent-but-could-not-read-it-back-reload").to_owned())?;
                super::parse_fetch_response(&doc)
            };
            complete &= chunk.iter().all(|id| fetched.iter().any(|c| c.folder_id == *id && c.version >= 0));
            contents.extend(fetched);
        }
        if complete && confirmed(&change.operations, &created, &contents) {
            break;
        }
        if attempt == retries {
            for operation in &change.operations {
                if let Operation::Patch { id, folder, body } = operation
                    && body.has("favorite")
                {
                    let id = resolve(&created, *id);
                    let observed = if *folder {
                        contents.iter().flat_map(|c| &c.folders).find(|f| f.id == id).map(|f| f.favorite)
                    } else {
                        contents.iter().flat_map(|c| &c.items).find(|it| it.id == id).map(|it| it.favorite)
                    };
                    log::warn!(
                        "inventory favorite confirmation failed: folder={folder}, expected={}, observed={observed:?}",
                        body["favorite"]["toggled"].as_bool()
                    );
                }
            }
            return Err(if thumbnail_changed {
                aurora_i18n::tr!("inventory-thumbnail-save-not-confirmed").into()
            } else if complete {
                aurora_i18n::tr!("inventory-operations-the-server-did-not-confirm-every-change-the-folders").into()
            } else {
                aurora_i18n::tr!("inventory-operations-read-back-incomplete-reload-inventory-before-trying-again").into()
            });
        }
        // AIS creation/metadata and reliable UDP moves can become visible to
        // the fetch service after the first HTTP read. Retry reads, never writes.
        tokio::time::sleep(std::time::Duration::from_millis(200 << attempt.min(3))).await;
    }
    // Parent metadata must precede its descendants (including new folders).
    sort_contents_parent_first(&mut contents);
    Ok(Reply {
        contents,
        folders,
        moves_queued: false,
        refresh,
        copies,
        removed: change.removed,
        created,
        moved_items: Vec::new(),
        moved_folders: Vec::new(),
        unconfirmed: Vec::new(),
    })
}

fn sort_contents_parent_first(contents: &mut [FolderContents]) {
    // HTTP responses (including separate chunks) can list a deep descendant
    // before the snapshot that introduces its folder to the inventory model.
    let parents: HashMap<_, _> = contents
        .iter()
        .flat_map(|c| c.folders.iter().filter(|f| f.id != c.folder_id).map(|f| (f.id, f.parent)))
        .collect();
    contents.sort_by_cached_key(|c| {
        let mut id = c.folder_id;
        let mut depth = 0;
        // Bound traversal so malformed network parent cycles cannot hang it.
        for _ in 0..=parents.len() {
            let Some(parent) = parents.get(&id) else { break };
            depth += 1;
            id = *parent;
        }
        depth
    });
}

fn confirmed(operations: &[Operation], created: &HashMap<Uuid, Uuid>, contents: &[FolderContents]) -> bool {
    let resolve = |id: Uuid| created.get(&id).copied().unwrap_or(id);
    let item = |id| contents.iter().flat_map(|c| &c.items).find(|it| it.id == id);
    let folder = |id| contents.iter().flat_map(|c| &c.folders).find(|f| f.id == id);
    // An element can move twice in one operation (ungroup / marketplace).
    // Verify the final value of each patched field rather than an intermediate one.
    let mut patches = HashMap::<(Uuid, bool), aurora_llsd::Map>::new();
    for op in operations {
        match op {
            Operation::Patch { id, folder, body } => {
                let Some(fields) = body.as_map() else {
                    return false;
                };
                patches.entry((resolve(*id), *folder)).or_default().extend(fields.clone());
            }
            Operation::Folder {
                id,
                parent,
                name,
                type_default,
            } => {
                if !folder(resolve(*id))
                    .is_some_and(|f| f.parent == resolve(*parent) && f.name == folder_name(name) && f.type_default == *type_default)
                {
                    return false;
                }
            }
            Operation::Links { parent, links } => {
                if !links.iter().all(|l| {
                    contents
                        .iter()
                        .filter(|c| c.folder_id == resolve(*parent))
                        .flat_map(|c| &c.items)
                        // the name as it was sent (`links_body`, the UDP
                        // LinkInventoryItem): a name outside plain ASCII
                        // otherwise never reads back the same
                        .any(|it| {
                            it.asset_id == l.target
                                && it.asset_type == if l.folder { 25 } else { 24 }
                                && (it.name == l.name || it.name == crate::outfits::link_name(&l.name))
                        })
                }) {
                    return false;
                }
            }
            Operation::Delete { id, .. } => {
                if item(*id).is_some() || folder(*id).is_some() {
                    return false;
                }
            }
            Operation::Purge(id) => {
                if !contents
                    .iter()
                    .any(|c| c.folder_id == *id && c.items.is_empty() && c.folders.is_empty())
                {
                    return false;
                }
            }
        }
    }
    for ((id, is_folder), fields) in patches {
        let body = Llsd::Map(fields);
        let observed = if is_folder {
            let Some(f) = folder(id) else {
                return false;
            };
            llsd_map! { "name" => f.name.clone(), "parent_id" => f.parent, "favorite" => metadata_favorite(f.favorite)["favorite"].clone(),
            "thumbnail" => metadata_thumbnail(f.thumbnail)["thumbnail"].clone() }
        } else {
            let Some(it) = item(id) else {
                return false;
            };
            llsd_map! { "name" => it.name.clone(), "desc" => it.desc.clone(), "parent_id" => it.parent, "linked_id" => it.asset_id,
            "favorite" => metadata_favorite(it.favorite)["favorite"].clone(), "thumbnail" => metadata_thumbnail(it.thumbnail)["thumbnail"].clone(),
            "flags" => it.flags as i32,
            "permissions" => llsd_map! { "next_owner_mask" => it.next_owner_mask as i32, "group_mask" => it.group_mask as i32, "everyone_mask" => it.everyone_mask as i32 },
            "sale_info" => llsd_map! { "sale_type" => i32::from(it.sale_type), "sale_price" => it.sale_price } }
        };
        for (key, value) in body.as_map().into_iter().flatten() {
            if key == "parent_id" {
                if observed[key.as_str()].as_uuid() != resolve(value.as_uuid()) {
                    return false;
                }
            } else if key == "permissions" {
                if !value
                    .as_map()
                    .into_iter()
                    .flatten()
                    .all(|(key, value)| observed["permissions"][key.as_str()] == *value)
                {
                    return false;
                }
            } else if key == "flags" {
                // the sent bits are set: the server may add its own (an
                // object's slam and overwrite flags, llinventorydefines.h)
                let (sent, held) = (value.as_u32(), observed["flags"].as_u32());
                if held & sent != sent {
                    return false;
                }
            } else if observed[key.as_str()] != *value {
                return false;
            }
        }
    }
    true
}

/// Names and types of the Firestorm create menus (LLWearableType / LLSettingsType).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NewItem {
    Script,
    Note,
    Gesture,
    Material,
    Wearable(u8),
    Settings(u8),
    /// AT_LANDMARK / IT_LANDMARK: the server writes the asset from the
    /// agent's position (LLLandmarkActions::createLandmarkHere).
    Landmark,
}

impl NewItem {
    pub fn types(self) -> (i8, i8, u8) {
        match self {
            Self::Script => (10, 10, 255),
            Self::Landmark => (3, 3, 255),
            Self::Note => (7, 7, 255),
            Self::Gesture => (21, 20, 255),
            Self::Material => (57, 26, 255),
            Self::Wearable(kind) => (if kind < 4 { 13 } else { 5 }, 18, kind),
            Self::Settings(kind) => (56, 25, kind),
        }
    }
}

pub fn item_from_udp(it: &aurora_msg::msgs::update_create_inventory_item::InventoryData) -> InvItem {
    InvItem {
        id: it.item_id,
        parent: it.folder_id,
        asset_id: it.asset_id,
        name: aurora_msg::field_str(&it.name),
        desc: aurora_msg::field_str(&it.description),
        asset_type: i32::from(it.type_),
        inv_type: i32::from(it.inv_type),
        flags: it.flags,
        creator: it.creator_id,
        owner: it.owner_id,
        created_at: i64::from(it.creation_date),
        base_mask: it.base_mask,
        owner_mask: it.owner_mask,
        group_mask: it.group_mask,
        everyone_mask: it.everyone_mask,
        next_owner_mask: it.next_owner_mask,
        group_id: it.group_id,
        group_owned: it.group_owned,
        sale_type: it.sale_type,
        sale_price: it.sale_price,
        ..Default::default()
    }
}

/// LLInventoryItem::getCRC32 (a wrapping checksum, not a polynomial CRC).
pub fn checksum(it: &InvItem) -> u32 {
    checksum_in_folder(it, it.parent)
}

/// Rez can override the wire folder without mutating inventory metadata.
pub(crate) fn checksum_in_folder(it: &InvItem, folder: Uuid) -> u32 {
    fn uuid_sum(id: Uuid) -> u32 {
        id.as_bytes()
            .as_chunks::<4>()
            .0
            .iter()
            .fold(0u32, |sum, b| sum.wrapping_add(u32::from_le_bytes([b[0], b[1], b[2], b[3]])))
    }
    [
        it.id,
        folder,
        it.creator,
        it.owner,
        it.last_owner,
        it.group_id,
        it.asset_id,
        it.thumbnail,
    ]
    .into_iter()
    .map(uuid_sum)
    .chain([
        it.base_mask,
        it.owner_mask,
        it.everyone_mask,
        it.group_mask,
        it.asset_type as u32,
        it.inv_type as u32,
        it.flags,
        it.sale_price as u32,
        u32::from(it.sale_type).wrapping_mul(0x07073096),
        it.created_at as u32,
    ])
    .fold(0u32, u32::wrapping_add)
}

pub async fn preview(http: &reqwest::Client, cap: &str, kind: &str, asset: Uuid) -> Result<Vec<u8>, String> {
    preview_attempt(http, cap, kind, asset, &PREVIEW_GATE)
        .await
        .map_err(|failure| failure.message)
}

/// [`preview`] with the retries of the Legacy Viewer's asset requests
/// (LLViewerAssetStorage over llcorehttp: HttpPolicy::stageAfterCompletion
/// retries an HttpStatus::isRetryable failure 5 times, 1 s doubling
/// backoff). A gesture loaded at login gave up at its first timeout or 503
/// and stayed inactive for the session (#4178).
pub async fn preview_retried(http: &reqwest::Client, cap: &str, kind: &str, asset: Uuid) -> Result<Vec<u8>, String> {
    preview_with_retries(http, cap, kind, asset, crate::fetch::RetryPolicy::FIRESTORM, &PREVIEW_GATE).await
}

async fn preview_with_retries(
    http: &reqwest::Client,
    cap: &str,
    kind: &str,
    asset: Uuid,
    policy: crate::fetch::RetryPolicy,
    gate: &tokio::sync::Semaphore,
) -> Result<Vec<u8>, String> {
    let mut retry = 0;
    loop {
        match preview_attempt(http, cap, kind, asset, gate).await {
            Ok(bytes) => return Ok(bytes),
            Err(failure) if failure.retryable && retry < policy.retries => {
                log::debug!(
                    "asset {asset} ({kind}): {}, retry {} of {}",
                    failure.message,
                    retry + 1,
                    policy.retries
                );
                tokio::time::sleep(policy.delay(retry, failure.retry_after)).await;
                retry += 1;
            }
            Err(failure) => return Err(failure.message),
        }
    }
}

/// A failed attempt of [`preview`], and whether llcorehttp would try it
/// again (HttpStatus::isRetryable).
struct PreviewFailure {
    message: String,
    retryable: bool,
    retry_after: Option<u64>,
}

impl PreviewFailure {
    fn new(message: impl Into<String>, retryable: bool) -> Self {
        Self {
            message: message.into(),
            retryable,
            retry_after: None,
        }
    }
}

/// ViewerAsset loads of the capabilities client under way at once: the
/// Second Life viewer's asset storage requests go through the 8 connections
/// per host of its texture class (`AP_TEXTURE` in `LLAppCoreHttp::init_data`,
/// llappcorehttp.cpp, used by `LLViewerAssetStorage::assetRequestCoro`).
/// Gestures loaded at login, one request each, opened as many connections
/// at once as there were active gestures: to the asset service on Second
/// Life, to the simulator on grids that serve ViewerAsset there (#3626).
pub(crate) const PREVIEW_SLOTS: usize = 8;

static PREVIEW_GATE: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(PREVIEW_SLOTS);

/// One request of [`preview`], under a slot of `gate` ([`PREVIEW_GATE`];
/// a test passes its own).
async fn preview_attempt(
    http: &reqwest::Client,
    cap: &str,
    kind: &str,
    asset: Uuid,
    gate: &tokio::sync::Semaphore,
) -> Result<Vec<u8>, PreviewFailure> {
    if kind.is_empty() || asset.is_nil() {
        return Err(PreviewFailure::new(
            aurora_i18n::tr!("inventory-operations-this-item-has-no-viewable-contents"),
            false,
        ));
    }
    // held until the body is read, and let go during a retry's wait (the
    // gate is never closed)
    let _slot = gate.acquire().await.ok();
    let url = format!("{cap}{}{kind}={asset}", if cap.contains('?') { "&" } else { "?" });
    let mut response = http
        .get(url)
        .timeout(std::time::Duration::from_secs(30))
        .send()
        .await
        .map_err(|e| {
            PreviewFailure::new(
                aurora_i18n::tr!("inventory-operations-could-not-load-contents"),
                crate::fetch::transport_retryable(&e),
            )
        })?;
    let status = response.status().as_u16();
    if !response.status().is_success() {
        let retry_after = response
            .headers()
            .get(reqwest::header::RETRY_AFTER)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.trim().parse().ok());
        return Err(PreviewFailure {
            message: aurora_i18n::tr!("inventory-operations-contents-unavailable-http", value0 = format!("{status}")),
            retryable: crate::fetch::status_retryable(status),
            retry_after,
        });
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|_| PreviewFailure::new(aurora_i18n::tr!("inventory-operations-read-interrupted"), true))?
    {
        if bytes.len() + chunk.len() > 4 * 1024 * 1024 {
            return Err(PreviewFailure::new(
                aurora_i18n::tr!("inventory-operations-the-contents-exceed-the-maximum-preview-size"),
                false,
            ));
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes)
}

/// The first POST of a content save: a script names its compile target.
fn content_body(item: Uuid, kind: i32, lua: bool) -> Llsd {
    let mut body = llsd_map! { "item_id" => item };
    if kind == 10 {
        let target = if lua {
            crate::scripts::CompileTarget::Luau
        } else {
            crate::scripts::CompileTarget::Mono
        };
        body.insert("target", Llsd::String(target.name().into()));
    }
    body
}

/// What `save_content` refuses in a material before anything is sent: more
/// than 1 MiB, or an asset that does not parse. A new material's upload runs
/// it before its inventory item is created, so a refusal leaves no empty item.
pub fn material_content_check(data: &[u8]) -> Result<(), String> {
    if data.len() > 1024 * 1024 {
        return Err(aurora_i18n::tr!("inventory-operations-the-document-is-too-large").into());
    }
    aurora_assets::parse_material_asset(data).map(|_| ()).map_err(|e| e.to_string())
}

/// LLPreviewNotecard::saveIfNeeded / LLPreviewLSL::saveIfNeeded:
/// capability negotiation, binary POST to the returned uploader, then re-read.
pub async fn save_content(
    http: &reqwest::Client,
    cap: &str,
    fetch: &str,
    owner: Uuid,
    item: Uuid,
    kind: i32,
    data: Vec<u8>,
) -> Result<InvItem, String> {
    save_content_for(http, cap, fetch, owner, item, kind, false, data).await
}

/// [`save_content`], for a script written in Lua when `lua`: compiled for
/// "luau", the only target of a Lua source (LLPreviewLSL::saveIfNeeded).
#[allow(clippy::too_many_arguments)]
pub async fn save_content_for(
    http: &reqwest::Client,
    cap: &str,
    fetch: &str,
    owner: Uuid,
    item: Uuid,
    kind: i32,
    lua: bool,
    data: Vec<u8>,
) -> Result<InvItem, String> {
    if kind == 57 {
        material_content_check(&data)?;
    }
    if data.len() > 1024 * 1024 {
        return Err(aurora_i18n::tr!("inventory-operations-the-document-is-too-large").into());
    }
    if kind == 7 {
        super::notecard::Notecard::decode(&data)?;
    }
    if kind == 21 {
        aurora_assets::gesture::Gesture::decode(&data).map_err(|_| aurora_i18n::tr!("gesture-invalid").to_owned())?;
    }
    let ack = upload_content(http, cap, &content_body(item, kind, lua), data).await?;
    if kind == 10 && !crate::scripts::compile_ok(&ack) {
        return Err(aurora_i18n::tr!("inventory-operations-the-script-contains-compilation-errors-check-the-code-and").into());
    }
    let asset = ack["new_asset"].as_uuid();
    if matches!(kind, 7 | 21 | 56 | 57) && asset.is_nil() {
        return Err(aurora_i18n::tr!("inventory-operations-the-server-did-not-confirm-the-save").into());
    }
    let saved_item = if ack["new_inventory_item"].as_uuid().is_nil() {
        item
    } else {
        ack["new_inventory_item"].as_uuid()
    };
    let doc = crate::caps::post_llsd(http, fetch, &super::fetch_items_body(&[saved_item], owner))
        .await
        .map_err(|_| aurora_i18n::tr!("inventory-operations-saved-but-could-not-read-it-back-reload-inventory").to_owned())?;
    let saved = super::parse_items_response(&doc)
        .into_iter()
        .find(|it| it.id == saved_item)
        .ok_or_else(|| aurora_i18n::tr!("inventory-operations-the-saved-item-could-not-be-found").to_owned())?;
    if matches!(kind, 7 | 21 | 56 | 57) && (saved.asset_id != asset || saved.asset_type != kind || kind == 57 && saved.owner != owner) {
        return Err(if kind == 21 {
            aurora_i18n::tr!("gesture-save-unconfirmed")
        } else if matches!(kind, 56 | 57) {
            aurora_i18n::tr!("inventory-operations-the-server-did-not-confirm-the-save")
        } else {
            aurora_i18n::tr!("notecard-save-unconfirmed")
        }
        .into());
    }
    Ok(saved)
}

/// LLBufferedAssetUploadInfo::generatePostBody / finishTaskUpload:
/// task_id and item_id identify the note in the object, not agent inventory.
pub async fn save_task_notecard(http: &reqwest::Client, cap: &str, object: Uuid, item: Uuid, data: Vec<u8>) -> Result<Uuid, String> {
    if object.is_nil() || item.is_nil() {
        return Err(aurora_i18n::tr!("notecard-edit-denied").into());
    }
    if data.len() > 1024 * 1024 {
        return Err(aurora_i18n::tr!("inventory-operations-the-document-is-too-large").into());
    }
    super::notecard::Notecard::decode(&data)?;
    let body = llsd_map! { "task_id" => object, "item_id" => item };
    let ack = upload_content(http, cap, &body, data).await?;
    let asset = ack["new_asset"].as_uuid();
    if asset.is_nil() {
        return Err(aurora_i18n::tr!("inventory-operations-the-server-did-not-confirm-the-save").into());
    }
    Ok(asset)
}

async fn upload_content(http: &reqwest::Client, cap: &str, body: &Llsd, data: Vec<u8>) -> Result<Llsd, String> {
    let answer = crate::caps::post_llsd(http, cap, body)
        .await
        .map_err(|_| aurora_i18n::tr!("inventory-operations-the-save-was-rejected").to_owned())?;
    if answer["state"].as_str() != "upload" {
        return Err(aurora_i18n::tr!("inventory-operations-the-server-did-not-offer-an-upload").into());
    }
    let url = answer["uploader"].to_string_value();
    let response = http
        .post(url)
        .header("Content-Type", "application/octet-stream")
        .body(data)
        .timeout(std::time::Duration::from_secs(30))
        .send()
        .await
        .map_err(|_| aurora_i18n::tr!("inventory-operations-save-interrupted").to_owned())?;
    if !response.status().is_success() {
        return Err(aurora_i18n::tr!(
            "inventory-operations-save-rejected-http",
            value0 = format!("{}", response.status().as_u16())
        ));
    }
    let bytes = crate::http_body::read(response, crate::http_body::SMALL_REPLY)
        .await
        .map_err(|_| aurora_i18n::tr!("common-interrupted-response").to_owned())?;
    let ack = aurora_llsd::from_xml(&bytes).map_err(|_| aurora_i18n::tr!("inventory-operations-unreadable-response").to_owned())?;
    if ack["state"].as_str() != "complete" {
        return Err(aurora_i18n::tr!("inventory-operations-the-server-did-not-confirm-the-save").into());
    }
    Ok(ack)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::outfits::tests::server;

    #[test]
    fn a_material_is_checked_before_anything_is_sent() {
        let valid = aurora_assets::PbrMaterial::default()
            .encode_asset()
            .expect("default material encodes");
        assert_eq!(material_content_check(&valid), Ok(()));
        assert_eq!(
            material_content_check(&vec![b' '; 1024 * 1024 + 1]),
            Err(aurora_i18n::tr!("inventory-operations-the-document-is-too-large").to_string())
        );
        assert!(material_content_check(b"not a material").is_err());
        assert!(material_content_check(&[]).is_err());
    }
    fn id(n: u128) -> Uuid {
        Uuid::from_u128(n)
    }

    #[test]
    fn a_link_reads_back_with_the_name_it_was_sent_with() {
        // LinkInventoryItem and AIS both carry `link_name`: an attachment
        // named outside plain ASCII is confirmed by its plain-ASCII link,
        // not left to wait through every retry.
        let link = crate::outfits::OutfitLink {
            target: id(5),
            name: "Veste « été » | rouge".into(),
            desc: String::new(),
            folder: false,
            inv_type: 18,
        };
        let operations = [Operation::Links {
            parent: id(1),
            links: vec![link.clone()],
        }];
        let read = |name: String| {
            vec![FolderContents {
                folder_id: id(1),
                owner_id: id(2),
                version: 3,
                folders: Vec::new(),
                items: vec![crate::inventory::InvItem {
                    id: id(6),
                    parent: id(1),
                    asset_id: id(5),
                    asset_type: 24,
                    name,
                    ..Default::default()
                }],
            }]
        };
        let created = HashMap::new();
        assert!(confirmed(&operations, &created, &read(crate::outfits::link_name(&link.name))));
        assert!(confirmed(&operations, &created, &read(link.name.clone())));
        assert!(!confirmed(&operations, &created, &read("Another".into())));
    }

    async fn notecard_server(
        stale: bool,
        reject: bool,
        replace: bool,
        task_save: bool,
    ) -> (String, tokio::task::JoinHandle<Vec<(String, Vec<u8>)>>) {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("test server");
        let url = format!("http://{}", listener.local_addr().expect("address"));
        let returned_item = if replace { id(30) } else { id(3) };
        let replies = vec![
            (200, llsd_map! { "state" => "upload", "uploader" => format!("{url}/upload") }),
            (
                if reject { 503 } else { 200 },
                llsd_map! { "state" => "complete", "new_asset" => if task_save && stale { Uuid::nil() } else { id(40) }, "new_inventory_item" => returned_item },
            ),
            (
                200,
                llsd_map! { "items" => Llsd::Array(vec![llsd_map! {
                    "item_id" => returned_item, "parent_id" => id(1), "type" => 7, "inv_type" => 7,
                    "asset_id" => if stale { id(4) } else { id(40) }, "name" => "Note",
                    "permissions" => llsd_map! { "owner_id" => id(2), "owner_mask" => 0x7fffffff }
                }]) },
            ),
        ];
        let task = tokio::spawn(async move {
            let mut requests = Vec::new();
            for (mut status, reply) in replies.into_iter().take(if reject || task_save { 2 } else { 3 }) {
                let (mut socket, _) = tokio::time::timeout(std::time::Duration::from_secs(5), listener.accept())
                    .await
                    .expect("request timeout")
                    .expect("request");
                let mut bytes = Vec::new();
                let (start, size) = loop {
                    let mut chunk = [0u8; 4096];
                    let n = socket.read(&mut chunk).await.expect("read");
                    assert!(n > 0, "complete request body");
                    bytes.extend_from_slice(&chunk[..n]);
                    if let Some(end) = bytes.windows(4).position(|b| b == b"\r\n\r\n") {
                        let header = String::from_utf8_lossy(&bytes[..end]);
                        let size = header
                            .lines()
                            .find_map(|line| {
                                line.split_once(':')
                                    .filter(|(key, _)| key.eq_ignore_ascii_case("content-length"))
                                    .and_then(|(_, value)| value.trim().parse::<usize>().ok())
                            })
                            .unwrap_or(0);
                        if bytes.len() >= end + 4 + size {
                            break (end + 4, size);
                        }
                    }
                };
                requests.push((
                    String::from_utf8_lossy(&bytes[..start]).into_owned(),
                    bytes[start..start + size].to_vec(),
                ));
                if requests
                    .last()
                    .is_some_and(|(headers, body)| headers.starts_with("POST /upload ") && !firestorm_embedded_headers(body))
                {
                    status = 400;
                }
                let body = aurora_llsd::to_xml(&reply);
                let header = format!(
                    "HTTP/1.1 {status} Test\r\nContent-Type: application/llsd+xml\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                socket.write_all(header.as_bytes()).await.expect("header");
                socket.write_all(&body).await.expect("body");
                crate::test_http::finish(socket);
            }
            requests
        });
        (url, task)
    }

    /// A `confirm_each` batch (Auto-sort's) reads back each moved entry by
    /// itself: the moved item and the moved folder, never a destination's
    /// whole contents (no FetchInventoryDescendents2 request at all).
    #[tokio::test]
    async fn a_confirm_each_batch_reads_back_only_what_it_moved() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("test server");
        let url = format!("http://{}", listener.local_addr().expect("address"));
        let server = tokio::spawn(async move {
            let mut lines = Vec::new();
            // one read of the item and one of the folder
            for _ in 0..2 {
                let (mut socket, _) = tokio::time::timeout(std::time::Duration::from_secs(5), listener.accept())
                    .await
                    .expect("request timeout")
                    .expect("request");
                let mut bytes = Vec::new();
                loop {
                    let mut chunk = [0u8; 4096];
                    let n = socket.read(&mut chunk).await.expect("read");
                    bytes.extend_from_slice(&chunk[..n]);
                    if n == 0 || bytes.windows(4).any(|b| b == b"\r\n\r\n") {
                        break;
                    }
                }
                let line = String::from_utf8_lossy(&bytes).lines().next().unwrap_or_default().to_owned();
                let reply = if line.contains("/item/") {
                    llsd_map! {
                        "item_id" => id(10), "parent_id" => id(20), "type" => 6, "inv_type" => 6,
                        "asset_id" => id(11), "name" => "Chair",
                        "permissions" => llsd_map! { "owner_id" => id(2), "owner_mask" => 0x7fffffff }
                    }
                } else {
                    llsd_map! { "category_id" => id(30), "parent_id" => id(20), "name" => "Box", "type_default" => -1, "version" => 3 }
                };
                let body = aurora_llsd::to_xml(&reply);
                let header = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/llsd+xml\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                socket.write_all(header.as_bytes()).await.expect("header");
                socket.write_all(&body).await.expect("body");
                crate::test_http::finish(socket);
                lines.push(line);
            }
            lines
        });
        let change = Mutation {
            operations: vec![
                Operation::Patch {
                    id: id(10),
                    folder: false,
                    body: llsd_map! { "parent_id" => id(20) },
                },
                Operation::Patch {
                    id: id(30),
                    folder: true,
                    body: llsd_map! { "parent_id" => id(20) },
                },
            ],
            refresh: vec![id(20)],
            confirm_each: true,
            ..Default::default()
        };
        let http = reqwest::Client::new();
        let reply = mutate_with_moves(&http, &url, &format!("{url}/fetch"), id(2), change, |_| async { Ok(()) })
            .await
            .expect("confirmed");
        let lines = server.await.expect("server");
        assert!(lines.iter().all(|l| l.starts_with("GET ")), "{lines:?}");
        assert!(lines.iter().any(|l| l.contains("/item/")) && lines.iter().any(|l| l.contains("/category/")));
        assert!(!lines.iter().any(|l| l.contains("/fetch")), "no folder read again");
        assert!(reply.unconfirmed.is_empty(), "every move seen at its place");
        assert!(reply.contents.is_empty());
        assert_eq!(
            reply.moved_items.iter().map(|it| (it.id, it.parent)).collect::<Vec<_>>(),
            vec![(id(10), id(20))]
        );
        assert_eq!(
            reply.moved_folders.iter().map(|f| (f.id, f.parent)).collect::<Vec<_>>(),
            vec![(id(30), id(20))]
        );
    }

    fn firestorm_embedded_headers(data: &[u8]) -> bool {
        // LLNotecard::importEmbeddedItemsStream uses the exact literal
        // "inv_item\t0\n", not tokenized whitespace (llstreamtools.cpp).
        let Ok(text) = std::str::from_utf8(data) else { return false };
        let mut lines = text.lines();
        while let Some(line) = lines.next() {
            if line.starts_with("Text length ") {
                break;
            }
            if line.trim_start().starts_with("ext char index ")
                && lines.find(|line| !line.trim().is_empty()).map(str::trim_start) != Some("inv_item\t0")
            {
                return false;
            }
        }
        true
    }

    #[tokio::test]
    async fn notecard_with_inventory_item_saves_through_the_strict_uploader() {
        let mut note = super::super::notecard::Notecard::default();
        let mut text = "Photo : ".to_owned();
        let embedded = InvItem {
            id: id(50),
            asset_id: id(60),
            parent: id(1),
            owner: id(2),
            creator: id(2),
            asset_type: 0,
            inv_type: 0,
            name: "Image de test".into(),
            desc: "Description avec espaces".into(),
            base_mask: 0x7fffffff,
            owner_mask: 0x7fffffff,
            next_owner_mask: 0xe000,
            ..Default::default()
        };
        note.insert_attachment(&mut text, 8, &embedded).expect("image drop");
        let data = note.encode(&text).expect("notecard asset");
        for task_save in [false, true] {
            let (url, task) = notecard_server(false, false, false, task_save).await;
            if task_save {
                assert_eq!(
                    save_task_notecard(&crate::test_http_client(), &url, id(90), id(3), data.clone())
                        .await
                        .expect("task note save"),
                    id(40)
                );
            } else {
                let saved = save_content(
                    &crate::test_http_client(),
                    &url,
                    &format!("{url}/fetch"),
                    id(2),
                    id(3),
                    7,
                    data.clone(),
                )
                .await
                .expect("inventory note save");
                assert_eq!(saved.asset_id, id(40));
            }
            let requests = task.await.expect("requests");
            assert_eq!(requests[1].1, data);
            assert!(firestorm_embedded_headers(&requests[1].1));
        }
    }

    #[tokio::test]
    async fn notecard_save_posts_exact_asset_bytes_then_confirms_the_new_asset() {
        let data = super::super::notecard::Notecard::default().encode("Été 🐺\n}").expect("asset");
        for replace in [false, true] {
            let (url, task) = notecard_server(false, false, replace, false).await;
            let saved = save_content(
                &crate::test_http_client(),
                &url,
                &format!("{url}/fetch"),
                id(2),
                id(3),
                7,
                data.clone(),
            )
            .await
            .expect("save");
            assert_eq!(saved.asset_id, id(40));
            assert_eq!(saved.id, if replace { id(30) } else { id(3) });
            let requests = task.await.expect("requests");
            let negotiate = aurora_llsd::from_xml(&requests[0].1).expect("negotiation");
            assert_eq!(negotiate["item_id"].as_uuid(), id(3));
            assert!(!negotiate.has("target"));
            assert!(requests[1].0.starts_with("POST /upload "));
            assert!(requests[1].0.to_lowercase().contains("content-type: application/octet-stream"));
            assert_eq!(requests[1].1, data);
            let fetch = aurora_llsd::from_xml(&requests[2].1).expect("fetch");
            assert_eq!(fetch["items"].at(0)["item_id"].as_uuid(), saved.id);
        }
    }

    #[tokio::test]
    async fn task_notecard_upload_uses_object_and_item_ids_and_requires_an_asset_ack() {
        let data = super::super::notecard::Notecard::decode(b"")
            .expect("empty")
            .encode("Note dans un objet 🐺")
            .expect("asset");
        for (missing_asset, reject) in [(false, false), (false, true), (true, false)] {
            let (url, task) = notecard_server(missing_asset, reject, false, true).await;
            let result = save_task_notecard(&crate::test_http_client(), &url, id(90), id(3), data.clone()).await;
            assert_eq!(result.is_ok(), !missing_asset && !reject);
            if let Ok(asset) = result {
                assert_eq!(asset, id(40));
            }
            let requests = task.await.expect("requests");
            assert_eq!(requests.len(), 2, "task notes must not be fetched from agent inventory");
            let body = aurora_llsd::from_xml(&requests[0].1).expect("negotiation");
            assert_eq!(body["task_id"].as_uuid(), id(90));
            assert_eq!(body["item_id"].as_uuid(), id(3));
            assert!(!body.has("target"));
            assert_eq!(requests[1].1, data);
        }
        assert!(
            save_task_notecard(&crate::test_http_client(), "http://127.0.0.1:1", Uuid::nil(), id(3), data)
                .await
                .is_err()
        );
    }

    #[tokio::test]
    async fn notecard_upload_failure_and_stale_readback_do_not_confirm_a_save() {
        let data = super::super::notecard::Notecard::default().encode("Brouillon").expect("asset");
        for (stale, reject) in [(true, false), (false, true)] {
            let (url, task) = notecard_server(stale, reject, false, false).await;
            assert!(
                save_content(&crate::test_http_client(), &url, &url, id(2), id(3), 7, data.clone())
                    .await
                    .is_err()
            );
            let requests = task.await.expect("requests");
            assert_eq!(requests.len(), if reject { 2 } else { 3 });
        }
    }

    #[tokio::test]
    async fn malformed_or_oversized_notecards_are_rejected_before_http() {
        for data in [
            b"Linden text version 3\n".to_vec(),
            vec![b'a'; super::super::notecard::MAX_TEXT_BYTES + 1],
        ] {
            assert!(
                save_content(&crate::test_http_client(), "invalid", "invalid", id(2), id(3), 7, data)
                    .await
                    .is_err()
            );
        }
    }
    async fn move_server(replies: Vec<Llsd>) -> (String, tokio::task::JoinHandle<Vec<(String, Llsd)>>) {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("local server");
        let url = format!("http://{}", listener.local_addr().expect("address"));
        let task = tokio::spawn(async move {
            let mut requests = Vec::new();
            for reply in replies {
                let (mut socket, _) = tokio::time::timeout(std::time::Duration::from_secs(5), listener.accept())
                    .await
                    .expect("request timeout")
                    .expect("request");
                let mut bytes = Vec::new();
                let (start, len) = loop {
                    let mut buffer = [0u8; 4096];
                    let n = socket.read(&mut buffer).await.expect("read");
                    assert!(n > 0, "complete request");
                    bytes.extend_from_slice(&buffer[..n]);
                    if let Some(end) = bytes.windows(4).position(|b| b == b"\r\n\r\n") {
                        let header = String::from_utf8_lossy(&bytes[..end]);
                        let len = header
                            .lines()
                            .find_map(|line| {
                                line.split_once(':')
                                    .filter(|(key, _)| key.eq_ignore_ascii_case("content-length"))
                                    .and_then(|(_, value)| value.trim().parse::<usize>().ok())
                            })
                            .unwrap_or(0);
                        if bytes.len() >= end + 4 + len {
                            break (end + 4, len);
                        }
                    }
                };
                let header = String::from_utf8_lossy(&bytes[..start])
                    .lines()
                    .next()
                    .expect("request line")
                    .to_owned();
                let body = if len == 0 {
                    Llsd::Undef
                } else {
                    aurora_llsd::from_xml(&bytes[start..start + len]).expect("LLSD")
                };
                let rejected = header.starts_with("PATCH ") && body.has("parent_id");
                requests.push((header, body));
                let body = aurora_llsd::to_xml(&reply);
                let response = format!(
                    "HTTP/1.1 {} Test\r\nContent-Type: application/llsd+xml\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    if rejected { 400 } else { 200 },
                    body.len()
                );
                socket.write_all(response.as_bytes()).await.expect("header");
                socket.write_all(&body).await.expect("body");
                crate::test_http::finish(socket);
                if rejected {
                    break;
                }
            }
            requests
        });
        (url, task)
    }

    fn move_readback(moved: bool) -> Llsd {
        let parent = if moved { id(4) } else { id(1) };
        let item = llsd_map! { "item_id" => id(3), "parent_id" => parent, "type" => 6, "inv_type" => 6, "name" => "Moved" };
        let folder = llsd_map! { "category_id" => id(5), "parent_id" => parent, "type_default" => -1, "name" => "Folder" };
        llsd_map! { "folders" => Llsd::Array([id(1), id(4)].into_iter().map(|id| llsd_map! {
            "folder_id" => id, "version" => 2,
            "items" => Llsd::Array(if id == parent { vec![item.clone()] } else { Vec::new() }),
            "categories" => Llsd::Array(if id == parent { vec![folder.clone()] } else { Vec::new() }),
        }).collect()) }
    }

    fn move_change() -> Mutation {
        Mutation {
            operations: [(id(3), false), (id(5), true)]
                .into_iter()
                .map(|(id, folder)| Operation::Patch {
                    id,
                    folder,
                    body: llsd_map! { "parent_id" => super::tests::id(4) },
                })
                .collect(),
            refresh: vec![id(1), id(4)],
            ..Default::default()
        }
    }

    #[tokio::test]
    async fn parent_changes_use_udp_instead_of_the_ais_patch_rejected_with_http_400() {
        let http = crate::test_http_client();
        let (url, task) = move_server(vec![Llsd::new_map()]).await;
        let error = crate::outfits::send(http.patch(format!("{url}/item/{}", id(3))), &llsd_map! { "parent_id" => id(4) })
            .await
            .expect_err("old transport refused");
        assert!(error.contains("400"));
        task.await.expect("old request");

        let (url, task) = move_server(vec![move_readback(true)]).await;
        let mut moves = Vec::new();
        let reply = mutate_with_moves(&http, &url, &format!("{url}/fetch"), id(2), move_change(), |movement| {
            moves.push(movement);
            std::future::ready(Ok(()))
        })
        .await
        .expect("confirmed move");
        assert_eq!(
            moves,
            vec![
                InventoryMove {
                    id: id(3),
                    parent: id(4),
                    folder: false
                },
                InventoryMove {
                    id: id(5),
                    parent: id(4),
                    folder: true
                }
            ]
        );
        assert_eq!(reply.contents.len(), 2);
        let requests = task.await.expect("new requests");
        assert_eq!(requests.len(), 1, "moves must not issue any AIS PATCH");
        assert!(requests[0].0.starts_with("POST /fetch "));
    }

    #[tokio::test]
    async fn move_readback_waits_for_storage_without_sending_the_move_twice() {
        let (url, task) = move_server(vec![move_readback(false), move_readback(true)]).await;
        let mut moves = Vec::new();
        let reply = mutate_with_moves(&crate::test_http_client(), &url, &url, id(2), move_change(), |movement| {
            moves.push(movement);
            std::future::ready(Ok(()))
        })
        .await
        .expect("eventual confirmation");
        assert_eq!(moves.len(), 2, "one send per element");
        assert_eq!(reply.contents[1].items[0].parent, id(4));
        assert_eq!(task.await.expect("reads").len(), 2);
    }

    #[tokio::test]
    async fn an_unconfirmed_move_never_succeeds_and_stops_retrying() {
        let (url, task) = move_server(vec![move_readback(false); 6]).await;
        let mut sent = 0;
        let result = mutate_with_moves(&crate::test_http_client(), &url, &url, id(2), move_change(), |_| {
            sent += 1;
            std::future::ready(Ok(()))
        })
        .await;
        assert!(result.is_err());
        assert_eq!(sent, 2);
        assert_eq!(task.await.expect("bounded reads").len(), 6);
    }

    #[tokio::test]
    async fn a_move_without_a_region_connection_fails_before_http_requests() {
        let mut sent = 0;
        let result = mutate_with_moves(&crate::test_http_client(), "invalid", "invalid", id(2), move_change(), |_| {
            sent += 1;
            std::future::ready(Err("closed session".into()))
        })
        .await;
        assert_eq!(result.expect_err("not sent"), "closed session");
        assert_eq!(sent, 1, "stop at the first failed move");
    }

    fn folder_change(name: &str) -> Mutation {
        Mutation {
            operations: vec![Operation::Folder {
                id: id(100),
                parent: id(1),
                name: name.into(),
                type_default: -1,
            }],
            refresh: vec![id(1), id(100)],
            ..Default::default()
        }
    }

    #[test]
    fn a_lua_script_saved_from_the_inventory_compiles_for_luau() {
        let item = Uuid::from_u128(5);
        assert_eq!(content_body(item, 10, false)["target"].as_str(), "mono");
        assert_eq!(content_body(item, 10, true)["target"].as_str(), "luau");
        assert!(content_body(item, 7, true).as_map().expect("map").get("target").is_none());
    }

    #[test]
    fn new_folder_names_follow_the_protocol_length_and_character_rules() {
        assert_eq!(folder_name("  Copies | temporaires\t "), "Copies   temporaires");
        assert_eq!(folder_name(&"a".repeat(70)), "a".repeat(63));
        assert_eq!(folder_name("Étape"), "tape");
    }

    fn folder_readback(name: &str, present: bool) -> Llsd {
        llsd_map! { "folders" => Llsd::Array(vec![
            llsd_map! { "folder_id" => id(1), "version" => 2, "categories" => Llsd::Array(if present { vec![
                llsd_map! { "category_id" => id(200), "parent_id" => id(1), "type_default" => -1, "name" => name }
            ] } else { Vec::new() }) },
            llsd_map! { "folder_id" => id(200), "version" => 1 }
        ]) }
    }

    #[tokio::test]
    async fn interactive_folder_trees_use_ais_acknowledgments_without_fetching_even_when_empty() {
        for copy_item in [false, true] {
            let mut change = folder_change("  Copies | temporaires  ");
            change.defer_folder_contents = true;
            for (client, parent) in [(101, 100), (102, 101)] {
                change.operations.push(Operation::Folder {
                    id: id(client),
                    parent: id(parent),
                    name: "Child".into(),
                    type_default: -1,
                });
                change.refresh.push(id(client));
            }
            if copy_item {
                change.copies.push(CopyItem {
                    item: id(300),
                    owner: id(2),
                    parent: id(102),
                    name: String::new(),
                });
            }
            let (url, task) = move_server(
                [200, 201, 202]
                    .into_iter()
                    .map(|actual| llsd_map! { "_created_categories" => Llsd::Array(vec![id(actual).into()]) })
                    .collect(),
            )
            .await;
            let reply = mutate_with_progress(
                &crate::test_http_client(),
                &url,
                "invalid fetch capability must not be used",
                id(2),
                change,
                |_| std::future::ready(Err("unexpected move".into())),
                |_| {},
                &|_| panic!("only a batch confirmed entry by entry announces its folders"),
            )
            .await
            .expect("AIS alone confirms the interactive tree");
            assert!(reply.contents.is_empty());
            assert_eq!(reply.folders.len(), 3);
            assert_eq!(reply.folders[0].name, "Copies   temporaires");
            assert_eq!(reply.folders[1].parent, id(200));
            assert_eq!(reply.folders[2].parent, id(201));
            if copy_item {
                assert_eq!(reply.copies[0].parent, id(202));
            }
            let requests = task.await.expect("AIS requests");
            assert_eq!(requests.len(), 3);
            assert!(requests[0].0.starts_with("POST /category/00000000-0000-0000-0000-000000000001?"));
            assert!(requests[1].0.contains(&id(200).to_string()));
            assert!(requests[2].0.contains(&id(201).to_string()));
        }
    }

    /// Auto-sort's new folder is known to the viewer before the first entry
    /// is moved into it.
    #[tokio::test]
    async fn a_batch_confirmed_entry_by_entry_announces_its_folder_before_the_moves() {
        let mut change = folder_change("Dresses");
        change.confirm_each = true;
        let client = match &change.operations[0] {
            Operation::Folder { id, .. } => *id,
            _ => unreachable!("folder_change makes a folder"),
        };
        change.operations.push(Operation::Patch {
            id: id(10),
            folder: false,
            body: llsd_map! { "parent_id" => client },
        });
        let (url, task) = move_server(vec![llsd_map! { "_created_categories" => Llsd::Array(vec![id(200).into()]) }]).await;
        let seen = std::sync::Mutex::new(Vec::new());
        // (the move is refused here: nothing is read back)
        let result = mutate_with_progress(
            &crate::test_http_client(),
            &url,
            "unused",
            id(2),
            change,
            |movement| {
                seen.lock().expect("log").push(("move", movement.parent));
                std::future::ready(Err("stop".into()))
            },
            |_| {},
            &|folder| seen.lock().expect("log").push(("folder", folder.id)),
        )
        .await;
        assert!(result.is_err());
        assert_eq!(*seen.lock().expect("log"), [("folder", id(200)), ("move", id(200))]);
        task.await.expect("one request");
    }

    #[tokio::test]
    async fn folder_creation_uses_the_inventory_name_corrected_by_firestorm() {
        let name = "Remplacement de prim     copies temporaires";
        let (url, task) = move_server(vec![
            llsd_map! { "_created_categories" => Llsd::Array(vec![id(200).into()]) },
            folder_readback(name, true),
        ])
        .await;
        let reply = mutate(
            &crate::test_http_client(),
            &url,
            &url,
            id(2),
            folder_change("Remplacement de prim — copies temporaires"),
        )
        .await
        .expect("confirmed normalized name");
        assert_eq!(reply.created[&id(100)], id(200));
        let requests = task.await.expect("requests");
        assert_eq!(requests[0].1["categories"].at(0)["name"].as_str(), name);
    }

    #[tokio::test]
    async fn folder_creation_waits_for_readback_without_creating_a_second_folder() {
        let name = "Copies temporaires";
        let (url, task) = move_server(vec![
            llsd_map! { "_created_categories" => Llsd::Array(vec![id(200).into()]) },
            folder_readback(name, false),
            folder_readback(name, true),
        ])
        .await;
        let reply = mutate(
            &crate::test_http_client(),
            &url,
            &format!("{url}/fetch"),
            id(2),
            folder_change(name),
        )
        .await
        .expect("eventual creation confirmation");
        assert_eq!(reply.created[&id(100)], id(200));
        let requests = task.await.expect("requests");
        assert_eq!(requests.len(), 3);
        assert!(requests[0].0.starts_with("POST /category/"));
        assert!(requests[1..].iter().all(|r| r.0.starts_with("POST /fetch ")));
    }

    #[tokio::test]
    async fn a_created_folder_with_permanently_wrong_metadata_still_fails() {
        let mut replies = vec![llsd_map! { "_created_categories" => Llsd::Array(vec![id(200).into()]) }];
        replies.extend(vec![folder_readback("Wrong folder", true); 6]);
        let (url, task) = move_server(replies).await;
        assert!(
            mutate(&crate::test_http_client(), &url, &url, id(2), folder_change("Expected folder"))
                .await
                .is_err()
        );
        assert_eq!(task.await.expect("bounded requests").len(), 7);
    }

    #[tokio::test]
    async fn moves_into_new_folders_use_the_server_assigned_parent_id() {
        let doc = llsd_map! { "folders" => Llsd::Array(vec![
            llsd_map! { "folder_id" => id(1), "version" => 2, "categories" => Llsd::Array(vec![
                llsd_map! { "category_id" => id(200), "parent_id" => id(1), "type_default" => -1, "name" => "Destination" }
            ]) },
            llsd_map! { "folder_id" => id(200), "version" => 1, "items" => Llsd::Array(vec![
                llsd_map! { "item_id" => id(3), "parent_id" => id(200), "type" => 6, "inv_type" => 6, "name" => "Moved" }
            ]) }
        ]) };
        let (url, task) = move_server(vec![llsd_map! { "_created_categories" => Llsd::Array(vec![id(200).into()]) }, doc]).await;
        let change = Mutation {
            operations: vec![
                Operation::Folder {
                    id: id(100),
                    parent: id(1),
                    name: "Destination".into(),
                    type_default: -1,
                },
                Operation::Patch {
                    id: id(3),
                    folder: false,
                    body: llsd_map! { "parent_id" => id(100) },
                },
            ],
            refresh: vec![id(1), id(100)],
            ..Default::default()
        };
        let mut moves = Vec::new();
        mutate_with_moves(&crate::test_http_client(), &url, &url, id(2), change, |movement| {
            moves.push(movement);
            std::future::ready(Ok(()))
        })
        .await
        .expect("created parent confirmed");
        assert_eq!(
            moves,
            vec![InventoryMove {
                id: id(3),
                parent: id(200),
                folder: false
            }]
        );
        assert_eq!(task.await.expect("requests").len(), 2);
    }

    #[tokio::test]
    async fn metadata_updates_keep_ais_but_remove_the_udp_parent_change() {
        let (url, task) = move_server(vec![Llsd::new_map(), move_readback(true)]).await;
        let change = Mutation {
            operations: vec![Operation::Patch {
                id: id(3),
                folder: false,
                body: llsd_map! { "parent_id" => id(4), "name" => "Moved" },
            }],
            refresh: vec![id(1), id(4)],
            ..Default::default()
        };
        let mut moves = Vec::new();
        mutate_with_moves(&crate::test_http_client(), &url, &url, id(2), change, |movement| {
            moves.push(movement);
            std::future::ready(Ok(()))
        })
        .await
        .expect("move and rename confirmed");
        let requests = task.await.expect("requests");
        assert!(requests[0].0.starts_with("PATCH /item/"));
        assert_eq!(requests[0].1, llsd_map! { "name" => "Moved" });
        assert_eq!(moves.len(), 1);
    }

    #[tokio::test]
    async fn nested_folders_and_deferred_copies_use_the_server_assigned_ids() {
        for with_items in [false, true] {
            let (url, task) = server(vec![
                (200, llsd_map! { "_created_categories" => Llsd::Array(vec![id(200).into()]) }),
                (200, llsd_map! { "_created_categories" => Llsd::Array(vec![id(201).into()]) }),
            ])
            .await;
            let result = mutate(
                &crate::test_http_client(),
                &url,
                "invalid",
                id(2),
                Mutation {
                    operations: vec![
                        Operation::Folder {
                            id: id(100),
                            parent: id(1),
                            name: "Dossier".into(),
                            type_default: -1,
                        },
                        Operation::Folder {
                            id: id(101),
                            parent: id(100),
                            name: "Enfant".into(),
                            type_default: -1,
                        },
                    ],
                    copies: if with_items {
                        vec![CopyItem {
                            item: id(3),
                            owner: id(2),
                            parent: id(101),
                            name: String::new(),
                        }]
                    } else {
                        Vec::new()
                    },
                    refresh: vec![id(1), id(100), id(101)],
                    defer_folder_contents: true,
                    ..Default::default()
                },
            )
            .await
            .expect("confirmed hierarchy");
            if with_items {
                assert_eq!(result.copies[0].parent, id(201));
            }
            assert_eq!(result.folders[1].parent, id(200));
            assert!(result.contents.is_empty(), "no empty snapshot is published before item copies");
            assert_eq!(result.refresh, vec![id(1), id(200), id(201)]);
            let requests = task.await.expect("requests");
            assert_eq!(requests.len(), 2, "only folder creations, without redundant reads");
            assert!(requests[1].0.contains(&format!("/category/{}?", id(200))));
            assert_eq!(requests[1].1["categories"].at(0)["parent_id"].as_uuid(), id(200));
        }
    }

    #[tokio::test]
    async fn item_copies_are_sent_without_waiting_for_an_empty_http_snapshot() {
        let reply = mutate(
            &crate::test_http_client(),
            "invalid",
            "invalid",
            id(2),
            Mutation {
                copies: vec![CopyItem {
                    item: id(3),
                    owner: id(2),
                    parent: id(4),
                    name: String::new(),
                }],
                refresh: vec![id(4)],
                ..Default::default()
            },
        )
        .await
        .expect("no HTTP request needed before UDP copies");
        assert_eq!(reply.copies.len(), 1);
        assert_eq!(reply.refresh, vec![id(4)]);
        assert!(reply.contents.is_empty());
    }

    #[test]
    fn copied_folder_snapshots_introduce_parents_before_every_nested_content() {
        let snapshot = |folder_id, child: Option<u128>| FolderContents {
            folder_id: id(folder_id),
            owner_id: id(2),
            version: 1,
            folders: child
                .map(|child| super::super::InvFolder {
                    id: id(child),
                    parent: id(folder_id),
                    ..Default::default()
                })
                .into_iter()
                .collect(),
            items: Vec::new(),
        };
        // UUID ordering is intentionally opposite to ancestry, as on a server.
        let mut contents = vec![
            snapshot(100, None),
            snapshot(200, Some(100)),
            snapshot(300, Some(200)),
            snapshot(900, Some(300)),
        ];
        sort_contents_parent_first(&mut contents);
        assert_eq!(
            contents.iter().map(|c| c.folder_id).collect::<Vec<_>>(),
            vec![id(900), id(300), id(200), id(100)]
        );
    }

    #[tokio::test]
    async fn inventory_favorites_do_not_hide_unconfirmed_name_changes() {
        let current = favorite_readback(false, true);
        let record = current["_embedded"]["items"][id(3).to_string().as_str()].clone();
        let mut replies = vec![record];
        replies.extend(vec![favorite_readback(false, true); 6]);
        let (url, task) = move_server(replies).await;
        let mut change = favorite_change(false, true);
        let Operation::Patch { body, .. } = &mut change.operations[0] else {
            panic!("favorite patch");
        };
        body.insert("name", "New sound");
        assert!(mutate(&crate::test_http_client(), &url, &url, id(2), change).await.is_err());
        assert_eq!(task.await.expect("bounded readback").len(), 7);
    }

    #[tokio::test]
    async fn inventory_favorites_wait_for_readback_without_repeating_the_patch() {
        for folder in [false, true] {
            for favorite in [false, true] {
                let (url, task) = move_server(vec![
                    Llsd::new_map(),
                    favorite_readback(folder, !favorite),
                    favorite_readback(folder, favorite),
                ])
                .await;
                let reply = mutate(
                    &crate::test_http_client(),
                    &url,
                    &format!("{url}/fetch"),
                    id(2),
                    favorite_change(folder, favorite),
                )
                .await
                .expect("eventual favorite confirmation");
                let contents = &reply.contents[0];
                assert_eq!(
                    if folder {
                        contents.folders[0].favorite
                    } else {
                        contents.items[0].favorite
                    },
                    favorite
                );
                let requests = task.await.expect("requests");
                assert_eq!(requests.len(), 3);
                let kind = if folder { "category" } else { "item" };
                assert!(requests[0].0.starts_with(&format!("PATCH /{kind}/{} ", id(3))));
                assert_eq!(requests[0].1, metadata_favorite(favorite));
                assert!(requests[1..].iter().all(|r| {
                    r.0.starts_with("GET /category/00000000-0000-0000-0000-000000000001/children?depth=0 ")
                }));
            }
        }
    }

    #[tokio::test]
    async fn thumbnail_changes_wait_for_authoritative_metadata_without_repeating_the_write() {
        for folder in [false, true] {
            for asset in [Uuid::nil(), id(7)] {
                let previous = if asset.is_nil() { id(8) } else { Uuid::nil() };
                let (url, task) = move_server(vec![
                    Llsd::new_map(),
                    thumbnail_readback(folder, previous),
                    Llsd::new_map(), // A transient unreadable snapshot must not end verification.
                    thumbnail_readback(folder, asset),
                ])
                .await;
                let change = super::super::thumbnail::patch(id(3), folder, id(1), asset);
                let reply = mutate(&crate::test_http_client(), &url, &format!("{url}/legacy"), id(2), change)
                    .await
                    .expect("eventual thumbnail confirmation");
                let snapshot = &reply.contents[0];
                let actual = if folder {
                    snapshot.folders.iter().find(|record| record.id == id(3)).expect("folder").thumbnail
                } else {
                    snapshot.items.iter().find(|record| record.id == id(3)).expect("item").thumbnail
                };
                assert_eq!(actual, asset);
                assert_eq!(
                    snapshot.items.iter().find(|record| record.id == id(4)).expect("sibling").thumbnail,
                    id(99)
                );
                let requests = task.await.expect("requests");
                assert_eq!(requests.len(), 4);
                let kind = if folder { "category" } else { "item" };
                assert!(requests[0].0.starts_with(&format!("PATCH /{kind}/{} ", id(3))));
                assert_eq!(requests[0].1, metadata_thumbnail(asset));
                assert!(
                    requests[1..]
                        .iter()
                        .all(|request| request.0.starts_with(&format!("GET /category/{}/children?depth=0 ", id(1))))
                );
            }
        }
    }

    #[tokio::test]
    async fn thumbnail_confirmation_never_reports_success_for_missing_or_wrong_metadata() {
        for folder in [false, true] {
            let snapshot = if folder {
                Llsd::new_map()
            } else {
                thumbnail_readback(false, id(8))
            };
            let mut responses = vec![Llsd::new_map()];
            responses.extend(vec![snapshot; 6]);
            let (url, task) = move_server(responses).await;
            let error = mutate(
                &crate::test_http_client(),
                &url,
                &format!("{url}/legacy"),
                id(2),
                super::super::thumbnail::patch(id(3), folder, id(1), id(7)),
            )
            .await
            .expect_err("unconfirmed image");
            assert_eq!(error, aurora_i18n::tr!("inventory-thumbnail-save-not-confirmed"));
            let requests = task.await.expect("bounded verification");
            assert_eq!(requests.len(), 7);
            assert_eq!(requests.iter().filter(|request| request.0.starts_with("PATCH ")).count(), 1);
            assert!(requests[1..].iter().all(|request| request.0.starts_with("GET ")));
        }
    }

    fn thumbnail_readback(folder: bool, asset: Uuid) -> Llsd {
        let kind = if folder { "category_id" } else { "item_id" };
        let mut record = llsd_map! { kind => id(3), "parent_id" => id(1), "name" => "Thumbnail target",
        "thumbnail" => metadata_thumbnail(asset)["thumbnail"].clone() };
        if folder {
            record.insert("type_default", -1);
        } else {
            record.insert("type", 1);
            record.insert("inv_type", 1);
        }
        let mut targets = Llsd::new_map();
        targets.insert(id(3).to_string(), record);
        let sibling = llsd_map! { "item_id" => id(4), "parent_id" => id(1), "name" => "Other image",
        "type" => 0, "inv_type" => 0, "thumbnail" => metadata_thumbnail(id(99))["thumbnail"].clone() };
        let mut items = Llsd::new_map();
        items.insert(id(4).to_string(), sibling.clone());
        if !folder {
            targets.insert(id(4).to_string(), sibling);
        }
        let embedded = if folder {
            llsd_map! { "categories" => targets, "items" => items, "links" => Llsd::new_map() }
        } else {
            llsd_map! { "categories" => Llsd::new_map(), "items" => targets, "links" => Llsd::new_map() }
        };
        llsd_map! { "category_id" => id(1), "agent_id" => id(2), "version" => 2, "_embedded" => embedded }
    }

    fn favorite_change(folder: bool, favorite: bool) -> Mutation {
        Mutation {
            operations: vec![Operation::Patch {
                id: id(3),
                folder,
                body: metadata_favorite(favorite),
            }],
            refresh: vec![id(1)],
            ..Default::default()
        }
    }

    fn favorite_readback(folder: bool, favorite: bool) -> Llsd {
        let favorite = if favorite {
            llsd_map! { "toggled" => true }
        } else {
            Llsd::Undef
        };
        let record = if folder {
            llsd_map! { "category_id" => id(3), "parent_id" => id(1), "name" => "Folder", "type_default" => -1, "favorite" => favorite }
        } else {
            llsd_map! { "item_id" => id(3), "parent_id" => id(1), "name" => "Sound", "type" => 1, "inv_type" => 1, "favorite" => favorite }
        };
        let mut records = Llsd::new_map();
        records.insert(id(3).to_string(), record);
        let mut embedded = llsd_map! { "categories" => Llsd::new_map(), "items" => Llsd::new_map(), "links" => Llsd::new_map() };
        embedded.insert(if folder { "categories" } else { "items" }, records);
        llsd_map! { "category_id" => id(1), "agent_id" => id(2), "version" => 2, "_embedded" => embedded }
    }

    #[tokio::test]
    async fn inventory_favorites_still_fail_when_readback_never_confirms_them() {
        let mut responses = vec![Llsd::new_map()];
        responses.extend(vec![favorite_readback(false, false); 6]);
        let (url, task) = move_server(responses).await;
        assert!(
            mutate(
                &crate::test_http_client(),
                &url,
                &format!("{url}/fetch"),
                id(2),
                favorite_change(false, true)
            )
            .await
            .is_err()
        );
        let requests = task.await.expect("bounded requests");
        assert_eq!(requests.len(), 7);
        assert!(requests[0].0.starts_with("PATCH /item/"));
        assert!(requests[1..].iter().all(|r| {
            r.0.starts_with("GET /category/00000000-0000-0000-0000-000000000001/children?depth=0 ")
        }));
    }

    #[tokio::test]
    async fn inventory_favorites_stop_immediately_after_a_server_refusal() {
        let (url, task) = server(vec![(403, Llsd::new_map())]).await;
        assert!(
            mutate(
                &crate::test_http_client(),
                &url,
                "invalid fetch capability",
                id(2),
                favorite_change(false, true)
            )
            .await
            .is_err()
        );
        assert_eq!(task.await.expect("requests").len(), 1);
    }

    #[tokio::test]
    async fn an_ais_refusal_keeps_its_error_fields_for_the_log_only() {
        let reply = llsd_map! {
            "error_code" => 400,
            "error_description" => "Invalid field desc\nfor http://sim.example/cap/0123-4567/item/x?token=1",
        };
        let (url, task) = server(vec![(400, reply)]).await;
        let refusal = crate::outfits::send_detailed(
            crate::test_http_client().patch(format!("{url}/item/{}", id(3))),
            &llsd_map! { "desc" => "2" },
        )
        .await
        .expect_err("refused");
        assert_eq!(refusal.status, Some(400));
        assert_eq!(refusal.code, "400");
        assert_eq!(refusal.description, "Invalid field desc for http://sim.example…");
        assert!(refusal.message.contains("400") && !refusal.message.contains("Invalid"));
        task.await.expect("request");
        let patch = Operation::Patch {
            id: id(3),
            folder: false,
            body: llsd_map! { "desc" => "2" },
        };
        assert_eq!(describe(&patch), "patch item [desc]");
    }

    #[tokio::test]
    async fn a_successful_patch_with_stale_readback_is_not_reported_as_success() {
        let doc = llsd_map! { "folders" => Llsd::Array(vec![llsd_map! { "folder_id" => id(1), "version" => 2, "items" => Llsd::Array(vec![llsd_map! { "item_id" => id(3), "parent_id" => id(1), "name" => "Ancien" }]) }]) };
        let (url, task) = server(vec![(200, Llsd::new_map()), (200, doc)]).await;
        let result = mutate(
            &crate::test_http_client(),
            &url,
            &url,
            id(2),
            Mutation {
                operations: vec![Operation::Patch {
                    id: id(3),
                    folder: false,
                    body: llsd_map! { "name" => "Nouveau" },
                }],
                refresh: vec![id(1)],
                ..Default::default()
            },
        )
        .await;
        assert!(result.is_err());
        task.await.expect("requests");
    }
    #[tokio::test]
    async fn a_server_refusal_never_sends_deferred_copies() {
        let (url, task) = server(vec![(403, Llsd::new_map())]).await;
        assert!(
            mutate(
                &crate::test_http_client(),
                &url,
                &url,
                id(2),
                Mutation {
                    operations: vec![Operation::Delete { id: id(3), folder: false }],
                    refresh: vec![id(1)],
                    copies: vec![CopyItem {
                        item: id(4),
                        owner: id(2),
                        parent: id(1),
                        name: String::new()
                    }],
                    ..Default::default()
                }
            )
            .await
            .is_err()
        );
        assert_eq!(task.await.expect("requests").len(), 1);
    }
    #[test]
    fn checksum_wraps_and_includes_sale_permissions_asset_and_thumbnail() {
        let item = InvItem {
            id: id(1),
            parent: id(2),
            asset_id: id(3),
            thumbnail: id(4),
            owner_mask: u32::MAX,
            asset_type: 6,
            inv_type: 6,
            sale_type: 2,
            sale_price: 10,
            created_at: 20,
            ..Default::default()
        };
        assert_eq!(
            checksum(&item),
            0x01000000u32
                .wrapping_mul(10)
                .wrapping_add(u32::MAX)
                .wrapping_add(42)
                .wrapping_add(2 * 0x07073096)
        );
    }
    #[tokio::test]
    async fn replacing_a_link_creates_it_before_deleting_the_old_one() {
        let item = llsd_map! { "item_id" => id(20), "parent_id" => id(1), "type" => 24, "linked_id" => id(5), "asset_id" => id(5), "inv_type" => 18, "name" => "Nouveau" };
        let doc = llsd_map! { "folders" => Llsd::Array(vec![llsd_map! { "folder_id" => id(1), "version" => 2, "items" => Llsd::Array(vec![item]) }]) };
        let (url, task) = server(vec![
            (200, llsd_map! { "_created_items" => Llsd::Array(vec![id(20).into()]) }),
            (200, Llsd::new_map()),
            (200, doc),
        ])
        .await;
        let change = Mutation {
            operations: vec![
                Operation::Links {
                    parent: id(1),
                    links: vec![crate::outfits::OutfitLink {
                        target: id(5),
                        name: "Nouveau".into(),
                        desc: "@400".into(),
                        folder: false,
                        inv_type: 18,
                    }],
                },
                Operation::Delete { id: id(10), folder: false },
            ],
            refresh: vec![id(1)],
            removed: vec![id(10)],
            ..Default::default()
        };
        mutate(&crate::test_http_client(), &url, &url, id(2), change)
            .await
            .expect("replaced link");
        let requests = task.await.expect("requests");
        assert!(requests[0].0.starts_with("POST "));
        assert!(requests[1].0.starts_with("DELETE "));
        assert_eq!(requests[0].1["links"].at(0)["desc"].as_str(), "@400");
    }
    #[tokio::test]
    async fn an_unconfirmed_new_link_never_deletes_the_existing_link() {
        let (url, task) = server(vec![(200, Llsd::new_map())]).await;
        let change = Mutation {
            operations: vec![
                Operation::Links {
                    parent: id(1),
                    links: vec![crate::outfits::OutfitLink {
                        target: id(5),
                        name: "Nouveau".into(),
                        desc: String::new(),
                        folder: false,
                        inv_type: 18,
                    }],
                },
                Operation::Delete { id: id(10), folder: false },
            ],
            refresh: vec![id(1)],
            ..Default::default()
        };
        assert!(mutate(&crate::test_http_client(), &url, &url, id(2), change).await.is_err());
        assert_eq!(task.await.expect("requests").len(), 1);
    }

    /// Answers each connection with the next status and its body, and counts
    /// the requests it received.
    async fn status_server(replies: Vec<(&'static str, &'static [u8])>) -> (String, tokio::task::JoinHandle<usize>) {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("local server");
        let url = format!("http://{}/asset", listener.local_addr().expect("address"));
        let task = tokio::spawn(async move {
            let mut count = 0;
            for (status, body) in replies {
                // (the last replies are never asked for when the client stops)
                let accepted = tokio::time::timeout(std::time::Duration::from_secs(1), listener.accept()).await;
                let Ok(Ok((mut socket, _))) = accepted else {
                    break;
                };
                let mut request = Vec::new();
                while !request.windows(4).any(|w| w == b"\r\n\r\n") {
                    let mut buffer = [0u8; 1024];
                    let n = socket.read(&mut buffer).await.expect("read");
                    assert!(n > 0, "complete request");
                    request.extend_from_slice(&buffer[..n]);
                }
                count += 1;
                let head = format!("HTTP/1.1 {status}\r\nConnection: close\r\nContent-Length: {}\r\n\r\n", body.len());
                socket.write_all(head.as_bytes()).await.expect("write");
                socket.write_all(body).await.expect("write");
                crate::test_http::finish(socket);
            }
            count
        });
        (url, task)
    }

    const FAST: crate::fetch::RetryPolicy = crate::fetch::RetryPolicy {
        retries: 5,
        backoff_min: std::time::Duration::from_millis(1),
        backoff_max: std::time::Duration::from_millis(5),
    };

    /// #4178: a gesture asset that answers 503 or 500 at first loads once
    /// the server answers, as llcorehttp retries it; a 404 is not retried,
    /// and a server still failing after the 5 retries gives up.
    #[tokio::test]
    async fn asset_previews_retry_like_the_legacy_viewer() {
        let http = crate::test_http_client();
        let (url, task) = status_server(vec![
            ("503 Service Unavailable", b""),
            ("500 Internal Server Error", b""),
            ("200 OK", b"gesture"),
        ])
        .await;
        assert_eq!(
            preview_with_retries(&http, &url, "gesture_id", id(1), FAST, &gate())
                .await
                .as_deref(),
            Ok(&b"gesture"[..])
        );
        assert_eq!(task.await.expect("server"), 3);

        let (url, task) = status_server(vec![("404 Not Found", b""), ("200 OK", b"gesture")]).await;
        assert!(preview_with_retries(&http, &url, "gesture_id", id(1), FAST, &gate()).await.is_err());
        drop(http);
        let http = crate::test_http_client();
        let (more, more_task) = status_server(vec![("503 Service Unavailable", b""); 7]).await;
        assert!(
            preview_with_retries(&http, &more, "gesture_id", id(1), FAST, &gate())
                .await
                .is_err()
        );
        assert_eq!(more_task.await.expect("server"), 6, "the first attempt and 5 retries");
        assert_eq!(task.await.expect("server"), 1, "a missing asset is asked once");
    }

    /// A gate of [`PREVIEW_SLOTS`] of its own, as [`PREVIEW_GATE`] is: the
    /// tests running at the same time do not wait for each other's loads.
    fn gate() -> tokio::sync::Semaphore {
        tokio::sync::Semaphore::new(PREVIEW_SLOTS)
    }

    /// Thirty gestures loaded at once (a login with that many active) are
    /// asked [`PREVIEW_SLOTS`] at a time, like the Second Life viewer's
    /// texture class: never thirty requests, each on a connection of its
    /// own, at once (#3626). Every one still loads.
    #[tokio::test]
    async fn asset_loads_go_out_eight_at_a_time() {
        use std::sync::atomic::Ordering;
        let (addr, counts) = crate::test_http::keep_alive_server(std::time::Duration::from_millis(100)).await;
        let http = crate::test_http_client();
        let cap = format!("http://{addr}/asset");
        let gate = std::sync::Arc::new(gate());
        let mut loads = tokio::task::JoinSet::new();
        for n in 0..30 {
            let (http, cap, gate) = (http.clone(), cap.clone(), gate.clone());
            loads.spawn(async move {
                let policy = crate::fetch::RetryPolicy::FIRESTORM;
                preview_with_retries(&http, &cap, "gesture_id", id(100 + n), policy, &gate).await
            });
        }
        while let Some(load) = loads.join_next().await {
            assert_eq!(load.expect("load").as_deref(), Ok(&b"ok"[..]));
        }
        let peak = counts.busy_peak.load(Ordering::SeqCst);
        assert!((1..=PREVIEW_SLOTS).contains(&peak), "{peak} asked at once");
    }
}

#[cfg(test)]
mod udp_tests {
    use super::*;
    use crate::inventory::{InvFolder, InvItem};
    use aurora_llsd::llsd_map;

    fn id(n: u128) -> Uuid {
        Uuid::from_u128(n)
    }

    fn known() -> Known {
        let item = InvItem {
            id: id(1),
            parent: id(2),
            name: "Old".into(),
            desc: "Kept".into(),
            asset_id: id(3),
            owner_mask: 0x7fff_ffff,
            sale_price: 25,
            ..Default::default()
        };
        let folder = InvFolder {
            id: id(4),
            parent: id(5),
            name: "Outfits".into(),
            type_default: 47,
            ..Default::default()
        };
        Known {
            items: HashMap::from([(item.id, item)]),
            folders: HashMap::from([(folder.id, folder)]),
        }
    }

    fn patch(id: Uuid, folder: bool, body: Llsd) -> Operation {
        Operation::Patch { id, folder, body }
    }

    #[test]
    fn a_rename_keeps_every_other_field_of_the_item() {
        let edits = udp_edits(&patch(id(1), false, llsd_map! { "name" => "New" }), &known()).unwrap();
        let [UdpEdit::UpdateItem(item)] = edits.as_slice() else {
            panic!("{edits:?}");
        };
        assert_eq!(item.name, "New");
        let expected = InvItem {
            name: "New".into(),
            ..known().items[&id(1)].clone()
        };
        assert_eq!(**item, expected);
    }

    #[tokio::test]
    async fn without_ais_a_new_folder_comes_from_its_capability_and_what_follows_goes_in_it() {
        let (requested, assigned, parent) = (id(1), id(9), id(2));
        let (url, task) = crate::outfits::tests::server(vec![
            (200, llsd_map! { "folder_id" => assigned, "parent_id" => parent, "type" => -1, "name" => "Boxes" }),
            (
                200,
                llsd_map! { "folders" => Llsd::Array(vec![
                    llsd_map! {
                        "folder_id" => parent, "owner_id" => Uuid::nil(), "version" => 3, "items" => Llsd::Array(Vec::new()),
                        "categories" => Llsd::Array(vec![llsd_map! {
                            "category_id" => assigned, "parent_id" => parent, "name" => "Boxes", "type_default" => -1, "version" => 1,
                        }]),
                    },
                    llsd_map! {
                        "folder_id" => assigned, "owner_id" => Uuid::nil(), "version" => 2, "categories" => Llsd::Array(Vec::new()),
                        "items" => Llsd::Array(vec![llsd_map! {
                            "item_id" => id(4), "parent_id" => assigned, "asset_id" => id(3), "name" => "Box", "type" => 24, "inv_type" => 6,
                        }]),
                    },
                ]) },
            ),
        ])
        .await;
        let sent = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let log = sent.clone();
        let change = Mutation {
            operations: vec![
                Operation::Folder {
                    id: requested,
                    parent,
                    name: "Boxes".into(),
                    type_default: -1,
                },
                Operation::Links {
                    parent: requested,
                    links: vec![crate::outfits::OutfitLink {
                        target: id(3),
                        name: "Box".into(),
                        desc: String::new(),
                        folder: false,
                        inv_type: 6,
                    }],
                },
            ],
            refresh: vec![parent, requested],
            ..Default::default()
        };
        let reply = mutate_udp(
            &crate::test_http_client(),
            Some(&format!("{url}/create")),
            &format!("{url}/fetch"),
            Uuid::nil(),
            change,
            |_| std::future::ready(Ok(())),
            move |edit| {
                log.lock().expect("edits").push(edit);
                std::future::ready(Ok(()))
            },
            |_| {},
            &|_| {},
        )
        .await;
        task.abort();
        assert!(reply.is_ok(), "{reply:?}");
        let sent = sent.lock().expect("edits");
        assert!(
            !sent.iter().any(|e| matches!(e, UdpEdit::CreateFolder { .. })),
            "no CreateInventoryFolder with the capability"
        );
        let [UdpEdit::Link { parent: linked, .. }] = sent.as_slice() else {
            panic!("{sent:?}");
        };
        assert_eq!(*linked, assigned);
    }

    #[test]
    fn a_folder_update_sends_the_parent_and_type_it_has() {
        let edits = udp_edits(&patch(id(4), true, llsd_map! { "name" => "Looks" }), &known()).unwrap();
        assert_eq!(
            edits,
            [UdpEdit::UpdateFolder {
                id: id(4),
                parent: id(5),
                name: "Looks".into(),
                type_default: 47,
            }]
        );
    }

    #[test]
    fn nothing_is_guessed_for_an_item_or_folder_the_viewer_does_not_hold() {
        for folder in [false, true] {
            assert!(udp_edits(&patch(id(9), folder, llsd_map! { "name" => "New" }), &Known::default()).is_err());
        }
    }

    #[test]
    fn what_only_ais_stores_fails_rather_than_half_applies() {
        for body in [
            metadata_favorite(true),
            metadata_thumbnail(id(7)),
            llsd_map! { "name" => "New", "favorite" => llsd_map! { "toggled" => true } },
        ] {
            assert!(udp_edits(&patch(id(1), false, body), &known()).is_err());
        }
    }

    #[test]
    fn a_permissions_change_sends_the_whole_item_with_its_new_masks() {
        let body = llsd_map! { "permissions" => llsd_map! {
        "next_owner_mask" => 0x0008_2000, "group_mask" => 0x0000_4000, "everyone_mask" => 0x0000_8000 } };
        let edits = udp_edits(&patch(id(1), false, body), &known()).unwrap();
        let [UdpEdit::UpdateItem(item)] = edits.as_slice() else {
            panic!("{edits:?}");
        };
        let expected = InvItem {
            next_owner_mask: 0x0008_2000,
            group_mask: 0x0000_4000,
            everyone_mask: 0x0000_8000,
            ..known().items[&id(1)].clone()
        };
        assert_eq!(**item, expected);
        // a mask the patch leaves out stays as the viewer holds it
        let lone = llsd_map! { "permissions" => llsd_map! { "next_owner_mask" => 0x0000_a000 } };
        let edits = udp_edits(&patch(id(1), false, lone), &known()).unwrap();
        let [UdpEdit::UpdateItem(item)] = edits.as_slice() else {
            panic!("{edits:?}");
        };
        assert_eq!((item.next_owner_mask, item.group_mask, item.everyone_mask), (0x0000_a000, 0, 0));
    }

    #[test]
    fn a_sale_change_and_the_object_flags_go_in_the_item_update() {
        let body = llsd_map! { "sale_info" => llsd_map! { "sale_type" => 2, "sale_price" => 150 }, "flags" => 0x0010_0000 };
        let edits = udp_edits(&patch(id(1), false, body), &known()).unwrap();
        let [UdpEdit::UpdateItem(item)] = edits.as_slice() else {
            panic!("{edits:?}");
        };
        let expected = InvItem {
            sale_type: 2,
            sale_price: 150,
            flags: 0x0010_0000,
            ..known().items[&id(1)].clone()
        };
        assert_eq!(**item, expected);
    }

    #[test]
    fn the_properties_save_of_name_and_permissions_is_one_item_update() {
        // what the inventory Properties send on each change
        let body = llsd_map! { "name" => "New", "desc" => "Kept",
        "permissions" => llsd_map! { "next_owner_mask" => 0x0000_8000, "group_mask" => 0, "everyone_mask" => 0x0000_8000 },
        "sale_info" => llsd_map! { "sale_type" => 0, "sale_price" => 25 } };
        let edits = udp_edits(&patch(id(1), false, body), &known()).unwrap();
        let [UdpEdit::UpdateItem(item)] = edits.as_slice() else {
            panic!("{edits:?}");
        };
        let expected = InvItem {
            name: "New".into(),
            next_owner_mask: 0x0000_8000,
            everyone_mask: 0x0000_8000,
            ..known().items[&id(1)].clone()
        };
        assert_eq!(**item, expected);
    }

    #[test]
    fn what_the_item_update_cannot_carry_still_fails() {
        for body in [
            llsd_map! { "permissions" => llsd_map! { "next_owner_mask" => 0x0000_8000 }, "thumbnail" => metadata_thumbnail(id(7))["thumbnail"].clone() },
            llsd_map! { "sale_info" => llsd_map! { "sale_type" => 1 }, "favorite" => llsd_map! { "toggled" => true } },
            // the owner and the creator are the server's, not the masks'
            llsd_map! { "permissions" => llsd_map! { "owner_id" => id(9) } },
            llsd_map! { "permissions" => 0x0000_8000 },
            llsd_map! { "sale_info" => llsd_map! { "sale_type" => 7 } },
        ] {
            assert!(udp_edits(&patch(id(1), false, body), &known()).is_err());
        }
        // UpdateInventoryFolder has no permissions
        let masks = llsd_map! { "permissions" => llsd_map! { "group_mask" => 0 } };
        assert!(udp_edits(&patch(id(4), true, masks), &known()).is_err());
    }

    #[test]
    fn a_flag_or_sale_type_that_is_not_an_integer_fails() {
        // `as_u32` / `as_i32` read these as 0: every flag cleared, or off sale
        for body in [
            llsd_map! { "flags" => "1048576" },
            llsd_map! { "flags" => llsd_map! { "slam" => true } },
            llsd_map! { "flags" => 1048576.0 },
            llsd_map! { "sale_info" => llsd_map! { "sale_type" => "2" } },
            llsd_map! { "sale_info" => llsd_map! { "sale_type" => 2.0 } },
        ] {
            assert!(udp_edits(&patch(id(1), false, body.clone()), &known()).is_err(), "{body:?}");
        }
        let body = llsd_map! { "flags" => 0x0010_0000, "sale_info" => llsd_map! { "sale_type" => 2 } };
        assert!(udp_edits(&patch(id(1), false, body), &known()).is_ok());
    }

    #[test]
    fn a_permissions_and_flags_change_is_confirmed_by_its_read_back() {
        // bulk permissions on an object: masks and the slam flags it sets
        let masks = llsd_map! { "next_owner_mask" => 0x0008_2000, "group_mask" => 0, "everyone_mask" => 0x0000_8000 };
        let operations = [patch(id(1), false, llsd_map! { "permissions" => masks, "flags" => 0x0010_0000 })];
        let read = |flags: u32, everyone_mask: u32| {
            vec![FolderContents {
                folder_id: id(2),
                owner_id: id(9),
                version: 4,
                folders: Vec::new(),
                items: vec![InvItem {
                    flags,
                    next_owner_mask: 0x0008_2000,
                    everyone_mask,
                    ..known().items[&id(1)].clone()
                }],
            }]
        };
        let created = HashMap::new();
        assert!(confirmed(&operations, &created, &read(0x0010_0000, 0x0000_8000)));
        // the server adds a bit of its own: the sent ones are still set
        assert!(confirmed(&operations, &created, &read(0x0030_0000, 0x0000_8000)));
        // a sent flag missing, or a mask not taken, is not confirmed
        assert!(!confirmed(&operations, &created, &read(0, 0x0000_8000)));
        assert!(!confirmed(&operations, &created, &read(0x0010_0000, 0)));
    }

    #[test]
    fn a_rename_with_a_move_sends_the_new_parent_and_a_lone_move_sends_no_update() {
        let body = llsd_map! { "name" => "New", "parent_id" => id(8) };
        let edits = udp_edits(&patch(id(1), false, body), &known()).unwrap();
        let [UdpEdit::UpdateItem(item)] = edits.as_slice() else {
            panic!("{edits:?}");
        };
        assert_eq!(item.parent, id(8));
        let lone = llsd_map! { "parent_id" => id(8) };
        assert!(udp_edits(&patch(id(1), false, lone), &known()).unwrap().is_empty());
    }

    #[test]
    fn folders_links_and_removals_become_their_messages() {
        let folder = Operation::Folder {
            id: id(1),
            parent: id(2),
            name: "New".into(),
            type_default: -1,
        };
        assert_eq!(
            udp_edits(&folder, &Known::default()).unwrap(),
            [UdpEdit::CreateFolder {
                id: id(1),
                parent: id(2),
                name: "New".into(),
                type_default: -1,
            }]
        );
        let links = Operation::Links {
            parent: id(2),
            links: vec![crate::outfits::OutfitLink {
                target: id(3),
                name: "Hair".into(),
                desc: String::new(),
                folder: false,
                inv_type: 18,
            }],
        };
        assert_eq!(
            udp_edits(&links, &Known::default()).unwrap(),
            [UdpEdit::Link {
                parent: id(2),
                target: id(3),
                name: "Hair".into(),
                desc: String::new(),
                folder: false,
                inv_type: 18,
            }]
        );
        let delete = |folder| Operation::Delete { id: id(1), folder };
        assert_eq!(udp_edits(&delete(false), &Known::default()).unwrap(), [UdpEdit::RemoveItem(id(1))]);
        // RemoveInventoryFolder leaves the children: they are purged first
        assert_eq!(
            udp_edits(&delete(true), &Known::default()).unwrap(),
            [UdpEdit::Purge(id(1)), UdpEdit::RemoveFolder(id(1))]
        );
        assert_eq!(
            udp_edits(&Operation::Purge(id(1)), &Known::default()).unwrap(),
            [UdpEdit::Purge(id(1))]
        );
    }
}

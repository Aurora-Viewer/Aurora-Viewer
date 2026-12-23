// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   [Firestorm] newview/llaisapi.cpp, newview/llaisapi.h,
//   newview/llenvironment.cpp, newview/llenvironment.h,
//   newview/llfloaterperms.cpp, newview/llfloaterperms.h,
//   newview/llmaterialeditor.cpp, newview/llmaterialeditor.h,
//   llinventory/llpermissions.cpp, llinventory/llpermissions.h,
//   llinventory/llpermissionsflags.h,
//   newview/llpreviewnotecard.cpp, newview/llpreviewnotecard.h,
//   llinventory/llsaleinfo.cpp, llinventory/llsaleinfo.h,
//   newview/llsettingsvo.cpp, newview/llsettingsvo.h,
//   newview/llviewerinventory.cpp, newview/llviewermenufile.cpp,
//   newview/llviewermenufile.h
//     Copyright (C) 2010-2026, Linden Research, Inc.
//     originally LGPL 2.1 only
//     with changes by Ansariel Hiller (FS:Ansariel UDP-Msg, inventory over
//     UDP for OpenSim)
//   [Firestorm] newview/llfloaterscriptrecover.cpp
//     Copyright (c) 2011-2012, Kitty Barnett
//     originally LGPL 2.1
//   [Second Life viewer] newview/llappcorehttp.cpp
//     Copyright (C) 2012-2014, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Materials use CreateInventoryItem followed by UpdateMaterialAgentInventory,
//! as LLMaterialEditor::createInventoryItem (indra/newview/llmaterialeditor.cpp, originally LGPL 2.1);
//! the new item's name and rights go through AIS, or UpdateInventoryItem on a
//! grid without it (update_inventory_item, indra/newview/llviewerinventory.cpp).
//! The callback owns its request; unrelated inventory creations cannot finish it.

use super::*;
use crate::inventory::{
    InvItem,
    operations::{Mutation, Operation},
    upload::{Error, Kind, Receipt, Rejection, Request},
};

#[derive(Default)]
pub(super) struct Imports {
    creation_permissions: HashMap<u32, CreationPermissions>,
    creates: HashMap<u32, Pending>,
    /// New environment settings items waiting for their inventory callback.
    settings: HashMap<u32, SettingsCreate>,
    /// The mesh prices asked and the offers received, by request.
    meshes: Arc<Mutex<HashMap<Uuid, MeshOffer>>>,
    mesh_slots: MeshSlots,
    pub balance: Option<i32>,
}

/// Mesh prices asked at once: a queue of meshes asks for all of its prices
/// together, and the grid fails some of the requests that arrive in a burst
/// (AV-4869). The Second Life viewer gives its uploads two connections
/// (AP_UPLOADS, indra/newview/llappcorehttp.cpp).
const MESH_QUOTES_AT_ONCE: usize = 2;
/// Mesh prices waiting and offers held at once: each keeps its mesh until it
/// is uploaded, and a queue is uploaded only once all of it has its price.
const MESH_OFFERS: usize = 64;
/// How long an offer nobody gave back is held. The import window decides how
/// long a price is good for (`Imports::expire_quotes`), since it alone knows
/// the queue, and gives back those it drops (DiscardMeshQuote): this only
/// bounds one it forgot.
const MESH_OFFER_KEPT: Duration = Duration::from_secs(3600);

struct MeshSlots(Arc<tokio::sync::Semaphore>);

impl Default for MeshSlots {
    fn default() -> Self {
        Self(Arc::new(tokio::sync::Semaphore::new(MESH_QUOTES_AT_ONCE)))
    }
}

struct CreationPermissions {
    started: Instant,
    parent: Uuid,
    asset_type: i32,
    rights: crate::inventory::upload::Permissions,
}

impl CreationPermissions {
    fn update(&self, item: &InvItem, owner: Uuid) -> Option<update_inventory_item::InventoryData> {
        if item.id.is_nil() || item.parent != self.parent || item.asset_type != self.asset_type || item.owner != owner {
            return None;
        }
        let update = permission_update(item, self.rights, 0);
        ((item.next_owner_mask, item.group_mask, item.everyone_mask) != (update.next_owner_mask, update.group_mask, update.everyone_mask))
            .then_some(update)
    }
}
struct MeshOffer {
    /// None while the request waits for its turn: only the time it takes
    /// counts, then the offer's.
    started: Option<Instant>,
    upload: crate::inventory::mesh_upload::Request,
    offer: Option<crate::inventory::mesh_upload::Offer>,
    /// Dropped with the entry: its request ends there, sent or not
    /// (`price_mesh`), and leaves its turn to the next one.
    _held: tokio::sync::oneshot::Sender<()>,
}

impl MeshOffer {
    /// A price to ask, and what tells its request that it was taken back.
    fn waiting(upload: crate::inventory::mesh_upload::Request) -> (Self, tokio::sync::oneshot::Receiver<()>) {
        let (held, taken_back) = tokio::sync::oneshot::channel();
        let waiting = Self {
            started: None,
            upload,
            offer: None,
            _held: held,
        };
        (waiting, taken_back)
    }

    fn expired(&self) -> bool {
        let kept = if self.offer.is_some() {
            MESH_OFFER_KEPT
        } else {
            // the permission, the price, and their other tries
            Duration::from_secs(u64::from(self.upload.timeout_secs) + 40) * crate::inventory::mesh_upload::QUOTE_ROUNDS
        };
        self.started.is_some_and(|started| started.elapsed() > kept)
    }

    fn quoted(&mut self, offer: crate::inventory::mesh_upload::Offer) {
        // A slow fee transfer must not consume the user's confirmation time.
        self.started = Some(Instant::now());
        self.offer = Some(offer);
    }
}

/// Asks a mesh's price once one of `slots` is free, and keeps the offer. A
/// request taken back while it waits is never sent; one the server already
/// has is dropped, as it spends nothing.
async fn price_mesh(
    slots: &tokio::sync::Semaphore,
    offers: &Mutex<HashMap<Uuid, MeshOffer>>,
    token: Uuid,
    taken_back: tokio::sync::oneshot::Receiver<()>,
    ask: impl Future<Output = Result<crate::inventory::mesh_upload::Offer, Error>>,
) -> Result<crate::inventory::mesh_upload::Quote, Error> {
    let priced = async {
        let Ok(_slot) = slots.acquire().await else {
            return Err(Error::Unavailable);
        };
        match offers.lock().get_mut(&token) {
            Some(pending) => pending.started = Some(Instant::now()),
            None => return Err(Error::PriceChanged(None)),
        }
        ask.await
    };
    let answer = tokio::select! {
        biased;
        _ = taken_back => return Err(Error::PriceChanged(None)),
        answer = priced => answer,
    };
    let mut offers = offers.lock();
    match answer {
        Ok(offer) => {
            let pending = offers.get_mut(&token).ok_or(Error::PriceChanged(None))?;
            let quote = crate::inventory::mesh_upload::Quote {
                token,
                cost: offer.cost,
                data: offer.data.clone(),
            };
            pending.quoted(offer);
            Ok(quote)
        }
        Err(error) => {
            offers.remove(&token);
            Err(error)
        }
    }
}

/// LLSettingsVOBase::createInventoryItem: the item first, its asset once the
/// callback names it (onInventoryItemCreated → updateInventoryItem).
struct SettingsCreate {
    started: Instant,
    request: Uuid,
    folder: Uuid,
    data: Vec<u8>,
    /// UpdateSettingsAgentInventory and FetchInventory2.
    caps: (String, String),
    asset_type: i32,
}

fn material_save_error(reason: String) -> Error {
    let rejection = Rejection::from_message(&reason);
    log::warn!("material inventory save did not confirm: {rejection:?}");
    Error::Uncertain(rejection)
}

/// PERM_COPY (llpermissionsflags.h).
const PERM_COPY: u32 = 0x8000;
/// LLFloaterPerms::getNextOwnerPerms("Settings") with Firestorm's defaults:
/// PERM_MOVE, plus SettingsNextOwnerModify and SettingsNextOwnerTransfer
/// (on); SettingsNextOwnerCopy is not defined, so it reads as off.
const SETTINGS_NEXT_OWNER: u32 = 0x0008_0000 | 0x4000 | 0x2000;
/// PERM_MOVE | PERM_TRANSFER, LLScriptRecoverQueue::recoverNext's next
/// owner rights for a recovered script.
const SCRIPT_RECOVERY_NEXT_OWNER: u32 = 0x0008_0000 | 0x2000;

/// The capabilities of a material upload (LLObjectsMaterialItemCallback::fire,
/// indra/newview/llmaterialeditor.cpp).
#[derive(Debug, Default, PartialEq)]
struct MaterialCaps {
    /// UpdateMaterialAgentInventory, then FetchInventory2 to read the saved item.
    upload: String,
    fetch: String,
    /// InventoryAPIv3 and FetchInventoryDescendents2 for the item's name and
    /// rights; `None` on a grid without AIS (OpenSim), where they go over the
    /// circuit instead.
    ais: Option<(String, String)>,
}

impl MaterialCaps {
    /// update_inventory_item (indra/newview/llviewerinventory.cpp, `[UDP-Msg]`)
    /// picks AIS whenever the region offers InventoryAPIv3 (AISAPI::isAvailable),
    /// UpdateInventoryItem otherwise. Only the material upload itself is required.
    fn choose(upload: Option<String>, fetch: Option<String>, ais: Option<String>, descendants: Option<String>) -> Option<Self> {
        let (upload, fetch) = upload.zip(fetch)?;
        let ais = match ais {
            Some(ais) => Some((ais, descendants?)),
            None => None,
        };
        Some(Self { upload, fetch, ais })
    }
}

/// The `[UDP-Msg]` branch of update_inventory_item(id, updates, NULL) that
/// LLObjectsMaterialItemCallback::fire sends when the new material item's
/// name or rights differ from the upload's: the server's item with the new
/// name and rights, a null transaction and callback 0, as the Legacy Viewer
/// sends it (LLViewerInventoryItem::packMessage). `None` when nothing changes.
fn material_item_update(
    agent: Uuid,
    session: Uuid,
    item: &InvItem,
    name: &str,
    rights: crate::inventory::upload::Permissions,
) -> Option<UpdateInventoryItem> {
    let named = InvItem {
        name: name.to_owned(),
        ..item.clone()
    };
    let update = permission_update(&named, rights, 0);
    let changed = field_str(&update.name) != item.name
        || (update.next_owner_mask, update.group_mask, update.everyone_mask) != (item.next_owner_mask, item.group_mask, item.everyone_mask);
    if !changed {
        return None;
    }
    let mut message = UpdateInventoryItem::default();
    message.agent_data.agent_id = agent;
    message.agent_data.session_id = session;
    message.agent_data.transaction_id = Uuid::nil();
    message.inventory_data.push(update);
    Some(message)
}

struct Pending {
    started: Instant,
    request: Uuid,
    upload: Request,
    caps: MaterialCaps,
    legacy_asset: Option<Uuid>,
    permissions_applied: bool,
}

/// LLViewerInventoryItem::updateServer(false), including the legacy checksum.
pub(super) fn permission_update(
    item: &InvItem,
    rights: crate::inventory::upload::Permissions,
    callback: u32,
) -> update_inventory_item::InventoryData {
    let uuid_sum = |id: Uuid| {
        id.as_bytes()
            .as_chunks::<4>()
            .0
            .iter()
            .fold(0u32, |sum, b| sum.wrapping_add(u32::from_le_bytes([b[0], b[1], b[2], b[3]])))
    };
    let group = rights.group & item.owner_mask;
    let everyone = rights.everyone & item.owner_mask;
    let crc = [
        item.id,
        item.parent,
        item.creator,
        item.owner,
        item.last_owner,
        item.group_id,
        item.asset_id,
        item.thumbnail,
    ]
    .into_iter()
    .map(uuid_sum)
    .chain([
        item.base_mask,
        item.owner_mask,
        group,
        everyone,
        item.asset_type as u32,
        item.inv_type as u32,
        item.flags,
        item.sale_price as u32,
        u32::from(item.sale_type).wrapping_mul(0x07073096),
        item.created_at as u32,
    ])
    .fold(0u32, u32::wrapping_add);
    update_inventory_item::InventoryData {
        item_id: item.id,
        folder_id: item.parent,
        callback_id: callback,
        creator_id: item.creator,
        owner_id: item.owner,
        group_id: item.group_id,
        base_mask: item.base_mask,
        owner_mask: item.owner_mask,
        group_mask: group,
        everyone_mask: everyone,
        next_owner_mask: rights.next_owner & item.owner_mask,
        group_owned: item.group_owned,
        transaction_id: Uuid::nil(),
        type_: item.asset_type as i8,
        inv_type: item.inv_type as i8,
        flags: item.flags,
        sale_type: item.sale_type,
        sale_price: item.sale_price,
        name: str_field(&item.name),
        description: str_field(&item.desc),
        creation_date: item.created_at as i32,
        crc,
    }
}

impl Session<'_> {
    /// LLInventoryCallback creation callbacks apply group/everyone rights only
    /// after the server has named the new, owned inventory item.
    pub(super) fn remember_creation_permissions(
        &mut self,
        callback: u32,
        parent: Uuid,
        asset_type: i32,
        rights: crate::inventory::upload::Permissions,
    ) {
        self.asset_imports.creation_permissions.insert(
            callback,
            CreationPermissions {
                started: Instant::now(),
                parent,
                asset_type,
                rights,
            },
        );
    }

    pub(super) fn legacy_asset_ready(&mut self, request: Uuid, upload: Request, transaction: Uuid, asset: Uuid) {
        if upload.expected_cost > 0 && self.asset_imports.balance.is_none_or(|balance| balance < upload.expected_cost) {
            emit(
                self.sh,
                NetEvent::AssetUploaded {
                    request,
                    result: Err(Error::Rejected),
                },
            );
            return;
        }
        // upload_done_callback: the charge precedes inventory creation and
        // carries the price the user confirmed, so the simulator can reject
        // a discrepancy. The transfer itself has already completed.
        let mut charge = MoneyTransferRequest::default();
        charge.agent_data.agent_id = self.agent_id();
        charge.agent_data.session_id = self.session_id();
        charge.money_data.source_id = self.agent_id();
        charge.money_data.amount = upload.expected_cost;
        charge.money_data.transaction_type = 1101;
        self.send_main(&charge, true);
        if let Some(balance) = &mut self.asset_imports.balance {
            *balance -= upload.expected_cost;
        }
        let callback = self.inventory_callback(false);
        let mut message = CreateInventoryItem::default();
        message.agent_data.agent_id = self.agent_id();
        message.agent_data.session_id = self.session_id();
        message.inventory_block.folder_id = upload.folder;
        message.inventory_block.callback_id = callback;
        message.inventory_block.transaction_id = transaction;
        message.inventory_block.next_owner_mask = upload.permissions.next_owner;
        message.inventory_block.type_ = upload.kind.asset_type() as i8;
        message.inventory_block.inv_type = match upload.kind {
            Kind::Texture => 0,
            Kind::Sound => 1,
            Kind::Animation => 19,
            // IT_SNAPSHOT
            Kind::Snapshot => 15,
            _ => return,
        };
        message.inventory_block.wearable_type = 255;
        message.inventory_block.name = str_field(&upload.name);
        message.inventory_block.description = str_field(&upload.description);
        self.asset_imports.creates.insert(
            callback,
            Pending {
                started: Instant::now(),
                request,
                upload,
                caps: Default::default(),
                legacy_asset: Some(asset),
                permissions_applied: false,
            },
        );
        self.send_main(&message, true);
    }
    pub(super) fn quote_mesh(&mut self, request: Uuid, upload: crate::inventory::mesh_upload::Request) {
        let caps = self.main_cap("NewFileAgentInventory").zip(self.main_cap("MeshUploadFlag"));
        let Some((cap, permission)) = caps else {
            emit(
                self.sh,
                NetEvent::MeshQuoted {
                    request,
                    result: Err(Error::Unavailable),
                },
            );
            return;
        };
        if upload.validate().is_err() || self.asset_imports.meshes.lock().len() >= MESH_OFFERS {
            emit(
                self.sh,
                NetEvent::MeshQuoted {
                    request,
                    result: Err(Error::Invalid),
                },
            );
            return;
        }
        // the offer goes by its request's id, so that a draft changed before
        // its price came can take the request back (discard_mesh_quote)
        let (waiting, taken_back) = MeshOffer::waiting(upload.clone());
        self.asset_imports.meshes.lock().insert(request, waiting);
        let offers = self.asset_imports.meshes.clone();
        let slots = self.asset_imports.mesh_slots.0.clone();
        let http = self.sh.caps_http.clone();
        let events = self.sh.events.clone();
        tokio::spawn(async move {
            let ask = crate::inventory::mesh_upload::quote(&http, &cap, &permission, &upload);
            let result = price_mesh(&slots, &offers, request, taken_back, ask).await;
            let _ = events.send(NetEvent::MeshQuoted { request, result });
        });
    }

    pub(super) fn discard_mesh_quote(&mut self, token: Uuid) {
        self.asset_imports.meshes.lock().remove(&token);
    }

    pub(super) fn upload_mesh(&mut self, request: Uuid, token: Uuid) {
        // Consume before spawning. Repeating the command cannot spend twice.
        let pending = {
            let mut offers = self.asset_imports.meshes.lock();
            let pending = offers.remove(&token);
            // those behind it in the queue wait for it
            for offer in offers.values_mut().filter(|offer| offer.offer.is_some()) {
                offer.started = Some(Instant::now());
            }
            pending
        };
        let http = self.sh.caps_http.clone();
        let events = self.sh.events.clone();
        let owner = self.agent_id();
        tokio::spawn(async move {
            let result = if let Some(pending) = pending {
                if pending.expired() {
                    Err(Error::PriceChanged(None))
                } else if let Some(offer) = pending.offer {
                    crate::inventory::mesh_upload::upload(&http, offer.uploader, owner, offer.cost, pending.upload).await
                } else {
                    Err(Error::Invalid)
                }
            } else {
                Err(Error::PriceChanged(None))
            };
            let _ = events.send(NetEvent::AssetUploaded { request, result });
        });
    }

    pub(super) fn import_asset(&mut self, request: Uuid, upload: Request) {
        if upload.kind == Kind::Mesh {
            emit(
                self.sh,
                NetEvent::AssetUploaded {
                    request,
                    result: Err(Error::Invalid),
                },
            );
            return;
        }
        let invalid = upload.body().is_err();
        if invalid {
            emit(
                self.sh,
                NetEvent::AssetUploaded {
                    request,
                    result: Err(Error::Invalid),
                },
            );
            return;
        }
        let http = self.sh.caps_http.clone();
        let events = self.sh.events.clone();
        let owner = self.agent_id();
        if upload.kind != Kind::Material {
            let caps = self.main_cap("NewFileAgentInventory").zip(self.main_cap("FetchInventory2"));
            if self.main_cap("NewFileAgentInventory").is_none() {
                self.legacy_import(request, upload);
                return;
            }
            tokio::spawn(async move {
                let result = if let Some((cap, fetch)) = caps {
                    crate::inventory::upload::upload(&http, &cap, &fetch, owner, upload).await
                } else {
                    Err(Error::Unavailable)
                };
                let _ = events.send(NetEvent::AssetUploaded { request, result });
            });
            return;
        }
        let caps = MaterialCaps::choose(
            self.main_cap("UpdateMaterialAgentInventory"),
            self.main_cap("FetchInventory2"),
            self.main_cap("InventoryAPIv3"),
            self.main_cap("FetchInventoryDescendents2"),
        );
        let Some(caps) = caps else {
            emit(
                self.sh,
                NetEvent::AssetUploaded {
                    request,
                    result: Err(Error::Unavailable),
                },
            );
            return;
        };
        // Refused before CreateInventoryItem, so no empty material is left behind
        // and the reason is certain (nothing was sent).
        if let Err(reason) = crate::inventory::operations::material_content_check(&upload.data) {
            log::warn!("material {} not uploaded: {reason}", upload.name);
            emit(
                self.sh,
                NetEvent::AssetUploaded {
                    request,
                    result: Err(Error::Refused(Rejection::from_message(&reason))),
                },
            );
            return;
        }
        if self.asset_imports.creates.len() >= 8 || upload.expected_cost != 0 {
            emit(
                self.sh,
                NetEvent::AssetUploaded {
                    request,
                    result: Err(Error::Invalid),
                },
            );
            return;
        }
        let callback = self.inventory_callback(false);
        let mut message = CreateInventoryItem::default();
        message.agent_data.agent_id = owner;
        message.agent_data.session_id = self.session_id();
        message.inventory_block.folder_id = upload.folder;
        message.inventory_block.callback_id = callback;
        message.inventory_block.next_owner_mask = upload.permissions.next_owner;
        message.inventory_block.type_ = 57;
        message.inventory_block.inv_type = 26;
        message.inventory_block.wearable_type = 255;
        message.inventory_block.transaction_id = Uuid::new_v4();
        message.inventory_block.name = str_field(&upload.name);
        message.inventory_block.description = str_field(&upload.description);
        self.asset_imports.creates.insert(
            callback,
            Pending {
                started: Instant::now(),
                request,
                upload,
                caps,
                legacy_asset: None,
                permissions_applied: false,
            },
        );
        self.send_main(&message, true);
    }

    /// LLSettingsVOBase::createInventoryItem (create_inventory_settings): a
    /// new sky, water or day cycle item in `parent`, its asset uploaded once
    /// the simulator has created it.
    pub(super) fn create_settings_item(
        &mut self,
        request: Uuid,
        parent: Uuid,
        name: String,
        subtype: u8,
        next_owner_mask: Option<u32>,
        data: Vec<u8>,
    ) {
        let fail = |sh: &Shared, reason: &str| {
            emit(
                sh,
                NetEvent::InventoryContentSaved {
                    request,
                    item: Uuid::nil(),
                    result: Err(reason.to_owned()),
                },
            );
        };
        // isInventoryEnabled: both settings capabilities ("SettingsUnsuported")
        let caps = self
            .main_cap("UpdateSettingsAgentInventory")
            .filter(|_| self.main_cap("UpdateSettingsTaskInventory").is_some())
            .zip(self.main_cap("FetchInventory2"));
        let Some(caps) = caps else {
            fail(self.sh, aurora_i18n::tr!("session-saving-is-unavailable-in-this-region"));
            return;
        };
        if self.asset_imports.settings.len() >= 8 || subtype > 2 {
            fail(self.sh, aurora_i18n::tr!("session-saving-is-unavailable-in-this-region"));
            return;
        }
        let callback = self.inventory_callback(false);
        let mut message = CreateInventoryItem::default();
        message.agent_data.agent_id = self.agent_id();
        message.agent_data.session_id = self.session_id();
        message.inventory_block.folder_id = parent;
        message.inventory_block.callback_id = callback;
        message.inventory_block.transaction_id = Uuid::new_v4();
        message.inventory_block.next_owner_mask = next_owner_mask.unwrap_or(SETTINGS_NEXT_OWNER);
        // AT_SETTINGS, IT_SETTINGS; the settings type rides in the
        // wearable type field (create_inventory_settings)
        message.inventory_block.type_ = 56;
        message.inventory_block.inv_type = 25;
        message.inventory_block.wearable_type = subtype;
        message.inventory_block.name = str_field(&name);
        message.inventory_block.description = str_field("");
        self.asset_imports.settings.insert(
            callback,
            SettingsCreate {
                started: Instant::now(),
                request,
                folder: parent,
                data,
                caps,
                asset_type: 56,
            },
        );
        self.send_main(&message, true);
    }

    /// LLPreviewNotecard::onSaveComplete / create_inventory_item: use the
    /// server's callback id before uploading, exactly as for settings items.
    pub(super) fn create_notecard_item(
        &mut self,
        request: Uuid,
        parent: Uuid,
        name: String,
        data: Vec<u8>,
        permissions: Option<crate::inventory::upload::Permissions>,
    ) {
        let caps = self.main_cap("UpdateNotecardAgentInventory").zip(self.main_cap("FetchInventory2"));
        let valid =
            !parent.is_nil() && !name.trim().is_empty() && name.len() <= 255 && crate::inventory::notecard::Notecard::decode(&data).is_ok();
        let Some(caps) = caps.filter(|_| valid && self.asset_imports.settings.len() < 8) else {
            emit(
                self.sh,
                NetEvent::InventoryContentSaved {
                    request,
                    item: Uuid::nil(),
                    result: Err(aurora_i18n::tr!("session-saving-is-unavailable-in-this-region").into()),
                },
            );
            return;
        };
        let callback = self.inventory_callback(false);
        let mut message = CreateInventoryItem::default();
        message.agent_data.agent_id = self.agent_id();
        message.agent_data.session_id = self.session_id();
        message.inventory_block.folder_id = parent;
        message.inventory_block.callback_id = callback;
        // create_new_item (indra/newview/llviewerinventory.cpp) leaves the
        // transaction null: this new note has no previously uploaded asset.
        message.inventory_block.next_owner_mask = permissions.map_or(0x7fff_ffff, |rights| rights.next_owner);
        if let Some(rights) = permissions {
            self.remember_creation_permissions(callback, parent, 7, rights);
        }
        message.inventory_block.type_ = 7;
        message.inventory_block.inv_type = 7;
        message.inventory_block.wearable_type = 255;
        message.inventory_block.name = str_field(&name);
        self.asset_imports.settings.insert(
            callback,
            SettingsCreate {
                started: Instant::now(),
                request,
                folder: parent,
                data,
                caps,
                asset_type: 7,
            },
        );
        self.send_main(&message, true);
    }

    /// LLScriptRecoverQueue::recoverNext (indra/newview/
    /// llfloaterscriptrecover.cpp): a script item under `parent` with
    /// PERM_MOVE | PERM_TRANSFER for the next owner and no transaction, its
    /// text uploaded once the callback names it (onCreateScript).
    pub(super) fn create_script_item(&mut self, request: Uuid, parent: Uuid, name: String, description: String, source: String) {
        let cap = self.main_cap("UpdateScriptAgent");
        let valid = !parent.is_nil() && !name.trim().is_empty() && name.len() <= 255 && source.len() <= crate::scripts::MAX_SOURCE;
        let Some(cap) = cap.filter(|_| valid && self.asset_imports.settings.len() < 8) else {
            emit(
                self.sh,
                NetEvent::InventoryContentSaved {
                    request,
                    item: Uuid::nil(),
                    result: Err(aurora_i18n::tr!("script-save-unavailable").into()),
                },
            );
            return;
        };
        let callback = self.inventory_callback(false);
        let mut message = CreateInventoryItem::default();
        message.agent_data.agent_id = self.agent_id();
        message.agent_data.session_id = self.session_id();
        message.inventory_block.folder_id = parent;
        message.inventory_block.callback_id = callback;
        message.inventory_block.next_owner_mask = SCRIPT_RECOVERY_NEXT_OWNER;
        // AT_LSL_TEXT, IT_LSL, NO_INV_SUBTYPE
        message.inventory_block.type_ = 10;
        message.inventory_block.inv_type = 10;
        message.inventory_block.wearable_type = 0;
        message.inventory_block.name = str_field(&name);
        message.inventory_block.description = str_field(&description);
        self.asset_imports.settings.insert(
            callback,
            SettingsCreate {
                started: Instant::now(),
                request,
                folder: parent,
                data: source.into_bytes(),
                // the text goes up through UpdateScriptAgent alone
                caps: (cap, String::new()),
                asset_type: 10,
            },
        );
        self.send_main(&message, true);
    }

    /// onCreateScript / onSavedScript: the recovered text, compiled for Mono.
    /// A script that does not compile is saved all the same, as the Legacy
    /// Viewer does (only an HTTP failure fails the recovery).
    fn recovered_script_created(&mut self, pending: SettingsCreate, item: &InvItem) {
        let http = self.sh.caps_http.clone();
        let events = self.sh.events.clone();
        let mut item = item.clone();
        tokio::spawn(async move {
            let target = crate::scripts::ScriptTarget {
                object: Uuid::nil(),
                item: item.id,
            };
            let options = crate::scripts::ScriptOptions {
                compile: crate::scripts::CompileTarget::for_item(item.flags),
                running: false,
                experience: Uuid::nil(),
            };
            let source = String::from_utf8_lossy(&pending.data).into_owned();
            let result = crate::scripts::save(&http, &pending.caps.0, target, options, source)
                .await
                .map(|saved| {
                    item.asset_id = saved.asset;
                    item.clone()
                });
            let _ = events.send(NetEvent::InventoryContentSaved {
                request: pending.request,
                item: item.id,
                result,
            });
        });
    }

    /// onInventoryItemCreated: everyone may copy the new settings item, then its asset
    /// goes up (updateInventoryItem).
    fn settings_created(&mut self, pending: SettingsCreate, item: &InvItem) {
        let owner = self.agent_id();
        if item.id.is_nil() || item.asset_type != pending.asset_type || item.parent != pending.folder || item.owner != owner {
            emit(
                self.sh,
                NetEvent::InventoryContentSaved {
                    request: pending.request,
                    item: item.id,
                    result: Err(aurora_i18n::tr!("inventory-operations-the-server-did-not-confirm-the-save").into()),
                },
            );
            return;
        }
        if pending.asset_type == 10 {
            self.recovered_script_created(pending, item);
            return;
        }
        if pending.asset_type == 56 && item.everyone_mask != PERM_COPY {
            let callback = self.inventory_callback(false);
            let mut message = UpdateInventoryItem::default();
            message.agent_data.agent_id = owner;
            message.agent_data.session_id = self.session_id();
            message.agent_data.transaction_id = Uuid::new_v4();
            let rights = crate::inventory::upload::Permissions {
                next_owner: item.next_owner_mask,
                group: item.group_mask,
                everyone: PERM_COPY,
            };
            message.inventory_data.push(permission_update(item, rights, callback));
            self.send_main(&message, true);
        }
        let http = self.sh.caps_http.clone();
        let events = self.sh.events.clone();
        let id = item.id;
        tokio::spawn(async move {
            let (cap, fetch) = pending.caps;
            let result = crate::inventory::operations::save_content(&http, &cap, &fetch, owner, id, pending.asset_type, pending.data).await;
            let _ = events.send(NetEvent::InventoryContentSaved {
                request: pending.request,
                item: id,
                result,
            });
        });
    }

    pub(super) fn asset_created(&mut self, callback: u32, item: &InvItem) {
        if let Some(pending) = self.asset_imports.creation_permissions.remove(&callback)
            && let Some(update) = pending.update(item, self.agent_id())
        {
            let mut message = UpdateInventoryItem::default();
            message.agent_data.agent_id = self.agent_id();
            message.agent_data.session_id = self.session_id();
            message.agent_data.transaction_id = Uuid::new_v4();
            message.inventory_data.push(update);
            self.send_main(&message, true);
        }
        if let Some(pending) = self.asset_imports.settings.remove(&callback) {
            self.settings_created(pending, item);
            return;
        }
        let Some(mut pending) = self.asset_imports.creates.remove(&callback) else {
            return;
        };
        if let Some(asset) = pending.legacy_asset {
            let valid = !item.id.is_nil()
                && item.asset_id == asset
                && item.parent == pending.upload.folder
                && item.asset_type == pending.upload.kind.asset_type()
                && item.owner == self.agent_id();
            let rights = pending.upload.permissions;
            let masks_match = item.group_mask == (rights.group & item.owner_mask)
                && item.everyone_mask == (rights.everyone & item.owner_mask)
                && item.next_owner_mask == (rights.next_owner & item.owner_mask);
            if valid && !masks_match && !pending.permissions_applied {
                let callback = self.inventory_callback(false);
                let mut message = UpdateInventoryItem::default();
                message.agent_data.agent_id = self.agent_id();
                message.agent_data.session_id = self.session_id();
                message.agent_data.transaction_id = Uuid::new_v4();
                message.inventory_data.push(permission_update(item, rights, callback));
                pending.permissions_applied = true;
                self.asset_imports.creates.insert(callback, pending);
                self.send_main(&message, true);
                return;
            }
            let result = if item.asset_id == asset
                && item.parent == pending.upload.folder
                && item.asset_type == pending.upload.kind.asset_type()
                && item.owner == self.agent_id()
                && valid
                && masks_match
            {
                Ok(Receipt {
                    item: item.clone(),
                    cost: pending.upload.expected_cost,
                })
            } else {
                Err(Error::Verification)
            };
            emit(
                self.sh,
                NetEvent::AssetUploaded {
                    request: pending.request,
                    result,
                },
            );
            return;
        }
        let http = self.sh.caps_http.clone();
        let events = self.sh.events.clone();
        let owner = self.agent_id();
        let item = item.clone();
        let valid = !item.id.is_nil() && item.parent == pending.upload.folder && item.asset_type == 57 && item.owner == owner;
        // Without AIS the name and rights go over the circuit before the
        // material, in the order of LLObjectsMaterialItemCallback::fire.
        if valid
            && pending.caps.ais.is_none()
            && let Some(message) = material_item_update(owner, self.session_id(), &item, &pending.upload.name, pending.upload.permissions)
        {
            self.send_main(&message, true);
        }
        tokio::spawn(async move {
            let request = pending.request;
            let result = async {
                if !valid {
                    return Err(Error::Response);
                }
                let MaterialCaps { upload: cap, fetch, ais } = pending.caps;
                // LLObjectsMaterialItemCallback::fire (indra/newview/llmaterialeditor.cpp)
                // uploads the material whatever becomes of the name and rights
                // update: an item left without its material would never load.
                if let Some((ais, descendants)) = ais {
                    let rights = pending.upload.permissions;
                    let change = Mutation {
                        operations: vec![Operation::Patch {
                            id: item.id,
                            folder: false,
                            body: aurora_llsd::llsd_map! {
                                "name" => pending.upload.name.as_str(), "desc" => pending.upload.description.as_str(),
                                "permissions" => aurora_llsd::llsd_map! { "next_owner_mask" => rights.next_owner as i32,
                                    "group_mask" => rights.group as i32, "everyone_mask" => rights.everyone as i32 }
                            },
                        }],
                        refresh: vec![item.parent],
                        ..Default::default()
                    };
                    if let Err(reason) = crate::inventory::operations::mutate(&http, &ais, &descendants, owner, change).await {
                        log::warn!("material item name and rights not confirmed, its material is sent anyway: {reason}");
                    }
                }
                let saved = crate::inventory::operations::save_content(&http, &cap, &fetch, owner, item.id, 57, pending.upload.data)
                    .await
                    .map_err(material_save_error)?;
                if saved.id != item.id
                    || saved.parent != item.parent
                    || saved.owner != owner
                    || saved.asset_type != 57
                    || saved.asset_id.is_nil()
                {
                    return Err(Error::Verification);
                }
                Ok(Receipt { item: saved, cost: 0 })
            }
            .await;
            let _ = events.send(NetEvent::AssetUploaded { request, result });
        });
    }

    pub(super) fn expire_asset_imports(&mut self) {
        self.asset_imports
            .creation_permissions
            .retain(|_, pending| pending.started.elapsed() < Duration::from_secs(60));
        self.asset_imports.meshes.lock().retain(|_, pending| !pending.expired());
        self.asset_imports.settings.retain(|_, pending| {
            if pending.started.elapsed() < Duration::from_secs(60) {
                return true;
            }
            emit(
                self.sh,
                NetEvent::InventoryContentSaved {
                    request: pending.request,
                    item: Uuid::nil(),
                    result: Err(aurora_i18n::tr!("inventory-operations-the-server-did-not-confirm-the-save").into()),
                },
            );
            false
        });
        self.asset_imports.creates.retain(|_, pending| {
            if pending.started.elapsed() < Duration::from_secs(60) {
                return true;
            }
            log::warn!("asset import creation timed out before the simulator confirmed inventory item creation");
            emit(
                self.sh,
                NetEvent::AssetUploaded {
                    request: pending.request,
                    result: Err(Error::Unknown),
                },
            );
            false
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A Properties change on a grid without AIS: the masks and the sale
    /// info packed as LLViewerInventoryItem::packMessage does, and the
    /// checksum following them (LLInventoryItem::getCRC32).
    #[test]
    fn a_properties_change_over_the_circuit_packs_its_masks_sale_and_checksum() {
        use crate::inventory::operations::{Known, Operation, UdpEdit, udp_edits};
        let item = InvItem {
            id: Uuid::from_u128(1),
            parent: Uuid::from_u128(2),
            asset_type: 7,
            inv_type: 7,
            name: "Note".into(),
            owner_mask: 0x7fff_ffff,
            base_mask: 0x7fff_ffff,
            next_owner_mask: 0x7fff_ffff,
            ..Default::default()
        };
        let known = Known {
            items: std::collections::HashMap::from([(item.id, item.clone())]),
            ..Default::default()
        };
        let body = aurora_llsd::llsd_map! {
            "name" => "Note", "desc" => "",
            "permissions" => aurora_llsd::llsd_map! { "next_owner_mask" => 0x0008_2000, "group_mask" => 0x0000_4000, "everyone_mask" => 0x0000_8000 },
            "sale_info" => aurora_llsd::llsd_map! { "sale_type" => 2, "sale_price" => 10 }
        };
        let edits = udp_edits(
            &Operation::Patch {
                id: item.id,
                folder: false,
                body,
            },
            &known,
        )
        .expect("fits the circuit");
        let [UdpEdit::UpdateItem(edited)] = edits.as_slice() else {
            panic!("{edits:?}");
        };
        let rights = crate::inventory::upload::Permissions {
            next_owner: edited.next_owner_mask,
            group: edited.group_mask,
            everyone: edited.everyone_mask,
        };
        let sent = permission_update(edited, rights, 0);
        assert_eq!(
            (sent.next_owner_mask, sent.group_mask, sent.everyone_mask),
            (0x0008_2000, 0x0000_4000, 0x0000_8000)
        );
        assert_eq!((sent.sale_type, sent.sale_price), (2, 10));
        let before = permission_update(
            &item,
            crate::inventory::upload::Permissions {
                next_owner: 0,
                group: 0,
                everyone: 0,
            },
            0,
        );
        // the group and everyone masks count, the next owner's does not
        // (LLPermissions::getCRC32), the sale info as LLSaleInfo::getCRC32
        assert_eq!(sent.crc, before.crc.wrapping_add(0x0000_4000 + 0x0000_8000 + 10 + 2 * 0x0707_3096));
    }

    #[test]
    fn material_save_error_keeps_the_server_reason() {
        assert_eq!(
            material_save_error("server rejected blend map".into()),
            Error::Uncertain(Rejection {
                status: None,
                identifier: String::new(),
                messages: vec!["server rejected blend map".into()],
            })
        );
    }

    #[test]
    fn material_rights_use_ais_when_offered_and_the_circuit_otherwise() {
        let cap = |name: &str| Some(name.to_owned());
        assert_eq!(
            MaterialCaps::choose(cap("up"), cap("fetch"), cap("ais"), cap("desc")),
            Some(MaterialCaps {
                upload: "up".into(),
                fetch: "fetch".into(),
                ais: Some(("ais".into(), "desc".into())),
            })
        );
        // OpenSim: no InventoryAPIv3, the upload still starts (#4253)
        for descendants in [None, cap("desc")] {
            assert_eq!(
                MaterialCaps::choose(cap("up"), cap("fetch"), None, descendants),
                Some(MaterialCaps {
                    upload: "up".into(),
                    fetch: "fetch".into(),
                    ais: None,
                })
            );
        }
        assert_eq!(MaterialCaps::choose(None, cap("fetch"), cap("ais"), cap("desc")), None);
        assert_eq!(MaterialCaps::choose(cap("up"), None, None, None), None);
        assert_eq!(MaterialCaps::choose(cap("up"), cap("fetch"), cap("ais"), None), None);
    }

    #[test]
    fn material_udp_update_renames_and_applies_rights_like_the_legacy_viewer() {
        let (agent, session) = (Uuid::from_u128(5), Uuid::from_u128(6));
        let item = InvItem {
            id: Uuid::from_u128(1),
            parent: Uuid::from_u128(2),
            creator: agent,
            owner: agent,
            asset_type: 57,
            inv_type: 26,
            name: "Material".into(),
            desc: "PBR".into(),
            owner_mask: 0x7fff_ffff,
            base_mask: 0x7fff_ffff,
            next_owner_mask: 0x7fff_ffff,
            created_at: 12,
            ..Default::default()
        };
        let rights = crate::inventory::upload::Permissions {
            next_owner: 0x8_2000,
            group: 0,
            everyone: PERM_COPY,
        };
        let message = material_item_update(agent, session, &item, "Brick", rights).unwrap();
        assert_eq!(message.agent_data.agent_id, agent);
        assert_eq!(message.agent_data.session_id, session);
        assert_eq!(message.agent_data.transaction_id, Uuid::nil());
        let [data] = message.inventory_data.as_slice() else {
            panic!("one InventoryData block");
        };
        let renamed = InvItem {
            name: "Brick".into(),
            ..item.clone()
        };
        assert_eq!(*data, permission_update(&renamed, rights, 0));
        assert_eq!((data.item_id, data.folder_id, data.callback_id), (item.id, item.parent, 0));
        assert_eq!(data.transaction_id, Uuid::nil());
        assert_eq!((data.type_, data.inv_type), (57, 26));
        assert_eq!(
            (field_str(&data.name), field_str(&data.description)),
            ("Brick".to_owned(), "PBR".to_owned())
        );
        assert_eq!(
            (data.next_owner_mask, data.group_mask, data.everyone_mask),
            (0x8_2000, 0, PERM_COPY)
        );

        // fire only updates when the name or the rights differ
        let applied = InvItem {
            name: "Brick".into(),
            next_owner_mask: 0x8_2000,
            group_mask: 0,
            everyone_mask: PERM_COPY,
            ..item.clone()
        };
        assert!(material_item_update(agent, session, &applied, "Brick", rights).is_none());
        assert!(material_item_update(agent, session, &applied, "Stone", rights).is_some());
    }

    #[test]
    fn creation_defaults_only_update_the_expected_owned_item_and_preserve_owner_rights() {
        let owner = Uuid::from_u128(1);
        let mut item = InvItem {
            id: Uuid::from_u128(2),
            parent: Uuid::from_u128(3),
            owner,
            asset_type: 7,
            owner_mask: 0x7fff_ffff,
            base_mask: 0x7fff_ffff,
            next_owner_mask: 0x7fff_ffff,
            ..Default::default()
        };
        let pending = CreationPermissions {
            started: Instant::now(),
            parent: item.parent,
            asset_type: 7,
            rights: crate::inventory::upload::Permissions {
                next_owner: 0x8_2000,
                group: 0x8_c000,
                everyone: 0x8000,
            },
        };
        let update = pending.update(&item, owner).unwrap();
        assert_eq!(
            (update.next_owner_mask, update.group_mask, update.everyone_mask),
            (0x8_2000, 0x8_c000, 0x8000)
        );
        assert_eq!((update.owner_mask, update.base_mask), (item.owner_mask, item.base_mask));
        for (parent, asset_type, item_owner) in [
            (Uuid::nil(), 7, owner),
            (item.parent, 10, owner),
            (item.parent, 7, Uuid::from_u128(4)),
        ] {
            assert!(
                pending
                    .update(
                        &InvItem {
                            parent,
                            asset_type,
                            owner: item_owner,
                            ..item.clone()
                        },
                        owner
                    )
                    .is_none()
            );
        }
        item.owner_mask = 0x2000;
        let update = pending.update(&item, owner).unwrap();
        assert_eq!((update.next_owner_mask, update.group_mask, update.everyone_mask), (0x2000, 0, 0));
    }

    fn mesh_upload() -> crate::inventory::mesh_upload::Request {
        crate::inventory::mesh_upload::Request {
            folder: Uuid::from_u128(1),
            texture_folder: Uuid::from_u128(2),
            name: "Mesh".into(),
            description: String::new(),
            query: Arc::new(vec![1]),
            resources: Arc::new(vec![1]),
            timeout_secs: 600,
        }
    }

    #[test]
    fn mesh_import_parity_slow_quote_keeps_the_full_transfer_and_confirmation_windows() {
        let (mut pending, _taken_back) = MeshOffer::waiting(mesh_upload());
        assert!(!pending.expired(), "the time spent waiting for its turn does not count");
        pending.started = Some(Instant::now() - Duration::from_secs(400));
        assert!(!pending.expired(), "a fee request can take the configured 600 seconds");
        pending.quoted(crate::inventory::mesh_upload::Offer {
            uploader: String::new(),
            cost: 0,
            data: Llsd::Undef,
        });
        assert!(!pending.expired(), "confirmation time starts when the quote arrives");
        pending.started = Some(Instant::now() - Duration::from_secs(301));
        assert!(!pending.expired(), "the import window alone says when a price is too old");
        pending.started = Some(Instant::now() - MESH_OFFER_KEPT - Duration::from_secs(1));
        assert!(pending.expired(), "an offer never given back is not held for ever");
    }

    /// A queue of meshes asks for its prices two at a time, and a request
    /// taken back while it waits is never sent.
    #[tokio::test]
    async fn mesh_prices_are_asked_two_at_a_time_and_not_once_taken_back() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let slots = MeshSlots::default().0;
        let offers = Arc::new(Mutex::new(HashMap::new()));
        let gate = Arc::new(tokio::sync::Semaphore::new(0));
        let (asked, busy, peak) = (
            Arc::new(AtomicUsize::new(0)),
            Arc::new(AtomicUsize::new(0)),
            Arc::new(AtomicUsize::new(0)),
        );
        let ids: Vec<_> = (1..=6).map(Uuid::from_u128).collect();
        let mut tasks = Vec::new();
        for (index, id) in ids.iter().copied().enumerate() {
            let (waiting, taken_back) = MeshOffer::waiting(mesh_upload());
            offers.lock().insert(id, waiting);
            let (slots, offers, gate) = (slots.clone(), offers.clone(), gate.clone());
            let (asked, busy, peak) = (asked.clone(), busy.clone(), peak.clone());
            tasks.push(tokio::spawn(async move {
                let ask = async {
                    asked.fetch_add(1, Ordering::SeqCst);
                    peak.fetch_max(busy.fetch_add(1, Ordering::SeqCst) + 1, Ordering::SeqCst);
                    gate.acquire().await.expect("an open gate").forget();
                    busy.fetch_sub(1, Ordering::SeqCst);
                    // the second one fails: it gives its turn back all the same
                    if index == 1 {
                        return Err(Error::Rejected);
                    }
                    Ok(crate::inventory::mesh_upload::Offer {
                        uploader: String::new(),
                        cost: index as i32,
                        data: Llsd::Undef,
                    })
                };
                price_mesh(&slots, &offers, id, taken_back, ask).await
            }));
            // in the queue's order
            tokio::task::yield_now().await;
        }
        assert!(
            crate::test_http::eventually(Duration::from_secs(5), || asked.load(Ordering::SeqCst) == 2).await,
            "two prices are asked"
        );
        assert!(offers.lock()[&ids[5]].started.is_none(), "it waits for its turn");
        offers.lock().remove(&ids[4]);
        gate.add_permits(ids.len());
        let mut results = Vec::new();
        for task in tasks {
            results.push(task.await.expect("price"));
        }
        assert_eq!(peak.load(Ordering::SeqCst), MESH_QUOTES_AT_ONCE);
        assert_eq!(asked.load(Ordering::SeqCst), 5, "the one taken back is never sent");
        assert!(matches!(results[1], Err(Error::Rejected)));
        assert!(matches!(results[4], Err(Error::PriceChanged(None))));
        for index in [0, 2, 3, 5] {
            let quote = results[index].as_ref().expect("a price");
            assert_eq!((quote.token, quote.cost), (ids[index], index as i32));
        }
        let mut held: Vec<_> = offers.lock().keys().copied().collect();
        held.sort();
        assert_eq!(held, [ids[0], ids[2], ids[3], ids[5]], "the offers go by their requests");
    }

    /// A request taken back while the server has it leaves its turn at once:
    /// a server slow to answer does not hold the next prices.
    #[tokio::test]
    async fn a_mesh_price_taken_back_leaves_its_turn_at_once() {
        use std::sync::atomic::{AtomicBool, Ordering};
        let slots = tokio::sync::Semaphore::new(1);
        let offers = Mutex::new(HashMap::new());
        let id = Uuid::from_u128(1);
        let (waiting, taken_back) = MeshOffer::waiting(mesh_upload());
        offers.lock().insert(id, waiting);
        let asked = AtomicBool::new(false);
        let ask = async {
            asked.store(true, Ordering::SeqCst);
            std::future::pending::<Result<crate::inventory::mesh_upload::Offer, Error>>().await
        };
        let take_back = async {
            assert!(crate::test_http::eventually(Duration::from_secs(5), || asked.load(Ordering::SeqCst)).await);
            assert_eq!(slots.available_permits(), 0);
            offers.lock().remove(&id);
        };
        let both = async { tokio::join!(price_mesh(&slots, &offers, id, taken_back, ask), take_back) };
        let (price, ()) = tokio::time::timeout(Duration::from_secs(10), both).await.expect("the request ends");
        assert!(matches!(price, Err(Error::PriceChanged(None))));
        assert_eq!(slots.available_permits(), 1);
    }

    #[test]
    fn legacy_rights_update_preserves_identity_and_clamps_to_owned_permissions() {
        let item = InvItem {
            id: Uuid::from_u128(1),
            parent: Uuid::from_u128(2),
            asset_id: Uuid::from_u128(3),
            creator: Uuid::from_u128(4),
            owner: Uuid::from_u128(5),
            asset_type: 20,
            inv_type: 19,
            name: "Motion".into(),
            desc: "Test".into(),
            owner_mask: 0x0008a000,
            base_mask: 0x7fff_ffff,
            flags: 7,
            created_at: 12,
            ..Default::default()
        };
        let update = permission_update(
            &item,
            crate::inventory::upload::Permissions {
                next_owner: 0x7fff_ffff,
                group: 0x7fff_ffff,
                everyone: 0x7fff_ffff,
            },
            9,
        );
        assert_eq!(update.item_id, item.id);
        assert_eq!(update.folder_id, item.parent);
        assert_eq!(update.callback_id, 9);
        assert_eq!(update.transaction_id, Uuid::nil());
        assert_eq!(update.group_mask, item.owner_mask);
        assert_eq!(update.everyone_mask, item.owner_mask);
        assert_eq!(update.next_owner_mask, item.owner_mask);
        assert_eq!(update.type_, 20);
        assert_eq!(update.inv_type, 19);
        assert_eq!(field_str(&update.name), "Motion");
        assert_eq!(field_str(&update.description), "Test");
        // UUID bytes use little-endian words; the next-owner mask is omitted
        // by the protocol checksum, as LLPermissions::getCRC32 specifies.
        assert_eq!(
            update.crc,
            0x0f00_0000u32
                .wrapping_add(item.base_mask)
                .wrapping_add(item.owner_mask * 3)
                .wrapping_add(20 + 19 + 7 + 12)
        );
    }
}

// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/llagentwearables.cpp, newview/llagentwearables.h,
//   newview/llviewerinventory.cpp, newview/llviewerinventory.h,
//   llappearance/llwearabletype.cpp, llappearance/llwearabletype.h
//     Copyright (C) 2010-2026, Linden Research, Inc.
//     originally LGPL 2.1 only
//     with changes by Ansariel Hiller (FS:Ansariel UDP-Msg, inventory over
//     UDP for OpenSim)
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! LLAgentWearables::saveWearable/saveWearableAs and update_inventory_item
//! (Firestorm indra/newview, originally LGPL 2.1). Upload the asset, preserve
//! permissions through CopyInventoryItem, then use the transaction hash_id
//! in AIS and read the item back before reporting a successful save. Without
//! AIS (OpenSim), the transaction goes in UpdateInventoryItem over the
//! circuit, as LLViewerInventoryItem::updateServer's [UDP-Msg] branch. A
//! save in place that renames the item (saveWearable's `new_name`) sends the
//! new name in that same update; the asset keeps the name it was given.

use super::*;
use crate::inventory::{InvItem, operations::CopyItem};
use aurora_llsd::llsd_map;

pub(super) struct Pending {
    pub request: Uuid,
    pub item: InvItem,
    pub copy_name: Option<String>,
    /// The item's new name, sent with the asset's transaction.
    pub rename: Option<String>,
    pub transaction: Uuid,
    pub asset: Uuid,
    pub started: Instant,
}

/// LLWearableType: the four body parts and the thirteen clothing types.
fn editable(asset_type: i32, flags: u32) -> bool {
    matches!((asset_type, flags & 0xff), (13, 0..=3) | (5, 4..=16))
}

/// Why a save failed, worded for the kind of wearable saved.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Failure {
    Denied,
    Rejected,
    Interrupted,
    Unconfirmed,
    Unavailable,
}

pub(super) fn failure(item: &InvItem, why: Failure) -> String {
    if !matches!((item.asset_type, item.flags & 0xff), (13, 0) | (5, 15)) {
        return match why {
            Failure::Denied => aurora_i18n::tr!("wearable-save-denied"),
            Failure::Rejected => aurora_i18n::tr!("wearable-save-rejected"),
            Failure::Interrupted => aurora_i18n::tr!("wearable-save-interrupted"),
            Failure::Unconfirmed => aurora_i18n::tr!("wearable-save-unconfirmed"),
            Failure::Unavailable => aurora_i18n::tr!("wearable-save-unavailable"),
        }
        .into();
    }
    let physics = item.asset_type == 5;
    match (why, physics) {
        (Failure::Denied, false) => aurora_i18n::tr!("shape-save-denied"),
        (Failure::Denied, true) => aurora_i18n::tr!("physics-save-denied"),
        (Failure::Rejected, false) => aurora_i18n::tr!("shape-save-rejected"),
        (Failure::Rejected, true) => aurora_i18n::tr!("physics-save-rejected"),
        (Failure::Interrupted, false) => aurora_i18n::tr!("shape-save-interrupted"),
        (Failure::Interrupted, true) => aurora_i18n::tr!("physics-save-interrupted"),
        (Failure::Unconfirmed, false) => aurora_i18n::tr!("shape-save-unconfirmed"),
        (Failure::Unconfirmed, true) => aurora_i18n::tr!("physics-save-unconfirmed"),
        (Failure::Unavailable, false) => aurora_i18n::tr!("shape-save-unavailable"),
        (Failure::Unavailable, true) => aurora_i18n::tr!("physics-save-unavailable"),
    }
    .into()
}

/// A name the item may take: what LLInventoryObject::correctInventoryName
/// (indra/llinventory/llinventory.cpp) leaves, at most
/// DB_INV_ITEM_NAME_STR_LEN (63) bytes, trimmed, not empty, without `|` nor
/// control characters. The editor cleans it before; a name it did not clean
/// is refused, never changed here.
fn valid_name(name: &str) -> bool {
    !name.is_empty() && name.len() <= 63 && name.trim() == name && !name.chars().any(|c| c.is_control() || c == '|')
}

fn eligible(item: &InvItem, owner: Uuid, copy: bool) -> bool {
    !item.id.is_nil()
        && item.owner == owner
        && editable(item.asset_type, item.flags)
        && item.owner_mask & if copy { 0x8000 } else { 0x4000 } != 0
}

/// The item read back is the saved one: same kind of wearable as before.
fn same_kind(a: &InvItem, b: &InvItem) -> bool {
    a.asset_type == b.asset_type && a.flags & 0xff == b.flags & 0xff
}

async fn commit_asset(http: &reqwest::Client, cap: &str, fetch: &str, owner: Uuid, pending: &Pending) -> Result<InvItem, String> {
    let mut body = llsd_map! {"hash_id"=>pending.transaction};
    // Only the asset changes, and the name when the editor renamed the item
    // (saveWearable's template item, item_name); no rewritten ownership,
    // sale or masks.
    if let Some(name) = &pending.rename {
        body.insert("name", name.as_str());
    }
    crate::outfits::send(http.patch(format!("{}/item/{}", cap.trim_end_matches('/'), pending.item.id)), &body).await?;
    confirm(http, fetch, owner, pending).await
}

/// The item read back holds the saved asset.
async fn confirm(http: &reqwest::Client, fetch: &str, owner: Uuid, pending: &Pending) -> Result<InvItem, String> {
    let body = crate::inventory::fetch_items_body(&[pending.item.id], owner);
    let reply = caps::post_llsd(http, fetch, &body)
        .await
        .map_err(|_| failure(&pending.item, Failure::Unconfirmed))?;
    crate::inventory::parse_items_response(&reply)
        .into_iter()
        .find(|item| item.id == pending.item.id && item.owner == owner && item.asset_id == pending.asset && same_kind(item, &pending.item))
        .ok_or_else(|| failure(&pending.item, Failure::Unconfirmed))
}

/// Read-backs of an item saved over the circuit: the simulator applies the
/// packet on its own time, so the first read may still hold the old asset.
const UDP_CONFIRM_TRIES: u32 = 8;
const UDP_CONFIRM_PAUSE: Duration = Duration::from_millis(750);

async fn confirm_udp(http: &reqwest::Client, fetch: &str, owner: Uuid, pending: &Pending) -> Result<InvItem, String> {
    let mut last = Err(failure(&pending.item, Failure::Unconfirmed));
    for _ in 0..UDP_CONFIRM_TRIES {
        tokio::time::sleep(UDP_CONFIRM_PAUSE).await;
        last = confirm(http, fetch, owner, pending).await;
        if last.is_ok() {
            break;
        }
    }
    last
}

/// UpdateInventoryItem for a saved wearable (updateServer without AIS): the
/// item as it is, its new asset named by the upload's transaction, which the
/// simulator turns into the asset id.
fn udp_commit(agent: Uuid, session: Uuid, pending: &Pending) -> UpdateInventoryItem {
    let mut item = pending.item.clone();
    item.asset_id = pending.asset;
    if let Some(name) = &pending.rename {
        item.name.clone_from(name);
    }
    let rights = crate::inventory::upload::Permissions {
        next_owner: item.next_owner_mask,
        group: item.group_mask,
        everyone: item.everyone_mask,
    };
    let mut data = super::asset_imports::permission_update(&item, rights, 0);
    data.transaction_id = pending.transaction;
    let mut message = UpdateInventoryItem::default();
    message.agent_data.agent_id = agent;
    message.agent_data.session_id = session;
    message.agent_data.transaction_id = pending.transaction;
    message.inventory_data.push(data);
    message
}

impl Session<'_> {
    pub(super) fn save_wearable(&mut self, request: Uuid, item: InvItem, data: Vec<u8>, copy_name: Option<String>, rename: Option<String>) {
        if !eligible(&item, self.agent_id(), copy_name.is_some())
            // Save As copies under its own name; the original keeps its own
            || copy_name.is_some() && rename.is_some()
            || rename.as_deref().is_some_and(|name| !valid_name(name))
            || data.is_empty()
            || data.len() > 64 * 1024
            || self.inventory_uploads.wearable_copies.len() >= 8
            || self.inventory_uploads_busy()
            || copy_name
                .as_ref()
                .is_some_and(|n| n.trim().is_empty() || n.contains(['\n', '\r', '\0']) || n.len() > 255)
        {
            emit(
                self.sh,
                NetEvent::WearableSaved {
                    request,
                    result: Err(failure(&item, Failure::Denied)),
                },
            );
            return;
        }
        let pending = Pending {
            request,
            asset: item.asset_id,
            item,
            copy_name,
            rename,
            transaction: Uuid::nil(),
            started: Instant::now(),
        };
        // A non-modifiable wearable can be copied, but its contents stay original.
        if pending.item.owner_mask & 0x4000 == 0 {
            self.wearable_asset_ready(pending, Uuid::nil(), Uuid::nil());
        } else {
            self.upload_wearable_save(pending, data);
        }
    }

    pub(super) fn wearable_asset_ready(&mut self, mut pending: Pending, transaction: Uuid, asset: Uuid) {
        if !transaction.is_nil() {
            pending.transaction = transaction;
            pending.asset = asset;
        }
        if let Some(name) = &pending.copy_name {
            let callback = self.inventory_callback(false);
            let message = inventory_copies::message(
                self.agent_id(),
                self.session_id(),
                callback,
                &CopyItem {
                    item: pending.item.id,
                    owner: pending.item.owner,
                    parent: pending.item.parent,
                    name: name.clone(),
                },
            );
            pending.started = Instant::now();
            self.inventory_uploads.wearable_copies.insert(callback, pending);
            self.send_main(&message, true);
        } else {
            self.commit_wearable(pending);
        }
    }

    pub(super) fn accept_wearable_copy(&mut self, callback: u32, item: &InvItem) -> bool {
        let Some(mut pending) = self.inventory_uploads.wearable_copies.remove(&callback) else {
            return false;
        };
        if item.id.is_nil()
            || item.id == pending.item.id
            || item.owner != self.agent_id()
            || !same_kind(item, &pending.item)
            || item.asset_id != pending.item.asset_id
            || item.parent != pending.item.parent
        {
            emit(
                self.sh,
                NetEvent::WearableSaved {
                    request: pending.request,
                    result: Err(failure(&pending.item, Failure::Unconfirmed)),
                },
            );
        } else if pending.transaction.is_nil() {
            emit(
                self.sh,
                NetEvent::WearableSaved {
                    request: pending.request,
                    result: Ok(item.clone()),
                },
            );
        } else {
            pending.item = item.clone();
            self.commit_wearable(pending);
        }
        true
    }

    fn commit_wearable(&mut self, pending: Pending) {
        if self.main_cap("InventoryAPIv3").is_none()
            && let Some(fetch) = self.main_cap("FetchInventory2")
        {
            let message = udp_commit(self.agent_id(), self.session_id(), &pending);
            self.send_main(&message, true);
            let http = self.sh.caps_http.clone();
            let events = self.sh.events.clone();
            let owner = self.agent_id();
            tokio::spawn(async move {
                let result = tokio::time::timeout(Duration::from_secs(30), confirm_udp(&http, &fetch, owner, &pending))
                    .await
                    .unwrap_or_else(|_| Err(failure(&pending.item, Failure::Interrupted)));
                let _ = events.send(NetEvent::WearableSaved {
                    request: pending.request,
                    result,
                });
            });
            return;
        }
        let Some((cap, fetch)) = self.main_cap("InventoryAPIv3").zip(self.main_cap("FetchInventory2")) else {
            emit(
                self.sh,
                NetEvent::WearableSaved {
                    request: pending.request,
                    result: Err(failure(&pending.item, Failure::Unavailable)),
                },
            );
            return;
        };
        let http = self.sh.caps_http.clone();
        let events = self.sh.events.clone();
        let owner = self.agent_id();
        tokio::spawn(async move {
            let result = tokio::time::timeout(Duration::from_secs(30), commit_asset(&http, &cap, &fetch, owner, &pending))
                .await
                .unwrap_or_else(|_| Err(failure(&pending.item, Failure::Interrupted)));
            let _ = events.send(NetEvent::WearableSaved {
                request: pending.request,
                result,
            });
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    async fn server(replies: Vec<(u16, Llsd)>) -> (String, tokio::task::JoinHandle<Vec<(String, Llsd)>>) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("local server");
        let base = format!("http://{}", listener.local_addr().expect("address"));
        let handle = tokio::spawn(async move {
            let mut requests = Vec::new();
            for (status, value) in replies {
                let (mut socket, _) = tokio::time::timeout(Duration::from_secs(5), listener.accept())
                    .await
                    .expect("request deadline")
                    .expect("request");
                let mut bytes = Vec::new();
                let (start, length) = loop {
                    let mut chunk = [0u8; 4096];
                    let n = socket.read(&mut chunk).await.expect("read");
                    assert!(n > 0);
                    bytes.extend_from_slice(&chunk[..n]);
                    if let Some(end) = bytes.windows(4).position(|w| w == b"\r\n\r\n") {
                        let header = String::from_utf8_lossy(&bytes[..end]);
                        let length = header
                            .lines()
                            .filter_map(|l| l.split_once(':'))
                            .find(|(k, _)| k.eq_ignore_ascii_case("content-length"))
                            .and_then(|(_, v)| v.trim().parse::<usize>().ok())
                            .unwrap_or(0);
                        if bytes.len() >= end + 4 + length {
                            break (end + 4, length);
                        }
                    }
                    assert!(bytes.len() < 1024 * 1024);
                };
                requests.push((
                    String::from_utf8_lossy(&bytes[..start]).into_owned(),
                    aurora_llsd::from_xml(&bytes[start..start + length]).expect("LLSD"),
                ));
                let body = aurora_llsd::to_xml(&value);
                socket
                    .write_all(
                        format!(
                            "HTTP/1.1 {status} Test\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            body.len()
                        )
                        .as_bytes(),
                    )
                    .await
                    .expect("header");
                socket.write_all(&body).await.expect("body");
                crate::test_http::finish(socket);
            }
            requests
        });
        (base, handle)
    }

    fn pending() -> Pending {
        Pending {
            request: Uuid::from_u128(9),
            transaction: Uuid::from_u128(8),
            asset: Uuid::from_u128(7),
            item: InvItem {
                id: Uuid::from_u128(1),
                owner: Uuid::from_u128(2),
                owner_mask: 0x4000,
                asset_type: 13,
                ..Default::default()
            },
            copy_name: None,
            rename: None,
            started: Instant::now(),
        }
    }
    fn saved(asset: Uuid) -> Llsd {
        llsd_map! {"items"=>Llsd::Array(vec![llsd_map! {
            "item_id"=>Uuid::from_u128(1),"asset_id"=>asset,"type"=>"bodypart","inv_type"=>"wearable",
            "permissions"=>llsd_map! {"owner_id"=>Uuid::from_u128(2),"owner_mask"=>0x4000u32,"next_owner_mask"=>0x8000u32},
        }])}
    }

    #[tokio::test]
    async fn save_patches_only_the_transaction_and_requires_the_confirmed_new_asset() {
        let pending = pending();
        let (base, task) = server(vec![(200, Llsd::default()), (200, saved(pending.asset))]).await;
        let item = commit_asset(
            &crate::test_http_client(),
            &format!("{base}/ais"),
            &format!("{base}/fetch"),
            pending.item.owner,
            &pending,
        )
        .await
        .expect("confirmed save");
        assert_eq!(item.owner_mask, 0x4000);
        assert_eq!(item.next_owner_mask, 0x8000);
        let requests = task.await.expect("requests");
        assert!(requests[0].0.starts_with(&format!("PATCH /ais/item/{} ", pending.item.id)));
        assert_eq!(requests[0].1.as_map().expect("body").len(), 1);
        assert_eq!(requests[0].1["hash_id"].as_uuid(), pending.transaction);
        assert_eq!(requests[1].1["items"].at(0)["item_id"].as_uuid(), pending.item.id);
    }
    /// saveWearable with `new_name`: one update_inventory_item, the template
    /// item carrying the new name with the transaction (AISAPI::UpdateItem).
    #[tokio::test]
    async fn a_renaming_save_sends_the_name_in_the_patch_that_names_the_asset() {
        let mut pending = pending();
        pending.rename = Some("Renamed skin".into());
        let (base, task) = server(vec![(200, Llsd::default()), (200, saved(pending.asset))]).await;
        commit_asset(
            &crate::test_http_client(),
            &format!("{base}/ais"),
            &format!("{base}/fetch"),
            pending.item.owner,
            &pending,
        )
        .await
        .expect("confirmed save");
        let requests = task.await.expect("requests");
        assert_eq!(requests.len(), 2, "one patch, one read-back: no separate rename");
        assert!(requests[0].0.starts_with(&format!("PATCH /ais/item/{} ", pending.item.id)));
        let body = requests[0].1.as_map().expect("body");
        assert_eq!(body.len(), 2, "the transaction and the name, nothing else");
        assert_eq!(requests[0].1["hash_id"].as_uuid(), pending.transaction);
        assert_eq!(requests[0].1["name"].to_string_value(), "Renamed skin");
    }
    #[test]
    fn without_ais_a_renaming_save_sends_the_name_with_the_transaction() {
        let mut pending = pending();
        pending.item.name = "Old name".into();
        let message = udp_commit(Uuid::from_u128(2), Uuid::from_u128(3), &pending);
        assert_eq!(
            message.inventory_data[0].name,
            str_field("Old name"),
            "no rename, the name as it is"
        );
        pending.rename = Some("New name".into());
        let message = udp_commit(Uuid::from_u128(2), Uuid::from_u128(3), &pending);
        let [data] = &message.inventory_data[..] else {
            panic!("one item");
        };
        assert_eq!(data.name, str_field("New name"));
        assert_eq!(data.transaction_id, pending.transaction);
        assert_eq!(data.item_id, pending.item.id);
    }
    #[test]
    fn only_a_corrected_inventory_name_is_sent() {
        for name in ["Skin", "A", &"x".repeat(63), "Name (with) [brackets] & 123"] {
            assert!(valid_name(name), "{name:?}");
        }
        for name in [
            "",
            " ",
            " Skin",
            "Skin ",
            "A|B",
            "Tab\there",
            "Line\nbreak",
            &"x".repeat(64),
            &"é".repeat(32),
        ] {
            assert!(!valid_name(name), "{name:?}");
        }
    }
    #[test]
    fn without_ais_the_transaction_names_the_new_asset_over_the_circuit() {
        let mut pending = pending();
        pending.item.next_owner_mask = 0x8000;
        pending.item.everyone_mask = 0;
        let message = udp_commit(Uuid::from_u128(2), Uuid::from_u128(3), &pending);
        assert_eq!(message.agent_data.transaction_id, pending.transaction);
        let [data] = &message.inventory_data[..] else {
            panic!("one item");
        };
        assert_eq!(data.item_id, pending.item.id);
        assert_eq!(data.transaction_id, pending.transaction, "updateServer's TransactionID");
        assert_eq!(
            (data.owner_mask, data.next_owner_mask, data.everyone_mask),
            (0x4000, 0, 0),
            "masks as they are"
        );
        assert_eq!(data.type_, 13);
    }

    #[tokio::test]
    async fn without_ais_the_save_waits_for_the_simulator_to_apply_it() {
        let pending = pending();
        // the first read still has the old asset
        let (base, task) = server(vec![(200, saved(Uuid::from_u128(6))), (200, saved(pending.asset))]).await;
        let item = confirm_udp(&crate::test_http_client(), &format!("{base}/fetch"), pending.item.owner, &pending)
            .await
            .expect("confirmed on the second read");
        assert_eq!(item.asset_id, pending.asset);
        assert_eq!(task.await.expect("reads").len(), 2);
    }

    #[tokio::test]
    async fn mismatched_readback_and_http_denial_never_report_a_save() {
        let pending = pending();
        let (base, task) = server(vec![(200, Llsd::default()), (200, saved(Uuid::from_u128(6)))]).await;
        assert!(
            commit_asset(
                &crate::test_http_client(),
                &base,
                &format!("{base}/fetch"),
                pending.item.owner,
                &pending
            )
            .await
            .is_err()
        );
        task.await.expect("readback");
        let (base, task) = server(vec![(403, Llsd::default())]).await;
        assert!(
            commit_asset(
                &crate::test_http_client(),
                &base,
                &format!("{base}/fetch"),
                pending.item.owner,
                &pending
            )
            .await
            .is_err()
        );
        assert_eq!(task.await.expect("denial").len(), 1);
    }
    #[test]
    fn shape_save_requires_modify_and_copy_requires_copy_without_rewriting_permissions() {
        let mut item = InvItem {
            id: Uuid::from_u128(1),
            owner: Uuid::from_u128(2),
            asset_type: 13,
            owner_mask: 0x4000,
            ..Default::default()
        };
        assert!(eligible(&item, item.owner, false));
        assert!(!eligible(&item, item.owner, true));
        item.owner_mask = 0x8000;
        assert!(!eligible(&item, item.owner, false));
        assert!(eligible(&item, item.owner, true));
        assert!(!eligible(&item, Uuid::nil(), true));
        item.flags = 17;
        assert!(!eligible(&item, item.owner, true));
    }
    #[test]
    fn a_physics_layer_and_system_clothing_save_with_their_original_kind() {
        let mut item = InvItem {
            id: Uuid::from_u128(1),
            owner: Uuid::from_u128(2),
            asset_type: 5,
            flags: 15,
            owner_mask: 0xC000,
            ..Default::default()
        };
        assert!(eligible(&item, item.owner, false) && eligible(&item, item.owner, true));
        assert_eq!(failure(&item, Failure::Denied), aurora_i18n::tr!("physics-save-denied"));
        let mut read_back = item.clone();
        assert!(same_kind(&read_back, &item));
        read_back.flags = 4;
        assert!(!same_kind(&read_back, &item), "a shirt is not the saved physics");
        item.flags = 4;
        assert!(eligible(&item, item.owner, false), "system clothing is editable");
        item.flags = 0x0100_000F;
        assert!(eligible(&item, item.owner, false), "only the low byte is the wearable type");
    }
}

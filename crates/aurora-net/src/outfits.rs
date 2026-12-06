// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/llaisapi.cpp, newview/llappearancemgr.cpp,
//   newview/llappearancemgr.h, llcommon/llassettype.cpp,
//   llcommon/llassettype.h, llcorehttp/_httppolicy.cpp,
//   llcorehttp/httpcommon.cpp, llmessage/lldbstrings.h,
//   llinventory/llfoldertype.cpp, llinventory/llfoldertype.h,
//   llinventory/llinventory.cpp, newview/llinventoryfunctions.cpp,
//   newview/llinventorymodel.cpp, newview/llinventorymodel.h,
//   newview/llviewerinventory.cpp
//     Copyright (C) 2010-2026, Linden Research, Inc.
//     originally LGPL 2.1 only
//   newview/rlvcommon.cpp
//     Copyright (c) 2009-2020, Kitty Barnett
//     originally LGPL 2.1
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Port of AISAPI::CreateInventory / SlamFolder (indra/newview/llaisapi.cpp,
//! originally LGPL 2.1). Outfits contain links, never copies of their assets.

use crate::inventory::operations::UdpEdit;
use crate::inventory::{FolderContents, InvFolder};
use aurora_llsd::{Llsd, llsd_map};
use uuid::Uuid;
pub mod categories;

/// LLFolderType::FT_OUTFIT.
const OUTFIT_FOLDER: i8 = 47;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutfitLink {
    pub target: Uuid,
    pub name: String,
    pub desc: String,
    pub folder: bool,
    pub inv_type: i32,
}

#[derive(Debug, Clone)]
pub struct OutfitMutation {
    pub folder: Uuid,
    /// A new FT_OUTFIT category, created under My Outfits.
    pub create: Option<InvFolder>,
    pub links: Vec<OutfitLink>,
    /// Save As also changes the base-outfit link in the COF.
    pub cof: Option<(Uuid, Vec<OutfitLink>)>,
}

/// The links of AISAPI::CreateInventory, as link_inventory_array builds them
/// (indra/newview/llviewerinventory.cpp): with the original's inventory type.
pub fn links_body(links: &[OutfitLink]) -> Llsd {
    Llsd::Array(
        links
            .iter()
            .map(|l| {
                let mut link = slam_link(l);
                if let Llsd::Map(fields) = &mut link {
                    fields.insert("inv_type".into(), Llsd::from(l.inv_type));
                }
                link
            })
            .collect(),
    )
}

/// The contents of AISAPI::SlamFolder, as LLAppearanceMgr::updateCOF and
/// linkAll build them (indra/newview/llappearancemgr.cpp): name, desc,
/// linked_id and type, no inventory type.
pub fn slam_body(links: &[OutfitLink]) -> Llsd {
    Llsd::Array(links.iter().map(slam_link).collect())
}

fn slam_link(l: &OutfitLink) -> Llsd {
    llsd_map! {
        "linked_id" => l.target,
        "name" => link_name(&l.name),
        "desc" => link_desc(&l.desc),
        "type" => if l.folder { 25 } else { 24 },
    }
}

/// A link's name as the Legacy Viewer holds it: LLInventoryItem::fromLLSD
/// (indra/llinventory/llinventory.cpp) turns every byte outside printable
/// ASCII (replaceNonstandardASCII, which reads the bytes as signed) and every
/// `|` into a space, so the names it sends back in links are plain ASCII.
/// Kept within DB_INV_ITEM_NAME_STR_LEN (lldbstrings.h), as
/// correctInventoryName does.
pub fn link_name(name: &str) -> String {
    ascii_field(name, true, 63)
}

/// A link's description, the same way (fromLLSD keeps a `|` in a
/// description), within DB_INV_ITEM_DESC_STR_LEN.
pub fn link_desc(desc: &str) -> String {
    ascii_field(desc, false, 127)
}

fn ascii_field(text: &str, no_pipe: bool, max: usize) -> String {
    text.bytes()
        .map(|b| {
            if ((b as i8) < 32 && b != b'\n') || (no_pipe && b == b'|') {
                ' '
            } else {
                char::from(b)
            }
        })
        .take(max)
        .collect()
}

/// Errors expose only operation/status, never a capability URL or response body.
pub async fn mutate(
    http: &reqwest::Client,
    cap: &str,
    fetch_cap: &str,
    owner: Uuid,
    mut change: OutfitMutation,
) -> Result<Vec<FolderContents>, String> {
    let cap = cap.trim_end_matches('/');
    let mut refresh = vec![change.folder];
    if let Some(cat) = &mut change.create {
        let body = llsd_map! { "categories" => Llsd::Array(vec![llsd_map! {
            "name" => cat.name.clone(), "type_default" => 47, "parent_id" => cat.parent, "category_id" => Uuid::nil(),
        }]) };
        let url = format!("{cap}/category/{}?tid={}", cat.parent, Uuid::new_v4());
        let response = request(http, &url, &body, false).await?;
        let created = response["_created_categories"].at(0).as_uuid();
        if created.is_nil() {
            return Err(aurora_i18n::tr!("outfits-the-server-did-not-confirm-outfit-creation-refresh-inventory").into());
        }
        // The server assigns the category UUID (asAISCreateCatLLSD).
        let provisional = change.folder;
        change.folder = created;
        refresh = vec![cat.parent, created];
        if let Some((_, links)) = &mut change.cof {
            for l in links.iter_mut().filter(|l| l.folder && l.target == provisional) {
                l.target = created;
            }
        }
    }
    let url = format!("{cap}/category/{}/links?tid={}", change.folder, Uuid::new_v4());
    request(http, &url, &slam_body(&change.links), true).await?;
    let mut slams = vec![(change.folder, std::mem::take(&mut change.links))];
    if let Some((cof, links)) = change.cof {
        let url = format!("{cap}/category/{cof}/links?tid={}", Uuid::new_v4());
        request(http, &url, &slam_body(&links), true).await?;
        refresh.push(cof);
        slams.push((cof, links));
    }
    // The read-back can be older than the slam: a link just written is not
    // listed yet. Applied as it is, the outfit would lose that link here,
    // and the next change, which slams the whole COF from what we hold,
    // would take it off on the server too: a second "Add" of a tattoo
    // took off the first one (#5815). The read is asked again until every
    // written link shows, as `mutate_udp` does.
    let mut unlinked = Vec::new();
    let mut unread = Vec::new();
    for attempt in 0..=READ_RETRIES {
        let body = crate::inventory::fetch_request_body(&refresh, owner);
        let response = crate::caps::post_llsd(http, fetch_cap, &body)
            .await
            .map_err(|_| aurora_i18n::tr!("outfits-the-outfit-was-sent-but-could-not-be-read").to_owned())?;
        let mut contents = crate::inventory::parse_fetch_response(&response);
        unread = refresh
            .iter()
            .filter(|id| !contents.iter().any(|c| c.folder_id == **id && c.version >= 0))
            .copied()
            .collect();
        unlinked = missing_links(&contents, &slams);
        if unread.is_empty() && unlinked.is_empty() {
            contents.sort_by_key(|c| refresh.iter().position(|id| *id == c.folder_id).unwrap_or(usize::MAX));
            return Ok(contents);
        }
        if attempt < READ_RETRIES {
            tokio::time::sleep(std::time::Duration::from_millis(200 << attempt.min(3))).await;
        }
    }
    log::warn!(
        "outfit change: the read-back after the slam is not confirmed after {READ_RETRIES} retries: {} link(s) never read back {unlinked:?}, folder(s) missing from the read {unread:?}",
        unlinked.len()
    );
    Err(aurora_i18n::tr!("outfits-the-outfit-is-incomplete-refresh-before-trying-again").into())
}

/// Reads asked again after an outfit change until it shows (5, from 200 ms
/// doubling up to 1.6 s: about 5 s in all).
const READ_RETRIES: u32 = 5;

/// (folder, target) of each written link a read does not list yet.
fn missing_links<L: AsRef<[OutfitLink]>>(contents: &[FolderContents], slams: &[(Uuid, L)]) -> Vec<(Uuid, Uuid)> {
    slams
        .iter()
        .flat_map(|(folder, links)| {
            links
                .as_ref()
                .iter()
                .filter(move |link| {
                    !contents
                        .iter()
                        .filter(|c| c.folder_id == *folder)
                        .flat_map(|c| &c.items)
                        .any(|item| item.asset_id == link.target && is_link(item.asset_type))
                })
                .map(move |link| (*folder, link.target))
        })
        .collect()
}

/// `mutate` on a grid without AIS. `slam_inventory_folder`
/// (llviewerinventory.cpp) diffs the folder: `sync_inventory_folder` removes a
/// link that is not in the new set, including a second link to one item, and
/// `link_inventory_items` adds only what is missing. RemoveInventoryItem has
/// no reply, so nothing is changed locally here: the folder that is returned
/// is a read-back that no longer lists the removed links, or, when the server
/// keeps listing them (two reads in a row agree, or the last attempt), a read
/// with them left out. Anything in the folder that is not a link stays.
pub(crate) async fn mutate_udp<E, EFut>(
    http: &reqwest::Client,
    create_cap: Option<&str>,
    fetch_cap: &str,
    owner: Uuid,
    change: OutfitMutation,
    mut send_edit: E,
    announce: &(dyn Fn(InvFolder) + Sync),
) -> Result<Vec<FolderContents>, String>
where
    E: FnMut(UdpEdit) -> EFut,
    EFut: std::future::Future<Output = Result<(), String>>,
{
    let fetch = |folders: Vec<Uuid>| async move {
        let body = crate::inventory::fetch_request_body(&folders, owner);
        crate::caps::post_llsd(http, fetch_cap, &body)
            .await
            .map(|doc| crate::inventory::parse_fetch_response(&doc))
            .map_err(|_| aurora_i18n::tr!("outfits-the-outfit-was-sent-but-could-not-be-read").to_owned())
    };
    let mut change = change;
    let mut refresh = vec![change.folder];
    if let Some(cat) = &change.create {
        let made = crate::inventory::operations::create_folder_without_ais(
            http,
            create_cap,
            fetch_cap,
            owner,
            change.folder,
            cat.parent,
            &cat.name,
            OUTFIT_FOLDER,
            &mut send_edit,
            announce,
        )
        .await?;
        let Some(folder) = made else {
            return Err(aurora_i18n::tr!("outfits-the-server-did-not-confirm-outfit-creation-refresh-inventory").into());
        };
        // the links go in the folder as the server named it, and so does
        // the Current Outfit's link to it, as `mutate` rewrites it for AIS
        refresh = vec![cat.parent, folder];
        let provisional = change.folder;
        change.folder = folder;
        if let Some((_, links)) = &mut change.cof {
            for l in links.iter_mut().filter(|l| l.folder && l.target == provisional) {
                l.target = folder;
            }
        }
    }
    let mut slams = vec![(change.folder, &change.links)];
    if let Some((cof, links)) = &change.cof {
        slams.push((*cof, links));
        refresh.push(*cof);
    }
    let mut removed = Vec::new();
    let mut described: std::collections::HashMap<Uuid, String> = std::collections::HashMap::new();
    for (folder, links) in &slams {
        let (drop, add, redescribe) = if change.create.is_some() && *folder == change.folder {
            // The folder was just created, so it has nothing to diff.
            (Vec::new(), links.iter().collect(), Vec::new())
        } else {
            let current = fetch(vec![*folder]).await?;
            // A folder the read leaves out is not an empty one: diffed as
            // empty, every wanted link would be added a second time.
            let Some(content) = current.iter().find(|content| content.folder_id == *folder && content.version >= 0) else {
                log::warn!("outfit change: folder {folder} is missing from the read before the diff (or has no version): nothing sent");
                return Err(aurora_i18n::tr!("outfits-the-outfit-is-incomplete-refresh-before-trying-again").into());
            };
            link_diff(*folder, &content.items, links)
        };
        for link in add {
            send_edit(UdpEdit::Link {
                parent: *folder,
                target: link.target,
                name: link.name.clone(),
                desc: link.desc.clone(),
                folder: link.folder,
                inv_type: link.inv_type as i8,
            })
            .await?;
        }
        for id in drop {
            send_edit(UdpEdit::RemoveItem(id)).await?;
            removed.push(id);
        }
        // A kept link whose layer order changed: updateClothingOrderingInfo
        // (llappearancemgr.cpp) rewrites its description with
        // update_inventory_item, UpdateInventoryItem without AIS.
        for item in redescribe {
            described.insert(item.id, item.desc.clone());
            send_edit(UdpEdit::UpdateItem(Box::new(item))).await?;
        }
    }
    // no answer comes on the circuit: a read shows when the links landed.
    // A read that still lists a link we removed can be the folder from
    // before the simulator handled it, so it is not the result at once. Two
    // reads in a row that agree, or the last one, are trusted with those
    // links left out: a suitcase can refuse the delete, and waiting for the
    // whole backoff then would hold every outfit change.
    let removed: std::collections::HashSet<Uuid> = removed.into_iter().collect();
    let mut previous = None;
    let mut unlinked = Vec::new();
    let mut unread = Vec::new();
    for attempt in 0..=READ_RETRIES {
        let mut contents = fetch(refresh.clone()).await?;
        unlinked = missing_links(&contents, &slams);
        let linked = unlinked.is_empty();
        let gone = removed
            .iter()
            .all(|id| !contents.iter().flat_map(|c| &c.items).any(|item| item.id == *id));
        unread = refresh
            .iter()
            .filter(|id| !contents.iter().any(|c| c.folder_id == **id && c.version >= 0))
            .copied()
            .collect();
        let complete = unread.is_empty();
        let read = read_signature(&contents);
        let settled = previous.as_ref() == Some(&read);
        previous = Some(read);
        if linked && complete && (gone || settled || attempt == READ_RETRIES) {
            if !gone {
                for folder in &mut contents {
                    folder.items.retain(|item| !removed.contains(&item.id));
                }
            }
            // the layer order written, even if this read is older than it
            for item in contents.iter_mut().flat_map(|c| c.items.iter_mut()) {
                if let Some(desc) = described.get(&item.id) {
                    item.desc.clone_from(desc);
                }
            }
            contents.sort_by_key(|c| refresh.iter().position(|id| *id == c.folder_id).unwrap_or(usize::MAX));
            return Ok(contents);
        }
        if attempt < READ_RETRIES {
            tokio::time::sleep(std::time::Duration::from_millis(200 << attempt.min(3))).await;
        }
    }
    // (folder, target) of every link still missing, and the folders the
    // last read left out: a report is then readable from the log alone
    log::warn!(
        "outfit change: not confirmed after {READ_RETRIES} retries: {} link(s) never read back {unlinked:?}, folder(s) missing from the read {unread:?}",
        unlinked.len()
    );
    Err(aurora_i18n::tr!("outfits-the-outfit-is-incomplete-refresh-before-trying-again").into())
}

/// A read's folders, versions and item ids: two reads in a row with the same
/// one show a folder the simulator is done with.
fn read_signature(contents: &[FolderContents]) -> Vec<(Uuid, i32, Vec<Uuid>)> {
    let mut read: Vec<_> = contents
        .iter()
        .map(|c| {
            let mut items: Vec<Uuid> = c.items.iter().map(|item| item.id).collect();
            items.sort_unstable();
            (c.folder_id, c.version, items)
        })
        .collect();
    read.sort_unstable();
    read
}

/// Port of RLVa's `sync_inventory_folder` (indra/newview/llviewerinventory.cpp)
/// and `RlvPredIsEqualOrLinkedItem` (rlvcommon.cpp), Copyright © 2009-2020
/// Kitty Barnett, originally LGPL 2.1. It works on the item's linked id (a
/// link's target, an item's own id). A current item that is wanted takes
/// every wanted entry for its target, so a second current link to it is
/// removed and a duplicate wanted entry adds nothing; a real item consumes its
/// entries too, but only links are ever removed. What is left of the wanted
/// links is added.
///
/// Only what the folder holds counts: the items whose parent is `folder`, as
/// collectDescendents reads them from the inventory model. OpenSim's
/// FetchInventoryDescendents2 (FetchInvDescHandler::ProcessLinks) lists the
/// original of every link before the links, with its own parent: taken for
/// an item of the folder, it consumed the wanted entry of its own link, and
/// that link was then removed. Every kept link of an outfit change went, the
/// read-back waited for links that would never come back, and the Current
/// Outfit ended up without its objects and body parts.
///
/// A kept link whose wanted description is a clothing layer order
/// (`@<type * 100 + index>`, build_order_string) that it does not hold yet
/// comes back with it, for an update: updateClothingOrderingInfo
/// (llappearancemgr.cpp) rewrites only those. Descriptions are compared as the
/// link holds them (`link_desc`).
fn link_diff<'a>(
    folder: Uuid,
    current: &[crate::inventory::InvItem],
    wanted: &'a [OutfitLink],
) -> (Vec<Uuid>, Vec<&'a OutfitLink>, Vec<crate::inventory::InvItem>) {
    let mut pending: Vec<&OutfitLink> = wanted.iter().collect();
    let mut remove = Vec::new();
    let mut redescribe = Vec::new();
    // a listing without parent_id files the item in the folder it lists
    for item in current.iter().filter(|item| item.parent == folder || item.parent.is_nil()) {
        let link = is_link(item.asset_type);
        let linked = if link { item.asset_id } else { item.id };
        let Some(first) = pending.iter().find(|wanted| wanted.target == linked) else {
            if link && !remove.contains(&item.id) {
                remove.push(item.id);
            }
            continue;
        };
        let desc = link_desc(&first.desc);
        pending.retain(|wanted| wanted.target != linked);
        if link && is_layer_order(&desc) && desc != item.desc {
            let mut item = item.clone();
            item.desc = desc;
            // the update names the folder: a nil parent would send a nil folder_id
            item.parent = folder;
            redescribe.push(item);
        }
    }
    (remove, pending, redescribe)
}

/// build_order_string's `@` and number (llappearancemgr.cpp).
fn is_layer_order(desc: &str) -> bool {
    desc.strip_prefix('@')
        .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}

/// LLAssetType::AT_LINK and AT_LINK_FOLDER.
fn is_link(asset_type: i32) -> bool {
    matches!(asset_type, 24 | 25)
}

/// A refusal goes to the log with the reply's error fields, as the inventory
/// operations do (`operations::ais`): the user sees only the status, and a
/// refused outfit change was otherwise not in the log at all.
async fn request(http: &reqwest::Client, url: &str, body: &Llsd, put: bool) -> Result<Llsd, String> {
    let req = if put { http.put(url) } else { http.post(url) };
    send_detailed(req, body).await.map_err(|refusal| {
        log::warn!(
            "outfit {} ({} entries) failed: HTTP {}, error_code={:?}, error_description={:?}",
            if put { "folder slam" } else { "folder creation" },
            body.as_array().len(),
            refusal.status.map_or_else(|| "no reply".into(), |s| s.to_string()),
            refusal.code,
            refusal.description,
        );
        refusal.message
    })
}

/// AISAPI::UpdateItem and favorite_send (llinventoryfunctions.cpp).
/// The favorite belongs to the original item, and is stored by the server.
pub async fn set_favorite(
    http: &reqwest::Client,
    cap: &str,
    _fetch_cap: &str,
    owner: Uuid,
    item: Uuid,
    favorite: bool,
) -> Result<crate::inventory::InvItem, String> {
    let value = if favorite {
        llsd_map! { "toggled" => true }
    } else {
        Llsd::default()
    };
    let body = llsd_map! { "favorite" => value };
    let url = format!("{}/item/{item}", cap.trim_end_matches('/'));
    send(http.patch(url), &body).await?;
    crate::inventory::ais::fetch_items(http, cap, owner, &[item])
        .await
        .map_err(|_| aurora_i18n::tr!("outfits-could-not-read-the-pick-back-refresh-before-trying").to_owned())?
        .into_iter()
        .find(|it| it.id == item && it.favorite == favorite)
        .ok_or_else(|| aurora_i18n::tr!("outfits-the-server-did-not-confirm-the-pick-change").into())
}

pub(crate) async fn send(req: reqwest::RequestBuilder, body: &Llsd) -> Result<Llsd, String> {
    send_detailed(req, body).await.map_err(|refusal| refusal.message)
}

/// A failed AIS request. AISAPI::InvokeAISCommandCoro logs the refused
/// reply; here only its `error_code` / `error_description` are kept, for the
/// log alone: the message shown to the user never carries the server's text.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct Refusal {
    pub message: String,
    pub status: Option<u16>,
    pub code: String,
    pub description: String,
}

impl Refusal {
    fn new(message: String) -> Self {
        Self {
            message,
            ..Default::default()
        }
    }
}

/// A reply field fit for the log: no URL path or query (a capability), no
/// control character, bounded.
fn logged(value: &Llsd) -> String {
    let text = crate::fetch::redact_urls(&value.to_string_value());
    let mut safe = String::with_capacity(text.len());
    let mut rest = text.as_str();
    while !rest.is_empty() {
        if let Some(after) = rest.strip_prefix("://") {
            // Absolute URLs already have their paths removed above.
            safe.push_str("://");
            rest = after;
        } else if rest.starts_with('/') {
            // A server can echo a capability as a path or a scheme-relative
            // URL. Hide any such path, not just those under /CAPS/.
            let end = rest
                .find(|c: char| c.is_whitespace() || matches!(c, ')' | '"' | '\'' | '>'))
                .unwrap_or(rest.len());
            safe.push('…');
            rest = &rest[end..];
        } else {
            let c = rest.chars().next().expect("nonempty remainder");
            safe.push(c);
            rest = &rest[c.len_utf8()..];
        }
    }
    safe.chars().map(|c| if c.is_control() { ' ' } else { c }).take(256).collect()
}

/// Error text is optional. Cap the decoded body before buffering or XML
/// parsing, including replies whose size is unknown (chunked or compressed).
async fn refusal_reply(mut response: reqwest::Response) -> Option<Llsd> {
    const LIMIT: usize = 64 * 1024;
    if response.content_length().is_some_and(|len| len > LIMIT as u64) {
        return None;
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.ok()? {
        if chunk.len() > LIMIT - bytes.len() {
            return None;
        }
        bytes.extend_from_slice(&chunk);
    }
    aurora_llsd::from_xml(&bytes).ok()
}

/// AISAPI::HTTP_TIMEOUT (indra/newview/llaisapi.cpp): every AIS command
/// waits up to three minutes for its reply. A write the server is still
/// carrying out when the viewer gives up is done anyway, and the viewer then
/// reads a folder the server is busy with.
const AIS_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(180);

pub(crate) async fn send_detailed(req: reqwest::RequestBuilder, body: &Llsd) -> Result<Llsd, Refusal> {
    send_retried(req, body, crate::fetch::RetryPolicy::FIRESTORM).await
}

/// One AIS command, retried as llcorehttp retries it under
/// AISAPI::InvokeAISCommandCoro (HttpPolicy::stageAfterCompletion,
/// HttpStatus::isRetryable): a transport failure (a dropped or reset
/// connection, a timeout) or a 499 to 599 status, up to 5 times with a
/// doubling backoff or the server's `Retry-After`. The same request goes
/// again, its `tid` included. Tried once, a batch of commands (Replace
/// Links: a link created and one deleted per outfit) stopped half done at
/// the first connection the server dropped.
///
/// Two deliberate differences. A 2xx reply whose body breaks is not sent
/// again: the server has already carried the command out, and a second link
/// would be made. A DELETE answered 404 or 410 after a failed attempt
/// counts as done, that attempt having deleted it, where Firestorm reports
/// the 410 and drops the item from the viewer all the same
/// (AISAPI::InvokeAISCommandCoro).
async fn send_retried(req: reqwest::RequestBuilder, body: &Llsd, policy: crate::fetch::RetryPolicy) -> Result<Llsd, Refusal> {
    let req = req
        .header("Content-Type", "application/llsd+xml")
        .header("Accept", "application/llsd+xml")
        .body(aurora_llsd::to_xml(body))
        .timeout(AIS_TIMEOUT);
    let not_responding = || Refusal::new(aurora_i18n::tr!("outfits-the-inventory-server-is-not-responding-refresh-before-trying").into());
    let (http, request) = req.build_split();
    let request = request.map_err(|_| not_responding())?;
    let method = request.method().clone();
    let mut retry = 0;
    let response = loop {
        // (an in-memory body always clones)
        let attempt = request.try_clone().ok_or_else(not_responding)?;
        let (failure, retry_after) = match http.execute(attempt).await {
            Ok(response) if response.status().is_success() => break response,
            Ok(response) if method == reqwest::Method::DELETE && retry > 0 && matches!(response.status().as_u16(), 404 | 410) => {
                log::info!(
                    "AIS {method} answered {} after a failed attempt: already done",
                    response.status().as_u16()
                );
                return Ok(Llsd::new_map());
            }
            Ok(response) if crate::fetch::status_retryable(response.status().as_u16()) && retry < policy.retries => {
                let retry_after = response
                    .headers()
                    .get(reqwest::header::RETRY_AFTER)
                    .and_then(|v| v.to_str().ok())
                    .and_then(|v| v.trim().parse().ok());
                (format!("HTTP {}", response.status().as_u16()), retry_after)
            }
            Ok(response) => break response,
            Err(e) if crate::fetch::transport_retryable(&e) && retry < policy.retries => (crate::fetch::describe_transport_error(&e), None),
            Err(e) => {
                log::warn!("AIS {method} got no reply: {}", crate::fetch::describe_transport_error(&e));
                return Err(not_responding());
            }
        };
        log::info!("AIS {method} failed ({failure}), retry {} of {}", retry + 1, policy.retries);
        tokio::time::sleep(policy.delay(retry, retry_after)).await;
        retry += 1;
    };
    let status = response.status();
    if !status.is_success() {
        let reply = refusal_reply(response).await.unwrap_or_default();
        return Err(Refusal {
            message: aurora_i18n::tr!(
                "outfits-the-server-rejected-the-operation-http",
                value0 = format!("{}", status.as_u16())
            ),
            status: Some(status.as_u16()),
            code: logged(&reply["error_code"]),
            description: logged(&reply["error_description"]),
        });
    }
    let bytes = crate::http_body::read(response, crate::http_body::INVENTORY_REPLY)
        .await
        .map_err(|_| Refusal::new(aurora_i18n::tr!("outfits-interrupted-inventory-response").into()))?;
    aurora_llsd::from_xml(&bytes).map_err(|_| Refusal::new(aurora_i18n::tr!("outfits-unreadable-inventory-response").into()))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    #[test]
    fn refusal_fields_redact_relative_capabilities() {
        for value in [
            "Rejected /CAPS/private-token/item/x?secret=1",
            "Rejected //sim.example/CAPS/private-token/item/x?secret=1",
            "Rejected '/caps/private-token/item/x?secret=1' again",
            "Rejected /inventory/private-token?secret=1",
            "Rejected (/CAPS/private-token/item/x?secret=1)",
        ] {
            let safe = logged(&Llsd::String(value.into()));
            assert!(safe.starts_with("Rejected "), "{safe}");
            assert!(!safe.contains("private-token") && !safe.contains("secret=1"), "{safe}");
        }
        assert_eq!(
            logged(&Llsd::String("Invalid field desc\ntry again".into())),
            "Invalid field desc try again"
        );
        assert_eq!(logged(&Llsd::String("é".repeat(300))).chars().count(), 256);
    }

    // Exercise the real HTTP reader with a length, EOF framing and chunked
    // framing. Oversized replies must discard even valid diagnostic fields.
    async fn refusal_from_body(body: Vec<u8>, framing: &str) -> Refusal {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("local server");
        let address = listener.local_addr().expect("local address");
        let header = match framing {
            "length" => format!("Content-Length: {}\r\n", body.len()),
            "chunked" => "Transfer-Encoding: chunked\r\n".into(),
            _ => String::new(),
        };
        let chunked = framing == "chunked";
        let task = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.expect("request");
            let mut request = Vec::new();
            loop {
                let mut buffer = [0; 4096];
                let read = socket.read(&mut buffer).await.expect("read request");
                assert!(read > 0);
                request.extend_from_slice(&buffer[..read]);
                if request.windows(4).any(|part| part == b"\r\n\r\n") {
                    break;
                }
            }
            socket
                .write_all(format!("HTTP/1.1 400 Bad Request\r\n{header}Connection: close\r\n\r\n").as_bytes())
                .await
                .expect("header");
            for part in body.chunks(4096) {
                if chunked && socket.write_all(format!("{:x}\r\n", part.len()).as_bytes()).await.is_err() {
                    return;
                }
                if socket.write_all(part).await.is_err() {
                    return; // The bounded reader can close before the body ends.
                }
                if chunked && socket.write_all(b"\r\n").await.is_err() {
                    return;
                }
            }
            if chunked {
                let _ = socket.write_all(b"0\r\n\r\n").await;
            }
            crate::test_http::finish(socket);
        });
        let refusal = send_detailed(
            reqwest::Client::builder()
                .no_proxy()
                .build()
                .expect("client")
                .get(format!("http://{address}")),
            &Llsd::new_map(),
        )
        .await
        .expect_err("HTTP 400");
        task.await.expect("server");
        refusal
    }

    const FAST: crate::fetch::RetryPolicy = crate::fetch::RetryPolicy {
        retries: 5,
        backoff_min: std::time::Duration::from_millis(1),
        backoff_max: std::time::Duration::from_millis(5),
    };

    /// Answers each connection with the next reply (`None`: the connection
    /// closes with no answer), and returns the request lines it received.
    async fn ais_server(replies: Vec<Option<(&'static str, &'static str)>>) -> (String, tokio::task::JoinHandle<Vec<String>>) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("local server");
        let url = format!("http://{}/cap", listener.local_addr().expect("address"));
        let task = tokio::spawn(async move {
            let mut requests = Vec::new();
            for reply in replies {
                // (the last replies are never asked for when the client stops)
                let accepted = tokio::time::timeout(std::time::Duration::from_secs(1), listener.accept()).await;
                let Ok(Ok((mut socket, _))) = accepted else {
                    break;
                };
                let mut request = Vec::new();
                while !request.windows(4).any(|w| w == b"\r\n\r\n") {
                    let mut buffer = [0u8; 4096];
                    let n = socket.read(&mut buffer).await.expect("read");
                    assert!(n > 0, "complete request");
                    request.extend_from_slice(&buffer[..n]);
                }
                let text = String::from_utf8_lossy(&request);
                requests.push(text.lines().next().unwrap_or_default().to_string());
                let Some((status, body)) = reply else {
                    drop(socket);
                    continue;
                };
                let head = format!("HTTP/1.1 {status}\r\nConnection: close\r\nContent-Length: {}\r\n\r\n", body.len());
                socket.write_all(head.as_bytes()).await.expect("write");
                socket.write_all(body.as_bytes()).await.expect("write");
                crate::test_http::finish(socket);
            }
            requests
        });
        (url, task)
    }

    const CREATED: &str =
        "<llsd><map><key>_created_items</key><array><uuid>00000000-0000-0000-0000-000000000001</uuid></array></map></llsd>";

    /// A link creation whose connection drops, then that meets a busy
    /// server, still lands, as llcorehttp tries it again: the same request,
    /// its transaction id included.
    #[tokio::test]
    async fn an_ais_command_is_retried_like_the_legacy_viewer() {
        let (url, task) = ais_server(vec![None, Some(("503 Service Unavailable", "")), Some(("200 OK", CREATED))]).await;
        let reply = send_retried(
            crate::test_http_client().post(format!("{url}/category/x?tid=7")),
            &Llsd::new_map(),
            FAST,
        )
        .await
        .expect("created on the third attempt");
        assert_eq!(reply["_created_items"].as_array().len(), 1);
        let requests = task.await.expect("server");
        assert_eq!(requests.len(), 3);
        assert!(
            requests.iter().all(|line| line == "POST /cap/category/x?tid=7 HTTP/1.1"),
            "{requests:?}"
        );
    }

    /// A refusal is not retried, and a server that keeps failing gives up
    /// after the first attempt and 5 retries.
    #[tokio::test]
    async fn only_what_llcorehttp_retries_is_sent_again() {
        let (url, task) = ais_server(vec![Some(("400 Bad Request", "")), Some(("200 OK", CREATED))]).await;
        let refusal = send_retried(crate::test_http_client().post(format!("{url}/category/x")), &Llsd::new_map(), FAST)
            .await
            .expect_err("refused");
        assert_eq!(refusal.status, Some(400));
        assert_eq!(task.await.expect("server").len(), 1, "a refusal is sent once");

        let (url, task) = ais_server(vec![None; 7]).await;
        let refusal = send_retried(crate::test_http_client().post(format!("{url}/category/x")), &Llsd::new_map(), FAST)
            .await
            .expect_err("no reply");
        assert_eq!(refusal.status, None);
        assert_eq!(task.await.expect("server").len(), 6, "the first attempt and 5 retries");
    }

    /// A delete whose first attempt went through without its answer finds
    /// the item gone at the retry: done, not refused. A delete refused at
    /// its first attempt stays refused.
    #[tokio::test]
    async fn a_retried_delete_that_finds_the_item_gone_is_done() {
        let (url, task) = ais_server(vec![None, Some(("410 Gone", ""))]).await;
        send_retried(crate::test_http_client().delete(format!("{url}/item/x")), &Llsd::new_map(), FAST)
            .await
            .expect("deleted by the first attempt");
        assert_eq!(task.await.expect("server").len(), 2);

        let (url, task) = ais_server(vec![Some(("410 Gone", ""))]).await;
        let refusal = send_retried(crate::test_http_client().delete(format!("{url}/item/x")), &Llsd::new_map(), FAST)
            .await
            .expect_err("never there");
        assert_eq!(refusal.status, Some(410));
        assert_eq!(task.await.expect("server").len(), 1);
    }

    #[tokio::test]
    async fn refusal_body_is_bounded_with_and_without_a_content_length() {
        for framing in ["length", "eof", "chunked"] {
            for size in [64 * 1024, 64 * 1024 + 1, 2 * 1024 * 1024] {
                let mut body = aurora_llsd::to_xml(&llsd_map! {
                    "error_code" => 400, "error_description" => "Invalid field desc",
                });
                // Trailing XML whitespace leaves a valid document, including
                // valid fields before the limit: no partial parse is allowed.
                body.resize(size, b' ');
                let refusal = refusal_from_body(body, framing).await;
                assert_eq!(refusal.status, Some(400));
                assert!(refusal.message.contains("400") && !refusal.message.contains("Invalid"));
                if size == 64 * 1024 {
                    assert_eq!(refusal.code, "400", "{framing}");
                    assert_eq!(refusal.description, "Invalid field desc", "{framing}");
                } else {
                    assert!(refusal.code.is_empty() && refusal.description.is_empty(), "{framing}: {refusal:?}");
                }
            }
        }
    }

    fn folder_reply(folder: Uuid, children: &[Uuid], links: &[Uuid]) -> Llsd {
        let categories = children
            .iter()
            .map(|id| llsd_map! { "category_id" => *id, "parent_id" => folder, "name" => "Look", "type_default" => 47, "version" => 1 })
            .collect();
        let items = links
            .iter()
            .map(|target| llsd_map! { "item_id" => Uuid::new_v4(), "parent_id" => folder, "asset_id" => *target, "name" => "Hair", "type" => 24, "inv_type" => 18 })
            .collect();
        llsd_map! { "folders" => Llsd::Array(vec![llsd_map! {
            "folder_id" => folder, "version" => 3, "categories" => Llsd::Array(categories), "items" => Llsd::Array(items),
        }]) }
    }

    fn new_outfit(folder: Uuid, parent: Uuid, target: Uuid) -> OutfitMutation {
        OutfitMutation {
            folder,
            create: Some(InvFolder {
                id: folder,
                parent,
                name: "Look".into(),
                ..Default::default()
            }),
            links: vec![OutfitLink {
                target,
                name: "Hair".into(),
                desc: String::new(),
                folder: false,
                inv_type: 18,
            }],
            cof: None,
        }
    }

    fn recorder() -> (
        std::sync::Arc<std::sync::Mutex<Vec<UdpEdit>>>,
        impl FnMut(UdpEdit) -> std::future::Ready<Result<(), String>>,
    ) {
        let edits = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let log = edits.clone();
        let send = move |edit| {
            log.lock().expect("edits").push(edit);
            std::future::ready(Ok(()))
        };
        (edits, send)
    }

    #[tokio::test]
    async fn links_wait_for_a_new_outfit_folder_to_show() {
        let (folder, parent, target) = (Uuid::from_u128(1), Uuid::from_u128(2), Uuid::from_u128(3));
        let (url, task) = server(vec![
            (200, folder_reply(parent, &[], &[])),
            (200, folder_reply(parent, &[folder], &[])),
            (
                200,
                llsd_map! { "folders" => Llsd::Array(vec![
                    folder_reply(parent, &[folder], &[])["folders"].at(0).clone(),
                    folder_reply(folder, &[], &[target])["folders"].at(0).clone(),
                ]) },
            ),
        ])
        .await;
        let (edits, send) = recorder();
        let result = mutate_udp(
            &crate::test_http_client(),
            None,
            &format!("{url}/fetch"),
            Uuid::nil(),
            new_outfit(folder, parent, target),
            send,
            &|_| {},
        )
        .await;
        task.abort();
        assert!(result.is_ok(), "{result:?}");
        let edits = edits.lock().expect("edits");
        assert!(
            matches!(edits.as_slice(), [UdpEdit::CreateFolder { .. }, UdpEdit::Link { .. }]),
            "{edits:?}"
        );
    }

    #[tokio::test]
    async fn a_new_outfit_folder_comes_from_create_inventory_category_when_the_region_has_it() {
        let (requested, parent, target) = (Uuid::from_u128(1), Uuid::from_u128(2), Uuid::from_u128(3));
        let assigned = Uuid::from_u128(9);
        let (url, task) = server(vec![
            (
                200,
                llsd_map! { "folder_id" => assigned, "parent_id" => parent, "type" => 47, "name" => "Look" },
            ),
            (
                200,
                llsd_map! { "folders" => Llsd::Array(vec![
                    folder_reply(parent, &[assigned], &[])["folders"].at(0).clone(),
                    folder_reply(assigned, &[], &[target])["folders"].at(0).clone(),
                ]) },
            ),
        ])
        .await;
        let (edits, mut send) = recorder();
        // the order the viewer learns things in: the folder, then its links
        let order = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let seen = order.clone();
        let send = move |edit: UdpEdit| {
            seen.lock()
                .expect("order")
                .push(format!("{edit:?}").split([' ', '{']).next().unwrap_or("").to_owned());
            send(edit)
        };
        let announced = order.clone();
        let result = mutate_udp(
            &crate::test_http_client(),
            Some(&format!("{url}/create")),
            &format!("{url}/fetch"),
            Uuid::nil(),
            new_outfit(requested, parent, target),
            send,
            &move |folder| {
                assert_eq!((folder.id, folder.parent, folder.type_default), (assigned, parent, 47));
                announced.lock().expect("order").push("Folder".into());
            },
        )
        .await;
        assert_eq!(*order.lock().expect("order"), ["Folder", "Link"], "known before its links arrive");
        let requests = task.await.expect("requests");
        assert!(result.is_ok(), "{result:?}");
        // createNewCategory's body, answered at once: no polling
        assert!(requests[0].0.starts_with("POST /create "), "{}", requests[0].0);
        assert_eq!(requests[0].1["folder_id"].as_uuid(), requested);
        assert_eq!(requests[0].1["parent_id"].as_uuid(), parent);
        assert_eq!(requests[0].1["type"].as_i32(), 47);
        assert_eq!(requests[0].1["name"].to_string_value(), "Look");
        assert_eq!(requests.len(), 2, "the folder is not polled for");
        let edits = edits.lock().expect("edits");
        let [UdpEdit::Link { parent: linked, .. }] = edits.as_slice() else {
            panic!("only the link goes over the circuit: {edits:?}");
        };
        assert_eq!(*linked, assigned, "in the folder as the server named it");
    }

    #[tokio::test]
    async fn no_link_is_sent_for_a_folder_that_never_shows() {
        let (folder, parent, target) = (Uuid::from_u128(1), Uuid::from_u128(2), Uuid::from_u128(3));
        let (url, task) = server(vec![(200, folder_reply(parent, &[], &[])); 7]).await;
        let (edits, send) = recorder();
        let result = mutate_udp(
            &crate::test_http_client(),
            None,
            &format!("{url}/fetch"),
            Uuid::nil(),
            new_outfit(folder, parent, target),
            send,
            &|_| {},
        )
        .await;
        task.abort();
        assert!(result.is_err());
        // a link sent now would land in a default folder
        assert!(matches!(edits.lock().expect("edits").as_slice(), [UdpEdit::CreateFolder { .. }]));
    }

    fn worn_link(folder: Uuid, item: Uuid, target: Uuid) -> Llsd {
        llsd_map! {
            "item_id" => item, "parent_id" => folder, "asset_id" => target,
            "name" => "Hair", "type" => 24, "inv_type" => 18,
        }
    }

    fn cof_reply(folder: Uuid, version: i32, items: Vec<Llsd>) -> Llsd {
        llsd_map! { "folders" => Llsd::Array(vec![llsd_map! {
            "folder_id" => folder, "version" => version,
            "categories" => Llsd::Array(Vec::<Llsd>::new()), "items" => Llsd::Array(items),
        }]) }
    }

    fn kept(folder: Uuid, targets: &[Uuid]) -> OutfitMutation {
        OutfitMutation {
            folder,
            create: None,
            links: targets
                .iter()
                .map(|target| OutfitLink {
                    target: *target,
                    name: "Hair".into(),
                    desc: String::new(),
                    folder: false,
                    inv_type: 18,
                })
                .collect(),
            cof: None,
        }
    }

    /// A, B, C becoming A, B removes only C. A becoming A, B adds only B.
    #[tokio::test]
    async fn only_the_links_that_change_go_over_the_circuit() {
        let folder = Uuid::from_u128(10);
        let (a, b, c) = (Uuid::from_u128(1), Uuid::from_u128(2), Uuid::from_u128(3));
        let (ia, ib, ic) = (Uuid::from_u128(11), Uuid::from_u128(12), Uuid::from_u128(13));
        let (url, task) = server(vec![
            (
                200,
                cof_reply(
                    folder,
                    1,
                    vec![worn_link(folder, ia, a), worn_link(folder, ib, b), worn_link(folder, ic, c)],
                ),
            ),
            (200, cof_reply(folder, 2, vec![worn_link(folder, ia, a), worn_link(folder, ib, b)])),
        ])
        .await;
        let (edits, send) = recorder();
        let result = mutate_udp(
            &reqwest::Client::new(),
            None,
            &format!("{url}/fetch"),
            Uuid::nil(),
            kept(folder, &[a, b]),
            send,
            &|_| {},
        )
        .await;
        task.abort();
        assert!(result.is_ok(), "{result:?}");
        assert_eq!(edits.lock().expect("edits").as_slice(), &[UdpEdit::RemoveItem(ic)]);

        let (url, task) = server(vec![
            (200, cof_reply(folder, 1, vec![worn_link(folder, ia, a)])),
            (200, cof_reply(folder, 2, vec![worn_link(folder, ia, a), worn_link(folder, ib, b)])),
        ])
        .await;
        let (edits, send) = recorder();
        let result = mutate_udp(
            &reqwest::Client::new(),
            None,
            &format!("{url}/fetch"),
            Uuid::nil(),
            kept(folder, &[a, b]),
            send,
            &|_| {},
        )
        .await;
        task.abort();
        assert!(result.is_ok(), "{result:?}");
        let edits = edits.lock().expect("edits");
        let [UdpEdit::Link { parent, target, .. }] = edits.as_slice() else {
            panic!("only the missing link goes over the circuit: {edits:?}");
        };
        assert_eq!((*parent, *target), (folder, b));
    }

    /// The original of a link, as OpenSim's FetchInvDescHandler::ProcessLinks
    /// lists it before the links of the folder: in its own folder.
    fn original(item: Uuid, parent: Uuid) -> Llsd {
        llsd_map! {
            "item_id" => item, "parent_id" => parent, "asset_id" => Uuid::from_u128(999),
            "name" => "Hair", "type" => 13, "inv_type" => 18,
        }
    }

    /// Wearing outfit B (b, c, d) over A (a, b, c) on OpenSim: the read lists
    /// the originals first. b and c keep their links, a is taken off, d is
    /// linked; the read-back holds B's links at once, with no wait.
    #[tokio::test]
    async fn an_opensim_listing_keeps_the_links_of_the_next_outfit() {
        let (cof, clothing) = (Uuid::from_u128(10), Uuid::from_u128(20));
        let (a, b, c, d) = (Uuid::from_u128(1), Uuid::from_u128(2), Uuid::from_u128(3), Uuid::from_u128(4));
        let (ia, ib, ic, id) = (Uuid::from_u128(11), Uuid::from_u128(12), Uuid::from_u128(13), Uuid::from_u128(14));
        let listing = |version, links: Vec<(Uuid, Uuid)>| {
            let mut items: Vec<Llsd> = links.iter().map(|(_, target)| original(*target, clothing)).collect();
            items.extend(links.iter().map(|(item, target)| worn_link(cof, *item, *target)));
            cof_reply(cof, version, items)
        };
        // a spare third reply: a retry would read it, otherwise the probe below does
        let (url, task) = server(vec![
            (200, listing(1, vec![(ia, a), (ib, b), (ic, c)])),
            (200, listing(3, vec![(ib, b), (ic, c), (id, d)])),
            (200, listing(3, vec![(ib, b), (ic, c), (id, d)])),
        ])
        .await;
        let (edits, send) = recorder();
        let http = reqwest::Client::new();
        let result = mutate_udp(
            &http,
            None,
            &format!("{url}/fetch"),
            Uuid::nil(),
            kept(cof, &[b, c, d]),
            send,
            &|_| {},
        )
        .await;
        // refused when a retry already took the spare reply: the count below tells
        let _ = http.get(format!("{url}/probe")).send().await;
        let requests = task.await.expect("requests");
        let contents = result.expect("the outfit change completes");
        let lines: Vec<&str> = requests.iter().map(|(line, _)| line.as_str()).collect();
        assert!(
            lines.len() == 3 && lines[..2].iter().all(|l| l.contains(" /fetch ")) && lines[2].starts_with("GET /probe "),
            "one read and one read-back, no retry: {lines:?}"
        );
        let edits = edits.lock().expect("edits");
        let [UdpEdit::Link { parent, target, .. }, UdpEdit::RemoveItem(removed)] = edits.as_slice() else {
            panic!("d is linked and a is taken off, nothing else: {edits:?}");
        };
        assert_eq!((*parent, *target, *removed), (cof, d, ia));
        let mut linked: Vec<_> = contents
            .iter()
            .filter(|folder| folder.folder_id == cof)
            .flat_map(|folder| &folder.items)
            .filter(|item| item.parent == cof && is_link(item.asset_type))
            .map(|item| item.asset_id)
            .collect();
        linked.sort();
        assert_eq!(linked, [b, c, d]);
    }

    /// AIS: a read-back older than the slam does not list the layer just
    /// added. It is read again, not applied: applied, the next change would
    /// slam the COF without that layer (#5815).
    #[tokio::test(start_paused = true)]
    async fn an_ais_read_back_waits_for_the_links_written() {
        let folder = Uuid::from_u128(10);
        let (a, b) = (Uuid::from_u128(1), Uuid::from_u128(2));
        let (ia, ib) = (Uuid::from_u128(11), Uuid::from_u128(12));
        let (url, task) = server(vec![
            (200, Llsd::new_map()),
            (200, cof_reply(folder, 1, vec![worn_link(folder, ia, a)])),
            (200, cof_reply(folder, 2, vec![worn_link(folder, ia, a), worn_link(folder, ib, b)])),
        ])
        .await;
        let result = mutate(
            &reqwest::Client::new(),
            &format!("{url}/cap"),
            &format!("{url}/fetch"),
            Uuid::nil(),
            kept(folder, &[a, b]),
        )
        .await;
        let requests = task.await.expect("server");
        assert_eq!(requests.len(), 3, "the slam, the stale read and the read again");
        let contents = result.expect("the folder once both links show");
        assert_eq!(contents[0].version, 2);
        assert!(contents[0].items.iter().any(|item| item.asset_id == b));
    }

    /// The first read after a removal can still list the old link. That read is not applied.
    #[tokio::test]
    async fn a_stale_read_is_not_the_result() {
        let folder = Uuid::from_u128(10);
        let (a, b, c) = (Uuid::from_u128(1), Uuid::from_u128(2), Uuid::from_u128(3));
        let (ia, ib, ic) = (Uuid::from_u128(11), Uuid::from_u128(12), Uuid::from_u128(13));
        let with_c = vec![worn_link(folder, ia, a), worn_link(folder, ib, b), worn_link(folder, ic, c)];
        let (url, task) = server(vec![
            (200, cof_reply(folder, 1, with_c.clone())),
            (200, cof_reply(folder, 2, with_c)),
            (200, cof_reply(folder, 3, vec![worn_link(folder, ia, a), worn_link(folder, ib, b)])),
        ])
        .await;
        let (_edits, send) = recorder();
        let result = mutate_udp(
            &reqwest::Client::new(),
            None,
            &format!("{url}/fetch"),
            Uuid::nil(),
            kept(folder, &[a, b]),
            send,
            &|_| {},
        )
        .await;
        task.abort();
        let contents = result.expect("the folder once the removed link is gone");
        assert_eq!(contents[0].version, 3, "a read that still lists the removed link is not the result");
        assert!(contents[0].items.iter().all(|item| item.id != ic));
    }

    /// A Hypergrid suitcase can refuse the delete. The link is still left out
    /// of what we apply, as soon as two reads in a row agree: the change does
    /// not wait for the whole backoff.
    #[tokio::test(start_paused = true)]
    async fn a_removal_the_server_keeps_is_still_left_out() {
        let folder = Uuid::from_u128(10);
        let (a, c) = (Uuid::from_u128(1), Uuid::from_u128(3));
        let (ia, ic) = (Uuid::from_u128(11), Uuid::from_u128(13));
        let listed = cof_reply(folder, 2, vec![worn_link(folder, ia, a), worn_link(folder, ic, c)]);
        // the read for the diff, then two reads that agree: a fourth would fail
        let (url, task) = server(vec![(200, listed); 3]).await;
        let (edits, send) = recorder();
        let result = mutate_udp(
            &reqwest::Client::new(),
            None,
            &format!("{url}/fetch"),
            Uuid::nil(),
            kept(folder, &[a]),
            send,
            &|_| {},
        )
        .await;
        let requests = task.await.expect("requests");
        let contents = result.expect("the intended folder, even though the server kept the link");
        assert_eq!(requests.len(), 3, "accepted at the second read that agrees");
        assert_eq!(edits.lock().expect("edits").as_slice(), &[UdpEdit::RemoveItem(ic)]);
        assert!(contents[0].items.iter().all(|item| item.id != ic && item.asset_id != c));
        assert!(contents[0].items.iter().any(|item| item.asset_id == a));
    }

    /// Reads that keep changing while the removed link stays: the last one
    /// is still trusted, with the link left out.
    #[tokio::test(start_paused = true)]
    async fn a_removal_still_listed_at_the_last_read_is_left_out() {
        let folder = Uuid::from_u128(10);
        let (a, c) = (Uuid::from_u128(1), Uuid::from_u128(3));
        let (ia, ic) = (Uuid::from_u128(11), Uuid::from_u128(13));
        let listed = |version| cof_reply(folder, version, vec![worn_link(folder, ia, a), worn_link(folder, ic, c)]);
        let (url, task) = server((1..=7).map(|version| (200, listed(version))).collect()).await;
        let (_edits, send) = recorder();
        let result = mutate_udp(
            &reqwest::Client::new(),
            None,
            &format!("{url}/fetch"),
            Uuid::nil(),
            kept(folder, &[a]),
            send,
            &|_| {},
        )
        .await;
        let requests = task.await.expect("requests");
        let contents = result.expect("the last read, with the kept link left out");
        assert_eq!(requests.len(), 7, "the read for the diff and every attempt");
        assert_eq!(contents[0].version, 7);
        assert!(contents[0].items.iter().all(|item| item.id != ic));
    }

    /// A read that leaves the folder out, or does not know its version, is
    /// not an empty folder: nothing is sent, so no link is doubled.
    #[tokio::test]
    async fn a_folder_the_read_leaves_out_is_not_diffed_as_empty() {
        let folder = Uuid::from_u128(10);
        let a = Uuid::from_u128(1);
        for reply in [
            llsd_map! { "folders" => Llsd::Array(Vec::<Llsd>::new()) },
            cof_reply(folder, -1, Vec::new()),
        ] {
            let (url, task) = server(vec![(200, reply)]).await;
            let (edits, send) = recorder();
            let result = mutate_udp(
                &reqwest::Client::new(),
                None,
                &format!("{url}/fetch"),
                Uuid::nil(),
                kept(folder, &[a]),
                send,
                &|_| {},
            )
            .await;
            task.abort();
            assert!(result.is_err(), "{result:?}");
            assert!(edits.lock().expect("edits").is_empty(), "{:?}", edits.lock().expect("edits"));
        }
    }

    /// Save As without AIS: the Current Outfit's base-outfit link goes to the
    /// folder the server named, as the AIS path rewrites it.
    #[tokio::test]
    async fn the_base_outfit_link_targets_the_folder_the_server_named() {
        let (requested, parent, target) = (Uuid::from_u128(1), Uuid::from_u128(2), Uuid::from_u128(3));
        let (assigned, cof, base) = (Uuid::from_u128(9), Uuid::from_u128(46), Uuid::from_u128(47));
        let base_link = llsd_map! {
            "item_id" => base, "parent_id" => cof, "asset_id" => assigned,
            "name" => "Look", "type" => 25, "inv_type" => 8,
        };
        let (url, task) = server(vec![
            (
                200,
                llsd_map! { "folder_id" => assigned, "parent_id" => parent, "type" => 47, "name" => "Look" },
            ),
            (200, cof_reply(cof, 1, Vec::new())),
            (
                200,
                llsd_map! { "folders" => Llsd::Array(vec![
                    folder_reply(parent, &[assigned], &[])["folders"].at(0).clone(),
                    folder_reply(assigned, &[], &[target])["folders"].at(0).clone(),
                    cof_reply(cof, 2, vec![base_link])["folders"].at(0).clone(),
                ]) },
            ),
        ])
        .await;
        let (edits, send) = recorder();
        let mut change = new_outfit(requested, parent, target);
        change.cof = Some((
            cof,
            vec![OutfitLink {
                target: requested,
                name: "Look".into(),
                desc: String::new(),
                folder: true,
                inv_type: 8,
            }],
        ));
        let result = mutate_udp(
            &crate::test_http_client(),
            Some(&format!("{url}/create")),
            &format!("{url}/fetch"),
            Uuid::nil(),
            change,
            send,
            &|_| {},
        )
        .await;
        let requests = task.await.expect("requests");
        assert!(result.is_ok(), "{result:?}");
        assert_eq!(requests.len(), 3);
        let edits = edits.lock().expect("edits");
        let links: Vec<_> = edits
            .iter()
            .filter_map(|edit| match edit {
                UdpEdit::Link {
                    parent, target, folder, ..
                } => Some((*parent, *target, *folder)),
                _ => None,
            })
            .collect();
        assert_eq!(links, [(assigned, target, false), (cof, assigned, true)], "{edits:?}");
    }

    const FOLDER: Uuid = Uuid::from_u128(100);

    fn current(id: u128, target: Uuid, asset_type: i32, desc: &str) -> crate::inventory::InvItem {
        crate::inventory::InvItem {
            id: Uuid::from_u128(id),
            parent: FOLDER,
            asset_id: target,
            asset_type,
            desc: desc.into(),
            ..Default::default()
        }
    }

    fn wanted(target: Uuid, desc: &str) -> OutfitLink {
        OutfitLink {
            target,
            name: "Hair".into(),
            desc: desc.into(),
            folder: false,
            inv_type: 18,
        }
    }

    /// sync_inventory_folder: a current item takes every wanted entry for its
    /// target, and a real item is matched by its own id.
    #[test]
    fn the_diff_follows_sync_inventory_folder() {
        let (a, x) = (Uuid::from_u128(1), Uuid::from_u128(2));
        let (once, twice, real_wanted) = ([wanted(a, "")], [wanted(a, ""), wanted(a, "")], [wanted(x, "")]);
        // a duplicate wanted entry adds no second link
        let (remove, add, redescribe) = link_diff(FOLDER, &[current(11, a, 24, "")], &twice);
        assert!(remove.is_empty() && add.is_empty() && redescribe.is_empty(), "{add:?}");
        // a real item in the folder is not linked to again, and never removed
        let real = crate::inventory::InvItem {
            id: x,
            parent: FOLDER,
            asset_type: 13,
            ..Default::default()
        };
        let (remove, add, _) = link_diff(FOLDER, std::slice::from_ref(&real), &real_wanted);
        assert!(remove.is_empty() && add.is_empty(), "{remove:?} {add:?}");
        let (remove, add, _) = link_diff(FOLDER, &[real], &[]);
        assert!(remove.is_empty() && add.is_empty());
        // a second current link to one item is removed
        let (remove, add, _) = link_diff(FOLDER, &[current(11, a, 24, ""), current(12, a, 24, "")], &once);
        assert_eq!(remove, [Uuid::from_u128(12)]);
        assert!(add.is_empty());
        // wanted twice and missing: both entries are linked, as link_inventory_items does
        assert_eq!(link_diff(FOLDER, &[], &twice).1.len(), 2);
    }

    /// Only a layer order the link does not hold yet is written, compared as
    /// the link holds its description (plain ASCII, 127 bytes).
    #[test]
    fn only_a_new_layer_order_is_written() {
        let a = Uuid::from_u128(1);
        let long = "x".repeat(200);
        for (held, desc) in [
            (link_desc("© Maker"), "© Maker"),
            (link_desc(&long), long.as_str()),
            ("old text".to_owned(), "a creator's text"),
            ("@801".to_owned(), "@801"),
        ] {
            let (_, _, redescribe) = link_diff(FOLDER, &[current(11, a, 24, &held)], &[wanted(a, desc)]);
            assert!(redescribe.is_empty(), "{desc:?}: {redescribe:?}");
        }
        for held in ["@800", "", "© Maker"] {
            let (_, _, redescribe) = link_diff(FOLDER, &[current(11, a, 24, held)], &[wanted(a, "@801")]);
            let [item] = redescribe.as_slice() else {
                panic!("{held:?}: {redescribe:?}");
            };
            assert_eq!((item.id, item.desc.as_str()), (Uuid::from_u128(11), "@801"));
        }
    }

    /// A link listed without its parent is filed in the folder it is listed
    /// in, and its update names that folder: UpdateInventoryItem with a nil
    /// folder_id would move it out of the outfit.
    #[test]
    fn a_redescribed_link_without_a_parent_names_its_folder() {
        let a = Uuid::from_u128(1);
        let mut link = current(11, a, 24, "@800");
        link.parent = Uuid::nil();
        let ordered = [wanted(a, "@801")];
        let (remove, add, redescribe) = link_diff(FOLDER, &[link], &ordered);
        assert!(remove.is_empty() && add.is_empty(), "{remove:?} {add:?}");
        let [item] = redescribe.as_slice() else {
            panic!("{redescribe:?}");
        };
        assert_eq!((item.id, item.parent, item.desc.as_str()), (Uuid::from_u128(11), FOLDER, "@801"));
    }

    /// A kept link whose layer order changed gets its new description, as
    /// updateClothingOrderingInfo writes it, instead of keeping the old one.
    #[tokio::test]
    async fn a_kept_link_takes_its_new_layer_order() {
        let folder = Uuid::from_u128(10);
        let (a, ia) = (Uuid::from_u128(1), Uuid::from_u128(11));
        let ordered = |desc: &str| {
            llsd_map! {
                "item_id" => ia, "parent_id" => folder, "asset_id" => a,
                "name" => "Tattoo", "desc" => desc, "type" => 24, "inv_type" => 18,
            }
        };
        // the read after the update is still the old order: the result is not
        let (url, task) = server(vec![
            (200, cof_reply(folder, 1, vec![ordered("@800")])),
            (200, cof_reply(folder, 1, vec![ordered("@800")])),
        ])
        .await;
        let (edits, send) = recorder();
        let mut change = kept(folder, &[a]);
        change.links[0].desc = "@801".into();
        let result = mutate_udp(
            &reqwest::Client::new(),
            None,
            &format!("{url}/fetch"),
            Uuid::nil(),
            change,
            send,
            &|_| {},
        )
        .await;
        task.abort();
        let contents = result.expect("outfit");
        let edits = edits.lock().expect("edits");
        let [UdpEdit::UpdateItem(item)] = edits.as_slice() else {
            panic!("one description update, got {edits:?}");
        };
        assert_eq!((item.id, item.desc.as_str()), (ia, "@801"));
        let applied = contents.iter().flat_map(|c| &c.items).find(|i| i.id == ia).expect("kept link");
        assert_eq!(applied.desc, "@801");
    }

    pub(crate) async fn server(replies: Vec<(u16, Llsd)>) -> (String, tokio::task::JoinHandle<Vec<(String, Llsd)>>) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("local test server");
        let url = format!("http://{}", listener.local_addr().expect("local address"));
        let task = tokio::spawn(async move {
            let mut requests = Vec::new();
            for (status, reply) in replies {
                let (mut socket, _) = listener.accept().await.expect("request");
                let mut bytes = Vec::new();
                let (start, len) = loop {
                    let mut buffer = [0u8; 4096];
                    let n = socket.read(&mut buffer).await.expect("HTTP read");
                    assert!(n > 0, "request ended before its body");
                    bytes.extend_from_slice(&buffer[..n]);
                    if let Some(pos) = bytes.windows(4).position(|b| b == b"\r\n\r\n") {
                        let header = String::from_utf8_lossy(&bytes[..pos]);
                        let len = header
                            .lines()
                            .find_map(|line| {
                                line.split_once(':')
                                    .filter(|(key, _)| key.eq_ignore_ascii_case("content-length"))
                                    .and_then(|(_, v)| v.trim().parse::<usize>().ok())
                            })
                            .unwrap_or(0);
                        if bytes.len() >= pos + 4 + len {
                            break (pos + 4, len);
                        }
                    }
                };
                let first = String::from_utf8_lossy(&bytes[..start])
                    .lines()
                    .next()
                    .expect("request line")
                    .to_owned();
                requests.push((
                    first,
                    if len == 0 {
                        Llsd::Undef
                    } else {
                        // a raw upload (a bake) is kept as its bytes
                        aurora_llsd::from_xml(&bytes[start..start + len])
                            .unwrap_or_else(|_| Llsd::Binary(bytes[start..start + len].to_vec()))
                    },
                ));
                let body = aurora_llsd::to_xml(&reply);
                let header = format!(
                    "HTTP/1.1 {status} Test\r\nContent-Type: application/llsd+xml\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                socket.write_all(header.as_bytes()).await.expect("HTTP header");
                socket.write_all(&body).await.expect("HTTP body");
                crate::test_http::finish(socket);
            }
            requests
        });
        (url, task)
    }

    #[tokio::test]
    async fn save_as_uses_server_category_id_and_refetches_before_success() {
        let parent = Uuid::from_u128(48);
        let cof = Uuid::from_u128(46);
        let assigned = Uuid::from_u128(200);
        let provisional = Uuid::from_u128(100);
        // the read-back lists the links written (the read waits for them)
        let jacket = |folder: Uuid, item: u128| worn_link(folder, Uuid::from_u128(item), Uuid::from_u128(1));
        let outfit_link = llsd_map! {
            "item_id" => Uuid::from_u128(303), "parent_id" => cof, "asset_id" => assigned,
            "name" => "Tenue", "type" => 25, "inv_type" => 8,
        };
        let contents = llsd_map! {"folders"=>Llsd::Array(vec![
            llsd_map! {"folder_id"=>assigned,"version"=>2,"items"=>Llsd::Array(vec![jacket(assigned, 301)])},
            llsd_map! {"folder_id"=>cof,"version"=>3,"items"=>Llsd::Array(vec![jacket(cof, 302), outfit_link])},
            llsd_map! {"folder_id"=>parent,"version"=>4,"categories"=>Llsd::Array(vec![llsd_map! {"category_id"=>assigned,"parent_id"=>parent,"name"=>"Tenue","type_default"=>47}])},
        ])};
        let (url, task) = server(vec![
            (200, llsd_map! {"_created_categories"=>Llsd::Array(vec![assigned.into()])}),
            (200, Llsd::new_map()),
            (200, Llsd::new_map()),
            (200, contents),
        ])
        .await;
        let link = OutfitLink {
            target: Uuid::from_u128(1),
            name: "Veste".into(),
            desc: "@800".into(),
            folder: false,
            inv_type: 18,
        };
        let change = OutfitMutation {
            folder: provisional,
            create: Some(InvFolder {
                id: provisional,
                parent,
                name: "Tenue".into(),
                type_default: 47,
                version: 1,
                ..Default::default()
            }),
            links: vec![link.clone()],
            cof: Some((
                cof,
                vec![
                    link,
                    OutfitLink {
                        target: provisional,
                        name: "Tenue".into(),
                        desc: String::new(),
                        folder: true,
                        inv_type: 8,
                    },
                ],
            )),
        };
        let result = mutate(
            &crate::test_http_client(),
            &url,
            &format!("{url}/fetch"),
            Uuid::from_u128(5),
            change,
        )
        .await
        .expect("saved outfit");
        assert_eq!(result[0].folder_id, parent, "parent must be applied before its new child");
        let requests = task.await.expect("server");
        assert!(requests[0].0.starts_with(&format!("POST /category/{parent}?tid=")));
        assert!(requests[1].0.starts_with(&format!("PUT /category/{assigned}/links?tid=")));
        assert!(matches!(requests[1].1, Llsd::Array(_)), "AIS SlamFolder accepts a plain array");
        assert_eq!(requests[2].1.at(1)["linked_id"].as_uuid(), assigned);
        assert!(
            requests[1..3]
                .iter()
                .all(|(_, body)| body.as_array().iter().all(|l| l["inv_type"] == Llsd::Undef)),
            "SlamFolder carries no inventory type (LLAppearanceMgr::updateCOF)"
        );
        assert!(requests[3].0.starts_with("POST /fetch "));
    }

    #[tokio::test]
    async fn refusal_does_not_report_a_saved_outfit_or_expose_response_text() {
        let (url, task) = server(vec![(403, llsd_map! {"error"=>"private server information"})]).await;
        let change = OutfitMutation {
            folder: Uuid::from_u128(46),
            create: None,
            links: Vec::new(),
            cof: None,
        };
        let error = mutate(&crate::test_http_client(), &url, &format!("{url}/fetch"), Uuid::nil(), change)
            .await
            .expect_err("refused");
        assert!(error.contains("403"));
        assert!(!error.contains("private"));
        assert!(!error.contains(&url));
        assert_eq!(task.await.expect("server").len(), 1);
    }

    #[test]
    fn ais_links_keep_targets_and_layer_order() {
        let links = vec![
            OutfitLink {
                target: Uuid::from_u128(42),
                name: "Tatouage".into(),
                desc: "@1201".into(),
                folder: false,
                inv_type: 18,
            },
            OutfitLink {
                target: Uuid::from_u128(43),
                name: "Tenue".into(),
                desc: String::new(),
                folder: true,
                inv_type: 8,
            },
        ];
        let body = links_body(&links);
        assert_eq!(body.at(0)["linked_id"].as_uuid(), links[0].target);
        assert_eq!(body.at(0)["desc"].as_str(), "@1201");
        assert_eq!(body.at(0)["type"].as_i32(), 24);
        assert_eq!(body.at(1)["type"].as_i32(), 25);
        assert_eq!(
            body.at(0)["inv_type"].as_i32(),
            18,
            "link_inventory_array sends the original's type"
        );
        let slam = slam_body(&links);
        assert_eq!(slam.at(0)["linked_id"].as_uuid(), links[0].target);
        assert_eq!(slam.at(0)["desc"].as_str(), "@1201");
        assert_eq!(slam.at(1)["type"].as_i32(), 25);
        for link in slam.as_array() {
            let keys: Vec<_> = link.as_map().into_iter().flat_map(|m| m.keys().map(String::as_str)).collect();
            assert_eq!(keys, ["desc", "linked_id", "name", "type"], "updateCOF's four fields only");
        }
    }

    /// #4225: wearing rewrites the whole Current Outfit, so one link the
    /// server refuses stops every wear. The Legacy Viewer's links carry the
    /// names its inventory holds, plain ASCII (LLInventoryItem::fromLLSD).
    #[test]
    fn link_names_and_descriptions_are_plain_ascii_like_the_legacy_viewer() {
        // é is two bytes, ✨ three: each byte becomes a space, as
        // replaceNonstandardASCII reads them signed
        assert_eq!(link_name("Café ✨ | Top"), format!("Caf{}Top", " ".repeat(9)));
        assert_eq!(link_name("Tab\there\nline"), "Tab here\nline");
        assert_eq!(link_name(&"a".repeat(80)).len(), 63);
        assert_eq!(link_name(&"é".repeat(40)), " ".repeat(63));
        assert_eq!(link_name(""), "");
        assert_eq!(link_desc("@1201"), "@1201");
        assert_eq!(
            link_desc("RLV|locked ♥"),
            format!("RLV|locked{}", " ".repeat(4)),
            "fromLLSD keeps a pipe in a description"
        );
        assert_eq!(link_desc(&"d".repeat(200)).len(), 127);
        let link = OutfitLink {
            target: Uuid::from_u128(7),
            name: "Robe « été »".into(),
            desc: "♥".into(),
            folder: false,
            inv_type: 18,
        };
        for body in [links_body(std::slice::from_ref(&link)), slam_body(std::slice::from_ref(&link))] {
            let name = body.at(0)["name"].to_string_value();
            let desc = body.at(0)["desc"].to_string_value();
            assert!(name.is_ascii() && desc.is_ascii(), "{name:?} {desc:?}");
            assert_eq!(name.len(), link.name.len(), "one space per byte, as the Legacy Viewer");
            assert_eq!(body.at(0)["linked_id"].as_uuid(), link.target);
        }
    }

    #[tokio::test]
    async fn favorites_patch_the_original_and_are_confirmed_by_refetch() {
        let id = Uuid::from_u128(42);
        for favorite in [true, false] {
            let value = if favorite {
                llsd_map! { "toggled" => true }
            } else {
                Llsd::Undef
            };
            let (url, task) = server(vec![
                (200, Llsd::new_map()),
                (
                    200,
                    llsd_map! { "item_id" => id, "parent_id" => Uuid::from_u128(1), "name" => "Object", "type" => 6, "inv_type" => 6, "favorite" => value.clone() },
                ),
            ])
            .await;
            let it = set_favorite(&crate::test_http_client(), &url, &format!("{url}/fetch"), Uuid::nil(), id, favorite)
                .await
                .expect("favorite");
            assert_eq!(it.favorite, favorite);
            let requests = task.await.expect("server");
            assert!(requests[0].0.starts_with(&format!("PATCH /item/{id} ")));
            assert_eq!(requests[0].1["favorite"], value);
            assert!(requests[1].0.starts_with(&format!("GET /item/{id} ")));
        }
    }
}

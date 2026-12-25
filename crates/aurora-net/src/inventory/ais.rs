// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/llaisapi.cpp
//     Copyright (C) 2013, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! AIS inventory reads following AISAPI::FetchCategoryChildren / FetchItem and
//! AISUpdate::parseEmbedded (indra/newview/llaisapi.cpp).

use super::{FolderContents, InvFolder, InvItem, folder_from_llsd, item_from_llsd};
use crate::probe::InventoryRead;
use aurora_llsd::Llsd;
use std::collections::HashSet;
use uuid::Uuid;

pub(super) fn favorite(record: &Llsd) -> Result<bool, &'static str> {
    match &record["favorite"] {
        Llsd::Undef => Ok(false),
        Llsd::Map(map) => match map.get("toggled") {
            Some(Llsd::Boolean(value)) => Ok(*value),
            Some(Llsd::Integer(value)) => Ok(*value != 0),
            _ => Err("invalid AIS favorite metadata"),
        },
        _ => Err("invalid AIS favorite metadata"),
    }
}

pub(super) fn item(record: &Llsd, owner: Uuid) -> Result<InvItem, &'static str> {
    // AISUpdate::parseItem preserves real records with a null parent for
    // Lost And Found repair. An absent parent field still denotes a partial
    // response (for example an error carrying only item_id).
    for (key, error) in [
        ("parent_id", "AIS item has no parent field"),
        ("name", "AIS item has no name"),
        ("type", "AIS item has no asset type"),
    ] {
        if !record.has(key) {
            return Err(error);
        }
    }
    let mut item = item_from_llsd(record).ok_or("invalid AIS item")?;
    // LLInventoryItem::fromLLSD resets missing favorites on complete records.
    item.favorite_known = true;
    item.favorite = favorite(record)?;
    // and a complete record without a thumbnail has none
    item.thumbnail_known = true;
    if matches!(item.asset_type, 24 | 25) && !record.has("permissions") {
        // AISUpdate::parseLink initializes link permissions from the agent.
        item.owner = owner;
        item.creator = owner;
    }
    Ok(item)
}

fn category(record: &Llsd) -> Result<InvFolder, &'static str> {
    if record["parent_id"].as_uuid().is_nil() || !record.has("name") {
        return Err("incomplete AIS category");
    }
    let mut folder = folder_from_llsd(record).ok_or("invalid AIS category")?;
    folder.favorite_known = true;
    folder.favorite = favorite(record)?;
    folder.thumbnail_known = true;
    Ok(folder)
}

fn parse_folder(doc: &Llsd, id: Uuid, owner: Uuid) -> Result<FolderContents, &'static str> {
    if doc["category_id"].as_uuid() != id
        || !doc.has("version")
        || doc["version"].as_i32() < 0
        || (doc.has("agent_id") && doc["agent_id"].as_uuid() != owner)
    {
        return Err("invalid AIS folder snapshot");
    }
    let embedded = &doc["_embedded"];
    // AISUpdate::parseDescendentCount: a partial collection is not a folder
    // snapshot. COF/outfit folders can carry links alone.
    let links_only = matches!(doc["type_default"].as_i32(), 46 | 47);
    if embedded["links"].as_map().is_none()
        || (!links_only && (embedded["categories"].as_map().is_none() || embedded["items"].as_map().is_none()))
    {
        return Err("incomplete AIS folder snapshot");
    }
    let mut contents = FolderContents {
        folder_id: id,
        owner_id: owner,
        version: doc["version"].as_i32(),
        folders: Vec::new(),
        items: Vec::new(),
    };
    if let Some(records) = embedded["categories"].as_map() {
        for (key, record) in records {
            let folder = category(record)?;
            if key.parse::<Uuid>().ok() != Some(folder.id) || folder.parent != id {
                return Err("invalid AIS child category");
            }
            contents.folders.push(folder);
        }
    }
    for collection in ["items", "links"] {
        if let Some(records) = embedded[collection].as_map() {
            for (key, record) in records {
                let child = item(record, owner)?;
                if key.parse::<Uuid>().ok() != Some(child.id)
                    || child.parent != id && !child.parent.is_nil() && child.parent != Uuid::from_u128(0x10)
                {
                    return Err("invalid AIS child item");
                }
                let target = child.asset_id;
                if matches!(child.asset_type, 24 | 25) {
                    let original = &record["_embedded"];
                    if let Ok(original) = item(&original["item"], owner) {
                        if original.id != target {
                            return Err("invalid AIS linked item");
                        }
                        contents.items.push(original);
                    }
                    if let Ok(original) = category(&original["category"]) {
                        if original.id != target {
                            return Err("invalid AIS linked category");
                        }
                        contents.folders.push(original);
                    }
                }
                contents.items.push(child);
            }
        }
    }
    // The category's own metadata is authoritative too (e.g. on refresh).
    // The model indexes records by parent, excluding this from its child list.
    if let Ok(folder) = category(doc) {
        contents.folders.push(folder);
    }
    Ok(contents)
}

/// MAX_FOLDER_DEPTH_REQUEST (llaisapi.cpp): the depth of a recursive read.
/// The server caps deeper requests and refuses a reply that would be too big.
pub const MAX_FOLDER_DEPTH: i32 = 50;

/// Retries after the first attempt, like the Legacy Viewer's `llcorehttp` default
/// (`HTTP_RETRY_COUNT_DEFAULT`, 5, with a 1 to 5 s backoff).
const RETRY_ATTEMPTS: u32 = 5;
const RETRY_BACKOFF_MIN: std::time::Duration = std::time::Duration::from_secs(1);
const RETRY_BACKOFF_MAX: std::time::Duration = std::time::Duration::from_secs(5);
/// A stalled reply becomes a retriable error instead of hanging the walk.
/// The Legacy Viewer's default request timeout is 30 s; a large inventory
/// reply can be slower, so this stays generous.
pub(crate) const REQUEST_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(60);
/// AISAPI::HTTP_TIMEOUT (indra/newview/llaisapi.cpp), which the Legacy
/// Viewer applies to every AIS command. Here a subtree read and an item
/// read; a single folder keeps [`REQUEST_TIMEOUT`].
///
/// Deliberate difference: llcorehttp retries a timed-out or 5xx command up
/// to 5 times (`HttpPolicy::stageAfterCompletion`, `isRetryable`); a subtree
/// read that times out here is tried once, then read in smaller parts by the
/// walk (background.rs), which answers sooner than five more 180 s waits.
pub const TREE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(180);
/// A subtree read's whole time, its retries and their waits included:
/// under the walk's own deadline (background.rs TREE_DEADLINE, 240 s).
pub const TREE_TOTAL: std::time::Duration = std::time::Duration::from_secs(210);
/// A shallow walk read's whole time: over its own worst case, under the
/// walk's deadline (background.rs READ_DEADLINE, 1,200 s).
pub const WALK_FOLDER_TOTAL: std::time::Duration = std::time::Duration::from_secs(1100);

/// Why an inventory read failed, enough for the background walk to decide.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FetchFailure {
    /// HTTP 403: the reply would be over the server's limit. A recursive read
    /// can retry with less depth; at depth 0 the folder's own contents are
    /// over the limit (the Legacy Viewer's InventoryLimitReachedAIS).
    TooBig,
    /// A timeout or throttling (408, 425, 429) or a server error (5xx), still
    /// failing after the retries.
    Transient,
    /// A folder refusal from a capability discarded during a region change.
    SupersededCapability,
    /// A malformed or incomplete reply, or a refusal retrying cannot fix.
    Fatal,
}

/// A failed inventory read: its kind and the HTTP status when one was read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FetchError {
    pub kind: FetchFailure,
    pub status: Option<u16>,
    /// The server did not answer in time (a [`FetchFailure::Transient`]
    /// with no status): the walk reads such a subtree in smaller parts at
    /// once. A transport error (connection refused or reset, DNS) is not a
    /// timeout and keeps the walk's backoff.
    pub timed_out: bool,
}

impl FetchError {
    pub const fn new(kind: FetchFailure, status: Option<u16>) -> Self {
        FetchError {
            kind,
            status,
            timed_out: false,
        }
    }

    /// No answer in time.
    pub const fn timeout() -> Self {
        FetchError {
            kind: FetchFailure::Transient,
            status: None,
            timed_out: true,
        }
    }

    fn status_of(status: u16) -> Self {
        let kind = match status {
            403 => FetchFailure::TooBig,
            408 | 425 | 429 | 500..=599 => FetchFailure::Transient,
            _ => FetchFailure::Fatal,
        };
        FetchError {
            kind,
            status: Some(status),
            timed_out: false,
        }
    }
}

impl std::fmt::Display for FetchError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.status {
            Some(status) => write!(f, "AIS inventory read failed (status {status}, {:?})", self.kind),
            None if self.timed_out => write!(f, "AIS inventory read timed out"),
            None => write!(f, "AIS inventory read failed ({:?})", self.kind),
        }
    }
}

impl std::error::Error for FetchError {}

impl From<crate::caps::CapsError> for FetchError {
    fn from(error: crate::caps::CapsError) -> Self {
        match error {
            crate::caps::CapsError::Status(status) => FetchError::status_of(status),
            crate::caps::CapsError::Http(_) => FetchError::new(FetchFailure::Transient, None),
            crate::caps::CapsError::Llsd(_) => FetchError::new(FetchFailure::Fatal, None),
        }
    }
}

fn retry_backoff(attempt: u32, retry_after: Option<std::time::Duration>) -> std::time::Duration {
    let base = RETRY_BACKOFF_MIN.saturating_mul(1 << attempt.saturating_sub(1).min(3));
    let asked = retry_after.unwrap_or_default().min(std::time::Duration::from_secs(60));
    base.min(RETRY_BACKOFF_MAX).max(asked)
}

/// The `Retry-After` header, in seconds (`PF_USE_RETRY_AFTER` in llcorehttp).
fn retry_after(response: &reqwest::Response) -> Option<std::time::Duration> {
    let value = response.headers().get(reqwest::header::RETRY_AFTER)?.to_str().ok()?;
    value.trim().parse::<u64>().ok().map(std::time::Duration::from_secs)
}

/// A folder's snapshot, then those nested in it, parents first so that each
/// folder is known before its own snapshot is applied. Like
/// AISUpdate::parseCategory, a folder counts as fetched only while `depth`
/// is not negative and its listing is complete; below that it stays listed
/// by its parent, to be fetched later.
fn parse_tree(doc: &Llsd, id: Uuid, owner: Uuid, depth: i32, out: &mut Vec<FolderContents>) -> Result<(), &'static str> {
    if depth < 0 {
        return Ok(());
    }
    out.push(parse_folder(doc, id, owner)?);
    for (child, record) in embedded_categories(doc) {
        if record.has("_embedded") {
            let mut nested = Vec::new();
            // a nested folder the reply cut short is fetched again later,
            // without losing the rest of the reply
            if parse_tree(record, child, owner, depth - 1, &mut nested).is_ok() {
                out.append(&mut nested);
            }
        }
    }
    Ok(())
}

fn embedded_categories(doc: &Llsd) -> impl Iterator<Item = (Uuid, &Llsd)> {
    doc["_embedded"]["categories"]
        .as_map()
        .into_iter()
        .flatten()
        .filter_map(|(key, record)| Some((key.parse::<Uuid>().ok()?, record)))
}

/// AISAPI::FetchCategoryChildren (no `children`) or FetchCategorySubset
/// (`children` of `parent`, a batch of its folders): whole subtrees in one
/// read. A requested child missing from a subset reply is left unfetched;
/// the caller sees it still is.
pub async fn fetch_tree(
    http: &reqwest::Client,
    cap: &str,
    owner: Uuid,
    parent: Uuid,
    children: &[Uuid],
    depth: i32,
) -> Result<Vec<FolderContents>, FetchError> {
    let mut url = format!("{}/category/{parent}/children?depth={depth}", cap.trim_end_matches('/'));
    if !children.is_empty() {
        let ids: Vec<String> = children.iter().map(Uuid::to_string).collect();
        url.push_str("&children=");
        url.push_str(&ids.join(","));
    }
    // (a subtree read waits AISAPI::HTTP_TIMEOUT (180 s), the Legacy
    // Viewer's timeout for an AIS command, but only once, where llcorehttp
    // would try it again up to 5 times (TREE_TIMEOUT): a large subtree's
    // reply takes longer than a folder's; one that times out, or that a
    // gateway gives up on, is never asked again as is: the walk reads it in
    // smaller parts)
    let state = TryState::default();
    let doc = if depth > 0 {
        // (one answer within TREE_TOTAL, retries and waits included: the
        // walk's deadline never frees a slot while its request still runs)
        tokio::time::timeout(
            TREE_TOTAL,
            get_with(http, url, TREE_TIMEOUT, RETRY_ATTEMPTS, 0, Some(&state), InventoryRead::Subtree),
        )
        .await
        .unwrap_or_else(|_| Err(state.out_of_time()))?
    } else {
        tokio::time::timeout(
            WALK_FOLDER_TOTAL,
            get_with(
                http,
                url,
                REQUEST_TIMEOUT,
                RETRY_ATTEMPTS,
                RETRY_ATTEMPTS,
                Some(&state),
                InventoryRead::WalkFolder,
            ),
        )
        .await
        .unwrap_or_else(|_| Err(state.out_of_time()))?
    };
    parse_tree_reply(&doc, owner, parent, children, depth).map_err(|_| FetchError::new(FetchFailure::Fatal, Some(200)))
}

fn parse_tree_reply(doc: &Llsd, owner: Uuid, parent: Uuid, children: &[Uuid], depth: i32) -> Result<Vec<FolderContents>, &'static str> {
    let mut out = Vec::new();
    if children.is_empty() {
        parse_tree(doc, parent, owner, depth, &mut out)?;
        return Ok(out);
    }
    if doc["category_id"].as_uuid() != parent {
        return Err("invalid AIS subset reply");
    }
    for (child, record) in embedded_categories(doc) {
        if children.contains(&child) {
            let mut nested = Vec::new();
            if parse_tree(record, child, owner, depth - 1, &mut nested).is_ok() {
                out.append(&mut nested);
            }
        }
    }
    Ok(out)
}

/// What a background read went through, for the reason given when its whole
/// time ([`TREE_TOTAL`], [`WALK_FOLDER_TOTAL`]) runs out.
#[derive(Default)]
struct TryState {
    /// A throttle or an overload (429 or 503) was answered.
    overloaded: std::sync::atomic::AtomicBool,
    retry_after_secs: std::sync::atomic::AtomicU64,
    /// When the attempt in progress was sent; `None` between attempts.
    sending: std::sync::Mutex<Option<std::time::Instant>>,
}

impl TryState {
    fn sending(&self, since: Option<std::time::Instant>) {
        if let Ok(mut sending) = self.sending.lock() {
            *sending = since;
        }
    }

    /// Why the whole time ran out: an overload waits (503); a server still
    /// on its answer for at least a folder's timeout is a timeout (read in
    /// parts); anything else (transport errors and their backoff) is a
    /// plain transient failure, which keeps the walk's backoff.
    fn out_of_time(&self) -> FetchError {
        self.out_of_time_at(std::time::Instant::now())
    }

    /// [`out_of_time`] at `now` (the tests set the clock).
    fn out_of_time_at(&self, now: std::time::Instant) -> FetchError {
        if self.overloaded.load(std::sync::atomic::Ordering::Relaxed) {
            return FetchError::new(FetchFailure::Transient, Some(503));
        }
        let waited = self
            .sending
            .lock()
            .ok()
            .and_then(|s| *s)
            .map(|at| now.saturating_duration_since(at));
        if waited.is_some_and(|w| w >= REQUEST_TIMEOUT) {
            FetchError::timeout()
        } else {
            FetchError::new(FetchFailure::Transient, None)
        }
    }
}

/// One AIS read, retried on the conditions the Legacy Viewer's HTTP layer retries
/// (timeout, 408/425/429 and 5xx), with its backoff and `Retry-After`.
async fn get(http: &reqwest::Client, url: String) -> Result<Llsd, FetchError> {
    get_with(
        http,
        url,
        REQUEST_TIMEOUT,
        RETRY_ATTEMPTS,
        RETRY_ATTEMPTS,
        None,
        InventoryRead::DirectFolder,
    )
    .await
}

/// [`get`] with its own timeout, how many times a failed attempt is tried
/// again, and how many of those may follow a timeout.
async fn get_with(
    http: &reqwest::Client,
    url: String,
    timeout: std::time::Duration,
    retries: u32,
    timeout_retries: u32,
    state: Option<&TryState>,
    read: InventoryRead,
) -> Result<Llsd, FetchError> {
    let mut attempt = 0;
    let mut timeouts = 0;
    loop {
        attempt += 1;
        if attempt > 1 {
            crate::probe::http_retry(crate::probe::HttpKind::Inventory);
        }
        let timed = crate::probe::HttpRequest::start_inventory(read);
        if let Some(state) = state {
            state.sending(Some(std::time::Instant::now()));
        }
        let sent = tokio::time::timeout(timeout, http.get(&url).header("Accept", "application/llsd+xml").send()).await;
        let response = match sent {
            Err(_) => {
                if let Some(t) = timed {
                    t.finish(0, 0, false);
                }
                if let Some(state) = state {
                    state.sending(None);
                }
                timeouts += 1;
                if attempt <= retries && timeouts <= timeout_retries {
                    tokio::time::sleep(retry_backoff(attempt, None)).await;
                    continue;
                }
                return Err(FetchError::timeout());
            }
            Ok(Err(error)) => {
                if let Some(t) = timed {
                    t.finish(0, 0, false);
                }
                if let Some(state) = state {
                    state.sending(None);
                }
                if attempt <= retries {
                    log::debug!("AIS inventory read failed ({}); retry {attempt}", error.without_url());
                    tokio::time::sleep(retry_backoff(attempt, None)).await;
                    continue;
                }
                return Err(FetchError::new(FetchFailure::Transient, None));
            }
            Ok(Ok(response)) => response,
        };
        let status = response.status().as_u16();
        if !response.status().is_success() {
            if let Some(t) = timed {
                t.finish(status, 0, false);
            }
            let failure = FetchError::status_of(status);
            let wait = retry_after(&response);
            if let Some(state) = state {
                state.sending(None);
                if matches!(status, 429 | 503) {
                    use std::sync::atomic::Ordering::Relaxed;
                    state.overloaded.store(true, Relaxed);
                    state
                        .retry_after_secs
                        .fetch_max(wait.unwrap_or_default().as_secs().min(60), Relaxed);
                }
            }
            // (a gateway that gave up on a subtree read gives up on it
            // again: the walk reads it in parts at once; a throttle, 429,
            // waits as always)
            // (a 503 waits for its Retry-After: an overload, never split)
            let gateway = matches!(status, 502 | 504) && timeout_retries < RETRY_ATTEMPTS;
            if failure.kind == FetchFailure::Transient && attempt <= retries && !gateway {
                log::debug!("AIS inventory read failed (status {status}); retry {attempt}");
                tokio::time::sleep(retry_backoff(attempt, wait)).await;
                continue;
            }
            return Err(failure);
        }
        let wait = retry_after(&response);
        let body = match tokio::time::timeout(timeout, crate::http_body::read(response, crate::http_body::INVENTORY_REPLY)).await {
            Err(_) => {
                if let Some(t) = timed {
                    t.finish(status, 0, false);
                }
                timeouts += 1;
                if attempt <= retries && timeouts <= timeout_retries {
                    tokio::time::sleep(retry_backoff(attempt, wait)).await;
                    continue;
                }
                // (a timeout: the walk reads it in parts)
                return Err(FetchError::timeout());
            }
            Ok(Err(error)) => {
                if let Some(t) = timed {
                    t.finish(status, 0, false);
                }
                if let Some(state) = state {
                    state.sending(None);
                }
                // a reply over the limit says the same again: no retry
                if matches!(error, crate::http_body::BodyError::TooLarge) {
                    log::warn!("AIS inventory reply over {} bytes refused", crate::http_body::INVENTORY_REPLY);
                    return Err(FetchError::new(FetchFailure::Fatal, Some(status)));
                }
                if attempt <= retries {
                    log::debug!("AIS inventory reply failed ({error}); retry {attempt}");
                    tokio::time::sleep(retry_backoff(attempt, wait)).await;
                    continue;
                }
                return Err(FetchError::new(FetchFailure::Transient, Some(status)));
            }
            Ok(Ok(body)) => body,
        };
        let bytes = body.len();
        if let Some(t) = timed {
            t.finish(status, bytes, true);
        }
        if body.is_empty() {
            return Ok(Llsd::Undef);
        }
        return aurora_llsd::from_xml(&body).map_err(|_| FetchError::new(FetchFailure::Fatal, Some(status)));
    }
}

#[derive(Default)]
pub(crate) struct FolderReads {
    pub contents: Vec<FolderContents>,
    pub failures: Vec<(Uuid, FetchError)>,
}

pub(crate) const FOLDER_READ_BATCH: usize = 16;

/// Callers such as mutations need a complete readback before proceeding.
pub async fn fetch_folders(http: &reqwest::Client, cap: &str, owner: Uuid, ids: &[Uuid]) -> Result<Vec<FolderContents>, FetchError> {
    let mut contents = Vec::with_capacity(ids.len());
    for chunk in ids.chunks(FOLDER_READ_BATCH) {
        let mut tasks = spawn_folder_reads(http, cap, owner, chunk);
        while let Some(result) = tasks.join_next().await {
            let (_, listing) = result.map_err(|_| FetchError::new(FetchFailure::Fatal, None))?;
            contents.push(listing?);
        }
    }
    Ok(contents)
}

fn spawn_folder_reads(
    http: &reqwest::Client,
    cap: &str,
    owner: Uuid,
    ids: &[Uuid],
) -> tokio::task::JoinSet<(Uuid, Result<FolderContents, FetchError>)> {
    let mut tasks = tokio::task::JoinSet::new();
    for &id in ids {
        let http = http.clone();
        let url = format!("{}/category/{id}/children?depth=0", cap.trim_end_matches('/'));
        tasks.spawn(async move {
            let result = get(&http, url)
                .await
                .and_then(|doc| parse_folder(&doc, id, owner).map_err(|_| FetchError::new(FetchFailure::Fatal, Some(200))));
            (id, result)
        });
    }
    tasks
}

/// Bounded parallel reads outside the viewer thread. A failure answers
/// only its own folder. Keep good listings, including favorites and
/// thumbnails that the legacy endpoint may omit.
///
/// Each outcome goes to `deliver` when its own read ends: a listing held
/// back for a slow sibling would miss what arrived in its folder meanwhile.
/// Outcomes that are ready together are delivered together.
pub(crate) async fn read_folders(http: &reqwest::Client, cap: &str, owner: Uuid, ids: &[Uuid], mut deliver: impl FnMut(FolderReads)) {
    for chunk in ids.chunks(FOLDER_READ_BATCH) {
        let mut tasks = spawn_folder_reads(http, cap, owner, chunk);
        let mut answered = HashSet::with_capacity(chunk.len());
        while let Some(first) = tasks.join_next().await {
            let mut reads = FolderReads::default();
            let mut next = Some(first);
            while let Some(result) = next {
                if let Ok((id, result)) = result {
                    answered.insert(id);
                    match result {
                        Ok(contents) => reads.contents.push(contents),
                        Err(error) => reads.failures.push((id, error)),
                    }
                }
                next = tasks.try_join_next();
            }
            deliver(reads);
        }
        // a panicked read task answers nothing: failed
        let failures: Vec<_> = chunk
            .iter()
            .filter(|id| !answered.contains(id))
            .map(|id| (*id, FetchError::new(FetchFailure::Fatal, None)))
            .collect();
        if !failures.is_empty() {
            deliver(FolderReads {
                failures,
                ..Default::default()
            });
        }
    }
}

fn parse_item_reply(doc: &Llsd, id: Uuid, owner: Uuid) -> Result<InvItem, &'static str> {
    let record = if doc.has("item_id") {
        doc
    } else if doc["_embedded"]["item"]["item_id"].as_uuid() == id {
        &doc["_embedded"]["item"]
    } else {
        doc["_embedded"]["items"]
            .as_map()
            .and_then(|items| items.get(&id.to_string()))
            .ok_or("AIS item response has no matching record")?
    };
    let item = item(record, owner)?;
    if item.id != id {
        return Err("mismatched AIS item");
    }
    Ok(item)
}

pub async fn fetch_items(http: &reqwest::Client, cap: &str, owner: Uuid, ids: &[Uuid]) -> Result<Vec<InvItem>, &'static str> {
    let reads = read_items(http, cap, owner, ids).await;
    if reads.missing.is_empty() && reads.failed.is_empty() {
        Ok(reads.items)
    } else {
        Err("AIS inventory read failed")
    }
}

/// Each item's own outcome: one item gone from the server must not hide
/// the others read with it.
#[derive(Debug, Default, PartialEq)]
pub struct ItemReads {
    pub items: Vec<InvItem>,
    /// Answered 404 or 410: the item does not exist (a broken link's original).
    pub missing: Vec<Uuid>,
    /// Network error, other status, unreadable answer: proves nothing.
    pub failed: Vec<Uuid>,
    /// The overloaded AIS item capability should pause before starting another read.
    pub overload_pause: Option<std::time::Duration>,
}

/// One HTTP attempt. The session queue owns admission and retry pacing so
/// an unavailable original cannot hold an active slot through nested retries.
pub(crate) async fn read_one_item(http: &reqwest::Client, cap: &str, owner: Uuid, id: Uuid) -> ItemReads {
    let mut result = ItemReads::default();
    let url = format!("{}/item/{id}", cap.trim_end_matches('/'));
    let state = TryState::default();
    match tokio::time::timeout(
        TREE_TIMEOUT,
        get_with(http, url, TREE_TIMEOUT, 0, 0, Some(&state), InventoryRead::Item),
    )
    .await
    {
        Ok(Ok(doc)) => match parse_item_reply(&doc, id, owner) {
            Ok(item) => result.items.push(item),
            Err(reason) => {
                log::debug!("AIS item {id} response could not be parsed: {reason}");
                result.failed.push(id);
            }
        },
        Ok(Err(FetchError {
            status: Some(404 | 410), ..
        })) => result.missing.push(id),
        Ok(Err(error)) => {
            log::debug!("AIS item {id} read failed: {error}");
            result.failed.push(id);
        }
        Err(_) => {
            log::debug!("AIS item {id} exceeded its 180-second read budget");
            result.failed.push(id);
        }
    }
    use std::sync::atomic::Ordering::Relaxed;
    if state.overloaded.load(Relaxed) {
        result.overload_pause = Some(std::time::Duration::from_secs(state.retry_after_secs.load(Relaxed).max(2)));
    }
    result
}

/// Item reads sent side by side; the chunks of a larger read go one after
/// the other.
pub const ITEM_CHUNK: usize = 16;

/// Bounded parallel reads of single items (AISAPI::FetchItem).
pub async fn read_items(http: &reqwest::Client, cap: &str, owner: Uuid, ids: &[Uuid]) -> ItemReads {
    let mut reads = ItemReads::default();
    for chunk in ids.chunks(ITEM_CHUNK) {
        let mut tasks = tokio::task::JoinSet::new();
        for id in chunk.iter().copied() {
            let http = http.clone();
            let url = format!("{}/item/{id}", cap.trim_end_matches('/'));
            tasks.spawn(async move {
                // (AISAPI::HTTP_TIMEOUT, as every AIS command: an item read
                // always answers, so the viewer's one-read-at-a-time claim
                // (world/inventory.rs ITEM_READ_DEADLINE) outlasts it)
                let read = tokio::time::timeout(TREE_TIMEOUT, crate::caps::get_inventory_item_llsd(&http, &url)).await;
                (id, read.map(|read| read.map(|doc| parse_item_reply(&doc, id, owner).ok())))
            });
        }
        let mut answered = HashSet::new();
        while let Some(result) = tasks.join_next().await {
            let Ok((id, read)) = result else { continue };
            answered.insert(id);
            match read {
                Ok(Ok(Some(item))) => reads.items.push(item),
                Ok(Err(crate::caps::CapsError::Status(404 | 410))) => reads.missing.push(id),
                Ok(Ok(None) | Err(_)) | Err(_) => reads.failed.push(id),
            }
        }
        // a panicked read task answers nothing: failed, asked again
        reads.failed.extend(chunk.iter().filter(|id| !answered.contains(id)));
    }
    reads
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::inventory::operations::{Mutation, Operation, metadata_favorite, mutate};
    use aurora_llsd::{Llsd, llsd_map};
    use std::sync::Arc;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use uuid::Uuid;

    fn id(n: u128) -> Uuid {
        Uuid::from_u128(n)
    }

    /// Every try timed out on its headers and its body, with the longest
    /// waits between them: the bound never cuts off a try `get_with` allows.
    #[test]
    fn a_shallow_walk_reads_bound_leaves_room_for_every_try() {
        let tries = REQUEST_TIMEOUT * 2 * (RETRY_ATTEMPTS + 1);
        let waits: std::time::Duration = (1..=RETRY_ATTEMPTS)
            .map(|attempt| retry_backoff(attempt, Some(std::time::Duration::MAX)))
            .sum();
        assert!(tries + waits < WALK_FOLDER_TOTAL, "{tries:?} + {waits:?}");
    }

    #[tokio::test]
    async fn retry_after_delays_the_failed_read_without_holding_its_sibling() {
        use std::time::Duration;
        use tokio::time::Instant;

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("local test server");
        let url = format!("http://{}", listener.local_addr().expect("address"));
        let (rejected, wait_for_rejection) = tokio::sync::oneshot::channel();
        let server = tokio::spawn(async move {
            let mut rejected = Some(rejected);
            let mut rejected_at = None;
            for path in ["/shallow", "/subtree", "/shallow"] {
                let (mut stream, _) = listener.accept().await.expect("connection");
                let mut request = Vec::new();
                while !request.windows(4).any(|bytes| bytes == b"\r\n\r\n") {
                    let mut buffer = [0; 1024];
                    let length = stream.read(&mut buffer).await.expect("request");
                    assert_ne!(length, 0);
                    request.extend_from_slice(&buffer[..length]);
                }
                assert!(request.starts_with(format!("GET {path} ").as_bytes()));
                if let Some(signal) = rejected.take() {
                    rejected_at = Some(Instant::now());
                    stream
                        .write_all(b"HTTP/1.1 503 Service Unavailable\r\nRetry-After: 2\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                        .await
                        .expect("rejection");
                    signal.send(()).expect("notify sibling");
                } else {
                    if path == "/shallow" {
                        assert!(rejected_at.expect("first rejection").elapsed() >= Duration::from_secs(2));
                    }
                    stream
                        .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                        .await
                        .expect("response");
                }
                crate::test_http::finish(stream);
            }
        });
        let http = crate::test_http_client();
        let timeout = Duration::from_secs(4);
        let shallow_state = TryState::default();
        let subtree_state = TryState::default();
        let shallow = get_with(
            &http,
            format!("{url}/shallow"),
            timeout,
            1,
            0,
            Some(&shallow_state),
            InventoryRead::WalkFolder,
        );
        let subtree = async {
            wait_for_rejection.await.expect("server sent first 503");
            get_with(
                &http,
                format!("{url}/subtree"),
                timeout,
                0,
                0,
                Some(&subtree_state),
                InventoryRead::Subtree,
            )
            .await
        };
        tokio::time::timeout(Duration::from_secs(10), async {
            let (shallow, subtree) = tokio::join!(shallow, subtree);
            assert_eq!(shallow.expect("retry succeeds"), Llsd::Undef);
            assert_eq!(subtree.expect("sibling succeeds"), Llsd::Undef);
            server.await.expect("server");
        })
        .await
        .expect("both independent reads finish");
    }

    fn record(n: u128, folder: bool, kind: i32, favorite: bool) -> Llsd {
        let mut record = llsd_map! {
            "parent_id" => id(1), "name" => format!("Entry {n}"), "favorite" => if favorite { llsd_map! { "toggled" => true } } else { Llsd::Undef }
        };
        record.insert(if folder { "category_id" } else { "item_id" }, id(n));
        if folder {
            record.insert("type_default", -1);
        } else {
            record.insert("type", kind);
            record.insert("inv_type", kind);
            record.insert("permissions", llsd_map! { "owner_id" => id(2) });
        }
        record
    }

    async fn inventory_server(folder: bool, kind: i32) -> (String, tokio::task::JoinHandle<Vec<String>>) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("local test server");
        let url = format!("http://{}", listener.local_addr().expect("address"));
        let task = tokio::spawn(async move {
            let mut favorites = [false; 2];
            let mut requests = Vec::new();
            for _ in 0..7 {
                let (mut socket, _) = tokio::time::timeout(std::time::Duration::from_secs(5), listener.accept())
                    .await
                    .expect("request timeout")
                    .expect("request");
                let mut bytes = Vec::new();
                let (start, len) = loop {
                    let mut buffer = [0; 4096];
                    let n = socket.read(&mut buffer).await.expect("read");
                    assert!(n > 0);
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
                let response = if header.starts_with("PATCH ") {
                    let index = usize::from(header.contains(&id(4).to_string()));
                    let body = aurora_llsd::from_xml(&bytes[start..start + len]).expect("patch");
                    favorites[index] = body["favorite"]["toggled"].as_bool();
                    record(index as u128 + 3, folder, kind, favorites[index])
                } else if header.starts_with("GET ") {
                    let mut records = Llsd::new_map();
                    for n in 3..5 {
                        records.insert(id(n).to_string(), record(n, folder, kind, favorites[n as usize - 3]));
                    }
                    let mut embedded =
                        llsd_map! { "categories" => Llsd::new_map(), "items" => Llsd::new_map(), "links" => Llsd::new_map() };
                    embedded.insert(if folder { "categories" } else { "items" }, records);
                    llsd_map! { "category_id" => id(1), "agent_id" => id(2), "version" => 3, "_embedded" => embedded }
                } else {
                    // The older endpoint omits favorite metadata for every
                    // item, even though AIS has stored both independent flags.
                    let records = (3..5)
                        .map(|n| {
                            let mut record = record(n, folder, kind, false);
                            if let Llsd::Map(map) = &mut record {
                                map.remove("favorite");
                            }
                            record
                        })
                        .collect();
                    let mut parent = llsd_map! { "folder_id" => id(1), "version" => 3 };
                    parent.insert(if folder { "categories" } else { "items" }, Llsd::Array(records));
                    llsd_map! { "folders" => Llsd::Array(vec![parent]) }
                };
                requests.push(header);
                let body = aurora_llsd::to_xml(&response);
                socket
                    .write_all(
                        format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: application/llsd+xml\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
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
        (url, task)
    }

    #[tokio::test]
    async fn mutation_readback_stops_before_the_next_chunk_after_a_refusal() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("local test server");
        let cap = format!("http://{}", listener.local_addr().expect("address"));
        let last = id(FOLDER_READ_BATCH as u128 + 1);
        let requested_last = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let seen = requested_last.clone();
        let server = tokio::spawn(async move {
            while let Ok((mut socket, _)) = listener.accept().await {
                let mut request = Vec::new();
                while !request.windows(4).any(|bytes| bytes == b"\r\n\r\n") {
                    let mut buffer = [0; 1024];
                    match socket.read(&mut buffer).await {
                        Ok(n) if n > 0 => request.extend_from_slice(&buffer[..n]),
                        _ => break,
                    }
                }
                if String::from_utf8_lossy(&request).contains(&format!("/category/{last}/children")) {
                    seen.store(true, std::sync::atomic::Ordering::Relaxed);
                }
                let _ = socket
                    .write_all(b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                    .await;
                crate::test_http::finish(socket);
            }
        });

        let folders: Vec<_> = (1..=FOLDER_READ_BATCH as u128 + 1).map(id).collect();
        let error = tokio::time::timeout(
            std::time::Duration::from_secs(5),
            fetch_folders(&crate::test_http_client(), &cap, id(100), &folders),
        )
        .await
        .expect("readback settled")
        .expect_err("the first chunk was refused");
        assert_eq!(error, FetchError::status_of(403));
        assert!(!requested_last.load(std::sync::atomic::Ordering::Relaxed));
        server.abort();
    }

    #[tokio::test]
    async fn a_refused_folder_does_not_discard_a_successful_sibling() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("local test server");
        let cap = format!("http://{}", listener.local_addr().expect("address"));
        let server = tokio::spawn(async move {
            let mut requests = Vec::new();
            for _ in 0..2 {
                let (mut socket, _) = listener.accept().await.expect("connection");
                let mut request = Vec::new();
                while !request.windows(4).any(|bytes| bytes == b"\r\n\r\n") {
                    let mut buffer = [0; 1024];
                    let n = socket.read(&mut buffer).await.expect("read");
                    assert_ne!(n, 0);
                    request.extend_from_slice(&buffer[..n]);
                }
                requests.push((socket, request));
            }
            // The refusal reaches the client before the valid reply.
            let good = format!("/category/{}/children", id(1));
            requests.sort_by_key(|(_, bytes)| String::from_utf8_lossy(bytes).contains(&good));
            let (mut refused, request) = requests.remove(0);
            assert!(String::from_utf8_lossy(&request).contains(&format!("/category/{}/children", id(4))));
            refused
                .write_all(b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                .await
                .expect("refusal");
            crate::test_http::finish(refused);
            let (mut accepted, request) = requests.remove(0);
            assert!(String::from_utf8_lossy(&request).contains(&good));
            let body = aurora_llsd::to_xml(&snapshot(vec![record(3, false, 1, false)]));
            let header = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/llsd+xml\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            accepted.write_all(header.as_bytes()).await.expect("header");
            accepted.write_all(&body).await.expect("body");
            crate::test_http::finish(accepted);
        });
        let http = crate::test_http_client();
        let mut reads = FolderReads::default();
        tokio::time::timeout(
            std::time::Duration::from_secs(5),
            read_folders(&http, &cap, id(2), &[id(4), id(1)], |ready| {
                reads.contents.extend(ready.contents);
                reads.failures.extend(ready.failures);
            }),
        )
        .await
        .expect("independent folder results");
        assert_eq!(reads.contents.len(), 1);
        assert_eq!(reads.contents[0].folder_id, id(1));
        assert_eq!(reads.failures, [(id(4), FetchError::status_of(403))]);
        server.await.expect("server");
    }

    #[tokio::test]
    async fn adding_a_second_favorite_keeps_the_first_in_the_same_folder() {
        for (folder, kind) in [(false, 1), (false, 3), (false, 5), (false, 6), (false, 10), (true, -1)] {
            let (url, server) = inventory_server(folder, kind).await;
            for (target, favorite, expected) in [(3, true, [true, false]), (4, true, [true, true]), (3, false, [false, true])] {
                let result = mutate(
                    &crate::test_http_client(),
                    &url,
                    &format!("{url}/legacy"),
                    id(2),
                    Mutation {
                        operations: vec![Operation::Patch {
                            id: id(target),
                            folder,
                            body: metadata_favorite(favorite),
                        }],
                        refresh: vec![id(1)],
                        ..Default::default()
                    },
                )
                .await
                .expect("confirmed favorite");
                for (index, target) in [id(3), id(4)].into_iter().enumerate() {
                    let actual = if folder {
                        result.contents[0].folders.iter().find(|f| f.id == target).expect("folder").favorite
                    } else {
                        result.contents[0].items.iter().find(|it| it.id == target).expect("item").favorite
                    };
                    assert_eq!(actual, expected[index], "a later change must preserve the other favorite");
                }
            }
            // A fresh reader has no mutation acknowledgments to overlay. This
            // is also what a manual refresh or the next login must observe.
            let refreshed = fetch_folders(&crate::test_http_client(), &url, id(2), &[id(1)])
                .await
                .expect("fresh AIS snapshot");
            if folder {
                assert_eq!(
                    refreshed[0].folders.iter().filter(|f| f.favorite).map(|f| f.id).collect::<Vec<_>>(),
                    vec![id(4)]
                );
            } else {
                assert_eq!(
                    refreshed[0]
                        .items
                        .iter()
                        .filter(|it| it.favorite)
                        .map(|it| it.id)
                        .collect::<Vec<_>>(),
                    vec![id(4)]
                );
            }
            let requests = server.await.expect("requests");
            assert_eq!(requests.len(), 7);
            assert!(requests.iter().all(|line| !line.starts_with("POST ")));
        }
    }

    fn snapshot(records: Vec<Llsd>) -> Llsd {
        let mut items = Llsd::new_map();
        for record in records {
            items.insert(record["item_id"].as_uuid().to_string(), record);
        }
        llsd_map! { "category_id" => id(1), "agent_id" => id(2), "version" => 3,
        "_embedded" => llsd_map! { "categories" => Llsd::new_map(), "items" => items, "links" => Llsd::new_map() } }
    }

    #[test]
    fn complete_ais_records_clear_missing_favorites_and_resolve_link_targets() {
        let mut original = record(4, false, 1, false);
        if let Llsd::Map(map) = &mut original {
            map.remove("favorite");
        }
        let mut link = record(3, false, 24, false);
        link.insert("linked_id", id(4));
        link.insert("asset_id", id(99)); // linked_id takes precedence.
        link.insert("_embedded", llsd_map! { "item" => original });
        if let Llsd::Map(map) = &mut link {
            map.remove("permissions");
        }
        let result = parse_folder(&snapshot(vec![link]), id(1), id(2)).expect("linked original");
        assert_eq!(result.items.len(), 2);
        let original = result.items.iter().find(|it| it.id == id(4)).expect("original");
        assert!(!original.favorite);
        assert!(original.favorite_known);
        let link = result.items.iter().find(|it| it.id == id(3)).expect("link");
        assert_eq!(link.asset_id, id(4));
        assert_eq!(link.owner, id(2));
    }

    #[test]
    fn partial_or_mismatched_ais_snapshots_never_replace_inventory() {
        let valid = snapshot(vec![record(3, false, 1, true)]);
        for key in ["items", "categories", "links"] {
            let mut doc = valid.clone();
            let mut embedded = doc["_embedded"].as_map().expect("map").clone();
            embedded.remove(key);
            doc.insert("_embedded", Llsd::Map(embedded));
            assert!(parse_folder(&doc, id(1), id(2)).is_err());
        }
        assert!(parse_folder(&valid, id(99), id(2)).is_err());
        assert!(parse_folder(&valid, id(1), id(99)).is_err());
        let mut wrong_parent = record(3, false, 1, true);
        wrong_parent.insert("parent_id", id(99));
        assert!(parse_folder(&snapshot(vec![wrong_parent]), id(1), id(2)).is_err());
        assert!(item(&llsd_map! { "item_id" => id(3) }, id(2)).is_err());
        for value in [Llsd::new_map(), Llsd::from("invalid metadata")] {
            let mut malformed = record(3, false, 1, true);
            malformed.insert("favorite", value);
            assert!(parse_folder(&snapshot(vec![malformed]), id(1), id(2)).is_err());
        }
    }

    #[test]
    fn ais_fetched_objects_accept_null_parents_and_omitted_inventory_types() {
        let mut doc = record(3, false, 6, false);
        doc.insert("parent_id", Uuid::nil());
        if let Llsd::Map(map) = &mut doc {
            map.remove("inv_type");
        }
        let parsed = parse_item_reply(&doc, id(3), id(2)).expect("real orphan object");
        assert_eq!(parsed.id, id(3));
        assert_eq!(parsed.owner, id(2));
        assert!(parsed.parent.is_nil());
        assert_eq!((parsed.asset_type, parsed.inv_type), (6, 6));
        assert!(parse_item_reply(&llsd_map! { "item_id" => id(3), "error" => "not found" }, id(3), id(2)).is_err());
        assert!(
            parse_folder(&snapshot(vec![doc.clone()]), id(1), id(2)).is_ok(),
            "AISUpdate recovers null-parent children too"
        );
        doc.insert("parent_id", id(99));
        assert!(
            parse_folder(&snapshot(vec![doc]), id(1), id(2)).is_err(),
            "unrelated non-null parents are still rejected"
        );
    }

    #[test]
    fn ais_single_item_reads_accept_matching_embedded_records_without_adopting_other_items() {
        let doc = record(3, false, 6, false);
        for reply in [
            doc.clone(),
            llsd_map! { "_embedded" => llsd_map! { "item" => doc.clone() } },
            llsd_map! { "_embedded" => llsd_map! { "items" => llsd_map! { id(3).to_string() => doc.clone() } } },
        ] {
            assert_eq!(parse_item_reply(&reply, id(3), id(2)).expect("matching record").id, id(3));
            assert!(parse_item_reply(&reply, id(4), id(2)).is_err());
        }
    }

    #[tokio::test]
    async fn ais_background_item_fetch_keeps_a_valid_orphan_when_another_record_is_missing() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("local server");
        let url = format!("http://{}", listener.local_addr().expect("address"));
        let server = tokio::spawn(async move {
            for _ in 0..2 {
                let (mut socket, _) = tokio::time::timeout(std::time::Duration::from_secs(5), listener.accept())
                    .await
                    .expect("timeout")
                    .expect("accept");
                let mut bytes = Vec::new();
                while !bytes.windows(4).any(|b| b == b"\r\n\r\n") {
                    let mut buf = [0; 1024];
                    let n = socket.read(&mut buf).await.expect("read");
                    assert!(n > 0);
                    bytes.extend_from_slice(&buf[..n]);
                }
                let request = String::from_utf8_lossy(&bytes);
                let mut doc = if request.lines().next().expect("request").contains(&id(3).to_string()) {
                    record(3, false, 6, false)
                } else {
                    llsd_map! { "item_id" => id(4), "error" => "not found" }
                };
                if doc.has("name") {
                    doc.insert("parent_id", Uuid::nil());
                    if let Llsd::Map(map) = &mut doc {
                        map.remove("inv_type");
                    }
                }
                let body = aurora_llsd::to_xml(&doc);
                let response = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/llsd+xml\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    String::from_utf8_lossy(&body)
                );
                socket.write_all(response.as_bytes()).await.expect("response");
                crate::test_http::finish(socket);
            }
        });
        let reads = read_items(&crate::test_http_client(), &url, id(2), &[id(3), id(4)]).await;
        let items = reads.items;
        let failed = reads.failed;
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].id, id(3));
        assert!(items[0].parent.is_nil());
        assert_eq!(items[0].inv_type, 6);
        assert_eq!(failed, vec![id(4)]);
        server.await.expect("server finished");
    }

    #[test]
    fn ais_refresh_retains_broken_links_and_the_folders_own_metadata() {
        let mut link = record(3, false, 24, false);
        link.insert("linked_id", id(99));
        link.insert(
            "_embedded",
            llsd_map! { "item" => llsd_map! { "item_id" => id(99), "error" => "not found" } },
        );
        let mut doc = snapshot(vec![link]);
        doc.insert("parent_id", id(100));
        doc.insert("name", "Folder");
        doc.insert("favorite", llsd_map! { "toggled" => true });
        let contents = parse_folder(&doc, id(1), id(2)).expect("folder with a broken link");
        assert_eq!(contents.items.len(), 1);
        assert_eq!(contents.items[0].asset_id, id(99));
        assert!(contents.folders.iter().any(|f| f.id == id(1) && f.favorite && f.favorite_known));
    }

    /// A folder `n` under `parent`, listing `folders` and one item `n + 1`;
    /// without `_embedded` when `complete` is false (cut by the depth limit).
    fn tree_folder(n: u128, parent: u128, folders: Vec<Llsd>, complete: bool) -> Llsd {
        let mut doc = llsd_map! { "category_id" => id(n), "parent_id" => id(parent), "agent_id" => id(2),
        "name" => format!("Folder {n}"), "type_default" => -1, "version" => 7 };
        if complete {
            let mut item = record(n + 1, false, 1, false);
            item.insert("parent_id", id(n));
            let mut items = Llsd::new_map();
            items.insert(id(n + 1).to_string(), item);
            let mut categories = Llsd::new_map();
            for folder in folders {
                categories.insert(folder["category_id"].as_uuid().to_string(), folder);
            }
            doc.insert(
                "_embedded",
                llsd_map! { "categories" => categories, "items" => items, "links" => Llsd::new_map() },
            );
        }
        doc
    }

    fn tree() -> Llsd {
        let nested = tree_folder(30, 10, Vec::new(), true);
        let first = tree_folder(10, 1, vec![nested], true);
        let cut = tree_folder(20, 1, Vec::new(), false);
        tree_folder(1, 100, vec![first, cut], true)
    }

    fn fetched(contents: &[FolderContents]) -> Vec<Uuid> {
        contents.iter().map(|c| c.folder_id).collect()
    }

    #[test]
    fn recursive_ais_reads_snapshot_every_complete_folder_parents_first() {
        let contents = parse_tree_reply(&tree(), id(2), id(1), &[], MAX_FOLDER_DEPTH).expect("recursive reply");
        // the folder cut short stays listed by its parent, unfetched
        assert_eq!(fetched(&contents), [id(1), id(10), id(30)]);
        assert!(contents[0].folders.iter().any(|f| f.id == id(20)));
        assert_eq!(contents[2].items[0].id, id(31));
        // AISUpdate::parseCategory: no snapshot below the requested depth
        let shallow = parse_tree_reply(&tree(), id(2), id(1), &[], 1).expect("depth 1");
        assert_eq!(fetched(&shallow), [id(1), id(10)]);
        let mut broken = tree();
        broken.insert("agent_id", id(99));
        assert!(parse_tree_reply(&broken, id(2), id(1), &[], MAX_FOLDER_DEPTH).is_err());
    }

    #[test]
    fn subset_ais_reads_keep_the_requested_subtrees_only() {
        let contents = parse_tree_reply(&tree(), id(2), id(1), &[id(10), id(20)], MAX_FOLDER_DEPTH).expect("subset");
        // the parent is no snapshot of its own; 20 came back incomplete
        assert_eq!(fetched(&contents), [id(10), id(30)]);
        assert!(parse_tree_reply(&tree(), id(2), id(99), &[id(10)], MAX_FOLDER_DEPTH).is_err());
    }

    #[tokio::test]
    async fn a_transient_ais_failure_is_retried_before_the_read_fails() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("local test server");
        let url = format!("http://{}", listener.local_addr().expect("address"));
        let server = tokio::spawn(async move {
            let mut statuses = vec!["503 Service Unavailable", "429 Too Many Requests", "200 OK"];
            let mut seen = 0;
            while let Some(status) = statuses.first().copied() {
                let (mut socket, _) = tokio::time::timeout(std::time::Duration::from_secs(5), listener.accept())
                    .await
                    .expect("request timeout")
                    .expect("request");
                let mut buffer = [0u8; 2048];
                let _ = socket.read(&mut buffer).await.expect("read");
                seen += 1;
                let (header, body) = if status == "200 OK" {
                    let body = aurora_llsd::to_xml(&snapshot(vec![record(3, false, 1, false)]));
                    (
                        format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: application/llsd+xml\r\nContent-Length: {}\r\nRetry-After: 0\r\nConnection: close\r\n\r\n",
                            body.len()
                        ),
                        body,
                    )
                } else {
                    (
                        format!("HTTP/1.1 {status}\r\nContent-Length: 0\r\nRetry-After: 0\r\nConnection: close\r\n\r\n"),
                        Vec::new(),
                    )
                };
                socket.write_all(header.as_bytes()).await.expect("header");
                socket.write_all(&body).await.expect("body");
                statuses.remove(0);
            }
            seen
        });
        let contents = fetch_tree(&crate::test_http_client(), &url, id(2), id(1), &[], 0)
            .await
            .expect("a throttled or unavailable AIS read is retried");
        assert_eq!(fetched(&contents), [id(1)]);
        assert_eq!(server.await.expect("server"), 3, "two failures and the successful read");
    }

    /// When a subtree read's whole time runs out, the reason decides the
    /// walk's answer: an overload waits (503), a server still on its answer
    /// for a folder's timeout is a timeout (read in parts), anything else
    /// (between attempts, a transport error's backoff) keeps the backoff.
    #[test]
    fn a_subtree_read_out_of_time_gives_its_reason() {
        let state = TryState::default();
        assert_eq!(
            state.out_of_time(),
            FetchError::new(FetchFailure::Transient, None),
            "between attempts"
        );
        let sent = std::time::Instant::now();
        state.sending(Some(sent));
        assert!(!state.out_of_time_at(sent).timed_out, "an attempt just sent is no timeout");
        assert_eq!(
            state.out_of_time_at(sent + REQUEST_TIMEOUT),
            FetchError::timeout(),
            "the server kept the attempt waiting"
        );
        state.overloaded.store(true, std::sync::atomic::Ordering::Relaxed);
        assert_eq!(
            state.out_of_time(),
            FetchError::new(FetchFailure::Transient, Some(503)),
            "an overload waits"
        );
    }

    /// A server that takes the request and never answers gives a timeout,
    /// and the attempt is no longer marked in progress.
    #[tokio::test]
    async fn an_unanswered_attempt_is_a_timeout() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("local test server");
        let url = format!("http://{}", listener.local_addr().expect("address"));
        let server = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.expect("request");
            let mut buffer = [0u8; 2048];
            let _ = socket.read(&mut buffer).await;
            // (holds the connection, never answers)
            tokio::time::sleep(std::time::Duration::from_secs(5)).await;
        });
        let state = TryState::default();
        let error = get_with(
            &crate::test_http_client(),
            url,
            std::time::Duration::from_millis(300),
            0,
            0,
            Some(&state),
            InventoryRead::Subtree,
        )
        .await
        .expect_err("never answered");
        assert_eq!(error, FetchError::timeout());
        assert!(state.sending.lock().expect("state").is_none(), "no attempt left in progress");
        server.abort();
    }

    /// A refused connection is a transport error, never a timeout: the walk
    /// keeps its backoff.
    #[tokio::test]
    async fn a_refused_connection_is_no_timeout() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("local port");
        let url = format!("http://{}", listener.local_addr().expect("address"));
        drop(listener);
        let state = TryState::default();
        // (no retry: the backoff's waits would only slow the test)
        let error = get_with(
            &crate::test_http_client(),
            url,
            std::time::Duration::from_secs(5),
            0,
            0,
            Some(&state),
            InventoryRead::Subtree,
        )
        .await
        .expect_err("refused");
        assert_eq!(error.kind, FetchFailure::Transient);
        assert!(!error.timed_out);
        assert!(state.sending.lock().expect("state").is_none());
    }

    #[tokio::test]
    async fn a_forbidden_reply_is_reported_as_too_big_and_not_retried() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("local test server");
        let url = format!("http://{}", listener.local_addr().expect("address"));
        let server = tokio::spawn(async move {
            let (mut socket, _) = tokio::time::timeout(std::time::Duration::from_secs(5), listener.accept())
                .await
                .expect("request timeout")
                .expect("request");
            let mut buffer = [0u8; 2048];
            let _ = socket.read(&mut buffer).await.expect("read");
            socket
                .write_all(b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                .await
                .expect("response");
            1
        });
        let error = fetch_tree(&crate::test_http_client(), &url, id(2), id(1), &[], 0)
            .await
            .expect_err("a folder over the limit is refused");
        assert_eq!(error.kind, FetchFailure::TooBig);
        assert_eq!(error.status, Some(403));
        assert_eq!(server.await.expect("server"), 1, "a hard limit is not hammered with retries");
    }

    #[tokio::test]
    async fn an_overloaded_session_item_returns_after_one_attempt_with_its_retry_hint() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("local test server");
        let url = format!("http://{}", listener.local_addr().expect("address"));
        let server = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.expect("request");
            let mut request = Vec::new();
            while !request.windows(4).any(|bytes| bytes == b"\r\n\r\n") {
                let mut buffer = [0; 1024];
                let n = socket.read(&mut buffer).await.expect("read");
                assert_ne!(n, 0);
                request.extend_from_slice(&buffer[..n]);
            }
            socket
                .write_all(b"HTTP/1.1 503 Service Unavailable\r\nRetry-After: 27\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                .await
                .expect("response");
            crate::test_http::finish(socket);
            listener
        });
        let http = crate::test_http_client();
        let result = tokio::time::timeout(std::time::Duration::from_secs(4), read_one_item(&http, &url, id(2), id(3)))
            .await
            .expect("the reader returns before retrying");
        let _listener = server.await.expect("server");
        assert_eq!(result.failed, [id(3)]);
        assert!(result.missing.is_empty());
        assert_eq!(result.overload_pause, Some(std::time::Duration::from_secs(27)));
    }

    #[tokio::test]
    async fn a_deleted_item_does_not_fail_the_items_read_with_it() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("local test server");
        let url = format!("http://{}", listener.local_addr().expect("address"));
        let server = tokio::spawn(async move {
            for _ in 0..3 {
                let (mut socket, _) = tokio::time::timeout(std::time::Duration::from_secs(5), listener.accept())
                    .await
                    .expect("request timeout")
                    .expect("request");
                let mut bytes = Vec::new();
                while !bytes.windows(4).any(|b| b == b"\r\n\r\n") {
                    let mut buffer = [0; 1024];
                    let n = socket.read(&mut buffer).await.expect("read");
                    assert!(n > 0);
                    bytes.extend_from_slice(&buffer[..n]);
                }
                let request = String::from_utf8_lossy(&bytes).into_owned();
                let (status, body) = if request.contains(&id(3).to_string()) {
                    ("200 OK", aurora_llsd::to_xml(&record(3, false, 5, false)))
                } else if request.contains(&id(5).to_string()) {
                    ("404 Not Found", Vec::new())
                } else {
                    ("500 Internal Server Error", Vec::new())
                };
                let header = format!(
                    "HTTP/1.1 {status}\r\nContent-Type: application/llsd+xml\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                socket.write_all(header.as_bytes()).await.expect("header");
                socket.write_all(&body).await.expect("body");
                crate::test_http::finish(socket);
            }
        });
        let reads = read_items(&crate::test_http_client(), &url, id(2), &[id(3), id(5), id(6)]).await;
        server.await.expect("server");
        assert_eq!(reads.items.iter().map(|it| it.id).collect::<Vec<_>>(), [id(3)]);
        assert_eq!(reads.missing, [id(5)], "404: a broken link's original");
        assert_eq!(reads.failed, [id(6)], "a server error proves nothing");
        assert!(
            fetch_items(&crate::test_http_client(), "http://127.0.0.1:9", id(2), &[id(3)])
                .await
                .is_err(),
            "the all-or-nothing read still fails"
        );
    }
}

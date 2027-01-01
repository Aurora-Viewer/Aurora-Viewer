// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   llcorehttp/_httpoprequest.cpp, llcorehttp/_httppolicy.cpp,
//   llcorehttp/httpcommon.cpp, newview/llappcorehttp.cpp,
//   newview/llappcorehttp.h, newview/llmeshrepository.cpp,
//   newview/llmeshrepository.h, newview/lltexturefetch.cpp,
//   newview/lltexturefetch.h, llmessage/llassetstorage.cpp
//     Copyright (C) 2010-2014, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Prioritised, concurrency-limited HTTP fetcher for assets (textures,
//! meshes, materials). Results are delivered on a crossbeam channel so the
//! render thread can poll them without blocking.
//!
//! Requests follow Firestorm's llcorehttp GET (indra/llcorehttp/
//! _httpoprequest.cpp, _httppolicy.cpp, httpcommon.cpp, originally LGPL 2.1):
//! `Range: bytes=a-b` (or `bytes=a-` when open), no transparent content
//! decoding, up to 10 redirects, and the same retry policy (5 retries of
//! 499–599 statuses and transport errors, 1 s doubling backoff capped at
//! 20 s, `Retry-After` honoured below 30 s).

use crate::AssetConnections;
use crate::fetch_hosts::{AssetClients, Bounded, HostLimits, bounded_host};
use crate::fetch_pace::{self, Answer, Pace};
use crate::http_body::{self, BodyError};
use crate::probe::{self, HttpKind};
use crate::stats::NetStats;
use std::cmp::Ordering as CmpOrdering;
use std::collections::{BinaryHeap, HashMap};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use tokio::sync::{Semaphore, mpsc};
use tokio::time::Instant as Deadline;

/// Requests to the appearance service (the bakes) under way at once at
/// most, whatever the pace (`fetch_pace.rs`) lets the asset CDN have: it
/// is Linden Lab's own service, not a CDN, and the 24 of before were never
/// its limit (a few hundred bakes in a whole crowd).
const BAKE_SLOTS: usize = 24;

/// High four bits of the viewer's keys for originals requested by Object
/// Export. A normal texture request can use the same URL and Accept header.
pub const FETCH_KIND_EXPORT: u64 = 8 << 60;

fn export_original(key: u64) -> bool {
    key & (0xF << 60) == FETCH_KIND_EXPORT
}

/// Bound each direct download before the exporter sees it. Even an
/// uncompressed 2048 × 2048 RGBA image takes only half this many bytes.
pub const MAX_EXPORT_ORIGINAL_BYTES: usize = 32 * 1024 * 1024;

/// A bake from the appearance service: `…/texture/<avatar>/<bake>/<id>`,
/// with no query (the CDN's assets always have one, `?texture_id=…`).
fn is_bake(url: &str) -> bool {
    !url.contains('?') && url.contains("/texture/")
}

/// Trial (AURORA_TEXTURE_TRACE of the viewer): told the key of each reply as
/// its last byte arrives.
pub static ON_REPLY: std::sync::OnceLock<fn(u64)> = std::sync::OnceLock::new();

/// The pace shared by the dispatcher and the requests' attempts, and when
/// its limit was last logged.
struct Paced {
    pace: parking_lot::Mutex<Pace>,
    /// An answer raised the limit: the dispatcher has room again.
    more: tokio::sync::Notify,
    logged: parking_lot::Mutex<(Instant, usize)>,
}

/// How long after the last change of the mode the log names it: a slider
/// being dragged goes through many numbers.
const MODE_LOG_DELAY: Duration = Duration::from_secs(1);

impl Paced {
    fn new(mode: AssetConnections) -> Paced {
        let pace = Pace::new(mode.fixed(), Instant::now());
        let limit = pace.limit();
        Paced {
            pace: parking_lot::Mutex::new(pace),
            more: tokio::sync::Notify::new(),
            logged: parking_lot::Mutex::new((Instant::now(), limit)),
        }
    }

    /// The pace of another mode, from its start.
    fn restart(&self, mode: AssetConnections) {
        let Paced { pace, logged, .. } = Paced::new(mode);
        *self.pace.lock() = pace.into_inner();
        *self.logged.lock() = logged.into_inner();
    }

    fn answer(&self, a: Answer) {
        let now = Instant::now();
        let mut pace = self.pace.lock();
        let before = pace.limit();
        let changed = pace.answer(a, now);
        if pace.limit() > before {
            self.more.notify_one();
        }
        if !changed {
            return;
        }
        // (the limit as it moves, every 2 s at most)
        let mut logged = self.logged.lock();
        if now.duration_since(logged.0) >= Duration::from_secs(2) && pace.limit() != logged.1 {
            *logged = (now, pace.limit());
            log::info!(
                "asset fetch: {} requests at once (first byte in {:.0} ms when idle)",
                pace.limit(),
                pace.baseline_ms().unwrap_or(0.0)
            );
        }
    }
}

/// Byte range of a request (`end` inclusive, None = up to the end).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ByteRange {
    pub start: u64,
    pub end: Option<u64>,
}

impl ByteRange {
    /// `Range` header value, formatted like llcorehttp (`bytes=%lu-%lu` or
    /// `bytes=%lu-`).
    pub fn header(&self) -> String {
        match self.end {
            Some(end) => format!("bytes={}-{end}", self.start),
            None => format!("bytes={}-", self.start),
        }
    }

    /// Number of bytes asked for (None when open-ended).
    pub fn requested_len(&self) -> Option<u64> {
        self.end.map(|end| end.saturating_sub(self.start) + 1)
    }
}

/// Where a request waits. Firestorm gives each kind of asset its own
/// connections (`LLAppCoreHttp::init_data`, llappcorehttp.cpp: 12 for the
/// assets, 8 for the textures, 8 for the meshes), so an animation never
/// waits behind a region's meshes. Here they share one pool and the urgent
/// lane goes first: it waits for the next slot to free up, a few
/// milliseconds with 24 requests under way. Slots kept for it were tried
/// and left out: idle once its few requests were served, they slowed a
/// whole arrival by a sixth (the 4 of 24 the bulk could not take).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default)]
pub enum Lane {
    /// Meshes and textures, ordered together by their size on screen.
    #[default]
    Bulk,
    /// Small assets something waits on: the sky, animations, sounds,
    /// materials, our own bakes, a window's image or landmark.
    Urgent,
}

#[derive(Debug, Clone)]
pub struct FetchRequest {
    /// Caller-defined key, echoed in the result. The prefix
    /// [`FETCH_KIND_EXPORT`] is reserved for bounded original downloads.
    pub key: u64,
    pub url: String,
    pub range: Option<ByteRange>,
    /// Higher is more urgent, within its lane.
    pub priority: f32,
    pub lane: Lane,
    pub accept: &'static str,
}

#[derive(Debug)]
pub struct FetchResult {
    pub key: u64,
    /// Final HTTP status (0 when no response was received).
    pub status: u16,
    /// Whole resource was returned (no further ranges available). A guess
    /// after a 206 that does not state the total size (`body_extent`).
    pub complete: bool,
    /// Size of the resource, when the server stated it (`stated_size`).
    pub total: Option<u64>,
    /// Position of the first returned byte in the resource: the
    /// `Content-Range` start of a 206 (the requested start when the header
    /// is missing, as LLTextureFetchWorker::callbackHttpGet assumes), 0 for
    /// a whole-resource 200.
    pub offset: u64,
    /// The body, or a description of the failure: HTTP status, error kind,
    /// host and attempts. It never contains the URL path or query (asset
    /// URLs are capabilities, which are secrets).
    pub data: Result<Vec<u8>, String>,
    /// A queued request or an export's next attempt was cancelled
    /// ([`Fetcher::cancel`]). The error in `data` is no failure of the asset.
    pub cancelled: bool,
}

impl FetchResult {
    /// The answer when cancellation prevents sending an attempt.
    fn cancelled(key: u64) -> FetchResult {
        FetchResult {
            key,
            status: 0,
            complete: false,
            total: None,
            offset: 0,
            data: Err("request cancelled".to_owned()),
            cancelled: true,
        }
    }
}

/// Retry policy of llcorehttp (HttpPolicy::retryOp).
#[derive(Debug, Clone, Copy)]
pub struct RetryPolicy {
    /// Retries after the first attempt (HTTP_RETRY_COUNT_DEFAULT).
    pub retries: u32,
    /// First delay, doubled at each retry (HTTP_RETRY_BACKOFF_MIN_DEFAULT).
    pub backoff_min: Duration,
    /// Longest delay: HTTP_RETRY_BACKOFF_MAX_DEFAULT clamped to
    /// HTTP_RETRY_BACKOFF_MAX when request options are given, as they are
    /// for every asset fetch.
    pub backoff_max: Duration,
}

impl RetryPolicy {
    pub const FIRESTORM: RetryPolicy = RetryPolicy {
        retries: 5,
        backoff_min: Duration::from_secs(1),
        backoff_max: Duration::from_secs(20),
    };

    /// Delay before retry number `retry` (0-based). A `Retry-After` of 1 to
    /// 29 seconds replaces the backoff, as in HttpPolicy::retryOp.
    pub fn delay(&self, retry: u32, retry_after: Option<u64>) -> Duration {
        if let Some(secs) = retry_after
            && secs > 0
            && secs < 30
        {
            return Duration::from_secs(secs);
        }
        let factor = if retry <= 10 { 1u32 << retry } else { 1024 };
        self.backoff_min.saturating_mul(factor).min(self.backoff_max)
    }
}

/// HTTP statuses llcorehttp retries (HttpStatus::isRetryable: 499 to 599).
pub fn status_retryable(status: u16) -> bool {
    (499..=599).contains(&status)
}

/// What a received status means for an asset request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StatusClass {
    /// 2xx: data.
    Success,
    /// 416: the range starts past the end; LLTextureFetchWorker accepts
    /// the data it already has as complete.
    RangeNotSatisfiable,
    /// 499–599: retried.
    Retryable,
    /// Anything else (404 missing asset, 403, unfollowed 3xx…).
    Failed,
}

/// An asset the asset server does not have: 404, and 403, which the asset
/// CDN (an object store) answers for a key it does not hold. The Legacy
/// Viewer gets the same 403 for the same ids and gives up on them
/// (LLTextureFetchWorker, WAIT_HTTP_REQ: "abort: fail harder"; LLAssetStorage
/// does not retry a failed asset either): the fetchers treat it as missing,
/// not as a transient error asked again every few seconds (#1859).
pub fn asset_missing(status: u16) -> bool {
    matches!(status, 403 | 404)
}

pub fn classify_status(status: u16) -> StatusClass {
    match status {
        200..=299 => StatusClass::Success,
        416 => StatusClass::RangeNotSatisfiable,
        s if status_retryable(s) => StatusClass::Retryable,
        _ => StatusClass::Failed,
    }
}

/// Parsed `Content-Range: bytes first-last/total` (total may be `*`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ContentRange {
    pub first: u64,
    pub last: u64,
    pub total: Option<u64>,
}

pub fn parse_content_range(value: &str) -> Option<ContentRange> {
    let rest = value.trim().strip_prefix("bytes")?.trim_start();
    let (span, total) = rest.split_once('/')?;
    let (first, last) = span.trim().split_once('-')?;
    let first = first.trim().parse().ok()?;
    let last = last.trim().parse().ok()?;
    if last < first {
        return None;
    }
    let total = match total.trim() {
        "*" => None,
        t => Some(t.parse().ok()?),
    };
    Some(ContentRange { first, last, total })
}

/// Offset and completeness of a successful body
/// (LLTextureFetchWorker::callbackHttpGet): a 200 is the whole resource
/// whatever range was asked; a 206 is complete when it ends at the total
/// size, or when it is shorter than what was asked.
pub fn body_extent(status: u16, range: Option<ByteRange>, content_range: Option<ContentRange>, body_len: u64) -> (u64, bool) {
    let Some(range) = range.filter(|_| status == 206) else {
        return (0, true);
    };
    let offset = content_range.map_or(range.start, |c| c.first);
    let complete = match (content_range.and_then(|c| c.total), range.requested_len()) {
        (Some(total), _) => offset.saturating_add(body_len) >= total,
        (None, Some(asked)) => body_len < asked,
        // open range without a total: everything up to the end was sent
        (None, None) => true,
    };
    (offset, complete)
}

/// Size of the whole resource a successful answer states: the total of a
/// 206's `Content-Range`, the `Content-Length` of a 200 that came whole. A
/// 200 without one may have been cut where its connection closed.
fn stated_size(status: u16, content_range: Option<ContentRange>, content_length: Option<u64>, body_len: u64) -> Option<u64> {
    if status == 206 {
        content_range.and_then(|c| c.total)
    } else {
        content_length.filter(|&len| len == body_len)
    }
}

/// Replace every `scheme://host/path?query` in `text` by `scheme://host`,
/// so that error messages never carry a capability.
pub fn redact_urls(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(pos) = rest.find("://") {
        let (before, after) = rest.split_at(pos);
        out.push_str(before);
        out.push_str("://");
        let after = &after[3..];
        let end = after
            .find(|c: char| c.is_whitespace() || matches!(c, ')' | '"' | '\'' | '>'))
            .unwrap_or(after.len());
        let url = &after[..end];
        let host_end = url.find(['/', '?', '#']).unwrap_or(url.len());
        out.push_str(&url[..host_end]);
        if host_end < url.len() {
            out.push('…');
        }
        rest = &after[end..];
    }
    out.push_str(rest);
    out
}

/// Kind of a transport error, without the URL that reqwest's own message
/// includes, followed by the underlying causes.
pub(crate) fn describe_transport_error(e: &reqwest::Error) -> String {
    let kind = if e.is_timeout() {
        "timeout"
    } else if e.is_connect() {
        aurora_i18n::tr!("fetch-connection-failed")
    } else if e.is_redirect() {
        aurora_i18n::tr!("fetch-redirect-failed")
    } else if e.is_body() || e.is_decode() {
        // content decoding is off: reqwest reports short or broken bodies
        // as decode errors
        "body read failed"
    } else if e.is_builder() {
        // A URL libcurl would also refuse (a path with no host). Not retried.
        aurora_i18n::tr!("fetch-invalid-url")
    } else if e.is_request() {
        aurora_i18n::tr!("fetch-request-failed")
    } else {
        aurora_i18n::tr!("fetch-transport-error")
    };
    let mut text = kind.to_string();
    let mut source = std::error::Error::source(e);
    while let Some(s) = source {
        text.push_str(": ");
        text.push_str(&s.to_string());
        source = s.source();
    }
    redact_urls(&text)
}

/// llcorehttp retries these transport failures (connect, timeouts,
/// send/receive errors, short bodies); not redirect loops.
pub(crate) fn transport_retryable(e: &reqwest::Error) -> bool {
    !e.is_redirect() && !e.is_builder()
}

fn host_of(url: &str) -> String {
    reqwest::Url::parse(url)
        .ok()
        .and_then(|u| u.host_str().map(str::to_string))
        .unwrap_or_else(|| "?".into())
}

/// Log the HTTP version an asset host answers with, once per host and
/// version: how many requests a connection carries at a time depends on it.
fn note_protocol(host: &str, version: reqwest::Version) {
    static SEEN: parking_lot::Mutex<Vec<(String, reqwest::Version)>> = parking_lot::Mutex::new(Vec::new());
    let mut seen = SEEN.lock();
    if !seen.iter().any(|(h, v)| h == host && *v == version) {
        seen.push((host.to_string(), version));
        log::info!("asset host {host} answers in {version:?}");
    }
}

enum Msg {
    Request(FetchRequest),
    Priority(u64, f32),
    Cancel(u64),
    Connections(AssetConnections),
}

/// A place in the heap: stale once its request was cancelled, sent, or
/// given another priority (a newer generation).
struct Node {
    lane: Lane,
    priority: f32,
    generation: u64,
    key: u64,
}

impl PartialEq for Node {
    fn eq(&self, o: &Self) -> bool {
        self.cmp(o) == CmpOrdering::Equal
    }
}
impl Eq for Node {}
impl PartialOrd for Node {
    fn partial_cmp(&self, o: &Self) -> Option<CmpOrdering> {
        Some(self.cmp(o))
    }
}
impl Ord for Node {
    /// Lane first, then priority, then the oldest.
    fn cmp(&self, o: &Self) -> CmpOrdering {
        self.lane
            .cmp(&o.lane)
            .then_with(|| self.priority.total_cmp(&o.priority))
            .then_with(|| o.generation.cmp(&self.generation))
    }
}

/// The requests waiting for a slot. Their priority can change while they
/// wait (Firestorm scores its pending mesh requests again before sending
/// the best ones, `LLMeshRepository::notifyLoadedMeshes`, and its texture
/// fetch follows each texture's current priority), and a cancelled one
/// leaves, answered at once so that its caller knows it will not come.
/// In-flight transfers run to completion. Only the newest request under
/// a key may publish its result or return to the queue for another try.
#[derive(Default)]
struct FetchQueue {
    /// One heap for the hosts that are not bounded (Second Life's), and one
    /// for each that is: a full host's requests never hold back another's.
    heaps: HashMap<Bounded, BinaryHeap<Node>>,
    hosts: HostLimits,
    /// The mode last asked for, which `hosts` follows.
    mode: AssetConnections,
    // JoinSet IDs distinguish concurrent attempts for the same key. Retain
    // only live owners, never a generation history of downloaded assets.
    // The rank can change in flight. Only a retry needs the new value.
    owners: HashMap<u64, Owner>,
    // No sleeping worker per failed request. Keep delayed requests indexed
    // both by deadline and by key for cancellation and priority changes.
    deadlines: std::collections::BTreeSet<(Deadline, u64)>,
    delayed: HashMap<u64, (Deadline, FetchRequest)>,
    retries: HashMap<u64, u32>,
    waiting: HashMap<u64, Waiting>,
    generation: u64,
    /// When each waiting request was first queued (AURORA_PROFILE only:
    /// the wait for a slot, `http summary`).
    queued_at: HashMap<u64, Instant>,
}

struct Waiting {
    req: FetchRequest,
    /// Of its live heap node.
    generation: u64,
    /// The heap of that node.
    host: Bounded,
}

struct Owner {
    id: tokio::task::Id,
    priority: f32,
    // Keep an abandoned original's slot until its worker returns. A
    // priority update cannot revive it, and a replacement gets a new owner.
    abandoned: bool,
}

impl Owner {
    fn new(id: tokio::task::Id, priority: f32) -> Self {
        Self {
            id,
            priority,
            abandoned: false,
        }
    }
}

enum WorkerResult {
    Done(FetchResult),
    Retry(FetchRequest, Deadline, u32, Option<HttpKind>),
}

impl FetchQueue {
    /// A JoinError has no request key. Look it up only on failure. A new
    /// request under that key has already removed or replaced this owner.
    fn worker_stopped(&mut self, id: tokio::task::Id) -> Option<FetchResult> {
        let (key, _) = self.owners.extract_if(|_, owner| owner.id == id).next()?;
        Some(FetchResult {
            key,
            status: 0,
            complete: false,
            total: None,
            offset: 0,
            data: Err("asset worker stopped unexpectedly".to_owned()),
            cancelled: false,
        })
    }

    fn finish(&mut self, id: tokio::task::Id, result: WorkerResult, stats: &NetStats) -> Option<FetchResult> {
        let key = match &result {
            WorkerResult::Done(result) => result.key,
            WorkerResult::Retry(req, ..) => req.key,
        };
        let std::collections::hash_map::Entry::Occupied(owner) = self.owners.entry(key) else {
            return None;
        };
        if owner.get().id != id {
            return None;
        }
        let owner = owner.remove();
        match result {
            WorkerResult::Done(result) => Some(result),
            WorkerResult::Retry(mut req, due, retry, kind) => {
                if owner.abandoned {
                    return Some(FetchResult::cancelled(key));
                }
                // Only count retries that still have a live request.
                stats.http_retries.fetch_add(1, Ordering::Relaxed);
                if let Some(kind) = kind {
                    probe::http_retry(kind);
                }
                req.priority = owner.priority;
                self.park(req, due, retry);
                None
            }
        }
    }

    fn len(&self) -> usize {
        self.waiting.len() + self.delayed.len()
    }
    fn park(&mut self, req: FetchRequest, due: Deadline, retry: u32) {
        let key = req.key;
        self.deadlines.insert((due, key));
        self.delayed.insert(key, (due, req));
        self.retries.insert(key, retry);
    }
    fn due(&mut self, now: Deadline) -> Option<Deadline> {
        while let Some(&(at, key)) = self.deadlines.first() {
            if at > now {
                return Some(at);
            }
            self.deadlines.pop_first();
            if let Some((_, req)) = self.delayed.remove(&key) {
                self.push(req);
            }
        }
        None
    }

    fn insert_node(&mut self, key: u64, host: Bounded, lane: Lane, priority: f32) -> u64 {
        self.generation += 1;
        let heap = self.heaps.entry(host).or_default();
        heap.push(Node {
            lane,
            priority,
            generation: self.generation,
            key,
        });
        // (the stale nodes left by new priorities, swept now and then)
        if heap.len() > 2 * self.waiting.len() + 64 {
            let waiting = &self.waiting;
            heap.retain(|n| waiting.get(&n.key).is_some_and(|w| w.generation == n.generation) || n.generation == self.generation);
        }
        self.generation
    }

    /// Queue a request; one already waiting under its key is replaced.
    fn push(&mut self, req: FetchRequest) {
        let (key, lane, priority) = (req.key, req.lane, req.priority);
        let host = bounded_host(&req.url);
        self.waiting.remove(&key);
        let generation = self.insert_node(key, host.clone(), lane, priority);
        self.waiting.insert(key, Waiting { req, generation, host });
        if probe::enabled() {
            self.queued_at.entry(key).or_insert_with(Instant::now);
        }
    }

    /// New priority for a live request, including an attempt that may retry.
    fn reprioritise(&mut self, key: u64, priority: f32) -> bool {
        if let Some((_, r)) = self.delayed.get_mut(&key) {
            r.priority = priority;
            return true;
        }
        let Some((lane, host)) = self.waiting.get(&key).map(|w| (w.req.lane, w.host.clone())) else {
            let Some(owner) = self.owners.get_mut(&key) else {
                return false;
            };
            owner.priority = priority;
            return true;
        };
        let generation = self.insert_node(key, host, lane, priority);
        if let Some(w) = self.waiting.get_mut(&key) {
            w.req.priority = priority;
            w.generation = generation;
        }
        true
    }

    fn cancel(&mut self, key: u64) -> bool {
        self.queued_at.remove(&key);
        self.retries.remove(&key);
        if let Some((at, _)) = self.delayed.remove(&key) {
            self.deadlines.remove(&(at, key));
            return true;
        }
        self.waiting.remove(&key).is_some()
    }

    /// How long a request just popped waited (AURORA_PROFILE only).
    fn waited(&mut self, key: u64) -> Option<Duration> {
        self.queued_at.remove(&key).map(|at| at.elapsed())
    }

    /// The most urgent request waiting among the hosts with room for one
    /// more: its lane and its heap.
    fn next(&mut self) -> Option<(Lane, Bounded)> {
        let waiting = &self.waiting;
        self.heaps.retain(|_, heap| {
            while heap
                .peek()
                .is_some_and(|n| waiting.get(&n.key).is_none_or(|w| w.generation != n.generation))
            {
                heap.pop();
            }
            !heap.is_empty()
        });
        self.heaps
            .iter()
            .filter(|(host, _)| self.hosts.has_room(host))
            .filter_map(|(host, heap)| Some((heap.peek()?, host)))
            .max_by(|a, b| a.0.cmp(b.0))
            .map(|(node, host)| (node.lane, host.clone()))
    }

    fn pop(&mut self) -> Option<Waiting> {
        let (_, host) = self.next()?;
        let node = self.heaps.get_mut(&host)?.pop()?;
        self.waiting.remove(&node.key)
    }

    /// A message of the callers; the answer to a cancel that took a
    /// request out of the queue, to send back.
    fn apply(&mut self, msg: Msg) -> Option<FetchResult> {
        match msg {
            Msg::Request(r) => {
                // Invalidate the previous worker even if the replacement
                // waits through an outage or is itself cancelled.
                self.owners.remove(&r.key);
                self.cancel(r.key);
                self.push(r);
            }
            Msg::Priority(k, p) => {
                self.reprioritise(k, p);
            }
            Msg::Connections(mode) => {
                self.mode = mode;
                self.hosts.set(mode);
            }
            Msg::Cancel(k) => {
                if self.cancel(k) {
                    return Some(FetchResult::cancelled(k));
                }
                if export_original(k)
                    && let Some(owner) = self.owners.get_mut(&k)
                {
                    owner.abandoned = true;
                }
            }
        }
        None
    }
}

/// Sees the replies on the network's threads, before the frame does.
pub trait Tap: Send + Sync {
    /// A reply is whole, or failed. Gives it back when it does not take it.
    fn take(&self, reply: FetchResult) -> Option<FetchResult>;

    /// A part of a body has come, and more will. Returns how long it is to
    /// be when it is shown again (`usize::MAX`: not before its end).
    fn grows(&self, part: &Growing<'_>) -> usize;
}

/// The beginning of a body on its way.
pub struct Growing<'a> {
    pub key: u64,
    pub status: u16,
    /// Where the body starts in the asset.
    pub offset: u64,
    pub body: &'a [u8],
    /// How long it will be, when the server says it.
    pub length: Option<usize>,
}

type TapSlot = Arc<std::sync::OnceLock<Box<dyn Tap>>>;

#[derive(Clone)]
pub struct Fetcher {
    tx: mpsc::UnboundedSender<Msg>,
    tap: TapSlot,
}

impl Fetcher {
    /// `http` must not decode content transparently (gzip off): Firestorm
    /// hands asset bodies over as received.
    pub fn new(
        rt: &tokio::runtime::Handle,
        http: reqwest::Client,
        max_concurrent: usize,
        stats: Arc<NetStats>,
    ) -> (Fetcher, crossbeam_channel::Receiver<FetchResult>) {
        Self::with_policy(rt, http, Some(max_concurrent), stats, RetryPolicy::FIRESTORM)
    }

    /// The requests under way at once follow `mode`, until
    /// [`Fetcher::set_connections`] gives another.
    pub(crate) fn paced(
        rt: &tokio::runtime::Handle,
        clients: AssetClients,
        mode: AssetConnections,
        stats: Arc<NetStats>,
    ) -> (Fetcher, crossbeam_channel::Receiver<FetchResult>) {
        Self::start(rt, clients, mode, stats, RetryPolicy::FIRESTORM)
    }

    /// Another mode, from now on. The requests under way finish: when they
    /// are more than it allows, no new one starts until there is room.
    pub(crate) fn set_connections(&self, mode: AssetConnections) {
        let _ = self.tx.send(Msg::Connections(mode));
    }

    pub fn with_policy(
        rt: &tokio::runtime::Handle,
        http: reqwest::Client,
        fixed: Option<usize>,
        stats: Arc<NetStats>,
        policy: RetryPolicy,
    ) -> (Fetcher, crossbeam_channel::Receiver<FetchResult>) {
        let mode = fixed.map_or(AssetConnections::Adaptive, AssetConnections::Custom);
        Self::start(rt, AssetClients::one(http), mode, stats, policy)
    }

    fn start(
        rt: &tokio::runtime::Handle,
        clients: AssetClients,
        mode: AssetConnections,
        stats: Arc<NetStats>,
        policy: RetryPolicy,
    ) -> (Fetcher, crossbeam_channel::Receiver<FetchResult>) {
        let (tx, rx) = mpsc::unbounded_channel();
        let (res_tx, res_rx) = crossbeam_channel::unbounded();
        let tap = TapSlot::default();
        rt.spawn(dispatcher(
            rx,
            Replies {
                tx: res_tx,
                tap: tap.clone(),
            },
            clients,
            mode,
            stats,
            policy,
        ));
        (Fetcher { tx, tap }, res_rx)
    }

    /// The replies go through `make()` from now on, unless something sees
    /// them already.
    pub fn tap(&self, make: impl FnOnce() -> Box<dyn Tap>) {
        self.tap.get_or_init(make);
    }

    /// Queue a request, superseding any older request under the same key.
    pub fn request(&self, r: FetchRequest) {
        let _ = self.tx.send(Msg::Request(r));
    }

    /// Update the rank for the next available slot. A transfer already
    /// under way keeps running and uses the new rank if it needs a retry.
    pub fn reprioritise(&self, key: u64, priority: f32) {
        let _ = self.tx.send(Msg::Priority(key, priority));
    }

    /// Drop a request still waiting for a slot: it is answered at once,
    /// with `FetchResult::cancelled` set. An active transfer finishes as
    /// usual. Only an Object Export original skips further retries and
    /// returns a cancellation result when the attempt would have retried.
    pub fn cancel(&self, key: u64) {
        let _ = self.tx.send(Msg::Cancel(key));
    }
}

/// Where the replies go.
struct Replies {
    tx: crossbeam_channel::Sender<FetchResult>,
    tap: TapSlot,
}

impl Replies {
    fn send(&self, r: FetchResult) {
        let r = match self.tap.get() {
            Some(tap) => tap.take(r),
            None => Some(r),
        };
        if let Some(r) = r {
            let _ = self.tx.send(r);
        }
    }
}

async fn dispatcher(
    mut rx: mpsc::UnboundedReceiver<Msg>,
    replies: Replies,
    clients: AssetClients,
    mut mode: AssetConnections,
    stats: Arc<NetStats>,
    policy: RetryPolicy,
) {
    let bakes = Arc::new(Semaphore::new(BAKE_SLOTS));
    let paced = Arc::new(Paced::new(mode));
    let mut log_mode_at = None;
    let mut link = stats.connectivity.subscribe();
    let mut jobs = tokio::task::JoinSet::new();
    let mut queue = FetchQueue {
        mode,
        hosts: HostLimits::new(mode),
        ..FetchQueue::default()
    };
    let mut recovery = None;
    let mut next = Deadline::now();
    loop {
        // Bound each drain so continuous priority updates cannot starve completions.
        for _ in 0..512 {
            match rx.try_recv() {
                Ok(msg) => {
                    if let Some(r) = queue.apply(msg) {
                        replies.send(r);
                    }
                }
                Err(mpsc::error::TryRecvError::Disconnected) => return,
                Err(mpsc::error::TryRecvError::Empty) => break,
            }
        }
        let now = Deadline::now();
        if queue.mode != mode {
            mode = queue.mode;
            paced.restart(mode);
            log_mode_at = Some(now + MODE_LOG_DELAY);
        }
        if log_mode_at.is_some_and(|at| at <= now) {
            log_mode_at = None;
            log::info!("asset fetch: {}", mode.describe());
        }
        let mut wake = queue.due(now);
        if let Some(at) = log_mode_at {
            wake = Some(wake.map_or(at, |due| due.min(at)));
        }
        stats.http_queued.store(queue.len() as u32, Ordering::Relaxed);
        probe::http_queue(queue.len());
        let interrupted = *link.borrow();
        let ready = queue.next().is_some() && !interrupted && !link.has_changed().unwrap_or(false);
        let (limit, again) = paced.pace.lock().limit_at(Instant::now(), jobs.len());
        let full = jobs.len() >= limit;
        if ready && full {
            paced.pace.lock().note_saturated();
            // (a measurement that no answer ends)
            if let Some(at) = again {
                let at = now + at.saturating_duration_since(Instant::now());
                wake = Some(wake.map_or(at, |due| due.min(at)));
            }
        }
        if !ready || full || now < next {
            if ready && !full {
                wake = Some(wake.map_or(next, |at| at.min(next)));
            }
            tokio::select! {
                changed=link.changed()=>{
                    if changed.is_err(){return;}
                    if !*link.borrow_and_update(){
                        next=Deadline::now();
                        recovery=Some(next+Duration::from_secs(1));
                    }
                }
                m=rx.recv()=>{
                    let Some(msg)=m else{return;};
                    if let Some(r)=queue.apply(msg){replies.send(r);}
                }
                Some(done) = jobs.join_next_with_id(), if !jobs.is_empty() => {
                    let result = match done {
                        Ok((id, result)) => queue.finish(id, result, &stats),
                        Err(error) => {
                            stats.http_failed.fetch_add(1, Ordering::Relaxed);
                            log::warn!("asset worker stopped unexpectedly");
                            queue.worker_stopped(error.id())
                        }
                    };
                    if let Some(result) = result {
                        replies.send(result);
                    }
                }
                () = paced.more.notified() => {}
                _=async {if let Some(at)=wake{tokio::time::sleep_until(at).await;}},if wake.is_some()=>{}
            }
            continue;
        }
        let Some(Waiting { req, host, .. }) = queue.pop() else {
            continue;
        };
        let retry = queue.retries.remove(&req.key).unwrap_or_default();
        let bake = if is_bake(&req.url) {
            let Ok(slot) = bakes.clone().try_acquire_owned() else {
                queue.park(req, now + Duration::from_millis(100), retry);
                continue;
            };
            Some(slot)
        } else {
            None
        };
        let http = clients.pick(mode, &host).clone();
        let place = queue.hosts.take(host);
        if recovery.is_some_and(|until| now < until) {
            next = now + Duration::from_millis(20);
        }
        // (AURORA_PROFILE: the kind of the request, its wait and its time)
        let asset_kind = HttpKind::of_asset(&req.url, req.accept);
        let kind = probe::enabled().then_some(asset_kind);
        if let (Some(kind), Some(waited)) = (kind, queue.waited(req.key)) {
            probe::http_waited(kind, waited);
        }
        let (key, priority) = (req.key, req.priority);
        let stats = stats.clone();
        let paced = paced.clone();
        let tap = replies.tap.clone();
        let worker = jobs.spawn(async move {
            let (_bake, _place) = (bake, place);
            let active = InFlight::start(&stats);
            let idle = fetch_pace::leaves_idle(active.others as usize);
            let timed = kind.and_then(probe::HttpRequest::start);
            let result = match attempt(
                &http,
                &req,
                asset_kind,
                retry + 1,
                Some((&paced, idle)),
                tap.get().map(|tap| &**tap),
            )
            .await
            {
                Attempt::Done(result) => result,
                Attempt::Retry { retry_after, .. } if retry < policy.retries => {
                    return WorkerResult::Retry(req, Deadline::now() + policy.delay(retry, retry_after), retry + 1, kind);
                }
                Attempt::Retry { status, why, .. } => FetchResult {
                    key: req.key,
                    status,
                    complete: true,
                    total: None,
                    offset: 0,
                    data: Err(format!("{why}, {} attempt(s)", retry + 1)),
                    cancelled: false,
                },
            };
            if let Some(timed) = timed {
                let bytes = result.data.as_ref().map_or(0, Vec::len);
                timed.finish(result.status, bytes, result.data.is_ok());
            }
            match &result.data {
                Ok(d) => {
                    stats.http_bytes.fetch_add(d.len() as u64, Ordering::Relaxed);
                    stats.http_completed.fetch_add(1, Ordering::Relaxed);
                    // (the viewer statistics' texture and mesh downloads)
                    match asset_kind {
                        HttpKind::Texture => stats.texture_bytes.fetch_add(d.len() as u64, Ordering::Relaxed),
                        HttpKind::Mesh => stats.mesh_bytes.fetch_add(d.len() as u64, Ordering::Relaxed),
                        _ => 0,
                    };
                }
                Err(_) => {
                    stats.http_failed.fetch_add(1, Ordering::Relaxed);
                }
            }
            if let Some(told) = ON_REPLY.get() {
                told(result.key);
            }
            WorkerResult::Done(result)
        });
        queue.owners.insert(key, Owner::new(worker.id(), priority));
    }
}

/// Outcome of one attempt: final, or worth a retry (with the server's
/// `Retry-After` delay when it gave one).
enum Attempt {
    Done(FetchResult),
    Retry {
        status: u16,
        why: String,
        retry_after: Option<u64>,
    },
}

/// Transfer timeout of every asset but a mesh, header to end of body:
/// llcorehttp's default 30 s, doubled on a pipelined class
/// (`_httpoprequest.cpp`, `xfer_timeout *= 2L`).
const ASSET_XFER_TIMEOUT: Duration = Duration::from_secs(60);

/// Transfer timeout of a part of a mesh (its header, a level of detail,
/// its skin): `SMALL_MESH_XFER_TIMEOUT`, 120 s, doubled like the others
/// (Second Life viewer, indra/newview/llmeshrepository.cpp, originally
/// LGPL 2.1).
const MESH_PART_XFER_TIMEOUT: Duration = Duration::from_secs(240);

/// Transfer timeout of a mesh asked whole: `LARGE_MESH_XFER_TIMEOUT`, which
/// the Second Life viewer gives a mesh of 2 MiB or more
/// (`LARGE_MESH_FETCH_THRESHOLD`).
const MESH_WHOLE_XFER_TIMEOUT: Duration = Duration::from_secs(600);

/// Transfer timeout of one attempt.
///
/// **Different from the Second Life viewer:** it picks a mesh's timeout
/// from the size read in the header, before the request. Here a mesh
/// wanted at its high level is asked whole before any header is known
/// (`scene/meshes.rs` in the viewer), so the range stands for the size: a
/// bounded range is a small request, a mesh without one may be large. Its
/// 2 connections for large meshes (`AP_LARGE_MESH`) are left out: every
/// whole mesh would wait behind them. What bounds a stalled request here is
/// [`STALL_TIMEOUT`].
fn transfer_timeout(kind: HttpKind, range: Option<ByteRange>) -> Duration {
    if kind != HttpKind::Mesh {
        return ASSET_XFER_TIMEOUT;
    }

    let bounded = range.is_some_and(|r| r.end.is_some());
    if bounded {
        return MESH_PART_XFER_TIMEOUT;
    }

    MESH_WHOLE_XFER_TIMEOUT
}

/// How long an asset answer may send nothing, headers or body, before the
/// attempt is given up and tried again.
///
/// **Different from the Second Life viewer**, which has no such guard:
/// llcorehttp sets the transfer and the connect timeouts only
/// (`_httpoprequest.cpp`, `CURLOPT_TIMEOUT` and `CURLOPT_CONNECTTIMEOUT`),
/// and the 2 connections of `AP_LARGE_MESH` bound what its stalled large
/// requests can hold. Here a mesh asked whole has 600 s on any fetch slot:
/// an answer that stopped arriving (a link that dropped, a PC back from
/// sleep) would hold its slot for ten minutes. 60 s is what an attempt had
/// in all before the mesh timeouts: a stalled answer is given up 60 s after
/// its last byte, and a slow one that still arrives has its whole transfer
/// timeout.
pub(crate) const STALL_TIMEOUT: Duration = Duration::from_secs(60);

/// The stall guard of the asset client: reqwest's read timeout, which runs
/// until the headers are there, then starts again at each read of the body.
pub(crate) fn cut_when_stalled(builder: reqwest::ClientBuilder, stall: Duration) -> reqwest::ClientBuilder {
    builder.read_timeout(stall)
}

async fn attempt(
    http: &reqwest::Client,
    req: &FetchRequest,
    kind: HttpKind,
    attempts: u32,
    // The pace to tell, and whether the request leaves with few under way.
    paced: Option<(&Paced, bool)>,
    tap: Option<&dyn Tap>,
) -> Attempt {
    // Like llcorehttp's GET: Accept from the caller, Range when asked, and
    // no Accept-Encoding (the client does not decode content). The URL gets
    // the scheme libcurl would guess when the grid omitted it.
    let url = crate::curl_url::ensure_scheme(&req.url);
    let mut rb = http
        .get(url.as_ref())
        .header(reqwest::header::ACCEPT, req.accept)
        .timeout(transfer_timeout(kind, req.range));
    if let Some(range) = req.range {
        rb = rb.header(reqwest::header::RANGE, range.header());
    }
    let fail = |status: u16, why: String| FetchResult {
        key: req.key,
        status,
        complete: true,
        total: None,
        offset: 0,
        data: Err(why),
        cancelled: false,
    };
    let sent = Instant::now();
    let resp = match rb.send().await {
        Ok(resp) => resp,
        Err(e) => {
            if let Some((p, _)) = paced {
                p.answer(Answer::Refused);
            }
            let host = host_of(&url);
            probe::host_response(&host, 0, sent.elapsed(), 0);
            let why = format!("status none, {}, host {host}", describe_transport_error(&e));
            if transport_retryable(&e) {
                return Attempt::Retry {
                    status: 0,
                    why,
                    retry_after: None,
                };
            }
            return Attempt::Done(fail(0, format!("{why}, {attempts} attempt(s)")));
        }
    };
    let status = resp.status().as_u16();
    // after redirects: tells whether a CDN answered
    let host = resp.url().host_str().unwrap_or("?").to_string();
    note_protocol(&host, resp.version());
    let ttfb = sent.elapsed();
    if let Some((p, idle)) = paced {
        // (a refusal for load slows the pace; other statuses are answers)
        p.answer(if status == 429 || status == 503 {
            Answer::Refused
        } else {
            Answer::Headers { after: ttfb, idle }
        });
    }
    if classify_status(status) != StatusClass::Success {
        probe::host_response(&host, status, ttfb, 0);
    }
    let reason = resp.status().canonical_reason().unwrap_or("");
    match classify_status(status) {
        StatusClass::Success => {}
        StatusClass::RangeNotSatisfiable => {
            // Firestorm keeps the data it has as complete; with nothing
            // yet, the load fails ("fail harder").
            if req.range.is_some_and(|r| r.start > 0) {
                return Attempt::Done(FetchResult {
                    key: req.key,
                    status,
                    complete: true,
                    total: None,
                    offset: req.range.map_or(0, |r| r.start),
                    data: Ok(Vec::new()),
                    cancelled: false,
                });
            }
            return Attempt::Done(fail(
                status,
                format!("status {status} {reason} with no data, host {host}, {attempts} attempt(s)"),
            ));
        }
        StatusClass::Retryable => {
            let retry_after = resp
                .headers()
                .get(reqwest::header::RETRY_AFTER)
                .and_then(|v| v.to_str().ok())
                .and_then(|s| s.trim().parse::<u64>().ok());
            return Attempt::Retry {
                status,
                why: format!("status {status} {reason}, host {host}"),
                retry_after,
            };
        }
        StatusClass::Failed => {
            return Attempt::Done(fail(
                status,
                format!("status {status} {reason}, host {host}, {attempts} attempt(s)"),
            ));
        }
    }
    if let Some(enc) = resp.headers().get(reqwest::header::CONTENT_ENCODING) {
        // Seen on some assets (Firestorm notes "binary/octet-stream"
        // from AWS); the body is used as is, like Firestorm does.
        static SEEN: AtomicBool = AtomicBool::new(false);
        if !SEEN.swap(true, Ordering::Relaxed) {
            log::info!(
                "asset response with Content-Encoding {:?} (host {host}): body used as received, like Firestorm",
                enc.to_str().unwrap_or("?")
            );
        }
    }
    let content_range = resp
        .headers()
        .get(reqwest::header::CONTENT_RANGE)
        .and_then(|v| v.to_str().ok())
        .and_then(parse_content_range);
    let content_length = resp
        .headers()
        .get(reqwest::header::CONTENT_LENGTH)
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.trim().parse::<u64>().ok());
    // Keep the bounded reader out of ordinary streaming, including the
    // space for its future. Only direct exports can retain a set of whole
    // downloads through verification. A size refusal is final, a broken
    // body after the headers arrived is a retryable transport failure.
    let body = if export_original(req.key) {
        Box::pin(http_body::read(resp, MAX_EXPORT_ORIGINAL_BYTES))
            .await
            .map_err(|error| match error {
                BodyError::TooLarge => ("export original too large".to_owned(), false),
                BodyError::Transport(_) => ("body read failed".to_owned(), true),
            })
    } else {
        let (offset, _) = body_extent(status, req.range, content_range, 0);
        read_body(resp, req.key, offset, tap)
            .await
            .map_err(|e| (describe_transport_error(&e), transport_retryable(&e)))
    };
    match body {
        Ok(body) => {
            probe::host_response(&host, status, ttfb, body.len());
            let (offset, complete) = body_extent(status, req.range, content_range, body.len() as u64);
            Attempt::Done(FetchResult {
                key: req.key,
                status,
                complete,
                total: stated_size(status, content_range, content_length, body.len() as u64),
                offset,
                data: Ok(body),
                cancelled: false,
            })
        }
        Err((reason, retryable)) => {
            probe::host_response(&host, 0, ttfb, 0);
            let why = format!("status {status}, {reason}, host {host}");
            if retryable {
                Attempt::Retry {
                    status,
                    why,
                    retry_after: None,
                }
            } else {
                Attempt::Done(fail(status, format!("{why}, {attempts} attempt(s)")))
            }
        }
    }
}

/// What a body may be said to take before a byte of it came: a longer one
/// takes its memory as it comes.
const TRUSTED_LENGTH: usize = 16 * 1024 * 1024;

/// The whole body of `resp`, shown to `tap` on its way.
async fn read_body(mut resp: reqwest::Response, key: u64, offset: u64, tap: Option<&dyn Tap>) -> reqwest::Result<Vec<u8>> {
    let status = resp.status().as_u16();
    let length = resp.content_length().and_then(|length| usize::try_from(length).ok());
    let mut body = Vec::with_capacity(length.unwrap_or(0).min(TRUSTED_LENGTH));
    let mut due = 1;
    while let Some(part) = resp.chunk().await? {
        body.extend_from_slice(&part);
        if let Some(tap) = tap
            && body.len() >= due
            && length.is_none_or(|length| body.len() < length)
        {
            due = tap.grows(&Growing {
                key,
                status,
                offset,
                body: &body,
                length,
            });
        }
    }
    Ok(body)
}

// Dropping the dispatcher aborts its workers, including active requests.
struct InFlight<'a> {
    stats: &'a NetStats,
    /// How many others were under way when this one started.
    others: u32,
}
impl<'a> InFlight<'a> {
    fn start(stats: &'a NetStats) -> Self {
        let others = stats.http_in_flight.fetch_add(1, Ordering::Relaxed);
        Self { stats, others }
    }
}
impl Drop for InFlight<'_> {
    fn drop(&mut self) {
        self.stats.http_in_flight.fetch_sub(1, Ordering::Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    #[tokio::test]
    async fn cancelled_retry_and_outage_do_not_send_requests() {
        let (url, server) = serve(vec![response("503 Service Unavailable", &[], &[]), response("200 OK", &[], b"ok")]).await;
        let stats = Arc::new(NetStats::default());
        let (fetcher, rx) = Fetcher::with_policy(
            &tokio::runtime::Handle::current(),
            client(),
            Some(1),
            stats.clone(),
            RetryPolicy::FIRESTORM,
        );
        let mut r = request(1, 1., Lane::Bulk);
        r.url = url.clone();
        fetcher.request(r);
        tokio::time::timeout(Duration::from_secs(5), async {
            while stats.http_retries.load(Ordering::Relaxed) == 0 || stats.http_queued.load(Ordering::Relaxed) != 1 {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .unwrap();
        stats.connectivity.observe(Instant::now(), Some(Duration::from_secs(45)));
        fetcher.cancel(1);
        let mut fresh = request(2, 1., Lane::Bulk);
        fresh.url = url;
        fetcher.request(fresh);
        tokio::time::sleep(Duration::from_millis(1100)).await;
        assert!(rx.try_recv().unwrap().cancelled);
        assert!(rx.is_empty() && !server.is_finished());
        stats.connectivity.observe(Instant::now(), Some(Duration::ZERO));
        assert_eq!(
            tokio::time::timeout(Duration::from_secs(5), server).await.unwrap().unwrap().len(),
            2
        );
        let reply = tokio::task::spawn_blocking(move || rx.recv_timeout(Duration::from_secs(5)).unwrap())
            .await
            .unwrap();
        assert_eq!(reply.key, 2);
        assert_eq!(reply.data.unwrap(), b"ok");
    }

    #[tokio::test]
    async fn asset_retry_pressure() {
        let count = 96;
        let replies = (0..count * 2).map(|_| response("503 Service Unavailable", &[], &[])).collect();
        let (url, server) = serve(replies).await;
        let stats = Arc::new(NetStats::default());
        let policy = RetryPolicy {
            retries: 1,
            backoff_min: Duration::from_secs(1),
            backoff_max: Duration::from_secs(1),
        };
        let (fetcher, rx) = Fetcher::with_policy(&tokio::runtime::Handle::current(), client(), Some(4), stats.clone(), policy);
        for key in 0..count {
            let mut r = request(key, 1., Lane::Bulk);
            r.url = url.clone();
            fetcher.request(r);
        }
        let mut peak = 0;
        let mut completed = std::collections::HashSet::new();
        tokio::time::timeout(Duration::from_secs(25), async {
            while completed.len() < count as usize {
                peak = peak.max(stats.http_in_flight.load(Ordering::Relaxed));
                for result in rx.try_iter() {
                    assert!(result.data.is_err());
                    assert!(completed.insert(result.key));
                }
                tokio::time::sleep(Duration::from_millis(2)).await;
            }
        })
        .await
        .expect("bounded retries");
        let attempts = server.await.unwrap().len();
        eprintln!("asset attempts={attempts} peak_in_flight={peak} completed={}", completed.len());
        assert_eq!(attempts, 192);
        assert!(peak <= 4);
        assert_eq!(stats.http_in_flight.load(Ordering::Relaxed), 0);
    }

    #[test]
    fn bakes_are_told_from_cdn_assets() {
        assert!(is_bake(
            "https://bake-texture.example/texture/0d7b2c3e-0000-0000-0000-000000000001/head/9a1c0000-0000-0000-0000-000000000002"
        ));
        assert!(!is_bake(
            "https://asset-cdn.example/?texture_id=9a1c0000-0000-0000-0000-000000000002"
        ));
        assert!(!is_bake("https://asset-cdn.example/?mesh_id=9a1c0000-0000-0000-0000-000000000002"));
    }

    #[test]
    fn range_header_matches_llcorehttp() {
        assert_eq!(ByteRange { start: 0, end: Some(599) }.header(), "bytes=0-599");
        assert_eq!(ByteRange { start: 4095, end: None }.header(), "bytes=4095-");
        assert_eq!(ByteRange { start: 10, end: Some(19) }.requested_len(), Some(10));
        assert_eq!(ByteRange { start: 10, end: None }.requested_len(), None);
    }

    fn request(key: u64, priority: f32, lane: Lane) -> FetchRequest {
        FetchRequest {
            key,
            url: String::new(),
            range: None,
            priority,
            lane,
            accept: "*/*",
        }
    }

    fn drain(q: &mut FetchQueue) -> Vec<u64> {
        std::iter::from_fn(|| q.pop().map(|w| w.req.key)).collect()
    }

    #[test]
    fn the_urgent_lane_goes_first_then_the_highest_rank_then_the_oldest() {
        let mut q = FetchQueue::default();
        q.push(request(1, 5000.0, Lane::Bulk));
        q.push(request(2, 1.0, Lane::Urgent));
        q.push(request(3, 9000.0, Lane::Bulk));
        q.push(request(4, 5000.0, Lane::Bulk));
        q.push(request(5, 3.0, Lane::Urgent));
        assert_eq!(q.next().map(|n| n.0), Some(Lane::Urgent));
        assert_eq!(drain(&mut q), [5, 2, 3, 1, 4]);
        assert_eq!(q.next().map(|n| n.0), None);
    }

    #[test]
    fn a_waiting_request_is_ranked_again_or_dropped() {
        let mut q = FetchQueue::default();
        for key in 1..=4 {
            q.push(request(key, key as f32, Lane::Bulk));
        }
        assert!(q.reprioritise(1, 100.0));
        assert!(q.cancel(3));
        assert!(!q.cancel(3));
        // a cancel is answered only when it took a request out of the queue
        let answer = q.apply(Msg::Cancel(4)).expect("cancelled while waiting");
        assert!(answer.cancelled && answer.key == 4 && answer.data.is_err());
        assert!(q.apply(Msg::Cancel(4)).is_none());
        q.push(request(4, 4.0, Lane::Bulk));
        // the same key again replaces the waiting request
        q.push(request(2, 50.0, Lane::Bulk));
        assert_eq!(q.len(), 3);
        assert_eq!(q.pop().map(|w| (w.req.key, w.req.priority)), Some((1, 100.0)));
        // No queued request or active worker owns this key.
        assert!(!q.reprioritise(1, 1.0));
        assert_eq!(drain(&mut q), [2, 4]);
    }

    #[tokio::test]
    async fn cancelling_an_in_flight_export_waits_for_the_attempt_and_prevents_its_retry() {
        let mut q = FetchQueue::default();
        let worker = tokio::spawn(async {});
        let stats = NetStats::default();
        let key = FETCH_KIND_EXPORT | 9;
        q.owners.insert(key, Owner::new(worker.id(), 1.0));
        assert!(q.apply(Msg::Cancel(key)).is_none());
        assert!(q.apply(Msg::Cancel(key)).is_none());
        q.apply(Msg::Priority(key, 9.0));
        assert_eq!(q.owners[&key].id, worker.id());
        let due = Deadline::now() + Duration::from_secs(29);
        let retry = WorkerResult::Retry(request(key, 1.0, Lane::Bulk), due, 1, None);
        let result = q.finish(worker.id(), retry, &stats).expect("one terminal result");
        assert!(result.key == key && result.cancelled && result.data.is_err());
        assert!(q.owners.is_empty() && q.delayed.is_empty() && q.retries.is_empty());
        assert_eq!(stats.http_retries.load(Ordering::Relaxed), 0);
        assert!(q.apply(Msg::Cancel(key)).is_none());
        assert!(q.due(due).is_none() && q.pop().is_none());
    }

    #[tokio::test]
    async fn cancelling_an_export_does_not_replace_a_terminal_response() {
        let mut q = FetchQueue::default();
        let worker = tokio::spawn(async {});
        let key = FETCH_KIND_EXPORT | 15;
        q.owners.insert(key, Owner::new(worker.id(), 1.0));
        assert!(q.apply(Msg::Cancel(key)).is_none());
        let response = FetchResult {
            key,
            status: 200,
            complete: true,
            total: None,
            offset: 0,
            data: Ok(vec![15]),
            cancelled: false,
        };
        let result = q.finish(worker.id(), WorkerResult::Done(response), &NetStats::default()).unwrap();
        assert!(result.key == key && result.complete && !result.cancelled);
        assert_eq!(result.data.unwrap(), [15]);
        assert!(q.owners.is_empty());
    }

    #[tokio::test]
    async fn a_retry_uses_the_last_rank_received_in_flight_or_during_backoff() {
        let worker = tokio::spawn(async {});
        let now = Deadline::now();
        let due = now + Duration::from_secs(2);
        for (in_flight, parked, order) in [(8.0, None, [1, 2]), (2.0, None, [2, 1]), (8.0, Some(1.0), [2, 1])] {
            let mut q = FetchQueue::default();
            let sent = request(1, 1.0, Lane::Bulk);
            q.owners.insert(sent.key, Owner::new(worker.id(), sent.priority));
            // Ordinary streaming keeps its in-flight retry policy.
            assert!(q.apply(Msg::Cancel(sent.key)).is_none());
            q.push(request(2, 5.0, Lane::Bulk));
            q.apply(Msg::Priority(1, 10.0));
            q.apply(Msg::Priority(1, in_flight));
            assert_eq!(q.len(), 1);
            assert!(
                q.finish(worker.id(), WorkerResult::Retry(sent, due, 1, None), &NetStats::default())
                    .is_none()
            );
            assert!(q.owners.is_empty());
            assert_eq!(q.due(now), Some(due));
            assert_eq!(q.retries[&1], 1);
            if let Some(priority) = parked {
                q.apply(Msg::Priority(1, priority));
            }
            assert_eq!(q.due(due), None);
            assert_eq!(drain(&mut q), order);
        }
    }

    #[tokio::test]
    async fn finishing_an_attempt_drops_its_rank() {
        let mut q = FetchQueue::default();
        let worker = tokio::spawn(async {});
        q.owners.insert(1, Owner::new(worker.id(), 1.0));
        assert!(q.reprioritise(1, 8.0));
        assert!(
            q.finish(worker.id(), WorkerResult::Done(FetchResult::cancelled(1)), &NetStats::default())
                .is_some()
        );
        assert!(!q.reprioritise(1, 20.0));
        assert!(q.owners.is_empty());
        q.push(request(1, 1.0, Lane::Bulk));
        assert_eq!(q.pop().unwrap().req.priority, 1.0);
    }

    #[tokio::test]
    async fn a_lost_worker_releases_its_export_slot_once() {
        let mut q = FetchQueue::default();
        let mut workers = tokio::task::JoinSet::new();
        let worker = workers.spawn(std::future::pending::<()>());
        let key = FETCH_KIND_EXPORT | 42;
        q.owners.insert(key, Owner::new(worker.id(), 1.0));
        assert!(q.apply(Msg::Cancel(key)).is_none());
        worker.abort();
        let error = workers.join_next_with_id().await.unwrap().expect_err("worker stopped");
        let failure = q.worker_stopped(error.id()).expect("terminal result");
        assert_eq!(failure.key, key);
        assert!(failure.data.is_err() && !failure.cancelled && !failure.complete);
        assert!(q.owners.is_empty());
        assert!(q.worker_stopped(error.id()).is_none());
    }

    #[tokio::test]
    async fn stale_workers_cannot_replace_a_new_request_or_its_retry() {
        let mut q = FetchQueue::default();
        let old = tokio::spawn(async {});
        let new = tokio::spawn(async {});
        let now = Deadline::now();
        let stats = NetStats::default();
        let key = FETCH_KIND_EXPORT | 7;
        let stale = || WorkerResult::Retry(request(key, 1.0, Lane::Bulk), now, 3, None);
        q.owners.insert(key, Owner::new(old.id(), 1.0));
        q.apply(Msg::Priority(key, 100.0));
        assert!(q.apply(Msg::Cancel(key)).is_none());
        q.apply(Msg::Request(request(key, 8.0, Lane::Urgent)));
        assert!(q.worker_stopped(old.id()).is_none());
        assert!(q.finish(old.id(), stale(), &stats).is_none());
        assert_eq!(q.len(), 1);
        assert!(q.deadlines.is_empty() && q.retries.is_empty());
        let replacement = q.pop().unwrap().req;
        assert_eq!(replacement.lane, Lane::Urgent);
        assert_eq!(replacement.priority, 8.0);
        q.owners.insert(key, Owner::new(new.id(), replacement.priority));
        q.apply(Msg::Priority(key, 9.0));
        assert!(q.worker_stopped(old.id()).is_none());
        assert!(
            q.finish(old.id(), WorkerResult::Done(FetchResult::cancelled(key)), &stats)
                .is_none()
        );
        let due = now + Duration::from_secs(2);
        q.finish(new.id(), WorkerResult::Retry(replacement, due, 1, None), &stats);
        q.finish(old.id(), stale(), &stats);
        assert_eq!(q.due(now), Some(due));
        assert_eq!(stats.http_retries.load(Ordering::Relaxed), 1);
        assert_eq!(q.retries[&key], 1);
        assert_eq!(q.delayed[&key].1.priority, 9.0);
        assert!(q.owners.is_empty());
        assert!(q.apply(Msg::Cancel(key)).unwrap().cancelled);
        q.finish(old.id(), stale(), &stats);
        assert_eq!(q.due(due), None);
        assert_eq!(q.len(), 0);
    }

    /// #4975: a grid's simulator that has all its connections keeps its
    /// requests, in order, and holds back no other host's.
    #[test]
    fn a_full_host_holds_back_its_own_requests_only() {
        let to = |key, priority, url: &str| FetchRequest {
            url: url.into(),
            ..request(key, priority, Lane::Bulk)
        };
        let (old, new, cdn) = (
            "http://old.example.org:9000/?mesh_id=1",
            "http://new.example.org:9000/?mesh_id=1",
            "http://asset-cdn.glb.agni.lindenlab.com/?mesh_id=1",
        );
        let mut q = FetchQueue::default();
        let mut places: Vec<_> = (0..18).map(|_| q.hosts.take(bounded_host(old)).expect("a place")).collect();
        q.push(to(1, 10.0, old));
        q.push(to(2, 9.0, new));
        q.push(to(3, 8.0, cdn));
        q.push(to(4, 7.0, old));
        assert_eq!(drain(&mut q), [2, 3]);
        assert_eq!(q.len(), 2);
        // ranked again and cancelled while the host is full
        assert!(q.reprioritise(4, 11.0));
        q.push(to(5, 20.0, old));
        assert!(q.cancel(5));
        assert!(q.next().is_none());
        places.pop();
        assert_eq!(drain(&mut q), [4, 1]);
    }

    /// A fetcher in `mode`, given 200 requests to `hosts` in turn: names of
    /// the server at `addr`.
    fn ask_at(addr: std::net::SocketAddr, hosts: &[&str], mode: AssetConnections) -> (Fetcher, crossbeam_channel::Receiver<FetchResult>) {
        let clients = AssetClients::build(192, |pool| {
            let builder = reqwest::Client::builder().no_proxy();
            pool(hosts.iter().fold(builder, |b, host| b.resolve(host, addr))).build()
        });
        let (fetcher, rx) = Fetcher::paced(
            &tokio::runtime::Handle::current(),
            clients.expect("HTTP clients"),
            mode,
            Arc::default(),
        );
        for (key, host) in (0..200).zip(hosts.iter().cycle()) {
            fetcher.request(FetchRequest {
                url: format!("http://{host}:{}/?texture_id={key}", addr.port()),
                ..request(key, 1.0, Lane::Bulk)
            });
        }
        (fetcher, rx)
    }

    /// [`ask_at`] for one host, answered after `hold`; the connections its
    /// server counts.
    async fn ask(
        host: &str,
        mode: AssetConnections,
        hold: Duration,
    ) -> (
        Fetcher,
        crossbeam_channel::Receiver<FetchResult>,
        Arc<crate::test_http::ConnectionCounts>,
    ) {
        let (addr, counts) = crate::test_http::keep_alive_server(hold).await;
        let (fetcher, rx) = ask_at(addr, &[host], mode);
        (fetcher, rx, counts)
    }

    /// How many of the 200 requests came back with their file.
    async fn arrived(rx: crossbeam_channel::Receiver<FetchResult>) -> usize {
        let answers = tokio::task::spawn_blocking(move || {
            (0..200)
                .map(|_| rx.recv_timeout(Duration::from_secs(20)).expect("an answer"))
                .filter(|r| r.data.as_deref() == Ok(&b"ok"[..]))
                .count()
        });
        answers.await.expect("answers")
    }

    /// The server comes to have `n` requests under way, and no more.
    async fn settles_at(counts: &crate::test_http::ConnectionCounts, n: usize) -> bool {
        let busy = || counts.busy.load(Ordering::SeqCst);
        let reached = crate::test_http::eventually(Duration::from_secs(20), || busy() == n).await;
        // (time for one too many)
        tokio::time::sleep(Duration::from_millis(300)).await;
        reached && busy() == n
    }

    /// The connections open once `host`, which never answers, has as many
    /// requests as the fetcher sends it.
    async fn connections_to(host: &str, mode: AssetConnections, expected: usize) -> usize {
        let (_fetcher, _rx, counts) = ask(host, mode, Duration::from_secs(600)).await;
        let busy = || counts.busy.load(Ordering::SeqCst);
        crate::test_http::eventually(Duration::from_secs(20), || busy() >= expected).await;
        // (time for one too many)
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert_eq!(busy(), expected, "requests at once");
        counts.open.load(Ordering::SeqCst)
    }

    /// #4975: the connections really opened to a simulator of another grid.
    #[tokio::test]
    async fn another_grids_host_gets_the_second_life_viewers_connections() {
        assert_eq!(connections_to("sim.example.org", AssetConnections::Limited, 18).await, 18);
    }

    /// The same downloads from Second Life's CDN, in HTTP/1.1 like the
    /// others, are not bounded by the host.
    #[tokio::test]
    async fn second_lifes_hosts_keep_every_request_of_the_pace() {
        assert_eq!(connections_to(CDN, AssetConnections::Limited, 24).await, 24);
    }

    const CDN: &str = "asset-cdn.glb.agni.lindenlab.com";

    /// The user's number is the limit on every grid, below and above the
    /// limits it replaces.
    #[tokio::test]
    async fn a_custom_number_holds_on_every_grid() {
        for n in [5, 64] {
            for host in ["sim.example.org", CDN] {
                assert_eq!(connections_to(host, AssetConnections::Custom(n), n).await, n, "{host}");
            }
        }
    }

    /// One number for all the hosts together, those of Second Life and the
    /// others: neither kind adds its own on top, and none is left waiting.
    #[tokio::test]
    async fn a_custom_number_is_shared_by_every_host() {
        let gate = Arc::new(Semaphore::new(0));
        let (addr, counts) = crate::test_http::gated_server(gate.clone()).await;
        let hosts = ["sim.example.org", CDN, "other.example.org"];
        let (_fetcher, rx) = ask_at(addr, &hosts, AssetConnections::Custom(6));
        assert!(settles_at(&counts, 6).await);
        gate.add_permits(1000);
        assert_eq!(arrived(rx).await, 200);
        assert_eq!(counts.busy_peak.load(Ordering::SeqCst), 6);
    }

    /// Raised, new requests start at once; lowered, those under way finish
    /// and none starts before there is room; all without a new fetcher.
    #[tokio::test]
    async fn a_custom_number_changes_while_downloads_run() {
        for host in ["sim.example.org", CDN] {
            let gate = Arc::new(Semaphore::new(0));
            let (addr, counts) = crate::test_http::gated_server(gate.clone()).await;
            let (fetcher, rx) = ask_at(addr, &[host], AssetConnections::Custom(4));
            assert!(settles_at(&counts, 4).await, "{host}");
            fetcher.set_connections(AssetConnections::Custom(40));
            assert!(settles_at(&counts, 40).await, "{host}: raised");

            fetcher.set_connections(AssetConnections::Custom(3));
            assert!(settles_at(&counts, 40).await, "{host}: those under way go on");
            gate.add_permits(38);
            assert!(settles_at(&counts, 3).await, "{host}: 2 left, then room for 1");

            // the rest, in the mode the viewer starts with
            fetcher.set_connections(AssetConnections::Adaptive);
            gate.add_permits(1000);
            assert_eq!(arrived(rx).await, 200, "{host}: none lost");
        }
    }

    /// The dispatcher sleeps while the limit is reached: an answer that
    /// raises it wakes it, without waiting for a download to end.
    #[tokio::test]
    async fn a_higher_limit_wakes_the_dispatcher() {
        let paced = Paced::new(AssetConnections::Adaptive);
        let before = paced.pace.lock().limit();
        paced.pace.lock().note_saturated();
        while paced.pace.lock().limit() == before {
            paced.answer(Answer::Headers {
                after: Duration::from_millis(50),
                idle: false,
            });
        }
        tokio::time::timeout(Duration::from_secs(5), paced.more.notified())
            .await
            .expect("the dispatcher is told");
    }

    #[test]
    fn a_request_knows_how_many_others_are_under_way_as_it_leaves() {
        let stats = NetStats::default();
        let first = InFlight::start(&stats);
        let second = InFlight::start(&stats);
        assert_eq!((first.others, second.others), (0, 1));
        drop(first);
        assert_eq!(InFlight::start(&stats).others, 1);
    }

    /// A full connection: the answers leave one after the other, so each
    /// download under way makes the next one wait longer. What the limit
    /// must not do is take that wait for the hosts' own (`fetch_pace.rs`).
    #[tokio::test]
    async fn a_full_connection_is_not_given_ever_more_downloads() {
        const ANSWERS: u64 = 1500;
        let gate = Arc::new(Semaphore::new(0));
        let (addr, counts) = crate::test_http::gated_server(gate.clone()).await;
        let (fetcher, rx) = ask_at(addr, &[CDN], AssetConnections::Adaptive);
        for key in 200..ANSWERS {
            fetcher.request(FetchRequest {
                url: format!("http://{CDN}:{}/?texture_id={key}", addr.port()),
                ..request(key, 1.0, Lane::Bulk)
            });
        }
        let mut each = tokio::time::interval(Duration::from_millis(3));
        let all = async {
            let mut answers = 0;
            while answers < ANSWERS {
                each.tick().await;
                gate.add_permits(1);
                for r in rx.try_iter() {
                    assert!(r.data.is_ok(), "download {}: {:?}", r.key, r.data.err());
                    answers += 1;
                }
            }
        };
        tokio::time::timeout(Duration::from_secs(60), all)
            .await
            .expect("every download is answered");
        let most = counts.busy_peak.load(Ordering::SeqCst);
        assert!((fetch_pace::MIN..=64).contains(&most), "{most} downloads at once");
    }

    /// Every download arrives, and the connections do not outlive them long:
    /// the next region's come on top of what is left of these.
    #[tokio::test]
    async fn another_grids_connections_close_soon_after_the_downloads() {
        let (_fetcher, rx, counts) = ask("sim.example.org", AssetConnections::Adaptive, Duration::from_millis(5)).await;
        assert_eq!(arrived(rx).await, 200);
        assert!(counts.busy_peak.load(Ordering::SeqCst) <= 18);
        let open = || counts.open.load(Ordering::SeqCst);
        assert!(
            crate::test_http::eventually(Duration::from_secs(20), || open() == 0).await,
            "{} still open",
            open()
        );
    }

    #[test]
    fn places_left_by_new_ranks_are_swept() {
        let mut q = FetchQueue::default();
        q.push(request(1, 1.0, Lane::Bulk));
        q.push(request(2, 2.0, Lane::Bulk));
        for i in 0..1000 {
            q.reprioritise(1, i as f32);
        }
        let places = q.heaps[&None].len();
        assert!(places <= 2 * q.len() + 65, "{places}");
        assert_eq!(drain(&mut q), [1, 2]);
    }

    #[test]
    fn statuses_are_classified_like_firestorm() {
        assert_eq!(classify_status(200), StatusClass::Success);
        assert_eq!(classify_status(206), StatusClass::Success);
        assert_eq!(classify_status(416), StatusClass::RangeNotSatisfiable);
        assert_eq!(classify_status(404), StatusClass::Failed);
        assert_eq!(classify_status(403), StatusClass::Failed);
        // #1859: 403 and 404 are a missing asset; a server error is not
        assert!(asset_missing(403) && asset_missing(404));
        assert!(!asset_missing(500) && !asset_missing(503) && !asset_missing(401) && !asset_missing(200));
        assert_eq!(classify_status(429), StatusClass::Failed);
        for s in [499, 500, 502, 503, 504, 599] {
            assert_eq!(classify_status(s), StatusClass::Retryable, "{s}");
        }
    }

    #[test]
    fn retry_delays_follow_http_policy() {
        let p = RetryPolicy::FIRESTORM;
        let secs: Vec<u64> = (0..6).map(|r| p.delay(r, None).as_secs()).collect();
        assert_eq!(secs, [1, 2, 4, 8, 16, 20]);
        assert_eq!(p.delay(0, Some(7)), Duration::from_secs(7));
        // out of range Retry-After values are ignored
        assert_eq!(p.delay(1, Some(0)), Duration::from_secs(2));
        assert_eq!(p.delay(1, Some(30)), Duration::from_secs(2));
        assert_eq!(p.delay(40, None), Duration::from_secs(20));
    }

    #[test]
    fn content_range_parsing() {
        assert_eq!(
            parse_content_range("bytes 0-599/12345"),
            Some(ContentRange {
                first: 0,
                last: 599,
                total: Some(12345)
            })
        );
        assert_eq!(
            parse_content_range("bytes 100-199/*"),
            Some(ContentRange {
                first: 100,
                last: 199,
                total: None
            })
        );
        assert_eq!(parse_content_range("bytes */1000"), None);
        assert_eq!(parse_content_range("bytes 9-1/10"), None);
        assert_eq!(parse_content_range("items 0-1/2"), None);
    }

    #[test]
    fn body_extent_handles_200_206_and_short_bodies() {
        let r = Some(ByteRange {
            start: 599,
            end: Some(4999),
        });
        // 200: the whole asset whatever the range
        assert_eq!(body_extent(200, r, None, 3000), (0, true));
        // 206 with Content-Range
        let cr = parse_content_range("bytes 599-4999/9000");
        assert_eq!(body_extent(206, r, cr, 4401), (599, false));
        let cr = parse_content_range("bytes 599-2999/3000");
        assert_eq!(body_extent(206, r, cr, 2401), (599, true));
        // 206 without Content-Range: assume what was asked, short = complete
        assert_eq!(body_extent(206, r, None, 4401), (599, false));
        assert_eq!(body_extent(206, r, None, 100), (599, true));
        // open range
        let open = Some(ByteRange { start: 99, end: None });
        assert_eq!(body_extent(206, open, None, 10), (99, true));
        let cr = parse_content_range("bytes 99-199/500");
        assert_eq!(body_extent(206, open, cr, 101), (99, false));
        // whatever the server says
        let cr = parse_content_range("bytes 18446744073709551614-18446744073709551615/9000");
        assert_eq!(body_extent(206, r, cr, 10), (u64::MAX - 1, true));
    }

    #[test]
    fn the_size_of_a_resource_is_the_one_stated() {
        assert_eq!(stated_size(200, None, Some(3000), 3000), Some(3000));
        // (cut, or of a length nobody told)
        assert_eq!(stated_size(200, None, Some(3000), 2000), None);
        assert_eq!(stated_size(200, None, None, 3000), None);
        assert_eq!(stated_size(206, parse_content_range("bytes 0-99/500"), Some(100), 100), Some(500));
        for unknown in [None, parse_content_range("bytes 0-99/*")] {
            assert_eq!(stated_size(206, unknown, Some(100), 100), None);
        }
    }

    #[test]
    fn urls_are_reduced_to_their_host() {
        let msg = "error sending request for url (https://asset.example.org:443/cap/0123-secret/?texture_id=abc) after 3 tries";
        let out = redact_urls(msg);
        assert_eq!(out, "error sending request for url (https://asset.example.org:443…) after 3 tries");
        assert!(!out.contains("secret") && !out.contains("texture_id"));
        assert_eq!(redact_urls("no url here"), "no url here");
        assert_eq!(redact_urls("http://host"), "http://host");
    }

    #[test]
    fn a_mesh_gets_a_longer_transfer_timeout_and_the_longest_when_whole() {
        let part = Some(ByteRange { start: 0, end: Some(4095) });
        let open = Some(ByteRange { start: 4096, end: None });

        assert_eq!(transfer_timeout(HttpKind::Mesh, part), Duration::from_secs(240));
        assert_eq!(transfer_timeout(HttpKind::Mesh, None), Duration::from_secs(600));
        assert_eq!(transfer_timeout(HttpKind::Mesh, open), Duration::from_secs(600));

        // every other asset keeps llcorehttp's 60 s, whole or not
        assert_eq!(transfer_timeout(HttpKind::Texture, part), Duration::from_secs(60));
        assert_eq!(transfer_timeout(HttpKind::Texture, None), Duration::from_secs(60));
        assert_eq!(transfer_timeout(HttpKind::Animation, None), Duration::from_secs(60));
    }

    /// Minimal HTTP/1.1 server: answers each connection with the next
    /// canned response and records the request heads.
    async fn serve(responses: Vec<Vec<u8>>) -> (String, tokio::task::JoinHandle<Vec<String>>) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("local server");
        let base = format!("http://{}", listener.local_addr().expect("local address"));
        let handle = tokio::spawn(async move {
            let mut heads = Vec::new();
            for response in responses {
                let (mut socket, _) = listener.accept().await.expect("client");
                let mut request = Vec::new();
                loop {
                    let mut buf = [0; 1024];
                    let n = socket.read(&mut buf).await.expect("read request");
                    assert_ne!(n, 0, "incomplete request");
                    request.extend_from_slice(&buf[..n]);
                    if request.windows(4).any(|w| w == b"\r\n\r\n") {
                        break;
                    }
                }
                heads.push(String::from_utf8_lossy(&request).into_owned());
                socket.write_all(&response).await.expect("write response");
                crate::test_http::finish(socket);
            }
            heads
        });
        (base, handle)
    }

    fn response(status: &str, headers: &[&str], body: &[u8]) -> Vec<u8> {
        let mut r = format!("HTTP/1.1 {status}\r\nConnection: close\r\nContent-Length: {}\r\n", body.len());
        for h in headers {
            r.push_str(h);
            r.push_str("\r\n");
        }
        r.push_str("\r\n");
        let mut r = r.into_bytes();
        r.extend_from_slice(body);
        r
    }

    /// A server whose answer stalls: it takes the request, sends `sent`,
    /// then nothing more, and keeps the connection until the client leaves.
    async fn serve_stalled(sent: &'static [u8]) -> (String, tokio::task::JoinHandle<()>) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("local server");
        let base = format!("http://{}", listener.local_addr().expect("local address"));
        let handle = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.expect("client");
            let mut request = Vec::new();
            let mut buf = [0; 1024];
            while !request.windows(4).any(|w| w == b"\r\n\r\n") {
                let n = socket.read(&mut buf).await.expect("read request");
                assert_ne!(n, 0, "incomplete request");
                request.extend_from_slice(&buf[..n]);
            }
            socket.write_all(sent).await.expect("write what the answer has");
            // the client hangs up when it gives the attempt up
            while matches!(socket.read(&mut buf).await, Ok(n) if n > 0) {}
        });
        (base, handle)
    }

    /// A mesh asked whole has 600 s to arrive, but an answer that stops
    /// arriving is given up by the stall guard and tried again, whether it
    /// stops in its body or never sends its headers.
    #[tokio::test]
    async fn a_stalled_answer_is_given_up_long_before_the_transfer_timeout() {
        let stall = Duration::from_millis(200);
        let http = cut_when_stalled(reqwest::Client::builder().no_proxy().gzip(false), stall)
            .build()
            .expect("HTTP client");
        let body_stops: &'static [u8] = b"HTTP/1.1 200 OK\r\nContent-Length: 10\r\n\r\nabc";
        let no_headers: &'static [u8] = b"";
        for (what, sent) in [("the body stops", body_stops), ("no headers", no_headers)] {
            let (base, server) = serve_stalled(sent).await;
            let req = FetchRequest {
                key: 7,
                url: format!("{base}/cap/?mesh_id=1"),
                range: None,
                priority: 1.0,
                lane: Lane::Bulk,
                accept: "application/vnd.ll.mesh",
            };
            let kind = HttpKind::of_asset(&req.url, req.accept);
            assert_eq!(
                transfer_timeout(kind, req.range),
                MESH_WHOLE_XFER_TIMEOUT,
                "{what}: a whole mesh, with the longest transfer timeout"
            );
            let outcome = tokio::time::timeout(Duration::from_secs(5), attempt(&http, &req, kind, 1, None, None))
                .await
                .unwrap_or_else(|_| panic!("{what}: the attempt still waits after 25 times the stall timeout"));
            match outcome {
                Attempt::Retry { why, .. } => assert!(why.contains("timeout"), "{what}: {why}"),
                Attempt::Done(r) => panic!("{what}: not tried again: {:?}", r.data),
            }
            server.await.expect("server");
        }
    }

    fn client() -> reqwest::Client {
        reqwest::Client::builder().no_proxy().gzip(false).build().expect("HTTP client")
    }

    const FAST: RetryPolicy = RetryPolicy {
        retries: 5,
        backoff_min: Duration::from_millis(1),
        backoff_max: Duration::from_millis(5),
    };

    async fn fetch(url: String, range: Option<ByteRange>, policy: RetryPolicy) -> FetchResult {
        let (fetcher, rx) = Fetcher::with_policy(&tokio::runtime::Handle::current(), client(), Some(1), Arc::default(), policy);
        let req = FetchRequest {
            key: 7,
            url,
            range,
            priority: 1.0,
            lane: Lane::Bulk,
            accept: "image/x-j2c",
        };
        fetcher.request(req);
        tokio::task::spawn_blocking(move || rx.recv().unwrap()).await.unwrap()
    }

    #[tokio::test]
    async fn export_originals_refuse_oversize_bodies_but_retry_broken_downloads() {
        let large = MAX_EXPORT_ORIGINAL_BYTES + 1;
        let (base, server) = serve(vec![
            format!("HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: {large}\r\n\r\n").into_bytes(),
            b"HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: 4\r\n\r\nabc".to_vec(),
            b"HTTP/1.1 200 OK\r\nConnection: close\r\nTransfer-Encoding: chunked\r\n\r\n2\r\nab\r\n2\r\ncd\r\n0\r\n\r\n".to_vec(),
        ])
        .await;
        let http = client();
        let mut req = request(FETCH_KIND_EXPORT | 7, 1.0, Lane::Bulk);
        req.url = format!("{base}/cap/?texture_id=1");
        req.accept = "image/x-j2c";
        let kind = HttpKind::of_asset(&req.url, req.accept);
        let Attempt::Done(r) = attempt(&http, &req, kind, 1, None, None).await else {
            panic!("the length alone should refuse this download");
        };
        assert!(r.data.unwrap_err().contains("too large"));
        assert!(matches!(attempt(&http, &req, kind, 1, None, None).await, Attempt::Retry { .. }));
        let Attempt::Done(r) = attempt(&http, &req, kind, 2, None, None).await else {
            panic!("a complete chunked body should succeed");
        };
        assert_eq!(r.data.unwrap(), b"abcd");
        assert!(r.complete && !r.cancelled);
        assert_eq!(server.await.unwrap().len(), 3);
    }

    /// A body that comes in parts is shown on its way, when it is as long as
    /// was asked, and never once it is whole: that is the reply.
    #[tokio::test]
    async fn a_body_is_seen_on_its_way_then_whole() {
        struct Seen {
            /// Bytes to come back at, after each time it is shown.
            due: usize,
            parts: std::sync::Mutex<Vec<(u64, u64, Vec<u8>, Option<usize>)>>,
        }
        impl Tap for Arc<Seen> {
            fn take(&self, reply: FetchResult) -> Option<FetchResult> {
                Some(reply)
            }

            fn grows(&self, part: &Growing<'_>) -> usize {
                let Growing {
                    key, offset, body, length, ..
                } = part;
                self.parts.lock().unwrap().push((*key, *offset, body.to_vec(), *length));
                body.len() + self.due
            }
        }
        for (due, seen_at) in [(1, vec![3, 5, 8]), (4, vec![3, 8]), (usize::MAX / 2, vec![3])] {
            let seen = Arc::new(Seen {
                due,
                parts: Default::default(),
            });
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("local server");
            let url = format!("http://{}/cap/?texture_id=1", listener.local_addr().expect("local address"));
            let (shown, stops) = (seen.clone(), seen_at.clone());
            tokio::spawn(async move {
                let (mut socket, _) = listener.accept().await.expect("client");
                let mut request = [0; 1024];
                let _ = socket.read(&mut request).await.expect("request");
                socket
                    .write_all(b"HTTP/1.1 206 Partial Content\r\nContent-Length: 10\r\nContent-Range: bytes 600-609/9000\r\n\r\n")
                    .await
                    .expect("head");
                let mut sent = 0;
                for part in [&b"abc"[..], b"de", b"fgh", b"ij"] {
                    socket.write_all(part).await.expect("part");
                    sent += part.len();
                    // (what follows leaves once this was seen: a slow machine
                    // reads two parts at once)
                    let until = Instant::now() + Duration::from_secs(10);
                    let seen = |sent| shown.parts.lock().unwrap().iter().any(|part| part.2.len() == sent);
                    while stops.contains(&sent) && !seen(sent) && Instant::now() < until {
                        tokio::time::sleep(Duration::from_millis(1)).await;
                    }
                }
            });
            let (fetcher, rx) = Fetcher::with_policy(&tokio::runtime::Handle::current(), client(), Some(1), Arc::default(), FAST);
            fetcher.tap(|| Box::new(seen.clone()));
            let mut req = request(7, 1.0, Lane::Bulk);
            req.url = url;
            req.range = Some(ByteRange {
                start: 600,
                end: Some(609),
            });
            fetcher.request(req);
            let reply = tokio::task::spawn_blocking(move || rx.recv().unwrap()).await.unwrap();
            assert_eq!((reply.offset, reply.data.unwrap()), (600, b"abcdefghij".to_vec()));
            let whole = b"abcdefghij";
            let expected: Vec<_> = seen_at.iter().map(|&n| (7, 600, whole[..n].to_vec(), Some(10))).collect();
            assert_eq!(*seen.parts.lock().unwrap(), expected, "back after {due} bytes");
        }
    }

    #[tokio::test]
    async fn a_path_only_capability_is_an_invalid_url() {
        let r = fetch("/cap/x".into(), None, FAST).await;
        let err = r.data.expect_err("no host");
        assert!(err.contains(aurora_i18n::tr!("fetch-invalid-url")), "{err}");
        assert_eq!(r.status, 0);
    }

    #[tokio::test]
    async fn a_capability_without_a_scheme_is_fetched_as_http() {
        let body = b"j2c";
        let (base, server) = serve(vec![response("200 OK", &[], body)]).await;
        let schemeless = base.trim_start_matches("http://");
        let r = fetch(format!("{schemeless}/cap/?texture_id=1"), None, FAST).await;
        assert_eq!(r.status, 200, "{:?}", r.data);
        assert_eq!(r.data.as_deref().ok(), Some(&body[..]));
        server.await.expect("server");
    }

    #[tokio::test]
    async fn partial_content_is_returned_with_its_offset() {
        let body = vec![7u8; 100];
        let (base, server) = serve(vec![response("206 Partial Content", &["Content-Range: bytes 599-698/699"], &body)]).await;
        let r = fetch(
            format!("{base}/cap/secret/?texture_id=1"),
            Some(ByteRange { start: 599, end: None }),
            FAST,
        )
        .await;
        assert_eq!(r.status, 206);
        assert_eq!(r.offset, 599);
        assert!(r.complete);
        assert_eq!(r.data.as_deref().ok(), Some(&body[..]));
        let heads = server.await.expect("server");
        let head = heads[0].to_ascii_lowercase();
        assert!(head.contains("range: bytes=599-\r\n"), "{head}");
        assert!(head.contains("accept: image/x-j2c\r\n"), "{head}");
        // like libcurl without CURLOPT_ENCODING
        assert!(!head.contains("accept-encoding"), "{head}");
    }

    #[tokio::test]
    async fn content_encoding_is_not_decoded() {
        // raw J2C announced as gzip: Firestorm uses the bytes as they are
        let body = b"\xff\x4f\xff\x51raw-j2c".to_vec();
        let (base, server) = serve(vec![response(
            "206 Partial Content",
            &["Content-Encoding: gzip", "Content-Range: bytes 0-10/11"],
            &body,
        )])
        .await;
        let r = fetch(format!("{base}/a"), Some(ByteRange { start: 0, end: Some(599) }), FAST).await;
        assert_eq!(r.data.as_deref().ok(), Some(&body[..]));
        assert!(r.complete);
        server.await.expect("server");
    }

    #[tokio::test]
    async fn service_unavailable_is_retried_then_succeeds() {
        let (base, server) = serve(vec![
            response("503 Service Unavailable", &["Retry-After: 0"], b""),
            response("502 Bad Gateway", &[], b""),
            response("200 OK", &[], b"whole"),
        ])
        .await;
        let r = fetch(format!("{base}/a"), Some(ByteRange { start: 0, end: Some(599) }), FAST).await;
        assert_eq!(r.status, 200);
        assert!(r.complete);
        assert_eq!(r.offset, 0);
        assert_eq!(r.data.as_deref().ok(), Some(&b"whole"[..]));
        assert_eq!(server.await.expect("server").len(), 3);
    }

    #[tokio::test]
    async fn retries_stop_after_the_policy_limit() {
        let policy = RetryPolicy { retries: 2, ..FAST };
        let (base, server) = serve(vec![response("503 Service Unavailable", &[], b""); 3]).await;
        let r = fetch(format!("{base}/cap/secret/?texture_id=1"), None, policy).await;
        assert_eq!(r.status, 503);
        let err = r.data.expect_err("failure");
        assert!(err.starts_with("status 503 Service Unavailable"), "{err}");
        assert!(err.contains("3 attempt(s)"), "{err}");
        assert!(err.contains("host 127.0.0.1"), "{err}");
        assert!(!err.contains("secret") && !err.contains("texture_id"), "{err}");
        assert_eq!(server.await.expect("server").len(), 3);
    }

    #[tokio::test]
    async fn not_found_is_not_retried() {
        let (base, server) = serve(vec![response("404 Not Found", &[], b"")]).await;
        let r = fetch(format!("{base}/a"), None, FAST).await;
        assert_eq!(r.status, 404);
        assert!(r.data.expect_err("missing").starts_with("status 404 Not Found"));
        assert_eq!(server.await.expect("server").len(), 1);
    }

    #[tokio::test]
    async fn range_not_satisfiable_completes_what_we_have() {
        let (base, server) = serve(vec![
            response("416 Range Not Satisfiable", &[], b""),
            response("416 Range Not Satisfiable", &[], b""),
        ])
        .await;
        let r = fetch(format!("{base}/a"), Some(ByteRange { start: 4999, end: None }), FAST).await;
        assert_eq!(r.status, 416);
        assert!(r.complete);
        assert_eq!(r.data.as_deref().ok(), Some(&b""[..]));
        // nothing at all: a failure, not an empty complete texture
        let r = fetch(format!("{base}/a"), Some(ByteRange { start: 0, end: Some(599) }), FAST).await;
        assert!(r.data.is_err());
        server.await.expect("server");
    }

    #[tokio::test]
    async fn redirects_are_followed_with_the_range() {
        let (target, target_server) = serve(vec![response("206 Partial Content", &["Content-Range: bytes 0-3/4"], b"data")]).await;
        let location = format!("Location: {target}/cdn/object");
        let (base, server) = serve(vec![response("302 Found", &[&location], b"")]).await;
        let r = fetch(format!("{base}/a"), Some(ByteRange { start: 0, end: Some(599) }), FAST).await;
        assert_eq!(r.status, 206);
        assert_eq!(r.data.as_deref().ok(), Some(&b"data"[..]));
        server.await.expect("server");
        let heads = target_server.await.expect("target");
        assert!(heads[0].to_ascii_lowercase().contains("range: bytes=0-599\r\n"), "{}", heads[0]);
    }

    #[tokio::test]
    async fn truncated_body_is_a_retried_transport_error() {
        let mut short = b"HTTP/1.1 206 Partial Content\r\nConnection: close\r\nContent-Length: 100\r\n\r\n".to_vec();
        short.extend_from_slice(b"only ten b");
        let policy = RetryPolicy { retries: 1, ..FAST };
        let (base, server) = serve(vec![short.clone(), short]).await;
        let r = fetch(format!("{base}/a"), Some(ByteRange { start: 0, end: Some(99) }), policy).await;
        let err = r.data.expect_err("short body");
        assert!(err.starts_with("status 206, body"), "{err}");
        assert!(err.contains("2 attempt(s)"), "{err}");
        server.await.expect("server");
    }
}

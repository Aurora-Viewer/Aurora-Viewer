// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   llmessage/llavatarnamecache.cpp, llmessage/llavatarnamecache.h,
//   llmessage/llcachename.cpp, llmessage/llcachename.h,
//   newview/llchatservicehistory.cpp, newview/llchatservicehistory.h,
//   newview/llconversationlog.cpp, newview/llconversationlog.h,
//   newview/llfloaterconversationpreview.cpp,
//   newview/llfloaterconversationpreview.h, newview/llfloaterimsession.cpp,
//   newview/llfloaterimsession.h, newview/llimprocessing.cpp,
//   newview/llimprocessing.h, newview/llimview.cpp, newview/llmutelist.cpp,
//   newview/llmutelist.h, llcommon/lltimer.cpp
//     Copyright (C) 2010-2026, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! The Chat Service's direct-IM history in the World: the manager's
//! inputs (login, region, gates, answers), its side effects (requests,
//! files, names, conversation log, deletion) and the history of every
//! direct conversation, stitched from the archive, the plaintext
//! transcript and the head page. Port of the glue of LLChatServiceHistory
//! and of its History view helper (indra/newview/llchatservicehistory.cpp),
//! of LLIMModel::LLIMSession's use of it (llimview.cpp) and of the live
//! capture in LLIMProcessing::processNewMessage (llimprocessing.cpp), LL
//! viewer 26.5, LGPL 2.1.
//!
//! - every file operation runs on the transcript thread (`aurora-chatlog`),
//!   after the transcript lines queued before it, and answers through a
//!   channel polled each frame;
//! - group chats and conferences keep the transcript's tail
//!   (`transcripts.rs`); so does every conversation while the manager is
//!   not running (no login yet, the offline tests);
//! - history lines are `Origin::Log`: never unread, never a toast or a
//!   sound, and the view draws no separator between them and the session.

use super::chat_log::Entry;
use super::chat_log::format;
use super::chat_log::service::csv::ArchiveScan;
use super::chat_log::service::merge::{History, Messages, replace_history};
use super::chat_log::service::message::{HistoryMessage, LiveContext, capture_live_message, incoming_context, record_live_message};
use super::chat_service::offers::{self, Presented};
use super::chat_service::stitch::{self, PREVIEW_LIMIT, ReadResult, SESSION_LIMIT, TranscriptFamily};
use super::chat_service::storage::{self, Storage};
use super::chat_service::{Action, Context, Env, Gates, Manager, PreparedArchive, StateLoad, ViewRead};
use super::names::{AvatarName, AvatarNames, NameScope};
use super::{ChatKind, ChatLine, Origin, World};
use crate::ui::bars::clock::{self, ReceiptClock};
use aurora_net::NetCommand;
use crossbeam_channel::{Receiver, Sender};
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use uuid::Uuid;

/// The region capabilities of the service (CapabilityContext).
pub const LIST_CAP: &str = "PersistentChatConversationsRequest";
pub const HISTORY_CAP: &str = "PersistentChatHistoryRequest";

/// The key a live row carries to find its session line again.
const LINE_KEY: &str = "aurora_line";

/// What the transcript thread answers.
enum Reply {
    /// The state, and the `@recvim` masks' file read with it.
    State(u64, StateLoad, Option<String>),
    Archives(u64, Vec<Uuid>, bool),
    Prepared(u64, Option<PreparedArchive>),
    Published(u64, Option<ArchiveScan>),
    Index(u64, bool),
    DeleteState(u64, Option<u64>),
    Swept(u64, bool),
    StateWritten(u64, bool),
    /// A view's stitched read (`resident`, its token).
    Read(Uuid, u64, Option<ReadResult>),
}

#[derive(Clone)]
struct PendingRead {
    resident: Uuid,
    token: u64,
    family: Option<TranscriptFamily>,
    read: ViewRead,
    limit: usize,
    retry_at: Instant,
    retry_until: Option<Instant>,
}

const STITCH_RETRY_DELAY: Duration = Duration::from_millis(250);
const STITCH_RETRY_WINDOW: Duration = Duration::from_secs(30);

/// A refused or dropped job must also release the single read slot.
struct ReadCompletion {
    tx: Sender<Reply>,
    resident: Uuid,
    token: u64,
    result: Option<ReadResult>,
}

impl ReadCompletion {
    fn finish(mut self, result: ReadResult) {
        self.result = Some(result);
    }
}

impl Drop for ReadCompletion {
    fn drop(&mut self) {
        let _ = self.tx.send(Reply::Read(self.resident, self.token, self.result.take()));
    }
}

/// How a live line was captured (the history context of its session row).
#[derive(Debug, Clone)]
struct Capture {
    time: SystemTime,
    text: String,
    context: LiveContext,
    timing: CaptureTiming,
    /// The bodies of the IMs a long sent line left as, each kept by the
    /// service as its own row (`aurora_net::message_split`); empty when the
    /// line left whole.
    parts: Vec<String>,
    /// The capture of a live offer's service copy rather than of the line
    /// itself ([`OfferCopy`]).
    offer: Option<OfferCopy>,
}

/// The service matching time and the original logging time are distinct:
/// a clock refinement must not change the minute already written to the
/// plaintext transcript (#6215).
#[derive(Debug, Clone, Copy)]
struct CaptureTiming {
    timestamp: u32,
    logged_at: u32,
    provisional_receipt: Option<ReceiptClock>,
}

impl CaptureTiming {
    fn refine_receipt(&mut self, first: ReceiptClock) -> bool {
        let Some(receipt) = self.provisional_receipt.take() else {
            return false;
        };
        let Some(timestamp) = receipt.refined_timestamp(first) else {
            return false;
        };
        let changed = timestamp != self.timestamp;
        self.timestamp = timestamp;
        changed
    }
}

/// A live offer's copy in the service (#4891). The service keeps teleport
/// offers and requests, inventory offers and friendship offers in a direct
/// history (`persisted_direct_dialog`), received and sent, with their raw
/// body, while the conversation shows them as a card or a notice in other
/// words, which match no row. Such a capture finds its line by its time,
/// then by its text, or, for a card, by its kind: a card's text is written
/// again once its region is known or under `@showloc`
/// (`World::refresh_teleport_places`). It gives the line a second row,
/// placed with it ([`World::direct_place`]): the offer's sender and raw
/// body, to consume the service's copy, while the line's own row stays as
/// it was, for its plaintext copy (a notice is logged in its own words).
#[derive(Debug, Clone)]
struct OfferCopy {
    /// The sender of the service's copy: the resident, or us for the
    /// offers we sent, whose notice is a system line.
    from_id: Uuid,
    /// The card the offer shows as, for a resident's offer.
    card: Option<ChatKind>,
    /// The actual system notice written for a received card, including
    /// any filtering applied before logging, and its logging time.
    logged_notice: Option<(String, u32)>,
}

impl Capture {
    /// Whether this capture is the one of `line`.
    fn of(&self, line: &ChatLine) -> bool {
        self.time == line.time
            && match self.offer.as_ref().and_then(|o| o.card) {
                Some(card) => card == line.kind,
                None => self.text == line.text,
            }
    }
}

/// The history of one direct conversation, an IM session's or the History
/// window's (LLChatServiceHistory::History).
#[derive(Debug, Default)]
pub struct DirectView {
    history: History,
    token: u64,
    loading: bool,
    archive_serial: u32,
    service_allowed: bool,
    /// The transcript stem the plaintext is read from, once known.
    stem: Option<String>,
    /// The History window's stem while the resident is not named: the one
    /// its transcript source was resolved with.
    fallback_stem: Option<String>,
    /// The resolved transcript folder and naming inputs used for the last read.
    family: Option<TranscriptFamily>,
    /// The live lines' captures, oldest first.
    captures: Vec<Capture>,
    /// The last history placed, to place it once.
    placed: Option<Messages>,
    /// Snapshot::service_work_active at the last snapshot.
    work_active: bool,
    /// A stitched read was placed in the conversation.
    read_once: bool,
    /// The first history is shown, its fetch over: the later refreshes
    /// (an IM's quiet delay, the hourly list) run without the loading line.
    /// The LL viewer shows its loading panel on every pass; a small
    /// overlay there, a line over the box here (human choice, 2026-11-18).
    settled: bool,
}

impl DirectView {
    fn settle(&mut self) {
        if self.read_once && !self.loading && !self.work_active {
            self.settled = true;
        }
    }
}

/// The service's state in the World. Kept across logouts, like the
/// transcripts' writer: the manager's tickets and epochs never restart, so
/// an answer of a past login is never taken for one of this login.
#[derive(Default)]
pub struct ChatService {
    pub manager: Manager,
    /// ChatServiceEnabled (`chat_service_history`), read at login only.
    pub enabled: bool,
    /// Start from an empty folder (the demo's `service` scenario only).
    pub fresh_folder: bool,
    storage: Option<Arc<Mutex<Storage>>>,
    channel: Option<(Sender<Reply>, Receiver<Reply>)>,
    context: Option<Context>,
    gates: Gates,
    /// LogShowHistory at the last look: a change reloads the histories.
    show_history: Option<bool>,
    /// Names the manager waits for.
    names: HashSet<Uuid>,
    views: HashMap<Uuid, DirectView>,
    /// The last read's number (`next_read`).
    reads: u64,
    /// Only open conversations with captures awaiting the first refinement.
    provisional_receipts: HashSet<Uuid>,
    /// The History window's read, by resident.
    preview: Option<(Uuid, DirectView)>,
    preview_result: Option<(Uuid, Messages)>,
    /// One read can own parsed inputs. Waiting requests only hold view metadata
    /// and the manager's bounded preview, and superseded requests are dropped.
    active_read: Option<PendingRead>,
    pending_reads: VecDeque<PendingRead>,
    /// The manager has inputs it has not run yet.
    dirty: bool,
    /// The last delete's outcome, for the Options page.
    delete_done: Option<bool>,
    /// Transcript files the last delete removed.
    swept: Arc<std::sync::atomic::AtomicUsize>,
    /// The last folder placement version seen from `ChatLog`.
    place_version: u64,
    /// A delete closed the History window (invalidateHistory).
    pub close_preview: bool,
    /// The body of the IM being handled before an Omnifilter rule replaced
    /// it (`World::on_im`), `None` when none did: what the service keeps of
    /// an offer, for its capture (#4891).
    pub(super) unfiltered_body: Option<String>,
}

/// The World's half of the manager's queries (LLMuteList, LLAvatarNameCache).
struct WorldEnv<'a> {
    mutes: &'a super::mutes::MuteList,
    names: &'a AvatarNames,
}

impl Env for WorldEnv<'_> {
    fn is_muted(&self, id: Uuid) -> bool {
        self.mutes.is_muted_id(&id)
    }
    fn is_muted_name(&self, id: Uuid, user_name: &str) -> bool {
        self.mutes.is_muted(&id, user_name, 0)
    }
    fn cached_name(&self, id: Uuid) -> Option<AvatarName> {
        self.names.raw(&id).filter(|n| !n.temporary).cloned()
    }
}

/// The grid's time now, in seconds (time_corrected): what the LL viewer
/// stamps a live message's capture and recording with, so that it lands
/// in the service row's window whatever the computer's clock says (#4233:
/// 133 s behind, every message shown again from the service).
fn grid_now() -> u32 {
    unix_secs(crate::ui::bars::clock::grid_time(SystemTime::now()))
}

fn unix_secs(t: SystemTime) -> u32 {
    t.duration_since(UNIX_EPOCH)
        .map_or(0, |d| u32::try_from(d.as_secs()).unwrap_or(u32::MAX))
}

/// The History window's stem: the resident's (`World::direct_stem`), else
/// the fallback it was opened with, so a resident the name cache does not
/// know yet still has its plaintext read.
fn preview_stem(stem: Option<String>, fallback: Option<&str>) -> Option<String> {
    stem.or_else(|| fallback.map(str::to_owned))
}

impl ChatService {
    fn sender(&mut self) -> Sender<Reply> {
        self.channel.get_or_insert_with(crossbeam_channel::unbounded).0.clone()
    }

    fn read_is_current(&self, id: Uuid, token: u64) -> bool {
        let current = |view: &DirectView| view.loading && view.token == token;
        self.views.get(&id).is_some_and(current)
            || self
                .preview
                .as_ref()
                .is_some_and(|(resident, view)| *resident == id && current(view))
    }

    fn take_pending_read(&mut self, now: Instant) -> Option<PendingRead> {
        for _ in 0..self.pending_reads.len() {
            let request = self.pending_reads.pop_front()?;
            if !self.read_is_current(request.resident, request.token) {
                continue;
            }
            if request.retry_at <= now {
                return Some(request);
            }
            self.pending_reads.push_back(request);
        }
        None
    }

    /// A direct conversation shows the stitched history.
    pub fn running(&self) -> bool {
        self.manager.is_running()
    }

    /// The IM window's loading panel: a read in flight, or remote, name or
    /// storage work for the resident (Snapshot::service_work_active), only
    /// while the history is shown (LogShowHistory, LLFloaterIMSession::draw).
    pub fn loading(&self, resident: Uuid) -> bool {
        self.running()
            && self.show_history != Some(false)
            && self
                .views
                .get(&resident)
                .is_some_and(|v| !v.settled && (v.loading || v.work_active))
    }

    /// The outcome of the last delete, once.
    pub fn take_deleted(&mut self) -> Option<bool> {
        self.delete_done.take()
    }

    /// The transcript files the last delete removed.
    pub fn swept_files(&self) -> usize {
        self.swept.load(std::sync::atomic::Ordering::Relaxed)
    }

    /// The number of a new read, never used before: the conversation and the
    /// History window of one resident read the same history, and the answer
    /// of one was taken for the other's when each counted its own (#6189).
    fn next_read(&mut self) -> u64 {
        self.reads += 1;
        self.reads
    }

    /// The History window's stitched transcript, once read.
    pub fn take_preview(&mut self, resident: Uuid) -> Option<Messages> {
        match self.preview_result.take() {
            Some((id, m)) if id == resident => Some(m),
            other => {
                self.preview_result = other;
                None
            }
        }
    }

    #[cfg(test)]
    pub fn view_loading(&self, resident: Uuid) -> bool {
        self.views.get(&resident).is_some_and(|v| v.loading)
    }
}

impl World {
    // ---- lifecycle ------------------------------------------------------

    /// Login complete (LLChatServiceHistory::start): the account's folder
    /// for the grid, and the manager runs.
    pub(super) fn chat_service_login(&mut self) {
        let agent = self.agent_id;
        if agent.is_nil() {
            return;
        }
        let grid = self.chat_log.identity().map(|i| i.grid.clone()).unwrap_or_default();
        let dir = storage::folder(&crate::settings::account_dir(&agent), &grid);
        self.chat_service_start_in(dir);
    }

    /// Start with the files in `dir` (the tests' folder).
    pub(super) fn chat_service_start_in(&mut self, dir: std::path::PathBuf) {
        let agent = self.agent_id;
        let place_version = self.chat_log.place_version();
        let cs = &mut self.chat_service;
        if cs.fresh_folder {
            // the demo account's own folder, before any job reads it
            let _ = std::fs::remove_dir_all(&dir);
        }
        cs.storage = Some(Arc::new(Mutex::new(Storage::new(dir, agent))));
        cs.views.clear();
        cs.pending_reads.clear();
        cs.provisional_receipts.clear();
        cs.preview = None;
        cs.names.clear();
        cs.context = None;
        cs.place_version = place_version;
        cs.manager.start(agent, cs.enabled);
        cs.dirty = true;
    }

    /// Logout or disconnect (LLChatServiceHistory::stop).
    pub(super) fn chat_service_logout(&mut self) {
        let cs = &mut self.chat_service;
        cs.manager.stop();
        cs.storage = None;
        cs.views.clear();
        cs.pending_reads.clear();
        cs.provisional_receipts.clear();
        cs.preview = None;
        cs.preview_result = None;
        cs.names.clear();
        cs.context = None;
    }

    /// A direct conversation with a resident, under the service.
    pub(super) fn is_direct(&self, id: &Uuid) -> bool {
        self.chat_service.running() && !id.is_nil() && *id != self.agent_id && !self.is_group_session(id) && self.groups.group(id).is_none()
    }

    // ---- every frame ----------------------------------------------------

    /// Every frame: the region's context and the gates, the answers of the
    /// thread and of the name cache, then the manager when it has work.
    pub fn poll_chat_service(&mut self) {
        if !self.chat_service.running() {
            return;
        }
        let context = self.main().and_then(|r| {
            let region_id = r.info.as_ref()?.region_id;
            Some(Context {
                region_id,
                list_url: r.caps.get(LIST_CAP)?.clone(),
                history_url: r.caps.get(HISTORY_CAP)?.clone(),
            })
        });
        if context != self.chat_service.context {
            self.chat_service.manager.set_context(context.clone());
            self.chat_service.context = context;
            self.chat_service.dirty = true;
        }
        let gates = Gates {
            consent: self.chat_log.cfg.log_im,
            mute_list_server_loaded: self.mutes.is_loaded_from_server(),
        };
        if gates != self.chat_service.gates {
            self.chat_service.manager.set_gates(gates);
            self.chat_service.gates = gates;
            self.chat_service.dirty = true;
        }
        let show = self.chat_log.cfg.show_history;
        if self.chat_service.show_history.replace(show).is_some_and(|old| old != show) {
            self.chat_service.manager.show_history_changed();
            self.chat_service.dirty = true;
        }
        let resolved: Vec<(Uuid, AvatarName)> = self
            .chat_service
            .names
            .iter()
            .filter_map(|id| Some((*id, self.social.avatar_names.raw(id).filter(|n| !n.temporary)?.clone())))
            .collect();
        for (id, name) in resolved {
            self.chat_service.names.remove(&id);
            self.chat_service.manager.name_resolved(id, Some(name));
            self.chat_service.dirty = true;
        }
        let replies: Vec<Reply> = self
            .chat_service
            .channel
            .as_ref()
            .map(|(_, rx)| rx.try_iter().collect())
            .unwrap_or_default();
        for reply in replies {
            self.chat_service_reply(reply);
        }
        // sessions that closed take their view along
        let open: HashSet<Uuid> = self.social.ims.iter().map(|s| s.other).collect();
        self.chat_service.views.retain(|id, _| open.contains(id));
        if !self.chat_service.provisional_receipts.is_empty() {
            self.chat_service.provisional_receipts.retain(|id| open.contains(id));
            if let Some(first) = clock::first_history_refinement() {
                self.refine_direct_receipts(first);
            }
        }
        let place_version = self.chat_log.place_version();
        if self.chat_service.place_version != place_version {
            self.chat_service.place_version = place_version;
            let ids: Vec<Uuid> = self.chat_service.views.keys().copied().collect();
            for id in ids {
                if let Some(v) = self.chat_service.views.get(&id)
                    && !v.loading
                    && self.direct_family(id, v.stem.as_deref()) != v.family
                {
                    self.direct_load(id);
                }
            }
        }
        self.start_next_stitched_read();
        self.run_chat_service();
        self.poll_recent_participants();
    }

    /// Run the manager when an input or its clock asks, and its actions
    /// in order.
    fn run_chat_service(&mut self) {
        for _ in 0..8 {
            let now = Instant::now();
            let due = self.chat_service.manager.next_wake(now).is_some_and(|t| t <= now);
            if !self.chat_service.dirty && !due {
                return;
            }
            self.chat_service.dirty = false;
            let env = WorldEnv {
                mutes: &self.mutes,
                names: &self.social.avatar_names,
            };
            let actions = self.chat_service.manager.poll(now, &env);
            if actions.is_empty() {
                return;
            }
            for action in actions {
                self.chat_service_action(action);
            }
        }
    }

    /// The answer of an HTTP request (`NetEvent::ChatServiceResponse`).
    pub(super) fn chat_service_response(&mut self, id: u64, status: u16, body: Option<aurora_llsd::Llsd>) {
        self.chat_service.manager.on_response(id, status, body);
        self.chat_service.dirty = true;
        self.run_chat_service();
    }

    fn chat_service_reply(&mut self, reply: Reply) {
        let m = &mut self.chat_service.manager;
        match reply {
            Reply::State(t, s, masks) => {
                m.masks_loaded(t, masks.as_deref());
                m.state_loaded(t, s);
            }
            Reply::Archives(t, ids, any) => m.archives_listed(t, ids, any),
            Reply::Prepared(t, p) => m.archive_prepared(t, p),
            Reply::Published(t, s) => m.rows_published(t, s),
            Reply::Index(t, ok) => m.index_updated(t, ok),
            Reply::DeleteState(t, b) => m.delete_state_written(t, b),
            Reply::Swept(t, ok) => m.transcripts_swept(t, ok),
            Reply::StateWritten(t, ok) => m.state_written(t, ok),
            Reply::Read(id, token, result) => {
                if self
                    .chat_service
                    .active_read
                    .as_ref()
                    .is_none_or(|request| (request.resident, request.token) != (id, token))
                {
                    return;
                }
                let request = self.chat_service.active_read.take().unwrap();
                return match result {
                    Some(result) => self.direct_read_done(id, token, result),
                    None => self.retry_stitched_read(request, Instant::now()),
                };
            }
        }
        self.chat_service.dirty = true;
    }

    /// One side effect of the manager.
    fn chat_service_action(&mut self, action: Action) {
        match action {
            Action::Http { id, url, body } => self.groups.out.push(NetCommand::ChatServiceRequest { id, url, body }),
            Action::LoadState { ticket } => self.storage_job(Reply::State(ticket, StateLoad::Unsafe, None), move |s| {
                Reply::State(ticket, s.load_state(), s.load_masks())
            }),
            // nothing waits for it: a failure keeps the last file
            Action::SaveMasks(contents) => {
                if let Some(storage) = self.chat_service.storage.clone() {
                    self.chat_log.run_job(move || {
                        let s = storage.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
                        if !s.write_masks(&contents) {
                            log::warn!("Chat Service history: the @recvim masks could not be saved");
                        }
                    });
                }
            }
            Action::ListArchives { ticket } => self.storage_job(Reply::Archives(ticket, Vec::new(), false), move |s| {
                let (ids, any) = s.enumerate();
                Reply::Archives(ticket, ids, any)
            }),
            Action::PrepareArchive {
                ticket,
                resident,
                deleted_before_ticks,
            } => self.storage_job(Reply::Prepared(ticket, None), move |s| {
                Reply::Prepared(ticket, s.prepare_archive(resident, deleted_before_ticks))
            }),
            Action::PublishRows {
                ticket,
                resident,
                rows,
                append,
                expected,
            } => self.storage_job(Reply::Published(ticket, None), move |s| {
                Reply::Published(ticket, s.publish_rows(resident, &rows, append, expected))
            }),
            Action::UpdateIndex { ticket, entries } => self.storage_job(Reply::Index(ticket, false), move |s| {
                Reply::Index(ticket, s.regenerate_index(&entries))
            }),
            Action::BeginDeleteState { ticket, click_ticks } => self.storage_job(Reply::DeleteState(ticket, None), move |s| {
                Reply::DeleteState(ticket, s.begin_delete_state(click_ticks))
            }),
            Action::SweepTranscripts { ticket } => {
                // the plaintext first (deleteTranscriptContent), then the
                // service's files; no transcript folder is a failure, and a
                // folder shared with the Legacy Viewer keeps every
                // transcript, the delete finishing on the service's files
                let sweep = self.chat_log.service_sweep();
                let swept = self.chat_service.swept.clone();
                self.storage_job(Reply::Swept(ticket, false), move |s| {
                    let erased = sweep.map(|w| w.run());
                    if let Some(Ok(n)) = &erased {
                        swept.store(*n, std::sync::atomic::Ordering::Relaxed);
                    }
                    let plain = matches!(erased, Some(Ok(_)));
                    Reply::Swept(ticket, plain && s.sweep_service_artifacts())
                });
            }
            Action::WriteState {
                ticket,
                boundary,
                cleanup_pending,
            } => self.storage_job(Reply::StateWritten(ticket, false), move |s| {
                Reply::StateWritten(ticket, s.write_state(boundary, cleanup_pending))
            }),
            Action::ResolveName(id) => {
                self.social.avatar_names.want(&id);
                self.chat_service.names.insert(id);
            }
            Action::SnapshotChanged(id) => self.direct_on_snapshot(id),
            Action::ConversationsListed(entries) => self.on_recent_conversations(entries),
            Action::ConversationLogEntry {
                resident,
                newest_unix_secs,
            } => self.log_service_conversation(resident, newest_unix_secs),
            // the menus read the "transcript exists" state when drawn
            Action::TranscriptCreated => {}
            Action::StyleUpdate => {
                let ids: Vec<Uuid> = self.chat_service.views.keys().copied().collect();
                for id in ids {
                    self.direct_load(id);
                }
            }
            Action::ClearSessionsForDeletion => self.clear_sessions_for_deletion(),
            Action::DeleteFinished { success } => {
                if !success {
                    self.notify_history_delete_failed();
                }
                self.chat_service.delete_done = Some(success);
            }
        }
    }

    /// Run `job` on the transcript thread with the account's storage; a
    /// job the thread refused (or no storage) is answered with `failed`
    /// at once, so the manager never waits for it.
    fn storage_job(&mut self, failed: Reply, job: impl FnOnce(&mut Storage) -> Reply + Send + 'static) {
        let tx = self.chat_service.sender();
        let Some(storage) = self.chat_service.storage.clone() else {
            self.chat_service_reply(failed);
            return;
        };
        let reply = tx.clone();
        let queued = self.chat_log.run_job(move || {
            let answer = match storage.lock() {
                Ok(mut s) => job(&mut s),
                Err(poisoned) => job(&mut poisoned.into_inner()),
            };
            let _ = reply.send(answer);
        });
        if !queued {
            self.chat_service_reply(failed);
        }
    }

    /// LLConversationLog::addServiceConversation.
    fn log_service_conversation(&mut self, resident: Uuid, newest_unix_secs: Option<f64>) {
        if !self.chat_log.conversations.logging {
            return;
        }
        let Some(mut c) = self.conversation_entry(resident) else {
            return;
        };
        if let Some(t) = newest_unix_secs {
            c.time = t as i64;
        }
        if self.social.avatar_names.complete_in(NameScope::Roster, &resident).is_none() {
            self.chat_log.conversations.unnamed.insert(resident);
        }
        self.chat_log.conversations.log_service(c);
    }

    /// Delete step 3: every IM session clearForHistoryDeletion (lines and
    /// unread counts), every view's history and the History window.
    fn clear_sessions_for_deletion(&mut self) {
        for s in &mut self.social.ims {
            s.lines.clear();
            s.unread = 0;
            s.clock.renumbered();
        }
        for v in self.chat_service.views.values_mut() {
            v.history.clear();
            v.captures.clear();
            v.placed = None;
            // no read's number: the answer under way is dropped
            v.token = 0;
            v.loading = false;
        }
        self.chat_service.pending_reads.clear();
        self.chat_service.provisional_receipts.clear();
        self.chat_service.preview = None;
        self.chat_service.preview_result = None;
        self.chat_service.close_preview = true;
    }

    /// ChatServiceHistoryDeleteFailed, through the notices.
    fn notify_history_delete_failed(&mut self) {
        let text = aurora_i18n::tr!("chat-service-delete-failed").to_string();
        self.alerts.push_back(text);
    }

    // ---- deletion -------------------------------------------------------

    /// Delete Transcripts confirmed: through the manager while it runs
    /// (deleteTranscriptsAsync); false when it is not running or already
    /// deleting, and in the shared Legacy layout, whose files are the
    /// Legacy Viewer's too.
    pub fn request_history_delete(&mut self) -> bool {
        if !self.chat_service.running() || self.chat_log.shared() || self.chat_log.busy() {
            return false;
        }
        // clickTicks: the click on the grid's clock (time_corrected), so
        // that a computer behind the grid deletes its newest rows too
        let micros = crate::ui::bars::clock::grid_time(SystemTime::now())
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| i64::try_from(d.as_micros()).unwrap_or(i64::MAX));
        let Some(ticks) = super::chat_service::click_ticks(micros) else {
            return false;
        };
        let started = self.chat_service.manager.request_delete(ticks);
        if started {
            self.chat_service.dirty = true;
            self.run_chat_service();
        }
        started
    }

    // ---- the views ------------------------------------------------------

    /// A direct session exists (it opened, or a line came): its view, the
    /// priority of its resident and its first read. Port of
    /// LLIMModel::newSession's prioritizeResident and History::load.
    pub(super) fn direct_open(&mut self, id: Uuid) {
        if !self.is_direct(&id) || self.chat_service.views.contains_key(&id) {
            return;
        }
        self.chat_service.views.insert(id, DirectView::default());
        let env = WorldEnv {
            mutes: &self.mutes,
            names: &self.social.avatar_names,
        };
        self.chat_service.manager.prioritize(id, false, &env);
        self.chat_service.dirty = true;
        self.direct_load(id);
    }

    /// History::load / reload: a stitched read of the resident's history.
    fn direct_load(&mut self, id: Uuid) {
        if !self.chat_log.cfg.show_history {
            // no history rows; the service still runs
            if let Some(v) = self.chat_service.views.get_mut(&id) {
                v.history.clear();
                v.loading = false;
            }
            self.direct_place(id);
            return;
        }
        let snapshot = self.chat_service.manager.snapshot(id);
        let stem = self.direct_stem(id, snapshot.name.as_ref());
        let family = self.direct_family(id, stem.as_deref());
        let env = WorldEnv {
            mutes: &self.mutes,
            names: &self.social.avatar_names,
        };
        let read = self.chat_service.manager.begin_view_read(id, Instant::now(), &env);
        let token = self.chat_service.next_read();
        let Some(v) = self.chat_service.views.get_mut(&id) else {
            return;
        };
        v.stem = stem;
        v.family = family.clone();
        v.token = token;
        v.archive_serial = snapshot.archive_serial;
        v.service_allowed = snapshot.service_presentation_allowed;
        let Some(read) = read else {
            // suppressed: nothing historical is shown
            v.history.clear();
            v.loading = false;
            self.direct_place(id);
            return;
        };
        v.loading = true;
        self.chat_service.dirty = true;
        self.stitched_read(id, token, family, read, SESSION_LIMIT);
    }

    fn stitched_read(&mut self, id: Uuid, token: u64, family: Option<TranscriptFamily>, read: ViewRead, limit: usize) {
        let mut pending = std::mem::take(&mut self.chat_service.pending_reads);
        pending.retain(|request| self.chat_service.read_is_current(request.resident, request.token));
        pending.push_back(PendingRead {
            resident: id,
            token,
            family,
            read,
            limit,
            retry_at: Instant::now(),
            retry_until: None,
        });
        self.chat_service.pending_reads = pending;
        self.start_next_stitched_read();
    }

    fn start_next_stitched_read(&mut self) {
        if self.chat_service.active_read.is_some() || self.chat_service.manager.history_suppressed() {
            return;
        }
        let Some(storage) = self.chat_service.storage.clone() else {
            return;
        };
        let Some(request) = self.chat_service.take_pending_read(Instant::now()) else {
            return;
        };
        let PendingRead {
            resident: id,
            token,
            family,
            read,
            limit,
            ..
        } = request.clone();
        let limit = if limit == SESSION_LIMIT {
            // Leave room for another session's worth of live deliveries
            // while the disk read and the reconciliation run.
            History::read_limit(limit, self.direct_live_rows(id).len().saturating_add(SESSION_LIMIT))
        } else {
            limit
        };
        let agent = self.agent_id;
        let completion = ReadCompletion {
            tx: self.chat_service.sender(),
            resident: id,
            token,
            result: None,
        };
        self.chat_service.active_read = Some(request);
        // A refusal drops the completion guard and sends Read(None), just
        // like an abandoned job. The reply owns the retry and slot release.
        self.chat_log.run_job(move || {
            let input = stitch::read_stitch_input(
                || {
                    let storage = storage.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
                    storage.read_archive(id, read.deleted_before_ticks, limit)
                },
                agent,
                family,
                &read,
            );
            // Release the transcript worker before reconciliation so that
            // appends and deletion can proceed during a large merge.
            rayon::spawn(move || completion.finish(input.finish(agent, id, &read, limit)));
        });
    }

    /// Retry an abandoned read without blocking the frame or the other
    /// views. The request keeps its original token and bounded preview;
    /// normal publication checks still reject an out-of-date archive.
    fn retry_stitched_read(&mut self, mut request: PendingRead, now: Instant) {
        if !self.chat_service.read_is_current(request.resident, request.token) {
            return;
        }
        let until = *request.retry_until.get_or_insert(now + STITCH_RETRY_WINDOW);
        if !self.chat_service.manager.history_suppressed() && now < until {
            request.retry_at = now + STITCH_RETRY_DELAY;
            self.chat_service.pending_reads.push_back(request);
        } else {
            log::warn!("Stitched chat history read did not complete");
            self.direct_read_aborted(request.resident, request.token);
        }
    }

    /// A read that cannot be retried completes without historical rows.
    /// A superseded read must not complete the current History window.
    fn direct_read_aborted(&mut self, id: Uuid, token: u64) {
        if !self.chat_service.read_is_current(id, token) {
            return;
        }
        let suppressed = self.chat_service.manager.history_suppressed();
        if let Some((pid, view)) = self.chat_service.preview.as_mut()
            && *pid == id
            && view.token == token
        {
            view.loading = false;
            if !suppressed {
                self.chat_service.preview_result = Some((id, Vec::new()));
            }
        } else if let Some(view) = self.chat_service.views.get_mut(&id)
            && view.token == token
        {
            view.loading = false;
        }
    }

    /// A stitched read ended: dropped when another started since, read
    /// again when its inputs changed, else loaded and placed.
    fn direct_read_done(&mut self, id: Uuid, token: u64, result: ReadResult) {
        // Archive maintenance belongs to the login and archive generation,
        // not the tab. The manager checks both before accepting damage.
        self.report_stitched_read_damage(id, result.epoch, result.archive_serial, result.maintenance_needed);
        if !self.chat_service.read_is_current(id, token) {
            return;
        }
        let snapshot = self.chat_service.manager.snapshot(id);
        let suppressed = self.chat_service.manager.history_suppressed();
        let epoch = self.chat_service.manager.epoch();
        let stem = self.direct_stem(id, snapshot.name.as_ref());
        let family = self.direct_family(id, stem.as_deref());
        // the History window's read: its family is worked out as it was
        // opened, with its fallback stem
        if let Some((pid, v)) = self.chat_service.preview.as_ref()
            && *pid == id
            && v.token == token
        {
            let fallback = v.fallback_stem.clone();
            let preview_family = self.direct_family(id, preview_stem(stem.clone(), fallback.as_deref()).as_deref());
            let Some((_, v)) = self.chat_service.preview.as_mut() else {
                return;
            };
            v.loading = false;
            if result.epoch != epoch || suppressed {
                return;
            }
            if preview_family != v.family
                || result.archive_serial != snapshot.archive_serial
                || result.included_service != snapshot.service_presentation_allowed
            {
                self.open_direct_preview(id, fallback.as_deref());
                return;
            }
            v.history.set_loaded(result.messages);
            let composed = v.history.compose(&[], &[], PREVIEW_LIMIT, false);
            self.chat_service.preview_result = Some((id, composed));
            return;
        }
        let required = History::read_limit(SESSION_LIMIT, self.direct_live_rows(id).len());
        let Some(v) = self.chat_service.views.get_mut(&id) else {
            return;
        };
        if v.token != token {
            return;
        }
        v.loading = false;
        if result.epoch != epoch || suppressed {
            return;
        }
        if result.archive_serial != snapshot.archive_serial
            || result.included_service != snapshot.service_presentation_allowed
            || stem != v.stem
            || family != v.family
        {
            self.direct_load(id);
            return;
        }
        if result.needs_more_rows(required) {
            self.direct_load(id);
            return;
        }
        v.archive_serial = result.archive_serial;
        v.history.set_loaded(result.messages);
        v.read_once = true;
        v.settle();
        self.direct_place(id);
    }

    fn report_stitched_read_damage(&mut self, id: Uuid, epoch: u32, archive_serial: u32, damaged: bool) {
        if damaged && !self.chat_service.manager.history_suppressed() {
            self.chat_service.manager.view_read_damaged(epoch, id, archive_serial);
            self.chat_service.dirty = true;
        }
    }

    /// History::onSnapshot: a new preview is shown at once; a consent
    /// change, a name that names the transcript or a new archive reads
    /// again.
    fn direct_on_snapshot(&mut self, id: Uuid) {
        let snapshot = self.chat_service.manager.snapshot(id);
        if let Some(v) = self.chat_service.views.get_mut(&id) {
            v.work_active = snapshot.service_work_active;
            v.settle();
        }
        if self.chat_service.manager.history_suppressed() {
            return;
        }
        let stem = self.direct_stem(id, snapshot.name.as_ref());
        let Some(v) = self.chat_service.views.get_mut(&id) else {
            return;
        };
        let presentation_changed = v.service_allowed != snapshot.service_presentation_allowed;
        v.service_allowed = snapshot.service_presentation_allowed;
        let name_resolved = v.stem.is_none() && stem.is_some();
        let reload = !v.loading && (presentation_changed || name_resolved || snapshot.archive_serial != v.archive_serial);
        if presentation_changed || !snapshot.head_preview.is_empty() {
            self.direct_place(id);
        }
        if reload {
            self.direct_load(id);
        }
    }

    /// The stem of the resident's plaintext: the transcript's, else the
    /// legacy name the service resolved (LLCacheName::buildUsername).
    fn direct_stem(&self, id: Uuid, name: Option<&AvatarName>) -> Option<String> {
        self.transcript_stem(&id).or_else(|| {
            let n = name.filter(|n| !n.legacy_first.is_empty())?;
            Some(if n.legacy_last.is_empty() || n.legacy_last == "Resident" {
                n.legacy_first.clone()
            } else {
                format!("{} {}", n.legacy_first, n.legacy_last)
            })
        })
    }

    fn direct_family(&self, id: Uuid, stem: Option<&str>) -> Option<TranscriptFamily> {
        let stem = stem?;
        self.chat_log.family_of(Some(id), stem)
    }

    /// The session's live lines as session rows, newest first, each with
    /// its line's index and its capture. A sent line that left in parts
    /// gives one row per part, its capture with that part's body, so that
    /// each part consumes its own service row; the line itself is placed
    /// once ([`World::direct_place`]). Aurora sends a long IM in parts like
    /// the Legacy Viewer (LLIMModel::sendMessage, indra/newview/llimview.cpp),
    /// and the service keeps one row per part.
    fn direct_live_rows(&self, id: Uuid) -> Messages {
        let Some(s) = self.social.ims.iter().find(|s| s.other == id) else {
            return Vec::new();
        };
        let captures = self.chat_service.views.get(&id).map_or(&[][..], |v| v.captures.as_slice());
        let mut rows: Messages = s
            .lines
            .iter()
            .enumerate()
            .filter(|(_, l)| l.origin != Origin::Log)
            .flat_map(|(i, l)| {
                let (from, text) = self.transcript_text(NameScope::Roster, l);
                let capture = captures.iter().rev().find(|c| c.offer.is_none() && c.of(l));
                let from_id = match l.kind {
                    ChatKind::Own(_) => Some(self.agent_id),
                    ChatKind::System => Some(Uuid::nil()),
                    _ => Some(l.source),
                };
                let mut row = HistoryMessage {
                    from,
                    from_id,
                    message: text,
                    time: format::stamp(l.time, true),
                    datetime: format::stamp(l.time, true),
                    // the line's computer time on the grid's clock, as the
                    // capture's (grid_now)
                    timestamp: Some(capture.map_or(unix_secs(crate::ui::bars::clock::grid_time(l.time)), |c| c.timing.timestamp) as i32),
                    ..HistoryMessage::default()
                };
                row.extra.insert(LINE_KEY.into(), aurora_llsd::Llsd::Integer(i as i32));
                if let Some(c) = capture {
                    record_live_message(&mut row, &c.context, c.timing.logged_at);
                }
                // a live offer's service copy: a row of its own (OfferCopy)
                let offers: Messages = captures
                    .iter()
                    .filter(|c| c.offer.is_some() && c.of(l))
                    .map(|c| {
                        // the raw body only as `original_text`, which the
                        // service rows are matched by: the line's own body
                        // stays the `message` a plaintext line is matched
                        // by, so this row never takes a typed line of the
                        // same words
                        let mut offer_row = HistoryMessage {
                            from_id: c.offer.as_ref().map(|o| o.from_id),
                            timestamp: Some(c.timing.timestamp as i32),
                            ..row.clone()
                        };
                        record_live_message(&mut offer_row, &c.context, c.timing.logged_at);
                        if let Some((notice, logged_at)) = c.offer.as_ref().and_then(|o| o.logged_notice.as_ref()) {
                            offer_row.legacy_copies.push((Uuid::nil(), notice.clone()));
                            offer_row.log_timestamp = Some(*logged_at as i32);
                        }
                        offer_row
                    })
                    .collect();
                let parts = capture.map_or(&[][..], |c| c.parts.as_slice());
                if parts.is_empty() {
                    return std::iter::once(row).chain(offers).collect::<Messages>();
                }
                // the first part keeps the displayed body, which a plaintext
                // line of the whole message can still consume
                parts
                    .iter()
                    .enumerate()
                    .map(|(n, part)| {
                        let mut part_row = row.clone();
                        part_row.original_text = Some(part.clone());
                        if n > 0 {
                            part_row.message.clone_from(part);
                        }
                        part_row
                    })
                    .chain(offers)
                    .collect()
            })
            .collect();
        rows.reverse();
        rows
    }

    /// Compose the view's history with the preview and the live rows, and
    /// put it into the session (replaceHistory): live lines keep their
    /// order, history lines are `Origin::Log`; the unread count is left
    /// alone.
    fn direct_place(&mut self, id: Uuid) {
        let live = self.direct_live_rows(id);
        let snapshot = self.chat_service.manager.snapshot(id);
        let show = self.chat_log.cfg.show_history;
        let Some(v) = self.chat_service.views.get_mut(&id) else {
            return;
        };
        let preview: Messages = if snapshot.service_presentation_allowed {
            snapshot
                .head_preview
                .iter()
                .map(|row| stitch::service_message(row, self.agent_id, id))
                .collect()
        } else {
            v.history.clear_service();
            Vec::new()
        };
        let composed = if show {
            v.history.compose(&preview, &live, SESSION_LIMIT, true)
        } else {
            Vec::new()
        };
        if v.placed.as_ref() == Some(&composed) {
            return;
        }
        // history shown before: an emptied composition still takes it away
        // (`current` holds only live rows, so replace_history sees no change)
        let had_history = v.placed.as_ref().is_some_and(|p| !p.is_empty());
        v.placed = Some(composed.clone());
        let mut current = live;
        if !replace_history(&mut current, &composed, true) && !had_history {
            return;
        }
        let peer = Some(id);
        let history_lines = self.service_lines(current.iter().rev().filter(|m| m.is_history), peer);
        let Some(s) = self.social.ims.iter_mut().find(|s| s.other == id) else {
            return;
        };
        let old: Vec<ChatLine> = s.lines.drain(..).collect();
        let mut history = history_lines.into_iter();
        // the rows of a line sent in parts share its index: placed once
        let mut placed = HashSet::new();
        for m in current.iter().rev() {
            if m.is_history {
                if let Some(l) = history.next() {
                    s.lines.push_back(l);
                }
            } else if let Some(aurora_llsd::Llsd::Integer(i)) = m.extra.get(LINE_KEY)
                && placed.insert(*i)
                && let Some(l) = old.get(*i as usize)
            {
                s.lines.push_back(l.clone());
            }
        }
        s.clock.renumbered();
    }

    /// History rows as conversation lines: ours, the system's or the
    /// sender's by id, by the cached legacy name, else the other resident
    /// (LLIMSession::addMessagesFromHistoryCache). A row without a time
    /// takes the one before. The other resident taken for want of a
    /// better one gives a line its picture and its profile, and its name
    /// only when the row's name is theirs, as `World::history_lines`. A
    /// service row of an offer is a notice worded as one, an automatic
    /// response has its prefix (`chat_service::offers`, #4891).
    pub fn service_lines<'a>(&self, rows: impl Iterator<Item = &'a HistoryMessage>, peer: Option<Uuid>) -> Vec<ChatLine> {
        let names = &self.social.avatar_names;
        let trim = names.options.trim_resident;
        let own = self.own_log_names();
        let mut last = UNIX_EPOCH;
        rows.map(|m| {
            let time = match m.timestamp {
                Some(t) if t > 0 => Some(UNIX_EPOCH + Duration::from_secs(t as u64)),
                _ => format::parse_stamp(&m.datetime),
            };
            last = time.unwrap_or(last);
            let presented = offers::present(m, self.agent_id, peer);
            let kind = if matches!(presented, Some(Presented::Notice(_)))
                || m.from_id == Some(Uuid::nil())
                || m.from.is_empty()
                || m.from == format::SYSTEM_FROM
            {
                ChatKind::System
            } else if m.from_id == Some(self.agent_id)
                || own.contains(&m.from)
                || (m.from_id.is_none() && self.is_own_log_name(&own, &m.from))
            {
                ChatKind::OWN
            } else {
                ChatKind::Im
            };
            let source = match kind {
                ChatKind::Im => m
                    .from_id
                    .or_else(|| names.find_id_by_name(&super::names::build_legacy_name(&m.from, trim)))
                    .or(peer)
                    .unwrap_or_default(),
                _ => Uuid::nil(),
            };
            let text = match presented {
                Some(Presented::Notice(text) | Presented::Line(text)) => text,
                None => m.message.clone(),
            };
            ChatLine {
                time: last,
                from: if kind == ChatKind::System { String::new() } else { m.from.clone() },
                text,
                kind,
                source,
                origin: Origin::Log,
                blocked: false,
                beyond_range: false,
                speaker: Default::default(),
                // a direct conversation's, as `World::history_lines` marks them
                private_history: peer.is_some(),
            }
        })
        .collect()
    }

    // ---- live messages --------------------------------------------------

    fn receipt_clock(&self, offline: bool) -> (u32, Option<ReceiptClock>) {
        if offline || !self.chat_service.enabled {
            return (grid_now(), None);
        }
        let (now, provisional) = clock::capture_history_receipt();
        (unix_secs(now), provisional)
    }

    /// Recompose an already displayed history even if no new archive or
    /// preview arrives. Each pending capture is considered only once; a
    /// later clock step must not shift previously captured messages.
    fn refine_direct_receipts(&mut self, first: ReceiptClock) {
        for id in std::mem::take(&mut self.chat_service.provisional_receipts) {
            let Some(view) = self.chat_service.views.get_mut(&id) else {
                continue;
            };
            let mut changed = false;
            for capture in &mut view.captures {
                changed |= capture.timing.refine_receipt(first);
            }
            if changed {
                self.direct_place(id);
            }
        }
    }

    /// An incoming direct message entered its session (processNewMessage):
    /// its capture (the body before the "(Saved …)" notice, the send time
    /// offline, the receipt time online) and the resident's activity.
    pub(super) fn direct_incoming(&mut self, from: Uuid, line_time: SystemTime, line_text: &str, raw: &str, offline: bool, sent: u32) {
        if !self.is_direct(&from) {
            return;
        }
        let context = incoming_context(offline.then_some(raw), !offline);
        let mut timestamp = if offline { sent } else { 0 };
        let (now, provisional_receipt) = self.receipt_clock(offline);
        let context = capture_live_message(raw, &mut timestamp, &context, now);
        let timing = CaptureTiming {
            timestamp,
            logged_at: now,
            provisional_receipt,
        };
        self.direct_capture(from, line_time, line_text, context, timing);
        let env = WorldEnv {
            mutes: &self.mutes,
            names: &self.social.avatar_names,
        };
        self.chat_service.manager.note_activity(from, Instant::now(), &env);
        self.chat_service.dirty = true;
    }

    /// RLVa's `@recvim` masked the IM from `from` that just entered its
    /// session as `text`: the service's copy of it shows and is kept as
    /// `text` too, at a later login as well (chat_service/masks.rs). Its
    /// live line pairs with that copy like any receipt (`direct_incoming`).
    pub(super) fn direct_masked(&mut self, from: Uuid, text: &str) {
        if !self.is_direct(&from) {
            return;
        }
        self.chat_service.manager.note_masked(from, grid_now(), text);
        self.chat_service.dirty = true;
    }

    /// The pre-send boundary of an outgoing message (History::outgoingContext),
    /// taken before it is sent.
    pub(super) fn direct_outgoing_context(&self, to: Uuid) -> Option<LiveContext> {
        if !self.is_direct(&to) {
            return None;
        }
        let latest = self
            .chat_service
            .views
            .get(&to)
            .map(|v| v.history.latest_service_key())
            .unwrap_or_default();
        Some(LiveContext {
            after_msg_id: Some(self.chat_service.manager.outgoing_after_msg_id(to, latest)),
            ..LiveContext::default()
        })
    }

    /// An outgoing IM_NOTHING_SPECIAL entered its session: its capture,
    /// with the parts it leaves as when it is longer than one IM
    /// (`NetCommand::SendIm`), then the resident's activity (sent).
    pub(super) fn direct_outgoing(&mut self, to: Uuid, context: LiveContext, line_time: SystemTime, line_text: &str) {
        let now = grid_now();
        let mut timestamp = 0;
        let context = capture_live_message(line_text, &mut timestamp, &context, now);
        let timing = CaptureTiming {
            timestamp,
            logged_at: now,
            provisional_receipt: None,
        };
        self.direct_capture(to, line_time, line_text, context, timing);
        let parts = aurora_net::message_split::message_parts(line_text);
        if parts.len() > 1
            && let Some(c) = self.chat_service.views.get_mut(&to).and_then(|v| v.captures.last_mut())
        {
            c.parts = parts.into_iter().map(str::to_owned).collect();
        }
        let env = WorldEnv {
            mutes: &self.mutes,
            names: &self.social.avatar_names,
        };
        self.chat_service.manager.note_activity(to, Instant::now(), &env);
        self.chat_service.dirty = true;
    }

    fn direct_capture(&mut self, id: Uuid, time: SystemTime, text: &str, context: LiveContext, timing: CaptureTiming) {
        self.direct_open(id);
        if let Some(v) = self.chat_service.views.get_mut(&id) {
            if timing.provisional_receipt.is_some() {
                self.chat_service.provisional_receipts.insert(id);
            }
            v.captures.push(Capture {
                time,
                text: text.to_owned(),
                context,
                timing,
                parts: Vec::new(),
                offer: None,
            });
            // the lines are bounded: so are their captures
            let excess = v.captures.len().saturating_sub(super::MAX_CHAT);
            v.captures.drain(..excess);
        }
    }

    /// A resident's offer (a teleport offer or request, an inventory offer)
    /// just showed as its card `card` in their conversation (#4891): the
    /// capture of its service copy, the raw body the server keeps on the
    /// receipt clock (the send time offline), as an IM's
    /// ([`World::direct_incoming`]), and the resident's activity. An offer
    /// without a card (a conversation RLVa does not let open, `add_card`)
    /// has nothing to pair with: its row then shows as a history line,
    /// worded as an offer (`chat_service::offers`).
    pub(super) fn direct_offer_received(&mut self, im: &aurora_net::InstantMessage, card: ChatKind) {
        let from = im.from_agent_id;
        if !self.is_direct(&from) {
            return;
        }
        let Some(line) = self.newest_line(from, |l| l.kind == card) else {
            return;
        };
        // the body the server keeps, not an Omnifilter rule's replacement
        let raw = self.chat_service.unfiltered_body.take().unwrap_or_else(|| im.message.clone());
        let context = incoming_context(im.offline.then_some(raw.as_str()), !im.offline);
        let mut timestamp = if im.offline { im.timestamp } else { 0 };
        let (now, provisional_receipt) = self.receipt_clock(im.offline);
        let context = capture_live_message(&raw, &mut timestamp, &context, now);
        let timing = CaptureTiming {
            timestamp,
            logged_at: now,
            provisional_receipt,
        };
        let offer = OfferCopy {
            from_id: from,
            card: Some(card),
            logged_notice: None,
        };
        self.direct_offer_capture(from, line, context, timing, offer);
    }

    /// Capture the notice of a received card as it is written to the
    /// transcript, separately from the original service body.
    pub(super) fn direct_offer_logged(&mut self, from: Uuid, card: ChatKind, notice: &ChatLine) {
        if !self.chat_log.cfg.log_im || self.chat_log.identity().is_none() || self.transcript_stem(&from).is_none() {
            return;
        }
        let (_, text) = self.transcript_text(NameScope::Roster, notice);
        let logged_notice = (
            format::decode_mentions(&text).trim_end_matches('\n').to_owned(),
            unix_secs(crate::ui::bars::clock::grid_time(notice.time)),
        );
        if let Some(offer) = self.chat_service.views.get_mut(&from).and_then(|v| {
            v.captures
                .iter_mut()
                .rev()
                .filter_map(|c| c.offer.as_mut())
                .find(|o| o.card == Some(card))
        }) {
            offer.logged_notice = Some(logged_notice);
        }
    }

    /// Our offer to `to` just went out as `raw`, the body the server keeps,
    /// and its notice is the newest line of our conversation with them
    /// (#4891): the capture of its service copy, on this computer's clock
    /// and newer than `context`, the boundary taken before it left
    /// ([`World::direct_outgoing_context`]), as a sent IM's. A notice that
    /// went only to the transcript (no conversation open) has no line to
    /// pair with: the row shows when the conversation opens, worded as an
    /// offer (`chat_service::offers`).
    pub(super) fn direct_offer_sent(&mut self, to: Uuid, context: Option<LiveContext>, raw: &str) {
        let Some(mut context) = context else {
            return;
        };
        let Some(line) = self
            .social
            .ims
            .iter()
            .find(|s| s.other == to)
            .and_then(|s| s.lines.back())
            .filter(|l| l.kind == ChatKind::System && l.origin == Origin::Live)
            .map(|l| (l.time, l.text.clone()))
        else {
            return;
        };
        context.original_text = Some(raw.to_owned());
        let now = grid_now();
        let mut timestamp = 0;
        let context = capture_live_message(raw, &mut timestamp, &context, now);
        let timing = CaptureTiming {
            timestamp,
            logged_at: now,
            provisional_receipt: None,
        };
        let offer = OfferCopy {
            from_id: self.agent_id,
            card: None,
            logged_notice: None,
        };
        self.direct_offer_capture(to, line, context, timing, offer);
    }

    /// The time and text of the newest live line of the conversation with
    /// `id` that `wanted` accepts.
    fn newest_line(&self, id: Uuid, wanted: impl Fn(&ChatLine) -> bool) -> Option<(SystemTime, String)> {
        let s = self.social.ims.iter().find(|s| s.other == id)?;
        s.lines
            .iter()
            .rev()
            .find(|l| l.origin == Origin::Live && wanted(l))
            .map(|l| (l.time, l.text.clone()))
    }

    /// An offer's capture on its line (time, text), then the resident's
    /// activity, as an IM's.
    fn direct_offer_capture(
        &mut self,
        id: Uuid,
        line: (SystemTime, String),
        context: LiveContext,
        timing: CaptureTiming,
        offer: OfferCopy,
    ) {
        self.direct_capture(id, line.0, &line.1, context, timing);
        if let Some(c) = self.chat_service.views.get_mut(&id).and_then(|v| v.captures.last_mut()) {
            c.offer = Some(offer);
        }
        let env = WorldEnv {
            mutes: &self.mutes,
            names: &self.social.avatar_names,
        };
        self.chat_service.manager.note_activity(id, Instant::now(), &env);
        self.chat_service.dirty = true;
    }

    // ---- the History window ---------------------------------------------

    /// The History window opened on a resident's transcript: its stitched
    /// history, 10000 rows (LLFloaterConversationPreview), and the
    /// resident first in the queue. `fallback`: the stem its transcript
    /// source was resolved with (a Conversation Log entry's `history_file`,
    /// else its name), read while the resident is not named yet. False
    /// when the history is not the service's (not running, a group).
    pub fn open_direct_preview(&mut self, id: Uuid, fallback: Option<&str>) -> bool {
        if !self.is_direct(&id) {
            return false;
        }
        self.chat_service.close_preview = false;
        let env = WorldEnv {
            mutes: &self.mutes,
            names: &self.social.avatar_names,
        };
        self.chat_service.manager.prioritize(id, false, &env);
        let read = self.chat_service.manager.begin_view_read(id, Instant::now(), &env);
        let snapshot = self.chat_service.manager.snapshot(id);
        let fallback_stem = fallback.map(str::trim).filter(|s| !s.is_empty()).map(str::to_owned);
        let stem = preview_stem(self.direct_stem(id, snapshot.name.as_ref()), fallback_stem.as_deref());
        let family = self.direct_family(id, stem.as_deref());
        self.chat_service.dirty = true;
        let token = self.chat_service.next_read();
        let view = DirectView {
            token,
            loading: read.is_some(),
            stem,
            fallback_stem,
            family: family.clone(),
            ..DirectView::default()
        };
        self.chat_service.preview = Some((id, view));
        self.chat_service.preview_result = None;
        match read {
            Some(read) => self.stitched_read(id, token, family, read, PREVIEW_LIMIT),
            None => self.chat_service.preview_result = Some((id, Vec::new())),
        }
        true
    }

    /// Transcript entries of rows, for the History window's pages of the
    /// conversation with `peer`: a service row of an offer is a system
    /// line worded as one, an automatic response has its prefix
    /// (`chat_service::offers`, #4891).
    pub fn service_entries(rows: &[HistoryMessage], agent: Uuid, peer: Uuid) -> Vec<Entry> {
        rows.iter()
            .map(|m| {
                let time = match m.timestamp {
                    Some(t) if t > 0 => Some(UNIX_EPOCH + Duration::from_secs(t as u64)),
                    _ => format::parse_stamp(&m.datetime),
                };
                let (from, text) = match offers::present(m, agent, Some(peer)) {
                    Some(Presented::Notice(text)) => (format::SYSTEM_FROM.to_owned(), text),
                    Some(Presented::Line(text)) => (m.from.clone(), text),
                    None => (m.from.clone(), m.message.clone()),
                };
                Entry {
                    stamp: time.map_or_else(|| m.datetime.clone(), |t| format::stamp(t, true)),
                    time,
                    from: if from.is_empty() { format::SYSTEM_FROM.to_owned() } else { from },
                    text,
                }
            })
            .collect()
    }

    #[cfg(test)]
    pub(super) fn chat_service_settle(&mut self) {
        // each round answers what the last one queued
        for _ in 0..30 {
            assert!(self.chat_log.flush(Duration::from_secs(10)));
            let deadline = Instant::now() + STITCH_RETRY_WINDOW + Duration::from_secs(10);
            let waiting = |service: &ChatService| {
                service.active_read.is_some()
                    || service
                        .pending_reads
                        .iter()
                        .any(|request| service.read_is_current(request.resident, request.token))
            };
            while waiting(&self.chat_service) {
                self.poll_chat_service();
                assert!(Instant::now() < deadline, "stitched history read did not finish");
                if waiting(&self.chat_service) {
                    std::thread::sleep(Duration::from_millis(1));
                }
            }
            self.poll_chat_service();
        }
    }
}

#[cfg(test)]
mod tests;

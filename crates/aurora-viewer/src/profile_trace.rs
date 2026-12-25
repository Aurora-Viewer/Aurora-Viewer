//! Profile timeline (AURORA_PROFILE_TRACE, Dev Toolbox P7): the per-frame
//! records `FrameProfile` measures — main-thread laps and sub-parts under
//! a frame strip carrying the scene counts, render-thread phases, GPU
//! element spans — kept in a bounded ring and written as Chrome trace
//! JSON, which Perfetto opens with one lane per thread. Worker threads
//! the frame never measures (the jobs pool, the network runtime, the
//! media threads…) appear as counter tracks: a probe thread samples
//! their groups' CPU time (`sys_probe::sample_group_times`) four times a
//! second while recording. The summary lines stay the log's; this is the
//! same data at frame grain, for hitches and thread interaction the
//! averages hide. The JSON is always built and written on the dump
//! worker, never on the measured thread.
//!
//! Alignment: main frames carry their start instant; render samples carry
//! the renderer's own start instant and their packet index, GPU samples
//! their packet index. A GPU sample is placed at its packet's queue
//! submission instant when the renderer stamped one (else its render
//! start plus the offset to its submit step), then each span's start from
//! the frame's first GPU timestamp — submit-relative alignment on the
//! host clock, not a calibrated GPU wall-clock time. On Apple GPUs the marks are pass
//! boundaries, so the GPU lane is pass-grained there, as the `g_*` times
//! already are. Render and GPU samples arrive frames after their frame
//! and are deduplicated by packet index: a result repeated because no
//! new one came back attaches once.

use crate::frame_profile::{Lap, Part, Parts};
use crate::sys_probe::{GroupReading, ProcessMemory};
use aurora_net::{NetEvent, NetMilestoneKind};
use aurora_render::{GpuElement, GpuSpans, RENDER_FG_MARKS, RENDER_PHASES, RenderStats, thread_cpu};
use std::borrow::Cow;
use std::collections::{HashMap, VecDeque};
use std::fmt::Write as _;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

/// How much timeline the ring keeps (seconds of frames).
const WINDOW_US: u64 = 20_000_000;

/// Scene counts of one main-thread frame, for its frame strip event.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FrameCounts {
    pub objects: usize,
    pub visible: usize,
    pub synced: usize,
    /// Background jobs in flight at the frame.
    pub jobs: usize,
    pub geom_pending: usize,
    pub sync_backlog: usize,
    /// Candidates visited by the last list build.
    pub list_candidates: usize,
    /// Draws emitted by the last list build.
    pub list_draws: usize,
    /// Network events still queued after this frame's pump.
    pub net_queue: usize,
    /// Age of the oldest event applied this frame (ms).
    pub net_oldest_ms: usize,
    /// Network events applied this frame.
    pub net_processed: usize,
}

#[derive(Clone)]
struct MainFrame {
    seq: u64,
    start_us: u64,
    /// (lap, ms, ms spent off the processor)
    laps: Vec<(Lap, f32, f32)>,
    /// (part, ms); parts of zero are left out when recorded.
    parts: Vec<(Part, f32)>,
    counts: FrameCounts,
    /// This frame's network queue crossed `NET_SPIKE_QUEUE` upward
    /// from the previous recorded frame (decided at capture time,
    /// so pruning the predecessor cannot invent a crossing).
    net_spike: bool,
    /// Named steps over the shown threshold, costliest first.
    steps: Vec<(&'static str, f32)>,
    /// Optional per-item marks (`AURORA_PROFILE_EXTRA`): (offset from
    /// the frame's start in µs, name, ms it took).
    extras: Vec<(u64, String, f32)>,
}

#[derive(Clone)]
struct RenderSample {
    /// Renderer generation and packet index within it.
    generation: u64,
    index: u64,
    start_us: u64,
    /// (phase, ms, ms spent off the processor), in frame order.
    phases: Vec<(&'static str, f32, f32)>,
    /// Offset of the end of the submit step from `start_us` (µs): the GPU
    /// work of this packet starts there.
    submit_us: u64,
    /// Host instant at this packet's queue submission, when the
    /// renderer stamped one: the origin its GPU spans anchor to
    /// (submit-relative alignment on the host clock, not a
    /// calibrated GPU wall-clock time).
    submit_at: Option<Instant>,
    /// Draws, shadow draws, triangles and particles of this packet, for
    /// its last phase's arguments.
    draws: u32,
    shadow_draws: u32,
    triangles: u64,
    particles: u32,
    /// The render thread's frame and its idle (ms), and the input
    /// delay (ms). The main-side scalars (packet, wait, pace, the
    /// video-memory bytes) live in `Recorder::scalars`, keyed by
    /// (generation, index): they are measured building a packet but
    /// surface on the previous packet's result.
    thread_ms: f32,
    thread_idle_ms: f32,
    input_ms: f32,
    /// Frame generation did work for this packet.
    fg: bool,
}

/// Main-side measurements of one submitted packet, by its explicit
/// (generation, index) key: building the packet, waiting for the
/// render thread, pacing, and its video-memory work. Recorded from
/// the merged stats of the submission itself, joined to the packet's
/// render sample whenever that arrives (before or after).
#[derive(Clone, Copy, Default)]
struct PacketScalars {
    packet_ms: f32,
    wait_render_ms: f32,
    pace_ms: f32,
    staged_bytes: u64,
    moved_bytes: u64,
    pages_new_bytes: u64,
    pages_freed_bytes: u64,
}

#[derive(Clone)]
struct GpuSample {
    /// Renderer generation and packet index within it.
    generation: u64,
    index: u64,
    /// When the sample arrived (µs), for the ring's pruning.
    at_us: u64,
    /// (element in `GpuElement::ALL` order, start and duration, ms from
    /// the frame's first GPU timestamp).
    spans: Vec<(u16, f32, f32)>,
    /// The frame's whole GPU time (ms) as measured by the readback:
    /// the spans' sum when pass marks exist, the only GPU time
    /// there is in frame-total timer mode (no spans then).
    total_ms: f32,
}

/// One worker sample: the end of its interval and, per thread group
/// (the main thread left out), its CPU time as a share of one core (%).
struct WorkerSample {
    at_us: u64,
    /// (group, share of one core %, busiest thread's share %, threads)
    groups: Vec<(String, f64, f64, usize)>,
    /// The thread snapshot behind `groups` was complete (every listed
    /// thread's counters read): only then does a missing group mean
    /// its threads exited (a failed or partial snapshot omits a running
    /// group instead).
    groups_valid: bool,
    /// Exit-reset counters this sample emits (three per group its
    /// snapshot dropped), counted in the event budget.
    reset_events: u64,
    /// (working set, private, peak working set) in MB and page faults
    /// per second over the interval, when known.
    memory_mb: Option<(f64, f64, f64, f64)>,
    /// (thermal level, low power mode as 1 or 0), when the system
    /// reports a power state (macOS, or a launch variable sets one).
    power: Option<(f64, f64)>,
}

/// What the probe thread sends: when the interval ended, how long
/// it was (the memory rates' span), how long since the last
/// successful thread snapshot (the group shares' span: the CPU
/// baseline only advances on success, so a failed snapshot's time
/// stays in the next reading's span), each group's CPU time in
/// that span (ms) and whether the snapshot was complete when it
/// succeeded, the memory, and the system's power state when it
/// reports one.
type WorkerReading = (
    Instant,
    Duration,
    Duration,
    Option<GroupReading>,
    Option<ProcessMemory>,
    Option<crate::power_state::State>,
);

static NEXT_RECORDING_ID: AtomicU64 = AtomicU64::new(1);

/// The last [`WINDOW_US`] of frames, in arrival order in each lane.
pub struct Recorder {
    /// Stable from creation, before the first frame establishes the time origin.
    id: u64,
    epoch: Option<Instant>,
    /// The first recorded frame's start: what may enter the capture
    /// (render packets, compiles, marks). Kept apart from `epoch`,
    /// the timeline's origin, which an early login milestone can
    /// move ahead of the first frame without admitting work that
    /// started before recording began.
    capture_at: Option<Instant>,
    seq: u64,
    frames: VecDeque<MainFrame>,
    renders: VecDeque<RenderSample>,
    gpus: VecDeque<GpuSample>,
    workers: VecDeque<WorkerSample>,
    /// Pipeline compiles (when the make started, when it finished,
    /// label, worker slot), in finish order.
    compiles: VecDeque<(Instant, Instant, String, u32)>,
    /// Marks for the next recorded frame, set by `record_extras`.
    next_extras: Vec<(u64, String, f32)>,
    /// Packets already recorded (render and GPU lanes), by
    /// (generation, index): a result delivered twice is kept once.
    seen_renders: std::collections::HashSet<(u64, u64)>,
    seen_gpus: std::collections::HashSet<(u64, u64)>,
    /// Those keys again in recording order, so pruning can age
    /// them out from the front as their lane samples leave instead
    /// of rescanning both sets every frame (packets finish in
    /// order on the one render thread; readbacks harvest in slot
    /// order, so the queues are ordered bar a delayed sample).
    seen_renders_order: std::collections::VecDeque<(u64, u64)>,
    seen_gpus_order: std::collections::VecDeque<(u64, u64)>,
    /// The retained lane front at the last expiry, per lane: a key
    /// below it has aged out for good (a delayed repeat of it is
    /// dropped at recording time), while a merely out-of-order
    /// delayed key above it still joins its packet.
    render_expired_before: Option<(u64, u64)>,
    gpu_expired_before: Option<(u64, u64)>,
    /// Main-side scalars by (generation, index) with their recorded
    /// time (µs, for pruning): joined to the render sample at export.
    scalars: std::collections::HashMap<(u64, u64), (u64, PacketScalars)>,
    /// Scalar keys in recording order, for ordered expiry: the map
    /// above cannot be drained from the front by age.
    scalars_order: std::collections::VecDeque<((u64, u64), u64)>,
    /// Running count of the events the retained history would
    /// export, kept as samples enter and leave: recomputing it by
    /// scanning the ring every recorded frame would put that scan
    /// on the main thread the trace measures.
    event_estimate: u64,
    /// Groups the worker samples already recorded have reported, for
    /// charging their exit-reset counters to the next sample.
    worker_groups: std::collections::HashSet<String>,
    /// Login / network milestones on their own lane, in time order.
    /// Unlike the frame ring they are not pruned by the time window
    /// or the event cap: a login that fails seconds after the world
    /// appears must still read in a trace dumped afterwards, while
    /// frames from before the window are long gone. Bounded alone
    /// (`NET_MILESTONE_CAP`), oldest dropped first.
    net_milestones: std::collections::VecDeque<(Instant, String, String)>,
    /// Milestones dropped at the bound (from the profiler's pending
    /// queue or this lane), exported as a truncation marker so an
    /// absent milestone is not read as one the viewer never saw.
    net_evicted: u64,
    /// Page-fault counter at the previous probe sample (the rate is
    /// the difference over the interval).
    last_page_faults: Option<(u32, Instant)>,
    /// GPU name for the trace header marker, once the app names it.
    header_gpu: Option<String>,
    /// Frame generation as reported with the header, and whether it
    /// changed during the recording (then the header says "mixed"
    /// instead of rewriting the earlier frames' state).
    header_fg: Option<bool>,
    header_fg_mixed: bool,
    /// Caller marks (teleports, settings changes) as instant events
    /// on the main lane, oldest first; bounded like the other rings.
    marks: std::collections::VecDeque<(Instant, String, String)>,
    /// The window size last marked by `record_resize`, so a burst of
    /// resize events at one size marks once.
    resize_marked: Option<(u32, u32)>,
    /// When the current stretch of packets that presented nothing
    /// last got its marker (see `note_presentation`).
    not_presenting_at: Option<Instant>,
    /// The previous recorded frame's network queue depth, for the
    /// next frame's spike crossing; `None` until the first frame.
    prev_net_queue: Option<usize>,
    /// Extra header fields (key, value) the app seeds while
    /// recording; the last value per key wins.
    context: Vec<(String, String)>,
    worker_rx: Option<std::sync::mpsc::Receiver<WorkerReading>>,
    worker_stop: Option<Arc<AtomicBool>>,
    worker_handle: Option<std::thread::JoinHandle<()>>,
    /// Ring length (µs) when set; WINDOW_US otherwise.
    window_us: Option<u64>,
    /// Retained-history cap in exported events (see `EVENT_CAP`).
    event_cap: u64,
}

impl Default for Recorder {
    fn default() -> Self {
        Recorder {
            id: NEXT_RECORDING_ID.fetch_add(1, Ordering::Relaxed),
            epoch: None,
            capture_at: None,
            seq: 0,
            frames: VecDeque::new(),
            renders: VecDeque::new(),
            gpus: VecDeque::new(),
            workers: VecDeque::new(),
            compiles: VecDeque::new(),
            next_extras: Vec::new(),
            seen_renders: std::collections::HashSet::new(),
            seen_gpus: std::collections::HashSet::new(),
            seen_renders_order: std::collections::VecDeque::new(),
            seen_gpus_order: std::collections::VecDeque::new(),
            render_expired_before: None,
            gpu_expired_before: None,
            scalars: std::collections::HashMap::new(),
            scalars_order: std::collections::VecDeque::new(),
            event_estimate: 0,
            worker_groups: std::collections::HashSet::new(),
            net_milestones: std::collections::VecDeque::new(),
            net_evicted: 0,
            last_page_faults: None,
            header_gpu: None,
            header_fg: None,
            header_fg_mixed: false,
            marks: std::collections::VecDeque::new(),
            resize_marked: None,
            not_presenting_at: None,
            prev_net_queue: None,
            context: Vec::new(),
            worker_rx: None,
            worker_stop: None,
            worker_handle: None,
            window_us: None,
            event_cap: EVENT_CAP,
        }
    }
}

impl Drop for Recorder {
    fn drop(&mut self) {
        self.stop_workers();
    }
}

/// Track id of the lane carrying duration totals that are not
/// chronological slices (a bake worker's elapsed time, the sync
/// plan loop's interleaved move and full-sync totals, the network
/// pump's and results queue's interleaved batches): on the main
/// lane such a total could span past its frame and partially
/// overlap the next frame's work.
const AGGREGATED_TID: u32 = 18;

/// Track id of the `login / network` lane (19 is free: compile batch
/// lanes are 20 and up, and direct makes start at [`DIRECT_TID`]).
const NET_TID: u32 = 19;

/// Milestones kept per recording and in the profiler's pending queue
/// before a recording starts: a login is a dozen, so this covers
/// dozens of arrivals, and dropping the oldest is the bound.
pub(crate) const NET_MILESTONE_CAP: usize = 1024;

/// Render phases laid inside their parent's slice (the parent's
/// time is their sum): (child, parent).
const NESTED_PHASES: [(&str, &str); 9] = [
    ("finish_own", "finish"),
    ("finish_wait", "finish"),
    ("resources_buffer", "resources"),
    ("resources_texture", "resources"),
    ("resources_rest", "resources"),
    ("egui_rest", "egui"),
    ("egui_draw", "egui"),
    ("submit_call", "submit"),
    ("submit_after", "submit"),
];

fn nested_parent(name: &str) -> Option<&'static str> {
    NESTED_PHASES.iter().find(|&&(child, _)| child == name).map(|&(_, parent)| parent)
}

/// Network queue depth at which a frame earns a `net queue spike`
/// marker: the crossing upward (a burst arriving faster than the
/// pump drains it), once per crossing.
const NET_SPIKE_QUEUE: usize = 1000;

/// What of one arrival the timeline has already reported: the first
/// capabilities, terrain and object updates are milestones, their
/// repetitions are not. Scoped to the destination region (`active`,
/// 0 while none is known): updates of any other region — the one
/// being left, a neighbour — never spend an arrival's firsts.
#[derive(Clone, Copy, Default)]
pub(crate) struct NetArrivalSeen {
    active: u64,
    caps: bool,
    terrain: bool,
    objects: bool,
}

impl NetArrivalSeen {
    /// A new destination region: its firsts are unreported again.
    fn arrive(&mut self, handle: u64) {
        *self = Self {
            active: handle,
            ..Default::default()
        };
    }

    fn at_active(&self, handle: u64) -> bool {
        self.active != 0 && handle == self.active
    }
}

/// The login / network milestone a network event earns on the
/// `login / network` lane, if any, with its detail. Only what the
/// viewer observed: an acceptance, a handshake, a status, a count.
/// Capability values, credentials and addresses never enter it.
pub(crate) fn net_milestone_for(ev: &NetEvent, seen: &mut NetArrivalSeen) -> Option<(String, String)> {
    let one = |name: &str| Some((name.to_string(), String::new()));
    match ev {
        NetEvent::LoggedIn(login) => {
            seen.arrive(login.region_handle());
            one("login accepted")
        }
        NetEvent::MainRegionChanged { handle } => {
            seen.arrive(*handle);
            None
        }
        NetEvent::TeleportFinished { handle, .. } => {
            seen.arrive(*handle);
            None
        }
        NetEvent::RegionHandshake(_) => one("region handshake"),
        NetEvent::AgentMovementComplete { handle, .. } => {
            if !seen.at_active(*handle) {
                seen.arrive(*handle);
            }
            one("AgentMovementComplete")
        }
        NetEvent::Capabilities { handle, caps } => {
            if !seen.at_active(*handle) {
                return None;
            }
            let name = if seen.caps { "capabilities updated" } else { "capabilities seeded" };
            seen.caps = true;
            Some((name.to_string(), format!("{} capabilities", caps.len())))
        }
        NetEvent::Terrain { handle, patches } => {
            if !seen.at_active(*handle) || seen.terrain {
                None
            } else {
                seen.terrain = true;
                Some(("first terrain received".to_string(), format!("{} patches", patches.len())))
            }
        }
        NetEvent::ObjectUpdates { handle, objects } => {
            if !seen.at_active(*handle) || seen.objects {
                None
            } else {
                seen.objects = true;
                Some(("first object update received".to_string(), format!("{} objects", objects.len())))
            }
        }
        NetEvent::LoginFailed {
            mfa_required,
            tos_required,
            critical_required,
            bad_credentials,
            previous_session,
            next_server,
            unencrypted_server,
            ..
        } => {
            // the category, not the server's text: the text is the
            // dialog's, and a refusal can echo the account name
            let why = if *bad_credentials {
                "bad credentials"
            } else if *previous_session {
                "previous session still logging out"
            } else if *tos_required {
                "terms required"
            } else if *critical_required {
                "critical message required"
            } else if *mfa_required {
                "two-factor required"
            } else if next_server.is_some() {
                "redirected to another login server"
            } else if unencrypted_server.is_some() {
                "unencrypted login server"
            } else {
                "refused"
            };
            Some(("login failed".to_string(), why.to_string()))
        }
        NetEvent::LoginCanceled => one("login cancelled"),
        // the fixed category only: the reason text is the
        // server's (a kick can carry a name, an address, anything)
        // or the dialog's own wording — neither belongs in a
        // shareable trace beyond which of the two ended it. The
        // dialog itself still shows the reason, untouched.
        NetEvent::Disconnected { lost, .. } => Some((
            "disconnected".to_string(),
            if *lost { "lost" } else { "ended by the grid" }.to_string(),
        )),
        NetEvent::LoggedOut => one("logged out"),
        NetEvent::NetworkMilestone(m) => {
            let name = match m.kind {
                NetMilestoneKind::CircuitStarted => "circuit started",
                NetMilestoneKind::CircuitAcknowledged => "circuit acknowledged",
                NetMilestoneKind::CircuitGivenUp => "circuit given up",
                NetMilestoneKind::CompleteAgentMovementSent => "CompleteAgentMovement sent",
                NetMilestoneKind::CapabilitiesFailed => "capabilities failed",
                NetMilestoneKind::EventQueueStarted => "event queue started",
                NetMilestoneKind::EventQueueFirstReply => "event queue first response",
                NetMilestoneKind::EventQueueClosed => "event queue closed",
                NetMilestoneKind::EventQueueLost => "event queue lost",
            };
            let mut detail = String::new();
            let mut add = |part: String| {
                if !detail.is_empty() {
                    detail.push_str(", ");
                }
                detail.push_str(&part);
            };
            // every milestone says which region it belongs to: a
            // neighbour's queue or circuit is context, the main
            // region's is the arrival itself
            add(if m.main {
                "main region".to_string()
            } else {
                "neighbour region".to_string()
            });
            if let Some(status) = m.status {
                add(format!("status {status}"));
            }
            if let Some(ms) = m.ms {
                add(format!("{ms} ms"));
            }
            Some((name.to_string(), detail))
        }
        _ => None,
    }
}

/// Worker slot base `aurora-render` uses for direct makes (a make
/// outside a batch), and the track id base those lanes start at.
const DIRECT_WORKER_BASE: u32 = 1_000_000;
const DIRECT_TID: u32 = 1_000_000;

/// Track id of a compile lane: batch workers are `batch * 16 + slot`
/// (slot 12 is the batch's making-thread fallback), each batch in its
/// own lane range; `u32::MAX` is the old making-thread marker.
fn compile_tid(worker: u32) -> u32 {
    if worker == u32::MAX {
        17
    } else if worker >= DIRECT_WORKER_BASE {
        DIRECT_TID + (worker - DIRECT_WORKER_BASE)
    } else {
        20 + worker
    }
}

fn compile_lane_name(tid: u32) -> String {
    if tid == 17 {
        "compile main".to_owned()
    } else if tid >= DIRECT_TID {
        format!("compile direct {}", tid - DIRECT_TID + 1)
    } else {
        let worker = tid - 20;
        let (batch, slot) = (worker / 16, worker % 16);
        if slot == 12 {
            if batch == 0 {
                "compile main".to_owned()
            } else {
                format!("compile main {batch}")
            }
        } else if batch == 0 {
            format!("compile {}", slot.min(11))
        } else {
            format!("compile {batch}.{}", slot.min(11))
        }
    }
}

/// Retained-history cap in exported events, beside the time window:
/// a long or dense recording keeps the newest events up to this many
/// (the exporter streams, so memory follows the recording, not the
/// file). One 800-frame demo frame is ~150 events; 1.5M is roughly
/// ten thousand such frames, a few minutes at 120 fps.
pub const EVENT_CAP: u64 = 1_500_000;

/// Where the exporter writes: a `String` for tests, or a file/gzip
/// writer streamed event by event (a multi-GB JSON is never held).
trait OutSink: std::fmt::Write {
    fn push_char(&mut self, c: char);
    fn push_str(&mut self, s: &str);
}

impl OutSink for String {
    fn push_char(&mut self, c: char) {
        self.push(c);
    }
    fn push_str(&mut self, s: &str) {
        String::push_str(self, s);
    }
}

/// A `Write` dressed as a sink: the first write error is kept and
/// reported by `write_to`, later writes are dropped.
struct IoSink<'w> {
    w: &'w mut dyn std::io::Write,
    err: Option<std::io::Error>,
}

impl std::fmt::Write for IoSink<'_> {
    fn write_str(&mut self, s: &str) -> std::fmt::Result {
        if self.err.is_none()
            && let Err(e) = self.w.write_all(s.as_bytes())
        {
            self.err = Some(e);
        }
        Ok(())
    }
}

impl OutSink for IoSink<'_> {
    fn push_char(&mut self, c: char) {
        let mut buf = [0u8; 4];
        let _ = self.write_str(c.encode_utf8(&mut buf));
    }
    fn push_str(&mut self, s: &str) {
        let _ = self.write_str(s);
    }
}

/// Events one retained main frame exports (strip, counters, laps,
/// parts, steps, marks), as counted for the event cap.
fn frame_events(frame: &MainFrame) -> u64 {
    16 + frame.laps.iter().filter(|&&(_, ms, _)| ms > 0.0).count() as u64
        + frame.parts.len() as u64
        + frame.steps.len() as u64
        + frame.extras.len() as u64
}

fn render_events(sample: &RenderSample) -> u64 {
    14 + sample.phases.len() as u64
}

/// When a render packet's top-level phases end (µs): a packet
/// longer than the retention window starts before the cutoff yet
/// still overlaps it, so expiry and snapshot filtering go by this
/// end, not by the start (as frames expire by their end).
fn render_end_us(sample: &RenderSample) -> u64 {
    // Children occupy time inside a parent and do not extend the packet.
    sample.start_us
        + sample
            .phases
            .iter()
            .filter(|&&(name, _, _)| nested_parent(name).is_none())
            .map(|&(_, ms, _)| us(ms))
            .sum::<u64>()
}

/// Submission origin on the trace clock, shared by live and exported GPU slices.
fn gpu_submit_us(sample: &RenderSample, epoch: Option<Instant>) -> Option<u64> {
    if let Some(submitted) = sample.submit_at {
        let offset = epoch.and_then(|epoch| submitted.checked_duration_since(epoch)).unwrap_or_default();
        return Some(offset.as_micros() as u64);
    }
    (sample.submit_us != u64::MAX).then(|| sample.start_us + sample.submit_us)
}

fn gpu_events(sample: &GpuSample) -> u64 {
    1 + sample.spans.len() as u64
}

/// Events one worker sample exports: three counters per group, any
/// exit-reset counters it emits, the four memory counters and the two
/// power-state counters when present, as counted for the event cap.
fn worker_events(sample: &WorkerSample) -> u64 {
    sample.groups.len() as u64 * 3
        + sample.reset_events
        + if sample.memory_mb.is_some() { 4 } else { 0 }
        + if sample.power.is_some() { 2 } else { 0 }
}

/// Page faults per second between the last successful memory
/// reading and this one: the span runs between the two readings,
/// however many failed probes fell between them (dividing by the
/// latest probe interval alone would overstate the rate after a
/// failed sample).
fn faults_per_sec(previous: (u32, Instant), current: u32, at: Instant) -> f64 {
    current.wrapping_sub(previous.0) as f64 / at.saturating_duration_since(previous.1).as_secs_f64().max(0.001)
}

fn us(ms: f32) -> u64 {
    if ms.is_finite() && ms > 0.0 {
        // clamp to an hour: a huge finite value would saturate the
        // cast and overflow the exporter's additions
        (ms * 1000.0).min(3_600_000_000.0).round() as u64
    } else {
        0
    }
}

/// A dynamic name (a worker group) as JSON string content.
fn json_escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out
}

/// One laid slice of the timeline: the exporter's `X` events as data,
/// so the live profile viewer draws with the same queued layout,
/// clamping, and nesting the trace file uses. `args` is the JSON
/// arguments object the exporter writes for the slice.
#[derive(Clone, Debug)]
pub struct LaidEvent {
    /// Borrowed for exporter slices, owned for slices loaded from a
    /// trace file (whose names cannot be static).
    pub name: Cow<'static, str>,
    /// Chrome trace track id (1 main, 2 render, 3 GPU, 4 steps,
    /// [`AGGREGATED_TID`] totals).
    pub lane: u32,
    pub start_us: u64,
    pub dur_us: u64,
    /// Main frame sequence, or packet index on the render and GPU lanes.
    pub frame: u64,
    /// The exporter's JSON arguments for this slice.
    pub args: String,
    /// The slice's known off-CPU time (laps and render phases).
    pub off_cpu_ms: f32,
}

/// What identifies a live snapshot without laying it out: the
/// recording's epoch, the last recorded frame's sequence, and the
/// retained lens of the frame, render, and GPU rings. A caller that
/// caches a snapshot compares this first (see
/// [`Recorder::live_version`]) so an unchanged recording never pays
/// for laying slices it will only throw away.
pub type LiveVersion = (Instant, u64, usize, usize, usize);

/// A live snapshot of the retained ring for the profile viewer: the
/// laid slices of the newest `window` (see [`Recorder::live_trace`]),
/// in the same microsecond coordinates as the trace file.
#[derive(Clone, Debug)]
pub struct LiveTrace {
    /// When this recording began (its µs epoch); changes with a new
    /// recording, which invalidates a frozen view's coordinates.
    pub epoch: Instant,
    /// First slice start and the newest frame's end (µs).
    pub first_us: u64,
    pub last_us: u64,
    pub events: Vec<LaidEvent>,
}

/// The retained samples one live snapshot lays, cloned off the
/// recorder for the newest window. Cloning the raw samples (a
/// frame's laps and parts, a packet's phases) is far cheaper than
/// laying them, so the profile viewer clones on the frame thread
/// and lays on its worker: the layout — the expensive part, tens of
/// thousands of slices — never runs inside the `ui` segment the
/// viewer itself is measured in. `lay` produces exactly what
/// [`Recorder::live_trace`] produces for the same window.
pub struct LiveData {
    epoch: Instant,
    /// The window start `first_us` falls back to when no slice lays.
    empty_first_us: u64,
    frames: Vec<MainFrame>,
    renders: Vec<RenderSample>,
    /// GPU samples already filtered to the kept packets, as
    /// `live_trace` filters by its submit map.
    gpus: Vec<GpuSample>,
    scalars: std::collections::HashMap<(u64, u64), (u64, PacketScalars)>,
}

impl LiveData {
    /// Lay the cloned samples into a snapshot, with the same queued
    /// layout, clamping, and nesting as the exporter (see
    /// [`Recorder::live_trace`] for the rules this preserves).
    pub fn lay(&self) -> LiveTrace {
        let empty = LiveTrace {
            epoch: self.epoch,
            first_us: 0,
            last_us: 0,
            events: Vec::new(),
        };
        let Some(last) = self.frames.last() else {
            return empty;
        };
        let last_us = last.start_us + last.laps.iter().map(|&(_, ms, _)| us(ms)).sum::<u64>();
        let mut events: Vec<LaidEvent> = Vec::new();
        let (mut main_end, mut agg_end, mut steps_end) = (0u64, 0u64, 0u64);
        for frame in &self.frames {
            let layout = laid_frame(frame, main_end, agg_end);
            main_end = layout.main_end;
            agg_end = layout.agg_end;
            if let Some(ev) = layout.event {
                events.push(ev);
            }
            events.extend(layout.laps);
            let (steps, next) = laid_steps(frame, steps_end);
            steps_end = next;
            events.extend(steps);
        }
        let mut render_end = 0u64;
        let mut submit_at: std::collections::HashMap<(u64, u64), u64> = std::collections::HashMap::new();
        for sample in &self.renders {
            if let Some(at) = gpu_submit_us(sample, Some(self.epoch)) {
                submit_at.insert((sample.generation, sample.index), at);
            }
            let scalars = self
                .scalars
                .get(&(sample.generation, sample.index))
                .map(|&(_, s)| s)
                .unwrap_or_default();
            let (laid, next, _) = laid_render(sample, scalars, packet_counts_phase(sample), render_end);
            render_end = next;
            events.extend(laid);
        }
        // the queue runs one packet after another: a span of a
        // backlogged packet starts when the previous span ends. The
        // readbacks kept in arrival order are laid by packet, so a
        // late earlier readback is not pushed past a later packet.
        let mut gpu_samples: Vec<&GpuSample> = self.gpus.iter().collect();
        gpu_samples.sort_by_key(|s| (s.generation, s.index));
        let mut gpu_end = 0u64;
        for sample in gpu_samples {
            let base = submit_at[&(sample.generation, sample.index)];
            for &(el, start_ms, dur_ms) in &sample.spans {
                let dur = us(dur_ms);
                if dur == 0 {
                    continue;
                }
                let ts = (base + us(start_ms)).max(gpu_end);
                gpu_end = ts + dur;
                events.push(LaidEvent {
                    name: GpuElement::ALL[el as usize].key().into(),
                    lane: 3,
                    start_us: ts,
                    dur_us: dur,
                    frame: sample.index,
                    args: format!("{{\"frame\":{}}}", sample.index),
                    off_cpu_ms: 0.0,
                });
            }
        }
        let first_us = events.iter().map(|e| e.start_us).min().unwrap_or(self.empty_first_us);
        LiveTrace {
            epoch: self.epoch,
            first_us,
            last_us,
            events,
        }
    }
}

/// One main frame laid out: its frame strip event, its laps with their
/// parts (and the sync residual), and the totals the counters read.
struct FrameLayout {
    event: Option<LaidEvent>,
    laps: Vec<LaidEvent>,
    total_us: u64,
    pacing_us: u64,
    off_cpu_us: u64,
    frame_start: u64,
    main_end: u64,
    agg_end: u64,
}

/// Lay one main frame out queued behind the previous frame, exactly as
/// the exporter does: parts clamp to their lap, a part nested in
/// another part lays inside that part's slice, and duration totals
/// ride the aggregated lane.
fn laid_frame(frame: &MainFrame, main_end: u64, agg_end_in: u64) -> FrameLayout {
    let total_us: u64 = frame.laps.iter().map(|&(_, ms, _)| us(ms)).sum();
    let frame_start = frame.start_us.max(main_end);
    let event = (total_us > 0).then(|| {
        let c = &frame.counts;
        LaidEvent {
            name: "frame".into(),
            lane: 1,
            start_us: frame_start,
            dur_us: total_us,
            frame: frame.seq,
            args: format!(
                "{{\"frame\":{},\"frame_ms\":{:.3},\"objects\":{},\"visible\":{},\"synced\":{},\"jobs\":{},\"geom_pending\":{},\"sync_backlog\":{}}}",
                frame.seq,
                total_us as f64 / 1000.0,
                c.objects,
                c.visible,
                c.synced,
                c.jobs,
                c.geom_pending,
                c.sync_backlog
            ),
            off_cpu_ms: 0.0,
        }
    });
    // only the waited share of the pacing laps is pacing: their
    // on-CPU share (the between polls, the after-tail work, a GPU
    // wait that found work to do) is work time
    let pacing_us: u64 = frame
        .laps
        .iter()
        .filter(|&&(lap, _, _)| lap == Lap::Limiter || lap == Lap::Between)
        .map(|&(_, _, off)| us(off))
        .sum();
    let off_cpu_us: u64 = frame.laps.iter().map(|&(_, _, off)| us(off)).sum();
    let mut agg_end = agg_end_in;
    let mut laps: Vec<LaidEvent> = Vec::new();
    let mut cursor = frame_start;
    for &(lap, ms, off) in &frame.laps {
        let dur = us(ms);
        let lap_start = cursor;
        if dur > 0 {
            laps.push(LaidEvent {
                name: lap.key().into(),
                lane: 1,
                start_us: lap_start,
                dur_us: dur,
                frame: frame.seq,
                args: format!("{{\"frame\":{},\"off_cpu_ms\":{:.3}}}", frame.seq, off.max(0.0)),
                off_cpu_ms: off.max(0.0),
            });
        }
        let lap_end = lap_start + dur;
        let mut part_cursor = lap_start;
        // slices laid in this lap, for the parts nested in one:
        // (part, start, duration, track)
        let mut laid: Vec<(Part, u64, u64, u32)> = Vec::new();
        for &(part, pms) in &frame.parts {
            if part.parent_lap() != lap {
                continue;
            }
            if let Some(parent) = part.nested_in() {
                // its time is already its parent's: laid inside
                // the parent's slice (on the parent's track),
                // the cursor does not move
                if let Some(&(_, start, pdur, tid)) = laid.iter().find(|&&(p, _, _, _)| p == parent) {
                    let ndur = us(pms).min(pdur);
                    if ndur > 0 {
                        laps.push(LaidEvent {
                            name: part.trace_name().into(),
                            lane: tid,
                            start_us: start,
                            dur_us: ndur,
                            frame: frame.seq,
                            args: format!("{{\"frame\":{}}}", frame.seq),
                            off_cpu_ms: 0.0,
                        });
                    }
                }
                continue;
            }
            if part.aggregated() || part.interleaved() {
                // a duration total, not a chronological slice:
                // laid queued on the aggregated lane, never in
                // the main thread's running order. An
                // interleaved total is main-thread lap time
                // (clamped to the lap and consuming it, so the
                // parts after the loop and the residual stay
                // honest); an aggregated total is another
                // thread's elapsed time, unclamped and
                // consuming nothing of the collecting lap.
                let pdur = if part.interleaved() {
                    us(pms).min(lap_end.saturating_sub(part_cursor))
                } else {
                    us(pms)
                };
                if pdur > 0 {
                    let start = lap_start.max(agg_end);
                    laps.push(LaidEvent {
                        name: part.trace_name().into(),
                        lane: AGGREGATED_TID,
                        start_us: start,
                        dur_us: pdur,
                        frame: frame.seq,
                        args: format!("{{\"frame\":{},\"aggregated\":true,\"total_ms\":{pms:.3}}}", frame.seq),
                        off_cpu_ms: 0.0,
                    });
                    agg_end = start + pdur;
                    laid.push((part, start, pdur, AGGREGATED_TID));
                }
                if part.interleaved() {
                    part_cursor += pdur;
                }
                continue;
            }
            let pdur = us(pms).min(lap_end.saturating_sub(part_cursor));
            if pdur > 0 {
                laps.push(LaidEvent {
                    name: part.trace_name().into(),
                    lane: 1,
                    start_us: part_cursor,
                    dur_us: pdur,
                    frame: frame.seq,
                    args: format!("{{\"frame\":{}}}", frame.seq),
                    off_cpu_ms: 0.0,
                });
            }
            laid.push((part, part_cursor, pdur, 1));
            part_cursor += pdur;
        }
        // the sync lap's unattributed remainder, aggregated:
        // what its exclusive parts do not explain
        if matches!(lap, Lap::Sync) {
            let residual = lap_end.saturating_sub(part_cursor);
            if residual >= 50 {
                laps.push(LaidEvent {
                    name: "s_sync_residual".into(),
                    lane: 1,
                    start_us: part_cursor,
                    dur_us: residual,
                    frame: frame.seq,
                    args: format!("{{\"frame\":{},\"aggregated\":true}}", frame.seq),
                    off_cpu_ms: 0.0,
                });
            }
        }
        cursor += dur;
    }
    FrameLayout {
        event,
        laps,
        total_us,
        pacing_us,
        off_cpu_us,
        frame_start,
        main_end: cursor,
        agg_end,
    }
}

/// One frame's named steps, packed in order from the frame's start
/// (their lap is not recorded; durations exact, placement a summary
/// packing, labelled as such in the trace).
fn laid_steps(frame: &MainFrame, steps_end: u64) -> (Vec<LaidEvent>, u64) {
    let mut cursor = frame.start_us.max(steps_end);
    let mut out = Vec::new();
    for &(name, ms) in &frame.steps {
        let dur = us(ms);
        if dur > 0 {
            out.push(LaidEvent {
                name: name.into(),
                lane: 4,
                start_us: cursor,
                dur_us: dur,
                frame: frame.seq,
                args: format!("{{\"frame\":{},\"packed\":true}}", frame.seq),
                off_cpu_ms: 0.0,
            });
        }
        cursor += dur;
    }
    (out, cursor)
}

/// The phase a packet's counts ride on: `poll` when it was measured
/// this packet, else its last phase.
fn packet_counts_phase(sample: &RenderSample) -> &'static str {
    if sample.phases.iter().any(|&(n, _, _)| n == "poll") {
        "poll"
    } else {
        sample.phases.last().map_or("", |&(n, _, _)| n)
    }
}

/// Lay one render packet out queued behind the previous packet:
/// top-level phases in order, nested parts inside their parent's
/// slice. Returns the slices, the next packet's cursor, and the
/// packet's render total (nested parts counted once, through their
/// parent), the arguments exactly as the exporter writes them.
fn laid_render(sample: &RenderSample, scalars: PacketScalars, counts_on: &str, render_end: u64) -> (Vec<LaidEvent>, u64, f32) {
    let mut cursor = sample.start_us.max(render_end);
    // nested parts lay inside their parent's slice, in
    // order, without moving the cursor: (parent, its
    // start, the offset the parts have filled, its end)
    let mut parents: Vec<(&'static str, u64, u64, u64)> = Vec::new();
    let mut out: Vec<LaidEvent> = Vec::new();
    for &(name, ms, waited) in &sample.phases {
        let dur = us(ms);
        if dur > 0 {
            let mut args = format!("{{\"frame\":{},\"off_cpu_ms\":{:.3}}}", sample.index, waited.max(0.0));
            if name == counts_on {
                args.pop();
                let _ = write!(
                    args,
                    ",\"draws\":{},\"shadow_draws\":{},\"triangles\":{},\"particles\":{},\"packet_ms\":{:.3},\"wait_render_ms\":{:.3},\"thread_ms\":{:.3},\"thread_idle_ms\":{:.3},\"pace_ms\":{:.3},\"input_ms\":{:.3}}}",
                    sample.draws,
                    sample.shadow_draws,
                    sample.triangles,
                    sample.particles,
                    scalars.packet_ms.max(0.0),
                    scalars.wait_render_ms.max(0.0),
                    sample.thread_ms.max(0.0),
                    sample.thread_idle_ms.max(0.0),
                    scalars.pace_ms.max(0.0),
                    sample.input_ms.max(0.0)
                );
            }
            // clamped to the parent's end: each part's µs
            // rounding can push the last part past it. Use the most
            // recent parent so replay and later resources have separate children.
            let (at, dur) = match nested_parent(name).and_then(|parent| parents.iter_mut().rev().find(|(p, _, _, _)| *p == parent)) {
                Some((_, start, off, end)) => {
                    let at = *start + *off;
                    let dur = dur.min(end.saturating_sub(at));
                    *off += dur;
                    (at, dur)
                }
                None => (cursor, dur),
            };
            if dur > 0 {
                out.push(LaidEvent {
                    name: name.into(),
                    lane: 2,
                    start_us: at,
                    dur_us: dur,
                    frame: sample.index,
                    args,
                    off_cpu_ms: waited.max(0.0),
                });
            }
        }
        if nested_parent(name).is_none() {
            // Each occurrence opens a new parent slice for its parts.
            if NESTED_PHASES.iter().any(|&(_, p)| p == name) {
                parents.push((name, cursor, 0, cursor + dur));
            }
            cursor += dur;
        }
    }
    let render_total: f32 = sample.phases.iter().filter(|s| nested_parent(s.0).is_none()).map(|s| s.1).sum();
    (out, cursor, render_total)
}

/// Which worker samples may publish CPU rates: a snapshot has to succeed
/// once to set the baseline, and only later ones measure a delta. Until
/// then the samples still go out for their memory and power readings, with
/// no group rates (a first success after a failed start would otherwise
/// count every thread's lifetime cycles as one interval's work).
struct BaselineGate {
    primed: bool,
}

impl BaselineGate {
    fn new(startup_succeeded: bool) -> Self {
        BaselineGate { primed: startup_succeeded }
    }

    /// The rates of `sample`, or None while no baseline is established
    /// yet (a success here becomes the baseline).
    fn publish<T>(&mut self, sample: Option<T>) -> Option<T> {
        match sample {
            Some(groups) if self.primed => Some(groups),
            Some(_) => {
                self.primed = true;
                None
            }
            None => None,
        }
    }
}

impl Recorder {
    pub(crate) fn id(&self) -> u64 {
        self.id
    }

    fn at(&self, t: Instant) -> u64 {
        self.epoch
            .and_then(|e| t.checked_duration_since(e))
            .map_or(0, |d| d.as_micros() as u64)
    }

    /// Start the probe thread that samples the worker groups four times
    /// a second (`main_id` is the main thread's system id, left out of
    /// the lanes). A failed start leaves the other lanes working.
    pub fn start_workers(&mut self, main_id: u32) {
        if self.worker_handle.is_some() {
            return;
        }
        let (tx, rx) = std::sync::mpsc::sync_channel::<WorkerReading>(128);
        let stop = Arc::new(AtomicBool::new(false));
        let stopping = stop.clone();
        let spawned = std::thread::Builder::new().name("aurora-trace-probe".to_string()).spawn(move || {
            let mut before = crate::sys_probe::ThreadBaseline::default();
            // no CPU rate until a reading has established the baseline: a
            // failed one here would make the next success count every
            // thread's lifetime cycles as one interval's work
            let mut gate = BaselineGate::new(crate::sys_probe::sample_group_times(main_id, &mut before).is_some());
            let mut at = Instant::now();
            let mut ok_at = at;
            while !stopping.load(Ordering::Relaxed) {
                // in short slices, so stopping joins promptly
                for _ in 0..25 {
                    if stopping.load(Ordering::Relaxed) {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(10));
                }
                if stopping.load(Ordering::Relaxed) {
                    break;
                }
                let sample = crate::sys_probe::sample_group_times(main_id, &mut before);
                let sampled = sample.is_some();
                // the first success only sets the baseline (memory and
                // power readings below still go out with this sample)
                let groups = gate.publish(sample);
                let memory = crate::sys_probe::process_memory();
                // the real system state, not the limiter's timed-run
                // view: a recording that heats up must say so
                let power = crate::power_state::reported().then(crate::power_state::trace_state);
                let now = Instant::now();
                let elapsed = now.duration_since(at);
                at = now;
                // the group span runs since the last successful
                // snapshot (its CPU baseline kept on failure): a
                // failed sample's time stays in the next span
                let group_elapsed = now.duration_since(ok_at);
                if sampled {
                    ok_at = now;
                }
                // full (nobody drains) or gone (recorder dropped):
                // the sample is dropped, never waited on
                let _ = tx.try_send((now, elapsed, group_elapsed, groups, memory, power));
            }
        });
        match spawned {
            Ok(handle) => {
                self.worker_rx = Some(rx);
                self.worker_stop = Some(stop);
                self.worker_handle = Some(handle);
            }
            Err(e) => log::warn!("profile trace probe: {e}"),
        }
    }

    /// Stop the probe thread and take the samples it already sent.
    pub fn stop_workers(&mut self) {
        if let Some(stop) = &self.worker_stop {
            stop.store(true, Ordering::Relaxed);
        }
        self.worker_stop = None;
        if let Some(handle) = self.worker_handle.take() {
            let _ = handle.join();
        }
        self.drain_workers();
    }

    /// Take every worker sample the probe has sent so far.
    fn drain_workers(&mut self) {
        let Some(rx) = &self.worker_rx else {
            return;
        };
        while let Ok((at, _interval, group_interval, groups, memory, power)) = rx.try_recv() {
            // only a complete thread snapshot can report exits: a failed
            // one reads as no groups, a partial one omits its unread
            // groups, and neither is an exit wave (the readable groups'
            // rates and the memory counters below still ride the sample)
            let (groups, groups_valid) = match groups {
                Some(reading) => (reading.groups, reading.complete),
                None => (Vec::new(), false),
            };
            let interval_ms = group_interval.as_secs_f64() * 1000.0;
            // zero groups stay: a Perfetto counter holds its last
            // value, so an idle group must be emitted as 0.0 to fall
            let groups: Vec<(String, f64, f64, usize)> = groups
                .into_iter()
                .filter(|g| g.group != "main")
                .map(|g| {
                    (
                        g.group.clone(),
                        g.ms / interval_ms.max(1.0) * 100.0,
                        g.busiest_ms / interval_ms.max(1.0) * 100.0,
                        g.threads,
                    )
                })
                .collect();
            let memory_mb = memory.map(|m| {
                let faults_per_sec = match self.last_page_faults {
                    Some(previous) => faults_per_sec(previous, m.page_faults, at),
                    None => 0.0,
                };
                self.last_page_faults = Some((m.page_faults, at));
                (
                    m.working_set as f64 / 1_048_576.0,
                    m.private as f64 / 1_048_576.0,
                    m.peak_working_set as f64 / 1_048_576.0,
                    faults_per_sec,
                )
            });
            let power = power.map(crate::power_state::State::counters);
            if !groups.is_empty() || memory_mb.is_some() || power.is_some() {
                let now_groups: std::collections::HashSet<String> = groups.iter().map(|(group, _, _, _)| group.clone()).collect();
                let mut reset_events = 0;
                if groups_valid {
                    reset_events = self.worker_groups.difference(&now_groups).count() as u64 * 3;
                    self.worker_groups = now_groups;
                } else {
                    // an incomplete reading may omit a running group: keep
                    // the groups it did list so their exit still resets
                    self.worker_groups.extend(now_groups);
                }
                let at_us = self.at(at);
                let sample = WorkerSample {
                    at_us,
                    groups,
                    groups_valid,
                    reset_events,
                    memory_mb,
                    power,
                };
                self.event_estimate += worker_events(&sample);
                self.workers.push_back(sample);
            }
        }
    }

    /// One main-thread frame: its laps (with the off-CPU share of each),
    /// its sub-parts and its scene counts, as `FrameProfile::end_frame_at`
    /// collected them.
    pub fn record_main(
        &mut self,
        began: Instant,
        frame_ms: &[f32],
        frame_cycles: &[u64],
        parts: &Parts,
        counts: FrameCounts,
        steps: Vec<(&'static str, f32)>,
    ) {
        if self.capture_at.is_none() {
            self.capture_at = Some(began);
            if self.epoch.is_none() {
                self.epoch = Some(began);
            } else if self.frames.is_empty()
                && self.renders.is_empty()
                && self.gpus.is_empty()
                && self.workers.is_empty()
                && self.scalars.is_empty()
                && began < self.epoch.expect("just checked")
            {
                // milestones drained in with this frame set the
                // origin; it is never later than the first frame's
                // start, and nothing stored yet was measured
                // against the later one
                self.epoch = Some(began);
            }
            // compiles that started before the capture began do not
            // belong to it (they were drained in with this frame)
            let before = self.compiles.len();
            self.compiles.retain(|c| c.0 >= began);
            self.event_estimate -= (before - self.compiles.len()) as u64;
            // marks drained in with this first frame can predate it
            // (queued while unmeasured): they belong to no capture,
            // and unfiltered they would clamp to the origin
            self.marks.retain(|(at, _, _)| *at >= began);
        }
        self.drain_workers();
        let start_us = self.at(began);
        self.seq += 1;
        let laps = Lap::ALL
            .iter()
            .map(|&lap| {
                let i = lap as usize;
                let ms = frame_ms.get(i).copied().unwrap_or(0.0);
                let off = thread_cpu::waited_ms(ms, frame_cycles.get(i).copied().unwrap_or(0));
                (lap, ms, off)
            })
            .collect();
        let parts = Part::ALL
            .iter()
            .filter_map(|&part| {
                let ms = parts.ms(part);
                (ms > 0.0).then_some((part, ms))
            })
            .collect();
        let net_spike = self
            .prev_net_queue
            .is_some_and(|prev| prev < NET_SPIKE_QUEUE && counts.net_queue >= NET_SPIKE_QUEUE);
        self.prev_net_queue = Some(counts.net_queue);
        let frame = MainFrame {
            seq: self.seq,
            start_us,
            laps,
            parts,
            counts,
            net_spike,
            steps,
            extras: std::mem::take(&mut self.next_extras),
        };
        self.event_estimate += frame_events(&frame);
        self.frames.push_back(frame);
        self.prune(start_us);
    }

    /// The packet build and handoff wait measured by the render call
    /// are that call's own (the packet it just submitted): they amend
    /// the current frame's record, in part order, after it is taken.
    pub fn amend_render_parts(&mut self, packet_ms: f32, wait_ms: f32) {
        let Some(frame) = self.frames.back_mut() else {
            return;
        };
        for (part, ms) in [(Part::RenderPacket, packet_ms), (Part::RenderWait, wait_ms)] {
            if ms <= 0.0 {
                continue;
            }
            // in `Part::ALL` order, not by discriminant: the agent parts
            // before the render ones sit earlier in execution but have
            // larger discriminants, and the stored order is what the
            // layout reads
            let place = |part: Part| Part::ALL.iter().position(|&known| known == part).unwrap_or(usize::MAX);
            let target = place(part);
            let at = frame
                .parts
                .iter()
                .position(|&(known, _)| place(known) > target)
                .unwrap_or(frame.parts.len());
            frame.parts.insert(at, (part, ms));
            // the frame now exports one more event than the
            // estimate counted at `record_main`: keep the running
            // total honest, or its later eviction subtracts a part
            // that was never added (and over-admits history)
            self.event_estimate += 1;
        }
    }

    /// A packet that presented nothing (an occluded window, a
    /// sleeping display, a surface with no image to acquire) as a
    /// `not presenting` mark: the first of a stretch and one a
    /// second while it lasts, so the frames ticking on with no
    /// draws are visible without spamming the lane. Noted here, at
    /// recording time, so skipped packets (no start, no phases)
    /// count too — they are the case the marker exists for.
    fn note_presentation(&mut self, at: Instant, presented: bool, frame: u64, draws: u32) {
        if presented {
            self.not_presenting_at = None;
            return;
        }
        if self
            .not_presenting_at
            .is_none_or(|since| at.saturating_duration_since(since) >= Duration::from_secs(1))
        {
            self.not_presenting_at = Some(at);
            let detail = format!("frame {frame}, draws {draws}");
            self.record_mark_at(at, "not presenting", &detail);
        }
    }

    /// The render thread's phases of one packet, by its
    /// (generation, index) key.
    pub fn record_render(&mut self, stats: &RenderStats) {
        let index = stats.frame_index;
        // a packet that started before the capture began does not
        // belong to it (the queue is also drained unmeasured, so
        // this only catches packets finished across the boundary)
        if stats
            .render_started
            .is_some_and(|started| self.capture_at.is_some_and(|capture| started < capture))
        {
            return;
        }
        // a packet with no render start presented nothing: note
        // its presentation (the marker is rate-limited inside, so
        // repeated polls of it stay cheap), but retain no dedup
        // key for it — during a long presentation gap every
        // skipped packet would leave one, unbounded, and pruning
        // has no render sample of theirs to age the keys out by
        let Some(started) = stats.render_started else {
            self.note_presentation(Instant::now(), stats.presented, index, stats.draws);
            return;
        };
        // a packet whose dedupe key already aged out (at or below the
        // expiry watermark, this is a late repeat of it) is gone
        // for good, not recorded a second time
        if self.render_expired_before.is_some_and(|w| (stats.generation, index) <= w) {
            return;
        }
        if !self.seen_renders.insert((stats.generation, index)) {
            return;
        }
        self.seen_renders_order.push_back((stats.generation, index));
        self.note_presentation(started, stats.presented, index, stats.draws);
        // The journal replay counted in `resources` ran before the
        // acquire step this packet is anchored to (`render_started`),
        // with presentation setup between its end and that anchor:
        // laid as its own first slice at its actual start (also
        // named `resources`), the setup gap as a `setup` slice
        // after it, and the `resources` phase keeping only its own
        // later work, so later phases keep their actual offsets.
        // The replay's nested buffer/texture parts nest in the
        // replay slice and the rest is split between the two
        // `resources` slices (the replay's remainder in the first,
        // the later work in the second): each child stays attached
        // to its own interval instead of being clamped into the
        // replay's.
        let writes = stats.writes_ms.max(0.0);
        let phase_of = |step: &str| RENDER_PHASES.iter().position(|p| *p == step);
        let phase_ms = |step: &str| phase_of(step).map_or(0.0, |i| stats.cpu_phases[i].max(0.0));
        let phase_wait = |step: &str| phase_of(step).map_or(0.0, |i| stats.cpu_waits[i]);
        let buffer_raw = phase_ms("resources_buffer");
        let texture_raw = phase_ms("resources_texture");
        let replay_rest_raw = (writes - buffer_raw - texture_raw).max(0.0);
        let later_rest = (phase_ms("resources_rest") - replay_rest_raw).max(0.0);
        // the offset of the acquire step from the sample start: the
        // replay's actual span when its start was stamped (the
        // setup gap included), else the replay's duration alone,
        // the sample starting that far before `render_started`. A
        // replay that began before the timeline's origin (recording
        // started during its setup: its acquire passes the capture
        // guard above, its start does not) begins at the origin
        // instead: `at` would clamp the start to the origin while
        // the full prefix pushed acquire past its actual place. One
        // that overlaps the origin (its start before it, its end
        // after) has that prefix cut off (`replay_cut`): the replay
        // slice and its children keep only the part after the
        // origin, so acquire stays at its actual instant rather
        // than being pushed later by the whole replay.
        let (mut cursor, sample_start, replay_cut) = match stats.writes_started {
            Some(w0) if writes > 0.0 && w0 <= started => match self.epoch {
                Some(epoch) if w0 < epoch => {
                    let cut = epoch.duration_since(w0).as_secs_f32() * 1000.0;
                    let prefix = started.duration_since(epoch).as_secs_f32() * 1000.0;
                    if cut < writes {
                        let clipped = writes - cut;
                        if prefix >= clipped {
                            (prefix, 0, cut)
                        } else {
                            (clipped, self.at(started).saturating_sub(us(clipped)), cut)
                        }
                    } else if prefix >= writes {
                        // wholly before the origin: laid at the origin
                        (prefix, 0, 0.0)
                    } else {
                        // ended before the origin: omitted with its
                        // children; the setup gap up to acquire stays
                        (prefix, 0, writes)
                    }
                }
                _ => {
                    let prefix = started.duration_since(w0).as_secs_f32() * 1000.0;
                    if prefix >= writes {
                        (prefix, self.at(w0), 0.0)
                    } else {
                        (writes, self.at(started).saturating_sub(us(writes)), 0.0)
                    }
                }
            },
            _ => (writes, self.at(started).saturating_sub(us(writes)), 0.0),
        };
        let replay_ms = writes - replay_cut;
        // a child of the replay, laid at `start` ms into it: only
        // the part after `replay_cut` is kept
        let clip = |start: f32, len: f32| -> f32 { (start + len).max(replay_cut) - start.max(replay_cut) };
        let buffer_ms = clip(0.0, buffer_raw);
        let texture_ms = clip(buffer_raw, texture_raw);
        let replay_rest = clip(buffer_raw + texture_raw, replay_rest_raw);
        let gap = (cursor - replay_ms).max(0.0);
        let mut phases = Vec::new();
        let mut submit_us = None;
        // a frame generation mark's interval, laid at its measured
        // length where it ran so the phases after it keep their offsets
        let push_fg = |phases: &mut Vec<(&'static str, f32, f32)>, cursor: &mut f32, i: usize| {
            let ms = stats.cpu_fg[i].max(0.0);
            if us(ms) > 0 {
                phases.push((RENDER_FG_MARKS[i], ms, 0.0));
            }
            *cursor += ms;
        };
        for (i, &name) in RENDER_PHASES.iter().enumerate() {
            match name {
                "egui" => push_fg(&mut phases, &mut cursor, 0),
                "finish" => push_fg(&mut phases, &mut cursor, 1),
                "present" => {
                    for k in 2..RENDER_FG_MARKS.len() {
                        push_fg(&mut phases, &mut cursor, k);
                    }
                }
                _ => {}
            }
            if name == "acquire" {
                if us(replay_ms) > 0 {
                    phases.push(("resources", replay_ms, 0.0));
                }
                if us(gap) > 0 {
                    phases.push(("setup", gap, 0.0));
                }
                if us(replay_ms) > 0 {
                    if us(buffer_ms) > 0 {
                        phases.push(("resources_buffer", buffer_ms, phase_wait("resources_buffer")));
                    }
                    if us(texture_ms) > 0 {
                        phases.push(("resources_texture", texture_ms, phase_wait("resources_texture")));
                    }
                    // the replay's own remainder of `resources_rest`
                    if us(replay_rest) > 0 {
                        phases.push(("resources_rest", replay_rest, phase_wait("resources_rest")));
                    }
                }
            }
            let ms = match name {
                "resources" => (stats.cpu_phases[i] - writes).max(0.0),
                // laid with the replay slice above (or in their
                // usual place when there was no replay)
                "resources_buffer" | "resources_texture" => {
                    if writes > 0.0 {
                        0.0
                    } else {
                        stats.cpu_phases[i]
                    }
                }
                // the later work's share of the rest
                "resources_rest" => {
                    if writes > 0.0 {
                        later_rest
                    } else {
                        stats.cpu_phases[i]
                    }
                }
                _ => stats.cpu_phases[i],
            };
            // a nested part (`finish_own` in `finish`, and the
            // other parents' parts) is recorded, but does not
            // advance the packet's running cursor: its parent,
            // whose time is the parts' sum, already did
            if nested_parent(name).is_none() {
                cursor += ms.max(0.0);
            }
            if name == "submit" {
                submit_us = Some(us(cursor));
            }
            if us(ms) > 0 {
                phases.push((name, ms, stats.cpu_waits[i]));
            }
        }
        if phases.is_empty() {
            return;
        }
        let sample = RenderSample {
            generation: stats.generation,
            index,
            start_us: sample_start,
            phases,
            submit_us: submit_us.unwrap_or(u64::MAX),
            submit_at: stats.submit_instant,
            draws: stats.draws,
            shadow_draws: stats.shadow_draws,
            triangles: stats.triangles,
            particles: stats.particles,
            thread_ms: stats.thread_ms,
            thread_idle_ms: stats.thread_idle_ms,
            // the presented packet's own input delay, not a main-side
            // scalar: the renderer sets it on that packet's stats
            input_ms: stats.input_ms.unwrap_or(0.0),
            // frame generation did work for this packet (its own FG
            // slots were timed; the harvested duration in `gpu_fg`
            // can be a just-finished FG packet's and must not set
            // this packet's flag)
            fg: stats.fg_timed,
        };
        self.event_estimate += render_events(&sample);
        self.renders.push_back(sample);
    }

    /// The main-side scalars of the packet the merged stats describe
    /// building (`packet_generation`/`packet_index`, stamped by the
    /// renderer at submission): joined to that packet's render sample
    /// at export, whenever it arrives.
    pub fn record_scalars(&mut self, stats: &RenderStats, at: Instant) {
        let scalars = PacketScalars {
            packet_ms: stats.packet_ms,
            wait_render_ms: stats.wait_render_ms,
            pace_ms: stats.pace_ms,
            staged_bytes: stats.memory_work.staged_bytes,
            moved_bytes: stats.memory_work.moved_bytes,
            pages_new_bytes: stats.memory_work.pages_new_bytes,
            pages_freed_bytes: stats.memory_work.pages_freed_bytes,
        };
        let key = (stats.packet_generation, stats.packet_index);
        let at_us = self.at(at);
        match self.scalars.insert(key, (at_us, scalars)) {
            None => {
                self.event_estimate += 1;
                self.scalars_order.push_back((key, at_us));
            }
            // a refreshed record (the same default packet key over
            // consecutive polls): queue its new time too, or the
            // stale entry expires it early — or, with the guard in
            // `expire_scalars`, never expires it at all
            Some((known, _)) if known != at_us => self.scalars_order.push_back((key, at_us)),
            Some(_) => {}
        }
    }

    /// GPU timestamp readbacks, by the (generation, index) of each
    /// packet they measure. Every harvested sample counts: one
    /// harvest can ready two readback slots, and only the latest
    /// reaches `gpu_spans`, so the queued samples ride first and
    /// the latest-value pair is the fallback for a snapshot that
    /// carries none (tests, other producers).
    pub fn record_gpu(&mut self, stats: &RenderStats, at: Instant) {
        if stats.gpu_samples_len > 0 {
            for &(index, spans) in &stats.gpu_samples[..stats.gpu_samples_len as usize] {
                self.record_gpu_one(stats.generation, index, &spans, at);
            }
            return;
        }
        let (Some(index), Some(spans)) = (stats.gpu_frame_index, stats.gpu_spans) else {
            return;
        };
        self.record_gpu_one(stats.generation, index, &spans, at);
    }

    fn record_gpu_one(&mut self, generation: u64, index: u64, spans: &GpuSpans, at: Instant) {
        // a readback whose dedupe key already aged out (at or below
        // the expiry watermark, this is a delayed repeat of it) is
        // gone for good, not recorded a second time; one merely
        // out of order above the watermark still joins its packet
        if self.gpu_expired_before.is_some_and(|w| (generation, index) <= w) {
            return;
        }
        if !self.seen_gpus.insert((generation, index)) {
            return;
        }
        self.seen_gpus_order.push_back((generation, index));
        let total_ms = spans.total_ms;
        // the producer emits spans grouped by element, not in time
        // order; the exporter queues the GPU lane in list order, so
        // lay them chronologically first
        let mut spans: Vec<(u16, f32, f32)> = spans.spans[..(spans.len as usize).min(spans.spans.len())]
            .iter()
            .filter(|s| s.dur_ms > 0.0 && (s.element as usize) < GpuElement::ALL.len())
            .map(|s| (s.element, s.start_ms, s.dur_ms))
            .collect();
        spans.sort_by(|a, b| a.1.total_cmp(&b.1));
        let sample = GpuSample {
            generation,
            index,
            at_us: self.at(at),
            spans,
            total_ms,
        };
        self.event_estimate += gpu_events(&sample);
        self.gpus.push_back(sample);
    }

    /// Names the GPU and frame generation for the trace header
    /// marker (the app reports them while recording).
    pub fn set_header(&mut self, gpu: &str, frame_generation: bool) {
        if self.header_gpu.as_deref() != Some(gpu) {
            self.header_gpu = Some(gpu.to_string());
        }
        match self.header_fg {
            None => self.header_fg = Some(frame_generation),
            Some(known) if known != frame_generation => self.header_fg_mixed = true,
            Some(_) => {}
        }
    }

    /// Login / network milestones drained from the profiler's
    /// pending queue: placed on their own lane, kept (bounded)
    /// outside the frame ring and the event cap, so a recording
    /// started before the login — or one that collects milestones
    /// queued while it was off — still shows the arrival after the
    /// frames that carried it have aged out of the window. The
    /// capture's origin becomes the earliest milestone still
    /// pending, ahead of its first frame, when none is set yet:
    /// the frames' own starts were measured from the first frame,
    /// so the origin only moves before any frame is recorded.
    pub fn record_net_milestones(&mut self, incoming: Vec<(Instant, String, String)>) {
        if incoming.is_empty() {
            return;
        }
        if self.epoch.is_none() {
            self.epoch = incoming.iter().map(|(at, _, _)| *at).min();
        }
        self.net_milestones.extend(incoming);
        self.net_milestones.make_contiguous().sort_unstable_by_key(|m| m.0);
        if self.net_milestones.len() > NET_MILESTONE_CAP {
            let excess = self.net_milestones.len() - NET_MILESTONE_CAP;
            self.net_milestones.drain(..excess);
            self.net_evicted = self.net_evicted.saturating_add(excess as u64);
        }
    }

    /// Milestones dropped before reaching this recording (the
    /// profiler's pending queue bound): counted for the lane's
    /// truncation marker.
    pub fn record_net_milestones_evicted(&mut self, dropped: u64) {
        if dropped > 0 {
            self.net_evicted = self.net_evicted.saturating_add(dropped);
        }
    }

    /// An instant mark on the main lane (a teleport starting, a
    /// settings change), with a short detail such as the destination.
    pub fn record_mark(&mut self, name: &str, detail: &str) {
        self.record_mark_at(Instant::now(), name, detail);
    }

    /// [`Self::record_mark`] at a known instant (a render-thread
    /// event drained with the frame that followed it).
    pub fn record_mark_at(&mut self, at: Instant, name: &str, detail: &str) {
        // a mark from before this capture (queued while unmeasured
        // and drained late) would export at the origin: reject it,
        // keeping marks of the capture's own first frames
        if self.capture_at.is_some_and(|capture| at < capture) {
            return;
        }
        if self.marks.len() >= 4096 {
            self.marks.pop_front();
        }
        self.marks.push_back((at, name.to_string(), detail.to_string()));
    }

    /// A window resize as an instant mark (its new size): each
    /// resize rebuilds the render targets, and one mark per size
    /// keeps a drag's burst of events from flooding the lane.
    /// A window resize at the handler's start instant, with the
    /// rebuild's duration in the detail: each resize rebuilds the
    /// render targets, and one mark per size keeps a drag's burst of
    /// events from flooding the lane.
    pub fn record_resize_at(&mut self, at: Instant, width: u32, height: u32, ms: f32) {
        if self.resize_marked == Some((width, height)) {
            return;
        }
        self.resize_marked = Some((width, height));
        let detail = format!("{width}x{height}, {ms:.1} ms");
        self.record_mark_at(at, "window resized", &detail);
    }

    /// One extra header field (the region at dump time); a repeated
    /// key replaces its value. A change of region once frames are
    /// being recorded also leaves a mark: the new region has loaded
    /// (a teleport's arrival, or a walk across the boundary), which
    /// the teleport mark alone cannot show.
    pub fn set_context(&mut self, key: &str, value: &str) {
        let mut region_changed = false;
        if let Some((_, known)) = self.context.iter_mut().find(|(k, _)| k == key) {
            region_changed = key == "region" && known != value;
            // the header's machine fields are written at the
            // first retained frame, so a change during the recording
            // (a vsync switch, a move to another monitor, a GPU
            // recovery replacing the renderer and its sampled Metal
            // baseline) makes the field "mixed" (sticky, like frame
            // generation's) rather than silently rewriting the
            // earlier baseline
            let mixed_key = matches!(
                key,
                "present_mode" | "screen_hz" | "gpu_timestamps" | "metal_recommended_mb" | "metal_allocated_at_renderer_start_mb"
            );
            if mixed_key && *known != "mixed" && known != value && self.epoch.is_some() {
                *known = "mixed".to_string();
            } else if !mixed_key || *known != "mixed" {
                // ordinary keys always update, even from a value that
                // happens to read "mixed" (a region can be named so)
                *known = value.to_string();
            }
        } else if self.context.len() < 64 {
            self.context.push((key.to_string(), value.to_string()));
        }
        if region_changed && self.epoch.is_some() {
            self.record_mark("region changed", value);
        }
    }

    /// Set the ring length in seconds (clamped to 1..=3600).
    pub fn set_window(&mut self, seconds: u64) {
        self.window_us = Some(seconds.clamp(1, 3600) * 1_000_000);
    }

    /// Set the retained-history cap in exported events (at least the
    /// newest frame's worth is always kept).
    pub fn set_event_cap(&mut self, cap: u64) {
        self.event_cap = cap.max(1_000);
    }

    /// How many events the retained history would export, as counted
    /// from the stored pieces (the header reports it as an estimate).
    /// Kept as a running total (see `event_estimate`), never rescanned.
    pub fn retained_events(&self) -> u64 {
        self.event_estimate
    }

    /// Drop scalar records recorded before `before_us`, oldest
    /// first (the order queue): a record re-recorded under the same
    /// key keeps its newer time and survives its stale queue entry.
    /// A scalar whose render sample is still retained stays with
    /// it (its render start can be after the cutoff its recording
    /// time fell behind): the render sample's own drop removes it
    /// below, so the export never reads zeroes for a kept packet.
    fn expire_scalars(&mut self, before_us: u64) {
        while self.scalars_order.front().is_some_and(|&(_, at_us)| at_us < before_us) {
            let (key, at_us) = self.scalars_order.pop_front().expect("checked");
            if self.scalars.get(&key).is_some_and(|&(at, _)| at == at_us) && !self.seen_renders.contains(&key) {
                self.scalars.remove(&key);
                self.event_estimate = self.event_estimate.saturating_sub(1);
            }
        }
    }

    /// Drop compile records finished before `before_us`, oldest
    /// finish first (the deque is sorted by finish on every batch).
    fn expire_compiles(&mut self, before_us: u64) {
        while self.compiles.front().is_some_and(|c| self.at(c.1) < before_us) {
            self.compiles.pop_front();
            self.event_estimate = self.event_estimate.saturating_sub(1);
        }
    }

    /// Age dedupe keys out from the front of their recording order
    /// while they fall behind the retained front of their lane:
    /// each key leaves once, so pruning costs what aged out, not a
    /// scan of the whole set per frame. An out-of-order delayed
    /// key sits behind newer ones in the queue and leaves when
    /// they do; the rare unbounded residue falls back to one
    /// retain pass. (The watermark guard at recording time keeps
    /// a repeat arriving after its key aged out from recording
    /// twice, without rejecting merely out-of-order arrivals.)
    fn expire_seen(
        order: &mut std::collections::VecDeque<(u64, u64)>,
        seen: &mut std::collections::HashSet<(u64, u64)>,
        watermark: &mut Option<(u64, u64)>,
        front: Option<(u64, u64)>,
    ) {
        let Some(front) = front else {
            return;
        };
        // advance only to keys actually removed: the retained front's
        // key must not raise the watermark past older keys that are
        // still pending (a newer readback can be harvested before an
        // older one, and the older must still record when it arrives)
        let mut popped: Option<(u64, u64)> = None;
        while order.front().is_some_and(|key| *key < front) {
            let key = order.pop_front().expect("checked");
            seen.remove(&key);
            popped = Some(popped.map_or(key, |max| max.max(key)));
        }
        if order.len() > 65_536 {
            let mut removed: Option<(u64, u64)> = None;
            seen.retain(|key| {
                if *key < front {
                    removed = Some(removed.map_or(*key, |max| max.max(*key)));
                    false
                } else {
                    true
                }
            });
            order.retain(|key| *key >= front);
            if let Some(key) = removed {
                popped = Some(popped.map_or(key, |max| max.max(key)));
            }
        }
        if let Some(key) = popped {
            *watermark = Some(watermark.map_or(key, |max| max.max(key)));
        }
    }

    fn prune(&mut self, latest_start_us: u64) {
        let cutoff = latest_start_us.saturating_sub(self.window_us.unwrap_or(WINDOW_US));
        // expire by frame end, not start: a frame longer than the
        // window straddles the cutoff and is still the hitch being
        // profiled while it runs (the event cap limits separately)
        while self
            .frames
            .front()
            .is_some_and(|f| f.start_us + f.laps.iter().map(|&(_, ms, _)| us(ms)).sum::<u64>() <= cutoff)
        {
            let dropped = self.frames.pop_front().expect("checked");
            self.event_estimate -= frame_events(&dropped);
        }
        // packets expire by their end, like frames above: one
        // longer than the window still overlaps the cutoff
        while self.renders.front().is_some_and(|r| render_end_us(r) <= cutoff) {
            let dropped = self.renders.pop_front().expect("checked");
            self.event_estimate -= render_events(&dropped);
            if self.scalars.remove(&(dropped.generation, dropped.index)).is_some() {
                self.event_estimate = self.event_estimate.saturating_sub(1);
            }
        }
        while self.gpus.front().is_some_and(|g| g.at_us < cutoff) {
            let dropped = self.gpus.pop_front().expect("checked");
            self.event_estimate -= gpu_events(&dropped);
        }
        while self.workers.front().is_some_and(|w| w.at_us < cutoff) {
            let dropped = self.workers.pop_front().expect("checked");
            self.event_estimate -= worker_events(&dropped);
        }
        self.expire_compiles(cutoff);
        self.expire_scalars(cutoff);
        // dedupe keys older than the retained front of each lane go
        let render_front = self.renders.front().map(|f| (f.generation, f.index));
        let gpu_front = self.gpus.front().map(|f| (f.generation, f.index));
        Self::expire_seen(
            &mut self.seen_renders_order,
            &mut self.seen_renders,
            &mut self.render_expired_before,
            render_front,
        );
        Self::expire_seen(
            &mut self.seen_gpus_order,
            &mut self.seen_gpus,
            &mut self.gpu_expired_before,
            gpu_front,
        );
        self.fit_event_cap();
    }

    /// Enforce the event cap after a frame's lane samples, scalars and
    /// amended parts have joined it: the cap applies to those too, not
    /// only to the frame record `record_main` pruned for. Keeps at
    /// least the newest frame.
    pub fn enforce_event_cap(&mut self) {
        self.fit_event_cap();
    }

    fn fit_event_cap(&mut self) {
        // the event cap, beside the time window: drop the oldest
        // frames (and lane samples before them) until the retained
        // history fits, keeping at least the newest frame
        while self.event_estimate > self.event_cap && self.frames.len() > 1 {
            let dropped_frame = self.frames.pop_front().expect("two frames");
            self.event_estimate -= frame_events(&dropped_frame);
            let Some(front) = self.frames.front() else {
                break;
            };
            let start = front.start_us;
            while self.renders.front().is_some_and(|r| r.start_us < start) {
                let dropped = self.renders.pop_front().expect("checked");
                self.event_estimate -= render_events(&dropped);
                if self.scalars.remove(&(dropped.generation, dropped.index)).is_some() {
                    self.event_estimate = self.event_estimate.saturating_sub(1);
                }
            }
            while self.gpus.front().is_some_and(|g| g.at_us < start) {
                let dropped = self.gpus.pop_front().expect("checked");
                self.event_estimate -= gpu_events(&dropped);
            }
            while self.workers.front().is_some_and(|w| w.at_us < start) {
                let dropped = self.workers.pop_front().expect("checked");
                self.event_estimate -= worker_events(&dropped);
            }
            // the scalars and compiles that aged out with the
            // dropped frame leave the estimate too, before the cap
            // is rechecked: they can be what makes it fit, and the
            // next frame must not be dropped for their sake
            self.expire_scalars(start);
            self.expire_compiles(start);
        }
        // the cap binds the scalar and compile records too: once
        // the history they joined is dropped, they go with it (a
        // scalar whose packet never arrives is dropped here as soon
        // as it ages past the retained frames)
        if let Some(front) = self.frames.front() {
            let start = front.start_us;
            self.expire_scalars(start);
            self.expire_compiles(start);
            // caller marks older than the retained front go too: a
            // stale mark would stretch the timeline into an interval
            // whose frames are no longer kept
            while self.marks.front().is_some_and(|m| self.at(m.0) < start) {
                self.marks.pop_front();
            }
            let render_front = self.renders.front().map(|f| (f.generation, f.index));
            let gpu_front = self.gpus.front().map(|f| (f.generation, f.index));
            Self::expire_seen(
                &mut self.seen_renders_order,
                &mut self.seen_renders,
                &mut self.render_expired_before,
                render_front,
            );
            Self::expire_seen(
                &mut self.seen_gpus_order,
                &mut self.seen_gpus,
                &mut self.gpu_expired_before,
                gpu_front,
            );
        }
    }

    /// Per-item marks for the next recorded frame (`AURORA_PROFILE_EXTRA`):
    /// (offset from the frame's start in µs, name, ms it took).
    pub fn record_extras(&mut self, marks: Vec<(u64, String, f32)>) {
        self.next_extras.extend(marks);
    }

    /// Pipeline compiles drained from the renderer: (when each make
    /// started, when it finished, its label, worker slot).
    pub fn record_compiles(&mut self, compiles: Vec<(Instant, Instant, String, u32)>) {
        // only compiles that started inside this capture belong to
        // it: a compile spanning the capture's start (or a previous
        // recording) is dropped, never back-dated into the trace
        let capture = self.capture_at;
        let before = self.compiles.len();
        self.compiles
            .extend(compiles.into_iter().filter(|c| capture.is_none_or(|e| c.0 >= e)));
        self.event_estimate += (self.compiles.len() - before) as u64;
        self.compiles.make_contiguous().sort_unstable_by_key(|c| c.1);
    }

    pub fn frame_count(&self) -> usize {
        self.frames.len()
    }

    /// The [`LiveVersion`] of the snapshot [`live_trace`](Recorder::live_trace)
    /// would lay now, or `None` before the recording's epoch is set.
    /// Reading it touches only the epoch, the frame sequence counter,
    /// and the ring lengths — never the retained samples themselves —
    /// so the profile viewer can poll it every frame and lay slices
    /// only when the recording actually moved.
    pub fn live_version(&self) -> Option<LiveVersion> {
        self.epoch
            .map(|epoch| (epoch, self.seq, self.frames.len(), self.renders.len(), self.gpus.len()))
    }

    /// The laid slices of the newest `window_us` of the ring, for the
    /// live profile viewer: the same queued layout, clamping, and
    /// nesting as the exporter's `X` events (main frame strip, laps
    /// and parts, steps, render phases, GPU spans, aggregated
    /// totals), without counters, instants, or compile lanes. Layout
    /// cursors restart at the window's first frame, so a frame queued
    /// behind an older overrunning frame lays at its own start
    /// instead; every later frame queues exactly as exported. Render
    /// and GPU samples keep a second of lookback past the window, so
    /// a packet still lands beside its frame.
    /// Clone the samples of the newest `window_us` for laying on
    /// another thread (see [`LiveData`]): frames from the window
    /// start, render samples with their second of lookback, the GPU
    /// samples of the kept packets, and those packets' scalars.
    /// `None` before the recording's epoch is set.
    pub fn live_data(&self, window_us: u64) -> Option<LiveData> {
        let epoch = self.epoch?;
        let empty = || LiveData {
            epoch,
            empty_first_us: 0,
            frames: Vec::new(),
            renders: Vec::new(),
            gpus: Vec::new(),
            scalars: HashMap::new(),
        };
        let Some(last) = self.frames.back() else {
            return Some(empty());
        };
        let last_us = last.start_us + last.laps.iter().map(|&(_, ms, _)| us(ms)).sum::<u64>();
        let from_us = last_us.saturating_sub(window_us.max(1));
        // frames overlapping the window, not only starting inside
        // it: a frame longer than the window (the hitch being
        // profiled) starts before the cutoff and must still lay
        let frames: Vec<MainFrame> = self
            .frames
            .iter()
            .filter(|f| f.start_us + f.laps.iter().map(|&(_, ms, _)| us(ms)).sum::<u64>() > from_us)
            .cloned()
            .collect();
        let render_from = from_us.saturating_sub(1_000_000);
        // by packet end, not start: a packet longer than the
        // lookback still overlaps the window and is the only
        // carrier of its GPU spans' submit time
        let renders: Vec<RenderSample> = self.renders.iter().filter(|r| render_end_us(r) > render_from).cloned().collect();
        let mut keys: std::collections::HashSet<(u64, u64)> = std::collections::HashSet::new();
        let mut submit_keys: std::collections::HashSet<(u64, u64)> = std::collections::HashSet::new();
        for sample in &renders {
            keys.insert((sample.generation, sample.index));
            if gpu_submit_us(sample, Some(epoch)).is_some() {
                submit_keys.insert((sample.generation, sample.index));
            }
        }
        let scalars: HashMap<(u64, u64), (u64, PacketScalars)> = self
            .scalars
            .iter()
            .filter(|(key, _)| keys.contains(*key))
            .map(|(key, value)| (*key, *value))
            .collect();
        let gpus: Vec<GpuSample> = self
            .gpus
            .iter()
            .filter(|g| submit_keys.contains(&(g.generation, g.index)))
            .cloned()
            .collect();
        Some(LiveData {
            epoch,
            empty_first_us: from_us,
            frames,
            renders,
            gpus,
            scalars,
        })
    }

    // test-only: the inline snapshot the equivalence tests lay
    // `live_data` against; production callers lay through the
    // viewer's worker from `live_data` instead
    #[cfg(test)]
    pub fn live_trace(&self, window_us: u64) -> LiveTrace {
        match self.live_data(window_us) {
            Some(data) => data.lay(),
            None => LiveTrace {
                epoch: Instant::now(),
                first_us: 0,
                last_us: 0,
                events: Vec::new(),
            },
        }
    }

    /// Chrome trace JSON: complete (`X`) events in microseconds, one
    /// thread per lane (main, aurora-render, GPU), thread names as
    /// metadata events, plus counter tracks (worker groups and process
    /// memory from the probe samples; scene and packet counts every
    /// fourth frame). Each main frame also carries a `frame` strip
    /// event over its laps with the frame's scene counts, and a slow
    /// frame (over twice the window's median, and over 16 ms) gets an
    /// instant marker naming its slowest lap; a render packet's draws,
    /// triangles and thread scalars ride on its last phase, its
    /// video-memory work on counters every fourth packet. Each frame
    /// also carries frame_ms, work_ms and fps counters (fps is
    /// 1000/frame_ms, clamped at 1000 so a near-empty startup frame
    /// does not read as a thousand frames a second; a `pace_ms` that
    /// never moved and worker groups that never woke are omitted).
    /// Named steps ride
    /// their own lane. Sub-parts nest
    /// inside their
    /// lap, laid in order from the lap's start: their durations are
    /// exact, their start inside the lap is the order the code runs
    /// them in.
    #[cfg(test)]
    pub fn to_json(&self) -> String {
        let mut buf = Vec::new();
        self.write_to(&mut buf).expect("writing to a Vec cannot fail");
        String::from_utf8(buf).expect("the trace is UTF-8 (labels are escaped)")
    }

    /// Stream the trace JSON into `w`, one event at a time: the file
    /// (or its gzip) is never held whole in memory. The first write
    /// error is returned; the caller discards the partial file.
    pub fn write_to<W: std::io::Write>(&self, w: &mut W) -> std::io::Result<()> {
        let mut sink = IoSink { w, err: None };
        self.write_events(&mut sink);
        match sink.err {
            Some(e) => Err(e),
            None => Ok(()),
        }
    }

    fn write_events(&self, out: &mut dyn OutSink) {
        out.push_str("{\"traceEvents\":[");
        let mut first = false;
        let event = |out: &mut dyn OutSink, first: &mut bool, name: &str, cat: &str, tid: u32, ts: u64, dur: u64, args: &str| {
            if !*first {
                out.push_char(',');
            }
            *first = false;
            let _ = write!(
                out,
                "{{\"name\":\"{name}\",\"cat\":\"{cat}\",\"ph\":\"X\",\"ts\":{ts},\"dur\":{dur},\"pid\":1,\"tid\":{tid},\"args\":{args}}}"
            );
        };
        let meta = |out: &mut dyn OutSink, first: &mut bool, name: &str, tid: u32| {
            if !*first {
                out.push_char(',');
            }
            *first = false;
            let _ = write!(
                out,
                "{{\"name\":\"thread_name\",\"ph\":\"M\",\"pid\":1,\"tid\":{tid},\"args\":{{\"name\":\"{name}\"}}}}"
            );
        };
        out.push_str("{\"name\":\"process_name\",\"ph\":\"M\",\"pid\":1,\"args\":{\"name\":\"aurora-viewer\"}}");
        meta(out, &mut first, "main", 1);
        meta(out, &mut first, "aurora-render", 2);
        meta(out, &mut first, "GPU", 3);
        meta(out, &mut first, "main steps (packed)", 4);
        // compile lanes, only the workers that made something
        let mut compile_lanes: Vec<u32> = Vec::new();
        for c in &self.compiles {
            let tid = compile_tid(c.3);
            if !compile_lanes.contains(&tid) {
                compile_lanes.push(tid);
            }
        }
        compile_lanes.sort_unstable();
        for tid in compile_lanes {
            meta(out, &mut first, &compile_lane_name(tid), tid);
        }
        // the login / network lane, only when a milestone rides it
        // (or a truncation marker says earlier ones were dropped)
        if !self.net_milestones.is_empty() || self.net_evicted > 0 {
            meta(out, &mut first, "login / network", NET_TID);
        }
        // the aggregated lane, only when a total rides it
        if self.frames.iter().any(|f| {
            f.parts
                .iter()
                .any(|&(part, ms)| ms > 0.0 && (part.aggregated() || part.interleaved()))
        }) {
            meta(out, &mut first, "aggregated totals", AGGREGATED_TID);
        }
        // one counter sample: `name` is the counter (already escaped
        // when dynamic), `value` its JSON number
        let counter = |out: &mut dyn OutSink, first: &mut bool, name: &str, ts: u64, value: &str| {
            if !*first {
                out.push_char(',');
            }
            *first = false;
            let _ = write!(
                out,
                "{{\"name\":\"{name}\",\"ph\":\"C\",\"ts\":{ts},\"pid\":1,\"args\":{{\"{name}\":{value}}}}}"
            );
        };
        // one instant marker on the main lane
        let instant = |out: &mut dyn OutSink, first: &mut bool, name: &str, ts: u64, args: &str| {
            if !*first {
                out.push_char(',');
            }
            *first = false;
            let _ = write!(
                out,
                "{{\"name\":\"{name}\",\"cat\":\"main\",\"ph\":\"i\",\"s\":\"t\",\"ts\":{ts},\"pid\":1,\"tid\":1,\"args\":{args}}}"
            );
        };
        // one instant marker on the login / network lane
        let instant_net = |out: &mut dyn OutSink, first: &mut bool, name: &str, ts: u64, args: &str| {
            if !*first {
                out.push_char(',');
            }
            *first = false;
            let _ = write!(
                out,
                "{{\"name\":\"{name}\",\"cat\":\"network\",\"ph\":\"i\",\"s\":\"t\",\"ts\":{ts},\"pid\":1,\"tid\":{NET_TID},\"args\":{args}}}"
            );
        };
        // slow frames: over twice the window's median frame, and over
        // 16 ms however fast the window runs (no marker spam at a cap)
        let (slow_over_us, totals, median) = {
            let mut totals: Vec<u64> = self
                .frames
                .iter()
                .map(|f| f.laps.iter().map(|&(_, ms, _)| us(ms)).sum::<u64>())
                .filter(|&t| t > 0)
                .collect();
            totals.sort_unstable();
            let median = totals.get(totals.len() / 2).copied().unwrap_or(0);
            ((2 * median).max(16_000), totals, median)
        };
        // the window's frame times and what made the trace, at the
        // first frame: a shared trace reads without opening counters
        if !totals.is_empty()
            && let Some(first_frame) = self.frames.front()
        {
            let at = |p: f64| {
                let i = ((p / 100.0) * totals.len() as f64).ceil() as usize;
                totals[i.saturating_sub(1).min(totals.len() - 1)] as f64 / 1000.0
            };
            let args = format!(
                "{{\"median_ms\":{:.3},\"p95_ms\":{:.3},\"p99_ms\":{:.3},\"max_ms\":{:.3},\"frames\":{}}}",
                median as f64 / 1000.0,
                at(95.0),
                at(99.0),
                *totals.last().expect("non-empty") as f64 / 1000.0,
                totals.len()
            );
            instant(out, &mut first, "frame_ms summary", first_frame.start_us, &args);
            let gpu = json_escape(self.header_gpu.as_deref().unwrap_or("unknown"));
            let frame_generation = if self.header_fg_mixed {
                "\"mixed\""
            } else if self.header_fg.unwrap_or(false) {
                "true"
            } else {
                "false"
            };
            let context: String = self
                .context
                .iter()
                .map(|(key, value)| format!(",\"{}\":\"{}\"", json_escape(key), json_escape(value)))
                .collect();
            let args = format!(
                "{{\"version\":\"{}\",\"gpu\":\"{gpu}\",\"window_seconds\":{},\"frame_generation\":{},\"frames\":{},\"events_estimate\":{},\"gpu_dropped\":{}{context}}}",
                aurora_version::version(),
                self.window_us.unwrap_or(WINDOW_US) / 1_000_000,
                frame_generation,
                self.frames.len(),
                self.retained_events(),
                aurora_render::ready_dropped()
            );
            instant(out, &mut first, "trace header", first_frame.start_us, &args);
            // caller marks (teleports, settings changes) on the main
            // lane, inside the retained window only (pruning drops
            // the older ones; this keeps any that arrived after the
            // last prune from stretching the timeline)
            for (at, name, detail) in &self.marks {
                let at_us = self.at(*at);
                if at_us < first_frame.start_us {
                    continue;
                }
                let args = if detail.is_empty() {
                    "{}".to_string()
                } else {
                    format!("{{\"detail\":\"{}\"}}", json_escape(detail))
                };
                instant(out, &mut first, &json_escape(name), at_us, &args);
            }
        }
        // Each track is laid with a cursor that never goes backwards:
        // a frame (or packet) whose measured work overruns the next
        // frame's start is laid queued behind it, and parts are
        // clamped to their lap. Perfetto otherwise spills partially
        // overlapping complete events onto an overflow track
        // (slice_spill_overlapping_complete_event).
        let mut main_end = 0u64;
        let mut steps_end = 0u64;
        let mut agg_end = 0u64;
        for frame in &self.frames {
            let layout = laid_frame(frame, main_end, agg_end);
            let total_us = layout.total_us;
            let frame_start = layout.frame_start;
            if let Some(ev) = &layout.event {
                event(out, &mut first, &ev.name, "main", ev.lane, ev.start_us, ev.dur_us, &ev.args);
            }
            if total_us > slow_over_us {
                let (slow_lap, slow_ms) = frame
                    .laps
                    .iter()
                    .max_by(|a, b| a.1.total_cmp(&b.1))
                    .map_or(("", 0.0), |(lap, ms, _)| (lap.key(), *ms));
                let name = format!("slow frame {:.1}ms {}", total_us as f64 / 1000.0, slow_lap);
                let args = format!(
                    "{{\"frame\":{},\"frame_ms\":{:.3},\"slowest_lap\":\"{}\",\"slowest_ms\":{:.3}}}",
                    frame.seq,
                    total_us as f64 / 1000.0,
                    slow_lap,
                    slow_ms.max(0.0)
                );
                instant(out, &mut first, &name, frame.start_us, &args);
            }
            if total_us > 0 {
                // only the waited share of the pacing laps is pacing
                // (see laid_frame): work_ms keeps their on-CPU share
                let pacing_us = layout.pacing_us;
                let work_us = total_us.saturating_sub(pacing_us);
                counter(
                    out,
                    &mut first,
                    "frame_ms",
                    frame.start_us,
                    &format!("{:.3}", total_us as f64 / 1000.0),
                );
                counter(
                    out,
                    &mut first,
                    "work_ms",
                    frame.start_us,
                    &format!("{:.3}", work_us as f64 / 1000.0),
                );
                // clamped: a startup frame of a few hundred microseconds
                // would otherwise read as over a thousand frames a second
                counter(
                    out,
                    &mut first,
                    "fps",
                    frame.start_us,
                    &format!("{:.1}", (1_000_000.0 / total_us as f64).min(1000.0)),
                );
                counter(
                    out,
                    &mut first,
                    "pacing_ms",
                    frame.start_us,
                    &format!("{:.3}", pacing_us as f64 / 1000.0),
                );
                let off_cpu_us = layout.off_cpu_us;
                counter(
                    out,
                    &mut first,
                    "off_cpu_ms",
                    frame.start_us,
                    &format!("{:.3}", off_cpu_us as f64 / 1000.0),
                );
            }
            // a burst of network events arriving faster than the
            // pump drains them: the crossing was decided at capture
            // time (see `MainFrame::net_spike`), with what the frame
            // applied
            if frame.net_spike {
                let c = &frame.counts;
                let args = format!(
                    "{{\"frame\":{},\"net_queue\":{},\"net_processed\":{},\"net_oldest_ms\":{}}}",
                    frame.seq, c.net_queue, c.net_processed, c.net_oldest_ms
                );
                instant(out, &mut first, "net queue spike", frame.start_us, &args);
            }
            if frame.seq % 4 == 0 {
                let c = &frame.counts;
                for (name, value) in [
                    ("objects", c.objects),
                    ("visible", c.visible),
                    ("synced", c.synced),
                    ("jobs", c.jobs),
                    ("geom_pending", c.geom_pending),
                    ("sync_backlog", c.sync_backlog),
                    ("list_candidates", c.list_candidates),
                    ("list_draws", c.list_draws),
                    ("net_queue", c.net_queue),
                    ("net_oldest_ms", c.net_oldest_ms),
                    ("net_processed", c.net_processed),
                ] {
                    counter(out, &mut first, name, frame.start_us, &value.to_string());
                }
            }
            for ev in &layout.laps {
                let cat = if ev.lane == AGGREGATED_TID { "aggregated" } else { "main" };
                event(out, &mut first, &ev.name, cat, ev.lane, ev.start_us, ev.dur_us, &ev.args);
            }
            // optional per-item marks, at their measured offsets
            for (off_us, name, ms) in &frame.extras {
                let args = format!("{{\"frame\":{},\"ms\":{:.3}}}", frame.seq, ms.max(0.0));
                instant(out, &mut first, &json_escape(name), frame_start + *off_us, &args);
            }
            main_end = layout.main_end;
            agg_end = layout.agg_end;
            let (steps, next_steps_end) = laid_steps(frame, steps_end);
            for ev in &steps {
                event(out, &mut first, &ev.name, "step", ev.lane, ev.start_us, ev.dur_us, &ev.args);
            }
            steps_end = next_steps_end;
        }
        // a milestone was dropped at the bound (the pending queue
        // or this lane): mark the lane at its first retained entry so
        // an absent milestone is not read as one never observed
        if self.net_evicted > 0 {
            let at = self.net_milestones.front().map_or(0, |m| self.at(m.0));
            let args = format!("{{\"dropped\":{}}}", self.net_evicted);
            instant_net(out, &mut first, "milestones truncated", at, &args);
        }
        // login / network milestones, on their own lane at their
        // observed instants, whether or not frames from their time
        // are still retained: they are what a trace dumped after a
        // failed arrival is opened for
        for (at, name, detail) in &self.net_milestones {
            let args = if detail.is_empty() {
                "{}".to_string()
            } else {
                format!("{{\"detail\":\"{}\"}}", json_escape(detail))
            };
            instant_net(out, &mut first, &json_escape(name), self.at(*at), &args);
        }
        // pipeline compiles, on their workers' lanes at their actual
        // start and end (a worker makes them one at a time, so its
        // own slices never overlap)
        for (started, ended, label, worker) in &self.compiles {
            let dur = ended.checked_duration_since(*started).map_or(0, |d| d.as_micros() as u64);
            if dur > 0 {
                let ts = self.at(*started);
                let args = format!("{{\"ms\":{:.3}}}", dur as f32 / 1000.0);
                event(
                    out,
                    &mut first,
                    &json_escape(label),
                    "compile",
                    compile_tid(*worker),
                    ts,
                    dur,
                    &args,
                );
            }
        }
        // each packet's whole GPU time: the readback's measured
        // total when it carries one (frame-total timer mode has
        // spans: none but a total), else the spans' sum
        let gpu_totals: HashMap<(u64, u64), f32> = self
            .gpus
            .iter()
            .map(|g| {
                (
                    (g.generation, g.index),
                    if g.total_ms > 0.0 {
                        g.total_ms
                    } else {
                        g.spans.iter().map(|s| s.2).sum()
                    },
                )
            })
            .collect();
        // where each packet's GPU work anchors: the host instant
        // stamped at its queue submission when it has one, else the
        // render start plus the submit step's offset. This is
        // submit-relative alignment on the host clock, not a
        // calibrated GPU wall-clock timestamp: span starts stay
        // GPU-relative, measured from the frame's first GPU mark.
        let submit_at: HashMap<(u64, u64), u64> = self
            .renders
            .iter()
            .filter_map(|r| {
                let at = gpu_submit_us(r, self.epoch)?;
                Some(((r.generation, r.index), at))
            })
            .collect();
        // pace_ms counts only the wait of the GPU frame pacing (and a
        // Linux DLSS present pace): on a plain run it never moves, and
        // a flat zero track says nothing pacing_ms does not
        let pace_live = self.scalars.values().any(|&(_, s)| s.pace_ms > 0.0);
        let mut render_end = 0u64;
        for sample in &self.renders {
            // this packet's main-side scalars, by its explicit key
            let scalars = self
                .scalars
                .get(&(sample.generation, sample.index))
                .map(|&(_, s)| s)
                .unwrap_or_default();
            let counts_on = packet_counts_phase(sample);
            let (laid, next_render_end, render_total) = laid_render(sample, scalars, counts_on, render_end);
            for ev in &laid {
                event(out, &mut first, &ev.name, "render", ev.lane, ev.start_us, ev.dur_us, &ev.args);
            }
            render_end = next_render_end;
            // packet totals, every packet: the phases' sum here
            // (nested parts counted once, through their parent),
            // the GPU spans' sum at the submit offset
            counter(
                out,
                &mut first,
                "render_ms",
                sample.start_us,
                &format!("{:.3}", render_total.max(0.0)),
            );
            // frame generation, per packet (1 when it did work)
            counter(out, &mut first, "fg", sample.start_us, if sample.fg { "1" } else { "0" });
            if let Some(&gpu_total) = gpu_totals.get(&(sample.generation, sample.index)) {
                let at = submit_at
                    .get(&(sample.generation, sample.index))
                    .copied()
                    .unwrap_or(sample.start_us);
                counter(out, &mut first, "gpu_ms", at, &format!("{:.3}", gpu_total.max(0.0)));
            }
            if sample.index % 4 == 0 {
                for (name, value) in [
                    ("draws", u64::from(sample.draws)),
                    ("shadow_draws", u64::from(sample.shadow_draws)),
                    ("triangles", sample.triangles),
                    ("particles", u64::from(sample.particles)),
                ] {
                    counter(out, &mut first, name, sample.start_us, &value.to_string());
                }
                for (name, bytes) in [
                    ("vram staged", scalars.staged_bytes),
                    ("vram moved", scalars.moved_bytes),
                    ("vram new", scalars.pages_new_bytes),
                    ("vram freed", scalars.pages_freed_bytes),
                ] {
                    counter(
                        out,
                        &mut first,
                        name,
                        sample.start_us,
                        &format!("{:.3}", bytes as f64 / 1_048_576.0),
                    );
                }
                // the packet's thread scalars as counters too (they
                // also ride its last phase's arguments, which Perfetto
                // searches badly)
                for (name, value) in [
                    ("packet_ms", scalars.packet_ms),
                    ("wait_render_ms", scalars.wait_render_ms),
                    ("thread_ms", sample.thread_ms),
                    ("thread_idle_ms", sample.thread_idle_ms),
                    ("pace_ms", scalars.pace_ms),
                    ("input_ms", sample.input_ms),
                ] {
                    if name == "pace_ms" && !pace_live {
                        continue;
                    }
                    counter(out, &mut first, name, sample.start_us, &format!("{:.3}", value.max(0.0)));
                }
            }
        }
        // the queue runs one packet after another in submission order:
        // readbacks kept in arrival order can put a later packet first,
        // and its spans would push the earlier packet's spans late. The
        // retained ring stays in arrival order for expiry; only the laid
        // order is by packet.
        let mut gpu_samples: Vec<&GpuSample> = self.gpus.iter().collect();
        gpu_samples.sort_by_key(|s| (s.generation, s.index));
        let mut gpu_end = 0u64;
        for sample in gpu_samples {
            let Some(&base) = submit_at.get(&(sample.generation, sample.index)) else {
                continue;
            };
            for &(el, start_ms, dur_ms) in &sample.spans {
                let name = GpuElement::ALL[el as usize].key();
                let args = format!("{{\"frame\":{}}}", sample.index);
                // the queue runs one packet after another: a span of a
                // backlogged packet starts when the previous span ends
                let ts = (base + us(start_ms)).max(gpu_end);
                let dur = us(dur_ms);
                event(out, &mut first, name, "gpu", 3, ts, dur, &args);
                gpu_end = ts + dur;
            }
        }
        // groups that never woke in the whole window leave no track:
        // dozens of flat zero lines only bury the ones that ran (a
        // group that ran and went idle still falls to zero, above)
        let live_groups: std::collections::HashSet<&str> = self
            .workers
            .iter()
            .flat_map(|w| w.groups.iter())
            .filter(|(_, pct, busiest, _)| *pct > 0.0 || *busiest > 0.0)
            .map(|(group, _, _, _)| group.as_str())
            .collect();
        // a group that was sampled and then is gone (its last
        // thread exited: the probe reports only groups that still
        // have threads) falls to zero once, like an idle group:
        // otherwise Perfetto holds its last values to the trace end
        let mut previous_groups: std::collections::HashSet<&str> = Default::default();
        for sample in &self.workers {
            let now_groups: std::collections::HashSet<&str> = sample
                .groups
                .iter()
                .filter(|(group, _, _, _)| live_groups.contains(group.as_str()))
                .map(|(group, _, _, _)| group.as_str())
                .collect();
            // only a successful snapshot can report exits: a failed
            // one reads empty with the threads still running, and
            // leaves the previous set standing for the next sample; a
            // partial one's listed groups are still tracked, so a group
            // first seen there falls to zero when it exits
            if sample.groups_valid {
                for &group in previous_groups.difference(&now_groups) {
                    let esc = json_escape(group);
                    counter(out, &mut first, &esc, sample.at_us, "0.0");
                    counter(out, &mut first, &format!("{esc} busiest"), sample.at_us, "0.0");
                    counter(out, &mut first, &format!("{esc} threads"), sample.at_us, "0");
                }
                previous_groups = now_groups;
            } else {
                previous_groups.extend(now_groups);
            }
            for (group, pct, busiest, threads) in &sample.groups {
                if !live_groups.contains(group.as_str()) {
                    continue;
                }
                let esc = json_escape(group);
                counter(out, &mut first, &esc, sample.at_us, &format!("{pct:.1}"));
                counter(out, &mut first, &format!("{esc} busiest"), sample.at_us, &format!("{busiest:.1}"));
                counter(out, &mut first, &format!("{esc} threads"), sample.at_us, &threads.to_string());
            }
            if let Some((working, private, peak, faults)) = sample.memory_mb {
                counter(out, &mut first, "memory working set", sample.at_us, &format!("{working:.1}"));
                counter(out, &mut first, "memory private", sample.at_us, &format!("{private:.1}"));
                counter(out, &mut first, "memory peak", sample.at_us, &format!("{peak:.1}"));
                counter(out, &mut first, "page faults/s", sample.at_us, &format!("{faults:.1}"));
            }
            if let Some((thermal, low_power)) = sample.power {
                counter(out, &mut first, "thermal state", sample.at_us, &format!("{thermal:.0}"));
                counter(out, &mut first, "low power mode", sample.at_us, &format!("{low_power:.0}"));
            }
        }
        out.push_str("]}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sys_probe::GroupTime;
    use aurora_render::{GpuSpan, GpuSpans};
    use std::time::Duration;

    fn frame(ms_events: f32, ms_ui: f32) -> (Vec<f32>, Vec<u64>) {
        let mut laps = vec![0.0; Lap::ALL.len()];
        laps[Lap::Events as usize] = ms_events;
        laps[Lap::Ui as usize] = ms_ui;
        (laps, vec![0; Lap::ALL.len()])
    }

    #[test]
    fn only_a_complete_thread_snapshot_can_report_group_exits() {
        let mut rec = Recorder::default();
        let (tx, rx) = std::sync::mpsc::channel();
        rec.worker_rx = Some(rx);
        let at = Instant::now();
        let group = |name: &str| GroupTime {
            group: name.to_string(),
            ms: 10.0,
            threads: 2,
            busiest_ms: 6.0,
        };
        // a partial snapshot: its readable groups still ride the sample,
        // and the missing group is not taken for an exit
        tx.send((
            at,
            Duration::from_secs(1),
            Duration::from_secs(1),
            Some(GroupReading {
                groups: vec![group("aurora-jobs")],
                complete: false,
            }),
            None,
            None,
        ))
        .expect("sent");
        // a complete one may report a group that is gone
        tx.send((
            at + Duration::from_secs(1),
            Duration::from_secs(1),
            Duration::from_secs(1),
            Some(GroupReading {
                groups: vec![group("aurora-jobs")],
                complete: true,
            }),
            None,
            None,
        ))
        .expect("sent");
        rec.drain_workers();
        assert_eq!(rec.workers.len(), 2);
        let partial = &rec.workers[0];
        assert!(!partial.groups_valid, "a partial snapshot reports no exits");
        assert_eq!(partial.groups.len(), 1, "its readable group is kept");
        assert_eq!(partial.groups[0].0, "aurora-jobs");
        assert!(rec.workers[1].groups_valid, "a complete snapshot reports exits");
    }

    #[test]
    fn a_failed_startup_snapshot_keeps_cpu_rates_back_until_a_baseline_exists() {
        // startup failed: the first success only sets the baseline, and
        // the one after it reports rates
        let mut gate = BaselineGate::new(false);
        assert!(gate.publish(Some(vec![1])).is_none());
        assert!(gate.publish(None::<Vec<i32>>).is_none());
        assert_eq!(gate.publish(Some(vec![2])), Some(vec![2]));
        // startup succeeded: the first poll already measures a delta
        let mut gate = BaselineGate::new(true);
        assert_eq!(gate.publish(Some(vec![3])), Some(vec![3]));
        assert!(gate.publish(None::<Vec<i32>>).is_none());
    }

    #[test]
    fn main_lane_tiles_frames_and_parts_nest_in_their_lap() {
        let t0 = Instant::now();
        let mut rec = Recorder::default();
        let (laps, cycles) = frame(2.0, 5.0);
        let mut parts = Parts::default();
        parts.add(Part::UiInventory, 3.0);
        parts.add(Part::UiBars, 1.0);
        let counts = FrameCounts {
            objects: 58,
            visible: 25,
            jobs: 2,
            ..Default::default()
        };
        rec.record_main(t0, &laps, &cycles, &parts, counts, vec![("inventory::show", 0.5)]);
        let (laps2, _) = frame(1.0, 0.0);
        rec.record_main(
            t0 + Duration::from_millis(10),
            &laps2,
            &cycles,
            &Parts::default(),
            FrameCounts::default(),
            Vec::new(),
        );
        let json = rec.to_json();
        assert!(json.starts_with("{\"traceEvents\":["));
        assert!(json.contains("\"name\":\"thread_name\""));
        assert!(json.contains("\"name\":\"events\""));
        assert!(json.contains("\"name\":\"u_inventory\""));
        assert!(json.contains("\"frame\":1"));
        assert!(json.contains("\"frame\":2"));
        // frame 1: strip + events + ui + its two parts + its step;
        // frame 2: strip + events
        assert_eq!(json.matches("\"ph\":\"X\"").count(), 8, "{json}");
        assert!(json.contains("\"name\":\"inventory::show\""), "{json}");
        assert!(
            json.contains("\"name\":\"frame\",\"cat\":\"main\",\"ph\":\"X\",\"ts\":0,\"dur\":7000"),
            "{json}"
        );
        assert!(json.contains("\"objects\":58"), "{json}");
        assert!(json.contains("\"frame_ms\":7.000}"), "{json}");
        // fps is 1000/frame_ms: 7 ms frame, 1 ms frame
        assert!(json.contains("\"fps\":142.9"), "{json}");
        assert!(json.contains("\"fps\":1000.0"), "{json}");
        // pacing (limiter + between laps) and off-CPU totals as counters
        assert!(json.contains("\"name\":\"pacing_ms\",\"ph\":\"C\""), "{json}");
        assert!(json.contains("\"pacing_ms\":0.000"), "{json}");
        assert!(json.contains("\"name\":\"off_cpu_ms\",\"ph\":\"C\""), "{json}");
        // the bars part starts where the ui lap starts (after events)
        assert!(
            json.contains("\"name\":\"u_bars\",\"cat\":\"main\",\"ph\":\"X\",\"ts\":2000,\"dur\":1000"),
            "{json}"
        );
    }

    #[test]
    fn between_on_cpu_time_counts_as_work_not_pacing() {
        // a 6 ms between lap with 4 ms on-CPU (polls, after-tail
        // work): only the waited 2 ms is pacing, so work_ms keeps
        // the on-CPU share instead of dropping the whole lap
        let t0 = Instant::now();
        let mut rec = Recorder::default();
        let mut laps = vec![0.0; Lap::ALL.len()];
        laps[Lap::Between as usize] = 6.0;
        laps[Lap::Events as usize] = 2.0;
        let mut cycles = vec![0; Lap::ALL.len()];
        cycles[Lap::Between as usize] = (4.0 * aurora_render::thread_cpu::cycles_per_ms()) as u64;
        rec.record_main(t0, &laps, &cycles, &Parts::default(), FrameCounts::default(), Vec::new());
        let json = rec.to_json();
        assert!(json.contains("\"pacing_ms\":2.000"), "{json}");
        assert!(json.contains("\"work_ms\":6.000"), "{json}");
    }

    #[test]
    fn live_version_moves_only_when_the_recording_does() {
        let t0 = Instant::now();
        let mut rec = Recorder::default();
        assert_eq!(rec.live_version(), None);
        let (laps, cycles) = frame(2.0, 5.0);
        rec.record_main(t0, &laps, &cycles, &Parts::default(), FrameCounts::default(), Vec::new());
        let v1 = rec.live_version().expect("epoch set by the first frame");
        assert_eq!(rec.live_version(), Some(v1));
        rec.record_main(
            t0 + Duration::from_millis(10),
            &laps,
            &cycles,
            &Parts::default(),
            FrameCounts::default(),
            Vec::new(),
        );
        let v2 = rec.live_version().expect("still recording");
        assert_ne!(v1, v2);
        // the sequence component is the last frame's, so a caller
        // comparing versions sees every new frame exactly once
        assert_eq!(v2.1, v1.1 + 1);
    }

    #[test]
    fn live_data_matches_exported_slices_across_the_window_start() {
        let t0 = Instant::now();
        let mut rec = Recorder::default();
        let (laps, cycles) = frame(2.0, 5.0);
        let mut parts = Parts::default();
        parts.add(Part::UiInventory, 3.0);
        parts.add(Part::UiBars, 1.0);
        rec.record_main(t0, &laps, &cycles, &parts, FrameCounts::default(), vec![("inventory::show", 0.5)]);
        let (laps2, _) = frame(1.0, 0.0);
        rec.record_main(
            t0 + Duration::from_millis(10),
            &laps2,
            &cycles,
            &Parts::default(),
            FrameCounts::default(),
            Vec::new(),
        );
        let mut stats = RenderStats {
            frame_index: 3,
            render_started: Some(t0),
            ..Default::default()
        };
        for (phase, ms) in [("acquire", 1.0), ("finish", 5.0), ("finish_own", 2.0), ("finish_wait", 3.0)] {
            let i = RENDER_PHASES.iter().position(|name| *name == phase).expect("known render phase");
            stats.cpu_phases[i] = ms;
        }
        rec.record_render(&stats);

        let live = rec.live_data(5_000).expect("recording").lay();
        assert_eq!((live.first_us, live.last_us), (0, 11_000));
        assert!(
            live.events
                .iter()
                .any(|ev| ev.name == "frame" && ev.start_us == 0 && ev.dur_us == 7_000)
        );
        assert!(
            live.events
                .iter()
                .any(|ev| ev.name == "finish_wait" && ev.start_us == 3_000 && ev.dur_us == 3_000)
        );
        let exported: serde_json::Value = serde_json::from_str(&rec.to_json()).expect("valid trace");
        let mut expected: Vec<_> = exported["traceEvents"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|ev| ev["ph"] == "X")
            .map(|ev| {
                (
                    ev["tid"].as_u64().unwrap(),
                    ev["ts"].as_u64().unwrap(),
                    ev["dur"].as_u64().unwrap(),
                    ev["name"].as_str().unwrap(),
                )
            })
            .collect();
        let mut actual: Vec<_> = live
            .events
            .iter()
            .map(|ev| (u64::from(ev.lane), ev.start_us, ev.dur_us, ev.name.as_ref()))
            .collect();
        expected.sort_unstable();
        actual.sort_unstable();
        assert_eq!(actual, expected);
    }

    #[test]
    fn live_trace_lays_the_newest_window_like_the_exporter() {
        let t0 = Instant::now();
        let mut rec = Recorder::default();
        let (laps, cycles) = frame(2.0, 5.0);
        let mut parts = Parts::default();
        parts.add(Part::UiInventory, 3.0);
        parts.add(Part::UiBars, 1.0);
        rec.record_main(t0, &laps, &cycles, &parts, FrameCounts::default(), vec![("inventory::show", 0.5)]);
        let (laps2, _) = frame(1.0, 0.0);
        rec.record_main(
            t0 + Duration::from_millis(10),
            &laps2,
            &cycles,
            &Parts::default(),
            FrameCounts::default(),
            Vec::new(),
        );
        // a 5 ms window keeps the second frame (10 ms to 11 ms) and
        // the first frame it overlaps (0 to 7 ms straddles the 6 ms
        // cutoff): the long frame is the hitch being profiled
        let live = rec.live_trace(5_000);
        assert_eq!(live.first_us, 0);
        assert_eq!(live.last_us, 11_000);
        assert!(live.events.iter().any(|e| e.frame == 1), "{:?}", live.events);
        assert!(live.events.iter().any(|e| e.frame == 2), "{:?}", live.events);
        assert!(
            live.events
                .iter()
                .any(|e| e.name == "frame" && e.start_us == 10_000 && e.dur_us == 1_000),
            "{:?}",
            live.events
        );
        // the full window lays the first frame's parts and step
        // exactly where the exporter lays them
        let live = rec.live_trace(20_000_000);
        assert!(
            live.events
                .iter()
                .any(|e| e.name == "u_bars" && e.lane == 1 && e.start_us == 2_000 && e.dur_us == 1_000),
            "{:?}",
            live.events
        );
        assert!(
            live.events.iter().any(|e| e.name == "inventory::show" && e.lane == 4),
            "{:?}",
            live.events
        );
        // and the exporter still walks the same slices (strip, two
        // laps, two parts, one step, then strip and one lap)
        assert_eq!(rec.to_json().matches("\"ph\":\"X\"").count(), 8);
    }

    #[test]
    fn sync_and_tex_parts_tile_their_laps() {
        // proof of the sync and texture split at the recorder level:
        // every new part is emitted once, the old `s_sync_apply` and
        // `s_tex_update` are gone, and parts that tile their lap cover
        // it fully — the grid trace had the sync lap 89% covered
        // because the preparation ahead of the list and the
        // check/backlog blocks sat inside no part; the exporter
        // clamps laid parts to the lap, so coverage reaches 100%
        // but never passes it
        let t0 = Instant::now();
        let mut rec = Recorder::default();
        let mut laps = vec![0.0; Lap::ALL.len()];
        let mut parts = Parts::default();
        let sync_parts = [
            (Part::SyncPrep, 1.0),
            (Part::SyncMaterials, 1.0),
            (Part::SyncLod, 1.0),
            (Part::SyncList, 2.0),
            (Part::SyncMoves, 1.0),
            (Part::SyncFulls, 1.5),
            (Part::SyncAvatars, 0.5),
            (Part::SyncArrivals, 0.5),
            (Part::SyncBacklog, 0.5),
            (Part::SyncCheck, 0.5),
            (Part::SyncTables, 0.5),
            (Part::SyncGeomGc, 0.5),
        ];
        // the lap as measured apart, not the parts re-summed: the
        // sequential parts tile 10.0 ms and the avatars' 0.5 ms is
        // already inside the full syncs' 1.5 ms
        laps[Lap::Sync as usize] = 10.0;
        let tex_parts = [
            (Part::TexBump, 0.5),
            (Part::TexVerify, 0.5),
            (Part::TexWalk, 2.5),
            (Part::TexQueue, 0.5),
        ];
        laps[Lap::Stream as usize] = tex_parts.iter().map(|&(_, ms)| ms).sum();
        for &(part, ms) in sync_parts.iter().chain(&tex_parts) {
            parts.add(part, ms);
        }
        let cycles = vec![0; Lap::ALL.len()];
        rec.record_main(t0, &laps, &cycles, &parts, FrameCounts::default(), Vec::new());
        let json = rec.to_json();
        for &(part, _) in sync_parts.iter().chain(&tex_parts) {
            assert_eq!(
                json.matches(&format!("\"name\":\"{}\"", part.trace_name())).count(),
                1,
                "{} missing or duplicated",
                part.trace_name()
            );
        }
        assert!(!json.contains("s_sync_apply"), "{json}");
        assert!(!json.contains("s_tex_update"), "{json}");
        // coverage as an analyst reads the trace: the emitted part
        // durations over their lap's duration
        let value: serde_json::Value = serde_json::from_str(&json).expect("the trace parses");
        let coverage = |lap: &str, prefix: &str| -> f64 {
            let (mut covered, mut total) = (0u64, 0u64);
            for event in value["traceEvents"].as_array().expect("the events") {
                if event["ph"] != "X" {
                    continue;
                }
                let name = event["name"].as_str().expect("name");
                if name == lap {
                    total += event["dur"].as_u64().expect("lap dur");
                } else if name.starts_with(prefix) && name != "s_sync_avatars" {
                    // (the avatars are nested in the full syncs: their
                    // time is already counted there)
                    covered += event["dur"].as_u64().expect("part dur");
                }
            }
            covered as f64 / total as f64
        };
        let sync_cov = coverage("sync", "s_sync_");
        assert!((0.99..=1.0).contains(&sync_cov), "sync coverage {sync_cov}");
        let tex_cov = coverage("stream", "s_tex_");
        assert!((0.99..=1.0).contains(&tex_cov), "stream coverage {tex_cov}");
        // the moves and full syncs are interleaved totals on the
        // aggregated lane (queued: moves 0-1 ms, fulls 1-2.5 ms),
        // and the avatars nest inside the full syncs' total there;
        // the totals still consume the lap, so later sequential
        // parts are neither shifted nor truncated by them
        assert!(
            json.contains("\"name\":\"s_sync_moves\",\"cat\":\"aggregated\",\"ph\":\"X\",\"ts\":0,\"dur\":1000,\"pid\":1,\"tid\":18"),
            "{json}"
        );
        assert!(
            json.contains("\"name\":\"s_sync_fulls\",\"cat\":\"aggregated\",\"ph\":\"X\",\"ts\":1000,\"dur\":1500,\"pid\":1,\"tid\":18"),
            "{json}"
        );
        assert!(
            json.contains("\"name\":\"s_sync_avatars\",\"cat\":\"aggregated\",\"ph\":\"X\",\"ts\":1000,\"dur\":500"),
            "{json}"
        );
        assert!(
            json.contains("\"name\":\"s_sync_arrivals\",\"cat\":\"main\",\"ph\":\"X\",\"ts\":7500,\"dur\":500"),
            "{json}"
        );
    }

    #[test]
    fn the_sync_residual_and_aggregated_bake_are_labelled() {
        // a sync lap whose parts explain 7 of 10 ms leaves a 3 ms
        // residual; the worker bake is a duration total inside its
        // lap, flagged aggregated, and moves no cursor
        let t0 = Instant::now();
        let mut rec = Recorder::default();
        let mut laps = vec![0.0; Lap::ALL.len()];
        laps[Lap::Sync as usize] = 10.0;
        laps[Lap::Params as usize] = 10.0;
        let mut parts = Parts::default();
        parts.add(Part::SyncPrep, 7.0);
        parts.add(Part::ParamsWaterBakeWorker, 4.0);
        parts.add(Part::ParamsWaterUpdate, 3.0);
        let cycles = vec![0; Lap::ALL.len()];
        rec.record_main(t0, &laps, &cycles, &parts, FrameCounts::default(), Vec::new());
        let json = rec.to_json();
        assert!(
            json.contains("\"name\":\"s_sync_residual\",\"cat\":\"main\",\"ph\":\"X\",\"ts\":7000,\"dur\":3000"),
            "the residual covers the unexplained tail: {json}"
        );
        assert!(json.contains("\"aggregated\":true"), "{json}");
        // on its own track (tid 18), so a bake longer than the frame
        // that collected it cannot partially overlap the next frame
        // on the main lane
        assert!(
            json.contains(
                "\"name\":\"p_water_bake_worker\",\"cat\":\"aggregated\",\"ph\":\"X\",\"ts\":10000,\"dur\":4000,\"pid\":1,\"tid\":18"
            ),
            "{json}"
        );
        assert!(json.contains("\"name\":\"aggregated totals\""), "{json}");
        // the aggregated bake does not consume the lap: the tail part
        // still starts at the lap's start
        assert!(
            json.contains("\"name\":\"p_water_bake_worker\"")
                && json.contains("\"name\":\"p_water_update\",\"cat\":\"main\",\"ph\":\"X\",\"ts\":10000,\"dur\":3000"),
            "{json}"
        );
    }

    #[test]
    fn interleaved_totals_ride_the_aggregated_lane() {
        // the results queue's fetched, geometry and decoded batches
        // and the network pump's per-event drain, apply and
        // inventory totals interleave in their loops: shown as
        // chronological main-lane slices they would sit in an order
        // the frame never had, so they export as aggregated totals
        // (still consuming their laps, like the sync totals)
        let t0 = Instant::now();
        let mut rec = Recorder::default();
        let mut laps = vec![0.0; Lap::ALL.len()];
        laps[Lap::Results as usize] = 10.0;
        laps[Lap::Events as usize] = 10.0;
        let mut parts = Parts::default();
        parts.add(Part::Fetched, 2.0);
        parts.add(Part::Geometry, 3.0);
        parts.add(Part::Decoded, 1.0);
        parts.add(Part::EventsDrain, 2.0);
        parts.add(Part::EventsApply, 3.0);
        parts.add(Part::EventsInventory, 1.0);
        let cycles = vec![0; Lap::ALL.len()];
        rec.record_main(t0, &laps, &cycles, &parts, FrameCounts::default(), Vec::new());
        let json = rec.to_json();
        for name in ["s_fetched", "s_geometry", "s_decoded", "n_drain", "n_apply", "n_inventory"] {
            assert!(
                json.contains(&format!("\"name\":\"{name}\",\"cat\":\"aggregated\"")),
                "{name} is an aggregated total: {json}"
            );
            assert!(
                !json.contains(&format!("\"name\":\"{name}\",\"cat\":\"main\"")),
                "{name} is no chronological slice: {json}"
            );
        }
    }

    #[test]
    fn render_parts_amend_the_frame_that_built_the_packet() {
        // the statistics a render call returns are that call's own
        // (the packet it just submitted): its build and wait amend
        // the current frame's record, in part order around pre/post
        let t0 = Instant::now();
        let mut rec = Recorder::default();
        let cycles = vec![0; Lap::ALL.len()];
        let mut laps = vec![0.0; Lap::ALL.len()];
        laps[Lap::Render as usize] = 10.0;
        let mut parts = Parts::default();
        parts.add(Part::RenderPre, 2.0);
        parts.add(Part::RenderPost, 1.0);
        rec.record_main(t0, &laps, &cycles, &parts, FrameCounts::default(), Vec::new());
        rec.amend_render_parts(3.0, 4.0);
        let json = rec.to_json();
        // pre 2 ms, then packet 3 ms and wait 4 ms, then post 1 ms:
        // the post slice starts at 9 ms into the render lap
        assert!(
            json.contains("\"name\":\"m_post\",\"cat\":\"main\",\"ph\":\"X\",\"ts\":9000,\"dur\":1000"),
            "{json}"
        );
        assert_eq!(json.matches("\"name\":\"m_packet\"").count(), 1, "{json}");
        assert_eq!(json.matches("\"name\":\"m_wait\"").count(), 1, "{json}");
        // a second frame's amend lands on the second frame, not the first
        rec.record_main(
            t0 + Duration::from_millis(20),
            &laps,
            &cycles,
            &Parts::default(),
            FrameCounts::default(),
            Vec::new(),
        );
        rec.amend_render_parts(1.0, 0.0);
        let json = rec.to_json();
        assert!(
            json.contains("\"name\":\"m_packet\",\"cat\":\"main\",\"ph\":\"X\",\"ts\":20000,\"dur\":1000"),
            "{json}"
        );
    }

    #[test]
    fn an_amended_frame_evicts_for_exactly_what_it_cost() {
        // the estimate is charged for a part amended after
        // `record_main`, so evicting the frame subtracts the same
        // count it added: the remaining frame's estimate is its own
        let t0 = Instant::now();
        let mut rec = Recorder::default();
        let (laps, cycles) = frame(1.0, 0.0);
        rec.record_main(t0, &laps, &cycles, &Parts::default(), FrameCounts::default(), Vec::new());
        rec.amend_render_parts(1.0, 0.0);
        rec.record_main(
            t0 + Duration::from_secs(21),
            &laps,
            &cycles,
            &Parts::default(),
            FrameCounts::default(),
            Vec::new(),
        );
        // one nonzero lap and no parts: 16 + 1 events for the
        // surviving frame (the amended part left with its frame)
        assert_eq!(rec.retained_events(), 17, "estimate {}", rec.retained_events());
        assert_eq!(rec.frame_count(), 1);
    }

    #[test]
    fn pages_nest_inside_upload() {
        // pages made on the main thread are inside the uploads' time:
        // laid inside the upload slice, they neither advance the
        // cursor nor truncate what follows (maintain)
        let t0 = Instant::now();
        let mut rec = Recorder::default();
        let mut laps = vec![0.0; Lap::ALL.len()];
        laps[Lap::Stream as usize] = 5.0;
        let mut parts = Parts::default();
        parts.add(Part::Upload, 4.0);
        parts.add(Part::Pages, 2.0);
        parts.add(Part::Maintain, 1.0);
        let cycles = vec![0; Lap::ALL.len()];
        rec.record_main(t0, &laps, &cycles, &parts, FrameCounts::default(), Vec::new());
        let json = rec.to_json();
        assert!(
            json.contains("\"name\":\"s_pages\",\"cat\":\"main\",\"ph\":\"X\",\"ts\":0,\"dur\":2000"),
            "{json}"
        );
        assert!(
            json.contains("\"name\":\"s_maintain\",\"cat\":\"main\",\"ph\":\"X\",\"ts\":4000,\"dur\":1000"),
            "{json}"
        );
    }

    #[test]
    fn compiles_and_extras_reach_the_trace() {
        let t0 = Instant::now();
        let mut rec = Recorder::default();
        rec.record_extras(vec![(1500, "sync_obj 42".to_string(), 1.25)]);
        let (laps, cycles) = frame(5.0, 0.0);
        rec.record_main(t0, &laps, &cycles, &Parts::default(), FrameCounts::default(), Vec::new());
        // compiles on two workers at once, and one on the making thread
        rec.record_compiles(vec![
            (
                t0 + Duration::from_millis(2),
                t0 + Duration::from_millis(10),
                "scene_a".to_string(),
                0,
            ),
            (
                t0 + Duration::from_millis(5),
                t0 + Duration::from_millis(10),
                "scene_b".to_string(),
                1,
            ),
            (
                t0 + Duration::from_millis(18),
                t0 + Duration::from_millis(20),
                "blend".to_string(),
                u32::MAX,
            ),
        ]);
        let json = rec.to_json();
        assert!(json.contains("\"name\":\"compile 0\""), "{json}");
        assert!(json.contains("\"name\":\"compile 1\""), "{json}");
        assert!(json.contains("\"name\":\"compile main\""), "{json}");
        assert!(
            json.contains("\"name\":\"scene_a\",\"cat\":\"compile\",\"ph\":\"X\",\"ts\":2000,\"dur\":8000"),
            "{json}"
        );
        assert!(
            json.contains("\"name\":\"scene_b\",\"cat\":\"compile\",\"ph\":\"X\",\"ts\":5000,\"dur\":5000"),
            "{json}"
        );
        assert!(
            json.contains("\"name\":\"blend\",\"cat\":\"compile\",\"ph\":\"X\",\"ts\":18000,\"dur\":2000"),
            "{json}"
        );
        // the extra rides the main lane as an instant at its offset
        assert!(
            json.contains("\"name\":\"sync_obj 42\",\"cat\":\"main\",\"ph\":\"i\",\"s\":\"t\",\"ts\":1500"),
            "{json}"
        );
    }

    #[test]
    fn render_and_gpu_samples_dedupe_and_align_by_packet() {
        let t0 = Instant::now();
        let mut rec = Recorder::default();
        let (laps, cycles) = frame(1.0, 0.0);
        rec.record_main(t0, &laps, &cycles, &Parts::default(), FrameCounts::default(), Vec::new());
        let phase = |n: &str| RENDER_PHASES.iter().position(|p| *p == n).expect("phase");
        let mut phases = [0.0; RENDER_PHASES.len()];
        phases[phase("acquire")] = 1.0;
        phases[phase("submit")] = 2.0;
        phases[phase("present")] = 1.0;
        let mut spans = GpuSpans::default();
        spans.spans[0] = GpuSpan {
            element: 3,
            start_ms: 0.5,
            dur_ms: 1.5,
        };
        spans.len = 1;
        let stats = RenderStats {
            frame_index: 7,
            presented: true,
            render_started: Some(t0 + Duration::from_millis(1)),
            cpu_phases: phases,
            draws: 701,
            shadow_draws: 86,
            triangles: 380_000,
            particles: 30,
            gpu_frame_index: Some(7),
            gpu_spans: Some(spans),
            ..Default::default()
        };
        rec.record_render(&stats);
        rec.record_gpu(&stats, t0 + Duration::from_millis(3));
        // the same result delivered again (no new one came back): once
        rec.record_render(&stats);
        rec.record_gpu(&stats, t0 + Duration::from_millis(4));
        // the renderer made again: packet indices restart at 0, attach anew
        let mut phases = [0.0; RENDER_PHASES.len()];
        phases[phase("acquire")] = 1.0;
        let again = RenderStats {
            frame_index: 0,
            presented: true,
            render_started: Some(t0 + Duration::from_millis(20)),
            cpu_phases: phases,
            ..Default::default()
        };
        rec.record_render(&again);
        let json = rec.to_json();
        // GPU span: render start (1 ms) + to the end of submit (1 + 2 ms)
        // + the span's start (0.5 ms), duration 1.5 ms
        assert!(json.contains("\"ts\":4500,\"dur\":1500"), "{json}");
        // gpu_ms is the packet's span total (one 1.5 ms span here)
        assert!(json.contains("\"name\":\"gpu_ms\",\"ph\":\"C\""), "{json}");
        assert!(json.contains("\"gpu_ms\":1.500"), "{json}");
        assert!(json.contains("\"draws\":701"), "{json}");
        // acquire, submit, present and the GPU span carry frame 7
        assert_eq!(json.matches("\"frame\":7").count(), 4, "{json}");
        assert!(json.contains("\"frame\":0"), "{json}");
    }

    #[test]
    fn finish_parts_nest_in_the_finish_slice() {
        // `finish` carries its parts' sum (the renderer's fill
        // rule): the parts lay inside its slice in order, the
        // packet cursor and the render_ms total count the parent
        // once, and submit still anchors after the parent
        let t0 = Instant::now();
        let mut rec = Recorder::default();
        let (laps, cycles) = frame(1.0, 0.0);
        rec.record_main(t0, &laps, &cycles, &Parts::default(), FrameCounts::default(), Vec::new());
        let phase = |n: &str| RENDER_PHASES.iter().position(|p| *p == n).expect("phase");
        let mut phases = [0.0; RENDER_PHASES.len()];
        phases[phase("acquire")] = 1.0;
        phases[phase("finish")] = 5.0;
        phases[phase("finish_own")] = 2.0;
        phases[phase("finish_wait")] = 3.0;
        phases[phase("submit")] = 2.0;
        let stats = RenderStats {
            frame_index: 3,
            render_started: Some(t0),
            cpu_phases: phases,
            ..Default::default()
        };
        rec.record_render(&stats);
        let json = rec.to_json();
        // finish at 1 ms (after acquire), 5 ms long; its parts nest
        // at its start (own 2 ms, then wait 3 ms)
        assert!(
            json.contains("\"name\":\"finish\",\"cat\":\"render\",\"ph\":\"X\",\"ts\":1000,\"dur\":5000"),
            "{json}"
        );
        assert!(
            json.contains("\"name\":\"finish_own\",\"cat\":\"render\",\"ph\":\"X\",\"ts\":1000,\"dur\":2000"),
            "{json}"
        );
        assert!(
            json.contains("\"name\":\"finish_wait\",\"cat\":\"render\",\"ph\":\"X\",\"ts\":3000,\"dur\":3000"),
            "{json}"
        );
        // submit follows the parent once: 1 + 5 = 6 ms in
        assert!(
            json.contains("\"name\":\"submit\",\"cat\":\"render\",\"ph\":\"X\",\"ts\":6000,\"dur\":2000"),
            "{json}"
        );
        // render_ms counts the parent once: 1 + 5 + 2 = 8 ms
        assert!(json.contains("\"render_ms\":8.000"), "{json}");
    }

    #[test]
    fn nested_parts_are_clamped_to_their_parent_s_us_rounding() {
        // each part rounds to µs on its own: the parts can sum past
        // the parent's rounded µs, and the last part clamps to the
        // parent's end instead of spilling past it in Perfetto
        let t0 = Instant::now();
        let mut rec = Recorder::default();
        let (laps, cycles) = frame(1.0, 0.0);
        rec.record_main(t0, &laps, &cycles, &Parts::default(), FrameCounts::default(), Vec::new());
        let phase = |n: &str| RENDER_PHASES.iter().position(|p| *p == n).expect("phase");
        let mut phases = [0.0; RENDER_PHASES.len()];
        phases[phase("finish")] = 0.0011;
        phases[phase("finish_own")] = 0.0006;
        phases[phase("finish_wait")] = 0.0005;
        let stats = RenderStats {
            frame_index: 3,
            render_started: Some(t0),
            cpu_phases: phases,
            ..Default::default()
        };
        rec.record_render(&stats);
        let json = rec.to_json();
        assert!(
            json.contains("\"name\":\"finish\",\"cat\":\"render\",\"ph\":\"X\",\"ts\":0,\"dur\":1"),
            "{json}"
        );
        assert!(
            json.contains("\"name\":\"finish_own\",\"cat\":\"render\",\"ph\":\"X\",\"ts\":0,\"dur\":1"),
            "{json}"
        );
        assert!(!json.contains("\"name\":\"finish_wait\""), "clamped away: {json}");
    }

    #[test]
    fn no_track_partially_overlaps() {
        // measured work overruns the next frame or packet everywhere:
        // frame 1 runs 7 ms but frame 2 starts 5 ms in, its part sums
        // past the ui lap, and the GPU packet is still running when
        // the next submits. Perfetto spills partial overlaps (its
        // slice_spill_overlapping_complete_event import error), so
        // the exporter must queue each track instead.
        let t0 = Instant::now();
        let mut rec = Recorder::default();
        let (laps, cycles) = frame(2.0, 5.0);
        let mut parts = Parts::default();
        parts.add(Part::UiInventory, 8.0);
        // a worker bake whose own time (20 ms) outlasts the frame
        // that collected it (2 ms of laps): on the main lane it
        // would partially overlap frame 2, so it rides the
        // aggregated lane queued behind nothing, and frame 2's
        // bake queues behind it there
        parts.add(Part::ParamsWaterBakeWorker, 20.0);
        rec.record_main(t0, &laps, &cycles, &parts, FrameCounts::default(), vec![("step_a", 6.0)]);
        let (laps2, _) = frame(1.0, 1.0);
        let mut parts2 = Parts::default();
        parts2.add(Part::ParamsWaterBakeWorker, 3.0);
        rec.record_main(
            t0 + Duration::from_millis(5),
            &laps2,
            &cycles,
            &parts2,
            FrameCounts::default(),
            vec![("step_b", 6.0)],
        );
        let phase = |n: &str| RENDER_PHASES.iter().position(|p| *p == n).expect("phase");
        let packet = |index: u64, at_ms: u64, span_dur: f32| {
            let mut phases = [0.0; RENDER_PHASES.len()];
            phases[phase("acquire")] = 1.0;
            phases[phase("submit")] = 2.0;
            phases[phase("present")] = 1.0;
            let mut spans = GpuSpans::default();
            spans.spans[0] = GpuSpan {
                element: 3,
                start_ms: 0.0,
                dur_ms: span_dur,
            };
            spans.len = 1;
            RenderStats {
                frame_index: index,
                render_started: Some(t0 + Duration::from_millis(at_ms)),
                cpu_phases: phases,
                gpu_frame_index: Some(index),
                gpu_spans: Some(spans),
                ..Default::default()
            }
        };
        let p1 = packet(1, 1, 5.0);
        rec.record_render(&p1);
        rec.record_gpu(&p1, t0 + Duration::from_millis(9));
        let p2 = packet(2, 3, 1.0);
        rec.record_render(&p2);
        rec.record_gpu(&p2, t0 + Duration::from_millis(10));
        let json = rec.to_json();
        // the part is clamped to its lap; frame 2 queues behind frame 1
        assert!(
            json.contains("\"name\":\"u_inventory\",\"cat\":\"main\",\"ph\":\"X\",\"ts\":2000,\"dur\":5000"),
            "{json}"
        );
        assert!(
            json.contains("\"name\":\"frame\",\"cat\":\"main\",\"ph\":\"X\",\"ts\":7000,\"dur\":2000"),
            "{json}"
        );
        let value: serde_json::Value = serde_json::from_str(&json).expect("the trace parses");
        let mut by_tid: std::collections::HashMap<u64, Vec<(u64, u64, String)>> = Default::default();
        for event in value["traceEvents"].as_array().expect("the events") {
            if event["ph"] != "X" {
                continue;
            }
            let ts = event["ts"].as_u64().expect("ts");
            let end = ts + event["dur"].as_u64().expect("dur");
            by_tid.entry(event["tid"].as_u64().expect("tid")).or_default().push((
                ts,
                end,
                event["name"].as_str().expect("name").to_string(),
            ));
        }
        let mut partial = Vec::new();
        for (tid, mut slices) in by_tid {
            slices.sort_unstable_by(|a, b| a.0.cmp(&b.0).then(b.1.cmp(&a.1)));
            let mut open: Vec<(u64, &str)> = Vec::new();
            for (ts, end, name) in &slices {
                while open.last().is_some_and(|&(open_end, _)| open_end <= *ts) {
                    open.pop();
                }
                if let Some(&(open_end, open_name)) = open.last()
                    && *end > open_end
                {
                    partial.push(format!("tid {tid}: {name} overruns {open_name}"));
                }
                open.push((*end, name));
            }
        }
        assert!(partial.is_empty(), "{partial:?}\n{json}");
        // both bakes ride the aggregated lane (tid 18), queued, so
        // the 20 ms bake cannot partially overlap frame 2 anywhere
        assert_eq!(
            json.matches("\"name\":\"p_water_bake_worker\",\"cat\":\"aggregated\"").count(),
            2,
            "{json}"
        );
        assert!(json.contains("\"dur\":20000,\"pid\":1,\"tid\":18"), "{json}");
    }

    #[test]
    fn the_ring_drops_frames_older_than_the_window() {
        let t0 = Instant::now();
        let mut rec = Recorder::default();
        let (laps, cycles) = frame(1.0, 0.0);
        rec.record_main(t0, &laps, &cycles, &Parts::default(), FrameCounts::default(), Vec::new());
        rec.record_main(
            t0 + Duration::from_secs(21),
            &laps,
            &cycles,
            &Parts::default(),
            FrameCounts::default(),
            Vec::new(),
        );
        let json = rec.to_json();
        assert_eq!(rec.frame_count(), 1);
        assert!(!json.contains("\"frame\":1,"), "{json}");
        assert!(json.contains("\"frame\":2,"), "{json}");
    }

    #[test]
    fn a_write_error_stops_the_stream() {
        struct Broken;
        impl std::io::Write for Broken {
            fn write(&mut self, _: &[u8]) -> std::io::Result<usize> {
                Err(std::io::Error::new(std::io::ErrorKind::StorageFull, "full"))
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }
        let t0 = Instant::now();
        let mut rec = Recorder::default();
        let (laps, cycles) = frame(1.0, 0.0);
        rec.record_main(t0, &laps, &cycles, &Parts::default(), FrameCounts::default(), Vec::new());
        assert!(rec.write_to(&mut Broken).is_err());
        let mut buf = Vec::new();
        rec.write_to(&mut buf).expect("a Vec writer works");
        assert_eq!(String::from_utf8(buf).expect("utf8"), rec.to_json());
    }

    #[test]
    fn the_event_cap_keeps_only_the_newest_history() {
        let t0 = Instant::now();
        let mut rec = Recorder::default();
        rec.set_event_cap(1_000);
        let (laps, cycles) = frame(1.0, 0.0);
        for i in 0..200u64 {
            rec.record_main(
                t0 + Duration::from_millis(i),
                &laps,
                &cycles,
                &Parts::default(),
                FrameCounts::default(),
                Vec::new(),
            );
            // a scalar record per frame, as a real capture has: the
            // cap must evict these with the frames they joined
            rec.record_scalars(
                &RenderStats {
                    packet_generation: 1,
                    packet_index: i + 1,
                    ..Default::default()
                },
                t0 + Duration::from_millis(i),
            );
        }
        assert!(rec.frame_count() < 200, "the cap dropped older frames: {}", rec.frame_count());
        assert!(rec.retained_events() <= 1_000 + 64, "estimate {}", rec.retained_events());
        let json = rec.to_json();
        assert!(json.contains("\"frame\":200"), "{json}");
    }

    #[test]
    fn lane_samples_that_push_past_the_cap_evict_older_frames() {
        // the frame record alone fits the cap; the lane samples and
        // compiles that join it afterwards push the history over, so
        // the cap must be enforced again after those final additions
        let t0 = Instant::now();
        let mut rec = Recorder::default();
        rec.set_event_cap(1_000);
        let (laps, cycles) = frame(1.0, 0.0);
        for i in 0..2u64 {
            rec.record_extras(vec![(0, "x".to_string(), 0.5); 400]);
            rec.record_main(
                t0 + Duration::from_millis(i),
                &laps,
                &cycles,
                &Parts::default(),
                FrameCounts::default(),
                Vec::new(),
            );
        }
        assert_eq!(rec.frame_count(), 2, "both frames fit before the lane samples join");
        let compiles = (0..400u64)
            .map(|i| (t0, t0 + Duration::from_millis(i), "make".to_string(), 0))
            .collect();
        rec.record_compiles(compiles);
        rec.enforce_event_cap();
        assert_eq!(rec.frame_count(), 1, "the cap dropped the older frame");
        let json = rec.to_json();
        assert!(json.contains("\"frame\":2"), "the newest frame stays: {json}");
    }

    #[test]
    fn fg_track_and_packed_steps_are_labelled() {
        let t0 = Instant::now();
        let mut rec = Recorder::default();
        let acquire = RENDER_PHASES.iter().position(|p| *p == "acquire").expect("phase");
        let mut phases = [0.0; RENDER_PHASES.len()];
        phases[acquire] = 1.0;
        rec.record_render(&RenderStats {
            frame_index: 1,
            generation: 1,
            render_started: Some(t0),
            cpu_phases: phases,
            fg_timed: true,
            ..Default::default()
        });
        // a harvested FG duration on a packet that timed no FG of
        // its own (frame generation just switched off) does not set
        // the packet's flag
        rec.record_render(&RenderStats {
            frame_index: 2,
            generation: 1,
            render_started: Some(t0 + Duration::from_millis(2)),
            cpu_phases: phases,
            gpu_fg: Some(2.0),
            ..Default::default()
        });
        let (mut laps, cycles) = frame(1.0, 0.0);
        laps[Lap::Events as usize] = 1.0;
        rec.record_main(
            t0,
            &laps,
            &cycles,
            &Parts::default(),
            FrameCounts::default(),
            vec![("some_step", 0.5)],
        );
        let json = rec.to_json();
        assert!(json.contains("\"name\":\"main steps (packed)\""), "{json}");
        assert!(json.contains("\"packed\":true"), "{json}");
        assert!(json.contains("\"name\":\"fg\",\"ph\":\"C\""), "{json}");
        assert!(json.contains("\"fg\":1"), "{json}");
        assert!(json.contains("\"fg\":0"), "{json}");
    }

    #[test]
    fn an_empty_recorder_writes_only_lane_names() {
        let json = Recorder::default().to_json();
        assert!(json.contains("thread_name"));
        assert!(!json.contains("\"ph\":\"X\""), "{json}");
        assert!(json.ends_with("]}"));
    }

    #[test]
    fn gpu_spans_are_laid_chronologically() {
        // the producer emits spans grouped by element; a later-listed
        // earlier span must still come first on the GPU lane, or the
        // queue cursor pushes it (and everything after) late
        let t0 = Instant::now();
        let mut rec = Recorder::default();
        let phase = |n: &str| RENDER_PHASES.iter().position(|p| *p == n).expect("phase");
        let mut phases = [0.0; RENDER_PHASES.len()];
        phases[phase("acquire")] = 1.0;
        phases[phase("submit")] = 1.0;
        let mut spans = GpuSpans::default();
        spans.spans[0] = GpuSpan {
            element: 0,
            start_ms: 2.0,
            dur_ms: 1.0,
        };
        spans.spans[1] = GpuSpan {
            element: 1,
            start_ms: 0.5,
            dur_ms: 1.0,
        };
        spans.len = 2;
        let stats = RenderStats {
            frame_index: 3,
            render_started: Some(t0 + Duration::from_millis(1)),
            cpu_phases: phases,
            gpu_frame_index: Some(3),
            gpu_spans: Some(spans),
            ..Default::default()
        };
        rec.record_render(&stats);
        rec.record_gpu(&stats, t0 + Duration::from_millis(5));
        let json = rec.to_json();
        let later = format!("\"name\":\"{}\",\"cat\":\"gpu\"", GpuElement::ALL[0].key());
        let earlier = format!("\"name\":\"{}\",\"cat\":\"gpu\"", GpuElement::ALL[1].key());
        let at = |needle: &str| json.find(needle).unwrap_or_else(|| panic!("{needle} in {json}"));
        assert!(at(&earlier) < at(&later), "{json}");
    }

    #[test]
    fn gpu_spans_follow_packet_order_when_readbacks_arrive_late() {
        // packet 42's readback lands before packet 41's: the layout must
        // still place packet 41 first (by generation and packet index),
        // or packet 42's span pushes packet 41's span past its submission
        let t0 = Instant::now();
        let mut rec = Recorder::default();
        let (laps, cycles) = frame(1.0, 0.0);
        rec.record_main(t0, &laps, &cycles, &Parts::default(), FrameCounts::default(), Vec::new());
        let acquire = RENDER_PHASES.iter().position(|p| *p == "acquire").expect("phase");
        let mut phases = [0.0; RENDER_PHASES.len()];
        phases[acquire] = 1.0;
        for (index, submit_ms) in [(41u64, 10u64), (42u64, 20u64)] {
            rec.record_render(&RenderStats {
                frame_index: index,
                render_started: Some(t0),
                submit_instant: Some(t0 + Duration::from_millis(submit_ms)),
                cpu_phases: phases,
                ..Default::default()
            });
        }
        let mut spans = GpuSpans::default();
        spans.spans[0] = aurora_render::GpuSpan {
            element: 0,
            start_ms: 0.0,
            dur_ms: 1.0,
        };
        spans.total_ms = 1.0;
        spans.len = 1;
        let mut readback = |index: u64, at_ms: u64| {
            rec.record_gpu(
                &RenderStats {
                    gpu_frame_index: Some(index),
                    gpu_spans: Some(spans),
                    ..Default::default()
                },
                t0 + Duration::from_millis(at_ms),
            );
        };
        readback(42, 90);
        readback(41, 95);
        let json = rec.to_json();
        assert!(
            json.contains("\"cat\":\"gpu\",\"ph\":\"X\",\"ts\":10000,\"dur\":1000,\"pid\":1,\"tid\":3,\"args\":{\"frame\":41}"),
            "packet 41 stays at its submission: {json}"
        );
        assert!(
            json.contains("\"cat\":\"gpu\",\"ph\":\"X\",\"ts\":20000,\"dur\":1000,\"pid\":1,\"tid\":3,\"args\":{\"frame\":42}"),
            "packet 42 follows it: {json}"
        );
    }

    #[test]
    fn live_gpu_spans_follow_packet_order_when_readbacks_arrive_late() {
        // the live viewer lays the same packets by submission order as
        // the exporter, even when the later packet's readback lands first
        let t0 = Instant::now();
        let mut rec = Recorder::default();
        let (laps, cycles) = frame(1.0, 0.0);
        rec.record_main(t0, &laps, &cycles, &Parts::default(), FrameCounts::default(), Vec::new());
        let acquire = RENDER_PHASES.iter().position(|p| *p == "acquire").expect("phase");
        let mut phases = [0.0; RENDER_PHASES.len()];
        phases[acquire] = 1.0;
        for (index, submit_ms) in [(41u64, 10u64), (42u64, 20u64)] {
            rec.record_render(&RenderStats {
                frame_index: index,
                render_started: Some(t0),
                submit_instant: Some(t0 + Duration::from_millis(submit_ms)),
                cpu_phases: phases,
                ..Default::default()
            });
        }
        let mut spans = GpuSpans::default();
        spans.spans[0] = aurora_render::GpuSpan {
            element: 0,
            start_ms: 0.0,
            dur_ms: 1.0,
        };
        spans.total_ms = 1.0;
        spans.len = 1;
        let mut readback = |index: u64, at_ms: u64| {
            rec.record_gpu(
                &RenderStats {
                    gpu_frame_index: Some(index),
                    gpu_spans: Some(spans),
                    ..Default::default()
                },
                t0 + Duration::from_millis(at_ms),
            );
        };
        readback(42, 90);
        readback(41, 95);
        let laid = rec.live_trace(60_000_000);
        let name = GpuElement::ALL[0].key();
        let gpu: Vec<(u64, u64)> = laid
            .events
            .iter()
            .filter(|e| e.lane == 3 && e.name == name)
            .map(|e| (e.frame, e.start_us))
            .collect();
        assert_eq!(gpu, vec![(41, 10_000), (42, 20_000)], "packets lay in submission order");
    }

    #[test]
    fn every_harvested_gpu_sample_is_recorded() {
        // one harvest can ready two readback slots: `gpu_spans`
        // keeps only the latest, so both queued samples must reach
        // the GPU lane, not just the last packet's
        let t0 = Instant::now();
        let mut rec = Recorder::default();
        let phase = |n: &str| RENDER_PHASES.iter().position(|p| *p == n).expect("phase");
        let mut phases = [0.0; RENDER_PHASES.len()];
        phases[phase("acquire")] = 1.0;
        phases[phase("submit")] = 1.0;
        let span = |start_ms: f32| {
            let mut spans = GpuSpans::default();
            spans.spans[0] = GpuSpan {
                element: 0,
                start_ms,
                dur_ms: 1.0,
            };
            spans.len = 1;
            spans
        };
        for index in [3u64, 4] {
            let stats = RenderStats {
                frame_index: index,
                render_started: Some(t0 + Duration::from_millis(1)),
                cpu_phases: phases,
                ..Default::default()
            };
            rec.record_render(&stats);
        }
        let stats = RenderStats {
            gpu_frame_index: Some(4),
            gpu_spans: Some(span(0.0)),
            gpu_samples: [(3, span(0.0)), (4, span(0.0)), (0, GpuSpans::default())],
            gpu_samples_len: 2,
            ..Default::default()
        };
        rec.record_gpu(&stats, t0 + Duration::from_millis(5));
        // a second poll of the same snapshot records nothing twice
        rec.record_gpu(&stats, t0 + Duration::from_millis(6));
        assert_eq!(rec.gpus.len(), 2, "both packets, once each");
        let json = rec.to_json();
        let lane = format!("\"name\":\"{}\",\"cat\":\"gpu\"", GpuElement::ALL[0].key());
        assert_eq!(json.matches(&lane).count(), 2, "{json}");
    }

    #[test]
    fn an_idle_worker_group_emits_zero() {
        let t0 = Instant::now();
        let mut rec = Recorder::default();
        let (tx, rx) = std::sync::mpsc::sync_channel(4);
        rec.worker_rx = Some(rx);
        let group = |ms: f64| GroupTime {
            group: "aurora-jobs".to_string(),
            ms,
            threads: 2,
            busiest_ms: ms.min(100.0),
        };
        tx.send((
            t0 + Duration::from_millis(5),
            Duration::from_millis(250),
            Duration::from_millis(250),
            Some(GroupReading {
                groups: vec![group(125.0)],
                complete: true,
            }),
            None,
            None,
        ))
        .expect("send busy");
        tx.send((
            t0 + Duration::from_millis(10),
            Duration::from_millis(250),
            Duration::from_millis(250),
            Some(GroupReading {
                groups: vec![group(0.0)],
                complete: true,
            }),
            None,
            None,
        ))
        .expect("send idle");
        let (laps, cycles) = frame(1.0, 0.0);
        rec.record_main(t0, &laps, &cycles, &Parts::default(), FrameCounts::default(), Vec::new());
        let json = rec.to_json();
        assert!(json.contains("\"aurora-jobs\":50.0"), "{json}");
        assert!(json.contains("\"aurora-jobs\":0.0"), "idle group falls to zero: {json}");
    }

    #[test]
    fn worker_samples_become_counter_tracks() {
        let t0 = Instant::now();
        let mut rec = Recorder::default();
        let (laps, cycles) = frame(1.0, 0.0);
        rec.record_main(t0, &laps, &cycles, &Parts::default(), FrameCounts::default(), Vec::new());
        rec.workers.push_back(WorkerSample {
            at_us: 500,
            groups: vec![("aurora-jobs".to_string(), 42.5, 80.0, 3)],
            groups_valid: true,
            reset_events: 0,
            memory_mb: Some((123.4, 56.7, 200.0, 12.5)),
            power: Some((2.0, 1.0)),
        });
        let json = rec.to_json();
        assert!(json.contains("\"ph\":\"C\""), "{json}");
        assert!(json.contains("\"aurora-jobs\":42.5"), "{json}");
        assert!(json.contains("\"aurora-jobs busiest\":80.0"), "{json}");
        assert!(json.contains("\"aurora-jobs threads\":3"), "{json}");
        assert!(json.contains("\"memory working set\":123.4"), "{json}");
        assert!(json.contains("\"memory private\":56.7"), "{json}");
        assert!(json.contains("\"memory peak\":200.0"), "{json}");
        assert!(json.contains("\"page faults/s\":12.5"), "{json}");
        assert!(json.contains("\"thermal state\":2"), "{json}");
        assert!(json.contains("\"low power mode\":1"), "{json}");
    }

    #[test]
    fn fps_is_clamped_so_a_tiny_startup_frame_is_no_thousand_fps() {
        let t0 = Instant::now();
        let mut rec = Recorder::default();
        let (laps, cycles) = frame(0.001, 0.0);
        rec.record_main(t0, &laps, &cycles, &Parts::default(), FrameCounts::default(), Vec::new());
        let json = rec.to_json();
        assert!(json.contains("\"fps\":1000.0"), "{json}");
        assert!(!json.contains("1000000"), "{json}");
    }

    #[test]
    fn pace_counter_is_omitted_when_it_never_moved() {
        let t0 = Instant::now();
        let mut phases = [0.0; RENDER_PHASES.len()];
        phases[RENDER_PHASES.iter().position(|p| *p == "acquire").expect("phase")] = 1.0;
        let still = |rec: &mut Recorder, pace_ms: f32| {
            for index in [4, 5] {
                let stats = RenderStats {
                    frame_index: index,
                    packet_index: index,
                    render_started: Some(t0 + Duration::from_millis(index)),
                    cpu_phases: phases,
                    pace_ms,
                    ..Default::default()
                };
                rec.record_render(&stats);
                rec.record_scalars(&stats, t0);
            }
        };
        let mut rec = Recorder::default();
        still(&mut rec, 0.0);
        let json = rec.to_json();
        assert!(!json.contains("\"name\":\"pace_ms\",\"ph\":\"C\""), "{json}");
        let mut rec = Recorder::default();
        still(&mut rec, 2.5);
        let json = rec.to_json();
        assert!(json.contains("\"name\":\"pace_ms\",\"ph\":\"C\""), "{json}");
    }

    #[test]
    fn packets_that_present_nothing_are_marked_once_a_second() {
        let t0 = Instant::now();
        let mut rec = Recorder::default();
        let (laps, cycles) = frame(1.0, 0.0);
        rec.record_main(t0, &laps, &cycles, &Parts::default(), FrameCounts::default(), Vec::new());
        let mut phases = [0.0; RENDER_PHASES.len()];
        phases[RENDER_PHASES.iter().position(|p| *p == "acquire").expect("phase")] = 1.0;
        let packet = |index: u64, at_ms: u64, presented: bool| RenderStats {
            frame_index: index,
            render_started: Some(t0 + Duration::from_millis(at_ms)),
            cpu_phases: phases,
            presented,
            ..Default::default()
        };
        // occluded: frames tick, nothing presents (draws stay 0)
        for (index, at_ms) in [(1, 1), (2, 3), (3, 900), (4, 1100)] {
            rec.record_render(&packet(index, at_ms, false));
        }
        // presenting again ends the stretch; a new one marks afresh
        rec.record_render(&packet(5, 1200, true));
        rec.record_render(&packet(6, 1250, false));
        let json = rec.to_json();
        // the first packet, one a second later, and the new stretch
        assert_eq!(json.matches("\"name\":\"not presenting\"").count(), 3, "{json}");
        assert!(
            json.contains("\"name\":\"not presenting\",\"cat\":\"main\",\"ph\":\"i\",\"s\":\"t\",\"ts\":1000"),
            "{json}"
        );
        assert!(json.contains("\"detail\":\"frame 1, draws 0\""), "{json}");
    }

    #[test]
    fn net_queue_spikes_are_marked_once_per_crossing() {
        let t0 = Instant::now();
        let mut rec = Recorder::default();
        let (laps, cycles) = frame(1.0, 0.0);
        for (i, queue) in [0usize, 1500, 1600, 10, 1200, 1200].into_iter().enumerate() {
            let counts = FrameCounts {
                net_queue: queue,
                net_processed: 42,
                net_oldest_ms: 7,
                ..FrameCounts::default()
            };
            rec.record_main(
                t0 + Duration::from_millis(10 * i as u64),
                &laps,
                &cycles,
                &Parts::default(),
                counts,
                Vec::new(),
            );
        }
        let json = rec.to_json();
        // the crossings at the second and fifth frames only
        assert_eq!(json.matches("\"name\":\"net queue spike\"").count(), 2, "{json}");
        assert!(
            json.contains("\"net_queue\":1500,\"net_processed\":42,\"net_oldest_ms\":7"),
            "{json}"
        );
        // the applied-events counter rides the every-fourth sampling
        assert!(json.contains("\"name\":\"net_processed\",\"ph\":\"C\""), "{json}");
    }

    #[test]
    fn net_queue_spikes_survive_pruning_without_inventing_crossings() {
        let t0 = Instant::now();
        let mut rec = Recorder::default();
        let (laps, cycles) = frame(1.0, 0.0);
        let record = |rec: &mut Recorder, at_ms: u64, queue: usize| {
            rec.record_main(
                t0 + Duration::from_millis(at_ms),
                &laps,
                &cycles,
                &Parts::default(),
                FrameCounts {
                    net_queue: queue,
                    ..FrameCounts::default()
                },
                Vec::new(),
            );
        };
        record(&mut rec, 0, 0);
        // the crossing: this frame keeps its marker when the frame
        // before it expires out of the retained window
        record(&mut rec, 19_000, 1500);
        record(&mut rec, 21_000, 1600);
        let json = rec.to_json();
        assert_eq!(json.matches("\"name\":\"net queue spike\"").count(), 1, "{json}");
        assert!(json.contains("\"net_queue\":1500"), "{json}");
    }

    #[test]
    fn skipped_packets_mark_not_presenting() {
        // the shape `skip` returns: no start time, no phases, nothing
        // presented — the case the marker exists for
        let t0 = Instant::now();
        let mut rec = Recorder::default();
        let (laps, cycles) = frame(1.0, 0.0);
        rec.record_main(t0, &laps, &cycles, &Parts::default(), FrameCounts::default(), Vec::new());
        let skipped = |index: u64| RenderStats {
            frame_index: index,
            ..Default::default()
        };
        rec.record_render(&skipped(9));
        rec.record_render(&skipped(10));
        rec.record_render(&RenderStats {
            frame_index: 11,
            presented: true,
            render_started: Some(t0),
            ..Default::default()
        });
        rec.record_render(&skipped(12));
        let json = rec.to_json();
        // the stretch's first packet and the new stretch after presenting
        assert_eq!(json.matches("\"name\":\"not presenting\"").count(), 2, "{json}");
        assert!(json.contains("\"detail\":\"frame 9, draws 0\""), "{json}");
        assert!(json.contains("\"detail\":\"frame 12, draws 0\""), "{json}");
    }

    #[test]
    fn skipped_packets_leave_no_dedup_keys() {
        // a presentation gap (occluded window, sleeping display)
        // skips packet after packet with no render start: each
        // used to leave a `seen_renders` key that no pruning cutoff
        // could ever reach (no render sample ages out), growing
        // for as long as the gap lasted. The marks still record.
        let mut rec = Recorder::default();
        for index in 0..1000u64 {
            rec.record_render(&RenderStats {
                frame_index: index,
                ..Default::default()
            });
        }
        assert!(rec.seen_renders.is_empty(), "no key retained per skipped packet");
        assert_eq!(rec.marks.len(), 1, "the stretch's first packet still marks");
    }

    #[test]
    fn worker_groups_that_never_woke_leave_no_track() {
        let t0 = Instant::now();
        let mut rec = Recorder::default();
        let (laps, cycles) = frame(1.0, 0.0);
        rec.record_main(t0, &laps, &cycles, &Parts::default(), FrameCounts::default(), Vec::new());
        rec.workers.push_back(WorkerSample {
            at_us: 500,
            groups: vec![("aurora-never".to_string(), 0.0, 0.0, 1), ("aurora-jobs".to_string(), 10.0, 5.0, 2)],
            groups_valid: true,
            reset_events: 0,
            memory_mb: None,
            power: None,
        });
        // a failed thread snapshot in between reads empty: no exit
        // is reported from it (the threads may still be running)
        rec.workers.push_back(WorkerSample {
            at_us: 1000,
            groups: Vec::new(),
            groups_valid: false,
            reset_events: 0,
            memory_mb: None,
            power: None,
        });
        // the group is gone from the next good sample (its threads
        // exited): its counters fall to zero there, once
        rec.workers.push_back(WorkerSample {
            at_us: 1500,
            groups: vec![("aurora-never".to_string(), 0.0, 0.0, 1)],
            groups_valid: true,
            reset_events: 0,
            memory_mb: None,
            power: None,
        });
        let json = rec.to_json();
        assert!(!json.contains("aurora-never"), "{json}");
        assert!(json.contains("\"aurora-jobs\":10.0"), "{json}");
        assert!(json.contains("\"aurora-jobs\":0.0"), "{json}");
        assert!(json.contains("\"aurora-jobs busiest\":0.0"), "{json}");
        assert!(json.contains("\"aurora-jobs threads\":0"), "{json}");
        assert_eq!(json.matches("\"aurora-jobs\":0.0").count(), 1, "{json}");
    }

    #[test]
    fn worker_events_charge_each_group_counter_and_exit_reset() {
        let group = |name: &str| (name.to_string(), 10.0, 5.0, 2);
        let mut sample = WorkerSample {
            at_us: 0,
            groups: vec![group("a"), group("b"), group("c"), group("d")],
            groups_valid: true,
            reset_events: 0,
            memory_mb: Some((1.0, 2.0, 3.0, 0.0)),
            power: None,
        };
        assert_eq!(worker_events(&sample), 16, "four groups and four memory counters");
        sample.power = Some((1.0, 0.0));
        assert_eq!(worker_events(&sample), 18);
        sample.groups.pop();
        sample.memory_mb = None;
        sample.power = None;
        sample.reset_events = 3;
        assert_eq!(worker_events(&sample), 12, "three group counters plus one exit reset");
    }

    #[test]
    fn a_group_seen_in_an_incomplete_reading_falls_to_zero_when_it_exits() {
        let t0 = Instant::now();
        let mut rec = Recorder::default();
        let (laps, cycles) = frame(1.0, 0.0);
        rec.record_main(t0, &laps, &cycles, &Parts::default(), FrameCounts::default(), Vec::new());
        let group = |name: &str, pct: f64| (name.to_string(), pct, pct, 1usize);
        // a partial reading first lists aurora-jobs
        rec.workers.push_back(WorkerSample {
            at_us: 500,
            groups: vec![group("aurora-jobs", 20.0)],
            groups_valid: false,
            reset_events: 0,
            memory_mb: None,
            power: None,
        });
        // the next complete reading no longer lists it: its counters fall
        // to zero there, once
        rec.workers.push_back(WorkerSample {
            at_us: 1000,
            groups: vec![group("aurora-net", 10.0)],
            groups_valid: true,
            reset_events: 3,
            memory_mb: None,
            power: None,
        });
        let json = rec.to_json();
        assert!(json.contains("\"aurora-jobs\":0.0"), "{json}");
        assert!(json.contains("\"aurora-jobs busiest\":0.0"), "{json}");
        assert!(json.contains("\"aurora-jobs threads\":0"), "{json}");
        assert_eq!(json.matches("\"aurora-jobs\":0.0").count(), 1, "{json}");
    }

    #[test]
    fn a_disappearing_group_charges_its_exit_reset_to_the_budget() {
        let t0 = Instant::now();
        let mut rec = Recorder::default();
        let (laps, cycles) = frame(1.0, 0.0);
        rec.record_main(t0, &laps, &cycles, &Parts::default(), FrameCounts::default(), Vec::new());
        let (tx, rx) = std::sync::mpsc::sync_channel(4);
        rec.worker_rx = Some(rx);
        let group = |name: &str| GroupTime {
            group: name.to_string(),
            ms: 125.0,
            threads: 2,
            busiest_ms: 100.0,
        };
        for (i, name) in ["aurora-jobs", "aurora-net"].into_iter().enumerate() {
            tx.send((
                t0 + Duration::from_millis(250 * (i as u64 + 1)),
                Duration::from_millis(250),
                Duration::from_millis(250),
                Some(GroupReading {
                    groups: vec![group(name)],
                    complete: true,
                }),
                None,
                None,
            ))
            .expect("sent");
        }
        rec.drain_workers();
        assert_eq!(rec.workers.len(), 2);
        assert_eq!(rec.workers[0].reset_events, 0);
        assert_eq!(rec.workers[1].reset_events, 3, "jobs ended: its three counters reset");
    }

    #[test]
    fn worker_samples_drain_from_the_probe_channel_on_record() {
        let t0 = Instant::now();
        let mut rec = Recorder::default();
        let (tx, rx) = std::sync::mpsc::sync_channel(4);
        rec.worker_rx = Some(rx);
        let group = |name: &str, ms: f64| GroupTime {
            group: name.to_string(),
            ms,
            threads: 2,
            busiest_ms: ms.min(100.0),
        };
        tx.send((
            t0 + Duration::from_millis(5),
            Duration::from_millis(250),
            Duration::from_millis(250),
            Some(GroupReading {
                groups: vec![group("aurora-jobs", 125.0), group("main", 250.0)],
                complete: true,
            }),
            None,
            Some(crate::power_state::State {
                low_power: true,
                thermal: crate::power_state::Thermal::Fair,
            }),
        ))
        .expect("send");
        let (laps, cycles) = frame(1.0, 0.0);
        rec.record_main(t0, &laps, &cycles, &Parts::default(), FrameCounts::default(), Vec::new());
        let json = rec.to_json();
        // 125 ms of a 250 ms interval is 50% of one core; main is left out
        assert!(json.contains("\"aurora-jobs\":50.0"), "{json}");
        assert!(json.contains("\"aurora-jobs busiest\":40.0"), "{json}");
        assert!(json.contains("\"aurora-jobs threads\":2"), "{json}");
        assert!(!json.contains("\"main\":100"), "{json}");
        // the power state rides the same sample as counters
        assert!(json.contains("\"thermal state\":1"), "{json}");
        assert!(json.contains("\"low power mode\":1"), "{json}");
    }

    #[test]
    fn counts_become_counter_tracks_and_slow_frames_get_markers() {
        let t0 = Instant::now();
        let mut rec = Recorder::default();
        for i in 0..4u64 {
            let (laps, cycles) = frame(if i == 3 { 40.0 } else { 8.0 }, 0.0);
            let counts = FrameCounts {
                objects: 10 + i as usize,
                ..Default::default()
            };
            rec.record_main(
                t0 + Duration::from_millis(i * 10),
                &laps,
                &cycles,
                &Parts::default(),
                counts,
                Vec::new(),
            );
        }
        // render packet 8 (a multiple of 4) counters too
        let acquire = RENDER_PHASES.iter().position(|p| *p == "acquire").expect("phase");
        let mut phases = [0.0; RENDER_PHASES.len()];
        phases[acquire] = 1.0;
        let stats = RenderStats {
            frame_index: 8,
            packet_index: 8,
            presented: true,
            render_started: Some(t0 + Duration::from_millis(1)),
            cpu_phases: phases,
            draws: 702,
            triangles: 380_000,
            packet_ms: 1.25,
            memory_work: aurora_render::MemoryWork {
                staged_bytes: 2_000_000,
                ..Default::default()
            },
            ..Default::default()
        };
        rec.set_header("Test GPU", true);
        rec.record_render(&stats);
        rec.record_scalars(&stats, t0);
        let json = rec.to_json();
        // frame 4's objects as a counter (its strip form has a comma after)
        assert!(json.contains("\"objects\":13}"), "{json}");
        assert!(json.contains("\"draws\":702}"), "{json}");
        // three instants: the slow frame, the summary and the header
        assert_eq!(json.matches("\"ph\":\"i\"").count(), 3, "{json}");
        assert!(json.contains("slow frame 40.0ms"), "{json}");
        assert!(json.contains("\"slowest_lap\":\"events\""), "{json}");
        assert!(json.contains("\"packet_ms\":1.250"), "{json}");
        assert!(json.contains("\"vram staged\":1.907"), "{json}");
        // packet scalars and totals also as counters (packet 8 sampled)
        assert!(json.contains("\"name\":\"packet_ms\",\"ph\":\"C\""), "{json}");
        assert!(json.contains("\"name\":\"wait_render_ms\",\"ph\":\"C\""), "{json}");
        assert!(json.contains("\"render_ms\":1.000"), "{json}");
        // window summary at the first frame: totals are 8, 8, 8, 40 ms
        assert!(json.contains("\"name\":\"frame_ms summary\""), "{json}");
        assert!(json.contains("\"median_ms\":8.000"), "{json}");
        assert!(json.contains("\"p95_ms\":40.000"), "{json}");
        assert!(json.contains("\"max_ms\":40.000"), "{json}");
        // header marker names the build, GPU, window and FG state
        assert!(json.contains("\"name\":\"trace header\""), "{json}");
        assert!(json.contains("\"gpu\":\"Test GPU\""), "{json}");
        assert!(json.contains("\"frame_generation\":true"), "{json}");
        assert!(json.contains("\"window_seconds\":20"), "{json}");
    }

    #[test]
    fn caller_marks_and_context_reach_the_trace() {
        let t0 = Instant::now();
        let mut rec = Recorder::default();
        rec.set_context("region", "Somewhere (1, 2, 3)");
        rec.set_context("region", "Elsewhere");
        let (laps, cycles) = frame(1.0, 0.0);
        rec.record_main(t0, &laps, &cycles, &Parts::default(), FrameCounts::default(), Vec::new());
        rec.record_mark("teleport", "Elsewhere (128, 128, 32)");
        rec.record_mark("settings changed", "");
        let json = rec.to_json();
        // the last region value wins, in the header
        assert!(json.contains("\"region\":\"Elsewhere\""), "{json}");
        assert!(!json.contains("Somewhere"), "{json}");
        // marks are instants on the main lane, the detail escaped
        assert!(json.contains("\"name\":\"teleport\""), "{json}");
        assert!(json.contains("\"detail\":\"Elsewhere (128, 128, 32)\""), "{json}");
        assert!(json.contains("\"name\":\"settings changed\""), "{json}");
    }

    #[test]
    fn region_changes_and_window_resizes_are_marked() {
        let t0 = Instant::now();
        let mut rec = Recorder::default();
        // a region set before the first frame is header state, not a change
        rec.set_context("region", "First (1, 2, 3)");
        let (laps, cycles) = frame(1.0, 0.0);
        rec.record_main(t0, &laps, &cycles, &Parts::default(), FrameCounts::default(), Vec::new());
        rec.set_context("region", "First (1, 2, 3)");
        rec.set_context("region", "Second (4, 5, 6)");
        // a region literally named "mixed" is an ordinary value: the
        // next change still replaces it (and marks once)
        rec.set_context("region", "mixed");
        rec.set_context("region", "Third (7, 8, 9)");
        rec.record_resize_at(t0, 800, 600, 2.5);
        rec.record_resize_at(t0, 800, 600, 2.5);
        rec.record_resize_at(t0, 1024, 768, 0.5);
        // a presentation mode changed mid-recording reads "mixed"
        // (sticky), not the newest value over the earlier baseline
        rec.set_context("present_mode", "Fifo");
        rec.set_context("present_mode", "Mailbox");
        rec.set_context("present_mode", "Fifo");
        // a renderer replaced mid-recording (GPU recovery) brings
        // its own sampled Metal baseline: both keys read "mixed"
        // instead of the new renderer's values over the old frames
        rec.set_context("metal_recommended_mb", "4096");
        rec.set_context("metal_allocated_at_renderer_start_mb", "1024");
        rec.set_context("metal_recommended_mb", "8192");
        rec.set_context("metal_allocated_at_renderer_start_mb", "2048");
        let json = rec.to_json();
        assert_eq!(json.matches("\"name\":\"region changed\"").count(), 3, "{json}");
        assert!(json.contains("\"detail\":\"Second (4, 5, 6)\""), "{json}");
        assert!(json.contains("\"detail\":\"Third (7, 8, 9)\""), "{json}");
        assert!(json.contains("\"region\":\"Third (7, 8, 9)\""), "{json}");
        assert_eq!(json.matches("\"name\":\"window resized\"").count(), 2, "{json}");
        assert!(json.contains("\"detail\":\"800x600, 2.5 ms\""), "{json}");
        assert!(json.contains("\"detail\":\"1024x768, 0.5 ms\""), "{json}");
        assert!(json.contains("\"present_mode\":\"mixed\""), "{json}");
        assert!(json.contains("\"metal_recommended_mb\":\"mixed\""), "{json}");
        assert!(json.contains("\"metal_allocated_at_renderer_start_mb\":\"mixed\""), "{json}");
    }

    #[test]
    fn marks_predating_the_first_frame_are_filtered_at_the_epoch() {
        let t0 = Instant::now();
        let mut rec = Recorder::default();
        // drained in with the first frame: one from before it, one in it
        rec.record_mark_at(t0 - Duration::from_millis(5), "stale mark", "");
        rec.record_mark_at(t0 + Duration::from_millis(1), "fresh mark", "");
        let (laps, cycles) = frame(1.0, 0.0);
        rec.record_main(t0, &laps, &cycles, &Parts::default(), FrameCounts::default(), Vec::new());
        let json = rec.to_json();
        assert!(!json.contains("stale mark"), "{json}");
        assert!(json.contains("fresh mark"), "{json}");
    }

    #[test]
    fn marks_expire_with_the_retained_window() {
        // a mark at the window's start is gone once its frames age
        // out: it must not stretch the timeline into an interval
        // with no frames
        let t0 = Instant::now();
        let mut rec = Recorder::default();
        let (laps, cycles) = frame(1.0, 0.0);
        rec.record_main(t0, &laps, &cycles, &Parts::default(), FrameCounts::default(), Vec::new());
        rec.record_mark("teleport", "Elsewhere");
        rec.record_main(
            t0 + Duration::from_secs(21),
            &laps,
            &cycles,
            &Parts::default(),
            FrameCounts::default(),
            Vec::new(),
        );
        let json = rec.to_json();
        assert!(!json.contains("\"name\":\"teleport\""), "{json}");
        assert!(json.contains("\"frame\":2,"), "{json}");
    }

    #[test]
    fn net_milestones_outlive_the_frame_ring_and_keep_their_order() {
        // a login queued before the first frame (the arrival itself)
        // must still read after the frames around it aged out of
        // the 20 s window: the dump after a failed arrival is the
        // trace's reason to exist
        let t0 = Instant::now();
        let mut rec = Recorder::default();
        rec.record_net_milestones(vec![
            (t0 + Duration::from_secs(2), "AgentMovementComplete".to_string(), String::new()),
            (t0, "login accepted".to_string(), String::new()),
            (
                t0 + Duration::from_secs(1),
                "circuit started".to_string(),
                "main region".to_string(),
            ),
        ]);
        let (laps, cycles) = frame(1.0, 0.0);
        rec.record_main(
            t0 + Duration::from_secs(5),
            &laps,
            &cycles,
            &Parts::default(),
            FrameCounts::default(),
            Vec::new(),
        );
        rec.record_main(
            t0 + Duration::from_secs(60),
            &laps,
            &cycles,
            &Parts::default(),
            FrameCounts::default(),
            Vec::new(),
        );
        let json = rec.to_json();
        assert!(json.contains("\"name\":\"login / network\""), "{json}");
        assert!(!json.contains("\"frame\":1,"), "the first frame aged out: {json}");
        assert!(json.contains("\"frame\":2,"), "{json}");
        let at = |name: &str| {
            let start = json.find(&format!("\"name\":\"{name}\"")).expect(name);
            let ts = json[start..].find("\"ts\":").expect("ts") + start + 5;
            json[ts..].split(',').next().expect("ts value").parse::<u64>().expect("ts number")
        };
        assert_eq!(at("login accepted"), 0, "{json}");
        assert_eq!(at("circuit started"), 1_000_000, "{json}");
        assert_eq!(at("AgentMovementComplete"), 2_000_000, "{json}");
        let (login, circuit, complete) = (
            json.find("\"name\":\"login accepted\"").expect("login"),
            json.find("\"name\":\"circuit started\"").expect("circuit"),
            json.find("\"name\":\"AgentMovementComplete\"").expect("complete"),
        );
        assert!(login < circuit && circuit < complete, "time order: {json}");
    }

    #[test]
    fn evicted_net_milestones_leave_a_truncation_marker() {
        // more milestones than the lane keeps: the oldest are dropped,
        // and the lane opens with a marker saying how many, so their
        // absence does not read as never observed
        let t0 = Instant::now();
        let mut rec = Recorder::default();
        let cap = NET_MILESTONE_CAP;
        let input: Vec<_> = (0..cap + 3)
            .map(|i| (t0 + Duration::from_millis(i as u64), format!("m{i}"), String::new()))
            .collect();
        rec.record_net_milestones(input);
        let json = rec.to_json();
        assert!(json.contains("\"name\":\"milestones truncated\""), "{json}");
        assert!(json.contains("\"dropped\":3"), "{json}");
        assert!(!json.contains("\"name\":\"m0\""), "oldest dropped: {json}");
        assert!(!json.contains("\"name\":\"m2\""), "oldest dropped: {json}");
        assert!(json.contains("\"name\":\"m3\""), "newest kept: {json}");
        // dropped from the profiler's pending queue before the recording
        let mut rec = Recorder::default();
        rec.record_net_milestones_evicted(5);
        rec.record_net_milestones(vec![(t0, "login started".to_string(), String::new())]);
        let json = rec.to_json();
        assert!(json.contains("\"name\":\"milestones truncated\""), "{json}");
        assert!(json.contains("\"dropped\":5"), "{json}");
    }

    #[test]
    fn an_early_milestone_does_not_admit_work_from_before_the_capture() {
        // the login milestone predates the first frame by seconds:
        // it sets the timeline's origin, but a render packet that
        // started after it and before the capture is still excluded
        let t0 = Instant::now();
        let mut rec = Recorder::default();
        rec.record_net_milestones(vec![(t0, "login accepted".to_string(), String::new())]);
        let (laps, cycles) = frame(1.0, 0.0);
        rec.record_main(
            t0 + Duration::from_secs(5),
            &laps,
            &cycles,
            &Parts::default(),
            FrameCounts::default(),
            Vec::new(),
        );
        let acquire = RENDER_PHASES.iter().position(|p| *p == "acquire").expect("phase");
        let mut phases = [0.0; RENDER_PHASES.len()];
        phases[acquire] = 1.0;
        for (index, at) in [(41u64, Duration::from_secs(2)), (42u64, Duration::from_secs(6))] {
            rec.record_render(&RenderStats {
                frame_index: index,
                render_started: Some(t0 + at),
                cpu_phases: phases,
                ..Default::default()
            });
        }
        let json = rec.to_json();
        assert!(json.contains("\"name\":\"login accepted\""), "{json}");
        assert!(!json.contains("\"frame\":41,"), "before the capture: {json}");
        assert!(json.contains("\"frame\":42,"), "inside the capture: {json}");

        // and a milestone drained in during the first frame never
        // puts the origin past that frame's start
        let mut rec = Recorder::default();
        rec.record_net_milestones(vec![(
            t0 + Duration::from_millis(5),
            "circuit started".to_string(),
            "main region".to_string(),
        )]);
        rec.record_main(t0, &laps, &cycles, &Parts::default(), FrameCounts::default(), Vec::new());
        let json = rec.to_json();
        assert!(
            json.contains("\"name\":\"circuit started\",\"cat\":\"network\",\"ph\":\"i\",\"s\":\"t\",\"ts\":5000"),
            "{json}"
        );
    }

    #[test]
    fn net_events_map_to_milestones_without_sensitive_details() {
        let mut seen = NetArrivalSeen::default();
        let caps = |handle: u64, n: usize| NetEvent::Capabilities {
            handle,
            caps: Arc::new(
                (0..n)
                    .map(|i| (format!("Cap{i}"), format!("https://example.invalid/{i}")))
                    .collect(),
            ),
        };
        // the destination region is known from the login on
        assert_eq!(net_milestone_for(&NetEvent::MainRegionChanged { handle: 1 }, &mut seen), None);
        // seeded once per arrival, updated after
        assert_eq!(
            net_milestone_for(&caps(1, 3), &mut seen),
            Some(("capabilities seeded".to_string(), "3 capabilities".to_string()))
        );
        assert_eq!(
            net_milestone_for(&caps(1, 4), &mut seen),
            Some(("capabilities updated".to_string(), "4 capabilities".to_string()))
        );
        // (an empty batch still carries the flag logic: the first
        // object update of the arrival is the milestone)
        let objects = |handle: u64| NetEvent::ObjectUpdates {
            handle,
            objects: Vec::new(),
        };
        assert_eq!(
            net_milestone_for(&objects(1), &mut seen).map(|(n, _)| n),
            Some("first object update received".to_string())
        );
        assert_eq!(net_milestone_for(&objects(1), &mut seen), None);
        // a new main region (a teleport or crossing) starts the
        // firsts again — for that region only: the old region's
        // late updates no longer count as the arrival's firsts
        assert_eq!(net_milestone_for(&NetEvent::MainRegionChanged { handle: 2 }, &mut seen), None);
        assert_eq!(net_milestone_for(&objects(1), &mut seen), None, "the old region is out of scope");
        assert_eq!(
            net_milestone_for(&objects(2), &mut seen).map(|(n, _)| n),
            Some("first object update received".to_string())
        );
        // a refusal is its category, never the server's text (which
        // can echo the account): no name, no address in the detail
        let failed = NetEvent::LoginFailed {
            error: "refused for Jane Doe at https://example.invalid/x".to_string(),
            mfa_required: false,
            tos_required: false,
            critical_required: false,
            bad_credentials: true,
            previous_session: false,
            next_server: None,
            unencrypted_server: None,
        };
        assert_eq!(
            net_milestone_for(&failed, &mut seen),
            Some(("login failed".to_string(), "bad credentials".to_string()))
        );
        // a disconnect exports its fixed category only, whatever
        // the (server-supplied) reason text carries
        let gone = NetEvent::Disconnected {
            reason: "kicked; see https://example.invalid/cap/secret-token now".to_string(),
            lost: false,
        };
        assert_eq!(
            net_milestone_for(&gone, &mut seen),
            Some(("disconnected".to_string(), "ended by the grid".to_string()))
        );
        // a session milestone: kind, region and status, no address
        let closed = NetEvent::NetworkMilestone(aurora_net::NetMilestone {
            kind: NetMilestoneKind::EventQueueClosed,
            status: Some(404),
            ms: None,
            main: false,
        });
        assert_eq!(
            net_milestone_for(&closed, &mut seen),
            Some(("event queue closed".to_string(), "neighbour region, status 404".to_string()))
        );
    }

    #[test]
    fn arrival_milestones_stay_scoped_to_the_destination_region() {
        // interleaved traffic of the region being left must not
        // spend the destination arrival's firsts, and the
        // destination's own firsts still land after it
        let mut seen = NetArrivalSeen::default();
        assert_eq!(net_milestone_for(&NetEvent::MainRegionChanged { handle: 2 }, &mut seen), None);
        let caps = |handle: u64| NetEvent::Capabilities {
            handle,
            caps: Arc::new([("EventQueueGet".to_string(), "https://example.invalid/queue".to_string())].into()),
        };
        let terrain = |handle: u64| NetEvent::Terrain {
            handle,
            patches: vec![aurora_net::terrain::TerrainPatch {
                x: 0,
                y: 0,
                size: 0,
                heights: Vec::new(),
            }],
        };
        let objects = |handle: u64| NetEvent::ObjectUpdates {
            handle,
            objects: Vec::new(),
        };
        assert_eq!(net_milestone_for(&caps(1), &mut seen), None);
        assert_eq!(net_milestone_for(&terrain(1), &mut seen), None);
        assert_eq!(net_milestone_for(&objects(1), &mut seen), None);
        assert_eq!(
            net_milestone_for(&caps(2), &mut seen),
            Some(("capabilities seeded".to_string(), "1 capabilities".to_string()))
        );
        assert_eq!(
            net_milestone_for(&terrain(2), &mut seen).map(|(n, _)| n),
            Some("first terrain received".to_string())
        );
        assert_eq!(net_milestone_for(&objects(1), &mut seen), None, "still the old region");
        assert_eq!(
            net_milestone_for(&objects(2), &mut seen).map(|(n, _)| n),
            Some("first object update received".to_string())
        );
    }

    #[test]
    fn a_server_kick_reason_never_reaches_the_trace_json() {
        // a synthetic kick carrying a name, an email, a bare
        // address, an opaque identifier and a URL: none of it
        // may appear in the exported JSON, only the category
        let reason = "kicked Zxqw Person zxqw@example.invalid 203.0.113.77 \
                      token-opaque-12345 https://cap.example.invalid/zxqw-secret";
        let (name, detail) = net_milestone_for(
            &NetEvent::Disconnected {
                reason: reason.to_string(),
                lost: false,
            },
            &mut NetArrivalSeen::default(),
        )
        .expect("milestone");
        assert_eq!((name.as_str(), detail.as_str()), ("disconnected", "ended by the grid"));
        let t0 = Instant::now();
        let mut rec = Recorder::default();
        let (laps, cycles) = frame(1.0, 0.0);
        rec.record_main(t0, &laps, &cycles, &Parts::default(), FrameCounts::default(), Vec::new());
        rec.record_net_milestones(vec![(t0 + Duration::from_secs(1), name, detail)]);
        let json = rec.to_json();
        for secret in [
            "Zxqw Person",
            "zxqw@example.invalid",
            "203.0.113.77",
            "token-opaque-12345",
            "https://cap.example.invalid/zxqw-secret",
            "cap.example.invalid",
        ] {
            assert!(!json.contains(secret), "{secret} leaked into the trace: {json}");
        }
        assert!(json.contains("\"name\":\"disconnected\""), "{json}");
        assert!(json.contains("\"detail\":\"ended by the grid\""), "{json}");
    }

    #[test]
    fn gpu_totals_export_without_pass_spans_and_join_their_packet() {
        // frame-total timer mode: samples carry a total and no
        // spans; readbacks arriving late and out of order still
        // join the packet their (generation, index) names
        let t0 = Instant::now();
        let mut rec = Recorder::default();
        let (laps, cycles) = frame(1.0, 0.0);
        rec.record_main(t0, &laps, &cycles, &Parts::default(), FrameCounts::default(), Vec::new());
        let acquire = RENDER_PHASES.iter().position(|p| *p == "acquire").expect("phase");
        let mut phases = [0.0; RENDER_PHASES.len()];
        phases[acquire] = 1.0;
        for (index, submit_ms) in [(41u64, 10u64), (42u64, 20u64)] {
            rec.record_render(&RenderStats {
                frame_index: index,
                render_started: Some(t0),
                submit_instant: Some(t0 + Duration::from_millis(submit_ms)),
                cpu_phases: phases,
                ..Default::default()
            });
        }
        let mut total_only = |index: u64, total_ms: f32, at: Instant| {
            let spans = GpuSpans {
                total_ms,
                ..Default::default()
            };
            rec.record_gpu(
                &RenderStats {
                    gpu_samples: [(index, spans), Default::default(), Default::default()],
                    gpu_samples_len: 1,
                    ..Default::default()
                },
                at,
            );
        };
        // the later packet's readback lands first (delayed queue)
        total_only(42, 5.0, t0 + Duration::from_millis(90));
        total_only(41, 2.0, t0 + Duration::from_millis(95));
        let json = rec.to_json();
        assert!(
            json.contains("\"ts\":10000,\"pid\":1,\"args\":{\"gpu_ms\":2.000}"),
            "packet 41's total at its submission: {json}"
        );
        assert!(
            json.contains("\"ts\":20000,\"pid\":1,\"args\":{\"gpu_ms\":5.000}"),
            "packet 42's total at its submission: {json}"
        );
    }

    #[test]
    fn an_older_gpu_readback_still_records_after_a_newer_one_is_ready() {
        // a newer readback can be harvested while an older packet is
        // still pending: after pruning keeps the newer packet at the
        // front, the watermark must not move to it, or the older
        // readback would be rejected with its total and spans lost
        let t0 = Instant::now();
        let mut rec = Recorder::default();
        let (laps, cycles) = frame(1.0, 0.0);
        rec.record_main(t0, &laps, &cycles, &Parts::default(), FrameCounts::default(), Vec::new());
        let mut spans = GpuSpans::default();
        spans.spans[0] = aurora_render::GpuSpan {
            element: 0,
            start_ms: 0.0,
            dur_ms: 1.0,
        };
        spans.total_ms = 1.0;
        spans.len = 1;
        let stats = |index: u64| RenderStats {
            frame_index: index,
            gpu_frame_index: Some(index),
            gpu_spans: Some(spans),
            ..Default::default()
        };
        rec.record_gpu(&stats(3), t0 + Duration::from_millis(30));
        // prune with packet 3 at the front: nothing aged out
        rec.record_main(
            t0 + Duration::from_secs(1),
            &laps,
            &cycles,
            &Parts::default(),
            FrameCounts::default(),
            Vec::new(),
        );
        rec.record_gpu(&stats(2), t0 + Duration::from_millis(20));
        let keys: Vec<(u64, u64)> = rec.gpus.iter().map(|g| (g.generation, g.index)).collect();
        assert!(keys.contains(&(0, 3)), "the newer readback is recorded: {keys:?}");
        assert!(keys.contains(&(0, 2)), "the older readback still records: {keys:?}");
    }

    #[test]
    fn gpu_spans_anchor_to_the_submission_not_the_bookkeeping_after_it() {
        // the readback is recorded long after the submission (the
        // arrive time differs); the spans still anchor to the
        // host submission instant, not to that later recording
        // time nor to the render-phase submit offset
        let t0 = Instant::now();
        let mut rec = Recorder::default();
        let (laps, cycles) = frame(1.0, 0.0);
        rec.record_main(t0, &laps, &cycles, &Parts::default(), FrameCounts::default(), Vec::new());
        let mut phases = [0.0; RENDER_PHASES.len()];
        phases[RENDER_PHASES.iter().position(|p| *p == "acquire").expect("phase")] = 1.0;
        phases[RENDER_PHASES.iter().position(|p| *p == "submit").expect("phase")] = 2.0;
        rec.record_render(&RenderStats {
            frame_index: 41,
            render_started: Some(t0 + Duration::from_millis(1)),
            submit_instant: Some(t0 + Duration::from_millis(10)),
            cpu_phases: phases,
            ..Default::default()
        });
        let mut spans = GpuSpans {
            total_ms: 3.5,
            ..Default::default()
        };
        spans.spans[0] = aurora_render::GpuSpan {
            element: 3,
            start_ms: 2.0,
            dur_ms: 1.5,
        };
        spans.len = 1;
        rec.record_gpu(
            &RenderStats {
                gpu_samples: [(41, spans), Default::default(), Default::default()],
                gpu_samples_len: 1,
                ..Default::default()
            },
            t0 + Duration::from_millis(80),
        );
        let json = rec.to_json();
        // submission (10 ms) + the span's GPU-relative start (2 ms)
        assert!(
            json.contains("\"name\":\"objects\",\"cat\":\"gpu\",\"ph\":\"X\",\"ts\":12000,\"dur\":1500"),
            "anchored at the submission: {json}"
        );
        assert!(
            !json.contains("\"ts\":6000,\"dur\":1500"),
            "not the render-start submit offset fallback: {json}"
        );
        let live = rec.live_data(20_000).expect("recording").lay();
        let span = live
            .events
            .iter()
            .find(|event| event.lane == 3 && event.frame == 41)
            .expect("live GPU span");
        assert_eq!((span.start_us, span.dur_us), (12_000, 1_500));
    }

    #[test]
    fn aged_out_dedupe_keys_stay_gone_for_delayed_repeats() {
        // pruning ages keys out from the front as their samples
        // leave; a delayed repeat of an aged-out packet is then
        // rejected by the front guard instead of recording twice,
        // while the retained front's own key stays deduplicated
        let t0 = Instant::now();
        let mut rec = Recorder::default();
        let (laps, cycles) = frame(1.0, 0.0);
        rec.record_main(t0, &laps, &cycles, &Parts::default(), FrameCounts::default(), Vec::new());
        let acquire = RENDER_PHASES.iter().position(|p| *p == "acquire").expect("phase");
        let mut phases = [0.0; RENDER_PHASES.len()];
        phases[acquire] = 1.0;
        let packet = |index: u64, at: Duration| RenderStats {
            frame_index: index,
            render_started: Some(t0 + at),
            cpu_phases: phases,
            ..Default::default()
        };
        rec.record_render(&packet(1, Duration::from_secs(1)));
        rec.record_render(&packet(2, Duration::from_secs(2)));
        rec.record_render(&packet(3, Duration::from_secs(30)));
        // the 22 s frame prunes packet 1 (cutoff 2 s) but keeps 2
        rec.record_main(
            t0 + Duration::from_secs(22),
            &laps,
            &cycles,
            &Parts::default(),
            FrameCounts::default(),
            Vec::new(),
        );
        assert!(!rec.seen_renders.contains(&(0, 1)), "aged out with its sample");
        assert!(rec.seen_renders.contains(&(0, 2)), "the retained front stays deduplicated");
        let kept = rec.renders.len();
        rec.record_render(&packet(1, Duration::from_secs(1)));
        assert_eq!(rec.renders.len(), kept, "the delayed repeat is not recorded twice");
        rec.record_render(&packet(2, Duration::from_secs(2)));
        assert_eq!(rec.renders.len(), kept, "a retained packet still deduplicates");
        rec.record_render(&packet(4, Duration::from_secs(23)));
        assert_eq!(rec.renders.len(), kept + 1, "the next packet records normally");
    }

    #[test]
    fn journal_replay_is_laid_before_acquire_not_inside_resources() {
        // `resources` totals 10 ms, of which 4 ms is the journal
        // replay that ran before this packet's acquire step: the
        // timeline lays the replay first (shifting the start back
        // by it), then acquire, then the rest of `resources`
        let t0 = Instant::now();
        let mut rec = Recorder::default();
        let (laps, cycles) = frame(1.0, 0.0);
        rec.record_main(t0, &laps, &cycles, &Parts::default(), FrameCounts::default(), Vec::new());
        let mut phases = [0.0; RENDER_PHASES.len()];
        phases[RENDER_PHASES.iter().position(|p| *p == "acquire").expect("phase")] = 1.0;
        phases[RENDER_PHASES.iter().position(|p| *p == "resources").expect("phase")] = 10.0;
        rec.record_render(&RenderStats {
            frame_index: 41,
            render_started: Some(t0 + Duration::from_millis(20)),
            cpu_phases: phases,
            writes_ms: 4.0,
            ..Default::default()
        });
        let json = rec.to_json();
        let replay = "\"name\":\"resources\",\"cat\":\"render\",\"ph\":\"X\",\"ts\":16000,\"dur\":4000";
        let acquire = "\"name\":\"acquire\",\"cat\":\"render\",\"ph\":\"X\",\"ts\":20000,\"dur\":1000";
        let rest = "\"name\":\"resources\",\"cat\":\"render\",\"ph\":\"X\",\"ts\":21000,\"dur\":6000";
        for slice in [replay, acquire, rest] {
            assert!(json.contains(slice), "missing {slice}: {json}");
        }
        let (r, a, t) = (
            json.find(replay).expect("replay"),
            json.find(acquire).expect("acquire"),
            json.find(rest).expect("rest"),
        );
        assert!(r < a && a < t, "chronological order: {json}");
    }

    #[test]
    fn journal_replay_keeps_its_actual_start_the_setup_gap_and_its_children() {
        // the replay ran 16-20 ms, presentation setup took the next
        // 10 ms, then acquire at 30 ms: the replay slice starts at
        // its actual instant (not derived back from acquire, which
        // would put it at 26 ms), the gap is preserved before
        // acquire, and the resource children stay with their own
        // intervals: buffer/texture and the replay's remainder of
        // the rest (2 ms) inside the replay slice, the later work's
        // rest (6 ms) inside the later `resources` slice, so the
        // exported rest totals its full 8 ms
        let t0 = Instant::now();
        let mut rec = Recorder::default();
        let (laps, cycles) = frame(1.0, 0.0);
        rec.record_main(t0, &laps, &cycles, &Parts::default(), FrameCounts::default(), Vec::new());
        let mut phases = [0.0; RENDER_PHASES.len()];
        let mut set = |step: &str, ms: f32| {
            phases[RENDER_PHASES.iter().position(|p| *p == step).expect("phase")] = ms;
        };
        set("acquire", 1.0);
        set("resources", 10.0);
        set("resources_buffer", 1.0);
        set("resources_texture", 1.0);
        set("resources_rest", 8.0);
        rec.record_render(&RenderStats {
            frame_index: 41,
            render_started: Some(t0 + Duration::from_millis(30)),
            cpu_phases: phases,
            writes_ms: 4.0,
            writes_started: Some(t0 + Duration::from_millis(16)),
            ..Default::default()
        });
        assert_eq!(render_end_us(rec.renders.back().expect("replay packet")), 37_000);
        let live = rec.live_data(20_000).expect("recording").lay();
        let resource_rest: Vec<_> = live
            .events
            .iter()
            .filter(|ev| ev.lane == 2 && ev.name == "resources_rest")
            .map(|ev| (ev.start_us, ev.dur_us))
            .collect();
        assert_eq!(resource_rest, [(18_000, 2_000), (31_000, 6_000)]);
        let json = rec.to_json();
        for slice in [
            "\"name\":\"resources\",\"cat\":\"render\",\"ph\":\"X\",\"ts\":16000,\"dur\":4000",
            "\"name\":\"setup\",\"cat\":\"render\",\"ph\":\"X\",\"ts\":20000,\"dur\":10000",
            "\"name\":\"acquire\",\"cat\":\"render\",\"ph\":\"X\",\"ts\":30000,\"dur\":1000",
            "\"name\":\"resources\",\"cat\":\"render\",\"ph\":\"X\",\"ts\":31000,\"dur\":6000",
            "\"name\":\"resources_buffer\",\"cat\":\"render\",\"ph\":\"X\",\"ts\":16000,\"dur\":1000",
            "\"name\":\"resources_texture\",\"cat\":\"render\",\"ph\":\"X\",\"ts\":17000,\"dur\":1000",
            "\"name\":\"resources_rest\",\"cat\":\"render\",\"ph\":\"X\",\"ts\":18000,\"dur\":2000",
            "\"name\":\"resources_rest\",\"cat\":\"render\",\"ph\":\"X\",\"ts\":31000,\"dur\":6000",
        ] {
            assert!(json.contains(slice), "missing {slice}: {json}");
        }
    }

    #[test]
    fn a_replay_begun_before_the_epoch_keeps_acquire_at_its_actual_place() {
        // recording starts during presentation setup: the epoch is
        // at 10 ms, the replay ran 0-1 ms (before it) and acquire
        // is at 15 ms (5 ms after it). The replay slice begins at
        // the origin with the prefix trimmed, so acquire exports
        // at its actual 5 ms, not 15 ms
        let t0 = Instant::now();
        let mut rec = Recorder::default();
        let (laps, cycles) = frame(1.0, 0.0);
        rec.record_main(
            t0 + Duration::from_millis(10),
            &laps,
            &cycles,
            &Parts::default(),
            FrameCounts::default(),
            Vec::new(),
        );
        let mut phases = [0.0; RENDER_PHASES.len()];
        phases[RENDER_PHASES.iter().position(|p| *p == "acquire").expect("phase")] = 1.0;
        phases[RENDER_PHASES.iter().position(|p| *p == "resources").expect("phase")] = 1.0;
        rec.record_render(&RenderStats {
            frame_index: 41,
            render_started: Some(t0 + Duration::from_millis(15)),
            cpu_phases: phases,
            writes_ms: 1.0,
            writes_started: Some(t0),
            ..Default::default()
        });
        let json = rec.to_json();
        for slice in [
            "\"name\":\"resources\",\"cat\":\"render\",\"ph\":\"X\",\"ts\":0,\"dur\":1000",
            "\"name\":\"setup\",\"cat\":\"render\",\"ph\":\"X\",\"ts\":1000,\"dur\":4000",
            "\"name\":\"acquire\",\"cat\":\"render\",\"ph\":\"X\",\"ts\":5000,\"dur\":1000",
        ] {
            assert!(json.contains(slice), "missing {slice}: {json}");
        }
    }

    #[test]
    fn a_replay_overlapping_the_epoch_is_clipped_to_it() {
        // recording starts 5 ms into the replay: the epoch is at
        // 5 ms, the replay ran 0-8 ms (buffer 0-4, texture 4-7,
        // rest 7-8) and acquire is at 10 ms (5 ms after the
        // origin). The replay slice keeps only its 5-8 ms part
        // (3 ms), its children keep the part after the origin
        // (texture 5-7 ms, rest 7-8 ms), the 2 ms setup gap follows
        // and acquire exports at its actual 5 ms, not 8 ms
        let t0 = Instant::now();
        let mut rec = Recorder::default();
        let (laps, cycles) = frame(1.0, 0.0);
        rec.record_main(
            t0 + Duration::from_millis(5),
            &laps,
            &cycles,
            &Parts::default(),
            FrameCounts::default(),
            Vec::new(),
        );
        let mut phases = [0.0; RENDER_PHASES.len()];
        let mut set = |step: &str, ms: f32| {
            phases[RENDER_PHASES.iter().position(|p| *p == step).expect("phase")] = ms;
        };
        set("acquire", 1.0);
        set("resources", 14.0);
        set("resources_buffer", 4.0);
        set("resources_texture", 3.0);
        set("resources_rest", 7.0);
        rec.record_render(&RenderStats {
            frame_index: 41,
            render_started: Some(t0 + Duration::from_millis(10)),
            cpu_phases: phases,
            writes_ms: 8.0,
            writes_started: Some(t0),
            ..Default::default()
        });
        let json = rec.to_json();
        for slice in [
            "\"name\":\"resources\",\"cat\":\"render\",\"ph\":\"X\",\"ts\":0,\"dur\":3000",
            "\"name\":\"setup\",\"cat\":\"render\",\"ph\":\"X\",\"ts\":3000,\"dur\":2000",
            "\"name\":\"acquire\",\"cat\":\"render\",\"ph\":\"X\",\"ts\":5000,\"dur\":1000",
            "\"name\":\"resources\",\"cat\":\"render\",\"ph\":\"X\",\"ts\":6000,\"dur\":6000",
            "\"name\":\"resources_texture\",\"cat\":\"render\",\"ph\":\"X\",\"ts\":0,\"dur\":2000",
            "\"name\":\"resources_rest\",\"cat\":\"render\",\"ph\":\"X\",\"ts\":2000,\"dur\":1000",
            "\"name\":\"resources_rest\",\"cat\":\"render\",\"ph\":\"X\",\"ts\":6000,\"dur\":6000",
        ] {
            assert!(json.contains(slice), "missing {slice}: {json}");
        }
        assert!(!json.contains("resources_buffer"), "buffer before the origin is dropped: {json}");
    }

    #[test]
    fn a_replay_ended_before_the_epoch_is_omitted_with_its_setup_gap_kept() {
        // recording starts at 9 ms, after the replay ran 0-8 ms and
        // acquire is at 10 ms (1 ms after the origin): the replay is
        // omitted with its children, and the remaining setup gap keeps
        // acquire at its actual 1 ms, not the replay's full 8 ms
        let t0 = Instant::now();
        let mut rec = Recorder::default();
        let (laps, cycles) = frame(1.0, 0.0);
        rec.record_main(
            t0 + Duration::from_millis(9),
            &laps,
            &cycles,
            &Parts::default(),
            FrameCounts::default(),
            Vec::new(),
        );
        let mut phases = [0.0; RENDER_PHASES.len()];
        let mut set = |step: &str, ms: f32| {
            phases[RENDER_PHASES.iter().position(|p| *p == step).expect("phase")] = ms;
        };
        set("acquire", 1.0);
        set("resources", 8.0);
        set("resources_buffer", 2.0);
        set("resources_texture", 1.0);
        set("resources_rest", 5.0);
        rec.record_render(&RenderStats {
            frame_index: 41,
            render_started: Some(t0 + Duration::from_millis(10)),
            cpu_phases: phases,
            writes_ms: 8.0,
            writes_started: Some(t0),
            ..Default::default()
        });
        let json = rec.to_json();
        for slice in [
            "\"name\":\"setup\",\"cat\":\"render\",\"ph\":\"X\",\"ts\":0,\"dur\":1000",
            "\"name\":\"acquire\",\"cat\":\"render\",\"ph\":\"X\",\"ts\":1000,\"dur\":1000",
        ] {
            assert!(json.contains(slice), "missing {slice}: {json}");
        }
        for omitted in [
            "\"name\":\"resources\"",
            "\"name\":\"resources_buffer\"",
            "\"name\":\"resources_texture\"",
            "\"name\":\"resources_rest\"",
        ] {
            assert!(!json.contains(omitted), "{omitted} before the origin must be omitted: {json}");
        }
    }

    #[test]
    fn frame_generation_marks_keep_later_render_phases_in_place() {
        // the FG marks are not render phases, but their measured time
        // still sits between the phases that follow them: post 1 ms,
        // fg hudless 2, egui 2, fg 3, finish 1, submit 1, fg hand over
        // 2, fg present 1, fg acquire 1, present 1
        let t0 = Instant::now();
        let mut rec = Recorder::default();
        let (laps, cycles) = frame(1.0, 0.0);
        rec.record_main(t0, &laps, &cycles, &Parts::default(), FrameCounts::default(), Vec::new());
        let mut phases = [0.0; RENDER_PHASES.len()];
        let mut set = |step: &str, ms: f32| {
            phases[RENDER_PHASES.iter().position(|p| *p == step).expect("phase")] = ms;
        };
        set("acquire", 1.0);
        set("post", 1.0);
        set("egui", 2.0);
        set("finish", 1.0);
        set("submit", 1.0);
        set("present", 1.0);
        rec.record_render(&RenderStats {
            frame_index: 41,
            render_started: Some(t0),
            cpu_phases: phases,
            cpu_fg: [2.0, 3.0, 2.0, 1.0, 1.0],
            ..Default::default()
        });
        let json = rec.to_json();
        for slice in [
            "\"name\":\"post\",\"cat\":\"render\",\"ph\":\"X\",\"ts\":1000,\"dur\":1000",
            "\"name\":\"fg hudless\",\"cat\":\"render\",\"ph\":\"X\",\"ts\":2000,\"dur\":2000",
            "\"name\":\"egui\",\"cat\":\"render\",\"ph\":\"X\",\"ts\":4000,\"dur\":2000",
            "\"name\":\"fg\",\"cat\":\"render\",\"ph\":\"X\",\"ts\":6000,\"dur\":3000",
            "\"name\":\"finish\",\"cat\":\"render\",\"ph\":\"X\",\"ts\":9000,\"dur\":1000",
            "\"name\":\"submit\",\"cat\":\"render\",\"ph\":\"X\",\"ts\":10000,\"dur\":1000",
            "\"name\":\"fg hand over\",\"cat\":\"render\",\"ph\":\"X\",\"ts\":11000,\"dur\":2000",
            "\"name\":\"fg present\",\"cat\":\"render\",\"ph\":\"X\",\"ts\":13000,\"dur\":1000",
            "\"name\":\"fg acquire\",\"cat\":\"render\",\"ph\":\"X\",\"ts\":14000,\"dur\":1000",
            "\"name\":\"present\",\"cat\":\"render\",\"ph\":\"X\",\"ts\":15000,\"dur\":1000",
        ] {
            assert!(json.contains(slice), "missing {slice}: {json}");
        }
    }

    #[test]
    fn each_compile_batch_gets_its_own_lanes() {
        assert_eq!(compile_lane_name(compile_tid(0)), "compile 0");
        assert_eq!(compile_lane_name(compile_tid(1)), "compile 1");
        assert_eq!(compile_lane_name(compile_tid(u32::MAX)), "compile main");
        // a second batch's worker 0 and making-thread fallback never
        // share the first batch's lanes
        assert_eq!(compile_lane_name(compile_tid(16)), "compile 1.0");
        assert_eq!(compile_lane_name(compile_tid(16 + 12)), "compile main 1");
        assert_ne!(compile_tid(0), compile_tid(16));
        assert_ne!(compile_tid(12), compile_tid(16 + 12));
        // direct makes keep their own lane range
        assert_eq!(compile_lane_name(compile_tid(1_000_000)), "compile direct 1");
        assert_ne!(compile_tid(1_000_000), compile_tid(0));
    }

    #[test]
    fn page_fault_rate_spans_failed_probes() {
        // readings 100, unavailable, 150 at 250 ms intervals: the
        // rate over the two successful readings' own span is
        // 100/s, not the 200/s a single-interval division reports
        let t0 = Instant::now();
        assert_eq!(faults_per_sec((100, t0), 150, t0 + Duration::from_millis(500)), 100.0);
        assert_eq!(faults_per_sec((100, t0), 110, t0 + Duration::from_millis(250)), 40.0);
    }

    #[test]
    fn scalars_survive_until_their_render_sample_ages_out() {
        // a packet's scalars are recorded at its build (before the
        // cutoff) while its render starts after it: pruning must
        // keep the scalars with their retained render sample, and
        // drop them with it, not expire them on recording time
        let t0 = Instant::now();
        let mut rec = Recorder::default();
        let (laps, cycles) = frame(1.0, 0.0);
        rec.record_main(t0, &laps, &cycles, &Parts::default(), FrameCounts::default(), Vec::new());
        rec.record_scalars(
            &RenderStats {
                packet_generation: 0,
                packet_index: 41,
                packet_ms: 3.0,
                ..Default::default()
            },
            t0 + Duration::from_millis(1),
        );
        let mut phases = [0.0; RENDER_PHASES.len()];
        phases[RENDER_PHASES.iter().position(|p| *p == "acquire").expect("phase")] = 1.0;
        rec.record_render(&RenderStats {
            frame_index: 41,
            render_started: Some(t0 + Duration::from_secs(30)),
            cpu_phases: phases,
            ..Default::default()
        });
        rec.record_main(
            t0 + Duration::from_secs(25),
            &laps,
            &cycles,
            &Parts::default(),
            FrameCounts::default(),
            Vec::new(),
        );
        assert!(rec.scalars.contains_key(&(0, 41)), "kept with its retained render sample");
        let json = rec.to_json();
        assert!(json.contains("\"packet_ms\":3.000"), "{json}");
        rec.record_main(
            t0 + Duration::from_secs(55),
            &laps,
            &cycles,
            &Parts::default(),
            FrameCounts::default(),
            Vec::new(),
        );
        assert!(!rec.scalars.contains_key(&(0, 41)), "dropped with its render sample");
    }

    #[test]
    fn a_frame_generation_change_mid_recording_marks_the_header_mixed() {
        let t0 = Instant::now();
        let mut rec = Recorder::default();
        rec.set_header("Test GPU", true);
        let (laps, cycles) = frame(1.0, 0.0);
        rec.record_main(t0, &laps, &cycles, &Parts::default(), FrameCounts::default(), Vec::new());
        rec.set_header("Test GPU", false);
        let json = rec.to_json();
        assert!(json.contains("\"frame_generation\":\"mixed\""), "{json}");
    }

    #[test]
    fn input_delay_rides_the_packet_it_was_measured_on() {
        // threaded mode: the renderer sets the input delay on the
        // presented packet's own stats, so unlike the held main-side
        // scalars it is not shifted to the next packet
        let t0 = Instant::now();
        let mut rec = Recorder::default();
        let acquire = RENDER_PHASES.iter().position(|p| *p == "acquire").expect("phase");
        let mut phases = [0.0; RENDER_PHASES.len()];
        phases[acquire] = 1.0;
        for (index, input_ms) in [(4u64, 1.0f32), (5u64, 9.0f32)] {
            let stats = RenderStats {
                frame_index: index,
                render_started: Some(t0 + Duration::from_millis(index)),
                cpu_phases: phases,
                render_thread: true,
                input_ms: Some(input_ms),
                ..Default::default()
            };
            rec.record_render(&stats);
        }
        let json = rec.to_json();
        assert!(json.contains("\"input_ms\":1.000"), "{json}");
        assert!(json.contains("\"input_ms\":9.000"), "{json}");
    }

    #[test]
    fn threaded_scalars_ride_the_packet_they_measure() {
        // the merged stats of a submission name the packet they
        // measure building (packet_generation/packet_index): their
        // scalars join that packet's sample by key, in any arrival
        // order, and never a neighbour's
        let t0 = Instant::now();
        let mut rec = Recorder::default();
        let acquire = RENDER_PHASES.iter().position(|p| *p == "acquire").expect("phase");
        let mut phases = [0.0; RENDER_PHASES.len()];
        phases[acquire] = 1.0;
        let backend = |index: u64| RenderStats {
            frame_index: index,
            generation: 1,
            render_started: Some(t0 + Duration::from_millis(index)),
            cpu_phases: phases,
            render_thread: true,
            ..Default::default()
        };
        let built = |index: u64, packet_ms: f32| RenderStats {
            packet_generation: 1,
            packet_index: index,
            packet_ms,
            ..Default::default()
        };
        // packet 1's sample arrives before any scalars were recorded
        // (recording started mid-session); packet 2's scalars are
        // recorded before its sample
        rec.record_render(&backend(1));
        rec.record_scalars(&built(2, 3.0), t0);
        rec.record_scalars(&built(3, 4.0), t0);
        rec.record_render(&backend(2));
        let json = rec.to_json();
        assert!(json.contains("\"packet_ms\":0.000"), "packet 1 has no scalars: {json}");
        assert_eq!(
            json.matches("\"packet_ms\":3.000").count(),
            1,
            "packet 2 carries packet 2's scalars: {json}"
        );
        assert!(
            !json.contains("\"packet_ms\":4.000"),
            "packet 3's scalars have no sample here: {json}"
        );
    }

    #[test]
    fn generations_keep_same_index_packets_apart() {
        // a recreated renderer restarts its index at 0: packets of
        // both generations are kept and laid out, not deduped away
        let t0 = Instant::now();
        let mut rec = Recorder::default();
        let acquire = RENDER_PHASES.iter().position(|p| *p == "acquire").expect("phase");
        let mut phases = [0.0; RENDER_PHASES.len()];
        phases[acquire] = 1.0;
        for generation in [1u64, 2] {
            rec.record_render(&RenderStats {
                frame_index: 5,
                generation,
                render_started: Some(t0 + Duration::from_millis(u64::from(generation == 2))),
                cpu_phases: phases,
                render_thread: true,
                ..Default::default()
            });
        }
        let json = rec.to_json();
        assert_eq!(json.matches("\"name\":\"acquire\"").count(), 2, "{json}");
    }

    #[test]
    fn the_window_length_is_a_setting() {
        let t0 = Instant::now();
        let mut rec = Recorder::default();
        rec.set_window(5);
        let (laps, cycles) = frame(1.0, 0.0);
        rec.record_main(t0, &laps, &cycles, &Parts::default(), FrameCounts::default(), Vec::new());
        rec.record_main(
            t0 + Duration::from_secs(6),
            &laps,
            &cycles,
            &Parts::default(),
            FrameCounts::default(),
            Vec::new(),
        );
        assert_eq!(rec.frame_count(), 1);
    }
}

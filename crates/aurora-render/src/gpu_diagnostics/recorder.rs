//! The pass markers of each loss, read on a thread of their own, and the
//! first loss's fault report, on another.
use super::after_loss::{self, Remember};
use super::model::{LaterLoss, MarkerStatus, PASSES, Report, pass_at_loss};
use super::vulkan;
use std::cell::RefCell;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

/// Where a report goes: its public part and the private text
/// (crash/mod.rs writes them into the session's folder). Called when a
/// device opens and from the threads that read a loss, never from wgpu's
/// loss callback.
type Sink = dyn Fn(&Report, &[u8]) + Send + Sync;
static SINK: OnceLock<Box<Sink>> = OnceLock::new();

/// The report of the first loss of the process: a recovery's later losses
/// do not replace it.
static FIRST_LOSS: OnceLock<Mutex<Report>> = OnceLock::new();

/// The pass markers of a loss after it ([`LaterLoss::replaces`] says which).
static LATER_LOSS: Mutex<Option<LaterLoss>> = Mutex::new(None);

/// The devices of the process lost so far.
static LOSSES: AtomicU32 = AtomicU32::new(0);

/// Where the crash reporter keeps what follows the first loss's report.
/// Called from the reader thread alone.
type LossSink = dyn Fn(LossNote) + Send + Sync;
static LOSS_SINK: OnceLock<Box<LossSink>> = OnceLock::new();

/// What a loss leaves for the crash reporter besides the first one's report.
pub enum LossNote {
    /// [`later_loss`] changed.
    Later,
    Remember(Remember),
}

/// Set once, by the crash reporter, before any device opens.
pub fn set_loss_sink(sink: impl Fn(LossNote) + Send + Sync + 'static) {
    let _ = LOSS_SINK.set(Box::new(sink));
}

fn note(loss: LossNote) {
    if let Some(sink) = LOSS_SINK.get() {
        sink(loss);
    }
}

/// The pass markers of the later loss on record, as they stand.
pub fn later_loss() -> Option<LaterLoss> {
    LATER_LOSS.lock().ok().and_then(|later| *later)
}

/// Set once, by the crash reporter, before any device opens.
pub fn set_sink(sink: impl Fn(&Report, &[u8]) + Send + Sync + 'static) {
    let _ = SINK.set(Box::new(sink));
}

/// The first loss's report as it stands (pending while it is read).
pub fn first_loss() -> Option<Report> {
    FIRST_LOSS.get()?.try_lock().ok().map(|report| report.clone())
}

/// One per device: what it was opened with, and the means to read its
/// fault report and pass markers after a loss.
pub(crate) struct Recorder {
    at_start: Report,
    native: Option<vulkan::Native>,
    markers: Option<vulkan::Markers>,
    /// Asks Vulkan about a loss where neither of them can.
    probe: Option<vulkan::Probe>,
    /// The markers turned themselves on (after_loss.rs).
    by_itself: bool,
    /// This device's loss was taken: it is seen more than once.
    lost: AtomicBool,
    /// The newest frame number given to the markers (none can be higher);
    /// counted here, one renderer writing them.
    sent: AtomicU32,
}

// `DeviceLost` holds the recorder and crosses `catch_unwind` (its guarded
// drops and uploads): a panic there leaves nothing of the recorder half
// changed, its report being set once and read behind a mutex.
impl std::panic::RefUnwindSafe for Recorder {}
impl std::panic::UnwindSafe for Recorder {}

impl std::fmt::Debug for Recorder {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GpuFaultRecorder")
            .field("at_start", &self.at_start)
            .finish_non_exhaustive()
    }
}

impl Recorder {
    /// For `device`, opened with `plan`. The device's own extension list
    /// says whether it really has the fault report, whichever way it
    /// opened.
    pub(crate) fn new(device: &wgpu::Device, plan: &vulkan::Plan) -> Arc<Self> {
        let native = vulkan::Native::new(device);
        let markers = plan.markers_asked.then(|| vulkan::Markers::new(device)).flatten();
        let mut at_start = Report::at_start(plan.offered, vulkan::opened_with(device));
        if native.is_none() {
            // opened with it, its fence not made: said so, not "not asked for"
            at_start = at_start.unreadable();
        }
        at_start.markers = match (plan.markers_asked, plan.markers_offered, markers.is_some()) {
            (false, ..) => MarkerStatus::Off,
            (true, false, _) => MarkerStatus::NotOffered,
            (true, true, false) => MarkerStatus::NotOnDevice,
            (true, true, true) => MarkerStatus::Running,
        };
        log::info!("Driver fault report: {}", at_start.text());
        if let Some(markers) = at_start.pass_text() {
            let why = if plan.markers_by_itself {
                " (turned on after a GPU loss)"
            } else {
                ""
            };
            log::info!("GPU pass markers: {markers}{why}");
        }
        if first_loss().is_none()
            && let Some(sink) = SINK.get()
        {
            sink(&at_start, &[]);
        }
        // the thread is made now, not in the loss callback
        let _ = reader();
        let probe = (native.is_none() && markers.is_none())
            .then(|| vulkan::Probe::new(device))
            .flatten();
        Arc::new(Self {
            at_start,
            native,
            by_itself: plan.markers_by_itself && markers.is_some(),
            markers,
            probe,
            lost: AtomicBool::new(false),
            sent: AtomicU32::new(0),
        })
    }

    /// Vulkan itself has lost the device, asked through whichever fence
    /// the recorder holds (both are this device's). Once a loss: the pass
    /// row and the driver's report go by the same word, and the driver's
    /// report waits for no second probe.
    fn vulkan_lost(&self, wait: std::time::Duration) -> bool {
        match (&self.native, &self.markers) {
            (Some(native), _) => native.vulkan_lost(wait),
            (None, Some(markers)) => markers.device_lost(wait),
            (None, None) => self.probe.as_ref().is_some_and(|probe| probe.vulkan_lost(wait)),
        }
    }

    /// How long Vulkan may take to confirm a loss: long only where the
    /// device has something to read, the markers, or the driver's report
    /// at the `first` loss. The recovery opens the next device meanwhile.
    fn loss_wait(&self, first: bool) -> std::time::Duration {
        loss_wait(self.markers.is_some(), first && self.native.is_some())
    }

    /// The device writes the pass markers.
    pub(crate) fn has_markers(&self) -> bool {
        self.markers.is_some()
    }

    /// The markers of the next frame, `None` when they are off. Called by
    /// one renderer, once a frame.
    pub(crate) fn frame(self: &Arc<Self>) -> Option<FrameMarkers> {
        self.markers.as_ref()?;
        // 1 and up: 0 is the word of a pass no frame has finished (after
        // 2^32 frames, over two years at 60 fps, it starts again at 1)
        let previous = self.sent.load(Ordering::Relaxed);
        let number = previous.checked_add(1).unwrap_or(1);
        self.sent.store(number, Ordering::Relaxed);
        Some(FrameMarkers {
            recorder: self.clone(),
            number,
            done: RefCell::new(Vec::new()),
        })
    }

    /// The device is lost; `confirmed` unless the loss is simulated. The
    /// driver's report is read at the first loss of the process alone, the
    /// markers at each. Called from wgpu's loss callback too: it takes no
    /// lock that waits, calls neither Vulkan nor wgpu, and writes no file.
    pub(crate) fn lost(self: &Arc<Self>, confirmed: bool) {
        if self.lost.swap(true, Ordering::Relaxed) {
            return;
        }
        if confirmed && self.by_itself {
            after_loss::in_doubt();
        }
        let number = LOSSES.fetch_add(1, Ordering::Relaxed) + 1;
        let report = self.at_start.at_loss(confirmed);
        let first = FIRST_LOSS.set(Mutex::new(report.clone())).is_ok();
        if !first {
            keep_later(LATER_LOSS.try_lock().ok(), number, &report);
        }
        if let Some(reader) = reader() {
            let job = Job {
                recorder: self.clone(),
                confirmed,
                report,
                later: (!first).then_some(number),
            };
            if let Err(refused) = reader.try_send(job) {
                // the reader is stuck: the job may be the device's last
                // holder, which must not go in the device's own callback
                std::mem::forget(refused);
            }
        }
    }
}

/// A frame's markers: each splits the frame's encoder where it is written
/// (wgpu refuses its own commands and raw ones in one encoder), the parts
/// kept in order until the encoder is handed on (`take`).
pub(crate) struct FrameMarkers {
    recorder: Arc<Recorder>,
    number: u32,
    /// The parts recorded since the last `take`, in order.
    done: RefCell<Vec<wgpu::CommandEncoder>>,
}

impl FrameMarkers {
    /// `pass` (an index of model.rs `PASSES`) ends here: the commands
    /// recorded in `encoder` so far, then the marker; `encoder` is a new
    /// one after them.
    pub(crate) fn mark(&self, encoder: &mut wgpu::CommandEncoder, pass: usize) {
        let Some(markers) = &self.recorder.markers else {
            return;
        };
        let mut marker = markers.encoder(vulkan::MARKER_LABEL);
        markers.record(&mut marker, pass, self.number);
        // named for the pass it follows, so the layer's messages and a
        // capture name the frame's work, not the marker
        let after = PASSES.get(pass).map_or("?", |(token, _)| token);
        let before = std::mem::replace(encoder, markers.encoder(&format!("frame after {after}")));
        self.done.borrow_mut().extend([before, marker]);
    }

    /// The parts before `tail` and `tail`, in order, to finish and submit
    /// in its place.
    pub(crate) fn take(&self, tail: wgpu::CommandEncoder) -> Vec<wgpu::CommandEncoder> {
        let mut parts = self.done.take();
        parts.push(tail);
        parts
    }

    /// The frame is submitted: the recorder, and with it the markers'
    /// buffer, is kept until the GPU is through it (a quit or a renderer
    /// made again can drop every other holder sooner).
    pub(crate) fn submitted(self, queue: &wgpu::Queue) {
        let recorder = self.recorder;
        queue.on_submitted_work_done(move || drop(recorder));
    }
}

fn loss_wait(markers: bool, report: bool) -> std::time::Duration {
    if markers || report {
        vulkan::LOSS_PROBE_WAIT
    } else {
        vulkan::LOSS_PROBE_SHORT
    }
}

struct Job {
    recorder: Arc<Recorder>,
    confirmed: bool,
    report: Report,
    /// Which loss of the process it is, `None` for the first.
    later: Option<u32>,
}

/// Puts loss `number` on record, where it takes the place of the one held.
fn keep_later(held: Option<std::sync::MutexGuard<'_, Option<LaterLoss>>>, number: u32, report: &Report) {
    if let Some(mut held) = held
        && let Some(later) = LaterLoss::of(number, report)
        && later.replaces(held.as_ref())
    {
        *held = Some(later);
    }
}

/// The losses that can wait for the reader: more than the recovery lets a
/// session have in a few minutes (the third closes the viewer).
const JOBS: usize = 4;

/// The thread that reads the losses, made with the first device and never
/// joined. The driver's own report is not asked for on it ([`apart`]).
fn reader() -> Option<&'static std::sync::mpsc::SyncSender<Job>> {
    static READER: OnceLock<Option<std::sync::mpsc::SyncSender<Job>>> = OnceLock::new();
    READER
        .get_or_init(|| {
            let (send, receive) = std::sync::mpsc::sync_channel::<Job>(JOBS);
            std::thread::Builder::new()
                .name("gpu-fault-report".into())
                .spawn(move || {
                    while let Ok(job) = receive.recv() {
                        read(job, driver_report);
                    }
                })
                .map_err(|e| log::warn!("Driver fault report and GPU pass markers: no thread to read a loss ({e})"))
                .ok()
                .map(|_| send)
        })
        .as_ref()
}

/// Reads a loss; `driver_report` at the first one alone, [`apart`].
fn read(job: Job, driver_report: impl FnOnce(&Recorder, Option<bool>, &mut Report, &mut Vec<u8>) + Send + 'static) {
    let mut report = job.report;
    // wgpu calls a device lost for errors of its own too, the GPU still
    // running then: Vulkan's word settles it, asked once for both rows
    let lost = job.confirmed && job.recorder.vulkan_lost(job.recorder.loss_wait(job.later.is_none()));
    // where the GPU stopped: the markers' memory alone is read
    let sent = job.recorder.sent.load(Ordering::Relaxed);
    let markers = job.recorder.markers.as_ref().filter(|_| lost);
    let stopped = markers.map(|markers| pass_at_loss(&markers.words(), sent));
    let named = stopped.is_some_and(|(markers, _)| markers.read());
    // before anything that can wait: the recovery opens the next device
    // meanwhile, and asks whether to record on it
    let by_itself = job.recorder.by_itself;
    let mut remember = job.confirmed.then(|| after_loss::checked(lost, by_itself, named)).flatten();
    if remember == Some(Remember::Nothing) {
        if named {
            log::info!("GPU pass markers: off again, this loss was recorded with them");
        } else if lost {
            log::info!("GPU pass markers: off again, a second loss named no pass");
        } else {
            log::warn!("GPU pass markers: off from now on, the device was lost without Vulkan losing it");
        }
    } else if let Some(loss) = remember.take() {
        if loss == Remember::Missed {
            log::info!("GPU pass markers: on for one more loss, this one named no pass");
        }
        note(LossNote::Remember(loss));
    }
    // the markers first, and saved before the driver's report is asked for
    if job.confirmed && job.recorder.markers.is_some() {
        (report.markers, report.pass) = stopped.unwrap_or((MarkerStatus::Unconfirmed, 0));
        if let Some(pass) = report.pass_text() {
            match job.later {
                None => log::info!("GPU pass at the first loss: {pass}"),
                Some(number) => log::info!("GPU pass at loss {number}: {pass}"),
            }
        }
        if job.later.is_none() {
            publish(&report, &[]);
        }
    }
    if let Some(number) = job.later {
        keep_later(LATER_LOSS.lock().ok(), number, &report);
        note(LossNote::Later);
    }
    // the next starts stop recording only once this loss's row is written
    if let Some(nothing) = remember {
        note(LossNote::Remember(nothing));
    }
    if job.later.is_some() {
        drop_recorder(job.recorder, job.confirmed);
        return;
    }
    apart(move || {
        let mut private = Vec::new();
        driver_report(&job.recorder, job.confirmed.then_some(lost), &mut report, &mut private);
        log::info!("Driver fault report after the loss: {}", report.text());
        publish(&report, &private);
        drop_recorder(job.recorder, job.confirmed);
    });
}

/// `lost` is Vulkan's word on the loss, `None` for a simulated one.
fn driver_report(recorder: &Recorder, lost: Option<bool>, report: &mut Report, private: &mut Vec<u8>) {
    if let (Some(native), Some(lost)) = (&recorder.native, lost) {
        native.collect(lost, report, private);
    }
}

/// Runs `work` on a thread of its own, never joined: a driver stuck in it
/// leaves its own row pending and keeps its own device alive, and the
/// reader goes on to the later losses. Here where no thread can be made.
fn apart(work: impl FnOnce() + Send + 'static) {
    fn run(work: &Mutex<Option<impl FnOnce()>>) {
        let work = work.lock().ok().and_then(|mut work| work.take());
        if let Some(work) = work {
            work();
        }
    }
    let work = Arc::new(Mutex::new(Some(work)));
    let there = work.clone();
    let thread = std::thread::Builder::new().name("gpu-driver-report".into());
    if let Err(e) = thread.spawn(move || run(&there)) {
        log::warn!("Driver fault report: no thread of its own to read it ({e})");
        run(&work);
    }
}

/// The lost device's last holder may be a job of the threads here, once the
/// renderer is gone: dropped as a lost backend is (device_lost.rs, #3915).
fn drop_recorder(recorder: Arc<Recorder>, confirmed: bool) {
    let read = confirmed && (recorder.native.is_some() || recorder.markers.is_some() || recorder.probe.is_some());
    crate::device_lost::drop_guarded(read, move || drop(recorder));
}

/// Keeps `report` as the first loss's and hands it, with the driver's
/// addresses and texts (`private`), to the crash report.
fn publish(report: &Report, private: &[u8]) {
    if let Some(first) = FIRST_LOSS.get()
        && let Ok(mut first) = first.lock()
    {
        *first = report.clone();
    }
    if let Some(sink) = SINK.get() {
        sink(report, private);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A device that records, with no Vulkan behind it: its loss can only
    /// be a simulated one.
    fn recorder() -> Arc<Recorder> {
        let mut at_start = Report::at_start(false, false);
        at_start.markers = MarkerStatus::Running;
        Arc::new(Recorder {
            at_start,
            native: None,
            markers: None,
            probe: None,
            by_itself: true,
            lost: AtomicBool::new(false),
            sent: AtomicU32::new(0),
        })
    }

    #[test]
    fn a_lost_device_with_nothing_to_read_is_let_go_soon() {
        assert!(loss_wait(false, false) <= std::time::Duration::from_millis(100));
        assert!(loss_wait(true, false) >= std::time::Duration::from_secs(1));
        assert!(loss_wait(false, true) >= std::time::Duration::from_secs(1));
    }

    /// A driver can stay in the call for its report for ever: the reader is
    /// back for the later losses meanwhile.
    #[test]
    fn a_driver_stuck_in_its_report_does_not_keep_the_reader() {
        let (go, wait) = std::sync::mpsc::channel::<()>();
        let (done, seen) = std::sync::mpsc::channel();
        let recorder = recorder();
        let job = Job {
            report: recorder.at_start.at_loss(false),
            recorder,
            // simulated: what the losses say is the process's
            confirmed: false,
            later: None,
        };
        let limit = std::time::Duration::from_secs(20);
        read(job, move |_, _, _, _| {
            let _ = wait.recv_timeout(limit);
            let _ = done.send(());
        });
        assert!(seen.try_recv().is_err(), "the reader waited for the driver");
        go.send(()).unwrap();
        assert_eq!(seen.recv_timeout(limit), Ok(()));
    }

    /// The only test that loses a recorder's device: the counts, the
    /// reader and what the losses say are the process's.
    #[test]
    fn a_later_device_s_loss_is_taken_once_and_beside_the_first() {
        // the reader waits in the sink, at the second loss, until told to go on
        let (go, wait) = std::sync::mpsc::channel::<()>();
        let (note, noted) = std::sync::mpsc::channel();
        let wait = Mutex::new(wait);
        set_loss_sink(move |loss| match loss {
            LossNote::Later => {
                let _ = wait.lock().unwrap().recv();
                let _ = note.send(None);
            }
            LossNote::Remember(what) => {
                let _ = note.send(Some(what));
            }
        });
        let (first, second) = (recorder(), recorder());
        first.lost(false);
        first.lost(true);
        assert_eq!(LOSSES.load(Ordering::Relaxed), 1);
        assert_eq!(later_loss(), None);
        second.lost(false);
        second.lost(true);
        assert_eq!(LOSSES.load(Ordering::Relaxed), 2);
        assert_eq!(
            later_loss().map(|later| later.text()).as_deref(),
            Some("loss 2: not read: the loss was simulated")
        );

        // a device recording by itself is lost, and the next one opens
        // before Vulkan was asked: not recording
        after_loss::set_room_check(|| true);
        after_loss::after_earlier_loss();
        assert_eq!(after_loss::asked_with(None), (true, true));
        recorder().lost(true);
        assert_eq!(after_loss::asked_with(None), (false, false));
        // more losses than the reader has room for are let go without a wait
        for _ in 0..2 * JOBS {
            recorder().lost(false);
        }
        // the reader goes on: Vulkan had not lost it (there is none here)
        drop(go);
        // and forgotten for the next starts only behind its own row
        // (`None`; the one before it is the second loss's)
        for expected in [None, None, Some(Remember::Nothing)] {
            assert_eq!(noted.recv_timeout(std::time::Duration::from_secs(20)), Ok(expected));
        }
        assert_eq!(after_loss::asked_with(None), (false, false));
    }
}

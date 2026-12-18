//! The first loss's fault report, read on a thread of its own.
use super::{model::Report, vulkan};
use std::sync::{Arc, Mutex, OnceLock};

/// Where a report goes: its public part and the private text
/// (crash/mod.rs writes them into the session's folder). Called when a
/// device opens and from the reader thread, never from wgpu's loss
/// callback.
type Sink = dyn Fn(&Report, &[u8]) + Send + Sync;
static SINK: OnceLock<Box<Sink>> = OnceLock::new();

/// The report of the first loss of the process: a recovery's later losses
/// do not replace it.
static FIRST_LOSS: OnceLock<Mutex<Report>> = OnceLock::new();

/// Set once, by the crash reporter, before any device opens.
pub fn set_sink(sink: impl Fn(&Report, &[u8]) + Send + Sync + 'static) {
    let _ = SINK.set(Box::new(sink));
}

/// The first loss's report as it stands (pending while it is read).
pub fn first_loss() -> Option<Report> {
    FIRST_LOSS.get()?.try_lock().ok().map(|report| report.clone())
}

/// One per device: what it was opened with, and the means to read its
/// fault report after a loss.
pub(crate) struct Recorder {
    at_start: Report,
    native: Option<vulkan::Native>,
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
        let mut at_start = Report::at_start(plan.offered, vulkan::opened_with(device));
        if native.is_none() {
            // opened with it, its fence not made: said so, not "not asked for"
            at_start = at_start.unreadable();
        }
        log::info!("Driver fault report: {}", at_start.text());
        if first_loss().is_none()
            && let Some(sink) = SINK.get()
        {
            sink(&at_start, &[]);
        }
        // the thread is made now, not in the loss callback
        let _ = reader();
        Arc::new(Self { at_start, native })
    }

    /// The device is lost; `confirmed` unless the loss is simulated. The
    /// first loss of the process alone is read. Called from wgpu's loss
    /// callback too: it takes no lock that waits, calls neither Vulkan nor
    /// wgpu, and writes no file.
    pub(crate) fn lost(self: &Arc<Self>, confirmed: bool) {
        let report = self.at_start.at_loss(confirmed);
        if FIRST_LOSS.set(Mutex::new(report.clone())).is_err() {
            return;
        }
        let read = confirmed && self.native.is_some();
        if let Some(reader) = reader() {
            let _ = reader.try_send(Job {
                recorder: self.clone(),
                read,
                report,
            });
        }
    }
}

struct Job {
    recorder: Arc<Recorder>,
    read: bool,
    report: Report,
}

/// The thread that reads the report, made with the first device. It is
/// never joined: a driver stuck in the read leaves the report pending, and
/// keeps only that device alive.
fn reader() -> Option<&'static std::sync::mpsc::SyncSender<Job>> {
    static READER: OnceLock<Option<std::sync::mpsc::SyncSender<Job>>> = OnceLock::new();
    READER
        .get_or_init(|| {
            let (send, receive) = std::sync::mpsc::sync_channel::<Job>(1);
            std::thread::Builder::new()
                .name("gpu-fault-report".into())
                .spawn(move || {
                    while let Ok(job) = receive.recv() {
                        read(job);
                    }
                })
                .map_err(|e| log::warn!("Driver fault report: no thread to read it ({e})"))
                .ok()
                .map(|_| send)
        })
        .as_ref()
}

fn read(job: Job) {
    let mut report = job.report;
    let mut private = Vec::new();
    if job.read
        && let Some(native) = &job.recorder.native
    {
        native.collect(&mut report, &mut private);
    }
    log::info!("Driver fault report after the loss: {}", report.text());
    if let Some(first) = FIRST_LOSS.get()
        && let Ok(mut first) = first.lock()
    {
        *first = report.clone();
    }
    if let Some(sink) = SINK.get() {
        sink(&report, &private);
    }
    // the lost device's last holder may be this job, once the renderer
    // is gone: dropped as a lost backend is (device_lost.rs, #3915)
    let recorder = job.recorder;
    crate::device_lost::drop_guarded(job.read, move || drop(recorder));
}

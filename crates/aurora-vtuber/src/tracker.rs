//! The running tracker: one thread reads the camera, one thread per part
//! (face, body, hands) tracks the newest picture it has not seen yet, so a
//! slow part never holds the others back and nothing waits on the viewer's
//! frame. The viewer reads the newest results when it draws.

use crate::{
    body::{self, Body},
    capture::Reader,
    face::{self, Face},
    frame::Frame,
    hands::{self, Hand},
    osf::{self, OsfFace},
};
use std::{
    sync::{
        Arc, Condvar, Mutex, MutexGuard,
        atomic::{AtomicBool, Ordering},
    },
    thread::JoinHandle,
    time::{Duration, Instant},
};

pub use crate::capture::Source;

/// What tracks the face.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FaceEngine {
    /// MediaPipe's 478-point mesh and its 52 expressions.
    #[default]
    MediaPipe,
    /// OpenSeeFace's 66 points, pupils and self-calibrating expressions.
    OpenSeeFace,
}

/// Which parts are tracked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Parts {
    pub face: bool,
    pub body: bool,
    pub hands: bool,
    pub face_engine: FaceEngine,
}

impl Default for Parts {
    fn default() -> Self {
        Self {
            face: true,
            body: true,
            hands: true,
            face_engine: FaceEngine::MediaPipe,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Status {
    /// Opening the camera and loading the models.
    Starting,
    Running,
    Failed(String),
}

/// A part's result with the picture it came from.
#[derive(Debug)]
pub struct Timed<T> {
    pub value: T,
    pub sequence: u64,
    /// When the picture was taken.
    pub at: Instant,
    pub width: u32,
    pub height: u32,
}

/// The newest of everything.
#[derive(Clone, Default)]
pub struct Tracked {
    pub frame: Option<Arc<Frame>>,
    /// None while no face is found.
    pub face: Option<Arc<Timed<Face>>>,
    /// The face as OpenSeeFace tracks it, with that engine.
    pub osf: Option<Arc<Timed<OsfFace>>>,
    pub body: Option<Arc<Timed<Body>>>,
    /// The hands found, matched to the person's sides: [left, right].
    pub hands: Option<Arc<Timed<[Option<Hand>; 2]>>>,
    /// Results each part gave in the last second.
    pub rates: [f32; 4],
}

#[derive(Default)]
struct Slots {
    frame: Option<Arc<Frame>>,
    face: Option<Arc<Timed<Face>>>,
    osf: Option<Arc<Timed<OsfFace>>>,
    body: Option<Arc<Timed<Body>>>,
    hands: Option<Arc<Timed<[Option<Hand>; 2]>>>,
    rates: [Rate; 4],
}

#[derive(Default, Clone, Copy)]
struct Rate {
    count: u32,
    since: Option<Instant>,
    last: f32,
}

impl Rate {
    fn tick(&mut self, now: Instant) {
        let since = *self.since.get_or_insert(now);
        self.count += 1;
        let age = now - since;
        if age >= Duration::from_secs(1) {
            self.last = self.count as f32 / age.as_secs_f32();
            self.count = 0;
            self.since = Some(now);
        }
    }
}

struct Shared {
    slots: Mutex<Slots>,
    new_frame: Condvar,
    stop: AtomicBool,
    status: Mutex<Status>,
    mirror: AtomicBool,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

pub struct Tracker {
    shared: Arc<Shared>,
    threads: Vec<JoinHandle<()>>,
}

impl Tracker {
    pub fn start(source: Source, parts: Parts, mirror: bool) -> Self {
        let shared = Arc::new(Shared {
            slots: Mutex::new(Slots::default()),
            new_frame: Condvar::new(),
            stop: AtomicBool::new(false),
            status: Mutex::new(Status::Starting),
            mirror: AtomicBool::new(mirror),
        });
        let mut threads = Vec::new();
        let spawn = |name: &str, f: Box<dyn FnOnce() + Send>| std::thread::Builder::new().name(format!("vtuber {name}")).spawn(f);
        let s = shared.clone();
        threads.extend(spawn("camera", Box::new(move || capture(&s, source))).ok());
        if parts.face {
            let s = shared.clone();
            let run: Box<dyn FnOnce() + Send> = match parts.face_engine {
                FaceEngine::MediaPipe => Box::new(move || run_face(&s)),
                FaceEngine::OpenSeeFace => Box::new(move || run_osf(&s)),
            };
            threads.extend(spawn("face", run).ok());
        }
        if parts.body {
            let s = shared.clone();
            threads.extend(spawn("body", Box::new(move || run_body(&s))).ok());
        }
        if parts.hands {
            let s = shared.clone();
            threads.extend(spawn("hands", Box::new(move || run_hands(&s))).ok());
        }
        Self { shared, threads }
    }

    pub fn status(&self) -> Status {
        lock(&self.shared.status).clone()
    }

    pub fn set_mirror(&self, mirror: bool) {
        self.shared.mirror.store(mirror, Ordering::Relaxed);
    }

    pub fn latest(&self) -> Tracked {
        let slots = lock(&self.shared.slots);
        Tracked {
            frame: slots.frame.clone(),
            face: slots.face.clone(),
            osf: slots.osf.clone(),
            body: slots.body.clone(),
            hands: slots.hands.clone(),
            rates: slots.rates.map(|r| r.last),
        }
    }
}

impl Drop for Tracker {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::Relaxed);
        self.shared.new_frame.notify_all();
        // the threads end within a model run or a camera read; they are not
        // joined so that closing never waits on a stuck driver
        self.threads.clear();
    }
}

fn fail(shared: &Shared, message: String) {
    log::warn!("vtuber: {message}");
    *lock(&shared.status) = Status::Failed(message);
}

fn capture(shared: &Shared, source: Source) {
    let mut reader = match Reader::open(&source) {
        Ok(r) => r,
        Err(e) => return fail(shared, e),
    };
    *lock(&shared.status) = Status::Running;
    let mut sequence = 0;
    // a file plays at its own pace, from when it (re)started
    let mut started = Instant::now();
    while !shared.stop.load(Ordering::Relaxed) {
        match reader.read() {
            Ok(Some((mut frame, at))) => {
                if let Source::File(_) = source {
                    let due = started + at;
                    let now = Instant::now();
                    if due > now {
                        std::thread::sleep(due - now);
                    }
                }
                if shared.mirror.load(Ordering::Relaxed) {
                    frame.mirror();
                }
                sequence += 1;
                frame.sequence = sequence;
                frame.at = Instant::now();
                let mut slots = lock(&shared.slots);
                slots.rates[0].tick(frame.at);
                slots.frame = Some(Arc::new(frame));
                drop(slots);
                shared.new_frame.notify_all();
            }
            Ok(None) => match Reader::open(&source) {
                Ok(r) => {
                    reader = r;
                    started = Instant::now();
                }
                Err(e) => return fail(shared, e),
            },
            Err(e) => return fail(shared, e),
        }
    }
}

/// Waits for a picture newer than `seen`; None once stopped.
fn next_frame(shared: &Shared, seen: u64) -> Option<Arc<Frame>> {
    let mut slots = lock(&shared.slots);
    loop {
        if shared.stop.load(Ordering::Relaxed) {
            return None;
        }
        if let Some(f) = slots.frame.as_ref().filter(|f| f.sequence > seen) {
            return Some(f.clone());
        }
        slots = shared
            .new_frame
            .wait_timeout(slots, Duration::from_millis(250))
            .map_or_else(|e| e.into_inner().0, |r| r.0);
    }
}

fn timed<T>(value: T, frame: &Frame) -> Arc<Timed<T>> {
    Arc::new(Timed {
        value,
        sequence: frame.sequence,
        at: frame.at,
        width: frame.width,
        height: frame.height,
    })
}

fn run_face(shared: &Shared) {
    let mut tracker = match face::Tracker::load() {
        Ok(t) => t,
        Err(e) => return fail(shared, format!("face model: {e}")),
    };
    let mut seen = 0;
    while let Some(frame) = next_frame(shared, seen) {
        seen = frame.sequence;
        match tracker.process(&frame) {
            Ok(face) => {
                let mut slots = lock(&shared.slots);
                slots.face = face.map(|f| timed(f, &frame));
                slots.rates[1].tick(Instant::now());
            }
            Err(e) => {
                log::warn!("vtuber: face: {e}");
                tracker.reset();
            }
        }
    }
}

fn run_osf(shared: &Shared) {
    let mut tracker = match osf::Tracker::load() {
        Ok(t) => t,
        Err(e) => return fail(shared, format!("OpenSeeFace model: {e}")),
    };
    let mut seen = 0;
    while let Some(frame) = next_frame(shared, seen) {
        seen = frame.sequence;
        match tracker.process(&frame) {
            Ok(face) => {
                let mut slots = lock(&shared.slots);
                slots.osf = face.map(|f| timed(f, &frame));
                slots.rates[1].tick(Instant::now());
            }
            Err(e) => {
                log::warn!("vtuber: OpenSeeFace: {e}");
                tracker.reset();
            }
        }
    }
}

fn run_body(shared: &Shared) {
    let mut tracker = match body::Tracker::load() {
        Ok(t) => t,
        Err(e) => return fail(shared, format!("body model: {e}")),
    };
    let mut seen = 0;
    while let Some(frame) = next_frame(shared, seen) {
        seen = frame.sequence;
        match tracker.process(&frame) {
            Ok(body) => {
                let mut slots = lock(&shared.slots);
                slots.body = body.map(|b| timed(b, &frame));
                slots.rates[2].tick(Instant::now());
            }
            Err(e) => {
                log::warn!("vtuber: body: {e}");
                tracker.reset();
            }
        }
    }
}

fn run_hands(shared: &Shared) {
    let mut tracker = match hands::Tracker::load() {
        Ok(t) => t,
        Err(e) => return fail(shared, format!("hand model: {e}")),
    };
    let mut seen = 0;
    while let Some(frame) = next_frame(shared, seen) {
        seen = frame.sequence;
        // the body's wrists, where a hand the palm detector misses is sought
        let arms: Vec<(glam::Vec2, glam::Vec2)> = lock(&shared.slots).body.as_ref().map(|b| arms(&b.value)).unwrap_or_default();
        match tracker.process(&frame, &arms) {
            Ok(found) => {
                let mut slots = lock(&shared.slots);
                let wrists = slots.body.as_ref().map(|b| wrists(&b.value));
                let sides = sides(found, wrists, frame.width as f32);
                slots.hands = Some(timed(sides, &frame));
                slots.rates[3].tick(Instant::now());
            }
            Err(e) => {
                log::warn!("vtuber: hands: {e}");
                tracker.reset();
            }
        }
    }
}

/// Each seen wrist with the middle of its index and little finger points.
fn arms(body: &Body) -> Vec<(glam::Vec2, glam::Vec2)> {
    [
        (body::point::LEFT_WRIST, body::point::LEFT_INDEX, body::point::LEFT_PINKY),
        (body::point::RIGHT_WRIST, body::point::RIGHT_INDEX, body::point::RIGHT_PINKY),
    ]
    .into_iter()
    .filter(|&(w, i, p)| body.seen(w) && body.points[i].presence > 0.5 && body.points[p].presence > 0.5)
    .map(|(w, i, p)| {
        let knuckles = (body.points[i].image.truncate() + body.points[p].image.truncate()) * 0.5;
        (body.points[w].image.truncate(), knuckles)
    })
    .collect()
}

fn wrists(body: &Body) -> [Option<glam::Vec2>; 2] {
    [body::point::LEFT_WRIST, body::point::RIGHT_WRIST].map(|i| body.points[i].presence.gt(&0.5).then(|| body.points[i].image.truncate()))
}

/// The hands found, as the person's [left, right]: by the body's nearest
/// wrist when the body is tracked, else by the hand model's own guess (it
/// assumes a mirrored picture: its "right" in a camera's picture is the
/// person's left), else by the side of the picture (the person's left is
/// on the picture's right).
pub fn sides(found: Vec<Hand>, wrists: Option<[Option<glam::Vec2>; 2]>, width: f32) -> [Option<Hand>; 2] {
    let mut out: [Option<Hand>; 2] = [None, None];
    let mut rest = Vec::new();
    for hand in found {
        let by_wrist = wrists.and_then(|w| {
            let d = w.map(|p| p.map_or(f32::MAX, |p| p.distance(hand.wrist())));
            let side = usize::from(d[1] < d[0]);
            (d[side] < f32::MAX).then_some(side)
        });
        let side = by_wrist.unwrap_or(if (hand.right_in_mirror - 0.5).abs() > 0.3 {
            usize::from(hand.right_in_mirror < 0.5)
        } else {
            usize::from(hand.wrist().x < width * 0.5)
        });
        if out[side].is_none() {
            out[side] = Some(hand);
        } else {
            rest.push(hand);
        }
    }
    for hand in rest {
        if let Some(free) = out.iter_mut().find(|o| o.is_none()) {
            *free = Some(hand);
        }
    }
    out
}

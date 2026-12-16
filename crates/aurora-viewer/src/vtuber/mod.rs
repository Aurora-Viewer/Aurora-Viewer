//! VTuber mode, an Aurora addition: the webcam drives our own avatar (face,
//! eyes, mouth, head, arms, hands and fingers) inside Avatar Studio, which
//! already shows the avatar alone; the background can be a key colour for
//! OBS. The tracking is `aurora_vtuber` (Google's MediaPipe models, run on
//! this PC: nothing is downloaded or sent), the pose a poser layer drawn on
//! our screen only (`retarget`): other residents do not see it, as no
//! viewer can send live bone motion.

pub mod retarget;
pub mod sources;
pub mod ui;
pub mod voice;

use crate::ik_edit::poser::SubjectPose;
use aurora_vtuber::{FaceEngine, Parts, Source, Status, Tracked, Tracker, capture::Device, vmc};
use glam::Quat;
use serde::{Deserialize, Serialize};
use std::{
    path::PathBuf,
    sync::{Arc, mpsc},
    time::{Duration, Instant},
};

/// What is behind the avatar.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Background {
    /// Avatar Studio's own stage.
    Studio,
    /// A key colour for OBS's chroma key.
    #[default]
    Green,
    Blue,
    Magenta,
    Black,
}

impl Background {
    pub const ALL: [Self; 5] = [Self::Green, Self::Blue, Self::Magenta, Self::Black, Self::Studio];

    /// The flat colour, sRGB; None for the studio's stage.
    pub fn key(self) -> Option<[u8; 3]> {
        match self {
            Self::Studio => None,
            Self::Green => Some(crate::director::KEY_GREEN),
            Self::Blue => Some([0, 71, 187]),
            Self::Magenta => Some([255, 0, 255]),
            Self::Black => Some([0, 0, 0]),
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Studio => aurora_i18n::tr!("vtuber-background-studio"),
            Self::Green => aurora_i18n::tr!("vtuber-background-green"),
            Self::Blue => aurora_i18n::tr!("vtuber-background-blue"),
            Self::Magenta => aurora_i18n::tr!("vtuber-background-magenta"),
            Self::Black => aurora_i18n::tr!("vtuber-background-black"),
        }
    }
}

/// Where the tracking comes from.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum TrackingSource {
    /// Google's MediaPipe, built in: face, hands and body.
    #[default]
    MediaPipe,
    /// OpenSeeFace for the face (steadier), MediaPipe for hands and body.
    OpenSeeFace,
    /// A tracking app or a phone, over the VMC protocol.
    Vmc,
}

impl TrackingSource {
    pub const ALL: [Self; 3] = [Self::MediaPipe, Self::OpenSeeFace, Self::Vmc];

    pub fn label(self) -> &'static str {
        match self {
            Self::MediaPipe => aurora_i18n::tr!("vtuber-source-mediapipe"),
            Self::OpenSeeFace => aurora_i18n::tr!("vtuber-source-openseeface"),
            Self::Vmc => aurora_i18n::tr!("vtuber-source-vmc"),
        }
    }

    pub fn tip(self) -> &'static str {
        match self {
            Self::MediaPipe => aurora_i18n::tr!("vtuber-source-mediapipe-tip"),
            Self::OpenSeeFace => aurora_i18n::tr!("vtuber-source-openseeface-tip"),
            Self::Vmc => aurora_i18n::tr!("vtuber-source-vmc-tip"),
        }
    }
}

/// What moves the mouth.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum MouthSource {
    /// The camera's view of the mouth.
    Camera,
    /// The microphone: talking moves it, however little the lips move.
    Voice,
    /// Both: the larger of each, so a smile still shows while talking.
    #[default]
    Both,
}

impl MouthSource {
    pub const ALL: [Self; 3] = [Self::Both, Self::Voice, Self::Camera];

    pub fn label(self) -> &'static str {
        match self {
            Self::Camera => aurora_i18n::tr!("vtuber-mouth-camera"),
            Self::Voice => aurora_i18n::tr!("vtuber-mouth-voice"),
            Self::Both => aurora_i18n::tr!("vtuber-mouth-both"),
        }
    }
}

/// How much of the avatar the camera frames.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Framing {
    /// Head and shoulders, the usual VTuber shot.
    #[default]
    Head,
    /// Down to the waist: the hands in view.
    Waist,
    /// The whole avatar.
    Full,
}

impl Framing {
    pub const ALL: [Self; 3] = [Self::Head, Self::Waist, Self::Full];

    pub fn label(self) -> &'static str {
        match self {
            Self::Head => aurora_i18n::tr!("vtuber-framing-head"),
            Self::Waist => aurora_i18n::tr!("vtuber-framing-waist"),
            Self::Full => aurora_i18n::tr!("vtuber-framing-full"),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub source: TrackingSource,
    /// The port a VMC app sends to.
    pub vmc_port: u16,
    /// The webcam's id (`Device::id`); empty for the first one.
    pub camera: String,
    /// Move like a mirror: raise the right hand, the avatar raises the hand
    /// on that side of the screen.
    pub mirror: bool,
    pub face: bool,
    pub hands: bool,
    pub body: bool,
    pub background: Background,
    pub framing: Framing,
    /// 0 follows every twitch, 1 glides.
    pub smoothing: f32,
    pub mouth: MouthSource,
    /// How far the voice opens the mouth (1: as measured).
    pub voice_sensitivity: f32,
    /// The speaker's five vowels, taught once ("Teach it my voice").
    pub voice_profile: Option<voice::VoiceProfile>,
    /// The arms and shoulders move, the hips, spine and chest stay put: no
    /// swaying body.
    pub still_torso: bool,
    /// How much of an arm's reach toward or away from the camera is shown:
    /// 0 keeps the arms flat across, 1 shows all the depth found.
    pub arm_depth: f32,
    /// The arms' bones, measured with them held out ("Measure my arms").
    pub arm_lengths: Option<aurora_vtuber::depth::ArmLengths>,
    /// The camera's picture with the tracked points, in the window.
    pub preview: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            source: TrackingSource::MediaPipe,
            vmc_port: vmc::DEFAULT_PORT,
            camera: String::new(),
            mirror: true,
            face: true,
            hands: true,
            body: true,
            background: Background::Green,
            framing: Framing::Head,
            smoothing: 0.35,
            mouth: MouthSource::Both,
            voice_sensitivity: 1.0,
            voice_profile: None,
            still_torso: false,
            arm_depth: 0.6,
            arm_lengths: None,
            preview: true,
        }
    }
}

/// The person's neutral: their head as they sit facing the camera, and
/// the expressions their resting face already shows. "Recenter" takes it.
#[derive(Clone, Debug)]
pub struct Calibration {
    pub head: Quat,
    pub shapes: [f32; 52],
}

impl Default for Calibration {
    fn default() -> Self {
        Self {
            head: Quat::IDENTITY,
            shapes: [0.0; 52],
        }
    }
}

/// "Teach it my voice": a moment of quiet, then each vowel held.
pub struct Teaching {
    /// 0: quiet; 1 to 5: the vowels.
    pub step: usize,
    pub since: Instant,
    pub vowels: Vec<Vec<f32>>,
    /// The microphone was opened for the teaching alone.
    pub own_microphone: bool,
    pub microphone: String,
}

impl Teaching {
    /// Each step's length: the quiet, then for a vowel a moment to get
    /// ready and its recording.
    pub const QUIET: Duration = Duration::from_millis(2500);
    pub const READY: Duration = Duration::from_millis(1200);
    pub const HOLD: Duration = Duration::from_millis(2200);

    /// How far the current step is, 0..1, and whether a vowel is being
    /// recorded now.
    pub fn progress(&self) -> (f32, bool) {
        let t = self.since.elapsed();
        if self.step == 0 {
            (t.as_secs_f32() / Self::QUIET.as_secs_f32(), false)
        } else {
            let total = Self::READY + Self::HOLD;
            (t.as_secs_f32() / total.as_secs_f32(), t >= Self::READY)
        }
    }
}

#[derive(Default)]
pub struct Vtuber {
    tracker: Option<Tracker>,
    vmc: Option<vmc::Receiver>,
    /// Why the VMC port could not be opened.
    pub vmc_error: Option<String>,
    smoother: sources::Smoother,
    /// The arms' depth from one camera (`aurora_vtuber::depth`).
    depth: aurora_vtuber::depth::Solver,
    /// "Measure my arms" under way: until when.
    pub measuring_until: Option<Instant>,
    /// What the last measurement said.
    pub arms_message: Option<String>,
    /// The microphone, for the mouth.
    voice: Option<voice::Voice>,
    /// The microphone opening on its own thread: a stalled audio driver can
    /// take seconds to answer, and the window must not wait for it. Dropped
    /// (stop, a new start) it is not used, and the thread closes it.
    voice_opening: Option<mpsc::Receiver<Result<voice::Voice, String>>>,
    pub voice_error: Option<String>,
    /// The voice's level, for the window's meter.
    pub voice_level: f32,
    /// "Teach it my voice" under way.
    pub teaching: Option<Teaching>,
    /// The newest reading, filtered, and which reading it was.
    filtered: retarget::Targets,
    reading: Option<(u64, std::time::Instant)>,
    /// The demo's video in place of the webcam.
    pub video: Option<PathBuf>,
    /// The demo's tracking source (AURORA_DEMO_VTUBER_SOURCE), in place of
    /// the setting and never saved.
    pub demo_source: Option<TrackingSource>,
    pub devices: Option<Result<Vec<Device>, String>>,
    devices_rx: Option<mpsc::Receiver<Result<Vec<Device>, String>>>,
    pub calibration: Calibration,
    /// A recenter waits for a face; the first one comes by itself.
    recenter_at: Option<Instant>,
    /// The first recenter, by itself: it takes the camera's height (the
    /// head's up and down) and the resting face, never a tilt or a turn the
    /// person happened to have then.
    recenter_auto: bool,
    pub shown: retarget::Shown,
    joints: Option<retarget::Joints>,
    /// The avatar's shape as captured without our layer.
    pub base: Option<Arc<SubjectPose>>,
    /// Frames to leave the avatar untouched before capturing its shape.
    pub base_wait: u8,
    /// The framing asked of the studio's camera, once it is known.
    pub framed: Option<Framing>,
    pub preview: Option<(u64, egui::TextureHandle)>,
}

impl Vtuber {
    pub fn running(&self) -> bool {
        self.tracker.is_some() || self.vmc.is_some()
    }

    /// The VMC app's state: listening on which port, and when it last sent.
    pub fn vmc_state(&self) -> Option<(u16, std::sync::Arc<vmc::State>)> {
        self.vmc.as_ref().map(|r| (r.port, r.latest()))
    }

    pub fn status(&self) -> Option<Status> {
        self.tracker.as_ref().map(Tracker::status)
    }

    /// `microphone`: the voice settings' input device (empty: the system's).
    pub fn start(&mut self, settings: &Settings, microphone: &str) {
        self.voice = None;
        self.voice_opening = None;
        self.voice_error = None;
        if settings.mouth != MouthSource::Camera {
            self.open_voice(microphone, settings.voice_profile.clone());
        }
        self.shown = retarget::Shown::default();
        self.smoother = Default::default();
        self.filtered = Default::default();
        self.reading = None;
        self.base = None;
        self.base_wait = 3;
        self.framed = None;
        self.vmc_error = None;
        let chosen = self.demo_source.unwrap_or(settings.source);
        if chosen == TrackingSource::Vmc {
            match vmc::Receiver::start(settings.vmc_port) {
                Ok(r) => self.vmc = Some(r),
                Err(e) => {
                    log::warn!("vtuber: VMC: {e}");
                    self.vmc_error = Some(e);
                }
            }
            // the app's neutral is its own: nothing to recenter
            self.recenter_at = None;
            self.calibration = Calibration::default();
            return;
        }
        self.depth = aurora_vtuber::depth::Solver::default();
        self.depth.measured = settings.arm_lengths;
        self.measuring_until = None;
        let source = match &self.video {
            Some(video) => Source::File(video.clone()),
            None => Source::Camera(settings.camera.clone()),
        };
        let parts = Parts {
            face: settings.face,
            body: settings.body,
            hands: settings.hands,
            face_engine: if chosen == TrackingSource::OpenSeeFace {
                FaceEngine::OpenSeeFace
            } else {
                FaceEngine::MediaPipe
            },
        };
        log::info!("vtuber: tracking started ({parts:?}, mirror {})", settings.mirror);
        self.tracker = Some(Tracker::start(source, parts, settings.mirror));
        self.recenter_at = Some(Instant::now() + Duration::from_millis(1200));
        self.recenter_auto = true;
    }

    pub fn stop(&mut self) {
        self.voice = None;
        self.voice_opening = None;
        self.voice_level = 0.0;
        if self.tracker.take().is_some() | self.vmc.take().is_some() {
            log::info!("vtuber: tracking stopped");
        }
        self.preview = None;
    }

    pub fn set_mirror(&self, mirror: bool) {
        if let Some(t) = &self.tracker {
            t.set_mirror(mirror);
        }
    }

    pub fn tracked(&self) -> Option<Tracked> {
        self.tracker.as_ref().map(Tracker::latest)
    }

    /// Take the neutral from the next picture with a face.
    pub fn recenter(&mut self) {
        self.recenter_at = Some(Instant::now());
        // the head's distance now is the one not leaning
        self.depth.recenter();
        self.recenter_auto = false;
        // the shape again too, without our layer
        self.base = None;
        self.base_wait = 3;
    }

    /// The webcams, listed on a thread (Media Foundation may take a moment).
    pub fn list_devices(&mut self) {
        if self.devices_rx.is_some() {
            return;
        }
        let (tx, rx) = mpsc::channel();
        self.devices_rx = Some(rx);
        let _ = std::thread::Builder::new().name("vtuber devices".into()).spawn(move || {
            let _ = tx.send(aurora_vtuber::capture::devices());
        });
    }

    pub fn poll_devices(&mut self) {
        if let Some(rx) = &self.devices_rx
            && let Ok(list) = rx.try_recv()
        {
            if let Ok(found) = &list {
                log::info!("vtuber: {} webcam(s)", found.len());
            }
            self.devices = Some(list);
            self.devices_rx = None;
        }
    }

    /// One frame: a new reading filtered (One Euro), the recenter when it
    /// is due, then the drawn pose eased toward it. False with no source.
    pub fn update(&mut self, settings: &Settings, dt: f32) -> bool {
        self.poll_voice();
        let now = Instant::now();
        let reading = if let Some(r) = &self.vmc {
            let state = r.latest();
            // an app that stopped sending lets the avatar go back to rest
            let fresh = state.at.is_some_and(|at| now.duration_since(at) < Duration::from_secs(1));
            let mut t = retarget::Targets::default();
            if fresh {
                sources::vmc(&mut t, &state);
            }
            Some((if fresh { state.packets } else { 0 }, Some(t)))
        } else if let Some(tracker) = &self.tracker {
            let tracked = tracker.latest();
            let key = [
                tracked.face.as_ref().map(|f| f.sequence),
                tracked.osf.as_ref().map(|f| f.sequence),
                tracked.body.as_ref().map(|f| f.sequence),
                tracked.hands.as_ref().map(|f| f.sequence),
            ]
            .into_iter()
            .flatten()
            .fold(0u64, |a, s| a.wrapping_mul(1_000_003).wrapping_add(s + 1));
            // read once per new reading: the depth learns from each picture
            // once
            let new = self.reading.is_none_or(|(k, _)| k != key);
            Some((
                key,
                new.then(|| retarget::Targets::read(&tracked, &mut self.depth, settings.arm_depth)),
            ))
        } else {
            None
        };
        let Some((key, targets)) = reading else { return false };
        if let Some(targets) = targets
            && self.reading.is_none_or(|(k, _)| k != key)
        {
            let since = self.reading.map_or(1.0 / 30.0, |(_, at)| now.duration_since(at).as_secs_f32());
            self.reading = Some((key, now));
            if let Some(at) = self.recenter_at
                && now >= at
                && let (Some(head), Some(shapes)) = (targets.head, targets.shapes)
            {
                let head = if self.recenter_auto {
                    let (_, pitch, _) = head.to_euler(glam::EulerRot::ZYX);
                    Quat::from_rotation_y(pitch)
                } else {
                    head
                };
                self.calibration = Calibration { head, shapes };
                self.recenter_at = None;
                log::info!("vtuber: recentered");
            }
            self.filtered = self.smoother.smooth(targets, since, settings.smoothing);
        }
        let mut targets = self.filtered.clone();
        if settings.still_torso {
            // the arms aim from where the shoulders stand still
            targets.shoulders = None;
            targets.lean = None;
            targets
                .turns
                .retain(|(joint, _)| !matches!(*joint, "mPelvis" | "mTorso" | "mChest"));
        }
        if let Some(v) = &mut self.voice {
            v.analysis.sensitivity = settings.voice_sensitivity;
            let mouth = v.update();
            self.voice_level = v.analysis.level;
            let shapes = targets.shapes.get_or_insert([0.0; 52]);
            for (i, name) in aurora_vtuber::BLENDSHAPES.iter().enumerate() {
                if settings.mouth == MouthSource::Voice && (name.starts_with("jaw") || name.starts_with("mouth")) {
                    // the voice alone: the camera's jaw and lips left out
                    shapes[i] = 0.0;
                } else if settings.mouth == MouthSource::Both
                    && matches!(
                        *name,
                        "mouthPucker"
                            | "mouthFunnel"
                            | "mouthStretchLeft"
                            | "mouthStretchRight"
                            | "mouthSmileLeft"
                            | "mouthSmileRight"
                            | "mouthFrownLeft"
                            | "mouthFrownRight"
                    )
                {
                    // the lips' small shapes the camera sees, shown larger:
                    // the voice gives the opening and the timing
                    shapes[i] = (shapes[i] * 1.6).min(1.0);
                }
            }
            voice::apply(shapes, mouth);
        }
        self.shown.ease(&targets, &self.calibration, dt);
        true
    }

    /// "Measure my arms": three seconds with the arms out to the sides.
    pub fn start_measuring_arms(&mut self) {
        self.depth.start_measuring();
        self.measuring_until = Some(Instant::now() + Duration::from_secs(3));
    }

    /// The measurement once its time is up: the lengths to keep, or why not.
    pub fn finish_measuring_arms(&mut self) -> Option<Result<aurora_vtuber::depth::ArmLengths, ()>> {
        let until = self.measuring_until?;
        if Instant::now() < until {
            return None;
        }
        self.measuring_until = None;
        Some(match self.depth.finish_measuring() {
            Some(l) => {
                log::info!("vtuber: arms measured: upper {:?} m, forearm {:?} m", l.upper, l.fore);
                Ok(l)
            }
            None => Err(()),
        })
    }

    /// "Teach it my voice": the microphone (the tracking's, or its own for
    /// the teaching) records the quiet, then each vowel.
    pub fn start_teaching(&mut self, microphone: &str) {
        let own_microphone = self.voice.is_none() && self.voice_opening.is_none();
        if own_microphone {
            self.open_voice(microphone, None);
        }
        self.voice_error = None;
        self.teaching = Some(Teaching {
            step: 0,
            since: Instant::now(),
            vowels: Vec::new(),
            own_microphone,
            microphone: microphone.to_owned(),
        });
    }

    pub fn cancel_teaching(&mut self) {
        if let Some(t) = self.teaching.take() {
            if let Some(v) = &mut self.voice {
                v.analysis.recording = None;
            }
            if t.own_microphone {
                self.voice = None;
                self.voice_opening = None;
            }
        }
    }

    /// Opens the microphone on a thread; `poll_voice` takes it once open.
    fn open_voice(&mut self, microphone: &str, profile: Option<voice::VoiceProfile>) {
        let (tx, rx) = mpsc::channel();
        let microphone = microphone.to_owned();
        let spawned = std::thread::Builder::new().name("vtuber-microphone".into()).spawn(move || {
            let opened = voice::Voice::open(&microphone).map(|mut v| {
                v.analysis.profile = profile;
                v
            });
            // the receiver gone (stopped meanwhile): the microphone closes here
            let _ = tx.send(opened);
        });
        match spawned {
            Ok(_) => self.voice_opening = Some(rx),
            Err(e) => self.voice_error = Some(e.to_string()),
        }
    }

    /// The microphone, once its thread has opened it (or why not).
    fn poll_voice(&mut self) {
        let Some(rx) = &self.voice_opening else {
            return;
        };
        let opened = match rx.try_recv() {
            Ok(opened) => opened,
            Err(mpsc::TryRecvError::Empty) => return,
            Err(mpsc::TryRecvError::Disconnected) => Err("the microphone thread stopped".into()),
        };
        self.voice_opening = None;
        match opened {
            Ok(v) => {
                self.voice = Some(v);
                // the teaching's quiet is measured from when it can listen
                if let Some(t) = &mut self.teaching
                    && t.step == 0
                {
                    t.since = Instant::now();
                }
            }
            Err(e) => {
                log::warn!("vtuber: microphone: {e}");
                self.voice_error = Some(e);
                if self.teaching.as_ref().is_some_and(|t| t.own_microphone) {
                    self.teaching = None;
                }
            }
        }
    }

    /// One frame of the teaching: the steps move on with time; at the end,
    /// the voice's profile to keep.
    pub fn teach(&mut self) -> Option<voice::VoiceProfile> {
        self.poll_voice();
        let teaching = self.teaching.as_mut()?;
        let v = self.voice.as_mut()?;
        if teaching.own_microphone {
            v.update();
        }
        self.voice_level = v.analysis.level;
        let elapsed = teaching.since.elapsed();
        if teaching.step == 0 {
            if elapsed >= Teaching::QUIET {
                teaching.step = 1;
                teaching.since = Instant::now();
            }
            return None;
        }
        if elapsed >= Teaching::READY && v.analysis.recording.is_none() && teaching.vowels.len() < teaching.step {
            v.analysis.recording = Some(Vec::new());
        }
        if elapsed < Teaching::READY + Teaching::HOLD {
            return None;
        }
        match v.analysis.take_recording() {
            Some(print) => {
                teaching.vowels.push(print);
                teaching.step += 1;
            }
            // too little voice: the same vowel again
            None => self.voice_error = Some(aurora_i18n::tr!("vtuber-teach-louder").into()),
        }
        teaching.since = Instant::now();
        if teaching.vowels.len() < voice::VOWELS.len() {
            return None;
        }
        let profile = voice::VoiceProfile {
            microphone: teaching.microphone.clone(),
            vowels: std::mem::take(&mut teaching.vowels),
        };
        log::info!("vtuber: voice taught ({} vowels)", profile.vowels.len());
        v.analysis.profile = Some(profile.clone());
        let own = teaching.own_microphone;
        self.teaching = None;
        self.voice_error = None;
        if own {
            self.voice = None;
        }
        Some(profile)
    }

    /// The pose to draw on our avatar, once its shape is captured.
    pub fn pose(&mut self, rig: &crate::scene::anim::Rig) -> Option<Arc<SubjectPose>> {
        let base = self.base.as_ref()?;
        if !self.joints.as_ref().is_some_and(|j| j.fits(rig)) {
            self.joints = Some(retarget::Joints::find(rig));
        }
        let joints = self.joints.as_ref()?;
        let pose = retarget::apply(rig, joints, base, &self.shown);
        pose.valid(rig).then(|| Arc::new(pose))
    }
}

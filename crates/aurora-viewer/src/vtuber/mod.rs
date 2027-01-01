//! VTuber mode, an Aurora addition: the webcam drives our own avatar (face,
//! eyes, mouth, head, arms, hands and fingers) inside Avatar Studio, which
//! already shows the avatar alone; the background can be a key colour for
//! OBS. The tracking is `aurora_vtuber` (Google's MediaPipe models, run on
//! this PC: nothing is downloaded or sent), the pose a poser layer drawn on
//! our screen only (`retarget`): other residents do not see it, as no
//! viewer can send live bone motion.

pub mod camera_out;
pub mod parts;
pub mod retarget;
pub mod sources;
pub mod ui;
pub mod voice;

use crate::ik_edit::poser::SubjectPose;
use aurora_vtuber::{Source, Status, Tracked, Tracker, capture::Device, vmc};
use glam::Quat;
pub use parts::{EyeSource, Smoothness, Track};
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
    // (the first test builds had OpenSeeFace too: their setting still reads)
    #[serde(alias = "OpenSeeFace")]
    MediaPipe,
    /// A tracking app or a phone, over the VMC protocol.
    Vmc,
}

impl TrackingSource {
    pub const ALL: [Self; 2] = [Self::MediaPipe, Self::Vmc];

    pub fn label(self) -> &'static str {
        match self {
            Self::MediaPipe => aurora_i18n::tr!("vtuber-source-webcam"),
            Self::Vmc => aurora_i18n::tr!("vtuber-source-app"),
        }
    }

    pub fn tip(self) -> &'static str {
        match self {
            Self::MediaPipe => aurora_i18n::tr!("vtuber-source-mediapipe-tip"),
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
    Off,
}

impl MouthSource {
    pub const ALL: [Self; 4] = [Self::Both, Self::Voice, Self::Camera, Self::Off];

    pub fn label(self) -> &'static str {
        match self {
            Self::Camera => aurora_i18n::tr!("vtuber-mouth-camera"),
            Self::Voice => aurora_i18n::tr!("vtuber-mouth-voice"),
            Self::Both => aurora_i18n::tr!("vtuber-mouth-both"),
            Self::Off => aurora_i18n::tr!("vtuber-off"),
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

/// Where the avatar is tracked.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Place {
    /// Alone in Avatar Studio, on its flat background.
    #[default]
    Studio,
    /// Where it stands, sits or walks in the world.
    World,
}

impl Place {
    pub const ALL: [Self; 2] = [Self::Studio, Self::World];

    pub fn label(self) -> &'static str {
        match self {
            Self::Studio => aurora_i18n::tr!("avatar-studio-title"),
            Self::World => aurora_i18n::tr!("vtuber-place-world"),
        }
    }

    pub fn tip(self) -> &'static str {
        match self {
            Self::Studio => aurora_i18n::tr!("vtuber-place-studio-tip"),
            Self::World => aurora_i18n::tr!("vtuber-place-world-tip"),
        }
    }
}

/// The shot of our avatar in the world for the camera for OBS, in front of
/// it: the studio's framings, with the feet of whoever sits or stands.
pub fn world_shot(subject: &crate::camera::second::Subject, framing: Framing, aspect: f32) -> crate::camera::second::Shot {
    let fov_y = 30f32.to_radians();
    let head = subject.head.z;
    let (centre, height) = match framing {
        Framing::Head => (head - 0.08, 0.62),
        Framing::Waist => (head - 0.38, 1.25),
        Framing::Full => {
            let top = head + 0.16;
            let feet = subject.feet.min(top - 0.3);
            ((top + feet) * 0.5, (top - feet) * 1.15)
        }
    };
    // (a narrow picture still holds the shoulders)
    let distance = height.max(0.6 / aspect.max(0.1)) * 0.5 / (fov_y * 0.5).tan();
    let front = glam::Vec3::new(subject.facing.x, subject.facing.y, 0.0).normalize_or(glam::Vec3::X);
    let target = glam::Vec3::new(subject.head.x, subject.head.y, centre);
    crate::camera::second::Shot {
        eye: target + front * distance,
        target,
        fov_y,
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub place: Place,
    pub source: TrackingSource,
    /// The port a VMC app sends to.
    pub vmc_port: u16,
    /// Listen to the local network too (a phone), not to this PC alone.
    pub vmc_network: bool,
    /// The webcam's id (`Device::id`); empty for the first one.
    pub camera: String,
    /// The webcam keeps its rate in dim light, for a darker picture.
    pub camera_full_speed: bool,
    /// Move like a mirror: raise the right hand, the avatar raises the hand
    /// on that side of the screen.
    pub mirror: bool,
    pub track: Track,
    pub eyes: EyeSource,
    pub background: Background,
    pub framing: Framing,
    pub smoothness: Smoothness,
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
    /// The size of the picture sent to OBS.
    pub camera_size: camera_out::Size,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            place: Place::Studio,
            source: TrackingSource::MediaPipe,
            vmc_port: vmc::DEFAULT_PORT,
            vmc_network: false,
            camera: String::new(),
            camera_full_speed: false,
            mirror: true,
            track: Track::default(),
            eyes: EyeSource::Camera,
            background: Background::Green,
            framing: Framing::Head,
            smoothness: Smoothness::default(),
            mouth: MouthSource::Both,
            voice_sensitivity: 1.0,
            voice_profile: None,
            still_torso: false,
            arm_depth: 0.6,
            arm_lengths: None,
            preview: true,
            camera_size: camera_out::Size::default(),
        }
    }
}

/// The person's neutral: their head as they sit facing the camera, the
/// expressions their resting face already shows, and how far their
/// shoulders are below their ears. "Recenter" takes it.
#[derive(Clone, Debug)]
pub struct Calibration {
    pub head: Quat,
    pub shapes: [f32; 52],
    /// None until the shoulders are seen.
    pub drop: Option<[f32; 2]>,
}

impl Default for Calibration {
    fn default() -> Self {
        Self {
            head: Quat::IDENTITY,
            shapes: [0.0; 52],
            drop: None,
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
    /// The last receiver, until its thread has let the port go.
    vmc_closing: Option<vmc::Closing>,
    /// The port to listen on, and whether to the network, once `vmc_closing` is done: a restart on the same
    /// port would find it still taken.
    vmc_waiting: Option<(u16, bool)>,
    /// The port and the network choice of the last start.
    vmc_asked: (u16, bool),
    /// The port's field is being typed in or dragged: not chosen yet.
    vmc_editing: bool,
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
    /// What the teaching has to say: the last vowel was too quiet.
    pub teaching_note: Option<&'static str>,
    /// The voice's level, for the window's meter.
    pub voice_level: f32,
    /// "Teach it my voice" under way.
    pub teaching: Option<Teaching>,
    /// The newest reading, filtered, and which reading it was.
    filtered: retarget::Targets,
    reading: Option<(u64, std::time::Instant)>,
    /// The demo's video in place of the webcam.
    pub video: Option<PathBuf>,
    /// The settings changed since they were last saved.
    pub unsaved: bool,
    /// The demo's tracking source (AURORA_DEMO_VTUBER_SOURCE), in place of
    /// the setting and never saved.
    pub demo_source: Option<TrackingSource>,
    /// The demo's eyes (AURORA_DEMO_VTUBER_EYES), the same way.
    pub demo_eyes: Option<EyeSource>,
    /// The one section the demo opens (AURORA_DEMO_VTUBER_PAGE).
    pub demo_section: Option<usize>,
    /// The demo's place (AURORA_DEMO_VTUBER_PLACE), the same way.
    pub demo_place: Option<Place>,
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
    joints: Option<Arc<retarget::Joints>>,
    /// Where the avatar is tracked now, for the window: in a studio that is
    /// open, whatever the setting.
    pub place: Place,
    /// The camera for OBS in the world.
    pub world_camera: crate::camera::second::SecondCamera,
    /// Where it was in its last picture, while it is on.
    pub world_camera_eye: Option<glam::Vec3>,
    /// The avatar's shape as captured without our layer.
    pub base: Option<Arc<SubjectPose>>,
    /// Frames to leave the avatar untouched before capturing its shape.
    pub base_wait: u8,
    /// The framing asked of the studio's camera, once it is known.
    pub framed: Option<Framing>,
    pub preview: Option<(u64, egui::TextureHandle)>,
    /// The page the window shows.
    pub page: ui::Page,
    /// The avatar's picture, sent to OBS as a webcam.
    pub camera_out: camera_out::CameraOut,
}

impl Vtuber {
    pub fn running(&self) -> bool {
        self.tracker.is_some() || self.vmc.is_some() || self.vmc_waiting.is_some()
    }

    /// The receiver listens where the settings no longer say: it is to start
    /// again, once the port is chosen.
    fn vmc_moved(&self, settings: &Settings) -> bool {
        (self.vmc.is_some() || self.vmc_waiting.is_some())
            && !self.vmc_editing
            && self.source(settings) == TrackingSource::Vmc
            && self.vmc_asked != (settings.vmc_port, settings.vmc_network)
    }

    /// The VMC app's state: listening on which port, and when it last sent.
    pub fn vmc_state(&self) -> Option<(u16, std::sync::Arc<vmc::State>)> {
        self.vmc.as_ref().map(|r| (r.port, r.latest()))
    }

    pub fn status(&self) -> Option<Status> {
        self.tracker.as_ref().map(Tracker::status)
    }

    /// The microphone, when the mouth follows the voice.
    pub fn open_voice(&mut self, settings: &Settings, microphone: &str) {
        // the teaching's microphone gives way to the tracking's
        self.cancel_teaching();
        self.voice = settings.mouth.voice().then(|| {
            let mut v = voice::Voice::open(microphone);
            v.analysis.profile = settings.voice_profile.clone();
            v
        });
    }

    /// `microphone`: the voice settings' input device (empty: the system's).
    pub fn start(&mut self, settings: &Settings, microphone: &str) {
        self.open_voice(settings, microphone);
        self.shown = retarget::Shown::default();
        self.smoother = Default::default();
        self.filtered = Default::default();
        self.reading = None;
        self.base = None;
        self.base_wait = 3;
        self.framed = None;
        self.vmc_error = None;
        let chosen = self.source(settings);
        if chosen == TrackingSource::Vmc {
            self.vmc_asked = (settings.vmc_port, settings.vmc_network);
            self.vmc_waiting = Some(self.vmc_asked);
            self.open_vmc();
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
        let parts = settings.trackers();
        log::info!("vtuber: tracking started ({parts:?}, mirror {})", settings.mirror);
        self.tracker = Some(Tracker::start(source, parts, settings.mirror, settings.camera_full_speed));
        self.recenter_at = Some(Instant::now() + Duration::from_millis(1200));
        self.recenter_auto = true;
    }

    /// What tracks: the setting, or the demo's own for its run.
    pub fn source(&self, settings: &Settings) -> TrackingSource {
        self.demo_source.unwrap_or(settings.source)
    }

    /// Where the tracking was asked for: the setting, or the demo's own.
    pub fn asked_place(&self, settings: &Settings) -> Place {
        self.demo_place.unwrap_or(settings.place)
    }

    /// Everything let go: the tracking, and the camera for OBS.
    pub fn close(&mut self) {
        self.stop();
        self.camera_out.stop();
    }

    pub fn stop(&mut self) {
        self.cancel_teaching();
        self.voice = None;
        self.voice_level = 0.0;
        let receiver = self.vmc.take();
        if let Some(r) = &receiver {
            self.vmc_closing = Some(r.closing());
        }
        if self.tracker.take().is_some() | receiver.is_some() | self.vmc_waiting.take().is_some() {
            log::info!("vtuber: tracking stopped");
        }
        self.preview = None;
    }

    /// Opens the VMC port asked for, once the last receiver has let it go.
    fn open_vmc(&mut self) {
        let Some((port, network)) = self.vmc_waiting else { return };
        if self.vmc_closing.as_ref().is_some_and(|c| !c.done()) {
            return;
        }
        self.vmc_closing = None;
        self.vmc_waiting = None;
        match vmc::Receiver::start(port, network) {
            Ok(r) => self.vmc = Some(r),
            Err(e) => {
                log::warn!("vtuber: VMC: {e}");
                self.vmc_error = Some(e);
            }
        }
    }

    pub fn set_mirror(&self, mirror: bool) {
        if let Some(t) = &self.tracker {
            t.set_mirror(mirror);
        }
    }

    pub fn set_full_speed(&self, on: bool) {
        if let Some(t) = &self.tracker {
            t.set_full_speed(on);
        }
    }

    /// The webcam being read cannot keep its rate in dim light.
    pub fn full_speed_refused(&self) -> bool {
        self.tracker.as_ref().is_some_and(Tracker::full_speed_refused)
    }

    pub fn tracked(&self) -> Option<Tracked> {
        self.tracker.as_ref().map(Tracker::latest)
    }

    /// Take the neutral from the next picture with a face.
    pub fn recenter(&mut self) {
        self.recenter_at = Some(Instant::now());
        // the head's distance now is the one not leaning
        self.depth.recenter();
        self.calibration.drop = None;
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
    /// `camera`: where the camera that shows the avatar is, from the
    /// avatar's eyes in its own axes.
    pub fn update(&mut self, settings: &Settings, camera: Option<glam::Vec3>, dt: f32) -> bool {
        self.open_vmc();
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
                self.calibration = Calibration {
                    head,
                    shapes,
                    drop: targets.drop,
                };
                self.recenter_at = None;
                log::info!("vtuber: recentered");
            }
            if self.calibration.drop.is_none() {
                self.calibration.drop = targets.drop;
            }
            self.filtered = self.smoother.smooth(targets, since, &settings.smoothness);
        }
        let mut targets = self.filtered.clone();
        settings.leave_out(&mut targets);
        if settings.mouth.voice()
            && let Some(v) = &mut self.voice
        {
            v.analysis.sensitivity = settings.voice_sensitivity;
            let mouth = v.update();
            self.voice_level = v.analysis.level;
            targets.still.eyes |= targets.shapes.is_none();
            targets.still.expressions |= targets.shapes.is_none();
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
        let camera = camera.filter(|_| settings.eyes == EyeSource::Viewer);
        self.shown.look(camera, settings.smoothness.eyes, dt);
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
        let own_microphone = self.voice.is_none();
        if own_microphone {
            self.voice = Some(voice::Voice::open(microphone));
        }
        self.teaching_note = None;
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
            self.teaching_note = None;
            if let Some(v) = &mut self.voice {
                v.analysis.recording = None;
            }
            if t.own_microphone {
                self.voice = None;
            }
        }
    }

    /// One frame of the teaching: the steps move on with time; at the end,
    /// the voice's profile to keep.
    pub fn teach(&mut self) -> Option<voice::VoiceProfile> {
        let teaching = self.teaching.as_mut()?;
        let v = self.voice.as_mut()?;
        if teaching.own_microphone {
            v.update();
        }
        self.voice_level = v.analysis.level;
        if !v.listening() {
            // the step is measured from when the microphone can hear it
            teaching.since = Instant::now();
            return None;
        }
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
                self.teaching_note = None;
            }
            // too little voice: the same vowel again
            None => self.teaching_note = Some(aurora_i18n::tr!("vtuber-teach-louder")),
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
        self.teaching_note = None;
        if own {
            self.voice = None;
        }
        Some(profile)
    }

    /// The microphone is wanted and sends nothing.
    pub fn microphone_missing(&self) -> bool {
        self.voice.as_ref().is_some_and(voice::Voice::missing)
    }

    /// The pose to draw on our avatar, once its shape is captured.
    pub fn pose(&mut self, rig: &crate::scene::anim::Rig) -> Option<Arc<SubjectPose>> {
        let base = self.base.clone()?;
        let pose = retarget::apply(rig, &self.joints(rig), &base, &self.shown);
        pose.valid(rig).then(|| Arc::new(pose))
    }

    /// What to lay over our avatar's animation in the world.
    pub fn layer(&mut self, rig: &crate::scene::anim::Rig) -> Arc<retarget::Layer> {
        // back in the studio, the shape is captured and framed again
        self.base = None;
        self.base_wait = 3;
        self.framed = None;
        Arc::new(retarget::Layer {
            joints: self.joints(rig),
            shown: self.shown.clone(),
        })
    }

    fn joints(&mut self, rig: &crate::scene::anim::Rig) -> Arc<retarget::Joints> {
        match &self.joints {
            Some(joints) if joints.fits(rig) => joints.clone(),
            _ => {
                let joints = Arc::new(retarget::Joints::find(rig));
                self.joints = Some(joints.clone());
                joints
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn teaching(own_microphone: bool) -> Teaching {
        Teaching {
            step: 2,
            since: Instant::now(),
            vowels: vec![vec![0.0]],
            own_microphone,
            microphone: String::new(),
        }
    }

    #[test]
    fn the_world_shot_faces_the_avatar_and_holds_its_framing() {
        let subject = crate::camera::second::Subject {
            head: glam::Vec3::new(10.0, 20.0, 31.6),
            eyes: None,
            facing: glam::Vec3::Y,
            feet: 30.0,
        };
        let mut last = 0.0;
        for framing in Framing::ALL {
            let shot = world_shot(&subject, framing, 16.0 / 9.0);
            let back = shot.eye - shot.target;
            assert!(back.normalize().dot(glam::Vec3::Y) > 0.999, "{framing:?}");
            // each framing stands farther than the one before
            assert!(back.length() > last, "{framing:?}");
            last = back.length();
            // the top of the head is in the picture
            let half = back.length() * (shot.fov_y * 0.5).tan();
            assert!(shot.target.z + half > subject.head.z + 0.15, "{framing:?}");
        }
        let full = world_shot(&subject, Framing::Full, 16.0 / 9.0);
        let half = (full.eye - full.target).length() * (full.fov_y * 0.5).tan();
        assert!(full.target.z - half < subject.feet);
    }

    #[test]
    fn stopping_ends_the_teaching() {
        // logging out goes through here too
        for own in [false, true] {
            let mut v = Vtuber {
                teaching: Some(teaching(own)),
                ..Default::default()
            };
            v.stop();
            assert!(v.teaching.is_none());
        }
    }

    #[test]
    fn the_teaching_waits_for_the_microphone() {
        let (mut feed, mic) = aurora_audio::MicCapture::virtual_input();
        let mut v = Vtuber {
            teaching: Some(teaching(true)),
            voice: Some(voice::Voice::listen_to(mic)),
            ..Default::default()
        };
        let quiet_over = |v: &mut Vtuber| {
            let t = v.teaching.as_mut().expect("teaching");
            t.step = 0;
            t.since = Instant::now().checked_sub(Teaching::QUIET).expect("uptime");
            assert!(v.teach().is_none());
            v.teaching.as_ref().expect("teaching").step
        };
        assert_eq!(quiet_over(&mut v), 0);
        feed.push(&[0.0; 4800]);
        assert_eq!(quiet_over(&mut v), 1);
    }

    #[test]
    fn a_vmc_restart_on_the_same_port_listens_again() {
        // a port free now
        let port = std::net::UdpSocket::bind(("127.0.0.1", 0))
            .and_then(|s| s.local_addr())
            .expect("a free port")
            .port();
        let settings = Settings {
            source: TrackingSource::Vmc,
            vmc_port: port,
            mouth: MouthSource::Camera,
            ..Default::default()
        };
        let mut v = Vtuber::default();
        v.start(&settings, "");
        assert!(v.vmc.is_some(), "{:?}", v.vmc_error);
        v.stop();
        v.start(&settings, "");
        assert!(v.running());
        let until = Instant::now() + Duration::from_secs(10);
        while v.vmc.is_none() && v.vmc_error.is_none() && Instant::now() < until {
            v.update(&settings, None, 0.01);
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(v.vmc_error, None);
        assert!(v.vmc.is_some());
    }
}

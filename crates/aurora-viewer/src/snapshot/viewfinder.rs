// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/llfloatersnapshot.cpp, newview/llfloatersnapshot.h
//     Copyright (C) 2016, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! The photo viewfinder's logic (the interface is `ui::viewfinder`, the
//! frames `app::viewfinder`): how much of the overlay shows, the
//! autofocus that hunts past the subject, comes back and locks like a
//! camera's contrast detection, the zone the lens keeps sharp, the
//! distance and exposure scales, and the settings kept between sessions.
//! A camera's behaviour, not the Legacy Viewer's: its snapshot floater has
//! no viewfinder.

use serde::{Deserialize, Serialize};

/// The closest a lens focuses (the photo window's manual distance starts
/// there too): nearer, the autofocus fails.
pub const MIN_FOCUS: f32 = 0.3;
/// The distance taken when nothing is under the AF point (the sky): far
/// enough to be infinity for any lens.
pub const FAR: f32 = 1000.0;
/// Distances from here are shown as infinity.
pub const INFINITY: f32 = 100.0;
/// The photo window's manual distance slider ends here (m); farther is
/// infinity for the lens (`PhotoDof::sanitize`).
pub const MANUAL_FAR: f32 = 200.0;

/// The manual distance a click in MF takes from the pick under the
/// reticle: the scene distance, `MANUAL_FAR` when nothing is under the
/// point (the sky, `FAR`) or the pick is not a number, kept in the
/// slider's range (`MIN_FOCUS` to `MANUAL_FAR`). Firestorm's depth of
/// field focuses the point clicked the same way (CameraDoFFocus).
pub fn manual_distance_from_pick(distance: f32) -> f32 {
    if !distance.is_finite() {
        return MANUAL_FAR;
    }
    distance.clamp(MIN_FOCUS, MANUAL_FAR)
}

/// The apertures the dial steps through: every third of a stop of the
/// photo's lens (`dof::PHOTO_F_NUMBER`), as engraved on one, a whole stop
/// every third place.
pub const STOPS: [f32; 49] = [
    0.5, 0.56, 0.63, 0.7, 0.8, 0.9, 1.0, 1.1, 1.2, 1.4, 1.6, 1.8, 2.0, 2.2, 2.5, 2.8, 3.2, 3.5, 4.0, 4.5, 5.0, 5.6, 6.3, 7.1, 8.0, 9.0,
    10.0, 11.0, 13.0, 14.0, 16.0, 18.0, 20.0, 22.0, 25.0, 29.0, 32.0, 36.0, 40.0, 45.0, 51.0, 57.0, 64.0, 72.0, 81.0, 90.0, 102.0, 114.0,
    128.0,
];
/// The focal lengths of the keys 1 to 5 (mm, full frame).
pub const FOCAL_PRESETS: [f32; 5] = [24.0, 35.0, 50.0, 85.0, 135.0];
/// The exposure scale's reach, in stops either side of Preferences'.
pub const EV_RANGE: f32 = 2.0;
/// A circle of confusion up to this many pixels of the window still looks
/// sharp: the depth of field shown on the scale.
pub const SHARP_COC: f32 = 1.5;
/// Bins of the luminance histogram (`aurora_render::HISTOGRAM_BINS`).
pub const HISTOGRAM_BINS: usize = aurora_render::HISTOGRAM_BINS;

/// How much of the overlay shows (a camera's DISP button).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Display {
    /// Everything: the top bar, the light, the histogram, the level.
    #[default]
    Full,
    /// The bottom bar, the AF point and the dock.
    Essential,
    /// The picture alone; the AF point only while it focuses.
    Hidden,
}

impl Display {
    pub fn next(self) -> Display {
        match self {
            Display::Full => Display::Essential,
            Display::Essential => Display::Hidden,
            Display::Hidden => Display::Full,
        }
    }
}

/// Where the autofocus looks: the face of the avatar under the AF point,
/// or the point itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum AfArea {
    #[default]
    Avatar,
    Point,
}

/// The colour of the sharp edges in manual focus (focus peaking).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Peaking {
    #[default]
    White,
    Red,
    Yellow,
    Off,
}

impl Peaking {
    pub const ALL: [Peaking; 4] = [Peaking::White, Peaking::Red, Peaking::Yellow, Peaking::Off];
}

/// The sounds of the viewfinder: the focus beep and the shutter
/// (`Settings::sound`, PlayModeUISndSnapshot) are switched together.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sounds {
    BeepAndShutter,
    Shutter,
    None,
}

impl Sounds {
    pub const ALL: [Sounds; 3] = [Sounds::BeepAndShutter, Sounds::Shutter, Sounds::None];

    pub fn of(beep: bool, shutter: bool) -> Sounds {
        match (beep, shutter) {
            (_, false) => Sounds::None,
            (true, true) => Sounds::BeepAndShutter,
            (false, true) => Sounds::Shutter,
        }
    }

    /// (beep, shutter)
    pub fn split(self) -> (bool, bool) {
        match self {
            Sounds::BeepAndShutter => (true, true),
            Sounds::Shutter => (false, true),
            Sounds::None => (false, false),
        }
    }
}

/// When the on-screen controls show (the lens rings, the AF choices, the
/// camera pad): for the people who would rather not learn the shortcuts,
/// which stay.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum OnScreen {
    #[default]
    Always,
    /// When the pointer comes near the bottom of the screen or the pad.
    Hover,
    /// The keyboard and the wheel only.
    Hidden,
}

impl OnScreen {
    pub const ALL: [OnScreen; 3] = [OnScreen::Always, OnScreen::Hover, OnScreen::Hidden];
}

/// The self-timer's delays (seconds; 0: off).
pub const TIMERS: [u8; 3] = [0, 2, 10];

/// The tilt's reach either side (degrees): the camera turns upside down.
pub const ROLL_MAX: f32 = 180.0;
/// The tilt's detents (degrees) and how far they hold: straight, and a
/// quarter turn either way.
const ROLL_DETENTS: [(f32, f32); 3] = [(0.0, 1.2), (-90.0, 2.0), (90.0, 2.0)];
/// The tilt slider's slope at its middle, as a share of a straight one: a
/// few degrees stay easy to set, and the ends still reach `ROLL_MAX`.
const ROLL_FINE: f32 = 0.3;

/// The tilt at `t` of the slider (−1 to 1): finer near the middle, held at
/// the detents, by half degrees.
pub fn roll_of_slider(t: f32) -> f32 {
    let t = t.clamp(-1.0, 1.0);
    let r = ROLL_MAX * t * (ROLL_FINE + (1.0 - ROLL_FINE) * t.abs());
    let r = ROLL_DETENTS.iter().find(|(d, hold)| (r - d).abs() < *hold).map_or(r, |(d, _)| *d);
    (r * 2.0).round() / 2.0
}

/// Where `roll` sits on the slider (−1 to 1), the inverse of
/// `roll_of_slider`.
pub fn slider_of_roll(roll: f32) -> f32 {
    let x = (roll.abs() / ROLL_MAX).min(1.0);
    let a = 1.0 - ROLL_FINE;
    let t = (-ROLL_FINE + (ROLL_FINE * ROLL_FINE + 4.0 * a * x).sqrt()) / (2.0 * a);
    t.copysign(roll)
}

/// The tilt after a notch of the wheel (Ctrl + Shift): a degree.
pub fn step_roll(roll: f32, dir: i32) -> f32 {
    (roll.round() + dir.signum() as f32).clamp(-ROLL_MAX, ROLL_MAX)
}

/// The tilt typed in its field: "12,5", "−3°", "+90" (the minus sign the
/// field writes, or a hyphen), by tenths of a degree, within `ROLL_MAX`;
/// None when it is not a number.
pub fn parse_tilt(text: &str) -> Option<f64> {
    let t = text
        .trim()
        .trim_end_matches(|c: char| c == '°' || c.is_whitespace())
        .replace('−', "-");
    let v = aurora_i18n::parse_number(t.strip_prefix('+').unwrap_or(&t))?;
    v.is_finite()
        .then(|| ((v * 10.0).round() / 10.0).clamp(-f64::from(ROLL_MAX), f64::from(ROLL_MAX)))
}

/// How far (metres) the avatar may move from where it stood when the view
/// was kept before the view is dropped (#4604). The kept framing is there to
/// survive a trip out of the photo mode to change a setting; once the avatar
/// has walked or flown away, the photo mode opens on the camera as it is,
/// on the avatar, as the Legacy Viewer's snapshot floater always does (it
/// never moves the camera: `LLFloaterSnapshot`, indra/newview/
/// llfloatersnapshot.cpp). 4 m tolerates what a pose does in place (sitting
/// down, standing up, a pose ball's offset, a nudge) but not a few steps
/// away, after which the old framing points at the old spot.
pub const KEPT_VIEW_MOVE_MAX: f64 = 4.0;

/// The view the viewfinder had when it last closed, taken back at the next
/// opening of the session, like its tilt (the human's request, 2026-11-18:
/// leaving the photo mode to change a setting lost the framing), as long as
/// the avatar has not moved away (`KEPT_VIEW_MOVE_MAX`) and the camera is
/// available for restoration (`restore`, #5098, #6239, #6185). In global metres
/// (`camera::presets::to_global`), so that it holds across a region
/// crossing.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct KeptView {
    pub eye: [f64; 3],
    pub at: [f64; 3],
    /// Where the avatar stood when the view was kept.
    pub avatar: [f64; 3],
    /// The photo's field of view (radians).
    pub fov: f32,
    /// The free camera flew it: the next opening flies it again.
    pub free: bool,
    /// The object the avatar sat on when the view was kept.
    pub seat: Option<uuid::Uuid>,
}

impl KeptView {
    /// The camera and the point it looks at, in the render space of the
    /// main region at `origin`; None when the avatar, now at `avatar`, has
    /// moved more than `KEPT_VIEW_MOVE_MAX` from where it stood (the view
    /// frames the old spot), when the view is more than `reach` metres from
    /// the avatar (the scene there is not loaded, as for a place preset) or
    /// when the view is broken.
    pub fn back(&self, origin: (u32, u32), avatar: glam::Vec3, reach: f32) -> Option<(glam::Vec3, glam::Vec3)> {
        let eye = crate::camera::presets::from_global(origin, self.eye);
        let at = crate::camera::presets::from_global(origin, self.at);
        let sound = eye.is_finite() && at.is_finite() && eye.distance_squared(at) > 1e-6;
        let now = crate::camera::presets::to_global(origin, avatar);
        let moved = (0..3).map(|i| (now[i] - self.avatar[i]).powi(2)).sum::<f64>().sqrt();
        // (a NaN position fails the comparison: the view is dropped)
        let stayed = moved <= KEPT_VIEW_MOVE_MAX;
        (sound && stayed && eye.distance(avatar) <= reach).then_some((eye, at))
    }

    /// The camera is already at this view (to the centimetre): taking it back
    /// would only unlock the avatar's camera from its avatar.
    pub fn shown(eye: glam::Vec3, at: glam::Vec3, eye_now: glam::Vec3, at_now: glam::Vec3) -> bool {
        eye.distance(eye_now) < 0.01 && at.distance(at_now) < 0.01
    }

    /// The view to put back when the photo mode opens, or None when the
    /// camera stays where it is.
    ///
    /// With Keep the framing enabled, ordinary camera movement between
    /// openings does not discard the saved composition (#6239, #6185).
    /// A locked vehicle or scripted camera is not replaced, because
    /// `set_view` would unlock it (#5098), unless the shot was composed on
    /// the seat the avatar is still on: composing it there had already taken
    /// that camera's place, and refusing it lost every shot taken on a
    /// vehicle or a pose stand with a camera of its own (#6937). Escape gives
    /// the seat's camera back. A temporary owner (`OpenView::owned`) retains
    /// its view and lens, even on the saved shot.
    pub fn restore(&self, origin: (u32, u32), avatar: glam::Vec3, reach: f32, open: OpenView) -> Option<(glam::Vec3, glam::Vec3)> {
        let same_seat = self.seat.is_some() && self.seat == open.seat;
        if open.owned || (open.locked && !same_seat) {
            return None;
        }
        self.back(origin, avatar, reach)
    }
}

/// Where the camera is as the photo mode opens.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct OpenView {
    /// A vehicle's sit camera or a scripted follow camera holds the view.
    pub locked: bool,
    /// The object the avatar sits on now.
    pub seat: Option<uuid::Uuid>,
    /// A temporary owner has the view: the joystick flycam, the Director,
    /// Avatar Studio, an outfit's portrait, or RLVa.
    pub owned: bool,
}

impl OpenView {
    pub(crate) fn current(camera: &crate::camera::Camera, scripted: bool, temporary_owner: bool, rlva: &crate::world::rlva::Rlva) -> Self {
        Self {
            locked: camera.photo_camera_locked(scripted),
            seat: camera.seat(),
            owned: camera.photo_camera_flycam()
                || camera.photo_framing_external_view()
                || temporary_owner
                || rlva.camera_preset_locked(uuid::Uuid::nil())
                || rlva.camera_value("setcam_fov").is_some(),
        }
    }

    /// The view is not the user's composition to keep. On a seat it is,
    /// even over the seat's own camera (#6937): `KeptView::seat` then keeps
    /// the shot to that seat.
    pub(crate) fn held(self) -> bool {
        self.owned || (self.locked && self.seat.is_none())
    }
}

/// Escape with the photo window closed, and the Director not flying, is the
/// normal camera reset. Spending that key to park a leftover free camera
/// glided back to the last shot and the reset never ran (#5098). The open
/// window still ends its own free camera, and the Director keeps its flight.
pub fn escape_resets_camera(snapshot_open: bool, director_free: bool) -> bool {
    !snapshot_open && !director_free
}

/// The tilt to take back at an opening: the one the viewfinder closed on
/// (`roll_kept`), with the view it closed on only (`view_back`: a view
/// dropped because the avatar moved away, #4604, takes its tilt with it).
/// Whatever the camera controls did to the normal camera meanwhile
/// (`roll_now`), the shot is the one composed, level included, as its
/// position is (#6239). None: the roll stays as it is.
pub fn tilt_back(view_back: bool, roll_now: f32, roll_kept: f32) -> Option<f32> {
    (view_back && roll_now != roll_kept).then_some(roll_kept)
}

/// The viewfinder's settings kept between sessions (the rest of the photo
/// is `snapshot::Settings`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Prefs {
    pub display: Display,
    pub area: AfArea,
    pub peaking: Peaking,
    /// The two beeps when the focus locks.
    pub beep: bool,
    /// The list of the controls, under the light (display Full).
    pub hints: bool,
    /// The on-screen controls.
    pub controls: OnScreen,
    /// The camera pad shows (off at first: less on the picture).
    pub pad: bool,
    /// The self-timer (seconds, one of `TIMERS`).
    pub timer: u8,
    /// The depth of field was turned on at the viewfinder's first opening
    /// (it used to be off by default, and every profile saved it so).
    pub dof_defaulted: bool,
    /// Where the photo reel's tray was moved: its top left in fractions of
    /// the screen (None: bottom left).
    pub reel_at: Option<[f32; 2]>,
    /// The next opening of the session takes back the framing it closed on
    /// (`KeptView` and the tilt). Off: every opening starts from the
    /// camera as it is, level, as before the framing was kept (the human's
    /// request, 2026-11-22).
    pub keep_framing: bool,
    /// Where the filters panel was moved: its top left in fractions of the
    /// screen (None: left of the dock). Its top stays there: it grows and
    /// shrinks from its bottom.
    pub filters_at: Option<[f32; 2]>,
    /// The dock's buttons hidden from its right-click menu, by name
    /// (`ui::viewfinder::dock`). Empty: every one shows. Only what is hidden is
    /// kept, so that a button added later shows; a name this build does not
    /// know stays.
    pub hidden_buttons: std::collections::BTreeSet<String>,
}

impl Default for Prefs {
    fn default() -> Self {
        Prefs {
            display: Display::Full,
            area: AfArea::Avatar,
            peaking: Peaking::White,
            beep: true,
            hints: true,
            controls: OnScreen::Always,
            pad: false,
            timer: 0,
            dof_defaulted: false,
            reel_at: None,
            keep_framing: true,
            filters_at: None,
            hidden_buttons: Default::default(),
        }
    }
}

/// What the autofocus is doing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    /// Waiting for a click or the shutter.
    Idle,
    /// Looking for the subject (about a third of a second).
    Hunt,
    /// Sharp and held (AF-S).
    Lock,
    /// Too close: nothing changes, no photo.
    Fail,
    /// Following the pointer (AF-C).
    Track,
    /// Set by hand (MF).
    Manual,
}

/// What a frame of the autofocus tells the app.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Event {
    Locked,
    Failed,
}

/// The hunt: past the subject, back short of it, then on it (seconds from
/// the start, and the distance at that time as a factor of the target).
const HUNT_PAST: f32 = 0.15;
const HUNT_BACK: f32 = 0.30;
const HUNT_LOCK: f32 = 0.36;
/// The failed hunt lasts a little longer, then blinks this long.
const FAIL_AT: f32 = 0.41;
const FAIL_BLINK: f32 = 1.5;
/// The scale and the distance under the AF point stay after a lock.
const RECENT: f32 = 2.1;
/// How far from the locked distance (a share of it) the subject under the
/// AF point is still the one held.
const HOLD: f32 = 0.05;

/// The autofocus of the viewfinder: in AF-S a click (or the shutter
/// half-pressed) starts a hunt that ends locked on the subject, or failed
/// when it is closer than the lens can focus. Times are seconds of any
/// clock that only goes forward (egui's).
#[derive(Debug, Clone)]
pub struct Autofocus {
    pub phase: Phase,
    /// The distance the lens is at now (m).
    distance: f32,
    from: f32,
    target: f32,
    past: f32,
    back: f32,
    started: f64,
    /// Until then the scale and the distance stay up after a lock.
    recent_until: f64,
    /// The last frame the lens followed its subject.
    followed: f64,
}

impl Default for Autofocus {
    fn default() -> Self {
        Autofocus {
            phase: Phase::Idle,
            distance: 16.0,
            from: 16.0,
            target: 16.0,
            past: 16.0,
            back: 16.0,
            started: 0.0,
            recent_until: 0.0,
            followed: 0.0,
        }
    }
}

/// `t` of the way from `a` to `b`, in dioptres.
fn lerp_dioptre_linear(a: f32, b: f32, t: f32) -> f32 {
    let (ia, ib) = (1.0 / a.max(1e-3), 1.0 / b.max(1e-3));
    1.0 / (ia + (ib - ia) * t.clamp(0.0, 1.0)).max(1.0 / FAR)
}

/// Between two distances, in dioptres: a lens moves evenly in 1/d, so the
/// far end is not crossed in a blink and the near end in an age.
fn lerp_dioptre(a: f32, b: f32, t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    let t = t * t * (3.0 - 2.0 * t);
    let (ia, ib) = (1.0 / a.max(1e-3), 1.0 / b.max(1e-3));
    1.0 / (ia + (ib - ia) * t).max(1.0 / FAR)
}

impl Autofocus {
    /// The distance the lens is at (m).
    pub fn distance(&self) -> f32 {
        self.distance
    }

    /// Start a hunt towards `target` (m; `FAR` for nothing under the
    /// point).
    pub fn hunt(&mut self, target: f32, now: f64) {
        let from = self.distance;
        let target = if target.is_finite() { target.clamp(0.01, FAR) } else { FAR };
        let away = from < target;
        let (past, back) = if target < MIN_FOCUS {
            (MIN_FOCUS, 0.7)
        } else if target >= FAR {
            (FAR, 45.0)
        } else if away {
            ((target * 1.7).min(FAR), target * 0.86)
        } else {
            ((target * 0.6).max(MIN_FOCUS), target * 1.16)
        };
        *self = Autofocus {
            phase: Phase::Hunt,
            distance: from,
            from,
            target,
            past,
            back,
            started: now,
            recent_until: self.recent_until,
            followed: now,
        };
    }

    /// Locked on a subject that moves (or a camera that does): the lens
    /// follows its distance, eased in dioptres, without a new hunt.
    pub fn follow(&mut self, target: f32, now: f64) {
        let dt = ((now - self.followed) as f32).clamp(0.0, 0.1);
        self.followed = now;
        if self.phase != Phase::Lock || !target.is_finite() {
            return;
        }
        let target = target.clamp(MIN_FOCUS, FAR);
        let k = 1.0 - (-dt * 12.0).exp();
        self.distance = lerp_dioptre_linear(self.distance, target, k);
        self.target = target;
    }

    /// The same towards where it was going: the subject is not to be measured in
    /// this frame.
    pub fn go_on(&mut self, now: f64) {
        self.follow(self.target, now);
    }

    /// Follow `target` without a hunt (AF-C; the lens's own transition
    /// smooths it).
    pub fn track(&mut self, target: f32, now: f64) {
        if target.is_finite() {
            self.distance = target.clamp(MIN_FOCUS, FAR);
        }
        self.phase = Phase::Track;
        self.recent_until = now + f64::from(RECENT);
    }

    /// Set by hand (MF).
    pub fn manual(&mut self, distance: f32) {
        self.distance = distance.clamp(MIN_FOCUS, FAR);
        self.phase = Phase::Manual;
    }

    /// Locked, and `target` (m) is the subject it holds: within a few
    /// percent of its distance, what a small move of the camera or the
    /// subject leaves.
    pub fn holds(&self, target: f32) -> bool {
        self.phase == Phase::Lock && target.is_finite() && (target.clamp(MIN_FOCUS, FAR) - self.distance).abs() <= self.distance * HOLD
    }

    /// The lock kept by a new press: the scale and the distance show again.
    pub fn confirm(&mut self, now: f64) {
        if self.phase == Phase::Lock {
            self.recent_until = now + f64::from(RECENT);
        }
    }

    /// Back to waiting, the lens where it is.
    pub fn idle(&mut self) {
        self.phase = Phase::Idle;
    }

    /// The scale and the distance under the point are still shown.
    pub fn recent(&self, now: f64) -> bool {
        now < self.recent_until
    }

    /// Seconds since the phase began (the hunt, the lock, the failure):
    /// what the AF point's animation follows.
    pub fn phase_time(&self, now: f64) -> f32 {
        let t = (now - self.started) as f32;
        match self.phase {
            Phase::Lock => t - HUNT_LOCK,
            Phase::Fail => t - FAIL_AT,
            _ => t,
        }
    }

    /// One frame at `now`: the lens's distance moves along the hunt, which
    /// ends locked or failed.
    pub fn update(&mut self, now: f64) -> Option<Event> {
        let t = (now - self.started) as f32;
        match self.phase {
            Phase::Hunt if self.target < MIN_FOCUS => {
                if t < HUNT_PAST {
                    self.distance = lerp_dioptre(self.from, self.past, t / HUNT_PAST);
                } else if t < HUNT_BACK {
                    self.distance = lerp_dioptre(self.past, self.back, (t - HUNT_PAST) / (HUNT_BACK - HUNT_PAST));
                } else if t < FAIL_AT {
                    self.distance = lerp_dioptre(self.back, MIN_FOCUS, (t - HUNT_BACK) / (FAIL_AT - HUNT_BACK));
                } else {
                    // the lens goes back where it was
                    self.distance = self.from;
                    self.phase = Phase::Fail;
                    return Some(Event::Failed);
                }
                None
            }
            Phase::Hunt => {
                if t < HUNT_PAST {
                    self.distance = lerp_dioptre(self.from, self.past, t / HUNT_PAST);
                } else if t < HUNT_BACK {
                    self.distance = lerp_dioptre(self.past, self.back, (t - HUNT_PAST) / (HUNT_BACK - HUNT_PAST));
                } else if t < HUNT_LOCK {
                    self.distance = lerp_dioptre(self.back, self.target, (t - HUNT_BACK) / (HUNT_LOCK - HUNT_BACK));
                } else {
                    self.distance = self.target;
                    self.phase = Phase::Lock;
                    self.recent_until = now + f64::from(RECENT);
                    return Some(Event::Locked);
                }
                None
            }
            Phase::Fail if t > FAIL_AT + FAIL_BLINK => {
                self.phase = Phase::Idle;
                None
            }
            _ => None,
        }
    }
}

/// The nearest and farthest distances the lens keeps sharp (a circle
/// under `SHARP_COC` pixels), for `coc_scale` the circle in pixels for
/// (s - z) / z at the focus `focus` (`dof::coc_scale`). The far limit is
/// `FAR` past the hyperfocal distance.
pub fn sharp_range(coc_scale: f32, focus: f32) -> (f32, f32) {
    let k = coc_scale.max(1e-6);
    let near = k * focus / (k + SHARP_COC);
    let far = if k > SHARP_COC { k * focus / (k - SHARP_COC) } else { FAR };
    (near, far.min(FAR))
}

/// The group focus (Shift + click on avatars, AF-S): every face held stays
/// sharp. A camera would stop down until the group fits in its depth of
/// field, and lose the background's blur; here the renderer keeps a zone
/// sharp from the nearest face to the farthest
/// (`aurora_render::DepthOfField::focus_far`) and blurs beyond each end at
/// the aperture chosen.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Zone {
    /// Where the lens focuses (m): the zone's middle in dioptres, where a
    /// lens splits the depth between the two ends.
    pub middle: f32,
    /// The zone's ends as shares of `middle`: the lens hunts and follows
    /// the middle and the zone moves with it, so the picture pumps through
    /// the hunt as with one subject, then sits on the faces once locked.
    pub near: f32,
    pub far: f32,
}

impl Zone {
    /// The zone's ends (m) with the lens at `distance`.
    pub fn at(&self, distance: f32) -> (f32, f32) {
        (distance * self.near, distance * self.far)
    }
}

/// The zone holding the faces at `distances` (m along the view axis); None
/// under two faces (a single subject is a single plane).
pub fn group_zone(distances: &[f32]) -> Option<Zone> {
    let mut finite = distances.iter().filter(|d| d.is_finite()).map(|d| d.clamp(MIN_FOCUS, FAR));
    let first = finite.next()?;
    let (mut near, mut far, mut n) = (first, first, 1);
    for d in finite {
        near = near.min(d);
        far = far.max(d);
        n += 1;
    }
    if n < 2 {
        return None;
    }
    let middle = 2.0 / (1.0 / near + 1.0 / far);
    Some(Zone {
        middle,
        near: near / middle,
        far: far / middle,
    })
}

/// The nearest and farthest distances kept sharp around a zone from `near`
/// to `far` (`sharp_range` beyond each end), `coc_scale` the circle at the
/// focus `near` (the circle at a focus s scales as 1 / s).
pub fn sharp_zone(coc_scale: f32, near: f32, far: f32) -> (f32, f32) {
    let far = far.max(near);
    let front = sharp_range(coc_scale, near).0;
    let back = sharp_range(coc_scale * near / far.max(1e-3), far).1;
    (front, back)
}

/// From mHead, at the base of the skull, up to the head's middle (m).
const HEAD_MIDDLE: f32 = 0.09;
/// About half a head's depth (m): from its middle to its outside.
const HEAD_RADIUS: f32 = 0.09;
/// An eyeball's radius (m): from its joint, at its centre, to the cornea.
const EYE_RADIUS: f32 = 0.012;

/// The point of an avatar's head the lens takes from `camera`: the cornea
/// of its nearer eye, like a camera's eye autofocus, since the eyes are
/// what a portrait must hold sharp and only a few centimetres are sharp
/// close up at a wide aperture (3 cm either side at 0.4 m and f/2.8). The
/// eyes are their animated joints (`eyes`, left and right), so the lens
/// follows a head that an animation tilts, turns or leans, on any head
/// shape; a place worked out from mHead (`head`) alone was off by the tilt
/// and by the head's own depth, and the eyes blurred. Once the face is
/// turned away (`forward` is the way it looks) there are no eyes to hold:
/// the lens goes over to the outside of the head on the camera's side, as
/// it does on a skeleton without eyes.
pub fn face_focus(camera: glam::Vec3, head: glam::Vec3, forward: glam::Vec3, eyes: Option<(glam::Vec3, glam::Vec3)>) -> glam::Vec3 {
    let centre = head + glam::Vec3::Z * HEAD_MIDDLE;
    let toward = (camera - centre).normalize_or_zero();
    let outside = centre + toward * HEAD_RADIUS;
    let Some((left, right)) = eyes else {
        return outside;
    };
    let eye = if left.distance_squared(camera) <= right.distance_squared(camera) {
        left
    } else {
        right
    };
    let cornea = eye + (camera - eye).normalize_or_zero() * EYE_RADIUS;
    // 1 with the camera before the face, 0 behind it; the nearer eye still
    // shows a little past the profile, and the lens goes over slowly (from
    // 96° to 134° off the face), not in a step
    let facing = forward.normalize_or_zero().dot(toward);
    let t = ((facing + 0.7) / 0.6).clamp(0.0, 1.0);
    outside.lerp(cornea, t * t * (3.0 - 2.0 * t))
}

/// What a position in the metres of the region whose corner is at `from`
/// moves by to stay in place in those of the one at `to`.
pub fn origin_shift(from: (u32, u32), to: (u32, u32)) -> glam::Vec3 {
    let along = |from: u32, to: u32| (f64::from(from) - f64::from(to)) as f32;
    glam::Vec3::new(along(from.0, to.0), along(from.1, to.1), 0.0)
}

/// What the focus holds: an avatar's face, or a point of the world.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Subject {
    Avatar(uuid::Uuid),
    Point(glam::Vec3),
}

impl Subject {
    /// The same subject, for a click seen from `eye`: the same avatar, or a
    /// point clicked again on the same spot (a few centimetres, more far
    /// away, where a pixel covers more).
    pub fn same(&self, other: &Subject, eye: glam::Vec3) -> bool {
        match (self, other) {
            (Subject::Avatar(a), Subject::Avatar(b)) => a == b,
            (Subject::Point(a), Subject::Point(b)) => a.distance(*b) < 0.05 + 0.03 * a.distance(eye),
            _ => false,
        }
    }
}

/// `s` into the group, or out of it when it is there already (seen from
/// `eye`); true when it came in.
pub fn toggle_subject(group: &mut Vec<Subject>, s: Subject, eye: glam::Vec3) -> bool {
    match group.iter().position(|g| g.same(&s, eye)) {
        Some(i) => {
            group.remove(i);
            false
        }
        None => {
            group.push(s);
            true
        }
    }
}

/// Where a distance sits on the scale, 0 at `MIN_FOCUS` to 1 at infinity:
/// logarithmic like a lens's, infinity a little apart from the rest.
pub fn scale_position(distance: f32) -> f32 {
    if distance >= INFINITY {
        return 1.0;
    }
    let d = distance.max(MIN_FOCUS);
    (d / MIN_FOCUS).ln() / (INFINITY / MIN_FOCUS).ln() * (530.0 / 560.0)
}

/// The marks of the scale (m), the last one infinity.
pub const SCALE_MARKS: [f32; 10] = [0.3, 0.5, 1.0, 2.0, 3.0, 5.0, 10.0, 20.0, 50.0, FAR];

/// The exposure's stops from Preferences' `base`.
pub fn ev_of(exposure: f32, base: f32) -> f32 {
    (exposure.max(1e-3) / base.max(1e-3)).log2()
}

/// The exposure `ev` stops from `base`, rounded to a third of a stop and
/// kept in the photo light's range.
pub fn exposure_at(ev: f32, base: f32) -> f32 {
    let ev = ((ev * 3.0).round() / 3.0).clamp(-EV_RANGE, EV_RANGE);
    let range = crate::snapshot::light::EXPOSURE;
    (base * ev.exp2()).clamp(*range.start(), *range.end())
}

/// Where the aperture `f` is on the dial: the index of its stop in `STOPS`,
/// or a place between two for a value set elsewhere (the slider).
pub fn stop_place(f: f32) -> f32 {
    let last = STOPS.len() - 1;
    let f = f.clamp(STOPS[0], STOPS[last]);
    let i = STOPS.partition_point(|s| *s <= f).saturating_sub(1).min(last - 1);
    let (a, b) = (STOPS[i], STOPS[i + 1]);
    i as f32 + (f / a).ln() / (b / a).ln()
}

/// The aperture dial turned a stop (`dir` > 0 closes it) from `f`, the depth
/// of field on or off: past the last stop all is sharp (off), and back.
pub fn turn_aperture(on: bool, f: f32, dir: i32) -> (bool, f32) {
    let last = STOPS[STOPS.len() - 1];
    match (on, dir > 0) {
        (false, true) => (false, f),
        (false, false) => (true, last),
        (true, true) if f >= last => (false, f),
        _ => (true, step_aperture(f, dir)),
    }
}

/// The decimals an f-number is written with, as on a lens: f/11, f/2.8,
/// f/0.56.
pub fn aperture_decimals(f: f32) -> usize {
    if f >= 10.0 {
        0
    } else if f < 1.0 && ((f * 10.0).round() / 10.0 - f).abs() > 0.004 {
        2
    } else {
        1
    }
}

/// The stop after (`dir` > 0) or before `f` on the dial.
pub fn step_aperture(f: f32, dir: i32) -> f32 {
    if dir > 0 {
        STOPS.into_iter().find(|s| *s > f).unwrap_or(STOPS[STOPS.len() - 1])
    } else {
        STOPS.into_iter().rev().find(|s| *s < f).unwrap_or(STOPS[0])
    }
}

/// The focal length after a click of the dial: 6 % a click, at least one
/// millimetre, within the photo window's range.
pub fn step_focal(mm: f32, dir: i32, range: std::ops::RangeInclusive<f32>) -> f32 {
    let next = (mm * if dir > 0 { 1.06 } else { 1.0 / 1.06 }).round();
    let next = if (next - mm.round()).abs() < 1.0 {
        mm.round() + dir.signum() as f32
    } else {
        next
    };
    next.clamp(*range.start(), *range.end())
}

/// The manual distance after a click of the dial: 10 % a click, infinity
/// past `INFINITY`.
pub fn step_distance(d: f32, dir: i32) -> f32 {
    let d = if d >= INFINITY {
        if dir > 0 { FAR } else { 90.0 }
    } else {
        d * if dir > 0 { 1.1 } else { 1.0 / 1.1 }
    };
    if d >= INFINITY { FAR } else { d.max(MIN_FOCUS) }
}

/// A distance as the viewfinder writes it: one decimal below 10 m, none
/// above, infinity past `INFINITY`.
pub fn distance_text(d: f32) -> String {
    if d >= INFINITY {
        "∞".into()
    } else if d < 10.0 {
        aurora_i18n::number(f64::from(d), 1)
    } else {
        format!("{}", d.round() as i64)
    }
}

/// Points of the histogram's curve drawn by the viewfinder.
pub const CURVE_POINTS: usize = 96;

/// The histogram as a camera draws it: a smooth curve, each count under a
/// square root (the small ones stay visible), blurred over its neighbours
/// and sampled at `CURVE_POINTS` points, 0 to 1 (1 at the highest).
pub fn histogram_curve(bins: &[u32]) -> Vec<f32> {
    if bins.is_empty() {
        return vec![0.0; CURVE_POINTS];
    }
    let raw: Vec<f32> = bins.iter().map(|&b| (b as f32).sqrt()).collect();
    // a binomial kernel over five bins
    const K: [f32; 5] = [1.0, 4.0, 6.0, 4.0, 1.0];
    let n = raw.len() as i32;
    let smooth: Vec<f32> = (0..n)
        .map(|i| {
            let (mut sum, mut w) = (0.0, 0.0);
            for (k, kw) in K.iter().enumerate() {
                let j = i + k as i32 - 2;
                if (0..n).contains(&j) {
                    sum += raw[j as usize] * kw;
                    w += kw;
                }
            }
            sum / w
        })
        .collect();
    let top = smooth.iter().copied().fold(0.0f32, f32::max).max(1e-6);
    // Catmull-Rom between the bins' centres
    let at = |i: i32| smooth[i.clamp(0, n - 1) as usize];
    (0..CURVE_POINTS)
        .map(|k| {
            let x = k as f32 / (CURVE_POINTS - 1) as f32 * (n - 1) as f32;
            let i = x.floor() as i32;
            let t = x - i as f32;
            let (p0, p1, p2, p3) = (at(i - 1), at(i), at(i + 1), at(i + 2));
            let v = 0.5
                * (2.0 * p1 + (p2 - p0) * t + (2.0 * p0 - 5.0 * p1 + 4.0 * p2 - p3) * t * t + (3.0 * p1 - p0 - 3.0 * p2 + p3) * t * t * t);
            (v / top).clamp(0.0, 1.0)
        })
        .collect()
}

const RATE: u32 = 48_000;

/// The focus beep, made here rather than fetched (the interface sounds are
/// grid assets, none of them a camera's): two short tones at 2.75 kHz, a
/// mono 16-bit WAV at 48 kHz.
pub fn beep_wav() -> Vec<u8> {
    tones_wav(&[(0.0, 0.066), (0.11, 0.066)], 0.2)
}

/// One beep of the same tone: the self-timer's.
pub fn tick_wav() -> Vec<u8> {
    tones_wav(&[(0.0, 0.06)], 0.1)
}

/// Beeps at (start, length) seconds in a sound `length` long.
fn tones_wav(beeps: &[(f32, f32)], length: f32) -> Vec<u8> {
    const TONE: f32 = 2750.0;
    let n = (length * RATE as f32) as usize;
    let samples = (0..n).map(|i| {
        let t = i as f32 / RATE as f32;
        let mut v = 0.0;
        for &(start, len) in beeps {
            let u = t - start;
            if (0.0..len).contains(&u) {
                // 5 ms up, 11 ms down: no click
                let env = (u / 0.005).min(1.0) * ((len - u) / 0.011).min(1.0);
                v += (u * TONE * std::f32::consts::TAU).sin() * env * 0.35;
            }
        }
        v
    });
    wav(samples.collect())
}

/// A lens ring's detent: a small metal click (two damped modes at 2.1 and
/// 4.6 kHz over a few milliseconds of noise), quiet.
pub fn click_wav() -> Vec<u8> {
    let n = (0.04 * RATE as f32) as usize;
    // a fixed seed: the same click every time
    let mut seed = 0x2545_f491_u32;
    let mut noise = move || {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        seed as f32 / u32::MAX as f32 * 2.0 - 1.0
    };
    let mut last = 0.0;
    let samples = (0..n).map(|i| {
        let t = i as f32 / RATE as f32;
        let tau = std::f32::consts::TAU;
        let modes = (-t / 0.004).exp() * (tau * 2100.0 * t).sin() + 0.5 * (-t / 0.003).exp() * (tau * 4600.0 * t).sin();
        let white = noise();
        // the noise high-passed (its difference), gone in about a millisecond
        let grain = (white - last) * (-t / 0.0012).exp();
        last = white;
        (modes + 0.3 * grain) * 0.2
    });
    wav(samples.collect())
}

/// Mono 16-bit samples (−1 to 1) as a WAV at 48 kHz.
fn wav(samples: Vec<f32>) -> Vec<u8> {
    let samples: Vec<i16> = samples
        .into_iter()
        .map(|v| (v.clamp(-1.0, 1.0) * f32::from(i16::MAX)) as i16)
        .collect();
    let data = (samples.len() * 2) as u32;
    let mut wav = Vec::with_capacity(44 + data as usize);
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&(36 + data).to_le_bytes());
    wav.extend_from_slice(b"WAVEfmt ");
    wav.extend_from_slice(&16u32.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes()); // PCM
    wav.extend_from_slice(&1u16.to_le_bytes()); // mono
    wav.extend_from_slice(&RATE.to_le_bytes());
    wav.extend_from_slice(&(RATE * 2).to_le_bytes());
    wav.extend_from_slice(&2u16.to_le_bytes());
    wav.extend_from_slice(&16u16.to_le_bytes());
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&data.to_le_bytes());
    for s in samples {
        wav.extend_from_slice(&s.to_le_bytes());
    }
    wav
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_beep_is_two_tones_with_silence_between() {
        let wav = beep_wav();
        assert_eq!(&wav[..4], b"RIFF");
        assert_eq!(&wav[8..16], b"WAVEfmt ");
        let pcm: Vec<i16> = wav[44..].as_chunks::<2>().0.iter().map(|b| i16::from_le_bytes(*b)).collect();
        let loud = |from: f32, to: f32| {
            let r = (from * 48_000.0) as usize..(to * 48_000.0) as usize;
            pcm[r].iter().map(|v| v.unsigned_abs()).max().unwrap_or(0)
        };
        assert!(loud(0.02, 0.05) > 8000, "first beep");
        assert!(loud(0.075, 0.105) == 0, "gap");
        assert!(loud(0.13, 0.16) > 8000, "second beep");
        assert!(aurora_audio::SoundClip::decode(&wav).is_ok());
        // the self-timer's beep and the ring's click decode too
        assert!(aurora_audio::SoundClip::decode(&tick_wav()).is_ok());
        let click = click_wav();
        assert!(aurora_audio::SoundClip::decode(&click).is_ok());
        let peak = click[44..]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|b| i16::from_le_bytes(*b).unsigned_abs())
            .max()
            .unwrap_or(0);
        assert!(peak > 2000 && peak < 12000, "a quiet click: {peak}");
    }

    fn run(af: &mut Autofocus, from: f64, to: f64) -> Vec<Event> {
        let mut events = Vec::new();
        let mut t = from;
        while t <= to {
            events.extend(af.update(t));
            t += 1.0 / 120.0;
        }
        events
    }

    #[test]
    fn a_hunt_goes_past_the_subject_comes_back_and_locks() {
        let mut af = Autofocus::default();
        af.manual(20.0);
        af.hunt(4.2, 10.0);
        // nearer first: past the subject (closer than it), then back
        // beyond it
        let mut nearest = f32::MAX;
        let mut t = 10.0;
        while t < 10.0 + f64::from(HUNT_BACK) {
            af.update(t);
            nearest = nearest.min(af.distance());
            t += 1.0 / 120.0;
        }
        assert!(nearest < 4.2 * 0.7, "it went past: {nearest}");
        assert!(af.distance() > 4.2, "it came back: {}", af.distance());
        assert_eq!(af.phase, Phase::Hunt);
        assert_eq!(run(&mut af, t, 11.0), vec![Event::Locked]);
        assert_eq!(af.phase, Phase::Lock);
        assert_eq!(af.distance(), 4.2);
        assert!(af.recent(11.5) && !af.recent(13.0));
    }

    #[test]
    fn a_locked_lens_follows_its_subject_smoothly() {
        let mut af = Autofocus::default();
        af.manual(20.0);
        af.hunt(4.0, 0.0);
        run(&mut af, 0.0, 1.0);
        assert_eq!(af.phase, Phase::Lock);
        // the subject walks away to 6 m: the lens follows, without a jump
        af.follow(6.0, 1.0);
        let mut t = 1.0;
        let mut last = af.distance();
        for _ in 0..30 {
            t += 1.0 / 60.0;
            af.follow(6.0, t);
            assert!(af.distance() >= last && af.distance() <= 6.0 + 1e-3);
            last = af.distance();
        }
        assert!((af.distance() - 6.0).abs() < 0.1, "{}", af.distance());
        assert_eq!(af.phase, Phase::Lock);
        // not locked: nothing follows
        af.idle();
        af.follow(2.0, t + 0.1);
        assert!((af.distance() - 6.0).abs() < 0.1);
    }

    /// A strobe shows other poses of the subject for a while.
    #[test]
    fn a_lens_goes_on_to_where_it_was_going() {
        let mut af = Autofocus::default();
        af.manual(20.0);
        af.hunt(4.0, 0.0);
        run(&mut af, 0.0, 1.0);
        af.follow(6.0, 1.0);
        for k in 1..180 {
            af.go_on(1.0 + f64::from(k) / 60.0);
        }
        assert!((af.distance() - 6.0).abs() < 1e-3, "{}", af.distance());
        let there = af.distance();
        af.go_on(9.0);
        assert!((af.distance() - there).abs() < 1e-5);
    }

    #[test]
    fn a_lock_holds_the_same_subject_only() {
        let mut af = Autofocus::default();
        af.manual(20.0);
        // not locked: a press always focuses
        assert!(!af.holds(20.0));
        af.hunt(4.0, 0.0);
        assert!(!af.holds(4.0), "still hunting");
        run(&mut af, 0.0, 1.0);
        // the same subject, a step closer or farther: held
        assert!(af.holds(4.0) && af.holds(3.85) && af.holds(4.15));
        // something else under the point: a new hunt
        assert!(!af.holds(3.5) && !af.holds(6.0) && !af.holds(f32::NAN));
        // the press kept the lock: the distance shows again
        assert!(!af.recent(5.0));
        af.confirm(5.0);
        assert!(af.recent(6.0));
        // the sky stays the sky
        af.hunt(FAR, 10.0);
        run(&mut af, 10.0, 11.0);
        assert!(af.holds(FAR) && af.holds(FAR * 2.0));
    }

    #[test]
    fn too_close_fails_and_leaves_the_lens_where_it_was() {
        let mut af = Autofocus::default();
        af.manual(4.2);
        af.hunt(0.2, 0.0);
        assert_eq!(run(&mut af, 0.0, 1.0), vec![Event::Failed]);
        assert_eq!(af.phase, Phase::Fail);
        assert_eq!(af.distance(), 4.2);
        // the blink ends
        run(&mut af, 1.0, 3.0);
        assert_eq!(af.phase, Phase::Idle);
    }

    #[test]
    fn the_sky_locks_at_infinity() {
        let mut af = Autofocus::default();
        af.manual(4.2);
        af.hunt(f32::INFINITY, 0.0);
        assert_eq!(run(&mut af, 0.0, 1.0), vec![Event::Locked]);
        assert_eq!(af.distance(), FAR);
        assert_eq!(distance_text(af.distance()), "∞");
    }

    #[test]
    fn the_sharp_zone_surrounds_the_focus_and_reaches_infinity_past_the_hyperfocal() {
        let (near, far) = sharp_range(40.0, 4.0);
        assert!(near < 4.0 && far > 4.0);
        // a wider circle (a wider aperture) keeps less sharp
        let (n2, f2) = sharp_range(80.0, 4.0);
        assert!(n2 > near && f2 < far);
        // a lens barely blurring keeps everything to infinity
        assert_eq!(sharp_range(1.0, 4.0).1, FAR);
    }

    #[test]
    fn a_group_zone_spans_its_faces_and_moves_with_the_lens() {
        // one face (or none) is a single plane
        assert_eq!(group_zone(&[]), None);
        assert_eq!(group_zone(&[3.0]), None);
        assert_eq!(group_zone(&[3.0, f32::NAN]), None);
        let z = group_zone(&[4.0, 2.0, 6.0, 3.0]).expect("a zone");
        // the middle in dioptres: 1/3 m, halfway between 1/2 and 1/6
        assert!((z.middle - 3.0).abs() < 1e-5, "{}", z.middle);
        let (near, far) = z.at(z.middle);
        assert!((near - 2.0).abs() < 1e-5 && (far - 6.0).abs() < 1e-5);
        // the lens hunting past the middle carries the zone along
        let (n2, f2) = z.at(z.middle * 2.0);
        assert!((n2 - 4.0).abs() < 1e-5 && (f2 - 12.0).abs() < 1e-5);
        // faces closer than the lens can focus count from its minimum
        let close = group_zone(&[0.1, 2.0]).expect("a zone");
        assert!((close.at(close.middle).0 - MIN_FOCUS).abs() < 1e-5);
    }

    #[test]
    fn the_sharp_zone_reaches_past_the_group_on_both_sides() {
        let k = 40.0;
        let (front, back) = sharp_zone(k, 2.0, 6.0);
        assert!(front < 2.0 && back > 6.0);
        // as one plane at each end
        assert_eq!(front, sharp_range(k, 2.0).0);
        assert!((back - sharp_range(k * 2.0 / 6.0, 6.0).1).abs() < 1e-4);
        // a zone of one plane is the plane's
        assert_eq!(sharp_zone(k, 4.0, 4.0), sharp_range(k, 4.0));
    }

    #[test]
    fn the_lens_takes_the_nearer_eye_of_a_face_and_the_outside_of_a_head_turned_away() {
        use glam::Vec3;
        // a head at the origin looking along +X, its eyes where the default
        // skeleton has them (mEyeLeft / mEyeRight from mHead)
        let head = Vec3::ZERO;
        let forward = Vec3::X;
        let eyes = (Vec3::new(0.098, 0.036, 0.079), Vec3::new(0.098, -0.036, 0.079));
        // straight before the face, 0.4 m from the eyes: both are as near,
        // the lens is an eyeball's radius before one of them
        let camera = Vec3::new(0.498, 0.0, 0.079);
        let f = face_focus(camera, head, forward, Some(eyes));
        assert!((f.x - (0.098 + EYE_RADIUS)).abs() < 1e-3, "{f}");
        assert!((f.z - 0.079).abs() < 1e-3);
        // from its left, the left eye
        let f = face_focus(Vec3::new(0.4, 0.3, 0.079), head, forward, Some(eyes));
        assert!(f.distance(eyes.0) <= EYE_RADIUS + 1e-4 && f.distance(eyes.1) > 0.05, "{f}");
        let f = face_focus(Vec3::new(0.4, -0.3, 0.079), head, forward, Some(eyes));
        assert!(f.distance(eyes.1) <= EYE_RADIUS + 1e-4);
        // a head an animation tilts 30° forward carries its eyes 3 cm
        // nearer the camera: the lens goes with them, where a place worked
        // out from mHead alone stays put
        let tilt = glam::Quat::from_rotation_y(30f32.to_radians());
        let tilted = (tilt * eyes.0, tilt * eyes.1);
        assert!(tilted.0.x - eyes.0.x > 0.025);
        let still = face_focus(camera, head, forward, Some(eyes));
        let moved = face_focus(camera, head, tilt * forward, Some(tilted));
        assert!((moved.x - still.x - (tilted.0.x - eyes.0.x)).abs() < 2e-3, "{still} {moved}");
        // from behind, the outside of the head on the camera's side, as on
        // a skeleton without eyes
        let behind = Vec3::new(-2.0, 0.0, 0.09);
        let f = face_focus(behind, head, forward, Some(eyes));
        assert!((f - Vec3::new(-HEAD_RADIUS, 0.0, HEAD_MIDDLE)).length() < 1e-4, "{f}");
        assert_eq!(f, face_focus(behind, head, forward, None));
        // and no jump of the lens on the way round, from one eye to the
        // other nor over to the back of the head, 16 cm from the eyes: a
        // degree more never moves its distance by a centimetre
        let at = |deg: f32| {
            let a = deg.to_radians();
            let camera = Vec3::new(a.cos(), a.sin(), 0.09) * 2.0;
            face_focus(camera, head, forward, Some(eyes)).distance(camera)
        };
        for deg in 0..360 {
            let step = (at(deg as f32) - at(deg as f32 + 1.0)).abs();
            assert!(step < 0.01, "{deg}°: {step}");
        }
    }

    #[test]
    fn shift_click_adds_a_subject_then_takes_it_out() {
        use glam::Vec3;
        let eye = Vec3::ZERO;
        let (a, b) = (uuid::Uuid::from_u128(1), uuid::Uuid::from_u128(2));
        let mut group = vec![Subject::Avatar(a)];
        assert!(toggle_subject(&mut group, Subject::Avatar(b), eye));
        assert!(toggle_subject(&mut group, Subject::Point(Vec3::new(10.0, 0.0, 0.0)), eye));
        assert_eq!(group.len(), 3);
        // the same avatar again: out
        assert!(!toggle_subject(&mut group, Subject::Avatar(a), eye));
        // a point clicked again a little beside, 10 m away: the same one
        assert!(!toggle_subject(&mut group, Subject::Point(Vec3::new(10.0, 0.2, 0.0)), eye));
        assert_eq!(group, vec![Subject::Avatar(b)]);
        // a point a metre beside is another one
        assert!(toggle_subject(&mut group, Subject::Point(Vec3::new(4.0, 0.0, 0.0)), eye));
        assert!(toggle_subject(&mut group, Subject::Point(Vec3::new(4.0, 1.0, 0.0)), eye));
        assert_eq!(group.len(), 3);
    }

    #[test]
    fn the_scale_is_logarithmic_with_infinity_apart() {
        assert_eq!(scale_position(0.1), 0.0);
        assert_eq!(scale_position(MIN_FOCUS), 0.0);
        assert_eq!(scale_position(FAR), 1.0);
        let (a, b, c) = (scale_position(1.0), scale_position(10.0), scale_position(50.0));
        assert!(a < b && b < c && c < 1.0);
        // 1 to 10 m as wide as 0.3 to 3 m
        assert!(((b - a) - (scale_position(3.0) - scale_position(0.3))).abs() < 1e-4);
    }

    #[test]
    fn exposure_steps_in_thirds_within_two_stops() {
        assert!((exposure_at(1.0, 1.0) - 2.0).abs() < 1e-5);
        assert!((exposure_at(0.34, 1.0) - (1.0f32 / 3.0).exp2()).abs() < 1e-5);
        assert!((exposure_at(9.0, 1.0) - 4.0).abs() < 1e-5);
        assert!((ev_of(0.5, 1.0) + 1.0).abs() < 1e-5);
        // never out of the photo light's range
        assert_eq!(exposure_at(-2.0, 0.25), 0.25);
    }

    #[test]
    fn the_aperture_dial_goes_by_thirds_of_a_stop_over_the_whole_lens() {
        assert_eq!((STOPS[0], STOPS[STOPS.len() - 1]), (0.5, 128.0));
        // a third of a stop is a sixth of a doubling; the engraved numbers
        // are rounded (f/11 to f/13 is the widest, 1.45 thirds)
        for pair in STOPS.windows(2) {
            let thirds = (pair[1] / pair[0]).log2() * 6.0;
            assert!((0.6..=1.5).contains(&thirds), "f/{} to f/{}: {thirds} thirds", pair[0], pair[1]);
        }
        for (i, f) in STOPS.iter().enumerate() {
            let exact = 0.5 * (i as f32 / 6.0).exp2();
            assert!((f / exact - 1.0).abs() < 0.06, "stop {i}: f/{f}, exactly f/{exact}");
        }
    }

    #[test]
    fn an_aperture_between_two_stops_is_between_their_marks() {
        for (i, f) in STOPS.iter().enumerate() {
            assert!((stop_place(*f) - i as f32).abs() < 1e-3, "f/{f}");
        }
        let (a, b) = (stop_place(3.5), stop_place(4.0));
        assert!(stop_place(3.7) > a + 0.1 && stop_place(3.7) < b - 0.1);
        // out of the dial: its ends
        assert_eq!(stop_place(0.1), 0.0);
        assert_eq!(stop_place(900.0), (STOPS.len() - 1) as f32);
    }

    #[test]
    fn all_is_sharp_past_the_last_stop_and_the_dial_comes_back_from_it() {
        assert_eq!(turn_aperture(true, 2.8, 1), (true, 3.2));
        assert_eq!(turn_aperture(true, 2.8, -1), (true, 2.5));
        assert_eq!(turn_aperture(true, 128.0, 1), (false, 128.0));
        assert_eq!(turn_aperture(false, 128.0, 1), (false, 128.0));
        assert_eq!(turn_aperture(false, 2.8, -1), (true, 128.0));
        assert_eq!(turn_aperture(true, 0.5, -1), (true, 0.5));
    }

    #[test]
    fn f_numbers_are_written_like_on_a_lens() {
        let text = |f: f32| format!("{f:.*}", aperture_decimals(f));
        assert_eq!(text(2.8), "2.8");
        assert_eq!(text(4.0), "4.0");
        assert_eq!(text(11.0), "11");
        assert_eq!(text(0.5), "0.5");
        assert_eq!(text(0.56), "0.56");
        assert_eq!(text(0.95), "0.95");
    }

    #[test]
    fn dials_step_and_stop_at_their_ends() {
        assert_eq!(step_aperture(2.8, 1), 3.2);
        assert_eq!(step_aperture(2.8, -1), 2.5);
        assert_eq!(step_aperture(22.0, 1), 25.0);
        assert_eq!(step_aperture(128.0, 1), 128.0);
        assert_eq!(step_aperture(0.5, -1), 0.5);
        // from between two stops (the slider's), the next one either way
        assert_eq!(step_aperture(3.8, 1), 4.0);
        assert_eq!(step_aperture(3.8, -1), 3.5);
        // however close to one: a tenth away is the slider's step, less is
        // typed in the full-frame strip or read from a saved lens
        for (above, below) in [(114.1, 113.9), (114.01, 113.99), (114.0001, 113.9999)] {
            assert_eq!(step_aperture(above, -1), 114.0, "down from f/{above}");
            assert_eq!(step_aperture(below, 1), 114.0, "up from f/{below}");
        }
        for pair in STOPS.windows(2) {
            let (a, b) = (pair[0], pair[1]);
            assert_eq!((step_aperture(a, 1), step_aperture(b, -1)), (b, a), "from the stops themselves");
            assert_eq!(
                (step_aperture(a * 1.0005, -1), step_aperture(b * 0.9995, 1)),
                (a, b),
                "just inside them"
            );
        }
        assert_eq!(step_focal(50.0, 1, 10.0..=135.0), 53.0);
        assert_eq!(step_focal(10.0, -1, 10.0..=135.0), 10.0);
        assert_eq!(step_focal(12.0, 1, 10.0..=135.0), 13.0);
        assert_eq!(step_distance(95.0, 1), FAR);
        assert_eq!(step_distance(FAR, -1), 90.0);
        assert_eq!(step_distance(0.3, -1), MIN_FOCUS);
    }

    #[test]
    fn the_histogram_curve_is_smooth_and_normalised() {
        // a scene's spread of tones, two humps
        let bins: Vec<u32> = (0..HISTOGRAM_BINS)
            .map(|i| {
                let x = i as f32;
                (900.0 * (-(x - 20.0).powi(2) / 18.0).exp() + 300.0 * (-(x - 44.0).powi(2) / 30.0).exp()) as u32
            })
            .collect();
        let c = histogram_curve(&bins);
        assert_eq!(c.len(), CURVE_POINTS);
        assert!(c.iter().all(|v| (0.0..=1.0).contains(v)));
        assert!((c.iter().copied().fold(0.0f32, f32::max) - 1.0).abs() < 0.05);
        // no step from one point to the next as large as a bar's
        assert!(c.windows(2).all(|w| (w[0] - w[1]).abs() < 0.2));
        assert_eq!(histogram_curve(&[]), vec![0.0; CURVE_POINTS]);
    }

    #[test]
    fn the_tilt_reaches_a_half_turn_and_stays_fine_near_straight() {
        assert_eq!(roll_of_slider(1.0), ROLL_MAX);
        assert_eq!(roll_of_slider(-1.0), -ROLL_MAX);
        assert_eq!(roll_of_slider(0.0), 0.0);
        // a tenth of the slider is a few degrees, not eighteen
        let small = roll_of_slider(0.1);
        assert!(small > 3.0 && small < 8.0, "{small}");
        // the detents hold
        assert_eq!(roll_of_slider(0.004), 0.0);
        assert_eq!(roll_of_slider(slider_of_roll(91.5)), 90.0);
        assert_eq!(roll_of_slider(slider_of_roll(-89.0)), -90.0);
        // the slider's place gives its value back
        for r in [-180.0, -120.0, -45.0, -6.5, 12.0, 60.0, 135.0, 180.0] {
            assert!((roll_of_slider(slider_of_roll(r)) - r).abs() <= 0.5, "{r}");
        }
        assert_eq!(slider_of_roll(0.0), 0.0);
        // the wheel: a degree a notch, to the ends
        assert_eq!(step_roll(0.0, 1), 1.0);
        assert_eq!(step_roll(-6.5, -1), -8.0);
        assert_eq!(step_roll(180.0, 1), 180.0);
    }

    #[test]
    fn a_typed_tilt_reads_as_the_field_writes_it() {
        assert_eq!(parse_tilt("12.5"), Some(12.5));
        assert_eq!(parse_tilt(" +6° "), Some(6.0));
        assert_eq!(parse_tilt("−2.5°"), Some(-2.5));
        assert_eq!(parse_tilt("-3"), Some(-3.0));
        assert_eq!(parse_tilt("12.34"), Some(12.3), "by tenths");
        assert_eq!(parse_tilt("400"), Some(f64::from(ROLL_MAX)));
        assert_eq!(parse_tilt("-400"), Some(-f64::from(ROLL_MAX)));
        assert_eq!(parse_tilt("level"), None);
        assert_eq!(parse_tilt(""), None);
    }

    #[test]
    fn a_kept_view_comes_back_within_reach_across_a_region_crossing() {
        use glam::Vec3;
        let kept = KeptView {
            eye: [256_010.0, 512_020.0, 25.0],
            at: [256_012.0, 512_020.0, 24.5],
            avatar: [256_013.0, 512_020.0, 22.0],
            fov: 0.6,
            free: false,
            seat: None,
        };
        // the region where it was kept
        let (eye, at) = kept.back((256_000, 512_000), Vec3::new(13.0, 20.0, 22.0), 64.0).unwrap();
        assert_eq!((eye, at), (Vec3::new(10.0, 20.0, 25.0), Vec3::new(12.0, 20.0, 24.5)));
        // the next region east: the same place, 256 m west of its corner
        let (eye, _) = kept.back((256_256, 512_000), Vec3::new(-243.0, 20.0, 22.0), 64.0).unwrap();
        assert_eq!(eye, Vec3::new(-246.0, 20.0, 25.0));
        // a view flown farther than the view reaches from the avatar: the
        // scene there is not loaded, the photo mode opens on the view it has
        let far = KeptView {
            eye: [256_210.0, 512_020.0, 25.0],
            at: [256_212.0, 512_020.0, 24.5],
            ..kept
        };
        assert!(far.back((256_000, 512_000), Vec3::new(13.0, 20.0, 22.0), 64.0).is_none());
        let broken = KeptView { at: kept.eye, ..kept };
        assert!(broken.back((256_000, 512_000), Vec3::new(13.0, 20.0, 22.0), 64.0).is_none());
        let nan = KeptView {
            eye: [f64::NAN, 0.0, 0.0],
            ..kept
        };
        assert!(nan.back((256_000, 512_000), Vec3::new(13.0, 20.0, 22.0), 64.0).is_none());
    }

    #[test]
    fn a_kept_view_is_dropped_once_the_avatar_moved_away() {
        // #4604: the photo mode opened on the spot it last closed on, far
        // from an avatar that had walked away since
        use glam::Vec3;
        let kept = KeptView {
            eye: [256_010.0, 512_020.0, 25.0],
            at: [256_012.0, 512_020.0, 24.5],
            avatar: [256_013.0, 512_020.0, 22.0],
            fov: 0.6,
            free: false,
            seat: None,
        };
        let origin = (256_000, 512_000);
        // a pose in place (sat down, a step aside): the framing comes back
        assert!(kept.back(origin, Vec3::new(13.0, 20.0, 21.4), 64.0).is_some());
        assert!(kept.back(origin, Vec3::new(13.0, 23.9, 22.0), 64.0).is_some());
        // walked a few metres away, the view still well within reach: it is
        // dropped, the photo mode opens on the camera as it is
        assert!(kept.back(origin, Vec3::new(13.0, 24.5, 22.0), 64.0).is_none());
        assert!(kept.back(origin, Vec3::new(40.0, 20.0, 22.0), 64.0).is_none());
        // flown up
        assert!(kept.back(origin, Vec3::new(13.0, 20.0, 30.0), 64.0).is_none());
        // the same walk measured from the next region east
        assert!(kept.back((256_256, 512_000), Vec3::new(-216.0, 20.0, 22.0), 64.0).is_none());
        // a broken avatar position drops it
        assert!(kept.back(origin, Vec3::NAN, 64.0).is_none());
    }

    #[test]
    fn the_tilt_comes_back_only_with_its_view() {
        let tilt = 20f32.to_radians();
        assert_eq!(tilt_back(true, 0.0, tilt), Some(tilt));
        // #4604: the view was dropped (the avatar moved away), or "Keep the
        // framing" is off: the photo mode opens level
        assert_eq!(tilt_back(false, 0.0, tilt), None);
        assert_eq!(tilt_back(false, 5f32.to_radians(), tilt), None);
        // the camera controls tilted the normal camera meanwhile: the shot
        // comes back as it was composed, level included (AV-5095)
        assert_eq!(tilt_back(true, 5f32.to_radians(), tilt), Some(tilt));
        assert_eq!(tilt_back(true, 5f32.to_radians(), 0.0), Some(0.0));
        // it already has the shot's tilt
        assert_eq!(tilt_back(true, tilt, tilt), None);
        assert_eq!(tilt_back(true, 0.0, 0.0), None);
    }

    #[test]
    fn a_kept_view_already_shown_is_not_taken_again() {
        use glam::Vec3;
        let (eye, at) = (Vec3::new(10.0, 20.0, 25.0), Vec3::new(12.0, 20.0, 24.5));
        assert!(KeptView::shown(eye, at, eye + Vec3::splat(0.001), at));
        assert!(!KeptView::shown(eye, at, eye + Vec3::X * 0.5, at), "the camera moved");
        assert!(!KeptView::shown(eye, at, eye, at + Vec3::Z), "it looks elsewhere");
    }

    #[test]
    fn issue_5098_escape_after_the_photo_window_closes_resets() {
        assert!(escape_resets_camera(false, false));
        assert!(!escape_resets_camera(true, false), "the open window still ends its free camera");
        assert!(!escape_resets_camera(false, true), "the Director keeps its free camera");
    }

    /// #6239 and #6185: restore the saved shot after ordinary camera
    /// movement, while preserving the controlled-camera protection (#5098).
    #[test]
    fn kept_framing_restores_a_moved_camera_but_respects_camera_control() {
        use glam::Vec3;
        let kept = KeptView {
            eye: [256_010.0, 512_020.0, 25.0],
            at: [256_012.0, 512_020.0, 24.5],
            avatar: [256_013.0, 512_020.0, 22.0],
            fov: 0.6,
            free: true,
            seat: None,
        };
        let origin = (256_000, 512_000);
        let avatar = Vec3::new(13.0, 20.0, 22.0);
        let shot = kept
            .back(origin, avatar, 64.0)
            .expect("the avatar stayed, so the old rule would jump");
        let follow = OpenView {
            locked: false,
            seat: None,
            owned: false,
        };
        assert_eq!(
            kept.restore(origin, avatar, 64.0, follow),
            Some(shot),
            "ordinary camera movement does not discard kept framing"
        );
        let owned = OpenView { owned: true, ..follow };
        assert!(
            kept.restore(origin, avatar, 64.0, owned).is_none(),
            "an active joystick flycam retains its own view, even on the saved shot"
        );
        let locked = OpenView { locked: true, ..follow };
        assert!(kept.restore(origin, avatar, 64.0, locked).is_none(), "a vehicle lock stays");
        assert!(
            kept.restore(origin, Vec3::new(40.0, 20.0, 22.0), 64.0, follow).is_none(),
            "walked away"
        );
    }

    /// #6937: a shot composed on a vehicle or a pose stand that has a camera
    /// of its own never came back. It does on that same seat; a seat's camera
    /// is still never replaced by a shot from elsewhere (#5098).
    #[test]
    fn issue_6937_a_shot_composed_on_a_seat_comes_back_on_that_seat() {
        use glam::Vec3;
        let (stand, boat) = (uuid::Uuid::from_u128(1), uuid::Uuid::from_u128(2));
        let kept = KeptView {
            eye: [256_010.0, 512_020.0, 25.0],
            at: [256_012.0, 512_020.0, 24.5],
            avatar: [256_013.0, 512_020.0, 22.0],
            fov: 0.6,
            free: false,
            seat: Some(stand),
        };
        let origin = (256_000, 512_000);
        let avatar = Vec3::new(13.0, 20.0, 22.0);
        let shot = kept.back(origin, avatar, 64.0);
        assert!(shot.is_some());
        let on_stand = OpenView {
            locked: true,
            seat: Some(stand),
            owned: false,
        };
        assert_eq!(kept.restore(origin, avatar, 64.0, on_stand), shot, "the same seat");
        // another seat's camera, or a scripted camera while standing
        for seat in [Some(boat), None] {
            let open = OpenView { seat, ..on_stand };
            assert!(kept.restore(origin, avatar, 64.0, open).is_none(), "locked, seat {seat:?}");
        }
        // composed standing, then sat down; composed standing under a
        // scripted camera, still standing
        let standing = KeptView { seat: None, ..kept };
        for seat in [Some(stand), None] {
            let open = OpenView { seat, ..on_stand };
            assert!(
                standing.restore(origin, avatar, 64.0, open).is_none(),
                "no seat's shot, seat {seat:?}"
            );
        }
        // stood up: the ordinary camera takes it, as any moved camera
        let stood = OpenView {
            locked: false,
            seat: None,
            owned: false,
        };
        assert_eq!(kept.restore(origin, avatar, 64.0, stood), shot);
        // the photo mode records the view on a seat with its own camera, not
        // one a script holds while standing, nor a temporary owner's
        assert!(!on_stand.held(), "a shot on a seat is recorded");
        assert!(OpenView { seat: None, ..on_stand }.held());
        assert!(OpenView { owned: true, ..on_stand }.held());
        // a joystick flycam or the Director keeps its view on the seat too
        let owned = OpenView { owned: true, ..on_stand };
        assert!(kept.restore(origin, avatar, 64.0, owned).is_none());
        // the vehicle drove off with us
        assert!(kept.restore(origin, Vec3::new(20.0, 20.0, 22.0), 64.0, on_stand).is_none());
    }

    #[test]
    fn the_framing_is_kept_by_default_and_for_older_profiles() {
        assert!(Prefs::default().keep_framing);
        // a profile saved before the switch existed keeps the framing
        let old: Prefs = serde_json::from_str(r#"{"beep": false, "timer": 2}"#).expect("old prefs");
        assert!(old.keep_framing);
        let off: Prefs = serde_json::from_str(r#"{"keep_framing": false}"#).expect("prefs");
        assert!(!off.keep_framing);
    }

    #[test]
    fn display_levels_cycle_and_sounds_round_trip() {
        assert_eq!(Display::Full.next().next().next(), Display::Full);
        for s in Sounds::ALL {
            let (b, sh) = s.split();
            assert_eq!(Sounds::of(b, sh), s);
        }
    }

    #[test]
    fn a_manual_click_takes_the_picked_distance() {
        assert_eq!(manual_distance_from_pick(4.2), 4.2);
        assert_eq!(manual_distance_from_pick(0.1), MIN_FOCUS);
        assert_eq!(manual_distance_from_pick(FAR), MANUAL_FAR);
        assert_eq!(manual_distance_from_pick(250.0), MANUAL_FAR);
        assert_eq!(manual_distance_from_pick(f32::NAN), MANUAL_FAR);
        assert_eq!(manual_distance_from_pick(f32::INFINITY), MANUAL_FAR);
        let mut af = Autofocus::default();
        af.manual(manual_distance_from_pick(4.2));
        assert_eq!(af.phase, Phase::Manual);
        assert_eq!(af.distance(), 4.2);
    }
}

// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer, Firestorm and Megapahit sources (indra/):
//   newview/app_settings/settings.xml
//     Copyright (C) Linden Research, Inc. and The Phoenix Firestorm Project, Inc.
//     originally the sources' LICENSE (LGPL 2.1)
//   llcommon/llcriticaldamp.cpp, llmath/llcamera.cpp, llmath/llcamera.h,
//   llprimitive/object_flags.h, newview/llagent.cpp, newview/llagent.h,
//   newview/llagentcamera.cpp, newview/llagentcamera.h,
//   newview/llpanelprimmediacontrols.cpp, newview/llpanelprimmediacontrols.h,
//   newview/lltoolcomp.cpp, newview/lltoolcomp.h, newview/lltoolfocus.cpp,
//   newview/lltoolmgr.cpp, newview/lltoolmgr.h, newview/lltoolpie.cpp,
//   newview/lltoolpie.h, newview/llviewercamera.cpp, newview/llviewercamera.h,
//   newview/llviewerdisplay.cpp, newview/llviewerinput.cpp,
//   newview/llviewerjoystick.cpp, newview/llviewerjoystick.h,
//   newview/llviewermediafocus.cpp, newview/llviewermediafocus.h,
//   newview/llviewermenu.cpp, newview/llviewermessage.cpp,
//   newview/llviewerwindow.cpp, newview/llvoavatar.cpp, newview/llvoavatar.h,
//   newview/llworld.cpp, newview/llworld.h
//     Copyright (C) 2010-2014, Linden Research, Inc.
//     originally LGPL 2.1 only
//     with changes by PanteraPolnocy and Cinder Roxley (FS:CR, no camera
//     reset on movement), Liny Odell (no camera reset on teleport) and Zi
//     Ree (FS:Zi, view reset turns the avatar, framing an avatar's face,
//     FIRE-5537 Ctrl / Shift wheel offsets)
//   newview/chatbar_as_cmdline.cpp
//     Copyright (c) 2010, Modular Systems
//     3-clause BSD
//   newview/rlvactions.cpp, newview/rlvactions.h
//     Copyright (c) 2009-2020, Kitty Barnett
//     originally LGPL 2.1
//   newview/rlvhandler.cpp, newview/rlvmodifiers.h
//     Copyright (c) 2009-2018, Kitty Barnett
//     originally LGPL 2.1
//   [Firestorm] newview/llfloatercamera.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//   [Megapahit] newview/llagentcamera.cpp, newview/llagentcamera.h,
//     newview/llagent.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//     with changes by HadetTheUndying (Megapahit viewer#23, over-the-shoulder camera)
//   [Megapahit] newview/llviewermenu.cpp
//     Copyright (C) 2014, Linden Research, Inc.
//     originally LGPL 2.1 only
//     with changes by HadetTheUndying (Megapahit viewer#23, over-the-shoulder camera)
// Megapahit's changes to these sources: by HadetTheUndying (Megapahit viewer#23).
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! The camera: third person behind the avatar, alt-camera on a point or an
//! object, sit camera, mouselook, and the animated transitions between them.
//!
//! Port of LLAgentCamera (indra/newview/llagentcamera.cpp), of the camera
//! drag of LLToolCamera (lltoolfocus.cpp), of LLAgent::pitch (llagent.cpp)
//! and of process_camera_constraint / process_avatar_sit_response
//! (llviewermessage.cpp), originally LGPL 2.1.
//!
//! Deliberate difference: `orbit_yaw` turns the camera around the avatar
//! without turning the avatar (right drag, arrows while the left button is
//! held on the avatar); Firestorm turns the agent frame instead. Moving or
//! Escape folds it back the way resetView does for an alt-orbited camera.

pub mod demo;
mod focus;
pub(crate) mod follow;
pub mod free;
mod mouselook_zoom;
pub mod presets;
pub mod second;
mod settings;
pub mod track;
pub mod vr;

pub use focus::FocusObject;
pub use free::FreeCamera;
pub use settings::{
    CameraFollowJoint, CameraPreset, CameraSettings, CameraShot, DEFAULT_FOV, FOV_RANGE, OTS_DISTANCE_RANGE, OTS_FOCUS_RANGE,
    OTS_HEIGHT_RANGE, OTS_SIDE_RANGE, SMOOTHING_RANGE, SavedViews, VrView, zoom_lens,
};

/// Reference for a rolled view, shared with flycam handoff and AgentUpdate.
/// At a vertical pole the world Z axis cannot define an up direction.
pub(crate) fn view_reference_up(direction: Vec3) -> Vec3 {
    if direction.cross(Vec3::Z).length_squared() < 1e-6 {
        Vec3::Y
    } else {
        Vec3::Z
    }
}

use crate::agent::AgentState;
use crate::scene::Scene;
use crate::world::World;
use glam::{DVec3, Mat4, Quat, Vec3, Vec4};
use std::f32::consts::{PI, TAU};
use std::time::Instant;
use uuid::Uuid;

// llagentcamera.cpp
const MIN_ZOOM_FRACTION: f32 = 0.25;
const MAX_ZOOM_FRACTION: f32 = 8.0;
const CAMERA_ZOOM_HALF_LIFE: f32 = 0.07;
const FOV_ZOOM_HALF_LIFE: f32 = 0.07;
/// The distance a camera tool's zoom drag asks is reached through two
/// smoothing stages of this half life each, on the distance's logarithm
/// (Aurora): applied at once, as LLToolCamera does, each frame took the
/// mouse's uneven motion as it came, 1 % a pixel, and the zoom jumped; one
/// stage still left its speed uneven (the human's reports of 2026-11-24).
/// The orbit of the same drag stays direct.
const DRAG_ZOOM_HALF_LIFE: f32 = 0.035;
/// How close an easing camera must be to its goal to count as settled by
/// `Camera::on_avatar`: metres for distances, a plain factor for the lens
/// zoom easing (`current_fov_zoom` toward `fov_zoom`).
const ON_AVATAR_TOLERANCE: f32 = 0.01;

/// A camera drag's zoom on its way to the distance asked
/// (`DRAG_ZOOM_HALF_LIFE`), as logarithms of the focus distance.
#[derive(Debug, Clone, Copy)]
struct DragZoom {
    goal: f32,
    mid: f32,
}
const CAMERA_LAG_HALF_LIFE: f32 = 0.25;
const MIN_CAMERA_LAG: f32 = 0.5;
const MAX_CAMERA_LAG: f32 = 5.0;
const CAMERA_COLLIDE_EPSILON: f32 = 0.1;
/// FLAGS_CAMERA_DECOUPLED (indra/llprimitive/object_flags.h).
const FLAGS_CAMERA_DECOUPLED: u32 = 1 << 20;
const MIN_CAMERA_DISTANCE: f32 = 0.1;
const MAX_CAMERA_DISTANCE_FROM_OBJECT: f32 = 496.0;
const CAMERA_FUDGE_FROM_OBJECT: f32 = 16.0;
/// The goal moved this far in one frame: no smoothing. Deliberate difference:
/// LLAgentCamera::updateCamera compares the goal with the smoothed camera, so
/// a strong smoothing (`SMOOTHING_RANGE`), left 50 m behind by a drag, jumps
/// to its goal again and again.
const MAX_CAMERA_SMOOTH_DISTANCE: f32 = 50.0;
const HEAD_BUFFER_SIZE: f32 = 0.3;
const VR_AVATAR_MIN_DOLLY: f32 = 0.2;
const LAND_MIN_ZOOM: f32 = 0.15;
const AVATAR_MIN_ZOOM: f32 = 0.5;
const OBJECT_MIN_ZOOM: f32 = 0.02;

/// Where the free camera's distance `d` sits between `min` and `max`, 0 to
/// 1 on a log scale. Deliberate difference: LLAgentCamera::getCameraZoomFraction
/// is linear, and over 0.02–496 m a slider pixel then jumps metres (#1870).
fn free_zoom_fraction(d: f32, min: f32, max: f32) -> f32 {
    if !(min > 0.0 && max > min) {
        return 0.0;
    }
    ((d.max(min) / min).ln() / (max / min).ln()).clamp(0.0, 1.0)
}

/// The distance at `t` (0 to 1) of `free_zoom_fraction`'s scale.
fn free_zoom_distance(t: f32, min: f32, max: f32) -> f32 {
    if !(min > 0.0 && max > min) {
        return min.max(max);
    }
    min * (max / min).powf(t.clamp(0.0, 1.0))
}
const GROUND_TO_AIR_CAMERA_TRANSITION_TIME: f32 = 0.5;
const GROUND_TO_AIR_CAMERA_TRANSITION_START_TIME: f32 = 0.5;
const SMOOTHING_HALF_LIFE: f32 = 0.02;
const REGION_WIDTH: f32 = 256.0;
/// LLAgentCamera::updateCamera keyboard rates.
const ORBIT_RATE: f32 = PI / 2.0;
const PAN_RATE: f32 = 5.0;
/// LLToolCamera: pixels before a drag moves the camera.
const SLOP_RANGE: f32 = 4.0;
/// CAMERA_POSITION_THRESHOLD_SQUARED (llviewermessage.cpp).
const SIT_CAMERA_THRESHOLD_SQUARED: f32 = 0.001 * 0.001;
/// Avatar.ZoomIn framing (CameraZoomDistance, CameraZoomEyeZOffset,
/// CameraZoomFocusZOffset of settings.xml).
const AVATAR_ZOOM_DISTANCE: f32 = 2.5;
const AVATAR_ZOOM_EYE_Z: f32 = 1.0;
const AVATAR_ZOOM_FOCUS_Z: f32 = 0.6;
/// Aurora's right-drag orbit rate (radians per pixel at sensitivity 1).
pub(crate) const DRAG_RATE: f32 = 0.0042;

/// The width a camera drag turns 360° across (LLToolCamera::handleHover's
/// `getWorldViewWidthScaled`, lltoolfocus.cpp): the window's width in UI
/// points, not in physical pixels. Firestorm divides by the width scaled by
/// the display and UI scale (Alchemy's code was checked: the same); the
/// physical width made the drag
/// twice as slow on a 200 % display (issue #4843).
///
/// A mouse gives counts, which the display scale does not change. A device
/// that gives a position (`absolute`: a pen tablet, a remote desktop,
/// raw_mouse.rs) gives screen pixels instead, a part of the screen that grows
/// with the scale: its drag keeps the width in pixels, so that a drag across
/// half the window turns 180° at any scale. Firestorm divides that motion by
/// the width in points too (LLWindowWin32's `WM_INPUT` scales the position to
/// the screen in pixels), which turns it twice as far at 200 %; at 100 % the
/// two are the same.
pub(crate) fn drag_width(physical_width: f32, pixels_per_point: f32, absolute: bool) -> f32 {
    if absolute {
        return physical_width.max(1.0);
    }
    let scale = if pixels_per_point.is_finite() && pixels_per_point > 0.0 {
        pixels_per_point
    } else {
        1.0
    };
    (physical_width / scale).max(1.0)
}

/// The part of a pitch of `angle` (positive: down) that LLAgent::pitch
/// (llagent.cpp) lets through: going down, not past 179° from the sky
/// (`down_from_sky`, the pitch's angle from it); going up, not closer than 5°
/// (`up_from_sky`, the view's).
///
/// Unlike LLAgent::pitch, an angle under 1e-4 rad is not dropped. The Second
/// Life viewer skips it because it rotates the agent's frame, where each
/// rotation adds rounding; Aurora keeps the pitch as one angle, which a small
/// one only moves by itself, as the yaw, which never had such a threshold.
/// Dropped, the slow vertical motions of a drag at a low Sensitivity, a low
/// Windows pointer speed (fractions of a count) or a wide window never
/// tilted the view at all.
fn pitch_step(angle: f32, down_from_sky: f32, up_from_sky: f32) -> f32 {
    if angle >= 0.0 {
        let limit = 179f32.to_radians();
        if down_from_sky + angle > limit {
            return limit - down_from_sky;
        }
    } else {
        let limit = 5f32.to_radians();
        if up_from_sky + angle < limit {
            return limit - up_from_sky;
        }
    }
    angle
}

/// LLSmoothInterpolation::getInterpolant.
fn interpolant(half_life: f32, dt: f32) -> f32 {
    if half_life <= 0.0 {
        return 1.0;
    }
    (1.0 - 2f32.powf(-dt / half_life)).clamp(0.0, 1.0)
}

/// RLVa's limits on the camera's distance to the avatar's head and to its
/// origin, only the one that holds the camera: the avatar's when its two
/// limits are equal (`@camdistmax:0`) or the origin has none, else the
/// origin's.
fn held_distance_limits(rlva: &crate::world::rlva::Rlva) -> (Option<(f32, f32)>, Option<(f32, f32)>) {
    let avatar = rlva.camera_distance_limits("setcam_avdistmin", "setcam_avdistmax");
    let origin = rlva.camera_distance_limits("setcam_origindistmin", "setcam_origindistmax");
    let avatar_locked = avatar.is_some_and(|(min, max)| min == max);
    (
        avatar.filter(|_| avatar_locked || origin.is_none()),
        origin.filter(|_| !avatar_locked),
    )
}

/// The smoothed camera this near its goal has arrived (metres).
const SMOOTHING_ARRIVED: f64 = 0.01;

fn smoothstep(x: f32) -> f32 {
    let x = x.clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}

fn angle_between(a: Vec3, b: Vec3) -> f32 {
    let (a, b) = (a.normalize_or_zero(), b.normalize_or_zero());
    a.dot(b).clamp(-1.0, 1.0).acos()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CameraMode {
    ThirdPerson,
    Follow,
    Mouselook,
}

/// Alt-camera drag (LLToolCamera::handleHover): Alt = zoom (and turn
/// around), Ctrl+Alt = orbit, Ctrl+Alt+Shift = pan.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToolMode {
    Zoom,
    Orbit,
    Pan,
}

impl ToolMode {
    pub fn from_mods(ctrl: bool, shift: bool) -> ToolMode {
        match (ctrl, shift) {
            (true, true) => ToolMode::Pan,
            (true, false) => ToolMode::Orbit,
            _ => ToolMode::Zoom,
        }
    }
}

/// Camera keys held this frame, each with its rate (0 = up, ramping to 1
/// over the first 0.25 s like get_orbit_rate).
#[derive(Debug, Clone, Copy, Default)]
pub struct CameraKeys {
    pub orbit_left: f32,
    pub orbit_right: f32,
    pub orbit_up: f32,
    pub orbit_down: f32,
    pub zoom_in: f32,
    pub zoom_out: f32,
    pub pan_left: f32,
    pub pan_right: f32,
    pub pan_up: f32,
    pub pan_down: f32,
    pub roll_left: f32,
    pub roll_right: f32,
}

impl CameraKeys {
    fn any(&self) -> bool {
        [
            self.orbit_left,
            self.orbit_right,
            self.orbit_up,
            self.orbit_down,
            self.zoom_in,
            self.zoom_out,
            self.pan_left,
            self.pan_right,
            self.pan_up,
            self.pan_down,
            self.roll_left,
            self.roll_right,
        ]
        .iter()
        .any(|r| *r > 0.0)
    }
}

/// Walking uses projected physical gaze; body yaw never changes the VR rig.
pub fn vr_walk_yaw(rig_view: Mat4, head_rotation: Quat) -> f32 {
    let world = rig_view.inverse();
    let forward = world.transform_vector3(head_rotation * Vec3::NEG_Z);
    let right = world.transform_vector3(head_rotation * Vec3::X);
    let heading = aurora_render::stereo_view::horizontal_heading(forward, right);
    heading.y.atan2(heading.x)
}

/// What the frame update needs besides the world.
pub struct FrameInput {
    pub dt: f32,
    pub now: Instant,
    /// Left button held on the avatar (mouse steering): no flight lag.
    pub steering: bool,
    /// Build tools open: no smoothing (LLToolMgr::inBuildMode).
    pub build_mode: bool,
    /// Focus object belongs to the edit selection: follow it only on request.
    pub edit_tracking: Option<bool>,
    /// The animated left system eye relative to the rendered avatar root
    /// (LLVOAvatar::updateHeadOffset reads `mEyeLeftp` alone): the seated
    /// and ground-sit mouselook eye, also with eye following on. Consumed
    /// after skeleton evaluation.
    pub eye_offset: Option<Vec3>,
    /// The animated point between the eyes relative to the rendered avatar
    /// root: the standing mouselook eye with "Attach the camera between the
    /// eyes" on (Aurora's own option, which the Legacy Viewer does not have).
    pub eye_midpoint: Option<Vec3>,
    /// Selected skeleton joint's displacement from rest, after pose evaluation.
    pub follow_joint_offset: Option<Vec3>,
    /// The head joint as last posed, relative to the rendered avatar root:
    /// where RLVa measures the camera's distance to the avatar from.
    pub head_offset: Option<Vec3>,
    pub draw_distance: f32,
    /// The main region's width (LLWorld::mWidth, which follows the region).
    pub region_width: f32,
    pub aspect: f32,
}

/// Our avatar this frame (render space).
#[derive(Debug, Clone, Copy)]
struct AvatarFrame {
    /// getAvatarRootPosition: the root joint, hover height removed unless
    /// HoverHeightAffectsCamera.
    root: Vec3,
    /// gAgent.getPositionGlobal: the avatar object's position.
    position: Vec3,
    /// Scripted follow also respects the hover-camera preference.
    follow_root: Vec3,
    /// Seated avatar render rotation, including its local rotation.
    rotation: Option<Quat>,
    /// Complete rendered root, including hover even when camera hover is off.
    render_root: Vec3,
    /// Rendered body rotation, also available without a seat parent.
    render_rotation: Quat,
    /// Rotation of the object we sit on.
    seat: Option<Quat>,
    /// Id of the object we sit on.
    seat_id: Option<Uuid>,
    /// The vehicle's FLAGS_CAMERA_DECOUPLED (VEHICLE_FLAG_CAMERA_DECOUPLED):
    /// the mouselook aim stays in the world instead of the seat.
    camera_decoupled: bool,
}

#[derive(Debug, Clone, Copy)]
struct Animation {
    start_camera: Vec3,
    start_focus: Vec3,
    elapsed: f32,
    duration: f32,
    orbit: bool,
}

fn orbit_angle(from: Vec3, to: Vec3) -> f32 {
    let angle = to.y.atan2(to.x) - from.y.atan2(from.x);
    if angle > PI {
        angle - TAU
    } else if angle < -PI {
        angle + TAU
    } else {
        angle
    }
}

impl Animation {
    fn camera(&self, camera: Vec3, focus: Vec3, k: f32) -> Vec3 {
        if !self.orbit || k <= 0.0 || k >= 1.0 || (self.start_camera == camera && self.start_focus == focus) {
            return self.start_camera.lerp_monotonic(camera, k);
        }
        let from = self.start_camera - self.start_focus;
        let to = camera - focus;
        let (start_distance, end_distance) = (from.length(), to.length());
        if start_distance < MIN_CAMERA_DISTANCE || end_distance < MIN_CAMERA_DISTANCE {
            return self.start_camera.lerp_monotonic(camera, k);
        }
        // Appearance's half-turn must go around the avatar, not through it.
        // Interpolate elevation and distance independently of the azimuth.
        let yaw = from.y.atan2(from.x) + orbit_angle(from, to) * k;
        let pitch = from.z.atan2(from.truncate().length());
        let pitch = pitch + (to.z.atan2(to.truncate().length()) - pitch) * k;
        let distance = start_distance + (end_distance - start_distance) * k;
        self.start_focus.lerp_monotonic(focus, k) + Vec3::new(yaw.cos() * pitch.cos(), yaw.sin() * pitch.cos(), pitch.sin()) * distance
    }
}

/// llSetCameraEyeOffset / llSetCameraAtOffset of the object we sit on.
#[derive(Debug, Clone, Copy)]
struct SitCamera {
    object: Uuid,
    eye: Vec3,
    at: Vec3,
}

/// While seated the agent frame is relative to the seat (setupSitCamera).
#[derive(Debug, Clone, Copy)]
struct Seat {
    local_yaw: f32,
    written_yaw: f32,
    /// The linkset sat on: another one is a new sit, from the heading the
    /// agent has then (getOffObject then sitOnObject's setupSitCamera).
    object: Option<Uuid>,
}

/// A target switch remains pending until its headset translation settles.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum VrAvatarArrival {
    #[default]
    Idle,
    Waiting,
    Settling,
}

/// An alt-camera drag in progress (LLToolCamera).
#[derive(Debug, Clone, Copy, Default)]
struct Tool {
    accum_x: f32,
    accum_y: f32,
    outside_x: bool,
    outside_y: bool,
    steering: bool,
}

/// Lens ownership while restored photographic framing is active.
#[derive(Clone, Copy)]
enum PhotoFramingLens {
    Displaced(Option<(f32, f32)>),
    NewFlight,
}

#[derive(Clone)]
pub struct Camera {
    pub mode: CameraMode,
    last_mode: CameraMode,
    /// Mouselook entered as the over-the-shoulder view
    /// (`CameraSettings::over_the_shoulder`): mouselook's controls, the
    /// camera behind the shoulder and the avatar shown.
    shoulder: bool,
    /// On the way from the shoulder to the eyes (`anim`).
    leaving_shoulder: bool,
    /// On the way from the shoulder back to the third person: the glide
    /// (`anim`), then what the position smoothing still lags behind. Back to
    /// a script's follow camera, which starts from the shoulder's place: as
    /// long as it has not come to rest.
    shoulder_to_third: bool,
    /// The place shown is a free camera's, the flycam's or the Director's
    /// track's: as of the last `update`, one started or ended since shows
    /// nothing yet.
    own_view: bool,
    /// RLVa just ended the shoulder view: no glide this frame, whatever else
    /// starts one.
    cut_to_eyes: bool,
    /// How far from the head the shoulder view can be, as of the last frame.
    shoulder_reach: f32,
    /// The part of the shoulder offset the simulator's plane leaves, eased.
    shoulder_fraction: f32,
    /// Final camera position and point looked at (render space).
    pub position: Vec3,
    pub target: Vec3,
    pub fov_y: f32,
    pub near: f32,
    vr_mode: Option<VrView>,
    seat_camera_heading: Option<f32>,
    vr_seat_turn: f32,
    vr_native_pose: Option<(Vec3, Vec3)>,
    vr_center_offset: Vec3,
    vr_center_goal: Option<Vec3>,
    vr_frame_on_entry: bool,
    vr_avatar_arrival: VrAvatarArrival,
    vr_framing_active: u8,
    vr_movement_input: bool,
    vr_orbit_input: bool,
    vr_zoom_boom_z: Option<f32>,
    vr_pan_offset: Vec3,
    avatar_pan_offset: Vec3,
    gamepad_pan_active: bool,
    vr_travel_heading: Option<Vec3>,
    vr_input: vr::FramingInput,
    vr_head: Option<aurora_render::HeadPose>,
    vr_heading_offset: f32,
    vr_body_offset: Vec3,
    vr_last_frame: Option<Instant>,
    vr_last_eye: Option<Vec3>,
    /// Camera heading relative to the avatar (see the module note).
    pub orbit_yaw: f32,
    /// Pitch of the agent frame in third person (LLAgent::pitch), radians,
    /// positive looking down.
    pitch: f32,
    focus_on_avatar: bool,
    /// mFocusTargetGlobal.
    focus_target: Vec3,
    focus_object: Option<Uuid>,
    gamepad_follow_avatar: bool,
    focus_geom: Option<FocusObject>,
    focus_object_offset: Vec3,
    /// The focus left the avatar by unlocking the avatar shot in place (a
    /// pan, an orbit or a zoom by keys or the Controls window), not by
    /// picking another point: the body-part camera keeps following there.
    /// Cleared as soon as the focus is set anywhere else.
    joint_follow_unlocked: bool,
    /// mCameraFocusOffsetTarget / mCameraFocusOffset: camera minus focus.
    focus_offset_target: Vec3,
    focus_offset: Vec3,
    zoom_fraction: f32,
    target_distance: f32,
    current_distance: f32,
    /// Leaving mouselook restarts both distances at the minimum; until
    /// the first third-person frame computes the real target distance
    /// the view is not settled, however well the distances agree.
    distance_target_pending: bool,
    /// The camera still eases out of the head after mouselook
    /// (`change_to_third_person`): set there, cleared once the distance is
    /// first reached. A wall changes the target distance too, but that is
    /// tracking and never sets it.
    leaving_head: bool,
    lag: Vec3,
    time_in_air: f32,
    collide_plane: Vec4,
    sit_camera: Option<SitCamera>,
    /// A preset or a view the user chose shows in place of the seat's own
    /// camera (`show_preset`), until a reset or the next seat.
    seat_camera_aside: bool,
    follow: follow::Simulation,
    follow_available: bool,
    force_mouselook: bool,
    seat: Option<Seat>,
    fov_zoom: f32,
    current_fov_zoom: f32,
    /// A camera drag's zoom still on its way (`follow_drag_zoom`): it ends
    /// its glide once the button is released.
    drag_zoom: Option<DragZoom>,
    /// The right button held in mouselook (`mouselook_zoom.rs`).
    ml_zoom: mouselook_zoom::MouselookZoom,
    gamepad_ml_zoom: mouselook_zoom::GamepadZoom,
    /// The viewing angle the Controls window's zoom holds in mouselook with
    /// the free pointer (`CameraSettings::mouselook_free_cursor`): session
    /// only, back to the settings' angle when mouselook or the mode ends.
    free_lens: Option<f32>,
    /// mCameraVirtualPositionAgent: camera target before the FOV push-out.
    virtual_position: Vec3,
    /// What the last update left for the next ones: from the camera and from
    /// its target to where they glide (the animation, the smoothing). Zero
    /// at rest (`framing`).
    travel: (Vec3, Vec3),
    anim: Option<Animation>,
    /// In double precision, as LLAgentCamera's LLVector3d: a strong smoothing
    /// moves by less than a step of the f32 coordinates in a frame, and would
    /// stop short of its goal (`SMOOTHING_RANGE`).
    smoothing_last_global: DVec3,
    smoothing_last_agent: DVec3,
    /// Where the camera was asked to be in the last frame, before smoothing:
    /// what `MAX_CAMERA_SMOOTH_DISTANCE` compares with.
    smoothing_goal_global: DVec3,
    smoothing_goal_agent: DVec3,
    smoothing_stop: bool,
    tool: Option<Tool>,
    avatar: AvatarFrame,
    head: Vec3,
    draw_distance: f32,
    region_width: f32,
    /// DisableCameraConstraints, as of the last frame.
    unconstrained: bool,
    /// Our avatar's id (the alt-camera focus object of unlockView).
    own: Uuid,
    dt: f32,
    initialized: bool,
    /// The photo window's free camera: while set, the view is its own and
    /// the rest of the camera waits behind the avatar (`free.rs`).
    free: Option<FreeCamera>,
    pub flycam: Option<crate::joystick::flycam::Flycam>,
    /// Lens retained when flycam stops, until a reset or avatar movement.
    flycam_lens: Option<(f32, f32)>,
    /// Restored photo framing may displace a lens or be followed by a new
    /// flight. Only the current owner may retain its lens on close.
    photo_framing_lens: Option<PhotoFramingLens>,
    /// A passing pan of the view only (the region restart's shake,
    /// `world::region_restart::view_shake`): the eye and what it looks at
    /// move together, the camera itself does not.
    pub shake: Vec3,
    /// Roll of the view around its direction (radians, positive turns the
    /// picture clockwise): the photo viewfinder's tilt, 0 elsewhere.
    pub roll: f32,
    /// A view imposed for one frame (a face of the 360° snapshot,
    /// `app/capture_360.rs`): the eye where the camera is, the view along
    /// `forward` with `up`, `fov_y` high; nothing else of the camera moves,
    /// and nothing clears it but its owner.
    pub fixed_view: Option<FixedView>,
    /// Where the camera really was before `fixed_view` put it at the eye
    /// (`release_fixed_view` brings it back).
    fixed_real_position: Option<Vec3>,
    /// The Director's track (`track.rs`) playing or scrubbed: while set, the
    /// view is this pose and whatever camera was there (the avatar's, the
    /// free camera, the flycam) waits behind it, with the roll kept here.
    track: Option<(track::Pose, f32)>,
    /// The camera sits at an RLVa `setcam_*distmin` / `distmax` limit this
    /// frame, measured from `rlva_origin` (LLAgentCamera's m_fRlvMinDist,
    /// m_fRlvMaxDist and m_posRlvRefGlobal): the zoom stops there too.
    rlva_at_min: bool,
    rlva_at_max: bool,
    rlva_origin: Vec3,
    /// What RLVa's two distance limits are measured from, as of the last
    /// frame of a third-person or follow view under RLVa: our head, and the
    /// place the avatar's own view gives the camera.
    rlva_references: (Vec3, Vec3),
    /// The direction in which `third_person_camera` placed the camera behind
    /// the avatar this frame: the line the zoom of the avatar's own view
    /// moves it along.
    boom_direction: Option<Vec3>,
    /// The distance behind the avatar at which its own view meets the limit
    /// it is held at this frame (#3356): what the wheel and the keys zoom
    /// from, and up to.
    rlva_boom: Option<f32>,
    /// What RLVa holds of the avatar view, as of the last `update`: the
    /// wheel, the keys and a mode change come between two frames, and must
    /// see the offsets the camera is placed with and the same refusal of
    /// mouselook.
    rlva: crate::world::rlva::camera::CameraView,
}

/// A view imposed on the camera for a frame (`Camera::fixed_view`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FixedView {
    /// The eye, the same for every face (no parallax between them).
    pub eye: Vec3,
    pub forward: Vec3,
    pub up: Vec3,
    pub fov_y: f32,
}

impl Default for Camera {
    fn default() -> Self {
        let s = CameraSettings::default();
        let distance = s.camera_offset().length() * s.offset_scale;
        let start = Vec3::new(128.0, 128.0, 25.0);
        Camera {
            mode: CameraMode::ThirdPerson,
            last_mode: CameraMode::ThirdPerson,
            shoulder: false,
            leaving_shoulder: false,
            shoulder_to_third: false,
            own_view: false,
            cut_to_eyes: false,
            shoulder_reach: 0.0,
            shoulder_fraction: 1.0,
            position: Vec3::new(120.0, 128.0, 30.0),
            target: Vec3::new(128.0, 128.0, 28.0),
            fov_y: DEFAULT_FOV,
            near: 0.1,
            vr_mode: None,
            seat_camera_heading: None,
            vr_seat_turn: 0.0,
            vr_native_pose: None,
            vr_center_offset: Vec3::ZERO,
            vr_center_goal: None,
            vr_frame_on_entry: false,
            vr_avatar_arrival: VrAvatarArrival::Idle,
            vr_framing_active: 0,
            vr_movement_input: false,
            vr_orbit_input: false,
            vr_zoom_boom_z: None,
            vr_pan_offset: Vec3::ZERO,
            avatar_pan_offset: Vec3::ZERO,
            gamepad_pan_active: false,
            vr_travel_heading: None,
            vr_input: vr::FramingInput::default(),
            vr_head: None,
            vr_heading_offset: 0.0,
            vr_body_offset: Vec3::ZERO,
            vr_last_frame: None,
            vr_last_eye: None,
            orbit_yaw: 0.0,
            pitch: 0.0,
            focus_on_avatar: true,
            focus_target: Vec3::ZERO,
            focus_object: None,
            joint_follow_unlocked: false,
            gamepad_follow_avatar: false,
            focus_geom: None,
            focus_object_offset: Vec3::ZERO,
            // CameraOffsetBuild
            focus_offset_target: Vec3::new(-6.0, 0.0, 6.0),
            focus_offset: Vec3::new(-6.0, 0.0, 6.0),
            zoom_fraction: 1.0,
            target_distance: distance,
            current_distance: distance,
            distance_target_pending: false,
            leaving_head: false,
            lag: Vec3::ZERO,
            time_in_air: 0.0,
            collide_plane: Vec4::ZERO,
            sit_camera: None,
            seat_camera_aside: false,
            follow: Default::default(),
            follow_available: false,
            force_mouselook: false,
            seat: None,
            fov_zoom: 0.0,
            current_fov_zoom: 0.0,
            drag_zoom: None,
            ml_zoom: Default::default(),
            gamepad_ml_zoom: Default::default(),
            free_lens: None,
            virtual_position: Vec3::ZERO,
            travel: (Vec3::ZERO, Vec3::ZERO),
            anim: None,
            smoothing_last_global: DVec3::ZERO,
            smoothing_last_agent: DVec3::ZERO,
            smoothing_goal_global: DVec3::ZERO,
            smoothing_goal_agent: DVec3::ZERO,
            smoothing_stop: false,
            tool: None,
            avatar: AvatarFrame {
                root: start,
                position: start,
                follow_root: start,
                rotation: None,
                render_root: start,
                render_rotation: Quat::IDENTITY,
                seat: None,
                seat_id: None,
                camera_decoupled: false,
            },
            head: start + Vec3::Z * 0.7,
            draw_distance: 128.0,
            region_width: REGION_WIDTH,
            unconstrained: false,
            own: Uuid::nil(),
            dt: 0.0,
            initialized: false,
            free: None,
            flycam: None,
            flycam_lens: None,
            photo_framing_lens: None,
            fixed_view: None,
            fixed_real_position: None,
            shake: Vec3::ZERO,
            roll: 0.0,
            track: None,
            rlva_at_min: false,
            rlva_at_max: false,
            rlva_origin: Vec3::ZERO,
            rlva_references: (Vec3::ZERO, Vec3::ZERO),
            boom_direction: None,
            rlva_boom: None,
            rlva: Default::default(),
        }
    }
}

/// The most an animated joint's movement may carry the body-part camera,
/// before the intensity: animations move a joint well under this, so a
/// larger offset is a reference mismatch, and the camera must not fly off.
const FOLLOW_JOINT_MAX_OFFSET: f32 = 2.0;

/// The poser's framings (Aurora, #2477; the Legacy Viewer's poser never
/// moves the camera). Only explicit actions ask for one: opening the poser,
/// and a click that selects a joint.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PoserFraming {
    /// The poser opened: the whole avatar in view.
    Open,
    /// A joint was click-selected: closer, to see what is edited.
    Joint,
}

/// The farthest the opening framing leaves the camera from the avatar's
/// pelvis: the whole body fits at the default field of view.
const POSER_OPEN_FARTHEST: f32 = 4.2;
/// The farthest a joint's framing leaves the camera from that joint.
const POSER_JOINT_FARTHEST: f32 = 2.8;
/// The poser's framing keeps the camera's distance within this range, so
/// that a camera far off or inside the body comes to a working distance.
const POSER_FRAME_MIN_DISTANCE: f32 = 1.8;
const POSER_FRAME_MAX_DISTANCE: f32 = 5.0;

impl PoserFraming {
    fn farthest(self) -> f32 {
        match self {
            Self::Open => POSER_OPEN_FARTHEST,
            Self::Joint => POSER_JOINT_FARTHEST,
        }
    }
}

fn follow_joint_intensity_scale(percent: u16) -> f32 {
    f32::from(percent.min(500)) / 100.0
}

impl Camera {
    /// The camera follows the avatar (LLAgentCamera::getFocusOnAvatar).
    pub fn focus_on_avatar(&self) -> bool {
        self.focus_on_avatar
    }

    /// The camera has left our avatar: locked on something else (alt-camera
    /// on land, on an object, on another resident), flying free, or the
    /// photo window's free camera. Locked on our own avatar, the view that
    /// turns around us, it has not: the mini-map then stays on the avatar.
    pub fn away_from_avatar(&self) -> bool {
        let own = (!self.own.is_nil()).then_some(self.own);
        self.flycam.is_some() || self.free.is_some() || (!self.focus_on_avatar && own.is_some() && self.focus_object != own)
    }

    pub fn mouselook(&self) -> bool {
        self.mode == CameraMode::Mouselook
    }

    /// Mouselook seen over the shoulder (Megapahit's CAMERA_MODE_OTS): the
    /// controls are mouselook's, the camera is behind the avatar.
    pub fn shoulder_view(&self) -> bool {
        self.mouselook() && self.shoulder
    }

    /// The camera is at the shoulder, or still on its way from there to the
    /// eyes.
    pub fn at_or_leaving_shoulder(&self) -> bool {
        self.mouselook() && (self.shoulder || self.leaving_shoulder && self.anim.is_some())
    }

    /// The place shown is one the shoulder view gave: what is taken from
    /// there and stays there (the 360° capture) is held to RLVa's distance
    /// limits as that view is, on its way out to the eyes or to the third
    /// person too. (A glide that has just ended is where it was going.) A
    /// free camera, the flycam or the Director's track shows its own place,
    /// also while a script's follow camera waits where the shoulder left it.
    pub fn placed_by_shoulder(&self) -> bool {
        !self.own_view && !self.first_person_view() && (self.at_or_leaving_shoulder() || self.shoulder_to_third)
    }

    /// RLVa holds the camera nearer to the avatar than the shoulder view
    /// can be (`@setcam_avdistmax`): the first person takes its place.
    fn shoulder_refused(&self, rlva: &crate::world::rlva::Rlva) -> bool {
        rlva.enabled() && rlva.camera_limit("setcam_avdistmax", f32::INFINITY, false) < self.shoulder_reach
    }

    /// LLAgentCamera::cameraMouselook: visibility changes only once the
    /// incoming transition reaches the head buffer, not on the mode request.
    /// Over the shoulder the avatar stays shown (Megapahit's
    /// LLAgent::needsRenderAvatar / needsRenderHead for CAMERA_MODE_OTS).
    pub fn first_person_view(&self) -> bool {
        self.mouselook() && !self.shoulder && self.last_mode == CameraMode::Mouselook
    }

    pub fn needs_animated_eyes(&self, agent: &AgentState, s: &CameraSettings) -> bool {
        self.mouselook() && (agent.is_sitting() || s.mouselook_follow_eyes)
    }

    /// Body-part tracking needs the current skeleton pose before computing
    /// the shot. It follows the avatar shot, the avatar itself picked as the
    /// focus, and that shot reframed in place; a point picked on land, water
    /// or another object stays still. Never in a VR view: the headset sits at
    /// the camera position, and moving it with the avatar's head or pelvis
    /// would bob the whole world in the headset (motion sickness).
    pub fn needs_animated_joint(&self, s: &CameraSettings) -> bool {
        self.third_person()
            && self.vr_mode.is_none()
            && s.third_person_follow_joint.is_some()
            && (self.focus_on_avatar || self.joint_follow_unlocked || (!self.own.is_nil() && self.focus_object == Some(self.own)))
    }

    pub fn forward(&self) -> Vec3 {
        if let Some(fixed) = self.fixed_view {
            return fixed.forward;
        }
        (self.target - self.position).normalize_or(Vec3::X)
    }

    /// The point the camera is locked on (alt-camera), if not the avatar.
    pub fn focus_point(&self) -> Option<Vec3> {
        (!self.focus_on_avatar).then_some(self.focus_target)
    }

    pub fn focus_object_id(&self) -> Option<Uuid> {
        (!self.focus_on_avatar).then_some(self.focus_object).flatten()
    }

    /// Look-at uses the original pick. The camera may track its wearer.
    pub fn look_at_focus_object_id(&self) -> Option<Uuid> {
        self.focus_object_id()
            .map(|id| self.focus_geom.and_then(|geom| geom.picked_attachment).unwrap_or(id))
    }

    pub fn third_person(&self) -> bool {
        self.mode == CameraMode::ThirdPerson
    }

    /// The camera is on the avatar, settled: a reset would not move it.
    /// Common to both modes that can hold the view: focus on the avatar, no
    /// roll or lens-zoom offset (the lens zoom itself still easing counts
    /// as unsettled), no pan, and no other camera (flycam, free camera, a
    /// track, an imposed fixed view) holding the view. Third
    /// person adds: no orbit or pitch, the settings' zoom framing and,
    /// after mouselook, the boom distance reached once (it eases out from
    /// `MIN_CAMERA_DISTANCE` with no animation running: `leaving_head`).
    /// At any other time the distance does not count: a wall behind the
    /// avatar holds the camera closer and lets it out again as the avatar
    /// walks away, which no reset changes. The
    /// position smoothing's lag does not count either: while the avatar turns
    /// or moves the smoothed eye trails its goal by more than the
    /// tolerance for as long as it turns, and that lag is tracking, not
    /// a view offset a reset removes — gating on it would keep Escape
    /// from cancelling a pilot whose whole job is turning the avatar.
    /// Scripted follow adds only that a scripted camera is available: the
    /// displayed eye is derived from the scripted one every frame through
    /// the same constraints (`calc_camera_target`'s draw-distance clamp
    /// and terrain raise, then the RLVa distance limit in `update`), and
    /// no smoothing runs in Follow, so with no glide running the camera
    /// already sits at the constrained scripted pose a reset returns to
    /// (`change_to_default` stays in Follow) — comparing against any
    /// particular eye would chase each of those constraints in turn. Its
    /// pitch and orbit are part of the scripted pose, not offsets a reset
    /// removes. Mouselook is never settled here: Escape leaves it by
    /// resetting. Escape uses this to choose between recentring the
    /// camera and cancelling a follow (`App::escape_reset_camera_view`).
    pub fn on_avatar(&self) -> bool {
        self.anim.is_none() && self.settled_except_animation() && (self.mode != CameraMode::ThirdPerson || !self.leaving_head)
    }

    /// The pose configuration a reset leaves, without its running
    /// animation and without the boom distance and position smoothing
    /// having caught up: a reset glide already running toward this pose
    /// (or the boom still easing out of mouselook) is left to finish by
    /// Escape instead of being restarted, which would prolong the very
    /// state that blocks cancellation; once it lands (after mouselook,
    /// once the boom has reached its distance), `on_avatar` cancels the
    /// pilot.
    pub(crate) fn settled_except_animation(&self) -> bool {
        let common = self.focus_on_avatar
            && self.roll == 0.0
            && self.fov_zoom == 0.0
            && self.current_fov_zoom.abs() <= ON_AVATAR_TOLERANCE
            && self.avatar_pan_offset == Vec3::ZERO
            && self.flycam.is_none()
            && self.flycam_lens.is_none()
            && self.free.is_none()
            && self.track.is_none()
            && self.fixed_view.is_none()
            && self.drag_zoom.is_none()
            && !self.seat_camera_aside;
        if !common {
            return false;
        }
        match self.mode {
            CameraMode::ThirdPerson => {
                !self.distance_target_pending
                    && self.orbit_yaw == 0.0
                    && self.pitch.abs() <= ON_AVATAR_TOLERANCE
                    && self.zoom_fraction == 1.0
            }
            CameraMode::Follow => self.follow_available,
            CameraMode::Mouselook => false,
        }
    }

    fn left_axis(&self) -> Vec3 {
        Vec3::Z.cross(self.forward()).normalize_or(Vec3::Y)
    }

    fn up_axis(&self) -> Vec3 {
        self.forward().cross(self.left_axis()).normalize_or(Vec3::Z)
    }

    /// The agent frame: heading and pitch, in the seat's frame when seated.
    fn frame_rotation(&self, agent: &AgentState) -> Quat {
        let pitch = Quat::from_rotation_y(self.pitch);
        match (self.avatar.seat, self.seat) {
            (Some(_), _) if self.vr_mode == Some(VrView::Avatar) => {
                // Level the boom before orbiting. Flattening the view after a
                // seat-local orbit can reverse the projected heading.
                Quat::from_rotation_z(self.seat_camera_heading.unwrap_or(agent.yaw) + self.orbit_yaw)
            }
            (Some(seat), Some(s)) => seat * Quat::from_rotation_z(s.local_yaw + self.orbit_yaw) * pitch,
            _ => Quat::from_rotation_z(agent.yaw + self.orbit_yaw) * pitch,
        }
    }

    /// LLAgentCamera::getCurrentCameraOffset and getCurrentFocusOffset:
    /// the camera and the point it looks at, in the avatar's frame (a saved
    /// camera position).
    pub fn current_offsets(&self, agent: &AgentState) -> (Vec3, Vec3) {
        let inverse = self.avatar_frame(agent).1.inverse();
        // mThirdPersonHeadOffset, as `update` places the camera
        let head = if self.avatar.seat.is_some() { Vec3::ZERO } else { Vec3::Z };
        (
            inverse * (self.position - self.avatar.root - head),
            inverse * (self.target - self.avatar.position),
        )
    }

    /// Where the avatar is and which way it faces, the frame of a camera
    /// preset held by it.
    pub fn avatar_frame(&self, agent: &AgentState) -> (Vec3, Quat) {
        let rotation = match (self.avatar.seat, self.seat) {
            (Some(seat), Some(s)) => seat * Quat::from_rotation_z(s.local_yaw),
            _ => Quat::from_rotation_z(agent.yaw),
        };
        (self.avatar.root, rotation)
    }

    /// Our avatar's root as it is drawn, and how its body is turned: with the
    /// vehicle it sits on, and as it stands in the photo mode's frozen world.
    /// For what goes with the body (the studio lights that follow it).
    pub fn drawn_avatar(&self) -> (Vec3, Quat) {
        (self.avatar.render_root, self.avatar.render_rotation)
    }

    // ------------------------------------------------------------ transitions

    /// LLAgentCamera::startCameraAnimation.
    fn start_animation(&mut self, s: &CameraSettings) {
        // a new view: a drag's zoom stops its glide
        self.drag_zoom = None;
        self.anim = Some(Animation {
            start_camera: self.position,
            start_focus: self.target,
            elapsed: 0.0,
            duration: 0.0,
            orbit: false,
        });
        self.set_animation_duration(s.zoom_time, true);
    }

    /// LLAgentCamera::setAnimationDuration: never cut a running animation short.
    fn set_animation_duration(&mut self, duration: f32, restart: bool) {
        if let Some(a) = &mut self.anim {
            a.duration = if restart {
                duration
            } else {
                duration.max((a.duration - a.elapsed).max(0.0))
            };
        }
    }

    /// LLViewMouselook (View › Mouselook, M). With the over-the-shoulder
    /// setting it enters and leaves that view instead (Megapahit's
    /// LLViewMouselook: changeCameraToOTS / changeCameraFromOTS); the other
    /// ways into mouselook stay first person, as there.
    pub fn toggle_mouselook(&mut self, agent: &mut AgentState, s: &CameraSettings) {
        if self.mouselook() {
            self.change_to_default(agent, s);
        } else if s.enable_mouselook && !self.rlva.no_mouselook {
            self.enter_mouselook(agent, s, true, s.over_the_shoulder);
        }
    }

    /// Take what RLVa holds of the view now: once a frame, and before a
    /// mode its own commands force, which the restrictions that came with
    /// them in the same message already bind.
    pub fn read_rlva(&mut self, rlva: &crate::world::rlva::Rlva) {
        self.rlva = rlva.camera_view();
    }

    /// LLAgentCamera::getCameraOffsetInitial: the offset behind the avatar,
    /// RLVa's (`@setcam_eyeoffset`) before the user's.
    fn offset_initial(&self, s: &CameraSettings) -> Vec3 {
        self.rlva.eye_offset.unwrap_or_else(|| s.camera_offset())
    }

    /// LLAgentCamera::getFocusOffsetInitial (`@setcam_focusoffset`).
    fn focus_initial(&self, s: &CameraSettings) -> Vec3 {
        self.rlva.focus_offset.unwrap_or_else(|| s.focus_offset())
    }

    /// LLAgentCamera::getCameraOffsetScale (`@setcam_eyeoffsetscale`).
    fn offset_scale(&self, s: &CameraSettings) -> f32 {
        self.rlva.eye_offset_scale.unwrap_or(s.offset_scale)
    }

    /// The distance behind the avatar at a zoom fraction of 1, never zero:
    /// what the zoom fraction is a fraction of. The zoom must measure it on
    /// the offsets the camera is placed with, or each wheel click is off by
    /// the ratio of the two and the zoom runs away (#3372).
    fn initial_distance(&self, s: &CameraSettings) -> f32 {
        (self.offset_initial(s).length() * self.offset_scale(s)).max(0.001)
    }

    /// LLAgentCamera::changeCameraToMouselook: refused up front where RLVa
    /// forbids mouselook (RlvActions::canChangeToMouselook), so that the
    /// view never enters it to be thrown out a frame later, the cursor taken
    /// in between (#3357). The wheel then stops at the closest zoom.
    /// LLAgentCamera::changeCameraToMouselook: the first-person view, also
    /// out of the over-the-shoulder one (an RLVa `@setcam_mode=mouselook`
    /// asks for the first person).
    pub fn change_to_mouselook(&mut self, agent: &mut AgentState, s: &CameraSettings, animate: bool) {
        if !s.enable_mouselook || self.rlva.no_mouselook {
            return;
        }
        self.enter_mouselook(agent, s, animate, false);
    }

    fn enter_mouselook(&mut self, agent: &mut AgentState, s: &CameraSettings, animate: bool, shoulder: bool) {
        if self.mouselook() {
            if self.shoulder && !shoulder {
                self.shoulder = false;
                if animate {
                    // Keep the avatar visible until the camera reaches the eyes.
                    self.last_mode = CameraMode::ThirdPerson;
                    self.leaving_shoulder = true;
                    self.start_animation(s);
                }
            }
            return;
        }
        self.clear_avatar_pan();
        // mouselook ends the free camera (the flycam's toggle the other way)
        self.free = None;
        self.clear_flycam();
        // the view keeps its direction: the avatar turns to it, unless a
        // script holds left and right (#3450): LLAgentCamera::changeCameraTo-
        // Mouselook never turns the avatar, so the body keeps its heading and
        // the view comes back along it
        if !agent.rotate_grabbed {
            agent.yaw += self.orbit_yaw;
        }
        self.orbit_yaw = 0.0;
        agent.pitch = -self.pitch;
        self.pitch = 0.0;
        self.last_mode = self.mode;
        self.mode = CameraMode::Mouselook;
        // LLAgentCamera::changeCameraToOTS (Megapahit viewer): mouselook's
        // input with the camera at the shoulder, reached through the same
        // ZoomTime transition as mouselook
        self.shoulder = shoulder;
        self.shoulder_fraction = 1.0;
        self.leaving_shoulder = false;
        if animate {
            self.start_animation(s);
        } else {
            self.anim = None;
        }
    }

    /// LLAgentCamera::changeCameraToDefault.
    pub fn change_to_default(&mut self, agent: &mut AgentState, s: &CameraSettings) {
        if self.follow_available && self.vr_mode.is_none() {
            self.change_to_follow(agent, s);
        } else {
            self.change_to_third_person(agent, s, true);
        }
    }

    /// The retained lens is keyed to the raw preference, not the effective
    /// settings a script or the window aspect can modify. A forced FOV
    /// supersedes it; other limits bound the rendered angle, not ownership.
    fn retained_fov(&self, preference: f32, world: &World, aspect: f32) -> Option<f32> {
        let (_, lens) = self
            .flycam_lens
            .filter(|&(original, lens)| original == preference && lens != original)?;
        if world.rlva.enabled() && self.flycam.is_none() {
            if world.rlva.camera_value("setcam_fov").is_some() {
                return None;
            }
            return Some(world.rlva.camera_fov_limits(aspect).map_or(lens, |(min, max)| lens.clamp(min, max)));
        }
        Some(lens)
    }

    /// zoom, the free pointer mode's Controls window zoom, a retained
    /// flycam lens, or the effective setting (CameraAngle).
    fn base_fov(&self, s: &CameraSettings, retained: Option<f32>) -> f32 {
        if self.mouselook() {
            if let Some(angle) = self.ml_zoom.angle().or_else(|| self.gamepad_ml_zoom.angle()) {
                return angle;
            }
            if s.mouselook_free_cursor
                && let Some(angle) = self.free_lens
            {
                return angle;
            }
        }
        retained.unwrap_or(s.fov)
    }

    /// The viewing angle narrowed by the field of view correction
    /// (LLAgentCamera::updateCamera), never under LLCamera::getMinView (5°,
    /// more in a narrow window) as LLViewerCamera::setView caps it: the
    /// correction alone goes down to a thousandth of the angle, a sliver of
    /// the focused object filling the screen. An angle already narrower
    /// (`base_fov`) stays as it is.
    fn zoomed_fov(&self, s: &CameraSettings, aspect: f32, retained: Option<f32>) -> f32 {
        let base = self.base_fov(s, retained);
        (base / (1.0 + self.current_fov_zoom)).max(mouselook_zoom::min_view(aspect).min(base))
    }

    pub fn reset_gamepad_mouselook_zoom(&mut self) {
        self.gamepad_ml_zoom.reset();
    }

    /// Apply the command and retire the previous lens together. A repeated
    /// force is still a new command; a refusal must not disturb the view.
    pub fn apply_rlva_camera_force(&mut self, rlva: &mut crate::world::rlva::Rlva, actor: Uuid, command: &crate::world::rlva::Command) {
        if rlva.camera_force(actor, command) && command.behaviour == "setcam_fov" {
            self.clear_transient_mouselook_lens();
        }
    }

    /// A new RLVa camera FOV command takes ownership from a transient lens.
    pub fn clear_transient_mouselook_lens(&mut self) {
        self.ml_zoom.reset();
        self.gamepad_ml_zoom.reset();
        self.free_lens = None;
    }

    pub fn gamepad_mouselook_zoom(&mut self, pressure: f32, dt: f32, s: &CameraSettings, aspect: f32) {
        if self.mouselook() && !self.mouselook_zoom_held() {
            // The pad runs before the frame clears a disabled Controls lens.
            let initial = self.base_fov(s, None);
            self.gamepad_ml_zoom.adjust(s.fov, initial, pressure, dt, aspect);
        }
    }

    /// Right button down in mouselook (LLToolCompGun::handleRightMouseDown):
    /// the remembered zoomed angle at once. `aspect`: the window's.
    #[cfg(test)]
    fn press_mouselook_zoom(&mut self, s: &CameraSettings, aspect: f32) {
        self.press_mouselook_zoom_with_limits(s, aspect, None);
    }

    pub fn press_mouselook_zoom_with_limits(&mut self, s: &CameraSettings, aspect: f32, limits: Option<(f32, f32)>) {
        if self.mouselook() {
            self.ml_zoom.press_with_limits(s.mouselook_zoom_fov, s.fov, aspect, limits);
        }
    }

    /// Wheel clicks (SL sign) while the zoom is held
    /// (LLToolCompGun::handleScrollWheel); false when it is not.
    #[cfg(test)]
    fn scroll_mouselook_zoom(&mut self, clicks: f32, aspect: f32) -> bool {
        self.scroll_mouselook_zoom_with_limits(clicks, aspect, None)
    }

    pub fn scroll_mouselook_zoom_with_limits(&mut self, clicks: f32, aspect: f32, limits: Option<(f32, f32)>) -> bool {
        self.mouselook() && self.ml_zoom.scroll_with_limits(clicks, aspect, limits)
    }

    /// Right button up (LLToolCompGun::handleRightMouseUp), or mouselook left
    /// while it is held: the normal angle comes back, and the zoomed one is
    /// remembered in `s` when the wheel set it. True when it was held.
    pub fn release_mouselook_zoom(&mut self, s: &mut CameraSettings) -> bool {
        match self.ml_zoom.release() {
            Some(hold) => {
                if hold.scrolled {
                    s.mouselook_zoom_fov = Some(hold.angle);
                }
                true
            }
            None => false,
        }
    }

    pub fn mouselook_zoom_held(&self) -> bool {
        self.ml_zoom.angle().is_some()
    }

    /// The Controls window's zoom slider in mouselook with the free pointer:
    /// the fraction its slider shows (1 = the narrowest viewing angle, at the
    /// top), from the settings' angle until the slider moved the lens.
    #[cfg(test)]
    fn free_lens_fraction(&self, s: &CameraSettings, aspect: f32) -> f32 {
        self.free_lens_fraction_with_limits(s, aspect, None)
    }

    fn controls_angle(&self, normal: f32, (min, max): (f32, f32)) -> f32 {
        self.ml_zoom
            .angle()
            .or_else(|| self.gamepad_ml_zoom.angle())
            .or(self.free_lens)
            .unwrap_or(normal)
            .max(min)
            .min(max)
    }

    /// A saved lens shortcut takes over from Controls at the displayed
    /// angle. This changes only the lens, never the pointer mode.
    pub fn take_controls_angle(&mut self, s: &mut CameraSettings, normal: f32, aspect: f32, limits: Option<(f32, f32)>) -> f32 {
        let shown = self.controls_angle(normal, lens_bounds(aspect, limits));
        // Preserve a wheel edit if the user enabled the free pointer mid-hold.
        self.release_mouselook_zoom(s);
        self.gamepad_ml_zoom.reset();
        self.clear_free_lens();
        shown
    }

    pub fn free_lens_fraction_with_limits(&self, s: &CameraSettings, aspect: f32, limits: Option<(f32, f32)>) -> f32 {
        let (min, max) = lens_bounds(aspect, limits);
        let angle = self.controls_angle(s.fov, (min, max));
        if max <= min {
            return 0.0;
        }
        ((max - angle) / (max - min)).clamp(0.0, 1.0)
    }

    /// The Controls window's zoom slider in mouselook with the free pointer:
    /// the viewing angle its `fraction` names.
    #[cfg(test)]
    fn set_free_lens_fraction(&mut self, fraction: f32, aspect: f32) {
        self.set_free_lens_fraction_with_limits(fraction, aspect, None);
    }

    pub fn set_free_lens_fraction_with_limits(&mut self, fraction: f32, aspect: f32, limits: Option<(f32, f32)>) {
        // the Controls window now owns the viewing angle: a gamepad zoom
        // still held by its lens would otherwise hide this change
        self.gamepad_ml_zoom.reset();
        let (min, max) = lens_bounds(aspect, limits);
        // max(min) then min(max): the bounds cross in a sliver window, where a clamp panics
        let angle = max - fraction.clamp(0.0, 1.0) * (max - min);
        self.free_lens = Some(angle.max(min).min(max));
    }

    /// The Controls window's zoom buttons in mouselook with the free pointer,
    /// moved by `delta` radians (positive widens the angle, as the wheel
    /// does). `normal` is the settings' angle, where the lens starts.
    #[cfg(test)]
    fn nudge_free_lens(&mut self, delta: f32, normal: f32, aspect: f32) {
        self.nudge_free_lens_with_limits(delta, normal, aspect, None);
    }

    pub fn nudge_free_lens_with_limits(&mut self, delta: f32, normal: f32, aspect: f32, limits: Option<(f32, f32)>) {
        if !delta.is_finite() || delta == 0.0 {
            return;
        }
        let (min, max) = lens_bounds(aspect, limits);
        // the angle on screen, in the order base_fov reads it, before the
        // gamepad lens is cleared: a narrowing step must narrow what is seen
        let shown = self.controls_angle(normal, (min, max));
        self.gamepad_ml_zoom.reset();
        self.free_lens = Some((shown + delta).max(min).min(max));
    }

    /// The free pointer mode's zoom back to the settings' viewing angle:
    /// leaving mouselook, or turning the mode off.
    pub fn clear_free_lens(&mut self) {
        self.free_lens = None;
    }

    fn follow_rotation(&self, agent: &AgentState) -> Quat {
        // Seated follow cam uses the avatar's render rotation, including
        // the seat and avatar local rotation (LLAgentCamera::updateCamera).
        self.avatar.rotation.unwrap_or_else(|| self.frame_rotation(agent))
    }

    fn change_to_follow(&mut self, agent: &AgentState, s: &CameraSettings) {
        if self.mode == CameraMode::Follow {
            return;
        }
        let animate = !self.mouselook();
        self.shoulder_to_third |= self.at_or_leaving_shoulder();
        self.last_mode = self.mode;
        self.mode = CameraMode::Follow;
        self.fov_zoom = 0.0;
        // reset uses the current view, so activation does not jump.
        self.follow
            .reset(self.position, self.target, self.avatar.follow_root, self.follow_rotation(agent));
        if animate {
            self.start_animation(s);
        } else {
            self.anim = None;
        }
    }

    /// LLAgentCamera::changeCameraToThirdPerson.
    fn change_to_third_person(&mut self, agent: &mut AgentState, s: &CameraSettings, animate: bool) {
        let mut animate = animate;
        self.zoom_fraction = 1.0;
        if self.mode != CameraMode::ThirdPerson {
            self.distance_target_pending = self.mode == CameraMode::Mouselook;
            self.lag = Vec3::ZERO;
            // out of the shoulder view, or of the glide from it to the eyes,
            // the camera goes back from where it is, over the usual
            // transition (Megapahit's CAMERA_MODE_OTS is no mouselook here)
            // (a script's follow camera may still be on its way from there)
            self.shoulder_to_third = self.at_or_leaving_shoulder() || self.mode == CameraMode::Follow && self.shoulder_to_third;
            if self.mode == CameraMode::Mouselook && !self.shoulder_to_third {
                // zooms out of the head
                self.current_distance = MIN_CAMERA_DISTANCE;
                self.target_distance = MIN_CAMERA_DISTANCE;
                self.leaving_head = true;
                animate = false;
            }
            self.last_mode = self.mode;
            self.mode = CameraMode::ThirdPerson;
        }
        // remove any pitch from the avatar
        if self.avatar.seat.is_none() {
            self.pitch = 0.0;
            agent.pitch = 0.0;
        }
        if animate {
            self.start_animation(s);
        } else {
            self.anim = None;
        }
    }

    /// LLAgentCamera::setFocusOnAvatar.
    pub fn set_focus_on_avatar(&mut self, on: bool, animate: bool, reset_axes: bool, agent: &mut AgentState, s: &CameraSettings) {
        if on != self.focus_on_avatar {
            if animate {
                self.start_animation(s);
            } else {
                self.anim = None;
            }
        }
        if !self.focus_on_avatar && on && reset_axes {
            self.set_focus_global(None, None, None, s);
            self.fov_zoom = 0.0;
            if self.third_person() && self.avatar.seat.is_none() {
                // rear view: the avatar turns to where the camera looks;
                // front view: to the camera
                let off = self.offset_initial(s);
                let rotxy = off.y.atan2(off.x);
                let at = self.forward();
                if at.truncate().length_squared() > 1e-6 {
                    agent.yaw = at.y.atan2(at.x) + PI - rotxy;
                }
                self.orbit_yaw = 0.0;
                self.pitch = 0.0;
            }
        } else if self.focus_on_avatar && !on {
            // LLAgentCamera::setFocusOnAvatar (indra/newview/llagentcamera.cpp)
            // keeps our avatar as the unlocked target, so camera keys still track it.
            let focus = self.avatar.position + self.frame_rotation(agent) * self.focus_initial(s);
            let own = (!self.own.is_nil()).then_some(self.own);
            self.focus_on_avatar = false;
            self.set_focus_global(Some(focus), own, None, s);
            self.joint_follow_unlocked = true;
        }
        if on {
            self.gamepad_follow_avatar = false;
        }
        self.focus_on_avatar = on;
    }

    /// LLAgentCamera::setFocusGlobal. `None` = our head.
    fn set_focus_global(&mut self, focus: Option<Vec3>, object: Option<Uuid>, geom: Option<FocusObject>, s: &CameraSettings) {
        self.joint_follow_unlocked = false;
        self.gamepad_follow_avatar = false;
        self.focus_object = object;
        self.focus_geom = geom;
        match focus {
            None => {
                self.focus_target = self.head;
                self.focus_offset_target = self.position - self.focus_target;
                self.focus_offset = self.focus_offset_target;
            }
            Some(p) if p != self.focus_target => {
                self.focus_target = p;
                if object.is_none() {
                    self.fov_zoom = 0.0;
                }
                self.focus_offset_target = self.virtual_position - p;
                self.start_animation(s);
            }
            Some(p) => {
                self.focus_offset_target = (self.position - p) / (1.0 + self.fov_zoom);
                self.focus_offset = self.focus_offset_target;
            }
        }
        self.update_focus_offset();
    }

    /// LLAgentCamera::setCameraPosAndFocusGlobal.
    fn set_camera_pos_and_focus(&mut self, camera: Vec3, focus: Vec3, object: Option<(Uuid, FocusObject)>, s: &CameraSettings) {
        let old = if self.focus_target == Vec3::ZERO {
            focus
        } else {
            self.focus_target
        };
        let d2 = (old - focus).length_squared();
        if d2 > 0.0001 {
            self.start_animation(s);
        }
        self.joint_follow_unlocked = false;
        self.gamepad_follow_avatar = false;
        self.focus_object = object.map(|o| o.0);
        self.focus_geom = object.map(|o| o.1);
        self.focus_target = focus;
        self.focus_offset_target = camera - focus;
        self.focus_offset = self.focus_offset_target;
        if self.anim.is_some() {
            // 10 m/s, 0.5 to 1 s (Andromeda radar cam patch)
            self.set_animation_duration((d2.sqrt() / 10.0).clamp(0.5, 1.0), false);
        }
        self.update_focus_offset();
    }

    fn update_focus_offset(&mut self) {
        if (self.gamepad_follow_avatar || self.focus_geom.is_none()) && self.focus_object == Some(self.own) {
            self.focus_object_offset = self.focus_target - self.avatar.position;
        } else if let Some(g) = self.focus_geom {
            self.focus_object_offset = self.focus_target - g.position;
        }
    }

    /// LLAgentCamera::unlockView: alt-camera on our head, without animation.
    fn unlock_view(&mut self, agent: &mut AgentState, s: &CameraSettings) {
        if self.focus_on_avatar {
            let own = (!self.own.is_nil()).then_some(self.own);
            self.set_focus_global(None, own, None, s);
            self.set_focus_on_avatar(false, false, true, agent, s);
            self.anim = None;
        }
    }

    /// LLPickInfo::fetchResults uses calcFocusOffset for both camera focus
    /// and handle_object_sit's AgentRequestSit. The offset is relative to
    /// the clicked object's origin but remains in world axes.
    pub fn object_pick_offset(&self, object: &FocusObject, point: Vec3, ray: Option<(Vec3, Vec3)>) -> Vec3 {
        let Some(ray) = ray else { return point - object.position };
        let virtual_camera = self.focus_target + (self.position - self.focus_target) / (1.0 + self.fov_zoom);
        focus::calc_focus_offset(object, point, ray, self.position, self.forward(), virtual_camera)
    }

    /// Alt+click (LLToolCamera::pickCallback): lock the camera on the
    /// clicked point, inside the clicked object when there is one.
    pub fn alt_focus(
        &mut self,
        point: Vec3,
        object: Option<(Uuid, FocusObject)>,
        ray: (Vec3, Vec3),
        agent: &mut AgentState,
        s: &CameraSettings,
    ) {
        self.set_focus_on_avatar(false, true, true, agent, s);
        let focus = match object {
            Some((_, g)) => g.position + self.object_pick_offset(&g, point, Some(ray)),
            None => point,
        };
        self.set_focus_global(Some(focus), object.map(|o| o.0), object.map(|o| o.1), s);
    }

    /// Alt+click or the Focus tool on the drawn world: `alt_focus`, then,
    /// when the focus is our own avatar, the "Follow body part" joint's
    /// movement taken back out of the point. A point picked on our posed
    /// body or on what we wear already holds that movement, and the shot
    /// adds it again every frame: a ground sit, which lowers the head and
    /// pelvis far below their rest, aimed well under the click (#5780).
    pub fn alt_focus_posed(
        &mut self,
        point: Vec3,
        object: Option<(Uuid, FocusObject)>,
        ray: (Vec3, Vec3),
        joint: Option<Vec3>,
        agent: &mut AgentState,
        s: &CameraSettings,
    ) {
        self.alt_focus(point, object, ray, agent, s);
        self.take_back_own_joint(s, joint);
    }

    /// A point picked on our posed body holds the followed joint's movement,
    /// which the shot adds every frame: keep it there once, not twice.
    fn take_back_own_joint(&mut self, s: &CameraSettings, joint: Option<Vec3>) {
        if !self.own.is_nil() && self.focus_object == Some(self.own) {
            self.focus_target -= self.third_person_joint_delta(s, joint);
            self.update_focus_offset();
        }
    }

    /// Aim the displayed shot at the posed body surface the user clicked.
    /// Express the eye relative to that point before applying optical zoom,
    /// and account for the joint motion already present in the surface pick.
    pub fn focus_own_surface(&mut self, point: Vec3, object: Option<(Uuid, FocusObject)>, joint: Option<Vec3>, s: &CameraSettings) {
        self.focus_on_avatar = false;
        self.fov_zoom = self.current_fov_zoom;
        let virtual_eye = point + (self.position - point) / (1.0 + self.fov_zoom);
        self.set_camera_pos_and_focus(virtual_eye, point, object, s);
        self.take_back_own_joint(s, joint);
    }

    /// `pstcampos` chat command (cmdline_apply_camera): unlockView, then
    /// setCameraPosAndFocusGlobal. (indra/newview/chatbar_as_cmdline.cpp,
    /// originally BSD-3-Clause, Copyright (c) 2010 Modular Systems: its notice
    /// is at the top of `cmdline/mod.rs` and in NOTICE.md.)
    pub fn set_view(&mut self, camera: Vec3, focus: Vec3, agent: &mut AgentState, s: &CameraSettings) {
        self.unlock_view(agent, s);
        self.set_camera_pos_and_focus(camera, focus, None, s);
    }

    /// The poser's one-shot framing ("Frame the avatar while posing", an
    /// Aurora option, #2477): `focus` from the camera's current side, no
    /// nearer or farther than the framing allows. A free camera, a
    /// joystick flycam or mouselook is the user's view: left alone (false).
    pub fn frame_poser_joint(&mut self, focus: Vec3, framing: PoserFraming, agent: &mut AgentState, s: &CameraSettings) -> bool {
        if self.free.is_some() || self.flycam.is_some() || self.mouselook() {
            return false;
        }
        let direction = (self.position - self.target).normalize_or_zero();
        let direction = if direction.length_squared() > 0.5 {
            direction
        } else {
            Vec3::new(-1.0, 0.0, 0.25).normalize()
        };
        let distance = (self.position - self.target)
            .length()
            .clamp(POSER_FRAME_MIN_DISTANCE, POSER_FRAME_MAX_DISTANCE)
            .min(framing.farthest());
        self.set_view(focus + direction * distance, focus, agent, s);
        true
    }

    /// Appearance framing, including a changed eye with an unchanged focus.
    /// Like changeCameraToCustomizeAvatar (llagentcamera.cpp), allow time for
    /// the 1.35 s customise turn. Other camera operations retain their paths.
    pub fn set_appearance_view(&mut self, camera: Vec3, focus: Vec3, agent: &mut AgentState, s: &CameraSettings) {
        self.set_view(camera, focus, agent, s);
        self.start_animation(s);
        if let Some(a) = &mut self.anim {
            a.orbit = true;
            if s.zoom_time > 0.0 {
                a.duration = s
                    .zoom_time
                    .max(orbit_angle(a.start_camera - a.start_focus, camera - focus).abs() / PI * 1.35);
            }
        }
    }

    /// Keep the displayed framing when automatic appearance movement is
    /// switched off mid-turn. Manual camera transitions remain independent.
    pub fn stop_appearance_view(&mut self) {
        if !self.focus_on_avatar && self.focus_object.is_none() && self.anim.is_none_or(|animation| animation.orbit) {
            self.anim = None;
            self.focus_target = self.target;
            self.focus_object = None;
            self.focus_geom = None;
            self.focus_offset_target = (self.position - self.target) / (1.0 + self.fov_zoom);
            self.focus_offset = self.focus_offset_target;
            self.smoothing_stop = true;
        }
    }

    /// RlvForceHandler<RLV_BHVR_SETCAM_FOCUS>: retain the exact object UUID
    /// for tracking; avatar requests focus on the posed head supplied by Scene.
    pub fn set_script_focus(
        &mut self,
        camera: Vec3,
        focus: Vec3,
        object: Option<(Uuid, FocusObject)>,
        agent: &mut AgentState,
        s: &CameraSettings,
    ) {
        self.set_focus_on_avatar(false, true, true, agent, s);
        self.set_camera_pos_and_focus(camera, focus, object, s);
    }

    /// Build › Focus on Selection (H) and Zoom to Selection (Shift+H).
    /// Port of handle_look_at_selection (indra/newview/llviewermenu.cpp,
    /// originally LGPL 2.1): focus moves the focus point to the selection's
    /// centre; zoom also brings the camera to the distance that frames its
    /// box, never farther than it already is.
    #[allow(clippy::too_many_arguments)]
    pub fn look_at_selection(
        &mut self,
        center: Vec3,
        extent: f32,
        object: Option<(Uuid, FocusObject)>,
        zoom: bool,
        aspect: f32,
        agent: &mut AgentState,
        s: &CameraSettings,
    ) {
        self.set_focus_on_avatar(false, true, true, agent, s);
        if zoom {
            let distance = selection_distance(extent, s.fov, aspect).min((self.position - center).length());
            let dir = (self.position - center).normalize_or(-self.forward());
            self.set_camera_pos_and_focus(center + dir * distance, center, object, s);
        } else {
            self.set_focus_global(Some(center), object.map(|o| o.0), object.map(|o| o.1), s);
        }
    }

    /// Context menu "Zoom" (handle_look_at_selection "zoom"): the focus stays
    /// attached to `object` when there is one, so the camera follows it as
    /// it moves (TrackFocusObject).
    pub fn zoom_to(&mut self, point: Vec3, object: Option<(Uuid, FocusObject)>, agent: &mut AgentState, s: &CameraSettings) {
        self.set_focus_on_avatar(false, true, true, agent, s);
        let dir = (self.position - point).normalize_or(-self.forward());
        self.set_camera_pos_and_focus(point + dir * 3.0, point, object, s);
    }

    /// Zoom on a media face (LLViewerMediaFocus::setCameraZoom with the
    /// medium zoom of LLPanelPrimMediaControls, zoom_in_only): the camera
    /// goes along the face's normal to the distance that frames the prim,
    /// and never moves back when it is already closer. Returns whether it
    /// moved.
    #[allow(clippy::too_many_arguments)]
    pub fn zoom_media(
        &mut self,
        center: Vec3,
        rotation: Quat,
        size: Vec3,
        normal: Vec3,
        object: Option<(Uuid, FocusObject)>,
        aspect: f32,
        agent: &mut AgentState,
        s: &CameraSettings,
    ) -> bool {
        let normal = normal.try_normalize().unwrap_or(-self.forward());
        // the view's own angle, as LLViewerCamera::getView (the settings' one
        // before a zoom of the view)
        let eye = media_zoom_eye(center, rotation, size, normal, self.fov_y, aspect, self.position);
        if self.position.distance_squared(center) < eye.distance_squared(center) {
            return false;
        }
        self.set_focus_on_avatar(false, true, true, agent, s);
        self.set_camera_pos_and_focus(eye, center, object, s);
        true
    }

    /// Avatar.ZoomIn from a list (handle_zoom_to_object, llviewermenu.cpp):
    /// the camera faces the avatar, a little above its centre, and keeps it
    /// as the focus object so it follows the avatar as it moves.
    pub fn zoom_avatar(&mut self, avatar: (Uuid, FocusObject), agent: &mut AgentState, s: &CameraSettings) {
        let previous_vr_view = self.vr_view(0.0);
        self.clear_avatar_pan();
        self.set_focus_on_avatar(false, true, true, agent, s);
        let g = avatar.1;
        let focus = g.position + Vec3::Z * AVATAR_ZOOM_FOCUS_Z;
        let eye = if self.vr_mode == Some(VrView::Avatar) {
            self.vr_frame_on_entry = false;
            self.vr_avatar_arrival = VrAvatarArrival::Waiting;
            let heading = previous_vr_view.inverse().transform_vector3(Vec3::NEG_Z);
            let gaze = self.vr_head.map_or(heading, |head| {
                previous_vr_view.inverse().transform_vector3(head.rotation * Vec3::NEG_Z)
            });
            let direction = gaze.normalize_or(heading);
            let physical = self.vr_head.map_or(Vec3::ZERO, |head| head.position - head.rig_position);
            self.vr_travel_heading = Some(heading);
            self.vr_native_pose = None;
            self.vr_center_offset = Vec3::ZERO;
            self.vr_center_goal = None;
            self.vr_zoom_boom_z = None;
            self.vr_pan_offset = Vec3::ZERO;
            self.avatar_pan_offset = Vec3::ZERO;
            focus - direction * AVATAR_ZOOM_DISTANCE - physical
        } else {
            g.position + g.rotation * Vec3::new(AVATAR_ZOOM_DISTANCE, 0.0, AVATAR_ZOOM_EYE_Z)
        };
        self.set_camera_pos_and_focus(eye, focus, Some(avatar), s);
        if self.vr_mode == Some(VrView::Avatar) {
            self.gamepad_follow_avatar = true;
        }
    }

    /// LLToolPie CLICK_ACTION_ZOOM: fit the clicked bounding box, keep its
    /// focus attached to the object, and animate from the current camera.
    pub fn zoom_object(
        &mut self,
        center: Vec3,
        extent: Vec3,
        object: Option<(Uuid, FocusObject)>,
        aspect: f32,
        agent: &mut AgentState,
        s: &CameraSettings,
    ) {
        self.set_focus_on_avatar(false, true, true, agent, s);
        let angle = (self.fov_y * aspect.max(1.0)).max(0.1);
        let distance = extent.length() * 2.0 / angle.atan();
        let dir = (self.position - center).normalize_or(-self.forward());
        self.set_camera_pos_and_focus(center + dir * distance.max(0.1), center, object, s);
    }

    /// The gamepad's reset view for the views the camera resets alone
    /// (`App::reset_gamepad_view`, also the Controls window's reset view in
    /// the headset, #4725): the headset's avatar view brings its pan back on
    /// the avatar, which would otherwise keep the view displaced
    /// (`update_vr`); a flycam, the headset's or the joystick's
    /// (`joystick_flycam`), levels its orientation and keeps flying. False
    /// for the other views, which the app resets itself.
    ///
    /// `view` is the app's headset view, not `self.vr_mode`: the app's
    /// fallback for a false here is the desktop reset, which sends any
    /// headset view back to this function, so the two must never disagree
    /// (a camera replaced at logout while the headset stays engaged has no
    /// view of its own; reading it here recursed without end).
    pub fn reset_gamepad_camera_view(
        &mut self,
        view: Option<VrView>,
        agent: &mut AgentState,
        s: &CameraSettings,
        joystick_flycam: bool,
    ) -> bool {
        match view {
            Some(VrView::Avatar) => {
                self.vr_reset_avatar_view(agent, s);
                true
            }
            _ if view == Some(VrView::Flycam) || joystick_flycam => {
                if let Some(cam) = self.flycam.as_mut() {
                    cam.reset_orientation();
                }
                true
            }
            _ => false,
        }
    }

    /// The Controls window's reset view on the desktop (#4725): the photo
    /// free camera and a pan of the avatar end, as Escape ends them
    /// (`handle_reset_view`), then `reset_to_defaults` drops the orbit, the
    /// pitch, the zoom and the lens zoom and brings the camera behind the
    /// avatar in the view the settings give. The avatar never turns to an
    /// orbited camera: Firestorm's reset_view button
    /// (LLFloaterCamera::onClickCameraItem: changeCameraToDefault, then
    /// switchToPreset) never reads ResetViewTurnsAvatar, which only
    /// handle_reset_view (Escape, indra/newview/llviewermenu.cpp) does.
    pub fn reset_controls_view(&mut self, agent: &mut AgentState, s: &CameraSettings) {
        if self.free.take().is_some() {
            self.smoothing_stop = true;
        }
        self.clear_avatar_pan();
        self.reset_to_defaults(agent, s);
    }

    /// "Reset the camera" of the preferences: the view goes back with the
    /// settings. What a shortcut left on the follow camera (orbit, pitch,
    /// zoom, field-of-view zoom) is dropped without turning the avatar, then
    /// the view returns behind it (LLAgentCamera::resetView).
    pub fn reset_to_defaults(&mut self, agent: &mut AgentState, s: &CameraSettings) {
        self.seat_camera_aside = false;
        if self.third_person() {
            self.orbit_yaw = 0.0;
            self.pitch = 0.0;
        }
        self.zoom_fraction = 1.0;
        self.fov_zoom = 0.0;
        // LLAgentCamera::switchCameraPreset returns focus to the avatar without resetting its axes.
        if !self.focus_on_avatar {
            self.set_focus_on_avatar(true, true, false, agent, s);
            self.set_focus_global(None, None, None, s);
        }
        self.reset_view(agent, s, true, true, false, false);
    }

    /// A camera preset on the avatar, or one of its views (Front, Rear…),
    /// that the user just chose: `s` has its offsets, the camera goes there
    /// (LLAgentCamera::switchCameraPreset).
    ///
    /// Deliberate difference: on a seat with a camera of its own (a sit
    /// camera, a scripted follow camera), the Second Life viewer, Firestorm
    /// and Alchemy keep the seat's (calcCameraPositionTargetGlobal,
    /// indra/newview/llagentcamera.cpp), so choosing a preset does nothing
    /// there (#6937). Here it shows, as on a seat without one, until the
    /// camera is reset (Escape) or the seat changes. RLVa's camera locks
    /// still hold the seat's camera (`update`, `App::show_camera_preset`).
    pub fn show_preset(&mut self, agent: &mut AgentState, s: &CameraSettings) {
        let seats_own = self.seat_camera_aside || self.sit_camera.is_some() || self.follow_available || self.mode == CameraMode::Follow;
        self.reset_to_defaults(agent, s);
        if self.avatar.seat.is_some() && self.vr_mode.is_none() && seats_own {
            self.seat_camera_aside = true;
            self.follow_available = false;
            if self.mode == CameraMode::Follow {
                self.change_to_third_person(agent, s, true);
            }
            // `reset_to_defaults` leaves them in Follow, which does not read
            // them: an earlier orbit would turn the preset
            self.orbit_yaw = 0.0;
            self.pitch = 0.0;
        }
    }

    /// LLAgentCamera::resetView: back behind the avatar. `movement` = called
    /// by a movement key (FSResetCameraOnMovement); `steering` = left button
    /// held on the avatar.
    pub fn reset_view(
        &mut self,
        agent: &mut AgentState,
        s: &CameraSettings,
        reset_camera: bool,
        change_camera: bool,
        movement: bool,
        steering: bool,
    ) {
        if !change_camera && self.gamepad_pan_active && self.gamepad_follow_avatar {
            if self.focus_object != Some(self.own) {
                // Movement returns from a viewed avatar to the player's pan
                // point without changing the boom, heading or pan level.
                self.start_animation(s);
                self.focus_target = self.avatar.position + Vec3::Z * self.focus_initial(s).z + self.avatar_pan_offset;
                self.focus_object = Some(self.own);
                self.focus_geom = None;
                self.focus_object_offset = self.focus_target - self.avatar.position;
                self.focus_offset = self.focus_offset_target;
                self.fov_zoom = 0.0;
            }
            return;
        }
        if (movement && !s.reset_on_movement) || (!change_camera && self.seated_manual_view()) {
            return;
        }
        self.clear_flycam();
        if change_camera {
            self.change_to_default(agent, s);
        }
        if reset_camera {
            // LLAgentCamera::resetView resets the camera roll too.
            self.roll = 0.0;
            if !steering && self.third_person() {
                // leaving mouse steering: the pitch fades out
                self.pitch *= 1.0 - interpolant(0.3, self.dt);
            }
            // steering too: the avatar walks where the camera looks
            self.fold_orbit(agent);
            self.set_focus_on_avatar(true, true, true, agent, s);
            self.fov_zoom = 0.0;
        }
    }

    /// The avatar turns to where the orbited follow camera looks; the camera
    /// stays put.
    pub fn fold_orbit(&mut self, agent: &mut AgentState) {
        if self.third_person() && self.orbit_yaw != 0.0 {
            agent.yaw += self.orbit_yaw;
            self.orbit_yaw = 0.0;
        }
    }

    /// handle_reset_view (Escape, "Reset camera").
    pub fn handle_reset_view(&mut self, agent: &mut AgentState, s: &CameraSettings) {
        self.seat_camera_aside = false;
        // The photo free camera draws in place of the follow camera. Leaving
        // it up made Escape a no-op, and ending it without this reset
        // glided back to the last shot (#5098).
        if self.free.take().is_some() {
            self.smoothing_stop = true;
        }
        self.clear_avatar_pan();
        let vr_heading = (self.vr_mode == Some(VrView::Avatar)).then(|| self.vr_view(0.0).inverse().transform_vector3(Vec3::NEG_Z));
        if !s.reset_view_turns_avatar {
            // setFocusOnAvatar(true, false, false): the avatar keeps its direction
            if !self.focus_on_avatar {
                self.anim = None;
                self.focus_object = None;
                self.focus_geom = None;
            }
            self.focus_on_avatar = true;
            self.orbit_yaw = 0.0;
        }
        self.reset_view(agent, s, true, true, false, false);
        if let Some(heading) = vr_heading {
            self.vr_travel_heading = Some(heading);
            self.vr_frame_on_entry = false;
            self.vr_avatar_arrival = VrAvatarArrival::Waiting;
            self.vr_native_pose = None;
            self.vr_center_offset = Vec3::ZERO;
            self.vr_center_goal = None;
            self.vr_zoom_boom_z = None;
            self.vr_pan_offset = Vec3::ZERO;
            self.avatar_pan_offset = Vec3::ZERO;
        }
    }

    /// The free camera, while it flies.
    pub fn free(&self) -> Option<&FreeCamera> {
        self.free.as_ref()
    }

    pub fn free_mut(&mut self) -> Option<&mut FreeCamera> {
        self.free.as_mut()
    }

    pub fn start_flycam(&mut self, s: &CameraSettings, from_mouselook: bool) {
        if self.photo_framing_lens.is_some() {
            self.photo_framing_lens = Some(PhotoFramingLens::NewFlight);
        }
        self.clear_avatar_pan();
        // The raw joystick switches modes without setting from_mouselook.
        // End the Controls lens here too: until the next camera update the
        // rendered fov_y still carries it into both flycam and its saved view.
        let had_free_lens = self.free_lens.take().is_some();
        if from_mouselook || had_free_lens {
            self.gamepad_ml_zoom.reset();
            self.fov_y = s.fov;
        }
        let up = Quat::from_axis_angle(self.forward(), self.roll) * Vec3::Z;
        self.flycam = Some(crate::joystick::flycam::Flycam::from_view(
            self.position,
            self.target,
            up,
            self.fov_y,
        ));
        self.flycam_lens = Some((s.fov, self.fov_y));
    }

    /// On toggle-off the normal camera takes the exact view back, still
    /// available to Alt-orbit and the camera controls (toggleFlycam).
    pub fn retain_flycam_view(&mut self, agent: &mut AgentState, s: &CameraSettings) {
        if let Some(pose) = self.flycam.take() {
            self.set_view(pose.position, pose.position + pose.forward(), agent, s);
            self.roll = pose.roll();
            self.flycam_lens = Some((s.fov, pose.fov));
            self.fov_zoom = 0.0;
            self.current_fov_zoom = 0.0;
            self.virtual_position = pose.position;
            self.smoothing_stop = true;
            self.anim = None;
        }
    }

    pub fn clear_flycam(&mut self) {
        let pose = self.flycam.take().is_some();
        let lens = self.flycam_lens.take().is_some();
        let photo_lens = matches!(self.photo_framing_lens, Some(PhotoFramingLens::Displaced(Some(_))));
        if self.photo_framing_lens.is_some() {
            self.photo_framing_lens = Some(PhotoFramingLens::Displaced(None));
        }
        if pose || lens || photo_lens {
            self.roll = 0.0;
        }
    }

    /// The camera leaves the avatar where it is, looking where it looks
    /// (moveFlycam's reset); mouselook ends first, like toggleFlycam's
    /// changeCameraToDefault.
    pub fn start_free(&mut self, agent: &mut AgentState, s: &CameraSettings) {
        self.clear_flycam();
        if self.free.is_some() {
            return;
        }
        if self.mouselook() {
            self.change_to_default(agent, s);
            // leaving first person ends its session zoom too: the photo's
            // free camera skips the per-frame clear, and a later mouselook
            // must not bring the old angle back
            self.clear_free_lens();
        }
        self.free = Some(FreeCamera::from_view(self.position, self.target));
    }

    /// Back to the avatar, gliding from where the free camera was.
    pub fn end_free(&mut self, s: &CameraSettings) {
        if self.free.take().is_some() {
            // the smoothing restarts from here, not from before the flight
            self.smoothing_stop = true;
            self.start_animation(s);
        }
    }

    /// The Director's track takes the view (`Some`: its pose at the
    /// playhead, each frame of a playback or a scrub) or gives it back to
    /// the camera it took it from, at once and with the roll it had.
    pub fn set_track_view(&mut self, pose: Option<track::Pose>) {
        match (pose, self.track) {
            (Some(pose), Some((_, roll))) => self.track = Some((pose, roll)),
            (Some(pose), None) => self.track = Some((pose, self.roll)),
            (None, Some((_, roll))) => {
                self.track = None;
                self.roll = roll;
                // no glide back from the track's last view
                self.smoothing_stop = true;
            }
            (None, None) => {}
        }
    }

    /// The Director's lock: the view turned to `point` for this frame, the
    /// camera where it is, with its roll. Call it after `update`. The
    /// avatar's camera keeps its own focus underneath and looks at it again
    /// once the lock ends; the flycam and the free camera, which have no
    /// focus, keep the direction the lock gave them. Nothing in mouselook
    /// (the view is where the avatar aims) nor while the track has the view
    /// (its pose is aimed before it is handed over).
    pub fn aim_at(&mut self, point: Vec3) {
        let direction = point - self.position;
        if self.track.is_some() || self.mouselook() || !direction.is_finite() || direction.length_squared() < 1e-4 {
            return;
        }
        if let Some(flycam) = &mut self.flycam {
            let pose = track::Pose::from_view(flycam.position, flycam.forward(), flycam.up(), flycam.fov).aimed(point, 1.0);
            flycam.rotation = pose.rotation;
        } else if let Some(free) = &mut self.free {
            *free = FreeCamera::from_view(free.position, point);
        }
        self.target = point;
        // (it looks there now, not on the way: `framing`)
        self.travel.1 = Vec3::ZERO;
    }

    /// Whether the camera has computed its view since the last `snap` (its
    /// `forward` is the view's, not a starting one).
    pub fn initialized(&self) -> bool {
        self.initialized
    }

    /// Back to the default view without animation (login, teleport).
    pub fn snap(&mut self) {
        self.initialized = false;
        self.anim = None;
    }

    /// The region positions are relative to changed (LLAgent::setRegion
    /// moves the camera origin with the agent): everything kept in render
    /// space moves by `delta`, so that a border crossing shows nothing.
    pub fn shift(&mut self, delta: Vec3) {
        if let Some((eye, target)) = &mut self.vr_native_pose {
            *eye += delta;
            *target += delta;
        }
        self.vr_head = None;
        if let Some((pose, _)) = &mut self.track {
            pose.position += delta;
        }
        self.follow.shift(delta);
        for p in [
            &mut self.position,
            &mut self.target,
            &mut self.focus_target,
            &mut self.virtual_position,
            &mut self.head,
            &mut self.avatar.root,
            &mut self.avatar.render_root,
            &mut self.avatar.position,
            &mut self.avatar.follow_root,
        ] {
            *p += delta;
        }
        // (not the ones relative to the avatar: it moves with the frame)
        self.smoothing_last_global += delta.as_dvec3();
        self.smoothing_goal_global += delta.as_dvec3();
        if let Some(free) = &mut self.free {
            free.position += delta;
        }
        if let Some(flycam) = &mut self.flycam {
            flycam.position += delta;
        }
        if let Some(a) = &mut self.anim {
            a.start_camera += delta;
            a.start_focus += delta;
        }
        if let Some(f) = &mut self.focus_geom {
            f.position += delta;
        }
        self.rlva_references.0 += delta;
        self.rlva_references.1 += delta;
        // a 360° capture crossing a border goes on from the same place
        if let Some(fixed) = &mut self.fixed_view {
            fixed.eye += delta;
        }
        if let Some(real) = &mut self.fixed_real_position {
            *real += delta;
        }
        // (the new region sends its own plane; meanwhile the old one holds)
        self.collide_plane.w += self.collide_plane.truncate().dot(delta);
    }

    /// Arrival of a teleport (process_agent_movement_complete): the camera
    /// back on the avatar without animation; FSResetCameraOnTP also drops
    /// the orbit, the pitch and the zoom.
    ///
    /// `local`: a teleport inside the region (process_teleport_local). There
    /// the Legacy Viewer calls resetView only when FSResetCameraOnTP is on;
    /// off, only the avatar turns (slamLookAt, done by the world): a camera
    /// on a point or an object, the flycam, the free camera and the zoom stay
    /// where they are, and a camera on the avatar follows it there. A
    /// teleport to another region always brings the camera back
    /// (TELEPORT_START_ARRIVAL's resetView in update_tp_display); Aurora
    /// keeps the orbit, pitch and zoom there when the switch is off.
    ///
    /// Returns whether the horizon was levelled: the Director's window, which
    /// gives back the roll it opened with, then takes the level one. The
    /// cameras saved to be given back later (appearance editor, VR, outfit
    /// portrait, Avatar Studio) take the same arrival.
    pub fn on_teleport_arrival(&mut self, s: &CameraSettings, local: bool) -> bool {
        if local && !s.reset_on_teleport {
            // the eye jumps with the avatar instead of gliding across the
            // region; a flycam or free camera keeps its own view (and the
            // free camera its glide back when it ends)
            if self.flycam.is_none() && self.free.is_none() {
                self.snap();
            }
            return false;
        }
        self.clear_flycam();
        // a free camera stays in the region it left
        self.free = None;
        self.focus_on_avatar = true;
        self.focus_object = None;
        self.focus_geom = None;
        self.fov_zoom = 0.0;
        // resetView's resetCameraRoll (llagentcamera.cpp): the horizon comes
        // back level, flycam or not, and so does the roll a Director's track
        // gives back when it lets go
        self.roll = 0.0;
        if let Some((_, roll)) = self.track.as_mut() {
            *roll = 0.0;
        }
        if s.reset_on_teleport && self.third_person() {
            self.orbit_yaw = 0.0;
            self.pitch = 0.0;
            self.zoom_fraction = 1.0;
        }
        self.snap();
        true
    }

    /// AvatarSitResponse: the seat's camera and forced mouselook.
    pub fn on_sit_response(&mut self, object: Uuid, eye: Vec3, at: Vec3, force_mouselook: bool) {
        if eye.distance_squared(at) > SIT_CAMERA_THRESHOLD_SQUARED {
            self.sit_camera = Some(SitCamera { object, eye, at });
            self.seat_camera_aside = false;
        }
        self.force_mouselook = force_mouselook;
    }

    /// Whether a script-defined sit camera is active (sitCameraEnabled in
    /// indra/newview/llagentcamera.cpp, originally LGPL 2.1).
    pub fn sit_camera_active(&self) -> bool {
        self.sit_camera.is_some()
    }

    /// A vehicle's sit camera or a scripted follow camera holds the view
    /// (#5098). The photo mode must not replace it with the last shot, which
    /// unlocks the vehicle's camera, unless that shot was composed on the
    /// same seat (#6937, `KeptView::restore`).
    pub fn photo_camera_locked(&self, scripted: bool) -> bool {
        scripted || self.sit_camera.is_some() || self.mode == CameraMode::Follow
    }

    /// A lens shortcut can change the setting before the next camera update.
    /// Only skip restoration if both the displayed and pending angles match.
    pub(crate) fn photo_framing_lens_matches(&self, saved: f32, settings: &CameraSettings, aspect: f32, world: &World) -> bool {
        let retained = self.retained_fov(settings.fov, world, aspect);
        let pending = if world.rlva.enabled() {
            let settings = world.rlva.camera_settings(settings, aspect);
            let fov = self.zoomed_fov(&settings, aspect, retained);
            world.rlva.camera_fov_limits(aspect).map_or(fov, |(min, max)| fov.clamp(min, max))
        } else {
            self.zoomed_fov(settings, aspect, retained)
        };
        (self.fov_y - saved).abs() < 1e-6 && (pending - saved).abs() < 1e-6
    }

    /// A saved view replaces a drag's pending zoom, even at the same focus.
    pub(crate) fn cancel_photo_framing_zoom(&mut self) -> bool {
        self.drag_zoom.take().is_some()
    }

    /// An object-focused shot may recalculate its lens correction after a lens change.
    pub(crate) fn photo_framing_has_object_zoom(&self) -> bool {
        self.fov_zoom != 0.0 || self.current_fov_zoom != 0.0 || self.focus_geom.is_some_and(|g| !g.avatar && !self.focus_on_avatar)
    }

    /// The retained ordinary lens, if its original preference is still current.
    pub(crate) fn photo_framing_return_lens(&self, fov: f32) -> Option<(f32, f32)> {
        self.flycam_lens
            .filter(|&(original, lens)| original == fov && lens != original && self.flycam.is_none())
    }

    /// Saved photographic framing replaces previous object and flycam zoom.
    /// Keep the displaced ordinary lens only for the duration of this photo.
    pub(crate) fn reset_photo_framing_lens(&mut self, return_lens: Option<(f32, f32)>) {
        self.fov_zoom = 0.0;
        self.current_fov_zoom = 0.0;
        self.flycam_lens = None;
        self.photo_framing_lens = Some(PhotoFramingLens::Displaced(return_lens));
    }

    /// An effective RLVa force supersedes the live lens and any displaced
    /// lens. Range limits only bound rendering. Active joystick flights
    /// remain outside RLVa camera control.
    pub(crate) fn discard_flycam_lens_for_rlva_force(&mut self, rlva: &crate::world::rlva::Rlva) {
        if self.flycam.is_none() && rlva.camera_value("setcam_fov").is_some() {
            self.flycam_lens = None;
            if self.photo_framing_lens.is_some() {
                self.photo_framing_lens = Some(PhotoFramingLens::Displaced(None));
            }
        }
    }

    /// Return the displaced lens, or preserve its successor across the
    /// photo preference rollback. A reset invalidates both kinds of lens.
    pub(crate) fn close_photo_framing_lens(&mut self, photo_fov: f32, fov: f32) {
        match self.photo_framing_lens.take() {
            Some(PhotoFramingLens::Displaced(Some(lens))) if lens.0 == fov && self.flycam.is_none() && self.flycam_lens.is_none() => {
                self.flycam_lens = Some(lens);
            }
            Some(PhotoFramingLens::NewFlight) => {
                // Honour a lens edit not yet processed by update, then
                // rebase the reference without changing the flight's angle
                // or its zoom-reset reference.
                self.sync_flycam_lens_preference(photo_fov);
                if let Some((original, lens)) = &mut self.flycam_lens {
                    *original = fov;
                    if let Some(flycam) = &self.flycam {
                        *lens = flycam.fov;
                    }
                }
            }
            _ => {}
        }
    }

    /// A sampled Director track (playback or scrub) or a fixed capture view
    /// holds the displayed camera separately from the ordinary framing.
    pub(crate) fn photo_framing_external_view(&self) -> bool {
        self.track.is_some() || self.fixed_view.is_some()
    }

    /// The camera and the point it looks at, where they glide to while they
    /// do: the framing the user asked for, to note it for later (AV-5096).
    pub(crate) fn framing(&self) -> (Vec3, Vec3) {
        if self.vr_mode.is_some() {
            return (self.position, self.target);
        }
        (self.position + self.travel.0, self.target + self.travel.1)
    }

    /// The object our avatar sits on (the root of its linkset), as of the
    /// last update.
    pub fn seat(&self) -> Option<Uuid> {
        self.avatar.seat_id
    }

    /// Whether a joystick flycam currently owns the photo mode's view.
    pub fn photo_camera_flycam(&self) -> bool {
        self.flycam.is_some()
    }

    /// CameraConstraint: the plane the simulator keeps the camera in front of.
    pub fn set_collide_plane(&mut self, plane: Vec4, s: &CameraSettings) {
        if !s.ignore_sim_constraints && plane.is_finite() {
            self.collide_plane = plane;
        }
    }

    /// AURORA_DEMO_CAM: heading offset, pitch and distance.
    pub fn demo_orbit(&mut self, yaw: f32, pitch: f32, distance: Option<f32>, s: &CameraSettings) {
        self.orbit_yaw = yaw;
        self.pitch = pitch;
        if let Some(d) = distance {
            self.zoom_fraction = d / self.initial_distance(s);
        }
    }

    // ------------------------------------------------------------------ input

    /// LLAgentCamera::cameraOrbitAround. Around the avatar it is
    /// LLAgent::yaw, which a script's hold on yaw blocks (rotateGrabbed).
    fn orbit_around(&mut self, radians: f32, agent: &mut AgentState) {
        if self.focus_on_avatar && !self.mouselook() {
            agent.yaw_by(radians);
        } else {
            self.focus_offset_target = Quat::from_rotation_z(radians) * self.focus_offset_target;
            self.zoom_in(1.0);
        }
    }

    /// LLAgentCamera::cameraOrbitOver (positive = the camera goes up).
    fn orbit_over(&mut self, angle: f32) {
        if self.focus_on_avatar && self.third_person() {
            self.pitch_by(angle);
        } else {
            let unit = self.focus_offset_target.normalize_or(Vec3::Z);
            let from_up = unit.dot(Vec3::Z).clamp(-1.0, 1.0).acos();
            let new = (from_up - angle).clamp(1f32.to_radians(), 179f32.to_radians());
            self.focus_offset_target = Quat::from_axis_angle(self.left_axis(), from_up - new) * self.focus_offset_target;
            self.zoom_in(1.0);
        }
    }

    /// LLAgent::pitch: not past straight down, not closer than 5° to looking
    /// straight up ([`pitch_step`]).
    fn pitch_by(&mut self, angle: f32) {
        let down_from_sky = PI / 2.0 + self.pitch;
        let up_from_sky = angle_between(self.target - self.position, Vec3::Z);
        self.pitch += pitch_step(angle, down_from_sky, up_from_sky);
    }

    /// LLAgentCamera::getCameraMaxZoomDistance(true).
    fn max_zoom_distance(&self) -> f32 {
        if self.unconstrained {
            return f32::MAX;
        }
        MAX_CAMERA_DISTANCE_FROM_OBJECT
            .min(self.draw_distance - 1.0)
            .min(self.region_width - CAMERA_FUDGE_FROM_OBJECT)
    }

    /// Distance limits of the alt camera for its focus (min, max).
    fn zoom_limits(&self) -> (f32, f32) {
        let min = match self.focus_geom {
            Some(g) if g.avatar => AVATAR_MIN_ZOOM,
            Some(_) => OBJECT_MIN_ZOOM,
            None => LAND_MIN_ZOOM,
        };
        (min, self.max_zoom_distance().min(MAX_CAMERA_DISTANCE_FROM_OBJECT))
    }

    /// LLAgentCamera::getCameraZoomFraction: 0 zoomed all the way out, 1
    /// all the way in (the build floater's Focus slider, the Controls
    /// window's zoom).
    pub fn zoom_fraction(&self) -> f32 {
        let rescale = |v: f32, a: f32, b: f32| ((v - a) / (b - a)).clamp(0.0, 1.0);
        if self.focus_on_avatar && self.third_person() {
            return 1.0 - rescale(self.zoom_fraction, MIN_ZOOM_FRACTION, MAX_ZOOM_FRACTION);
        }
        let (min, max) = self.zoom_limits();
        1.0 - free_zoom_fraction(self.focus_offset_target.length(), min, max)
    }

    /// LLAgentCamera::setCameraZoomFraction.
    pub fn set_zoom_fraction(&mut self, fraction: f32) {
        let f = fraction.clamp(0.0, 1.0);
        if self.focus_on_avatar && self.third_person() {
            let new = MAX_ZOOM_FRACTION + (MIN_ZOOM_FRACTION - MAX_ZOOM_FRACTION) * f;
            // at an RLVa distance limit that holds the zoom, no further
            // past it (#3356)
            let held = self.rlva_boom.is_some();
            if !(held && (self.rlva_at_max && new > self.zoom_fraction || self.rlva_at_min && new < self.zoom_fraction)) {
                self.zoom_fraction = new;
            }
        } else {
            let (min, max) = self.zoom_limits();
            let unit = self.focus_offset_target.normalize_or(Vec3::X);
            let offset = unit * free_zoom_distance(1.0 - f, min, max);
            if self.allow_focus_offset(offset) {
                self.focus_offset_target = offset;
            }
        }
    }

    /// LLAgentCamera::allowFocusOffsetChange (RLVa): at a camera distance
    /// limit the zoom goes no further past it, only back.
    fn allow_focus_offset(&self, offset: Vec3) -> bool {
        let current = (self.focus_target + self.focus_offset_target).distance(self.rlva_origin);
        let new = (self.focus_target + offset).distance(self.rlva_origin);
        !(self.rlva_at_max && new > current || self.rlva_at_min && new < current)
    }

    /// The zoom distance of the avatar's own view as the wheel and the keys
    /// see it: where the camera is held by an RLVa distance limit rather
    /// than a stored zoom past it, so that the first step back moves the
    /// camera (#3356).
    ///
    /// Better than the Legacy Viewer, whose LLAgentCamera::cameraOrbitIn
    /// keeps counting in mCameraZoomFraction behind the clamp of
    /// calcCameraPositionTargetGlobal (allowFocusOffsetChange guards the
    /// focus offset only): there the wheel does nothing until the hidden
    /// excess is undone. The limits themselves hold the camera as before.
    fn zoom_distance(&self) -> f32 {
        match self.rlva_boom {
            Some(held) if self.rlva_at_max => self.target_distance.min(held),
            Some(held) if self.rlva_at_min => self.target_distance.max(held),
            _ => self.target_distance,
        }
    }

    /// `distance` asked of the avatar view's zoom, stopped at the RLVa limit
    /// the camera is held at. None leaves the zoom as it is: a step further
    /// past the limit, which also keeps a zoom the user had before the
    /// restriction came, for when it goes.
    fn held_zoom(&self, distance: f32) -> Option<f32> {
        let Some(held) = self.rlva_boom else {
            return Some(distance);
        };
        if self.rlva_at_max && distance > self.zoom_distance() {
            (self.target_distance < held).then(|| distance.min(held))
        } else if self.rlva_at_min && distance < self.zoom_distance() {
            (self.target_distance > held).then(|| distance.max(held))
        } else {
            Some(distance)
        }
    }

    /// LLAgentCamera::cameraZoomIn: alt-camera distance × `fraction`, kept
    /// in bounds.
    fn zoom_in(&mut self, fraction: f32) {
        let current = self.focus_offset_target.length();
        let unit = self.focus_offset_target.normalize_or(Vec3::X);
        let mut new = current * fraction;
        if self.unconstrained {
            new = new.min(self.max_zoom_distance());
        } else {
            // don't move through the focus point
            let min = match self.focus_geom {
                Some(g) if g.avatar => {
                    focus::calc_camera_min_distance(&g, self.focus_object_offset, self.position, self.focus_target, self.near).0
                }
                Some(_) => OBJECT_MIN_ZOOM,
                None => LAND_MIN_ZOOM,
            };
            // MAINT-3154: at most 4× the current distance at once
            new = new.max(min).min(self.max_zoom_distance().min(current * 4.0));
        }
        if self.allow_focus_offset(unit * new) {
            self.focus_offset_target = unit * new;
        }
    }

    /// LLAgentCamera::cameraOrbitIn: `meters` closer; zooming into the head
    /// enters mouselook.
    fn orbit_in(&mut self, meters: f32, agent: &mut AgentState, s: &CameraSettings) {
        self.orbit_in_with_mouselook(meters, agent, s, true);
    }

    fn orbit_in_with_mouselook(&mut self, meters: f32, agent: &mut AgentState, s: &CameraSettings, allow_mouselook: bool) {
        // the wheel or the keys take over from a drag's gliding zoom
        self.drag_zoom = None;
        if self.focus_on_avatar && self.third_person() {
            let initial = self.initial_distance(s);
            let Some(distance) = self.held_zoom(self.zoom_distance() - meters) else {
                return;
            };
            self.zoom_fraction = distance / initial;
            if allow_mouselook && self.zoom_fraction < MIN_ZOOM_FRACTION && meters > 0.0 {
                // no need to animate, the camera is already there
                self.change_to_mouselook(agent, s, false);
            }
            if !s.disable_constraints || !allow_mouselook {
                let min_fraction = if self.vr_mode == Some(VrView::Avatar) {
                    // VR uses a closer dolly limit while remaining in Avatar mode.
                    MIN_ZOOM_FRACTION.min(VR_AVATAR_MIN_DOLLY / initial)
                } else {
                    MIN_ZOOM_FRACTION
                };
                self.zoom_fraction = self.zoom_fraction.clamp(min_fraction, MAX_ZOOM_FRACTION);
            }
        } else {
            let unit = self.focus_offset_target.normalize_or(Vec3::X);
            let mut new = self.focus_offset_target.length() - meters;
            // Controller zoom must keep a nonzero orbit radius even when
            // mouse camera constraints are off, or world-space precision
            // can collapse the eye onto the focus and trap subsequent zoom.
            if !s.disable_constraints || !allow_mouselook {
                new = new.max(match self.focus_geom {
                    Some(g) if g.avatar => AVATAR_MIN_ZOOM,
                    Some(_) => OBJECT_MIN_ZOOM,
                    None => LAND_MIN_ZOOM,
                });
            }
            let offset = unit * new.min(self.max_zoom_distance());
            if self.allow_focus_offset(offset) {
                self.focus_offset_target = offset;
                self.zoom_in(1.0);
            }
        }
    }

    /// Mouse wheel (LLAgentCamera::handleScrollWheel; LLToolCompGun in
    /// mouselook), `clicks` > 0 zooms out. Returns true when the settings
    /// changed: Ctrl / Shift + wheel raise the camera / the focus point.
    pub fn scroll(&mut self, clicks: f32, ctrl: bool, shift: bool, agent: &mut AgentState, s: &mut CameraSettings) -> bool {
        if self.vr_mode == Some(VrView::Avatar) {
            if clicks.is_finite() && !s.disable_wheel_zoom {
                self.vr_native_input();
                self.vr_request(vr::FramingInput {
                    recenter: false,
                    zoom: -clicks,
                });
                let distance = if self.focus_on_avatar {
                    self.zoom_distance()
                } else {
                    self.focus_offset_target.length()
                };
                self.orbit_in_with_mouselook(distance * (1.0 - 2.0_f32.powf(clicks * 0.25)), agent, s, false);
            }
            return false;
        }
        if self.mouselook() {
            if clicks > 0.0 && s.wheel_exits_mouselook {
                self.change_to_default(agent, s);
            }
            return false;
        }
        if self.mode == CameraMode::Follow && self.focus_on_avatar {
            if !s.disable_wheel_zoom && self.follow.zoom(clicks) {
                self.change_to_mouselook(agent, s, false);
            }
            return false;
        }
        if self.anim.is_some() || s.disable_wheel_zoom {
            return false;
        }
        let root_root_two = 2f32.sqrt().sqrt();
        if self.focus_on_avatar && self.third_person() {
            if (shift || ctrl) && self.rlva.preset_locked {
                // RlvActions::isCameraPresetLocked: the Legacy Viewer writes
                // the user's rear view here, which its RLVa view hides until
                // the lock ends. Aurora's view reads the offsets RLVa left to
                // the user, so they stay as they are: stricter.
                return false;
            }
            if shift {
                s.focus_offset[2] += 0.1 * clicks;
                s.preset = CameraPreset::Custom;
                return true;
            }
            if ctrl {
                s.camera_offset[2] += 0.1 * clicks;
                s.preset = CameraPreset::Custom;
                return true;
            }
            let initial = self.initial_distance(s);
            let fraction = self.zoom_distance() / initial * (1.0 - root_root_two.powf(clicks));
            self.orbit_in(fraction * initial, agent, s);
        } else {
            let distance = self.focus_offset_target.length();
            self.orbit_in(distance * (1.0 - root_root_two.powf(clicks)), agent, s);
        }
        false
    }

    fn pan(&mut self, delta: Vec3) {
        self.focus_target += delta;
        self.target = self.focus_target;
        // panning moves the camera with the focus, not smoothed behind it,
        // and keeps the lag it has: LLAgentCamera::cameraPanLeft restarts the
        // smoothing from the goal, a jump with a strong smoothing
        self.zoom_in(1.0);
        self.update_focus_offset();
        self.smoothing_last_global += delta.as_dvec3();
        self.smoothing_goal_global += delta.as_dvec3();
    }

    /// Already eased by the edit tool; translate the view in this frame,
    /// preserving the focus offset so tracking cannot undo the edge pan.
    pub fn pan_edit(&mut self, delta: Vec3, agent: &mut AgentState, s: &CameraSettings) -> bool {
        if delta == Vec3::ZERO || !delta.is_finite() || !self.third_person() {
            return false;
        }
        if self.focus_on_avatar {
            self.set_view(self.position, self.target, agent, s);
            self.anim = None;
        }
        self.focus_target += delta;
        self.target += delta;
        self.position += delta;
        self.virtual_position += delta;
        self.smoothing_last_global += delta.as_dvec3();
        self.smoothing_last_agent += delta.as_dvec3();
        self.smoothing_stop = true;
        if let Some(anim) = self.anim.as_mut() {
            anim.start_camera += delta;
            anim.start_focus += delta;
        }
        self.update_focus_offset();
        true
    }

    /// LLAgentCamera::cameraPanLeft.
    fn pan_left(&mut self, meters: f32) {
        let axis = self.left_axis();
        self.pan(axis * meters);
    }

    /// LLAgentCamera::cameraPanUp.
    fn pan_up(&mut self, meters: f32) {
        let axis = self.up_axis();
        self.pan(axis * meters);
    }

    /// A camera drag starts: Alt+click, or the left button held on our
    /// avatar (`steering`, LLToolCamera::mMouseSteering).
    pub fn begin_drag(&mut self, steering: bool) {
        // a new drag starts from where the last one's glide is
        self.drag_zoom = None;
        self.tool = Some(Tool {
            steering,
            ..Default::default()
        });
    }

    pub fn end_drag(&mut self) {
        // (its zoom ends its glide: `follow_drag_zoom`)
        self.tool = None;
    }

    /// The zoom of a camera drag: the distance it asks (LLAgentCamera::
    /// cameraZoomIn's limits), followed by `follow_drag_zoom`.
    fn drag_zoom(&mut self, fraction: f32) {
        let held = self.focus_offset_target;
        let from = self.drag_zoom.map(|z| z.goal.exp()).filter(|d| d.is_finite() && *d > 0.0);
        if let Some(distance) = from {
            self.focus_offset_target = held.normalize_or(Vec3::X) * distance;
        }
        self.zoom_in(fraction);
        let goal = self.focus_offset_target.length().ln();
        self.focus_offset_target = held;
        let mid = self.drag_zoom.map_or_else(|| held.length().ln(), |z| z.mid);
        self.drag_zoom = Some(DragZoom { goal, mid });
    }

    /// One frame of a drag's zoom toward the distance it asked: two
    /// smoothing stages, so that its speed changes smoothly too. A
    /// `half_life` of 0 lands on the goal at once.
    fn follow_drag_zoom(&mut self, half_life: f32, dt: f32) {
        let Some(zoom) = self.drag_zoom else {
            return;
        };
        let now = self.focus_offset_target.length().ln();
        if !zoom.goal.is_finite() || !zoom.mid.is_finite() || !now.is_finite() {
            // nothing to follow: the distance stays where it is
            self.drag_zoom = None;
            return;
        }
        let k = interpolant(half_life, dt);
        let mid = zoom.mid + (zoom.goal - zoom.mid) * k;
        let mut next = now + (mid - now) * k;
        let reached = (zoom.goal - next).abs() < 1e-4 && (zoom.goal - mid).abs() < 1e-4;
        if reached {
            next = zoom.goal;
            self.drag_zoom = None;
        } else {
            self.drag_zoom = Some(DragZoom { goal: zoom.goal, mid });
        }
        let distance = next.exp();
        if distance.is_finite() && distance > 0.0 {
            self.focus_offset_target = self.focus_offset_target.normalize_or(Vec3::X) * distance;
        }
    }

    /// Mouse motion during a camera drag (LLToolCamera::handleHover), in
    /// mouse counts (y down). `width` is the window's width in UI points
    /// ([`drag_width`]): a drag across it turns 360° at a `sensitivity` of 1.
    ///
    /// Firestorm leaves MouseSensitivity to mouselook (and
    /// Alchemy's code was checked: the same); Aurora's
    /// Mouse › Sensitivity scales every mouse camera motion, this drag (Alt,
    /// object view, steering on our avatar) as the right drag and mouselook,
    /// so one setting answers "the mouse moves the view too fast or too
    /// slowly" (issues #4843, #5096). At its default (1) the drag is
    /// LLToolCamera's. The slop is measured before it, as in LLToolCamera.
    pub fn drag(&mut self, mode: ToolMode, dx: f32, dy: f32, width: f32, sensitivity: f32, agent: &mut AgentState) {
        let Some(t) = &mut self.tool else {
            return;
        };
        t.accum_x += dx.abs();
        t.accum_y += dy.abs();
        t.outside_x |= t.accum_x >= SLOP_RANGE;
        t.outside_y |= t.accum_y >= SLOP_RANGE;
        let (outside_x, outside_y, steering) = (t.outside_x, t.outside_y, t.steering);
        if !outside_x && !outside_y {
            return;
        }
        let (dx, dy) = (dx * sensitivity, dy * sensitivity);
        if steering {
            // the mouse turns the avatar from where the camera looks, a right
            // drag orbit included
            self.fold_orbit(agent);
        }
        let width = width.max(1.0);
        let k = TAU / width;
        match mode {
            ToolMode::Orbit => {
                if dx != 0.0 {
                    self.orbit_around(-dx * k, agent);
                }
                if dy != 0.0 {
                    self.orbit_over(dy * k);
                }
            }
            ToolMode::Pan => {
                let meters_per_pixel = 3.0 * self.position.distance(self.target) / width;
                if dx != 0.0 {
                    self.pan_left(dx * meters_per_pixel);
                }
                if dy != 0.0 {
                    self.pan_up(dy * meters_per_pixel);
                }
            }
            ToolMode::Zoom => {
                if dx != 0.0 {
                    // LLToolCamera::handleHover -> cameraOrbitAround turns
                    // the agent in avatar follow. Keep that steering turn
                    // when ClickOnAvatarKeepsCamera retains a detached focus.
                    if steering && !self.focus_on_avatar {
                        agent.yaw_by(-dx * k);
                    }
                    self.orbit_around(-dx * k, agent);
                }
                if dy != 0.0 && outside_y {
                    if steering {
                        self.orbit_over(dy * k);
                    } else {
                        self.drag_zoom(0.99f32.powf(-dy));
                    }
                }
            }
        }
    }

    /// Right drag (Aurora): around the avatar without turning it, or around
    /// the alt-camera focus point.
    pub fn orbit_drag(&mut self, dx: f32, dy: f32, sensitivity: f32, agent: &mut AgentState) {
        let k = DRAG_RATE * sensitivity;
        if self.vr_mode == Some(VrView::Avatar) && dx != 0.0 {
            self.vr_native_input();
            self.vr_orbit_input = true;
            self.vr_travel_heading = None;
        }
        if self.focus_on_avatar && self.third_person() {
            self.orbit_yaw -= dx * k;
            self.pitch_by(dy * k);
        } else {
            self.orbit_around(-dx * k, agent);
            self.orbit_over(dy * k);
        }
    }

    /// Left-drag on our avatar with ClickOnAvatarKeepsCamera: orbit the view
    /// without turning the agent (Legacy Viewer while stationary). Uses the
    /// same full-window 360° scale and sensitivity as [`Self::drag`].
    pub fn avatar_keep_orbit_drag(&mut self, dx: f32, dy: f32, width: f32, sensitivity: f32, agent: &mut AgentState) {
        let Some(t) = &mut self.tool else {
            return;
        };
        t.accum_x += dx.abs();
        t.accum_y += dy.abs();
        t.outside_x |= t.accum_x >= SLOP_RANGE;
        t.outside_y |= t.accum_y >= SLOP_RANGE;
        if !t.outside_x && !t.outside_y {
            return;
        }
        let (dx, dy) = (dx * sensitivity, dy * sensitivity);
        let k = TAU / width.max(1.0);
        if self.focus_on_avatar && self.third_person() {
            self.orbit_yaw -= dx * k;
            self.pitch_by(dy * k);
        } else {
            self.orbit_around(-dx * k, agent);
            self.orbit_over(dy * k);
        }
    }

    /// Mouselook: the mouse turns the avatar and tilts its view.
    pub fn look(&mut self, dx: f32, dy: f32, sensitivity: f32, agent: &mut AgentState) {
        let k = DRAG_RATE * sensitivity;
        agent.yaw -= dx * k;
        agent.pitch = crate::agent::clamp_pitch(agent.pitch - dy * k);
    }

    /// Mouselook turned by a held rate instead of a motion: the Controls
    /// window's orbit joystick, or a right drag, in the free pointer mode
    /// (Preferences › Camera › Mouselook). `yaw_right` and `pitch_up` are
    /// radians this frame; the same fields `look` writes, with the same
    /// limits.
    pub fn turn_view_by(&mut self, yaw_right: f32, pitch_up: f32, agent: &mut AgentState) {
        agent.yaw -= yaw_right;
        agent.pitch = crate::agent::clamp_pitch(agent.pitch + pitch_up);
    }

    /// Camera keys held this frame (LLAgentCamera::updateCamera).
    /// If `unlock` is true, or if orbiting left/right or panning, the view
    /// is unlocked from the avatar (alt-camera). Seated forward/back zoom
    /// and up/down tilt retain focus on the avatar unless already unlocked.
    pub fn apply_keys(&mut self, keys: CameraKeys, unlock: bool, agent: &mut AgentState, s: &CameraSettings, dt: f32) {
        let mut keys = keys;
        if self.vr_mode == Some(VrView::Avatar) {
            if keys.any() {
                self.vr_native_input();
                self.vr_request(vr::FramingInput {
                    recenter: true,
                    zoom: keys.zoom_in - keys.zoom_out,
                });
            }
            keys.orbit_up = 0.0;
            keys.orbit_down = 0.0;
            if keys.orbit_left != 0.0 || keys.orbit_right != 0.0 {
                self.vr_travel_heading = None;
            }
        }
        if !keys.any() || self.mouselook() {
            return;
        }
        if unlock
            || keys.orbit_left != 0.0
            || keys.orbit_right != 0.0
            || keys.pan_left != 0.0
            || keys.pan_right != 0.0
            || keys.pan_up != 0.0
            || keys.pan_down != 0.0
        {
            self.unlock_view(agent, s);
        }
        let over = keys.orbit_up - keys.orbit_down;
        if over != 0.0 {
            self.orbit_over(over * ORBIT_RATE * dt);
        }
        let around = keys.orbit_left - keys.orbit_right;
        if around != 0.0 {
            self.orbit_around(around * ORBIT_RATE * dt, agent);
        }
        let inward = keys.zoom_in - keys.zoom_out;
        if inward != 0.0 {
            // the distance to the focus per second
            let distance = if self.focus_on_avatar && self.third_person() {
                self.zoom_distance()
            } else {
                self.position.distance(self.target)
            };
            self.orbit_in(inward * distance * dt, agent, s);
        }
        let pan_x = keys.pan_right - keys.pan_left;
        if pan_x != 0.0 {
            self.pan_left(pan_x * -PAN_RATE * dt);
        }
        let pan_y = keys.pan_up - keys.pan_down;
        if pan_y != 0.0 {
            self.pan_up(pan_y * PAN_RATE * dt);
        }
        // camera_roll_left/right (llviewerinput.cpp), LLAgentCamera::updateCamera
        // (llagentcamera.cpp, indra/newview): roll at 45 degrees per second.
        self.roll += (keys.roll_right - keys.roll_left) * 45.0_f32.to_radians() * dt;
    }

    /// The joystick's continuous pitch, as LLAgent::pitch updates the
    /// third-person camera; mouselook uses AgentState::pitch instead.
    pub fn joystick_pitch(&mut self, rate: f32, dt: f32, gamepad: bool) {
        if gamepad && rate != 0.0 {
            self.prepare_gamepad_seated_camera();
        }
        if !self.mouselook() && rate != 0.0 {
            let angle = -rate * dt.clamp(0.0, 0.2);
            if self.focus_on_avatar {
                self.pitch_by(angle);
            } else {
                self.orbit_over(angle);
            }
        }
    }

    pub fn gamepad_avatar_target(&self) -> Option<Uuid> {
        self.gamepad_follow_avatar.then_some(self.focus_object).flatten()
    }

    /// Called after the shared People-menu zoom action. Orbit and pan keep
    /// its existing object-relative tracking; a new selection starts at its head.
    pub fn gamepad_follow_head(&mut self, head: Vec3, agent: &mut AgentState, s: &CameraSettings) {
        if self.focus_geom.is_some_and(|g| g.avatar) && head.is_finite() {
            if !self.third_person() {
                self.change_to_third_person(agent, s, true);
            }
            self.pan(head - self.focus_target);
            self.gamepad_follow_avatar = true;
        }
    }

    pub fn seated_manual_view(&self) -> bool {
        self.avatar.seat.is_some() && self.gamepad_follow_avatar && self.focus_object == Some(self.own) && !self.focus_on_avatar
    }

    /// Use the existing object-relative camera for adjustable seated views.
    /// Driving controls must not restore the creator's follow simulation over it.
    fn prepare_gamepad_seated_camera(&mut self) {
        if self.vr_mode.is_some()
            || self.avatar.seat.is_none()
            || !self.focus_on_avatar
            || self.mouselook()
            || self.free.is_some()
            || self.flycam.is_some()
        {
            return;
        }
        self.last_mode = self.mode;
        self.mode = CameraMode::ThirdPerson;
        self.anim = None;
        self.focus_target = self.avatar.position.with_z(self.target.z);
        self.focus_offset = self.position - self.focus_target;
        self.focus_offset_target = self.focus_offset;
        self.focus_object = Some(self.own);
        self.focus_geom = None;
        self.focus_object_offset = self.focus_target - self.avatar.position;
        self.focus_on_avatar = false;
        self.gamepad_follow_avatar = true;
        self.fov_zoom = 0.0;
    }

    pub fn gamepad_zoom(&mut self, rate: f32, dt: f32, agent: &mut AgentState, s: &CameraSettings) {
        if rate != 0.0 {
            self.prepare_gamepad_seated_camera();
        }
        if self.vr_mode == Some(VrView::Avatar) && rate != 0.0 {
            self.vr_request(vr::FramingInput {
                recenter: false,
                zoom: rate,
            });
            self.vr_native_input();
        }
        if rate != 0.0 && self.third_person() && self.free.is_none() && self.flycam.is_none() {
            let distance = self.position.distance(self.target);
            self.orbit_in_with_mouselook(rate.clamp(-1.0, 1.0) * distance * dt.clamp(0.0, 0.2), agent, s, false);
        }
    }

    fn clear_avatar_pan(&mut self) {
        self.avatar_pan_offset = Vec3::ZERO;
        self.vr_pan_offset = Vec3::ZERO;
        self.gamepad_pan_active = false;
    }

    pub fn gamepad_pan_follows_player(&self) -> bool {
        self.gamepad_pan_active && self.gamepad_follow_avatar && self.focus_object == Some(self.own)
    }

    pub fn gamepad_pan_movement_yaw(&self) -> Option<f32> {
        let forward = -self.focus_offset_target;
        (self.gamepad_pan_follows_player() && self.avatar.seat.is_none() && forward.truncate().length_squared() > 1e-6)
            .then(|| forward.y.atan2(forward.x))
    }

    /// Keep a persistent pan point, using the native object-relative focus on
    /// desktop and translation-only framing in VR.
    pub fn gamepad_pan(&mut self, meters: glam::Vec2, agent: &mut AgentState, s: &CameraSettings) {
        if !meters.is_finite() || meters == glam::Vec2::ZERO {
            return;
        }
        self.prepare_gamepad_seated_camera();
        if !self.third_person() || self.free.is_some() || self.flycam.is_some() {
            return;
        }
        let forward = if self.vr_mode == Some(VrView::Avatar) {
            let gaze = self.vr_head.map_or(Vec3::NEG_Z, |head| head.rotation * Vec3::NEG_Z);
            self.vr_view(0.0).inverse().transform_vector3(gaze)
        } else {
            self.forward()
        };
        let left = Vec3::Z.cross(forward).normalize_or(Vec3::Y);
        let delta = left * meters.x + Vec3::Z * meters.y;
        self.avatar_pan_offset += delta;
        self.gamepad_pan_active = true;
        if self.vr_mode == Some(VrView::Avatar) {
            self.vr_request(vr::FramingInput { recenter: true, zoom: 0.0 });
            return;
        }
        if self.focus_on_avatar {
            let focus = self.avatar.position.with_z(self.target.z);
            self.set_view(self.position, focus, agent, s);
            self.set_animation_duration(s.zoom_time, true);
            self.focus_object = Some(self.own);
            self.gamepad_follow_avatar = true;
        }
        if self.focus_geom.is_some_and(|geometry| geometry.avatar) {
            self.gamepad_follow_avatar = true;
        }
        self.pan(delta);
    }

    #[cfg(test)]
    pub fn gamepad_pan_vertical(&mut self, meters: f32, agent: &mut AgentState, s: &CameraSettings) {
        self.gamepad_pan(glam::Vec2::new(0.0, meters), agent, s);
    }

    /// Turn the third-person view with a gamepad while the avatar is idle.
    /// Once movement starts, the caller routes this input to the avatar instead.
    pub fn joystick_orbit_yaw(&mut self, rate: f32, dt: f32, agent: &mut AgentState) {
        if rate != 0.0 {
            self.prepare_gamepad_seated_camera();
        }
        if self.vr_mode == Some(VrView::Avatar) && rate != 0.0 {
            self.vr_native_input();
            self.vr_travel_heading = None;
        }
        if self.mouselook() || rate == 0.0 {
            return;
        }
        let radians = rate * dt.clamp(0.0, 0.2);
        if self.focus_on_avatar && self.third_person() {
            self.orbit_yaw += radians;
        } else {
            self.orbit_around(radians, agent);
        }
    }

    // ------------------------------------------------------------------ frame

    /// Once per frame, after the avatar moved (LLAgentCamera::updateCamera).
    pub fn update(&mut self, world: &mut World, s: &CameraSettings, f: &FrameInput) {
        self.update_moving(world, s, f);
        // the imposed view, over whatever the frame did to the camera
        if let Some(fixed) = self.fixed_view {
            // (the smoothing and the avatar's walk may have moved the eye:
            // it is put back where the capture started, and the real place
            // kept for the frame the view is released)
            self.fixed_real_position.get_or_insert(self.position);
            self.position = fixed.eye;
            self.target = self.position + fixed.forward;
            self.fov_y = fixed.fov_y;
            // (the roll is left alone: `view` and `up` ignore it while the
            // view is imposed, and it is the user's tilt to find afterwards)
        }
    }

    /// The imposed view lifted: the camera back where its own motion left it.
    pub fn release_fixed_view(&mut self) {
        self.fixed_view = None;
        if let Some(real) = self.fixed_real_position.take() {
            self.position = real;
        }
    }

    fn update_moving(&mut self, world: &mut World, s: &CameraSettings, f: &FrameInput) {
        self.read_rlva(&world.rlva);
        if self.vr_mode.is_none() {
            self.follow_seated_camera(world, s, f.now);
        }
        self.rlva_at_min = false;
        self.rlva_at_max = false;
        self.leaving_shoulder &= self.anim.is_some();
        self.rlva_boom = None;
        self.boom_direction = None;
        // Only the actual preference changing invalidates a retained lens.
        self.sync_flycam_lens_preference(s.fov);
        if !world.rlva.enabled() || self.flycam.is_some() {
            // The joystick flycam places the view and its lens itself, past
            // LLAgentCamera and LLViewerCamera::setDefaultFOV where RLVa's
            // limits are (LLViewerJoystick::moveFlycam,
            // indra/newview/llviewerjoystick.cpp): none of them reaches it.
            self.update_unrestricted(world, s, s.fov, f);
            self.read_rlva_references(world, s, f);
            return;
        }
        let settings = world.rlva.camera_settings(s, f.aspect);
        self.discard_flycam_lens_for_rlva_force(&world.rlva);
        if self.mouselook() && self.rlva.no_mouselook {
            // a restriction that arrives in mouselook ends it
            // (RlvBehaviourModifierHandler<RLV_MODIFIER_SETCAM_AVDISTMIN>::onValueChange,
            // indra/newview/rlvhandler.cpp)
            self.change_to_default(&mut world.agent, &settings);
        }
        // a camera held closer to the avatar than the shoulder offset
        // (`@setcam_avdistmax`, `@camdistmax`) is the first-person view
        // those restrictions ask for, not a shoulder camera pulled inwards.
        // RLVa measures from the head (as `limit_rlva_distance`), and the
        // offset turns with the pitch, so the bound is the offset's length
        // plus the head's distance from the root (the triangle inequality):
        // never closer than the camera can get at any pitch, so the shoulder
        // view never stays past the limit (stricter, never looser)
        // (this frame's avatar: the update that reads it comes after)
        let avatar = avatar_frame(world, &settings, f.now);
        self.shoulder_reach = Vec3::new(s.ots_distance, s.ots_side, s.ots_height).length() + avatar.head(f).distance(avatar.root);
        if self.shoulder_refused(&world.rlva) && self.at_or_leaving_shoulder() {
            // at once: a camera still gliding from the shoulder to the eyes
            // would be past the limit until it is there, and so would the
            // move a seat taken this same frame starts (`sync_seat`)
            self.cut_to_eyes = true;
            self.shoulder = false;
            self.leaving_shoulder = false;
        }
        if world.rlva.camera_value("setcam_unlock").is_some() {
            if !self.focus_on_avatar {
                self.set_focus_on_avatar(true, false, false, &mut world.agent, &settings);
            }
            // nor does a preset take the seat's camera away
            self.seat_camera_aside = false;
        }
        self.update_unrestricted(world, &settings, s.fov, f);
        self.read_rlva_references(world, &settings, f);
        // (on its way from the shoulder to the eyes too: a seat may take the
        // avatar further from the camera than the limit)
        if self.mode != CameraMode::Mouselook || self.shoulder_view() || self.leaving_shoulder && self.anim.is_some() {
            self.limit_rlva_distance(world);
        }
        if let Some((min, max)) = world.rlva.camera_fov_limits(f.aspect) {
            self.fov_y = self.fov_y.clamp(min, max);
        }
    }

    /// What RLVa's distance limits are measured from: the avatar's head, and
    /// the place its own view gives the camera.
    fn read_rlva_references(&mut self, world: &World, s: &CameraSettings, f: &FrameInput) {
        self.rlva_references = (self.posed_head(f), self.view_base(s, f) + self.view_offset(&world.agent, s));
    }

    /// The RLVa block of LLAgentCamera::calcCameraPositionTargetGlobal
    /// (indra/newview/llagentcamera.cpp, originally LGPL 2.1), for the
    /// third-person and follow views only: mouselook keeps its eyes (#3982).
    /// `@setcam_avdistmin` / `max` are measured from the avatar's head,
    /// `@setcam_origindistmin` / `max` from the place the avatar's own view
    /// gives the camera. One of the two holds the camera, never both: the
    /// avatar's when its two limits are equal (`@camdistmax:0`), else the
    /// origin's when there is one.
    fn limit_rlva_distance(&mut self, world: &World) {
        let (avatar, origin) = held_distance_limits(&world.rlva);
        let (head, view) = self.rlva_references;
        if let Some((min, max)) = origin {
            self.clamp_rlva_distance(view, min, max, false);
        }
        if let Some((min, max)) = avatar {
            self.clamp_rlva_distance(head, min, max, true);
        }
    }

    /// Whether RLVa's distance limits now leave out a view kept from the
    /// shoulder (a 360° capture's eye, which stays where it was). The limits
    /// and which of the two holds are those of `limit_rlva_distance`.
    pub fn shoulder_eye_refused(&self, rlva: &crate::world::rlva::Rlva, eye: Vec3) -> bool {
        // (a camera held at a limit is at it, give or take the arithmetic)
        const SLACK: f32 = 0.01;
        let (avatar, origin) = held_distance_limits(rlva);
        let (head, view) = self.rlva_references;
        let outside =
            |limits: Option<(f32, f32)>, from| limits.is_some_and(|(min, max)| !(min - SLACK..=max + SLACK).contains(&eye.distance(from)));
        rlva.enabled() && (outside(avatar, head) || outside(origin, view))
    }

    /// The camera's distance to our head and to its origin, as RLVa's
    /// `@setcam_avdist…` and `@setcam_origindist…` limits measure them (the
    /// demo scenarios' log).
    pub fn rlva_distances(&self) -> (f32, f32) {
        let (head, origin) = self.rlva_references;
        (self.position.distance(head), self.position.distance(origin))
    }

    /// LLAgentCamera::clampCameraPosition: the camera brought back within
    /// `min` and `max` of `origin`, the maximum first. `holds_zoom`: the
    /// origin stays where it is when the avatar view zooms, so the zoom is
    /// held at the limit too (`zoom_distance`).
    fn clamp_rlva_distance(&mut self, origin: Vec3, min: f32, max: f32, holds_zoom: bool) {
        let offset = self.position - origin;
        let distance = offset.length();
        let limit = if distance > max {
            max
        } else if distance < min {
            min
        } else {
            return;
        };
        let direction = offset.try_normalize().unwrap_or(-Vec3::X);
        self.position = origin + direction * limit;
        self.rlva_at_max = distance > max;
        self.rlva_at_min = !self.rlva_at_max;
        self.rlva_origin = origin;
        // The avatar's own view: where the line the zoom moves the camera
        // along leaves the limit, measured back from where the camera was
        // found on it.
        self.rlva_boom = self
            .boom_direction
            .filter(|_| holds_zoom && self.focus_on_avatar && self.anim.is_none())
            .and_then(|along| {
                let start = offset - along * self.current_distance;
                let nearest = -start.dot(along);
                let boom = nearest + (nearest * nearest - start.length_squared() + limit * limit).sqrt();
                (boom.is_finite() && boom > 0.0).then(|| boom.max(MIN_CAMERA_DISTANCE))
            });
    }

    /// Our head joint as last posed (LLVOAvatar's mHeadp), or where the rest
    /// pose has it.
    fn posed_head(&self, f: &FrameInput) -> Vec3 {
        self.avatar.head(f)
    }

    /// What the avatar's own view is measured from: the avatar's root and
    /// mThirdPersonHeadOffset (none when seated).
    fn view_base(&self, s: &CameraSettings, f: &FrameInput) -> Vec3 {
        let head_offset = if self.avatar.seat.is_some() { Vec3::ZERO } else { Vec3::Z };
        self.avatar.root + head_offset + self.third_person_joint_delta(s, f.follow_joint_offset)
    }

    /// From there to the camera of the avatar's own view, before the
    /// simulator's plane, the zoom's easing and the flight lag.
    fn view_offset(&self, agent: &AgentState, s: &CameraSettings) -> Vec3 {
        self.frame_rotation(agent) * (self.offset_initial(s) * self.zoom_fraction * self.offset_scale(s))
    }

    fn sync_flycam_lens_preference(&mut self, fov: f32) {
        if self.flycam_lens.is_some_and(|(original, _)| original != fov) {
            // A subsequent lens edit takes ownership of the value, including
            // when the user later returns to the pre-flight preference.
            self.flycam_lens = Some((fov, fov));
            if let Some(flycam) = &mut self.flycam {
                flycam.set_fov(fov);
            }
        }
    }

    fn update_unrestricted(&mut self, world: &mut World, s: &CameraSettings, preference: f32, f: &FrameInput) {
        self.gamepad_ml_zoom.update(s.fov, f.dt, f.aspect, self.mouselook());
        if let Some(angle) = &mut self.free_lens {
            // Only window geometry changes the retained angle. RLVa bounds
            // the rendered angle and the starting point of the next edit.
            let (min, max) = lens_bounds(f.aspect, None);
            *angle = angle.max(min).min(max);
        }
        let dt = f.dt.max(0.0);
        self.dt = dt;
        self.draw_distance = f.draw_distance;
        self.region_width = f.region_width;
        self.unconstrained = s.disable_constraints;
        self.own = world.agent_id;
        self.avatar = avatar_frame(world, s, f.now);
        self.travel = (Vec3::ZERO, Vec3::ZERO);
        self.sync_seat(&mut world.agent, s);
        if std::mem::take(&mut self.cut_to_eyes) {
            self.anim = None;
        }
        self.own_view = self.track.is_some() || self.flycam.is_some() || self.free.is_some();
        if self.own_view {
            // a view of their own, and the way back starts from it; only the
            // follow camera waits where it was
            self.shoulder_to_third &= self.mode == CameraMode::Follow;
        }
        if let Some((pose, _)) = self.track {
            // the Director's track: its own view; the camera it took the
            // view from waits for its return (RLVa's limits still apply to
            // it, in `update`)
            self.position = pose.position;
            self.target = pose.position + pose.forward();
            self.fov_y = pose.fov;
            self.roll = pose.roll();
            self.anim = None;
            return;
        }
        if let Some(flycam) = self.flycam {
            self.position = flycam.position;
            self.target = flycam.position + flycam.forward();
            self.fov_y = flycam.fov;
            self.roll = flycam.roll();
            self.anim = None;
            return;
        }
        if let Some(free) = self.free {
            // the free camera's own view; the avatar's waits for its return
            self.position = free.position;
            self.target = free.target();
            self.fov_y = self.zoomed_fov(s, f.aspect, self.retained_fov(preference, world, f.aspect));
            self.anim = None;
            return;
        }
        self.follow_available = self.vr_mode.is_none() && !self.seat_camera_aside && world.scripted_camera.active().is_some();
        if self.vr_mode.is_some() && self.mode == CameraMode::Follow {
            self.change_to_third_person(&mut world.agent, s, false);
        }
        if self.third_person() && self.focus_on_avatar && self.follow_available {
            self.change_to_follow(&world.agent, s);
        }
        if self.mode == CameraMode::Follow {
            if let Some(params) = world.scripted_camera.active() {
                if !self.initialized {
                    // Login / teleport starts at the avatar's new location;
                    // never smooth a follow simulation from the old region.
                    let eye = self
                        .sit_camera_point(world, f.now, true)
                        .unwrap_or_else(|| self.third_person_camera(&world.agent, s, f));
                    let at = self
                        .sit_camera_point(world, f.now, false)
                        .unwrap_or(self.avatar.position + self.frame_rotation(&world.agent) * self.focus_initial(s));
                    self.follow
                        .reset(eye, at, self.avatar.follow_root, self.follow_rotation(&world.agent));
                }
                self.follow
                    .update(params, self.avatar.follow_root, self.follow_rotation(&world.agent), dt);
            } else {
                self.change_to_third_person(&mut world.agent, s, true);
            }
        }
        let world = &*world;
        let agent = &world.agent;
        self.head = if self.vr_mode == Some(VrView::FirstPerson) && agent.is_sitting() {
            self.mouselook_eye(agent, s, f)
        } else {
            self.avatar.position + Vec3::Z * HEAD_HEIGHT
        };
        self.refresh_focus_object(
            world,
            s,
            f.now,
            self.gamepad_follow_avatar || (s.track_focus_object && f.edit_tracking != Some(false)),
        );
        // Camera Smoothing at 0 turns the glide off too (#5074)
        let zoom_half_life = if s.smoothing > 0.0 { DRAG_ZOOM_HALF_LIFE } else { 0.0 };
        self.follow_drag_zoom(zoom_half_life, dt);
        let offset_changed = self.focus_offset != self.focus_offset_target;
        // CAMERA_FOCUS_HALF_LIFE is 0: the offset follows at once
        self.focus_offset = self.focus_offset_target;
        let in_air = agent.flying || agent.velocity.z.abs() > 1.0;
        self.time_in_air = if in_air { self.time_in_air + dt } else { 0.0 };

        let mut camera_target = self.calc_camera_target(world, s, f);
        self.virtual_position = camera_target;
        let focus_target = self.calc_focus_target(world, s, f, camera_target);
        // field of view correction: the camera backs off, the view narrows
        // An edited object's growing extents must not move a frozen camera.
        if f.edit_tracking != Some(false) || offset_changed {
            self.fov_zoom = self.calc_fov_zoom();
        }
        camera_target = focus_target + (camera_target - focus_target) * (1.0 + self.fov_zoom);

        if !self.initialized {
            self.initialized = true;
            self.shoulder_to_third = false;
            self.anim = None;
            self.last_mode = self.mode;
            self.lag = Vec3::ZERO;
            self.current_distance = self.target_distance;
            self.current_fov_zoom = self.fov_zoom;
            self.smoothing_last_global = camera_target.as_dvec3();
            self.smoothing_last_agent = (camera_target - self.avatar.position).as_dvec3();
            self.smoothing_goal_global = self.smoothing_last_global;
            self.smoothing_goal_agent = self.smoothing_last_agent;
            self.position = camera_target;
            self.target = focus_target;
            self.fov_y = self.zoomed_fov(s, f.aspect, self.retained_fov(preference, world, f.aspect));
            return;
        }

        // transition between modes / focus points
        let (mut camera, focus) = match self.anim {
            Some(mut a) => {
                a.elapsed += dt;
                let fraction = if a.duration > 0.0 { a.elapsed / a.duration } else { 1.0 };
                // into mouselook: stop short of the head
                let skip = if a.start_camera == camera_target {
                    0.0
                } else {
                    HEAD_BUFFER_SIZE / a.start_camera.distance(camera_target)
                };
                let finish = if self.mouselook() && !self.shoulder { 1.0 - skip } else { 1.0 };
                if fraction < finish {
                    self.anim = Some(a);
                    let k = smoothstep(fraction);
                    (
                        a.camera(camera_target, focus_target, k),
                        a.start_focus.lerp_monotonic(focus_target, k),
                    )
                } else {
                    self.anim = None;
                    self.last_mode = self.mode;
                    (camera_target, focus_target)
                }
            }
            None => {
                self.last_mode = self.mode;
                (camera_target, focus_target)
            }
        };

        // smoothing: relative to the avatar when following it (the avatar
        // moves too jerkily in world space to smooth there). `lerp_monotonic`
        // and not `lerp`: glam's `lerp` (a * (1 - k) + b * k) does not give
        // back `a` when both ends are equal, and which neighbor it rounds to
        // depends on `k`, so on the frame time: a camera at rest then moved
        // by one step of its coordinates in about one frame out of four.
        let agent_pos = self.avatar.position;
        let goal_global = camera.as_dvec3();
        let goal_agent = (camera - agent_pos).as_dvec3();
        let (mut global, mut relative) = (goal_global, goal_agent);
        self.smoothing_stop |= f.build_mode;
        if self.third_person() && !self.smoothing_stop {
            let k = f64::from(interpolant(s.smoothing * SMOOTHING_HALF_LIFE, dt));
            let max = f64::from(MAX_CAMERA_SMOOTH_DISTANCE);
            if self.focus_on_avatar && self.focus_object.is_none() {
                if (goal_agent - self.smoothing_goal_agent).length() < max {
                    relative = self.smoothing_last_agent.lerp_monotonic(goal_agent, k);
                    camera = relative.as_vec3() + agent_pos;
                    global = camera.as_dvec3();
                }
            } else if (goal_global - self.smoothing_goal_global).length() < max {
                global = self.smoothing_last_global.lerp_monotonic(goal_global, k);
                camera = global.as_vec3();
                // back on the avatar, the smoothing goes on from here
                // (LLAgentCamera::updateCamera keeps the goal: a jump as
                // soon as the lag is visible)
                relative = global - agent_pos.as_dvec3();
            }
        }
        self.smoothing_last_global = global;
        self.smoothing_last_agent = relative;
        self.smoothing_goal_global = goal_global;
        self.smoothing_goal_agent = goal_agent;
        self.smoothing_stop = false;
        let lag = (global - goal_global).length();
        self.shoulder_to_third = self.shoulder_to_third
            && (self.anim.is_some()
                || lag > SMOOTHING_ARRIVED
                || self.mode == CameraMode::Follow
                    && world.scripted_camera.active().is_some_and(|params| {
                        let rotation = self.follow_rotation(agent);
                        !self
                            .follow
                            .rests(params, self.avatar.follow_root, rotation, dt, SMOOTHING_ARRIVED as f32)
                    }));

        self.current_fov_zoom += (self.fov_zoom - self.current_fov_zoom) * interpolant(FOV_ZOOM_HALF_LIFE, dt);
        self.position = camera;
        self.target = focus;
        self.travel = (camera_target - camera, focus_target - focus);
        self.fov_y = self.zoomed_fov(s, f.aspect, self.retained_fov(preference, world, f.aspect));
    }

    /// While seated the agent frame turns with the seat (setupSitCamera,
    /// LLVOAvatar::sitOnObject / getOffObject); `agent.yaw` stays a world
    /// heading for the rest of the viewer.
    fn sync_seat(&mut self, agent: &mut AgentState, s: &CameraSettings) {
        let flat = |v: Vec3| (v.truncate().length_squared() > 1e-6).then(|| v.y.atan2(v.x));
        // another linkset while seated: its frame starts over, the old
        // seat's sit camera and pitch kept as getOffObject leaves them
        let current = self
            .seat
            .filter(|seat| self.avatar.seat.is_none() || seat.object == self.avatar.seat_id);
        match (self.avatar.seat, current) {
            (Some(rot), None) => {
                let at = rot.inverse() * Vec3::new(agent.yaw.cos(), agent.yaw.sin(), 0.0);
                self.seat = Some(Seat {
                    local_yaw: flat(at).unwrap_or(0.0),
                    written_yaw: agent.yaw,
                    object: self.avatar.seat_id,
                });
                self.seat_camera_aside = false;
                self.start_animation(s);
                if self.force_mouselook && self.vr_mode.is_none() {
                    self.change_to_mouselook(agent, s, true);
                }
            }
            (Some(rot), Some(mut seat)) if self.avatar.camera_decoupled && self.mouselook() => {
                // VEHICLE_FLAG_CAMERA_DECOUPLED keeps the mouselook agent
                // frame in world space (LLAgent::changeCameraToMouselook
                // resets its axes); the third-person sit camera still turns
                // with the vehicle (LLAgentCamera::calcCameraPositionTargetGlobal).
                // Track that heading in seat space in case the flag is
                // cleared, or mouselook left, while the agent remains seated.
                let world_heading = Vec3::new(agent.yaw.cos(), agent.yaw.sin(), 0.0);
                if let Some(local_yaw) = flat(rot.inverse() * world_heading) {
                    seat.local_yaw = local_yaw;
                }
                seat.written_yaw = agent.yaw;
                self.seat = Some(seat);
            }
            (Some(rot), Some(mut seat)) => {
                // turning keys and steering change the heading inside the seat
                seat.local_yaw += agent.yaw - seat.written_yaw;
                if let Some(yaw) = flat(rot * Vec3::new(seat.local_yaw.cos(), seat.local_yaw.sin(), 0.0)) {
                    agent.yaw = yaw;
                }
                seat.written_yaw = agent.yaw;
                self.seat = Some(seat);
            }
            (None, Some(_)) => {
                self.seat = None;
                self.sit_camera = None;
                self.seat_camera_aside = false;
                self.pitch = 0.0;
                self.fov_zoom = 0.0;
                agent.pitch = 0.0;
            }
            (None, None) => {}
        }
    }

    fn vr_tracks_other_avatar(&self) -> bool {
        self.vr_mode == Some(VrView::Avatar) && self.gamepad_avatar_target().is_some_and(|id| id != self.own)
    }

    /// LLAgentCamera::validateFocusObject and the object tracking of
    /// calcFocusPositionTargetGlobal.
    fn refresh_focus_object(&mut self, world: &World, s: &CameraSettings, now: Instant, track: bool) {
        let Some(id) = self.focus_object else {
            self.focus_geom = None;
            return;
        };
        if (self.gamepad_follow_avatar || self.focus_geom.is_none()) && id == self.own {
            // The normal player camera uses AvatarFrame too. Its position is
            // available before our object arrives and follows seated motion.
            if self.gamepad_follow_avatar || track {
                self.focus_target = self.avatar.position + self.focus_object_offset;
            } else {
                self.focus_object_offset = self.focus_target - self.avatar.position;
            }
            return;
        }
        match focus_geometry(world, &id, now, self.vr_tracks_other_avatar()) {
            None => {
                // the object is gone: keep the point, animate from there
                self.start_animation(s);
                self.focus_object = None;
                self.focus_geom = None;
                self.focus_object_offset = Vec3::ZERO;
                self.fov_zoom = 0.0;
            }
            Some(mut g) => {
                if self.focus_geom.is_none() {
                    self.focus_object_offset = self.focus_target - g.position;
                }
                g.picked_attachment = self.focus_geom.and_then(|geom| geom.picked_attachment);
                self.focus_geom = Some(g);
                if !self.focus_on_avatar {
                    if track {
                        self.focus_target = g.position + self.focus_object_offset;
                    } else {
                        self.focus_object_offset = self.focus_target - g.position;
                    }
                }
            }
        }
    }

    /// The seat's camera (llSetCameraEyeOffset / AtOffset), in render space;
    /// None while a preset shows in its place.
    fn sit_camera_point(&self, world: &World, now: Instant, eye: bool) -> Option<Vec3> {
        if self.vr_mode.is_some() || self.seat_camera_aside {
            return None;
        }
        let sit = self.sit_camera?;
        self.avatar.seat?;
        let idx = world.objects.index_of_uuid(&sit.object)?;
        let (p, r, _) = Scene::object_transform(world, idx, now, 0)?;
        Some(p + r * if eye { sit.eye } else { sit.at })
    }

    fn mouselook_eye(&self, agent: &AgentState, s: &CameraSettings, f: &FrameInput) -> Vec3 {
        // the left system eye: the Legacy Viewer's seated and ground-sit eye
        let posed = f.eye_offset.filter(|p| p.is_finite());
        // Requested opt-in: follow the eyes' translation, never the head's
        // rotation. calc_focus_target keeps the mouse's world-space aim.
        // Standing, the point between the eyes, as its label says; sitting,
        // the left system eye the Legacy Viewer's seated camera follows, so
        // a vehicle's periscope eye (#4606) still carries the view.
        let followed = if agent.is_sitting() {
            posed
        } else {
            f.eye_midpoint.filter(|p| p.is_finite())
        };
        if s.mouselook_follow_eyes
            && let Some(eyes) = followed
        {
            return self.avatar.render_root + self.avatar.render_rotation * eyes;
        }
        if let Some(rotation) = self.avatar.rotation {
            // LLVOAvatar::updateHeadOffset / LLAgentCamera::calcCameraPositionTargetGlobal:
            // seated eyes follow the full animated pose through the avatar and
            // seat rotations, including the legacy 0.1 m local eye adjustment.
            let eyes = posed.unwrap_or(Vec3::new(0.12, 0.0, HEAD_HEIGHT));
            self.avatar.root + rotation * (eyes + Vec3::Z * 0.1)
        } else if agent.ground_sit {
            // Legacy Viewer's parentless sitting branch uses the posed eye
            // height and the same 0.1 m adjustment, without head X/Y motion.
            let height = posed.map_or(HEAD_HEIGHT, |eyes| eyes.z) + 0.1;
            self.avatar.root + self.avatar.render_rotation * Vec3::Z * height
        } else {
            self.avatar.position + Vec3::Z * HEAD_HEIGHT + agent.forward() * 0.12
        }
    }

    /// LLAgentCamera::calcCameraPositionTargetGlobal.
    fn calc_camera_target(&mut self, world: &World, s: &CameraSettings, f: &FrameInput) -> Vec3 {
        let agent = &world.agent;
        let mut camera = match self.mode {
            CameraMode::Mouselook if self.shoulder => self.shoulder_eye(agent, s),
            CameraMode::Mouselook => self.mouselook_eye(agent, s, f),
            CameraMode::Follow if self.focus_on_avatar => self.follow.eye,
            CameraMode::ThirdPerson if self.focus_on_avatar => match self.sit_camera_point(world, f.now, true) {
                // a valid sit camera establishes the view without the boom
                // frame that clears the pending distance (leaving mouselook)
                Some(p) => {
                    self.distance_target_pending = false;
                    self.leaving_head = false;
                    p
                }
                None => self.third_person_camera(agent, s, f),
            },
            CameraMode::ThirdPerson | CameraMode::Follow => {
                self.focus_target + self.focus_offset + self.third_person_joint_delta(s, f.follow_joint_offset)
            }
        };
        // The sphere around the avatar keeps a following camera (and
        // mouselook) inside the draw distance, as
        // LLAgentCamera::calcCameraPositionTargetGlobal does when camera
        // constraints are on. A camera aimed at its own focus (People >
        // Zoom, alt-cam) is not pulled back onto that sphere on purpose:
        // from a sky platform the pull would stop short of someone on the
        // ground. The Second Life viewer and Firestorm still clamp every
        // camera to that sphere; Aurora does not, so Zoom and alt-cam can
        // reach a distant focus. Orbiting that focus is still limited by
        // max_zoom_distance.
        let tied_to_avatar = self.focus_on_avatar || self.mode == CameraMode::Mouselook;
        if !s.disable_constraints && tied_to_avatar {
            let offset = camera - self.avatar.position;
            let distance = offset.length();
            if distance > f.draw_distance {
                camera = self.avatar.position + offset * (f.draw_distance / distance);
            }
        }
        // not underground (getCameraMinOffGround)
        let min_off_ground = if self.mouselook() && !self.shoulder {
            0.0
        } else if s.disable_constraints {
            -1000.0
        } else {
            0.5
        };
        if let Some(land) = world.ground_height(camera) {
            camera.z = camera.z.max(land + min_off_ground);
        }
        camera
    }

    /// How far along `offset` from `base` the camera may go before the plane
    /// the simulator found (LLAgentCamera::calcCameraPositionTargetGlobal).
    fn distance_before_plane(&self, base: Vec3, offset: Vec3, s: &CameraSettings) -> f32 {
        let mut distance = offset.length();
        if !s.disable_constraints && self.collide_plane != Vec4::ZERO && self.avatar.seat.is_none() {
            let normal = self.collide_plane.truncate();
            let w = self.collide_plane.w;
            let mut offset_dot = offset.dot(normal);
            if offset_dot.abs() < 0.001 {
                offset_dot = 0.001;
            }
            let pos_dot = base.dot(normal);
            if pos_dot > w {
                if offset_dot + pos_dot < w {
                    distance *= (pos_dot - w - CAMERA_COLLIDE_EPSILON) / -offset_dot;
                }
            } else if offset_dot + pos_dot > w {
                distance *= (w - pos_dot - CAMERA_COLLIDE_EPSILON) / offset_dot;
            }
        }
        distance
    }

    /// Behind the avatar: the camera offset, kept in front of the plane the
    /// simulator found between the head and the camera, lagging behind in
    /// the air.
    fn third_person_camera(&mut self, agent: &AgentState, s: &CameraSettings, f: &FrameInput) -> Vec3 {
        let dt = self.dt;
        let frame = self.frame_rotation(agent);
        let base = self.view_base(s, f);
        let offset = self.view_offset(agent, s);
        let dir = offset.normalize_or_zero();
        let distance = self.distance_before_plane(base, offset, s);
        self.target_distance = distance.max(MIN_CAMERA_DISTANCE);
        self.distance_target_pending = false;
        self.boom_direction = Some(dir).filter(|d| *d != Vec3::ZERO);
        if self.vr_mode == Some(VrView::Avatar) && self.vr_native_pose.is_none() && !self.initialized {
            self.current_distance = self.target_distance;
        }
        if self.target_distance != self.current_distance {
            self.current_distance += (self.target_distance - self.current_distance) * interpolant(CAMERA_ZOOM_HALF_LIFE, dt);
        }
        if (self.current_distance - self.target_distance).abs() <= ON_AVATAR_TOLERANCE {
            self.leaving_head = false;
        }
        let camera = base + dir * self.current_distance;
        // lag behind the avatar while in the air (DynamicCameraStrength)
        if self.anim.is_none() && self.time_in_air > GROUND_TO_AIR_CAMERA_TRANSITION_START_TIME {
            let mut at = frame * Vec3::X;
            at.z = 0.0;
            let at = at.normalize_or(Vec3::X);
            // ease in from the ground to avoid a camera pop
            let u =
                ((self.time_in_air - GROUND_TO_AIR_CAMERA_TRANSITION_START_TIME) / GROUND_TO_AIR_CAMERA_TRANSITION_TIME).clamp(0.0, 1.0);
            let target_lag = if f.steering {
                Vec3::ZERO
            } else {
                agent.velocity * s.dynamic_strength / 30.0
            };
            self.lag = self.lag.lerp_monotonic(target_lag, interpolant(CAMERA_LAG_HALF_LIFE, dt) * u);
            let lag = self.lag.length();
            if lag > MAX_CAMERA_LAG {
                self.lag *= MAX_CAMERA_LAG / lag;
            }
            // the avatar stays in front of the camera
            let min = MIN_CAMERA_LAG * u;
            let dot = (self.lag - at * min).dot(at);
            if dot < -min {
                self.lag -= (dot + min) * at;
            }
        } else {
            self.lag = self.lag.lerp_monotonic(Vec3::ZERO, interpolant(0.15, dt));
        }
        camera - self.lag
    }

    /// Keep camera and focus offsets unchanged while translating the shot with
    /// the selected joint's movement from its neutral position.
    fn third_person_joint_delta(&self, s: &CameraSettings, joint: Option<Vec3>) -> Vec3 {
        if !self.needs_animated_joint(s) {
            return Vec3::ZERO;
        }
        joint
            .filter(|offset| offset.is_finite())
            .map(|offset| {
                self.avatar.render_rotation
                    * offset.clamp_length_max(FOLLOW_JOINT_MAX_OFFSET)
                    * follow_joint_intensity_scale(s.third_person_follow_intensity)
            })
            .unwrap_or(Vec3::ZERO)
    }

    /// The mouselook view direction. LLAgentCamera::calcFocusPositionTargetGlobal
    /// (indra/newview/llagentcamera.cpp, originally LGPL 2.1): seated, the
    /// agent frame is the seat's, turned by the seat's render rotation unless
    /// the vehicle decouples the camera; LLAgent::yaw / pitch turn it about
    /// the seat's up and left axes. The mouse's heading and pitch are then
    /// the seat's, so the aim pitches and banks with the vehicle.
    fn mouselook_aim(&self, agent: &AgentState) -> Vec3 {
        let p = agent.pitch;
        match (self.avatar.seat, self.seat) {
            (Some(seat), Some(s)) if !self.avatar.camera_decoupled => {
                seat * Quat::from_rotation_z(s.local_yaw) * Quat::from_rotation_y(-p) * Vec3::X
            }
            _ => {
                let y = agent.yaw;
                Vec3::new(y.cos() * p.cos(), y.sin() * p.cos(), p.sin())
            }
        }
    }

    /// The mouselook aim as a rotation: X along the aim, Z up, no roll.
    fn aim_rotation(&self, agent: &AgentState) -> Quat {
        let aim = self.mouselook_aim(agent).normalize_or(Vec3::X);
        let yaw = aim.y.atan2(aim.x);
        let pitch = aim.z.clamp(-1.0, 1.0).asin();
        Quat::from_rotation_z(yaw) * Quat::from_rotation_y(-pitch)
    }

    /// The over-the-shoulder camera. Port of the CAMERA_MODE_OTS branch of
    /// LLAgentCamera::calcCameraPositionTargetGlobal (Megapahit viewer,
    /// indra/newview/llagentcamera.cpp, originally LGPL 2.1): the offset
    /// (back, side, up) in the aim's frame from the avatar's root, so the
    /// camera swings round the avatar as the mouse turns and pitches it.
    /// Kept in front of the simulator's plane like the view behind the avatar,
    /// and eased there the same way: a wall between the two pulls the camera
    /// in.
    fn shoulder_eye(&mut self, agent: &AgentState, s: &CameraSettings) -> Vec3 {
        let offset = self.aim_rotation(agent) * Vec3::new(-s.ots_distance, s.ots_side, s.ots_height);
        let full = offset.length().max(MIN_CAMERA_DISTANCE);
        let allowed = self
            .distance_before_plane(self.avatar.root, offset, s)
            .clamp(MIN_CAMERA_DISTANCE, full);
        self.shoulder_fraction += (allowed / full - self.shoulder_fraction) * interpolant(CAMERA_ZOOM_HALF_LIFE, self.dt);
        self.avatar.root + offset * self.shoulder_fraction
    }

    /// The point the over-the-shoulder camera looks at, the
    /// CAMERA_MODE_OTS branch of LLAgentCamera::calcFocusPositionTargetGlobal
    /// (Megapahit viewer): ahead of the avatar along the aim, a little
    /// towards the camera's side and above the root, so the view converges
    /// on what the avatar aims at.
    fn shoulder_focus(&self, agent: &AgentState, s: &CameraSettings) -> Vec3 {
        let offset = Vec3::new(s.ots_focus_distance, s.ots_side * 0.3, s.ots_height * 0.5);
        self.avatar.root + self.aim_rotation(agent) * offset
    }

    /// LLAgentCamera::calcFocusPositionTargetGlobal.
    fn calc_focus_target(&self, world: &World, s: &CameraSettings, f: &FrameInput, camera_target: Vec3) -> Vec3 {
        let agent = &world.agent;
        match self.mode {
            CameraMode::Follow if self.focus_on_avatar => self.follow.at,
            // Keep the mouse's aim even if terrain or range constraints
            // move the eye away from its requested position.
            CameraMode::Mouselook if self.shoulder => self.shoulder_focus(agent, s),
            CameraMode::Mouselook => camera_target + self.mouselook_aim(agent),
            CameraMode::ThirdPerson | CameraMode::Follow if !self.focus_on_avatar => {
                self.focus_target + self.third_person_joint_delta(s, f.follow_joint_offset)
            }
            CameraMode::ThirdPerson | CameraMode::Follow => match self.sit_camera_point(world, f.now, false) {
                Some(p) => p,
                None => {
                    self.avatar.position
                        + self.frame_rotation(agent) * self.focus_initial(s)
                        + self.third_person_joint_delta(s, f.follow_joint_offset)
                }
            },
        }
    }

    /// LLAgentCamera::calcCameraFOVZoomFactor: closer to an object than its
    /// extents allow, the view narrows instead.
    fn calc_fov_zoom(&self) -> f32 {
        if self.mouselook() {
            return 0.0;
        }
        match self.focus_geom {
            Some(g) if !g.avatar && !self.focus_on_avatar => {
                let min = if self.unconstrained {
                    0.0
                } else {
                    focus::calc_camera_min_distance(&g, self.focus_object_offset, self.position, self.focus_target, self.near).0
                };
                let current = self.focus_offset.length().max(0.001);
                ((min - current) / current).clamp(0.0, 1000.0)
            }
            // focused on land or an avatar: keep it until the focus changes
            _ => self.fov_zoom,
        }
    }

    /// One log line (demo scenarios, diagnostics).
    pub fn describe(&self) -> String {
        format!(
            "{:?}, pos {:.2?}, target {:.2?}, fov {:.1}°, on avatar {}, orbit {:.2}, pitch {:.2}, zoom {:.2}, animating {}",
            self.mode,
            self.position,
            self.target,
            self.fov_y.to_degrees(),
            self.focus_on_avatar,
            self.orbit_yaw,
            self.pitch,
            self.zoom_fraction,
            self.anim.is_some()
        )
    }

    /// Use the rendered body (including its seat-relative rotation),
    /// rather than the independently steered camera frame.
    pub fn vr_avatar_yaw(world: &World, settings: &CameraSettings, now: Instant) -> f32 {
        let avatar = avatar_frame(world, settings, now);
        let forward = avatar.render_rotation * Vec3::X;
        if forward.truncate().length_squared() > 1e-6 {
            forward.y.atan2(forward.x)
        } else {
            world.agent.yaw
        }
    }

    fn follow_seated_camera(&mut self, world: &World, settings: &CameraSettings, now: Instant) {
        if !world.agent.seated || self.flycam.is_some() || self.free.is_some() {
            self.seat_camera_heading = None;
            return;
        }
        let current = avatar_frame(world, settings, now);
        let heading = current.rotation.and_then(|rotation| {
            if self.vr_mode == Some(VrView::Avatar) {
                // The world-up twist stays defined as the seat's forward
                // direction passes through vertical. At a pure inversion,
                // keep the last heading until twist is defined again.
                return if rotation.z * rotation.z + rotation.w * rotation.w > 1e-6 {
                    Some(2.0 * rotation.z.atan2(rotation.w))
                } else {
                    self.seat_camera_heading
                };
            }
            let forward = rotation * Vec3::X;
            (forward.truncate().length_squared() > 1e-6).then(|| forward.y.atan2(forward.x))
        });
        let previous = std::mem::replace(&mut self.seat_camera_heading, heading);
        let Some((previous, heading)) = previous.zip(heading) else { return };
        let delta = (heading - previous + PI).rem_euclid(TAU) - PI;
        if self.vr_mode == Some(VrView::FirstPerson) {
            self.vr_seat_turn += delta;
            return;
        }
        let player_camera =
            self.vr_mode == Some(VrView::Avatar) && (self.focus_on_avatar || self.gamepad_avatar_target() == Some(self.own));
        if !player_camera && !(self.vr_mode.is_none() && self.seated_manual_view()) {
            return;
        }
        // Transport the native camera's existing boom and smoothing history in
        // the seat frame. Orbit/pan/zoom remain relative to the moving avatar.
        let rotation = Quat::from_rotation_z(delta);
        self.avatar_pan_offset = rotation * self.avatar_pan_offset;
        self.vr_pan_offset = rotation * self.vr_pan_offset;
        let old = self.avatar.position;
        let new = current.position;
        let point = |p: Vec3| new + rotation * (p - old);
        for p in [
            &mut self.position,
            &mut self.target,
            &mut self.virtual_position,
            &mut self.focus_target,
        ] {
            *p = point(*p);
        }
        let rotation64 = rotation.as_dquat();
        for p in [&mut self.smoothing_last_global, &mut self.smoothing_goal_global] {
            *p = new.as_dvec3() + rotation64 * (*p - old.as_dvec3());
        }
        self.smoothing_last_agent = rotation64 * self.smoothing_last_agent;
        self.smoothing_goal_agent = rotation64 * self.smoothing_goal_agent;
        self.focus_offset = rotation * self.focus_offset;
        self.focus_offset_target = rotation * self.focus_offset_target;
        self.focus_object_offset = rotation * self.focus_object_offset;
        if let Some((eye, target)) = &mut self.vr_native_pose {
            *eye = point(*eye);
            *target = point(*target);
        }
        if let Some(eye) = &mut self.vr_last_eye {
            *eye = point(*eye);
        }
        if let Some(heading) = &mut self.vr_travel_heading {
            *heading = rotation * *heading;
        }
        if let Some(anim) = &mut self.anim {
            anim.start_camera = point(anim.start_camera);
            anim.start_focus = point(anim.start_focus);
        }
    }

    /// Enter a VR mode through the same focus/free-camera resets as desktop controls.
    pub fn enter_vr_mode(&mut self, mode: VrView, agent: &mut AgentState, settings: &CameraSettings, rig_yaw: f32) -> f32 {
        let vr_forward = self.vr_view(rig_yaw).inverse().transform_vector3(Vec3::NEG_Z);
        let body_yaw = agent.yaw;
        agent.yaw = rig_yaw;
        self.clear_flycam();
        self.end_free(settings);
        self.set_focus_on_avatar(true, false, true, agent, settings);
        let was_mouselook = self.mouselook();
        agent.pitch = 0.0;
        match mode {
            VrView::FirstPerson => self.enter_mouselook(agent, settings, false, false),
            VrView::Avatar => self.change_to_third_person(agent, settings, false),
            VrView::Flycam => {
                self.change_to_default(agent, settings);
                self.start_flycam(settings, was_mouselook);
                if let Some(flycam) = &mut self.flycam {
                    flycam.rotation =
                        crate::joystick::flycam::Flycam::from_direction(flycam.position, vr_forward, Vec3::Z, flycam.fov).rotation;
                }
            }
        }
        self.snap();
        self.vr_mode = Some(mode);
        self.seat_camera_heading = None;
        self.vr_seat_turn = 0.0;
        self.vr_frame_on_entry = mode == VrView::Avatar;
        self.vr_avatar_arrival = VrAvatarArrival::Idle;
        self.vr_head = None;
        self.vr_native_pose = None;
        self.vr_center_offset = Vec3::ZERO;
        self.vr_center_goal = None;
        self.vr_zoom_boom_z = None;
        self.vr_pan_offset = Vec3::ZERO;
        self.avatar_pan_offset = Vec3::ZERO;
        self.gamepad_pan_active = false;
        self.vr_travel_heading = (mode == VrView::Avatar).then_some(vr_forward);
        self.vr_input = vr::FramingInput::default();
        self.vr_heading_offset = 0.0;
        self.vr_body_offset = Vec3::ZERO;
        self.vr_last_frame = None;
        self.vr_last_eye = None;
        self.vr_movement_input = false;
        self.vr_orbit_input = false;
        self.vr_framing_active = 0;
        agent.yaw = body_yaw;
        match mode {
            VrView::FirstPerson | VrView::Flycam => rig_yaw,
            VrView::Avatar => vr_forward.y.atan2(vr_forward.x),
        }
    }

    pub fn vr_tracking(&mut self, pose: Option<aurora_render::HeadPose>) {
        if pose.is_none() && self.vr_head.is_some() {
            self.vr_input = vr::FramingInput::default();
            self.vr_movement_input = false;
            self.vr_orbit_input = false;
            self.vr_framing_active = 0;
            self.vr_center_goal = None;
            if self.vr_avatar_arrival == VrAvatarArrival::Settling {
                self.vr_avatar_arrival = VrAvatarArrival::Waiting;
            }
        }
        self.vr_head = pose;
    }
    pub fn vr_rebase(&mut self, reposition: bool) {
        self.vr_tracking(None);
        self.vr_input = vr::FramingInput::default();
        self.vr_last_frame = None;
        self.vr_last_eye = None;
        self.vr_movement_input = false;
        self.vr_orbit_input = false;
        self.vr_framing_active = 0;
        if reposition {
            self.vr_avatar_arrival = VrAvatarArrival::Idle;
            self.vr_native_pose = None;
            self.vr_center_offset = Vec3::ZERO;
            self.vr_zoom_boom_z = None;
            self.vr_travel_heading = None;
            self.snap();
        }
        self.vr_center_goal = None;
    }
    fn vr_native_input(&mut self) {
        if self.vr_mode == Some(VrView::Avatar)
            && let Some((eye, target)) = self.vr_native_pose
        {
            self.position = eye;
            self.target = target;
        }
    }
    pub fn vr_resume_avatar_follow(&mut self, agent: &mut AgentState, settings: &CameraSettings) {
        if self.focus_on_avatar || self.gamepad_avatar_target().is_none_or(|id| id == self.own) {
            return;
        }
        let heading = self.vr_view(0.0).inverse().transform_vector3(Vec3::NEG_Z);
        self.vr_native_input();
        self.set_focus_on_avatar(true, true, true, agent, settings);
        self.vr_travel_heading = Some(heading);
        self.vr_avatar_arrival = VrAvatarArrival::Waiting;
        self.vr_zoom_boom_z = None;
        self.vr_center_goal = None;
        self.vr_center_offset = Vec3::ZERO;
    }

    pub fn vr_reset_avatar_view(&mut self, agent: &mut AgentState, settings: &CameraSettings) {
        self.avatar_pan_offset = Vec3::ZERO;
        self.gamepad_pan_active = false;
        self.vr_resume_avatar_follow(agent, settings);
        self.vr_avatar_arrival = VrAvatarArrival::Waiting;
    }

    pub fn vr_request_orbit_framing(&mut self, active: bool) {
        self.vr_orbit_input |= active;
    }
    pub fn vr_request_movement_framing(&mut self, active: bool) {
        self.vr_movement_input |= active;
    }
    pub fn vr_request(&mut self, input: vr::FramingInput) {
        self.vr_input.recenter |= input.recenter;
        if input.zoom != 0.0 {
            self.vr_input.zoom = input.zoom;
        }
    }
    pub fn vr_body_goal(&self, head: aurora_render::HeadPose) -> vr::FollowGoal {
        // Keep the renderer's turn-pivot correction in the physical offset.
        // Rebase the asynchronous sample to the current body-compensated rig.
        let offset = head.position - head.rig_position;
        vr::FollowGoal {
            world: self.avatar.position + self.vr_body_offset + offset,
            physical: offset,
        }
    }

    pub fn vr_body_root(&self) -> Vec3 {
        self.avatar.position
    }
    pub fn vr_body_offset(&mut self, offset: Vec3) {
        if !offset.is_finite() {
            return;
        }
        let delta = offset - self.vr_body_offset;
        self.vr_body_offset = offset;
        if self.mouselook() {
            self.position += delta;
            self.target += delta;
        }
    }

    /// Physical body yaw is independent of the artificial camera rig.
    pub fn update_vr(&mut self, world: &mut World, settings: &CameraSettings, frame: &FrameInput, rig_yaw: f32) {
        let sampled_forward =
            (self.vr_mode == Some(VrView::Avatar)).then(|| self.vr_view(rig_yaw).inverse().transform_vector3(Vec3::NEG_Z));
        self.follow_seated_camera(world, settings, frame.now);
        let avatar = self.vr_mode == Some(VrView::Avatar);
        if avatar {
            if self.vr_input.zoom != 0.0
                && self.vr_zoom_boom_z.is_none()
                && let Some((eye, target)) = self.vr_native_pose
            {
                self.vr_zoom_boom_z = Some(eye.z - target.z);
            }
            self.vr_native_input();
        }
        let body_yaw = world.agent.yaw;
        let seated = world.agent.is_sitting();
        if !seated {
            world.agent.yaw = rig_yaw;
        }
        self.update(world, settings, frame);
        if !seated {
            world.agent.yaw = body_yaw;
        }
        if !avatar {
            self.stabilize_vr(&world.agent);
            return;
        }
        let previous = self.vr_last_eye.unwrap_or(self.position);
        let previous_boom = self.vr_native_pose.map(|(eye, target)| (target - eye).truncate().length());
        let mut native_eye = self.position;
        let native_target = self.target;
        if let Some(height) = self.vr_zoom_boom_z {
            native_eye.z = native_target.z + height;
        }
        let native_heading = (native_target - native_eye).with_z(0.0).normalize_or(Vec3::X);
        if let Some(heading) = self.vr_travel_heading {
            self.vr_heading_offset = (heading.y.atan2(heading.x) - native_heading.y.atan2(native_heading.x) + PI).rem_euclid(TAU) - PI;
            // Native focus smoothing can continue after the travel animation.
            // Hold the viewing direction until deliberate orbit input takes over.
        }
        let heading = Quat::from_rotation_z(self.vr_heading_offset) * native_heading;
        self.vr_native_pose = Some((native_eye, native_target));
        // Work in the yaw rig so the framing offset orbits with the camera.
        let yaw = Quat::from_rotation_z(heading.y.atan2(heading.x));
        let pivot = if self.focus_on_avatar {
            self.avatar.position.with_z(native_target.z)
        } else {
            native_target
        };
        let pivot_shift = (pivot - native_target).with_z(0.0);
        let orbit_eye = native_eye + pivot_shift;
        let orbiting = std::mem::take(&mut self.vr_orbit_input);
        let active = u8::from(self.vr_input.recenter)
            | (u8::from(std::mem::take(&mut self.vr_movement_input)) << 1)
            | (u8::from(orbiting) << 2)
            | (u8::from(self.vr_input.zoom > 0.0) << 3)
            | (u8::from(self.vr_input.zoom < 0.0) << 4);
        let started = active & !self.vr_framing_active != 0;
        self.vr_framing_active = active;
        let boom = (yaw.inverse() * (pivot - orbit_eye)).with_z(0.0);
        if let Some(head) = self.vr_head {
            // Use the sampled rig to remove artificial motion from the tracking offset.
            let sampled_forward = sampled_forward.unwrap_or(heading);
            let sampled_yaw = Quat::from_rotation_z(sampled_forward.y.atan2(sampled_forward.x));
            let tracked_offset = sampled_yaw.inverse() * (head.position - head.rig_position);
            let physical = tracked_offset.with_z(0.0);
            if self.anim.is_none()
                && self.vr_zoom_boom_z.is_some()
                && let Some(previous_boom) = previous_boom
            {
                // Route the native dolly distance along the actual head-to-avatar
                // line, including the remaining motion after trigger release.
                let axis = boom.normalize_or(Vec3::X);
                let native_delta = boom.length() - previous_boom;
                let dolly = |offset: &mut Vec3| {
                    let radial = axis * previous_boom - offset.with_z(0.0) - physical;
                    let radial_delta = native_delta.max((VR_AVATAR_MIN_DOLLY - radial.length()).min(0.0));
                    *offset += axis * native_delta - radial.normalize_or(axis) * radial_delta;
                };
                dolly(&mut self.vr_center_offset);
                if let Some(goal) = &mut self.vr_center_goal {
                    dolly(goal);
                }
            }
            if self.focus_on_avatar && self.vr_input.zoom > 0.0 && self.anim.is_none() && self.vr_last_frame != Some(frame.now) {
                let initial = self.initial_distance(settings);
                let limit = MIN_ZOOM_FRACTION.min(VR_AVATAR_MIN_DOLLY / initial);
                if self.zoom_fraction <= limit + 1e-5 {
                    // The native boom can reach its limit before the tracked eye
                    // does, particularly after entry framing or room-scale lean.
                    let close = |offset: &mut Vec3| {
                        let radial = boom - offset.with_z(0.0) - physical;
                        let remaining = (radial.length() - VR_AVATAR_MIN_DOLLY).max(0.0);
                        *offset += radial.normalize_or_zero() * remaining * interpolant(CAMERA_ZOOM_HALF_LIFE, frame.dt);
                    };
                    close(&mut self.vr_center_offset);
                    if let Some(goal) = &mut self.vr_center_goal {
                        close(goal);
                    }
                }
            }
            let entering = std::mem::take(&mut self.vr_frame_on_entry);
            let arrived = self.anim.is_none() && self.vr_avatar_arrival == VrAvatarArrival::Waiting;
            if self.anim.is_some() && !orbiting && !entering {
                self.vr_center_goal = None;
            } else if started || entering || arrived {
                let relative_gaze = head.rotation * Vec3::NEG_Z;
                let gaze = Vec3::new(-relative_gaze.z, -relative_gaze.x, relative_gaze.y);
                // Native eye smoothing can outlast the travel animation.
                // Use the destination the camera solver recorded this frame,
                // so the correction survives the remainder of that smoothing.
                let framing_boom = if arrived {
                    let destination = native_target + (self.virtual_position - native_target) * (1.0 + self.fov_zoom);
                    yaw.inverse() * (pivot - destination - pivot_shift)
                } else {
                    boom
                };
                let goal = if arrived && self.vr_tracks_other_avatar() && self.vr_zoom_boom_z.is_none() {
                    framing_boom - gaze.normalize_or(Vec3::X) * AVATAR_ZOOM_DISTANCE - tracked_offset
                } else {
                    let framing_boom = framing_boom.with_z(0.0);
                    let offset = self.vr_center_offset.with_z(0.0);
                    let radius = (framing_boom - offset - physical).length();
                    (framing_boom - gaze.with_z(0.0).normalize_or(Vec3::X) * radius - physical).with_z(self.vr_center_offset.z)
                };
                self.vr_center_goal = Some(goal);
                if arrived {
                    self.vr_avatar_arrival = VrAvatarArrival::Settling;
                }
                if entering {
                    self.vr_center_offset = goal;
                }
            }
        }
        if self.vr_last_frame != Some(frame.now) {
            if let Some(goal) = self.vr_center_goal {
                self.vr_center_offset += (goal - self.vr_center_offset) * (1.0 - 2.0_f32.powf(-frame.dt.clamp(0.0, 0.1) / 0.18));
                if self.vr_avatar_arrival == VrAvatarArrival::Settling && self.vr_center_offset.distance_squared(goal) < 0.01_f32.powi(2) {
                    self.vr_center_offset = goal;
                    self.vr_avatar_arrival = VrAvatarArrival::Idle;
                }
            }
            self.vr_pan_offset += (self.avatar_pan_offset - self.vr_pan_offset) * interpolant(settings.zoom_time * 0.25, frame.dt);
            self.vr_last_frame = Some(frame.now);
        }
        let translation = yaw * self.vr_center_offset + self.vr_pan_offset;
        self.position = orbit_eye + translation;
        self.target = pivot + translation;
        if world.rlva.enabled() {
            for (origin, low, high) in [
                (self.posed_head(frame), "setcam_avdistmin", "setcam_avdistmax"),
                (native_target, "setcam_origindistmin", "setcam_origindistmax"),
            ] {
                let min = world.rlva.camera_limit(low, 0.0, true);
                let max = world.rlva.camera_limit(high, f32::INFINITY, false).max(min);
                let limited = vr::constrained_distance(self.position, previous, origin, min, max);
                let delta = limited - self.position;
                self.position = limited;
                self.target += delta;
                self.vr_center_offset += yaw.inverse() * delta.with_z(0.0);
            }
        }
        // The simulator plane belongs to the player's local follow camera.
        // The desktop People zoom leaves that camera to follow another avatar.
        if self.avatar.seat.is_none()
            && !self.vr_tracks_other_avatar()
            && !settings.disable_constraints
            && !settings.ignore_sim_constraints
            && self.collide_plane != Vec4::ZERO
        {
            let normal = self.collide_plane.truncate();
            let old = previous.dot(normal) - self.collide_plane.w;
            let new = self.position.dot(normal) - self.collide_plane.w;
            if old * new < 0.0 {
                let limited = previous + (self.position - previous) * ((old / (old - new)).clamp(0.0, 1.0) * 0.999);
                let delta = limited - self.position;
                self.position = limited;
                self.target += delta;
                self.vr_center_offset += yaw.inverse() * delta.with_z(0.0);
            }
        }
        self.vr_last_eye = Some(self.position);
        self.shake = Vec3::ZERO;
        self.vr_input = vr::FramingInput::default();
    }

    /// Keep the submitted camera, streaming and LOD origin on the VR rig.
    pub fn stabilize_vr(&mut self, agent: &AgentState) {
        self.shake = Vec3::ZERO;
        if self.mouselook() {
            self.position = self.head + self.vr_body_offset;
            self.target = self.position + agent.forward();
        }
    }

    /// A level VR rig, independent of animated eyes and region camera shake.
    pub fn vr_view(&self, rig_yaw: f32) -> Mat4 {
        let position = if let Some(flycam) = self.flycam {
            flycam.position
        } else if self.mouselook() {
            self.head + self.vr_body_offset
        } else {
            self.position
        };
        let forward = if let Some(flycam) = self.flycam {
            flycam.forward()
        } else if self.mouselook() {
            let yaw = rig_yaw + self.vr_seat_turn;
            Vec3::new(yaw.cos(), yaw.sin(), 0.0)
        } else {
            self.vr_travel_heading
                .unwrap_or_else(|| Quat::from_rotation_z(self.vr_heading_offset) * self.forward())
        };
        let heading = Vec3::new(forward.x, forward.y, 0.0).normalize_or(Vec3::X);
        glam::camera::rh::view::look_to_mat4(position, heading, Vec3::Z)
    }

    pub fn view(&self) -> Mat4 {
        if let Some(fixed) = self.fixed_view {
            return glam::camera::rh::view::look_to_mat4(self.position, fixed.forward, fixed.up);
        }
        if let Some((pose, _)) = self.track {
            return glam::camera::rh::view::look_to_mat4(self.position + self.shake, pose.forward(), pose.up());
        }
        if let Some(flycam) = self.flycam {
            return glam::camera::rh::view::look_to_mat4(self.position + self.shake, flycam.forward(), flycam.up());
        }
        // Scripts may set identical eye / focus points or look vertically.
        let direction = self.forward();
        let up = self.view_up();
        glam::camera::rh::view::look_to_mat4(self.position + self.shake, direction, up)
    }

    pub fn view_up(&self) -> Vec3 {
        if let Some(fixed) = self.fixed_view {
            return fixed.up;
        }
        if let Some((pose, _)) = self.track {
            return pose.up();
        }
        if let Some(flycam) = self.flycam {
            return flycam.up();
        }
        let direction = self.forward();
        let up = self
            .seated_mouselook_up()
            .filter(|up| direction.cross(*up).length_squared() > 1e-6)
            .unwrap_or_else(|| view_reference_up(direction));
        glam::Quat::from_axis_angle(direction, self.roll) * up
    }

    /// LLAgentCamera::updateCamera (indra/newview/llagentcamera.cpp,
    /// originally LGPL 2.1): seated in mouselook, the camera's up is the
    /// avatar's +Z, so the view banks and pitches with the vehicle; the
    /// mode of a running transition is the one it leaves (mLastCameraMode).
    fn seated_mouselook_up(&self) -> Option<Vec3> {
        let mode = if self.anim.is_some() { self.last_mode } else { self.mode };
        if mode != CameraMode::Mouselook {
            return None;
        }
        self.avatar.rotation.map(|rotation| rotation * Vec3::Z)
    }

    /// LLAgent::getHeadRotation (indra/newview/llagent.cpp, LGPL 2.1): a
    /// complete orientation, not a pitch offset. Outside mouselook use the
    /// avatar object's facing, independent of camera orbit and body lag.
    /// Seated orientations are local to the seat in AgentUpdate.
    pub fn head_rotation(&self, agent: &AgentState) -> Quat {
        let rotation = if self.mouselook() {
            let at = self.forward();
            let left = self.view_up().cross(at).normalize_or(Vec3::Y);
            let up = at.cross(left).normalize_or(Vec3::Z);
            Quat::from_mat3(&glam::Mat3::from_cols(at, left, up))
        } else {
            self.avatar.rotation.unwrap_or_else(|| agent.body_rotation())
        };
        self.avatar.seat.map_or(rotation, |seat| (seat.inverse() * rotation).normalize())
    }

    /// The view panned by `right` and `up` metres across the screen.
    pub fn pan_offset(&self, right: f32, up: f32) -> Vec3 {
        let forward = self.forward();
        let side = forward.cross(Vec3::Z).normalize_or(Vec3::Y);
        let above = side.cross(forward).normalize_or(Vec3::Z);
        side * right + above * up
    }

    pub fn proj(&self, aspect: f32) -> Mat4 {
        glam::camera::rh::proj::directx::perspective_infinite_reverse(self.fov_y, aspect.max(0.1), self.near)
    }

    /// The projection of a photo of `aspect` taken from a window of
    /// `window_aspect`: exactly the part of the window's view the photo's
    /// proportions frame (what the full-frame view leaves clear). Narrower
    /// than the window it keeps the vertical field; wider, the horizontal one.
    pub fn photo_proj(&self, aspect: f32, window_aspect: f32) -> Mat4 {
        let (aspect, window_aspect) = (aspect.max(0.1), window_aspect.max(0.1));
        let fov = if aspect > window_aspect {
            2.0 * ((self.fov_y * 0.5).tan() * window_aspect / aspect).atan()
        } else {
            self.fov_y
        };
        glam::camera::rh::proj::directx::perspective_infinite_reverse(fov, aspect, self.near)
    }
}

/// RLVa's camera_fov_limits already accounts for the window aspect.
fn lens_bounds(aspect: f32, limits: Option<(f32, f32)>) -> (f32, f32) {
    limits.unwrap_or_else(|| (mouselook_zoom::min_view(aspect), mouselook_zoom::max_view(aspect)))
}

/// Height of the eyes above the avatar's position (mouselook, unlockView).
const HEAD_HEIGHT: f32 = 0.7;

/// Our avatar's root, position and seat this frame.
impl AvatarFrame {
    /// The head as it is drawn (`Camera::posed_head`).
    fn head(&self, f: &FrameInput) -> Vec3 {
        let head = f.head_offset.filter(|p| p.is_finite()).unwrap_or(Vec3::Z * 0.65);
        self.render_root + self.render_rotation * head
    }
}

fn avatar_frame(world: &World, s: &CameraSettings, now: Instant) -> AvatarFrame {
    let agent = &world.agent;
    let fallback = AvatarFrame {
        root: agent.position,
        position: agent.position,
        follow_root: agent.position,
        rotation: None,
        render_root: agent.position,
        render_rotation: Quat::from_rotation_z(agent.yaw),
        seat: None,
        seat_id: None,
        camera_decoupled: false,
    };
    let id = world.agent_id;
    let Some(idx) = world.objects.index_of_uuid(&id) else {
        return fallback;
    };
    let Some((position, rotation, _)) = Scene::object_transform_unshifted(world, idx, now) else {
        return fallback;
    };
    let parent = world
        .objects
        .get(idx)
        .filter(|o| o.parent_id != 0)
        .and_then(|o| world.objects.parent_of(o));
    let seat = parent
        .and_then(|parent| Scene::object_transform(world, parent, now, 0))
        .map(|(_, r, _)| r);
    // flagCameraDecoupled is read on the avatar's root, the linkset it sits on
    let camera_decoupled = parent
        .and_then(|parent| world.objects.get(parent))
        .is_some_and(|o| o.update_flags & FLAGS_CAMERA_DECOUPLED != 0);
    // LLAgentCamera::getAvatarRootPosition, computed without ever adding
    // hover when disabled. Camera updates run before the pose cache, so a
    // cached rendered root minus the current hover would jump for one frame.
    let shape = world.avatar_shape_dz.get(&id).copied().unwrap_or(0.0);
    let hover = if s.hover_affects_camera { world.appearance_hover(&id) } else { 0.0 };
    let axis = if seat.is_some() { rotation * Vec3::Z } else { Vec3::Z };
    let position = position + world.water_visual_shift(&id);
    let root = position + axis * (shape + hover);
    AvatarFrame {
        root,
        position,
        follow_root: root,
        rotation: seat.map(|_| rotation),
        render_root: position + axis * (shape + world.appearance_hover(&id)),
        render_rotation: rotation,
        seat,
        seat_id: parent
            .filter(|_| seat.is_some())
            .and_then(|p| world.objects.get(p))
            .map(|o| o.full_id),
        camera_decoupled,
    }
}

/// Where object `id` is and how it is turned (render space), unless it
/// is a HUD.
pub fn focus_object_geom(world: &World, id: &Uuid, now: Instant) -> Option<FocusObject> {
    focus_geometry(world, id, now, false)
}

fn focus_geometry(world: &World, id: &Uuid, now: Instant, rendered_avatar: bool) -> Option<FocusObject> {
    let idx = world.objects.index_of_uuid(id)?;
    let o = world.objects.get(idx)?;
    // Remote VR framing targets the visible avatar, including shape and
    // hover offsets. Other camera callers use the unshifted object root.
    let (position, rotation, hud) = if rendered_avatar && o.is_avatar() {
        Scene::object_transform(world, idx, now, 0)?
    } else {
        Scene::object_transform_unshifted(world, idx, now)?
    };
    if hud {
        return None;
    }
    Some(FocusObject {
        position,
        rotation,
        scale: o.scale,
        avatar: o.is_avatar(),
        mesh: o.volume.is_mesh(),
        picked_attachment: None,
    })
}

/// The camera distance that frames a selection whose box diagonal is
/// `extent` (handle_look_at_selection: PADDING_FACTOR 1.75 over the wider
/// angle of view, at least 0.1 radian).
pub fn selection_distance(extent: f32, fov: f32, aspect: f32) -> f32 {
    const PADDING_FACTOR: f32 = 1.75;
    let angle = if aspect > 1.0 { fov * aspect } else { fov }.max(0.1);
    extent * PADDING_FACTOR / angle.atan()
}

/// LLPanelPrimMediaControls' zoom_medium_padding.
const MEDIA_ZOOM_PADDING: f32 = 1.1;

/// The camera position of a media zoom (LLViewerMediaFocus::setCameraZoom
/// and getBBoxAspectRatio, indra/newview/llviewermediafocus.cpp, originally
/// LGPL 2.1). The prim's box is seen along `normal` (unit, world): its
/// largest local component is the depth, the other two sides are the face's
/// rectangle, the one nearest the vertical its height; the distance frames
/// the side that matches the screen's short side, plus half the depth.
pub fn media_zoom_eye(center: Vec3, rotation: Quat, size: Vec3, normal: Vec3, fov: f32, aspect: f32, camera: Vec3) -> Vec3 {
    let inv = rotation.inverse();
    let local = (inv * normal).abs();
    let up = inv * Vec3::Z;
    let (a, b, depth) = if local.x > local.y && local.x > local.z {
        (Vec3::new(0.0, size.y, 0.0), Vec3::new(0.0, 0.0, size.z), size.x)
    } else if local.x <= local.y && local.y > local.z {
        (Vec3::new(size.x, 0.0, 0.0), Vec3::new(0.0, 0.0, size.z), size.y)
    } else {
        (Vec3::new(size.x, 0.0, 0.0), Vec3::new(0.0, size.y, 0.0), size.z)
    };
    let (height, width) = if a.dot(up).abs() > b.dot(up).abs() {
        (a.length(), b.length())
    } else {
        (b.length(), a.length())
    };
    let ratio = width / height.max(1e-4);
    let invert = (aspect > 1.0 && ratio > aspect) || (aspect < 1.0 && ratio < aspect);
    let mut distance = if aspect < 1.0 || invert {
        let angle = (fov * aspect).max(0.1);
        width * 0.5 * MEDIA_ZOOM_PADDING / (angle * 0.5).tan()
    } else {
        let angle = fov.max(0.1);
        height * 0.5 * MEDIA_ZOOM_PADDING / (angle * 0.5).tan()
    };
    distance += depth * 0.5;
    let mut eye = center + normal * distance;
    if normal.z.abs() > 0.9999 {
        // looking straight down or up: a smidge towards the current camera
        // so that it does not flip around
        let delta = camera - eye;
        eye += delta * 0.01;
    }
    eye
}

/// The camera settings the frames run with (posing may switch "Follow body
/// part" off), and that joint's movement from its rest as last posed
/// (`joint_offset`): what a point picked on our drawn body already holds,
/// for the camera to take back out of it. Taken with the frames' own
/// settings, or a click while posing would take out a movement no frame
/// adds back (#5780).
pub fn own_follow_joint(
    settings: &CameraSettings,
    posing: bool,
    joint_offset: impl FnOnce(CameraFollowJoint) -> Option<Vec3>,
) -> (CameraSettings, Option<Vec3>) {
    let s = settings.while_posing(posing);
    let joint = s.third_person_follow_joint.and_then(joint_offset);
    (s, joint)
}

/// The alt-camera focus object of a clicked object: an attachment focuses
/// its avatar (LLAgentCamera::setFocusGlobal); HUDs are not focusable.
pub fn pick_focus_object(world: &World, idx: usize, now: Instant) -> Option<(Uuid, FocusObject)> {
    let mut focus = idx;
    let mut root = idx;
    for _ in 0..16 {
        let o = world.objects.get(root)?;
        if o.parent_id == 0 {
            break;
        }
        let parent = world.objects.parent_of(o)?;
        if world.objects.get(parent)?.is_avatar() {
            if o.state != 0 && !o.is_avatar() {
                focus = parent;
            }
            break;
        }
        root = parent;
    }
    let id = world.objects.get(focus)?.full_id;
    let mut geom = focus_object_geom(world, &id, now)?;
    if focus != idx {
        geom.picked_attachment = Some(world.objects.get(idx)?.full_id);
    }
    Some((id, geom))
}

/// A frame's camera position further than this from its view's eye is a
/// world drawn from another moment's camera. The view's own translation is
/// rounded to single precision: about 0.04 mm near the ground, up to 0.4 mm
/// at 4000 m.
pub const VIEW_EYE_GAP_MAX: f32 = 0.001;

/// How far `position` is from the point `view` looks from, in metres.
///
/// The renderer places objects relative to the frame's camera position and
/// turns them with the rotation of its view alone (`eye_view_proj`,
/// aurora-render/src/renderer.rs): both must describe the same state of the
/// camera. A gap is a world drawn from where the camera was at another
/// moment, one camera step behind its own view (#3645). Not finite when an
/// input is not.
pub fn view_eye_gap(view: Mat4, position: Vec3) -> f32 {
    // a view sends its own eye to the origin (in double precision: the
    // products of region coordinates would add their own rounding)
    view.as_dmat4().transform_point3(position.as_dvec3()).length() as f32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn free_zoom_slider_is_logarithmic_and_round_trips() {
        let (min, max) = (OBJECT_MIN_ZOOM, MAX_CAMERA_DISTANCE_FROM_OBJECT);
        assert_eq!(free_zoom_distance(0.0, min, max), min);
        assert!((free_zoom_distance(1.0, min, max) - max).abs() < 1e-2);
        // a hundredth of the slider near the avatar moves centimetres, not
        // the ~5 m of a linear scale (#1870)
        assert!(free_zoom_distance(0.31, min, max) - free_zoom_distance(0.30, min, max) < 0.1);
        for d in [0.05, 1.0, 10.0, 100.0, 400.0] {
            let back = free_zoom_distance(free_zoom_fraction(d, min, max), min, max);
            assert!((back - d).abs() / d < 1e-3, "{d} came back as {back}");
        }
        assert_eq!(free_zoom_fraction(0.0, min, max), 0.0);
        assert_eq!(free_zoom_fraction(1e6, min, max), 1.0);
        assert_eq!(free_zoom_fraction(5.0, 1.0, 1.0), 0.0);
    }

    #[test]
    fn view_eye_gap_is_the_distance_between_a_position_and_the_views_eye() {
        // a skybox in a region corner: coarse single precision
        let mut camera = Camera {
            position: Vec3::new(250.3, 4.7, 4000.2),
            target: Vec3::new(248.0, 9.0, 3999.1),
            ..Default::default()
        };
        assert!(view_eye_gap(camera.view(), camera.position) < VIEW_EYE_GAP_MAX);
        // the camera orbits: the position read before the move is a step behind
        let before = camera.position;
        camera.position += Vec3::new(0.2, -0.1, 0.05);
        let step = before.distance(camera.position);
        let gap = view_eye_gap(camera.view(), before);
        assert!((gap - step).abs() < VIEW_EYE_GAP_MAX, "{gap} for a step of {step}");
        assert!(gap > VIEW_EYE_GAP_MAX);
        assert!(view_eye_gap(camera.view(), camera.position) < VIEW_EYE_GAP_MAX);
        // a broken input never reads as "in place"
        assert!(!view_eye_gap(camera.view(), Vec3::splat(f32::NAN)).is_finite());
        assert!(!view_eye_gap(Mat4::from_scale(Vec3::splat(f32::NAN)), before).is_finite());
    }

    #[test]
    fn media_zoom_frames_the_face_height_along_its_normal() {
        // a 0.1 × 3.6 × 2.25 m screen facing -X, a 16:9 view, 60° vertically
        let fov = 60f32.to_radians();
        let (center, size) = (Vec3::new(10.0, 20.0, 2.0), Vec3::new(0.1, 3.6, 2.25));
        let eye = media_zoom_eye(center, Quat::IDENTITY, size, -Vec3::X, fov, 16.0 / 9.0, Vec3::ZERO);
        let expected = 2.25 * 0.5 * MEDIA_ZOOM_PADDING / (fov * 0.5).tan() + 0.05;
        assert!((eye - (center - Vec3::X * expected)).length() < 1e-4, "{eye}");
        // a tall narrow screen: its width decides, with the screen's width angle
        let size = Vec3::new(0.1, 1.0, 4.0);
        let eye = media_zoom_eye(center, Quat::IDENTITY, size, -Vec3::X, fov, 0.5, Vec3::ZERO);
        let expected = 0.5 * MEDIA_ZOOM_PADDING / (fov * 0.5 * 0.5).tan() + 0.05;
        assert!((center.distance(eye) - expected).abs() < 1e-4);
        // the prim turned 90° about Z: its local Y faces the normal now
        let rot = Quat::from_rotation_z(std::f32::consts::FRAC_PI_2);
        let eye = media_zoom_eye(center, rot, Vec3::new(3.6, 0.1, 2.25), -Vec3::X, fov, 16.0 / 9.0, Vec3::ZERO);
        let expected = 2.25 * 0.5 * MEDIA_ZOOM_PADDING / (fov * 0.5).tan() + 0.05;
        assert!((center.distance(eye) - expected).abs() < 1e-3);
    }

    #[test]
    fn third_person_joint_intensity_scales_and_caps_translation() {
        assert_eq!(follow_joint_intensity_scale(0), 0.0);
        assert_eq!(follow_joint_intensity_scale(50), 0.5);
        assert_eq!(follow_joint_intensity_scale(100), 1.0);
        assert_eq!(follow_joint_intensity_scale(200), 2.0);
        assert_eq!(follow_joint_intensity_scale(500), 5.0);
        assert_eq!(follow_joint_intensity_scale(u16::MAX), 5.0);
    }

    #[test]
    fn follow_joint_choices_exist_in_the_avatar_rig() {
        let rig = crate::scene::avatar::AvatarLibrary::load().rig;
        for joint in CameraFollowJoint::ALL {
            assert!(rig.names.contains_key(joint.rig_name()), "missing {}", joint.rig_name());
        }
    }

    #[test]
    fn joystick_avatar_camera_pan_is_temporary_and_returns_to_configured_height() {
        let settings = CameraSettings {
            track_focus_object: false,
            camera_offset: [-3.0, 0.0, 1.7],
            focus_offset: [1.0, 0.0, 1.2],
            ..Default::default()
        };
        let mut world = world_at(Vec3::new(128.0, 128.0, 25.0));
        for event in crate::demo::events() {
            world.apply(event);
        }
        let mut camera = Camera::default();
        settle(&mut camera, &mut world, &settings);
        let initial = (camera.position, camera.target);
        camera.gamepad_pan_vertical(-0.7, &mut world.agent, &settings);
        settle(&mut camera, &mut world, &settings);
        assert!((camera.position.z - initial.0.z + 0.7).abs() < 0.01);
        assert!((camera.target.z - initial.1.z + 0.7).abs() < 0.01);
        camera.joystick_orbit_yaw(0.8, 0.1, &mut world.agent);
        settle(&mut camera, &mut world, &settings);
        let own_target = initial.1;
        let id = crate::ui::people::nearby(&world)
            .into_iter()
            .find(|row| focus_object_geom(&world, &row.0, Instant::now()).is_some_and(|g| g.avatar))
            .expect("demo residents")
            .0;
        let index = world.objects.index_of_uuid(&id).expect("loaded avatar");
        let avatar = pick_focus_object(&world, index, Instant::now()).expect("focus geometry");
        let head = avatar.1.position + Vec3::Z * 0.9;
        camera.zoom_avatar(avatar, &mut world.agent, &settings);
        camera.gamepad_follow_head(head, &mut world.agent, &settings);
        settle(&mut camera, &mut world, &settings);
        assert!(camera.target.abs_diff_eq(head, 0.01));
        assert_eq!(camera.gamepad_avatar_target(), Some(id));
        camera.gamepad_pan_vertical(-0.3, &mut world.agent, &settings);
        let step = Vec3::new(2.0, 1.0, 0.0);
        world.objects.get_mut(index).expect("avatar").position += step;
        settle(&mut camera, &mut world, &settings);
        let panned = head + step - Vec3::Z * 0.3;
        assert!(
            camera.target.abs_diff_eq(panned, 0.01),
            "follows the selected avatar even with ordinary object tracking off"
        );
        let eye = camera.position;
        camera.joystick_pitch(0.5, 0.1, true);
        camera.joystick_orbit_yaw(0.5, 0.1, &mut world.agent);
        settle(&mut camera, &mut world, &settings);
        assert!(camera.position.distance(eye) > 0.05);
        assert!(camera.target.abs_diff_eq(panned, 0.01), "both stick axes orbit the panned focus");
        let avatar = pick_focus_object(&world, index, Instant::now()).expect("moved avatar");
        camera.zoom_avatar(avatar, &mut world.agent, &settings);
        camera.gamepad_follow_head(head + step, &mut world.agent, &settings);
        settle(&mut camera, &mut world, &settings);
        assert!(
            camera.target.abs_diff_eq(head + step, 0.01),
            "switching back starts at the head, not its previous pan"
        );
        camera.reset_view(&mut world.agent, &settings, true, false, false, true);
        settle(&mut camera, &mut world, &settings);
        assert_eq!(camera.gamepad_avatar_target(), None);
        assert!(
            (camera.target.z - own_target.z).abs() < 0.01,
            "movement return restores the configured player camera height"
        );
    }

    #[test]
    fn joystick_first_person_zoom_survives_motion_until_movement_input() {
        let settings = CameraSettings::default();
        let mut world = world_at(Vec3::new(128.0, 128.0, 25.0));
        let mut camera = Camera::default();
        settle(&mut camera, &mut world, &settings);
        camera.change_to_mouselook(&mut world.agent, &settings, false);
        settle(&mut camera, &mut world, &settings);
        let normal = camera.fov_y;
        camera.gamepad_mouselook_zoom(0.8, 0.2, &settings, 16.0 / 9.0);
        settle(&mut camera, &mut world, &settings);
        let zoomed = camera.fov_y;
        assert!(zoomed < normal);
        world.agent.yaw += 0.5;
        world.agent.pitch += 0.2;
        settle(&mut camera, &mut world, &settings);
        assert!((camera.fov_y - zoomed).abs() < 1e-4, "looking keeps the zoom");
        world.agent.position.x += 0.1;
        settle(&mut camera, &mut world, &settings);
        assert!((camera.fov_y - zoomed).abs() < 1e-4, "passive motion keeps the zoom");
        camera.reset_gamepad_mouselook_zoom();
        settle(&mut camera, &mut world, &settings);
        assert!((camera.fov_y - normal).abs() < 1e-5, "movement input restores the normal lens");
        assert!(camera.mouselook());
        assert_eq!(settings.mouselook_zoom_fov, None, "no saved mouse zoom is changed");
    }

    #[test]
    fn joystick_first_person_zoom_resets_before_flycam_copies_the_lens() {
        let settings = CameraSettings::default();
        for pressure in [-1.0, 1.0] {
            let mut world = world_at(Vec3::new(128.0, 128.0, 25.0));
            let mut camera = Camera::default();
            settle(&mut camera, &mut world, &settings);
            camera.change_to_mouselook(&mut world.agent, &settings, false);
            camera.gamepad_mouselook_zoom(pressure, 0.2, &settings, 16.0 / 9.0);
            settle(&mut camera, &mut world, &settings);
            assert!((camera.fov_y - settings.fov).abs() > 0.01);
            // Match the view-mode button: clear the transient lens and change
            // mode without a camera update between these operations.
            camera.reset_gamepad_mouselook_zoom();
            camera.change_to_default(&mut world.agent, &settings);
            camera.start_flycam(&settings, true);
            assert_eq!(camera.flycam.as_ref().expect("flight").fov, settings.fov);
            settle(&mut camera, &mut world, &settings);
            assert!((camera.fov_y - settings.fov).abs() < 1e-5);
            camera.change_to_mouselook(&mut world.agent, &settings, false);
            settle(&mut camera, &mut world, &settings);
            assert!((camera.fov_y - settings.fov).abs() < 1e-5, "returning does not revive the old lens");
        }
    }

    #[test]
    fn joystick_zoom_stays_third_person_but_mouse_wheel_still_enters_mouselook() {
        for disable_constraints in [false, true] {
            let mut settings = CameraSettings {
                disable_constraints,
                ..Default::default()
            };
            let mut world = world_at(Vec3::new(128.0, 128.0, 25.0));
            let mut camera = Camera::default();
            settle(&mut camera, &mut world, &settings);
            for _ in 0..80 {
                camera.gamepad_zoom(1.0, 0.2, &mut world.agent, &settings);
                settle(&mut camera, &mut world, &settings);
                assert!(camera.third_person());
            }
            assert!(camera.zoom_fraction >= MIN_ZOOM_FRACTION);
            camera.scroll(-8.0, false, false, &mut world.agent, &mut settings);
            assert!(camera.mouselook(), "mouse wheel retains its close-range mode switch");
        }
    }

    #[test]
    fn joystick_player_pan_eases_into_its_new_pivot_without_restarting_while_held() {
        let settings = CameraSettings {
            focus_offset: [1.7, 0.0, 0.8],
            zoom_time: 0.3,
            ..Default::default()
        };
        let mut world = world_at(Vec3::new(128.0, 128.0, 25.0));
        let mut camera = Camera::default();
        settle(&mut camera, &mut world, &settings);
        let start = camera.target;
        let eye = camera.position;
        camera.gamepad_pan_vertical(-0.01, &mut world.agent, &settings);
        let destination = camera.focus_target;
        let transition = camera.anim.expect("existing camera transition");
        assert!(transition.start_focus.abs_diff_eq(start, 1e-5));
        assert_eq!(transition.duration, settings.zoom_time);
        camera.update(&mut world, &settings, &frame(1.0 / 120.0));
        assert!(camera.target.distance(start) > 0.0);
        assert!(
            camera.target.distance(start) < destination.distance(start) * 0.1,
            "the first frame eases instead of snapping"
        );
        assert!(camera.position.truncate().abs_diff_eq(eye.truncate(), 1e-4));
        for _ in 0..60 {
            camera.gamepad_pan_vertical(-0.005, &mut world.agent, &settings);
            camera.update(&mut world, &settings, &frame(1.0 / 120.0));
        }
        assert!(camera.anim.is_none(), "holding pan must not restart the transition");
        assert!(camera.target.truncate().abs_diff_eq(world.agent.position.truncate(), 1e-4));
        let before = camera.target;
        world.agent.position += Vec3::new(0.5, 0.25, 0.1);
        settle(&mut camera, &mut world, &settings);
        assert!(
            camera.target.abs_diff_eq(before + Vec3::new(0.5, 0.25, 0.1), 1e-4),
            "the eased pivot still tracks the player"
        );
    }

    #[test]
    fn joystick_panned_player_keeps_following_without_losing_its_vertical_offset() {
        for loaded in [false, true] {
            let settings = CameraSettings {
                track_focus_object: false,
                ..Default::default()
            };
            let mut world = world_at(Vec3::new(128.0, 128.0, 25.0));
            let own_index = if loaded {
                for event in crate::demo::events() {
                    world.apply(event);
                }
                let id = crate::ui::people::nearby(&world)
                    .into_iter()
                    .find(|row| focus_object_geom(&world, &row.0, Instant::now()).is_some_and(|g| g.avatar))
                    .expect("demo avatar")
                    .0;
                world.agent_id = id;
                let index = world.objects.index_of_uuid(&id).expect("own object");
                world.agent.position = world.objects.get(index).expect("avatar").position;
                Some(index)
            } else {
                None
            };
            let mut camera = Camera::default();
            settle(&mut camera, &mut world, &settings);
            camera.gamepad_pan_vertical(-0.35, &mut world.agent, &settings);
            settle(&mut camera, &mut world, &settings);
            let (focus, eye) = (camera.target, camera.position);
            let movement = Vec3::new(2.0, -1.0, 0.4);
            world.agent.position += movement;
            world.agent.yaw += 0.8;
            if let Some(index) = own_index {
                world.objects.get_mut(index).expect("avatar").position += movement;
            }
            settle(&mut camera, &mut world, &settings);
            assert!(
                camera.target.abs_diff_eq(focus + movement, 1e-4),
                "panned focus follows, loaded={loaded}"
            );
            assert!(camera.position.abs_diff_eq(eye + movement, 1e-4), "eye follows, loaded={loaded}");
            camera.gamepad_pan_vertical(0.2, &mut world.agent, &settings);
            settle(&mut camera, &mut world, &settings);
            let movement = Vec3::new(-0.5, 1.5, 0.2);
            world.agent.position += movement;
            if let Some(index) = own_index {
                world.objects.get_mut(index).expect("avatar").position += movement;
            }
            let previous = camera.target;
            settle(&mut camera, &mut world, &settings);
            assert!(
                camera.target.abs_diff_eq(previous + movement, 1e-4),
                "a second pan updates the tracked offset"
            );
            camera.reset_view(&mut world.agent, &settings, true, false, false, true);
            settle(&mut camera, &mut world, &settings);
            assert!(!camera.focus_on_avatar);
            assert_eq!(
                camera.gamepad_avatar_target(),
                Some(world.agent_id),
                "movement retains the pan point"
            );
            camera.handle_reset_view(&mut world.agent, &settings);
            settle(&mut camera, &mut world, &settings);
            assert_eq!(camera.avatar_pan_offset, Vec3::ZERO);
            assert_eq!(camera.gamepad_avatar_target(), None);
        }
    }

    #[test]
    fn joystick_panned_player_orbits_its_center_at_the_same_close_range_front_and_back() {
        let settings = CameraSettings {
            focus_offset: [1.7, 0.0, 0.8],
            ..Default::default()
        };
        let mut world = world_at(Vec3::new(128.0, 128.0, 25.0));
        let mut camera = Camera::default();
        settle(&mut camera, &mut world, &settings);
        let eye = camera.position;
        camera.gamepad_pan_vertical(-0.3, &mut world.agent, &settings);
        settle(&mut camera, &mut world, &settings);
        assert!(camera.target.truncate().abs_diff_eq(world.agent.position.truncate(), 1e-4));
        assert!(
            camera.position.truncate().abs_diff_eq(eye.truncate(), 1e-4),
            "pan does not shift the eye sideways"
        );
        let pivot = camera.target;
        for _ in 0..60 {
            camera.gamepad_zoom(1.0, 0.2, &mut world.agent, &settings);
            settle(&mut camera, &mut world, &settings);
        }
        let near = camera.position.distance(pivot);
        camera.joystick_orbit_yaw(PI / 0.2, 0.2, &mut world.agent);
        settle(&mut camera, &mut world, &settings);
        assert!(camera.target.abs_diff_eq(pivot, 1e-4));
        assert!(
            (camera.position.distance(pivot) - near).abs() < 1e-4,
            "half-orbit retains close range"
        );
        camera.gamepad_zoom(-1.0, 0.2, &mut world.agent, &settings);
        settle(&mut camera, &mut world, &settings);
        assert!(
            camera.position.distance(pivot) > near,
            "near={near} after={} pivot={pivot:?} eye={:?} offset={:?} on_avatar={} mode={:?}",
            camera.position.distance(pivot),
            camera.position,
            camera.focus_offset_target,
            camera.focus_on_avatar,
            camera.mode
        );
        for _ in 0..10 {
            camera.gamepad_zoom(1.0, 0.2, &mut world.agent, &settings);
            settle(&mut camera, &mut world, &settings);
        }
        assert!(
            (camera.position.distance(pivot) - near).abs() < 1e-4,
            "front view can zoom back to the same distance"
        );
        assert!(camera.third_person());
    }

    #[test]
    fn joystick_avatar_camera_zoom_scales_with_trigger_pressure() {
        let settings = CameraSettings::default();
        let mut world = world_at(Vec3::new(128.0, 128.0, 25.0));
        let mut camera = Camera::default();
        settle(&mut camera, &mut world, &settings);
        let initial = camera.zoom_fraction;
        let mut light = camera.clone();
        light.gamepad_zoom(0.25, 0.05, &mut world.agent, &settings);
        camera.gamepad_zoom(1.0, 0.05, &mut world.agent, &settings);
        assert!((initial - camera.zoom_fraction - 4.0 * (initial - light.zoom_fraction)).abs() < 1e-5);
        let before = camera.zoom_fraction;
        camera.gamepad_zoom(-1.0, 0.05, &mut world.agent, &settings);
        assert!(camera.zoom_fraction > before);
        let stopped = camera.zoom_fraction;
        camera.gamepad_zoom(0.0, 0.1, &mut world.agent, &settings);
        assert_eq!(camera.zoom_fraction, stopped, "release stops zooming");
    }

    #[test]
    fn a_photo_frames_exactly_the_clear_part_of_the_window() {
        let cam = Camera::default();
        let window = 16.0 / 9.0;
        // (x, y) of a clip-space corner: the half-extent of the view
        let half = |m: Mat4| (1.0 / m.x_axis.x, 1.0 / m.y_axis.y);
        let (wx, wy) = half(cam.proj(window));
        // narrower: the same height, the middle of the width
        let (px, py) = half(cam.photo_proj(4.0 / 5.0, window));
        assert!((py - wy).abs() < 1e-5 && px < wx);
        // wider: the same width, the middle of the height
        let (px, py) = half(cam.photo_proj(3.0, window));
        assert!((px - wx).abs() < 1e-4 && py < wy);
        // the window's own proportions: its projection
        assert!(cam.photo_proj(window, window).abs_diff_eq(cam.proj(window), 1e-6));
    }
    #[test]
    fn a_fixed_view_holds_one_eye_and_releasing_it_brings_the_camera_back() {
        let mut world = world_at(Vec3::new(128.0, 128.0, 25.0));
        let settings = CameraSettings::default();
        let mut camera = Camera::default();
        settle(&mut camera, &mut world, &settings);
        let real = camera.position;
        let eye = real + Vec3::new(0.0, 0.0, 3.0);
        camera.fixed_view = Some(FixedView {
            eye,
            forward: Vec3::X,
            up: Vec3::Z,
            fov_y: 1.0,
        });
        for _ in 0..60 {
            camera.update(&mut world, &settings, &frame(1.0 / 60.0));
            assert!(camera.position.abs_diff_eq(eye, 1e-5), "every face is seen from the same eye");
            assert!(camera.target.abs_diff_eq(eye + Vec3::X, 1e-5));
        }
        camera.release_fixed_view();
        assert!(camera.fixed_view.is_none());
        assert!(camera.position.abs_diff_eq(real, 1e-5), "the real place is back, without drift");
        // released twice: nothing moves
        camera.release_fixed_view();
        assert!(camera.position.abs_diff_eq(real, 1e-5));
    }

    /// The user's tilt survives a 360° capture: the faces ignore it, and
    /// nothing else gives it back afterwards.
    #[test]
    fn a_fixed_view_keeps_the_roll() {
        let mut world = world_at(Vec3::new(128.0, 128.0, 25.0));
        let settings = CameraSettings::default();
        let mut camera = Camera::default();
        settle(&mut camera, &mut world, &settings);
        camera.roll = 0.2;
        let eye = camera.position;
        camera.fixed_view = Some(FixedView {
            eye,
            forward: Vec3::X,
            up: Vec3::Z,
            fov_y: 1.0,
        });
        camera.update(&mut world, &settings, &frame(1.0 / 60.0));
        assert!(camera.view_up().abs_diff_eq(Vec3::Z, 1e-6), "the face ignores the roll");
        camera.release_fixed_view();
        assert_eq!(camera.roll, 0.2);
    }

    /// A border crossing during a 360° capture: the faces still to draw and
    /// the place given back move with the rest of the camera.
    #[test]
    fn a_fixed_view_moves_with_a_border_crossing() {
        let mut world = world_at(Vec3::new(128.0, 128.0, 25.0));
        let settings = CameraSettings::default();
        let mut camera = Camera::default();
        settle(&mut camera, &mut world, &settings);
        let real = camera.position;
        let eye = real + Vec3::new(0.0, 0.0, 3.0);
        camera.fixed_view = Some(FixedView {
            eye,
            forward: Vec3::X,
            up: Vec3::Z,
            fov_y: 1.0,
        });
        camera.update(&mut world, &settings, &frame(1.0 / 60.0));
        let delta = Vec3::new(-256.0, 0.0, 0.0);
        camera.shift(delta);
        assert!(camera.fixed_view.is_some_and(|f| f.eye.abs_diff_eq(eye + delta, 1e-5)));
        camera.release_fixed_view();
        assert!(camera.position.abs_diff_eq(real + delta, 1e-4));
    }

    use crate::scene::avatar::AvatarLibrary;

    fn hover_world(seated: bool) -> World {
        let mut world = world_at(Vec3::new(128.0, 128.0, 25.0));
        world.agent_id = crate::demo::DEMO_AGENT;
        for event in crate::demo::sit_events(700) {
            if let aurora_net::NetEvent::ObjectUpdates { handle, .. } = &event {
                world.main_region = Some(*handle);
            }
            world.apply(event);
        }
        world.apply(aurora_net::NetEvent::Capabilities {
            handle: world.main_region.unwrap(),
            caps: std::sync::Arc::new(Default::default()),
        });
        let region = world.regions.get_mut(&world.main_region.unwrap()).unwrap();
        region.avatar_hover_height = true;
        std::sync::Arc::make_mut(&mut region.caps).insert("AgentPreferences".into(), String::new());
        if seated {
            for frame in [250, 300] {
                for event in crate::demo::sit_events(frame) {
                    world.apply(event);
                }
            }
            let idx = world.objects.index_of_uuid(&world.agent_id).unwrap();
            let parent = world.objects.parent_of(world.objects.get(idx).unwrap()).unwrap();
            world.objects.get_mut(parent).unwrap().rotation = Quat::from_rotation_y(0.7) * Quat::from_rotation_z(1.2);
        }
        world
    }

    #[test]
    fn surface_float_camera_tracks_the_visual_body_even_with_hover_disabled() {
        let mut world = hover_world(false);
        world.movement_complete = true;
        let now = Instant::now();
        let settings = CameraSettings::default();
        let before = avatar_frame(&world, &settings, now);
        for i in 0..60 {
            world.water_float.update(1, world.agent.position, i as f32 / 60.0, 0.2, false);
        }
        let after = avatar_frame(&world, &settings, now);
        let shift = Vec3::Z * world.water_float.offset();
        assert!(after.root.abs_diff_eq(before.root + shift, 1e-5));
        assert!(after.position.abs_diff_eq(before.position + shift, 1e-5));
        assert!(after.follow_root.abs_diff_eq(before.follow_root + shift, 1e-5));
    }

    #[test]
    fn hover_changes_leave_the_disabled_camera_still_before_pose_updates() {
        for seated in [false, true] {
            for mode in ["third", "follow", "mouselook", "alt-self"] {
                let settings = CameraSettings::default();
                let setup = || {
                    let mut world = hover_world(seated);
                    let id = world.agent_id;
                    world.avatar_shape_dz.insert(id, 0.17);
                    let mut camera = Camera::default();
                    settle(&mut camera, &mut world, &settings);
                    match mode {
                        "follow" => {
                            world.apply(aurora_net::NetEvent::SetFollowCam {
                                handle: world.main_region.unwrap(),
                                object: Uuid::from_u128(123),
                                properties: vec![(12, 1.0), (7, 6.0)],
                            });
                        }
                        "mouselook" => camera.toggle_mouselook(&mut world.agent, &settings),
                        "alt-self" => {
                            let geom = focus_object_geom(&world, &id, Instant::now()).unwrap();
                            camera.alt_focus(
                                geom.position,
                                Some((id, geom)),
                                (camera.position, camera.forward()),
                                &mut world.agent,
                                &settings,
                            );
                        }
                        _ => {}
                    }
                    settle(&mut camera, &mut world, &settings);
                    (world, camera)
                };
                let (mut world, mut camera) = setup();
                let (mut control_world, mut control_camera) = setup();
                let dt = [1.0 / 144.0, 1.0 / 60.0, 1.0 / 30.0];
                // App updates the camera before poses. Keep the shape cache
                // untouched while dragging; compare against an identical
                // camera without hover edits at the same variable frame times.
                for i in 0..180 {
                    let height = if i < 120 { (i as f32 * 0.2).sin() * 3.0 } else { 0.0 };
                    world.hover_height.preview(height);
                    let input = frame(dt[i % dt.len()]);
                    camera.update(&mut world, &settings, &input);
                    control_camera.update(&mut control_world, &settings, &input);
                    assert_eq!(
                        (camera.position, camera.target, camera.view(), camera.fov_y),
                        (
                            control_camera.position,
                            control_camera.target,
                            control_camera.view(),
                            control_camera.fov_y
                        ),
                        "seated {seated}, {mode}, frame {i}, hover {height}"
                    );
                }
            }
        }
    }

    #[test]
    fn hover_camera_toggle_changes_the_camera_root_without_changing_agent_position() {
        for seated in [false, true] {
            let mut world = hover_world(seated);
            let now = Instant::now();
            let mut settings = CameraSettings::default();
            let baseline = avatar_frame(&world, &settings, now);
            let agent = world.agent.position;
            let axis = baseline.rotation.map_or(Vec3::Z, |r| r * Vec3::Z);
            for height in [-3.0, -0.25, 0.4, 3.0, 0.0] {
                world.hover_height.preview(height);
                let fixed = avatar_frame(&world, &settings, now);
                assert_eq!(fixed.root, baseline.root);
                settings.hover_affects_camera = true;
                let following = avatar_frame(&world, &settings, now);
                assert!(following.root.abs_diff_eq(baseline.root + axis * height, 1e-5));
                assert_eq!(following.follow_root, following.root);
                assert_eq!(following.position, baseline.position);
                assert_eq!(world.agent.position, agent);
                settings.hover_affects_camera = false;
            }
        }
    }

    #[test]
    fn third_person_joint_tracking_moves_the_camera_and_focus_together() {
        let mut world = world_at(Vec3::new(128.0, 128.0, 25.0));
        let mut camera = Camera::default();
        let mut settings = CameraSettings {
            third_person_follow_joint: Some(CameraFollowJoint::Head),
            smoothing: 0.0,
            ..Default::default()
        };
        let mut input = frame(1.0 / 60.0);
        input.follow_joint_offset = Some(Vec3::ZERO);
        camera.update(&mut world, &settings, &input);
        let before_position = camera.position;
        let before_target = camera.target;
        let before_forward = camera.forward();

        input.follow_joint_offset = Some(Vec3::new(0.0, 0.0, 0.25));
        camera.update(&mut world, &settings, &input);
        assert!(camera.position.abs_diff_eq(before_position + Vec3::Z * 0.25, 1e-4));
        assert!(camera.target.abs_diff_eq(before_target + Vec3::Z * 0.25, 1e-4));
        assert!(camera.forward().abs_diff_eq(before_forward, 1e-5));

        settings.third_person_follow_joint = None;
        let tracked_position = camera.position;
        camera.update(&mut world, &settings, &input);
        assert!(
            camera.position.z < tracked_position.z,
            "disabling tracking returns to the standard anchor"
        );
    }

    #[test]
    fn third_person_joint_tracking_survives_controls_reframing() {
        let mut world = world_at(Vec3::new(128.0, 128.0, 25.0));
        world.agent_id = uuid::Uuid::from_u128(0x1015);
        let mut camera = Camera::default();
        let settings = CameraSettings {
            third_person_follow_joint: Some(CameraFollowJoint::Head),
            smoothing: 0.0,
            ..Default::default()
        };
        let mut input = frame(1.0 / 60.0);
        input.follow_joint_offset = Some(Vec3::ZERO);
        camera.update(&mut world, &settings, &input);

        // The Controls window uses these same keys. They unlock the view from
        // the avatar so a hand-placed shot can be panned and kept.
        camera.apply_keys(
            CameraKeys {
                pan_right: 1.0,
                ..Default::default()
            },
            true,
            &mut world.agent,
            &settings,
            input.dt,
        );
        assert!(camera.needs_animated_joint(&settings));

        let camera_before = camera.calc_camera_target(&world, &settings, &input);
        let focus_before = camera.calc_focus_target(&world, &settings, &input, camera_before);
        input.follow_joint_offset = Some(Vec3::new(0.0, 0.0, 0.25));
        let camera_after = camera.calc_camera_target(&world, &settings, &input);
        let focus_after = camera.calc_focus_target(&world, &settings, &input, camera_after);
        assert!(camera_after.abs_diff_eq(camera_before + Vec3::Z * 0.25, 1e-4));
        assert!(focus_after.abs_diff_eq(focus_before + Vec3::Z * 0.25, 1e-4));
        assert!((camera_after.distance(focus_after) - camera_before.distance(focus_before)).abs() < 1e-4);
    }

    #[test]
    fn third_person_joint_tracking_stops_on_a_point_picked_on_land() {
        let mut world = world_at(Vec3::new(128.0, 128.0, 25.0));
        world.agent_id = uuid::Uuid::from_u128(0x1015);
        let mut camera = Camera::default();
        let settings = CameraSettings {
            third_person_follow_joint: Some(CameraFollowJoint::Head),
            smoothing: 0.0,
            ..Default::default()
        };
        let mut input = frame(1.0 / 60.0);
        input.follow_joint_offset = Some(Vec3::ZERO);
        camera.update(&mut world, &settings, &input);
        assert!(camera.needs_animated_joint(&settings));

        // Alt+click on the ground 30 m away: the orbit centre is land.
        let ground = Vec3::new(158.0, 128.0, 20.0);
        let ray = (camera.position, (ground - camera.position).normalize());
        camera.alt_focus(ground, None, ray, &mut world.agent, &settings);
        assert!(
            !camera.needs_animated_joint(&settings),
            "a land focus must not shake with the avatar"
        );
        let camera_before = camera.calc_camera_target(&world, &settings, &input);
        let focus_before = camera.calc_focus_target(&world, &settings, &input, camera_before);
        input.follow_joint_offset = Some(Vec3::new(0.0, 0.0, 0.25));
        let camera_after = camera.calc_camera_target(&world, &settings, &input);
        let focus_after = camera.calc_focus_target(&world, &settings, &input, camera_after);
        assert!(camera_after.abs_diff_eq(camera_before, 1e-5));
        assert!(focus_after.abs_diff_eq(focus_before, 1e-5));

        // A pan from there is still a land shot.
        camera.apply_keys(
            CameraKeys {
                pan_right: 1.0,
                ..Default::default()
            },
            true,
            &mut world.agent,
            &settings,
            input.dt,
        );
        assert!(!camera.needs_animated_joint(&settings));
    }

    #[test]
    fn third_person_joint_tracking_follows_the_gamepad_shot_of_our_own_avatar() {
        // A gamepad pan or orbit of our own avatar (#2386) keeps it as the
        // focus object: like a pan from the Controls window, that reframes
        // the avatar shot, so the body-part camera keeps following. A
        // gamepad shot of another avatar does not.
        let settings = CameraSettings {
            third_person_follow_joint: Some(CameraFollowJoint::Head),
            smoothing: 0.0,
            ..Default::default()
        };
        let mut world = world_at(Vec3::new(128.0, 128.0, 25.0));
        for event in crate::demo::events() {
            world.apply(event);
        }
        let mut camera = Camera::default();
        let mut input = frame(1.0 / 60.0);
        input.follow_joint_offset = Some(Vec3::ZERO);
        for _ in 0..300 {
            camera.update(&mut world, &settings, &input);
        }
        camera.gamepad_pan_vertical(-0.5, &mut world.agent, &settings);
        for _ in 0..300 {
            camera.update(&mut world, &settings, &input);
        }
        assert!(camera.gamepad_pan_follows_player());
        assert!(camera.needs_animated_joint(&settings));
        let (position, target) = (camera.position, camera.target);
        input.follow_joint_offset = Some(Vec3::Z * 0.25);
        camera.update(&mut world, &settings, &input);
        assert!(camera.position.abs_diff_eq(position + Vec3::Z * 0.25, 1e-3));
        assert!(camera.target.abs_diff_eq(target + Vec3::Z * 0.25, 1e-3));

        let id = crate::ui::people::nearby(&world)
            .into_iter()
            .find(|row| focus_object_geom(&world, &row.0, Instant::now()).is_some_and(|g| g.avatar))
            .expect("demo residents")
            .0;
        let index = world.objects.index_of_uuid(&id).expect("loaded avatar");
        let avatar = pick_focus_object(&world, index, Instant::now()).expect("focus geometry");
        camera.zoom_avatar(avatar, &mut world.agent, &settings);
        camera.gamepad_follow_head(avatar.1.position + Vec3::Z * 0.9, &mut world.agent, &settings);
        assert_eq!(camera.gamepad_avatar_target(), Some(id));
        assert!(
            !camera.needs_animated_joint(&settings),
            "another avatar's shot does not follow our body"
        );
    }

    #[test]
    fn third_person_joint_tracking_is_off_in_a_vr_view() {
        let settings = CameraSettings {
            third_person_follow_joint: Some(CameraFollowJoint::Head),
            smoothing: 0.0,
            ..Default::default()
        };
        let mut world = world_at(Vec3::new(128.0, 128.0, 25.0));
        let mut camera = Camera::default();
        let mut input = frame(1.0 / 60.0);
        input.follow_joint_offset = Some(Vec3::ZERO);
        camera.update(&mut world, &settings, &input);
        assert!(camera.needs_animated_joint(&settings), "desktop third person follows");

        camera.enter_vr_mode(VrView::Avatar, &mut world.agent, &settings, 0.0);
        assert!(camera.third_person());
        assert!(!camera.needs_animated_joint(&settings), "the headset must not bob with the avatar");
        let camera_before = camera.calc_camera_target(&world, &settings, &input);
        let focus_before = camera.calc_focus_target(&world, &settings, &input, camera_before);
        input.follow_joint_offset = Some(Vec3::Z * 0.25);
        let camera_after = camera.calc_camera_target(&world, &settings, &input);
        let focus_after = camera.calc_focus_target(&world, &settings, &input, camera_after);
        assert!(camera_after.abs_diff_eq(camera_before, 1e-5));
        assert!(focus_after.abs_diff_eq(focus_before, 1e-5));
    }

    #[test]
    fn a_far_joint_offset_cannot_throw_the_camera_away() {
        // The grid report on #2307: a reference mismatch of -10.7 m at 285%
        // dropped the camera about 30 m. The applied movement is capped.
        let settings = CameraSettings {
            third_person_follow_joint: Some(CameraFollowJoint::Head),
            third_person_follow_intensity: 285,
            smoothing: 0.0,
            ..Default::default()
        };
        let mut world = world_at(Vec3::new(128.0, 128.0, 25.0));
        let mut camera = Camera::default();
        let mut input = frame(1.0 / 60.0);
        input.follow_joint_offset = Some(Vec3::ZERO);
        camera.update(&mut world, &settings, &input);
        input.follow_joint_offset = Some(Vec3::new(0.1, 0.4, -10.68));
        let delta = camera.third_person_joint_delta(&settings, input.follow_joint_offset);
        assert!(delta.length() <= FOLLOW_JOINT_MAX_OFFSET * 2.85 + 1e-4, "{delta}");
        input.follow_joint_offset = Some(Vec3::Z * 0.2);
        let small = camera.third_person_joint_delta(&settings, input.follow_joint_offset);
        assert!(small.abs_diff_eq(Vec3::Z * 0.2 * 2.85, 1e-4), "a real movement is not capped");
    }

    fn world_at(pos: Vec3) -> World {
        let mut w = World::new(std::sync::Arc::new(AvatarLibrary::load()));
        w.agent.position = pos;
        w
    }

    fn frame(dt: f32) -> FrameInput {
        FrameInput {
            dt,
            now: Instant::now(),
            steering: false,
            build_mode: false,
            edit_tracking: None,
            eye_offset: None,
            eye_midpoint: None,
            follow_joint_offset: None,
            head_offset: None,
            draw_distance: 128.0,
            region_width: REGION_WIDTH,
            aspect: 1.0,
        }
    }

    fn settle(cam: &mut Camera, w: &mut World, s: &CameraSettings) {
        for _ in 0..300 {
            cam.update(w, s, &frame(1.0 / 60.0));
        }
    }

    /// People > Zoom on someone the draw distance does not reach (#5412).
    /// From a sky platform the camera used to move toward their XY and stop
    /// on the sphere around the avatar, still high in the air. It should
    /// finish about 3 m from the ground point. A camera that is still
    /// following the avatar stays inside the draw distance.
    #[test]
    fn zoom_to_reaches_a_point_beyond_the_draw_distance() {
        let s = CameraSettings {
            disable_constraints: false,
            smoothing: 0.0,
            ..Default::default()
        };
        let avatar = Vec3::new(128.0, 128.0, 1187.5);
        let ground = Vec3::new(130.0, 130.0, 24.0);
        let mut w = world_at(avatar);
        let mut cam = Camera::default();
        let mut input = frame(1.0 / 60.0);
        input.draw_distance = 1024.0;
        for _ in 0..120 {
            cam.update(&mut w, &s, &input);
        }
        assert!(cam.focus_on_avatar);
        cam.zoom_fraction = 500.0;
        for _ in 0..120 {
            cam.update(&mut w, &s, &input);
        }
        let followed = cam.position.distance(avatar);
        assert!(
            followed <= 1024.0 + 1.0,
            "a following camera stays inside the draw distance, was {followed}"
        );
        assert!(followed > 900.0, "the draw distance clamp did not engage, was {followed}");

        cam.zoom_to(ground, None, &mut w.agent, &s);
        assert!(!cam.focus_on_avatar);
        for _ in 0..180 {
            cam.update(&mut w, &s, &input);
        }
        let away = cam.position.distance(ground);
        assert!(away < 8.0, "camera is {away:.1} m from the ground target, at {:?}", cam.position);
        assert!(cam.position.z < 80.0, "still above the target at {:?}", cam.position);
        assert!(
            cam.position.distance(avatar) > 1100.0,
            "pulled back toward the avatar at {:?}",
            cam.position
        );
    }

    /// Second half of People > Zoom on a resident beyond the draw distance
    /// with camera limits on: after `zoom_to` their map point, once they are
    /// drawn `zoom_avatar` takes over and the camera stays with them as they
    /// move (the awaited-zoom hand-off in `follow_awaited_zoom`).
    #[test]
    fn zoom_avatar_keeps_following_after_a_distant_zoom_to() {
        let s = CameraSettings {
            disable_constraints: false,
            smoothing: 0.0,
            ..Default::default()
        };
        let agent = Vec3::new(128.0, 128.0, 1187.5);
        let mut w = world_at(agent);
        w.agent_id = crate::demo::DEMO_AGENT;
        for ev in crate::demo::events() {
            w.apply(ev);
        }
        let mut cam = Camera::default();
        let mut input = frame(1.0 / 60.0);
        input.draw_distance = 128.0;
        for _ in 0..120 {
            cam.update(&mut w, &s, &input);
        }
        let idx = w
            .objects
            .iter()
            .find(|(_, o)| o.is_avatar() && o.parent_id == 0 && o.full_id != cam.own)
            .map(|(i, _)| i)
            .expect("the demo has standing residents");
        // Keep the demo standing height so ground constraints do not lift the
        // camera. Place the resident beyond the live avatar's draw distance:
        // demo::events() moves w.agent.position down to the ground, so a
        // check against the pre-demo `agent` height would not prove that.
        let standing_z = w.objects.get(idx).unwrap().position.z;
        let distant = Vec3::new(w.agent.position.x + input.draw_distance + 16.0, w.agent.position.y, standing_z);
        w.objects.get_mut(idx).unwrap().position = distant;
        assert!(
            w.agent.position.distance(distant) > input.draw_distance,
            "the resident must sit beyond the draw distance"
        );

        cam.zoom_to(distant, None, &mut w.agent, &s);
        assert!(!cam.focus_on_avatar);
        for _ in 0..180 {
            cam.update(&mut w, &s, &input);
        }
        assert!(
            cam.position.distance(distant) < 8.0,
            "zoom_to should reach the map point before the avatar is drawn"
        );

        let avatar = pick_focus_object(&w, idx, Instant::now()).expect("resident focus");
        cam.zoom_avatar(avatar, &mut w.agent, &s);
        settle(&mut cam, &mut w, &s);
        let g = focus_object_geom(&w, &avatar.0, Instant::now()).unwrap();
        let focus = g.position + Vec3::Z * AVATAR_ZOOM_FOCUS_Z;
        let eye = g.position + g.rotation * Vec3::new(AVATAR_ZOOM_DISTANCE, 0.0, AVATAR_ZOOM_EYE_Z);
        assert!(cam.target.distance(focus) < 0.01, "{} vs {focus}", cam.target);
        assert!(cam.position.distance(eye) < 0.05, "{} vs {eye}", cam.position);

        let step = Vec3::new(4.0, -3.0, 0.0);
        w.objects.get_mut(idx).unwrap().position += step;
        settle(&mut cam, &mut w, &s);
        assert!(cam.target.distance(focus + step) < 0.01, "{} vs {}", cam.target, focus + step);
        assert!(cam.position.distance(eye + step) < 0.05, "{} vs {}", cam.position, eye + step);
    }

    /// The mini-map follows the camera once it has left our avatar: locked
    /// on land or flying free, not while it turns around ourselves.
    #[test]
    fn the_camera_is_away_once_it_is_locked_elsewhere_or_flies() {
        let s = CameraSettings::default();
        let mut w = world_at(Vec3::new(128.0, 128.0, 25.0));
        w.agent_id = Uuid::from_u128(7);
        let mut cam = Camera::default();
        settle(&mut cam, &mut w, &s);
        assert!(!cam.away_from_avatar(), "the follow camera");
        cam.unlock_view(&mut w.agent, &s);
        assert!(!cam.focus_on_avatar() && !cam.away_from_avatar(), "alt-camera on ourselves");
        let ray = (cam.position, Vec3::X);
        cam.alt_focus(Vec3::new(180.0, 128.0, 22.0), None, ray, &mut w.agent, &s);
        assert!(cam.away_from_avatar(), "alt-camera on land");
        let mut cam = Camera::default();
        settle(&mut cam, &mut w, &s);
        cam.start_free(&mut w.agent, &s);
        assert!(cam.away_from_avatar(), "the photo window's free camera");
    }

    #[test]
    fn the_poser_framing_keeps_a_free_camera_and_mouselook() {
        let s = CameraSettings::default();
        let mut w = world_at(Vec3::new(128.0, 128.0, 25.0));
        let joint = Vec3::new(128.0, 128.0, 25.4);
        // third person: the joint centred, no farther than a joint's framing
        let mut cam = Camera::default();
        settle(&mut cam, &mut w, &s);
        assert!(cam.frame_poser_joint(joint, PoserFraming::Joint, &mut w.agent, &s));
        assert!(cam.focus_target.distance(joint) < 1e-4);
        assert!(cam.focus_offset_target.length() <= POSER_JOINT_FARTHEST + 1e-4);
        // a free camera flies on, and is still the free camera
        let mut cam = Camera::default();
        settle(&mut cam, &mut w, &s);
        cam.start_free(&mut w.agent, &s);
        let before = (cam.focus_target, cam.focus_offset_target);
        assert!(!cam.frame_poser_joint(joint, PoserFraming::Open, &mut w.agent, &s));
        assert!(cam.free().is_some());
        assert_eq!((cam.focus_target, cam.focus_offset_target), before);
        // mouselook stays mouselook
        let mut cam = Camera::default();
        settle(&mut cam, &mut w, &s);
        cam.change_to_mouselook(&mut w.agent, &s, false);
        let before = (cam.focus_target, cam.focus_offset_target);
        assert!(!cam.frame_poser_joint(joint, PoserFraming::Joint, &mut w.agent, &s));
        assert!(cam.mouselook());
        assert_eq!((cam.focus_target, cam.focus_offset_target), before);
    }

    #[test]
    fn kept_photo_framing_checks_lens_edits_before_the_camera_updates() {
        let mut world = world_at(Vec3::new(128.0, 128.0, 25.0));
        let mut cam = Camera::default();
        let mut settings = CameraSettings::default();
        let aspect = frame(1.0 / 60.0).aspect;
        settle(&mut cam, &mut world, &settings);
        let saved = cam.fov_y;
        assert!(cam.photo_framing_lens_matches(saved, &settings, aspect, &world));

        settings.fov /= 1.2;
        assert_eq!(cam.fov_y, saved);
        assert!(!cam.photo_framing_lens_matches(saved, &settings, aspect, &world));
    }

    #[test]
    fn kept_photo_framing_cancels_a_glide_at_the_same_focus() {
        let settings = CameraSettings::default();
        let (mut cam, mut world) = alt_focused(10.0, &settings);
        settle(&mut cam, &mut world, &settings);
        let (eye, focus) = (cam.position, cam.target);
        cam.drag_zoom(0.5);

        assert!(cam.cancel_photo_framing_zoom());
        cam.set_view(eye, focus, &mut world.agent, &settings);
        settle(&mut cam, &mut world, &settings);
        assert!(cam.position.distance(eye) < 0.01);
        assert!(!cam.cancel_photo_framing_zoom());
    }

    #[test]
    fn restored_photo_framing_discards_previous_lens_corrections() {
        let s = CameraSettings {
            smoothing: 0.0,
            ..Default::default()
        };
        for free in [false, true] {
            let mut w = world_at(Vec3::new(128.0, 128.0, 25.0));
            let mut cam = Camera::default();
            settle(&mut cam, &mut w, &s);
            let eye = Vec3::new(140.0, 135.0, 35.0);
            let at = Vec3::new(128.0, 128.0, 26.0);

            if free {
                cam.start_free(&mut w.agent, &s);
            }
            cam.fov_zoom = 0.7;
            cam.current_fov_zoom = 0.7;
            let saved_fov = cam.zoomed_fov(&s, frame(1.0 / 60.0).aspect, None);
            assert!(saved_fov < s.fov);
            let restored = CameraSettings {
                fov: saved_fov,
                ..s.clone()
            };
            cam.flycam_lens = Some((saved_fov, saved_fov * 0.5));
            assert!(cam.photo_framing_has_object_zoom());

            match cam.free_mut() {
                Some(camera) => *camera = FreeCamera::from_view(eye, at),
                None => cam.set_view(eye, at, &mut w.agent, &restored),
            }
            cam.reset_photo_framing_lens(None);
            settle(&mut cam, &mut w, &restored);

            assert_eq!(cam.fov_zoom, 0.0);
            assert_eq!(cam.current_fov_zoom, 0.0);
            assert!(cam.flycam_lens.is_none());
            assert!(!cam.photo_framing_has_object_zoom());
            assert!((cam.fov_y - saved_fov).abs() < 1e-6);
            assert!(cam.position.distance(eye) < 0.01);
        }
    }

    #[test]
    fn restored_photo_framing_returns_the_handed_back_flycam_lens() {
        let s = CameraSettings::default();
        let mut world = world_at(Vec3::new(128.0, 128.0, 25.0));
        for free in [false, true] {
            let mut cam = Camera::default();
            settle(&mut cam, &mut world, &s);
            cam.start_flycam(&s, false);
            let handed_back = 0.6 * s.fov;
            cam.flycam.as_mut().expect("flycam").set_fov(handed_back);
            cam.retain_flycam_view(&mut world.agent, &s);
            let photo = CameraSettings {
                fov: s.fov * 0.8,
                ..s.clone()
            };
            let saved = cam.photo_framing_return_lens(s.fov);
            assert_eq!(saved, Some((s.fov, handed_back)));
            assert!(
                cam.photo_framing_return_lens(photo.fov).is_none(),
                "an already changed preference invalidates the old lens"
            );
            if free {
                cam.start_free(&mut world.agent, &photo);
            }
            cam.reset_photo_framing_lens(saved);
            settle(&mut cam, &mut world, &photo);
            assert!((cam.fov_y - photo.fov).abs() < 1e-6);
            cam.close_photo_framing_lens(photo.fov, s.fov);
            settle(&mut cam, &mut world, &s);
            assert!((cam.fov_y - handed_back).abs() < 1e-6);
            assert!(cam.photo_framing_lens.is_none());

            // A deliberate reset must invalidate the displaced lens too.
            let saved = cam.photo_framing_return_lens(s.fov);
            cam.reset_photo_framing_lens(saved);
            cam.clear_flycam();
            cam.close_photo_framing_lens(photo.fov, s.fov);
            settle(&mut cam, &mut world, &s);
            assert!((cam.fov_y - s.fov).abs() < 1e-6);
            assert!(cam.flycam_lens.is_none());

            // Returning to a different preference cannot revive the old lens.
            cam.flycam_lens = Some((s.fov, handed_back));
            let saved = cam.photo_framing_return_lens(s.fov);
            cam.reset_photo_framing_lens(saved);
            cam.close_photo_framing_lens(photo.fov, photo.fov);
            assert!(cam.flycam_lens.is_none());
            assert!(cam.photo_framing_lens.is_none());
        }
    }

    #[test]
    fn restored_photo_framing_preserves_a_successor_flycam_lens_after_update() {
        let ordinary = CameraSettings::default();
        let photo = CameraSettings {
            fov: ordinary.fov * 0.8,
            ..ordinary.clone()
        };
        let edited = CameraSettings {
            fov: ordinary.fov * 0.7,
            ..ordinary.clone()
        };
        for handed_back in [false, true] {
            for displaced in [None, Some((ordinary.fov, ordinary.fov * 0.6))] {
                for pending_edit in [false, true] {
                    let mut world = world_at(Vec3::new(128.0, 128.0, 25.0));
                    let mut cam = Camera::default();
                    settle(&mut cam, &mut world, &ordinary);
                    cam.flycam_lens = displaced;
                    cam.reset_photo_framing_lens(displaced);
                    settle(&mut cam, &mut world, &photo);
                    cam.start_flycam(&photo, false);
                    let new_lens = ordinary.fov * 0.5;
                    cam.flycam.as_mut().expect("new flight").set_fov(new_lens);
                    if handed_back {
                        cam.retain_flycam_view(&mut world.agent, &photo);
                    }
                    let current = if pending_edit { edited.fov } else { photo.fov };
                    let expected = if pending_edit { edited.fov } else { new_lens };
                    cam.close_photo_framing_lens(current, ordinary.fov);
                    settle(&mut cam, &mut world, &ordinary);
                    assert!((cam.fov_y - expected).abs() < 1e-6);
                    assert_eq!(cam.flycam_lens, Some((ordinary.fov, expected)));
                    assert_eq!(cam.flycam.is_none(), handed_back);
                    assert!(cam.photo_framing_lens.is_none());
                    // A subsequent deliberate preference edit still owns the lens.
                    let next = CameraSettings {
                        fov: ordinary.fov * 0.9,
                        ..ordinary.clone()
                    };
                    settle(&mut cam, &mut world, &next);
                    assert!((cam.fov_y - next.fov).abs() < 1e-6);
                }
            }
        }
    }

    #[test]
    fn restored_photo_framing_retains_flycam_lens_through_rlva_handback() {
        let ordinary = CameraSettings {
            fov: 1.0,
            ..Default::default()
        };
        let photo = CameraSettings {
            fov: 0.6,
            ..ordinary.clone()
        };
        let input = frame(1.0 / 60.0);
        for (chosen, expected) in [(0.85, 0.85), (0.5, 0.8), (1.4, 1.2)] {
            let mut world = world_at(Vec3::new(128.0, 128.0, 25.0));
            let mut cam = Camera::default();
            settle(&mut cam, &mut world, &ordinary);
            cam.reset_photo_framing_lens(None);
            settle(&mut cam, &mut world, &photo);
            rlva_command(&mut world, "@setcam=n,setcam_fovmin:0.8=n,setcam_fovmax:1.2=n");
            assert_ne!(world.rlva.camera_settings(&photo, input.aspect).fov, photo.fov);
            cam.start_flycam(&photo, false);
            cam.flycam.as_mut().expect("flight").set_fov(chosen);
            cam.retain_flycam_view(&mut world.agent, &photo);
            cam.update(&mut world, &photo, &input);
            assert!((cam.fov_y - expected).abs() < 1e-6);
            assert_eq!(cam.flycam_lens, Some((photo.fov, chosen)));
            cam.close_photo_framing_lens(photo.fov, ordinary.fov);
            cam.update(&mut world, &ordinary, &input);
            assert!((cam.fov_y - expected).abs() < 1e-6);
            assert_eq!(cam.flycam_lens, Some((ordinary.fov, chosen)));
            // A real preference edit still supersedes the retained lens.
            let edited = CameraSettings {
                fov: 0.9,
                ..ordinary.clone()
            };
            cam.update(&mut world, &edited, &input);
            assert!((cam.fov_y - edited.fov).abs() < 1e-6);
            assert_eq!(cam.flycam_lens, Some((edited.fov, edited.fov)));
        }
    }

    #[test]
    fn restored_photo_framing_respects_a_forced_rlva_lens() {
        let ordinary = CameraSettings {
            fov: 1.0,
            ..Default::default()
        };
        let mut world = world_at(Vec3::new(128.0, 128.0, 25.0));
        let mut cam = Camera::default();
        settle(&mut cam, &mut world, &ordinary);
        cam.start_flycam(&ordinary, false);
        cam.flycam.as_mut().expect("flight").set_fov(0.9);
        cam.retain_flycam_view(&mut world.agent, &ordinary);
        world.rlva.configure(true);
        let command = crate::world::rlva::Command::parse("setcam_fov:0.8=force").expect("force command");
        assert!(world.rlva.camera_force(Uuid::from_u128(1), &command));
        assert_eq!(world.rlva.camera_settings(&ordinary, 1.0).fov, 0.8);
        cam.update(&mut world, &ordinary, &frame(1.0 / 60.0));
        assert!((cam.fov_y - 0.8).abs() < 1e-6);
        assert!(cam.flycam_lens.is_none());
        world.rlva.user_chose_fov();
        cam.update(&mut world, &ordinary, &frame(1.0 / 60.0));
        assert!((cam.fov_y - ordinary.fov).abs() < 1e-6);
    }

    #[test]
    fn restored_photo_framing_does_not_revive_a_lens_superseded_by_rlva() {
        let ordinary = CameraSettings {
            fov: 1.0,
            ..Default::default()
        };
        let photo = CameraSettings {
            fov: 0.6,
            ..ordinary.clone()
        };
        let mut world = world_at(Vec3::new(128.0, 128.0, 25.0));
        let mut cam = Camera::default();
        settle(&mut cam, &mut world, &ordinary);
        cam.start_flycam(&ordinary, false);
        cam.flycam.as_mut().expect("flight").set_fov(0.9);
        cam.retain_flycam_view(&mut world.agent, &ordinary);
        let displaced = cam.photo_framing_return_lens(ordinary.fov);
        assert_eq!(displaced, Some((ordinary.fov, 0.9)));
        cam.reset_photo_framing_lens(displaced);
        settle(&mut cam, &mut world, &photo);

        world.rlva.configure(true);
        let command = crate::world::rlva::Command::parse("setcam_fov:0.8=force").expect("force command");
        assert!(world.rlva.camera_force(Uuid::from_u128(1), &command));
        cam.update(&mut world, &photo, &frame(1.0 / 60.0));
        assert!((cam.fov_y - 0.8).abs() < 1e-6);
        world.rlva.user_chose_fov();
        cam.close_photo_framing_lens(photo.fov, ordinary.fov);
        settle(&mut cam, &mut world, &ordinary);
        assert!(cam.flycam_lens.is_none());
        assert!((cam.fov_y - ordinary.fov).abs() < 1e-6);
    }

    #[test]
    fn restored_photo_framing_does_not_revive_a_reset_successor_lens() {
        let ordinary = CameraSettings::default();
        let photo = CameraSettings {
            fov: ordinary.fov * 0.8,
            ..ordinary.clone()
        };
        let mut world = world_at(Vec3::new(128.0, 128.0, 25.0));
        let mut cam = Camera::default();
        settle(&mut cam, &mut world, &ordinary);
        cam.reset_photo_framing_lens(Some((ordinary.fov, ordinary.fov * 0.6)));
        settle(&mut cam, &mut world, &photo);
        cam.start_flycam(&photo, false);
        cam.clear_flycam();
        cam.close_photo_framing_lens(photo.fov, ordinary.fov);
        settle(&mut cam, &mut world, &ordinary);
        assert!(cam.flycam_lens.is_none());
        assert!((cam.fov_y - ordinary.fov).abs() < 1e-6);
    }

    /// The Director's lock turns the view to its point after the update: the
    /// framing noted looks there too, during a glide as well.
    #[test]
    fn the_framing_looks_where_the_directors_lock_aims() {
        let s = CameraSettings::default();
        let mut w = world_at(Vec3::new(128.0, 128.0, 25.0));
        let mut cam = Camera::default();
        settle(&mut cam, &mut w, &s);
        assert_eq!(cam.framing(), (cam.position, cam.target), "at rest");
        let (eye, at) = (Vec3::new(140.0, 135.0, 32.0), Vec3::new(128.0, 131.0, 26.0));
        cam.set_view(eye, at, &mut w.agent, &s);
        for _ in 0..3 {
            cam.update(&mut w, &s, &frame(1.0 / 60.0));
        }
        assert!(cam.position.distance(eye) > 0.5, "the glide is over");
        assert!(cam.framing().0.distance(eye) < 0.01 && cam.framing().1.distance(at) < 0.01);
        let point = Vec3::new(120.0, 120.0, 27.0);
        cam.aim_at(point);
        assert_eq!(cam.framing().1, point);
        assert!(cam.framing().0.distance(eye) < 0.01, "the camera still goes to the shot");
    }

    /// #5098: Escape after a photo left the free camera on the last shot.
    /// The reset has to drop it and come back behind the avatar.
    #[test]
    fn issue_5098_escape_drops_a_photo_free_camera() {
        let s = CameraSettings {
            smoothing: 0.0,
            ..Default::default()
        };
        let mut w = world_at(Vec3::new(128.0, 128.0, 25.0));
        let mut cam = Camera::default();
        assert!(cam.photo_camera_locked(true), "a scripted camera is locked");
        assert!(!cam.photo_camera_locked(false));
        cam.mode = CameraMode::Follow;
        assert!(cam.photo_camera_locked(false), "a follow camera is locked");
        cam.on_sit_response(Uuid::nil(), Vec3::new(1.0, 0.0, 2.0), Vec3::new(6.0, 0.0, 2.0), false);
        assert!(cam.sit_camera_active());
        assert!(cam.photo_camera_locked(false), "a vehicle sit camera is locked");

        let mut cam = Camera::default();
        settle(&mut cam, &mut w, &s);
        let home = cam.position;
        assert!(!cam.photo_camera_flycam(), "the ordinary camera is not a flycam");
        cam.set_view(Vec3::new(150.0, 140.0, 40.0), Vec3::new(128.0, 128.0, 26.0), &mut w.agent, &s);
        assert!(!cam.photo_camera_flycam(), "manual camera movement does not activate flycam");
        cam.start_free(&mut w.agent, &s);
        let shot = Vec3::new(160.0, 150.0, 45.0);
        *cam.free_mut().expect("free") = FreeCamera::from_view(shot, Vec3::new(128.0, 128.0, 26.0));
        cam.update(&mut w, &s, &frame(1.0 / 60.0));
        assert!(cam.position.distance(shot) < 0.05, "the free camera draws the last shot");
        cam.handle_reset_view(&mut w.agent, &s);
        settle(&mut cam, &mut w, &s);
        assert!(cam.free().is_none(), "Escape ends the free camera");
        assert!(cam.focus_on_avatar());
        assert!(
            cam.position.distance(home) < 0.05,
            "Escape is the camera behind the avatar, at {:?} not {home:?}",
            cam.position
        );
    }

    #[test]
    fn disabling_appearance_movement_stops_mid_turn_and_keeps_manual_camera_controls() {
        for smoothing in [0.0, 1.0] {
            let mut world = world_at(Vec3::new(128.0, 128.0, 25.0));
            let settings = CameraSettings {
                smoothing,
                ..Default::default()
            };
            let mut camera = Camera::default();
            settle(&mut camera, &mut world, &settings);
            let focus = world.agent.position + Vec3::Z;
            camera.set_appearance_view(focus + Vec3::X * 3.0, focus, &mut world.agent, &settings);
            settle(&mut camera, &mut world, &settings);
            camera.set_appearance_view(focus - Vec3::X * 3.0, focus, &mut world.agent, &settings);
            for _ in 0..30 {
                camera.update(&mut world, &settings, &frame(1.0 / 60.0));
            }
            let displayed = (camera.position, camera.target);
            camera.stop_appearance_view();
            for _ in 0..180 {
                camera.update(&mut world, &settings, &frame(1.0 / 60.0));
                assert!(camera.position.abs_diff_eq(displayed.0, 1e-4), "keep the interrupted eye");
                assert!(camera.target.abs_diff_eq(displayed.1, 1e-4), "keep the interrupted focus");
            }
            camera.orbit_drag(100.0, 25.0, 1.0, &mut world.agent);
            settle(&mut camera, &mut world, &settings);
            assert!(camera.position.distance(displayed.0) > 0.1, "manual orbit still works");
            let target = camera.target + Vec3::Z;
            camera.set_view(target + Vec3::X * 4.0, target, &mut world.agent, &settings);
            camera.stop_appearance_view();
            assert!(camera.anim.is_some(), "a manual focus transition is left running");
            settle(&mut camera, &mut world, &settings);
            assert!(camera.target.abs_diff_eq(target, 1e-4));
        }
    }

    #[test]
    fn appearance_half_turns_animate_at_constant_distance_in_both_directions() {
        for fps in [30, 60, 144] {
            let mut world = world_at(Vec3::new(128.0, 128.0, 25.0));
            let settings = CameraSettings {
                smoothing: 0.0,
                ..Default::default()
            };
            let mut camera = Camera::default();
            settle(&mut camera, &mut world, &settings);
            let focus = world.agent.position + Vec3::Z;
            camera.set_appearance_view(focus + Vec3::X * 3.0, focus, &mut world.agent, &settings);
            settle(&mut camera, &mut world, &settings);
            for side in [-1.0, 1.0] {
                let start = camera.position;
                let end = focus + Vec3::X * (side * 3.0);
                camera.set_appearance_view(end, focus, &mut world.agent, &settings);
                assert!(camera.anim.is_some_and(|a| a.duration > 1.3));
                camera.update(&mut world, &settings, &frame(0.0));
                assert_eq!(
                    camera.position, start,
                    "start at the displayed eye even when the focus did not change"
                );
                let mut previous = start;
                for _ in 0..fps * 2 {
                    camera.update(&mut world, &settings, &frame(1.0 / fps as f32));
                    assert!((camera.position.distance(focus) - 3.0).abs() < 1e-3, "never cut through the avatar");
                    assert!(camera.position.distance(previous) < 12.0 / fps as f32, "no jump between frames");
                    previous = camera.position;
                }
                assert!(camera.position.abs_diff_eq(end, 1e-4));
                assert!(camera.anim.is_none());
            }
        }
    }

    #[test]
    fn appearance_turn_can_reverse_midflight_and_cross_the_yaw_seam() {
        let mut world = world_at(Vec3::new(128.0, 128.0, 25.0));
        let settings = CameraSettings {
            smoothing: 0.0,
            ..Default::default()
        };
        let mut camera = Camera::default();
        settle(&mut camera, &mut world, &settings);
        let focus = world.agent.position + Vec3::Z;
        let front = focus + Vec3::X * 3.0;
        camera.set_appearance_view(front, focus, &mut world.agent, &settings);
        settle(&mut camera, &mut world, &settings);
        camera.set_appearance_view(focus - Vec3::X * 3.0, focus, &mut world.agent, &settings);
        for _ in 0..30 {
            camera.update(&mut world, &settings, &frame(1.0 / 60.0));
        }
        let interrupted = camera.position;
        camera.set_appearance_view(front, focus, &mut world.agent, &settings);
        camera.update(&mut world, &settings, &frame(0.0));
        assert_eq!(camera.position, interrupted);
        settle(&mut camera, &mut world, &settings);
        assert!(camera.position.abs_diff_eq(front, 1e-4));
        for yaw in [175.0_f32, -175.0] {
            let eye = focus + Quat::from_rotation_z(yaw.to_radians()) * Vec3::X * 3.0;
            camera.set_appearance_view(eye, focus, &mut world.agent, &settings);
            for _ in 0..120 {
                camera.update(&mut world, &settings, &frame(1.0 / 60.0));
                if yaw < 0.0 {
                    assert!(camera.position.x < focus.x - 2.9, "take the short arc across ±180 degrees");
                }
            }
            assert!(camera.position.abs_diff_eq(eye, 1e-4));
        }
    }

    fn script(w: &mut World, object: Uuid, properties: Vec<(i32, f32)>) {
        w.main_region = Some(1);
        w.apply(aurora_net::NetEvent::SetFollowCam {
            handle: 1,
            object,
            properties,
        });
    }

    #[test]
    fn scripted_camera_clear_returns_to_normal_and_mouselook_takes_precedence() {
        let s = CameraSettings::default();
        let mut w = world_at(Vec3::new(128.0, 128.0, 25.0));
        let mut cam = Camera::default();
        settle(&mut cam, &mut w, &s);
        let normal = (cam.position, cam.target);
        let object = Uuid::from_u128(123);
        script(
            &mut w,
            object,
            vec![
                (12, 1.0),
                (14, 125.0),
                (15, 124.0),
                (16, 30.0),
                (18, 129.0),
                (19, 128.0),
                (20, 26.0),
                (21, 1.0),
                (22, 1.0),
            ],
        );
        settle(&mut cam, &mut w, &s);
        assert_eq!(cam.mode, CameraMode::Follow);
        assert!(cam.position.distance(Vec3::new(125.0, 124.0, 30.0)) < 0.001);
        assert!(cam.target.distance(Vec3::new(129.0, 128.0, 26.0)) < 0.001);
        cam.toggle_mouselook(&mut w.agent, &s);
        settle(&mut cam, &mut w, &s);
        assert!(cam.mouselook());
        cam.toggle_mouselook(&mut w.agent, &s);
        settle(&mut cam, &mut w, &s);
        assert_eq!(cam.mode, CameraMode::Follow);
        w.apply(aurora_net::NetEvent::ClearFollowCam { object });
        settle(&mut cam, &mut w, &s);
        assert!(cam.third_person());
        assert!(cam.position.distance(normal.0) < 0.01);
        assert!(cam.target.distance(normal.1) < 0.01);
    }

    #[test]
    fn standing_from_scripted_sit_releases_the_locked_view_without_clear_messages() {
        let s = CameraSettings::default();
        let mut w = world_at(Vec3::new(132.0, 126.0, 32.9));
        w.agent_id = crate::demo::DEMO_AGENT;
        let mut cam = Camera::default();
        for at in [250, 300, 320, 500, 640] {
            for event in crate::demo::sit_events(at) {
                if let aurora_net::NetEvent::ObjectUpdates { handle, .. } = &event {
                    w.main_region = Some(*handle);
                }
                if let Some(aurora_net::NetEvent::SitResponse {
                    object,
                    camera_eye,
                    camera_at,
                    force_mouselook,
                    ..
                }) = w.apply(event)
                {
                    cam.on_sit_response(object, camera_eye, camera_at, force_mouselook);
                }
            }
            if matches!(at, 320 | 500) {
                for event in demo::sit_follow_events(at, w.main_region.expect("seat region"), w.agent.position) {
                    w.apply(event);
                }
            }
            settle(&mut cam, &mut w, &s);
        }
        assert_eq!(cam.mode, CameraMode::Follow);
        assert!(cam.follow.position_locked);
        let locked = cam.position;
        for event in crate::demo::sit_events(700) {
            assert!(!matches!(event, aurora_net::NetEvent::ClearFollowCam { .. }));
            w.apply(event);
        }
        assert!(!w.scripted_camera.has_active());
        settle(&mut cam, &mut w, &s);
        assert!(cam.third_person());
        assert!(cam.sit_camera.is_none());
        assert!(cam.position.distance(locked) > 1.0);
        assert!(cam.view().is_finite());
    }

    /// The demo's seat at `at` (`demo::sit_events`), its sit camera given
    /// to `cam` as the app does.
    fn sit_at(cam: &mut Camera, w: &mut World, at: u64) {
        for event in crate::demo::sit_events(at) {
            if let aurora_net::NetEvent::ObjectUpdates { handle, .. } = &event {
                w.main_region = Some(*handle);
            }
            if let Some(aurora_net::NetEvent::SitResponse {
                object,
                camera_eye,
                camera_at,
                force_mouselook,
                ..
            }) = w.apply(event)
            {
                cam.on_sit_response(object, camera_eye, camera_at, force_mouselook);
            }
        }
    }

    /// Our avatar on a seat with a camera of its own: a sit camera, and with
    /// `scripted` a follow camera over it.
    fn on_a_seat_with_its_camera(scripted: bool, s: &CameraSettings) -> (Camera, World) {
        let mut w = world_at(Vec3::new(132.0, 126.0, 32.9));
        w.agent_id = crate::demo::DEMO_AGENT;
        let mut cam = Camera::default();
        settle(&mut cam, &mut w, s);
        assert_eq!(cam.seat(), None, "standing");
        for at in [250, 300] {
            sit_at(&mut cam, &mut w, at);
        }
        if scripted {
            for event in demo::sit_follow_events(320, w.main_region.expect("seat region"), w.agent.position) {
                w.apply(event);
            }
        }
        settle(&mut cam, &mut w, s);
        assert!(cam.seat().is_some(), "seated");
        assert_eq!(cam.mode == CameraMode::Follow, scripted);
        assert!(cam.photo_camera_locked(w.scripted_camera.has_active()));
        (cam, w)
    }

    /// The camera and its focus are `s`'s, in the avatar's frame.
    fn shows_the_preset(cam: &Camera, w: &World, s: &CameraSettings) -> bool {
        let (camera, focus) = cam.current_offsets(&w.agent);
        camera.distance(s.camera_offset()) < 0.05 && focus.distance(s.focus_offset()) < 0.05
    }

    /// A preset from the side of the avatar.
    fn side_preset() -> CameraSettings {
        CameraSettings {
            preset: CameraPreset::Custom,
            camera_offset: [1.0, 3.0, 0.5],
            focus_offset: [0.0, 0.0, 0.4],
            offset_scale: 1.0,
            smoothing: 0.0,
            ..Default::default()
        }
    }

    /// #6937: a camera preset the user chooses shows on a seat that has a
    /// camera of its own, turns with the seat and outlives a movement key;
    /// Escape gives the seat's camera back, and so does any other reset.
    #[test]
    fn issue_6937_a_preset_shows_on_a_seat_and_escape_returns_its_camera() {
        for scripted in [false, true] {
            let s = CameraSettings {
                smoothing: 0.0,
                ..Default::default()
            };
            let (mut cam, mut w) = on_a_seat_with_its_camera(scripted, &s);
            let own = (cam.position, cam.target);
            let s = side_preset();
            settle(&mut cam, &mut w, &s);
            assert!(cam.position.distance(own.0) < 0.05, "the settings alone leave the seat's camera");

            for escape in [true, false] {
                cam.show_preset(&mut w.agent, &s);
                settle(&mut cam, &mut w, &s);
                assert!(
                    shows_the_preset(&cam, &w, &s),
                    "scripted {scripted}: {:?}",
                    cam.current_offsets(&w.agent)
                );
                // chosen again, or another one: still shown
                cam.show_preset(&mut w.agent, &s);
                settle(&mut cam, &mut w, &s);
                assert!(shows_the_preset(&cam, &w, &s), "scripted {scripted}: chosen again");
                // a movement key resets the camera to the preset, not to the seat's
                cam.reset_view(&mut w.agent, &s, true, false, true, false);
                settle(&mut cam, &mut w, &s);
                assert!(shows_the_preset(&cam, &w, &s), "scripted {scripted}: after a movement key");
                if escape {
                    cam.handle_reset_view(&mut w.agent, &s);
                } else {
                    cam.reset_to_defaults(&mut w.agent, &s);
                }
                settle(&mut cam, &mut w, &s);
                assert_eq!(cam.mode == CameraMode::Follow, scripted);
                assert!(
                    cam.position.distance(own.0) < 0.05 && cam.target.distance(own.1) < 0.05,
                    "scripted {scripted}, escape {escape}: the seat's camera, not {:?}",
                    cam.position
                );
            }

            // the seat turns: the preset turns with it
            cam.show_preset(&mut w.agent, &s);
            settle(&mut cam, &mut w, &s);
            let before = cam.position;
            let me = w.objects.index_of_uuid(&w.agent_id).expect("our avatar");
            let seat = w.objects.parent_of(w.objects.get(me).expect("our avatar")).expect("the seat");
            w.objects.get_mut(seat).expect("the seat").rotation *= Quat::from_rotation_z(0.8);
            settle(&mut cam, &mut w, &s);
            assert!(cam.position.distance(before) > 1.0, "scripted {scripted}: the camera did not turn");
            assert!(shows_the_preset(&cam, &w, &s), "scripted {scripted}: with the seat");
        }
    }

    /// Turning around the avatar, then Escape, then the preset again: the
    /// preset, not turned nor tilted by what came before, whichever camera
    /// the seat has.
    #[test]
    fn issue_6937_a_preset_chosen_again_forgets_the_orbit() {
        for scripted in [false, true] {
            let s = side_preset();
            let (mut cam, mut w) = on_a_seat_with_its_camera(scripted, &s);
            for escape in [true, false] {
                cam.show_preset(&mut w.agent, &s);
                settle(&mut cam, &mut w, &s);
                cam.orbit_drag(120.0, 90.0, 1.0, &mut w.agent);
                settle(&mut cam, &mut w, &s);
                assert!(!shows_the_preset(&cam, &w, &s), "scripted {scripted}: the drag did nothing");
                if escape {
                    cam.handle_reset_view(&mut w.agent, &s);
                    settle(&mut cam, &mut w, &s);
                }
                cam.show_preset(&mut w.agent, &s);
                settle(&mut cam, &mut w, &s);
                assert!(
                    shows_the_preset(&cam, &w, &s),
                    "scripted {scripted}, escape {escape}: orbit {:.2}, pitch {:.2}",
                    cam.orbit_yaw,
                    cam.pitch
                );
            }
        }
    }

    /// The preset holds for the seat it was chosen on: a seat's camera is
    /// back at the next one, standing up ends it too.
    #[test]
    fn issue_6937_a_new_seat_starts_with_its_own_camera() {
        let s = side_preset();
        let (mut cam, mut w) = on_a_seat_with_its_camera(false, &s);
        let own = cam.position;
        cam.show_preset(&mut w.agent, &s);
        settle(&mut cam, &mut w, &s);
        assert!(shows_the_preset(&cam, &w, &s));
        // stood up, then sat down again
        let me = w.objects.index_of_uuid(&w.agent_id).expect("our avatar");
        let parent = std::mem::take(&mut w.objects.get_mut(me).expect("our avatar").parent_id);
        settle(&mut cam, &mut w, &s);
        assert_eq!(cam.seat(), None, "standing");
        w.objects.get_mut(me).expect("our avatar").parent_id = parent;
        sit_at(&mut cam, &mut w, 300);
        settle(&mut cam, &mut w, &s);
        assert!(cam.seat().is_some());
        assert!(cam.position.distance(own) < 0.05, "the seat's own camera, not {:?}", cam.position);
    }

    /// RLVa's `@setcam_unlock` keeps the focus on the avatar
    /// (LLAgentCamera::updateCamera, Firestorm), where the seat's camera
    /// always wins over a preset: the preset neither shows under it nor
    /// outlives its arrival.
    #[test]
    fn issue_6937_rlva_holds_the_seats_camera_over_a_preset() {
        for scripted in [false, true] {
            for already_shown in [false, true] {
                let s = side_preset();
                let (mut cam, mut w) = on_a_seat_with_its_camera(scripted, &s);
                let own = cam.position;
                if already_shown {
                    cam.show_preset(&mut w.agent, &s);
                    settle(&mut cam, &mut w, &s);
                    assert!(shows_the_preset(&cam, &w, &s));
                }
                rlva_command(&mut w, "@setcam_unlock=n");
                assert!(w.rlva.camera_value("setcam_unlock").is_some());
                if !already_shown {
                    cam.show_preset(&mut w.agent, &s);
                }
                settle(&mut cam, &mut w, &s);
                assert!(
                    cam.position.distance(own) < 0.05,
                    "scripted {scripted}, shown {already_shown}: the seat's camera, not {:?}",
                    cam.position
                );
            }
        }
    }

    /// #6937: on a seat with a camera of its own (a sit camera, then a
    /// scripted follow camera), the photo mode's shot is shown when it is put
    /// back, and Escape still returns the seat's camera.
    #[test]
    fn issue_6937_a_shot_put_back_on_a_seat_shows_and_escape_returns_its_camera() {
        for scripted in [false, true] {
            let s = CameraSettings::default();
            let (mut cam, mut w) = on_a_seat_with_its_camera(scripted, &s);
            let seat = cam.seat();
            let own = (cam.position, cam.target);
            let (eye, at) = (own.1 + Vec3::new(1.5, -2.0, 0.5), own.1 + Vec3::Z * 0.2);
            for _ in 0..2 {
                cam.set_view(eye, at, &mut w.agent, &s);
                settle(&mut cam, &mut w, &s);
                assert!(
                    cam.position.distance(eye) < 0.01,
                    "scripted {scripted}: the shot, not {:?}",
                    cam.position
                );
                assert!(cam.target.distance(at) < 0.01);
                assert_eq!(cam.seat(), seat, "still on the seat");
                cam.handle_reset_view(&mut w.agent, &s);
                settle(&mut cam, &mut w, &s);
                assert!(
                    cam.position.distance(own.0) < 0.05 && cam.target.distance(own.1) < 0.05,
                    "scripted {scripted}: Escape gives the seat's camera back, not {:?}",
                    cam.position
                );
            }
        }
    }

    #[test]
    fn the_free_camera_leaves_the_avatar_and_glides_back() {
        let s = CameraSettings::default();
        let mut w = world_at(Vec3::new(128.0, 128.0, 25.0));
        let mut cam = Camera::default();
        settle(&mut cam, &mut w, &s);
        let behind = (cam.position, cam.target);
        cam.start_free(&mut w.agent, &s);
        // it starts where the view was
        cam.update(&mut w, &s, &frame(1.0 / 60.0));
        assert!(cam.position.distance(behind.0) < 1e-4);
        assert!(cam.forward().dot((behind.1 - behind.0).normalize()) > 0.9999);
        // it flies on its own; the avatar walking away does not take it
        if let Some(f) = cam.free_mut() {
            f.position += Vec3::new(0.0, 5.0, 2.0);
        }
        w.agent.position += Vec3::new(3.0, 0.0, 0.0);
        settle(&mut cam, &mut w, &s);
        assert!(cam.position.distance(behind.0 + Vec3::new(0.0, 5.0, 2.0)) < 1e-4);
        // back: from there, gliding to behind the avatar
        cam.end_free(&s);
        cam.update(&mut w, &s, &frame(1.0 / 60.0));
        assert!(cam.free().is_none());
        assert!(cam.position.distance(behind.0 + Vec3::new(0.0, 5.0, 2.0)) < 1.0);
        settle(&mut cam, &mut w, &s);
        assert!(cam.position.distance(behind.0 + Vec3::new(3.0, 0.0, 0.0)) < 0.01);
        // mouselook and a teleport end it
        cam.start_free(&mut w.agent, &s);
        cam.toggle_mouselook(&mut w.agent, &s);
        assert!(cam.free().is_none() && cam.mouselook());
        cam.toggle_mouselook(&mut w.agent, &s);
        cam.start_free(&mut w.agent, &s);
        cam.on_teleport_arrival(&s, false);
        assert!(cam.free().is_none());
    }

    #[test]
    fn agent_update_head_rotation_keeps_heading_in_third_person() {
        let settings = CameraSettings::default();
        let mut world = world_at(Vec3::new(128.0, 128.0, 25.0));
        let mut camera = Camera::default();
        for yaw in [-3.5, -1.46, 0.73, 1.8, 3.5] {
            world.agent.yaw = yaw;
            world.agent.pitch = 0.6;
            settle(&mut camera, &mut world, &settings);
            let controls = world.agent.controls(&crate::agent::MoveInput::default(), &camera, 128.0);
            assert!(controls.head_rotation.dot(world.agent.body_rotation()).abs() > 0.99999);
            camera.orbit_drag(100.0, 60.0, 1.0, &mut world.agent);
            settle(&mut camera, &mut world, &settings);
            let orbited = world.agent.controls(&crate::agent::MoveInput::default(), &camera, 128.0);
            assert!(orbited.head_rotation.dot(controls.head_rotation).abs() > 0.99999);
            assert_eq!(orbited.control_flags & aurora_net::control::MOUSELOOK, 0);
        }
    }

    #[test]
    fn agent_update_head_rotation_tracks_full_mouselook_aim() {
        let settings = CameraSettings::default();
        let mut world = world_at(Vec3::new(128.0, 128.0, 25.0));
        let mut camera = Camera::default();
        camera.change_to_mouselook(&mut world.agent, &settings, false);
        for (yaw, pitch) in [(-2.7, -0.9), (0.7, 0.6), (2.4, 1.4), (0.0, 0.0)] {
            world.agent.yaw = yaw;
            world.agent.pitch = pitch;
            settle(&mut camera, &mut world, &settings);
            let controls = world.agent.controls(&crate::agent::MoveInput::default(), &camera, 128.0);
            assert!((controls.head_rotation * Vec3::X).abs_diff_eq(camera.forward(), 1e-5));
            assert!(controls.head_rotation.is_normalized());
            assert_ne!(controls.control_flags & aurora_net::control::MOUSELOOK, 0);
        }
        camera.change_to_default(&mut world.agent, &settings);
        world.agent.yaw = 1.1;
        settle(&mut camera, &mut world, &settings);
        let controls = world.agent.controls(&crate::agent::MoveInput::default(), &camera, 128.0);
        assert!(controls.head_rotation.dot(world.agent.body_rotation()).abs() > 0.99999);
    }

    #[test]
    fn mouselook_controls_send_pitch_without_tilting_the_drawn_body_or_seated_avatar() {
        let settings = CameraSettings::default();
        let mut world = world_at(Vec3::new(128.0, 128.0, 25.0));
        let mut camera = Camera::default();
        camera.change_to_mouselook(&mut world.agent, &settings, false);
        world.agent.yaw = 0.7;
        world.agent.pitch = 0.6;
        settle(&mut camera, &mut world, &settings);

        let controls = world.agent.controls(&crate::agent::MoveInput::default(), &camera, 128.0);
        let expected = Quat::from_rotation_z(world.agent.yaw) * Quat::from_rotation_y(-world.agent.pitch);
        assert!(controls.body_rotation.abs_diff_eq(expected, 1e-5));
        assert!(
            world
                .agent
                .body_rotation()
                .abs_diff_eq(Quat::from_rotation_z(world.agent.yaw), 1e-5)
        );

        world.agent.seated = true;
        let seated = world.agent.controls(&crate::agent::MoveInput::default(), &camera, 128.0);
        assert!(seated.body_rotation.abs_diff_eq(world.agent.body_rotation(), 1e-5));

        world.agent.seated = false;
        camera.change_to_default(&mut world.agent, &settings);
        let walking = world.agent.controls(&crate::agent::MoveInput::default(), &camera, 128.0);
        assert!(walking.body_rotation.abs_diff_eq(world.agent.body_rotation(), 1e-5));
    }

    #[test]
    fn agent_update_head_rotation_is_relative_to_the_rotating_seat() {
        let settings = CameraSettings::default();
        let mut world = hover_world(true);
        let avatar = world.objects.index_of_uuid(&world.agent_id).unwrap();
        let parent = world.objects.parent_of(world.objects.get(avatar).unwrap()).unwrap();
        let local = Quat::from_rotation_z(-0.6) * Quat::from_rotation_x(0.2);
        world.objects.get_mut(avatar).unwrap().rotation = local;
        let mut camera = Camera::default();
        for yaw in [-1.2, 0.8, 2.5] {
            let seat = Quat::from_rotation_z(yaw) * Quat::from_rotation_y(0.7);
            world.objects.get_mut(parent).unwrap().rotation = seat;
            camera.change_to_default(&mut world.agent, &settings);
            settle(&mut camera, &mut world, &settings);
            let controls = world.agent.controls(&crate::agent::MoveInput::default(), &camera, 128.0);
            assert!(controls.head_rotation.dot(local).abs() > 0.99999);
            camera.change_to_mouselook(&mut world.agent, &settings, false);
            camera.look(75.0, -40.0, 1.0, &mut world.agent);
            settle(&mut camera, &mut world, &settings);
            let controls = world.agent.controls(&crate::agent::MoveInput::default(), &camera, 128.0);
            assert!((seat * controls.head_rotation * Vec3::X).abs_diff_eq(camera.forward(), 1e-5));
        }
    }

    #[test]
    fn joystick_flycam_keeps_the_avatar_and_sends_its_camera_frame() {
        let s = CameraSettings::default();
        let mut w = world_at(Vec3::new(128.0, 128.0, 25.0));
        let mut cam = Camera::default();
        settle(&mut cam, &mut w, &s);
        let avatar = (w.agent.position, w.agent.yaw, w.agent.pitch, w.agent.flying);
        let mut flight = crate::joystick::flycam::Flycam::from_view(cam.position, cam.target, Vec3::Z, cam.fov_y);
        let tuning = crate::joystick::Settings {
            auto_level: false,
            ..Default::default()
        };
        flight.step([2.0, 0.0, 1.0, 0.4, 0.3, 0.2, -0.5], &tuning, 0.2);
        cam.flycam = Some(flight);
        settle(&mut cam, &mut w, &s);
        assert_eq!(avatar, (w.agent.position, w.agent.yaw, w.agent.pitch, w.agent.flying));
        assert!(cam.position.distance(flight.position) < 1e-4);
        assert!(cam.view().is_finite());
        assert_eq!(cam.fov_y, flight.fov);
        let update = w.agent.controls(&crate::agent::MoveInput::default(), &cam, 128.0);
        assert!(update.camera_up.distance(flight.up()) < 1e-4);
        // A pre-flight focus correction must not narrow the retained lens a
        // second time when the ordinary camera resumes.
        cam.fov_zoom = 0.7;
        cam.current_fov_zoom = 0.7;
        cam.retain_flycam_view(&mut w.agent, &s);
        assert!(cam.flycam.is_none());
        cam.update(&mut w, &s, &frame(1.0 / 60.0));
        assert!(
            cam.position.distance(flight.position) < 0.01,
            "stopping must not blend from the pre-flight view"
        );
        settle(&mut cam, &mut w, &s);
        assert!(cam.position.distance(flight.position) < 0.01);
        assert!((cam.fov_y - flight.fov).abs() < 1e-4);
        assert!((cam.roll - flight.roll()).abs() < 1e-4);
        let held = w.agent.controls(&crate::agent::MoveInput::default(), &cam, 128.0);
        assert!(held.camera_up.distance(flight.up()) < 1e-4);
        let changed_lens = CameraSettings { fov: 0.9, ..s.clone() };
        assert_eq!(
            cam.base_fov(&changed_lens, cam.retained_fov(changed_lens.fov, &w, 1.0)),
            0.9,
            "a subsequent lens setting takes precedence"
        );
        cam.update(&mut w, &changed_lens, &frame(1.0 / 60.0));
        cam.update(&mut w, &s, &frame(1.0 / 60.0));
        assert!(
            (cam.fov_y - s.fov).abs() < 1e-4,
            "restoring a preference must not restore the old flycam zoom"
        );
        cam.handle_reset_view(&mut w.agent, &s);
        assert_eq!(cam.roll, 0.0);
        assert!(cam.flycam_lens.is_none());
        cam.flycam = Some(flight);
        cam.shift(Vec3::new(-256.0, 0.0, 0.0));
        assert!(cam.flycam.expect("flight").position.distance(flight.position - Vec3::X * 256.0) < 1e-4);
        cam.handle_reset_view(&mut w.agent, &s);
        assert!(cam.flycam.is_none());
        cam.flycam = Some(flight);
        cam.change_to_mouselook(&mut w.agent, &s, false);
        assert!(cam.flycam.is_none());
        cam.flycam = Some(flight);
        cam.on_teleport_arrival(&s, false);
        assert!(cam.flycam.is_none());
        cam.flycam = Some(flight);
        cam.start_free(&mut w.agent, &s);
        assert!(cam.flycam.is_none() && cam.free().is_some());
    }

    #[test]
    fn joystick_flycam_accepts_lens_edits_and_uses_them_as_the_absolute_zoom_reference() {
        let mut s = CameraSettings::default();
        let mut w = world_at(Vec3::new(128.0, 128.0, 25.0));
        let mut cam = Camera::default();
        settle(&mut cam, &mut w, &s);
        cam.start_flycam(&s, false);
        let mut tuning = crate::joystick::Settings::default();
        tuning.mapping[6] = 6;
        tuning.flycam.gain[6] = 1.0;
        let flight = cam.flycam.as_mut().expect("flight");
        flight.step([0.0, 0.0, 0.0, 0.0, 0.0, 0.0, -0.5], &tuning, 0.2);
        let position = flight.position;
        cam.update(&mut w, &s, &frame(1.0 / 60.0));
        assert!((cam.fov_y - (s.fov - 0.1)).abs() < 1e-4);
        s.fov = 0.9;
        cam.update(&mut w, &s, &frame(1.0 / 60.0));
        assert!(
            (cam.fov_y - 0.9).abs() < 1e-4,
            "a lens preference edit must reach the active flycam"
        );
        assert_eq!(cam.position, position, "a lens edit must keep the flight pose");
        tuning.direct_zoom = true;
        for (input, expected) in [(0.2, 1.1), (0.0, 0.9)] {
            let flight = cam.flycam.as_mut().expect("flight");
            flight.step([0.0, 0.0, 0.0, 0.0, 0.0, 0.0, input], &tuning, 0.1);
            cam.update(&mut w, &s, &frame(1.0 / 60.0));
            assert!((cam.fov_y - expected).abs() < 1e-4, "absolute zoom must use the edited reference");
        }
        s.fov = 0.7;
        cam.update(&mut w, &s, &frame(1.0 / 60.0));
        cam.flycam.as_mut().expect("flight").step([0.0; 7], &tuning, 0.1);
        cam.update(&mut w, &s, &frame(1.0 / 60.0));
        assert!((cam.fov_y - 0.7).abs() < 1e-4, "absolute zoom must retain subsequent lens edits");
        cam.retain_flycam_view(&mut w.agent, &s);
        settle(&mut cam, &mut w, &s);
        assert!((cam.fov_y - 0.7).abs() < 1e-4);
    }

    #[test]
    fn joystick_flycam_is_outside_rlva_camera_limits() {
        let s = CameraSettings::default();
        let mut w = world_at(Vec3::new(128.0, 128.0, 25.0));
        let mut cam = Camera::default();
        settle(&mut cam, &mut w, &s);
        let avatar = w.agent.position;
        w.rlva.configure(true);
        assert!(w.rlva.receive(&aurora_net::ChatMessage {
            from_name: "Camera test object".to_owned(),
            source_id: Uuid::from_u128(1),
            owner_id: Uuid::from_u128(2),
            source_type: aurora_net::ChatSourceType::Object,
            chat_type: aurora_net::ChatType::OwnerSay,
            region: None,
            position: avatar,
            message: "@setcam=n,setcam_avdistmax:2=n,setcam_fovmin:0.8=n".to_owned(),
        }));
        cam.flycam = Some(crate::joystick::flycam::Flycam::from_view(
            avatar + Vec3::X * 50.0,
            avatar,
            Vec3::Z,
            0.5,
        ));
        let f = frame(1.0 / 60.0);
        cam.update(&mut w, &s, &f);
        assert_eq!(w.agent.position, avatar);
        // as LLViewerJoystick::moveFlycam, which no RLVa limit reaches
        assert!(cam.position.distance(avatar + Vec3::X * 50.0) < 1e-3);
        let (min, _) = w.rlva.camera_fov_limits(f.aspect).expect("camera lens limits");
        assert!(cam.fov_y < min && (cam.fov_y - 0.5).abs() < 1e-4);
        let pose = cam.flycam.expect("flycam stays active");
        assert_eq!(pose.position, cam.position);
        assert_eq!(pose.fov, cam.fov_y);
        let update = w.agent.controls(&crate::agent::MoveInput::default(), &cam, 128.0);
        assert!(update.camera_at.distance(pose.forward()) < 1e-4);
        assert!(update.camera_up.distance(pose.up()) < 1e-4);
    }

    fn rlva_command(w: &mut World, message: &str) {
        w.rlva.configure(true);
        let position = w.agent.position;
        assert!(w.rlva.receive(&aurora_net::ChatMessage {
            from_name: "Camera test object".to_owned(),
            source_id: Uuid::from_u128(1),
            owner_id: Uuid::from_u128(2),
            source_type: aurora_net::ChatSourceType::Object,
            chat_type: aurora_net::ChatType::OwnerSay,
            position,
            region: None,
            message: message.to_owned(),
        }));
    }

    /// The head RLVa measures the avatar's distance from, and the place the
    /// avatar's own view gives the camera (the "origin" of the other limit).
    fn rlva_head(cam: &Camera) -> Vec3 {
        cam.posed_head(&frame(0.0))
    }
    #[test]
    fn rlva_distances_are_those_of_the_head_and_the_origin() {
        let (cam, w, s) = rlva_avatar_camera("@camdistmax:50=n");
        let (head, origin) = cam.rlva_distances();
        assert!((head - cam.position.distance(rlva_head(&cam))).abs() < 1e-4);
        assert!((origin - cam.position.distance(rlva_view_origin(&cam, &w, &s))).abs() < 1e-4);
    }
    fn rlva_view_origin(cam: &Camera, w: &World, s: &CameraSettings) -> Vec3 {
        cam.view_base(s, &frame(0.0)) + cam.view_offset(&w.agent, s)
    }

    /// Alt camera on a point `distance` m ahead, then the RLVa `command`.
    /// Returns the focus point and the camera's origin.
    fn rlva_alt_camera(distance: f32, command: &str) -> (Camera, World, CameraSettings, Vec3, Vec3) {
        let s = CameraSettings::default();
        let mut w = world_at(Vec3::new(128.0, 128.0, 25.0));
        let mut cam = Camera::default();
        settle(&mut cam, &mut w, &s);
        let origin = rlva_view_origin(&cam, &w, &s);
        assert!(cam.position.distance(origin) < 0.01, "the avatar's own view sits at its origin");
        let focus = cam.position + cam.forward() * distance;
        cam.alt_focus(focus, None, (cam.position, cam.forward()), &mut w.agent, &s);
        settle(&mut cam, &mut w, &s);
        rlva_command(&mut w, command);
        settle(&mut cam, &mut w, &s);
        (cam, w, s, focus, origin)
    }

    #[test]
    fn rlva_origin_distance_max_does_not_store_zoom_past_it() {
        // #3353: the wheel past @setcam_origindistmax was kept in the zoom,
        // so the first clicks back in did not move the camera. The limit is
        // measured from where the avatar's own view puts the camera
        // (posFocusCam, LLAgentCamera::calcCameraPositionTargetGlobal), not
        // from the point looked at.
        let (mut cam, mut w, mut s, focus, origin) = rlva_alt_camera(4.0, "@setcam_origindistmax:5=n");
        assert!(cam.position.distance(origin) < 0.01);
        for _ in 0..12 {
            cam.scroll(1.0, false, false, &mut w.agent, &mut s);
            settle(&mut cam, &mut w, &s);
        }
        let at_limit = cam.position.distance(origin);
        assert!((at_limit - 5.0).abs() < 0.01, "held at the limit: {at_limit}");
        assert!((cam.position.distance(focus) - 9.0).abs() < 0.02, "5 m behind where it started");
        cam.scroll(-1.0, false, false, &mut w.agent, &mut s);
        settle(&mut cam, &mut w, &s);
        let closer = cam.position.distance(origin);
        assert!(closer < at_limit - 0.02, "one click in moves closer at once: {closer}");
    }

    #[test]
    fn rlva_origin_distance_leaves_the_zoom_of_the_avatar_view() {
        // The origin follows the zoom of the avatar's own view: the limit
        // holds an Alt camera, never that view.
        let (mut cam, mut w, mut s) = rlva_avatar_camera("@setcam_origindistmax:1=n");
        let start = cam.position.distance(rlva_head(&cam));
        for _ in 0..6 {
            cam.scroll(1.0, false, false, &mut w.agent, &mut s);
            settle(&mut cam, &mut w, &s);
        }
        let out = cam.position.distance(rlva_head(&cam));
        assert!(out > start + 3.0, "zoomed out past 1 m: {start} to {out}");
        assert!(cam.position.distance(rlva_view_origin(&cam, &w, &s)) < 0.01);
        cam.set_zoom_fraction(1.0);
        settle(&mut cam, &mut w, &s);
        assert!(cam.position.distance(rlva_head(&cam)) < out - 3.0, "the slider zooms back in");
    }

    #[test]
    fn rlva_distance_limits_leave_mouselook_at_the_eyes() {
        // #3982: a collar that "forces mouselook" limits the camera to 0 m
        // from the avatar. The Legacy Viewer applies the limit in the
        // third-person and follow views, from the head; mouselook keeps the
        // eyes. Aurora measured from the avatar's centre in every view.
        for command in ["@camdistmax:0=n", "@setcam_avdistmax:0=n"] {
            let (mut cam, mut w, s) = rlva_avatar_camera("@clear");
            cam.change_to_mouselook(&mut w.agent, &s, false);
            settle(&mut cam, &mut w, &s);
            assert!(cam.mouselook());
            let eyes = cam.position;
            rlva_command(&mut w, command);
            settle(&mut cam, &mut w, &s);
            assert!(cam.mouselook(), "{command}: mouselook stays");
            assert!(cam.position.distance(eyes) < 1e-4, "{command}: at the eyes");
            cam.change_to_default(&mut w.agent, &s);
            settle(&mut cam, &mut w, &s);
            assert!(!cam.mouselook());
            let head = rlva_head(&cam);
            assert!(cam.position.distance(head) < 1e-3, "{command}: third person sits at the head");
            assert!(head.z - w.agent.position.z > 0.5, "the head, not the hips");
            cam.change_to_mouselook(&mut w.agent, &s, false);
            settle(&mut cam, &mut w, &s);
            assert!(
                cam.mouselook() && cam.position.distance(eyes) < 1e-4,
                "{command}: and back to the eyes"
            );
        }
    }

    /// The avatar's own view, at rest, under `command`.
    fn rlva_avatar_camera(command: &str) -> (Camera, World, CameraSettings) {
        let s = CameraSettings::default();
        let mut w = world_at(Vec3::new(128.0, 128.0, 25.0));
        let mut cam = Camera::default();
        settle(&mut cam, &mut w, &s);
        rlva_command(&mut w, command);
        settle(&mut cam, &mut w, &s);
        (cam, w, s)
    }

    #[test]
    fn rlva_distance_max_stores_no_zoom_of_the_avatar_view_past_it() {
        // #3356: on the avatar's own view the wheel past @camdistmax was
        // kept in the zoom fraction, so the first clicks back in did not
        // move the camera.
        for command in ["@camdistmax:5=n", "@setcam_avdistmax:5=n"] {
            // the camera at rest between two clicks, or one frame only (a
            // spun wheel)
            for frames in [300, 1] {
                let (mut cam, mut w, mut s) = rlva_avatar_camera(command);
                let measure = |cam: &Camera, _: &World| cam.position.distance(rlva_head(cam));
                let start = measure(&cam, &w);
                assert!(start < 4.5, "{command}: inside the limit at first: {start}");
                for _ in 0..10 {
                    cam.scroll(1.0, false, false, &mut w.agent, &mut s);
                    for _ in 0..frames {
                        cam.update(&mut w, &s, &frame(1.0 / 60.0));
                    }
                }
                settle(&mut cam, &mut w, &s);
                let at_limit = measure(&cam, &w);
                assert!((at_limit - 5.0).abs() < 0.01, "{command}, {frames}: held at the limit: {at_limit}");
                cam.scroll(-1.0, false, false, &mut w.agent, &mut s);
                settle(&mut cam, &mut w, &s);
                let closer = measure(&cam, &w);
                assert!(
                    closer < at_limit - 0.4,
                    "{command}, {frames}: one click in moves closer at once: {closer}"
                );
                // and out again: up to the limit, with nothing behind it
                for _ in 0..3 {
                    cam.scroll(1.0, false, false, &mut w.agent, &mut s);
                    settle(&mut cam, &mut w, &s);
                }
                assert!((measure(&cam, &w) - 5.0).abs() < 0.01, "{command}, {frames}: back at the limit");
                cam.scroll(-1.0, false, false, &mut w.agent, &mut s);
                settle(&mut cam, &mut w, &s);
                let closer = measure(&cam, &w);
                assert!(closer < at_limit - 0.4, "{command}, {frames}: and in again: {closer}");
            }
        }
    }

    #[test]
    fn rlva_distance_min_stores_no_zoom_of_the_avatar_view_past_it() {
        // the same from the other side: the wheel in past @camdistmin
        for frames in [300, 1] {
            let (mut cam, mut w, mut s) = rlva_avatar_camera("@camdistmin:2=n");
            for _ in 0..12 {
                cam.scroll(-1.0, false, false, &mut w.agent, &mut s);
                for _ in 0..frames {
                    cam.update(&mut w, &s, &frame(1.0 / 60.0));
                    let distance = cam.position.distance(rlva_head(&cam));
                    assert!(distance > 1.999, "{frames}: outside the limit: {distance}");
                }
            }
            settle(&mut cam, &mut w, &s);
            assert!(!cam.mouselook());
            let at_limit = cam.position.distance(rlva_head(&cam));
            assert!((at_limit - 2.0).abs() < 0.01, "{frames}: held at the limit: {at_limit}");
            cam.scroll(1.0, false, false, &mut w.agent, &mut s);
            settle(&mut cam, &mut w, &s);
            let farther = cam.position.distance(rlva_head(&cam));
            assert!(farther > at_limit + 0.15, "{frames}: one click out moves away at once: {farther}");
        }
    }

    #[test]
    fn rlva_distance_limit_keeps_the_zoom_the_user_had_before_it() {
        // A limit that comes over a wider zoom and goes again gives that
        // zoom back, as in the Legacy Viewer; only the user's own wheel
        // gives it up, starting from the camera they see.
        let (mut cam, mut w, mut s) = rlva_avatar_camera("@clear");
        for _ in 0..6 {
            cam.scroll(1.0, false, false, &mut w.agent, &mut s);
            settle(&mut cam, &mut w, &s);
        }
        let own = cam.position.distance(rlva_head(&cam));
        assert!(own > 7.0, "zoomed out: {own}");
        rlva_command(&mut w, "@camdistmax:5=n");
        settle(&mut cam, &mut w, &s);
        assert!((cam.position.distance(rlva_head(&cam)) - 5.0).abs() < 0.01);
        // a click further out, and the Focus slider's way out, are refused
        cam.scroll(1.0, false, false, &mut w.agent, &mut s);
        cam.set_zoom_fraction(0.0);
        settle(&mut cam, &mut w, &s);
        rlva_command(&mut w, "@camdistmax:5=y");
        settle(&mut cam, &mut w, &s);
        let back = cam.position.distance(rlva_head(&cam));
        assert!((back - own).abs() < 0.01, "the user's zoom again: {back}");
        rlva_command(&mut w, "@camdistmax:5=n");
        settle(&mut cam, &mut w, &s);
        cam.scroll(-1.0, false, false, &mut w.agent, &mut s);
        settle(&mut cam, &mut w, &s);
        let closer = cam.position.distance(rlva_head(&cam));
        assert!(closer < 4.6, "one click in moves closer at once: {closer}");
        let keys = CameraKeys {
            zoom_out: 1.0,
            ..Default::default()
        };
        for _ in 0..20 {
            cam.apply_keys(keys, false, &mut w.agent, &s, 0.1);
            settle(&mut cam, &mut w, &s);
        }
        cam.scroll(-1.0, false, false, &mut w.agent, &mut s);
        settle(&mut cam, &mut w, &s);
        let closer = cam.position.distance(rlva_head(&cam));
        assert!(closer < 4.6, "the keys store nothing past the limit either: {closer}");
        rlva_command(&mut w, "@camdistmax:5=y");
        settle(&mut cam, &mut w, &s);
        let after = cam.position.distance(rlva_head(&cam));
        assert!((after - closer).abs() < 0.01, "the camera stays where the user left it: {after}");
    }

    #[test]
    fn rlva_one_distance_limit_holds_the_camera_at_a_time() {
        // calcCameraPositionTargetGlobal's table: with both an avatar and
        // an origin limit the origin's alone holds the camera, unless the
        // avatar's two limits are equal, which then holds it alone.
        let s = CameraSettings::default();
        let mut w = world_at(Vec3::new(128.0, 128.0, 25.0));
        let mut cam = Camera::default();
        settle(&mut cam, &mut w, &s);
        let origin = rlva_view_origin(&cam, &w, &s);
        let focus = cam.position + cam.forward() * 10.0;
        cam.alt_focus(focus, None, (cam.position, cam.forward()), &mut w.agent, &s);
        let mut s = s;
        settle(&mut cam, &mut w, &s);
        let to_head = cam.position.distance(rlva_head(&cam));
        assert!(to_head > 2.0, "the avatar is ahead of the camera: {to_head}");
        rlva_command(&mut w, "@setcam_avdistmax:1=n,setcam_origindistmax:3=n");
        for _ in 0..12 {
            cam.scroll(1.0, false, false, &mut w.agent, &mut s);
            settle(&mut cam, &mut w, &s);
        }
        assert!((cam.position.distance(origin) - 3.0).abs() < 0.01, "held by the origin limit");
        assert!(cam.position.distance(rlva_head(&cam)) > to_head, "the avatar limit is left out");
        assert!(cam.rlva_at_max && !cam.rlva_at_min);
        // the avatar's limits made equal: they alone hold the camera
        rlva_command(&mut w, "@setcam_avdistmin:1=n");
        settle(&mut cam, &mut w, &s);
        assert!(
            (cam.position.distance(rlva_head(&cam)) - 1.0).abs() < 0.01,
            "slammed to the avatar's distance"
        );
    }

    #[test]
    fn rlva_distance_max_wins_over_a_larger_min() {
        // LLAgentCamera::clampCameraPosition tests the maximum first
        let (cam, ..) = rlva_avatar_camera("@setcam_avdistmin:6=n,setcam_avdistmax:2=n");
        let distance = cam.position.distance(rlva_head(&cam));
        assert!((distance - 2.0).abs() < 0.01, "{distance}");
    }

    #[test]
    fn rlva_origin_distance_min_keeps_the_camera_off_its_origin() {
        // #3354: the camera is held 1 m from its origin, and a zoom back
        // toward the origin stores nothing behind the limit.
        let (mut cam, mut w, mut s, _, origin) = rlva_alt_camera(4.0, "@setcam_origindistmin:1=n");
        assert!((cam.position.distance(origin) - 1.0).abs() < 0.01, "pushed off the origin");
        for _ in 0..6 {
            cam.scroll(-1.0, false, false, &mut w.agent, &mut s);
            settle(&mut cam, &mut w, &s);
        }
        let ahead = cam.position.distance(origin);
        assert!(ahead > 1.5, "zooming in moves away from the origin: {ahead}");
        for _ in 0..30 {
            cam.scroll(1.0, false, false, &mut w.agent, &mut s);
            settle(&mut cam, &mut w, &s);
            let distance = cam.position.distance(origin);
            assert!(distance >= 0.999, "outside the limit: {distance}");
        }
        let at_limit = cam.position.distance(origin);
        assert!((at_limit - 1.0).abs() < 0.01, "back at the limit: {at_limit}");
        cam.scroll(-1.0, false, false, &mut w.agent, &mut s);
        settle(&mut cam, &mut w, &s);
        let farther = cam.position.distance(origin);
        assert!(farther > at_limit + 0.02, "one click in moves away at once: {farther}");
    }

    #[test]
    fn rlva_refuses_mouselook_up_front() {
        // #3357: the M key and the wheel entered mouselook, which the next
        // frame ended, the cursor taken in between.
        for (set, lift) in [
            ("@camdistmin:1=n", "@camdistmin:1=y"),
            ("@setcam_avdistmin:1=n", "@setcam_avdistmin:1=y"),
            ("@setcam_mouselook=n", "@setcam_mouselook=y"),
        ] {
            let mut s = CameraSettings::default();
            let mut w = world_at(Vec3::new(128.0, 128.0, 25.0));
            let mut cam = Camera::default();
            settle(&mut cam, &mut w, &s);
            rlva_command(&mut w, set);
            settle(&mut cam, &mut w, &s);
            cam.toggle_mouselook(&mut w.agent, &s);
            assert!(!cam.mouselook(), "{set}: the M key");
            for _ in 0..40 {
                cam.scroll(-1.0, false, false, &mut w.agent, &mut s);
                assert!(!cam.mouselook(), "{set}: the wheel");
                cam.update(&mut w, &s, &frame(1.0 / 60.0));
            }
            settle(&mut cam, &mut w, &s);
            assert!(cam.third_person() && cam.focus_on_avatar, "{set}: still behind the avatar");
            assert!(
                (cam.zoom_fraction - MIN_ZOOM_FRACTION).abs() < 1e-5,
                "{set}: the wheel stops at the closest zoom"
            );
            if set != "@setcam_mouselook=n" {
                let distance = cam.position.distance(w.agent.position);
                assert!(distance > 0.999, "{set}: held at the minimum distance: {distance}");
            }
            rlva_command(&mut w, lift);
            cam.update(&mut w, &s, &frame(1.0 / 60.0));
            cam.toggle_mouselook(&mut w.agent, &s);
            assert!(cam.mouselook(), "{lift}: mouselook is allowed again");
        }
    }

    #[test]
    fn rlva_forced_mode_reads_the_restrictions_of_its_own_message() {
        // "@setcam_mouselook=y,setcam_mode:mouselook=force" and its opposite
        // arrive between two frames: the mode follows the rules as they are.
        let s = CameraSettings::default();
        let mut w = world_at(Vec3::new(128.0, 128.0, 25.0));
        let mut cam = Camera::default();
        rlva_command(&mut w, "@setcam_mouselook=n");
        settle(&mut cam, &mut w, &s);
        rlva_command(&mut w, "@setcam_mouselook=y");
        cam.read_rlva(&w.rlva);
        cam.change_to_mouselook(&mut w.agent, &s, false);
        assert!(cam.mouselook(), "lifted, then forced");
        cam.change_to_default(&mut w.agent, &s);
        settle(&mut cam, &mut w, &s);
        rlva_command(&mut w, "@setcam_avdistmin:2=n");
        cam.read_rlva(&w.rlva);
        cam.change_to_mouselook(&mut w.agent, &s, false);
        assert!(!cam.mouselook(), "restricted, then forced");
    }

    #[test]
    fn rlva_offsets_keep_the_wheel_and_key_zoom_steady() {
        // #3372: the zoom was measured on the user's offsets while the
        // camera was placed with RLVa's, each step off by their ratio.
        let step = 2f32.sqrt().sqrt();
        let own = CameraSettings::default().camera_offset().length();
        for (command, rest) in [
            ("@setcam_eyeoffset:-6/0/1=n", 37f32.sqrt()),
            ("@setcam_eyeoffsetscale:2.5=n", own * 2.5),
            ("@setcam_eyeoffset:-1/0/0.5=n,setcam_eyeoffsetscale:0.5=n", 1.25f32.sqrt() * 0.5),
            ("@setcam_focusoffset:2/0/1=n", own),
        ] {
            let mut s = CameraSettings::default();
            let mut w = world_at(Vec3::new(128.0, 128.0, 25.0));
            let mut cam = Camera::default();
            settle(&mut cam, &mut w, &s);
            rlva_command(&mut w, command);
            settle(&mut cam, &mut w, &s);
            assert!(
                (cam.target_distance - rest).abs() < 0.01,
                "{command}: placed with RLVa's offsets: {}",
                cam.target_distance
            );
            for clicks in 1..=2 {
                cam.scroll(1.0, false, false, &mut w.agent, &mut s);
                settle(&mut cam, &mut w, &s);
                let ratio = cam.target_distance / rest;
                assert!(
                    (ratio - step.powi(clicks)).abs() < 0.01,
                    "{command}: {clicks} click(s) out: {ratio}"
                );
            }
            cam.scroll(-2.0, false, false, &mut w.agent, &mut s);
            settle(&mut cam, &mut w, &s);
            assert!((cam.target_distance - rest).abs() < 0.01, "{command}: two clicks back in");
            let keys = CameraKeys {
                zoom_in: 1.0,
                ..Default::default()
            };
            cam.apply_keys(keys, false, &mut w.agent, &s, 0.1);
            settle(&mut cam, &mut w, &s);
            let ratio = cam.target_distance / rest;
            assert!((ratio - 0.9).abs() < 0.01, "{command}: a tenth closer by the keys: {ratio}");
        }
    }

    #[test]
    fn rlva_preset_lock_keeps_the_offsets_from_the_wheel() {
        let mut s = CameraSettings::default();
        let mut w = world_at(Vec3::new(128.0, 128.0, 25.0));
        let mut cam = Camera::default();
        settle(&mut cam, &mut w, &s);
        assert!(cam.scroll(1.0, false, true, &mut w.agent, &mut s), "Shift + wheel raises the focus");
        assert!(cam.scroll(1.0, true, false, &mut w.agent, &mut s), "Ctrl + wheel raises the camera");
        let own = s.clone();
        // one offset held: the two others are the user's, and locked
        rlva_command(&mut w, "@setcam_eyeoffset:-4/0/1=n");
        settle(&mut cam, &mut w, &s);
        let view = (cam.position, cam.target);
        assert!(!cam.scroll(1.0, false, true, &mut w.agent, &mut s));
        assert!(!cam.scroll(1.0, true, false, &mut w.agent, &mut s));
        settle(&mut cam, &mut w, &s);
        assert_eq!(s, own);
        assert_eq!((cam.position, cam.target), view);
        rlva_command(&mut w, "@setcam_eyeoffset:-4/0/1=y");
        settle(&mut cam, &mut w, &s);
        assert!(cam.scroll(1.0, false, true, &mut w.agent, &mut s), "the user's again once released");
    }

    #[test]
    fn on_avatar_only_for_the_settled_view_a_reset_would_not_move() {
        let s = CameraSettings::default();
        let mut w = world_at(Vec3::new(128.0, 128.0, 25.0));
        let mut cam = Camera::default();
        settle(&mut cam, &mut w, &s);
        assert!(cam.on_avatar(), "the settled view behind the avatar");
        cam.orbit_yaw = 0.5;
        assert!(!cam.on_avatar(), "orbited round the avatar");
        cam.orbit_yaw = 0.0;
        cam.zoom_fraction = 2.0;
        assert!(!cam.on_avatar(), "zoomed from the settings' framing");
        cam.zoom_fraction = 1.0;
        cam.pitch = 0.2;
        assert!(!cam.on_avatar(), "pitched");
        cam.toggle_mouselook(&mut w.agent, &s);
        settle(&mut cam, &mut w, &s);
        assert!(!cam.on_avatar(), "mouselook: Escape leaves it by resetting");
        cam.toggle_mouselook(&mut w.agent, &s);
        settle(&mut cam, &mut w, &s);
        let focus = Vec3::new(135.0, 130.0, 27.0);
        cam.alt_focus(focus, None, (cam.position, cam.forward()), &mut w.agent, &s);
        settle(&mut cam, &mut w, &s);
        assert!(!cam.on_avatar(), "focused on a point off the avatar");
        cam.handle_reset_view(&mut w.agent, &s);
        settle(&mut cam, &mut w, &s);
        assert!(cam.on_avatar(), "the reset put it back on the avatar");
    }

    #[test]
    fn walking_off_a_tilt_leaves_the_view_on_the_avatar() {
        let s = CameraSettings::default();
        let mut w = world_at(Vec3::new(128.0, 128.0, 25.0));
        let mut cam = Camera::default();
        settle(&mut cam, &mut w, &s);
        assert!(cam.on_avatar(), "the settled view behind the avatar");
        cam.pitch = 0.4;
        assert!(!cam.on_avatar(), "tilted away from the avatar view");
        // Walking calls reset_view every frame (movement keys), which
        // only fades the pitch by a factor: after 3 s at 60 FPS a
        // residue is still there, but so far below the tolerance that
        // it moves the eye by well under a millimetre — settled.
        for _ in 0..180 {
            cam.dt = 1.0 / 60.0;
            cam.reset_view(&mut w.agent, &s, true, false, true, false);
        }
        assert!(
            cam.pitch > 0.0 && cam.pitch.abs() <= ON_AVATAR_TOLERANCE,
            "pitch faded to a residue, not zero: {}",
            cam.pitch
        );
        assert!(cam.on_avatar(), "the walked-off tilt is within tolerance");
    }

    #[test]
    fn leaving_mouselook_eases_before_the_view_is_on_the_avatar() {
        let s = CameraSettings::default();
        let mut w = world_at(Vec3::new(128.0, 128.0, 25.0));
        let mut cam = Camera::default();
        settle(&mut cam, &mut w, &s);
        assert!(cam.on_avatar(), "settled behind the avatar");
        cam.toggle_mouselook(&mut w.agent, &s);
        settle(&mut cam, &mut w, &s);
        assert!(!cam.on_avatar(), "in mouselook");
        // Leaving mouselook starts the boom at the head with no animation
        // running; the distance (and the smoothing behind it) ease out over
        // the following frames, so the view is not settled yet.
        cam.toggle_mouselook(&mut w.agent, &s);
        assert!(!cam.on_avatar(), "the new boom target is not computed yet");
        cam.update(&mut w, &s, &frame(1.0 / 60.0));
        assert!(!cam.on_avatar(), "still easing out of the head");
        settle(&mut cam, &mut w, &s);
        assert!(cam.on_avatar(), "eased out and settled");
    }

    /// The simulator's wall pulls the camera in and lets it out again as the
    /// avatar walks away: nobody moved that camera, so Escape has nothing to
    /// recentre and stops the walk at once.
    #[test]
    fn a_wall_holding_the_camera_back_leaves_the_view_on_the_avatar() {
        let s = constrained();
        for wall in [false, true] {
            let mut w = world_at(Vec3::new(128.0, 128.0, 25.0));
            let mut cam = Camera::default();
            settle(&mut cam, &mut w, &s);
            let rest = cam.current_distance;
            if wall {
                // 1.5 m behind the avatar, facing it
                cam.set_collide_plane(Vec4::new(1.0, 0.0, 0.0, 126.5), &s);
                settle(&mut cam, &mut w, &s);
                assert!(cam.current_distance < rest - 0.5, "the wall pulls the camera in");
                assert!(cam.on_avatar(), "standing by the wall");
            }
            let mut unsettled = Vec::new();
            for i in 0..180 {
                w.agent.position.x += 3.2 / 60.0;
                cam.update(&mut w, &s, &frame(1.0 / 60.0));
                assert!(cam.anim.is_none() && cam.settled_except_animation(), "nobody moved the camera");
                if !cam.on_avatar() {
                    unsettled.push(i);
                }
            }
            assert!((cam.current_distance - rest).abs() < 0.01, "back at its distance");
            assert!(
                unsettled.is_empty(),
                "wall: {wall}, off the avatar for {} frames of 60 a second, {:?} to {:?}",
                unsettled.len(),
                unsettled.first(),
                unsettled.last()
            );
        }
    }

    #[test]
    fn leaving_mouselook_is_off_the_avatar_until_the_distance_is_reached() {
        let s = constrained();
        let mut w = world_at(Vec3::new(128.0, 128.0, 25.0));
        let mut cam = Camera::default();
        settle(&mut cam, &mut w, &s);
        let rest = cam.current_distance;
        cam.toggle_mouselook(&mut w.agent, &s);
        settle(&mut cam, &mut w, &s);
        cam.toggle_mouselook(&mut w.agent, &s);
        let mut easing = 0;
        for _ in 0..180 {
            cam.update(&mut w, &s, &frame(1.0 / 60.0));
            let reached = (cam.current_distance - rest).abs() <= ON_AVATAR_TOLERANCE;
            assert_eq!(cam.on_avatar(), reached, "{} m of {rest}", cam.current_distance);
            easing += usize::from(!reached);
        }
        assert!(easing > 10, "the camera eases out of the head: {easing} frames");
    }

    #[test]
    fn leaving_mouselook_onto_a_sit_camera_is_on_the_avatar() {
        let s = CameraSettings::default();
        let mut w = hover_world(true);
        let mut cam = Camera::default();
        settle(&mut cam, &mut w, &s);
        let avatar = w.objects.index_of_uuid(&w.agent_id).unwrap();
        let seat = w.objects.parent_of(w.objects.get(avatar).unwrap()).unwrap();
        let seat_id = w.objects.get(seat).unwrap().full_id;
        cam.on_sit_response(seat_id, Vec3::new(-4.0, 0.0, 2.0), Vec3::Z, false);
        settle(&mut cam, &mut w, &s);
        cam.toggle_mouselook(&mut w.agent, &s);
        settle(&mut cam, &mut w, &s);
        assert!(!cam.on_avatar(), "in mouselook");
        cam.toggle_mouselook(&mut w.agent, &s);
        settle(&mut cam, &mut w, &s);
        assert!(cam.sit_camera_active(), "the seat's camera holds the view");
        assert!(cam.on_avatar(), "no boom to wait for on the seat's camera");
    }

    #[test]
    fn the_view_is_on_the_avatar_while_the_avatar_turns() {
        let s = CameraSettings::default();
        let mut w = world_at(Vec3::new(128.0, 128.0, 25.0));
        let mut cam = Camera::default();
        settle(&mut cam, &mut w, &s);
        assert!(cam.on_avatar(), "settled behind the avatar");
        // A pilot turns the avatar continuously; the smoothed eye trails
        // the turning goal by more than the tolerance, but the view is
        // still the settled one behind the avatar, so Escape can cancel.
        for _ in 0..120 {
            w.agent.yaw += 0.03;
            cam.update(&mut w, &s, &frame(1.0 / 60.0));
            assert!(cam.on_avatar(), "still on the avatar while it turns");
        }
    }

    #[test]
    fn a_sit_camera_clears_the_pending_distance_from_leaving_mouselook() {
        let s = CameraSettings::default();
        let mut w = hover_world(true);
        let mut cam = Camera::default();
        settle(&mut cam, &mut w, &s);
        let avatar = w.objects.index_of_uuid(&w.agent_id).unwrap();
        let seat = w.objects.parent_of(w.objects.get(avatar).unwrap()).unwrap();
        let seat_id = w.objects.get(seat).unwrap().full_id;
        cam.on_sit_response(seat_id, Vec3::new(-4.0, 0.0, 2.0), Vec3::Z, false);
        cam.on_sit_response(seat_id, Vec3::ZERO, Vec3::ZERO, false);
        settle(&mut cam, &mut w, &s);
        assert!(cam.sit_camera_active(), "the seat's camera holds the view");
        // As leaving mouselook onto this seat leaves it: the boom frame
        // never runs, so the sit camera itself must clear the pending flag.
        cam.distance_target_pending = true;
        settle(&mut cam, &mut w, &s);
        assert!(!cam.distance_target_pending, "the sit camera settles the pending distance");
    }

    #[test]
    fn a_reset_glide_is_settled_except_for_its_animation() {
        let s = CameraSettings::default();
        let mut w = world_at(Vec3::new(128.0, 128.0, 25.0));
        let mut cam = Camera::default();
        settle(&mut cam, &mut w, &s);
        let focus = Vec3::new(135.0, 130.0, 27.0);
        cam.alt_focus(focus, None, (cam.position, cam.forward()), &mut w.agent, &s);
        settle(&mut cam, &mut w, &s);
        cam.handle_reset_view(&mut w.agent, &s);
        assert!(!cam.on_avatar(), "the reset glide is running");
        // The pose configuration is already the reset pose while the
        // glide (and the boom/smoothing catch-up behind it) is still
        // running: settled except for the transition, which Escape must
        // not restart.
        let mut gliding = false;
        for _ in 0..60 {
            cam.update(&mut w, &s, &frame(1.0 / 60.0));
            if cam.settled_except_animation() {
                gliding = cam.anim.is_some();
                break;
            }
        }
        assert!(gliding, "settled except for the still-running reset glide");
        settle(&mut cam, &mut w, &s);
        assert!(cam.on_avatar(), "landed and settled");
    }

    #[test]
    fn a_settled_scripted_camera_is_on_the_avatar_after_a_reset() {
        let s = CameraSettings::default();
        let mut w = world_at(Vec3::new(128.0, 128.0, 25.0));
        let mut cam = Camera::default();
        script(&mut w, Uuid::from_u128(123), vec![(12, 1.0), (7, 6.0)]);
        settle(&mut cam, &mut w, &s);
        assert_eq!(cam.mode, CameraMode::Follow);
        assert!(cam.on_avatar(), "settled at the scripted pose");
        let focus = Vec3::new(135.0, 130.0, 27.0);
        cam.alt_focus(focus, None, (cam.position, cam.forward()), &mut w.agent, &s);
        settle(&mut cam, &mut w, &s);
        assert!(!cam.on_avatar(), "alt camera off the avatar");
        cam.handle_reset_view(&mut w.agent, &s);
        settle(&mut cam, &mut w, &s);
        assert_eq!(cam.mode, CameraMode::Follow, "the reset returns to the scripted camera");
        assert!(cam.on_avatar(), "the reset settled back at the scripted pose");
        // Displayed displaced from the raw scripted eye by the display
        // constraints (terrain raise, draw-distance clamp, an RLVa
        // distance limit): the settled check must not compare against
        // that raw eye, or it would never settle at ground level or
        // under a limit, neither of which a reset changes.
        cam.position.z += 0.5;
        cam.position.x -= 2.0;
        assert!(
            cam.position.distance(cam.follow.eye) > 0.4,
            "the displayed eye is displaced from the raw scripted one"
        );
        assert!(cam.on_avatar(), "settled at the constrained scripted pose");
    }

    #[test]
    fn alt_camera_overrides_script_and_reset_restores_it() {
        let s = CameraSettings::default();
        let mut w = world_at(Vec3::new(128.0, 128.0, 25.0));
        let mut cam = Camera::default();
        script(&mut w, Uuid::from_u128(123), vec![(12, 1.0), (7, 6.0)]);
        settle(&mut cam, &mut w, &s);
        let focus = Vec3::new(135.0, 130.0, 27.0);
        cam.alt_focus(focus, None, (cam.position, cam.forward()), &mut w.agent, &s);
        settle(&mut cam, &mut w, &s);
        assert!(!cam.focus_on_avatar);
        assert!(cam.target.distance(focus) < 0.001);
        cam.handle_reset_view(&mut w.agent, &s);
        settle(&mut cam, &mut w, &s);
        assert!(cam.focus_on_avatar);
        assert_eq!(cam.mode, CameraMode::Follow);
        assert!(cam.target.distance(focus) > 2.0);
    }

    #[test]
    fn teleport_restarts_unlocked_follow_at_the_arriving_avatar() {
        let s = CameraSettings::default();
        let mut w = world_at(Vec3::new(128.0, 128.0, 25.0));
        let mut cam = Camera::default();
        script(&mut w, Uuid::from_u128(123), vec![(12, 1.0), (7, 6.0)]);
        settle(&mut cam, &mut w, &s);
        w.agent.position = Vec3::new(128.0, 128.0, 2100.0);
        cam.on_teleport_arrival(&s, false);
        cam.update(&mut w, &s, &frame(1.0 / 60.0));
        assert!(cam.position.distance(w.agent.position) < 10.0);
        assert!(cam.target.distance(w.agent.position) < 3.0);
    }

    /// A camera rolled with the roll keys comes back level on arrival, as
    /// resetView's resetCameraRoll does; a teleport inside the region with
    /// the switch off leaves it as it is. Issue #5384: a teleport home
    /// levelled it before it left, and no longer resets the view.
    #[test]
    fn teleport_arrival_levels_a_rolled_camera() {
        let off = CameraSettings {
            reset_on_teleport: false,
            ..Default::default()
        };
        let on = CameraSettings::default();
        let mut cam = Camera {
            roll: 0.4,
            ..Default::default()
        };
        assert!(cam.flycam.is_none() && cam.flycam_lens.is_none());
        assert!(!cam.on_teleport_arrival(&off, true));
        assert_eq!(cam.roll, 0.4);
        assert!(cam.on_teleport_arrival(&on, true));
        assert_eq!(cam.roll, 0.0);
        cam.roll = -0.3;
        assert!(cam.on_teleport_arrival(&off, false));
        assert_eq!(cam.roll, 0.0);
        // a Director's track gives back a level camera when it lets go
        cam.roll = 0.2;
        cam.set_track_view(Some(track::Pose::from_angles(Vec3::ZERO, 0.0, 0.0, 0.5, 1.0)));
        assert!(cam.on_teleport_arrival(&on, false));
        cam.set_track_view(None);
        assert_eq!(cam.roll, 0.0);
    }

    /// A camera saved to be given back later (the appearance editor's, VR's)
    /// holding a tilted flycam: the flycam's own up, not `roll`, tilts the
    /// view, so the arrival it takes must end the flycam for the copy to
    /// come back level (clear_flycam; the levelling of `roll` itself is
    /// teleport_arrival_levels_a_rolled_camera's).
    #[test]
    fn a_saved_camera_flycam_ends_on_arrival() {
        let s = CameraSettings::default();
        let mut w = world_at(Vec3::new(128.0, 128.0, 25.0));
        let mut cam = Camera::default();
        settle(&mut cam, &mut w, &s);
        cam.roll = 0.4;
        cam.start_flycam(&s, false);
        let mut saved = cam.clone();
        let tilt = |c: &Camera| c.view_up().dot(c.forward().cross(Vec3::Z).normalize_or_zero());
        assert!(tilt(&saved).abs() > 0.1);
        assert!(saved.on_teleport_arrival(&s, false));
        assert!(saved.flycam.is_none() && saved.flycam_lens.is_none());
        assert_eq!(saved.roll, 0.0);
        assert!(tilt(&saved).abs() < 1e-5);
    }

    /// FSResetCameraOnTP off (issue #2828): a teleport inside the region
    /// (process_teleport_local) leaves the camera where it is; one to
    /// another region (TELEPORT_START_ARRIVAL's resetView) brings it back.
    #[test]
    fn return_after_teleporting_off_keeps_the_camera_inside_the_region() {
        let off = CameraSettings {
            reset_on_teleport: false,
            ..Default::default()
        };
        let on = CameraSettings::default();
        let mut w = world_at(Vec3::new(128.0, 128.0, 25.0));
        let mut cam = Camera::default();
        settle(&mut cam, &mut w, &off);
        let focus = Vec3::new(135.0, 130.0, 27.0);
        cam.alt_focus(focus, None, (cam.position, cam.forward()), &mut w.agent, &off);
        settle(&mut cam, &mut w, &off);
        let view = (cam.position, cam.target);
        // off, inside the region: the alt-camera stays on its point
        w.agent.position = Vec3::new(40.0, 200.0, 30.0);
        cam.on_teleport_arrival(&off, true);
        settle(&mut cam, &mut w, &off);
        assert!(!cam.focus_on_avatar);
        assert!(cam.position.distance(view.0) < 0.01, "{:?} moved from {:?}", cam.position, view.0);
        assert!(cam.target.distance(view.1) < 0.01);
        // the flycam keeps flying
        let flight = crate::joystick::flycam::Flycam::from_view(view.0, view.1, Vec3::Z, 0.8);
        cam.flycam = Some(flight);
        cam.on_teleport_arrival(&off, true);
        assert!(cam.flycam.is_some());
        cam.flycam = None;
        // off, another region: back on the avatar
        cam.on_teleport_arrival(&off, false);
        settle(&mut cam, &mut w, &off);
        assert!(cam.focus_on_avatar);
        assert!(cam.target.distance(w.agent.position) < 3.0);
        // off, a camera on the avatar follows it inside the region
        w.agent.position = Vec3::new(200.0, 60.0, 28.0);
        cam.on_teleport_arrival(&off, true);
        cam.update(&mut w, &off, &frame(1.0 / 60.0));
        assert!(cam.target.distance(w.agent.position) < 3.0);
        // on, inside the region: back on the avatar too
        cam.alt_focus(focus, None, (cam.position, cam.forward()), &mut w.agent, &on);
        settle(&mut cam, &mut w, &on);
        assert!(!cam.focus_on_avatar);
        cam.flycam = Some(flight);
        cam.on_teleport_arrival(&on, true);
        settle(&mut cam, &mut w, &on);
        assert!(cam.focus_on_avatar && cam.flycam.is_none());
        assert!(cam.target.distance(w.agent.position) < 3.0);
    }

    #[test]
    fn scripted_coincident_and_vertical_focus_produce_finite_views() {
        let mut cam = Camera {
            position: Vec3::new(128.0, 128.0, 25.0),
            ..Default::default()
        };
        for target in [cam.position, cam.position + Vec3::Z, cam.position - Vec3::Z] {
            cam.target = target;
            let view = cam.view();
            assert!(view.is_finite());
            assert!((view.determinant() - 1.0).abs() < 0.001);
        }
    }

    #[test]
    fn killing_script_source_exposes_previous_source_and_logout_clears_it() {
        let s = CameraSettings::default();
        let mut w = world_at(Vec3::new(128.0, 128.0, 25.0));
        w.agent_id = crate::demo::DEMO_AGENT;
        let mut cam = Camera::default();
        for ev in crate::demo::sit_events(250) {
            if let aurora_net::NetEvent::ObjectUpdates { handle, .. } = &ev {
                w.main_region = Some(*handle);
            }
            w.apply(ev);
        }
        let source = w
            .objects
            .iter()
            .find(|(_, o)| !o.is_avatar())
            .map(|(_, o)| (o.full_id, o.key))
            .expect("seat");
        let previous = Uuid::from_u128(123);
        let handle = w.main_region.expect("region");
        for (object, distance) in [(previous, 6.0), (source.0, 9.0)] {
            w.apply(aurora_net::NetEvent::SetFollowCam {
                handle,
                object,
                properties: vec![(12, 1.0), (7, distance)],
            });
        }
        settle(&mut cam, &mut w, &s);
        assert_eq!(cam.follow.distance, 9.0);
        w.apply(aurora_net::NetEvent::ObjectsKilled {
            handle,
            local_ids: vec![source.1.local_id],
        });
        settle(&mut cam, &mut w, &s);
        assert_eq!(cam.follow.distance, 6.0);
        w.reset();
        assert!(w.scripted_camera.active().is_none());
    }

    #[test]
    fn rear_view_sits_behind_and_above_the_avatar() {
        let s = CameraSettings::default();
        let mut w = world_at(Vec3::new(128.0, 128.0, 25.0));
        let mut cam = Camera::default();
        settle(&mut cam, &mut w, &s);
        // CameraOffsetRearView (-3, 0, 0.75) above the 1 m head offset
        assert!(cam.position.distance(Vec3::new(125.0, 128.0, 26.75)) < 0.01, "{:?}", cam.position);
        // FocusOffsetRearView (1, 0, 1)
        assert!(cam.target.distance(Vec3::new(129.0, 128.0, 26.0)) < 0.01, "{:?}", cam.target);
    }

    /// Seated on an object that sets no seat camera, the rear view is behind
    /// the avatar on its seat, wherever it stood before sitting.
    #[test]
    fn seated_rear_view_goes_with_the_seat() {
        let s = CameraSettings::default();
        let stood = Vec3::new(132.0, 126.0, 32.9);
        let mut w = world_at(stood);
        w.agent_id = crate::demo::DEMO_AGENT;
        for frame in [250, 300] {
            // (the seat camera of the SitResponse is not given to the camera)
            for event in crate::demo::sit_events(frame) {
                if let aurora_net::NetEvent::ObjectUpdates { handle, .. } = &event {
                    w.main_region = Some(*handle);
                }
                w.apply(event);
            }
        }
        let mut cam = Camera::default();
        settle(&mut cam, &mut w, &s);
        let seated = Scene::seated_agent_position(&w, Instant::now()).expect("seated");
        assert!(seated.distance(stood) > 5.0, "{seated:?}");
        // CameraOffsetRearView (-3, 0, 0.75) and FocusOffsetRearView (1, 0, 1),
        // without the head offset of a standing avatar
        assert!((cam.position.distance(seated) - 3.09).abs() < 0.05, "{:?}", cam.position);
        assert!((cam.target.distance(seated) - 1.41).abs() < 0.05, "{:?}", cam.target);
    }

    /// process_avatar_sit_response: a sit the simulator answers with the
    /// autopilot walk leaves the agent facing SitRotation (stopAutoPilot's
    /// resetAxes) before the seat takes the heading, so the rear view, and
    /// Escape, are behind the avatar as it sits rather than behind where it
    /// faced when it asked to sit (a car entered from its side). Without the
    /// walk the heading of before stays, as there.
    #[test]
    fn a_sit_answered_with_the_autopilot_puts_the_rear_view_behind_the_seat() {
        let s = CameraSettings::default();
        for auto_pilot in [false, true] {
            let mut w = world_at(Vec3::new(132.0, 126.0, 32.9));
            w.agent_id = crate::demo::DEMO_AGENT;
            // facing +X, the side of the `sit-side` seat, which faces +Y; a
            // little pitch, which the walk's end levels
            w.agent.yaw = 0.0;
            w.agent.pitch = 0.2;
            for frame in [250, 300] {
                for mut event in crate::camera::demo::sit_events("sit-side", frame) {
                    match &mut event {
                        aurora_net::NetEvent::ObjectUpdates { handle, .. } => w.main_region = Some(*handle),
                        aurora_net::NetEvent::SitResponse { auto_pilot: a, .. } => *a = auto_pilot,
                        _ => {}
                    }
                    w.apply(event);
                }
            }
            let mut cam = Camera::default();
            settle(&mut cam, &mut w, &s);
            let behind = |cam: &Camera, w: &World| {
                let seated = Scene::seated_agent_position(w, Instant::now()).expect("seated");
                (seated - cam.position).truncate().normalize()
            };
            let expected = if auto_pilot { std::f32::consts::FRAC_PI_2 } else { 0.0 };
            let facing = glam::Vec2::new(expected.cos(), expected.sin());
            assert!(
                behind(&cam, &w).dot(facing) > 0.99,
                "autopilot {auto_pilot}: {:?}",
                behind(&cam, &w)
            );
            assert!((w.agent.yaw - expected).abs() < 0.01, "autopilot {auto_pilot}: yaw {}", w.agent.yaw);
            assert_eq!(w.agent.pitch == 0.0, auto_pilot, "autopilot {auto_pilot}: pitch {}", w.agent.pitch);
            // Escape (LLAgentCamera::resetView) keeps the heading
            cam.reset_view(&mut w.agent, &s, true, false, false, false);
            settle(&mut cam, &mut w, &s);
            assert!(behind(&cam, &w).dot(facing) > 0.99, "autopilot {auto_pilot} after Escape");
        }
    }

    /// Sitting on another linkset while seated is a new sit (getOffObject,
    /// then sitOnObject's setupSitCamera): the new seat starts from the
    /// world heading the agent has then, the sit's facing when the answer
    /// asked for the walk, not from the heading inside the old seat.
    #[test]
    fn another_seat_starts_from_the_heading_of_the_moment() {
        use std::f32::consts::{FRAC_PI_2, PI};
        let s = CameraSettings::default();
        for auto_pilot in [false, true] {
            let mut w = world_at(Vec3::new(132.0, 126.0, 32.9));
            w.agent_id = crate::demo::DEMO_AGENT;
            w.agent.yaw = 0.0;
            let mut second = None;
            let mut me = None;
            for frame in [250, 300] {
                for event in crate::camera::demo::sit_events("sit-side", frame) {
                    if let aurora_net::NetEvent::ObjectUpdates { handle, objects } = &event {
                        w.main_region = Some(*handle);
                        if let Some(seat) = objects.iter().find(|o| o.local_id == 950) {
                            // a second seat, half a turn round, a little away
                            let mut o = seat.clone();
                            o.local_id = 960;
                            o.full_id = Uuid::from_u128(960);
                            o.rotation = Quat::from_rotation_z(PI);
                            o.position += Vec3::new(2.0, 0.0, 0.0);
                            second = Some(aurora_net::NetEvent::ObjectUpdates {
                                handle: *handle,
                                objects: vec![o],
                            });
                        }
                        if let Some(o) = objects.iter().find(|o| o.full_id == crate::demo::DEMO_AGENT) {
                            let mut o = o.clone();
                            o.parent_id = 960;
                            me = Some(aurora_net::NetEvent::ObjectUpdates {
                                handle: *handle,
                                objects: vec![o],
                            });
                        }
                    }
                    w.apply(event);
                }
            }
            let mut cam = Camera::default();
            settle(&mut cam, &mut w, &s);
            assert!((w.agent.yaw - FRAC_PI_2).abs() < 0.01, "first seat: {}", w.agent.yaw);
            w.apply(second.expect("second seat"));
            w.apply(aurora_net::NetEvent::SitResponse {
                object: Uuid::from_u128(960),
                camera_eye: Vec3::ZERO,
                camera_at: Vec3::ZERO,
                force_mouselook: false,
                auto_pilot,
                sit_rotation: Quat::from_rotation_z(PI),
            });
            // frames on the old seat before the simulator moves us
            settle(&mut cam, &mut w, &s);
            w.apply(me.expect("seated update"));
            settle(&mut cam, &mut w, &s);
            let expected = if auto_pilot { PI } else { FRAC_PI_2 };
            let facing = glam::Vec2::new(expected.cos(), expected.sin());
            let yaw = glam::Vec2::new(w.agent.yaw.cos(), w.agent.yaw.sin());
            assert!(yaw.dot(facing) > 0.999, "autopilot {auto_pilot}: yaw {}", w.agent.yaw);
            let seated = Scene::seated_agent_position(&w, Instant::now()).expect("seated");
            let behind = (seated - cam.position).truncate().normalize();
            assert!(behind.dot(facing) > 0.99, "autopilot {auto_pilot}: {behind:?}");
        }
    }

    /// process_avatar_sit_response walks to a known seat only, and not when
    /// we already sit on that linkset: the heading stays, and a running walk
    /// or selection turn is not replaced (`World::sit_walk`, which the app
    /// reads to stop them).
    #[test]
    fn the_sit_facing_needs_a_known_seat_and_another_linkset() {
        let mut w = world_at(Vec3::new(132.0, 126.0, 32.9));
        w.agent_id = crate::demo::DEMO_AGENT;
        w.agent.yaw = 0.0;
        let answer = |object| aurora_net::NetEvent::SitResponse {
            object,
            camera_eye: Vec3::ZERO,
            camera_at: Vec3::ZERO,
            force_mouselook: false,
            auto_pilot: true,
            sit_rotation: Quat::from_rotation_z(2.0),
        };
        assert!(!w.sit_walk(Uuid::from_u128(0xdead), true), "an unknown seat");
        w.apply(answer(Uuid::from_u128(0xdead)));
        assert_eq!(w.agent.yaw, 0.0, "an unknown seat");
        for frame in [250, 300] {
            for event in crate::camera::demo::sit_events("sit-side", frame) {
                if let aurora_net::NetEvent::ObjectUpdates { handle, .. } = &event {
                    w.main_region = Some(*handle);
                }
                w.apply(event);
            }
        }
        let seated = w.agent.yaw;
        assert!(w.agent.seated);
        assert!((seated - std::f32::consts::FRAC_PI_2).abs() < 0.01, "{seated}");
        assert!(!w.sit_walk(Uuid::from_u128(951), true), "already sitting on that linkset");
        assert!(!w.sit_walk(crate::demo::action_id(950), false), "no walk asked");
        // the linked child of the same seat
        w.apply(answer(Uuid::from_u128(951)));
        assert_eq!(w.agent.yaw, seated, "already sitting on that linkset");
    }

    /// LLAgentCamera::updateCamera: seated in mouselook the view's up is the
    /// avatar's, so it banks and pitches with a vehicle; in third person and
    /// standing it stays the world's.
    #[test]
    fn seated_mouselook_banks_with_the_vehicle() {
        let mut world = hover_world(true);
        let settings = CameraSettings::default();
        let mut camera = Camera::default();
        settle(&mut camera, &mut world, &settings);
        let seat = world
            .objects
            .iter()
            .find(|(_, o)| !o.is_avatar() && o.parent_id == 0)
            .map(|(idx, _)| idx)
            .unwrap();
        let banked = Quat::from_rotation_z(0.6) * Quat::from_rotation_x(0.5);
        world.objects.get_mut(seat).unwrap().rotation = banked;
        world.objects.settle(seat);
        camera.update(&mut world, &settings, &frame(1.0 / 60.0));
        assert!(camera.view_up().abs_diff_eq(Vec3::Z, 1e-5), "third person keeps the world's up");
        camera.change_to_mouselook(&mut world.agent, &settings, false);
        camera.update(&mut world, &settings, &frame(1.0 / 60.0));
        let index = world.objects.index_of_uuid(&world.agent_id).unwrap();
        let (_, rotation, _) = Scene::object_transform_unshifted(&world, index, Instant::now()).unwrap();
        let up = rotation * Vec3::Z;
        assert!(up.angle_between(Vec3::Z) > 0.3, "the seat is banked");
        assert!(camera.view_up().abs_diff_eq(up, 1e-4), "{:?} vs {up:?}", camera.view_up());
        // the vehicle turns and banks the other way: the view follows it
        let turned = Quat::from_rotation_z(-0.9) * Quat::from_rotation_x(-0.4);
        world.objects.get_mut(seat).unwrap().rotation = turned;
        world.objects.settle(seat);
        camera.update(&mut world, &settings, &frame(1.0 / 60.0));
        let (_, rotation, _) = Scene::object_transform_unshifted(&world, index, Instant::now()).unwrap();
        assert!(camera.view_up().abs_diff_eq(rotation * Vec3::Z, 1e-4));
        camera.change_to_default(&mut world.agent, &settings);
        camera.update(&mut world, &settings, &frame(10.0));
        assert!(camera.view_up().abs_diff_eq(Vec3::Z, 1e-5), "back in third person");
    }

    /// LLAgentCamera::calcFocusPositionTargetGlobal and LLAgent::yaw / pitch:
    /// seated in mouselook the aim is in the vehicle's frame, so the mouse
    /// turns and tilts the view about the vehicle's axes and the aim pitches
    /// with it; a vehicle that decouples the camera keeps the world's aim.
    #[test]
    fn seated_mouselook_aims_in_the_vehicle_frame() {
        let mut world = hover_world(true);
        let settings = CameraSettings::default();
        let mut camera = Camera::default();
        settle(&mut camera, &mut world, &settings);
        let seat = world
            .objects
            .iter()
            .find(|(_, o)| !o.is_avatar() && o.parent_id == 0)
            .map(|(idx, _)| idx)
            .unwrap();
        let set_rotation = |world: &mut World, rotation: Quat| {
            world.objects.get_mut(seat).unwrap().rotation = rotation;
            world.objects.settle(seat);
        };
        let vehicle_up = |world: &World| Scene::object_transform(world, seat, Instant::now(), 0).unwrap().1 * Vec3::Z;
        // nose up and banked
        set_rotation(
            &mut world,
            Quat::from_rotation_z(0.6) * Quat::from_rotation_y(-0.5) * Quat::from_rotation_x(0.3),
        );
        camera.change_to_mouselook(&mut world.agent, &settings, false);
        world.agent.pitch = 0.0;
        camera.update(&mut world, &settings, &frame(1.0 / 60.0));
        let up = vehicle_up(&world);
        assert!(up.angle_between(Vec3::Z) > 0.4, "the vehicle is tilted");
        assert!(
            camera.forward().dot(up).abs() < 1e-4,
            "level in the vehicle: {:?}",
            camera.forward()
        );
        for (dx, dy) in [(80.0, 0.0), (-200.0, 0.0), (0.0, -60.0), (150.0, 90.0)] {
            camera.look(dx, dy, 1.0, &mut world.agent);
            camera.update(&mut world, &settings, &frame(1.0 / 60.0));
            let elevation = camera.forward().dot(up).asin();
            assert!(
                (elevation - world.agent.pitch).abs() < 1e-3,
                "pitch about the vehicle's left axis: {elevation} vs {}",
                world.agent.pitch
            );
        }
        // the vehicle pitches and banks the other way: the aim goes with it
        let pitch = world.agent.pitch;
        set_rotation(
            &mut world,
            Quat::from_rotation_z(-0.4) * Quat::from_rotation_y(0.4) * Quat::from_rotation_x(-0.5),
        );
        camera.update(&mut world, &settings, &frame(1.0 / 60.0));
        let elevation = camera.forward().dot(vehicle_up(&world)).asin();
        assert!((elevation - pitch).abs() < 1e-3, "{elevation} vs {pitch}");
        // VEHICLE_FLAG_CAMERA_DECOUPLED: the world's heading and pitch
        world.objects.get_mut(seat).unwrap().update_flags |= FLAGS_CAMERA_DECOUPLED;
        camera.update(&mut world, &settings, &frame(1.0 / 60.0));
        let (yaw, pitch) = (world.agent.yaw, world.agent.pitch);
        let aim = Vec3::new(yaw.cos() * pitch.cos(), yaw.sin() * pitch.cos(), pitch.sin());
        assert!(camera.forward().abs_diff_eq(aim, 1e-4), "{:?} vs {aim:?}", camera.forward());
        // Turning a camera-decoupled vehicle must not drag the world-space
        // mouselook aim with it on later frames either.
        for turn in [0.3, -1.1, 0.8] {
            set_rotation(&mut world, Quat::from_rotation_z(turn) * Quat::from_rotation_y(0.6));
            camera.update(&mut world, &settings, &frame(1.0 / 60.0));
            assert_eq!(world.agent.yaw, yaw);
            assert_eq!(world.agent.pitch, pitch);
            assert!(camera.forward().abs_diff_eq(aim, 1e-4), "{:?} vs {aim:?}", camera.forward());
        }
        // out of mouselook the decoupled vehicle's turns carry the heading again
        camera.change_to_default(&mut world.agent, &settings);
        camera.update(&mut world, &settings, &frame(1.0 / 60.0));
        let before = world.agent.yaw;
        set_rotation(&mut world, Quat::from_rotation_z(0.8 + 0.5) * Quat::from_rotation_y(0.6));
        camera.update(&mut world, &settings, &frame(1.0 / 60.0));
        let turned = (world.agent.yaw - before + std::f32::consts::PI).rem_euclid(std::f32::consts::TAU) - std::f32::consts::PI;
        assert!((turned - 0.5).abs() < 1e-3, "third person follows the vehicle: {turned}");
        // and a vehicle without the flag turns the mouselook heading with it
        world.objects.get_mut(seat).unwrap().update_flags &= !FLAGS_CAMERA_DECOUPLED;
        camera.change_to_mouselook(&mut world.agent, &settings, false);
        camera.update(&mut world, &settings, &frame(1.0 / 60.0));
        let before = world.agent.yaw;
        set_rotation(&mut world, Quat::from_rotation_z(0.8 + 0.5 + 0.4) * Quat::from_rotation_y(0.6));
        camera.update(&mut world, &settings, &frame(1.0 / 60.0));
        let turned = (world.agent.yaw - before + std::f32::consts::PI).rem_euclid(std::f32::consts::TAU) - std::f32::consts::PI;
        assert!((turned - 0.4).abs() < 1e-3, "a coupled vehicle turns the aim: {turned}");
    }

    #[test]
    fn seated_mouselook_tracks_animated_eyes_without_moving_them_when_looking() {
        let mut world = hover_world(true);
        let mut settings = CameraSettings::default();
        let mut camera = Camera::default();
        settle(&mut camera, &mut world, &settings);
        let seat = world
            .objects
            .iter()
            .find(|(_, o)| !o.is_avatar() && o.parent_id == 0)
            .unwrap()
            .1
            .full_id;
        camera.on_sit_response(seat, Vec3::splat(8.0), Vec3::splat(-5.0), false);
        camera.change_to_mouselook(&mut world.agent, &settings, false);
        let index = world.objects.index_of_uuid(&world.agent_id).unwrap();
        let (position, rotation, _) = Scene::object_transform_unshifted(&world, index, Instant::now()).unwrap();
        world.avatar_shape_dz.insert(world.agent_id, 0.17);
        for follow_hover in [false, true] {
            settings.hover_affects_camera = follow_hover;
            for hover in [-0.4, 0.0, 0.6] {
                world.hover_height.preview(hover);
                // Upright, lowered and reclined animated eye positions.
                for eye_offset in [Vec3::new(0.1, 0.0, 0.7), Vec3::new(0.35, 0.2, 0.22), Vec3::new(0.6, -0.1, 0.1)] {
                    let mut input = frame(1.0 / 60.0);
                    input.eye_offset = Some(eye_offset);
                    let height = if follow_hover { hover } else { 0.0 };
                    let expected = position + rotation * (eye_offset + Vec3::Z * (0.17 + height + 0.1));
                    for (dx, dy) in [(0.0, 0.0), (40.0, -80.0), (-100.0, 140.0)] {
                        camera.look(dx, dy, 1.0, &mut world.agent);
                        camera.update(&mut world, &settings, &input);
                        assert!(camera.position.abs_diff_eq(expected, 2e-5), "{:?} vs {expected:?}", camera.position);
                        let aim = camera.mouselook_aim(&world.agent);
                        assert!(camera.forward().abs_diff_eq(aim, 2e-5));
                    }
                }
            }
        }
        // Standing resumes the existing first-person view, with no stale pose.
        for event in crate::demo::sit_events(700) {
            world.apply(event);
        }
        camera.update(&mut world, &settings, &frame(1.0 / 60.0));
        let position = Scene::object_transform_unshifted(&world, index, Instant::now()).unwrap().0;
        assert!(
            camera
                .position
                .abs_diff_eq(position + Vec3::Z * HEAD_HEIGHT + world.agent.forward() * 0.12, 2e-5)
        );
    }

    #[test]
    fn seated_mouselook_keeps_mouse_pitch_when_terrain_moves_the_eye() {
        let mut world = hover_world(true);
        let settings = CameraSettings::default();
        let mut camera = Camera::default();
        settle(&mut camera, &mut world, &settings);
        camera.change_to_mouselook(&mut world.agent, &settings, false);
        let mut input = frame(1.0 / 60.0);
        input.eye_offset = Some(Vec3::new(0.15, 0.0, 0.3));
        let at = avatar_frame(&world, &settings, input.now).position;
        let floor = at.z + 2.0;
        world
            .regions
            .get_mut(&world.main_region.unwrap())
            .unwrap()
            .heightmap
            .heights
            .fill(floor);
        for (dx, dy) in [(0.0, -130.0), (70.0, 260.0), (-40.0, -130.0)] {
            camera.look(dx, dy, 1.0, &mut world.agent);
            camera.update(&mut world, &settings, &input);
            assert_eq!(camera.position.z, floor);
            let aim = camera.mouselook_aim(&world.agent);
            assert!(camera.forward().abs_diff_eq(aim, 2e-5), "{:?} vs {aim:?}", camera.forward());
            assert!((camera.target.distance(camera.position) - 1.0).abs() < 2e-5);
        }
    }

    /// A camera at rest must not move at all, whatever the frame times: high
    /// above the ground the smallest change of the view shows on the edges
    /// of close objects. Coordinates and frame times of the report (alt
    /// camera at 2 106 m, 110 to 180 frames per second); several views,
    /// since only some coordinates were unstable (about four in ten).
    /// Every frame's step of the camera while `act` drives it, the longest.
    fn longest_step(cam: &mut Camera, w: &mut World, s: &CameraSettings, frames: u32, mut act: impl FnMut(&mut Camera, &mut World)) -> f32 {
        let mut longest = 0.0f32;
        for _ in 0..frames {
            let before = cam.position;
            act(cam, w);
            cam.update(w, s, &frame(1.0 / 60.0));
            longest = longest.max(cam.position.distance(before));
        }
        longest
    }

    /// A camera at rest behind the avatar, then alt-focused `distance` ahead.
    fn alt_focused(distance: f32, s: &CameraSettings) -> (Camera, World) {
        let quick = CameraSettings {
            smoothing: 0.0,
            ..s.clone()
        };
        let mut w = world_at(Vec3::new(128.0, 128.0, 25.0));
        let mut cam = Camera::default();
        settle(&mut cam, &mut w, &quick);
        let ray = (cam.position, cam.forward());
        cam.alt_focus(cam.position + cam.forward() * distance, None, ray, &mut w.agent, s);
        cam.begin_drag(false);
        (cam, w)
    }

    fn strongest_smoothing() -> CameraSettings {
        CameraSettings {
            smoothing: *SMOOTHING_RANGE.end(),
            ..Default::default()
        }
    }

    /// The camera tool's zoom drag follows the mouse's uneven motion
    /// smoothly (the human's reports of 2026-11-24): every frame moves the
    /// camera about as far as the one before, and once released it glides
    /// to where the same motion applied at once would have put it.
    #[test]
    fn a_zoom_drag_is_smooth_and_ends_where_the_mouse_asked() {
        let s = CameraSettings::default();
        let mut f = frame(1.0 / 60.0);
        f.build_mode = true;
        for (high, low) in [(12.0, 0.0), (-12.0, 0.0), (8.0, 2.0)] {
            let (mut cam, mut w) = alt_focused(10.0, &s);
            for _ in 0..60 {
                cam.update(&mut w, &s, &f);
            }
            let start = cam.focus_offset_target.length();
            // the motion as it comes: much in a frame, little in the next
            let mut steps = Vec::new();
            let mut total = 0.0;
            for i in 0..40 {
                let dy = if i % 2 == 0 { high } else { low };
                total += dy;
                let before = cam.position.distance(cam.target).ln();
                cam.drag(ToolMode::Zoom, 0.0, dy, 1280.0, 1.0, &mut w.agent);
                cam.update(&mut w, &s, &f);
                steps.push((cam.position.distance(cam.target).ln() - before).abs());
            }
            // past its first frames, while it gathers speed, every frame
            // moves, its pace within a tenth of the one before
            for pair in steps[12..].windows(2) {
                assert!(pair[0] > 0.0 && pair[1] > 0.0, "{high}/{low}: steps {steps:?}");
                assert!(pair[1] < pair[0] * 1.1 && pair[0] < pair[1] * 1.1, "{high}/{low}: steps {steps:?}");
            }
            cam.end_drag();
            for _ in 0..60 {
                cam.update(&mut w, &s, &f);
            }
            let asked = start * 0.99f32.powf(-total);
            let got = cam.focus_offset_target.length();
            assert!((got - asked).abs() < asked * 1e-3, "{high}/{low}: {got} for {asked}");
        }
    }

    /// Camera Smoothing at 0 turns the zoom drag's glide off too (#5074):
    /// each frame lands where the mouse asked, as LLToolCamera's direct
    /// cameraZoomIn does.
    #[test]
    fn a_zoom_drag_without_smoothing_follows_at_once() {
        let s = CameraSettings {
            smoothing: 0.0,
            ..Default::default()
        };
        let f = frame(1.0 / 60.0);
        let (mut cam, mut w) = alt_focused(10.0, &s);
        for _ in 0..60 {
            cam.update(&mut w, &s, &f);
        }

        // e.g. 12 px up, then 5 px down: each update reaches its distance
        let mut asked = cam.focus_offset_target.length();
        for dy in [12.0, -5.0] {
            asked *= 0.99f32.powf(-dy);
            cam.drag(ToolMode::Zoom, 0.0, dy, 1280.0, 1.0, &mut w.agent);
            cam.update(&mut w, &s, &f);
            let got = cam.focus_offset_target.length();
            assert!((got - asked).abs() < asked * 1e-4, "{dy}: {got} for {asked}");
            assert!(cam.drag_zoom.is_none());
        }
    }

    /// A drag's zoom whose goal is not a number is dropped: the distance
    /// stays as it was.
    #[test]
    fn a_drag_zoom_that_is_not_a_number_is_dropped() {
        let s = CameraSettings::default();
        let f = frame(1.0 / 60.0);
        let (mut cam, mut w) = alt_focused(10.0, &s);
        for _ in 0..60 {
            cam.update(&mut w, &s, &f);
        }
        for zoom in [
            DragZoom { goal: f32::NAN, mid: 1.0 },
            DragZoom {
                goal: 1.0,
                mid: f32::INFINITY,
            },
        ] {
            let before = cam.focus_offset_target;
            cam.drag_zoom = Some(zoom);
            cam.update(&mut w, &s, &f);
            assert!(cam.drag_zoom.is_none());
            assert!(cam.focus_offset_target.is_finite() && cam.focus_offset_target.abs_diff_eq(before, 1e-5));
        }
    }

    /// The lag once reached 50 m: the camera jumped to its goal, fell behind
    /// again and jumped again, during one drag.
    #[test]
    fn a_long_alt_drag_with_the_strongest_smoothing_never_jumps() {
        let s = strongest_smoothing();
        for distance in [8.0, 35.0, 60.0] {
            for (mode, dx, dy) in [
                (ToolMode::Zoom, 6.0, 0.0),
                (ToolMode::Zoom, 0.0, 3.0),
                (ToolMode::Zoom, 0.0, -3.0),
                (ToolMode::Orbit, 6.0, 0.0),
                (ToolMode::Pan, 3.0, 0.0),
            ] {
                let (mut cam, mut w) = alt_focused(distance, &s);
                let longest = longest_step(&mut cam, &mut w, &s, 600, |c, w| c.drag(mode, dx, dy, 1280.0, 1.0, &mut w.agent));
                assert!(longest < 1.0, "{mode:?} ({dx}, {dy}) at {distance} m: {longest} m in a frame");
            }
        }
    }

    #[test]
    fn panning_a_lagging_camera_keeps_its_lag() {
        let s = strongest_smoothing();
        let (mut cam, mut w) = alt_focused(35.0, &s);
        longest_step(&mut cam, &mut w, &s, 300, |c, w| {
            c.drag(ToolMode::Zoom, 6.0, 0.0, 1280.0, 1.0, &mut w.agent)
        });
        let longest = longest_step(&mut cam, &mut w, &s, 60, |c, w| {
            c.drag(ToolMode::Pan, 3.0, 0.0, 1280.0, 1.0, &mut w.agent)
        });
        assert!(longest < 1.0, "{longest} m in a frame");
    }

    #[test]
    fn leaving_an_alt_focus_mid_glide_goes_on_from_where_the_camera_is() {
        let s = strongest_smoothing();
        let (mut cam, mut w) = alt_focused(20.0, &s);
        longest_step(&mut cam, &mut w, &s, 120, |c, w| {
            c.drag(ToolMode::Zoom, 6.0, 0.0, 1280.0, 1.0, &mut w.agent)
        });
        cam.end_drag();
        cam.handle_reset_view(&mut w.agent, &s);
        let longest = longest_step(&mut cam, &mut w, &s, 240, |_, _| {});
        assert!(longest < 0.5, "{longest} m in a frame");
    }

    /// What really moves the goal at once is still not smoothed, whatever
    /// the setting (MAX_CAMERA_SMOOTH_DISTANCE).
    #[test]
    fn a_goal_that_jumps_far_in_one_frame_is_not_smoothed() {
        let s = CameraSettings {
            zoom_time: 0.0,
            ..strongest_smoothing()
        };
        let (mut cam, mut w) = alt_focused(90.0, &s);
        cam.update(&mut w, &s, &frame(1.0 / 60.0));
        let goal = cam.focus_target + cam.focus_offset_target;
        assert!(
            cam.position.distance(goal) < 0.01,
            "{} m from the goal",
            cam.position.distance(goal)
        );
    }

    /// The region's frame moves under a lagging camera: nothing shows.
    #[test]
    fn a_border_crossing_shows_nothing_with_the_strongest_smoothing() {
        let s = strongest_smoothing();
        let start = Vec3::new(128.0, 128.0, 25.0);
        let mut w = world_at(start);
        let mut cam = Camera::default();
        settle(
            &mut cam,
            &mut w,
            &CameraSettings {
                smoothing: 0.0,
                ..s.clone()
            },
        );
        longest_step(&mut cam, &mut w, &s, 60, |c, w| c.orbit_drag(4.0, 0.0, 1.0, &mut w.agent));
        let delta = Vec3::new(-256.0, 0.0, 0.0);
        let before = cam.position + delta;
        cam.shift(delta);
        w.agent.position += delta;
        cam.update(&mut w, &s, &frame(1.0 / 60.0));
        assert!(cam.position.distance(before) < 0.1, "{} m", cam.position.distance(before));
    }

    /// The strongest smoothing, with an alt camera high up, where a step of
    /// the coordinates is largest and each frame's step of the smoothing is
    /// smallest: the camera covers half its way per half-life and gets there,
    /// at any frame rate.
    #[test]
    fn the_strongest_smoothing_keeps_its_half_life_and_arrives_at_any_frame_rate() {
        let quick = CameraSettings {
            smoothing: 0.0,
            zoom_time: 0.0,
            ..Default::default()
        };
        let s = CameraSettings {
            smoothing: *SMOOTHING_RANGE.end(),
            ..quick.clone()
        };
        let half_life = s.smoothing * SMOOTHING_HALF_LIFE;
        let avatar = Vec3::new(108.2, 187.6, 2105.8);
        for fps in [60u32, 144, 1000] {
            let dt = 1.0 / fps as f32;
            let mut w = world_at(avatar);
            let mut cam = Camera::default();
            settle(&mut cam, &mut w, &quick);
            let focus = avatar + Vec3::new(3.0, -2.0, 0.5);
            cam.set_view(focus + Vec3::new(-4.0, 3.0, 1.0), focus, &mut w.agent, &quick);
            settle(&mut cam, &mut w, &quick);
            let start = cam.position;
            let goal = focus + Vec3::new(4.0, -3.0, 1.0);
            cam.set_view(goal, focus, &mut w.agent, &s);
            let gap = |c: &Camera| c.position.distance(goal);
            let first = gap(&cam).max(start.distance(goal));
            for _ in 0..(half_life * fps as f32) as u32 {
                cam.update(&mut w, &s, &frame(dt));
            }
            let ratio = gap(&cam) / first;
            assert!((ratio - 0.5).abs() < 0.02, "{fps} fps: {ratio} of the way left after a half-life");
            for _ in 0..(14.0 * half_life * fps as f32) as u32 {
                cam.update(&mut w, &s, &frame(dt));
            }
            assert!(gap(&cam) < 0.002, "{fps} fps: stopped {} m short", gap(&cam));
        }
    }

    #[test]
    fn a_camera_at_rest_stays_bit_identical_whatever_the_frame_time() {
        let s = CameraSettings::default();
        let avatar = Vec3::new(108.2, 187.6, 2105.8);
        for view in 0..24 {
            let mut w = world_at(avatar);
            let mut cam = Camera::default();
            settle(&mut cam, &mut w, &s);
            // even views: the alt camera on a point; odd ones: the rear view
            if view % 2 == 0 {
                let v = view as f32;
                let focus = avatar + Vec3::new(3.1 + 0.37 * v, -2.3 - 0.21 * v, 0.4 + 0.013 * v);
                cam.set_view(focus + Vec3::new(-0.21, 0.33 + 0.01 * v, 0.12), focus, &mut w.agent, &s);
            } else {
                w.agent.position += Vec3::new(0.731, 0.517, 0.0) * view as f32;
            }
            // (longer than the animation to the new view, then a long frame
            // so that the smoothing has nothing left to catch up)
            settle(&mut cam, &mut w, &s);
            cam.update(&mut w, &s, &frame(0.1));
            let rest = (cam.position, cam.target, cam.fov_y);
            let mut moved = 0;
            for i in 0..500 {
                let dt = 0.0055 + 0.0035 * ((i * 37 % 101) as f32 / 100.0);
                cam.update(&mut w, &s, &frame(dt));
                moved += usize::from((cam.position, cam.target, cam.fov_y) != rest);
            }
            assert_eq!(moved, 0, "frames away from the rest position in view {view}: {:?}", cam.position);
        }
    }

    #[test]
    fn wheel_zooms_out_by_a_fourth_root_of_two_then_into_mouselook() {
        let mut s = CameraSettings::default();
        let mut w = world_at(Vec3::new(128.0, 128.0, 25.0));
        let mut cam = Camera::default();
        settle(&mut cam, &mut w, &s);
        let before = cam.target_distance;
        let mut agent = w.agent.clone();
        cam.scroll(1.0, false, false, &mut agent, &mut s);
        settle(&mut cam, &mut w, &s);
        assert!((cam.target_distance / before - 2f32.sqrt().sqrt()).abs() < 0.01);
        for _ in 0..20 {
            cam.scroll(-1.0, false, false, &mut agent, &mut s);
            cam.update(&mut w, &s, &frame(1.0 / 60.0));
        }
        assert!(cam.mouselook());
    }

    #[test]
    fn ctrl_and_shift_wheel_raise_the_offsets() {
        let mut s = CameraSettings::default();
        let mut w = world_at(Vec3::new(128.0, 128.0, 25.0));
        let mut cam = Camera::default();
        settle(&mut cam, &mut w, &s);
        let mut agent = w.agent.clone();
        assert!(cam.scroll(2.0, true, false, &mut agent, &mut s));
        assert!((s.camera_offset[2] - 0.95).abs() < 1e-5);
        assert!(cam.scroll(-1.0, false, true, &mut agent, &mut s));
        assert!((s.focus_offset[2] - 0.9).abs() < 1e-5);
        assert_eq!(s.preset, CameraPreset::Custom);
    }

    #[test]
    fn seated_camera_zoom_retains_avatar_focus_while_orbit_unlocks() {
        let s = CameraSettings::default();
        let mut w = world_at(Vec3::new(128.0, 128.0, 25.0));
        let mut cam = Camera::default();
        settle(&mut cam, &mut w, &s);
        let mut agent = w.agent.clone();

        assert!(cam.focus_on_avatar);
        let initial_zoom = cam.zoom_fraction;

        // Seated zoom in (unlock = false): keeps focus on avatar and reduces zoom_fraction
        let zoom_in_keys = CameraKeys {
            zoom_in: 1.0,
            ..Default::default()
        };
        cam.apply_keys(zoom_in_keys, false, &mut agent, &s, 0.1);
        assert!(cam.focus_on_avatar);
        assert!(cam.zoom_fraction < initial_zoom);

        // Seated zoom out (unlock = false): keeps focus on avatar and increases zoom_fraction
        let zoom_out_keys = CameraKeys {
            zoom_out: 1.0,
            ..Default::default()
        };
        cam.apply_keys(zoom_out_keys, false, &mut agent, &s, 0.1);
        assert!(cam.focus_on_avatar);

        // Seated orbit around (A/D): unlocks view from avatar to orbit
        let orbit_keys = CameraKeys {
            orbit_left: 1.0,
            ..Default::default()
        };
        cam.apply_keys(orbit_keys, false, &mut agent, &s, 0.1);
        assert!(!cam.focus_on_avatar);
    }

    /// The camera limits on, as in the Legacy Viewer (Aurora turns them off
    /// by default).
    fn constrained() -> CameraSettings {
        CameraSettings {
            disable_constraints: false,
            ignore_sim_constraints: false,
            ..CameraSettings::default()
        }
    }

    #[test]
    fn border_crossing_moves_the_camera_with_the_agent() {
        let s = constrained();
        let mut w = world_at(Vec3::new(1.0, 128.0, 25.0));
        let mut cam = Camera::default();
        cam.set_collide_plane(Vec4::new(1.0, 0.0, 0.0, -20.0), &s);
        settle(&mut cam, &mut w, &s);
        let (eye, at) = (cam.position, cam.target);
        // the region to the west becomes the agent's: + 256 m on x
        let delta = Vec3::new(256.0, 0.0, 0.0);
        w.agent.shift(delta);
        cam.shift(delta);
        assert_eq!(cam.collide_plane.w, 236.0);
        // the next frame shows the same view, not a camera on its way there
        cam.update(&mut w, &s, &frame(1.0 / 60.0));
        assert!(cam.position.distance(eye + delta) < 0.01, "{:?}", cam.position);
        assert!(cam.target.distance(at + delta) < 0.01, "{:?}", cam.target);
    }

    #[test]
    fn collide_plane_keeps_the_camera_in_front_of_a_wall() {
        let s = constrained();
        let mut w = world_at(Vec3::new(128.0, 128.0, 25.0));
        let mut cam = Camera::default();
        // a wall at x = 126.5 facing +x, the avatar on its positive side
        cam.set_collide_plane(Vec4::new(1.0, 0.0, 0.0, 126.5), &s);
        settle(&mut cam, &mut w, &s);
        assert!(cam.position.x > 126.5, "{:?}", cam.position);
        let unconstrained = CameraSettings {
            disable_constraints: true,
            ..constrained()
        };
        settle(&mut cam, &mut w, &unconstrained);
        assert!(cam.position.x < 126.0, "{:?}", cam.position);
    }

    #[test]
    fn latched_crouch_preserves_camera_focus_and_orbit_until_movement() {
        use crate::agent::MoveInput;
        use crate::movement::crouch_toggle::CrouchToggle;

        let s = CameraSettings::default();
        let mut w = world_at(Vec3::new(128.0, 128.0, 25.0));
        let mut cam = Camera::default();
        settle(&mut cam, &mut w, &s);
        let mut crouch = CrouchToggle::default();
        // Exercise both a held toggle key and the persistent state after release.
        for held in [true, true, false, false] {
            let i = MoveInput {
                down: crouch.apply(true, false, false, held, false),
                ..Default::default()
            };
            assert!(i.down, "the simulator still receives the crouch control");
            assert_ne!(w.agent.control_flags(&i, false) & aurora_net::control::UP_NEG, 0);
            for on_avatar in [true, false] {
                cam.handle_reset_view(&mut w.agent, &s);
                if !on_avatar {
                    cam.set_view(Vec3::new(120.0, 120.0, 28.0), Vec3::new(130.0, 128.0, 26.0), &mut w.agent, &s);
                    cam.pan(Vec3::new(0.0, 0.5, 0.3));
                }
                cam.orbit_drag(-100.0, 20.0, 1.0, &mut w.agent);
                cam.set_zoom_fraction(0.7);
                let focus = cam.focus_point();
                let orbit = cam.orbit_yaw;
                let pitch = cam.pitch;
                let zoom = cam.zoom_fraction();
                if i.resets_camera(crouch.latched()) {
                    cam.reset_view(&mut w.agent, &s, true, false, true, false);
                }
                assert_eq!(cam.focus_point(), focus, "crouching must retain the chosen focus");
                assert_eq!(cam.orbit_yaw, orbit, "crouching must retain the chosen orbit");
                assert_eq!(cam.pitch, pitch);
                assert_eq!(cam.zoom_fraction(), zoom);
            }
        }
        let i = MoveInput {
            forward: true,
            down: true,
            ..Default::default()
        };
        assert!(i.resets_camera(crouch.latched()), "walking still returns to the avatar");
        cam.reset_view(&mut w.agent, &s, true, false, true, false);
        assert_eq!(cam.focus_point(), None);
        assert_eq!(cam.orbit_yaw, 0.0);
    }

    #[test]
    fn moving_folds_the_orbit_back_into_the_avatar_heading() {
        let s = CameraSettings::default();
        let mut w = world_at(Vec3::new(128.0, 128.0, 25.0));
        let mut cam = Camera::default();
        settle(&mut cam, &mut w, &s);
        let mut agent = w.agent.clone();
        cam.orbit_drag(-200.0, 0.0, 1.0, &mut agent);
        assert!(cam.orbit_yaw > 0.5);
        let heading = agent.yaw + cam.orbit_yaw;
        cam.reset_view(&mut agent, &s, true, false, true, false);
        assert_eq!(cam.orbit_yaw, 0.0);
        assert!((agent.yaw - heading).abs() < 1e-5);
        // FSResetCameraOnMovement off: the orbit stays
        let keep = CameraSettings {
            reset_on_movement: false,
            ..CameraSettings::default()
        };
        cam.orbit_drag(-200.0, 0.0, 1.0, &mut agent);
        cam.reset_view(&mut agent, &keep, true, false, true, false);
        assert!(cam.orbit_yaw > 0.5);
    }

    #[test]
    fn mouse_steering_turns_the_avatar_from_where_the_camera_looks() {
        let s = CameraSettings::default();
        let mut w = world_at(Vec3::new(128.0, 128.0, 25.0));
        let mut cam = Camera::default();
        settle(&mut cam, &mut w, &s);
        let mut agent = w.agent.clone();
        // a right drag orbit, then the left button held on our avatar
        cam.orbit_drag(-200.0, 0.0, 1.0, &mut agent);
        let heading = agent.yaw + cam.orbit_yaw;
        cam.begin_drag(true);
        cam.drag(ToolMode::Zoom, 0.0, 0.0, 1280.0, 1.0, &mut agent);
        assert!(cam.orbit_yaw > 0.5, "a still press changes nothing");
        cam.drag(ToolMode::Zoom, -40.0, 0.0, 1280.0, 1.0, &mut agent);
        assert_eq!(cam.orbit_yaw, 0.0);
        let turned = TAU / 1280.0 * 40.0;
        assert!((agent.yaw - (heading + turned)).abs() < 1e-5, "the mouse turns the avatar itself");
        cam.end_drag();
        // a key pressed while steering: the avatar walks where the camera looks
        cam.orbit_drag(-200.0, 0.0, 1.0, &mut agent);
        let heading = agent.yaw + cam.orbit_yaw;
        cam.reset_view(&mut agent, &s, true, false, true, true);
        assert_eq!(cam.orbit_yaw, 0.0);
        assert!((agent.yaw - heading).abs() < 1e-5);
    }

    #[test]
    fn camera_roll_keys_work_standing_and_seated_with_pan_but_not_in_mouselook() {
        let settings = CameraSettings::default();
        for seated in [false, true] {
            for direction in [-1.0, 1.0] {
                let mut world = hover_world(seated);
                assert_eq!(world.agent.is_sitting(), seated);
                let mut camera = Camera::default();
                settle(&mut camera, &mut world, &settings);
                let mut keys = CameraKeys {
                    roll_left: if direction < 0.0 { 1.0 } else { 0.0 },
                    roll_right: if direction > 0.0 { 1.0 } else { 0.0 },
                    ..Default::default()
                };
                camera.apply_keys(keys, true, &mut world.agent, &settings, 0.1);
                assert!(!camera.focus_on_avatar, "roll unlocks the view like pan");
                assert!((camera.roll - direction * 4.5_f32.to_radians()).abs() < 1e-6);
                let focus = camera.focus_target;
                keys.pan_up = 1.0;
                camera.apply_keys(keys, true, &mut world.agent, &settings, 0.1);
                assert!(camera.focus_target.distance(focus) > 0.01, "pan still moves the focus");
                assert!((camera.roll - direction * 9.0_f32.to_radians()).abs() < 1e-6);
                camera.update(&mut world, &settings, &frame(0.1));
                assert!((camera.roll - direction * 9.0_f32.to_radians()).abs() < 1e-6);
                let roll = camera.roll;
                camera.apply_keys(CameraKeys::default(), false, &mut world.agent, &settings, 0.1);
                assert_eq!(camera.roll, roll, "release stops rolling");
                camera.apply_keys(
                    CameraKeys {
                        roll_left: 1.0,
                        roll_right: 1.0,
                        ..Default::default()
                    },
                    true,
                    &mut world.agent,
                    &settings,
                    0.1,
                );
                assert_eq!(camera.roll, roll, "equal opposite inputs cancel");
                camera.change_to_mouselook(&mut world.agent, &settings, false);
                let roll = camera.roll;
                camera.apply_keys(keys, true, &mut world.agent, &settings, 0.1);
                assert!(camera.mouselook());
                assert_eq!(camera.roll, roll, "mouselook rejects roll keys");
            }
        }
    }

    #[test]
    fn unlocked_roll_and_pan_track_the_walking_avatar() {
        for track in [false, true] {
            for reset in [false, true] {
                for (roll_left, roll_right, pan_up) in [(1.0, 0.0, 0.0), (0.0, 1.0, 0.0), (0.0, 0.0, 1.0)] {
                    let settings = CameraSettings {
                        track_focus_object: track,
                        smoothing: 0.0,
                        zoom_time: 0.0,
                        disable_constraints: true,
                        ..Default::default()
                    };
                    let mut world = world_at(Vec3::new(128.0, 128.0, 25.0));
                    world.agent_id = crate::demo::DEMO_AGENT;
                    let mut camera = Camera::default();
                    settle(&mut camera, &mut world, &settings);
                    let keys = CameraKeys {
                        roll_left,
                        roll_right,
                        pan_up,
                        ..Default::default()
                    };
                    let step = Vec3::X * 0.1;
                    for _ in 0..20 {
                        if reset {
                            camera.reset_view(&mut world.agent, &settings, true, false, true, false);
                        }
                        camera.apply_keys(keys, true, &mut world.agent, &settings, 0.1);
                        let target = camera.focus_target;
                        let eye = target + camera.focus_offset_target;
                        world.agent.position += step;
                        camera.update(&mut world, &settings, &frame(0.1));
                        let delta = if track { step } else { Vec3::ZERO };
                        assert!(
                            camera.target.abs_diff_eq(target + delta, 1e-4),
                            "focus follows: track={track}, reset={reset}"
                        );
                        assert!(
                            camera.position.abs_diff_eq(eye + delta, 1e-4),
                            "eye follows: track={track}, reset={reset}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn held_camera_keys_keep_up_with_walking_using_default_transitions() {
        for (roll_left, roll_right, pan_up) in [(1.0, 0.0, 0.0), (0.0, 1.0, 0.0), (0.0, 0.0, 1.0)] {
            let settings = CameraSettings::default();
            let mut world = world_at(Vec3::new(128.0, 128.0, 25.0));
            world.agent_id = crate::demo::DEMO_AGENT;
            let mut camera = Camera::default();
            settle(&mut camera, &mut world, &settings);
            let keys = CameraKeys {
                roll_left,
                roll_right,
                pan_up,
                ..Default::default()
            };
            let dt = 1.0 / 60.0;
            for _ in 0..180 {
                camera.reset_view(&mut world.agent, &settings, true, false, true, false);
                camera.apply_keys(keys, true, &mut world.agent, &settings, dt);
                world.agent.position += Vec3::X * (2.0 * dt);
                camera.update(&mut world, &settings, &frame(dt));
            }
            let goal = camera.focus_target + camera.focus_offset_target;
            assert!(
                camera.position.distance(goal) < 0.5,
                "camera lag: {}",
                camera.position.distance(goal)
            );
            assert!(
                camera.target.distance(camera.focus_target) < 0.5,
                "focus lag: {}",
                camera.target.distance(camera.focus_target)
            );
        }
    }

    #[test]
    fn explicit_focus_on_our_avatar_keeps_refreshing_zoom_geometry() {
        let settings = CameraSettings::default();
        let mut world = hover_world(false);
        let mut camera = Camera::default();
        settle(&mut camera, &mut world, &settings);
        let geom = focus_object_geom(&world, &world.agent_id, Instant::now()).unwrap();
        camera.alt_focus(
            geom.position,
            Some((world.agent_id, geom)),
            (camera.position, camera.forward()),
            &mut world.agent,
            &settings,
        );
        let index = world.objects.index_of_uuid(&world.agent_id).unwrap();
        let scale = geom.scale * 1.5;
        world.objects.get_mut(index).unwrap().scale = scale;
        camera.update(&mut world, &settings, &frame(1.0 / 60.0));
        assert_eq!(camera.focus_geom.unwrap().scale, scale);
    }

    #[test]
    fn reset_to_defaults_drops_orbit_pitch_and_zoom_without_turning_the_avatar() {
        let s = CameraSettings::default();
        let mut w = world_at(Vec3::new(128.0, 128.0, 25.0));
        let mut cam = Camera::default();
        settle(&mut cam, &mut w, &s);
        let rest = cam.position;
        let mut agent = w.agent.clone();
        cam.orbit_drag(-200.0, 60.0, 1.0, &mut agent);
        cam.zoom_fraction = 0.4;
        cam.fov_zoom = 0.3;
        cam.roll = 0.4;
        let heading = agent.yaw;
        cam.reset_to_defaults(&mut agent, &s);
        assert_eq!((cam.orbit_yaw, cam.pitch, cam.zoom_fraction, cam.fov_zoom), (0.0, 0.0, 1.0, 0.0));
        assert_eq!(cam.roll, 0.0, "reset levels the camera");
        assert_eq!(agent.yaw, heading, "the avatar keeps its heading");
        w.agent = agent;
        settle(&mut cam, &mut w, &s);
        assert!(
            cam.position.distance(rest) < 0.05,
            "back to the rear view: {:?} vs {rest:?}",
            cam.position
        );
    }

    #[test]
    fn a_camera_preset_returns_from_an_object_without_turning_the_avatar() {
        for view in [CameraPreset::Front, CameraPreset::Rear, CameraPreset::Side] {
            let (mut world, mut cam, mut s, _) = focused_object();
            world.agent.yaw = 1.25;
            let position = world.agent.position;
            assert!(!cam.focus_on_avatar && cam.focus_object.is_some());
            s.apply_view(view, &SavedViews::default());
            cam.reset_to_defaults(&mut world.agent, &s);
            settle(&mut cam, &mut world, &s);
            assert_eq!(world.agent.yaw, 1.25);
            assert_eq!(world.agent.position, position);
            assert!(cam.focus_on_avatar && cam.focus_object.is_none() && cam.focus_geom.is_none());
            let pan = CameraKeys {
                pan_right: 1.0,
                ..Default::default()
            };
            cam.apply_keys(pan, true, &mut world.agent, &s, 0.1);
            assert!(!cam.focus_on_avatar);
            cam.reset_to_defaults(&mut world.agent, &s);
            assert!(cam.focus_on_avatar);
            assert_eq!(world.agent.yaw, 1.25);
        }
    }

    #[test]
    fn mouselook_transition_lasts_zoom_time() {
        let s = CameraSettings::default();
        let mut w = world_at(Vec3::new(128.0, 128.0, 25.0));
        let mut cam = Camera::default();
        settle(&mut cam, &mut w, &s);
        cam.change_to_mouselook(&mut w.agent, &s, true);
        cam.update(&mut w, &s, &frame(0.1));
        assert!(cam.anim.is_some());
        for _ in 0..4 {
            cam.update(&mut w, &s, &frame(0.1));
        }
        assert!(cam.anim.is_none());
        assert!(cam.position.distance(Vec3::new(128.12, 128.0, 25.7)) < 0.01, "{:?}", cam.position);
    }

    #[test]
    fn mouselook_visibility_waits_for_the_entry_transition() {
        let s = CameraSettings {
            zoom_time: 1.0,
            ..Default::default()
        };
        let mut world = world_at(Vec3::new(128.0, 128.0, 25.0));
        let mut camera = Camera::default();
        settle(&mut camera, &mut world, &s);
        camera.change_to_mouselook(&mut world.agent, &s, true);
        assert!(!camera.first_person_view(), "a mode request must not hide the head");
        let mut visible_frames = 0;
        for _ in 0..120 {
            camera.update(&mut world, &s, &frame(1.0 / 120.0));
            if camera.anim.is_some() {
                visible_frames += 1;
                assert!(!camera.first_person_view());
            } else {
                assert!(camera.first_person_view());
                assert!(
                    camera
                        .position
                        .abs_diff_eq(world.agent.position + Vec3::new(0.12, 0.0, HEAD_HEIGHT), 1e-5)
                );
                break;
            }
        }
        assert!(visible_frames > 60, "the head stays visible through the approach");
        camera.start_animation(&s);
        assert!(camera.first_person_view(), "a same-mode animation must not restore the head");
        camera.change_to_default(&mut world.agent, &s);
        assert!(!camera.first_person_view());
        camera.change_to_mouselook(&mut world.agent, &s, false);
        camera.update(&mut world, &s, &frame(1.0 / 60.0));
        assert!(camera.first_person_view(), "instant entry has no approach to wait for");
    }

    /// Megapahit's CAMERA_MODE_OTS: mouselook entered with the
    /// over-the-shoulder setting keeps mouselook's controls, puts the camera
    /// behind the shoulder in the aim's frame and keeps the avatar shown;
    /// without the setting, mouselook is the first-person view again.
    #[test]
    fn over_the_shoulder_mouselook_sits_behind_the_shoulder_and_keeps_the_avatar() {
        let s = CameraSettings {
            over_the_shoulder: true,
            zoom_time: 0.5,
            ..Default::default()
        };
        let mut world = world_at(Vec3::new(128.0, 128.0, 25.0));
        let mut camera = Camera::default();
        settle(&mut camera, &mut world, &s);
        // the wheel's zoom into the head (and RLVa) stays first person
        camera.change_to_mouselook(&mut world.agent, &s, false);
        assert!(camera.mouselook() && !camera.shoulder_view());
        camera.change_to_default(&mut world.agent, &s);
        settle(&mut camera, &mut world, &s);
        // M
        camera.toggle_mouselook(&mut world.agent, &s);
        assert!(camera.mouselook() && camera.shoulder_view());
        for _ in 0..120 {
            camera.update(&mut world, &s, &frame(1.0 / 60.0));
            if camera.anim.is_none() {
                break;
            }
        }
        assert!(camera.anim.is_none(), "the transition ends");
        assert!(!camera.first_person_view(), "the avatar stays shown");
        let expect = |camera: &Camera, world: &World| {
            let aim = camera.aim_rotation(&world.agent);
            (
                camera.avatar.root + aim * Vec3::new(-s.ots_distance, s.ots_side, s.ots_height),
                camera.avatar.root + aim * Vec3::new(s.ots_focus_distance, s.ots_side * 0.3, s.ots_height * 0.5),
            )
        };
        let (eye, focus) = expect(&camera, &world);
        assert!(camera.position.abs_diff_eq(eye, 1e-3), "{:?} {eye:?}", camera.position);
        assert!(camera.target.abs_diff_eq(focus, 1e-3), "{:?} {focus:?}", camera.target);
        // behind the avatar's aim and over its right shoulder
        let back = camera.position - camera.avatar.root;
        assert!(back.dot(world.agent.forward()) < -2.0, "{back:?}");
        assert!(back.dot(world.agent.forward().cross(Vec3::Z)) > 0.4, "right shoulder: {back:?}");

        // the camera swings round the avatar with the aim
        world.agent.yaw += std::f32::consts::FRAC_PI_2;
        world.agent.pitch = 0.3;
        camera.update(&mut world, &s, &frame(1.0 / 60.0));
        let (eye, focus) = expect(&camera, &world);
        assert!(camera.position.abs_diff_eq(eye, 1e-3), "{:?} {eye:?}", camera.position);
        assert!(camera.target.abs_diff_eq(focus, 1e-3), "{:?} {focus:?}", camera.target);
        assert!(
            camera.position.z < camera.avatar.root.z + s.ots_height,
            "looking up lowers the camera"
        );

        // a forced first person (RLVa @setcam_mode=mouselook) leaves the shoulder
        camera.change_to_mouselook(&mut world.agent, &s, false);
        assert!(camera.mouselook() && !camera.shoulder_view());
        camera.update(&mut world, &s, &frame(1.0 / 60.0));
        assert!(camera.first_person_view());

        camera.toggle_mouselook(&mut world.agent, &s);
        assert!(!camera.mouselook() && !camera.shoulder_view());
        let plain = CameraSettings {
            over_the_shoulder: false,
            ..s.clone()
        };
        camera.toggle_mouselook(&mut world.agent, &plain);
        camera.update(&mut world, &plain, &frame(1.0 / 60.0));
        assert!(
            camera.mouselook() && !camera.shoulder_view(),
            "the switch off: M is first person again"
        );
    }

    /// RLVa holding the camera nearer than the shoulder offset asks for the
    /// first-person view; a looser limit leaves the shoulder alone.
    #[test]
    fn rlva_distance_limits_shorter_than_the_shoulder_give_the_first_person_view() {
        let s = CameraSettings {
            over_the_shoulder: true,
            ..Default::default()
        };
        // with the defaults the offset is 3.08 m and the head 0.65 m above
        // the root: 3.3 m is past the offset but short of the reach at
        // some pitch, so it gives the first person too
        for (limit, shoulder) in [(10.0, true), (3.3, false), (1.0, false)] {
            let mut world = world_at(Vec3::new(128.0, 128.0, 25.0));
            let mut camera = Camera::default();
            settle(&mut camera, &mut world, &s);
            camera.toggle_mouselook(&mut world.agent, &s);
            rlva_command(&mut world, &format!("@setcam_avdistmax:{limit}=n"));
            camera.update(&mut world, &s, &frame(1.0 / 60.0));
            assert!(camera.mouselook());
            assert_eq!(camera.shoulder_view(), shoulder, "limit {limit}");
        }
    }

    /// The way from the shoulder to the eyes keeps to the limit when the
    /// avatar is taken away from the camera meanwhile (a seat that moves it).
    #[test]
    fn an_rlva_distance_limit_holds_on_the_way_from_the_shoulder_to_the_eyes() {
        let s = CameraSettings {
            over_the_shoulder: true,
            zoom_time: 0.5,
            ..Default::default()
        };
        let mut world = world_at(Vec3::new(128.0, 128.0, 25.0));
        let mut camera = Camera::default();
        settle(&mut camera, &mut world, &s);
        camera.toggle_mouselook(&mut world.agent, &s);
        rlva_command(&mut world, "@setcam_avdistmax:10=n");
        settle(&mut camera, &mut world, &s);
        assert!(camera.shoulder_view());
        camera.change_to_mouselook(&mut world.agent, &s, true);
        world.agent.position += Vec3::X * 40.0;
        let mut frames = 0;
        for _ in 0..120 {
            camera.update(&mut world, &s, &frame(1.0 / 60.0));
            if camera.anim.is_none() {
                break;
            }
            frames += 1;
            let distance = camera.position.distance(camera.posed_head(&frame(1.0 / 60.0)));
            assert!(distance <= 10.01, "{distance} m on frame {frames}");
        }
        assert!(frames > 5 && camera.first_person_view());
    }

    #[test]
    fn shoulder_to_first_person_keeps_the_avatar_visible_during_the_transition() {
        let s = CameraSettings {
            over_the_shoulder: true,
            zoom_time: 0.5,
            ..Default::default()
        };
        let mut world = world_at(Vec3::new(128.0, 128.0, 25.0));
        let mut camera = Camera::default();
        settle(&mut camera, &mut world, &s);
        camera.toggle_mouselook(&mut world.agent, &s);
        settle(&mut camera, &mut world, &s);
        assert!(camera.shoulder_view());
        camera.change_to_mouselook(&mut world.agent, &s, true);
        assert!(camera.anim.is_some());
        assert!(!camera.first_person_view(), "the shoulder is still behind the avatar");
        assert!(!camera.shoulder_view() && camera.at_or_leaving_shoulder());
        for _ in 0..120 {
            camera.update(&mut world, &s, &frame(1.0 / 60.0));
            if camera.anim.is_none() {
                break;
            }
            assert!(!camera.first_person_view());
        }
        assert!(camera.first_person_view(), "the eyes are reached only at the end");
        camera.update(&mut world, &s, &frame(1.0 / 60.0));
        assert!(!camera.at_or_leaving_shoulder());
    }

    /// A 360° capture started while the camera goes from the shoulder back
    /// to the third person is still taken from a place of the shoulder's.
    #[test]
    fn the_way_out_of_the_shoulder_is_still_its_place() {
        let s = CameraSettings {
            over_the_shoulder: true,
            zoom_time: 0.5,
            ..Default::default()
        };
        for to_eyes in [false, true] {
            let mut world = world_at(Vec3::new(128.0, 128.0, 25.0));
            let mut camera = Camera::default();
            settle(&mut camera, &mut world, &s);
            assert!(!camera.placed_by_shoulder());
            camera.toggle_mouselook(&mut world.agent, &s);
            settle(&mut camera, &mut world, &s);
            assert!(camera.placed_by_shoulder());
            if to_eyes {
                camera.change_to_mouselook(&mut world.agent, &s, true);
            } else {
                camera.toggle_mouselook(&mut world.agent, &s);
            }
            assert!(camera.anim.is_some() && camera.placed_by_shoulder(), "to the eyes: {to_eyes}");
            settle(&mut camera, &mut world, &s);
            assert!(!camera.placed_by_shoulder(), "arrived, to the eyes: {to_eyes}");
        }
        // a strong smoothing goes on once the glide has ended
        let s = CameraSettings { smoothing: 30.0, ..s };
        let mut world = world_at(Vec3::new(128.0, 128.0, 25.0));
        let mut camera = Camera::default();
        settle(&mut camera, &mut world, &s);
        camera.toggle_mouselook(&mut world.agent, &s);
        settle(&mut camera, &mut world, &s);
        camera.toggle_mouselook(&mut world.agent, &s);
        let mut trailing = 0;
        for _ in 0..20_000 {
            camera.update(&mut world, &s, &frame(1.0 / 60.0));
            let left = camera.smoothing_last_global.distance(camera.smoothing_goal_global);
            if camera.anim.is_none() {
                assert_eq!(camera.placed_by_shoulder(), left > SMOOTHING_ARRIVED, "{left} m left");
                trailing += usize::from(left > SMOOTHING_ARRIVED);
            }
        }
        assert!(trailing > 30, "{trailing}");
        assert!(!camera.placed_by_shoulder());
    }

    /// Back to a script's follow camera, the place is the shoulder's until
    /// that camera rests, also when the script lets go of it on the way; a
    /// free camera's view, and the way back from it, are not.
    #[test]
    fn a_scripts_camera_leaves_the_shoulder_when_it_rests() {
        let s = CameraSettings {
            over_the_shoulder: true,
            zoom_time: 0.5,
            ..Default::default()
        };
        let source = Uuid::from_u128(123);
        // out of the shoulder view, with the follow camera of `extra`
        let out = |extra: &[(i32, f32)]| {
            let mut world = world_at(Vec3::new(128.0, 128.0, 25.0));
            let mut camera = Camera::default();
            let mut params = vec![(12, 1.0), (7, 12.0), (5, 1.0), (11, 0.0)];
            params.extend_from_slice(extra);
            script(&mut world, source, params);
            settle(&mut camera, &mut world, &s);
            assert!(camera.mode == CameraMode::Follow && !camera.placed_by_shoulder());
            camera.toggle_mouselook(&mut world.agent, &s);
            settle(&mut camera, &mut world, &s);
            assert!(camera.shoulder_view());
            let shoulder = camera.position;
            camera.toggle_mouselook(&mut world.agent, &s);
            camera.update(&mut world, &s, &frame(1.0 / 60.0));
            assert!(camera.mode == CameraMode::Follow && camera.placed_by_shoulder());
            (world, camera, shoulder)
        };

        let (mut world, mut camera, shoulder) = out(&[]);
        for _ in 0..30 {
            camera.update(&mut world, &s, &frame(1.0 / 60.0));
        }
        assert!(camera.placed_by_shoulder(), "half a second into a one second lag");
        for _ in 0..3_000 {
            camera.update(&mut world, &s, &frame(1.0 / 60.0));
        }
        assert!(!camera.placed_by_shoulder(), "at rest");
        assert!(camera.position.distance(shoulder) > 1.0);

        // held where it was, with no place of the script's own
        let (mut world, mut camera, shoulder) = out(&[(21, 1.0)]);
        settle(&mut camera, &mut world, &s);
        assert!(camera.position.distance(shoulder) < 0.01 && camera.placed_by_shoulder());

        // the script lets go: the glide to the third person starts there
        let (mut world, mut camera, _) = out(&[]);
        world.scripted_camera.deactivate(source);
        camera.update(&mut world, &s, &frame(1.0 / 60.0));
        assert!(camera.mode == CameraMode::ThirdPerson && camera.placed_by_shoulder());
        settle(&mut camera, &mut world, &s);
        assert!(!camera.placed_by_shoulder());

        // a free camera over it shows its own place; the follow camera's is
        // still the shoulder's on the return
        let (mut world, mut camera, _) = out(&[(21, 1.0)]);
        camera.free = Some(FreeCamera::from_view(camera.position + Vec3::Z * 5.0, camera.target));
        assert!(camera.placed_by_shoulder(), "the place shown is still the shoulder's");
        camera.update(&mut world, &s, &frame(1.0 / 60.0));
        assert!(
            camera.mode == CameraMode::Follow && !camera.placed_by_shoulder(),
            "the free camera's own view"
        );
        camera.free = None;
        assert!(!camera.placed_by_shoulder(), "still the free camera's place");
        camera.update(&mut world, &s, &frame(1.0 / 60.0));
        assert!(
            camera.mode == CameraMode::Follow && camera.placed_by_shoulder(),
            "back to the script's camera"
        );

        // a free camera on the way to the third person
        let mut world = world_at(Vec3::new(128.0, 128.0, 25.0));
        let mut camera = Camera::default();
        settle(&mut camera, &mut world, &s);
        camera.toggle_mouselook(&mut world.agent, &s);
        settle(&mut camera, &mut world, &s);
        camera.toggle_mouselook(&mut world.agent, &s);
        camera.update(&mut world, &s, &frame(1.0 / 60.0));
        assert!(camera.placed_by_shoulder());
        camera.free = Some(FreeCamera::from_view(camera.position + Vec3::Z * 5.0, camera.target));
        camera.update(&mut world, &s, &frame(1.0 / 60.0));
        assert!(!camera.placed_by_shoulder(), "the free camera's own view");
        camera.end_free(&s);
        camera.update(&mut world, &s, &frame(1.0 / 60.0));
        assert!(camera.anim.is_some() && !camera.placed_by_shoulder(), "the way back from it");
    }

    /// The avatar's own height counts from the frame it changes in.
    #[test]
    fn the_shoulders_reach_is_measured_on_this_frames_avatar() {
        let s = CameraSettings {
            over_the_shoulder: true,
            zoom_time: 0.0,
            hover_affects_camera: false,
            ..Default::default()
        };
        let mut world = hover_world(false);
        rlva_command(&mut world, "@setcam_avdistmax:50=n");
        let mut camera = Camera::default();
        settle(&mut camera, &mut world, &s);
        let before = camera.shoulder_reach;
        world.hover_height.preview(1.5);
        let f = frame(1.0 / 60.0);
        camera.update(&mut world, &s, &f);
        assert!(camera.shoulder_reach > before + 1.0, "{} after {before}", camera.shoulder_reach);
        let expected = Vec3::new(s.ots_distance, s.ots_side, s.ots_height).length() + camera.posed_head(&f).distance(camera.avatar.root);
        assert!(
            (camera.shoulder_reach - expected).abs() < 1e-3,
            "{} not {expected}",
            camera.shoulder_reach
        );
    }

    /// M out of the shoulder view: the camera goes back from where it is,
    /// never through the avatar's head.
    #[test]
    fn leaving_the_shoulder_view_starts_from_the_camera_shown() {
        let s = CameraSettings {
            over_the_shoulder: true,
            zoom_time: 0.5,
            smoothing: 0.0,
            ..Default::default()
        };
        let mut world = world_at(Vec3::new(128.0, 128.0, 25.0));
        let mut camera = Camera::default();
        settle(&mut camera, &mut world, &s);
        let behind = camera.position;
        camera.toggle_mouselook(&mut world.agent, &s);
        settle(&mut camera, &mut world, &s);
        assert!(camera.shoulder_view());
        let head = camera.avatar.root + Vec3::Z * HEAD_HEIGHT;
        let (mut last, nearest) = (camera.position, camera.position.distance(head).min(behind.distance(head)));
        camera.toggle_mouselook(&mut world.agent, &s);
        for _ in 0..120 {
            camera.update(&mut world, &s, &frame(1.0 / 60.0));
            assert!(camera.position.distance(last) < 0.5, "{:?} -> {:?}", last, camera.position);
            assert!(camera.position.distance(head) > nearest - 0.2, "{:?}", camera.position);
            last = camera.position;
        }
        assert!(camera.position.abs_diff_eq(behind, 0.05), "{:?} {behind:?}", camera.position);
    }

    /// The eye a 360° capture keeps from the shoulder is measured itself:
    /// neither a shorter shoulder offset nor the origin's limit lets it past.
    #[test]
    fn a_view_kept_from_the_shoulder_is_held_to_both_rlva_limits() {
        let s = CameraSettings {
            over_the_shoulder: true,
            ..Default::default()
        };
        let mut world = world_at(Vec3::new(128.0, 128.0, 25.0));
        let mut camera = Camera::default();
        settle(&mut camera, &mut world, &s);
        camera.toggle_mouselook(&mut world.agent, &s);
        settle(&mut camera, &mut world, &s);
        let eye = camera.position;
        let (head, origin) = camera.rlva_distances();
        assert!(!camera.shoulder_eye_refused(&world.rlva, eye), "RLVa off");
        for (name, limit, refused) in [
            ("setcam_avdistmax", head + 0.5, false),
            ("setcam_avdistmax", head - 0.5, true),
            ("setcam_avdistmin", head - 0.5, false),
            ("setcam_avdistmin", head + 0.5, true),
            ("setcam_origindistmax", origin + 0.5, false),
            ("setcam_origindistmax", origin * 0.5, true),
        ] {
            let rule = format!("{name}:{limit}");
            rlva_command(&mut world, &format!("@{rule}=n"));
            // a shoulder now set closer changes nothing for that eye
            let closer = CameraSettings {
                ots_distance: 0.1,
                ..s.clone()
            };
            camera.update(&mut world, &closer, &frame(1.0 / 60.0));
            assert_eq!(camera.shoulder_eye_refused(&world.rlva, eye), refused, "{rule}");
            rlva_command(&mut world, &format!("@{rule}=y"));
        }
        // with a limit on the origin too, that one alone holds the camera
        rlva_command(
            &mut world,
            &format!("@setcam_avdistmax:{}=n,setcam_origindistmax:{}=n", head - 0.5, origin + 0.5),
        );
        camera.update(&mut world, &s, &frame(1.0 / 60.0));
        assert!(!camera.shoulder_eye_refused(&world.rlva, eye));
    }

    /// A border crossing moves everything at once: a limit far enough for the
    /// shoulder view does not take the crossing for a distance.
    #[test]
    fn a_border_crossing_keeps_the_shoulder_view_under_an_rlva_limit() {
        let s = CameraSettings {
            over_the_shoulder: true,
            ..Default::default()
        };
        let mut world = world_at(Vec3::new(128.0, 128.0, 25.0));
        let mut camera = Camera::default();
        settle(&mut camera, &mut world, &s);
        camera.toggle_mouselook(&mut world.agent, &s);
        rlva_command(&mut world, "@setcam_avdistmax:10=n");
        settle(&mut camera, &mut world, &s);
        assert!(camera.shoulder_view());
        let delta = Vec3::X * -256.0;
        camera.shift(delta);
        world.agent.position += delta;
        camera.update(&mut world, &s, &frame(1.0 / 60.0));
        assert!(camera.shoulder_view());
    }

    /// The simulator's plane holds the shoulder camera as it holds the view
    /// behind the avatar, and lets it back out once it is gone.
    #[test]
    fn the_simulator_plane_keeps_the_shoulder_camera_in_front_of_a_wall() {
        let s = CameraSettings {
            over_the_shoulder: true,
            ..constrained()
        };
        let mut world = world_at(Vec3::new(128.0, 128.0, 25.0));
        world.agent.yaw = 0.0;
        let mut camera = Camera::default();
        settle(&mut camera, &mut world, &s);
        camera.toggle_mouselook(&mut world.agent, &s);
        settle(&mut camera, &mut world, &s);
        assert!(camera.shoulder_view() && camera.position.x < 126.0, "{:?}", camera.position);
        // a wall at x = 126.5 facing +x, the avatar on its positive side
        camera.set_collide_plane(Vec4::new(1.0, 0.0, 0.0, 126.5), &s);
        settle(&mut camera, &mut world, &s);
        assert!(camera.shoulder_view() && camera.position.x > 126.5, "{:?}", camera.position);
        camera.set_collide_plane(Vec4::ZERO, &s);
        settle(&mut camera, &mut world, &s);
        assert!(camera.position.x < 126.0, "{:?}", camera.position);
    }

    /// A limit that comes with a forced first person, or during the glide to
    /// the eyes or to the shoulder, puts the camera at the eyes at once.
    #[test]
    fn an_rlva_limit_ends_the_glide_from_the_shoulder() {
        let s = CameraSettings {
            over_the_shoulder: true,
            zoom_time: 0.5,
            ..Default::default()
        };
        for (settled, forced, frames) in [(true, true, 0), (true, true, 5), (true, false, 0), (false, false, 5)] {
            let mut world = world_at(Vec3::new(128.0, 128.0, 25.0));
            let mut camera = Camera::default();
            settle(&mut camera, &mut world, &s);
            camera.toggle_mouselook(&mut world.agent, &s);
            if settled {
                settle(&mut camera, &mut world, &s);
            }
            if forced {
                camera.change_to_mouselook(&mut world.agent, &s, true);
            }
            for _ in 0..frames {
                camera.update(&mut world, &s, &frame(1.0 / 60.0));
            }
            assert!(!camera.shoulder_refused(&world.rlva));
            rlva_command(&mut world, "@setcam_avdistmax:1=n");
            camera.update(&mut world, &s, &frame(1.0 / 60.0));
            let head = camera.posed_head(&frame(0.0));
            let case = (settled, forced, frames);
            assert!(camera.shoulder_refused(&world.rlva) && camera.first_person_view(), "{case:?}");
            assert!(
                camera.position.distance(head) <= 1.0,
                "{case:?}: {:?} from {head:?}",
                camera.position
            );
        }
    }

    /// Sitting down in the frame the limit comes: the seat takes the
    /// avatar far from where it stood, and the camera is at its eyes at once.
    #[test]
    fn a_seat_taken_with_an_rlva_limit_does_not_glide_from_the_shoulder() {
        let s = CameraSettings {
            over_the_shoulder: true,
            zoom_time: 0.5,
            ..Default::default()
        };
        let mut world = world_at(Vec3::new(60.0, 60.0, 25.0));
        let mut camera = Camera::default();
        settle(&mut camera, &mut world, &s);
        camera.toggle_mouselook(&mut world.agent, &s);
        settle(&mut camera, &mut world, &s);
        let mut world = hover_world(true);
        world.agent.yaw = 0.0;
        rlva_command(&mut world, "@setcam_avdistmax:1=n");
        for n in 0..40 {
            camera.update(&mut world, &s, &frame(1.0 / 60.0));
            let head = camera.posed_head(&frame(1.0 / 60.0));
            assert!(
                camera.position.distance(head) <= 1.0,
                "frame {n}: {:?} from {head:?}",
                camera.position
            );
        }
    }

    #[test]
    fn terrain_cannot_push_a_shoulder_camera_past_the_rlva_limit() {
        let s = CameraSettings {
            over_the_shoulder: true,
            ..Default::default()
        };
        let mut world = hover_world(false);
        let mut camera = Camera::default();
        settle(&mut camera, &mut world, &s);
        camera.toggle_mouselook(&mut world.agent, &s);
        settle(&mut camera, &mut world, &s);
        rlva_command(&mut world, "@setcam_avdistmax:4=n");
        let floor = world.agent.position.z + 5.0;
        world
            .regions
            .get_mut(&world.main_region.unwrap())
            .unwrap()
            .heightmap
            .heights
            .fill(floor);
        camera.update(&mut world, &s, &frame(1.0 / 60.0));
        assert!(camera.shoulder_view());
        let head = camera.posed_head(&frame(0.0));
        assert!(camera.position.distance(head) <= 4.001, "{:?} from {head:?}", camera.position);
    }

    #[test]
    fn ground_mouselook_uses_the_posed_height_and_restores_standing() {
        let mut world = hover_world(false);
        let mut settings = CameraSettings::default();
        let mut camera = Camera::default();
        settle(&mut camera, &mut world, &settings);
        world.agent.ground_sit = true;
        camera.change_to_mouselook(&mut world.agent, &settings, false);
        for follow_hover in [false, true] {
            settings.hover_affects_camera = follow_hover;
            world.hover_height.preview(0.3);
            for height in [-0.25, 0.1, 0.4] {
                let mut input = frame(1.0 / 60.0);
                input.eye_offset = Some(Vec3::new(0.5, -0.3, height));
                assert!(camera.needs_animated_eyes(&world.agent, &settings));
                camera.update(&mut world, &settings, &input);
                let expected = camera.avatar.root + camera.avatar.render_rotation * Vec3::Z * (height + 0.1);
                assert!(camera.position.abs_diff_eq(expected, 1e-5), "{:?} vs {expected:?}", camera.position);
            }
        }
        world.agent.ground_sit = false;
        camera.update(&mut world, &settings, &frame(1.0 / 60.0));
        assert!(!camera.needs_animated_eyes(&world.agent, &settings));
        let expected = camera.avatar.position + Vec3::Z * HEAD_HEIGHT + world.agent.forward() * 0.12;
        assert!(camera.position.abs_diff_eq(expected, 1e-5));
    }

    #[test]
    fn vr_walking_follows_rendered_gaze_without_accumulating_head_yaw() {
        use crate::agent::MoveInput;
        use aurora_render::stereo_view::{Anchor, Fov, Pose};
        let settings = CameraSettings::default();
        let rig_yaw = 0.73;
        for mode in [VrView::FirstPerson, VrView::Avatar] {
            for initial_yaw in [0.0, 1.2] {
                for head_yaw in [0.0, std::f32::consts::FRAC_PI_2, -std::f32::consts::FRAC_PI_2, std::f32::consts::PI] {
                    let mut world = world_at(Vec3::new(128.0, 128.0, 25.0));
                    world
                        .agent
                        .on_server_update(world.agent.position, Vec3::ZERO, Vec3::ZERO, false, true);
                    world.agent.yaw = rig_yaw;
                    let mut camera = Camera::default();
                    camera.enter_vr_mode(mode, &mut world.agent, &settings, rig_yaw);
                    camera.update_vr(&mut world, &settings, &frame(0.016), rig_yaw);
                    let mut anchor = Anchor::new(
                        camera.vr_view(rig_yaw),
                        Pose {
                            position: Vec3::ZERO,
                            orientation: Quat::from_rotation_y(initial_yaw),
                        },
                    )
                    .expect("entry");
                    let head = Pose {
                        position: Vec3::ZERO,
                        orientation: Quat::from_rotation_y(initial_yaw + head_yaw) * Quat::from_rotation_x(0.4),
                    };
                    let physical = anchor.relative_head_rotation(head).expect("head");
                    let input = MoveInput {
                        forward: true,
                        ..Default::default()
                    };
                    let mut previous_direction = None;
                    for _ in 0..30 {
                        world.agent.yaw = vr_walk_yaw(camera.vr_view(rig_yaw), physical);
                        let before = world.agent.predicted_position();
                        world.agent.simulate_locally(&input, mode == VrView::FirstPerson, None, 0.016, true);
                        let displacement = (world.agent.predicted_position() - before).truncate().normalize();
                        world.agent.update(&input, mode == VrView::FirstPerson, 0.016, 5.0);
                        camera.update_vr(&mut world, &settings, &frame(0.016), rig_yaw);
                        anchor.follow(camera.vr_view(rig_yaw)).expect("rig");
                        let eye = anchor
                            .eye(
                                head,
                                Fov {
                                    left: -0.6,
                                    right: 0.6,
                                    down: -0.6,
                                    up: 0.6,
                                },
                                0.1,
                            )
                            .expect("eye");
                        let gaze = eye.view.inverse().transform_vector3(Vec3::NEG_Z).truncate().normalize();
                        assert!(
                            displacement.dot(gaze) > 0.999,
                            "{mode:?}: {initial_yaw} / {head_yaw}: {displacement:?} vs {gaze:?}"
                        );
                        if let Some(previous) = previous_direction {
                            assert!(gaze.abs_diff_eq(previous, 1e-4), "physical yaw must not accumulate");
                        }
                        previous_direction = Some(gaze);
                    }
                }
            }
        }
    }

    #[test]
    fn vr_mode_entry_preserves_current_rig_heading_before_any_camera_update() {
        let mut settings = CameraSettings::default();
        settings.camera_offset[1] = 1.2;
        settings.focus_offset[1] = -0.4;
        let mut world = world_at(Vec3::new(128.0, 128.0, 25.0));
        let mut camera = Camera::default();
        let rig_yaw = 0.4;
        let body_yaw = rig_yaw + std::f32::consts::FRAC_PI_2;
        world.agent.yaw = body_yaw;
        for mode in [VrView::FirstPerson, VrView::Avatar] {
            camera.enter_vr_mode(mode, &mut world.agent, &settings, rig_yaw);
            for _ in 0..90 {
                camera.update_vr(&mut world, &settings, &frame(0.016), rig_yaw);
            }
            let before = camera.vr_view(rig_yaw).inverse();
            let nominal_before = camera.position;
            let new_rig_yaw = camera.enter_vr_mode(VrView::Flycam, &mut world.agent, &settings, rig_yaw);
            let after = camera.vr_view(new_rig_yaw).inverse();
            assert!(
                after.w_axis.abs_diff_eq(before.w_axis, 1e-4),
                "{mode:?}: before {:?}, after {:?}, actual flycam {:?}",
                before.w_axis,
                after.w_axis,
                camera.flycam.expect("flycam").position
            );
            assert_eq!(camera.flycam.expect("flycam").position, nominal_before);
            // Full inverse-view roundtrips near 128m differ by a few f32 ULPs.
            assert!(
                after
                    .transform_vector3(Vec3::NEG_Z)
                    .abs_diff_eq(before.transform_vector3(Vec3::NEG_Z), 1e-5)
            );
            assert_eq!(world.agent.yaw, body_yaw, "body gaze must not become the artificial rig yaw");
        }
    }

    #[test]
    fn vr_body_goal_keeps_the_same_point_when_the_head_turns() {
        use aurora_render::stereo_view::{Anchor, Pose, RigMode};
        let camera = Camera::default();
        let view = camera.vr_view(0.0);
        let start = Pose {
            position: Vec3::Y * 1.6,
            orientation: Quat::IDENTITY,
        };
        let anchor = Anchor::new(view, start).expect("anchor");
        let mut head = Pose {
            position: start.position + Vec3::X * 0.3,
            ..start
        };
        let expected = camera.vr_body_goal(vr_sample(&anchor, head, view, RigMode::FirstPerson)).world;
        for yaw in [-2.5, -1.0, 0.0, 1.0, 2.5] {
            head.orientation = Quat::from_rotation_y(yaw);
            let sample = vr_sample(&anchor, head, view, RigMode::FirstPerson);
            assert!(camera.vr_body_goal(sample).world.abs_diff_eq(expected, 1e-5));
            assert!(
                (vr_walk_yaw(view, sample.rotation) - vr_walk_yaw(view, Quat::IDENTITY) - yaw)
                    .sin()
                    .abs()
                    < 1e-5
            );
        }
    }

    #[test]
    fn vr_avatar_entry_after_a_flycam_turn_keeps_live_heading_and_body_yaw() {
        let settings = CameraSettings::default();
        let mut world = world_at(Vec3::new(128.0, 128.0, 25.0));
        let mut camera = Camera::default();
        camera.enter_vr_mode(VrView::Flycam, &mut world.agent, &settings, 0.0);
        let flycam = camera.flycam.as_mut().expect("flycam");
        flycam.rotation = crate::joystick::flycam::Flycam::from_direction(flycam.position, Vec3::Y, Vec3::Z, flycam.fov).rotation;
        let body_yaw = world.agent.yaw;
        let yaw = camera.enter_vr_mode(VrView::Avatar, &mut world.agent, &settings, 0.0);
        assert!(
            camera
                .vr_view(yaw)
                .inverse()
                .transform_vector3(Vec3::NEG_Z)
                .abs_diff_eq(Vec3::Y, 1e-5)
        );
        camera.update_vr(&mut world, &settings, &frame(0.016), yaw);
        assert!(
            camera
                .vr_view(yaw)
                .inverse()
                .transform_vector3(Vec3::NEG_Z)
                .abs_diff_eq(Vec3::Y, 1e-5)
        );
        assert_eq!(world.agent.yaw, body_yaw);
    }

    fn vr_sample(
        anchor: &aurora_render::stereo_view::Anchor,
        head: aurora_render::stereo_view::Pose,
        view: Mat4,
        mode: aurora_render::stereo_view::RigMode,
    ) -> aurora_render::HeadPose {
        aurora_render::HeadPose {
            rotation: anchor.relative_head_rotation(head).expect("rotation"),
            position: anchor.head_position(head).expect("head"),
            rig_position: view.inverse().w_axis.truncate(),
            generation: 1,
            origin: None,
            revision: 0,
            sampled: Instant::now(),
            mode,
        }
    }
    #[test]
    fn vr_avatar_uses_native_controller_orbit_pan_and_zoom_without_zoom_height_drift() {
        let settings = CameraSettings::default();
        let mut tick = Instant::now();
        let mut advance = || {
            tick += std::time::Duration::from_millis(16);
            FrameInput { now: tick, ..frame(0.016) }
        };
        let mut world = world_at(Vec3::new(128.0, 128.0, 25.0));
        let mut camera = Camera::default();
        let yaw = camera.enter_vr_mode(VrView::Avatar, &mut world.agent, &settings, 0.0);
        camera.update_vr(&mut world, &settings, &advance(), yaw);
        let start = camera.position;
        let heading = camera.vr_view(yaw).inverse().transform_vector3(Vec3::NEG_Z);
        for _ in 0..60 {
            camera.joystick_orbit_yaw(1.0, 0.016, &mut world.agent);
            camera.update_vr(&mut world, &settings, &advance(), yaw);
            let forward = camera.vr_view(yaw).inverse().transform_vector3(Vec3::NEG_Z);
            let toward_avatar = (camera.avatar.position - camera.position).with_z(0.0).normalize();
            assert!(
                forward.abs_diff_eq(toward_avatar, 1e-4),
                "orbit must keep the avatar on the horizontal centerline"
            );
        }
        assert!(camera.position.distance(start) > 1.0, "native orbit must move around the avatar");
        assert!(camera.vr_view(yaw).inverse().transform_vector3(Vec3::NEG_Z).distance(heading) > 0.5);
        assert!((camera.position.z - start.z).abs() < 1e-3, "horizontal orbit retains normal height");
        for _ in 0..60 {
            camera.gamepad_pan_vertical(0.02, &mut world.agent, &settings);
            camera.update_vr(&mut world, &settings, &advance(), yaw);
        }
        assert!(camera.position.z > start.z + 0.5, "explicit vertical pan remains effective");
        // Finish native pan animation before zoom. Zoom and its interpolation
        // must never bring back the native boom's distance-dependent height.
        for _ in 0..120 {
            camera.update_vr(&mut world, &settings, &advance(), yaw);
        }
        let height = camera.position.z;
        let before = camera.position;
        for n in 0..180 {
            if n < 60 {
                camera.gamepad_zoom(0.5, 0.016, &mut world.agent, &settings);
            }
            camera.update_vr(&mut world, &settings, &advance(), yaw);
            assert!((camera.position.z - height).abs() < 1e-3, "zoom/release must remain horizontal");
        }
        assert!(camera.position.distance(before) > 0.1, "native zoom must actually dolly");
        for _ in 0..180 {
            camera.gamepad_zoom(1.0, 0.1, &mut world.agent, &settings);
            camera.update_vr(&mut world, &settings, &advance(), yaw);
        }
        assert!(camera.third_person());
        assert!(
            camera.target_distance < VR_AVATAR_MIN_DOLLY + 0.05,
            "VR zoom should reach the head buffer"
        );
    }
    #[test]
    fn vr_avatar_recenter_preserves_normal_start_height_and_horizontal_zoom() {
        use aurora_render::stereo_view::{Anchor, Pose, RigMode};
        let mut settings = CameraSettings::default();
        let mut tick = Instant::now();
        let mut advance = || {
            tick += std::time::Duration::from_millis(16);
            FrameInput { now: tick, ..frame(0.016) }
        };
        settings.camera_offset[2] = 2.25;
        for previous in [VrView::FirstPerson, VrView::Flycam] {
            let mut world = world_at(Vec3::new(128.0, 128.0, 25.0));
            let mut normal = Camera::default();
            settle(&mut normal, &mut world, &settings);
            let normal_height = normal.position.z;
            let mut camera = Camera::default();
            camera.enter_vr_mode(previous, &mut world.agent, &settings, 0.0);
            camera.update_vr(&mut world, &settings, &advance(), 0.0);
            let initial = Pose {
                position: Vec3::new(0.8, 1.6, -0.4),
                orientation: Quat::from_rotation_y(0.9),
            };
            let head = Pose {
                position: initial.position + Vec3::Y * 0.4,
                orientation: initial.orientation,
            };
            let mut anchor = Anchor::new(camera.vr_view(0.0), initial).expect("entry");
            anchor
                .follow_head(
                    camera.vr_view(0.0),
                    head,
                    if previous == VrView::Flycam {
                        RigMode::Flycam
                    } else {
                        RigMode::FirstPerson
                    },
                )
                .expect("old mode");
            camera.enter_vr_mode(VrView::Avatar, &mut world.agent, &settings, 0.0);
            camera.update_vr(&mut world, &settings, &advance(), 0.0);
            assert!(
                (camera.position.z - normal_height).abs() < 1e-4,
                "{previous:?}: {} vs {normal_height}",
                camera.position.z
            );
            let mode = RigMode::Avatar;
            anchor.follow_head(camera.vr_view(0.0), head, mode).expect("avatar");
            assert!((anchor.head_position(head).expect("head").z - normal_height).abs() < 1e-4);
            let entry_view = camera.vr_view(0.0);
            camera.vr_tracking(Some(vr_sample(&anchor, head, entry_view, mode)));
            camera.update_vr(&mut world, &settings, &advance(), 0.0);
            let centered_view = camera.vr_view(0.0);
            anchor.follow_head(centered_view, head, mode).expect("centered entry");
            let gaze = centered_view
                .inverse()
                .transform_vector3(anchor.relative_head_rotation(head).expect("rotation") * Vec3::NEG_Z);
            let to_avatar = world.agent.position - anchor.head_position(head).expect("head");
            assert!(gaze.truncate().normalize().dot(to_avatar.truncate().normalize()) > 0.999);
            let orientation = centered_view.inverse().transform_vector3(Vec3::NEG_Z);
            for _ in 0..20 {
                let view = camera.vr_view(0.0);
                camera.vr_tracking(Some(vr_sample(&anchor, head, view, mode)));
                camera.vr_request(vr::FramingInput { recenter: true, zoom: 0.0 });
                camera.update_vr(&mut world, &settings, &advance(), 0.0);
                anchor.follow_head(camera.vr_view(0.0), head, mode).expect("reframe");
                assert!(
                    camera
                        .vr_view(0.0)
                        .inverse()
                        .transform_vector3(Vec3::NEG_Z)
                        .abs_diff_eq(orientation, 1e-5)
                );
            }
            let height = camera.position.z;
            let actual_height = anchor.head_position(head).expect("head").z;
            for zoom in [1.0, -1.0, 0.0] {
                for _ in 0..60 {
                    let view = camera.vr_view(0.0);
                    camera.vr_tracking(Some(vr_sample(&anchor, head, view, mode)));
                    camera.vr_request(vr::FramingInput { recenter: false, zoom });
                    camera.update_vr(&mut world, &settings, &advance(), 0.0);
                    anchor.follow_head(camera.vr_view(0.0), head, mode).expect("zoom");
                    assert_eq!(camera.position.z, height, "zoom and release must hold nominal height");
                    assert!((anchor.head_position(head).expect("head").z - actual_height).abs() < 1e-4);
                }
            }
            let mut wheel_settings = settings.clone();
            let before = camera.position;
            for _ in 0..20 {
                let view = camera.vr_view(0.0);
                camera.vr_tracking(Some(vr_sample(&anchor, head, view, mode)));
                camera.scroll(-20.0, false, false, &mut world.agent, &mut wheel_settings);
                camera.update_vr(&mut world, &settings, &advance(), 0.0);
                anchor.follow_head(camera.vr_view(0.0), head, mode).expect("wheel");
                assert!(!camera.mouselook());
                assert_eq!(camera.position.z, height);
            }
            assert!(camera.position.distance(before) > 0.01, "wheel visibly dollies the VR camera");
            let head = Pose {
                position: head.position + Vec3::X * 0.6,
                ..head
            };
            for _ in 0..180 {
                let view = camera.vr_view(0.0);
                camera.vr_tracking(Some(vr_sample(&anchor, head, view, mode)));
                camera.gamepad_zoom(1.0, 0.016, &mut world.agent, &settings);
                camera.update_vr(&mut world, &settings, &advance(), 0.0);
                anchor.follow_head(camera.vr_view(0.0), head, mode).expect("close zoom");
            }
            let radius = (world.agent.position - anchor.head_position(head).expect("head"))
                .truncate()
                .length();
            assert!((radius - VR_AVATAR_MIN_DOLLY).abs() < 0.025, "tracked eye radius was {radius}");
            assert!(camera.third_person());
        }
    }
    #[test]
    fn vr_avatar_target_selection_uses_native_travel_without_front_view_or_body_rotation() {
        use aurora_render::stereo_view::{Anchor, Pose, RigMode};
        let settings = CameraSettings {
            smoothing: 10.0,
            ..CameraSettings::default()
        };
        let mut tick = Instant::now();
        let mut advance = || {
            tick += std::time::Duration::from_millis(16);
            FrameInput { now: tick, ..frame(0.016) }
        };
        let mut world = world_at(Vec3::new(128.0, 128.0, 25.0));
        for event in crate::demo::events() {
            world.apply(event);
        }
        let id = crate::ui::people::nearby(&world)
            .into_iter()
            .find(|row| focus_object_geom(&world, &row.0, Instant::now()).is_some_and(|g| g.avatar))
            .expect("avatar")
            .0;
        world.avatar_shape_dz.insert(id, 0.7);
        let mut camera = Camera::default();
        camera.start_free(&mut world.agent, &settings);
        camera.enter_vr_mode(VrView::Avatar, &mut world.agent, &settings, 0.0);
        camera.update_vr(&mut world, &settings, &advance(), 0.0);
        let initial = Pose {
            position: Vec3::new(0.3, 1.6, -0.2),
            orientation: Quat::from_rotation_y(0.3),
        };
        let mut head = Pose {
            position: initial.position,
            orientation: Quat::from_rotation_y(1.0),
        };
        let mut anchor = Anchor::new(camera.vr_view(0.0), initial).expect("entry");
        let mode = RigMode::Avatar;
        anchor.follow_head(camera.vr_view(0.0), head, mode).expect("head turn");
        camera.vr_tracking(Some(vr_sample(&anchor, head, camera.vr_view(0.0), mode)));
        let before = camera.position;
        let heading_before = camera.vr_view(0.0).inverse().transform_vector3(Vec3::NEG_Z);
        let body = world.agent.position;
        let yaw = world.agent.yaw;
        let geometry = focus_object_geom(&world, &id, Instant::now()).expect("geometry");
        camera.zoom_avatar((id, geometry), &mut world.agent, &settings);
        // Put a player-local collision plane directly across the requested
        // People zoom travel, where the desktop camera would pass it.
        let destination = camera.focus_target + camera.focus_offset_target;
        let normal = (destination - before).with_z(0.0).normalize();
        let plane = normal.extend((before + normal * 0.1).dot(normal));
        camera.set_collide_plane(plane, &settings);

        assert_eq!(camera.position, before);
        assert_eq!(camera.gamepad_avatar_target(), Some(id));
        assert!(camera.free().is_none());
        let mut dropped_tracking = false;
        for frame in 0..180 {
            if frame == 10 {
                head.position += Vec3::new(0.45, 0.0, 0.25);
                head.orientation = Quat::from_rotation_y(0.65) * Quat::from_rotation_x(-0.4);
            }
            let mode = RigMode::Avatar;
            let view = camera.vr_view(0.0);
            camera.vr_tracking(Some(vr_sample(&anchor, head, view, mode)));
            camera.update_vr(&mut world, &settings, &advance(), 0.0);
            if camera.anim.is_none() && !dropped_tracking {
                // Lose the sample after travel has requested its correction,
                // then regain tracking at a different head pose without input.
                dropped_tracking = true;
                camera.vr_tracking(None);
                camera.update_vr(&mut world, &settings, &advance(), 0.0);
                head.position.x += 0.3;
                head.orientation = Quat::from_rotation_y(0.9) * Quat::from_rotation_x(-0.2);
            }
            assert!(
                camera
                    .vr_view(0.0)
                    .inverse()
                    .transform_vector3(Vec3::NEG_Z)
                    .abs_diff_eq(heading_before, 1e-5)
            );
            anchor.follow_head(camera.vr_view(0.0), head, mode).expect("pan");
        }
        assert!(dropped_tracking);
        assert_eq!(world.agent.position, body);
        assert_eq!(world.agent.yaw, yaw);
        assert!(
            camera.position.dot(normal) > plane.w + 0.25,
            "People zoom must travel beyond the player-local collision plane"
        );
        assert!(
            camera.anim.is_none(),
            "native target travel completes within its normal animation time"
        );
        let gaze = camera
            .vr_view(0.0)
            .inverse()
            .transform_vector3(anchor.relative_head_rotation(head).expect("rotation") * Vec3::NEG_Z)
            .normalize();
        let index = world.objects.index_of_uuid(&id).expect("avatar index");
        let (rendered_root, _, _) = Scene::object_transform(&world, index, advance().now, 0).expect("rendered avatar");
        let focus = rendered_root + Vec3::Z * AVATAR_ZOOM_FOCUS_Z;
        let to_avatar = focus - anchor.head_position(head).expect("head");
        assert!(
            (to_avatar - gaze * AVATAR_ZOOM_DISTANCE).length() < 0.08,
            "tracked focus should be 2.5 m down the center sightline: {to_avatar:?}, gaze {gaze:?}"
        );
        let to_avatar = to_avatar.normalize();
        assert!(
            gaze.dot(to_avatar) > 0.999,
            "arrival must be framed for actual turned-head gaze: {gaze:?}, {to_avatar:?}"
        );
        camera.set_collide_plane(Vec4::ZERO, &settings);
        camera.vr_resume_avatar_follow(&mut world.agent, &settings);
        assert!(camera.focus_on_avatar, "movement returns to the player follow camera");
        assert!(camera.gamepad_avatar_target().is_none(), "movement releases the selected avatar");
        camera.update_vr(&mut world, &settings, &advance(), 0.0);
        let heading = camera.vr_view(0.0).inverse().transform_vector3(Vec3::NEG_Z);
        assert!(
            heading.abs_diff_eq(heading_before, 1e-5),
            "return travel must keep the viewing direction"
        );
        camera.zoom_avatar((id, geometry), &mut world.agent, &settings);
        camera.vr_reset_avatar_view(&mut world.agent, &settings);
        head.orientation = Quat::from_rotation_y(-0.4);
        for _ in 0..180 {
            let view = camera.vr_view(0.0);
            anchor.follow_head(view, head, mode).expect("return to player");
            camera.vr_tracking(Some(vr_sample(&anchor, head, view, mode)));
            camera.update_vr(&mut world, &settings, &advance(), 0.0);
        }
        let view = camera.vr_view(0.0);
        anchor.follow_head(view, head, mode).expect("centered return");
        let gaze = view
            .inverse()
            .transform_vector3(anchor.relative_head_rotation(head).expect("rotation") * Vec3::NEG_Z);
        let to_player = world.agent.position - anchor.head_position(head).expect("head");
        assert!(gaze.truncate().normalize().dot(to_player.truncate().normalize()) > 0.999);
        assert!(view.inverse().transform_vector3(Vec3::NEG_Z).abs_diff_eq(heading_before, 1e-5));
    }
    #[test]
    fn vr_body_catchup_uses_actual_walk_displacement_without_reapplying_it_to_the_head() {
        use crate::agent::MoveInput;
        use aurora_render::stereo_view::{Anchor, Pose, RigMode};
        let settings = CameraSettings::default();
        let mut world = world_at(Vec3::new(128.0, 128.0, 25.0));
        world
            .agent
            .on_server_update(world.agent.position, Vec3::ZERO, Vec3::ZERO, false, true);
        let mut camera = Camera::default();
        camera.enter_vr_mode(VrView::FirstPerson, &mut world.agent, &settings, 0.0);
        camera.update_vr(&mut world, &settings, &frame(0.016), 0.0);
        let initial = Pose {
            position: Vec3::new(0.0, 1.6, 0.0),
            orientation: Quat::IDENTITY,
        };
        let head = Pose {
            position: initial.position + Vec3::X * 0.5,
            ..initial
        };
        let mut anchor = Anchor::new(camera.vr_view(0.0), initial).expect("entry");
        anchor
            .follow_head(camera.vr_view(0.0), head, RigMode::FirstPerson)
            .expect("physical lean");
        let expected = anchor.head_position(head).expect("head");
        let body_start = camera.vr_body_root();
        let mut follow = vr::BodyFollow::default();
        follow.accepted_root(body_start);
        for _ in 0..90 {
            let heading = follow.request(
                camera.vr_body_root(),
                Some(anchor.head_position(head).expect("head")),
                true,
                false,
                0.016,
            );
            let input = if let Some(yaw) = heading {
                world.agent.yaw = yaw;
                MoveInput {
                    forward: true,
                    ..Default::default()
                }
            } else {
                MoveInput::default()
            };
            world.agent.simulate_locally(&input, true, None, 0.016, true);
            world.agent.update(&input, true, 0.016, 1.0);
            camera.update_vr(&mut world, &settings, &frame(0.016), 0.0);
            camera.vr_body_offset(follow.accepted_root(camera.vr_body_root()));
            anchor.follow_head(camera.vr_view(0.0), head, RigMode::FirstPerson).expect("follow");
            assert!(
                anchor
                    .head_position(head)
                    .expect("head")
                    .truncate()
                    .abs_diff_eq(expected.truncate(), 1e-4)
            );
        }
        assert!(camera.vr_body_root().truncate().distance(body_start.truncate()) > 0.1);
        assert!(camera.vr_body_root().truncate().distance(expected.truncate()) < vr::FOLLOW_START);
        let before = anchor.head_position(head).expect("head");
        let root = camera.vr_body_root();
        follow.request(root, Some(before), true, true, 0.016);
        world.agent.yaw = 0.0;
        let input = MoveInput {
            forward: true,
            ..Default::default()
        };
        world.agent.simulate_locally(&input, true, None, 0.016, true);
        world.agent.update(&input, true, 0.016, 1.0);
        camera.update_vr(&mut world, &settings, &frame(0.016), 0.0);
        camera.vr_body_offset(follow.accepted_root(camera.vr_body_root()));
        anchor.follow_head(camera.vr_view(0.0), head, RigMode::FirstPerson).expect("manual");
        assert!(
            (anchor.head_position(head).expect("head") - before)
                .truncate()
                .abs_diff_eq((camera.vr_body_root() - root).truncate(), 1e-4)
        );
    }

    #[test]
    fn vr_first_person_ignores_standing_eye_animation_shake_and_artificial_pitch() {
        let settings = CameraSettings {
            mouselook_follow_eyes: true,
            ..Default::default()
        };
        for seated in [false] {
            let mut world = hover_world(seated);
            let mut camera = Camera::default();
            camera.change_to_mouselook(&mut world.agent, &settings, false);
            let mut previous = None;
            for eyes in [Vec3::new(0.1, 0.0, 0.65), Vec3::new(-0.3, 0.2, 0.1)] {
                let mut input = frame(1.0 / 60.0);
                input.eye_offset = Some(eyes);
                input.eye_midpoint = Some(eyes);
                camera.update(&mut world, &settings, &input);
                camera.shake = Vec3::new(0.2, 0.1, -0.1);
                world.agent.pitch = 0.8;
                camera.stabilize_vr(&world.agent);
                let view = camera.vr_view(world.agent.yaw);
                let position = view.inverse().w_axis.truncate();
                assert!(position.abs_diff_eq(camera.avatar.position + Vec3::Z * HEAD_HEIGHT, 1e-5));
                assert_eq!(camera.shake, Vec3::ZERO);
                assert!(view.inverse().transform_vector3(Vec3::NEG_Z).z.abs() < 1e-5);
                if let Some(previous) = previous {
                    assert!(position.abs_diff_eq(previous, 1e-5));
                }
                previous = Some(position);
            }
        }
    }

    /// #4725 review: the gamepad's reset view, which the Controls window's
    /// reset view runs in the headset, clears a pan of the headset's avatar
    /// view, as its old orbit reset did.
    #[test]
    fn the_gamepad_reset_view_clears_the_headset_avatar_pan() {
        let settings = CameraSettings::default();
        let mut world = world_at(Vec3::new(128.0, 128.0, 25.0));
        let mut camera = Camera::default();
        settle(&mut camera, &mut world, &settings);
        camera.enter_vr_mode(VrView::Avatar, &mut world.agent, &settings, 0.0);
        camera.gamepad_pan(glam::Vec2::new(0.6, 0.4), &mut world.agent, &settings);
        assert!(camera.avatar_pan_offset.length() > 0.5);
        assert!(camera.gamepad_pan_active);
        assert!(camera.reset_gamepad_camera_view(camera.vr_mode, &mut world.agent, &settings, false));
        assert_eq!(camera.avatar_pan_offset, Vec3::ZERO);
        assert!(!camera.gamepad_pan_active);
        assert!(camera.third_person(), "the headset keeps its avatar view");
        assert_eq!(camera.vr_mode, Some(VrView::Avatar));
    }

    /// #4725 review: a flycam, the headset's or the joystick's, is levelled
    /// by the reset view and keeps flying (the gamepad still moves it).
    #[test]
    fn the_gamepad_reset_view_levels_a_flycam_and_keeps_it() {
        let settings = CameraSettings::default();
        let level = |camera: &Camera| {
            let cam = camera.flycam.expect("still flying");
            assert!(cam.forward().z.abs() < 1e-4, "levelled: {:?}", cam.forward());
        };
        // the headset's flycam
        let mut world = world_at(Vec3::new(128.0, 128.0, 25.0));
        let mut camera = Camera::default();
        settle(&mut camera, &mut world, &settings);
        camera.enter_vr_mode(VrView::Flycam, &mut world.agent, &settings, 0.0);
        let cam = camera.flycam.as_mut().expect("VR flycam");
        cam.rotation = Quat::from_rotation_y(-0.5) * cam.rotation;
        let position = cam.position;
        assert!(camera.reset_gamepad_camera_view(camera.vr_mode, &mut world.agent, &settings, false));
        level(&camera);
        assert_eq!(camera.flycam.map(|cam| cam.position), Some(position));
        assert_eq!(camera.vr_mode, Some(VrView::Flycam));
        // the joystick's flycam on the desktop
        let mut world = world_at(Vec3::new(128.0, 128.0, 25.0));
        let mut camera = Camera::default();
        settle(&mut camera, &mut world, &settings);
        camera.start_flycam(&settings, false);
        let cam = camera.flycam.as_mut().expect("joystick flycam");
        cam.rotation = Quat::from_rotation_y(0.4) * cam.rotation;
        assert!(camera.reset_gamepad_camera_view(camera.vr_mode, &mut world.agent, &settings, true));
        level(&camera);
        // the desktop follow camera is the app's to reset
        let mut world = world_at(Vec3::new(128.0, 128.0, 25.0));
        let mut camera = Camera::default();
        settle(&mut camera, &mut world, &settings);
        assert!(!camera.reset_gamepad_camera_view(camera.vr_mode, &mut world.agent, &settings, false));
    }

    /// #4725 review: the app's headset view decides, not the camera's. A
    /// camera replaced at logout while the headset stayed engaged has no
    /// view; reading its own sent the app's reset back and forth without
    /// end (`App::reset_gamepad_view`, `App::reset_camera_view`).
    #[test]
    fn the_gamepad_reset_view_follows_the_app_headset_view() {
        let settings = CameraSettings::default();
        let mut world = world_at(Vec3::new(128.0, 128.0, 25.0));
        let mut camera = Camera::default();
        settle(&mut camera, &mut world, &settings);
        assert_eq!(camera.vr_mode, None);
        assert!(camera.reset_gamepad_camera_view(Some(VrView::Avatar), &mut world.agent, &settings, false));
        assert!(camera.reset_gamepad_camera_view(Some(VrView::Flycam), &mut world.agent, &settings, false));
        assert!(!camera.reset_gamepad_camera_view(None, &mut world.agent, &settings, false));
    }

    /// #4725 review: the Controls window's reset view leaves the avatar's
    /// heading alone even with "Esc turns the avatar" on (Firestorm's
    /// reset_view button never reads ResetViewTurnsAvatar), and ends the
    /// photo free camera.
    #[test]
    fn the_controls_reset_view_never_turns_the_avatar() {
        let s = CameraSettings {
            reset_view_turns_avatar: true,
            ..Default::default()
        };
        let mut w = world_at(Vec3::new(128.0, 128.0, 25.0));
        let mut cam = Camera::default();
        settle(&mut cam, &mut w, &s);
        let rest = cam.position;
        let mut agent = w.agent.clone();
        cam.orbit_drag(-200.0, 60.0, 1.0, &mut agent);
        assert!(cam.orbit_yaw != 0.0);
        let heading = agent.yaw;
        cam.start_free(&mut agent, &s);
        assert!(cam.free().is_some());
        cam.reset_controls_view(&mut agent, &s);
        assert!(cam.free().is_none(), "the photo free camera ends");
        assert_eq!((cam.orbit_yaw, cam.pitch, cam.zoom_fraction), (0.0, 0.0, 1.0));
        assert_eq!(agent.yaw, heading, "the avatar keeps its heading");
        w.agent = agent;
        settle(&mut cam, &mut w, &s);
        assert!(
            cam.position.distance(rest) < 0.05,
            "behind the avatar: {:?} vs {rest:?}",
            cam.position
        );
    }

    #[test]
    fn desktop_pan_point_survives_movement_orbit_zoom_and_resets_at_explicit_boundaries() {
        let settings = CameraSettings::default();
        let mut world = world_at(Vec3::new(128.0, 128.0, 25.0));
        for event in crate::demo::events() {
            world.apply(event);
        }
        let mut camera = Camera::default();
        settle(&mut camera, &mut world, &settings);
        camera.gamepad_pan(glam::Vec2::new(0.6, 0.4), &mut world.agent, &settings);
        settle(&mut camera, &mut world, &settings);
        let pan = camera.avatar_pan_offset;
        let point = camera.target - world.agent.position;
        assert!(pan.truncate().length() > 0.5 && pan.z > 0.3);
        world.agent.position += Vec3::new(1.5, -0.7, 0.2);
        camera.reset_view(&mut world.agent, &settings, true, false, true, false);
        camera.joystick_orbit_yaw(0.8, 0.2, &mut world.agent);
        camera.gamepad_zoom(0.5, 0.2, &mut world.agent, &settings);
        settle(&mut camera, &mut world, &settings);
        assert_eq!(camera.avatar_pan_offset, pan);
        assert!((camera.target - world.agent.position).abs_diff_eq(point, 1e-4));
        assert!(camera.gamepad_pan_follows_player());
        let id = crate::ui::people::nearby(&world)
            .into_iter()
            .find(|row| focus_object_geom(&world, &row.0, Instant::now()).is_some_and(|g| g.avatar))
            .unwrap()
            .0;
        let index = world.objects.index_of_uuid(&id).unwrap();
        let target = pick_focus_object(&world, index, Instant::now()).unwrap();
        camera.zoom_avatar(target, &mut world.agent, &settings);
        assert_eq!(camera.avatar_pan_offset, Vec3::ZERO, "explicit target cycling resets pan");
        settle(&mut camera, &mut world, &settings);
        camera.gamepad_pan(glam::Vec2::new(0.2, 0.3), &mut world.agent, &settings);
        settle(&mut camera, &mut world, &settings);
        let other_pan = camera.avatar_pan_offset;
        camera.reset_view(&mut world.agent, &settings, true, false, true, false);
        settle(&mut camera, &mut world, &settings);
        assert!(camera.gamepad_pan_follows_player());
        assert_eq!(camera.avatar_pan_offset, other_pan, "movement return retains the pan level");
        camera.handle_reset_view(&mut world.agent, &settings);
        settle(&mut camera, &mut world, &settings);
        assert_eq!(camera.avatar_pan_offset, Vec3::ZERO);
        assert!(!camera.gamepad_pan_active);
        camera.gamepad_pan(glam::Vec2::new(-0.4, 0.3), &mut world.agent, &settings);
        camera.start_flycam(&settings, false);
        assert_eq!(camera.avatar_pan_offset, Vec3::ZERO);
        assert!(!camera.gamepad_pan_active);
    }

    #[test]
    fn vr_pan_point_stays_centered_after_new_movement_orbit_and_zoom_input() {
        use aurora_render::stereo_view::{Anchor, Pose, RigMode};
        let settings = CameraSettings::default();
        let mut world = world_at(Vec3::new(128.0, 128.0, 25.0));
        let mut camera = Camera::default();
        let yaw = camera.enter_vr_mode(VrView::Avatar, &mut world.agent, &settings, 0.0);
        camera.update_vr(&mut world, &settings, &frame(0.016), yaw);
        let mut head = Pose {
            position: Vec3::Y * 1.6,
            orientation: Quat::IDENTITY,
        };
        let mut anchor = Anchor::new(camera.vr_view(yaw), head).unwrap();
        anchor.follow_head(camera.vr_view(yaw), head, RigMode::Avatar).unwrap();
        // The renderer publishes the last submitted rig, before input mutates
        // the native camera pose for zoom/orbit.
        let presented = std::cell::Cell::new(camera.vr_view(yaw));
        let tick = |camera: &mut Camera, world: &mut World, anchor: &mut Anchor, head: Pose| {
            camera.vr_tracking(Some(vr_sample(anchor, head, presented.get(), RigMode::Avatar)));
            camera.update_vr(world, &settings, &frame(0.016), yaw);
            presented.set(camera.vr_view(yaw));
            anchor.follow_head(presented.get(), head, RigMode::Avatar).unwrap();
        };
        head.orientation = Quat::from_rotation_y(0.5);
        camera.vr_tracking(Some(vr_sample(&anchor, head, presented.get(), RigMode::Avatar)));
        let gaze = presented
            .get()
            .inverse()
            .transform_vector3(anchor.relative_head_rotation(head).unwrap() * Vec3::NEG_Z);
        let expected_left = Vec3::Z.cross(gaze).normalize();
        camera.gamepad_pan(glam::Vec2::new(0.6, 0.4), &mut world.agent, &settings);
        assert!((camera.avatar_pan_offset - expected_left * 0.6 - Vec3::Z * 0.4).length() < 1e-5);
        for _ in 0..180 {
            tick(&mut camera, &mut world, &mut anchor, head);
        }
        let pan = camera.avatar_pan_offset;
        for action in ["movement", "orbit", "zoom"] {
            head.position += Vec3::X * 0.05;
            head.orientation *= Quat::from_rotation_y(0.25);
            match action {
                "movement" => {
                    world.agent.position += Vec3::new(1.0, -0.5, 0.0);
                    camera.vr_request_movement_framing(true);
                }
                "orbit" => {
                    camera.joystick_orbit_yaw(0.8, 0.2, &mut world.agent);
                    camera.vr_request_orbit_framing(true);
                }
                _ => camera.gamepad_zoom(0.6, 0.2, &mut world.agent, &settings),
            }
            for _ in 0..180 {
                tick(&mut camera, &mut world, &mut anchor, head);
            }
            assert_eq!(camera.avatar_pan_offset, pan);
            assert!(camera.vr_pan_offset.abs_diff_eq(pan, 1e-4));
            let gaze = camera
                .vr_view(yaw)
                .inverse()
                .transform_vector3(anchor.relative_head_rotation(head).unwrap() * Vec3::NEG_Z);
            let to_point = world.agent.position + pan - anchor.head_position(head).unwrap();
            assert!(gaze.truncate().normalize().dot(to_point.truncate().normalize()) > 0.999, "{action}");
        }
        camera.vr_reset_avatar_view(&mut world.agent, &settings);
        for _ in 0..180 {
            tick(&mut camera, &mut world, &mut anchor, head);
        }
        assert_eq!(camera.avatar_pan_offset, Vec3::ZERO);
        assert!(camera.vr_pan_offset.length() < 1e-4);
        camera.gamepad_pan(glam::Vec2::new(0.2, -0.3), &mut world.agent, &settings);
        camera.enter_vr_mode(VrView::FirstPerson, &mut world.agent, &settings, yaw);
        camera.enter_vr_mode(VrView::Avatar, &mut world.agent, &settings, yaw);
        assert_eq!(camera.avatar_pan_offset, Vec3::ZERO);
    }

    #[test]
    fn vr_avatar_reset_clears_pan_without_changing_zoom_or_heading() {
        use aurora_render::stereo_view::{Anchor, Pose, RigMode};
        let settings = CameraSettings::default();
        let mut world = world_at(Vec3::new(128.0, 128.0, 25.0));
        let mut camera = Camera::default();
        let yaw = camera.enter_vr_mode(VrView::Avatar, &mut world.agent, &settings, 0.0);
        camera.update_vr(&mut world, &settings, &frame(0.016), yaw);
        let mut head = Pose {
            position: Vec3::Y * 1.6,
            orientation: Quat::IDENTITY,
        };
        let mut anchor = Anchor::new(camera.vr_view(yaw), head).expect("anchor");
        anchor.follow_head(camera.vr_view(yaw), head, RigMode::Avatar).expect("follow");
        camera.vr_tracking(Some(vr_sample(&anchor, head, camera.vr_view(yaw), RigMode::Avatar)));
        camera.gamepad_pan_vertical(0.4, &mut world.agent, &settings);
        camera.gamepad_zoom(0.5, 0.2, &mut world.agent, &settings);
        for _ in 0..120 {
            camera.update_vr(&mut world, &settings, &frame(0.016), yaw);
            anchor.follow_head(camera.vr_view(yaw), head, RigMode::Avatar).expect("settled");
            camera.vr_tracking(Some(vr_sample(&anchor, head, camera.vr_view(yaw), RigMode::Avatar)));
        }
        assert!(camera.avatar_pan_offset.z > 0.3);
        let zoom = camera.zoom_fraction;
        let height = camera.position.z - camera.vr_pan_offset.z;
        let heading = camera.vr_view(yaw).inverse().transform_vector3(Vec3::NEG_Z);
        for turn in [0.3, -0.6] {
            head.orientation = Quat::from_rotation_y(turn);
            camera.vr_tracking(Some(vr_sample(&anchor, head, camera.vr_view(yaw), RigMode::Avatar)));
            camera.vr_reset_avatar_view(&mut world.agent, &settings);
            for _ in 0..120 {
                camera.update_vr(&mut world, &settings, &frame(0.016), yaw);
                anchor.follow_head(camera.vr_view(yaw), head, RigMode::Avatar).expect("reset");
                camera.vr_tracking(Some(vr_sample(&anchor, head, camera.vr_view(yaw), RigMode::Avatar)));
            }
            let view = camera.vr_view(yaw).inverse();
            assert!(view.transform_vector3(Vec3::NEG_Z).abs_diff_eq(heading, 1e-5));
            assert!((camera.position.z - height).abs() < 1e-4);
            assert_eq!(camera.avatar_pan_offset, Vec3::ZERO);
            assert!(camera.vr_pan_offset.length() < 1e-4);
            assert_eq!(camera.zoom_fraction, zoom);
            let gaze = view.transform_vector3(anchor.relative_head_rotation(head).unwrap() * Vec3::NEG_Z);
            let to_player = world.agent.position - anchor.head_position(head).unwrap();
            assert!(gaze.truncate().normalize().dot(to_player.truncate().normalize()) > 0.999);
        }
    }

    #[test]
    fn vr_first_person_entry_uses_drawn_avatar_heading_instead_of_camera_yaw() {
        let settings = CameraSettings::default();
        let mut world = hover_world(false);
        world.agent.yaw = -0.8;
        world.bodies.insert(world.agent_id, crate::world::body::Body::new(Vec3::Y));
        let facing = Camera::vr_avatar_yaw(&world, &settings, Instant::now());
        assert!((facing - std::f32::consts::FRAC_PI_2).abs() < 1e-5);
        let mut camera = Camera::default();
        let yaw = camera.enter_vr_mode(VrView::FirstPerson, &mut world.agent, &settings, facing);
        assert!((yaw - facing).abs() < 1e-5);
        assert_eq!(world.agent.yaw, -0.8);
    }

    #[test]
    fn vr_seated_cameras_follow_vehicle_turns_without_losing_orbit_or_zoom() {
        let settings = CameraSettings {
            smoothing: 10.0,
            ..Default::default()
        };
        for (mode, orbit) in [(VrView::FirstPerson, false), (VrView::Avatar, false), (VrView::Avatar, true)] {
            let mut world = hover_world(true);
            let avatar_index = world.objects.index_of_uuid(&world.agent_id).unwrap();
            let seat = world.objects.parent_of(world.objects.get(avatar_index).unwrap()).unwrap();
            let seat_id = world.objects.get(seat).unwrap().full_id;
            let mut camera = Camera::default();
            settle(&mut camera, &mut world, &settings);
            camera.on_sit_response(seat_id, Vec3::new(-4.0, 0.0, 2.0), Vec3::Z, false);
            let facing = Camera::vr_avatar_yaw(&world, &settings, Instant::now());
            let yaw = camera.enter_vr_mode(mode, &mut world.agent, &settings, facing);
            if mode == VrView::FirstPerson {
                assert!((yaw - facing).abs() < 1e-5);
            }
            for _ in 0..480 {
                camera.update_vr(&mut world, &settings, &frame(0.016), yaw);
            }
            if orbit {
                camera.joystick_orbit_yaw(1.0, 0.2, &mut world.agent);
                for _ in 0..480 {
                    camera.update_vr(&mut world, &settings, &frame(0.016), yaw);
                }
            }
            let before = camera.vr_view(yaw).inverse();
            let offset = before.w_axis.truncate() - camera.avatar.position;
            let heading = before.transform_vector3(Vec3::NEG_Z);
            let zoom = camera.zoom_fraction;
            let original = world.objects.get(seat).unwrap().rotation;
            let original_position = world.objects.get(seat).unwrap().position;
            for step in 1..=60 {
                let angle = step as f32 * 0.02;
                let rotation = Quat::from_rotation_z(angle);
                world.objects.get_mut(seat).unwrap().rotation = rotation * original;
                world.objects.get_mut(seat).unwrap().position = original_position + Vec3::new(angle, angle * 0.5, 0.0);
                camera.update_vr(&mut world, &settings, &frame(0.016), yaw);
                let view = camera.vr_view(yaw).inverse();
                assert!(
                    view.transform_vector3(Vec3::NEG_Z).abs_diff_eq(rotation * heading, 2e-4),
                    "{mode:?}, orbit={orbit}, angle={angle}, forward={:?}, expected={:?}",
                    view.transform_vector3(Vec3::NEG_Z),
                    rotation * heading
                );
                assert!(
                    (view.w_axis.truncate() - camera.avatar.position).abs_diff_eq(rotation * offset, 2e-3),
                    "{mode:?}, orbit={orbit}, angle={angle}"
                );
                assert_eq!(camera.zoom_fraction, zoom);
            }
        }
    }

    #[test]
    fn vr_seated_first_person_uses_posed_eyes_on_entry_and_mode_switch() {
        let settings = CameraSettings::default();
        for ground in [false, true] {
            let mut world = hover_world(!ground);
            world.agent.ground_sit = ground;
            let mut camera = Camera::default();
            settle(&mut camera, &mut world, &settings);
            for mode in [VrView::FirstPerson, VrView::Avatar, VrView::FirstPerson] {
                camera.enter_vr_mode(mode, &mut world.agent, &settings, 0.0);
                for eyes in [None, Some(Vec3::new(0.6, -0.2, 0.15)), Some(Vec3::new(0.2, 0.1, 0.9))] {
                    let mut frame = frame(0.016);
                    frame.eye_offset = eyes;
                    camera.update_vr(&mut world, &settings, &frame, 0.4);
                    if mode != VrView::FirstPerson {
                        continue;
                    }
                    let expected = camera.mouselook_eye(&world.agent, &settings, &frame);
                    let inverse = camera.vr_view(0.4).inverse();
                    assert!(inverse.w_axis.truncate().abs_diff_eq(expected, 1e-5));
                    assert!(inverse.transform_vector3(Vec3::NEG_Z).z.abs() < 1e-5);
                    assert!(camera.position.abs_diff_eq(expected, 1e-5));
                }
            }
        }
    }

    #[test]
    fn seated_camera_policy_allows_desktop_custom_views_and_vr_player_controls() {
        let settings = CameraSettings {
            smoothing: 0.0,
            ..Default::default()
        };
        for vr in [false, true] {
            for source in ["seat", "script-position", "script-focus", "script-open", "none"] {
                let mut world = hover_world(true);
                let mut camera = Camera::default();
                settle(&mut camera, &mut world, &settings);
                let avatar = world.objects.index_of_uuid(&world.agent_id).unwrap();
                let seat = world.objects.parent_of(world.objects.get(avatar).unwrap()).unwrap();
                let seat_id = world.objects.get(seat).unwrap().full_id;
                if source == "seat" {
                    camera.on_sit_response(seat_id, Vec3::new(-5.0, 0.0, 2.0), Vec3::Z, false);
                } else if source.starts_with("script") {
                    let lock = match source {
                        "script-position" => 21,
                        "script-focus" => 22,
                        _ => 21,
                    };
                    world.scripted_camera.set(
                        seat_id,
                        world.main_region.unwrap(),
                        &[(12, 1.0), (7, 5.0), (lock, if source == "script-open" { 0.0 } else { 1.0 })],
                        Vec3::ZERO,
                    );
                }
                if vr {
                    camera.enter_vr_mode(VrView::Avatar, &mut world.agent, &settings, 0.0);
                }
                for _ in 0..240 {
                    if vr {
                        camera.update_vr(&mut world, &settings, &frame(0.016), 0.0);
                    } else {
                        camera.update(&mut world, &settings, &frame(0.016));
                    }
                }
                let eye = camera.position;
                let at = camera.target;
                camera.joystick_orbit_yaw(1.0, 0.2, &mut world.agent);
                camera.gamepad_zoom(0.7, 0.2, &mut world.agent, &settings);
                camera.gamepad_pan_vertical(0.4, &mut world.agent, &settings);
                for _ in 0..240 {
                    // Movement uses this native reset entry point every frame.
                    if !vr {
                        camera.reset_view(&mut world.agent, &settings, true, false, false, true);
                    }
                    if vr {
                        camera.update_vr(&mut world, &settings, &frame(0.016), 0.0);
                    } else {
                        camera.update(&mut world, &settings, &frame(0.016));
                    }
                }
                assert!(camera.position.distance(eye) > 0.1, "{source}, vr={vr}");
                if vr {
                    assert!((camera.vr_pan_offset.z - 0.4).abs() < 1e-4);
                    assert!(camera.third_person());
                    assert!(!camera.follow_available);
                } else {
                    assert!(camera.seated_manual_view());
                    assert!(camera.focus_target.z > at.z + 0.3);
                }
            }
        }
    }

    #[test]
    fn vr_seated_pan_ignores_the_standing_avatar_camera_plane() {
        let settings = CameraSettings::default();
        let mut world = hover_world(true);
        let mut camera = Camera::default();
        camera.enter_vr_mode(VrView::Avatar, &mut world.agent, &settings, 0.0);
        for _ in 0..120 {
            camera.update_vr(&mut world, &settings, &frame(0.016), 0.0);
        }
        let height = camera.position.z;
        camera.set_collide_plane(Vec4::new(0.0, 0.0, 1.0, height + 0.1), &settings);
        camera.gamepad_pan_vertical(0.4, &mut world.agent, &settings);
        for _ in 0..120 {
            camera.update_vr(&mut world, &settings, &frame(0.016), 0.0);
        }
        assert!(camera.position.z > height + 0.3);
    }

    #[test]
    fn adjustable_desktop_vehicle_camera_keeps_pan_zoom_and_orbit_while_turning() {
        let settings = CameraSettings {
            smoothing: 0.0,
            ..Default::default()
        };
        let mut world = hover_world(true);
        let mut camera = Camera::default();
        settle(&mut camera, &mut world, &settings);
        camera.joystick_orbit_yaw(0.8, 0.2, &mut world.agent);
        camera.gamepad_zoom(0.5, 0.2, &mut world.agent, &settings);
        camera.gamepad_pan_vertical(0.3, &mut world.agent, &settings);
        settle(&mut camera, &mut world, &settings);
        let offset = camera.position - camera.avatar.position;
        let forward = camera.forward();
        let radius = camera.focus_offset_target.length();
        let avatar = world.objects.index_of_uuid(&world.agent_id).unwrap();
        let seat = world.objects.parent_of(world.objects.get(avatar).unwrap()).unwrap();
        let original = world.objects.get(seat).unwrap().rotation;
        for step in 1..=60 {
            let rotation = Quat::from_rotation_z(step as f32 * 0.02);
            world.objects.get_mut(seat).unwrap().rotation = rotation * original;
            camera.reset_view(&mut world.agent, &settings, true, false, false, true);
            camera.update(&mut world, &settings, &frame(0.016));
            assert!(camera.seated_manual_view());
            assert!((camera.position - camera.avatar.position).abs_diff_eq(rotation * offset, 2e-3));
            assert!(camera.forward().abs_diff_eq(rotation * forward, 2e-4));
            assert!((camera.focus_offset_target.length() - radius).abs() < 1e-4);
        }
    }

    #[test]
    fn desktop_wheel_keeps_a_position_locked_follow_camera() {
        let mut settings = CameraSettings {
            smoothing: 0.0,
            ..Default::default()
        };
        let mut world = hover_world(true);
        let mut camera = Camera::default();
        settle(&mut camera, &mut world, &settings);
        let avatar = world.objects.index_of_uuid(&world.agent_id).unwrap();
        let seat = world.objects.parent_of(world.objects.get(avatar).unwrap()).unwrap();
        let seat_id = world.objects.get(seat).unwrap().full_id;
        world.scripted_camera.set(
            seat_id,
            world.main_region.unwrap(),
            &[(12, 1.0), (14, 130.0), (15, 128.0), (16, 28.0), (21, 1.0)],
            Vec3::ZERO,
        );
        settle(&mut camera, &mut world, &settings);
        assert_eq!(camera.mode, CameraMode::Follow);
        let eye = camera.position;
        let distance = camera.follow.distance;
        for clicks in [-1.0, 1.0] {
            camera.scroll(clicks, false, false, &mut world.agent, &mut settings);
            settle(&mut camera, &mut world, &settings);
            assert_eq!(camera.mode, CameraMode::Follow);
            assert!(camera.focus_on_avatar);
            assert!(camera.position.abs_diff_eq(eye, 1e-4));
            assert_eq!(camera.follow.distance, distance);
        }
    }

    #[test]
    fn desktop_wheel_preserves_creator_seat_view_and_offset_shortcut() {
        let mut settings = CameraSettings::default();
        let mut world = hover_world(true);
        let mut camera = Camera::default();
        settle(&mut camera, &mut world, &settings);
        let avatar = world.objects.index_of_uuid(&world.agent_id).unwrap();
        let seat = world.objects.parent_of(world.objects.get(avatar).unwrap()).unwrap();
        let seat_id = world.objects.get(seat).unwrap().full_id;
        camera.on_sit_response(seat_id, Vec3::new(-4.0, 0.0, 2.0), Vec3::Z, false);
        camera.on_sit_response(seat_id, Vec3::ZERO, Vec3::ZERO, false);
        settle(&mut camera, &mut world, &settings);
        let eye = camera.position;
        let at = camera.target;
        camera.scroll(2.0, false, false, &mut world.agent, &mut settings);
        settle(&mut camera, &mut world, &settings);
        assert!(camera.position.abs_diff_eq(eye, 1e-4));
        assert!(camera.target.abs_diff_eq(at, 1e-4));
        assert!(camera.sit_camera.is_some());
        assert!(!camera.seated_manual_view());

        let offset = settings.camera_offset[2];
        assert!(camera.scroll(2.0, true, false, &mut world.agent, &mut settings));
        assert!((settings.camera_offset[2] - offset - 0.2).abs() < 1e-5);
        assert!(camera.focus_on_avatar);
    }

    #[test]
    fn vr_avatar_orbits_world_up_on_a_steeply_tilted_seat() {
        let settings = CameraSettings {
            smoothing: 0.0,
            ..CameraSettings::default()
        };
        let mut world = hover_world(true);
        let avatar = world.objects.index_of_uuid(&world.agent_id).unwrap();
        let seat = world.objects.parent_of(world.objects.get(avatar).unwrap()).unwrap();
        let seat_id = world.objects.get(seat).unwrap().full_id;
        for pitch in [80.0_f32, 90.0, 110.0] {
            world.objects.get_mut(seat).unwrap().rotation = Quat::from_rotation_z(0.4) * Quat::from_rotation_y(pitch.to_radians());
            let mut camera = Camera::default();
            settle(&mut camera, &mut world, &settings);
            camera.on_sit_response(seat_id, Vec3::new(-4.0, 0.0, 3.0), Vec3::Z, false);
            camera.enter_vr_mode(VrView::Avatar, &mut world.agent, &settings, 0.0);
            for _ in 0..120 {
                camera.update_vr(&mut world, &settings, &frame(0.016), 0.0);
            }
            let mut previous = camera.position - camera.avatar.position;
            let height = previous.z;
            let radius = previous.truncate().length();
            let body_yaw = world.agent.yaw;
            for _ in 0..128 {
                camera.joystick_orbit_yaw(1.0, 0.05, &mut world.agent);
                camera.update_vr(&mut world, &settings, &frame(0.05), 0.0);
                let offset = camera.position - camera.avatar.position;
                let turn = orbit_angle(previous, offset);
                assert!((turn - 0.05).abs() < 1e-3, "seat pitch {pitch}, orbit step {turn}");
                assert!((offset.z - height).abs() < 1e-4, "orbit must stay level");
                assert!((offset.truncate().length() - radius).abs() < 1e-4);
                previous = offset;
            }
            assert!(camera.focus_on_avatar);
            assert!((world.agent.yaw - body_yaw).abs() < 1e-4);
        }
    }

    #[test]
    fn mouselook_eye_following_moves_the_position_without_rotating_mouse_aim() {
        let mut settings = CameraSettings {
            mouselook_follow_eyes: true,
            hover_affects_camera: true,
            ..Default::default()
        };
        for (seated, ground) in [(false, false), (false, true), (true, false)] {
            let mut world = hover_world(seated);
            world.agent.ground_sit = ground;
            world.hover_height.preview(0.2);
            let mut camera = Camera::default();
            camera.change_to_mouselook(&mut world.agent, &settings, false);
            let mut previous = None;
            for (follow_hover, eyes) in [
                (false, Vec3::new(0.1, 0.0, 0.65)),
                (true, Vec3::new(-0.15, 0.25, 0.2)),
                (false, Vec3::new(0.3, -0.2, -0.1)),
            ] {
                settings.hover_affects_camera = follow_hover;
                let mut input = frame(1.0 / 60.0);
                // the left system eye 3.6 cm aside from the point between
                // the eyes, as on the default skeleton
                let left = eyes + Vec3::Y * 0.036;
                input.eye_offset = Some(left);
                input.eye_midpoint = Some(eyes);
                assert!(camera.needs_animated_eyes(&world.agent, &settings));
                camera.update(&mut world, &settings, &input);
                let index = world.objects.index_of_uuid(&world.agent_id).unwrap();
                let (root, rotation, _) = Scene::object_transform(&world, index, input.now, 0).unwrap();
                // standing: between the eyes, as the option says; sitting
                // (seated or on the ground): the left system eye, which the
                // Legacy Viewer's seated camera follows (#4606)
                let followed = if seated || ground { left } else { eyes };
                let expected = root + rotation * followed;
                assert!(camera.position.abs_diff_eq(expected, 2e-5));
                let aim = camera.mouselook_aim(&world.agent);
                assert!(camera.forward().abs_diff_eq(aim, 2e-5));
                if let Some(previous) = previous {
                    assert!(camera.position.distance(previous) > 0.1);
                }
                previous = Some(camera.position);
                camera.look(30.0, -20.0, 1.0, &mut world.agent);
            }
        }
    }

    #[test]
    fn the_held_right_button_zooms_mouselook_at_once() {
        // a viewing angle that is not the default 60°
        let normal = 59.5f32.to_radians();
        let mut s = CameraSettings {
            fov: normal,
            ..Default::default()
        };
        let mut w = world_at(Vec3::new(128.0, 128.0, 25.0));
        let mut cam = Camera::default();
        settle(&mut cam, &mut w, &s);
        let aspect = 16.0 / 9.0;
        // outside mouselook the button does not zoom
        cam.press_mouselook_zoom(&s, aspect);
        assert!(!cam.mouselook_zoom_held());
        cam.change_to_mouselook(&mut w.agent, &s, false);
        cam.update(&mut w, &s, &frame(1.0 / 60.0));
        // a right click without the wheel changes nothing, then or after
        cam.press_mouselook_zoom(&s, aspect);
        cam.update(&mut w, &s, &frame(1.0 / 60.0));
        assert_eq!(cam.fov_y, normal);
        assert!(cam.release_mouselook_zoom(&mut s));
        assert_eq!(s.mouselook_zoom_fov, None);
        cam.update(&mut w, &s, &frame(1.0 / 60.0));
        assert_eq!(cam.fov_y, normal);
        // the wheel while held: at once, remembered, the normal angle exact after
        cam.press_mouselook_zoom(&s, aspect);
        assert!(cam.scroll_mouselook_zoom(-3.0, aspect));
        cam.update(&mut w, &s, &frame(1.0 / 60.0));
        assert!((cam.fov_y - (normal - 0.3)).abs() < 1e-5, "instant: {}", cam.fov_y);
        assert!(cam.release_mouselook_zoom(&mut s));
        assert!((s.mouselook_zoom_fov.unwrap() - (normal - 0.3)).abs() < 1e-5);
        assert_eq!(s.fov, normal, "the normal angle is never written");
        cam.update(&mut w, &s, &frame(1.0 / 60.0));
        assert_eq!(cam.fov_y, normal);
        // without the button the wheel is the usual one
        assert!(!cam.scroll_mouselook_zoom(1.0, aspect));
    }

    /// The Controls window's zoom in mouselook with the free pointer
    /// (`CameraSettings::mouselook_free_cursor`): a session lens, read only in
    /// that mode, and the settings' angle as soon as the mode is off.
    #[test]
    fn the_controls_window_zoom_holds_a_session_lens_in_free_mouselook() {
        let mut s = CameraSettings {
            mouselook_free_cursor: true,
            ..Default::default()
        };
        let mut w = world_at(Vec3::new(128.0, 128.0, 25.0));
        let mut cam = Camera::default();
        settle(&mut cam, &mut w, &s);
        let aspect = 16.0 / 9.0;
        let (min, max) = (mouselook_zoom::min_view(aspect), mouselook_zoom::max_view(aspect));
        let normal = s.fov;
        // outside mouselook the lens is not read
        cam.set_free_lens_fraction(0.5, aspect);
        cam.update(&mut w, &s, &frame(1.0 / 60.0));
        assert!((cam.fov_y - normal).abs() < 1e-5);
        cam.change_to_mouselook(&mut w.agent, &s, false);
        cam.update(&mut w, &s, &frame(1.0 / 60.0));
        // the slider's fraction comes back, half way in
        assert!((cam.free_lens_fraction(&s, aspect) - 0.5).abs() < 1e-5);
        assert!((cam.fov_y - (max - 0.5 * (max - min))).abs() < 1e-4, "{}", cam.fov_y);
        // the zoom buttons move it, and the view limits hold
        cam.nudge_free_lens(-100.0, normal, aspect);
        cam.update(&mut w, &s, &frame(1.0 / 60.0));
        assert!((cam.fov_y - min).abs() < 1e-4, "narrowest: {}", cam.fov_y);
        cam.nudge_free_lens(100.0, normal, aspect);
        cam.update(&mut w, &s, &frame(1.0 / 60.0));
        assert!((cam.fov_y - max).abs() < 1e-4, "widest: {}", cam.fov_y);
        // the setting off: the settings' angle, the lens kept but unread
        s.mouselook_free_cursor = false;
        cam.update(&mut w, &s, &frame(1.0 / 60.0));
        assert!((cam.fov_y - normal).abs() < 1e-4);
        // the slider clamps its fraction
        cam.set_free_lens_fraction(-1.0, aspect);
        assert!((cam.free_lens_fraction(&s, aspect) - 0.0).abs() < 1e-5);
        cam.set_free_lens_fraction(2.0, aspect);
        assert!((cam.free_lens_fraction(&s, aspect) - 1.0).abs() < 1e-5);
    }

    #[test]
    fn free_pointer_controls_start_at_the_forced_or_limited_angle() {
        let s = CameraSettings {
            mouselook_free_cursor: true,
            fov: 1.0,
            ..Default::default()
        };
        let mut w = world_at(Vec3::new(128.0, 128.0, 25.0));
        let mut cam = Camera::default();
        let f = frame(1.0 / 60.0);
        cam.change_to_mouselook(&mut w.agent, &s, false);
        cam.free_lens = Some(0.3);
        rlva_command(&mut w, "@setcam_fovmin:0.6=n,setcam_fovmax:1.0=n");
        let limits = w.rlva.camera_fov_limits(f.aspect);
        cam.update(&mut w, &s, &f);
        assert_eq!(cam.free_lens, Some(0.3), "a limit alone does not edit the session lens");
        assert!((cam.fov_y - 0.6).abs() < 1e-5);
        cam.nudge_free_lens_with_limits(0.01, s.fov, f.aspect, limits);
        assert!((cam.base_fov(&s, None) - 0.61).abs() < 1e-5);

        let invalid = crate::world::rlva::Command::parse("setcam_fov:nan=force").expect("invalid angle");
        cam.apply_rlva_camera_force(&mut w.rlva, Uuid::from_u128(1), &invalid);
        assert!((cam.base_fov(&s, None) - 0.61).abs() < 1e-5);
        rlva_command(&mut w, "@setcam_fov:0.8=force");
        w.rlva_pending();
        let (actor, force) = w.rlva.viewer.pop().expect("force queued for the viewer");
        cam.apply_rlva_camera_force(&mut w.rlva, actor, &force);
        cam.update(&mut w, &s, &f);
        assert!((cam.fov_y - 0.8).abs() < 1e-5, "the force replaces the Controls lens");
        let effective = w.rlva.camera_settings(&s, f.aspect);
        assert!((cam.free_lens_fraction_with_limits(&effective, f.aspect, limits) - 0.5).abs() < 1e-5);
        cam.nudge_free_lens_with_limits(-0.01, effective.fov, f.aspect, limits);
        w.rlva.user_chose_fov();
        cam.update(&mut w, &s, &f);
        assert!((cam.fov_y - 0.79).abs() < 1e-5);
        cam.set_free_lens_fraction_with_limits(0.25, f.aspect, limits);
        assert!((cam.free_lens_fraction_with_limits(&s, f.aspect, limits) - 0.25).abs() < 1e-5);
    }

    #[test]
    fn free_pointer_shortcuts_take_over_the_visible_lens_without_leaving_mouselook() {
        let mut s = CameraSettings {
            mouselook_free_cursor: true,
            ..Default::default()
        };
        let mut cam = Camera::default();
        cam.change_to_mouselook(&mut AgentState::default(), &s, false);
        let aspect = 16.0 / 9.0;
        for (factor, expected) in [(Some(1.0 / 1.2), 0.5), (Some(1.2), 0.72), (None, DEFAULT_FOV)] {
            cam.free_lens = Some(0.6);
            let normal = s.fov;
            let current = cam.take_controls_angle(&mut s, normal, aspect, None);
            s.fov = zoom_lens(current, factor, aspect, None);
            assert!((cam.base_fov(&s, None) - expected).abs() < 1e-5);
            assert!(cam.mouselook() && s.mouselook_free_cursor);
            cam.nudge_free_lens(-0.01, s.fov, aspect);
            assert!((cam.base_fov(&s, None) - (expected - 0.01)).abs() < 1e-5);
        }
        cam.free_lens = Some(0.3);
        let limits = Some((0.6, 1.0));
        let current = cam.take_controls_angle(&mut s, 1.0, aspect, limits);
        assert!((zoom_lens(current, Some(1.2), aspect, limits) - 0.72).abs() < 1e-5);
    }

    #[test]
    fn free_pointer_disabled_before_the_first_gamepad_step_ignores_the_old_controls_lens() {
        let mut s = CameraSettings {
            mouselook_free_cursor: true,
            fov: 1.0,
            ..Default::default()
        };
        let mut cam = Camera::default();
        cam.change_to_mouselook(&mut AgentState::default(), &s, false);
        cam.free_lens = Some(0.5);
        s.mouselook_free_cursor = false;
        cam.gamepad_mouselook_zoom(1.0, 0.1, &s, 1.0);
        cam.clear_free_lens();
        assert!((cam.gamepad_ml_zoom.angle().expect("pad lens") - s.fov).abs() < 1e-5);
        cam.reset_gamepad_mouselook_zoom();
        s.mouselook_free_cursor = true;
        cam.free_lens = Some(0.5);
        cam.gamepad_mouselook_zoom(1.0, 0.1, &s, 1.0);
        assert!((cam.gamepad_ml_zoom.angle().expect("pad lens") - 0.5).abs() < 1e-5);
    }

    #[test]
    fn a_gamepad_zoom_hands_over_to_the_controls_zoom_from_the_angle_on_screen() {
        let s = CameraSettings {
            mouselook_free_cursor: true,
            ..Default::default()
        };
        let mut w = world_at(Vec3::new(128.0, 128.0, 25.0));
        let mut cam = Camera::default();
        let aspect = 16.0 / 9.0;
        cam.change_to_mouselook(&mut w.agent, &s, false);
        cam.gamepad_mouselook_zoom(1.0, 0.2, &s, aspect);
        for _ in 0..60 {
            cam.update(&mut w, &s, &frame(1.0 / 60.0));
        }
        let shown = cam.gamepad_ml_zoom.angle().expect("a gamepad lens is held");
        assert!(shown < s.fov - 0.1, "zoomed in: {shown}");
        let (min, max) = (mouselook_zoom::min_view(aspect), mouselook_zoom::max_view(aspect));
        let expected_fraction = ((max - shown) / (max - min)).clamp(0.0, 1.0);
        assert!((cam.free_lens_fraction(&s, aspect) - expected_fraction).abs() < 1e-5);
        // one narrowing step must narrow what is on screen, not widen it
        cam.nudge_free_lens(-0.05, s.fov, aspect);
        let after = cam.base_fov(&s, None);
        assert!(after < shown, "after {after}, shown {shown}");
        assert!((shown - after - 0.05).abs() < 1e-4, "one step: after {after}, shown {shown}");
    }

    #[test]
    fn the_free_lens_survives_a_sliver_window_without_panicking() {
        let s = CameraSettings {
            mouselook_free_cursor: true,
            ..Default::default()
        };
        let mut w = world_at(Vec3::new(128.0, 128.0, 25.0));
        let mut cam = Camera::default();
        cam.change_to_mouselook(&mut w.agent, &s, false);
        cam.set_free_lens_fraction(0.5, 16.0 / 9.0);
        // an aspect past 35:1 inverts min_view and max_view: a clamp would panic
        let sliver = 60.0_f32;
        let (min, max) = (mouselook_zoom::min_view(sliver), mouselook_zoom::max_view(sliver));
        assert!(min > max, "the bounds really cross: {min} {max}");
        let _ = cam.free_lens_fraction(&s, sliver);
        cam.set_free_lens_fraction(0.25, sliver);
        cam.nudge_free_lens(0.01, s.fov, sliver);
        let mut f = frame(1.0 / 60.0);
        f.aspect = sliver;
        cam.update(&mut w, &s, &f);
        assert!(cam.fov_y.is_finite());
        // the tall sliver too
        let tall = 1.0 / 60.0;
        let _ = cam.free_lens_fraction(&s, tall);
        cam.set_free_lens_fraction(0.5, tall);
        cam.nudge_free_lens(-0.01, s.fov, tall);
        f.aspect = tall;
        cam.update(&mut w, &s, &f);
        assert!(cam.fov_y.is_finite());
    }

    #[test]
    fn the_free_camera_drops_the_first_person_session_lens() {
        let s = CameraSettings {
            mouselook_free_cursor: true,
            ..Default::default()
        };
        let mut w = world_at(Vec3::new(128.0, 128.0, 25.0));
        let mut cam = Camera::default();
        let aspect = 16.0 / 9.0;
        settle(&mut cam, &mut w, &s);
        cam.change_to_mouselook(&mut w.agent, &s, false);
        cam.update(&mut w, &s, &frame(1.0 / 60.0));
        cam.set_free_lens_fraction(0.2, aspect);
        cam.update(&mut w, &s, &frame(1.0 / 60.0));
        assert!(cam.free_lens.is_some());
        cam.start_free(&mut w.agent, &s);
        assert!(cam.free_lens.is_none(), "the photo's free camera ends the session lens");
        cam.end_free(&s);
        cam.change_to_mouselook(&mut w.agent, &s, false);
        cam.update(&mut w, &s, &frame(1.0 / 60.0));
        assert!((cam.fov_y - s.fov).abs() < 1e-4, "{}", cam.fov_y);
    }

    #[test]
    fn flycam_takes_over_and_clears_the_first_person_session_lens() {
        let s = CameraSettings {
            mouselook_free_cursor: true,
            ..Default::default()
        };
        let mut w = world_at(Vec3::new(128.0, 128.0, 25.0));
        let mut cam = Camera::default();
        settle(&mut cam, &mut w, &s);
        cam.change_to_mouselook(&mut w.agent, &s, false);
        cam.set_free_lens_fraction(1.0, 16.0 / 9.0);
        cam.update(&mut w, &s, &frame(1.0 / 60.0));
        assert!(cam.fov_y < s.fov - 0.1);

        // The raw joystick leaves mouselook and starts flying in one frame.
        cam.change_to_default(&mut w.agent, &s);
        cam.start_flycam(&s, false);
        assert!(cam.free_lens.is_none());
        assert_eq!(cam.flycam.as_ref().expect("flight").fov, s.fov);
        assert_eq!(cam.flycam_lens, Some((s.fov, s.fov)));
        cam.retain_flycam_view(&mut w.agent, &s);
        cam.update(&mut w, &s, &frame(1.0 / 60.0));
        assert!((cam.fov_y - s.fov).abs() < 1e-4);

        // Without a session lens, flycam still starts at the current angle.
        cam.fov_y = s.fov * 0.8;
        cam.start_flycam(&s, false);
        assert_eq!(cam.flycam.as_ref().expect("flight").fov, s.fov * 0.8);
    }

    #[test]
    fn smoothing_follows_with_a_delay() {
        let s = CameraSettings::default();
        let mut w = world_at(Vec3::new(128.0, 128.0, 25.0));
        let mut cam = Camera::default();
        settle(&mut cam, &mut w, &s);
        cam.orbit_drag(-100.0, 0.0, 1.0, &mut w.agent);
        cam.update(&mut w, &s, &frame(1.0 / 60.0));
        let first = cam.position;
        settle(&mut cam, &mut w, &s);
        assert!(first.distance(cam.position) > 0.01);
        let still = CameraSettings {
            smoothing: 0.0,
            ..CameraSettings::default()
        };
        cam.orbit_drag(-100.0, 0.0, 1.0, &mut w.agent);
        cam.update(&mut w, &still, &frame(1.0 / 60.0));
        let first = cam.position;
        settle(&mut cam, &mut w, &still);
        assert!(first.distance(cam.position) < 0.01);
    }

    fn focused_object() -> (World, Camera, CameraSettings, usize) {
        focused_object_with(CameraSettings::default())
    }

    fn focused_object_with(s: CameraSettings) -> (World, Camera, CameraSettings, usize) {
        let mut w = world_at(Vec3::new(128.0, 128.0, 25.0));
        for ev in crate::demo::events() {
            w.apply(ev);
        }
        let mut object = crate::demo::hud::object(31, false);
        object.parent_id = 0;
        object.state = 0;
        object.position = Vec3::new(128.0, 128.0, 32.0);
        object.scale = Vec3::ONE;
        let id = object.full_id;
        w.apply(aurora_net::NetEvent::ObjectUpdates {
            handle: w.main_region.unwrap(),
            objects: vec![object],
        });
        let idx = w.objects.index_of_uuid(&id).unwrap();
        let g = focus_object_geom(&w, &id, Instant::now()).unwrap();
        let mut cam = Camera {
            focus_on_avatar: false,
            ..Default::default()
        };
        cam.set_camera_pos_and_focus(g.position + Vec3::new(-8.0, -8.0, 5.0), g.position, Some((id, g)), &s);
        settle(&mut cam, &mut w, &s);
        (w, cam, s, idx)
    }

    #[test]
    fn mouse_steering_turns_the_drawn_avatar_with_follow_or_kept_focus() {
        for follow in [true, false] {
            for dx in [-256.0, 256.0] {
                let (mut w, mut cam, s, _) = focused_object();
                w.agent.yaw = 0.0;
                w.agent.reset_motion();
                if follow {
                    cam.set_focus_on_avatar(true, false, false, &mut w.agent, &s);
                    settle(&mut cam, &mut w, &s);
                }
                w.update_bodies(Instant::now(), 1.0 / 60.0, cam.forward(), false, false, 0.0, 60.0, 2.0);
                let heading = w.agent.yaw;
                let body = w.bodies[&w.agent_id].rotation;
                let focus = (cam.focus_point(), cam.focus_object_id());
                let distance = cam.position.distance(cam.target);
                cam.begin_drag(true);
                cam.drag(ToolMode::Zoom, 2.0, 0.0, 1280.0, 1.0, &mut w.agent);
                assert_eq!(w.agent.yaw, heading, "a click inside the drag threshold must not turn");
                cam.drag(ToolMode::Zoom, dx, 0.0, 1280.0, 1.0, &mut w.agent);
                let expected = heading - dx * TAU / 1280.0;
                assert!((w.agent.yaw - expected).abs() < 1e-5, "follow={follow}, dx={dx}");
                assert_eq!((cam.focus_point(), cam.focus_object_id()), focus);
                assert_eq!(cam.focus_on_avatar, follow);
                let mut turning = false;
                for _ in 0..120 {
                    let input = FrameInput {
                        steering: true,
                        ..frame(1.0 / 60.0)
                    };
                    cam.update(&mut w, &s, &input);
                    let turn = w.update_bodies(input.now, input.dt, cam.forward(), false, false, 0.0, 60.0, 2.0);
                    turning |= turn == if dx < 0.0 { 1 } else { -1 };
                }
                assert!(turning, "the drawn body must request the matching turn animation");
                assert!(body.angle_between(w.bodies[&w.agent_id].rotation) > 0.5);
                assert!((cam.position.distance(cam.target) - distance).abs() < 0.02);
                cam.end_drag();
                cam.drag(ToolMode::Zoom, dx, 0.0, 1280.0, 1.0, &mut w.agent);
                assert!((w.agent.yaw - expected).abs() < 1e-5, "release ends steering");
            }
        }
    }

    /// LLToolPie mouse steering and LLAgentCamera::cameraOrbitAround around
    /// the avatar turn it with LLAgent::yaw, which rotateGrabbed blocks: a
    /// vehicle that took left/right keeps its heading (#3450).
    #[test]
    fn a_grabbed_yaw_stops_mouse_steering_and_orbiting_around_the_avatar() {
        for follow in [true, false] {
            let (mut w, mut cam, s, _) = focused_object();
            w.agent.yaw = 0.0;
            if follow {
                cam.set_focus_on_avatar(true, false, false, &mut w.agent, &s);
                settle(&mut cam, &mut w, &s);
            }
            w.agent.rotate_grabbed = true;
            cam.begin_drag(true);
            cam.drag(ToolMode::Zoom, 256.0, 0.0, 1280.0, 1.0, &mut w.agent);
            assert_eq!(w.agent.yaw, 0.0, "steering, follow={follow}");
            cam.end_drag();
        }
        let (mut w, mut cam, s, _) = focused_object();
        cam.set_focus_on_avatar(true, false, false, &mut w.agent, &s);
        settle(&mut cam, &mut w, &s);
        w.agent.yaw = 0.0;
        w.agent.rotate_grabbed = true;
        cam.orbit_around(0.5, &mut w.agent);
        assert_eq!(w.agent.yaw, 0.0, "orbit around the avatar");
        w.agent.rotate_grabbed = false;
        cam.orbit_around(0.5, &mut w.agent);
        assert!((w.agent.yaw - 0.5).abs() < 1e-6, "released: it turns again");
    }

    /// Mouselook entered after orbiting the camera around the avatar: the
    /// body takes the orbit, unless a script holds left and right (#3450).
    #[test]
    fn a_grabbed_yaw_keeps_the_heading_on_mouselook_entry() {
        for grabbed in [true, false] {
            let (mut w, mut cam, s, _) = focused_object();
            cam.set_focus_on_avatar(true, false, false, &mut w.agent, &s);
            settle(&mut cam, &mut w, &s);
            w.agent.yaw = 0.0;
            w.agent.rotate_grabbed = grabbed;
            cam.orbit_yaw = 0.7;
            cam.toggle_mouselook(&mut w.agent, &s);
            assert!(cam.mouselook());
            let expected = if grabbed { 0.0 } else { 0.7 };
            assert!((w.agent.yaw - expected).abs() < 1e-6, "grabbed={grabbed}: yaw {}", w.agent.yaw);
            assert_eq!(cam.orbit_yaw, 0.0);
        }
    }

    #[test]
    fn avatar_keep_orbit_drag_does_not_turn_the_avatar_while_stationary() {
        // ClickOnAvatarKeepsCamera while still on follow: left-drag orbits
        // (orbit_yaw) without mouse-steer turning the agent.
        let (mut w, mut cam, s, _) = focused_object();
        cam.set_focus_on_avatar(true, false, false, &mut w.agent, &s);
        settle(&mut cam, &mut w, &s);
        w.agent.yaw = 0.0;
        let heading = w.agent.yaw;
        let focus = (cam.focus_point(), cam.focus_object_id());
        cam.begin_drag(false);
        cam.avatar_keep_orbit_drag(2.0, 0.0, 1280.0, 1.0, &mut w.agent);
        assert_eq!(w.agent.yaw, heading, "inside the drag threshold");
        cam.avatar_keep_orbit_drag(256.0, 0.0, 1280.0, 1.0, &mut w.agent);
        assert_eq!(w.agent.yaw, heading, "stationary keep-camera orbit must not steer");
        assert_eq!((cam.focus_point(), cam.focus_object_id()), focus);
        assert!(cam.orbit_yaw.abs() > 0.1, "the follow camera orbited");
        cam.fold_orbit(&mut w.agent);
        assert!(
            (w.agent.yaw - (-256.0 * TAU / 1280.0)).abs() < 1e-5,
            "movement folds the orbit into heading"
        );
    }

    #[test]
    fn an_attachment_pick_keeps_the_attachment_for_look_at_across_camera_updates() {
        let (mut world, mut camera, settings, _) = focused_object();
        for event in crate::demo::animesh_events() {
            world.apply(event);
        }
        let wearer = crate::demo::DEMO_LOUP;
        let attachment = Uuid::from_u128(0xA0E0_0000_0000_0000_0000_0000_0000_0000 | 9203);
        let input = frame(1.0 / 60.0);
        let hit = world.objects.index_of_uuid(&attachment).unwrap();
        let tracked = pick_focus_object(&world, hit, input.now).unwrap();
        assert_eq!(tracked.0, wearer);
        let point = tracked.1.position;
        let ray = (point + Vec3::X, Vec3::NEG_X);
        camera.alt_focus(point, Some(tracked), ray, &mut world.agent, &settings);
        camera.update(&mut world, &settings, &input);
        assert_eq!(camera.focus_object_id(), Some(wearer));
        assert_eq!(camera.look_at_focus_object_id(), Some(attachment));

        let hit = world.objects.index_of_uuid(&wearer).unwrap();
        let direct = pick_focus_object(&world, hit, input.now).unwrap();
        camera.alt_focus(point, Some(direct), ray, &mut world.agent, &settings);
        camera.update(&mut world, &settings, &input);
        assert_eq!(camera.focus_object_id(), Some(wearer));
        assert_eq!(camera.look_at_focus_object_id(), Some(wearer));
    }

    #[test]
    fn keep_camera_click_aims_at_the_hit_without_snapping_behind() {
        // Legacy Viewer: pickCallback always, setFocusOnAvatar only when the
        // option is off. Keep position/lens; focus moves to the body hit.
        let (mut w, mut cam, s, _) = focused_object();
        cam.set_focus_on_avatar(true, false, false, &mut w.agent, &s);
        settle(&mut cam, &mut w, &s);
        let eye = cam.position;
        let fov = cam.fov_y;
        let hit = cam.avatar.position + Vec3::new(0.15, 0.2, 0.9);
        let ray = (eye, (hit - eye).normalize_or(Vec3::X));
        cam.alt_focus(hit, None, ray, &mut w.agent, &s);
        assert!(!cam.focus_on_avatar, "keep-camera skips setFocusOnAvatar");
        assert!((cam.focus_target - hit).length() < 1e-3, "aim at the touched spot");
        assert!((cam.position - eye).length() < 0.05, "camera position kept");
        assert!((cam.fov_y - fov).abs() < 1e-5, "lens kept");
        w.agent.yaw = 0.0;
        let heading = w.agent.yaw;
        cam.begin_drag(false);
        cam.avatar_keep_orbit_drag(256.0, 0.0, 1280.0, 1.0, &mut w.agent);
        assert_eq!(w.agent.yaw, heading, "orbit around the hit must not steer");
        assert!((cam.focus_target - hit).length() < 1e-3, "focus stays on the hit");
    }

    #[test]
    fn alt_click_on_a_ground_sitting_body_followed_by_a_joint_aims_at_the_click() {
        // #5780: a ground sit lowers the followed joint far below its rest.
        // The picked surface already holds that drop: it must not be added
        // a second time, neither on the click nor on the frames after it.
        for joint in [CameraFollowJoint::Head, CameraFollowJoint::Pelvis] {
            let mut world = hover_world(false);
            world.agent.ground_sit = true;
            let settings = CameraSettings {
                third_person_follow_joint: Some(joint),
                smoothing: 0.0,
                ..Default::default()
            };
            let mut camera = Camera::default();
            let mut input = frame(1.0 / 60.0);
            input.follow_joint_offset = Some(Vec3::new(0.15, 0.0, -0.6));
            camera.update(&mut world, &settings, &input);
            let idx = world.objects.index_of_uuid(&world.agent_id).unwrap();
            let object = pick_focus_object(&world, idx, input.now).unwrap();
            assert!(object.1.avatar);
            let hit = camera.avatar.render_root + camera.avatar.render_rotation * Vec3::new(0.1, 0.05, 0.2);
            let ray = (camera.position, (hit - camera.position).normalize_or(Vec3::X));
            camera.alt_focus_posed(hit, Some(object), ray, input.follow_joint_offset, &mut world.agent, &settings);
            assert_eq!(camera.focus_object_id(), Some(world.agent_id));
            for _ in 0..240 {
                camera.update(&mut world, &settings, &input);
            }
            assert!(
                camera.target.abs_diff_eq(hit, 1e-3),
                "{joint:?}: aimed at {} instead of the click {hit}",
                camera.target
            );
        }
        // A click on the land keeps its point whatever the joint does.
        let mut world = hover_world(false);
        let settings = CameraSettings {
            third_person_follow_joint: Some(CameraFollowJoint::Head),
            smoothing: 0.0,
            ..Default::default()
        };
        let mut camera = Camera::default();
        let mut input = frame(1.0 / 60.0);
        input.follow_joint_offset = Some(Vec3::new(0.15, 0.0, -0.6));
        camera.update(&mut world, &settings, &input);
        let ground = camera.avatar.position + Vec3::new(3.0, 1.0, -1.0);
        let ray = (camera.position, (ground - camera.position).normalize_or(Vec3::X));
        camera.alt_focus_posed(ground, None, ray, input.follow_joint_offset, &mut world.agent, &settings);
        for _ in 0..240 {
            camera.update(&mut world, &settings, &input);
        }
        assert!(camera.target.abs_diff_eq(ground, 1e-3), "land focus moved to {}", camera.target);
    }

    #[test]
    fn alt_click_on_our_body_while_posing_with_a_still_camera_aims_at_the_click() {
        // "Keep the camera still while posing" switches the joint follow off
        // for the frames: the click takes the settings the frames run with,
        // so it takes out no movement that no frame adds back (#5780 review).
        // The click goes through `own_follow_joint`, as in the app: a click
        // read with the raw settings would take the head's movement out.
        let mut world = hover_world(false);
        let follow = CameraSettings {
            third_person_follow_joint: Some(CameraFollowJoint::Head),
            still_while_posing: true,
            smoothing: 0.0,
            ..Default::default()
        };
        let posed_head = Vec3::new(0.15, 0.0, -0.6);
        let (settings, joint) = own_follow_joint(&follow, true, |_| Some(posed_head));
        assert_eq!(settings.third_person_follow_joint, None);
        assert_eq!(joint, None, "posing with a still camera follows no joint");
        // not posing, the same option follows the head and takes it back
        let (_, joint_idle) = own_follow_joint(&follow, false, |j| (j == CameraFollowJoint::Head).then_some(posed_head));
        assert_eq!(joint_idle, Some(posed_head));
        let mut camera = Camera::default();
        let mut input = frame(1.0 / 60.0);
        input.follow_joint_offset = Some(posed_head);
        camera.update(&mut world, &settings, &input);
        let idx = world.objects.index_of_uuid(&world.agent_id).unwrap();
        let object = pick_focus_object(&world, idx, input.now).unwrap();
        let hit = camera.avatar.render_root + camera.avatar.render_rotation * Vec3::new(0.1, 0.05, 0.2);
        let ray = (camera.position, (hit - camera.position).normalize_or(Vec3::X));
        camera.alt_focus_posed(hit, Some(object), ray, joint, &mut world.agent, &settings);
        for _ in 0..240 {
            camera.update(&mut world, &settings, &input);
        }
        assert!(
            camera.target.abs_diff_eq(hit, 1e-3),
            "posing: aimed at {} instead of the click {hit}",
            camera.target
        );
    }

    #[test]
    fn keep_camera_click_preserves_the_rendered_eye_and_posed_hit() {
        for seated in [false, true] {
            let mut world = hover_world(seated);
            let settings = CameraSettings {
                third_person_follow_joint: Some(CameraFollowJoint::Head),
                smoothing: 0.0,
                ..Default::default()
            };
            let mut camera = Camera::default();
            let mut input = frame(1.0 / 60.0);
            input.follow_joint_offset = Some(Vec3::new(0.12, -0.2, 0.35));
            camera.update(&mut world, &settings, &input);
            let idx = world.objects.index_of_uuid(&world.agent_id).unwrap();
            let object = pick_focus_object(&world, idx, input.now).unwrap();
            assert!(object.1.avatar);
            let eye = camera.position;
            // A previously focused close object narrowed the lens.
            camera.current_fov_zoom = 0.5;
            camera.fov_zoom = 0.5;
            camera.virtual_position = camera.target + (eye - camera.target) / 1.5;
            let lens = camera.zoomed_fov(&settings, input.aspect, None);
            let hit = camera.target + camera.avatar.render_rotation * Vec3::new(0.03, 0.18, 0.22);
            camera.focus_own_surface(hit, Some(object), input.follow_joint_offset, &settings);
            for _ in 0..120 {
                camera.update(&mut world, &settings, &input);
                assert!(
                    camera.position.abs_diff_eq(eye, 1e-3),
                    "the eye moved after the click, seated={seated}"
                );
                assert!((camera.fov_y - lens).abs() < 1e-5);
            }
            assert!(
                camera.target.abs_diff_eq(hit, 1e-3),
                "the posed surface received the joint offset twice"
            );
            let heading = world.agent.yaw;
            camera.begin_drag(false);
            camera.avatar_keep_orbit_drag(150.0, 0.0, 1280.0, 1.0, &mut world.agent);
            camera.update(&mut world, &settings, &input);
            assert_eq!(world.agent.yaw, heading);
            assert!(camera.target.abs_diff_eq(hit, 1e-3));
            assert!(camera.position.distance(eye) > 0.05);
        }
    }

    #[test]
    fn focus_drag_and_vertical_steering_do_not_turn_the_avatar() {
        for mode in [ToolMode::Zoom, ToolMode::Orbit, ToolMode::Pan] {
            let (mut w, mut cam, _, _) = focused_object();
            let heading = w.agent.yaw;
            cam.begin_drag(false);
            cam.drag(mode, 256.0, 0.0, 1280.0, 1.0, &mut w.agent);
            assert_eq!(w.agent.yaw, heading, "{mode:?} keeps independent camera control");
            cam.begin_drag(true);
            cam.drag(ToolMode::Zoom, 0.0, 40.0, 1280.0, 1.0, &mut w.agent);
            assert_eq!(w.agent.yaw, heading, "vertical steering only tilts the view");
            cam.orbit_drag(256.0, 0.0, 1.0, &mut w.agent);
            assert_eq!(w.agent.yaw, heading, "right drag keeps independent camera control");
        }
    }

    /// The yaw of the alt-camera's offset around its focus after `dx` of a
    /// Ctrl+Alt (orbit) drag across `width`, at `sensitivity`.
    fn orbit_turn(dx: f32, width: f32, sensitivity: f32) -> f32 {
        let (mut w, mut cam, _, _) = focused_object();
        let before = cam.focus_offset_target;
        cam.begin_drag(false);
        // past the slop first: LLToolCamera moves nothing inside it
        cam.drag(ToolMode::Orbit, SLOP_RANGE, 0.0, width, sensitivity, &mut w.agent);
        cam.drag(ToolMode::Orbit, -SLOP_RANGE, 0.0, width, sensitivity, &mut w.agent);
        cam.drag(ToolMode::Orbit, dx, 0.0, width, sensitivity, &mut w.agent);
        let after = cam.focus_offset_target;
        let turn = after.y.atan2(after.x) - before.y.atan2(before.x);
        // (-π, π]
        (turn + PI).rem_euclid(TAU) - PI
    }

    /// LLToolCamera::handleHover: a drag across the world view's width in UI
    /// points turns 360° (#4843), and Mouse › Sensitivity scales it (#5096).
    #[test]
    fn an_orbit_drag_turns_a_quarter_across_a_quarter_of_the_width_in_points() {
        // a 3840-pixel window at 200 %: 1920 points
        let width = drag_width(3840.0, 2.0, false);
        assert_eq!(width, 1920.0);
        let quarter = orbit_turn(480.0, width, 1.0);
        assert!((quarter.abs() - PI / 2.0).abs() < 1e-3, "{quarter}");
        // the mouse goes left to right: the camera goes around clockwise
        // seen from above, as cameraOrbitAround(-dx)
        assert!(quarter < 0.0, "{quarter}");
        // twice the sensitivity: half the motion for the same turn
        let fast = orbit_turn(240.0, width, 2.0);
        assert!((fast - quarter).abs() < 1e-3, "{fast} vs {quarter}");
        // a tenth: a tenth of the turn for the same motion
        let slow = orbit_turn(480.0, width, 0.1);
        assert!((slow.abs() - PI / 20.0).abs() < 1e-3, "{slow}");
    }

    /// LLAgent::pitch's limits, without its 1e-4 rad threshold (pitch_step).
    #[test]
    fn a_small_pitch_is_kept_and_the_limits_still_hold() {
        let level = PI / 2.0;
        assert_eq!(pitch_step(8e-5, level, level), 8e-5);
        assert_eq!(pitch_step(-8e-5, level, level), -8e-5);
        // not past 179° from the sky going down
        let down = 178.5f32.to_radians();
        assert!((pitch_step(0.1, down, level) - 0.5f32.to_radians()).abs() < 1e-6);
        // not closer than 5° going up
        let up = 6f32.to_radians();
        assert!((pitch_step(-0.1, level, up) + 1f32.to_radians()).abs() < 1e-6);
    }

    /// Slow vertical moves of a drag on our avatar at a low Sensitivity in a
    /// wide window tilt the view at that Sensitivity, steering or keeping the
    /// camera: each one is under LLAgent::pitch's old threshold.
    #[test]
    fn slow_vertical_drags_keep_tilting_at_a_low_sensitivity() {
        let (width, sensitivity, moves) = (7680.0, 0.1, 200);
        let step = sensitivity * TAU / width;
        assert!(step < 1e-4, "{step}: under the old threshold");
        for steering in [true, false] {
            let s = CameraSettings::default();
            let mut w = world_at(Vec3::new(128.0, 128.0, 25.0));
            let mut cam = Camera::default();
            settle(&mut cam, &mut w, &s);
            let mut agent = w.agent.clone();
            cam.begin_drag(steering);
            let mut drag = |cam: &mut Camera, dy: f32| {
                if steering {
                    cam.drag(ToolMode::Zoom, 0.0, dy, width, sensitivity, &mut agent);
                } else {
                    cam.avatar_keep_orbit_drag(0.0, dy, width, sensitivity, &mut agent);
                }
            };
            // past the slop, there and back
            drag(&mut cam, SLOP_RANGE);
            drag(&mut cam, -SLOP_RANGE);
            let before = cam.pitch;
            for _ in 0..moves {
                drag(&mut cam, 1.0);
            }
            let tilted = cam.pitch - before;
            let expected = step * moves as f32;
            assert!(
                (tilted - expected).abs() < expected * 1e-3,
                "steering={steering}: {tilted} for {expected}"
            );
        }
    }

    #[test]
    fn the_drag_width_never_divides_by_zero() {
        assert_eq!(drag_width(1280.0, 1.0, false), 1280.0);
        assert_eq!(drag_width(2560.0, 1.25, false), 2048.0);
        assert_eq!(drag_width(1280.0, 0.0, false), 1280.0);
        assert_eq!(drag_width(1280.0, f32::NAN, false), 1280.0);
        assert_eq!(drag_width(0.0, 1.0, false), 1.0);
        assert_eq!(drag_width(0.0, 2.0, true), 1.0);
    }

    /// A tablet's or a remote desktop's motion is in screen pixels: a drag
    /// across half the window turns 180° at any display scale, where a
    /// mouse's counts take the width in points (#4843).
    #[test]
    fn an_absolute_device_drag_turns_by_the_part_of_the_window_it_crosses() {
        for (physical, scale) in [(1920.0, 1.0), (3840.0, 2.0), (2560.0, 1.25)] {
            let width = drag_width(physical, scale, true);
            assert_eq!(width, physical);
            let half = orbit_turn(physical / 2.0, width, 1.0);
            assert!((half.abs() - PI).abs() < 1e-3, "{physical} at {scale}: {half}");
        }
    }

    /// The slop is LLToolCamera's, in mouse counts, whatever the sensitivity:
    /// a low sensitivity does not make a click harder to tell from a drag.
    #[test]
    fn the_slop_is_measured_before_the_sensitivity() {
        let (mut w, mut cam, _, _) = focused_object();
        let before = cam.focus_offset_target;
        cam.begin_drag(false);
        cam.drag(ToolMode::Orbit, SLOP_RANGE - 1.0, 0.0, 1280.0, 0.1, &mut w.agent);
        assert_eq!(cam.focus_offset_target, before, "inside the slop");
        cam.drag(ToolMode::Orbit, 1.0, 0.0, 1280.0, 0.1, &mut w.agent);
        assert_ne!(cam.focus_offset_target, before, "past it, at a tenth of the speed");
    }

    #[test]
    fn edit_focus_freezes_movement_and_size_then_resumes_without_a_jump() {
        let (mut w, mut cam, s, idx) = focused_object();
        let before = (cam.position, cam.target, cam.fov_y);
        let mut f = frame(1.0 / 60.0);
        f.build_mode = true;
        f.edit_tracking = Some(false);
        for _ in 0..60 {
            let o = w.objects.get_mut(idx).unwrap();
            o.position += Vec3::Y * 0.05;
            o.scale += Vec3::ONE;
            cam.update(&mut w, &s, &f);
            assert!(cam.position.abs_diff_eq(before.0, 1e-4));
            assert!(cam.target.abs_diff_eq(before.1, 1e-4));
            assert!((cam.fov_y - before.2).abs() < 1e-5);
        }
        // Resume tracking at the object's new position without recentering.
        // Keep its size inside the camera distance for this position check.
        w.objects.get_mut(idx).unwrap().scale = Vec3::ONE;
        f.edit_tracking = Some(true);
        cam.update(&mut w, &s, &f);
        assert!(cam.position.abs_diff_eq(before.0, 1e-4));
        w.objects.get_mut(idx).unwrap().position += Vec3::Y * 0.1;
        cam.update(&mut w, &s, &f);
        assert!(cam.target.abs_diff_eq(before.1 + Vec3::Y * 0.1, 1e-4));
        f.edit_tracking = None;
        w.objects.get_mut(idx).unwrap().position += Vec3::Y * 0.1;
        cam.update(&mut w, &s, &f);
        assert!(cam.target.abs_diff_eq(before.1 + Vec3::Y * 0.2, 1e-4));
    }

    #[test]
    fn enabled_edit_tracking_follows_every_local_frame() {
        let (mut w, mut cam, s, idx) = focused_object();
        let mut f = frame(1.0 / 60.0);
        f.build_mode = true;
        f.edit_tracking = Some(true);
        for _ in 0..60 {
            let before = (cam.position, cam.target);
            w.objects.get_mut(idx).unwrap().position += Vec3::Y * 0.05;
            cam.update(&mut w, &s, &f);
            assert!(cam.position.abs_diff_eq(before.0 + Vec3::Y * 0.05, 1e-4));
            assert!(cam.target.abs_diff_eq(before.1 + Vec3::Y * 0.05, 1e-4));
        }
    }

    #[test]
    fn zoom_on_a_resident_faces_them_and_follows_them() {
        let s = CameraSettings::default();
        let mut w = world_at(Vec3::new(128.0, 128.0, 25.0));
        for ev in crate::demo::events() {
            w.apply(ev);
        }
        let mut cam = Camera::default();
        settle(&mut cam, &mut w, &s);
        let idx = w
            .objects
            .iter()
            .find(|(_, o)| o.is_avatar() && o.parent_id == 0 && o.full_id != cam.own)
            .map(|(i, _)| i)
            .expect("the demo has standing residents");
        let avatar = pick_focus_object(&w, idx, Instant::now()).unwrap();
        cam.zoom_avatar(avatar, &mut w.agent, &s);
        settle(&mut cam, &mut w, &s);
        let g = focus_object_geom(&w, &avatar.0, Instant::now()).unwrap();
        let focus = g.position + Vec3::Z * AVATAR_ZOOM_FOCUS_Z;
        let eye = g.position + g.rotation * Vec3::new(AVATAR_ZOOM_DISTANCE, 0.0, AVATAR_ZOOM_EYE_Z);
        assert!(cam.target.distance(focus) < 0.01, "{} vs {focus}", cam.target);
        assert!(cam.position.distance(eye) < 0.05, "{} vs {eye}", cam.position);
        // the resident walks away: the camera keeps the same view of them
        let step = Vec3::new(4.0, -3.0, 0.0);
        w.objects.get_mut(idx).unwrap().position += step;
        settle(&mut cam, &mut w, &s);
        assert!(cam.target.distance(focus + step) < 0.01, "{} vs {}", cam.target, focus + step);
        assert!(cam.position.distance(eye + step) < 0.05, "{} vs {}", cam.position, eye + step);
    }

    #[test]
    fn manual_zoom_keeps_fov_constraints_with_edit_tracking_disabled() {
        let (mut w, mut cam, s, _) = focused_object_with(constrained());
        let mut f = frame(1.0 / 60.0);
        f.build_mode = true;
        f.edit_tracking = Some(false);
        cam.zoom_in(0.01);
        for _ in 0..60 {
            cam.update(&mut w, &s, &f);
        }
        assert!(cam.fov_zoom > 0.0);
        assert!(cam.fov_y < s.fov);
    }

    #[test]
    fn fov_correction_stops_at_the_legacy_minimum_view() {
        // two centimetres from a 1 m cube: the correction alone would narrow
        // the view to under 2°; LLViewerCamera::setView keeps 5°, and more in
        // a narrow window so that its width keeps 5° (#1380)
        for (aspect, min) in [(16.0 / 9.0, 5f32), (0.5, 10.0)] {
            let (mut w, mut cam, s, _) = focused_object_with(constrained());
            cam.zoom_in(0.0001);
            let f = FrameInput {
                aspect,
                ..frame(1.0 / 60.0)
            };
            for _ in 0..300 {
                cam.update(&mut w, &s, &f);
            }
            assert!(s.fov / (1.0 + cam.fov_zoom) < min.to_radians() * 0.5, "{}", cam.fov_zoom);
            assert!(
                (cam.fov_y - min.to_radians()).abs() < 1e-4,
                "aspect {aspect}: {}°",
                cam.fov_y.to_degrees()
            );
            assert!(cam.proj(aspect).is_finite());
        }
    }

    #[test]
    fn edit_edge_pan_survives_the_camera_update_without_doubling() {
        let (mut w, mut cam, s, _) = focused_object();
        let before = (cam.position, cam.target);
        let delta = Vec3::new(0.0, 0.1, 0.05);
        let mut f = frame(1.0 / 60.0);
        f.build_mode = true;
        f.edit_tracking = Some(false);
        assert!(cam.pan_edit(delta, &mut w.agent, &s));
        cam.update(&mut w, &s, &f);
        assert!(cam.position.abs_diff_eq(before.0 + delta, 1e-4));
        assert!(cam.target.abs_diff_eq(before.1 + delta, 1e-4));
    }

    #[test]
    fn held_edge_cursor_keeps_moving_the_object_and_release_stops_the_camera() {
        use crate::build::{BuildSettings, BuildTool, EditMode, Mods, Tool, geom::Cam, manip::Part};
        for offset in [Vec3::X * 10.0, Vec3::new(6.8354, 5.5374, -1.4747)] {
            let (mut w, mut camera, s, idx) = focused_object();
            let g = camera.focus_geom.unwrap();
            camera.set_camera_pos_and_focus(g.position - offset, g.position, Some((camera.focus_object.unwrap(), g)), &s);
            settle(&mut camera, &mut w, &s);
            let mut tool = BuildTool::default();
            let settings = BuildSettings {
                snap: false,
                ..Default::default()
            };
            tool.open_build(Tool::Edit);
            tool.click_select(&mut w, &settings, Some(idx), false);
            let projection = |camera: &Camera| {
                Cam::new(
                    camera.position,
                    camera.target,
                    camera.proj(1600.0 / 900.0) * camera.view(),
                    camera.fov_y,
                    1600.0,
                    900.0,
                    1.0,
                )
            };
            tool.cam = projection(&camera);
            let key = w.objects.get(idx).unwrap().key;
            let center = Scene::object_transform(&w, idx, Instant::now(), 0).unwrap().0;
            let start = tool
                .cam
                .project_px(center + Vec3::Y * tool.cam.meters_for_pixels(center, 45.0))
                .unwrap();
            assert!(
                tool.manip
                    .try_grab(&mut w, &settings, &tool.cam, &[key], false, EditMode::Move, start, Instant::now())
            );
            assert_eq!(tool.manip.drag.as_ref().unwrap().part, Part::Arrow(1));
            let mut f = frame(1.0 / 60.0);
            f.build_mode = true;
            f.edit_tracking = Some(false);
            let mut held_start = Vec3::ZERO;
            let mut held_offset = Vec3::ZERO;
            for i in 0..150 {
                let k = (i as f32 / 60.0).min(1.0);
                let cursor = (start.0 + (1590.0 - start.0) * k, start.1);
                let pan = tool.manip.camera_pan(&settings, &tool.cam, cursor, f.dt);
                assert!(pan.length() < 0.17);
                assert!(pan.cross(Vec3::Y).length() < 1e-6);
                camera.pan_edit(pan, &mut w.agent, &s);
                tool.cam = projection(&camera);
                tool.update(&mut w, &settings, None, cursor, false, Mods::default());
                camera.update(&mut w, &s, &f);
                tool.cam = projection(&camera);
                let position = Scene::object_transform(&w, idx, Instant::now(), 0).unwrap().0;
                if i == 60 {
                    held_start = position;
                    held_offset = position - camera.position;
                }
                if i > 60 {
                    assert!(
                        (position - camera.position).abs_diff_eq(held_offset, 1e-3),
                        "offset drift: {:?}",
                        position - camera.position - held_offset
                    );
                    let (x, y) = tool.cam.project_px(position).unwrap();
                    assert!((0.0..1600.0).contains(&x) && (0.0..900.0).contains(&y), "{x},{y}");
                }
            }
            let held_end = Scene::object_transform(&w, idx, Instant::now(), 0).unwrap().0;
            assert!(held_end.distance(held_start) > 2.0);
            tool.mouse_up(&mut w, &settings, None, (1590.0, start.1), Mods::default());
            assert_eq!(tool.manip.camera_pan(&settings, &tool.cam, (1590.0, start.1), f.dt), Vec3::ZERO);
            let stopped = camera.position;
            for _ in 0..30 {
                camera.update(&mut w, &s, &f);
            }
            assert!(camera.position.abs_diff_eq(stopped, 1e-4));
        }
    }
}

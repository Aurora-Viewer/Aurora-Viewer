// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   [Firestorm] newview/character/attentions.xml,
//     newview/skins/default/xui/en/panel_preferences_firestorm.xml,
//     newview/skins/default/xui/en/panel_preferences_privacy.xml
//     Copyright (C) Linden Research, Inc. and The Phoenix Firestorm Project, Inc.
//     originally the sources' LICENSE (LGPL 2.1)
//   [Firestorm] newview/llagent.cpp, newview/llagent.h,
//     newview/llagentcamera.cpp, newview/llagentcamera.h,
//     llmath/llcoordframe.cpp, llmath/llcoordframe.h,
//     newview/llhudeffectlookat.cpp, newview/llhudeffectlookat.h,
//     newview/llstartup.cpp, newview/llviewercontrol.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//     with changes by Armin Weatherwax (AW, private look-at, from the Kokua
//     viewer) imported by Tankmaster Finesmith, Arrehn Oberlander (FS:AO,
//     private local look-at), Ansariel Hiller (FS:Ansariel, 1 m self stare;
//     look-at lines from nya, Exodus Viewer), Kadah Coba (FS:KC,
//     look-at options, static eyes), Liny Odell (FS:LO, look-at target
//     limit) after a patch by Chaser Zaks, and Zi Ree (FS:Zi, Bento idle
//     pose on arrival)
//   [Second Life viewer] newview/llagentcamera.cpp,
//     newview/llviewerwindow.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Look-at targets (where avatars look), port of `LLHUDEffectLookAt`
//! (indra/newview/llhudeffectlookat.cpp, Linden Research and Firestorm,
//! originally LGPL 2.1): our own target with its priorities and timeouts, sent to the
//! simulator as a ViewerEffect, and the targets other avatars send us.

use glam::{DVec3, Quat, Vec3};
use std::collections::HashMap;
use std::time::{Duration, Instant};
use uuid::Uuid;

pub const NONE: u8 = 0;
pub const IDLE: u8 = 1;
pub const AUTO_LISTEN: u8 = 2;
pub const FREELOOK: u8 = 3;
pub const RESPOND: u8 = 4;
/// Set by the cursor over the world: an Aurora choice, Firestorm defines
/// the type without a caller (see `cursor_look`).
pub const HOVER: u8 = 5;
pub const CONVERSATION: u8 = 6;
pub const SELECT: u8 = 7;
pub const FOCUS: u8 = 8;
pub const MOUSELOOK: u8 = 9;
pub const CLEAR: u8 = 10;
const NUM: u8 = 11;

/// "Never" (MAX_TIMEOUT = F32_MAX / 2).
pub const MAX_TIMEOUT: f32 = f32::MAX / 2.0;

/// 1 m directly in front (`1,0,0` in the avatar's own frame): the offset
/// `LLHUDEffectLookAt::calcTargetPosition` writes back for a look-at on our
/// own avatar aimed at itself, which the others then receive too.
pub const SELF_STARE: DVec3 = DVec3::X;

/// The look-at offset a camera focus carries (`LLAgentCamera::setLookAt` +
/// `calcTargetPosition`): `SELF_STARE` for our own avatar, none (its head)
/// for another.
pub fn focus_offset(avatar: Uuid, our_avatar: Uuid) -> DVec3 {
    if avatar == our_avatar { SELF_STARE } else { DVec3::ZERO }
}

/// The avatar a camera focus on `object` resolves to, as `LLAgentCamera::setLookAt`
/// (indra/newview/llagentcamera.cpp) rewrites it: an avatar as it is, and
/// anything worn by us - at any depth, animated or not - as our own avatar;
/// anything else (another's attachment, the land…) keeps its raw point: `None`.
pub fn focus_avatar(objects: &crate::world::objects::ObjectStore, object: Uuid, me: Uuid) -> Option<Uuid> {
    let mut idx = objects.index_of_uuid(&object)?;
    if objects.get(idx)?.is_avatar() {
        return Some(object);
    }
    // setLookAt walks the parents of an attachment and rewrites it into our
    // own avatar when it reaches us, another avatar's attachment staying as it
    // is. `skeleton_owner` would not do: our animesh attachment is its own
    // skeleton root, not our avatar.
    for _ in 0..crate::world::objects::MAX_PARENT_DEPTH {
        idx = objects.parent_of(objects.get(idx)?)?;
        let parent = objects.get(idx)?;
        if parent.is_avatar() {
            return (parent.full_id == me).then_some(me);
        }
    }
    None
}

/// Attention table (attentions.xml): priority and timeout per type.
const PRIORITY: [u8; NUM as usize] = [0, 1, 3, 2, 3, 4, 0, 6, 6, 7, 8];
const TIMEOUT: [f32; NUM as usize] = [
    MAX_TIMEOUT,
    3.0,
    4.0,
    2.0,
    4.0,
    1.0,
    MAX_TIMEOUT,
    MAX_TIMEOUT,
    MAX_TIMEOUT,
    MAX_TIMEOUT,
    0.0,
];

/// Types whose target is about the avatar itself, never clamped by the
/// look-at range (FSLookAtTargetLimitDistance).
pub fn clamped(kind: u8) -> bool {
    !matches!(kind, NONE | IDLE | RESPOND | CONVERSATION | FREELOOK | AUTO_LISTEN)
}

/// Look-at preferences, those of Firestorm with its defaults: Privacy ›
/// LookAt (panel_preferences_privacy.xml) and Firestorm › Avatar
/// (panel_preferences_firestorm.xml).
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Settings {
    /// DebugLookAt: crosshairs where the avatars look.
    pub show_targets: bool,
    /// DebugLookAtShowNames: name over each crosshair (0 none, 1 complete
    /// name, 2 display name, 3 legacy name, 4 username).
    pub show_names: u8,
    /// DebugLookAtHideOwn: not our own crosshair.
    pub hide_own: bool,
    /// ExodusLookAtLines: a line from the crosshair to its avatar.
    pub lines: bool,
    /// PrivateLookAtTarget: the others get a dull target instead of ours.
    pub private: bool,
    /// PrivateLocalLookAtTarget: no target at all, even for us: our head
    /// stops following (an animation's pose shows again), our eyes look
    /// straight ahead.
    pub private_local: bool,
    /// PrivatePointAtTarget: suppress selection hints and the editing arm.
    pub private_point_at: bool,
    /// Aurora only: hide our editing/grabbing beam locally and stop sending it;
    /// selection target hints remain independent. The Legacy Viewer only
    /// suppresses the beam with PrivatePointAtTarget.
    pub private_edit_beam: bool,
    /// FSLookAtTargetLimitDistance / FSLookAtTargetMaxDistance (m): a
    /// farther target is brought back to this distance from our head.
    pub limit_distance: bool,
    pub max_distance: f32,
    /// YawFromMousePosition / PitchFromMousePosition: how far (degrees,
    /// across the whole window) the head follows the cursor.
    pub head_yaw: f32,
    pub head_pitch: f32,
    /// FSStaticEyes: an animation that stops the random eye movements.
    pub static_eyes: bool,
    /// How the targets are drawn: Aurora's halo, or Firestorm's wire
    /// crosshair (Preferences › Aurora).
    pub style: Style,
    /// Where the head looks while the cursor moves (Preferences › Aurora).
    pub aim: Aim,
}

/// Where our head looks while the cursor moves (`cursor_look`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub enum Aim {
    /// The very point under the cursor (LOOKAT_TARGET_HOVER), Aurora's own:
    /// everyone nearby sees what the cursor is over. A choice, not the default.
    Point,
    /// The Legacy Viewer's: only toward the cursor's side (FREELOOK).
    #[default]
    Direction,
}

/// The look of the look-at targets (`ui::lookat_targets`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub enum Style {
    /// A dot with a soft halo, theme colours, the name in a pill.
    #[default]
    Aurora,
    /// LLHUDEffectLookAt::render: wire crosshair, attention colours.
    Legacy,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            show_targets: false,
            show_names: 1,
            hide_own: true,
            lines: false,
            private: false,
            private_local: false,
            private_point_at: false,
            private_edit_beam: false,
            limit_distance: false,
            max_distance: 1.0,
            head_yaw: 90.0,
            head_pitch: 90.0,
            static_eyes: false,
            style: Style::Aurora,
            aim: Aim::Direction,
        }
    }
}

/// FSLookAtTargetMaxDistance slider (m).
pub const MAX_DISTANCE: std::ops::RangeInclusive<f32> = 1.0..=32.0;
/// Yaw / PitchFromMousePosition sliders (degrees).
pub const HEAD_RANGE: std::ops::RangeInclusive<f32> = 0.0..=120.0;
/// FSStaticEyesUUID: the priority 2 animation that holds the eyes still.
pub const STATIC_EYES: Uuid = uuid::uuid!("592a9fb4-5e02-77bb-e1e5-da4d17d27336");

/// What the simulator was asked about an animation it plays for us while a
/// setting is on (`STATIC_EYES`: update_static_eyes in llstartup.cpp and its
/// setting's listener in llviewercontrol.cpp; the Bento idle pose:
/// LLAgent::setRegion in llagent.cpp). The animation is the simulator's: a
/// teleport or a crossing lands in a simulator that does not play it, so
/// every arrival asks again (gAgent.addRegionChangedCallback), local
/// teleports too, which may unseat the avatar and reset its animations.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct SimAnimation {
    sent: Option<bool>,
}

impl SimAnimation {
    /// The request to send for the setting `want` (true: start, false:
    /// stop), if any. Nothing is sent to stop what was never started.
    pub fn request(&mut self, want: bool) -> Option<bool> {
        match self.sent {
            Some(sent) if sent == want => None,
            None if !want => {
                self.sent = Some(false);
                None
            }
            _ => {
                self.sent = Some(want);
                Some(want)
            }
        }
    }

    /// An arrival (login, teleport, crossing): the simulator plays nothing
    /// of ours any more.
    pub fn on_arrival(&mut self) {
        self.sent = None;
    }
}

impl Settings {
    pub fn sanitized(mut self) -> Settings {
        let clamp = |v: f32, r: &std::ops::RangeInclusive<f32>, d: f32| if v.is_finite() { v.clamp(*r.start(), *r.end()) } else { d };
        self.max_distance = clamp(self.max_distance, &MAX_DISTANCE, 1.0);
        self.head_yaw = clamp(self.head_yaw, &HEAD_RANGE, 90.0);
        self.head_pitch = clamp(self.head_pitch, &HEAD_RANGE, 90.0);
        self.show_names = self.show_names.min(4);
        self
    }

    /// The former single "Look-at tracking" switch and its range: off meant
    /// nothing shown nor sent, a range under `former_unlimited` a limit.
    pub fn from_former(on: Option<bool>, range: Option<f32>, former_unlimited: f32) -> Settings {
        let mut s = Settings::default();
        if let Some(on) = on {
            s.private = !on;
            s.private_local = !on;
        }
        if let Some(r) = range.filter(|r| r.is_finite()) {
            s.limit_distance = r < former_unlimited;
            if s.limit_distance {
                s.max_distance = r.clamp(*MAX_DISTANCE.start(), *MAX_DISTANCE.end());
            }
        }
        s
    }
}

/// What the others get of our target (LLHUDEffectLookAt::packData): nothing
/// when both privacy settings are on; with PrivateLookAtTarget alone, a
/// dull target 2.5 m ahead of us ("auto listen"), unless ours already is an
/// auto-listen one, which goes out as it is.
pub fn outgoing(target: Target, me: Uuid, private: bool, private_local: bool) -> Option<Target> {
    if private && private_local {
        None
    } else if private && target.kind != AUTO_LISTEN {
        Some(Target {
            kind: AUTO_LISTEN,
            object: Some(me),
            offset: DVec3::new(2.5, 0.0, 0.0),
        })
    } else {
        Some(target)
    }
}

/// A global target brought back within `range` of the head
/// (LLHUDEffectLookAt::setLookAt, FIRE-23524).
pub fn within(head: DVec3, target: DVec3, range: f64) -> DVec3 {
    let d = target - head;
    let len = d.length();
    if len > range && len > 0.0 {
        head + d * (range / len)
    } else {
        target
    }
}

/// Where the head looks when the cursor moves (LLAgentCamera::updateLookAt,
/// third person): the camera's view turned by the cursor's offset from the
/// middle of the window (`x` from -0.5 on the left to 0.5 on the right, `y`
/// from -0.5 at the bottom to 0.5 at the top), `yaw` / `pitch` degrees
/// across the whole window (YawFromMousePosition, PitchFromMousePosition).
/// LLCoordFrame::yaw then pitch turn the camera's own frame: about its up
/// axis, then about its left axis. A direction from the head (FREELOOK).
pub fn cursor_direction(forward: Vec3, x: f32, y: f32, yaw: f32, pitch: f32) -> Vec3 {
    let left = Vec3::Z.cross(forward).normalize_or(Vec3::Y);
    let up = forward.cross(left).normalize_or(Vec3::Z);
    Quat::from_axis_angle(up, -x * yaw.to_radians()) * Quat::from_axis_angle(left, -y * pitch.to_radians()) * forward
}

/// What the head looks at while the cursor moves (third person). Firestorm
/// only turns the head toward the cursor's direction (FREELOOK,
/// `cursor_direction`): the crosshair stands 1 m from the head, never on
/// what the cursor points at, and LOOKAT_TARGET_HOVER has no caller: the
/// default. With `Aim::Point`, chosen in Preferences, Aurora looks at the
/// very point under the cursor when there is one (the hover
/// pick of the cursor icon): an object with the point in its frame, or a
/// point of the ground (`hover`); over the sky, a window or ourselves, the
/// direction of Firestorm. Its priority and its 1 s timeout are those of
/// the attentions table: focus and selection still win, free look and
/// idle give way. `Aim::Direction` keeps Firestorm's free look everywhere.
pub fn cursor_look(aim: Aim, hover: Option<(Option<Uuid>, DVec3)>, me: Uuid, free: Vec3) -> (u8, Option<Uuid>, DVec3) {
    match (aim, hover) {
        (Aim::Point, Some((object, offset))) => (HOVER, object, offset),
        _ => (FREELOOK, Some(me), free.as_dvec3()),
    }
}

/// A point of the world in the frame of what it lies on (`at`, `rot`): the
/// offset a look-at on that object carries (calcTargetPosition turns it
/// back with the object).
pub fn local_offset(point: Vec3, at: Vec3, rot: Quat) -> DVec3 {
    (rot.inverse() * (point - at)).as_dvec3()
}

/// Colour of a type in Firestorm's look (BOY_ATTS / GIRL_ATTS, the same
/// for both), in 0..1.
pub fn legacy_color(kind: u8) -> [f32; 3] {
    const COLORS: [[f32; 3]; NUM as usize] = [
        [0.3, 0.3, 0.3],
        [0.5, 0.5, 0.5],
        [0.5, 0.5, 0.5],
        [0.5, 0.5, 0.9],
        [0.0, 0.0, 0.0],
        [0.5, 0.9, 0.5],
        [0.1, 0.1, 0.5],
        [0.9, 0.5, 0.5],
        [0.9, 0.5, 0.9],
        [0.9, 0.9, 0.5],
        [1.0, 1.0, 1.0],
    ];
    COLORS[kind.min(NUM - 1) as usize]
}

/// Types whose crosshair gets a line to its avatar (ExodusLookAtLines).
pub fn has_line(kind: u8) -> bool {
    !matches!(kind, NONE | IDLE | AUTO_LISTEN)
}

/// A look-at target: an object and an offset in its frame (MOUSELOOK /
/// FREELOOK: a world-space direction), or a global position when the object
/// is none.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Target {
    pub kind: u8,
    pub object: Option<Uuid>,
    pub offset: DVec3,
}

impl Target {
    pub const NONE: Target = Target {
        kind: NONE,
        object: None,
        offset: DVec3::ZERO,
    };

    /// The type for the demo's log and, for one that is a direction in the
    /// world, how far it is from the view's.
    pub fn describe(&self, forward: Vec3) -> String {
        match self.kind {
            FREELOOK | MOUSELOOK => {
                let off = self.offset.as_vec3().angle_between(forward).to_degrees();
                format!("kind {}, {off:.1} deg off the view", self.kind)
            }
            kind => format!("kind {kind}"),
        }
    }
}

/// Whether the mouse moved since the last frame: `LLAgentCamera::updateLookAt`
/// tests the mouse's own velocity (`LLViewerWindow::updateMouseDelta`,
/// indra/newview/llviewerwindow.cpp, the same in the Second Life viewer,
/// Firestorm and Alchemy), not where the cursor is. In mouselook the cursor
/// is locked and never moves: taken for a still mouse, it asked for IDLE,
/// which MOUSELOOK outranks, and the head stayed on the direction mouselook
/// was entered with.
#[derive(Debug, Default)]
pub struct Mouse {
    cursor: (f32, f32),
    looked: bool,
}

impl Mouse {
    /// The mouse turned the mouselook view.
    pub fn looked(&mut self, dx: f32, dy: f32) {
        self.looked |= dx != 0.0 || dy != 0.0;
    }

    /// Once a frame, with the cursor (pixels): the mouse did not move since
    /// the last call.
    pub fn still(&mut self, cursor: (f32, f32)) -> bool {
        let last = std::mem::replace(&mut self.cursor, cursor);
        let looked = std::mem::take(&mut self.looked);
        !looked && (cursor.0 - last.0).abs() < 0.5 && (cursor.1 - last.1).abs() < 0.5
    }
}

/// Our own look-at effect.
pub struct Own {
    pub effect: Uuid,
    pub target: Target,
    kill: Option<Instant>,
    pub duration: f32,
    last_sent_offset: DVec3,
    last_send: Option<Instant>,
    pub needs_send: bool,
}

impl Own {
    pub(super) fn new() -> Own {
        Own {
            effect: Uuid::new_v4(),
            target: Target::NONE,
            kill: None,
            duration: MAX_TIMEOUT,
            last_sent_offset: DVec3::ZERO,
            last_send: None,
            needs_send: false,
        }
    }

    /// LLHUDEffectLookAt::setLookAt: a target of the same or a higher
    /// priority replaces the current one; it lasts its type's timeout.
    pub fn set(&mut self, kind: u8, object: Option<Uuid>, offset: DVec3, now: Instant) -> bool {
        self.set_with(kind, object, offset, now, &PRIORITY, &TIMEOUT)
    }

    pub(super) fn set_point_at(&mut self, kind: u8, object: Option<Uuid>, offset: DVec3, now: Instant) -> bool {
        let max = f32::MAX / 4.0;
        self.set_with(kind, object, offset, now, &[0, 1, 2, 3], &[max, max, max, 0.0])
    }

    fn set_with(&mut self, kind: u8, object: Option<Uuid>, offset: DVec3, now: Instant, priority: &[u8], timeout: &[f32]) -> bool {
        if !offset.is_finite() || kind as usize >= priority.len() || priority[kind as usize] < priority[self.target.kind as usize] {
            return false;
        }
        let moved = (offset - self.last_sent_offset).length_squared() > 0.05 * 0.05
            && self.last_send.is_none_or(|t| now.duration_since(t).as_secs_f32() > 0.25);
        if kind != self.target.kind || object != self.target.object || moved {
            self.last_sent_offset = offset;
            self.duration = timeout[kind as usize];
            self.needs_send = true;
        }
        self.target = if kind as usize == priority.len() - 1 {
            Target::NONE
        } else {
            Target { kind, object, offset }
        };
        self.kill = (self.duration < timeout[0]).then(|| now + Duration::from_secs_f32(self.duration));
        true
    }

    /// Expire the target after its timeout (LLHUDEffectLookAt::update).
    pub fn update(&mut self, now: Instant) {
        if self.target.kind != NONE && self.kill.is_some_and(|k| now > k) {
            self.target = Target::NONE;
            self.needs_send = true;
        }
    }

    pub fn sent(&mut self, now: Instant) {
        self.needs_send = false;
        self.last_send = Some(now);
    }
}

/// Look-at targets: ours, and the last one each avatar sent. A received one
/// has no timeout (LLHUDEffectLookAt::unpackData never sets mKillTime: its
/// sender's own timeout sends "none"); it lasts as long as its avatar is in
/// the world (`forget`).
pub struct LookAts {
    pub own: Own,
    pub remote: HashMap<Uuid, Target>,
    /// Look-at requests made by the world (heard chat), applied by the app
    /// through the privacy settings.
    pub requests: Vec<(u8, Option<Uuid>, DVec3)>,
    /// Last avatar heard in local chat (LLAgent::mLastChatterID).
    pub last_chatter: Option<Uuid>,
    /// Our avatar's head stops following and its eyes look straight ahead:
    /// no target at all (PrivateLocalLookAtTarget), set by the app each
    /// frame (`gaze`).
    pub own_ahead: bool,
    /// The photo window's look at the camera, drawn on our viewer only
    /// (`PhotoLook`), set by the app each frame.
    pub photo: PhotoLook,
}

/// The avatars our viewer turns to the camera for a photo ("Look at
/// camera", "Others look at camera"), whatever they send: their head and
/// eyes take the camera over every animation (an AO stand), within a
/// natural reach (`scene::anim::Controller::look_over_animations`). Only
/// our viewer draws it so; nothing is sent for the others, and what is
/// sent for us still follows the privacy settings (`own`, `outgoing`).
#[derive(Debug, Default, Clone, PartialEq)]
pub struct PhotoLook {
    /// The camera, a global point; None: nobody looks.
    pub camera: Option<DVec3>,
    /// Our own avatar looks, even with "no look-at target, even for me":
    /// the switch is a choice made for the photo.
    pub own: bool,
    /// The other avatars that look: those whose owners allowed posing.
    pub others: std::collections::HashSet<Uuid>,
    /// How much of the turn is left to the eyes (0 the head faces the
    /// camera, 1 a side glance): 1 − the photo window's "Look intensity".
    pub glance: f32,
}

impl PhotoLook {
    /// The point `avatar` looks at for the photo, if it does (`me`: our
    /// own avatar).
    pub fn at(&self, avatar: Uuid, me: Uuid) -> Option<DVec3> {
        let looks = if avatar == me { self.own } else { self.others.contains(&avatar) };
        self.camera.filter(|_| looks)
    }
}

impl Default for LookAts {
    fn default() -> Self {
        LookAts {
            own: Own::new(),
            remote: HashMap::new(),
            requests: Vec::new(),
            last_chatter: None,
            own_ahead: false,
            photo: PhotoLook::default(),
        }
    }
}

/// How an avatar's head and eyes take its look-at target this frame.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Gaze {
    /// No look-at known for it: the motions keep what they had.
    Unknown,
    /// Toward the target.
    At(Target),
    /// "None" (clearLookAtTarget): the head stops following (HEAD_ROT
    /// stops), the eyes keep the last point (LookAtPoint stays set).
    Cleared,
    /// The head motion stops (the pose shows again), the eyes straight
    /// ahead: our own avatar with PrivateLocalLookAtTarget.
    Ahead,
}

/// The gaze of an avatar from its look-at target (`None`: none received).
/// `ahead`: our own avatar with PrivateLocalLookAtTarget. Firestorm (and
/// the Second Life viewer) only turn our target into "none" there
/// (`LLAgentCamera::setLookAt` rewrites PrivateLocalLookAtTarget to
/// `LOOKAT_TARGET_NONE`, indra/newview/llagentcamera.cpp;
/// `LLHUDEffectLookAt::clearLookAtTarget` then stops HEAD_ROT with
/// `stopMotion(ANIM_AGENT_HEAD_ROT)`, and `LLHUDEffectLookAt::update`
/// restarts it only while the target is not "none",
/// indra/newview/llhudeffectlookat.cpp), so the head stops and the eyes
/// stay on the last point until a restart. Aurora keeps the head stopping
/// (a low-priority neck bend of a pose or a sit shows again instead of
/// being flattened by HEAD_ROT holding the head straight ahead, #2390);
/// only the eyes come back straight ahead, the human's report of
/// 2026-10-24 (the random eye movements go on). Deliberate difference for
/// the eyes only.
pub fn gaze(target: Option<Target>, ahead: bool) -> Gaze {
    match target {
        _ if ahead => Gaze::Ahead,
        None => Gaze::Unknown,
        Some(t) if t.kind == NONE => Gaze::Cleared,
        Some(t) => Gaze::At(t),
    }
}

impl LookAts {
    /// An avatar's target on our viewer and whether it looks ahead
    /// (`gaze`; `me`: our own avatar): the photo's camera first
    /// (`PhotoLook`), even over "no look-at target, even for me"; otherwise
    /// ours as we send it, or the one its owner sent (None: none yet).
    pub fn gaze_of(&self, avatar: Uuid, me: Uuid) -> (Option<Target>, bool) {
        match self.photo.at(avatar, me) {
            Some(at) => (
                Some(Target {
                    kind: FOCUS,
                    object: None,
                    offset: at,
                }),
                false,
            ),
            None if avatar == me => (Some(self.own.target), self.own_ahead),
            None => (self.remote.get(&avatar).copied(), false),
        }
    }

    /// A look-at received from the simulator (LLHUDEffectLookAt::unpackData).
    pub fn receive(&mut self, effect: Uuid, source: Uuid, target: Uuid, offset: [f64; 3], kind: u8) {
        if effect == self.own.effect {
            return;
        }
        let kind = if kind < NUM { kind } else { NONE };
        self.remote.insert(
            source,
            Target {
                kind,
                object: (!target.is_nil()).then_some(target),
                offset: DVec3::from_array(offset),
            },
        );
    }

    /// LLHUDEffectLookAt::update once objects left the world (`exists`
    /// tells which are still in it): the look-at of an avatar that is gone
    /// dies with it (markDead: killed, out of view, logged off, its region
    /// closed), and a target object that is gone clears the look-at
    /// (clearLookAtTarget: "none", the head stops following it), ours too,
    /// without telling the others. Run where objects are removed, not each
    /// frame.
    pub fn forget(&mut self, exists: impl Fn(&Uuid) -> bool) {
        self.remote.retain(|source, _| exists(source));
        for t in self.remote.values_mut().chain(std::iter::once(&mut self.own.target)) {
            if t.object.is_some_and(|o| !exists(&o)) {
                *t = Target::NONE;
            }
        }
    }

    /// LLAgent::heardChat: half the time, look at whoever spoke before.
    pub fn heard_chat(&mut self, speaker: Uuid, coin: bool) {
        if coin && let Some(prev) = self.last_chatter {
            self.requests.push((AUTO_LISTEN, Some(prev), DVec3::ZERO));
        }
        self.last_chatter = Some(speaker);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn static_eyes_are_asked_again_after_every_arrival() {
        let mut eyes = SimAnimation::default();
        // the setting off: nothing to stop
        assert_eq!(eyes.request(false), None);
        // on: started once
        assert_eq!(eyes.request(true), Some(true));
        assert_eq!(eyes.request(true), None);
        // a teleport (seated or not) or a crossing: the new simulator does
        // not play it, so it is asked again while the setting stays on
        eyes.on_arrival();
        assert_eq!(eyes.request(true), Some(true));
        assert_eq!(eyes.request(true), None);
        // turned off: stopped once; an arrival with it off sends nothing
        assert_eq!(eyes.request(false), Some(false));
        eyes.on_arrival();
        assert_eq!(eyes.request(false), None);
    }

    /// The photo's camera turns our head even with "no look-at target, even
    /// for me", and the heads of those who allowed posing, on our viewer
    /// only: what is sent stays "none", and nobody else turns.
    #[test]
    fn the_photo_camera_wins_on_our_viewer_only() {
        let t0 = Instant::now();
        let me = Uuid::from_u128(1);
        let (friend, stranger) = (Uuid::from_u128(2), Uuid::from_u128(3));
        let mut l = LookAts {
            own_ahead: true,
            ..Default::default()
        };
        assert!(l.own.set(NONE, Some(me), DVec3::ZERO, t0));
        let sent = Target {
            kind: FREELOOK,
            object: Some(friend),
            offset: DVec3::X,
        };
        l.remote.insert(friend, sent);
        let (target, ahead) = l.gaze_of(me, me);
        assert_eq!(gaze(target, ahead), Gaze::Ahead);
        let camera = DVec3::new(130.0, 120.0, 25.0);
        let at_camera =
            |(t, ahead): (Option<Target>, bool)| !ahead && t.is_some_and(|t| (t.kind, t.object, t.offset) == (FOCUS, None, camera));
        // a camera alone turns nobody
        l.photo.camera = Some(camera);
        assert_eq!(l.gaze_of(friend, me), (Some(sent), false));
        // ours, even with "no look-at target, even for me"
        l.photo.own = true;
        assert!(at_camera(l.gaze_of(me, me)));
        // those who allowed posing, and nobody else
        l.photo.others.insert(friend);
        assert!(at_camera(l.gaze_of(friend, me)));
        assert_eq!(l.gaze_of(stranger, me), (None, false));
        // the others still get nothing of ours
        assert_eq!(outgoing(l.own.target, me, true, true), None);
        assert_eq!(outgoing(l.own.target, me, false, true).map(|t| t.kind), Some(NONE));
        // no camera: everyone takes back their own
        l.photo.camera = None;
        assert_eq!(l.gaze_of(friend, me), (Some(sent), false));
        let (target, ahead) = l.gaze_of(me, me);
        assert_eq!((target.map(|t| t.kind), ahead), (Some(NONE), true));
    }

    #[test]
    fn priorities_and_timeouts() {
        let t0 = Instant::now();
        let mut o = Own::new();
        assert!(o.set(FREELOOK, None, DVec3::X, t0));
        assert!(o.needs_send);
        o.sent(t0);
        // focus beats free look and holds against it
        assert!(o.set(FOCUS, None, DVec3::new(10.0, 0.0, 0.0), t0));
        assert!(!o.set(FREELOOK, None, DVec3::X, t0));
        assert_eq!(o.target.kind, FOCUS);
        // clear, then free look again; it times out after 2 s
        assert!(o.set(CLEAR, None, DVec3::ZERO, t0));
        assert_eq!(o.target.kind, NONE);
        assert!(o.set(FREELOOK, None, DVec3::X, t0));
        o.update(t0 + Duration::from_secs_f32(1.0));
        assert_eq!(o.target.kind, FREELOOK);
        o.update(t0 + Duration::from_secs_f32(2.5));
        assert_eq!(o.target.kind, NONE);
    }

    /// The mouse of mouselook moves the view, not the cursor, which stays
    /// locked: our target follows the view while it turns, keeps its last
    /// direction at rest, and is sent at most four times a second.
    #[test]
    fn the_mouselook_target_follows_the_view_under_a_locked_cursor() {
        let t0 = Instant::now();
        let me = Some(Uuid::from_u128(1));
        let (mut own, mut mouse) = (Own::new(), Mouse::default());
        let locked = (640.0, 360.0);
        mouse.still(locked);
        let view = |frame: u64| Quat::from_rotation_z(0.03 * frame.min(60) as f32) * Vec3::X;
        let mut sends = 0;
        for frame in 0..120 {
            let now = t0 + Duration::from_millis(frame * 16);
            if frame <= 60 {
                mouse.looked(-4.0, 0.0);
            }
            let still = mouse.still(locked);
            assert_eq!(still, frame > 60);
            if still {
                own.set(IDLE, me, DVec3::X * 2.0, now);
            } else {
                own.set(MOUSELOOK, me, view(frame).as_dvec3(), now);
            }
            own.update(now);
            if own.needs_send {
                own.sent(now);
                sends += 1;
            }
            assert_eq!(own.target.kind, MOUSELOOK);
            assert!(own.target.offset.distance(view(frame).as_dvec3()) < 1e-6, "frame {frame}");
        }
        // the turn takes 0.96 s
        assert!((2..=4).contains(&sends), "{sends} sends");
        // it holds against the idle target until mouselook ends
        let now = t0 + Duration::from_secs(60);
        own.update(now);
        assert!(!own.set(IDLE, me, DVec3::X * 2.0, now));
        own.set(CLEAR, None, DVec3::ZERO, now);
        assert!(own.set(IDLE, me, DVec3::X * 2.0, now));
        assert!(own.needs_send);
        assert_eq!(own.target.kind, IDLE);
    }

    /// Outside mouselook the cursor alone tells, as before; a motion report
    /// of nothing is no motion.
    #[test]
    fn a_resting_mouse_is_still() {
        let mut mouse = Mouse::default();
        mouse.still((100.0, 100.0));
        assert!(mouse.still((100.2, 100.0)));
        assert!(!mouse.still((103.0, 100.0)));
        assert!(mouse.still((103.0, 100.0)));
        mouse.looked(0.0, 0.0);
        assert!(mouse.still((103.0, 100.0)));
        mouse.looked(0.0, 1.0);
        assert!(!mouse.still((103.0, 100.0)));
        assert!(mouse.still((103.0, 100.0)));
    }

    /// Turning "no look-at target, even for me" on: our target is cleared
    /// at once and the others are told (LOOKAT_TARGET_CLEAR), even over a
    /// focus that never times out, and our head and eyes look ahead instead
    /// of staying on the last point. Off again: the cursor is followed.
    #[test]
    fn no_local_target_clears_ours_and_looks_ahead() {
        let t0 = Instant::now();
        let me = Uuid::from_u128(1);
        let mut l = LookAts::default();
        let cursor = Target {
            kind: FOCUS,
            object: None,
            offset: DVec3::new(130.0, 120.0, 25.0),
        };
        assert!(l.own.set(cursor.kind, cursor.object, cursor.offset, t0));
        l.own.sent(t0);
        assert_eq!(gaze(Some(l.own.target), l.own_ahead), Gaze::At(cursor));
        // the setting turns on: "none" alone cannot replace a focus
        assert!(!l.own.set(NONE, Some(me), DVec3::ZERO, t0));
        assert!(l.own.set(CLEAR, None, DVec3::ZERO, t0));
        l.own_ahead = true;
        assert_eq!(l.own.target, Target::NONE);
        assert!(l.own.needs_send);
        assert_eq!(outgoing(l.own.target, me, false, true), Some(Target::NONE));
        // then "none" holds frame after frame, head and eyes ahead
        assert!(l.own.set(NONE, Some(me), DVec3::ZERO, t0));
        assert_eq!(gaze(Some(l.own.target), l.own_ahead), Gaze::Ahead);
        // off again: the cursor's target is taken and followed
        l.own_ahead = false;
        assert!(l.own.set(FREELOOK, Some(me), DVec3::X, t0));
        assert!(matches!(gaze(Some(l.own.target), l.own_ahead), Gaze::At(t) if t.kind == FREELOOK));
        // another avatar's "none" keeps the Legacy Viewer's way
        assert_eq!(gaze(Some(Target::NONE), false), Gaze::Cleared);
        assert_eq!(gaze(None, false), Gaze::Unknown);
    }

    #[test]
    fn a_look_at_lasts_as_long_as_its_avatar_and_its_target() {
        let (gone, stays, prim, me) = (Uuid::from_u128(2), Uuid::from_u128(3), Uuid::from_u128(7), Uuid::from_u128(1));
        let mut l = LookAts::default();
        let at = |object| Target {
            kind: FOCUS,
            object,
            offset: DVec3::X,
        };
        l.receive(Uuid::from_u128(20), gone, me, [0.0; 3], CONVERSATION);
        l.receive(Uuid::from_u128(30), stays, prim, [1.0, 0.0, 0.0], FOCUS);
        let point = Uuid::from_u128(4);
        l.receive(Uuid::from_u128(40), point, Uuid::nil(), [1.0, 0.0, 0.0], FOCUS);
        l.own.set(FOCUS, Some(prim), DVec3::X, Instant::now());
        // a received look-at has no timeout of its own
        assert_eq!(l.remote.len(), 3);
        // its source gone, it goes (markDead); toward an object gone, it
        // becomes "none" (clearLookAtTarget), ours too; a global point stays
        l.forget(|id| ![gone, prim].contains(id));
        assert!(!l.remote.contains_key(&gone));
        assert_eq!(l.remote.get(&stays), Some(&Target::NONE));
        assert_eq!(l.remote.get(&point), Some(&at(None)));
        assert_eq!(l.own.target, Target::NONE);
        // nothing gone: nothing changes
        l.receive(Uuid::from_u128(30), stays, me, [0.0; 3], FOCUS);
        l.forget(|_| true);
        assert_eq!(l.remote.get(&stays).map(|t| t.object), Some(Some(me)));
    }

    #[test]
    fn what_the_others_get_follows_the_privacy_settings() {
        let me = Uuid::from_u128(1);
        let focus = Target {
            kind: FOCUS,
            object: None,
            offset: DVec3::new(130.0, 120.0, 25.0),
        };
        assert_eq!(outgoing(focus, me, false, false), Some(focus));
        // the local switch alone: the target is already "none", sent as it is
        assert_eq!(outgoing(Target::NONE, me, false, true), Some(Target::NONE));
        let dull = Target {
            kind: AUTO_LISTEN,
            object: Some(me),
            offset: DVec3::new(2.5, 0.0, 0.0),
        };
        assert_eq!(outgoing(focus, me, true, false), Some(dull));
        // an auto-listen target is not replaced (packData)
        let listen = Target {
            kind: AUTO_LISTEN,
            object: Some(Uuid::from_u128(2)),
            offset: DVec3::ZERO,
        };
        assert_eq!(outgoing(listen, me, true, false), Some(listen));
        assert_eq!(outgoing(focus, me, true, true), None);
        // a private self-focus (FOCUS, us, 1 m ahead) is spoofed the same way,
        // never leaked to the others
        let self_focus = Target {
            kind: FOCUS,
            object: Some(me),
            offset: SELF_STARE,
        };
        assert_eq!(
            outgoing(self_focus, me, true, false),
            Some(Target {
                kind: AUTO_LISTEN,
                object: Some(me),
                offset: DVec3::new(2.5, 0.0, 0.0),
            })
        );
        assert_eq!(outgoing(self_focus, me, true, true), None);
        assert_eq!(outgoing(self_focus, me, false, false), Some(self_focus));
    }

    #[test]
    fn far_targets_are_brought_back_to_the_range() {
        let head = DVec3::new(10.0, 10.0, 21.0);
        let far = DVec3::new(20.0, 10.0, 21.0);
        assert!((within(head, far, 2.0) - DVec3::new(12.0, 10.0, 21.0)).length() < 1e-9);
        let near = DVec3::new(10.5, 10.0, 21.0);
        assert_eq!(within(head, near, 2.0), near);
        assert_eq!(within(head, head, 2.0), head);
    }

    /// A camera focus on our own avatar stares 1 m in front; on another it
    /// carries no offset, so that avatar's head is aimed at.
    #[test]
    fn a_camera_focus_keeps_the_head_or_stares_in_front() {
        let (me, other) = (Uuid::from_u128(1), Uuid::from_u128(2));
        assert_eq!(focus_offset(me, me), SELF_STARE);
        assert_eq!(focus_offset(me, me).as_vec3(), Vec3::X);
        assert_eq!(focus_offset(other, me), DVec3::ZERO);
    }

    /// The object a camera focus resolves to, as `LLAgentCamera::setLookAt`
    /// keeps it: an avatar as itself, anything worn by us (an animated
    /// attachment included) as our own avatar, and anything else as its point.
    #[test]
    fn a_camera_focus_resolves_the_focused_object_like_set_look_at() {
        use crate::scene::avatar::AvatarLibrary;
        use crate::world::World;
        use aurora_prim::extra::EXTENDED_MESH_ANIMATED;
        use std::sync::Arc;

        // the demo's objects: 0xA0E0.. | local id
        let demo_uuid = |local: u32| Uuid::from_u128(0xA0E0_0000_0000_0000_0000_0000_0000_0000 | local as u128);
        let mut w = World::new(Arc::new(AvatarLibrary::load()));
        for e in crate::demo::events() {
            w.apply(e);
        }
        // the demo's animesh linksets: a ground one (9200), and one worn by
        // the other avatar (9203, right hand)
        for e in crate::demo::animesh_events() {
            w.apply(e);
        }
        let me = w.agent_id;
        let local = |w: &World, id: Uuid| w.objects.index_of_uuid(&id).and_then(|i| w.objects.get(i)).map(|o| o.key.local_id);
        let me_local = local(&w, me).expect("our avatar");
        let other = crate::demo::DEMO_LOUP;
        // an animated (animesh) attachment worn by us: its own skeleton root
        // must not stop the focus from resolving to our avatar
        for e in crate::demo::own_rigged_events(me_local) {
            if let aurora_net::NetEvent::ObjectUpdates { handle, mut objects } = e {
                for o in &mut objects {
                    o.extra.extended_mesh_flags = Some(EXTENDED_MESH_ANIMATED);
                }
                w.apply(aurora_net::NetEvent::ObjectUpdates { handle, objects });
            }
        }
        let our_animesh = demo_uuid(crate::demo::OWN_RIGGED);
        let other_animesh = demo_uuid(9203);
        let ground_animesh = demo_uuid(9200);
        let ground = w
            .objects
            .iter()
            .find(|(_, o)| !o.is_avatar() && o.parent_id == 0)
            .map(|(_, o)| o.full_id)
            .expect("a ground object");

        assert_eq!(focus_avatar(&w.objects, me, me), Some(me), "our own avatar");
        assert_eq!(
            focus_avatar(&w.objects, our_animesh, me),
            Some(me),
            "an animesh attachment worn by us"
        );
        assert_eq!(focus_avatar(&w.objects, other, me), Some(other), "another avatar");
        assert_eq!(
            focus_avatar(&w.objects, other_animesh, me),
            None,
            "an animesh attachment worn by another keeps its point"
        );
        assert_eq!(
            focus_avatar(&w.objects, ground_animesh, me),
            None,
            "a ground animesh keeps its point"
        );
        assert_eq!(focus_avatar(&w.objects, ground, me), None, "a ground object keeps its point");
    }

    #[test]
    fn the_former_switch_keeps_what_the_user_had() {
        let off = Settings::from_former(Some(false), Some(10.0), 64.0);
        assert!(off.private && off.private_local);
        assert!(off.limit_distance && off.max_distance == 10.0);
        let on = Settings::from_former(Some(true), Some(64.0), 64.0);
        assert!(!on.private && !on.private_local && !on.limit_distance);
        assert_eq!(Settings::from_former(Some(true), Some(50.0), 64.0).max_distance, 32.0);
        assert_eq!(Settings::from_former(None, None, 64.0), Settings::default());
    }

    #[test]
    fn the_head_turns_toward_the_cursor() {
        let close = |a: Vec3, b: Vec3| (a - b).length() < 1e-5;
        let h = std::f32::consts::FRAC_1_SQRT_2;
        // middle of the window: the camera's view
        assert!(close(cursor_direction(Vec3::X, 0.0, 0.0, 90.0, 90.0), Vec3::X));
        // left edge, 90° across the window: 45° to the left (+Y)
        assert!(close(cursor_direction(Vec3::X, -0.5, 0.0, 90.0, 90.0), Vec3::new(h, h, 0.0)));
        assert!(close(cursor_direction(Vec3::X, 0.5, 0.0, 90.0, 90.0), Vec3::new(h, -h, 0.0)));
        // top edge: 45° up; bottom: down
        assert!(close(cursor_direction(Vec3::X, 0.0, 0.5, 90.0, 90.0), Vec3::new(h, 0.0, h)));
        assert!(close(cursor_direction(Vec3::X, 0.0, -0.5, 90.0, 90.0), Vec3::new(h, 0.0, -h)));
        // 0°: the head does not follow
        assert!(close(cursor_direction(Vec3::X, 0.4, -0.3, 0.0, 0.0), Vec3::X));
        // a camera looking 30° down: the yaw turns about the camera's own up
        // axis, so the direction stays 45° away from the view
        let down = Vec3::new(30f32.to_radians().cos(), 0.0, -30f32.to_radians().sin());
        let d = cursor_direction(down, -0.5, 0.0, 90.0, 0.0);
        assert!((d.dot(down) - h).abs() < 1e-5 && d.y > 0.0);
        // and the pitch lifts it back to the horizon
        assert!(close(cursor_direction(down, 0.0, 0.5, 0.0, 60.0), Vec3::X));
    }

    #[test]
    fn the_cursor_looks_at_what_it_is_over() {
        let me = Uuid::from_u128(1);
        let prim = Uuid::from_u128(7);
        let free = Vec3::new(0.0, 1.0, 0.0);
        // over an object: hover, on the object
        let on = (Some(prim), DVec3::new(0.2, 0.0, 0.5));
        assert_eq!(cursor_look(Aim::Point, Some(on), me, free), (HOVER, Some(prim), on.1));
        // over the ground: hover, a global point
        let ground = (None, DVec3::new(256.0 + 30.0, 40.0, 21.5));
        assert_eq!(cursor_look(Aim::Point, Some(ground), me, free), (HOVER, None, ground.1));
        // over the sky: Firestorm's free look
        assert_eq!(cursor_look(Aim::Point, None, me, free), (FREELOOK, Some(me), free.as_dvec3()));
        // a hover target is a point in the world: the distance limit applies
        assert!(clamped(HOVER) && !clamped(FREELOOK));
    }

    #[test]
    fn firestorm_aim_only_turns_toward_the_cursor() {
        let me = Uuid::from_u128(1);
        let free = Vec3::new(0.0, 1.0, 0.0);
        let on = (Some(Uuid::from_u128(7)), DVec3::new(0.2, 0.0, 0.5));
        // over an object as over the sky: the direction, never the point
        for hover in [Some(on), Some((None, DVec3::new(30.0, 40.0, 21.5))), None] {
            assert_eq!(cursor_look(Aim::Direction, hover, me, free), (FREELOOK, Some(me), free.as_dvec3()));
        }
        // the Legacy Viewer's direction by default, also in a file saved
        // before the setting; the point stays a choice that is kept
        assert_eq!(Settings::default().aim, Aim::Direction);
        let old: Settings = serde_json::from_str(r#"{"show_targets":true}"#).expect("former look-at settings");
        assert_eq!(old.aim, Aim::Direction);
        let chosen: Settings = serde_json::from_str(r#"{"aim":"Point"}"#).expect("look-at settings");
        assert_eq!(chosen.aim, Aim::Point);
    }

    #[test]
    fn a_point_is_kept_in_the_frame_of_its_object() {
        let rot = Quat::from_rotation_z(std::f32::consts::FRAC_PI_2);
        let at = Vec3::new(10.0, 10.0, 20.0);
        let point = Vec3::new(10.0, 11.0, 20.5);
        let off = local_offset(point, at, rot);
        assert!((off - DVec3::new(1.0, 0.0, 0.5)).length() < 1e-5);
        // turned back with the object, it is the point again
        assert!((at + rot * off.as_vec3() - point).length() < 1e-5);
    }

    #[test]
    fn hover_gives_way_to_focus_and_selection_and_beats_free_look() {
        let t0 = Instant::now();
        let x = DVec3::X;
        let mut o = Own::new();
        assert!(o.set(FREELOOK, None, x, t0));
        assert!(o.set(HOVER, None, x, t0));
        assert!(!o.set(FREELOOK, None, x, t0));
        assert!(!o.set(IDLE, None, x, t0));
        assert_eq!(o.target.kind, HOVER);
        // a hover lasts 1 s, then the head goes back to idle / free look
        o.update(t0 + Duration::from_secs_f32(1.2));
        assert_eq!(o.target.kind, NONE);
        for strong in [FOCUS, SELECT] {
            let mut o = Own::new();
            assert!(o.set(strong, None, x, t0));
            assert!(!o.set(HOVER, None, x, t0));
            assert_eq!(o.target.kind, strong);
        }
    }

    #[test]
    fn firestorm_defaults() {
        let s = Settings::default();
        assert!(!s.show_targets && s.show_names == 1 && s.hide_own && !s.lines);
        assert!(!s.private && !s.private_local && !s.limit_distance);
        assert_eq!((s.max_distance, s.head_yaw, s.head_pitch, s.static_eyes), (1.0, 90.0, 90.0, false));
        // Aurora's look, Firestorm's kept as the legacy one
        assert_eq!(s.style, Style::Aurora);
        let legacy = Settings {
            style: Style::Legacy,
            ..Settings::default()
        };
        let saved = serde_json::to_value(legacy).expect("serialize");
        assert_eq!(saved["style"], "Legacy");
        let read: Settings = serde_json::from_value(saved).expect("read");
        assert_eq!(read.style, Style::Legacy);
        // a file without it: Aurora's
        let read: Settings = serde_json::from_value(serde_json::json!({ "lines": true })).expect("read");
        assert_eq!(read.style, Style::Aurora);
    }
}

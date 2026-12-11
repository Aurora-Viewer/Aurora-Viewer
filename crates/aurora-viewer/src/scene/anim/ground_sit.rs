//! Ground-sit height: custom ground sits (AOs) bake one pelvis height for
//! every shape and flat ground, so avatars float above the ground or sink
//! into it. The body is rested on its first contact, and the limbs follow
//! the slope.
//!
//! Aurora only: Firestorm and the Second Life viewer have no such
//! correction. Their stock sit_ground_constrained carries ground constraints
//! (`LLKeyframeMotion::applyConstraint`), which a higher-priority AO sit
//! overrides anyway. Off by default. Nothing here is ported.
//!
//! The scene is queried when an animation settles (after a short window),
//! and its ground planes are held; nothing is cast every frame. The body
//! height then follows the pose against those held planes (pose math, so it
//! stays smooth): each phase of a loop, a sit and a lie alike, rests on its
//! own first contact. Our automatic ground hover carries one height for the
//! whole loop (no phase sinks); drawing the limbs, a floating phase is
//! lowered locally on top of it, measured from where the hover put us. The pose is watched while it is held, pose
//! math only: each contact group's lowest moment over the loop is kept, and
//! only something the solve did not see (a part 1 cm lower, a back or a
//! hand coming to rest on the ground, a sit that lies down mid-loop) solves
//! again; the first loop shows it, later loops nothing. A solve casts once
//! per contact group (seat, each knee, each foot; lying, the torso and head)
//! below its lowest moment for its ground plane, terrain or a prim floor,
//! and measures the group against that plane's slope. The body moves until
//! its first contact touches in every phase: a leg hanging off a ledge never
//! sinks the seat into the rock. A leg the pose holds at the seat's level
//! (outstretched, lying) swings at the hip, down or up (capped), to meet its
//! held plane, every frame as pose math, so it follows the animation without
//! a new query or jitter: facing uphill the seat stays on the ground and the
//! legs lift out of the slope; facing downhill they follow it, and only
//! ground clearly below the seat's slope is a ledge where a leg hangs as
//! posed. Legs under a raised seat (kneeling) carry the body instead. A
//! hand the pose rests near the ground reaches its own ground the same way
//! (two-bone arm, the hand keeps its orientation); it never lifts the body.
//! Lying, the lower back and the neck bend (capped) to bring the chest and
//! head to their ground. Each fit fades as the animation lifts its part away
//! from where the solve saw it rest, and comes back as it returns. A sit
//! whose feet carry the body (a squat, a crouch) only gets its soles brought
//! to the standing floor, before terrain foot placement fits them to the
//! support, which would otherwise keep a baked float as authored clearance.

use super::grounding::{Frame, Height, Setup, Surface, footprint, hinge, orientation};
use super::{Rig, SkeletonBase};
use glam::{Mat3, Mat4, Quat, Vec3};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

/// Solve ids, unique for the session: a SitHeight rebuilt (released,
/// edited, reset) never repeats one the automatic ground hover took.
static SOLVE_IDS: AtomicU64 = AtomicU64::new(1);

/// Contact candidates: the seat, thighs, shins and feet. Hands never carry
/// the body here, and joint centres would sink it by the flesh around them.
/// Each with its contact group (`GROUPS`). The torso and head groups count
/// only when the pose rests them on the ground (lying, `TORSO_REST`).
const VOLUMES: [(&str, Part, usize); 16] = [
    ("BUTT", Part::Body, 0),
    ("PELVIS", Part::Body, 0),
    ("L_UPPER_LEG", Part::Body, 1),
    ("L_LOWER_LEG", Part::Body, 1),
    ("R_UPPER_LEG", Part::Body, 2),
    ("R_LOWER_LEG", Part::Body, 2),
    ("L_FOOT", Part::Foot(0), 3),
    ("R_FOOT", Part::Foot(1), 4),
    ("BELLY", Part::Body, LOWER_TORSO),
    ("LOWER_BACK", Part::Body, LOWER_TORSO),
    ("CHEST", Part::Body, CHEST),
    ("UPPER_BACK", Part::Body, CHEST),
    ("LEFT_PEC", Part::Body, CHEST),
    ("RIGHT_PEC", Part::Body, CHEST),
    ("NECK", Part::Body, HEAD),
    ("HEAD", Part::Body, HEAD),
];
/// The torso groups: the lower torso only carries the body; the chest is
/// brought down by bending at the lower back (`SPINE`), the head at the
/// neck.
const LOWER_TORSO: usize = 5;
const CHEST: usize = 6;
const HEAD: usize = 7;
/// The joint that bends to bring the chest, then the head, to the ground.
const SPINE: [(usize, &str); 2] = [(CHEST, "mTorso"), (HEAD, "mNeck")];
/// A torso group the pose rests on the ground: no higher than this over the
/// seat's (or the rest of the torso's) level. Sitting up, the torso is never
/// cast against.
const TORSO_REST: f32 = 0.10;
/// The most a spine joint bends to reach the ground (rad, about 23°): more
/// reads as a broken back.
const SPINE_BEND: f32 = 0.4;

/// Joints that move a contact candidate; other motions (faces, fingers,
/// the head and neck that mesh heads and look-at turn all the time, the
/// arms of a typing animation) never re-solve or delay the offset.
pub(super) const CONTACT_JOINTS: [&str; 13] = [
    "mPelvis",
    "mTorso",
    "mChest",
    "mHipLeft",
    "mHipRight",
    "mKneeLeft",
    "mKneeRight",
    "mAnkleLeft",
    "mAnkleRight",
    "mFootLeft",
    "mFootRight",
    "mToeLeft",
    "mToeRight",
];
/// With the experimental hand fits on, the arms move a resting hand too.
pub(super) const ARM_JOINTS: [&str; 6] = [
    "mShoulderLeft",
    "mShoulderRight",
    "mElbowLeft",
    "mElbowRight",
    "mWristLeft",
    "mWristRight",
];

/// Each hand's collision volume and its arm (shoulder, elbow, wrist). A
/// hand never carries the body: it only reaches its own ground.
const HANDS: [(&str, [&str; 3]); 2] = [
    ("L_HAND", ["mShoulderLeft", "mElbowLeft", "mWristLeft"]),
    ("R_HAND", ["mShoulderRight", "mElbowRight", "mWristRight"]),
];
/// A hand the pose rests on the ground: no higher than this over the seat's
/// (or a lying torso's) level (a hand in the air, the lap or on a knee stays
/// as posed).
const HAND_REST: f32 = 0.10;

/// Contact groups cast against at the end of a solve: the seat, each
/// thigh-and-shin (the knees), each foot, and, lying, the lower torso, the
/// chest and the head.
const GROUPS: usize = 8;

/// A leg floating less than this after the rigid offset is left as posed.
const LEG_FIT_MIN: f32 = 0.01;
/// The most a leg swings at the hip to follow a slope, down or up (rad,
/// about 29°).
const LEG_SWING: f32 = 0.5;
/// Legs the pose holds no more than this under the seat (outstretched in a
/// sit, lying) follow a slope themselves, up or down; the seat carries the
/// body. Legs well under a raised seat (kneeling, squatting) carry it.
const SEAT_LEVEL: f32 = 0.10;
/// A hip swing is steered only by parts at least this far from the hip
/// (horizontally): a thigh's bottom right by the hip barely moves with it,
/// and the seat already rests it (a sunk millimetre there would swing the
/// whole leg up to its limit).
const HIP_LEVER: f32 = 0.15;
/// The limb fits only run on poses they were built for: the spine up (a
/// sit) or the front up (lying on the back), each past about 53°. Rolled
/// onto the belly or the side, the animation plays as authored.
const POSE_UP: f32 = 0.6;
/// Less sunk than this is touching, for a hip swing.
const SINK_MIN: f32 = 0.005;
/// A leg bent this much at the knee (rad, about 20°) reaches a floating foot
/// down by straightening there, the knee staying up (a knee-up sit); a
/// straighter leg swings at the hip.
const KNEE_BENT: f32 = 0.35;
/// A floating leg's ground this much lower than the seat's slope carried on
/// under it is a ledge: the leg hangs there as posed.
const LEDGE: f32 = 0.10;
/// A held solve takes something new at most this often (s): a pose easing
/// down into a lie shows a new depth every few frames.
const RESOLVE_SECONDS: f32 = 1.0;

/// The first solve waits this long, for a rocking loop's lowest frame.
const SAMPLE_SECONDS: f32 = 0.5;
/// While a solve is held the pose is still watched (pose math only): a part
/// going this much lower than the solve saw, or coming to rest on the
/// ground (a sit that lies down mid-loop), solves again. Only the first
/// loop of an animation shows anything new.
const NEW_DEPTH: f32 = 0.01;
/// Each fit fades with how far its part is from where the solve saw it on
/// the ground: whole up to `NEAR` above, gone from `FAR` (a knee or a hand
/// the animation lifts, a back sitting up again).
const NEAR: f32 = 0.02;
const FAR: f32 = 0.10;
/// A held solve survives root jitter, not a real displacement.
const RESOLVE_DISTANCE: f32 = 0.05;
/// The same squared distance as a teleport for foot placement.
const TELEPORT_DISTANCE_SQUARED: f32 = 4.0;
/// The support query starts this far past the clamp over each contact: a
/// table or a bench above the seat is never taken for its floor.
const QUERY_CLEARANCE: f32 = 0.02;
/// Planted: the sole faces the ground and the shin stands over it.
const SOLE_DOWN: f32 = 0.7;
const SHIN_RISE: f32 = 0.1;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Part {
    Body,
    Foot(usize),
    Sole(usize),
}

/// The most shapes in one contact group: a foot volume and four sole corners.
const GROUP_SHAPES: usize = 5;

/// A posed contact shape, world space.
#[derive(Clone, Copy, Debug)]
enum Shape {
    /// A collision volume: the unit sphere under its matrix.
    Volume(Mat4),
    /// A sole corner.
    Point(Vec3),
}

impl Shape {
    /// The shape's farthest point along `-normal`: what touches a ground of
    /// that normal first (its lowest point for a flat ground).
    fn deepest(self, normal: Vec3) -> Option<Vec3> {
        match self {
            Shape::Point(point) => Some(point),
            Shape::Volume(matrix) => {
                let a = Mat3::from_mat4(matrix);
                let along = a.transpose() * normal;
                let extent = along.length();
                (matrix.is_finite() && extent > 1e-4 && extent < 3.0).then(|| matrix.transform_point3(-along / extent))
            }
        }
    }
}

type Group = [Option<Shape>; GROUP_SHAPES];

/// Height of a group over a ground plane, measured vertically: its deepest
/// point along the plane's normal against the plane under it.
fn plane_gap(group: &Group, plane: Surface) -> Option<f32> {
    let n = plane.normal.normalize_or(Vec3::Z);
    group
        .iter()
        .flatten()
        .filter_map(|shape| shape.deepest(n))
        .map(|point| (point - plane.position).dot(n) / n.z.max(0.2))
        .reduce(f32::min)
}

/// The deepest point of a group along a plane's normal.
fn group_contact(group: &Group, normal: Vec3) -> Option<Vec3> {
    group
        .iter()
        .flatten()
        .filter_map(|shape| shape.deepest(normal))
        .min_by(|a, b| a.dot(normal).total_cmp(&b.dot(normal)))
}

#[derive(Clone, Copy, Debug)]
struct Lowest {
    /// World position of the lowest posed contact.
    point: Vec3,
    /// The contact shapes of each group (`GROUPS`) in the same pose: one
    /// support cast each, below its lowest point, when the solve completes.
    groups: [Group; GROUPS],
    /// Each foot stands on its sole (sole down, shin rising over it).
    stance: [bool; 2],
    /// Each hand's volume, never a body contact.
    hands: [Option<Shape>; 2],
    /// Each hip joint (world).
    hips: [Option<Vec3>; 2],
    /// The lower back (mTorso), where a lying torso bends (world).
    spine: Option<Vec3>,
    /// Height of the lowest sole above the standing floor.
    sole: Option<f32>,
}

/// Each contact group's lowest moment over the held animation: what no
/// phase of the loop may sink below, and where each part rests.
#[derive(Clone, Copy)]
struct Track {
    /// The avatar's origin the shapes are placed for: a root move (a hover
    /// change, root jitter under the re-solve distance) carries them along.
    origin: Vec3,
    /// Each group's lowest contact height and its shapes at that moment.
    groups: [Option<(f32, Group)>; GROUPS],
    hands: [Option<(f32, Shape)>; 2],
    /// Each foot's stance at its own lowest moment.
    stance: [bool; 2],
    /// Where each limb group bends at its lowest moment: a leg's hip, the
    /// chest's and head's lower back.
    hips: [Option<Vec3>; GROUPS],
    /// The lowest body contact of the loop.
    lowest: f32,
    /// The lowest seat or torso contact: the level a hand or a torso rests
    /// at (a leg sunk in an uphill slope does not move it).
    body: f32,
    sole: Option<f32>,
    /// What the last solve saw (groups, hands, lowest).
    seen: Option<([Option<f32>; GROUPS], [Option<f32>; 2], f32)>,
}

impl Track {
    fn new(origin: Vec3) -> Self {
        Track {
            origin,
            groups: [None; GROUPS],
            hands: [None; 2],
            stance: [false; 2],
            hips: [None; GROUPS],
            lowest: f32::INFINITY,
            body: f32::INFINITY,
            sole: None,
            seen: None,
        }
    }

    fn shift(&mut self, origin: Vec3) {
        let delta = origin - self.origin;
        if delta == Vec3::ZERO {
            return;
        }
        self.origin = origin;
        let moved = |shape: Shape| match shape {
            Shape::Volume(m) => Shape::Volume(Mat4::from_translation(delta) * m),
            Shape::Point(p) => Shape::Point(p + delta),
        };
        for (z, group) in self.groups.iter_mut().flatten() {
            *z += delta.z;
            *group = group.map(|shape| shape.map(moved));
        }
        for (z, hand) in self.hands.iter_mut().flatten() {
            *z += delta.z;
            *hand = moved(*hand);
        }
        self.lowest += delta.z;
        self.body += delta.z;
        for hip in self.hips.iter_mut().flatten() {
            *hip += delta;
        }
        if let Some((groups, hands, lowest)) = &mut self.seen {
            for z in groups.iter_mut().chain(hands.iter_mut()).flatten() {
                *z += delta.z;
            }
            *lowest += delta.z;
        }
    }

    fn add(&mut self, sample: &Lowest) {
        self.lowest = self.lowest.min(sample.point.z);
        self.sole = match (self.sole, sample.sole) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        };
        for (group, (slot, shapes)) in self.groups.iter_mut().zip(&sample.groups).enumerate() {
            let Some(z) = group_contact(shapes, Vec3::Z).map(|c| c.z) else {
                continue;
            };
            if !(1..=4).contains(&group) {
                self.body = self.body.min(z);
            }
            if slot.is_none_or(|(old, _)| z < old) {
                *slot = Some((z, *shapes));
                if matches!(group, 3 | 4) {
                    self.stance[group - 3] = sample.stance[group - 3];
                }
                if (1..=4).contains(&group) {
                    self.hips[group] = sample.hips[(group - 1) % 2];
                }
                if matches!(group, CHEST | HEAD) {
                    self.hips[group] = sample.spine;
                }
            }
        }
        for (slot, hand) in self.hands.iter_mut().zip(sample.hands) {
            let Some((hand, z)) = hand.and_then(|hand| Some((hand, hand.deepest(Vec3::Z)?.z))) else {
                continue;
            };
            if slot.is_none_or(|(old, _)| z < old) {
                *slot = Some((z, hand));
            }
        }
    }

    /// Something the last solve did not see: a part lower by `NEW_DEPTH`,
    /// a part (a torso, a hand) newly resting on the ground.
    fn news(&self) -> bool {
        let Some((groups, hands, lowest)) = self.seen else { return false };
        let deeper = |now: Option<f32>, then: Option<f32>| match (now, then) {
            (Some(now), Some(then)) => now < then - NEW_DEPTH,
            (Some(_), None) => true,
            _ => false,
        };
        self.lowest < lowest - NEW_DEPTH
            || self.groups.iter().zip(groups).any(|(now, then)| deeper(now.map(|g| g.0), then))
            || self
                .hands
                .iter()
                .zip(hands)
                .any(|(now, then)| deeper(now.map(|h| h.0).filter(|z| z - self.body <= HAND_REST), then))
    }

    fn mark_seen(&mut self) {
        self.seen = Some((
            self.groups.map(|g| g.map(|g| g.0)),
            self.hands.map(|h| h.map(|h| h.0).filter(|z| z - self.body <= HAND_REST)),
            self.lowest,
        ));
    }
}

/// A render-origin jump of whole regions (a border crossing re-bases every
/// position by 256 m steps), with the avatar's own small move left out.
fn region_shift(delta: Vec3) -> Option<Vec3> {
    const REGION: f32 = 256.0;
    let whole = |d: f32| (d / REGION).round() * REGION;
    let shift = Vec3::new(whole(delta.x), whole(delta.y), 0.0);
    (shift != Vec3::ZERO && (delta - shift).length() < RESOLVE_DISTANCE * 20.0).then_some(shift)
}

/// How much of a fit applies: `float` is the part's height over its ground
/// as posed now, `rest` at its own lowest moment. Whole near its rest, none
/// once the animation has lifted it away.
fn nearness(float: f32, rest: f32) -> f32 {
    let t = ((float - rest - NEAR) / (FAR - NEAR)).clamp(0.0, 1.0);
    1.0 - t * t * (3.0 - 2.0 * t)
}

pub(super) struct Input<'a> {
    /// Posed source matrices (model space), before any ground correction.
    pub world: &'a [Mat4],
    pub frame: Frame,
    /// Active motions by id; a change re-solves the held offset.
    pub signature: u64,
    /// Every active motion is at full weight and none is fading out.
    pub settled: bool,
    /// Terrain foot placement can take both legs this frame.
    pub feet_available: bool,
    /// Each leg may be refitted (no stronger animation protects it).
    pub legs_available: [bool; 2],
    /// Fit the limbs to the ground (Dynamic ground sit).
    pub limbs: bool,
    /// The experimental fits too: resting hands, a raised knee, a lying back.
    pub experimental: bool,
    /// The height goes to the simulator as our automatic ground hover
    /// (`HoverHeight::apply_ground_solve`): no local body offset, the hover
    /// moves the avatar, and the next solve measures from there.
    pub server: bool,
    /// The absolute-pelvis origin change foot placement also applies.
    pub reference_offset: Vec3,
    pub max_height: f32,
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Sit {
    /// Model-space pelvis translation.
    pub pelvis: Vec3,
    /// The feet carry this sit: `pelvis` belongs to the source pose, before
    /// foot placement, as for a stand.
    pub planted: bool,
    /// Each leg brought down to its own ground, for a rigid sit: the hip
    /// joint and a rotation applied before its animated local rotation.
    pub hips: [Option<(usize, Quat)>; 2],
    /// Each bent leg's foot brought down by straightening the knee, after
    /// the hip swing: hip, knee and ankle (the foot keeps its orientation).
    pub knees: [Option<(usize, Quat)>; 6],
    /// Each resting hand brought to its own ground: shoulder, elbow and
    /// wrist, the same way (the hand keeps its orientation).
    pub arms: [Option<(usize, Quat)>; 6],
    /// A lying torso bent to its ground: the lower back, then the neck.
    pub spine: [Option<(usize, Quat)>; 2],
}

impl Sit {
    /// Every joint the fit turns, with the rotation applied before its
    /// animated local rotation.
    pub(super) fn fitted(&self) -> impl Iterator<Item = (usize, Quat)> + '_ {
        // (the knees after the hips: they were solved on the swung leg)
        self.hips
            .iter()
            .chain(&self.knees)
            .chain(&self.arms)
            .chain(&self.spine)
            .flatten()
            .copied()
    }
}

#[derive(Default)]
enum Solve {
    #[default]
    Waiting,
    Sampling {
        since: Instant,
    },
    Held,
}

#[derive(Default)]
pub(super) struct SitHeight {
    setup: Option<Setup>,
    signature: Option<u64>,
    origin: Option<Vec3>,
    solve: Solve,
    target: f32,
    /// Soles to the standing floor, for foot placement.
    sole_target: Option<f32>,
    planted: bool,
    height: Option<Height>,
    /// The held animation's lowest moments (boxed: a few kilobytes).
    track: Option<Box<Track>>,
    /// Each group's ground plane, held from the solve: the legs are fitted
    /// against it every frame without a new scene query.
    planes: [Option<Surface>; GROUPS],
    /// Each group's and hand's height over its plane at its lowest moment, as
    /// posed: where its fit applies whole.
    rests: [Option<f32>; GROUPS],
    hand_rests: [Option<f32>; 2],
    /// How far each leg group can lift itself (`leg_lifts`), held.
    lifts: [f32; GROUPS],
    /// Which legs float over a slope (not a drop past the limit), held from
    /// the solve, and their fit's weight, blended.
    fit: [bool; 2],
    legs: [Height; 2],
    /// Each resting hand's ground plane, held from the solve, and its fit's
    /// weight, blended.
    hand_planes: [Option<Surface>; 2],
    arms: [Height; 2],
    /// A resting chest or head floats over its ground (lying on a slope),
    /// held from the solve, and the spine fit's weight, blended.
    spine_fit: bool,
    spine: Height,
    /// The safety rule's weight (`POSE_UP`) and the experimental fits',
    /// blended so a roll fades the fits out rather than snapping.
    posture: Height,
    experimental: Height,
    /// Model-space direction of world up, for the release fade.
    up: Vec3,
    /// Completed solves, and the last one's height change (m): what the
    /// automatic ground hover takes.
    solves: u64,
    solution: Option<(u64, f32)>,
    sampled: Option<Instant>,
    last_solve: Option<Instant>,
    /// The last frame's automatic-hover mode.
    server: Option<bool>,
}

impl SitHeight {
    /// The last completed solve: its count and the height change it asks.
    pub(super) fn solution(&self) -> Option<(u64, f32)> {
        self.solution
    }

    pub(super) fn resume(&mut self, duration: Duration) {
        self.sampled = self.sampled.and_then(|at| at.checked_add(duration));
        self.last_solve = self.last_solve.and_then(|at| at.checked_add(duration));
        if let Solve::Sampling { since } = &mut self.solve {
            *since += duration;
        }
    }

    /// The solve: one cast per contact group (and resting hand) below its
    /// lowest moment, the body brought down until its first contact touches
    /// in every phase, and what each limb and the spine fit against.
    fn solve_from(&mut self, track: &Track, input: &Input<'_>, max_height: f32, ground: &dyn Fn(Vec3) -> Option<Surface>) {
        // The only scene queries of this solve, one per contact group: the
        // body comes down (or up) until its first contact touches, so a
        // foot hanging over a lower ground never sinks the seat into the
        // rock it rests on.
        let planes = group_planes(track, max_height, ground);
        let gaps = group_gaps(track, &planes);
        let lifts = leg_lifts(track, &planes);
        let touch = first_touch(&gaps, &lifts, track.stance);
        self.target = touch.map_or(0.0, |(gap, _)| -gap);
        let first = touch.map_or(0.0, |(gap, _)| gap);
        // A floating leg over ground clearly below the seat's slope hangs
        // off a ledge as posed; over the same slope it follows it.
        let ledges: [bool; GROUPS] = std::array::from_fn(|group| {
            (1..=4).contains(&group) && gaps[group].is_some_and(|gap| gap - first > LEG_FIT_MIN) && is_ledge(track, &planes, group)
        });
        self.planes = planes;
        // each part's own height over its ground at its lowest moment, as
        // posed: where its fit applies whole (`nearness`)
        self.rests = std::array::from_fn(|group| gaps[group].filter(|_| !ledges[group]));
        self.lifts = lifts;
        // A leg over its ground (not off a ledge) follows it each frame,
        // down a slope or up out of one; so does a resting chest or head.
        self.fit = [0, 1].map(|side| touch.is_some() && [1 + side, 3 + side].iter().any(|&group| self.rests[group].is_some()));
        self.spine_fit = touch.is_some() && SPINE.iter().any(|&(group, _)| self.rests[group].is_some());
        // A hand the pose rests near the ground: one more cast each. Within
        // the limit of where the body comes down, it reaches its ground, up
        // or down; farther is a reach off a ledge.
        let hands = [0, 1].map(|side| {
            let (z, hand) = track.hands[side]?;
            if z - track.body > HAND_REST {
                return None;
            }
            let contact = hand.deepest(Vec3::Z)?;
            let plane = support(contact, max_height, ground)?;
            let gap = plane_gap(&single(hand), plane)?;
            ((gap - first).abs() <= max_height).then_some((plane, gap))
        });
        self.hand_planes = hands.map(|hand| hand.map(|(plane, _)| plane));
        self.hand_rests = hands.map(|hand| hand.map(|(_, gap)| gap));
        self.sole_target = track.sole.map(|sole| -sole);
        self.planted = touch.is_some_and(|(_, planted)| planted);
        self.solves += 1;
        // What the hover takes is always measured against the ground, so a
        // solve after it applied asks for nothing more. The soles-to-floor
        // change of a planted sit comes from the pose alone: sent once per
        // solve, it would add up each time.
        let planted = self.planted && input.feet_available && self.sole_target.is_some();
        let change = if planted && !input.server {
            self.sole_target.unwrap_or(0.0)
        } else {
            self.target
        };
        // no ground found under any contact: nothing to give
        let id = SOLVE_IDS.fetch_add(1, Ordering::Relaxed);
        self.solution = touch.map(|_| (id, change.clamp(-max_height, max_height)));
        // (ours, sent as the automatic hover, at info; every other avatar's
        // at debug)
        log::log!(
            target: "aurora_viewer::ground_sit",
            if input.server { log::Level::Info } else { log::Level::Debug },
            "ground sit solve {}: change {:+.3} m (measured {:+.3}, ground found {}, soles {:?}, planted {}, server {}, resting torso {:?}, hands {:?}, rests seat/knees/feet/torso/chest/head {})",
            self.solves,
            change,
            self.target,
            touch.is_some(),
            self.sole_target,
            self.planted,
            input.server,
            [LOWER_TORSO, CHEST, HEAD].map(|group| self.planes[group].is_some()),
            self.hand_planes.map(|plane| plane.is_some()),
            self.rests
                .iter()
                .map(|rest| rest.map_or("-".into(), |rest| format!("{rest:+.2}")))
                .collect::<Vec<_>>()
                .join(" "),
        );
    }

    pub(super) fn update(
        &mut self,
        rig: &Rig,
        base: &SkeletonBase,
        input: Option<Input<'_>>,
        now: Instant,
        ground: &dyn Fn(Vec3) -> Option<Surface>,
    ) -> Option<Sit> {
        let dt = self
            .sampled
            .replace(now)
            .map_or(0.0, |at| now.saturating_duration_since(at).as_secs_f32())
            .min(0.1);
        let Some(input) = input else {
            // Standing up (or switched off): release toward the source pose.
            let height = self.height.as_mut()?;
            height.follow(0.0, dt);
            if height.value.abs() < 1e-4 && height.velocity.abs() < 1e-3 {
                *self = Self::default();
                return None;
            }
            return Some(Sit {
                pelvis: self.up * height.value,
                planted: false,
                hips: [None; 2],
                knees: [None; 6],
                arms: [None; 6],
                spine: [None; 2],
            });
        };
        let frame = input.frame;
        let origin = frame.to_world.w_axis.truncate();
        if self.setup.as_ref().is_none_or(|setup| !setup.matches(base, frame.sole_height)) {
            self.setup = Setup::new(rig, base, frame.sole_height);
            self.solve = Solve::Waiting;
        }
        // A region crossing moves every avatar's render origin by whole
        // regions: carry the held planes and the height along (no snap) and
        // solve again, which also corrects a teleport that happened to land
        // a whole number of regions away.
        if let Some(previous) = self.origin
            && let Some(shift) = region_shift(origin - previous)
        {
            for plane in self.planes.iter_mut().chain(self.hand_planes.iter_mut()).flatten() {
                plane.position += shift;
            }
            self.origin = Some(previous + shift);
            self.solve = Solve::Waiting;
        }
        // Turning the automatic ground hover on or off re-solves: a solve
        // made for the other mode may not be measured against the ground.
        if self.server.replace(input.server).is_some_and(|server| server != input.server) {
            self.solve = Solve::Waiting;
        }
        if let Some(previous) = self.origin {
            if previous.distance_squared(origin) > TELEPORT_DISTANCE_SQUARED {
                self.height = None;
                self.target = 0.0;
                self.lifts = [0.0; GROUPS];
                self.planes = Default::default();
                self.rests = Default::default();
                self.hand_rests = Default::default();
                self.fit = Default::default();
                self.hand_planes = Default::default();
                self.arms = Default::default();
                self.spine_fit = false;
                self.spine = Height::default();
                self.legs = Default::default();
                self.solve = Solve::Waiting;
            } else if previous.distance(origin) > RESOLVE_DISTANCE {
                self.solve = Solve::Waiting;
            }
        }
        if self.signature != Some(input.signature) || matches!(self.solve, Solve::Waiting) {
            self.signature = Some(input.signature);
            self.origin = Some(origin);
            self.solve = Solve::Waiting;
        }
        let max_height = input.max_height.max(0.0);
        // The posed contacts of this frame, measured once for the watch, the
        // height and the leg fit.
        let floor = self
            .setup
            .as_ref()
            .map(|setup| frame.to_world.transform_point3(Vec3::Z * setup.floor + input.reference_offset).z);
        let current = lowest(rig, self.setup.as_ref(), input.world, frame.to_world, floor);
        if !input.settled {
            // Ease-ins and fades pass through mid-blend poses; keep the
            // previous offset until the new pose is the one being held.
            if !matches!(self.solve, Solve::Held) {
                self.solve = Solve::Waiting;
            }
        } else {
            // Watch the pose (pose math only): the first window, then
            // whatever the held animation shows that the solve did not.
            if matches!(self.solve, Solve::Waiting) {
                self.track = Some(Box::new(Track::new(origin)));
                self.solve = Solve::Sampling { since: now };
            }
            let track = self.track.get_or_insert_with(|| Box::new(Track::new(origin)));
            track.shift(origin);
            if let Some(sample) = &current {
                track.add(sample);
            }
            let due = match self.solve {
                Solve::Sampling { since } => now.saturating_duration_since(since).as_secs_f32() >= SAMPLE_SECONDS,
                Solve::Held => {
                    track.news()
                        && self
                            .last_solve
                            .is_none_or(|at| now.saturating_duration_since(at).as_secs_f32() >= RESOLVE_SECONDS)
                }
                Solve::Waiting => false,
            };
            if due {
                self.last_solve = Some(now);
                track.mark_seen();
                let track = **track;
                self.solve_from(&track, &input, max_height, ground);
                self.solve = Solve::Held;
            }
        }
        // Foot placement cannot take protected legs: the rigid offset keeps
        // the sole contact instead of leaving the sit uncorrected.
        let planted = self.planted && input.feet_available && self.sole_target.is_some();
        // The body rests on its first contact in the pose of this frame,
        // against the held planes (pose math, no query): each phase of a
        // loop on the ground, a sit and a lie alike. Our automatic ground
        // hover carries the loop's height for everyone; drawing the limbs,
        // we lower a floating phase on top of it, measured from where the
        // hover put us, so nothing drops twice.
        let phase = if planted {
            None
        } else {
            current.as_ref().and_then(|now| {
                let gaps: [Option<f32>; GROUPS] =
                    std::array::from_fn(|group| self.planes[group].and_then(|plane| plane_gap(&now.groups[group], plane)));
                first_touch(&gaps, &self.lifts, now.stance).map(|(gap, _)| -gap)
            })
        };
        let goal = match (planted, input.server) {
            (true, false) => self.sole_target.unwrap_or(0.0),
            (true, true) => 0.0,
            (false, false) => phase.unwrap_or(self.target),
            (false, true) if input.limbs => phase.unwrap_or(0.0),
            (false, true) => 0.0,
        };
        let goal = goal.clamp(-max_height, max_height);
        let height = self.height.get_or_insert(Height { value: 0.0, velocity: 0.0 });
        height.follow(goal, dt);
        // A lowered limit applies at once, like the foot limit.
        height.constrain(-max_height, max_height);
        self.up = frame.to_world.inverse().transform_vector3(Vec3::Z);
        let pelvis = self.up * height.value;
        let rigid = !planted;
        // The safety rule: only a sit (spine up) or a back lie (front up)
        // is fitted; a roll onto the belly or the side fades every limb fit
        // out, the body height staying.
        let posture_ok = input.world.get(rig.pelvis).is_some_and(|pelvis| {
            let turn = orientation(frame.to_world * *pelvis);
            (turn * Vec3::Z).z > POSE_UP || (turn * Vec3::X).z > POSE_UP
        });
        self.posture.follow(if posture_ok { 1.0 } else { 0.0 }, dt);
        self.posture.constrain(0.0, 1.0);
        self.experimental.follow(if input.experimental { 1.0 } else { 0.0 }, dt);
        self.experimental.constrain(0.0, 1.0);
        let safe = self.posture.value;
        let extra = safe * self.experimental.value;
        for (side, leg) in self.legs.iter_mut().enumerate() {
            let on = rigid && input.limbs && self.fit[side] && input.legs_available[side];
            leg.follow(if on { 1.0 } else { 0.0 }, dt);
            leg.constrain(0.0, 1.0);
        }
        let on = rigid && input.limbs && self.spine_fit;
        self.spine.follow(if on { 1.0 } else { 0.0 }, dt);
        self.spine.constrain(0.0, 1.0);
        // The spine first: the arms then reach from where it put the
        // shoulders.
        let bent = if rigid {
            fit_spine(
                rig,
                input.world,
                frame.to_world,
                &self.planes,
                &self.rests,
                height.value,
                max_height,
                self.spine.value * extra,
            )
        } else {
            None
        };
        let (spine, arm_world) = match &bent {
            Some((spine, world)) => (*spine, world.as_slice()),
            None => ([None; 2], input.world),
        };
        for (side, arm) in self.arms.iter_mut().enumerate() {
            let on = rigid && input.limbs && self.hand_planes[side].is_some();
            arm.follow(if on { 1.0 } else { 0.0 }, dt);
            arm.constrain(0.0, 1.0);
        }
        let arms = if rigid {
            fit_arms(
                rig,
                arm_world,
                frame.to_world,
                &self.hand_planes,
                &self.hand_rests,
                height.value,
                max_height,
                self.arms.map(|arm| arm.value * extra),
            )
        } else {
            [None; 6]
        };
        let hips = match (&self.setup, rigid) {
            (Some(setup), true) => fit_legs(
                rig,
                setup,
                input.world,
                frame.to_world,
                current.as_ref(),
                &self.planes,
                &self.rests,
                height.value,
                self.legs.map(|leg| leg.value * safe),
            ),
            _ => [None; 2],
        };
        let knees = match (&self.setup, rigid) {
            (Some(setup), true) if extra > 1e-4 => bend_knees(
                rig,
                setup,
                &with_hips(rig, input.world, frame.to_world, &hips),
                frame.to_world,
                &self.planes,
                &self.rests,
                height.value,
                self.legs.map(|leg| leg.value * extra),
            ),
            _ => [None; 6],
        };
        Some(Sit {
            pelvis,
            planted,
            hips,
            knees,
            arms,
            spine,
        })
    }
}

/// `Scene::ground_surface` casts from `MAX_GROUND_FEET_HEIGHT` above the
/// point it is given and keeps the highest support. Shift the point so the
/// cast starts at `ceiling` instead.
fn support_below(ground: &dyn Fn(Vec3) -> Option<Surface>, point: Vec3, ceiling: f32) -> Option<Surface> {
    ground(point.with_z(ceiling - crate::settings::MAX_GROUND_FEET_HEIGHT)).filter(|hit| hit.normal.z > 0.2 && hit.position.z <= ceiling)
}

/// The support right below `point`. The cast starts just past the clamp
/// over the point, so a table or a bench above the seat is never taken for
/// its floor.
fn support(point: Vec3, max_height: f32, ground: &dyn Fn(Vec3) -> Option<Surface>) -> Option<Surface> {
    support_below(ground, point, point.z + max_height + QUERY_CLEARANCE)
}

/// The ground plane under each contact group: one cast below its lowest
/// point, the solve's only scene queries. The plane's normal is the slope
/// the whole group is measured against.
fn group_planes(track: &Track, max_height: f32, ground: &dyn Fn(Vec3) -> Option<Surface>) -> [Option<Surface>; GROUPS] {
    let mut planes = [None; GROUPS];
    // the seat first: a leg's higher ground must be on its slope
    for index in 0..GROUPS {
        let Some((z, shapes)) = track.groups[index] else { continue };
        // a torso that never comes down to the ground is never a contact
        if index >= LOWER_TORSO && z - track.body > TORSO_REST {
            continue;
        }
        let Some(contact) = group_contact(&shapes, Vec3::Z) else { continue };
        // A leg that can lift itself out of an uphill slope looks for its
        // ground that much higher (a foot well under the slope), but only
        // takes it on the seat's own slope: a table over the legs, a step
        // up, is not that slope, and the usual cast applies.
        let reach = leg_reach(track, index, None);
        let higher = (reach > 0.0)
            .then(|| support_below(ground, contact, contact.z + max_height + QUERY_CLEARANCE + reach))
            .flatten()
            .filter(|hit| planes[0].is_some_and(|seat| (height_at(*hit, contact) - height_at(seat, contact)).abs() <= LEDGE));
        planes[index] = higher.or_else(|| support(contact, max_height, ground));
    }
    planes
}

/// The height of `plane` carried on at `point`'s horizontal position.
fn height_at(plane: Surface, point: Vec3) -> f32 {
    let n = plane.normal.normalize_or(Vec3::Z);
    plane.position.z - (n.x * (point.x - plane.position.x) + n.y * (point.y - plane.position.y)) / n.z.max(0.2)
}

/// Each group's height over its ground plane (negative: sunk).
fn group_gaps(track: &Track, planes: &[Option<Surface>; GROUPS]) -> [Option<f32>; GROUPS] {
    let mut gaps = [None; GROUPS];
    for (gap, (group, plane)) in gaps.iter_mut().zip(track.groups.iter().zip(planes)) {
        *gap = group.zip(*plane).and_then(|((_, shapes), plane)| plane_gap(&shapes, plane));
    }
    gaps
}

/// Swing each fitted leg at its hip, in the vertical plane of its contact,
/// until the first of its knee and foot meets its held ground plane, once
/// the body is `lift` higher (the rigid offset). Pose math only, every
/// frame: the leg follows the animation against a fixed plane, so nothing
/// jitters. `weights` fade each fit in and out. Returns, per leg, the hip
/// joint and the rotation to apply before its local rotation.
#[allow(clippy::too_many_arguments)]
fn fit_legs(
    rig: &Rig,
    setup: &Setup,
    world: &[Mat4],
    to_world: Mat4,
    current: Option<&Lowest>,
    planes: &[Option<Surface>; GROUPS],
    rests: &[Option<f32>; GROUPS],
    lift: f32,
    weights: [f32; 2],
) -> [Option<(usize, Quat)>; 2] {
    if weights.iter().all(|weight| *weight < 1e-4) {
        return [None; 2];
    }
    let Some(lowest) = current else {
        return [None; 2];
    };
    [0, 1].map(|side| {
        let weight = weights[side];
        if weight < 1e-4 {
            return None;
        }
        let hip = setup.legs[side].joints[0];
        let parent = rig.parent[hip]?;
        let at = (to_world * *world.get(hip)?).w_axis.truncate() + Vec3::Z * lift;
        let swings: Vec<(f32, Quat, usize, f32)> = [1 + side, 3 + side]
            .into_iter()
            .filter_map(|group| {
                let plane = planes[group]?;
                let normal = plane.normal.normalize_or(Vec3::Z);
                // a knee or foot the animation has lifted away neither
                // reaches nor stops the other
                let near = nearness(plane_gap(&lowest.groups[group], plane)?, rests[group]?);
                let shapes = &levered(&lowest.groups[group], at);
                let now = plane_gap(shapes, plane)? + lift;
                if near < 1e-3 {
                    return None;
                }
                let weight = weight * near;
                if (now * weight).abs() < 1e-4 {
                    return Some((now, Quat::IDENTITY, group, weight));
                }
                let contact = group_contact(shapes, normal)? + Vec3::Z * lift;
                // The swing also carries the contact along the slope: refine
                // the drop (down, or up out of an uphill slope) against the
                // plane where the contact lands.
                let mut drop = now;
                for _ in 0..2 {
                    let landed = at + swing_down(at, contact, drop)? * (contact - at);
                    drop = (drop + (landed - plane.position).dot(normal) / normal.z.max(0.2)).clamp(-1.0, 1.0);
                }
                Some((now, swing_down(at, contact, drop * weight)?, group, weight))
            })
            .collect();
        let angle = |(_, swing, _, _): &&(f32, Quat, usize, f32)| swing.to_axis_angle().1;
        // sinking into an uphill slope, the deepest of knee and foot must
        // clear it; floating, the first of them to touch stops the swing
        let sinking = |(now, ..): &&(f32, Quat, usize, f32)| *now < -SINK_MIN;
        let pick = if swings.iter().any(|swing| sinking(&swing)) {
            swings.iter().filter(sinking).max_by(|a, b| angle(a).total_cmp(&angle(b)))
        } else {
            swings.iter().min_by(|a, b| angle(a).total_cmp(&angle(b)))
        };
        let &(_, picked, _, weight) = pick?;
        let (axis, first) = picked.to_axis_angle();
        if first < 1e-5 {
            return None;
        }
        // A tilted volume brings a lower point of its surface to the
        // bottom: solve the angle itself against the leg's lowest gap.
        let up = Mat4::from_translation(Vec3::Z * lift);
        let pairs: Vec<(Shape, Surface)> = swings
            .iter()
            .filter_map(|&(_, _, group, _)| Some((group, planes[group]?)))
            .flat_map(|(group, plane)| {
                levered(&lowest.groups[group], at)
                    .into_iter()
                    .flatten()
                    .map(move |shape| match shape {
                        Shape::Volume(m) => (Shape::Volume(up * m), plane),
                        Shape::Point(p) => (Shape::Point(p + Vec3::Z * lift), plane),
                    })
            })
            .collect();
        let gap_at = |angle: f32| turned_gap(&pairs, at, Quat::from_axis_angle(axis, angle));
        let goal = gap_at(0.0)? * (1.0 - weight);
        let turn = solve_turn(|angle| gap_at(angle).map(|gap| gap - goal), first, LEG_SWING * 2.0)?.clamp(-LEG_SWING, LEG_SWING);
        if turn.abs() < 1e-5 {
            return None;
        }
        let swing = Quat::from_axis_angle(axis, turn);
        // world-space swing → before the hip's local rotation
        let frame = orientation(to_world * *world.get(parent)?);
        Some((hip, (frame.inverse() * swing * frame).normalize()))
    })
}

/// A group's shapes far enough from `hip` to steer its swing (`HIP_LEVER`).
fn levered(group: &Group, hip: Vec3) -> Group {
    group.map(|shape| shape.filter(|shape| shape.deepest(Vec3::Z).is_some_and(|p| (p - hip).with_z(0.0).length() >= HIP_LEVER)))
}

/// `world` with the hip swings applied (their local rotations turned back
/// into world swings about each hip), for the knees to bend from.
fn with_hips(rig: &Rig, world: &[Mat4], to_world: Mat4, hips: &[Option<(usize, Quat)>; 2]) -> Vec<Mat4> {
    let mut pose = world.to_vec();
    for &(hip, local) in hips.iter().flatten() {
        let (Some(parent), Some(at)) = (rig.parent[hip], pose.get(hip).map(|m| (to_world * *m).w_axis.truncate())) else {
            continue;
        };
        let Some(frame) = pose.get(parent).map(|m| orientation(to_world * *m)) else {
            continue;
        };
        pose = swung(rig, &pose, to_world, hip, at, frame * local * frame.inverse());
    }
    pose
}

/// Bring a bent leg's floating foot down to its held plane by straightening
/// the knee (two bones, the shared hinge solver), the knee staying up: a
/// knee-up sit or lie whose hip swing stopped on the knee. The foot keeps
/// its orientation; a straightening that would sink the knee backs off.
/// Pose math each frame. Returns hip, knee and ankle of each leg with the
/// rotation to apply before its local rotation.
#[allow(clippy::too_many_arguments)]
fn bend_knees(
    rig: &Rig,
    setup: &Setup,
    world: &[Mat4],
    to_world: Mat4,
    planes: &[Option<Surface>; GROUPS],
    rests: &[Option<f32>; GROUPS],
    lift: f32,
    weights: [f32; 2],
) -> [Option<(usize, Quat)>; 6] {
    let mut out = [None; 6];
    if weights.iter().all(|weight| *weight < 1e-4) {
        return out;
    }
    let Some(lowest) = lowest(rig, Some(setup), world, to_world, None) else {
        return out;
    };
    for side in 0..2 {
        let fit = (|| {
            let (knee_group, foot_group) = (1 + side, 3 + side);
            let plane = planes[foot_group]?;
            let now = plane_gap(&lowest.groups[foot_group], plane)? + lift;
            let drop = now * weights[side] * nearness(now - lift, rests[foot_group]?);
            if drop < 1e-3 {
                return None;
            }
            let [hip, knee, ankle] = setup.legs[side].joints;
            let parent = rig.parent[hip]?;
            let posed = |pose: &[Mat4], j: usize| pose.get(j).map(|m| to_world * *m);
            let at = |j: usize| posed(world, j).map(|m| m.w_axis.truncate());
            let (hp, kp, ap) = (at(hip)?, at(knee)?, at(ankle)?);
            let (upper, lower) = (kp - hp, ap - kp);
            if upper.angle_between(lower) < KNEE_BENT {
                return None;
            }
            // the knee's own bend plane (upper × lower): it is bent, so the
            // side is the anatomical one
            let side_axis = upper.cross(lower);
            let solve = |scale: f32| hinge(hp, kp, ap, ap - Vec3::Z * drop * scale, side_axis);
            // the knee must not sink: back off the straightening if it would
            let knee_gap = |(thigh, shin): (Quat, Quat)| {
                let pose = swung(rig, world, to_world, hip, hp, thigh);
                let bent_knee = hp + thigh * upper;
                let pose = swung(rig, &pose, to_world, knee, bent_knee, shin);
                let shapes = group_shapes(rig, &pose, to_world, knee_group);
                planes[knee_group].map_or(Some(f32::MAX), |plane| plane_gap(&shapes, plane).map(|gap| gap + lift))
            };
            let mut scale = 1.0;
            let mut turns = solve(scale)?;
            if knee_gap(turns)? < -0.005 {
                let (mut low, mut high) = (0.0, 1.0);
                for _ in 0..6 {
                    scale = (low + high) * 0.5;
                    if knee_gap(solve(scale)?)? < -0.005 {
                        high = scale;
                    } else {
                        low = scale;
                    }
                }
                scale = low;
                if scale < 1e-3 {
                    return None;
                }
                turns = solve(scale)?;
            }
            let (thigh, shin) = turns;
            // world-space deltas → before each joint's local rotation
            let local = |frame: Quat, delta: Quat| (frame.inverse() * delta * frame).normalize();
            let (gp, gh, gk) = (
                orientation(posed(world, parent)?),
                orientation(posed(world, hip)?),
                orientation(posed(world, knee)?),
            );
            Some([
                (hip, local(gp, thigh)),
                (knee, local(gh, thigh.inverse() * shin * thigh)),
                (ankle, local(gk, (shin * thigh).inverse())),
            ])
        })();
        if let Some(fit) = fit {
            for (slot, joint) in out[side * 3..side * 3 + 3].iter_mut().zip(fit) {
                *slot = Some(joint);
            }
        }
    }
    out
}

/// The lowest gap of shapes (each against its own plane) once turned by
/// `turn` about `pivot`.
fn turned_gap(pairs: &[(Shape, Surface)], pivot: Vec3, turn: Quat) -> Option<f32> {
    let about = Mat4::from_translation(pivot) * Mat4::from_quat(turn) * Mat4::from_translation(-pivot);
    pairs
        .iter()
        .filter_map(|(shape, plane)| {
            let turned = match *shape {
                Shape::Volume(m) => Shape::Volume(about * m),
                Shape::Point(p) => Shape::Point(about.transform_point3(p)),
            };
            plane_gap(&single(turned), *plane)
        })
        .reduce(f32::min)
}

/// The angle where `error` (a gap less its goal) reaches zero: secant steps
/// from 0 and a first guess, within `limit`.
fn solve_turn(error: impl Fn(f32) -> Option<f32>, guess: f32, limit: f32) -> Option<f32> {
    let (mut a0, mut g0) = (0.0, error(0.0)?);
    let (mut a1, mut g1) = (guess, error(guess)?);
    for _ in 0..6 {
        if g1.abs() < 1e-4 || (g1 - g0).abs() < 1e-7 {
            break;
        }
        let a2 = (a1 - g1 * (a1 - a0) / (g1 - g0)).clamp(-limit, limit);
        (a0, g0) = (a1, g1);
        a1 = a2;
        g1 = error(a1)?;
    }
    Some(a1)
}

/// A contact group's shapes in a pose.
fn group_shapes(rig: &Rig, world: &[Mat4], to_world: Mat4, group: usize) -> Group {
    let mut shapes = [None; GROUP_SHAPES];
    let volumes = VOLUMES.iter().filter(|(_, _, g)| *g == group);
    for (slot, (name, _, _)) in shapes.iter_mut().zip(volumes) {
        *slot = rig
            .names
            .get(*name)
            .and_then(|&j| world.get(j))
            .map(|m| Shape::Volume(to_world * *m));
    }
    shapes
}

/// `world` (model space) with `swing` (world space, about `pivot`) applied
/// to `joint` and everything under it.
fn swung(rig: &Rig, world: &[Mat4], to_world: Mat4, joint: usize, pivot: Vec3, swing: Quat) -> Vec<Mat4> {
    let about = to_world.inverse() * Mat4::from_translation(pivot) * Mat4::from_quat(swing) * Mat4::from_translation(-pivot) * to_world;
    let mut moved = vec![false; world.len()];
    let mut out = world.to_vec();
    for &j in &rig.order {
        if j >= world.len() {
            continue;
        }
        moved[j] = j == joint || rig.parent[j].is_some_and(|p| p < moved.len() && moved[p]);
        if moved[j] {
            out[j] = about * world[j];
        }
    }
    out
}

/// Bend a lying torso to its ground: the lower back until the first of the
/// chest and the head meets its held plane (the head, on its long lever,
/// must not be driven into the ground), then the neck until the head does,
/// down or back up; each at most `SPINE_BEND`, once the body is `lift`
/// higher. Pose math each frame, like the legs. Returns both joints'
/// rotations (before their local rotation) and the pose with the bend, for
/// the arms to reach from.
#[allow(clippy::too_many_arguments)]
fn fit_spine(
    rig: &Rig,
    world: &[Mat4],
    to_world: Mat4,
    planes: &[Option<Surface>; GROUPS],
    rests: &[Option<f32>; GROUPS],
    lift: f32,
    max_height: f32,
    weight: f32,
) -> Option<([Option<(usize, Quat)>; 2], Vec<Mat4>)> {
    if weight < 1e-4 {
        return None;
    }
    let mut pose = world.to_vec();
    let mut out = [None; 2];
    for (slot, (step, &(group, name))) in out.iter_mut().zip(SPINE.iter().enumerate()) {
        if planes[group].is_none() {
            continue;
        }
        let joint = rig.names.get(name).copied()?;
        let parent = rig.parent[joint]?;
        let posed = |pose: &[Mat4], j: usize| pose.get(j).map(|m| to_world * *m);
        // what this bend moves and must bring down (or out of the ground):
        // its group and the groups above it, each against its own plane
        let pairs: Vec<(Shape, Surface)> = SPINE[step..]
            .iter()
            .filter_map(|&(g, _)| Some((g, planes[g]?)))
            .flat_map(|(g, plane)| {
                group_shapes(rig, &pose, to_world, g)
                    .into_iter()
                    .flatten()
                    .map(move |shape| (shape, plane))
            })
            .collect();
        let pivot = posed(&pose, joint)?.w_axis.truncate();
        let up = Vec3::Z * lift;
        // the group's lowest gap once turned `angle` about `axis`
        let gap_at = |axis: Vec3, angle: f32| {
            let about =
                Mat4::from_translation(pivot) * Mat4::from_quat(Quat::from_axis_angle(axis, angle)) * Mat4::from_translation(-pivot);
            pairs
                .iter()
                .filter_map(|(shape, plane)| {
                    let turned = match *shape {
                        Shape::Volume(m) => Shape::Volume(about * m),
                        Shape::Point(p) => Shape::Point(about.transform_point3(p)),
                    };
                    plane_gap(&single(turned), *plane)
                })
                .reduce(f32::min)
                .map(|gap| gap + lift)
        };
        // The bend's axis: the one that lowers this group's own deepest
        // shape (or lifts it, sunk), in its vertical plane.
        let own = group_shapes(rig, &pose, to_world, group);
        let plane = planes[group]?;
        let normal = plane.normal.normalize_or(Vec3::Z);
        let own_gap = plane_gap(&own, plane)? + lift;
        // sitting up again, the back lets go
        let weight = weight * rests[group].map_or(0.0, |rest| nearness(own_gap - lift, rest));
        if weight < 1e-4 {
            continue;
        }
        let now = gap_at(Vec3::X, 0.0)?;
        // target: the first contact just touches, scaled by the fade
        let goal = now * (1.0 - weight);
        let drop = (now - goal).clamp(-max_height, max_height);
        if drop.abs() < 1e-4 {
            continue;
        }
        let contact = group_contact(&own, normal)? + up;
        let guess = swing_down(pivot + up, contact, own_gap.clamp(-max_height, max_height).signum() * drop.abs())?;
        let (axis, first) = guess.to_axis_angle();
        if first < 1e-5 {
            continue;
        }
        // A tilted volume brings a lower point of its surface to the
        // bottom: solve the angle itself (secant steps on the lowest gap).
        let error = |angle: f32| gap_at(axis, angle).map(|gap| gap - goal);
        let (mut a0, mut g0) = (0.0, error(0.0)?);
        let (mut a1, mut g1) = (first, error(first)?);
        for _ in 0..6 {
            if g1.abs() < 1e-4 || (g1 - g0).abs() < 1e-7 {
                break;
            }
            let a2 = (a1 - g1 * (a1 - a0) / (g1 - g0)).clamp(-SPINE_BEND * 2.0, SPINE_BEND * 2.0);
            (a0, g0) = (a1, g1);
            a1 = a2;
            g1 = error(a1)?;
        }
        let angle = a1.clamp(-SPINE_BEND, SPINE_BEND);
        if angle.abs() < 1e-5 {
            continue;
        }
        let swing = Quat::from_axis_angle(axis, angle);
        // the parent's frame as the bends below left it
        let frame = orientation(posed(&pose, parent)?);
        *slot = Some((joint, (frame.inverse() * swing * frame).normalize()));
        pose = swung(rig, &pose, to_world, joint, pivot, swing);
    }
    out.iter().any(Option::is_some).then_some((out, pose))
}

/// One shape (a hand, a single volume) as a contact group.
fn single(hand: Shape) -> Group {
    let mut group = [None; GROUP_SHAPES];
    group[0] = Some(hand);
    group
}

/// Bend each resting arm (two bones, shoulder and elbow) so its hand meets
/// its held ground plane once the body is `lift` higher, up or down within
/// `max_height`; the wrist turns back so the hand keeps its orientation.
/// Pose math only, every frame, like the legs. Returns shoulder, elbow and
/// wrist of each arm with the rotation to apply before its local rotation.
#[allow(clippy::too_many_arguments)]
fn fit_arms(
    rig: &Rig,
    world: &[Mat4],
    to_world: Mat4,
    planes: &[Option<Surface>; 2],
    rests: &[Option<f32>; 2],
    lift: f32,
    max_height: f32,
    weights: [f32; 2],
) -> [Option<(usize, Quat)>; 6] {
    let mut out = [None; 6];
    for (side, (hand, joints)) in HANDS.iter().enumerate() {
        let (Some(plane), weight) = (planes[side], weights[side]) else {
            continue;
        };
        if weight < 1e-4 {
            continue;
        }
        let Some(fit) = (|| {
            let joint = |name: &str| rig.names.get(name).copied();
            let [shoulder, elbow, wrist] = joints.map(joint);
            let (shoulder, elbow, wrist) = (shoulder?, elbow?, wrist?);
            let parent = rig.parent[shoulder]?;
            let posed = |j: usize| world.get(j).map(|m| to_world * *m);
            let volume = posed(joint(hand)?)?;
            let up = Vec3::Z * lift;
            let gap = plane_gap(&single(Shape::Volume(Mat4::from_translation(up) * volume)), plane)?;
            // a hand the animation lifts off the ground lets go
            let near = rests[side].map_or(0.0, |rest| nearness(gap - lift, rest));
            let rise = (-gap).clamp(-max_height, max_height) * weight * near;
            if rise.abs() < 1e-4 {
                return None;
            }
            let (s, e, w) = (posed(shoulder)?, posed(elbow)?, posed(wrist)?);
            let at = |m: Mat4| m.w_axis.truncate() + up;
            let (sp, ep, wp) = (at(s), at(e), at(w));
            // The elbow's own hinge, never the arm's current shape: a nearly
            // straight (or slightly over-straight) animated arm would give
            // the backward side and bend the elbow the wrong way. In the
            // skeleton the arms rest along ±Y and the elbow flexes the
            // forearm forward (+X): about local -Z on the left, +Z on the
            // right (upper × lower of a flexed arm, as `hinge` expects).
            let flex = if side == 0 { -Vec3::Z } else { Vec3::Z };
            let (upper, lower) = hinge(sp, ep, wp, wp + Vec3::Z * rise, orientation(e) * flex)?;
            // world-space deltas → before each joint's local rotation
            let local = |frame: Quat, delta: Quat| (frame.inverse() * delta * frame).normalize();
            let (gp, gs, ge) = (orientation(posed(parent)?), orientation(s), orientation(e));
            Some([
                (shoulder, local(gp, upper)),
                (elbow, local(gs, upper.inverse() * lower * upper)),
                (wrist, local(ge, (lower * upper).inverse())),
            ])
        })() else {
            continue;
        };
        for (slot, joint) in out[side * 3..side * 3 + 3].iter_mut().zip(fit) {
            *slot = Some(joint);
        }
    }
    out
}

/// The rotation about `hip`, in the vertical plane through `point`, that
/// lowers `point` by `drop` (raises it, negative), as far as the limb
/// reaches straight down or up.
fn swing_down(hip: Vec3, point: Vec3, drop: f32) -> Option<Quat> {
    let reach = point - hip;
    let length = reach.length();
    let across = reach.with_z(0.0);
    if length < 1e-3 || across.length() < 1e-4 {
        return None;
    }
    let z = (reach.z - drop).clamp(-length, length);
    let target = across.normalize() * (length * length - z * z).max(0.0).sqrt() + Vec3::Z * z;
    let swing = Quat::from_rotation_arc(reach / length, target.normalize());
    swing.is_finite().then_some(swing)
}

/// The first contact to meet its support, from `group_gaps`. Returns its
/// height over that support (negative: sunk) and whether it is a foot
/// standing on its sole, which then carries the body (a squat, a crouch). A
/// foot that is merely lowest, hanging over lower ground off a ledge, does
/// not.
fn first_touch(gaps: &[Option<f32>; GROUPS], lifts: &[f32; GROUPS], stance: [bool; 2]) -> Option<(f32, bool)> {
    // a leg that can lift itself out of the ground (`leg_lifts`) only
    // stops the body that much lower
    let (group, gap) = gaps
        .iter()
        .enumerate()
        .filter_map(|(group, gap)| Some((group, (*gap)? + lifts[group])))
        .min_by(|a, b| a.1.total_cmp(&b.1))?;
    let planted = matches!(group, 3 | 4) && stance[group - 3];
    Some((gap, planted))
}

/// How far each leg group can lift itself out of an uphill slope by
/// swinging at the hip (`LEG_SWING`), rather than lifting the body: only a
/// leg the pose holds about at the seat's level (`SEAT_LEVEL`, outstretched
/// in a sit, lying); a leg under a raised seat (kneeling, squatting)
/// carries the body.
fn leg_lifts(track: &Track, planes: &[Option<Surface>; GROUPS]) -> [f32; GROUPS] {
    std::array::from_fn(|group| {
        // at the part that sinks deepest into its slope (an uphill shin's
        // far end), not its lowest point (near the hip)
        let normal = planes[group].map(|plane| plane.normal.normalize_or(Vec3::Z));
        leg_reach(track, group, Some(normal.unwrap_or(Vec3::Z)))
    })
}

/// How high a leg group can lift itself by swinging at the hip: at its
/// deepest part along `normal`, or, `None`, at its farthest part from the
/// hip (the most it could). Zero for a leg under a raised seat, and for
/// anything but a leg.
fn leg_reach(track: &Track, group: usize, normal: Option<Vec3>) -> f32 {
    // a resting chest or head bends up at the lower back (`SPINE_BEND`)
    // before the body rises for it, as a leg swings
    if matches!(group, CHEST | HEAD) {
        let (Some((_, shapes)), Some(pivot)) = (track.groups[group], track.hips[group]) else {
            return 0.0;
        };
        let contact = group_contact(&shapes, normal.unwrap_or(Vec3::Z));
        return contact.map_or(0.0, |c| (c - pivot).with_z(0.0).length() * SPINE_BEND.tan());
    }
    if !(1..=4).contains(&group) {
        return 0.0;
    }
    let (Some((z, shapes)), Some(hip), Some((seat, _))) = (track.groups[group], track.hips[group], track.groups[0]) else {
        return 0.0;
    };
    if seat - z > SEAT_LEVEL {
        return 0.0;
    }
    let across = |point: Vec3| (point - hip).with_z(0.0).length();
    let distance = match normal {
        Some(normal) => group_contact(&shapes, normal).map_or(0.0, across),
        None => shapes
            .iter()
            .flatten()
            .filter_map(|shape| shape.deepest(Vec3::Z))
            .map(across)
            .fold(0.0, f32::max),
    };
    distance * LEG_SWING.tan()
}

/// Whether a floating leg group's ground lies clearly below the seat's slope
/// carried on under it, and stays so carried back to the seat (`LEDGE`):
/// off a ledge, not down a slope.
fn is_ledge(track: &Track, planes: &[Option<Surface>; GROUPS], group: usize) -> bool {
    let (Some(seat), Some(leg), Some((_, shapes))) = (planes[0], planes[group], track.groups[group]) else {
        return false;
    };
    let (Some(contact), Some(seat_at)) = (
        group_contact(&shapes, Vec3::Z),
        track.groups[0].and_then(|(_, seat)| group_contact(&seat, Vec3::Z)),
    ) else {
        return false;
    };
    // below the seat's ground carried out to the leg, and its own ground
    // carried back to the seat still below it: a step down, not a slope
    // that starts (or steepens) past the seat
    height_at(seat, contact) - height_at(leg, contact) > LEDGE && height_at(seat, seat_at) - height_at(leg, seat_at) > LEDGE
}

/// The lowest posed contact, in world space. Pure pose math: no scene query.
fn lowest(rig: &Rig, setup: Option<&Setup>, world: &[Mat4], to_world: Mat4, floor: Option<f32>) -> Option<Lowest> {
    let mut candidates: Vec<(Vec3, Part, usize, Shape)> = Vec::with_capacity(VOLUMES.len() + 8);
    for (name, part, group) in VOLUMES {
        let Some(matrix) = rig.names.get(name).and_then(|&j| world.get(j)) else {
            continue;
        };
        let volume = Shape::Volume(to_world * *matrix);
        if let Some(point) = volume.deepest(Vec3::Z) {
            candidates.push((point, part, group, volume));
        }
    }
    if let Some(setup) = setup {
        for (side, leg) in setup.legs.iter().enumerate() {
            let Some(matrix) = world.get(leg.joints[2]) else { continue };
            let ankle = to_world * *matrix;
            for point in footprint(ankle.w_axis.truncate(), orientation(ankle), leg.sole) {
                candidates.push((point, Part::Sole(side), 3 + side, Shape::Point(point)));
            }
        }
    }
    candidates.retain(|(point, _, _, _)| point.is_finite());
    let sole = floor.and_then(|floor| {
        candidates
            .iter()
            .filter(|(_, part, _, _)| matches!(part, Part::Sole(_)))
            .map(|(point, _, _, _)| point.z - floor)
            .reduce(f32::min)
    });
    let mut groups = [[None::<Shape>; GROUP_SHAPES]; GROUPS];
    for &(_, _, group, shape) in &candidates {
        if let Some(slot) = groups[group].iter_mut().find(|slot| slot.is_none()) {
            *slot = Some(shape);
        }
    }
    let (point, _, _, _) = candidates.into_iter().min_by(|a, b| a.0.z.total_cmp(&b.0.z))?;
    let stance = [0, 1].map(|side| {
        setup.is_some_and(|setup| {
            let [_, knee, ankle] = setup.legs[side].joints;
            let (Some(knee), Some(ankle)) = (world.get(knee), world.get(ankle)) else {
                return false;
            };
            let (knee, ankle) = (to_world * *knee, to_world * *ankle);
            (orientation(ankle) * -Vec3::Z).z < -SOLE_DOWN && knee.w_axis.z - ankle.w_axis.z > SHIN_RISE
        })
    });
    let hands = HANDS.map(|(name, _)| {
        let matrix = rig.names.get(name).and_then(|&j| world.get(j))?;
        Some(Shape::Volume(to_world * *matrix))
    });
    let hips = [0, 1].map(|side| {
        let hip = setup?.legs[side].joints[0];
        world.get(hip).map(|m| (to_world * *m).w_axis.truncate())
    });
    let spine = rig
        .names
        .get("mTorso")
        .and_then(|&j| world.get(j))
        .map(|m| (to_world * *m).w_axis.truncate());
    Some(Lowest {
        point,
        groups,
        stance,
        hands,
        hips,
        spine,
        sole,
    })
}

/// Demo fixtures (AURORA_DEMO_GROUND_SIT): model-space height of a pose's
/// lowest contact, as this solver measures it.
pub(crate) fn lowest_contact(rig: &Rig, base: &SkeletonBase, rotations: &[Quat]) -> Option<f32> {
    let world = rig.world_with(rotations, Vec3::ZERO, &base.local_pos, &base.scale);
    let setup = Setup::new(rig, base, None);
    lowest(rig, setup.as_ref(), &world, Mat4::IDENTITY, None).map(|lowest| lowest.point.z)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f32::consts::FRAC_PI_2;
    use std::sync::Arc;
    use uuid::Uuid;

    /// One pose as a held track.
    fn track_of(lowest: &Lowest) -> Track {
        let mut track = Track::new(Vec3::ZERO);
        track.add(lowest);
        track
    }

    struct Rest {
        gap: f32,
        planted: bool,
    }

    struct Fixture {
        rig: Arc<Rig>,
        base: SkeletonBase,
    }

    fn flat(z: f32) -> impl Fn(Vec3) -> Option<Surface> {
        move |p: Vec3| {
            Some(Surface {
                position: p.with_z(z),
                normal: Vec3::Z,
            })
        }
    }

    impl Fixture {
        fn new() -> Self {
            let rig = crate::scene::avatar::AvatarLibrary::load().rig.clone();
            let base = SkeletonBase {
                local_pos: rig.local_pos.clone(),
                scale: rig.scale.clone(),
            };
            Self { rig, base }
        }

        fn joint(&self, name: &str) -> usize {
            *self.rig.names.get(name).expect("joint")
        }

        /// Rest rotations with some joints bent about their local Y.
        fn pose(&self, bends: &[(&str, f32)]) -> Vec<Quat> {
            let mut rotations = self.rig.local_rot.clone();
            for &(name, angle) in bends {
                let j = self.joint(name);
                rotations[j] = Quat::from_rotation_y(angle) * rotations[j];
            }
            rotations
        }

        fn world(&self, rotations: &[Quat], pelvis: Vec3) -> Vec<Mat4> {
            self.rig.world_with(rotations, pelvis, &self.base.local_pos, &self.base.scale)
        }

        fn frame(&self, position: Vec3) -> Frame {
            Frame {
                to_world: Mat4::from_translation(position),
                contact: None,
                velocity_z: 0.0,
                sole_height: None,
                max_height: crate::settings::DEFAULT_GROUND_FEET_HEIGHT,
                standing_anchor: false,
            }
        }

        /// Run the solver on one held pose until it settles.
        #[allow(clippy::too_many_arguments)]
        fn settle(
            &self,
            sit: &mut SitHeight,
            world: &[Mat4],
            frame: Frame,
            signature: u64,
            feet_available: bool,
            max_height: f32,
            start: Instant,
            seconds: f32,
            ground: &dyn Fn(Vec3) -> Option<Surface>,
        ) -> Sit {
            let mut last = None;
            for step in 0..=(seconds * 60.0) as u32 {
                let at = start + Duration::from_secs_f32(step as f32 / 60.0);
                let input = Input {
                    world,
                    frame,
                    signature,
                    settled: true,
                    feet_available,
                    legs_available: [true; 2],
                    limbs: true,
                    server: false,
                    experimental: true,
                    reference_offset: Vec3::ZERO,
                    max_height,
                };
                last = sit.update(&self.rig, &self.base, Some(input), at, ground);
            }
            last.expect("sitting")
        }

        /// Lowest contact after the offset, against `ground`.
        fn rest(&self, world: &[Mat4], frame: Frame, offset: Vec3, ground: &dyn Fn(Vec3) -> Option<Surface>) -> Rest {
            let shifted: Vec<Mat4> = world.iter().map(|m| Mat4::from_translation(offset) * *m).collect();
            let setup = Setup::new(&self.rig, &self.base, frame.sole_height);
            let lowest = lowest(&self.rig, setup.as_ref(), &shifted, frame.to_world, None).expect("contact");
            let track = track_of(&lowest);
            let planes = group_planes(&track, 1.0, ground);
            let (gap, planted) = first_touch(&group_gaps(&track, &planes), &leg_lifts(&track, &planes), track.stance).expect("support");
            Rest { gap, planted }
        }
    }

    /// Legs straight forward: the seat and thighs carry the body.
    fn long_sit(f: &Fixture) -> Vec<Quat> {
        f.pose(&[("mHipLeft", -FRAC_PI_2), ("mHipRight", -FRAC_PI_2)])
    }

    /// Kneeling on the heels: shins flat behind, soles facing back.
    fn kneel(f: &Fixture) -> Vec<Quat> {
        f.pose(&[("mKneeLeft", FRAC_PI_2), ("mKneeRight", FRAC_PI_2)])
    }

    #[test]
    fn ground_sit_floating_and_sunk_seats_meet_the_ground_within_the_limit() {
        let f = Fixture::new();
        let now = Instant::now();
        let rotations = long_sit(&f);
        let world = f.world(&rotations, Vec3::ZERO);
        let frame = f.frame(Vec3::new(10.0, 20.0, 30.0));
        let base = f.rest(&world, frame, Vec3::ZERO, &flat(0.0));
        assert!(!base.planted);
        for error in [0.12, -0.08] {
            // The ground is `error` below (floating) or above (sunk) the seat.
            let ground = flat(base.gap - error);
            let mut sit = SitHeight::default();
            let result = f.settle(&mut sit, &world, frame, 1, true, 0.25, now, 2.0, &ground);
            assert!(!result.planted);
            let after = f.rest(&world, frame, result.pelvis, &ground);
            assert!(
                after.gap.abs() < 0.002,
                "error {error}: contact left {:.4} from the ground",
                after.gap
            );
        }
        // Floating beyond the limit: clamped.
        let ground = flat(base.gap - 0.4);
        let mut sit = SitHeight::default();
        let result = f.settle(&mut sit, &world, frame, 1, true, 0.25, now, 2.0, &ground);
        assert!((result.pelvis.z + 0.25).abs() < 0.002, "{:?}", result.pelvis);
        // Sunk beyond it: the seat's support is above its cast, as in the
        // scene query; whatever higher contacts see stays within the limit.
        let ground = flat(base.gap + 0.4);
        let mut sit = SitHeight::default();
        let result = f.settle(&mut sit, &world, frame, 1, true, 0.25, now, 2.0, &ground);
        assert!((0.0..=0.25 + 1e-4).contains(&result.pelvis.z), "{:?}", result.pelvis);
    }

    #[test]
    fn ground_sit_kneeling_stays_rigid_and_a_squat_goes_to_foot_placement() {
        let f = Fixture::new();
        let now = Instant::now();
        let frame = f.frame(Vec3::new(0.0, 0.0, 5.0));
        let kneeling = f.world(&kneel(&f), Vec3::ZERO);
        let ground = flat(f.rest(&kneeling, frame, Vec3::ZERO, &flat(0.0)).gap - 0.1);
        let mut sit = SitHeight::default();
        let result = f.settle(&mut sit, &kneeling, frame, 1, true, 0.25, now, 2.0, &ground);
        assert!(!result.planted, "shins on the ground are not a planted stance");
        assert!(f.rest(&kneeling, frame, result.pelvis, &ground).gap.abs() < 0.002);

        // The rest stance stands on its soles: foot placement owns it, and
        // soles already on the standing floor need no offset first.
        let standing = f.world(&f.rig.local_rot, Vec3::ZERO);
        let ground = flat(f.rest(&standing, frame, Vec3::ZERO, &flat(0.0)).gap - 0.1);
        let mut sit = SitHeight::default();
        let result = f.settle(&mut sit, &standing, frame, 1, true, 0.25, now, 2.0, &ground);
        assert!(result.planted);
        assert!(result.pelvis.length() < 1e-4, "{:?}", result.pelvis);
        // Baked 10 cm high: foot placement would keep that as authored
        // clearance, so the soles come to the standing floor first.
        let floating = f.world(&f.rig.local_rot, Vec3::Z * 0.1);
        let mut sit = SitHeight::default();
        let result = f.settle(&mut sit, &floating, frame, 1, true, 0.25, now, 2.0, &ground);
        assert!(result.planted);
        assert!((result.pelvis.z + 0.1).abs() < 0.002, "{:?}", result.pelvis);
        // Protected legs: the rigid offset takes the soles to the ground.
        let mut sit = SitHeight::default();
        let result = f.settle(&mut sit, &standing, frame, 1, false, 0.25, now, 2.0, &ground);
        assert!(!result.planted);
        assert!(f.rest(&standing, frame, result.pelvis, &ground).gap.abs() < 0.002);
    }

    #[test]
    fn ground_sit_solves_while_face_animations_keep_changing() {
        // Mesh heads restart short face one-shots several times a second;
        // only motions that move a contact may restart the solve.
        use crate::world::PlayingAnimation;
        use aurora_assets::anim::{JointMotion, PosKey, RotKey};
        let f = Fixture::new();
        let start = Instant::now();
        let clip = |priority: i32, joints: Vec<JointMotion>| aurora_assets::Animation {
            base_priority: priority,
            ease_in: 0.2,
            ease_out: 0.2,
            joints,
            ..crate::demo::idle_animation()
        };
        let rotation = |name: &str, angle: f32| JointMotion {
            joint_name: name.into(),
            priority: -1,
            rot_keys: vec![RotKey {
                time: 0.0,
                rotation: Quat::from_rotation_y(angle),
            }],
            pos_keys: Vec::new(),
        };
        let baked = Vec3::Z * -0.6;
        let mut sit_joints = vec![rotation("mHipLeft", -FRAC_PI_2), rotation("mHipRight", -FRAC_PI_2)];
        sit_joints.push(JointMotion {
            joint_name: "mPelvis".into(),
            priority: -1,
            rot_keys: Vec::new(),
            pos_keys: vec![PosKey {
                time: 0.0,
                position: baked,
            }],
        });
        let system = crate::ao::State::GroundSit.motion();
        let custom = Uuid::from_u128(0x51);
        let face = Uuid::from_u128(0x52);
        let clips = [
            (system, clip(0, Vec::new())),
            (custom, clip(4, sit_joints)),
            (face, clip(3, vec![rotation("mHead", 0.2)])),
        ];
        let bound: Vec<(Uuid, Arc<super::super::BoundAnim>)> = clips
            .iter()
            .map(|(id, anim)| (*id, Arc::new(super::super::BoundAnim::bind(anim.clone(), &f.rig))))
            .collect();
        let frame = f.frame(Vec3::new(0.0, 0.0, 5.0));
        let posed = f.world(&long_sit(&f), baked);
        let floor = f.rest(&posed, frame, Vec3::ZERO, &flat(0.0)).gap - 0.1;
        let mut controller = super::super::Controller {
            ground: Some(frame),
            aurora_feet: true,
            sit_height: Some(0.25),
            ..Default::default()
        };
        let mut output = vec![Mat4::IDENTITY.to_cols_array_2d(); f.rig.len()];
        for step in 0..180u32 {
            let at = start + Duration::from_secs_f32(step as f32 / 60.0);
            // The face clip comes and goes every three frames (50 ms).
            let playing: Vec<PlayingAnimation> = bound
                .iter()
                .filter(|(id, _)| *id != face || (step / 3) % 2 == 0)
                .map(|(id, _)| PlayingAnimation {
                    id: *id,
                    sequence: step as i32 / 3,
                    sequence_start: at,
                    continuous_start: start,
                })
                .collect();
            controller.sync(&playing, at, |id| bound.iter().find(|(b, _)| b == id).map(|(_, a)| a.clone()));
            controller.evaluate_on_ground(&f.rig, at, Some(&f.base), &mut output, flat(floor));
        }
        let height = controller.sit.height.expect("solved").value;
        assert!((height + 0.1).abs() < 0.005, "offset {height:.4}");
    }

    #[test]
    fn ground_sit_ignores_a_table_above_the_seat() {
        let f = Fixture::new();
        let now = Instant::now();
        let frame = f.frame(Vec3::new(0.0, 0.0, 5.0));
        let world = f.world(&long_sit(&f), Vec3::ZERO);
        let floor = f.rest(&world, frame, Vec3::ZERO, &flat(0.0)).gap - 0.05;
        // A table top 0.7 m over the floor, seen from any cast that starts
        // above it, like the 1 m foot query.
        let table = floor + 0.7;
        let ground = move |p: Vec3| {
            let start = p.z + crate::settings::MAX_GROUND_FEET_HEIGHT;
            Some(Surface {
                position: p.with_z(if start > table { table } else { floor }),
                normal: Vec3::Z,
            })
        };
        let mut sit = SitHeight::default();
        let result = f.settle(&mut sit, &world, frame, 1, true, 0.25, now, 2.0, &ground);
        assert!((result.pelvis.z + 0.05).abs() < 0.002, "{:?}", result.pelvis);
    }

    #[test]
    fn ground_sit_holds_its_solve_rests_on_the_deepest_frame_and_blends_changes() {
        let f = Fixture::new();
        let start = Instant::now();
        let frame = f.frame(Vec3::new(0.0, 0.0, 5.0));
        let low = f.world(&long_sit(&f), Vec3::ZERO);
        let high = f.world(&long_sit(&f), Vec3::Z * 0.03);
        let ground = flat(f.rest(&low, frame, Vec3::ZERO, &flat(0.0)).gap - 0.1);
        let mut sit = SitHeight::default();
        let input = |world, settled, signature| Input {
            world,
            frame,
            signature,
            settled,
            feet_available: true,
            legs_available: [true; 2],
            limbs: true,
            server: false,
            experimental: true,
            reference_offset: Vec3::ZERO,
            max_height: 0.25,
        };
        // Easing in: nothing is solved from mid-blend poses.
        for step in 0..60 {
            let at = start + Duration::from_secs_f32(step as f32 / 60.0);
            let result = sit
                .update(&f.rig, &f.base, Some(input(&low, false, 1)), at, &ground)
                .expect("sitting");
            assert!(result.pelvis.length() < 1e-6);
        }
        // A rocking loop: one solve; the body follows each phase down to the
        // ground against the held plane (pose math, no new query).
        let mut at = start + Duration::from_secs(1);
        for step in 0..180 {
            at = start + Duration::from_secs(1) + Duration::from_secs_f32(step as f32 / 60.0);
            let world = if step % 40 < 20 { &high } else { &low };
            sit.update(&f.rig, &f.base, Some(input(world, true, 1)), at, &ground);
        }
        assert_eq!(sit.solves, 1, "the rocking loop is solved once");
        for (world, expected) in [(&low, -0.1), (&high, -0.13)] {
            let mut result = None;
            for _ in 0..60 {
                at += Duration::from_secs_f32(1.0 / 60.0);
                result = sit.update(&f.rig, &f.base, Some(input(world, true, 1)), at, &ground);
            }
            let z = result.expect("sitting").pelvis.z;
            assert!((z - expected).abs() < 0.003, "this phase rests at {z:.4}, not {expected}");
        }
        assert_eq!(sit.solves, 1, "following the phases asks the scene nothing");
        let later = sit
            .update(
                &f.rig,
                &f.base,
                Some(input(&high, true, 1)),
                at + Duration::from_millis(16),
                &ground,
            )
            .expect("sitting");
        // A new animation re-solves and blends without a jump.
        let mut previous = later.pelvis.z;
        for step in 2..120 {
            let t = at + Duration::from_secs_f32(step as f32 / 60.0);
            let z = sit
                .update(&f.rig, &f.base, Some(input(&high, true, 2)), t, &ground)
                .expect("sitting")
                .pelvis
                .z;
            assert!((z - previous).abs() < 0.01, "jump of {}", z - previous);
            previous = z;
        }
        assert!((previous + 0.13).abs() < 0.003, "{previous}");
        // Standing up fades back to the source pose, then releases.
        let mut t = at + Duration::from_secs(3);
        let mut released = false;
        for _ in 0..120 {
            t += Duration::from_secs_f32(1.0 / 60.0);
            match sit.update(&f.rig, &f.base, None, t, &ground) {
                Some(result) => assert!(result.pelvis.z <= 0.0 && result.pelvis.z > -0.14),
                None => {
                    released = true;
                    break;
                }
            }
        }
        assert!(released);
    }

    #[test]
    fn ground_sit_sees_a_higher_contact_sinking_into_a_raised_support() {
        // Kneeling upright: the seat is about 0.4 m over the shins. A block
        // between the shins rises 0.1 m into the seat; a cast below the
        // shins alone would never reach its top.
        let f = Fixture::new();
        let now = Instant::now();
        let frame = f.frame(Vec3::new(0.0, 0.0, 5.0));
        let world = f.world(&kneel(&f), Vec3::ZERO);
        let butt = Shape::Volume(frame.to_world * world[f.joint("BUTT")])
            .deepest(Vec3::Z)
            .expect("seat");
        let floor = f.rest(&world, frame, Vec3::ZERO, &flat(0.0)).gap;
        assert!(butt.z - floor > 0.3, "seat {:.3} over the shins", butt.z - floor);
        let top = butt.z + 0.1;
        let ground = move |p: Vec3| {
            let start = p.z + crate::settings::MAX_GROUND_FEET_HEIGHT;
            let block = (p.x - butt.x).abs() < 0.04 && p.y.abs() < 0.03 && start > top;
            Some(Surface {
                position: p.with_z(if block { top } else { floor }),
                normal: Vec3::Z,
            })
        };
        let mut sit = SitHeight::default();
        let result = f.settle(&mut sit, &world, frame, 1, true, 0.25, now, 2.0, &ground);
        assert!((result.pelvis.z - 0.1).abs() < 0.002, "{:?}", result.pelvis);
    }

    #[test]
    fn ground_sit_rests_on_the_ledge_not_the_ground_below_a_dangling_leg() {
        // Sitting on the edge of a rock, the left shin hanging down over it:
        // that foot is the lowest point, over ground 0.1 m below it, while
        // the seat floats 0.05 m over the ledge. The body comes down until
        // its first contact, the seat, touches; the lower ground under the
        // dangling foot never pulls the seat into the rock.
        let f = Fixture::new();
        let now = Instant::now();
        let frame = f.frame(Vec3::new(0.0, 0.0, 5.0));
        let rotations = f.pose(&[("mHipLeft", -FRAC_PI_2), ("mHipRight", -FRAC_PI_2), ("mKneeLeft", FRAC_PI_2)]);
        let world = f.world(&rotations, Vec3::ZERO);
        let setup = Setup::new(&f.rig, &f.base, frame.sole_height);
        let posed = lowest(&f.rig, setup.as_ref(), &world, frame.to_world, None).expect("contact");
        let butt = Shape::Volume(frame.to_world * world[f.joint("BUTT")])
            .deepest(Vec3::Z)
            .expect("seat");
        let edge = (frame.to_world * world[f.joint("mKneeLeft")]).w_axis.x - 0.05;
        assert!(posed.point.x > edge, "the hanging foot is the lowest point: {:?}", posed.point);
        assert!(butt.z - posed.point.z > 0.3, "it hangs well below the seat");
        let ledge = butt.z - 0.05;
        let below = posed.point.z - 0.1;
        let ground = move |p: Vec3| {
            Some(Surface {
                position: p.with_z(if p.x < edge { ledge } else { below }),
                normal: Vec3::Z,
            })
        };
        let result = f.settle(&mut SitHeight::default(), &world, frame, 1, true, 0.25, now, 2.0, &ground);
        assert!((result.pelvis.z + 0.05).abs() < 0.002, "{:?}", result.pelvis);
    }

    /// The pose after the sit's offset and leg fit.
    fn fitted(f: &Fixture, rotations: &[Quat], sit: &Sit) -> Vec<Mat4> {
        let mut rotations = rotations.to_vec();
        for (joint, swing) in sit.fitted() {
            rotations[joint] = swing * rotations[joint];
        }
        f.world(&rotations, sit.pelvis)
    }

    /// Each leg's first contact (knee or foot) over its own support.
    fn leg_gaps(f: &Fixture, world: &[Mat4], frame: Frame, ground: &dyn Fn(Vec3) -> Option<Surface>) -> [f32; 2] {
        let setup = Setup::new(&f.rig, &f.base, frame.sole_height);
        let lowest = lowest(&f.rig, setup.as_ref(), world, frame.to_world, None).expect("contact");
        let track = track_of(&lowest);
        let gaps = group_gaps(&track, &group_planes(&track, 1.0, ground));
        [0, 1].map(|side| {
            [1 + side, 3 + side]
                .into_iter()
                .filter_map(|group| gaps[group])
                .fold(f32::MAX, f32::min)
        })
    }

    #[test]
    fn ground_sit_brings_the_downhill_knee_down_on_a_side_slope() {
        // Kneeling across a slope: the ground falls toward the avatar's
        // right. The uphill knee sets the height; the downhill leg swings at
        // the hip until its knee or foot meets its own ground, nothing sinks.
        let f = Fixture::new();
        let now = Instant::now();
        let frame = f.frame(Vec3::new(0.0, 0.0, 5.0));
        let rotations = kneel(&f);
        let world = f.world(&rotations, Vec3::ZERO);
        let floor = f.rest(&world, frame, Vec3::ZERO, &flat(0.0)).gap;
        let slope = |p: Vec3| {
            Some(Surface {
                position: p.with_z(floor - 0.05 + 0.3 * p.y),
                normal: Vec3::new(0.0, -0.3, 1.0).normalize(),
            })
        };
        let before = leg_gaps(&f, &world, frame, &slope);
        let mut sit = SitHeight::default();
        let result = f.settle(&mut sit, &world, frame, 1, true, 0.25, now, 3.0, &slope);
        assert!(!result.planted);
        // Held: later frames of the same pose give the same fit, no jitter.
        let later = f.settle(&mut sit, &world, frame, 1, true, 0.25, now + Duration::from_secs(3), 0.5, &slope);
        for (a, b) in result.hips.iter().zip(&later.hips) {
            assert_eq!(a.map(|h| h.0), b.map(|h| h.0));
            if let (Some((_, a)), Some((_, b))) = (a, b) {
                assert!(a.angle_between(*b) < 1e-4, "{a:?} → {b:?}");
            }
        }
        let left = f.joint("mHipLeft");
        let right = f.joint("mHipRight");
        assert!(result.hips[0].is_none_or(|(hip, _)| hip == left));
        let (hip, _) = result.hips[1].expect("the downhill (right) leg is fitted");
        assert_eq!(hip, right);
        let after = leg_gaps(&f, &fitted(&f, &rotations, &result), frame, &slope);
        let unfitted = leg_gaps(&f, &f.world(&rotations, result.pelvis), frame, &slope);
        assert!(
            unfitted[1] > 0.02,
            "the right leg floated {:.4} before fitting ({before:?})",
            unfitted[1]
        );
        for (side, gap) in after.into_iter().enumerate() {
            assert!(gap.abs() < 0.003, "leg {side} left {gap:.4} from its ground: {after:?}");
        }
        assert!(f.rest(&fitted(&f, &rotations, &result), frame, Vec3::ZERO, &slope).gap > -0.003);
    }

    #[test]
    fn ground_sit_leaves_a_leg_hanging_off_a_ledge_and_flat_sits_alone() {
        let f = Fixture::new();
        let now = Instant::now();
        let frame = f.frame(Vec3::new(0.0, 0.0, 5.0));
        // Flat ground: both legs as posed.
        let rotations = kneel(&f);
        let world = f.world(&rotations, Vec3::ZERO);
        let floor = f.rest(&world, frame, Vec3::ZERO, &flat(0.0)).gap - 0.05;
        let result = f.settle(&mut SitHeight::default(), &world, frame, 1, true, 0.25, now, 3.0, &flat(floor));
        assert!(result.hips.iter().all(Option::is_none), "{:?}", result.hips);
        // The ground under the right leg drops 0.5 m, past the limit: a
        // ledge, the leg hangs as posed.
        let ledge = move |p: Vec3| {
            Some(Surface {
                position: p.with_z(if p.y < -0.02 { floor - 0.5 } else { floor }),
                normal: Vec3::Z,
            })
        };
        let result = f.settle(&mut SitHeight::default(), &world, frame, 1, true, 0.25, now, 3.0, &ledge);
        assert!(result.hips[1].is_none(), "{:?}", result.hips);
        // A protected leg is never refitted.
        let slope = |p: Vec3| {
            Some(Surface {
                position: p.with_z(floor + 0.3 * p.y),
                normal: Vec3::Z,
            })
        };
        let mut sit = SitHeight::default();
        let mut last = None;
        for step in 0..180u32 {
            let at = now + Duration::from_secs_f32(step as f32 / 60.0);
            let input = Input {
                world: &world,
                frame,
                signature: 1,
                settled: true,
                feet_available: false,
                legs_available: [true, false],
                limbs: true,
                server: false,
                experimental: true,
                reference_offset: Vec3::ZERO,
                max_height: 0.25,
            };
            last = sit.update(&f.rig, &f.base, Some(input), at, &slope);
        }
        assert!(last.expect("sitting").hips[1].is_none());
    }

    #[test]
    fn ground_sit_sends_its_height_to_the_hover_and_settles_once_it_applies() {
        // Our automatic ground hover: no local body offset; the solve's
        // change goes to the hover, which moves the avatar (its frame); the
        // next solve, from there, asks for nothing more.
        let f = Fixture::new();
        let now = Instant::now();
        let rotations = long_sit(&f);
        let world = f.world(&rotations, Vec3::ZERO);
        let frame = f.frame(Vec3::new(0.0, 0.0, 5.0));
        let ground = flat(f.rest(&world, frame, Vec3::ZERO, &flat(0.0)).gap - 0.12);
        let run = |sit: &mut SitHeight, frame: Frame, start: Instant, limbs: bool| {
            let mut last = None;
            for step in 0..=60u32 {
                let input = Input {
                    world: &world,
                    frame,
                    signature: 1,
                    settled: true,
                    feet_available: true,
                    legs_available: [true; 2],
                    limbs,
                    server: true,
                    experimental: true,
                    reference_offset: Vec3::ZERO,
                    max_height: 0.25,
                };
                let at = start + Duration::from_secs_f32(step as f32 / 60.0);
                last = sit.update(&f.rig, &f.base, Some(input), at, &ground);
            }
            last.expect("sitting")
        };
        let mut sit = SitHeight::default();
        let result = run(&mut sit, frame, now, false);
        assert!(result.pelvis.length() < 1e-6, "no local offset: {:?}", result.pelvis);
        let (first, change) = sit.solution().expect("solved");
        assert!((change + 0.12).abs() < 0.002, "{change}");
        // the hover moved the avatar down by the change: a new solve (the
        // root moved more than the re-solve distance) asks for nothing, and
        // drawing the limbs, nothing is left to lower locally either
        let moved = f.frame(Vec3::new(0.0, 0.0, 5.0 + change));
        let result = run(&mut sit, moved, now + Duration::from_secs(2), true);
        let (second, change) = sit.solution().expect("solved again");
        assert!(second > first);
        assert!(change.abs() < 0.002, "{change}");
        assert!(result.pelvis.length() < 0.003, "nothing drops twice: {:?}", result.pelvis);
    }

    #[test]
    fn ground_sit_hover_does_not_add_up_a_planted_sit_over_re_solves() {
        // A sit on its soles, baked 0.1 m high, over ground 0.06 m below the
        // soles: what goes to the hover is measured against the ground, so
        // once applied, the next solves ask for nothing (the soles-to-floor
        // change, from the pose alone, would sink the avatar a step each
        // time).
        let f = Fixture::new();
        let now = Instant::now();
        let world = f.world(&f.rig.local_rot, Vec3::Z * 0.1);
        let mut frame = f.frame(Vec3::new(0.0, 0.0, 5.0));
        let ground = flat(f.rest(&world, frame, Vec3::ZERO, &flat(0.0)).gap - 0.06);
        let mut sit = SitHeight::default();
        let mut total = 0.0;
        for round in 0..4u32 {
            for step in 0..=60u32 {
                let input = Input {
                    world: &world,
                    frame,
                    signature: 1 + u64::from(round),
                    settled: true,
                    feet_available: true,
                    legs_available: [true; 2],
                    limbs: true,
                    server: true,
                    experimental: true,
                    reference_offset: Vec3::ZERO,
                    max_height: 0.25,
                };
                let at = now + Duration::from_secs(u64::from(round) * 2) + Duration::from_secs_f32(step as f32 / 60.0);
                sit.update(&f.rig, &f.base, Some(input), at, &ground);
            }
            let (_, change) = sit.solution().expect("solved");
            total += change;
            // the hover moves the avatar
            frame = f.frame(Vec3::new(0.0, 0.0, 5.0 + total));
        }
        assert!((total + 0.06).abs() < 0.003, "the hover settled at {total:.4}, not on the ground");
    }

    /// Leaning back on both hands: legs out, the torso tilted back, arms
    /// down (vertical in the world), elbows bent.
    fn lean(f: &Fixture) -> Vec<Quat> {
        const BACK: f32 = 0.6;
        let mut rotations = long_sit(f);
        let torso = f.joint("mTorso");
        rotations[torso] = Quat::from_rotation_y(-BACK) * rotations[torso];
        for (name, angle) in [("mShoulderLeft", -FRAC_PI_2), ("mShoulderRight", FRAC_PI_2)] {
            let j = f.joint(name);
            rotations[j] = Quat::from_rotation_y(BACK) * Quat::from_rotation_x(angle) * rotations[j];
        }
        // flexed forward, as an elbow bends
        for (name, angle) in [("mElbowLeft", -0.8), ("mElbowRight", 0.8)] {
            let j = f.joint(name);
            rotations[j] = Quat::from_rotation_z(angle) * rotations[j];
        }
        rotations
    }

    /// Each hand's deepest point over the ground under it.
    fn hand_gaps(f: &Fixture, world: &[Mat4], frame: Frame, ground: &dyn Fn(Vec3) -> Option<Surface>) -> [f32; 2] {
        [0, 1].map(|side| {
            let hand = Shape::Volume(frame.to_world * world[f.joint(HANDS[side].0)]);
            let point = hand.deepest(Vec3::Z).expect("hand");
            point.z - ground(point).expect("ground").position.z
        })
    }

    /// Whether an arm's elbow bends the way an elbow does (the forearm
    /// toward the front of the upper arm), about its own hinge.
    fn elbow_flexes_forward(f: &Fixture, world: &[Mat4], arm: &[&str; 3], side: usize) -> bool {
        let [s, e, w] = arm.map(|name| world[f.joint(name)]);
        let at = |m: Mat4| m.w_axis.truncate();
        let flex = if side == 0 { -Vec3::Z } else { Vec3::Z };
        (at(e) - at(s)).cross(at(w) - at(e)).dot(orientation(e) * flex) > 0.0
    }

    #[test]
    fn ground_sit_never_bends_an_elbow_backwards_to_reach() {
        // An animation holds the arms slightly over-straight (as many do)
        // with the hands over a rise: reaching up bends each elbow, and it
        // must bend forward, not the way the source arm leans.
        let f = Fixture::new();
        let now = Instant::now();
        let frame = f.frame(Vec3::new(0.0, 0.0, 5.0));
        let mut rotations = lean(&f);
        for (name, angle) in [("mElbowLeft", 0.85), ("mElbowRight", -0.85)] {
            // undo the lean's forward flexion and go 3° past straight
            let j = f.joint(name);
            rotations[j] = Quat::from_rotation_z(angle) * rotations[j];
        }
        let world = f.world(&rotations, Vec3::ZERO);
        for (side, (_, arm)) in HANDS.iter().enumerate() {
            assert!(!elbow_flexes_forward(&f, &world, arm, side), "the source arm is over-straight");
        }
        let floor = f.rest(&world, frame, Vec3::ZERO, &flat(0.0)).gap;
        let hands = hand_gaps(&f, &world, frame, &flat(0.0));
        let ground = move |p: Vec3| {
            let z = if p.y.abs() > 0.15 { hands[0].min(hands[1]) + 0.05 } else { floor };
            Some(Surface {
                position: p.with_z(z),
                normal: Vec3::Z,
            })
        };
        let result = f.settle(&mut SitHeight::default(), &world, frame, 1, true, 0.25, now, 3.0, &ground);
        assert_eq!(result.arms.iter().flatten().count(), 6, "{:?}", result.arms);
        let fitted = fitted(&f, &rotations, &result);
        for (side, (_, arm)) in HANDS.iter().enumerate() {
            assert!(elbow_flexes_forward(&f, &fitted, arm, side), "elbow {side} bent backwards");
        }
        for (side, gap) in hand_gaps(&f, &fitted, frame, &ground).into_iter().enumerate() {
            assert!(gap.abs() < 0.003, "hand {side} left {gap:.4} from its ground");
        }
    }

    #[test]
    fn ground_sit_brings_resting_hands_to_their_ground_without_lifting_the_body() {
        // Leaning back on both hands: a dip leaves the left hand 2.5 cm
        // over its ground, a rise sinks the right 3 cm into its own. Each
        // arm bends so its hand meets its ground, down and up, within the
        // arm's reach; the seat stays where it is.
        let f = Fixture::new();
        let now = Instant::now();
        let frame = f.frame(Vec3::new(0.0, 0.0, 5.0));
        let rotations = lean(&f);
        let world = f.world(&rotations, Vec3::ZERO);
        let floor = f.rest(&world, frame, Vec3::ZERO, &flat(0.0)).gap;
        let hands = hand_gaps(&f, &world, frame, &flat(0.0));
        assert!(
            hands.iter().all(|z| *z - floor <= HAND_REST && *z > floor),
            "the hands rest near the ground: {hands:?} over {floor}"
        );
        let ground = move |p: Vec3| {
            let z = if p.y > 0.15 {
                hands[0] - 0.025
            } else if p.y < -0.15 {
                hands[1] + 0.03
            } else {
                floor
            };
            Some(Surface {
                position: p.with_z(z),
                normal: Vec3::Z,
            })
        };
        let result = f.settle(&mut SitHeight::default(), &world, frame, 1, true, 0.25, now, 3.0, &ground);
        assert!(result.pelvis.length() < 0.002, "hands never move the body: {:?}", result.pelvis);
        assert_eq!(result.arms.iter().flatten().count(), 6, "{:?}", result.arms);
        let fitted = fitted(&f, &rotations, &result);
        let after = hand_gaps(&f, &fitted, frame, &ground);
        for (side, gap) in after.into_iter().enumerate() {
            assert!(gap.abs() < 0.003, "hand {side} left {gap:.4} from its ground: {after:?}");
        }
        // the elbows still bend forward, as elbows do
        for (side, (_, arm)) in HANDS.iter().enumerate() {
            assert!(elbow_flexes_forward(&f, &fitted, arm, side), "elbow {side} bent backwards");
        }
        // the hand keeps its orientation
        for (side, (_, arm)) in HANDS.iter().enumerate() {
            let wrist = f.joint(arm[2]);
            let (a, b) = (orientation(world[wrist]), orientation(fitted[wrist]));
            assert!(a.angle_between(b) < 1e-3, "wrist {side} turned {}", a.angle_between(b));
        }
    }

    #[test]
    fn ground_sit_leaves_hands_in_the_air_as_posed() {
        // Arms out (the rest pose's): no hand near the ground, no arm fit,
        // and no extra scene query.
        let f = Fixture::new();
        let now = Instant::now();
        let frame = f.frame(Vec3::new(0.0, 0.0, 5.0));
        let world = f.world(&long_sit(&f), Vec3::ZERO);
        let floor = f.rest(&world, frame, Vec3::ZERO, &flat(0.0)).gap - 0.05;
        let result = f.settle(&mut SitHeight::default(), &world, frame, 1, true, 0.25, now, 3.0, &flat(floor));
        assert!(result.arms.iter().all(Option::is_none), "{:?}", result.arms);
    }

    /// Lying on the back: the body horizontal, head toward -X, legs out.
    fn lying(f: &Fixture) -> Vec<Quat> {
        let mut rotations = f.rig.local_rot.clone();
        let pelvis = f.joint("mPelvis");
        rotations[pelvis] = Quat::from_rotation_y(-FRAC_PI_2) * rotations[pelvis];
        rotations
    }

    /// A group's height over the ground under it, in a pose.
    fn group_gap(f: &Fixture, world: &[Mat4], frame: Frame, group: usize, ground: &dyn Fn(Vec3) -> Option<Surface>) -> f32 {
        let shapes = group_shapes(&f.rig, world, frame.to_world, group);
        let contact = group_contact(&shapes, Vec3::Z).expect("contact");
        plane_gap(&shapes, ground(contact).expect("ground")).expect("gap")
    }

    #[test]
    fn ground_sit_bends_a_lying_torso_down_to_a_dip_and_keeps_the_hips() {
        // Lying on the back, the ground dips 5 cm from the lower back on:
        // the lower back bends the chest down until the chest or the head
        // touches, the neck brings the head to it, nothing sinks, the hips
        // and legs stay as they are.
        let f = Fixture::new();
        let now = Instant::now();
        let frame = f.frame(Vec3::new(0.0, 0.0, 5.0));
        let rotations = lying(&f);
        let world = f.world(&rotations, Vec3::ZERO);
        let floor = f.rest(&world, frame, Vec3::ZERO, &flat(0.0)).gap;
        let edge = (frame.to_world * world[f.joint("mTorso")]).w_axis.x - 0.05;
        let ground = move |p: Vec3| {
            Some(Surface {
                position: p.with_z(if p.x < edge { floor - 0.05 } else { floor }),
                normal: Vec3::Z,
            })
        };
        assert!(group_gap(&f, &world, frame, CHEST, &ground) > 0.04, "the chest floats over the dip");
        let result = f.settle(&mut SitHeight::default(), &world, frame, 1, true, 0.25, now, 3.0, &ground);
        assert!(result.pelvis.length() < 0.002, "the hips stay: {:?}", result.pelvis);
        assert!(result.spine[0].is_some(), "{:?}", result.spine);
        let fitted = fitted(&f, &rotations, &result);
        let [chest, head] = [CHEST, HEAD].map(|group| group_gap(&f, &fitted, frame, group, &ground));
        assert!(head.abs() < 0.003, "the head left {head:.4} from its ground");
        assert!(chest > -0.003, "the chest sank {chest:.4}");
        let before = group_gap(&f, &world, frame, CHEST, &ground);
        assert!(chest < before - 0.03, "the chest came down: {before:.4} → {chest:.4}");
        assert!(f.rest(&fitted, frame, Vec3::ZERO, &ground).gap > -0.003, "nothing sinks");
        // the hips stay put; only the lower back and the neck bend
        let pelvis = f.joint("mPelvis");
        assert!(world[pelvis].abs_diff_eq(fitted[pelvis], 1e-5), "the pelvis moved");
        let bent: Vec<usize> = result.spine.iter().flatten().map(|(j, _)| *j).collect();
        assert!(bent.iter().all(|j| [f.joint("mTorso"), f.joint("mNeck")].contains(j)), "{bent:?}");
    }

    #[test]
    fn ground_sit_learns_a_loop_that_lies_down_and_lets_go_sitting_up() {
        // One animation that sits for a second, lies down for a second, and
        // again, over a dip under the lying chest. The first solve sees only
        // the sit; lying down is new (the torso comes to the ground): one
        // more solve, the spine bends while lying and lets go sitting up,
        // and the next cycles solve nothing more.
        let f = Fixture::new();
        let now = Instant::now();
        let frame = f.frame(Vec3::new(0.0, 0.0, 5.0));
        let sit_rotations = long_sit(&f);
        let lie_rotations = lying(&f);
        let sit_low = lowest_contact(&f.rig, &f.base, &sit_rotations).expect("sit");
        let lie_low = lowest_contact(&f.rig, &f.base, &lie_rotations).expect("lie");
        // both phases authored on the same floor
        let lie_offset = Vec3::Z * (sit_low - lie_low);
        let sit = f.world(&sit_rotations, Vec3::ZERO);
        let lie = f.world(&lie_rotations, lie_offset);
        let floor = frame.to_world.w_axis.z + sit_low;
        let edge = (frame.to_world * lie[f.joint("mTorso")]).w_axis.x - 0.05;
        let ground = move |p: Vec3| {
            Some(Surface {
                position: p.with_z(if p.x < edge { floor - 0.05 } else { floor }),
                normal: Vec3::Z,
            })
        };
        let mut sit_height = SitHeight::default();
        let mut solves_after = Vec::new();
        let mut spine = Vec::new();
        for step in 0..(4 * 60u32) {
            let lying_now = (step / 60) % 2 == 1;
            let world = if lying_now { &lie } else { &sit };
            let input = Input {
                world,
                frame,
                signature: 1,
                settled: true,
                feet_available: true,
                legs_available: [true; 2],
                limbs: true,
                server: false,
                experimental: true,
                reference_offset: Vec3::ZERO,
                max_height: 0.25,
            };
            let at = now + Duration::from_secs_f32(step as f32 / 60.0);
            let result = sit_height.update(&f.rig, &f.base, Some(input), at, &ground).expect("sitting");
            // the end of each phase
            if step % 60 == 59 {
                solves_after.push(sit_height.solves);
                spine.push((lying_now, result.spine.iter().any(Option::is_some), result));
            }
        }
        assert_eq!(solves_after[0], 1, "the sit's own solve");
        assert_eq!(solves_after[1], 2, "lying down is new: one more solve");
        assert_eq!(solves_after[3], 2, "the next lying phase solves nothing more");
        for (lying_now, bent, _) in &spine {
            assert_eq!(
                lying_now,
                bent,
                "the spine bends lying and lets go sitting: {:?}",
                spine.iter().map(|s| (s.0, s.1)).collect::<Vec<_>>()
            );
        }
        // lying the second time: the head is on the ground of the dip
        let (_, _, result) = spine[3];
        let fitted = fitted(
            &f,
            &lie_rotations,
            &Sit {
                pelvis: result.pelvis + lie_offset,
                ..result
            },
        );
        let head = group_gap(&f, &fitted, frame, HEAD, &ground);
        assert!(head.abs() < 0.005, "the head left {head:.4} from its ground");
    }

    /// A long sit on a slope rising (`rise` > 0) or falling toward the feet.
    fn facing_slope(f: &Fixture, rise: f32) -> (Vec<Quat>, Vec<Mat4>, Frame, impl Fn(Vec3) -> Option<Surface>) {
        let frame = f.frame(Vec3::new(0.0, 0.0, 5.0));
        let rotations = long_sit(f);
        let world = f.world(&rotations, Vec3::ZERO);
        let seat = Shape::Volume(frame.to_world * world[f.joint("BUTT")])
            .deepest(Vec3::Z)
            .expect("seat");
        let normal = Vec3::new(-rise, 0.0, 1.0).normalize();
        let ground = move |p: Vec3| {
            Some(Surface {
                position: p.with_z(seat.z + rise * (p.x - seat.x)),
                normal,
            })
        };
        (rotations, world, frame, ground)
    }

    #[test]
    fn ground_sit_facing_uphill_keeps_the_seat_down_and_lifts_the_legs_out() {
        // Legs out up a 19° slope: the seat stays on the ground, each leg
        // swings up at the hip out of the slope instead of lifting the body.
        let f = Fixture::new();
        let (rotations, world, frame, ground) = facing_slope(&f, 0.35);
        let before = leg_gaps(&f, &world, frame, &ground);
        assert!(before.iter().all(|gap| *gap < -0.1), "the legs sink in the slope: {before:?}");
        let result = f.settle(
            &mut SitHeight::default(),
            &world,
            frame,
            1,
            true,
            0.25,
            Instant::now(),
            3.0,
            &ground,
        );
        // the seat rests on the slope (its uphill edge), not lifted by the legs
        assert!(result.pelvis.z < 0.02, "the seat stays down: {:?}", result.pelvis);
        let fitted_pose = fitted(&f, &rotations, &result);
        let seat = group_gap(&f, &fitted_pose, frame, 0, &ground);
        assert!(seat.abs() < 0.005, "the seat left {seat:.4} from the slope");
        assert!(result.hips.iter().all(Option::is_some), "{:?}", result.hips);
        let after = leg_gaps(&f, &fitted_pose, frame, &ground);
        for (side, gap) in after.into_iter().enumerate() {
            assert!((-0.005..0.03).contains(&gap), "leg {side} left {gap:.4} from the slope: {after:?}");
        }
    }

    #[test]
    fn ground_sit_facing_downhill_follows_a_slope_past_the_limit() {
        // Legs out down the same slope: 30 cm under the feet, past the 25 cm
        // limit, but the same slope as under the seat, not a ledge; the legs
        // swing down to it.
        let f = Fixture::new();
        let (rotations, world, frame, ground) = facing_slope(&f, -0.35);
        let result = f.settle(
            &mut SitHeight::default(),
            &world,
            frame,
            1,
            true,
            0.25,
            Instant::now(),
            3.0,
            &ground,
        );
        assert!(result.hips.iter().all(Option::is_some), "{:?}", result.hips);
        let after = leg_gaps(&f, &fitted(&f, &rotations, &result), frame, &ground);
        for (side, gap) in after.into_iter().enumerate() {
            assert!(gap.abs() < 0.01, "leg {side} left {gap:.4} from the slope: {after:?}");
        }
    }

    #[test]
    fn ground_sit_takes_a_pose_easing_down_at_most_once_a_second() {
        // A pose easing 1 cm lower every 50 ms for two seconds: something new
        // every few frames, solved at most once a second.
        let f = Fixture::new();
        let now = Instant::now();
        let frame = f.frame(Vec3::new(0.0, 0.0, 5.0));
        let ground = flat(f.rest(&f.world(&long_sit(&f), Vec3::ZERO), frame, Vec3::ZERO, &flat(0.0)).gap - 0.3);
        let mut sit = SitHeight::default();
        for step in 0..(3 * 60u32) {
            let sink = Vec3::Z * -0.01 * (step / 3).min(40) as f32;
            let world = f.world(&long_sit(&f), sink);
            let input = Input {
                world: &world,
                frame,
                signature: 1,
                settled: true,
                feet_available: true,
                legs_available: [true; 2],
                limbs: true,
                server: false,
                experimental: true,
                reference_offset: Vec3::ZERO,
                max_height: 0.25,
            };
            sit.update(
                &f.rig,
                &f.base,
                Some(input),
                now + Duration::from_secs_f32(step as f32 / 60.0),
                &ground,
            );
        }
        assert!((2..=4).contains(&sit.solves), "{} solves in 3 s", sit.solves);
    }

    #[test]
    fn ground_sit_rests_each_phase_of_a_loop_on_the_ground() {
        // One animation that sits, then lies 25 cm lower than its seat (as
        // the human's sit-and-lie loop did): one height for the loop left
        // the sit floating on the lying head. Each phase now rests on its
        // own first contact, against the planes cast once.
        let f = Fixture::new();
        let now = Instant::now();
        let frame = f.frame(Vec3::new(0.0, 0.0, 5.0));
        let sit_rotations = long_sit(&f);
        let lie_rotations = lying(&f);
        let sit_low = lowest_contact(&f.rig, &f.base, &sit_rotations).expect("sit");
        let lie_low = lowest_contact(&f.rig, &f.base, &lie_rotations).expect("lie");
        let lie_offset = Vec3::Z * (sit_low - lie_low - 0.25);
        let sit = f.world(&sit_rotations, Vec3::ZERO);
        let lie = f.world(&lie_rotations, lie_offset);
        let floor = frame.to_world.w_axis.z + sit_low - 0.1;
        let ground = flat(floor);
        let mut sit_height = SitHeight::default();
        let mut ends = Vec::new();
        for step in 0..(6 * 60u32) {
            let lying_now = (step / 90) % 2 == 1;
            let input = Input {
                world: if lying_now { &lie } else { &sit },
                frame,
                signature: 1,
                settled: true,
                feet_available: true,
                legs_available: [true; 2],
                limbs: true,
                server: false,
                experimental: true,
                reference_offset: Vec3::ZERO,
                max_height: 0.25,
            };
            let at = now + Duration::from_secs_f32(step as f32 / 60.0);
            let result = sit_height.update(&f.rig, &f.base, Some(input), at, &ground).expect("sitting");
            if step % 90 == 89 && step >= 180 {
                ends.push((lying_now, result));
            }
        }
        assert!(sit_height.solves <= 3, "{} solves", sit_height.solves);
        for (lying_now, result) in ends {
            let (rotations, offset) = if lying_now {
                (&lie_rotations, lie_offset)
            } else {
                (&sit_rotations, Vec3::ZERO)
            };
            let pose = fitted(
                &f,
                rotations,
                &Sit {
                    pelvis: result.pelvis + offset,
                    ..result
                },
            );
            let rest = f.rest(&pose, frame, Vec3::ZERO, &ground).gap;
            assert!(
                rest.abs() < 0.005,
                "lying {lying_now}: the first contact left {rest:.4} from the ground"
            );
            if !lying_now {
                let seat = group_gap(&f, &pose, frame, 0, &ground);
                assert!(seat.abs() < 0.005, "the sit floats {seat:.4} on the seat");
            }
        }
    }

    #[test]
    fn ground_sit_does_not_swing_a_raised_knee_up_for_its_thigh_by_the_hip() {
        // A safeguard: with the body held down (its limit, as a hover pinned
        // at it), the thigh's bottom right by the hip is in the ground; a
        // hip swing cannot lift it, so it must not steer one (nor swing the
        // raised leg up to its limit).
        let f = Fixture::new();
        let now = Instant::now();
        let frame = f.frame(Vec3::new(0.0, 0.0, 5.0));
        let rotations = f.pose(&[("mHipLeft", -FRAC_PI_2 - 0.6), ("mKneeLeft", 1.4), ("mHipRight", -FRAC_PI_2)]);
        let world = f.world(&rotations, Vec3::ZERO);
        let thigh = Shape::Volume(frame.to_world * world[f.joint("L_UPPER_LEG")])
            .deepest(Vec3::Z)
            .expect("thigh");
        // the body cannot rise enough (the limit, as a hover pinned at it)
        let ground = flat(thigh.z + 0.05);
        let result = f.settle(&mut SitHeight::default(), &world, frame, 1, true, 0.02, now, 3.0, &ground);
        let swing = result.hips[0].map_or(0.0, |(_, q)| q.to_axis_angle().1);
        assert!(swing < 0.05, "the raised leg swung {swing:.3} rad");
        let fitted = fitted(&f, &rotations, &result);
        let foot = group_gap(&f, &fitted, frame, 3, &ground);
        assert!(foot < 0.0, "the foot is up {foot:.4}");
    }

    #[test]
    fn ground_sit_brings_a_raised_knees_foot_down_a_steep_slope() {
        // The left knee up, its foot planted at the seat's level, on ground
        // falling away at 31° past the seat: more than the hip swing (29°)
        // follows. The knee straightens to bring the foot the rest of the
        // way; the knee stays up and does not sink.
        let f = Fixture::new();
        let now = Instant::now();
        let frame = f.frame(Vec3::new(0.0, 0.0, 5.0));
        let rotations = f.pose(&[("mHipLeft", -FRAC_PI_2 - 0.6), ("mKneeLeft", 1.4), ("mHipRight", -FRAC_PI_2)]);
        let world = f.world(&rotations, Vec3::ZERO);
        let floor = f.rest(&world, frame, Vec3::ZERO, &flat(0.0)).gap;
        let seat = Shape::Volume(frame.to_world * world[f.joint("BUTT")])
            .deepest(Vec3::Z)
            .expect("seat");
        let foot = Shape::Volume(frame.to_world * world[f.joint("L_FOOT")])
            .deepest(Vec3::Z)
            .expect("foot");
        let knee = (frame.to_world * world[f.joint("mKneeLeft")]).w_axis.truncate();
        assert!(knee.z > foot.z + 0.2, "the knee is up");
        let edge = seat.x + 0.05;
        let normal = Vec3::new(0.6, 0.0, 1.0).normalize();
        let ground = move |p: Vec3| {
            let down = p.x > edge;
            Some(Surface {
                position: p.with_z(floor - 0.6 * (p.x - edge).max(0.0)),
                normal: if down { normal } else { Vec3::Z },
            })
        };
        let result = f.settle(&mut SitHeight::default(), &world, frame, 1, true, 0.25, now, 3.0, &ground);
        assert!(result.knees[..3].iter().all(Option::is_some), "the knee helps: {:?}", result.knees);
        let fitted = fitted(&f, &rotations, &result);
        let foot_gap = group_gap(&f, &fitted, frame, 3, &ground);
        // (within what the knee allows before it would sink)
        assert!(foot_gap.abs() < 0.02, "the foot left {foot_gap:.4} from its ground");
        assert!(group_gap(&f, &fitted, frame, 1, &ground) > -0.005, "the knee sank");
        let knee_after = (frame.to_world * fitted[f.joint("mKneeLeft")]).w_axis.truncate();
        let foot_after = Shape::Volume(frame.to_world * fitted[f.joint("L_FOOT")])
            .deepest(Vec3::Z)
            .expect("foot");
        assert!(knee_after.z > foot_after.z + 0.1, "the knee stays up");
    }

    #[test]
    fn ground_sit_bends_a_lying_back_up_a_slope_before_raising_the_body() {
        // Lying with the head up a slope: the chest and head would sink. The
        // lower back and neck bend them up out of it (within their caps)
        // instead of the whole body rising.
        let f = Fixture::new();
        let now = Instant::now();
        let frame = f.frame(Vec3::new(0.0, 0.0, 5.0));
        let rotations = lying(&f);
        let world = f.world(&rotations, Vec3::ZERO);
        let floor = f.rest(&world, frame, Vec3::ZERO, &flat(0.0)).gap;
        let start = (frame.to_world * world[f.joint("mTorso")]).w_axis.x;
        let normal = Vec3::new(0.15, 0.0, 1.0).normalize();
        let ground = move |p: Vec3| {
            Some(Surface {
                position: p.with_z(floor + 0.15 * (start - p.x).max(0.0)),
                normal: if p.x < start { normal } else { Vec3::Z },
            })
        };
        let result = f.settle(&mut SitHeight::default(), &world, frame, 1, true, 0.25, now, 3.0, &ground);
        assert!(result.pelvis.z < 0.01, "the body did not rise for the back: {:?}", result.pelvis);
        let fitted = fitted(&f, &rotations, &result);
        for group in [CHEST, HEAD] {
            let gap = group_gap(&f, &fitted, frame, group, &ground);
            assert!(gap > -0.005, "group {group} sank {gap:.4}");
        }
    }

    /// Settle a pose with the experimental fits on or off.
    fn settle_with(f: &Fixture, world: &[Mat4], frame: Frame, experimental: bool, ground: &dyn Fn(Vec3) -> Option<Surface>) -> Sit {
        let now = Instant::now();
        let mut sit = SitHeight::default();
        let mut last = None;
        for step in 0..=180u32 {
            let input = Input {
                world,
                frame,
                signature: 1,
                settled: true,
                feet_available: true,
                legs_available: [true; 2],
                limbs: true,
                server: false,
                experimental,
                reference_offset: Vec3::ZERO,
                max_height: 0.25,
            };
            last = sit.update(
                &f.rig,
                &f.base,
                Some(input),
                now + Duration::from_secs_f32(step as f32 / 60.0),
                ground,
            );
        }
        last.expect("sitting")
    }

    #[test]
    fn ground_sit_leaves_a_belly_roll_as_posed_and_still_grounds_the_body() {
        // Rolled onto the belly (the front down), over uneven ground: the
        // limb fits were built for sits and back lies, so none applies and
        // the animation plays as authored; the body still rests on its first
        // contact.
        let f = Fixture::new();
        let frame = f.frame(Vec3::new(0.0, 0.0, 5.0));
        let mut rotations = f.rig.local_rot.clone();
        let pelvis = f.joint("mPelvis");
        rotations[pelvis] = Quat::from_rotation_y(FRAC_PI_2) * rotations[pelvis];
        let world = f.world(&rotations, Vec3::ZERO);
        let floor = f.rest(&world, frame, Vec3::ZERO, &flat(0.0)).gap - 0.05;
        let ground = move |p: Vec3| {
            Some(Surface {
                position: p.with_z(floor - 0.15 * p.x.abs()),
                normal: Vec3::Z,
            })
        };
        let result = settle_with(&f, &world, frame, true, &ground);
        assert!(result.fitted().next().is_none(), "no limb fit on a belly roll: {:?}", result);
        let rest = f.rest(&fitted(&f, &rotations, &result), frame, Vec3::ZERO, &ground).gap;
        assert!(rest.abs() < 0.005, "the body rests on the ground: {rest:.4}");
    }

    #[test]
    fn ground_sit_keeps_hands_knees_and_back_for_the_experimental_switch() {
        // Leaning back on both hands over a dip under the left hand: with the
        // experimental fits off, the hands stay as posed; on, they reach.
        let f = Fixture::new();
        let frame = f.frame(Vec3::new(0.0, 0.0, 5.0));
        let rotations = lean(&f);
        let world = f.world(&rotations, Vec3::ZERO);
        let floor = f.rest(&world, frame, Vec3::ZERO, &flat(0.0)).gap;
        let hands = hand_gaps(&f, &world, frame, &flat(0.0));
        let ground = move |p: Vec3| {
            Some(Surface {
                position: p.with_z(if p.y > 0.15 { hands[0] - 0.025 } else { floor }),
                normal: Vec3::Z,
            })
        };
        let off = settle_with(&f, &world, frame, false, &ground);
        assert!(off.arms.iter().chain(&off.knees).chain(&off.spine).all(Option::is_none), "{off:?}");
        let on = settle_with(&f, &world, frame, true, &ground);
        assert!(on.arms[..3].iter().all(Option::is_some), "{:?}", on.arms);
    }

    #[test]
    fn ground_sit_caps_the_spine_bend_and_leaves_an_upright_torso_alone() {
        let f = Fixture::new();
        let now = Instant::now();
        let frame = f.frame(Vec3::new(0.0, 0.0, 5.0));
        // a 20 cm dip: the lower back stops at its cap
        let rotations = lying(&f);
        let world = f.world(&rotations, Vec3::ZERO);
        let floor = f.rest(&world, frame, Vec3::ZERO, &flat(0.0)).gap;
        let edge = (frame.to_world * world[f.joint("mTorso")]).w_axis.x - 0.05;
        let ground = move |p: Vec3| {
            Some(Surface {
                position: p.with_z(if p.x < edge { floor - 0.2 } else { floor }),
                normal: Vec3::Z,
            })
        };
        let result = f.settle(&mut SitHeight::default(), &world, frame, 1, true, 0.25, now, 3.0, &ground);
        for (joint, bend) in result.spine.into_iter().flatten() {
            let angle = bend.to_axis_angle().1;
            assert!(angle <= SPINE_BEND + 1e-3, "joint {joint} bent {angle:.3} rad");
        }
        // sitting up: the torso is never fitted
        let world = f.world(&long_sit(&f), Vec3::ZERO);
        let floor = f.rest(&world, frame, Vec3::ZERO, &flat(0.0)).gap - 0.05;
        let tilted = move |p: Vec3| {
            Some(Surface {
                position: p.with_z(floor - 0.2 * p.x),
                normal: Vec3::new(0.2, 0.0, 1.0).normalize(),
            })
        };
        let result = f.settle(&mut SitHeight::default(), &world, frame, 1, true, 0.25, now, 3.0, &tilted);
        assert!(result.spine.iter().all(Option::is_none), "{:?}", result.spine);
    }

    #[test]
    fn ground_sit_carries_its_correction_over_a_region_crossing() {
        // Crossing a border re-bases every position by whole regions: the
        // corrected avatar keeps its height through it (no snap), then
        // solves again against the ground found from its new place.
        let f = Fixture::new();
        let now = Instant::now();
        let frame = f.frame(Vec3::new(10.0, 20.0, 30.0));
        let world = f.world(&long_sit(&f), Vec3::ZERO);
        let floor = f.rest(&world, frame, Vec3::ZERO, &flat(0.0)).gap - 0.1;
        let ground = flat(floor);
        let mut sit = SitHeight::default();
        let before = f.settle(&mut sit, &world, frame, 1, true, 0.25, now, 2.0, &ground);
        let solves = sit.solves;
        // the region to the east becomes the main one: everything is now
        // 256 m further west, the flat ground keeps its height
        let crossed = f.frame(Vec3::new(10.0 - 256.0, 20.0, 30.0));
        let start = now + Duration::from_secs(2);
        let mut previous = before.pelvis.z;
        for step in 0..=90u32 {
            let input = Input {
                world: &world,
                frame: crossed,
                signature: 1,
                settled: true,
                feet_available: true,
                legs_available: [true; 2],
                limbs: true,
                server: false,
                experimental: true,
                reference_offset: Vec3::ZERO,
                max_height: 0.25,
            };
            let at = start + Duration::from_secs_f32(step as f32 / 60.0);
            let z = sit.update(&f.rig, &f.base, Some(input), at, &ground).expect("sitting").pelvis.z;
            assert!((z - previous).abs() < 0.002, "a snap of {:.4} at step {step}", z - previous);
            previous = z;
        }
        assert!((previous - before.pelvis.z).abs() < 0.002);
        assert_eq!(sit.solves, solves + 1, "solved again from the new place");
        assert!(region_shift(Vec3::new(-256.0, 0.0, 0.0)).is_some());
        assert!(region_shift(Vec3::new(3.0, 0.0, 0.0)).is_none(), "a teleport nearby is no crossing");
    }

    #[test]
    fn ground_sit_solve_ids_never_repeat_and_switching_the_hover_re_solves() {
        // A SitHeight rebuilt (released, edited, reset) must not hand the
        // automatic hover an id it already took; turning the hover on or
        // off solves again rather than reuse a solve made for the other mode.
        let f = Fixture::new();
        let now = Instant::now();
        let frame = f.frame(Vec3::new(0.0, 0.0, 5.0));
        let world = f.world(&long_sit(&f), Vec3::ZERO);
        let ground = flat(f.rest(&world, frame, Vec3::ZERO, &flat(0.0)).gap - 0.1);
        let mut first = SitHeight::default();
        f.settle(&mut first, &world, frame, 1, true, 0.25, now, 2.0, &ground);
        let mut rebuilt = SitHeight::default();
        f.settle(&mut rebuilt, &world, frame, 1, true, 0.25, now, 2.0, &ground);
        let (a, _) = first.solution().expect("solved");
        let (b, _) = rebuilt.solution().expect("solved");
        assert_ne!(a, b, "ids are unique across rebuilt solvers");
        let solves = rebuilt.solves;
        for step in 0..60u32 {
            let input = Input {
                world: &world,
                frame,
                signature: 1,
                settled: true,
                feet_available: true,
                legs_available: [true; 2],
                limbs: true,
                server: true,
                experimental: true,
                reference_offset: Vec3::ZERO,
                max_height: 0.25,
            };
            let at = now + Duration::from_secs(3) + Duration::from_secs_f32(step as f32 / 60.0);
            rebuilt.update(&f.rig, &f.base, Some(input), at, &ground);
        }
        assert_eq!(rebuilt.solves, solves + 1, "switching to the hover solves again");
    }

    #[test]
    fn ground_sit_queries_the_scene_only_when_a_solve_completes() {
        // The sampling window is pose math only; the supports are cast once
        // per contact group when the solve completes, then held.
        let f = Fixture::new();
        let now = Instant::now();
        let frame = f.frame(Vec3::new(0.0, 0.0, 5.0));
        let world = f.world(&long_sit(&f), Vec3::ZERO);
        let floor = f.rest(&world, frame, Vec3::ZERO, &flat(0.0)).gap - 0.1;
        let queries = std::cell::Cell::new(0u32);
        let ground = |p: Vec3| {
            queries.set(queries.get() + 1);
            flat(floor)(p)
        };
        let result = f.settle(&mut SitHeight::default(), &world, frame, 1, true, 0.25, now, 2.0, &ground);
        assert_eq!(
            queries.get(),
            5,
            "one cast per seat, knee and foot group, once; none for the torso sitting up"
        );
        assert!((result.pelvis.z + 0.1).abs() < 0.002, "{:?}", result.pelvis);
    }

    #[test]
    fn ground_sit_lowering_the_limit_applies_at_once() {
        let f = Fixture::new();
        let now = Instant::now();
        let frame = f.frame(Vec3::new(0.0, 0.0, 5.0));
        let world = f.world(&long_sit(&f), Vec3::ZERO);
        let ground = flat(f.rest(&world, frame, Vec3::ZERO, &flat(0.0)).gap - 0.2);
        let mut sit = SitHeight::default();
        f.settle(&mut sit, &world, frame, 1, true, 0.25, now, 2.0, &ground);
        let result = f.settle(&mut sit, &world, frame, 1, true, 0.1, now + Duration::from_secs(3), 0.0, &ground);
        assert!((result.pelvis.z + 0.1).abs() < 1e-4, "{:?}", result.pelvis);
    }
}

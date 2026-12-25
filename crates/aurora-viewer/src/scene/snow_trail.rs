//! Aurora Weather: footprints in the lying snow. The feet of the avatars
//! near the camera (their L_FOOT / R_FOOT collision volumes, as the water's
//! contacts read them) are watched; a foot on the ground presses its print,
//! a rounded sole along its heading, into the renderer's footprints map
//! (`RainLook::snow_prints`, env.wgsl `vs_snow_print`), and a foot swinging
//! low over it (an animation's feet drag) scuffs it lightly.
//! The rest of the body presses too where it comes down to the ground (a
//! knee, a seat, hands, a body lying in the snow): each of its collision
//! volumes whose underside is near the ground the feet found makes an oval
//! print the shape of the volume seen from above. Each print says how hard
//! it presses (`weight`, 0..1): a foot carries the avatar and packs the snow
//! down, a lying body spreads its weight and an arm swept through it only
//! pushes the top aside (a snow angel is a shallow fan, not a pit cut to the
//! ground), and a part lifting off the snow presses less as it goes.

use super::{Scene, anchors, anim};
use crate::world::World;
use glam::{Mat3, Mat4, Quat, Vec3};
use std::collections::{HashMap, HashSet};
use std::time::Instant;
use uuid::Uuid;

const FEET: [&str; 2] = ["L_FOOT", "R_FOOT"];

/// The body's collision volumes that press the snow when they come down to
/// the ground (the feet's own prints aside).
const BODY: [&str; 17] = [
    "PELVIS",
    "BUTT",
    "BELLY",
    "LOWER_BACK",
    "UPPER_BACK",
    "CHEST",
    "HEAD",
    "L_UPPER_LEG",
    "R_UPPER_LEG",
    "L_LOWER_LEG",
    "R_LOWER_LEG",
    "L_UPPER_ARM",
    "R_UPPER_ARM",
    "L_LOWER_ARM",
    "R_LOWER_ARM",
    "L_HAND",
    "R_HAND",
];

/// How hard each of `BODY` presses at most (0..1 of the snow pressed out,
/// a foot's `FOOT_PRESS` the most): the trunk and the seat carry the
/// weight of a body lying or sitting, the head and the limbs less, an arm
/// swept through the snow least (it pushes the top aside).
const BODY_PRESS: [f32; 17] = [
    0.6, 0.6, 0.5, 0.5, 0.5, 0.5, 0.4, 0.45, 0.45, 0.45, 0.45, 0.3, 0.3, 0.3, 0.3, 0.35, 0.35,
];
/// A body part presses once its underside is within this of the ground
/// its feet found (m), less the higher it is; the renderer judges it again
/// against the surface the snow lies on (env.wgsl `vs_snow_print`).
const BODY_DOWN: f32 = 0.2;
/// The same for a part already pressing: it keeps on until it is clearly
/// lifted (an arm swept through the snow rises and falls a little along
/// its swing: it left gaps across the fan, ridges between them).
const BODY_DOWN_HELD: f32 = 0.28;
/// Up to this above the ground (m) a part still presses what snow it is
/// sunk into (env.wgsl `vs_snow_print`, down to its underside), however
/// little it weighs: the snow stands higher than `BODY_DOWN` with the bank
/// round a body, and a head over it was buried in whole snow.
const BODY_SUNK: f32 = 0.4;
const SUNK_PRESS: f32 = 0.021;

/// Where two of the body's parts meet (volumes, or a foot's): pressed too.
/// The volumes end short of the joints, and a ridge of whole snow was left
/// across each knee, ankle, elbow, wrist and neck.
const JOINTS: [(&str, &str); 14] = [
    ("L_UPPER_LEG", "L_LOWER_LEG"),
    ("R_UPPER_LEG", "R_LOWER_LEG"),
    ("L_LOWER_LEG", "L_FOOT"),
    ("R_LOWER_LEG", "R_FOOT"),
    ("L_UPPER_ARM", "L_LOWER_ARM"),
    ("R_UPPER_ARM", "R_LOWER_ARM"),
    ("L_LOWER_ARM", "L_HAND"),
    ("R_LOWER_ARM", "R_HAND"),
    ("CHEST", "L_UPPER_ARM"),
    ("CHEST", "R_UPPER_ARM"),
    ("PELVIS", "L_UPPER_LEG"),
    ("PELVIS", "R_UPPER_LEG"),
    ("CHEST", "HEAD"),
    ("CHEST", "PELVIS"),
];
/// How hard a joint presses.
const JOINT_PRESS: f32 = 0.4;

/// The volume that fills the gap between two (their world matrices, unit
/// spheres scaled): an ellipsoid between their centres, as thick as the
/// thinner of them.
fn joint_volume(a: Mat4, b: Mat4) -> Option<Mat4> {
    if !a.is_finite() || !b.is_finite() {
        return None;
    }
    let (pa, pb) = (a.w_axis.truncate(), b.w_axis.truncate());
    let d = pb - pa;
    let len = d.length();
    if !(0.02..=1.0).contains(&len) {
        return None;
    }
    let thin = |m: Mat4| {
        let x = Mat3::from_mat4(m);
        x.x_axis.length().min(x.y_axis.length()).min(x.z_axis.length())
    };
    let r = thin(a).min(thin(b)).clamp(0.03, 0.12);
    let turn = glam::Quat::from_rotation_arc(Vec3::X, d / len);
    let m = Mat4::from_scale_rotation_translation(Vec3::new((len * 0.5).max(r), r, r), turn, (pa + pb) * 0.5);
    // (a standing leg's ankle and knee press nothing their foot does not:
    // pressed at every step, they pushed the footprints out of `MAX_PRINTS`
    // more than twice as soon)
    (!upright(m)).then_some(m)
}

/// Under this above the ground (m), a part presses as hard as it can.
const BODY_RESTING: f32 = 0.03;
/// A body part presses another print once it has moved this far (m), or
/// less: no farther than 70 % of its own half width (`print_spacing`), so a
/// limb swept sideways leaves one fan rather than a row of ovals with
/// ridges between them.
const BODY_EVERY: f32 = 0.08;
/// The closest body prints are pressed (m).
const BODY_EVERY_MIN: f32 = 0.02;
/// A part's latest prints, so that a looping animation (a snow angel, a
/// dance) does not press the same places again each time round: the
/// region's prints are kept to `MAX_PRINTS`, the oldest dropped.
const PART_RECENT: usize = 64;
/// A part that moved farther than this in a frame was carried (a sit, a
/// teleport): its print is not joined to the last one.
const PART_JUMP: f32 = 1.0;
/// The most prints filled in between two frames of a part's move.
const PART_FILL: usize = 12;
/// How hard what is physical or moving presses at most.
const OBJECT_PRESS: f32 = 0.7;
/// What is physical or moving (a ball, a sled, a vehicle's wheels): its
/// linkset is looked at once its root has moved this far (m), each prim at
/// its bottom pressing a print where its underside is within `OBJECT_DOWN`
/// of the ground below it.
const OBJECT_EVERY: f32 = 0.15;
const OBJECT_DOWN: f32 = 0.3;
/// Prims wider than this (half, m) press none (a moving platform, a ship).
const OBJECT_WIDEST: f32 = 2.0;

#[derive(Clone, Copy, Debug)]
struct Foot {
    time: f32,
    /// The lowest the foot has been lately (its sole on the ground).
    low: f32,
    /// The lowest it has been lately over the ground under it (an
    /// animation's soles sit a little over or under it), while that ground
    /// is known (`grounded`).
    over: f32,
    grounded: bool,
    /// Where it was last frame.
    at: Vec3,
    /// Where it pressed its last print, and how hard.
    last_print: Option<(glam::Vec2, f32)>,
    /// Whether it stayed down since that print (dragged, or turning on
    /// its sole): its next print is joined to it (`drag_join`).
    dragging: bool,
    /// The ground last looked for under it (`Scene::ground_below`): from
    /// where, what was found, and when (`GROUND_STILL`).
    ray: Option<(Vec3, Option<f32>, f32)>,
}

/// A foot within this of where the ground was last looked for under it
/// (m), and for `GROUND_KEPT` s at most, keeps what was found: a standing
/// foot, and the planted foot of a walk, sway by less. The ray goes through
/// every triangle of what stands under the foot, and ran for each foot of
/// each avatar every frame: in a crowd on a detailed floor, the snow's
/// largest cost on the processor.
const GROUND_STILL: f32 = 0.01;
const GROUND_KEPT: f32 = 0.5;

/// What a foot's last ray found (`Foot::ray`), if it still holds for a
/// ray from `from` at `time`: within `GROUND_STILL` of it, and since less
/// than `GROUND_KEPT`.
fn kept_ground(ray: Option<(Vec3, Option<f32>, f32)>, from: Vec3, time: f32) -> Option<Option<f32>> {
    ray.filter(|(p, _, t)| p.distance(from) <= GROUND_STILL && (0.0..GROUND_KEPT).contains(&(time - t)))
        .map(|(_, ground, _)| ground)
}

/// A foot down presses another print once it has moved this far (m), or
/// presses harder than its last there: a foot at rest keeps one.
const PRINT_EVERY: f32 = 0.04;
/// How hard a foot on the ground presses (0..1): it packs the snow down
/// but leaves some of it under the sole.
pub(crate) const FOOT_PRESS: f32 = 0.8;
/// How hard a foot scuffs the snow at `SCUFF` over its ground.
const FOOT_SCUFF: f32 = 0.3;
/// The most prints kept in a region, the oldest dropped first.
const MAX_PRINTS: usize = 16384;
/// A print is gone once this much snow has fallen on it (`fallen` units:
/// it is pressed exp(-fallen / 240) deep, 3 % at 840).
const BURIED: f32 = 840.0;
/// The ground cover prototype's grass, with no snow: the prints fill in
/// as if this much snow fell a second (`fallen` units), so that trodden
/// grass springs back (aurora-render `ground_cover::SPRING`; the print is
/// gone at `BURIED`).
pub const GRASS_SPRING: f32 = aurora_render::ground_cover::SPRING;

/// One foot this frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Step {
    /// Lifted, or in the air.
    None,
    /// Down, or swinging low over the snow: it presses its print this hard
    /// (again: the same print is no deeper).
    Down(f32),
}

/// A foot is down within this of the lowest it has been lately (m).
const DOWN: f32 = 0.04;
/// Up to this over it, it scuffs the snow, less the higher it is: an
/// animation's feet swing low and drag a little (its steps are often
/// slower than the avatar's move), and in snow that leaves a mark.
const SCUFF: f32 = 0.09;
/// A foot that moved more than this in a frame was carried there (m).
const JUMP: f32 = 4.0;

impl Foot {
    /// The foot at `at` at `time` (s): down while its sole is near the
    /// lowest it reached lately, scuffing just above. Pressing each frame it is down, not once
    /// per step: a walk cycle slides its planted foot (an SL walk is about
    /// 3 m/s), which a test for a foot at rest misses; a planted foot makes
    /// one print, a sliding one drags it a little, as in real snow. Whether
    /// it stands on the snow at all is the renderer's (the stamps' heights).
    ///
    /// `ground`: the height of what is under the foot (terrain or a prim),
    /// if found. The foot is measured over it: measured against the lowest
    /// it had been, which rose only 25 cm/s, a foot walking up a hill (about
    /// 1 m/s up a 20° slope) was never down and left no print, until it
    /// walked back down. Without it, the lowest height it reached alone.
    fn advance(&mut self, at: Vec3, ground: Option<f32>, time: f32) -> Step {
        let dt = time - self.time;
        self.time = time;
        // a jump of more than a few metres since the last frame (a teleport
        // within the region, a sit far away): the ground is found again
        let moved = self.at.distance(at);
        self.at = at;
        let fresh = !(0.0..0.5).contains(&dt) || moved > JUMP;
        let over = match ground {
            Some(g) => {
                let rel = at.z - g;
                if fresh || !self.grounded {
                    self.over = rel;
                }
                // the lowest over it, rising slowly as before (a foot
                // animated a little higher than it stood before)
                self.over = (self.over + dt * 0.25).min(rel);
                self.low = g + self.over;
                rel - self.over
            }
            None => {
                if fresh || self.grounded {
                    self.low = at.z;
                }
                // the ground's height follows the lowest the foot reaches,
                // rising slowly (a step up a stair is soon the new ground)
                self.low = (self.low + dt * 0.25).min(at.z);
                at.z - self.low
            }
        };
        self.grounded = ground.is_some();
        if fresh {
            return Step::None;
        }
        foot_press(over).map_or(Step::None, Step::Down)
    }
}

/// A sole's half width over its half length (env.wgsl `snow_trail_stamp`).
const SOLE_WIDTH: f32 = 0.42;
/// A foot's prints farther apart than this (m) are steps, not a drag.
const DRAG_JOIN: f32 = 0.3;

/// The print that joins a foot's last print at `from` to its next at `to`
/// while it stayed down (a drag, a turn on its sole): an oval along the
/// way it moved, as wide as the sole at its ball (`half_width`, 1.1 times
/// it) with a sole's walls (its width over its length negative: env.wgsl
/// `snow_trail_stamp`), reaching into both.
/// Each sole is pressed along the way the foot points; turning, it points
/// off the way it goes, and the trench's edge was a row of teeth, one a
/// print.
fn drag_join(from: glam::Vec2, to: glam::Vec2, half_width: f32, weight: f32, z: f32, fallen: f32) -> Option<[f32; 8]> {
    let d = to - from;
    let len = d.length();
    if !(1e-3..=DRAG_JOIN).contains(&len) {
        return None;
    }
    let mid = (from + to) * 0.5;
    let half_width = half_width * 1.1;
    let half_length = len * 0.5 + half_width;
    Some([
        mid.x,
        mid.y,
        d.y.atan2(d.x),
        half_length,
        z,
        fallen,
        weight,
        -(half_width / half_length).clamp(0.05, 1.0),
    ])
}

/// How hard a foot presses `over` m above its ground: `FOOT_PRESS` down,
/// fading to `FOOT_SCUFF` toward `SCUFF`, nothing higher.
fn foot_press(over: f32) -> Option<f32> {
    if over < DOWN {
        Some(FOOT_PRESS)
    } else if over < SCUFF {
        let t = (over - DOWN) / (SCUFF - DOWN);
        Some(FOOT_PRESS + (FOOT_SCUFF - FOOT_PRESS) * t)
    } else {
        None
    }
}

/// A body part's prints lately (`SnowTrails::parts`).
#[derive(Default)]
struct PartTrail {
    /// Its last print: where, and how hard.
    last: Option<(glam::Vec2, f32)>,
    /// Its latest ones (`PART_RECENT`).
    recent: std::collections::VecDeque<(glam::Vec2, f32)>,
}

impl PartTrail {
    /// The prints `print` (`oval_print`'s) adds now: none where its last ones
    /// already pressed as hard, more than one along a quick move (filled in
    /// from the last, `spacing` m apart at most).
    fn add(&mut self, print: [f32; 8], spacing: f32, out: &mut Vec<[f32; 8]>) {
        let at = glam::Vec2::new(print[0], print[1]);
        let weight = print[6];
        let from = match self.last {
            Some((l, w)) if l.distance(at) <= spacing => {
                // still on its last print: again only if it now presses harder
                if weight <= w + 0.1 {
                    return;
                }
                at
            }
            Some((l, _)) if l.distance(at) <= PART_JUMP => l,
            _ => at,
        };
        let n = ((from.distance(at) / spacing).ceil() as usize).clamp(1, PART_FILL);
        for i in 1..=n {
            let p = from.lerp(at, i as f32 / n as f32);
            let covered = self
                .recent
                .iter()
                .any(|(r, w)| r.distance(p) <= spacing * 0.5 && *w + 0.05 >= weight);
            if covered {
                continue;
            }
            let mut q = print;
            q[0] = p.x;
            q[1] = p.y;
            out.push(q);
            if self.recent.len() == PART_RECENT {
                self.recent.pop_front();
            }
            self.recent.push_back((p, weight));
        }
        self.last = Some((at, weight));
    }
}

/// How far apart a body part's prints are pressed (m): 70 % of its half
/// width (`print`'s half length times its width over length).
fn print_spacing(print: &[f32; 8]) -> f32 {
    (print[3] * print[7] * 0.7).clamp(BODY_EVERY_MIN, BODY_EVERY)
}

#[derive(Default)]
pub struct SnowTrails {
    feet: HashMap<(Uuid, u8), Foot>,
    /// Each body part's (`BODY`'s index) prints lately, while it presses.
    parts: HashMap<(Uuid, u8), PartTrail>,
    /// Where each moving linkset's root was last looked at, and how it was
    /// turned.
    objects: HashMap<Uuid, (glam::Vec2, Quat)>,
    /// The region's footprints (the renderer's `snow_prints`), oldest
    /// first: the last `prints.len()` of the `total` kept so far, the
    /// oldest dropped first (the renderer draws only those it has not drawn
    /// yet). `epoch` changes when they all go at once.
    pub prints: std::sync::Arc<Vec<[f32; 8]>>,
    pub total: u64,
    pub epoch: u64,
    /// How much snow has fallen so far (seconds times how hard).
    pub fallen: f32,
    last: Option<f32>,
    /// The region they are in (other coordinates elsewhere: started again).
    region: Option<u64>,
    /// The ground cover was on last frame (`follow_grass`).
    grass: bool,
    /// Snow was about last frame (`follow_grass`).
    snow: bool,
}

impl SnowTrails {
    /// The ground cover's switch this frame. Turned off with no snow about
    /// (`snow`), the prints pressed in its grass go with it: nothing else
    /// fills them in, and the next snow would show them. When snow comes
    /// while it is on they go too: they were pressed in grass, not in it.
    pub fn follow_grass(&mut self, on: bool, snow: bool) {
        if self.grass && if snow { !self.snow } else { !on } {
            self.clear();
        }
        self.grass = on;
        self.snow = snow;
    }

    /// Every footprint gone at once (the Weather window's clean-up button);
    /// the next ones are pressed as before.
    pub fn clear(&mut self) {
        self.prints = Default::default();
        self.epoch += 1;
        self.feet.clear();
        self.parts.clear();
        self.objects.clear();
    }

    /// The feet set down this frame within `reach` m of `centre` (the
    /// footprints' map), as the renderer's stamps.
    /// One frame: the snow falling (`snowing`, 0..1), the prints pressed
    /// now by the feet within `reach` m of `centre` added to the region's.
    /// `springing`: how fast they fill in besides (`fallen` units a second,
    /// `GRASS_SPRING`; 0 in snow).
    pub fn press(scene: &mut Scene, world: &World, centre: Vec3, reach: f32, time: f32, snowing: f32, springing: f32) {
        let trails = &mut scene.snow_trails;
        let dt = trails.last.map_or(0.0, |t| (time - t).clamp(0.0, 1.0));
        trails.last = Some(time);
        trails.fallen += dt * (snowing.clamp(0.0, 1.0) + springing.max(0.0));
        let region = world.main_region;
        if trails.region != region {
            // the feet too: the ground they found was the last region's (a
            // foot kept its low there, and a higher ground here took over a
            // minute to rise to: my feet pressed nothing after a teleport)
            trails.region = region;
            trails.clear();
        }
        // the buried ones go (checked now and then: they go slowly), the
        // oldest: pressed in order, under the snow fallen so far
        let fallen = trails.fallen;
        if trails.prints.first().is_some_and(|p| fallen - p[5] > BURIED) {
            let gone = trails.prints.partition_point(|p| fallen - p[5] > BURIED);
            std::sync::Arc::make_mut(&mut trails.prints).drain(..gone);
        }
        let mut pressed: Vec<[f32; 8]> = Vec::new();
        let now = Instant::now();
        let mut seen = HashSet::new();
        let mut seen_parts = HashSet::new();
        for (idx, o) in world.objects.avatars() {
            let Some((p, r, _)) = Scene::object_transform(world, idx, now, 0) else {
                continue;
            };
            if (p - centre).truncate().length() > reach {
                continue;
            }
            // carried by what it sits on (a car, a horse, a sled): what
            // presses is the ride's own prims, below. The rider's feet and
            // body, carried along in the air, pressed a print every few
            // centimetres of the drive, pushing the region's real ones out
            if rides_something_moving(scene, world, o) {
                continue;
            }
            let Some(slot) = scene.palette_slots.get(&o.full_id) else {
                continue;
            };
            let base = *slot as usize * anim::PALETTE_JOINTS;
            let model = anchors::skeleton_model(world, &scene.meshes, idx, p, r, 1.0);
            for (k, name) in FEET.iter().enumerate() {
                let Some(&j) = scene.avatar_lib.rig.names.get(*name) else {
                    continue;
                };
                let Some(joint) = scene.palettes.get(base + j) else {
                    continue;
                };
                let m: Mat4 = model * Mat4::from_cols_array_2d(joint);
                if !m.is_finite() {
                    continue;
                }
                // the volume's centre, its sole below it, its heading along
                // its long axis
                let axes = Mat3::from_mat4(m);
                let half_height = (axes.transpose() * Vec3::Z).length();
                let at = m.w_axis.truncate() - Vec3::Z * half_height;
                let key = (o.full_id, k as u8);
                seen.insert(key);
                // what it stands on: from a little above the sole (an
                // animation's sole sinks into it), up to 1.5 m down
                // (the last ray's, for a foot that has not moved: `GROUND_STILL`)
                let from = at + Vec3::Z * 0.3;
                let kept = kept_ground(scene.snow_trails.feet.get(&key).and_then(|f| f.ray), from, time);
                let ground = match kept {
                    Some(g) => g,
                    None => scene.ground_below(world, from, 1.8),
                };
                let foot = scene.snow_trails.feet.entry(key).or_insert(Foot {
                    time,
                    low: at.z,
                    over: 0.0,
                    grounded: false,
                    at,
                    last_print: None,
                    dragging: false,
                    ray: None,
                });
                if kept.is_none() {
                    foot.ray = Some((from, ground, time));
                }
                let step = foot.advance(at, ground, time);
                if step == Step::None {
                    foot.dragging = false;
                }
                if let Step::Down(weight) = step
                    && foot
                        .last_print
                        .is_none_or(|(l, w)| l.distance(at.truncate()) > PRINT_EVERY || weight > w + 0.1)
                {
                    let forward = axes.x_axis.truncate();
                    let half_length = (forward.length() * 1.1).clamp(0.08, 0.2);
                    if foot.dragging
                        && let Some((l, w)) = foot.last_print
                        && let Some(join) = drag_join(l, at.truncate(), half_length * SOLE_WIDTH, weight.min(w), at.z, fallen)
                    {
                        pressed.push(join);
                    }
                    foot.last_print = Some((at.truncate(), weight));
                    foot.dragging = true;
                    pressed.push([at.x, at.y, forward.y.atan2(forward.x), half_length, at.z, fallen, weight, 0.0]);
                }
            }
            // the rest of the body, against the ground its feet found; only
            // standing on something (the simulator's contact plane) or
            // seated (a pose on the snow): a flier's feet are its lowest
            // too, and its body along them would fill the list with prints
            // the renderer finds in the air
            if o.foot_plane.is_none() && o.parent_id == 0 {
                continue;
            }
            let ground = [0u8, 1u8]
                .iter()
                .filter_map(|k| scene.snow_trails.feet.get(&(o.full_id, *k)))
                .map(|f| f.low)
                .reduce(f32::min);
            let Some(ground) = ground else {
                continue;
            };
            for (k, name) in BODY.iter().enumerate() {
                let Some(&j) = scene.avatar_lib.rig.names.get(*name) else {
                    continue;
                };
                let Some(joint) = scene.palettes.get(base + j) else {
                    continue;
                };
                let m: Mat4 = model * Mat4::from_cols_array_2d(joint);
                let key = (o.full_id, k as u8);
                let held = scene.snow_trails.parts.contains_key(&key);
                let Some(print) = body_print(m, ground, BODY_PRESS[k], held, fallen) else {
                    continue;
                };
                seen_parts.insert(key);
                let spacing = print_spacing(&print);
                scene.snow_trails.parts.entry(key).or_default().add(print, spacing, &mut pressed);
            }
            // and the joints between them
            for (k, (a, b)) in JOINTS.iter().enumerate() {
                let volume = |name: &str| {
                    let j = *scene.avatar_lib.rig.names.get(name)?;
                    Some(model * Mat4::from_cols_array_2d(scene.palettes.get(base + j)?))
                };
                let Some(m) = volume(a).zip(volume(b)).and_then(|(a, b)| joint_volume(a, b)) else {
                    continue;
                };
                let key = (o.full_id, (BODY.len() + k) as u8);
                let held = scene.snow_trails.parts.contains_key(&key);
                let Some(print) = body_print(m, ground, JOINT_PRESS, held, fallen) else {
                    continue;
                };
                seen_parts.insert(key);
                let spacing = print_spacing(&print);
                scene.snow_trails.parts.entry(key).or_default().add(print, spacing, &mut pressed);
            }
        }
        // what is physical or moving (not worn, not avatars), a linkset at a
        // time: a car is one vehicle, not its hundreds of prims (a prim that
        // moves on a root that does not is one of its own). One that has not
        // moved `OBJECT_EVERY` nor turned as much since it was last looked at
        // (parked, or creeping) costs its root's place and nothing more. One
        // that has looks for the ground once, below its lowest prim (the next
        // ones up when that finds none, `GROUND_TRIES`), and its prims at its
        // bottom (the wheels and underside, not its roof, seats and lights;
        // none too wide to press) find theirs on the plane through that point
        // square to the vehicle's own up: on a slope or a ramp the wheels sit
        // on it. At most `GROUND_VEHICLES` vehicles a frame, those moved
        // furthest first. A ground ray for every prim of a car at speed (a
        // mesh road's faces under every one) took most of the frame (#4399).
        let mut seen_objects = HashSet::new();
        let mut movers: Vec<(usize, usize)> = scene
            .gpu
            .iter()
            .enumerate()
            .filter(|(_, g)| g.physical && !g.is_avatar && !g.hud && !g.rigged && g.owner_avatar.is_none())
            .map(|(idx, _)| {
                let root = world.objects.linkset_root(idx);
                let moves = scene.gpu.get(root).is_some_and(|g| g.physical);
                (if moves { root } else { idx }, idx)
            })
            .collect();
        movers.sort_unstable();
        let mut vehicles: Vec<Vehicle> = Vec::new();
        for prims in movers.chunk_by(|a, b| a.0 == b.0) {
            let root = prims[0].0;
            let Some(o) = world.objects.get(root) else {
                continue;
            };
            let Some((p, r, _)) = Scene::object_transform(world, root, now, 0) else {
                continue;
            };
            if (p - centre).truncate().length() > reach {
                continue;
            }
            seen_objects.insert(o.full_id);
            let moved = scene
                .snow_trails
                .objects
                .get(&o.full_id)
                .map_or(f32::INFINITY, |l| moved_since(*l, (p.truncate(), r), prims.len() > 1));
            if moved > OBJECT_EVERY {
                vehicles.push(Vehicle {
                    id: o.full_id,
                    at: p,
                    turned: r,
                    moved,
                    prims,
                });
            }
        }
        vehicles.sort_unstable_by(|a, b| b.moved.total_cmp(&a.moved));
        vehicles.truncate(GROUND_VEHICLES);
        for v in vehicles {
            scene.snow_trails.objects.insert(v.id, (v.at.truncate(), v.turned));
            let up = v.turned * Vec3::Z;
            let mut bottom = Bottom::new(up);
            let mut prims: Vec<(Mat4, glam::Vec2)> = v
                .prims
                .iter()
                .filter_map(|&(_, idx)| {
                    let o = world.objects.get(idx)?;
                    let (p, r, _) = Scene::object_transform(world, idx, now, 0)?;
                    let m = Mat4::from_scale_rotation_translation(o.scale * 0.5, r, p);
                    // (a wide hull or base plate under the wheels is not the
                    // bottom: it presses nothing)
                    (!too_wide(m)).then(|| (m, bottom.note(m)))
                })
                .collect();
            prims.retain(|(_, under)| bottom.holds(*under));
            prims.sort_unstable_by(|a, b| a.1.x.total_cmp(&b.1.x));
            // the ground just below its lowest prim (not itself: it moves),
            // or the next ones up: one sunk into the ground or past a kerb's
            // edge finds none
            let Some(hit) = prims.iter().take(GROUND_TRIES).find_map(|(m, under)| {
                let at = m.w_axis.truncate();
                let ground = scene.ground_below(world, Vec3::new(at.x, at.y, under.x + 0.05), OBJECT_DOWN + 0.05)?;
                Some(Vec3::new(at.x, at.y, ground))
            }) else {
                continue;
            };
            for (m, _) in &prims {
                if let Some(print) = object_print(*m, ground_along(up, hit, m.w_axis.truncate().truncate()), fallen) {
                    pressed.push(print);
                }
            }
        }
        let trails = &mut scene.snow_trails;
        trails.feet.retain(|k, _| seen.contains(k));
        trails.parts.retain(|k, _| seen_parts.contains(k));
        trails.objects.retain(|k, _| seen_objects.contains(k));
        trails.add(pressed);
    }

    /// Prints pressed now kept after the others, the oldest dropped past
    /// `MAX_PRINTS`.
    pub fn add(&mut self, pressed: Vec<[f32; 8]>) {
        if pressed.is_empty() {
            return;
        }
        self.total += pressed.len() as u64;
        let prints = std::sync::Arc::make_mut(&mut self.prints);
        prints.extend(pressed);
        if prints.len() > MAX_PRINTS {
            let extra = prints.len() - MAX_PRINTS;
            prints.drain(..extra);
        }
    }
}

/// The most moving linksets that look for the ground below them in a frame,
/// and the most rays each casts until one finds it.
const GROUND_VEHICLES: usize = 32;
const GROUND_TRIES: usize = 3;

/// A physical or moving linkset near the footprints' centre this frame,
/// moved far enough since it was last looked at to press again.
struct Vehicle<'a> {
    /// Its root's id, position and rotation.
    id: Uuid,
    at: Vec3,
    turned: Quat,
    /// How far it moved since it was last looked at (m; never: infinite).
    moved: f32,
    /// Its physical prims (its root's and each one's scene index).
    prims: &'a [(usize, usize)],
}

/// How far a linkset moved (m) since its root was at `last`: its root's way,
/// or how far a prim 1 m from it was carried by its turn (a tank turning in
/// place; a prim alone only spins where it is).
fn moved_since(last: (glam::Vec2, Quat), now: (glam::Vec2, Quat), linked: bool) -> f32 {
    let moved = last.0.distance(now.0);
    if linked { moved.max(last.1.angle_between(now.1)) } else { moved }
}

/// The ground's height below `at` (seen from above), on the plane through
/// `hit` (the ground found below a vehicle's lowest prim) square to the
/// vehicle's `up`: a car on a slope has its wheels on it. Never below `hit`,
/// the ground under its lowest prim: a root prim tilted on its vehicle (a
/// seat) tilts the plane, and level ground fell away from the wheels. Too
/// high a ground is the renderer's to refuse, as it judges each print again
/// against the surface the snow lies on. Tipped over more than 60°, its up
/// says nothing of the ground, taken as level.
fn ground_along(up: Vec3, hit: Vec3, at: glam::Vec2) -> f32 {
    if up.z < 0.5 {
        return hit.z;
    }
    hit.z + (-(up.x * (at.x - hit.x) + up.y * (at.y - hit.y)) / up.z).max(0.0)
}

/// The bottom of a linkset: its lowest underside, in the world and along
/// the root's own up (a car on a slope keeps its wheels at its bottom, and
/// a linkset tipped over keeps what touches the ground at the world's).
struct Bottom {
    up: Vec3,
    lowest: glam::Vec2,
}

impl Bottom {
    fn new(up: Vec3) -> Self {
        Self {
            up,
            lowest: glam::Vec2::splat(f32::INFINITY),
        }
    }

    /// A prim of the linkset (`m`, its half size, rotation and position):
    /// its underside both ways, noted.
    fn note(&mut self, m: Mat4) -> glam::Vec2 {
        let under = undersides(m, self.up);
        self.lowest = self.lowest.min(under);
        under
    }

    /// The underside is at the linkset's bottom, one way or the other.
    fn holds(&self, under: glam::Vec2) -> bool {
        under.x <= self.lowest.x + OBJECT_DOWN || under.y <= self.lowest.y + OBJECT_DOWN
    }
}

/// The lowest point of an ellipsoid (`m`, a unit sphere scaled to it) along
/// world z, and along `up`: its centre less its half extent along each.
fn undersides(m: Mat4, up: Vec3) -> glam::Vec2 {
    let t = Mat3::from_mat4(m).transpose();
    let centre = m.w_axis.truncate();
    glam::Vec2::new(centre.z - (t * Vec3::Z).length(), centre.dot(up) - (t * up).length())
}

/// Wider from above than `OBJECT_WIDEST` along one of its axes: its print
/// (`oval_print`, as long as at least that axis seen from above) would be
/// refused, so it looks for no ground.
fn too_wide(m: Mat4) -> bool {
    let axes = Mat3::from_mat4(m);
    [axes.x_axis, axes.y_axis, axes.z_axis]
        .iter()
        .any(|a| a.truncate().length() > OBJECT_WIDEST)
}

/// An avatar seated on something physical or moving, it or what it is linked
/// to (`Scene::moves_for_shelter`, as kept for the seat): a vehicle, not a
/// chair.
fn rides_something_moving(scene: &Scene, world: &World, o: &crate::world::objects::Object) -> bool {
    world
        .objects
        .parent_of(o)
        .and_then(|seat| scene.gpu.get(seat))
        .is_some_and(|g| g.physical)
}

/// The print of a body part (its collision volume's world matrix `m`, a
/// unit sphere scaled to the ellipsoid) when its underside is within
/// `BODY_DOWN` of `ground` (`BODY_DOWN_HELD` while it is `held`, pressing
/// already): an oval the volume's shape seen from above, along its longest
/// level axis (x, y, heading, half length, underside z, `fallen`, how hard
/// it presses, width over length), pressing up to `press`.
fn body_print(m: Mat4, ground: f32, press: f32, held: bool, fallen: f32) -> Option<[f32; 8]> {
    let down = if held { BODY_DOWN_HELD } else { BODY_DOWN };
    // (a standing leg is sunk in nothing its foot has not pressed)
    let sunk = if upright(m) { 0.0 } else { BODY_SUNK };
    oval_print(m, ground, down, sunk, press, 0.5, fallen)
}

/// Whether a volume stands rather than lies: its longest axis steeper than
/// about 45 degrees.
fn upright(m: Mat4) -> bool {
    let axes = Mat3::from_mat4(m);
    [axes.x_axis, axes.y_axis, axes.z_axis]
        .into_iter()
        .max_by(|a, b| a.length_squared().total_cmp(&b.length_squared()))
        .is_some_and(|a| a.z.abs() > 0.7 * a.length())
}

/// The same for a prim that moves (`m`: its half size, rotation and
/// position), its underside within `OBJECT_DOWN` of the ground below it.
fn object_print(m: Mat4, ground: f32, fallen: f32) -> Option<[f32; 8]> {
    oval_print(m, ground, OBJECT_DOWN, 0.0, OBJECT_PRESS, OBJECT_WIDEST, fallen)
}

/// How hard something presses whose underside is `over` m above the
/// ground, at most `press`, pressing nothing from `down` up: as hard as it
/// can resting on it (`BODY_RESTING`), less as it lifts.
fn lifting_press(over: f32, down: f32, press: f32) -> f32 {
    let t = ((over - BODY_RESTING) / (down - BODY_RESTING).max(1e-3)).clamp(0.0, 1.0);
    press * (1.0 - t * t * (3.0 - 2.0 * t))
}

/// `sunk`: up to this above the ground it presses `SUNK_PRESS` at least.
fn oval_print(m: Mat4, ground: f32, down: f32, sunk: f32, press: f32, widest: f32, fallen: f32) -> Option<[f32; 8]> {
    if !m.is_finite() {
        return None;
    }
    let axes = Mat3::from_mat4(m);
    // the ellipsoid's lowest point is its centre less its half height (the
    // length of the axes' z components together)
    let half_height = (axes.transpose() * Vec3::Z).length();
    let centre = m.w_axis.truncate();
    let under = centre.z - half_height;
    let mut weight = lifting_press(under - ground, down, press);
    if under - ground < sunk {
        weight = weight.max(SUNK_PRESS);
    }
    if under > ground + down.max(sunk) || weight < 0.02 {
        return None;
    }
    // seen from above: along its longest level axis, and across it, as far
    // as the ellipsoid reaches (each the root of the axes' squares along it)
    let level = [axes.x_axis.truncate(), axes.y_axis.truncate(), axes.z_axis.truncate()];
    let long = level
        .iter()
        .copied()
        .max_by(|a, b| a.length_squared().total_cmp(&b.length_squared()))?;
    let along = long.normalize_or_zero();
    let across = glam::Vec2::new(-along.y, along.x);
    let reach = |d: glam::Vec2| level.iter().map(|v| v.dot(d) * v.dot(d)).sum::<f32>().sqrt();
    let half_length = reach(along);
    if half_length > widest {
        return None;
    }
    let half_length = half_length.max(0.04);
    let width = (reach(across) / half_length).clamp(0.3, 1.0);
    Some([
        centre.x,
        centre.y,
        along.y.atan2(along.x),
        half_length,
        under,
        fallen,
        weight,
        width,
    ])
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Turned off, the ground cover leaves no prints behind; the snow's stay.
    #[test]
    fn the_grass_prints_go_with_the_ground_cover() {
        let pressed = || SnowTrails {
            prints: std::sync::Arc::new(vec![[0.0; 8]]),
            grass: true,
            ..Default::default()
        };
        let mut trails = pressed();
        trails.follow_grass(true, false);
        assert_eq!(trails.prints.len(), 1);
        trails.follow_grass(false, false);
        assert!(trails.prints.is_empty() && trails.epoch == 1);
        // (only once: off, it touches nothing)
        trails.follow_grass(false, false);
        assert_eq!(trails.epoch, 1);
        let mut snowy = SnowTrails { snow: true, ..pressed() };
        snowy.follow_grass(true, true);
        snowy.follow_grass(false, true);
        assert_eq!(snowy.prints.len(), 1);
        // (snow starting on trodden grass shows none of its prints)
        let mut started = pressed();
        started.follow_grass(true, true);
        assert!(started.prints.is_empty());
    }

    #[test]
    fn a_still_foot_keeps_the_ground_its_last_ray_found() {
        let ray = Some((Vec3::new(1.0, 2.0, 3.0), Some(2.5), 10.0));
        assert_eq!(kept_ground(ray, Vec3::new(1.005, 2.0, 3.0), 10.2), Some(Some(2.5)));
        // (nothing found is kept too: a foot in the air)
        assert_eq!(kept_ground(Some((Vec3::ZERO, None, 1.0)), Vec3::ZERO, 1.1), Some(None));
        assert_eq!(kept_ground(ray, Vec3::new(1.05, 2.0, 3.0), 10.2), None, "moved");
        assert_eq!(kept_ground(ray, Vec3::new(1.0, 2.0, 3.0), 10.6), None, "too old");
        assert_eq!(kept_ground(ray, Vec3::new(1.0, 2.0, 3.0), 9.0), None, "the clock went back");
        assert_eq!(kept_ground(None, Vec3::ZERO, 0.0), None);
    }

    #[test]
    fn a_body_part_presses_an_oval_of_its_shape_only_near_the_ground() {
        // a shin lying along x: 25 cm long, 6 cm thick, its centre 7 cm up
        let shin = Mat4::from_scale_rotation_translation(Vec3::new(0.25, 0.06, 0.06), glam::Quat::IDENTITY, Vec3::new(1.0, 2.0, 0.07));
        let p = body_print(shin, 0.0, 0.45, false, 5.0).expect("a kneeling shin presses");
        assert!((p[3] - 0.25).abs() < 1e-4 && p[2].abs() < 1e-4, "{p:?}");
        // resting on the ground: as hard as a shin presses
        assert!((p[4] - 0.01).abs() < 1e-4 && p[5] == 5.0 && (p[6] - 0.45).abs() < 1e-4, "{p:?}");
        assert!((p[7] - 0.3).abs() < 1e-4, "narrow: {}", p[7]);
        // the same shin standing (50 cm up): none
        let standing = Mat4::from_scale_rotation_translation(Vec3::new(0.25, 0.06, 0.06), glam::Quat::IDENTITY, Vec3::new(1.0, 2.0, 0.5));
        assert!(body_print(standing, 0.0, 0.45, false, 5.0).is_none());
        // a seat, round from above
        let seat = Mat4::from_scale_rotation_translation(Vec3::splat(0.15), glam::Quat::IDENTITY, Vec3::new(0.0, 0.0, 0.17));
        let s = body_print(seat, 0.0, 0.6, false, 0.0).expect("a seat presses");
        assert!((s[7] - 1.0).abs() < 1e-4 && (s[3] - 0.15).abs() < 1e-4, "{s:?}");
    }

    /// The prints a standing leg (its shin and its ankle's joint) leaves over
    /// `metres` of a walk, its foot swinging 12 cm up at 60 frames a second.
    fn walked(metres: f32) -> usize {
        let (mut shin_trail, mut ankle_trail) = (PartTrail::default(), PartTrail::default());
        let mut out = Vec::new();
        let frames = (metres / 3.0 * 60.0) as usize;
        for f in 0..frames {
            let x = f as f32 * 3.0 / 60.0;
            let lift = 0.12 * (f as f32 * 0.2).sin().max(0.0);
            let shin =
                Mat4::from_scale_rotation_translation(Vec3::new(0.06, 0.06, 0.2), glam::Quat::IDENTITY, Vec3::new(x, 0.0, 0.32 + lift));
            let foot = Mat4::from_scale_rotation_translation(
                Vec3::new(0.13, 0.05, 0.04),
                glam::Quat::IDENTITY,
                Vec3::new(x + 0.05, 0.0, 0.04 + lift),
            );
            if let Some(p) = body_print(shin, 0.0, 0.45, false, 0.0) {
                shin_trail.add(p, print_spacing(&p), &mut out);
            }
            if let Some(p) = joint_volume(shin, foot).and_then(|m| body_print(m, 0.0, JOINT_PRESS, false, 0.0)) {
                ankle_trail.add(p, print_spacing(&p), &mut out);
            }
        }
        out.len()
    }

    #[test]
    fn a_walking_leg_leaves_the_footprints_their_room() {
        let n = walked(30.0);
        // (as many as its shin alone pressed before the joints: 987)
        assert!(n < 1000, "{n}");
    }

    #[test]
    fn a_joint_fills_the_gap_between_two_parts() {
        // a thigh and a shin along x, 10 cm of gap between their ends
        let part =
            |x: f32| Mat4::from_scale_rotation_translation(Vec3::new(0.2, 0.07, 0.07), glam::Quat::IDENTITY, Vec3::new(x, 0.0, 0.07));
        let m = joint_volume(part(0.0), part(0.5)).expect("a joint");
        let p = body_print(m, 0.0, JOINT_PRESS, false, 0.0).expect("it presses");
        assert!((p[0] - 0.25).abs() < 1e-4 && p[3] >= 0.25 - 1e-4, "{p:?}");
        assert!(joint_volume(part(0.0), part(3.0)).is_none());
    }

    #[test]
    fn a_part_lifting_off_the_snow_presses_less_and_keeps_on_while_held() {
        // a forearm along x, 4 cm thick, its underside 12 cm up mid-swing
        let arm = |z: f32| {
            Mat4::from_scale_rotation_translation(Vec3::new(0.13, 0.04, 0.04), glam::Quat::IDENTITY, Vec3::new(0.0, 0.0, z + 0.04))
        };
        let resting = body_print(arm(0.0), 0.0, 0.3, false, 0.0).expect("resting presses")[6];
        let low = body_print(arm(0.12), 0.0, 0.3, false, 0.0).expect("12 cm up still presses")[6];
        assert!((resting - 0.3).abs() < 1e-4 && low > 0.0 && low < resting * 0.5, "{resting} {low}");
        // 24 cm up: lifted, unless it was pressing already (a swing's rise)
        // (higher, only the snow it is sunk into, if any)
        assert_eq!(body_print(arm(0.24), 0.0, 0.3, false, 0.0).expect("sunk")[6], SUNK_PRESS);
        assert!(body_print(arm(0.24), 0.0, 0.3, true, 0.0).expect("held")[6] >= SUNK_PRESS);
        assert_eq!(body_print(arm(0.3), 0.0, 0.3, true, 0.0).expect("sunk")[6], SUNK_PRESS);
        assert!(body_print(arm(0.45), 0.0, 0.3, true, 0.0).is_none());
    }

    #[test]
    fn a_sweeping_limb_leaves_one_fan_and_a_loop_presses_it_once() {
        // a forearm (9 cm across, presses 0.3) swept 1 m sideways in 4 frames
        let print = |x: f32, w: f32| [x, 0.0, std::f32::consts::FRAC_PI_2, 0.13, 0.0, 0.0, w, 0.35];
        let spacing = print_spacing(&print(0.0, 0.3));
        assert!((BODY_EVERY_MIN..0.04).contains(&spacing), "{spacing}");
        let mut trail = PartTrail::default();
        let mut out = Vec::new();
        for i in 0..=4 {
            trail.add(print(i as f32 * 0.25, 0.3), spacing, &mut out);
        }
        // joined: no gap wider than the spacing between neighbours
        assert!(out.len() > 20, "{}", out.len());
        for w in out.windows(2) {
            assert!((w[1][0] - w[0][0]).abs() <= spacing + 1e-4, "{:?}", (w[0][0], w[1][0]));
        }
        // swept back over the same arc: nothing new
        let before = out.len();
        for i in (0..=4).rev() {
            trail.add(print(i as f32 * 0.25, 0.3), spacing, &mut out);
        }
        assert_eq!(out.len(), before);
        // pressed harder where it lies now: one more
        trail.add(print(0.0, 0.6), spacing, &mut out);
        assert_eq!(out.len(), before + 1);
        // carried far (a sit, a teleport): not joined across
        let n = out.len();
        trail.add(print(5.0, 0.3), spacing, &mut out);
        assert_eq!(out.len(), n + 1);
    }

    #[test]
    fn a_rolling_ball_presses_and_a_ship_does_not() {
        // a 40 cm ball resting on ground at 10 m
        let ball = Mat4::from_scale_rotation_translation(Vec3::splat(0.2), glam::Quat::from_rotation_x(0.7), Vec3::new(0.0, 0.0, 10.2));
        let b = object_print(ball, 10.0, 1.0).expect("a ball on the ground presses");
        assert!((b[4] - 10.0).abs() < 1e-3 && (b[7] - 1.0).abs() < 1e-3, "{b:?}");
        // the same ball a metre up: none
        let up = Mat4::from_scale_rotation_translation(Vec3::splat(0.2), glam::Quat::IDENTITY, Vec3::new(0.0, 0.0, 11.2));
        assert!(object_print(up, 10.0, 1.0).is_none());
        // a 10 m hull on the water: too wide to press
        let hull = Mat4::from_scale_rotation_translation(Vec3::new(5.0, 1.5, 1.0), glam::Quat::IDENTITY, Vec3::new(0.0, 0.0, 11.0));
        assert!(object_print(hull, 10.0, 1.0).is_none());
    }

    #[test]
    fn only_a_cars_bottom_looks_for_the_ground_even_on_a_slope() {
        // a car nosed up a 25° slope: wheels (30 cm) at its corners, a body
        // above them, a roof, a light on the roof
        let tilt = glam::Quat::from_rotation_y(-0.44);
        let at = Vec3::new(10.0, 10.0, 20.0);
        let prim = |local: Vec3, half: Vec3| Mat4::from_scale_rotation_translation(half, tilt, at + tilt * local);
        let wheel = Vec3::new(0.3, 0.12, 0.3);
        let wheels = [
            prim(Vec3::new(1.4, 0.8, 0.3), wheel),
            prim(Vec3::new(1.4, -0.8, 0.3), wheel),
            prim(Vec3::new(-1.4, 0.8, 0.3), wheel),
            prim(Vec3::new(-1.4, -0.8, 0.3), wheel),
        ];
        let body = prim(Vec3::new(0.0, 0.0, 0.8), Vec3::new(1.9, 0.9, 0.4));
        let roof = prim(Vec3::new(-0.2, 0.0, 1.5), Vec3::new(0.9, 0.8, 0.3));
        let light = prim(Vec3::new(0.0, 0.0, 1.9), Vec3::splat(0.1));
        let mut bottom = Bottom::new(tilt * Vec3::Z);
        let unders: Vec<_> = wheels.iter().chain([&body, &roof, &light]).map(|m| bottom.note(*m)).collect();
        // the front wheels sit about 1.2 m above the rear ones: the world's
        // bottom alone would leave them out, the car's own keeps them
        assert!(unders[0].x - unders[2].x > 1.0, "{unders:?}");
        assert!(unders[..4].iter().all(|u| bottom.holds(*u)), "every wheel");
        assert!(!bottom.holds(unders[5]) && !bottom.holds(unders[6]), "not the roof nor its light");
        // the body, clear of the ground 40 cm above its wheels' undersides,
        // is not either
        assert!(!bottom.holds(unders[4]), "{unders:?}");
        // one ground ray, below the lowest wheel (a rear one), on the slope
        // the wheels touch: the front wheels find the slope 1.2 m higher on
        // the plane square to the car's up, and press; the level ground the
        // ray found would leave them in the air
        let up = tilt * Vec3::Z;
        let contact = wheels[2].w_axis.truncate() - up * 0.3;
        let slope = |at: glam::Vec2| contact.z - (up.x * (at.x - contact.x) + up.y * (at.y - contact.y)) / up.z;
        let rear = wheels[2].w_axis.truncate().truncate();
        let hit = rear.extend(slope(rear));
        for w in &wheels {
            let at = w.w_axis.truncate().truncate();
            let ground = ground_along(up, hit, at);
            assert!((ground - slope(at)).abs() < 1e-4, "{ground} {}", slope(at));
            assert!(object_print(*w, ground, 1.0).is_some(), "every wheel presses");
        }
        let front = wheels[0].w_axis.truncate().truncate();
        assert!(object_print(wheels[0], hit.z, 1.0).is_none(), "not on level ground");
        assert!(ground_along(up, hit, front) - hit.z > 1.0);
        // tipped onto its side: its up says nothing of the ground
        assert_eq!(ground_along(Vec3::X, hit, front), hit.z);
        // a root prim tilted on its vehicle (a seat) on level ground: no
        // wheel's ground falls below the one found
        let seat = glam::Quat::from_rotation_y(0.5) * Vec3::Z;
        for x in [-1.4, 1.4] {
            let at = hit.truncate() + glam::Vec2::new(x, 0.0);
            assert!(ground_along(seat, hit, at) >= hit.z, "{x}");
        }
        // too wide to press: refused before any ground ray, as
        // `object_print` refuses it after
        assert!(!too_wide(wheels[0]) && !too_wide(body));
        let hull = Mat4::from_scale_rotation_translation(Vec3::new(5.0, 1.5, 1.0), glam::Quat::IDENTITY, Vec3::new(0.0, 0.0, 11.0));
        assert!(too_wide(hull) && object_print(hull, 10.0, 1.0).is_none());
    }

    #[test]
    fn a_vehicle_turning_in_place_has_moved_and_a_spinning_ball_has_not() {
        let at = glam::Vec2::new(5.0, 6.0);
        let (still, turned) = (glam::Quat::IDENTITY, glam::Quat::from_rotation_z(0.3));
        assert!(moved_since((at, still), (at, still), true) <= OBJECT_EVERY, "parked");
        assert!(
            moved_since((at, still), (at, turned), true) > OBJECT_EVERY,
            "a tank turning in place"
        );
        assert!(
            moved_since((at, still), (at, turned), false) <= OBJECT_EVERY,
            "a prim alone spins where it is"
        );
        let on = at + glam::Vec2::new(0.2, 0.0);
        assert!(moved_since((at, still), (on, still), false) > OBJECT_EVERY, "driven on");
    }

    #[test]
    fn a_foot_presses_while_it_is_down_and_not_while_it_is_lifted() {
        let mut foot = Foot {
            time: 0.0,
            low: 0.0,
            over: 0.0,
            grounded: false,
            at: Vec3::ZERO,
            last_print: None,
            dragging: false,
            ray: None,
        };
        let mut t = 0.0;
        // standing: down every frame (the same print)
        for _ in 0..10 {
            t += 0.016;
            assert_eq!(foot.advance(Vec3::ZERO, None, t), Step::Down(FOOT_PRESS));
        }
        // a step: lifted 15 cm mid-swing (scuffing on its way up and down,
        // `SCUFF`), sliding as it lands
        let mut down = 0;
        let mut up = 0;
        for i in 0..25 {
            t += 0.016;
            let lift = (i as f32 / 25.0 * std::f32::consts::PI).sin() * 0.15;
            match foot.advance(Vec3::new(i as f32 * 0.05, 0.0, lift), None, t) {
                Step::Down(_) => down += 1,
                Step::None => up += 1,
            }
        }
        // (the ground's height creeps up 25 cm/s while lifted, for stairs)
        assert!(up > 6 && down > 2, "{up} up, {down} down");
        // a long pause (a frame skipped by a hidden window): no print then
        t += 2.0;
        assert_eq!(foot.advance(Vec3::new(5.0, 0.0, 3.0), None, t), Step::None);
    }

    #[test]
    fn a_foot_walking_up_a_hill_still_presses() {
        let mut foot = Foot {
            time: 0.0,
            low: 0.0,
            over: 0.0,
            grounded: false,
            at: Vec3::ZERO,
            last_print: None,
            dragging: false,
            ray: None,
        };
        // up a 20° slope at 3 m/s: the ground under the foot rises about
        // 1.1 m/s; each step lifts the foot 15 cm, a third of the time down
        let (mut t, mut down, mut up) = (0.0, 0, 0);
        for i in 1..200 {
            t += 0.016;
            let x = i as f32 * 0.048;
            let ground = x * 0.364;
            let phase = (i % 30) as f32 / 30.0;
            let lift = if phase < 0.35 {
                0.0
            } else {
                ((phase - 0.35) / 0.65 * std::f32::consts::PI).sin() * 0.15
            };
            match foot.advance(Vec3::new(x, 0.0, ground + lift), Some(ground), t) {
                Step::Down(_) => down += 1,
                Step::None => up += 1,
            }
        }
        // (scuffing just over it counts as down: lifted, it is up)
        assert!(down > 60 && up > 30, "{down} down, {up} up");
        // the body's ground follows the hill
        assert!((foot.low - foot.at.z).abs() < 0.2, "{} {}", foot.low, foot.at.z);
        // measured against the lowest it had been (no ground known), it
        // pressed hardly past its first step: the ground rose faster
        let mut blind = Foot {
            time: 0.0,
            low: 0.0,
            over: 0.0,
            grounded: false,
            at: Vec3::ZERO,
            last_print: None,
            dragging: false,
            ray: None,
        };
        let mut blind_down = 0;
        let mut t = 0.0;
        for i in 1..200 {
            t += 0.016;
            let x = i as f32 * 0.048;
            let phase = (i % 30) as f32 / 30.0;
            let lift = if phase < 0.35 {
                0.0
            } else {
                ((phase - 0.35) / 0.65 * std::f32::consts::PI).sin() * 0.15
            };
            if blind.advance(Vec3::new(x, 0.0, x * 0.364 + lift), None, t) != Step::None {
                blind_down += 1;
            }
        }
        assert!(blind_down < down / 3, "{blind_down} {down}");
    }

    #[test]
    fn a_foot_carried_far_finds_the_ground_again_at_once() {
        let mut foot = Foot {
            time: 0.0,
            low: 0.0,
            over: 0.0,
            grounded: false,
            at: Vec3::ZERO,
            last_print: None,
            dragging: false,
            ray: None,
        };
        // teleported 50 m away onto ground 20 m higher, without a pause:
        // down from the next frame (not after a minute of the low rising)
        assert_eq!(foot.advance(Vec3::new(50.0, 0.0, 20.0), None, 0.016), Step::None);
        assert_eq!(foot.advance(Vec3::new(50.0, 0.0, 20.0), None, 0.032), Step::Down(FOOT_PRESS));
    }

    #[test]
    fn a_dragged_foot_is_joined_along_its_way_and_a_step_is_not() {
        let from = glam::Vec2::new(1.0, 1.0);
        // dragged 5 cm north-east: an oval between both, along the move
        let j = drag_join(from, from + glam::Vec2::new(0.035, 0.035), 0.05, 0.6, 2.0, 3.0).expect("joined");
        assert!(
            (j[0] - 1.0175).abs() < 1e-4 && (j[2] - std::f32::consts::FRAC_PI_4).abs() < 1e-4,
            "{j:?}"
        );
        // reaching the sole's ball's half width past each print, as wide,
        // with a sole's walls (a negative width over length)
        let len = 0.035f32.hypot(0.035);
        assert!(
            (j[3] - (len * 0.5 + 0.055)).abs() < 1e-4 && (j[3] * j[7] + 0.055).abs() < 1e-4,
            "{j:?}"
        );
        assert!(j[6] == 0.6 && j[4] == 2.0 && j[5] == 3.0);
        // a step 60 cm on: not a drag
        assert!(drag_join(from, from + glam::Vec2::new(0.6, 0.0), 0.05, 0.6, 2.0, 3.0).is_none());
    }

    #[test]
    fn a_foot_swinging_low_scuffs_the_snow() {
        assert_eq!(foot_press(0.0), Some(FOOT_PRESS));
        let scuff = foot_press(0.07).expect("7 cm up scuffs");
        assert!(scuff < FOOT_PRESS && scuff > FOOT_SCUFF, "{scuff}");
        assert_eq!(foot_press(SCUFF + 0.01), None);
    }
}

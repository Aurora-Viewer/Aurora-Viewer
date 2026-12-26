//! The drop pod, the first arrival effect (`drop-pod`): a pod falls from the sky with a glowing
//! trail, slams into the ground where our avatar stands (a dust burst, a
//! short shake of the view), its door opens and our avatar shows; the pod
//! lingers, then sinks into the ground and goes. It needs ground under our
//! feet and an open sky above (no roof, canopy or branch over its path).
//! An original design, a generic hexagonal capsule; drawn by
//! `scene/arrival/drop_pod.rs`.

use super::{Entry, Probe, Script, Show, Site};
use glam::{Quat, Vec3};

// ---- the timeline (seconds from the pod's start; tune here)

/// The fall, from the sky to the ground.
pub const FALL: f32 = 1.0;
/// The beat after the impact, the door still shut.
pub const SETTLE: f32 = 0.35;
/// The door swinging down into a ramp.
pub const OPEN: f32 = 0.45;
/// The pod standing open.
pub const LINGER: f32 = 0.8;
/// Sinking into the ground.
pub const SINK: f32 = 0.6;
pub const TOTAL: f32 = FALL + SETTLE + OPEN + LINGER + SINK;
/// Share of the door's swing when our avatar shows (the rez line then rises
/// over it while the door finishes opening).
const REVEAL_AT_DOOR: f32 = 0.15;
/// When our avatar shows, if nothing showed it sooner.
pub const REVEAL: f32 = FALL + SETTLE + OPEN * REVEAL_AT_DOOR;
// about three seconds, our avatar shown while the door swings
const _: () = assert!(TOTAL >= 2.0 && TOTAL <= 4.0 && REVEAL > FALL + SETTLE && REVEAL < FALL + SETTLE + OPEN);

// ---- the pod's flight and size (metres)

/// Height it starts from over the landing point, and how far it comes from
/// the side for each metre down (a slanted streak, beyond our avatar as the
/// camera sees it, so that the trail crosses the view).
pub const DROP_HEIGHT: f32 = 40.0;
pub const SLANT: f32 = 0.45;
/// Part of the fall at constant speed (the rest accelerates): it is seen
/// for a few frames near the ground instead of a single one.
const FALL_LINEAR: f32 = 0.6;
/// Body and door: above the floor, which lies at the landing point (the
/// heat shield underneath is driven into the ground).
pub const POD_HEIGHT: f32 = 2.6;
pub const POD_RADIUS: f32 = 0.9;
/// How far the door swings (radians): flat on the ground, a ramp.
pub const DOOR_OPEN: f32 = std::f32::consts::FRAC_PI_2;
/// The impact's bounce (m) and the sink's depth (below the floor).
const BOUNCE: f32 = 0.12;
const SINK_DEPTH: f32 = POD_HEIGHT + 0.5;

// ---- where it fits

/// Height above the landing point the fall's path is checked to: what
/// stands higher is far enough not to be "through the roof".
pub const SKY_CHECK: f32 = 40.0;
/// The fall's path is checked from this high over the floor (above the
/// pod's own top: what is lower, a bench beside us, is no roof).
const SKY_FROM: f32 = POD_HEIGHT + 0.2;

/// The segments the open-sky test casts: the fall's path from above the
/// pod's top, and straight up from its rim (an overhang, a branch). From
/// `SKY_FROM` over the floor to `SKY_CHECK`.
pub fn sky_segments(landing: Vec3, from: Vec3) -> Vec<(Vec3, Vec3)> {
    let up = |p: Vec3| (p + Vec3::Z * SKY_FROM, p + Vec3::Z * SKY_CHECK);
    let path_start = landing + Vec3::Z * SKY_FROM + from * (SKY_FROM * SLANT);
    let path_end = landing + Vec3::Z * SKY_CHECK + from * (SKY_CHECK * SLANT);
    let side = Vec3::Z.cross(from).normalize_or(Vec3::Y);
    let mut segments = vec![(path_start, path_end), up(landing)];
    for d in [from, -from, side, -side] {
        segments.push(up(landing + d * POD_RADIUS));
    }
    segments
}

// ---- the timeline

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    Fall,
    Settle,
    Open,
    Linger,
    Sink,
    Done,
}

/// The phase `t` s after the start, and how far into it (0–1).
pub fn phase_at(t: f32) -> (Phase, f32) {
    let mut start = 0.0;
    for (phase, length) in [
        (Phase::Fall, FALL),
        (Phase::Settle, SETTLE),
        (Phase::Open, OPEN),
        (Phase::Linger, LINGER),
        (Phase::Sink, SINK),
    ] {
        if t < start + length {
            return (phase, ((t - start) / length).clamp(0.0, 1.0));
        }
        start += length;
    }
    (Phase::Done, 1.0)
}

fn smoothstep(x: f32) -> f32 {
    let x = x.clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}

/// The pod `t` s after it started.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Pose {
    /// From the landing point to the pod's floor.
    pub offset: Vec3,
    /// The pod's turn: upright facing `facing` on the ground, leaning
    /// along its fall in the air.
    pub rotation: Quat,
    /// The door's swing, 0 shut to 1 open (a ramp).
    pub door: f32,
    /// How hot its heat shield glows (0–1): the fall heats it, it cools on
    /// the ground.
    pub heat: f32,
    /// The trail behind it (0–1).
    pub trail: f32,
    /// Seconds since the impact, once it happened.
    pub since_impact: Option<f32>,
}

/// `facing`: the yaw (radians around Z) its door faces on the ground.
pub fn pose(t: f32, from: Vec3, facing: f32) -> Pose {
    let (phase, p) = phase_at(t);
    let upright = Quat::from_rotation_z(facing);
    let since_impact = (t >= FALL).then_some(t - FALL);
    let cooling = since_impact.map_or(1.0, |s| (1.0 - s / (SETTLE + OPEN + LINGER)).max(0.0));
    match phase {
        Phase::Fall => {
            // a constant speed then a push: the distance covered goes from
            // 0 to 1, its speed never falling
            let s = FALL_LINEAR * p + (1.0 - FALL_LINEAR) * p * p;
            let left = 1.0 - s;
            let offset = Vec3::Z * (DROP_HEIGHT * left) + from * (DROP_HEIGHT * SLANT * left);
            // leaning along the path: its top toward where it comes from
            let path = (Vec3::Z + from * SLANT).normalize();
            let lean = Quat::from_rotation_arc(Vec3::Z, path);
            Pose {
                offset,
                rotation: lean * upright,
                door: 0.0,
                heat: 1.0,
                trail: 1.0,
                since_impact,
            }
        }
        Phase::Settle => {
            // driven in, then back up: a quick damped bounce
            let dip = -BOUNCE * (std::f32::consts::PI * p * 2.0).sin() * (1.0 - p);
            Pose {
                offset: Vec3::Z * dip,
                rotation: upright,
                door: 0.0,
                heat: cooling,
                trail: (1.0 - p * 3.0).max(0.0),
                since_impact,
            }
        }
        Phase::Open | Phase::Linger => {
            // the door eases down and settles with a small rebound
            let door = if phase == Phase::Open {
                let e = smoothstep(p);
                e + 0.06 * (std::f32::consts::PI * p).sin() * p
            } else {
                1.0
            };
            Pose {
                offset: Vec3::ZERO,
                rotation: upright,
                door: door.min(1.03),
                heat: cooling,
                trail: 0.0,
                since_impact,
            }
        }
        Phase::Sink | Phase::Done => Pose {
            offset: -Vec3::Z * (SINK_DEPTH * smoothstep(p)),
            rotation: upright,
            door: 1.0,
            heat: 0.0,
            trail: 0.0,
            since_impact,
        },
    }
}

/// The view's shake after the impact: an offset (right, up) in metres
/// `since_impact` s after it, `None` once it is over. Short and small, a
/// thump rather than an earthquake.
pub fn impact_shake(since_impact: f32) -> Option<(f32, f32)> {
    const LENGTH: f32 = 0.45;
    const AMPLITUDE: f32 = 0.05;
    if !(0.0..LENGTH).contains(&since_impact) {
        return None;
    }
    let left = 1.0 - since_impact / LENGTH;
    let a = AMPLITUDE * left * left;
    let w = std::f32::consts::TAU * since_impact;
    Some((a * 0.4 * (w * 17.0).sin(), a * (w * 23.0).cos()))
}

/// What the drawer gets each frame.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Frame {
    pub landing: Vec3,
    /// The horizontal direction it came from.
    pub from: Vec3,
    pub pose: Pose,
}

/// The pod at `site`, `t` s after its start: its door faces back along
/// the fall, toward the camera.
pub fn frame(site: &Site, t: f32) -> Frame {
    let facing = (-site.from).y.atan2((-site.from).x);
    Frame {
        landing: site.landing,
        from: site.from,
        pose: pose(t, site.from, facing),
    }
}

/// Its name in the setting and `AURORA_ARRIVAL_EFFECT`.
pub const ID: &str = "drop-pod";

/// Its line in `arrival::EFFECTS`.
pub const ENTRY: Entry = Entry {
    id: ID,
    aliases: &["pod"],
    label: || aurora_i18n::tr!("ui-options-fun-arrival-drop-pod"),
    help: || aurora_i18n::tr!("ui-options-fun-arrival-drop-pod-help"),
    script: &DropPod,
};

pub struct DropPod;

impl Script for DropPod {
    fn fits(&self, site: &Site, probe: &dyn Probe) -> bool {
        site.grounded() && !sky_segments(site.landing, site.from).into_iter().any(|(a, b)| probe.roofed(a, b))
    }

    fn reveal_at(&self) -> f32 {
        REVEAL
    }

    fn length(&self) -> f32 {
        TOTAL
    }

    fn show(&self, site: &Site, t: f32) -> Show {
        Show::DropPod(frame(site, t))
    }

    fn shake(&self, t: f32) -> Option<(f32, f32)> {
        impact_shake(t - FALL)
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::{Scene, open};
    use super::*;

    #[test]
    fn a_pod_needs_ground_under_the_feet_and_an_open_sky() {
        let site = open().site.expect("a site");
        assert!(DropPod.fits(&site, &open()));
        assert!(!DropPod.fits(&site, &Scene { roof: true, ..open() }), "under a roof, a tree");
        for gap in [Some(3.0), None] {
            let flying = Site { ground_gap: gap, ..site };
            assert!(!DropPod.fits(&flying, &open()), "flying, or falling from a height");
        }
    }

    #[test]
    fn the_sky_test_covers_the_slanted_path_and_the_pods_rim_above_its_top() {
        let landing = Vec3::new(10.0, 20.0, 30.0);
        let segments = sky_segments(landing, Vec3::X);
        assert_eq!(segments.len(), 6);
        for (a, b) in &segments {
            assert!(
                a.z >= landing.z + POD_HEIGHT && (b.z - landing.z - SKY_CHECK).abs() < 1e-4,
                "{a} {b}"
            );
        }
        // the path leans toward where the pod comes from, as the fall does
        let (a, b) = segments[0];
        assert!(b.x - a.x > 10.0 && (b.y - a.y).abs() < 1e-4);
        let start = landing + Vec3::Z * DROP_HEIGHT + Vec3::X * (DROP_HEIGHT * SLANT);
        let along = (b - a).normalize().dot((start - landing).normalize());
        assert!(along > 0.9999, "{along}");
    }

    #[test]
    fn the_phases_follow_each_other_and_end() {
        assert_eq!(phase_at(0.0).0, Phase::Fall);
        assert_eq!(phase_at(FALL + 0.01).0, Phase::Settle);
        assert_eq!(phase_at(FALL + SETTLE + 0.01).0, Phase::Open);
        assert_eq!(phase_at(FALL + SETTLE + OPEN + 0.01).0, Phase::Linger);
        assert_eq!(phase_at(TOTAL - 0.01).0, Phase::Sink);
        assert_eq!(phase_at(TOTAL), (Phase::Done, 1.0));
    }

    #[test]
    fn the_fall_only_gets_faster_and_lands_on_the_point() {
        let mut last_height = f32::MAX;
        let mut last_speed = 0.0;
        for i in 0..=100 {
            let t = FALL * i as f32 / 100.0;
            let h = pose(t, Vec3::X, 0.0).offset.z;
            if i > 0 {
                let speed = last_height - h;
                assert!(speed >= last_speed - 1e-4, "slower at {t}");
                last_speed = speed;
            }
            last_height = h;
        }
        assert!((pose(0.0, Vec3::X, 0.0).offset - (Vec3::Z * DROP_HEIGHT + Vec3::X * DROP_HEIGHT * SLANT)).length() < 1e-3);
        assert!(pose(FALL, Vec3::X, 0.0).offset.length() < 1e-3);
        // shut while it falls, open on the ground, gone at the end
        assert_eq!(pose(FALL * 0.5, Vec3::X, 0.0).door, 0.0);
        assert_eq!(pose(FALL + SETTLE + OPEN + 0.1, Vec3::X, 0.0).door, 1.0);
        assert!(pose(TOTAL, Vec3::X, 0.0).offset.z <= -POD_HEIGHT);
    }

    #[test]
    fn the_shake_is_small_short_and_only_after_the_impact() {
        let (x, y) = DropPod.shake(FALL + 0.01).expect("a shake just after the impact");
        assert!(x.abs() <= 0.05 && y.abs() <= 0.05);
        assert!(DropPod.shake(FALL * 0.5).is_none(), "not while it falls");
        assert!(DropPod.shake(FALL + 0.5).is_none(), "over");
    }

    #[test]
    fn its_door_faces_the_camera() {
        let site = open().site.expect("a site");
        // from +X (beyond the landing point): the door looks back toward -X
        let f = frame(&site, FALL + SETTLE);
        let door = f.pose.rotation * Vec3::X;
        assert!((door - -Vec3::X).length() < 1e-4, "{door}");
    }
}

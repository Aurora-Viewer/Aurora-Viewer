//! What moves near a still surface, for the histories of the traced
//! indirect light (rt_shadows.rs `Gi`, shaders/rt_gi.wgsl `movers_fresh`).
//! A thing that moves lights what it passes and hides the sky from it, and
//! a still floor kept half a second of both: a vehicle drew two bright
//! streaks of its ground's colour behind it, and a dark one between them
//! (a grid report, 2026-12-21; `AURORA_DEMO_PARKED=solid,round,drive=3`).
//! A lamp that moves shortens that history by its step over its distance
//! (`lamps_fresh`). So does a thing, by as much of the view of a place as
//! it fills: NVIDIA's guide to its denoisers asks for the same of an
//! application, a confidence in the history that falls where the light
//! changes, rather than an anti-lag that must tell a change from noise.
//!
//! The parts of one thing (a vehicle is a hundred prims) move as one rigid
//! body: they are one box, laid along its way.

use glam::{Mat4, Vec2, Vec3};

use crate::rt_shadows::Motion;

/// The most things that move a frame carries (rt_gi.wgsl `MOVERS`).
pub(crate) const MAX_MOVERS: usize = 8;
/// The vectors of each in the pass's parameters ([`Movers::table`]).
pub(crate) const MOVER_VECTORS: usize = 3;
/// The things told apart before the most prominent are kept.
const CANDIDATES: usize = 32;
/// A step a frame under this (m) changes no light the history cannot
/// follow.
const LEAST_STEP: f32 = 2.0e-4;
/// Parts further apart than this (m) are not one thing, though they move
/// as one.
const APART: f32 = 0.5;

/// Corners of the box a face's model lays in the world (prims and meshes
/// are a metre a side in their own space).
fn corners(model: &Mat4) -> [Vec3; 8] {
    std::array::from_fn(|i| {
        let side = |bit: usize| if i >> bit & 1 == 0 { -0.5 } else { 0.5 };
        model.transform_point3(Vec3::new(side(0), side(1), side(2)))
    })
}

/// One thing that moves: its box in axes laid along its way (x along, y
/// across, z up).
#[derive(Clone, Copy, Debug)]
struct Mover {
    motion: Motion,
    way: Vec2,
    lo: Vec3,
    hi: Vec3,
    step: f32,
}

impl Mover {
    fn turned(way: Vec2, p: Vec3) -> Vec3 {
        Vec3::new(way.dot(p.truncate()), way.perp_dot(p.truncate()), p.z)
    }

    fn new(motion: Motion, step: Vec3, points: &[Vec3]) -> Self {
        let way = step.truncate().normalize_or(Vec2::X);
        let mut mover = Self {
            motion,
            way,
            lo: Vec3::INFINITY,
            hi: Vec3::NEG_INFINITY,
            step: 0.0,
        };
        mover.take(step.length(), points);
        mover
    }

    fn take(&mut self, step: f32, points: &[Vec3]) {
        for &p in points {
            let p = Self::turned(self.way, p);
            self.lo = self.lo.min(p);
            self.hi = self.hi.max(p);
        }
        self.step = self.step.max(step);
    }

    /// Whether a part at `centre` that came from `came` further moves as
    /// this thing does, and touches it or nearly.
    fn holds(&self, centre: Vec3, came: Vec3, points: &[Vec3]) -> bool {
        let as_one = self.motion.came_from(centre);
        if as_one.distance(came) > 1.0e-3 + 0.05 * came.length() {
            return false;
        }
        let (mut lo, mut hi) = (Vec3::INFINITY, Vec3::NEG_INFINITY);
        for &p in points {
            let p = Self::turned(self.way, p);
            lo = lo.min(p);
            hi = hi.max(p);
        }
        (lo - self.hi).max(self.lo - hi).max(Vec3::ZERO).length() <= APART
    }

    fn half(&self) -> Vec3 {
        0.5 * (self.hi - self.lo)
    }

    fn centre(&self) -> Vec3 {
        let c = 0.5 * (self.lo + self.hi);
        (self.way * c.x + self.way.perp() * c.y).extend(c.z)
    }

    /// The radius of a disc as large as its faces are on average.
    fn radius(&self) -> f32 {
        let h = self.half();
        (4.0 / (3.0 * std::f32::consts::PI) * (h.x * h.y + h.y * h.z + h.z * h.x)).sqrt()
    }
}

/// The things that move this frame.
#[derive(Clone, Debug, Default)]
pub(crate) struct Movers {
    found: Vec<Mover>,
}

impl Movers {
    pub(crate) fn clear(&mut self) {
        self.found.clear();
    }

    /// A placed face, by its model.
    pub(crate) fn face(&mut self, model: &Mat4, motion: Motion) {
        self.part(model.w_axis.truncate(), &corners(model), motion);
    }

    /// An avatar or an animated object that stands at `at`, `radius` around
    /// it: a figure, upright, a third as wide as it is tall.
    pub(crate) fn figure(&mut self, at: Vec3, radius: f32, motion: Motion) {
        let half = radius * Vec3::new(0.3, 0.3, 0.9);
        self.part(at, &[at - half, at + half], motion);
    }

    fn part(&mut self, centre: Vec3, points: &[Vec3], motion: Motion) {
        // (one that just came among those that move has no step yet)
        if !motion.known() || !points.iter().all(|p| p.is_finite()) {
            return;
        }
        let came = motion.came_from(centre);
        if came.length() < LEAST_STEP {
            return;
        }
        if let Some(mover) = self.found.iter_mut().find(|m| m.holds(centre, came, points)) {
            mover.take(came.length(), points);
        } else if self.found.len() < CANDIDATES {
            self.found.push(Mover::new(motion, -came, points));
        }
    }

    /// The most prominent of them from `eye`, as rt_gi.wgsl reads them:
    /// (the box's middle, the step a frame), (its half sizes along its way,
    /// across and up, its radius), (its way); and how many.
    pub(crate) fn table(&mut self, eye: Vec3) -> ([[f32; 4]; MAX_MOVERS * MOVER_VECTORS], usize) {
        let prominence = |m: &Mover| m.radius() / m.centre().distance(eye).max(1.0);
        self.found.sort_by(|a, b| prominence(b).total_cmp(&prominence(a)));
        let mut table = [[0.0; 4]; MAX_MOVERS * MOVER_VECTORS];
        let count = self.found.len().min(MAX_MOVERS);
        for (m, row) in self.found.iter().zip(table.as_chunks_mut::<MOVER_VECTORS>().0) {
            row[0] = m.centre().extend(m.step).to_array();
            row[1] = m.half().extend(m.radius()).to_array();
            row[2] = [m.way.x, m.way.y, 0.0, 0.0];
        }
        (table, count)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use glam::Quat;

    const EYE: Vec3 = Vec3::new(100.0, 90.0, 24.0);

    fn placed(size: Vec3, turn: f32, at: Vec3) -> Mat4 {
        Mat4::from_scale_rotation_translation(size, Quat::from_rotation_z(turn), at)
    }

    /// rt_gi.wgsl `movers_fresh`, its twin.
    fn fresh(table: &[[f32; 4]], count: usize, p: Vec3, slowest: f32) -> f32 {
        const LAG: f32 = 0.05;
        const NEAR: f32 = 0.25;
        let mut fresh = 0.0;
        for row in table.as_chunks::<MOVER_VECTORS>().0.iter().take(count) {
            let d = p - Vec3::from_slice(&row[0]);
            let q = Vec3::new(row[2][0] * d.x + row[2][1] * d.y, row[2][0] * d.y - row[2][1] * d.x, d.z);
            let near = (q.abs() - Vec3::from_slice(&row[1])).max(Vec3::ZERO).length();
            let share = (row[1][3] / (row[1][3] + near)).powi(2);
            fresh += share * row[0][3] / (LAG * near.max(NEAR));
        }
        fresh.clamp(slowest, 1.0)
    }

    #[test]
    fn rt_movers_the_shader_reads_what_the_table_holds() {
        let gi = include_str!("shaders/rt_gi.wgsl").replace("\r\n", "\n");
        for line in [
            "const MOVERS: u32 = 8u;",
            "    movers: array<vec4<f32>, 3u * MOVERS>,",
            "const MOVER_LAG: f32 = 0.05;",
            "const MOVER_NEAR: f32 = 0.25;",
            "        let near = length(max(abs(q) - size.xyz, vec3<f32>(0.0)));",
            "        let share = size.w / (size.w + near);",
            "        fresh += share * share * at.w / (MOVER_LAG * max(near, MOVER_NEAR));",
            "    return clamp(fresh, slowest, 1.0);",
            // a still surface's light, and its share of the sky
            "        if (!back.moving && part(PART_WAKE)) {\n            most = 1.0 / movers_fresh(world, 1.0 / most);",
            "    if (part(PART_WAKE) && !sky_start.truth && !sky_start.back.moving && params.changes.w > 0.5) {",
        ] {
            assert!(gi.contains(line), "{line}");
        }
        assert_eq!((MAX_MOVERS, MOVER_VECTORS), (8, 3));
    }

    /// A thing that moves hides the sky as it does at rest: the floor under a
    /// vehicle was dark while it stood and light from its first step. Only
    /// what is placed does: an avatar hides none, moving or not.
    #[test]
    fn rt_movers_hide_the_sky_as_they_do_at_rest() {
        let gi = include_str!("shaders/rt_gi.wgsl").replace("\r\n", "\n");
        let common = include_str!("shaders/rt_common.wgsl").replace("\r\n", "\n");
        assert!(common.contains("const PLACED: u32 = 8u;"));
        assert_eq!(crate::rt_shadows::PLACED, 8);
        let body = |name: &str| {
            let rest = gi.split(name).nth(1).expect("the function");
            rest.split("\n}\n").next().expect("its body").to_string()
        };
        assert!(body("fn placed_hit(").contains("RayDesc(ray_flags, PLACED, 0.0, params.mode.x, origin, dir)"));
        // the probes above a vehicle, or inside it, do not light what is under
        assert!(gi.contains("if (!blocked && nears_mover && p.reach > 1e-3) {\n"));
        assert!(gi.contains("let nears_mover = params.mode.y > 1.5 && posed && part(PART_WAKE)\n"));
        assert!(gi.contains("RayDesc(RAY_FLAG_TERMINATE_ON_FIRST_HIT, PLACED, 0.0, p.reach, p.position, toward)"));
        // (no ray more where nothing placed moves)
        assert!(body("fn placed_hit(").contains("if (params.mode.y < 1.5 || !posed_traced() || !part(PART_WAKE)) {"));
        for asks in ["fn sky_seen(", "fn open_seen("] {
            assert!(body(asks).contains("placed_hit(origin, dir, "), "{asks}");
        }
        assert!(gi.contains("missed = missed && !(on_avatar && ray == 0u && leg == 0u && is_placed(record) && part(PART_WAKE));"));
    }

    // The ground a wheel has just uncovered begins with a ray or two: beside
    // what still moves, no more than a seventeenth of what it shows is last
    // frame's, however short its history. A history as long as a reset's, or
    // nothing near enough to matter, traces nothing more.
    #[test]
    fn rt_movers_leave_no_dark_spot_behind_a_wheel_gpu() {
        let gi = include_str!("shaders/rt_gi.wgsl").replace("\r\n", "\n");
        let own = |name: &str| crate::blend_tests::shader_function(&gi, name, &[]);
        assert_eq!(own("gi_sky_start").matches("beside_mover(had.").count(), 2);
        let rule = |out: &str| {
            format!(
                "const RESET_RAYS: u32 = 16u;\n{}fn rule(v: vec4<f32>) -> f32 {{ return beside_mover(v.x, v.y).{out}; }}",
                own("beside_mover")
            )
        };
        assert!(gi.contains("const RESET_RAYS: u32 = 16u;"));
        let cases: Vec<[f32; 4]> = [1.0, 0.5, 0.06, 1.0 / 32.0]
            .iter()
            .flat_map(|fresh| [0.0, 1.0, 2.0, 5.0, 16.0, 32.0].map(|had| [had, *fresh, 0.0, 0.0]))
            .collect();
        let (Some(kept), Some(again)) = (
            crate::blend_tests::evaluate(&rule("x"), &cases),
            crate::blend_tests::evaluate(&rule("y"), &cases),
        ) else {
            return;
        };
        for ((case, kept), again) in cases.iter().zip(&kept).zip(&again) {
            let [had, fresh, ..] = *case;
            assert!(*kept <= had && *again <= 15.0, "{had} rays, {fresh}: {kept} kept, {again} again");
            if fresh == 1.0 {
                assert!(kept / (kept + 1.0 + again) < 0.06, "{had} rays: {kept} kept, {again} again");
            }
            if fresh * 17.0 <= 1.0 {
                assert_eq!(*again, 0.0, "{had} rays, {fresh}");
            }
        }
    }

    // Ray Reconstruction keeps what a place showed: still ground came out
    // dark behind a vehicle that had just stood over it, though the picture
    // it is given was right (twelve levels of 255 at 3 m/s). It is asked to
    // follow this frame there, on the ground under the thing and beside it,
    // and nowhere else: not on the thing, whose light goes along with it,
    // not far from it, and not where nothing moves.
    #[test]
    fn rt_movers_ask_ray_reconstruction_to_follow_the_ground_beside_them_gpu() {
        let source = include_str!("shaders/dlss_follow.wgsl").replace("\r\n", "\n");
        let hub = Vec3::new(120.0, 80.0, 23.0);
        let then = placed(Vec3::new(5.0, 2.2, 2.2), 0.0, hub);
        let now = Mat4::from_translation(Vec3::X * 0.05) * then;
        let mut movers = Movers::default();
        movers.face(&now, Motion::between(&then, &now));
        let (table, count) = movers.table(EYE);
        assert_eq!(count, 1);
        let rows: Vec<String> = table
            .iter()
            .map(|r| format!("vec4<f32>({:?}, {:?}, {:?}, {:?})", r[0], r[1], r[2], r[3]))
            .collect();
        let consts: String = source
            .lines()
            .filter(|l| l.starts_with("const "))
            .map(|l| format!("{l}\n"))
            .collect();
        let rule = |count: usize| {
            format!(
                "{consts}struct U {{ movers: array<vec4<f32>, {}>, count: f32 }};\nvar<private> u: U = U(array<vec4<f32>, {}>({}), {count}.0);\n{}fn rule(v: vec4<f32>) -> f32 {{ return follow(v.xyz, v.w > 0.5); }}",
                rows.len(),
                rows.len(),
                rows.join(", "),
                crate::blend_tests::shader_function(&source, "follow", &[])
            )
        };
        let at = |x: f32, z: f32, moving: f32| [hub.x + 0.05 + x, hub.y, hub.z + z, moving];
        let cases = [
            at(-2.8, -1.1, 0.0),
            at(0.0, -1.1, 0.0),
            at(-2.5, 0.0, 0.0),
            at(-2.8, -1.1, 1.0),
            at(-8.0, -1.1, 0.0),
            at(-60.0, -1.1, 0.0),
        ];
        let (Some(asked), Some(none)) = (
            crate::blend_tests::evaluate(&rule(count), &cases),
            crate::blend_tests::evaluate(&rule(0), &cases),
        ) else {
            return;
        };
        assert!(asked[0] > 5.0 && asked[1] > 5.0, "behind it and under it: {asked:?}");
        assert_eq!((asked[2], asked[3]), (0.0, 0.0), "on it: {asked:?}");
        assert!(asked[4] < 0.5 && asked[5] < 0.01, "far from it: {asked:?}");
        assert_eq!(none, vec![0.0; cases.len()]);
    }

    // The mask is the traced light's own rule (rt_gi.wgsl `movers_fresh`),
    // drawn and handed over only in a frame where something moves, to the
    // one model that reads it.
    #[test]
    fn rt_movers_mask_is_the_traced_lights_rule() {
        let text = |s: &str| s.replace("\r\n", "\n");
        let (mask, gi) = (
            text(include_str!("shaders/dlss_follow.wgsl")),
            text(include_str!("shaders/rt_gi.wgsl")),
        );
        for line in [
            "const MOVER_LAG: f32 = 0.05;",
            "const MOVER_NEAR: f32 = 0.25;",
            "let near = length(max(abs(q) - size.xyz, vec3<f32>(0.0)));",
            "fresh += share * share * at.w / (MOVER_LAG * max(near, MOVER_NEAR));",
        ] {
            assert!(mask.contains(line) && gi.contains(line), "{line}");
        }
        assert!(mask.contains(&format!("movers: array<vec4<f32>, {}>,", MAX_MOVERS * MOVER_VECTORS)));
        let dlss = text(include_str!("dlss.rs"));
        assert!(dlss.contains("(f.movers.1 > 0 && follows(self.shape.rr_preset)).then_some(follow)"));
        assert!(dlss.contains("        matches!(preset, 0 | 6)\n"));
        assert!(text(include_str!("renderer.rs")).contains("Some(rt) if self.rt_now && !crate::rt_shadows::ab_wake_off() => rt.movers(),"));
    }

    /// The parts of a vehicle that drives and turns are one box along its
    /// way; one that stands beside it is none, nor is another going by.
    #[test]
    fn rt_movers_a_vehicle_is_one_box() {
        let hub = Vec3::new(120.0, 80.0, 23.0);
        let go = |step: f32, turn: f32| {
            Mat4::from_translation(hub + Vec3::X * step) * Mat4::from_rotation_z(turn) * Mat4::from_translation(-hub)
        };
        let mut movers = Movers::default();
        let parts = [
            placed(Vec3::new(5.0, 2.0, 1.8), 0.0, hub),
            placed(Vec3::splat(0.6), 0.0, hub + Vec3::new(1.7, 0.85, -1.0)),
            placed(Vec3::splat(0.6), 0.0, hub + Vec3::new(-1.7, -0.85, -1.0)),
        ];
        for then in parts {
            let now = go(0.05, 0.01) * then;
            movers.face(&now, Motion::between(&then, &now));
        }
        let still = placed(Vec3::ONE, 0.3, hub + Vec3::Y * 3.0);
        movers.face(&still, Motion::between(&still, &still));
        movers.face(&still, Motion::UNKNOWN);
        let (table, count) = movers.table(EYE);
        assert_eq!(count, 1, "{movers:?}");
        let half = Vec3::from_slice(&table[1]);
        assert!(half.distance(Vec3::new(2.5, 1.15, 1.1)) < 0.12, "{half}");
        assert!((0.049..0.08).contains(&table[0][3]), "{}", table[0][3]);

        let then = placed(Vec3::ONE, 0.0, hub + Vec3::Y * 2.0);
        let now = Mat4::from_translation(Vec3::NEG_X * 0.05) * then;
        movers.face(&now, Motion::between(&then, &now));
        assert_eq!(movers.table(EYE).1, 2);
        movers.clear();
        assert_eq!(movers.table(EYE).1, 0);
    }

    /// A box laid along its way, whatever way it goes, and the nearest ones
    /// kept of a crowd.
    #[test]
    fn rt_movers_the_box_follows_its_way() {
        for turn in [0.0f32, 0.7, 2.0, -1.3] {
            let way = Vec3::new(turn.cos(), turn.sin(), 0.0);
            let then = placed(Vec3::new(5.0, 2.0, 1.8), turn, Vec3::new(40.0, 50.0, 23.0));
            let now = Mat4::from_translation(way * 0.05) * then;
            let mut movers = Movers::default();
            movers.face(&now, Motion::between(&then, &now));
            let (table, _) = movers.table(EYE);
            assert!(Vec3::from_slice(&table[1]).distance(Vec3::new(2.5, 1.0, 0.9)) < 2e-3);
            assert!(Vec3::from_slice(&table[0]).distance(now.w_axis.truncate()) < 2e-3);
            assert!((table[2][0] - way.x).abs() < 1e-2 && (table[2][1] - way.y).abs() < 1e-2);
        }
        let mut movers = Movers::default();
        for n in 0..20 {
            let then = EYE + Vec3::X * (60.0 - 3.0 * n as f32);
            let now = then + Vec3::Y * 0.03;
            let motion = Motion::between(&Mat4::from_translation(then), &Mat4::from_translation(now));
            movers.figure(now, 1.1, motion);
        }
        let (table, count) = movers.table(EYE);
        assert_eq!(count, MAX_MOVERS);
        assert!(table.chunks(MOVER_VECTORS).all(|row| row[0][0] - EYE.x < 25.0));
    }

    /// rt_reflect.wgsl `movers_frames`, its twin: the frames while an end
    /// of it goes by, and while the last few disagree with the rest.
    fn frames(table: &[[f32; 4]], count: usize, p: Vec3, dir: Vec3, spread: f32, longest: f32) -> [f32; 2] {
        const DRIFT: f32 = 2.0;
        const CONE: f32 = 2.0;
        let mut most = [longest; 2];
        for row in table.as_chunks::<MOVER_VECTORS>().0.iter().take(count) {
            let way = Vec2::new(row[2][0], row[2][1]);
            let turned = |v: Vec3| Vec3::new(way.dot(v.truncate()), way.perp_dot(v.truncate()), v.z);
            let (o, r) = (turned(p - Vec3::from_slice(&row[0])), turned(dir));
            let (step, half) = (row[0][3], Vec3::from_slice(&row[1]));
            let mut t = (-o).dot(r).max(0.0);
            for _ in 0..3 {
                t = ((o + r * t).clamp(-half, half) - o).dot(r).max(0.0);
            }
            let q = o + r * t;
            let wide = CONE * spread * t + step;
            if q.distance(q.clamp(-half, half)) < wide {
                let near = (o.abs() - half).max(Vec3::ZERO).length();
                let few = DRIFT * spread * near.max(0.05) / step;
                most[1] = most[1].min(few);
                if q.x.abs() > half.x - wide {
                    most[0] = most[0].min(few);
                }
            }
        }
        most
    }

    /// What a polished floor shows of a vehicle that goes by goes with it:
    /// kept as long as a still room's, its reflection lay behind it as a
    /// dark smear. A floor that shows none of it keeps its history.
    #[test]
    fn rt_movers_a_reflection_goes_with_what_it_shows() {
        let then = placed(Vec3::new(5.0, 2.0, 1.8), 0.0, Vec3::new(0.0, 0.0, 1.2));
        let now = Mat4::from_translation(Vec3::X * 0.05) * then;
        let mut movers = Movers::default();
        movers.face(&now, Motion::between(&then, &now));
        let (table, count) = movers.table(EYE);
        // the eye stands beside it, 6 m off, and looks at the floor
        let kept = |x: f32, y: f32, spread: f32| {
            let floor = Vec3::new(x, y, 0.0);
            let eye = Vec3::new(0.0, -7.0, 1.8);
            let dir = (floor - eye) * Vec3::new(1.0, 1.0, -1.0);
            frames(&table, count, floor, dir.normalize(), spread, 32.0)
        };
        // beside its middle the floor shows the same of it from frame to
        // frame: cut only if it does not, and later on a rougher floor
        let ([cut, smooth], [_, rough]) = (kept(0.0, -2.0, 0.12), kept(0.0, -2.0, 0.25));
        assert_eq!(cut, 32.0);
        assert!((3.0..9.0).contains(&smooth), "{smooth}");
        assert!(rough > 1.8 * smooth, "{rough}");
        // its front and its rear going by change what it shows
        for x in [-2.3, 2.3] {
            assert!(kept(x, -1.5, 0.12)[0] < 9.0, "{:?}", kept(x, -1.5, 0.12));
        }
        // where it was long ago or is yet to come, and the floor in front
        // of the eye, which shows the sky over it
        for (x, y) in [(-9.0, -1.5), (9.0, -1.5), (0.0, -6.5)] {
            assert_eq!(kept(x, y, 0.12), [32.0; 2]);
        }
        assert_eq!(frames(&table, 0, Vec3::ZERO, Vec3::Z, 0.12, 32.0), [32.0; 2]);

        let reflect = include_str!("shaders/rt_reflect.wgsl").replace("\r\n", "\n");
        for line in [
            "    movers: array<vec4<f32>, 3u * MOVERS>,",
            "const MOVER_CONE: f32 = 2.0;",
            "        let wide = MOVER_CONE * spread * t + at.w;",
            "        if (distance(q, clamp(q, -size.xyz, size.xyz)) < wide) {",
            "            let few = GLOSS_DRIFT * spread * max(near, 0.05) / at.w;",
            "            most.y = min(most.y, few);",
            "            if (abs(q.x) > size.x - wide) {",
            "        let goes = movers_frames(world, reflect(-v, n), alpha, most);",
            "        most = min(most, goes.x);",
            // no fewer between its ends than a moving face keeps: two
            // frames there were grain under it
            "        short = min(max(goes.y, GLOSS_HISTORY_MOVING), most);",
            "        most = min(most, settled_frames(slow, fast, sigma, most, short));",
        ] {
            assert!(reflect.contains(line), "{line}");
        }
    }

    /// The rear of a vehicle that has gone by leaves its reflection at once
    /// in a polished floor, whose history grows long again behind it.
    #[test]
    fn rt_movers_no_reflection_stays_behind_a_vehicle() {
        let size = Vec3::new(5.0, 2.0, 1.8);
        let (floor, eye) = (Vec3::new(0.0, -1.6, 0.0), Vec3::new(0.0, -7.0, 1.8));
        let dir = ((floor - eye) * Vec3::new(1.0, 1.0, -1.0)).normalize();
        // to its side, 0.6 m off
        let far = 0.6 / dir.y;
        for (speed, spread) in [(3.0f32, 0.12f32), (3.0, 0.25), (8.0, 0.12)] {
            let step = speed / 60.0;
            let left = |new: bool| -> (f32, f32) {
                let (mut held, mut count, mut most) = (0.0f32, 32.0f32, 0.0f32);
                let mut x = -8.0f32;
                while x < 6.0 {
                    let then = placed(size, 0.0, Vec3::new(x, 0.0, 1.2));
                    x += step;
                    let now = placed(size, 0.0, Vec3::new(x, 0.0, 1.2));
                    let mut movers = Movers::default();
                    movers.face(&now, Motion::between(&then, &now));
                    let (table, held_by) = movers.table(eye);
                    let cut = frames(&table, held_by, floor, dir, spread, 32.0)[0];
                    count = (count + 1.0).min(if new { cut.max(2.0) } else { 32.0 });
                    // the share of its rays that meet the side
                    let shown = ((2.5 - x.abs()) / (2.0 * spread * far) + 0.5).clamp(0.0, 1.0);
                    held += (shown - held) / count;
                    // a tenth of a second after it is gone
                    if x > 2.5 + spread * far + 6.0 * step {
                        most = most.max(held - shown);
                    }
                }
                (most, count)
            };
            let (old, (new, count)) = (left(false).0, left(true));
            assert!(old > 0.5, "{speed} m/s, {spread}: {old}");
            // (what is left of it on a rough floor is within its blur)
            assert!(new < old / 3.0, "{speed} m/s, {spread}: {new} of {old}");
            assert!(count > 20.0, "{speed} m/s, {spread}: {count}");
        }
    }

    /// The light a vehicle's side sends to the floor beside it goes with
    /// it: half a second of history left a quarter of it and more on the
    /// floor it had passed.
    #[test]
    fn rt_movers_a_vehicles_light_goes_with_it() {
        const SLOWEST: f32 = 1.0 / 32.0;
        let size = Vec3::new(5.0, 2.0, 1.8);
        // what a floor `out` metres from the side at `along` from its
        // middle receives of it, one patch of the side at a time
        let lit = |along: f32, out: f32| -> f32 {
            let mut sum = 0.0;
            for i in 0..50 {
                for k in 0..18 {
                    let to = Vec3::new((i as f32 + 0.5) * 0.1 - 2.5 - along, out, (k as f32 + 0.5) * 0.1 + 0.3);
                    sum += 0.01 * to.z * out / (std::f32::consts::PI * to.length_squared().powi(2));
                }
            }
            sum
        };
        for (speed, out) in [(3.0f32, 0.5f32), (3.0, 1.0), (10.0, 0.5), (10.0, 1.5)] {
            let step = speed / 60.0;
            let left = |new: bool| -> f32 {
                let (mut held, mut most, mut frames) = (0.0f32, 0.0f32, 32.0f32);
                let mut x = -12.0f32;
                while x < 12.0 {
                    let then = placed(size, 0.0, Vec3::new(x, 0.0, 1.2));
                    x += step;
                    let now = placed(size, 0.0, Vec3::new(x, 0.0, 1.2));
                    let mut movers = Movers::default();
                    movers.face(&now, Motion::between(&then, &now));
                    let (table, count) = movers.table(Vec3::ZERO);
                    let floor = Vec3::new(0.0, 1.0 + out, 0.0);
                    let f = if new { fresh(&table, count, floor, SLOWEST) } else { SLOWEST };
                    frames = (frames + 1.0).min(1.0 / f);
                    let light = lit(-x, out);
                    held += (light - held) / frames;
                    // (behind it: its back end has passed)
                    if x > 3.0 {
                        most = most.max(held - light);
                    }
                }
                most / lit(0.0, out)
            };
            let (old, new) = (left(false), left(true));
            assert!(old > 0.25, "{speed} m/s at {out} m: {old}");
            assert!(new < 0.08, "{speed} m/s at {out} m: {new}, was {old}");
        }
        // nothing moves: the history is as it was
        assert_eq!(fresh(&[], 0, Vec3::ZERO, SLOWEST), SLOWEST);
    }
}

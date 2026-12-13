//! Local drape for a named skirt or dress. Reconstruct the garment in its
//! wearer's neutral pelvis frame, then animate a bounded tubular cloth mesh.
//! The draw keeps the actual folds, material boundaries and layers of the
//! garment. No change to the uploaded mesh or its animation bindings.
use super::anim::{self, Rig, SkeletonBase};
use super::{GeomKey, Scene, World, anchors};
use aurora_render::SkinBind;
use glam::{Mat4, Quat, Vec3};
use std::time::Instant;
use uuid::Uuid;

const COLS: usize = 16;
const ROWS: usize = 9;
const N: usize = COLS * ROWS;
const CAPS: usize = 8;
pub(super) const REST: usize = anim::ANCHOR_BASE + anim::ANCHORS;
pub(super) const FRAME: usize = 1 + N / 4 + CAPS / 2;
pub(super) const BLOCKS: usize = REST + 2 * FRAME;
const EMPTY: SkinBind = SkinBind {
    inverse_bind: [[0.0; 4]; 4],
    joint: [0; 4],
};

/// Measurements and the skinning pose are immutable until an outfit,
/// visible geometry or shape changes. Every material uses the same grid.
pub(super) struct Pattern {
    rest: Vec<SkinBind>,
    grid: Box<[Vec3; N]>,
    edges: Vec<Edge>,
    length: f32,
    sizes: Sizes,
    neutral: Body,
}

#[derive(Clone, Copy)]
struct Edge {
    a: usize,
    b: usize,
    length: f32,
    stiffness: f32,
}

#[derive(Clone, Copy)]
struct Sizes {
    thigh: f32,
    knee: f32,
    calf: f32,
    ankle: f32,
    pelvis: f32,
    seat: f32,
}

#[derive(Clone, Copy, Default)]
struct Capsule {
    a: Vec3,
    b: Vec3,
    r0: f32,
    r1: f32,
}

impl Capsule {
    fn at(self, p: Vec3) -> (Vec3, f32) {
        let axis = self.b - self.a;
        let t = ((p - self.a).dot(axis) / axis.length_squared().max(1e-8)).clamp(0.0, 1.0);
        (self.a + axis * t, self.r0 + t * (self.r1 - self.r0))
    }

    fn project(self, p: &mut Vec3, clearance: f32, outward: Vec3) {
        let (center, r) = self.at(*p);
        let d = *p - center;
        let radius = r + clearance;
        if d.length_squared() < radius * radius {
            // Near the axis an unsigned nearest point can eject a panel
            // between the thighs after a fast stride. Keep its outer side.
            // At first contact stay radial. Otherwise crossing the surface
            // by even a fraction of a millimeter can flip a panel across a leg.
            let t = ((0.65 - d.length() / radius) / 0.60).clamp(0.0, 1.0);
            let guide = t * t * (3.0 - 2.0 * t);
            let bias = guide * (0.15 * radius - d.dot(outward)).max(0.0);
            let unit = (d + outward * bias).normalize_or(outward);
            *p = center + unit * radius;
        }
    }
}

#[derive(Clone, Copy)]
struct Body([Capsule; CAPS]);

impl Body {
    fn from_joints(rig: &Rig, joint: impl Fn(usize) -> Vec3, sizes: Sizes) -> Option<Self> {
        let mut shapes = [Capsule::default(); CAPS];
        let point = |name: &str| {
            rig.names
                .get(name)
                .map(|&i| joint(i))
                .filter(|p| p.is_finite() && p.length_squared() < 9.0)
        };
        for (side, [hip, knee, ankle, foot]) in [
            ["mHipLeft", "mKneeLeft", "mAnkleLeft", "mFootLeft"],
            ["mHipRight", "mKneeRight", "mAnkleRight", "mFootRight"],
        ]
        .into_iter()
        .enumerate()
        {
            let (h, k, a) = (point(hip)?, point(knee)?, point(ankle)?);
            if h.distance(k) < 0.04 || k.distance(a) < 0.04 {
                return None;
            }
            let toe = point(foot).map_or(a, |f| a + (f - a) * 1.42);
            shapes[side] = Capsule {
                a: h,
                b: k,
                r0: sizes.thigh,
                r1: sizes.knee,
            };
            shapes[2 + side] = Capsule {
                a: k,
                b: a,
                r0: sizes.calf,
                r1: sizes.ankle,
            };
            shapes[4 + side] = Capsule {
                a,
                b: toe,
                r0: sizes.ankle,
                r1: sizes.ankle,
            };
        }
        let half = (shapes[0].a.y - shapes[1].a.y).abs() * 0.5;
        for (i, c, r, span) in [
            (6, point("PELVIS").unwrap_or(Vec3::new(0.0, 0.0, -0.02)), sizes.pelvis, 0.55),
            (7, point("BUTT").unwrap_or(Vec3::new(-0.06, 0.0, -0.10)), sizes.seat, 0.74),
        ] {
            let lateral = Vec3::Y * (half * span);
            shapes[i] = Capsule {
                a: c + lateral,
                b: c - lateral,
                r0: r,
                r1: r,
            };
        }
        Some(Self(shapes))
    }

    fn middle(&self, depth: f32, rest: &Self) -> Vec3 {
        let mid = |body: &Self, i: usize| (body.0[i].a + body.0[i + 1].a) * 0.5;
        let sample = |i| {
            let top = -mid(rest, i).z;
            let bottom = -mid(rest, i + 2).z;
            let t = ((depth - top) / (bottom - top).max(0.04)).clamp(0.0, 1.0);
            mid(self, i).lerp(mid(self, i + 2), t) - mid(rest, i).lerp(mid(rest, i + 2), t)
        };
        if depth <= -mid(rest, 2).z { sample(0) } else { sample(2) }
    }
}

fn column(p: Vec3) -> usize {
    let u = p.y.atan2(p.x) * (COLS as f32 / std::f32::consts::TAU);
    (u.round() as i32).rem_euclid(COLS as i32) as usize
}

fn direction(i: usize) -> Vec3 {
    let (y, x) = (std::f32::consts::TAU * (i % COLS) as f32 / COLS as f32).sin_cos();
    Vec3::new(x, y, 0.0)
}

fn percentile(samples: &mut [f32], fraction: f32, default: f32) -> f32 {
    if samples.is_empty() {
        return default;
    }
    let k = ((samples.len() - 1) as f32 * fraction) as usize;
    *samples.select_nth_unstable_by(k, f32::total_cmp).1
}

impl Pattern {
    fn fit(mut points: Vec<Vec3>, rest: Vec<SkinBind>, neutral: Body, sizes: Sizes) -> Option<Box<Self>> {
        if points.len() < 12 {
            return None;
        }
        let mut depths: Vec<_> = points.iter().map(|p| -p.z).collect();
        let length = percentile(&mut depths, 0.993, 0.0);
        if !(0.085..=1.48).contains(&length) {
            return None;
        }
        // Require fabric around the lower body, not an isolated ornament
        // on an otherwise fitted garment or a mesh whose name collided.
        let sectors = points.iter().filter(|p| p.z < -0.035).fold(0u32, |m, &p| m | 1 << column(p));
        if sectors.count_ones() < 5 {
            return None;
        }
        let step = length / (ROWS - 1) as f32;
        let mut samples: Vec<Vec<f32>> = (0..N).map(|_| Vec::new()).collect();
        for p in points.drain(..) {
            let row = ((-p.z / step).round() as usize).min(ROWS - 1);
            samples[row * COLS + column(p)].push(p.truncate().length());
        }
        // Interpolate gaps left by a slit or sparse triangulation. Never
        // weld the actual mesh or change the spacing of its layers.
        let radii: [f32; N] = std::array::from_fn(|i| percentile(&mut samples[i], 0.5, 0.0));
        let mut grid = Box::new([Vec3::ZERO; N]);
        for i in 0..N {
            let row = i / COLS;
            let col = i % COLS;
            let d = direction(col);
            let mut r = radii[i];
            if r == 0.0 {
                let above = (0..row).rev().find(|j| radii[j * COLS + col] > 0.0);
                let below = ((row + 1)..ROWS).find(|j| radii[j * COLS + col] > 0.0);
                r = match (above, below) {
                    (Some(a), Some(b)) => {
                        let t = (row - a) as f32 / (b - a) as f32;
                        radii[a * COLS + col] * (1.0 - t) + radii[b * COLS + col] * t
                    }
                    (Some(j), _) | (_, Some(j)) => radii[j * COLS + col],
                    _ => sizes.pelvis + 0.02 + 0.07 * d.y * d.y,
                };
            }
            grid[i] = d * r.clamp(0.055, 0.85) - Vec3::Z * (row as f32 * step);
        }
        let mut edges = Vec::with_capacity(N * 5);
        for i in 0..N {
            let next = i / COLS * COLS + (i + 1) % COLS;
            let mut join = |a: usize, b: usize, stiffness| {
                edges.push(Edge {
                    a,
                    b,
                    length: grid[a].distance(grid[b]),
                    stiffness,
                })
            };
            if i >= COLS {
                join(i - COLS, i, 0.88);
                join(i, next, 0.68);
                join(i - COLS, next, 0.30);
                join(next - COLS, i, 0.30);
            }
            if i >= 2 * COLS {
                join(i - 2 * COLS, i, 0.20);
            }
        }
        Some(Box::new(Self {
            rest,
            grid,
            edges,
            length,
            sizes,
            neutral,
        }))
    }
}

fn cloth_joint(name: &str) -> bool {
    matches!(
        name,
        "mPelvis"
            | "PELVIS"
            | "BUTT"
            | "BELLY"
            | "LOWER_BACK"
            | "mTorso"
            | "mSpine1"
            | "mSpine2"
            | "mHipLeft"
            | "mHipRight"
            | "mKneeLeft"
            | "mKneeRight"
            | "mAnkleLeft"
            | "mAnkleRight"
            | "L_UPPER_LEG"
            | "R_UPPER_LEG"
            | "L_LOWER_LEG"
            | "R_LOWER_LEG"
            | "mFootLeft"
            | "mFootRight"
            | "L_FOOT"
            | "R_FOOT"
    )
}

fn rigid_frame(m: Mat4) -> Option<(Quat, Vec3)> {
    let (_, rotation, pivot) = m.to_scale_rotation_translation();
    let rotation = rotation.normalize();
    (rotation.is_finite() && pivot.is_finite()).then_some((rotation, pivot))
}

impl Scene {
    /// Sample the picking copy on an outfit cache miss, never read the
    /// GPU back. A representative weighted joint estimates the section
    /// radii here. The shader uses each vertex's full neutral bind pose.
    pub(super) fn fit_cloth(&self, world: &World, base: &SkeletonBase, skirts: &[usize], members: &[usize]) -> Option<Box<Pattern>> {
        if skirts.is_empty() {
            return None;
        }
        let rig = &self.avatar_lib.rig;
        let bones = rig.world_with(&rig.local_rot, Vec3::ZERO, &base.local_pos, &base.scale);
        let (rot, origin) = rigid_frame(bones[rig.pelvis])?;
        let inv = Mat4::from_rotation_translation(rot, origin).inverse();
        let mut rest = vec![EMPTY; REST];
        for (j, m) in bones.iter().enumerate().take(anim::ANCHOR_BASE) {
            rest[j].inverse_bind = (inv * *m).to_cols_array_2d();
            rest[j].joint[0] = u32::from(cloth_joint(&rig.canonical_names[j]));
        }
        for (k, &point) in self.avatar_lib.anchor_points.iter().enumerate().take(anim::ANCHORS - 1) {
            if let Some(ap) = self.avatar_lib.attach_points.get(&point) {
                let (p, q) = ap.frame(ap.joint.and_then(|j| bones.get(j)).copied());
                rest[anim::ANCHOR_BASE + 1 + k].inverse_bind = (inv * Mat4::from_rotation_translation(q, p)).to_cols_array_2d();
            }
        }
        let local = |j: usize| inv.transform_point3(bones[j].w_axis.truncate());
        let scale = (local(*rig.names.get("mAnkleLeft")?).z.abs()).clamp(0.55, 1.6);
        let mut sizes = Sizes {
            thigh: 0.113 * scale,
            knee: 0.073 * scale,
            calf: 0.078 * scale,
            ankle: 0.050 * scale,
            pelvis: 0.125 * scale,
            seat: 0.108 * scale,
        };
        let reference = Body::from_joints(rig, local, sizes)?;
        let mut points = Vec::new();
        let mut widths: [Vec<f32>; 6] = Default::default();
        for &i in members {
            let (Some(g), Some(o)) = (self.gpu.get(i), world.objects.get(i)) else {
                continue;
            };
            if g.hud || o.is_avatar() {
                continue;
            }
            let skirt = skirts.contains(&i);
            let Some(key) = g.geom else { continue };
            let Some(geom) = self.geom_ready(&key) else { continue };
            let skin = match key {
                GeomKey::Mesh { id, .. } => self.meshes.meta(&id).and_then(|m| m.skin),
                _ => None,
            };
            let transform = if let Some(skin) = skin.filter(|s| !s.joint_names.is_empty()) {
                let mut sides = 0u8;
                let mut chosen = None;
                for bound in &geom.joint_bounds {
                    let j = bound.joint as usize;
                    let (Some(name), Some(&ib)) = (skin.joint_names.get(j), skin.inverse_bind.get(j)) else {
                        continue;
                    };
                    let (joint, bind) = rig.skin_bind(name, ib);
                    let name = rig.canonical_names[joint].as_str();
                    if !cloth_joint(name) {
                        continue;
                    }
                    sides |= match name {
                        "mHipLeft" | "L_UPPER_LEG" => 1,
                        "mHipRight" | "R_UPPER_LEG" => 2,
                        _ => 0,
                    };
                    let priority = match name {
                        "mPelvis" => 4,
                        "PELVIS" | "mTorso" => 3,
                        "mHipLeft" | "mHipRight" => 2,
                        _ => 1,
                    };
                    if chosen.is_none_or(|(old, _)| priority > old) {
                        chosen = Some((priority, inv * bones[joint] * bind));
                    }
                }
                // Reject shoes, tails, single accessories and upper bodies
                // when collecting lower-body measurements.
                if !skirt && (sides != 3 || Self::attachment_root(world, i).is_none_or(|r| r.pelvic || r.hair == Some(true))) {
                    continue;
                }
                let Some((_, m)) = chosen else { continue };
                m
            } else if skirt {
                let Some((anchor, p, q)) = anchors::anchored_or_moving(world, i, o, |_, _| Some(0), |_, _| None) else {
                    continue;
                };
                let Some(ap) = rest.get(anim::ANCHOR_BASE + anchor.slot as usize) else {
                    continue;
                };
                Mat4::from_cols_array_2d(&ap.inverse_bind) * Mat4::from_scale_rotation_translation(o.scale, q, p)
            } else {
                continue;
            };
            if !transform.is_finite() {
                continue;
            }
            for (fi, face) in geom.pick_faces.iter().enumerate() {
                let Some(face) = face else { continue };
                if !g.faces.is_empty()
                    && !g
                        .faces
                        .iter()
                        .any(|f| f.te_index as usize == fi && f.pass != super::Pass::Hidden && !f.fully_transparent())
                {
                    continue;
                }
                let step = face.positions.len().div_ceil(if skirt { 1024 } else { 768 }).max(1);
                for v in face.positions.iter().step_by(step) {
                    let p = transform.transform_point3(Vec3::from_array(*v));
                    if !p.is_finite() || !(-1.48..=0.045).contains(&p.z) {
                        continue;
                    }
                    let radius = p.truncate().length();
                    if skirt {
                        if (0.04..0.90).contains(&radius) && points.len() < 32768 {
                            points.push(p);
                        }
                    } else if radius < 0.36 * scale {
                        let depth = -p.z / scale;
                        let side = usize::from(p.y < 0.0);
                        let band = if (0.14..0.31).contains(&depth) {
                            Some(0)
                        } else if (0.44..0.55).contains(&depth) {
                            Some(1)
                        } else if (0.58..0.75).contains(&depth) {
                            Some(2)
                        } else if (0.89..0.98).contains(&depth) {
                            Some(3)
                        } else if (-0.025..0.08).contains(&depth) && p.x > 0.0 {
                            Some(4)
                        } else if (0.05..0.18).contains(&depth) && p.x < 0.0 {
                            Some(5)
                        } else {
                            None
                        };
                        if let Some(b) = band {
                            let cap = reference.0[match b {
                                0 | 1 => side,
                                2 | 3 => side + 2,
                                _ => b + 2,
                            }];
                            let r = p.distance(cap.at(p).0);
                            if widths[b].len() < 4096 && r > 0.025 && r < 0.21 * scale {
                                widths[b].push(r);
                            }
                        }
                    }
                }
            }
        }
        for (samples, r) in widths.iter_mut().zip([
            &mut sizes.thigh,
            &mut sizes.knee,
            &mut sizes.calf,
            &mut sizes.ankle,
            &mut sizes.pelvis,
            &mut sizes.seat,
        ]) {
            if samples.len() >= 12 {
                *r = percentile(samples, 0.85, *r).clamp(*r * 0.82, *r * 1.32);
            }
        }
        let neutral = Body::from_joints(rig, local, sizes)?;
        Pattern::fit(points, rest, neutral, sizes)
    }

    pub(super) fn pose_cloth(&mut self, world: &World, owner: Uuid, slot: usize, eye: Vec3, now: Instant) {
        let first = slot * anim::PALETTE_JOINTS;
        let frame = first + anim::AVATAR_CLOTH;
        self.palettes[frame][3][3] = 0.0;
        let cfg = self.body_physics;
        let local = owner == world.agent_id || self.watched.contains(&owner);
        let active = (|| {
            let skeleton = self.skeletons.get(&owner)?;
            let pattern = skeleton.cloth.as_deref()?;
            let model = *world.avatar_models.get(&owner)?;
            let distance = model.w_axis.truncate().distance(eye);
            if self.physics_mode(world, owner) != Some(super::body_physics::Mode::Enhanced)
                || !cfg.updates(local, distance)
                || (owner == world.agent_id && world.avatar_studio)
            {
                return None;
            }
            // Fade distant crowds back into their inexpensive authored poses.
            let distance_gain = if local { 1.0 } else { ((26.0 - distance) / 8.0).clamp(0.0, 1.0) };
            let gain = (cfg.strength * cfg.skirts * distance_gain).clamp(0.0, 1.0);
            if !gain.is_finite() || gain <= 0.0 {
                return None;
            }
            let rig = &self.avatar_lib.rig;
            let bone = |j| Mat4::from_cols_array_2d(&self.palettes[first + j]);
            let (rotation, origin) = rigid_frame(model * bone(rig.pelvis))?;
            let (q, p) = rigid_frame(bone(rig.pelvis))?;
            let body = Body::from_joints(rig, |j| q.conjugate() * (bone(j).w_axis.truncate() - p), pattern.sizes)?;
            Some((body, rotation, origin, gain))
        })();
        let Some((body, rotation, origin, gain)) = active else {
            self.cloth_motion.remove(&owner);
            return;
        };
        let skeleton = &self.skeletons[&owner];
        let Some(pattern) = skeleton.cloth.as_deref() else { return };
        let motion = self.cloth_motion.entry(owner).or_default();
        let key = (skeleton.signature, skeleton.appearance_gen);
        if motion.fit != Some(key) {
            motion.base = self.skin_binds.cloth_rest(owner, &self.avatar_lib.rig, &pattern.rest);
            motion.fit = Some(key);
            motion.at = None;
        }
        motion.step(pattern, rotation, origin, body, now, local);
        motion.flip = !motion.flip;
        let data = motion.base + (REST + usize::from(motion.flip) * FRAME) as u32;
        let blocks = motion.pack(pattern, body);
        self.skin_binds.cloth_frame(data, &blocks);
        self.palettes[frame] = [
            (rotation * Vec3::X).extend(motion.base as f32).to_array(),
            (rotation * Vec3::Y).extend(data as f32).to_array(),
            (rotation * Vec3::Z).extend(gain).to_array(),
            origin.extend(aurora_render::AVATAR_CLOTH_MARK).to_array(),
        ];
    }
}

#[derive(Clone, Copy, Default)]
struct Particle {
    p: Vec3,
    before: Vec3,
    velocity: Vec3,
    goal: Vec3,
    outward: Vec3,
    support: f32,
    fold: Vec3,
}

#[derive(Default)]
pub(super) struct Motion {
    fit: Option<(u64, u64)>,
    base: u32,
    flip: bool,
    at: Option<Instant>,
    rotation: Quat,
    origin: Vec3,
    nodes: Vec<Particle>,
}

impl Motion {
    /// Simulate in a moving pelvis frame, carrying velocity across
    /// rotations. A discontinuity puts the cloth directly on its new
    /// supports rather than turning a teleport into a large impulse.
    fn step(&mut self, pattern: &Pattern, rotation: Quat, origin: Vec3, body: Body, now: Instant, local: bool) {
        let dt = self.at.replace(now).map_or(0.0, |t| now.saturating_duration_since(t).as_secs_f32());
        let reset = !(0.0001..=0.16).contains(&dt)
            || self.origin.distance_squared(origin) > 0.9
            || self.rotation.dot(rotation).abs() < 0.70
            || self.nodes.len() != N;
        let steps = if reset {
            1
        } else {
            (dt * if local { 90.0 } else { 60.0 }).ceil().clamp(1.0, 8.0) as usize
        };
        let h = if reset { 1.0 / 90.0 } else { dt / steps as f32 };
        let spacing = pattern.length / (ROWS - 1) as f32;
        self.nodes.resize(N, Particle::default());
        // A seated hem follows a path over the two knees, then down
        // the shins. A stride moves the two sides by contact, without
        // splitting the garment into two individually skinned legs.
        // Use the average tilt of the two thighs. Keep the horizontal
        // offset from the waist as the front rolls over a lifted lap,
        // then let the panel drop over the knees. Give the back longer
        // to turn so it has room to go around the seat.
        let advance = (body.middle(0.38, &pattern.neutral) - body.middle(0.085, &pattern.neutral)).with_z(0.0) / 0.295;
        let advance = advance.clamp_length_max(1.0);
        for row in 0..ROWS {
            let d = row as f32 * spacing;
            let center = body.middle(d, &pattern.neutral);
            let sample = d.max(0.18);
            let axis = (body.middle(sample + 0.12, &pattern.neutral) - body.middle(sample - 0.12, &pattern.neutral) - Vec3::Z * 0.24)
                .normalize_or(Vec3::NEG_Z);
            let turn = Quat::from_rotation_arc(Vec3::NEG_Z, axis);
            for k in 0..COLS {
                let i = row * COLS + k;
                let node = &mut self.nodes[i];
                let panel = pattern.grid[i].with_z(0.0);
                let front = (direction(k).dot(advance) * 3.0).clamp(0.0, 1.0);
                let rear = (-direction(k).dot(advance) * 2.0).clamp(0.0, 1.0);
                let along = (d / (0.14 + 0.13 * rear)).min(1.0);
                let rot = Quat::IDENTITY.slerp(turn, along);
                let support = (1.0 - (d - 0.32) / 0.28).clamp(0.0, 1.0);
                let swing = rot * panel;
                let forward_fix = (panel - swing).with_z(0.0) * support;
                node.outward = Quat::IDENTITY.slerp(turn, along.max(front)) * direction(k);
                node.goal = swing + forward_fix - Vec3::Z * d + center * (1.0 - rear * (1.0 - along));
                node.goal.z -= swing.z * front * 0.38;
                // Resist doubling back into the lap while allowing
                // side panels to slide up and around a raised knee.
                node.fold = advance * (front * support);
                // A swept pair of legs must stay inside one skirt, even if a
                // quick step takes the leading knee past an entire panel.
                let leg = if d <= -pattern.neutral.0[0].b.z { 0 } else { 2 };
                node.support = f32::NEG_INFINITY;
                for side in leg..leg + 2 {
                    let original = pattern.neutral.0[side];
                    let live = body.0[side];
                    let f = ((d + original.a.z) / (original.a.z - original.b.z).max(0.04)).clamp(0.0, 1.0);
                    let point = live.a.lerp(live.b, f);
                    let rad = live.r0 + (live.r1 - live.r0) * f;
                    let limit = point.dot(node.outward) + rad * (0.80 - 0.70 * direction(k).y.abs() * (1.0 - front));
                    node.support = node.support.max(limit);
                }
                node.goal += node.outward * (node.support - node.goal.dot(node.outward)).max(0.0);

                if reset {
                    node.p = node.goal;
                    node.velocity = Vec3::ZERO;
                }
            }
        }
        let mut old_rot = if reset { rotation } else { self.rotation };
        let mut old_pos = if reset { origin } else { self.origin };
        for sub in 1..=steps {
            let t = sub as f32 / steps as f32;
            let q = self.rotation.slerp(rotation, t);
            let p = self.origin.lerp(origin, t);
            let delta = q.conjugate() * old_rot;
            let shift = q.conjugate() * (old_pos - p);
            let gravity = q.conjugate() * (Vec3::NEG_Z * 9.81);
            old_rot = q;
            old_pos = p;
            // Integrate gravity and a weak restoring force for the
            // tailored silhouette. The bottom has the most freedom.
            for (i, node) in self.nodes.iter_mut().enumerate() {
                if i < COLS {
                    node.p = node.goal;
                    continue;
                }
                let u = (i / COLS) as f32 / (ROWS - 1) as f32;
                node.before = delta * node.p + shift;
                let omega = 22.0 - 11.0 * u;
                let a = (node.goal - node.before) * (omega * omega) + gravity;
                node.velocity = (delta * node.velocity + a * h) * ((-11.0 + 4.0 * u) * h).exp();
                node.p = node.before + node.velocity * h;
            }
            let iterations = if local { 4 } else { 2 };
            for pass in 0..iterations {
                // Alternate the sweep to avoid a permanent twist. Each edge
                // shares the correction except at the pinned first ring.
                for j in 0..pattern.edges.len() {
                    let edge = pattern.edges[if pass % 2 == 0 { j } else { pattern.edges.len() - 1 - j }];
                    let a = self.nodes[edge.a].p;
                    let b = self.nodes[edge.b].p;
                    let delta = b - a;
                    let length = delta.length().max(1e-6);
                    let correction = delta * ((1.0 - edge.length / length) * edge.stiffness);
                    let share = if edge.a < COLS { 0.0 } else { 0.5 };
                    self.nodes[edge.a].p += share * correction;
                    self.nodes[edge.b].p -= (1.0 - share) * correction;
                }
                // Resist a local fold along the grain, keeping the curvature
                // of the original cut and the posture under a seated skirt.
                for i in COLS..N - COLS {
                    let offset = |n: Particle| n.p - n.goal;
                    let avg = (offset(self.nodes[i - COLS]) + offset(self.nodes[i + COLS])) * 0.5;
                    let correction = (avg - offset(self.nodes[i])) * 0.24;
                    self.nodes[i].p += correction;
                }
                for (i, node) in self.nodes.iter_mut().enumerate().skip(COLS) {
                    let d = (i / COLS) as f32 * spacing;
                    // A loose tether prevents a row inverting if a knee
                    // moves through it in one frame. Contact always wins.
                    node.p = node.goal + (node.p - node.goal).clamp_length_max(0.046 + 0.55 * d);
                    node.p += ((node.goal - node.p).dot(node.fold) - 0.026).max(0.0) * node.fold;
                    node.p += node.outward * (node.support - node.p.dot(node.outward)).max(0.0);
                    for cap in body.0 {
                        cap.project(&mut node.p, 0.009, node.outward);
                    }
                }
            }
            for n in self.nodes.iter_mut().skip(COLS) {
                if !n.p.is_finite() {
                    n.p = n.goal;
                }
                n.velocity = if reset {
                    Vec3::ZERO
                } else {
                    ((n.p - n.before) / h).clamp_length_max(4.8)
                };
            }
        }
        self.origin = origin;
        self.rotation = rotation;
    }

    fn pack(&self, pattern: &Pattern, body: Body) -> [SkinBind; FRAME] {
        let mut out = [EMPTY; FRAME];
        out[0].inverse_bind[0] = [pattern.length, (pattern.length * 0.48).min(0.13), 0.0, 0.0];
        for (i, node) in self.nodes.iter().enumerate() {
            out[1 + i / 4].inverse_bind[i % 4] = (node.p - pattern.grid[i]).extend(0.0).to_array();
        }
        for (i, cap) in body.0.into_iter().enumerate() {
            let m = &mut out[1 + N / 4 + i / 2].inverse_bind;
            m[2 * (i % 2)] = cap.a.extend(cap.r0).to_array();
            m[2 * (i % 2) + 1] = cap.b.extend(cap.r1).to_array();
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn sizes() -> Sizes {
        Sizes {
            thigh: 0.113,
            knee: 0.074,
            calf: 0.078,
            ankle: 0.052,
            pelvis: 0.125,
            seat: 0.110,
        }
    }

    fn body(stride: f32, spread: f32, sit: f32) -> Body {
        let mut parts = [Capsule::default(); CAPS];
        let r = sizes();
        for (i, sign) in [1.0, -1.0].into_iter().enumerate() {
            let hip = Vec3::new(0.0, sign * 0.105, -0.04);
            let rot = Quat::from_rotation_x(sign * spread) * Quat::from_rotation_y(-sit - sign * stride);
            let knee = hip + rot * Vec3::NEG_Z * 0.47;
            let ankle = knee + Quat::from_rotation_y(-sign * stride * 0.6) * Vec3::NEG_Z * 0.44;
            parts[i] = Capsule {
                a: hip,
                b: knee,
                r0: r.thigh,
                r1: r.knee,
            };
            parts[2 + i] = Capsule {
                a: knee,
                b: ankle,
                r0: r.calf,
                r1: r.ankle,
            };
            parts[4 + i] = Capsule {
                a: ankle,
                b: ankle + Vec3::new(0.14, 0.0, -0.045),
                r0: r.ankle,
                r1: r.ankle,
            };
        }
        parts[6] = Capsule {
            a: Vec3::new(0.0, 0.055, -0.03),
            b: Vec3::new(0.0, -0.055, -0.03),
            r0: r.pelvis,
            r1: r.pelvis,
        };
        parts[7] = Capsule {
            a: Vec3::new(-0.065, 0.075, -0.11),
            b: Vec3::new(-0.065, -0.075, -0.11),
            r0: r.seat,
            r1: r.seat,
        };
        Body(parts)
    }

    fn skirt_points(length: f32) -> Vec<Vec3> {
        (0..N)
            .map(|i| {
                let d = direction(i);
                let r = (d.x * d.x / 0.16_f32.powi(2) + d.y * d.y / 0.235_f32.powi(2)).sqrt().recip();
                d * r - Vec3::Z * (length * (i / COLS) as f32 / (ROWS - 1) as f32)
            })
            .collect()
    }

    fn pattern(length: f32) -> Box<Pattern> {
        Pattern::fit(skirt_points(length), vec![], body(0.0, 0.0, 0.0), sizes()).unwrap()
    }

    #[test]
    fn skirt_fit_requires_a_lower_panel_and_protects_the_bodice_and_sleeves() {
        let fit = |p| Pattern::fit(p, vec![], body(0.0, 0.0, 0.0), sizes());
        assert!(fit(skirt_points(0.04)).is_none());
        assert!(fit(vec![Vec3::new(0.2, 0.0, -0.45); 80]).is_none());
        assert!(!cloth_joint("mWristRight") && !cloth_joint("mElbowLeft") && !cloth_joint("mChest"));
        assert!(cloth_joint("L_UPPER_LEG") && cloth_joint("mPelvis") && cloth_joint("mAnkleLeft"));
        for d in [0.16, 0.48, 1.03] {
            let pat = pattern(d);
            assert!((pat.length - d).abs() < 1e-5);
            assert!(pat.edges.iter().any(|edge| edge.a == 2 * COLS - 1 && edge.b == COLS));
        }
    }

    #[test]
    fn first_contact_does_not_flip_across_a_leg() {
        let thigh = Capsule {
            a: Vec3::ZERO,
            b: Vec3::NEG_Z * 0.4,
            r0: 0.10,
            r1: 0.10,
        };
        let initial = Vec3::new(-0.10499, 0.0, -0.2);
        let mut near = initial;
        thigh.project(&mut near, 0.005, Vec3::X);
        assert!(initial.distance(near) < 0.00002);
        let mut deep = Vec3::new(0.0, 0.0, -0.2);
        thigh.project(&mut deep, 0.005, Vec3::X);
        assert!(deep.is_finite() && deep.x > 0.10);
    }

    #[test]
    fn cloth_moves_off_the_rig_and_resets_on_teleport() {
        let pat = pattern(0.65);
        let mut motion = Motion::default();
        let start = Instant::now();
        let now = |i: u64| start + Duration::from_millis(i * 16);
        let mut p = Vec3::ZERO;
        for i in 0..30 {
            motion.step(&pat, Quat::IDENTITY, p, pat.neutral, now(i), true);
        }
        let tip = motion.nodes[N - 1].p;
        p.x += 0.04;
        motion.step(&pat, Quat::IDENTITY, p, pat.neutral, now(30), true);
        assert!(motion.nodes[N - 1].p.x < tip.x - 0.005);
        for i in 31..130 {
            motion.step(&pat, Quat::IDENTITY, p, pat.neutral, now(i), true);
        }
        assert!(motion.nodes[N - 1].p.distance(tip) < 0.01);
        motion.step(&pat, Quat::IDENTITY, Vec3::X * 15.0, pat.neutral, now(130), true);
        let mut fresh = Motion::default();
        fresh.step(&pat, Quat::IDENTITY, Vec3::X * 15.0, pat.neutral, now(130), true);
        for (a, b) in motion.nodes.iter().zip(fresh.nodes) {
            assert_eq!(a.p, b.p);
            assert_eq!(a.velocity, Vec3::ZERO);
        }
    }

    #[test]
    fn moving_legs_and_sitting_keep_the_top_guides_stable_and_the_hem_free() {
        let start = Instant::now();
        let pat = pattern(0.67);
        for hz in [30, 60, 120] {
            let mut motion = Motion::default();
            for i in 0..=2 * hz {
                let t = i as f32 / hz as f32;
                let stride = (t * std::f32::consts::TAU).sin() * (1.0 - t).max(0.0);
                let sit = (t - 1.0).clamp(0.0, 1.0);
                let posed = body(0.48 * stride, 0.35 * stride.abs(), sit * std::f32::consts::FRAC_PI_2);
                motion.step(&pat, Quat::IDENTITY, Vec3::X * t, posed, start + Duration::from_secs_f32(t), true);
                for (index, node) in motion.nodes.iter().enumerate() {
                    if index < COLS {
                        // The top guides can follow a raised thigh. Their
                        // inertia stays zero and the renderer pins the waist.
                        assert_eq!(node.p, node.goal);
                        assert_eq!(node.velocity, Vec3::ZERO);
                    }
                    assert!(node.p.is_finite() && node.p.length() < 1.5);
                }
                let packed = motion.pack(&pat, posed);
                assert_eq!(packed[0].inverse_bind[0][0], pat.length);
                assert_eq!(packed[1 + N / 4].inverse_bind[1], posed.0[0].b.extend(pat.sizes.knee).to_array());
            }
            let front = motion.nodes[N - COLS].p;
            assert!(front.x > 0.30 && front.z > -0.52, "{front:?} at {hz} Hz");
        }
    }
}

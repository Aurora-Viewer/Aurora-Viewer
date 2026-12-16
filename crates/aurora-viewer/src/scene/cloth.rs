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
    // Columns in a real slit borrow the closest panel's displacement
    // for interpolation, without a spring spanning the open space.
    columns: [usize; COLS],
    length: f32,
    sizes: Sizes,
    neutral: Body,
    sections: [Vec3; 2 * SECTIONS],
}

#[derive(Clone, Copy)]
struct Edge {
    a: usize,
    b: usize,
    length: f32,
    stiffness: f32,
    // Amount the constraint can relax during a bend. Zero along
    // the grain and across the panel, where length must be preserved.
    give: f32,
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

    fn thigh_direction(&self) -> Vec3 {
        let thigh = (self.0[0].b - self.0[0].a) + (self.0[1].b - self.0[1].a);
        thigh.normalize_or(Vec3::NEG_Z)
    }

    // Difference of the two pitch rotations relative to the fitted
    // pose. Keep sine and cosine together so no angle wraps at a turn.
    // The last pair is the shared hip pivot in the sagittal plane.
    fn thigh_pitch_difference(&self, rest: &Body) -> [f32; 4] {
        let pitch = |i: usize| {
            let axis = |leg: Capsule| (leg.b - leg.a).with_y(0.0).normalize_or(Vec3::NEG_Z);
            let from = axis(rest.0[i]);
            let to = axis(self.0[i]);
            (from.x * to.z - from.z * to.x, from.dot(to))
        };
        let (ls, lc) = pitch(0);
        let (rs, rc) = pitch(1);
        let pivot = (rest.0[0].a + rest.0[1].a) * 0.5;
        [ls - rs, lc - rc, pivot.x, pivot.z]
    }

    fn upright(&self) -> f32 {
        ramp(0.38, 0.82, -self.thigh_direction().z)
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

// A sparse leg mesh may only supply one side of a ray. Measure width,
// front and rear separately along the bones, so the fallback can follow
// a rounded calf without widening the ankle or the space between legs.
// Left/right share the neutral measurements, never the animated pose.
const SECTIONS: usize = 8;

#[derive(Default)]
struct LegFit([Vec<Vec3>; 2 * SECTIONS]);

impl LegFit {
    fn add(&mut self, body: &Body, p: Vec3) {
        let side = usize::from(p.y < 0.0);
        let part = usize::from(p.z < body.0[side].b.z);
        let cap = body.0[side + 2 * part];
        let t = (cap.a.z - p.z) / (cap.a.z - cap.b.z).max(0.04);
        if !(0.0..=1.0).contains(&t) {
            return;
        }
        let offset = p - cap.a.lerp(cap.b, t);
        let bin = part * SECTIONS + (t * (SECTIONS - 1) as f32).round() as usize;
        if self.0[bin].len() < 1024 && offset.length_squared() < (cap.r0 * 2.1).powi(2) {
            self.0[bin].push(Vec3::new(offset.y.abs(), offset.x, -offset.x));
        }
    }

    fn finish(&self, body: &Body) -> [Vec3; SECTIONS * 2] {
        std::array::from_fn(|index| {
            let part = index / SECTIONS;
            let cap = body.0[part * 2];
            let t = (index % SECTIONS) as f32 / (SECTIONS - 1) as f32;
            let taper = if part == 0 { t } else { ramp(0.36, 1.0, t) };
            let r = cap.r0 + (cap.r1 - cap.r0) * taper;
            let peak = ramp(0.0, 0.30, t) * (1.0 - ramp(0.42, 0.94, t));
            let mut radii = Vec3::new(r, r, r * (1.0 + 0.22 * peak));
            let points = &self.0[index];
            if points.len() >= 16 {
                for axis in 0..3 {
                    let mut samples: Vec<_> = points.iter().map(|p| p[axis]).filter(|&x| x > 0.0).collect();
                    if samples.len() >= 6 {
                        let extent = percentile(&mut samples, 0.98, r);
                        // The rear thigh can remain full well past the
                        // midpoint of the taper towards the knee.
                        radii[axis] = extent.clamp(r * 0.62, (r * 2.2).min(cap.r0 * 2.0));
                    }
                }
            }
            radii
        })
    }
}

// A pair of 12-bit half-millimeter depths per ray. Both sides can be
// on the same side of the pelvis during a step, so retain signed depths.
// Zero denotes a missing sample. Keep the layout in sync with cloth.wgsl.
const WIDTH: usize = 48;
const HEIGHT: usize = 64;
const DENSITY: f32 = 48.0;
const Y0: f32 = 23.5;
const Z0: f32 = 58.0;
pub(super) const DEPTH_BLOCKS: usize = WIDTH * HEIGHT / 16;
const MISS: f32 = -2.0;
const CLEARANCE: f32 = 0.007;

fn ramp(lo: f32, hi: f32, x: f32) -> f32 {
    let t = ((x - lo) / (hi - lo)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

struct Depths {
    // x and -x support. Only the local user allocates these arrays.
    rays: Vec<[f32; 2]>,
    scratch: Vec<[f32; 2]>,
    previous: Vec<[f32; 2]>,
    rim: Vec<u8>,
    prior_legs: Option<Body>,
    travel: f32,
    speed: f32,
    coverage: Vec<f32>,
    extension: Vec<f32>,
    blocks: Vec<SkinBind>,
}

impl Depths {
    fn new() -> Self {
        Self {
            rays: vec![[MISS; 2]; WIDTH * HEIGHT],
            scratch: vec![[MISS; 2]; WIDTH * HEIGHT],
            previous: vec![[MISS; 2]; WIDTH * HEIGHT],
            rim: vec![4; WIDTH * HEIGHT],
            prior_legs: None,
            travel: 0.0,
            speed: 0.0,
            coverage: vec![0.0; WIDTH * HEIGHT],
            extension: vec![0.0; WIDTH * HEIGHT],
            blocks: vec![EMPTY; DEPTH_BLOCKS],
        }
    }

    fn hit(&mut self, i: usize, x: f32) {
        if x.abs() < 1.0 {
            let cell = &mut self.rays[i];
            cell[0] = cell[0].max(x);
            cell[1] = cell[1].max(-x);
        }
    }

    // Complete missing or open sections with the wearer's leg profile.
    // Each ray uses only limbs it actually intersects. A pair of measured
    // intersections takes priority over the fitted shape.
    fn complete_legs(&mut self, body: &Body, sections: &[Vec3; 2 * SECTIONS]) {
        // Do not rate-limit a real stride like a changing silhouette.
        // Ignore small joint noise. A lifted knee can still clear the panel
        // on the current frame even if its neighbours are uncovered.
        self.travel = self.prior_legs.replace(*body).map_or(0.0, |old| {
            old.0[..4]
                .iter()
                .zip(&body.0)
                .map(|(a, b)| a.a.distance(b.a).max(a.b.distance(b.b)))
                .fold(0.0_f32, f32::max)
        });
        self.scratch.fill([MISS; 2]);
        for (leg, cap) in body.0[..4].iter().enumerate() {
            let axis = cap.b - cap.a;
            let yz = axis.with_x(0.0);
            let inv = yz.length_squared().max(1e-6).recip();
            let slope = (axis.length_squared() * inv).sqrt().clamp(1.0, 1.32);
            let base = leg / 2 * SECTIONS;
            let reach = 1.85 * cap.r0.max(cap.r1);
            let lo = cap.a.min(cap.b) - Vec3::splat(reach);
            let hi = cap.a.max(cap.b) + Vec3::splat(reach);
            let x0 = (lo.y * DENSITY + Y0) as usize;
            let x1 = ((hi.y * DENSITY + Y0).ceil() as usize).min(WIDTH - 1);
            let y0 = (lo.z * DENSITY + Z0) as usize;
            let y1 = ((hi.z.min(-0.135) * DENSITY + Z0).floor() as usize).min(HEIGHT - 1);
            for v in y0..=y1 {
                let z = (v as f32 - Z0) / DENSITY;
                for u in x0..=x1 {
                    let y = (u as f32 - Y0) / DENSITY;
                    let p = Vec3::new(0.0, y, z);
                    let t = ((p - cap.a).dot(yz) * inv).clamp(0.0, 1.0);
                    let center = cap.a + t * axis;
                    let s = t * (SECTIONS - 1) as f32;
                    let j = (s as usize).min(SECTIONS - 2);
                    let radii = sections[base + j].lerp(sections[base + j + 1], s - j as f32);
                    let r = radii.x + 0.005;
                    let d2 = (center - p).with_x(0.0).length_squared();
                    if d2 >= r * r {
                        continue;
                    }
                    let extent = (1.0 - d2 / (r * r)).sqrt() * slope;
                    let cell = &mut self.scratch[v * WIDTH + u];
                    cell[0] = cell[0].max(center.x + extent * radii.y);
                    cell[1] = cell[1].max(-center.x + extent * radii.z);
                }
            }
        }
        for (cell, fit) in self.rays.iter_mut().zip(&self.scratch) {
            if cell[0] + cell[1] <= 0.014 && fit[0] + fit[1] > 0.014 {
                for k in 0..2 {
                    cell[k] = cell[k].max(fit[k]);
                }
            }
        }
    }

    // A vertex near a silhouette can go from full contact to free fall
    // within a fraction of one texel. Continue the support a short way
    // down a slope there. Only measured rays are hard contacts. A real
    // gap stays open and the extension fades to zero over three cells.
    fn spread(&mut self, i: usize, from: usize, slope: f32) {
        if self.rim[i] < 4 && self.rim[from] < 4 {
            for k in 0..2 {
                self.scratch[i][k] = self.scratch[i][k].max(self.scratch[from][k] - slope);
            }
        }
    }

    // When a ray switches between a mesh hit and the leg fit, the new
    // depth can be a whole thigh away. Reject that jump before spreading
    // it to nearby rays. A moving ridge has support on at least one axis,
    // even if the other axis crosses a gap between the thighs.
    fn limit_isolated_motion(&mut self, dt: f32) {
        let budget = 0.13 * dt;
        for i in WIDTH..self.rays.len() - WIDTH {
            if self.rim[i] != 0 || self.previous[i][0] <= MISS || i % WIDTH == 0 || i % WIDTH == WIDTH - 1 {
                continue;
            }
            for k in 0..2 {
                let last = self.previous[i][k];
                let delta = self.rays[i][k] - last;
                if delta.abs() <= budget {
                    continue;
                }
                let sign = delta.signum();
                let motion = |j: usize| {
                    if self.rim[j] == 0 && self.previous[j][k] > MISS {
                        sign * (self.rays[j][k] - self.previous[j][k])
                    } else {
                        0.0
                    }
                };
                let across = motion(i - 1).min(motion(i + 1));
                let along = motion(i - WIDTH).min(motion(i + WIDTH));
                let supported = across.max(along).max(0.0);
                self.scratch[i][k] = last + sign * delta.abs().min(supported + budget);
            }
        }
    }

    // A separable tent filter rounds the moving grid between ray centres.
    // Keep the unfiltered previous sample so the result is symmetric. Never
    // borrow a missing ray, cross a row boundary or blur a resting pleat.
    fn smooth_motion(&mut self, stride: f32) {
        if stride <= 0.0 {
            return;
        }
        let weight = 0.25 * stride;
        let mut smooth_line = |first: usize, step: usize, count: usize| {
            let mut left = self.scratch[first];
            for n in 1..count - 1 {
                let i = first + step * n;
                let mid = self.scratch[i];
                let right = self.scratch[i + step];
                if left[0] > MISS && mid[0] > MISS && right[0] > MISS {
                    for k in 0..2 {
                        self.scratch[i][k] += weight * (left[k] + right[k] - 2.0 * mid[k]);
                    }
                }
                left = mid;
            }
        };
        for row in 0..HEIGHT {
            smooth_line(row * WIDTH, 1, WIDTH);
        }
        for col in 0..WIDTH {
            smooth_line(col, WIDTH, HEIGHT);
        }
    }

    fn finish(&mut self, dt: f32) -> bool {
        let mut covered = 0;
        for (i, cell) in self.rays.iter_mut().enumerate() {
            if cell[0] + cell[1] > 0.014 {
                covered += 1;
                self.rim[i] = 0;
            } else {
                *cell = [MISS; 2];
                self.rim[i] = 4;
            }
        }
        if covered < 12 {
            return false;
        }

        self.scratch.copy_from_slice(&self.rays);
        let continuous = (0.0001..=0.16).contains(&dt) && self.previous.iter().any(|p| p[0] > MISS);
        if continuous {
            self.limit_isolated_motion(dt);
        }
        // Continue the slope through the join at the pelvis. Stopping at
        // the last fitted leg row leaves that row with no neighbours.
        let end = self.rays.len();
        // Determine the extent first. Two rims can meet in the gap
        // between staggered legs. Switching height fields at that line
        // would pull adjacent vertices towards opposite legs.
        for i in 0..end {
            if i % WIDTH != 0 {
                self.rim[i] = self.rim[i].min(self.rim[i - 1] + 1);
            }
            if i >= WIDTH {
                self.rim[i] = self.rim[i].min(self.rim[i - WIDTH] + 1);
            }
        }
        for i in (0..end).rev() {
            if i % WIDTH != WIDTH - 1 {
                self.rim[i] = self.rim[i].min(self.rim[i + 1] + 1);
            }
            if i + WIDTH < end {
                self.rim[i] = self.rim[i].min(self.rim[i + WIDTH] + 1);
            }
        }
        for row in (0..end).step_by(WIDTH) {
            for i in row + 1..row + WIDTH {
                self.spread(i, i - 1, 0.019);
            }
            for i in (row..row + WIDTH - 1).rev() {
                self.spread(i, i + 1, 0.019);
            }
        }
        for i in WIDTH..end {
            self.spread(i, i - WIDTH, 0.013);
        }
        for i in (0..end - WIDTH).rev() {
            self.spread(i, i + WIDTH, 0.013);
        }

        // A silhouette moving by a fraction of a cell can replace a fitted
        // ray with a mesh hit (or extend a slope by an entire cell). Do not
        // convert that change of source into a one-frame cloth impulse.
        let alpha = if continuous { 1.0 - (-17.0 * dt).exp() } else { 1.0 };
        // Shins can travel farther than knees. Keep extrapolated depths
        // moving with the measured surface, including at high frame rates.
        // A sleeping field can accumulate a few millimetres of motion.
        // Estimate speed over several samples so waking on a short frame
        // cannot look like a sudden stride. Large steps clear immediately.
        if continuous {
            self.speed += (self.travel / dt - self.speed) * (1.0 - (-28.0 * dt).exp());
        } else {
            self.speed = 0.0;
        }
        let stride = ramp(0.16, 0.46, self.speed).max(ramp(0.010, 0.025, self.travel));
        self.smooth_motion(stride);
        // Fade coverage even on a fast step. A disappearing ray must not
        // switch from the mesh to the limb fit in a single frame.
        let follow = if continuous { 1.0 - (-31.0 * dt).exp() } else { 1.0 };
        let response = alpha + (follow - alpha) * stride;

        for (i, cell) in self.scratch.iter_mut().enumerate() {
            let last = self.previous[i];
            let valid = self.rim[i] < 4;
            let target = if valid { 1.0 - ramp(0.6, 4.7, f32::from(self.rim[i])) } else { 0.0 };
            let confidence = &mut self.coverage[i];
            let measured = self.rim[i] == 0;
            let depth = (Z0 - (i / WIDTH) as f32) / DENSITY;
            if measured && depth < 0.14 {
                // Keep the fitted waist. Only the extra depth continued
                // from a different ray fades out above the leg fitting.
                let fade = 1.0 - ramp(0.04, 0.14, depth);
                for (v, raw) in cell.iter_mut().zip(self.rays[i]) {
                    *v -= (*v - raw).max(0.0) * fade;
                }
            }
            *confidence += response * (target - *confidence);
            if !valid {
                // Fade the last depth into limb contact instead of abruptly
                // changing the denominator of a bilinear sample.
                if *confidence >= 0.004 {
                    *cell = last;
                } else {
                    *confidence = 0.0;
                }
            } else if continuous && last[0] > MISS {
                for k in 0..2 {
                    let delta = cell[k] - last[k];
                    // Coherent pressure can advance immediately. Isolated
                    // changes get a bounded approach speed even on long frames.
                    // A receding surface has the usual short release.
                    let mut advance = 0.0_f32;
                    if delta > 0.0 && measured && i >= WIDTH && i + WIDTH < WIDTH * HEIGHT && i % WIDTH != 0 && i % WIDTH != WIDTH - 1 {
                        let push = |j: usize| {
                            if self.previous[j][k] > MISS {
                                self.rays[j][k] - self.previous[j][k]
                            } else {
                                0.0
                            }
                        };
                        let along = push(i - WIDTH).min(push(i + WIDTH));
                        let across = push(i - 1).min(push(i + 1));
                        let pressure = along.min(across).min(self.rays[i][k] - last[k]).max(0.0);
                        // Spend only part of the 7 mm contact margin on noise.
                        advance = pressure - 0.0025_f32.min(pressure) * (1.0 - ramp(0.006, 0.015, pressure));
                    }
                    let quiet = (delta * alpha).clamp(-0.40 * dt, 0.18 * dt);
                    // Retreat smoothly. On approach spend at most half
                    // the clearance on lag, including a moving shin's rim.
                    let moving = (delta * follow).max(delta - 0.5 * CLEARANCE).min(0.004 + 2.0 * self.travel);
                    let change = quiet + stride * (moving - quiet);
                    cell[k] = last[k] + if delta > 0.0 { change.max(advance) } else { change };
                }
            }
            // Keep the part continued from another column separate from
            // real pressure on the fitted front. Fade it with the same clock.
            let extended = if measured {
                (cell[0] - self.rays[i][0]).clamp(0.0, 0.255)
            } else {
                0.0
            };
            self.extension[i] += response * (extended - self.extension[i]);
            let excess = if measured {
                self.extension[i].min(extended)
            } else {
                self.extension[i]
            };
            let mut packed = 0;
            if *confidence >= 0.004 {
                let [a, b] = cell.map(|d| (d * 2000.0 + 2048.0).round().clamp(1.0, 4095.0) as u32);
                // Two 12-bit depths and 7-bit coverage. Bias the top byte
                // into 1..=125 so every nonempty float is normal and finite.
                let opacity = 1 + (*confidence * 124.0).round() as u32;
                packed = a | (b << 12) | (opacity << 24);
            }
            let block = &mut self.blocks[i / 16];
            block.inverse_bind[i / 4 % 4][i % 4] = f32::from_bits(packed);
            let word = &mut block.joint[i / 4 % 4];
            if i % 4 == 0 {
                *word = 0;
            }
            *word |= ((excess * 1000.0) as u32) << (8 * (i % 4));
        }
        self.previous.copy_from_slice(&self.scratch);
        true
    }

    #[cfg(test)]
    fn sample(&self, p: Vec3, front: bool) -> Option<(f32, f32)> {
        self.interpolate(p, front, false)
    }

    fn interpolate(&self, p: Vec3, front: bool, extend: bool) -> Option<(f32, f32)> {
        let u = p.y * DENSITY + Y0;
        let v = p.z * DENSITY + Z0;
        if !(0.0..(WIDTH - 1) as f32).contains(&u) || !(0.0..(HEIGHT - 1) as f32).contains(&v) {
            return None;
        }
        let i = u as usize + v as usize * WIDTH;
        let (x, y) = (u.fract(), v.fract());
        let mut sum = 0.0;
        let mut weight = 0.0;
        for (k, w) in [
            (i, (1.0 - x) * (1.0 - y)),
            (i + 1, x * (1.0 - y)),
            (i + WIDTH, (1.0 - x) * y),
            (i + WIDTH + 1, x * y),
        ] {
            let depth = if extend { self.scratch[k] } else { self.rays[k] }[usize::from(!front)];
            if depth > MISS {
                let w = if extend { w * self.coverage[k] } else { w };
                sum += w * depth;
                weight += w;
            }
        }
        (weight > 1e-5).then(|| (sum / weight, weight))
    }

    /// Interpolate the surface in pelvis space. Fade to the limb shapes
    /// on side seams, uncovered rays and when a knee lifts into the lap.
    fn contact(&self, free: Vec3, fallback: Vec3, facing: f32, upright: f32) -> Vec3 {
        let blend = ramp(0.28, 0.64, facing.abs()) * upright;
        if blend < 1e-4 {
            return fallback;
        }
        let Some((surface, coverage)) = self.interpolate(free, facing > 0.0, true) else {
            return fallback;
        };
        let side = facing.signum();
        let mut draped = free;
        let reach = 0.28 + 0.14 * ramp(0.14, 0.32, -free.z);
        // Smooth the first touch without softening actual penetration.
        // The same quadratic transition is used in cloth_surface.
        let gap = surface + CLEARANCE - side * free.x;
        let feather = (CLEARANCE - gap.abs()).max(0.0);
        draped.x += side * (gap.clamp(0.0, reach) + feather * feather / (4.0 * CLEARANCE));
        fallback.lerp(draped, coverage * blend)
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
    fn split(&self) -> bool {
        self.columns.iter().enumerate().any(|(k, &col)| k != col)
    }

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
        // Look for fabric near both center lines and an opening on
        // each side. A single trim vertex must not sew up the opening.
        let mut counts = [0usize; COLS];
        for &p in &points {
            if -p.z > 0.40 * length {
                counts[column(p)] += 1;
            }
        }
        let samples_below = counts.iter().sum::<usize>();
        let lower = counts.iter().enumerate().fold(
            0u32,
            |mask, (k, &count)| {
                if count > samples_below / 256 { mask | (1 << k) } else { mask }
            },
        );
        let front = (1 << 0) | (1 << 1) | (1 << (COLS - 1));
        let back = (1 << (COLS / 2 - 1)) | (1 << (COLS / 2)) | (1 << (COLS / 2 + 1));
        let sides = (1 << (COLS / 4)) | (1 << (3 * COLS / 4));
        let panels = samples_below >= 8 && lower & front != 0 && lower & back != 0 && lower & sides == 0;
        if sectors.count_ones() < 5 && !panels {
            return None;
        }
        let columns = std::array::from_fn(|col| {
            if !panels || lower & (1 << col) != 0 {
                return col;
            }
            (0..COLS)
                .filter(|&k| lower & (1 << k) != 0)
                .min_by_key(|&k| col.abs_diff(k).min(COLS - col.abs_diff(k)))
                .unwrap_or(col)
        });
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
            let mut join = |a: usize, b: usize, stiffness, give| {
                edges.push(Edge {
                    a,
                    b,
                    length: grid[a].distance(grid[b]),
                    stiffness,
                    give,
                })
            };
            if i >= COLS {
                join(i - COLS, i, 0.88, 0.0);
                if columns[i % COLS] == i % COLS && columns[next % COLS] == next % COLS {
                    join(i, next, 0.68, 0.0);
                    join(i - COLS, next, 0.30, 0.25);
                    join(next - COLS, i, 0.30, 0.25);
                }
            }
            if i >= 2 * COLS {
                join(i - 2 * COLS, i, 0.20, 0.17);
            }
        }
        Some(Box::new(Self {
            rest,
            grid,
            edges,
            columns,
            length,
            sizes,
            neutral,
            sections: LegFit::default().finish(&neutral),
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
    /// Reuse the async lower-body skin data when available. Independent
    /// of the hair switch, and never include the garment in its own collider.
    pub(super) fn cloth_collider(
        &mut self,
        world: &World,
        members: &[usize],
        skirts: &[usize],
    ) -> (Option<std::sync::Arc<super::hair_live::LiveMesh>>, Option<u64>) {
        let mut candidates = Vec::new();
        let mut fitting = false;
        let mut waiting = false;
        let rig = &self.avatar_lib.rig;
        for &i in members {
            if skirts.contains(&i) || candidates.len() >= 8 {
                continue;
            }
            let Some(g) = self.gpu.get(i) else { continue };
            if g.hud
                || Self::attachment_root(world, i).is_none_or(|r| r.pelvic || r.hair == Some(true) || r.jewelry != super::JewelryKind::None)
            {
                continue;
            }
            let Some(key @ GeomKey::Mesh { id, .. }) = g.geom else { continue };
            let Some(geom) = self.geom_ready(&key) else { continue };
            let Some(skin) = self.meshes.meta(&id).and_then(|m| m.skin) else {
                continue;
            };
            let mut thighs = 0;
            let mut shins = 0;
            let mut long_segment = false;
            for b in &geom.joint_bounds {
                let Some(j) = skin.joint_names.get(b.joint as usize).and_then(|name| rig.names.get(name)) else {
                    continue;
                };
                match rig.canonical_names[*j].as_str() {
                    "mHipLeft" | "L_UPPER_LEG" => thighs |= 1,
                    "mHipRight" | "R_UPPER_LEG" => thighs |= 2,
                    "mKneeLeft" | "L_LOWER_LEG" => shins |= 1,
                    "mKneeRight" | "R_LOWER_LEG" => shins |= 2,
                    _ => continue,
                }
                // A separately linked thigh or shin need not have
                // weights for the opposite leg or even the next joint.
                long_segment |= b.max.z - b.min.z > 0.18;
            }
            if !long_segment && thighs != 3 && shins != 3 && thighs & shins == 0 {
                continue;
            }
            let Some(view) = self.meshes.view(&id) else { continue };
            let Some(lod) = [3usize, 2, 1]
                .into_iter()
                .find(|&lod| view.header.lods[lod].and_then(|r| view.bytes.section(r)).is_some())
            else {
                continue;
            };
            let hidden = if g.faces.is_empty() {
                0
            } else {
                g.faces
                    .iter()
                    .filter(|f| f.te_index < 64 && f.pass != super::Pass::Hidden && !f.fully_transparent())
                    .fold(u64::MAX, |mask, f| mask & !(1u64 << f.te_index))
            };
            if hidden == u64::MAX {
                continue;
            }
            let (cached, pending) = self.chest_decode_cache.get_or_spawn(id, lod, true, view, &self.jobs);
            waiting |= pending;
            if let Some(sampled) = cached {
                fitting |= id == crate::demo::skirt::MANNEQUIN;
                candidates.push((skin, sampled, hidden));
            }
        }
        let mesh = super::hair_live::LiveMesh::collect_for(
            rig,
            candidates
                .iter()
                .map(|(skin, decoded, hidden)| (skin.as_ref(), decoded.as_ref(), *hidden)),
            true,
            |name| rig.names.get(name).is_some_and(|&j| cloth_joint(&rig.canonical_names[j])),
        );
        if fitting && mesh.is_some() {
            log::debug!("demo cloth: local fitting mesh supplied live cloth contacts");
        }
        (mesh, waiting.then_some(self.chest_decode_cache.generation))
    }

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
            let name = rig.canonical_names[j].as_str();
            rest[j].joint[0] = u32::from(cloth_joint(name));
            rest[j].joint[1] = u32::from(matches!(name, "mHipLeft" | "L_UPPER_LEG"));
            rest[j].joint[2] = u32::from(matches!(name, "mHipRight" | "R_UPPER_LEG"));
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
        let mut legs = LegFit::default();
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
                let mut leg_mesh = false;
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
                    if matches!(
                        name,
                        "mHipLeft"
                            | "L_UPPER_LEG"
                            | "mHipRight"
                            | "R_UPPER_LEG"
                            | "mKneeLeft"
                            | "mKneeRight"
                            | "L_LOWER_LEG"
                            | "R_LOWER_LEG"
                    ) {
                        leg_mesh |= bound.max.z - bound.min.z > 0.12;
                    }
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
                if !skirt
                    && (!leg_mesh
                        || Self::attachment_root(world, i)
                            .is_none_or(|r| r.pelvic || r.hair == Some(true) || r.jewelry != super::JewelryKind::None))
                {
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
                        legs.add(&reference, p);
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
                            // A diagonal from the outer hip is not the
                            // depth behind the seat. Measure the two central
                            // shapes along the forward axis only.
                            let r = if b >= 4 { (p.x - cap.a.x).abs() } else { p.distance(cap.at(p).0) };
                            if widths[b].len() < 4096 && r > 0.025 && r < 0.21 * scale {
                                widths[b].push(r);
                            }
                        }
                    }
                }
            }
        }
        for (band, (samples, r)) in widths
            .iter_mut()
            .zip([
                &mut sizes.thigh,
                &mut sizes.knee,
                &mut sizes.calf,
                &mut sizes.ankle,
                &mut sizes.pelvis,
                &mut sizes.seat,
            ])
            .enumerate()
        {
            if samples.len() >= 12 {
                let fraction = if band < 4 { 0.93 } else { 0.85 };
                *r = percentile(samples, fraction, *r).clamp(*r * 0.82, *r * 1.32);
            }
        }
        let neutral = Body::from_joints(rig, local, sizes)?;
        let mut pattern = Pattern::fit(points, rest, neutral, sizes)?;
        pattern.sections = legs.finish(&neutral);
        Some(pattern)
    }

    pub(super) fn pose_cloth(&mut self, world: &World, owner: Uuid, slot: usize, eye: Vec3, now: Instant) {
        let first = slot * anim::PALETTE_JOINTS;
        let frame = first + anim::AVATAR_CLOTH;
        if owner == world.agent_id {
            self.skin_binds.cloth_step = None;
        }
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
            Some((body, rotation, origin, gain, q, p))
        })();
        let Some((body, rotation, origin, gain, q, p)) = active else {
            self.cloth_motion.remove(&owner);
            return;
        };
        let skeleton = &self.skeletons[&owner];
        let Some(pattern) = skeleton.cloth.as_deref() else { return };
        let motion = self.cloth_motion.entry(owner).or_default();
        // Wake a resting skirt when the async decoder replaces the
        // temporary limb fit, even if the wearer has not taken a step.
        let key = (skeleton.signature, skeleton.appearance_gen, skeleton.chest_wait_gen);
        if motion.fit != Some(key) {
            motion.base = self.skin_binds.cloth_rest(owner, &self.avatar_lib.rig, &pattern.rest);
            motion.fit = Some(key);
            motion.surface = None;
            motion.quiet_for = 0.0;
            // A different attachment changing LOD need not restart the
            // skirt. Reset only when the actual cut changes appreciably.
            if motion
                .cut
                .is_none_or(|(length, columns)| columns != pattern.columns || (length - pattern.length).abs() > 0.035)
            {
                motion.at = None;
            }
        }
        const {
            assert!(WIDTH == super::hair_live::WIDTH && HEIGHT == super::hair_live::HEIGHT);
        }
        // Keep the same contact field for a sleeping dress. A tiny
        // movement near a silhouette otherwise flickers between the last
        // visible triangle and the fallback shape while the hem is still.
        let sleeping = motion.surface.is_some()
            && motion.quiet_for >= 0.80
            && motion
                .at
                .is_some_and(|last| now.saturating_duration_since(last).as_secs_f32() <= 0.16)
            && motion.near_rest(origin, rotation, body);
        let ready = if owner != world.agent_id {
            false
        } else if sleeping {
            true
        } else {
            let dt = motion
                .at
                .filter(|_| motion.origin.distance_squared(origin) <= 0.9 && motion.rotation.dot(rotation).abs() >= 0.70)
                .map_or(0.0, |last| now.saturating_duration_since(last).as_secs_f32());
            let surface = motion.surface.get_or_insert_with(Depths::new);
            surface.rays.fill([MISS; 2]);
            if let Some(mesh) = &skeleton.cloth_collider {
                // Work entirely in pelvis space, including at high altitude.
                // Keep completed hits if the triangle budget runs out.
                let to_pelvis = Mat4::from_rotation_translation(q, p).inverse();
                let _ = mesh.rasterize(
                    &self.palettes[first..first + anim::PALETTE_JOINTS],
                    to_pelvis,
                    glam::Vec2::new(Y0, Z0),
                    DENSITY,
                    |i, x| surface.hit(i, x),
                );
            }
            surface.complete_legs(&body, &pattern.sections);
            surface.finish(dt)
        };
        if !ready {
            motion.surface = None;
        }
        let dt = motion.at.map_or(0.0, |last| now.saturating_duration_since(last).as_secs_f32());
        let reset = motion.reset_needed(dt, origin, rotation) || motion.resting_body.is_some();
        motion.step(pattern, rotation, origin, body, now, local);
        motion.flip = !motion.flip;
        let data = motion.base + (REST + usize::from(motion.flip) * FRAME) as u32;
        let mut blocks = motion.pack(pattern, body);
        if let Some(surface) = &motion.surface {
            blocks[0].inverse_bind[0][2] = self.skin_binds.cloth_depths(motion.flip, &surface.blocks) as f32;
        }
        // A watched avatar may get the local coarse quality, but never
        // owns our fine solve. The pre-existing clothing controls gate both.
        if owner == world.agent_id && detail_enabled() {
            let strength = motion.detail_strength(dt, reset);
            if strength > 0.0 {
                let base = self.skin_binds.cloth_detail();
                let job = motion.detail_step(pattern, dt, reset, data, base);
                blocks[0].inverse_bind[3] = [
                    (base + u32::from(motion.flip) * aurora_render::ClothStep::BLOCKS) as f32,
                    job.grid[1] as f32,
                    strength,
                    0.0,
                ];
                self.skin_binds.cloth_step = Some(std::sync::Arc::new(job));
            }
        }
        self.skin_binds.cloth_frame(data, &blocks);
        self.palettes[frame] = [
            (rotation * Vec3::X).extend(motion.base as f32).to_array(),
            (rotation * Vec3::Y).extend(data as f32).to_array(),
            (rotation * Vec3::Z).extend(gain).to_array(),
            origin.extend(aurora_render::AVATAR_CLOTH_MARK).to_array(),
        ];
    }
}

fn detail_enabled() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("AURORA_CLOTH_NEDO").as_deref() != Ok("0"))
}

#[derive(Clone, Copy, Default)]
struct Particle {
    p: Vec3,
    draped: Vec3,
    raw_swing: Vec3,
    swing: Vec3,
    before: Vec3,
    velocity: Vec3,
    goal: Vec3,
    outward: Vec3,
    support: f32,
    facing: f32,
    fold: Vec3,
}

#[derive(Default)]
pub(super) struct Motion {
    fit: Option<(Option<u64>, u64, Option<u64>)>,
    base: u32,
    flip: bool,
    at: Option<Instant>,
    rotation: Quat,
    origin: Vec3,
    nodes: Vec<Particle>,
    surface: Option<Depths>,
    cut: Option<(f32, [usize; COLS])>,
    // A short pose average distinguishes sustained movement from
    // single-frame joint noise without delaying incoming contacts.
    reference: Option<(Vec3, Quat, Body)>,
    activity: f32,
    flow: f32,
    detail: f32,
    resting_body: Option<Body>,
    quiet_for: f32,
    quiet_pose: Option<(Vec3, Quat, Body)>,
}

impl Motion {
    fn reset_needed(&self, dt: f32, origin: Vec3, rotation: Quat) -> bool {
        !(0.0001..=0.16).contains(&dt)
            || self.origin.distance_squared(origin) > 0.9
            || self.rotation.dot(rotation).abs() < 0.70
            || self.nodes.len() != N
    }

    fn detail_strength(&mut self, dt: f32, reset: bool) -> f32 {
        // Ease back to the settled coarse pose before sleeping. A slight
        // change of velocity mid-fade must not jump to full strength.
        if reset {
            self.detail = 0.0;
        }
        // A slow weight shift can wake the guides long before a step.
        // Modulate the residual continuously instead of replaying a full
        // detail burst each time the pose leaves the rest tolerance.
        let target = 0.24 + 0.76 * self.flow;
        let fade = 1.0 - ramp(0.22, 0.74, self.quiet_for);
        let step = dt.clamp(0.0, 0.025);
        self.detail = (self.detail + (target - self.detail).clamp(-3.5 * step, 7.0 * step)).min(fade);
        ramp(0.0, 1.0, self.detail) * 0.85
    }

    fn detail_step(&self, pattern: &Pattern, dt: f32, reset: bool, data: u32, base: u32) -> aurora_render::ClothStep {
        let rows = if pattern.length > 0.48 { 25 } else { 17 };
        let mask = pattern
            .columns
            .iter()
            .enumerate()
            .fold(0, |bits, (i, &source)| bits | (u32::from(i == source) << i));
        let grid =
            |point: &dyn Fn(usize) -> Vec3| std::array::from_fn(|r| std::array::from_fn(|c| point(r * COLS + c).extend(0.0).to_array()));
        aurora_render::ClothStep {
            timing: [
                dt.clamp(1.0 / 240.0, 1.0 / 45.0),
                pattern.length,
                self.flow.clamp(0.0, 1.0),
                f32::from(reset),
            ],
            grid: [data, rows, mask, base],
            down: (self.rotation.conjugate() * Vec3::NEG_Z).extend(f32::from(self.flip)).to_array(),
            rest: grid(&|i| pattern.grid[i]),
            guide: grid(&|i| self.nodes[i].draped),
        }
    }

    // A toe can travel much farther than a fitted hem. Only count the
    // part of a limb within reach, including a lifted knee or crossed foot.
    fn limb_motion(a: &Capsule, b: &Capsule, length: f32) -> f32 {
        let distance = |p: Vec3, q: Vec3| {
            let depth = -p.z.max(q.z);
            let reach = ((length + 0.19) / depth.max(0.01)).min(1.0);
            let influence = reach * (1.0 - ramp(length + 0.27, length + 0.54, depth));
            p.distance_squared(q) * influence * influence
        };
        distance(a.a, b.a).max(distance(a.b, b.b))
    }

    fn activity(&mut self, origin: Vec3, rotation: Quat, body: Body, dt: f32) -> f32 {
        let length = self.cut.map_or(1.0, |(length, _)| length);
        let Some((pivot, q, legs)) = &mut self.reference else {
            self.reference = Some((origin, rotation, body));
            self.activity = 0.0;
            return 0.0;
        };
        let blend = 1.0 - (-13.0 * dt).exp();
        // A radian at the pelvis moves a knee about half a metre.
        let mut motion = pivot.distance_squared(origin).max(1.0 - q.dot(rotation).abs().min(1.0).powi(2));
        *pivot = pivot.lerp(origin, blend);
        *q = q.slerp(rotation, blend);
        for (a, b) in legs.0.iter_mut().zip(&body.0) {
            motion = motion.max(Self::limb_motion(a, b, length));
            a.a = a.a.lerp(b.a, blend);
            a.b = a.b.lerp(b.b, blend);
        }
        // Let a real step act immediately and ease back into damping.
        self.activity = ramp(0.005, 0.020, motion.sqrt()).max(self.activity * (-12.0 * dt).exp());
        self.activity
    }

    fn near_rest(&self, origin: Vec3, rotation: Quat, body: Body) -> bool {
        let length = self.cut.map_or(1.0, |(length, _)| length);
        self.quiet_pose.is_some_and(|(pivot, q, legs)| {
            pivot.distance_squared(origin) < 0.008f32.powi(2)
                && q.dot(rotation).abs() > 0.99998
                && legs
                    .0
                    .iter()
                    .zip(&body.0)
                    .all(|(a, b)| Self::limb_motion(a, b, length) < 0.005f32.powi(2))
        })
    }

    // Use the same incoming velocities for both ends of each edge.
    // Equal and opposite exchanges preserve the panel's overall swing.
    fn share_velocity(&mut self, pattern: &Pattern, flex: &[f32; ROWS], coupling: f32) {
        let incoming: [Vec3; N] = std::array::from_fn(|i| self.nodes[i].velocity);
        for edge in &pattern.edges {
            // Use only actual fabric edges, never diagonals or
            // links spanning a fold, an open slit or the pinned row.
            if edge.give == 0.0 && edge.a >= COLS {
                let impulse = (incoming[edge.b] - incoming[edge.a]) * (coupling * flex[edge.b / COLS]);
                self.nodes[edge.a].velocity += impulse;
                self.nodes[edge.b].velocity -= impulse;
            }
        }
    }

    /// Simulate in a moving pelvis frame, carrying velocity across
    /// rotations. A discontinuity puts the cloth directly on its new
    /// supports rather than turning a teleport into a large impulse.
    fn step(&mut self, pattern: &Pattern, rotation: Quat, origin: Vec3, body: Body, now: Instant, local: bool) {
        let dt = self.at.map_or(0.0, |t| now.saturating_duration_since(t).as_secs_f32());
        if self.at.is_some() && dt < 0.0001 {
            return;
        }
        self.at = Some(now);
        let reset = self.reset_needed(dt, origin, rotation);
        if reset {
            self.reference = None;
            self.flow = 0.0;
            self.resting_body = None;
        }
        self.cut = Some((pattern.length, pattern.columns));
        let active = self.activity(origin, rotation, body, dt);
        // Compare with the start of the quiet interval as well as the
        // moving reference. A slow lean can build up enough to wake us.
        let quiet = !reset && self.near_rest(origin, rotation, body);
        if quiet {
            // Do not anchor the entire rest interval to the first noisy
            // frame. Centre it once after the short reference has settled.
            if self.quiet_for < 0.14 && self.quiet_for + dt >= 0.14 && active < 0.10 {
                self.quiet_pose = self.reference;
            }
            self.quiet_for += dt;
            if self.quiet_for >= 0.80 {
                // Hold the same joint fallback as the depth samples.
                // Keep the moving frame current, otherwise waking injects
                // the entire displacement since sleep in one substep.
                self.flow = 0.0;
                self.resting_body.get_or_insert(body);
                self.origin = origin;
                self.rotation = rotation;
                for n in &mut self.nodes {
                    n.velocity = Vec3::ZERO;
                    n.raw_swing = Vec3::ZERO;
                    n.swing = Vec3::ZERO;
                }
                return;
            }
        } else {
            self.quiet_pose = Some((origin, rotation, body));
            self.quiet_for = 0.0;
        }
        let waking = self.resting_body.take().is_some();
        let settle = ramp(0.16, 0.75, self.quiet_for);
        // Let flex build over a few frames and decay smoothly into the
        // original rest pose. Small idle joint changes cannot excite it.
        let moving = ramp(0.07, 0.75, active);
        let rate = if moving > self.flow { 22.0 } else { 7.5 };
        self.flow += (moving - self.flow) * (1.0 - (-rate * dt).exp());
        let down = rotation.conjugate() * Vec3::NEG_Z;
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
        let upright = body.upright();
        let long = ramp(0.12, 0.42, pattern.length);
        // A silk panel resists stretch, but bends and shears freely.
        // Keep the waistband firm and increase compliance down the grain.
        let flex: [f32; ROWS] = std::array::from_fn(|row| {
            let u = row as f32 / (ROWS - 1) as f32;
            self.flow * (1.0 - settle) * (0.50 + 0.50 * long) * ramp(0.06, 0.70, u) * ramp(0.035, 0.20, u * pattern.length)
        });
        let split = pattern.split();
        let tilt = ramp(0.004, 0.10, down.with_z(0.0).length());
        let drape = if split {
            long * upright * (1.0 - ramp(0.12, 0.46, down.with_z(0.0).length()))
        } else {
            0.0
        };
        // Transport the crosswise direction too, or a sideways fold
        // aligns the panel width with its length and pinches the hem.
        let roll = if split {
            (Quat::from_rotation_arc(Vec3::NEG_Z, down) * Vec3::Y - Vec3::Y) * (1.0 - ramp(0.75, 0.98, down.z))
        } else {
            Vec3::ZERO
        };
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
                // Let the unsupported length fall in world space. A short
                // curved transition at the hip keeps material length even
                // when the wearer is horizontal. Inward gravity still has
                // to go around the body and over a raised thigh.
                let facing = direction(k);
                // A split edge still belongs to the front or back flap,
                // even where it curves around the side of the leg.
                node.facing = facing.x * if split { 1.0 + 2.0 * ramp(0.14, 0.24, d) } else { 1.0 };
                // An open panel can also fall sideways. Use the panel's
                // overall facing so its two edges take the same turn.
                let free_side = if split {
                    ramp(-0.28, -0.015, down.x * facing.x.signum())
                } else {
                    ramp(-0.12, 0.24, down.dot(node.outward))
                };
                let hanging = long * tilt * free_side;
                let held = 0.048 + 0.075 * (-facing.x).max(0.0);
                let loose = (d - held).max(0.0);
                let bend = loose.min(0.085);
                let arc = (Vec3::NEG_Z + down).normalize_or(down);
                let fall = panel + roll * (panel.y * ramp(0.0, 0.21, loose)) - Vec3::Z * d.min(held) + arc * bend + down * (loose - bend);
                let hang = hanging * ramp(0.0, 0.065, loose);
                node.goal = node.goal.lerp(fall, hang);
                // A front flap is suspended at the waist. The rigid profile
                // of the uploaded skirt can arch out well past both knees.
                // Relax that profile below the hip and let contact, not the
                // forward-most leg across the entire skirt, stop each strip.
                let open = if split { long * upright * ramp(0.075, 0.33, d) } else { 0.0 };
                if split && facing.x > 0.0 {
                    let lean = ramp(0.12, 0.46, down.x);
                    let anchor = pattern.grid[k].x;
                    let plumb = anchor + (fall.x - panel.x);
                    // Below the upper contact a free strip can tuck inward.
                    // Release it to full world gravity as the wearer leans.
                    let tucked = 0.32 * pattern.sizes.pelvis + 0.45 * (fall.x - panel.x).max(-0.05);
                    let target = tucked + (plumb - tucked) * lean;
                    node.goal.x += (target - node.goal.x).min(0.0) * open;
                }
                node.fold = advance * (front * support * (1.0 - hang) * (1.0 - open));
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
                node.support -= hang * loose;
                if open > 0.0 {
                    // A strip can pass through real space between the legs.
                    // The two independent contacts below still apply.
                    node.support -= open * (node.support - node.goal.dot(node.outward) + 0.12).max(0.0);
                }
                let tailored = node.goal;
                node.goal += node.outward * (node.support - node.goal.dot(node.outward)).max(0.0);
                if let Some(surface) = &self.surface {
                    node.goal = surface.contact(tailored, node.goal, node.facing, upright);
                }

                if reset {
                    node.p = node.goal;
                    node.velocity = Vec3::ZERO;
                }
            }
        }
        // At most four neighbours share velocity at each particle.
        // Keep their combined contribution below one even at long steps.
        let coupling = 0.23 * (1.0 - (-38.0 * h).exp());
        let mut old_rot = if reset { rotation } else { self.rotation };
        let mut old_pos = if reset { origin } else { self.origin };
        for sub in 1..=steps {
            let t = sub as f32 / steps as f32;
            let q = self.rotation.slerp(rotation, t);
            let p = self.origin.lerp(origin, t);
            // The waist follows the actual pelvis. Couple only sustained
            // motion into inertia so a noisy joint cannot shake the hem.
            let inertia = 0.035 + 0.965 * active;
            // A fast animation blend can rotate a long panel through a
            // leg before the first projection. Carry the excess turn and
            // translation with the wearer, leaving normal sway unchanged.
            let turn = q.conjugate() * old_rot;
            // The quaternion vector has length sin(angle / 2). At
            // substep scale this limits inertial lag to about 4.2 rad/s.
            let angular = (2.1 * h / turn.xyz().length().max(1e-6)).min(1.0);
            let delta = Quat::IDENTITY.slerp(turn, inertia * angular);
            let shift = q.conjugate() * (old_pos - p).clamp_length_max(1.30 * h) * inertia;
            let gravity = q.conjugate() * (Vec3::NEG_Z * 9.81);
            old_rot = q;
            old_pos = p;
            if self.flow > 0.001 {
                self.share_velocity(pattern, &flex, coupling);
            }
            // Integrate gravity and a weak restoring force for the
            // tailored silhouette. The bottom has the most freedom.
            for (i, node) in self.nodes.iter_mut().enumerate() {
                if i < COLS {
                    node.p = node.goal;
                    continue;
                }
                let u = (i / COLS) as f32 / (ROWS - 1) as f32;
                node.before = delta * node.p + shift;
                let softness = flex[i / COLS];
                let omega = (22.0 - 11.0 * u) * (1.0 - 0.215 * softness);
                let a = (node.goal - node.before) * (omega * omega) + gravity;
                let drag = (12.0 - 4.0 * u) * (1.0 - 0.12 * softness) + settle * 22.0 + 14.0 * (1.0 - active);
                // The upper panel is carried along by the outfit. Taper
                // this drag away towards the freely trailing hem.
                let carry = 0.80 * self.flow * (1.0 - ramp(0.10, 0.94, u));
                let carried = (node.p - node.before).clamp_length_max(2.5 * h) * (carry / h);
                node.velocity = carried.lerp(delta * node.velocity + a * h, (-drag * h).exp());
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
                    // Relax diagonal shear and two-row bending first.
                    // Restore their full strength before a fold can collapse.
                    let strain = 1.0 - edge.length / length;
                    let give = edge.give * flex[edge.b / COLS] * (1.0 - ramp(0.06, 0.22, strain.abs()));
                    let correction = delta * (strain * (edge.stiffness - give));
                    let share = if edge.a < COLS { 0.0 } else { 0.5 };
                    self.nodes[edge.a].p += share * correction;
                    self.nodes[edge.b].p -= (1.0 - share) * correction;
                }
                // Resist a local fold along the grain, keeping the curvature
                // of the original cut and the posture under a seated skirt.
                for i in COLS..N - COLS {
                    let offset = |n: Particle| n.p - n.goal;
                    let avg = (offset(self.nodes[i - COLS]) + offset(self.nodes[i + COLS])) * 0.5;
                    let correction = (avg - offset(self.nodes[i])) * (0.24 - 0.196 * flex[i / COLS]);
                    self.nodes[i].p += correction;
                }
                for (i, node) in self.nodes.iter_mut().enumerate().skip(COLS) {
                    let d = (i / COLS) as f32 * spacing;
                    // A loose tether prevents a row inverting if a knee
                    // moves through it in one frame. Contact always wins.
                    node.p = node.goal + (node.p - node.goal).clamp_length_max(0.046 + 0.55 * d);
                    node.p += ((node.goal - node.p).dot(node.fold) - 0.026).max(0.0) * node.fold;
                    // A departing knee can launch a light flap much farther
                    // than the stride. Take up excess slack gently, before
                    // contact, leaving the first few centimetres free.
                    if drape > 0.0 {
                        let offset = (node.p - node.goal).with_z(0.0);
                        let slack = 0.035 + 0.062 * d;
                        node.p -= (offset - offset.clamp_length_max(slack)) * (0.12 * drape);
                    }
                    let free = node.p;
                    node.p += node.outward * (node.support - node.p.dot(node.outward)).max(0.0);
                    for (j, cap) in body.0.iter().enumerate() {
                        cap.project(&mut node.p, if j < 6 { 0.010 } else { 0.004 }, node.outward);
                    }
                    if let Some(surface) = &self.surface {
                        node.p = surface.contact(free, node.p, node.facing, upright);
                    }
                }
            }
            for n in self.nodes.iter_mut().skip(COLS) {
                if !n.p.is_finite() {
                    n.p = n.goal;
                }
                if !reset && settle > 0.0 {
                    n.p = n.p.lerp(n.before, 0.92 * settle);
                }
                n.velocity = if reset {
                    Vec3::ZERO
                } else {
                    // A positional contact correction is not an impulse.
                    // Keep tangential motion, but limit the kinetic energy
                    // a projection can add, especially at high frame rates.
                    let budget = n.velocity.length() + (2.0 + 60.0 * active) * h;
                    ((n.p - n.before) / h).clamp_length_max(budget.min(4.8))
                };
            }
        }
        // Irregular substep counts can slightly change the last projection
        // of a resting fold. Filter the guide displacement once per frame,
        // outside the velocity loop. Keep one rate across the panel so the
        // trim cannot lag its neighbours. Retain a short response even
        // on fast steps. The shader still tests contact in the current pose.
        let keep = if reset || (waking && active > 0.85) {
            0.0
        } else {
            (-dt * (15.0 + 24.0 * active)).exp()
        };
        // Follow only changes in the simulated offset at a fitted hip.
        // Constant pressure on a guide must not lift a pleat indefinitely.
        // Ignore the solver settling against a new body on equip. A real
        // step wakes this channel through the same activity filter as flex.
        let excitation = ramp(0.0, 0.35, self.flow);
        let decay = (-dt * (4.5 + 16.0 * settle)).exp();
        let follow = 1.0 - (-24.0 * dt).exp();
        for (i, node) in self.nodes.iter_mut().enumerate() {
            // Follow the outward normal faster than the release. Keep a
            // little damping so an isolated guide cannot flick the trim.
            let lag = (node.draped - node.p) * keep;
            let draped = node.p + lag - node.outward * (0.6 * lag.dot(node.outward).min(0.0));
            node.raw_swing = if reset {
                Vec3::ZERO
            } else {
                (node.raw_swing + (draped - node.draped) * excitation) * decay
            };
            // A crossing knee can move a contact guide through the entire
            // swing range in one frame. Limit that secondary motion before
            // filtering it so the stored impulse cannot kick the hem back.
            let drop = -pattern.grid[i].z;
            let target = node.raw_swing.with_z(node.raw_swing.z * 0.34).clamp_length_max(0.14 * drop);
            node.swing = if reset { Vec3::ZERO } else { node.swing.lerp(target, follow) };
            node.draped = draped;
        }
        self.origin = origin;
        self.rotation = rotation;
    }

    fn pack(&self, pattern: &Pattern, body: Body) -> [SkinBind; FRAME] {
        let body = self.resting_body.unwrap_or(body);
        let mut out = [EMPTY; FRAME];
        // Keep fitted pleats on the moving hip. Release to the full
        // simulation over the thigh, scaled by the wearer's knee height.
        // A seated lap and long split panels still need the whole solver.
        let split = pattern.split();
        let knee = (-0.5 * (pattern.neutral.0[0].b.z + pattern.neutral.0[1].b.z)).clamp(0.32, 0.74);
        let upright = body.upright();
        let open = if split { ramp(0.60, 1.05, pattern.length / knee) } else { 0.0 };
        // Let the guides lift the front before both rising knees can
        // overtake the fitted layer, including on the way out of a sit.
        // A forward lean rotates the pelvis away from vertical too.
        // Keep the skirt fitted while the legs still point down in world space.
        let legs = body.thigh_direction();
        let standing = (-legs.z).max(-(self.rotation * legs).z);
        // A single raised knee is not a seated lap. On a short closed
        // skirt a planted leg still carries the side pleats. Use its
        // vertical support while the opposite knee comes up, then fade
        // back to the shared direction for longer panels and sitting.
        let shared = ramp(0.80, 0.92, standing);
        let short = if split {
            0.0
        } else {
            1.0 - ramp(0.46, 0.82, pattern.length / knee)
        };
        let mut hold = shared * (1.0 - open);
        if short > 0.0 && shared < 1.0 {
            let planted = |leg: Capsule| {
                let axis = (leg.b - leg.a).normalize_or_zero();
                -(self.rotation * axis).z
            };
            let support = ramp(0.80, 0.92, planted(body.0[0]).max(planted(body.0[1])));
            hold += short * (support - shared).max(0.0);
        }
        let waist = (pattern.length * 0.48).min(0.13);
        let (start, end) = if hold > 0.0 { (knee * 0.46, knee * 0.94) } else { (0.0, waist) };
        // cloth_pose uses the same transition for the fitted vertex and
        // the lighting frame. The waistband pins both kinds of motion.
        out[0].inverse_bind[0] = [pattern.length, end, 0.0, upright];
        out[0].inverse_bind[1] = [if split { 1.0 } else { 0.0 }, waist, start, hold];
        if !split && hold > 0.0 {
            out[0].inverse_bind[2] = body.thigh_pitch_difference(&pattern.neutral);
        }
        for row in 0..ROWS {
            let drop = -pattern.grid[row * COLS].z;
            let fitted = hold * (1.0 - ramp(start, end, drop));
            for (col, &source) in pattern.columns.iter().enumerate() {
                let i = row * COLS + col;
                let j = row * COLS + source;
                let node = &self.nodes[j];
                let offset = node.draped - pattern.grid[j];
                out[1 + i / 4].inverse_bind[i % 4] = offset.lerp(node.swing, fitted).extend(0.0).to_array();
            }
        }
        for (i, cap) in body.0.into_iter().enumerate() {
            let m = &mut out[1 + N / 4 + i / 2].inverse_bind;
            m[2 * (i % 2)] = cap.a.extend(cap.r0).to_array();
            m[2 * (i % 2) + 1] = cap.b.extend(cap.r1).to_array();
        }
        out
    }
}

impl Scene {
    /// Rigged skirt with a pinned waist and fine pleats. An open cut
    /// really omits the side panels, including their vertices.
    pub fn install_demo_cloth(
        &mut self,
        renderer: &mut aurora_render::Renderer,
        length: f32,
        split: bool,
        fitting: Option<&crate::demo::skirt::Fitting>,
    ) {
        use super::jobs::{FaceGeom, PreparedGeom};
        let id = crate::demo::skirt::CLOTH_MESH;
        let rig = &self.avatar_lib.rig;
        let rest = rig.world_with(&rig.local_rot, Vec3::ZERO, &rig.local_pos, &rig.scale);
        let pelvis = rest[rig.pelvis];
        let mut binding = aurora_assets::SkinInfo {
            joint_names: vec!["mPelvis".into()],
            inverse_bind: vec![pelvis.inverse()],
            ..Default::default()
        };
        if fitting.is_some() {
            for name in ["mHipLeft", "mHipRight"] {
                if let Some(&j) = rig.names.get(name) {
                    binding.joint_names.push(name.into());
                    binding.inverse_bind.push(rest[j].inverse());
                }
            }
        }
        let fitted_legs = binding.joint_names.len() == 3;
        self.meshes.insert_demo_skin(id, binding);
        let mut skin = Vec::new();
        let mut vertices = Vec::new();
        let mut indices = Vec::new();
        let panels: &[(f32, f32)] = if split { &[(-0.105, 0.21), (0.395, 0.21)] } else { &[(0.0, 1.0)] };
        for &(start, width) in panels {
            let first = vertices.len() as u16;
            for y in 0..=40u16 {
                let t = f32::from(y) / 40.0;
                for x in 0..=64u16 {
                    let u = start + width * f32::from(x) / 64.0;
                    let a = u * std::f32::consts::TAU;
                    let normal = Vec3::new(a.cos(), a.sin(), 0.0);
                    let r = 0.02 * t + 0.012 * t * (a * 12.0).sin();
                    let drop = (length + 0.04) * t - 0.04;
                    let p = if let Some(body) = fitting {
                        let radial = body.radius(y as usize, normal);
                        // Keep the hem free below the hips.
                        let radius = radial.max(0.12 + 0.065 * normal.y.abs());
                        normal * (radius + r) - Vec3::Z * drop
                    } else {
                        Vec3::new((0.175 + r) * normal.x, (0.235 + r) * normal.y, -drop)
                    };
                    // The hem of a fitted skirt inherits the authored thigh
                    // motion before the simulation and the final contacts.
                    let legs = if fitted_legs {
                        (65535.0 * ramp(0.04, 0.215, drop)) as u16
                    } else {
                        0
                    };
                    let left = (f32::from(legs) * ramp(-0.035, 0.035, p.y)) as u16;
                    skin.push(aurora_render::SkinVertex {
                        joints: if fitted_legs { [0, 1, 2, 0] } else { [0; 4] },
                        weights: [u16::MAX - legs, left, legs - left, 0],
                    });
                    vertices.push(aurora_render::Vertex::new(
                        pelvis.transform_point3(p).to_array(),
                        normal.to_array(),
                        [u, t],
                    ));
                    if x < 64 && y < 40 {
                        let k = first + 65 * y + x;
                        indices.extend([k, k + 65, k + 66, k, k + 66, k + 1]);
                    }
                }
            }
        }
        for lod in 0..4 {
            let face = FaceGeom {
                vertices: vertices.clone(),
                indices: indices.clone(),
                skin: Some(skin.clone()),
            };
            self.upload_geom(
                renderer,
                GeomKey::Mesh { id, lod, alt: 0 },
                PreparedGeom::new(vec![Some(face)], Vec3::splat(-1.5), Vec3::splat(1.5), true, None),
            );
        }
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

    fn panels() -> Box<Pattern> {
        let mut points = skirt_points(0.88);
        points.retain(|p| p.y.abs() < 0.091);
        Pattern::fit(points, vec![], body(0.0, 0.0, 0.0), sizes()).unwrap()
    }

    #[test]
    fn detail_follows_the_cut_clamps_stalls_and_sleeps_before_the_guides() {
        let mut motion = Motion::default();
        let mut now = Instant::now();
        for pat in [pattern(0.29), pattern(0.88), panels()] {
            let legs = body(0.0, 0.0, 0.0);
            motion.step(&pat, Quat::IDENTITY, Vec3::ZERO, legs, now, true);
            let job = motion.detail_step(&pat, 0.5, true, 257, 340);
            assert_eq!(job.grid[1], if pat.length > 0.48 { 25 } else { 17 });
            assert_eq!(job.grid[2] != 0xffff, pat.split());
            assert!(job.timing[0] < 0.023);
            assert_eq!(job.timing[3], 1.0);
            assert_eq!(job.rest[8][15], pat.grid[N - 1].extend(0.0).to_array());
            assert_eq!(job.guide[4][8], motion.nodes[72].draped.extend(0.0).to_array());
            motion.detail_strength(0.0, true);
            let mut peak = 0.0_f32;
            for _ in 0..65 {
                now += std::time::Duration::from_millis(16);
                motion.step(&pat, Quat::IDENTITY, Vec3::ZERO, legs, now, true);
                peak = peak.max(motion.detail_strength(0.016, false));
            }
            assert!((0.08..0.15).contains(&peak));
            assert_eq!(motion.detail, 0.0);
            assert!(motion.resting_body.is_some());
            now += std::time::Duration::from_millis(200);
        }
    }

    #[test]
    fn motion_spreads_only_to_connected_cloth_without_losing_the_swing() {
        let pat = panels();
        let mut motion = Motion {
            nodes: vec![Particle::default(); N],
            ..Default::default()
        };
        let k = 4 * COLS;
        motion.nodes[k].velocity = Vec3::Y;
        motion.share_velocity(&pat, &[1.0; ROWS], 0.12);
        // The front panel wraps around column zero. A single substep
        // reaches the adjacent row and column on either side, no further.
        for (i, node) in motion.nodes.iter().enumerate() {
            if [k, k - COLS, k + COLS, k + 1, k + COLS - 1].contains(&i) {
                assert!(node.velocity.y > 0.0 && node.velocity.y < 1.0, "node {i}");
            } else {
                assert_eq!(node.velocity, Vec3::ZERO, "node {i}");
            }
        }
        let total: Vec3 = motion.nodes.iter().map(|n| n.velocity).sum();
        assert!(total.distance(Vec3::Y) < 1e-6);
    }

    #[test]
    fn a_soft_hem_follows_through_on_a_sway_and_settles_at_rest() {
        for pat in [panels(), pattern(0.88)] {
            for hz in [30, 60, 120] {
                let start = Instant::now();
                let mut motion = Motion::default();
                let tip = (ROWS - 1) * COLS + COLS / 2;
                let knee = (ROWS / 2) * COLS + COLS / 2;
                let mut rest = Vec3::ZERO;
                let mut travel = 0.0_f32;
                let mut stretch = 1.0_f32;
                for i in 0..=4 * hz {
                    let t = i as f32 / hz as f32;
                    let wave = (0.98 * (t - 1.0) * std::f32::consts::TAU).sin() * ramp(0.92, 1.22, t) * (1.0 - ramp(2.67, 3.0, t));
                    let origin = Vec3::Y * (0.062 * wave);
                    motion.step(&pat, Quat::IDENTITY, origin, pat.neutral, start + Duration::from_secs_f32(t), true);
                    let offset = motion.nodes[tip].draped - motion.nodes[knee].draped;
                    if i == hz * 9 / 10 {
                        rest = offset;
                    }
                    if i >= hz {
                        travel = travel.max(offset.distance(rest));
                        for edge in &pat.edges {
                            if edge.give == 0.0 && pat.columns[edge.a % COLS] == edge.a % COLS {
                                let length = motion.nodes[edge.b].draped.distance(motion.nodes[edge.a].draped);
                                stretch = stretch.max(length / edge.length);
                            }
                        }
                    }
                }
                let range = if pat.split() { 0.022..0.040 } else { 0.016..0.036 };
                assert!(range.contains(&travel), "{hz} Hz, hem travel {travel} m");
                assert!(stretch < 1.17, "{hz} Hz, edge stretch {stretch}");
                assert!(motion.resting_body.is_some());
                assert_eq!(motion.flow, 0.0);
                assert_eq!(motion.nodes[tip].velocity, Vec3::ZERO);
            }
        }
    }

    #[test]
    fn a_short_skirt_keeps_its_fit_on_equip_and_swings_only_with_motion() {
        let pat = pattern(0.22);
        let legs = body(0.0, 0.0, 0.28);
        let rot = Quat::from_rotation_y(0.28);
        let start = Instant::now();
        for hz in [30, 60, 120] {
            let mut motion = Motion::default();
            let mut peak = 0.0_f32;
            for i in 0..=4 * hz {
                let t = i as f32 / hz as f32;
                let wave = (t * std::f32::consts::TAU).sin() * ramp(1.0, 1.3, t) * (1.0 - ramp(2.7, 3.0, t));
                let origin = Vec3::Y * (0.062 * wave);
                motion.step(&pat, rot, origin, legs, start + Duration::from_secs_f32(t), true);
                let packed = motion.pack(&pat, legs);
                let header = packed[0].inverse_bind;
                assert!(header[1][2] >= pat.length && header[1][3] == 1.0);
                for j in 0..N {
                    let delta = Vec3::from_slice(&packed[1 + j / 4].inverse_bind[j % 4]);
                    if i < hz || i == 4 * hz || j < COLS {
                        assert_eq!(delta, Vec3::ZERO, "{hz} Hz, frame {i}, node {j}");
                    }
                    if j >= N - COLS {
                        peak = peak.max(delta.length());
                    }
                }
            }
            assert!((0.006..0.036).contains(&peak), "{hz} Hz, peak {peak} m");
        }
    }

    #[test]
    fn one_raised_knee_keeps_the_short_hem_on_its_supporting_leg() {
        let start = Instant::now();
        for length in [0.13, 0.202] {
            let pat = pattern(length);
            for sign in [-1.0, 1.0] {
                for hz in [30, 60, 120] {
                    let mut motion = Motion::default();
                    let mut peak = 0.0_f32;
                    for frame in 0..=2 * hz {
                        let t = frame as f32 / hz as f32;
                        let lift = 0.71 * (ramp(0.10, 0.36, t) - ramp(0.62, 0.88, t));
                        // One hip flexes through twice the mean pitch. Its
                        // opposite thigh stays vertical through the turn.
                        let legs = body(sign * lift, 0.0, lift);
                        let turn = Quat::from_rotation_z(0.45 * lift);
                        motion.step(&pat, turn, Vec3::ZERO, legs, start + Duration::from_secs_f32(t), true);
                        let frame_data = motion.pack(&pat, legs);
                        assert_eq!(frame_data[0].inverse_bind[1][3], 1.0);
                        for col in [COLS / 4, 3 * COLS / 4] {
                            let i = N - COLS + col;
                            let swing = Vec3::from_slice(&frame_data[1 + i / 4].inverse_bind[i % 4]);
                            assert!(swing.length() <= length * 0.141);
                            peak = peak.max(swing.length());
                            if frame == 2 * hz {
                                assert_eq!(swing, Vec3::ZERO);
                            }
                        }
                    }
                    assert!(peak > 0.002, "the side hem should still swing at {hz} Hz");
                }
            }
        }
    }

    #[test]
    fn one_leg_support_fades_with_length_and_releases_on_a_seated_lap() {
        let raised = body(0.71, 0.0, 0.71);
        let seated = body(0.0, 0.0, 1.35);
        let support = |pat: &Pattern, legs| {
            let mut motion = Motion::default();
            motion.step(pat, Quat::IDENTITY, Vec3::ZERO, legs, Instant::now(), true);
            motion.pack(pat, legs)[0].inverse_bind[1][3]
        };
        let mid = support(&pattern(0.32), raised);
        assert!(mid > 0.0 && mid < 1.0);
        assert_eq!(support(&pattern(0.20), seated), 0.0);
        assert_eq!(support(&pattern(0.84), raised), 0.0);
        assert_eq!(support(&panels(), raised), 0.0);
    }

    #[test]
    fn long_open_panels_and_a_seated_lap_keep_the_full_drape() {
        for (pat, legs) in [(panels(), body(0.26, 0.0, 0.0)), (pattern(0.22), body(0.0, 0.0, 1.5))] {
            let mut motion = Motion::default();
            motion.step(&pat, Quat::IDENTITY, Vec3::ZERO, legs, Instant::now(), true);
            let packed = motion.pack(&pat, legs);
            assert_eq!(packed[0].inverse_bind[1][3], 0.0);
            for i in 0..N {
                let j = i / COLS * COLS + pat.columns[i % COLS];
                let delta = motion.nodes[j].draped - pat.grid[j];
                assert_eq!(packed[1 + i / 4].inverse_bind[i % 4], delta.extend(0.0).to_array());
            }
        }
    }

    #[test]
    fn a_standing_lean_does_not_switch_short_pleats_to_a_seated_lap() {
        let pat = pattern(0.22);
        let start = Instant::now();
        for hz in [30, 60, 120] {
            let mut motion = Motion::default();
            let mut previous = [Vec3::ZERO; COLS];
            let mut peak = 0.0f32;
            for frame in 0..=3 * hz {
                let t = frame as f32 / hz as f32;
                let lean = 0.22 + 0.55 * (ramp(0.35, 0.57, t) - ramp(1.15, 1.37, t));
                let stride = 0.36 * (t * 8.0).sin() * (1.0 - ramp(1.4, 1.8, t));
                let legs = body(stride, -0.11, lean);
                let rot = Quat::from_rotation_y(lean);
                motion.step(&pat, rot, Vec3::ZERO, legs, start + Duration::from_secs_f32(t), true);
                let packed = motion.pack(&pat, legs);
                assert_eq!(packed[0].inverse_bind[1][3], 1.0);
                for (col, last) in previous.iter_mut().enumerate() {
                    let j = N - COLS + col;
                    let offset = Vec3::from_slice(&packed[1 + j / 4].inverse_bind[j % 4]);
                    peak = peak.max(offset.length());
                    let speed = last.distance(offset) * hz as f32;
                    assert!(speed < 1.0, "{hz} Hz, {frame}, {col}: {speed} m/s");
                    if frame == 3 * hz {
                        assert_eq!(offset, Vec3::ZERO);
                    }
                    *last = offset;
                }
            }
            assert!((0.005..0.032).contains(&peak), "{hz} Hz: {peak} m");
        }
    }

    #[test]
    fn a_front_pleat_shares_only_the_unequal_pitch_of_the_thighs() {
        let pat = pattern(0.22);
        let rest = body(0.0, 0.0, 0.0);
        let lean = body(0.0, 0.0, 0.56);
        let [s, c, _, _] = lean.thigh_pitch_difference(&rest);
        assert!(s.abs() < 1e-6 && c.abs() < 1e-6);
        let start = Instant::now();
        for stride in [-0.42f32, 0.42] {
            let legs = body(stride, 0.0, 0.2);
            let mut motion = Motion::default();
            motion.step(&pat, Quat::IDENTITY, Vec3::ZERO, legs, start, true);
            let [s, c, x, z] = motion.pack(&pat, legs)[0].inverse_bind[2];
            let p = Vec3::new(0.14 - x, 0.0, -0.22 - z);
            let difference = Vec3::new(c * p.x - s * p.z, 0.0, s * p.x + c * p.z);
            let left = Quat::from_rotation_y(-0.2 - stride) * p;
            let right = Quat::from_rotation_y(-0.2 + stride) * p;
            assert!(difference.distance(left - right) < 1e-6);
        }
    }

    #[test]
    fn a_fast_turn_carries_a_long_panel_without_throwing_the_hem() {
        let pat = panels();
        let start = Instant::now();
        let legs = body(0.0, 0.0, 0.0);
        for hz in [30, 60, 120] {
            let mut motion = Motion::default();
            let mut initial = Vec3::ZERO;
            let mut peak = 0.0f32;
            for frame in 0..=3 * hz {
                let t = frame as f32 / hz as f32;
                let turn = 2.9 * (ramp(0.8, 1.10, t) - ramp(1.36, 1.66, t));
                let rot = Quat::from_rotation_z(turn);
                motion.step(&pat, rot, Vec3::ZERO, legs, start + Duration::from_secs_f32(t), true);
                let tip = motion.nodes[N - COLS].draped;
                if frame < hz * 3 / 4 {
                    initial = tip;
                } else {
                    peak = peak.max(initial.distance(tip));
                }
            }
            assert!((0.008..0.060).contains(&peak), "{hz} Hz: {peak} m");
            assert!(motion.resting_body.is_some());
        }
    }

    #[test]
    fn a_loose_front_panel_drops_into_a_free_gap_even_with_pelvis_tilt() {
        let mut points = skirt_points(0.88);
        points.retain(|p| p.y.abs() < 0.091);
        for p in &mut points {
            if p.x > 0.0 {
                p.x += 0.045 * (-p.z * std::f32::consts::PI / 0.88).sin();
            }
        }
        let pat = Pattern::fit(points, vec![], body(0.0, 0.0, 0.0), sizes()).unwrap();
        let legs = body(0.0, 0.41, 0.0);
        let mut surface = Depths::new();
        surface.complete_legs(&legs, &pat.sections);
        assert!(surface.finish(0.0));
        assert!(surface.sample(Vec3::new(0.0, 0.0, -0.60), true).is_none());
        let mut motion = Motion {
            surface: Some(surface),
            ..Default::default()
        };
        let now = Instant::now();
        for frame in 0..90 {
            motion.step(
                &pat,
                Quat::from_rotation_y(0.105),
                Vec3::ZERO,
                legs,
                now + Duration::from_secs_f32(frame as f32 / 60.0),
                true,
            );
        }
        let hem = motion.nodes[N - COLS].p;
        let middle = motion.nodes[COLS * 5].p;
        assert!(hem.x > -0.015 && hem.x < 0.115 && hem.z < -0.78, "{hem:?}");
        assert!(middle.x < 0.125 && middle.x > -0.015, "{middle:?}");
        assert_eq!(motion.nodes[0].p, pat.grid[0]);
        assert_eq!(motion.pack(&pat, legs)[0].inverse_bind[1][0], 1.0);
    }

    #[test]
    fn a_stride_releases_the_panel_as_the_knee_moves_back() {
        let pat = panels();
        let now = Instant::now();
        for rate in [30, 60, 120] {
            let mut motion = Motion::default();
            let mut peak = 0.0_f32;
            let mut nearest = f32::INFINITY;
            for frame in 0..=2 * rate {
                let t = frame as f32 / rate as f32;
                let stride = 0.43 * (std::f32::consts::TAU * t).sin();
                let legs = body(stride, 0.0, 0.0);
                let surface = motion.surface.get_or_insert_with(Depths::new);
                surface.rays.fill([MISS; 2]);
                surface.complete_legs(&legs, &pat.sections);
                assert!(surface.finish(0.0));
                motion.step(&pat, Quat::IDENTITY, Vec3::ZERO, legs, now + Duration::from_secs_f32(t), true);
                if frame >= rate {
                    let tip = motion.nodes[N - COLS].p;
                    peak = peak.max(tip.x);
                    nearest = nearest.min(tip.x);
                    assert!(tip.z < -0.70, "rate={rate}, tip={tip:?}");
                }
            }
            assert!(peak > 0.14 && peak < 0.49 && nearest < 0.20, "rate={rate}, range={nearest}..{peak}");
        }
    }

    #[test]
    fn fitted_leg_sections_support_one_sided_thigh_and_missing_calf_without_filling_the_gap() {
        let rest = body(0.0, 0.0, 0.0);
        let mut fit = LegFit::default();
        for (cap, front, rear) in [(rest.0[0], 0.135, 0.189), (rest.0[2], 0.087, 0.122)] {
            for j in 1..=6 {
                let center = cap.a.lerp(cap.b, j as f32 / 7.0);
                for k in 0..48 {
                    let (s, c) = (std::f32::consts::TAU * k as f32 / 48.0).sin_cos();
                    fit.add(&rest, center + Vec3::new(c * if c < 0.0 { rear } else { front }, 0.087 * s, 0.0));
                }
            }
        }
        let mut surface = Depths::new();
        for v in 43..51 {
            for u in 26..30 {
                surface.hit(v * WIDTH + u, 0.142);
            }
        }
        surface.complete_legs(&rest, &fit.finish(&rest));
        assert!(surface.finish(0.0));
        let thigh = Vec3::new(0.0, 0.105, -0.25);
        let calf = thigh.with_z(-0.67);
        assert!(surface.sample(thigh, true).unwrap().0 >= 0.141);
        assert!(surface.sample(thigh, false).unwrap().0 > 0.181);
        assert!(surface.sample(calf, false).unwrap().0 > 0.115);
        assert!(surface.sample(calf, true).unwrap().0 < 0.095);
        assert!(surface.sample(calf.with_y(0.0), false).is_none());
        assert!(surface.sample(thigh.with_z(-0.11), false).is_none());
    }

    #[test]
    fn a_split_dress_drapes_towards_gravity_in_both_directions() {
        let pat = panels();
        assert_ne!(pat.columns[4], 4);
        assert_ne!(pat.columns[12], 12);
        let now = Instant::now();
        for pitch in [30.0_f32, 60.0, 90.0, -90.0] {
            let mut motion = Motion::default();
            let mut rotation = Quat::IDENTITY;
            for i in 0..145 {
                rotation = Quat::from_rotation_y(pitch.to_radians() * (i as f32 / 55.0).min(1.0));
                motion.step(
                    &pat,
                    rotation,
                    Vec3::ZERO,
                    pat.neutral,
                    now + Duration::from_secs_f32(i as f32 / 60.0),
                    true,
                );
            }
            let k = if pitch > 0.0 { 0 } else { COLS / 2 };
            let lower = rotation * (motion.nodes[N - COLS + k].p - motion.nodes[COLS * 4 + k].p);
            assert!(
                lower.z < -0.36 && lower.truncate().length() < 0.04,
                "pitch={pitch}, lower={lower:?}"
            );
            assert!((lower.length() - 0.44).abs() < 0.035);
        }
    }

    #[test]
    fn sideways_gravity_keeps_a_split_panel_open() {
        let pat = panels();
        let mut motion = Motion::default();
        let now = Instant::now();
        let mut rotation = Quat::IDENTITY;
        for i in 0..144 {
            rotation = Quat::from_rotation_x(std::f32::consts::FRAC_PI_2 * (i as f32 / 60.0).min(1.0));
            motion.step(
                &pat,
                rotation,
                Vec3::ZERO,
                pat.neutral,
                now + Duration::from_secs_f32(i as f32 / 60.0),
                true,
            );
        }
        let lower = rotation * (motion.nodes[N - COLS].p - motion.nodes[4 * COLS].p);
        let width = rotation * (motion.nodes[N - COLS + 1].p - motion.nodes[N - 1].p);
        assert!(lower.z < -0.36 && lower.truncate().length() < 0.085, "{lower:?}");
        assert!(width.truncate().length() > 0.80 * pat.grid[N - COLS + 1].distance(pat.grid[N - 1]));
    }

    #[test]
    fn a_noisy_idle_holds_the_drawn_trim_and_a_step_wakes_it_immediately() {
        let pat = panels();
        let mut motion = Motion::default();
        let mut now = Instant::now();
        let mut held = None;
        for frame in 0..180 {
            now += Duration::from_millis([9, 14, 15, 22, 12, 8, 26, 15][frame % 8]);
            let i = frame as f32;
            let noise = 0.0019 * (2.172 * i).cos() + 0.0007 * (0.91 * i).sin();
            let legs = body(0.12 + 0.8 * noise, 0.05, 0.0);
            let rotation = Quat::from_rotation_y(0.064 + 1.2 * noise);
            let origin = Vec3::new(noise, 0.55 * noise, 0.80 * noise);
            motion.step(&pat, rotation, origin, legs, now, true);
            if frame > 100 {
                assert!(motion.resting_body.is_some());
                let draw = motion.pack(&pat, legs).map(|b| b.inverse_bind);
                assert_eq!(held.get_or_insert(draw), &draw);
            }
        }
        let before = motion.nodes[N - 1].draped;
        motion.step(
            &pat,
            Quat::from_rotation_y(0.064),
            Vec3::X * 0.052,
            body(0.32, 0.05, 0.0),
            now + Duration::from_millis(16),
            true,
        );
        let tip = motion.nodes[N - 1];
        assert!(motion.resting_body.is_none());
        assert!(tip.draped.distance(before) > 0.005);
        assert_eq!(tip.draped, tip.p);
    }

    #[test]
    fn staggered_leg_contacts_bend_the_trim_across_a_silhouette_without_a_step() {
        let mut surface = Depths::new();
        for row in 16..34 {
            for u in 12..22 {
                surface.rays[row * WIDTH + u] = [0.245, -0.035];
            }
            for u in 26..36 {
                surface.rays[row * WIDTH + u] = [-0.045, 0.265];
            }
        }
        assert!(surface.finish(0.0));
        let at = |x: f32| Vec3::new(0.0, (x - Y0) / DENSITY, (24.0 - Z0) / DENSITY);
        for sign in [-1.0, 1.0] {
            let edge = |x| {
                let p = at(x).with_x(sign * 0.14);
                surface.contact(p, p, sign, 1.0)
            };
            let mut last = edge(18.0);
            for i in 1..=48 {
                let p = edge(18.0 + 0.25 * i as f32);
                assert!(p.distance(last) < 0.013, "{last:?} -> {p:?}");
                last = p;
            }
            let free = at(5.0).with_x(sign * 0.14);
            assert_eq!(edge(5.0), free);
        }
        // The GPU reads the same rim coverage as the guide solver.
        for (u, expected) in [(21, 0), (22, 1), (23, 2), (24, 2), (25, 1), (26, 0)] {
            let i = 24 * WIDTH + u;
            let word = surface.blocks[i / 16].joint[i / 4 % 4];
            let sample = (word >> (8 * (i % 4))) & 255;
            let packed = surface.blocks[i / 16].inverse_bind[i / 4 % 4][i % 4].to_bits();
            let coverage = ((packed >> 24) - 1) as f32 / 124.0;
            assert!((coverage - (1.0 - ramp(0.6, 4.7, expected as f32))).abs() < 0.005);
            let recovered = surface.scratch[i][0] - sample as f32 * 0.001;
            assert!(recovered >= surface.rays[i][0] - 1e-6);
            if u == 26 {
                assert!(recovered < surface.scratch[i][0] - 0.10);
            }
        }
    }

    #[test]
    fn contact_releases_over_time_and_new_or_teleported_support_is_immediate() {
        let p = Vec3::new(0.065, 0.0, -0.46);
        let measure = |count: u32| {
            let mut surface = Depths::new();
            let mut position = |x: f32, dt: f32| {
                surface.rays.fill([x, 0.11]);
                assert!(surface.finish(dt));
                surface.contact(p, p, 1.0, 1.0).x
            };
            assert!((position(0.14, 0.0) - 0.147).abs() < 1e-5);
            assert!((position(0.19, 0.016) - 0.197).abs() < 1e-5);
            let mut d = 0.197;
            for _ in 0..count {
                d = position(0.17, 0.05 / count as f32);
            }
            assert!((0.177..0.197).contains(&d));
            assert!((position(0.13, 0.0) - 0.137).abs() < 1e-5);
            d
        };
        assert!((measure(1) - measure(6)).abs() < 1e-5);
    }

    #[test]
    fn isolated_hits_and_silhouette_changes_do_not_kick_a_fitted_panel() {
        let mut depths = Depths::new();
        let i = 34 * WIDTH + 31;
        let p = Vec3::new(0.11, (31.0 - Y0) / DENSITY, (34.0 - Z0) / DENSITY);
        depths.rays.fill([0.13, 0.11]);
        assert!(depths.finish(0.0));
        let start = depths.contact(p, p, 1.0, 1.0);
        // A narrow column changes from a skin intersection to the leg fit.
        for j in [i - WIDTH, i, i + WIDTH] {
            depths.rays[j][0] += 0.028;
        }
        assert!(depths.finish(0.017));
        let step = depths.contact(p, p, 1.0, 1.0).x - start.x;
        assert!((0.0..0.0032).contains(&step));
        for _ in 0..30 {
            assert!(depths.finish(0.016));
        }
        assert!((depths.scratch[i][0] - 0.158).abs() < 0.0002);

        // When a complete patch disappears, both CPU and GPU fade to the
        // limb shapes. Old support cannot survive a teleport.
        for y in 29..40 {
            depths.rays[y * WIDTH + 26..y * WIDTH + 37].fill([MISS; 2]);
        }
        assert!(depths.finish(0.009));
        let held = depths.coverage[i];
        assert!((0.80..0.95).contains(&held));
        let encoded = depths.blocks[i / 16].inverse_bind[i / 4 % 4][i % 4];
        assert!(encoded.is_normal());
        assert!((((encoded.to_bits() >> 24) - 1) as f32 / 124.0 - held).abs() < 0.005);
        assert!(depths.finish(0.0));
        assert_eq!(depths.contact(p, p, 1.0, 1.0), p);
        assert_eq!(depths.blocks[i / 16].inverse_bind[i / 4 % 4][i % 4], 0.0);
    }

    #[test]
    fn a_single_changing_ray_cannot_tug_the_front_or_back_during_a_stride() {
        for hz in [30.0, 60.0, 120.0] {
            let dt = 1.0 / hz;
            let mut field = Depths::new();
            field.rays.fill([0.12; 2]);
            assert!(field.finish(0.0));
            // A moving shin used to switch off filtering even up at the
            // pelvis. Alternate an isolated contact with a clear ray.
            for step in 0..12 {
                field.speed = 1.0;
                field.travel = dt;
                let i = (51 + step % 2) * WIDTH + 24;
                field.rays.fill([0.12; 2]);
                field.rays[i] = [0.24; 2];
                assert!(field.finish(dt));
                for j in [i, i - WIDTH, i + WIDTH, i - 1, i + 1] {
                    for x in field.scratch[j] {
                        assert!((x - 0.12).abs() < 0.003, "{hz} Hz, step {step}: {x}");
                    }
                }
            }
            // Real, coherent pressure must still clear on the same frame.
            field.rays.fill([0.18; 2]);
            assert!(field.finish(dt));
            for x in field.scratch[51 * WIDTH + 24] {
                assert!(x >= 0.177, "{hz} Hz: {x}");
            }
        }
    }

    #[test]
    fn the_last_leg_row_joins_the_pelvis_without_a_contact_step() {
        let mut field = Depths::new();
        field.rays.fill([0.12; 2]);
        let i = 51 * WIDTH + 24;
        field.rays[i] = [0.008; 2];
        field.rays[58 * WIDTH + 24] = [0.06; 2];
        assert!(field.finish(0.0));
        for k in 0..2 {
            assert!((field.scratch[i][k] - field.scratch[i - WIDTH][k]).abs() < 0.014);
            assert!((field.scratch[i][k] - field.scratch[i + WIDTH][k]).abs() < 0.014);
            assert!((field.scratch[58 * WIDTH + 24][k] - 0.06).abs() < 1e-6);
        }
    }

    #[test]
    fn soft_first_contact_keeps_full_clearance_and_releases_cleanly() {
        let mut field = Depths::new();
        field.rays.fill([0.12; 2]);
        assert!(field.finish(0.0));
        for sign in [-1.0, 1.0] {
            let x = |gap: f32| {
                let p = Vec3::new(sign * (0.12 + gap), 0.0, -0.2);
                field.contact(p, p, sign, 1.0).x * sign
            };
            assert!((x(-0.04) - 0.127).abs() < 1e-6);
            assert!((x(0.0) - 0.127).abs() < 1e-6);
            assert!((x(0.014) - 0.134).abs() < 1e-6);
            assert!((x(0.020) - 0.140).abs() < 1e-6);
            let change = x(0.008) - 2.0 * x(0.007) + x(0.006);
            assert!(change.abs() < 0.0001);
        }
    }

    #[test]
    fn a_continued_slope_keeps_up_with_a_moving_shin_at_high_frame_rates() {
        for dt in [1.0 / 60.0, 1.0 / 144.0] {
            let mut depths = Depths::new();
            let sections = LegFit::default().finish(&body(0.0, 0.0, 0.0));
            let i = 25 * WIDTH + 32;
            for step in 0..36 {
                let mut legs = body(0.0, 0.0, 0.0);
                // A shin can travel quickly while the knee stays planted.
                let x = step as f32 * dt * 0.62;
                legs.0[2].b.x += x;
                depths.rays.fill([MISS; 2]);
                depths.complete_legs(&legs, &sections);
                depths.rays.fill([MISS; 2]);
                for row in 18..30 {
                    depths.rays[row * WIDTH + 29..row * WIDTH + 33].fill([0.10 + x, 0.10 - x]);
                }
                assert!(depths.finish(if step == 0 { 0.0 } else { dt }));
                if step > 8 {
                    let extended = depths.scratch[i + 1][0];
                    assert!(
                        (extended - (0.10 + x - 0.019)).abs() < 0.004,
                        "lost moving silhouette at {dt}, {step}"
                    );
                }
            }
        }
    }

    #[test]
    fn foot_motion_only_wakes_fabric_within_reach_and_a_real_step_recovers_detail() {
        let legs = body(0.0, 0.0, 0.0);
        let mut foot = legs;
        foot.0[4].b.x += 0.03;
        let mut motion = Motion::default();
        let short = pattern(0.25);
        let mut now = Instant::now();
        for _ in 0..65 {
            motion.step(&short, Quat::IDENTITY, Vec3::ZERO, legs, now, true);
            now += Duration::from_millis(16);
        }
        assert!(motion.resting_body.is_some());
        assert!(motion.near_rest(Vec3::ZERO, Quat::IDENTITY, foot));
        assert!(Motion::limb_motion(&legs.0[4], &foot.0[4], 0.94) > 0.0004);
        let mut peak = 0.0_f32;
        for step in 0..20 {
            let stride = step as f32 * 0.018;
            motion.step(&short, Quat::IDENTITY, Vec3::ZERO, body(stride, 0.0, 0.0), now, true);
            now += Duration::from_millis(16);
            peak = peak.max(motion.detail_strength(0.016, false));
        }
        assert!(motion.resting_body.is_none());
        assert!(peak > 0.8);
    }

    #[test]
    fn resting_cloth_sleeps_through_pose_noise_and_wakes_on_a_slow_step() {
        let pat = panels();
        let mut motion = Motion::default();
        let mut now = Instant::now();
        let mut sample = None;
        for i in 0..160 {
            now += Duration::from_millis([8, 15, 12, 17][i % 4]);
            let noise = 0.00035 * ((i % 3) as f32 - 1.0);
            motion.step(&pat, Quat::IDENTITY, Vec3::X * noise, body(noise, 0.0, 0.0), now, true);
            if i > 100 {
                let tip = motion.nodes[N - COLS].p;
                assert_eq!(*sample.get_or_insert(tip), tip);
            }
        }
        for i in 1..=22 {
            now += Duration::from_millis(16);
            motion.step(
                &pat,
                Quat::IDENTITY,
                Vec3::X * (0.001 * i as f32),
                body(0.018 * i as f32, 0.0, 0.0),
                now,
                true,
            );
        }
        assert!(motion.nodes[N - COLS].p.distance(sample.unwrap()) > 0.004);
        assert!(motion.quiet_for < 0.02);
    }

    #[test]
    fn cloth_surface_tracks_a_posed_leg_and_releases_the_seat() {
        use super::super::{avatar::AvatarLibrary, hair_chest::SampledChestMesh, hair_live::LiveMesh, skin_binds::SkinBinds};
        let library = AvatarLibrary::load();
        let rig = &library.rig;
        let skin = aurora_assets::SkinInfo {
            joint_names: vec!["mHipLeft".into(), "mKneeLeft".into()],
            inverse_bind: vec![Mat4::IDENTITY; 2],
            bind_shape: Mat4::IDENTITY,
            ..Default::default()
        };
        let plane = |x| aurora_assets::MeshFace {
            positions: vec![[x, -0.16, -0.48], [x, 0.16, -0.48], [x, 0.16, -0.04], [x, -0.16, -0.04]],
            indices: vec![0, 1, 2, 0, 2, 3],
            joints: vec![[0, 1, 0, 0]; 4],
            weights: vec![[0.25, 0.75, 0.0, 0.0]; 4],
            normals: vec![],
            uvs: vec![],
            normalized_scale: None,
        };
        let sampled = SampledChestMesh::decoded(&[plane(-0.13), plane(0.18), plane(0.39)], true);
        let mesh = LiveMesh::collect_for(rig, [(&skin, &sampled, 4)].into_iter(), true, cloth_joint).unwrap();
        let mut binds = SkinBinds::default();
        binds.system(rig);
        let mut palette = vec![Mat4::IDENTITY.to_cols_array_2d(); rig.len()];
        let mut starts = Vec::new();
        for (step, travel) in [0.0_f32, 0.20, 0.04].into_iter().enumerate() {
            palette[rig.names["mKneeLeft"]] = Mat4::from_translation(Vec3::X * travel).to_cols_array_2d();
            let mut depths = Depths::new();
            mesh.rasterize(&palette, Mat4::IDENTITY, glam::Vec2::new(Y0, Z0), DENSITY, |i, x| depths.hit(i, x))
                .unwrap();
            assert!(depths.finish(0.0));
            let shift = 0.75 * travel;
            let p = Vec3::new(0.11, 0.03, -0.27);
            let front = depths.contact(p, p, 1.0, 1.0);
            let rear = depths.contact(p.with_x(-0.13 + shift), p.with_x(-0.27), -1.0, 1.0);
            assert!((front.x - 0.187 - shift).abs() < 0.0001);
            assert!((rear.x + 0.137 - shift).abs() < 0.0001);
            assert_eq!(depths.contact(p, Vec3::ZERO, 1.0, 0.0), Vec3::ZERO);
            assert!(depths.sample(p.with_y(0.45), true).is_none());
            let start = binds.cloth_depths(step % 2 == 1, &depths.blocks);
            starts.push(start);
            let idx = 45 * WIDTH + 25;
            let packed = binds.list()[start as usize + idx / 16].inverse_bind[idx / 4 % 4][idx % 4].to_bits();
            assert_eq!(packed >> 24, 125);
            assert_eq!(packed & 4095, ((0.18 + shift) * 2000.0 + 2048.0).round() as u32);
            assert_eq!((packed >> 12) & 4095, ((0.13 - shift) * 2000.0 + 2048.0).round() as u32);
        }
        assert_eq!(starts[0], starts[2]);
        assert_eq!(starts[1] - starts[0], DEPTH_BLOCKS as u32);

        // No triangle connectivity survived the reduction. The local
        // garment still gets the posed samples, excluding the hidden face.
        let mut sparse = sampled;
        sparse.detail.clear();
        for face in &mut sparse.faces {
            face.triangles.clear();
        }
        let source = || [(&skin, &sparse, 4)].into_iter();
        assert!(LiveMesh::collect_for(rig, source(), false, cloth_joint).is_none());
        let probes = LiveMesh::collect_for(rig, source(), true, cloth_joint).unwrap();
        let mut surface = Depths::new();
        probes
            .rasterize(&palette, Mat4::IDENTITY, glam::Vec2::new(Y0, Z0), DENSITY, |i, x| surface.hit(i, x))
            .unwrap();
        assert!(surface.finish(0.0));
        let p = Vec3::new(0.0, 0.16, -0.48);
        assert!((surface.sample(p, true).unwrap().0 - 0.21).abs() < 0.0001);
        assert!((surface.sample(p, false).unwrap().0 - 0.10).abs() < 0.0001);
        assert!(surface.sample(p.with_y(0.0), true).is_none());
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

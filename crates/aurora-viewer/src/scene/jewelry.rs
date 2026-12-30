//! Small secondary motions for named, worn jewelry. Each active wearer
//! drives at most five sites from the final displayed skeleton. No collision
//! mesh, changes to the skeleton or per-vertex CPU work are needed.

use super::anim::{AVATAR_JEWELRY, Rig, SkeletonBase};
use super::animesh::JointBounds;
use super::{GeomKey, Scene, World, anchors};
use crate::fast_hash::FastMap;
use crate::world::objects::JewelryKind;
use aurora_assets::SkinInfo;
use glam::{Mat4, Quat, Vec3};
use std::time::Instant;

type Matrix = [[f32; 4]; 4];

/// Upper bits of the accessory tag. A rigged object's attachment point
/// is arbitrary, so only trust joints that actually have vertex weights.
pub(super) fn draw_tag(kind: JewelryKind, point: u8, skin: Option<&SkinInfo>, bounds: &[JointBounds]) -> u32 {
    const LEFT: u32 = 16;
    const RIGHT: u32 = 32;
    let side = if kind != JewelryKind::Bracelet {
        0
    } else if let Some(skin) = skin {
        let mut sides = 0;
        for b in bounds {
            let Some(name) = skin.joint_names.get(b.joint as usize) else {
                continue;
            };
            sides |= match name.as_str() {
                "mWristLeft" | "mElbowLeft" | "L_HAND" | "L_LOWER_ARM" | "Left Hand" | "L Forearm" => LEFT,
                "mWristRight" | "mElbowRight" | "R_HAND" | "R_LOWER_ARM" | "Right Hand" | "R Forearm" => RIGHT,
                _ => 0,
            };
        }
        if sides == (LEFT | RIGHT) { 0 } else { sides }
    } else {
        match point {
            5 | 21 | 41 => LEFT,
            6 | 19 | 42 => RIGHT,
            _ => 0,
        }
    };
    kind as u32 | side
}

/// Per-linkset measurements shared by every face. The two card words
/// in a jewelry draw are free for these instead of hair card indices.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(super) enum Fit {
    #[default]
    None,
    Earrings {
        pins: [u32; 2],
        hoop_mm: [u8; 2],
    },
    Necklace {
        front_mm: u32,
        slope_mrad: u32,
        sweep_cm: u8,
    },
}

impl Fit {
    pub(super) fn record(self, tag: u32) -> [u32; 4] {
        match self {
            Self::Earrings { pins, hoop_mm } if tag == JewelryKind::Earrings as u32 => {
                let [left, right] = hoop_mm.map(u32::from);
                [0, pins[0], pins[1], tag | (left << 8) | (right << 16)]
            }
            Self::Necklace { front_mm, slope_mrad, .. } if tag == JewelryKind::Necklace as u32 => [0, front_mm, slope_mrad, tag],
            _ => [0, 0, 0, tag],
        }
    }
}

/// Fit the chain in side view, in the chest frame relative to mNeck.
/// Points at the throat and at the pendant give the drape already in
/// the mesh. Counting that incline twice swings the tip under the chin.
#[derive(Default)]
struct Chain {
    throat: Vec3,
    bottom: Vec3,
    band: u32,
}

impl Chain {
    fn sample(&mut self, p: Vec3) {
        let drop = -p.z;
        if !p.is_finite() || !(0.020..=0.60).contains(&drop) || !(0.018..=0.36).contains(&p.x) || p.y.abs() > 0.22 {
            return;
        }
        let point = Vec3::new(p.x, drop, 1.0);
        if drop <= 0.060 {
            self.throat += point;
        }
        // Average the deepest 2 cm band across visible links, so a
        // densely tessellated clasp or a second chain cannot dominate.
        let band = (drop * 50.0) as u32;
        if band > self.band {
            self.bottom = Vec3::ZERO;
            self.band = band;
        }
        if band == self.band {
            self.bottom += point;
        }
    }

    fn fit(&self) -> Fit {
        if self.bottom.z == 0.0 {
            return Fit::None;
        }
        let start = if self.throat.z > 0.0 {
            self.throat / self.throat.z
        } else {
            Vec3::new(0.065, 0.040, 1.0)
        };
        let span = self.bottom / self.bottom.z - start;
        let slope = (span.x / span.y.max(0.045)).clamp(0.0, 1.5);
        // The bend is centred 40 mm below the neck. Limit the
        // extrapolation for short chains and pendant-only linksets.
        let front = (start.x + (0.040 - start.y) * slope).clamp(0.030, 0.135);
        // The chord swept through a right angle is sqrt(2) times the
        // free length. Allow for the end band, curved hinge and sway.
        let tip = self.bottom / self.bottom.z;
        let length = (tip.x - front).hypot(tip.y - 0.040);
        Fit::Necklace {
            front_mm: (front * 1000.0).round() as u32,
            slope_mrad: (slope.atan() * 1000.0).round() as u32,
            sweep_cm: ((length * std::f32::consts::SQRT_2 + 0.055) * 100.0).ceil() as u8,
        }
    }
}

/// Estimate the post from the upper few millimetres of a whole worn
/// linkset in the neutral head frame. High pierced ears and differently
/// sized heads need not coincide with the viewer's standard ear points.
#[derive(Default)]
struct Post {
    top: Option<f32>,
    sum: Vec3,
    weight: f32,
    shape: Vec<Vec3>,
    seen: usize,
    skip: u32,
}

impl Post {
    fn sample(&mut self, p: Vec3) {
        // Exclude invisible origin helpers in the middle of the head and
        // stray geometry far outside it.
        if !p.is_finite() || !(0.018..=0.40).contains(&p.y.abs()) || p.x.abs() > 0.32 || p.z.abs() > 0.42 {
            return;
        }
        // Keep a bounded sample across all visible faces of the linkset.
        // Include the lower rim before rejecting low points for the pin.
        if self.shape.len() == 512 {
            for i in 0..256 {
                self.shape[i] = self.shape[2 * i];
            }
            self.shape.truncate(256);
            self.skip += 1;
        }
        if self.seen.is_multiple_of(1 << self.skip) {
            self.shape.push(p);
        }
        self.seen += 1;
        let top = self.top.unwrap_or(p.z);
        if p.z < top - 0.012 {
            return;
        }
        if p.z > top {
            let decay = ((top - p.z) * 500.0).exp();
            self.sum *= decay;
            self.weight *= decay;
        }
        self.top = Some(top.max(p.z));
        let w = ((p.z - top).min(0.0) * 500.0).exp();
        self.sum += p * w;
        self.weight += w;
    }

    /// Look for a thin annulus in the earring's own plane. Two distant
    /// points estimate a diameter. The widest direction perpendicular
    /// to it gives the second axis, even for tilted or side-on rings.
    /// Leave chains, drops and uncertain shapes on the flexible path.
    fn hoop_mm(&self) -> u8 {
        if self.shape.len() < 12 || self.weight < 0.5 {
            return 0;
        }
        let farthest = |from: Vec3| {
            self.shape
                .iter()
                .copied()
                .max_by(|a, b| a.distance_squared(from).total_cmp(&b.distance_squared(from)))
                .unwrap_or(from)
        };
        let a = farthest(self.shape[0]);
        let b = farthest(a);
        let center = (a + b) * 0.5;
        let radius = center.distance(a);
        if radius < 0.005 {
            return 0;
        }
        let u = (a - center) / radius;
        let v = self
            .shape
            .iter()
            .map(|p| (*p - center).reject_from_normalized(u))
            .max_by(|a, b| a.length_squared().total_cmp(&b.length_squared()))
            .unwrap_or_default();
        if v.length() < 0.72 * radius {
            return 0;
        }
        let v = v.normalize();
        let normal = u.cross(v);
        let mut sectors = 0u32;
        let mut rim = 0;
        let mut bottom = center.z;
        for &point in &self.shape {
            let p = (point - center) / radius;
            let x = p.dot(u);
            let y = p.dot(v);
            if p.dot(normal).abs() <= 0.30 && (0.55 * 0.55..=1.15 * 1.15).contains(&(x * x + y * y)) {
                let turn = y.atan2(x) / std::f32::consts::TAU + 0.5;
                sectors |= 1 << ((turn * 12.0) as u32 % 12);
                bottom = bottom.min(point.z);
                rim += 1;
            }
        }
        if sectors.count_ones() < 10 || rim * 4 < self.shape.len() * 3 {
            return 0;
        }
        ((self.sum.z / self.weight - bottom) * 1000.0).round().clamp(1.0, 255.0) as u8
    }

    /// Signed millimetres in the head frame, relative to the standard
    /// pivot, stored in the two unused card words of a non-hair record.
    fn pack(&self, standard: Vec3) -> u32 {
        if self.weight < 0.5 {
            return 0;
        }
        let delta = self.sum / self.weight - standard;
        if !delta.is_finite() || delta.abs().max_element() > 0.50 {
            return 0;
        }
        let [x, y, z] = delta.to_array().map(|v| (v * 1000.0).round() as i32 + 512);
        (x | y << 10 | z << 20) as u32
    }
}

fn ear_site(matrices: impl Fn(&str) -> Option<Mat4>, head: Mat4, left: bool) -> Vec3 {
    let name = if left { "Left Ear" } else { "Right Ear" };
    let y = if left { 0.080 } else { -0.080 };
    matrices(name).map_or_else(|| head.transform_point3(Vec3::new(0.015, y, 0.017)), |m| m.w_axis.truncate())
}

impl Scene {
    /// Only on a skeleton cache miss. Use the same bind or attachment
    /// frame as the draw, with no mesh scans in the per-frame spring step.
    pub(super) fn fit_jewelry(&self, world: &World, base: &SkeletonBase, links: &[(usize, usize, JewelryKind)]) -> FastMap<usize, Fit> {
        let rig = &self.avatar_lib.rig;
        let mut posts: FastMap<usize, [Post; 2]> = FastMap::default();
        let mut chains: FastMap<usize, Chain> = FastMap::default();
        if links.is_empty() || !rig.names.contains_key("mHead") {
            return FastMap::default();
        }
        let rest = rig.world_with(&rig.local_rot, Vec3::ZERO, &base.local_pos, &base.scale);
        let head = rest[rig.names["mHead"]];
        let (_, orientation, origin) = head.to_scale_rotation_translation();
        let to_head = Mat4::from_rotation_translation(orientation.normalize(), origin).inverse();
        let to_neck = rig.names.get("mNeck").zip(rig.names.get("mChest")).map(|(&neck, &chest)| {
            let (_, rot, _) = rest[chest].to_scale_rotation_translation();
            Mat4::from_rotation_translation(rot.normalize(), rest[neck].w_axis.truncate()).inverse()
        });
        let standard =
            [true, false].map(|left| to_head.transform_point3(ear_site(|name| rest.get(*rig.names.get(name)?).copied(), head, left)));
        for &(i, root, kind) in links {
            let necklace = kind == JewelryKind::Necklace;
            let inv = if necklace {
                let Some(m) = to_neck else { continue };
                m
            } else {
                to_head
            };
            let (Some(o), Some(g)) = (world.objects.get(i), self.gpu.get(i)) else {
                continue;
            };
            let Some(key) = g.geom else { continue };
            let Some(geom) = self.geom_ready(&key) else { continue };
            let skin = match key {
                GeomKey::Mesh { id, .. } => self.meshes.meta(&id).and_then(|m| m.skin),
                _ => None,
            };
            let to_site = if let Some(skin) = skin.filter(|s| !s.joint_names.is_empty()) {
                // Positions in the picking copy already include bind shape.
                // Prefer a weighted joint near this piece over arbitrary
                // unused joints included by the exporter.
                let Some(b) = geom
                    .joint_bounds
                    .iter()
                    .max_by_key(|b| match skin.joint_names.get(b.joint as usize).map(String::as_str) {
                        Some("mChest" | "CHEST") if necklace => 2,
                        Some("mNeck" | "NECK" | "mTorso") if necklace => 1,
                        _ if necklace => 0,
                        Some("mHead" | "HEAD" | "mSkull" | "Left Ear" | "Right Ear") => 2,
                        Some(n) if n.starts_with("mFaceEar") => 1,
                        _ => 0,
                    })
                else {
                    continue;
                };
                let j = b.joint as usize;
                let (Some(name), Some(&ib)) = (skin.joint_names.get(j), skin.inverse_bind.get(j)) else {
                    continue;
                };
                let (joint, bind) = rig.skin_bind(name, ib);
                inv * rest[joint] * bind
            } else {
                let Some((anchor, pos, rot)) = anchors::anchored_or_moving(world, i, o, |_, _| Some(0), |_, _| None) else {
                    continue;
                };
                let point = anchor
                    .slot
                    .checked_sub(1)
                    .and_then(|s| self.avatar_lib.anchor_points.get(s as usize));
                let attachment = point
                    .and_then(|n| self.avatar_lib.attach_points.get(n))
                    .map_or(Mat4::IDENTITY, |ap| {
                        let (p, q) = ap.frame(ap.joint.and_then(|j| rest.get(j)).copied());
                        Mat4::from_rotation_translation(q, p)
                    });
                inv * attachment * Mat4::from_scale_rotation_translation(o.scale, rot, pos)
            };
            let mut chain = necklace.then(|| chains.entry(root).or_default());
            let mut pair = (!necklace).then(|| posts.entry(root).or_default());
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
                let step = face.positions.len().div_ceil(512).max(1);
                for v in face.positions.iter().step_by(step) {
                    let p = to_site.transform_point3(Vec3::from_array(*v));
                    if let Some(chain) = &mut chain {
                        chain.sample(p);
                    } else if let Some(pair) = &mut pair {
                        pair[usize::from(p.y < 0.0)].sample(p);
                    }
                }
            }
        }
        posts
            .into_iter()
            .map(|(root, pair)| {
                let pins = [pair[0].pack(standard[0]), pair[1].pack(standard[1])];
                let hoop_mm = std::array::from_fn(|i| if pins[i] == 0 { 0 } else { pair[i].hoop_mm() });
                (root, Fit::Earrings { pins, hoop_mm })
            })
            .chain(chains.into_iter().map(|(root, chain)| (root, chain.fit())))
            .collect()
    }
}

#[derive(Default)]
struct Spring {
    value: Vec3,
    velocity: Vec3,
}

impl Spring {
    /// Exact underdamped response for a constant target over this sample.
    /// omega is in rad/s. No substep count changes on a slow frame.
    fn step(&mut self, target: Vec3, omega: f32, damping: f32, dt: f32) -> Vec3 {
        let decay = omega * damping;
        let frequency = (omega * omega - decay * decay).sqrt();
        let (sin, cos) = (frequency * dt).sin_cos();
        let s = sin / frequency;
        let e = (-decay * dt).exp();
        let x = self.value - target;
        let v = self.velocity;
        self.value = target + (x * (cos + decay * s) + v * s) * e;
        self.velocity = (v * (cos - decay * s) - x * (omega * omega * s)) * e;
        self.value
    }
}

#[derive(Default)]
struct Site {
    driver: Option<Vec3>,
    velocity: Vec3,
    cruise: Vec3,
    primary: Spring,
    secondary: Spring,
}

impl Site {
    /// Measure a point just off the pivot so turns also supply inertia.
    /// Filter velocity before differentiation. Never turn a teleport,
    /// a skipped pose or a newly attached item into an impact.
    fn drive(&mut self, driver: Vec3, dt: f32) -> (Vec3, Vec3) {
        if let Some(old) = self.driver
            && (0.0001..=0.18).contains(&dt)
            && driver.distance_squared(old) < 0.36
        {
            let v = (driver - old) / dt;
            let dv = (v - self.velocity) * (1.0 - (-dt * 23.0).exp());
            self.velocity += dv;
            self.driver = Some(driver);
            // Keep the response to a gentle turn or a walking bob, while
            // filtering out steady travel. No persistent trail at speed.
            self.cruise += (self.velocity - self.cruise) * (1.0 - (-dt * 3.5).exp());
            return ((dv / dt).clamp_length_max(30.0), self.velocity - self.cruise);
        }
        *self = Self {
            driver: Some(driver),
            ..Self::default()
        };
        (Vec3::ZERO, Vec3::ZERO)
    }
}

// Compress a strong drive gradually before the spring, so fast motion
// doesn't repeatedly bounce off the hard travel limit.
fn limit(v: Vec3, radius: f32) -> Vec3 {
    v / (1.0 + v.length_squared() / (radius * radius)).sqrt()
}

fn vector(v: Vec3) -> [f32; 4] {
    v.extend(0.0).to_array()
}

fn rotation(axis_angle: Vec3) -> [f32; 4] {
    Quat::from_scaled_axis(axis_angle).to_array()
}

fn frame(pivot: Vec3, axis: Vec3, a: [f32; 4], b: [f32; 4]) -> Matrix {
    [pivot.extend(aurora_render::AVATAR_JEWELRY_MARK).to_array(), vector(axis), a, b]
}

fn earring(site: &mut Site, pivot: Vec3, down: Vec3, gain: f32, dt: f32) -> Matrix {
    let (acc, lag) = site.drive(pivot + down * 0.065, dt);
    // The lever wants to align with apparent gravity. Two pendulum
    // lengths give the bottom a longer period without an artificial delay.
    let tilt = limit(down.cross(-Vec3::Z - acc * 0.11 - lag * 1.4), 0.57);
    let short = site.primary.step(tilt * 0.80, 16.0, 0.46, dt);
    let long = site.secondary.step(tilt * 1.08, 10.6, 0.44, dt);
    frame(
        pivot,
        down,
        rotation(short.clamp_length_max(0.50) * gain),
        rotation(long.clamp_length_max(0.66) * gain),
    )
}

fn necklace(site: &mut Site, pivot: Vec3, down: Vec3, forward: Vec3, gain: f32, dt: f32) -> Matrix {
    let (acc, drift) = site.drive(pivot + down * 0.13 + forward * 0.09, dt);
    let side = forward.cross(down).normalize_or_zero();
    // Preserve the walking response, including its small outward lift.
    let pull = -acc * 0.0024 - drift * 0.050;
    let target = Vec3::new(pull.dot(side), pull.dot(down) * 0.50, pull.dot(forward) * 0.35);
    let lag = site.primary.step(limit(target, 0.013), 15.0, 0.54, dt);
    let slide = side * lag.x.clamp(-0.012, 0.012) + down * lag.y.clamp(-0.005, 0.005) + forward * lag.z.clamp(0.0, 0.0035);
    // Below a 30 degree lean keep the walking pose. Ease into the
    // angle to gravity in the chest's pitch plane, reaching 90 degrees
    // when face down. Filter the angle and its weight together so the
    // shader can subtract each necklace's own incline at the same rate.
    let front = down.cross(side);
    let facing = (-front.z).max(0.0);
    let tilt = (2.0 * facing - 1.0).clamp(0.0, 1.0);
    let pitch = facing.atan2((-down.z).max(0.0));
    let target = Vec3::new(pitch, 1.0, 0.0) * (tilt * tilt * (3.0 - 2.0 * tilt));
    let bend = site.secondary.step(target, 15.0, 0.84, dt);
    let angle = bend.x.clamp(0.0, std::f32::consts::FRAC_PI_2) * gain;
    let weight = bend.y.clamp(0.0, 1.0) * gain;
    frame(
        pivot,
        down,
        (slide * gain).extend(weight).to_array(),
        front.extend(angle).to_array(),
    )
}

fn bracelet(site: &mut Site, pivot: Vec3, axis: Vec3, radial: Vec3, gain: f32, dt: f32) -> Matrix {
    let (acc, drift) = site.drive(pivot + radial * 0.034, dt);
    let pull = -acc * 0.0014 - drift * 0.041;
    let along = pull.dot(axis) - axis.z * 0.0025;
    let twist = pull.dot(axis.cross(radial)) * 11.0;
    // A ring can rock slightly when a forearm swings across its axis.
    // Rotate all vertices as a unit. Even the offset is shared.
    let target = Vec3::new(along.clamp(-0.008, 0.008), twist.clamp(-0.14, 0.14), 0.0);
    let lag = site.primary.step(target, 29.0, 0.39, dt);
    let rock = site.secondary.step(limit(axis.cross(pull) * 4.0, 0.042), 28.0, 0.48, dt);
    let slide = axis * (lag.x.clamp(-0.009, 0.009) * gain);
    let spin = (axis * lag.y.clamp(-0.16, 0.16) + rock.clamp_length_max(0.05)) * gain;
    frame(pivot, axis, vector(slide), rotation(spin))
}

#[derive(Default)]
pub(super) struct Motion {
    at: Option<Instant>,
    sites: [Site; 5],
}

pub(super) fn clear(palette: &mut [Matrix]) {
    for m in &mut palette[AVATAR_JEWELRY..super::anim::AVATAR_FINGER_CONTACTS] {
        m[0][3] = 0.0;
    }
}

impl Motion {
    pub(super) fn write(&mut self, rig: &Rig, model: Mat4, palette: &mut [Matrix], gain: [f32; 3], now: Instant) {
        let dt = self
            .at
            .replace(now)
            .map_or(0.0, |last| now.saturating_duration_since(last).as_secs_f32());
        let (bones, output) = palette.split_at_mut(AVATAR_JEWELRY);
        let joint = |name: &str| {
            let m = model * Mat4::from_cols_array_2d(bones.get(*rig.names.get(name)?)?);
            m.is_finite().then_some(m)
        };
        for (i, (site, out)) in self.sites.iter_mut().zip(output).enumerate() {
            let motion = (|| {
                if i < 2 && gain[0] > 0.0 {
                    let head = joint("mHead")?;
                    let down = -head.z_axis.truncate().try_normalize()?;
                    let pivot = ear_site(joint, head, i == 0);
                    let mut m = earring(site, pivot, down, gain[0], dt);
                    // The three unused w lanes carry the head's lateral
                    // direction for the fitted pin in jewelry.wgsl.
                    let lateral = head.y_axis.truncate().try_normalize()?;
                    m[1][3] = lateral.x;
                    m[2][3] = lateral.y;
                    m[3][3] = lateral.z;
                    return Some(m);
                }
                if i == 2 && gain[1] > 0.0 {
                    let chest = joint("mChest")?;
                    let down = -chest.z_axis.truncate().try_normalize()?;
                    let forward = chest.x_axis.truncate().try_normalize()?;
                    return Some(necklace(site, joint("mNeck")?.w_axis.truncate(), down, forward, gain[1], dt));
                }
                if i > 2 && gain[2] > 0.0 {
                    let wrist = joint(if i == 3 { "mWristLeft" } else { "mWristRight" })?;
                    let elbow = joint(if i == 3 { "mElbowLeft" } else { "mElbowRight" })?;
                    let pivot = wrist.w_axis.truncate();
                    let axis = (pivot - elbow.w_axis.truncate()).try_normalize()?;
                    let radial = wrist.x_axis.truncate().try_normalize()?;
                    return Some(bracelet(site, pivot, axis, radial, gain[2], dt));
                }
                None
            })();
            if let Some(matrix) = motion {
                *out = matrix;
            } else {
                out[0][3] = 0.0;
                *site = Site::default();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::objects::JewelryKind::*;

    #[test]
    fn jewelry_names_are_specific_and_case_insensitive() {
        for (name, kind) in [
            ("(Maker) Ivy EarRings - rigged", Earrings),
            ("Pearl_Ear-ring.L", Earrings),
            ("NECKLACE / petite", Necklace),
            ("Silver Pendant", Necklace),
            ("Bangles [Left]", Bracelet),
            ("Bracelet(s) v2.1", Bracelet),
            ("Wrist Cuff", Bracelet),
            ("earring HUD", None),
            ("earringstand", None),
            ("ears - animated", None),
            ("face piercing", None),
            ("arm cuffs", None),
            ("necklace + earrings", None),
            ("mesh hair", None),
        ] {
            assert_eq!(JewelryKind::from_name(name), kind, "{name}");
        }
    }

    #[test]
    fn bracelet_tags_follow_weighted_joints_or_the_unrigged_wrist() {
        let skin = SkinInfo {
            joint_names: vec!["mWristRight".into(), "mElbowLeft".into()],
            ..Default::default()
        };
        let bounds = [0, 1].map(|joint| JointBounds {
            joint,
            min: Vec3::ZERO,
            max: Vec3::ONE,
        });
        let tag = |point, skin: Option<&SkinInfo>, b: &[JointBounds]| draw_tag(Bracelet, point, skin, b);
        assert_eq!(tag(5, Option::None, &[]), 4 | 16);
        assert_eq!(tag(21, Option::None, &[]), 4 | 16);
        assert_eq!(tag(19, Option::None, &[]), 4 | 32);
        assert_eq!(tag(5, Some(&skin), &bounds[..1]), 4 | 32);
        assert_eq!(tag(6, Some(&skin), &bounds[1..]), 4 | 16);
        assert_eq!(tag(5, Some(&skin), &bounds), 4);
        assert_eq!(draw_tag(None, 5, Some(&skin), &bounds), 0);
    }

    #[test]
    fn hoop_fit_uses_the_lower_rim_on_each_side_and_skips_flexible_drops() {
        let mut left = Post::default();
        let mut right = Post::default();
        let mut drop = Post::default();
        let mut arc = Post::default();
        for i in 0..192 {
            let t = std::f32::consts::TAU * i as f32 / 192.0;
            let p = Vec3::new(t.sin(), 0.0, t.cos());
            let center = Vec3::new(0.01, 0.105, 0.018);
            for j in 0..12 {
                let angle = std::f32::consts::TAU * j as f32 / 12.0;
                let tube = p * (0.030 + 0.0025 * angle.cos()) + Vec3::Y * (0.0025 * angle.sin());
                left.sample(center + Quat::from_rotation_z(1.22) * tube);
            }
            right.sample(-center + Quat::from_rotation_x(0.30) * p * 0.020);
            drop.sample(center + p * Vec3::new(0.004, 0.0, 0.045));
            if i < 110 {
                arc.sample(center + p * 0.030);
            }
        }
        let heights = [left.hoop_mm(), right.hoop_mm()];
        assert!((58..=66).contains(&heights[0]), "{heights:?}");
        assert!((34..=40).contains(&heights[1]), "{heights:?}");
        assert!(left.shape.len() <= 512);
        assert_eq!(drop.hoop_mm(), 0);
        assert_eq!(arc.hoop_mm(), 0);
        let fit = Fit::Earrings {
            pins: [7, 8],
            hoop_mm: heights,
        };
        let record = fit.record(Earrings as u32);
        assert_eq!(record[..3], [0, 7, 8]);
        assert_eq!(record[3] & 255, Earrings as u32);
        assert_eq!((record[3] >> 8) as u8, heights[0]);
        assert_eq!((record[3] >> 16) as u8, heights[1]);
        assert_eq!(Fit::default().record(32 | 4), [0, 0, 0, 36]);
    }

    #[test]
    fn necklace_fit_uses_the_free_length_and_ignores_the_back_and_clasp() {
        let mut chain = Chain::default();
        for p in [Vec3::NAN, Vec3::ZERO, Vec3::new(-0.05, 0.0, -0.25), Vec3::new(0.06, 0.0, 0.01)] {
            chain.sample(p);
        }
        assert_eq!(chain.fit(), Fit::None);
        for side in [-1.0, 1.0] {
            chain.sample(Vec3::new(0.065, 0.05 * side, -0.030));
            chain.sample(Vec3::new(0.075, 0.04 * side, -0.050));
            chain.sample(Vec3::new(0.155, 0.003 * side, -0.210));
            for _ in 0..100 {
                chain.sample(Vec3::new(0.08, 0.01 * side, -0.1));
            }
        }
        let fit = chain.fit();
        assert_eq!(fit.record(Necklace as u32), [0, 70, 464, 3]);
        assert_eq!(fit.record(Earrings as u32), [0, 0, 0, 2]);
    }

    #[test]
    fn necklace_gravity_follows_chest_pitch_and_releases_without_overshooting() {
        use std::f32::consts::FRAC_PI_2;
        for hz in [30, 60, 120] {
            let mut site = Site::default();
            let mut sample = |angle: f32, gain| {
                let q = Quat::from_rotation_y(angle.to_radians());
                let m = necklace(&mut site, Vec3::ZERO, q * -Vec3::Z, q * Vec3::X, gain, 1.0 / hz as f32);
                assert!((0.0..=FRAC_PI_2).contains(&m[3][3]));
                assert!((0.0..=1.0).contains(&m[2][3]));
                // Effective swing for a necklace modelled at an incline.
                (m[3][3] - 0.32 * m[2][3]).max(0.0)
            };
            for angle in [-90.0, -45.0, 0.0, 25.0] {
                assert_eq!(sample(angle, 1.0), 0.0);
            }
            let first = sample(90.0, 1.0);
            assert!(first > 0.0 && first < 0.13);
            let swing = FRAC_PI_2 - 0.32;
            for _ in 0..hz {
                assert!(sample(90.0, 1.0) <= swing + 1e-5);
            }
            assert!((sample(90.0, 1.0) - swing).abs() < 0.0001);
            assert!((sample(90.0, 0.5) - 0.5 * swing).abs() < 0.0001);
            assert_eq!(sample(90.0, 0.0), 0.0);
            let release = sample(0.0, 1.0);
            assert!(release > swing * 0.9 && release < swing);
            for _ in 0..hz {
                sample(0.0, 1.0);
            }
            assert!(sample(0.0, 1.0) < 0.00001);
            for _ in 0..hz {
                sample(45.0, 1.0);
            }
            assert!((0.12..0.25).contains(&sample(45.0, 1.0)));
        }
    }

    #[test]
    fn earrings_respond_to_tilt_with_two_periods_and_settle_at_any_frame_rate() {
        let at = |hz: u32, frames: u32| {
            let mut site = Site::default();
            let down = Vec3::new(0.6, 0.0, -0.8);
            let dt = 1.0 / hz as f32;
            let mut m = [[0.0; 4]; 4];
            for _ in 0..frames {
                m = earring(&mut site, Vec3::ZERO, down, 1.0, dt);
            }
            (m[2][1], m[3][1])
        };
        let (short, long) = at(30, 2);
        assert!(short > long && long > 0.0);
        let fast = at(120, 8);
        assert!((short - fast.0).abs() < 1e-5 && (long - fast.1).abs() < 1e-5);
        let (short, long) = at(60, 240);
        assert!(long > short && long < 0.30);
    }

    #[test]
    fn jewelry_impulses_are_bounded_and_decay_without_teleport_kicks() {
        let (mut ear, mut neck, mut ring) = (Site::default(), Site::default(), Site::default());
        let mut peak = [0.0f32; 3];
        let dt = 1.0 / 60.0;
        for i in 0..240 {
            let p = if i < 4 { Vec3::ZERO } else { Vec3::new(0.015, 0.025, 0.01) };
            let e = earring(&mut ear, p, -Vec3::Z, 1.0, dt);
            let n = necklace(&mut neck, p, -Vec3::Z, Vec3::X, 1.0, dt);
            let b = bracelet(&mut ring, p, Vec3::Y, Vec3::X, 1.0, dt);
            let lengths = [e[3], n[2], b[2]].map(|v| Vec3::new(v[0], v[1], v[2]).length());
            assert!(lengths[0] <= 0.325 && lengths[1] < 0.0135 && lengths[2] < 0.0091);
            assert!(n[2][0] >= 0.0 && b[2][0] == 0.0 && b[2][2] == 0.0);
            for j in 0..3 {
                peak[j] = peak[j].max(lengths[j]);
                if i == 239 {
                    assert!(lengths[j] < 1e-5);
                }
            }
        }
        assert!(peak[0] > 0.02 && peak[1] > 0.001 && peak[2] > 0.001, "{peak:?}");
        let reset = earring(&mut ear, Vec3::splat(200.0), -Vec3::Z, 1.0, dt);
        assert_eq!(reset[3], Quat::IDENTITY.to_array());
    }
}

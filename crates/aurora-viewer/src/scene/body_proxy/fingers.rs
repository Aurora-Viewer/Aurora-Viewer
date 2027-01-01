//! The moving pads of the wearer's ten Bento fingers. Vertex indices come
//! from visible triangles, with their original joint influences. A fingertip
//! and the next knuckle can share load without taking two pressure slots.
use super::super::appendage_physics::smoothstep;
use super::super::avatar_collisions::closest_point_on_triangle;
use super::{BRANCH, Bounds, DIGITS, FIRST_FINGER, GROUP, Limb, PosedCage, TRUNK};
use glam::Vec3;

pub(super) fn identify(name: &str) -> Option<Limb> {
    let name = name.strip_prefix("mHand")?;
    let (hand, bone) = if let Some(prefix) = name.strip_suffix("Left") {
        (0, prefix)
    } else {
        (1, name.strip_suffix("Right")?)
    };
    let prefix = bone.strip_suffix(['1', '2', '3'])?;
    let index = ["Thumb", "Index", "Middle", "Ring", "Pinky"].iter().position(|&p| p == prefix)?;
    Some(Limb::Finger(hand, index))
}

const BANDS: usize = 5;
const REACH: f32 = 0.025;

#[derive(Clone, Copy, Debug)]
struct Pad {
    center: Vec3,
    normal: Vec3,
    // Length encodes the extension of the footprint along the finger.
    axis: Vec3,
    width: f32,
    radius: f32,
    depth: f32,
    region: usize,
}

impl Bounds {
    fn distance_squared(self, p: Vec3) -> f32 {
        (self.lo - p).max(p - self.hi).max(Vec3::ZERO).length_squared()
    }
}

// Split the posed finger at its middle joint so that the pad stays on
// the finger as it bends. Ignore stray vertices far from the chain.
fn band(p: Vec3, [a, b, c]: [Vec3; 3]) -> Option<usize> {
    let project = |a: Vec3, b: Vec3| {
        let u = b - a;
        let t = ((p - a).dot(u) / u.length_squared().max(1e-8)).clamp(0., 1.);
        (t, p.distance_squared(a + t * u))
    };
    let (u, d0) = project(a, b);
    let (v, d1) = project(b, c);
    if d0.min(d1) > 0.024 * 0.024 {
        return None;
    }
    let slot = if d0 < d1 { 2. * u } else { 2. + 3. * v };
    Some((slot as usize).min(BANDS - 1))
}

#[derive(Clone, Copy, Default)]
struct Sample {
    normal: Vec3,
    point: Vec3,
    reach: f32,
    weight: f32,
}

impl Sample {
    // Fall off over the actual pad rather than dropping a whole band at
    // a fixed distance from a panel edge. Attenuate the penetration itself
    // before averaging, so even a solitary band fades at the depth limit.
    fn supported_depth(&self, mid: Vec3) -> (f32, f32) {
        let delta = mid - self.point;
        let gap = delta.dot(self.normal);
        let radius = (gap + self.reach).clamp(0.004, 0.013);
        let side_sq = (delta.length_squared() - gap * gap).max(0.);
        let inside = 1. - smoothstep(0.014, 0.023, -gap);
        let edge = 1. - smoothstep(0.002 * 0.002, radius.max(0.006).powi(2), side_sq);
        (self.reach * inside * edge, radius)
    }
}

impl PosedCage {
    pub(in crate::scene) fn has_digit(&self, index: usize) -> bool {
        self.source.fingers.get(index).is_some_and(|v| v.len() >= 12)
            && !self.source.trunk().is_empty()
            && self.limbs[FIRST_FINGER - 1 + index].is_some()
    }

    // A first radial hit can belong to a neighbouring lobe. Visit only
    // the local triangle boxes. Bound the scan even on overlapping sheets.
    fn nearest_skin(&self, p: Vec3, outward: Vec3, last: &mut usize) -> Option<(Vec3, Vec3)> {
        let boxes = &self.bounds[TRUNK];
        let tris = self.source.trunk();
        let patch = |[a, b, c]: [usize; 3], best: f32| {
            let [a, b, c] = [a, b, c].map(|i| self.points[i]);
            let lo = a.min(b).min(c);
            let hi = a.max(b).max(c);
            if (Bounds { lo, hi }).distance_squared(p) >= best {
                return None;
            }
            let q = closest_point_on_triangle(p, a, b, c);
            let d = q.distance_squared(p);
            if d >= best || !d.is_finite() {
                return None;
            }
            let n = (b - a).cross(c - a);
            if n.length_squared() < 1e-15 {
                return None;
            }
            // Preserve the worn mesh's winding. On an overhang the nearest
            // region center may be on the other side of the air gap.
            let n = n.normalize();
            let axial = n.dot(p - q);
            let lateral = d - axial * axial;
            Some((q, n, d, lateral))
        };

        let mut remaining = 64usize;
        let mut best = REACH * REACH;
        let mut result = None;
        // Remember the triangle, never the point or pressure. A stationary
        // finger usually still projects inside the same moving triangle.
        // Re-evaluate that triangle on this frame's posed skin first.
        if let Some(&tri) = tris.get(*last)
            && let Some((q, n, d, lateral)) = patch(tri, best)
        {
            if lateral < 0.00015 * 0.00015 && d < 0.015 * 0.015 && n.dot(outward) > 0.45 {
                return Some((q, n));
            }
            best = d;
            result = Some((q, n));
        }
        for (j, (branch, leaves)) in boxes.branches.iter().zip(boxes.leaves.chunks(BRANCH)).enumerate() {
            if branch.distance_squared(p) >= best {
                continue;
            }
            for (leaf, bounds) in leaves.iter().enumerate() {
                if bounds.distance_squared(p) >= best {
                    continue;
                }
                if remaining == 0 {
                    return result;
                }
                remaining -= 1;
                let start = (j * BRANCH + leaf) * GROUP;
                for (offset, &tri) in tris[start..(start + GROUP).min(tris.len())].iter().enumerate() {
                    if let Some((q, n, d, _)) = patch(tri, best) {
                        best = d;
                        *last = start + offset;
                        result = Some((q, n));
                    }
                }
            }
        }
        result
    }

    /// Measure the facing patch once per posed frame. No full-body scan,
    /// no repeated proximity search in the fixed-step integration loop.
    fn pressure_pad(&self, index: usize, radii: [f32; 4], on: [bool; 4], hints: &mut [usize; BANDS]) -> Option<Pad> {
        if !self.has_digit(index) {
            return None;
        }
        let [a, b, c, _] = self.limbs[FIRST_FINGER - 1 + index]?;
        let joints = [a, b, c];
        let target = |p: Vec3, margin: f32, surface: Vec3| {
            let mut best = f32::INFINITY;
            let mut choice = None;
            for (t, &enabled) in on.iter().enumerate() {
                if !enabled {
                    continue;
                }
                let delta = p - self.centers[t];
                let forward = self.rotations[t] * if t == 3 { -Vec3::X } else { Vec3::X };
                if delta.dot(forward) < -0.045 - margin {
                    continue;
                }
                let reach = (1.95 * radii[t] + 0.048).clamp(0.135, 0.24) + margin;
                let distance = delta.length_squared() / (reach * reach);
                if distance >= 1. {
                    continue;
                }
                // Where two regions meet, favor the one whose skin faces
                // this way. Broad-phase calls have no measured normal yet.
                let out = (delta + forward * 0.035).normalize_or(forward);
                let score = distance + 0.35 * (0.4 - surface.dot(out)).max(0.).powi(2);
                if score < best {
                    best = score;
                    choice = Some((t, out));
                }
            }
            choice
        };
        if !joints.iter().any(|&j| target(j, 0.042, Vec3::ZERO).is_some()) {
            return None;
        }
        let vertices = &self.source.fingers[index];
        let mut boxes = [Bounds::EMPTY; BANDS];
        for &i in vertices {
            let p = self.points[i];
            if let Some(k) = band(p, joints) {
                boxes[k].lo = boxes[k].lo.min(p);
                boxes[k].hi = boxes[k].hi.max(p);
            }
        }
        let mut active = [Sample::default(); BANDS];
        let mut found = false;
        for (k, bounds) in boxes.iter().enumerate() {
            if !bounds.lo.is_finite() {
                continue;
            }
            let mid = 0.5 * (bounds.lo + bounds.hi);
            let Some((_, out)) = target(mid, 0., Vec3::ZERO) else { continue };
            let Some((skin, n)) = self.nearest_skin(mid, out, &mut hints[k]) else {
                continue;
            };
            if !(-0.023..=0.017).contains(&(mid - skin).dot(n)) {
                continue;
            }
            active[k].point = skin;
            active[k].normal = n;
            found = true;
        }
        if !found {
            return None;
        }
        // Support of the real skin of this digit along each local body normal.
        // A finger seen edge-on has a different profile from its flat pad.
        for &i in vertices {
            let p = self.points[i];
            let Some(k) = band(p, joints) else { continue };
            let s = &mut active[k];
            let delta = s.point - p;
            let intrusion = s.normal.dot(delta);
            if intrusion > 0. && delta.length_squared() - intrusion * intrusion < 0.024 * 0.024 {
                s.reach = s.reach.max(intrusion);
            }
        }
        let mut sum = 0.;
        let mut point = Vec3::ZERO;
        let mut normal = Vec3::ZERO;
        let mut width = 0.;
        let mut middle = Vec3::ZERO;
        let mut depth = 0.;
        for (k, s) in active.iter_mut().enumerate() {
            if s.reach <= 0. {
                continue;
            }
            let mid = 0.5 * (boxes[k].lo + boxes[k].hi);
            let (pressure, radius) = s.supported_depth(mid);
            let w = pressure.min(0.016).powi(2);
            s.weight = w;
            point += w * s.point;
            middle += w * mid;
            normal += w * s.normal;
            width += w * radius;
            depth += w * pressure;
            sum += w;
        }
        if sum < 1e-9 {
            return None;
        }
        point /= sum;
        let normal = normal.try_normalize()?;
        let (region, out) = target(point, 0., normal)?;
        let facing = normal.dot(out);
        if facing < 0.05 {
            return None;
        }
        // Measure penetration on the triangles, but do not let a small
        // crease or a single steep facet steer the entire finger. Keep the
        // center below the pad as it slides across edges.
        let normal = normal.lerp(out, 0.29 + 0.35 * smoothstep(0.02, 0.32, 1. - facing)).normalize();
        let shift = middle / sum - point;
        point += 0.68 * (shift - normal * shift.dot(normal));
        let radius = width / sum;
        let width = (0.013 + 1.45 * radius).clamp(0.020, 0.027);
        let tangent = c - a;
        let dir = (tangent - normal * tangent.dot(normal)).normalize_or_zero();
        let variance = active.iter().map(|s| s.weight * (s.point - point).dot(dir).powi(2)).sum::<f32>() / sum;
        let length = (width * width + 6. * variance).sqrt().min(0.054);
        let axis = dir * (1. - (width / length).powi(2)).max(0.).sqrt();
        Some(Pad {
            center: self.from_chest.transform_point3(point),
            normal: self.from_chest.transform_vector3(normal),
            axis: self.from_chest.transform_vector3(axis),
            width,
            radius,
            depth: (depth / sum).min(0.024) * smoothstep(0.05, 0.22, facing),
            region,
        })
    }
}

// Index by joint, not by depth or distance. Two fingers can cross or trade
// load without swapping histories. Only the local wearer needs storage.
#[derive(Clone, Debug, Default)]
pub(in crate::scene) struct FingerContacts(Option<Box<Hands>>);

#[derive(Clone, Debug)]
struct Hands {
    digits: [Option<Pad>; DIGITS],
    hints: [[usize; BANDS]; DIGITS],
}
impl Default for Hands {
    fn default() -> Self {
        Self {
            digits: [None; DIGITS],
            hints: [[usize::MAX; BANDS]; DIGITS],
        }
    }
}

fn follow(old: Option<Pad>, measured: Option<Pad>, dt: f32) -> Option<Pad> {
    let Some(mut new) = measured else {
        let mut old = old?;
        old.depth *= (-dt / 0.039).exp();
        return (old.depth > 0.000035).then_some(old);
    };
    let prior = old.filter(|p| p.center.distance_squared(new.center) < 0.045 * 0.045 && p.normal.dot(new.normal) > 0.35);
    let before = prior.map_or(0., |p| p.depth);
    let tau = if new.depth > before { 0.022 } else { 0.035 };
    new.depth = before + (new.depth - before) * (-(-dt / tau).exp_m1());
    if let Some(p) = prior {
        // Limit lag while sliding. The two signs of the axis give the same ellipse.
        let slide = smoothstep(0.006, 0.020, new.center.distance(p.center));
        let t = (-(-dt / 0.028).exp_m1()).max(slide);
        new.center = p.center.lerp(new.center, t);
        let turn = (-(-dt / 0.052).exp_m1()).max(slide);
        new.normal = p.normal.lerp(new.normal, turn).normalize_or(new.normal);
        let axis = if p.axis.dot(new.axis) < 0. { -new.axis } else { new.axis };
        new.axis = p.axis.lerp(axis, t);
        new.axis -= new.normal * new.axis.dot(new.normal);
        new.width = p.width + (new.width - p.width) * t;
        new.radius = p.radius + (new.radius - p.radius) * t;
    }
    Some(new)
}

impl FingerContacts {
    pub(in crate::scene) fn update(&mut self, cage: Option<&PosedCage>, radii: [f32; 4], enabled: [bool; 4], dt: f32) {
        let Some(cage) = cage else {
            self.0 = None;
            return;
        };
        if self.0.is_none() && !(0..DIGITS).any(|i| cage.has_digit(i)) {
            return;
        }
        let hands = self.0.get_or_insert_with(Box::default);
        for (i, digit) in hands.digits.iter_mut().enumerate() {
            *digit = follow(
                digit.filter(|p| enabled[p.region]),
                cage.pressure_pad(i, radii, enabled, &mut hands.hints[i]),
                dt,
            );
        }
    }

    // The spring loop interpolates these between rendered poses. Reuse the
    // last measured support instead of casting finger rays in every substep.
    pub(in crate::scene) fn refine_radii(&self, radii: &mut [[f32; 5]; 2]) {
        let Some(hands) = &self.0 else {
            return;
        };
        for (r, p) in radii.as_flattened_mut().iter_mut().zip(hands.digits.iter()) {
            if let Some(p) = p
                && r.is_finite()
                && *r > 0.
            {
                let support = p.radius.clamp(0.68 * *r, 1.4 * *r);
                *r += (support - *r) * smoothstep(0., 0.003, p.depth);
            }
        }
    }

    // One bound and five compact records per hand fill four matrices exactly.
    // Empty hands do not access their records in either shader.
    pub(in crate::scene) fn pack(&self, palette: &mut [[[f32; 4]; 4]], soft: [f32; 4]) -> [f32; 2] {
        use super::super::anim::{AVATAR_FINGER_CONTACTS, PALETTE_JOINTS};
        let Some(hands) = &self.0 else {
            return [0.; 2];
        };
        let Some(blocks) = palette.get_mut(AVATAR_FINGER_CONTACTS..PALETTE_JOINTS) else {
            return [0.; 2];
        };
        let mut counts = [0.; 2];
        for ((hand, block), count) in hands
            .digits
            .as_chunks::<5>()
            .0
            .iter()
            .zip(blocks.as_chunks_mut::<4>().0)
            .zip(&mut counts)
        {
            let words = block.as_flattened_mut();
            let mut center = Vec3::ZERO;
            for (p, record) in hand.iter().flatten().zip(words[1..].as_chunks_mut::<3>().0) {
                // Saturate smoothly before the slope of the pad could turn a
                // triangle inside out. Fine marks sit on top of broad pressure.
                let cap = 0.355 * p.width;
                let depth = cap * (p.depth * 0.87 * soft[p.region].sqrt() / cap).tanh();
                record[0] = p.center.extend(depth).to_array();
                record[1] = p.normal.extend(1. / p.width.powi(2)).to_array();
                record[2] = p.axis.extend(p.region as f32).to_array();
                center += p.center;
                *count += 1.;
            }
            if *count > 0. {
                center /= *count;
                // Farthest corner of a 54 mm footprint and 31 mm depth gate.
                let radius = hand.iter().flatten().map(|p| p.center.distance(center)).fold(0f32, f32::max) + 0.063;
                words[0] = center.extend(radius).to_array();
            }
        }
        counts
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::{
        anim::{AVATAR_FINGER_CONTACTS, AVATAR_SOFT_DEFORM, PALETTE_JOINTS},
        soft_surface::SoftSurface,
    };
    use glam::Vec2;

    fn touching(y: f32, region: usize) -> Pad {
        Pad {
            center: Vec3::new(0.14, y, 0.),
            normal: Vec3::X,
            axis: Vec3::Z * 0.74,
            width: 0.021,
            radius: 0.0075,
            depth: 0.009,
            region,
        }
    }

    #[test]
    fn a_thumb_in_air_below_an_overhang_does_not_push_into_the_belly() {
        use super::super::{BodyCage, Vertex};
        use glam::{Mat4, Quat};
        use std::sync::Arc;

        // The underside points down even when the pad is nearer the belly.
        let mut source = BodyCage::default();
        source.binds.push((0, Mat4::IDENTITY));
        let skin = [Vec3::new(0., -0.1, 0.), Vec3::new(0.1, 0.1, 0.), Vec3::new(0.2, -0.1, 0.)];
        source.triangles[TRUNK].push([0, 1, 2]);
        let thumb = (0..12).map(|i| {
            let angle = std::f32::consts::TAU * (i % 6) as f32 / 6.;
            Vec3::new(0.1 + 0.008 * angle.cos(), (i / 6) as f32 * 0.004, -0.020 + 0.008 * angle.sin())
        });
        source.fingers[0] = (3..15).collect();
        source.vertices = skin
            .into_iter()
            .chain(thumb)
            .map(|pos| Vertex {
                pos,
                joints: [0; 4],
                weights: [1., 0., 0., 0.],
                soft: Vec2::ONE,
            })
            .collect();
        let source = Arc::new(source);
        let mut pose = source
            .skin(&[Mat4::IDENTITY.to_cols_array_2d()], Vec3::ZERO, Quat::IDENTITY)
            .unwrap();
        pose.limbs[FIRST_FINGER - 1] = Some([-0.05, -0.025, 0., 0.].map(|y| Vec3::new(0.1, y, -0.02)));
        pose.centers[0] = Vec3::new(0.1, 0., 0.065);
        let mut hints = [usize::MAX; BANDS];
        for z in -100..=-40 {
            pose.centers[2] = Vec3::new(0.09, 0., z as f32 / 1000.);
            assert!(pose.pressure_pad(0, [0.065; 4], [true, false, true, false], &mut hints).is_none());
        }
        // Sliding the same thumb up onto the overhang should find its actual surface.
        for p in pose.limbs[FIRST_FINGER - 1].as_mut().unwrap() {
            p.z += 0.017;
        }
        for p in &mut pose.points[3..] {
            p.z += 0.017;
        }
        let pad = pose.pressure_pad(0, [0.065; 4], [true, false, true, false], &mut hints).unwrap();
        assert_eq!(pad.region, 0);
        assert!(pad.normal.z < -0.85 && pad.depth > 0.003 && pad.depth < 0.006, "{pad:?}");
    }

    #[test]
    fn grazing_a_panel_edge_and_leaving_the_contact_band_are_continuous() {
        let pad = Sample {
            point: Vec3::ZERO,
            normal: Vec3::X,
            reach: 0.008,
            ..Sample::default()
        };
        for sign in [-1., 1.] {
            let mut before = pad.reach;
            for i in 0..=100 {
                let mid = Vec3::Y * (sign * i as f32 * 0.0001);
                let (depth, radius) = pad.supported_depth(mid);
                assert_eq!(radius, pad.reach);
                assert!((0. ..=0.0004).contains(&(before - depth)));
                before = depth;
            }
            assert_eq!(before, 0.);
        }
        let mut prev = 0.022;
        for i in 0..=100 {
            let inside = 0.014 + i as f32 * 0.0001;
            let sample = Sample {
                reach: inside + pad.reach,
                ..pad
            };
            let (depth, _) = sample.supported_depth(-inside * Vec3::X);
            assert!((depth - prev).abs() < 0.0006);
            prev = depth;
        }
        assert_eq!(prev, 0.);
    }

    #[test]
    fn all_bento_digits_have_separate_partitions() {
        for (hand, side) in ["Left", "Right"].iter().enumerate() {
            for (finger, name) in ["Thumb", "Index", "Middle", "Ring", "Pinky"].iter().enumerate() {
                for bone in 1..=3 {
                    assert_eq!(
                        identify(&format!("mHand{name}{bone}{side}")).unwrap().index(),
                        FIRST_FINGER + 5 * hand + finger
                    );
                }
            }
        }
        for invalid in [
            "mHandLeft",
            "mHandRing11Right",
            "mHandIndex4Left",
            "mHandRing3",
            "mHandPinky2LeftAlt",
            "mHandThumb0Right",
        ] {
            assert!(identify(invalid).is_none());
        }
    }

    #[test]
    fn pressure_follows_one_finger_then_releases_without_dragging_to_another_site() {
        let sample = touching(0., 0);
        for hz in [30, 60, 90, 144] {
            let dt = 1. / hz as f32;
            let mut state = None;
            for _ in 0..hz / 3 {
                let old = state.map_or(0., |p: Pad| p.depth);
                state = follow(state, Some(sample), dt);
                let p = state.unwrap();
                assert!(p.depth >= old && p.depth <= sample.depth);
            }
            assert!((state.unwrap().depth - sample.depth).abs() < 1e-6);
            let mut rotated = sample;
            rotated.axis = -rotated.axis;
            let switched = follow(state, Some(rotated), dt).unwrap();
            assert!(switched.axis.distance(sample.axis) < 1e-6);
            let far = follow(state, Some(touching(0.17, 1)), dt).unwrap();
            assert_eq!(far.center, touching(0.17, 1).center);
            assert!(far.depth < sample.depth);
            for _ in 0..hz / 3 {
                let old = state;
                state = follow(old, None, dt);
                if let Some(p) = state {
                    assert!(p.depth < old.unwrap().depth);
                }
            }
            assert!(state.is_none());
        }
    }

    #[test]
    fn measured_thickness_only_refines_the_touching_digit_until_the_fit_is_lost() {
        let mut hands = Hands::default();
        let mut p = touching(0., 2);
        p.radius = 0.013;
        hands.digits[7] = Some(p);
        hands.digits[0] = Some(Pad { depth: 0., ..p });
        let mut fitted = FingerContacts(Some(Box::new(hands)));
        let rest = [[0.007; 5]; 2];
        let mut radii = rest;
        fitted.refine_radii(&mut radii);
        for (i, &r) in radii.as_flattened().iter().enumerate() {
            if i == 7 {
                assert!((r - 1.4 * rest[1][2]).abs() < 1e-7);
            } else {
                assert_eq!(r, 0.007);
            }
        }
        // Losing the fitted body must not carry the hand to a new outfit.
        fitted.update(None, [0.075; 4], [true; 4], 0.016);
        let mut again = rest;
        fitted.refine_radii(&mut again);
        assert_eq!(again, rest);
        assert_eq!(fitted.pack(&mut [], [1.; 4]), [0.; 2]);
    }

    #[test]
    fn ten_marks_leave_distinct_valleys_and_obey_the_region_controls() {
        let mut palette = vec![[[0.; 4]; 4]; PALETTE_JOINTS];
        let mid = touching(0., 0).center;
        let base = AVATAR_SOFT_DEFORM;
        palette[base][0] = mid.extend(4.).to_array();
        palette[base][3][3] = aurora_render::AVATAR_SOFT_MARK;
        palette[base + 1][0][3] = 0.025;
        palette[base + 1][3][2] = 1.;
        palette[base + 2][0] = Vec3::X.extend(0.022).to_array();
        let pads = std::array::from_fn(|i| Some(touching((i as f32 - 4.5) * 0.021, 0)));
        let contacts = FingerContacts(Some(Box::new(Hands {
            digits: pads,
            ..Default::default()
        })));
        let counts = contacts.pack(&mut palette, [2.; 4]);
        assert_eq!(counts, [5.; 2]);
        assert_eq!(contacts.pack(&mut palette[..AVATAR_FINGER_CONTACTS], [2.; 4]), [0.; 2]);
        for (k, n) in counts.iter().enumerate() {
            palette[base + 10][k + 1][3] = *n;
        }
        let surface = SoftSurface::read(&palette).unwrap();
        assert!(surface.has_pressure());
        let offset = |p| surface.offset(p, Vec2::ONE);
        for pad in pads.iter().flatten() {
            let p = pad.center;
            let d = offset(p);
            assert!(d.x < -0.003 && d.x > -0.007 && (d.y.abs() + d.z.abs()) < 1e-6, "{p:?} {d:?}");
            for dir in [Vec3::Y, Vec3::NEG_Y] {
                let gap = offset(p + dir * 0.0105);
                assert!(gap.x > d.x * 0.60, "{p:?} {gap:?} vs {d:?}");
            }
            assert_eq!(offset(p + Vec3::X * 0.032), Vec3::ZERO);
            assert_eq!(surface.offset(p, Vec2::ZERO), Vec3::ZERO);
            assert!(offset(p + Vec3::Z * 0.008).x < offset(p + Vec3::Y * 0.008).x);
        }
        assert_eq!(offset(mid + Vec3::Y * 0.20), Vec3::ZERO);
        palette[base + 3][2][1] = 1.;
        let disabled = SoftSurface::read(&palette).unwrap();
        for pad in pads.iter().flatten() {
            assert_eq!(disabled.offset(pad.center, Vec2::ONE), Vec3::ZERO);
        }
    }

    #[test]
    fn overlapping_fingers_stay_bounded_when_broad_pressure_is_already_active() {
        let mut palette = vec![[[0.; 4]; 4]; PALETTE_JOINTS];
        let base = AVATAR_SOFT_DEFORM;
        let mut pad = touching(0., 0);
        pad.depth = 0.024;
        palette[base][0] = pad.center.extend(4.).to_array();
        palette[base][3][3] = aurora_render::AVATAR_SOFT_MARK;
        palette[base + 1][0][3] = 0.012;
        palette[base + 1][3] = [0., 6., 1., 1.];
        palette[base + 2][0] = Vec3::X.extend(0.022).to_array();
        palette[base + 2][3] = [2.; 4];
        // All six shared slots occupied by the same broad wall.
        for m in &mut palette[base + 4..base + 10] {
            m[0] = (pad.center - Vec3::X * 0.003).extend(0.1).to_array();
            m[1] = Vec3::NEG_X.extend(1.).to_array();
            m[2] = [1., 0., 0., 0.];
            m[3] = [0., 10., 0., 0.003];
        }
        let before = SoftSurface::read(&palette).unwrap().offset(pad.center, Vec2::ONE);
        let hands = Hands {
            digits: [Some(pad); 10],
            ..Default::default()
        };
        let counts = FingerContacts(Some(Box::new(hands))).pack(&mut palette, [2.; 4]);
        palette[base + 10][1][3] = counts[0];
        palette[base + 10][2][3] = counts[1];
        let surface = SoftSurface::read(&palette).unwrap();
        let after = surface.offset(pad.center, Vec2::ONE);
        assert!(
            after.x < before.x && after.length() <= 0.01201 && (after - before).length() < 0.008,
            "{before:?} -> {after:?}"
        );
        for i in -30..=30 {
            let p = pad.center + Vec3::Y * (i as f32 * 0.001);
            let deformed = |p| p + surface.offset(p, Vec2::ONE);
            let dx = deformed(p + 0.0005 * Vec3::X) - deformed(p - 0.0005 * Vec3::X);
            let dy = deformed(p + 0.0005 * Vec3::Y) - deformed(p - 0.0005 * Vec3::Y);
            let dz = deformed(p + 0.0005 * Vec3::Z) - deformed(p - 0.0005 * Vec3::Z);
            assert!(dx.dot(dy.cross(dz)) > 1e-10 && dy.length() < 0.002, "{i} {dx:?} {dy:?} {dz:?}");
        }
    }
}

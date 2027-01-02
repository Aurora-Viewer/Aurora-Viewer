//! Displacement of the local collision skin after soft contact.
//!
//! The pressure solver works against the uncompressed skin. Hair should
//! see the indentation and secondary tissue movement, without
//! feeding that displacement back into the next pressure measurement.
//! Keep this evaluator and the grid test in enhanced_physics in step with
//! avatar_soft_offset in the raster and ray tracing shaders.
use super::anim::{AVATAR_FINGER_CONTACTS, AVATAR_SOFT_DEFORM, AVATAR_SOFT_MATRICES, PALETTE_JOINTS};
use super::appendage_physics::smoothstep;
use super::hair_chest::soft_ramp;
use glam::{Vec2, Vec3};

fn v3(r: [f32; 4]) -> Vec3 {
    Vec3::new(r[0], r[1], r[2])
}

fn soft_max(a: f32, b: f32, k: f32) -> f32 {
    let h = (k - (a - b).abs()).max(0.0) / k;
    a.max(b) + h * h * k * 0.25
}
fn soft_rim(s: f32) -> f32 {
    if s <= 0.0 || s >= 4.0 {
        0.0
    } else {
        s * s * (2.0 * (1.0 - s)).exp() * (1.0 - smoothstep(2.6, 4.0, s))
    }
}
fn soft_dome(q: f32, inv_r: f32) -> f32 {
    if inv_r <= 0.0 || q >= 1.0 {
        0.0
    } else {
        1.0 - smoothstep(0.15, 1.0, q)
    }
}

type Block = [[f32; 4]; 4];
pub(super) struct SoftSurface<'a> {
    data: &'a [Block; AVATAR_SOFT_MATRICES],
    // Empty on a motion-only frame. The vertex loop can skip all pressure
    // maths outside these small zones, even with several hands touching.
    affected: [bool; 4],
    hands: [&'a [[f32; 4]]; 2],
}

impl<'a> SoftSurface<'a> {
    pub(super) fn read(palette: &'a [Block]) -> Option<Self> {
        let data: &[Block; AVATAR_SOFT_MATRICES] = palette.get(AVATAR_SOFT_DEFORM..)?.first_chunk()?;
        if data[0][3][3] != aurora_render::AVATAR_SOFT_MARK {
            return None;
        }
        let mut affected = [false; 4];
        for indenter in data[4..].iter().take((data[1][3][1] as usize).min(6)) {
            for (flag, mask) in affected.iter_mut().zip(indenter[2]) {
                *flag |= mask > 0.0;
            }
        }
        let mut hands: [&[[f32; 4]]; 2] = [&[]; 2];
        if let Some(blocks) = palette.get(AVATAR_FINGER_CONTACTS..PALETTE_JOINTS) {
            for (i, block) in blocks.as_chunks::<4>().0.iter().enumerate() {
                let n = (data[10][i + 1][3] as usize).min(5);
                if n == 0 {
                    continue;
                }
                let words = &block.as_flattened()[..1 + 3 * n];
                hands[i] = words;
                for record in words[1..].as_chunks::<3>().0 {
                    affected[(record[2][3] as usize).min(3)] = true;
                }
            }
        }
        Some(Self { data, affected, hands })
    }

    pub(super) fn has_pressure(&self) -> bool {
        self.data[1][3][1] >= 1.0 || self.hands.iter().any(|h| !h.is_empty())
    }

    // Same compact elliptical kernel as finger_contacts.wgsl. Normalize
    // overlapping fingers separately from broad contacts such as a palm.
    fn fingers(&self, p: Vec3, comp: [f32; 4]) -> Vec3 {
        let mut offset = Vec3::ZERO;
        let mut weight = 0.;
        for hand in self.hands {
            let Some((bound, records)) = hand.split_first() else {
                continue;
            };
            if p.distance_squared(v3(*bound)) > bound[3] * bound[3] {
                continue;
            }
            for record in records.as_chunks::<3>().0 {
                let d = p - v3(record[0]);
                if d.length_squared() > 0.063 * 0.063 {
                    continue;
                }
                let normal = v3(record[1]);
                let z = d.dot(normal);
                let tangent = d - normal * z;
                let along = tangent.dot(v3(record[2]));
                let u = (tangent.length_squared() - along * along).max(0.) * record[1][3];
                if u >= 1. || z.abs() >= 0.031 {
                    continue;
                }
                let bell = (1. - u).powi(2) * (1. - smoothstep(0.008, 0.031, z.abs()));
                let gain = comp[(record[2][3] as usize).min(3)];
                offset -= normal * (record[0][3] * gain * bell * (1. - 1.90 * u));
                weight += bell * smoothstep(0., 0.0015, record[0][3]);
            }
        }
        offset / soft_max(weight, 1., 0.25)
    }

    // Mirror chest_motion.wgsl for the skin used by hair. Interpolate one
    // local frame across the midline so overlapping zones cannot add twice.
    fn chest_offset(&self, p: Vec3, trunk: f32) -> Vec3 {
        let frame = &self.data[super::enhanced_physics::chest_motion::SLOT];
        if frame[0][3] <= 0.0 || trunk <= 1e-4 {
            return Vec3::ZERO;
        }
        let inv = frame[0][3];
        let side = v3(frame[0]);
        let front = v3(self.data[2][0]);
        let up = front.cross(side);
        let chest = p - v3(self.data[1][0]);
        let depth = chest.dot(front);
        let height = chest.dot(up) * inv;
        if depth <= 0.040 || height <= -1.52 {
            return Vec3::ZERO;
        }
        let d = (p - v3(frame[1])) * inv;
        let x = d.dot(front);
        let mid = d.dot(side);
        let left = smoothstep(-0.67, 0.67, mid);
        let dz = (v3(self.data[0][0]) - v3(self.data[0][1])).dot(up) * inv;
        let z = d.dot(up) - (left - 0.5) * dz;
        let root = (mid * mid + 0.09).sqrt();
        let outside = root - frame[1][3];
        let q = 0.58 * x * x + 0.78 * outside * outside + 0.76 * z * z;
        if x <= -0.98 || q >= 3.5 {
            return Vec3::ZERO;
        }
        let w = trunk
            * smoothstep(0.040, 0.118, depth)
            * smoothstep(-0.98, 0.075, x)
            * (1.0 - smoothstep(0.85, 3.5, q))
            * smoothstep(-1.52, -0.28, height);
        let sign = mid / root;
        let y = outside * sign;
        let blend = |a: [f32; 4]| Vec2::new(a[2], a[3]).lerp(Vec2::new(a[0], a[1]), left);
        let first = blend(frame[2]);
        let second = blend(frame[3]);
        let outward = 0.36 * sign;
        let u = (0.5 + 0.4 * (0.29 * x + 0.36 * outside - 0.87 * z - 0.10)).clamp(0.0, 1.0);
        let t = u * u * u * (10.0 + u * (6.0 * u - 15.0));
        let drift = (1.02 * t - 0.28) * first + (0.67 * t * t - 0.08) * second;
        let slope = (1.02 * first + 1.34 * t * second) * (12.0 * u * u * (1.0 - u) * (1.0 - u));
        let compression = 0.87 * slope.y - outward * slope.x;
        let forward = w * (0.58 * (x + 0.22) * compression);
        let across = w * (drift.x + 0.42 * y * compression);
        let vertical = w * drift.y;

        // Rotate the displaced surface in the chest's sagittal plane. The
        // lateral axis sits just forward and above the fitted midpoint.
        // Taper the angle itself towards the ribs and the upper/lower seams.
        let pitch_l = self.data[2][0][3];
        let pitch_r = self.data[2][1][3];
        let pitch = pitch_r + left * (pitch_l - pitch_r);
        let arm_x = x - 0.10 + inv * forward;
        let arm_z = z - 0.16 + inv * vertical;
        let half_tan = w * pitch / (1.0 + 0.90 * arm_z * arm_z);
        // sin(a) / inv, with cos(a) - 1 = -tan(a/2) * sin(a).
        let arc = 2.0 * half_tan / (inv * (1.0 + half_tan * half_tan));
        front * (forward - arc * (arm_z + half_tan * arm_x)) + side * across + up * (vertical + arc * (arm_x - half_tan * arm_z))
    }

    // Mirror lower_motion.wgsl. Blend the two delays continuously down the
    // surface. Shortening in the up direction redistributes volume across
    // the local cross-section. This never rotates the pelvis or torso.
    fn lower_offset(&self, p: Vec3, skin: Vec2) -> Vec3 {
        let layers = &self.data[super::enhanced_physics::lower_motion::SLOT];
        if layers[0][3] <= 0. {
            return Vec3::ZERO;
        }
        let flow = |z: f32, first: Vec2, second: Vec2| {
            let u = (0.5 - 0.90 * z).clamp(0., 1.);
            let t = u * u * u * (10. + u * (6. * u - 15.));
            let drift = (t - 0.22) * first + (0.58 * t * t - 0.06) * second;
            let squeeze = (first.y + 1.16 * t * second.y) * (27. * u * u * (1. - u) * (1. - u));
            (drift, squeeze)
        };
        let mut result = Vec3::ZERO;
        let core = &self.data[1];
        let belly = self.data[0][2];
        let bd = (p - v3(belly)) * belly[3];
        if skin.x > 1e-4 && belly[3] > 0. && bd.length_squared() < 1. {
            let front = v3(self.data[2][1]);
            let up = v3(layers[0]);
            let side = up.cross(front);
            let x = bd.dot(front);
            let y = bd.dot(side);
            let z = bd.dot(up) - 0.11;
            let q = 1.35 * x * x + 1.55 * y * y + 2.10 * z * z;
            let depth = (p - v3(core[1])).dot(front);
            // The abdomen zone moves with the spring. Keep its lower seam
            // fixed to the pelvis, including on deep downward excursions.
            let height = (p - v3(core[2])).dot(v3(self.data[10][1]));
            let w = skin.x * smoothstep(-0.075, 0., height) * smoothstep(0.032, 0.105, depth) * (1. - smoothstep(0.14, 1., q));
            if w > 0. {
                let [a, b, c, d] = layers[1];
                let (drift, squeeze) = flow(z, Vec2::new(a, b), Vec2::new(c, d));
                result = w * (front * (0.50 * (x + 0.38) * squeeze) + side * (drift.x + 0.42 * y * squeeze) + up * drift.y);
            }
        }
        let frame = &self.data[10];
        let d = (p - v3(frame[2])) * core[3][0];
        if core[3][0] > 0. && d.length_squared() < 1.96 {
            let side = v3(frame[0]);
            let up = v3(frame[1]);
            let forward = side.cross(up);
            let x = d.dot(forward);
            let mid = d.dot(side);
            let z = d.dot(up) - 0.20;
            let root = (mid * mid + 0.010).sqrt();
            let outside = root - 0.35;
            let q = 1.65 * (x + 0.23) * (x + 0.23) + 2.05 * outside * outside + 1.90 * z * z;
            let depth = (v3(core[2]) - p).dot(forward);
            let w = skin.y * smoothstep(0.045, 0.155, depth) * (1. - smoothstep(0.12, 1., q));
            if w > 0. {
                let left = smoothstep(-0.24, 0.24, mid);
                let blend = |a: [f32; 4]| Vec2::new(a[2], a[3]).lerp(Vec2::new(a[0], a[1]), left);
                let (drift, squeeze) = flow(z, blend(layers[2]), blend(layers[3]));
                let y = outside * mid / root;
                result += w * (forward * (0.50 * (x - 0.17) * squeeze) + side * (drift.x + 0.42 * y * squeeze) + up * drift.y);
            }
        }
        result
    }

    // Position in skeleton space. The eligibility factors were evaluated
    // once from the original vertex influences when the outfit changed.
    pub(super) fn offset(&self, p: Vec3, skin: Vec2) -> Vec3 {
        if skin.y <= 1e-4 {
            return Vec3::ZERO;
        }
        let mut motion = self.chest_offset(p, skin.x) + self.lower_offset(p, skin);
        let p = p + motion;
        let frame = &self.data[10];
        let mut cheek = 0.0;
        let r = frame[0][3].max(1e-4);
        let d = p - v3(frame[2]);
        if d.length_squared() < (1.6 * r).powi(2) && (self.affected[3] || frame[3] != [0.0; 4]) {
            let d = d / r;
            let side = v3(frame[0]);
            let up = v3(frame[1]);
            let y = d.dot(side);
            let z = d.dot(up);
            let x = d.dot(side.cross(up));
            let lobe = Vec3::new(1.55 * x, 1.26 * ((y * y + 0.025 * 0.025).sqrt() - 0.34), 1.16 * z);
            cheek = skin.y * (1.0 - smoothstep(0.32, 1.0, lobe.length())) * (1.0 - smoothstep(0.24, 0.56, x)) * self.data[1][3][3];
            let left = smoothstep(-0.24, 0.24, y);
            let yz = frame[3];
            motion += (side * (yz[0] * left + yz[2] * (1.0 - left)) + up * (yz[1] * left + yz[3] * (1.0 - left))) * cheek;
        }
        if !self.has_pressure() {
            return motion;
        }
        let touches = (self.affected[3] && cheek > 0.0)
            || self.affected.iter().enumerate().any(|(i, &on)| {
                if !on {
                    return false;
                }
                let zone = self.data[0][i];
                let inv_r = if i < 3 { zone[3] } else { self.data[1][3][0] };
                inv_r > 0.0 && p.distance_squared(v3(zone)) * inv_r * inv_r < 1.0
            });
        if !touches {
            return motion;
        }
        motion + self.pressure(p, skin.x, cheek)
    }

    fn pressure(&self, p_skel: Vec3, trunk: f32, cheek: f32) -> Vec3 {
        let m0 = &self.data[0];
        let m1 = &self.data[1];
        let m2 = &self.data[2];
        let gains = self.data[3][2];
        let w0 = soft_dome((p_skel - v3(m0[0])).length() * m0[0][3], m0[0][3]);
        let w1 = soft_dome((p_skel - v3(m0[1])).length() * m0[1][3], m0[1][3]);
        let w2 = soft_dome((p_skel - v3(m0[2])).length() * m0[2][3], m0[2][3]);
        let w3 = soft_dome((p_skel - v3(m0[3])).length() * m1[3][0], m1[3][0]);

        // Same contact depths as chest_motion.wgsl. The axes' w lanes carry pitch.
        const CHEST_START: f32 = 0.022;
        const TORSO_START: f32 = 0.025;
        let g_chest = smoothstep(CHEST_START, CHEST_START + 0.080, (p_skel - v3(m1[0])).dot(v3(m2[0])));
        let g_torso = smoothstep(TORSO_START, TORSO_START + 0.080, (p_skel - v3(m1[1])).dot(v3(m2[1])));
        let g_butt = smoothstep(m2[2][3], m2[2][3] + 0.090, (p_skel - v3(m1[2])).dot(v3(m2[2])));

        let master = m1[3][2];
        let comp = [
            w0 * g_chest * master * trunk * (1.0 - gains[1]),
            w1 * g_chest * master * trunk * (1.0 - gains[1]),
            w2 * g_torso * master * trunk * (1.0 - gains[2]),
            (w3 * g_butt * trunk).max(cheek * f32::from(m1[3][0] > 0.0)) * master * (1.0 - gains[3]),
        ];
        let c_peak = comp[0].max(comp[1]).max(comp[2]).max(comp[3]);
        if c_peak <= 1e-4 {
            return Vec3::ZERO;
        }
        let max_d_region = (comp[0] * m1[0][3])
            .max(comp[1] * m1[0][3])
            .max(comp[2] * m1[1][3])
            .max(comp[3] * m1[2][3]);
        let count = (m1[3][1] as usize).min(6);
        let mut total = Vec3::ZERO;
        let mut support = 0.0f32;
        let mut firm_room = 0.0f32;
        for k in 0..count {
            let mc = &self.data[4 + k];
            let masked = [
                (comp[0] * mc[2][0]).clamp(0.0, 1.0),
                (comp[1] * mc[2][1]).clamp(0.0, 1.0),
                (comp[2] * mc[2][2]).clamp(0.0, 1.0),
                (comp[3] * mc[2][3]).clamp(0.0, 1.0),
            ];
            let c = 1.0 - (1.0 - masked[0]) * (1.0 - masked[1]) * (1.0 - masked[2]) * (1.0 - masked[3]);
            if c <= 1e-4 {
                continue;
            }
            let bulge_amp = mc[3][0];
            let inv_rim = mc[3][1].min(24.0);
            let eps = 0.018_f32;
            let mass = (masked[0] + masked[1] + masked[2] + masked[3]).max(1e-6);
            let slider = (masked[0] * m2[3][0] + masked[1] * m2[3][1] + masked[2] * m2[3][2] + masked[3] * m2[3][3]) / mass;
            let surface_gain = 0.42 * slider / (0.65 + 0.45 * slider);
            let load = mc[3][3] * slider;
            let limit = (masked[0] * m1[0][3] + masked[1] * m1[0][3] + masked[2] * m1[1][3] + masked[3] * m1[2][3]) / mass;
            let body_out = ((v3(m2[0]) * (masked[0] + masked[1]) + v3(m2[1]) * masked[2] + v3(m2[2]) * masked[3]) / mass
                + Vec3::new(1e-6, 0.0, 0.0))
            .normalize();
            let mut firm = mc[3][2] * slider.min(1.0);
            let (mut raw_offset, w_k, normal, gap) = if mc[1][3] < 1.5 {
                let p0 = v3(mc[0]);
                let patch_r = mc[0][3];
                let n_c = v3(mc[1]);
                let rel = p_skel - p0;
                let z_n = rel.dot(n_c);
                if !(-0.28..0.18).contains(&z_n) {
                    continue;
                }
                let depth_w = smoothstep(-0.26, -0.13, z_n);
                let tan_v = rel - n_c * z_n;
                let r_tan2 = tan_v.length_squared();
                let r_over = (r_tan2.sqrt() - patch_r).max(0.0);
                let patch_w = (-(r_over * r_over) / (0.068 * 0.068)).exp();
                if patch_w <= 1e-3 {
                    continue;
                }
                let gap = z_n.max(0.0) / 0.072;
                let carried = load * (-gap * gap).exp();
                let direct = surface_gain * soft_ramp(-z_n, eps.max(0.032)).min(0.055);
                let pressure = soft_max(carried, direct, 0.010) * depth_w * patch_w;
                let pen = limit * (pressure / limit.max(1e-5)).tanh();
                let t_smooth = tan_v / (r_tan2 + 0.038 * 0.038).sqrt();
                let push_p = (n_c * 0.78 - body_out * 0.28).normalize();
                let spread = 0.09 * pen;
                let rim = if z_n > 0.0 && bulge_amp > 0.0 {
                    let env = soft_rim(z_n * inv_rim) * patch_w;
                    (t_smooth * 0.55 + body_out * 0.25) * (bulge_amp * env)
                } else {
                    Vec3::ZERO
                };
                let cov = c * patch_w * smoothstep(-0.28, -0.15, z_n) * (1.0 - smoothstep(0.030, 0.18, z_n));
                let mut offset = push_p * pen + t_smooth * spread + rim;
                if masked[0] + masked[1] > 0.0 {
                    offset -= n_c * offset.dot(n_c).min(0.0);
                }
                (offset, cov, n_c, z_n)
            } else {
                let seg_a = v3(mc[0]);
                let r_col = mc[0][3];
                let breast_sphere = mc[1][3] == 3.0;
                let seg_b = if breast_sphere { seg_a } else { v3(mc[1]) };
                let ab = seg_b - seg_a;
                let ab_len2 = ab.length_squared();
                let t_seg = if ab_len2 > 1e-8 {
                    ((p_skel - seg_a).dot(ab) / ab_len2).clamp(0.0, 1.0)
                } else {
                    0.0
                };
                let c_pt = seg_a + ab * t_seg;
                let diff = p_skel - c_pt;
                let signed_d = diff.length() - r_col;
                let out_axis = if breast_sphere {
                    let surface_out = -v3(mc[1]);
                    surface_out
                        .lerp(body_out, smoothstep(0.10, 0.85, surface_out.dot(body_out)))
                        .normalize()
                } else {
                    body_out
                };
                let z_b = diff.dot(out_axis);
                let tan_v = diff - out_axis * z_b;
                let r_tan2 = tan_v.length_squared();

                let fine = 1.0 - smoothstep(0.010, 0.032, r_col);
                let cov_hi = (3.2 * r_col + 0.065).clamp(0.085, 0.18);
                let r_over_col = (r_tan2.sqrt() - r_col).max(0.0);
                let cov_d = signed_d + (r_over_col - signed_d) * fine;
                if signed_d <= -0.28 || cov_d >= cov_hi {
                    continue;
                }
                let core_r = (0.45 * r_col + 0.024).clamp(0.026, 0.055);
                let t_smooth = tan_v / (r_tan2 + core_r * core_r).sqrt();
                let broad_dir = (-out_axis * 0.82 + t_smooth * 0.42).normalize();
                let fine_dir = (-out_axis + t_smooth * 0.15).normalize();
                let push_dir = broad_dir.lerp(fine_dir, fine).normalize();

                let broad_eps = eps.max(0.032);
                let depth_w_broad = smoothstep(-0.28, -0.16, signed_d);
                let gap_broad = signed_d.max(0.0) / 0.072;
                let carried_broad = load * (-gap_broad * gap_broad).exp();
                let direct_broad = surface_gain * soft_ramp(-signed_d, broad_eps).min(0.055);
                let press_broad = soft_max(carried_broad, direct_broad, 0.010) * depth_w_broad;

                // A broad limb has no fine dimple. Skip the extra
                // exponential and ramps in this common case.
                let pressure = if fine > 0.0 {
                    let dimple_sigma = (1.80 * r_col + 0.016).clamp(0.028, 0.050);
                    let bell_r = (-r_tan2 / (dimple_sigma * dimple_sigma)).exp();
                    let z_pen = soft_ramp(z_b + r_col, 0.028);
                    let z_gate_fine = smoothstep(-r_col - 0.065, -r_col - 0.005, z_b) * (1.0 - smoothstep(0.028, 0.095, z_b));
                    let fine_gain = 0.36 * slider / (0.65 + 0.45 * slider);
                    let press_fine = soft_max(load * 0.92, fine_gain * z_pen, 0.008).min(0.022) * bell_r * z_gate_fine;

                    press_broad + (press_fine - press_broad) * fine
                } else {
                    press_broad
                };
                let fine_cap = (0.80 * r_col + 0.008).clamp(0.014, 0.035);
                let local_limit = limit + (limit.min(fine_cap) - limit) * fine;
                let pen = local_limit * (pressure / local_limit.max(1e-5)).tanh();

                let rim_dist = signed_d + (r_over_col - signed_d) * fine;
                let rim = if rim_dist > 0.0 && bulge_amp > 0.0 {
                    let z_rim_gate = 1.0 + ((1.0 - smoothstep(0.028, 0.085, z_b.abs())) - 1.0) * fine;
                    let env = soft_rim(rim_dist * inv_rim.min(18.0)) * z_rim_gate;
                    let rim_dir = (out_axis * 0.70 + t_smooth * 0.45).normalize();
                    rim_dir * (bulge_amp * env)
                } else {
                    Vec3::ZERO
                };

                let cov_lo = 0.20 * cov_hi;

                let cov = c * smoothstep(-0.28, -0.16, signed_d) * (1.0 - smoothstep(cov_lo, cov_hi, cov_d));
                firm *= smoothstep(0.25 * r_col, 0.75 * r_col, diff.length());
                let normal = diff / diff.length().max(1e-5);
                let mut offset = push_dir * pen + rim;
                if breast_sphere {
                    offset -= normal * offset.dot(normal).min(0.0) * smoothstep(0.30 * r_col, 0.75 * r_col, diff.length());
                }
                (offset, cov, normal, signed_d)
            };
            if firm > 0.0 {
                let breast = m0[usize::from(mc[2][0] <= mc[2][1])];
                let width = (0.42 / breast[3].max(1e-4)).clamp(0.055, 0.10);
                let delta = p_skel - v3(breast);
                let tangent = (delta - normal * delta.dot(normal)) / width;
                let edge = tangent * (0.5 * (1.0 - tangent.length_squared())).exp();
                let band = (-(gap.max(0.0) / 0.065).powi(2)).exp();
                let flatten = 0.70 * soft_ramp(-gap, 0.016) + (0.34 * load).min(0.54 * limit) * band;
                let knee = 0.36 * limit;
                let lift = flatten.min(limit) + knee * ((flatten - limit).max(0.0) / knee.max(1e-5)).tanh();
                let spread = (0.60 * limit).min(0.18 * load + 1.15 * bulge_amp) * band;
                raw_offset = raw_offset.lerp(normal * lift + edge * spread, firm);
                firm_room = firm_room.max(0.36 * limit * firm * w_k);
            }
            total += raw_offset * w_k;
            support += w_k;
        }
        total /= soft_max(support, 1.0, 0.25);
        if self.hands.iter().any(|h| !h.is_empty()) {
            total += self.fingers(p_skel, comp);
        }
        let len = total.length();
        if len <= 1e-6 || max_d_region <= 1e-6 {
            Vec3::ZERO
        } else {
            total * ((max_d_region + firm_room) / len).min(1.0)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lower_motion_redistributes_compression_without_pitch_or_a_center_seam() {
        use crate::scene::enhanced_physics::lower_motion::SLOT;
        let mut palette = vec![[[0.0; 4]; 4]; AVATAR_SOFT_DEFORM + AVATAR_SOFT_MATRICES];
        let data = &mut palette[AVATAR_SOFT_DEFORM..];
        data[0][3][3] = aurora_render::AVATAR_SOFT_MARK;
        data[0][2] = [0.120, 0., 0.10, 4.];
        data[1][3][0] = 4.;
        data[2][1][0] = 1.;
        data[10][0] = [0., 1., 0., 0.25];
        data[10][1][2] = 1.;
        data[10][2][0] = -0.12;
        data[SLOT] = [
            [0., 0., 1., 1.],
            [0., 0.005, 0., 0.003],
            [0., 0.006, 0., -0.006],
            [0., 0.004, 0., -0.004],
        ];
        let field = SoftSurface::read(&palette).unwrap();
        let delta = |p| field.offset(p, Vec2::ONE);
        let belly = Vec3::new(0.14, 0., 0.1275);
        let left = Vec3::new(-0.18, 0.085, 0.05);
        let right = Vec3::new(-0.18, -0.085, 0.05);
        assert!(delta(belly).x > 0.001 && delta(belly + 0.04 * Vec3::Y).y > 0.);
        assert!(delta(left).x < -0.001 && delta(right).x > 0.001);
        // At a fixed height in the central patch, extra depth cannot lever
        // one vertex up relative to another. Only the width changes.
        for p in [belly, left, right] {
            assert!((delta(p + 0.01 * Vec3::X).z - delta(p).z).abs() < 1e-7);
            assert!(delta(p - 0.04 * Vec3::Z).z.abs() > delta(p + 0.04 * Vec3::Z).z.abs());
        }
        assert_eq!(field.offset(belly, Vec2::Y), Vec3::ZERO);
        assert_eq!(field.offset(left, Vec2::ZERO), Vec3::ZERO);
        assert_eq!(delta(Vec3::new(0.08, 0., -0.13)), Vec3::ZERO);
        assert_eq!(delta(Vec3::ZERO), Vec3::ZERO);
        assert_eq!(delta(belly + 0.22 * Vec3::Z), Vec3::ZERO);
        assert_eq!(delta(left - 0.22 * Vec3::Z), Vec3::ZERO);
        for k in -200..200 {
            let p = Vec3::new(-0.19, k as f32 * 0.001, 0.);
            assert!(delta(p).distance(delta(p + 0.001 * Vec3::Y)) < 0.0003);
        }
        // Even a very low belly zone must stop above the pelvic attachment.
        palette[AVATAR_SOFT_DEFORM][2][2] = -0.04;
        let low = SoftSurface::read(&palette).unwrap();
        assert_eq!(low.offset(Vec3::new(0.135, 0., -0.08), Vec2::ONE), Vec3::ZERO);
        assert!(low.offset(Vec3::new(0.135, 0., 0.), Vec2::ONE).length() > 0.001);
    }

    #[test]
    fn lower_motion_moves_the_contact_surface_in_a_rotated_pose() {
        use crate::scene::enhanced_physics::lower_motion::SLOT;
        use glam::Quat;
        let sample = |rot: Quat, region: usize| {
            let origin = Vec3::new(0.2, -0.1, 1.3);
            let forward = rot * Vec3::X;
            let up = rot * Vec3::Z;
            let out = if region == 2 { forward } else { -forward };
            let p = origin
                + rot
                    * if region == 2 {
                        Vec3::new(0.14, 0., 0.068)
                    } else {
                        Vec3::new(-0.18, 0.085, 0.05)
                    };
            let mut palette = vec![[[0.; 4]; 4]; AVATAR_SOFT_DEFORM + AVATAR_SOFT_MATRICES];
            let data = &mut palette[AVATAR_SOFT_DEFORM..];
            data[0][2] = (origin + rot * Vec3::new(0.12, 0., 0.04)).extend(4.).to_array();
            data[0][3] = (origin - 0.145 * forward).extend(aurora_render::AVATAR_SOFT_MARK).to_array();
            data[1][1] = origin.extend(0.025).to_array();
            data[1][2] = origin.extend(0.025).to_array();
            data[1][3] = [4., 1., 1., 1.];
            data[2][1] = forward.extend(0.).to_array();
            data[2][2] = (-forward).extend(0.).to_array();
            data[2][3] = [1.; 4];
            data[4][0] = (p - out * 0.005).extend(0.11).to_array();
            data[4][1] = (-out).extend(1.).to_array();
            data[4][2][region] = 1.;
            // The indenter's breast_press() lane is zero for both regions.
            data[4][3] = [0., 15., 0., 0.016];
            data[10][0] = (rot * Vec3::Y).extend(0.25).to_array();
            data[10][1] = up.extend(0.).to_array();
            data[10][2] = (origin - forward * 0.12).extend(0.).to_array();
            data[SLOT] = [
                up.extend(1.).to_array(),
                [0., 0.005, 0., 0.003],
                [0., 0.006, 0., 0.],
                [0., 0.004, 0., 0.],
            ];
            let field = SoftSurface::read(&palette).unwrap();
            let free = field.lower_offset(p, Vec2::ONE);
            let pressed = field.offset(p, Vec2::ONE);
            assert!(free.dot(out) > 0.001 && pressed.dot(out) < 0.);
            palette[AVATAR_SOFT_DEFORM + SLOT] = [[0.; 4]; 4];
            let pressure = SoftSurface::read(&palette).unwrap().offset(p + free, Vec2::ONE);
            assert!(pressed.distance(free + pressure) < 1e-6);
            rot.inverse() * pressed
        };
        for region in [2, 3] {
            let upright = sample(Quat::IDENTITY, region);
            let sideways = sample(Quat::from_rotation_y(1.5) * Quat::from_rotation_x(-0.78), region);
            assert!(upright.distance(sideways) < 1e-5, "region {region}: {upright:?} vs {sideways:?}");
        }
    }

    #[test]
    fn chest_load_spreads_without_a_center_seam_or_a_change_at_the_ribs() {
        use crate::scene::enhanced_physics::chest_motion::SLOT;
        let mut palette = vec![[[0.0; 4]; 4]; AVATAR_SOFT_DEFORM + AVATAR_SOFT_MATRICES];
        let data = &mut palette[AVATAR_SOFT_DEFORM..];
        data[0][3][3] = aurora_render::AVATAR_SOFT_MARK;
        data[0][0] = [0.16, 0.057, 0.0, 5.0];
        data[0][1] = [0.16, -0.057, 0.0, 5.0];
        data[2][0] = [1.0, 0.0, 0.0, 0.0];
        data[SLOT] = [
            [0.0, 1.0, 0.0, 12.5],
            [0.142, 0.0, 0.0, (0.7125_f32.powi(2) + 0.09).sqrt()],
            [0.003, 0.008, -0.003, 0.008],
            [0.002, 0.006, -0.002, 0.006],
        ];
        let field = SoftSurface::read(&palette).unwrap();
        let delta = |p| field.offset(p, Vec2::ONE);
        let center = Vec3::new(0.178, 0.057, 0.0);
        assert!(!field.has_pressure());
        assert!(delta(center).x > 0.001);
        assert!(delta(center + Vec3::Y * 0.03).y > delta(center).y);
        assert_eq!(field.offset(center, Vec2::Y), Vec3::ZERO);
        for p in [
            Vec3::ZERO,
            Vec3::NEG_X,
            center - Vec3::X * 0.12,
            center + Vec3::Z * 0.20,
            center - Vec3::Z * 0.16,
        ] {
            assert_eq!(delta(p), Vec3::ZERO);
        }
        let mirror = Vec3::new(1., -1., 1.);
        for k in 0..=150 {
            let p = Vec3::new(0.164, k as f32 * 0.001, -0.038);
            let d = delta(p);
            assert!(d.distance(delta(p * mirror) * mirror) < 1e-6);
            assert!(d.distance(delta(p - Vec3::Y * 0.001)) < 0.0004);
            assert!(d.length() < 0.012);
        }
    }

    #[test]
    fn chest_pitch_rotates_the_end_in_both_directions_and_leaves_the_ribs_fixed() {
        use crate::scene::enhanced_physics::chest_motion::SLOT;
        let r = 0.070_f32;
        let center = Vec3::new(0.160, 0.080, 0.030);
        let pivot = center + Vec3::new(0.10, 0.0, 0.16) * r;
        let mut palette = vec![[[0.0; 4]; 4]; AVATAR_SOFT_DEFORM + AVATAR_SOFT_MATRICES];
        for pitch in [0.085, -0.085] {
            let data = &mut palette[AVATAR_SOFT_DEFORM..];
            data[0][3][3] = aurora_render::AVATAR_SOFT_MARK;
            data[2][0] = Vec3::X.extend(pitch).to_array();
            data[SLOT][0] = Vec3::Y.extend(1.0 / r).to_array();
            data[SLOT][1] = Vec3::new(center.x, 0.0, center.z)
                .extend(((center.y / r).powi(2) + 0.09).sqrt())
                .to_array();
            let surface = SoftSurface::read(&palette).unwrap();
            let delta = |p| surface.offset(p, Vec2::ONE);
            let tip = pivot + Vec3::X * 0.035;
            let near = pivot + Vec3::X * 0.009;
            let d = delta(tip);
            assert!(d.z * pitch.signum() > 0.005 && d.x < 0.0);
            assert!(d.z.abs() > 3.5 * delta(near).z.abs());
            assert!(delta(pivot).length() < 1e-7);
            assert_eq!(delta(tip - Vec3::X * 0.122), Vec3::ZERO);
            assert_eq!(delta(tip - Vec3::Y * (2.0 * center.y)), Vec3::ZERO);
            // A real arc preserves the radius both above and below the apex.
            for z in [-0.025, 0.0, 0.025] {
                let p = tip + Vec3::Z * z;
                assert!(((p + delta(p)).distance(pivot) - p.distance(pivot)).abs() < 1e-6);
            }
            let top = delta(tip + Vec3::Z * 0.025);
            let bottom = delta(tip - Vec3::Z * 0.025);
            assert!((bottom.x - top.x) * pitch.signum() > 0.006);
        }
    }

    #[test]
    fn contact_uses_the_moving_skin_even_in_a_rotated_pose() {
        use crate::scene::enhanced_physics::chest_motion::SLOT;
        use glam::Quat;
        let compare = |rot: Quat| {
            let origin = Vec3::new(-0.072, 0.4, 1.31);
            let out = rot * Vec3::X;
            let mut palette = vec![[[0.0; 4]; 4]; AVATAR_SOFT_DEFORM + AVATAR_SOFT_MATRICES];
            let data = &mut palette[AVATAR_SOFT_DEFORM..];
            let center = origin + out * 0.142;
            data[0][0] = (origin + rot * Vec3::new(0.16, 0.057, 0.)).extend(5.).to_array();
            data[0][1] = (origin + rot * Vec3::new(0.16, -0.057, 0.)).extend(5.).to_array();
            data[0][3][3] = aurora_render::AVATAR_SOFT_MARK;
            data[1][0] = origin.extend(0.025).to_array();
            data[1][3] = [0., 1., 1., 1.];
            data[2][0] = out.extend(0.045).to_array();
            data[2][3] = [2.; 4];
            let p = origin + rot * Vec3::new(0.178, 0.057, 0.);
            data[4][0] = (p - out * 0.005).extend(0.11).to_array();
            data[4][1] = (-out).extend(1.0).to_array();
            data[4][2][0] = 1.0;
            data[4][3] = [0.0, 15.0, 0.8, 0.016];
            data[SLOT] = [
                (rot * Vec3::Y).extend(12.5).to_array(),
                center.extend((0.7125_f32.powi(2) + 0.09).sqrt()).to_array(),
                [0., 0.006, 0., 0.],
                [0., 0.004, 0., 0.],
            ];
            let field = SoftSurface::read(&palette).unwrap();
            let free = field.chest_offset(p, 1.);
            let pressed = field.offset(p, Vec2::ONE);
            assert!(free.dot(out) > 0.001 && pressed.dot(out) < -0.003);
            palette[AVATAR_SOFT_DEFORM + SLOT] = [[0.; 4]; 4];
            let contact = SoftSurface::read(&palette).unwrap().offset(p + free, Vec2::ONE);
            assert!(pressed.distance(free + contact) < 1e-6);
            rot.inverse() * pressed
        };
        let flat = compare(Quat::IDENTITY);
        assert!(flat.distance(compare(Quat::from_rotation_y(1.5) * Quat::from_rotation_x(-0.78))) < 1e-5);
    }

    #[test]
    fn independent_stride_reaches_the_hip_boundary_without_contact_indenters() {
        assert!(SoftSurface::read(&[]).is_none());
        let mut palette = vec![[[0.0; 4]; 4]; AVATAR_SOFT_DEFORM + AVATAR_SOFT_MATRICES];
        assert!(SoftSurface::read(&palette).is_none());
        let data = &mut palette[AVATAR_SOFT_DEFORM..];
        data[0][3][3] = aurora_render::AVATAR_SOFT_MARK;
        data[1][3][3] = 1.0;
        data[10] = [
            [0.0, 1.0, 0.0, 0.25],
            [0.0, 0.0, 1.0, 0.0],
            [0.0; 4],
            [0.010, 0.005, -0.006, -0.009],
        ];
        let field = SoftSurface::read(&palette).unwrap();
        let hip = Vec2::Y;
        for (sign, y, z) in [(1.0, 0.010, 0.005), (-1.0, -0.006, -0.009)] {
            let point = Vec3::Y * (sign * 0.085);
            let expected = Vec3::new(0.0, y, z);
            assert!(field.offset(point, hip).distance(expected) < 1e-6);
            assert!(field.offset(point, Vec2::ONE).distance(expected) < 1e-6);
            assert_eq!(field.offset(point, Vec2::ZERO), Vec3::ZERO);
            assert_eq!(field.offset(point + Vec3::X, hip), Vec3::ZERO);
        }
    }
}

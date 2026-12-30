//! Displacement of the local collision skin after soft contact.
//!
//! The pressure solver works against the uncompressed skin. Hair should
//! see the resulting indentation and independent cheek motion, without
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
    // Empty on a stride-only frame. The vertex loop can skip all pressure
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

    // Position in skeleton space. The eligibility factors were evaluated
    // once from the original vertex influences when the outfit changed.
    pub(super) fn offset(&self, p: Vec3, skin: Vec2) -> Vec3 {
        if skin.y <= 1e-4 {
            return Vec3::ZERO;
        }
        let frame = &self.data[10];
        let mut stride = Vec3::ZERO;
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
            stride = (side * (yz[0] * left + yz[2] * (1.0 - left)) + up * (yz[1] * left + yz[3] * (1.0 - left))) * cheek;
        }
        if !self.has_pressure() {
            return stride;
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
            return stride;
        }
        stride + self.pressure(p, skin.x, cheek)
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

        let g_chest = smoothstep(m2[0][3], m2[0][3] + 0.080, (p_skel - v3(m1[0])).dot(v3(m2[0])));
        let g_torso = smoothstep(m2[1][3], m2[1][3] + 0.080, (p_skel - v3(m1[1])).dot(v3(m2[1])));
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

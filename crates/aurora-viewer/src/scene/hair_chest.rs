//! Mesh-fitted body and anterior chest/breast contact for hair.
//! Decoded off-thread, then fitted when the avatar's outfit or shape changes.
//! Follows the live articulated spine (`mPelvis -> mTorso -> mChest -> mNeck -> mHead`)
//! and live bouncing `LEFT_PEC` / `RIGHT_PEC` bones.

use super::anim::Rig;
use super::animesh::JointBounds;
use super::appendage_physics::smoothstep;
use super::avatar::AvatarLibrary;
use super::hair_physics::HairRig;
use super::{hair_collar, hair_live};
use aurora_assets::{MeshFace, SkinInfo};
use aurora_render::SkinBind;
use glam::{Mat4, Quat, Vec2, Vec3, Vec4};
use std::f32::consts::{PI, TAU};
use std::sync::Arc;

/// Height slices along the spine polyline (`pelvis_bot -> torso -> chest -> neck -> head`).
pub(super) const BODY_MAP_SLICES: usize = 32;
pub(super) const BODY_MAP_BLOCKS: usize = BODY_MAP_SLICES + hair_collar::BLOCKS;
/// Angular bins around each slice (`theta in [-PI, PI)`, 11.25° spacing).
pub(super) const BODY_MAP_ANGLES: usize = 32;
/// Quantization step (m) for 12-bit packed polar radii (`0..=4095` -> `0..0.614 m`, 0.15 mm step).
pub(super) const BODY_MAP_R_STEP: f32 = 0.00015;
pub(super) const BODY_MAP_R_MAX_Q: u32 = 4095;
/// Max sampled vertices per mesh face when extracting compact body surface samples.
const BODY_FACE_SAMPLE_CAP: usize = 2400;

#[derive(Clone, Copy, Debug)]
pub(super) struct PecFit {
    /// Center of the breast dome relative to the neutral `LEFT_PEC`/`RIGHT_PEC`
    /// origin, expressed in `mChest`-aligned neutral metres.
    pub offset: Vec3,
    /// Ellipsoid semi-axes `(forward, left, up)` in `mChest`-aligned metres.
    pub radii: Vec3,
}

#[derive(Clone, Copy, Debug)]
pub(super) struct WallFit {
    /// Center of the anterior chest-wall dome relative to neutral `mChest`,
    /// expressed in `mChest`-aligned metres.
    pub offset: Vec3,
    /// Ellipsoid semi-axes `(forward, left, up)` in `mChest`-aligned metres.
    pub radii: Vec3,
}

/// Measured per-avatar limb and jaw capsule radii extracted from worn body/head meshes
/// so arms, forearms, and cheeks hug the actual mesh instead of hardcoded guesses.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct LimbFit {
    /// `(shoulder_end_r, elbow_end_r)` for left `[0]` and right `[1]` upper arms.
    pub upper_arm: [Option<(f32, f32)>; 2],
    /// `(elbow_end_r, wrist_end_r)` for left `[0]` and right `[1]` forearms.
    pub forearm: [Option<(f32, f32)>; 2],
    /// Jaw/cheek radius for `cranium_cap`.
    pub jaw_radius: Option<f32>,
}

/// Live 4-segment articulated spine polyline (`pelvis_bot -> mTorso -> mChest -> mNeck -> mHead`)
/// shared identically by CPU hair guide strands and GPU `H[25..28]` shaders.
#[derive(Clone, Copy, Debug)]
pub(super) struct LiveSpine {
    pub pts: [Vec3; 5],
    pub fwd: [Vec3; 4],
    pub left: [Vec3; 4],
    pub knots: [f32; 3],
    pub spine_len: f32,
    pub max_r: f32,
}

#[derive(Clone, Copy, Debug)]
pub(super) struct SpineEval {
    pub origin: Vec3,
    pub fwd: Vec3,
    pub left: Vec3,
    pub up: Vec3,
    pub u: f32,
    pub d_min: f32,
    pub end_bot: f32,
    pub end_top: f32,
}

impl LiveSpine {
    fn from_mats(hrig: &HairRig, mut get_mat: impl FnMut(usize) -> Option<Mat4>, saved: Option<([f32; 3], f32, f32)>) -> Option<Self> {
        let m_pelvis = get_mat(hrig.pelvis)?;
        let m_torso = get_mat(hrig.body_bones[2]?)?;
        let m_chest = get_mat(hrig.body_bones[1]?)?;
        let m_neck = get_mat(hrig.body_bones[0]?)?;
        let m_head = get_mat(hrig.head)?;

        let unpack = |m: Mat4| -> Option<(Vec3, Vec3, Vec3)> {
            let (_, rot, pos) = m.to_scale_rotation_translation();
            if !(rot.is_finite() && pos.is_finite()) {
                return None;
            }
            let rot = rot.normalize();
            let fwd = (rot * Vec3::X).normalize_or(Vec3::X);
            let left_raw = rot * Vec3::Y;
            let left = (left_raw - fwd * left_raw.dot(fwd)).normalize_or(Vec3::Y);
            Some((pos, fwd, left))
        };

        let (p_pelvis, fwd_0, left_0) = unpack(m_pelvis)?;
        let (p_torso, fwd_1, left_1) = unpack(m_torso)?;
        let (p_chest, fwd_2, left_2) = unpack(m_chest)?;
        let (p_neck, fwd_3, left_3) = unpack(m_neck)?;
        let (p_head, fwd_h, left_h) = unpack(m_head)?;

        let pelvis_up = fwd_0.cross(left_0).normalize_or(Vec3::Z);
        let head_up = fwd_h.cross(left_h).normalize_or(Vec3::Z);
        let bs = ((p_neck - p_chest).length() / 0.251).clamp(0.65, 1.65);

        let pts = [
            p_pelvis - pelvis_up * (0.15 * bs),
            p_torso,
            p_chest,
            p_neck,
            p_head + head_up * (0.015 * bs),
        ];
        let (knots, spine_len, max_r) = if let Some(s) = saved {
            s
        } else {
            let l0 = pts[0].distance(pts[1]).max(0.02);
            let l1 = pts[1].distance(pts[2]).max(0.02);
            let l2 = pts[2].distance(pts[3]).max(0.02);
            let l3 = pts[3].distance(pts[4]).max(0.02);
            let total = (l0 + l1 + l2 + l3).max(0.25);
            let u1 = (l0 / total).clamp(0.08, 0.45);
            let u2 = ((l0 + l1) / total).clamp(u1 + 0.12, 0.72);
            let u3 = ((l0 + l1 + l2) / total).clamp(u2 + 0.12, 0.94);
            ([u1, u2, u3], total, 0.35 * bs)
        };
        Some(Self {
            pts,
            fwd: [fwd_0, fwd_1, fwd_2, fwd_3],
            left: [left_0, left_1, left_2, left_3],
            knots,
            spine_len,
            max_r,
        })
    }

    pub(super) fn from_neutral(hrig: &HairRig, neutral: &[Mat4]) -> Option<Self> {
        Self::from_mats(hrig, |j| neutral.get(j).copied(), None)
    }

    pub(super) fn from_palette(hrig: &HairRig, map: &BodySurfaceMap, palette: &[[[f32; 4]; 4]]) -> Option<Self> {
        Self::from_mats(
            hrig,
            |j| palette.get(j).map(Mat4::from_cols_array_2d),
            Some((map.knots, map.spine_len, map.max_r)),
        )
    }

    /// Pack into `H[25..28]` (3 matrices, replacing the puffy torso capsules when the body surface map is active).
    pub(super) fn palette(self) -> [[[f32; 4]; 4]; 3] {
        [
            Mat4::from_cols(
                self.pts[0].extend(self.spine_len),
                self.pts[1].extend(self.knots[0]),
                self.pts[2].extend(self.knots[1]),
                self.pts[3].extend(self.knots[2]),
            )
            .to_cols_array_2d(),
            Mat4::from_cols(
                self.fwd[0].extend(self.pts[4].x),
                self.fwd[1].extend(self.pts[4].y),
                self.fwd[2].extend(self.pts[4].z),
                self.fwd[3].extend(self.max_r),
            )
            .to_cols_array_2d(),
            Mat4::from_cols(
                self.left[0].extend(0.0),
                self.left[1].extend(0.0),
                self.left[2].extend(0.0),
                self.left[3].extend(0.0),
            )
            .to_cols_array_2d(),
        ]
    }

    #[cfg(test)]
    pub(super) fn from_packed(m25: [[f32; 4]; 4], m26: [[f32; 4]; 4], m27: [[f32; 4]; 4]) -> Self {
        let p0 = Vec4::from_array(m25[0]);
        let p1 = Vec4::from_array(m25[1]);
        let p2 = Vec4::from_array(m25[2]);
        let p3 = Vec4::from_array(m25[3]);
        let f0 = Vec4::from_array(m26[0]);
        let f1 = Vec4::from_array(m26[1]);
        let f2 = Vec4::from_array(m26[2]);
        let f3 = Vec4::from_array(m26[3]);
        let l0 = Vec4::from_array(m27[0]);
        let l1 = Vec4::from_array(m27[1]);
        let l2 = Vec4::from_array(m27[2]);
        let l3 = Vec4::from_array(m27[3]);
        Self {
            pts: [
                p0.truncate(),
                p1.truncate(),
                p2.truncate(),
                p3.truncate(),
                Vec3::new(f0.w, f1.w, f2.w),
            ],
            fwd: [f0.truncate(), f1.truncate(), f2.truncate(), f3.truncate()],
            left: [l0.truncate(), l1.truncate(), l2.truncate(), l3.truncate()],
            knots: [p1.w, p2.w, p3.w],
            spine_len: p0.w,
            max_r: f3.w,
        }
    }

    /// Smooth $C^\infty$ soft-min projection onto the 4-segment spine polyline.
    /// Produces continuous `(origin, fwd, left, up, u)` with zero Voronoi creases across spine bends.
    #[inline]
    pub(super) fn eval(self, p: Vec3) -> SpineEval {
        let us = [0.0, self.knots[0], self.knots[1], self.knots[2], 1.0];
        let mut c = [Vec3::ZERO; 4];
        let mut d = [0.0f32; 4];
        let mut u_s = [0.0f32; 4];
        let mut f_s = [Vec3::ZERO; 4];
        let mut l_s = [Vec3::ZERO; 4];
        let mut s_bot = 0.0f32;
        let mut s_top = 0.0f32;
        for s in 0..4usize {
            let a = self.pts[s];
            let ab = self.pts[s + 1] - a;
            let ab2 = ab.length_squared().max(1e-8);
            let t_raw = (p - a).dot(ab) / ab2;
            let t = t_raw.clamp(0.0, 1.0);
            c[s] = a + ab * t;
            d[s] = (p - c[s]).length();
            u_s[s] = us[s] + (us[s + 1] - us[s]) * t;
            let fi1 = (s + 1).min(3);
            f_s[s] = self.fwd[s].lerp(self.fwd[fi1], t);
            l_s[s] = self.left[s].lerp(self.left[fi1], t);
            if s == 0 {
                s_bot = t_raw * ab2.sqrt();
            } else if s == 3 {
                s_top = (t_raw - 1.0) * ab2.sqrt();
            }
        }
        let d_min = d[0].min(d[1]).min(d[2].min(d[3]));
        let mut w = [0.0f32; 4];
        let mut w_sum = 0.0f32;
        for s in 0..4usize {
            w[s] = (-(d[s] - d_min) / 0.022).exp();
            w_sum += w[s];
        }
        let inv_w = 1.0 / w_sum.max(1e-6);
        let origin = (c[0] * w[0] + c[1] * w[1] + c[2] * w[2] + c[3] * w[3]) * inv_w;
        let u = ((u_s[0] * w[0] + u_s[1] * w[1] + u_s[2] * w[2] + u_s[3] * w[3]) * inv_w).clamp(0.0, 1.0);
        let fwd_acc = (f_s[0] * w[0] + f_s[1] * w[1] + f_s[2] * w[2] + f_s[3] * w[3]) * inv_w;
        let left_acc = (l_s[0] * w[0] + l_s[1] * w[1] + l_s[2] * w[2] + l_s[3] * w[3]) * inv_w;
        let fwd = fwd_acc.normalize_or(Vec3::X);
        let left = (left_acc - fwd * left_acc.dot(fwd)).normalize_or(Vec3::Y);
        let up = fwd.cross(left).normalize_or(Vec3::Z);
        let end_bot = (w[0] * inv_w) * (-s_bot).max(0.0);
        let end_top = (w[3] * inv_w) * s_top.max(0.0);
        SpineEval {
            origin,
            fwd,
            left,
            up,
            u,
            d_min,
            end_bot,
            end_top,
        }
    }
}

/// Compact 32x32 spine-aligned cylindrical surface map of the worn body mesh
/// (pelvis/butt -> waist/lower back -> ribcage/upper back -> collarbones/shoulders -> neck).
/// A radial map plus the diagonal collar (10 KiB) uploaded once per outfit change and evaluated
/// identically on GPU (`object.wgsl` + `rt_common.wgsl`) and CPU (`hair_physics.rs`).
#[derive(Clone, Debug)]
pub(super) struct BodySurfaceMap {
    pub collar: Box<[SkinBind]>,
    pub radii: [[f32; BODY_MAP_ANGLES]; BODY_MAP_SLICES],
    pub centers: [[f32; 2]; BODY_MAP_SLICES],
    pub slice_max_r: [f32; BODY_MAP_SLICES],
    pub knots: [f32; 3],
    pub spine_len: f32,
    pub max_r: f32,
}

#[inline]
pub(super) fn soft_ramp(u: f32, eps: f32) -> f32 {
    if u <= -eps {
        0.0
    } else if u < eps {
        let t = u + eps;
        (t * t) / (4.0 * eps)
    } else {
        u
    }
}

#[inline]
fn smootherstep(e0: f32, e1: f32, x: f32) -> f32 {
    let t = ((x - e0) / (e1 - e0).max(1e-5)).clamp(0.0, 1.0);
    t * t * t * (t * (t * 6.0 - 15.0) + 10.0)
}

#[inline]
fn support_clearance(rest_gap: f32, load: f32, thickness: f32) -> f32 {
    load * (0.24 * (rest_gap + 0.065)).clamp(0.002, thickness)
}

// A cubic B-spline keeps both the radius and its slope continuous at the
// sampled rings and around the azimuth seam. Its weights stay nonnegative,
// so the reconstructed surface stays within the nearby measured bounds.
fn body_map_spline(t: f32) -> (Vec4, Vec4) {
    let v = 1.0 - t;
    let t2 = t * t;
    let v2 = v * v;
    let weights = Vec4::new(v2 * v, 4.0 - 6.0 * t2 + 3.0 * t2 * t, 4.0 - 6.0 * v2 + 3.0 * v2 * v, t2 * t) / 6.0;
    let slopes = 0.5 * Vec4::new(-v2, -4.0 * t + 3.0 * t2, 4.0 * v - 3.0 * v2, t2);
    (weights, slopes)
}

// Smoothly hand deep penetrations to the common front/back direction.
// Grazing contacts and outer shoulders retain their fitted normal.
pub(super) fn hair_core_weight(anchor: f32, offset: f32, transverse: f32, radius: f32, depth: f32) -> f32 {
    smoothstep(0.15, 0.58, anchor.abs())
        * (1.0 - smoothstep(0.30, 0.95, anchor.signum() * offset / radius))
        * (1.0 - smoothstep(0.38, 0.95, transverse / radius))
        * smoothstep(0.0, 0.014, depth)
}

// The fixed-length guide can slide up or down a slope as a unit. A card
// vertex has no neighbors in the shader, so its residual contact stays
// within the spine section to avoid folding one row over the next.
#[derive(Clone, Copy)]
pub(super) struct BodyContact {
    margin: f32,
    follow_slope: bool,
}

impl BodyContact {
    pub(super) fn guide(margin: f32) -> Self {
        Self {
            margin,
            follow_slope: true,
        }
    }

    // CPU reference for the two vertex shaders.
    #[cfg(test)]
    pub(super) const CARD: Self = Self {
        margin: 0.002,
        follow_slope: false,
    };
}

impl BodySurfaceMap {
    // At the front and back seams the cubic basis has weights [1,23,23,1]/48.
    // Keep these radii available for a deep crossing where the polar angle
    // of the intruding vertex is unreliable.
    fn axial_radius(&self, iz: usize, front: bool) -> f32 {
        let row = &self.radii[iz];
        let first = if front { BODY_MAP_ANGLES / 2 - 2 } else { BODY_MAP_ANGLES - 2 };
        let r = |i: usize| row[(first + i) % BODY_MAP_ANGLES];
        (r(0) + 23.0 * (r(1) + r(2)) + r(3)) / 48.0
    }

    /// Pack all 32 height slices into 32 `SkinBind` entries (1 entry per height slice):
    /// - `inverse_bind`: 16 exact 24-bit integer floats packing 32 x 12-bit radii (`0.15 mm` step).
    /// - `joint`: `[cx.to_bits(), cy.to_bits(), slice_max_r.to_bits(), packed axial radii]`.
    ///
    /// The diagonal neck/shoulder data follows the last radial slice.
    pub(super) fn pack_skin_binds(&self) -> [SkinBind; BODY_MAP_BLOCKS] {
        std::array::from_fn(|iz| {
            if iz >= BODY_MAP_SLICES {
                return self.collar.get(iz - BODY_MAP_SLICES).copied().unwrap_or(hair_collar::EMPTY);
            }
            let mut mat = [[0.0f32; 4]; 4];
            for w in 0..16usize {
                let q0 = (self.radii[iz][2 * w] / BODY_MAP_R_STEP)
                    .round()
                    .clamp(0.0, BODY_MAP_R_MAX_Q as f32) as u32;
                let q1 = (self.radii[iz][2 * w + 1] / BODY_MAP_R_STEP)
                    .round()
                    .clamp(0.0, BODY_MAP_R_MAX_Q as f32) as u32;
                let packed = q0 | (q1 << 12);
                mat[w >> 2][w & 3] = packed as f32;
            }
            let axial = |front| {
                (self.axial_radius(iz, front) / BODY_MAP_R_STEP)
                    .round()
                    .clamp(0.0, BODY_MAP_R_MAX_Q as f32) as u32
            };
            SkinBind {
                inverse_bind: mat,
                joint: [
                    self.centers[iz][0].to_bits(),
                    self.centers[iz][1].to_bits(),
                    self.slice_max_r[iz].to_bits(),
                    ((axial(false) | (axial(true) << 12)) as f32).to_bits(),
                ],
            }
        })
    }

    /// A local posed patch or a neutral patch carried by the same joints
    /// for remote wearers. The diagonal lookup is identical on both paths.
    pub(super) fn collar_contact(&self, spine: &LiveSpine, live: Option<&hair_live::Surface>, point: Vec3, margin: f32) -> (Vec3, f32) {
        let data = live.map_or(&*self.collar, hair_live::Surface::collar);
        if data.is_empty() {
            return (Vec3::ZERO, 0.0);
        }
        let (x, y) = (spine.fwd[2], spine.left[2]);
        let z = x.cross(y);
        let p = point - spine.pts[3];
        let local = Vec3::new(x.dot(p), y.dot(p), z.dot(p));
        let scale = (spine.pts[2].distance(spine.pts[3]) / 0.251).clamp(0.65, 1.65);
        let (v, w) = hair_collar::contact(data, local, scale, margin);
        (x * v.x + y * v.y + z * v.z, w)
    }

    fn sample_profile(&self, slices: [usize; 4], height_w: Vec4, height_slope: Vec4, theta: f32) -> (f32, f32, f32) {
        let bins_per_radian = BODY_MAP_ANGLES as f32 / TAU;
        let bin = (theta + PI) * bins_per_radian - 0.5;
        let first = bin.floor() as i32 - 1;
        let angles: [usize; 4] = std::array::from_fn(|i| (first + i as i32).rem_euclid(BODY_MAP_ANGLES as i32) as usize);
        let (angle_w, angle_slope) = body_map_spline(bin - bin.floor());
        let rows = slices.map(|iz| Vec4::from_array(angles.map(|it| self.radii[iz][it])));
        let radii = Vec4::from_array(rows.map(|row| row.dot(angle_w)));
        let radial_slopes = Vec4::from_array(rows.map(|row| row.dot(angle_slope)));
        (
            radii.dot(height_w),
            radial_slopes.dot(height_w) * bins_per_radian,
            radii.dot(height_slope),
        )
    }

    /// Evaluate the fitted torso in skeleton space. The card path mirrors
    /// hair_body_map_push in object.wgsl and rt_common.wgsl.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn push(
        &self,
        spine: &LiveSpine,
        p: Vec3,
        before: Vec3,
        chest_fwd: Vec3,
        escape_dir: Vec3,
        anti_tunnel: f32,
        front_lock: f32,
        back_lock: f32,
        rest_pose: Vec4,
        contact: BodyContact,
    ) -> Vec3 {
        let skin_margin = contact.margin;
        let sp = spine.eval(p);
        if sp.d_min > spine.max_r + 0.09 || sp.end_top > 0.032 || sp.end_bot > 0.048 {
            return Vec3::ZERO;
        }
        let end_w = (1.0 - smoothstep(0.0, 0.028, sp.end_top)) * (1.0 - smoothstep(0.0, 0.045, sp.end_bot));
        if end_w <= 1e-4 {
            return Vec3::ZERO;
        }
        let fz = (sp.u * (BODY_MAP_SLICES - 1) as f32).clamp(0.0, (BODY_MAP_SLICES - 1) as f32);
        let iz0 = (fz.floor() as usize).min(BODY_MAP_SLICES - 2);
        let slices = [iz0.saturating_sub(1), iz0, iz0 + 1, (iz0 + 2).min(BODY_MAP_SLICES - 1)];
        let tz = (fz - iz0 as f32).clamp(0.0, 1.0);
        let (height_w, height_slope) = body_map_spline(tz);

        let cx = Vec4::from_array(slices.map(|iz| self.centers[iz][0])).dot(height_w);
        let cy = Vec4::from_array(slices.map(|iz| self.centers[iz][1])).dot(height_w);
        let r_max_local = Vec4::from_array(slices.map(|iz| self.slice_max_r[iz])).dot(height_w);

        let center_p = sp.origin + sp.fwd * cx + sp.left * cy;
        let rel = p - center_p;
        let dx = rel.dot(sp.fwd);
        let dy = rel.dot(sp.left);
        let r_cur = dx.hypot(dy);
        if r_cur > r_max_local + skin_margin + 0.024 {
            return Vec3::ZERO;
        }
        let (r_surf, dr_dtheta, dr_du) = self.sample_profile(slices, height_w, height_slope, dy.atan2(dx));
        if r_surf <= 1e-4 {
            return Vec3::ZERO;
        }

        let fl = front_lock * (1.0 - smoothstep(spine.knots[2] - 0.05, spine.knots[2] + 0.02, sp.u));
        let e_r = if r_cur > 1e-4 {
            (sp.fwd * dx + sp.left * dy) / r_cur
        } else if back_lock > fl {
            -chest_fwd
        } else {
            chest_fwd
        };
        let e_t = sp.up.cross(e_r).normalize_or(sp.left);
        let dr_dz = dr_du * ((BODY_MAP_SLICES - 1) as f32 / spine.spine_len.max(0.25));
        let slope_t = (dr_dtheta / r_surf.max(0.04)).clamp(-0.85, 0.85);
        let slope_z = if contact.follow_slope { dr_dz.clamp(-0.75, 0.75) } else { 0.0 };
        let n_surf = (e_r - e_t * slope_t - sp.up * slope_z).normalize_or(e_r);

        let load = rest_pose.w * smoothstep(-0.25, 0.45, n_surf.dot(rest_pose.truncate()));
        let rest_gap = (before - center_p).dot(e_r) - r_surf;
        let clearance = skin_margin + support_clearance(rest_gap, load, 0.011);
        let depth = r_surf + clearance - r_cur;
        // Fade in the extra correction when a strand crosses onto the wrong
        // side of the body, so touching the shell cannot trigger a jump.
        let rear_recovery = back_lock * smoothstep(0.15, 0.35, back_lock) * dx.max(0.0);
        let front_recovery = fl * smoothstep(0.15, 0.35, fl) * (-dx).max(0.0);
        let recovery = 1.35 * rear_recovery.max(front_recovery);
        let pen_rad = depth + smoothstep(0.0, 0.018, depth) * (recovery - depth).max(0.0);
        let pen_perp = pen_rad * n_surf.dot(e_r).max(0.45);
        let pen = soft_ramp(pen_perp, 0.003) * end_w;
        if pen <= 1e-5 {
            return Vec3::ZERO;
        }

        // Deep inside a cross-section, radial projection magnifies a tiny
        // difference in angle into a large separation. For locked strands
        // recover toward one measured plane, retaining transverse spacing.
        // Leave the actual contour, including shoulder glide, to shallow hits.
        let anchor = front_lock - back_lock;
        let side = anchor.signum();
        let core = hair_core_weight(anchor, dx, dy.abs(), r_surf, depth);
        let mut plane_push = Vec3::ZERO;
        if core > 0.0 {
            let radius = Vec4::from_array(slices.map(|iz| self.axial_radius(iz, anchor > 0.0))).dot(height_w);
            // Follow the curvature near the midline, avoiding a flat patch.
            let sag = 0.5 * dy * dy / r_max_local.max(0.04);
            let signed_depth = radius + clearance - sag - side * dx;
            plane_push = sp.fwd * (side * signed_depth.max(0.0) * end_w);
        }
        let center_fade = smoothstep(0.05 * r_surf, 0.45 * r_surf, r_cur);
        let eff_fade = center_fade + (1.0 - center_fade) * (0.85 * fl.max(back_lock));
        let push_mag = pen * eff_fade;
        let fwd_n = n_surf.dot(chest_fwd);
        let direction = if fl > 1e-4 && fwd_n < 0.0 {
            (n_surf + chest_fwd * (-fwd_n * 1.80 * fl)).normalize_or(chest_fwd)
        } else if back_lock > 1e-4 && fwd_n > 0.0 {
            let biased = n_surf - chest_fwd * (fwd_n * 1.65 * back_lock) + escape_dir * (0.45 * back_lock * fwd_n);
            biased.normalize_or(-chest_fwd)
        } else {
            let tilt = anti_tunnel * smootherstep(-0.10, 0.65, fwd_n);
            let slide = escape_dir - n_surf * escape_dir.dot(n_surf);
            n_surf + slide * (0.72 * tilt)
        };
        (direction * push_mag).lerp(plane_push, core)
    }
}

#[derive(Clone, Debug, Default)]
pub(super) struct ChestFit {
    pub wall: Option<WallFit>,
    pub pecs: [Option<PecFit>; 2],
    pub body_map: Option<Arc<BodySurfaceMap>>,
    pub limbs: LimbFit,
}

#[derive(Clone, Copy, Debug)]
pub(super) struct SampledChestVert {
    pub pos: [f32; 3],
    pub joints: [u8; 4],
    pub weights: [f32; 4],
}

#[derive(Clone, Debug, Default)]
pub(super) struct SampledChestFace {
    pub(super) verts: Vec<SampledChestVert>,
    // The original strided samples come first. Extra triangle corners must
    // not bias the chest, limb or cross-section percentile estimates.
    samples: usize,
    pub(super) triangles: Vec<[u16; 3]>,
}

// Cache connectivity with the skin data, never keep a second full high LOD.
// Bound both the retained topology per asset and the work of fitting a crowd.
const FACE_TRIANGLES: usize = 4096;
const MESH_TRIANGLES: usize = 8192;
const FIT_TRIANGLES: usize = 32768;

impl SampledChestFace {
    fn from_face(face: &MeshFace, budget: usize) -> Self {
        let n = face.positions.len();
        if n == 0 || face.joints.len() != n || face.weights.len() != n {
            return Self::default();
        }
        let vertex = |vi: usize| SampledChestVert {
            pos: face.positions[vi],
            joints: face.joints[vi],
            weights: face.weights[vi],
        };
        let stride = (n / BODY_FACE_SAMPLE_CAP).max(1);
        let verts: Vec<_> = (0..n).step_by(stride).map(vertex).collect();
        let mut result = Self {
            samples: verts.len(),
            verts,
            triangles: Vec::new(),
        };
        // Check before passing untrusted asset data to the native simplifier.
        if budget == 0
            || face.indices.is_empty()
            || !face.indices.len().is_multiple_of(3)
            || face.indices.iter().any(|&i| i as usize >= n)
            || face.positions.iter().any(|&p| !Vec3::from_array(p).is_finite())
        {
            return result;
        }
        let limit = budget.min(FACE_TRIANGLES);
        if stride == 1 && face.indices.len() <= limit * 3 {
            result.triangles = face.indices.as_chunks::<3>().0.to_vec();
            return result;
        }

        // Use original vertices (including joint weights) even on dense faces.
        // If topology prevents a bounded reduction, retain the point fit.
        let indices: Vec<_> = face.indices.iter().map(|&i| u32::from(i)).collect();
        let target = limit.min(BODY_FACE_SAMPLE_CAP) * 3;
        let compact = if indices.len() > target {
            meshopt::simplify_decoder(&indices, &face.positions, target, 0.01, meshopt::SimplifyOptions::None, None)
        } else {
            indices
        };
        if compact.is_empty() || compact.len() > limit * 3 {
            return result;
        }
        let mut remap = vec![u16::MAX; n];
        for (i, vi) in (0..n).step_by(stride).enumerate() {
            remap[vi] = i as u16;
        }
        for &vi in &compact {
            let vi = vi as usize;
            if remap[vi] == u16::MAX {
                if result.verts.len() == result.samples + BODY_FACE_SAMPLE_CAP {
                    result.verts.truncate(result.samples);
                    result.verts.shrink_to_fit();
                    return result;
                }
                remap[vi] = result.verts.len() as u16;
                result.verts.push(vertex(vi));
            }
        }
        result.verts.shrink_to_fit();
        result.triangles = compact
            .as_chunks::<3>()
            .0
            .iter()
            .map(|tri| tri.map(|i| remap[i as usize]))
            .collect();
        result
    }
}

/// Prepared once on the mesh decode worker per (asset, LOD).
#[derive(Clone, Debug, Default)]
pub(super) struct SampledChestMesh {
    pub faces: Vec<SampledChestFace>,
    pub(super) detail: Vec<SampledChestFace>,
}

impl SampledChestMesh {
    pub(super) fn from_faces(faces: &[MeshFace]) -> Self {
        let mut budget = MESH_TRIANGLES;
        let faces = faces
            .iter()
            .map(|face| {
                let sampled = SampledChestFace::from_face(face, budget);
                budget -= sampled.triangles.len();
                sampled
            })
            .collect();
        Self { faces, detail: vec![] }
    }

    // The local cage keeps original joint influences and connectivity.
    // Its reduction runs once on the decode worker. Keep the lightweight
    // remote sampling distribution and static body fit independent.
    pub(super) fn decoded(faces: &[MeshFace], local: bool) -> Self {
        let faces = &faces[..faces.len().min(u64::BITS as usize)];
        let mut mesh = Self::from_faces(faces);
        if local {
            let mut budget = 16_384usize;
            mesh.detail = faces
                .iter()
                .map(|face| {
                    let compact = SampledChestFace::cage(face, budget.min(8192));
                    budget -= compact.triangles.len();
                    compact
                })
                .collect();
        }
        mesh
    }
}

impl SampledChestFace {
    fn cage(face: &MeshFace, limit: usize) -> Self {
        let n = face.positions.len();
        let count = face.indices.len() / 3;
        if !(3..=65_536).contains(&n)
            || count == 0
            || limit == 0
            || !face.indices.len().is_multiple_of(3)
            || face.joints.len() != n
            || face.weights.len() != n
            || face.indices.iter().any(|&v| v as usize >= n)
            || face.positions.iter().any(|&p| !Vec3::from_array(p).is_finite())
            || face.weights.iter().flatten().any(|&w| !(0.0..=1.001).contains(&w))
        {
            return Self::default();
        }
        // Give panel boundaries priority. Coincident cuts must keep meeting
        // when the neck turns. Attribute channels are indexed by joint, not
        // by influence slot (two vertices can list the same joints in a
        // different order). The final weights are copied, never averaged.
        let target = (count / 5).clamp(64, 2200).min(limit);
        let mut indices: Vec<u32> = face.indices.iter().map(|&v| u32::from(v)).collect();
        if count > target {
            const CHANNELS: usize = 12;
            let mut totals = [0.0f32; 256];
            for (&js, &ws) in face.joints.iter().zip(&face.weights) {
                for (j, w) in js.into_iter().zip(ws) {
                    totals[j as usize] += w;
                }
            }
            let mut order: Vec<_> = (0..256).filter(|&j| totals[j] > 0.0).collect();
            order.sort_unstable_by(|&a, &b| totals[b].total_cmp(&totals[a]));
            let mut channel = [usize::MAX; 256];
            for (i, &j) in order.iter().take(CHANNELS).enumerate() {
                channel[j] = i;
            }
            let mut attributes = vec![[0.0; CHANNELS]; n];
            for ((&js, &ws), attr) in face.joints.iter().zip(&face.weights).zip(&mut attributes) {
                for (j, w) in js.into_iter().zip(ws) {
                    if let Some(a) = attr.get_mut(channel[j as usize]) {
                        *a += w;
                    }
                }
            }
            indices = meshopt::simplify_with_attributes_and_locks_decoder(
                &indices,
                &face.positions,
                attributes.as_flattened(),
                &[0.045; CHANNELS],
                size_of::<[f32; CHANNELS]>(),
                &vec![false; n],
                target * 3,
                // Keep small folds and the neck even when the target
                // triangle count would allow a much coarser panel.
                0.0025,
                meshopt::SimplifyOptions::LockBorder,
                None,
            );
        }
        if indices.len() / 3 > limit || indices.is_empty() {
            return Self::default();
        }
        // Nearby triangles share a broad-phase box when the cage is posed.
        // Sort on the decode worker, never while advancing the simulation.
        if indices.len() > 3 * 16 {
            indices = meshopt::spatial_sort_triangles_decoder(&indices, &face.positions);
        }
        let mut out = Self::default();
        let mut ids = vec![u16::MAX; n];
        for tri in indices.as_chunks::<3>().0 {
            out.triangles.push(tri.map(|v| {
                let i = v as usize;
                if ids[i] == u16::MAX {
                    ids[i] = out.verts.len() as u16;
                    out.verts.push(SampledChestVert {
                        pos: face.positions[i],
                        joints: face.joints[i],
                        weights: face.weights[i],
                    });
                }
                ids[i]
            }));
        }
        out
    }
}

pub(super) struct ChestMeshInput<'a> {
    pub skin: &'a SkinInfo,
    pub bounds: &'a [JointBounds],
    pub faces: Option<&'a [MeshFace]>,
    pub sampled: Option<&'a SampledChestMesh>,
    pub hidden_faces: u64,
}

#[inline]
pub(super) fn face_shown(hidden: u64, face: usize) -> bool {
    face >= 64 || (hidden & (1u64 << face)) == 0
}

/// Original mesh face numbers, shared by the displayed and decoded LODs.
/// A link can contain skin, decorative shells and buckles on the same rig.
/// Keep the body bakes only, excluding skirt, hair, eyes and auxiliary slots.
pub(super) fn body_faces(g: &super::ObjGpu) -> (u64, bool) {
    let mut visible = 0;
    let mut trunk = false;
    for f in &g.faces {
        let Some(slot @ (8..=10 | 40 | 41)) = f.layer.and_then(|l| l.bake) else {
            continue;
        };
        if f.te_index < 64 && f.pass != super::Pass::Hidden && !f.fully_transparent() {
            visible |= 1 << f.te_index;
            trunk |= matches!(slot, 9 | 10);
        }
    }
    (visible, trunk)
}

/// Applier bodies have no skin bake. Look for actual weights across a
/// complete body, including segmented bodies linked under one root. A
/// harness may list the whole skeleton in its bind table while only
/// having vertices on a handful of bones.
#[derive(Default)]
struct BodyWeights(u16);

impl BodyWeights {
    fn include(&mut self, skin: &SkinInfo, bounds: &[JointBounds]) {
        for b in bounds {
            let Some(name) = skin.joint_names.get(b.joint as usize) else {
                continue;
            };
            self.0 |= match name.as_str() {
                "mPelvis" | "PELVIS" | "BUTT" => 1,
                "mChest" | "CHEST" | "UPPER_BACK" => 2,
                "mElbowLeft" | "L_LOWER_ARM" => 4,
                "mElbowRight" | "R_LOWER_ARM" => 8,
                "mKneeLeft" | "L_LOWER_LEG" => 16,
                "mKneeRight" | "R_LOWER_LEG" => 32,
                "mWristLeft" | "L_HAND" => 64,
                "mWristRight" | "R_HAND" => 128,
                "mAnkleLeft" | "L_FOOT" => 256,
                "mAnkleRight" | "R_FOOT" => 512,
                "mNeck" | "NECK" => 1024,
                n if n.starts_with("mHand") => 2048,
                _ => 0,
            };
        }
    }

    fn score(&self) -> Option<u32> {
        (self.0 & 63 == 63).then_some(self.0.count_ones())
    }
}

// Two equally complete rigs could be a body and a bodysuit. In this
// case use the anatomical fallback so link order cannot select clothing.
fn unique_body(bodies: impl IntoIterator<Item = (usize, BodyWeights)>) -> Option<usize> {
    let mut best = 0;
    let mut winner = None;
    for (root, weights) in bodies {
        let Some(score) = weights.score() else { continue };
        if score > best {
            best = score;
            winner = Some(root);
        } else if score == best {
            winner = None;
        }
    }
    winner
}

impl super::Scene {
    pub(super) fn legacy_hair_body(&self, world: &super::World, members: &[usize]) -> Option<usize> {
        // Prefer explicit skin even when an outfit covers the entire body.
        if members.iter().any(|&i| self.gpu.get(i).is_some_and(|g| !g.hud && body_faces(g).1)) {
            return None;
        }
        let mut bodies = super::FastMap::<usize, BodyWeights>::default();
        for &i in members {
            let Some(g) = self.gpu.get(i) else { continue };
            if g.hud || !g.faces.iter().any(|f| f.pass != super::Pass::Hidden && !f.fully_transparent()) {
                continue;
            }
            let Some(key @ super::GeomKey::Mesh { id, .. }) = g.geom else {
                continue;
            };
            let Some(root) = Self::hair_body_root(world, i) else { continue };
            if let Some(skin) = self.meshes.meta(&id).and_then(|m| m.skin)
                && let Some(geom) = self.geom_ready(&key)
            {
                bodies.entry(root).or_default().include(&skin, &geom.joint_bounds);
            }
        }
        unique_body(bodies)
    }
}

pub(super) fn body_mask(g: &super::ObjGpu, legacy: bool) -> Option<u64> {
    let (mut visible, _) = body_faces(g);
    if visible == 0 && legacy {
        for f in &g.faces {
            if f.te_index < 64 && f.layer.is_some_and(|l| l.bake.is_none()) && f.pass != super::Pass::Hidden && !f.fully_transparent() {
                visible |= 1 << f.te_index;
            }
        }
    }
    (visible != 0).then_some(!visible)
}

#[inline]
pub(super) fn soft_max0(a: f32, b: f32, k: f32) -> f32 {
    let m = a.max(b);
    let mn = a.min(b);
    if mn <= 1e-6 {
        return m;
    }
    let h = (k - (m - mn)).max(0.0) / k;
    let fade = smoothstep(0.0, k, mn);
    m + h * h * k * 0.25 * fade
}

#[inline]
fn is_trunk_joint_name(name: &str) -> bool {
    matches!(
        name,
        "mChest" | "CHEST" | "mTorso" | "UPPER_BACK" | "mSpine3" | "mSpine4" | "L_CLAVICLE" | "R_CLAVICLE" | "mCollarLeft" | "mCollarRight"
    )
}

#[inline]
pub(super) fn is_body_map_trunk_joint(name: &str) -> bool {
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
            | "mSpine3"
            | "mSpine4"
            | "mChest"
            | "CHEST"
            | "UPPER_BACK"
            | "L_UPPER_BACK"
            | "R_UPPER_BACK"
            | "mNeck"
            | "NECK"
            | "mCollarLeft"
            | "mCollarRight"
            | "L_CLAVICLE"
            | "R_CLAVICLE"
    )
}

#[inline]
fn is_hip_joint_name(name: &str) -> bool {
    matches!(name, "mHipLeft" | "mHipRight" | "L_UPPER_LEG" | "R_UPPER_LEG")
}

#[inline]
fn is_upper_arm_joint(name: &str) -> Option<usize> {
    match name {
        "mShoulderLeft" | "L_UPPER_ARM" => Some(0),
        "mShoulderRight" | "R_UPPER_ARM" => Some(1),
        _ => None,
    }
}

#[inline]
fn is_forearm_joint(name: &str) -> Option<usize> {
    match name {
        "mElbowLeft" | "L_LOWER_ARM" => Some(0),
        "mElbowRight" | "R_LOWER_ARM" => Some(1),
        _ => None,
    }
}

#[inline]
fn is_head_jaw_joint(name: &str) -> bool {
    matches!(name, "mHead" | "HEAD" | "mFaceJaw")
}

/// Trunk or limb influences used by the fitted surface and the local cage.
#[inline]
pub(super) fn is_body_collision_joint(name: &str) -> bool {
    matches!(name, "LEFT_PEC" | "RIGHT_PEC") || is_body_map_trunk_joint(name) || super::body_proxy::limb(name).is_some()
}

#[inline]
fn percentile_sorted(sorted: &[f32], q: f32) -> f32 {
    if sorted.is_empty() {
        return 0.0;
    }
    let idx = ((sorted.len() - 1) as f32 * q.clamp(0.0, 1.0)).round() as usize;
    sorted[idx.min(sorted.len() - 1)]
}

#[derive(Clone, Copy)]
struct TrunkSample {
    primary: bool,
    p_skel: Vec3,
    w_l: f32,
    w_r: f32,
}

type BodyRadii = [[f32; BODY_MAP_ANGLES]; BODY_MAP_SLICES];

// Slice the skinned triangles in the same spine coordinates used for lookup.
// A slice intersects a triangle in a line segment. Intersect that segment
// with each bin's center ray, keeping the outside surface across layers.
// This only runs during a refit. No triangles are uploaded or traversed per frame.
fn triangle_radii(corners: &[Option<Vec3>], triangles: &[[usize; 3]], centers: &[f32; BODY_MAP_SLICES], bs: f32) -> BodyRadii {
    let mut hits = [[0.0f32; BODY_MAP_ANGLES]; BODY_MAP_SLICES];
    let rays: [Vec2; BODY_MAP_ANGLES] = std::array::from_fn(|it| Vec2::from_angle((it as f32 + 0.5) * (TAU / BODY_MAP_ANGLES as f32) - PI));
    for &tri in triangles {
        let [Some(mut a), Some(mut b), Some(mut c)] = tri.map(|i| corners[i]) else {
            continue;
        };
        if a.z > b.z {
            std::mem::swap(&mut a, &mut b);
        }
        if b.z > c.z {
            std::mem::swap(&mut b, &mut c);
        }
        if a.z > b.z {
            std::mem::swap(&mut a, &mut b);
        }
        if c.z - a.z < 1e-5 {
            continue;
        }
        // Include the lower edge and exclude the upper one, so shared
        // horizontal edges are covered once without a zero denominator.
        for iz in (a.z.ceil() as usize)..(c.z.ceil() as usize).min(BODY_MAP_SLICES) {
            let z = iz as f32;
            let cross = |lo: Vec3, hi: Vec3| lo.truncate().lerp(hi.truncate(), (z - lo.z) / (hi.z - lo.z)) - Vec2::X * centers[iz];
            let p = cross(a, c);
            let q = if z < b.z { cross(a, b) } else { cross(b, c) };
            let edge = q - p;
            let area = p.perp_dot(edge);
            for (hit, &dir) in hits[iz].iter_mut().zip(&rays) {
                let denom = dir.perp_dot(edge);
                if denom.abs() < 1e-8 {
                    continue;
                }
                let t = p.perp_dot(dir) / denom;
                if (-1e-5..=1.00001).contains(&t) {
                    let radius = area / denom;
                    if radius > *hit && (0.015 * bs..=0.34 * bs).contains(&radius) {
                        *hit = radius;
                    }
                }
            }
        }
    }
    hits
}

fn bake_body_surface_map(
    neutral_spine: LiveSpine,
    trunk_samples: &[TrunkSample],
    triangles: &[[usize; 3]],
    exclude_pec: [bool; 2],
    bs: f32,
) -> Option<Arc<BodySurfaceMap>> {
    if trunk_samples.len() < 120 {
        return None;
    }
    let u1 = neutral_spine.knots[0];
    let u2 = neutral_spine.knots[1];
    let u3 = neutral_spine.knots[2];

    let mut projected = vec![None; trunk_samples.len()];
    let mut primary_count = 0;
    let mut slice_xs: [Vec<f32>; BODY_MAP_SLICES] = std::array::from_fn(|_| Vec::new());

    for (i, &s) in trunk_samples.iter().enumerate() {
        if (exclude_pec[0] && s.w_l >= 0.35) || (exclude_pec[1] && s.w_r >= 0.35) {
            continue;
        }
        let sp = neutral_spine.eval(s.p_skel);
        if sp.end_bot > 0.025 || sp.end_top > 0.025 {
            continue;
        }
        let rel = s.p_skel - sp.origin;
        let lx = rel.dot(sp.fwd);
        let ly = rel.dot(sp.left);
        // Anatomical envelope per height band rejects flared hoop skirts, capes, and backpacks
        // while keeping full curvy hips, busty ribcages, muscular backs, and broad shoulders.
        let (max_x, max_y) = if sp.u >= u3 - 0.02 {
            (0.115 * bs, 0.115 * bs)
        } else if sp.u >= u2 + 0.40 * (u3 - u2) {
            (0.205 * bs, 0.255 * bs)
        } else if sp.u >= u1 {
            (0.225 * bs, 0.245 * bs)
        } else {
            (0.265 * bs, 0.285 * bs)
        };
        if lx.abs() > max_x || ly.abs() > max_y {
            continue;
        }
        let fz = sp.u * (BODY_MAP_SLICES - 1) as f32;
        projected[i] = Some(Vec3::new(lx, ly, fz));
        if !s.primary {
            continue;
        }
        primary_count += 1;
        let iz = (fz.round() as usize).min(BODY_MAP_SLICES - 1);
        slice_xs[iz].push(lx);
    }

    if primary_count < 120 {
        return None;
    }

    // 1. Center each height slice along the anterior-posterior midpoint (`cx[iz]`) so lumbar
    //    lordosis (inward lower back), chest forward offset, and butt posterior projection stay
    //    star-shaped with maximum angular precision on both front and back.
    let mut cx = [0.0f32; BODY_MAP_SLICES];
    let mut cx_has = [false; BODY_MAP_SLICES];
    for iz in 0..BODY_MAP_SLICES {
        if slice_xs[iz].len() >= 6 {
            slice_xs[iz].sort_by(f32::total_cmp);
            let lo = percentile_sorted(&slice_xs[iz], 0.05);
            let hi = percentile_sorted(&slice_xs[iz], 0.95);
            cx[iz] = (0.5 * (lo + hi)).clamp(-0.075 * bs, 0.075 * bs);
            cx_has[iz] = true;
        }
    }
    for iz in 0..BODY_MAP_SLICES {
        if cx_has[iz] {
            continue;
        }
        let lo = (0..iz).rev().find(|&k| cx_has[k]);
        let hi = ((iz + 1)..BODY_MAP_SLICES).find(|&k| cx_has[k]);
        cx[iz] = match (lo, hi) {
            (Some(a), Some(b)) => {
                let t = (iz - a) as f32 / (b - a) as f32;
                cx[a] + (cx[b] - cx[a]) * t
            }
            (Some(a), None) => cx[a],
            (None, Some(b)) => cx[b],
            (None, None) => 0.0,
        };
    }
    for _ in 0..2 {
        let prev = cx;
        for iz in 0..BODY_MAP_SLICES {
            let a = prev[iz.saturating_sub(1)];
            let b = prev[iz];
            let c = prev[(iz + 1).min(BODY_MAP_SLICES - 1)];
            cx[iz] = 0.25 * a + 0.50 * b + 0.25 * c;
        }
    }

    // 2. Bin polar radii `r(iz, it)` around `(cx[iz], 0)` with slight vertical overlap so
    //    sparse triangle rings never skip between adjacent height slices.
    let mut bins: Vec<Vec<f32>> = vec![Vec::new(); BODY_MAP_SLICES * BODY_MAP_ANGLES];
    let mut deposit = |iz: usize, lx: f32, ly: f32| {
        let dx = lx - cx[iz];
        let dy = ly;
        let r = dx.hypot(dy);
        if r < 0.015 * bs || r > 0.34 * bs {
            return;
        }
        let theta = dy.atan2(dx);
        let it = (((theta + PI) * (BODY_MAP_ANGLES as f32 / TAU)).floor() as i32).rem_euclid(BODY_MAP_ANGLES as i32) as usize;
        bins[iz * BODY_MAP_ANGLES + it].push(r);
    };
    for (corner, sample) in projected.iter().zip(trunk_samples) {
        let Some(p) = corner else { continue };
        if !sample.primary {
            continue;
        }
        let fz = p.z;
        let iz = (fz.round() as usize).min(BODY_MAP_SLICES - 1);
        deposit(iz, p.x, p.y);
        let frac = fz - iz as f32;
        if frac > 0.22 && iz + 1 < BODY_MAP_SLICES {
            deposit(iz + 1, p.x, p.y);
        } else if frac < -0.22 && iz > 0 {
            deposit(iz - 1, p.x, p.y);
        }
    }

    let mut radii = [[0.0f32; BODY_MAP_ANGLES]; BODY_MAP_SLICES];
    let mut filled = [[false; BODY_MAP_ANGLES]; BODY_MAP_SLICES];
    let mut good_slices = 0usize;
    for iz in 0..BODY_MAP_SLICES {
        let mut count_slice = 0usize;
        let mut has_front = false;
        let mut has_back = false;
        for it in 0..BODY_MAP_ANGLES {
            let cell = &mut bins[iz * BODY_MAP_ANGLES + it];
            if !cell.is_empty() {
                cell.sort_by(f32::total_cmp);
                radii[iz][it] = percentile_sorted(cell, 0.94);
                filled[iz][it] = true;
                count_slice += 1;
                if (10..=21).contains(&it) {
                    has_front = true;
                }
                if !(6..=25).contains(&it) {
                    has_back = true;
                }
            }
        }
        if count_slice >= 8 && has_front && has_back {
            good_slices += 1;
        }
    }
    // Require genuine 360-degree trunk coverage across multiple height slices so partial
    // attachments (e.g. standalone breast addons) cleanly keep the capsule fallback.
    if good_slices < 6 {
        return None;
    }

    // 3a. Angular hole-fill along each slice (smoothly bridges excluded breast footprints,
    //     armpit cutouts, and small sparse bins across up to ~157 degrees).
    let raw_radii = radii;
    let raw_filled = filled;
    for iz in 0..BODY_MAP_SLICES {
        for it in 0..BODY_MAP_ANGLES {
            if raw_filled[iz][it] {
                continue;
            }
            let lo = (1..=14usize).find(|&d| raw_filled[iz][(it + BODY_MAP_ANGLES - d) & (BODY_MAP_ANGLES - 1)]);
            let hi = (1..=14usize).find(|&d| raw_filled[iz][(it + d) & (BODY_MAP_ANGLES - 1)]);
            if let (Some(dl), Some(dh)) = (lo, hi)
                && dl + dh <= 16
            {
                let rl = raw_radii[iz][(it + BODY_MAP_ANGLES - dl) & (BODY_MAP_ANGLES - 1)];
                let rh = raw_radii[iz][(it + dh) & (BODY_MAP_ANGLES - 1)];
                let t = dl as f32 / (dl + dh) as f32;
                radii[iz][it] = rl + (rh - rl) * t;
                filled[iz][it] = true;
            }
        }
    }

    // 3b. Vertical hole-fill across slices (handles alpha-cut body sections or sparse top/bottom rings)
    //     with a slim anatomical baseline only if an entire vertical column is missing.
    let baseline_r = |iz: usize, it: usize| -> f32 {
        let u = iz as f32 / (BODY_MAP_SLICES - 1) as f32;
        let theta = -PI + (it as f32 + 0.5) * (TAU / BODY_MAP_ANGLES as f32);
        let lat = theta.sin().abs();
        if u >= u3 {
            0.048 * bs
        } else if u >= u2 {
            (0.088 + 0.042 * lat) * bs
        } else if u >= u1 {
            (0.082 + 0.032 * lat) * bs
        } else {
            (0.098 + 0.036 * lat) * bs
        }
    };
    let mid_radii = radii;
    let mid_filled = filled;
    for it in 0..BODY_MAP_ANGLES {
        for iz in 0..BODY_MAP_SLICES {
            if mid_filled[iz][it] {
                continue;
            }
            let lo = (0..iz).rev().find(|&k| mid_filled[k][it]);
            let hi = ((iz + 1)..BODY_MAP_SLICES).find(|&k| mid_filled[k][it]);
            radii[iz][it] = match (lo, hi) {
                (Some(a), Some(b)) => {
                    let t = (iz - a) as f32 / (b - a) as f32;
                    mid_radii[a][it] + (mid_radii[b][it] - mid_radii[a][it]) * t
                }
                (Some(a), None) => {
                    let dist = (iz - a) as f32;
                    let blend = (dist / 6.0).clamp(0.0, 1.0);
                    mid_radii[a][it] * (1.0 - blend) + baseline_r(iz, it) * blend
                }
                (None, Some(b)) => {
                    let dist = (b - iz) as f32;
                    let blend = (dist / 6.0).clamp(0.0, 1.0);
                    mid_radii[b][it] * (1.0 - blend) + baseline_r(iz, it) * blend
                }
                (None, None) => baseline_r(iz, it),
            };
        }
    }

    // Prefer the triangle at the actual sample center over nearby vertices.
    // Keep the robust point fit in holes, for system bodies and when a hit
    // is far from its local envelope (e.g. an accessory or an inner layer).
    if !triangles.is_empty() {
        let hits = triangle_radii(&projected, triangles, &cx, bs);
        for (row, traced) in radii.iter_mut().zip(hits) {
            for (r, hit) in row.iter_mut().zip(traced) {
                if hit > 0.0 {
                    let agreement = 1.0 - smoothstep(0.016 * bs, 0.040 * bs, (hit - *r).abs());
                    *r += agreement * (hit - *r);
                }
            }
        }
    }

    // 4. Quantize once for identical CPU and GPU samples. The cubic lookup
    // smooths across neighboring bins as it reconstructs the surface.
    let mut final_radii = [[0.0f32; BODY_MAP_ANGLES]; BODY_MAP_SLICES];
    let mut slice_max_r = [0.0f32; BODY_MAP_SLICES];
    let mut max_r = 0.0f32;
    for iz in 0..BODY_MAP_SLICES {
        let mut smax = 0.0f32;
        for it in 0..BODY_MAP_ANGLES {
            let v = radii[iz][it].clamp(0.022 * bs, 0.32 * bs);
            let q = (v / BODY_MAP_R_STEP).round().clamp(0.0, BODY_MAP_R_MAX_Q as f32) as u32;
            let rq = q as f32 * BODY_MAP_R_STEP;
            final_radii[iz][it] = rq;
            smax = smax.max(rq);
        }
        slice_max_r[iz] = smax;
        max_r = max_r.max(smax + cx[iz].abs());
    }

    // Retain just the packed diagonal section for the inexpensive
    // cached path. No per-frame mesh work for other avatars.
    let collar = if triangles.is_empty() {
        Box::default()
    } else {
        let mut packed = vec![hair_collar::EMPTY; hair_collar::BLOCKS];
        let (x, y) = (neutral_spine.fwd[2], neutral_spine.left[2]);
        let z = x.cross(y);
        let points = trunk_samples.iter().map(|sample| {
            let p = sample.p_skel - neutral_spine.pts[3];
            Vec3::new(x.dot(p), y.dot(p), z.dot(p))
        });
        hair_collar::write(points, triangles, Vec3::ZERO, bs, &mut packed);
        packed.into_boxed_slice()
    };
    Some(Arc::new(BodySurfaceMap {
        collar,
        radii: final_radii,
        centers: std::array::from_fn(|iz| [cx[iz], 0.0]),
        slice_max_r,
        knots: neutral_spine.knots,
        spine_len: neutral_spine.spine_len,
        max_r,
    }))
}

#[derive(Clone, Copy)]
struct ChestSample {
    p: Vec3,
    w_l: f32,
    w_r: f32,
}

/// Fit the anterior chest wall and both breast domes (plus the 360-degree spine-aligned
/// body surface map and measured limb/jaw radii when full body geometry is available).
#[cfg(test)]
pub(super) fn fit_chest_surfaces<'a>(
    hair: &HairRig,
    rig: &Rig,
    neutral: &[Mat4],
    meshes: impl IntoIterator<Item = ChestMeshInput<'a>>,
    system_upper: Option<(&AvatarLibrary, &[u8])>,
) -> ChestFit {
    fit_body_surfaces(hair, rig, neutral, meshes, system_upper, None)
}

/// Fit the exact anterior chest/breast domes, 360-degree spine-aligned body surface map,
/// and measured arm/forearm/jaw radii from neutral-skinned worn meshes and visible system body.
pub(super) fn fit_body_surfaces<'a>(
    hair: &HairRig,
    rig: &Rig,
    neutral: &[Mat4],
    meshes: impl IntoIterator<Item = ChestMeshInput<'a>>,
    system_upper: Option<(&AvatarLibrary, &[u8])>,
    system_lower: Option<(&AvatarLibrary, &[u8])>,
) -> ChestFit {
    let Some(chest) = hair.body_bones[1].and_then(|joint| neutral.get(joint)) else {
        return ChestFit::default();
    };
    let (_, chest_rot, chest_pos) = chest.to_scale_rotation_translation();
    if !(chest_rot.is_finite() && chest_pos.is_finite()) {
        return ChestFit::default();
    }
    let chest_rot = chest_rot.normalize();
    let inv_chest_rot = chest_rot.inverse();
    let to_chest_c = |p_skel: Vec3| inv_chest_rot * (p_skel - chest_pos);

    let neck_z = hair.body_bones[0]
        .and_then(|j| neutral.get(j))
        .map_or(0.251, |m| to_chest_c(m.w_axis.truncate()).z)
        .clamp(0.14, 0.42);
    let torso_z = hair.body_bones[2]
        .and_then(|j| neutral.get(j))
        .map_or(-0.205, |m| to_chest_c(m.w_axis.truncate()).z)
        .clamp(-0.36, -0.10);
    let bs = (neck_z / 0.251).clamp(0.65, 1.65);

    let neutral_spine = LiveSpine::from_neutral(hair, neutral);
    let pec_c = [hair.pec_l, hair.pec_r].map(|opt| {
        opt.and_then(|j| neutral.get(j))
            .map(|m| to_chest_c(m.w_axis.truncate()))
            .filter(|v| v.is_finite())
    });

    let jpos = |opt: Option<usize>| {
        opt.and_then(|j| neutral.get(j))
            .map(|m| m.w_axis.truncate())
            .filter(|v| v.is_finite())
    };
    let arm_segs = [
        jpos(hair.body_bones[6]).zip(jpos(hair.elbow_l)),
        jpos(hair.body_bones[7]).zip(jpos(hair.elbow_r)),
    ];
    let fore_segs = [
        jpos(hair.elbow_l).zip(jpos(hair.wrist_l)),
        jpos(hair.elbow_r).zip(jpos(hair.wrist_r)),
    ];
    let head_frame = neutral.get(hair.head).and_then(|m| {
        let (_, r, p) = m.to_scale_rotation_translation();
        (r.is_finite() && p.is_finite()).then(|| (p, r.normalize().inverse()))
    });

    let mut samples: Vec<ChestSample> = Vec::new();
    let mut trunk_samples: Vec<TrunkSample> = Vec::new();
    let mut trunk_triangles = Vec::new();
    let mut arm_prox: [Vec<f32>; 2] = [Vec::new(), Vec::new()];
    let mut arm_dist: [Vec<f32>; 2] = [Vec::new(), Vec::new()];
    let mut fore_prox: [Vec<f32>; 2] = [Vec::new(), Vec::new()];
    let mut fore_dist: [Vec<f32>; 2] = [Vec::new(), Vec::new()];
    let mut jaw_radii: Vec<f32> = Vec::new();
    let mut bounds_fallback: Vec<(&'a SkinInfo, &'a [JointBounds])> = Vec::new();

    let mut push_chest_sample = |p_skel: Vec3, w_l: f32, w_r: f32| {
        let p = to_chest_c(p_skel);
        if p.is_finite()
            && p.x > 0.005 * bs
            && p.x < 0.44 * bs
            && p.y.abs() < 0.26 * bs
            && p.z > torso_z - 0.03 * bs
            && p.z < neck_z + 0.02 * bs
        {
            samples.push(ChestSample { p, w_l, w_r });
        }
    };

    let seg_perp = |p: Vec3, a: Vec3, b: Vec3| -> Option<(f32, f32)> {
        let ab = b - a;
        let ab2 = ab.length_squared();
        if ab2 <= 1e-6 {
            return None;
        }
        let t = (p - a).dot(ab) / ab2;
        if !(0.08..=0.92).contains(&t) {
            return None;
        }
        Some((t, (p - (a + ab * t)).length()))
    };

    let mut push_limb_sample = |p_skel: Vec3, w_arm: [f32; 2], w_fore: [f32; 2], w_map: f32, w_head: f32| {
        if !p_skel.is_finite() {
            return;
        }
        for side in 0..2usize {
            if w_arm[side] >= 0.55
                && w_map < 0.40
                && let Some((a, b)) = arm_segs[side]
                && let Some((t, d)) = seg_perp(p_skel, a, b)
                && d >= 0.015 * bs
                && d <= 0.105 * bs
            {
                if t < 0.5 {
                    arm_prox[side].push(d);
                } else {
                    arm_dist[side].push(d);
                }
            }
            if w_fore[side] >= 0.55
                && let Some((a, b)) = fore_segs[side]
                && let Some((t, d)) = seg_perp(p_skel, a, b)
                && d >= 0.012 * bs
                && d <= 0.082 * bs
            {
                if t < 0.5 {
                    fore_prox[side].push(d);
                } else {
                    fore_dist[side].push(d);
                }
            }
        }
        if w_head >= 0.65
            && let Some((hp, inv_hr)) = head_frame
        {
            let ph = inv_hr * (p_skel - hp);
            if ph.x > 0.005 * bs && ph.z >= -0.055 * bs && ph.z <= 0.025 * bs {
                let d = (ph - Vec3::new(0.042 * bs, 0.0, -0.012 * bs)).length();
                if d >= 0.025 * bs && d <= 0.090 * bs {
                    jaw_radii.push(d);
                }
            }
        }
    };

    const J_PEC_L: u16 = 1;
    const J_PEC_R: u16 = 2;
    const J_CHEST: u16 = 4;
    const J_MAP: u16 = 8;
    const J_HIP: u16 = 16;
    const J_ARM_L: u16 = 32;
    const J_ARM_R: u16 = 64;
    const J_FORE_L: u16 = 128;
    const J_FORE_R: u16 = 256;
    const J_HEAD: u16 = 512;

    for input in meshes {
        bounds_fallback.push((input.skin, input.bounds));
        if input.sampled.is_none() && input.faces.is_none() {
            continue;
        }
        let skin = input.skin;
        if skin.joint_names.is_empty() || skin.inverse_bind.is_empty() {
            continue;
        }
        let n_joints = skin.joint_names.len().min(skin.inverse_bind.len());
        let mut jflags = vec![0u16; n_joints];
        let mut any_relevant = false;
        for (k, name) in skin.joint_names.iter().take(n_joints).enumerate() {
            let mut f = 0u16;
            if name == "LEFT_PEC" {
                f |= J_PEC_L | J_CHEST;
            } else if name == "RIGHT_PEC" {
                f |= J_PEC_R | J_CHEST;
            }
            if is_trunk_joint_name(name) {
                f |= J_CHEST;
            }
            if is_body_map_trunk_joint(name) {
                f |= J_MAP;
            }
            if is_hip_joint_name(name) {
                f |= J_HIP;
            }
            if let Some(side) = is_upper_arm_joint(name) {
                f |= if side == 0 { J_ARM_L } else { J_ARM_R };
            }
            if let Some(side) = is_forearm_joint(name) {
                f |= if side == 0 { J_FORE_L } else { J_FORE_R };
            }
            if is_head_jaw_joint(name) {
                f |= J_HEAD;
            }
            jflags[k] = f;
            if (f & (J_PEC_L | J_PEC_R | J_CHEST | J_MAP | J_ARM_L | J_ARM_R | J_FORE_L | J_FORE_R)) != 0 {
                any_relevant = true;
            }
        }
        if !any_relevant {
            continue;
        }
        let transforms: Vec<Mat4> = skin
            .joint_names
            .iter()
            .zip(&skin.inverse_bind)
            .map(|(name, &inv)| {
                let (joint, bind) = rig.skin_bind(name, inv);
                neutral.get(joint).copied().unwrap_or(Mat4::IDENTITY) * bind * skin.bind_shape
            })
            .collect();

        let mut sample_vert = |raw_pos: [f32; 3], joints: [u8; 4], weights: [f32; 4], primary: bool| {
            let mut w_sum = 0.0f32;
            let mut w_chest = 0.0f32;
            let mut w_map = 0.0f32;
            let mut w_hip = 0.0f32;
            let mut w_l = 0.0f32;
            let mut w_r = 0.0f32;
            let mut w_arm = [0.0f32; 2];
            let mut w_fore = [0.0f32; 2];
            let mut w_head = 0.0f32;
            for k in 0..4 {
                let w = weights[k];
                let j = joints[k] as usize;
                if w > 0.0 && j < n_joints {
                    w_sum += w;
                    let f = jflags[j];
                    if (f & J_CHEST) != 0 {
                        w_chest += w;
                    }
                    if (f & J_MAP) != 0 {
                        w_map += w;
                    }
                    if (f & J_HIP) != 0 {
                        w_hip += w;
                    }
                    if (f & J_PEC_L) != 0 {
                        w_l += w;
                    }
                    if (f & J_PEC_R) != 0 {
                        w_r += w;
                    }
                    if (f & J_ARM_L) != 0 {
                        w_arm[0] += w;
                    }
                    if (f & J_ARM_R) != 0 {
                        w_arm[1] += w;
                    }
                    if (f & J_FORE_L) != 0 {
                        w_fore[0] += w;
                    }
                    if (f & J_FORE_R) != 0 {
                        w_fore[1] += w;
                    }
                    if (f & J_HEAD) != 0 {
                        w_head += w;
                    }
                }
            }
            if w_sum <= 1e-4 {
                return None;
            }
            let inv_s = 1.0 / w_sum;
            let f_chest = w_chest * inv_s;
            let f_map = w_map * inv_s;
            let f_hip = w_hip * inv_s;
            let f_l = w_l * inv_s;
            let f_r = w_r * inv_s;
            let f_arm = [w_arm[0] * inv_s, w_arm[1] * inv_s];
            let f_fore = [w_fore[0] * inv_s, w_fore[1] * inv_s];
            let f_head = w_head * inv_s;

            let want_chest = f_chest >= 0.35;
            let want_trunk = neutral_spine.is_some()
                && (f_map >= 0.45 || (f_map >= 0.25 && f_map + f_hip >= 0.55) || (f_l + f_r >= 0.35))
                && (f_arm[0] + f_arm[1]) < 0.35
                && (f_fore[0] + f_fore[1]) < 0.20
                && f_head < 0.45;
            let want_limb = f_arm[0] >= 0.55 || f_arm[1] >= 0.55 || f_fore[0] >= 0.55 || f_fore[1] >= 0.55 || f_head >= 0.65;
            if !(want_chest || want_trunk || want_limb) {
                return None;
            }
            let raw = Vec3::from_array(raw_pos);
            let mut p_skel = Vec3::ZERO;
            for k in 0..4 {
                let w = weights[k];
                let j = joints[k] as usize;
                if w > 0.0 && j < n_joints {
                    p_skel += transforms[j].transform_point3(raw) * (w * inv_s);
                }
            }
            if primary && want_chest {
                push_chest_sample(p_skel, f_l, f_r);
            }
            if primary && want_limb {
                push_limb_sample(p_skel, f_arm, f_fore, f_map, f_head);
            }
            if want_trunk && p_skel.is_finite() {
                let index = trunk_samples.len();
                trunk_samples.push(TrunkSample {
                    primary,
                    p_skel,
                    w_l: f_l,
                    w_r: f_r,
                });
                Some(index)
            } else {
                None
            }
        };

        let prepared;
        let sampled = if let Some(sampled) = input.sampled {
            sampled
        } else {
            prepared = SampledChestMesh::from_faces(input.faces.unwrap_or_default());
            &prepared
        };
        for (fi, face) in sampled.faces.iter().enumerate() {
            if !face_shown(input.hidden_faces, fi) || face.verts.is_empty() {
                continue;
            }
            let budget = FIT_TRIANGLES - trunk_triangles.len();
            if face.triangles.is_empty() || budget == 0 {
                for v in &face.verts[..face.samples] {
                    sample_vert(v.pos, v.joints, v.weights, true);
                }
                continue;
            }
            let remap: Vec<_> = face
                .verts
                .iter()
                .enumerate()
                .map(|(i, v)| sample_vert(v.pos, v.joints, v.weights, i < face.samples))
                .collect();
            // Never bridge across an excluded arm, hidden face or head.
            let valid = face.triangles.iter().filter_map(|&triangle| {
                let [a, b, c] = triangle.map(|vi| remap[vi as usize]);
                Some([a?, b?, c?])
            });
            trunk_triangles.extend(valid.take(budget));
        }
    }

    // If the classic system upper or lower body is visible, include its exact morphed surface too!
    for (sys_opt, part_name) in [(system_upper, "upper"), (system_lower, "lower")] {
        if let Some((lib, values)) = sys_opt
            && let Some(part) = lib.parts.iter().find(|p| p.name == part_name)
        {
            let weights = lib.shape_params.effective_weights(values);
            let morph_w = super::morph::part_weights(part, &weights).map_or_else(|| vec![0.0; part.morphs.len()], |(w, _)| w);
            let (geom, ..) = super::morph::morphed(part, &morph_w);
            if let Some(skin) = geom.skin.as_ref() {
                let transforms: Vec<Mat4> = neutral
                    .iter()
                    .zip(&lib.rig.default_world_inv)
                    .map(|(world, inv)| *world * *inv)
                    .collect();
                let stride = (geom.vertices.len() / BODY_FACE_SAMPLE_CAP).max(1);
                for (v, s) in geom.vertices.iter().zip(skin).step_by(stride) {
                    let sum: u32 = s.weights.iter().map(|&w| u32::from(w)).sum();
                    if sum == 0 {
                        continue;
                    }
                    let raw = Vec3::from_array(v.pos);
                    let mut p_skel = Vec3::ZERO;
                    let mut w_l = 0.0f32;
                    let mut w_r = 0.0f32;
                    let mut w_chest = 0.0f32;
                    let mut w_map = 0.0f32;
                    let mut w_hip = 0.0f32;
                    let mut w_arm = [0.0f32; 2];
                    let mut w_fore = [0.0f32; 2];
                    let mut w_head = 0.0f32;
                    for (&j, &w) in s.joints.iter().zip(&s.weights) {
                        if w == 0 {
                            continue;
                        }
                        let wf = f32::from(w) / sum as f32;
                        let ji = j as usize;
                        if Some(ji) == hair.pec_l {
                            w_l += wf;
                            w_chest += wf;
                        } else if Some(ji) == hair.pec_r {
                            w_r += wf;
                            w_chest += wf;
                        }
                        if let Some(name) = rig.canonical_names.get(ji) {
                            if is_trunk_joint_name(name) {
                                w_chest += wf;
                            }
                            if is_body_map_trunk_joint(name) {
                                w_map += wf;
                            }
                            if is_hip_joint_name(name) {
                                w_hip += wf;
                            }
                            if let Some(side) = is_upper_arm_joint(name) {
                                w_arm[side] += wf;
                            }
                            if let Some(side) = is_forearm_joint(name) {
                                w_fore[side] += wf;
                            }
                            if is_head_jaw_joint(name) {
                                w_head += wf;
                            }
                        }
                        p_skel += transforms.get(ji).copied().unwrap_or(Mat4::IDENTITY).transform_point3(raw) * wf;
                    }
                    if w_chest >= 0.35 {
                        push_chest_sample(p_skel, w_l, w_r);
                    }
                    let want_trunk = neutral_spine.is_some()
                        && (w_map >= 0.45 || (w_map >= 0.25 && w_map + w_hip >= 0.55) || (w_l + w_r >= 0.35))
                        && (w_arm[0] + w_arm[1]) < 0.35
                        && (w_fore[0] + w_fore[1]) < 0.20
                        && w_head < 0.45;
                    if want_trunk && p_skel.is_finite() {
                        trunk_samples.push(TrunkSample {
                            primary: true,
                            p_skel,
                            w_l,
                            w_r,
                        });
                    }
                    if w_arm[0] >= 0.55 || w_arm[1] >= 0.55 || w_fore[0] >= 0.55 || w_fore[1] >= 0.55 || w_head >= 0.65 {
                        push_limb_sample(p_skel, w_arm, w_fore, w_map, w_head);
                    }
                }
            }
        }
    }

    // Finalize exact measured limb & jaw radii (88th percentile hugs the true outer arm/forearm
    // silhouette tightly without sleeve/bracelet outlier inflation).
    let mut limbs = LimbFit::default();
    for side in 0..2usize {
        if arm_prox[side].len() >= 6 && arm_dist[side].len() >= 6 {
            arm_prox[side].sort_by(f32::total_cmp);
            arm_dist[side].sort_by(f32::total_cmp);
            let rp = (percentile_sorted(&arm_prox[side], 0.88) + 0.002).clamp(0.028 * bs, 0.085 * bs);
            let rd = (percentile_sorted(&arm_dist[side], 0.88) + 0.002).clamp(0.024 * bs, 0.072 * bs);
            limbs.upper_arm[side] = Some((rp, rd));
        }
        if fore_prox[side].len() >= 6 && fore_dist[side].len() >= 6 {
            fore_prox[side].sort_by(f32::total_cmp);
            fore_dist[side].sort_by(f32::total_cmp);
            let rp = (percentile_sorted(&fore_prox[side], 0.88) + 0.002).clamp(0.022 * bs, 0.068 * bs);
            let rd = (percentile_sorted(&fore_dist[side], 0.88) + 0.002).clamp(0.020 * bs, 0.056 * bs);
            limbs.forearm[side] = Some((rp, rd));
        }
    }
    if jaw_radii.len() >= 8 {
        jaw_radii.sort_by(f32::total_cmp);
        limbs.jaw_radius = Some(percentile_sorted(&jaw_radii, 0.85).clamp(0.042 * bs, 0.072 * bs));
    }

    if samples.len() < 12 {
        let pecs = fit_pecs(hair, rig, neutral, bounds_fallback);
        let body_map = neutral_spine
            .and_then(|sp| bake_body_surface_map(sp, &trunk_samples, &trunk_triangles, [pecs[0].is_some(), pecs[1].is_some()], bs));
        return ChestFit {
            wall: None,
            pecs,
            body_map,
            limbs,
        };
    }

    // 1. Fit the anterior chest wall (sternum, upper chest/collarbone, ribcage, underbust).
    let wall_cx = 0.012 * bs;
    let wall_cz = (0.5 * (torso_z * 0.62 + neck_z * 0.88)).clamp(-0.04 * bs, 0.12 * bs);
    let wall_rz = ((neck_z - torso_z * 0.72) * 0.52).clamp(0.155 * bs, 0.275 * bs);
    let pec_ref_z = pec_c[0].or(pec_c[1]).map_or(0.042 * bs, |v| v.z);

    let mut wall_ys: Vec<f32> = Vec::new();
    let mut wall_xs: Vec<f32> = Vec::new();
    for s in &samples {
        if s.w_l < 0.22 && s.w_r < 0.22 {
            wall_ys.push(s.p.y.abs());
        }
        // Strictly exclude pec-weighted breast vertices (including inner cleavage!) so breasts
        // NEVER inflate the anterior chest wall and lift hair high above the upper chest!
        let is_wall_zone = (s.w_l < 0.20 && s.w_r < 0.20)
            || (s.w_l < 0.32
                && s.w_r < 0.32
                && (s.p.y.abs() <= 0.016 * bs || s.p.z >= pec_ref_z + 0.095 * bs || s.p.z <= pec_ref_z - 0.120 * bs));
        if is_wall_zone && s.p.z >= wall_cz - wall_rz * 0.92 && s.p.z <= wall_cz + wall_rz * 0.92 {
            wall_xs.push(s.p.x);
        }
    }
    wall_ys.sort_by(f32::total_cmp);
    wall_xs.sort_by(f32::total_cmp);

    let mut wall_ry = if wall_ys.len() >= 6 {
        (percentile_sorted(&wall_ys, 0.96) + 0.004 * bs).clamp(0.138 * bs, 0.215 * bs)
    } else {
        0.155 * bs
    };
    let mut wall_rx = if wall_xs.len() >= 6 {
        (percentile_sorted(&wall_xs, 0.94) - wall_cx).clamp(0.080 * bs, 0.158 * bs)
    } else {
        0.100 * bs
    };

    // Gently ensure the anterior chest wall encloses sternum / collarbone / ribcage samples
    // using a 95th-percentile check so a single collar/garment outlier never bloats upper chest clearance.
    let mut wall_need_rx: Vec<f32> = Vec::new();
    for s in &samples {
        let is_wall_zone =
            (s.w_l < 0.18 && s.w_r < 0.18 && s.p.y.abs() < wall_ry * 0.90) || (s.w_l < 0.30 && s.w_r < 0.30 && s.p.y.abs() <= 0.016 * bs);
        if !is_wall_zone {
            continue;
        }
        let yn = s.p.y / wall_ry;
        let zn = (s.p.z - wall_cz) / wall_rz;
        let r2 = yn * yn + zn * zn;
        if r2 < 0.85 {
            let h = (1.0 - r2).sqrt().max(0.42);
            let need = ((s.p.x - wall_cx) / h).min(0.165 * bs);
            if need > wall_rx && (s.p.x - wall_cx) <= 0.160 * bs {
                wall_need_rx.push(need);
            }
        }
    }
    if wall_need_rx.len() >= 3 {
        wall_need_rx.sort_by(f32::total_cmp);
        wall_rx = wall_rx.max(percentile_sorted(&wall_need_rx, 0.95).min(wall_rx + 0.008 * bs));
    }
    wall_ry = wall_ry.clamp(0.132 * bs, 0.210 * bs);
    let wall_fit = WallFit {
        offset: Vec3::new(wall_cx, 0.0, wall_cz),
        radii: Vec3::new(wall_rx, wall_ry, wall_rz),
    };
    let wall_surface_x = |y: f32, z: f32| -> f32 {
        let yn = y / wall_ry;
        let zn = (z - wall_cz) / wall_rz;
        let r2 = yn * yn + zn * zn;
        if r2 >= 1.0 {
            wall_cx
        } else {
            wall_cx + wall_rx * (1.0 - r2).sqrt()
        }
    };

    // 2. Fit each breast lobe independently from its exact skinned surface points.
    let mut pecs: [Option<PecFit>; 2] = [None; 2];
    for side in 0..2usize {
        let sign_y = if side == 0 { 1.0f32 } else { -1.0f32 };
        let Some(ref_pec) = pec_c[side] else { continue };

        let mut lobe: Vec<(Vec3, f32)> = Vec::new();
        for s in &samples {
            if s.p.y * sign_y <= 0.004 * bs {
                continue;
            }
            if (s.p.y - ref_pec.y).abs() > 0.17 * bs || s.p.z < ref_pec.z - 0.19 * bs || s.p.z > ref_pec.z + 0.13 * bs {
                continue;
            }
            let w_pec = if side == 0 { s.w_l } else { s.w_r };
            let wx = wall_surface_x(s.p.y, s.p.z);
            let protrude = s.p.x - wx;
            // Require genuine protrusion past the chest wall (or strong standalone pec weight)
            // so flat upper-chest weight bleed near the collarbones NEVER balloons the breast dome upward!
            if protrude > 0.008 * bs || (w_pec >= 0.45 && protrude > 0.002 * bs) {
                lobe.push((s.p, protrude.max(0.0)));
            }
        }
        if lobe.len() < 4 {
            continue;
        }

        let mut xs: Vec<f32> = lobe.iter().map(|(p, _)| p.x).collect();
        xs.sort_by(f32::total_cmp);
        let x_peak = percentile_sorted(&xs, 0.985);
        // Reject a flat/absent breast lobe where nothing protrudes past the chest wall.
        if x_peak < wall_surface_x(ref_pec.y, ref_pec.z) + 0.006 * bs {
            continue;
        }

        let mut cy_num = 0.0f32;
        let mut cz_num = 0.0f32;
        let mut w_tot = 0.0f32;
        let x_cut = (x_peak - 0.085 * bs).max(wall_cx + 0.02 * bs);
        for &(p, prot) in &lobe {
            if p.x < x_cut || p.x > x_peak + 0.012 * bs {
                continue;
            }
            let w = (prot + 0.006 * bs).powi(2);
            cy_num += p.y * w;
            cz_num += p.z * w;
            w_tot += w;
        }
        let mut cy = if w_tot > 1e-6 {
            (cy_num / w_tot).clamp(sign_y.min(0.0) * 0.20 * bs, sign_y.max(0.0) * 0.20 * bs)
        } else {
            ref_pec.y
        };
        cy = if side == 0 {
            cy.clamp(0.042 * bs, 0.175 * bs)
        } else {
            cy.clamp(-0.175 * bs, -0.042 * bs)
        };
        let mut cz = if w_tot > 1e-6 {
            (cz_num / w_tot).clamp(ref_pec.z - 0.14 * bs, ref_pec.z + 0.08 * bs)
        } else {
            ref_pec.z
        };

        // Anchor the breast dome base snugly into the anterior chest wall so there is
        // ZERO step cliff where the breast meets the sternum/ribcage, without extra air gap!
        let wall_behind = wall_surface_x(cy, cz);
        let cx = (wall_behind - 0.004 * bs).clamp(wall_cx, x_peak - 0.032 * bs);
        let mut rx = (x_peak - cx).clamp(0.034 * bs, 0.24 * bs);

        // Measure horizontal & vertical bounds strictly on genuinely protruding breast points
        // so upper-chest slope and underbust fit tightly (never floating high above teardrop breasts!).
        let x_meas = (wall_behind + 0.010 * bs).min(cx + 0.22 * rx);
        let mut y_vals: Vec<f32> = Vec::new();
        let mut z_vals: Vec<f32> = Vec::new();
        for &(p, prot) in &lobe {
            if p.x > x_meas && p.x <= x_peak + 0.010 * bs && prot > 0.008 * bs {
                y_vals.push(p.y);
                z_vals.push(p.z);
            }
        }
        if y_vals.len() < 4 {
            y_vals.clear();
            z_vals.clear();
            for &(p, _) in &lobe {
                if p.x > cx + 0.006 * bs && p.x <= x_peak + 0.010 * bs {
                    y_vals.push(p.y);
                    z_vals.push(p.z);
                }
            }
        }
        y_vals.sort_by(f32::total_cmp);
        z_vals.sort_by(f32::total_cmp);

        let f_cut = ((x_meas - cx) / rx).clamp(0.0, 0.50);
        let cut_corr = (1.0 - f_cut * f_cut).sqrt().max(0.86);
        let z_top_cap = if z_vals.len() >= 4 {
            let z_lo = percentile_sorted(&z_vals, 0.015);
            let z_hi = percentile_sorted(&z_vals, 0.985);
            cz = (0.5 * (z_lo + z_hi)).clamp(ref_pec.z - 0.14 * bs, ref_pec.z + 0.08 * bs);
            z_hi + 0.005 * bs
        } else {
            cz + 0.072 * bs
        };
        if y_vals.len() >= 4 {
            let y_lo = percentile_sorted(&y_vals, 0.015);
            let y_hi = percentile_sorted(&y_vals, 0.985);
            let mid_y = 0.5 * (y_lo + y_hi);
            cy = if side == 0 {
                mid_y.clamp(0.042 * bs, 0.175 * bs)
            } else {
                mid_y.clamp(-0.175 * bs, -0.042 * bs)
            };
        }

        // Keep inner breast radius shy of crossing into the opposite breast so the cleavage valley stays crisp!
        let max_ry_cleavage = (cy.abs() + 0.012 * bs).clamp(0.052 * bs, 0.155 * bs);
        let mut ry = if y_vals.len() >= 4 {
            let span_y = 0.5 * (percentile_sorted(&y_vals, 0.985) - percentile_sorted(&y_vals, 0.015));
            (span_y / cut_corr).clamp(0.044 * bs, max_ry_cleavage)
        } else {
            (0.064 * bs).min(max_ry_cleavage)
        };
        let mut rz = if z_vals.len() >= 4 {
            let span_z = 0.5 * (percentile_sorted(&z_vals, 0.985) - percentile_sorted(&z_vals, 0.015));
            (span_z / cut_corr).clamp(0.044 * bs, 0.140 * bs)
        } else {
            0.066 * bs
        };

        // 94th-percentile dome-enclosure pass: recovers true ellipsoid width (`ry`) and lower
        // fullness from the disk cross-section while strictly capping `cz + rz <= z_top_cap` so
        // hair NEVER floats above the upper breast slope and `rx` stays tight to `x_peak`!
        let mut y_scales: Vec<f32> = Vec::new();
        let mut z_scales: Vec<f32> = Vec::new();
        let mut x_needs: Vec<f32> = Vec::new();
        for &(p, prot) in &lobe {
            let dx = p.x - cx;
            if dx <= 0.012 * bs || p.x > x_peak + 0.008 * bs || prot <= 0.008 * bs {
                continue;
            }
            let qx = (dx / rx).clamp(0.0, 0.965);
            let avail = (1.0 - qx * qx).sqrt().max(0.28);
            let qy = (p.y - cy).abs() / ry;
            let qz = (p.z - cz).abs() / rz;
            let r_ell = (qy * qy + qz * qz).sqrt();
            if r_ell > avail {
                let s = (r_ell / avail).min(1.30);
                if qy >= qz * 0.65 {
                    y_scales.push(s);
                }
                if qz >= qy * 0.65 {
                    z_scales.push(s);
                }
                if r_ell < 0.70 {
                    let h = (1.0 - r_ell * r_ell).sqrt().max(0.50);
                    x_needs.push((dx / h).min(rx + 0.004 * bs));
                }
            }
        }
        if y_scales.len() >= 2 {
            y_scales.sort_by(f32::total_cmp);
            ry = (ry * percentile_sorted(&y_scales, 0.96).min(1.34)).clamp(0.044 * bs, max_ry_cleavage);
        }
        if z_scales.len() >= 2 {
            z_scales.sort_by(f32::total_cmp);
            let new_rz = (rz * percentile_sorted(&z_scales, 0.94).min(1.20)).clamp(0.044 * bs, 0.140 * bs);
            // Never push the top of the breast dome above the actual upper breast slope!
            let over_top = (cz + new_rz - z_top_cap).max(0.0);
            cz -= over_top * 0.5;
            rz = (new_rz - over_top * 0.5).clamp(0.044 * bs, 0.140 * bs);
        }
        if x_needs.len() >= 2 {
            x_needs.sort_by(f32::total_cmp);
            rx = rx.max(percentile_sorted(&x_needs, 0.92).min(rx + 0.004 * bs));
        }
        rx = rx.clamp(0.034 * bs, 0.24 * bs);

        pecs[side] = Some(PecFit {
            offset: Vec3::new(cx, cy, cz) - ref_pec,
            radii: Vec3::new(rx, ry, rz),
        });
    }

    // Fill any missing side (e.g. asymmetric/single-mesh test) from JointBounds fallback if available.
    if pecs[0].is_none() || pecs[1].is_none() {
        let fb = fit_pecs(hair, rig, neutral, bounds_fallback);
        for side in 0..2 {
            if pecs[side].is_none() {
                pecs[side] = fb[side];
            }
        }
    }

    let body_map = neutral_spine
        .and_then(|sp| bake_body_surface_map(sp, &trunk_samples, &trunk_triangles, [pecs[0].is_some(), pecs[1].is_some()], bs));

    ChestFit {
        wall: Some(wall_fit),
        pecs,
        body_map,
        limbs,
    }
}

/// Measure each pec independently in chest-aligned metres from `JointBounds`.
/// Used when mesh LOD vertex bytes are unavailable (e.g. headless fixtures or while streaming).
pub(super) fn fit_pecs<'a>(
    hair: &HairRig,
    rig: &Rig,
    neutral: &[Mat4],
    meshes: impl IntoIterator<Item = (&'a SkinInfo, &'a [JointBounds])>,
) -> [Option<PecFit>; 2] {
    let Some(chest) = hair.body_bones[1].and_then(|joint| neutral.get(joint)) else {
        return [None; 2];
    };
    let (_, chest_rot, _) = chest.to_scale_rotation_translation();
    if !chest_rot.is_finite() {
        return [None; 2];
    }
    let chest_rot = chest_rot.normalize();
    let mut result: [Option<PecFit>; 2] = [None; 2];
    for (skin, bounds) in meshes {
        let has_trunk = bounds.iter().any(|bound| {
            skin.joint_names
                .get(bound.joint as usize)
                .is_some_and(|name| is_trunk_joint_name(name))
        });
        if !has_trunk {
            continue;
        }
        let pecs = ["LEFT_PEC", "RIGHT_PEC"].map(|name| {
            bounds
                .iter()
                .find(|bound| skin.joint_names.get(bound.joint as usize).is_some_and(|joint| joint == name))
        });
        let [Some(left), Some(right)] = pecs else { continue };
        for (side, bound) in [left, right].into_iter().enumerate() {
            let i = bound.joint as usize;
            let Some(&bind) = skin.inverse_bind.get(i) else { continue };
            let (joint, bind) = rig.skin_bind(&skin.joint_names[i], bind);
            let Some(pec) = neutral.get(joint) else { continue };
            let to_pec = Mat4::from_quat(chest_rot.inverse()) * Mat4::from_translation(-pec.w_axis.truncate()) * *pec * bind;
            let extent = bound.max - bound.min;
            let center = to_pec.transform_point3((bound.max + bound.min) * 0.5);
            let radii = 0.5
                * (to_pec.x_axis.truncate().abs() * extent.x
                    + to_pec.y_axis.truncate().abs() * extent.y
                    + to_pec.z_axis.truncate().abs() * extent.z);
            let front = center.x + radii.x;
            // A stray influence from a sleeve or decorative mesh must not
            // turn the whole garment into a breast collision surface.
            if !center.is_finite()
                || !radii.is_finite()
                || radii.cmplt(Vec3::new(0.012, 0.024, 0.026)).any()
                || radii.cmpgt(Vec3::new(0.220, 0.175, 0.195)).any()
                || center.y.abs() > 0.090
                || center.z.abs() > 0.14
                || !(-0.02..=0.34).contains(&front)
            {
                continue;
            }
            // Outer fitted layers provide contact if they reach further than
            // the skin. Selection is independent of attachment order.
            if result[side].is_none_or(|fit| front > fit.offset.x + fit.radii.x) {
                result[side] = Some(PecFit { offset: center, radii });
            }
        }
    }
    result
}

#[derive(Clone, Copy, Debug)]
pub(super) struct ChestSurface {
    pub center: [Vec3; 3],
    pub radii: [Vec3; 3],
    pub origin: Vec3,
    pub rotation: Quat,
}

impl ChestSurface {
    /// Detect whether a hair vertex/link belongs on the front side of the chest/breasts
    /// rather than hanging down the back of the torso.
    ///
    /// Front-anchored locks (`front_rest > 0.012`, from neutral rest or `head_front`) retain
    /// deep front recovery across head turns and downward nods, while back hair (`front_anchor == 0`)
    /// is STRICTLY excluded anywhere behind or inside the chest (`depth <= +0.105 m`) so back hair
    /// can NEVER be grabbed inside the torso and warped forward through the body!
    pub fn side_with_rest(self, point: Vec3, before: Vec3, rest: Vec3, head_front: f32) -> f32 {
        let forward = self.rotation * Vec3::X;
        let depth = (point - self.origin).dot(forward).max((before - self.origin).dot(forward));
        let rest_depth = (rest - self.origin).dot(forward);
        let front_rest = rest_depth.max(-0.06 + 0.115 * head_front.clamp(0.0, 1.0));
        let front_anchor = smoothstep(0.012, 0.053, front_rest);
        let recovery = 0.085 * smoothstep(0.020, 0.095, front_rest);
        let front_gate = front_anchor * smoothstep(-0.075, -0.025, depth + recovery);
        let stray_front = smoothstep(0.105, 0.155, depth);
        front_gate.max(stray_front)
    }

    #[cfg(test)]
    pub fn side(self, point: Vec3, rest: Vec3) -> f32 {
        self.side_with_rest(point, point, rest, 0.0)
    }

    /// Front-lock guard evaluated before torso capsules so a front lock swung slightly
    /// behind the spine centerline during a downward head nod is guided forward over the
    /// chest instead of ejected backward out the spine, while back hair strictly gets `0.0`.
    #[cfg(test)]
    pub fn front_lock(self, before: Vec3, rest: Vec3, head_front: f32) -> f32 {
        let forward = self.rotation * Vec3::X;
        let depth = (before - self.origin).dot(forward);
        let rest_depth = (rest - self.origin).dot(forward);
        let front_rest = rest_depth.max(-0.05 + 0.105 * head_front.clamp(0.0, 1.0));
        let front_anchor = smoothstep(0.012, 0.053, front_rest);
        let recovery = 0.080 * smoothstep(0.025, 0.095, front_rest);
        front_anchor * smoothstep(-0.065, -0.015, depth + recovery)
    }

    /// Cliff-free, hole-free smooth-union anterior chest + breast contour push with
    /// coherent lateral glide into the cleavage valley or around each breast's outer curve.
    pub(super) fn contact_push(self, point: Vec3, side: f32, weight: f32, contact: BodyContact) -> Vec3 {
        if side <= 1e-4 || weight <= 1e-4 {
            return Vec3::ZERO;
        }
        let forward = self.rotation * Vec3::X;
        let left = self.rotation * Vec3::Y;
        let up = self.rotation * Vec3::Z;
        let mut best = 0.0_f32;
        let mut tangent = Vec3::ZERO;
        let mut tangent_weight = 0.0;
        // A front lock that crosses the spine must clear the whole chest,
        // not just one dome. Limit recovery at a common rear plane so all
        // three patches share the same signed distance to the strand.
        let behind = (-(point - self.origin).dot(forward) - self.radii[0].x.max(0.10)).max(0.0);
        for (center, radii) in self.center.into_iter().zip(self.radii) {
            if radii.min_element() <= 1e-4 {
                continue;
            }
            let delta = point - center;
            let dx = delta.dot(forward);
            let y = delta.dot(left) / radii.y;
            let z = delta.dot(up) / radii.z;
            // Bound the physical slope, including *outside* the silhouette.
            // The tangent of rx*sqrt(1-t*t) at slope -k is
            // hypot(rx,k) - k*t. It stays outside the ellipse, so a strip
            // can bridge the rim without a steep drop or a hole at its edge.
            let t = y.hypot(z);
            let k = 1.25 * radii.y.min(radii.z);
            let span = radii.x.hypot(k);
            let height = if t * span > k {
                span - k * t
            } else {
                radii.x * (1.0 - t * t).max(0.0).sqrt()
            };
            let hit = soft_ramp(height + contact.margin - dx - behind, 0.006);
            best = soft_max0(best, hit, 0.007);
            let z_glide = if contact.follow_slope { z.min(0.0) * 0.45 } else { 0.0 };
            let slope = (left * y + up * z_glide) / (height / radii.x).max(0.55);
            let w = hit * hit;
            tangent += slope.clamp_length_max(1.0) * w;
            tangent_weight += w;
        }
        if best <= 1e-5 {
            return Vec3::ZERO;
        }
        // The guide carries lateral motion. Per-vertex glide is deliberately
        // small to avoid splitting a wide ribbon across the center valley.
        let lateral = if contact.follow_slope {
            (0.24 * best).min(0.012)
        } else {
            (0.075 * best).min(0.0025)
        };
        let glide = tangent * (lateral / tangent_weight.max(1e-7));
        (forward * best.min(0.28) + glide) * (side * weight)
    }

    #[cfg(test)]
    pub fn push(self, point: Vec3, side: f32, weight: f32) -> Vec3 {
        self.contact_push(point, side, weight, BodyContact::CARD)
    }

    #[cfg(test)]
    pub fn from_palette(centers: [[f32; 4]; 4], radii: [[f32; 4]; 4], forward: Vec3) -> Option<Self> {
        use glam::{Mat3, Vec4};

        if centers[3][3] <= 0.5 {
            return None;
        }
        let left = Vec4::from_array(centers[3]).truncate();
        let rotation = Quat::from_mat3(&Mat3::from_cols(forward, left, forward.cross(left)));
        Some(Self {
            center: [0, 1, 2].map(|i| Vec4::from_array(centers[i]).truncate()),
            radii: [0, 1, 2].map(|i| Vec4::from_array(radii[i]).truncate()),
            origin: Vec4::from_array(radii[3]).truncate(),
            rotation,
        })
    }

    pub fn palette(self) -> [[[f32; 4]; 4]; 2] {
        [
            [
                self.center[0].extend(self.radii[0].x).to_array(),
                self.center[1].extend(self.radii[1].x).to_array(),
                self.center[2].extend(self.radii[2].x).to_array(),
                (self.rotation * Vec3::Y).extend(1.0).to_array(),
            ],
            [
                self.radii[0].extend(0.0).to_array(),
                self.radii[1].extend(0.0).to_array(),
                self.radii[2].extend(0.0).to_array(),
                self.origin.extend(0.0).to_array(),
            ],
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::avatar::AvatarLibrary;

    fn fixture() -> ChestSurface {
        ChestSurface {
            center: [Vec3::ZERO, Vec3::new(0.09, 0.09, -0.035), Vec3::new(0.09, -0.09, -0.035)],
            radii: [
                Vec3::new(0.1, 0.16, 0.2),
                Vec3::new(0.085, 0.07, 0.075),
                Vec3::new(0.085, 0.07, 0.075),
            ],
            origin: Vec3::ZERO,
            rotation: Quat::IDENTITY,
        }
    }

    fn ring_indices(rows: u16, sides: u16) -> Vec<u16> {
        let mut indices = Vec::new();
        for row in 0..rows - 1 {
            for side in 0..sides {
                let a = row * sides + side;
                let b = row * sides + (side + 1) % sides;
                indices.extend([a, b, a + sides, b, b + sides, a + sides]);
            }
        }
        indices
    }

    #[test]
    fn hair_body_fallback_needs_weights_across_the_body_not_a_full_bind_table() {
        let skin = SkinInfo {
            joint_names: ["mPelvis", "mChest", "mElbowLeft", "mElbowRight", "mKneeLeft", "mKneeRight", "mNeck"]
                .map(String::from)
                .to_vec(),
            ..Default::default()
        };
        let bounds: Vec<_> = (0..7)
            .map(|joint| JointBounds {
                joint,
                min: Vec3::ZERO,
                max: Vec3::ONE,
            })
            .collect();
        let mut weights = BodyWeights::default();
        weights.include(&skin, &bounds[..4]);
        assert!(weights.score().is_none());
        weights.include(&skin, &bounds[4..]);
        assert_eq!(weights.score(), Some(7));
        let complete = weights.0;
        assert_eq!(unique_body([(9, BodyWeights(complete)), (3, weights)]), None);
        assert_eq!(unique_body([(3, BodyWeights(complete)), (9, BodyWeights(complete))]), None);
        assert_eq!(
            unique_body([(2, BodyWeights(63)), (9, BodyWeights(63)), (3, BodyWeights(complete))]),
            Some(3)
        );
    }

    #[test]
    fn hair_body_map_measures_triangle_interiors_on_both_sides_of_the_back_seam() {
        // An octagon has a 7.6 mm difference between the midpoint of a
        // flat face and a vertex. Binning just the vertices rounds it out.
        let spine = LiveSpine {
            pts: std::array::from_fn(|i| Vec3::Z * (i as f32 * 0.20)),
            fwd: [Vec3::X; 4],
            left: [Vec3::Y; 4],
            knots: [0.25, 0.5, 0.75],
            spine_len: 0.80,
            max_r: 0.10,
        };
        let mut samples = Vec::new();
        for i in 0..32 {
            for j in 0..8 {
                let angle = (j as f32 + 0.5) * TAU / 8.0;
                samples.push(TrunkSample {
                    p_skel: (Vec2::from_angle(angle) * 0.10).extend(i as f32 * 0.8 / 31.0),
                    primary: true,
                    w_l: 0.0,
                    w_r: 0.0,
                });
            }
        }
        let triangles: Vec<_> = ring_indices(32, 8).as_chunks::<3>().0.iter().map(|t| t.map(usize::from)).collect();
        let fit = |tris: &[[usize; 3]]| bake_body_surface_map(spine, &samples, tris, [false; 2], 1.0).unwrap();
        let points = fit(&[]);
        let mesh = fit(&triangles);
        let expected = 0.10 * (PI / 8.0).cos() / (PI / BODY_MAP_ANGLES as f32).cos();
        for row in 5..24 {
            for bin in [0, 15, 16, 31] {
                assert!((mesh.radii[row][bin] - expected).abs() <= BODY_MAP_R_STEP, "row {row}, bin {bin}");
                assert!(points.radii[row][bin] > expected + 0.006);
            }
        }
    }

    #[test]
    fn local_cage_reduces_a_rigged_panel_and_keeps_original_seams_and_influences() {
        // Rotating the influence slots must not introduce an artificial seam.
        const N: usize = 64;
        let mut face = MeshFace {
            positions: vec![],
            normals: vec![],
            uvs: vec![],
            joints: vec![],
            weights: vec![],
            indices: ring_indices(N as u16, N as u16),
            normalized_scale: None,
        };
        let mut original = std::collections::HashMap::new();
        for z in 0..N {
            let t = z as f32 / (N - 1) as f32;
            for i in 0..N {
                let p = (0.1 * Vec2::from_angle(i as f32 * TAU / N as f32)).extend(0.28 * t).to_array();
                let (j, w) = if (i + z) % 2 == 0 {
                    ([0, 1, 0, 0], [1.0 - t, t, 0.0, 0.0])
                } else {
                    ([1, 0, 0, 0], [t, 1.0 - t, 0.0, 0.0])
                };
                original.insert(p.map(f32::to_bits), (j, w, z));
                face.positions.push(p);
                face.joints.push(j);
                face.weights.push(w);
            }
        }
        assert!(SampledChestMesh::decoded(std::slice::from_ref(&face), false).detail.is_empty());
        let local = SampledChestMesh::decoded(std::slice::from_ref(&face), true);
        let reduced = &local.detail[0];
        assert!(!reduced.triangles.is_empty() && reduced.triangles.len() < face.indices.len() / 6);
        assert!(reduced.triangles.iter().flatten().all(|&i| (i as usize) < reduced.verts.len()));
        let mut borders = [0; 2];
        for v in &reduced.verts {
            let (j, w, z) = original.remove(&v.pos.map(f32::to_bits)).unwrap();
            assert_eq!(v.joints, j);
            assert_eq!(v.weights, w);
            if z == 0 {
                borders[0] += 1;
            }
            if z == N - 1 {
                borders[1] += 1;
            }
        }
        assert_eq!(borders, [N, N]);
        assert!(SampledChestFace::cage(&face, 4).triangles.is_empty());
        face.indices[1] = u16::MAX;
        assert!(SampledChestFace::cage(&face, 8192).triangles.is_empty());
    }

    #[test]
    fn hair_body_map_dense_faces_keep_bounded_connectivity_and_reject_bad_indices() {
        let positions: Vec<_> = (0..80)
            .flat_map(|row| (0..96).map(move |i| (Vec2::from_angle(i as f32 * TAU / 96.0) * 0.1).extend(row as f32 * 0.01).to_array()))
            .collect();
        let mut face = MeshFace {
            joints: vec![[0; 4]; positions.len()],
            weights: vec![[1.0, 0.0, 0.0, 0.0]; positions.len()],
            positions,
            indices: ring_indices(80, 96),
            normals: vec![],
            uvs: vec![],
            normalized_scale: None,
        };
        let sampled = SampledChestFace::from_face(&face, MESH_TRIANGLES);
        assert!(!sampled.triangles.is_empty() && sampled.triangles.len() <= FACE_TRIANGLES);
        assert!(sampled.verts.len() <= sampled.samples + BODY_FACE_SAMPLE_CAP);
        for t in &sampled.triangles {
            for &v in t {
                let p = Vec3::from_array(sampled.verts[v as usize].pos);
                assert!((p.truncate().length() - 0.1).abs() < 1e-5);
            }
        }
        face.indices[0] = u16::MAX;
        let fallback = SampledChestFace::from_face(&face, MESH_TRIANGLES);
        assert!(fallback.triangles.is_empty() && fallback.verts.len() == sampled.samples);
    }

    #[test]
    fn hair_body_map_radius_and_contact_slopes_cross_sample_boundaries_smoothly() {
        let radii = std::array::from_fn(|iz| {
            std::array::from_fn(|it| {
                let theta = TAU * (it as f32 + 0.5) / BODY_MAP_ANGLES as f32 - PI;
                0.09 + 0.025 * (theta * 3.0).sin() + if iz < 16 { 0.035 } else { 0.0 }
            })
        });
        let map = BodySurfaceMap {
            collar: Box::default(),
            radii,
            centers: [[0.0; 2]; BODY_MAP_SLICES],
            slice_max_r: [0.15; BODY_MAP_SLICES],
            knots: [0.25, 0.5, 0.75],
            spine_len: 0.65,
            max_r: 0.15,
        };
        let sample = |height: f32, angle: f32| {
            let i = height.floor() as usize;
            let (w, dw) = body_map_spline(height.fract());
            Vec3::from(map.sample_profile([i - 1, i, i + 1, i + 2], w, dw, angle))
        };
        // Compare the radius and both derivatives across the sharp transition
        // in the sampled shoulder and across each angular cell, including wrap.
        for it in 0..BODY_MAP_ANGLES {
            let theta = TAU * (it as f32 + 0.5) / BODY_MAP_ANGLES as f32 - PI;
            let before = sample(15.9999, theta - 0.00001);
            let after = sample(16.0001, theta + 0.00001);
            assert!(before.abs_diff_eq(after, 0.0001), "{before:?} -> {after:?}");
        }
        assert!(sample(15.7, PI - 0.00001).abs_diff_eq(sample(15.7, -PI + 0.00001), 0.0001));
        assert!(
            sample(15.7, 0.1).z < -0.01,
            "the shoulder slope should still follow the fitted surface"
        );
    }

    #[test]
    fn hair_chest_contours_leave_a_center_valley_with_glide_to_both_sides() {
        let surface = fixture();
        let resolve = |x, y| {
            let point = Vec3::new(x, y, -0.035);
            let rest = point.with_x(0.20);
            point + surface.push(point, surface.side(point, rest), 1.0)
        };
        let center = resolve(0.02, 0.0);
        assert!((0.10..0.11).contains(&center.x));
        assert_eq!(center.y, 0.0);
        for side in [-1.0, 1.0] {
            let peak = resolve(0.02, side * 0.09);
            assert!(peak.x > center.x + 0.07);
            let inner = resolve(0.075, side * 0.05);
            let outer = resolve(0.075, side * 0.13);
            assert!(inner.x > 0.15 && inner.y * side < 0.05);
            assert!(outer.x > 0.15 && outer.y * side > 0.13);
        }
    }

    #[test]
    fn hair_chest_recovers_front_crossings_in_a_rotated_pose() {
        let surface = fixture();
        let point = Vec3::new(-0.09, 0.055, -0.04);
        let rest = point.with_x(0.20);
        let push = surface.push(point, surface.side(point, rest), 1.0);
        assert!(push.x > 0.21 && push.y < 0.0);
        assert_eq!(surface.push(point, surface.side(point, point), 1.0), Vec3::ZERO);

        let rotation = Quat::from_rotation_y(0.95);
        let origin = Vec3::new(0.3, 0.4, 0.5);
        let transform = |p| rotation * p + origin;
        let rotated = ChestSurface {
            center: surface.center.map(transform),
            rotation,
            origin,
            ..surface
        };
        let [centers, radii] = rotated.palette();
        let unpacked = ChestSurface::from_palette(centers, radii, rotation * Vec3::X).unwrap();
        let side = unpacked.side(transform(point), transform(rest));
        assert!(unpacked.push(transform(point), side, 1.0).abs_diff_eq(rotation * push, 1e-5));
    }

    #[test]
    fn hair_chest_outer_rim_and_upper_slope_have_no_feather_clipping_or_cliff() {
        // Breast dome rooted into the chest wall: verify both full rim clearance
        // (zero feather hole at radial2 in [0.83, 0.99]) AND smooth continuity across radial2 = 1.0.
        let surface = ChestSurface {
            center: [Vec3::ZERO, Vec3::new(0.08, 0.085, 0.01), Vec3::new(0.08, -0.085, 0.01)],
            radii: [
                Vec3::new(0.10, 0.165, 0.21),
                Vec3::new(0.115, 0.075, 0.080),
                Vec3::new(0.115, 0.075, 0.080),
            ],
            origin: Vec3::ZERO,
            rotation: Quat::IDENTITY,
        };
        let rest = Vec3::new(0.20, 0.155, 0.01);
        // Probe near outer front rim (radial = 0.94 -> radial2 = 0.884): true skin is at x = 0.08 + 0.115 * 0.341 = 0.1192.
        let rim = Vec3::new(0.095, 0.085 + 0.94 * 0.075, 0.01);
        let out = rim + surface.push(rim, surface.side(rim, rest), 1.0);
        let expected_skin_x = 0.08 + 0.115 * (1.0 - 0.94f32 * 0.94).sqrt();
        assert!(
            out.x >= expected_skin_x,
            "outer breast rim must clear the full dome without feather clipping: out.x={:.4} < skin={expected_skin_x:.4}",
            out.x
        );

        // Probe upper slope (z_norm = +0.75): must push forward WITHOUT pushing hair upward into the chin!
        let upper = Vec3::new(0.11, 0.085, 0.01 + 0.75 * 0.080);
        let upper_push = surface.push(upper, surface.side(upper, rest), 1.0);
        assert!(upper_push.x > 0.04, "upper breast slope must clear forward: {upper_push:?}");
        assert!(
            upper_push.z < 0.008,
            "upper breast slope must not push hair upward into chin: {upper_push:?}"
        );

        // Check Lipschitz continuity across the outer breast equator (`radial = 0.92..1.05`).
        let mut prev: Option<Vec3> = None;
        for step in 0..=13 {
            let frac = 0.92 + 0.01 * step as f32;
            let p = Vec3::new(0.09, 0.085 + frac * 0.075, 0.01);
            let resolved = p + surface.push(p, surface.side(p, rest), 1.0);
            if let Some(q) = prev {
                let jump = resolved.distance(q);
                assert!(
                    jump < 0.018,
                    "breast perimeter must transition smoothly without a cliff: step={step}, jump={jump:.4} m"
                );
            }
            prev = Some(resolved);
        }
    }

    #[test]
    fn hair_chest_fits_each_pec_in_chest_space() {
        let library = AvatarLibrary::load();
        let rig = &library.rig;
        let hair = HairRig::new(rig).unwrap();
        let neutral = rig.world_with(&rig.local_rot, Vec3::ZERO, &rig.local_pos, &rig.scale);
        let names = ["mChest", "LEFT_PEC", "RIGHT_PEC"];
        let indices = names.map(|name| rig.names[name]);
        let skin = SkinInfo {
            joint_names: names.map(String::from).to_vec(),
            inverse_bind: indices.map(|i| neutral[i].inverse()).to_vec(),
            ..Default::default()
        };
        let radii = [Vec3::new(0.072, 0.058, 0.067), Vec3::new(0.049, 0.046, 0.055)];
        let mut bounds = vec![JointBounds {
            joint: 0,
            min: Vec3::ZERO,
            max: Vec3::ONE,
        }];
        for (side, radius) in radii.into_iter().enumerate() {
            let center = neutral[indices[side + 1]].w_axis.truncate() + Vec3::X * 0.04;
            bounds.push(JointBounds {
                joint: (side + 1) as u8,
                min: center - radius,
                max: center + radius,
            });
        }
        let [Some(left), Some(right)] = fit_pecs(&hair, rig, &neutral, std::iter::once((&skin, bounds.as_slice()))) else {
            panic!("expected both mesh contours to fit");
        };
        assert!(left.radii.abs_diff_eq(radii[0], 1e-5));
        assert!(right.radii.abs_diff_eq(radii[1], 1e-5));
        assert!(left.offset.abs_diff_eq(Vec3::X * 0.04, 1e-5));
        assert_eq!(
            fit_pecs(&hair, rig, &neutral, std::iter::once((&skin, &bounds[1..]))).map(|fit| fit.is_some()),
            [false, false]
        );
    }

    #[test]
    fn hair_chest_fits_skinned_mesh_body_and_standalone_breast_addon() {
        let library = AvatarLibrary::load();
        let rig = &library.rig;
        let hair = HairRig::new(rig).unwrap();
        let mut scale = rig.scale.clone();
        // Simulate a busty shape where `LEFT_PEC` / `RIGHT_PEC` are scaled up 1.6x!
        scale[hair.pec_l.unwrap()] *= 1.6;
        scale[hair.pec_r.unwrap()] *= 1.6;
        let neutral = rig.world_with(&rig.local_rot, Vec3::ZERO, &rig.local_pos, &scale);
        let default_neutral = rig.world_with(&rig.local_rot, Vec3::ZERO, &rig.local_pos, &rig.scale);
        let chest_pos = neutral[hair.body_bones[1].unwrap()].w_axis.truncate();

        // Build a synthetic standalone breast addon mesh (ONLY weighted to LEFT_PEC & RIGHT_PEC,
        // no mChest joint at all!) PLUS a torso mesh with smooth weight bleed across the sternum!
        let names = ["LEFT_PEC", "RIGHT_PEC"];
        let indices = names.map(|n| rig.names[n]);
        let addon_skin = SkinInfo {
            joint_names: names.map(String::from).to_vec(),
            inverse_bind: indices.map(|i| default_neutral[i].inverse()).to_vec(),
            ..Default::default()
        };
        let mut positions = Vec::new();
        let mut joints = Vec::new();
        let mut weights = Vec::new();
        // Generate two full rounded domes in default bind pose around LEFT_PEC and RIGHT_PEC.
        for side in 0..2usize {
            let sign_y = if side == 0 { 1.0f32 } else { -1.0f32 };
            let c = default_neutral[indices[side]].w_axis.truncate() + Vec3::new(0.015, 0.0, -0.01);
            for iy in -4..=4 {
                for iz in -4..=4 {
                    let ny = iy as f32 / 4.5;
                    let nz = iz as f32 / 4.5;
                    let r2 = ny * ny + nz * nz;
                    if r2 < 0.96 {
                        let p = c + Vec3::new(0.065 * (1.0 - r2).sqrt(), ny * 0.052, nz * 0.056);
                        if (p.y - chest_pos.y) * sign_y > 0.008 {
                            positions.push(p.to_array());
                            joints.push([side as u8, 0, 0, 0]);
                            weights.push([1.0, 0.0, 0.0, 0.0]);
                        }
                    }
                }
            }
        }
        let face = MeshFace {
            positions,
            normals: Vec::new(),
            uvs: Vec::new(),
            indices: Vec::new(),
            joints,
            weights,
            normalized_scale: None,
        };
        let faces = [face];
        let fit = fit_chest_surfaces(
            &hair,
            rig,
            &neutral,
            std::iter::once(ChestMeshInput {
                skin: &addon_skin,
                bounds: &[],
                faces: Some(&faces),
                sampled: None,
                hidden_faces: 0,
            }),
            None,
        );
        assert!(fit.wall.is_some(), "anterior chest wall must be fitted");
        let [Some(left), Some(right)] = fit.pecs else {
            panic!("standalone breast addon must fit both breasts even without mChest joint: {fit:?}");
        };
        // Scaled 1.6x, the peak reaches ~0.015*1.6 + 0.065*1.6 = ~0.128 m ahead of LEFT_PEC!
        let left_front = left.offset.x + left.radii.x;
        let right_front = right.offset.x + right.radii.x;
        assert!(
            left_front > 0.115 && right_front > 0.115,
            "fitted breast dome must capture full scaled mesh projection: L={left_front:.3}, R={right_front:.3}"
        );
        // Cleavage valley preserved: left dome stays on +Y side, right on -Y side.
        let pec_l_y = (neutral[indices[0]].w_axis.truncate() - chest_pos).y;
        assert!(
            (pec_l_y + left.offset.y) - left.radii.y > -0.015,
            "left dome must not swallow cleavage valley"
        );
    }

    #[test]
    fn hair_chest_teardrop_fit_hugs_upper_slope_and_excludes_back_hair_inside_torso() {
        let library = AvatarLibrary::load();
        let rig = &library.rig;
        let hair = HairRig::new(rig).unwrap();
        let neutral = rig.world_with(&rig.local_rot, Vec3::ZERO, &rig.local_pos, &rig.scale);
        let chest = hair.body_bones[1].unwrap();
        let pec_l = hair.pec_l.unwrap();
        let pec_r = hair.pec_r.unwrap();
        let chest_pos = neutral[chest].w_axis.truncate();

        let names = ["mChest", "LEFT_PEC", "RIGHT_PEC"];
        let indices = names.map(|n| rig.names[n]);
        let skin = SkinInfo {
            joint_names: names.map(String::from).to_vec(),
            inverse_bind: indices.map(|i| neutral[i].inverse()).to_vec(),
            ..Default::default()
        };
        let mut positions = Vec::new();
        let mut joints = Vec::new();
        let mut weights = Vec::new();
        // Flat/curved anterior chest wall WITH 25% LEFT_PEC/RIGHT_PEC weight bleed all the way
        // up to the collarbones (just like real Maitreya/Legacy/Reborn mesh bodies!).
        for iy in -6..=6 {
            for iz in -6..=6 {
                let ny = iy as f32 / 6.5;
                let nz = iz as f32 / 6.5;
                let r2 = ny * ny + nz * nz;
                if r2 < 0.94 {
                    let p = chest_pos + Vec3::new(0.012 + 0.088 * (1.0 - r2).sqrt(), ny * 0.145, 0.03 + nz * 0.18);
                    positions.push(p.to_array());
                    if p.y > chest_pos.y + 0.01 && p.z > chest_pos.z + 0.02 {
                        joints.push([0, 1, 0, 0]);
                        weights.push([0.75, 0.25, 0.0, 0.0]);
                    } else if p.y < chest_pos.y - 0.01 && p.z > chest_pos.z + 0.02 {
                        joints.push([0, 2, 0, 0]);
                        weights.push([0.75, 0.25, 0.0, 0.0]);
                    } else {
                        joints.push([0, 0, 0, 0]);
                        weights.push([1.0, 0.0, 0.0, 0.0]);
                    }
                }
            }
        }
        // Teardrop breast domes protruding from z in [pec_z - 0.062, pec_z + 0.048].
        for (side, pec_j) in [pec_l, pec_r].into_iter().enumerate() {
            let sign_y = if side == 0 { 1.0f32 } else { -1.0f32 };
            let c = neutral[pec_j].w_axis.truncate() + Vec3::new(0.010, 0.0, -0.008);
            for iy in -5..=5 {
                for iz in -5..=5 {
                    let ny = iy as f32 / 5.2;
                    let nz = iz as f32 / 5.2;
                    let r2 = ny * ny + nz * nz;
                    if r2 < 0.96 {
                        let dz = if nz > 0.0 { nz * 0.048 } else { nz * 0.062 };
                        let p = c + Vec3::new(0.072 * (1.0 - r2).sqrt(), ny * 0.056, dz);
                        if (p.y - chest_pos.y) * sign_y > 0.008 {
                            positions.push(p.to_array());
                            joints.push([(side + 1) as u8, 0, 0, 0]);
                            weights.push([1.0, 0.0, 0.0, 0.0]);
                        }
                    }
                }
            }
        }
        let faces = [MeshFace {
            positions,
            normals: Vec::new(),
            uvs: Vec::new(),
            indices: Vec::new(),
            joints,
            weights,
            normalized_scale: None,
        }];
        let fit = fit_chest_surfaces(
            &hair,
            rig,
            &neutral,
            std::iter::once(ChestMeshInput {
                skin: &skin,
                bounds: &[],
                faces: Some(&faces),
                sampled: None,
                hidden_faces: 0,
            }),
            None,
        );
        let left = fit.pecs[0].expect("left teardrop fit");
        let pec_z = (neutral[pec_l].w_axis.truncate() - chest_pos).z;
        let fitted_top_z = pec_z + left.offset.z + left.radii.z;
        let actual_top_z = pec_z - 0.008 + 0.048;
        assert!(
            fitted_top_z <= actual_top_z + 0.014,
            "collarbone pec weight bleed must NOT balloon fitted breast dome high above actual upper slope: fitted_top={fitted_top_z:.4}, actual_top={actual_top_z:.4}"
        );

        // Pre-sampled chest meshes must produce the exact same ChestFit as raw faces.
        let sampled = SampledChestMesh::from_faces(&faces);
        let fit_sampled = fit_chest_surfaces(
            &hair,
            rig,
            &neutral,
            std::iter::once(ChestMeshInput {
                skin: &skin,
                bounds: &[],
                faces: None,
                sampled: Some(&sampled),
                hidden_faces: 0,
            }),
            None,
        );
        assert_eq!(fit_sampled.wall.map(|w| (w.offset, w.radii)), fit.wall.map(|w| (w.offset, w.radii)));
        for side in 0..2 {
            assert_eq!(
                fit_sampled.pecs[side].map(|p| (p.offset, p.radii)),
                fit.pecs[side].map(|p| (p.offset, p.radii)),
                "sampled chest fit must match raw face fit bit-for-bit on side {side}"
            );
        }

        // Back hair anywhere behind or inside the chest (`x <= +0.09 m`) must get STRICTLY 0.0
        // front_lock and side_with_rest so it can NEVER be warped forward through the body!
        let surface = fixture();
        let back_rest = Vec3::new(-0.15, 0.05, -0.02);
        for x in [-0.15f32, -0.05, -0.01, 0.01, 0.05, 0.09] {
            let p = Vec3::new(x, 0.05, -0.02);
            assert_eq!(
                surface.side_with_rest(p, p, back_rest, 0.0),
                0.0,
                "back hair at x={x:.2} must never trigger front chest push"
            );
            assert_eq!(
                surface.front_lock(p, back_rest, 0.0),
                0.0,
                "back hair at x={x:.2} must never trigger front_lock"
            );
        }
    }

    #[test]
    fn hair_body_surface_map_hugs_slender_mesh_body_and_limbs_without_ballooning() {
        let library = AvatarLibrary::load();
        let rig = &library.rig;
        let hair = HairRig::new(rig).unwrap();
        let neutral = rig.world_with(&rig.local_rot, Vec3::ZERO, &rig.local_pos, &rig.scale);
        let spine = LiveSpine::from_neutral(&hair, &neutral).expect("neutral spine");

        let names = [
            "mPelvis",
            "mTorso",
            "mChest",
            "mNeck",
            "mShoulderLeft",
            "mShoulderRight",
            "mElbowLeft",
            "mElbowRight",
            "LEFT_PEC",
            "RIGHT_PEC",
        ];
        let indices = names.map(|n| rig.names[n]);
        let skin = SkinInfo {
            joint_names: names.map(String::from).to_vec(),
            inverse_bind: indices.map(|i| neutral[i].inverse()).to_vec(),
            ..Default::default()
        };

        let mut positions = Vec::new();
        let mut joints = Vec::new();
        let mut weights = Vec::new();

        // Build a slender anatomical 360-degree female torso mesh along the neutral spine:
        // - Pelvis/hips (`u < u1`): rx = 0.088, ry = 0.140, shifted back `cx = -0.015` (rounded butt)
        // - Inward waist (`u ~ u1`): rx = 0.062, ry = 0.095 (narrow lumbar hollow — NO 10.5 cm cylinder!)
        // - Elliptical chest/ribcage (`u ~ u2`): rx = 0.074, ry = 0.128 (thin front-to-back!)
        // - Neck (`u >= u3`): rx = 0.044, ry = 0.044 (slender neck — NO 6.0 cm balloon!)
        let u1 = spine.knots[0];
        let u2 = spine.knots[1];
        let u3 = spine.knots[2];
        for iz in 0..48usize {
            let u = iz as f32 / 47.0;
            let (seg_p, j_idx) = if u < u1 {
                let t = u / u1;
                (spine.pts[0].lerp(spine.pts[1], t), 0u8)
            } else if u < u2 {
                let t = (u - u1) / (u2 - u1);
                (spine.pts[1].lerp(spine.pts[2], t), 1u8)
            } else if u < u3 {
                let t = (u - u2) / (u3 - u2);
                (spine.pts[2].lerp(spine.pts[3], t), 2u8)
            } else {
                let t = (u - u3) / (1.0 - u3);
                (spine.pts[3].lerp(spine.pts[4], t), 3u8)
            };
            let (rx, ry, cx_off) = if u >= u3 {
                (0.044f32, 0.044f32, 0.0f32)
            } else if u >= u2 {
                let t = (u - u2) / (u3 - u2);
                (0.074 + (0.046 - 0.074) * t, 0.128 + (0.046 - 0.128) * t, 0.0)
            } else if u >= u1 {
                let t = (u - u1) / (u2 - u1);
                (0.062 + (0.074 - 0.062) * t, 0.095 + (0.128 - 0.095) * t, 0.0)
            } else {
                let t = u / u1;
                (0.088 + (0.062 - 0.088) * t, 0.140 + (0.095 - 0.140) * t, -0.015 * (1.0 - t))
            };
            for it in 0..40usize {
                let theta = -PI + (it as f32 + 0.5) * (TAU / 40.0);
                let p = seg_p + Vec3::new(cx_off + rx * theta.cos(), ry * theta.sin(), 0.0);
                positions.push(p.to_array());
                joints.push([j_idx, 0, 0, 0]);
                weights.push([1.0, 0.0, 0.0, 0.0]);
            }
        }

        // Slender upper arms (`r = 0.036 -> 0.030 m`) and forearms (`r = 0.028 -> 0.024 m`).
        for side in 0..2usize {
            let sh = neutral[hair.body_bones[6 + side].unwrap()].w_axis.truncate();
            let el = neutral[if side == 0 { hair.elbow_l } else { hair.elbow_r }.unwrap()]
                .w_axis
                .truncate();
            let wr = neutral[if side == 0 { hair.wrist_l } else { hair.wrist_r }.unwrap()]
                .w_axis
                .truncate();
            for (seg_a, seg_b, ra, rb, j_idx) in [
                (sh, el, 0.036f32, 0.030f32, (4 + side) as u8),
                (el, wr, 0.028f32, 0.024f32, (6 + side) as u8),
            ] {
                let dir = (seg_b - seg_a).normalize();
                let u_ax = dir.any_orthonormal_vector();
                let v_ax = dir.cross(u_ax);
                for s in 1..10usize {
                    let t = s as f32 / 10.0;
                    let c = seg_a.lerp(seg_b, t);
                    let r = ra + (rb - ra) * t;
                    for a in 0..12usize {
                        let ang = a as f32 * (TAU / 12.0);
                        let p = c + (u_ax * ang.cos() + v_ax * ang.sin()) * r;
                        positions.push(p.to_array());
                        joints.push([j_idx, 0, 0, 0]);
                        weights.push([1.0, 0.0, 0.0, 0.0]);
                    }
                }
            }
        }

        let faces = [MeshFace {
            positions,
            normals: Vec::new(),
            uvs: Vec::new(),
            indices: ring_indices(48, 40),
            joints,
            weights,
            normalized_scale: None,
        }];
        let fit = fit_body_surfaces(
            &hair,
            rig,
            &neutral,
            std::iter::once(ChestMeshInput {
                skin: &skin,
                bounds: &[],
                faces: Some(&faces),
                sampled: None,
                hidden_faces: 0,
            }),
            None,
            None,
        );
        let map = fit.body_map.expect("full slender body mesh must bake a BodySurfaceMap");
        let cached = SampledChestMesh::from_faces(&faces);
        let cached_fit = |cached: &SampledChestMesh, hidden_faces| {
            fit_body_surfaces(
                &hair,
                rig,
                &neutral,
                [ChestMeshInput {
                    skin: &skin,
                    bounds: &[],
                    faces: None,
                    sampled: Some(cached),
                    hidden_faces,
                }],
                None,
                None,
            )
        };
        assert_eq!(cached_fit(&cached, 0).body_map.unwrap().radii, map.radii);
        assert!(cached_fit(&cached, 1).body_map.is_none());

        // A second, equally weighted surface 5 cm beyond the skin should
        // never expand the cached contour, even inside the same mesh.
        use crate::scene::{FaceDraw, ObjGpu, Pass, RiggedLayer, tests::test_face};
        let mut shell = faces[0].clone();
        for p in &mut shell.positions {
            p[0] += p[0].signum() * 0.05;
        }
        let dressed = SampledChestMesh::from_faces(&[shell, faces[0].clone()]);
        let mut g = ObjGpu::default();
        g.faces.push(test_face(Pass::Opaque, false));
        assert!(body_mask(&g, false).is_none());
        g.faces.push(FaceDraw {
            te_index: 1,
            layer: Some(RiggedLayer::new(Some(9), &uuid::Uuid::nil())),
            ..test_face(Pass::Opaque, false)
        });
        let filtered = cached_fit(&dressed, body_mask(&g, false).unwrap());
        assert_eq!(filtered.body_map.unwrap().radii, map.radii);
        assert_ne!(cached_fit(&dressed, 0).body_map.unwrap().radii, map.radii);

        // 1. Verify exact 12-bit SkinBind pack/unpack round-trip across every cell.
        let packed = map.pack_skin_binds();
        for iz in 0..BODY_MAP_SLICES {
            assert_eq!(f32::from_bits(packed[iz].joint[0]), map.centers[iz][0]);
            assert_eq!(f32::from_bits(packed[iz].joint[2]), map.slice_max_r[iz]);
            let axial = f32::from_bits(packed[iz].joint[3]) as u32;
            for (shift, theta) in [(0, PI), (12, 0.0)] {
                let expected = map.sample_profile([iz; 4], Vec4::X, Vec4::ZERO, theta).0;
                let actual = ((axial >> shift) & 4095u32) as f32 * BODY_MAP_R_STEP;
                assert!((actual - expected).abs() < 0.51 * BODY_MAP_R_STEP);
            }
            for (it, &radius) in map.radii[iz].iter().enumerate() {
                let w = it >> 1;
                let bits = packed[iz].inverse_bind[w >> 2][w & 3] as u32;
                let r_unpacked = ((bits >> ((it & 1) * 12)) & 4095) as f32 * BODY_MAP_R_STEP;
                assert!(
                    (r_unpacked - radius).abs() < 1e-6,
                    "SkinBind round-trip mismatch at ({iz},{it}): {r_unpacked} vs {radius}"
                );
            }
        }

        // 2. Verify slender neck (`0.044 m`), inward waist (`0.062 m`), and slender upper back (`0.074 m`)
        //    hug tightly WITHOUT the old capsule ballooning (which pushed neck to 6.0 cm and waist to 10.4 cm!).
        let neck_probe_outside = spine.pts[3].lerp(spine.pts[4], 0.5) + Vec3::new(-0.052, 0.0, 0.0);
        let neck_push = map.push(
            &spine,
            neck_probe_outside,
            neck_probe_outside,
            Vec3::X,
            -Vec3::X,
            0.0,
            0.0,
            1.0,
            Vec4::ZERO,
            BodyContact::CARD,
        );
        assert!(
            neck_push.length() < 0.001,
            "hair 8 mm behind slender 4.4 cm neck must NOT be ballooned outward: push={neck_push:?}"
        );
        let waist_probe_outside = spine.pts[1] + Vec3::new(-0.074, 0.0, 0.0);
        let waist_push = map.push(
            &spine,
            waist_probe_outside,
            waist_probe_outside,
            Vec3::X,
            -Vec3::X,
            0.0,
            0.0,
            1.0,
            Vec4::ZERO,
            BodyContact::CARD,
        );
        assert!(
            waist_push.length() < 0.002,
            "hair 12 mm behind slender 6.2 cm waist must NOT be ballooned outward by an old 10.4 cm cylinder: push={waist_push:?}"
        );
        let waist_probe_inside = spine.pts[1] + Vec3::new(-0.040, 0.0, 0.0);
        let waist_inside_push = map.push(
            &spine,
            waist_probe_inside,
            waist_probe_inside,
            Vec3::X,
            -Vec3::X,
            0.0,
            0.0,
            1.0,
            Vec4::ZERO,
            BodyContact::CARD,
        );
        assert!(
            waist_inside_push.x < -0.015,
            "hair inside the slender back must be pushed cleanly backward out to the skin: push={waist_inside_push:?}"
        );

        // 3. Verify measured upper-arm & forearm radii hug the slender arms instead of 5.6 cm guesses.
        let (arm_l_p, arm_l_d) = fit.limbs.upper_arm[0].expect("measured left upper arm");
        let (fore_l_p, fore_l_d) = fit.limbs.forearm[0].expect("measured left forearm");
        assert!(
            arm_l_p < 0.043 && arm_l_d < 0.038,
            "slender upper arm must measure ~0.036/0.030 instead of 0.056: ({arm_l_p:.4}, {arm_l_d:.4})"
        );
        assert!(
            fore_l_p < 0.034 && fore_l_d < 0.030,
            "slender forearm must measure ~0.028/0.024 instead of 0.044: ({fore_l_p:.4}, {fore_l_d:.4})"
        );

        // 4. Verify zero seam across theta = +/-PI (straight back) and smooth live spine bend!
        let p_neg = spine.pts[2] + Vec3::new(-0.055, -0.0005, 0.0);
        let p_pos = spine.pts[2] + Vec3::new(-0.055, 0.0005, 0.0);
        let push_neg = map.push(
            &spine,
            p_neg,
            p_neg,
            Vec3::X,
            -Vec3::X,
            0.0,
            0.0,
            1.0,
            Vec4::ZERO,
            BodyContact::CARD,
        );
        let push_pos = map.push(
            &spine,
            p_pos,
            p_pos,
            Vec3::X,
            -Vec3::X,
            0.0,
            0.0,
            1.0,
            Vec4::ZERO,
            BodyContact::CARD,
        );
        assert!(
            push_neg.distance(push_pos) < 0.002,
            "body map must be seamless across theta = +/-PI on the spine: {push_neg:?} vs {push_pos:?}"
        );

        // 5. Verify back-locked vertex pushed slightly forward past spine centerline is strictly
        //    ejected BACKWARD (`push.x < 0`), NEVER warped forward through the chest!
        let deep_back_vert = spine.pts[2] + Vec3::new(0.035, 0.02, 0.0);
        let back_escape = map.push(
            &spine,
            deep_back_vert,
            deep_back_vert,
            Vec3::X,
            -Vec3::X,
            0.0,
            0.0,
            1.0,
            Vec4::ZERO,
            BodyContact::CARD,
        );
        assert!(
            back_escape.x < -0.025,
            "back-locked hair inside the anterior chest MUST be pushed backward, never warped forward: {back_escape:?}"
        );
    }
}

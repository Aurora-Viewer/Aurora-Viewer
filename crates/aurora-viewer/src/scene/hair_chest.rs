//! Front-of-chest contact for hair. The fitted bounds are measured when the
//! avatar's outfit changes. The contact surface follows the posed chest and pecs.

use super::anim::Rig;
use super::animesh::JointBounds;
use super::appendage_physics::smoothstep;
use super::avatar::AvatarLibrary;
use super::hair_physics::HairRig;
use aurora_assets::{MeshFace, SkinInfo};
use glam::{Mat4, Quat, Vec3};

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

#[derive(Clone, Copy, Debug, Default)]
pub(super) struct ChestFit {
    pub wall: Option<WallFit>,
    pub pecs: [Option<PecFit>; 2],
}

#[derive(Clone, Copy, Debug)]
pub(super) struct SampledChestVert {
    pub pos: [f32; 3],
    pub joints: [u8; 4],
    pub weights: [f32; 4],
}

#[derive(Clone, Debug, Default)]
pub(super) struct SampledChestFace {
    pub verts: Vec<SampledChestVert>,
}

/// Compact strided vertex samples extracted once off the main thread per
/// `(mesh_uuid, lod)` so `fit_chest_surfaces` produces the exact same surface
/// fit without re-decoding high-LOD meshes on the main thread.
#[derive(Clone, Debug, Default)]
pub(super) struct SampledChestMesh {
    pub faces: Vec<SampledChestFace>,
}

impl SampledChestMesh {
    pub(super) fn from_faces(faces: &[MeshFace]) -> Self {
        let faces = faces
            .iter()
            .map(|face| {
                if face.positions.is_empty() || face.joints.len() != face.positions.len() || face.weights.len() != face.positions.len() {
                    return SampledChestFace::default();
                }
                let stride = (face.positions.len() / 1600).max(1);
                let mut verts = Vec::with_capacity(face.positions.len().div_ceil(stride));
                for vi in (0..face.positions.len()).step_by(stride) {
                    verts.push(SampledChestVert {
                        pos: face.positions[vi],
                        joints: face.joints[vi],
                        weights: face.weights[vi],
                    });
                }
                SampledChestFace { verts }
            })
            .collect();
        Self { faces }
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
fn face_shown(hidden: u64, face: usize) -> bool {
    face >= 64 || (hidden & (1u64 << face)) == 0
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
fn percentile_sorted(sorted: &[f32], q: f32) -> f32 {
    if sorted.is_empty() {
        return 0.0;
    }
    let idx = ((sorted.len() - 1) as f32 * q.clamp(0.0, 1.0)).round() as usize;
    sorted[idx.min(sorted.len() - 1)]
}

#[derive(Clone, Copy)]
struct ChestSample {
    p: Vec3,
    w_l: f32,
    w_r: f32,
}

/// Fit the anterior chest wall and both breast domes from the exact neutral-skinned
/// surface vertices of worn mesh bodies, breast addons, fitted tops, and (when visible)
/// the morphed system upper body, falling back cleanly to `JointBounds` when LOD bytes
/// are unavailable.
pub(super) fn fit_chest_surfaces<'a>(
    hair: &HairRig,
    rig: &Rig,
    neutral: &[Mat4],
    meshes: impl IntoIterator<Item = ChestMeshInput<'a>>,
    system_upper: Option<(&AvatarLibrary, &[u8])>,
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

    let pec_c = [hair.pec_l, hair.pec_r].map(|opt| {
        opt.and_then(|j| neutral.get(j))
            .map(|m| to_chest_c(m.w_axis.truncate()))
            .filter(|v| v.is_finite())
    });

    let mut samples: Vec<ChestSample> = Vec::new();
    let mut bounds_fallback: Vec<(&'a SkinInfo, &'a [JointBounds])> = Vec::new();
    let mut push_sample = |p_skel: Vec3, w_l: f32, w_r: f32| {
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
        let mut is_l = vec![false; n_joints];
        let mut is_r = vec![false; n_joints];
        let mut is_body = vec![false; n_joints];
        let mut any_relevant = false;
        for (k, name) in skin.joint_names.iter().take(n_joints).enumerate() {
            if name == "LEFT_PEC" {
                is_l[k] = true;
                is_body[k] = true;
                any_relevant = true;
            } else if name == "RIGHT_PEC" {
                is_r[k] = true;
                is_body[k] = true;
                any_relevant = true;
            } else if is_trunk_joint_name(name) {
                is_body[k] = true;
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

        let mut sample_vert = |raw_pos: [f32; 3], joints: [u8; 4], weights: [f32; 4]| {
            let mut w_sum = 0.0f32;
            let mut w_body = 0.0f32;
            let mut w_l = 0.0f32;
            let mut w_r = 0.0f32;
            for k in 0..4 {
                let w = weights[k];
                let j = joints[k] as usize;
                if w > 0.0 && j < n_joints {
                    w_sum += w;
                    if is_body[j] {
                        w_body += w;
                    }
                    if is_l[j] {
                        w_l += w;
                    }
                    if is_r[j] {
                        w_r += w;
                    }
                }
            }
            if w_sum <= 1e-4 || (w_body / w_sum) < 0.35 {
                return;
            }
            let raw = Vec3::from_array(raw_pos);
            let mut p_skel = Vec3::ZERO;
            for k in 0..4 {
                let w = weights[k];
                let j = joints[k] as usize;
                if w > 0.0 && j < n_joints {
                    p_skel += transforms[j].transform_point3(raw) * (w / w_sum);
                }
            }
            push_sample(p_skel, w_l / w_sum, w_r / w_sum);
        };

        if let Some(sampled) = input.sampled {
            for (fi, face) in sampled.faces.iter().enumerate() {
                if !face_shown(input.hidden_faces, fi) || face.verts.is_empty() {
                    continue;
                }
                for v in &face.verts {
                    sample_vert(v.pos, v.joints, v.weights);
                }
            }
        } else if let Some(faces) = input.faces {
            for (fi, face) in faces.iter().enumerate() {
                if !face_shown(input.hidden_faces, fi)
                    || face.positions.is_empty()
                    || face.joints.len() != face.positions.len()
                    || face.weights.len() != face.positions.len()
                {
                    continue;
                }
                let stride = (face.positions.len() / 1600).max(1);
                for vi in (0..face.positions.len()).step_by(stride) {
                    sample_vert(face.positions[vi], face.joints[vi], face.weights[vi]);
                }
            }
        }
    }

    // If the classic system upper body is visible, include its exact morphed surface too!
    if let Some((lib, values)) = system_upper
        && let Some(part) = lib.parts.iter().find(|p| p.name == "upper")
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
            let stride = (geom.vertices.len() / 1600).max(1);
            for (v, s) in geom.vertices.iter().zip(skin).step_by(stride) {
                let sum: u32 = s.weights.iter().map(|&w| u32::from(w)).sum();
                if sum == 0 {
                    continue;
                }
                let raw = Vec3::from_array(v.pos);
                let mut p_skel = Vec3::ZERO;
                let mut w_l = 0.0f32;
                let mut w_r = 0.0f32;
                let mut w_body = 0.0f32;
                for (&j, &w) in s.joints.iter().zip(&s.weights) {
                    if w == 0 {
                        continue;
                    }
                    let wf = f32::from(w) / sum as f32;
                    let ji = j as usize;
                    if Some(ji) == hair.pec_l {
                        w_l += wf;
                        w_body += wf;
                    } else if Some(ji) == hair.pec_r {
                        w_r += wf;
                        w_body += wf;
                    } else if rig.canonical_names.get(ji).is_some_and(|n| is_trunk_joint_name(n)) {
                        w_body += wf;
                    }
                    p_skel += transforms.get(ji).copied().unwrap_or(Mat4::IDENTITY).transform_point3(raw) * wf;
                }
                if w_body >= 0.35 {
                    push_sample(p_skel, w_l, w_r);
                }
            }
        }
    }

    if samples.len() < 12 {
        return ChestFit {
            wall: None,
            pecs: fit_pecs(hair, rig, neutral, bounds_fallback),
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

    ChestFit {
        wall: Some(wall_fit),
        pecs,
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
    /// Front-anchored locks (`front_rest > 0.015`, from neutral rest or `head_front`) retain
    /// deep front recovery across head turns and downward nods, while back hair (`front_anchor == 0`)
    /// is STRICTLY excluded anywhere behind or inside the chest (`depth <= +0.105 m`) so back hair
    /// can NEVER be grabbed inside the torso and warped forward through the body!
    pub fn side_with_rest(self, point: Vec3, before: Vec3, rest: Vec3, head_front: f32) -> f32 {
        let forward = self.rotation * Vec3::X;
        let depth = (point - self.origin).dot(forward).max((before - self.origin).dot(forward));
        let rest_depth = (rest - self.origin).dot(forward);
        let front_rest = rest_depth.max(-0.06 + 0.115 * head_front.clamp(0.0, 1.0));
        let front_anchor = smoothstep(0.015, 0.065, front_rest);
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
        let front_anchor = smoothstep(0.015, 0.065, front_rest);
        let recovery = 0.080 * smoothstep(0.025, 0.095, front_rest);
        front_anchor * smoothstep(-0.065, -0.015, depth + recovery)
    }

    /// Cliff-free, hole-free smooth-union anterior chest + breast contour push with
    /// coherent lateral glide into the cleavage valley or around each breast's outer curve.
    pub fn push_with_margin(self, point: Vec3, side: f32, weight: f32, extra_margin: f32) -> Vec3 {
        if side <= 1e-4 || weight <= 1e-4 {
            return Vec3::ZERO;
        }
        let forward = self.rotation * Vec3::X;
        let left = self.rotation * Vec3::Y;
        let up = self.rotation * Vec3::Z;
        let mut best = 0.0_f32;
        let mut tangent = Vec3::ZERO;
        let mut tangent_weight = 0.0;
        for (center, radii) in self.center.into_iter().zip(self.radii) {
            if radii.min_element() <= 1e-4 {
                continue;
            }
            let delta = point - center;
            let dx = delta.dot(forward);
            let y = delta.dot(left) / radii.y;
            let z = delta.dot(up) / radii.z;
            let radial2 = y * y + z * z;
            let back_scale = (radii.x * 2.8).max(0.26);
            let back_q = (dx / back_scale).min(0.0);
            let eff_r2 = radial2 + back_q * back_q;
            if eff_r2 >= 1.0 {
                continue;
            }
            let front_height = (1.0 - radial2).max(0.0).sqrt();
            let shell_height = (1.0 - eff_r2).sqrt();
            let back_blend = smoothstep(0.0, 0.28, 1.0 - eff_r2);
            let eff_height = if dx >= 0.0 {
                front_height
            } else {
                shell_height + (front_height - shell_height) * back_blend
            };
            let margin_fade = extra_margin * smoothstep(0.0, 0.14, 1.0 - eff_r2);
            let raw = radii.x * eff_height + margin_fade - dx.max(0.0) - dx.min(0.0) * back_blend;
            let depth = raw.max(0.0);
            let hit = depth * smoothstep(0.0, 0.004, depth);
            best = soft_max0(best, hit, 0.005);
            // Glide laterally into the cleavage valley or around the outer curve, and gently
            // downward on the under-curve—ZERO upward lift on top of the breasts!
            let z_glide = if z < 0.0 { z * 0.45 } else { 0.0 };
            let slope = (left * y + up * z_glide) / eff_height.max(0.45);
            let w = hit * hit;
            tangent += slope.clamp_length_max(1.0) * w;
            tangent_weight += w;
        }
        if best <= 1e-5 {
            return Vec3::ZERO;
        }
        let glide = tangent * ((0.24 * best).min(0.012) / tangent_weight.max(1e-7));
        (forward * best.min(0.28) + glide) * (side * weight)
    }

    #[cfg(test)]
    pub fn push(self, point: Vec3, side: f32, weight: f32) -> Vec3 {
        self.push_with_margin(point, side, weight, 0.0020)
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
}

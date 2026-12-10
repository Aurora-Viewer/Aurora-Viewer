//! Front-of-chest contact for hair. The fitted bounds are measured when the
//! avatar's outfit changes. The contact surface follows the posed pecs.

use super::anim::Rig;
use super::animesh::JointBounds;
use super::appendage_physics::smoothstep;
use super::hair_physics::HairRig;
use aurora_assets::SkinInfo;
use glam::{Mat4, Quat, Vec3};

#[derive(Clone, Copy, Debug)]
pub(super) struct PecFit {
    pub offset: Vec3,
    pub radii: Vec3,
}

/// Measure each pec independently in chest-aligned metres. Only meshes
/// weighted to the trunk and both pecs qualify as front body geometry.
pub(super) fn fit_pecs<'a>(
    hair: &HairRig,
    rig: &Rig,
    neutral: &[Mat4],
    meshes: impl Iterator<Item = (&'a SkinInfo, &'a [JointBounds])>,
) -> [Option<PecFit>; 2] {
    let Some(chest) = hair.body_bones[1].and_then(|joint| neutral.get(joint)) else {
        return [None; 2];
    };
    let (_, chest_rot, _) = chest.to_scale_rotation_translation();
    if !chest_rot.is_finite() {
        return [None; 2];
    }
    let mut result: [Option<PecFit>; 2] = [None; 2];
    for (skin, bounds) in meshes {
        let has_trunk = bounds.iter().any(|bound| {
            skin.joint_names
                .get(bound.joint as usize)
                .is_some_and(|name| matches!(name.as_str(), "mChest" | "CHEST" | "mTorso" | "UPPER_BACK" | "mSpine3"))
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
                || radii.cmpgt(Vec3::new(0.180, 0.155, 0.175)).any()
                || center.y.abs() > 0.075
                || center.z.abs() > 0.12
                || !(-0.02..=0.28).contains(&front)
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
    pub fn side(self, point: Vec3, rest: Vec3) -> f32 {
        let forward = self.rotation * Vec3::X;
        let depth = (point - self.origin).dot(forward);
        let rest_depth = (rest - self.origin).dot(forward);
        // A strand that started in front has more room to recover from a
        // deep crossing. The near side and back still use their body contacts.
        let recovery = 0.07 * smoothstep(0.045, 0.115, rest_depth);
        smoothstep(-0.085, -0.035, depth + recovery) * smoothstep(-0.005, 0.045, depth.max(rest_depth))
    }

    pub fn push(self, point: Vec3, side: f32, weight: f32) -> Vec3 {
        if side <= 1e-4 {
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
            let y = delta.dot(left) / radii.y;
            let z = delta.dot(up) / radii.z;
            let radial2 = y * y + z * z;
            if radial2 >= 1.0 {
                continue;
            }
            let height = (1.0 - radial2).sqrt();
            let feather = 1.0 - smoothstep(0.83, 1.0, radial2);
            let depth = (radii.x * height + 0.004 - delta.dot(forward)).max(0.0);
            let hit = depth * smoothstep(0.0, 0.005, depth) * feather;
            best = best.max(hit);
            let slope = (left * (y / radii.y) + up * (z / radii.z)) * (radii.x / height.max(0.28));
            let w = hit * hit;
            tangent += slope.clamp_length_max(1.0) * w;
            tangent_weight += w;
        }
        let glide = tangent * ((0.36 * best).min(0.014) / tangent_weight.max(1e-7));
        (forward * best.min(0.23) + glide) * (side * weight)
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
}

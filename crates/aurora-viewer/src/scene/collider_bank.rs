// Copyright (C) 2026 Polyhistor Serpente.
// SPDX-License-Identifier: GPL-3.0-or-later
// Distributed under GPL-3.0-or-later. See NOTICE.md.

//! Shared per-avatar CPU collider bank consumed by soft-tissue physics, Bento
//! tail collision (`mTail1`–`mTail6`), and future cloth/strand solvers.
//!
//! All primitives are expressed in the owning avatar's skeleton space so every
//! solver evaluates the exact same capsules and world surface planes without
//! duplicating skeleton extraction or world ray queries.

use super::anim::Rig;
use super::soft_tissue::rig::extract_colliders;
use super::soft_tissue::{BodyColliders, ContactPlane, LimbCapsule, SoftTissueRig};
use glam::{Mat4, Vec3};

/// Zone tag for localized Euclidean appendage-surface contacts (tighter back-depth on thin furniture).
pub const TAIL_LOCAL_SURFACE_ZONE: u8 = 20;

/// World-space spherical contact probe for batched Euclidean BVH object and terrain queries.
#[derive(Clone, Copy, Debug)]
pub struct WorldSurfaceProbe {
    pub center_w: Vec3,
    pub core_w: Vec3,
    pub radius: f32,
    pub zone: u8,
}

/// Analytical sphere collider in skeleton space (used for pelvis/hip core).
#[derive(Clone, Copy, Debug, Default)]
pub struct ColliderSphere {
    pub center: Vec3,
    pub radius: f32,
}

/// Result of resolving a sphere or chain node against [`AvatarColliderBank`].
#[derive(Clone, Copy, Debug, Default)]
pub struct CollisionResolve {
    /// Adjusted position in skeleton space.
    pub position: Vec3,
    /// True if at least one collider pushed the point out.
    pub hit: bool,
    /// Weighted outward contact normal (unit length when `hit` is true).
    pub normal: Vec3,
    /// Deepest penetration resolved during this query (metres).
    pub max_penetration: f32,
}

/// Unified per-frame collision bank in an avatar's skeleton space.
#[derive(Clone, Debug, Default)]
pub struct AvatarColliderBank {
    /// Own-body limb, torso, and fingertip capsules.
    pub own_body: BodyColliders,
    /// Pelvis/hip core sphere (guards tails and skirts from cutting through hips/glutes).
    pub pelvis_core: Option<ColliderSphere>,
    /// Nearby avatars' limb/torso capsules transformed into this skeleton's space.
    pub external_capsules: Vec<LimbCapsule>,
    /// Bounded world/furniture/seat/terrain planes in this skeleton's space.
    pub world_planes: Vec<ContactPlane>,
}

impl AvatarColliderBank {
    /// Build a collider bank directly from a posed skeleton palette.
    /// Reuses `existing_body` when soft-tissue already extracted own-body capsules this frame.
    #[allow(clippy::too_many_arguments)]
    pub fn from_palette(
        rig: &Rig,
        soft_rig: Option<&SoftTissueRig>,
        palette: &[[[f32; 4]; 4]],
        existing_body: Option<BodyColliders>,
        external_capsules: &[LimbCapsule],
        world_planes: &[ContactPlane],
        clearance: f32,
    ) -> Self {
        let own_body = match (existing_body, soft_rig) {
            (Some(body), _) => body,
            (None, Some(sr)) => extract_colliders(palette, sr, clearance, 1.0, 1.0, 0.08, [[0.0; 3]; 3]),
            (None, None) => BodyColliders::default(),
        };

        let pelvis_core = palette.get(rig.pelvis).and_then(|m| {
            let c = Vec3::from_slice(&m[3][..3]);
            c.is_finite().then_some(ColliderSphere {
                center: c + Vec3::new(0.0, 0.0, -0.02),
                radius: 0.118 * clearance.clamp(0.7, 1.5),
            })
        });

        Self {
            own_body,
            pelvis_core,
            external_capsules: external_capsules.to_vec(),
            world_planes: world_planes.to_vec(),
        }
    }

    /// Append nearby world-space avatar capsules (filtered to ~2.8 m) into skeleton space.
    pub fn append_world_avatars(
        &mut self,
        owner: uuid::Uuid,
        root: (Vec3, glam::Quat),
        world_avatars: &[(uuid::Uuid, Vec3, Vec<LimbCapsule>)],
    ) {
        const MAX_DIST2: f32 = 2.8 * 2.8;
        let inv_rot = root.1.inverse();
        for (other_id, other_pos, caps) in world_avatars {
            if *other_id == owner {
                continue;
            }
            if other_pos.distance_squared(root.0) > MAX_DIST2 {
                continue;
            }
            for cap in caps {
                let a = inv_rot * (cap.a - root.0);
                let b = inv_rot * (cap.b - root.0);
                if a.is_finite() && b.is_finite() {
                    self.external_capsules.push(LimbCapsule {
                        a,
                        b,
                        radius_a: cap.radius_a,
                        radius_b: cap.radius_b,
                        vel_a: inv_rot * cap.vel_a,
                        vel_b: inv_rot * cap.vel_b,
                        soft_limb: cap.soft_limb,
                    });
                }
            }
        }
    }

    /// Add a bounded world contact plane if it is finite and not nearly duplicated.
    pub fn push_plane_dedup(&mut self, plane: ContactPlane) {
        if !plane.point.is_finite() || !plane.normal.is_finite() {
            return;
        }
        let n = plane.normal.normalize_or_zero();
        if n.length_squared() < 0.5 {
            return;
        }
        for existing in &self.world_planes {
            if existing.normal.dot(n) > 0.985
                && (existing.point - plane.point).dot(n).abs() < 0.015
                && existing.point.distance_squared(plane.point) < 0.35 * 0.35
            {
                return;
            }
        }
        self.world_planes.push(ContactPlane { normal: n, ..plane });
    }

    /// Resolve a sphere at `point` with radius `radius` against the selected collider layers.
    pub fn resolve_sphere(
        &self,
        point: Vec3,
        radius: f32,
        include_self: bool,
        include_external: bool,
        include_planes: bool,
        plane_extent: f32,
    ) -> CollisionResolve {
        let mut p = point;
        let mut hit = false;
        let mut normal_acc = Vec3::ZERO;
        let mut max_pen = 0.0f32;
        let r = radius.max(0.002);

        if include_self {
            if let Some(pelvis) = self.pelvis_core {
                let min_d = pelvis.radius + r;
                let diff = p - pelvis.center;
                let d2 = diff.length_squared();
                if d2 < min_d * min_d {
                    let (n, d) = if d2 > 1e-10 {
                        let d = d2.sqrt();
                        (diff / d, d)
                    } else {
                        (Vec3::NEG_X, 0.0)
                    };
                    let pen = min_d - d;
                    p += n * pen;
                    normal_acc += n * pen.max(1e-4);
                    max_pen = max_pen.max(pen);
                    hit = true;
                }
            }
            if let Some(ref torso) = self.own_body.torso {
                push_out_capsule(&mut p, r, torso, &mut normal_acc, &mut max_pen, &mut hit);
            }
            for cap in self.own_body.thighs.iter().flatten() {
                push_out_capsule(&mut p, r, cap, &mut normal_acc, &mut max_pen, &mut hit);
            }
            for cap in self.own_body.calves.iter().flatten() {
                push_out_capsule(&mut p, r, cap, &mut normal_acc, &mut max_pen, &mut hit);
            }
            for cap in self.own_body.upper.iter().flatten() {
                push_out_capsule(&mut p, r, cap, &mut normal_acc, &mut max_pen, &mut hit);
            }
        }

        if include_external {
            for cap in &self.external_capsules {
                push_out_capsule(&mut p, r, cap, &mut normal_acc, &mut max_pen, &mut hit);
            }
        }

        if include_planes {
            let base_extent = plane_extent.max(0.15);
            for plane in &self.world_planes {
                let n = plane.normal;
                if n.length_squared() < 0.5 {
                    continue;
                }
                let is_local_thin = plane.zone == TAIL_LOCAL_SURFACE_ZONE && n.z < 0.65;
                let extent = if is_local_thin {
                    base_extent.min(0.26).max(0.14)
                } else {
                    base_extent
                };
                let min_signed = if is_local_thin { -0.09 } else { -0.32 };
                let inner = extent * 0.72;
                let rel = p - plane.point;
                let signed_d = rel.dot(n);
                if signed_d >= r || signed_d < min_signed {
                    continue;
                }
                let tang_d = (rel - n * signed_d).length();
                if tang_d >= extent {
                    continue;
                }
                let fade = if tang_d <= inner {
                    1.0
                } else {
                    1.0 - ((tang_d - inner) / (extent - inner)).clamp(0.0, 1.0)
                };
                let pen = (r - signed_d) * fade;
                if pen > 1e-5 {
                    p += n * pen;
                    normal_acc += n * pen;
                    max_pen = max_pen.max(pen);
                    hit = true;
                }
            }
        }

        CollisionResolve {
            position: p,
            hit,
            normal: normal_acc.normalize_or_zero(),
            max_penetration: max_pen,
        }
    }
}

fn push_out_capsule(
    p: &mut Vec3,
    r: f32,
    cap: &LimbCapsule,
    normal_acc: &mut Vec3,
    max_pen: &mut f32,
    hit: &mut bool,
) {
    let (cp, cap_r) = closest_point_on_capsule(*p, cap);
    let min_d = cap_r + r;
    let diff = *p - cp;
    let d2 = diff.length_squared();
    if d2 < min_d * min_d {
        let (n, d) = if d2 > 1e-10 {
            let d = d2.sqrt();
            (diff / d, d)
        } else {
            (Vec3::NEG_X, 0.0)
        };
        let pen = min_d - d;
        *p += n * pen;
        *normal_acc += n * pen.max(1e-4);
        *max_pen = (*max_pen).max(pen);
        *hit = true;
    }
}

/// Closest point and linearly interpolated radius on a tapered capsule.
pub fn closest_point_on_capsule(p: Vec3, cap: &LimbCapsule) -> (Vec3, f32) {
    let ab = cap.b - cap.a;
    let len2 = ab.length_squared();
    if len2 <= 1e-8 {
        return (cap.a, cap.radius_a.max(cap.radius_b).max(0.0));
    }
    let t = ((p - cap.a).dot(ab) / len2).clamp(0.0, 1.0);
    let cp = cap.a + ab * t;
    let r = (cap.radius_a + (cap.radius_b - cap.radius_a) * t).max(0.0);
    (cp, r)
}

/// Conservative object-space AABB half-extents enclosing a world-space sphere of `radius_world`.
#[inline]
pub fn local_search_extents(inv: Mat4, radius_world: f32) -> Vec3 {
    let r0 = Vec3::new(inv.x_axis.x, inv.y_axis.x, inv.z_axis.x).length();
    let r1 = Vec3::new(inv.x_axis.y, inv.y_axis.y, inv.z_axis.y).length();
    let r2 = Vec3::new(inv.x_axis.z, inv.y_axis.z, inv.z_axis.z).length();
    Vec3::new(r0, r1, r2) * radius_world
}

/// Analytical surface point and outward normal in object space (box or ellipsoid), including interior samples.
pub fn primitive_surface(p: Vec3, half: Vec3, round: bool) -> (Vec3, Vec3) {
    let safe_half = half.max(Vec3::splat(1e-4));
    let margin = safe_half - p.abs();
    let axis = if margin.x <= margin.y && margin.x <= margin.z {
        Vec3::X * if p.x >= 0.0 { 1.0 } else { -1.0 }
    } else if margin.y <= margin.z {
        Vec3::Y * if p.y >= 0.0 { 1.0 } else { -1.0 }
    } else {
        Vec3::Z * if p.z >= 0.0 { 1.0 } else { -1.0 }
    };
    if round {
        let point = (p / safe_half).normalize_or(axis) * safe_half;
        return (point, (point / (safe_half * safe_half)).normalize_or(axis));
    }
    if margin.min_element() >= 0.0 {
        return (p + axis * margin.min_element(), axis);
    }
    let point = p.clamp(-safe_half, safe_half);
    (point, (p - point).normalize_or(axis))
}

/// Exact closest point on triangle `(a, b, c)` to `p` (Ericson, Real-Time Collision Detection 5.1.5).
#[inline]
pub fn closest_point_on_triangle(p: Vec3, a: Vec3, b: Vec3, c: Vec3) -> Vec3 {
    let ab = b - a;
    let ac = c - a;
    let ap = p - a;
    let d1 = ab.dot(ap);
    let d2 = ac.dot(ap);
    if d1 <= 0.0 && d2 <= 0.0 {
        return a;
    }

    let bp = p - b;
    let d3 = ab.dot(bp);
    let d4 = ac.dot(bp);
    if d3 >= 0.0 && d4 <= d3 {
        return b;
    }

    let vc = d1 * d4 - d3 * d2;
    if vc <= 0.0 && d1 >= 0.0 && d3 <= 0.0 {
        let v = d1 / (d1 - d3);
        return a + ab * v;
    }

    let cp = p - c;
    let d5 = ab.dot(cp);
    let d6 = ac.dot(cp);
    if d6 >= 0.0 && d5 <= d6 {
        return c;
    }

    let vb = d5 * d2 - d1 * d6;
    if vb <= 0.0 && d2 >= 0.0 && d6 <= 0.0 {
        let w = d2 / (d2 - d6);
        return a + ac * w;
    }

    let va = d3 * d6 - d5 * d4;
    if va <= 0.0 && (d4 - d3) >= 0.0 && (d5 - d6) >= 0.0 {
        let bc = c - b;
        let w = (d4 - d3) / ((d4 - d3) + (d5 - d6));
        return b + bc * w;
    }

    let denom = 1.0 / (va + vb + vc);
    let v = vb * denom;
    let w = vc * denom;
    a + ab * v + ac * w
}

/// Resolve outward contact normal from closest triangle point `cp_w` and face normal `tri_n_w`,
/// using interior anatomical anchor `core_w` to distinguish closed-prim penetration from thin-sheet backfaces.
#[inline]
pub fn resolve_surface_normal(probe_w: Vec3, core_w: Vec3, cp_w: Vec3, tri_n_w: Vec3) -> Vec3 {
    let delta = probe_w - cp_w;
    let dist = delta.length();
    if dist <= 1e-5 {
        return if (core_w - cp_w).dot(tri_n_w) < -1e-4 {
            -tri_n_w
        } else {
            tri_n_w
        };
    }
    let radial = delta / dist;
    if delta.dot(tri_n_w) >= 0.0 {
        radial
    } else if (core_w - cp_w).dot(tri_n_w) > 0.005 {
        tri_n_w
    } else {
        radial
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capsule_push_out_respects_tapered_radius() {
        let mut bank = AvatarColliderBank::default();
        bank.own_body.thighs[0] = Some(LimbCapsule {
            a: Vec3::new(0.0, 0.0, 0.0),
            b: Vec3::new(0.0, 0.0, 1.0),
            radius_a: 0.10,
            radius_b: 0.05,
            ..Default::default()
        });

        let res = bank.resolve_sphere(Vec3::new(0.05, 0.0, 0.5), 0.02, true, false, false, 0.5);
        assert!(res.hit);
        assert!((res.position.x - 0.095).abs() < 1e-4, "got x={}", res.position.x);
        assert!((res.normal.x - 1.0).abs() < 1e-4);
    }

    #[test]
    fn bounded_plane_pushes_inside_extent_and_ignores_distant_points() {
        let mut bank = AvatarColliderBank::default();
        bank.push_plane_dedup(ContactPlane {
            point: Vec3::new(0.0, 0.0, 0.0),
            normal: Vec3::Z,
            velocity: Vec3::ZERO,
            zone: 2,
        });

        let near = bank.resolve_sphere(Vec3::new(0.10, 0.0, -0.02), 0.03, false, false, true, 0.55);
        assert!(near.hit);
        assert!((near.position.z - 0.03).abs() < 1e-4, "got z={}", near.position.z);

        let far = bank.resolve_sphere(Vec3::new(0.90, 0.0, -0.02), 0.03, false, false, true, 0.55);
        assert!(!far.hit);
        assert!((far.position.z - (-0.02)).abs() < 1e-6);
    }

    #[test]
    fn plane_dedup_coalesces_coplanar_nearby_hits() {
        let mut bank = AvatarColliderBank::default();
        bank.push_plane_dedup(ContactPlane {
            point: Vec3::new(0.0, 0.0, 0.0),
            normal: Vec3::Z,
            velocity: Vec3::ZERO,
            zone: 0,
        });
        bank.push_plane_dedup(ContactPlane {
            point: Vec3::new(0.08, 0.04, 0.004),
            normal: Vec3::new(0.01, 0.0, 0.9999).normalize(),
            velocity: Vec3::ZERO,
            zone: 1,
        });
        assert_eq!(bank.world_planes.len(), 1);
    }

    #[test]
    fn closest_point_on_triangle_handles_faces_edges_and_vertices() {
        let a = Vec3::new(0.0, 0.0, 0.0);
        let b = Vec3::new(1.0, 0.0, 0.0);
        let c = Vec3::new(0.0, 1.0, 0.0);

        let on_face = closest_point_on_triangle(Vec3::new(0.25, 0.25, 0.40), a, b, c);
        assert!((on_face - Vec3::new(0.25, 0.25, 0.0)).length() < 1e-5);

        let on_vertex = closest_point_on_triangle(Vec3::new(-0.30, -0.40, 0.10), a, b, c);
        assert!((on_vertex - a).length() < 1e-5);

        let on_hypotenuse = closest_point_on_triangle(Vec3::new(1.0, 1.0, 0.0), a, b, c);
        assert!((on_hypotenuse - Vec3::new(0.5, 0.5, 0.0)).length() < 1e-5);
    }

    #[test]
    fn oblique_surface_normal_repels_both_sides_of_sheet_and_pushes_out_of_closed_box() {
        let n_oblique = Vec3::new(0.70710677, 0.70710677, 0.0).normalize();
        let cp = Vec3::ZERO;

        // Front side of oblique sheet -> repels along +n_oblique.
        let front_n = resolve_surface_normal(n_oblique * 0.04, n_oblique * 0.15, cp, n_oblique);
        assert!(front_n.dot(n_oblique) > 0.999);

        // Back side of single-sheet wall (both probe and bone core on back side) -> repels along -n_oblique.
        let back_n = resolve_surface_normal(-n_oblique * 0.04, -n_oblique * 0.15, cp, n_oblique);
        assert!(back_n.dot(-n_oblique) > 0.999);

        // Closed seat box where butt probe penetrated 2 cm below top +Z face while pelvis core is above +Z face -> pushes +Z!
        let seat_n = resolve_surface_normal(Vec3::new(0.0, 0.0, -0.02), Vec3::new(0.0, 0.0, 0.08), cp, Vec3::Z);
        assert!((seat_n - Vec3::Z).length() < 1e-5);
    }

    #[test]
    fn localized_tail_vertical_plane_ignores_tail_curled_far_behind_thin_backrest() {
        let mut bank = AvatarColliderBank::default();
        bank.push_plane_dedup(ContactPlane {
            point: Vec3::new(-0.15, 0.0, 1.0),
            normal: Vec3::X,
            velocity: Vec3::ZERO,
            zone: TAIL_LOCAL_SURFACE_ZONE,
        });
        // Tail segment 16 cm behind the front face of a thin chair backrest must not get sucked forward.
        let behind = bank.resolve_sphere(Vec3::new(-0.31, 0.0, 1.0), 0.03, false, false, true, 0.55);
        assert!(!behind.hit);
    }
}

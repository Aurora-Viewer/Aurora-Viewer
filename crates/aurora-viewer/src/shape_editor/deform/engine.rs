// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   llcharacter/lljoint.cpp, llcharacter/lljoint.h
//     Copyright (C) 2010-2017, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.
// The Advanced Deformation feature was designed by novamcdowell (McDowells),
// Copyright (C) 2026, contributed by the author under GPL-3.0-or-later.

//! From the Advanced slider values to joint position overrides.
//!
//! An override *replaces* a joint's position (LLJoint::setPosition with
//! attachment overrides, as `scene/joint_overrides.rs` ports it), so each
//! override is the joint's position under the shape being saved plus the
//! Advanced offset: the deformer is made for that shape. Positions are
//! local, relative to the parent joint, in the skeleton file's frame, so a
//! parent's move carries its children once and only once.

use super::{
    Values,
    catalog::{self, Axis},
};
use crate::scene::anim::Rig;
use glam::{Quat, Vec3};

/// LLJoint::aboveJointPosThreshold: viewers ignore an override within
/// 0.1 mm of the skeleton file's position.
pub const VIEWER_THRESHOLD: f32 = 0.0001;
/// How far a deliberate override is pushed past that threshold.
const PAST_THRESHOLD: f32 = 0.0002;
/// Offsets smaller than this are no change at all (float noise).
const NOISE: f32 = 0.000_01;
/// The longest a bone may become, and the shortest, against the shape's.
pub const MAX_STRETCH: f32 = 2.5;
pub const MIN_STRETCH: f32 = 0.3;
/// The farthest one joint may move from the shape's position (m).
pub const MAX_OFFSET: f32 = 0.35;
/// LL_MAX_JOINTS_PER_MESH_OBJECT (indra/llcharacter/lljoint.h).
pub const MAX_JOINTS: usize = 110;

/// The joints a deformer overrides: rig index and local position, parents
/// before children.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Resolved {
    pub joints: Vec<(usize, Vec3)>,
    /// Joints whose offset was cut back to a safe value.
    pub clamped: usize,
}

impl Resolved {
    pub fn is_empty(&self) -> bool {
        self.joints.is_empty()
    }
}

/// The base a deformer is computed against: the shape's joint positions and
/// scales (`ShapeParams::shape`).
pub struct Base<'a> {
    pub local_pos: &'a [Vec3],
    pub scale: &'a [Vec3],
}

/// Rest world rotation of every joint (the skeleton file's rotations).
fn rest_rotations(rig: &Rig) -> Vec<Quat> {
    let mut world = vec![Quat::IDENTITY; rig.len()];
    for &j in &rig.order {
        world[j] = match rig.parent[j] {
            Some(p) => (world[p] * rig.local_rot[j]).normalize(),
            None => rig.local_rot[j],
        };
    }
    world
}

/// Which side of the midline a joint sits on in the rest pose (+1 left,
/// -1 right, 0 centre).
fn side_sign(rig: &Rig, joint: usize) -> f32 {
    let y = rig.default_world_inv[joint].inverse().w_axis.y;
    if y > 0.0005 {
        1.0
    } else if y < -0.0005 {
        -1.0
    } else {
        0.0
    }
}

/// The joints `taken` (overridden by another worn mesh, such as a mesh
/// body's own rigging) and their mirrors, by rig index: a pair is avoided
/// on both sides, so that left and right keep looking alike.
fn blocked_joints(rig: &Rig, taken: &[usize]) -> Vec<bool> {
    let mut blocked = vec![false; rig.len()];
    for &joint in taken {
        let Some(flag) = blocked.get_mut(joint) else { continue };
        *flag = true;
        if let Some(&mirror) = rig
            .canonical_names
            .get(joint)
            .and_then(|n| catalog::mirror(n))
            .and_then(|m| rig.names.get(&m))
        {
            blocked[mirror] = true;
        }
    }
    blocked
}

/// The joint that carries a blocked limb bone's move instead: the nearest
/// free bone above it in the same limb, which moves it and everything
/// under it the same way (a longer leg stretched at the hip when the body
/// holds the knee). Only the main bones of the arms and legs: None for a
/// collision volume, a finger, a midline bone or a limb with no free bone
/// above (the move is then kept on the joint itself).
fn stand_in(rig: &Rig, joint: usize, blocked: &[bool]) -> Option<usize> {
    const LIMB: [&str; 8] = ["mShoulder", "mElbow", "mWrist", "mHip", "mKnee", "mAnkle", "mFoot", "mToe"];
    let limb = |j: usize| {
        rig.canonical_names.get(j).is_some_and(|n| {
            let n = n.strip_suffix("Left").or_else(|| n.strip_suffix("Right")).unwrap_or("");
            LIMB.contains(&n)
        })
    };
    if !limb(joint) {
        return None;
    }
    let mut at = rig.parent[joint];
    while let Some(p) = at {
        if !limb(p) {
            return None;
        }
        if !blocked[p] {
            return Some(p);
        }
        at = rig.parent[p];
    }
    None
}

/// The local offset of every joint the values move, before limits.
pub fn offsets(rig: &Rig, base: &Base, values: &Values) -> Vec<Vec3> {
    offsets_avoiding(rig, base, values, &[])
}

/// `offsets`, the joints `taken` by other worn meshes avoided where a
/// stand-in exists (`stand_in`). When two worn meshes override one joint,
/// every viewer keeps the one whose mesh asset id is the largest
/// (LLVector3OverrideMap::findActiveOverride, indra/llcharacter/lljoint.cpp;
/// `scene/joint_overrides.rs`): a deformer whose random id loses would move
/// one leg and not the other. An Aurora difference, quietly, at the
/// author's request (2026-12-04).
pub fn offsets_avoiding(rig: &Rig, base: &Base, values: &Values, taken: &[usize]) -> Vec<Vec3> {
    let rotations = rest_rotations(rig);
    let blocked = blocked_joints(rig, taken);
    let mut delta = vec![Vec3::ZERO; rig.len()];
    let safe = |s: f32| if s.abs() > 1e-4 { s } else { 1.0 };
    // a world offset in the parent's frame of `joint`, undoing the parent's
    // scale that world_with applies to a child's position
    let to_local = |joint: usize, world: Vec3| {
        let (parent_rot, parent_scale) = match rig.parent[joint] {
            Some(p) => (rotations[p], base.scale.get(p).copied().unwrap_or(rig.scale[p])),
            None => (Quat::IDENTITY, Vec3::ONE),
        };
        (parent_rot.inverse() * world) / Vec3::new(safe(parent_scale.x), safe(parent_scale.y), safe(parent_scale.z))
    };
    for slider in catalog::SLIDERS {
        let Some(pair) = values.get(slider.id) else { continue };
        let sides: &[(usize, bool)] = if slider.sided { &[(0, false), (1, true)] } else { &[(0, false)] };
        for &(side, mirrored) in sides {
            let v = pair[side].clamp(-100.0, 100.0) / 100.0;
            if v == 0.0 || !v.is_finite() {
                continue;
            }
            for effect in slider.effects {
                let name = if mirrored {
                    match catalog::mirror(effect.joint) {
                        Some(name) => name,
                        None => continue,
                    }
                } else {
                    effect.joint.to_owned()
                };
                let Some(&joint) = rig.names.get(&name) else { continue };
                let local = base.local_pos.get(joint).copied().unwrap_or(rig.local_pos[joint]);
                let along = local * effect.amount * v;
                let world = match effect.axis {
                    Axis::Along => None,
                    Axis::X => Some(Vec3::X * effect.amount * v),
                    Axis::Z => Some(Vec3::Z * effect.amount * v),
                    Axis::Out => Some(Vec3::Y * side_sign(rig, joint) * effect.amount * v),
                };
                let stand_in = blocked[joint].then(|| stand_in(rig, joint, &blocked)).flatten();
                match (stand_in, world) {
                    (None, None) => delta[joint] += along,
                    (None, Some(world)) => delta[joint] += to_local(joint, world),
                    (Some(other), world) => {
                        // the same move in the world, carried by the stand-in
                        let world = world.unwrap_or_else(|| {
                            let (parent_rot, parent_scale) = match rig.parent[joint] {
                                Some(p) => (rotations[p], base.scale.get(p).copied().unwrap_or(rig.scale[p])),
                                None => (Quat::IDENTITY, Vec3::ONE),
                            };
                            parent_rot * (along * parent_scale)
                        });
                        delta[other] += to_local(other, world);
                    }
                }
            }
        }
    }
    delta
}

/// The overrides of `values` on the shape `base`, within the safe limits,
/// past the viewers' threshold, in parent-first order.
pub fn resolve(rig: &Rig, base: &Base, values: &Values) -> Resolved {
    resolve_avoiding(rig, base, values, &[])
}

/// `resolve`, the joints `taken` by other worn meshes avoided
/// (`offsets_avoiding`).
pub fn resolve_avoiding(rig: &Rig, base: &Base, values: &Values, taken: &[usize]) -> Resolved {
    let delta = offsets_avoiding(rig, base, values, taken);
    let mut out = Resolved::default();
    for &joint in &rig.order {
        let mut d = delta[joint];
        if joint == rig.pelvis || !d.is_finite() || d.length() <= NOISE {
            continue;
        }
        let shape = base.local_pos.get(joint).copied().unwrap_or(rig.local_pos[joint]);
        let mut clamped = false;
        if d.length() > MAX_OFFSET {
            d = d.normalize() * MAX_OFFSET;
            clamped = true;
        }
        let mut position = shape + d;
        let rest = shape.length();
        if rest > 0.001 {
            let length = position.length();
            let limited = length.clamp(rest * MIN_STRETCH, rest * MAX_STRETCH);
            if (limited - length).abs() > NOISE {
                position = if length > 1e-6 {
                    position * (limited / length)
                } else {
                    shape * MIN_STRETCH
                };
                clamped = true;
            }
        }
        // an override this close to the file's position would be dropped by
        // every viewer, leaving the shape's own offset: push it past
        let file = rig.local_pos[joint];
        if position.distance(file) <= VIEWER_THRESHOLD {
            let away = (position - file).try_normalize().or(d.try_normalize()).unwrap_or(Vec3::X);
            position = file + away * PAST_THRESHOLD;
        }
        out.clamped += usize::from(clamped);
        out.joints.push((joint, position));
    }
    if out.joints.len() > MAX_JOINTS {
        // keep the largest moves; the catalogue stays far below this
        let mut by_size: Vec<_> = out.joints.iter().map(|(j, p)| (*j, (*p - base.local_pos[*j]).length())).collect();
        by_size.sort_by(|a, b| b.1.total_cmp(&a.1));
        let keep: std::collections::HashSet<_> = by_size.iter().take(MAX_JOINTS).map(|(j, _)| *j).collect();
        out.clamped += out.joints.len() - MAX_JOINTS;
        out.joints.retain(|(j, _)| keep.contains(j));
    }
    out
}

/// Stable fingerprint of a deformer's content (the joints and positions it
/// will carry, to 0.05 mm): two configurations that produce the same asset
/// share one. FNV-1a, so it never changes between builds.
pub fn fingerprint(rig: &Rig, resolved: &Resolved) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    let mut feed = |bytes: &[u8]| {
        for b in bytes {
            hash ^= u64::from(*b);
            hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
        }
    };
    feed(b"aurora-deformer-1");
    for (joint, position) in &resolved.joints {
        feed(rig.canonical_names[*joint].as_bytes());
        for axis in position.to_array() {
            feed(&((axis * 20_000.0).round() as i64).to_le_bytes());
        }
    }
    format!("{hash:016x}")
}

/// Advanced values recovered from a deformer's overrides (a worn Aurora
/// deformer on a PC without the local record). The most specific sliders
/// (fewest joints) go first; each takes the least-squares share of what is
/// left of the offsets over its joints, which is then taken away, so no
/// offset is counted twice. When several sliders shared a joint the values
/// may land on other sliders than were used, but they make the same
/// deformer: the look stays exact.
pub fn recover(rig: &Rig, base: &Base, overrides: &[(usize, Vec3)]) -> Values {
    let mut residual = vec![Vec3::ZERO; rig.len()];
    for (joint, position) in overrides {
        if let Some(r) = residual.get_mut(*joint) {
            *r = *position - base.local_pos.get(*joint).copied().unwrap_or(rig.local_pos[*joint]);
        }
    }
    let mut order: Vec<_> = catalog::SLIDERS.iter().collect();
    order.sort_by_key(|s| s.effects.len());
    let mut values = Values::default();
    for slider in order {
        let sides: &[usize] = if slider.sided { &[0, 1] } else { &[0] };
        for &side in sides {
            let mut one = Values::default();
            one.set(slider.id, side, 100.0, false);
            let unit = offsets(rig, base, &one);
            let (dot, norm) = unit
                .iter()
                .zip(&residual)
                .fold((0.0, 0.0), |(d, n), (u, r)| (d + u.dot(*r), n + u.length_squared()));
            if norm < 1e-12 {
                continue;
            }
            let v = (dot / norm * 100.0).clamp(-100.0, 100.0).round();
            if v.abs() < 1.0 {
                continue;
            }
            for (r, u) in residual.iter_mut().zip(&unit) {
                *r -= *u * (v / 100.0);
            }
            values.set(slider.id, side, v, false);
        }
    }
    values
}

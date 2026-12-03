// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   llcharacter/lljoint.cpp, newview/llvoavatar.cpp
//     Copyright (C) 2010-2017, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.
// The Advanced Deformation feature was designed by novamcdowell (McDowells),
// Copyright (C) 2026, contributed by the author under GPL-3.0-or-later.

//! Other worn attachments that move the same joints as the deformer.
//!
//! Several rigged attachments may override one joint; every viewer keeps
//! the override of the mesh asset with the highest id (LLVector3OverrideMap,
//! as `scene/joint_overrides.rs` ports it). Aurora cannot choose that id, so
//! it only tells the user, and never takes the other attachment off.

use aurora_assets::SkinInfo;
use glam::Vec3;
use std::sync::Arc;
use uuid::Uuid;

use super::engine::{self, Base};
use crate::scene::anim::Rig;

/// The joints of `ours` that another worn mesh overrides too.
pub fn shared_joints(rig: &Rig, ours: &[(usize, Vec3)], others: &[(Uuid, Arc<SkinInfo>)]) -> Vec<usize> {
    let mut shared = Vec::new();
    for (_, skin) in others {
        for (joint, _) in super::mesh::overrides_of(rig, skin) {
            if ours.iter().any(|(j, _)| *j == joint) && !shared.contains(&joint) {
                shared.push(joint);
            }
        }
    }
    shared.sort_unstable();
    shared
}

/// The skins of the rigged meshes our avatar wears, except the meshes in
/// `skip` (our own deformers).
/// The joints any of `others` overrides, by rig index, sorted.
pub fn taken_joints(rig: &Rig, others: &[(Uuid, Arc<SkinInfo>)]) -> Vec<usize> {
    let mut taken: Vec<usize> = others
        .iter()
        .flat_map(|(_, skin)| super::mesh::overrides_of(rig, skin))
        .map(|(joint, _)| joint)
        .collect();
    taken.sort_unstable();
    taken.dedup();
    taken
}

pub fn worn_skins(world: &crate::world::World, scene: &crate::scene::Scene, skip: &[Uuid]) -> Vec<(Uuid, Arc<SkinInfo>)> {
    let Some(agent) = world.objects.index_of_uuid(&world.agent_id) else {
        return Vec::new();
    };
    let mut skins = Vec::new();
    for i in crate::scene::animesh::members(&world.objects, agent) {
        let Some(object) = world.objects.get(i) else { continue };
        if !object.visual_volume().is_mesh() {
            continue;
        }
        let Some(sculpt) = object.visual_volume().sculpt else { continue };
        if skip.contains(&sculpt.texture) || skins.iter().any(|(id, _)| *id == sculpt.texture) {
            continue;
        }
        if let Some(skin) = scene.meshes.meta(&sculpt.texture).and_then(|m| m.skin)
            && !skin.alt_inverse_bind.is_empty()
        {
            skins.push((sculpt.texture, skin));
        }
    }
    skins
}

/// The mesh assets of the worn attachments made from these items.
/// The rig joints the worn rigged meshes are bound to (any of them, with
/// or without joint positions), our deformers in `skip` left out. None when
/// no rigged mesh is worn (or none has loaded yet): the system body then.
pub fn bound_joints(world: &crate::world::World, scene: &crate::scene::Scene, skip: &[Uuid]) -> Option<Vec<usize>> {
    let agent = world.objects.index_of_uuid(&world.agent_id)?;
    let rig = &world.avatar_lib.rig;
    let mut joints = Vec::new();
    let mut any = false;
    for i in crate::scene::animesh::members(&world.objects, agent) {
        let Some(object) = world.objects.get(i) else { continue };
        let Some(sculpt) = object.visual_volume().sculpt.filter(|_| object.visual_volume().is_mesh()) else {
            continue;
        };
        if skip.contains(&sculpt.texture) {
            continue;
        }
        let Some(skin) = scene.meshes.meta(&sculpt.texture).and_then(|m| m.skin) else {
            continue;
        };
        any = true;
        for name in &skin.joint_names {
            if let Some(&j) = rig.names.get(name.as_str())
                && !joints.contains(&j)
            {
                joints.push(j);
            }
        }
    }
    any.then_some(joints)
}

/// The Advanced sliders the worn meshes do not follow: no joint they move,
/// nor any joint under it, has a mesh bound to it (a joint's position moves
/// what hangs under it too). A joint the rig does not know counts as
/// followed: nothing is greyed out on a guess.
pub fn ignored_sliders(rig: &Rig, bound: &[usize]) -> Vec<&'static str> {
    // a joint is reached when it or a joint under it is bound
    let mut reached = vec![false; rig.len()];
    for &j in bound {
        let mut at = Some(j);
        while let Some(i) = at {
            if reached.get(i).copied().unwrap_or(true) {
                break;
            }
            reached[i] = true;
            at = rig.parent.get(i).copied().flatten();
        }
    }
    super::catalog::SLIDERS
        .iter()
        .filter(|slider| {
            slider
                .effects
                .iter()
                .all(|e| rig.names.get(e.joint).is_some_and(|&j| !reached.get(j).copied().unwrap_or(true)))
        })
        .map(|slider| slider.id)
        .collect()
}

pub fn worn_meshes(world: &crate::world::World, items: &[Uuid]) -> Vec<Uuid> {
    let mut meshes = Vec::new();
    for item in items {
        let Some(root) = world.worn_attachment(item) else { continue };
        for i in crate::scene::animesh::members(&world.objects, root) {
            if let Some(sculpt) = world.objects.get(i).and_then(|o| o.visual_volume().sculpt)
                && !meshes.contains(&sculpt.texture)
            {
                meshes.push(sculpt.texture);
            }
        }
    }
    meshes
}

/// A line for the log about another worn mesh's overrides: every joint it
/// moves against this shape (mm, forward / left / up, largest first), and
/// the Advanced values that come closest to it. Only read: it helps tune
/// the sliders against body deformers people wear, nothing is kept.
pub fn describe(rig: &Rig, base: &Base, skin: &SkinInfo) -> Option<String> {
    // the pelvis is left out: a deformer never moves it, and meshes carry
    // their own placement there
    let overrides: Vec<_> = super::mesh::overrides_of(rig, skin)
        .into_iter()
        .filter(|(j, _)| *j != rig.pelvis)
        .collect();
    if overrides.is_empty() {
        return None;
    }
    let mut moves: Vec<(usize, Vec3)> = overrides
        .iter()
        .map(|(j, p)| (*j, *p - base.local_pos.get(*j).copied().unwrap_or(rig.local_pos[*j])))
        .collect();
    moves.sort_by(|a, b| b.1.length().total_cmp(&a.1.length()));
    let joints: Vec<String> = moves
        .iter()
        .map(|(j, d)| {
            let mm = *d * 1000.0;
            format!("{} ({:+.1}, {:+.1}, {:+.1})", rig.canonical_names[*j], mm.x, mm.y, mm.z)
        })
        .collect();
    let values = engine::recover(rig, base, &overrides);
    let mut close: Vec<String> = values
        .iter()
        .map(|(id, [l, r])| {
            if l == r {
                format!("{id} {l:.0}")
            } else {
                format!("{id} {l:.0}/{r:.0}")
            }
        })
        .collect();
    if close.is_empty() {
        close.push("none".into());
    }
    Some(format!(
        "{} joints moved, in mm: {}; closest Advanced values: {}",
        overrides.len(),
        joints.join(", "),
        close.join(", ")
    ))
}

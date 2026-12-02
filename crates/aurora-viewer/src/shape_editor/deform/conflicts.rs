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

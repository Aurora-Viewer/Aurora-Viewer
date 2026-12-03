// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/llvoavatar.cpp, newview/llvoavatar.h, llcharacter/lljoint.cpp
//     Copyright (C) 2010-2017, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.
// The Advanced Deformation feature was designed by novamcdowell (McDowells),
// Copyright (C) 2026, contributed by the author under GPL-3.0-or-later.

//! Advanced Deformation: the Shape Studio's sliders beyond the shape's
//! limits, saved as a regular wearable body deformer.
//!
//! A deformer is an invisible rigged mesh whose skin carries joint position
//! overrides; every viewer applies them to the avatar wearing it
//! (LLVOAvatar::addAttachmentOverridesForObject). Aurora computes the
//! overrides (`engine`), builds and checks the mesh (`mesh`), asks the
//! regular mesh upload for its real fee and uploads it on the user's yes,
//! then wears it next to what is worn and takes off only its own previous
//! deformer (`save`). The local preview shows the overrides read back from
//! that very asset, through the same joint override code as worn meshes
//! (`scene/joint_overrides.rs`). Nothing Aurora-only is written anywhere:
//! the deformer is ordinary content, its overrides standard data
//! (AGENTS.md, "No data of our own in shared places").
//!
//! - `catalog`: the sliders and the joints each one moves;
//! - `engine`: values → overrides, limits, fingerprint, recovery;
//! - `mesh`: the deformer mesh, its asset, its upload request;
//! - `save`: the save's steps, as a state machine driven by the replies;
//! - `store`: the per-account record (values, deformers, on / off);
//! - `conflicts`: other worn attachments moving the same joints.

pub mod catalog;
pub mod conflicts;
pub mod demo_body;
pub mod engine;
pub mod mesh;
pub mod save;
pub mod session;
pub mod store;
#[cfg(test)]
mod tests;

use aurora_assets::SkinInfo;
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, sync::Arc};
use uuid::Uuid;

/// Slider values, −100..100, 0 neutral: `[left or centre, right]` by slider
/// id. A slider with no entry is neutral.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Values(BTreeMap<String, [f32; 2]>);

impl Values {
    pub fn get(&self, id: &str) -> Option<[f32; 2]> {
        self.0.get(id).copied()
    }

    pub fn value(&self, id: &str, side: usize) -> f32 {
        self.get(id).map_or(0.0, |pair| pair[side.min(1)])
    }

    /// Sets a slider. A centre slider, or a sided one with symmetry on,
    /// moves both sides together.
    pub fn set(&mut self, id: &str, side: usize, value: f32, symmetric: bool) {
        let value = if value.is_finite() { value.clamp(-100.0, 100.0) } else { 0.0 };
        let sided = catalog::find(id).is_some_and(|s| s.sided);
        let mut pair = self.get(id).unwrap_or([0.0; 2]);
        if !sided || symmetric {
            pair = [value; 2];
        } else {
            pair[side.min(1)] = value;
        }
        if pair == [0.0; 2] {
            self.0.remove(id);
        } else {
            self.0.insert(id.to_owned(), pair);
        }
    }

    pub fn reset(&mut self, ids: &[&str]) {
        for id in ids {
            self.0.remove(*id);
        }
    }

    pub fn clear(&mut self) {
        self.0.clear();
    }

    /// The non-neutral sliders, by id.
    pub fn iter(&self) -> impl Iterator<Item = (&str, [f32; 2])> {
        self.0.iter().map(|(id, pair)| (id.as_str(), *pair))
    }

    pub fn is_neutral(&self) -> bool {
        self.0.values().all(|pair| *pair == [0.0; 2])
    }

    /// Whether a sided slider has different left and right values.
    pub fn asymmetric(&self, id: &str) -> bool {
        self.get(id).is_some_and(|[l, r]| l != r)
    }

    /// Only the sliders the catalogue knows (an older file, a removed one).
    pub fn known(mut self) -> Self {
        self.0
            .retain(|id, pair| catalog::find(id).is_some() && pair.iter().all(|v| v.is_finite()));
        for pair in self.0.values_mut() {
            *pair = pair.map(|v| v.clamp(-100.0, 100.0));
        }
        self
    }
}

/// What the scene shows on our avatar while the Studio previews: the skin of
/// the deformer being edited (None: no Advanced Deformation, as for Before),
/// the asset id it competes with other overrides under, and the worn Aurora
/// deformers it stands in for.
#[derive(Debug)]
pub struct Preview {
    pub skin: Option<Arc<SkinInfo>>,
    pub mesh: Uuid,
    pub hide: Vec<Uuid>,
    /// Content key: equal keys, equal preview.
    pub key: u64,
}

impl PartialEq for Preview {
    fn eq(&self, other: &Self) -> bool {
        self.key == other.key
    }
}

impl Preview {
    pub fn hides(&self, mesh: &Uuid) -> bool {
        self.hide.contains(mesh)
    }
}

/// The id the preview's overrides compete under before an upload gives the
/// real one: the worn deformer's when there is one, so a conflict looks as
/// it does now; else a fixed id (the real outcome depends on the id the
/// server will give, ANALYSE.md section 3).
pub const PREVIEW_MESH: Uuid = Uuid::from_u128(0x6175_726f_7261_2d64_6566_6f72_6d65_7200);

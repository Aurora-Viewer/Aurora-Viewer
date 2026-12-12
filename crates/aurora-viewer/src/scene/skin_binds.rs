// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/llmeshrepository.cpp, newview/llmeshrepository.h
//     Copyright (C) 2010-2014, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Skin bindings sent to the GPU: one range of `SkinBind` per skinned mesh
//! (inverse bind matrix + palette joint of each mesh joint), referenced by
//! `DrawRecord::flags[2]`. The default skeleton comes first (system avatar),
//! then the rigged meshes by asset id.
//!
//! A mesh's range is given back when its last geometry is freed and taken
//! again by the next meshes, as LLMeshRepository::notifyLoadedMeshes erases
//! the skin info nothing refers to any more (indra/newview/llmeshrepository.cpp):
//! the list used to grow with every rigged mesh met until the viewer closed.

use super::anim::Rig;
use aurora_render::SkinBind;
use aurora_render::arena::RangeAllocator;
use glam::Mat4;
use std::collections::HashMap;
use std::ops::Range;
use uuid::Uuid;

#[derive(Default)]
pub(super) struct SkinBinds {
    /// As on the GPU; the entries of a freed range keep their old values
    /// until a mesh takes them (no record refers to them).
    list: Vec<SkinBind>,
    /// (first binding, count) of each rigged mesh.
    ranges: HashMap<Uuid, (u32, u32)>,
    cards: HashMap<super::GeomKey, HairCardRange>,
    // A mesh can also be rezzed independently of the wearer. Keep the
    // animation-only view separate from its normal skin bindings.
    pelvic: HashMap<Uuid, (u32, u32)>,
    /// Per-avatar 32-slice packed body collision surface map range (`base`).
    body_maps: HashMap<Uuid, u32>,
    // Two slots for the one local wearer. Motion vectors must still see
    // the surface referenced by the previous palette.
    live_slots: Option<[u32; 2]>,
    /// Free ranges of `list` (its capacity is the list's length).
    free: Option<RangeAllocator>,
    /// Ranges of `list` not sent to the GPU yet.
    dirty: Vec<Range<usize>>,
}

struct HairCardRange {
    base: u32,
    len: u32,
    // First packed response block (one-based) for each material face.
    faces: Vec<u32>,
}

// Some pelvic accessories use Bento tail joints for their own animations.
// Preserve those authored transforms, including the fitted collision volumes,
// before secondary physics edits the shared palette. Never overlap real joints.
const PELVIC_JOINTS: [&str; aurora_render::AVATAR_PELVIC_MATRICES as usize] = [
    "mTail1", "mTail2", "mTail3", "mTail4", "mTail5", "mTail6", "BELLY", "BUTT", "PELVIS",
];
const PELVIC_BASE: usize = super::anim::AVATAR_PELVIC_POSE;

pub(super) fn save_pelvic_pose(rig: &Rig, palette: &mut [[[f32; 4]; 4]]) {
    if palette.len() >= PELVIC_BASE + PELVIC_JOINTS.len() {
        for (i, name) in PELVIC_JOINTS.iter().enumerate() {
            if let Some(&j) = rig.names.get(*name) {
                palette[PELVIC_BASE + i] = palette[j];
            }
        }
    }
}

/// Test only weighted joints and bounds, in the neutral pelvis frame.
/// Attachment point and gender alone cannot distinguish an accessory from
/// a full body, trousers, a skirt or an actual tail.
pub(super) fn pelvic_accessory(rig: &Rig, skin: &aurora_assets::SkinInfo, bounds: &[super::animesh::JointBounds]) -> bool {
    if bounds.is_empty() || rig.len() == 0 {
        return false;
    }
    let pelvis = rig.default_world_inv[rig.pelvis];
    let mut lo = glam::Vec3::splat(f32::MAX);
    let mut hi = -lo;
    let mut pelvic = false;
    for b in bounds {
        let k = b.joint as usize;
        let (Some(name), Some(&inv)) = (skin.joint_names.get(k), skin.inverse_bind.get(k)) else {
            return false;
        };
        let (j, ib) = rig.skin_bind(name, inv);
        let canonical = rig.canonical_names[j].as_str();
        let anchor = matches!(canonical, "mPelvis" | "mGroin" | "Pelvis" | "Groin" | "Tail Base" | "Tail Tip");
        pelvic |= anchor || PELVIC_JOINTS.contains(&canonical);
        if !anchor
            && !matches!(
                canonical,
                "mTorso" | "mSpine1" | "mSpine2" | "mHipLeft" | "mHipRight" | "L_UPPER_LEG" | "R_UPPER_LEG"
            )
            && !PELVIC_JOINTS.contains(&canonical)
        {
            return false;
        }
        // JointBounds already include the mesh bind shape.
        let m = pelvis * rig.default_world_inv[j].inverse() * ib;
        if !m.is_finite() || !b.min.is_finite() || !b.max.is_finite() {
            return false;
        }
        let center = m.transform_point3((b.min + b.max) * 0.5);
        let ext = glam::Mat3::from_mat4(m).abs() * ((b.max - b.min) * 0.5);
        lo = lo.min(center - ext);
        hi = hi.max(center + ext);
    }
    pelvic
        && lo.x > -0.055
        && hi.x > 0.045
        && lo.x + hi.x > 0.055
        && lo.y > -0.135
        && hi.y < 0.135
        && (hi.y - lo.y) < 0.20
        && lo.z > -0.44
        && hi.z < 0.105
        && lo.z < -0.015
}

impl SkinBinds {
    pub(super) fn hair_cards(&mut self, key: super::GeomKey, geom: &super::GpuGeom, rig: &Rig) -> &[u32] {
        if !self.cards.contains_key(&key) {
            self.system(rig);
            let responses = super::hair_physics::hair_card_responses(&geom.pick_faces);
            // Each float holds three exact bytes. A block holds 48 vertex responses.
            let len = responses.iter().map(|face| face.len().div_ceil(48) as u32).sum();
            let base = if len == 0 { 0 } else { self.alloc(len) };
            let mut next = base;
            let mut faces = Vec::with_capacity(responses.len());
            for face in responses {
                faces.push(if face.is_empty() { 0 } else { next + 1 });
                for block in face.chunks(48) {
                    for (i, bytes) in block.chunks(3).enumerate() {
                        let word = bytes.iter().enumerate().fold(0u32, |w, (j, b)| w | (u32::from(*b) << (8 * j)));
                        self.list[next as usize].inverse_bind[i / 4][i % 4] = word as f32;
                    }
                    next += 1;
                }
            }
            self.mark(base as usize..next as usize);
            self.cards.insert(key, HairCardRange { base, len, faces });
        }
        &self.cards[&key].faces
    }

    pub(super) fn release_hair_cards(&mut self, key: &super::GeomKey) {
        if let Some(range) = self.cards.remove(key)
            && range.len != 0
            && let Some(free) = &mut self.free
        {
            free.free(range.base, range.len);
        }
    }

    /// Upload or update in-place the 32-slice packed body collision surface map
    /// for `owner`, returning its base index in `skin_binds`.
    pub(super) fn set_body_map(&mut self, owner: Uuid, binds: &[SkinBind; super::hair_chest::BODY_MAP_SLICES], rig: &Rig) -> u32 {
        self.system(rig);
        let len = super::hair_chest::BODY_MAP_SLICES as u32;
        let base = if let Some(&existing) = self.body_maps.get(&owner) {
            existing
        } else {
            let b = self.alloc(len);
            self.body_maps.insert(owner, b);
            b
        };
        let start = base as usize;
        let end = start + super::hair_chest::BODY_MAP_SLICES;
        self.list[start..end].copy_from_slice(binds);
        self.mark(start..end);
        base
    }

    pub(super) fn write_live_surface(&mut self, surface: &super::hair_live::Surface, rig: &Rig) -> u32 {
        self.system(rig);
        let len = super::hair_live::BLOCKS as u32;
        let [base, other] = self.live_slots.unwrap_or_else(|| {
            let base = self.alloc(2 * len);
            [base, base + len]
        });
        let range = base as usize..(base + len) as usize;
        self.list[range.clone()].copy_from_slice(&surface.packed);
        self.mark(range);
        self.live_slots = Some([other, base]);
        base + 1
    }

    /// Existing base index of an avatar's body collision surface map, if allocated.
    pub(super) fn body_map_base(&self, owner: &Uuid) -> Option<u32> {
        self.body_maps.get(owner).copied()
    }

    /// Release any per-avatar body surface map ranges for avatars no longer present.
    pub(super) fn retain_body_maps(&mut self, mut keep: impl FnMut(&Uuid) -> bool) {
        let len = super::hair_chest::BODY_MAP_SLICES as u32;
        let free = &mut self.free;
        self.body_maps.retain(|owner, &mut base| {
            if keep(owner) {
                true
            } else {
                if let Some(alloc) = free.as_mut() {
                    alloc.free(base, len);
                }
                false
            }
        });
    }

    pub(super) fn list(&self) -> &[SkinBind] {
        &self.list
    }

    /// First binding of a rigged mesh that has its range.
    pub(super) fn base_of(&self, mesh: &Uuid) -> Option<u32> {
        self.ranges.get(mesh).map(|r| r.0)
    }

    /// Bindings in use and in the list (diagnostics).
    pub(super) fn counts(&self) -> (usize, usize) {
        (self.free.as_ref().map_or(0, |a| a.used() as usize), self.list.len())
    }

    /// A range of `len` bindings: a freed one when one fits, else new
    /// entries at the end of the list.
    fn alloc(&mut self, len: u32) -> u32 {
        let free = self.free.get_or_insert_with(|| RangeAllocator::new(0));
        let base = match free.alloc(len) {
            Some(base) => base,
            None => {
                free.grow(free.capacity() + len);
                // (the new room, with what was free before it: always fits)
                free.alloc(len).unwrap_or(free.capacity() - len)
            }
        };
        let unset = SkinBind {
            inverse_bind: [[0.0; 4]; 4],
            joint: [0; 4],
        };
        self.list.resize(free.capacity() as usize, unset);
        base
    }

    fn mark(&mut self, range: Range<usize>) {
        if range.is_empty() {
            return;
        }
        // (a crowd loading appends mesh after mesh: one range to send)
        match self.dirty.last_mut() {
            Some(last) if last.end == range.start => last.end = range.end,
            _ => self.dirty.push(range),
        }
    }

    /// Skin bindings of the system avatar mesh: index = rig joint (plus the
    /// identity slot), inverse bind = inverse default joint matrix. Always
    /// the first range, never freed.
    pub(super) fn system(&mut self, rig: &Rig) -> u32 {
        if self.list.is_empty() {
            let n = rig.len();
            let base = self.alloc(n as u32 + 1) as usize;
            for j in 0..n {
                self.list[base + j] = SkinBind {
                    inverse_bind: rig.default_world_inv[j].to_cols_array_2d(),
                    joint: [j as u32, 0, 0, 0],
                };
            }
            self.list[base + n] = SkinBind {
                inverse_bind: Mat4::IDENTITY.to_cols_array_2d(),
                joint: [n as u32, 0, 0, 0],
            };
            self.mark(base..base + n + 1);
        }
        0
    }

    /// Skin bindings of a rigged mesh: its inverse bind matrices and the rig
    /// joints its joint names refer to ([`Rig::skin_bind`]: attachment
    /// points through their joint, other unknown names the pelvis).
    pub(super) fn mesh(&mut self, mesh: Uuid, skin: &aurora_assets::SkinInfo, rig: &Rig) -> u32 {
        self.system(rig);
        if let Some(&(base, _)) = self.ranges.get(&mesh) {
            return base;
        }
        let len = skin.joint_names.len().min(skin.inverse_bind.len());
        let base = self.alloc(len as u32);
        for (i, (name, ib)) in skin.joint_names.iter().zip(&skin.inverse_bind).enumerate() {
            let (joint, ib) = rig.skin_bind(name, *ib);
            self.list[base as usize + i] = SkinBind {
                inverse_bind: ib.to_cols_array_2d(),
                joint: [joint as u32, 0, 0, 0],
            };
        }
        self.ranges.insert(mesh, (base, len as u32));
        self.mark(base as usize..base as usize + len);
        base
    }

    pub(super) fn pelvic_mesh(&mut self, mesh: Uuid, skin: &aurora_assets::SkinInfo, rig: &Rig) -> u32 {
        if let Some(&(base, _)) = self.pelvic.get(&mesh) {
            return base;
        }
        let original = self.mesh(mesh, skin, rig);
        let count = self.ranges[&mesh].1;
        let base = self.alloc(count);
        for i in 0..count {
            let mut binding = self.list[(original + i) as usize];
            let joint = binding.joint[0] as usize;
            if let Some(slot) = PELVIC_JOINTS.iter().position(|name| rig.names.get(*name) == Some(&joint)) {
                binding.joint[1] = binding.joint[0];
                binding.joint[0] = (PELVIC_BASE + slot) as u32;
            }
            self.list[(base + i) as usize] = binding;
        }
        self.pelvic.insert(mesh, (base, count));
        self.mark(base as usize..(base + count) as usize);
        base
    }

    /// Give back the range of a mesh no draw record refers to any more.
    pub(super) fn release(&mut self, mesh: &Uuid) {
        if let Some((base, len)) = self.pelvic.remove(mesh)
            && let Some(free) = self.free.as_mut()
        {
            free.free(base, len);
        }
        if let Some((base, len)) = self.ranges.remove(mesh)
            && let Some(free) = &mut self.free
        {
            free.free(base, len);
        }
    }

    /// Ranges of the list to send to the GPU.
    pub(super) fn take_dirty(&mut self) -> Vec<Range<usize>> {
        std::mem::take(&mut self.dirty)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rig(joints: usize) -> Rig {
        Rig {
            parent: vec![None; joints],
            local_pos: vec![glam::Vec3::ZERO; joints],
            local_rot: vec![glam::Quat::IDENTITY; joints],
            parent_scale: vec![glam::Vec3::ONE; joints],
            scale: vec![glam::Vec3::ONE; joints],
            default_world_inv: vec![Mat4::IDENTITY; joints],
            order: (0..joints).collect(),
            names: (0..joints).map(|j| (format!("j{j}"), j)).collect(),
            canonical_names: (0..joints).map(|j| format!("j{j}")).collect(),
            pelvis: 0,
            tag_chain: Vec::new(),
            skin_points: Default::default(),
        }
    }

    fn skin(joints: &[&str]) -> aurora_assets::SkinInfo {
        aurora_assets::SkinInfo {
            joint_names: joints.iter().map(|j| j.to_string()).collect(),
            inverse_bind: (0..joints.len())
                .map(|i| Mat4::from_translation(glam::Vec3::splat(i as f32 + 1.0)))
                .collect(),
            ..Default::default()
        }
    }

    /// (first, end) of the ranges to send.
    fn sent(b: &mut SkinBinds) -> Vec<(usize, usize)> {
        b.take_dirty().into_iter().map(|r| (r.start, r.end)).collect()
    }

    fn joints(b: &SkinBinds, base: u32, len: usize) -> Vec<u32> {
        b.list()[base as usize..base as usize + len].iter().map(|s| s.joint[0]).collect()
    }

    #[test]
    fn hair_physics_card_blocks_follow_face_vertices_and_reuse_their_range() {
        use crate::scene::{GeomKey, GpuGeom, picking::PickFace};
        use glam::Vec3;

        // Triangle strips of different sizes; the second card starts within a packed word
        // and spans two storage blocks. The mesh also has a missing material face.
        let mut positions = Vec::new();
        let mut indices = Vec::new();
        for (card, rows) in [(0, 5), (1, 23)] {
            let start = positions.len() as u16;
            for row in 0..rows {
                for edge in 0..2 {
                    positions.push([card as f32 * 0.15 + edge as f32 * 0.02, 0.0, -0.01 * row as f32]);
                }
                if row > 0 {
                    let a = start + 2 * (row - 1);
                    indices.extend([a, a + 1, a + 2, a + 2, a + 1, a + 3]);
                }
            }
        }
        let geom = GpuGeom {
            faces: vec![],
            min: Vec3::ZERO,
            max: Vec3::ONE,
            joint_bounds: vec![],
            pick_faces: vec![None, Some(PickFace::new(positions, vec![], indices))],
        };
        let key = GeomKey::Mesh {
            id: Uuid::from_u128(42),
            lod: 3,
            alt: 0,
        };
        let rig = rig(4);
        let mut binds = SkinBinds::default();
        let addresses = binds.hair_cards(key, &geom, &rig).to_vec();
        let base = addresses[1] - 1;
        assert_eq!(addresses[0], 0);
        let unpack = |i: usize| {
            let word = (i % 48) / 3;
            let n = binds.list[base as usize + i / 48].inverse_bind[word / 4][word % 4] as u32;
            (n >> ((i % 3) * 8)) & 255
        };
        assert!((0..10).all(|i| unpack(i) == unpack(0)));
        assert!((10..56).all(|i| unpack(i) == unpack(10)));
        assert_ne!(unpack(0), unpack(10));
        assert_eq!(binds.hair_cards(key, &geom, &rig), addresses);
        binds.release_hair_cards(&key);
        assert_eq!(binds.hair_cards(key, &geom, &rig), addresses);
    }

    #[test]
    fn pelvic_accessories_keep_animation_without_altering_the_wearers_tail_or_body() {
        use crate::scene::animesh::JointBounds;
        use crate::scene::avatar::AvatarLibrary;
        use glam::Vec3;
        let lib = AvatarLibrary::load();
        let rig = &lib.rig;
        let names = ["mPelvis", "mTail1", "BELLY", "BUTT", "mGroin", "PELVIS"];
        let mut asset = skin(&names);
        let pelvis = rig.default_world_inv[rig.pelvis].inverse();
        asset.inverse_bind = names.map(|name| rig.default_world_inv[rig.names[name]] * pelvis).to_vec();
        let probe = |min, max| {
            (0..names.len() as u8)
                .map(|joint| JointBounds { joint, min, max })
                .collect::<Vec<_>>()
        };
        let front = probe(Vec3::new(0.015, -0.055, -0.22), Vec3::new(0.20, 0.055, -0.04));
        assert!(pelvic_accessory(rig, &asset, &front));
        assert!(pelvic_accessory(rig, &asset, &front[4..5]));
        let tail = probe(Vec3::new(-0.41, -0.06, -0.18), Vec3::new(-0.015, 0.06, 0.02));
        assert!(!pelvic_accessory(rig, &asset, &tail));
        let hips = probe(Vec3::new(-0.16, -0.19, -0.20), Vec3::new(0.14, 0.19, 0.10));
        assert!(!pelvic_accessory(rig, &asset, &hips));
        let mut skin = SkinBinds::default();
        let id = Uuid::new_v4();
        let normal = skin.mesh(id, &asset, rig);
        let protected = skin.pelvic_mesh(id, &asset, rig);
        let mut palette = vec![Mat4::IDENTITY.to_cols_array_2d(); super::super::anim::PALETTE_JOINTS];
        let authored = Mat4::from_rotation_z(0.26).to_cols_array_2d();
        palette[rig.names["mTail1"]] = authored;
        save_pelvic_pose(rig, &mut palette);
        for name in ["mTail1", "BELLY", "BUTT", "PELVIS"] {
            palette[rig.names[name]] = Mat4::from_rotation_y(0.50).to_cols_array_2d();
        }
        let at = |base: u32, i: u32| palette[skin.list()[(base + i) as usize].joint[0] as usize];
        assert_eq!(at(protected, 0), at(normal, 0));
        assert_eq!(at(protected, 1), authored);
        assert_eq!(at(protected, 4), at(normal, 4));
        for i in [1, 2, 3, 5] {
            assert_ne!(at(protected, i), at(normal, i));
            assert_eq!(
                skin.list()[(protected + i) as usize].joint[1],
                skin.list()[(normal + i) as usize].joint[0]
            );
        }
        assert_eq!(skin.pelvic_mesh(id, &asset, rig), protected);
        skin.release(&id);
        assert!(skin.pelvic.is_empty() && skin.ranges.is_empty());
    }

    #[test]
    fn system_binds_come_first_and_meshes_follow() {
        let rig = rig(4);
        let mut b = SkinBinds::default();
        assert_eq!(b.system(&rig), 0);
        assert_eq!(joints(&b, 0, 5), [0, 1, 2, 3, 4]);
        let a = Uuid::from_u128(1);
        // An unknown joint follows the pelvis, retaining its inverse bind.
        let base = b.mesh(a, &skin(&["j2", "nope", "j0"]), &rig);
        assert_eq!(base, 5);
        assert_eq!(joints(&b, base, 3), [2, 0, 0]);
        assert_eq!(b.base_of(&a), Some(5));
        // asked again: the same range, nothing new to send
        assert_eq!(sent(&mut b), [(0, 8)]);
        assert_eq!(b.mesh(a, &skin(&["j2", "nope", "j0"]), &rig), 5);
        assert!(sent(&mut b).is_empty());
        assert_eq!(b.counts(), (8, 8));
    }

    #[test]
    fn rigged_skin_parity_unknown_joint_follows_the_posed_pelvis() {
        use glam::{Quat, Vec3};
        let mut rig = rig(3);
        // The fallback is the pelvis, independently of its Aurora index.
        rig.pelvis = 2;
        let mut binds = SkinBinds::default();
        let skin = skin(&["j1", "obsolete_joint"]);
        let base = binds.mesh(Uuid::from_u128(1), &skin, &rig) as usize;
        let pelvis = Mat4::from_rotation_translation(Quat::from_rotation_y(0.3), Vec3::new(0.2, -0.4, 1.1));
        let palette = [Mat4::IDENTITY, Mat4::IDENTITY, pelvis, Mat4::IDENTITY];
        let point = Vec3::new(0.1, 0.2, 1.8);
        let binding = &binds.list()[base + 1];
        let actual = (palette[binding.joint[0] as usize] * Mat4::from_cols_array_2d(&binding.inverse_bind)).transform_point3(point);
        let expected = (pelvis * skin.inverse_bind[1]).transform_point3(point);
        assert!(
            actual.distance(expected) < 1e-6,
            "unknown joint left the pelvis: {actual:?} != {expected:?}"
        );
        assert_eq!(binds.list()[base].joint[0], 1, "known joint is unchanged");
        assert_eq!(binding.inverse_bind, skin.inverse_bind[1].to_cols_array_2d());
        assert_eq!(
            binds.list()[rig.len()].joint[0],
            rig.len() as u32,
            "system identity slot is unchanged"
        );
    }

    #[test]
    fn a_released_range_is_taken_again() {
        let rig = rig(4);
        let mut b = SkinBinds::default();
        let (m1, m2, m3, m4) = (Uuid::from_u128(1), Uuid::from_u128(2), Uuid::from_u128(3), Uuid::from_u128(4));
        assert_eq!(b.mesh(m1, &skin(&["j0", "j1", "j2"]), &rig), 5);
        assert_eq!(b.mesh(m2, &skin(&["j3", "j3"]), &rig), 8);
        b.take_dirty();
        b.release(&m1);
        assert_eq!(b.base_of(&m1), None);
        assert_eq!(b.counts(), (7, 10));
        // the other mesh keeps its bindings where its records expect them
        assert_eq!(b.base_of(&m2), Some(8));
        assert_eq!(joints(&b, 8, 2), [3, 3]);
        // fits in the hole: the list does not grow, only the hole is sent
        assert_eq!(b.mesh(m3, &skin(&["j1", "j1"]), &rig), 5);
        assert_eq!(joints(&b, 5, 2), [1, 1]);
        assert_eq!(sent(&mut b), [(5, 7)]);
        assert_eq!(b.counts(), (9, 10));
        // too long for what is left of the hole: at the end
        assert_eq!(b.mesh(m4, &skin(&["j0", "j1", "j2", "j3"]), &rig), 10);
        assert_eq!(sent(&mut b), [(10, 14)]);
        assert_eq!(b.counts(), (13, 14));
        // the system bindings never moved
        assert_eq!(b.system(&rig), 0);
        assert_eq!(joints(&b, 0, 5), [0, 1, 2, 3, 4]);
    }

    #[test]
    fn meshes_coming_and_going_do_not_grow_the_list() {
        let rig = rig(4);
        let mut b = SkinBinds::default();
        let names = ["j0", "j1", "j2", "j3", "j0", "j1", "j2"];
        let mut peak = 0;
        for round in 0..200u128 {
            // eight meshes of 1 to 7 joints at a time, never the same ones
            let ids: Vec<Uuid> = (0..8).map(|i| Uuid::from_u128(round * 8 + i + 1)).collect();
            for (i, id) in ids.iter().enumerate() {
                let n = 1 + (round as usize + i) % 7;
                let base = b.mesh(*id, &skin(&names[..n]), &rig);
                assert_eq!(joints(&b, base, n), (0..n as u32).map(|k| k % 4).collect::<Vec<_>>());
            }
            if round == 20 {
                peak = b.counts().1;
            }
            for id in &ids {
                b.release(id);
            }
            assert_eq!(b.counts().0, 5);
        }
        assert!(peak > 0 && b.counts().1 == peak, "list grew from {peak} to {}", b.counts().1);
    }

    #[test]
    fn dirty_ranges_merge_when_they_follow_each_other() {
        let rig = rig(2);
        let mut b = SkinBinds::default();
        b.mesh(Uuid::from_u128(1), &skin(&["j0", "j1"]), &rig);
        b.mesh(Uuid::from_u128(2), &skin(&["j0"]), &rig);
        assert_eq!(sent(&mut b), [(0, 6)]);
        b.release(&Uuid::from_u128(1));
        b.mesh(Uuid::from_u128(3), &skin(&["j1"]), &rig);
        b.mesh(Uuid::from_u128(4), &skin(&["j0", "j1", "j0"]), &rig);
        assert_eq!(sent(&mut b), [(3, 4), (6, 9)]);
        // a mesh without joints takes nothing and sends nothing
        b.mesh(Uuid::from_u128(5), &skin(&[]), &rig);
        assert!(sent(&mut b).is_empty());
        b.release(&Uuid::from_u128(5));
        assert_eq!(b.counts(), (8, 9));
    }

    #[test]
    fn hair_body_maps_update_in_place_and_release_when_avatar_leaves() {
        let rig = rig(4);
        let mut b = SkinBinds::default();
        let av1 = Uuid::from_u128(101);
        let av2 = Uuid::from_u128(102);
        let packed_a = [SkinBind {
            inverse_bind: [[1.0; 4]; 4],
            joint: [1, 2, 3, 0],
        }; super::super::hair_chest::BODY_MAP_SLICES];
        let packed_b = [SkinBind {
            inverse_bind: [[2.0; 4]; 4],
            joint: [4, 5, 6, 0],
        }; super::super::hair_chest::BODY_MAP_SLICES];

        let base1 = b.set_body_map(av1, &packed_a, &rig);
        assert_eq!(b.body_map_base(&av1), Some(base1));
        assert_eq!(b.list()[base1 as usize].joint, [1, 2, 3, 0]);
        let _ = sent(&mut b);

        // Outfit change updates in-place without moving the GPU slot or growing the buffer.
        let base1_again = b.set_body_map(av1, &packed_b, &rig);
        assert_eq!(base1_again, base1);
        assert_eq!(b.list()[base1 as usize].joint, [4, 5, 6, 0]);
        assert_eq!(
            sent(&mut b),
            [(base1 as usize, base1 as usize + super::super::hair_chest::BODY_MAP_SLICES)]
        );

        // Removing av1 frees its 32-entry range so av2 reuses the exact same slot.
        b.retain_body_maps(|id| *id != av1);
        assert_eq!(b.body_map_base(&av1), None);
        let base2 = b.set_body_map(av2, &packed_a, &rig);
        assert_eq!(base2, base1);
    }
}

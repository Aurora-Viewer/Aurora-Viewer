// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer sources (indra/):
//   [Second Life viewer] newview/llvoavatar.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Translated to Rust and modified by the Aurora Viewer contributors from
// October 2026 on (dates in the Git history). LGPL 2.1 code is distributed
// here under GPL-3.0-or-later.
// See NOTICE.md.

//! What avatars wear that reaches far from their body: large wings, a long
//! tail, a big held object.
//!
//! In a crowd over the limit of fully rendered avatars, those in view come
//! first (`Scene::full_avatars`), and who is in view is told from the body
//! (`ObjGpu::body_in_view`). With the body out of the picture and a wing in
//! it, the wearer lost their place and the wing was not drawn (AV-5715). The
//! reference viewers take the avatar's extents, which every worn object
//! stretches, the rigged ones by the boxes of their joints
//! (LLVOAvatar::calculateSpatialExtents; Second Life viewer,
//! indra/newview/llvoavatar.cpp; Firestorm and Alchemy the same).
//!
//! Here each part is tested on its own instead of one box around all of
//! them, so that someone behind the camera takes no place for wings that are
//! behind it too, and only those that reach out of the body's ball, a few in
//! a crowd. The sync keeps their list (`Scene::note_worn_reach`): it comes
//! back to each worn object every `sync_sets::LOD_SECONDS` or so, and what
//! was just put on counts from then. They only matter while there are more
//! avatars than places. A part that
//! draws nothing (transparent faces) does not count, where the reference
//! viewers stretch the extents by it: it would take a place for nothing on
//! screen.

use super::{BODY_SLACK, BODY_VIEW, CullView, GeomState, ObjGpu, Pass, Scene, anim, animesh};
use crate::fast_hash::FastSet;
use glam::{Mat4, Vec3};

/// AURORA_WORN_REACH=0: only the body tells who is in view, as before
/// (comparison).
fn counts() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("AURORA_WORN_REACH").map_or(true, |v| v != "0"))
}

/// A listed part leaves the list once it reaches less far than this from the
/// body (m): one that flaps in and out of the ball stays in it.
const LET_GO: f32 = BODY_VIEW - BODY_SLACK;
/// A rigged part folded when the sync visited it may reach this many times
/// farther in the pose of this frame.
const UNFOLDED: f32 = 2.0;

impl Scene {
    /// The sync placed object `idx`: list it if it is worn and reaches out of
    /// the ball its wearer's body counts in.
    pub(super) fn note_worn_reach(&mut self, idx: usize) {
        let reach = self.gpu.get(idx).filter(|_| counts()).and_then(|g| self.worn_reach_of(g));
        match reach {
            Some(r) if r > BODY_VIEW => {
                self.worn_reach.insert(idx);
            }
            Some(_) => {}
            None => {
                self.worn_reach.remove(idx);
            }
        }
    }

    /// How far from its wearer's body a worn object reaches, as its last
    /// visit found it; None for one that stays near it or draws nothing in
    /// the world, and for what we wear (our place is always ours).
    fn worn_reach_of(&self, g: &ObjGpu) -> Option<f32> {
        let owner = g.owner_avatar.filter(|&o| !g.hud && !g.is_avatar && Some(o) != self.agent_idx)?;
        let wearer = self.gpu.get(owner).filter(|w| w.is_avatar)?;
        let reach = g.center.distance(wearer.body_place()) + g.radius;
        // (the faces last: nearly everything worn stops at its reach)
        (reach >= LET_GO && g.faces.iter().any(|f| f.pass != Pass::Hidden)).then_some(reach)
    }

    /// The avatars whose body is out of `view` while something they wear is
    /// in it. One over the complexity limit is drawn without what it wears
    /// (the reference viewers leave it out of the extents too).
    pub(super) fn worn_in_view(&self, view: &CullView) -> FastSet<usize> {
        let mut seen = FastSet::default();
        for &idx in self.worn_reach.as_slice() {
            let Some((g, owner)) = self.gpu.get(idx).and_then(|g| Some((g, g.owner_avatar?))) else {
                continue;
            };
            if g.hidden || g.unseen || seen.contains(&owner) || self.too_complex.contains(&owner) {
                continue;
            }
            let Some(wearer) = self.gpu.get(owner) else {
                continue;
            };
            if !wearer.body_in_view(view) && self.worn_part_in_view(idx, g, wearer, view) {
                seen.insert(owner);
            }
        }
        seen
    }

    /// A rigged part is tested as this frame poses it, one that follows its
    /// attachment point by its sphere, which is up to date.
    fn worn_part_in_view(&self, idx: usize, g: &ObjGpu, wearer: &ObjGpu, view: &CullView) -> bool {
        if g.posed.is_none() {
            return view.sphere_visible(g.center, g.radius);
        }
        let body = wearer.body_place();
        let reach = g.center.distance(body) + g.radius;
        view.sphere_visible(body, UNFOLDED * reach)
            && match self.posed_part(idx, g) {
                Some((min, max)) => view.box_visible(min, max),
                None => view.sphere_visible(g.center, g.radius),
            }
    }

    /// The box around a rigged mesh the GPU places, in the pose of this frame.
    fn posed_part(&self, idx: usize, g: &ObjGpu) -> Option<(Vec3, Vec3)> {
        let binds = g.posed?.binds as usize;
        let GeomState::Ready(geom) = &self.geoms.get(&g.geom?)?.state else {
            return None;
        };
        let anchor = self.anchors.of(idx)?.matrix as usize;
        let joints = anchor.checked_sub(anim::ANCHOR_BASE)?;
        let model = Mat4::from_cols_array_2d(self.palettes.get(anchor)?);
        animesh::posed_box(&geom.joint_bounds, |j| {
            let bind = self.skin_binds.list().get(binds + j as usize)?;
            let joint = self.palettes.get(joints + bind.joint[0] as usize)?;
            Some(model * Mat4::from_cols_array_2d(joint) * Mat4::from_cols_array_2d(&bind.inverse_bind))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::anchors::{AnchorRef, Posed};
    use crate::scene::impostors::tests::{drawn, turned_view};
    use crate::scene::tests::test_face;
    use crate::scene::{AvatarLibrary, GeomKey, GpuGeom};
    use glam::Quat;
    use std::sync::Arc;
    use uuid::Uuid;

    const WEARER: usize = 1;
    const PART: usize = 42;

    /// Ours (slot 0) by the eye, someone at `body` (slot 1) with a worn object
    /// of `radius` at `worn` from them (the last slot), and 40 people standing
    /// all around at 15 m: wherever the camera looks, more of them are in view
    /// than the 5 places.
    fn crowd_with(body: Vec3, worn: Vec3, radius: f32) -> Scene {
        let mut scene = Scene::new(Default::default(), Arc::new(AvatarLibrary::load()));
        scene.agent_idx = Some(0);
        scene.geometry_pressure = 0;
        scene.draw_distance = 128.0;
        scene.max_avatars = 5;
        scene.gpu.resize_with(PART + 1, ObjGpu::default);
        for (i, g) in scene.gpu.iter_mut().enumerate() {
            g.faces.push(test_face(Pass::Opaque, false));
            if i == PART {
                g.owner_avatar = Some(WEARER);
                (g.center, g.radius) = (body + worn, radius);
                continue;
            }
            g.is_avatar = true;
            g.center = match i {
                0 => Vec3::Z,
                WEARER => body,
                _ => Quat::from_rotation_z((i as f32 * 9.0).to_radians()) * Vec3::X * 15.0 + Vec3::Z,
            };
            g.posed_sphere = Some((g.center, 1.1));
        }
        scene.note_worn_reach(PART);
        scene
    }

    /// The worn object becomes a mesh rigged to a wing joint, posed `at` from the
    /// wearer's place: a panel of half size `half`.
    fn rig_part(scene: &mut Scene, at: Vec3, half: Vec3) {
        let rig = scene.avatar_lib.rig.clone();
        let mesh = Uuid::from_u128(0x5715);
        let skin = aurora_assets::SkinInfo {
            joint_names: vec!["mWing4Left".into()],
            inverse_bind: vec![Mat4::IDENTITY],
            ..Default::default()
        };
        let binds = scene.skin_binds.mesh(mesh, &skin, &rig);
        let base = scene.palette_base(Uuid::from_u128(0xA1)) as usize;
        let joint = scene.skin_binds.list()[binds as usize].joint[0] as usize;
        scene.palettes[base + joint] = Mat4::from_rotation_translation(Quat::IDENTITY, at).to_cols_array_2d();
        let anchor = base + anim::ANCHOR_BASE;
        scene.palettes[anchor] = Mat4::from_translation(scene.gpu[WEARER].center).to_cols_array_2d();
        scene.anchors.bind(
            PART,
            AnchorRef {
                wearer: WEARER as u32,
                slot: 0,
                matrix: anchor as u32,
            },
        );
        let key = GeomKey::Mesh { id: mesh, lod: 3, alt: 0 };
        let geom = GpuGeom {
            faces: vec![None],
            min: -half,
            max: half,
            joint_bounds: vec![animesh::JointBounds {
                joint: 0,
                min: -half,
                max: half,
            }],
            pick_faces: Vec::new(),
        };
        scene.geom_insert(key, GeomState::Ready(Arc::new(geom)));
        let g = &mut scene.gpu[PART];
        g.geom = Some(key);
        g.rigged = true;
        g.posed = Some(Posed {
            boxes: 0,
            count: 1,
            binds,
            rest: [0.0, 0.0, 0.0, 2.5],
        });
    }

    /// Turn the camera all around: the wearer is drawn in full wherever the
    /// ball of half a metre at `shown` is on screen. How many turns had it
    /// there with the body out of the picture.
    fn never_missing(scene: &Scene, shown: Vec3) -> usize {
        let body = &scene.gpu[WEARER];
        let mut alone = 0;
        for turn in -180..180 {
            let view = turned_view(turn as f32);
            if !view.sphere_visible(shown, 0.5) {
                continue;
            }
            let (full, _) = drawn(scene, &view);
            let body_seen = body.body_in_view(&view);
            alone += usize::from(!body_seen);
            assert!(full[WEARER], "camera turned {turn} degrees: a worn part is on screen and not drawn");
        }
        alone
    }

    #[test]
    fn a_large_held_object_never_vanishes_while_it_is_on_screen() {
        let (body, held) = (Vec3::new(3.0, 0.0, 1.0), Vec3::new(0.0, 3.0, 0.5));
        let scene = crowd_with(body, held, 1.4);
        assert!(never_missing(&scene, body + held) > 10);
    }

    #[test]
    fn a_spread_wing_never_vanishes_even_if_it_was_folded_at_its_last_visit() {
        let (body, wing) = (Vec3::new(3.0, 0.0, 1.0), Vec3::new(-0.3, 2.6, 0.5));
        // folded: behind the back, half as far
        let mut scene = crowd_with(body, Vec3::new(-0.5, 0.3, 0.3), 1.2);
        rig_part(&mut scene, wing, Vec3::new(0.05, 0.9, 0.5));
        assert!(never_missing(&scene, body + wing) > 10);
    }

    #[test]
    fn a_worn_part_out_of_the_view_takes_no_place() {
        // the wearer 2.5 m behind the camera, a wing out to each side
        let mut scene = crowd_with(Vec3::new(-2.5, 0.0, 1.0), Vec3::new(-0.3, 0.0, 0.5), 3.0);
        rig_part(&mut scene, Vec3::new(-0.3, 0.0, 0.5), Vec3::new(0.05, 3.0, 0.8));
        let (full, _) = drawn(&scene, &turned_view(0.0));
        assert!(!full[WEARER], "nobody sees them");
        assert_eq!(full.iter().filter(|f| **f).count(), 5);
        // and a held object ahead of them, out of the picture too
        let scene = crowd_with(Vec3::new(-2.5, 0.0, 1.0), Vec3::new(-2.0, 2.0, 0.0), 1.4);
        let (full, _) = drawn(&scene, &turned_view(0.0));
        assert!(!full[WEARER]);
    }

    #[test]
    fn what_is_not_drawn_of_an_outfit_takes_no_place() {
        let (body, held) = (Vec3::new(3.0, 0.0, 1.0), Vec3::new(0.0, 3.0, 0.5));
        let view = turned_view(85.0);
        assert!(!crowd_with(body, held, 1.4).gpu[WEARER].body_in_view(&view));
        let full = |change: fn(&mut Scene)| {
            let mut scene = crowd_with(body, held, 1.4);
            change(&mut scene);
            scene.note_worn_reach(PART);
            drawn(&scene, &view).0[WEARER]
        };
        assert!(full(|_| ()), "the held object alone is on screen");
        assert!(!full(|s| s.gpu[PART].faces[0].pass = Pass::Hidden), "transparent");
        assert!(!full(|s| s.gpu[PART].faces.clear()), "not loaded");
        assert!(!full(|s| s.gpu[PART].hidden = true), "left out of the picture");
        assert!(!full(|s| s.gpu[PART].hud = true), "on the HUD");
        assert!(!full(|s| s.gpu[PART].owner_avatar = None), "dropped");
        assert!(
            !full(|s| {
                s.too_complex.insert(WEARER);
            }),
            "a silhouette is drawn without what it wears"
        );
    }

    #[test]
    fn only_what_reaches_out_of_the_body_is_listed() {
        let mut scene = crowd_with(Vec3::new(3.0, 0.0, 1.0), Vec3::new(0.0, 0.4, 0.5), 0.3);
        let body = scene.gpu[WEARER].center;
        let mut listed = |reach: f32| {
            scene.gpu[PART].center = body + Vec3::Y * (reach - 0.3);
            scene.note_worn_reach(PART);
            scene.worn_reach.contains(PART)
        };
        assert!(!listed(0.9), "a hat, a belt");
        assert!(!listed(1.5));
        assert!(listed(1.7), "a wing");
        assert!(listed(1.5), "one that flaps in and out stays");
        assert!(!listed(1.2));
        // ours is always drawn in full
        scene.gpu[PART].owner_avatar = Some(0);
        scene.note_worn_reach(PART);
        assert!(!scene.worn_reach.contains(PART));
    }
}

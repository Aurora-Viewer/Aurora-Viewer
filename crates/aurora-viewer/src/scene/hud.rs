// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/lldrawable.cpp, newview/lldrawable.h, newview/lldrawpoolalpha.cpp,
//   newview/lldrawpoolalpha.h, newview/lltooldraganddrop.cpp,
//   newview/lltooldraganddrop.h, newview/llviewerdisplay.cpp,
//   newview/llviewertexture.cpp, newview/llviewerwindow.cpp,
//   newview/llviewerwindow.h, newview/llvoavatarself.cpp,
//   newview/llvoavatarself.h, newview/llvovolume.cpp, newview/llvovolume.h
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! HUD attachments of the local avatar, independent of its world transform.
//! Port of LLVOAvatarSelf::updateCharacter / render_hud_attachments and
//! LLViewerWindow::cursorIntersect (Firestorm, originally LGPL 2.1).
use super::*;
use aurora_render::HudView;

/// LLVOVolume::updateTextureVirtualSize gives every HUD face the whole
/// screen and BOOST_HUD, which LLViewerFetchedTexture::setBoostLevel and
/// addTextureStats (llviewertexture.cpp) turn into 2048 * 2048 and discard
/// 0: HUD textures load at full resolution, whatever the size of their prim.
/// A size from the prim's radius left the small buttons of a HUD, which
/// often show one corner of a shared atlas, three levels too coarse.
pub(super) const TEXTURE_PIXELS: f32 = 2048.0;

/// The bounds (left, top, right, bottom) of nothing yet, for [`joined`].
pub(super) const NO_BOUNDS: [f32; 4] = [f32::INFINITY, f32::INFINITY, f32::NEG_INFINITY, f32::NEG_INFINITY];

/// The bounds that hold both.
pub(super) fn joined(a: [f32; 4], b: [f32; 4]) -> [f32; 4] {
    [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])]
}

impl Scene {
    /// Screen bounds of the visible linkset, using its zoomed geometry.
    pub fn hud_rect(&self, world: &World, idx: usize, view: HudView) -> Option<[f32; 4]> {
        let root = world.hud_root(idx)?;
        let mut bounds = NO_BOUNDS;
        for idx in crate::build::family(world, root) {
            if self.hud_prim_seen(idx) {
                bounds = joined(bounds, self.hud_prim_rect(world, idx, view)?);
            }
        }
        bounds.iter().all(|v| v.is_finite()).then_some(bounds)
    }

    /// This prim of a HUD has a face to see.
    pub(super) fn hud_prim_seen(&self, idx: usize) -> bool {
        self.gpu
            .get(idx)
            .is_some_and(|g| g.hud && g.geom.is_some() && g.faces.iter().any(|f| f.pass != Pass::Hidden))
    }

    /// Screen bounds of one prim of a HUD.
    pub(super) fn hud_prim_rect(&self, world: &World, idx: usize, view: HudView) -> Option<[f32; 4]> {
        let (center, size) = self.click_bounds(world, idx)?;
        let (_, rot, _) = Self::object_transform(world, idx, Instant::now(), 0)?;
        let mut bounds = NO_BOUNDS;
        for corner in 0..8 {
            let sign = Vec3::new(
                if corner & 1 == 0 { -1.0 } else { 1.0 },
                if corner & 2 == 0 { -1.0 } else { 1.0 },
                if corner & 4 == 0 { -1.0 } else { 1.0 },
            );
            let [x, y] = view.pixel(center + rot * (size * sign * 0.5));
            bounds = joined(bounds, [x, y, x, y]);
        }
        Some(bounds)
    }

    /// Every prim of the linkset has its final geometry (or gave up on it).
    /// At login the first prims to arrive can be panels the HUD parks off
    /// screen: their bounds alone would push the whole HUD aside (#626).
    pub fn hud_loaded(&self, world: &World, idx: usize) -> bool {
        world.hud_root(idx).is_some_and(|root| {
            crate::build::family(world, root).into_iter().all(|idx| {
                self.gpu
                    .get(idx)
                    .and_then(|g| g.geom)
                    .is_some_and(|key| self.geom_ready(&key).is_some() || self.geom_failed(&key))
            })
        })
    }

    pub fn build_huds(&mut self, world: &World, size: [u32; 2], visible: bool, model: impl Fn(u32) -> Option<Mat4>) {
        self.build_huds_in(world, size, visible, model, blend_order::face_sort_enabled());
    }

    fn build_huds_in(&mut self, world: &World, size: [u32; 2], visible: bool, model: impl Fn(u32) -> Option<Mat4>, face_sort: bool) {
        self.lists.selection_occlusion = self.selection_occlusion;
        self.lists.hud_view = None;
        self.lists.hud_opaque.clear();
        self.lists.hud_blend.clear();
        self.lists.hud_debug_red.clear();
        self.lists.hud_debug_blue.clear();
        self.hud_own.clear();
        self.lists.hud_select_faces.clear();
        self.lists.hud_select_root.clear();
        self.lists.hud_select_child.clear();
        self.lists.hud_select_outline_root.clear();
        self.lists.hud_select_outline_child.clear();
        self.lists.hud_select_outline_prims.clear();
        self.lists.hud_select_pattern.clear();
        if !visible {
            return;
        }
        let Some(own) = world.objects.index_of_uuid(&world.agent_id) else {
            return;
        };
        // the photo's only subject: enlarged to its frame (hud_fill.rs)
        let fill = if world.hud_fill { self.hud_fill(world, size) } else { None };
        // choosing for the photo's isolation: those chosen are outlined
        let photo = &world.photo_isolation;
        let photo_picks = photo.picks_huds() && !photo.huds().is_empty();
        let mut min_x = f32::INFINITY;
        let mut max_x = f32::NEG_INFINITY;
        let mut blend = Vec::new();
        // (the HUD attachments, from the lists' index: not a walk of every
        // object at each frame)
        let slots: Box<dyn Iterator<Item = usize> + '_> = if list_index::mode() == list_index::Mode::Walk {
            Box::new(0..self.gpu.len())
        } else {
            Box::new(self.list_index.with(list_index::HUD).map(|(idx, _)| idx))
        };
        for idx in slots {
            let Some(g) = self.gpu.get(idx) else {
                continue;
            };
            // (the bridge being set up is worn on a HUD point: neither drawn,
            // nor counted in the view, nor picked)
            // (neither is a HUD hidden beside those RLVa keeps on screen)
            if !g.hud || g.owner_avatar != Some(own) || g.geom.is_none() || world.concealed(idx) || world.hud_put_away(idx) {
                continue;
            }
            if fill.as_ref().is_some_and(|fill| fill.parked.contains(&idx)) {
                continue;
            }
            self.hud_own.push(idx);
            min_x = min_x.min(g.center.x - g.radius - 0.1);
            max_x = max_x.max(g.center.x + g.radius + 0.1);
            // HUD textures must stream even when the world camera is far
            // away; never world distance, nor the size of the prim.
            for id in &g.tex_ids {
                self.textures.note_usage_fixed(id, TEXTURE_PIXELS);
            }
            // render_hud_attachments uses a +X camera and the ordinary
            // LLDrawable::updateDistance / genDrawInfo alpha-face sort. Use
            // the record's actual HUD placement (including local zoom), not
            // the world camera or another walk of the object's parent chain.
            let face_depth = (face_sort && !g.rigged && g.faces.iter().any(|f| f.pass == Pass::Blend))
                .then(|| {
                    let model = model(g.faces.first()?.record)?;
                    let GeomState::Ready(geom) = &self.geoms.get(&g.geom?)?.state else {
                        return None;
                    };
                    Some((blend_order::FaceDepth::new(model, Vec3::ZERO, Vec3::X), geom))
                })
                .flatten();
            if let Some(&root) = self.selection_contours.get(&idx) {
                let solid = if root {
                    &mut self.lists.hud_select_outline_root
                } else {
                    &mut self.lists.hud_select_outline_child
                };
                g.collect_outline(
                    self.anchors.of(idx),
                    root,
                    self.selection_occlusion,
                    solid,
                    &mut self.lists.hud_select_outline_prims,
                    g.faces.iter().map(|f| f.cmd),
                );
            }
            if let Some(&root) = self.selection_wire.get(&idx) {
                let wire = if root {
                    &mut self.lists.hud_select_root
                } else {
                    &mut self.lists.hud_select_child
                };
                wire.extend(g.faces.iter().map(|f| f.cmd));
            }
            let give_target = self.give_marks.1.contains(&idx) || (photo_picks && world.hud_among(idx, photo.huds()));
            for (face_order, face) in g.faces.iter().enumerate() {
                // LLDrawPoolAlpha::renderDebugAlpha also runs in the HUD pass.
                if self.debug_alpha.is_some() {
                    match face.pass {
                        Pass::Blend | Pass::Hidden => self.lists.hud_debug_red.push(face.cmd),
                        Pass::Mask | Pass::MaskTwoSided if face.pbr_alpha.is_some() || face.legacy_alpha.is_some() => {
                            self.lists.hud_debug_blue.push(face.cmd);
                        }
                        Pass::Mask | Pass::MaskTwoSided => self.lists.hud_debug_red.push(face.cmd),
                        _ => {}
                    }
                }
                if (give_target && face.pass != Pass::Hidden) || super::face_pattern::has_face(&self.selection_faces, idx, face.te_index) {
                    self.lists.hud_select_faces.push(face.cmd);
                }
                if super::face_pattern::has_face(&self.pattern_faces, idx, face.te_index) {
                    self.lists.hud_select_pattern.push(face.cmd);
                }
                match face.pass {
                    Pass::Hidden => {}
                    Pass::Blend => {
                        let depth = face_depth
                            .as_ref()
                            .and_then(|(depth, geom)| geom.pick_faces.get(face.te_index as usize)?.as_ref().map(|f| depth.of(f.bounds)))
                            .unwrap_or(g.center.x);
                        let tie = if g.rigged { face_order as u32 } else { u32::from(face.te_index) };
                        blend.push((depth, idx as u32, tie, face.cmd));
                    }
                    _ => self.lists.hud_opaque.push(face.cmd),
                }
            }
        }
        if min_x.is_finite() && max_x.is_finite() {
            self.lists.hud_view = Some(match fill {
                Some(fill) => fill.view.in_depth(min_x, max_x),
                None => world.hud_view(size, min_x, max_x),
            });
        }
        blend.sort_by(|a, b| {
            let depth = b.0.total_cmp(&a.0);
            if face_sort {
                depth
                    .then(a.1.cmp(&b.1))
                    .then(a.2.cmp(&b.2))
                    .then(a.3.first_index.cmp(&b.3.first_index))
            } else {
                depth
            }
        });
        self.lists.hud_blend.extend(blend.into_iter().map(|(_, _, _, cmd)| cmd));
    }

    /// Whether hiding every HUD but `kept` (ids of their roots) would take
    /// something off the screen: a HUD with neither a visible face nor a
    /// floating text (the bridge, a script holder) does not count. Asked of
    /// the HUDs worn, not of the last frame's list (`hud_own`), which holds
    /// the kept ones alone right after the others are asked back.
    pub fn hud_seen_besides(&self, world: &World, kept: &[uuid::Uuid]) -> bool {
        let Some(own) = world.objects.index_of_uuid(&world.agent_id) else {
            return false;
        };
        let texted = |idx: usize| {
            world
                .objects
                .get(idx)
                .is_some_and(|o| !o.text.is_empty() && o.text_color[3] != 0 && world.rlva.hover_visible(o.full_id, true))
        };
        self.gpu.iter().enumerate().any(|(idx, g)| {
            g.hud
                && g.owner_avatar == Some(own)
                && (g.faces.iter().any(|f| f.pass != Pass::Hidden) || texted(idx))
                && !world.concealed(idx)
                && !world.hud_among(idx, kept)
        })
    }

    /// Left clicks and hover intercept HUD geometry regardless of opacity.
    pub fn hud_pick(&self, world: &World, cursor: (f32, f32), include_hidden: bool) -> Option<(usize, Vec3, (Vec3, Vec3))> {
        self.hud_pick_impl(
            world,
            cursor,
            include_hidden || self.transparent_picks(),
            false,
            picking::FacePick::Surface,
        )
    }

    /// Press target and depth for HUD media and object actions. Invisible
    /// buttons take the press; a plain alpha-zero media panel lets the next
    /// HUD surface take it.
    pub fn hud_click_pick(&self, world: &World, cursor: (f32, f32)) -> Option<(usize, Vec3, (Vec3, Vec3))> {
        self.hud_pick_impl(world, cursor, self.transparent_picks(), false, picking::FacePick::HudClick)
    }

    /// The HUD move gesture reaches IGNORE prims, but respects texture holes.
    pub fn hud_move_pick(&self, world: &World, cursor: (f32, f32)) -> Option<usize> {
        self.hud_pick_impl(world, cursor, self.transparent_picks(), true, picking::FacePick::HudMove)
            .map(|(idx, _, _)| idx)
    }

    /// The prim of a HUD seen under the pointer, for the photo's isolation:
    /// what nobody sees (an invisible button, a texture's holes) lets the
    /// click through to the scene, and a prim that ignores clicks counts.
    /// The move gesture's rule, whatever the transparent picks.
    pub fn hud_seen_pick(&self, world: &World, cursor: (f32, f32)) -> Option<usize> {
        self.hud_pick_impl(world, cursor, false, true, picking::FacePick::HudMove)
            .map(|(idx, _, _)| idx)
    }

    /// Inventory carried over our HUDs (LLToolDragAndDrop::dragOrDrop3D): the
    /// prim seen under the pointer takes the drop, its transparent parts let
    /// it through to the world. CLICK_ACTION_IGNORE prims count too, where
    /// Firestorm passes them unless the build window is open: the click
    /// action does not decide what a drop lands on (as `inventory_surface`),
    /// and a drop on a HUD must not go to the object behind it.
    pub fn hud_drop_pick(&self, world: &World, cursor: (f32, f32)) -> Option<(usize, Vec3)> {
        self.hud_pick_impl(world, cursor, self.transparent_picks(), true, picking::FacePick::HudDrop)
            .map(|(idx, point, _)| (idx, point))
    }

    /// Editing reaches CLICK_ACTION_IGNORE prims, as
    /// LLViewerWindow::cursorIntersect does in build mode.
    pub fn hud_edit_pick(&self, world: &World, cursor: (f32, f32)) -> Option<(usize, Vec3, (Vec3, Vec3))> {
        self.hud_pick_impl(world, cursor, true, true, picking::FacePick::Surface)
    }

    /// The right-click menu's HUD pick: an IGNORE prim counts only while
    /// the Build tools are open, as LLVOVolume::lineSegmentIntersect
    /// refuses it while the Build floater is hidden, HUDs included
    /// (Firestorm, indra/newview/llvovolume.cpp; #6417). With them closed
    /// the menu falls through to the next HUD prim, then to the world
    /// behind, as the world pick does.
    pub fn hud_menu_pick(&self, world: &World, cursor: (f32, f32), build_open: bool) -> Option<(usize, Vec3, (Vec3, Vec3))> {
        self.hud_pick_impl(world, cursor, true, build_open, picking::FacePick::Surface)
    }

    fn hud_pick_impl(
        &self,
        world: &World,
        cursor: (f32, f32),
        include_hidden: bool,
        include_ignored: bool,
        mode: picking::FacePick,
    ) -> Option<(usize, Vec3, (Vec3, Vec3))> {
        let view = self.lists.hud_view?;
        let ray = view.ray(cursor.0, cursor.1);
        let own = world.objects.index_of_uuid(&world.agent_id)?;
        let now = Instant::now();
        let mut nearest = view.max_x - view.min_x;
        let mut found = None;
        // The HUD objects `build_huds` listed for this frame's view, in
        // index order: not a pass over every object of the region at each
        // frame the cursor is over the world (AURORA_HOVER_LEGACY: that
        // pass, to compare).
        let legacy = self.hover.legacy();
        let every = if legacy { 0..self.gpu.len() } else { 0..0 };
        for idx in self.hud_own.iter().copied().filter(|_| !legacy).chain(every) {
            let (Some(g), Some(o)) = (self.gpu.get(idx), world.objects.get(idx)) else {
                continue;
            };
            if !g.hud
                || g.owner_avatar != Some(own)
                || world.concealed(idx)
                || world.hud_put_away(idx)
                || (!include_hidden
                    && !matches!(
                        mode,
                        picking::FacePick::Surface | picking::FacePick::HudClick | picking::FacePick::HudDrop
                    )
                    && g.faces.iter().all(|f| f.pass == Pass::Hidden))
                || (!include_ignored && o.click_action == crate::interaction::code::IGNORE)
                || !picking::ray_may_hit(g, ray)
            {
                continue;
            }
            if let Some(hit) = self.face_hit_mode(world, idx, ray, now, include_hidden, mode)
                && hit.t < nearest
            {
                nearest = hit.t;
                found = Some((idx, ray.0 + ray.1 * hit.t, ray));
            }
        }
        found
    }

    /// The held touch stays in its original space when the cursor leaves
    /// the HUD; it must never fall back to a world ray.
    pub fn object_cursor_ray(&self, idx: usize, cursor: (f32, f32), world_ray: Option<(Vec3, Vec3)>) -> Option<(Vec3, Vec3)> {
        if self.gpu.get(idx).is_some_and(|g| g.hud) {
            self.lists.hud_view.map(|view| view.ray(cursor.0, cursor.1))
        } else {
            world_ray
        }
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    /// Two worn HUDs at the middle of the screen, one before the other.
    pub(in crate::scene) fn two_huds() -> (World, Scene, usize, usize) {
        let (mut world, mut scene, front, back) = crate::scene::picking::tests::scene_with_two_objects();
        let own = world.objects.index_of_uuid(&world.agent_id).unwrap();
        let avatar_id = world.objects.get(own).unwrap().key.local_id;
        for (idx, point, x) in [(front, 31u8, 1.0), (back, 35, 3.0)] {
            let o = world.objects.get_mut(idx).unwrap();
            o.parent_id = avatar_id;
            o.state = point.rotate_left(4);
            o.position = Vec3::new(x, 0.0, 0.0);
            let g = &mut scene.gpu[idx];
            g.hud = true;
            g.owner_avatar = Some(own);
            g.center = o.position;
            g.radius = 1.0;
        }
        scene.index_objects();
        (world, scene, front, back)
    }

    fn layered_hud() -> (World, Scene, usize) {
        let (world, mut scene, idx, _) = crate::scene::picking::tests::scene_with_two_objects();
        let own = world.objects.index_of_uuid(&world.agent_id).unwrap();
        let key = scene.gpu[idx].geom.unwrap();
        let template = scene.gpu[idx].faces[0];
        let mut pick_faces = Vec::new();
        let mut faces = Vec::new();
        for (te_index, x) in [(0, -1.0), (1, 0.0), (2, 0.0), (3, 1.0), (4, 0.0)] {
            pick_faces.push((te_index != 1).then(|| picking::PickFace::new(vec![[x, -0.5, -0.5], [x, 0.5, 0.5]], vec![], vec![])));
            if te_index == 1 {
                continue; // No record for this hidden face; TE indices stay sparse.
            }
            let mut face = template;
            face.te_index = te_index;
            face.record = 10 + u32::from(te_index);
            face.cmd.record = face.record;
            face.cmd.first_index = u32::from(te_index) * 6;
            face.pass = match te_index {
                1 => Pass::Hidden,
                4 => Pass::Mask,
                _ => Pass::Blend,
            };
            face.pbr_alpha = (te_index == 2).then_some(1);
            face.legacy_alpha = (te_index == 3).then_some(legacy_mat::alpha_mode::BLEND);
            faces.push(face);
        }
        let mut hidden = template;
        hidden.te_index = 5;
        hidden.pass = Pass::Hidden;
        faces.push(hidden);
        scene.geoms.insert(
            key,
            GeomEntry {
                refs: 2,
                zero_since: 0,
                state: GeomState::Ready(Arc::new(GpuGeom {
                    faces: vec![],
                    min: Vec3::splat(-1.0),
                    max: Vec3::ONE,
                    joint_bounds: vec![],
                    pick_faces,
                })),
            },
        );
        let g = &mut scene.gpu[idx];
        g.hud = true;
        g.owner_avatar = Some(own);
        g.center = Vec3::ZERO;
        g.radius = 2.0;
        g.faces = faces;
        scene.index_objects();
        (world, scene, idx)
    }

    fn blended_records(scene: &Scene) -> Vec<u32> {
        scene.lists.hud_blend.iter().map(|c| c.record).collect()
    }

    #[test]
    fn hud_selection_contour_uses_every_face_once_and_preserves_face_picks() {
        let (mut world, mut scene, idx) = layered_hud();
        // The root has opaque, masked, blended and fully transparent faces.
        scene.gpu[idx].faces[0].pass = Pass::Opaque;
        let expected: Vec<_> = scene.gpu[idx].faces.iter().map(|f| f.cmd.record).collect();
        let other = world.objects.index_of_uuid(&crate::demo::action_id(971)).unwrap();
        scene.gpu[other].hud = true;
        scene.gpu[other].owner_avatar = scene.gpu[idx].owner_avatar;
        scene.gpu[other].faces[0].cmd.record = 99;
        scene.gpu[other].faces[0].pass = Pass::MaskTwoSided;
        scene.index_objects();
        scene.set_face_selection(&mut world, [(idx, 1 << 2)].into());
        scene.set_object_selection(&mut world, Default::default(), [(idx, true), (other, false)].into(), true);
        scene.build_huds(&world, [1280, 800], true, |_| Some(Mat4::IDENTITY));
        assert!(scene.lists.hud_opaque.iter().any(|cmd| cmd.record == 99));
        assert!(scene.lists.hud_select_outline_root.is_empty());
        assert_eq!(scene.lists.hud_select_outline_child.len(), 1);
        assert_eq!(scene.lists.hud_select_outline_child[0].record, 99);
        let mixed = &scene.lists.hud_select_outline_prims;
        assert_eq!(mixed.prims.len(), 1);
        assert!(mixed.prims[0].root);
        assert_eq!(mixed.prims[0].draws, 0..expected.len());
        assert!(mixed.prims[0].bounds[3] >= scene.gpu[idx].radius);
        assert_eq!(mixed.draws.iter().map(|c| c.record).collect::<Vec<_>>(), expected);
        assert_eq!(scene.lists.hud_select_faces.len(), 1);
        assert_eq!(scene.lists.hud_select_faces[0].record, 12);
        assert!(scene.lists.hud_select_pattern.is_empty());
        // A streamed material becoming hidden moves the entire child out of
        // the shared mask, including its previously masked face.
        let mut hidden = scene.gpu[other].faces[0];
        hidden.pass = Pass::Hidden;
        hidden.cmd.record = 100;
        scene.gpu[other].faces.push(hidden);
        scene.build_huds(&world, [1280, 800], true, |_| Some(Mat4::IDENTITY));
        let mixed = &scene.lists.hud_select_outline_prims;
        let child = mixed.prims.iter().find(|p| !p.root).unwrap();
        assert_eq!(mixed.prims.len(), 2);
        assert_eq!(
            mixed.draws[child.draws.clone()].iter().map(|c| c.record).collect::<Vec<_>>(),
            [99, 100]
        );
        assert!(scene.lists.hud_select_outline_child.is_empty());
        scene.set_object_selection(&mut world, Default::default(), Default::default(), true);
        scene.build_huds(&world, [1280, 800], true, |_| Some(Mat4::IDENTITY));
        assert!(scene.lists.hud_select_outline_root.is_empty() && scene.lists.hud_select_outline_child.is_empty());
        assert!(scene.lists.hud_select_outline_prims.prims.is_empty() && scene.lists.hud_select_outline_prims.draws.is_empty());
        let remaining: Vec<_> = scene.lists.hud_select_faces.iter().map(|cmd| cmd.record).collect();
        assert_eq!(remaining, [12]);
    }

    #[test]
    fn hud_selection_can_reveal_overlapping_solid_prims_in_either_style() {
        let (mut world, mut scene, root, child) = crate::scene::picking::tests::scene_with_two_objects();
        let own = world.objects.index_of_uuid(&world.agent_id).unwrap();
        for (idx, record) in [(root, 10), (child, 20)] {
            let g = &mut scene.gpu[idx];
            g.hud = true;
            g.owner_avatar = Some(own);
            g.center = Vec3::ZERO;
            g.radius = 1.0;
            g.faces[0].cmd.record = record;
        }
        scene.index_objects();
        let both: std::collections::HashMap<_, _> = [(root, true), (child, false)].into();
        for occlude in [true, false] {
            scene.set_object_selection(&mut world, Default::default(), both.clone(), occlude);
            scene.build_huds(&world, [800, 600], true, |_| None);
            let lists = &scene.lists;
            assert_eq!(lists.selection_occlusion, occlude);
            assert_eq!(lists.hud_select_outline_root.len(), usize::from(occlude));
            assert_eq!(lists.hud_select_outline_child.len(), usize::from(occlude));
            assert_eq!(lists.hud_select_outline_prims.prims.len(), if occlude { 0 } else { 2 });
            assert!(lists.hud_select_root.is_empty() && lists.hud_select_child.is_empty());
        }
        scene.set_object_selection(&mut world, both, Default::default(), false);
        scene.build_huds(&world, [800, 600], true, |_| None);
        assert_eq!(scene.lists.hud_select_root[0].record, 10);
        assert_eq!(scene.lists.hud_select_child[0].record, 20);
        assert!(scene.lists.hud_select_outline_prims.prims.is_empty());
        scene.build_huds(&world, [800, 600], false, |_| None);
        assert!(scene.lists.hud_select_root.is_empty() && scene.lists.hud_select_child.is_empty());
    }

    #[test]
    fn hud_alpha_sort_uses_each_face_and_actual_placement_for_legacy_and_pbr() {
        let (mut world, mut scene, _) = layered_hud();
        scene.build_huds_in(&world, [1280, 800], true, |_| Some(Mat4::IDENTITY), false);
        assert_eq!(blended_records(&scene), [10, 12, 13], "old object-centre order");
        for (model, expected) in [
            (Mat4::IDENTITY, [13, 12, 10]),
            (Mat4::from_rotation_z(std::f32::consts::PI), [10, 12, 13]),
            (Mat4::from_scale(Vec3::new(-0.5, 2.0, 0.3)), [10, 12, 13]),
            (
                Mat4::from_scale_rotation_translation(Vec3::splat(0.5), Quat::IDENTITY, Vec3::new(20.0, -0.2, 0.1)),
                [13, 12, 10],
            ),
        ] {
            let calls = std::cell::Cell::new(0);
            scene.build_huds_in(
                &world,
                [1280, 800],
                true,
                |_| {
                    calls.set(calls.get() + 1);
                    Some(model)
                },
                true,
            );
            assert_eq!(blended_records(&scene), expected);
            assert_eq!(calls.get(), 1, "factor the placement once per blended HUD object");
            assert_eq!(scene.lists.hud_opaque.iter().map(|c| c.record).collect::<Vec<_>>(), [14]);
        }
        world.agent.position += Vec3::splat(1000.0);
        world.agent.yaw += 1.7;
        world.hud_zoom = 0.5;
        scene.build_huds_in(&world, [1920, 1080], true, |_| Some(Mat4::IDENTITY), true);
        assert_eq!(
            blended_records(&scene),
            [13, 12, 10],
            "independent of world camera and HUD viewport zoom"
        );
    }

    #[test]
    fn the_bridge_being_set_up_is_neither_drawn_nor_picked() {
        let (mut world, mut scene, idx) = layered_hud();
        let own = world.objects.index_of_uuid(&world.agent_id).unwrap();
        let avatar = world.objects.get(own).unwrap().key;
        let item = Uuid::from_u128(0xB21D);
        let o = world.objects.get_mut(idx).unwrap();
        o.parent_id = avatar.local_id;
        o.parent_region = avatar.region;
        o.name_values = format!("AttachItemID STRING RW SV {item}");
        scene.build_huds_in(&world, [1280, 800], true, |_| Some(Mat4::IDENTITY), true);
        assert_eq!(scene.hud_own, [idx]);

        world.concealed_attachment = item;
        scene.build_huds_in(&world, [1280, 800], true, |_| Some(Mat4::IDENTITY), true);
        // (the picks walk `hud_own`)
        assert!(scene.hud_own.is_empty() && scene.lists.hud_view.is_none());
        assert!(scene.lists.hud_blend.is_empty() && scene.lists.hud_opaque.is_empty());

        world.concealed_attachment = Uuid::nil();
        scene.build_huds_in(&world, [1280, 800], true, |_| Some(Mat4::IDENTITY), true);
        assert_eq!(blended_records(&scene), [13, 12, 10]);
    }

    #[test]
    fn hud_alpha_sort_missing_geometry_or_model_keeps_the_object_fallback() {
        let (world, mut scene, idx) = layered_hud();
        scene.build_huds_in(&world, [1280, 800], true, |_| None, true);
        assert_eq!(blended_records(&scene), [10, 12, 13]);
        let key = scene.gpu[idx].geom.unwrap();
        for state in [GeomState::Pending, GeomState::Failed] {
            scene.geoms.get_mut(&key).unwrap().state = state;
            scene.build_huds_in(&world, [1280, 800], true, |_| Some(Mat4::IDENTITY), true);
            assert_eq!(blended_records(&scene), [10, 12, 13]);
        }
        scene.build_huds_in(&world, [1280, 800], false, |_| Some(Mat4::IDENTITY), true);
        assert!(scene.lists.hud_view.is_none());
        assert!(scene.lists.hud_blend.is_empty());
        assert!(scene.lists.hud_opaque.is_empty());
    }

    #[test]
    fn hud_alpha_sort_leaves_rigged_hud_face_order_unchanged() {
        let (world, mut scene, idx) = layered_hud();
        scene.gpu[idx].rigged = true;
        scene.gpu[idx].faces.reverse();
        scene.build_huds_in(&world, [1280, 800], true, |_| panic!("no rigid bounds for skinned faces"), true);
        assert_eq!(blended_records(&scene), [13, 12, 10]);
    }

    #[test]
    fn hud_alpha_sort_equal_depth_keeps_face_order_when_gathering_order_changes() {
        let (world, mut scene, idx) = layered_hud();
        let flat = Mat4::from_scale(Vec3::new(0.0, 1.0, 1.0));
        scene.build_huds_in(&world, [1280, 800], true, |_| Some(flat), true);
        assert_eq!(blended_records(&scene), [10, 12, 13]);
        scene.gpu[idx].faces.reverse();
        scene.build_huds_in(&world, [1280, 800], true, |_| Some(flat), true);
        assert_eq!(blended_records(&scene), [10, 12, 13]);
    }

    #[test]
    fn local_zoom_scales_linked_offsets_without_changing_simulator_transforms() {
        let mut world = World::new(Arc::new(AvatarLibrary::load()));
        for ev in crate::demo::events().into_iter().chain(crate::demo::hud::events()) {
            world.apply(ev);
        }
        let root = world.objects.index_of_uuid(&crate::demo::hud::object(31, false).full_id).unwrap();
        let child = crate::build::family(&world, root)[1];
        let now = Instant::now();
        let pivot = Scene::object_transform(&world, root, now, 0).unwrap().0;
        let before = Scene::object_transform(&world, child, now, 0).unwrap().0;
        let id = world.objects.get(root).unwrap().full_id;
        let original = [root, child].map(|idx| {
            let o = world.objects.get(idx).unwrap();
            (o.position, o.rotation, o.scale)
        });
        world.objects.get_mut(root).unwrap().update_flags = 0;
        world.hud_scales.set(id, 2.0);
        assert_eq!(Scene::object_transform(&world, root, now, 0).unwrap().0, pivot);
        assert!(
            Scene::object_transform(&world, child, now, 0)
                .unwrap()
                .0
                .abs_diff_eq(pivot + (before - pivot) * 2.0, 1e-5)
        );
        for (idx, transform) in [root, child].into_iter().zip(original) {
            let o = world.objects.get(idx).unwrap();
            assert_eq!((o.position, o.rotation, o.scale), transform);
            assert_eq!(world.visual_scale(idx), o.scale * 2.0);
        }
        assert_eq!(world.hud_scale(world.objects.index_of_uuid(&world.agent_id).unwrap()), 1.0);
        let foreign = world.objects.iter().find(|(_, o)| o.key.local_id == 8241).unwrap().0;
        assert_eq!(world.hud_scale(foreign), 1.0);
    }

    #[test]
    fn a_hud_is_measured_for_the_accessibility_offset_only_once_every_prim_has_geometry() {
        let (_, mut scene, ..) = crate::scene::picking::tests::scene_with_two_objects();
        let mut world = World::new(Arc::new(AvatarLibrary::load()));
        for ev in crate::demo::events().into_iter().chain(crate::demo::hud::events()) {
            world.apply(ev);
        }
        let root = world.objects.index_of_uuid(&crate::demo::hud::object(31, false).full_id).unwrap();
        let family = crate::build::family(&world, root);
        let child = family[1];
        let (ready, pending, failed) = (
            GeomKey::Prim { hash: 0, lod: 0 },
            GeomKey::Prim { hash: 1, lod: 0 },
            GeomKey::Prim { hash: 2, lod: 0 },
        );
        for (key, state) in [(pending, GeomState::Pending), (failed, GeomState::Failed)] {
            scene.geoms.insert(
                key,
                GeomEntry {
                    refs: 1,
                    zero_since: 0,
                    state,
                },
            );
        }
        scene.gpu.resize_with(scene.gpu.len().max(root.max(child) + 1), Default::default);
        scene.gpu[root].geom = Some(ready);
        scene.gpu[child].geom = None;
        // The child is not synced yet, then waits for its geometry: the
        // root alone is not the HUD.
        assert!(!scene.hud_loaded(&world, root));
        scene.gpu[child].geom = Some(pending);
        assert!(!scene.hud_loaded(&world, child));
        scene.gpu[child].geom = Some(failed);
        assert!(
            scene.hud_loaded(&world, root),
            "a prim that will never load does not hold the HUD back"
        );
        scene.gpu[child].geom = Some(ready);
        assert!(scene.hud_loaded(&world, child));
        let avatar = world.objects.index_of_uuid(&world.agent_id).unwrap();
        assert!(!scene.hud_loaded(&world, avatar));
    }

    /// Show HUDs off while RLVa locks one: the locked HUD alone, every prim
    /// of it, is drawn, measured and picked; the others are not there, as if
    /// they were hidden, for each kind of pick.
    #[test]
    fn only_the_huds_kept_on_screen_are_drawn_and_picked() {
        let (mut world, mut scene, front, back) = two_huds();
        let id = |world: &World, idx: usize| world.objects.get(idx).unwrap().full_id;
        let (front_id, back_id) = (id(&world, front), id(&world, back));
        let cursor = (640.0, 360.0);
        let listed = |scene: &mut Scene, world: &World| {
            scene.build_huds(world, [1280, 720], true, |_| None);
            scene.hud_own.clone()
        };
        let mut both = vec![front, back];
        both.sort_unstable();
        assert_eq!(listed(&mut scene, &world), both);
        assert_eq!(scene.hud_pick(&world, cursor, true).unwrap().0, front);
        assert!(scene.hud_seen_besides(&world, &[back_id]), "the front HUD would go");
        assert!(!scene.hud_seen_besides(&world, &[front_id, back_id]), "every HUD would stay");
        let whole = scene.lists.hud_view.unwrap();

        world.kept_huds = Some(vec![back_id]);
        assert!(world.hud_put_away(front) && !world.hud_put_away(back));
        assert_eq!(listed(&mut scene, &world), [back]);
        let view = scene.lists.hud_view.unwrap();
        assert!(
            view.max_x - view.min_x < whole.max_x - whole.min_x,
            "measured on the HUD that stays"
        );
        assert_eq!(scene.hud_pick(&world, cursor, true).unwrap().0, back);
        assert_eq!(scene.hud_click_pick(&world, cursor).unwrap().0, back);
        assert_eq!(scene.hud_move_pick(&world, cursor), Some(back));
        assert_eq!(scene.hud_drop_pick(&world, cursor).unwrap().0, back);
        assert_eq!(scene.hud_edit_pick(&world, cursor).unwrap().0, back);
        assert_eq!(scene.hud_menu_pick(&world, cursor, true).unwrap().0, back);
        let ray = view.ray(cursor.0, cursor.1);
        assert_eq!(scene.pipette_face_at_ray(&world, ray, true, f32::INFINITY).unwrap().0, back);
        assert_eq!(scene.edit_ray_hits(&world, ray, true, true, None), [back]);
        let mut candidates = Vec::new();
        let drop = scene.resource_drop_face_at_ray(&world, ray, true, f32::INFINITY, &mut candidates);
        assert_eq!(drop.unwrap().0, back);

        // whether something would go is asked of the HUDs worn: the front one,
        // out of this frame's list, still counts, for a visible face or for
        // its floating text alone
        assert!(scene.hud_seen_besides(&world, &[back_id]));
        let mut text = |scene: &mut Scene, text: &str, alpha: u8, pass: Pass| {
            let o = world.objects.get_mut(front).unwrap();
            (o.text, o.text_color[3]) = (text.to_owned(), alpha);
            scene.gpu[front].faces[0].pass = pass;
            scene.hud_seen_besides(&world, &[back_id])
        };
        assert!(!text(&mut scene, "", 255, Pass::Hidden), "nothing to see");
        assert!(text(&mut scene, "Score", 255, Pass::Hidden));
        assert!(!text(&mut scene, "Score", 0, Pass::Hidden), "an invisible text");
        assert!(text(&mut scene, "", 0, Pass::Opaque));

        // a child prim stays or goes with its root
        let back_local = world.objects.get(back).unwrap().key.local_id;
        let child = world.objects.get_mut(front).unwrap();
        child.parent_id = back_local;
        child.state = 0;
        assert!(!world.hud_put_away(front));
        world.kept_huds = Some(Vec::new());
        assert!(world.hud_put_away(front) && world.hud_put_away(back));
        assert!(listed(&mut scene, &world).is_empty() && scene.lists.hud_view.is_none());
        world.kept_huds = None;
        assert_eq!(listed(&mut scene, &world), both);
    }

    /// The photo's isolation: what is seen of a HUD takes the click that
    /// chooses it, an invisible button lets it through to the scene, and
    /// the HUDs chosen are outlined while choosing, not after.
    #[test]
    fn choosing_for_a_photo_takes_what_is_seen_of_a_hud_and_outlines_it() {
        let (mut world, mut scene, front, back) = two_huds();
        let cursor = (640.0, 360.0);
        let id = world.objects.get(front).unwrap().full_id;
        world.photo_isolation.set_open(true);
        world.photo_isolation.set_mode(crate::snapshot::isolate::Mode::Chosen);
        world.photo_isolation.set_picking(true);
        scene.build_huds(&world, [1280, 720], true, |_| None);
        assert_eq!(scene.hud_seen_pick(&world, cursor), Some(front));
        assert!(scene.lists.hud_select_faces.is_empty());
        world.photo_isolation.toggle_hud(id);
        scene.build_huds(&world, [1280, 720], true, |_| None);
        assert_eq!(scene.lists.hud_select_faces.len(), scene.gpu[front].faces.len());
        // a prim that ignores clicks is chosen all the same
        world.objects.get_mut(front).unwrap().click_action = crate::interaction::code::IGNORE;
        assert_eq!(scene.hud_seen_pick(&world, cursor), Some(front));
        // invisible, it lets the click through, though it still takes a press
        for idx in [front, back] {
            world.objects.get_mut(idx).unwrap().click_action = crate::interaction::code::TOUCH;
            for f in &mut Arc::make_mut(world.objects.get_mut(idx).unwrap().te.as_mut().unwrap()).faces {
                f.color[3] = 0.0;
            }
            let below = if idx == front { Some(back) } else { None };
            assert_eq!(scene.hud_seen_pick(&world, cursor), below);
        }
        assert_eq!(scene.hud_pick(&world, cursor, false).unwrap().0, front);
        world.photo_isolation.set_picking(false);
        scene.build_huds(&world, [1280, 720], true, |_| None);
        assert!(scene.lists.hud_select_faces.is_empty(), "no outline in the photo");
    }

    #[test]
    fn hud_anchors_and_linksets_ignore_avatar_pose_and_region_offset() {
        let lib = Arc::new(AvatarLibrary::load());
        let mut world = World::new(lib);
        for ev in crate::demo::events().into_iter().chain(crate::demo::hud::events()) {
            world.apply(ev);
        }
        world.hud_aspect = 2.0;
        let now = Instant::now();
        let roots: Vec<_> = (31..=38)
            .map(|p| world.objects.index_of_uuid(&crate::demo::hud::object(p, false).full_id).unwrap())
            .collect();
        let before: Vec<_> = roots
            .iter()
            .map(|&idx| Scene::object_transform(&world, idx, now, 0).unwrap())
            .collect();
        for (point, (pos, _, hud)) in (31..=38).zip(&before) {
            let o = crate::demo::hud::object(point, false);
            let anchor = world.avatar_lib.attach_points[&point].position;
            assert!(*hud);
            assert!((*pos - o.position - anchor * Vec3::new(1.0, 2.0, 1.0)).length() < 1e-5);
        }
        let avatar = world.objects.index_of_uuid(&world.agent_id).unwrap();
        let o = world.objects.get_mut(avatar).unwrap();
        o.position += Vec3::splat(500.0);
        o.rotation = Quat::from_rotation_z(1.7);
        world.agent.position += Vec3::splat(500.0);
        world.agent.yaw += 1.7;
        for (&idx, old) in roots.iter().zip(before) {
            assert_eq!(Scene::object_transform(&world, idx, now, 0).unwrap(), old);
        }
        let child = world
            .objects
            .iter()
            .find(|(_, o)| o.key.local_id == crate::demo::hud::CHILD)
            .map(|(idx, _)| idx)
            .unwrap();
        let root = roots[0];
        let (rp, rr, _) = Scene::object_transform(&world, root, now, 0).unwrap();
        let child_o = world.objects.get(child).unwrap();
        let (cp, cr, hud) = Scene::object_transform(&world, child, now, 0).unwrap();
        assert!(hud);
        assert!((cp - rp - rr * child_o.position).length() < 1e-5);
        assert!(cr.abs_diff_eq(rr * child_o.rotation, 1e-5));
    }
}

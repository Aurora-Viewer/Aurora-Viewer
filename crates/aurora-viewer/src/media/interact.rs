// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/lltoolpie.cpp, newview/lltoolpie.h
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//     with changes by shadoskill (Second Life viewer PR #6015: click, hover
//     and wheel pass-through on fully transparent page pixels)
//   newview/llviewermediafocus.cpp, newview/llviewermediafocus.h,
//   newview/llvovolume.cpp, newview/llvovolume.h
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//   newview/llviewermedia.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//     with changes by shadoskill (Second Life viewer PR #6015:
//     LLViewerMediaImpl::isTransparentAt)
//   newview/rlvactions.cpp, newview/rlvactions.h
//     Copyright (c) 2009-2020, Kitty Barnett
//     originally LGPL 2.1
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Media focus and input (LLViewerMediaFocus, LLToolPie::handleMediaClick /
//! handleMediaHover): a click on a media face focuses it (and loads it);
//! the mouse, wheel and keyboard then go to the page.

use super::pick::{self, FaceTris};
use super::*;
use std::sync::Arc;

/// CPU copy of a face for picking.
pub(super) struct CpuFace {
    positions: Vec<[f32; 3]>,
    uvs: Vec<[f32; 2]>,
    indices: Vec<u16>,
}

/// A media face under the cursor.
#[derive(Debug, Clone, Copy)]
pub struct MediaHit {
    pub key: MediaKey,
    /// LL texture coordinates on the face (after its texture transform).
    pub st: Vec2,
    /// Distance along the ray.
    pub t: f32,
}

impl MediaManager {
    /// Faces of an object for picking (the prim volume at its LOD, or the
    /// cached mesh asset), kept while the object's shape is unchanged. A
    /// local mesh preview counts as the shape, as it replaces the volume in
    /// VJLocalMeshObject (setVolume).
    fn cpu_faces(&mut self, world: &World, scene: &Scene, idx: usize) -> Option<Arc<Vec<Option<CpuFace>>>> {
        let o = world.objects.get(idx)?;
        let volume = o.visual_volume();
        let lod = scene.gpu.get(idx).map(|g| g.lod).unwrap_or(3).min(3);
        let key = volume.cache_key() ^ ((lod as u64) << 60);
        if let Some((k, faces)) = self.pick_cache.get(&o.full_id)
            && *k == key
        {
            return Some(faces.clone());
        }
        let faces: Vec<Option<CpuFace>> = if volume.is_mesh() {
            let id = volume.sculpt?.texture;
            // the finest level held (no longer read back from the disk cache)
            let mesh = scene.meshes.view(&id)?;
            aurora_assets::mesh::decode_mesh_lod(mesh.lod_section(3)?)
                .ok()?
                .into_iter()
                .map(|f| {
                    (!f.is_empty()).then_some(CpuFace {
                        positions: f.positions,
                        uvs: f.uvs,
                        indices: f.indices,
                    })
                })
                .collect()
        } else if volume.is_sculpt() {
            return None;
        } else {
            let detail = aurora_prim::volume::DETAIL_SCALES[lod as usize];
            aurora_prim::generate_volume(&volume, detail)
                .faces
                .into_iter()
                .map(|f| {
                    Some(CpuFace {
                        positions: f.positions,
                        uvs: f.uvs,
                        indices: f.indices,
                    })
                })
                .collect()
        };
        let faces = Arc::new(faces);
        if self.pick_cache.len() > 64 {
            self.pick_cache.clear();
        }
        self.pick_cache.insert(o.full_id, (key, faces.clone()));
        Some(faces)
    }

    /// The average direction a face looks to, in the prim's frame with its
    /// scale (LLVOVolume::getApproximateFaceNormal, which sums the face's
    /// normals): its triangles' normals, weighted by their area. The caller
    /// turns it with the prim's rotation. `None` without the face's shape
    /// (a sculpt, a mesh not loaded yet).
    pub fn face_normal(&mut self, world: &World, scene: &Scene, idx: usize, face: u8) -> Option<Vec3> {
        let scale = world.objects.get(idx)?.scale;
        let faces = self.cpu_faces(world, scene, idx)?;
        let f = faces.get(face as usize)?.as_ref()?;
        area_normal(&f.positions, &f.indices, scale)
    }

    /// Number of faces (texture entries) of an object: the prim volume's,
    /// or the mesh asset's submeshes once it is cached (the local mesh's
    /// during a preview).
    pub fn face_count(&self, world: &World, scene: &Scene, idx: usize) -> Option<usize> {
        let volume = world.objects.get(idx)?.visual_volume();
        if volume.is_mesh() {
            return scene.meshes.face_count(&volume.sculpt?.texture);
        }
        if volume.is_sculpt() {
            return Some(1);
        }
        Some(aurora_prim::volume::num_faces(&volume).max(1))
    }

    /// The nearest media face along a ray (objects with media data only),
    /// unless something drawn is in front (`depth_t`: distance of the
    /// picked depth).
    /// `picked`: the object the click's own pick found (a HUD's): only its
    /// faces count, as LLToolPie::handleMediaClick looks at mPick's face.
    /// A hit on a fully transparent page pixel is filtered out by the
    /// raycast itself (later triangles, of this face or faces behind
    /// it, still count): the page painted nothing there, so the press
    /// belongs to whatever is behind (LLToolPie::handleMediaClick
    /// defers likewise in Second Life viewer PR #6015 by shadoskill,
    /// indra/newview/lltoolpie.cpp, originally LGPL 2.1 only).
    pub fn hit_test(
        &mut self,
        world: &World,
        scene: &Scene,
        origin: Vec3,
        dir: Vec3,
        depth_t: Option<f32>,
        hud: bool,
        picked: Option<usize>,
    ) -> Option<MediaHit> {
        let now = Instant::now();
        let candidates: Vec<(Uuid, usize, Vec<bool>)> = self
            .objects
            .iter()
            .filter(|(_, om)| om.hud == hud && picked.is_none_or(|p| p == om.idx))
            .filter(|(_, om)| {
                !hud || scene
                    .gpu
                    .get(om.idx)
                    .is_some_and(|g| g.owner_avatar == world.objects.index_of_uuid(&world.agent_id))
                    && !world.hud_put_away(om.idx)
            })
            .filter_map(|(id, om)| {
                let d = om.data.as_ref()?;
                Some((
                    *id,
                    om.idx,
                    d.faces.iter().map(|f| f.as_ref().is_some_and(|e| !e.url().is_empty())).collect(),
                ))
            })
            .collect();
        let mut best: Option<MediaHit> = None;
        for (id, idx, with_media) in candidates {
            let Some(o) = world.objects.get(idx) else {
                continue;
            };
            if !self.build_mode && o.click_action == crate::interaction::code::IGNORE {
                continue;
            }
            let Some((pos, rot, _)) = Scene::object_transform(world, idx, now, 0) else {
                continue;
            };
            // the size drawn, as the object picking takes it
            // (`Scene::face_hit_in`): a HUD resized on this screen only (the
            // HUD key + wheel) or a size still easing in (#4111: its links
            // were clicked off the cursor, sized as the simulator has it)
            let model = Mat4::from_scale_rotation_translation(world.visual_scale_at(idx, now), rot, pos);
            let Some(faces) = self.cpu_faces(world, scene, idx) else {
                continue;
            };
            // A face at alpha 0 is not a media hit, except on a HUD.
            // On a left press Firestorm picks alpha-0 faces through the
            // transparent pick (LLToolPie::handleMouseDown, lltoolpie.cpp:125),
            // with or without the special cursor, and
            // LLToolPie::handleMediaClick gives the click to the hidden
            // face's page whenever that pick finds the face. A HUD keeps that
            // for click, hover and the wheel, but only on a prim with the
            // special cursor (specialHoverCursor: physics, a touch script, a
            // click action; #2967). A plain hidden HUD panel still lets the
            // press through. Hover and the wheel call hit_test with no pick,
            // so the gate is `hud`, not `picked`.
            // The world search is different. It tests every media face along
            // the ray, with a 0.15 m depth allowance below, where Firestorm
            // looks only at the one face its pick found. So a hidden media
            // face just behind the screen, or in front of it where the pick
            // priority would skip it, took the click (#5483). Skipping a
            // hidden face in the world, even when the pick finds it, is a
            // deliberate difference: an invisible page cannot be used. The
            // depth allowance is why the search needs the rule. Build mode
            // still reaches the hidden face.
            let special_cursor = crate::interaction::special_hover_cursor(o);
            let shown = |fi: usize| self.build_mode || (hud && special_cursor) || o.te.as_ref().is_none_or(|te| te.face(fi).color[3] > 0.0);
            let tris = faces.iter().enumerate().filter_map(|(fi, f)| {
                let f = f.as_ref()?;
                (with_media.get(fi).copied().unwrap_or(false) && shown(fi)).then_some(FaceTris {
                    face: fi,
                    positions: &f.positions,
                    uvs: &f.uvs,
                    indices: &f.indices,
                    accel: None,
                })
            });
            // One filtered pass: a fully transparent pixel never becomes
            // this object's hit, and later triangles of the same face
            // (a mesh folding over itself) still count.
            let Some(hit) = pick::ray_faces_filtered(
                tris,
                model,
                origin,
                dir,
                |face| scene.face_double_sided(world, o, face),
                |hit| {
                    let tf = o.te.as_ref().map(|te| *te.face(hit.face)).unwrap_or_default();
                    let st = pick::te_transform(hit.uv, [tf.scale_s, tf.scale_t], [tf.offset_s, tf.offset_t], tf.rotation);
                    !self.is_transparent_at(
                        &MediaKey::Prim {
                            object: id,
                            face: hit.face as u8,
                        },
                        st,
                    )
                },
            ) else {
                continue;
            };
            if best.is_some_and(|b: MediaHit| hit.t >= b.t) {
                continue;
            }
            let tf = o.te.as_ref().map(|te| *te.face(hit.face)).unwrap_or_default();
            let st = pick::te_transform(hit.uv, [tf.scale_s, tf.scale_t], [tf.offset_s, tf.offset_t], tf.rotation);
            best = Some(MediaHit {
                key: MediaKey::Prim {
                    object: id,
                    face: hit.face as u8,
                },
                st,
                t: hit.t,
            });
        }
        match best {
            // hidden behind something closer
            Some(hit) if depth_t.is_some_and(|d| d < hit.t - 0.15) => None,
            first => first,
        }
    }

    /// Pixel of the media under texture coordinates.
    fn pixel(&self, key: &MediaKey, st: Vec2) -> Option<(i32, i32)> {
        let m = self.find(key)?;
        let p = m.plugin.as_ref()?;
        let tex = p.texture_size();
        let media = p.media_size();
        if media.0 <= 0 || media.1 <= 0 {
            return None;
        }
        Some(pick::media_pixel(st, tex, media))
    }

    /// The displayed frame's pixel under texture coordinates is fully
    /// transparent (the page painted no background there), so the
    /// click, hover and wheel belong to whatever is behind the face.
    /// Reads the alpha mask kept in step with the texture upload
    /// (`upload_textures`), never the plugin's newer frame: an upload
    /// deferred for budget leaves the displayed frame's alpha in
    /// force. Port of LLViewerMediaImpl::isTransparentAt (Second Life
    /// viewer PR #6015 by shadoskill, indra/newview/llviewermedia.cpp,
    /// originally LGPL 2.1 only).
    ///
    /// Justified difference from the rendering reference: the Second Life
    /// viewer's Default release has no transparent media background and
    /// keeps every click on the page (AGENTS.md section 2). The behaviour
    /// follows that open PR instead, behind the off-by-default
    /// `transparent_background` setting; with the setting off this returns
    /// false and the page keeps the Default release's result.
    fn is_transparent_at(&self, key: &MediaKey, st: Vec2) -> bool {
        if !self.transparent_background {
            return false;
        }
        #[cfg(test)]
        if let Some(test) = self.test_transparent {
            return test(key, st);
        }
        let Some(m) = self.find(key) else {
            return false;
        };
        if !m.texture.ready || m.plugin.is_none() {
            // stopped or unloaded: publish drops the texture override, so
            // the old mask must not catch clicks on the visible fallback
            return false;
        }
        let (mw, mh) = m.texture.mask.dims();
        if mw == 0 || mh == 0 {
            return false;
        }
        let (x, y) = pick::media_pixel(st, (m.texture.size.0 as i32, m.texture.size.1 as i32), (mw as i32, mh as i32));
        m.texture.mask.transparent(x, y)
    }

    /// Whether the displayed frame of `object`'s `face` is fully
    /// transparent at texture coordinates `st` (the HUD picks'
    /// filter, `scene::hud`).
    pub fn pixel_transparent(&self, object: Uuid, face: u8, st: Vec2) -> bool {
        self.is_transparent_at(&MediaKey::Prim { object, face }, st)
    }

    /// May the agent click this face (RLVa)? perms_interact is not checked
    /// here: LLToolPie::handleMediaClick gives the click to the page anyway
    /// and LLVOVolume::mediaNavigated only refuses the navigation it leads
    /// to (`MediaImpl::may_navigate`). Refusing the click sent it to the
    /// object's script instead: a HUD page with interaction set to nobody
    /// closed at the first click. RLVa asks nothing either
    /// (handleMediaClick runs before RlvActions::canInteract and canTouch
    /// are asked): only under @interact is no face picked at all, a HUD's
    /// included (`World::rlva_drops_picks`).
    fn may_touch(&self, world: &World, key: &MediaKey) -> bool {
        let MediaKey::Prim { object, .. } = key else {
            return false;
        };
        self.objects.contains_key(object) && !(world.rlva.enabled() && world.rlva_drops_picks())
    }

    /// Owner and group of the linkset of a media face, from its
    /// ObjectPropertiesFamily (asked as the pointer comes on it,
    /// `has_media`), or the owner the object update gave.
    fn owner_of(&self, world: &World, key: &MediaKey, props: &HashMap<Uuid, aurora_net::build::ObjectProps>) -> Option<(Uuid, Uuid)> {
        let MediaKey::Prim { object, .. } = key else {
            return None;
        };
        let idx = self.objects.get(object)?.idx;
        let root = crate::interaction::root(world, idx).map_or(idx, |(r, _)| r);
        let o = world.objects.get(root)?;
        props
            .get(&o.full_id)
            .map(|p| (p.owner_id, p.group_id))
            .or_else(|| (!o.owner_id.is_nil()).then_some((o.owner_id, Uuid::nil())))
    }

    /// Whether the prim `idx` shows prim media.
    pub fn has_media(&self, world: &World, idx: usize) -> bool {
        world.objects.get(idx).is_some_and(|o| self.objects.contains_key(&o.full_id))
    }

    /// Left press in the world. Returns true when a media face took it.
    pub fn on_click(
        &mut self,
        world: &World,
        scene: &Scene,
        ray: (Vec3, Vec3),
        depth_t: Option<f32>,
        settings: &MediaSettings,
        mods: Modifiers,
        hud: bool,
        picked: Option<usize>,
        props: &HashMap<Uuid, aurora_net::build::ObjectProps>,
    ) -> bool {
        if !settings.enabled || !settings.prim_media {
            return false;
        }
        let Some(hit) = self.hit_test(world, scene, ray.0, ray.1, depth_t, hud, picked) else {
            self.unfocus();
            return false;
        };
        let position = Some(ray.0 + ray.1 * hit.t);
        if !self.may_touch(world, &hit.key) {
            return false;
        }
        let owner = self.owner_of(world, &hit.key, props);
        let is_friend = |id: &Uuid| world.social.is_friend(id);
        let in_group = |id: &Uuid| world.groups.groups.iter().any(|g| g.id == *id);
        let clicked = first_click::Clicked {
            hud,
            owner,
            agent: world.agent_id,
            is_friend: &is_friend,
            in_group: &in_group,
            parcel: position
                .filter(|_| !hud)
                .and_then(|at| world.on_agent_parcel(at).filter(|on| *on))
                .and(world.parcel.as_ref())
                .map(|p| (p.owner_id, p.group_id)),
        };
        let already = self.focus == Some(hit.key);
        if !already {
            self.unfocus();
            self.focus = Some(hit.key);
            self.last_surface = position;
            let Some(m) = self.find_mut(&hit.key) else {
                return false;
            };
            // LLViewerMediaFocus::setFocusFace: load it if needed
            if !m.wanted {
                m.wanted = true;
                if let Some(u) = m.entry.as_ref().map(|e| e.url().to_string())
                    && !u.is_empty()
                    && u != m.url
                {
                    m.navigate(&u);
                }
            }
            m.failed = None;
            if let Some(p) = m.plugin.as_mut() {
                p.focus(true);
            }
            let face_asks = m.entry.as_ref().is_some_and(|e| e.first_click_interact);
            let first_click = first_click::allowed(settings.first_click_interact, &settings.first_click, face_asks, &clicked);
            if !first_click || !m.is_loaded() {
                return true;
            }
        }
        self.last_surface = position;
        if let Some((x, y)) = self.pixel(&hit.key, hit.st) {
            self.last_pixel = Some((x, y));
            if let Some(m) = self.find_mut(&hit.key)
                && let Some(p) = m.plugin.as_mut()
            {
                p.focus(true);
                p.mouse_event(MouseEvent::Down, 0, x, y, mods);
                m.mouse_down = true;
                m.user_nav = true;
            }
        }
        true
    }

    /// Left release: mouse up on the focused media.
    pub fn on_release(&mut self, mods: Modifiers) {
        let pos = self.last_pixel;
        if let Some(m) = self.focused_mut()
            && m.mouse_down
        {
            m.mouse_down = false;
            if let (Some(p), Some((x, y))) = (m.plugin.as_mut(), pos) {
                p.mouse_event(MouseEvent::Up, 0, x, y, mods);
            }
        }
    }

    /// Cursor moved over the world: mouse moves for the focused media.
    /// Returns the plugin's cursor name when the cursor is over it.
    pub fn on_hover(
        &mut self,
        world: &World,
        scene: &Scene,
        ray: (Vec3, Vec3),
        depth_t: Option<f32>,
        mods: Modifiers,
        hud: bool,
    ) -> Option<String> {
        let focus = self.focus?;
        let hit = self
            .hit_test(world, scene, ray.0, ray.1, depth_t, hud, None)
            .filter(|h| h.key == focus)?;
        let position = Some(ray.0 + ray.1 * hit.t);
        if !self.may_touch(world, &focus) {
            self.unfocus();
            return None;
        }
        self.last_surface = position;
        let (x, y) = self.pixel(&focus, hit.st)?;
        if self.last_pixel != Some((x, y)) {
            self.last_pixel = Some((x, y));
            if let Some(p) = self.focused_mut().and_then(|m| m.plugin.as_mut()) {
                p.mouse_event(MouseEvent::Move, 0, x, y, mods);
            }
        }
        self.focused().map(|m| m.cursor.clone())
    }

    /// Wheel over the focused media (true: used).
    pub fn on_scroll(
        &mut self,
        world: &World,
        scene: &Scene,
        ray: (Vec3, Vec3),
        depth_t: Option<f32>,
        clicks: f32,
        mods: Modifiers,
        hud: bool,
    ) -> bool {
        let Some(focus) = self.focus else {
            return false;
        };
        let Some(hit) = self
            .hit_test(world, scene, ray.0, ray.1, depth_t, hud, None)
            .filter(|h| h.key == focus)
        else {
            return false;
        };
        let position = Some(ray.0 + ray.1 * hit.t);
        if !self.may_touch(world, &focus) {
            self.unfocus();
            return false;
        }
        self.last_surface = position;
        let Some((x, y)) = self.pixel(&focus, hit.st) else {
            return false;
        };
        if let Some(p) = self.focused_mut().and_then(|m| m.plugin.as_mut()) {
            // LL passes wheel clicks (down = positive)
            p.scroll_event(x, y, 0, (-clicks).round() as i32, mods);
        }
        true
    }

    /// A key while a media has focus (true: used). Escape releases it.
    pub fn on_key(
        &mut self,
        world: &World,
        letter: Option<char>,
        code: winit::keyboard::KeyCode,
        scancode: u32,
        pressed: bool,
        repeat: bool,
        text: Option<&str>,
        mods: Modifiers,
    ) -> bool {
        self.enforce_focus(world);
        if self.focus.is_none() {
            return false;
        }
        if pressed && code == winit::keyboard::KeyCode::Escape {
            self.unfocus();
            return true;
        }
        let Some(p) = self.focused_mut().and_then(|m| m.plugin.as_mut()) else {
            return pressed;
        };
        keys::edit(p, letter, code, pressed, repeat, mods).is_some()
            || keys::forward(p, code, scancode, pressed, repeat, text, mods)
            || pressed
    }

    /// Release the focus (LLViewerMediaFocus::clearFocus) of a prim RLVa
    /// lets no longer be touched, or of a HUD that is hidden since its lock
    /// was released (`World::hud_put_away`): an unseen page would keep the
    /// keyboard.
    pub fn enforce_focus(&mut self, world: &World) {
        let lost = |key: MediaKey| match key {
            MediaKey::Prim { object, .. } => {
                !self.may_touch(world, &key) || world.objects.index_of_uuid(&object).is_some_and(|idx| world.hud_put_away(idx))
            }
            _ => false,
        };
        if world.rlva.enabled() && self.focus.is_some_and(lost) {
            self.unfocus();
        }
    }

    /// Release the focus (LLViewerMediaFocus::clearFocus).
    pub fn unfocus(&mut self) {
        if let Some(m) = self.focused_mut() {
            m.mouse_down = false;
            if let Some(p) = m.plugin.as_mut() {
                p.focus(false);
            }
        }
        self.focus = None;
        self.last_pixel = None;
        self.last_surface = None;
    }
}

/// The area-weighted normal of triangles (counter-clockwise faces look
/// out, as the volume generator winds them), positions scaled first.
fn area_normal(positions: &[[f32; 3]], indices: &[u16], scale: Vec3) -> Option<Vec3> {
    let at = |i: u16| positions.get(i as usize).map(|p| Vec3::from(*p) * scale);
    let mut sum = Vec3::ZERO;
    for &[i, j, k] in indices.as_chunks::<3>().0 {
        if let (Some(a), Some(b), Some(c)) = (at(i), at(j), at(k)) {
            sum += (b - a).cross(c - a);
        }
    }
    sum.try_normalize()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn face_normals_follow_the_generated_normals_and_the_scale() {
        let boxp = aurora_prim::RawShape {
            path_curve: aurora_prim::params::LL_PCODE_PATH_LINE,
            profile_curve: aurora_prim::params::LL_PCODE_PROFILE_SQUARE,
            path_scale_x: 100,
            path_scale_y: 100,
            ..Default::default()
        }
        .to_params();
        let mesh = aurora_prim::generate_volume(&boxp, 1.0);
        for f in &mesh.faces {
            let given = f.normals.iter().map(|n| Vec3::from(*n)).sum::<Vec3>().normalize();
            let n = area_normal(&f.positions, &f.indices, Vec3::ONE).unwrap();
            assert!(n.dot(given) > 0.99, "{n} vs {given}");
        }
        // a flat panel: stretching it does not tilt a side's normal
        let f = &mesh.faces[1];
        let given = f.normals.iter().map(|n| Vec3::from(*n)).sum::<Vec3>().normalize();
        let n = area_normal(&f.positions, &f.indices, Vec3::new(0.1, 4.0, 2.25)).unwrap();
        assert!(n.dot(given) > 0.99);
        assert_eq!(area_normal(&[], &[0, 1, 2], Vec3::ONE), None);
    }

    #[test]
    fn hud_press_reaches_media_behind_a_plain_invisible_panel() {
        let (mut world, mut scene, front, back) = crate::scene::picking::tests::scene_with_two_objects();
        let own = world.objects.index_of_uuid(&world.agent_id).unwrap();
        let parent = world.objects.get(own).unwrap().key.local_id;
        let mut media = MediaManager::default();
        for (idx, x) in [(front, 3.0), (back, 7.0)] {
            let o = world.objects.get_mut(idx).unwrap();
            o.parent_id = parent;
            o.state = 31u8.rotate_left(4);
            o.position = Vec3::new(x, 0.0, 0.0);
            o.click_action = crate::interaction::code::NONE;
            o.update_flags = 0;
            let id = o.full_id;
            let cache_key = o.visual_volume().cache_key() ^ (3u64 << 60);
            let key = MediaKey::Prim { object: id, face: 0 };
            media.objects.insert(
                id,
                ObjMedia {
                    idx,
                    data: Some(ObjectMediaData {
                        faces: vec![Some(MediaEntry {
                            current_url: "https://example.invalid/media".into(),
                            ..Default::default()
                        })],
                        ..Default::default()
                    }),
                    hud: true,
                    ..Default::default()
                },
            );
            media
                .impls
                .push(MediaImpl::new(key, "https://example.invalid/media".into(), "text/html".into()));
            media.pick_cache.insert(
                id,
                (
                    cache_key,
                    Arc::new(vec![Some(CpuFace {
                        positions: vec![[-0.5, -0.5, -0.5], [-0.5, 0.5, -0.5], [-0.5, 0.5, 0.5], [-0.5, -0.5, 0.5]],
                        uvs: vec![[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]],
                        indices: vec![0, 2, 1, 0, 3, 2],
                    })]),
                ),
            );
            let g = &mut scene.gpu[idx];
            g.hud = true;
            g.lod = 3;
            g.owner_avatar = Some(own);
            g.center = o.position;
            g.radius = 1.0;
        }
        for idx in [front, back] {
            // the server marks a face with prim media (TEM_MEDIA_MASK)
            Arc::make_mut(world.objects.get_mut(idx).unwrap().te.as_mut().unwrap()).faces[0].media_flags |= 1;
        }
        Arc::make_mut(world.objects.get_mut(front).unwrap().te.as_mut().unwrap()).faces[0].color[3] = 0.0;
        crate::scene::picking::tests::index_test_objects(&mut scene);
        scene.build_huds(&world, [1280, 720], true, |_| None);
        let cursor = (640.0, 360.0);
        let press = |media: &mut MediaManager, world: &World, scene: &Scene| {
            let (idx, point, ray) = scene.hud_click_pick(world, cursor).unwrap();
            let distance = (point - ray.0).dot(ray.1);
            assert!(media.on_click(
                world,
                scene,
                ray,
                Some(distance),
                &MediaSettings::default(),
                Modifiers::default(),
                true,
                Some(idx),
                &HashMap::new(),
            ));
            idx
        };
        assert_eq!(press(&mut media, &world, &scene), back);
        assert_eq!(
            media.focus,
            Some(MediaKey::Prim {
                object: world.objects.get(back).unwrap().full_id,
                face: 0
            })
        );

        // A touch script makes the transparent front face a deliberate clicker.
        world.objects.get_mut(front).unwrap().update_flags = crate::ui::context::flags::HANDLE_TOUCH;
        assert_eq!(press(&mut media, &world, &scene), front);
        // Hover and the wheel call hit_test with no pick, even over a HUD.
        // After the press has focused the hidden face, they must still find it.
        let (_idx, _point, ray) = scene.hud_click_pick(&world, cursor).unwrap();
        let hover = media
            .hit_test(&world, &scene, ray.0, ray.1, None, true, None)
            .expect("HUD hover and the wheel still reach the hidden face");
        match hover.key {
            MediaKey::Prim { object, .. } => {
                assert_eq!(world.objects.get(front).unwrap().full_id, object);
            }
            other => panic!("expected a prim hit, got {other:?}"),
        }

        // The front HUD is hidden beside the back one, which RLVa locks: its
        // page takes neither the pointer nor the keyboard any more.
        world.rlva_configure(true);
        media.enforce_focus(&world);
        assert!(media.focus.is_some(), "a HUD on screen keeps the focus");
        world.kept_huds = Some(vec![world.objects.get(back).unwrap().full_id]);
        scene.build_huds(&world, [1280, 720], true, |_| None);
        media.enforce_focus(&world);
        assert_eq!(media.focus, None);
        let hover = media.hit_test(&world, &scene, ray.0, ray.1, None, true, None);
        let id = world.objects.get(back).unwrap().full_id;
        assert!(matches!(hover.map(|h| h.key), Some(MediaKey::Prim { object, .. }) if object == id));
    }

    /// A HUD resized on this screen only (the HUD key + wheel): a click on
    /// its page lands where the page is drawn under the cursor (#4111).
    #[test]
    fn a_locally_resized_hud_takes_media_clicks_where_it_is_drawn() {
        let (mut world, mut scene, front, _) = crate::scene::picking::tests::scene_with_two_objects();
        let own = world.objects.index_of_uuid(&world.agent_id).unwrap();
        let parent = world.objects.get(own).unwrap().key.local_id;
        let o = world.objects.get_mut(front).unwrap();
        o.parent_id = parent;
        o.state = 31u8.rotate_left(4);
        o.position = Vec3::new(3.0, 0.0, 0.0);
        o.rotation = glam::Quat::IDENTITY;
        o.scale = Vec3::splat(0.4);
        o.click_action = crate::interaction::code::NONE;
        o.update_flags = 0;
        let id = o.full_id;
        let cache_key = o.visual_volume().cache_key() ^ (3u64 << 60);
        let face = &mut Arc::make_mut(o.te.as_mut().unwrap()).faces[0];
        face.color[3] = 1.0;
        // the server marks a face with prim media (TEM_MEDIA_MASK); its
        // texture not repeated, offset or turned: st is the face's uv
        face.media_flags |= 1;
        (face.scale_s, face.scale_t, face.offset_s, face.offset_t, face.rotation) = (1.0, 1.0, 0.0, 0.0, 0.0);
        let mut media = MediaManager::default();
        media.objects.insert(
            id,
            ObjMedia {
                idx: front,
                data: Some(ObjectMediaData {
                    faces: vec![Some(MediaEntry {
                        current_url: "https://example.invalid/media".into(),
                        ..Default::default()
                    })],
                    ..Default::default()
                }),
                hud: true,
                ..Default::default()
            },
        );
        media.pick_cache.insert(
            id,
            (
                cache_key,
                Arc::new(vec![Some(CpuFace {
                    positions: vec![[-0.5, -0.5, -0.5], [-0.5, 0.5, -0.5], [-0.5, 0.5, 0.5], [-0.5, -0.5, 0.5]],
                    uvs: vec![[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]],
                    indices: vec![0, 2, 1, 0, 3, 2],
                })]),
            ),
        );
        let g = &mut scene.gpu[front];
        g.hud = true;
        g.lod = 3;
        g.owner_avatar = Some(own);
        g.center = Vec3::new(3.0, 0.0, 0.0);
        g.radius = 1.0;
        crate::scene::picking::tests::index_test_objects(&mut scene);
        // twice its size on this screen; the simulator's stays 40 cm
        world.hud_scales.set(id, 2.0);
        world.dirty_hud(front);
        scene.build_huds(&world, [1280, 720], true, |_| None);
        let now = Instant::now();
        assert_eq!(world.visual_scale_at(front, now), Vec3::splat(0.8));
        // the cursor over the page drawn at uv (0.7, 0.3) (sized as the
        // simulator has it, the page under it was at uv (0.9, 0.1))
        let (pos, rot, _) = Scene::object_transform(&world, front, now, 0).unwrap();
        let drawn = pos + rot * (Vec3::new(-0.5, 0.2, -0.2) * 0.8);
        let view = scene.lists.hud_view.expect("a HUD view");
        let [x, y] = view.pixel(drawn);
        let (picked, point, ray) = scene.hud_click_pick(&world, (x, y)).expect("the HUD under the cursor");
        assert_eq!(picked, front);
        let distance = (point - ray.0).dot(ray.1);
        let hit = media
            .hit_test(&world, &scene, ray.0, ray.1, Some(distance), true, Some(picked))
            .expect("the page takes the click");
        assert!((hit.st - Vec2::new(0.7, 0.3)).length() < 1e-3, "clicked st {:?}", hit.st);
    }

    #[test]
    fn a_media_face_at_alpha_zero_lets_the_world_click_through_even_when_its_prim_is_touchable() {
        let library = Arc::new(crate::scene::avatar::AvatarLibrary::load());
        let mut world = World::new(library.clone());
        for event in crate::demo::events().into_iter().chain(crate::demo::action_events()) {
            world.apply(event);
        }
        let idx = world.objects.index_of_uuid(&crate::demo::action_id(970)).unwrap();
        let object = world.objects.get_mut(idx).unwrap();
        object.position = Vec3::X * 3.0;
        // facing the ray
        object.rotation = glam::Quat::from_rotation_z(std::f32::consts::PI);
        object.scale = Vec3::ONE;
        object.click_action = 0;
        object.update_flags = 0;
        let id = object.full_id;
        let cache_key = object.visual_volume().cache_key() ^ (3u64 << 60);
        let scene = Scene::new(std::path::PathBuf::new(), library);
        let mut media = MediaManager::default();
        media.objects.insert(
            id,
            ObjMedia {
                idx,
                data: Some(ObjectMediaData {
                    faces: vec![Some(MediaEntry {
                        current_url: "https://example.invalid/media".into(),
                        ..Default::default()
                    })],
                    ..Default::default()
                }),
                ..Default::default()
            },
        );
        media.pick_cache.insert(
            id,
            (
                cache_key,
                Arc::new(vec![Some(CpuFace {
                    positions: vec![[0.0, -0.5, -0.5], [0.0, 0.5, -0.5], [0.0, 0.5, 0.5], [0.0, -0.5, 0.5]],
                    uvs: vec![[0.0; 2]; 4],
                    indices: vec![0, 1, 2, 0, 2, 3],
                })]),
            ),
        );
        let set_alpha = |world: &mut World, alpha: f32| {
            let o = world.objects.get_mut(idx).unwrap();
            let mut te = o.te.as_deref().cloned().unwrap_or_default();
            for f in &mut te.faces {
                f.color[3] = alpha;
            }
            o.te = Some(Arc::new(te));
        };
        set_alpha(&mut world, 1.0);
        assert!(media.hit_test(&world, &scene, Vec3::ZERO, Vec3::X, None, false, None).is_some());
        // a click whose own pick found another object in front (a HUD button
        // with a partly transparent texture) is not the media's
        assert!(
            media
                .hit_test(&world, &scene, Vec3::ZERO, Vec3::X, None, false, Some(idx))
                .is_some()
        );
        assert!(
            media
                .hit_test(&world, &scene, Vec3::ZERO, Vec3::X, None, false, Some(idx + 1))
                .is_none()
        );
        // a web HUD's collapsed panel: hidden in front of its root button
        set_alpha(&mut world, 0.0);
        assert!(media.hit_test(&world, &scene, Vec3::ZERO, Vec3::X, None, false, None).is_none());
        // a touch script does not make the hidden face a media hit in the
        // world search (#5483)...
        world.objects.get_mut(idx).unwrap().update_flags = crate::ui::context::flags::HANDLE_TOUCH;
        assert!(media.hit_test(&world, &scene, Vec3::ZERO, Vec3::X, None, false, None).is_none());
        // build mode still selects it, and a visible face still does
        media.build_mode = true;
        assert!(media.hit_test(&world, &scene, Vec3::ZERO, Vec3::X, None, false, None).is_some());
        media.build_mode = false;
        set_alpha(&mut world, 1.0);
        assert!(media.hit_test(&world, &scene, Vec3::ZERO, Vec3::X, None, false, None).is_some());
    }

    /// The GPS tablet (#5483): a hidden media face sits in front of the
    /// visible screen, on a prim whose touch script sets the special
    /// cursor. The hidden face must not take the left click, so object
    /// Touch reaches the screen.
    #[test]
    fn a_hidden_media_face_in_front_of_a_visible_one_lets_the_click_through() {
        let library = Arc::new(crate::scene::avatar::AvatarLibrary::load());
        let mut world = World::new(library.clone());
        for event in crate::demo::events().into_iter().chain(crate::demo::action_events()) {
            world.apply(event);
        }
        let idx = world.objects.index_of_uuid(&crate::demo::action_id(970)).unwrap();
        let object = world.objects.get_mut(idx).unwrap();
        object.position = Vec3::X * 3.0;
        object.rotation = glam::Quat::from_rotation_z(std::f32::consts::PI);
        object.scale = Vec3::ONE;
        object.click_action = 0;
        object.update_flags = crate::ui::context::flags::HANDLE_TOUCH;
        let id = object.full_id;
        let cache_key = object.visual_volume().cache_key() ^ (3u64 << 60);
        let scene = Scene::new(std::path::PathBuf::new(), library);
        let mut media = MediaManager::default();
        media.objects.insert(
            id,
            ObjMedia {
                idx,
                data: Some(ObjectMediaData {
                    faces: vec![
                        Some(MediaEntry {
                            current_url: "https://example.invalid/media".into(),
                            ..Default::default()
                        }),
                        None,
                    ],
                    ..Default::default()
                }),
                ..Default::default()
            },
        );
        let quad = |x: f32| {
            Some(CpuFace {
                positions: vec![[x, -0.5, -0.5], [x, 0.5, -0.5], [x, 0.5, 0.5], [x, -0.5, 0.5]],
                uvs: vec![[0.0; 2]; 4],
                indices: vec![0, 1, 2, 0, 2, 3],
            })
        };
        // local +X, after the half turn, is toward the ray's origin: the
        // media face is the nearer one
        media.pick_cache.insert(id, (cache_key, Arc::new(vec![quad(0.25), quad(0.0)])));
        let mut te = world.objects.get(idx).unwrap().te.as_deref().cloned().unwrap_or_default();
        te.faces[0].color[3] = 0.0;
        te.faces[1].color[3] = 1.0;
        world.objects.get_mut(idx).unwrap().te = Some(Arc::new(te));
        assert!(
            media.hit_test(&world, &scene, Vec3::ZERO, Vec3::X, None, false, None).is_none(),
            "the hidden media face must not swallow the click"
        );
        let o = world.objects.get_mut(idx).unwrap();
        let mut te = o.te.as_deref().cloned().unwrap_or_default();
        te.faces[0].color[3] = 1.0;
        o.te = Some(Arc::new(te));
        let hit = media
            .hit_test(&world, &scene, Vec3::ZERO, Vec3::X, None, false, None)
            .expect("the same face takes the click once it is visible");
        assert!(matches!(hit.key, MediaKey::Prim { face: 0, .. }));
    }

    /// A fully transparent page pixel (the page painted no background
    /// there) is not a media hit, even on a visible, touchable face:
    /// the hit goes to the media face behind it, and with every face
    /// transparent there, to the world (on_click then unfocuses and
    /// lets the press fall through). `test_transparent` stands in for
    /// the running page's alpha.
    #[test]
    fn a_fully_transparent_page_pixel_lets_the_hit_through_to_the_face_behind() {
        let library = Arc::new(crate::scene::avatar::AvatarLibrary::load());
        let mut world = World::new(library.clone());
        for event in crate::demo::events().into_iter().chain(crate::demo::action_events()) {
            world.apply(event);
        }
        let idx = world.objects.index_of_uuid(&crate::demo::action_id(970)).unwrap();
        let object = world.objects.get_mut(idx).unwrap();
        object.position = Vec3::X * 3.0;
        object.rotation = glam::Quat::from_rotation_z(std::f32::consts::PI);
        object.scale = Vec3::ONE;
        object.click_action = 0;
        object.update_flags = crate::ui::context::flags::HANDLE_TOUCH;
        let id = object.full_id;
        let cache_key = object.visual_volume().cache_key() ^ (3u64 << 60);
        let scene = Scene::new(std::path::PathBuf::new(), library);
        let entry = || {
            Some(MediaEntry {
                current_url: "https://example.invalid/media".into(),
                ..Default::default()
            })
        };
        let mut media = MediaManager::default();
        media.objects.insert(
            id,
            ObjMedia {
                idx,
                data: Some(ObjectMediaData {
                    faces: vec![entry(), entry()],
                    ..Default::default()
                }),
                ..Default::default()
            },
        );
        let quad = |x: f32| {
            Some(CpuFace {
                positions: vec![[x, -0.5, -0.5], [x, 0.5, -0.5], [x, 0.5, 0.5], [x, -0.5, 0.5]],
                uvs: vec![[0.0; 2]; 4],
                indices: vec![0, 1, 2, 0, 2, 3],
            })
        };
        // local +X, after the half turn, is toward the ray's origin:
        // face 0 is the nearer media face, face 1 behind it
        media.pick_cache.insert(id, (cache_key, Arc::new(vec![quad(0.25), quad(0.0)])));
        let front = MediaKey::Prim { object: id, face: 0 };
        let back = MediaKey::Prim { object: id, face: 1 };
        // both faces opaque: the front one takes the hit
        let hit = media
            .hit_test(&world, &scene, Vec3::ZERO, Vec3::X, None, false, None)
            .expect("the front face takes the hit");
        assert_eq!(hit.key, front);
        // with the setting off the page keeps its opaque canvas
        media.test_transparent = Some(|_, _| true);
        assert!(
            media.hit_test(&world, &scene, Vec3::ZERO, Vec3::X, None, false, None).is_some(),
            "the setting off keeps the page opaque"
        );
        media.transparent_background = true;
        // the front page transparent at the pixel: the face behind takes it
        media.test_transparent = Some(|k, _| matches!(k, MediaKey::Prim { face: 0, .. }));
        let hit = media
            .hit_test(&world, &scene, Vec3::ZERO, Vec3::X, None, false, None)
            .expect("the face behind takes the hit through the transparent pixel");
        assert_eq!(hit.key, back);
        // every face transparent there: no media hit at all
        media.test_transparent = Some(|_, _| true);
        assert!(media.hit_test(&world, &scene, Vec3::ZERO, Vec3::X, None, false, None).is_none());
    }

    /// Near and far triangles of one material face: the near quad's
    /// pixels (st.x < 0.5) are transparent, the far quad behind it
    /// (same face, st.x >= 0.5 there) is the hit, in one filtered pass.
    #[test]
    fn a_transparent_triangle_lets_the_far_triangle_of_the_same_face_take_the_hit() {
        let library = Arc::new(crate::scene::avatar::AvatarLibrary::load());
        let mut world = World::new(library.clone());
        for event in crate::demo::events().into_iter().chain(crate::demo::action_events()) {
            world.apply(event);
        }
        let idx = world.objects.index_of_uuid(&crate::demo::action_id(970)).unwrap();
        let object = world.objects.get_mut(idx).unwrap();
        object.position = Vec3::X * 3.0;
        object.rotation = glam::Quat::from_rotation_z(std::f32::consts::PI);
        object.scale = Vec3::ONE;
        object.click_action = 0;
        let id = object.full_id;
        let mut te = object.te.as_deref().cloned().unwrap_or_default();
        te.faces[0].color[3] = 1.0;
        object.te = Some(Arc::new(te));
        let cache_key = object.visual_volume().cache_key() ^ (3u64 << 60);
        let scene = Scene::new(std::path::PathBuf::new(), library);
        let mut media = MediaManager::default();
        media.objects.insert(
            id,
            ObjMedia {
                idx,
                data: Some(ObjectMediaData {
                    faces: vec![Some(MediaEntry {
                        current_url: "https://example.invalid/media".into(),
                        ..Default::default()
                    })],
                    ..Default::default()
                }),
                ..Default::default()
            },
        );
        // one face, two quads: the near quad (local x 0.25, uvs 0..0.5)
        // folds over the far quad (local x 0, uvs 0.5..1) of the same face
        let face = CpuFace {
            positions: vec![
                [0.25, -0.5, -0.5],
                [0.25, 0.5, -0.5],
                [0.25, 0.5, 0.5],
                [0.25, -0.5, 0.5],
                [0.0, -0.5, -0.5],
                [0.0, 0.5, -0.5],
                [0.0, 0.5, 0.5],
                [0.0, -0.5, 0.5],
            ],
            uvs: vec![
                [0.0, 0.0],
                [0.5, 0.0],
                [0.5, 1.0],
                [0.0, 1.0],
                [0.5, 0.0],
                [1.0, 0.0],
                [1.0, 1.0],
                [0.5, 1.0],
            ],
            indices: vec![0, 1, 2, 0, 2, 3, 4, 5, 6, 4, 6, 7],
        };
        media.pick_cache.insert(id, (cache_key, Arc::new(vec![Some(face)])));
        // nothing transparent: the near quad takes the hit
        let hit = media
            .hit_test(&world, &scene, Vec3::ZERO, Vec3::X, None, false, None)
            .expect("the near quad takes the hit");
        assert!(hit.t < 2.9, "near hit at t {}, expected the near quad", hit.t);
        // the near quad's pixels transparent: the far quad of the same
        // face takes the hit, no second cast and no other face needed
        media.transparent_background = true;
        media.test_transparent = Some(|_, st| st.x < 0.5);
        let hit = media
            .hit_test(&world, &scene, Vec3::ZERO, Vec3::X, None, false, None)
            .expect("the far quad of the same face takes the hit");
        assert_eq!(hit.key, MediaKey::Prim { object: id, face: 0 });
        assert!(hit.t > 2.9, "far hit at t {}, expected the far quad", hit.t);
    }

    #[test]
    fn invisible_back_of_a_media_face_cannot_steal_world_clicks() {
        let library = Arc::new(crate::scene::avatar::AvatarLibrary::load());
        let mut world = World::new(library.clone());
        for event in crate::demo::events().into_iter().chain(crate::demo::action_events()) {
            world.apply(event);
        }
        let idx = world.objects.index_of_uuid(&crate::demo::action_id(970)).unwrap();
        let object = world.objects.get_mut(idx).unwrap();
        object.position = Vec3::X * 3.0;
        object.rotation = glam::Quat::IDENTITY;
        object.scale = Vec3::ONE;
        let id = object.full_id;
        let cache_key = object.visual_volume().cache_key() ^ (3u64 << 60);
        let mut scene = Scene::new(std::path::PathBuf::new(), library);
        let mut media = MediaManager::default();
        media.objects.insert(
            id,
            ObjMedia {
                idx,
                data: Some(ObjectMediaData {
                    faces: vec![Some(MediaEntry {
                        current_url: "https://example.invalid/media".into(),
                        ..Default::default()
                    })],
                    ..Default::default()
                }),
                ..Default::default()
            },
        );
        media.pick_cache.insert(
            id,
            (
                cache_key,
                Arc::new(vec![Some(CpuFace {
                    positions: vec![[0.0, -0.5, -0.5], [0.0, 0.5, -0.5], [0.0, 0.5, 0.5], [0.0, -0.5, 0.5]],
                    uvs: vec![[0.0; 2]; 4],
                    indices: vec![0, 1, 2, 0, 2, 3],
                })]),
            ),
        );
        assert!(media.hit_test(&world, &scene, Vec3::ZERO, Vec3::X, None, false, None).is_none());
        world.objects.get_mut(idx).unwrap().rotation = glam::Quat::from_rotation_z(std::f32::consts::PI);
        assert!(media.hit_test(&world, &scene, Vec3::ZERO, Vec3::X, None, false, None).is_some());
        world.objects.get_mut(idx).unwrap().rotation = glam::Quat::IDENTITY;
        let material = Uuid::from_u128(8896);
        world.objects.get_mut(idx).unwrap().extra.render_materials = vec![(0, material)];
        scene.materials.insert(
            material,
            aurora_assets::PbrMaterial {
                double_sided: true,
                ..Default::default()
            },
        );
        assert!(media.hit_test(&world, &scene, Vec3::ZERO, Vec3::X, None, false, None).is_some());
    }
}

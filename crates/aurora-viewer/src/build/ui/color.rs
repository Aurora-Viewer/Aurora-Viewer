// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/llcolorswatch.cpp, newview/llcolorswatch.h,
//   newview/llpanelface.cpp, newview/llselectmgr.cpp, newview/llselectmgr.h
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! LLColorSwatchCtrl / LLSelectMgr color transactions: preview selected
//! faces, accept, or restore each face's original color on Cancel.
//! Firestorm llpanelface.cpp / llselectmgr.cpp, originally LGPL 2.1.

use super::{
    Env,
    common::{linear_to_srgb, srgb_to_linear},
};
use crate::build::{BuildSettings, BuildTool, edits::Extra, materials::GltfUpdate};
use crate::scene::legacy_mat::LegacyMaterial;
use crate::theme::Palette;
use crate::ui::color_picker::{Event, Rgb};
use crate::world::{World, objects::ObjKey};
use aurora_assets::material::PbrOverride;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use uuid::Uuid;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ColorTarget {
    Diffuse,
    PbrBase,
    PbrEmissive,
    Specular,
    Light(Uuid),
}

enum Original {
    Diffuse(Rgb),
    Pbr { over: PbrOverride, rgb: Rgb, alpha: f32 },
    Specular(Option<LegacyMaterial>),
    Light(Rgb),
}

struct Saved {
    object: Uuid,
    face: u8,
    original: Original,
}

pub(super) struct Session {
    target: ColorTarget,
    saved: Vec<Saved>,
    selection: Vec<ObjKey>,
    faces: HashMap<ObjKey, Vec<u8>>,
    applied: bool,
}

impl Session {
    /// See `FloaterState::follow_rekeyed`.
    pub(super) fn follow_rekeyed(&mut self, pairs: &[(ObjKey, ObjKey)]) {
        crate::build::rekey_all(&mut self.selection, pairs);
        crate::build::rekey_map(&mut self.faces, pairs);
    }
}

impl Original {
    fn rgb(&self) -> Rgb {
        match self {
            Self::Diffuse(rgb) | Self::Pbr { rgb, .. } => *rgb,
            Self::Light(rgb) => rgb.map(linear_to_srgb),
            Self::Specular(mat) => mat
                .as_ref()
                .map(|m| {
                    [
                        m.specular_color[0] as f32 / 255.0,
                        m.specular_color[1] as f32 / 255.0,
                        m.specular_color[2] as f32 / 255.0,
                    ]
                })
                .unwrap_or([1.0; 3]),
        }
    }
}

impl BuildTool {
    pub(super) fn color_swatch_response(
        &mut self,
        world: &mut World,
        env: &mut Env,
        target: ColorTarget,
        rgb: Rgb,
        swatch: egui::Response,
    ) {
        if swatch.clicked() {
            self.toggle_color_picker(world, env, target, rgb);
        }
        if self.ui.color_picker.is_open() && self.ui.color_edit.as_ref().is_some_and(|session| session.target == target) {
            self.ui.color_picker.set_origin(swatch.rect);
        }
    }

    pub(super) fn toggle_color_picker(&mut self, world: &mut World, env: &mut Env, target: ColorTarget, rgb: Rgb) {
        // Unlike LLColorSwatchCtrl::showPicker, a repeated click closes the
        // same transaction instead of resetting the original color snapshot.
        let same = self.ui.color_picker.is_open()
            && self
                .ui
                .color_edit
                .as_ref()
                .is_some_and(|session| session.target == target && session.selection == self.selection && session.faces == self.faces);
        self.cancel_color_picker(world);
        if same {
            return;
        }
        if target == ColorTarget::Specular {
            let sel = super::texture::selected(self, world);
            if self.edit_must_wait(env.scene, world, &sel) {
                return;
            }
        }
        let mut saved = Vec::new();
        if let ColorTarget::Light(id) = target {
            if let Some(idx) = world.objects.index_of_uuid(&id)
                && self.can_modify(world, idx)
                && let Some(light) = world.objects.get(idx).and_then(|o| o.extra.light)
            {
                saved.push(Saved {
                    object: id,
                    face: 0,
                    original: Original::Light([light.color[0], light.color[1], light.color[2]]),
                });
            }
        } else {
            for (idx, face) in self.sel_te(world) {
                if !self.can_modify(world, idx) {
                    continue;
                }
                let Some(object) = world.objects.get(idx) else {
                    continue;
                };
                let Some(te) = object.te.as_ref().and_then(|te| te.faces.get(face as usize)) else {
                    continue;
                };
                let original = match target {
                    ColorTarget::Diffuse => Original::Diffuse([te.color[0], te.color[1], te.color[2]]),
                    ColorTarget::Specular => {
                        self.ui.color_opened_on.insert((object.full_id, face), te.material_id);
                        Original::Specular(self.face_legacy(env, world, idx, face, te))
                    }
                    ColorTarget::PbrBase | ColorTarget::PbrEmissive => {
                        let Some(asset) = Self::gltf_asset(world, idx, face) else {
                            continue;
                        };
                        let over = Self::gltf_override(world, idx, face);
                        let mut material = env.scene.materials.get(&asset).map(|m| (*m).clone()).unwrap_or_default();
                        material.apply_override(&over);
                        let rgb = if target == ColorTarget::PbrBase {
                            [
                                material.base_color_factor[0],
                                material.base_color_factor[1],
                                material.base_color_factor[2],
                            ]
                        } else {
                            material.emissive_factor
                        };
                        Original::Pbr {
                            over,
                            rgb: rgb.map(linear_to_srgb),
                            alpha: material.base_color_factor[3],
                        }
                    }
                    ColorTarget::Light(_) => continue,
                };
                saved.push(Saved {
                    object: object.full_id,
                    face,
                    original,
                });
            }
        }
        if saved.is_empty() {
            return;
        }
        let mixed = saved.iter().any(|s| s.original.rgb() != saved[0].original.rgb());
        self.ui.color_picker.open_from(rgb, mixed, egui::Id::unique(super::INSPECTOR_ID));
        self.ui.color_sent = false;
        self.ui.color_edit = Some(Session {
            target,
            saved,
            selection: self.selection.clone(),
            faces: self.faces.clone(),
            applied: false,
        });
    }

    pub fn cancel_color_picker(&mut self, world: &mut World) {
        self.ui.color_picker.close();
        let Some(mut session) = self.ui.color_edit.take() else {
            return;
        };
        // an edit refused while the colour was tried is not sent again with
        // the old colour
        let mut before = self.ui.before_preview.values();
        if before.any(|(_, request)| request.as_ref().is_some_and(|request| request.failed)) {
            self.take_back_preview();
            session.applied &= self.ui.color_sent;
        }
        self.discard_color_edit();
        if session.applied {
            self.set_session_color(world, &session, None);
        } else if self.session_loading(world, &session) {
            self.say_material_left();
        }
    }

    /// Every frame of an open specular colour picker: the materials its faces
    /// have by now. A picker can close, and restore the colour, without a
    /// scene at hand.
    pub(in crate::build) fn follow_color_materials(&mut self, world: &World, scene: &crate::scene::Scene) {
        let session = self
            .ui
            .color_edit
            .as_ref()
            .filter(|session| session.target == ColorTarget::Specular);
        let Some(session) = session else {
            self.ui.color_materials.clear();
            self.ui.before_preview.clear();
            self.ui.color_opened_on.clear();
            return;
        };
        let mut changed_elsewhere = false;
        for saved in &session.saved {
            let Some(idx) = world.objects.index_of_uuid(&saved.object) else {
                continue;
            };
            let te = world.objects.get(idx).and_then(|o| o.te.as_ref());
            let Some(te) = te.and_then(|te| te.faces.get(saved.face as usize)) else {
                continue;
            };
            let key = (saved.object, saved.face);
            let new = self.ui.color_materials.get(&key).is_some_and(|(id, _)| *id != te.material_id);
            changed_elsewhere |= new && self.is_from_elsewhere(saved.object, saved.face, te.material_id);
            // (while a new one is loading the entry keeps the id before it,
            // so `color_material` sees that it is out of date)
            let loaded = !self.material_missing(scene, world, idx, te);
            if loaded || !self.ui.color_materials.contains_key(&key) {
                let material = scene.legacy_mats.peek(&te.material_id).map(|m| (*m).clone());
                self.ui.color_materials.insert(key, (te.material_id, loaded.then_some(material)));
            }
        }
        // The colour being tried was made for the material before. (The button
        // can go up, or Cancel come, without another colour.)
        let loading = self.session_loading(world, session);
        if !self.color_preview.is_empty() && (loading || changed_elsewhere) {
            self.take_back_preview();
            if loading {
                self.say_material_loading();
            }
        }
        // nothing was sent and nothing waits: Cancel has nothing to restore
        if self.color_preview.is_empty()
            && !self.ui.color_sent
            && let Some(session) = &mut self.ui.color_edit
        {
            session.applied = false;
        }
    }

    fn color_event(&mut self, world: &mut World, event: Event) {
        if event == Event::Cancel {
            self.cancel_color_picker(world);
            return;
        }
        let Some(mut session) = self.ui.color_edit.take() else {
            return;
        };
        match event {
            Event::Preview(rgb) => {
                self.preview_color_edit(|tool| session.applied |= tool.set_session_color(world, &session, Some(rgb)));
                self.ui.color_edit = Some(session);
            }
            Event::Accept(rgb) => {
                self.preview_color_edit(|tool| {
                    tool.set_session_color(world, &session, Some(rgb));
                });
                self.commit_color_edit();
            }
            Event::Cancel => {}
        }
    }

    /// Whether the material of a face of a specular colour picker is loading.
    fn session_loading(&self, world: &World, session: &Session) -> bool {
        session.target == ColorTarget::Specular
            && session.saved.iter().any(|saved| {
                let idx = world
                    .objects
                    .index_of_uuid(&saved.object)
                    .filter(|idx| self.can_modify(world, *idx));
                let te = idx.and_then(|idx| world.objects.get(idx)?.te.as_ref()?.faces.get(saved.face as usize));
                te.is_some_and(|te| self.color_material(saved.object, saved.face, te.material_id).is_none())
            })
    }

    /// A dialog owns its original objects/faces, never a later selection.
    /// Only the RGB property is changed/restored: alpha, transforms and other
    /// edits made while the dialog was open keep their current values.
    fn set_session_color(&mut self, world: &mut World, session: &Session, rgb: Option<Rgb>) -> bool {
        // a colour goes on all the faces or on none; Cancel puts back what it can
        if rgb.is_some() && self.session_loading(world, session) {
            self.take_back_preview();
            self.say_material_loading();
            return false;
        }
        let linear = rgb.map(|rgb| rgb.map(srgb_to_linear));
        let bytes = rgb.map(|rgb| rgb.map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8));
        let mut textures = HashSet::new();
        let mut gltf = Vec::new();
        let mut legacy = Vec::new();
        let mut gltf_changed = false;
        let mut legacy_changed = false;
        let mut changed = false;
        for saved in &session.saved {
            let Some(idx) = world.objects.index_of_uuid(&saved.object) else {
                continue;
            };
            if !self.can_modify(world, idx) {
                continue;
            }
            match &saved.original {
                Original::Diffuse(original) => {
                    let Some(object) = world.objects.get_mut(idx) else {
                        continue;
                    };
                    let Some(mut te) = object.te.as_deref().cloned() else {
                        continue;
                    };
                    let Some(face) = te.faces.get_mut(saved.face as usize) else {
                        continue;
                    };
                    let color = rgb.unwrap_or(*original);
                    if face.color[..3] != color {
                        face.color[..3].copy_from_slice(&color);
                        object.te = Some(Arc::new(te));
                        object.material_dirty = true;
                        object.render.needs_records = true;
                        textures.insert(idx);
                        changed = true;
                    }
                }
                Original::Pbr {
                    over: original,
                    alpha: original_alpha,
                    ..
                } => {
                    if Self::gltf_asset(world, idx, saved.face).is_none() {
                        continue;
                    }
                    let mut over = Self::gltf_override(world, idx, saved.face);
                    let before = over.clone();
                    if session.target == ColorTarget::PbrBase {
                        let alpha = over.base_color_factor.map(|c| c[3]).unwrap_or(*original_alpha);
                        over.base_color_factor = if let Some(linear) = linear {
                            Some([linear[0], linear[1], linear[2], alpha])
                        } else if let Some(c) = original.base_color_factor {
                            Some([c[0], c[1], c[2], alpha])
                        } else if alpha == *original_alpha {
                            None
                        } else {
                            let Original::Pbr { rgb, .. } = &saved.original else {
                                continue;
                            };
                            let c = rgb.map(srgb_to_linear);
                            Some([c[0], c[1], c[2], alpha])
                        };
                    } else {
                        over.emissive_factor = linear.or(original.emissive_factor);
                    }
                    gltf_changed |= over != before;
                    gltf.push(GltfUpdate {
                        object: idx,
                        face: saved.face,
                        asset: None,
                        over: Some(over),
                    });
                }
                Original::Specular(original) => {
                    let Some(te) = world
                        .objects
                        .get(idx)
                        .and_then(|o| o.te.as_ref())
                        .and_then(|t| t.faces.get(saved.face as usize))
                    else {
                        continue;
                    };
                    let Some(current) = self.color_material(saved.object, saved.face, te.material_id) else {
                        self.say_material_left();
                        continue;
                    };
                    // (no frame may have passed since the picker was opened)
                    let opened_on = self.ui.color_opened_on.get(&(saved.object, saved.face));
                    let current = current.or_else(|| original.clone().filter(|_| opened_on == Some(&te.material_id)));
                    if rgb.is_none() && original.is_some() && current.is_none() {
                        // taken away since: no colour to restore
                        continue;
                    }
                    let mut material = current.clone().unwrap_or_default();
                    let color = bytes.unwrap_or_else(|| {
                        original
                            .as_ref()
                            .map(|m| [m.specular_color[0], m.specular_color[1], m.specular_color[2]])
                            .unwrap_or([255; 3])
                    });
                    material.specular_color[..3].copy_from_slice(&color);
                    let material = if original.is_none() && rgb.is_none() {
                        None
                    } else {
                        Some(material)
                    };
                    // (`legacy_put` notes it: one not sent must not count as
                    // the face's own once somebody else changes the face)
                    legacy_changed |= current != material;
                    self.note_before_preview(saved.object, saved.face);
                    legacy.push((idx, saved.face, material));
                }
                Original::Light(original) => {
                    let Some(mut light) = world.objects.get(idx).and_then(|o| o.extra.light) else {
                        continue;
                    };
                    let color = linear.unwrap_or(*original);
                    if light.color[..3] != color {
                        light.color[..3].copy_from_slice(&color);
                        self.set_extra(world, idx, Extra::Light(Some(light)));
                        changed = true;
                    }
                }
            }
        }
        for idx in textures {
            self.send_te(world, idx);
        }
        // Always replace an entire region's material batch, including faces
        // whose RGB already equals the final value; no pending face is lost.
        if gltf_changed {
            self.gltf_update(world, gltf);
            changed = true;
        }
        if legacy_changed {
            self.legacy_put(world, legacy);
            changed = true;
        }
        changed
    }
}

pub(super) fn show(ctx: &egui::Context, p: &Palette, tool: &mut BuildTool, world: &mut World, settings: &mut BuildSettings) {
    let valid = tool.ui.color_edit.as_ref().is_none_or(|session| {
        session.selection == tool.selection
            && session.faces == tool.faces
            && session.saved.iter().all(|s| {
                world
                    .objects
                    .index_of_uuid(&s.object)
                    .is_some_and(|idx| tool.can_modify(world, idx))
            })
    });
    // An open texture or material picker leaves the tint swatch usable, as
    // in LLPanelFace: both pickers are independent dependent floaters.
    if !valid {
        tool.cancel_color_picker(world);
    }
    if let Some(event) = tool.ui.color_picker.show(ctx, p, &mut settings.color_picker) {
        tool.color_event(world, event);
    }
}

pub(super) fn finish_gesture(ctx: &egui::Context, tool: &mut BuildTool) {
    let (focused, held) = ctx.input(|i| (i.focused, i.pointer.any_down()));
    // Losing focus ends a real gesture once; an unfocused window must not
    // flush every intermediate event of an offline scripted drag.
    if !held || !focused && tool.ui.color_focused {
        tool.commit_color_edit();
    }
    tool.ui.color_focused = focused;
}

#[cfg(test)]
mod tests {
    use super::*;
    use aurora_net::{NetCommand, build::BuildCmd};

    fn fixture(target: ColorTarget) -> (World, BuildTool, Vec<usize>) {
        let mut world = World::new(Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        world.agent_id = crate::demo::DEMO_AGENT;
        for event in crate::demo::events() {
            if matches!(event, aurora_net::NetEvent::ObjectUpdates { .. }) {
                world.apply(event);
            }
        }
        let prims: Vec<_> = world
            .objects
            .iter()
            .filter(|(_, o)| matches!(o.key.local_id, 118 | 119))
            .map(|(i, _)| i)
            .collect();
        let mut tool = BuildTool::default();
        let mut saved = Vec::new();
        for (n, &idx) in prims.iter().enumerate() {
            let o = world.objects.get_mut(idx).unwrap();
            o.owner_id = world.agent_id;
            let mut te = o.te.as_deref().unwrap().clone();
            let rgb = [0.1 + n as f32 * 0.2, 0.4, 0.7];
            te.faces[0].color = [rgb[0], rgb[1], rgb[2], 0.4];
            o.te = Some(Arc::new(te));
            tool.selection.push(o.key);
            tool.faces.insert(o.key, vec![0]);
            saved.push(Saved {
                object: o.full_id,
                face: 0,
                original: Original::Diffuse(rgb),
            });
        }
        tool.ui.color_edit = Some(Session {
            target,
            saved,
            selection: tool.selection.clone(),
            faces: tool.faces.clone(),
            applied: false,
        });
        tool.ui.color_picker.open([1.0; 3], true);
        (world, tool, prims)
    }

    #[test]
    fn clicking_the_same_swatch_closes_and_restores_but_another_target_opens_its_own_draft() {
        let (mut world, mut tool, prims) = fixture(ColorTarget::Diffuse);
        let originals: Vec<_> = prims
            .iter()
            .map(|&i| world.objects.get(i).unwrap().te.as_ref().unwrap().clone())
            .collect();
        let images = HashMap::new();
        let mut media = crate::media::MediaManager::default();
        let mut scene = crate::scene::Scene::new(std::env::temp_dir(), Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        let mut env = Env {
            images: &images,
            media: &mut media,
            scene: &mut scene,
            zoom_fraction: 0.0,
            property_lines: &mut false,
            demo: true,
        };
        tool.color_event(&mut world, Event::Preview([1.0, 0.0, 0.0]));
        tool.toggle_color_picker(&mut world, &mut env, ColorTarget::Diffuse, [1.0, 0.0, 0.0]);
        assert!(!tool.ui.color_picker.is_open());
        assert!(tool.ui.color_edit.is_none());
        assert!(tool.color_preview.is_empty());
        for (&idx, original) in prims.iter().zip(&originals) {
            assert_eq!(
                world.objects.get(idx).unwrap().te.as_ref().unwrap().faces[0].color,
                original.faces[0].color
            );
        }
        tool.toggle_color_picker(&mut world, &mut env, ColorTarget::Diffuse, [0.1, 0.4, 0.7]);
        assert!(tool.ui.color_picker.is_open());
        tool.color_event(&mut world, Event::Preview([0.0, 1.0, 0.0]));
        tool.toggle_color_picker(&mut world, &mut env, ColorTarget::Specular, [1.0; 3]);
        assert!(tool.ui.color_picker.is_open());
        assert_eq!(tool.ui.color_edit.as_ref().unwrap().target, ColorTarget::Specular);
        for (&idx, original) in prims.iter().zip(&originals) {
            assert_eq!(
                world.objects.get(idx).unwrap().te.as_ref().unwrap().faces[0].color,
                original.faces[0].color
            );
        }
        tool.toggle_color_picker(&mut world, &mut env, ColorTarget::Specular, [1.0; 3]);
        assert!(!tool.ui.color_picker.is_open());
    }

    #[test]
    fn cancel_restores_each_mixed_face_and_preserves_alpha_and_other_faces() {
        let (mut world, mut tool, prims) = fixture(ColorTarget::Diffuse);
        let originals: Vec<_> = prims
            .iter()
            .map(|&i| world.objects.get(i).unwrap().te.as_ref().unwrap().clone())
            .collect();
        for n in 0..200 {
            tool.color_event(&mut world, Event::Preview([n as f32 / 200.0, 0.2, 0.3]));
            assert!(tool.out.is_empty());
        }
        assert_eq!(tool.color_preview.len(), 2);
        tool.commit_color_edit();
        assert_eq!(tool.out.len(), 2);
        tool.out.clear();
        // Another control changes transparency while the color dialog is open.
        tool.edit_faces(&mut world, |face, _, _| face.color[3] = 0.9);
        tool.out.clear();
        tool.color_event(&mut world, Event::Cancel);
        assert!(!tool.ui.color_picker.is_open());
        assert_eq!(tool.out.len(), 2);
        for (&idx, original) in prims.iter().zip(originals) {
            let te = world.objects.get(idx).unwrap().te.as_ref().unwrap();
            assert_eq!(te.face(0).color[..3], original.face(0).color[..3]);
            assert_eq!(te.face(0).color[3], 0.9);
            assert_eq!(te.face(1), original.face(1));
        }
    }

    /// A colour left being tried at logout sends nothing, then or once the
    /// next session selects something else.
    #[test]
    fn a_color_being_tried_ends_with_the_session() {
        let (mut world, mut tool, _) = fixture(ColorTarget::Diffuse);
        tool.color_event(&mut world, Event::Preview([1.0; 3]));
        tool.ui.edits.insert("name", "typed".into());
        tool.ui.confirm = Some(super::super::Confirm::DeleteMedia);
        tool.ui.tex_tab = 1;
        tool.open_build(crate::build::Tool::Create);
        tool.open = true;
        tool.main_open = true;
        tool.session_ended();
        assert!(!tool.open && !tool.main_open && tool.tool_windows().is_empty());
        assert!(tool.ui.color_edit.is_none() && !tool.ui.color_picker.is_open());
        assert!(tool.ui.edits.is_empty() && tool.ui.confirm.is_none() && tool.selection.is_empty());
        assert_eq!(tool.ui.tex_tab, 1, "the tab shown last stays");
        tool.cancel_color_picker(&mut world);
        tool.commit_color_edit();
        assert!(tool.color_preview.is_empty() && tool.out.is_empty());
    }

    #[test]
    fn accepting_a_prepared_color_sends_once_and_cancel_drops_unsent_previews() {
        let (mut world, mut tool, _) = fixture(ColorTarget::Diffuse);
        tool.color_event(&mut world, Event::Accept([0.2, 0.3, 0.4]));
        assert_eq!(tool.out.len(), 2);
        assert!(tool.ui.color_edit.is_none());
        let (mut world, mut tool, _) = fixture(ColorTarget::Diffuse);
        tool.color_event(&mut world, Event::Preview([1.0; 3]));
        tool.color_event(&mut world, Event::Cancel);
        assert!(tool.color_preview.is_empty());
        assert_eq!(tool.out.len(), 2);
        assert!(
            tool.out
                .iter()
                .all(|c| matches!(c, NetCommand::Build(BuildCmd::SetTextures { .. })))
        );
    }

    #[test]
    fn pbr_cancel_restores_unset_and_mixed_overrides_without_losing_other_edits() {
        for target in [ColorTarget::PbrBase, ColorTarget::PbrEmissive] {
            let (mut world, mut tool, prims) = fixture(target);
            for (n, &idx) in prims.iter().enumerate() {
                world.objects.get_mut(idx).unwrap().extra.render_materials = vec![(0, Uuid::from_u128(9000))];
                let original = PbrOverride {
                    base_color_factor: (n == 1).then_some([0.2, 0.3, 0.4, 0.6]),
                    emissive_factor: (n == 1).then_some([0.1, 0.2, 0.3]),
                    ..Default::default()
                };
                let key = world.objects.get(idx).unwrap().key;
                world.gltf_overrides.insert(key, Arc::from([(0, original.clone())]));
                tool.ui.color_edit.as_mut().unwrap().saved[n].original = Original::Pbr {
                    over: original,
                    rgb: [1.0; 3],
                    alpha: if n == 0 { 1.0 } else { 0.6 },
                };
            }
            tool.color_event(&mut world, Event::Preview([0.5, 0.25, 0.75]));
            assert!(tool.out.is_empty());
            assert_eq!(tool.color_preview.len(), 1);
            for &idx in &prims {
                let mut over = BuildTool::gltf_override(&world, idx, 0);
                over.metallic_factor = Some(0.123);
                if idx == prims[1] {
                    over.base_color_factor.as_mut().unwrap()[3] = 0.8;
                }
                let key = world.objects.get(idx).unwrap().key;
                world.gltf_overrides.insert(key, Arc::from([(0, over)]));
            }
            tool.color_event(&mut world, Event::Cancel);
            assert!(tool.color_preview.is_empty());
            assert_eq!(tool.out.len(), 1);
            let a = BuildTool::gltf_override(&world, prims[0], 0);
            let b = BuildTool::gltf_override(&world, prims[1], 0);
            assert_eq!(a.metallic_factor, Some(0.123));
            assert_eq!(b.metallic_factor, Some(0.123));
            assert_eq!(b.base_color_factor.unwrap()[3], 0.8);
            if target == ColorTarget::PbrBase {
                assert_eq!(a.base_color_factor, None);
                assert_eq!(b.base_color_factor, Some([0.2, 0.3, 0.4, 0.8]));
            } else {
                assert_eq!(a.emissive_factor, None);
                assert_eq!(b.emissive_factor, Some([0.1, 0.2, 0.3]));
            }
        }
    }

    #[test]
    fn escape_stops_pipette_then_cancels_dialog_before_closing_build_tools() {
        let (mut world, mut tool, _) = fixture(ColorTarget::Diffuse);
        let ctx = egui::Context::default();
        let mut settings = BuildSettings::default();
        tool.open = true;
        tool.ui.color_picker.pipette = true;
        let selection = tool.selection.clone();
        for step in 0..3 {
            let mut output = ctx.run_ui(
                egui::RawInput {
                    focused: true,
                    events: vec![egui::Event::Key {
                        key: egui::Key::Escape,
                        physical_key: None,
                        pressed: true,
                        repeat: false,
                        modifiers: egui::Modifiers::NONE,
                    }],
                    ..Default::default()
                },
                |ui| {
                    super::super::shortcuts(ui.ctx(), &mut tool, &mut world, &mut settings);
                    show(
                        ui.ctx(),
                        &crate::theme::Theme::default().palette(),
                        &mut tool,
                        &mut world,
                        &mut settings,
                    );
                },
            );
            output.textures_delta.clear();
            if step < 2 {
                assert!(tool.open);
                assert_eq!(tool.selection, selection);
                assert!(!tool.ui.color_picker.pipette);
                assert_eq!(tool.ui.color_picker.is_open(), step == 0);
            } else {
                assert!(!tool.open);
            }
            // Distinct Escape presses, not a held key's automatic repeats.
            let mut output = ctx.run_ui(
                egui::RawInput {
                    focused: true,
                    events: vec![egui::Event::Key {
                        key: egui::Key::Escape,
                        physical_key: None,
                        pressed: false,
                        repeat: false,
                        modifiers: egui::Modifiers::NONE,
                    }],
                    ..Default::default()
                },
                |ui| {
                    super::super::shortcuts(ui.ctx(), &mut tool, &mut world, &mut settings);
                    show(
                        ui.ctx(),
                        &crate::theme::Theme::default().palette(),
                        &mut tool,
                        &mut world,
                        &mut settings,
                    );
                },
            );
            output.textures_delta.clear();
        }
    }

    #[test]
    fn an_open_material_picker_keeps_the_tint_picker_open() {
        let (mut world, mut tool, _) = fixture(ColorTarget::PbrBase);
        let ctx = egui::Context::default();
        let mut settings = BuildSettings::default();
        tool.open = true;
        tool.ui.picker.open = true;
        let mut output = ctx.run_ui(Default::default(), |ui| {
            show(
                ui.ctx(),
                &crate::theme::Theme::default().palette(),
                &mut tool,
                &mut world,
                &mut settings,
            );
        });
        output.textures_delta.clear();
        assert!(tool.ui.color_picker.is_open());
        assert!(tool.ui.color_edit.is_some());
    }

    #[test]
    fn unfocused_scripted_drags_coalesce_and_real_focus_loss_flushes_once() {
        let (mut world, mut tool, _) = fixture(ColorTarget::Diffuse);
        let ctx = egui::Context::default();
        let pointer = |pressed| egui::Event::PointerButton {
            pos: egui::pos2(40.0, 50.0),
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        for n in 0..100 {
            let mut output = ctx.run_ui(
                egui::RawInput {
                    focused: false,
                    events: if n == 0 { vec![pointer(true)] } else { vec![] },
                    ..Default::default()
                },
                |ui| {
                    tool.color_event(&mut world, Event::Preview([n as f32 / 100.0, 0.2, 0.3]));
                    finish_gesture(ui.ctx(), &mut tool);
                },
            );
            output.textures_delta.clear();
            assert!(tool.out.is_empty(), "unfocused script must not flush every preview");
        }
        let mut output = ctx.run_ui(
            egui::RawInput {
                focused: false,
                events: vec![pointer(false)],
                ..Default::default()
            },
            |ui| finish_gesture(ui.ctx(), &mut tool),
        );
        output.textures_delta.clear();
        assert_eq!(tool.out.len(), 2);
        tool.out.clear();
        let mut output = ctx.run_ui(
            egui::RawInput {
                focused: true,
                events: vec![pointer(true)],
                ..Default::default()
            },
            |ui| {
                tool.color_event(&mut world, Event::Preview([0.4, 0.5, 0.6]));
                finish_gesture(ui.ctx(), &mut tool);
            },
        );
        output.textures_delta.clear();
        assert!(tool.out.is_empty());
        for _ in 0..3 {
            let mut output = ctx.run_ui(
                egui::RawInput {
                    focused: false,
                    ..Default::default()
                },
                |ui| finish_gesture(ui.ctx(), &mut tool),
            );
            output.textures_delta.clear();
        }
        assert_eq!(tool.out.len(), 2);
    }

    #[test]
    fn specular_cancel_preserves_glossiness_and_restores_each_faces_rgb() {
        let (mut world, mut tool, prims) = fixture(ColorTarget::Specular);
        for (n, &idx) in prims.iter().enumerate() {
            let original = LegacyMaterial {
                specular_map: Uuid::from_u128(9000),
                specular_color: [40 + n as u8 * 30, 60, 80, 255],
                ..Default::default()
            };
            let o = world.objects.get(idx).unwrap();
            tool.ui
                .legacy_pending
                .insert((o.full_id, 0), (o.te.as_ref().unwrap().face(0).material_id, Some(original.clone())));
            tool.ui.color_edit.as_mut().unwrap().saved[n].original = Original::Specular(Some(original));
        }
        tool.color_event(&mut world, Event::Preview([0.5, 0.25, 0.75]));
        assert!(tool.out.is_empty());
        assert_eq!(tool.color_preview.len(), 1);
        for (_, material) in tool.ui.legacy_pending.values_mut() {
            material.as_mut().unwrap().specular_exp = 123;
        }
        tool.color_event(&mut world, Event::Cancel);
        assert_eq!(tool.out.len(), 1);
        for (n, &idx) in prims.iter().enumerate() {
            let id = world.objects.get(idx).unwrap().full_id;
            let material = tool.ui.legacy_pending[&(id, 0)].1.as_ref().unwrap();
            assert_eq!(material.specular_color, [40 + n as u8 * 30, 60, 80, 255]);
            assert_eq!(material.specular_exp, 123);
        }
    }

    #[test]
    fn light_cancel_restores_linear_rgb_and_keeps_current_intensity_and_radius() {
        let (mut world, mut tool, prims) = fixture(ColorTarget::Diffuse);
        let idx = prims[0];
        let id = world.objects.get(idx).unwrap().full_id;
        let rgb = [0.1, 0.2, 0.3];
        world.objects.get_mut(idx).unwrap().extra.light = Some(aurora_prim::extra::LightParams {
            color: [rgb[0], rgb[1], rgb[2], 0.4],
            ..crate::build::edits::LIGHT_DEFAULT
        });
        let session = tool.ui.color_edit.as_mut().unwrap();
        session.target = ColorTarget::Light(id);
        session.saved = vec![Saved {
            object: id,
            face: 0,
            original: Original::Light(rgb),
        }];
        tool.color_event(&mut world, Event::Preview([0.5, 0.25, 0.75]));
        let light = world.objects.get_mut(idx).unwrap().extra.light.as_mut().unwrap();
        light.color[3] = 0.8;
        light.radius = 9.0;
        tool.color_event(&mut world, Event::Cancel);
        let light = world.objects.get(idx).unwrap().extra.light.unwrap();
        assert_eq!(light.color, [0.1, 0.2, 0.3, 0.8]);
        assert_eq!(light.radius, 9.0);
        assert_eq!(tool.out.len(), 1);
    }

    /// The colour picker of the specular colour starts from the material the
    /// face has, not from one sent before somebody else changed it, and waits
    /// while that one is loading.
    #[test]
    fn a_specular_colour_goes_into_the_material_the_face_has_now() {
        let (mut world, mut tool, _) = fixture(ColorTarget::Specular);
        let settings = BuildSettings::default();
        let mut scene = crate::scene::Scene::new(std::env::temp_dir(), world.avatar_lib.clone());
        let saved = tool
            .ui
            .color_edit
            .as_ref()
            .unwrap()
            .saved
            .first()
            .map(|s| (s.object, s.face))
            .unwrap();
        let idx = world.objects.index_of_uuid(&saved.0).unwrap();
        let mine = |exp| LegacyMaterial {
            specular_map: Uuid::from_u128(861),
            specular_exp: exp,
            ..Default::default()
        };
        let session = tool.ui.color_edit.as_mut().unwrap();
        session.saved.truncate(1);
        session.saved[0].original = Original::Specular(Some(mine(3)));
        tool.legacy_put(&world, vec![(idx, saved.1, Some(mine(5)))]);
        let requests = |tool: &mut BuildTool| {
            tool.out
                .drain(..)
                .filter_map(|command| match command {
                    NetCommand::Build(BuildCmd::Cap { cap, body, tag, .. }) if cap == "RenderMaterials" => {
                        Some((tag, crate::scene::legacy_mat::unzip_llsd(body.get("Zipped").as_binary()).unwrap()))
                    }
                    _ => None,
                })
                .collect::<Vec<_>>()
        };
        let tag = requests(&mut tool)[0].0;
        let elsewhere = Uuid::from_u128(750);
        let o = world.objects.get_mut(idx).unwrap();
        Arc::make_mut(o.te.as_mut().unwrap()).faces[saved.1 as usize].material_id = elsewhere;
        tool.on_cap_reply(&mut world, tag, Err("refused".into()));
        tool.status.clear();
        let frame = |tool: &mut BuildTool, world: &mut World, scene: &crate::scene::Scene| {
            tool.update(world, &settings, Some(scene), (0.0, 0.0), false, crate::build::Mods::default());
        };
        frame(&mut tool, &mut world, &scene);
        tool.color_event(&mut world, Event::Preview([1.0, 0.0, 0.0]));
        tool.commit_color_edit();
        assert!(requests(&mut tool).is_empty(), "the face's material is not loaded");
        assert!(!tool.status.is_empty());
        scene.legacy_mats.insert(elsewhere, mine(7));
        frame(&mut tool, &mut world, &scene);
        tool.color_event(&mut world, Event::Preview([0.0, 1.0, 0.0]));
        tool.commit_color_edit();
        let sent = requests(&mut tool);
        let material = LegacyMaterial::from_llsd(sent.last().unwrap().1.get("FullMaterialsPerFace").as_array()[0].get("Material"));
        assert_eq!(material.specular_exp, 7);
        assert_eq!(material.specular_color[..3], [0, 255, 0]);
    }

    /// One face whose material is loading holds back the colour of all of
    /// them, Preview and OK alike, wherever it is in the list. Cancel still
    /// restores the others.
    #[test]
    fn a_specular_colour_of_several_faces_waits_for_all_of_them() {
        for waiting in [0, 1] {
            let (mut world, mut tool, prims) = fixture(ColorTarget::Specular);
            let settings = BuildSettings::default();
            let mut scene = crate::scene::Scene::new(std::env::temp_dir(), world.avatar_lib.clone());
            let material = |color: [u8; 3]| LegacyMaterial {
                specular_map: Uuid::from_u128(861),
                specular_color: [color[0], color[1], color[2], 255],
                ..Default::default()
            };
            let ids = [Uuid::from_u128(750), Uuid::from_u128(751)];
            assert_eq!(prims.len(), 2);
            for (n, &idx) in prims.iter().enumerate() {
                let te = world.objects.get_mut(idx).unwrap().te.as_mut().unwrap();
                Arc::make_mut(te).faces[0].material_id = ids[n];
                tool.ui.color_edit.as_mut().unwrap().saved[n].original = Original::Specular(Some(material([1, 2, 3])));
                if n != waiting {
                    scene.legacy_mats.insert(ids[n], material([40, 50, 60]));
                }
            }
            let frame = |tool: &mut BuildTool, world: &mut World, scene: &crate::scene::Scene| {
                tool.update(world, &settings, Some(scene), (0.0, 0.0), false, crate::build::Mods::default());
            };
            let sent = |tool: &mut BuildTool| {
                tool.out
                    .drain(..)
                    .filter_map(|command| match command {
                        NetCommand::Build(BuildCmd::Cap { cap, body, .. }) if cap == "RenderMaterials" => {
                            crate::scene::legacy_mat::unzip_llsd(body.get("Zipped").as_binary())
                        }
                        _ => None,
                    })
                    .flat_map(|body| body.get("FullMaterialsPerFace").as_array().to_vec())
                    .map(|face| LegacyMaterial::from_llsd(face.get("Material")).specular_color[..3].to_vec())
                    .collect::<Vec<_>>()
            };
            let session = |tool: &BuildTool, applied: bool| {
                let session = tool.ui.color_edit.as_ref().unwrap();
                let saved = session.saved.iter().map(|saved| Saved {
                    object: saved.object,
                    face: saved.face,
                    original: Original::Specular(Some(material([1, 2, 3]))),
                });
                Session {
                    target: session.target,
                    saved: saved.collect(),
                    selection: session.selection.clone(),
                    faces: session.faces.clone(),
                    applied,
                }
            };
            frame(&mut tool, &mut world, &scene);
            for event in [Event::Preview([1.0, 0.0, 0.0]), Event::Accept([1.0, 0.0, 0.0])] {
                let open = session(&tool, false);
                tool.status.clear();
                tool.color_event(&mut world, event);
                tool.commit_color_edit();
                assert!(sent(&mut tool).is_empty(), "waiting: {waiting}, {event:?}");
                assert!(tool.ui.legacy_pending.is_empty(), "waiting: {waiting}, {event:?}");
                assert_eq!(tool.status, aurora_i18n::tr!("build-material-loading-wait"));
                tool.ui.color_edit = Some(open);
            }
            let open = session(&tool, false);
            tool.ui.color_edit = Some(session(&tool, true));
            tool.color_event(&mut world, Event::Cancel);
            assert_eq!(sent(&mut tool), [[1, 2, 3]], "waiting: {waiting}");
            assert_eq!(tool.status, aurora_i18n::tr!("build-material-loading-left"));
            tool.ui.color_edit = Some(open);
            scene.legacy_mats.insert(ids[waiting], material([40, 50, 60]));
            frame(&mut tool, &mut world, &scene);
            tool.color_event(&mut world, Event::Accept([1.0, 0.0, 0.0]));
            assert_eq!(sent(&mut tool), [[255, 0, 0], [255, 0, 0]], "waiting: {waiting}");
        }
    }

    /// The two faces of the specular picker, with materials 750 and 751
    /// loaded; told apart by their glossiness.
    fn two_loaded_faces() -> (World, BuildTool, Vec<usize>, crate::scene::Scene) {
        let (mut world, mut tool, prims) = fixture(ColorTarget::Specular);
        let mut scene = crate::scene::Scene::new(std::env::temp_dir(), world.avatar_lib.clone());
        assert_eq!(prims.len(), 2);
        for (n, &idx) in prims.iter().enumerate() {
            let id = 750 + n as u128;
            give(&mut world, idx, id);
            scene.legacy_mats.insert(Uuid::from_u128(id), glossy(n as u8));
            tool.ui.color_edit.as_mut().unwrap().saved[n].original = Original::Specular(Some(glossy(n as u8)));
        }
        frame(&mut tool, &mut world, &scene);
        (world, tool, prims, scene)
    }

    fn glossy(exp: u8) -> LegacyMaterial {
        LegacyMaterial {
            specular_map: Uuid::from_u128(861),
            specular_color: [40, 50, 60, 255],
            specular_exp: exp,
            ..Default::default()
        }
    }

    fn give(world: &mut World, idx: usize, id: u128) {
        let te = world.objects.get_mut(idx).unwrap().te.as_mut().unwrap();
        Arc::make_mut(te).faces[0].material_id = Uuid::from_u128(id);
    }

    fn frame(tool: &mut BuildTool, world: &mut World, scene: &crate::scene::Scene) {
        let settings = BuildSettings::default();
        tool.update(world, &settings, Some(scene), (0.0, 0.0), false, crate::build::Mods::default());
    }

    /// The material the panel shows for face 0.
    fn shown(tool: &mut BuildTool, world: &World, scene: &crate::scene::Scene, idx: usize) -> Option<LegacyMaterial> {
        let te = *world.objects.get(idx).unwrap().te.as_ref().unwrap().face(0);
        tool.stored_legacy(scene, world, idx, 0, &te)
    }

    /// The tags of the requests sent since the last call, and the glossiness
    /// and colour of each face in them.
    fn materials_put(tool: &mut BuildTool) -> (Vec<u64>, Vec<(u8, [u8; 3])>) {
        let (mut tags, mut faces) = (Vec::new(), Vec::new());
        for command in tool.out.drain(..) {
            let NetCommand::Build(BuildCmd::Cap { cap, body, tag, .. }) = command else {
                continue;
            };
            assert_eq!(cap, "RenderMaterials");
            tags.push(tag);
            let body = crate::scene::legacy_mat::unzip_llsd(body.get("Zipped").as_binary()).unwrap();
            for face in body.get("FullMaterialsPerFace").as_array() {
                let m = LegacyMaterial::from_llsd(face.get("Material"));
                faces.push((m.specular_exp, [m.specular_color[0], m.specular_color[1], m.specular_color[2]]));
            }
        }
        (tags, faces)
    }

    /// A colour being tried is not sent once somebody else gives a face
    /// another material, however the picker goes on, and no face shows it.
    /// An edit sent before it still counts for its face.
    #[test]
    fn a_specular_colour_being_tried_is_taken_back_when_a_material_starts_loading() {
        #[derive(Debug, Clone, Copy)]
        enum Then {
            Preview,
            PreviewAtOnce,
            Accept,
            Cancel,
            Release,
        }
        for then in [Then::Preview, Then::PreviewAtOnce, Then::Accept, Then::Cancel, Then::Release] {
            for (waiting, sent_before) in [(0, false), (1, false), (0, true), (1, true)] {
                let case = format!("{then:?}, waiting: {waiting}, sent before: {sent_before}");
                let (mut world, mut tool, prims, mut scene) = two_loaded_faces();
                let other = 1 - waiting;
                let mut own = glossy(other as u8);
                let mut tags = Vec::new();
                if sent_before {
                    own.specular_exp = 90;
                    tool.legacy_put(&world, vec![(prims[other], 0, Some(own.clone()))]);
                    tags = materials_put(&mut tool).0;
                    assert_eq!(tags.len(), 1);
                }
                // two steps of one drag
                tool.color_event(&mut world, Event::Preview([0.0, 0.0, 1.0]));
                tool.color_event(&mut world, Event::Preview([1.0, 0.0, 0.0]));
                assert_eq!(tool.color_preview.len(), 1, "{case}");
                let red = shown(&mut tool, &world, &scene, prims[other]).unwrap();
                assert_eq!(red.specular_color[..3], [255, 0, 0], "{case}");

                tool.status.clear();
                give(&mut world, prims[waiting], 760);
                if !matches!(then, Then::PreviewAtOnce) {
                    frame(&mut tool, &mut world, &scene);
                }
                match then {
                    Then::Preview | Then::PreviewAtOnce => tool.color_event(&mut world, Event::Preview([0.0, 1.0, 0.0])),
                    Then::Accept => tool.color_event(&mut world, Event::Accept([0.0, 1.0, 0.0])),
                    Then::Cancel => tool.color_event(&mut world, Event::Cancel),
                    Then::Release => {}
                }
                tool.commit_color_edit();
                assert_eq!(materials_put(&mut tool).1, [], "{case}");
                let said = match then {
                    Then::Cancel => aurora_i18n::tr!("build-material-loading-left"),
                    _ => aurora_i18n::tr!("build-material-loading-wait"),
                };
                assert_eq!(tool.status, said, "{case}");
                assert_eq!(shown(&mut tool, &world, &scene, prims[other]), Some(own), "{case}");
                assert_eq!(shown(&mut tool, &world, &scene, prims[waiting]), None, "{case}");

                // the answer to the edit sent before still reaches its face
                for tag in tags {
                    tool.on_cap_reply(&mut world, tag, Err("refused".into()));
                    let stored = shown(&mut tool, &world, &scene, prims[other]);
                    assert_eq!(stored, Some(glossy(other as u8)), "{case}");
                }
                if tool.ui.color_edit.is_some() {
                    scene.legacy_mats.insert(Uuid::from_u128(760), glossy(70));
                    frame(&mut tool, &mut world, &scene);
                    tool.color_event(&mut world, Event::Preview([0.0, 1.0, 0.0]));
                    tool.commit_color_edit();
                    let mut faces = materials_put(&mut tool).1;
                    faces.sort();
                    assert_eq!(faces, [(other as u8, [0, 255, 0]), (70, [0, 255, 0])], "{case}");
                }
            }
        }
    }

    /// The same when the new material is loaded already, or by the time the
    /// picker goes on: only a colour chosen after it goes into it. Cancel
    /// restores the colour only when one was sent.
    #[test]
    fn a_specular_colour_being_tried_does_not_go_over_a_loaded_material_from_elsewhere() {
        #[derive(Debug, Clone, Copy)]
        enum Then {
            Preview,
            Accept,
            Cancel,
            Release,
        }
        #[derive(Debug, Clone, Copy, PartialEq)]
        enum Before {
            Nothing,
            /// The new material is seen loading first.
            Loading,
            /// A colour was sent, and its own new materials come while the
            /// next one is tried.
            OwnColour,
        }
        let green = [0, 255, 0];
        let theirs = LegacyMaterial {
            specular_color: [7, 8, 9, 255],
            ..glossy(70)
        };
        for then in [Then::Release, Then::Cancel, Then::Preview, Then::Accept] {
            for before in [Before::Nothing, Before::Loading, Before::OwnColour] {
                for changed in [0, 1] {
                    let case = format!("{then:?}, {before:?}, changed: {changed}");
                    let (mut world, mut tool, prims, mut scene) = two_loaded_faces();
                    let other = 1 - changed;
                    if before == Before::OwnColour {
                        tool.color_event(&mut world, Event::Preview([0.0, 0.0, 1.0]));
                        tool.commit_color_edit();
                        assert_eq!(materials_put(&mut tool).1.len(), 2, "{case}");
                    }
                    tool.color_event(&mut world, Event::Preview([1.0, 0.0, 0.0]));
                    if before == Before::OwnColour {
                        for (n, &idx) in prims.iter().enumerate() {
                            let mut blue = glossy(n as u8);
                            blue.specular_color = [0, 0, 255, 255];
                            give(&mut world, idx, 770 + n as u128);
                            scene.legacy_mats.insert(Uuid::from_u128(770 + n as u128), blue);
                        }
                        frame(&mut tool, &mut world, &scene);
                        for &idx in &prims {
                            shown(&mut tool, &world, &scene, idx);
                        }
                    }
                    assert_eq!(tool.color_preview.len(), 1, "{case}: the colour still waits");

                    give(&mut world, prims[changed], 760);
                    if before == Before::Loading {
                        frame(&mut tool, &mut world, &scene);
                    }
                    scene.legacy_mats.insert(Uuid::from_u128(760), theirs.clone());
                    frame(&mut tool, &mut world, &scene);
                    match then {
                        Then::Preview => tool.color_event(&mut world, Event::Preview([0.0, 1.0, 0.0])),
                        Then::Accept => tool.color_event(&mut world, Event::Accept([0.0, 1.0, 0.0])),
                        Then::Cancel => tool.color_event(&mut world, Event::Cancel),
                        Then::Release => {}
                    }
                    tool.commit_color_edit();
                    let mut sent = materials_put(&mut tool).1;
                    sent.sort();
                    let expected = match then {
                        Then::Preview | Then::Accept => vec![(other as u8, green), (70, green)],
                        Then::Cancel if before == Before::OwnColour => {
                            vec![(other as u8, [40, 50, 60]), (70, [40, 50, 60])]
                        }
                        Then::Cancel | Then::Release => Vec::new(),
                    };
                    assert_eq!(sent, expected, "{case}");
                    if sent.is_empty() {
                        let now = shown(&mut tool, &world, &scene, prims[changed]);
                        assert_eq!(now.as_ref(), Some(&theirs), "{case}");
                    }
                }
            }
        }
    }

    /// The face's material is taken away, or replaced by one the region does
    /// not know, while the picker is open: a colour starts from an empty one,
    /// not from the one the picker was opened on, and Cancel leaves the face.
    #[test]
    fn a_specular_colour_does_not_bring_back_a_material_taken_away_elsewhere() {
        let green = [0, 255, 0];
        let images = HashMap::new();
        let mut media = crate::media::MediaManager::default();
        for id in [0, 760] {
            for event in [Event::Preview([0.0, 1.0, 0.0]), Event::Accept([0.0, 1.0, 0.0]), Event::Cancel] {
                for taken_away in [true, false] {
                    let case = format!("material {id}, {event:?}, taken away: {taken_away}");
                    let (mut world, mut tool, prims, mut scene) = two_loaded_faces();
                    tool.ui.color_edit = None;
                    frame(&mut tool, &mut world, &scene);
                    let mut env = Env {
                        images: &images,
                        media: &mut media,
                        scene: &mut scene,
                        zoom_fraction: 0.0,
                        property_lines: &mut false,
                        demo: true,
                    };
                    tool.toggle_color_picker(&mut world, &mut env, ColorTarget::Specular, [1.0; 3]);
                    assert!(tool.ui.color_edit.is_some(), "{case}");
                    // a colour is sent at once, before the next frame
                    tool.color_event(&mut world, Event::Preview([0.0, 0.0, 1.0]));
                    tool.commit_color_edit();
                    let mut sent = materials_put(&mut tool).1;
                    sent.sort();
                    assert_eq!(sent, [(0, [0, 0, 255]), (1, [0, 0, 255])], "{case}");

                    if taken_away {
                        scene.legacy_mats.unknown_to_the_region(Uuid::from_u128(760));
                        give(&mut world, prims[0], id);
                    }
                    frame(&mut tool, &mut world, &scene);
                    tool.color_event(&mut world, event);
                    tool.commit_color_edit();
                    let mut sent = materials_put(&mut tool).1;
                    sent.sort();
                    let empty = LegacyMaterial::default().specular_exp;
                    let expected = match (event, taken_away) {
                        (Event::Cancel, true) => vec![(1, [40, 50, 60])],
                        (Event::Cancel, false) => vec![(0, [40, 50, 60]), (1, [40, 50, 60])],
                        (_, true) => vec![(1, green), (empty, green)],
                        (_, false) => vec![(0, green), (1, green)],
                    };
                    assert_eq!(sent, expected, "{case}");
                }
            }
        }
    }

    /// An edit sent before the colour being tried is refused: it counts no
    /// more, neither for a material from elsewhere nor once the colour is
    /// taken back.
    #[test]
    fn a_refused_edit_does_not_come_back_with_the_specular_colour_tried_after_it() {
        let theirs = LegacyMaterial {
            specular_color: [7, 8, 9, 255],
            ..glossy(70)
        };
        for refused in [true, false] {
            for loaded in [true, false] {
                let case = format!("refused: {refused}, loaded: {loaded}");
                let (mut world, mut tool, prims, mut scene) = two_loaded_faces();
                let edit = |exp| LegacyMaterial {
                    specular_exp: exp,
                    ..glossy(0)
                };
                let edits = vec![(prims[0], 0, Some(edit(90))), (prims[1], 0, Some(edit(91)))];
                tool.legacy_put(&world, edits);
                let tag = materials_put(&mut tool).0[0];
                tool.color_event(&mut world, Event::Preview([1.0, 0.0, 0.0]));
                assert_eq!(tool.color_preview.len(), 1, "{case}");
                if refused {
                    tool.on_cap_reply(&mut world, tag, Err("refused".into()));
                }

                // face 0 gets a new material: after a refusal, not the edit's
                give(&mut world, prims[0], 760);
                if loaded {
                    scene.legacy_mats.insert(Uuid::from_u128(760), theirs.clone());
                }
                frame(&mut tool, &mut world, &scene);
                assert_eq!(tool.color_preview.is_empty(), refused, "{case}");
                if refused {
                    let now = shown(&mut tool, &world, &scene, prims[0]);
                    assert_eq!(now, loaded.then(|| theirs.clone()), "{case}");
                    let other = shown(&mut tool, &world, &scene, prims[1]);
                    assert_eq!(other, Some(glossy(1)), "{case}: the refused edit is back");
                }
                tool.commit_color_edit();
                assert_eq!(materials_put(&mut tool).1.is_empty(), refused, "{case}");
            }
        }
    }

    /// An edit is refused while a colour is tried after it, and the picker is
    /// cancelled: the refused edit is not sent again. One not refused stays.
    #[test]
    fn cancel_of_a_specular_colour_does_not_send_a_refused_edit_again() {
        for refused in [true, false] {
            let (mut world, mut tool, prims, scene) = two_loaded_faces();
            let edit = LegacyMaterial {
                specular_color: [1, 2, 3, 255],
                specular_exp: 90,
                ..glossy(0)
            };
            tool.legacy_put(&world, prims.iter().map(|&idx| (idx, 0, Some(edit.clone()))).collect());
            let tag = materials_put(&mut tool).0[0];
            // the picker was opened after the edit
            for saved in &mut tool.ui.color_edit.as_mut().unwrap().saved {
                saved.original = Original::Specular(Some(edit.clone()));
            }
            tool.color_event(&mut world, Event::Preview([1.0, 0.0, 0.0]));
            if refused {
                tool.on_cap_reply(&mut world, tag, Err("refused".into()));
            }
            tool.color_event(&mut world, Event::Cancel);
            tool.commit_color_edit();
            if refused {
                assert_eq!(materials_put(&mut tool).1, []);
            }
            for (n, &idx) in prims.iter().enumerate() {
                let expected = if refused { glossy(n as u8) } else { edit.clone() };
                assert_eq!(shown(&mut tool, &world, &scene, idx), Some(expected), "refused: {refused}");
            }
        }
    }

    /// The answer to an edit names its material while a colour tried after it
    /// waits: that material is known as the user's own, another one is not.
    #[test]
    fn an_answer_counts_while_a_specular_colour_is_tried_after_the_edit() {
        for (id, own) in [(770, true), (760, false)] {
            let (mut world, mut tool, prims, scene) = two_loaded_faces();
            let edit = LegacyMaterial {
                specular_exp: 90,
                ..glossy(0)
            };
            tool.legacy_put(&world, vec![(prims[0], 0, Some(edit))]);
            let tag = materials_put(&mut tool).0[0];
            tool.color_event(&mut world, Event::Preview([1.0, 0.0, 0.0]));

            let mut face = aurora_llsd::Llsd::new_map();
            face.insert("Face", 0);
            face.insert("ID", world.objects.get(prims[0]).unwrap().key.local_id as i32);
            let named = Uuid::from_u128(770).as_bytes().to_vec();
            face.insert("MaterialID", aurora_llsd::Llsd::Binary(named));
            let zipped = crate::scene::legacy_mat::zip_llsd(&aurora_llsd::Llsd::Array(vec![face]));
            let mut answer = aurora_llsd::Llsd::new_map();
            answer.insert("Zipped", aurora_llsd::Llsd::Binary(zipped));
            tool.on_cap_reply(&mut world, tag, Ok(answer));

            give(&mut world, prims[0], id);
            frame(&mut tool, &mut world, &scene);
            tool.commit_color_edit();
            let mut sent = materials_put(&mut tool).1;
            sent.sort();
            let red = [255, 0, 0];
            let expected = if own { vec![(1, red), (90, red)] } else { Vec::new() };
            assert_eq!(sent, expected, "material {id}");
        }
    }

    /// The new material of a colour sent just before is the user's own: the
    /// next colour does not wait for it.
    #[test]
    fn a_specular_colour_does_not_wait_for_the_one_sent_before_it() {
        let (mut world, mut tool, prims, scene) = two_loaded_faces();
        tool.color_event(&mut world, Event::Preview([0.0, 0.0, 1.0]));
        tool.commit_color_edit();
        assert_eq!(materials_put(&mut tool).1.len(), 2);
        tool.color_event(&mut world, Event::Preview([1.0, 0.0, 0.0]));
        give(&mut world, prims[0], 760);
        give(&mut world, prims[1], 761);
        frame(&mut tool, &mut world, &scene);
        assert_eq!(tool.color_preview.len(), 1);
        tool.color_event(&mut world, Event::Preview([0.0, 1.0, 0.0]));
        tool.commit_color_edit();
        assert_eq!(materials_put(&mut tool).1, [(0, [0, 255, 0]), (1, [0, 255, 0])]);
        assert!(tool.status.is_empty());
    }

    /// OK after the colour was stored sends nothing, so it must not leave a
    /// material that counts as the face's own when somebody else changes it.
    /// And a face whose material the region does not know gets the colour.
    #[test]
    fn a_confirmed_specular_colour_does_not_hide_a_later_change_and_an_unknown_material_does_not_wait() {
        for unknown in [false, true] {
            let (mut world, mut tool, _) = fixture(ColorTarget::Specular);
            let settings = BuildSettings::default();
            let mut scene = crate::scene::Scene::new(std::env::temp_dir(), world.avatar_lib.clone());
            let session = tool.ui.color_edit.as_mut().unwrap();
            session.saved.truncate(1);
            let (object, face) = (session.saved[0].object, session.saved[0].face);
            let mine = LegacyMaterial {
                specular_map: Uuid::from_u128(861),
                ..Default::default()
            };
            session.saved[0].original = Original::Specular(Some(mine.clone()));
            let idx = world.objects.index_of_uuid(&object).unwrap();
            let give = |world: &mut World, id: u128| {
                let te = world.objects.get_mut(idx).unwrap().te.as_mut().unwrap();
                Arc::make_mut(te).faces[face as usize].material_id = Uuid::from_u128(id);
            };
            let te = |world: &World| world.objects.get(idx).unwrap().te.as_ref().unwrap().faces[face as usize];
            let frame = |tool: &mut BuildTool, world: &mut World, scene: &crate::scene::Scene| {
                tool.update(world, &settings, Some(scene), (0.0, 0.0), false, crate::build::Mods::default());
            };
            give(&mut world, 750);
            if unknown {
                scene.legacy_mats.unknown_to_the_region(Uuid::from_u128(750));
            } else {
                scene.legacy_mats.insert(Uuid::from_u128(750), mine);
            }
            frame(&mut tool, &mut world, &scene);
            tool.out.clear();
            tool.color_event(&mut world, Event::Preview([1.0, 0.0, 0.0]));
            tool.commit_color_edit();
            assert!(!tool.out.is_empty(), "unknown: {unknown}");
            let sent = tool.ui.legacy_pending[&(object, face)].1.clone().unwrap();
            assert_eq!(sent.specular_color[..3], [255, 0, 0], "unknown: {unknown}");
            // the region stores it, and the panel has seen it
            give(&mut world, 751);
            scene.legacy_mats.insert(Uuid::from_u128(751), sent.clone());
            frame(&mut tool, &mut world, &scene);
            assert_eq!(tool.stored_legacy(&scene, &world, idx, face, &te(&world)), Some(sent));
            tool.color_event(&mut world, Event::Accept([1.0, 0.0, 0.0]));
            assert!(tool.ui.color_edit.is_none());
            give(&mut world, 752);
            assert!(tool.material_loading(&scene, &world, idx, face, &te(&world)), "unknown: {unknown}");
        }
    }
}

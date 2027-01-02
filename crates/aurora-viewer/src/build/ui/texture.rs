// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/fspanelface.cpp, newview/fspanelface.h
//     Copyright (C) 2010, Linden Research, Inc.
//     Copyright (C) 2024, Zi Ree@Second Life
//     originally LGPL 2.1 only
//   newview/llface.cpp, newview/llface.h, llprimitive/llgltfmaterial.cpp,
//   llprimitive/llgltfmaterial.h, newview/lllocalbitmaps.cpp,
//   newview/lllocalbitmaps.h, newview/llmaterialeditor.cpp,
//   newview/llmaterialeditor.h, newview/llpanelface.cpp,
//   newview/llpanelface.h, llprimitive/llprimitive.cpp,
//   llprimitive/llprimitive.h, newview/llselectmgr.cpp, newview/llselectmgr.h,
//   newview/lltooldraganddrop.cpp, newview/lltooldraganddrop.h
//     Copyright (C) 2010-2022, Linden Research, Inc.
//     originally LGPL 2.1 only
//     with changes by Zi Ree (FS:Zi, select faces with the same texture)
//   newview/skins/default/xui/en/panel_fs_tools_texture.xml,
//   newview/skins/default/xui/en/panel_tools_texture.xml
//     Copyright (C) Linden Research, Inc. and The Phoenix Firestorm Project, Inc.
//     originally the sources' LICENSE (LGPL 2.1)
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Texture tab (FSPanelFace, indra/newview/fspanelface.cpp and
//! panel_fs_tools_texture.xml of the Legacy Viewer, originally LGPL 2.1): the PBR,
//! Blinn-Phong and Media sub-tabs of the selected faces, copy / paste of
//! face parameters and the face options under them (repeats per meter,
//! hide water, mapping, material sync).
//!
//! Every value is read over the selected faces: when they differ the
//! control shows a mixed value ("Multiple").

#[path = "legacy_texture.rs"]
mod legacy_texture;
#[cfg(test)]
#[path = "texture_paste_tests.rs"]
mod paste_tests;
#[path = "texture_drop.rs"]
pub(super) mod texture_drop;

use super::common::{check, combo, row, same, small, spin, swatch};
use super::{Confirm, Env, FaceClip, PickTarget};
use crate::build::materials::{GltfUpdate, MF_HAS_MEDIA};
use crate::build::planar_align::{PlanarFace, Xform, aligned};
use crate::build::{BuildSettings, BuildTool, Tool, texture_copy};
use crate::media::entry::MediaEntry;
use crate::scene::Scene;
use crate::scene::legacy_mat::{LegacyMaterial, alpha_mode};
use crate::theme::Palette;
use crate::ui::widgets::tabs;
use crate::world::World;
use aurora_assets::material::{AlphaMode, OVERRIDE_NULL_UUID, PbrOverride, TextureTransform};
use aurora_prim::te::{DEFAULT_TEXTURE, TextureFace};
use egui::RichText;
use uuid::Uuid;

/// IMG_ALPHA_GRAD: the diffuse of a "hide water" face.
const IMG_ALPHA_GRAD: Uuid = aurora_prim::te::WATER_EXCLUSION_TEXTURE;
/// Default normal map of the pickers.
pub const DEFAULT_NORMAL: Uuid = Uuid::from_u128(0x85f28839_7a1c_b4e3_d71d_967792970a7b);
/// Default specular map.
pub const DEFAULT_SPECULAR: Uuid = Uuid::from_u128(0x87e0e8f7_8729_1ea8_cfc9_8915773009db);

/// "Bumpiness" (bump codes 0..17), the items of the Legacy Viewer's
/// "combobox bumpiness" (panel_tools_texture.xml): Brightness, Darkness,
/// woodgrain, bark, bricks, checker, concrete, crustytile, cutstone, discs,
/// gravel, petridish, siding, stonetile, stucco, suction, weave.
fn bumps() -> [&'static str; 18] {
    [
        aurora_i18n::tr!("common-none"),
        aurora_i18n::tr!("build-ui-texture-brightness"),
        aurora_i18n::tr!("build-ui-texture-darkness"),
        aurora_i18n::tr!("build-ui-texture-wood-grain"),
        aurora_i18n::tr!("build-ui-texture-bark"),
        aurora_i18n::tr!("build-ui-texture-bricks"),
        aurora_i18n::tr!("build-ui-texture-checker"),
        aurora_i18n::tr!("build-ui-texture-concrete"),
        aurora_i18n::tr!("build-ui-texture-crusty"),
        aurora_i18n::tr!("build-ui-texture-cut-stone"),
        aurora_i18n::tr!("build-ui-texture-discs"),
        aurora_i18n::tr!("build-ui-texture-gravel"),
        aurora_i18n::tr!("build-ui-texture-petri-dish"),
        aurora_i18n::tr!("build-ui-texture-siding"),
        aurora_i18n::tr!("build-ui-texture-stone-tiles"),
        aurora_i18n::tr!("build-ui-texture-stucco"),
        aurora_i18n::tr!("build-ui-texture-suction"),
        aurora_i18n::tr!("build-ui-texture-weave"),
    ]
}
/// Index of "Use texture" (BUMPY_TEXTURE / SHINY_TEXTURE).
const BUMPY_TEXTURE: u8 = 18;
const SHINY_TEXTURE: u8 = 4;
fn shines() -> [&'static str; 4] {
    [
        aurora_i18n::tr!("common-none-2"),
        aurora_i18n::tr!("build-ui-texture-low"),
        aurora_i18n::tr!("common-medium"),
        aurora_i18n::tr!("build-ui-texture-high"),
    ]
}
fn alpha_modes() -> [(&'static str, u8); 4] {
    [
        (aurora_i18n::tr!("common-none"), alpha_mode::NONE),
        (aurora_i18n::tr!("build-ui-texture-alpha-blending"), alpha_mode::BLEND),
        (aurora_i18n::tr!("build-ui-texture-alpha-masking"), alpha_mode::MASK),
        (aurora_i18n::tr!("common-emissive-mask"), alpha_mode::EMISSIVE),
    ]
}

/// TEM_* bits of the bump / shiny / fullbright byte.
const TEM_BUMP_MASK: u8 = 0x1f;
const TEM_FULLBRIGHT: u8 = 0x20;
const TEM_SHINY_SHIFT: u8 = 6;
/// Texgen bits of the media byte (0 default, 2 planar).
const TEM_TEX_GEN_MASK: u8 = 0x06;
const TEX_GEN_PLANAR: u8 = 0x02;

/// One selected face.
#[derive(Debug, Clone, Copy)]
pub(super) struct Sel {
    pub idx: usize,
    pub face: u8,
    pub te: TextureFace,
}

const W: f32 = 64.0;

/// LLPrimitive::getTESTAxes: the object axes a face's s and t run along.
pub fn te_st_axes(face: u8) -> (usize, usize) {
    match face {
        0 => (0, 1),
        1 | 3 => (0, 2),
        2 | 4 => (1, 2),
        _ => (0, 1),
    }
}

/// LLGLTFMaterial::convertTextureTransformToPBR.
pub fn convert_to_pbr(scale: [f32; 2], offset: [f32; 2], rotation: f32) -> TextureTransform {
    let pbr_rot = -rotation;
    let (c2, s2) = (rotation.cos().powi(2), rotation.sin().powi(2));
    let sc = [scale[0] * c2 + scale[1] * s2, scale[0] * s2 + scale[1] * c2];
    let (pos_s, pos_t) = (0.5 * (1.0 - sc[0]) - 0.5, 0.5 * (1.0 - sc[1]) - 0.5);
    let (c, s) = (pbr_rot.cos(), pbr_rot.sin());
    let rot_s = pos_s * c + pos_t * s;
    let rot_t = -pos_s * s + pos_t * c;
    TextureTransform {
        offset: [rot_s + 0.5 + offset[0], rot_t + 0.5 - offset[1]],
        scale: sc,
        rotation: pbr_rot,
    }
}

impl BuildTool {
    /// Faces targeted by a library click. Only the active Edit tool can
    /// modify a selection; keep each prim's selected faces and real bounds.
    pub fn inventory_surface_selection(&self, world: &World) -> Vec<(usize, Vec<u8>)> {
        if !self.open || self.tool != Tool::Edit {
            return Vec::new();
        }
        self.sel_prims(world)
            .into_iter()
            .filter(|idx| self.can_modify(world, *idx))
            .filter_map(|idx| {
                let object = world.objects.get(idx)?;
                if object.is_avatar() || object.is_tree() {
                    return None;
                }
                let te = object.te.as_ref()?;
                let count = self.num_faces(world, idx).min(te.faces.len());
                let mut faces = self.sel_faces(world, idx);
                faces.retain(|face| (*face as usize) < count);
                faces.sort_unstable();
                faces.dedup();
                (!faces.is_empty()).then_some((idx, faces))
            })
            .collect()
    }

    /// Whether a texture dropped on `faces` of `idx` lands on one of them:
    /// a PBR face takes it into its override only when `override_ok` (copy
    /// and transfer, dropTextureOneFace), unless Alt removes the material or
    /// the Blinn-Phong preview paints the diffuse. One object's faces, on a
    /// drop or while one is held over it.
    pub fn surface_takes_texture(world: &World, idx: usize, faces: &[u8], override_ok: bool, remove_pbr: bool) -> bool {
        override_ok
            || remove_pbr
            || world
                .objects
                .get(idx)
                .is_some_and(|o| faces.iter().any(|face| o.is_blinn_phong_preview(*face as usize)))
            || faces.iter().any(|face| BuildTool::gltf_asset(world, idx, *face).is_none())
    }

    /// `apply_inventory_surface_with` for an item that may go on PBR faces
    /// (the tests' shorthand).
    #[cfg(test)]
    #[allow(clippy::too_many_arguments)]
    pub fn apply_inventory_surface(
        &mut self,
        world: &mut World,
        env: &mut Env,
        idx: usize,
        faces: &[u8],
        asset: Uuid,
        material: bool,
        remove_pbr: bool,
    ) {
        self.apply_inventory_surface_with(world, env, idx, faces, asset, material, remove_pbr, true);
    }

    /// Apply inventory cargo to explicitly picked faces, leaving selection and
    /// other texture-entry properties unchanged. Follow the displayed shading
    /// mode: a Blinn-Phong preview edits its diffuse while retaining PBR.
    /// Otherwise a texture on PBR replaces its base map; Alt removes PBR,
    /// as dropTextureOneFace does. `override_ok` is false for a texture the
    /// agent may not both copy and transfer: its PBR faces are left as they
    /// are (`surface_takes_texture`).
    #[allow(clippy::too_many_arguments)]
    pub fn apply_inventory_surface_with(
        &mut self,
        world: &mut World,
        env: &mut Env,
        idx: usize,
        faces: &[u8],
        asset: Uuid,
        material: bool,
        remove_pbr: bool,
        override_ok: bool,
    ) {
        if !self.can_modify(world, idx) {
            return;
        }
        // An outstanding picker preview must not later revert this commit.
        if self.ui.picker.open || self.ui.texture_edit.is_some() {
            self.dismiss_texture_picker();
        }
        let count = self.num_faces(world, idx);
        let selected: Vec<Sel> = faces
            .iter()
            .filter(|face| (**face as usize) < count)
            .filter_map(|face| {
                let te = *world.objects.get(idx)?.te.as_ref()?.faces.get(*face as usize)?;
                Some(Sel { idx, face: *face, te })
            })
            .collect();
        if material {
            self.apply_texture(world, env, PickTarget::PbrMaterial, asset, &selected);
            return;
        }
        let blinn_phong = |face: u8| world.objects.get(idx).is_some_and(|o| o.is_blinn_phong_preview(face as usize));
        let mut legacy = Vec::new();
        let mut updates = Vec::new();
        for face in selected {
            if BuildTool::gltf_asset(world, idx, face.face).is_some() {
                if remove_pbr {
                    updates.push(GltfUpdate {
                        object: idx,
                        face: face.face,
                        asset: Some(Uuid::nil()),
                        over: None,
                    });
                    legacy.push(face);
                } else if blinn_phong(face.face) {
                    legacy.push(face);
                } else if override_ok {
                    let mut over = BuildTool::gltf_override(world, idx, face.face);
                    over.textures[0] = asset;
                    updates.push(GltfUpdate {
                        object: idx,
                        face: face.face,
                        asset: None,
                        over: Some(over),
                    });
                }
            } else {
                legacy.push(face);
            }
        }
        if !updates.is_empty() {
            self.gltf_update(world, updates);
        }
        self.apply_texture(world, env, PickTarget::Diffuse, asset, &legacy);
        self.pictures_dropped(env.scene, world, &legacy, asset);
    }

    /// Blinn-Phong material of a face as the panel sees it: the one just
    /// sent (until the simulator's new material is loaded), else the
    /// region's, else none.
    pub(super) fn face_legacy(&mut self, env: &Env, world: &World, idx: usize, face: u8, te: &TextureFace) -> Option<LegacyMaterial> {
        self.stored_legacy(env.scene, world, idx, face, te)
    }

    pub(super) fn stored_legacy(&mut self, scene: &Scene, world: &World, idx: usize, face: u8, te: &TextureFace) -> Option<LegacyMaterial> {
        let id = world.objects.get(idx)?.full_id;
        if let Some((old, m)) = self.ui.legacy_pending.get(&(id, face))
            && *old == te.material_id
        {
            return m.clone();
        }
        // two edits, and the region has given the face the first one's so far
        if let Some(sent) = self.newer_than_loaded(id, face, te.material_id) {
            return sent.clone();
        }
        let current = if te.material_id.is_nil() {
            None
        } else {
            scene.legacy_mats.peek(&te.material_id)
        };
        if !te.material_id.is_nil() && current.is_none() {
            // ObjectUpdate can precede RenderMaterials. Keep the submitted
            // maps/controls and the focused input while the new ID loads.
            return self.ui.legacy_pending.get(&(id, face)).and_then(|(_, m)| m.clone());
        }
        self.ui.legacy_pending.remove(&(id, face));
        self.ui.legacy_requests.remove(&(id, face));
        current.map(|m| (*m).clone())
    }

    /// Change the Blinn-Phong material of the selected faces (LLSelectedTEMaterial::
    /// set*): remove only the default material, preserving UVs of empty maps.
    /// Nothing is changed while the material of one of them is loading.
    pub(super) fn edit_legacy(&mut self, env: &Env, world: &World, sel: &[Sel], f: impl Fn(&mut LegacyMaterial)) {
        self.edit_legacy_faces(env, world, sel, |_, m| f(m));
    }

    /// `edit_legacy` with the index of each face in `sel`.
    fn edit_legacy_faces(&mut self, env: &Env, world: &World, sel: &[Sel], f: impl Fn(usize, &mut LegacyMaterial)) {
        if self.edit_must_wait(env.scene, world, sel) {
            return;
        }
        let mut puts = Vec::new();
        for (k, s) in sel.iter().enumerate() {
            let default = default_legacy_for_face(env, world, s);
            let mut m = self
                .face_legacy(env, world, s.idx, s.face, &s.te)
                .unwrap_or_else(|| default.clone());
            f(k, &mut m);
            // A local diffuse can have alpha while the server texture is opaque.
            // Keep an explicit mode: removing it would restore auto detection
            // of the local image and make None transparent again.
            let local_diffuse = world.objects.get(s.idx).is_some_and(|o| {
                o.local_texture(s.face as usize, crate::world::objects::LocalTextureSlot::Diffuse)
                    .is_some()
            });
            let empty = m == default && !local_diffuse;
            let m = (!empty).then_some(m);
            if let Some(o) = world.objects.get(s.idx) {
                self.ui.legacy_pending.insert((o.full_id, s.face), (s.te.material_id, m.clone()));
            }
            puts.push((s.idx, s.face, m));
        }
        self.legacy_put(world, puts);
    }

    /// Change the GLTF override of the selected faces with a material
    /// (FSRenderMaterialOverrideFunctor): only the faces with a base material.
    fn edit_gltf(&mut self, world: &mut World, sel: &[Sel], f: impl Fn(&mut PbrOverride)) {
        self.edit_gltf_faces(world, sel, |_, o| f(o));
    }

    /// `edit_gltf` with the index of each face in `sel`.
    fn edit_gltf_faces(&mut self, world: &mut World, sel: &[Sel], f: impl Fn(usize, &mut PbrOverride)) {
        let updates: Vec<GltfUpdate> = sel
            .iter()
            .enumerate()
            .filter(|(_, s)| BuildTool::gltf_asset(world, s.idx, s.face).is_some())
            .map(|(k, s)| {
                let mut o = BuildTool::gltf_override(world, s.idx, s.face);
                f(k, &mut o);
                GltfUpdate {
                    object: s.idx,
                    face: s.face,
                    asset: None,
                    over: Some(o),
                }
            })
            .collect();
        if !updates.is_empty() {
            self.gltf_update(world, updates);
        }
    }

    /// Apply a picker choice to the dialog's original faces.
    pub(super) fn apply_texture(&mut self, world: &mut World, env: &mut Env, target: PickTarget, id: Uuid, sel: &[Sel]) {
        match target {
            PickTarget::Diffuse => self.set_diffuse(world, sel, |_, f| f.texture = id),
            PickTarget::Normal => self.edit_legacy(env, world, sel, |m| m.normal_map = id),
            PickTarget::Specular => self.edit_legacy(env, world, sel, |m| m.specular_map = id),
            PickTarget::PbrMaterial => {
                // keep the transform of the override, else the Blinn-Phong one
                let updates = sel
                    .iter()
                    .map(|s| {
                        let old = BuildTool::gltf_override(world, s.idx, s.face);
                        let blank = old.transforms.iter().all(|t| *t == TextureTransform::default());
                        let t = if blank {
                            convert_to_pbr([s.te.scale_s, s.te.scale_t], [s.te.offset_s, s.te.offset_t], s.te.rotation)
                        } else {
                            old.transforms[0]
                        };
                        let keep = PbrOverride {
                            transforms: if blank { [t; 4] } else { old.transforms },
                            ..Default::default()
                        };
                        GltfUpdate {
                            object: s.idx,
                            face: s.face,
                            asset: Some(id),
                            over: Some(keep),
                        }
                    })
                    .collect();
                self.gltf_update(world, updates);
                // ObjectImage after the material (selectionSetGLTFMaterial)
                for idx in sel.iter().map(|s| s.idx).collect::<std::collections::BTreeSet<_>>() {
                    self.send_te(world, idx);
                }
            }
            PickTarget::PbrMap(i) => {
                let tex = if id.is_nil() { OVERRIDE_NULL_UUID } else { id };
                self.edit_gltf(world, sel, |o| o.textures[i] = tex);
            }
            PickTarget::Sculpt => {
                if let Some(idx) = sel.first().map(|s| s.idx)
                    && let Some(mut sc) = world.objects.get(idx).and_then(|o| o.extra.sculpt)
                {
                    sc.texture = id;
                    self.set_extra(world, idx, crate::build::edits::Extra::Sculpt(Some(sc)));
                }
            }
            PickTarget::LightTexture => {
                if let Some(idx) = sel.first().map(|s| s.idx) {
                    let current = world.objects.get(idx).and_then(|o| o.extra.light_image);
                    let e = if id.is_nil() {
                        None
                    } else {
                        Some(aurora_prim::extra::LightImageParams {
                            texture: id,
                            ..current.unwrap_or(crate::build::edits::LIGHT_IMAGE_DEFAULT)
                        })
                    };
                    self.set_extra(world, idx, crate::build::edits::Extra::LightImage(e));
                }
            }
        }
    }
}

/// A face without a legacy material derives its alpha mode from the format of
/// the diffuse (LLPanelFace::createDefaultMaterial). Blending a texture whose
/// texels are all opaque keeps its face in the opaque pass (`classify`).
pub(super) fn default_legacy(env: &Env, te: &TextureFace) -> LegacyMaterial {
    LegacyMaterial {
        diffuse_alpha_mode: env.scene.textures.default_alpha_mode(&te.texture),
        ..Default::default()
    }
}

/// LLPanelFace::createDefaultMaterial uses the diffuse currently displayed,
/// including a local bitmap (LLLocalBitmap::updateUserPrims).
pub(super) fn default_legacy_for_face(env: &Env, world: &World, selected: &Sel) -> LegacyMaterial {
    let te = world
        .objects
        .get(selected.idx)
        .map_or(selected.te, |o| o.visual_texture_face(selected.face as usize));
    default_legacy(env, &te)
}

/// The selected faces of modifiable volume prims.
pub(super) fn selected(tool: &BuildTool, world: &World) -> Vec<Sel> {
    tool.sel_te(world)
        .into_iter()
        .filter(|(i, _)| tool.can_modify(world, *i))
        .filter_map(|(idx, face)| {
            let te = *world.objects.get(idx)?.te.as_ref()?.face(face as usize);
            Some(Sel { idx, face, te })
        })
        .collect()
}

/// While the Blinn-Phong material of a selected face is loading: ask for it,
/// and say on the Blinn-Phong tab why its controls are greyed. The line is
/// under the window, so that nothing moves when it comes and goes.
fn show_material_loading(ui: &egui::Ui, tool: &mut BuildTool, world: &World, env: &mut Env, sel: &[Sel]) {
    let loading = tool.ask_for_materials(env.scene, world, sel);
    let text = aurora_i18n::tr!("build-material-loading");
    let free = tool.status.is_empty() && tool.ui.status_notice.as_ref().is_none_or(|(shown, _)| shown == text);
    if loading && tool.ui.tex_tab == 0 && free {
        let until = ui.input(|i| i.time) + 0.5;
        tool.ui.status_notice = Some((text.into(), until));
    }
}

pub fn show(ui: &mut egui::Ui, p: &Palette, tool: &mut BuildTool, world: &mut World, s: &mut BuildSettings, env: &mut Env) {
    if super::legacy::active(ui) {
        legacy_texture::show(ui, p, tool, world, s, env);
        return;
    }
    let sel = selected(tool, world);
    show_material_loading(ui, tool, world, env, &sel);
    ui.spacing_mut().item_spacing.y = 3.0;
    ui.horizontal(|ui| {
        let width = (ui.available_width() - 52.0).max(120.0);
        ui.allocate_ui_with_layout(egui::vec2(width, 30.0), egui::Layout::top_down(egui::Align::Min), |ui| {
            // PBR is shown first; `tex_tab` keeps its meaning (0 Blinn-Phong,
            // 1 PBR, 2 Media) for the Legacy style and the demo.
            let swap = |tab: usize| match tab {
                0 => 1,
                1 => 0,
                other => other,
            };
            let mut shown = swap(tool.ui.tex_tab);
            let (_, rects) = crate::ui::widgets::tabs_at(
                ui,
                p,
                &mut shown,
                &[
                    ("PBR", true),
                    (aurora_i18n::tr!("build-ui-texture-blinn-phong"), true),
                    (aurora_i18n::tr!("extra-media"), true),
                ],
            );
            // inventory held over PBR or Blinn-Phong opens it (the texture
            // panel's open_tabs_on_drag_and_drop, panel_fs_tools_texture.xml)
            for (tab, rect) in rects.iter().enumerate().take(2) {
                let id = egui::Id::unique("build-drag-open-texture").with(tab);
                if crate::ui::inventory::drag::navigation::tab_held_over(ui, *rect, id) {
                    shown = tab;
                }
            }
            tool.ui.tex_tab = swap(shown);
        });
        super::compact::actions(ui, |ui| {
            if super::common::icon_button(
                ui,
                p,
                "clipboard-text-filled",
                aurora_i18n::tr!("build-ui-texture-paste-texture-settings-from-the-clipboard"),
                !sel.is_empty() && tool.ui.face_clipboard.is_some(),
            ) {
                paste_faces(tool, world, env, &sel);
            }
            if super::common::icon_button(
                ui,
                p,
                "copy-filled",
                aurora_i18n::tr!("build-ui-texture-copy-texture-settings-to-clipboard"),
                copy_allowed(tool, world, &sel),
            ) {
                copy_to_clipboard(tool, env, world, &sel);
            }
        });
    });
    if sel.is_empty() {
        small(ui, p, aurora_i18n::tr!("build-ui-texture-no-editable-face-selected"));
        return;
    }
    ui.scope(|ui| {
        if tool.ui.tex_tab != 2 {
            ui.spacing_mut().interact_size.y = 22.0;
            ui.spacing_mut().button_padding = egui::vec2(4.0, 3.0);
        }
        match tool.ui.tex_tab {
            0 => blinn_phong(ui, p, tool, world, s, env, &sel),
            1 => pbr(ui, p, tool, world, env, &sel),
            _ => media(ui, p, tool, world, env, &sel),
        }
        if tool.ui.tex_tab != 2 {
            face_options(ui, p, tool, world, s, env, &sel);
        }
    });
}

/// Glow on one compact row: label column, then the field.
fn glow_row(ui: &mut egui::Ui, p: &Palette, tool: &mut BuildTool, world: &mut World, sel: &[Sel], label_width: f32, field_width: f32) {
    let (value, mixed) = same(sel.iter().map(|x| x.te.glow));
    let mut value = value.unwrap_or(0.0);
    row(ui, p, aurora_i18n::tr!("build-ui-texture-glow"), label_width, |ui| {
        if spin(ui, &mut value, 0.1, 0.0..=1.0, 3, field_width, mixed).commit {
            tool.edit_faces(world, |f, _, _| f.glow = value);
        }
    });
}

/// Width of the tint strip beside a map square, and the gap before it.
const TINT_W: f32 = 32.0;
const TINT_GAP: f32 = 7.0;

/// The tint of a map, as a narrow strip beside its square (the Legacy
/// Viewer's colour swatch next to the texture, LLPanelFace).
#[allow(clippy::too_many_arguments)]
fn tint_strip(
    ui: &mut egui::Ui,
    p: &Palette,
    tool: &mut BuildTool,
    world: &mut World,
    env: &mut Env,
    target: super::ColorTarget,
    rgb: [f32; 3],
    enabled: bool,
    tip: &str,
    disabled_hint: &str,
    height: f32,
) {
    ui.add_enabled_ui(enabled, |ui| {
        let response = super::common::color_swatch_sized(ui, p, rgb, "", egui::vec2(TINT_W, height), enabled).on_hover_text(tip);
        let response = if disabled_hint.is_empty() {
            response
        } else {
            response.on_disabled_hover_text(disabled_hint)
        };
        tool.color_swatch_response(world, env, target, rgb, response);
    });
}

#[allow(clippy::too_many_arguments)]
/// "Save material as" (LLPanelFace's PBR save, LLMaterialEditor::
/// saveObjectsMaterialAs), a cell of the map grid in both window styles:
/// greyed when `save` is None, otherwise it asks the name.
pub(super) fn save_button(
    ui: &mut egui::Ui,
    p: &Palette,
    tool: &mut BuildTool,
    material: &aurora_assets::material::PbrMaterial,
    save: Option<crate::build::texture_copy::MaterialSave>,
    size: f32,
) {
    ui.allocate_ui_with_layout(egui::vec2(size, size), egui::Layout::top_down(egui::Align::Center), |ui| {
        ui.set_min_width(size);
        ui.add_space((size - 34.0) / 2.0);
        let tip = aurora_i18n::tr!("build-material-save-as");
        let response = super::compact::icon_button_large(ui, p, "device-floppy-filled", tip, save.is_some())
            .on_disabled_hover_text(aurora_i18n::tr!("build-material-save-not-allowed"));
        if response.clicked()
            && let Some(rights) = save
        {
            match material.encode_asset() {
                Ok(data) => {
                    tool.ui.material_save = Some(super::MaterialSaveDraft {
                        name: aurora_i18n::tr!("build-material-new-material").to_owned(),
                        data,
                        rights,
                    });
                }
                Err(reason) => {
                    log::warn!("material not saved: {reason}");
                    tool.status = reason.to_string();
                }
            }
        }
    });
}

fn material_asset(
    ui: &mut egui::Ui,
    p: &Palette,
    tool: &mut BuildTool,
    world: &World,
    asset: Option<Uuid>,
    mixed: bool,
    model: Option<std::sync::Arc<aurora_render::preview::Model>>,
    size: f32,
) {
    ui.vertical(|ui| {
        ui.set_width(size);
        ui.spacing_mut().item_spacing.y = if super::legacy::active(ui) { 0.0 } else { 2.0 };
        let loading = model.is_none() && asset.is_some();
        #[cfg(test)]
        ui.ctx()
            .data_mut(|d| d.insert_temp(egui::Id::unique("build_material_model_ready"), model.is_some()));
        let response = if let Some(model) = model {
            aurora_render::preview::paint_hint(
                ui,
                ui.scope_id().with("build-material-preview"),
                model,
                crate::ui::texture_library::previews::view(p),
                egui::Vec2::splat(size),
            )
        } else {
            swatch(ui, p, &Default::default(), &mut Default::default(), None, "", size, false, true)
        };
        ui.painter().rect_stroke(
            response.rect,
            ui.visuals().window_corner_radius,
            egui::Stroke::new(1.0, if response.hovered() { p.violet_light } else { p.raised }),
            egui::StrokeKind::Inside,
        );
        if mixed || loading {
            // Mixed selection belongs to the whole material, not its maps.
            ui.painter().text(
                response.rect.center(),
                egui::Align2::CENTER_CENTER,
                if mixed {
                    aurora_i18n::tr!("build-ui-common-multiple")
                } else {
                    aurora_i18n::tr!("common-loading-2")
                },
                egui::FontId::proportional(super::common::SMALL),
                p.ink,
            );
        }
        #[cfg(test)]
        ui.ctx()
            .data_mut(|d| d.insert_temp(egui::Id::unique(("material_preview", "PbrMaterial".to_string())), response.rect));
        crate::ui::widgets::local_texture::asset(ui, p, response.rect, asset);
        texture_drop::slot(ui, p, tool, world, response.rect, PickTarget::PbrMaterial, true);
        select_same_menu(p, &response, tool, world, None, PickTarget::PbrMaterial, asset.filter(|_| !mixed));
        let caption = aurora_i18n::tr!("build-ui-texture-material");
        ui.add_sized(
            [size, 14.0],
            egui::Label::new(RichText::new(caption).size(super::common::SMALL).color(p.muted)).truncate(),
        );
        // the material's id when the asset id rule allows it, as the picker
        let tip = match asset {
            Some(id) if response.hovered() && crate::world::inventory::asset_ids::AssetIds::per_frame(world).shown(&id) => id.to_string(),
            _ => caption.to_string(),
        };
        if response.on_hover_text(tip).clicked() {
            tool.ui
                .picker
                .open_materials(aurora_i18n::tr!("build-ui-texture-choose-material"), asset.unwrap_or_default());
            tool.ui.pick_target = Some(PickTarget::PbrMaterial);
        }
    });
}

/// Right click on a swatch in Face mode: "Select faces with this texture",
/// every face of the selected linksets showing `id` in that slot. The
/// Legacy Viewer has it as a button beside the swatch
/// (LLPanelFace::onClickBtnSelectSameTexture, indra/newview/llpanelface.cpp).
fn select_same_menu(
    p: &Palette,
    response: &egui::Response,
    tool: &mut BuildTool,
    world: &World,
    env: Option<&Env>,
    target: PickTarget,
    id: Option<Uuid>,
) {
    let Some(id) = id.filter(|_| tool.face_mode()) else { return };
    crate::ui::menu::context_menu(response, p, |ui| {
        if crate::ui::menu::item(ui, p, "select-all", aurora_i18n::tr!("build-ui-texture-select-same")) {
            tool.select_same_faces(world, id, |tool, world, idx, face| slot_id(tool, env, world, target, idx, face));
        }
    });
}

/// The id a face shows in a Texture tab slot, as the swatches read it.
fn slot_id(tool: &mut BuildTool, env: Option<&Env>, world: &World, target: PickTarget, idx: usize, face: u8) -> Option<Uuid> {
    let o = world.objects.get(idx)?;
    match target {
        PickTarget::Diffuse => Some(o.visual_texture_face(face as usize).texture),
        PickTarget::Normal | PickTarget::Specular => {
            let te = *o.te.as_ref()?.face(face as usize);
            let m = tool.face_legacy(env?, world, idx, face, &te)?;
            Some(if target == PickTarget::Normal {
                m.normal_map
            } else {
                m.specular_map
            })
        }
        PickTarget::PbrMaterial => BuildTool::gltf_asset(world, idx, face),
        _ => None,
    }
}

fn material_map(
    ui: &mut egui::Ui,
    p: &Palette,
    tool: &mut BuildTool,
    world: &World,
    env: &mut Env,
    id: Option<Uuid>,
    mixed: bool,
    caption: &str,
    target: PickTarget,
    enabled: bool,
    size: f32,
) {
    ui.vertical(|ui| {
        ui.set_width(size);
        ui.spacing_mut().item_spacing.y = if super::legacy::active(ui) { 0.0 } else { 2.0 };
        // A material asset is glTF, not an image: only its maps enter the image loader.
        let response = swatch(ui, p, env.images, &mut tool.ui.wanted_images, id, "", size, mixed, enabled);
        texture_drop::slot(ui, p, tool, world, response.rect, target, enabled);
        select_same_menu(p, &response, tool, world, Some(&*env), target, id.filter(|_| !mixed && enabled));
        #[cfg(test)]
        ui.ctx()
            .data_mut(|d| d.insert_temp(egui::Id::unique(("material_preview", format!("{target:?}"))), response.rect));
        ui.add_sized(
            [size, 14.0],
            egui::Label::new(RichText::new(caption).size(super::common::SMALL).color(p.muted)).truncate(),
        )
        .on_hover_text(caption);
        if response.on_hover_text(caption).clicked() {
            match target {
                PickTarget::PbrMaterial => tool
                    .ui
                    .picker
                    .open_materials(aurora_i18n::tr!("build-ui-texture-choose-material"), id.unwrap_or_default()),
                PickTarget::Diffuse => tool.ui.picker.open_with_defaults(
                    aurora_i18n::tr!("build-ui-texture-choose-texture"),
                    id.unwrap_or_default(),
                    Some(DEFAULT_TEXTURE),
                    false,
                ),
                PickTarget::Normal => tool.ui.picker.open_with_defaults(
                    aurora_i18n::tr!("build-ui-texture-choose-normal-map"),
                    id.unwrap_or_default(),
                    Some(DEFAULT_NORMAL),
                    true,
                ),
                PickTarget::Specular => tool.ui.picker.open_with_defaults(
                    aurora_i18n::tr!("build-ui-texture-choose-specular-map"),
                    id.unwrap_or_default(),
                    Some(DEFAULT_SPECULAR),
                    true,
                ),
                _ => tool.ui.picker.open_with_defaults(
                    &aurora_i18n::tr!("build-ui-texture-choose", cap = caption.to_owned()),
                    id.unwrap_or_default(),
                    None,
                    true,
                ),
            }
            if target.is_normal_map() {
                tool.ui.picker.blank_is_flat_normal();
            }
            tool.ui.pick_target = Some(target);
        }
    });
}

/// Two UV rows, with scale/flip, offset and rotation visible together.
///
/// Returns the components to write to every selected face: one committed
/// with a new value, or typed over a mixed ("—") field even when it equals
/// the first face's hidden value. LLPanelFace sends each spinner's commit on
/// its own (onCommitTextureScaleX / onCommitGLTFTextureScaleU…,
/// indra/newview/llpanelface.cpp): only that component reaches the faces and
/// the other, possibly mixed, components keep each face's value.
fn uv_controls(
    ui: &mut egui::Ui,
    p: &Palette,
    values: &mut [f32; 5],
    mixed: [bool; 5],
    decimals: usize,
    enabled: bool,
    axes: [&str; 2],
) -> [bool; 5] {
    let mut write = [false; 5];
    ui.add_enabled_ui(enabled, |ui| {
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            for (column, width, title) in [
                (0, 103.0, aurora_i18n::tr!("common-scale")),
                (1, 75.0, aurora_i18n::tr!("build-ui-texture-offset")),
                (2, 71.0, aurora_i18n::tr!("build-ui-texture-rotation")),
            ] {
                let height = if super::legacy::active(ui) { 60.0 } else { 78.0 };
                ui.allocate_ui_with_layout(egui::vec2(width, height), egui::Layout::top_down(egui::Align::Min), |ui| {
                    ui.label(RichText::new(title).size(super::common::SMALL).color(p.muted));
                    for (axis, name) in axes.iter().enumerate().take(if column == 2 { 1 } else { 2 }) {
                        let index = if column == 2 { 4 } else { column * 2 + axis };
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 3.0;
                            if column != 2 {
                                ui.label(RichText::new(*name).size(super::common::SMALL).color(p.muted));
                            }
                            let (increment, range, d) = match column {
                                0 => (0.1, -10000.0..=10000.0, decimals),
                                1 => (0.01, -1.0..=1.0, decimals),
                                _ => (1.0, -360.0..=360.0, decimals.min(2)),
                            };
                            let before = values[index];
                            let edit = super::common::spin_with_min_decimals(
                                ui,
                                &mut values[index],
                                increment,
                                range,
                                d,
                                if column == 2 { 71.0 } else { 65.0 },
                                mixed[index],
                                d.min(3),
                            );
                            // A release that moved nothing sends nothing; a
                            // number typed over "—" is sent as it is.
                            if edit.typed_over_mixed || (edit.commit && (values[index] - before).abs() > 1e-6) {
                                write[index] = true;
                            }
                            // FSPanelFace::onCommitFlip negates the shown value
                            // and forces the spinner's commit.
                            if column == 0
                                && super::compact::icon_button(ui, p, "arrows-exchange", aurora_i18n::tr!("common-rotate"), enabled)
                                    .clicked()
                            {
                                values[index] = -values[index];
                                write[index] = true;
                            }
                        });
                    }
                });
            }
        });
    });
    write
}

// ---------------------------------------------------------------- PBR

fn pbr(ui: &mut egui::Ui, p: &Palette, tool: &mut BuildTool, world: &mut World, env: &mut Env, sel: &[Sel]) {
    let (asset, asset_mixed) = same(sel.iter().map(|x| {
        world
            .objects
            .get(x.idx)
            .and_then(|object| object.local_texture(x.face as usize, crate::world::objects::LocalTextureSlot::Material))
            .or_else(|| BuildTool::gltf_asset(world, x.idx, x.face))
    }));
    let asset = asset.flatten();
    let has_all = sel.iter().all(|x| BuildTool::gltf_asset(world, x.idx, x.face).is_some());
    // effective material of the first face: base asset + override
    let first = sel[0];
    let over = BuildTool::gltf_override(world, first.idx, first.face);
    let base = asset.and_then(|a| env.scene.materials.get(&a));
    let loaded = base.is_some();
    let mut mat = base.map(|m| (*m).clone()).unwrap_or_default();
    // What "Save" stores: the base material under the faces' override, without
    // texture transforms (LLMaterialEditor::saveObjectsMaterialAs,
    // sanitizeAssetMaterial) nor this viewer's local previews.
    let mut save_mat = mat.clone();
    save_mat.apply_override(&over);
    save_mat.transforms = Default::default();
    if !asset.is_some_and(|asset| world.local_assets.contains_key(&asset)) {
        mat.apply_override(&over);
    }
    if let Some(appearance) = world
        .objects
        .get(first.idx)
        .and_then(|object| object.local_appearance(first.face as usize))
    {
        appearance.apply_pbr(&mut mat);
    }
    let face_transforms: Vec<[TextureTransform; 4]> = sel.iter().map(|x| face_pbr_transforms(world, env, x)).collect();
    // What each face's server override inherits; None while a material is
    // still loading: the UV fields wait for it rather than guess the pair.
    let inherited: Option<Vec<[TextureTransform; 4]>> = sel.iter().map(|x| face_server_pbr_transforms(world, env, x)).collect();
    // LLMaterialEditor::canModifyObjectsMaterial; not editable, the maps show no id
    let faces: Vec<(usize, u8)> = sel.iter().map(|x| (x.idx, x.face)).collect();
    let editable = has_all && tool.material_edit_allowed(world, &faces);
    let shown = |id: Option<Uuid>| id.filter(|_| editable);
    // A local material is the user's file: the Legacy Viewer reopens it in
    // the material editor instead; not offered here yet.
    let local = asset.is_some_and(|asset| world.local_assets.contains_key(&asset));
    // LLMaterialEditor::capabilitiesAvailable: the region takes materials
    let caps = world.main_has_cap("UpdateMaterialAgentInventory") && world.main_has_cap("UpdateMaterialTaskInventory");
    let save = if has_all && loaded && !asset_mixed && !local && caps {
        tool.material_save_allowed(world, &faces)
    } else {
        None
    };
    let maps_mixed = pbr_maps_mixed(sel.iter().map(|x| pbr_maps_shown(world, env, x.idx, x.face)));
    tool.ui.material_previews.poll();
    let model = asset.filter(|_| loaded && !asset_mixed).and_then(|asset| {
        tool.ui.material_previews.material_model(
            asset,
            std::sync::Arc::new(mat.clone()),
            crate::imports::preview::MaterialShape::Sphere,
            env.scene,
            &mut tool.ui.wanted_images,
            ui.ctx(),
        )
    });
    if super::legacy::active(ui) {
        legacy_texture::pbr_surface(
            ui,
            p,
            tool,
            world,
            env,
            sel,
            &mat,
            asset,
            asset_mixed,
            maps_mixed,
            model,
            editable,
            (&save_mat, save),
        );
    } else {
        let size = 56.0;
        let base = [mat.base_color_factor[0], mat.base_color_factor[1], mat.base_color_factor[2]].map(super::common::linear_to_srgb);
        let emissive = mat.emissive_factor.map(super::common::linear_to_srgb);
        let needs_pbr = aurora_i18n::tr!("build-material-tint-needs-pbr");
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = 10.0;
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = 10.0;
                    material_asset(ui, p, tool, world, asset, asset_mixed, model, size);
                    ui.spacing_mut().item_spacing.x = TINT_GAP;
                    let id = mat.base_color_texture;
                    material_map(
                        ui,
                        p,
                        tool,
                        world,
                        env,
                        shown(id),
                        editable && maps_mixed[0],
                        aurora_i18n::tr!("common-color"),
                        PickTarget::PbrMap(0),
                        editable,
                        size,
                    );
                    tint_strip(
                        ui,
                        p,
                        tool,
                        world,
                        env,
                        super::ColorTarget::PbrBase,
                        base,
                        editable,
                        aurora_i18n::tr!("build-material-base-tint"),
                        needs_pbr,
                        size,
                    );
                });
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = 10.0;
                    let id = mat.normal_texture;
                    material_map(
                        ui,
                        p,
                        tool,
                        world,
                        env,
                        shown(id),
                        editable && maps_mixed[1],
                        aurora_i18n::tr!("build-ui-texture-normal"),
                        PickTarget::PbrMap(1),
                        editable,
                        size,
                    );
                    ui.spacing_mut().item_spacing.x = TINT_GAP;
                    let id = mat.emissive_texture;
                    material_map(
                        ui,
                        p,
                        tool,
                        world,
                        env,
                        shown(id),
                        editable && maps_mixed[3],
                        aurora_i18n::tr!("build-ui-texture-emissive"),
                        PickTarget::PbrMap(3),
                        editable,
                        size,
                    );
                    tint_strip(
                        ui,
                        p,
                        tool,
                        world,
                        env,
                        super::ColorTarget::PbrEmissive,
                        emissive,
                        editable,
                        aurora_i18n::tr!("build-material-emissive-tint"),
                        needs_pbr,
                        size,
                    );
                });
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = 10.0;
                    let id = mat.metallic_roughness_texture;
                    material_map(
                        ui,
                        p,
                        tool,
                        world,
                        env,
                        shown(id),
                        editable && maps_mixed[2],
                        "(O)RM",
                        PickTarget::PbrMap(2),
                        editable,
                        size,
                    );
                    // Save to inventory, in the free cell under Emissive.
                    save_button(ui, p, tool, &save_mat, save, size);
                });
            });
            pbr_factors(ui, p, tool, world, sel, &mat, editable);
        });
    }
    ui.add_space(2.0);
    ui.scope(|ui| {
        // texture transforms
        ui.add_space(4.0);
        // texture transforms
        ui.add_space(4.0);
        let mut ch = tool.ui.pbr_channel;
        let channels = [
            (aurora_i18n::tr!("common-all"), 0usize),
            (aurora_i18n::tr!("common-color"), 1),
            (aurora_i18n::tr!("build-ui-texture-normal"), 2),
            ("(O)RM", 3),
            (aurora_i18n::tr!("build-ui-texture-emissive"), 4),
        ];
        let labels: Vec<(&str, bool)> = channels.iter().map(|(name, _)| (*name, true)).collect();
        if super::legacy::active(ui) {
            crate::ui::widgets::compact_tabs(ui, p, &mut ch, &labels);
        } else {
            tabs(ui, p, &mut ch, &labels);
        }
        tool.ui.pbr_channel = ch;
        // "All" covers the four channels and shows the base color's; the
        // others in the panel's order: base, normal, ORM, emissive. A
        // component is mixed when it differs between the selected faces or,
        // under "All", between the channels
        // (LLPanelFace::setMaterialOverridesFromSelection).
        let channels = pbr_placement_channels(ch);
        let components = |t: &TextureTransform| [t.scale[0], t.scale[1], t.offset[0], t.offset[1], t.rotation];
        let shown = components(&mat.transforms[channels.start]);
        let mixed: [bool; 5] = std::array::from_fn(|i| {
            face_transforms
                .iter()
                .flat_map(|transforms| &transforms[channels.clone()])
                .any(|t| (components(t)[i] - shown[i]).abs() > 1e-5)
        });
        let mut values = shown;
        values[4] = values[4].to_degrees();
        // The placement belongs to the face, not to the material's asset:
        // the rights of the material's item do not hold it back, only the
        // object's, which every selected face has passed (`selected`), and
        // a face without PBR (the `new_state` of LLPanelFace::updateUIGLTF,
        // the same in Firestorm and Alchemy).
        let placeable = has_all && inherited.is_some();
        let write = uv_controls(ui, p, &mut values, mixed, 5, placeable, ["U", "V"]);
        if let Some(inherited) = inherited.as_deref()
            && write.contains(&true)
        {
            // LLPanelFace::updateGLTFTextureTransform: the committed
            // component only, on each face's override and each channel.
            // apply_override takes a scale or an offset as a whole pair, so
            // a pair with a committed component starts from what that face
            // and channel inherit on the server: the other component keeps
            // its value, the base material's when the override has none.
            // Better than LLPanelFace, which starts from the raw override
            // and resets that component to the identity. Like it, a pair
            // that ends at the identity (scale 1 1, offset 0 0) is "no
            // override" to applyOverride: the material's own pair shows.
            let new = [values[0], values[1], values[2], values[3], values[4].to_radians()];
            tool.edit_gltf_faces(world, sel, |k, o| {
                for channel in channels.clone() {
                    let shown = inherited[k][channel];
                    let t = &mut o.transforms[channel];
                    if write[0] || write[1] {
                        t.scale = shown.scale;
                    }
                    if write[2] || write[3] {
                        t.offset = shown.offset;
                    }
                    let mut a = components(t);
                    for i in (0..5).filter(|&i| write[i]) {
                        a[i] = new[i];
                    }
                    *t = TextureTransform {
                        scale: [a[0], a[1]],
                        offset: [a[2], a[3]],
                        rotation: a[4],
                    };
                }
            });
        }
    });
}

/// The texture transforms a face's server override applies over: its
/// server material's (never a local material's preview, which only this
/// viewer shows) under that override (LLGLTFMaterial::applyOverride).
/// None while the material loads; a material that cannot be had renders
/// as the default one, so the override applies over the identity.
fn face_server_pbr_transforms(world: &World, env: &mut Env, x: &Sel) -> Option<[TextureTransform; 4]> {
    let mut mat = aurora_assets::PbrMaterial::default();
    if let Some(asset) = BuildTool::gltf_asset(world, x.idx, x.face) {
        match env.scene.materials.resolve(&asset) {
            crate::scene::meshes::MaterialStatus::Loaded(m) => mat.transforms = m.transforms,
            crate::scene::meshes::MaterialStatus::Pending => return None,
            crate::scene::meshes::MaterialStatus::Missing => {}
        }
    }
    mat.apply_override(&BuildTool::gltf_override(world, x.idx, x.face));
    Some(mat.transforms)
}

/// The textures a face shows on its four PBR maps: its override's, else its
/// base material's, nil for none; `None` while that material is not loaded
/// (the `texture_map_id` of LLSelectedTEGetmatId::apply,
/// indra/newview/fspanelface.cpp). A local file comes first, as in `pbr`.
pub(super) fn pbr_maps_shown(world: &World, env: &Env, idx: usize, face: u8) -> Option<[Uuid; 4]> {
    use crate::world::objects::LocalTextureSlot;
    let object = world.objects.get(idx)?;
    let asset = object
        .local_texture(face as usize, LocalTextureSlot::Material)
        .or_else(|| BuildTool::gltf_asset(world, idx, face))?;
    let base = env.scene.materials.peek(&asset)?;
    let mut shown = [
        base.base_color_texture,
        base.normal_texture,
        base.metallic_roughness_texture,
        base.emissive_texture,
    ]
    .map(Option::unwrap_or_default);
    if !world.local_assets.contains_key(&asset) {
        for (shown, over) in shown.iter_mut().zip(BuildTool::gltf_override(world, idx, face).textures) {
            // applyOverrideUUID
            if over == aurora_assets::material::OVERRIDE_NULL_UUID {
                *shown = Uuid::nil();
            } else if !over.is_nil() {
                *shown = over;
            }
        }
    }
    for (channel, shown) in shown.iter_mut().enumerate() {
        if let Some(local) = object.local_texture(face as usize, LocalTextureSlot::Pbr(channel)) {
            *shown = local;
        }
    }
    Some(shown)
}

/// Per PBR map, whether the faces show different textures: the map's swatch
/// and picker are then tentative (LLSelectedTEGetmatId's `mIdenticalMap` and
/// FSPanelFace::updateUIGLTF's `setTentative(!func.mIdenticalMap[...])`,
/// indra/newview/fspanelface.cpp). A face whose material is still loading
/// counts as different.
pub(super) fn pbr_maps_mixed(shown: impl IntoIterator<Item = Option<[Uuid; 4]>>) -> [bool; 4] {
    let mut mixed = [false; 4];
    let mut first: Option<[Uuid; 4]> = None;
    for (n, shown) in shown.into_iter().enumerate() {
        match (first, shown) {
            (None, shown) if n == 0 => first = shown,
            (Some(first), Some(shown)) => {
                for (mixed, (first, shown)) in mixed.iter_mut().zip(first.iter().zip(&shown)) {
                    *mixed |= first != shown;
                }
            }
            _ => mixed = [true; 4],
        }
    }
    mixed
}

/// The texture transforms a face renders with: its material's under its
/// override (LLGLTFMaterial::applyOverride), as `pbr` builds the first face's.
fn face_pbr_transforms(world: &World, env: &mut Env, x: &Sel) -> [TextureTransform; 4] {
    let asset = world
        .objects
        .get(x.idx)
        .and_then(|object| object.local_texture(x.face as usize, crate::world::objects::LocalTextureSlot::Material))
        .or_else(|| BuildTool::gltf_asset(world, x.idx, x.face));
    let mut mat = aurora_assets::PbrMaterial {
        transforms: asset
            .and_then(|asset| env.scene.materials.get(&asset))
            .map(|m| m.transforms)
            .unwrap_or_default(),
        ..Default::default()
    };
    if !asset.is_some_and(|asset| world.local_assets.contains_key(&asset)) {
        mat.apply_override(&BuildTool::gltf_override(world, x.idx, x.face));
    }
    mat.transforms
}

#[allow(clippy::too_many_arguments)]
fn pbr_factors(
    ui: &mut egui::Ui,
    p: &Palette,
    tool: &mut BuildTool,
    world: &mut World,
    sel: &[Sel],
    mat: &aurora_assets::material::PbrMaterial,
    editable: bool,
) {
    ui.vertical(|ui| {
        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Truncate);
        ui.spacing_mut().item_spacing.y = 3.0;
        let label_width = 62.0;
        let ctrl = (ui.available_width() - label_width - ui.spacing().item_spacing.x).max(54.0);
        let field_width = ctrl.min(80.0);
        glow_row(ui, p, tool, world, sel, label_width, field_width);
        if let Some(v) = check(ui, p, mat.double_sided, false, aurora_i18n::tr!("common-double-sided"), editable) {
            tool.edit_gltf(world, sel, |o| o.double_sided = Some(v));
        }
        ui.add_enabled_ui(editable, |ui| {
            let bc = mat.base_color_factor;
            let mut alpha = bc[3];
            row(ui, p, aurora_i18n::tr!("common-alpha"), label_width, |ui| {
                if spin(ui, &mut alpha, 0.1, 0.0..=1.0, 3, field_width, false).commit {
                    tool.edit_gltf(world, sel, |o| o.base_color_factor = Some([bc[0], bc[1], bc[2], alpha]));
                }
            });
            let modes = [
                (aurora_i18n::tr!("common-opaque"), AlphaMode::Opaque),
                (aurora_i18n::tr!("build-ui-texture-blend"), AlphaMode::Blend),
                (aurora_i18n::tr!("build-ui-texture-masking"), AlphaMode::Mask),
            ];
            row(ui, p, aurora_i18n::tr!("build-ui-texture-mode"), label_width, |ui| {
                if let Some(mode) = combo(ui, "pbr_alpha_mode", Some(mat.alpha_mode), &modes, (ctrl - 8.0).max(60.0), editable) {
                    tool.edit_gltf(world, sel, |o| o.alpha_mode = Some(mode));
                }
            });
            let mut cutoff = mat.alpha_cutoff;
            ui.add_enabled_ui(mat.alpha_mode == AlphaMode::Mask, |ui| {
                row(ui, p, aurora_i18n::tr!("build-ui-texture-cut"), label_width, |ui| {
                    if spin(ui, &mut cutoff, 0.1, 0.0..=1.0, 3, field_width, false).commit {
                        tool.edit_gltf(world, sel, |o| o.alpha_cutoff = Some(cutoff));
                    }
                });
            });
            ui.add_space(5.0);
            for (name, value, metallic) in [
                (aurora_i18n::tr!("build-ui-texture-metallic"), mat.metallic_factor, true),
                (aurora_i18n::tr!("build-ui-texture-roughness"), mat.roughness_factor, false),
            ] {
                let mut v = value;
                row(ui, p, name, label_width, |ui| {
                    if spin(ui, &mut v, 0.1, 0.0..=1.0, 3, field_width, false).commit {
                        tool.edit_gltf(world, sel, |o| {
                            if metallic {
                                o.metallic_factor = Some(v)
                            } else {
                                o.roughness_factor = Some(v)
                            }
                        });
                    }
                });
            }
        });
    });
}

// --------------------------------------------------------- Blinn-Phong

#[allow(clippy::too_many_arguments)]
fn blinn_phong(ui: &mut egui::Ui, p: &Palette, tool: &mut BuildTool, world: &mut World, s: &mut BuildSettings, env: &mut Env, sel: &[Sel]) {
    let legacy: Vec<Option<LegacyMaterial>> = sel
        .iter()
        .map(|x| {
            let mut material = tool.face_legacy(env, world, x.idx, x.face, &x.te);
            if let Some(appearance) = world.objects.get(x.idx).and_then(|object| object.local_appearance(x.face as usize)) {
                let value = material.get_or_insert_with(|| default_legacy_for_face(env, world, x));
                appearance.apply_legacy(value);
            }
            material
        })
        .collect();
    let (tex, tex_mixed) = same(sel.iter().map(|x| {
        world
            .objects
            .get(x.idx)
            .map_or(x.te.texture, |object| object.visual_texture_face(x.face as usize).texture)
    }));
    let (normal, normal_mixed) = same(legacy.iter().map(|m| m.as_ref().map(|m| m.normal_map).unwrap_or_default()));
    let (spec, spec_mixed) = same(legacy.iter().map(|m| m.as_ref().map(|m| m.specular_map).unwrap_or_default()));
    let normal = normal.filter(|n| !n.is_nil());
    let spec = spec.filter(|n| !n.is_nil());
    let water = sel.iter().all(|x| is_hide_water(&x.te, legacy[0].as_ref()));
    let editable = !water;
    let known = !tool.materials_loading(env.scene, world, sel);
    // the same squares as the PBR maps
    let size = 56.0;
    let (col, _) = same(sel.iter().map(|x| [x.te.color[0], x.te.color[1], x.te.color[2]]));
    let sc = legacy[0].as_ref().map(|m| m.specular_color).unwrap_or([255; 4]);
    let spec_rgb = [sc[0] as f32 / 255.0, sc[1] as f32 / 255.0, sc[2] as f32 / 255.0];
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = 10.0;
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            for (id, mixed, caption, target, tint) in [
                (
                    tex,
                    tex_mixed,
                    aurora_i18n::tr!("build-ui-texture-diffuse"),
                    PickTarget::Diffuse,
                    Some((
                        super::ColorTarget::Diffuse,
                        col.unwrap_or([1.0; 3]),
                        editable,
                        aurora_i18n::tr!("build-material-diffuse-tint"),
                        "",
                    )),
                ),
                (
                    normal,
                    normal_mixed,
                    aurora_i18n::tr!("build-ui-texture-normal"),
                    PickTarget::Normal,
                    None,
                ),
                (
                    spec,
                    spec_mixed,
                    aurora_i18n::tr!("build-ui-texture-specular"),
                    PickTarget::Specular,
                    Some((
                        super::ColorTarget::Specular,
                        spec_rgb,
                        editable && known && spec.is_some(),
                        aurora_i18n::tr!("build-material-specular-tint"),
                        aurora_i18n::tr!("build-material-tint-needs-specular"),
                    )),
                ),
            ] {
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = TINT_GAP;
                    let enabled = editable && (known || target == PickTarget::Diffuse);
                    material_map(ui, p, tool, world, env, id, mixed, caption, target, enabled, size);
                    if let Some((target, rgb, enabled, tip, hint)) = tint {
                        tint_strip(ui, p, tool, world, env, target, rgb, enabled, tip, hint, size);
                    }
                });
            }
        });
        ui.vertical(|ui| {
            ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Truncate);
            ui.spacing_mut().item_spacing.y = 3.0;
            let label_width = 86.0;
            let ctrl = (ui.available_width() - label_width - ui.spacing().item_spacing.x).max(60.0);
            let field_width = ctrl.min(80.0);
            let combo_width = (ctrl - 8.0).max(60.0);
            // Fullbright and glow share a row, as in the Legacy panel.
            ui.horizontal(|ui| {
                let (fb, fb_mixed) = same(sel.iter().map(|x| x.te.bump_shiny_fullbright & TEM_FULLBRIGHT != 0));
                if let Some(v) = check(
                    ui,
                    p,
                    fb.unwrap_or(false),
                    fb_mixed,
                    aurora_i18n::tr!("build-ui-texture-fullbright"),
                    editable,
                ) {
                    tool.edit_faces(world, |f, _, _| {
                        f.bump_shiny_fullbright = if v {
                            f.bump_shiny_fullbright | TEM_FULLBRIGHT
                        } else {
                            f.bump_shiny_fullbright & !TEM_FULLBRIGHT
                        }
                    });
                }
                let (g, g_mixed) = same(sel.iter().map(|x| x.te.glow));
                let mut g = g.unwrap_or(0.0);
                super::common::label(ui, p, aurora_i18n::tr!("build-ui-texture-glow"));
                let w = (ui.available_width() - 2.0).clamp(54.0, 80.0);
                if spin(ui, &mut g, 0.1, 0.0..=1.0, 3, w, g_mixed).commit {
                    tool.edit_faces(world, |f, _, _| f.glow = g);
                }
            });
            let (alpha, alpha_mixed) = same(sel.iter().map(|x| x.te.color[3]));
            let mut transp = (1.0 - alpha.unwrap_or(1.0)) * 100.0;
            row(ui, p, aurora_i18n::tr!("build-ui-texture-transparency"), label_width, |ui| {
                if spin(ui, &mut transp, 2.0, 0.0..=100.0, 0, field_width, alpha_mixed).commit {
                    let a = (100.0 - transp) / 100.0;
                    tool.edit_faces(world, |f, _, _| f.color[3] = a);
                }
                ui.label("%");
            });
            // alpha mode, mask cutoff
            let has_alpha = tex.and_then(|t| env.scene.textures.has_alpha_channel(&t)).unwrap_or(false);
            let transp_zero = sel.iter().all(|x| x.te.color[3] >= 1.0);
            let default_mode = if has_alpha { alpha_mode::BLEND } else { alpha_mode::NONE };
            let (mode, mode_mixed) = same(
                legacy
                    .iter()
                    .map(|m| m.as_ref().map(|m| m.diffuse_alpha_mode).unwrap_or(default_mode)),
            );
            let mode = if !transp_zero { Some(alpha_mode::BLEND) } else { mode };
            row(ui, p, aurora_i18n::tr!("build-ui-texture-alpha-mode"), label_width, |ui| {
                let current = if mode_mixed { None } else { mode };
                if let Some(m) = combo(
                    ui,
                    "bp_alpha_mode",
                    current,
                    &alpha_modes(),
                    combo_width,
                    editable && known && has_alpha && transp_zero,
                ) {
                    tool.set_alpha_mode(env, world, sel, m);
                }
            });
            let (cut, cut_mixed) = same(legacy.iter().map(|m| m.as_ref().map(|m| m.alpha_cutoff as i32).unwrap_or(127)));
            let mut cut = cut.unwrap_or(127) as f32;
            ui.add_enabled_ui(editable && known && mode == Some(alpha_mode::MASK), |ui| {
                row(ui, p, aurora_i18n::tr!("build-ui-texture-mask-cutoff"), label_width, |ui| {
                    if spin(ui, &mut cut, 1.0, 0.0..=255.0, 0, field_width, cut_mixed).commit {
                        tool.edit_legacy(env, world, sel, |x| x.alpha_cutoff = cut as u8);
                    }
                });
            });
            ui.add_space(5.0);
            let (bump, bump_mixed) = same(sel.iter().map(|x| x.te.bump_shiny_fullbright & TEM_BUMP_MASK));
            let mut items: Vec<(&str, u8)> = bumps().iter().enumerate().map(|(i, n)| (*n, i as u8)).collect();
            let shown = if normal.is_some() {
                items.push((aurora_i18n::tr!("build-ui-texture-use-texture"), BUMPY_TEXTURE));
                Some(BUMPY_TEXTURE)
            } else if bump_mixed {
                None
            } else {
                bump
            };
            row(ui, p, aurora_i18n::tr!("build-ui-texture-bumpiness"), label_width, |ui| {
                if let Some(b) = combo(ui, "bumpiness", shown, &items, combo_width, editable && known)
                    && b != BUMPY_TEXTURE
                {
                    tool.edit_faces(world, |f, _, _| {
                        f.bump_shiny_fullbright = (f.bump_shiny_fullbright & !TEM_BUMP_MASK) | b
                    });
                    // a bump code replaces the normal map (FSPanelFace::sendBump)
                    if normal.is_some() {
                        tool.edit_legacy(env, world, sel, |m| m.normal_map = Uuid::nil());
                    }
                }
            });
            let (shiny, shiny_mixed) = same(sel.iter().map(|x| x.te.bump_shiny_fullbright >> TEM_SHINY_SHIFT));
            let mut items: Vec<(&str, u8)> = shines().iter().enumerate().map(|(i, n)| (*n, i as u8)).collect();
            let shown = if spec.is_some() {
                items.push((aurora_i18n::tr!("build-ui-texture-use-texture"), SHINY_TEXTURE));
                Some(SHINY_TEXTURE)
            } else if shiny_mixed {
                None
            } else {
                shiny
            };
            // Labels of panel_tools_texture.xml: "Shininess" for this menu,
            // "Glossiness" for the specular exponent below.
            row(ui, p, aurora_i18n::tr!("build-ui-texture-shininess"), label_width, |ui| {
                if let Some(v) = combo(ui, "shininess", shown, &items, combo_width, editable && known)
                    && v != SHINY_TEXTURE
                {
                    tool.edit_faces(world, |f, _, _| {
                        f.bump_shiny_fullbright = (f.bump_shiny_fullbright & !(3 << TEM_SHINY_SHIFT)) | (v << TEM_SHINY_SHIFT)
                    });
                    if spec.is_some() {
                        tool.edit_legacy(env, world, sel, |m| m.specular_map = Uuid::nil());
                    }
                }
            });
            // Glossiness and environment stay in place, greyed without a specular map.
            let (gl, gl_mixed) = same(legacy.iter().map(|m| m.as_ref().map(|m| m.specular_exp).unwrap_or(51)));
            let (env_i, env_mixed) = same(legacy.iter().map(|m| m.as_ref().map(|m| m.env_intensity).unwrap_or(0)));
            let mut g = gl.unwrap_or(51) as f32;
            let mut en = env_i.unwrap_or(0) as f32;
            ui.add_enabled_ui(editable && known && spec.is_some(), |ui| {
                row(ui, p, aurora_i18n::tr!("build-legacy-glossiness"), label_width, |ui| {
                    if spin(ui, &mut g, 1.0, 0.0..=255.0, 0, field_width, gl_mixed).commit {
                        tool.edit_legacy(env, world, sel, |m| m.specular_exp = g as u8);
                    }
                });
                row(ui, p, aurora_i18n::tr!("common-environment"), label_width, |ui| {
                    if spin(ui, &mut en, 1.0, 0.0..=255.0, 0, field_width, env_mixed).commit {
                        tool.edit_legacy(env, world, sel, |m| m.env_intensity = en as u8);
                    }
                });
            });
        });
    });
    ui.add_space(2.0);
    bp_transforms(ui, p, tool, world, s, env, sel, &legacy, normal, spec, editable);
}

/// The UV spinners edit the reference while planar alignment is on. Two
/// aligned neighbours can have different offsets and rotations in their TEs.
fn bp_uv_fields(values: &[[f32; 5]], reference: Option<(usize, bool)>) -> ([f32; 5], [bool; 5]) {
    if let Some((r, aligned)) = reference {
        return (values[r], [!aligned; 5]);
    }
    let first = values[0];
    (
        first,
        std::array::from_fn(|i| values.iter().any(|v| (v[i] - first[i]).abs() > 1e-5)),
    )
}

fn te_xform(f: &TextureFace) -> Xform {
    Xform {
        scale: glam::Vec2::new(f.scale_s, f.scale_t),
        offset: glam::Vec2::new(f.offset_s, f.offset_t),
        rotation: f.rotation,
    }
}

/// FSPanelFaceGetIsAlignedTEFunctor's tolerance for packed UVs. Offsets a
/// whole tile apart and rotations a full turn apart draw the same texture.
fn has_planar_xform(te: &TextureFace, expected: Xform) -> bool {
    let actual = te_xform(te);
    let offset = actual.offset - expected.offset;
    let angle = actual.rotation - expected.rotation;
    let turn = std::f32::consts::TAU;
    actual.scale.abs_diff_eq(expected.scale, 1.0 / 4096.0)
        && (offset - offset.round()).abs().max_element() < 1.0 / 4096.0
        && (angle - (angle / turn).round() * turn).abs() < 1.0 / 64.0
}

/// The projection only changes when the drawn mesh, its transform or the
/// face changes. Keep it while editing to avoid walking triangles every frame.
#[derive(Clone, Default)]
struct CachedPlanarFace {
    geom: std::sync::Weak<crate::scene::GpuGeom>,
    model: glam::Mat4,
    face: u8,
    projection: Option<PlanarFace>,
}

impl CachedPlanarFace {
    fn get(&mut self, env: &Env, world: &World, x: &Sel, now: std::time::Instant) -> Option<PlanarFace> {
        let (model, geom) = env.scene.drawn_geometry(world, x.idx, now)?;
        if self.geom.as_ptr() != std::sync::Arc::as_ptr(&geom) || self.model != model || self.face != x.face {
            self.geom = std::sync::Arc::downgrade(&geom);
            self.model = model;
            self.face = x.face;
            self.projection = project_face(model, &geom, x.face);
        }
        self.projection
    }
}

fn planar_selection_aligned(cache: &mut Vec<CachedPlanarFace>, world: &World, env: &Env, sel: &[Sel], r: usize) -> bool {
    if sel.len() == 1 {
        return true;
    }
    cache.resize_with(sel.len(), CachedPlanarFace::default);
    let now = std::time::Instant::now();
    let Some(reference) = cache[r].get(env, world, &sel[r], now) else {
        return false;
    };
    let transform = te_xform(&sel[r].te);
    sel.iter().zip(cache).enumerate().all(|(i, (x, cached))| {
        i == r
            || cached
                .get(env, world, x, now)
                .and_then(|target| aligned(&reference, &transform, &target))
                .is_some_and(|expected| has_planar_xform(&x.te, expected))
    })
}

/// FSPanelFaceSetTEFunctor reads the active tab's controls on the reference.
/// With independent material edits, only the normal/specular rotation
/// commits run this alignment; synchronized edits run it for every field.
fn commit_planar_uvs(
    tool: &mut BuildTool,
    world: &mut World,
    env: &Env,
    sel: &[Sel],
    values: [f32; 5],
    sync: bool,
    rotation: bool,
) -> bool {
    if !tool.ui.planar_align || !sel.iter().all(|x| x.te.planar()) || !(tool.ui.bp_channel == 0 || sync || rotation) {
        return false;
    }
    let Some(r) = tool.align_reference(world, sel) else { return false };
    tool.edit_faces(world, |f, idx, face| {
        if (idx, face) == (sel[r].idx, sel[r].face) {
            [f.scale_s, f.scale_t, f.offset_s, f.offset_t, f.rotation] = values;
        }
    });
    tool.align_planar_faces(world, env, sel, AlignLayer::All);
    true
}

/// Shared UV commits for the Aurora controls and the Legacy vertical rows.
#[allow(clippy::too_many_arguments)]
fn bp_transforms(
    ui: &mut egui::Ui,
    p: &Palette,
    tool: &mut BuildTool,
    world: &mut World,
    s: &mut BuildSettings,
    env: &mut Env,
    sel: &[Sel],
    legacy: &[Option<LegacyMaterial>],
    normal: Option<Uuid>,
    spec: Option<Uuid>,
    editable: bool,
) {
    ui.scope(|ui| {
        // UV of the diffuse / normal / specular maps
        ui.add_space(4.0);
        let mut ch = tool.ui.bp_channel;
        let labels = [
            (aurora_i18n::tr!("build-ui-texture-diffuse"), true),
            (aurora_i18n::tr!("build-ui-texture-normal"), true),
            (aurora_i18n::tr!("build-ui-texture-specular"), true),
        ];
        if super::legacy::active(ui) {
            crate::ui::widgets::compact_tabs(ui, p, &mut ch, &labels);
        } else {
            tabs(ui, p, &mut ch, &labels);
        }
        tool.ui.bp_channel = ch;
        let planar = sel.iter().all(|x| x.te.media_flags & TEM_TEX_GEN_MASK == TEX_GEN_PLANAR);
        // planar mapping shows twice the scale (FSPanelFace::updateUI)
        let k = if planar { 2.0 } else { 1.0 };
        let read = |x: &Sel, m: &Option<LegacyMaterial>| -> [f32; 5] {
            match ch {
                1 => m
                    .as_ref()
                    .map(|m| [m.normal_st[0], m.normal_st[1], m.normal_st[2], m.normal_st[3], m.normal_rot]),
                2 => m.as_ref().map(|m| {
                    [
                        m.specular_st[0],
                        m.specular_st[1],
                        m.specular_st[2],
                        m.specular_st[3],
                        m.specular_rot,
                    ]
                }),
                _ => Some([x.te.scale_s, x.te.scale_t, x.te.offset_s, x.te.offset_t, x.te.rotation]),
            }
            .unwrap_or([1.0, 1.0, 0.0, 0.0, 0.0])
        };
        let vals: Vec<[f32; 5]> = sel.iter().zip(legacy).map(|(x, m)| read(x, m)).collect();
        let reference = if planar && tool.ui.planar_align {
            tool.align_reference(world, sel)
        } else {
            None
        };
        let aligned = reference.map(|r| {
            let id = ui.scope_id().with("planar-face-projections");
            let all_aligned = ui.data_mut(|d| planar_selection_aligned(d.get_temp_mut_or_default(id), world, env, sel, r));
            (r, all_aligned)
        });
        let (seed, mixed) = bp_uv_fields(&vals, aligned);
        let mut v = seed;
        v[0] *= k;
        v[1] *= k;
        v[4] = v[4].to_degrees();
        let decimals = s.decimal_precision.min(7) as usize;

        // the diffuse repeats too, when the other maps follow them
        let alone = ch == 0 && !s.sync_materials && !tool.ui.planar_align;
        let editable = editable && (alone || !tool.materials_loading(env.scene, world, sel));
        let axes = if super::legacy::active(ui) { ["U", "V"] } else { ["H", "V"] };
        let write = uv_controls(ui, p, &mut v, mixed, decimals, editable, axes);

        if write.contains(&true) {
            // only the committed components; the others keep each face's value
            let changed: Vec<usize> = (0..5).filter(|&i| write[i]).collect();
            let edited = [v[0] / k, v[1] / k, v[2], v[3], v[4].to_radians()];
            let new = std::array::from_fn(|i| if write[i] { edited[i] } else { seed[i] });
            let sync = s.sync_materials;
            if commit_planar_uvs(tool, world, env, sel, new, sync, write[4]) {
                return;
            }
            let set = |a: &mut [f32; 5]| {
                for &i in &changed {
                    a[i] = new[i];
                }
            };
            if ch == 0 {
                tool.edit_faces(world, |f, _, _| {
                    let mut a = [f.scale_s, f.scale_t, f.offset_s, f.offset_t, f.rotation];
                    set(&mut a);
                    [f.scale_s, f.scale_t, f.offset_s, f.offset_t, f.rotation] = a;
                });
            }
            if ch == 1 || (ch == 0 && sync && normal.is_some()) {
                tool.edit_legacy(env, world, sel, |m| {
                    let mut a = [m.normal_st[0], m.normal_st[1], m.normal_st[2], m.normal_st[3], m.normal_rot];
                    set(&mut a);
                    m.normal_st = [a[0], a[1], a[2], a[3]];
                    m.normal_rot = a[4];
                });
            }
            if ch == 2 || (ch == 0 && sync && spec.is_some()) {
                tool.edit_legacy(env, world, sel, |m| {
                    let mut a = [
                        m.specular_st[0],
                        m.specular_st[1],
                        m.specular_st[2],
                        m.specular_st[3],
                        m.specular_rot,
                    ];
                    set(&mut a);
                    m.specular_st = [a[0], a[1], a[2], a[3]];
                    m.specular_rot = a[4];
                });
            }
        }
    });
}

/// A "hide water" face (FSPanelFace: alpha gradient diffuse, opaque, no maps).
fn is_hide_water(te: &TextureFace, m: Option<&LegacyMaterial>) -> bool {
    te.texture == IMG_ALPHA_GRAD && te.color[3] >= 1.0 && m.is_none_or(|m| m.normal_map.is_nil() && m.specular_map.is_nil())
}

/// Whether a selected face has a PBR material, a local one included.
/// "Occlude water" is off then (has_pbr_material of LLPanelFace::updateUI,
/// Second Life viewer, indra/newview/llpanelface.cpp): it rewrites the
/// Blinn-Phong textures, which the PBR material hides.
fn any_pbr(world: &World, sel: &[Sel]) -> bool {
    sel.iter().any(|x| {
        BuildTool::gltf_asset(world, x.idx, x.face).is_some()
            || world.objects.get(x.idx).is_some_and(|object| {
                object
                    .local_texture(x.face as usize, crate::world::objects::LocalTextureSlot::Material)
                    .is_some()
            })
    })
}

#[cfg(test)]
mod empty_map_tests {
    use super::*;

    #[test]
    fn only_the_normal_maps_have_a_flat_blank() {
        for target in [PickTarget::Normal, PickTarget::PbrMap(1)] {
            assert!(target.is_normal_map(), "{target:?}");
        }
        for target in [
            PickTarget::Diffuse,
            PickTarget::Specular,
            PickTarget::PbrMap(0),
            PickTarget::PbrMap(2),
            PickTarget::PbrMap(3),
        ] {
            assert!(!target.is_normal_map(), "{target:?}");
        }
    }

    #[test]
    fn empty_map_uvs_survive_material_submission_and_later_texture_assignment() {
        let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        for event in crate::demo::events().into_iter().chain(crate::demo::face_selection_events(false)) {
            world.apply(event);
        }
        let idx = world.objects.index_of_uuid(&crate::demo::action_id(99620)).unwrap();
        let mut tool = BuildTool::default();
        tool.click_select(&mut world, &BuildSettings::default(), Some(idx), false);
        let sel = selected(&tool, &world);
        assert!(!sel.is_empty());
        let mut scene = crate::scene::Scene::new(std::env::temp_dir(), world.avatar_lib.clone());
        let mut media = Default::default();
        let mut env = Env {
            images: &Default::default(),
            media: &mut media,
            scene: &mut scene,
            zoom_fraction: 0.0,
            property_lines: &mut false,
            demo: false,
        };
        tool.out.clear();
        tool.edit_legacy(&env, &world, &sel, |m| {
            m.normal_st = [2.0, 3.0, 0.1, -0.2];
            m.normal_rot = 0.5;
            m.specular_st = [4.0, 5.0, -0.3, 0.4];
            m.specular_rot = -0.5;
        });
        let material = tool.face_legacy(&env, &world, idx, sel[0].face, &sel[0].te).unwrap();
        assert!(material.normal_map.is_nil() && material.specular_map.is_nil());
        let body = tool
            .out
            .iter()
            .find_map(|command| match command {
                aurora_net::NetCommand::Build(aurora_net::build::BuildCmd::Cap { cap, body, .. }) if cap == "RenderMaterials" => Some(body),
                _ => None,
            })
            .unwrap();
        let payload = crate::scene::legacy_mat::unzip_llsd(body.get("Zipped").as_binary()).unwrap();
        let encoded = payload.get("FullMaterialsPerFace").as_array()[0].get("Material");
        assert_eq!(LegacyMaterial::from_llsd(encoded), material);
        tool.apply_texture(&mut world, &mut env, PickTarget::Normal, DEFAULT_NORMAL, &sel);
        tool.apply_texture(&mut world, &mut env, PickTarget::Specular, DEFAULT_SPECULAR, &sel);
        let assigned = tool.face_legacy(&env, &world, idx, sel[0].face, &sel[0].te).unwrap();
        assert_eq!(assigned.normal_map, DEFAULT_NORMAL);
        assert_eq!(assigned.specular_map, DEFAULT_SPECULAR);
        assert_eq!((assigned.normal_st, assigned.normal_rot), (material.normal_st, material.normal_rot));
        assert_eq!(
            (assigned.specular_st, assigned.specular_rot),
            (material.specular_st, material.specular_rot)
        );
        tool.apply_texture(&mut world, &mut env, PickTarget::Normal, Uuid::nil(), &sel);
        tool.apply_texture(&mut world, &mut env, PickTarget::Specular, Uuid::nil(), &sel);
        assert_eq!(tool.face_legacy(&env, &world, idx, sel[0].face, &sel[0].te), Some(material));
    }
}

/// getSelectedGLTFMaterialMaxRepeats for one face and channel: the larger of
/// the channel's U scale per meter along the face's S axis and its V scale
/// per meter along the T axis (indra/newview/llpanelface.cpp).
pub(super) fn gltf_max_repeats(t: &TextureTransform, object_scale: glam::Vec3, face: u8) -> f32 {
    let (sa, ta) = te_st_axes(face);
    (t.scale[0] / object_scale[sa].max(0.001)).max(t.scale[1] / object_scale[ta].max(0.001))
}

/// The texture transform scale that gives `repeats` per meter on a face
/// (LLPanelFace::onCommitGLTFRepeatsPerMeter, updateSelectedGLTFMaterialsWithScale).
pub(super) fn gltf_repeats_scale(repeats: f32, object_scale: glam::Vec3, face: u8) -> [f32; 2] {
    let (sa, ta) = te_st_axes(face);
    [object_scale[sa] * repeats, object_scale[ta] * repeats]
}

/// The PBR channels the placement tab covers: "All" is the four, shown by
/// the base color's (getSelectedGLTFMaterialMaxRepeats reads base color for
/// GLTF_TEXTURE_INFO_COUNT); the others are base, normal, ORM, emissive.
fn pbr_placement_channels(pbr_channel: usize) -> std::ops::Range<usize> {
    if pbr_channel == 0 { 0..4 } else { pbr_channel - 1..pbr_channel }
}

/// Repeats / meter under the PBR / Blinn-Phong sub-tabs. On the PBR tab it
/// reads and writes the material override's texture transforms, which a
/// PBR face renders with, instead of the texture entry's repeats, which it
/// ignores (LLPanelFace's gltfRptctrl beside the Blinn-Phong mTexRepeat).
fn repeats_meter(ui: &mut egui::Ui, p: &Palette, tool: &mut BuildTool, world: &mut World, env: &mut Env, sel: &[Sel]) {
    if tool.ui.tex_tab == 1 {
        pbr_repeats_meter(ui, p, tool, world, env, sel);
    } else {
        legacy_repeats_meter(ui, p, tool, world, sel);
    }
}

/// Port of the PBR repeats of LLPanelFace::updateUI and
/// onCommitGLTFRepeatsPerMeter (indra/newview/llpanelface.cpp).
fn pbr_repeats_meter(ui: &mut egui::Ui, p: &Palette, tool: &mut BuildTool, world: &mut World, env: &mut Env, sel: &[Sel]) {
    let planar = sel.iter().all(|x| x.te.media_flags & TEM_TEX_GEN_MASK == TEX_GEN_PLANAR);
    let has_all = sel.iter().all(|x| BuildTool::gltf_asset(world, x.idx, x.face).is_some());
    // The placement fields' rule: the object's rights (`selected`), not the
    // material's, and a material still loading has no value to show yet.
    // Deliberately stricter than LLPanelFace, which enables it on a
    // modifiable object with any PBR face: every face must have PBR.
    let loaded = sel.iter().all(|x| face_server_pbr_transforms(world, env, x).is_some());
    let editable = has_all && loaded;
    let channels = pbr_placement_channels(tool.ui.pbr_channel);
    // getSelectedGLTFMaterialMaxRepeats reads the base color under "All".
    let shown_channel = channels.start;
    let scales: Vec<glam::Vec3> = sel
        .iter()
        .map(|x| world.objects.get(x.idx).map_or(glam::Vec3::ONE, |o| o.scale))
        .collect();
    let face_transforms: Vec<[TextureTransform; 4]> = sel.iter().map(|x| face_pbr_transforms(world, env, x)).collect();
    let rounded = |r: f32| (r * 10.0).round() / 10.0;
    // Mixed when a face differs (getSelectedTEValue over the faces).
    let (rpm, rpm_mixed) = same(
        sel.iter()
            .zip(&scales)
            .zip(&face_transforms)
            .map(|((x, size), t)| rounded(gltf_max_repeats(&t[shown_channel], *size, x.face))),
    );
    // A face that cannot be edited shows 1 (repeats_spin_ctrl->setValue(editable ? repeats : 1.0f)).
    let mut r = rpm.filter(|_| editable).unwrap_or(1.0);
    let rpm_mixed = rpm_mixed && editable;
    ui.horizontal(|ui| {
        let width = (ui.available_width() - 69.0).max(90.0);
        row(ui, p, aurora_i18n::tr!("build-ui-texture-repeats-meter"), width, |ui| {
            ui.add_enabled_ui(editable && !planar, |ui| {
                if spin(ui, &mut r, 0.1, -100.0..=100.0, 1, W, rpm_mixed).commit {
                    // updateGLTFTextureTransformWithScale: the picked channel,
                    // or all four under "All"; the offset and rotation stay.
                    // Like LLPanelFace, the override's scale is written as it
                    // is: a scale of exactly 1 1 is "no override" to
                    // applyOverride, so the material's own scale shows then.
                    tool.edit_gltf_faces(world, sel, |k, o| {
                        let scale = gltf_repeats_scale(r, scales[k], sel[k].face);
                        for channel in channels.clone() {
                            o.transforms[channel].scale = scale;
                        }
                    });
                }
            });
        });
    });
}

/// The Blinn-Phong repeats: the texture entry's (selectionTexScaleAutofit).
fn legacy_repeats_meter(ui: &mut egui::Ui, p: &Palette, tool: &mut BuildTool, world: &mut World, sel: &[Sel]) {
    let planar = sel.iter().all(|x| x.te.media_flags & TEM_TEX_GEN_MASK == TEX_GEN_PLANAR);
    ui.horizontal(|ui| {
        // repeats per meter: max(scale_s / object s size, scale_t / object t size)
        let rpm_of = |x: &Sel| -> f32 {
            let sc = world.objects.get(x.idx).map(|o| o.scale).unwrap_or(glam::Vec3::ONE);
            let (sa, ta) = te_st_axes(x.face);
            (x.te.scale_s / sc[sa].max(0.001)).max(x.te.scale_t / sc[ta].max(0.001))
        };
        let (rpm, rpm_mixed) = same(sel.iter().map(|x| (rpm_of(x) * 10.0).round() / 10.0));
        let mut r = rpm.unwrap_or(1.0);
        let width = (ui.available_width() - 69.0).max(90.0);
        row(ui, p, aurora_i18n::tr!("build-ui-texture-repeats-meter"), width, |ui| {
            ui.add_enabled_ui(!planar, |ui| {
                if spin(ui, &mut r, 0.1, -100.0..=100.0, 1, W, rpm_mixed).commit {
                    // selectionTexScaleAutofit
                    let scales: Vec<(usize, glam::Vec3)> = sel
                        .iter()
                        .filter_map(|x| world.objects.get(x.idx).map(|o| (x.idx, o.scale)))
                        .collect();
                    tool.edit_faces(world, |f, idx, face| {
                        if let Some((_, sc)) = scales.iter().find(|(i, _)| *i == idx) {
                            let (sa, ta) = te_st_axes(face);
                            f.scale_s = sc[sa] * r;
                            f.scale_t = sc[ta] * r;
                        }
                    });
                }
            });
        });
    });
}

fn face_options(
    ui: &mut egui::Ui,
    p: &Palette,
    tool: &mut BuildTool,
    world: &mut World,
    s: &mut BuildSettings,
    env: &mut Env,
    sel: &[Sel],
) {
    const LEFT: f32 = 186.0;
    let cell = egui::vec2(LEFT, ui.spacing().interact_size.y);
    let left = egui::Layout::left_to_right(egui::Align::Center);
    ui.add_space(6.0);
    ui.spacing_mut().item_spacing.y = 3.0;
    // Repeats per metre | Occlude water
    ui.horizontal(|ui| {
        ui.allocate_ui_with_layout(cell, left, |ui| {
            ui.set_min_width(LEFT);
            repeats_meter(ui, p, tool, world, env, sel);
        });
        let legacy0 = tool.face_legacy(env, world, sel[0].idx, sel[0].face, &sel[0].te);
        let water = sel.iter().all(|x| is_hide_water(&x.te, legacy0.as_ref()));
        let enabled = !any_pbr(world, sel);
        if let Some(v) = check(ui, p, water, false, aurora_i18n::tr!("build-ui-texture-occlude-water"), enabled) {
            if v {
                tool.ui.confirm = Some(Confirm::HideWater);
            } else {
                tool.edit_faces(world, |f, _, _| f.texture = DEFAULT_TEXTURE);
            }
        }
    });
    // Synchronize materials | Mapping
    ui.horizontal(|ui| {
        ui.allocate_ui_with_layout(cell, left, |ui| {
            ui.set_min_width(LEFT);
            if let Some(v) = check(
                ui,
                p,
                s.sync_materials,
                false,
                aurora_i18n::tr!("build-ui-texture-synchronize-materials"),
                true,
            ) {
                s.sync_materials = v;
            }
        });
        let mapping = [
            (aurora_i18n::tr!("common-default"), 0u8),
            (aurora_i18n::tr!("build-ui-texture-planar"), TEX_GEN_PLANAR),
        ];
        let (m, m_mixed) = same(sel.iter().map(|x| x.te.media_flags & TEM_TEX_GEN_MASK));
        let width = (ui.available_width() - 8.0).clamp(60.0, 110.0);
        if let Some(v) = combo(ui, "texgen", if m_mixed { None } else { m }, &mapping, width, true) {
            tool.edit_faces(world, |f, _, _| f.media_flags = (f.media_flags & !TEM_TEX_GEN_MASK) | v);
        }
    });
    // Align planar faces | Align
    let align_enabled = update_planar_align(tool, sel);
    ui.horizontal(|ui| {
        ui.allocate_ui_with_layout(cell, left, |ui| {
            ui.set_min_width(LEFT);
            let mut align = tool.ui.planar_align;
            if ui
                .add_enabled_ui(align_enabled, |ui| {
                    let label = RichText::new(aurora_i18n::tr!("build-ui-texture-align-planar-faces")).size(12.0);
                    crate::ui::widgets::checkbox(ui, p, &mut align, label)
                })
                .inner
                .changed()
            {
                set_planar_align(tool, world, env, sel, align);
            }
        });
        if ui
            .add_enabled(
                align_button_enabled(align_enabled, sel),
                egui::Button::new(RichText::new(aurora_i18n::tr!("common-align")).size(12.0)),
            )
            .on_hover_text(aurora_i18n::tr!("build-ui-texture-align-current-layer"))
            .clicked()
        {
            tool.align_planar_faces(world, env, sel, AlignLayer::of_tab(tool));
        }
    });
}

/// The Blinn-Phong alignment controls require planar faces. Clear the
/// check box when the user switches to PBR or selects a non-planar face
/// (FSPanelFace::updateUI).
pub(super) fn update_planar_align(tool: &mut BuildTool, sel: &[Sel]) -> bool {
    let enabled = tool.ui.tex_tab != 1 && sel.iter().all(|x| x.te.planar());
    if !enabled {
        tool.ui.planar_align = false;
    }
    enabled
}

/// The check box changed: turned on, it aligns the faces at once
/// (FSPanelFace::onCommitPlanarAlign).
pub(super) fn set_planar_align(tool: &mut BuildTool, world: &mut World, env: &Env, sel: &[Sel], on: bool) {
    if on && tool.edit_must_wait(env.scene, world, sel) {
        return;
    }
    tool.ui.planar_align = on;
    if on {
        tool.align_planar_faces(world, env, sel, AlignLayer::All);
    }
}

/// The Align button: planar faces, at least two of them. The Legacy
/// Viewer asks for two objects (FSPanelFace::updateUI); faces of one prim
/// line up too here, as the check box already does there.
pub(super) fn align_button_enabled(align_enabled: bool, sel: &[Sel]) -> bool {
    align_enabled && sel.len() > 1
}

/// Whether "Copy" may run (FSPanelFace::updateCopyTexButton): the faces of
/// one object, whose material, if any, may be copied
/// (`texture_copy::material_copy_allowed`).
pub(super) fn copy_allowed(tool: &BuildTool, world: &World, sel: &[Sel]) -> bool {
    let Some(first) = sel.first() else { return false };
    let faces: Vec<u8> = sel.iter().map(|x| x.face).collect();
    sel.iter().all(|x| x.idx == first.idx) && texture_copy::material_copy_allowed(tool, world, first.idx, &faces)
}

/// "Copy" (FSPanelFace::onCopyTexture, LLPanelFace::onCopyTexture): each
/// id with what a paste may count on, and the normal and specular maps the
/// agent may not copy left out, for the target to keep its own.
pub(super) fn copy_faces(tool: &mut BuildTool, env: &Env, world: &World, sel: &[Sel]) -> Vec<FaceClip> {
    let (inv, agent) = (&world.inventory, world.agent_id);
    let Some(source) = sel.first().map(|x| x.idx) else {
        return Vec::new();
    };
    let creator = texture_copy::creator_owned(tool, world, source);
    let avail = |tool: &BuildTool, asset: Uuid| {
        texture_copy::availability(inv, agent, asset, creator, texture_copy::held(tool, world, source, asset))
    };
    sel.iter()
        .map(|x| {
            let mut legacy = tool.face_legacy(env, world, x.idx, x.face, &x.te);
            let (mut normal_kept, mut specular_kept) = (false, false);
            if let Some(m) = legacy.as_mut() {
                if !texture_copy::can_copy(inv, agent, m.normal_map) {
                    m.normal_map = Uuid::nil();
                    normal_kept = true;
                }
                if !texture_copy::can_copy(inv, agent, m.specular_map) {
                    m.specular_map = Uuid::nil();
                    specular_kept = true;
                }
            }
            let gltf = BuildTool::gltf_asset(world, x.idx, x.face).map(|a| (a, BuildTool::gltf_override(world, x.idx, x.face)));
            let (material, maps) = match &gltf {
                Some((asset, over)) => (avail(tool, *asset), over.textures.map(|t| avail(tool, t))),
                None => Default::default(),
            };
            FaceClip {
                face: x.te,
                legacy,
                gltf,
                image: avail(tool, x.te.texture),
                material,
                maps,
                normal_kept,
                specular_kept,
                media: if x.te.media_flags & MF_HAS_MEDIA == 0 {
                    Some(None)
                } else {
                    // (not known, or older than the object's: asked for,
                    // and Paste says to copy again)
                    tool.ask_media(world, env, x.idx);
                    tool.media_known(env.media, world, x.idx)
                        .then(|| tool.face_media(env.media, world, x.idx, x.face))
                },
            }
        })
        .collect()
}

/// "Copy". While the Blinn-Phong material of a face is loading, what was
/// copied before stays: Paste would remove the target's material.
pub(super) fn copy_to_clipboard(tool: &mut BuildTool, env: &Env, world: &World, sel: &[Sel]) {
    if tool.edit_must_wait(env.scene, world, sel) {
        return;
    }
    tool.ui.face_clipboard = Some(copy_faces(tool, env, world, sel));
}

/// "Paste" (FSPanelFace::onPasteFaces): the copied faces in order onto
/// the selected ones; a single copied face goes on all of them. The ids
/// follow LLPanelFace::onPasteTexture: a limited one needs its inventory
/// item (else nothing is pasted), which goes into the target's contents
/// when it cannot be transferred; a material whose override maps are not
/// all free stays off the face, the target keeps its own.
pub(super) fn paste_faces(tool: &mut BuildTool, world: &mut World, env: &mut Env, sel: &[Sel]) {
    use crate::world::notice_topics::Topic;
    let Some(clip) = tool.ui.face_clipboard.clone() else { return };
    if clip.is_empty() {
        return;
    }
    let pick = |i: usize| if clip.len() == 1 { &clip[0] } else { &clip[i.min(clip.len() - 1)] };
    let ids = |c: &FaceClip| {
        let material = c.gltf.is_some().then(|| std::iter::once(c.material).chain(c.maps));
        std::iter::once(c.image).chain(material.into_iter().flatten()).collect::<Vec<_>>()
    };
    if clip.iter().any(|c| ids(c).iter().any(|a| !a.usable(&world.inventory))) {
        world.system_notice(aurora_i18n::tr!("build-ui-texture-paste-not-in-inventory"), Topic::Items);
        return;
    }
    // a map the source may not give stays the target's: it has to be known
    let keeps: Vec<Sel> = sel
        .iter()
        .enumerate()
        .filter(|(i, _)| {
            let c = pick(*i);
            c.legacy.is_some() && (c.normal_kept || c.specular_kept)
        })
        .map(|(_, s)| *s)
        .collect();
    if tool.edit_must_wait(env.scene, world, &keeps) {
        return;
    }
    // handleDropMaterialProtections asks for a target's contents first
    let waiting = {
        let (inv, agent) = (&world.inventory, world.agent_id);
        let moves = |a: &texture_copy::Availability| {
            !a.full
                && a.item
                    .and_then(|id| inv.items.get(&id))
                    .is_some_and(|it| texture_copy::requires_contents(inv, it, agent))
        };
        let mut waiting = false;
        for (i, x) in sel.iter().enumerate() {
            let c = pick(i);
            if (moves(&c.image) || c.gltf.is_some() && moves(&c.material)) && !tool.contents_ready(world, x.idx) {
                waiting = true;
            }
        }
        waiting
    };
    if waiting {
        world.system_notice(aurora_i18n::tr!("build-ui-texture-paste-wait-contents"), Topic::Items);
        return;
    }
    // the media too, before anything changes: `set_media` sends nothing while
    // those of one of the objects are not known
    let gives_media = |i: usize, x: &Sel| {
        let media = pick(i).media.as_ref();
        media.is_some_and(|media| media.is_some() || x.te.media_flags & MF_HAS_MEDIA != 0)
    };
    let unknown: std::collections::BTreeSet<usize> = sel
        .iter()
        .enumerate()
        .filter(|(i, x)| gives_media(*i, x) && !tool.media_known(env.media, world, x.idx))
        .map(|(_, x)| x.idx)
        .collect();
    if !unknown.is_empty() {
        for idx in unknown {
            tool.ask_media(world, env, idx);
        }
        tool.status = aurora_i18n::tr!("build-ui-texture-media-not-loaded").into();
        return;
    }
    if clip.iter().any(|c| ids(c).iter().any(|a| !a.full)) {
        world.system_notice(aurora_i18n::tr!("build-ui-texture-paste-limited"), Topic::Items);
    }
    // The paste is the latest choice, as a drop is: a picker left open could
    // put back the picture before it, or have its alpha mode follow again.
    tool.dismiss_texture_picker();
    let through = |tool: &mut BuildTool, world: &World, idx: usize, a: texture_copy::Availability| {
        a.item
            .is_none_or(|id| tool.retain_for_paste(world, idx, id) == texture_copy::Retain::Done)
    };
    let mut image_ok = Vec::with_capacity(sel.len());
    let mut gltf_ok = Vec::with_capacity(sel.len());
    let mut refusal = None;
    for (i, x) in sel.iter().enumerate() {
        let c = pick(i);
        // a worn prim asks what a drop asks, before anything moves
        let mut refused = |a: &texture_copy::Availability| {
            let it = crate::build::contents_drop::worn_paste_refused(world, x.idx, a.item);
            if let Some(it) = it {
                refusal.get_or_insert(crate::build::contents_drop::worn_refusal_text(it, world.agent_id));
            }
            it.is_some()
        };
        let image_refused = refused(&c.image);
        let material_refused = c.gltf.is_some() && refused(&c.material);
        image_ok.push(!image_refused && through(tool, world, x.idx, c.image));
        gltf_ok.push(c.gltf.is_none() || (!material_refused && c.maps.iter().all(|m| m.full) && through(tool, world, x.idx, c.material)));
    }
    if let Some(text) = refusal {
        world.system_notice(text, Topic::Items);
    }
    let order: Vec<(usize, u8)> = sel.iter().map(|x| (x.idx, x.face)).collect();
    tool.edit_faces(world, |f, idx, face| {
        let i = order.iter().position(|o| *o == (idx, face)).unwrap_or(0);
        let c = pick(i).face;
        // the material id is the simulator's: the legacy material is put below
        let (mat, texture) = (f.material_id, f.texture);
        // (the media goes with its settings, below)
        let media = f.media_flags & MF_HAS_MEDIA;
        *f = c;
        f.media_flags = c.media_flags & !MF_HAS_MEDIA | media;
        f.material_id = mat;
        if !image_ok.get(i).copied().unwrap_or(false) {
            f.texture = texture;
        }
    });
    let mut puts = Vec::new();
    let mut gltf = Vec::new();
    for (i, x) in sel.iter().enumerate() {
        let c = pick(i);
        let mut legacy = c.legacy.clone();
        if let Some(m) = legacy.as_mut()
            && (c.normal_kept || c.specular_kept)
        {
            let own = tool.face_legacy(env, world, x.idx, x.face, &x.te);
            let own = own.as_ref();
            if c.normal_kept {
                m.normal_map = own.map_or(Uuid::nil(), |o| o.normal_map);
            }
            if c.specular_kept {
                m.specular_map = own.map_or(Uuid::nil(), |o| o.specular_map);
            }
        }
        puts.push((x.idx, x.face, legacy));
        if gltf_ok[i] {
            gltf.push(GltfUpdate {
                object: x.idx,
                face: x.face,
                asset: Some(c.gltf.as_ref().map(|g| g.0).unwrap_or_default()),
                over: c.gltf.as_ref().map(|g| g.1.clone()),
            });
        }
    }
    // (the alpha mode pasted is the one wanted)
    tool.forget_new_pictures(world, sel);
    tool.legacy_put(world, puts);
    if !gltf.is_empty() {
        tool.gltf_update(world, gltf);
    }
    // (FSPanelFace::onPasteTexture: syncMediaData, then sendMediaDataUpdate)
    let media = sel.iter().enumerate().filter_map(|(i, x)| {
        let media = pick(i).media.clone()?;
        (media.is_some() || x.te.media_flags & MF_HAS_MEDIA != 0).then_some((x.idx, x.face, media))
    });
    tool.set_media(world, env, media.collect());
    if (0..sel.len()).any(|i| pick(i).media.is_none()) {
        // copied before its media were known: the faces keep their own, and
        // the copy never learns them
        tool.status = aurora_i18n::tr!("build-ui-texture-media-copy-again").into();
    }
}

// --------------------------------------------------------------- media

fn media(ui: &mut egui::Ui, p: &Palette, tool: &mut BuildTool, world: &mut World, env: &mut Env, sel: &[Sel]) {
    // ask for the media data of the selected objects
    for idx in sel.iter().map(|x| x.idx).collect::<std::collections::BTreeSet<_>>() {
        tool.ask_media(world, env, idx);
    }
    let entries: Vec<Option<MediaEntry>> = sel.iter().map(|x| tool.face_media(env.media, world, x.idx, x.face)).collect();
    let (url, mixed) = same(entries.iter().map(|e| e.as_ref().map(|e| e.home_url.as_str())));
    let text = if mixed {
        aurora_i18n::tr!("build-ui-texture-multiple-media").to_owned()
    } else {
        url.flatten().unwrap_or("").to_owned()
    };
    egui::Frame::new()
        .fill(p.field)
        .corner_radius(ui.visuals().window_corner_radius)
        .inner_margin(6)
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.label(
                RichText::new(if text.is_empty() {
                    aurora_i18n::tr!("build-ui-texture-the-selected-media-url-if-any-goes-here")
                } else {
                    &text
                })
                .size(12.0)
                .color(if text.is_empty() { p.muted_dim } else { p.ink }),
            );
        });
    let has_media = entries.iter().any(|e| e.is_some());
    ui.horizontal(|ui| {
        if ui
            .button(RichText::new(aurora_i18n::tr!("build-ui-texture-choose-2")).size(12.0))
            .clicked()
        {
            // (filled from the selected faces as it opens)
            tool.ui.media_settings = Some(super::MediaSettingsState::default());
        }
        if ui
            .add_enabled(
                has_media,
                egui::Button::new(RichText::new(aurora_i18n::tr!("common-delete")).size(12.0)),
            )
            .clicked()
        {
            tool.ui.confirm = Some(Confirm::DeleteMedia);
        }
        if ui
            .add_enabled(
                has_media,
                egui::Button::new(RichText::new(aurora_i18n::tr!("common-align")).size(12.0)),
            )
            .on_hover_text(aurora_i18n::tr!("build-ui-texture-fit-media-texture-to-face"))
            .clicked()
        {
            media_autofix(tool, world, env, sel);
        }
    });
}

/// "Align" of the Media tab (FSPanelFace::onClickAutoFix): scale the
/// face's texture to the media inside its power-of-two texture.
fn media_autofix(tool: &mut BuildTool, world: &mut World, env: &mut Env, sel: &[Sel]) {
    let sizes: Vec<((usize, u8), (f32, f32))> = sel
        .iter()
        .filter_map(|x| {
            let id = world.objects.get(x.idx)?.full_id;
            let m = env.media.find(&crate::media::MediaKey::Prim { object: id, face: x.face })?;
            let ((mw, mh), (tw, th)) = m.sizes()?;
            (tw > 0 && th > 0).then(|| ((x.idx, x.face), (mw as f32 / tw as f32, mh as f32 / th as f32)))
        })
        .collect();
    tool.edit_faces(world, |f, idx, face| {
        if let Some((_, (ss, st))) = sizes.iter().find(|(k, _)| *k == (idx, face)) {
            f.scale_s = *ss;
            f.scale_t = *st;
            f.offset_s = -(1.0 - ss) / 2.0;
            f.offset_t = -(1.0 - st) / 2.0;
        }
    });
}

impl BuildTool {
    /// The media of one face, when known; none once the face lost its flag
    /// (deleted by a script or another resident).
    pub(super) fn face_media(&self, media: &crate::media::MediaManager, world: &World, idx: usize, face: u8) -> Option<MediaEntry> {
        let o = world.objects.get(idx)?;
        if o.te.as_ref()?.face(face as usize).media_flags & MF_HAS_MEDIA == 0 {
            return None;
        }
        self.object_media(media, &o.full_id)?.faces.get(face as usize)?.clone()
    }

    /// Whether the media of an object's faces are known, at the version the
    /// object announces (its media URL): an older answer may miss what a
    /// script or another resident changed since. An object without media has
    /// nothing to know, unless the media manager still holds some: it is
    /// checking whether they are gone (`flags_lost_since`).
    pub(super) fn media_known(&self, media: &crate::media::MediaManager, world: &World, idx: usize) -> bool {
        let Some(o) = world.objects.get(idx) else { return true };
        let has_media =
            o.te.as_ref()
                .is_some_and(|te| te.faces.iter().any(|f| f.media_flags & MF_HAS_MEDIA != 0));
        if !has_media {
            return media
                .object_media(&o.full_id)
                .is_none_or(|data| data.faces.iter().all(Option::is_none));
        }
        self.object_media(media, &o.full_id)
            .is_some_and(|data| data.version >= crate::media::entry::media_version(&o.media_url).unwrap_or(0))
    }

    /// Ask for the media of an object when they are not known: at once
    /// without any, and after `MEDIA_ASK_AGAIN` when they are out of date
    /// (the media manager reads each new version itself) or when the answer
    /// did not come.
    pub(super) fn ask_media(&mut self, world: &World, env: &Env, idx: usize) {
        const MEDIA_ASK_AGAIN: std::time::Duration = std::time::Duration::from_secs(10);
        let Some(id) = world.objects.get(idx).map(|o| o.full_id) else {
            return;
        };
        if self.media_known(env.media, world, idx) {
            self.ui.media_asked.remove(&id);
            return;
        }
        let now = std::time::Instant::now();
        let ask = match self.ui.media_asked.get(&id) {
            Some(at) if now.duration_since(*at) < MEDIA_ASK_AGAIN => return,
            Some(_) => true,
            None => self.object_media(env.media, &id).is_none(),
        };
        self.ui.media_asked.insert(id, now);
        if ask && !env.demo {
            self.media_get(world, idx);
        }
    }

    /// Give media to faces, or take it away (LLSelectMgr::selectionSetMedia):
    /// the media flag of each face, ObjectImage, then the ObjectMedia UPDATE
    /// of each object with every face's entry. The UPDATE replaces them all,
    /// so nothing is sent while those of one of the objects are not known:
    /// its other faces would lose theirs. Returns whether it was sent.
    pub(super) fn set_media(&mut self, world: &mut World, env: &mut Env, faces: Vec<(usize, u8, Option<MediaEntry>)>) -> bool {
        let mut by_object: std::collections::BTreeMap<usize, Vec<(u8, Option<MediaEntry>)>> = Default::default();
        for (idx, face, entry) in faces {
            by_object.entry(idx).or_default().push((face, entry));
        }
        let unknown: Vec<usize> = by_object
            .keys()
            .copied()
            .filter(|idx| !self.media_known(env.media, world, *idx))
            .collect();
        if !unknown.is_empty() {
            for idx in unknown {
                self.ask_media(world, env, idx);
            }
            self.status = aurora_i18n::tr!("build-ui-texture-media-not-loaded").into();
            return false;
        }
        self.edit_faces(world, |f, idx, face| {
            let of = by_object.get(&idx).and_then(|faces| faces.iter().find(|(own, _)| *own == face));
            if let Some((_, entry)) = of {
                f.media_flags = if entry.is_some() {
                    f.media_flags | MF_HAS_MEDIA
                } else {
                    f.media_flags & !MF_HAS_MEDIA
                };
            }
        });
        for (idx, faces) in by_object {
            let Some(o) = world.objects.get(idx) else { continue };
            let id = o.full_id;
            let announced = crate::media::entry::media_version(&o.media_url).unwrap_or(0);
            let te = o.te.clone();
            let mut data = self.object_media(env.media, &id).cloned().unwrap_or_default();
            // (never fewer: a mesh not loaded in full counts less faces)
            let n = self.num_faces(world, idx).max(data.faces.len());
            data.faces.resize(n, None);
            // media the other faces lost since does not come back
            for (face, slot) in data.faces.iter_mut().enumerate() {
                if te.as_ref().is_none_or(|te| te.face(face).media_flags & MF_HAS_MEDIA == 0) {
                    *slot = None;
                }
            }
            for (face, entry) in faces {
                if let Some(slot) = data.faces.get_mut(face as usize) {
                    *slot = entry;
                }
            }
            data.version = data.version.max(announced).saturating_add(1);
            self.media_update(world, idx, &data);
            self.ui.media_data.insert(id, data.clone());
            env.media.set_object_media(id, data, env.demo);
        }
        true
    }

    /// Delete of the Media tab: the selected faces without media.
    pub(super) fn delete_media(&mut self, world: &mut World, env: &mut Env) {
        let faces = selected(self, world).iter().map(|x| (x.idx, x.face, None)).collect();
        self.set_media(world, env, faces);
    }

    /// "Align planar faces": the selected planar-mapped faces continue the
    /// texture of the reference face, the last one picked
    /// (LLObjectSelection::getSelectedTEValue: the primary object's last
    /// selected face), so that their edges meet (`build::planar_align`).
    /// `AlignLayer::All` is the check box (FSPanelFaceSetAlignedTEFunctor:
    /// the diffuse transform, given to the faces' normal and specular maps
    /// too), the other layers the Align button on that map's tab
    /// (FSPanelFaceSetAlignedConcreteTEFunctor, indra/newview/fspanelface.cpp).
    /// Faces whose geometry is not loaded yet, or that are not planar, stay
    /// as they are, like calcAlignedPlanarTE's `false`.
    pub(super) fn align_planar_faces(&mut self, world: &mut World, env: &Env, sel: &[Sel], layer: AlignLayer) {
        if layer != AlignLayer::Diffuse && self.edit_must_wait(env.scene, world, sel) {
            return;
        }
        let Some(r) = self.align_reference(world, sel) else { return };
        let now = std::time::Instant::now();
        let faces: Vec<Option<PlanarFace>> = sel
            .iter()
            .map(|x| {
                let te = world.objects.get(x.idx)?.te.as_ref()?;
                te.face(x.face as usize)
                    .planar()
                    .then(|| planar_face(env, world, x.idx, x.face, now))?
            })
            .collect();
        let Some(reference) = faces[r] else { return };
        // the faces read now: a spinner edit of this frame is in the world
        // already, not in `sel`
        let current: Vec<Sel> = sel
            .iter()
            .map(|x| {
                let te = world
                    .objects
                    .get(x.idx)
                    .and_then(|o| o.te.as_ref())
                    .map(|te| *te.face(x.face as usize));
                Sel {
                    te: te.unwrap_or(x.te),
                    ..*x
                }
            })
            .collect();
        let legacy: Vec<Option<LegacyMaterial>> = current.iter().map(|x| self.face_legacy(env, world, x.idx, x.face, &x.te)).collect();
        let map_xform = |st: [f32; 4], rotation: f32| Xform {
            scale: glam::Vec2::new(st[0], st[1]),
            offset: glam::Vec2::new(st[2], st[3]),
            rotation,
        };
        let reference_xform = match layer {
            AlignLayer::All | AlignLayer::Diffuse => Some(te_xform(&current[r].te)),
            // calcAlignedPlanarTE: a reference without that map aligns nothing
            AlignLayer::Normal => legacy[r]
                .as_ref()
                .filter(|m| !m.normal_map.is_nil())
                .map(|m| map_xform(m.normal_st, m.normal_rot)),
            AlignLayer::Specular => legacy[r]
                .as_ref()
                .filter(|m| !m.specular_map.is_nil())
                .map(|m| map_xform(m.specular_st, m.specular_rot)),
        };
        let Some(reference_xform) = reference_xform else { return };
        let mut results: Vec<Option<Xform>> = faces
            .iter()
            .enumerate()
            .map(|(k, f)| (k != r).then(|| aligned(&reference, &reference_xform, f.as_ref()?)).flatten())
            .collect();

        if matches!(layer, AlignLayer::All | AlignLayer::Diffuse) {
            let by_face: std::collections::HashMap<(usize, u8), Xform> = sel
                .iter()
                .zip(&results)
                .filter_map(|(x, a)| Some(((x.idx, x.face), (*a)?)))
                .collect();
            self.edit_faces(world, |f, idx, face| {
                if let Some(a) = by_face.get(&(idx, face)) {
                    [f.scale_s, f.scale_t] = a.scale.to_array();
                    [f.offset_s, f.offset_t] = a.offset.to_array();
                    f.rotation = a.rotation;
                }
            });
        }
        // the maps of the faces that have a legacy material: a face without
        // one keeps none, rather than getting a material for its UVs only
        let (normal, specular) = match layer {
            AlignLayer::All => {
                // FSPanelFaceSetTEFunctor also synchronizes the reference
                // material to its own diffuse transform when the box is on.
                results[r] = Some(reference_xform);
                (true, true)
            }
            AlignLayer::Diffuse => return,
            AlignLayer::Normal => (true, false),
            AlignLayer::Specular => (false, true),
        };
        let (targets, xforms): (Vec<Sel>, Vec<Xform>) = current
            .iter()
            .zip(&results)
            .zip(&legacy)
            .filter_map(|((x, a), m)| Some((*x, a.filter(|_| m.is_some())?)))
            .unzip();
        if targets.is_empty() {
            return;
        }
        self.edit_legacy_faces(env, world, &targets, |k, m| {
            let a = xforms[k];
            let st = [a.scale.x, a.scale.y, a.offset.x, a.offset.y];
            if normal {
                (m.normal_st, m.normal_rot) = (st, a.rotation);
            }
            if specular {
                (m.specular_st, m.specular_rot) = (st, a.rotation);
            }
        });
    }

    /// LLObjectSelection::getSelectedTEValue: the primary prim and its own
    /// most recently selected face. A whole-object selection uses its first TE.
    fn align_reference(&self, world: &World, sel: &[Sel]) -> Option<usize> {
        let picked = self.selection.first().and_then(|primary| {
            let idx = world.objects.index_of(primary)?;
            let face = *self.faces.get(primary)?.last()?;
            sel.iter().position(|x| x.idx == idx && x.face == face)
        });
        picked.or_else(|| (!sel.is_empty()).then_some(0))
    }
}

/// What "Align planar faces" lines up.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum AlignLayer {
    /// The check box: the diffuse transform, for every map.
    All,
    Diffuse,
    Normal,
    Specular,
}

impl AlignLayer {
    /// The Align button's layer: the map of the open Blinn-Phong tab
    /// (FSPanelFace::getTextureChannelToEdit), the diffuse elsewhere.
    pub(super) fn of_tab(tool: &BuildTool) -> Self {
        match (tool.ui.tex_tab, tool.ui.bp_channel) {
            (0, 1) => Self::Normal,
            (0, 2) => Self::Specular,
            _ => Self::Diffuse,
        }
    }
}

/// Where a selected face lies, from its drawn geometry.
fn planar_face(env: &Env, world: &World, idx: usize, face: u8, now: std::time::Instant) -> Option<PlanarFace> {
    let (model, geom) = env.scene.drawn_geometry(world, idx, now)?;
    project_face(model, &geom, face)
}

fn project_face(model: glam::Mat4, geom: &crate::scene::GpuGeom, face: u8) -> Option<PlanarFace> {
    let f = geom.pick_faces.get(face as usize)?.as_ref()?;
    let p = |i: u16| f.positions.get(i as usize).map(|p| glam::Vec3::from_array(*p));
    let triangles = f
        .indices
        .as_chunks::<3>()
        .0
        .iter()
        .filter_map(|t| Some([p(t[0])?, p(t[1])?, p(t[2])?]));
    PlanarFace::new(triangles, model)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn planar_checkbox_syncs_the_reference_maps_and_preserves_a_face_without_a_material() {
        let (mut world, mut scene, reference, neighbour) = crate::scene::picking::tests::scene_with_two_objects();
        let mut tool = BuildTool::default();
        let material = Uuid::from_u128(4522);
        scene.legacy_mats.insert(
            material,
            LegacyMaterial {
                normal_map: DEFAULT_NORMAL,
                specular_map: DEFAULT_SPECULAR,
                ..Default::default()
            },
        );
        for idx in [reference, neighbour] {
            let object = world.objects.get_mut(idx).unwrap();
            object.update_flags |= crate::ui::context::flags::OBJECT_MODIFY;
            let face = &mut std::sync::Arc::make_mut(object.te.get_or_insert_with(Default::default)).faces[0];
            face.media_flags = TEX_GEN_PLANAR;
            face.material_id = if idx == reference { material } else { Uuid::nil() };
            if idx == reference {
                face.scale_t = 3.0;
                face.offset_s = 0.25;
                face.rotation = 0.5;
            }
        }
        tool.face_click(&mut world, Some(neighbour), Some(0), false);
        tool.face_click(&mut world, Some(reference), Some(0), true);
        let selection = selected(&tool, &world);
        assert_eq!(selection.len(), 2);
        let env = Env {
            images: &Default::default(),
            media: &mut Default::default(),
            scene: &mut scene,
            zoom_fraction: 0.0,
            property_lines: &mut false,
            demo: false,
        };
        set_planar_align(&mut tool, &mut world, &env, &selection, true);
        let ref_object = world.objects.get(reference).unwrap();
        let te = ref_object.te.as_ref().unwrap().face(0);
        let maps = tool.face_legacy(&env, &world, reference, 0, te).unwrap();
        let expected = [te.scale_s, te.scale_t, te.offset_s, te.offset_t];
        assert_eq!((maps.normal_st, maps.normal_rot), (expected, te.rotation));
        assert_eq!((maps.specular_st, maps.specular_rot), (expected, te.rotation));
        let other_id = world.objects.get(neighbour).unwrap().full_id;
        assert!(!tool.ui.legacy_pending.contains_key(&(other_id, 0)));
    }

    #[test]
    fn planar_reference_follows_the_primary_prim_and_its_own_pick_order() {
        let (mut world, _, a, b) = crate::scene::picking::tests::scene_with_two_objects();
        let mut tool = BuildTool::default();
        for idx in [a, b] {
            world.objects.get_mut(idx).unwrap().update_flags |= crate::ui::context::flags::OBJECT_MODIFY;
        }
        tool.face_click(&mut world, Some(a), Some(1), false);
        tool.face_click(&mut world, Some(b), Some(3), true);
        tool.face_click(&mut world, Some(b), Some(2), true);
        // Picking another face of A leaves B primary. Face 3 is selected
        // on both, so looking up the global last_face would choose B:3.
        tool.face_click(&mut world, Some(a), Some(3), true);
        let faces = selected(&tool, &world);
        let r = tool.align_reference(&world, &faces).unwrap();
        assert_eq!((faces[r].idx, faces[r].face), (b, 2));
        let values: Vec<_> = (0..faces.len()).map(|i| [1.0, 1.0, i as f32 * 0.1, 0.0, 0.0]).collect();
        assert_ne!(values[0], values[r]);
        assert_eq!(bp_uv_fields(&values, Some((r, true))), (values[r], [false; 5]));
        assert_eq!(bp_uv_fields(&values, Some((r, false))), (values[r], [true; 5]));
        assert_eq!(bp_uv_fields(&values, None), (values[0], [false, false, true, false, false]));

        tool.faces.clear();
        let all_faces = selected(&tool, &world);
        let r = tool.align_reference(&world, &all_faces).unwrap();
        assert_eq!((all_faces[r].idx, all_faces[r].face), (b, 0));
    }

    #[test]
    fn planar_map_rotation_uses_the_active_tabs_values_and_keeps_adjacent_faces_aligned() {
        let (mut world, mut scene, a, b) = crate::scene::picking::tests::scene_with_two_objects();
        let material = Uuid::from_u128(4522);
        scene.legacy_mats.insert(
            material,
            LegacyMaterial {
                normal_map: DEFAULT_NORMAL,
                specular_map: DEFAULT_SPECULAR,
                ..Default::default()
            },
        );
        for idx in [a, b] {
            let o = world.objects.get_mut(idx).unwrap();
            o.update_flags |= crate::ui::context::flags::OBJECT_MODIFY;
            let te = &mut std::sync::Arc::make_mut(o.te.get_or_insert_with(Default::default)).faces[0];
            te.media_flags = TEX_GEN_PLANAR;
            te.material_id = material;
        }
        world.objects.get_mut(a).unwrap().position.y += 0.17;
        let mut tool = BuildTool::default();
        tool.face_click(&mut world, Some(a), Some(0), false);
        tool.face_click(&mut world, Some(b), Some(0), true);
        tool.ui.planar_align = true;
        let env = Env {
            images: &Default::default(),
            media: &mut Default::default(),
            scene: &mut scene,
            zoom_fraction: 0.0,
            property_lines: &mut false,
            demo: false,
        };
        let mut cache = Vec::new();
        for (channel, sync, angle) in [(1, false, 0.21), (2, false, -0.75), (1, true, 1.32)] {
            tool.ui.bp_channel = channel;
            let sel = selected(&tool, &world);
            let new = [2.0, 3.0, 0.32, -0.14, angle];
            assert!(commit_planar_uvs(&mut tool, &mut world, &env, &sel, new, sync, true));
            let changed = selected(&tool, &world);
            let r = tool.align_reference(&world, &changed).unwrap();
            let te = changed[r].te;
            assert_eq!(changed[r].idx, b);
            assert_eq!([te.scale_s, te.scale_t, te.offset_s, te.offset_t, te.rotation], new);
            assert!(planar_selection_aligned(&mut cache, &world, &env, &changed, r));
            assert_ne!(changed[1 - r].te.offset_s, te.offset_s);
            for x in &changed {
                let maps = tool.face_legacy(&env, &world, x.idx, x.face, &x.te).unwrap();
                let st = [x.te.scale_s, x.te.scale_t, x.te.offset_s, x.te.offset_t];
                assert_eq!((maps.normal_st, maps.normal_rot), (st, x.te.rotation));
                assert_eq!((maps.specular_st, maps.specular_rot), (st, x.te.rotation));
            }
        }
        let sel = selected(&tool, &world);
        let r = tool.align_reference(&world, &sel).unwrap();
        // Moving the prim invalidates the previously cached projection.
        world.objects.get_mut(a).unwrap().position.y += 0.19;
        assert!(!planar_selection_aligned(&mut cache, &world, &env, &sel, r));
        assert!(!commit_planar_uvs(&mut tool, &mut world, &env, &sel, [1.0; 5], false, false));
    }

    #[test]
    fn pbr_conversion_identity() {
        let t = convert_to_pbr([1.0, 1.0], [0.0, 0.0], 0.0);
        assert!((t.offset[0]).abs() < 1e-6 && (t.offset[1]).abs() < 1e-6);
        assert_eq!(t.scale, [1.0, 1.0]);
        let t = convert_to_pbr([2.0, 4.0], [0.0, 0.0], std::f32::consts::FRAC_PI_2);
        assert!((t.scale[0] - 4.0).abs() < 1e-5 && (t.scale[1] - 2.0).abs() < 1e-5);
    }

    #[test]
    fn st_axes() {
        assert_eq!(te_st_axes(0), (0, 1));
        assert_eq!(te_st_axes(2), (1, 2));
        assert_eq!(te_st_axes(7), (0, 1));
    }
}

#[cfg(test)]
mod local_alpha_tests {
    use super::*;
    use std::collections::HashMap;
    use std::sync::Arc;

    #[test]
    fn creator_local_alpha_uses_displayed_texture_and_none_is_sent_explicitly() {
        let avatars = Arc::new(crate::scene::avatar::AvatarLibrary::load());
        let mut world = World::new(avatars.clone());
        world.agent_id = crate::demo::DEMO_AGENT;
        for event in crate::demo::events().into_iter().chain(crate::demo::worn::events()) {
            world.apply(event);
        }
        let index = world.worn_attachment(&crate::demo::worn::item_id()).unwrap();
        let local = Uuid::from_u128(0xcfea);
        let object = world.objects.get_mut(index).unwrap();
        let id = object.full_id;
        Arc::make_mut(object.te.as_mut().unwrap()).faces[0].texture = aurora_prim::te::BLANK_TEXTURE;
        Arc::make_mut(object.te.as_mut().unwrap()).faces[0].material_id = Uuid::nil();
        object
            .render
            .local_appearance
            .insert(Some(0), crate::world::objects::LocalAppearance::Texture(local));
        let te = *object.te.as_ref().unwrap().face(0);
        let mut scene = crate::scene::Scene::new(std::env::temp_dir(), avatars);
        scene.textures.alpha_channel_by_slot.resize(1, false);
        scene
            .textures
            .register_local_image(local, 0, crate::scene::jobs::AlphaKind::Blend, true);
        let images = HashMap::new();
        let mut media = crate::media::MediaManager::default();
        let mut lines = false;
        let env = Env {
            images: &images,
            media: &mut media,
            scene: &mut scene,
            zoom_fraction: 0.0,
            property_lines: &mut lines,
            demo: true,
        };
        let selected = [Sel { idx: index, face: 0, te }];
        assert_eq!(default_legacy(&env, &te).diffuse_alpha_mode, alpha_mode::NONE);
        assert_eq!(
            default_legacy_for_face(&env, &world, &selected[0]).diffuse_alpha_mode,
            alpha_mode::BLEND
        );
        let mut tool = BuildTool::default();
        for mode in [alpha_mode::NONE, alpha_mode::MASK, alpha_mode::BLEND] {
            tool.edit_legacy(&env, &world, &selected, |m| m.diffuse_alpha_mode = mode);
            assert_eq!(tool.ui.legacy_pending[&(id, 0)].1.as_ref().unwrap().diffuse_alpha_mode, mode);
            let command = tool.out.last().unwrap();
            let aurora_net::NetCommand::Build(aurora_net::build::BuildCmd::Cap { body, .. }) = command else {
                panic!("material PUT")
            };
            let body = crate::scene::legacy_mat::unzip_llsd(body.get("Zipped").as_binary()).unwrap();
            let material = body.get("FullMaterialsPerFace").as_array()[0].get("Material");
            assert!(material.as_map().is_some(), "explicit alpha must not remove the material");
            assert_eq!(material.get("DiffuseAlphaMode").as_i32(), i32::from(mode));
        }
        assert_eq!(world.objects.get(index).unwrap().te.as_ref().unwrap().face(0).texture, te.texture);
    }
}

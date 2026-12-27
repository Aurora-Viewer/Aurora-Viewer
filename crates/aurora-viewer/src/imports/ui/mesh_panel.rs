// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   llphysicsextensionsos/llconvexdecompositionvhacd.cpp,
//   llphysicsextensionsos/llconvexdecompositionvhacd.h,
//   newview/llfloatermodelpreview.cpp, newview/llfloatermodelpreview.h,
//   newview/llmodelpreview.cpp, newview/llmodelpreview.h
//     Copyright (C) 2010-2025, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Native import inspector following the approved workshop layout.
//! Legacy Viewer options remain connected to the ordinary processing workers.
//! Reference: LLFloaterModelPreview / LLModelPreview (indra/newview,
//! llfloatermodelpreview.cpp and llmodelpreview.cpp, originally LGPL 2.1).

use super::*;

mod cards;
mod impact;
mod panels;
pub(super) use cards::{card as card_frame, card_hint_note, card_marked, level_triangles, show as cards};
use panels::{avatar_controls, journal_controls};

/// The preview's options. `views`: with the edges, the collision shape and
/// the skin weights, which the import window's view switch shows instead.
/// `own`: our own avatar wears it, which takes neither the guides nor the
/// import skeleton's options.
pub(super) fn preview_controls(ui: &mut egui::Ui, p: &Palette, entry: &mut Entry, views: bool, own: bool) {
    let Some(Source::Mesh(draft)) = &mut entry.source else { return };
    let old_preview = (
        draft.preview_lod,
        draft.preview_physics,
        draft.show_textures,
        draft.preview_weights,
        draft.show_joints,
        draft.show_overrides,
        draft.explode,
        draft.preview_bend,
    );
    if entry.local {
        let scene_supported = crate::imports::local::scene::supported(draft);
        entry.local_scene &= scene_supported;
        let mut model = (!entry.local_scene).then_some(entry.local_model);
        ui.label(aurora_i18n::tr!("import-local-mesh-instance"));
        egui::ComboBox::from_id_salt("local_mesh_instance")
            .width(ui.available_width() - 20.0)
            .selected_text(if entry.local_scene {
                aurora_i18n::tr!("import-local-mesh-scene")
            } else {
                draft
                    .scene
                    .instances
                    .get(entry.local_model)
                    .map(|instance| instance.name.as_str())
                    .unwrap_or(aurora_i18n::tr!("import-mesh"))
            })
            .show_choices(ui, |ui| {
                // (in the stage's own menu, over the opaque stage)
                crate::ui::menu::over_window(ui);
                if scene_supported {
                    list_selection(ui, &mut model, None, aurora_i18n::tr!("import-local-mesh-scene"));
                }
                for (index, instance) in draft.scene.instances.iter().enumerate() {
                    list_selection(ui, &mut model, Some(index), &instance.name);
                }
            });
        entry.local_scene = model.is_none();
        if let Some(model) = model {
            entry.local_model = model;
        }
        ui.add_enabled_ui(!entry.local_scene, |ui| {
            checkbox(ui, p, &mut entry.local_use_scale, aurora_i18n::tr!("import-local-mesh-scale"));
        });
    }
    if views {
        checkbox(ui, p, &mut entry.view.edges, aurora_i18n::tr!("import-edges"));
    }
    checkbox(ui, p, &mut draft.show_textures, aurora_i18n::tr!("import-textures"));
    if views {
        checkbox(ui, p, &mut draft.preview_physics, aurora_i18n::tr!("import-physics-preview"));
    }
    if !own {
        checkbox(ui, p, &mut entry.view.uv, aurora_i18n::tr!("import-uv-guide"));
    }
    let skinned = draft.inspector.avatar.valid() && draft.options.skin;
    ui.add_enabled_ui(skinned, |ui| {
        if views {
            checkbox(ui, p, &mut draft.preview_weights, aurora_i18n::tr!("import-preview-weights"));
        }
        if own {
            return;
        }
        checkbox(ui, p, &mut draft.show_joints, aurora_i18n::tr!("import-preview-rig"));
        checkbox(ui, p, &mut draft.show_overrides, aurora_i18n::tr!("import-preview-overrides"));
        ui.add(egui::Slider::new(&mut draft.preview_bend, 0.0..=90.0).text(aurora_i18n::tr!("import-preview-bend")));
    });
    if draft.preview_physics {
        ui.add(egui::Slider::new(&mut draft.explode, 0.0..=3.0).text(aurora_i18n::tr!("import-explode-hulls")));
    }
    if old_preview
        != (
            draft.preview_lod,
            draft.preview_physics,
            draft.show_textures,
            draft.preview_weights,
            draft.show_joints,
            draft.show_overrides,
            draft.explode,
            draft.preview_bend,
        )
    {
        entry.invalidate_preview();
    }
}

/// The view's colours for a mesh: the preview colours, and the physics
/// shape's fill and edges while it is shown.
pub(super) fn prepare_view(entry: &mut Entry, p: &Palette, prefs: &Preferences) {
    let Some(Source::Mesh(draft)) = &entry.source else { return };
    apply_preview_colors(&mut entry.view, p, prefs);
    entry.view.material = draft.preview_physics.then(|| aurora_render::preview::Material {
        color: linear_color(prefs.preview_physics_fill.unwrap_or_else(|| palette_color(p.teal))),
        alpha_mode: u32::from(prefs.preview_physics_fill.is_some_and(|color| color[3] < 1.0)),
        ..Default::default()
    });
    if draft.preview_physics {
        entry.view.edge_color = prefs.preview_physics_edges.unwrap_or_else(|| palette_color(p.ink));
    }
}

fn physics_resolution(ui: &mut egui::Ui, width: f32, resolution: &mut u32) {
    // LLConvexDecompositionVHACD's six quality presets
    // (indra/llphysicsextensionsos/llconvexdecompositionvhacd.cpp).
    let presets = [
        (200_000, aurora_i18n::tr!("import-physics-resolution-low")),
        (400_000, aurora_i18n::tr!("import-physics-resolution-normal")),
        (800_000, aurora_i18n::tr!("import-physics-resolution-high")),
        (1_200_000, aurora_i18n::tr!("import-physics-resolution-very-high")),
        (1_600_000, aurora_i18n::tr!("import-physics-resolution-ultra")),
        (2_000_000, aurora_i18n::tr!("import-physics-resolution-maximum")),
    ];
    // Preserve a pre-existing custom value until the user chooses a preset.
    let selected = presets
        .iter()
        .find_map(|(value, label)| (*value == *resolution).then_some(*label))
        .unwrap_or(aurora_i18n::tr!("import-physics-resolution-custom"));
    egui::ComboBox::from_id_salt("physics_resolution")
        .width((width - 8.0).min(120.0))
        .truncate()
        .selected_text(selected)
        .show_ui(ui, |ui| {
            for (value, label) in presets {
                selection(ui, resolution, value, label);
            }
        })
        .response
        .on_hover_text(aurora_i18n::tr!(
            "import-physics-resolution-help",
            voxels = aurora_i18n::number(f64::from(*resolution), 0)
        ));
}

fn source_path(ui: &mut egui::Ui, p: &Palette, path: Option<&std::path::Path>) {
    if let Some(path) = path {
        ui.add(egui::Label::new(path.file_name().unwrap_or_default().to_string_lossy()).truncate())
            .on_hover_text(path.to_string_lossy());
    } else {
        ui.label(RichText::new(aurora_i18n::tr!("import-no-source-file")).color(p.warn));
    }
}

// Topology glyphs requested for LOD density; labels remain in the preview and tooltips.

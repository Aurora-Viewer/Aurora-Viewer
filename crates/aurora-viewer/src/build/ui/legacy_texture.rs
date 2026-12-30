// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/fspanelface.cpp, newview/fspanelface.h
//     Copyright (C) 2010, Linden Research, Inc.
//     Copyright (C) 2024, Zi Ree@Second Life
//     originally LGPL 2.1 only
//   newview/skins/default/xui/en/panel_fs_tools_texture.xml
//     Copyright (C) Linden Research, Inc. and The Phoenix Firestorm Project, Inc.
//     originally the sources' LICENSE (LGPL 2.1)
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! FSPanelFace / panel_fs_tools_texture.xml: visible material tabs, maps
//! beside their parameters, channel tabs and three compact UV columns.
use super::*;
use crate::ui::widgets;
use egui::{Rect, vec2};

fn child(ui: &mut egui::Ui, canvas: Rect, x: f32, y: f32, w: f32, h: f32, id: &str) -> egui::Ui {
    super::super::legacy::pane(ui, Rect::from_min_size(canvas.min + vec2(x, y), vec2(w, h)), id)
}

pub(super) fn show(ui: &mut egui::Ui, p: &Palette, tool: &mut BuildTool, world: &mut World, s: &mut BuildSettings, env: &mut Env) {
    egui::Frame::new().inner_margin(egui::Margin::same(8)).show(ui, |ui| {
        let sel = selected(tool, world);
        show_material_loading(ui, tool, world, env, &sel);
        ui.horizontal(|ui| {
            let width = (ui.available_width() - 46.0).max(120.0);
            ui.allocate_ui_with_layout(vec2(width, 22.0), egui::Layout::top_down(egui::Align::Min), |ui| {
                // Keep mode values shared with Aurora while presenting PBR first.
                let mut tab = match tool.ui.tex_tab {
                    0 => 1,
                    1 => 0,
                    _ => 2,
                };
                let (clicked, rects) = widgets::compact_tabs_at(
                    ui,
                    p,
                    &mut tab,
                    &[
                        ("PBR", true),
                        (aurora_i18n::tr!("build-ui-texture-blinn-phong"), true),
                        (aurora_i18n::tr!("extra-media"), true),
                    ],
                );
                // inventory held over PBR or Blinn-Phong opens it (the texture
                // panel's open_tabs_on_drag_and_drop, panel_fs_tools_texture.xml)
                let mut held = false;
                for (index, rect) in rects.iter().enumerate().take(2) {
                    let id = egui::Id::unique("legacy-build-drag-open-texture").with(index);
                    if crate::ui::inventory::drag::navigation::tab_held_over(ui, *rect, id) {
                        tab = index;
                        held = true;
                    }
                }
                if clicked || held {
                    tool.ui.tex_tab = match tab {
                        0 => 1,
                        1 => 0,
                        _ => 2,
                    };
                }
            });
            copy_actions(ui, p, tool, world, env, &sel);
        });
        if sel.is_empty() {
            small(ui, p, aurora_i18n::tr!("build-ui-texture-no-editable-face-selected"));
            return;
        }
        match tool.ui.tex_tab {
            0 => bp_panel(ui, p, tool, world, s, env, &sel),
            1 => pbr(ui, p, tool, world, env, &sel),
            _ => media(ui, p, tool, world, env, &sel),
        }
        footer(ui, p, tool, world, s, &sel, env);
    });
}

fn copy_actions(ui: &mut egui::Ui, p: &Palette, tool: &mut BuildTool, world: &mut World, env: &mut Env, sel: &[Sel]) {
    if super::super::common::icon_button(
        ui,
        p,
        "copy-filled",
        aurora_i18n::tr!("build-ui-texture-copy-texture-settings-to-clipboard"),
        copy_allowed(tool, world, sel),
    ) {
        copy_to_clipboard(tool, env, world, sel);
    }
    if super::super::common::icon_button(
        ui,
        p,
        "clipboard-text-filled",
        aurora_i18n::tr!("build-ui-texture-paste-texture-settings-from-the-clipboard"),
        !sel.is_empty() && tool.ui.face_clipboard.is_some(),
    ) {
        paste_faces(tool, world, env, sel);
    }
}

#[allow(clippy::too_many_arguments)]
fn tint(
    ui: &mut egui::Ui,
    p: &Palette,
    tool: &mut BuildTool,
    world: &mut World,
    env: &mut Env,
    target: super::super::ColorTarget,
    rgb: [f32; 3],
    enabled: bool,
    caption: &str,
) {
    let response = super::super::common::color_swatch_sized(ui, p, rgb, "", vec2(30.0, 60.0), enabled);
    ui.add_sized(
        [ui.available_width(), 14.0],
        egui::Label::new(egui::RichText::new(caption).size(11.0).color(p.muted)).truncate(),
    )
    .on_hover_text(caption);
    tool.color_swatch_response(world, env, target, rgb, response);
}

fn compact_glow(ui: &mut egui::Ui, p: &Palette, tool: &mut BuildTool, world: &mut World, sel: &[Sel]) {
    let (value, mixed) = same(sel.iter().map(|x| x.te.glow));
    let mut value = value.unwrap_or(0.0);
    row(ui, p, aurora_i18n::tr!("build-ui-texture-glow"), 35.0, |ui| {
        if spin(ui, &mut value, 0.1, 0.0..=1.0, 3, (ui.available_width() - 1.0).max(50.0), mixed).commit {
            tool.edit_faces(world, |f, _, _| f.glow = value);
        }
    });
}

/// Keep the numeric field and its step buttons within the clipped Legacy pane.
fn property_widths(ui: &egui::Ui, desired_field: f32) -> (f32, f32) {
    let content = (ui.available_width() - ui.spacing().item_spacing.x).max(0.0);
    let field = desired_field.min((content - 48.0).max(29.0)).min(content);
    (content - field, field)
}

fn bp_panel(ui: &mut egui::Ui, p: &Palette, tool: &mut BuildTool, world: &mut World, s: &mut BuildSettings, env: &mut Env, sel: &[Sel]) {
    let bp: Vec<_> = sel
        .iter()
        .map(|x| {
            let mut material = tool.face_legacy(env, world, x.idx, x.face, &x.te);
            if let Some(appearance) = world.objects.get(x.idx).and_then(|object| object.local_appearance(x.face as usize)) {
                appearance.apply_legacy(material.get_or_insert_with(|| default_legacy_for_face(env, world, x)));
            }
            material
        })
        .collect();
    let water = sel.iter().all(|x| is_hide_water(&x.te, bp[0].as_ref()));
    let (diffuse, diffuse_mixed) = same(sel.iter().map(|x| {
        world
            .objects
            .get(x.idx)
            .map_or(x.te.texture, |object| object.visual_texture_face(x.face as usize).texture)
    }));
    let (normal, normal_mixed) = same(bp.iter().map(|m| m.as_ref().map(|m| m.normal_map).unwrap_or_default()));
    let (spec, spec_mixed) = same(bp.iter().map(|m| m.as_ref().map(|m| m.specular_map).unwrap_or_default()));
    let normal = normal.filter(|id| !id.is_nil());
    let spec = spec.filter(|id| !id.is_nil());
    let known = !tool.materials_loading(env.scene, world, sel);
    // Absolute Firestorm slots stay readable when Appearance › Text size grows:
    // scale the reference canvas instead of clipping into the UV channel row.
    let scale = super::super::common::font_scale(ui);
    let map_step = 74.0 * scale;
    let map_h = 76.0 * scale;
    let map_w = 60.0;
    let tint_w = 40.0;
    let canvas_h = 224.0 * scale;
    let (canvas, _) = ui.allocate_exact_size(vec2(ui.available_width(), canvas_h), egui::Sense::hover());
    for (y, id, mixed, target, caption) in [
        (
            0.0,
            diffuse,
            diffuse_mixed,
            PickTarget::Diffuse,
            aurora_i18n::tr!("build-ui-texture-diffuse"),
        ),
        (
            map_step,
            normal,
            normal_mixed,
            PickTarget::Normal,
            aurora_i18n::tr!("build-ui-texture-normal"),
        ),
        (
            map_step * 2.0,
            spec,
            spec_mixed,
            PickTarget::Specular,
            aurora_i18n::tr!("build-ui-texture-specular"),
        ),
    ] {
        let mut map = child(ui, canvas, 0.0, y, map_w, map_h, &format!("legacy-map-{target:?}"));
        let enabled = !water && (known || target == PickTarget::Diffuse);
        material_map(&mut map, p, tool, world, env, id, mixed, caption, target, enabled, map_w);
    }
    let (rgb, _) = same(sel.iter().map(|x| [x.te.color[0], x.te.color[1], x.te.color[2]]));
    let mut diffuse_tint = child(ui, canvas, map_w + 4.0, 0.0, tint_w, map_h, "legacy-diffuse-tint");
    tint(
        &mut diffuse_tint,
        p,
        tool,
        world,
        env,
        super::super::ColorTarget::Diffuse,
        rgb.unwrap_or([1.0; 3]),
        !water,
        aurora_i18n::tr!("build-ui-texture-tint"),
    );
    let color = bp[0].as_ref().map(|m| m.specular_color).unwrap_or([255; 4]);
    let rgb = [color[0] as f32 / 255.0, color[1] as f32 / 255.0, color[2] as f32 / 255.0];
    let mut spec_tint = child(ui, canvas, map_w + 4.0, map_step * 2.0, tint_w, map_h, "legacy-specular-tint");
    tint(
        &mut spec_tint,
        p,
        tool,
        world,
        env,
        super::super::ColorTarget::Specular,
        rgb,
        !water && known && spec.is_some(),
        aurora_i18n::tr!("common-color"),
    );

    let options_x = map_w + 4.0 + tint_w;
    let options_w = canvas.width() - options_x;
    let head_h = 22.0 * scale;
    let glow_w = (96.0 * scale).min((options_w - 40.0).max(0.0));
    let mut bright = child(
        ui,
        canvas,
        options_x,
        0.0,
        (options_w - glow_w).max(40.0),
        head_h,
        "legacy-fullbright",
    );
    let (full, mixed) = same(sel.iter().map(|x| x.te.bump_shiny_fullbright & TEM_FULLBRIGHT != 0));
    if let Some(on) = check(
        &mut bright,
        p,
        full.unwrap_or(false),
        mixed,
        aurora_i18n::tr!("build-ui-texture-fullbright"),
        !water,
    ) {
        tool.edit_faces(world, |f, _, _| {
            f.bump_shiny_fullbright = if on {
                f.bump_shiny_fullbright | TEM_FULLBRIGHT
            } else {
                f.bump_shiny_fullbright & !TEM_FULLBRIGHT
            }
        });
    }
    let mut glow_ui = child(ui, canvas, canvas.width() - glow_w, 0.0, glow_w, head_h, "legacy-glow");
    compact_glow(&mut glow_ui, p, tool, world, sel);
    let props_y = 27.0 * scale;
    let mut properties = child(
        ui,
        canvas,
        options_x,
        props_y,
        options_w,
        (canvas_h - props_y).max(40.0),
        "legacy-bp-properties",
    );
    let (label_width, field_w) = property_widths(&properties, 70.0 * scale);
    let (alpha, alpha_mixed) = same(sel.iter().map(|x| x.te.color[3]));
    let mut value = (1.0 - alpha.unwrap_or(1.0)) * 100.0;
    row(
        &mut properties,
        p,
        aurora_i18n::tr!("build-ui-texture-transparency"),
        label_width,
        |ui| {
            ui.add_enabled_ui(!water, |ui| {
                if spin(ui, &mut value, 2.0, 0.0..=100.0, 0, field_w, alpha_mixed).commit {
                    tool.edit_faces(world, |f, _, _| f.color[3] = (100.0 - value) / 100.0);
                }
            });
        },
    );
    let has_alpha = diffuse.and_then(|id| env.scene.textures.has_alpha_channel(&id)).unwrap_or(false);
    let opaque = sel.iter().all(|x| x.te.color[3] >= 1.0);
    let default = if has_alpha { alpha_mode::BLEND } else { alpha_mode::NONE };
    let (mode, mixed) = same(bp.iter().map(|m| m.as_ref().map(|m| m.diffuse_alpha_mode).unwrap_or(default)));
    let mode = if opaque { mode } else { Some(alpha_mode::BLEND) };
    row(
        &mut properties,
        p,
        aurora_i18n::tr!("build-ui-texture-alpha-mode"),
        field_w.max(48.0),
        |ui| {
            if let Some(value) = combo(
                ui,
                "legacy-alpha-mode",
                if mixed { None } else { mode },
                &alpha_modes(),
                ui.available_width(),
                !water && known && has_alpha && opaque,
            ) {
                tool.set_alpha_mode(env, world, sel, value);
            }
        },
    );
    let (cutoff, cutoff_mixed) = same(bp.iter().map(|m| m.as_ref().map(|m| m.alpha_cutoff).unwrap_or(127)));
    let mut cutoff = cutoff.unwrap_or(127) as f32;
    row(
        &mut properties,
        p,
        aurora_i18n::tr!("build-ui-texture-mask-cutoff"),
        label_width,
        |ui| {
            ui.add_enabled_ui(!water && known && has_alpha && opaque && mode == Some(alpha_mode::MASK), |ui| {
                if spin(ui, &mut cutoff, 1.0, 0.0..=255.0, 0, field_w, cutoff_mixed).commit {
                    tool.edit_legacy(env, world, sel, |m| m.alpha_cutoff = cutoff as u8);
                }
            });
        },
    );
    properties.add_space(20.0 * scale);
    let (bump, mixed) = same(sel.iter().map(|x| x.te.bump_shiny_fullbright & TEM_BUMP_MASK));
    let mut items: Vec<_> = bumps().iter().enumerate().map(|(i, name)| (*name, i as u8)).collect();
    if normal.is_some() {
        items.push((aurora_i18n::tr!("build-ui-texture-use-texture"), BUMPY_TEXTURE));
    }
    row(
        &mut properties,
        p,
        aurora_i18n::tr!("build-ui-texture-bumpiness"),
        (65.0 * scale).min(label_width),
        |ui| {
            if let Some(value) = combo(
                ui,
                "legacy-bump",
                if normal.is_some() {
                    Some(BUMPY_TEXTURE)
                } else if mixed {
                    None
                } else {
                    bump
                },
                &items,
                ui.available_width(),
                !water && known,
            ) && value != BUMPY_TEXTURE
            {
                tool.edit_faces(world, |f, _, _| {
                    f.bump_shiny_fullbright = (f.bump_shiny_fullbright & !TEM_BUMP_MASK) | value
                });
                if normal.is_some() {
                    tool.edit_legacy(env, world, sel, |m| m.normal_map = Uuid::nil());
                }
            }
        },
    );
    properties.add_space(8.0 * scale);
    let (shiny, mixed) = same(sel.iter().map(|x| x.te.bump_shiny_fullbright >> TEM_SHINY_SHIFT));
    let mut items: Vec<_> = shines().iter().enumerate().map(|(i, name)| (*name, i as u8)).collect();
    if spec.is_some() {
        items.push((aurora_i18n::tr!("build-ui-texture-use-texture"), SHINY_TEXTURE));
    }
    row(
        &mut properties,
        p,
        aurora_i18n::tr!("build-ui-texture-shininess"),
        (65.0 * scale).min(label_width),
        |ui| {
            if let Some(value) = combo(
                ui,
                "legacy-shiny",
                if spec.is_some() {
                    Some(SHINY_TEXTURE)
                } else if mixed {
                    None
                } else {
                    shiny
                },
                &items,
                ui.available_width(),
                !water && known,
            ) && value != SHINY_TEXTURE
            {
                tool.edit_faces(world, |f, _, _| {
                    f.bump_shiny_fullbright = (f.bump_shiny_fullbright & !(3 << TEM_SHINY_SHIFT)) | (value << TEM_SHINY_SHIFT)
                });
                if spec.is_some() {
                    tool.edit_legacy(env, world, sel, |m| m.specular_map = Uuid::nil());
                }
            }
        },
    );
    properties.add_space(4.0 * scale);
    for (name, environment) in [
        (aurora_i18n::tr!("build-legacy-glossiness"), false),
        (aurora_i18n::tr!("common-environment"), true),
    ] {
        let (value, mixed) = same(bp.iter().map(|m| {
            m.as_ref()
                .map(|m| if environment { m.env_intensity } else { m.specular_exp })
                .unwrap_or(if environment { 0 } else { 51 })
        }));
        let mut value = value.unwrap_or(0) as f32;
        row(&mut properties, p, name, label_width, |ui| {
            ui.add_enabled_ui(!water && known && spec.is_some(), |ui| {
                if spin(ui, &mut value, 1.0, 0.0..=255.0, 0, field_w, mixed).commit {
                    tool.edit_legacy(env, world, sel, |m| {
                        if environment {
                            m.env_intensity = value as u8
                        } else {
                            m.specular_exp = value as u8
                        }
                    });
                }
            });
        });
    }
    bp_transforms(ui, p, tool, world, s, env, sel, &bp, normal, spec, !water);
}

#[allow(clippy::too_many_arguments)]
pub(super) fn pbr_surface(
    ui: &mut egui::Ui,
    p: &Palette,
    tool: &mut BuildTool,
    world: &mut World,
    env: &mut Env,
    sel: &[Sel],
    mat: &aurora_assets::material::PbrMaterial,
    asset: Option<Uuid>,
    mixed: bool,
    maps_mixed: [bool; 4],
    model: Option<std::sync::Arc<aurora_render::preview::Model>>,
    editable: bool,
    (save_material, save): (
        &aurora_assets::material::PbrMaterial,
        Option<crate::build::texture_copy::MaterialSave>,
    ),
) {
    let scale = super::super::common::font_scale(ui);
    let map_step = 74.0 * scale;
    let map_h = 76.0 * scale;
    let canvas_h = 224.0 * scale;
    let (canvas, _) = ui.allocate_exact_size(vec2(ui.available_width(), canvas_h), egui::Sense::hover());
    let mut material = child(ui, canvas, 0.0, 0.0, 60.0, map_h, "legacy-pbr-material");
    material_asset(&mut material, p, tool, world, asset, mixed, model, 60.0);
    for (x, y, id, caption, channel) in [
        (64.0, 0.0, mat.base_color_texture, aurora_i18n::tr!("common-color"), 0),
        (0.0, map_step, mat.normal_texture, aurora_i18n::tr!("build-ui-texture-normal"), 1),
        (
            64.0,
            map_step,
            mat.emissive_texture,
            aurora_i18n::tr!("build-ui-texture-emissive"),
            3,
        ),
        (0.0, map_step * 2.0, mat.metallic_roughness_texture, "(O)RM", 2),
    ] {
        let mut map = child(ui, canvas, x, y, 60.0, map_h, &format!("legacy-pbr-map-{channel}"));
        material_map(
            &mut map,
            p,
            tool,
            world,
            env,
            id.filter(|_| editable),
            editable && maps_mixed[channel],
            caption,
            PickTarget::PbrMap(channel),
            editable,
            60.0,
        );
    }
    // Save to inventory, in the free cell under Emissive, as in Aurora's layout.
    let mut cell = child(ui, canvas, 64.0, map_step * 2.0, 60.0, map_h, "legacy-pbr-save");
    super::save_button(&mut cell, p, tool, save_material, save, 60.0);
    for (y, target, color) in [
        (
            0.0,
            super::super::ColorTarget::PbrBase,
            [mat.base_color_factor[0], mat.base_color_factor[1], mat.base_color_factor[2]],
        ),
        (map_step, super::super::ColorTarget::PbrEmissive, mat.emissive_factor),
    ] {
        let mut swatch = child(ui, canvas, 128.0, y, 37.0, map_h, &format!("legacy-pbr-tint-{y}"));
        tint(
            &mut swatch,
            p,
            tool,
            world,
            env,
            target,
            color.map(super::super::common::linear_to_srgb),
            editable,
            aurora_i18n::tr!("build-ui-texture-tint"),
        );
    }
    let params_x = 165.0;
    let mut params = child(ui, canvas, params_x, 0.0, canvas.width() - params_x, canvas_h, "legacy-pbr-factors");
    compact_glow(&mut params, p, tool, world, sel);
    params.add_space(4.0 * scale);
    if let Some(value) = check(
        &mut params,
        p,
        mat.double_sided,
        false,
        aurora_i18n::tr!("common-double-sided"),
        editable,
    ) {
        tool.edit_gltf(world, sel, |o| o.double_sided = Some(value));
    }
    let mut alpha = mat.base_color_factor[3];
    let (label_width, field_width) = property_widths(&params, 58.0 * scale);
    params.add_enabled_ui(editable, |ui| {
        row(ui, p, aurora_i18n::tr!("common-alpha"), label_width, |ui| {
            if spin(ui, &mut alpha, 0.1, 0.0..=1.0, 3, field_width, false).commit {
                let [r, g, b, _] = mat.base_color_factor;
                tool.edit_gltf(world, sel, |o| o.base_color_factor = Some([r, g, b, alpha]));
            }
        });
        row(ui, p, aurora_i18n::tr!("build-ui-texture-mode"), 38.0, |ui| {
            if let Some(value) = combo(
                ui,
                "legacy-pbr-alpha",
                Some(mat.alpha_mode),
                &[
                    (aurora_i18n::tr!("common-opaque"), AlphaMode::Opaque),
                    (aurora_i18n::tr!("build-ui-texture-blend"), AlphaMode::Blend),
                    (aurora_i18n::tr!("build-ui-texture-masking"), AlphaMode::Mask),
                ],
                ui.available_width(),
                true,
            ) {
                tool.edit_gltf(world, sel, |o| o.alpha_mode = Some(value));
            }
        });
        let mut cutoff = mat.alpha_cutoff;
        row(ui, p, aurora_i18n::tr!("build-ui-texture-cut"), label_width, |ui| {
            ui.add_enabled_ui(mat.alpha_mode == AlphaMode::Mask, |ui| {
                if spin(ui, &mut cutoff, 0.1, 0.0..=1.0, 3, field_width, false).commit {
                    tool.edit_gltf(world, sel, |o| o.alpha_cutoff = Some(cutoff));
                }
            });
        });
        ui.add_space(10.0);
        for (name, value, metallic) in [
            (aurora_i18n::tr!("build-ui-texture-metallic"), mat.metallic_factor, true),
            (aurora_i18n::tr!("build-ui-texture-roughness"), mat.roughness_factor, false),
        ] {
            let mut value = value;
            row(ui, p, name, label_width, |ui| {
                if spin(ui, &mut value, 0.1, 0.0..=1.0, 3, field_width, false).commit {
                    tool.edit_gltf(world, sel, |o| {
                        if metallic {
                            o.metallic_factor = Some(value)
                        } else {
                            o.roughness_factor = Some(value)
                        }
                    });
                }
            });
        }
    });
}

fn footer(ui: &mut egui::Ui, p: &Palette, tool: &mut BuildTool, world: &mut World, s: &mut BuildSettings, sel: &[Sel], env: &mut Env) {
    let (canvas, _) = ui.allocate_exact_size(vec2(ui.available_width(), 68.0), egui::Sense::hover());
    let mut left = child(ui, canvas, 0.0, 0.0, canvas.width() - 96.0, 68.0, "legacy-face-parameters");
    left.spacing_mut().interact_size.y = 16.0;
    repeats_meter(&mut left, p, tool, world, env, sel);
    if let Some(value) = check(
        &mut left,
        p,
        s.sync_materials,
        false,
        aurora_i18n::tr!("build-ui-texture-synchronize-materials"),
        true,
    ) {
        s.sync_materials = value;
    }
    let align_enabled = update_planar_align(tool, sel);
    if let Some(value) = check(
        &mut left,
        p,
        tool.ui.planar_align,
        false,
        aurora_i18n::tr!("build-ui-texture-align-planar-faces"),
        align_enabled,
    ) {
        set_planar_align(tool, world, env, sel, value);
    }
    let mut right = child(ui, canvas, canvas.width() - 90.0, 0.0, 90.0, 68.0, "legacy-face-mapping");
    right.spacing_mut().interact_size.y = 16.0;
    let water = sel
        .iter()
        .all(|x| is_hide_water(&x.te, tool.face_legacy(env, world, x.idx, x.face, &x.te).as_ref()));
    let has_pbr = sel.iter().any(|x| BuildTool::gltf_asset(world, x.idx, x.face).is_some());
    if let Some(value) = check(
        &mut right,
        p,
        water,
        false,
        aurora_i18n::tr!("build-ui-texture-occlude-water"),
        !has_pbr && tool.ui.tex_tab != 2,
    ) {
        if value {
            tool.ui.confirm = Some(Confirm::HideWater);
        } else {
            tool.edit_faces(world, |f, _, _| f.texture = DEFAULT_TEXTURE);
        }
    }
    let (value, mixed) = same(sel.iter().map(|x| x.te.media_flags & TEM_TEX_GEN_MASK));
    if let Some(value) = combo(
        &mut right,
        "legacy-texgen",
        if mixed { None } else { value },
        &[
            (aurora_i18n::tr!("common-default"), 0u8),
            (aurora_i18n::tr!("build-ui-texture-planar"), TEX_GEN_PLANAR),
        ],
        88.0,
        true,
    ) {
        tool.edit_faces(world, |f, _, _| f.media_flags = (f.media_flags & !TEM_TEX_GEN_MASK) | value);
    }
    if right
        .add_enabled(
            align_button_enabled(align_enabled, sel),
            egui::Button::new(aurora_i18n::tr!("common-align")),
        )
        .on_hover_text(aurora_i18n::tr!("build-ui-texture-align-current-layer"))
        .clicked()
    {
        tool.align_planar_faces(world, env, sel, AlignLayer::of_tab(tool));
    }
}

#[cfg(test)]
mod layout_tests {
    #[test]
    fn large_texture_values_and_step_buttons_fit_the_legacy_column() {
        let ctx = egui::Context::default();
        let mut output = ctx.run_ui(Default::default(), |ui| {
            ui.set_width(140.0);
            ui.spacing_mut().item_spacing.x = 3.0;
            for desired in [58.0, 70.0, 58.0 * 1.75, 70.0 * 2.0] {
                let (label, field) = super::property_widths(ui, desired);
                assert!(label >= 48.0);
                assert!(field >= 29.0);
                assert!(label + 3.0 + field <= 140.0);
            }
        });
        output.textures_delta.clear();
    }
}

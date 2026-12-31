// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/fspanelface.cpp, newview/fspanelface.h
//     Copyright (C) 2010, Linden Research, Inc.
//     Copyright (C) 2024, Zi Ree@Second Life
//     originally LGPL 2.1 only
//   newview/llfloaterbulkpermission.cpp, newview/llfloaterbulkpermission.h,
//   newview/llfloatergroups.cpp, newview/llfloatergroups.h,
//   newview/llfloatermediasettings.cpp, newview/llfloatermediasettings.h,
//   newview/llfloaterobjectweights.cpp, newview/llfloaterobjectweights.h,
//   llinventory/llinventory.cpp, llinventory/llinventory.h,
//   newview/llmaterialeditor.cpp, newview/llmaterialeditor.h,
//   newview/llpanelface.cpp, newview/llpanelface.h,
//   newview/llpanelmediasettingsgeneral.cpp,
//   newview/llpanelmediasettingsgeneral.h,
//   newview/llpanelmediasettingspermissions.cpp,
//   newview/llpanelmediasettingspermissions.h,
//   newview/llpanelmediasettingssecurity.cpp,
//   newview/llpanelmediasettingssecurity.h, newview/llselectmgr.cpp,
//   newview/llselectmgr.h
//     Copyright (C) 2010-2011, Linden Research, Inc.
//     originally LGPL 2.1 only
//   newview/skins/default/xui/en/floater_build_options.xml,
//   newview/skins/default/xui/en/floater_whitelist_entry.xml,
//   newview/skins/default/xui/en/notifications.xml,
//   newview/skins/default/xui/en/panel_preferences_firestorm.xml
//     Copyright (C) Linden Research, Inc. and The Phoenix Firestorm Project, Inc.
//     originally the sources' LICENSE (LGPL 2.1)
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Secondary floaters of the build floater: grid options
//! (floater_build_options.xml), "Advanced" weights (LLFloaterObjectWeights),
//! media settings (LLFloaterMediaSettings and its three panels, the
//! whitelist entry dialog), the group picker (LLFloaterGroupPicker), the
//! contents permissions (LLFloaterBulkPermission), an item's properties,
//! the texture picker and the confirmations (notifications.xml).

use super::common::{check, label, row, section, small, spin, spin_i, spin_with_min_decimals, text};
use super::{Confirm, Env};
use crate::build::{BuildSettings, BuildTool};
use crate::media::entry::MediaEntry;
use crate::theme::Palette;
use crate::ui::widgets::{Floater, flat_button, tabs};
use crate::world::World;
use aurora_net::build::BuildCmd;
use egui::{RichText, Vec2};

/// The settings the selected faces do not share, shown as mixed and left
/// out of OK and Apply until they are changed (the "tentative" controls of
/// LLPanelMediaSettingsGeneral, Permissions and Security).
#[derive(Debug, Clone, Default, PartialEq)]
struct Mixed {
    controls: bool,
    home_url: bool,
    auto_loop: bool,
    auto_play: bool,
    auto_scale: bool,
    auto_zoom: bool,
    first_click_interact: bool,
    width_pixels: bool,
    height_pixels: bool,
    whitelist_enable: bool,
    whitelist: bool,
    /// The bits that differ (PERM_OWNER…).
    perms_interact: u8,
    perms_control: u8,
}

/// The media settings being edited (LLFloaterMediaSettings).
#[derive(Debug, Clone, Default)]
pub struct MediaSettingsState {
    entry: MediaEntry,
    mixed: Mixed,
    /// The faces it shows and their media, as it was filled.
    faces: Option<Vec<(uuid::Uuid, u8, Option<MediaEntry>)>>,
    /// `entry` and `mixed` as filled: what was changed since is the user's.
    filled: (MediaEntry, Mixed),
    /// The media of every face it shows were known once
    /// (`BuildTool::media_known`): `filled` is theirs.
    loaded: bool,
    tab: usize,
    whitelist_sel: Option<usize>,
    /// The "Whitelist entry" dialog, open with its text.
    whitelist_entry: Option<String>,
}

impl MediaSettingsState {
    /// Fill the window from the selected faces (LLFloaterMediaSettings::
    /// initValues, called by each refresh of the Texture tab): at once for
    /// another selection, whose faces must not get the settings of the one
    /// before; when the media of the same faces changes, as long as nothing
    /// was edited here. What was edited before they were ever `known` gives
    /// way to them; what was edited since stays while they are read again.
    fn follow(&mut self, faces: Vec<(uuid::Uuid, u8, Option<MediaEntry>)>, known: bool) {
        let key = |faces: &[(uuid::Uuid, u8, Option<MediaEntry>)]| faces.iter().map(|(id, face, _)| (*id, *face)).collect::<Vec<_>>();
        let same = self.faces.as_deref().is_some_and(|shown| key(shown) == key(&faces));
        let loaded = known && !(same && self.loaded);
        self.loaded = known || same && self.loaded;
        if self.faces.as_ref() == Some(&faces) && !loaded {
            return;
        }
        if same && !loaded && (&self.entry, &self.mixed) != (&self.filled.0, &self.filled.1) {
            return;
        }
        (self.entry, self.mixed) = shared(faces.iter().map(|(_, _, media)| media.clone().unwrap_or_else(new_media)));
        self.filled = (self.entry.clone(), self.mixed.clone());
        self.faces = Some(faces);
        self.whitelist_sel = None;
        self.whitelist_entry = None;
    }

    /// What OK gives a face: the settings of the window, and the face's own
    /// where they are mixed (LLSelectMgr::selectionSetMedia merges what
    /// `getValues(settings, false)` returns). A face without media gets some
    /// with a home page only: `None` while the pages are mixed. The current
    /// page is only changed by navigating, never from here.
    fn onto(&self, face: Option<MediaEntry>) -> Option<MediaEntry> {
        let (new, mixed) = (&self.entry, &self.mixed);
        if face.is_none() && mixed.home_url {
            return None;
        }
        let mut out = face.unwrap_or_else(new_media);
        macro_rules! give {
            ($($field:ident),*) => {
                $(if !mixed.$field {
                    out.$field = new.$field.clone();
                })*
            };
        }
        give!(
            controls,
            home_url,
            auto_loop,
            auto_play,
            auto_scale,
            auto_zoom,
            first_click_interact,
            width_pixels,
            height_pixels,
            whitelist_enable,
            whitelist
        );
        let bits = |own: u8, new: u8, mixed: u8| own & mixed | new & !mixed;
        out.perms_interact = bits(out.perms_interact, new.perms_interact, mixed.perms_interact);
        out.perms_control = bits(out.perms_control, new.perms_control, mixed.perms_control);
        Some(out)
    }
}

/// The settings of a face without media: it autoplays and scales (EXT-5172
/// defaults of the panel).
fn new_media() -> MediaEntry {
    MediaEntry {
        auto_play: true,
        auto_scale: true,
        width_pixels: 256,
        height_pixels: 256,
        ..Default::default()
    }
}

/// The settings `entries` share, and which they do not; the texts, sizes and
/// addresses that differ are left empty. A face without media counts with
/// those of a new one (LLPanelFace::updateMediaSettings), so a page only some
/// faces have is mixed.
fn shared(mut entries: impl Iterator<Item = MediaEntry>) -> (MediaEntry, Mixed) {
    let mut mixed = Mixed::default();
    let Some(first) = entries.next() else {
        return (new_media(), mixed);
    };
    let mut entry = first.clone();
    for other in entries {
        macro_rules! compare {
            ($($field:ident),*) => {
                $(mixed.$field |= other.$field != first.$field;)*
            };
        }
        compare!(
            controls,
            home_url,
            auto_loop,
            auto_play,
            auto_scale,
            auto_zoom,
            first_click_interact,
            width_pixels,
            height_pixels,
            whitelist_enable,
            whitelist
        );
        mixed.perms_interact |= other.perms_interact ^ first.perms_interact;
        mixed.perms_control |= other.perms_control ^ first.perms_control;
        if other.current_url != first.current_url {
            entry.current_url.clear();
        }
    }
    if mixed.home_url {
        entry.home_url.clear();
    }
    if mixed.width_pixels {
        entry.width_pixels = 0;
    }
    if mixed.height_pixels {
        entry.height_pixels = 0;
    }
    if mixed.whitelist {
        entry.whitelist.clear();
    }
    (entry, mixed)
}

pub fn secondary(ctx: &egui::Context, p: &Palette, tool: &mut BuildTool, world: &mut World, s: &mut BuildSettings, env: &mut Env) {
    weights(ctx, p, tool, world);
    media_settings(ctx, p, tool, world, env);
    group_picker(ctx, p, tool, world, "group_picker");
    super::contents_permissions::show(ctx, p, tool, world);
    super::item_properties::show(ctx, p, tool, world, env.images);
    confirm(ctx, p, tool, world, env);
    save_material(ctx, p, tool, world);
    contents_filters(ctx, p, tool);
    // LLPanelFace's pickers warn when a choice cannot be previewed. The
    // `,keys` demo goes through textures that cannot be: its capture shows
    // the list, not the notice that would take the keyboard at the first.
    tool.ui.picker.warn_live_preview =
        tool.ui.pick_target.is_some() && s.warn_live_preview && !crate::ui::texture_picker::demo_keys_input();
    super::texture_preview::show(ctx, p, tool, world, env);
    if std::mem::take(&mut tool.ui.picker.stop_warning_live_preview) {
        s.warn_live_preview = false;
    }
    // the picker's previews are wanted images too
    let w: Vec<uuid::Uuid> = tool.ui.picker.wanted_images.drain().collect();
    tool.ui.wanted_images.extend(w);
}

/// The length of a slider beside `caption`, its number after it (four digits,
/// as egui writes both): up to 170, shorter where the caption is long.
fn slider_width(ui: &egui::Ui, caption: &str) -> f32 {
    let text = |text: RichText, style: egui::TextStyle| {
        egui::WidgetText::from(text)
            .into_galley(ui, Some(egui::TextWrapMode::Extend), f32::INFINITY, style)
            .size()
            .x
    };
    let number = text(RichText::new(aurora_i18n::number_text("0.000")), egui::TextStyle::Button) + 2.0 * ui.spacing().button_padding.x;
    let beside = text(RichText::new(caption).size(12.0), egui::TextStyle::Body)
        + number.max(ui.spacing().interact_size.x)
        + 2.0 * ui.spacing().item_spacing.x;
    (ui.available_width() - 80.0)
        .clamp(40.0, 170.0)
        .min((ui.available_width() - beside).max(40.0))
}

/// floater_build_options.xml, shared by the inline construction settings.
pub(super) fn ruler_controls(ui: &mut egui::Ui, p: &Palette, s: &mut BuildSettings) {
    let label_width = (ui.available_width() - 80.0).max(30.0);
    ui.spacing_mut().slider_width = slider_width(ui, aurora_i18n::tr!("build-ui-floaters-opacity"));
    row(ui, p, aurora_i18n::tr!("build-ui-floaters-unit-meters"), label_width, |ui| {
        spin(ui, &mut s.grid_resolution, 0.01, 0.01..=5.0, 3, 70.0, false);
    });
    row(
        ui,
        p,
        aurora_i18n::tr!("build-ui-floaters-intersections-up-to-meters"),
        label_width,
        |ui| {
            spin(ui, &mut s.grid_draw_size, 0.5, 1.0..=50.0, 1, 70.0, false);
        },
    );
    row(ui, p, aurora_i18n::tr!("build-ui-floaters-decimal-precision"), label_width, |ui| {
        let mut d = s.decimal_precision as i32;
        if spin_i(ui, &mut d, 0..=7, 70.0).changed {
            s.decimal_precision = d as u8;
        }
    });
    row(ui, p, aurora_i18n::tr!("build-ui-floaters-angle-degrees"), label_width, |ui| {
        spin(ui, &mut s.rotation_step, 0.1, 0.01..=359.99, 2, 70.0, false);
    });
    if let Some(v) = check(
        ui,
        p,
        s.grid_sub_unit,
        false,
        aurora_i18n::tr!("build-ui-floaters-show-intermediate-tick-marks"),
        true,
    ) {
        s.grid_sub_unit = v;
    }
    ui.horizontal(|ui| {
        label(ui, p, aurora_i18n::tr!("build-ui-floaters-opacity"));
        ui.add(
            egui::Slider::new(&mut s.grid_opacity, 0.0..=1.0)
                .custom_parser(super::common::parse_expression)
                .step_by(0.05),
        );
    });
}

/// Aurora: the size of the edit handles, in percent of the Legacy Viewer's
/// fixed screen sizes (#1328), and its move arrows on both sides (#7702).
pub(super) fn handle_controls(ui: &mut egui::Ui, p: &Palette, s: &mut BuildSettings) {
    ui.spacing_mut().slider_width = slider_width(ui, aurora_i18n::tr!("build-ui-floaters-handle-size"));
    let range = crate::build::GIZMO_SCALE_RANGE;
    ui.horizontal(|ui| {
        label(ui, p, aurora_i18n::tr!("build-ui-floaters-handle-size"));
        let mut percent = (s.gizmo_scale() * 100.0).round();
        if ui
            .add(
                egui::Slider::new(&mut percent, range.start() * 100.0..=range.end() * 100.0)
                    .custom_parser(super::common::parse_expression)
                    .step_by(10.0),
            )
            .changed()
        {
            s.gizmo_scale = percent / 100.0;
        }
    });
    if let Some(v) = check(
        ui,
        p,
        s.move_arrows_both_sides,
        false,
        aurora_i18n::tr!("build-move-arrows-both-sides"),
        true,
    ) {
        s.move_arrows_both_sides = v;
    }
}

/// What Shift+click and Ctrl+click on an object do with the Edit tool
/// (BuildSettings::shift_click / ctrl_click, face_buttons.rs): add or take
/// out the object, the Legacy Viewer's only behaviour, or select the
/// clicked face; and Ctrl+right click, with the tools open or not
/// (BuildSettings::ctrl_right_click): the menu or its "Edit".
pub(super) fn click_controls(ui: &mut egui::Ui, p: &Palette, s: &mut BuildSettings) {
    use crate::build::face_buttons::ModifierClick;
    let items = [
        (aurora_i18n::tr!("build-ui-floaters-click-object"), ModifierClick::Object),
        (aurora_i18n::tr!("build-ui-floaters-click-face"), ModifierClick::Face),
    ];
    let label_width = 112.0_f32.min(ui.available_width() * 0.45);
    for (id, setting, text) in [
        (
            "build_shift_click",
            &mut s.shift_click,
            aurora_i18n::tr!("build-ui-floaters-shift-click"),
        ),
        (
            "build_ctrl_click",
            &mut s.ctrl_click,
            aurora_i18n::tr!("build-ui-floaters-ctrl-click"),
        ),
    ] {
        ui.horizontal(|ui| {
            ui.allocate_ui_with_layout(
                Vec2::new(label_width, 20.0),
                egui::Layout::left_to_right(egui::Align::Center),
                |ui| {
                    ui.set_min_width(label_width);
                    label(ui, p, text)
                },
            );
            let width = (ui.available_width() - 4.0).max(60.0);
            if let Some(choice) = super::common::combo(ui, id, Some(*setting), &items, width, true) {
                *setting = choice;
            }
        });
    }
    small(ui, p, aurora_i18n::tr!("build-ui-floaters-clicks-hint"));
    let items = [
        (
            aurora_i18n::tr!("build-ui-floaters-right-click-menu"),
            crate::build::CtrlRightClick::Menu,
        ),
        (
            aurora_i18n::tr!("build-ui-floaters-right-click-edit"),
            crate::build::CtrlRightClick::Edit,
        ),
    ];
    ui.horizontal(|ui| {
        ui.allocate_ui_with_layout(
            Vec2::new(label_width, 20.0),
            egui::Layout::left_to_right(egui::Align::Center),
            |ui| {
                ui.set_min_width(label_width);
                label(ui, p, aurora_i18n::tr!("build-ui-floaters-ctrl-right-click"))
            },
        );
        let width = (ui.available_width() - 4.0).max(60.0);
        if let Some(choice) = super::common::combo(ui, "build_ctrl_right_click", Some(s.ctrl_right_click), &items, width, true) {
            s.ctrl_right_click = choice;
        }
    });
    crate::ui::widgets::checkbox(
        ui,
        p,
        &mut s.double_click_linked,
        RichText::new(aurora_i18n::tr!("build-ui-floaters-double-click-linked")).size(super::common::BODY),
    );
}

/// The Build 1 preferences' "Limit select distance" and "Limit drag
/// distance" (panel_preferences_firestorm.xml): a switch and its distance in
/// metres, greyed while the switch is off.
pub(super) fn distance_controls(ui: &mut egui::Ui, p: &Palette, s: &mut BuildSettings) {
    let label_width = (ui.available_width() - 80.0).max(30.0);
    for (limit, distance, text) in [
        (
            &mut s.limit_select_distance,
            &mut s.max_select_distance,
            aurora_i18n::tr!("build-ui-floaters-limit-select-distance"),
        ),
        (
            &mut s.limit_drag_distance,
            &mut s.max_drag_distance,
            aurora_i18n::tr!("build-ui-floaters-limit-drag-distance"),
        ),
    ] {
        ui.horizontal(|ui| {
            ui.allocate_ui_with_layout(
                Vec2::new(label_width, 20.0),
                egui::Layout::left_to_right(egui::Align::Center),
                |ui| {
                    ui.set_min_width(label_width);
                    if let Some(v) = check(ui, p, *limit, false, text, true) {
                        *limit = v;
                    }
                },
            );
            ui.add_enabled_ui(*limit, |ui| {
                spin_with_min_decimals(ui, distance, 1.0, crate::build::DISTANCE_LIMIT_RANGE, 3, 70.0, false, 0);
            });
        });
    }
}

/// LLFloaterObjectWeights ("Advanced").
fn weights(ctx: &egui::Context, p: &Palette, tool: &mut BuildTool, world: &World) {
    if !tool.ui.weights_open {
        return;
    }
    let mut open = true;
    let pos = ctx.content_rect().left_top() + Vec2::new(352.0, 290.0);
    Floater::new("object_weights", aurora_i18n::tr!("common-advanced"), pos, Vec2::new(210.0, 360.0))
        .fixed()
        .show(ctx, p, &mut open, |ui| {
            let none = tool.selection.is_empty();
            let v = |x: Option<String>| if none { "--".to_owned() } else { x.unwrap_or_else(|| "…".into()) };
            let line = |ui: &mut egui::Ui, value: String, name: &str| {
                ui.horizontal(|ui| {
                    ui.add_sized([60.0, 16.0], egui::Label::new(RichText::new(value).size(12.0).color(p.ink)));
                    label(ui, p, name);
                });
            };
            section(ui, p, aurora_i18n::tr!("build-ui-floaters-selected"));
            line(ui, v(Some(tool.roots(world).len().to_string())), aurora_i18n::tr!("common-objects"));
            line(
                ui,
                v(Some(tool.sel_prims(world).len().to_string())),
                aurora_i18n::tr!("build-ui-floaters-prims"),
            );
            section(ui, p, aurora_i18n::tr!("build-ui-floaters-selection-weights"));
            let w = match &tool.costs.weights {
                Some(Ok(w)) => Some(*w),
                Some(Err(_)) => None,
                None => None,
            };
            let failed = matches!(tool.costs.weights, Some(Err(_)));
            let f = |x: Option<f32>| {
                if failed {
                    Some("--".into())
                } else {
                    x.map(|x| aurora_i18n::number((x) as f64, 1))
                }
            };
            line(ui, v(f(w.map(|w| w.download))), aurora_i18n::tr!("build-ui-floaters-download"));
            line(ui, v(f(w.map(|w| w.physics))), aurora_i18n::tr!("build-ui-floaters-physical"));
            line(ui, v(f(w.map(|w| w.server))), aurora_i18n::tr!("build-ui-floaters-server"));
            line(ui, v(Some(tool.render_cost(world).to_string())), aurora_i18n::tr!("common-display"));
            section(ui, p, aurora_i18n::tr!("build-ui-floaters-land-impact"));
            let cap = tool.costs.capacity(world);
            let rezzed = tool.costs.parcel.as_ref().map(|(_, pi)| pi.sim_total_prims);
            line(
                ui,
                v(tool.land_impact(world).map(|x| (x as i32).to_string())),
                aurora_i18n::tr!("build-ui-floaters-selected-2"),
            );
            line(
                ui,
                v(rezzed.map(|x| x.to_string())),
                aurora_i18n::tr!("build-ui-floaters-rezzed-on-land"),
            );
            line(
                ui,
                v(cap.map(|c| c.1.to_string())),
                aurora_i18n::tr!("build-ui-floaters-remaining-capacity"),
            );
            line(
                ui,
                v(cap.map(|c| c.0.to_string())),
                aurora_i18n::tr!("build-ui-floaters-total-capacity"),
            );
            section(ui, p, aurora_i18n::tr!("extra-rendering-info"));
            let (tris, area) = tool.render_info(world);
            line(ui, v(Some(tris.to_string())), aurora_i18n::tr!("build-ui-floaters-triangles-shown"));
            line(
                ui,
                v(Some(aurora_i18n::number((area) as f64, 0))),
                aurora_i18n::tr!("build-ui-floaters-pixel-area"),
            );
        });
    tool.ui.weights_open = open;
}

/// LLFloaterMediaSettings: General, Customize, Security; OK / Cancel / Apply.
fn media_settings(ctx: &egui::Context, p: &Palette, tool: &mut BuildTool, world: &mut World, env: &mut Env) {
    let Some(mut st) = tool.ui.media_settings.take() else { return };
    let faces: Vec<_> = super::texture::selected(tool, world)
        .iter()
        .filter_map(|x| {
            let id = world.objects.get(x.idx)?.full_id;
            Some((id, x.face, tool.face_media(env.media, world, x.idx, x.face)))
        })
        .collect();
    let objects: std::collections::BTreeSet<usize> = tool.sel_te(world).into_iter().map(|(idx, _)| idx).collect();
    let known = objects.iter().all(|idx| tool.media_known(env.media, world, *idx));
    if !known {
        for idx in &objects {
            tool.ask_media(world, env, *idx);
        }
    }
    // (nothing to give them to without a face selected)
    let ready = known && !faces.is_empty();
    st.follow(faces, known);
    let mut open = true;
    let mut apply = false;
    let mut close = false;
    let pos = ctx.content_rect().center() - Vec2::new(200.0, 220.0);
    Floater::new(
        "media_settings",
        aurora_i18n::tr!("build-ui-floaters-media-settings"),
        pos,
        Vec2::new(400.0, 440.0),
    )
    .fixed()
    .show(ctx, p, &mut open, |ui| {
        tabs(
            ui,
            p,
            &mut st.tab,
            &[
                (aurora_i18n::tr!("common-general"), true),
                (aurora_i18n::tr!("common-customize"), true),
                (aurora_i18n::tr!("build-ui-floaters-security"), true),
            ],
        );
        ui.add_space(6.0);
        let (e, m) = (&mut st.entry, &mut st.mixed);
        match st.tab {
            0 => {
                label(ui, p, aurora_i18n::tr!("common-home-page"));
                let mut home = egui::TextEdit::singleline(&mut e.home_url)
                    .char_limit(1024)
                    .desired_width(f32::INFINITY);
                if m.home_url {
                    home = home.hint_text(aurora_i18n::tr!("build-ui-texture-multiple-media"));
                }
                m.home_url &= !ui.add(home).changed();
                if !e.home_url.is_empty() && !e.check_url(&e.home_url) {
                    ui.label(
                        RichText::new(aurora_i18n::tr!("build-ui-floaters-this-page-does-not-meet-the-whitelist-criteria"))
                            .size(11.0)
                            .color(p.warn),
                    );
                }
                let (rect, _) = ui.allocate_exact_size(Vec2::new(200.0, 110.0), egui::Sense::hover());
                ui.painter().rect_filled(rect, ui.visuals().window_corner_radius, p.field);
                ui.painter().text(
                    rect.center(),
                    egui::Align2::CENTER_CENTER,
                    aurora_i18n::tr!("build-ui-floaters-preview"),
                    egui::FontId::proportional(12.0),
                    p.muted,
                );
                ui.horizontal(|ui| {
                    label(ui, p, aurora_i18n::tr!("build-ui-floaters-current-page"));
                    text(ui, p, &e.current_url);
                });
                if ui
                    .button(RichText::new(aurora_i18n::tr!("common-reset")).size(12.0))
                    .on_hover_text(aurora_i18n::tr!("build-ui-floaters-back-to-home-page"))
                    .clicked()
                {
                    tool.media_home(world, env);
                }
                if let Some(v) = check(
                    ui,
                    p,
                    e.auto_loop,
                    m.auto_loop,
                    aurora_i18n::tr!("build-ui-floaters-loop-playback"),
                    true,
                ) {
                    (e.auto_loop, m.auto_loop) = (v, false);
                }
                if let Some(v) = check(
                    ui,
                    p,
                    e.first_click_interact,
                    m.first_click_interact,
                    aurora_i18n::tr!("build-ui-floaters-interact-on-first-click"),
                    true,
                ) {
                    (e.first_click_interact, m.first_click_interact) = (v, false);
                }
                if let Some(v) = check(
                    ui,
                    p,
                    e.auto_zoom,
                    m.auto_zoom,
                    aurora_i18n::tr!("build-ui-floaters-automatic-zoom"),
                    true,
                ) {
                    (e.auto_zoom, m.auto_zoom) = (v, false);
                }
                if let Some(v) = check(
                    ui,
                    p,
                    e.auto_play,
                    m.auto_play,
                    aurora_i18n::tr!("build-ui-floaters-auto-play-media"),
                    true,
                ) {
                    (e.auto_play, m.auto_play) = (v, false);
                }
                small(
                    ui,
                    p,
                    aurora_i18n::tr!("build-ui-floaters-note-residents-may-override-this-setting"),
                );
                if let Some(v) = check(
                    ui,
                    p,
                    e.auto_scale,
                    m.auto_scale,
                    aurora_i18n::tr!("build-ui-floaters-automatically-resize-media-to-the-object-face"),
                    true,
                ) {
                    (e.auto_scale, m.auto_scale) = (v, false);
                }
                ui.horizontal(|ui| {
                    label(ui, p, aurora_i18n::tr!("common-size"));
                    ui.add_enabled_ui(!e.auto_scale || m.auto_scale, |ui| {
                        let size = |ui: &mut egui::Ui, own: &mut u16, mixed: &mut bool| {
                            let mut v = f32::from(*own);
                            if spin(ui, &mut v, 1.0, 0.0..=2048.0, 0, 60.0, *mixed).changed {
                                (*own, *mixed) = (v as u16, false);
                            }
                        };
                        size(ui, &mut e.width_pixels, &mut m.width_pixels);
                        ui.label("X");
                        size(ui, &mut e.height_pixels, &mut m.height_pixels);
                    });
                });
            }
            1 => {
                let controls = [
                    (aurora_i18n::tr!("build-ui-floaters-standard"), 0u8),
                    (aurora_i18n::tr!("build-ui-floaters-mini"), 1),
                ];
                ui.horizontal(|ui| {
                    label(ui, p, aurora_i18n::tr!("build-ui-floaters-controls"));
                    if let Some(c) = super::common::combo(ui, "media_controls", (!m.controls).then_some(e.controls), &controls, 100.0, true)
                    {
                        (e.controls, m.controls) = (c, false);
                    }
                });
                let group_name = tool
                    .props
                    .values()
                    .next()
                    .and_then(|pr| world.groups.group(&pr.group_id))
                    .map(|g| g.name.clone())
                    .unwrap_or_default();
                for (title, bit) in [
                    (aurora_i18n::tr!("common-owner").to_owned(), crate::media::entry::PERM_OWNER),
                    (
                        aurora_i18n::tr!("extra-group", group_name = group_name.to_string()),
                        crate::media::entry::PERM_GROUP,
                    ),
                    (
                        aurora_i18n::tr!("build-ui-floaters-anyone").to_owned(),
                        crate::media::entry::PERM_ANYONE,
                    ),
                ] {
                    section(ui, p, &title);
                    if let Some(v) = check(
                        ui,
                        p,
                        e.perms_interact & bit != 0,
                        m.perms_interact & bit != 0,
                        aurora_i18n::tr!("build-ui-floaters-allow-navigation-interaction"),
                        true,
                    ) {
                        e.perms_interact = if v { e.perms_interact | bit } else { e.perms_interact & !bit };
                        m.perms_interact &= !bit;
                    }
                    if let Some(v) = check(
                        ui,
                        p,
                        e.perms_control & bit != 0,
                        m.perms_control & bit != 0,
                        aurora_i18n::tr!("build-ui-floaters-show-control-bar"),
                        true,
                    ) {
                        e.perms_control = if v { e.perms_control | bit } else { e.perms_control & !bit };
                        m.perms_control &= !bit;
                    }
                }
            }
            _ => {
                if let Some(v) = check(
                    ui,
                    p,
                    e.whitelist_enable,
                    m.whitelist_enable,
                    aurora_i18n::tr!("build-ui-floaters-allow-access-only-to-specified-urls"),
                    true,
                ) {
                    (e.whitelist_enable, m.whitelist_enable) = (v, false);
                }
                egui::Frame::new().fill(p.field).inner_margin(4).show(ui, |ui| {
                    ui.set_min_size(Vec2::new(370.0, 200.0));
                    if m.whitelist {
                        small(ui, p, aurora_i18n::tr!("build-ui-texture-multiple-media"));
                    }
                    for (i, w) in e.whitelist.iter().enumerate() {
                        let rejected = !e.home_url.is_empty() && {
                            let probe = MediaEntry {
                                whitelist_enable: true,
                                whitelist: vec![w.clone()],
                                ..Default::default()
                            };
                            !probe.check_url(&e.home_url)
                        };
                        let mut t = RichText::new(w).size(12.0);
                        if rejected {
                            t = t.color(p.danger);
                        }
                        if ui.selectable_label(st.whitelist_sel == Some(i), t).clicked() {
                            st.whitelist_sel = Some(i);
                        }
                    }
                });
                small(
                    ui,
                    p,
                    aurora_i18n::tr!("build-ui-floaters-entries-with-rejected-home-pages-are-shown-in-red"),
                );
                ui.horizontal(|ui| {
                    // lists that differ are not edited (LLPanelMediaSettingsSecurity::initValues)
                    if ui
                        .add_enabled(
                            !m.whitelist && e.whitelist.len() < 64,
                            egui::Button::new(RichText::new(aurora_i18n::tr!("common-add")).size(12.0)),
                        )
                        .clicked()
                    {
                        st.whitelist_entry = Some(String::new());
                    }
                    if ui
                        .add_enabled(
                            st.whitelist_sel.is_some(),
                            egui::Button::new(RichText::new(aurora_i18n::tr!("common-delete")).size(12.0)),
                        )
                        .clicked()
                        && let Some(i) = st.whitelist_sel.take()
                        && i < e.whitelist.len()
                    {
                        e.whitelist.remove(i);
                    }
                });
            }
        }
        crate::ui::widgets::divider(ui, p);
        ui.horizontal(|ui| {
            if ui
                .add_enabled_ui(ready, |ui| flat_button(ui, p, aurora_i18n::tr!("common-ok")))
                .inner
                .clicked()
            {
                apply = true;
                close = true;
            }
            if flat_button(ui, p, aurora_i18n::tr!("common-cancel")).clicked() {
                close = true;
            }
            if ui
                .add_enabled_ui(ready, |ui| flat_button(ui, p, aurora_i18n::tr!("common-apply")))
                .inner
                .clicked()
            {
                apply = true;
            }
        });
    });
    // whitelist entry dialog (floater_whitelist_entry.xml)
    if let Some(mut entry) = st.whitelist_entry.take() {
        let mut keep = true;
        crate::ui::widgets::Modal::new(egui::Id::unique("whitelist_entry")).show(ctx, |ui| {
            ui.label(
                RichText::new(aurora_i18n::tr!("build-ui-floaters-whitelist-entry"))
                    .size(13.0)
                    .color(p.ink),
            );
            small(ui, p, aurora_i18n::tr!("build-ui-floaters-enter-a-url-or-url-pattern-to-add-to"));
            ui.add(egui::TextEdit::singleline(&mut entry).desired_width(300.0));
            ui.horizontal(|ui| {
                if crate::ui::widgets::default_button(flat_button(ui, p, aurora_i18n::tr!("common-ok"))).clicked() {
                    let t = entry.trim();
                    if !t.is_empty() && st.entry.whitelist.len() < 64 {
                        st.entry.whitelist.push(t.to_owned());
                    }
                    keep = false;
                }
                if flat_button(ui, p, aurora_i18n::tr!("common-cancel")).clicked() {
                    keep = false;
                }
            });
        });
        if keep {
            st.whitelist_entry = Some(entry);
        }
    }
    if apply && commit_media_settings(tool, world, env, &st) {
        // what is changed from here on is a new edit
        // (LLFloaterMediaSettings::onBtnApply)
        st.filled = (st.entry.clone(), st.mixed.clone());
    }
    if open && !close {
        tool.ui.media_settings = Some(st);
    }
}

/// OK and Apply of the media settings (LLFloaterMediaSettings::apply,
/// Second Life viewer, indra/newview/llfloatermediasettings.cpp; Firestorm's
/// and Alchemy's are the same). The window sends its home page, empty or not,
/// unless the faces' differ, so LLSelectMgr::selectionSetMedia adds or updates
/// the media of every selected face: an empty home page is no reason to drop
/// the other settings (issue #4030, a scripted player that sets only its
/// current page lost "Allow navigation" and "Show control bar" on OK). With
/// pages that differ, the faces without media are left without. Returns
/// whether it was sent.
fn commit_media_settings(tool: &mut BuildTool, world: &mut World, env: &mut super::Env, st: &MediaSettingsState) -> bool {
    let faces = super::texture::selected(tool, world)
        .iter()
        .filter_map(|x| {
            let own = tool.face_media(env.media, world, x.idx, x.face);
            Some((x.idx, x.face, Some(st.onto(own)?)))
        })
        .collect();
    tool.set_media(world, env, faces)
}

/// LLFloaterGroupPicker: the agent's groups and "none".
pub(super) fn group_picker(ctx: &egui::Context, p: &Palette, tool: &mut BuildTool, world: &mut World, window: &'static str) {
    if !tool.ui.group_picker_open {
        return;
    }
    let mut open = true;
    let mut chosen = None;
    let pos = ctx.content_rect().center() - Vec2::new(130.0, 150.0);
    Floater::new(
        window,
        aurora_i18n::tr!("build-ui-floaters-choose-a-group"),
        pos,
        Vec2::new(260.0, 300.0),
    )
    .show(ctx, p, &mut open, |ui| {
        crate::ui::scroll_area::ScrollArea::vertical().max_height(230.0).show(ui, |ui| {
            if ui
                .selectable_label(false, RichText::new(aurora_i18n::tr!("extra-none")).size(12.0))
                .double_clicked()
            {
                chosen = Some(uuid::Uuid::nil());
            }
            let mut groups: Vec<(uuid::Uuid, String)> = world.groups.groups.iter().map(|g| (g.id, g.name.clone())).collect();
            groups.sort_by_key(|g| crate::natural_order::key(&g.1));
            for (id, name) in groups {
                if ui.selectable_label(false, RichText::new(name).size(12.0)).double_clicked() {
                    chosen = Some(id);
                }
            }
        });
        small(ui, p, aurora_i18n::tr!("build-ui-floaters-double-click-a-group"));
    });
    if let Some(g) = chosen {
        if super::general::can_set_group(tool, world) {
            tool.set_group(world, g);
        }
        open = false;
    }
    tool.ui.group_picker_open = open;
}

pub(super) fn confirm_answer(ctx: &egui::Context, p: &Palette, c: &Confirm, id: egui::Id) -> Option<bool> {
    let (title, body, yes) = match c {
        Confirm::Deed(_) => (
            aurora_i18n::tr!("build-ui-floaters-deed-object"),
            aurora_i18n::tr!("build-ui-floaters-if-you-deed-this-object-the-group-will-receive"),
            aurora_i18n::tr!("common-deed"),
        ),
        Confirm::Divide(_) => (
            aurora_i18n::tr!("common-subdivide"),
            aurora_i18n::tr!("build-ui-floaters-divide-land-the-selection-will-become-a-new-parcel"),
            aurora_i18n::tr!("build-ui-floaters-divide"),
        ),
        Confirm::Join(_) => (
            aurora_i18n::tr!("common-join"),
            aurora_i18n::tr!("build-ui-floaters-join-the-selected-parcels-into-one"),
            aurora_i18n::tr!("common-join"),
        ),
        Confirm::Release(..) => (
            aurora_i18n::tr!("common-abandon-land"),
            aurora_i18n::tr!("build-ui-floaters-abandon-this-parcel-it-will-return-to-the-region"),
            aurora_i18n::tr!("build-ui-floaters-abandon"),
        ),
        Confirm::DeleteMedia => (
            aurora_i18n::tr!("build-ui-floaters-remove-media"),
            aurora_i18n::tr!("build-ui-floaters-remove-media-from-selected-faces"),
            aurora_i18n::tr!("common-delete"),
        ),
        Confirm::HideWater => (
            aurora_i18n::tr!("build-ui-floaters-occlude-water"),
            aurora_i18n::tr!("build-ui-floaters-checking-hide-water-overrides-texture-bumpiness-and-shininess-choices"),
            aurora_i18n::tr!("build-ui-floaters-continue"),
        ),
        Confirm::Probe => (
            aurora_i18n::tr!("common-reflection-probe"),
            aurora_i18n::tr!("build-ui-floaters-this-prim-will-become-a-reflection-probe-it-will"),
            aurora_i18n::tr!("build-ui-floaters-continue"),
        ),
    };
    let mut answer = None;
    crate::ui::widgets::Modal::new(id).show(ctx, |ui| {
        ui.set_max_width(320.0);
        ui.label(RichText::new(title).size(14.0).strong().color(p.ink));
        ui.add_space(4.0);
        ui.label(RichText::new(body).size(12.0).color(p.ink));
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            use crate::ui::widgets::{ActionKind, action_button};
            let size = Vec2::new(0.0, 26.0);
            if action_button(ui, p, "check", yes, ActionKind::Primary, size).clicked() {
                answer = Some(true);
            }
            if action_button(ui, p, "x", aurora_i18n::tr!("common-cancel"), ActionKind::Flat, size).clicked() {
                answer = Some(false);
            }
        });
    });
    answer
}

/// The Contents filters window: the inventory's item types and required
/// rights, the rights being the next owner's.
fn contents_filters(ctx: &egui::Context, p: &Palette, tool: &mut BuildTool) {
    fn toggle(ui: &mut egui::Ui, p: &Palette, label: &str, value: &mut bool) -> bool {
        ui.horizontal(|ui| {
            let changed = crate::ui::widgets::switch(ui, p, value).changed();
            ui.label(RichText::new(label).color(p.ink));
            changed
        })
        .inner
    }
    let size = Vec2::new(410.0, 330.0);
    let screen = ctx.content_rect();
    let f = &mut tool.ui.contents_filters;
    Floater::new(
        "build_contents_filters",
        aurora_i18n::tr!("build-ui-contents-filters"),
        screen.center() - size / 2.0,
        size,
    )
    .show(ctx, p, &mut tool.ui.contents_filters_open, |ui| {
        ui.label(RichText::new(aurora_i18n::tr!("ui-inventory-controls-item-types")).color(p.muted));
        ui.horizontal(|ui| {
            if flat_button(ui, p, aurora_i18n::tr!("common-all")).clicked() {
                f.types = u32::MAX;
            }
            if flat_button(ui, p, aurora_i18n::tr!("common-none")).clicked() {
                f.types = 0;
            }
        });
        let types = crate::ui::inventory::view::types();
        egui::Grid::new("build_contents_types").num_columns(2).show(ui, |ui| {
            for (n, (kind, label)) in types.iter().enumerate() {
                let bit = 1_u32 << kind;
                let mut on = f.types & bit != 0;
                if toggle(ui, p, label, &mut on) {
                    if on {
                        f.types |= bit;
                    } else {
                        f.types &= !bit;
                    }
                    // every known type on: unknown types come back too
                    if types.iter().all(|(kind, _)| f.types & (1_u32 << kind) != 0) {
                        f.types = u32::MAX;
                    }
                }
                if n % 2 == 1 {
                    ui.end_row();
                }
            }
        });
        ui.add_space(5.0);
        ui.label(RichText::new(aurora_i18n::tr!("build-ui-contents-next-owner-permissions")).color(p.muted));
        ui.horizontal(|ui| {
            use crate::world::inventory::actions as rules;
            for (bit, label) in [
                (rules::MODIFY, aurora_i18n::tr!("common-edit")),
                (rules::COPY, aurora_i18n::tr!("common-copy-2")),
                (rules::TRANSFER, aurora_i18n::tr!("common-transfer")),
            ] {
                let mut on = f.next_owner & bit != 0;
                if toggle(ui, p, label, &mut on) {
                    if on {
                        f.next_owner |= bit;
                    } else {
                        f.next_owner &= !bit;
                    }
                }
            }
        });
    });
}

/// "Save material as" (the SaveMaterialAs notification of
/// LLMaterialEditor::saveObjectsMaterialAs): the name, then the material goes
/// to the material upload folder (LLMaterialEditor::createInventoryItem), with
/// the creation defaults for materials applied when it is sent (both in
/// `App::flush_build`).
fn save_material(ctx: &egui::Context, p: &Palette, tool: &mut BuildTool, world: &World) {
    let Some(draft) = tool.ui.material_save.as_mut() else { return };
    let mut answer = None;
    crate::ui::widgets::Modal::new(egui::Id::unique("build_save_material")).show(ctx, |ui| {
        ui.set_max_width(320.0);
        ui.label(
            RichText::new(aurora_i18n::tr!("build-material-save-as"))
                .size(14.0)
                .strong()
                .color(p.ink),
        );
        ui.add_space(4.0);
        ui.label(RichText::new(aurora_i18n::tr!("build-material-save-name")).size(12.0).color(p.ink));
        let edit = ui.add(egui::TextEdit::singleline(&mut draft.name).char_limit(63).desired_width(300.0));
        if !edit.has_focus() && !edit.lost_focus() && ui.memory(|m| m.focused().is_none()) {
            edit.request_focus();
        }
        if edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
            answer = Some(true);
        }
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            use crate::ui::widgets::{ActionKind, action_button};
            let size = Vec2::new(0.0, 26.0);
            if action_button(ui, p, "check", aurora_i18n::tr!("common-save"), ActionKind::Primary, size).clicked() {
                answer = Some(true);
            }
            if action_button(ui, p, "x", aurora_i18n::tr!("common-cancel"), ActionKind::Flat, size).clicked() {
                answer = Some(false);
            }
        });
    });
    let Some(ok) = answer else { return };
    let Some(draft) = tool.ui.material_save.take() else { return };
    if !ok {
        return;
    }
    // LLInventoryObject::correctInventoryName; an empty name saves nothing
    let name = match crate::world::inventory::actions::clean_name(&draft.name) {
        Ok(name) => name,
        Err(reason) => {
            tool.status = reason;
            return;
        }
    };
    use aurora_net::inventory::upload;
    let folder = crate::world::inventory::actions::system(&world.inventory, 57).unwrap_or(world.inventory.root);
    let request = uuid::Uuid::new_v4();
    tool.material_uploads.insert(request);
    tool.out.push(aurora_net::NetCommand::UploadAsset {
        request,
        upload: upload::Request {
            kind: upload::Kind::Material,
            folder,
            name,
            description: String::new(),
            permissions: upload::Permissions {
                next_owner: draft.rights.next_owner,
                group: draft.rights.group,
                everyone: draft.rights.everyone,
            },
            expected_cost: 0,
            data: draft.data,
        },
    });
}

/// The land a question asks about is no longer the one selected, or no
/// longer theirs to abandon: the question closes. Aurora's own rule, compared
/// with LLViewerParcelMgr::startDivideLand and startJoinLand of the Second
/// Life viewer (indra/newview/llviewerparcelmgr.cpp), whose questions divide
/// and join the land they were asked for whatever is selected since; nothing
/// is ported from them here.
pub(super) fn land_question_ended(tool: &BuildTool, world: &World, question: &Confirm) -> bool {
    match question {
        Confirm::Divide(land) | Confirm::Join(land) => tool.land.selection_local(world) != Some(*land),
        Confirm::Release(handle, local_id) => super::tools::release_target(tool, world) != Some((*handle, *local_id)),
        _ => false,
    }
}

/// The confirmations, as modal dialogs.
fn confirm(ctx: &egui::Context, p: &Palette, tool: &mut BuildTool, world: &mut World, env: &mut Env) {
    let Some(c) = tool.ui.confirm.clone() else { return };
    if land_question_ended(tool, world, &c) {
        tool.ui.confirm = None;
        return;
    }
    let Some(ok) = confirm_answer(ctx, p, &c, egui::Id::unique("build_confirm")) else {
        return;
    };
    tool.ui.confirm = None;
    if !ok {
        return;
    }
    match c {
        Confirm::Deed(group) => {
            if super::general::can_deed(tool, world, group) {
                tool.deed(world, group);
            }
        }
        Confirm::Divide((handle, west, south, east, north)) => {
            if super::tools::parcel_rights(tool, world).0 {
                tool.send(BuildCmd::ParcelDivide {
                    handle,
                    west,
                    south,
                    east,
                    north,
                });
            }
        }
        Confirm::Join(_) => {
            if let Some(cmd) = tool.land.join_command(world) {
                tool.send(cmd);
            }
        }
        Confirm::Release(handle, local_id) => {
            // (still the parcel shown, and still theirs to abandon: above)
            tool.send(BuildCmd::ParcelRelease { handle, local_id });
            tool.land.selection = None;
            tool.land.parcel = None;
        }
        Confirm::DeleteMedia => tool.delete_media(world, env),
        Confirm::HideWater => {
            // FSPanelFace::onCommitHideWater
            let sel: Vec<(usize, u8)> = tool.sel_te(world);
            tool.edit_faces(world, |f, _, _| {
                f.texture = aurora_prim::te::WATER_EXCLUSION_TEXTURE;
                f.bump_shiny_fullbright &= 0x20;
                f.color[3] = 1.0;
            });
            let puts = sel.into_iter().map(|(i, f)| (i, f, None)).collect();
            tool.legacy_put(world, puts);
        }
        Confirm::Probe => {
            if let Some(idx) = tool.selection.first().and_then(|k| world.objects.index_of(k)) {
                tool.make_probe(world, idx);
                if !tool.ui.probe_warned {
                    tool.status =
                        aurora_i18n::tr!("build-ui-floaters-reflection-probes-can-only-be-selected-when-select-reflection").into();
                    tool.ui.probe_warned = true;
                }
            }
        }
    }
}

impl BuildTool {
    /// "Reset" of the media settings: the selected faces' media
    /// go back each to its own home page
    /// (LLPanelMediaSettingsGeneral::navigateHomeSelectedFace).
    fn media_home(&mut self, world: &World, env: &mut Env) {
        for (idx, face) in self.sel_te(world) {
            let Some(id) = world.objects.get(idx).map(|o| o.full_id) else {
                continue;
            };
            if let Some(m) = env.media.find_mut(&crate::media::MediaKey::Prim { object: id, face }) {
                m.home();
            }
        }
    }

    /// "Display" of the weights (LLSelectMgr::getSelectedObjectRenderCost,
    /// coarse: triangles of the selection's volumes / 10, textures 1 each).
    pub fn render_cost(&self, world: &World) -> u32 {
        let (tris, _) = self.render_info(world);
        let textures: std::collections::HashSet<uuid::Uuid> = self
            .sel_prims(world)
            .into_iter()
            .filter_map(|i| world.objects.get(i)?.te.clone())
            .flat_map(|te| te.faces.iter().map(|f| f.texture).collect::<Vec<_>>())
            .collect();
        (tris / 10) as u32 + textures.len() as u32
    }

    /// Rendering info of the weights floater: triangles and screen area.
    pub fn render_info(&self, world: &World) -> (usize, f32) {
        let mut tris = 0;
        let mut area = 0.0;
        for i in self.sel_prims(world) {
            let Some(o) = world.objects.get(i) else { continue };
            if !o.volume.is_mesh() {
                tris += aurora_prim::volume::num_faces(&o.volume) * 2 * 16;
            }
            if let Some((pos, _, _)) = crate::scene::Scene::object_transform(world, i, std::time::Instant::now(), 0) {
                let d = pos.distance(self.cam.eye).max(0.1);
                let r = o.scale.length() * 0.5 * self.cam.pixel_meter_ratio() / d;
                area += std::f32::consts::PI * r * r;
            }
        }
        (tris, area)
    }
}

/// LLSelectMgr's CannotLink notifications, shared by both editor styles.
pub(super) fn link_error(ctx: &egui::Context, p: &Palette, tool: &mut BuildTool) {
    let Some(message) = tool.ui.link_error.clone() else { return };
    let mut close = ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape));
    crate::ui::widgets::Modal::new(egui::Id::unique("build-link-error")).show(ctx, |ui| {
        ui.set_max_width(340.0);
        ui.label(RichText::new(aurora_i18n::tr!("build-link-error-title")).strong().color(p.ink));
        ui.add_space(4.0);
        ui.label(message);
        ui.add_space(8.0);
        close |= crate::ui::widgets::action_button(
            ui,
            p,
            "check",
            aurora_i18n::tr!("common-ok"),
            crate::ui::widgets::ActionKind::Primary,
            Vec2::new(0.0, 26.0),
        )
        .clicked();
    });
    if close {
        tool.ui.link_error = None;
    }
}

/// The Delete key's question about locked, no copy or others' objects, in
/// the dialog of the menus' Delete. It goes with the build tools.
pub(super) fn object_delete(ctx: &egui::Context, p: &Palette, tool: &mut BuildTool, world: &mut World) {
    if !tool.open {
        tool.ui.object_delete = None;
    }
    let Some(pending) = &tool.ui.object_delete else { return };
    let Some(yes) = crate::ui::context::delete_confirm(ctx, p, &pending.warning.text()) else {
        return;
    };
    if let Some(pending) = tool.ui.object_delete.take()
        && yes
    {
        tool.ui.object_delete = tool.confirm_delete(world, &pending);
    }
}

#[cfg(test)]
mod link_error_tests {
    use super::*;

    #[test]
    fn linking_refusal_is_visible_and_escape_dismisses_only_the_notice() {
        for legacy in [false, true] {
            let context = egui::Context::default();
            let mut tool = BuildTool {
                open: true,
                ..Default::default()
            };
            tool.ui.legacy_window = legacy;
            tool.ui.link_error = Some(aurora_i18n::tr!("build-link-modify").into());
            let palette = crate::theme::Theme::default().palette();
            let mut output = context.run_ui(Default::default(), |ui| link_error(ui.ctx(), &palette, &mut tool));
            // Headless frames have no renderer to consume their texture updates.
            output.textures_delta.clear();
            assert!(tool.ui.link_error.is_some());
            let input = egui::RawInput {
                events: vec![egui::Event::Key {
                    key: egui::Key::Escape,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: egui::Modifiers::NONE,
                }],
                ..Default::default()
            };
            let mut output = context.run_ui(input, |ui| link_error(ui.ctx(), &palette, &mut tool));
            output.textures_delta.clear();
            assert!(tool.ui.link_error.is_none());
            assert!(tool.open, "Escape dismissed the notice, preserving the editor");
        }
    }
}

#[cfg(test)]
mod object_delete_tests {
    use super::*;
    use crate::ui::context::flags::{OBJECT_COPY, OBJECT_MODIFY, OBJECT_MOVE, OBJECT_YOU_OWNER};

    struct Test {
        ctx: egui::Context,
        world: World,
        tool: BuildTool,
        settings: BuildSettings,
        text: String,
    }

    impl Test {
        /// A lone prim of ours, selected in the build tools.
        fn new(locked: bool) -> Self {
            let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
            for event in crate::demo::events().into_iter().chain(crate::demo::selection_cycle_events()) {
                world.apply(event);
            }
            let index = world.objects.index_of_uuid(&crate::demo::action_id(99614)).unwrap();
            let object = world.objects.get_mut(index).unwrap();
            object.update_flags = OBJECT_COPY | OBJECT_MODIFY | OBJECT_YOU_OWNER | if locked { 0 } else { OBJECT_MOVE };
            let selection = vec![object.key];
            let mut tool = BuildTool::default();
            tool.open_build(crate::build::Tool::Edit);
            tool.selection = selection;
            tool.out.clear();
            Self {
                ctx: egui::Context::default(),
                world,
                tool,
                settings: BuildSettings::default(),
                text: "abc".to_owned(),
            }
        }

        /// A frame as the app runs it: the shortcuts, then the windows.
        fn frame(&mut self, keys: impl IntoIterator<Item = egui::Key>, field: bool, other_modal: bool) {
            let events = keys
                .into_iter()
                .map(|key| egui::Event::Key {
                    key,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: egui::Modifiers::NONE,
                })
                .collect();
            let input = egui::RawInput {
                events,
                focused: true,
                ..Default::default()
            };
            let palette = crate::theme::Theme::default().palette();
            let mut output = self.ctx.run_ui(input, |ui| {
                super::super::shortcuts(ui.ctx(), &mut self.tool, &mut self.world, &mut self.settings);
                object_delete(ui.ctx(), &palette, &mut self.tool, &mut self.world);
                if field {
                    let id = egui::Id::unique("delete_text_field");
                    ui.add(egui::TextEdit::singleline(&mut self.text).id(id)).request_focus();
                }
                if other_modal {
                    let _ = crate::ui::context::delete_confirm(ui.ctx(), &palette, "the menu's");
                }
            });
            // Headless frames have no renderer to consume their texture updates.
            output.textures_delta.clear();
        }

        fn deletes(&self) -> usize {
            self.tool
                .out
                .iter()
                .filter(|cmd| matches!(cmd, aurora_net::NetCommand::Build(aurora_net::build::BuildCmd::DeRez { .. })))
                .count()
        }
    }

    /// Issue #6121: the key deleted a locked object at once.
    #[test]
    fn the_delete_key_asks_about_a_locked_object_and_escape_keeps_it() {
        let mut test = Test::new(true);
        test.frame(None, false, false);
        test.frame(Some(egui::Key::Delete), false, false);
        assert!(test.tool.ui.object_delete.is_some());
        // the key again, or held, neither answers nor deletes
        test.frame(Some(egui::Key::Delete), false, false);
        assert!(test.tool.ui.object_delete.is_some());
        assert_eq!(test.deletes(), 0);
        test.frame(Some(egui::Key::Escape), false, false);
        assert!(test.tool.ui.object_delete.is_none());
        assert_eq!(test.deletes(), 0);
        assert_eq!(test.tool.selection.len(), 1);
        assert!(test.tool.open, "Escape answered the question, not the build tools");
    }

    /// After a slow frame both keys come in one: the Escape is not the build
    /// tools' Close. The question has the keys from the next frame on, when
    /// egui knows it as the top modal.
    #[test]
    fn an_escape_in_the_frame_of_the_delete_does_not_close_the_build_tools() {
        let mut test = Test::new(true);
        test.frame(None, false, false);
        test.frame([egui::Key::Delete, egui::Key::Escape], false, false);
        assert!(test.tool.open, "the build tools stay open");
        assert!(test.tool.ui.object_delete.is_some());
        test.frame(Some(egui::Key::Escape), false, false);
        assert!(test.tool.open);
        assert!(test.tool.ui.object_delete.is_none());
        assert_eq!(test.deletes(), 0);
        assert_eq!(test.tool.selection.len(), 1);
    }

    #[test]
    fn the_delete_key_deletes_an_unlocked_object_at_once() {
        let mut test = Test::new(false);
        test.frame(None, false, false);
        test.frame(Some(egui::Key::Delete), false, false);
        assert!(test.tool.ui.object_delete.is_none());
        assert_eq!(test.deletes(), 1);
    }

    #[test]
    fn a_text_field_or_another_question_keeps_the_delete_key() {
        for locked in [false, true] {
            for (field, other_modal) in [(true, false), (false, true)] {
                let mut test = Test::new(locked);
                for key in [None, None, Some(egui::Key::Home), Some(egui::Key::Delete)] {
                    test.frame(key, field, other_modal);
                }
                assert!(test.tool.ui.object_delete.is_none());
                assert_eq!(test.deletes(), 0);
                assert_eq!(test.text, if field { "bc" } else { "abc" });
            }
        }
    }

    #[test]
    fn closing_the_build_tools_drops_the_question() {
        let mut test = Test::new(true);
        test.frame(Some(egui::Key::Delete), false, false);
        assert!(test.tool.ui.object_delete.is_some());
        test.tool.close(&mut test.world, &mut test.settings);
        test.frame(None, false, false);
        assert!(test.tool.ui.object_delete.is_none());
        assert_eq!(test.deletes(), 0);
    }
}

#[cfg(test)]
mod media_settings_tests {
    use super::*;
    use crate::media::entry::{PERM_ANYONE, PERM_OWNER};

    fn flag_media(world: &mut World, idx: usize, has: impl Fn(usize) -> bool) {
        use crate::build::materials::MF_HAS_MEDIA;
        let o = world.objects.get_mut(idx).expect("demo object");
        let mut te = o.te.clone().expect("its faces");
        let faces: &mut Vec<_> = &mut std::sync::Arc::make_mut(&mut te).faces;
        for (face, own) in faces.iter_mut().enumerate() {
            own.media_flags = own.media_flags & !MF_HAS_MEDIA | if has(face) { MF_HAS_MEDIA } else { 0 };
        }
        o.te = Some(te);
    }

    /// The UPDATE of an object replaces the media of all its faces: nothing is
    /// sent from data older than the object's media version, and a face that
    /// lost its media since does not get them back.
    #[test]
    fn faces_not_edited_keep_the_media_the_object_has_now() {
        use crate::build::edits::CapPurpose;
        let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        for event in crate::demo::events().into_iter().chain(crate::demo::face_selection_events(false)) {
            world.apply(event);
        }
        let idx = world.objects.index_of_uuid(&crate::demo::action_id(99620)).unwrap();
        let id = world.objects.get(idx).unwrap().full_id;
        let mut tool = BuildTool::default();
        tool.click_select(&mut world, &crate::build::BuildSettings::default(), Some(idx), false);
        let mut scene = crate::scene::Scene::new(std::env::temp_dir(), world.avatar_lib.clone());
        let mut media = Default::default();
        let mut env = super::super::Env {
            images: &Default::default(),
            media: &mut media,
            scene: &mut scene,
            zoom_fraction: 0.0,
            property_lines: &mut false,
            demo: false,
        };
        let own = page("https://a.example/", false);
        let data = |version| crate::media::entry::ObjectMediaData {
            version,
            faces: vec![Some(own.clone()); 3],
        };
        tool.ui.media_data.insert(id, data(1));
        // faces 0 and 1 have media, and a script changed them since
        flag_media(&mut world, idx, |face| face < 2);
        world.objects.get_mut(idx).unwrap().media_url = "x-mv:0000000004/".into();
        let edit = page("https://b.example/", true);
        tool.out.clear();
        assert!(!tool.set_media(&mut world, &mut env, vec![(idx, 0, Some(edit.clone()))]));
        assert!(!tool.status.is_empty() && tool.out.is_empty(), "nothing is sent");
        // an answer without a version is the object's
        let answer = aurora_llsd::llsd_map! {
            "object_id" => id,
            "object_media_data" => aurora_llsd::Llsd::Array(vec![own.to_llsd(); 3]),
        };
        tool.on_media_reply(&mut world, CapPurpose::MediaGet(id, 4), Ok(answer.clone()));
        assert_eq!(tool.ui.media_data[&id].version, 4);
        assert!(tool.set_media(&mut world, &mut env, vec![(idx, 0, Some(edit.clone()))]));
        let saved = &tool.ui.media_data[&id];
        assert_eq!(saved.version, 5);
        assert_eq!(saved.faces[..3], [Some(edit.clone()), Some(own.clone()), None]);
        // an answer from before the edit does not undo it
        world.objects.get_mut(idx).unwrap().media_url = "x-mv:0000000005/".into();
        tool.on_media_reply(&mut world, CapPurpose::MediaGet(id, 4), Ok(answer.clone()));
        assert_eq!(tool.ui.media_data[&id].faces[0], Some(edit));
        // a refused change is given up, unless a later one took its place
        tool.out.clear();
        tool.on_media_reply(&mut world, CapPurpose::MediaUpdate(id, 4), Err("refused".into()));
        assert!(tool.ui.media_data.contains_key(&id) && tool.out.is_empty());
        tool.on_media_reply(&mut world, CapPurpose::MediaUpdate(id, 5), Err("refused".into()));
        assert_eq!(tool.ui.media_refused, [(id, 5)]);
        assert_eq!(tool.out.len(), 1, "the object's own are asked for");
        tool.on_media_reply(&mut world, CapPurpose::MediaGet(id, 5), Ok(answer));
        assert_eq!(tool.ui.media_data[&id].faces[0], Some(own));
    }

    /// Issue #4030: OK with an empty home page keeps the other settings, as
    /// LLFloaterMediaSettings::apply does.
    #[test]
    fn ok_with_an_empty_home_page_saves_the_settings() {
        let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        for event in crate::demo::events().into_iter().chain(crate::demo::face_selection_events(false)) {
            world.apply(event);
        }
        let idx = world.objects.index_of_uuid(&crate::demo::action_id(99620)).unwrap();
        let id = world.objects.get(idx).unwrap().full_id;
        let mut tool = BuildTool::default();
        tool.click_select(&mut world, &crate::build::BuildSettings::default(), Some(idx), false);
        let mut scene = crate::scene::Scene::new(std::env::temp_dir(), world.avatar_lib.clone());
        let mut media = Default::default();
        let mut env = super::super::Env {
            images: &Default::default(),
            media: &mut media,
            scene: &mut scene,
            zoom_fraction: 0.0,
            property_lines: &mut false,
            demo: false,
        };
        let own = MediaEntry {
            current_url: "https://example.org/".into(),
            ..Default::default()
        };
        let n = tool.num_faces(&world, idx);
        let data = crate::media::entry::ObjectMediaData {
            version: 1,
            faces: vec![Some(own.clone()); n],
        };
        tool.ui.media_data.insert(id, data);
        flag_media(&mut world, idx, |_| true);
        let mut st = MediaSettingsState::default();
        st.follow(vec![(id, 0, Some(own))], true);
        st.entry.perms_interact = PERM_OWNER | PERM_ANYONE;
        st.entry.perms_control = PERM_OWNER | PERM_ANYONE;
        assert!(st.entry.home_url.is_empty());
        tool.out.clear();
        assert!(commit_media_settings(&mut tool, &mut world, &mut env, &st));

        let saved = tool.ui.media_data.get(&id).expect("the media settings are kept");
        let faces: Vec<&MediaEntry> = saved.faces.iter().flatten().collect();
        assert!(!faces.is_empty());
        for face in faces {
            assert_eq!(face.perms_interact, PERM_OWNER | PERM_ANYONE);
            assert_eq!(face.perms_control, PERM_OWNER | PERM_ANYONE);
            assert_eq!(face.current_url, "https://example.org/");
        }
        assert!(
            tool.out.iter().any(|c| matches!(
                c,
                aurora_net::NetCommand::Build(BuildCmd::Cap { cap, body, .. })
                    if cap == "ObjectMedia" && body.get("verb").as_str() == "UPDATE"
            )),
            "the ObjectMedia UPDATE is sent"
        );
    }

    fn page(home: &str, looped: bool) -> MediaEntry {
        MediaEntry {
            home_url: home.into(),
            current_url: format!("{home}now"),
            auto_loop: looped,
            ..Default::default()
        }
    }

    /// Faces with different pages keep them on OK; only what was changed in
    /// the window, or was the same everywhere, is given to all.
    #[test]
    fn what_the_faces_do_not_share_stays_their_own() {
        let id = uuid::Uuid::from_u128(7);
        let mut a = page("https://a.example/", true);
        let mut b = page("https://b.example/", false);
        (a.perms_control, b.perms_control) = (PERM_OWNER, PERM_OWNER | PERM_ANYONE);
        let mut st = MediaSettingsState::default();
        st.follow(vec![(id, 0, Some(a.clone())), (id, 1, Some(b.clone()))], true);
        assert!(st.mixed.home_url && st.mixed.auto_loop && !st.mixed.auto_zoom);
        assert!(st.entry.home_url.is_empty());
        assert_eq!(st.mixed.perms_control, PERM_ANYONE);
        assert_eq!(st.onto(Some(a.clone())), Some(a));
        assert_eq!(st.onto(Some(b.clone())), Some(b.clone()));

        st.entry.auto_zoom = true;
        (st.entry.auto_loop, st.mixed.auto_loop) = (true, false);
        let given = st.onto(Some(b.clone())).expect("a face with media");
        assert!(given.auto_zoom && given.auto_loop);
        assert_eq!((given.home_url, given.current_url), (b.home_url, b.current_url));
    }

    /// Another selection is shown at once, what was typed for the one before
    /// included; the same faces' new media waits for an edit under way.
    #[test]
    fn the_window_follows_the_selected_faces() {
        let (one, two) = (uuid::Uuid::from_u128(1), uuid::Uuid::from_u128(2));
        let mut st = MediaSettingsState::default();
        st.follow(vec![(one, 0, None)], true);
        assert!(st.entry.auto_play && st.entry.auto_scale, "a new media");
        st.follow(vec![(one, 0, Some(page("https://a.example/", false)))], true);
        assert_eq!(st.entry.home_url, "https://a.example/");
        st.entry.home_url = "https://typed.example/".into();
        st.follow(vec![(one, 0, Some(page("https://b.example/", false)))], true);
        assert_eq!(st.entry.home_url, "https://typed.example/");
        st.follow(vec![(two, 0, Some(page("https://c.example/", false)))], true);
        assert_eq!(st.entry.home_url, "https://c.example/");
        // edited before the media came: they replace it, or OK would give
        // the settings of a new media to all
        st.follow(vec![(one, 0, None)], false);
        st.entry.auto_zoom = true;
        st.follow(vec![(one, 0, Some(page("https://a.example/", true)))], true);
        assert!(st.entry.auto_loop && !st.entry.auto_zoom);
        // read again after a change by a script: what was edited stays
        st.entry.auto_zoom = true;
        st.follow(vec![(one, 0, Some(page("https://a.example/", true)))], false);
        st.follow(vec![(one, 0, Some(page("https://b.example/", true)))], true);
        assert!(st.entry.auto_zoom && st.entry.home_url == "https://a.example/");
    }

    /// A page only some of the selected faces have is mixed: OK gives the
    /// others no media, unless a page is typed for all.
    #[test]
    fn faces_without_media_get_some_with_a_page_only() {
        let id = uuid::Uuid::from_u128(7);
        let a = page("https://a.example/", true);
        let mut st = MediaSettingsState::default();
        st.follow(vec![(id, 0, None), (id, 1, Some(a.clone())), (id, 2, None)], true);
        assert!(st.mixed.home_url && st.mixed.auto_loop);
        st.entry.auto_zoom = true;
        assert_eq!(st.onto(None), None);
        assert!(st.onto(Some(a)).is_some_and(|face| face.auto_zoom && face.auto_loop));
        (st.entry.home_url, st.mixed.home_url) = ("https://all.example/".into(), false);
        let given = st.onto(None).expect("a page for all");
        assert!(given.home_url == "https://all.example/" && given.auto_play && !given.auto_loop);
    }
}

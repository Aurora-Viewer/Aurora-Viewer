// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/llagentcamera.cpp, newview/llagentcamera.h,
//   newview/llfloatertools.cpp, newview/llfloatertools.h,
//   newview/llpanelland.cpp, newview/llpanelland.h, llui/llsliderctrl.cpp,
//   llui/llsliderctrl.h, newview/lltoolface.cpp, newview/lltoolface.h,
//   newview/lltoolgrab.cpp, newview/lltoolgrab.h,
//   newview/llviewerparcelmgr.cpp, newview/llviewerparcelmgr.h
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//     with changes by Ansariel Hiller (FS:Ansariel, grass and tree selection
//     from Cinder Roxley, Alchemy viewer, after McCabe Maxsted, InWorldz
//     viewer)
//   newview/qtoolalign.cpp, newview/qtoolalign.h
//     no copyright line in its header: the sources' authors
//     no licence in its header: originally the sources' LICENSE (LGPL 2.1)
//     with changes by Qarl Fizz (Qarl's align tool) and Liny Odell (FS:LO,
//     Firestorm port)
//   newview/skins/default/xui/en/floater_tools.xml
//     Copyright (C) Linden Research, Inc. and The Phoenix Firestorm Project, Inc.
//     originally the sources' LICENSE (LGPL 2.1)
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Top of the build floater: the five tool buttons, the status line and
//! each tool's options (floater_tools.xml, LLFloaterTools::updatePopup),
//! the land tool's parcel section (LLPanelLandInfo) and the selection line
//! (LLFloaterTools::refresh).

use super::common::{check, label, small};
use super::{Confirm, Env, Request};
use crate::build::shapes::{grass_species, shapes, tree_species};
use crate::build::{BuildSettings, BuildTool, EditMode, FocusMode, GrabMode, Mods, Tool};
use crate::theme::Palette;
use crate::ui::widgets::ChoiceList as _;
use crate::world::World;
use aurora_net::build::land_action;
use egui::{RichText, Vec2};

/// "text status": the hint of the current tool (floater.string status_*).
pub fn status_text(tool: &BuildTool, s: &BuildSettings, mods: Mods) -> &'static str {
    match tool.tool {
        Tool::Focus => aurora_i18n::tr!("build-ui-tools-click-and-drag-to-move-the-camera"),
        Tool::Grab => aurora_i18n::tr!("build-ui-tools-drag-to-move-ctrl-to-lift-ctrl-shift-to"),
        Tool::Edit => match tool.effective_mode(mods) {
            EditMode::Rotate => aurora_i18n::tr!("build-ui-tools-drag-the-colored-bands-to-rotate-the-object"),
            EditMode::Stretch => aurora_i18n::tr!("build-ui-tools-click-and-drag-to-stretch-the-selected-side"),
            EditMode::Face => aurora_i18n::tr!("build-ui-tools-click-a-face-to-select-it-shift-add"),
            EditMode::Align => aurora_i18n::tr!("build-ui-tools-click-a-cone-to-align-shift-stack"),
            EditMode::Move if tool.cam.hud.is_some() => aurora_i18n::tr!("build-ui-tools-drag-an-arrow-or-the-plane-handle-to-move"),
            EditMode::Move => aurora_i18n::tr!("build-ui-tools-drag-to-move-shift-drag-to-copy"),
        },
        Tool::Create => aurora_i18n::tr!("build-ui-tools-click-in-the-world-to-build"),
        Tool::Land => {
            if s.land_action > land_action::REVERT {
                aurora_i18n::tr!("build-ui-tools-click-and-drag-to-select-land")
            } else {
                aurora_i18n::tr!("build-ui-tools-click-and-hold-to-edit-land")
            }
        }
    }
}

fn radio(ui: &mut egui::Ui, p: &Palette, on: bool, text: &str) -> bool {
    crate::ui::widgets::radio(ui, p, on, RichText::new(text).size(12.0)).clicked()
}

/// Focus tool (focus_radio_group, slider zoom).
pub fn focus_panel(ui: &mut egui::Ui, p: &Palette, tool: &mut BuildTool, mods: Mods, env: &mut Env) {
    let shown = match (mods.ctrl, mods.shift) {
        (true, true) => FocusMode::Pan,
        (true, false) => FocusMode::Orbit,
        _ => tool.focus_mode,
    };
    ui.horizontal(|ui| {
        if radio(ui, p, shown == FocusMode::Zoom, aurora_i18n::tr!("common-zoom-2")) {
            tool.focus_mode = FocusMode::Zoom;
        }
        // slider zoom: getCameraZoomFraction() * 0.5, 0..0.5
        let mut v = env.zoom_fraction * 0.5;
        let r = ui.add_enabled(
            tool.focus_mode == FocusMode::Zoom,
            egui::Slider::new(&mut v, 0.0..=0.5)
                .custom_parser(super::common::parse_expression)
                .show_value(false),
        );
        // no step, and only the user's own move: egui rounded a value off
        // its 0.01 step at every frame and called it changed, which put the
        // camera back on the slider's notches all through a zoom drag (the
        // human's report of 2026-11-24); LLSliderCtrl::setValue commits
        // nothing either
        if r.changed() && (r.is_pointer_button_down_on() || r.has_focus()) {
            tool.ui.requests.push(Request::ZoomFraction(v * 2.0));
        }
    });
    if radio(
        ui,
        p,
        shown == FocusMode::Orbit,
        aurora_i18n::tr!("build-ui-tools-orbit-camera-ctrl"),
    ) {
        tool.focus_mode = FocusMode::Orbit;
    }
    if radio(
        ui,
        p,
        shown == FocusMode::Pan,
        aurora_i18n::tr!("build-ui-tools-pan-camera-ctrl-shift"),
    ) {
        tool.focus_mode = FocusMode::Pan;
    }
}

/// Grab tool (move_radio_group).
pub fn grab_panel(ui: &mut egui::Ui, p: &Palette, tool: &mut BuildTool, mods: Mods) {
    let shown = tool.effective_grab_mode(mods);
    if radio(ui, p, shown == GrabMode::Move, aurora_i18n::tr!("build-ui-tools-move")) {
        tool.grab_mode = GrabMode::Move;
    }
    if radio(ui, p, shown == GrabMode::Lift, aurora_i18n::tr!("build-ui-tools-lift-ctrl")) {
        tool.grab_mode = GrabMode::Lift;
    }
    if radio(ui, p, shown == GrabMode::Spin, aurora_i18n::tr!("build-ui-tools-rotate-ctrl-shift")) {
        tool.grab_mode = GrabMode::Spin;
    }
}

/// Create tool: the 15 shapes, then the options and tree / grass species,
/// which the caret at the bottom shows or hides as the Legacy style's
/// window does its lower part (kept in the build settings; the window
/// follows, tool_floaters.rs).
/// What a click in the Create panel's grid asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CreateClick {
    /// A shape, `again` when it was the one already chosen.
    Shape { again: bool },
    /// The shape picker's button (Aurora window only).
    Capture,
    /// "Keep creating" just turned on (Aurora window only): Create is put
    /// in use, as the option says (human request, 2026-11-25).
    KeepCreating,
    /// Keyboard-accessible "Create" button: rez the chosen shape in front of
    /// the avatar without needing a mouse click in the world.
    RezHere,
}

fn create_action_button(ui: &mut egui::Ui, p: &Palette, height: f32) -> bool {
    let width = ui.available_width();
    crate::ui::widgets::action_button(
        ui,
        p,
        "wand",
        aurora_i18n::tr!("build-compact-create"),
        crate::ui::widgets::ActionKind::Primary,
        Vec2::new(width, height),
    )
    .clicked()
}

/// The Aurora Create panel, `active` while Create is the tool in use, with
/// the shapes captured from prims and the picker's button (lit while it
/// waits for a world click, `capturing`).
pub fn create_panel(ui: &mut egui::Ui, p: &Palette, s: &mut BuildSettings, active: bool, capturing: bool) -> Option<CreateClick> {
    ui.vertical(|ui| {
        let cell = Vec2::splat((ui.available_width() - 24.0) / 5.0);
        // no "Copy selection" in this window (human request, 2026-11-25):
        // the Legacy style's window keeps it
        s.copy_selection = false;
        let mut picked = create_shapes(ui, p, s, cell, active, Some(capturing));
        ui.add_space(6.0);
        if create_action_button(ui, p, 24.0) {
            picked = Some(CreateClick::RezHere);
        }
        if s.create_options_shown {
            ui.add_space(12.0);
            if create_options(ui, p, s, false) && picked.is_none() {
                picked = Some(CreateClick::KeepCreating);
            }
        }
        ui.add_space(6.0);
        let icon = if s.create_options_shown {
            "caret-up-filled"
        } else {
            "caret-down-filled"
        };
        let response = crate::ui::widgets::action_button(
            ui,
            p,
            icon,
            "",
            crate::ui::widgets::ActionKind::Flat,
            Vec2::new(ui.available_width(), 14.0),
        )
        .on_hover_text(aurora_i18n::tr!("build-create-options-toggle"));
        #[cfg(test)]
        ui.ctx()
            .data_mut(|d| d.insert_temp(egui::Id::unique("build-create-options-toggle"), response.rect));
        if response.clicked() {
            s.create_options_shown = !s.create_options_shown;
        }
        picked
    })
    .inner
}

/// floater_tools.xml: the 5 × 3 shape grid to the left of the rez options.
pub(super) fn create_legacy_panel(ui: &mut egui::Ui, p: &Palette, s: &mut BuildSettings) -> bool {
    let rect = ui.max_rect();
    let middle = rect.left() + rect.width() * 0.5;
    let mut shapes = super::legacy::pane(
        ui,
        egui::Rect::from_min_max(rect.min, egui::pos2(middle - 5.0, rect.bottom())),
        "legacy-create-shapes",
    );
    let cell = Vec2::splat((shapes.available_width() - 24.0) / 5.0);
    create_shapes(&mut shapes, p, s, cell, true, None);
    let mut options = super::legacy::pane(
        ui,
        egui::Rect::from_min_max(egui::pos2(middle + 5.0, rect.top()), rect.max),
        "legacy-create-options",
    );
    create_options(&mut options, p, s, true);
    options.add_space(4.0);
    create_action_button(&mut options, p, 22.0)
}

/// The shape grid. The chosen shape is lit in the accent while Create is
/// the tool in use (`active`), on a dimmer accent otherwise (human request,
/// 2026-11-24). With `captured` (the Aurora window: whether the picker is
/// armed), the shapes captured from prims follow the grass, then the
/// picker's button; a right click removes a captured shape.
fn create_shapes(
    ui: &mut egui::Ui,
    p: &Palette,
    s: &mut BuildSettings,
    cell: Vec2,
    active: bool,
    captured: Option<bool>,
) -> Option<CreateClick> {
    // Five cells a row, placed from this frame's cell size: an egui::Grid
    // keeps its last frame's column widths, and a window narrowed around it
    // was held at its old width (the Create window, 2026-11-24).
    const GAP: f32 = 6.0;
    let fixed = shapes().len() + 2;
    let count = match captured {
        Some(_) => fixed + s.captured_shapes.len() + 1,
        None => fixed,
    };
    let rows = count.div_ceil(5);
    let (block, _) = ui.allocate_exact_size(
        Vec2::new(cell.x * 5.0 + GAP * 4.0, cell.y * rows as f32 + GAP * (rows - 1) as f32),
        egui::Sense::hover(),
    );
    #[cfg(test)]
    ui.ctx().data_mut(|d| d.insert_temp(egui::Id::unique("build-create-shapes"), block));
    let mut picked = None;
    let mut removed = None;
    for i in 0..count {
        let at = block.min + Vec2::new((i % 5) as f32 * (cell.x + GAP), (i / 5) as f32 * (cell.y + GAP));
        let rect = egui::Rect::from_min_size(at, cell);
        if let Some(armed) = captured
            && i == count - 1
        {
            if capture_button(ui, p, s, rect, armed) {
                picked = Some(CreateClick::Capture);
            }
            continue;
        }
        let sel = s.create_shape == i && !s.copy_selection;
        let resp = ui.interact(rect, ui.make_persistent_id(("create_shape", i)), egui::Sense::click());
        let fill = if sel && active {
            p.violet
        } else if sel {
            // chosen, Create not in use
            p.violet.gamma_multiply(0.35)
        } else if resp.hovered() {
            p.raised
        } else {
            p.field
        };
        if sel && !active {
            // under the dim accent, the panel's field
            ui.painter().rect_filled(rect, ui.visuals().window_corner_radius, p.field);
        }
        ui.painter().rect_filled(rect, ui.visuals().window_corner_radius, fill);
        let col = if sel && active { p.on_accent } else { p.ink };
        let name: String = match i {
            i if i < shapes().len() => {
                let sh = &shapes()[i];
                super::shape_preview::paint(ui, rect.shrink(3.0), &sh.params(), sh.rotation(), col);
                sh.name.to_owned()
            }
            i if i == shapes().len() => {
                super::shape_preview::paint_plant(ui, rect.shrink(3.0), true, col);
                aurora_i18n::tr!("build-ui-tools-tree").to_owned()
            }
            i if i == shapes().len() + 1 => {
                super::shape_preview::paint_plant(ui, rect.shrink(3.0), false, col);
                aurora_i18n::tr!("build-ui-tools-grass").to_owned()
            }
            i => {
                let k = i - fixed;
                let params = s.captured_shapes[k].shape.to_params();
                super::shape_preview::paint(ui, rect.shrink(3.0), &params, glam::Quat::IDENTITY, col);
                crate::ui::menu::context_menu(&resp, p, |ui| {
                    if crate::ui::menu::item(ui, p, "trash-filled", aurora_i18n::tr!("build-capture-shape-remove")) {
                        removed = Some(k);
                    }
                });
                let kind = super::object::types()[super::object::ui_from_volume(&params).ty].0;
                aurora_i18n::tr!("build-capture-shape-tooltip", kind = kind)
            }
        };
        crate::ui::widgets::quick_jump_label(ui.ctx(), resp.id, &name);
        if resp.on_hover_text(name).clicked() {
            // LLFloaterTools::setObjectType also unticks "Copy selection"
            s.create_shape = i;
            s.copy_selection = false;
            picked = Some(CreateClick::Shape { again: sel });
        }
    }
    if let Some(k) = removed {
        s.remove_captured(k);
    }
    picked
}

/// The shape picker's cell: lit while it waits for a world click, greyed
/// once `shapes::MAX_CAPTURED` shapes are kept. True when clicked.
fn capture_button(ui: &mut egui::Ui, p: &Palette, s: &BuildSettings, rect: egui::Rect, armed: bool) -> bool {
    let full = s.captured_shapes.len() >= crate::build::shapes::MAX_CAPTURED;
    let sense = if full && !armed {
        egui::Sense::hover()
    } else {
        egui::Sense::click()
    };
    let resp = ui.interact(rect, ui.make_persistent_id("create_shape_capture"), sense);
    #[cfg(test)]
    ui.ctx().data_mut(|d| d.insert_temp(egui::Id::unique("build-create-capture"), rect));
    let fill = if armed {
        p.violet
    } else if resp.hovered() && !full {
        p.raised
    } else {
        p.field
    };
    ui.painter().rect_filled(rect, ui.visuals().window_corner_radius, fill);
    let ink = if armed {
        p.on_accent
    } else if full {
        p.muted_dim
    } else {
        p.ink
    };
    let glyph = egui::Rect::from_center_size(rect.center(), Vec2::splat((rect.width() * 0.45).min(22.0)));
    super::compact::glyph(ui, glyph, "color-picker", ink);
    let tip = if armed {
        aurora_i18n::tr!("build-capture-shape-armed")
    } else if full {
        aurora_i18n::tr!("build-capture-shape-full")
    } else {
        aurora_i18n::tr!("build-capture-shape-button")
    };
    crate::ui::widgets::quick_jump_label(ui.ctx(), resp.id, tip);
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, !full || armed, tip));
    resp.on_hover_text(tip).clicked()
}

/// The Create options. The Legacy style's (`legacy`) are floater_tools.xml's:
/// "Copy selection" with its Center and Rotate. The Aurora window's
/// (human requests, 2026-11-25) have no "Copy selection", and its own
/// placement options for every shape it makes (`BuildSettings::
/// create_centers`); "Copy prim rotation" and "Align to surface" are one
/// or the other. Then whether it opens and closes with the main window
/// (human request, 2026-12-01).
/// True when "Keep creating" was just turned on.
fn create_options(ui: &mut egui::Ui, p: &Palette, s: &mut BuildSettings, legacy: bool) -> bool {
    let mut kept = false;
    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing.y = 2.0;
        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
        let keep = if legacy {
            aurora_i18n::tr!("build-ui-tools-keep-selection-tool")
        } else {
            aurora_i18n::tr!("build-create-keep-creating")
        };
        if let Some(v) = check(ui, p, s.keep_tool, false, keep, true) {
            s.keep_tool = v;
            kept = v;
        }
        if legacy {
            if let Some(v) = check(
                ui,
                p,
                s.copy_selection,
                false,
                aurora_i18n::tr!("build-ui-tools-copy-selection"),
                true,
            ) {
                s.copy_selection = v;
            }
            ui.indent("copy_opts", |ui| {
                if let Some(v) = check(
                    ui,
                    p,
                    s.copy_centers,
                    false,
                    aurora_i18n::tr!("build-ui-tools-center"),
                    s.copy_selection,
                ) {
                    s.copy_centers = v;
                }
                if let Some(v) = check(ui, p, s.copy_rotates, false, aurora_i18n::tr!("common-rotate"), s.copy_selection) {
                    s.copy_rotates = v;
                }
            });
        } else {
            let prim = s.create_volume().is_some();
            if let Some(v) = check(
                ui,
                p,
                s.create_centers,
                false,
                aurora_i18n::tr!("build-create-center-on-prim"),
                prim,
            ) {
                s.create_centers = v;
            }
            if let Some(v) = check(
                ui,
                p,
                s.create_rotates,
                false,
                aurora_i18n::tr!("build-create-copy-prim-rotation"),
                prim,
            ) {
                s.create_rotates = v;
                s.create_aligns &= !v;
            }
            if let Some(v) = check(
                ui,
                p,
                s.create_aligns,
                false,
                aurora_i18n::tr!("build-create-align-to-surface"),
                prim,
            ) {
                s.create_aligns = v;
                s.create_rotates &= !v;
            }
            // the window and the main one (tool_windows.rs), whatever the shape
            let opens = aurora_i18n::tr!("build-create-open-build-too");
            if let Some(v) = check(ui, p, s.create_opens_main, false, opens, true) {
                s.create_opens_main = v;
            }
            let closes = aurora_i18n::tr!("build-create-close-with-build");
            if let Some(v) = check(ui, p, s.create_closes_with_main, false, closes, true) {
                s.create_closes_with_main = v;
            }
        }
        // tree_grass_combo (FIRE-7802)
        let tree = s.create_shape == shapes().len();
        let grass = s.create_shape == shapes().len() + 1;
        let (list, current): (&[&str], &mut String) = if grass {
            (&grass_species(), &mut s.last_grass)
        } else {
            (&tree_species(), &mut s.last_tree)
        };
        ui.add_enabled_ui(tree || grass, |ui| {
            egui::ComboBox::from_id_salt("tree_grass")
                .width(120.0)
                .selected_text(if current.is_empty() {
                    aurora_i18n::tr!("build-ui-tools-random")
                } else {
                    current.as_str()
                })
                .show_choices(ui, |ui| {
                    if crate::ui::widgets::choice_label(ui, current.is_empty(), aurora_i18n::tr!("build-ui-tools-random")).clicked() {
                        current.clear();
                    }
                    for n in list {
                        if crate::ui::widgets::choice_label(ui, current == n, *n).clicked() {
                            *current = (*n).to_owned();
                        }
                    }
                });
        });
    });
    kept
}

/// Land tool: brush radio, size / force, apply.
pub fn land_panel(ui: &mut egui::Ui, p: &Palette, tool: &mut BuildTool, world: &mut World, s: &mut BuildSettings) {
    ui.columns(2, |cols| {
        let ui = &mut cols[0];
        ui.spacing_mut().item_spacing.y = 2.0;
        if radio(
            ui,
            p,
            s.land_action > land_action::REVERT,
            aurora_i18n::tr!("build-ui-tools-select-land"),
        ) {
            s.land_action = 6;
        }
        for (i, n) in crate::build::land::action_names().iter().enumerate() {
            if radio(ui, p, s.land_action as usize == i, n) {
                s.land_action = i as u8;
            }
        }
        let ui = &mut cols[1];
        label(ui, p, aurora_i18n::tr!("build-ui-tools-bulldozer"));
        ui.horizontal(|ui| {
            label(ui, p, aurora_i18n::tr!("build-ui-tools-size"));
            ui.add(
                egui::Slider::new(&mut s.land_brush_size, 1.0..=11.0)
                    .custom_parser(super::common::parse_expression)
                    .show_value(false),
            );
        });
        ui.horizontal(|ui| {
            label(ui, p, aurora_i18n::tr!("build-ui-tools-force"));
            // logarithmic: -1..2 = 0.1..100 (LandBrushForce = 10^v)
            let mut lg = s.land_brush_force.clamp(0.1, 100.0).log10();
            if ui
                .add(
                    egui::Slider::new(&mut lg, -1.0..=2.0)
                        .custom_parser(super::common::parse_expression)
                        .show_value(false),
                )
                .changed()
            {
                s.land_brush_force = 10f32.powf(lg);
            }
        });
        let can_apply = s.land_action <= land_action::REVERT && tool.land.selection.is_some();
        if ui
            .add_enabled(
                can_apply,
                egui::Button::new(RichText::new(aurora_i18n::tr!("common-apply")).size(12.0)),
            )
            .on_hover_text(aurora_i18n::tr!("build-ui-tools-edit-selected-land"))
            .clicked()
        {
            let mut cmds = Vec::new();
            tool.land.apply_to_selection(world, s, &mut cmds);
            for c in cmds {
                tool.send(c);
            }
        }
    });
}

/// "Subdivide" and "Abandon land", asked again when the confirmation is
/// answered: on the parcel selected, or without a selection on the one the
/// avatar stands on. While a selection waits for its parcel, neither: the
/// parcel sent would be the avatar's (LLViewerParcelMgr::startReleaseLand
/// refuses PARCEL_RESULT_NO_DATA, and a selection over several parcels).
/// Only a whole parcel is abandoned: the server takes all of it, whatever
/// part is selected (CannotReleaseLandPartialSelection).
pub(super) fn parcel_rights(tool: &BuildTool, world: &World) -> (bool, bool) {
    let Some((handle, parcel)) = parcel_shown(tool, world) else {
        return (false, false);
    };
    let region = world.regions.get(&handle).and_then(|r| r.info.as_deref());
    let (divide, release) = crate::world::land::panel_rights(parcel, &world.agent_rights(), region);
    let several = parcel.request_result == aurora_net::land::PARCEL_RESULT_MULTIPLE;
    (divide, release && !several && whole_parcel(tool, parcel))
}

/// Whether the land selected is all of `parcel`; nothing selected stands for
/// the parcel under the avatar.
fn whole_parcel(tool: &BuildTool, parcel: &aurora_net::ParcelInfo) -> bool {
    tool.land.selection.is_none() || (tool.land.selection_area() - parcel.area as f32).abs() < 1.0
}

fn parcel_shown<'a>(tool: &'a BuildTool, world: &'a World) -> Option<(u64, &'a std::sync::Arc<aurora_net::ParcelInfo>)> {
    match (&tool.land.parcel, tool.land.selection) {
        (Some((handle, parcel)), Some(_)) => Some((*handle, parcel)),
        (None, Some(_)) => None,
        // (a parcel left from an earlier selection is not taken for one)
        (_, None) => world.main_region.zip(world.parcel.as_ref()),
    }
}

/// The parcel "Abandon land" is for, when the agent may abandon it: its
/// region and local id. The question names no parcel, so it holds for this
/// one alone, and goes away when another takes its place (the avatar walks
/// on, with nothing selected).
pub(super) fn release_target(tool: &BuildTool, world: &World) -> Option<(u64, i32)> {
    let (handle, parcel) = parcel_shown(tool, world)?;
    parcel_rights(tool, world).1.then_some((handle, parcel.local_id))
}

/// The land info panel (LLPanelLandInfo::refresh).
pub fn parcel_panel(
    ui: &mut egui::Ui,
    p: &Palette,
    tool: &mut BuildTool,
    world: &mut World,
    s: &mut BuildSettings,
    property_lines: &mut bool,
) {
    let parcel = tool.land.parcel.clone().map(|(_, pi)| pi).or_else(|| world.parcel.clone());
    let sel_area = tool.land.selection_area();
    super::common::section(ui, p, aurora_i18n::tr!("build-ui-tools-parcel-information"));
    match parcel.as_ref() {
        Some(pi) => {
            let whole = whole_parcel(tool, pi);
            let public = pi.owner_id.is_nil();
            let for_sale = pi.flags & aurora_net::parcel_flags::FOR_SALE != 0;
            if !public && for_sale && whole {
                label(
                    ui,
                    p,
                    &aurora_i18n::tr!(
                        "build-ui-tools-price-l-for-m2",
                        value0 = format!("{}", pi.sale_price),
                        value1 = format!("{}", pi.area)
                    ),
                );
            } else {
                let area = if tool.land.selection.is_some() { sel_area as i32 } else { pi.area };
                label(ui, p, &aurora_i18n::tr!("build-ui-tools-area-m2", area = format!("{}", area)));
            }
        }
        None => {
            label(ui, p, aurora_i18n::tr!("common-no-parcel-selected"));
        }
    }
    if ui
        .add_enabled(
            parcel.is_some(),
            egui::Button::new(RichText::new(aurora_i18n::tr!("common-about-land")).size(12.0)),
        )
        .clicked()
    {
        tool.ui.requests.push(Request::AboutLand);
    }
    if let Some(v) = check(ui, p, *property_lines, false, aurora_i18n::tr!("common-show-boundaries"), true) {
        *property_lines = v;
    }
    if let Some(v) = check(
        ui,
        p,
        s.show_parcel_owners,
        false,
        aurora_i18n::tr!("build-ui-tools-show-owners"),
        true,
    ) {
        s.show_parcel_owners = v;
    }
    if s.show_parcel_owners {
        ui.horizontal_wrapped(|ui| {
            for (c, t) in [
                (p.success, aurora_i18n::tr!("build-ui-tools-yours")),
                (p.teal, aurora_i18n::tr!("build-ui-tools-owner-group")),
                (p.danger, aurora_i18n::tr!("build-ui-tools-owner-others")),
                (p.amber, aurora_i18n::tr!("build-ui-tools-for-sale")),
                (p.violet_light, aurora_i18n::tr!("build-ui-tools-auctions")),
                (p.muted, aurora_i18n::tr!("build-ui-tools-owner-public")),
            ] {
                crate::ui::widgets::status_dot(ui, c);
                small(ui, p, t);
            }
        });
    }
    // who may do what (LLPanelLandInfo::refresh): the owner or the owning
    // group's powers, and the estate's managers
    let (may_divide, may_release) = parcel_rights(tool, world);
    let (mine, can_buy) = match parcel.as_ref() {
        Some(pi) => {
            let mine = pi.owner_id == world.agent_id;
            let for_sale = pi.flags & aurora_net::parcel_flags::FOR_SALE != 0;
            let can_buy = for_sale
                && !mine
                && (pi.sale_price > 0 || !pi.auth_buyer.is_nil())
                && (pi.auth_buyer.is_nil() || pi.auth_buyer == world.agent_id);
            (mine, can_buy || pi.owner_id.is_nil())
        }
        None => (false, false),
    };
    let whole = parcel.as_ref().is_some_and(|pi| (sel_area - pi.area as f32).abs() < 1.0);
    if let Some(message) = tool.land.message() {
        small(ui, p, message);
    }
    super::common::section(ui, p, aurora_i18n::tr!("build-ui-tools-edit-parcel"));
    ui.horizontal(|ui| {
        let divide = may_divide && tool.land.selection.is_some() && !whole;
        if ui
            .add_enabled(
                divide,
                egui::Button::new(RichText::new(aurora_i18n::tr!("common-subdivide")).size(12.0)),
            )
            .clicked()
        {
            tool.ui.confirm = tool.land.selection_local(world).map(Confirm::Divide);
        }
        let join = tool.land.can_join(world);
        if ui
            .add_enabled(join, egui::Button::new(RichText::new(aurora_i18n::tr!("common-join")).size(12.0)))
            .clicked()
            && tool.land.join_command(world).is_some()
        {
            tool.ui.confirm = tool.land.selection_local(world).map(Confirm::Join);
        }
    });
    super::common::section(ui, p, aurora_i18n::tr!("build-ui-tools-transactions"));
    ui.horizontal(|ui| {
        if ui
            .add_enabled(
                can_buy && !mine,
                egui::Button::new(RichText::new(aurora_i18n::tr!("build-ui-tools-buy-land")).size(12.0)),
            )
            .clicked()
        {
            tool.ui.requests.push(Request::BuyLand);
        }
        if ui
            .add_enabled(
                may_release,
                egui::Button::new(RichText::new(aurora_i18n::tr!("common-abandon-land")).size(12.0)),
            )
            .on_disabled_hover_text(aurora_i18n::tr!("build-ui-tools-abandon-whole-parcel"))
            .clicked()
        {
            tool.ui.confirm = release_target(tool, world).map(|(handle, local_id)| Confirm::Release(handle, local_id));
        }
    });
}

impl BuildTool {
    /// LLFloaterTools::setTool.
    pub fn set_tool(&mut self, t: Tool) {
        self.manip.cancel();
        self.land.cancel();
        // the gesture belongs to the tool it started under
        self.press = None;
        self.rect = None;
        self.tool = t;
        // LLToolGrab::handleSelect resets the radio
        if t == Tool::Grab {
            self.grab_mode = GrabMode::Move;
        }
    }

    /// The edit radio: face mode selects prims individually, align whole
    /// linksets (LLToolFace::handleSelect / QToolAlign::handleSelect).
    pub fn set_edit_mode(&mut self, world: &mut World, s: &mut BuildSettings, m: EditMode) {
        let was_face = self.edit_mode == EditMode::Face;
        self.edit_mode = m;
        // Align works on whole linksets: the faces picked in Move, Rotate
        // or Stretch (face_buttons.rs) go with "Select face"
        if (was_face && m != EditMode::Face) || m == EditMode::Align {
            self.faces.clear();
        }
        if m == EditMode::Align && s.edit_linked {
            self.set_edit_linked(world, s, false);
        }
    }

    /// Numeric footer indicators refer to the primary (latest selected) prim.
    pub fn selected_link_number(&self, world: &World) -> Option<usize> {
        let idx = world.objects.index_of(self.selection.first()?)?;
        let o = world.objects.get(idx)?;
        Some(if crate::build::root_of(world, idx) == idx {
            if world.objects.children_of(&o.key).is_empty() { 0 } else { 1 }
        } else {
            let root = crate::build::root_of(world, idx);
            crate::build::family(world, root)
                .iter()
                .position(|&i| i == idx)
                .map(|i| i + 1)
                .unwrap_or(0)
        })
    }

    pub fn selected_face_numbers(&self, world: &World) -> String {
        let Some(idx) = self.selection.first().and_then(|key| world.objects.index_of(key)) else {
            return "—".into();
        };
        let mut faces: Vec<usize> = self.sel_faces(world, idx).into_iter().map(usize::from).collect();
        if faces.is_empty() {
            return "—".into();
        }
        faces.sort_unstable();
        faces.dedup();
        faces.into_iter().map(|n| n.to_string()).collect::<Vec<_>>().join(", ")
    }

    /// The line above the Legacy window's counts: the faces of the one selected
    /// prim under the face tool, else its link number under Edit linked parts.
    /// Port of the link_num_obj_count text of LLFloaterTools::refresh
    /// (indra/newview/llfloatertools.cpp, originally LGPL 2.1).
    pub fn legacy_part_line(&self, world: &World, s: &BuildSettings, mods: Mods) -> Option<String> {
        if self.sel_prims(world).len() != 1 {
            return None;
        }
        if self.tool == Tool::Edit && self.effective_mode(mods) == EditMode::Face {
            let idx = self.selection.first().and_then(|key| world.objects.index_of(key))?;
            let picked = self.faces.get(&world.objects.get(idx)?.key).map(Vec::len);
            let list = if picked.is_none_or(|picked| picked >= self.num_faces(world, idx)) {
                // The LSL constant, untranslated in the Legacy Viewer too.
                "ALL_SIDES".to_string()
            } else {
                self.selected_face_numbers(world)
            };
            return Some(aurora_i18n::tr!("build-ui-tools-faces", list = list));
        }
        if !s.edit_linked {
            return None;
        }
        let n = self.selected_link_number(world)?;
        Some(aurora_i18n::tr!("build-ui-tools-link-number", n = n))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use aurora_net::land::{PARCEL_RESULT_MULTIPLE, PARCEL_RESULT_SUCCESS};
    use std::sync::Arc;

    fn fixture(result: i32) -> (World, BuildTool, BuildSettings) {
        let mut world = World::new(Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        for event in crate::demo::events() {
            world.apply(event);
        }
        world.agent_id = crate::demo::DEMO_AGENT;
        let handle = world.main_region.expect("demo region");
        let off = world.region_offset(handle).expect("region offset").truncate();
        let mut tool = BuildTool::default();
        tool.open_build(Tool::Land);
        tool.land.selection = Some((off + glam::Vec2::new(4.0, 4.0), off + glam::Vec2::new(12.0, 8.0)));
        tool.land.parcel = Some((
            handle,
            Arc::new(aurora_net::ParcelInfo {
                request_result: result,
                owner_id: world.agent_id,
                area: 16384,
                ..Default::default()
            }),
        ));
        (world, tool, BuildSettings::default())
    }

    fn text_rect(shape: &egui::Shape, text: &str) -> Option<egui::Rect> {
        match shape {
            egui::Shape::Text(t) if t.galley.text() == text => Some(egui::Rect::from_min_size(t.pos, t.galley.size())),
            egui::Shape::Vec(shapes) => shapes.iter().find_map(|s| text_rect(s, text)),
            _ => None,
        }
    }

    fn click_join(world: &mut World, tool: &mut BuildTool, settings: &mut BuildSettings) -> bool {
        let ctx = egui::Context::default();
        let p = crate::theme::Theme::default().palette();
        let mut frame = 0;
        let mut show = |events| {
            frame += 1;
            let output = crate::ui::login::test_output(ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(420.0, 720.0))),
                    time: Some(frame as f64 / 60.0),
                    focused: true,
                    events,
                    ..Default::default()
                },
                |ui| {
                    ui.set_width(400.0);
                    parcel_panel(ui, &p, tool, world, settings, &mut false);
                },
            ));
            let button = output
                .shapes
                .iter()
                .find_map(|s| text_rect(&s.shape, aurora_i18n::tr!("common-join")))
                .expect("Join button");
            let feedback = output
                .shapes
                .iter()
                .any(|s| text_rect(&s.shape, aurora_i18n::tr!("build-land-join-select-multiple-parcels")).is_some());
            (button, feedback)
        };
        show(Vec::new());
        let pos = show(Vec::new()).0.center();
        for pressed in [true, false] {
            show(vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                },
            ]);
        }
        show(Vec::new()).1
    }

    #[test]
    fn parcel_join_button_accepts_aggregate_ownership_and_equal_area() {
        let (mut world, mut tool, mut settings) = fixture(PARCEL_RESULT_MULTIPLE);
        for (owner, area) in [
            (uuid::Uuid::nil(), 32),
            (world.agent_id, 32),
            (uuid::Uuid::from_u128(0xABCD), 16384),
        ] {
            let parcel = Arc::make_mut(&mut tool.land.parcel.as_mut().unwrap().1);
            parcel.owner_id = owner;
            parcel.area = area;
            tool.ui.confirm = None;
            assert!(!click_join(&mut world, &mut tool, &mut settings));
            assert!(matches!(tool.ui.confirm, Some(Confirm::Join(_))));
            assert!(tool.out.is_empty(), "joining still requires confirmation");
        }
        // other land selected while the question is asked: it closes
        let question = tool.ui.confirm.take().unwrap();
        let ended = |tool: &BuildTool| super::super::floaters::land_question_ended(tool, &world, &question);
        assert!(!ended(&tool));
        tool.land.selection = tool.land.selection.map(|(a, b)| (a, b + glam::Vec2::splat(4.0)));
        assert!(ended(&tool));
    }

    /// Abandoning takes the parcel selected: not the avatar's while the
    /// selection's is on its way, nor one of several (startReleaseLand).
    #[test]
    fn abandoning_waits_for_the_selected_parcel() {
        let (mut world, mut tool, _) = fixture(PARCEL_RESULT_SUCCESS);
        // the fixture's parcel, all of it, then a part of a larger one
        let area = tool.land.selection_area() as i32;
        Arc::make_mut(&mut tool.land.parcel.as_mut().unwrap().1).area = area;
        assert!(parcel_rights(&tool, &world).1);
        Arc::make_mut(&mut tool.land.parcel.as_mut().unwrap().1).area = area + 16;
        assert!(!parcel_rights(&tool, &world).1, "a part of the parcel");
        assert_eq!(release_target(&tool, &world), None);
        let mine = tool.land.parcel.as_ref().unwrap().1.clone();
        world.parcel = Some(mine);
        // the part of a parcel no longer selected is not its whole
        let kept = tool.land.selection.take();
        Arc::make_mut(world.parcel.as_mut().unwrap()).local_id = 77;
        assert_eq!(release_target(&tool, &world).map(|t| t.1), Some(77), "the avatar's parcel");
        tool.land.selection = kept;
        tool.land.parcel = None;
        assert_eq!(parcel_rights(&tool, &world), (false, false), "the reply is on its way");
        tool.land.selection = None;
        assert!(parcel_rights(&tool, &world).1, "nothing selected: the avatar's parcel");
        let (_, tool, _) = fixture(PARCEL_RESULT_MULTIPLE);
        assert!(!parcel_rights(&tool, &world).1, "several parcels");
    }

    /// Nothing selected: the avatar walks onto another of their parcels
    /// while the question is asked.
    #[test]
    fn abandoning_is_for_the_parcel_asked_about() {
        let (mut world, mut tool, _) = fixture(PARCEL_RESULT_SUCCESS);
        let mut mine = (*tool.land.parcel.take().unwrap().1).clone();
        tool.land.selection = None;
        mine.local_id = 3;
        world.parcel = Some(Arc::new(mine.clone()));
        let asked = release_target(&tool, &world).expect("their parcel");
        assert_eq!(asked.1, 3);
        mine.local_id = 4;
        world.parcel = Some(Arc::new(mine));
        assert!(parcel_rights(&tool, &world).1, "theirs too");
        assert_ne!(release_target(&tool, &world), Some(asked));
    }

    #[test]
    fn parcel_join_button_explains_a_single_parcel_and_waits_for_a_selection_reply() {
        let (mut world, mut tool, mut settings) = fixture(PARCEL_RESULT_SUCCESS);
        assert!(
            click_join(&mut world, &mut tool, &mut settings),
            "the rejection is painted in the parcel panel"
        );
        assert!(tool.ui.confirm.is_none());
        assert_eq!(
            tool.land.take_message().as_deref(),
            Some(aurora_i18n::tr!("build-land-join-select-multiple-parcels"))
        );
        tool.land.parcel = None;
        assert!(!click_join(&mut world, &mut tool, &mut settings));
        assert!(tool.ui.confirm.is_none());
        assert!(tool.land.take_message().is_none(), "pending selection keeps the button disabled");
        assert!(tool.out.is_empty());
    }
}

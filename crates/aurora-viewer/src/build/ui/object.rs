// Original copyright notices of the code this file ports or follows, from the
// Firestorm and Alchemy sources (indra/):
//   [Firestorm] newview/llpanelobject.cpp, newview/llpanelobject.h,
//     llprimitive/llprimitive.h, newview/llselectmgr.cpp,
//     newview/llselectmgr.h, llmath/v3math.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//     with changes by Tonya Souther (FS:TS, attachment position limits), Zi
//     Ree (FS:Zi, attachment spinners), Cinder Roxley (FS:CR, decimal
//     precision) and Dan Threebeards (patch, exact position copy)
//   [Firestorm] newview/skins/default/xui/en/floater_tools.xml
//     Copyright (C) Linden Research, Inc. and The Phoenix Firestorm Project, Inc.
//     originally the sources' LICENSE (LGPL 2.1)
//   [Alchemy] newview/llpanelobject.cpp, newview/llviewerobject.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//     with changes by Kadah Coba (Alchemy commit, worn child spinners)
//   [Alchemy] newview/skins/default/xui/en/floater_tools.xml
//     no copyright line in its header
//     no licence in its header: originally the sources' LICENSE (LGPL 2.1)
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Alchemy's changes to these sources: Copyright (C) Alchemy
// Viewer Project. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Object tab (LLPanelObject, indra/newview/llpanelobject.cpp, Firestorm,
//! originally LGPL 2.1): lock / physical / temporary / phantom, position,
//! size and rotation with copy / paste actions, the prim shape (22
//! types, Firestorm's "Working33" extra paths included) and sculpties.

use super::common::{Edit, check, combo, label, row, spin};
use super::{Env, Request, ShapeClip};
use crate::build::{BuildSettings, BuildTool, EditMode};
use crate::scene::Scene;
use crate::theme::Palette;
use crate::ui::menu;
use crate::world::World;
use aurora_net::build::{perm, perm_field};
use aurora_prim::params::*;
use egui::{Color32, RichText, Vec2};
use glam::Vec3;
use std::time::Instant;

/// FLAGS_USE_PHYSICS / TEMPORARY_ON_REZ / PHANTOM (llprimitive.h).
use crate::build::edits::{FLAGS_PHANTOM, FLAGS_TEMPORARY_ON_REZ, FLAGS_USE_PHYSICS};

/// comboBaseType: (label, path, profile). Index 7 is "Sculptie".
pub fn types() -> [(&'static str, u8, u8); 22] {
    [
        (aurora_i18n::tr!("common-box"), LL_PCODE_PATH_LINE, LL_PCODE_PROFILE_SQUARE),
        (aurora_i18n::tr!("common-cylinder"), LL_PCODE_PATH_LINE, LL_PCODE_PROFILE_CIRCLE),
        (
            aurora_i18n::tr!("build-ui-object-prism"),
            LL_PCODE_PATH_LINE,
            LL_PCODE_PROFILE_EQUALTRI,
        ),
        (
            aurora_i18n::tr!("common-sphere"),
            LL_PCODE_PATH_CIRCLE,
            LL_PCODE_PROFILE_CIRCLE_HALF,
        ),
        (aurora_i18n::tr!("common-torus"), LL_PCODE_PATH_CIRCLE, LL_PCODE_PROFILE_CIRCLE),
        (aurora_i18n::tr!("common-tube"), LL_PCODE_PATH_CIRCLE, LL_PCODE_PROFILE_SQUARE),
        (aurora_i18n::tr!("common-ring"), LL_PCODE_PATH_CIRCLE, LL_PCODE_PROFILE_EQUALTRI),
        (
            aurora_i18n::tr!("build-ui-object-sculptie"),
            LL_PCODE_PATH_CIRCLE,
            LL_PCODE_PROFILE_CIRCLE,
        ),
        (
            aurora_i18n::tr!("build-ui-object-line-half-circle"),
            LL_PCODE_PATH_LINE,
            LL_PCODE_PROFILE_CIRCLE_HALF,
        ),
        (
            aurora_i18n::tr!("build-ui-object-circle-half-circle"),
            LL_PCODE_PATH_CIRCLE,
            LL_PCODE_PROFILE_CIRCLE_HALF,
        ),
        (
            aurora_i18n::tr!("build-ui-object-circle2-square"),
            LL_PCODE_PATH_CIRCLE2,
            LL_PCODE_PROFILE_SQUARE,
        ),
        (
            aurora_i18n::tr!("build-ui-object-circle2-triangle"),
            LL_PCODE_PATH_CIRCLE2,
            LL_PCODE_PROFILE_EQUALTRI,
        ),
        (
            aurora_i18n::tr!("build-ui-object-circle2-circle"),
            LL_PCODE_PATH_CIRCLE2,
            LL_PCODE_PROFILE_CIRCLE,
        ),
        (
            aurora_i18n::tr!("build-ui-object-circle2-half-circle"),
            LL_PCODE_PATH_CIRCLE2,
            LL_PCODE_PROFILE_CIRCLE_HALF,
        ),
        (aurora_i18n::tr!("extra-test-square"), LL_PCODE_PATH_TEST, LL_PCODE_PROFILE_SQUARE),
        (
            aurora_i18n::tr!("extra-test-triangle"),
            LL_PCODE_PATH_TEST,
            LL_PCODE_PROFILE_EQUALTRI,
        ),
        (aurora_i18n::tr!("extra-test-circle"), LL_PCODE_PATH_TEST, LL_PCODE_PROFILE_CIRCLE),
        (
            aurora_i18n::tr!("extra-test-half-circle"),
            LL_PCODE_PATH_TEST,
            LL_PCODE_PROFILE_CIRCLE_HALF,
        ),
        ("33->Circle", LL_PCODE_PATH_CIRCLE_33, LL_PCODE_PROFILE_CIRCLE),
        ("33->Square", LL_PCODE_PATH_CIRCLE_33, LL_PCODE_PROFILE_SQUARE),
        ("33->Triangle", LL_PCODE_PATH_CIRCLE_33, LL_PCODE_PROFILE_ISOTRI),
        ("33->HalfCircle", LL_PCODE_PATH_CIRCLE_33, LL_PCODE_PROFILE_CIRCLE_HALF),
    ]
}
const SCULPTED: usize = 7;

/// "Hollow shape" (hole type bits).
fn holes() -> [(&'static str, u8); 4] {
    [
        (aurora_i18n::tr!("common-default"), LL_PCODE_HOLE_SAME),
        (aurora_i18n::tr!("build-ui-object-circle"), LL_PCODE_HOLE_CIRCLE),
        (aurora_i18n::tr!("build-ui-object-square"), LL_PCODE_HOLE_SQUARE),
        (aurora_i18n::tr!("build-ui-object-triangle"), LL_PCODE_HOLE_TRIANGLE),
    ]
}

/// "Join type" (sculpt stitching): Sphere, Torus, Plane, Cylinder.
fn sculpt_types() -> [(&'static str, u8); 4] {
    [
        (aurora_i18n::tr!("common-sphere"), 1),
        (aurora_i18n::tr!("common-torus"), 2),
        (aurora_i18n::tr!("build-ui-object-plane"), 3),
        (aurora_i18n::tr!("common-cylinder"), 4),
    ]
}

/// Sphere, torus, tube, ring: the "cut" is the path (T) cut there.
fn circular_basic(ty: usize) -> bool {
    matches!(ty, 3..=6)
}

/// Box, cylinder, prism: top size = 1 - ratio.
fn linear_basic(ty: usize) -> bool {
    ty <= 2
}

/// LLPanelObject::getState type detection.
pub fn detect_type(v: &VolumeParams) -> usize {
    if v.sculpt.is_some() {
        return SCULPTED;
    }
    let profile = v.profile.curve_type & LL_PCODE_PROFILE_MASK;
    let path = v.path.curve_type;
    if path == LL_PCODE_PATH_LINE || path == LL_PCODE_PATH_FLEXIBLE {
        return match profile {
            LL_PCODE_PROFILE_CIRCLE => 1,
            LL_PCODE_PROFILE_SQUARE => 0,
            LL_PCODE_PROFILE_ISOTRI | LL_PCODE_PROFILE_EQUALTRI | LL_PCODE_PROFILE_RIGHTTRI => 2,
            LL_PCODE_PROFILE_CIRCLE_HALF if path == LL_PCODE_PATH_LINE => 8,
            _ => 1,
        };
    }
    if path == LL_PCODE_PATH_CIRCLE {
        return match profile {
            LL_PCODE_PROFILE_CIRCLE if v.path.scale[1] > 0.75 => 3,
            LL_PCODE_PROFILE_CIRCLE => 4,
            LL_PCODE_PROFILE_CIRCLE_HALF => 3,
            LL_PCODE_PROFILE_EQUALTRI => 6,
            LL_PCODE_PROFILE_SQUARE if v.path.scale[1] <= 0.75 => 5,
            _ => 0,
        };
    }
    if path == LL_PCODE_PATH_CIRCLE2 && profile == LL_PCODE_PROFILE_CIRCLE {
        return 3;
    }
    types()
        .iter()
        .enumerate()
        .skip(8)
        .find(|(_, (_, pa, pr))| *pa == path && *pr == profile)
        .map(|(i, _)| i)
        .unwrap_or(0)
}

/// The shape as the panel shows it (LLPanelObject::getState).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ShapeUi {
    pub ty: usize,
    pub hole: u8,
    pub cut: (f32, f32),
    /// Percent.
    pub hollow: f32,
    pub skew: f32,
    /// Degrees.
    pub twist: (f32, f32),
    /// "Bevel" / "Hole size".
    pub top_size: [f32; 2],
    pub shear: [f32; 2],
    pub adv_cut: (f32, f32),
    pub taper: [f32; 2],
    pub radius: f32,
    pub revolutions: f32,
}

fn twist_scale(path: u8) -> f32 {
    if path == LL_PCODE_PATH_LINE || path == LL_PCODE_PATH_FLEXIBLE {
        180.0
    } else {
        360.0
    }
}

pub fn ui_from_volume(v: &VolumeParams) -> ShapeUi {
    let ty = detect_type(v);
    let (cut, adv_cut) = if circular_basic(ty) {
        ((v.path.begin, v.path.end), (v.profile.begin, v.profile.end))
    } else {
        ((v.profile.begin, v.profile.end), (v.path.begin, v.path.end))
    };
    let k = twist_scale(v.path.curve_type);
    let top_size = if linear_basic(ty) {
        [1.0 - v.path.scale[0], 1.0 - v.path.scale[1]]
    } else {
        v.path.scale
    };
    ShapeUi {
        ty,
        hole: v.profile.curve_type & LL_PCODE_HOLE_MASK,
        cut,
        hollow: v.profile.hollow * 100.0,
        skew: v.path.skew,
        twist: (v.path.twist_begin * k, v.path.twist_end * k),
        top_size,
        shear: v.path.shear,
        adv_cut,
        taper: v.path.taper,
        radius: v.path.radius_offset,
        revolutions: v.path.revolutions,
    }
}

/// LLPanelObject::getVolumeParams: the panel's values as volume
/// parameters. `prev_ty`: the type the values were shown for (the top size
/// is converted with it), `flexible`: a line path stays flexible.
pub fn volume_from_ui(u: &ShapeUi, prev_ty: usize, flexible: bool) -> VolumeParams {
    let mut v = VolumeParams::default();
    let (_, mut path, profile) = types()[u.ty.min(types().len() - 1)];
    if path == LL_PCODE_PATH_LINE && flexible {
        path = LL_PCODE_PATH_FLEXIBLE;
    }
    v.profile.curve_type = profile | u.hole;
    v.path.curve_type = path;
    if u.ty == SCULPTED {
        // forced values of a sculpted prim
        v.profile.begin = 0.0;
        v.profile.end = 1.0;
        v.path.begin = 0.0;
        v.path.end = 1.0;
        v.path.scale = [1.0, 0.5];
        v.path.revolutions = 1.0;
        v.constrain();
        return v;
    }
    // cut begin is at least OBJECT_MIN_CUT_INC below the end
    let fix = |(b, e): (f32, f32)| (b.min(e - 0.02).max(0.0), e);
    let (cut, adv) = (fix(u.cut), fix(u.adv_cut));
    if circular_basic(u.ty) {
        (v.path.begin, v.path.end) = cut;
        (v.profile.begin, v.profile.end) = adv;
    } else {
        (v.profile.begin, v.profile.end) = cut;
        (v.path.begin, v.path.end) = adv;
    }
    v.profile.hollow = (u.hollow / 100.0).clamp(0.0, 0.99);
    let k = twist_scale(path);
    v.path.twist_begin = u.twist.0 / k;
    v.path.twist_end = u.twist.1 / k;
    v.path.scale = if linear_basic(prev_ty) {
        [1.0 - u.top_size[0], 1.0 - u.top_size[1]]
    } else {
        u.top_size
    };
    v.path.skew = u.skew;
    v.path.taper = u.taper;
    v.path.radius_offset = u.radius;
    v.path.revolutions = u.revolutions;
    v.path.shear = u.shear;
    v.constrain();
    v
}

/// "<x, y, z>" with the decimal precision (LLPanelObject::onCopyPos...).
pub fn vector_text(v: Vec3, decimals: usize) -> String {
    format!("<{:.*}, {:.*}, {:.*}>", decimals, v.x, decimals, v.y, decimals, v.z)
}

/// sscanf("<%f, %f, %f>"): exactly three numbers, all finite. sscanf takes
/// "inf" and "nan" too; refusing them keeps a NaN out of the object.
pub fn parse_vector(t: &str) -> Option<Vec3> {
    let t = t.trim().trim_start_matches('<').trim_end_matches('>');
    let parts: Vec<f32> = t.split(',').map(|x| x.trim().parse::<f32>()).collect::<Result<_, _>>().ok()?;
    (parts.len() == 3 && parts.iter().all(|v| v.is_finite())).then(|| Vec3::new(parts[0], parts[1], parts[2]))
}

/// System clipboard paste uses the same icon as the other paste menus.
const PASTE: &str = "clipboard-text-filled";
const PASTE_STORED: &str = "clipboard-data-filled";

#[allow(clippy::too_many_arguments)]
fn vec_block(
    ui: &mut egui::Ui,
    p: &Palette,
    tool: &mut BuildTool,
    which: usize,
    title: &str,
    v: &mut [f32; 3],
    increment: f32,
    range: [std::ops::RangeInclusive<f32>; 3],
    decimals: usize,
    enabled: bool,
    mixed: [bool; 3],
    collapse: Option<&mut bool>,
    inline: bool,
    vertical: bool,
) -> (Edit, Option<Vec3>, bool) {
    if super::legacy::active(ui) {
        return legacy_vec_block(ui, p, tool, which, title, v, increment, range, decimals, enabled, mixed);
    }
    let mut e = Edit::default();
    let mut paste = None;
    let mut copy = false;
    let spacing = ui.spacing().item_spacing.y;
    ui.spacing_mut().item_spacing.y = 2.0;
    let vector_name = [
        aurora_i18n::tr!("build-compact-position"),
        aurora_i18n::tr!("build-compact-size"),
        aurora_i18n::tr!("build-compact-rotation"),
    ][which];
    // Three cells cut out of one row: equal widths from edge to edge and one
    // baseline, whatever the length of the values; or, `vertical`, one under
    // the other at the whole width.
    const GAP: f32 = 6.0;
    const ROW_GAP: f32 = 3.0;
    const HEIGHT: f32 = 28.0;
    const MARK: f32 = 2.0;
    const LETTER: f32 = super::common::SMALL;
    // LLPanelObject::onCopyPos/Size/Rot and onPastePosClip/SizeClip/RotClip
    // (indra/newview/llpanelobject.cpp) keep internal and system pastes separate.
    let mut buttons = |ui: &mut egui::Ui| {
        super::compact::actions(ui, |ui| {
            let system = super::compact::icon_button(ui, p, PASTE, aurora_i18n::tr!("build-compact-paste-system"), enabled);
            #[cfg(test)]
            ui.ctx()
                .data_mut(|d| d.insert_temp(egui::Id::unique(("vector-system-paste", which)), system.rect));
            if system.clicked() {
                tool.ui.requests.push(Request::PasteVector(which));
            }
            let stored = super::compact::icon_button(
                ui,
                p,
                PASTE_STORED,
                aurora_i18n::tr!("build-compact-paste-vector"),
                enabled && tool.ui.vec_clipboard[which].is_some(),
            );
            #[cfg(test)]
            ui.ctx()
                .data_mut(|d| d.insert_temp(egui::Id::unique(("vector-stored-paste", which)), stored.rect));
            if stored.clicked() {
                paste = tool.ui.vec_clipboard[which];
            }
            let copy_button = super::compact::icon_button(
                ui,
                p,
                "copy-filled",
                &aurora_i18n::tr!("build-ui-object-copy", n = vector_name),
                enabled,
            );
            #[cfg(test)]
            ui.ctx()
                .data_mut(|d| d.insert_temp(egui::Id::unique(("vector-copy", which)), copy_button.rect));
            if copy_button.clicked() {
                copy = true;
            }
        });
    };
    let mut cells = |ui: &mut egui::Ui, row_width: f32| {
        ui.add_enabled_ui(enabled, |ui| {
            let height = if vertical { 3.0 * HEIGHT + 2.0 * ROW_GAP } else { HEIGHT };
            let (rect, _) = ui.allocate_exact_size(egui::vec2(row_width, height), egui::Sense::hover());
            let width = if vertical {
                rect.width()
            } else {
                ((rect.width() - 2.0 * GAP) / 3.0).max(40.0)
            };
            let radius = ui.visuals().window_corner_radius;
            for (axis, value) in v.iter_mut().enumerate() {
                let min = if vertical {
                    egui::pos2(rect.left(), rect.top() + axis as f32 * (HEIGHT + ROW_GAP))
                } else {
                    egui::pos2(rect.left() + axis as f32 * (width + GAP), rect.top())
                };
                let cell = egui::Rect::from_min_size(min, egui::vec2(width, HEIGHT));
                let color = crate::build::draw::axis_color(p, axis);
                ui.painter()
                    .rect(cell, radius, p.field, egui::Stroke::new(1.0, p.raised), egui::StrokeKind::Inside);
                // axis mark on the left edge, in the color of the manipulator's axis
                ui.painter().rect_filled(
                    egui::Rect::from_min_size(cell.min, egui::vec2(MARK, HEIGHT)),
                    egui::CornerRadius {
                        nw: radius.nw,
                        sw: radius.sw,
                        ne: 0,
                        se: 0,
                    },
                    color,
                );
                let inner = egui::Rect::from_min_max(
                    egui::pos2(cell.left() + MARK + 5.0, cell.top() + 1.0),
                    egui::pos2(cell.right() - 2.0, cell.bottom() - 1.0),
                );
                ui.scope_builder(
                    egui::UiBuilder::new()
                        .max_rect(inner)
                        .layout(egui::Layout::left_to_right(egui::Align::Center)),
                    |ui| {
                        ui.spacing_mut().item_spacing.x = 2.0;
                        ui.spacing_mut().interact_size.y = 23.0;
                        ui.spacing_mut().button_padding.y = 3.0;
                        // the value sits in the cell itself: no second face under it
                        let widgets = &mut ui.visuals_mut().widgets;
                        widgets.inactive.weak_bg_fill = Color32::TRANSPARENT;
                        widgets.inactive.bg_stroke = egui::Stroke::NONE;
                        widgets.hovered.bg_stroke = egui::Stroke::NONE;
                        widgets.active.bg_stroke = egui::Stroke::NONE;
                        // The letter is smaller than the value: the row would
                        // level their tops. Lowered by half the difference of
                        // their capital heights (about 0.7 em), it sits on the
                        // middle of the digits.
                        let value_size = egui::TextStyle::Button.resolve(ui.style()).size;
                        let galley =
                            ui.painter()
                                .layout_no_wrap(["X", "Y", "Z"][axis].to_owned(), egui::FontId::proportional(LETTER), color);
                        let (letter, _) = ui.allocate_exact_size(galley.size(), egui::Sense::hover());
                        let drop = 0.35 * (value_size - LETTER).max(0.0);
                        ui.painter().galley(letter.min + egui::vec2(0.0, drop), galley, color);
                        e = e.or(super::common::transform_spin(
                            ui,
                            value,
                            increment,
                            range[axis].clone(),
                            decimals,
                            (inner.right() - letter.right() - 2.0).max(20.0),
                            mixed[axis],
                            if which == 2 { 1 } else { 3 },
                        ));
                    },
                );
            }
        })
    };
    let row = if inline {
        // title | values | buttons: the title column fits the longest of
        // the three titles, so the values line up from one vector to the next
        let title_width = [
            aurora_i18n::tr!("build-compact-position"),
            aurora_i18n::tr!("build-compact-size"),
            aurora_i18n::tr!("build-compact-rotation"),
        ]
        .iter()
        .map(|text| {
            ui.painter()
                .layout_no_wrap((*text).to_owned(), egui::FontId::proportional(super::common::BODY), p.muted)
                .size()
                .x
        })
        .fold(0.0_f32, f32::max)
            + 8.0;
        ui.horizontal(|ui| {
            let (label, _) = ui.allocate_exact_size(egui::vec2(title_width, HEIGHT), egui::Sense::hover());
            ui.painter().text(
                egui::pos2(label.left(), label.center().y),
                egui::Align2::LEFT_CENTER,
                title,
                egui::FontId::proportional(super::common::BODY),
                p.muted,
            );
            // the three buttons of the vector (22 wide, 2 apart) after a gap
            let width = (ui.available_width() - 3.0 * 22.0 - 2.0 * 2.0 - GAP).max(3.0 * 40.0 + 2.0 * GAP);
            let row = cells(ui, width);
            ui.add_space(GAP - ui.spacing().item_spacing.x);
            buttons(ui);
            row
        })
        .inner
    } else {
        ui.horizontal(|ui| {
            ui.label(RichText::new(title).size(super::common::BODY).color(p.muted));
            if let Some(expanded) = collapse {
                // a wide target, centred over the values
                const FOLD: egui::Vec2 = egui::vec2(64.0, 24.0);
                ui.add_space((ui.max_rect().center().x - ui.cursor().min.x - FOLD.x / 2.0).max(3.0));
                if super::compact::icon_button_sized(ui, p, "caret-down-filled", aurora_i18n::tr!("build-layout-transform"), true, FOLD)
                    .clicked()
                {
                    *expanded = false;
                }
            }
            buttons(ui);
        });
        let width = ui.available_width();
        cells(ui, width)
    };
    #[cfg(test)]
    ui.ctx()
        .data_mut(|data| data.insert_temp(egui::Id::unique(("build-vector-fields", which)), row.response.rect));
    // The row menu also accepts vectors from the system clipboard.
    menu::context_menu(&row.response, p, |ui| {
        if menu::item_if(ui, p, "copy-filled", aurora_i18n::tr!("build-compact-copy-vector"), enabled) {
            copy = true;
        }
        let stored = enabled && tool.ui.vec_clipboard[which].is_some();
        if menu::item_if(ui, p, PASTE_STORED, aurora_i18n::tr!("build-compact-paste-vector"), stored) {
            paste = tool.ui.vec_clipboard[which];
        }
        if menu::item_if(ui, p, PASTE, aurora_i18n::tr!("build-compact-paste-system"), enabled) {
            tool.ui.requests.push(Request::PasteVector(which));
        }
    });
    ui.add_space(3.0);
    ui.spacing_mut().item_spacing.y = spacing;
    (e, paste, copy)
}

#[allow(clippy::too_many_arguments)]
fn legacy_vec_block(
    ui: &mut egui::Ui,
    p: &Palette,
    tool: &mut BuildTool,
    which: usize,
    title: &str,
    values: &mut [f32; 3],
    increment: f32,
    ranges: [std::ops::RangeInclusive<f32>; 3],
    decimals: usize,
    enabled: bool,
    mixed: [bool; 3],
) -> (Edit, Option<Vec3>, bool) {
    let mut edit = Edit::default();
    let mut paste = None;
    let mut copy = false;
    let caption = match which {
        0 => aurora_i18n::tr!("build-ui-object-position-meters"),
        1 => aurora_i18n::tr!("build-ui-object-size-meters"),
        _ => aurora_i18n::tr!("build-ui-object-rotation-degrees"),
    };
    super::common::label(ui, p, caption);
    ui.add_enabled_ui(enabled, |ui| {
        for (axis, (value, range)) in values.iter_mut().zip(ranges).enumerate() {
            let row = ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                ui.add_sized(
                    [11.0, 20.0],
                    egui::Label::new(
                        RichText::new(["X", "Y", "Z"][axis])
                            .size(11.0)
                            .color(crate::build::draw::axis_color(p, axis)),
                    ),
                );
                let width = (ui.available_width() - 23.0).max(45.0);
                edit = edit.or(super::common::transform_spin(
                    ui,
                    value,
                    increment,
                    range,
                    decimals,
                    width,
                    mixed[axis],
                    if which == 2 { 1 } else { 3 },
                ));
                let (label, hint, active) = match axis {
                    0 => (
                        aurora_i18n::tr!("build-legacy-vector-copy"),
                        aurora_i18n::tr!("build-ui-object-copy", n = title),
                        true,
                    ),
                    1 => (
                        aurora_i18n::tr!("build-legacy-vector-paste"),
                        aurora_i18n::tr!("build-ui-object-paste", n = title),
                        tool.ui.vec_clipboard[which].is_some(),
                    ),
                    _ => (
                        aurora_i18n::tr!("build-legacy-vector-system"),
                        aurora_i18n::tr!("build-compact-paste-system").to_owned(),
                        true,
                    ),
                };
                // Not a Tab stop, so that Tab goes from X to Y to Z: the copy and
                // paste buttons of Firestorm (copy_pos_btn, paste_pos_btn...) and
                // Alchemy (copy_position_btn, paste_position_btn...) set
                // tab_stop="false" (floater_tools.xml). Without it the next value
                // typed after Tab landed on this button and was lost (#6641).
                if ui
                    .add_enabled(
                        active,
                        egui::Button::new(label).min_size(egui::vec2(20.0, 20.0)).sense(egui::Sense::CLICK),
                    )
                    .on_hover_text(hint)
                    .clicked()
                {
                    match axis {
                        0 => copy = true,
                        1 => paste = tool.ui.vec_clipboard[which],
                        _ => tool.ui.requests.push(Request::PasteVector(which)),
                    }
                }
            });
            #[cfg(test)]
            ui.ctx()
                .data_mut(|d| d.insert_temp(egui::Id::unique(("legacy-vector-row", which, axis)), row.response.rect));
            #[cfg(not(test))]
            let _ = row;
        }
    });
    ui.add_space(5.0);
    (edit, paste, copy)
}

/// How the Position / Size / Rotation block is laid out: each vector's
/// title over its values, one value under the other below its title (a
/// narrow window), one line per vector (title, values, buttons), or the
/// three vectors on a single line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TransformArrange {
    Stacked,
    Vertical,
    Lines,
    Single,
}

impl TransformArrange {
    /// The block in a window of its own: the wider, the fewer lines.
    pub fn for_width(width: f32) -> Self {
        if width >= 1100.0 {
            Self::Single
        } else if width >= 500.0 {
            Self::Lines
        } else if width >= 250.0 {
            Self::Stacked
        } else {
            Self::Vertical
        }
    }
}

pub fn show_transform(
    ui: &mut egui::Ui,
    p: &Palette,
    tool: &mut BuildTool,
    world: &mut World,
    s: &mut BuildSettings,
    mods: crate::build::Mods,
) {
    show_transform_arranged(ui, p, tool, world, s, mods, TransformArrange::Stacked, true);
}

/// The block laid out as `arrange` says; `foldable` shows its fold arrow
/// (the build window's block, not the detached one).
#[allow(clippy::too_many_arguments)]
pub fn show_transform_arranged(
    ui: &mut egui::Ui,
    p: &Palette,
    tool: &mut BuildTool,
    world: &mut World,
    s: &mut BuildSettings,
    _mods: crate::build::Mods,
    arrange: TransformArrange,
    foldable: bool,
) {
    let Some(key) = tool.selection.first().copied() else { return };
    let Some(idx) = world.objects.index_of(&key) else { return };
    let now = Instant::now();
    let Some((wp, wr, hud)) = Scene::object_transform(world, idx, now, 0) else {
        return;
    };
    // what we wear is shown relative to its attachment point, body or HUD
    // (LLPanelObject::getState, isAttachment)
    let local = crate::build::select_type(world, idx) != crate::build::SelectType::World;
    let reach = if hud { 64.0 } else { crate::build::MAX_ATTACHMENT_DIST };
    let Some(off) = world.region_offset(key.region) else { return };
    let Some(o) = world.objects.get(idx) else { return };
    // a worn child too: relative to the attachment point, not to its root
    let (local_pos, local_rot) = crate::build::worn_edit_values(world, idx).unwrap_or((o.position, o.rotation));
    let scale = o.scale;
    let decimals = s.decimal_precision.min(7) as usize;

    let mixed = mixed_vectors(tool, world, s);
    // LLSelectMgr::selectGetEditMoveLinksetPermissions and
    // LLPanelObject::getState (indra/newview/llselectmgr.cpp, llpanelobject.cpp)
    // require the complete selection's properties and operation rights.
    let known = tool.selection.iter().all(|key| {
        world
            .objects
            .index_of(key)
            .and_then(|idx| world.objects.get(idx))
            .is_some_and(|o| tool.props.get(&o.full_id).is_some_and(|props| props.full))
    });
    let can_move = known && crate::build::manip::can_transform_selection(world, &tool.selection, s.edit_linked, EditMode::Move);
    let can_scale = known && crate::build::manip::can_transform_selection(world, &tool.selection, s.edit_linked, EditMode::Stretch);
    // LLPanelObject::getState: LLQuaternion::getEulerAngles (#4890), the
    // angles last typed kept while they still make this rotation (#6659)
    let kept = tool.ui.kept_rotation.filter(|(id, _)| *id == o.full_id).map(|(_, d)| d);
    // the root's rotation under a linked part's, in the space shown
    let root = crate::build::root_of(world, idx);
    let parent = if root == idx {
        None
    } else if local {
        world.objects.get(root).map(|r| r.rotation)
    } else {
        crate::build::edit_parent(world, idx, now).map(|(_, r)| r)
    };
    let mut rot = crate::build::geom::euler_degrees_kept(if local { local_rot } else { wr }, parent.unwrap_or(glam::Quat::IDENTITY), kept);
    let mut pos = if local { local_pos } else { wp - off }.to_array();
    let region = world
        .regions
        .get(&key.region)
        .map(|r| (r.heightmap.size_x as f32, r.heightmap.size_y as f32))
        .unwrap_or((256.0, 256.0));
    // A single line: three slots side by side, one vector in each.
    const SLOT_GAP: f32 = 14.0;
    let line = (arrange == TransformArrange::Single).then(|| {
        ui.allocate_exact_size(egui::vec2(ui.available_width(), 31.0), egui::Sense::hover())
            .0
    });
    let inline = matches!(arrange, TransformArrange::Lines | TransformArrange::Single);
    let vertical = arrange == TransformArrange::Vertical;
    let slot = |ui: &mut egui::Ui, which: usize| {
        line.map(|line| {
            let width = (line.width() - 2.0 * SLOT_GAP) / 3.0;
            ui.new_child(
                egui::UiBuilder::new()
                    .id_salt(("transform-slot", which))
                    .max_rect(egui::Rect::from_min_size(
                        egui::pos2(line.left() + which as f32 * (width + SLOT_GAP), line.top()),
                        egui::vec2(width, line.height()),
                    ))
                    .layout(egui::Layout::top_down(egui::Align::Min)),
            )
        })
    };
    let mut slot_ui = slot(ui, 0);
    let (e, paste, copy) = vec_block(
        slot_ui.as_mut().unwrap_or(&mut *ui),
        p,
        tool,
        0,
        aurora_i18n::tr!("build-compact-position"),
        &mut pos,
        0.01,
        if local {
            [-reach..=reach, -reach..=reach, -reach..=reach]
        } else {
            [0.0..=region.0, 0.0..=region.1, 0.0..=world.max_object_height()]
        },
        decimals,
        can_move,
        mixed[0],
        (!s.legacy_window && foldable && !inline).then_some(&mut s.transform_expanded),
        inline,
        vertical,
    );
    if copy {
        copy_vector(ui, tool, 0, Vec3::from_array(pos), decimals);
    }
    if let Some(v) = paste {
        tool.set_transform(world, s, Some(pasted_position(world, idx, v)), None, None, true);
    } else if e.changed {
        tool.set_transform(world, s, Some(Vec3::from_array(pos)), None, None, e.commit);
    }
    let mut size = scale.to_array();
    let limits = world.prim_limits();
    let mut slot_ui = slot(ui, 1);
    let (e, paste, copy) = vec_block(
        slot_ui.as_mut().unwrap_or(&mut *ui),
        p,
        tool,
        1,
        aurora_i18n::tr!("build-compact-size"),
        &mut size,
        0.01,
        [limits.min..=limits.max, limits.min..=limits.max, limits.min..=limits.max],
        decimals,
        can_scale,
        mixed[1],
        None,
        inline,
        vertical,
    );
    if copy {
        copy_vector(ui, tool, 1, Vec3::from_array(size), decimals);
    }
    if let Some(v) = paste {
        tool.set_transform(world, s, None, Some(v), None, true);
    } else if e.changed {
        tool.set_transform(world, s, None, Some(Vec3::from_array(size)), None, e.commit);
    }
    let mut slot_ui = slot(ui, 2);
    let (e, paste, copy) = vec_block(
        slot_ui.as_mut().unwrap_or(&mut *ui),
        p,
        tool,
        2,
        aurora_i18n::tr!("build-compact-rotation"),
        &mut rot,
        1.0,
        [-9999.0..=9999.0, -9999.0..=9999.0, -9999.0..=9999.0],
        decimals,
        can_move,
        mixed[2],
        None,
        inline,
        vertical,
    );
    if copy {
        copy_vector(ui, tool, 2, Vec3::from_array(rot), decimals);
    }
    // LLPanelObject::sendRotation: rounded to 0.05°, then
    // LLQuaternion::setQuat (#4890)
    if let Some(v) = paste {
        tool.set_typed_rotation(world, s, v, true);
    } else if e.changed {
        tool.set_typed_rotation(world, s, Vec3::from_array(rot), e.commit);
    }
}

pub fn show_flags(ui: &mut egui::Ui, p: &Palette, tool: &mut BuildTool, world: &mut World) {
    let Some(key) = tool.selection.first().copied() else { return };
    let Some(idx) = world.objects.index_of(&key) else { return };
    let Some(o) = world.objects.get(idx) else { return };
    let (flags, is_root, full_id, flexible) = (o.update_flags, o.parent_id == 0, o.full_id, o.has_flexible_path());
    let editable = tool.can_modify(world, idx);
    let self_owned = tool.props.get(&full_id).is_some_and(|pr| pr.owner_id == world.agent_id);
    ui.spacing_mut().item_spacing.y = 1.0;
    // lock = owner's MOVE + MODIFY cleared (LLPanelObject::onCommitLock)
    let roots = tool.roots(world);
    let (locked, locked_mixed) = super::common::same(roots.iter().map(|&r| {
        world
            .objects
            .get(r)
            .and_then(|o| tool.props.get(&o.full_id))
            .is_some_and(|pr| pr.owner_mask & perm::MOVE == 0)
    }));
    let root_ok = editable && is_root;
    let checks = [
        (
            aurora_i18n::tr!("build-ui-object-locked"),
            locked.unwrap_or(false),
            locked_mixed,
            self_owned,
        ),
        (
            aurora_i18n::tr!("build-ui-object-physics"),
            flags & FLAGS_USE_PHYSICS != 0,
            false,
            root_ok && !flexible,
        ),
        (
            aurora_i18n::tr!("common-temporary"),
            flags & FLAGS_TEMPORARY_ON_REZ != 0,
            false,
            root_ok,
        ),
        (
            aurora_i18n::tr!("build-ui-object-phantom"),
            flags & FLAGS_PHANTOM != 0,
            false,
            root_ok && !flexible,
        ),
    ];
    let mut changes = [None; 4];
    let mut column = |ui: &mut egui::Ui, indices: &[usize]| {
        for &index in indices {
            let (caption, value, mixed, enabled) = checks[index];
            changes[index] = check(ui, p, value, mixed, caption, enabled);
        }
    };
    if super::legacy::active(ui) {
        column(ui, &[0, 1, 2, 3]);
    } else {
        ui.columns(2, |columns| {
            column(&mut columns[0], &[0, 1]);
            column(&mut columns[1], &[2, 3]);
        });
    }
    if let Some(value) = changes[0] {
        tool.set_perm(world, perm_field::OWNER, !value, perm::MOVE | perm::MODIFY);
    }
    if let Some(value) = changes[1] {
        tool.set_flags(world, Some(value), None, None);
    }
    if let Some(value) = changes[2] {
        tool.set_flags(world, None, Some(value), None);
    }
    if let Some(value) = changes[3] {
        tool.set_flags(world, None, None, Some(value));
    }
}

pub fn show_shape(ui: &mut egui::Ui, p: &Palette, tool: &mut BuildTool, world: &mut World, env: &mut Env) {
    let Some(key) = tool.selection.first().copied() else { return };
    let Some(idx) = world.objects.index_of(&key) else { return };
    let Some(o) = world.objects.get(idx) else { return };
    let (volume, flexible) = (o.volume, o.has_flexible_path());
    if volume.is_mesh() {
        super::mesh::show(ui, p, tool, world, idx, env);
        return;
    }
    let editable = tool.can_modify(world, idx);
    let single = tool.sel_prims(world).len() == 1;
    // LLPanelObject::getState clears geometry without Modify or with several
    // selected volumes. Mesh LOD statistics above remain public, as in
    // activateMeshFields; sculpt maps and shape parameters do not.
    if !editable || !single {
        super::common::small(ui, p, "—");
        return;
    }
    let mut chosen_type = None;
    let legacy = super::legacy::active(ui);
    ui.horizontal(|ui| {
        let items: Vec<(&str, usize)> = types().iter().enumerate().map(|(i, t)| (t.0, i)).collect();
        if volume.is_mesh() {
            label(ui, p, aurora_i18n::tr!("build-ui-object-mesh"));
        } else {
            chosen_type = combo(
                ui,
                "prim_type",
                Some(ui_from_volume(&volume).ty),
                &items,
                if legacy { (ui.available_width() - 42.0).max(70.0) } else { 128.0 },
                editable && single,
            );
        }
        super::compact::actions(ui, |ui| {
            let mesh = volume.is_mesh();
            if super::common::icon_button(
                ui,
                p,
                "clipboard-text-filled",
                aurora_i18n::tr!("build-ui-object-paste-object-settings-from-the-clipboard"),
                editable && single && !mesh && tool.ui.shape_clipboard.is_some(),
            ) && let Some(c) = tool.ui.shape_clipboard
            {
                paste_params(tool, world, idx, c);
            }
            if super::common::icon_button(
                ui,
                p,
                "copy-filled",
                aurora_i18n::tr!("build-ui-object-copy-object-settings-to-clipboard"),
                editable && single && !mesh,
            ) {
                tool.ui.shape_clipboard = Some(ShapeClip {
                    volume,
                    sculpt: sculpt_copy(world, volume.sculpt),
                });
            }
        });
    });
    ui.push_id(key, |ui| {
        shape_column(ui, p, tool, world, idx, &volume, chosen_type, editable && single, flexible, env);
    });
}

/// A pasted position, "P" from the panel's clipboard and "p" from the
/// system's alike (LLPanelObject::onPastePos): an object in the world stays
/// over its region; what we wear keeps its signs, its values being relative
/// to the attachment point, a body attachment's within MAX_ATTACHMENT_DIST
/// of it by length, its direction kept (`clampLength`, as sendPosition does
/// too). A HUD keeps the panel's ±64 per axis.
fn pasted_position(world: &World, idx: usize, v: Vec3) -> Vec3 {
    use crate::build::SelectType;
    match crate::build::select_type(world, idx) {
        SelectType::Hud => v.clamp(Vec3::splat(-64.0), Vec3::splat(64.0)),
        SelectType::Attachment => clamp_length(v, crate::build::MAX_ATTACHMENT_DIST),
        SelectType::World => {
            let (w, h) = world
                .objects
                .get(idx)
                .and_then(|o| world.regions.get(&o.key.region))
                .map(|r| (r.heightmap.size_x as f32, r.heightmap.size_y as f32))
                .unwrap_or((256.0, 256.0));
            Vec3::new(v.x.clamp(0.0, w), v.y.clamp(0.0, h), v.z)
        }
    }
}

/// LLVector3::clampLength (llmath/v3math.cpp): a vector longer than `max` is
/// brought to `max` along its direction. One whose length overflows f32 (a
/// paste of `<1e38,1e38,0>`, where glam's `clamp_length_max` gives zero) is
/// first divided by its largest component, as clampLength salvages it.
fn clamp_length(v: Vec3, max: f32) -> Vec3 {
    if v.length().is_finite() {
        return v.clamp_length_max(max);
    }
    let largest = v.abs().max_element();
    if !largest.is_finite() || largest <= 0.0 {
        return Vec3::ZERO;
    }
    (v / largest).normalize_or_zero() * max
}

/// Show a dash only on axes whose selected objects have different values.
/// Whole linksets compare roots; linked editing compares the selected parts.
fn mixed_vectors(tool: &BuildTool, world: &World, s: &BuildSettings) -> [[bool; 3]; 3] {
    let indices = if s.edit_linked { tool.sel_prims(world) } else { tool.roots(world) };
    let mut first = None;
    let mut mixed = [[false; 3]; 3];
    let now = Instant::now();
    for idx in indices {
        let Some(o) = world.objects.get(idx) else { continue };
        let Some((pos, rot, _)) = Scene::object_transform(world, idx, now, 0) else {
            continue;
        };
        let local = crate::build::select_type(world, idx) != crate::build::SelectType::World;
        let Some(off) = world.region_offset(o.key.region) else { continue };
        let (local_pos, local_rot) = crate::build::worn_edit_values(world, idx).unwrap_or((o.position, o.rotation));
        let Vec3 { x, y, z } = crate::build::geom::euler_from_rotation(if local { local_rot } else { rot });
        let values = [if local { local_pos } else { pos - off }.to_array(), o.scale.to_array(), [x, y, z]];
        let reference = first.get_or_insert(values);
        for (row, flags) in mixed.iter_mut().enumerate() {
            for (axis, flag) in flags.iter_mut().enumerate() {
                *flag |= if row == 2 {
                    crate::build::geom::angles_differ(reference[row][axis], values[row][axis])
                } else {
                    (reference[row][axis] - values[row][axis]).abs() > 0.0001
                };
            }
        }
    }
    mixed
}

/// "C": the vector in our clipboard and in the system's as "<x, y, z>".
fn copy_vector(ui: &egui::Ui, tool: &mut BuildTool, which: usize, v: Vec3, decimals: usize) {
    tool.ui.vec_clipboard[which] = Some(v);
    ui.ctx().copy_text(vector_text(v, decimals));
}

/// The sculpt map of "Copy" (LLPanelObject::onCopyParams): one the agent
/// may not copy (`texture_copy::can_copy`) is replaced by the default
/// sculpt map; the sculpt type stays.
pub(super) fn sculpt_copy(world: &World, sculpt: Option<SculptParams>) -> Option<SculptParams> {
    sculpt.map(|mut sc| {
        if !crate::build::texture_copy::can_copy(&world.inventory, world.agent_id, sc.texture) {
            sc.texture = crate::build::edits::SCULPT_DEFAULT.texture;
        }
        sc
    })
}

/// "Paste" of the shape parameters (LLPanelObject::onPasteParams).
fn paste_params(tool: &mut BuildTool, world: &mut World, idx: usize, c: ShapeClip) {
    let current = world.objects.get(idx).map(|o| o.extra.sculpt);
    match (c.sculpt, current) {
        (Some(sc), _) => tool.set_extra(world, idx, crate::build::edits::Extra::Sculpt(Some(sc))),
        (None, Some(Some(_))) => tool.set_extra(world, idx, crate::build::edits::Extra::Sculpt(None)),
        _ => {}
    }
    let flexible = world.objects.get(idx).is_some_and(|o| o.has_flexible_path());
    let mut v = c.volume;
    v.sculpt = c.sculpt;
    // a line path follows the object's flexible state
    if flexible && v.path.curve_type == LL_PCODE_PATH_LINE {
        v.path.curve_type = LL_PCODE_PATH_FLEXIBLE;
    } else if !flexible && v.path.curve_type == LL_PCODE_PATH_FLEXIBLE {
        v.path.curve_type = LL_PCODE_PATH_LINE;
    }
    tool.set_shape(world, idx, v);
    tool.costs_stale();
}

#[allow(clippy::too_many_arguments)]
fn shape_pair(
    ui: &mut egui::Ui,
    p: &Palette,
    title: &str,
    values: [&mut f32; 2],
    axes: [&str; 2],
    ranges: [std::ops::RangeInclusive<f32>; 2],
    increment: f32,
    decimals: usize,
) -> Edit {
    let mut edit = Edit::default();
    if super::legacy::active(ui) {
        super::common::label(ui, p, title);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            let width = ((ui.available_width() - 32.0) * 0.5).max(40.0);
            for ((value, axis), range) in values.into_iter().zip(axes).zip(ranges) {
                ui.add_sized(
                    [12.0, 20.0],
                    egui::Label::new(RichText::new(axis.chars().next().unwrap_or(' ').to_string()).size(11.0)),
                )
                .on_hover_text(axis);
                edit = edit.or(spin(ui, value, increment, range, decimals, width, false));
            }
        });
        return edit;
    }
    ui.horizontal(|ui| {
        // Prefer the field strip next to the label (Heeks: no empty middle).
        // Grow with text size when there is room; never wider than the floater
        // so Appearance › Text size does not force the window to grow.
        let scale = super::common::font_scale(ui);
        let available = ui.available_width();
        let label_min = 48.0;
        let fields = (182.0 * scale).min((available - label_min).max(90.0));
        let fit = (fields / 182.0).max(0.5);
        let spin_w = 49.0 * fit;
        let axis_w = 30.0 * fit;
        let label_width = (available - fields).max(label_min);
        let row_h = 26.0 * scale;
        ui.allocate_ui_with_layout(
            Vec2::new(label_width, row_h),
            egui::Layout::left_to_right(egui::Align::Center),
            |ui| {
                ui.set_min_width(label_width);
                ui.add(egui::Label::new(RichText::new(title).size(super::common::BODY).color(p.muted)).truncate())
                    .on_hover_text(title);
            },
        );
        for ((value, axis), range) in values.into_iter().zip(axes).zip(ranges) {
            ui.allocate_ui_with_layout(Vec2::new(axis_w, row_h), egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label(RichText::new(axis).size(super::common::SMALL).color(p.muted));
            });
            edit = edit.or(spin(ui, value, increment, range, decimals, spin_w, false));
        }
    });
    edit
}

fn shape_scalar(
    ui: &mut egui::Ui,
    p: &Palette,
    title: &str,
    value: &mut f32,
    increment: f32,
    range: std::ops::RangeInclusive<f32>,
    decimals: usize,
) -> Edit {
    if super::legacy::active(ui) {
        super::common::label(ui, p, title);
        return spin(ui, value, increment, range, decimals, ui.available_width().max(50.0), false);
    }
    let scale = super::common::font_scale(ui);
    let available = ui.available_width();
    let spin_w = (58.0 * scale).min((available - 48.0).max(50.0));
    let width = (available - spin_w - 5.0).max(48.0);
    row(ui, p, title, width, |ui| spin(ui, value, increment, range, decimals, spin_w, false))
}

fn shape_column(
    ui: &mut egui::Ui,
    p: &Palette,
    tool: &mut BuildTool,
    world: &mut World,
    idx: usize,
    volume: &VolumeParams,
    chosen_type: Option<usize>,
    enabled: bool,
    flexible: bool,
    env: &mut Env,
) {
    ui.spacing_mut().button_padding = Vec2::new(3.0, 3.0);
    if volume.is_mesh() {
        super::mesh::show(ui, p, tool, world, idx, env);
        return;
    }
    let ui_now = ui_from_volume(volume);
    let legacy = super::legacy::active(ui);
    let mut u = ui_now;
    let mut e = Edit {
        changed: chosen_type.is_some(),
        commit: chosen_type.is_some(),
        ..Edit::default()
    };
    if let Some(ty) = chosen_type {
        u.ty = ty;
    }
    let ty = u.ty;
    if ty == SCULPTED {
        sculpt_section(ui, p, tool, world, idx, enabled, env);
    } else {
        let ends = [aurora_i18n::tr!("build-compact-begin"), aurora_i18n::tr!("build-compact-end")];
        ui.add_enabled_ui(enabled, |ui| {
            ui.spacing_mut().item_spacing.x = 3.0;
            e = e.or(shape_pair(
                ui,
                p,
                aurora_i18n::tr!("build-compact-path-cut"),
                [&mut u.cut.0, &mut u.cut.1],
                ends,
                [0.0..=0.98, 0.02..=1.0],
                0.025,
                3,
            ));
            e = e.or(shape_scalar(
                ui,
                p,
                aurora_i18n::tr!("build-ui-object-hollow"),
                &mut u.hollow,
                5.0,
                0.0..=95.0,
                1,
            ));
            let mut hollow_shape = |ui: &mut egui::Ui| {
                let scale = if legacy { 1.0 } else { super::common::font_scale(ui) };
                let combo_w = (120.0 * scale).min(ui.available_width().max(80.0));
                if let Some(h) = combo(ui, "hole_type", Some(u.hole), &holes(), combo_w, u.hollow > 0.0) {
                    u.hole = h;
                    e = e.or(Edit {
                        changed: true,
                        commit: true,
                        ..Edit::default()
                    });
                }
            };
            if legacy {
                super::common::label(ui, p, aurora_i18n::tr!("build-ui-object-hollow-shape"));
                hollow_shape(ui);
            } else {
                let scale = super::common::font_scale(ui);
                let available = ui.available_width();
                let combo_w = (120.0 * scale).min((available - 48.0).max(80.0));
                let width = (available - combo_w - 5.0).max(48.0);
                row(ui, p, aurora_i18n::tr!("build-ui-object-hollow-shape"), width, hollow_shape);
            }
            // LLPanelObject::getState exposes all transforms for parametric prims,
            // including the extended path types, in both presentations.
            e = e.or(shape_scalar(
                ui,
                p,
                aurora_i18n::tr!("build-ui-object-bias"),
                &mut u.skew,
                0.05,
                -0.95..=0.95,
                2,
            ));
            let (tw, ti) = if circular_basic(ty) { (360.0, 18.0) } else { (180.0, 9.0) };
            e = e.or(shape_pair(
                ui,
                p,
                aurora_i18n::tr!("build-compact-twist"),
                [&mut u.twist.0, &mut u.twist.1],
                ends,
                [-tw..=tw, -tw..=tw],
                ti,
                0,
            ));
            let hole_label = matches!(ty, 4..=6);
            let (rx, ry) = match ty {
                3 => (0.0..=1.0, 0.0..=1.0),
                4..=6 => (0.05..=1.0, 0.05..=0.5),
                0..=2 => (-1.0..=1.0, -1.0..=1.0),
                _ => (0.0..=2.0, 0.0..=2.0),
            };
            let [x, y] = &mut u.top_size;
            e = e.or(shape_pair(
                ui,
                p,
                if hole_label {
                    aurora_i18n::tr!("build-ui-object-hole-size")
                } else {
                    aurora_i18n::tr!("build-ui-object-bevel")
                },
                [x, y],
                ["X", "Y"],
                [rx, ry],
                0.05,
                3,
            ));
            let [x, y] = &mut u.shear;
            e = e.or(shape_pair(
                ui,
                p,
                aurora_i18n::tr!("build-ui-object-tilt"),
                [x, y],
                ["X", "Y"],
                [-0.5..=0.5, -0.5..=0.5],
                0.05,
                3,
            ));
            let adv = match ty {
                3 => aurora_i18n::tr!("build-compact-hollow-cut"),
                0..=2 => aurora_i18n::tr!("build-compact-slice"),
                _ => aurora_i18n::tr!("build-compact-profile-cut"),
            };
            e = e.or(shape_pair(
                ui,
                p,
                adv,
                [&mut u.adv_cut.0, &mut u.adv_cut.1],
                ends,
                [0.0..=0.98, 0.02..=1.0],
                0.02,
                3,
            ));
            if ty != 0 {
                let [x, y] = &mut u.taper;
                e = e.or(shape_pair(
                    ui,
                    p,
                    aurora_i18n::tr!("build-ui-object-bevel"),
                    [x, y],
                    ["X", "Y"],
                    [-1.0..=1.0, -1.0..=1.0],
                    0.05,
                    3,
                ));
            }
            e = e.or(shape_scalar(
                ui,
                p,
                aurora_i18n::tr!("build-ui-object-radius"),
                &mut u.radius,
                0.05,
                -1.0..=1.0,
                3,
            ));
            e = e.or(shape_scalar(
                ui,
                p,
                aurora_i18n::tr!("build-ui-object-revolutions"),
                &mut u.revolutions,
                0.1,
                1.0..=4.0,
                2,
            ));
        });
    }
    // During a drag the shape has already been previewed on the prim. On
    // release it still needs its one ObjectShape even if that preview matches.
    if e.changed && (e.commit || u != ui_now) {
        let v = volume_from_ui(&u, ui_now.ty, flexible);
        // Sculptie: the sculpt parameter goes on (LLPanelObject::onCommitParametric)
        let was_sculpt = volume.sculpt.is_some();
        if u.ty == SCULPTED && !was_sculpt {
            tool.set_extra(
                world,
                idx,
                crate::build::edits::Extra::Sculpt(Some(crate::build::edits::SCULPT_DEFAULT)),
            );
        } else if u.ty != SCULPTED && was_sculpt {
            tool.set_extra(world, idx, crate::build::edits::Extra::Sculpt(None));
        }
        if e.commit {
            tool.set_shape(world, idx, v);
            tool.costs_stale();
        } else if let Some(o) = world.objects.get_mut(idx) {
            let mut v = v;
            v.sculpt = o.volume.sculpt;
            o.volume = v;
            o.shape_dirty = true;
        }
    }
}

/// Sculpt texture, stitching, mirror, inside out (LLPanelObject::sendSculpt).
fn sculpt_section(ui: &mut egui::Ui, p: &Palette, tool: &mut BuildTool, world: &mut World, idx: usize, enabled: bool, env: &mut Env) {
    let Some(sc) = world.objects.get(idx).and_then(|o| o.extra.sculpt) else {
        return;
    };
    let width = (ui.available_width() - 69.0).max(70.0);
    let r = row(ui, p, aurora_i18n::tr!("build-ui-object-sculpt-texture"), width, |ui| {
        super::common::swatch(
            ui,
            p,
            env.images,
            &mut tool.ui.wanted_images,
            Some(sc.texture),
            "",
            64.0,
            false,
            enabled,
        )
    });
    super::texture::texture_drop::slot(ui, p, tool, world, r.rect, super::PickTarget::Sculpt, enabled);
    if r.clicked() {
        tool.ui
            .picker
            .open(aurora_i18n::tr!("build-ui-object-choose-sculpt-map"), sc.texture);
        tool.ui.pick_target = Some(super::PickTarget::Sculpt);
    }
    let base = sc.sculpt_type & LL_SCULPT_TYPE_MASK;
    let shown = if base == 0 { 3 } else { base };
    let mut new = sc;
    let width = (ui.available_width() - 115.0).max(70.0);
    if let Some(t) = row(ui, p, aurora_i18n::tr!("build-ui-object-join-type"), width, |ui| {
        combo(ui, "sculpt_type", Some(shown), &sculpt_types(), 110.0, enabled)
    }) {
        new.sculpt_type = (sc.sculpt_type & !LL_SCULPT_TYPE_MASK) | t;
    }
    if let Some(v) = check(
        ui,
        p,
        sc.sculpt_type & LL_SCULPT_FLAG_MIRROR != 0,
        false,
        aurora_i18n::tr!("build-ui-object-mirror"),
        enabled,
    ) {
        new.sculpt_type = if v {
            new.sculpt_type | LL_SCULPT_FLAG_MIRROR
        } else {
            new.sculpt_type & !LL_SCULPT_FLAG_MIRROR
        };
    }
    if let Some(v) = check(
        ui,
        p,
        sc.sculpt_type & LL_SCULPT_FLAG_INVERT != 0,
        false,
        aurora_i18n::tr!("status-inside-out"),
        enabled,
    ) {
        new.sculpt_type = if v {
            new.sculpt_type | LL_SCULPT_FLAG_INVERT
        } else {
            new.sculpt_type & !LL_SCULPT_FLAG_INVERT
        };
    }
    if new != sc {
        tool.set_extra(world, idx, crate::build::edits::Extra::Sculpt(Some(new)));
    }
}

impl BuildTool {
    /// "p": a vector pasted from the system clipboard (`which`: position,
    /// size, rotation), clamped like "P".
    pub fn paste_vector(&mut self, world: &mut World, s: &BuildSettings, which: usize, text: &str) {
        let Some(v) = parse_vector(text) else {
            self.status = aurora_i18n::tr!("build-ui-object-the-clipboard-does-not-contain-a-vector-x-y").into();
            return;
        };
        match which {
            0 => {
                let Some(idx) = self.selection.first().and_then(|key| world.objects.index_of(key)) else {
                    return;
                };
                let v = pasted_position(world, idx, v);
                self.set_transform(world, s, Some(v), None, None, true);
            }
            1 => self.set_transform(world, s, None, Some(v), None, true),
            _ => self.set_typed_rotation(world, s, v, true),
        }
    }

    /// Rotation angles typed, dragged or pasted in the Object tab (degrees,
    /// X Y Z): sent as LLPanelObject::sendRotation sends them (rounded to
    /// 0.05°, LLQuaternion::setQuat), and kept for the fields while the
    /// object has that rotation (`geom::euler_degrees_kept`, #6659).
    pub fn set_typed_rotation(&mut self, world: &mut World, s: &BuildSettings, degrees: Vec3, commit: bool) {
        let object = self
            .selection
            .first()
            .and_then(|key| world.objects.index_of(key))
            .and_then(|idx| world.objects.get(idx))
            .map(|o| o.full_id);
        self.ui.kept_rotation = object.map(|id| (id, crate::build::geom::euler_degrees_typed(degrees)));
        let q = crate::build::geom::rotation_from_typed_degrees(degrees);
        self.set_transform(world, s, None, None, Some(q), commit);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_detached_transform_block_takes_fewer_lines_the_wider_it_is() {
        assert_eq!(TransformArrange::for_width(150.0), TransformArrange::Vertical);
        assert_eq!(TransformArrange::for_width(249.9), TransformArrange::Vertical);
        assert_eq!(TransformArrange::for_width(250.0), TransformArrange::Stacked);
        assert_eq!(TransformArrange::for_width(499.9), TransformArrange::Stacked);
        assert_eq!(TransformArrange::for_width(500.0), TransformArrange::Lines);
        assert_eq!(TransformArrange::for_width(1099.9), TransformArrange::Lines);
        assert_eq!(TransformArrange::for_width(1100.0), TransformArrange::Single);
        assert_eq!(TransformArrange::for_width(3000.0), TransformArrange::Single);
    }

    #[test]
    fn a_sculpt_map_the_agent_cannot_copy_is_copied_as_the_default_one() {
        let mut w = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        w.agent_id = uuid::Uuid::from_u128(0x5c00);
        let map = uuid::Uuid::from_u128(0x5c01);
        let sculpt = Some(SculptParams {
            texture: map,
            sculpt_type: 2,
        });
        let copied = sculpt_copy(&w, sculpt).expect("sculpt kept");
        assert_eq!(copied.texture, crate::build::edits::SCULPT_DEFAULT.texture);
        assert_eq!(copied.sculpt_type, 2, "the type stays");
        let id = uuid::Uuid::from_u128(0x5c02);
        let agent = w.agent_id;
        w.inventory.items.insert(
            id,
            aurora_net::inventory::InvItem {
                id,
                asset_id: map,
                owner: agent,
                owner_mask: crate::world::inventory::actions::COPY,
                ..Default::default()
            },
        );
        assert_eq!(sculpt_copy(&w, sculpt), sculpt, "a copyable map is copied as it is");
        assert_eq!(sculpt_copy(&w, None), None);
    }

    fn box_params() -> VolumeParams {
        RawShape {
            path_curve: LL_PCODE_PATH_LINE,
            profile_curve: LL_PCODE_PROFILE_SQUARE,
            path_scale_x: 100,
            path_scale_y: 100,
            ..Default::default()
        }
        .to_params()
    }

    #[test]
    fn box_round_trips() {
        let v = box_params();
        let u = ui_from_volume(&v);
        assert_eq!(u.ty, 0);
        assert!((u.top_size[0]).abs() < 1e-5);
        let back = volume_from_ui(&u, u.ty, false);
        assert_eq!(back.to_raw(), v.to_raw());
    }

    #[test]
    fn tortured_sphere_keeps_its_ratios_when_another_shape_field_changes() {
        let mut v = box_params();
        v.path.curve_type = LL_PCODE_PATH_CIRCLE;
        v.profile.curve_type = LL_PCODE_PROFILE_CIRCLE_HALF;
        v.path.scale = [1.0, 2.0];
        v.path.twist_begin = -0.5;
        v.path.twist_end = -0.5;
        v.profile.hollow = 0.6;
        let mut u = ui_from_volume(&v);
        assert_eq!(u.ty, 3);
        u.hollow = 50.0;
        v.profile.hollow = 0.5;
        assert_eq!(volume_from_ui(&u, u.ty, false).to_raw(), v.to_raw());
    }

    #[test]
    fn box_to_sphere_swaps_cuts() {
        let mut u = ui_from_volume(&box_params());
        u.cut = (0.25, 0.75);
        u.ty = 3;
        let v = volume_from_ui(&u, 0, false);
        assert_eq!(v.path.curve_type, LL_PCODE_PATH_CIRCLE);
        assert!((v.path.begin - 0.25).abs() < 1e-5);
        assert!((v.profile.begin).abs() < 1e-5);
        assert_eq!(detect_type(&v), 3);
    }

    #[test]
    fn extra_types_detected() {
        let mut v = box_params();
        v.path.curve_type = LL_PCODE_PATH_CIRCLE_33;
        v.profile.curve_type = LL_PCODE_PROFILE_ISOTRI;
        assert_eq!(detect_type(&v), 20);
        v.path.curve_type = LL_PCODE_PATH_TEST;
        v.profile.curve_type = LL_PCODE_PROFILE_CIRCLE_HALF;
        assert_eq!(detect_type(&v), 17);
    }

    #[test]
    fn vectors_parse() {
        assert_eq!(parse_vector("<1.5, 2, -3>"), Some(Vec3::new(1.5, 2.0, -3.0)));
        assert_eq!(parse_vector("1, 2"), None);
        assert_eq!(parse_vector("<inf, 0, 0>"), None);
        assert_eq!(parse_vector("<0, NaN, 0>"), None);
        assert_eq!(parse_vector("<0, 0, 1e39>"), None);
        assert_eq!(vector_text(Vec3::new(1.0, 2.0, 3.0), 2), "<1.00, 2.00, 3.00>");
    }
}

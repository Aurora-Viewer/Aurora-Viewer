// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/llenvironment.cpp, newview/llenvironment.h,
//   newview/llpanelexperiencelisteditor.cpp,
//   newview/llpanelexperiencelisteditor.h, newview/llpanellandaudio.cpp,
//   newview/llpanellandaudio.h, newview/llpanellandmedia.cpp,
//   newview/llpanellandmedia.h, llinventory/llparcel.cpp,
//   llinventory/llparcel.h, newview/roles_constants.h
//     Copyright (C) 2010-2011, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! "Manage" of the Aurora About Land (`aurora.rs`): every setting of
//! Firestorm's General, Options, Objects, Media, Sound, Access, Experiences
//! and Environment tabs, in eight sections a sidebar lists with their state
//! and their changes; one section at a time, each setting one row of the
//! same shape (what it is, a sentence, its control). The rules and the
//! messages are the panels' (LLPanelLandGeneral, LLPanelLandOptions,
//! LLPanelLandObjects, LLPanelLandMedia, LLPanelLandAudio, LLPanelLandAccess,
//! LLPanelLandExperiences, LLPanelLandEnvironment): the same state and
//! commit code as the classic panes (`options::Shown`, `access::AccessState`…).
//!
//! Unlike the reference viewers, nothing is sent while a control moves: the
//! changes wait in a stage (`world/land_stage.rs`) until "Review and save",
//! which lists them with what they put at risk, then sends one update; an
//! undo stays offered for a few seconds. The pages are `sections.rs`, what
//! each setting covers and says is `settings.rs`.

use super::access::AccessState;
use super::aurora::{Preview, Size, caps_galley, semibold};
use super::overview::{FOOT_H, GAP, caption, card_shape, foot_face};
use super::settings::{Context, Fix, Setting};
use super::{LandUi, View};
use crate::theme::Palette;
use crate::ui::sheet::icon_at;
use crate::ui::widgets;
use crate::world::World;
use crate::world::land::{EnvState, powers};
use crate::world::land_stage::Stage;
use aurora_net::ParcelInfo;
use aurora_net::land::{OS_LEASED, ParcelUpdate};
use egui::{CornerRadius, Rect, Sense, Shape, Stroke, StrokeKind, Vec2, pos2, vec2};
use glam::Vec3;
use std::collections::{HashMap, HashSet};

/// The cards and the banner the other pages share.
pub(super) use crate::ui::sheet::{card_begin, card_end, lock_bar};

/// How long "Undo" stays offered after a save (s).
const UNDO_FOR: f64 = 10.0;
/// How long a setting found by the search glows (s).
const FLASH_FOR: f64 = 1.6;

/// The sections of Manage, in the sidebar's order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub(super) enum Section {
    #[default]
    General,
    Access,
    Options,
    Objects,
    Media,
    Experiences,
    Environment,
    Ownership,
}

impl Section {
    pub(super) const ALL: [Section; 8] = [
        Section::General,
        Section::Access,
        Section::Options,
        Section::Objects,
        Section::Media,
        Section::Experiences,
        Section::Environment,
        Section::Ownership,
    ];

    pub(super) fn icon(self) -> &'static str {
        match self {
            Section::General => "list-details-filled",
            Section::Access => "door-enter",
            Section::Options => "adjustments-horizontal-filled",
            Section::Objects => "box",
            Section::Media => "music",
            Section::Experiences => "flask-filled",
            Section::Environment => "sun-filled",
            Section::Ownership => "tag-filled",
        }
    }

    pub(super) fn label(self) -> &'static str {
        match self {
            Section::General => aurora_i18n::tr!("ui-land-m-sec-general"),
            Section::Access => aurora_i18n::tr!("ui-land-m-sec-access"),
            Section::Options => aurora_i18n::tr!("ui-land-m-sec-options"),
            Section::Objects => aurora_i18n::tr!("ui-land-m-sec-objects"),
            Section::Media => aurora_i18n::tr!("ui-land-m-sec-media"),
            Section::Experiences => aurora_i18n::tr!("ui-land-manage-experiences"),
            Section::Environment => aurora_i18n::tr!("ui-land-m-sec-environment"),
            Section::Ownership => aurora_i18n::tr!("ui-land-m-sec-ownership"),
        }
    }

    /// The group power the section's settings need (the panels' main
    /// one; a few rows need another, named in their tooltip).
    pub(super) fn power(self) -> u64 {
        match self {
            Section::General => powers::LAND_CHANGE_IDENTITY,
            Section::Access => powers::LAND_MANAGE_ALLOWED,
            Section::Options | Section::Experiences => powers::LAND_OPTIONS,
            Section::Objects => powers::LAND_RETURN_NON_GROUP,
            Section::Media => powers::LAND_CHANGE_MEDIA,
            Section::Environment => powers::LAND_ALLOW_ENVIRONMENT,
            Section::Ownership => powers::LAND_SET_SALE_INFO,
        }
    }
}

/// The name of a group power as roles_constants.h describes it.
pub(super) fn power_name(power: u64) -> &'static str {
    match power {
        powers::LAND_MANAGE_ALLOWED => aurora_i18n::tr!("ui-land-power-manage-allowed"),
        powers::LAND_MANAGE_BANNED => aurora_i18n::tr!("ui-land-power-manage-banned"),
        powers::LAND_SET_LANDING_POINT => aurora_i18n::tr!("ui-land-power-landing-point"),
        powers::LAND_EDIT => aurora_i18n::tr!("ui-land-power-edit"),
        powers::LAND_FIND_PLACES => aurora_i18n::tr!("ui-land-power-find-places"),
        powers::LAND_CHANGE_IDENTITY => aurora_i18n::tr!("ui-land-power-identity"),
        powers::LAND_CHANGE_MEDIA => aurora_i18n::tr!("ui-land-power-media"),
        powers::LAND_ALLOW_ENVIRONMENT => aurora_i18n::tr!("ui-land-power-environment"),
        powers::LAND_SET_SALE_INFO => aurora_i18n::tr!("ui-land-power-sale"),
        powers::LAND_DEED => aurora_i18n::tr!("ui-land-power-deed"),
        powers::LAND_RELEASE => aurora_i18n::tr!("ui-land-power-release"),
        powers::LAND_RETURN_GROUP_OWNED | powers::LAND_RETURN_GROUP_SET | powers::LAND_RETURN_NON_GROUP => {
            aurora_i18n::tr!("ui-land-power-return")
        }
        _ => aurora_i18n::tr!("ui-land-power-options"),
    }
}

/// Every power a setting of the page needs.
const EDIT_POWERS: [u64; 14] = [
    powers::LAND_OPTIONS,
    powers::LAND_MANAGE_ALLOWED,
    powers::LAND_MANAGE_BANNED,
    powers::LAND_SET_LANDING_POINT,
    powers::LAND_EDIT,
    powers::LAND_FIND_PLACES,
    powers::LAND_CHANGE_IDENTITY,
    powers::LAND_CHANGE_MEDIA,
    powers::LAND_ALLOW_ENVIRONMENT,
    powers::LAND_SET_SALE_INFO,
    powers::LAND_RETURN_GROUP_OWNED,
    powers::LAND_RETURN_GROUP_SET,
    powers::LAND_RETURN_NON_GROUP,
    powers::LAND_RELEASE,
];

/// The banner over the settings when none can be changed, saying why
/// (isParcelModifiableByAgent: the owner, or for a group's land the members
/// with the power; a purchase waiting for approval cannot be changed).
/// `preview`: who may change it looks at the window as someone else would
/// ("View as"): nothing is sent while previewing.
pub(super) fn lock_banner(v: &View, preview: Option<Preview>, group: &str) -> Option<String> {
    let parcel = v.parcel.as_ref()?;
    match preview {
        Some(Preview::Visitor) => return Some(aurora_i18n::tr!("ui-land-manage-lock-preview").to_owned()),
        Some(Preview::Officer) => {
            return Some(aurora_i18n::tr!("ui-land-manage-lock-preview-officer", group = group.to_owned()));
        }
        None => {}
    }
    if parcel.owner_id == v.agent && parcel.status != OS_LEASED {
        return Some(aurora_i18n::tr!("ui-land-general-you-must-approve-your-purchase-before-editing-this-land").to_owned());
    }
    if EDIT_POWERS.iter().any(|p| v.can(*p)) {
        return None;
    }
    Some(if parcel.owner_id.is_nil() {
        aurora_i18n::tr!("ui-land-manage-lock-public").to_owned()
    } else if parcel.is_group_owned {
        aurora_i18n::tr!("ui-land-manage-lock-group", group = group.to_owned())
    } else {
        aurora_i18n::tr!("ui-land-manage-lock-owner").to_owned()
    })
}

/// The powers of the page `v` lacks, each named once: what the officers'
/// preview says they cannot change.
pub(super) fn missing_powers(v: &View) -> Vec<&'static str> {
    let mut names: Vec<&'static str> = Vec::new();
    for power in EDIT_POWERS {
        let name = power_name(power);
        if !v.can(power) && !names.contains(&name) {
            names.push(name);
        }
    }
    names
}

/// A section the agent may partly manage: the power one of its settings
/// lacks, said once under its title.
pub(super) fn missing_power(v: &View, power: u64) -> Option<String> {
    (!v.can(power)).then(|| aurora_i18n::tr!("ui-land-manage-missing-power", power = power_name(power).to_owned()))
}

/// The access choice: everyone, the group and the list, or the list only.
pub(super) fn access_choice(a: &AccessState) -> usize {
    if a.public {
        0
    } else if a.group {
        1
    } else {
        2
    }
}

/// The access state for a choice (the checkboxes behind it: "Anyone can
/// visit", and the group without restrictions).
pub(super) fn with_access_choice(mut a: AccessState, choice: usize, group_known: bool) -> AccessState {
    match choice {
        0 => a.public = true,
        1 => {
            a.public = false;
            a.group = group_known;
            // onCommitGroupCheck: no passes "for the group" with group access
            a.pass_group = false;
        }
        _ => {
            a.public = false;
            a.group = false;
        }
    }
    a
}

/// The parcel's own capacity (LLPanelLandObjects::refresh): its prims with
/// the bonus, never more than the region holds.
pub(super) fn parcel_capacity(parcel: &ParcelInfo, region_max: u32) -> i32 {
    let mut max = (parcel.max_prims as f32 * parcel.prim_bonus).round() as i32;
    if region_max > 0 {
        max = max.min(region_max as i32);
    }
    max
}

/// The widths of the split bar's parts: owner, group, others and what is
/// free, each part with objects at least `min` wide.
pub(super) fn split_widths(counts: [i32; 3], capacity: i32, width: f32, min: f32) -> [f32; 4] {
    let used: i32 = counts.iter().map(|c| (*c).max(0)).sum();
    let total = capacity.max(used).max(1) as f32;
    let mut w = [0.0; 4];
    for (i, c) in counts.iter().enumerate() {
        if *c > 0 {
            w[i] = (*c as f32 / total * width).max(min);
        }
    }
    w[3] = (width - w[0] - w[1] - w[2]).max(0.0);
    w
}

/// The look-at of the landing point as the Options tab writes it.
pub(super) fn heading(look: Vec3) -> u32 {
    let deg = ((look.y.atan2(-look.x) + std::f32::consts::TAU).to_degrees() + 0.5) as u32;
    (deg - 90) % 360
}

/// The environment choice: the region's when the parcel has no day cycle
/// of its own, else the one applied from the inventory ("Custom" opens the
/// day cycle editor, it is never the lit choice: the server does not tell
/// an edited day from an applied item).
pub(super) fn environment_choice(env: &EnvState) -> usize {
    match env {
        EnvState::Ready(e) if e.has_day => 1,
        _ => 0,
    }
}

/// The parcel as it was before the staged changes: what "was …" says.
fn was_parcel(stage: &Stage, real: &ParcelInfo) -> ParcelInfo {
    let mut p = real.clone();
    if stage.fields != 0 || stage.bits != 0 {
        crate::world::land::apply_update(&mut p, &stage.was(&ParcelUpdate::from_parcel(real)));
    }
    p
}

/// The settings `stage` changes.
pub(super) fn changed_settings(stage: &Stage) -> Vec<Setting> {
    Setting::ALL.into_iter().filter(|s| s.changed(stage)).collect()
}

/// Drop what no setting shows: a flag the panels always send the same way
/// (ALLOW_LANDMARK, USE_BAN_LIST…) left alone in the stage once the
/// setting that wrote it was put back.
pub(super) fn tidy(stage: &mut Stage) {
    if changed_settings(stage).is_empty() {
        stage.fields = 0;
        stage.bits = 0;
    }
}

/// Everything a page of Manage draws with this frame: the parcel as shown
/// and as it was, the words of each, what changed and how wide things are.
pub(super) struct Env<'a> {
    pub p: &'a Palette,
    pub v: &'a View,
    /// As shown: with the staged changes.
    pub parcel: &'a ParcelInfo,
    /// Before the staged changes.
    pub was: &'a ParcelInfo,
    pub now: Context<'a>,
    pub before: Context<'a>,
    pub changed: &'a HashSet<Setting>,
    pub size: Size,
    pub control_w: f32,
    /// Nothing can be changed (a preview or no right at all).
    pub lock: bool,
    pub group: &'a str,
    pub flash: Option<(Setting, f32)>,
    /// The parcel's day (hours) as the stage has it, and its auto return.
    pub day: (f32, f32),
    pub clean_time: i32,
    /// The settings whose "Put back" was clicked, applied once drawn.
    pub put_back: std::cell::RefCell<Vec<Setting>>,
}

impl Env<'_> {
    pub(super) fn compact(&self) -> bool {
        self.size == Size::Compact
    }
}

/// The rows of a group card.
pub(super) struct Rows<'u> {
    pub ui: &'u mut egui::Ui,
    n: usize,
}

const PAD_X: f32 = 16.0;
const PAD_Y: f32 = 12.0;
const TEXT_X: f32 = 46.0;

/// Rows without a card around them (the red card draws its own).
pub(super) fn rows(ui: &mut egui::Ui) -> Rows<'_> {
    Rows { ui, n: 0 }
}

/// A card of rows, laid on the window's glass like Overview's cards.
pub(super) fn group(ui: &mut egui::Ui, p: &Palette, body: impl FnOnce(&mut Rows)) {
    let width = ui.available_width();
    let top = ui.cursor().min;
    let face = ui.painter().add(Shape::Noop);
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(Rect::from_min_size(top, vec2(width, 100_000.0)))
            .layout(egui::Layout::top_down(egui::Align::Min)),
    );
    child.spacing_mut().item_spacing.y = 0.0;
    let mut rows = Rows { ui: &mut child, n: 0 };
    body(&mut rows);
    let rect = Rect::from_min_size(top, vec2(width, child.min_rect().height()));
    ui.painter().set(face, card_shape(ui, p, rect, false));
    ui.allocate_rect(rect, Sense::hover());
    ui.add_space(GAP);
}

/// A caption over a group card (small spread capitals).
pub(super) fn heading_caption(ui: &mut egui::Ui, p: &Palette, text: &str) {
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        ui.add_space(2.0);
        caption(ui, p, text);
    });
    ui.add_space(8.0);
}

/// What a row of Manage shows besides its control.
pub(super) struct Line<'a> {
    pub icon: &'a str,
    pub name: &'a str,
    pub says: &'a str,
    /// The setting the row changes: its "was …", "Put back" and risk.
    pub setting: Option<Setting>,
    /// The control is taller than a line: it is drawn from the top.
    pub tall: bool,
    /// A red row: what cannot be undone.
    pub danger: bool,
}

impl<'a> Line<'a> {
    pub(super) fn of(setting: Setting, says: &'a str) -> Line<'a> {
        Line {
            icon: setting.icon(),
            name: setting.name(),
            says,
            setting: Some(setting),
            tall: false,
            danger: false,
        }
    }

    pub(super) fn plain(icon: &'a str, name: &'a str, says: &'a str) -> Line<'a> {
        Line {
            icon,
            name,
            says,
            setting: None,
            tall: false,
            danger: false,
        }
    }

    pub(super) fn tall(mut self) -> Self {
        self.tall = true;
        self
    }
}

impl Rows<'_> {
    fn divider(&mut self, p: &Palette) {
        if self.n > 0 {
            let r = self.ui.cursor();
            let line = Rect::from_min_size(r.min, vec2(self.ui.available_width(), 1.0));
            self.ui.painter().rect_filled(line, CornerRadius::ZERO, p.ink.gamma_multiply(0.06));
        }
        self.n += 1;
    }

    /// The row of a setting: its icon, name and sentence, "was …" and the
    /// "Put back" arrow when it is changed, its risk under it, the control
    /// at the right (under the text in a compact window).
    pub(super) fn row(&mut self, e: &Env, line: Line, control: impl FnOnce(&mut egui::Ui)) {
        let p = e.p;
        self.divider(p);
        let ui = &mut *self.ui;
        let width = ui.available_width();
        let origin = ui.cursor().min;
        let compact = e.compact();
        let changed = line.setting.is_some_and(|set| e.changed.contains(&set));
        let text_w = if compact {
            width - TEXT_X - PAD_X
        } else {
            width - TEXT_X - PAD_X * 2.0 - e.control_w
        }
        .max(80.0);
        let name_ink = if line.danger { p.danger } else { p.ink };
        let mut job = semibold(ui, line.name, 14.0, name_ink);
        job.wrap.max_width = text_w;
        let name_g = ui.painter().layout_job(job);
        let was = line
            .setting
            .filter(|_| changed)
            .map(|set| aurora_i18n::tr!("ui-land-m-was", value = set.words(e.was, &e.before)));
        let was_g = was.as_ref().map(|w| {
            ui.painter()
                .layout(w.clone(), egui::FontId::proportional(12.0), p.violet_light, text_w)
        });
        let says_g = (!line.says.is_empty()).then(|| {
            let ink = if line.danger { p.danger.gamma_multiply(0.8) } else { p.muted };
            ui.painter()
                .layout(line.says.to_owned(), egui::FontId::proportional(12.5), ink, text_w)
        });
        let risk = line.setting.filter(|_| changed).and_then(|set| set.risk(e.parcel, e.was, &e.now));
        let risk_g = risk.as_ref().map(|r| {
            ui.painter()
                .layout(r.clone(), egui::FontId::proportional(12.0), p.amber, text_w - 18.0)
        });
        // the text block: the name with "was …" after it when it fits
        let back_w = 18.0;
        let inline = was_g
            .as_ref()
            .is_some_and(|w| name_g.size().x + 8.0 + w.size().x + back_w <= text_w && name_g.rows.len() == 1);
        let mut th = name_g.size().y;
        if let Some(w) = &was_g
            && !inline
        {
            th += 2.0 + w.size().y;
        }
        if let Some(g) = &says_g {
            th += 3.0 + g.size().y;
        }
        if let Some(g) = &risk_g {
            th += 6.0 + g.size().y;
        }
        let text_top = origin.y + PAD_Y;
        let text_left = origin.x + TEXT_X;
        // the control
        let ctrl_rect = if compact {
            Rect::from_min_size(pos2(text_left, text_top + th + 8.0), vec2(width - TEXT_X - PAD_X, 30.0))
        } else {
            Rect::from_min_size(
                pos2(origin.x + width - PAD_X - e.control_w, text_top),
                vec2(e.control_w, th.max(30.0)),
            )
        };
        let layout = if compact {
            egui::Layout::left_to_right(egui::Align::Center).with_main_wrap(true)
        } else if line.tall {
            egui::Layout::top_down(egui::Align::Max)
        } else {
            egui::Layout::right_to_left(egui::Align::Center)
        };
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(ctrl_rect).layout(layout));
        child.spacing_mut().item_spacing = vec2(8.0, 6.0);
        control(&mut child);
        let ctrl_used = child.min_rect();
        let bottom = if compact {
            ctrl_used.bottom().max(text_top + th)
        } else {
            (text_top + th).max(ctrl_used.bottom())
        };
        let row = Rect::from_min_max(origin, pos2(origin.x + width, bottom + PAD_Y));
        // the glow of a setting just found, under everything
        if let Some((set, a)) = e.flash
            && line.setting == Some(set)
        {
            ui.painter()
                .rect_filled(row.shrink(1.0), CornerRadius::ZERO, p.violet.gamma_multiply(0.16 * a));
            if a > 0.98 {
                ui.scroll_to_rect(row, Some(egui::Align::Center));
            }
        }
        if changed {
            let bar = Rect::from_min_size(row.min, vec2(3.0, row.height()));
            ui.painter().rect_filled(bar, CornerRadius::ZERO, p.violet);
        }
        // the icon, its first line centred on the name's
        let icon_ink = if line.danger { p.danger } else { p.violet_light };
        let first_h = name_g.rows.first().map_or(16.0, |r| r.size.y);
        icon_at(
            ui,
            line.icon,
            pos2(origin.x + PAD_X + 8.0, text_top + first_h / 2.0),
            16.0,
            icon_ink,
        );
        let mut y = text_top;
        let name_size = name_g.size();
        ui.painter().galley(pos2(text_left, y), name_g, name_ink);
        if let Some(w) = was_g {
            let at = if inline {
                pos2(text_left + name_size.x + 8.0, y + (first_h - w.size().y) / 2.0 + 1.0)
            } else {
                pos2(text_left, y + name_size.y + 2.0)
            };
            let w_size = w.size();
            ui.painter().galley(at, w, p.violet_light);
            // "Put back": the arrow after "was …"
            let back = Rect::from_center_size(
                pos2(at.x + w_size.x + 4.0 + back_w / 2.0, at.y + w_size.y / 2.0),
                Vec2::splat(back_w),
            );
            let id = ui.scope_id().with(("put-back", line.name));
            let r = ui
                .interact(back, id, Sense::click())
                .on_hover_text(aurora_i18n::tr!("ui-land-m-put-back"))
                .on_hover_cursor(egui::CursorIcon::PointingHand);
            let tint = if r.hovered() { p.ink } else { p.violet_light };
            icon_at(ui, "arrow-back-up", back.center(), 13.0, tint);
            if r.clicked()
                && let Some(set) = line.setting
            {
                e.put_back.borrow_mut().push(set);
            }
            if !inline {
                y += w_size.y + 2.0;
            }
        }
        y += name_size.y;
        if let Some(g) = says_g {
            y += 3.0;
            let h = g.size().y;
            ui.painter().galley(pos2(text_left, y), g, p.muted);
            y += h;
        }
        if let Some(g) = risk_g {
            y += 6.0;
            icon_at(ui, "alert-triangle-filled", pos2(text_left + 6.0, y + 8.0), 12.0, p.amber);
            ui.painter().galley(pos2(text_left + 18.0, y), g, p.amber);
        }
        ui.allocate_rect(row, Sense::hover());
    }

    /// Free content under the last row, at the text's indent (a landing
    /// point under the routing, the saved streams under the music).
    pub(super) fn below(&mut self, body: impl FnOnce(&mut egui::Ui)) {
        let ui = &mut *self.ui;
        let width = ui.available_width();
        let origin = ui.cursor().min;
        let rect = Rect::from_min_size(pos2(origin.x + TEXT_X, origin.y), vec2(width - TEXT_X - PAD_X, 100_000.0));
        let mut child = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(rect)
                .layout(egui::Layout::top_down(egui::Align::Min)),
        );
        child.spacing_mut().item_spacing = vec2(8.0, 6.0);
        body(&mut child);
        let used = child.min_rect();
        ui.allocate_rect(
            Rect::from_min_max(origin, pos2(origin.x + width, used.bottom() + PAD_Y)),
            Sense::hover(),
        );
    }

    /// A full-width piece of the card (a list, a bar), padded.
    pub(super) fn block(&mut self, p: &Palette, body: impl FnOnce(&mut egui::Ui)) {
        self.divider(p);
        let ui = &mut *self.ui;
        let width = ui.available_width();
        let origin = ui.cursor().min;
        let rect = Rect::from_min_size(origin + vec2(PAD_X, PAD_Y), vec2(width - PAD_X * 2.0, 100_000.0));
        let mut child = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(rect)
                .layout(egui::Layout::top_down(egui::Align::Min)),
        );
        child.spacing_mut().item_spacing = vec2(8.0, 6.0);
        body(&mut child);
        let used = child.min_rect();
        ui.allocate_rect(
            Rect::from_min_max(origin, pos2(origin.x + width, used.bottom() + PAD_Y)),
            Sense::hover(),
        );
    }
}

/// A choice in cells of equal width, the chosen one lit with a check:
/// `options` are (label, why not) — a cell with a reason is "—", out of
/// reach. Some(i) when another cell is clicked.
pub(super) fn choice(
    ui: &mut egui::Ui,
    p: &Palette,
    width: f32,
    options: &[(&str, Option<&str>)],
    selected: usize,
    enabled: bool,
    changed: bool,
) -> Option<usize> {
    let h = 34.0;
    let (rect, _) = ui.allocate_exact_size(vec2(width, h), Sense::hover());
    let radius = ui.visuals().widgets.inactive.corner_radius;
    ui.painter().rect_filled(rect, radius, p.field.gamma_multiply(0.9));
    let n = options.len().max(1) as f32;
    let cell_w = (rect.width() - 6.0) / n;
    let mut out = None;
    for (i, (label, na)) in options.iter().enumerate() {
        let cell = Rect::from_min_size(pos2(rect.left() + 3.0 + cell_w * i as f32, rect.top() + 3.0), vec2(cell_w, h - 6.0));
        let lit = i == selected;
        let id = ui.scope_id().with(("choice", i, rect.min.x as i32, rect.min.y as i32));
        let sense = if enabled && na.is_none() && !lit {
            Sense::click()
        } else {
            Sense::hover()
        };
        let r = ui.interact(cell, id, sense);
        if lit {
            let face = if changed { p.violet.gamma_multiply(0.45) } else { p.raised };
            ui.painter().rect_filled(cell, radius, face);
            if changed {
                ui.painter()
                    .rect_stroke(cell, radius, Stroke::new(1.0, p.violet_light), StrokeKind::Inside);
            }
        } else if r.hovered() && sense == Sense::click() {
            ui.painter().rect_filled(cell, radius, p.raised.gamma_multiply(0.5));
        }
        let ink = if na.is_some() || !enabled {
            p.muted_dim
        } else if lit {
            p.ink
        } else {
            p.muted
        };
        let text = if na.is_some() { "—" } else { label };
        let galley = if lit {
            ui.painter().layout_job(semibold(ui, text, 12.5, ink))
        } else {
            ui.painter().layout_no_wrap(text.to_owned(), egui::FontId::proportional(12.5), ink)
        };
        let check = if lit && na.is_none() { 18.0 } else { 0.0 };
        let total = galley.size().x + check;
        let x = cell.center().x - total / 2.0;
        if check > 0.0 {
            icon_at(ui, "check", pos2(x + 6.0, cell.center().y), 13.0, ink);
        }
        ui.painter()
            .galley(pos2(x + check, cell.center().y - galley.size().y / 2.0), galley, ink);
        if let Some(why) = na {
            r.on_hover_text(*why);
        } else if r.clicked() {
            out = Some(i);
        }
    }
    out
}

/// The room a tile's words take: the title and its line wrapped to the
/// tile's width, beside the icon in a `stacked` (compact) tile, under it in
/// a row of three.
fn tile_text(
    ui: &egui::Ui,
    p: &Palette,
    w: f32,
    title: &str,
    sub: &str,
    stacked: bool,
) -> (std::sync::Arc<egui::Galley>, std::sync::Arc<egui::Galley>) {
    let text_w = if stacked { w - TILE_TEXT_X - 44.0 } else { w - 28.0 }.max(40.0);
    let mut job = semibold(ui, title, 14.0, p.ink);
    job.wrap.max_width = text_w;
    let t = ui.painter().layout_job(job);
    let s = ui
        .painter()
        .layout(sub.to_owned(), egui::FontId::proportional(12.5), p.muted, text_w);
    (t, s)
}

/// Where a compact tile's words start.
const TILE_TEXT_X: f32 = 46.0;

/// The height a tile needs for its words; a row of tiles takes the tallest.
pub(super) fn tile_height(ui: &egui::Ui, p: &Palette, w: f32, title: &str, sub: &str, stacked: bool) -> f32 {
    let (t, s) = tile_text(ui, p, w, title, sub, stacked);
    let words = t.size().y + 2.0 + s.size().y;
    if stacked {
        (words + 28.0).max(62.0)
    } else {
        (40.0 + words + 14.0).max(86.0)
    }
}

/// A choice tile (Access, Environment): icon, title, a line, and a round
/// mark lit with a check; in a `stacked` (compact) tile the words sit
/// beside the icon. True when clicked.
#[allow(clippy::too_many_arguments)]
pub(super) fn tile(
    ui: &mut egui::Ui,
    p: &Palette,
    rect: Rect,
    icon: &str,
    title: &str,
    sub: &str,
    on: bool,
    enabled: bool,
    changed: bool,
    stacked: bool,
) -> bool {
    let id = ui.scope_id().with(("tile", title));
    let sense = if enabled { Sense::click() } else { Sense::hover() };
    let r = ui.interact(rect, id, sense);
    let radius = ui.visuals().window_corner_radius;
    let face = if on {
        p.raised.gamma_multiply(0.9)
    } else if r.hovered() && enabled {
        p.field
    } else {
        p.field.gamma_multiply(0.8)
    };
    ui.painter().rect_filled(rect, radius, face);
    let edge = if on && changed {
        Stroke::new(1.5, p.violet_light)
    } else if on {
        Stroke::new(1.0, p.ink.gamma_multiply(0.55))
    } else {
        Stroke::new(1.0, p.ink.gamma_multiply(0.07))
    };
    ui.painter().rect_stroke(rect, radius, edge, StrokeKind::Inside);
    let ink = if enabled { p.ink } else { p.muted };
    // the round mark: top right, or centred at the right of a compact tile
    let mark = if stacked {
        pos2(rect.right() - 22.0, rect.center().y)
    } else {
        rect.right_top() + vec2(-22.0, 22.0)
    };
    if on {
        ui.painter().circle_filled(mark, 9.0, p.ink);
        icon_at(ui, "check", mark, 12.0, p.navy);
    } else {
        ui.painter().circle_stroke(mark, 8.5, Stroke::new(1.2, p.muted));
    }
    let (t, s) = tile_text(ui, p, rect.width(), title, sub, stacked);
    let th = t.size().y;
    if stacked {
        icon_at(ui, icon, pos2(rect.left() + 23.0, rect.center().y), 16.0, p.violet_light);
        let top = rect.center().y - (th + 2.0 + s.size().y) / 2.0;
        ui.painter().galley(pos2(rect.left() + TILE_TEXT_X, top), t, ink);
        ui.painter().galley(pos2(rect.left() + TILE_TEXT_X, top + th + 2.0), s, p.muted);
    } else {
        icon_at(ui, icon, rect.min + vec2(22.0, 22.0), 16.0, p.violet_light);
        ui.painter().galley(pos2(rect.left() + 14.0, rect.top() + 40.0), t, ink);
        ui.painter()
            .galley(pos2(rect.left() + 14.0, rect.top() + 40.0 + th + 2.0), s, p.muted);
    }
    r.clicked()
}

/// A switch with its word before it ("On" / "Off"), as the mockup's rows.
pub(super) fn switch(ui: &mut egui::Ui, p: &Palette, on: &mut bool, enabled: bool) -> bool {
    let before = *on;
    crate::ui::sheet::editable(ui, enabled, |ui| {
        widgets::switch(ui, p, on);
    });
    let word = if *on {
        aurora_i18n::tr!("ui-land-state-on")
    } else {
        aurora_i18n::tr!("ui-land-state-off")
    };
    ui.label(egui::RichText::new(word).size(12.5).color(p.muted));
    *on != before
}

/// A flat button of a row.
pub(super) fn button(ui: &mut egui::Ui, p: &Palette, icon: &str, label: &str, enabled: bool) -> egui::Response {
    widgets::action_button_if(ui, p, icon, label, widgets::ActionKind::Flat, Vec2::new(0.0, 30.0), enabled)
}

/// The page. True when the saved music streams changed.
#[allow(clippy::too_many_arguments)]
pub(super) fn show(
    ui: &mut egui::Ui,
    p: &Palette,
    s: &mut LandUi,
    v: &View,
    world: &mut World,
    pics: &super::aurora::Pictures,
    streams: &mut Vec<String>,
    preview: Option<Preview>,
    has_xp: bool,
    size: Size,
) -> bool {
    let Some(parcel) = v.parcel.clone() else {
        return false;
    };
    // the stage as it stands this frame (lent to `world.land` meanwhile)
    let stage = world.land.capture.clone().unwrap_or_default();
    let real = world
        .land
        .sel
        .as_ref()
        .and_then(|sel| sel.parcel.clone())
        .unwrap_or_else(|| parcel.clone());
    let was = if preview.is_none() {
        was_parcel(&stage, &real)
    } else {
        (*parcel).clone()
    };
    let changed: HashSet<Setting> = if preview.is_none() {
        changed_settings(&stage).into_iter().collect()
    } else {
        HashSet::new()
    };
    let groups = world.groups.groups.clone();
    let group = world.land.group_name(&parcel.group_id, &groups).unwrap_or_default();
    let group = group.trim().to_owned();
    // the names the words need: the groups and the buyers, before and now
    let mut names = HashMap::new();
    for id in [parcel.group_id, was.group_id] {
        if let Some(n) = world.land.group_name(&id, &groups) {
            names.insert(id, n.trim().to_owned());
        }
    }
    for id in [parcel.auth_buyer, was.auth_buyer] {
        if !id.is_nil() {
            world.social.want_name(id);
            names.insert(id, world.social.name_in(crate::world::names::NameScope::Roster, &id));
        }
    }
    let env = world.land.sel.as_ref().map(|s| s.env.clone()).unwrap_or_default();
    let summary = match &env {
        EnvState::Ready(e) => Some(e.clone()),
        _ => None,
    };
    let day_real = super::environment::day_hours(summary.as_ref(), None);
    let day = stage.day.map_or(day_real, |(_, now)| now);
    let day_was = stage.day.map_or(day_real, |(was, _)| was);
    let clean_now = stage.clean_time.map_or(real.other_clean_time, |(_, now)| now);
    let clean_was = stage.clean_time.map_or(real.other_clean_time, |(was, _)| was);
    let (xp_now, xp_was) = {
        let now = world
            .land
            .sel
            .as_ref()
            .map_or((0, 0), |s| (s.allowed_experiences.len(), s.blocked_experiences.len()));
        let was = stage.experiences.as_ref().map_or(now, |(a, b)| (a.len(), b.len()));
        (now, was)
    };
    let sim_access = v.region.as_ref().map_or(0, |r| r.sim_access);
    let now_ctx = Context {
        names: &names,
        sim_access,
        clean_time: clean_now,
        day,
        experiences: xp_now,
    };
    let before_ctx = Context {
        names: &names,
        sim_access,
        clean_time: clean_was,
        day: day_was,
        experiences: xp_was,
    };
    let time = ui.input(|i| i.time);
    let flash = s.manage_flash.and_then(|(set, at)| {
        let t = time - at;
        (t < FLASH_FOR).then(|| (set, (1.0 - (t / FLASH_FOR) as f32).clamp(0.0, 1.0)))
    });
    if flash.is_some() {
        ui.ctx().request_repaint();
    }
    let banner = lock_banner(v, preview, &group);
    let lock = banner.is_some();

    // the room: the sidebar, the pane, the bottom bar
    let avail = ui.available_rect_before_wrap();
    let window = widgets::floater_backdrop(ui).map_or(avail.expand(8.0), |(_, r)| r);
    let foot = Rect::from_min_max(pos2(window.left(), window.bottom() - FOOT_H), window.max);
    let body = Rect::from_min_max(avail.min, pos2(avail.right(), (foot.top() - GAP).max(avail.top())));
    ui.allocate_rect(avail, Sense::hover());
    let side_w = match size {
        Size::Full => 232.0,
        Size::Medium => 214.0,
        Size::Compact => 52.0,
    };
    let side = Rect::from_min_size(body.min, vec2(side_w, body.height()));
    let pane = Rect::from_min_max(pos2(side.right() + 24.0, body.top()), body.max);
    let control_w = match size {
        Size::Full => 372.0,
        Size::Medium => 300.0,
        Size::Compact => 0.0,
    };

    let sections: Vec<Section> = Section::ALL
        .into_iter()
        .filter(|sec| *sec != Section::Experiences || has_xp)
        .collect();
    if !sections.contains(&s.manage_sec) {
        s.manage_sec = Section::General;
    }
    let worth = if lock {
        Vec::new()
    } else {
        super::settings::worth_a_look(&parcel, clean_now)
    };
    let e = Env {
        p,
        v,
        parcel: &parcel,
        was: &was,
        now: now_ctx,
        before: before_ctx,
        changed: &changed,
        size,
        control_w,
        lock,
        group: &group,
        flash,
        day,
        clean_time: clean_now,
        put_back: std::cell::RefCell::new(Vec::new()),
    };
    sidebar(ui, &e, s, side, &sections, &worth, summary.as_ref().is_some_and(|d| d.has_day));

    // the pane
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(pane)
            .layout(egui::Layout::top_down(egui::Align::Min)),
    );
    child.set_clip_rect(pane.expand2(vec2(0.0, 2.0)).intersect(ui.clip_rect()));
    let mut streams_changed = false;
    egui::ScrollArea::vertical()
        .id_salt(("about_land_manage", s.manage_sec))
        .auto_shrink([false, false])
        .show(&mut child, |ui| {
            ui.set_width(ui.available_width() - 10.0);
            ui.spacing_mut().item_spacing.y = 0.0;
            if size == Size::Compact {
                find_field(ui, p, s, ui.available_width());
                ui.add_space(10.0);
                if !s.manage_find.trim().is_empty() {
                    results(ui, p, s, &sections, time);
                    return;
                }
            }
            if let Some(text) = &banner {
                lock_bar(ui, p, text);
            }
            if preview == Some(Preview::Officer) {
                let missing = missing_powers(v);
                let text = if missing.is_empty() {
                    aurora_i18n::tr!("ui-land-manage-officers-can-all").to_owned()
                } else {
                    aurora_i18n::tr!("ui-land-manage-officers-cannot", powers = missing.join(", "))
                };
                crate::ui::sheet::lock_line(ui, p, &text);
                ui.add_space(8.0);
            }
            let sec = s.manage_sec;
            title(ui, &e, s, sec, world);
            for w in worth.iter().filter(|w| w.sections.contains(&sec)) {
                worth_card(ui, p, s, world, &parcel, w);
            }
            if !lock && let Some(m) = missing_power(v, sec.power()) {
                crate::ui::sheet::lock_line(ui, p, &m);
                ui.add_space(8.0);
            }
            streams_changed = super::sections::show(ui, &e, s, world, pics, streams, sec);
            ui.add_space(12.0);
        });

    // the bottom bar, the review, what the rows asked
    footer(ui, &e, s, foot, pane, preview, time);
    if s.review {
        review(ui.ctx(), &e, s, &stage, &parcel);
    }
    let mut put_back = std::mem::take(&mut s.put_back);
    put_back.extend(e.put_back.take());
    if !put_back.is_empty()
        && let Some(stage) = world.land.capture.as_mut()
    {
        for set in put_back {
            match set {
                Setting::AutoReturn => stage.clean_time = None,
                Setting::DayCycle => stage.day = None,
                Setting::Experiences => {
                    s.restore_experiences = true;
                }
                other => {
                    let (f, b) = other.covers();
                    stage.put_back(f, b);
                }
            }
        }
        tidy(stage);
    }
    streams_changed
}

/// The section's title, its sentence, and "Put back all" when it has
/// changes.
fn title(ui: &mut egui::Ui, e: &Env, s: &mut LandUi, sec: Section, world: &World) {
    let p = e.p;
    ui.horizontal(|ui| {
        ui.label(semibold(ui, sec.label(), 28.0, p.ink));
        let mine: Vec<Setting> = Setting::ALL
            .into_iter()
            .filter(|set| set.section() == sec && e.changed.contains(set))
            .collect();
        if !mine.is_empty() {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if widgets::action_button(
                    ui,
                    p,
                    "arrow-back-up",
                    aurora_i18n::tr!("ui-land-m-put-back-all"),
                    widgets::ActionKind::Flat,
                    vec2(0.0, 28.0),
                )
                .clicked()
                {
                    s.put_back.extend(mine);
                }
            });
        }
    });
    ui.add_space(4.0);
    let lede = super::sections::lede(sec, e, world);
    let width = ui.available_width().min(780.0);
    let g = ui.painter().layout(lede, egui::FontId::proportional(14.0), p.muted, width);
    let (rect, _) = ui.allocate_exact_size(g.size(), Sense::hover());
    ui.painter().galley(rect.min, g, p.muted);
    ui.add_space(14.0);
}

/// "Worth a look": an amber card with the fix it offers.
fn worth_card(ui: &mut egui::Ui, p: &Palette, s: &mut LandUi, world: &mut World, parcel: &ParcelInfo, w: &super::settings::Worth) {
    let width = ui.available_width();
    let top = ui.cursor().min;
    let face = ui.painter().add(Shape::Noop);
    let inner = Rect::from_min_size(top + vec2(44.0, 12.0), vec2(width - 44.0 - 16.0, 100.0));
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(inner)
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    let fix_label = match w.fix {
        Fix::AutoReturn(m) => aurora_i18n::tr!("ui-land-m-fix-auto-return", time = super::settings::minutes_words(m)),
        Fix::OwnTerrain => aurora_i18n::tr!("ui-land-m-fix-terrain").to_owned(),
    };
    let fix_w = child
        .painter()
        .layout_no_wrap(fix_label.clone(), egui::FontId::proportional(13.0), p.ink)
        .size()
        .x
        + 40.0;
    let text_w = (inner.width() - fix_w - 12.0).max(120.0);
    let text_rect = child
        .vertical(|ui| {
            ui.set_width(text_w);
            ui.spacing_mut().item_spacing.y = 3.0;
            let g = caps_galley(ui, aurora_i18n::tr!("ui-land-m-worth-a-look"), 10.5, p.amber);
            let (r, _) = ui.allocate_exact_size(g.size(), Sense::hover());
            ui.painter().galley(r.min, g, p.amber);
            ui.add(egui::Label::new(egui::RichText::new(w.text).size(12.5).color(p.amber)).wrap());
        })
        .response
        .rect;
    child.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
        if widgets::action_button(ui, p, "", &fix_label, widgets::ActionKind::Flat, vec2(0.0, 30.0)).clicked() {
            match w.fix {
                Fix::AutoReturn(m) => {
                    if let Some(stage) = world.land.capture.as_mut() {
                        stage.set_clean_time(parcel.other_clean_time, m);
                    }
                }
                Fix::OwnTerrain => {
                    world.land.update(|u| u.flags &= !aurora_net::parcel_flags::ALLOW_TERRAFORM);
                }
            }
            s.manage_flash = Some((
                if matches!(w.fix, Fix::AutoReturn(_)) {
                    Setting::AutoReturn
                } else {
                    Setting::Terrain
                },
                ui.input(|i| i.time),
            ));
        }
    });
    let h = text_rect.height().max(30.0) + 24.0;
    let rect = Rect::from_min_size(top, vec2(width, h));
    ui.painter().set(face, card_shape(ui, p, rect, true));
    icon_at(
        ui,
        "alert-triangle-filled",
        pos2(rect.left() + 22.0, rect.center().y),
        16.0,
        p.amber,
    );
    ui.allocate_rect(rect, Sense::hover());
    ui.add_space(GAP);
}

/// The search of the settings, Ctrl+F.
fn find_field(ui: &mut egui::Ui, p: &Palette, s: &mut LandUi, width: f32) {
    let (rect, _) = ui.allocate_exact_size(vec2(width, 32.0), Sense::hover());
    crate::ui::board::search(ui, p, rect, &mut s.manage_find, aurora_i18n::tr!("ui-land-m-find-hint"));
}

/// What the search finds: each setting with its section; a click opens
/// its section and makes it glow.
fn results(ui: &mut egui::Ui, p: &Palette, s: &mut LandUi, sections: &[Section], time: f64) {
    let found: Vec<Setting> = Setting::ALL
        .into_iter()
        .filter(|set| sections.contains(&set.section()) && set.matches(&s.manage_find))
        .collect();
    if found.is_empty() {
        ui.add_space(6.0);
        ui.label(
            egui::RichText::new(aurora_i18n::tr!("ui-land-m-find-none"))
                .size(12.5)
                .color(p.muted),
        );
        return;
    }
    let width = ui.available_width();
    for set in found {
        let (rect, r) = ui.allocate_exact_size(vec2(width, 42.0), Sense::click());
        if r.hovered() {
            ui.painter()
                .rect_filled(rect, ui.visuals().widgets.inactive.corner_radius, p.raised.gamma_multiply(0.6));
        }
        icon_at(ui, set.icon(), pos2(rect.left() + 18.0, rect.center().y), 15.0, p.violet_light);
        let name = ui.painter().layout_job(semibold(ui, set.name(), 13.0, p.ink));
        let sec = ui
            .painter()
            .layout_no_wrap(set.section().label().to_owned(), egui::FontId::proportional(11.5), p.muted);
        let name_h = name.size().y;
        ui.painter().galley(pos2(rect.left() + 36.0, rect.top() + 5.0), name, p.ink);
        ui.painter()
            .galley(pos2(rect.left() + 36.0, rect.top() + 7.0 + name_h), sec, p.muted);
        if r.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
            s.manage_sec = set.section();
            s.manage_flash = Some((set, time));
            s.manage_find.clear();
        }
    }
}

/// The sidebar: the search, then each section with its icon, its state,
/// its changes counted on the icon and an amber dot when something there
/// is worth a look. In a compact window, the icons only.
#[allow(clippy::too_many_arguments)]
fn sidebar(ui: &mut egui::Ui, e: &Env, s: &mut LandUi, side: Rect, sections: &[Section], worth: &[super::settings::Worth], has_day: bool) {
    let p = e.p;
    let compact = e.compact();
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(side)
            .layout(egui::Layout::top_down(egui::Align::Min)),
    );
    let ui = &mut child;
    ui.spacing_mut().item_spacing.y = 4.0;
    if !compact {
        find_field(ui, p, s, side.width());
        ui.add_space(10.0);
        if !s.manage_find.trim().is_empty() {
            let time = ui.input(|i| i.time);
            egui::ScrollArea::vertical()
                .id_salt("about_land_manage_found")
                .auto_shrink([false, false])
                .show(ui, |ui| results(ui, p, s, sections, time));
            return;
        }
    }
    let radius = ui.visuals().window_corner_radius;
    let button_radius = ui.visuals().widgets.inactive.corner_radius;
    for sec in sections {
        let count = Setting::ALL
            .iter()
            .filter(|set| set.section() == *sec && e.changed.contains(set))
            .count();
        let worth_here = worth.iter().any(|w| w.sections.contains(sec));
        let lit = s.manage_sec == *sec;
        let h = if compact { 46.0 } else { 50.0 };
        let (rect, r) = ui.allocate_exact_size(vec2(side.width(), h), Sense::click());
        if lit {
            ui.painter().rect_filled(rect, button_radius, p.raised.gamma_multiply(0.75));
        } else if r.hovered() {
            ui.painter().rect_filled(rect, button_radius, p.raised.gamma_multiply(0.35));
        }
        let tile = Rect::from_center_size(
            pos2(rect.left() + if compact { side.width() / 2.0 } else { 26.0 }, rect.center().y),
            Vec2::splat(32.0),
        );
        let tile_face = if lit { p.violet.gamma_multiply(0.35) } else { p.field };
        ui.painter().rect_filled(tile, radius, tile_face);
        icon_at(ui, sec.icon(), tile.center(), 16.0, if lit { p.ink } else { p.violet_light });
        if count > 0 {
            let at = tile.right_top() + vec2(-1.0, 1.0);
            ui.painter().circle_filled(at, 8.0, p.violet);
            let g = ui
                .painter()
                .layout_no_wrap(count.to_string(), egui::FontId::proportional(10.5), p.on_accent);
            ui.painter().galley(at - g.size() / 2.0, g, p.on_accent);
        }
        if worth_here {
            let at = tile.right_bottom() + vec2(-1.0, -1.0);
            ui.painter().circle_filled(at, 4.5, p.amber);
            ui.painter().circle_stroke(at, 4.5, Stroke::new(1.5, p.navy));
        }
        if !compact {
            let x = tile.right() + 12.0;
            let w = rect.right() - x - 6.0;
            let name = ui.painter().layout_job(semibold(
                ui,
                sec.label(),
                14.0,
                if lit { p.ink } else { p.ink.gamma_multiply(0.82) },
            ));
            let (state, ink) = if worth_here {
                (aurora_i18n::tr!("ui-land-m-worth-a-look-short").to_owned(), p.amber)
            } else {
                (super::settings::state_line(*sec, e.parcel, &e.now, has_day), p.muted)
            };
            let state_h = 15.0;
            let total = name.size().y + 1.0 + state_h;
            let y = rect.center().y - total / 2.0;
            let name_h = name.size().y;
            ui.painter().galley(pos2(x, y), name, p.ink);
            widgets::paint_elided(
                ui,
                &state,
                pos2(x, y + name_h + 1.0 + state_h / 2.0),
                w,
                egui::FontId::proportional(12.0),
                ink,
            );
        }
        let r = if compact { r.on_hover_text(sec.label()) } else { r };
        if r.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
            s.manage_sec = *sec;
        }
    }
}

/// The bottom bar: nothing waiting, the changes waiting with Discard and
/// The size of a 32 px text button that shows all of `label`: a sized
/// button cuts its text to the width it is given, and a width of 0 left
/// only "…". Measured in the wider of the fonts the buttons may use (the
/// controls' font, which a larger interface text replaces, and the
/// semibold), plus the theme's padding on both sides.
fn fit(ui: &egui::Ui, label: &str) -> Vec2 {
    let width = |font: egui::FontId| {
        ui.painter()
            .layout_no_wrap(label.to_owned(), font, egui::Color32::PLACEHOLDER)
            .size()
            .x
    };
    let text = width(widgets::control_font(ui, 12.0)).max(width(egui::FontId::new(12.0, crate::ui::fonts::semibold(ui.ctx()))));
    let pad = ui.spacing().button_padding.x;
    vec2((text + 2.0 * pad + 4.0).ceil().max(64.0), 32.0)
}

/// "Review and save", or the undo of the last save.
#[allow(clippy::too_many_arguments)]
fn footer(ui: &mut egui::Ui, e: &Env, s: &mut LandUi, foot: Rect, pane: Rect, preview: Option<Preview>, time: f64) {
    let p = e.p;
    foot_face(ui, p, foot);
    let inner = Rect::from_min_max(pos2(pane.left(), foot.top()), pos2(pane.right() - 8.0, foot.bottom()));
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(inner)
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    child.set_clip_rect(foot);
    let ui = &mut child;
    ui.spacing_mut().item_spacing.x = 8.0;
    let count = e.changed.len();
    let saved = s.undo.as_ref().is_some_and(|(_, at)| time - at < UNDO_FOR);
    if s.undo.is_some() && !saved {
        s.undo = None;
    }
    if preview.is_some() || e.lock {
        widgets::glyph(ui, "eye-filled", p.muted, 15.0);
        ui.label(
            egui::RichText::new(aurora_i18n::tr!("ui-land-m-foot-locked"))
                .size(12.5)
                .color(p.muted),
        );
    } else if count > 0 {
        let (dot, _) = ui.allocate_exact_size(Vec2::splat(10.0), Sense::hover());
        ui.painter().circle_filled(dot.center(), 4.0, p.violet_light);
        ui.label(semibold(
            ui,
            &aurora_i18n::tr!("ui-land-m-foot-changes", n = count as i64),
            13.0,
            p.ink,
        ));
        if e.size != Size::Compact {
            let mut where_: Vec<&str> = Vec::new();
            for set in Setting::ALL {
                if e.changed.contains(&set) && !where_.contains(&set.section().label()) {
                    where_.push(set.section().label());
                }
            }
            ui.label(egui::RichText::new(where_.join(", ")).size(12.0).color(p.muted));
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let label = aurora_i18n::tr!("ui-land-m-review-and-save");
            if widgets::primary_button_sized(ui, p, label, fit(ui, label))
                .on_hover_text(aurora_i18n::tr!("ui-land-m-review-tip"))
                .clicked()
            {
                s.review = true;
            }
            if widgets::flat_button_sized(
                ui,
                p,
                aurora_i18n::tr!("ui-land-m-discard"),
                fit(ui, aurora_i18n::tr!("ui-land-m-discard")),
            )
            .clicked()
            {
                s.discard_now = true;
            }
        });
    } else if saved {
        widgets::glyph(ui, "circle-check-filled", p.teal, 15.0);
        ui.label(semibold(ui, aurora_i18n::tr!("ui-land-m-foot-saved"), 13.0, p.ink));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if widgets::action_button(
                ui,
                p,
                "arrow-back-up",
                aurora_i18n::tr!("ui-land-m-undo"),
                widgets::ActionKind::Flat,
                vec2(0.0, 32.0),
            )
            .clicked()
            {
                s.undo_now = true;
            }
        });
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(500));
    } else {
        widgets::glyph(ui, "circle-check-filled", p.teal, 15.0);
        ui.label(
            egui::RichText::new(aurora_i18n::tr!("ui-land-m-foot-quiet"))
                .size(12.5)
                .color(p.muted),
        );
    }
}

/// The review before saving: each change with what it was and its risk,
/// "Keep old" to drop one; Save sends them all.
fn review(ctx: &egui::Context, e: &Env, s: &mut LandUi, stage: &Stage, parcel: &ParcelInfo) {
    let p = e.p;
    let list = changed_settings(stage);
    if list.is_empty() {
        s.review = false;
        if s.closing {
            s.closing = false;
            s.close_now = true;
        }
        return;
    }
    let mut keep_editing = false;
    widgets::Modal::new(egui::Id::unique("about_land_review")).show(ctx, |ui| {
        ui.set_width(520.0);
        ui.spacing_mut().item_spacing.y = 6.0;
        let g = caps_galley(ui, aurora_i18n::tr!("ui-land-m-review-caption"), 10.5, p.muted);
        let (r, _) = ui.allocate_exact_size(g.size(), Sense::hover());
        ui.painter().galley(r.min, g, p.muted);
        ui.label(semibold(
            ui,
            &aurora_i18n::tr!("ui-land-m-review-title", n = list.len() as i64, name = parcel.name.clone()),
            20.0,
            p.ink,
        ));
        ui.add_space(6.0);
        egui::ScrollArea::vertical().max_height(380.0).show(ui, |ui| {
            for set in &list {
                let width = ui.available_width();
                let top = ui.cursor().min;
                let face = ui.painter().add(Shape::Noop);
                let inner = Rect::from_min_size(top + vec2(40.0, 10.0), vec2(width - 40.0 - 12.0, 200.0));
                let mut child = ui.new_child(
                    egui::UiBuilder::new()
                        .max_rect(inner)
                        .layout(egui::Layout::top_down(egui::Align::Min)),
                );
                child.spacing_mut().item_spacing.y = 2.0;
                let keep_w = 90.0;
                let text_w = inner.width() - keep_w;
                let now = format!("{}: {}", set.name(), set.words(e.parcel, &e.now));
                let mut job = semibold(&child, &now, 13.5, p.ink);
                job.wrap.max_width = text_w;
                child.label(job);
                child.add(
                    egui::Label::new(
                        egui::RichText::new(aurora_i18n::tr!("ui-land-m-review-was", value = set.words(e.was, &e.before)))
                            .size(12.0)
                            .color(p.muted),
                    )
                    .wrap(),
                );
                if let Some(risk) = set.risk(e.parcel, e.was, &e.now) {
                    child.add_space(4.0);
                    child.horizontal_wrapped(|ui| {
                        ui.set_max_width(text_w);
                        widgets::glyph(ui, "alert-triangle-filled", p.amber, 12.0);
                        ui.label(egui::RichText::new(risk).size(12.0).color(p.amber));
                    });
                }
                let h = child.min_rect().height() + 20.0;
                let rect = Rect::from_min_size(top, vec2(width, h));
                ui.painter().set(face, card_shape(ui, p, rect, false));
                icon_at(ui, set.icon(), pos2(rect.left() + 20.0, rect.top() + 19.0), 15.0, p.violet_light);
                let keep = Rect::from_min_size(pos2(rect.right() - keep_w - 8.0, rect.top() + 8.0), vec2(keep_w, 28.0));
                let mut b = ui.new_child(
                    egui::UiBuilder::new()
                        .max_rect(keep)
                        .layout(egui::Layout::right_to_left(egui::Align::Center)),
                );
                if widgets::flat_button(&mut b, p, aurora_i18n::tr!("ui-land-m-keep-old")).clicked() {
                    s.put_back.push(*set);
                }
                ui.allocate_rect(rect, Sense::hover());
                ui.add_space(6.0);
            }
        });
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            if s.closing
                && widgets::action_button(
                    ui,
                    p,
                    "",
                    aurora_i18n::tr!("ui-land-m-discard-close"),
                    widgets::ActionKind::FlatDanger,
                    vec2(0.0, 32.0),
                )
                .clicked()
            {
                s.discard_now = true;
                s.review = false;
                s.closing = false;
                s.close_now = true;
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let save = aurora_i18n::tr!("ui-land-m-save-n", n = list.len() as i64);
                if widgets::primary_button_sized(ui, p, &save, fit(ui, &save)).clicked() {
                    s.save_now = true;
                    s.review = false;
                    if s.closing {
                        s.closing = false;
                        s.close_now = true;
                    }
                }
                if widgets::flat_button_sized(
                    ui,
                    p,
                    aurora_i18n::tr!("ui-land-m-keep-editing"),
                    fit(ui, aurora_i18n::tr!("ui-land-m-keep-editing")),
                )
                .clicked()
                {
                    keep_editing = true;
                }
            });
        });
    });
    if keep_editing || ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
        s.review = false;
        s.closing = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use aurora_net::GroupMembership;
    use aurora_net::land::OS_LEASE_PENDING;
    use uuid::Uuid;

    #[test]
    fn footer_buttons_show_their_whole_label() {
        let ctx = egui::Context::default();
        let p = crate::theme::Theme::default().palette();
        for label in ["Review and save", "Vérifier et enregistrer", "確認して保存", "Discard"] {
            let mut cut = true;
            crate::ui::login::test_output(ctx.run_ui(egui::RawInput::default(), |ui| {
                let size = fit(ui, label);
                let r = widgets::primary_button_sized(ui, &p, label, size);
                // the button keeps its size, and its text fits inside the padding
                let room = r.rect.width() - 2.0 * ui.spacing().button_padding.x;
                let text = ui
                    .painter()
                    .layout_no_wrap(label.to_owned(), widgets::control_font(ui, 12.0), p.ink)
                    .size()
                    .x;
                cut = r.rect.width() < size.x - 0.5 || text > room;
            }));
            assert!(!cut, "{label} is cut");
        }
    }

    fn view(parcel: ParcelInfo, agent: Uuid, groups: Vec<GroupMembership>) -> View {
        View {
            parcel: Some(std::sync::Arc::new(parcel)),
            handle: 0,
            region: None,
            agent,
            god: false,
            groups,
            same_region: true,
            now: 0,
        }
    }

    fn member(group: Uuid, powers: u64) -> GroupMembership {
        GroupMembership {
            id: group,
            name: "Aurora Builders".into(),
            insignia: Uuid::nil(),
            powers,
            accept_notices: true,
            list_in_profile: true,
            contribution: 0,
        }
    }

    /// The banner says why nothing can be changed, and is gone as soon as
    /// one setting can.
    #[test]
    fn the_banner_names_who_may_change_the_parcel() {
        let (me, other, group) = (Uuid::from_u128(1), Uuid::from_u128(2), Uuid::from_u128(9));
        let leased = |owner: Uuid| ParcelInfo {
            owner_id: owner,
            group_id: group,
            is_group_owned: owner == group,
            status: OS_LEASED,
            ..Default::default()
        };
        assert_eq!(lock_banner(&view(leased(me), me, Vec::new()), None, "AB"), None, "the owner");
        assert!(
            lock_banner(&view(leased(me), me, Vec::new()), Some(Preview::Visitor), "AB").is_some(),
            "the owner's visitor preview"
        );
        let officer = view(leased(group), me, vec![member(group, powers::LAND_OPTIONS)]);
        assert_eq!(lock_banner(&officer, None, "AB"), None);
        let plain = view(leased(group), me, vec![member(group, 0)]);
        assert_eq!(
            lock_banner(&plain, None, "AB"),
            Some(aurora_i18n::tr!("ui-land-manage-lock-group", group = "AB".to_string()))
        );
        assert_eq!(
            lock_banner(&view(leased(other), me, Vec::new()), None, "AB").as_deref(),
            Some(aurora_i18n::tr!("ui-land-manage-lock-owner"))
        );
        // a purchase waiting for approval
        let pending = ParcelInfo {
            status: OS_LEASE_PENDING,
            ..leased(me)
        };
        assert_eq!(
            lock_banner(&view(pending, me, Vec::new()), None, "AB").as_deref(),
            Some(aurora_i18n::tr!(
                "ui-land-general-you-must-approve-your-purchase-before-editing-this-land"
            ))
        );
        // an officer without terraforming learns which power is missing
        assert_eq!(missing_power(&officer, powers::LAND_OPTIONS), None);
        assert_eq!(
            missing_power(&officer, powers::LAND_EDIT),
            Some(aurora_i18n::tr!(
                "ui-land-manage-missing-power",
                power = aurora_i18n::tr!("ui-land-power-edit").to_string()
            ))
        );
    }

    /// The access choice sets the boxes of the Access tab.
    #[test]
    fn the_access_choice_is_the_access_checkboxes() {
        let open = AccessState {
            public: true,
            group: false,
            payment: false,
            age: true,
            pass: true,
            pass_group: false,
            price: 88,
            hours: 1.0,
        };
        assert_eq!(access_choice(&open), 0);
        let group = with_access_choice(open, 1, true);
        assert!(!group.public && group.group && group.age);
        assert_eq!(access_choice(&group), 1);
        // no group on the parcel: the list only
        let no_group = with_access_choice(open, 1, false);
        assert_eq!(access_choice(&no_group), 2);
        let list = with_access_choice(group, 2, true);
        assert!(!list.public && !list.group);
        assert_eq!(access_choice(&with_access_choice(list, 0, true)), 0);
    }

    #[test]
    fn the_split_bar_shows_every_part() {
        let w = split_widths([47, 12, 2], 3750, 750.0, 4.0);
        assert!((w[0] - 47.0 / 3750.0 * 750.0).abs() < 1e-3);
        assert_eq!(w[2], 4.0, "a few objects stay visible");
        assert!((w.iter().sum::<f32>() - 750.0).abs() < 1e-3);
        // over the capacity: the parts fill the bar
        let over = split_widths([100, 0, 0], 50, 100.0, 4.0);
        assert_eq!(over, [100.0, 0.0, 0.0, 0.0]);
        assert_eq!(
            parcel_capacity(
                &ParcelInfo {
                    max_prims: 3750,
                    prim_bonus: 2.0,
                    ..Default::default()
                },
                5000
            ),
            5000
        );
    }

    #[test]
    fn landing_heading_like_the_options_tab() {
        assert_eq!(heading(Vec3::new(1.0, 0.0, 0.0)), 90);
        assert_eq!(heading(Vec3::new(0.0, 1.0, 0.0)), 0);
    }

    #[test]
    fn every_section_needs_a_named_power() {
        for sec in Section::ALL {
            assert!(!power_name(sec.power()).is_empty(), "{sec:?}");
            assert!(!sec.label().is_empty(), "{sec:?}");
        }
        assert_eq!(environment_choice(&EnvState::None), 0);
        let custom = crate::world::land::EnvSummary {
            has_day: true,
            ..Default::default()
        };
        assert_eq!(environment_choice(&EnvState::Ready(custom)), 1);
    }

    /// A flag the panels always send the same way does not keep the stage
    /// alive once its setting is put back.
    #[test]
    fn a_stage_without_a_setting_is_emptied() {
        use aurora_net::parcel_flags as pf;
        let real = ParcelInfo {
            local_id: 1,
            flags: pf::ALLOW_FLY,
            ..Default::default()
        };
        let mut st = Stage::default();
        st.update(&real, |u| u.flags = (u.flags & !pf::ALLOW_FLY) | pf::ALLOW_LANDMARK);
        assert_eq!(changed_settings(&st), vec![Setting::Fly]);
        let (f, b) = Setting::Fly.covers();
        st.put_back(f, b);
        assert!(!st.is_empty(), "the landmark bit is left");
        tidy(&mut st);
        assert!(st.is_empty());
    }
}

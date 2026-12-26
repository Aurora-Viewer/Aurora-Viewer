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
//! and Environment tabs, in eight sections a list at the left names with
//! their changes; one section at a time, each setting one row of the same
//! shape (its name and a line, its control at the right). The rules and the
//! messages are the panels' (LLPanelLandGeneral, LLPanelLandOptions,
//! LLPanelLandObjects, LLPanelLandMedia, LLPanelLandAudio, LLPanelLandAccess,
//! LLPanelLandExperiences, LLPanelLandEnvironment): the same state and
//! commit code as the classic panes (`options::Shown`, `access::AccessState`…).
//!
//! Unlike the reference viewers, nothing is sent while a control moves: the
//! changes wait in a stage (`world/land_stage.rs`) until Save, whose sheet
//! lists them with what they put at risk, then sends one update; an undo
//! stays offered for a few seconds. The pages are `sections.rs`, what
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
use aurora_net::land::ParcelUpdate;
use aurora_net::parcel_flags as pf;
use egui::{Color32, CornerRadius, Rect, Sense, Shape, Vec2, pos2, vec2};
use glam::Vec3;
use std::collections::{HashMap, HashSet};

/// The cards and the banner the other pages share.
pub(super) use crate::ui::sheet::{card_begin, card_end, lock_bar};

/// How long "Undo" stays offered after a save (s).
const UNDO_FOR: f64 = 10.0;
/// How long an undo that was sent is kept, to be offered again should the
/// region not have taken it (s): its answer comes with the parcel's next
/// refresh, 5 s later at the soonest (`world::land`).
const UNDO_SENT_FOR: f64 = 30.0;
/// How long a setting a "Worth a look" fix changed glows (s).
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
            Section::Options => aurora_i18n::tr!("ui-land-m-sec-rules"),
            Section::Objects => aurora_i18n::tr!("ui-land-m-sec-objects"),
            Section::Media => aurora_i18n::tr!("ui-land-m-sec-media"),
            Section::Experiences => aurora_i18n::tr!("ui-land-manage-experiences"),
            Section::Environment => aurora_i18n::tr!("ui-land-m-sec-environment"),
            Section::Ownership => aurora_i18n::tr!("ui-land-m-sec-ownership"),
        }
    }

    /// What the section holds, under its name.
    pub(super) fn lede(self) -> &'static str {
        match self {
            Section::General => aurora_i18n::tr!("ui-land-m-holds-general"),
            Section::Access => aurora_i18n::tr!("ui-land-m-holds-access"),
            Section::Options => aurora_i18n::tr!("ui-land-m-holds-rules"),
            Section::Objects => aurora_i18n::tr!("ui-land-m-holds-objects"),
            Section::Media => aurora_i18n::tr!("ui-land-m-holds-media"),
            Section::Experiences => aurora_i18n::tr!("ui-land-m-holds-experiences"),
            Section::Environment => aurora_i18n::tr!("ui-land-m-holds-environment"),
            Section::Ownership => aurora_i18n::tr!("ui-land-m-holds-ownership"),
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
    if v.purchase_pending() {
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

/// Ownership has something for the agent, who may hold no power on the
/// parcel: its sale or its abandonment for the estate's managers, its
/// return for the region's owner, the deed for an officer of its group. `real`: the parcel the simulator has.
pub(super) fn ownership_open(v: &View, real: &ParcelInfo, preview: Option<Preview>) -> bool {
    preview.is_none()
        && (v.can_sell() || v.can_release() || v.can_reclaim() || (v.can_allow_deed() && !v.purchase_pending()) || v.can_deed(real))
}

/// Whether every change of `changed` is still the agent's to send: the
/// sale and the deed by their own rules, which need no power on the
/// parcel, the other settings while the page is not locked. None of them
/// while the agent's purchase waits for approval.
fn can_save<'a>(v: &View, changed: impl IntoIterator<Item = &'a Setting>) -> bool {
    if v.purchase_pending() {
        return false;
    }
    let open = lock_banner(v, None, "").is_none();
    changed.into_iter().all(|s| match s {
        Setting::Sale => v.can_sell(),
        Setting::AllowDeed | Setting::Contribute => v.can_allow_deed(),
        _ => open,
    })
}

/// A "Worth a look" fix is offered to who may change its setting.
fn can_fix(v: &View, fix: Fix) -> bool {
    match fix {
        Fix::AutoReturn(_) => [
            powers::LAND_RETURN_GROUP_OWNED,
            powers::LAND_RETURN_GROUP_SET,
            powers::LAND_RETURN_NON_GROUP,
        ]
        .into_iter()
        .any(|power| v.can(power)),
        Fix::OwnTerrain => v.can(powers::LAND_EDIT),
    }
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

/// The flags a panel sends the same way along with its settings, as the
/// reference viewers' onCommitAny do (LLPanelLandOptions: landmarks
/// allowed, publish off; LLPanelLandAccess: the ban list on), and the
/// settings they go with.
const RIDE_ALONG: [(u32, &[Setting]); 2] = {
    use Setting::*;
    [
        (
            pf::ALLOW_LANDMARK | pf::ALLOW_PUBLISH,
            &[InSearch, Rating, Fly, Build, ObjectEntry, Scripts, Terrain, Safe, Push],
        ),
        (pf::USE_BAN_LIST, &[Access, Age, Payment, Passes]),
    ]
};

/// Keep in the stage only what a staged setting shows, and the flags that
/// ride along with it: a flag one control set along the way leaves with
/// that setting, and is never sent unreviewed with another one.
pub(super) fn tidy(stage: &mut Stage) {
    let changed = changed_settings(stage);
    let (fields, mut bits) = changed.iter().map(|s| s.covers()).fold((0, 0), |(f, b), (cf, cb)| (f | cf, b | cb));
    for (extra, with) in RIDE_ALONG {
        if with.iter().any(|s| changed.contains(s)) {
            bits |= extra;
        }
    }
    stage.fields &= fields;
    stage.bits &= bits;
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
    /// Nothing can be changed (a preview or no right at all), except by the
    /// rights of its own that Ownership checks.
    pub lock: bool,
    /// Someone else's view of the window: nothing at all can be changed.
    pub preview: bool,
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

const PAD_X: f32 = 12.0;
const PAD_Y: f32 = 8.0;
/// A row's least height: one line of words beside a control.
const ROW_H: f32 = 42.0;
/// Between a row's words and its control.
const CTRL_GAP: f32 = 14.0;
/// The least room a row's words keep beside the control; less puts the
/// control under them.
const TEXT_MIN: f32 = 110.0;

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
            name: setting.name(),
            says,
            setting: Some(setting),
            tall: false,
            danger: false,
        }
    }

    pub(super) fn plain(name: &'a str, says: &'a str) -> Line<'a> {
        Line {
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

    /// The row of a setting, on one line as round 23 draws it: its name,
    /// its sentence cut to one line, "Was …" with "Put back" when it is
    /// changed and its risk under them; the control at the right, under
    /// the words only when the row leaves them less than `TEXT_MIN`.
    pub(super) fn row(&mut self, e: &Env, line: Line, control: impl FnOnce(&mut egui::Ui)) {
        self.row_dyn(e, line, &mut crate::ui::widgets::dyn_once(control));
    }

    /// `row` for every setting: one copy, not one per control
    /// (`widgets::dyn_body`).
    fn row_dyn(&mut self, e: &Env, line: Line, control: &mut dyn FnMut(&mut egui::Ui)) {
        let p = e.p;
        self.divider(p);
        let ui = &mut *self.ui;
        let width = ui.available_width();
        let origin = ui.cursor().min;
        let changed = line.setting.is_some_and(|set| e.changed.contains(&set));
        // the control's size as last drawn: the words take the room it leaves
        let size_id = ui.scope_id().with(("row-control", line.name));
        let ctrl_size = ui.data(|d| d.get_temp::<Vec2>(size_id)).unwrap_or(vec2(120.0, 26.0));
        let inner_w = width - PAD_X * 2.0;
        let under = ctrl_size.x > inner_w - CTRL_GAP - TEXT_MIN;
        let text_w = if under { inner_w } else { inner_w - CTRL_GAP - ctrl_size.x }.max(60.0);
        let one_line = |ui: &egui::Ui, text: String, size: f32, ink: Color32, w: f32| {
            let mut job = egui::text::LayoutJob::simple_singleline(text, egui::FontId::proportional(size), ink);
            job.wrap = egui::text::TextWrapping::truncate_at_width(w);
            ui.painter().layout_job(job)
        };
        let name_ink = if line.danger { p.danger } else { p.ink };
        let name_g = ui
            .painter()
            .layout(line.name.to_owned(), egui::FontId::proportional(12.5), name_ink, text_w);
        let says_ink = if line.danger { p.danger.gamma_multiply(0.8) } else { p.muted };
        let says_g = (!line.says.is_empty()).then(|| one_line(ui, line.says.to_owned(), 11.0, says_ink, text_w));
        let back_w = 16.0;
        let was_g = line.setting.filter(|_| changed).map(|set| {
            let was = aurora_i18n::tr!("ui-land-m-was", value = set.words(e.was, &e.before));
            one_line(ui, was, 11.0, p.violet_light, text_w - back_w - 4.0)
        });
        let risk = line.setting.filter(|_| changed).and_then(|set| set.risk(e.parcel, e.was, &e.now));
        let risk_g = risk.map(|r| ui.painter().layout(r, egui::FontId::proportional(11.5), p.amber, text_w - 18.0));
        let mut text_h = name_g.size().y;
        for g in [&says_g, &was_g].into_iter().flatten() {
            text_h += 1.0 + g.size().y;
        }
        if let Some(g) = &risk_g {
            text_h += 4.0 + g.size().y;
        }
        let body_h = if under {
            text_h + 6.0 + ctrl_size.y
        } else {
            text_h.max(ctrl_size.y)
        };
        let row_h = (body_h + PAD_Y * 2.0).max(ROW_H);
        let row = Rect::from_min_size(origin, vec2(width, row_h));
        let text_top = if under || line.tall {
            origin.y + PAD_Y
        } else {
            row.center().y - text_h / 2.0
        };
        let text_left = origin.x + PAD_X;
        // the control, in the room it took last frame: a layout's frames
        // span its whole cross axis, so only the main axis is measured
        // exactly (the height only grows)
        let ctrl_h = ctrl_size.y.max(26.0);
        let right = row.right() - PAD_X;
        // fields fill what they are given: give them up to `control_w`
        let room = e
            .control_w
            .max(ctrl_size.x)
            .min(inner_w - CTRL_GAP - TEXT_MIN)
            .max(ctrl_size.x.min(inner_w));
        let (ctrl_rect, layout) = if under {
            (
                Rect::from_min_size(pos2(text_left, text_top + text_h + 6.0), vec2(inner_w, ctrl_h)),
                egui::Layout::left_to_right(egui::Align::Center).with_main_wrap(true),
            )
        } else if line.tall {
            (
                Rect::from_min_max(pos2(right - room, origin.y + PAD_Y), pos2(right, origin.y + PAD_Y + ctrl_h)),
                egui::Layout::top_down(egui::Align::Max),
            )
        } else {
            let mid = row.center().y;
            (
                Rect::from_min_max(pos2(right - room, mid - ctrl_h / 2.0), pos2(right, mid + ctrl_h / 2.0)),
                egui::Layout::right_to_left(egui::Align::Center),
            )
        };
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(ctrl_rect).layout(layout));
        child.spacing_mut().item_spacing = vec2(6.0, 6.0);
        control(&mut child);
        let mut used = child.min_rect().size();
        if under {
            // a wrapped control's width is the row's: keep the one measured
            // beside the words, so a narrower window can put it back there
            used.x = ctrl_size.x;
        }
        if (used - ctrl_size).abs().max_elem() > 0.5 {
            ui.data_mut(|d| d.insert_temp(size_id, used));
            ui.ctx().request_discard("About Land row: its control's size changed");
        }
        // the glow of a setting just fixed, under everything
        if let Some((set, a)) = e.flash
            && line.setting == Some(set)
        {
            ui.painter()
                .rect_filled(row.shrink(1.0), CornerRadius::ZERO, p.violet.gamma_multiply(0.16 * a));
            if a > 0.98 {
                ui.scroll_to_rect(row, Some(egui::Align::Center));
            }
        }
        let mut y = text_top;
        let name_h = name_g.size().y;
        ui.painter().galley(pos2(text_left, y), name_g, name_ink);
        y += name_h;
        if let Some(g) = says_g {
            y += 1.0;
            let h = g.size().y;
            // the whole sentence when it is cut
            if g.elided {
                let r = Rect::from_min_size(pos2(text_left, y), g.size());
                ui.interact(r, ui.scope_id().with(("row-says", line.name)), Sense::hover())
                    .on_hover_text(line.says);
            }
            ui.painter().galley(pos2(text_left, y), g, says_ink);
            y += h;
        }
        if let Some(w) = was_g {
            y += 1.0;
            let w_size = w.size();
            ui.painter().galley(pos2(text_left, y), w, p.violet_light);
            // "Put back": the arrow after "Was …"
            let back = Rect::from_center_size(
                pos2(text_left + w_size.x + 4.0 + back_w / 2.0, y + w_size.y / 2.0),
                Vec2::splat(back_w),
            );
            let id = ui.scope_id().with(("put-back", line.name));
            let r = ui
                .interact(back, id, Sense::click())
                .on_hover_text(aurora_i18n::tr!("ui-land-m-put-back"))
                .on_hover_cursor(egui::CursorIcon::PointingHand);
            let tint = if r.hovered() { p.ink } else { p.violet_light };
            icon_at(ui, "arrow-back-up", back.center(), 12.0, tint);
            if r.clicked()
                && let Some(set) = line.setting
            {
                e.put_back.borrow_mut().push(set);
            }
            y += w_size.y;
        }
        if let Some(g) = risk_g {
            y += 4.0;
            icon_at(ui, "alert-triangle-filled", pos2(text_left + 6.0, y + 7.5), 12.0, p.amber);
            ui.painter().galley(pos2(text_left + 18.0, y), g, p.amber);
        }
        ui.allocate_rect(row, Sense::hover());
    }

    /// Free content under the last row (a landing point under the routing,
    /// the saved streams under the music).
    pub(super) fn below(&mut self, body: impl FnOnce(&mut egui::Ui)) {
        let ui = &mut *self.ui;
        let width = ui.available_width();
        let origin = ui.cursor().min;
        let rect = Rect::from_min_size(pos2(origin.x + PAD_X, origin.y), vec2(width - PAD_X * 2.0, 100_000.0));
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

/// A choice as round 23's segmented control: each option as wide as its
/// word, the chosen one lit (violet once changed). `options` are (label,
/// why not): a cell with a reason is "—", out of reach. Under a row's words
/// it is at most `width` or the line wide. Some(i) when another cell is
/// clicked.
pub(super) fn choice(
    ui: &mut egui::Ui,
    p: &Palette,
    width: f32,
    options: &[(&str, Option<&str>)],
    selected: usize,
    enabled: bool,
    changed: bool,
) -> Option<usize> {
    const H: f32 = 26.0;
    const INSET: f32 = 2.0;
    let font = egui::FontId::proportional(12.0);
    let galleys: Vec<_> = options
        .iter()
        .map(|(label, na)| {
            let text = if na.is_some() { "—" } else { label };
            ui.painter().layout_no_wrap(text.to_owned(), font.clone(), Color32::PLACEHOLDER)
        })
        .collect();
    let gaps = INSET * 2.0 + INSET * (options.len().saturating_sub(1)) as f32;
    let natural: f32 = galleys.iter().map(|g| g.size().x + 16.0).sum::<f32>() + gaps;
    // beside a row's words it keeps its words whole (the row puts it under
    // them when there is no room); under them, in a wrapping layout, it
    // shrinks to the line
    let limit = if ui.layout().main_wrap {
        width.max(ui.available_width())
    } else {
        natural
    };
    let fit = (limit / natural).min(1.0);
    let (rect, _) = ui.allocate_exact_size(vec2(natural * fit, H), Sense::hover());
    let radius = ui.visuals().widgets.inactive.corner_radius;
    ui.painter().rect_filled(rect, radius, p.field);
    let mut x = rect.left() + INSET;
    let mut out = None;
    for (i, ((_, na), g)) in options.iter().zip(galleys).enumerate() {
        let cell_w = (g.size().x + 16.0) * fit;
        let cell = Rect::from_min_size(pos2(x, rect.top() + INSET), vec2(cell_w, H - INSET * 2.0));
        x += cell_w + INSET;
        let lit = i == selected;
        let id = ui.scope_id().with(("choice", i, rect.min.x as i32, rect.min.y as i32));
        let clickable = enabled && na.is_none() && !lit;
        let r = ui.interact(cell, id, if clickable { Sense::click() } else { Sense::hover() });
        if lit {
            let face = if changed { p.violet } else { p.raised };
            ui.painter().rect_filled(cell, radius, face);
        }
        let ink = if lit && changed {
            p.on_accent
        } else if na.is_some() || !enabled {
            p.muted_dim
        } else if lit || (clickable && r.hovered()) {
            p.ink
        } else {
            p.muted
        };
        ui.painter().galley(cell.center() - g.size() / 2.0, g, ink);
        if let Some(why) = na {
            r.on_hover_text(*why);
        } else if r
            .on_hover_cursor(if clickable {
                egui::CursorIcon::PointingHand
            } else {
                egui::CursorIcon::Default
            })
            .clicked()
        {
            out = Some(i);
        }
    }
    out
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
        Size::Wide => 184.0,
        Size::Compact => 40.0,
    };
    let side = Rect::from_min_size(body.min, vec2(side_w, body.height()));
    let pane = Rect::from_min_max(pos2(side.right() + 16.0, body.top()), body.max);
    // the widest a field or a choice of a row goes
    let control_w = match size {
        Size::Wide => 280.0,
        Size::Compact => 190.0,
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
        let mut worth = super::settings::worth_a_look(&parcel, clean_now);
        worth.retain(|w| can_fix(v, w.fix));
        worth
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
        preview: preview.is_some(),
        group: &group,
        flash,
        day,
        clean_time: clean_now,
        put_back: std::cell::RefCell::new(Vec::new()),
    };
    sidebar(ui, &e, s, side, &sections, &worth);

    // the pane
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(pane)
            .layout(egui::Layout::top_down(egui::Align::Min)),
    );
    child.set_clip_rect(pane.expand2(vec2(0.0, 2.0)).intersect(ui.clip_rect()));
    let mut streams_changed = false;
    crate::ui::scroll_area::ScrollArea::vertical()
        .id_salt(("about_land_manage", s.manage_sec))
        .auto_shrink([false, false])
        .show(&mut child, |ui| {
            ui.set_width(ui.available_width() - 10.0);
            ui.spacing_mut().item_spacing.y = 0.0;
            if let Some(text) = &banner {
                if !ownership_open(v, &was, preview) {
                    lock_bar(ui, p, text);
                } else if s.manage_sec != Section::Ownership {
                    lock_bar(ui, p, text);
                    let own = aurora_i18n::tr!("ui-land-manage-lock-but-ownership", section = Section::Ownership.label());
                    crate::ui::sheet::lock_line(ui, p, &own);
                    ui.add_space(8.0);
                }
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
            title(ui, p, sec);
            for w in worth.iter().filter(|w| w.sections.contains(&sec)) {
                worth_card(ui, p, s, world, &parcel, w);
            }
            // the estate's managers sell the estate's land without the power
            let sells = sec == Section::Ownership && v.can_sell();
            if !lock
                && !sells
                && let Some(m) = missing_power(v, sec.power())
            {
                crate::ui::sheet::lock_line(ui, p, &m);
                ui.add_space(8.0);
            }
            streams_changed = super::sections::show(ui, &e, s, world, pics, streams, sec);
            ui.add_space(12.0);
        });

    // the bottom bar, the review, what the rows asked
    footer(ui, &e, s, foot, preview, time);
    if s.review {
        review(ui.ctx(), &e, s, &stage);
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

/// The section's head: its icon on a violet tile, its name and what it
/// holds.
fn title(ui: &mut egui::Ui, p: &Palette, sec: Section) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 34.0), Sense::hover());
    let tile = Rect::from_min_size(pos2(rect.left(), rect.center().y - 15.0), Vec2::splat(30.0));
    ui.painter()
        .rect_filled(tile, ui.visuals().window_corner_radius, p.violet.gamma_multiply(0.16));
    icon_at(ui, sec.icon(), tile.center(), 16.0, p.violet_light);
    let x = tile.right() + 10.0;
    let name = ui.painter().layout_job(semibold(ui, sec.label(), 15.0, p.ink));
    let name_h = name.size().y;
    let lede_h = 16.0;
    let top = rect.center().y - (name_h + lede_h) / 2.0;
    ui.painter().galley(pos2(x, top), name, p.ink);
    widgets::paint_elided(
        ui,
        sec.lede(),
        pos2(x, top + name_h + lede_h / 2.0),
        rect.right() - x,
        egui::FontId::proportional(12.0),
        p.muted,
    );
    ui.add_space(12.0);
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

/// The sections down the left: each with its icon and name, its changes
/// counted in a violet badge and an amber dot when something there is
/// worth a look. In a compact window, the icons only.
fn sidebar(ui: &mut egui::Ui, e: &Env, s: &mut LandUi, side: Rect, sections: &[Section], worth: &[super::settings::Worth]) {
    let p = e.p;
    let compact = e.compact();
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(side)
            .layout(egui::Layout::top_down(egui::Align::Min)),
    );
    let ui = &mut child;
    ui.spacing_mut().item_spacing.y = 2.0;
    let radius = ui.visuals().widgets.inactive.corner_radius;
    for sec in sections {
        let count = Setting::ALL
            .iter()
            .filter(|set| set.section() == *sec && e.changed.contains(set))
            .count();
        let worth_here = worth.iter().any(|w| w.sections.contains(sec));
        let lit = s.manage_sec == *sec;
        let h = if compact { 34.0 } else { 30.0 };
        let (rect, r) = ui.allocate_exact_size(vec2(side.width(), h), Sense::click());
        if lit {
            ui.painter().rect_filled(rect, radius, p.raised);
        } else if r.hovered() {
            ui.painter().rect_filled(rect, radius, p.raised.gamma_multiply(0.45));
        }
        let ink = if lit || r.hovered() { p.ink } else { p.muted };
        if compact {
            icon_at(ui, sec.icon(), rect.center(), 15.0, ink);
            if count > 0 {
                badge(ui, p, count, rect.right_top() + vec2(-2.0, 6.0));
            }
            if worth_here {
                dot(ui, p, rect.right_bottom() + vec2(-8.0, -8.0));
            }
        } else {
            icon_at(ui, sec.icon(), pos2(rect.left() + 17.0, rect.center().y), 14.0, ink);
            if count > 0 {
                badge(ui, p, count, pos2(rect.right() - 8.0, rect.center().y));
            } else if worth_here {
                dot(ui, p, pos2(rect.right() - 12.0, rect.center().y));
            }
            let x = rect.left() + 34.0;
            widgets::paint_elided(
                ui,
                sec.label(),
                pos2(x, rect.center().y),
                (rect.right() - 30.0 - x).max(20.0),
                egui::FontId::proportional(12.5),
                ink,
            );
        }
        let r = if compact { r.on_hover_text(sec.label()) } else { r };
        if r.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
            s.manage_sec = *sec;
        }
    }
}

/// The count of a section's changes: a violet badge, its right edge and
/// middle at `at`.
fn badge(ui: &egui::Ui, p: &Palette, count: usize, at: egui::Pos2) {
    let font = egui::FontId::new(10.5, crate::ui::fonts::semibold(ui.ctx()));
    let g = ui.painter().layout_no_wrap(count.to_string(), font, p.on_accent);
    let w = (g.size().x + 8.0).max(16.0);
    let rect = Rect::from_min_size(pos2(at.x - w, at.y - 8.0), vec2(w, 16.0));
    ui.painter().rect_filled(rect, ui.visuals().window_corner_radius, p.violet);
    ui.painter().galley(rect.center() - g.size() / 2.0, g, p.on_accent);
}

/// "Worth a look" beside a section: a small amber dot.
fn dot(ui: &egui::Ui, p: &Palette, at: egui::Pos2) {
    ui.painter().circle_filled(at, 3.5, p.amber);
}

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

/// The bottom bar: how the changes stand at the left ("Changes apply when
/// you save.", how many wait, or "Saved" with its undo), Discard and Save
/// at the right, greyed while nothing waits. Save opens the review.
fn footer(ui: &mut egui::Ui, e: &Env, s: &mut LandUi, foot: Rect, preview: Option<Preview>, time: f64) {
    let p = e.p;
    foot_face(ui, p, foot);
    let inner = foot.shrink2(vec2(14.0, 0.0));
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(inner)
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    child.set_clip_rect(foot);
    let ui = &mut child;
    ui.spacing_mut().item_spacing.x = 8.0;
    let count = e.changed.len();
    // a day change waits for the region's answer: not "Saved" before it
    let waiting = s.day_wait.is_some();
    let lasts = if s.undo_sent { UNDO_SENT_FOR } else { UNDO_FOR };
    if !waiting && s.undo.as_ref().is_some_and(|(_, at)| time - at >= lasts) {
        s.undo = None;
    }
    let saved = !waiting
        && s.undo
            .as_ref()
            .is_some_and(|(undo, _)| !s.undo_sent || undo.undoes(e.v.handle, e.was));
    let words = |ui: &mut egui::Ui, text: &str, ink: Color32| {
        ui.label(egui::RichText::new(text).size(12.5).color(ink));
    };
    let savable = can_save(e.v, e.changed);
    // changes made before a right was lost are still there to discard
    let locked = e.lock && count == 0 && !ownership_open(e.v, e.was, None);
    if preview.is_some() || locked {
        widgets::glyph(ui, "eye-filled", p.muted, 14.0);
        words(ui, aurora_i18n::tr!("ui-land-m-foot-locked"), p.muted);
        return;
    }
    if count == 0 && waiting {
        widgets::glyph(ui, "hourglass-filled", p.muted, 14.0);
        words(ui, aurora_i18n::tr!("ui-land-m-foot-waiting"), p.muted);
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(250));
    } else if count > 0 && s.save_refused {
        widgets::glyph(ui, "alert-triangle-filled", p.danger, 14.0);
        words(ui, aurora_i18n::tr!("ui-land-m-day-elsewhere"), p.ink);
    } else if count > 0 {
        words(ui, &aurora_i18n::tr!("ui-land-m-foot-changes", n = count as i64), p.ink);
    } else if saved {
        // a refused Undo stays, with the reason, to try again
        if s.save_refused {
            widgets::glyph(ui, "alert-triangle-filled", p.danger, 14.0);
            words(ui, aurora_i18n::tr!("ui-land-m-undo-elsewhere"), p.ink);
        } else {
            widgets::glyph(ui, "circle-check-filled", p.teal, 14.0);
            words(ui, aurora_i18n::tr!("ui-land-m-foot-saved"), p.ink);
        }
        // greyed once its rights are lost, or when someone sold the land
        // otherwise since
        let undoable = s.undo.as_ref().is_some_and(|(undo, _)| {
            let undo = undo.still_current(e.was);
            !undo.is_empty() && can_save(e.v, &changed_settings(&undo))
        });
        let clicked = crate::ui::sheet::editable(ui, undoable, |ui| {
            widgets::action_button(
                ui,
                p,
                "arrow-back-up",
                aurora_i18n::tr!("ui-land-m-undo"),
                widgets::ActionKind::Flat,
                vec2(0.0, 28.0),
            )
            .clicked()
        });
        if clicked && undoable {
            s.undo_now = true;
        }
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(500));
    } else {
        words(ui, aurora_i18n::tr!("ui-land-m-foot-quiet"), p.muted);
    }
    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
        let any = count > 0;
        let save = aurora_i18n::tr!("common-save");
        crate::ui::sheet::editable(ui, any && savable, |ui| {
            if widgets::primary_button_sized(ui, p, save, fit(ui, save)).clicked() {
                s.review = true;
            }
        });
        let discard = aurora_i18n::tr!("ui-land-m-discard");
        crate::ui::sheet::editable(ui, any, |ui| {
            if widgets::flat_button_sized(ui, p, discard, fit(ui, discard)).clicked() {
                s.discard_now = true;
            }
        });
    });
}

/// "Save N changes?": each change with what it was and what it becomes,
/// its risk, and Revert to drop it; Save sends them all.
fn review(ctx: &egui::Context, e: &Env, s: &mut LandUi, stage: &Stage) {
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
    let mut cancel = false;
    widgets::Modal::new(egui::Id::unique("about_land_review")).show(ctx, |ui| {
        ui.set_width(440.0);
        ui.spacing_mut().item_spacing.y = 0.0;
        ui.label(semibold(
            ui,
            &aurora_i18n::tr!("ui-land-m-review-save", n = list.len() as i64),
            16.0,
            p.ink,
        ));
        ui.add_space(10.0);
        crate::ui::scroll_area::ScrollArea::vertical().max_height(380.0).show(ui, |ui| {
            for (i, set) in list.iter().enumerate() {
                if i > 0 {
                    let (line, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
                    ui.painter().rect_filled(line, CornerRadius::ZERO, p.ink.gamma_multiply(0.05));
                }
                ui.add_space(8.0);
                ui.horizontal_top(|ui| {
                    let revert = aurora_i18n::tr!("ui-land-m-keep-old");
                    let revert_w = fit(ui, revert).x;
                    let text_w = (ui.available_width() - revert_w - 10.0).max(120.0);
                    ui.vertical(|ui| {
                        ui.set_width(text_w);
                        ui.spacing_mut().item_spacing.y = 2.0;
                        ui.label(semibold(ui, set.name(), 12.5, p.ink));
                        let mut job = egui::text::LayoutJob::default();
                        let font = egui::FontId::proportional(12.5);
                        let fmt = |color| egui::TextFormat::simple(font.clone(), color);
                        job.append(&set.words(e.was, &e.before), 0.0, fmt(p.muted));
                        job.append(" → ", 0.0, fmt(p.muted));
                        job.append(&set.words(e.parcel, &e.now), 0.0, fmt(p.ink));
                        job.wrap.max_width = text_w;
                        ui.label(job);
                        if let Some(risk) = set.risk(e.parcel, e.was, &e.now) {
                            ui.add_space(2.0);
                            ui.horizontal_wrapped(|ui| {
                                ui.set_max_width(text_w);
                                ui.spacing_mut().item_spacing.x = 6.0;
                                widgets::glyph(ui, "alert-triangle-filled", p.amber, 12.0);
                                ui.label(egui::RichText::new(risk).size(11.5).color(p.amber));
                            });
                        }
                    });
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
                        if widgets::flat_button_sized(ui, p, revert, vec2(fit(ui, revert).x, 26.0)).clicked() {
                            s.put_back.push(*set);
                        }
                    });
                });
                ui.add_space(8.0);
            }
        });
        ui.add_space(10.0);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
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
                let save = aurora_i18n::tr!("common-save");
                // a right lost meanwhile: Revert or Discard only
                let pressed = crate::ui::sheet::editable(ui, can_save(e.v, &list), |ui| {
                    widgets::primary_button_sized(ui, p, save, fit(ui, save)).clicked()
                });
                if pressed {
                    s.save_now = true;
                    s.review = false;
                    if s.closing {
                        s.closing = false;
                        s.close_now = true;
                    }
                }
                let back = aurora_i18n::tr!("common-cancel");
                if widgets::flat_button_sized(ui, p, back, fit(ui, back)).clicked() {
                    cancel = true;
                }
            });
        });
    });
    if cancel || ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
        s.review = false;
        s.closing = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use aurora_net::GroupMembership;
    use aurora_net::land::OS_LEASE_PENDING;
    use aurora_net::land::OS_LEASED;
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

    /// A flag set along the way by the access controls leaves with them
    /// when they are put back, even while another change keeps the stage.
    #[test]
    fn a_ride_along_flag_leaves_with_its_setting() {
        use aurora_net::parcel_flags as pf;
        let real = ParcelInfo {
            local_id: 1,
            ..Default::default()
        };
        let mut st = Stage::default();
        st.update(&real, |u| {
            u.flags |= pf::DENY_AGEUNVERIFIED | pf::USE_BAN_LIST;
            u.desc = "Quiet".into();
        });
        tidy(&mut st);
        assert_ne!(st.bits & pf::USE_BAN_LIST, 0, "sent with the age rule");
        st.update(&real, |u| u.flags &= !pf::DENY_AGEUNVERIFIED);
        tidy(&mut st);
        assert_eq!(changed_settings(&st), vec![Setting::Description]);
        assert_eq!(st.bits, 0);
    }
}

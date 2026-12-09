//! AURORA_LOD_REPAIR_BAR=1: a bar at the bottom of the screen to judge the
//! generated levels of detail of meshes (Preferences › Graphics,
//! scene/meshes.rs) where it matters, on the grid:
//! - a switch for the whole of it: the two settings together, and a level
//!   of detail factor of its own on each side (2 with the generated
//!   levels, 4 without, by default), to compare what Aurora draws at a low
//!   factor with what the uploaded levels need a high one for;
//! - a switch for each of the two settings, the repair of poor levels and
//!   the lighter version of dense high levels, which what is drawn follows
//!   at once (`Scene::set_lod_options`): the versions of a level are
//!   compared with one click;
//! - next to each, a button that makes the objects drawn that way flash,
//!   with the overlay of a selected face;
//! - a switch for the close-up of avatars (what they wear as uploaded up
//!   close, or from its lighter version at any distance) and the distance
//!   of that close-up in a field (`Scene::worn_near`);
//! - a switch for the triangles no eye can see, left out of the lighter
//!   versions or not (`Scene::lod_shut`, for this run only: it is not a
//!   setting), with the objects drawn without them now;
//! - a button that measures what the outfits of the nearest avatars hide
//!   of what they wear (scene/worn_cover.rs): the triangles no eye outside
//!   reaches, a body under opaque clothes. It draws nothing differently,
//!   and its details go to the log;
//! - a button that counts the layers of what every avatar present wears
//!   (scene/worn_layers.rs): the faces that lie on another one, as the
//!   tattoo layers of a mesh body on its skin, the empty ones and those
//!   that could be merged into the face under them. It draws nothing
//!   differently either, and its details go to the log;
//! - a button that tries the scene without the layers that count found
//!   empty or able to merge (lod_layers_trial.rs): hidden and shown by
//!   turns, each turn measured, to know what drawing them costs;
//! - the frame rate, the time of the graphics card and the triangles drawn,
//!   measured for each combination of the two switches while it is the one
//!   shown;
//! - the processor time of the mesh jobs (repaired levels and lighter
//!   versions) over the last seconds, and the frames that took long then:
//!   what the jobs cost while a region arrives or a switch builds the other
//!   versions. The same is written to the log every `RECENT`.
//!
//! The controls are the bottom of the bar and the measures stand over
//! them: a line that comes in grows the bar upwards, and its left edge is
//! fixed, so that a control stays under the pointer.

use super::App;
use super::lod_layers_trial::{self, HALVES, Step, Trial, Tried};
use crate::scene::worn_cover;
use crate::scene::worn_layers;
use crate::theme::Palette;
use crate::ui::widgets::{self, ActionKind};
use aurora_assets::mesh_lod::cover::Hidden;
use std::collections::VecDeque;
use std::time::{Duration, Instant};

/// How long the objects flash after a button.
const REVEAL: Duration = Duration::from_millis(2400);
/// Frames left out of a mode's means after a switch: the geometries change.
const SETTLE: u32 = 45;
/// Frames a mean looks back on.
const WINDOW: f32 = 240.0;
/// The bounds of the level of detail factor (`Settings::lod_factor`).
const FACTORS: std::ops::RangeInclusive<f32> = 0.5..=4.0;
/// From the middle of the screen to the left edge of the bar.
const HALF_WIDTH: f32 = 300.0;
/// How far back the line of the mesh jobs looks, and how often it is
/// written to the log.
const RECENT: Duration = Duration::from_secs(10);
/// A frame longer than this is a hitch the eye sees (under 20 frames a
/// second).
const SLOW_MS: f32 = 50.0;

/// What one mode cost while it was shown: running means, at one level of
/// detail factor.
#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub struct Cost {
    frames: u32,
    pub factor: f32,
    pub ms: f32,
    pub triangles: f32,
    /// The time of the graphics card, over the frames it was given for
    /// (none without timestamps).
    gpu_frames: u32,
    pub gpu_ms: f32,
}

impl Cost {
    fn add(&mut self, factor: f32, ms: f32, triangles: u64, gpu_ms: Option<f32>) {
        if !ms.is_finite() || ms <= 0.0 {
            return;
        }
        // (another factor draws other levels: its own means)
        if self.frames > 0 && (self.factor - factor).abs() > 1e-3 {
            *self = Cost::default();
        }
        self.factor = factor;
        self.frames = self.frames.saturating_add(1);
        let share = 1.0 / (self.frames as f32).min(WINDOW);
        self.ms += (ms - self.ms) * share;
        self.triangles += (triangles as f32 - self.triangles) * share;
        if let Some(gpu) = gpu_ms.filter(|g| g.is_finite() && *g > 0.0) {
            self.gpu_frames = self.gpu_frames.saturating_add(1);
            self.gpu_ms += (gpu - self.gpu_ms) * (1.0 / (self.gpu_frames as f32).min(WINDOW));
        }
    }

    pub fn measured(&self) -> bool {
        self.frames > 0
    }

    pub fn gpu_measured(&self) -> bool {
        self.gpu_frames > 0
    }
}

/// A frame of the last `RECENT`: when it ended, its time, and the time and
/// the levels of the mesh jobs so far (`MeshStreamer::repairs`).
#[derive(Clone, Copy, Debug)]
struct Sample {
    at: Instant,
    ms: f32,
    jobs_ms: f64,
    levels: u64,
}

/// The mesh jobs and the long frames of the last `RECENT`.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Recently {
    pub seconds: f32,
    pub jobs_ms: f64,
    pub levels: u64,
    /// Frames longer than `SLOW_MS`, and the longest.
    pub slow: u32,
    pub worst: f32,
}

/// The last answer of the measure of what outfits hide.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Covered {
    /// No avatar in reach wears a rigged mesh.
    Nobody,
    /// Its thread ended without a report.
    Failed,
    Found {
        avatars: usize,
        cover: Hidden,
    },
}

/// The last answer of the count of the layers avatars wear.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Layered {
    /// No avatar present wears a rigged mesh.
    Nobody,
    /// Its thread ended without a report.
    Failed,
    Found {
        avatars: usize,
        layers: worn_layers::Layers,
    },
}

/// A combination of the two settings, as an index of `State::costs`: the
/// repair is 1, the lighter high levels 2.
pub fn mode(repair: bool, lighten: bool) -> usize {
    usize::from(repair) | usize::from(lighten) << 1
}

pub struct State {
    pub shown: bool,
    /// When a button was pressed, and which: the lightened objects (true)
    /// or the repaired ones.
    reveal: Option<(Instant, bool)>,
    /// The mode and the factor of the last frame, and the frames they
    /// still settle for.
    last: Option<(usize, f32)>,
    settle: u32,
    /// By `mode`.
    pub costs: [Cost; 4],
    /// The level of detail factors of the global switch: with the two
    /// settings on, and with both off. None until the bar is first shown,
    /// when the side the settings are on takes the factor in use.
    factors: Option<(f32, f32)>,
    /// The frames of the last `RECENT`, oldest first.
    recent: VecDeque<Sample>,
    /// When the bar last wrote its measures to the log.
    logged_at: Option<Instant>,
    /// The measure of what outfits hide, while it runs, and its last
    /// answer.
    cover: Option<worn_cover::Measure>,
    covered: Option<Covered>,
    /// The count of the layers avatars wear, while it runs, and its last
    /// answer.
    layers: Option<worn_layers::Count>,
    layered: Option<Layered>,
    /// The trial without the layers that count found, while it runs, and
    /// its last answer.
    trial: Option<Trial>,
    tried: Option<Tried>,
}

impl Default for State {
    fn default() -> Self {
        State {
            shown: std::env::var("AURORA_LOD_REPAIR_BAR").is_ok_and(|v| !matches!(v.trim(), "" | "0")),
            reveal: None,
            last: None,
            settle: 0,
            costs: [Cost::default(); 4],
            factors: None,
            recent: VecDeque::new(),
            logged_at: None,
            cover: None,
            covered: None,
            layers: None,
            layered: None,
            trial: None,
            tried: None,
        }
    }
}

/// The factors the global switch starts with: 2 with the generated levels
/// and 4 without, but the side the settings are on now keeps the factor in
/// use, so that the bar changes nothing before it is touched.
fn first_factors(repair: bool, lighten: bool, factor: f32) -> (f32, f32) {
    match (repair, lighten) {
        (true, true) => (factor, 4.0),
        (false, false) => (2.0, factor),
        _ => (2.0, 4.0),
    }
}

/// The global switch: where the two settings go together (on unless both
/// are), and the level of detail factor of that side.
fn switched(repair: bool, lighten: bool, (factor_on, factor_off): (f32, f32)) -> (bool, f32) {
    let on = !(repair && lighten);
    (on, if on { factor_on } else { factor_off })
}

impl State {
    /// A frame drawn in `mode` at level of detail factor `factor`: its
    /// time and its triangles.
    pub fn frame(&mut self, mode: usize, factor: f32, ms: f32, triangles: u64, gpu_ms: Option<f32>) {
        if self.last.is_none_or(|(m, f)| m != mode || (f - factor).abs() > 1e-3) {
            self.last = Some((mode, factor));
            self.settle = SETTLE;
        }
        if self.settle > 0 {
            self.settle -= 1;
            return;
        }
        if let Some(cost) = self.costs.get_mut(mode) {
            cost.add(factor, ms, triangles, gpu_ms);
        }
    }

    /// A frame of `ms` ended `at`, with the mesh jobs at `jobs_ms` and
    /// `levels` since the start: kept for `RECENT`.
    fn note(&mut self, at: Instant, ms: f32, jobs_ms: f64, levels: u64) {
        self.recent.push_back(Sample { at, ms, jobs_ms, levels });
        while self.recent.front().is_some_and(|s| at.saturating_duration_since(s.at) > RECENT) {
            self.recent.pop_front();
        }
    }

    /// The mesh jobs and the long frames of the last `RECENT`: None before
    /// two frames.
    pub fn recently(&self) -> Option<Recently> {
        let (first, last) = (self.recent.front()?, self.recent.back()?);
        if self.recent.len() < 2 {
            return None;
        }
        let times = self.recent.iter().map(|s| s.ms).filter(|ms| ms.is_finite());
        Some(Recently {
            seconds: last.at.saturating_duration_since(first.at).as_secs_f32(),
            jobs_ms: (last.jobs_ms - first.jobs_ms).max(0.0),
            levels: last.levels.saturating_sub(first.levels),
            slow: times.clone().filter(|&ms| ms > SLOW_MS).count() as u32,
            worst: times.fold(0.0, f32::max),
        })
    }

    /// Whether the measures are due in the log (every `RECENT`).
    fn log_due(&mut self, now: Instant) -> bool {
        let due = self.logged_at.is_none_or(|at| now.saturating_duration_since(at) >= RECENT);
        if due {
            self.logged_at = Some(now);
        }
        due
    }

    /// What the lighter high levels draw changed (the close-up of avatars):
    /// the modes with them are measured again.
    fn remeasure(&mut self) {
        for lightened in [mode(false, true), mode(true, true)] {
            self.costs[lightened] = Cost::default();
        }
        self.last = None;
    }

    /// A button: the repaired objects, or the `lightened` ones, flash from
    /// now.
    pub fn reveal(&mut self, now: Instant, lightened: bool) {
        self.reveal = Some((now, lightened));
    }

    /// The objects that flash now: the lightened ones (true) or the
    /// repaired ones.
    pub fn revealing(&self, now: Instant) -> Option<bool> {
        self.reveal
            .filter(|(at, _)| now.saturating_duration_since(*at) < REVEAL)
            .map(|(_, lightened)| lightened)
    }

    /// Strength of the overlay on the objects while they flash: three
    /// beats, or a steady one with reduced motion.
    pub fn pulse(&self, now: Instant, reduce_motion: bool) -> Option<f32> {
        let (at, _) = self.reveal.filter(|_| self.revealing(now).is_some())?;
        let elapsed = now.saturating_duration_since(at).as_secs_f32();
        Some(if reduce_motion {
            0.3
        } else {
            0.1 + 0.35 * (elapsed / REVEAL.as_secs_f32() * 3.0 * std::f32::consts::PI).sin().powi(2)
        })
    }
}

/// Triangles in a short form: "1.84 M", "356 k", "820".
fn short_count(n: f32) -> String {
    if n >= 1e6 {
        format!("{} M", aurora_i18n::number(f64::from(n) / 1e6, 2))
    } else if n >= 1e4 {
        format!("{} k", aurora_i18n::integer((n / 1e3).round() as i64))
    } else {
        aurora_i18n::integer(n.round() as i64)
    }
}

/// A level of detail factor with the decimals it needs, three at most:
/// "2", "2.5", "1.125".
fn factor_text(factor: f32) -> String {
    let whole = |decimals: i32| {
        let scaled = factor * 10f32.powi(decimals);
        (scaled - scaled.round()).abs() < 1e-3
    };
    let decimals = (0..3).find(|&d| whole(d)).unwrap_or(3);
    aurora_i18n::number(f64::from(factor), decimals as usize)
}

/// The line of the count of the layers avatars wear: its last answer.
fn layered_text(layered: &Layered) -> String {
    match *layered {
        Layered::Nobody => aurora_i18n::tr!("lod-repair-bar-layers-none").to_owned(),
        Layered::Failed => aurora_i18n::tr!("lod-repair-bar-layers-failed").to_owned(),
        Layered::Found { avatars, layers } => {
            let all = layers.layers();
            let (empty, merging) = (layers.of(worn_layers::Kind::Empty), layers.merging());
            let others = all.triangles.saturating_sub(empty.triangles + merging.triangles);
            aurora_i18n::tr!(
                "lod-repair-bar-layers-result",
                avatars = avatars,
                layers = aurora_i18n::integer(i64::from(all.faces)),
                triangles = short_count(all.triangles as f32),
                percent = aurora_i18n::number(100.0 * f64::from(all.triangles) / f64::from(layers.drawn.triangles.max(1)), 1),
                empty = short_count(empty.triangles as f32),
                merging = short_count(merging.triangles as f32),
                others = short_count(others as f32)
            )
        }
    }
}

/// The line of the trial without the layers: its last answer.
fn tried_text(tried: &Tried) -> String {
    let fps = |sum: &lod_layers_trial::Sum| match sum.ms() {
        Some(ms) => aurora_i18n::number(1000.0 / ms.max(0.01), 1),
        None => "–".to_owned(),
    };
    let signed = |percent: f64| format!("{}{}", if percent > 0.0 { "+" } else { "" }, aurora_i18n::number(percent, 1));
    match (tried.change(), tried.hidden.gpu_ms(), tried.shown.gpu_ms()) {
        (Some((percent, true)), Some(hidden), Some(shown)) => aurora_i18n::tr!(
            "lod-repair-bar-trial-result",
            hidden = aurora_i18n::number(hidden, 2),
            shown = aurora_i18n::number(shown, 2),
            percent = signed(percent),
            fps_hidden = fps(&tried.hidden),
            fps_shown = fps(&tried.shown)
        ),
        (Some((percent, _)), ..) => aurora_i18n::tr!(
            "lod-repair-bar-trial-result-frames",
            percent = signed(percent),
            fps_hidden = fps(&tried.hidden),
            fps_shown = fps(&tried.shown)
        ),
        (None, ..) => aurora_i18n::tr!("lod-repair-bar-trial-none").to_owned(),
    }
}

/// The line of the measure of what outfits hide: its last answer.
fn covered_text(covered: &Covered) -> String {
    match *covered {
        Covered::Nobody => aurora_i18n::tr!("lod-repair-bar-cover-none", metres = worn_cover::REACH as i64),
        Covered::Failed => aurora_i18n::tr!("lod-repair-bar-cover-failed").to_owned(),
        Covered::Found { avatars, cover } => {
            let share = |n: u32| aurora_i18n::number(100.0 * f64::from(n) / f64::from(cover.triangles.max(1)), 1);
            aurora_i18n::tr!(
                "lod-repair-bar-cover-result",
                avatars = avatars,
                hidden = short_count(cover.hidden[0] as f32),
                triangles = short_count(cover.triangles as f32),
                percent = share(cover.hidden[0]),
                deep = share(cover.hidden[1])
            )
        }
    }
}

fn cost_text(cost: &Cost) -> (String, String) {
    if !cost.measured() {
        return ("–".to_owned(), "–".to_owned());
    }
    (
        aurora_i18n::integer((1000.0 / cost.ms.max(0.01)).round() as i64),
        short_count(cost.triangles),
    )
}

enum Action {
    /// The two settings together, and the factor of the side they go to.
    Global,
    Repair,
    Lighten,
    /// The lightened objects (true) or the repaired ones.
    Reveal(bool),
    /// The factor with the generated levels (true) or without, and whether
    /// the edit is over (a drag still goes on otherwise).
    Factor(bool, f32, bool),
    /// What avatars wear as uploaded up close, or not.
    WornOriginal,
    /// The distance of that close-up, and whether the edit is over.
    WornDistance(f32, bool),
    /// The lighter versions without their enclosed triangles, or with.
    Shut,
    /// Measure what the outfits of the nearest avatars hide.
    Cover,
    /// Count the layers of what every avatar present wears.
    Layers,
    /// Start the trial without the layers that count found, or stop it.
    Trial,
}

/// What the scene draws now: the two settings, the level of detail
/// factor, and the objects each setting changes.
struct Shown {
    repair: bool,
    lighten: bool,
    factor: f32,
    repaired: usize,
    lightened: usize,
    /// `Settings::lod_worn_original` and `lod_worn_distance`.
    worn_original: bool,
    worn_distance: f32,
    /// `Scene::lod_shut`, and the objects drawn without their enclosed
    /// triangles.
    shut: bool,
    shut_objects: usize,
    /// The faces a trial hides (`Scene::layers_off`).
    off: usize,
}

fn show(ctx: &egui::Context, p: &Palette, state: &State, now: &Shown) -> Option<Action> {
    if widgets::interface_hidden(ctx) {
        return None;
    }
    let mut action = None;
    let work = crate::ui::layout::work_area(ctx);
    let left = (work.center().x - HALF_WIDTH).max(work.left() + 8.0);
    egui::Area::new(egui::Id::unique("lod_repair_bar"))
        .pivot(egui::Align2::LEFT_BOTTOM)
        .fixed_pos(egui::pos2(left, work.bottom() - 8.0))
        .order(egui::Order::Middle)
        .show(ctx, |ui| {
            widgets::overlay(ui, p, egui::Margin::symmetric(10, 8), |ui| {
                // the mode shown, then the others once they were measured
                let current = mode(now.repair, now.lighten);
                for shown in [3usize, 1, 2, 0] {
                    let cost = &state.costs[shown];
                    if shown != current && !cost.measured() {
                        continue;
                    }
                    let (fps, triangles) = cost_text(cost);
                    let factor = factor_text(if cost.measured() { cost.factor } else { now.factor });
                    let mut text = match shown {
                        3 => aurora_i18n::tr!("lod-repair-bar-both", factor = factor, fps = fps, triangles = triangles),
                        1 => aurora_i18n::tr!("lod-repair-bar-repaired", factor = factor, fps = fps, triangles = triangles),
                        2 => aurora_i18n::tr!("lod-repair-bar-lightened", factor = factor, fps = fps, triangles = triangles),
                        _ => aurora_i18n::tr!("lod-repair-bar-uploaded", factor = factor, fps = fps, triangles = triangles),
                    };
                    // (with vertical sync the frame rate is held: the
                    // graphics card's time tells the modes apart)
                    if cost.gpu_measured() {
                        let ms = aurora_i18n::number(f64::from(cost.gpu_ms), 2);
                        text = format!("{text} · {}", aurora_i18n::tr!("lod-repair-bar-gpu", ms = ms));
                    }
                    let color = if shown == current { p.ink } else { p.muted };
                    ui.label(egui::RichText::new(text).size(12.0).color(color));
                }
                if let Some(r) = state.recently() {
                    let text = aurora_i18n::tr!(
                        "lod-repair-bar-jobs",
                        seconds = r.seconds.round() as i64,
                        ms = aurora_i18n::integer(r.jobs_ms.round() as i64),
                        levels = r.levels,
                        slow = SLOW_MS as i64,
                        count = r.slow,
                        worst = aurora_i18n::integer(r.worst.round() as i64)
                    );
                    let color = if r.slow > 0 { p.ink } else { p.muted };
                    ui.label(egui::RichText::new(text).size(12.0).color(color));
                }
                if let Some(covered) = &state.covered {
                    ui.label(egui::RichText::new(covered_text(covered)).size(12.0).color(p.ink));
                }
                if let Some(layered) = &state.layered {
                    ui.label(egui::RichText::new(layered_text(layered)).size(12.0).color(p.ink));
                }
                if let Some(tried) = &state.tried {
                    ui.label(egui::RichText::new(tried_text(tried)).size(12.0).color(p.ink));
                }
                ui.add_space(4.0);
                // the controls last: the lines above come and go over them
                let (factor_on, factor_off) = state.factors.unwrap_or((2.0, 4.0));
                ui.horizontal(|ui| {
                    let mut on = now.repair && now.lighten;
                    let switch = widgets::switch_labeled(ui, p, &mut on, aurora_i18n::tr!("lod-repair-bar-global"))
                        .on_hover_text(aurora_i18n::tr!("lod-repair-bar-global-hint"));
                    if switch.changed() {
                        action = Some(Action::Global);
                    }
                    ui.add_space(8.0);
                    for (with, value, label) in [
                        (true, factor_on, aurora_i18n::tr!("lod-repair-bar-factor-on")),
                        (false, factor_off, aurora_i18n::tr!("lod-repair-bar-factor-off")),
                    ] {
                        ui.label(egui::RichText::new(label).size(12.0).color(p.muted));
                        if let Some((value, done)) = number_field(ui, value, FACTORS, 0.0125, "") {
                            action = Some(Action::Factor(with, value, done));
                        }
                    }
                });
                egui::Grid::new("lod_repair_bar_rows")
                    .num_columns(2)
                    .spacing([12.0, 6.0])
                    .show(ui, |ui| {
                        let mut on = now.repair;
                        if widgets::switch_labeled(ui, p, &mut on, aurora_i18n::tr!("ui-options-lod-repair")).changed() {
                            action = Some(Action::Repair);
                        }
                        let label = aurora_i18n::tr!("lod-repair-bar-show", count = now.repaired);
                        let hint = aurora_i18n::tr!("lod-repair-bar-show-hint");
                        if reveal_button(ui, p, &label, hint, now.repaired > 0) {
                            action = Some(Action::Reveal(false));
                        }
                        ui.end_row();
                        let mut on = now.lighten;
                        if widgets::switch_labeled(ui, p, &mut on, aurora_i18n::tr!("ui-options-lod-lighten")).changed() {
                            action = Some(Action::Lighten);
                        }
                        let label = aurora_i18n::tr!("lod-repair-bar-show-light", count = now.lightened);
                        let hint = aurora_i18n::tr!("lod-repair-bar-show-light-hint");
                        if reveal_button(ui, p, &label, hint, now.lightened > 0) {
                            action = Some(Action::Reveal(true));
                        }
                        ui.end_row();
                        // (both belong to the lighter high levels)
                        ui.add_enabled_ui(now.lighten, |ui| {
                            let mut on = now.worn_original;
                            let switch = widgets::switch_labeled(ui, p, &mut on, aurora_i18n::tr!("lod-repair-bar-worn-original"))
                                .on_hover_text(aurora_i18n::tr!("lod-repair-bar-worn-original-hint"));
                            if switch.changed() {
                                action = Some(Action::WornOriginal);
                            }
                        });
                        ui.add_enabled_ui(now.lighten && now.worn_original, |ui| {
                            let bounds = crate::scene::WORN_NEAR_BOUNDS;
                            if let Some((value, done)) = number_field(ui, now.worn_distance, bounds, 0.02, " m") {
                                action = Some(Action::WornDistance(value, done));
                            }
                        });
                        ui.end_row();
                        ui.add_enabled_ui(now.lighten, |ui| {
                            let mut on = now.shut;
                            let switch = widgets::switch_labeled(ui, p, &mut on, aurora_i18n::tr!("lod-repair-bar-shut"))
                                .on_hover_text(aurora_i18n::tr!("lod-repair-bar-shut-hint"));
                            if switch.changed() {
                                action = Some(Action::Shut);
                            }
                        });
                        let text = aurora_i18n::tr!("lod-repair-bar-shut-count", count = now.shut_objects);
                        ui.label(egui::RichText::new(text).size(12.0).color(p.muted));
                        ui.end_row();
                        let label = aurora_i18n::tr!("lod-repair-bar-cover");
                        let hint = aurora_i18n::tr!(
                            "lod-repair-bar-cover-hint",
                            avatars = worn_cover::AVATARS,
                            metres = worn_cover::REACH as i64
                        );
                        let idle = state.cover.is_none();
                        let button = widgets::action_button_if(ui, p, "ruler", label, ActionKind::Flat, egui::vec2(0.0, 28.0), idle);
                        if button.on_hover_text(hint).clicked() {
                            action = Some(Action::Cover);
                        }
                        if let Some(measure) = &state.cover {
                            let text = aurora_i18n::tr!("lod-repair-bar-cover-running", avatars = measure.avatars);
                            ui.label(egui::RichText::new(text).size(12.0).color(p.muted));
                        }
                        ui.end_row();
                        let label = aurora_i18n::tr!("lod-repair-bar-layers");
                        let hint = aurora_i18n::tr!("lod-repair-bar-layers-hint");
                        let idle = state.layers.is_none() && state.trial.is_none();
                        let button =
                            widgets::action_button_if(ui, p, "stack-2-filled", label, ActionKind::Flat, egui::vec2(0.0, 28.0), idle);
                        if button.on_hover_text(hint).clicked() {
                            action = Some(Action::Layers);
                        }
                        if let Some(count) = &state.layers {
                            let text = aurora_i18n::tr!("lod-repair-bar-layers-running", avatars = count.avatars);
                            ui.label(egui::RichText::new(text).size(12.0).color(p.muted));
                        }
                        ui.end_row();
                        let (icon, label) = if state.trial.is_some() {
                            ("player-stop-filled", aurora_i18n::tr!("lod-repair-bar-trial-stop"))
                        } else {
                            ("player-play-filled", aurora_i18n::tr!("lod-repair-bar-trial"))
                        };
                        let hint = aurora_i18n::tr!(
                            "lod-repair-bar-trial-hint",
                            turns = HALVES,
                            seconds = lod_layers_trial::half().as_secs_f32().round() as i64
                        );
                        let ready = state.trial.is_some() || (now.off > 0 && state.layers.is_none());
                        let button = widgets::action_button_if(ui, p, icon, label, ActionKind::Flat, egui::vec2(0.0, 28.0), ready);
                        if button.on_hover_text(hint).clicked() {
                            action = Some(Action::Trial);
                        }
                        let text = match &state.trial {
                            Some(trial) if Trial::hides(trial.turn()) => {
                                aurora_i18n::tr!("lod-repair-bar-trial-hidden", turn = trial.turn() + 1, turns = HALVES)
                            }
                            Some(trial) => aurora_i18n::tr!("lod-repair-bar-trial-shown", turn = trial.turn() + 1, turns = HALVES),
                            None => aurora_i18n::tr!("lod-repair-bar-trial-faces", count = now.off),
                        };
                        ui.label(egui::RichText::new(text).size(12.0).color(p.muted));
                        ui.end_row();
                    });
            });
        });
    action
}

/// A field for a level of detail factor or a distance, within `bounds`:
/// its new value, and whether the edit is over (the end of a drag is told
/// even when its last frame moved nothing, for the settings to be saved
/// once).
fn number_field(ui: &mut egui::Ui, value: f32, bounds: std::ops::RangeInclusive<f32>, speed: f64, suffix: &str) -> Option<(f32, bool)> {
    let mut edited = value;
    let r = ui.add_sized(
        [if suffix.is_empty() { 52.0 } else { 64.0 }, 24.0],
        egui::DragValue::new(&mut edited)
            .update_while_editing(false)
            .custom_parser(aurora_i18n::parse_number)
            .custom_formatter(|v, _| factor_text(v as f32))
            .speed(speed)
            .max_decimals(3)
            .suffix(suffix)
            .range(bounds.clone()),
    );
    let edited = if edited.is_finite() {
        edited.clamp(*bounds.start(), *bounds.end())
    } else {
        value
    };
    let done = r.drag_stopped() || !r.dragged();
    ((edited - value).abs() > 1e-4 || r.drag_stopped()).then_some((edited, done))
}

fn reveal_button(ui: &mut egui::Ui, p: &Palette, label: &str, hint: &str, enabled: bool) -> bool {
    widgets::action_button_if(ui, p, "focus-centered", label, ActionKind::Flat, egui::vec2(0.0, 28.0), enabled)
        .on_hover_text(hint)
        .clicked()
}

impl App {
    /// The bar, and what its controls do.
    pub(super) fn show_lod_repair_bar(&mut self, ctx: &egui::Context, palette: &Palette) {
        if !self.lod_repair_bar.shown {
            return;
        }
        if let Some(answer) = self.lod_repair_bar.cover.as_ref().and_then(worn_cover::Measure::poll) {
            self.lod_repair_bar.cover = None;
            self.lod_repair_bar.covered = Some(match answer {
                Some(report) => {
                    report.log();
                    Covered::Found {
                        avatars: report.avatars.len(),
                        cover: report.total(),
                    }
                }
                None => {
                    log::warn!("worn cover: the measure ended without a report");
                    Covered::Failed
                }
            });
        }
        if let Some(answer) = self.lod_repair_bar.layers.as_ref().and_then(worn_layers::Count::poll) {
            self.lod_repair_bar.layers = None;
            self.lod_repair_bar.layered = Some(match answer {
                Some(report) => {
                    report.log();
                    // (what a trial may hide from now on)
                    self.scene.set_layers_off(&report.off);
                    Layered::Found {
                        avatars: report.avatars.len(),
                        layers: report.total(),
                    }
                }
                None => {
                    log::warn!("worn layers: the count ended without a report");
                    Layered::Failed
                }
            });
        }
        let now = Shown {
            repair: self.settings.lod_repair,
            lighten: self.settings.lod_lighten,
            factor: self.settings.lod_factor,
            repaired: self.scene.lod_repair_objects().len(),
            lightened: self.scene.lod_lightened_objects().len(),
            worn_original: self.settings.lod_worn_original,
            worn_distance: self.settings.lod_worn_distance,
            shut: self.scene.lod_shut,
            shut_objects: self.scene.lod_shut_objects(),
            off: self.scene.layers_off.len(),
        };
        let (factor_on, factor_off) = *self
            .lod_repair_bar
            .factors
            .get_or_insert_with(|| first_factors(now.repair, now.lighten, now.factor));
        if let Some(&ms) = self.perf.frame_ms.back() {
            let gpu = self.last_render.gpu_ms;
            self.lod_repair_bar
                .frame(mode(now.repair, now.lighten), now.factor, ms, self.last_render.triangles, gpu);
            let r = crate::scene::meshes::MeshStreamer::repairs();
            let levels = r.rebuilt + r.reshaped + r.retextured + r.lightened + r.kept + r.high_lightened + r.high_kept;
            let at = Instant::now();
            self.lod_repair_bar.note(at, ms, r.ms + r.high_ms, levels);
            if let Some(trial) = &mut self.lod_repair_bar.trial {
                let frame = lod_layers_trial::Frame {
                    ms,
                    gpu_ms: gpu,
                    elements: self.last_render.gpu_elements,
                    triangles: self.last_render.triangles,
                    blended: self.last_render.blend_triangles,
                };
                let step = trial.frame(at, &frame);
                if step != Step::Same {
                    // (the turn that just ended: all of them in a hidden one)
                    let (hidden, found) = self.scene.layers_hidden_now();
                    log::info!("worn layers trial: {hidden} of the {found} faces still worn were not drawn at the end of that turn");
                }
                match step {
                    Step::Same => {}
                    Step::Turn(hidden) => self.scene.hide_layers(hidden),
                    Step::Done => {
                        let tried = trial.result();
                        tried.log(now.off);
                        self.scene.hide_layers(false);
                        self.lod_repair_bar.tried = Some(tried);
                        self.lod_repair_bar.trial = None;
                    }
                }
            }
            if self.lod_repair_bar.log_due(at) {
                self.log_lod_repair_bar(&now);
            }
        }
        let mut save = true;
        match show(ctx, palette, &self.lod_repair_bar, &now) {
            Some(Action::Global) => {
                let (on, factor) = switched(now.repair, now.lighten, (factor_on, factor_off));
                self.settings.lod_repair = on;
                self.settings.lod_lighten = on;
                self.settings.lod_factor = factor;
            }
            Some(Action::Repair) => self.settings.lod_repair = !now.repair,
            Some(Action::Lighten) => self.settings.lod_lighten = !now.lighten,
            Some(Action::Reveal(lightened)) => {
                self.lod_repair_bar.reveal(Instant::now(), lightened);
                save = false;
            }
            Some(Action::Factor(with, value, done)) => {
                self.lod_repair_bar.factors = Some(if with { (value, factor_off) } else { (factor_on, value) });
                // the factor of the side the settings are on is the one in use
                if now.repair == with && now.lighten == with {
                    self.settings.lod_factor = value;
                }
                save = done;
            }
            Some(Action::WornOriginal) => {
                self.settings.lod_worn_original = !now.worn_original;
                self.lod_repair_bar.remeasure();
            }
            Some(Action::WornDistance(value, done)) => {
                self.settings.lod_worn_distance = value;
                self.lod_repair_bar.remeasure();
                save = done;
            }
            Some(Action::Shut) => {
                self.scene.set_lod_shut(&mut self.world, !now.shut);
                self.lod_repair_bar.remeasure();
                save = false;
            }
            Some(Action::Cover) => {
                self.measure_worn_cover();
                save = false;
            }
            Some(Action::Layers) => {
                self.count_worn_layers();
                save = false;
            }
            Some(Action::Trial) => {
                self.try_worn_layers();
                save = false;
            }
            None => save = false,
        }
        if save {
            self.settings.save();
        }
        if self.lod_repair_bar.revealing(Instant::now()).is_some() {
            ctx.request_repaint();
        }
    }

    /// The bar's button: starts measuring what the outfits of the avatars
    /// nearest to the camera hide (`Scene::measure_worn_cover`), unless a
    /// measure is under way. Its answer is shown and logged when it comes
    /// (`show_lod_repair_bar`).
    pub(super) fn measure_worn_cover(&mut self) {
        if self.lod_repair_bar.cover.is_some() {
            return;
        }
        match self.scene.measure_worn_cover(&self.world, self.camera.position) {
            Some(measure) => {
                log::info!("worn cover: measuring the outfits of {} avatars", measure.avatars);
                self.lod_repair_bar.cover = Some(measure);
            }
            None => {
                log::info!("worn cover: no avatar within {} m wears a rigged mesh", worn_cover::REACH);
                self.lod_repair_bar.covered = Some(Covered::Nobody);
            }
        }
    }

    /// The bar's button: starts counting the layers of what every avatar
    /// present wears (`Scene::count_worn_layers`), unless a count is under
    /// way or a trial hides some of them. Its answer is shown and logged
    /// when it comes (`show_lod_repair_bar`).
    pub(super) fn count_worn_layers(&mut self) {
        if self.lod_repair_bar.layers.is_some() || self.lod_repair_bar.trial.is_some() {
            return;
        }
        match self.scene.count_worn_layers(&self.world, self.camera.position) {
            Some(count) => {
                log::info!("worn layers: counting the layers of {} avatars", count.avatars);
                self.lod_repair_bar.layers = Some(count);
            }
            None => {
                log::info!("worn layers: no avatar present wears a rigged mesh");
                self.lod_repair_bar.layered = Some(Layered::Nobody);
            }
        }
    }

    /// The bar's button: starts the trial without the layers the last
    /// count found empty or able to merge (lod_layers_trial.rs), or stops
    /// the one under way, the layers shown again. Its turns and its
    /// answer are logged, and the answer shown (`show_lod_repair_bar`).
    pub(super) fn try_worn_layers(&mut self) {
        if self.lod_repair_bar.trial.take().is_some() {
            self.scene.hide_layers(false);
            log::info!("worn layers trial: stopped, the layers are shown again");
            return;
        }
        if self.scene.layers_off.is_empty() || self.lod_repair_bar.layers.is_some() {
            return;
        }
        let half = lod_layers_trial::half();
        log::info!(
            "worn layers trial: {} faces hidden and shown by turns, {HALVES} turns of {:.0} s, the first third of each left out",
            self.scene.layers_off.len(),
            half.as_secs_f32()
        );
        self.lod_repair_bar.tried = None;
        self.lod_repair_bar.trial = Some(Trial::new(Instant::now(), half));
    }

    /// The bar's measures in the log, every `RECENT`: the mode shown, the
    /// means of each mode measured, and the jobs and long frames of the
    /// last seconds, to read a test on the grid afterwards.
    fn log_lod_repair_bar(&self, now: &Shown) {
        let state = &self.lod_repair_bar;
        let modes: Vec<String> = [(3usize, "both"), (1, "repaired"), (2, "lightened"), (0, "uploaded")]
            .into_iter()
            .filter(|(m, _)| state.costs[*m].measured())
            .map(|(m, name)| {
                let c = &state.costs[m];
                format!(
                    "{name} (factor {}) {:.1} fps, gpu {}, {:.0} triangles",
                    c.factor,
                    1000.0 / c.ms.max(0.01),
                    if c.gpu_measured() {
                        format!("{:.2} ms", c.gpu_ms)
                    } else {
                        "-".to_owned()
                    },
                    c.triangles
                )
            })
            .collect();
        let r = state.recently().unwrap_or_default();
        log::info!(
            "lod repair bar: shown {} (repair {}, lighten {}, factor {}, avatars as uploaded closer than {}, \
             hidden triangles left out {}: {} objects); \
             means: {}; last {:.0} s: {:.0} ms of mesh jobs, {} levels, {} frames over {SLOW_MS} ms, longest {:.0} ms",
            mode(now.repair, now.lighten),
            now.repair,
            now.lighten,
            now.factor,
            if now.worn_original {
                format!("{} m", now.worn_distance)
            } else {
                "off".to_owned()
            },
            now.shut,
            now.shut_objects,
            if modes.is_empty() {
                "none yet".to_owned()
            } else {
                modes.join("; ")
            },
            r.seconds,
            r.jobs_ms,
            r.levels,
            r.slow,
            r.worst
        );
    }

    /// The objects that flash now, for the scene's face selection overlay
    /// (every face of each): those drawn with a repaired level, or from a
    /// lighter high level.
    pub(super) fn lod_repair_revealed(&self) -> Vec<usize> {
        if !self.lod_repair_bar.shown {
            return Vec::new();
        }
        match self.lod_repair_bar.revealing(Instant::now()) {
            Some(false) => self.scene.lod_repair_objects(),
            Some(true) => self.scene.lod_lightened_objects(),
            None => Vec::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Each mode keeps the mean of the frames drawn with it, the first ones
    /// after a switch left out.
    #[test]
    fn each_mode_is_measured_while_it_is_shown() {
        let mut state = State {
            shown: true,
            ..Default::default()
        };
        let (both, uploaded) = (mode(true, true), mode(false, false));
        assert_eq!((both, mode(true, false), mode(false, true), uploaded), (3, 1, 2, 0));
        for _ in 0..SETTLE {
            state.frame(both, 2.0, 100.0, 9_000_000, None);
        }
        assert!(!state.costs[both].measured());
        for _ in 0..50 {
            state.frame(both, 2.0, 10.0, 1_000_000, None);
        }
        assert!((state.costs[both].ms - 10.0).abs() < 1e-3 && (state.costs[both].triangles - 1e6).abs() < 1.0);
        assert!(!state.costs[uploaded].measured());
        // another mode: its own mean, the switch left out
        state.frame(uploaded, 4.0, 500.0, 0, None);
        for _ in 0..SETTLE + 20 {
            state.frame(uploaded, 4.0, 20.0, 3_000_000, None);
        }
        assert!((state.costs[uploaded].ms - 20.0).abs() < 1e-3 && (state.costs[uploaded].triangles - 3e6).abs() < 1.0);
        assert_eq!((state.costs[both].factor, state.costs[uploaded].factor), (2.0, 4.0));
        assert!((state.costs[both].ms - 10.0).abs() < 1e-3);
        assert!(!state.costs[1].measured() && !state.costs[2].measured());
        // the close-up of avatars changes what the lighter levels draw
        state.remeasure();
        assert!(!state.costs[both].measured() && state.costs[uploaded].measured());
        state.frame(uploaded, 4.0, 500.0, 0, None);
        assert!((state.costs[uploaded].ms - 20.0).abs() < 1e-3, "the mode settles again");
        for _ in 0..SETTLE {
            state.frame(uploaded, 4.0, 20.0, 3_000_000, None);
        }
        // a frame without a time counts for nothing, nor a mode there is not
        state.frame(uploaded, 4.0, f32::NAN, 5, None);
        state.frame(uploaded, 4.0, 0.0, 5, None);
        assert!((state.costs[uploaded].triangles - 3e6).abs() < 1.0);
        state.frame(9, 4.0, 10.0, 5, None);
    }

    /// Another level of detail factor draws other levels: the mode settles
    /// again and its means start over.
    #[test]
    fn a_mode_is_measured_again_at_another_factor() {
        let mut state = State::default();
        for _ in 0..SETTLE + 10 {
            state.frame(0, 4.0, 20.0, 3_000_000, None);
        }
        assert!(state.costs[0].measured());
        for _ in 0..SETTLE {
            state.frame(0, 2.0, 99.0, 9_000_000, None);
        }
        assert!((state.costs[0].ms - 20.0).abs() < 1e-3, "the frames after the change are left out");
        state.frame(0, 2.0, 10.0, 1_000_000, None);
        assert_eq!(state.costs[0].factor, 2.0);
        assert!((state.costs[0].ms - 10.0).abs() < 1e-3 && (state.costs[0].triangles - 1e6).abs() < 1.0);
    }

    /// The global switch starts at 2 with the generated levels and 4
    /// without; the side the settings are on keeps the factor in use.
    #[test]
    fn the_global_switch_starts_from_the_factor_in_use() {
        assert_eq!(first_factors(true, true, 2.0), (2.0, 4.0));
        assert_eq!(first_factors(true, true, 3.0), (3.0, 4.0));
        assert_eq!(first_factors(false, false, 1.5), (2.0, 1.5));
        assert_eq!(first_factors(true, false, 3.0), (2.0, 4.0));
        // off from both on, with the factor of that side; on from anything else
        assert_eq!(switched(true, true, (2.0, 4.0)), (false, 4.0));
        assert_eq!(switched(false, false, (2.0, 4.0)), (true, 2.0));
        assert_eq!(switched(true, false, (1.5, 3.0)), (true, 1.5));
    }

    /// The graphics card's time is a mean of the frames that have one; a
    /// time that is not a number counts for nothing.
    #[test]
    fn each_mode_keeps_the_time_of_the_graphics_card() {
        let mut state = State::default();
        for _ in 0..SETTLE {
            state.frame(3, 2.0, 16.7, 1_000, Some(9.0));
        }
        assert!(!state.costs[3].gpu_measured());
        state.frame(3, 2.0, 16.7, 1_000, None);
        assert!(state.costs[3].measured() && !state.costs[3].gpu_measured());
        for gpu in [Some(4.0), Some(f32::NAN), Some(f32::INFINITY), Some(-1.0), Some(6.0)] {
            state.frame(3, 2.0, 16.7, 1_000, gpu);
        }
        assert!((state.costs[3].gpu_ms - 5.0).abs() < 1e-4, "{}", state.costs[3].gpu_ms);
    }

    /// The line of the jobs looks back `RECENT`: the processor time and the
    /// levels in that while, the frames longer than `SLOW_MS` and the
    /// longest.
    #[test]
    fn the_jobs_and_the_long_frames_of_the_last_seconds() {
        let mut state = State::default();
        let start = Instant::now();
        assert!(state.recently().is_none());
        state.note(start, 16.0, 100.0, 10);
        assert!(state.recently().is_none());
        state.note(start + Duration::from_secs(2), 80.0, 400.0, 25);
        state.note(start + Duration::from_secs(4), f32::NAN, 450.0, 26);
        state.note(start + Duration::from_secs(6), 60.0, 500.0, 30);
        let r = state.recently().expect("frames");
        assert_eq!((r.seconds, r.jobs_ms, r.levels, r.slow, r.worst), (6.0, 400.0, 20, 2, 80.0));
        // the first frames leave the window
        state.note(start + Duration::from_secs(13), 16.0, 500.0, 30);
        let r = state.recently().expect("frames");
        assert_eq!((r.seconds, r.jobs_ms, r.levels, r.slow, r.worst), (9.0, 50.0, 4, 1, 60.0));
        // written to the log once in a while
        assert!(state.log_due(start));
        assert!(!state.log_due(start + Duration::from_secs(3)));
        assert!(state.log_due(start + RECENT));
    }

    #[test]
    fn the_objects_flash_for_a_moment() {
        let mut state = State::default();
        let now = Instant::now();
        assert!(state.revealing(now).is_none() && state.pulse(now, false).is_none());
        state.reveal(now, true);
        assert_eq!(state.revealing(now + REVEAL / 2), Some(true));
        assert!(state.pulse(now + REVEAL / 6, false).is_some_and(|v| v > 0.4));
        assert_eq!(state.pulse(now + REVEAL / 2, true), Some(0.3));
        assert!(state.revealing(now + REVEAL).is_none() && state.pulse(now + REVEAL, false).is_none());
        // the other button takes over
        state.reveal(now, false);
        assert_eq!(state.revealing(now), Some(false));
    }

    #[test]
    fn counts_are_short() {
        assert_eq!(short_count(820.0), aurora_i18n::integer(820));
        assert!(short_count(356_400.0).ends_with(" k"));
        assert!(short_count(1_840_000.0).ends_with(" M"));
        assert_eq!(cost_text(&Cost::default()).0, "–");
        assert_eq!(factor_text(2.0), "2");
        assert_eq!(factor_text(2.5), aurora_i18n::number(2.5, 1));
        assert_eq!(factor_text(2.3), aurora_i18n::number(2.3, 1));
        assert_eq!(factor_text(1.125), aurora_i18n::number(1.125, 3));
    }
}

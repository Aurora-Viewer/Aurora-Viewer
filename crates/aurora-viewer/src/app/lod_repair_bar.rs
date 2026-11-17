//! AURORA_LOD_REPAIR_BAR=1: a bar at the bottom of the screen to judge the
//! repair of poor levels of detail (Preferences › Graphics, scene/meshes.rs)
//! where it matters, on the grid:
//! - a switch for the setting, which what is drawn follows at once
//!   (`Scene::set_lod_repair`): the two versions of a level are compared
//!   with one click;
//! - a button that makes the objects drawn with a repaired level flash,
//!   with the overlay of a selected face;
//! - the frame rate and the triangles drawn, measured in each of the two
//!   modes while it is the one shown.

use super::App;
use crate::theme::Palette;
use crate::ui::widgets::{self, ActionKind};
use std::time::{Duration, Instant};

/// How long the objects flash after the button.
const REVEAL: Duration = Duration::from_millis(2400);
/// Frames left out of a mode's means after a switch: the geometries change.
const SETTLE: u32 = 45;
/// Frames a mean looks back on.
const WINDOW: f32 = 240.0;

/// What one mode cost while it was shown: running means.
#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub struct Cost {
    frames: u32,
    pub ms: f32,
    pub triangles: f32,
}

impl Cost {
    fn add(&mut self, ms: f32, triangles: u64) {
        if !ms.is_finite() || ms <= 0.0 {
            return;
        }
        self.frames = self.frames.saturating_add(1);
        let share = 1.0 / (self.frames as f32).min(WINDOW);
        self.ms += (ms - self.ms) * share;
        self.triangles += (triangles as f32 - self.triangles) * share;
    }

    pub fn measured(&self) -> bool {
        self.frames > 0
    }
}

pub struct State {
    pub shown: bool,
    reveal: Option<Instant>,
    /// The mode of the last frame, and the frames it still settles for.
    mode: Option<bool>,
    settle: u32,
    /// As uploaded, then repaired.
    pub costs: [Cost; 2],
}

impl Default for State {
    fn default() -> Self {
        State {
            shown: std::env::var("AURORA_LOD_REPAIR_BAR").is_ok_and(|v| !matches!(v.trim(), "" | "0")),
            reveal: None,
            mode: None,
            settle: 0,
            costs: [Cost::default(); 2],
        }
    }
}

impl State {
    /// A frame drawn with the repair on or off: its time and its triangles.
    pub fn frame(&mut self, repair: bool, ms: f32, triangles: u64) {
        if self.mode != Some(repair) {
            self.mode = Some(repair);
            self.settle = SETTLE;
        }
        if self.settle > 0 {
            self.settle -= 1;
            return;
        }
        self.costs[usize::from(repair)].add(ms, triangles);
    }

    /// The button: the repaired objects flash from now.
    pub fn reveal(&mut self, now: Instant) {
        self.reveal = Some(now);
    }

    pub fn revealing(&self, now: Instant) -> bool {
        self.reveal.is_some_and(|at| now.saturating_duration_since(at) < REVEAL)
    }

    /// Strength of the overlay on the repaired objects while they flash:
    /// three beats, or a steady one with reduced motion.
    pub fn pulse(&self, now: Instant, reduce_motion: bool) -> Option<f32> {
        let at = self.reveal.filter(|_| self.revealing(now))?;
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
    Switch,
    Reveal,
}

fn show(ctx: &egui::Context, p: &Palette, state: &State, repair: bool, objects: usize) -> Option<Action> {
    if widgets::interface_hidden(ctx) {
        return None;
    }
    let mut action = None;
    let work = crate::ui::layout::work_area(ctx);
    egui::Area::new(egui::Id::unique("lod_repair_bar"))
        .pivot(egui::Align2::CENTER_BOTTOM)
        .fixed_pos(egui::pos2(work.center().x, work.bottom() - 8.0))
        .order(egui::Order::Middle)
        .show(ctx, |ui| {
            widgets::overlay(ui, p, egui::Margin::symmetric(10, 8), |ui| {
                ui.horizontal(|ui| {
                    let mut on = repair;
                    if widgets::switch_labeled(ui, p, &mut on, aurora_i18n::tr!("ui-options-lod-repair")).changed() {
                        action = Some(Action::Switch);
                    }
                    ui.add_space(8.0);
                    let label = aurora_i18n::tr!("lod-repair-bar-show", count = objects);
                    let reveal = widgets::action_button_if(
                        ui,
                        p,
                        "focus-centered",
                        &label,
                        ActionKind::Flat,
                        egui::vec2(0.0, 28.0),
                        objects > 0,
                    )
                    .on_hover_text(aurora_i18n::tr!("lod-repair-bar-show-hint"));
                    if reveal.clicked() {
                        action = Some(Action::Reveal);
                    }
                });
                ui.add_space(4.0);
                for mode in [true, false] {
                    let (fps, triangles) = cost_text(&state.costs[usize::from(mode)]);
                    let text = if mode {
                        aurora_i18n::tr!("lod-repair-bar-repaired", fps = fps, triangles = triangles)
                    } else {
                        aurora_i18n::tr!("lod-repair-bar-uploaded", fps = fps, triangles = triangles)
                    };
                    let color = if mode == repair { p.ink } else { p.muted };
                    ui.label(egui::RichText::new(text).size(12.0).color(color));
                }
            });
        });
    action
}

impl App {
    /// The bar, and what its controls do.
    pub(super) fn show_lod_repair_bar(&mut self, ctx: &egui::Context, palette: &Palette) {
        if !self.lod_repair_bar.shown {
            return;
        }
        if let Some(&ms) = self.perf.frame_ms.back() {
            self.lod_repair_bar.frame(self.settings.lod_repair, ms, self.last_render.triangles);
        }
        let objects = self.scene.lod_repair_objects().len();
        match show(ctx, palette, &self.lod_repair_bar, self.settings.lod_repair, objects) {
            Some(Action::Switch) => {
                self.settings.lod_repair = !self.settings.lod_repair;
                self.settings.save();
            }
            Some(Action::Reveal) => self.lod_repair_bar.reveal(Instant::now()),
            None => {}
        }
        if self.lod_repair_bar.revealing(Instant::now()) {
            ctx.request_repaint();
        }
    }

    /// The faces of the objects that flash now, for the scene's face
    /// selection overlay: every face of each object drawn with a repaired
    /// level.
    pub(super) fn lod_repair_revealed(&self) -> Vec<usize> {
        if self.lod_repair_bar.shown && self.lod_repair_bar.revealing(Instant::now()) {
            self.scene.lod_repair_objects()
        } else {
            Vec::new()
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
        for _ in 0..SETTLE {
            state.frame(true, 100.0, 9_000_000);
        }
        assert!(!state.costs[1].measured());
        for _ in 0..50 {
            state.frame(true, 10.0, 1_000_000);
        }
        assert!((state.costs[1].ms - 10.0).abs() < 1e-3 && (state.costs[1].triangles - 1e6).abs() < 1.0);
        assert!(!state.costs[0].measured());
        // the other mode: its own mean, the switch left out
        state.frame(false, 500.0, 0);
        for _ in 0..SETTLE + 20 {
            state.frame(false, 20.0, 3_000_000);
        }
        assert!((state.costs[0].ms - 20.0).abs() < 1e-3 && (state.costs[0].triangles - 3e6).abs() < 1.0);
        assert!((state.costs[1].ms - 10.0).abs() < 1e-3);
        // a frame without a time counts for nothing
        state.frame(false, f32::NAN, 5);
        state.frame(false, 0.0, 5);
        assert!((state.costs[0].triangles - 3e6).abs() < 1.0);
    }

    #[test]
    fn the_objects_flash_for_a_moment() {
        let mut state = State::default();
        let now = Instant::now();
        assert!(!state.revealing(now) && state.pulse(now, false).is_none());
        state.reveal = Some(now);
        assert!(state.revealing(now + REVEAL / 2));
        assert!(state.pulse(now + REVEAL / 6, false).is_some_and(|v| v > 0.4));
        assert_eq!(state.pulse(now + REVEAL / 2, true), Some(0.3));
        assert!(!state.revealing(now + REVEAL) && state.pulse(now + REVEAL, false).is_none());
    }

    #[test]
    fn counts_are_short() {
        assert_eq!(short_count(820.0), aurora_i18n::integer(820));
        assert!(short_count(356_400.0).ends_with(" k"));
        assert!(short_count(1_840_000.0).ends_with(" M"));
        assert_eq!(cost_text(&Cost::default()).0, "–");
    }
}

//! AURORA_LOD_REPAIR_BAR=1: a bar at the bottom of the screen to judge the
//! generated levels of detail of meshes (Preferences › Graphics,
//! scene/meshes.rs) where it matters, on the grid:
//! - a switch for each of the two settings, the repair of poor levels and
//!   the lighter version of dense high levels, which what is drawn follows
//!   at once (`Scene::set_lod_options`): the versions of a level are
//!   compared with one click;
//! - next to each, a button that makes the objects drawn that way flash,
//!   with the overlay of a selected face;
//! - the frame rate and the triangles drawn, measured for each combination
//!   of the two switches while it is the one shown.

use super::App;
use crate::theme::Palette;
use crate::ui::widgets::{self, ActionKind};
use std::time::{Duration, Instant};

/// How long the objects flash after a button.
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
    /// The mode of the last frame, and the frames it still settles for.
    mode: Option<usize>,
    settle: u32,
    /// By `mode`.
    pub costs: [Cost; 4],
}

impl Default for State {
    fn default() -> Self {
        State {
            shown: std::env::var("AURORA_LOD_REPAIR_BAR").is_ok_and(|v| !matches!(v.trim(), "" | "0")),
            reveal: None,
            mode: None,
            settle: 0,
            costs: [Cost::default(); 4],
        }
    }
}

impl State {
    /// A frame drawn in `mode`: its time and its triangles.
    pub fn frame(&mut self, mode: usize, ms: f32, triangles: u64) {
        if self.mode != Some(mode) {
            self.mode = Some(mode);
            self.settle = SETTLE;
        }
        if self.settle > 0 {
            self.settle -= 1;
            return;
        }
        if let Some(cost) = self.costs.get_mut(mode) {
            cost.add(ms, triangles);
        }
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
    Repair,
    Lighten,
    /// The lightened objects (true) or the repaired ones.
    Reveal(bool),
}

/// What the scene draws now: the two settings, and the objects each one
/// changes.
struct Shown {
    repair: bool,
    lighten: bool,
    repaired: usize,
    lightened: usize,
}

fn show(ctx: &egui::Context, p: &Palette, state: &State, now: &Shown) -> Option<Action> {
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
                    });
                ui.add_space(4.0);
                // the mode shown, then the others once they were measured
                let current = mode(now.repair, now.lighten);
                for shown in [3usize, 1, 2, 0] {
                    let cost = &state.costs[shown];
                    if shown != current && !cost.measured() {
                        continue;
                    }
                    let (fps, triangles) = cost_text(cost);
                    let text = match shown {
                        3 => aurora_i18n::tr!("lod-repair-bar-both", fps = fps, triangles = triangles),
                        1 => aurora_i18n::tr!("lod-repair-bar-repaired", fps = fps, triangles = triangles),
                        2 => aurora_i18n::tr!("lod-repair-bar-lightened", fps = fps, triangles = triangles),
                        _ => aurora_i18n::tr!("lod-repair-bar-uploaded", fps = fps, triangles = triangles),
                    };
                    let color = if shown == current { p.ink } else { p.muted };
                    ui.label(egui::RichText::new(text).size(12.0).color(color));
                }
            });
        });
    action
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
        let now = Shown {
            repair: self.settings.lod_repair,
            lighten: self.settings.lod_lighten,
            repaired: self.scene.lod_repair_objects().len(),
            lightened: self.scene.lod_lightened_objects().len(),
        };
        if let Some(&ms) = self.perf.frame_ms.back() {
            self.lod_repair_bar
                .frame(mode(now.repair, now.lighten), ms, self.last_render.triangles);
        }
        match show(ctx, palette, &self.lod_repair_bar, &now) {
            Some(Action::Repair) => {
                self.settings.lod_repair = !self.settings.lod_repair;
                self.settings.save();
            }
            Some(Action::Lighten) => {
                self.settings.lod_lighten = !self.settings.lod_lighten;
                self.settings.save();
            }
            Some(Action::Reveal(lightened)) => self.lod_repair_bar.reveal(Instant::now(), lightened),
            None => {}
        }
        if self.lod_repair_bar.revealing(Instant::now()).is_some() {
            ctx.request_repaint();
        }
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
            state.frame(both, 100.0, 9_000_000);
        }
        assert!(!state.costs[both].measured());
        for _ in 0..50 {
            state.frame(both, 10.0, 1_000_000);
        }
        assert!((state.costs[both].ms - 10.0).abs() < 1e-3 && (state.costs[both].triangles - 1e6).abs() < 1.0);
        assert!(!state.costs[uploaded].measured());
        // another mode: its own mean, the switch left out
        state.frame(uploaded, 500.0, 0);
        for _ in 0..SETTLE + 20 {
            state.frame(uploaded, 20.0, 3_000_000);
        }
        assert!((state.costs[uploaded].ms - 20.0).abs() < 1e-3 && (state.costs[uploaded].triangles - 3e6).abs() < 1.0);
        assert!((state.costs[both].ms - 10.0).abs() < 1e-3);
        assert!(!state.costs[1].measured() && !state.costs[2].measured());
        // a frame without a time counts for nothing, nor a mode there is not
        state.frame(uploaded, f32::NAN, 5);
        state.frame(uploaded, 0.0, 5);
        assert!((state.costs[uploaded].triangles - 3e6).abs() < 1.0);
        state.frame(9, 10.0, 5);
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
    }
}

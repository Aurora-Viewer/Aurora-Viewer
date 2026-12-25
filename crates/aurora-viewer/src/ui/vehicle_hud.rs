//! The vehicle instruments' drawing (Aurora's own): one small glass tile
//! over the world per instrument, moved and resized one by one, kept in
//! mouselook, and the wolf menu's Vehicles entry. The figures come from
//! `crate::vehicle_hud`, read by `app/vehicle_hud.rs`.

mod instruments;
mod paint;
mod weather;

pub use weather::{demo_size as weather_demo_size, show as show_weather};

use super::{menu, widgets};
use crate::theme::Palette;
use crate::vehicle_hud::{Action, Laps, Mode, Prefs, Reading, SeaState, SpeedUnit, Widget};
use egui::{Rect, Sense, Vec2, pos2};
use std::time::Instant;

/// Around a tile's drawing.
const MARGIN: i8 = 6;
/// A tile's side by default, the one its drawing is measured for.
const SIDE: f32 = instruments::DESIGN + 2.0 * MARGIN as f32;
const SMALLEST: f32 = 124.0;
const GAP: f32 = 8.0;
/// Over the bottom bar and the Stand / Stop flying panel.
const ABOVE_BAR: f32 = 56.0;

/// A region's picture under a car's radar.
pub struct Ground {
    pub picture: egui::TextureHandle,
    /// Its south-west corner from us, and its size (m).
    pub from: glam::Vec2,
    pub size: glam::Vec2,
}

pub struct View<'a> {
    pub mode: Mode,
    pub prefs: &'a Prefs,
    pub reading: &'a Reading,
    pub laps: &'a Laps,
    pub ground: &'a [Ground],
    /// RLVa keeps the radar empty.
    pub radar_restricted: bool,
    pub now: Instant,
}

/// The radar's reach (m).
pub fn range(mode: Mode) -> f32 {
    match mode {
        Mode::Boating => 128.0,
        Mode::Flying => 256.0,
        Mode::Driving => 96.0,
    }
}

fn mode_label(mode: Mode) -> &'static str {
    match mode {
        Mode::Boating => aurora_i18n::tr!("vehicle-mode-boating"),
        Mode::Flying => aurora_i18n::tr!("vehicle-mode-flying"),
        Mode::Driving => aurora_i18n::tr!("vehicle-mode-driving"),
    }
}

/// Names its mode: the row can be a toolbar button on its own.
fn show_label(mode: Mode) -> &'static str {
    match mode {
        Mode::Boating => aurora_i18n::tr!("vehicle-show-boating"),
        Mode::Flying => aurora_i18n::tr!("vehicle-show-flying"),
        Mode::Driving => aurora_i18n::tr!("vehicle-show-driving"),
    }
}

fn mode_icon(mode: Mode) -> &'static str {
    match mode {
        Mode::Boating => "speedboat-filled",
        Mode::Flying => "plane-tilt-filled",
        Mode::Driving => "car-suv-filled",
    }
}

fn widget_label(mode: Mode, widget: Widget) -> &'static str {
    match widget {
        Widget::Speed => aurora_i18n::tr!("vehicle-speed"),
        Widget::Wind => aurora_i18n::tr!("vehicle-wind"),
        Widget::Sea => aurora_i18n::tr!("vehicle-sea"),
        Widget::Depth => aurora_i18n::tr!("vehicle-depth"),
        Widget::Attitude if mode == Mode::Boating => aurora_i18n::tr!("vehicle-heel"),
        Widget::Attitude => aurora_i18n::tr!("vehicle-horizon"),
        Widget::Altitude => aurora_i18n::tr!("vehicle-altitude"),
        Widget::Lap => aurora_i18n::tr!("vehicle-lap"),
        Widget::Drift => aurora_i18n::tr!("vehicle-drift"),
        Widget::Navigation => aurora_i18n::tr!("vehicle-navigation"),
        Widget::Radar => aurora_i18n::tr!("vehicle-radar"),
    }
}

fn widget_icon(widget: Widget) -> &'static str {
    match widget {
        Widget::Speed => "gauge-filled",
        Widget::Wind => "wind",
        Widget::Sea => "ripple",
        Widget::Depth => "droplet-filled",
        Widget::Attitude => "plane-tilt-filled",
        Widget::Altitude => "mountain-filled",
        Widget::Lap => "stopwatch",
        Widget::Drift => "steering-wheel-filled",
        Widget::Navigation => "compass-filled",
        Widget::Radar => "radar-filled",
    }
}

fn sea_state_label(state: SeaState) -> &'static str {
    match state {
        SeaState::Calm => aurora_i18n::tr!("vehicle-sea-calm"),
        SeaState::Smooth => aurora_i18n::tr!("vehicle-sea-smooth"),
        SeaState::Slight => aurora_i18n::tr!("vehicle-sea-slight"),
        SeaState::Moderate => aurora_i18n::tr!("vehicle-sea-moderate"),
        SeaState::Rough => aurora_i18n::tr!("vehicle-sea-rough"),
        SeaState::VeryRough => aurora_i18n::tr!("vehicle-sea-very-rough"),
        SeaState::High => aurora_i18n::tr!("vehicle-sea-high"),
        SeaState::VeryHigh => aurora_i18n::tr!("vehicle-sea-very-high"),
        SeaState::Phenomenal => aurora_i18n::tr!("vehicle-sea-phenomenal"),
    }
}

fn speed_label(unit: SpeedUnit) -> &'static str {
    match unit {
        SpeedUnit::Knots => aurora_i18n::tr!("vehicle-unit-knots"),
        SpeedUnit::Kmh => aurora_i18n::tr!("vehicle-unit-kmh"),
        SpeedUnit::Mph => aurora_i18n::tr!("vehicle-unit-mph"),
        SpeedUnit::Ms => aurora_i18n::tr!("vehicle-unit-ms"),
    }
}

/// The wolf menu's Vehicles entry: a sub-menu per mode, then what the modes
/// share.
pub fn submenu(ui: &mut egui::Ui, p: &Palette, prefs: &Prefs) -> Option<Action> {
    let mut action = None;
    menu::command(ui, p, "vehicle-menu").submenu("dashboard-filled", aurora_i18n::tr!("vehicle-menu"), true, |ui| {
        for mode in Mode::ALL {
            menu::command(ui, p, mode.key()).submenu(mode_icon(mode), mode_label(mode), true, |ui| {
                let shown = prefs.mode == Some(mode);
                if menu::command(ui, p, "show").check(mode_icon(mode), show_label(mode), shown, true) {
                    action = Some(Action::Toggle(mode));
                }
                menu::separator(ui, p);
                for widget in mode.widgets() {
                    if menu::command(ui, p, widget.key()).check(
                        widget_icon(*widget),
                        widget_label(mode, *widget),
                        prefs.shows(mode, *widget),
                        true,
                    ) {
                        action = Some(Action::Widget(mode, *widget));
                    }
                }
                menu::separator(ui, p);
                for unit in SpeedUnit::ALL {
                    if menu::command(ui, p, format!("unit-{unit:?}")).check(
                        "gauge-filled",
                        speed_label(unit),
                        prefs.of(mode).speed == unit,
                        true,
                    ) {
                        action = Some(Action::Speed(mode, unit));
                    }
                }
            });
        }
        menu::separator(ui, p);
        // Aurora Weather's tile: with any mode, or none
        if menu::command(ui, p, "vehicle-weather").check("umbrella-filled", aurora_i18n::tr!("vehicle-weather-tile"), prefs.weather, true) {
            action = Some(Action::Weather);
        }
        menu::separator(ui, p);
        if menu::command(ui, p, "vehicle-calibrate").item("navigation-filled", aurora_i18n::tr!("vehicle-calibrate")) {
            action = Some(Action::Calibrate);
        }
        if menu::command(ui, p, "vehicle-aboard").check("armchair", aurora_i18n::tr!("vehicle-aboard"), prefs.aboard_only, true) {
            action = Some(Action::AboardOnly);
        }
        if menu::command(ui, p, "vehicle-feet").check("ruler", aurora_i18n::tr!("vehicle-feet"), prefs.feet, true) {
            action = Some(Action::Feet);
        }
    });
    action
}

/// Where the tile `i` of `count` starts: in rows centred over the bottom bar.
/// Smaller where they would not all fit.
fn default_rect(work: Rect, i: usize, count: usize) -> Rect {
    let columns = |side: f32| (((work.width() + GAP) / (side + GAP)) as usize).clamp(1, count.max(1));
    let fits = |side: f32| count.div_ceil(columns(side)) as f32 * (side + GAP) + ABOVE_BAR <= work.height();
    let side = if fits(SIDE) { SIDE } else { SMALLEST };
    let (step, columns) = (side + GAP, columns(side));
    let (row, column) = (i / columns, i % columns);
    let in_row = (count - row * columns).min(columns);
    let left = work.center().x - (in_row as f32 * step - GAP) * 0.5;
    let top = work.bottom() - ABOVE_BAR - side - row as f32 * step;
    Rect::from_min_size(pos2(left + column as f32 * step, top.max(work.top())).round(), Vec2::splat(side))
}

/// The chosen mode's tiles.
pub fn show(ctx: &egui::Context, p: &Palette, view: &View) -> Option<Action> {
    let work = super::layout::work_area(ctx);
    let shown: Vec<Widget> = view
        .mode
        .widgets()
        .iter()
        .copied()
        .filter(|w| view.prefs.shows(view.mode, *w))
        .collect();
    let mut action = None;
    for (i, widget) in shown.iter().enumerate() {
        let id = format!("vehicle_{}_{}", view.mode.key(), widget.key());
        widgets::bare_window(
            ctx,
            p,
            &id,
            widget_label(view.mode, *widget),
            widgets::overlay_frame(ctx, p).inner_margin(egui::Margin::same(MARGIN)),
            default_rect(work, i, shown.len()),
            Vec2::splat(SMALLEST),
            false,
            true,
            |ui| {
                action = tile(ui, p, view, *widget).or(action);
            },
        );
    }
    action
}

fn tile(ui: &mut egui::Ui, p: &Palette, view: &View, widget: Widget) -> Option<Action> {
    let rect = ui.available_rect_before_wrap();
    // a click alone: the drag stays the window's
    let response = ui.allocate_rect(rect, Sense::click());
    instruments::Tile::new(ui, p, rect, view).draw(widget);
    let mut action = None;
    if widget == Widget::Lap {
        // at the right of its name
        let mut row = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(rect)
                .layout(egui::Layout::right_to_left(egui::Align::Min)),
        );
        if widgets::icon_button(&mut row, p, "flag-2-filled", aurora_i18n::tr!("vehicle-lap-set"), true) {
            action = Some(Action::LapLine);
        }
        if widgets::icon_button(&mut row, p, "refresh", aurora_i18n::tr!("vehicle-lap-clear"), view.laps.is_set()) {
            action = Some(Action::LapClear);
        }
    }
    menu::context_menu(&response, p, |ui| {
        if matches!(
            widget,
            Widget::Attitude | Widget::Wind | Widget::Sea | Widget::Drift | Widget::Navigation | Widget::Radar
        ) && menu::item(ui, p, "navigation-filled", aurora_i18n::tr!("vehicle-calibrate"))
        {
            action = Some(Action::Calibrate);
        }
        if matches!(widget, Widget::Speed | Widget::Drift) && menu::item(ui, p, "refresh", aurora_i18n::tr!("vehicle-top-speed-clear")) {
            action = Some(Action::TopSpeedClear);
        }
        if menu::item(ui, p, "eye-off", aurora_i18n::tr!("vehicle-hide-instrument")) {
            action = Some(Action::Widget(view.mode, widget));
        }
        if menu::item(ui, p, mode_icon(view.mode), aurora_i18n::tr!("vehicle-hide-all")) {
            action = Some(Action::Toggle(view.mode));
        }
    });
    action
}

#[cfg(test)]
mod tests {
    use super::instruments::{clock, lap_time};
    use super::*;
    use egui::vec2;
    use std::time::Duration;

    #[test]
    fn the_tiles_start_side_by_side_inside_the_work_area() {
        for width in [320.0, 1000.0, 1920.0] {
            let work = Rect::from_min_size(pos2(0.0, 40.0), vec2(width, 900.0));
            let rects: Vec<Rect> = (0..6).map(|i| default_rect(work, i, 6)).collect();
            for (i, a) in rects.iter().enumerate() {
                assert!(work.contains_rect(*a), "{width}: {a:?}");
                assert!(rects[i + 1..].iter().all(|b| !a.intersects(*b)), "{width}: {a:?}");
            }
        }
    }

    #[test]
    fn times_read_like_a_stopwatch() {
        assert!(lap_time(Duration::from_millis(83_456), 2).starts_with("1:23"));
        assert!(lap_time(Duration::from_millis(83_456), 2).ends_with("45"));
        assert!(lap_time(Duration::from_millis(5_040), 1).ends_with('0'));
        assert_eq!(clock(75.9), "1:15");
        assert_eq!(clock(3_661.0), "1:01:01");
    }

    /// A figure that changes, even too long for its place, does not move its
    /// line up or down.
    #[test]
    fn a_figure_that_changes_keeps_its_base_line() {
        let p = crate::theme::Theme::default().palette();
        let prefs = Prefs::default();
        let ctx = egui::Context::default();
        let mut lines = Vec::new();
        for depth in [1.1, 1.7, 8.8, 28.8, 888.8, 888_888.0, 8_888_888_888.0] {
            let view = View {
                mode: Mode::Boating,
                prefs: &prefs,
                reading: &Reading {
                    bottom: vec![5.0, depth],
                    ..Default::default()
                },
                laps: &Laps::default(),
                ground: &[],
                radar_restricted: false,
                now: Instant::now(),
            };
            let frame = || {
                crate::ui::login::test_output(ctx.run_ui(Default::default(), |ui| {
                    show(ui.ctx(), &p, &view);
                }))
            };
            // a window's first frame only measures it
            frame();
            let output = frame();
            let figure = aurora_i18n::number(f64::from(depth), 1);
            let figure = format!("{figure} {}", aurora_i18n::tr!("vehicle-unit-metres"));
            let text = aurora_i18n::tr!("vehicle-depth-ahead", depth = figure);
            let line = output.shapes.iter().find_map(|s| match &s.shape {
                egui::Shape::Text(t) if t.galley.job.text == text => Some((
                    t.pos.y + t.galley.rows[0].glyphs[0].pos.y,
                    t.galley.job.sections[0].format.font_id.size,
                )),
                _ => None,
            });
            lines.push(line.expect("the depth ahead is written"));
        }
        assert!(lines.iter().all(|(y, _)| (y - lines[0].0).abs() < 0.01), "{lines:?}");
        // the short ones keep their size, the longest did shrink
        assert!(lines[..4].iter().all(|(_, size)| *size == lines[0].1), "{lines:?}");
        assert!(lines[6].1 < lines[0].1, "{lines:?}");
    }

    /// Every instrument draws, in every mode, with no figure and with all.
    #[test]
    fn every_tile_draws() {
        let p = crate::theme::Theme::default().palette();
        let prefs = Prefs::default();
        for mode in Mode::ALL {
            let demo = crate::demo::vehicle::Demo::sample(mode);
            for reading in [Reading::default(), demo] {
                let ctx = egui::Context::default();
                let view = View {
                    mode,
                    prefs: &prefs,
                    reading: &reading,
                    laps: &Laps::default(),
                    ground: &[],
                    radar_restricted: false,
                    now: Instant::now(),
                };
                let output = ctx.run_ui(Default::default(), |ui| {
                    assert_eq!(show(ui.ctx(), &p, &view), None);
                });
                let output = crate::ui::login::test_output(output);
                assert!(output.shapes.len() > mode.widgets().len());
            }
        }
    }
}

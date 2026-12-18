//! The weather tile (Aurora's own, the human's request of 2026-12-17, from
//! Ødesså's idea): Aurora Weather's weather at a glance, a glass tile over
//! the world like the vehicle instruments, shown with or without a vehicle
//! mode (wolf menu › Vehicles › Weather, World › Environment). What it
//! shows grows with it:
//!
//! - small: its face, the temperature as the large figure inside an arc of
//!   the chance of rain within the hour, the sky's icon and name, and
//!   Aurora's day (while it decides the weather; else the sky drawn, larger);
//! - wide: the graph of the 12 hours ahead beside the face;
//! - large: the weather days ahead under them.
//!
//! A click opens the Aurora Weather window. The figures come from the
//! window's own words (`weather_window::Glance`), so they read the same.

use super::paint::{self, mix};
use super::{GAP, MARGIN, SIDE, SMALLEST};
use crate::theme::Palette;
use crate::ui::weather_window::{self, Glance};
use crate::ui::{menu, widgets};
use crate::vehicle_hud::Action;
use crate::weather::auto::forecast::Forecast;
use egui::{Align2, FontFamily, FontId, Pos2, Rect, Sense, Vec2, pos2, vec2};

/// The face's drawing side, in points of a face of that side (as the
/// instruments' `DESIGN`).
const DESIGN: f32 = 160.0;
/// The arc's half sweep (degrees) and thickness.
const SWEEP: f32 = 120.0;
const THICK: f32 = 8.0;

/// What the tile shows at its size.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Shape {
    Small,
    /// Twice as wide as high or so: the graph beside the face.
    Wide,
    /// Large both ways: the graph beside the face, the days under them.
    Large,
}

impl Shape {
    /// The shape of a tile of `size` points.
    pub(super) fn of(size: Vec2) -> Shape {
        if size.x >= 1.6 * size.y && size.x >= 280.0 {
            Shape::Wide
        } else if size.x >= 300.0 && size.y >= 260.0 {
            Shape::Large
        } else {
            Shape::Small
        }
    }
}

/// Where the face, the graph and the days go in `rect`.
pub(super) fn parts(rect: Rect) -> (Rect, Option<Rect>, Option<Rect>) {
    match Shape::of(rect.size()) {
        Shape::Small => (rect, None, None),
        Shape::Wide => {
            let face = Rect::from_min_size(rect.min, Vec2::splat(rect.height()));
            let graph = Rect::from_min_max(pos2(face.right() + GAP, rect.top()), rect.max);
            (face, Some(graph), None)
        }
        Shape::Large => {
            let side = (rect.width() * 0.42).min(rect.height() * 0.6);
            let face = Rect::from_min_size(rect.min, Vec2::splat(side));
            let graph = Rect::from_min_max(pos2(face.right() + GAP, rect.top()), pos2(rect.right(), face.bottom()));
            let days = Rect::from_min_max(pos2(rect.left(), face.bottom() + GAP), rect.max);
            (face, Some(graph), Some(days))
        }
    }
}

/// `AURORA_DEMO_WEATHER_TILE=small|wide|large` (demo mode): the tile shown
/// at that size, with the top bar's weather readout, for this launch only.
pub fn demo_size() -> Option<Vec2> {
    static SIZE: std::sync::OnceLock<Option<Vec2>> = std::sync::OnceLock::new();
    *SIZE.get_or_init(|| {
        Some(match std::env::var("AURORA_DEMO_WEATHER_TILE").ok()?.trim() {
            "small" => Vec2::splat(SIDE),
            "wide" => vec2(480.0, SIDE),
            "large" => vec2(480.0, 400.0),
            other => {
                log::warn!("AURORA_DEMO_WEATHER_TILE={other}: expected small, wide or large");
                return None;
            }
        })
    })
}

/// Where the tile starts: at the top right of the work area, under the
/// mini-map's usual place.
fn default_rect(work: Rect) -> Rect {
    Rect::from_min_size(
        pos2(work.right() - SIDE - GAP, work.top() + 300.0_f32.min(work.height() * 0.3)),
        Vec2::splat(SIDE),
    )
    .round()
}

/// The tile, its size `size` the first time (the demo's; the instruments'
/// side otherwise). Returns what its click or its menu asks for.
pub fn show(ctx: &egui::Context, p: &Palette, glance: &Glance, forecast: Option<&Forecast>, size: Option<Vec2>) -> Option<Action> {
    let work = crate::ui::layout::work_area(ctx);
    let mut default = default_rect(work);
    if let Some(size) = size {
        default = Rect::from_min_size(pos2(work.right() - size.x - GAP, default.top()), size);
    }
    let mut action = None;
    widgets::bare_window(
        ctx,
        p,
        "vehicle_weather",
        aurora_i18n::tr!("vehicle-weather"),
        widgets::overlay_frame(ctx, p).inner_margin(egui::Margin::same(MARGIN)),
        default,
        Vec2::splat(SMALLEST),
        false,
        true,
        |ui| action = tile(ui, p, glance, forecast),
    );
    action
}

fn tile(ui: &mut egui::Ui, p: &Palette, g: &Glance, forecast: Option<&Forecast>) -> Option<Action> {
    let rect = ui.available_rect_before_wrap();
    // a click alone: the drag stays the window's
    let response = ui
        .allocate_rect(rect, Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    let (face, graph, days) = parts(rect);
    Face::new(ui, p, face, rect).draw(g);
    match forecast {
        Some(f) => {
            if let Some(graph) = graph {
                // the rain when some is coming, else the temperature
                let tab = if f.points.iter().any(|pt| pt.chance > 0.15) { 1 } else { 0 };
                let mut child = ui.new_child(egui::UiBuilder::new().max_rect(graph));
                child.set_clip_rect(graph.intersect(ui.clip_rect()));
                weather_window::forecast_graph(&mut child, p, f, tab, g.fahrenheit, graph.height());
            }
            if let Some(days) = days {
                let mut child = ui.new_child(egui::UiBuilder::new().max_rect(days));
                child.set_clip_rect(days.intersect(ui.clip_rect()));
                weather_window::forecast_days(&mut child, p, f, g.fahrenheit);
            }
        }
        None => {
            // without the auto weather: what would give a forecast
            if let Some(room) = graph {
                let text = aurora_i18n::tr!("ui-weather-glance-no-forecast");
                let galley = ui.painter().layout(
                    text.to_owned(),
                    FontId::proportional(11.0),
                    p.muted,
                    room.width() - 2.0 * f32::from(MARGIN),
                );
                let at = Align2::CENTER_CENTER.anchor_size(room.center(), galley.size()).min;
                ui.painter().galley(at, galley, p.muted);
            }
        }
    }
    let mut action = response.clicked().then_some(Action::OpenWeather);
    menu::context_menu(&response, p, |ui| {
        if menu::item(ui, p, "umbrella-filled", aurora_i18n::tr!("vehicle-weather-open")) {
            action = Some(Action::OpenWeather);
        }
        if menu::check(
            ui,
            p,
            "temperature-fahrenheit",
            aurora_i18n::tr!("ui-weather-forecast-fahrenheit"),
            g.fahrenheit,
            true,
        ) {
            action = Some(Action::Fahrenheit);
        }
        if menu::item(ui, p, "eye-off", aurora_i18n::tr!("vehicle-hide-instrument")) {
            action = Some(Action::Weather);
        }
    });
    action
}

/// The face's drawing, in points of a `DESIGN` side from its center,
/// scaled to it (as an instrument's).
struct Face<'a> {
    painter: egui::Painter,
    /// The whole tile's, for the top line beside the name.
    top: egui::Painter,
    tile: Rect,
    p: &'a Palette,
    rect: Rect,
    scale: f32,
    bold: FontFamily,
}

impl<'a> Face<'a> {
    fn new(ui: &egui::Ui, p: &'a Palette, rect: Rect, tile: Rect) -> Face<'a> {
        Face {
            painter: ui.painter_at(rect),
            top: ui.painter_at(tile),
            tile,
            p,
            rect,
            scale: rect.size().min_elem() / DESIGN,
            bold: crate::ui::fonts::semibold(ui.ctx()),
        }
    }

    fn at(&self, x: f32, y: f32) -> Pos2 {
        self.rect.center() + vec2(x, y) * self.scale
    }

    /// One line, at most `width` points wide (cut past it); where it went.
    #[allow(clippy::too_many_arguments)]
    fn line(&self, at: Pos2, align: Align2, text: &str, size: f32, family: &FontFamily, color: egui::Color32, width: f32) -> Rect {
        self.line_on(&self.painter, at, align, text, (size, family), color, width)
    }

    #[allow(clippy::too_many_arguments)]
    fn line_on(
        &self,
        painter: &egui::Painter,
        at: Pos2,
        align: Align2,
        text: &str,
        (size, family): (f32, &FontFamily),
        color: egui::Color32,
        width: f32,
    ) -> Rect {
        let mut job = egui::text::LayoutJob::simple_singleline(text.to_owned(), FontId::new(size * self.scale, family.clone()), color);
        job.wrap = egui::text::TextWrapping::truncate_at_width(width * self.scale);
        let galley = painter.layout_job(job);
        let place = align.anchor_size(at, galley.size());
        painter.galley(place.min, galley, color);
        place
    }

    fn draw(&self, g: &Glance) {
        let (p, s) = (self.p, self.scale);
        let family = FontFamily::Proportional;
        let name = self.line(
            self.at(-75.0, -70.0),
            Align2::LEFT_CENTER,
            aurora_i18n::tr!("vehicle-weather"),
            11.0,
            &family,
            p.muted,
            104.0,
        );
        // what the top right corner has beside the name
        let aside = (150.0 - name.width() / s - 8.0).max(40.0);
        let c = self.at(0.0, 8.0);
        match g.temperature {
            Some(t) => {
                // the chance of rain or snow within the hour, on the arc
                paint::arc(&self.painter, c, 58.0 * s, THICK * s, [-SWEEP, SWEEP], |_| p.raised);
                let chance = g.chance_hour.unwrap_or(0.0).clamp(0.0, 1.0);
                if chance > 0.01 {
                    // it fills like a progress bar: the brand's gradient
                    // (docs/BRANDING.md, "Vehicle instruments")
                    let to = -SWEEP + 2.0 * SWEEP * chance;
                    let [teal, indigo, violet] = p.aurora_gradient();
                    paint::arc(&self.painter, c, 58.0 * s, THICK * s, [-SWEEP, to], |a| {
                        let t = (a + SWEEP) / SWEEP;
                        if t < 1.0 {
                            mix(violet, indigo, t)
                        } else {
                            mix(indigo, teal, t - 1.0)
                        }
                    });
                }
                widgets::paint_glyph(&self.painter, g.now.icon, self.at(0.0, -22.0), 22.0 * s, g.now.color);
                let text = weather_window::degrees(t, g.fahrenheit);
                self.line(self.at(0.0, 8.0), Align2::CENTER_CENTER, &text, 38.0, &self.bold, p.ink, 110.0);
                self.line(self.at(0.0, 36.0), Align2::CENTER_CENTER, g.now.title, 11.0, &family, p.ink, 100.0);
                if let Some(chance) = g.chance_hour {
                    let text = weather_window::chance_text(chance);
                    self.line(
                        self.at(0.0, 62.0),
                        Align2::CENTER_CENTER,
                        &text,
                        10.0,
                        &family,
                        p.indigo_light,
                        60.0,
                    );
                }
                if let Some(day) = &g.day {
                    if self.tile.width() > self.rect.width() + 1.0 {
                        // wider: after the name, across the tile's top
                        let at = pos2(name.right() + 10.0 * s, name.center().y);
                        let room = (self.tile.right() - at.x) / s - 6.0;
                        self.line_on(&self.top, at, Align2::LEFT_CENTER, day, (10.0, &family), p.muted, room);
                    } else {
                        self.line(self.at(75.0, -70.0), Align2::RIGHT_CENTER, day, 10.0, &family, p.muted, aside);
                    }
                }
            }
            None => {
                // the window's own weather: its sky, larger
                widgets::paint_glyph(&self.painter, g.now.icon, self.at(0.0, -6.0), 56.0 * s, g.now.color);
                self.line(
                    self.at(0.0, 42.0),
                    Align2::CENTER_CENTER,
                    g.now.title,
                    13.0,
                    &self.bold,
                    p.ink,
                    140.0,
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_tile_shows_more_as_it_grows() {
        assert_eq!(Shape::of(vec2(172.0, 172.0)), Shape::Small);
        assert_eq!(Shape::of(vec2(124.0, 124.0)), Shape::Small);
        // twice as wide: the graph beside the face
        assert_eq!(Shape::of(vec2(480.0, 172.0)), Shape::Wide);
        // too narrow for a graph however long
        assert_eq!(Shape::of(vec2(200.0, 120.0)), Shape::Small);
        assert_eq!(Shape::of(vec2(480.0, 400.0)), Shape::Large);
        let rect = Rect::from_min_size(Pos2::ZERO, vec2(480.0, 172.0));
        let (face, graph, days) = parts(rect);
        assert_eq!(face.size(), Vec2::splat(172.0));
        assert!(graph.is_some_and(|g| g.left() > face.right() && g.right() == rect.right()) && days.is_none());
        let rect = Rect::from_min_size(Pos2::ZERO, vec2(480.0, 400.0));
        let (face, graph, days) = parts(rect);
        let (graph, days) = (graph.expect("a graph"), days.expect("days"));
        assert!(graph.bottom() == face.bottom() && days.top() > face.bottom() && days.bottom() == rect.bottom());
    }
}

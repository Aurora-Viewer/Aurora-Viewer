//! The vehicle instruments' drawing (Aurora's own): one small glass tile
//! over the world per instrument, moved and resized one by one, kept in
//! mouselook, and the wolf menu's Vehicles entry. The figures come from
//! `crate::vehicle_hud`, read by `app/vehicle_hud.rs`.

use super::{menu, widgets};
use crate::theme::Palette;
use crate::vehicle_hud::{Action, Contact, FEET, Laps, Mode, Prefs, Reading, SpeedUnit, Widget, turn};
use egui::{Align2, Color32, FontId, Pos2, Rect, Sense, Shape, Stroke, Vec2, pos2, vec2};
use std::time::{Duration, Instant};

/// A tile's side by default, the one its drawing is measured for.
const SIDE: f32 = 148.0;
const SMALLEST: f32 = 104.0;
const GAP: f32 = 8.0;
/// Over the bottom bar and the Stand / Stop flying panel.
const ABOVE_BAR: f32 = 56.0;
/// Water shallower than this is shown in red (m).
const SHALLOW: f32 = 2.0;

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
        Widget::Depth => "droplet-filled",
        Widget::Attitude => "plane-tilt-filled",
        Widget::Altitude => "mountain-filled",
        Widget::Lap => "stopwatch",
        Widget::Drift => "steering-wheel-filled",
        Widget::Navigation => "compass-filled",
        Widget::Radar => "radar-filled",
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
fn default_rect(work: Rect, i: usize, count: usize) -> Rect {
    let step = SIDE + GAP;
    let columns = (((work.width() + GAP) / step) as usize).clamp(1, count.max(1));
    let (row, column) = (i / columns, i % columns);
    let in_row = (count - row * columns).min(columns);
    let left = work.center().x - (in_row as f32 * step - GAP) * 0.5;
    let top = work.bottom() - ABOVE_BAR - SIDE - row as f32 * step;
    Rect::from_min_size(pos2(left + column as f32 * step, top.max(work.top())).round(), Vec2::splat(SIDE))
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
            widgets::overlay_frame(ctx, p).inner_margin(egui::Margin::same(6)),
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
    let t = Tile::new(ui, p, rect, view);
    t.text(
        rect.center_top(),
        Align2::CENTER_TOP,
        widget_label(view.mode, widget),
        11.0,
        p.muted,
    );
    let mut action = None;
    match widget {
        Widget::Speed => t.speed(),
        Widget::Wind => t.wind(),
        Widget::Depth => t.depth(),
        Widget::Attitude => t.attitude(),
        Widget::Altitude => t.altitude(),
        Widget::Lap => t.lap(),
        Widget::Drift => t.drift(),
        Widget::Navigation => t.navigation(),
        Widget::Radar => t.radar(),
    }
    if widget == Widget::Lap {
        let at = Rect::from_min_max(pos2(rect.left(), rect.bottom() - 20.0), rect.right_bottom());
        let mut row = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(at)
                .layout(egui::Layout::right_to_left(egui::Align::Center)),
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
            Widget::Attitude | Widget::Wind | Widget::Drift | Widget::Navigation | Widget::Radar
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

/// What a tile draws with: its place, and the scale of its size.
struct Tile<'a> {
    painter: egui::Painter,
    p: &'a Palette,
    rect: Rect,
    scale: f32,
    view: &'a View<'a>,
    r: &'a Reading,
}

impl<'a> Tile<'a> {
    fn new(ui: &egui::Ui, p: &'a Palette, rect: Rect, view: &'a View<'a>) -> Tile<'a> {
        Tile {
            painter: ui.painter_at(rect),
            p,
            rect,
            scale: rect.size().min_elem() / (SIDE - 12.0),
            view,
            r: view.reading,
        }
    }

    /// One line, cut at the tile's width.
    fn text(&self, at: Pos2, align: Align2, text: &str, size: f32, color: Color32) {
        let mut job = egui::text::LayoutJob::simple_singleline(text.to_owned(), FontId::proportional(size * self.scale), color);
        job.wrap = egui::text::TextWrapping::truncate_at_width(self.rect.width());
        let galley = self.painter.layout_job(job);
        let place = align.anchor_size(at, galley.size());
        self.painter.galley(place.min, galley, color);
    }

    /// A point of the tile from its centre, in its scale.
    fn at(&self, x: f32, y: f32) -> Pos2 {
        self.rect.center() + vec2(x, y) * self.scale
    }

    /// The large figure with its unit under it.
    fn figure(&self, value: &str, unit: &str, color: Color32) {
        self.text(self.at(0.0, -6.0), Align2::CENTER_CENTER, value, 36.0, color);
        self.text(self.at(0.0, 18.0), Align2::CENTER_CENTER, unit, 12.0, self.p.muted);
    }

    /// The line at the bottom.
    fn foot(&self, text: &str, color: Color32) {
        self.text(self.rect.center_bottom(), Align2::CENTER_BOTTOM, text, 12.0, color);
    }

    fn unit(&self) -> SpeedUnit {
        self.view.prefs.of(self.view.mode).speed
    }

    fn speed_text(&self, speed: f32) -> String {
        let v = self.unit().convert(speed);
        aurora_i18n::number(f64::from(v), usize::from(v < 9.95))
    }

    fn length_unit(&self) -> &'static str {
        if self.view.prefs.feet {
            aurora_i18n::tr!("vehicle-unit-feet")
        } else {
            aurora_i18n::tr!("vehicle-unit-metres")
        }
    }

    fn length(&self, metres: f32, decimals: usize) -> String {
        let v = if self.view.prefs.feet { metres * FEET } else { metres };
        // (never "-0")
        let v = if v.abs() < 0.05 { 0.0 } else { v };
        aurora_i18n::number(f64::from(v), decimals)
    }

    /// A length with its unit.
    fn distance(&self, metres: f32) -> String {
        format!("{} {}", self.length(metres, 0), self.length_unit())
    }

    /// The dial's centre and radius.
    fn dial(&self) -> (Pos2, f32) {
        (self.at(0.0, -1.0), 46.0 * self.scale)
    }

    /// A point of the dial, `angle` degrees clockwise from its top.
    fn on_dial(&self, angle: f32, reach: f32) -> Pos2 {
        let (c, r) = self.dial();
        let a = angle.to_radians();
        c + vec2(a.sin(), -a.cos()) * r * reach
    }

    fn line(&self, width: f32, color: Color32) -> Stroke {
        Stroke::new(width * self.scale, color)
    }

    fn face(&self) {
        let (c, r) = self.dial();
        self.painter.circle(c, r, self.p.field, self.line(1.0, self.p.muted_dim));
    }

    /// A triangle at `angle` on the rim, its point to the centre.
    fn pointer(&self, angle: f32, color: Color32) {
        self.painter.add(Shape::convex_polygon(
            vec![
                self.on_dial(angle, 0.62),
                self.on_dial(angle - 11.0, 1.0),
                self.on_dial(angle + 11.0, 1.0),
            ],
            color,
            Stroke::NONE,
        ));
    }

    /// The north's letter on a dial whose top is our heading.
    fn north(&self) {
        let at = self.on_dial(-self.r.attitude.heading, 0.86);
        self.text(at, Align2::CENTER_CENTER, aurora_i18n::tr!("map-dir-n"), 10.0, self.p.rose);
    }

    fn speed(&self) {
        self.figure(&self.speed_text(self.r.speed()), speed_label(self.unit()), self.p.ink);
        let top = self.speed_text(self.r.top_speed);
        self.foot(&aurora_i18n::tr!("vehicle-top-speed", speed = top), self.p.muted);
    }

    fn wind(&self) {
        self.face();
        self.north();
        let Some((truly, felt)) = self.r.wind else {
            return;
        };
        let heading = self.r.attitude.heading;
        // the bow
        for side in [-1.0, 1.0] {
            let hull = [self.at(0.0, -24.0), self.at(8.0 * side, -6.0), self.at(6.0 * side, 18.0)];
            self.painter.line(hull.to_vec(), self.line(1.0, self.p.muted_dim));
        }
        if truly.speed > 0.05 {
            self.pointer(truly.from - heading, self.p.teal);
        }
        if felt.speed > 0.05 {
            self.pointer(felt.from - heading, self.p.amber);
        }
        let angle = turn(felt.from, heading);
        let text = format!("{}°", angle.abs().round() as i32);
        self.text(self.at(0.0, -1.0), Align2::CENTER_CENTER, &text, 16.0, self.p.ink);
        let label = aurora_i18n::tr!("vehicle-wind-true", speed = self.speed_text(truly.speed));
        self.text(self.rect.left_bottom(), Align2::LEFT_BOTTOM, &label, 11.0, self.p.teal);
        let label = aurora_i18n::tr!("vehicle-wind-felt", speed = self.speed_text(felt.speed));
        self.text(self.rect.right_bottom(), Align2::RIGHT_BOTTOM, &label, 11.0, self.p.amber);
    }

    fn depth(&self) {
        let color = |depth: f32| if depth < SHALLOW { self.p.danger } else { self.p.ink };
        match self.r.depth {
            Some(d) if d > 0.0 => self.figure(&self.length(d, 1), self.length_unit(), color(d)),
            Some(_) => self.figure("–", aurora_i18n::tr!("vehicle-depth-dry"), self.p.danger),
            None => self.figure("–", self.length_unit(), self.p.muted),
        }
        if let Some(d) = self.r.depth_ahead {
            let depth = format!("{} {}", self.length(d.max(0.0), 1), self.length_unit());
            let text = aurora_i18n::tr!("vehicle-depth-ahead", depth = depth);
            self.foot(&text, if d < SHALLOW { self.p.danger } else { self.p.muted });
        }
    }

    fn attitude(&self) {
        let (c, r) = self.dial();
        self.face();
        let a = self.r.attitude;
        // rolled to the right, the horizon's right end goes up; the nose up,
        // it goes down
        let tilt = -a.roll.to_radians();
        let down = vec2(-tilt.sin(), tilt.cos());
        let off = (a.pitch / 45.0).clamp(-0.95, 0.95);
        let half = off.acos();
        let middle = down.y.atan2(down.x);
        const STEPS: usize = 32;
        let ground: Vec<Pos2> = (0..=STEPS)
            .map(|i| {
                let angle = middle - half + 2.0 * half * i as f32 / STEPS as f32;
                c + vec2(angle.cos(), angle.sin()) * r
            })
            .collect();
        let horizon = ground.first().copied().zip(ground.last().copied());
        let fill = if self.view.mode == Mode::Boating {
            self.p.teal
        } else {
            self.p.amber
        };
        self.painter
            .add(Shape::convex_polygon(ground, fill.gamma_multiply(0.45), Stroke::NONE));
        if let Some((a, b)) = horizon {
            self.painter.line_segment([a, b], self.line(1.5, self.p.ink));
        }
        // ourselves, fixed
        for side in [-1.0, 1.0] {
            let wing = [c + vec2(side * r * 0.2, 0.0), c + vec2(side * r * 0.6, 0.0)];
            self.painter.line_segment(wing, self.line(3.0, self.p.violet_light));
        }
        self.painter.circle_filled(c, 2.5 * self.scale, self.p.violet_light);
        let text = if self.view.mode == Mode::Boating {
            format!("{}°", a.roll.abs().round() as i32)
        } else {
            aurora_i18n::tr!(
                "vehicle-pitch-bank",
                pitch = (a.pitch.round() as i32).to_string(),
                bank = (a.roll.round() as i32).to_string()
            )
        };
        self.foot(&text, self.p.ink);
    }

    fn altitude(&self) {
        let color = if self.r.terrain.is_some() { self.p.danger } else { self.p.ink };
        self.figure(&self.length(self.r.altitude, 0), self.length_unit(), color);
        let climb = self.r.velocity.z;
        let climb = if climb.abs() < 0.05 { 0.0 } else { climb };
        let sign = if climb > 0.0 { "+" } else { "" };
        let climb = format!("{sign}{} {}/s", self.length(climb, 1), self.length_unit());
        self.text(self.at(0.0, 36.0), Align2::CENTER_CENTER, &climb, 12.0, self.p.teal);
        if let Some(seconds) = self.r.terrain {
            let text = aurora_i18n::tr!("vehicle-terrain", seconds = seconds.to_string());
            self.foot(&text, self.p.danger);
        } else if let Some(height) = self.r.above_ground {
            let text = aurora_i18n::tr!("vehicle-above-ground", height = self.distance(height));
            self.foot(&text, self.p.muted);
        }
    }

    fn lap(&self) {
        let laps = self.view.laps;
        let current = laps.current(self.view.now).map_or_else(|| "–:––".to_owned(), |d| lap_time(d, 1));
        self.text(self.at(0.0, -24.0), Align2::CENTER_CENTER, &current, 26.0, self.p.ink);
        let row = |y: f32, text: String, color: Color32| {
            self.text(pos2(self.rect.left(), self.at(0.0, y).y), Align2::LEFT_CENTER, &text, 12.0, color);
        };
        let time = |d: Option<Duration>| d.map_or_else(|| "–".to_owned(), |d| lap_time(d, 2));
        row(2.0, aurora_i18n::tr!("vehicle-lap-last", time = time(laps.last)), self.p.ink);
        row(20.0, aurora_i18n::tr!("vehicle-lap-best", time = time(laps.best)), self.p.success);
        row(
            38.0,
            aurora_i18n::tr!("vehicle-lap-count", laps = laps.count.to_string()),
            self.p.muted,
        );
    }

    fn drift(&self) {
        self.face();
        for angle in [-60.0, -30.0, 0.0, 30.0, 60.0] {
            self.painter
                .line_segment([self.on_dial(angle, 0.88), self.on_dial(angle, 1.0)], self.line(1.0, self.p.muted));
        }
        let drift = self.r.drift();
        let angle = drift.unwrap_or(0.0);
        let (c, _) = self.dial();
        let color = if angle.abs() > 10.0 { self.p.amber } else { self.p.violet_light };
        self.painter.line_segment([c, self.on_dial(angle, 0.85)], self.line(3.0, color));
        self.painter.circle_filled(c, 3.0 * self.scale, color);
        let text = drift.map_or_else(|| "–".to_owned(), |d| format!("{}°", d.abs().round() as i32));
        self.text(self.at(0.0, 24.0), Align2::CENTER_CENTER, &text, 18.0, self.p.ink);
        let top = format!("{} {}", self.speed_text(self.r.top_speed), speed_label(self.unit()));
        self.foot(&aurora_i18n::tr!("vehicle-top-speed", speed = top), self.p.muted);
    }

    fn navigation(&self) {
        let heading = self.r.attitude.heading.round() as i32 % 360;
        self.text(
            self.at(0.0, -32.0),
            Align2::CENTER_CENTER,
            &format!("{heading:03}°"),
            28.0,
            self.p.ink,
        );
        let course = self
            .r
            .course()
            .map_or_else(|| "–".to_owned(), |c| format!("{:03}°", c.round() as i32 % 360));
        let course = aurora_i18n::tr!("vehicle-course", course = course);
        self.text(self.at(0.0, -11.0), Align2::CENTER_CENTER, &course, 11.0, self.p.muted);
        match &self.r.waypoint {
            Some(w) => {
                let label = if w.label.is_empty() {
                    aurora_i18n::tr!("ui-minimap-destination")
                } else {
                    &w.label
                };
                self.text(self.at(0.0, 7.0), Align2::CENTER_CENTER, label, 12.0, self.p.rose);
                let mut text = format!("{:03}° · {}", w.bearing.round() as i32 % 360, self.distance(w.distance));
                if let Some(seconds) = w.seconds {
                    text.push_str(&format!(" · {}", clock(seconds)));
                }
                self.text(self.at(0.0, 22.0), Align2::CENTER_CENTER, &text, 11.0, self.p.ink);
            }
            None => self.text(
                self.at(0.0, 14.0),
                Align2::CENTER_CENTER,
                aurora_i18n::tr!("vehicle-no-waypoint"),
                11.0,
                self.p.muted,
            ),
        }
        let Some(crossing) = &self.r.crossing else {
            return;
        };
        let (name, color) = if crossing.edge {
            (aurora_i18n::tr!("vehicle-no-region"), self.p.danger)
        } else if crossing.name.is_empty() {
            (aurora_i18n::tr!("vehicle-next-region"), self.p.ink)
        } else {
            (crossing.name.as_str(), self.p.ink)
        };
        self.text(self.at(0.0, 43.0), Align2::CENTER_CENTER, name, 12.0, color);
        let when = format!("{} · {}", self.distance(crossing.distance), clock(crossing.seconds));
        self.foot(&when, self.p.muted);
    }

    fn radar(&self) {
        let (c, r) = self.dial();
        self.face();
        let reach = range(self.view.mode);
        // our heading up
        let heading = self.r.attitude.heading.to_radians();
        let (sin, cos) = heading.sin_cos();
        let place = |v: glam::Vec2| c + vec2(v.x * cos - v.y * sin, -(v.x * sin + v.y * cos)) * (r / reach);
        // the picture fills the square inside the dial: a mesh is cut by
        // rectangles only
        let square = self
            .painter
            .with_clip_rect(Rect::from_center_size(c, Vec2::splat(r * std::f32::consts::SQRT_2)).intersect(self.rect));
        for g in self.view.ground {
            let (a, b) = (g.from, g.from + g.size);
            // north-west, north-east, south-east, south-west
            let corners = [glam::vec2(a.x, b.y), b, glam::vec2(b.x, a.y), a].map(place);
            super::minimap::textured_quad(&square, g.picture.id(), corners, widgets::PICTURE_TINT);
        }
        self.painter.circle_stroke(c, r * 0.5, self.line(1.0, self.p.muted_dim));
        self.north();
        if self.view.radar_restricted {
            self.foot(aurora_i18n::tr!("vehicle-radar-restricted"), self.p.muted);
            return;
        }
        if let Some(w) = &self.r.waypoint {
            let angle = w.bearing - self.r.attitude.heading;
            self.painter
                .circle_filled(self.on_dial(angle, (w.distance / reach).min(1.0)), 3.0 * self.scale, self.p.rose);
        }
        for contact in &self.r.contacts {
            if contact.at.truncate().length() <= reach {
                self.contact(contact, place(contact.at.truncate()), &place);
            }
        }
        // ourselves
        self.painter.add(Shape::convex_polygon(
            vec![
                c + vec2(0.0, -6.0) * self.scale,
                c + vec2(4.0, 5.0) * self.scale,
                c + vec2(-4.0, 5.0) * self.scale,
            ],
            self.p.violet_light,
            Stroke::NONE,
        ));
        let risk = self.r.contacts.iter().any(|c| c.risk);
        if risk {
            self.foot(aurora_i18n::tr!("vehicle-radar-risk"), self.p.danger);
        } else {
            self.foot(&self.distance(reach), self.p.muted);
        }
    }

    /// Another vehicle: a dot, where it will be in 3 s, and in the air its
    /// height from ours.
    fn contact(&self, contact: &Contact, at: Pos2, place: &impl Fn(glam::Vec2) -> Pos2) {
        let color = if contact.risk { self.p.danger } else { self.p.amber };
        let ahead = place((contact.at + contact.velocity * 3.0).truncate());
        self.painter.line_segment([at, ahead], self.line(1.5, color));
        self.painter.circle_filled(at, 3.5 * self.scale, color);
        if self.view.mode == Mode::Flying {
            let height = self.length(contact.at.z.round(), 0);
            let sign = if contact.at.z >= 0.5 { "+" } else { "" };
            self.text(
                at + vec2(5.0, 0.0) * self.scale,
                Align2::LEFT_CENTER,
                &format!("{sign}{height}"),
                9.0,
                color,
            );
        }
    }
}

/// `m:ss` with `decimals` of a second.
fn lap_time(d: Duration, decimals: usize) -> String {
    let unit = 10u128.pow(3 - decimals.min(3) as u32);
    let ticks = d.as_millis() / unit;
    let per_second = 1000 / unit;
    let (seconds, part) = (ticks / per_second, ticks % per_second);
    aurora_i18n::number_text(&format!("{}:{:02}.{part:0decimals$}", seconds / 60, seconds % 60))
}

/// `m:ss`, or hours and minutes.
fn clock(seconds: f32) -> String {
    let s = seconds.clamp(0.0, 359_999.0) as u32;
    if s >= 3600 {
        format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
    } else {
        format!("{}:{:02}", s / 60, s % 60)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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

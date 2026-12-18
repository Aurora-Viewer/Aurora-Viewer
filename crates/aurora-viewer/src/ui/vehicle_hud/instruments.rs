//! Each instrument's drawing: flat, one large figure, one thick arc or one
//! picture in plain colors. All in points of a tile of `DESIGN` by `DESIGN`,
//! from its center, scaled to the tile, in the roles of the palette.

use super::paint::{self, mix, polar};
use super::{View, range, sea_state_label, speed_label, widget_label};
use crate::theme::Palette;
use crate::ui::widgets;
use crate::vehicle_hud::{Contact, FEET, LOOK_AHEAD, Mode, Reading, SeaState, SpeedUnit, Steady, UNDERWAY, Widget, figure_decimals, turn};
use egui::{Align2, Color32, FontFamily, FontId, Pos2, Rect, Shape, Stroke, pos2, vec2};
use std::time::Duration;

/// The drawing's side.
pub const DESIGN: f32 = 160.0;
/// Its edge, inside the tile's.
const EDGE: f32 = 75.0;
/// The half of a speedometer's sweep.
const SWEEP: f32 = 120.0;
/// How thick the arcs are.
const THICK: f32 = 8.0;
/// Water shallower than this is shown in red (m).
const SHALLOW: f32 = 2.0;

/// What a tile draws with: its place, and the scale of its size.
pub struct Tile<'a> {
    painter: egui::Painter,
    p: &'a Palette,
    rect: Rect,
    scale: f32,
    view: &'a View<'a>,
    r: &'a Reading,
    bold: FontFamily,
    corner: egui::CornerRadius,
    /// Seconds, for what moves by itself; 0 with reduced motion.
    time: f64,
    /// How far the road has gone by (m).
    road: f32,
    /// The speed as its figure shows it, in its unit (`Steady`).
    shown_speed: f32,
    /// The width the tile's name takes, in the drawing's points.
    name: f32,
}

impl<'a> Tile<'a> {
    pub fn new(ui: &egui::Ui, p: &'a Palette, rect: Rect, view: &'a View<'a>) -> Tile<'a> {
        let still = ui.style().animation_time <= 0.0;
        let (time, dt) = ui.input(|i| (i.time, i.stable_dt));
        let speed = if still { 0.0 } else { view.reading.speed() };
        let unit = view.prefs.of(view.mode).speed;
        let (road, shown_speed) = ui.data_mut(|d| {
            let gone = d.get_temp_mut_or_default::<f32>(ui.scope_id().with("road"));
            *gone = (*gone + speed * dt.clamp(0.0, 0.1)).rem_euclid(1000.0);
            let gone = *gone;
            let steady = d.get_temp_mut_or_default::<Steady>(ui.scope_id().with("figure"));
            (gone, steady.figure(unit, view.reading.speed(), time))
        });
        Tile {
            painter: ui.painter_at(rect),
            p,
            rect,
            scale: rect.size().min_elem() / DESIGN,
            view,
            r: view.reading,
            bold: crate::ui::fonts::semibold(ui.ctx()),
            corner: ui.visuals().window_corner_radius,
            time: if still { 0.0 } else { time },
            road,
            shown_speed,
            name: 0.0,
        }
    }

    pub fn draw(mut self, widget: Widget) {
        let name = widget_label(self.view.mode, widget);
        let font = (11.0, &FontFamily::Proportional);
        let place = self.line_of(self.at(-EDGE, -70.0), Align2::LEFT_CENTER, name, font, self.p.muted, 104.0);
        self.name = place.width() / self.scale;
        match widget {
            Widget::Speed => self.speed(),
            Widget::Wind => self.wind(),
            Widget::Sea => self.sea(),
            Widget::Depth => self.depth(),
            Widget::Attitude if self.view.mode == Mode::Boating => self.heel(),
            Widget::Attitude => self.horizon(),
            Widget::Altitude => self.altitude(),
            Widget::Lap => self.lap(),
            Widget::Drift => self.drift(),
            Widget::Navigation => self.navigation(),
            Widget::Radar => self.radar(),
        }
    }

    /// One line, at most `width` wide: smaller, then cut. Its base line is
    /// the one of its full size: a figure that changes never moves it.
    fn line_of(&self, at: Pos2, align: Align2, text: &str, font: (f32, &FontFamily), color: Color32, width: f32) -> Rect {
        let (width, size) = (width * self.scale, font.0 * self.scale);
        let layout = |size: f32| {
            let mut job = egui::text::LayoutJob::simple_singleline(text.to_owned(), FontId::new(size, font.1.clone()), color);
            job.wrap = egui::text::TextWrapping::truncate_at_width(width);
            self.painter.layout_job(job)
        };
        let base = |galley: &egui::Galley| {
            let first = galley.rows.first().and_then(|row| row.glyphs.first());
            first.map_or(0.0, |glyph| glyph.pos.y)
        };
        let mut galley = layout(size);
        let (height, line) = (galley.size().y, base(&galley));
        if galley.elided {
            let free = self
                .painter
                .layout_no_wrap(text.to_owned(), FontId::new(size, font.1.clone()), color)
                .size()
                .x;
            // by steps: the size does not follow each figure's width either
            let smaller = (0.98 * width / free.max(1.0) * 20.0).floor() / 20.0;
            galley = layout(size * smaller.clamp(0.75, 1.0));
        }
        let place = align.anchor_size(at, vec2(galley.size().x, height));
        self.painter.galley(place.min + vec2(0.0, line - base(&galley)), galley, color);
        place
    }

    fn write(&self, (x, y): (f32, f32), align: Align2, text: &str, size: f32, color: Color32, width: f32) {
        let font = (size, &FontFamily::Proportional);
        self.line_of(self.at(x, y), align, text, font, color, width);
    }

    fn text(&self, at: (f32, f32), text: &str, size: f32, color: Color32, width: f32) {
        self.write(at, Align2::CENTER_CENTER, text, size, color, width);
    }

    fn strong(&self, at: Pos2, align: Align2, text: &str, size: f32, color: Color32) {
        self.line_of(at, align, text, (size, &self.bold), color, DESIGN);
    }

    /// The tile's figure, in its middle.
    fn figure(&self, y: f32, text: &str, size: f32, color: Color32) {
        self.strong(self.at(0.0, y), Align2::CENTER_CENTER, text, size, color);
    }

    /// The tile's figure at its left edge, its unit after it.
    fn figure_left(&self, y: f32, text: &str, unit: &str, size: f32, color: Color32) {
        let at = self.at(-EDGE, y);
        let place = self.line_of(at, Align2::LEFT_CENTER, text, (size, &self.bold), color, 80.0);
        // on the figure's base line, or near it
        let at = pos2(place.right() + 3.0 * self.scale, at.y + size * 0.36 * self.scale);
        let font = (11.0, &FontFamily::Proportional);
        self.line_of(at, Align2::LEFT_BOTTOM, unit, font, self.p.muted, 30.0);
    }

    /// What the top right corner says.
    fn aside(&self, text: &str, color: Color32) {
        let room = (2.0 * EDGE - self.name - 6.0).max(40.0);
        self.write((EDGE, -70.0), Align2::RIGHT_CENTER, text, 10.0, color, room);
    }

    /// A pair of figures at the bottom, left and right.
    fn feet(&self, left: (&str, Color32), right: (&str, Color32)) {
        for ((text, color), x, align) in [(left, -EDGE, Align2::LEFT_CENTER), (right, EDGE, Align2::RIGHT_CENTER)] {
            self.write((x, 70.0), align, text, 10.5, color, EDGE - 3.0);
        }
    }

    /// A warning across the bottom.
    fn alert(&self, text: &str) {
        let rect = Rect::from_min_max(self.at(-EDGE - 2.0, 59.0), self.at(EDGE + 2.0, 77.0));
        self.painter.rect_filled(rect, self.corner, self.p.danger);
        let font = (11.0, &self.bold);
        self.line_of(rect.center(), Align2::CENTER_CENTER, text, font, self.p.field, 2.0 * EDGE - 6.0);
    }

    /// A point of the drawing, from its center.
    fn at(&self, x: f32, y: f32) -> Pos2 {
        self.rect.center() + vec2(x, y) * self.scale
    }

    fn stroke(&self, width: f32, color: Color32) -> Stroke {
        Stroke::new(width * self.scale, color)
    }

    /// What an arc runs on, and the plain parts of a picture.
    fn track(&self) -> Color32 {
        self.p.raised
    }

    /// A part of an arc of radius `r` around the drawing's point `c`.
    fn arc(&self, c: Pos2, r: f32, a: [f32; 2], color: Color32) {
        paint::arc(&self.painter, c, r * self.scale, THICK * self.scale, a, |_| color);
    }

    /// The fill of what progresses: the brand's gradient, like the progress
    /// bars, from `a[0]` to `a[1]`.
    fn aurora_arc(&self, c: Pos2, r: f32, a: [f32; 2], to: f32) {
        let [teal, indigo, violet] = self.p.aurora_gradient();
        paint::arc(&self.painter, c, r * self.scale, THICK * self.scale, [a[0], to], |angle| {
            let t = 2.0 * (angle - a[0]) / (a[1] - a[0]);
            if t < 1.0 {
                mix(violet, indigo, t)
            } else {
                mix(indigo, teal, t - 1.0)
            }
        });
    }

    fn unit(&self) -> SpeedUnit {
        self.view.prefs.of(self.view.mode).speed
    }

    fn speed_text(&self, speed: f32) -> String {
        let v = self.unit().convert(speed);
        aurora_i18n::number(f64::from(v), figure_decimals(v))
    }

    fn length_unit(&self) -> &'static str {
        if self.view.prefs.feet {
            aurora_i18n::tr!("vehicle-unit-feet")
        } else {
            aurora_i18n::tr!("vehicle-unit-metres")
        }
    }

    /// Metres in the unit shown.
    fn shown(&self, metres: f32) -> f32 {
        if self.view.prefs.feet { metres * FEET } else { metres }
    }

    fn length(&self, metres: f32, decimals: usize) -> String {
        let v = self.shown(metres);
        // (never "-0")
        let v = if v.abs() < 0.05 { 0.0 } else { v };
        aurora_i18n::number(f64::from(v), decimals)
    }

    /// A length with its unit.
    fn distance(&self, metres: f32) -> String {
        format!("{} {}", self.length(metres, 0), self.length_unit())
    }

    fn top_speed(&self) {
        let top = self.speed_text(self.r.top_speed);
        self.aside(&aurora_i18n::tr!("vehicle-top-speed", speed = top), self.p.muted);
    }

    fn speed(&self) {
        let (p, s) = (self.p, self.scale);
        let unit = self.unit();
        let (c, r) = (self.at(0.0, 16.0), 63.0);
        // a dial that only widens: its figures stay where they are
        let least = match self.view.mode {
            Mode::Boating => 8.0,
            Mode::Flying => 45.0,
            Mode::Driving => 40.0,
        };
        let need = unit.convert(self.r.top_speed.max(self.r.speed()).max(least) * 1.05);
        let (full, step) = paint::scale(need);
        let angle = |v: f32| -SWEEP + 2.0 * SWEEP * (v / full).clamp(0.0, 1.0);
        self.arc(c, r, [-SWEEP, SWEEP], self.track());
        let here = angle(unit.convert(self.r.speed()));
        if self.r.speed() > 0.05 {
            self.aurora_arc(c, r, [-SWEEP, SWEEP], here);
        }
        let steps = (full / step).round().max(1.0) as usize;
        for i in 0..=steps {
            let at = polar(c, (r - 10.0) * s, angle(step * i as f32));
            self.painter.circle_filled(at, 1.1 * s, p.muted_dim);
        }
        if self.r.top_speed > UNDERWAY {
            let at = polar(c, r * s, angle(unit.convert(self.r.top_speed)));
            self.painter.circle_filled(at, 2.2 * s, p.amber);
        }
        // the arc follows the speed, the figure holds still (`Steady`)
        let shown = aurora_i18n::number(f64::from(self.shown_speed), figure_decimals(self.shown_speed));
        self.figure(12.0, &shown, 42.0, p.ink);
        self.text((0.0, 39.0), speed_label(unit), 12.0, p.muted, 70.0);
        for (v, side) in [(0.0, -1.0), (full, 1.0)] {
            let text = aurora_i18n::number(f64::from(v), usize::from(full % 1.0 > 0.01));
            self.text((side * 55.0, 62.0), &text, 9.5, p.muted_dim, 30.0);
        }
        self.top_speed();
    }

    /// The north's letter, around a dial whose top is our bow.
    fn north(&self, c: Pos2, reach: f32) {
        let at = polar(c, reach * self.scale, -self.r.attitude.heading);
        self.painter.circle_filled(at, 7.5 * self.scale, self.p.field);
        self.strong(at, Align2::CENTER_CENTER, aurora_i18n::tr!("map-dir-n"), 10.0, self.p.rose);
    }

    fn wind(&self) {
        let (p, s) = (self.p, self.scale);
        let (c, r) = (self.at(0.0, 2.0), 52.0);
        self.arc(c, r, [0.0, 360.0], self.track());
        // the close-hauled sectors: red to port, green to starboard
        self.arc(c, r, [-60.0, -24.0], mix(self.track(), p.danger, 0.55));
        self.arc(c, r, [24.0, 60.0], mix(self.track(), p.success, 0.55));
        // the boat, from above
        let hull = [
            (0.0, -37.0),
            (8.0, -25.0),
            (13.5, -10.0),
            (15.5, 6.0),
            (14.5, 20.0),
            (11.0, 33.0),
            (-11.0, 33.0),
            (-14.5, 20.0),
            (-15.5, 6.0),
            (-13.5, -10.0),
            (-8.0, -25.0),
        ];
        paint::filled(&self.painter, paint::turned(c, s, 0.0, &hull), self.track());
        self.north(c, r);
        let Some((truly, felt)) = self.r.wind else {
            return;
        };
        let heading = self.r.attitude.heading;
        // where it comes from, blowing on the boat
        for (wind, color, size) in [(truly, p.teal, 7.5), (felt, p.amber, 9.5)] {
            if wind.speed > 0.05 {
                let from = turn(wind.from, heading);
                let mark = paint::turned(polar(c, r * s, from), s, from, &[(-size, -size), (size, -size), (0.0, size * 1.25)]);
                self.painter.add(Shape::convex_polygon(mark, color, self.stroke(2.0, p.panel)));
            }
        }
        let text = format!("{}°", turn(felt.from, heading).abs().round() as i32);
        self.figure(4.0, &text, 26.0, p.ink);
        self.feet(
            (&aurora_i18n::tr!("vehicle-wind-true", speed = self.speed_text(truly.speed)), p.teal),
            (&aurora_i18n::tr!("vehicle-wind-felt", speed = self.speed_text(felt.speed)), p.amber),
        );
        self.aside(speed_label(self.unit()), p.muted_dim);
    }

    /// The waves drawn (Aurora's, enhanced water): their height, the sea
    /// state's word, where the swell comes from around a dial whose top is
    /// our bow, how often it comes, and whether the wind rises or eases
    /// within the hour (the auto weather's forecast).
    fn sea(&self) {
        let (p, s) = (self.p, self.scale);
        let (c, r) = (self.at(0.0, 2.0), 52.0);
        self.arc(c, r, [0.0, 360.0], self.track());
        self.north(c, r);
        let Some(sea) = self.r.sea else {
            self.text((0.0, 2.0), aurora_i18n::tr!("vehicle-sea-flat"), 11.0, p.muted, 2.0 * r - 16.0);
            return;
        };
        let height = sea.height();
        let state = SeaState::of(height);
        // calm to moderate, rough, high and over (docs/BRANDING.md,
        // "Vehicle instruments")
        let color = match state {
            SeaState::Calm | SeaState::Smooth | SeaState::Slight | SeaState::Moderate => p.violet_light,
            SeaState::Rough | SeaState::VeryRough => p.amber,
            _ => p.danger,
        };
        if sea.swell > 0.05 {
            // where it comes from, rolling toward us
            let from = turn(sea.swell_from, self.r.attitude.heading);
            let mark = paint::turned(polar(c, r * s, from), s, from, &[(-8.5, -8.5), (8.5, -8.5), (0.0, 10.5)]);
            self.painter.add(Shape::convex_polygon(mark, color, self.stroke(2.0, p.panel)));
        }
        self.figure(-6.0, &self.length(height, 1), 30.0, p.ink);
        self.text((0.0, 16.0), self.length_unit(), 11.0, p.muted, 40.0);
        self.text((0.0, 31.0), sea_state_label(state), 11.0, color, 2.0 * r - 20.0);
        let swell = if sea.swell > 0.05 && sea.period > 0.5 {
            aurora_i18n::tr!("vehicle-sea-swell", seconds = format!("{:.0}", sea.period)).to_string()
        } else {
            String::new()
        };
        let (trend, trend_color) = match self.r.wind_trend {
            Some(t) if t > 0.05 => (aurora_i18n::tr!("vehicle-wind-rising"), p.amber),
            Some(t) if t < -0.05 => (aurora_i18n::tr!("vehicle-wind-easing"), p.teal),
            _ => ("", p.muted),
        };
        self.feet((&swell, p.muted), (trend, trend_color));
    }

    /// The bottom, from here to where we are in ten seconds.
    fn depth(&self) {
        let (p, s) = (self.p, self.scale);
        let color = |depth: f32| if depth < SHALLOW { p.danger } else { p.ink };
        match self.r.depth() {
            Some(d) if d > 0.0 => self.figure_left(-41.0, &self.length(d, 1), self.length_unit(), 34.0, color(d)),
            Some(_) => self.figure_left(-41.0, "–", aurora_i18n::tr!("vehicle-depth-dry"), 34.0, p.danger),
            None => self.figure_left(-41.0, "–", "", 34.0, p.muted),
        }
        if let Some(d) = self.r.depth_ahead() {
            let depth = format!("{} {}", self.length(d.max(0.0), 1), self.length_unit());
            let text = aurora_i18n::tr!("vehicle-depth-ahead", depth = depth);
            self.aside(&text, if d < SHALLOW { p.danger } else { p.muted });
        }
        let (surface, end) = (-4.0, 77.0);
        let water = Rect::from_min_max(self.at(-EDGE - 2.0, surface), self.at(EDGE + 2.0, end));
        let sea = mix(p.field, p.teal, 0.32);
        self.painter.rect_filled(water, self.corner, sea);
        let screen = self
            .painter
            .with_clip_rect(Rect::from_min_max(self.at(-80.0, surface - 20.0), water.max).intersect(self.painter.clip_rect()));
        let deepest = self.r.bottom.iter().copied().fold(0.0, f32::max);
        let full = deepest.max(4.0) * 1.3;
        let y = |metres: f32| surface + (end - surface) * (metres / full).clamp(-0.15, 1.0);
        let boat = -54.0;
        if let Some(first) = self.r.bottom.first() {
            let across = (EDGE + 2.0 - boat) / (2 * LOOK_AHEAD) as f32;
            let mut floor = vec![(-EDGE - 2.0, y(*first))];
            floor.extend(self.r.bottom.iter().enumerate().map(|(i, d)| (boat + across * i as f32, y(*d))));
            floor.push((EDGE + 2.0, floor[floor.len() - 1].1));
            let land = mix(p.field, p.navy, 0.3);
            let mut mesh = egui::Mesh::default();
            for (x, top) in &floor {
                mesh.colored_vertex(self.at(*x, *top), land);
                mesh.colored_vertex(self.at(*x, end), land);
            }
            for i in 1..floor.len() as u32 {
                mesh.add_triangle(2 * i - 2, 2 * i - 1, 2 * i);
                mesh.add_triangle(2 * i, 2 * i - 1, 2 * i + 1);
            }
            screen.add(Shape::mesh(mesh));
            let top: Vec<Pos2> = floor.iter().map(|(x, y)| self.at(*x, *y)).collect();
            screen.line(top, self.stroke(2.5, p.teal));
            // what is too shallow
            for pair in floor.windows(2).filter(|pair| pair.iter().all(|(_, at)| *at < y(SHALLOW))) {
                let ends = [self.at(pair[0].0, pair[0].1), self.at(pair[1].0, pair[1].1)];
                screen.line_segment(ends, self.stroke(2.5, p.danger));
                for end in ends {
                    screen.circle_filled(end, 1.25 * s, p.danger);
                }
            }
        }
        let limit = y(SHALLOW);
        screen.add(Shape::dashed_line(
            &[self.at(-EDGE - 2.0, limit), self.at(EDGE + 2.0, limit)],
            self.stroke(1.3, p.danger),
            3.5 * s,
            4.0 * s,
        ));
        let bob = 1.2 * ((self.time % 1000.0) as f32 * 1.6).sin();
        let afloat = self.at(boat, surface + bob);
        let hull = [(-15.0, -5.0), (16.0, -5.0), (9.0, 5.0), (-11.0, 5.0)];
        paint::filled(&screen, paint::turned(afloat, s, 0.0, &hull), p.ink);
        let cabin = [(-7.0, -11.5), (2.5, -11.5), (7.0, -5.8), (-8.0, -5.8)];
        paint::filled(&screen, paint::turned(afloat, s, 0.0, &cabin), p.violet_light);
    }

    /// An arc to both sides of the top, filled from the middle to `angle`.
    /// Returns its center.
    fn swing(&self, angle: f32, reach: f32, worrying: [f32; 2]) -> (Pos2, Color32) {
        let (c, r) = (self.at(0.0, 18.0), 66.0);
        let color = match angle.abs() {
            a if a > worrying[1] => self.p.danger,
            a if a > worrying[0] => self.p.amber,
            _ => self.p.violet_light,
        };
        self.arc(c, r, [-reach, reach], self.track());
        self.arc(c, r, [0.0, angle.clamp(-reach, reach)], color);
        for side in [-1.0, 1.0] {
            for at in worrying {
                let at = polar(c, (r - 10.0) * self.scale, side * at);
                self.painter.circle_filled(at, 1.2 * self.scale, self.p.muted_dim);
            }
        }
        let top = [polar(c, (r - 6.5) * self.scale, 0.0), polar(c, (r + 6.5) * self.scale, 0.0)];
        self.painter.line_segment(top, self.stroke(2.0, self.p.ink));
        (c, if color == self.p.violet_light { self.p.ink } else { color })
    }

    /// A boat's heel: the boat leans on the water.
    fn heel(&self) {
        let (p, s) = (self.p, self.scale);
        let roll = self.r.attitude.roll;
        let (_, color) = self.swing(roll, 60.0, [20.0, 35.0]);
        let afloat = self.at(0.0, 22.0);
        for (points, color) in [
            (&[(2.0, -44.0), (19.0, -5.0), (2.0, -5.0)][..], p.violet_light),
            (&[(-2.0, -35.0), (-2.0, -5.0), (-15.0, -5.0)][..], p.violet),
            (&[(-23.0, -1.5), (23.0, -1.5), (15.0, 9.0), (-15.0, 9.0)][..], p.ink),
        ] {
            paint::filled(&self.painter, paint::turned(afloat, s, roll, points), color);
        }
        // the water, in front of her
        for (y, half) in [(32.0, 46.0), (38.5, 26.0)] {
            let line = Rect::from_min_max(self.at(-half, y - 1.5), self.at(half, y + 1.5));
            self.painter.rect_filled(line, widgets::TRACK_RADIUS, p.teal);
        }
        self.figure(59.0, &format!("{}°", roll.abs().round() as i32), 30.0, color);
    }

    /// A plane's artificial horizon.
    fn horizon(&self) {
        let (p, s) = (self.p, self.scale);
        let a = self.r.attitude;
        // degrees of pitch from the center to the rim
        const REACH: f32 = 32.0;
        let (c, r) = (self.at(0.0, 0.0), 50.0 * s);
        // rolled to the right, the horizon's right end goes up
        let tilt = -a.roll.to_radians();
        let down = vec2(-tilt.sin(), tilt.cos());
        let along = vec2(down.y, -down.x);
        let off = (a.pitch / REACH).clamp(-0.95, 0.95);
        self.painter.circle_filled(c, r, mix(p.indigo, p.indigo_light, 0.45));
        let ground = paint::under(c, r, down, off);
        paint::filled(&self.painter, ground.clone(), mix(p.field, p.navy, 0.3));
        if let (Some(a), Some(b)) = (ground.first(), ground.last()) {
            self.painter.line_segment([*a, *b], self.stroke(2.0, p.on_accent));
        }
        let faint = p.on_accent.gamma_multiply(0.65);
        for mark in (-80i32..=80).step_by(10).filter(|m| *m != 0) {
            let away = (a.pitch - mark as f32) / REACH;
            // (not through our wings)
            if (0.12..0.72).contains(&away.abs()) {
                let c = c + down * away * r;
                let half = along * r * if mark % 20 == 0 { 0.3 } else { 0.18 };
                self.painter.line_segment([c - half, c + half], self.stroke(1.5, faint));
            }
        }
        // ourselves, fixed
        for side in [-1.0, 1.0] {
            let wing = [(32.0, 0.0), (13.0, 0.0), (7.0, 6.0)];
            let points = wing.iter().map(|(x, y)| c + vec2(x * side, *y) * s).collect();
            self.painter.line(points, self.stroke(3.5, p.amber));
        }
        self.painter.circle_filled(c, 2.6 * s, p.amber);
        // the bank, around it
        for angle in [-60.0, -45.0, -30.0, -15.0, 0.0, 15.0, 30.0, 45.0, 60.0] {
            let at = polar(c, 57.0 * s, angle);
            let (size, color) = if angle == 0.0 { (2.2, p.ink) } else { (1.4, p.muted_dim) };
            self.painter.circle_filled(at, size * s, color);
        }
        let at = polar(c, 55.0 * s, -a.roll);
        let mark = paint::turned(at, s, -a.roll, &[(-5.5, 5.5), (0.0, -5.0), (5.5, 5.5)]);
        self.painter.add(Shape::convex_polygon(mark, p.amber, self.stroke(2.0, p.panel)));
        let text = aurora_i18n::tr!(
            "vehicle-pitch-bank",
            pitch = (a.pitch.round() as i32).to_string(),
            bank = (a.roll.round() as i32).to_string()
        );
        self.text((0.0, 69.0), &text, 11.5, p.ink, 2.0 * EDGE);
    }

    /// The height, its tape over the land and the water, and the climb.
    fn altitude(&self) {
        let (p, s) = (self.p, self.scale);
        let alert = self.r.terrain.is_some();
        let color = if alert { p.danger } else { p.ink };
        self.figure_left(-16.0, &self.length(self.r.altitude, 0), self.length_unit(), 38.0, color);
        let climb = self.r.velocity.z;
        let climb = if climb.abs() < 0.05 { 0.0 } else { climb };
        let tone = if climb < 0.0 { p.amber } else { p.teal };
        let mark = self.at(-EDGE + 5.0, 16.0);
        if climb != 0.0 {
            let angle = if climb > 0.0 { 0.0 } else { 180.0 };
            let arrow = paint::turned(mark, s, angle, &[(0.0, -4.5), (5.0, 4.0), (-5.0, 4.0)]);
            paint::filled(&self.painter, arrow, tone);
        }
        let text = format!("{} {}/s", self.length(climb.abs(), 1), self.length_unit());
        self.write((-EDGE + 14.0, 16.0), Align2::LEFT_CENTER, &text, 13.0, tone, 72.0);
        if let Some(height) = self.r.above_ground {
            let text = aurora_i18n::tr!("vehicle-above-ground", height = self.distance(height));
            self.write((-EDGE, 36.0), Align2::LEFT_CENTER, &text, 11.0, p.muted, 88.0);
        }
        // the units from the tape's middle to an end, and its figures' step
        let (half, step, small) = if self.view.prefs.feet { (150.0, 50, 10) } else { (50.0, 20, 5) };
        let here = self.shown(self.r.altitude);
        let (top, bottom) = (-76.0, if alert { 54.0 } else { 77.0 });
        let middle = -16.0;
        let y = |v: f32| middle + (here - v) / half * 66.0;
        let tape = Rect::from_min_max(self.at(34.0, top), self.at(EDGE + 2.0, bottom));
        self.painter.rect_filled(tape, self.corner, p.field);
        let level = |v: f32, color: Color32| {
            let from = y(v);
            if from < bottom {
                let fill = Rect::from_min_max(self.at(34.0, from.max(top)), tape.max);
                self.painter.rect_filled(fill, self.corner, mix(p.field, color, 0.4));
                if from > top {
                    self.painter
                        .line_segment([fill.left_top(), fill.right_top()], self.stroke(2.0, color));
                }
            }
        };
        level(0.0, p.teal);
        if let Some(height) = self.r.above_ground {
            level(here - self.shown(height), p.amber);
        }
        let first = ((here - 2.0 * half) / small as f32).floor() as i32;
        let last = ((here + half) / small as f32).ceil() as i32;
        for v in (first..=last).map(|i| i * small) {
            let at = y(v as f32);
            if at < top + 5.0 || at > bottom - 5.0 {
                continue;
            }
            // paler towards the ends
            let near = (1.0 - ((at - middle) / 95.0).abs()).clamp(0.2, 1.0);
            let main = v % step == 0;
            let length = if main { 8.0 } else { 4.0 };
            let line = [self.at(38.0, at), self.at(38.0 + length, at)];
            self.painter.line_segment(line, self.stroke(1.4, p.muted.gamma_multiply(near)));
            if main {
                let at = self.at(EDGE - 2.0, at);
                self.strong(at, Align2::RIGHT_CENTER, &v.to_string(), 9.5, p.ink.gamma_multiply(near));
            }
        }
        let mark = [(29.0, -6.5), (38.0, 0.0), (29.0, 6.5)].map(|(x, dy)| self.at(x, middle + dy));
        paint::filled(&self.painter, mark.to_vec(), p.violet_light);
        if let Some(seconds) = self.r.terrain {
            self.alert(&aurora_i18n::tr!("vehicle-terrain", seconds = seconds.to_string()));
        }
    }

    /// The lap in progress fills the ring, over the best one's time.
    fn lap(&self) {
        let p = self.p;
        let laps = self.view.laps;
        let current = laps.current(self.view.now);
        let (c, r) = (self.at(0.0, 3.0), 51.0);
        self.arc(c, r, [0.0, 360.0], self.track());
        if let Some(now) = current {
            // a minute while there is no best lap
            let whole = laps.best.map_or(60.0, |d| d.as_secs_f32().max(0.1));
            let part = now.as_secs_f32() / whole;
            if laps.best.is_some() && part > 1.0 {
                self.arc(c, r, [0.0, 360.0], p.amber);
            } else {
                let part = if laps.best.is_some() { part } else { part.fract() };
                self.aurora_arc(c, r, [0.0, 360.0], 360.0 * part);
            }
        }
        let text = current.map_or_else(|| "–:––".to_owned(), |d| lap_time(d, 1));
        self.line_of(self.at(0.0, 0.0), Align2::CENTER_CENTER, &text, (25.0, &self.bold), p.ink, 84.0);
        let count = aurora_i18n::tr!("vehicle-lap-count", laps = laps.count.to_string());
        self.text((0.0, 22.0), &count, 11.0, p.muted, 70.0);
        let time = |d: Option<Duration>| d.map_or_else(|| "–".to_owned(), |d| lap_time(d, 2));
        self.feet(
            (&aurora_i18n::tr!("vehicle-lap-last", time = time(laps.last)), p.ink),
            (&aurora_i18n::tr!("vehicle-lap-best", time = time(laps.best)), p.success),
        );
    }

    /// The car on its road, our course up: how far it slides.
    fn drift(&self) {
        let (p, s) = (self.p, self.scale);
        let drift = self.r.drift();
        // the course is to the nose's right by that much: the nose, to its left
        let nose = -drift.unwrap_or(0.0);
        let (_, color) = self.swing(nose, 75.0, [10.0, 35.0]);
        for x in [-26.0, 26.0] {
            let (top, end, gap, dash) = (-24.0, 40.0, 16.0, 8.0);
            // 3 points a metre
            let mut y = top - gap + (self.road * 3.0) % gap;
            while y < end {
                let (from, to) = (y.max(top), (y + dash).min(end));
                if to > from {
                    self.painter
                        .line_segment([self.at(x, from), self.at(x, to)], self.stroke(2.5, p.muted_dim));
                }
                y += gap;
            }
        }
        let c = self.at(0.0, 9.0);
        let dark = mix(p.field, p.navy, 0.4);
        for (points, color) in [
            (
                &[
                    (-9.0, -27.0),
                    (9.0, -27.0),
                    (13.0, -21.0),
                    (13.5, 20.0),
                    (10.5, 26.0),
                    (-10.5, 26.0),
                    (-13.5, 20.0),
                    (-13.0, -21.0),
                ][..],
                p.violet,
            ),
            (&[(-9.5, -10.0), (9.5, -10.0), (8.0, -2.5), (-8.0, -2.5)][..], dark),
            (&[(-8.0, 12.5), (8.0, 12.5), (9.5, 18.0), (-9.5, 18.0)][..], dark),
            (&[(-8.0, 0.0), (8.0, 0.0), (8.0, 10.0), (-8.0, 10.0)][..], p.violet_light),
        ] {
            paint::filled(&self.painter, paint::turned(c, s, nose, points), color);
        }
        let text = drift.map_or_else(|| "–".to_owned(), |d| format!("{}°", d.abs().round() as i32));
        self.figure(60.0, &text, 30.0, color);
        self.top_speed();
    }

    /// Our heading on its ribbon, then where we are going.
    fn navigation(&self) {
        let (p, s) = (self.p, self.scale);
        let heading = self.r.attitude.heading;
        self.figure(-41.0, &format!("{:03}°", heading.round() as i32 % 360), 30.0, p.ink);
        // the ribbon: the degrees to each side
        const SIDE: f32 = 62.0;
        let x = |off: f32| off / SIDE * (EDGE + 2.0);
        let y = -14.0;
        for mark in (((heading - SIDE) / 10.0).ceil() as i32..=((heading + SIDE) / 10.0).floor() as i32).map(|i| i * 10) {
            let off = mark as f32 - heading;
            let near = (1.6 * (0.88 - off.abs() / SIDE)).clamp(0.0, 1.0);
            if mark % 30 != 0 {
                self.painter
                    .circle_filled(self.at(x(off), y), 1.3 * s, p.muted_dim.gamma_multiply(near));
                continue;
            }
            let (text, color) = match mark.rem_euclid(360) {
                0 => (aurora_i18n::tr!("map-dir-n").to_owned(), p.rose),
                90 => (aurora_i18n::tr!("map-dir-e").to_owned(), p.ink),
                180 => (aurora_i18n::tr!("map-dir-s").to_owned(), p.ink),
                270 => (aurora_i18n::tr!("map-dir-w").to_owned(), p.ink),
                degrees => (degrees.to_string(), p.muted),
            };
            self.strong(self.at(x(off), y), Align2::CENTER_CENTER, &text, 11.0, color.gamma_multiply(near));
        }
        let caret = |off: f32, color: Color32| {
            let at = self.at(x(off.clamp(-SIDE + 4.0, SIDE - 4.0)), y + 13.0);
            let mark = paint::turned(at, s, 0.0, &[(0.0, -4.0), (4.5, 3.5), (-4.5, 3.5)]);
            paint::filled(&self.painter, mark, color);
        };
        if let Some(course) = self.r.course() {
            caret(turn(course, heading), p.success);
            let course = format!("{:03}°", course.round() as i32 % 360);
            self.aside(&aurora_i18n::tr!("vehicle-course", course = course), p.success);
        }
        let row = |y: f32, left: (&str, Color32), right: (&str, Color32), size: f32| {
            self.write((-EDGE, y), Align2::LEFT_CENTER, left.0, size, left.1, 94.0);
            self.write((EDGE, y), Align2::RIGHT_CENTER, right.0, size, right.1, 52.0);
        };
        match &self.r.waypoint {
            Some(w) => {
                caret(turn(w.bearing, heading), p.rose);
                let label = if w.label.is_empty() {
                    aurora_i18n::tr!("ui-minimap-destination")
                } else {
                    &w.label
                };
                let time = w.seconds.map(clock).unwrap_or_default();
                row(16.0, (label, p.rose), (&time, p.ink), 12.0);
                let bearing = format!("{:03}°", w.bearing.round() as i32 % 360);
                row(30.0, (&bearing, p.muted), (&self.distance(w.distance), p.muted), 10.5);
            }
            None => self.text((0.0, 23.0), aurora_i18n::tr!("vehicle-no-waypoint"), 10.5, p.muted, 2.0 * EDGE),
        }
        let Some(crossing) = &self.r.crossing else {
            return;
        };
        let (name, color) = if crossing.edge {
            (aurora_i18n::tr!("vehicle-no-region"), p.danger)
        } else if crossing.name.is_empty() {
            (aurora_i18n::tr!("vehicle-next-region"), p.ink)
        } else {
            (crossing.name.as_str(), p.ink)
        };
        // the border comes: the line fills over the last minute
        let line = |to: f32| Rect::from_min_max(self.at(-EDGE, 43.0), self.at(to, 46.0));
        self.painter.rect_filled(line(EDGE), widgets::TRACK_RADIUS, self.track());
        let near = 1.0 - (crossing.seconds / 60.0).clamp(0.0, 1.0);
        if near > 0.02 {
            let color = if crossing.edge { p.danger } else { p.teal };
            self.painter
                .rect_filled(line(-EDGE + 2.0 * EDGE * near), widgets::TRACK_RADIUS, color);
        }
        row(58.0, (name, color), (&clock(crossing.seconds), p.ink), 12.0);
        let what = if crossing.edge || crossing.name.is_empty() {
            ""
        } else {
            aurora_i18n::tr!("vehicle-next-region")
        };
        row(71.0, (what, p.muted), (&self.distance(crossing.distance), p.muted), 10.5);
    }

    fn radar(&self) {
        let (p, s) = (self.p, self.scale);
        let (c, r) = (self.at(0.0, 6.0), 62.0 * s);
        let reach = range(self.view.mode);
        // our heading up
        let heading = self.r.attitude.heading;
        let (sin, cos) = heading.to_radians().sin_cos();
        let place = |v: glam::Vec2| c + vec2(v.x * cos - v.y * sin, -(v.x * sin + v.y * cos)) * (r / reach);
        self.painter.circle_filled(c, r, p.field);
        for g in self.view.ground {
            let (a, b) = (g.from, g.from + g.size);
            // north-west, north-east, south-east, south-west
            let corners = [glam::vec2(a.x, b.y), b, glam::vec2(b.x, a.y), a].map(place);
            paint::round_picture(&self.painter, g.picture.id(), corners, c, r, widgets::PICTURE_TINT);
        }
        if !self.view.ground.is_empty() {
            // the map recedes behind the marks
            self.painter.circle_filled(c, r, p.field.gamma_multiply(0.45));
        }
        for ring in [1.0 / 3.0, 2.0 / 3.0] {
            self.painter.circle_stroke(c, r * ring, self.stroke(1.2, self.track()));
        }
        self.aside(&self.distance(reach), p.muted);
        if self.view.radar_restricted {
            self.text((0.0, 34.0), aurora_i18n::tr!("vehicle-radar-restricted"), 10.5, p.muted, 100.0);
        } else {
            if let Some(w) = &self.r.waypoint {
                let at = polar(c, r * (w.distance / reach).min(0.93), w.bearing - heading);
                let mark = paint::turned(at, s, 0.0, &[(0.0, -5.5), (5.0, 0.0), (0.0, 5.5), (-5.0, 0.0)]);
                paint::filled(&self.painter, mark, p.rose);
            }
            for contact in &self.r.contacts {
                if contact.at.truncate().length() <= reach {
                    self.contact(contact, (c, r), &place);
                }
            }
        }
        // ourselves
        let us = paint::turned(c, s, 0.0, &[(0.0, -9.0), (6.5, 7.0), (0.0, 3.5), (-6.5, 7.0)]);
        paint::filled(&self.painter, vec![us[0], us[1], us[2]], p.violet_light);
        paint::filled(&self.painter, vec![us[0], us[2], us[3]], p.violet_light);
        self.north(c, 54.0);
        if !self.view.radar_restricted && self.r.contacts.iter().any(|c| c.risk) {
            self.alert(aurora_i18n::tr!("vehicle-radar-risk"));
        }
    }

    /// Another vehicle: an arrow along its course, where it will be in 3 s,
    /// and in the air its height from ours.
    fn contact(&self, contact: &Contact, (c, r): (Pos2, f32), place: &impl Fn(glam::Vec2) -> Pos2) {
        let (p, s) = (self.p, self.scale);
        let color = if contact.risk { p.danger } else { p.amber };
        let at = place(contact.at.truncate());
        if contact.risk {
            let beat = 0.5 + 0.5 * (self.time * 4.0).sin() as f32;
            self.painter.circle_filled(at, (10.0 + 3.0 * beat) * s, color.gamma_multiply(0.28));
        }
        if contact.velocity.truncate().length() > UNDERWAY {
            let ahead = place((contact.at + contact.velocity * 3.0).truncate());
            if (ahead - c).length() < r {
                self.painter.line_segment([at, ahead], self.stroke(2.0, color.gamma_multiply(0.5)));
            }
            let way = ahead - at;
            let angle = way.x.atan2(-way.y).to_degrees();
            let shape = paint::turned(at, s, angle, &[(0.0, -7.0), (5.0, 5.0), (-5.0, 5.0)]);
            paint::filled(&self.painter, shape, color);
        } else {
            self.painter.circle_filled(at, 4.0 * s, color);
        }
        if self.view.mode == Mode::Flying {
            let height = self.length(contact.at.z.round(), 0);
            let sign = if contact.at.z >= 0.5 { "+" } else { "" };
            // on the side that keeps it inside
            let (x, align) = if at.x > c.x {
                (9.0, Align2::LEFT_CENTER)
            } else {
                (-9.0, Align2::RIGHT_CENTER)
            };
            self.strong(at + vec2(x, 0.0) * s, align, &format!("{sign}{height}"), 10.0, color);
        }
    }
}

/// `m:ss` with `decimals` of a second.
pub fn lap_time(d: Duration, decimals: usize) -> String {
    let unit = 10u128.pow(3 - decimals.min(3) as u32);
    let ticks = d.as_millis() / unit;
    let per_second = 1000 / unit;
    let (seconds, part) = (ticks / per_second, ticks % per_second);
    aurora_i18n::number_text(&format!("{}:{:02}.{part:0decimals$}", seconds / 60, seconds % 60))
}

/// `m:ss`, or hours and minutes.
pub fn clock(seconds: f32) -> String {
    let s = seconds.clamp(0.0, 359_999.0) as u32;
    if s >= 3600 {
        format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
    } else {
        format!("{}:{:02}", s / 60, s % 60)
    }
}

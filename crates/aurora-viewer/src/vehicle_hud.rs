//! The vehicle instruments' rules (Aurora's own): the modes of the wolf
//! menu's Vehicles entry, what each shows, and the maths behind it. Nothing
//! here reads the world (`app/vehicle_hud.rs` does) nor draws
//! (`ui/vehicle_hud.rs`).
//!
//! Second Life axes: X east, Y north, Z up, metres and seconds. A bearing is
//! in degrees from north, clockwise; a wind's bearing is where it comes
//! from.
//!
//! Everything comes from what any viewer receives: positions, the land, the
//! region's wind. What only the vehicle's script knows (fuel, gears, a
//! racing wind of its own) is not shown, and nothing is sent.

use glam::{DVec2, DVec3, Quat, Vec2, Vec3};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    Boating,
    Flying,
    Driving,
}

impl Mode {
    pub const ALL: [Mode; 3] = [Mode::Boating, Mode::Flying, Mode::Driving];

    /// The instruments of the mode, in the order they are laid out.
    pub fn widgets(self) -> &'static [Widget] {
        use Widget::*;
        match self {
            Mode::Boating => &[Speed, Wind, Sea, Depth, Attitude, Navigation, Radar],
            Mode::Flying => &[Speed, Attitude, Altitude, Navigation, Radar],
            Mode::Driving => &[Speed, Lap, Drift, Navigation, Radar],
        }
    }

    /// Part of the instruments' window ids: never renamed (saved layouts).
    pub fn key(self) -> &'static str {
        match self {
            Mode::Boating => "boating",
            Mode::Flying => "flying",
            Mode::Driving => "driving",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Widget {
    Speed,
    Wind,
    /// The waves Aurora draws (enhanced water): their height, their sea
    /// state, where the swell comes from.
    Sea,
    Depth,
    /// The horizon of a plane, the heel of a boat.
    Attitude,
    Altitude,
    Lap,
    Drift,
    Navigation,
    Radar,
}

impl Widget {
    /// Part of the instruments' window ids: never renamed (saved layouts).
    pub fn key(self) -> &'static str {
        match self {
            Widget::Speed => "speed",
            Widget::Wind => "wind",
            Widget::Sea => "sea",
            Widget::Depth => "depth",
            Widget::Attitude => "attitude",
            Widget::Altitude => "altitude",
            Widget::Lap => "lap",
            Widget::Drift => "drift",
            Widget::Navigation => "navigation",
            Widget::Radar => "radar",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SpeedUnit {
    #[default]
    Knots,
    Kmh,
    Mph,
    Ms,
}

impl SpeedUnit {
    pub const ALL: [SpeedUnit; 4] = [SpeedUnit::Knots, SpeedUnit::Kmh, SpeedUnit::Mph, SpeedUnit::Ms];

    /// A speed in m/s, in this unit.
    pub fn convert(self, speed: f32) -> f32 {
        speed
            * match self {
                SpeedUnit::Knots => 3600.0 / 1852.0,
                SpeedUnit::Kmh => 3.6,
                SpeedUnit::Mph => 3600.0 / 1609.344,
                SpeedUnit::Ms => 1.0,
            }
    }
}

pub const FEET: f32 = 1.0 / 0.3048;

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ModePrefs {
    pub speed: SpeedUnit,
    /// The instruments turned off: one added later shows by itself.
    pub hidden: BTreeSet<Widget>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Prefs {
    /// The mode whose instruments are shown, none by default.
    pub mode: Option<Mode>,
    /// Only while seated on a vehicle (`Aboard`).
    pub aboard_only: bool,
    /// Heights, depths and distances in feet.
    pub feet: bool,
    /// The weather tile (Aurora Weather's, `ui/vehicle_hud/weather.rs`):
    /// shown on its own, with or without a mode, off by default.
    pub weather: bool,
    pub boating: ModePrefs,
    pub flying: ModePrefs,
    pub driving: ModePrefs,
}

impl Default for Prefs {
    fn default() -> Self {
        Prefs {
            mode: None,
            aboard_only: false,
            feet: false,
            weather: false,
            boating: ModePrefs::default(),
            flying: ModePrefs::default(),
            driving: ModePrefs {
                speed: SpeedUnit::Kmh,
                ..ModePrefs::default()
            },
        }
    }
}

impl Prefs {
    pub fn of(&self, mode: Mode) -> &ModePrefs {
        match mode {
            Mode::Boating => &self.boating,
            Mode::Flying => &self.flying,
            Mode::Driving => &self.driving,
        }
    }

    pub fn of_mut(&mut self, mode: Mode) -> &mut ModePrefs {
        match mode {
            Mode::Boating => &mut self.boating,
            Mode::Flying => &mut self.flying,
            Mode::Driving => &mut self.driving,
        }
    }

    pub fn shows(&self, mode: Mode, widget: Widget) -> bool {
        mode.widgets().contains(&widget) && !self.of(mode).hidden.contains(&widget)
    }

    pub fn flip(&mut self, mode: Mode, widget: Widget) {
        let hidden = &mut self.of_mut(mode).hidden;
        if !hidden.remove(&widget) {
            hidden.insert(widget);
        }
    }

    /// The menu's entry of a mode: that mode, or none when it was shown.
    pub fn toggle(&mut self, mode: Mode) {
        self.mode = (self.mode != Some(mode)).then_some(mode);
    }
}

/// What an instrument or the menu asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Toggle(Mode),
    Widget(Mode, Widget),
    Speed(Mode, SpeedUnit),
    Feet,
    AboardOnly,
    /// Moving straight and level: this is forward, this is level.
    Calibrate,
    /// The finish line here, and a lap started.
    LapLine,
    LapClear,
    TopSpeedClear,
    /// The weather tile shown or hidden.
    Weather,
    /// The weather tile's temperatures in °F or °C (the Forecast card's).
    Fahrenheit,
    /// The Aurora Weather window, from the weather tile.
    OpenWeather,
}

/// The bearing of a horizontal direction, 0..360.
pub fn bearing(v: Vec2) -> f32 {
    v.x.atan2(v.y).to_degrees().rem_euclid(360.0)
}

/// `a - b` the short way round, -180..180 (positive: `a` to the right).
pub fn turn(a: f32, b: f32) -> f32 {
    (a - b + 180.0).rem_euclid(360.0) - 180.0
}

fn yaw(rotation: Quat) -> f32 {
    let f = rotation * Vec3::X;
    f.y.atan2(f.x)
}

/// Slower than this (m/s) there is no course.
pub const UNDERWAY: f32 = 1.0;
/// Our velocity settles in about this long (s) on what the vehicle
/// reports…
const SETTLE: f32 = 0.35;
/// …and on where it is drawn, slower: each report's small correction of
/// the drawn place (world/motion.rs) is a jump of a frame's velocity, and
/// with `SETTLE` the speed went up and down several times a second.
const SETTLE_DRAWN: f32 = 0.8;
/// Faster than this between two frames is a teleport (m/s): the simulator
/// holds objects under it.
const JUMP: f64 = 400.0;

/// Our velocity: the one the vehicle reports when it reports one (the
/// simulator's physics, steady between its updates), else the one of
/// where we are drawn: a seat moved by its script without keyframed
/// motion reports none of its own.
#[derive(Debug, Default)]
pub struct Motion {
    last: Option<(Instant, DVec3)>,
    pub velocity: Vec3,
}

impl Motion {
    /// `at` in global coordinates, so a region crossing changes nothing;
    /// `reported`, the vehicle's velocity when it reports one. Returns
    /// where we were a frame ago, unless we were elsewhere.
    pub fn advance(&mut self, now: Instant, at: DVec3, reported: Option<Vec3>) -> Option<DVec3> {
        let Some((then, from)) = self.last else {
            self.last = Some((now, at));
            return None;
        };
        let dt = now.saturating_duration_since(then).as_secs_f64();
        if dt <= 1e-4 {
            return None;
        }
        self.last = Some((now, at));
        let v = (at - from) / dt;
        if !v.is_finite() || v.length() > JUMP || dt > 2.0 {
            self.velocity = Vec3::ZERO;
            return None;
        }
        let (target, settle) = match reported.filter(|r| r.is_finite()) {
            Some(r) => (r, SETTLE),
            None => (v.as_vec3(), SETTLE_DRAWN),
        };
        let share = 1.0 - (-(dt as f32) / settle).exp();
        self.velocity = self.velocity.lerp(target, share);
        Some(from)
    }
}

/// How far past the half way to the next figure a speed must go before
/// the figure changes, in its last digit.
const HOLD: f32 = 0.25;
/// The figure changes at most this often (s), like a car's digital
/// speedometer: the eye reads it, it does not flicker.
const REFRESH: f64 = 0.25;

/// A speed's figure that does not flicker between two values: a speed
/// that hovers at 23.5 shows 23 or 24, not one then the other.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Steady {
    /// The unit, the figure, and when it changed (s).
    shown: Option<(SpeedUnit, f32, f64)>,
}

impl Steady {
    /// The figure of `speed` (m/s) in `unit` at `now` (s), rounded to its
    /// last digit: tenths under 10 (`figure_decimals`).
    pub fn figure(&mut self, unit: SpeedUnit, speed: f32, now: f64) -> f32 {
        let v = unit.convert(speed);
        let v = if v.is_finite() { v.max(0.0) } else { 0.0 };
        // in the finer digit of the two: under a 10 shown, tenths
        let kept = self.shown.filter(|&(u, shown, since)| {
            u == unit && ((v - shown).abs() < (0.5 + HOLD) * last_digit(shown.min(v)) || now - since < REFRESH)
        });
        let (shown, since) = kept.map_or((rounded(v), now), |(_, shown, since)| (shown, since));
        self.shown = Some((unit, shown, since));
        shown
    }
}

/// What one of its last digit is worth, in a speed's figure.
fn last_digit(figure: f32) -> f32 {
    if figure_decimals(figure) == 1 { 0.1 } else { 1.0 }
}

/// A figure's decimals: tenths under 10.
pub fn figure_decimals(figure: f32) -> usize {
    usize::from(figure < 9.95)
}

/// `v` to its figure's last digit.
fn rounded(v: f32) -> f32 {
    if figure_decimals(v) == 1 {
        (v * 10.0).round() / 10.0
    } else {
        v.round()
    }
}

/// Seated on a vehicle: an object that is physical or that moved under us,
/// until we leave it (one at rest, or parked between two keyframed moves,
/// is still the vehicle).
#[derive(Debug, Default)]
pub struct Aboard {
    seat: Option<uuid::Uuid>,
    vehicle: bool,
}

impl Aboard {
    /// Returns whether the seat changed.
    pub fn update(&mut self, seat: Option<uuid::Uuid>, physical: bool, speed: f32) -> bool {
        let changed = self.seat != seat;
        if changed {
            self.seat = seat;
            self.vehicle = false;
        }
        self.vehicle |= seat.is_some() && (physical || speed > 2.0 * UNDERWAY);
        changed
    }

    pub fn vehicle(&self) -> bool {
        self.vehicle
    }
}

/// Our body's frame to the vehicle's: the viewer is not told which way a
/// vehicle points. Uncalibrated, it is the way its driver faces.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Calibration(Quat);

impl Default for Calibration {
    fn default() -> Self {
        Calibration(Quat::IDENTITY)
    }
}

impl Calibration {
    /// Straight and level now: along our course when there is one, else the
    /// way our body faces.
    pub fn new(body: Quat, velocity: Vec3) -> Calibration {
        let v = velocity.truncate();
        let yaw = if v.length() > UNDERWAY { v.y.atan2(v.x) } else { yaw(body) };
        Calibration((body.inverse() * Quat::from_rotation_z(yaw)).normalize())
    }

    pub fn attitude(self, body: Quat) -> Attitude {
        let r = body * self.0;
        let (f, left, up) = (r * Vec3::X, r * Vec3::Y, r * Vec3::Z);
        Attitude {
            heading: bearing(f.truncate()),
            pitch: f.z.clamp(-1.0, 1.0).asin().to_degrees(),
            roll: left.z.atan2(up.z).to_degrees(),
        }
    }
}

/// Degrees: nose up, right side down positive.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Attitude {
    pub heading: f32,
    pub pitch: f32,
    pub roll: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Wind {
    pub from: f32,
    pub speed: f32,
}

impl Wind {
    pub fn of(blowing: Vec3) -> Wind {
        Wind {
            from: bearing(-blowing.truncate()),
            speed: blowing.truncate().length(),
        }
    }

    /// The wind felt on board.
    pub fn apparent(blowing: Vec3, velocity: Vec3) -> Wind {
        Wind::of(blowing - velocity)
    }
}

/// The border ahead on our course.
#[derive(Debug, Clone, PartialEq)]
pub struct Crossing {
    pub distance: f32,
    pub seconds: f32,
    /// Empty while the region is not known.
    pub name: String,
    /// There is no region there.
    pub edge: bool,
}

/// How far (m) the border of a region of `size` is from `at`, along `v`,
/// and the seconds to it.
pub fn border(at: Vec2, v: Vec2, size: Vec2) -> Option<(f32, f32)> {
    let speed = v.length();
    if !speed.is_finite() || speed <= UNDERWAY || !at.is_finite() {
        return None;
    }
    let axis = |p: f32, v: f32, size: f32| {
        if v > 0.0 {
            (size - p) / v
        } else if v < 0.0 {
            -p / v
        } else {
            f32::INFINITY
        }
    };
    let t = axis(at.x, v.x, size.x).min(axis(at.y, v.y, size.y)).max(0.0);
    t.is_finite().then_some((t * speed, t))
}

/// Seconds ahead looked at for the land.
pub const LOOK_AHEAD: u32 = 10;

/// The first second, within `LOOK_AHEAD`, our path meets the land.
pub fn terrain_ahead(at: Vec3, v: Vec3, ground: impl Fn(Vec3) -> Option<f32>) -> Option<u32> {
    if v.length() < 5.0 {
        return None;
    }
    (1..=LOOK_AHEAD).find(|t| {
        let p = at + v * *t as f32;
        ground(p).is_some_and(|g| g > p.z)
    })
}

/// The water's depth here, then every half second along our course for
/// `LOOK_AHEAD`, as far as the land is known; here only when we are not
/// under way. Negative over dry land.
pub fn bottom_ahead(at: Vec3, v: Vec3, water: f32, ground: impl Fn(Vec3) -> Option<f32>) -> Vec<f32> {
    let count = if v.truncate().length() < UNDERWAY { 0 } else { 2 * LOOK_AHEAD };
    (0..=count)
        .map_while(|i| ground(at + v * (i as f32 * 0.5)))
        .map(|g| water - g)
        .collect()
}

#[derive(Debug, Clone, PartialEq)]
pub struct Waypoint {
    pub label: String,
    pub bearing: f32,
    pub distance: f32,
    /// At the speed we close in on it.
    pub seconds: Option<f32>,
}

impl Waypoint {
    /// `to`: the waypoint from us.
    pub fn new(label: String, to: Vec2, v: Vec2) -> Waypoint {
        let distance = to.length();
        let closing = v.dot(to.normalize_or_zero());
        Waypoint {
            label,
            bearing: bearing(to),
            distance,
            seconds: (closing > UNDERWAY).then(|| distance / closing),
        }
    }
}

/// A vehicle with someone aboard.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Contact {
    /// From us.
    pub at: Vec3,
    pub velocity: Vec3,
    pub risk: bool,
}

/// A collision is announced this long ahead (s)…
const RISK_SECONDS: f32 = 30.0;
/// …when the closest approach is under this (m).
const RISK_DISTANCE: f32 = 15.0;

/// Whether `at` (from us), both keeping their course, comes too close.
pub fn collision_risk(at: Vec3, velocity: Vec3, ours: Vec3) -> bool {
    let v = velocity - ours;
    let speed = v.length_squared();
    if speed < UNDERWAY * UNDERWAY {
        return false;
    }
    let t = -at.dot(v) / speed;
    (0.0..=RISK_SECONDS).contains(&t) && (at + v * t).length() < RISK_DISTANCE
}

/// The finish line's half width (m).
const LINE_REACH: f64 = 15.0;
/// No lap is shorter: turning about on the line is not one.
const SHORTEST_LAP: Duration = Duration::from_secs(5);

/// A lap timer over a line the driver sets. Kept for the session only.
#[derive(Debug, Default)]
pub struct Laps {
    /// Global position and direction of travel.
    line: Option<(DVec2, DVec2)>,
    started: Option<Instant>,
    pub count: u32,
    pub last: Option<Duration>,
    pub best: Option<Duration>,
}

impl Laps {
    pub fn set(&mut self, now: Instant, at: DVec3, heading: f32) {
        let a = f64::from(heading).to_radians();
        *self = Laps {
            line: Some((at.truncate(), DVec2::new(a.sin(), a.cos()))),
            started: Some(now),
            ..Laps::default()
        };
    }

    pub fn clear(&mut self) {
        *self = Laps::default();
    }

    pub fn is_set(&self) -> bool {
        self.line.is_some()
    }

    pub fn current(&self, now: Instant) -> Option<Duration> {
        self.started.map(|s| now.saturating_duration_since(s))
    }

    /// We went from `from` to `to`: a lap ends across the line, in its
    /// direction.
    pub fn advance(&mut self, now: Instant, from: DVec3, to: DVec3) {
        let (Some((at, dir)), Some(lap)) = (self.line, self.current(now)) else {
            return;
        };
        let (a, b) = (from.truncate() - at, to.truncate() - at);
        if !(a.dot(dir) < 0.0 && b.dot(dir) >= 0.0) || b.perp_dot(dir).abs() > LINE_REACH || lap < SHORTEST_LAP {
            return;
        }
        self.count += 1;
        self.last = Some(lap);
        self.best = Some(self.best.map_or(lap, |best| best.min(lap)));
        self.started = Some(now);
    }
}

/// What the instruments show this frame.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Reading {
    pub velocity: Vec3,
    pub attitude: Attitude,
    /// The fastest since we boarded, over the ground (m/s).
    pub top_speed: f32,
    /// The region's wind, then the one felt on board.
    pub wind: Option<(Wind, Wind)>,
    /// Above the region's water.
    pub altitude: f32,
    /// Above the land.
    pub above_ground: Option<f32>,
    /// Seconds until our path meets the land.
    pub terrain: Option<u32>,
    /// The water's depth here and ahead (`bottom_ahead`).
    pub bottom: Vec<f32>,
    pub crossing: Option<Crossing>,
    pub waypoint: Option<Waypoint>,
    pub contacts: Vec<Contact>,
    /// The waves drawn here (none without enhanced water).
    pub sea: Option<SeaReading>,
    /// How much the wind will rise (+) or ease (-) within the hour, from
    /// the auto weather's forecast (0..1 of its gusts' scale); none
    /// without it.
    pub wind_trend: Option<f32>,
}

/// The waves Aurora draws (`aurora_render::water_sea::Sea`, the Sea page's
/// "Sea now"), on this viewer only: other viewers draw flat water.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct SeaReading {
    /// The swell, trough to crest (m), how often its crests come (s), and
    /// where it comes from (a bearing).
    pub swell: f32,
    pub period: f32,
    pub swell_from: f32,
    /// The wind chop's significant height (m).
    pub chop: f32,
}

impl SeaReading {
    /// The sea drawn now (the renderer's): its first train is the swell,
    /// its chop the spectrum's significant height, or the other trains'
    /// (as the Sea page's profile reads it, `ui/environment/sea.rs`).
    pub fn of(sea: &aurora_render::water_sea::Sea) -> SeaReading {
        let [dx, dy, k, a] = sea.trains[0];
        let chop = if sea.shore[3] > 0.0 {
            sea.shore[3]
        } else {
            2.0 * sea.trains[1..].iter().map(|t| t[3]).sum::<f32>()
        };
        // deep water: ω² = g·k
        let period = if k > 1e-4 { std::f32::consts::TAU / (9.81 * k).sqrt() } else { 0.0 };
        SeaReading {
            swell: (2.0 * a).max(0.0),
            period,
            swell_from: bearing(-Vec2::new(dx, dy)),
            chop: chop.max(0.0),
        }
    }

    /// The sea's height: the swell and the chop together (their energies
    /// add), as a sea state counts it.
    pub fn height(&self) -> f32 {
        self.swell.hypot(self.chop)
    }
}

/// The sea state of the World Meteorological Organization's code (the
/// Douglas sea scale), by the waves' height.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SeaState {
    Calm,
    Smooth,
    Slight,
    Moderate,
    Rough,
    VeryRough,
    High,
    VeryHigh,
    Phenomenal,
}

impl SeaState {
    /// The state of waves `height` m high (WMO code 3700's upper bounds).
    pub fn of(height: f32) -> SeaState {
        const UPPER: [(f32, SeaState); 8] = [
            (0.1, SeaState::Calm),
            (0.5, SeaState::Smooth),
            (1.25, SeaState::Slight),
            (2.5, SeaState::Moderate),
            (4.0, SeaState::Rough),
            (6.0, SeaState::VeryRough),
            (9.0, SeaState::High),
            (14.0, SeaState::VeryHigh),
        ];
        UPPER
            .iter()
            .find(|(top, _)| height < *top)
            .map_or(SeaState::Phenomenal, |(_, state)| *state)
    }
}

impl Reading {
    /// Over the ground (m/s).
    pub fn speed(&self) -> f32 {
        self.velocity.truncate().length()
    }

    /// Of the water here; negative over dry land.
    pub fn depth(&self) -> Option<f32> {
        self.bottom.first().copied()
    }

    /// The shallowest water on our course.
    pub fn depth_ahead(&self) -> Option<f32> {
        self.bottom.iter().skip(1).copied().reduce(f32::min)
    }

    pub fn course(&self) -> Option<f32> {
        (self.speed() > UNDERWAY).then(|| bearing(self.velocity.truncate()))
    }

    /// How far the course is to the right of the nose (degrees).
    pub fn drift(&self) -> Option<f32> {
        self.course()
            .filter(|_| self.speed() > 3.0 * UNDERWAY)
            .map(|course| turn(course, self.attitude.heading))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn near(a: f32, b: f32) -> bool {
        (a - b).abs() < 0.01
    }

    #[test]
    fn the_sea_state_follows_the_douglas_scale() {
        assert_eq!(SeaState::of(0.0), SeaState::Calm);
        assert_eq!(SeaState::of(0.3), SeaState::Smooth);
        assert_eq!(SeaState::of(1.0), SeaState::Slight);
        assert_eq!(SeaState::of(2.0), SeaState::Moderate);
        assert_eq!(SeaState::of(3.0), SeaState::Rough);
        assert_eq!(SeaState::of(5.0), SeaState::VeryRough);
        assert_eq!(SeaState::of(8.0), SeaState::High);
        assert_eq!(SeaState::of(12.0), SeaState::VeryHigh);
        assert_eq!(SeaState::of(20.0), SeaState::Phenomenal);
    }

    #[test]
    fn the_sea_reading_takes_the_swell_and_the_chop_of_the_drawn_sea() {
        let mut sea = aurora_render::water_sea::Sea::default();
        // a swell 2 m high, 100 m long, running toward the east (from the west)
        let k = std::f32::consts::TAU / 100.0;
        sea.trains = [[1.0, 0.0, k, 1.0], [0.0, 1.0, 0.5, 0.2], [0.0; 4], [0.0; 4]];
        sea.shore[3] = 0.0;
        let r = SeaReading::of(&sea);
        assert!(near(r.swell, 2.0) && near(r.swell_from, 270.0), "{r:?}");
        // 100 m waves come every 8 s in deep water
        assert!((r.period - 8.0).abs() < 0.05, "{}", r.period);
        // the trains' chop without a spectrum, the spectrum's with one
        assert!(near(r.chop, 0.4));
        sea.shore[3] = 1.5;
        assert!(near(SeaReading::of(&sea).chop, 1.5));
        assert!(near(
            SeaReading {
                swell: 3.0,
                chop: 4.0,
                ..r
            }
            .height(),
            5.0
        ));
    }

    #[test]
    fn bearings_go_clockwise_from_north() {
        assert!(near(bearing(Vec2::Y), 0.0));
        assert!(near(bearing(Vec2::X), 90.0));
        assert!(near(bearing(-Vec2::X), 270.0));
        assert!(near(turn(350.0, 10.0), -20.0));
        assert!(near(turn(10.0, 350.0), 20.0));
    }

    #[test]
    fn the_apparent_wind_comes_from_ahead_at_speed() {
        // blowing to the south: a north wind
        let north = Vec3::new(0.0, -5.0, 0.0);
        assert!(near(Wind::of(north).from, 0.0));
        // sailing north into it, it adds up; away from it, it drops
        assert!(near(Wind::apparent(north, Vec3::Y * 5.0).speed, 10.0));
        assert!(near(Wind::apparent(north, Vec3::Y * -5.0).speed, 0.0));
        // sailing east across it, it comes from ahead of the beam
        let beam = Wind::apparent(north, Vec3::X * 5.0);
        assert!(near(beam.from, 45.0));
    }

    #[test]
    fn attitude_reads_the_nose_and_the_right_side() {
        let level = Calibration::default().attitude(Quat::IDENTITY);
        assert!(near(level.heading, 90.0) && near(level.pitch, 0.0) && near(level.roll, 0.0));
        // nose up: about Y, negative
        let up = Calibration::default().attitude(Quat::from_rotation_y(-0.2));
        assert!(near(up.pitch, 0.2f32.to_degrees()));
        // about X, positive: the left side goes up, the right one down
        let right = Calibration::default().attitude(Quat::from_rotation_x(0.2));
        assert!(near(right.roll, 0.2f32.to_degrees()));
    }

    #[test]
    fn calibrating_takes_a_sideways_sailor_for_forward_and_level() {
        // sailing north, seated facing east and leaning back
        let body = Quat::from_rotation_y(-0.3);
        let c = Calibration::new(body, Vec3::Y * 4.0);
        let a = c.attitude(body);
        assert!(near(turn(a.heading, 0.0), 0.0) && near(a.pitch, 0.0) && near(a.roll, 0.0));
        // the boat then heels to starboard (about its own forward, +Y)
        let a = c.attitude(Quat::from_rotation_y(0.25) * body);
        assert!(near(a.roll, 0.25f32.to_degrees()) && near(a.pitch, 0.0));
        // at rest, only the level is taken
        let a = Calibration::new(body, Vec3::ZERO).attitude(body);
        assert!(near(a.heading, 90.0) && near(a.pitch, 0.0));
    }

    #[test]
    fn the_speed_survives_a_still_frame_and_a_teleport() {
        let t0 = Instant::now();
        let mut m = Motion::default();
        for i in 0..240 {
            let s = f64::from(i) / 60.0;
            m.advance(t0 + Duration::from_secs_f64(s), DVec3::new(256_000.0 + s * 8.0, 0.0, 20.0), None);
        }
        assert!(near(m.velocity.x, 8.0) || (m.velocity.x - 8.0).abs() < 0.1, "{}", m.velocity);
        assert!(m.advance(t0 + Duration::from_secs_f64(4.0), DVec3::ZERO, None).is_none());
        assert_eq!(m.velocity, Vec3::ZERO);
    }

    /// Drawn at 20 m/s with a report every tenth of a second, each come
    /// 15 ms early or late: it puts the vehicle 30 cm ahead or behind.
    fn corrected(s: f64) -> DVec3 {
        const LATE: [f64; 12] = [1.0, -1.0, -1.0, 1.0, -1.0, 1.0, 1.0, -1.0, 1.0, 1.0, -1.0, -1.0];
        let report = (s * 10.0) as usize;
        DVec3::new(256_000.0 + s * 20.0 + 0.3 * LATE[report % LATE.len()], 0.0, 20.0)
    }

    /// The lowest and highest speed of the last four seconds of ten.
    fn speeds(reported: Option<Vec3>) -> (f32, f32) {
        let t0 = Instant::now();
        let mut m = Motion::default();
        let (mut low, mut high) = (f32::MAX, f32::MIN);
        for i in 0..600 {
            let s = f64::from(i) / 60.0;
            m.advance(t0 + Duration::from_secs_f64(s), corrected(s), reported);
            if i >= 360 {
                (low, high) = (low.min(m.velocity.x), high.max(m.velocity.x));
            }
        }
        (low, high)
    }

    #[test]
    fn the_reported_velocity_leaves_the_corrections_out() {
        let (low, high) = speeds(Some(Vec3::X * 20.0));
        assert!(low > 19.99 && high < 20.01, "{low}..{high}");
    }

    #[test]
    fn the_drawn_velocity_hardly_moves_with_the_corrections() {
        // it swung by 2.3 m/s (4.5 knots) when it settled in 0.35 s
        let (low, high) = speeds(None);
        assert!(high - low < 1.0 && low > 19.4 && high < 20.6, "{low}..{high}");
    }

    #[test]
    fn a_figure_does_not_flicker_between_two_values() {
        let mut s = Steady::default();
        let ms = |kmh: f32| kmh / 3.6;
        assert_eq!(s.figure(SpeedUnit::Kmh, ms(23.4), 0.0), 23.0);
        // hovering about the half way, long after the refresh
        for (i, kmh) in [23.6, 23.5, 23.7, 23.55, 23.45].into_iter().enumerate() {
            assert_eq!(s.figure(SpeedUnit::Kmh, ms(kmh), 1.0 + i as f64), 23.0, "{kmh}");
        }
        assert_eq!(s.figure(SpeedUnit::Kmh, ms(23.8), 10.0), 24.0);
        assert_eq!(s.figure(SpeedUnit::Kmh, ms(23.3), 11.0), 24.0);
        assert_eq!(s.figure(SpeedUnit::Kmh, ms(23.2), 12.0), 23.0);
    }

    #[test]
    fn a_figure_changes_at_most_four_times_a_second() {
        let mut s = Steady::default();
        assert_eq!(s.figure(SpeedUnit::Ms, 20.0, 0.0), 20.0);
        assert_eq!(s.figure(SpeedUnit::Ms, 25.0, 0.1), 20.0);
        assert_eq!(s.figure(SpeedUnit::Ms, 30.0, 0.2), 20.0);
        assert_eq!(s.figure(SpeedUnit::Ms, 30.0, 0.25), 30.0);
        // the time of the change counts, not of the last frame
        assert_eq!(s.figure(SpeedUnit::Ms, 40.0, 0.3), 30.0);
        assert_eq!(s.figure(SpeedUnit::Ms, 40.0, 0.5), 40.0);
    }

    #[test]
    fn a_figure_has_tenths_under_ten() {
        let mut s = Steady::default();
        assert!((s.figure(SpeedUnit::Ms, 4.26, 0.0) - 4.3).abs() < 1e-4);
        assert_eq!(figure_decimals(4.3), 1);
        // about 10, the tenths hold it as well
        assert!((s.figure(SpeedUnit::Ms, 9.88, 1.0) - 9.9).abs() < 1e-4);
        assert!((s.figure(SpeedUnit::Ms, 9.97, 2.0) - 9.9).abs() < 1e-4);
        assert_eq!(s.figure(SpeedUnit::Ms, 10.2, 3.0), 10.0);
        assert_eq!(figure_decimals(10.0), 0);
        assert_eq!(s.figure(SpeedUnit::Ms, 9.97, 4.0), 10.0);
        assert!((s.figure(SpeedUnit::Ms, 9.2, 5.0) - 9.2).abs() < 1e-4);
        // never below zero, nor lost
        assert_eq!(s.figure(SpeedUnit::Ms, f32::NAN, 6.0), 0.0);
    }

    #[test]
    fn another_unit_shows_at_once() {
        let mut s = Steady::default();
        assert_eq!(s.figure(SpeedUnit::Kmh, 10.0, 0.0), 36.0);
        assert_eq!(s.figure(SpeedUnit::Mph, 10.0, 0.01), 22.0);
    }

    #[test]
    fn a_vehicle_stays_one_until_we_leave_it() {
        let (car, chair) = (uuid::Uuid::from_u128(1), uuid::Uuid::from_u128(2));
        let mut a = Aboard::default();
        assert!(a.update(Some(car), true, 0.0) && a.vehicle());
        assert!(!a.update(Some(car), false, 0.0) && a.vehicle());
        assert!(a.update(Some(chair), false, 0.0) && !a.vehicle());
        // a keyframed boat is known by its moving
        a.update(Some(chair), false, 4.0);
        assert!(a.vehicle());
        assert!(a.update(None, false, 9.0) && !a.vehicle());
    }

    #[test]
    fn the_border_ahead_is_the_first_met() {
        let size = Vec2::splat(256.0);
        let (d, t) = border(Vec2::new(200.0, 128.0), Vec2::new(7.0, 0.0), size).expect("east");
        assert!(near(d, 56.0) && near(t, 8.0));
        let (_, t) = border(Vec2::new(200.0, 10.0), Vec2::new(5.0, -5.0), size).expect("south first");
        assert!(near(t, 2.0));
        assert_eq!(border(Vec2::new(200.0, 10.0), Vec2::ZERO, size), None);
        assert_eq!(border(Vec2::splat(f32::NAN), Vec2::X * 5.0, size), None);
    }

    #[test]
    fn the_land_ahead_is_announced_on_our_path_only() {
        let hill = |p: Vec3| Some(if p.x > 100.0 { 60.0 } else { 10.0 });
        let at = Vec3::new(0.0, 0.0, 40.0);
        assert_eq!(terrain_ahead(at, Vec3::X * 25.0, hill), Some(5));
        assert_eq!(terrain_ahead(at, Vec3::new(25.0, 0.0, 10.0), hill), None);
        assert_eq!(terrain_ahead(at, Vec3::X * -25.0, hill), None);
        // land not received yet says nothing
        assert_eq!(terrain_ahead(at, Vec3::X * 25.0, |_| None), None);
        let reading = |v: Vec3| Reading {
            bottom: bottom_ahead(at, v, 20.0, hill),
            ..Default::default()
        };
        let ahead = reading(Vec3::X * 25.0);
        assert_eq!((ahead.depth(), ahead.depth_ahead()), (Some(10.0), Some(-40.0)));
        assert_eq!(ahead.bottom.len(), 21);
        let moored = reading(Vec3::ZERO);
        assert_eq!((moored.depth(), moored.depth_ahead()), (Some(10.0), None));
    }

    #[test]
    fn only_crossing_courses_are_a_risk() {
        let ours = Vec3::Y * 5.0;
        // head on
        assert!(collision_risk(Vec3::Y * 100.0, Vec3::Y * -5.0, ours));
        // the same course beside us, and one going away
        assert!(!collision_risk(Vec3::X * 10.0, ours, ours));
        assert!(!collision_risk(Vec3::Y * 100.0, Vec3::Y * 15.0, ours));
        // passing 40 m abeam, or 100 m above
        assert!(!collision_risk(Vec3::new(40.0, 100.0, 0.0), Vec3::Y * -5.0, ours));
        assert!(!collision_risk(Vec3::new(0.0, 100.0, 100.0), Vec3::Y * -5.0, ours));
    }

    #[test]
    fn a_lap_ends_across_the_line_in_its_direction() {
        let t0 = Instant::now();
        let after = |s: u64| t0 + Duration::from_secs(s);
        let (before, past) = (DVec3::new(100.0, 99.0, 0.0), DVec3::new(100.0, 101.0, 0.0));
        let mut laps = Laps::default();
        laps.set(t0, DVec3::new(100.0, 100.0, 0.0), 0.0);
        // too soon, the wrong way, beside the line
        laps.advance(after(2), before, past);
        laps.advance(after(20), past, before);
        laps.advance(after(20), before + DVec3::X * 40.0, past + DVec3::X * 40.0);
        assert_eq!(laps.count, 0);
        laps.advance(after(30), before, past);
        laps.advance(after(55), before, past);
        laps.advance(after(95), before, past);
        assert_eq!(
            (laps.count, laps.last, laps.best),
            (3, Some(Duration::from_secs(40)), Some(Duration::from_secs(25)))
        );
        laps.clear();
        assert!(!laps.is_set() && laps.current(after(99)).is_none());
    }

    #[test]
    fn the_waypoint_has_a_time_only_while_we_close_in() {
        let w = Waypoint::new(String::new(), Vec2::X * 100.0, Vec2::X * 5.0);
        assert!(near(w.bearing, 90.0) && near(w.seconds.expect("closing"), 20.0));
        assert_eq!(Waypoint::new(String::new(), Vec2::X * 100.0, Vec2::X * -5.0).seconds, None);
    }

    #[test]
    fn preferences_round_trip_and_old_settings_show_nothing() {
        let blank: Prefs = serde_json::from_str("{}").expect("blank");
        assert_eq!(blank, Prefs::default());
        assert!(blank.mode.is_none() && blank.driving.speed == SpeedUnit::Kmh);
        let mut p = Prefs::default();
        p.toggle(Mode::Flying);
        p.flip(Mode::Flying, Widget::Radar);
        assert!(!p.shows(Mode::Flying, Widget::Radar) && p.shows(Mode::Boating, Widget::Radar));
        assert!(!p.shows(Mode::Flying, Widget::Lap), "not an instrument of the mode");
        let back: Prefs = serde_json::from_str(&serde_json::to_string(&p).expect("write")).expect("read");
        assert_eq!(back, p);
        p.toggle(Mode::Flying);
        assert_eq!(p.mode, None);
    }

    #[test]
    fn units_convert() {
        assert!(near(SpeedUnit::Knots.convert(10.0), 19.438));
        assert!(near(SpeedUnit::Kmh.convert(10.0), 36.0));
        assert!(near(SpeedUnit::Mph.convert(10.0), 22.369));
    }
}

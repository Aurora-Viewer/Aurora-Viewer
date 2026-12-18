//! "Let Aurora decide the weather for you": the Aurora Weather window's auto
//! mode. The model (`model.rs`) gives the weather of a place and a time
//! from the grid's clock and the place's climate (`climate.rs`, measured by
//! `measure.rs` from the region's ground, water, sky and particles); this
//! module eases it in, frame by frame, and lays it over the window's
//! settings for the parts the user lets it decide (what falls and the
//! thunder, the wind, the fog, the clouds).
//!
//! Drawn for this viewer only, from standard data: nothing is written to
//! the grid, nothing is sent, and nothing Aurora-only is read (AGENTS.md,
//! "No data of our own in shared places"). Any viewer that ran the same
//! function on the same data would draw the same weather; nothing depends
//! on that. Aurora's own: no reference viewer has a weather.

pub mod climate;
pub mod forecast;
pub mod measure;
pub mod model;

use super::{Precipitation, WeatherSettings};
use climate::Climate;
use model::{Limits, Phase, Place, SkyDay, SnowRule, Sun, Target};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// The Auto card's settings, kept with the weather's (presets never change
/// them: `presets.rs` `keep_own`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AutoSettings {
    /// "Let Aurora decide the weather for you". Off by default.
    pub on: bool,
    /// Aurora decides what falls, how hard, and the thunder.
    pub falling: bool,
    pub wind: bool,
    pub fog: bool,
    /// Aurora thickens and darkens the clouds (never clears the region's).
    pub clouds: bool,
    pub snow: SnowRule,
    pub thunder: bool,
    /// The heaviest rain or snow allowed (0.1..1).
    pub heaviest: f32,
    /// Drier (0) to wetter (1).
    pub wetness: f32,
    /// The forecast's temperatures in °F (and its wind in mph), else °C
    /// (and km/h).
    pub fahrenheit: bool,
    /// The card's switch was used this session: `AURORA_AUTO_WEATHER` no
    /// longer turns it on (`WeatherSettings::take_over`).
    #[serde(skip)]
    pub switched: bool,
    /// The main switch was off when the auto mode turned it on: turning
    /// the auto mode off turns it off again.
    pub main_was_off: bool,
}

impl Default for AutoSettings {
    fn default() -> Self {
        Self {
            on: false,
            falling: true,
            wind: true,
            fog: true,
            clouds: true,
            snow: SnowRule::Seasons,
            thunder: true,
            heaviest: 1.0,
            wetness: 0.5,
            fahrenheit: false,
            switched: false,
            main_was_off: false,
        }
    }
}

impl AutoSettings {
    pub fn limits(&self) -> Limits {
        Limits {
            snow: self.snow,
            thunder: self.thunder,
            heaviest: self.heaviest.clamp(0.1, 1.0),
            wetness: self.wetness.clamp(0.0, 1.0),
        }
    }
}

/// How long the climate takes to change after a region crossing (s, the
/// time constant: about 2 minutes to go half way).
const CLIMATE_TAU: f32 = 173.0;
/// How long after an arrival the place's climate is taken as measured (s):
/// its ground textures arrive in the first seconds.
const FRESH_S: f64 = 90.0;
/// How often the model is asked (s).
const EVAL_EVERY: f32 = 1.0;
/// How often the look ahead for the window's words is computed (s).
const TREND_EVERY: f32 = 10.0;
/// How many heights of the sun the day table holds (`set_sun_table`).
pub const SUN_TABLE: usize = 48;
/// How often the forecast is made again (s).
const FORECAST_EVERY: f32 = 30.0;
/// How far ahead the window's words look (s).
const TREND_AHEAD: f64 = 900.0;

/// What the app gives each frame.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Inputs {
    /// The grid's time (Unix seconds, corrected to the server's clock).
    pub unix: f64,
    /// The sky day in effect where the avatar stands.
    pub day: SkyDay,
    /// The drawn sun's height (-1..1).
    pub sun_height: f32,
    /// Where the avatar is, and its region; None before the first region.
    pub place: Option<(u64, Place)>,
    /// The region's sky: its cloud cover and haze (0..1).
    pub sky_cover: f32,
    pub sky_haze: f32,
    /// A teleport just ended: the new place's weather is taken at once
    /// (behind the teleport screen).
    pub arrived: bool,
    /// The Forecast card is on screen (the Weather window open): the
    /// forecast is made only then.
    pub forecast_wanted: bool,
}

/// The weather drawn now, eased toward the model's.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Shown {
    pub intensity: f32,
    pub snow: bool,
    pub thunder: Option<f32>,
    pub cover: f32,
    pub darkening: f32,
    pub wind: (f32, f32),
    pub fog_density: f32,
    pub fog_height: f32,
}

/// The auto weather's state from frame to frame (`App::auto_weather`).
#[derive(Debug, Default)]
pub struct AutoWeather {
    /// Each region's measured climate (`measure.rs`), by handle, and the
    /// regions whose ground was measured (not only their particles).
    climates: HashMap<u64, Climate>,
    grounds: std::collections::HashSet<u64>,
    /// The region's ground was measured at the last update.
    ground_seen: bool,
    region: Option<u64>,
    /// The climate drawn: the region's, eased in after a crossing.
    climate: Climate,
    target: Option<Target>,
    shown: Shown,
    since_eval: f32,
    since_trend: f32,
    /// How much heavier the rain will be in a quarter of an hour.
    trend: f32,
    /// The sun's last height and when, for whether it is rising (without
    /// a day table).
    sun_seen: Option<(f32, f64)>,
    sun_rising: bool,
    /// The sky day's sun heights, evenly spaced from its start
    /// (`set_sun_table`): the sun at any time, so that the model's clock
    /// and its forecast take the sky's own sun.
    sun_table: Vec<f32>,
    /// The forecast for the window, and how long since it was made; the
    /// next one while a worker makes it.
    forecast: Option<forecast::Forecast>,
    since_forecast: f32,
    forecast_job: Option<std::sync::mpsc::Receiver<forecast::Forecast>>,
    /// Seconds before another try after a worker failed.
    forecast_backoff: f32,
    /// The next update takes the model's weather at once.
    snap: bool,
    /// Until when (grid time) the place's climate is taken as measured,
    /// not eased: just arrived, its ground still being measured.
    fresh_until: f64,
    /// A snowy place's snow was laid on this arrival (`fill`).
    filled: bool,
    /// The snow is to be laid at once: arrived at a snowy place.
    fill: bool,
}

/// `1 - e^(-dt / tau)`: how far a value eases toward its target in `dt`.
fn ease(dt: f32, tau: f32) -> f32 {
    1.0 - (-dt.max(0.0) / tau).exp()
}

impl AutoWeather {
    /// The sky day's sun heights, evenly spaced over the day from its start
    /// (empty: none known; the drawn sun is taken).
    pub fn set_sun_table(&mut self, table: Vec<f32>) {
        self.sun_table = table;
    }

    /// The forecast, while the auto mode runs (the Forecast card).
    pub fn forecast(&self) -> Option<&forecast::Forecast> {
        self.target.as_ref().and(self.forecast.as_ref())
    }

    /// A region's climate, measured (`measure.rs`; `ground`: its ground
    /// too, not only its particles); kept for the session.
    pub fn set_climate(&mut self, region: u64, climate: Climate, ground: bool) {
        self.climates.insert(region, climate);
        if ground {
            self.grounds.insert(region);
        }
    }

    /// Whether a region's ground was measured.
    pub fn ground_of(&self, region: u64) -> bool {
        self.grounds.contains(&region)
    }

    pub fn climate_of(&self, region: u64) -> Option<&Climate> {
        self.climates.get(&region)
    }

    /// The climate drawn now.
    pub fn climate(&self) -> &Climate {
        &self.climate
    }

    /// The model's weather, while the auto mode runs.
    pub fn target(&self) -> Option<&Target> {
        self.target.as_ref()
    }

    pub fn shown(&self) -> Option<&Shown> {
        self.target.as_ref().map(|_| &self.shown)
    }

    /// Whether the snow is to be laid at once (arrived at a snowy place;
    /// the Weather window's snow-fill): once per arrival.
    pub fn take_fill(&mut self) -> bool {
        std::mem::take(&mut self.fill)
    }

    /// Move on by `dt` seconds. `on`: the main switch and the auto mode are
    /// on; `manual`: the window's own weather in effect, which the auto
    /// weather starts from when it is turned on.
    /// The forecast, for the window while it is open: made on a worker (a
    /// thousand model evaluations or so, too many for the frame), every
    /// half a minute, at once after a snap, or once the clock went well past
    /// it (sped up for a demo).
    fn update_forecast(&mut self, place: Place, inputs: &Inputs, limits: &Limits, observed: Sun, starting: bool, dt: f32) {
        use std::sync::mpsc::TryRecvError;
        if !inputs.forecast_wanted {
            self.forecast = None;
            self.forecast_job = None;
            return;
        }
        if self.snap {
            // another place: the one being made is for the last (the shown
            // one stays until the next lands, so the card does not jump)
            self.forecast_job = None;
        }
        self.forecast_backoff = (self.forecast_backoff - dt).max(0.0);
        if let Some(job) = &self.forecast_job {
            match job.try_recv() {
                Ok(f) => {
                    self.forecast = Some(f);
                    self.forecast_job = None;
                }
                Err(TryRecvError::Empty) => return,
                Err(TryRecvError::Disconnected) => {
                    // the worker failed (a panic): not again every frame
                    log::warn!("auto weather: the forecast could not be made");
                    self.forecast_job = None;
                    self.forecast_backoff = FORECAST_EVERY;
                }
            }
        }
        if self.forecast_backoff > 0.0 {
            return;
        }
        self.since_forecast += dt;
        let stale = self
            .forecast
            .as_ref()
            .is_none_or(|f| (inputs.unix - f.made_at).abs() > forecast::GRAPH_STEP_S);
        if starting || self.snap || stale || self.since_forecast >= FORECAST_EVERY {
            self.since_forecast = 0.0;
            let (tx, rx) = std::sync::mpsc::channel();
            let (unix, day, climate, limits, table) = (inputs.unix, inputs.day, self.climate, *limits, self.sun_table.clone());
            rayon::spawn(move || {
                let sun_at = |t: f64| {
                    if table.is_empty() {
                        observed
                    } else {
                        forecast::sun_from_table(&table, &day, t)
                    }
                };
                // (the window may have closed meanwhile: nobody to tell)
                let _ = tx.send(forecast::forecast(&place, unix, &climate, &limits, sun_at));
            });
            self.forecast_job = Some(rx);
        }
    }

    pub fn update(&mut self, on: bool, settings: &AutoSettings, manual: &WeatherSettings, inputs: &Inputs, dt: f32) {
        let Some((handle, place)) = inputs.place.filter(|_| on) else {
            // off: the next start eases in from the window's weather
            self.target = None;
            self.forecast = None;
            self.forecast_job = None;
            self.region = inputs.place.map(|(h, _)| h);
            return;
        };
        // the place's climate: at once on arrival, eased after a crossing
        let mut measured = self.climates.get(&handle).copied().unwrap_or_default();
        measured.sky_cover = inputs.sky_cover;
        measured.sky_haze = inputs.sky_haze;
        if inputs.arrived || self.region.is_none() || self.target.is_none() {
            // the place's ground is measured once its textures came: its
            // climate is taken as it is for a while after the arrival
            self.fresh_until = inputs.unix + FRESH_S;
            self.filled = false;
            self.ground_seen = false;
            // a teleport, or the login with the auto mode on: the place's
            // weather as it is (turned on later, it eases in)
            self.snap |= inputs.arrived || self.region.is_none();
        }
        // a crossing in that while (walked on at once): the new place eases
        // in like after any crossing, not taken at once when measured
        if !inputs.arrived && self.region.is_some_and(|r| r != handle) {
            self.fresh_until = self.fresh_until.min(inputs.unix);
        }
        // its ground measured for the first time just after the arrival
        // (its land and textures came behind the teleport screen): its
        // weather at once, as on the arrival
        let ground = self.grounds.contains(&handle);
        if ground && !self.ground_seen && inputs.unix < self.fresh_until {
            self.snap = true;
        }
        self.ground_seen = ground;
        if inputs.unix < self.fresh_until {
            self.climate = measured;
            if !self.filled && ground && self.climate.snowy >= 0.5 && settings.falling && settings.snow != SnowRule::Never {
                self.filled = true;
                self.fill = true;
            }
        } else {
            self.climate = self.climate.toward(&measured, ease(dt, CLIMATE_TAU));
        }
        self.region = Some(handle);
        // the sun rising or setting, from its height half a minute apart
        match self.sun_seen {
            Some((h, at)) if (inputs.unix - at).abs() >= 30.0 => {
                if (inputs.sun_height - h).abs() > 1e-4 {
                    self.sun_rising = inputs.sun_height > h;
                }
                self.sun_seen = Some((inputs.sun_height, inputs.unix));
            }
            None => self.sun_seen = Some((inputs.sun_height, inputs.unix)),
            _ => {}
        }
        let observed = Sun {
            height: inputs.sun_height,
            rising: self.sun_rising,
        };
        let table = &self.sun_table;
        let sun_at = |t: f64| {
            if table.is_empty() {
                observed
            } else {
                forecast::sun_from_table(table, &inputs.day, t)
            }
        };
        let sun = sun_at(inputs.unix);
        let limits = settings.limits();
        let starting = self.target.is_none();
        self.since_eval += dt;
        self.since_trend += dt;
        if starting || self.snap || self.since_eval >= EVAL_EVERY {
            self.since_eval = 0.0;
            let was_snow = self.target.map_or(manual.snowing(), |t| t.snow);
            let target = model::weather_at(&place, inputs.unix, &self.climate, sun, &limits, was_snow);
            if starting || self.since_trend >= TREND_EVERY {
                self.since_trend = 0.0;
                let ahead = model::weather_at(
                    &place,
                    inputs.unix + TREND_AHEAD,
                    &self.climate,
                    sun_at(inputs.unix + TREND_AHEAD),
                    &limits,
                    target.snow,
                );
                self.trend = ahead.intensity - target.intensity;
            }
            self.target = Some(target);
        }
        self.update_forecast(place, inputs, &limits, observed, starting, dt);
        let Some(target) = self.target else { return };
        if self.snap {
            self.snap = false;
            self.shown = Shown {
                intensity: target.intensity,
                snow: target.snow,
                thunder: target.thunder,
                cover: target.cover,
                darkening: target.darkening,
                wind: target.wind,
                fog_density: target.fog.map_or(0.0, |f| f.density),
                fog_height: target.fog.map_or(manual.fog_height, |f| f.height),
            };
            return;
        }
        if starting {
            // from what the window drew
            self.shown = Shown {
                intensity: if manual.precipitation_on { manual.amount } else { 0.0 },
                snow: manual.snowing(),
                thunder: None,
                cover: inputs.sky_cover,
                darkening: 0.0,
                wind: manual.wind_range(),
                fog_density: if manual.fog_on { manual.fog_density } else { 0.0 },
                fog_height: manual.fog_height,
            };
        }
        let s = &mut self.shown;
        // rain turning to snow (or back) eases off first, then the other
        // starts: the renderer draws one kind at a time
        let fall_to = if s.snow == target.snow { target.intensity } else { 0.0 };
        if s.snow != target.snow && s.intensity < 0.02 {
            s.snow = target.snow;
        }
        s.intensity += (fall_to - s.intensity) * ease(dt, 20.0);
        s.thunder = target.thunder.filter(|_| s.intensity >= crate::scene::thunder::MIN_RAIN);
        s.cover += (target.cover - s.cover) * ease(dt, 90.0);
        s.darkening += (target.darkening - s.darkening) * ease(dt, 60.0);
        s.wind.0 += (target.wind.0 - s.wind.0) * ease(dt, 20.0);
        s.wind.1 += (target.wind.1 - s.wind.1) * ease(dt, 20.0);
        let (fog_density, fog_height) = target.fog.map_or((0.0, s.fog_height), |f| (f.density, f.height));
        s.fog_density += (fog_density - s.fog_density) * ease(dt, 60.0);
        s.fog_height += (fog_height - s.fog_height) * ease(dt, 60.0);
    }

    /// Lay the auto weather over `w` (the window's weather in effect) for
    /// the parts the user lets it decide. Nothing with the main switch or
    /// the auto mode off.
    pub fn apply(&self, w: &mut WeatherSettings) {
        if !(w.enabled && w.auto.on) {
            return;
        }
        let Some(s) = self.shown() else { return };
        let a = &w.auto;
        if a.falling {
            let falling = s.intensity > 0.01;
            w.precipitation_on = falling;
            w.precipitation = if s.snow { Precipitation::Snow } else { Precipitation::Rain };
            w.amount = if falling { s.intensity.clamp(0.0, 1.0) } else { 0.0 };
            w.thunder = falling && s.thunder.is_some();
            if let Some(f) = s.thunder {
                w.thunder_frequency = f;
            }
        }
        if a.wind {
            w.wind_on = true;
            w.wind_min = s.wind.0.clamp(0.0, 1.0);
            w.wind_max = s.wind.1.clamp(0.0, 1.0).max(w.wind_min);
            w.wind_follow_region = true;
        }
        if a.fog {
            w.fog_on = s.fog_density > 0.01;
            w.fog_density = s.fog_density.clamp(0.0, 1.0);
            w.fog_height = s.fog_height.clamp(*super::fog::FOG_HEIGHT.start(), *super::fog::FOG_HEIGHT.end());
        }
    }

    /// The clouds of the frame's sky, thickened and darkened (`w`: the
    /// weather in effect). The region's own cover is the least: the auto
    /// weather adds cloud, never clears it.
    pub fn sky(&self, w: &WeatherSettings, sky: &mut aurora_render::SkyParams) {
        if !(w.enabled && w.auto.on && w.auto.clouds) {
            return;
        }
        let Some(s) = self.shown() else { return };
        let shadow = shadow_for_cover(s.cover);
        // (in steps, so that the clouds' weather map is not drawn again
        // every frame of a slow change)
        let shadow = (shadow * 256.0).round() / 256.0;
        sky.cloud_shadow = sky.cloud_shadow.max(shadow);
        let d = self.darkness(w);
        if d <= 0.001 {
            return;
        }
        // (the sun's own light is the frame's, `App::auto_sky`)
        sky.cloud_color = grey(sky.cloud_color, 0.5 * d) * (1.0 - 0.55 * d);
        sky.ambient = grey(sky.ambient, 0.3 * d) * (1.0 - 0.3 * d);
        sky.blue_horizon = grey(sky.blue_horizon, 0.45 * d);
        sky.blue_density = grey(sky.blue_density, 0.45 * d);
        sky.haze_density += 0.6 * d;
    }
}

impl AutoWeather {
    /// How much darker the auto weather makes the frame (0..1): none with
    /// its clouds not let decide; a snowy sky stays brighter than a rainy
    /// one.
    pub fn darkness(&self, w: &WeatherSettings) -> f32 {
        if !(w.enabled && w.auto.on && w.auto.clouds) {
            return 0.0;
        }
        self.shown().map_or(0.0, |s| s.darkening * if s.snow { 0.6 } else { 1.0 })
    }
}

/// `c` greyed by `k` (0..1) toward its own luminance: a rainy day's
/// colours.
pub fn grey(c: glam::Vec3, k: f32) -> glam::Vec3 {
    c.lerp(glam::Vec3::splat(c.dot(glam::Vec3::new(0.2126, 0.7152, 0.0722))), k)
}

/// The region sky's `cloud_shadow` whose clouds cover `cover` of the sky:
/// the inverse of the volumetric clouds' `coverage`
/// (aurora-render clouds.rs, a smoothstep over 0.1..0.66).
pub fn shadow_for_cover(cover: f32) -> f32 {
    let c = cover.clamp(0.0, 1.0);
    // inverse smoothstep
    let t = 0.5 - ((1.0 - 2.0 * c).asin() / 3.0).sin();
    0.1 + 0.56 * t
}

/// The sky's cover as the auto weather reads it (0..1), from its
/// `cloud_shadow` (the clouds' `coverage`).
pub fn cover_of_shadow(cloud_shadow: f32) -> f32 {
    let t = ((cloud_shadow - 0.1) / 0.56).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// A word for the window: where the weather is going.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outlook {
    Steady,
    Building,
    Heavier,
    Easing,
    Clearing,
}

impl AutoWeather {
    /// Where the weather is going, for the window.
    pub fn outlook(&self) -> Outlook {
        let Some(t) = self.target else { return Outlook::Steady };
        match t.phase {
            Phase::Building => Outlook::Building,
            Phase::Clearing => Outlook::Clearing,
            Phase::Easing => Outlook::Easing,
            Phase::Falling if self.trend > 0.08 => Outlook::Heavier,
            Phase::Falling if self.trend < -0.08 => Outlook::Easing,
            _ => Outlook::Steady,
        }
    }
}

/// `AURORA_AUTO_WEATHER=1`: the auto mode on (with the main switch) until
/// the Weather window is used (demo captures).
pub fn env_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("AURORA_AUTO_WEATHER").is_ok_and(|v| v.trim() == "1"))
}

/// `AURORA_AUTO_WEATHER_AT=<unix seconds>[:<speed>]`: the auto weather's
/// clock starts at that time and runs `speed` times as fast (demo
/// captures of a day's weather in minutes). None: the grid's time.
pub fn env_clock() -> Option<(f64, f64)> {
    static AT: std::sync::OnceLock<Option<(f64, f64)>> = std::sync::OnceLock::new();
    *AT.get_or_init(|| {
        let v = std::env::var("AURORA_AUTO_WEATHER_AT").ok()?;
        let (at, speed) = v.split_once(':').unwrap_or((v.as_str(), "1"));
        match (at.trim().parse::<f64>(), speed.trim().parse::<f64>()) {
            (Ok(at), Ok(speed)) if at.is_finite() && speed.is_finite() && speed > 0.0 => Some((at, speed)),
            _ => {
                log::warn!("AURORA_AUTO_WEATHER_AT={v}: expected <unix seconds>[:<speed>]");
                None
            }
        }
    })
}

/// `AURORA_AUTO_CLIMATE=<plain|snowy|coast|island|desert|high>`: that
/// climate for every region (demo captures; the demo's ground is neither).
pub fn env_climate() -> Option<Climate> {
    static C: std::sync::OnceLock<Option<Climate>> = std::sync::OnceLock::new();
    *C.get_or_init(|| {
        let v = std::env::var("AURORA_AUTO_CLIMATE").ok()?;
        let c = match v.trim() {
            "plain" => Climate::default(),
            "snowy" => Climate {
                snowy: 1.0,
                ..Default::default()
            },
            "coast" => Climate {
                coast: 1.0,
                ..Default::default()
            },
            "island" => Climate {
                coast: 1.0,
                island: 1.0,
                ..Default::default()
            },
            "desert" => Climate {
                desert: 1.0,
                ..Default::default()
            },
            "high" => Climate {
                altitude_m: 150.0,
                ..Default::default()
            },
            other => {
                log::warn!("AURORA_AUTO_CLIMATE={other}: expected plain, snowy, coast, island, desert or high");
                return None;
            }
        };
        Some(c)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const T0: f64 = 1_796_774_400.0;

    fn inputs(unix: f64, handle: u64, x_km: f64) -> Inputs {
        Inputs {
            unix,
            day: SkyDay {
                length_s: 14_400.0,
                offset_s: 57_600.0,
            },
            sun_height: 0.5,
            place: Some((
                handle,
                Place {
                    grid_km: [x_km, 250.0],
                    ground_m: 5.0,
                },
            )),
            sky_cover: 0.2,
            sky_haze: 0.2,
            arrived: false,
            forecast_wanted: false,
        }
    }

    #[test]
    fn the_weather_pattern_ignores_the_place_s_day_cycle() {
        // the same place and time under a 4-hour, a 1-hour and a 24-hour
        // day cycle (the same sun drawn): the same weather
        let w = on();
        let targets: Vec<_> = [(14_400.0, 57_600.0), (3_600.0, 0.0), (86_400.0, 12_345.0)]
            .into_iter()
            .map(|(length_s, offset_s)| {
                let mut a = AutoWeather::default();
                let mut i = inputs(T0 + 7_000.0, 1, 10.0);
                i.day = SkyDay { length_s, offset_s };
                a.update(true, &w.auto, &w, &i, 0.016);
                *a.target().expect("a weather")
            })
            .collect();
        assert!(targets.windows(2).all(|t| t[0] == t[1]), "{targets:?}");
    }

    fn on() -> WeatherSettings {
        let mut w = WeatherSettings {
            enabled: true,
            ..Default::default()
        };
        w.auto.on = true;
        w
    }

    #[test]
    fn off_it_changes_nothing() {
        let mut a = AutoWeather::default();
        let w = WeatherSettings::default();
        a.update(false, &w.auto, &w, &inputs(T0, 1, 10.0), 0.016);
        let mut drawn = w.clone();
        a.apply(&mut drawn);
        assert_eq!(drawn, w);
        assert!(a.target().is_none());
    }

    #[test]
    fn it_decides_only_what_it_is_let_decide() {
        let mut a = AutoWeather::default();
        let mut w = on();
        w.auto.wind = false;
        w.wind_on = false;
        w.fog_on = true;
        w.fog_density = 0.77;
        w.auto.fog = false;
        a.update(true, &w.auto, &w, &inputs(T0, 1, 10.0), 0.016);
        let mut drawn = w.clone();
        a.apply(&mut drawn);
        assert!(!drawn.wind_on && drawn.fog_density == 0.77);
        assert!(drawn.wind_follow_region == w.wind_follow_region);
        // the main switch off: nothing
        let mut off = w.clone();
        off.enabled = false;
        let mut drawn = off.clone();
        a.apply(&mut drawn);
        assert_eq!(drawn, off);
    }

    #[test]
    fn a_crossing_eases_the_climate_and_a_teleport_takes_it_at_once() {
        let mut a = AutoWeather::default();
        let w = on();
        a.set_climate(
            2,
            Climate {
                snowy: 1.0,
                ..Default::default()
            },
            true,
        );
        a.update(true, &w.auto, &w, &inputs(T0, 1, 10.0), 0.016);
        assert_eq!(a.climate().snowy, 0.0);
        // a crossing well after the arrival: a minute later, still on its way
        let mut t = T0 + 2.0 * FRESH_S;
        a.update(true, &w.auto, &w, &inputs(t, 1, 10.0), 1.0);
        for _ in 0..60 {
            t += 1.0;
            a.update(true, &w.auto, &w, &inputs(t, 2, 10.3), 1.0);
        }
        let snowy = a.climate().snowy;
        assert!(snowy > 0.2 && snowy < 0.4, "{snowy}");
        assert!(!a.take_fill());
        // back and teleported: at once
        let mut back = inputs(t + 1.0, 1, 10.0);
        back.arrived = true;
        a.update(true, &w.auto, &w, &back, 1.0);
        assert_eq!(a.climate().snowy, 0.0);
        // teleported to the snowy place: its snow laid at once
        let mut there = inputs(t + 2.0, 2, 10.3);
        there.arrived = true;
        a.update(true, &w.auto, &w, &there, 1.0);
        assert_eq!(a.climate().snowy, 1.0);
        assert!(a.take_fill() && !a.take_fill());
    }

    #[test]
    fn rain_turning_to_snow_eases_off_first() {
        let mut a = AutoWeather::default();
        let w = on();
        a.update(true, &w.auto, &w, &inputs(T0, 1, 10.0), 0.016);
        a.shown.intensity = 0.6;
        a.shown.snow = false;
        let mut target = a.target.expect("a target");
        target.snow = true;
        target.intensity = 0.6;
        a.target = Some(target);
        a.since_eval = -1e9;
        let mut i = inputs(T0, 1, 10.0);
        let mut last = a.shown.intensity;
        let mut dipped = false;
        for _ in 0..600 {
            i.unix += 0.5;
            a.update(true, &w.auto, &w, &i, 0.5);
            if a.shown.intensity < 0.05 {
                dipped = true;
            }
            if !dipped {
                assert!(!a.shown.snow && a.shown.intensity <= last + 1e-6);
            }
            last = a.shown.intensity;
        }
        assert!(dipped && a.shown.snow && a.shown.intensity > 0.4, "{:?}", a.shown);
    }

    #[test]
    fn the_clouds_only_thicken() {
        let mut a = AutoWeather::default();
        let w = on();
        a.update(true, &w.auto, &w, &inputs(T0, 1, 10.0), 0.016);
        a.shown.cover = 0.1;
        a.shown.darkening = 0.0;
        let mut sky = aurora_render::SkyParams {
            cloud_shadow: 0.6,
            ..Default::default()
        };
        a.sky(&w, &mut sky);
        assert_eq!(sky.cloud_shadow, 0.6);
        // overcast and raining
        a.shown.cover = 1.0;
        a.shown.darkening = 1.0;
        a.shown.snow = false;
        sky.cloud_color = glam::Vec3::ONE;
        a.sky(&w, &mut sky);
        assert!(sky.cloud_shadow > 0.6);
        assert!(sky.cloud_color.x < 0.6 && a.darkness(&w) > 0.9);
    }

    #[test]
    fn the_cover_and_the_shadow_are_inverses() {
        for i in 0..=20 {
            let c = i as f32 / 20.0;
            assert!((cover_of_shadow(shadow_for_cover(c)) - c).abs() < 1e-3, "{c}");
        }
    }
}

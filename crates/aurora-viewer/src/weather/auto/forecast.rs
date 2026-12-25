//! The auto weather's forecast for the window (the Forecast card): the
//! model (`model.rs`) asked about the hours and weather days ahead. It is
//! exact for the place, being the same function; the chance of rain is the
//! share of the places around (a few kilometres either way) where it rains
//! then, as a forecast's chance is, so that a shower passing nearby shows
//! as a chance rather than nothing.

use super::climate::Climate;
use super::model::{self, DayType, Limits, Place, SkyDay, Sun};

/// How far ahead the graph looks (s), and its step.
pub const GRAPH_S: f64 = 12.0 * 3600.0;
pub const GRAPH_STEP_S: f64 = 1200.0;
/// How many weather days the tiles show, the current one first.
pub const DAYS: usize = 6;
/// Samples of each weather day for its tile.
const DAY_SAMPLES: usize = 12;
/// How far the places around are (km).
const AROUND_KM: f64 = 1.5;
/// Rain this strong counts as rain.
const RAIN: f32 = 0.02;

/// A moment of the graph.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Point {
    pub unix: f64,
    /// The temperature proxy (°C-like).
    pub temperature: f32,
    /// The share of the places around where it rains or snows (0..1).
    pub chance: f32,
    pub intensity: f32,
    pub snow: bool,
    /// The wind's gusts (0..1, the Wind card's scale).
    pub wind: f32,
}

/// A weather day's tile.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Day {
    pub start: f64,
    pub day_type: DayType,
    pub high: f32,
    pub low: f32,
    /// The share of the places around where it rains or snows at some time
    /// of the day.
    pub chance: f32,
    pub snow: bool,
    pub thunder: bool,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Forecast {
    /// When it was made (the auto weather's clock).
    pub made_at: f64,
    pub points: Vec<Point>,
    pub days: Vec<Day>,
}

/// The forecast at `place` from `unix`; `sun`: the sky's sun at a time.
pub fn forecast(place: &Place, unix: f64, climate: &Climate, limits: &Limits, sun: impl Fn(f64) -> Sun) -> Forecast {
    let around: Vec<Place> = (-1..=1)
        .flat_map(|dy| (-1..=1).map(move |dx| (dx, dy)))
        .map(|(dx, dy)| Place {
            grid_km: [
                place.grid_km[0] + f64::from(dx) * AROUND_KM,
                place.grid_km[1] + f64::from(dy) * AROUND_KM,
            ],
            ..*place
        })
        .collect();
    let mut was_snow = false;
    let at = |p: &Place, t: f64, was: bool| model::weather_at(p, t, climate, sun(t), limits, was);
    let steps = (GRAPH_S / GRAPH_STEP_S).round() as usize;
    let mut points = Vec::with_capacity(steps + 1);
    // (on whole steps, so that the hours fall on points)
    let first = (unix / GRAPH_STEP_S).floor() * GRAPH_STEP_S;
    for i in 0..=steps {
        let t = first + i as f64 * GRAPH_STEP_S;
        let here = at(place, t, was_snow);
        was_snow = here.snow;
        let wet = around.iter().filter(|p| at(p, t, here.snow).intensity > RAIN).count();
        points.push(Point {
            unix: t,
            temperature: here.temperature,
            chance: wet as f32 / around.len() as f32,
            intensity: here.intensity,
            snow: here.snow,
            wind: here.wind.1,
        });
    }
    // the weather's days (`model::WEATHER_DAY`), not the place's sky days
    let day = model::WEATHER_DAY;
    let (today, _) = day.at(unix);
    let length = day.length();
    let mut days = Vec::with_capacity(DAYS);
    for n in 0..DAYS as i64 {
        let start = day.start_of(today + n);
        let mut high = f32::MIN;
        let mut low = f32::MAX;
        let mut wet = vec![false; around.len()];
        let (mut snow, mut thunder) = (false, false);
        let mut day_type = DayType::Clear;
        for j in 0..DAY_SAMPLES {
            let t = start + (j as f64 + 0.5) * length / DAY_SAMPLES as f64;
            let here = at(place, t, snow);
            high = high.max(here.temperature);
            low = low.min(here.temperature);
            if here.intensity > RAIN {
                snow |= here.snow;
                thunder |= here.thunder.is_some();
            }
            if j == DAY_SAMPLES / 2 {
                day_type = here.day_type;
            }
            for (k, p) in around.iter().enumerate() {
                wet[k] |= at(p, t, here.snow).intensity > RAIN;
            }
        }
        days.push(Day {
            start,
            day_type,
            high,
            low,
            chance: wet.iter().filter(|w| **w).count() as f32 / wet.len() as f32,
            snow,
            thunder,
        });
    }
    Forecast {
        made_at: unix,
        points,
        days,
    }
}

/// The sun of a day cycle at `unix`, from its heights over the day
/// (`table`: evenly spaced from the day's start; `App` samples the sky's
/// day): how high, and whether it is rising.
pub fn sun_from_table(table: &[f32], day: &SkyDay, unix: f64) -> Sun {
    let height = |t: f64| {
        let (_, frac) = day.at(t);
        let n = table.len().max(1);
        let x = frac * n as f64;
        let i = (x.floor() as usize) % n;
        let f = (x - x.floor()) as f32;
        let a = table.get(i).copied().unwrap_or(0.0);
        let b = table.get((i + 1) % n).copied().unwrap_or(a);
        a + (b - a) * f
    };
    let h = height(unix);
    Sun {
        height: h,
        rising: height(unix + day.length() / 96.0) > h,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DAY: SkyDay = SkyDay {
        length_s: 14_400.0,
        offset_s: 57_600.0,
    };
    const T0: f64 = 1_796_774_400.0;

    fn noon(_: f64) -> Sun {
        Sun {
            height: 0.6,
            rising: false,
        }
    }

    #[test]
    fn the_forecast_is_the_weather_to_come() {
        let place = Place {
            grid_km: [256.1, 256.1],
            ground_m: 5.0,
        };
        let c = Climate::default();
        let l = Limits::default();
        let f = forecast(&place, T0, &c, &l, noon);
        assert_eq!(f.points.len(), 37);
        assert_eq!(f.days.len(), DAYS);
        // each point is what the weather will be then
        for p in f.points.iter().step_by(6) {
            let w = model::weather_at(&place, p.unix, &c, noon(p.unix), &l, p.snow);
            assert!((w.intensity - p.intensity).abs() < 1e-6);
            assert!((0.0..=1.0).contains(&p.chance));
        }
        // the tiles follow each other a weather day apart, the first holding now
        let day = model::WEATHER_DAY;
        assert!(f.days[0].start <= T0 && T0 < f.days[0].start + day.length_s);
        for d in f.days.windows(2) {
            assert!((d[1].start - d[0].start - day.length_s).abs() < 1e-6);
            assert!(d[0].low <= d[0].high);
        }
    }

    #[test]
    fn rain_here_is_a_chance_of_rain() {
        // find rain at the place: its chance is not nothing
        let place = Place {
            grid_km: [7.0, 9.0],
            ground_m: 5.0,
        };
        let c = Climate::default();
        let l = Limits::default();
        let mut t = T0;
        while model::weather_at(&place, t, &c, noon(t), &l, false).intensity < 0.2 {
            t += 600.0;
            assert!(t < T0 + 86_400.0 * 60.0, "no rain in two months");
        }
        let f = forecast(&place, t, &c, &l, noon);
        assert!(f.points[0].chance > 0.0 && f.days[0].chance > 0.0);
    }

    #[test]
    fn the_sun_table_rises_and_sets() {
        // a sun up in the first half of the day, down in the second
        let table: Vec<f32> = (0..48).map(|i| (std::f32::consts::TAU * i as f32 / 48.0).sin()).collect();
        let (n, _) = DAY.at(T0);
        let start = DAY.start_of(n);
        let morning = sun_from_table(&table, &DAY, start + DAY.length_s * 0.1);
        let evening = sun_from_table(&table, &DAY, start + DAY.length_s * 0.4);
        let night = sun_from_table(&table, &DAY, start + DAY.length_s * 0.75);
        assert!(morning.rising && morning.height > 0.0);
        assert!(!evening.rising && evening.height > 0.0);
        assert!(night.height < -0.9);
    }
}

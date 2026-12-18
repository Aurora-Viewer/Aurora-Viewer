//! The auto weather's model: a pure function of the grid's time, the place
//! on the grid, its climate and the user's limits, giving the weather that
//! should be drawn there now (`weather_at`). It keeps no history: a viewer
//! that arrives in the middle of a storm computes the same moment of it as
//! one that has been there an hour.
//!
//! Two layers, after the way real weather comes in spells:
//!
//! - each weather day (`WEATHER_DAY`: one 4-hour clock for the whole grid,
//!   whatever a region's own day cycle; the place's own sun still decides
//!   its warm and cold hours) has a type,
//!   Clear to Stormy, picked by a Markov chain from the day before so that
//!   days tend to persist; the chain is stepped forward from two weeks back,
//!   so no history is stored. The types live on large cells of the grid
//!   (`TYPE_CELL_KM`), blended between cell centres so that nothing changes
//!   at a region border;
//! - within the day, rain comes in episodes tied to absolute 10-minute
//!   slots: a build-up of 15 to 30 minutes (the clouds thicken and darken
//!   first, the wind picks up), rain that may get heavier or ease, a decay into drizzle, then a
//!   clearing. Episodes live on small cells (`SHOWER_CELL_KM`) that drift
//!   with a slow wind over the grid, blended the same way.
//!
//! Temperature and humidity proxies (season, the day's sun, the climate,
//! recent rain) decide snow and fog. Everything comes from data every
//! viewer receives: the grid's clock, the region's place and day cycle, its
//! ground and sky (`climate.rs`). Nothing is written or sent.

use super::climate::Climate;

/// The model's seed. A constant: the weather of a place is a function of
/// the place and the time alone.
const SEED: u64 = 0x6175_726f_7261_5758;

/// The weather types' cells (km): a type covers a few dozen regions.
const TYPE_CELL_KM: f64 = 12.0;
/// The rain episodes' cells (km): a shower covers a few regions.
const SHOWER_CELL_KM: f64 = 2.0;
/// The showers' drift over the grid (km per second): about 5 km/h, a
/// shower crossing a region in three minutes.
const SHOWER_DRIFT_KM_S: [f64; 2] = [4.0 / 3600.0, 1.5 / 3600.0];
/// The episodes' slots (s).
const SLOT_S: f64 = 600.0;
/// How far back the weather type's chain starts (days).
const CHAIN_DAYS: i64 = 14;
/// The longest an episode lasts, build-up to clearing (s).
const EPISODE_MAX_S: f64 = BUILD_MAX_S + RAIN_MAX_S + DECAY_MAX_S + CLEARING_S;
const BUILD_MAX_S: f64 = 1800.0;
const RAIN_MAX_S: f64 = 7200.0;
const DECAY_MAX_S: f64 = 1800.0;
const CLEARING_S: f64 = 1800.0;
/// The share of the day over which a type fades into the next day's.
const DAY_FADE: f64 = 0.15;

/// Fixed hash streams, so that two uses of the same coordinates never draw
/// the same numbers.
mod stream {
    pub const TYPE_START: u64 = 1;
    pub const TYPE_STEP: u64 = 2;
    pub const EPISODE: u64 = 3;
    pub const EPISODE_SHAPE: u64 = 4;
    pub const EPISODE_STEP: u64 = 5;
    pub const COVER_NOISE: u64 = 6;
    pub const TEMPERATURE_NOISE: u64 = 7;
    pub const WIND_NOISE: u64 = 8;
    pub const SEA_FOG: u64 = 9;
}

fn mix(mut z: u64) -> u64 {
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    z ^ (z >> 31)
}

/// splitmix64 over the parts.
fn hash(parts: &[u64]) -> u64 {
    let mut h = SEED;
    for &p in parts {
        h = mix(h ^ p.wrapping_add(0x9e37_79b9_7f4a_7c15));
    }
    h
}

/// A number in 0..1 from the parts.
fn unit(parts: &[u64]) -> f64 {
    (hash(parts) >> 11) as f64 / (1u64 << 53) as f64
}

fn smooth(a: f64, b: f64, v: f64) -> f64 {
    let t = ((v - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn lerp(a: f64, b: f64, t: f64) -> f64 {
    a + (b - a) * t
}

/// Value noise in 0..1 over three coordinates (trilinear, smoothed).
fn noise3(tag: u64, x: f64, y: f64, z: f64) -> f64 {
    let (xi, yi, zi) = (x.floor(), y.floor(), z.floor());
    let (fx, fy, fz) = (x - xi, y - yi, z - zi);
    let s = |t: f64| t * t * (3.0 - 2.0 * t);
    let (sx, sy, sz) = (s(fx), s(fy), s(fz));
    let at = |dx: f64, dy: f64, dz: f64| unit(&[tag, (xi + dx) as i64 as u64, (yi + dy) as i64 as u64, (zi + dz) as i64 as u64]);
    let x00 = lerp(at(0.0, 0.0, 0.0), at(1.0, 0.0, 0.0), sx);
    let x10 = lerp(at(0.0, 1.0, 0.0), at(1.0, 1.0, 0.0), sx);
    let x01 = lerp(at(0.0, 0.0, 1.0), at(1.0, 0.0, 1.0), sx);
    let x11 = lerp(at(0.0, 1.0, 1.0), at(1.0, 1.0, 1.0), sx);
    lerp(lerp(x00, x10, sy), lerp(x01, x11, sy), sz)
}

/// The day's weather type.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DayType {
    #[default]
    Clear,
    /// Scattered heaps.
    Fair,
    Cloudy,
    Unsettled,
    Stormy,
}

impl DayType {
    pub const ALL: [DayType; 5] = [DayType::Clear, DayType::Fair, DayType::Cloudy, DayType::Unsettled, DayType::Stormy];

    fn from_index(i: usize) -> DayType {
        DayType::ALL[i.min(4)]
    }
}

/// What a day type brings.
#[derive(Debug, Clone, Copy, PartialEq)]
struct TypeParams {
    /// The cloud cover's range (0..1).
    cover: (f64, f64),
    /// Rain episodes starting per hour, at a neutral place.
    starts_per_hour: f64,
    /// The heaviest the rain gets (0..1).
    heaviest: f64,
    /// How likely heavy rain brings thunder (0..1).
    thunder: f64,
    /// The wind's gusts (0..1, the Wind card's scale).
    wind: f64,
    /// How wet the day leaves the ground and the air (0..1).
    wet: f64,
    /// How likely a rain step gets heavier.
    heavier: f64,
}

impl TypeParams {
    const ZERO: TypeParams = TypeParams {
        cover: (0.0, 0.0),
        starts_per_hour: 0.0,
        heaviest: 0.0,
        thunder: 0.0,
        wind: 0.0,
        wet: 0.0,
        heavier: 0.0,
    };

    fn of(t: DayType) -> TypeParams {
        match t {
            DayType::Clear => TypeParams {
                cover: (0.0, 0.15),
                starts_per_hour: 0.0,
                heaviest: 0.0,
                thunder: 0.0,
                wind: 0.18,
                wet: 0.0,
                heavier: 0.0,
            },
            DayType::Fair => TypeParams {
                cover: (0.15, 0.4),
                starts_per_hour: 0.03,
                heaviest: 0.3,
                thunder: 0.0,
                wind: 0.25,
                wet: 0.15,
                heavier: 0.2,
            },
            DayType::Cloudy => TypeParams {
                cover: (0.4, 0.75),
                starts_per_hour: 0.09,
                heaviest: 0.4,
                thunder: 0.0,
                wind: 0.3,
                wet: 0.35,
                heavier: 0.25,
            },
            DayType::Unsettled => TypeParams {
                cover: (0.6, 0.9),
                starts_per_hour: 0.26,
                heaviest: 0.8,
                thunder: 0.25,
                wind: 0.45,
                wet: 0.7,
                heavier: 0.35,
            },
            DayType::Stormy => TypeParams {
                cover: (0.8, 1.0),
                starts_per_hour: 0.45,
                heaviest: 1.0,
                thunder: 1.0,
                wind: 0.65,
                wet: 1.0,
                heavier: 0.6,
            },
        }
    }

    fn add_scaled(&mut self, o: &TypeParams, k: f64) {
        self.cover.0 += o.cover.0 * k;
        self.cover.1 += o.cover.1 * k;
        self.starts_per_hour += o.starts_per_hour * k;
        self.heaviest += o.heaviest * k;
        self.thunder += o.thunder * k;
        self.wind += o.wind * k;
        self.wet += o.wet * k;
        self.heavier += o.heavier * k;
    }
}

/// How long a day type stays (its chance to be the next day's too).
const PERSIST: [f64; 5] = [0.62, 0.5, 0.5, 0.45, 0.35];
/// The share of changes that jump to any type at all.
const JUMP: f64 = 0.08;
/// The chain's lean toward wetter days at a neutral wetness (0.5 is no
/// lean): tuned so that 30 to 45 % of days stay dry (test
/// `a_year_has_dry_days_and_dry_spells`).
const LEAN_NEUTRAL: f64 = 0.42;

/// One day of the chain: from `s`, with the number `u` (0..1).
fn step(s: usize, u: f64, lean: f64) -> usize {
    let persist = PERSIST[s];
    if u < persist {
        return s;
    }
    let r = (u - persist) / (1.0 - persist);
    if r < JUMP {
        return ((r / JUMP) * 5.0).floor().min(4.0) as usize;
    }
    let r = (r - JUMP) / (1.0 - JUMP);
    if r < lean { (s + 1).min(4) } else { s.saturating_sub(1) }
}

/// The type of day `day` on the type cell `(cx, cy)`.
fn day_type(cx: i64, cy: i64, day: i64, lean: f64) -> DayType {
    let first = day - CHAIN_DAYS;
    let mut s = (unit(&[stream::TYPE_START, cx as u64, cy as u64, first as u64]) * 5.0)
        .floor()
        .min(4.0) as usize;
    for d in first + 1..=day {
        s = step(s, unit(&[stream::TYPE_STEP, cx as u64, cy as u64, d as u64]), lean);
    }
    DayType::from_index(s)
}

/// The time of the sky's day: which day, and how far through it (0..1).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SkyDay {
    pub length_s: f64,
    pub offset_s: f64,
}

/// The weather's own day: a day's type, the spells of dry and wet days
/// and the kind of the showers change on one clock for the whole grid,
/// the default sky's 4-hour day (`world::eep`'s day length and offset),
/// whatever day cycle a region or a parcel sets. The weather is grid-wide,
/// fronts and showers drifting across regions, so a day of its own per
/// region would set neighbours on different days at a border, and make a
/// fast region's spells last an hour and a slow one's a whole day (the
/// human's decision of 2026-12-17). What the place's own day decides is its
/// daylight: the sun the temperature and the dawn and evening fogs follow.
pub const WEATHER_DAY: SkyDay = SkyDay {
    length_s: crate::world::eep::DEFAULT_DAY_LENGTH,
    offset_s: crate::world::eep::DEFAULT_DAY_OFFSET,
};

impl SkyDay {
    /// Which sky day `unix` falls in, and how far through it (0..1).
    pub fn at(&self, unix: f64) -> (i64, f64) {
        let length = if self.length_s > 60.0 { self.length_s } else { 14_400.0 };
        let v = (unix + self.offset_s) / length;
        (v.floor() as i64, v - v.floor())
    }

    /// Its length (s): the day cycle's, 4 hours without one.
    pub fn length(&self) -> f64 {
        if self.length_s > 60.0 { self.length_s } else { 14_400.0 }
    }

    /// When sky day `n` starts (Unix seconds).
    pub fn start_of(&self, n: i64) -> f64 {
        n as f64 * self.length() - self.offset_s
    }
}

/// What the user lets the weather do (the Auto card's limits).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Limits {
    pub snow: SnowRule,
    pub thunder: bool,
    /// The heaviest rain or snow allowed (0..1).
    pub heaviest: f32,
    /// Drier (0) to wetter (1); 0.5 as the model has it.
    pub wetness: f32,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            snow: SnowRule::Seasons,
            thunder: true,
            heaviest: 1.0,
            wetness: 0.5,
        }
    }
}

/// When it may snow.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub enum SnowRule {
    Never,
    /// Only where the place looks wintry (snowy ground, snow already
    /// falling from its own particles, above its snow line), in any season.
    SnowyPlaces,
    /// Snowy places, and elsewhere whenever it is cold enough (the seasons
    /// of the calendar, the cold end of the sky's day).
    #[default]
    Seasons,
}

/// Where the weather is asked for.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Place {
    /// The grid position (km): the region's corner plus the position in it.
    pub grid_km: [f64; 2],
    /// The ground under the avatar, above the water (m).
    pub ground_m: f32,
}

/// The sun of the sky drawn: how high (-1 under the feet to 1 overhead)
/// and whether it is rising.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Sun {
    pub height: f32,
    pub rising: bool,
}

/// Where an episode stands, for the window's words.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Phase {
    #[default]
    Dry,
    /// Clouds gathering before the rain.
    Building,
    Falling,
    /// Easing toward its end.
    Easing,
    /// The rain over, the clouds breaking up.
    Clearing,
}

/// The kinds of fog (`fog_at`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FogKind {
    /// Radiation fog at the sky's dawn after a still, damp night.
    Dawn,
    /// Mist after sunset following a wet day.
    Evening,
    /// Advection fog off the water on a coast in the cool season.
    Sea,
    /// Mist in and after rain.
    Rain,
}

/// The fog the weather brings.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Fog {
    pub kind: FogKind,
    /// 0..1 (the Fog card's density).
    pub density: f32,
    /// How high it reaches before thinning to a third (m).
    pub height: f32,
}

/// The weather the model gives for a place and a time.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Target {
    /// The day type with the most weight here now.
    pub day_type: DayType,
    /// Cloud cover (0..1).
    pub cover: f32,
    /// How much darker the clouds and the light are (0..1).
    pub darkening: f32,
    /// How hard it falls (0..1).
    pub intensity: f32,
    pub snow: bool,
    /// Thunder, and how often lightning strikes (the card's 0..1).
    pub thunder: Option<f32>,
    /// The wind's lulls and gusts (0..1).
    pub wind: (f32, f32),
    pub fog: Option<Fog>,
    /// The temperature proxy (°C-like).
    pub temperature: f32,
    pub phase: Phase,
}

/// An episode's state at a time.
#[derive(Debug, Clone, Copy, Default)]
struct EpisodeNow {
    intensity: f64,
    /// How far the clouds have gathered for it (0..1).
    gathered: f64,
    phase: Phase,
}

/// One rain episode, drawn from its slot.
struct Episode {
    build: f64,
    rain: f64,
    decay: f64,
    first: f64,
    cap: f64,
    heavier: f64,
    parts: [u64; 3],
}

impl Episode {
    fn new(parts: [u64; 3], params: &TypeParams, heaviest: f64) -> Episode {
        let u = |i: u64| unit(&[stream::EPISODE_SHAPE, parts[0], parts[1], parts[2], i]);
        Episode {
            build: lerp(900.0, BUILD_MAX_S, u(0)),
            rain: lerp(900.0, RAIN_MAX_S, u(1) * u(1)),
            decay: lerp(900.0, DECAY_MAX_S, u(2)),
            // a stormy day's showers start heavier
            first: lerp(0.12, 0.3, u(3)) * (1.0 + 0.8 * params.thunder),
            cap: (params.heaviest * heaviest).max(0.1),
            heavier: params.heavier,
            parts,
        }
    }

    /// The rain's strength `t` seconds into the falling: it starts light,
    /// and each slot it may get heavier, up to the cap, or ease.
    fn strength(&self, t: f64) -> f64 {
        let steps = (t / SLOT_S).floor() as u64;
        let mut level = self.first.min(self.cap);
        let mut prev = level;
        for i in 0..=steps {
            prev = level;
            let u = unit(&[stream::EPISODE_STEP, self.parts[0], self.parts[1], self.parts[2], i]);
            let size = unit(&[stream::EPISODE_STEP, self.parts[0], self.parts[1], self.parts[2], i + 1000]);
            if u < self.heavier {
                level = (level + lerp(0.1, 0.25, size)).min(self.cap);
            } else if u < self.heavier + 0.2 {
                level = (level - lerp(0.06, 0.15, size)).max(0.08);
            }
        }
        // from one slot's level to the next over the slot
        let f = (t / SLOT_S) - steps as f64;
        lerp(prev, level, smooth(0.0, 1.0, f))
    }

    fn at(&self, age: f64) -> EpisodeNow {
        let rain_start = self.build;
        let decay_start = rain_start + self.rain;
        let end = decay_start + self.decay;
        if age < 0.0 || age >= end + CLEARING_S {
            EpisodeNow::default()
        } else if age < rain_start {
            EpisodeNow {
                intensity: 0.0,
                gathered: smooth(0.0, 1.0, age / self.build),
                phase: Phase::Building,
            }
        } else if age < decay_start {
            let t = age - rain_start;
            // from the first drops to the rain over eight minutes
            let onset = smooth(0.0, 480.0, t);
            EpisodeNow {
                intensity: self.strength(t) * onset,
                gathered: 1.0,
                phase: Phase::Falling,
            }
        } else if age < end {
            let t = (age - decay_start) / self.decay;
            let from = self.strength(self.rain);
            // easing into a drizzle, then nothing
            let drizzle = 0.06_f64.min(from);
            let intensity = if t < 0.7 {
                lerp(from, drizzle, smooth(0.0, 0.7, t))
            } else {
                lerp(drizzle, 0.0, smooth(0.7, 1.0, t))
            };
            EpisodeNow {
                intensity,
                gathered: lerp(1.0, 0.6, t),
                phase: Phase::Easing,
            }
        } else {
            let t = (age - end) / CLEARING_S;
            EpisodeNow {
                intensity: 0.0,
                gathered: lerp(0.6, 0.0, smooth(0.0, 1.0, t)),
                phase: Phase::Clearing,
            }
        }
    }
}

/// The weather types' blend at a grid point and time: the four cells
/// around it, each its day and the next fading in near the day's end.
struct TypeBlend {
    params: TypeParams,
    /// Each type's weight.
    weights: [f64; 5],
    /// Yesterday's wetness here (for the ground's damp).
    wet_before: f64,
}

fn type_blend(grid_km: [f64; 2], unix: f64, lean: f64) -> TypeBlend {
    let (d, frac) = WEATHER_DAY.at(unix);
    let gx = grid_km[0] / TYPE_CELL_KM - 0.5;
    let gy = grid_km[1] / TYPE_CELL_KM - 0.5;
    let (cx, cy) = (gx.floor(), gy.floor());
    let (fx, fy) = (smooth(0.0, 1.0, gx - cx), smooth(0.0, 1.0, gy - cy));
    let next = smooth(1.0 - DAY_FADE, 1.0, frac);
    let mut params = TypeParams::ZERO;
    let mut weights = [0.0; 5];
    let mut wet_before = 0.0;
    for (dx, dy, w) in [
        (0, 0, (1.0 - fx) * (1.0 - fy)),
        (1, 0, fx * (1.0 - fy)),
        (0, 1, (1.0 - fx) * fy),
        (1, 1, fx * fy),
    ] {
        if w <= 0.0 {
            continue;
        }
        let (x, y) = (cx as i64 + dx, cy as i64 + dy);
        let today = day_type(x, y, d, lean);
        params.add_scaled(&TypeParams::of(today), w * (1.0 - next));
        weights[today as usize] += w * (1.0 - next);
        if next > 0.0 {
            let tomorrow = day_type(x, y, d + 1, lean);
            params.add_scaled(&TypeParams::of(tomorrow), w * next);
            weights[tomorrow as usize] += w * next;
        }
        wet_before += TypeParams::of(day_type(x, y, d - 1, lean)).wet * w;
    }
    TypeBlend {
        params,
        weights,
        wet_before,
    }
}

/// How much more or less it rains here than at a neutral place: less on a
/// coast and much less in a desert, more under a region sky that is grey
/// already, and the user's lean.
fn rain_factor(climate: &Climate, limits: &Limits) -> f64 {
    let c = climate;
    let place = (1.0 - 0.4 * f64::from(c.coast)) * (1.0 - 0.8 * f64::from(c.desert)) * (1.0 + 0.5 * f64::from(c.sky_cover));
    // 0 → a third, 0.5 → as is, 1 → twice
    let lean = 2f64.powf((f64::from(limits.wetness) - 0.5) * 2.0 * 1.58);
    place * lean
}

/// The rain episodes at a grid point: the four drifting shower cells
/// around it, blended.
fn episodes_at(grid_km: [f64; 2], unix: f64, climate: &Climate, limits: &Limits) -> EpisodeNow {
    let factor = rain_factor(climate, limits);
    let heaviest = f64::from(limits.heaviest.clamp(0.1, 1.0));
    // the showers' frame drifts over the grid
    let x = (grid_km[0] - SHOWER_DRIFT_KM_S[0] * unix) / SHOWER_CELL_KM - 0.5;
    let y = (grid_km[1] - SHOWER_DRIFT_KM_S[1] * unix) / SHOWER_CELL_KM - 0.5;
    let (cx, cy) = (x.floor(), y.floor());
    let (fx, fy) = (smooth(0.0, 1.0, x - cx), smooth(0.0, 1.0, y - cy));
    let lean = lean(limits);
    let mut out = EpisodeNow::default();
    let mut phase_weight = 0.0;
    for (dx, dy, w) in [
        (0.0, 0.0, (1.0 - fx) * (1.0 - fy)),
        (1.0, 0.0, fx * (1.0 - fy)),
        (0.0, 1.0, (1.0 - fx) * fy),
        (1.0, 1.0, fx * fy),
    ] {
        if w <= 0.0 {
            continue;
        }
        let (i, j) = ((cx + dx) as i64, (cy + dy) as i64);
        let cell = shower_cell(i, j, unix, factor, heaviest, lean);
        // a shower's clouds reach wider than its rain: its rain only near
        // its middle, its clouds most of the way to the next cell's
        out.intensity += cell.intensity * smooth(0.25, 1.0, w);
        out.gathered = out.gathered.max(cell.gathered * smooth(0.0, 0.35, w));
        // the phase of the cell that weighs most among those not dry
        if cell.phase != Phase::Dry && w * (cell.gathered + cell.intensity) > phase_weight {
            phase_weight = w * (cell.gathered + cell.intensity);
            out.phase = cell.phase;
        }
    }
    out
}

fn lean(limits: &Limits) -> f64 {
    (LEAN_NEUTRAL + (f64::from(limits.wetness) - 0.5) * 0.3).clamp(0.05, 0.95)
}

/// One shower cell's episodes at `unix`: the strongest of those under way.
fn shower_cell(i: i64, j: i64, unix: f64, factor: f64, heaviest: f64, lean: f64) -> EpisodeNow {
    let now_slot = (unix / SLOT_S).floor() as i64;
    let back = (EPISODE_MAX_S / SLOT_S).ceil() as i64;
    let mut best = EpisodeNow::default();
    let mut best_weight = 0.0;
    for k in now_slot - back..=now_slot {
        let parts = [i as u64, j as u64, k as u64];
        let u = unit(&[stream::EPISODE, parts[0], parts[1], parts[2]]);
        // cheap first: no type starts more than this many an hour
        let most = TypeParams::of(DayType::Stormy).starts_per_hour * factor * SLOT_S / 3600.0;
        if u >= most {
            continue;
        }
        let start = k as f64 * SLOT_S + unit(&[stream::EPISODE, parts[0], parts[1], parts[2], 1]) * SLOT_S;
        if start > unix {
            continue;
        }
        // the cell's centre where it was when the episode started, in grid km
        let centre = [
            (i as f64 + 0.5) * SHOWER_CELL_KM + SHOWER_DRIFT_KM_S[0] * start,
            (j as f64 + 0.5) * SHOWER_CELL_KM + SHOWER_DRIFT_KM_S[1] * start,
        ];
        let params = type_blend(centre, start, lean).params;
        if u >= params.starts_per_hour * factor * SLOT_S / 3600.0 {
            continue;
        }
        let ep = Episode::new(parts, &params, heaviest).at(unix - start);
        // each the strongest of the episodes under way, so that one taking
        // over from another changes nothing at once
        if ep.intensity + ep.gathered > best_weight {
            best_weight = ep.intensity + ep.gathered;
            best.phase = ep.phase;
        }
        best.intensity = best.intensity.max(ep.intensity);
        best.gathered = best.gathered.max(ep.gathered);
    }
    best
}

/// The day of the year (0 = 1 January) at the grid's own time, UTC-8 all
/// year so that daylight saving shifts nothing.
fn day_of_year(unix: f64) -> f64 {
    ((unix - 8.0 * 3600.0) / 86_400.0).rem_euclid(365.2425)
}

/// The temperature proxy (°C-like): the season, the climate, the sky's day,
/// the clouds, the rain and slow noise.
fn temperature(grid_km: [f64; 2], unix: f64, climate: &Climate, sun: Sun, cover: f64, intensity: f64) -> f64 {
    let doy = day_of_year(unix);
    // coldest mid-January, warmest mid-July
    let season = 12.0 - 9.0 * (std::f64::consts::TAU * (doy - 15.0) / 365.2425).cos();
    let c = climate;
    let mut t = season;
    // the sea keeps it mild
    t += f64::from(c.coast) * 0.35 * (12.0 - t);
    t += 6.0 * f64::from(c.desert);
    t -= 10.0 * f64::from(c.snowy);
    // SL's hills are low: a stronger lapse than nature's
    t -= 0.02 * f64::from(c.altitude_m.max(0.0));
    // the sky's day: warm with the sun up, cold at night, colder still
    // under a clear sky
    let h = f64::from(sun.height);
    t += 4.0 * h.clamp(-1.0, 1.0);
    if h < 0.0 {
        t -= 2.5 * (1.0 - cover);
    }
    t -= 2.0 * intensity;
    let n = noise3(
        stream::TEMPERATURE_NOISE,
        grid_km[0] / TYPE_CELL_KM,
        grid_km[1] / TYPE_CELL_KM,
        unix / 86_400.0,
    );
    t + (n - 0.5) * 7.0
}

/// The fog of the moment: the strongest of the kinds the conditions bring.
#[allow(clippy::too_many_arguments)]
fn fog_at(
    unix: f64,
    climate: &Climate,
    sun: Sun,
    wind: f64,
    intensity: f64,
    damp: f64,
    temperature: f64,
    grid_km: [f64; 2],
) -> Option<Fog> {
    let c = climate;
    let h = f64::from(sun.height);
    let calm = 1.0 - smooth(0.15, 0.4, wind);
    let desert = f64::from(c.desert);
    let humid = (damp + 0.2 * f64::from(c.coast) + 0.15 * f64::from(c.forest) + 0.1 * f64::from(c.sky_haze)).min(1.0);
    let mut best: Option<Fog> = None;
    let mut offer = |kind: FogKind, strength: f64, density: (f64, f64), height: f64| {
        let strength = strength.clamp(0.0, 1.0) * (1.0 - desert);
        if strength < 0.05 {
            return;
        }
        let d = lerp(density.0, density.1, strength) as f32;
        if best.is_none_or(|b| d > b.density) {
            best = Some(Fog {
                kind,
                density: d,
                height: height as f32,
            });
        }
    };
    // dawn: the sun just risen after a still, damp night, burning off as
    // it climbs; not in the heat
    if sun.rising {
        let dawn = smooth(-0.08, 0.02, h) * (1.0 - smooth(0.12, 0.35, h));
        let strength = dawn * calm * smooth(0.45, 0.8, humid) * (1.0 - smooth(14.0, 20.0, temperature));
        offer(FogKind::Dawn, strength, (0.3, 0.8), 5.0);
    } else {
        // evening: after sunset following a wet day
        let dusk = smooth(0.12, -0.02, h) * smooth(-0.25, -0.05, h);
        let strength = dusk * calm * smooth(0.6, 0.9, humid);
        offer(FogKind::Evening, strength, (0.15, 0.35), 3.0);
    }
    // sea fog: a coast in the cool season, on some days only, in a light
    // or moderate wind
    let coast = f64::from(c.coast);
    if coast > 0.2 {
        let (d, _) = WEATHER_DAY.at(unix);
        let cell = [
            (grid_km[0] / TYPE_CELL_KM).floor() as i64 as u64,
            (grid_km[1] / TYPE_CELL_KM).floor() as i64 as u64,
        ];
        let foggy_day = unit(&[stream::SEA_FOG, cell[0], cell[1], d as u64]) < 0.3;
        if foggy_day {
            let breeze = smooth(0.05, 0.15, wind) * (1.0 - smooth(0.4, 0.55, wind));
            let strength = coast * breeze * (1.0 - smooth(10.0, 16.0, temperature));
            offer(FogKind::Sea, strength, (0.3, 0.6), 35.0);
        }
    }
    // rain mist
    if intensity > 0.03 {
        let strength = (0.4 + intensity) * (1.0 - smooth(0.35, 0.6, wind) * 0.5);
        offer(FogKind::Rain, strength * 0.6, (0.08, 0.3), 8.0);
    }
    best
}

/// The weather at `place` and `unix` (the grid's time, seconds), with its
/// climate, the place's own sun (its sky day's) and the user's limits; the
/// weather's pattern runs on `WEATHER_DAY`.
/// `was_snow`: whether snow fell the moment before (the rain–snow switch
/// waits a degree either side, so that it does not flicker).
#[allow(clippy::too_many_arguments)]
pub fn weather_at(place: &Place, unix: f64, climate: &Climate, sun: Sun, limits: &Limits, was_snow: bool) -> Target {
    let lean = lean(limits);
    let types = type_blend(place.grid_km, unix, lean);
    let p = &types.params;
    let ep = episodes_at(place.grid_km, unix, climate, limits);
    // the cover: the type's range by slow noise, the episode's clouds over it
    let n = noise3(
        stream::COVER_NOISE,
        place.grid_km[0] / 3.0,
        place.grid_km[1] / 3.0,
        unix / (WEATHER_DAY.length() * 0.75),
    );
    let base = lerp(p.cover.0, p.cover.1, n);
    let mut cover = lerp(base, 0.97_f64.max(base), ep.gathered);
    let mut intensity = ep.intensity;
    // the owner's own particles: their snow or rain falls with ours
    let owner_snow = climate.particle_snow > 0.5 && limits.snow != SnowRule::Never;
    let owner_rain = climate.particle_rain > 0.5;
    if owner_snow || owner_rain {
        intensity = intensity.max(0.3 * f64::from(limits.heaviest.clamp(0.1, 1.0)).max(0.15));
        cover = cover.max(0.85);
    }
    // the wind: the type's, with the gust front of a gathering shower, more
    // on a coast
    let wn = noise3(stream::WIND_NOISE, place.grid_km[0] / 4.0, place.grid_km[1] / 4.0, unix / 1800.0);
    let front = if ep.phase == Phase::Building { ep.gathered * 0.25 } else { 0.0 };
    let gusts = (p.wind * lerp(0.7, 1.3, wn) + front + 0.1 * f64::from(climate.coast) + 0.25 * intensity).clamp(0.05, 1.0);
    let lulls = gusts * 0.45;
    let temperature = temperature(place.grid_km, unix, climate, sun, cover, intensity);
    // snow
    let snowy_place = climate.snowy >= 0.5 || owner_snow || climate.snow_line_now().is_some_and(|line| place.ground_m >= line);
    let snow = match limits.snow {
        SnowRule::Never => false,
        SnowRule::SnowyPlaces => snowy_place,
        SnowRule::Seasons => {
            // beaches, islands and deserts only in a hard frost
            let mild = (climate.coast.max(climate.desert) as f64) > 0.5;
            let threshold = if mild { -3.0 } else { 0.0 };
            let band = if was_snow { 1.0 } else { -1.0 };
            snowy_place || temperature < threshold + band
        }
    };
    // thunder: heavy rain on a stormy day, or a summer afternoon's downpour
    let summer = smooth(12.0, 22.0, temperature);
    let thunder_level = (p.thunder + 0.4 * summer * f64::from(sun.height.max(0.0))) * smooth(0.45, 0.8, intensity);
    let thunder = (limits.thunder && !snow && thunder_level > 0.3).then(|| (0.3 + 0.6 * thunder_level.min(1.0)) as f32);
    // how dark: the rain, and a heavy sky
    let darkening = (0.65 * intensity + 0.35 * smooth(0.6, 1.0, cover)).min(1.0);
    let damp = (lerp(types.wet_before, p.wet, 0.5) + 0.6 * intensity).min(1.0);
    let fog = fog_at(unix, climate, sun, gusts, intensity, damp, temperature, place.grid_km);
    let day_type = DayType::from_index(
        types
            .weights
            .iter()
            .enumerate()
            .max_by(|a, b| a.1.total_cmp(b.1))
            .map_or(0, |(i, _)| i),
    );
    Target {
        day_type,
        cover: cover.clamp(0.0, 1.0) as f32,
        darkening: darkening as f32,
        intensity: intensity.clamp(0.0, 1.0) as f32,
        snow,
        thunder,
        wind: (lulls as f32, gusts as f32),
        fog,
        temperature: temperature as f32,
        phase: if intensity > 0.0 && ep.phase == Phase::Dry {
            Phase::Falling
        } else {
            ep.phase
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOON: Sun = Sun {
        height: 0.8,
        rising: false,
    };
    /// 2026-12-09 00:00 UTC.
    const T0: f64 = 1_796_774_400.0;

    fn place(x: f64, y: f64) -> Place {
        Place {
            grid_km: [x, y],
            ground_m: 10.0,
        }
    }

    fn at(p: &Place, t: f64, climate: &Climate) -> Target {
        weather_at(p, t, climate, NOON, &Limits::default(), false)
    }

    #[test]
    fn the_same_place_and_time_give_the_same_weather() {
        let p = place(256.0, 300.0);
        let c = Climate::default();
        for i in 0..50 {
            let t = T0 + f64::from(i) * 977.0;
            assert_eq!(at(&p, t, &c), at(&p, t, &c));
        }
    }

    /// Rain per weather day over a year at a neutral place: how many days stay
    /// dry, and how long the dry spells last.
    fn year(p: &Place, climate: &Climate, limits: &Limits) -> (f64, f64, f64) {
        let days = 365 * 2;
        let mut dry_days = 0;
        let mut spells = Vec::new();
        let mut spell = 0;
        let mut rain_s = 0.0;
        for d in 0..days {
            let start = T0 + f64::from(d) * WEATHER_DAY.length_s;
            let mut wet = false;
            // every 10 minutes
            for m in 0..24 {
                let w = weather_at(p, start + f64::from(m) * 600.0, climate, NOON, limits, false);
                if w.intensity > 0.02 {
                    wet = true;
                    rain_s += 600.0;
                }
            }
            if wet {
                if spell > 0 {
                    spells.push(spell);
                }
                spell = 0;
            } else {
                dry_days += 1;
                spell += 1;
            }
        }
        let dry = f64::from(dry_days) / f64::from(days);
        let mean_spell = spells.iter().sum::<i32>() as f64 / spells.len().max(1) as f64;
        (dry, mean_spell, rain_s / (f64::from(days) * WEATHER_DAY.length_s))
    }

    #[test]
    fn a_year_has_dry_days_and_dry_spells() {
        let (dry, spell, raining) = year(&place(100.0, 100.0), &Climate::default(), &Limits::default());
        assert!((0.3..=0.45).contains(&dry), "dry days {dry}");
        // two to five weather days (8 to 20 hours)
        assert!((2.0..=5.0).contains(&spell), "dry spells {spell} days");
        assert!(raining < 0.25, "raining {raining} of the time");
    }

    #[test]
    fn a_beach_rains_less_and_a_desert_hardly() {
        let p = place(40.0, 520.0);
        let (_, _, inland) = year(&p, &Climate::default(), &Limits::default());
        let beach = Climate {
            coast: 1.0,
            ..Default::default()
        };
        let desert = Climate {
            desert: 1.0,
            ..Default::default()
        };
        let (_, _, coast) = year(&p, &beach, &Limits::default());
        let (_, _, dry) = year(&p, &desert, &Limits::default());
        assert!(coast < inland * 0.8, "beach {coast} inland {inland}");
        assert!(dry < inland * 0.35, "desert {dry} inland {inland}");
    }

    #[test]
    fn the_wetness_lean_works_both_ways() {
        let p = place(-60.0, 75.0);
        let wet = Limits {
            wetness: 1.0,
            ..Default::default()
        };
        let dry = Limits {
            wetness: 0.0,
            ..Default::default()
        };
        let (_, _, normal) = year(&p, &Climate::default(), &Limits::default());
        let (_, _, more) = year(&p, &Climate::default(), &wet);
        let (_, _, less) = year(&p, &Climate::default(), &dry);
        assert!(more > normal * 1.3 && less < normal * 0.7, "{less} {normal} {more}");
    }

    #[test]
    fn rain_never_jumps_from_one_minute_to_the_next() {
        let p = place(12.0, 34.0);
        let c = Climate::default();
        let mut last = at(&p, T0, &c);
        for s in 1..(60 * 24 * 7) {
            let now = at(&p, T0 + f64::from(s) * 60.0, &c);
            assert!(
                (now.intensity - last.intensity).abs() < 0.12,
                "rain jumped at minute {s}: {last:?} → {now:?}"
            );
            assert!(
                (now.cover - last.cover).abs() < 0.12,
                "cover jumped at minute {s}: {last:?} → {now:?}"
            );
            last = now;
        }
    }

    #[test]
    fn the_weather_is_continuous_across_a_region_border() {
        let c = Climate::default();
        for i in 0..400 {
            let t = T0 + f64::from(i) * 1234.0;
            let x = 256.0 * f64::from(i % 37) / 1000.0 + 50.0;
            let a = at(&place(x - 0.001, 80.0), t, &c);
            let b = at(&place(x + 0.001, 80.0), t, &c);
            assert!((a.intensity - b.intensity).abs() < 0.02 && (a.cover - b.cover).abs() < 0.02);
        }
    }

    #[test]
    fn rain_builds_up_under_gathering_clouds_before_it_falls() {
        // find an episode's first drops and look at the half hour before
        let p = place(7.0, 9.0);
        let c = Climate::default();
        let mut t = T0;
        let end = T0 + 86_400.0 * 30.0;
        let mut found = false;
        let mut prev = at(&p, t, &c);
        while t < end {
            t += 60.0;
            let now = at(&p, t, &c);
            if prev.intensity <= 0.0 && now.intensity > 0.0 && now.phase == Phase::Falling {
                let before = at(&p, t - 120.0, &c);
                assert!(before.cover > 0.6, "clouds gathered before the rain: {before:?}");
                found = true;
                break;
            }
            prev = now;
        }
        assert!(found, "no rain in a month");
    }

    #[test]
    fn snow_follows_the_rule() {
        let p = place(3.0, 4.0);
        // mid-January night at a neutral place, mid-July noon
        let january_night = T0 + 37.0 * 86_400.0;
        let july = T0 + 220.0 * 86_400.0;
        let night = Sun {
            height: -0.6,
            rising: false,
        };
        let neutral = Climate::default();
        let snowy = Climate {
            snowy: 1.0,
            ..Default::default()
        };
        let seasons = Limits::default();
        let never = Limits {
            snow: SnowRule::Never,
            ..Default::default()
        };
        let places = Limits {
            snow: SnowRule::SnowyPlaces,
            ..Default::default()
        };
        // a snowy place snows in July, unless never
        assert!(weather_at(&p, july, &snowy, NOON, &seasons, false).snow);
        assert!(weather_at(&p, july, &snowy, NOON, &places, false).snow);
        assert!(!weather_at(&p, july, &snowy, NOON, &never, false).snow);
        // a neutral place never in July, sometimes on January nights
        let mut cold = 0;
        for h in 0..200 {
            let t = july + f64::from(h) * 3600.0;
            assert!(!weather_at(&p, t, &neutral, NOON, &seasons, false).snow);
            let t = january_night + f64::from(h) * 3600.0 * 7.0;
            if weather_at(&p, t, &neutral, night, &seasons, false).snow {
                cold += 1;
            }
            assert!(!weather_at(&p, t, &neutral, night, &places, false).snow);
        }
        assert!(cold > 10, "January nights snow sometimes ({cold} of 200)");
        // above the snow line
        let high = Place { ground_m: 80.0, ..p };
        let line = Climate {
            snow_line: Some(60.0),
            ..Default::default()
        };
        assert!(weather_at(&high, july, &line, NOON, &places, false).snow);
        assert!(!weather_at(&p, july, &line, NOON, &places, false).snow);
    }

    #[test]
    fn particle_snow_falls_with_the_owners() {
        let c = Climate {
            particle_snow: 1.0,
            ..Default::default()
        };
        let w = at(&place(1.0, 1.0), T0 + 200.0 * 86_400.0, &c);
        assert!(w.snow && w.intensity >= 0.25, "{w:?}");
    }

    #[test]
    fn dawn_fog_comes_after_a_damp_still_night_and_never_in_a_desert() {
        let p = place(15.0, 15.0);
        let dawn = Sun {
            height: 0.05,
            rising: true,
        };
        let forest = Climate {
            forest: 1.0,
            sky_haze: 1.0,
            ..Default::default()
        };
        let desert = Climate {
            desert: 1.0,
            ..Default::default()
        };
        let autumn = T0 - 60.0 * 86_400.0;
        let mut foggy = 0;
        for d in 0..200 {
            let t = autumn + f64::from(d) * WEATHER_DAY.length_s;
            let w = weather_at(&p, t, &forest, dawn, &Limits::default(), false);
            if w.fog.is_some_and(|f| f.kind == FogKind::Dawn) {
                foggy += 1;
            }
            assert!(weather_at(&p, t, &desert, dawn, &Limits::default(), false).fog.is_none());
        }
        assert!(foggy > 10, "dawn fog on some mornings ({foggy} of 200)");
    }

    #[test]
    fn the_limits_cap_the_rain_and_stop_the_thunder() {
        let p = place(-20.0, 9.0);
        let c = Climate::default();
        let light = Limits {
            heaviest: 0.3,
            thunder: false,
            ..Default::default()
        };
        for i in 0..3000 {
            let t = T0 + f64::from(i) * 613.0;
            let w = weather_at(&p, t, &c, NOON, &light, false);
            assert!(w.intensity <= 0.3 + 1e-4 && w.thunder.is_none(), "{w:?}");
        }
    }
}

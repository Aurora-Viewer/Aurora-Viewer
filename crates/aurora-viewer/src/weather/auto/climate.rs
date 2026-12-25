//! The climate of a place, for the auto weather: a few scores (0..1)
//! measured from what every viewer receives of a region, never a label set
//! by anyone. The ground's textures and the heights where each takes over
//! (the RegionHandshake's), the heightmap and the water, the region's sky,
//! and the particles its objects emit. Nothing Aurora-only is read: an owner
//! cannot steer it except by building the place itself (snowy ground,
//! a beach, scripted snow), which every viewer draws.

/// What a place is like.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Climate {
    /// Snow-white ground over most of the land.
    pub snowy: f32,
    /// Water around: a coast or a beach.
    pub coast: f32,
    /// Almost all water: an island at sea.
    pub island: f32,
    /// Sandy ground, no water.
    pub desert: f32,
    /// Foliage around (not measured yet, always 0: the fog's model reads it
    /// for when it is).
    pub forest: f32,
    /// The land's mean height above the water (m).
    pub altitude_m: f32,
    /// The region sky's own cloud cover (0..1).
    pub sky_cover: f32,
    /// The region sky's haze (0..1).
    pub sky_haze: f32,
    /// Snow already falls from the place's own particles near the avatar.
    pub particle_snow: f32,
    /// Rain already falls from the place's own particles.
    pub particle_rain: f32,
    /// Snow lies only on the highest ground: from this height above the
    /// water (m). Kept while it fades out after a crossing:
    /// `snow_line_now` is the line in effect.
    pub snow_line: Option<f32>,
    /// How far that line has faded out (0: all there, 1: gone), as the
    /// climate eases between a place with a line and one without.
    pub snow_line_fade: f32,
}

impl Climate {
    /// `a` toward `b` by `t` (0..1): the climate eases in after a region
    /// crossing.
    pub fn toward(&self, b: &Climate, t: f32) -> Climate {
        let l = |x: f32, y: f32| x + (y - x) * t;
        // a snow line eases like the scores: its weight, and its height
        // where both places have one (`t` is a frame's small step, so a
        // switch at a threshold of `t` would never come)
        let weight_of = |c: &Climate| if c.snow_line.is_some() { 1.0 - c.snow_line_fade } else { 0.0 };
        let (wa, wb) = (weight_of(self) * (1.0 - t), weight_of(b) * t);
        let weight = wa + wb;
        let line = match (self.snow_line, b.snow_line) {
            // by their weights: a line all but faded out moves little
            (Some(x), Some(y)) if weight > 0.0 => Some((x * wa + y * wb) / weight),
            (Some(_), Some(y)) => Some(y),
            (x, None) => x,
            (None, y) => y,
        };
        Climate {
            snowy: l(self.snowy, b.snowy),
            coast: l(self.coast, b.coast),
            island: l(self.island, b.island),
            desert: l(self.desert, b.desert),
            forest: l(self.forest, b.forest),
            altitude_m: l(self.altitude_m, b.altitude_m),
            sky_cover: l(self.sky_cover, b.sky_cover),
            sky_haze: l(self.sky_haze, b.sky_haze),
            particle_snow: l(self.particle_snow, b.particle_snow),
            particle_rain: l(self.particle_rain, b.particle_rain),
            snow_line: line.filter(|_| weight > 0.0),
            snow_line_fade: if weight > 0.0 { 1.0 - weight } else { 0.0 },
        }
    }

    /// The snow line in effect: a line comes and goes with the place once
    /// it outweighs the other's.
    pub fn snow_line_now(&self) -> Option<f32> {
        self.snow_line.filter(|_| self.snow_line_fade < 0.5)
    }

    /// The names of the place for the window (its strongest traits), none
    /// for a plain one.
    pub fn traits(&self) -> Vec<Trait> {
        let mut out = Vec::new();
        if self.snowy >= 0.5 || self.particle_snow >= 0.5 {
            out.push(Trait::Snowy);
        } else if self.snow_line_now().is_some() {
            out.push(Trait::SnowLine);
        }
        if self.island >= 0.5 {
            out.push(Trait::Island);
        } else if self.coast >= 0.5 {
            out.push(Trait::Coast);
        }
        if self.desert >= 0.5 {
            out.push(Trait::Desert);
        }
        if self.altitude_m >= 60.0 {
            out.push(Trait::High);
        }
        out
    }
}

/// A place's trait, as the window names it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Trait {
    Snowy,
    SnowLine,
    Coast,
    Island,
    Desert,
    High,
}

fn smooth(a: f32, b: f32, v: f32) -> f32 {
    let t = ((v - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// What a ground colour (the mean sRGB of a texture, 0..1) looks like:
/// snow (bright, hardly any colour) and sand (light, yellow to orange,
/// some colour).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct GroundLook {
    pub snow: f32,
    pub sand: f32,
}

pub fn ground_look(rgb: [f32; 3]) -> GroundLook {
    let [r, g, b] = rgb.map(|c| c.clamp(0.0, 1.0));
    let (max, min) = (r.max(g).max(b), r.min(g).min(b));
    let luma = 0.2126 * r + 0.7152 * g + 0.0722 * b;
    let sat = if max > 0.0 { (max - min) / max } else { 0.0 };
    // a light grey rock or concrete is not snow: brighter than that, and
    // not warm (snow in shade is bluish)
    let snow = smooth(0.62, 0.78, luma) * (1.0 - smooth(0.1, 0.22, sat)) * (1.0 - smooth(0.04, 0.12, r - b));
    let hue = if max - min < 1e-4 {
        0.0
    } else if max == r {
        60.0 * ((g - b) / (max - min)).rem_euclid(6.0)
    } else if max == g {
        60.0 * ((b - r) / (max - min) + 2.0)
    } else {
        60.0 * ((r - g) / (max - min) + 4.0)
    };
    // sand: 25° (orange) to 55° (yellow), light, some colour but not much
    let sand = smooth(18.0, 28.0, hue)
        * (1.0 - smooth(52.0, 62.0, hue))
        * smooth(0.12, 0.2, sat)
        * (1.0 - smooth(0.55, 0.7, sat))
        * smooth(0.35, 0.5, luma);
    GroundLook { snow, sand }
}

/// One sample of a region's ground: its height above the water and the
/// weight of each of its four ground layers there (they sum to 1).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GroundSample {
    pub above_water: f32,
    pub layers: [f32; 4],
}

/// The ground's part of a region's climate, from samples over the region
/// and the look of each layer (None: its texture not measured yet).
/// `snow_line_at`: the height (above water) where the top layer takes
/// over, if it is the only snowy one.
pub fn ground_climate(samples: &[GroundSample], looks: [Option<GroundLook>; 4], top_layer_from: Option<f32>) -> Climate {
    let n = samples.len().max(1) as f32;
    let mut water = 0.0;
    let mut shore = 0.0;
    let mut land = 0.0;
    let mut altitude = 0.0;
    let (mut snow, mut sand, mut known) = (0.0, 0.0, 0.0);
    for s in samples {
        if s.above_water < -0.3 {
            water += 1.0;
            continue;
        }
        if s.above_water < 2.0 {
            shore += 1.0;
        }
        land += 1.0;
        altitude += s.above_water.max(0.0);
        for (w, look) in s.layers.iter().zip(looks) {
            if let Some(look) = look {
                snow += w * look.snow;
                sand += w * look.sand;
                known += w;
            }
        }
    }
    let water_share = water / n;
    // the layers' looks count once nearly all the land is known: one
    // layer measured before the others (a texture another region shares)
    // would otherwise speak for all of it
    let (snowy, sandy) = if land > 0.0 && known / land >= 0.9 {
        (snow / known, sand / known)
    } else {
        (0.0, 0.0)
    };
    let coast = smooth(0.04, 0.3, water_share).max(smooth(0.05, 0.25, shore / n));
    let snowy_top = looks[3].is_some_and(|l| l.snow >= 0.6);
    let low_bare = looks[0].is_some_and(|l| l.snow < 0.3) && looks[1].is_some_and(|l| l.snow < 0.3);
    Climate {
        snowy,
        coast,
        island: smooth(0.55, 0.85, water_share),
        desert: sandy * (1.0 - smooth(0.03, 0.15, water_share)),
        altitude_m: if land > 0.0 { altitude / land } else { 0.0 },
        snow_line: (snowy_top && low_bare && snowy < 0.5)
            .then_some(top_layer_from)
            .flatten()
            .filter(|h| *h > 0.0),
        ..Default::default()
    }
}

/// A particle system as the auto weather reads it: the particles' colour
/// (sRGB with alpha), size (m), life (s), how fast they speed downward
/// (m/s², positive down), how many come a second and whether they are
/// drawn along their motion (streaks).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ParticleLook {
    pub colour: [f32; 4],
    pub size: [f32; 2],
    pub life: f32,
    pub fall: f32,
    pub per_second: f32,
    pub streaks: bool,
}

/// What a particle system looks like it makes fall, if anything: snow
/// (small, white, slow, long lived, many) or rain (streaks or fast falls,
/// pale, many).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Falling {
    Snow,
    Rain,
}

pub fn particle_falling(p: &ParticleLook) -> Option<Falling> {
    let [r, g, b, a] = p.colour;
    let (max, min) = (r.max(g).max(b), r.min(g).min(b));
    let pale = max > 0.6 && (max - min) < 0.25 * max && a > 0.15;
    let small = p.size[0].max(p.size[1]) <= 0.4;
    let many = p.per_second >= 5.0;
    if !(pale && small && many) {
        return None;
    }
    let streak = p.streaks || p.size[1] >= p.size[0] * 2.5;
    if streak || p.fall >= 5.0 {
        Some(Falling::Rain)
    } else if p.life >= 3.0 && (0.05..3.0).contains(&p.fall) {
        // slowly, but down: floating sparkles, bubbles and motes are not snow
        Some(Falling::Snow)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snow_sand_and_the_rest_by_colour() {
        let snow = ground_look([0.9, 0.92, 0.95]);
        assert!(snow.snow > 0.9 && snow.sand < 0.05, "{snow:?}");
        let sand = ground_look([0.82, 0.71, 0.5]);
        assert!(sand.sand > 0.8 && sand.snow < 0.05, "{sand:?}");
        for other in [
            [0.3, 0.45, 0.2],   // grass
            [0.45, 0.45, 0.45], // rock
            [0.65, 0.64, 0.62], // light concrete
            [0.35, 0.25, 0.15], // dirt
            [0.8, 0.75, 0.68],  // pale warm stone
        ] {
            let l = ground_look(other);
            assert!(l.snow < 0.3 && (l.sand < 0.5 || other == [0.8, 0.75, 0.68]), "{other:?} {l:?}");
        }
    }

    fn samples(water_share: f32, layers: [f32; 4]) -> Vec<GroundSample> {
        (0..100)
            .map(|i| GroundSample {
                above_water: if (i as f32) < water_share * 100.0 { -5.0 } else { 20.0 },
                layers,
            })
            .collect()
    }

    const SNOW: Option<GroundLook> = Some(GroundLook { snow: 1.0, sand: 0.0 });
    const SAND: Option<GroundLook> = Some(GroundLook { snow: 0.0, sand: 1.0 });
    const GRASS: Option<GroundLook> = Some(GroundLook { snow: 0.0, sand: 0.0 });

    #[test]
    fn a_region_of_snow_is_snowy_and_a_sandy_one_inland_a_desert() {
        let c = ground_climate(&samples(0.0, [0.5, 0.5, 0.0, 0.0]), [SNOW, SNOW, GRASS, GRASS], None);
        assert!(c.snowy > 0.9 && c.coast < 0.05);
        let c = ground_climate(&samples(0.0, [1.0, 0.0, 0.0, 0.0]), [SAND, GRASS, GRASS, GRASS], None);
        assert!(c.desert > 0.9);
        // sand by the sea is a beach, not a desert
        let c = ground_climate(&samples(0.4, [1.0, 0.0, 0.0, 0.0]), [SAND, GRASS, GRASS, GRASS], None);
        assert!(c.desert < 0.1 && c.coast > 0.9, "{c:?}");
        let c = ground_climate(&samples(0.9, [1.0, 0.0, 0.0, 0.0]), [GRASS; 4], None);
        assert!(c.island > 0.9);
    }

    #[test]
    fn unknown_layers_say_nothing() {
        let c = ground_climate(&samples(0.0, [1.0, 0.0, 0.0, 0.0]), [None, SNOW, SNOW, SNOW], None);
        assert_eq!(c.snowy, 0.0);
    }

    #[test]
    fn snow_on_the_top_layer_alone_is_a_snow_line() {
        let c = ground_climate(&samples(0.0, [0.6, 0.4, 0.0, 0.0]), [GRASS, GRASS, GRASS, SNOW], Some(70.0));
        assert_eq!(c.snow_line, Some(70.0));
        assert!(c.snowy < 0.5);
    }

    #[test]
    fn snow_and_rain_particles() {
        let snow = ParticleLook {
            colour: [1.0, 1.0, 1.0, 0.8],
            size: [0.08, 0.08],
            life: 12.0,
            fall: 0.5,
            per_second: 40.0,
            streaks: false,
        };
        assert_eq!(particle_falling(&snow), Some(Falling::Snow));
        let rain = ParticleLook {
            size: [0.02, 0.3],
            life: 2.0,
            fall: 9.8,
            colour: [0.8, 0.85, 0.95, 0.4],
            ..snow
        };
        assert_eq!(particle_falling(&rain), Some(Falling::Rain));
        // a red sparkle, a big smoke puff, a lone mote
        assert_eq!(
            particle_falling(&ParticleLook {
                colour: [1.0, 0.1, 0.1, 1.0],
                ..snow
            }),
            None
        );
        assert_eq!(particle_falling(&ParticleLook { size: [2.0, 2.0], ..snow }), None);
        assert_eq!(particle_falling(&ParticleLook { per_second: 0.5, ..snow }), None);
        // floating or rising: not snow
        assert_eq!(particle_falling(&ParticleLook { fall: 0.0, ..snow }), None);
        assert_eq!(particle_falling(&ParticleLook { fall: -0.5, ..snow }), None);
    }

    #[test]
    fn the_climate_eases_toward_the_new_place() {
        let a = Climate::default();
        let b = Climate {
            snowy: 1.0,
            snow_line: Some(20.0),
            ..Default::default()
        };
        let half = a.toward(&b, 0.25);
        assert!((half.snowy - 0.25).abs() < 1e-6 && half.snow_line_now().is_none());
        assert_eq!(a.toward(&b, 1.0), b);
    }

    #[test]
    fn a_snow_line_comes_and_goes_over_many_small_steps() {
        // the climate eases a frame at a time (mod.rs: `ease(dt, 173 s)`)
        let plain = Climate::default();
        let high = Climate {
            snow_line: Some(40.0),
            ..Default::default()
        };
        let step = 1.0 - (-1.0f32 / 173.0).exp();
        let mut c = plain;
        let mut came = None;
        for s in 0..600 {
            c = c.toward(&high, step);
            if came.is_none() && c.snow_line_now().is_some() {
                came = Some(s);
            }
        }
        let came = came.expect("the line comes in");
        assert!((90..150).contains(&came), "after about two minutes, not {came} s");
        assert!(c.snow_line_now().is_some_and(|h| (h - 40.0).abs() < 0.01));
        // and goes again
        for _ in 0..600 {
            c = c.toward(&plain, step);
        }
        assert_eq!(c.snow_line_now(), None);
        // a higher line where both have one: its height eases
        let higher = Climate {
            snow_line: Some(80.0),
            ..Default::default()
        };
        let mid = high.toward(&higher, 0.5);
        assert!(mid.snow_line_now().is_some_and(|h| (h - 60.0).abs() < 0.01));
        // a line all but faded out (left behind long ago) does not hold
        // back the next place's
        let faded = Climate {
            snow_line: Some(200.0),
            snow_line_fade: 0.95,
            ..Default::default()
        };
        let next = faded.toward(&high, 0.5);
        let line = next.snow_line_now().expect("the new line, half in");
        assert!((line - 40.0).abs() < 10.0, "{line}");
    }
}

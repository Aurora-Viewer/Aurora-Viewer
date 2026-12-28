//! The far sea (`aurora_render::water_effects::FarSea`): the wave depth and
//! the exposure of the sea round the sea grid (water_shelter.rs, 512 m), out
//! to about a kilometre, on cells of 16 m from the land map (land_map.rs).
//!
//! Past the sea grid the waves ran as in open sea whatever was there: they
//! washed over distant shores (over Far Terrain's most of all), and the calm
//! water behind an island ended some 250 m from the camera (#6515). Here
//! they lose their height towards every shore known, and in its lee, as near
//! the camera. No swash there, nor turning towards the shores: a wave is a
//! few cells long at most.

use super::land_map::{self, Land};
use super::water_shelter::{FarLand, bake_far};
use aurora_render::water_effects::{FAR_EXTENT, FarSea, OPEN_DEPTH, OPEN_SEA, SEA_GRID};
use glam::{IVec2, Vec2};
use std::sync::Arc;

const _: () = assert!(land_map::SIDE == SEA_GRID && land_map::EXTENT == FAR_EXTENT);

/// How long a new one takes to replace the one before (s), as the sea grid.
const FADE: f32 = 6.0;

type Cells = Arc<[[f32; 3]]>;

/// A baked one: where, of what, and the land it was made from (the sea
/// grid's exposure looks for land there past its own edge).
#[derive(Clone)]
pub struct FarGrid {
    pub origin: Vec2,
    made_of: (u64, i32),
    pub land: Arc<FarLand>,
    pub cells: Cells,
    prev: Cells,
    baked_at: f32,
    /// Whether it or the one before has water that takes the lakes' chop.
    lakes: bool,
}

struct Baking {
    origin: Vec2,
    made_of: (u64, i32),
    result: std::thread::JoinHandle<(FarLand, Vec<[f32; 3]>)>,
}

#[derive(Default)]
pub struct Far {
    grid: Option<Arc<FarGrid>>,
    baking: Option<Baking>,
}

/// AURORA_WATER_FAR=0: open sea past the sea grid, and on the land never
/// visited within it, as before (to compare).
pub(super) fn off() -> bool {
    static OFF: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *OFF.get_or_init(|| std::env::var("AURORA_WATER_FAR").is_ok_and(|v| v.trim() == "0"))
}

impl FarGrid {
    /// The way the swell went when it was made (by 7.5 degrees).
    pub fn way(&self) -> i32 {
        self.made_of.1
    }

    fn blend(&self, time: f32) -> f32 {
        let t = ((time - self.baked_at) / FADE).clamp(0.0, 1.0);
        t * t * (3.0 - 2.0 * t)
    }

    /// What it shows at `time`, on the cells of a grid at `origin`.
    fn shown(&self, time: f32, origin: Vec2) -> Vec<[f32; 3]> {
        let blend = self.blend(time);
        let shift = ((origin - self.origin) / land_map::CELL).round().as_ivec2();
        let side = SEA_GRID as i32;
        (0..side * side)
            .map(|i| {
                let at = IVec2::new(i % side, i / side) + shift;
                if at.cmplt(IVec2::ZERO).any() || at.cmpge(IVec2::splat(side)).any() {
                    return OPEN_SEA;
                }
                let j = (at.y * side + at.x) as usize;
                let (old, new) = (self.prev[j], self.cells[j]);
                std::array::from_fn(|k| old[k] + (new[k] - old[k]) * blend)
            })
            .collect()
    }
}

impl Far {
    /// The one there is, baked last.
    pub fn grid(&self) -> Option<&Arc<FarGrid>> {
        self.grid.as_ref()
    }

    /// The world's coordinates moved `by` (m).
    pub fn shift(&mut self, by: Vec2) {
        if let Some(g) = &mut self.grid {
            let g = Arc::make_mut(g);
            g.origin += by;
            g.land = Arc::new(g.land.moved(by));
        }
        // (baked for the old coordinates: asked for again at once)
        self.baking = None;
    }

    /// Somewhere else, or no waves.
    pub fn clear(&mut self) {
        *self = Far::default();
    }

    /// Follows the land map (`main`: our region on the grid, m) and the way
    /// the swell goes; one bake at a time, on a worker, each once the one
    /// before has faded in.
    pub fn update(&mut self, land: Option<&Land>, main: Option<(u32, u32)>, toward: Vec2, time: f32) {
        if off() {
            return;
        }
        if self.baking.as_ref().is_some_and(|b| b.result.is_finished())
            && let Some(b) = self.baking.take()
        {
            match b.result.join() {
                Ok((land, cells)) => self.install(b.origin, b.made_of, land, cells, time),
                Err(_) => log::warn!("water far sea: the bake failed"),
            }
        }
        let (Some(land), Some(main)) = (land, main) else {
            return;
        };
        let origin = land.origin(main);
        // (the swell's way by 7.5 degrees, as the sea grid)
        let made_of = (land.version, (toward.to_angle().to_degrees() / 7.5).round() as i32);
        let fading = |g: &Arc<FarGrid>| (0.0..FADE).contains(&(time - g.baked_at));
        if self.baking.is_some()
            || self
                .grid
                .as_ref()
                .is_some_and(|g| (g.made_of == made_of && g.origin == origin) || fading(g))
        {
            return;
        }
        let depths = land.depths();
        self.baking = Some(Baking {
            origin,
            made_of,
            result: std::thread::spawn(move || {
                let started = std::time::Instant::now();
                let depths: Vec<f32> = depths.iter().map(|d| d.unwrap_or(OPEN_DEPTH)).collect();
                let land = FarLand::new(origin, &depths);
                let cells = bake_far(&land, toward);
                log::debug!("water far sea: baked in {:.1} ms", started.elapsed().as_secs_f32() * 1000.0);
                (land, cells)
            }),
        });
    }

    fn install(&mut self, origin: Vec2, made_of: (u64, i32), land: FarLand, cells: Vec<[f32; 3]>, time: f32) {
        if cells.len() != SEA_GRID * SEA_GRID {
            return;
        }
        let cells: Cells = cells.into();
        // (the first has nothing to fade from; one that changes nothing, a
        // hill inland, does not fade)
        let shown = self.grid.as_ref().map(|g| g.shown(time, origin));
        let same = shown.as_ref().is_some_and(|s| s[..] == cells[..]);
        let (prev, baked_at) = match shown {
            Some(shown) if !same => (shown.into(), time),
            _ => (cells.clone(), time - FADE),
        };
        let lakes = |cells: &Cells| {
            cells
                .iter()
                .any(|c| c[0] > 0.0 && aurora_render::water_sea::ocean_weights(c[2])[1] > 0.0)
        };
        let lakes = lakes(&cells) || lakes(&prev);
        log::debug!(
            "water far sea: a new one at ({:.0}, {:.0}){}",
            origin.x,
            origin.y,
            if same { ", the same" } else { "" }
        );
        self.grid = Some(Arc::new(FarGrid {
            origin,
            made_of,
            land: Arc::new(land),
            cells,
            prev,
            baked_at,
            lakes,
        }));
    }

    /// Whether some of its water takes the lakes' chop (water_sea.rs
    /// `ocean_weights`: a short fetch, as in the lee of land).
    pub fn lakes(&self) -> bool {
        self.grid.as_ref().is_some_and(|g| g.lakes)
    }

    /// For the shaders and the CPU's samplers, as it shows at `time`.
    pub fn sea(&self, time: f32) -> FarSea {
        self.grid.as_ref().map_or_else(FarSea::default, |g| FarSea {
            cells: g.cells.clone(),
            prev: g.prev.clone(),
            origin: g.origin.to_array(),
            blend: g.blend(time),
        })
    }
}

#[cfg(test)]
impl Far {
    /// Baked for `land` and in place.
    pub fn settle(&mut self, land: &Land, toward: Vec2) {
        tests::settle(self, land, toward, 10.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MAIN: (u32, u32) = (256_000, 256_000);

    pub fn settle(far: &mut Far, land: &Land, toward: Vec2, time: f32) {
        far.update(Some(land), Some(MAIN), toward, time);
        while far.baking.as_ref().is_some_and(|b| !b.result.is_finished()) {
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        far.update(Some(land), Some(MAIN), toward, time);
    }

    /// An island 480 m north of the camera: no water to wave on it, calm
    /// behind it, the open sea before it and to the sides.
    fn island(p: Vec2) -> f32 {
        if (p - Vec2::new(128.0, 608.0)).abs().max_element() < 100.0 {
            32.0
        } else {
            0.0
        }
    }

    #[test]
    fn a_distant_island_stops_the_waves_and_calms_its_lee() {
        let mut far = Far::default();
        settle(&mut far, &land_map::tests::land(island), Vec2::Y, 10.0);
        let sea = far.sea(10.0);
        let on = sea.at(Vec2::new(128.0, 608.0));
        assert!(on[0] < 0.0, "land: {on:?}");
        let shore = sea.at(Vec2::new(128.0, 520.0));
        assert!(shore[0] <= 0.0, "land up to its shore: {shore:?}");
        let lee = sea.at(Vec2::new(128.0, 760.0));
        assert!(lee[0] > 10.0 && lee[1] < 0.6 && lee[2] < 0.95, "{lee:?}");
        assert_eq!(sea.at(Vec2::new(128.0, 200.0)), OPEN_SEA, "before it");
        assert_eq!(sea.at(Vec2::new(-400.0, 608.0)), OPEN_SEA, "beside it");
        assert_eq!(sea.at(Vec2::new(5000.0, 608.0)), OPEN_SEA, "past the map");
    }

    /// A new land fades in, and one that comes with a move of the map is
    /// where it was in the world.
    #[test]
    fn a_new_far_sea_fades_in_from_the_one_before() {
        let mut far = Far::default();
        let mut land = land_map::tests::land(|_| 0.0);
        settle(&mut far, &land, Vec2::Y, 10.0);
        assert_eq!(far.sea(10.0).blend, 1.0, "the first at once");
        land = Land {
            version: 2,
            ..land_map::tests::land(island)
        };
        settle(&mut far, &land, Vec2::Y, 20.0);
        let p = Vec2::new(128.0, 608.0);
        assert_eq!(far.sea(20.0).at(p), OPEN_SEA);
        let half = far.sea(20.0 + FADE * 0.5).at(p)[0];
        assert!(half > 0.0 && half < OPEN_DEPTH, "{half}");
        let done = far.sea(20.0 + FADE).at(p);
        assert!(done[0] < 0.0);
        // into the region north of us
        far.shift(Vec2::new(0.0, -256.0));
        assert_eq!(far.sea(20.0 + FADE).at(p - Vec2::new(0.0, 256.0)), done);
        far.clear();
        assert!(far.sea(40.0).is_empty());
    }
}

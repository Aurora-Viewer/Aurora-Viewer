//! The land under the sea's waves while it is still coming.
//!
//! A region connects with no land: its heights are 0 m until its patches of
//! 16 m have come, which the waves took for a sea 20 m deep. Flying towards
//! land, the sea changed shape at each patch; arriving inland, the ocean's
//! waves ran over the whole region for some seconds and left the avatars
//! wet (the human, 2026-12-25). What stands for the land not known yet:
//!
//! - the heights Far Terrain kept of the region, if it was seen before;
//! - else, where we have just arrived, land at the water's level, on which
//!   no wave runs: the sea is calm until our region's land has come;
//! - else open sea, a region's patches being taken all together once the
//!   last has come: one change, faded in, instead of 256.

use crate::far_terrain::heights::{Cell, RegionHeights};
use crate::world::World;
use crate::world::terrain::Heightmap;
use aurora_render::water_effects::OPEN_DEPTH;
use glam::Vec2;
use std::collections::HashMap;
use std::sync::Arc;

/// How long a region's land is waited for as a whole (s): past it, the
/// patches that came count (one lost on the way must not hide the others).
const WHOLE_WAIT: f32 = 12.0;
/// How long the sea stays calm at most after an arrival (s): longer than the
/// land takes to come on a slow line, since the waves run inland if it ends
/// first. Only a patch that never comes lasts that long.
const CALM_WAIT: f32 = 60.0;

/// What is known of the land around, from one frame to the next.
#[derive(Default)]
pub(super) struct Land {
    /// The heights Far Terrain kept of the regions around.
    pub saved: Vec<(Cell, Arc<RegionHeights>)>,
    /// The regions whose land has not all come, since when.
    coming: HashMap<u64, f32>,
    /// When we arrived in a region whose land has not all come.
    arrived: Option<f32>,
    /// A teleport changed our region and has not placed us in it yet.
    pub unplaced: bool,
    /// The regions of `saved` the calm sea was made with: they are read from
    /// the disk in the background, after the arrival.
    looked: Vec<Cell>,
}

/// Whether what happened at `since` is less than `wait` s old at `time`.
fn within(since: f32, time: f32, wait: f32) -> bool {
    (0.0..wait).contains(&(time - since))
}

impl Land {
    /// We are somewhere else (a login, a teleport): the sea is calm until
    /// our region's land has come.
    pub fn arrive(&mut self, time: f32) {
        self.arrived = Some(time);
        self.looked.clear();
    }

    /// Whether the calm sea has nothing more to take in until our region's
    /// land has come.
    pub fn settled(&self) -> bool {
        self.calm() && self.saved.iter().all(|(cell, _)| self.looked.contains(cell))
    }

    /// The sea was made with what is kept now.
    pub fn look(&mut self) {
        self.looked = self.saved.iter().map(|(cell, _)| *cell).collect();
    }

    /// Whether the sea is calm for want of our region's land.
    pub fn calm(&self) -> bool {
        self.arrived.is_some()
    }

    /// Looks at what came. Whether the calm of an arrival has just ended.
    pub fn follow(&mut self, world: &World, time: f32) -> bool {
        let coming = world.regions.values().filter(|r| !r.heightmap.patch_received.iter().all(|p| *p));
        self.coming = coming
            .map(|r| (r.handle, self.coming.get(&r.handle).copied().unwrap_or(time)))
            .collect();
        let ours = world
            .main_region
            .is_none_or(|r| self.coming.contains_key(&r) || !world.regions.contains_key(&r));
        let over = self.arrived.is_some_and(|at| !ours || !within(at, time, CALM_WAIT));
        if over {
            self.arrived = None;
        }
        over
    }

    /// The land and the water at each place of the world, as of `time`.
    pub fn known<'a>(&'a self, world: &'a World, time: f32) -> Known<'a> {
        let regions = world.regions.values().filter_map(|r| {
            Some(Near {
                corner: world.region_offset(r.handle)?.truncate(),
                map: &r.heightmap,
                water: r.info.as_ref().map(|i| i.water_height),
                taken: self.calm() || self.coming.get(&r.handle).is_none_or(|&at| !within(at, time, WHOLE_WAIT)),
            })
        });
        Known {
            regions: regions.collect(),
            saved: &self.saved,
            origin: world.main_origin(),
            water: world.main_water_height(),
            calm: self.calm(),
        }
    }
}

/// A connected region.
struct Near<'a> {
    corner: Vec2,
    map: &'a Heightmap,
    water: Option<f32>,
    /// Its patches count, all of them there or not.
    taken: bool,
}

/// `Land::known`.
pub(super) struct Known<'a> {
    regions: Vec<Near<'a>>,
    saved: &'a [(Cell, Arc<RegionHeights>)],
    /// Our region's corner on the grid (m).
    origin: Option<(u32, u32)>,
    water: f32,
    calm: bool,
}

impl Known<'_> {
    /// The land's height the waves feel at `xy`, and the water's.
    pub fn at(&self, xy: Vec2) -> [f32; 2] {
        let region = self.regions.iter().find(|r| {
            let p = xy - r.corner;
            p.cmpge(Vec2::ZERO).all() && p.x < r.map.size_x as f32 && p.y < r.map.size_y as f32
        });
        let water = region.and_then(|r| r.water).unwrap_or(self.water);
        let real = region.filter(|r| r.taken).and_then(|r| came(r.map, xy - r.corner));
        let land = real
            .or_else(|| self.kept(xy))
            .unwrap_or(if self.calm { water } else { water - OPEN_DEPTH });
        [land, water]
    }

    /// What Far Terrain kept of the land at `xy`.
    fn kept(&self, xy: Vec2) -> Option<f32> {
        if self.saved.is_empty() {
            return None;
        }
        let (x0, y0) = self.origin?;
        let (x, y) = (f64::from(x0) + f64::from(xy.x), f64::from(y0) + f64::from(xy.y));
        if !(x >= 0.0 && y >= 0.0) {
            return None;
        }
        let cell = ((x / 256.0) as u32, (y / 256.0) as u32);
        let (_, heights) = self.saved.iter().find(|(c, _)| *c == cell)?;
        Some(heights.between((x % 256.0) as f32, (y % 256.0) as f32))
    }
}

/// The land at `p` (m from the region's corner), if the patches it is read
/// from have come.
fn came(map: &Heightmap, p: Vec2) -> Option<f32> {
    let there = |x: f32, y: f32| {
        let (x, y) = ((x as u32).min(map.size_x - 1), (y as u32).min(map.size_y - 1));
        map.received_height(x, y).is_some()
    };
    // (`sample` reads the four heights around: past a patch's last metre,
    // the next one's)
    let all = there(p.x, p.y) && there(p.x + 1.0, p.y) && there(p.x, p.y + 1.0) && there(p.x + 1.0, p.y + 1.0);
    all.then(|| map.sample(p.x, p.y))
}

#[cfg(test)]
mod tests {
    use super::*;

    const WATER: f32 = 20.0;

    fn known<'a>(map: &'a Heightmap, taken: bool, saved: &'a [(Cell, Arc<RegionHeights>)], calm: bool) -> Known<'a> {
        Known {
            regions: vec![Near {
                corner: Vec2::ZERO,
                map,
                water: Some(WATER),
                taken,
            }],
            saved,
            origin: Some((256_000, 256_000)),
            water: WATER,
            calm,
        }
    }

    fn hill() -> Vec<(Cell, Arc<RegionHeights>)> {
        let heights = [31.0; crate::far_terrain::heights::SAMPLES * crate::far_terrain::heights::SAMPLES];
        vec![((1000, 1000), Arc::new(RegionHeights::new(&heights, WATER, 0).expect("heights")))]
    }

    /// Just arrived inland with no land yet: no water deep enough for a wave
    /// anywhere, and the patches count as they come.
    #[test]
    fn no_wave_runs_over_land_that_has_not_come_after_an_arrival() {
        let mut map = Heightmap::new(256, 256);
        let at = Vec2::new(40.0, 40.0);
        assert_eq!(known(&map, true, &[], true).at(at), [WATER, WATER], "no depth, no wave");
        assert_eq!(
            known(&map, true, &[], true).at(Vec2::new(-90.0, 40.0)),
            [WATER, WATER],
            "nor around the region"
        );
        map.apply_patch(2, 2, 16, &[27.0; 256]);
        assert_eq!(known(&map, true, &[], true).at(at), [27.0, WATER]);
        // (between a patch that came and one that did not: no pit)
        assert_eq!(known(&map, true, &[], true).at(Vec2::new(47.5, 40.0)), [WATER, WATER]);
    }

    /// A region we come near: open sea until all of its land is there, not a
    /// change at each patch.
    #[test]
    fn a_region_s_land_comes_into_the_sea_in_one_go() {
        let mut map = Heightmap::new(256, 256);
        map.apply_patch(2, 2, 16, &[27.0; 256]);
        let at = Vec2::new(40.0, 40.0);
        let open = [WATER - OPEN_DEPTH, WATER];
        assert_eq!(known(&map, false, &[], false).at(at), open);
        assert_eq!(
            known(&map, true, &[], false).at(at),
            [27.0, WATER],
            "all there, or waited for long enough"
        );
        assert_eq!(
            known(&map, true, &[], false).at(Vec2::new(200.0, 40.0)),
            open,
            "a patch lost on the way"
        );
    }

    /// Land seen before is there from the start, its region connected or not.
    #[test]
    fn far_terrains_heights_stand_for_the_land_to_come() {
        let (map, saved) = (Heightmap::new(256, 256), hill());
        for calm in [false, true] {
            let land = known(&map, false, &saved, calm).at(Vec2::new(40.0, 40.0));
            assert!((land[0] - 31.0).abs() < 0.01, "{land:?}");
        }
        let away = Known {
            regions: Vec::new(),
            ..known(&map, false, &saved, false)
        };
        assert!((away.at(Vec2::new(250.0, 3.0))[0] - 31.0).abs() < 0.01);
        assert_eq!(away.at(Vec2::new(260.0, 3.0)), [WATER - OPEN_DEPTH, WATER], "a region never seen");
    }

    /// The calm ends with our region's land, patches in; and a region's land
    /// counts from its last patch, or once waited for long enough.
    #[test]
    fn the_calm_ends_as_the_last_of_our_land_comes() {
        let mut world = World::new(Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        let here = (256_000u64 << 32) | 256_000;
        world.apply(aurora_net::NetEvent::MainRegionChanged { handle: here });
        let mut land = Land::default();
        land.arrive(10.0);
        let at = Vec2::new(40.0, 40.0);
        let patch = |world: &mut World, i: u32| {
            let map = &mut world.regions.get_mut(&here).expect("our region").heightmap;
            map.apply_patch(i % 16, i / 16, 16, &[27.0; 256]);
        };
        for i in 0..255 {
            patch(&mut world, i);
        }
        assert!(!land.follow(&world, 11.0) && land.calm(), "one patch missing");
        // (flown to instead: open sea there until the wait is over)
        land.arrived = None;
        assert!(land.known(&world, 11.0).at(at)[0] < 27.0);
        assert_eq!(land.known(&world, 11.0 + WHOLE_WAIT).at(at)[0], 27.0);
        land.arrive(10.0);
        patch(&mut world, 255);
        assert!(land.follow(&world, 12.0) && !land.calm(), "all there");
        assert_eq!(land.known(&world, 12.0).at(at)[0], 27.0);
    }

    /// The heights kept are read after the arrival: the calm sea takes them
    /// in, once.
    #[test]
    fn a_calm_sea_looks_again_at_the_heights_kept() {
        let mut land = Land::default();
        assert!(!land.settled(), "no calm");
        land.arrive(1.0);
        assert!(land.settled(), "none kept");
        land.saved = hill();
        assert!(!land.settled(), "read since");
        land.look();
        assert!(land.settled());
        land.saved[0].0 = (1001, 1000);
        assert!(!land.settled(), "another region's, as many");
    }

    /// A region to the west (its places below zero) finds its own heights.
    #[test]
    fn heights_kept_west_of_us_are_found() {
        let map = Heightmap::new(256, 256);
        let mut saved = hill();
        saved[0].0 = (999, 1000);
        let known = known(&map, true, &saved, true);
        assert!((known.at(Vec2::new(-90.0, 40.0))[0] - 31.0).abs() < 0.01);
        assert_eq!(known.at(Vec2::new(90.0, 40.0))[0], WATER, "not ours");
    }

    #[test]
    fn the_calm_of_an_arrival_ends() {
        let (mut land, world) = (Land::default(), World::new(Arc::new(crate::scene::avatar::AvatarLibrary::load())));
        assert!(!land.follow(&world, 5.0), "none to end");
        land.arrive(10.0);
        assert!(!land.follow(&world, 11.0) && land.calm());
        assert!(land.follow(&world, 10.0 + CALM_WAIT) && !land.calm(), "at the latest");
        assert!(!land.follow(&world, 11.0 + CALM_WAIT), "said once");
    }
}

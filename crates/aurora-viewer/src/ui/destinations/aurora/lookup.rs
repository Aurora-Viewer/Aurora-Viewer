// Copyright (C) 2026 novamcdowell (McDowells) and the Aurora Viewer
// contributors, GPL-3.0-or-later: an extension of the planet ported from
// MCD Next (MCDUnreal/Source/MCDNext/MCDPlanet.cpp), at the author's request.
// See NOTICE.md.

//! Where the places on the planet, or of a list shown on the world map, are.
//!
//! The Destination Guide names a place's region, not its square on the grid.
//! The map only has the regions seen this session, a handful of the guide's:
//! the others are looked up by name one after another, with the message of
//! the world map's search (MapNameRequest):
//! - only while the planet or the list's map is drawn, and not on the way to
//!   another region, where a request is lost;
//! - only the places shown (the category or the search, the ratings and the
//!   other filters), the busiest first;
//! - at the pace of the place links' badges, which go first
//!   (`RATING_REQUESTS_PER_SECOND`, `WorldMap::look_up_place`);
//! - each region once a session, and once found not again for a month, its
//!   square being kept on the PC (`place_search::regions`).
//!
//! Deliberately more than Firestorm, whose guide is a web page: a region is
//! looked up there when a place is clicked. The nearest it has is its Region
//! Tracker (`world/region_tracker.rs`), which looks up every region of the
//! user's own list, all at once and each again every minute.

use super::*;
use crate::place_search::{MapMarks, could_be_region, regions};
use crate::ui::map_tiles::MapTiles;
use crate::world::worldmap::{RATING_REQUESTS_PER_SECOND, WorldMap};
use std::time::Duration;

/// A region whose answer is not here this long after its lookup is not
/// waited for any more (an answer that comes later is taken all the same).
const ANSWER: Duration = Duration::from_secs(2);

/// What the app says of the frame.
pub struct Frame<'a> {
    /// The grid, as its files are named (`social_history::grid_key`).
    pub grid: &'a str,
    /// The regions found and the planet's land are kept on the PC (not the
    /// demo's made-up ones).
    pub keep: bool,
    /// The world map is open and not minimized.
    pub map_drawn: bool,
    /// In a region, and not on the way to another.
    pub in_region: bool,
    /// Where the agent is in grid squares (None under RLVa @showloc), and the
    /// ratings the account may see.
    pub me: Option<(f64, f64)>,
    pub access: AgentAccess,
    /// The grid's map may show on the planet up close (not under RLVa
    /// @showworldmap, like the world map).
    pub map_allowed: bool,
    /// The region's sky, for its moon, and the moon's picture once loaded.
    pub bodies: crate::world::SkyBodies,
    pub moon: Option<&'a egui::TextureHandle>,
    pub now: Instant,
}

/// Where regions are, by lower-case name: those the map knows, and the
/// guide's kept from earlier.
#[derive(Default)]
pub struct Squares {
    /// What they were made of: the revision of the map's regions
    /// (`Sims::revision`) and how many names it had looked for in vain, the
    /// guide's and the kept regions' revisions.
    of: Option<(u64, usize, u64, u64)>,
    /// Raised each time they are made again.
    pub revision: usize,
    pub by_name: HashMap<String, (u32, u32)>,
}

/// The lookups for the places shown.
#[derive(Default)]
pub(super) struct Lookups {
    /// When the places were last gone through for a region to look up.
    seen: Option<Instant>,
    /// When each region was looked up.
    asked: HashMap<String, Instant>,
    /// Since when regions are looked up, and how many were (for the log).
    run: Option<(Instant, usize)>,
}

fn listed_places<'a>(guide: &'a DestinationGuide, cache: &'a Cache) -> impl Iterator<Item = &'a Place> {
    cache.items.iter().map(|i| &guide.categories[i.cat].places[i.idx])
}

impl AuroraState {
    /// Each frame, after the window is drawn: the places' regions, and what
    /// the planet draws.
    pub fn serve(&mut self, ctx: &egui::Context, map: &mut WorldMap, tiles: &mut MapTiles, guide: &DestinationGuide, frame: &Frame) {
        // closed or minimized, nothing more is asked for it
        let on_planet = self.planet.take_drawn();
        self.planet.set_grid(frame.grid, frame.keep);
        self.look_up_places(ctx, map, guide, frame, on_planet);
        self.planet.serve(map, &self.squares, tiles, frame, on_planet);
        self.planet.serve_ground(ctx, tiles, on_planet);
    }

    /// What the map learnt goes into the list and its pins, and the next
    /// region of the places shown is looked up when the pace allows.
    fn look_up_places(&mut self, ctx: &egui::Context, map: &mut WorldMap, guide: &DestinationGuide, frame: &Frame, on_planet: bool) {
        let marks = crate::place_search::map_marks(ctx);
        self.on_map &= marks.is_some();
        let on_map = self.on_map && frame.map_drawn;
        let shown = on_map || on_planet;
        self.regions.save(frame.now);
        if !shown {
            self.end_run("closed", frame.now);
        }
        // a few times a second (the map may know every region of the grid),
        // and at once for a list just asked for, or changed
        let every = Duration::from_secs(1) / RATING_REQUESTS_PER_SECOND;
        let seen = self.lookups.seen.is_some_and(|t| frame.now.saturating_duration_since(t) < every);
        if seen && !(self.on_map && self.marks_stale) {
            return;
        }
        // the list drawn alone: its places' distances
        if !std::mem::take(&mut self.drawn) && !shown {
            return;
        }
        let today = regions::today();
        if frame.keep && !self.regions.open(frame.grid, today) {
            // while the file is read nothing is learnt nor looked up, and
            // nothing of another grid is shown
            if self.squares.of.is_some() {
                self.squares = Squares {
                    revision: self.squares.revision + 1,
                    ..Squares::default()
                };
            }
            return;
        }
        self.lookups.seen = Some(frame.now);
        self.take_squares(map, guide, today);
        // the marks follow the list (another category, a filter, a region
        // just found) until the world map closes and drops them
        if self.on_map
            && let Some(cache) = self.listed(guide)
        {
            let coming = self.coming(map, guide, cache, frame.now);
            if self.marks_stale || marks.is_some_and(|m| m.coming != coming) {
                let places = list_marks(&guide.categories, &cache.items, &self.squares.by_name);
                crate::place_search::publish_map_marks(ctx, MapMarks { places, coming });
                self.marks_stale = false;
            }
        }
        if !shown || !frame.in_region || !map.may_look_up(frame.now) {
            return;
        }
        if let Some(region) = self.next_lookup(map, guide, on_map, on_planet, today) {
            map.look_up_place(&region, frame.now);
            self.lookups.asked.insert(region, frame.now);
            self.lookups.run.get_or_insert((frame.now, 0)).1 += 1;
        } else {
            self.end_run("done", frame.now);
        }
    }

    /// The region to look up next: the busiest place's shown whose region
    /// was neither had lately nor looked up this session.
    fn next_lookup(&self, map: &WorldMap, guide: &DestinationGuide, on_map: bool, on_planet: bool, today: u64) -> Option<String> {
        let cache = self.listed(guide)?;
        let drawn = on_planet.then(|| self.planet_places(&guide.categories, cache));
        let marked = on_map.then(|| listed_places(guide, cache));
        drawn
            .into_iter()
            .flatten()
            .chain(marked.into_iter().flatten())
            .filter(|p| could_be_region(&p.region))
            .map(|p| (p.population, region_key(p)))
            .filter(|(_, region)| !self.regions.fresh(region, today) && !map.looked_up(region))
            .max_by(|a, b| a.0.cmp(&b.0).then_with(|| b.1.cmp(&a.1)))
            .map(|(_, region)| region)
    }

    /// Whether places of the list are still to come: their region was not
    /// looked up yet, or its answer may still be on its way.
    fn coming(&self, map: &WorldMap, guide: &DestinationGuide, cache: &Cache, now: Instant) -> bool {
        let waited = |region: &str| {
            let asked = self.lookups.asked.get(region);
            asked.is_none_or(|t| now.saturating_duration_since(*t) >= ANSWER)
        };
        listed_places(guide, cache)
            .filter(|p| could_be_region(&p.region))
            .map(region_key)
            .any(|region| {
                let here = self.squares.by_name.contains_key(&region) || map.names_not_found.contains_key(&region);
                !here && (!map.looked_up(&region) || !waited(&region))
            })
    }

    /// The list last built, while it is still of this guide: the guide may
    /// have been read again with the window minimized.
    fn listed(&self, guide: &DestinationGuide) -> Option<&Cache> {
        self.cache.as_ref().filter(|c| c.key.generation == guide.generation)
    }

    /// The squares again, when the map or the guide learnt something. The
    /// guide's regions the map has are kept for the next start; one kept
    /// earlier is let go when the grid has no such region any more, or
    /// another one in its square.
    fn take_squares(&mut self, map: &WorldMap, guide: &DestinationGuide, today: u64) {
        let of = |regions: &KeptRegions| Some((map.sims.revision(), map.names_not_found.len(), guide.generation, regions.revision));
        if self.squares.of == of(&self.regions) {
            return;
        }
        let mut by_name: HashMap<String, (u32, u32)> = map.sims.iter().map(|(at, sim)| (sim.name.trim().to_lowercase(), *at)).collect();
        for region in guide.categories.iter().flat_map(|c| &c.places).map(region_key) {
            if let Some(&at) = by_name.get(&region) {
                self.regions.learn(&region, at, today);
            } else if let Some(at) = self.regions.get(&region)
                && (map.sims.contains_key(&at) || map.names_not_found.contains_key(&region))
            {
                self.regions.forget(&region);
            }
        }
        for (region, at) in self.regions.squares() {
            by_name.entry(region.to_owned()).or_insert(at);
        }
        self.squares = Squares {
            of: of(&self.regions),
            revision: self.squares.revision + 1,
            by_name,
        };
        self.marks_stale = true;
    }

    fn end_run(&mut self, how: &str, now: Instant) {
        if let Some((since, sent)) = self.lookups.run.take() {
            self.regions.save_now(now);
            log::info!(
                "planet: {sent} regions looked up in {:.0} s ({how}), {} kept",
                now.saturating_duration_since(since).as_secs_f32(),
                self.regions.squares().count()
            );
        }
    }
}

//! Far terrain's place in the frame (far_terrain/): whether it is drawn, and
//! what it needs to know.

use super::*;
use crate::far_terrain::objects::{Limits, Step};
use crate::far_terrain::{self, Input};
use std::collections::{HashMap, HashSet};

/// The heights Far Terrain kept of some regions.
type SavedLand = Vec<(far_terrain::heights::Cell, std::sync::Arc<far_terrain::heights::RegionHeights>)>;

impl App {
    /// The grid's name for what is kept of its regions, None in the demo.
    fn far_grid(&self) -> Option<String> {
        match self.settings.grid {
            _ if self.demo => None,
            crate::settings::GridChoice::SecondLife => Some("agni".to_owned()),
            crate::settings::GridChoice::SecondLifeBeta => Some("aditi".to_owned()),
            // a Linden address typed by hand is the same grid as the built-in one
            crate::settings::GridChoice::Custom => crate::grids::current(&self.settings, self.world.opensim_extras())
                .or_else(|| crate::grids::typed_second_life(&self.settings).map(str::to_owned)),
        }
    }

    /// What the region we are on has said of its grid, on OpenSim
    /// (`far_terrain::grid_sure`); None on Second Life and in the demo,
    /// whose name is always sure.
    fn grid_said(&self) -> Option<far_terrain::GridSaid> {
        (!self.demo && self.settings.grid == crate::settings::GridChoice::Custom).then(|| far_terrain::GridSaid {
            features: self.world.main().is_some_and(|r| r.features_known),
            named: crate::grids::names_grid(self.world.opensim_extras()),
            named_before: self.world.grid_named,
        })
    }

    /// The Saved regions window: the list of the grid we are on, and each
    /// region forgotten taken from the far terrain and the map's tint at once.
    /// Nothing is listed while the grid's name is not sure
    /// (`far_terrain::grid_sure`): the name is the login grid's then, and
    /// its regions would be listed, and forgotten, from a region that may be
    /// on another grid.
    pub(super) fn far_regions_window(&mut self, ctx: &egui::Context, p: &crate::theme::Palette) {
        if !self.panels.far_regions {
            return;
        }
        let sure = far_terrain::grid_sure(self.grid_said());
        let place = self.far_grid().filter(|_| self.in_world() && sure);
        let listed = match &place {
            Some(grid) => ui::far_regions::Listed::Grid(grid),
            None if self.in_world() && !sure => ui::far_regions::Listed::Unsure,
            None => ui::far_regions::Listed::Offline,
        };
        if self.disk_cache.is_clearing() {
            // (read once the files are gone)
            self.far_regions_ui.listing.cleared();
        } else if let Some(grid) = &place {
            self.far_regions_ui.listing.update(grid, &crate::settings::asset_cache_dir());
        }
        let mut open = true;
        let rlva = &self.world.rlva;
        let restricted = rlva.has("showloc") || rlva.has("showworldmap") || rlva.has("showminimap");
        let forgot = ui::far_regions::show(
            ctx,
            p,
            &mut open,
            &mut self.far_regions_ui,
            &self.world.map.sims,
            listed,
            restricted,
        );
        self.panels.far_regions = open;
        for cell in forgot {
            // (the window's grid, which the far terrain and the maps may
            // not be on yet)
            if let Some(grid) = &place {
                if let Some(far) = &mut self.far_terrain {
                    far.forget(grid, cell);
                }
                self.map_tiles.surveys.forget(grid, cell);
            }
            log::info!("far terrain: saved region {cell:?} forgotten");
        }
    }

    /// Clear cache takes what the far terrain and the maps' pictures hold,
    /// not only their files: a region seen, or a picture added to, would be
    /// written back from it.
    pub(super) fn far_cache_cleared(&mut self) {
        self.scene.set_void_water(None);
        self.map_tiles.surveys.clear();
        self.far_regions_ui.listing.cleared();
        if self.far_terrain.take().is_some() {
            log::info!("far terrain: what it held is let go with the cache");
        }
    }

    /// While the objects fade at the draw distance (scene/edge_fade.rs), how
    /// much nearer their light copies show: an object starts to fade out one
    /// margin before the draw distance and back in two margins before it
    /// (gpu_cull.rs `edge_fade`), and its copy stays a margin past that,
    /// for the moment the fade in takes. None while the CPU lists the faces
    /// (`gpu_culling` false): nothing fades there.
    fn far_objects_lead(&self, gpu_culling: bool) -> f32 {
        if !self.scene.edge_fade.on || !gpu_culling {
            return 0.0;
        }
        3.0 * aurora_render::gpu_cull::edge_margin(self.scene.draw_distance)
    }

    /// The heights kept of the regions within `reach` of `at` (region m):
    /// under the rules of the far terrain drawn from them.
    fn heights_kept(&mut self, at: glam::Vec3, reach: u32) -> SavedLand {
        let Some((x, y)) = self
            .world
            .main_origin()
            .filter(|_| crate::ui::minimap::header_image_shown(&self.world))
        else {
            return Vec::new();
        };
        let grid = self.far_grid();
        let grid = grid.as_deref().unwrap_or_default();
        let at = (f64::from(x) + f64::from(at.x), f64::from(y) + f64::from(at.y));
        // (not while it runs for the maps' pictures alone: no far land then)
        self.far_terrain
            .as_mut()
            .filter(|far| far.draws_land)
            .map_or_else(Vec::new, |far| far.heights_around(grid, at, reach))
    }

    /// The heights kept round the camera, as far as the land map goes
    /// (scene/land_map.rs).
    pub(super) fn land_around(&mut self) -> SavedLand {
        self.heights_kept(self.camera.position, 5)
    }

    /// The heights kept of the regions around the camera and what it looks
    /// at, for the sea's waves (scene/water_land.rs).
    pub(super) fn saved_land(&mut self) -> SavedLand {
        if !self.settings.water_effects.render().enabled {
            return Vec::new();
        }
        let mut saved = self.heights_kept(self.camera.target, 2);
        for one in self.heights_kept(self.camera.position, 2) {
            if !saved.iter().any(|(cell, _)| *cell == one.0) {
                saved.push(one);
            }
        }
        saved
    }

    /// Whether the far terrain can be drawn now (`studio`: the Avatar Studio's
    /// view).
    pub(super) fn far_terrain_shown(&self, studio: bool) -> bool {
        far_terrain::wanted(&self.settings).is_some()
            && self.in_world()
            && !studio
            && !self.settings.debug.hidden_types.terrain
            && crate::ui::minimap::header_image_shown(&self.world)
    }

    /// This frame's far terrain, None while it is off or hidden, the square
    /// of the land around to survey with it, and whether squares are
    /// surveyed at all. `studio`: the avatar studio's stage, which has no
    /// world around. It also runs for the maps' own pictures alone
    /// (`MapSettings::mini_surveyed`), drawing no far land then.
    pub(super) fn far_terrain_frame(&mut self, renderer: &Renderer, studio: bool) -> FarOut {
        let in_world = self.in_world();
        let distance = far_terrain::wanted(&self.settings).filter(|_| in_world);
        let maps = in_world && crate::ui::map_surveys::wanted(&self.settings);
        // the map's pictures show the places around: under RLVa's rules for
        // the world map and the minimap (Aurora's own: nothing to compare
        // with in Firestorm, the strictest of the two)
        let shown = crate::ui::minimap::header_image_shown(&self.world);
        self.map_tiles.surveys.set_on(maps && shown);
        if distance.is_none() && !maps {
            self.scene.set_void_water(None);
            if self.far_terrain.take().is_some() {
                log::info!("far terrain off");
            }
            return FarOut::default();
        }
        if self.disk_cache.is_clearing() {
            // (started again once the files are gone: until then it would
            // read those still to be deleted)
            self.far_cache_cleared();
            return FarOut::default();
        }
        // (as the map's own tiles: `map_tiles.configure`; before the return
        // below: the maps draw their pictures with the terrain hidden too)
        // (on OpenSim, once the region has said which grid it is on: until
        // then the name is the login grid's, and no picture is shown under
        // it, `far_terrain::maps_grid`; those shown go if it takes too long,
        // `MapSurveys::grid_unsure`)
        let grid = self.far_grid();
        let said = self.grid_said();
        let keep = far_terrain::grid_sure(said);
        match far_terrain::maps_grid(said, grid.as_deref()) {
            Some(name) => self.map_tiles.surveys.set_grid(name),
            None => self.map_tiles.surveys.grid_unsure(std::time::Instant::now()),
        }
        let hidden = studio || self.settings.debug.hidden_types.terrain || !shown;
        if hidden {
            self.scene.set_void_water(None);
            // (nothing is compared meanwhile, `prints_followed` below: a
            // square that leaves and comes back now is not seen to leave)
            if let Some(far) = &mut self.far_terrain {
                far.prints_off();
            }
            return FarOut::default();
        }
        let land = distance.is_some();
        if self.far_terrain.as_ref().is_some_and(|far| far.draws_land != land) {
            // (the far land's patches go, or come)
            self.far_terrain = None;
        }
        let objects_lead = self.far_objects_lead(renderer.gpu_culling());
        let photo_job = self.photo_job_open().is_some();
        // (nothing pictured during a teleport or a region crossing: what is
        // around is being left, or still coming)
        let between_regions = self.world.between_regions();
        // (nor while the 3D drawing is paused, which is there to spare the
        // graphics card)
        let paused = self.scene_paused();
        let far = self.far_terrain.get_or_insert_with(|| {
            match distance {
                Some(distance) => log::info!("far terrain on: {distance:.0} m"),
                None => log::info!("far terrain on for the maps' pictures alone"),
            }
            let mut far = far_terrain::FarTerrain::new((!self.demo).then(crate::settings::asset_cache_dir));
            far.draws_land = land;
            if let Some(scenario) = crate::demo::far_terrain::scenario() {
                far.set_tiles(Box::new(crate::demo::far_terrain::Painter::new(scenario.slow)));
                for (cell, heights) in crate::demo::far_terrain::seen() {
                    far.put_heights(cell, heights);
                }
                if scenario.objects {
                    for (cell, objects) in crate::demo::far_terrain::objects() {
                        far.put_objects(cell, objects);
                    }
                }
                if scenario.towns {
                    for (cell, survey) in crate::demo::far_terrain::surveys() {
                        far.put_survey(cell, survey);
                    }
                }
            }
            Box::new(far)
        });
        if land
            && !self.demo
            && let Some(login) = &self.world.login
        {
            let url = crate::grids::map_server(self.world.opensim_extras(), login.raw["map-server-url"].as_str());
            far.map_server(url, self.net.runtime(), || self.net.caps_http());
        }
        let mark = self.scene.land_mark();
        if far.land_changed(mark) {
            far.set_land(mark, self.scene.land_chunks(&self.world));
        }
        let limits = *self.far_limits.get_or_insert_with(|| {
            let cores = std::thread::available_parallelism().map_or(usize::MAX, usize::from);
            let forced = std::env::var("AURORA_FAR_OBJECTS_TIER").ok().and_then(|v| Limits::named(&v));
            let limits = forced.unwrap_or_else(|| Limits::of(renderer.info.integrated, renderer.info.vram_mb, cores));
            log::info!("far objects: {limits:?}");
            limits
        });
        // (nothing left to build around, and all of the world drawn)
        let stats = &self.scene.stats;
        let quiet = stats.geom_pending == 0 && stats.sync_backlog == 0 && stats.jobs < 8;
        let whole = self.settings.debug.hidden_types == Default::default() && !self.world.photo_isolation.applied();
        let ground = self.world.ground_height(self.camera.position);
        let frame = far.update(
            &mut self.world,
            &Input {
                eye: self.camera.position,
                ground,
                distance: distance.unwrap_or_default(),
                draw_distance: self.scene.draw_distance,
                radius: self.settings.planet_radius(),
                grid: grid.as_deref(),
                keep,
                survey: whole && keep && (self.demo || grid.is_some()),
                // (during a photo job the renderer draws no survey, and a
                // square asked for would be waited for until it is given
                // up, holding the others back: none is asked for, and the
                // range is still followed)
                survey_held: photo_job || between_regions || paused,
                quiet,
                limits,
                dt: self.prev_dt,
                objects_lead,
                maps,
                objects: far_terrain::objects_wanted(&self.settings) || crate::demo::far_terrain::scenario().is_some_and(|s| s.objects),
                land,
            },
        );
        // the void water at the area's sea level, as the far land
        self.scene.set_void_water(land.then(|| far.sea()));
        // (no look while something is not drawn or not loaded: the objects
        // it leaves out would be taken for removed and dropped)
        if land
            && whole
            && let Some(cell) = far.take_look()
        {
            match self.scene.far_look(&self.world, cell, self.camera.position) {
                Some(look) => far.look_next(look),
                None => far.look_lost(cell),
            }
        }
        if land
            && whole
            && let Some(mut look) = far.look_on()
        {
            match self.scene.far_objects(&self.world, renderer, &mut look, far.look_time()) {
                Step::More => far.look_next(look),
                Step::Lost => far.look_lost(look.cell),
                Step::Done => {
                    let eye = self.camera.position - far_terrain::objects::corner(look.cell, look.origin);
                    far.looked(look.cell, look.done(eye));
                }
            }
        }
        // a square whose objects changed since it was pictured (only those
        // wholly within the draw distance: all of their objects are there,
        // wherever the user stands)
        // (the objects walked only while a square in range is still to be
        // compared this visit, or the squares in range changed: most of the
        // time, nothing)
        // (not while the grid's name is not sure, `keep`: a print adopted
        // then would be saved with a picture kept under the login grid's
        // name, for a region that may be another grid's; and the visits
        // start again then: a square that left and came back meanwhile is
        // compared once the name is sure)
        // (nor while something is not drawn, `whole`: the prints are not
        // followed then, so a square that left and came back meanwhile was
        // not seen to leave; its visit starts again too)
        if !far_terrain::prints_followed(keep, whole) {
            far.prints_off();
        } else if far.prints_due(std::time::Instant::now()) {
            let reach = self.scene.draw_distance * 0.9;
            if let Some(places) = squares_in_reach(&self.world, self.camera.position, reach) {
                if far.prints_needed(&places) {
                    far.square_prints(ground_prints(&self.world, &places), std::time::Instant::now());
                }
                // (the same of the floor of the sky the camera is on)
                let floor = far.sky.floor();
                if far.sky.prints_needed(&places) {
                    far.sky
                        .square_prints(floor, square_prints(&self.world, &places, Some(floor)), std::time::Instant::now());
                }
            }
        }
        // (a square whose objects are still loading is tried again later,
        // after the others, and taken without them once put off too often)
        let survey = far.take_survey().and_then(|(tag, place, reply)| {
            let survey = self.scene.survey(&self.world, place, None, far.survey_waits(place), tag, reply);
            match survey {
                // (the print of its objects as they are drawn now, kept with
                // the picture: walked now, not the last comparison's)
                // (taken with a shape being replaced, its patience over:
                // not under the new shape's print, so that the next
                // comparison pictures it again)
                Some((_, old_shape)) => {
                    let print = ground_prints(&self.world, &HashSet::from([place]))
                        .get(&place)
                        .copied()
                        .unwrap_or(0);
                    far.survey_taken(tag, far_terrain::survey::print_taken(print, old_shape));
                }
                None => far.survey_not_ready(tag, std::time::Instant::now()),
            }
            survey.map(|(survey, _)| std::sync::Arc::new(survey))
        });
        // a square of the floor of the sky the camera is on, when the ground
        // has none this frame (one survey a frame)
        let survey = survey.or_else(|| {
            let (ask, reply) = far.sky.take()?;
            let bottom = far_terrain::sky::bottom(ask.floor);
            let survey = self
                .scene
                .survey(&self.world, ask.place, Some(bottom), far.sky.waits(&ask), ask.tag, reply);
            let Some((survey, old_shape)) = survey else {
                far.sky.not_ready(ask.tag, std::time::Instant::now());
                return None;
            };
            let now = std::time::Instant::now();
            let print = square_prints(&self.world, &HashSet::from([ask.place]), Some(ask.floor))
                .get(&ask.place)
                .copied()
                .unwrap_or_default();
            // (taken with a shape being replaced: pictured again at the next
            // comparison, as the ground's)
            let print = print.map(|print| far_terrain::survey::print_taken(print, old_shape));
            // (nothing stands there: kept as empty, without a picture)
            if survey.objects.is_empty() {
                far.sky.empty(ask.tag, print, now);
                return None;
            }
            far.sky.taken(&ask, print, now);
            Some(std::sync::Arc::new(survey))
        });
        // (nothing read for the maps under a name that is not sure)
        if keep {
            feed_map_surveys(far, &mut self.map_tiles.surveys);
        }
        // (after the maps asked for theirs)
        if let Some((ox, oy)) = self.world.main_origin() {
            let eye = self.camera.position;
            let here = (f64::from(ox) + f64::from(eye.x), f64::from(oy) + f64::from(eye.y));
            let reach = distance.unwrap_or_default().max(self.scene.draw_distance);
            far.let_surveys_go(here, reach, std::time::Instant::now());
        }
        FarOut {
            frame,
            survey,
            surveying: true,
        }
    }
}

/// The square of a place (global metres).
fn square_at(g: (f64, f64)) -> Option<far_terrain::survey::Place> {
    use far_terrain::survey::SQUARE;
    let (cx, cy) = ((g.0 / 256.0).floor(), (g.1 / 256.0).floor());
    let (sx, sy) = (
        (((g.0 - cx * 256.0) / SQUARE as f64) as u32).min(3),
        (((g.1 - cy * 256.0) / SQUARE as f64) as u32).min(3),
    );
    (cx >= 0.0 && cy >= 0.0).then_some(((cx as u32, cy as u32), (sx, sy)))
}

/// The squares wholly within `reach` of `eye` (the main region's metres;
/// a square partly beyond it would have some of its objects loaded or not
/// as the user moves, and a print that changes with them). None before
/// the main region is known.
fn squares_in_reach(world: &World, eye: Vec3, reach: f32) -> Option<HashSet<far_terrain::survey::Place>> {
    use far_terrain::survey::SQUARE;
    let (ox, oy) = world.main_origin()?;
    let eye_g = (ox as f64 + eye.x as f64, oy as f64 + eye.y as f64);
    let steps = (reach / SQUARE).ceil() as i32 + 1;
    let mut places = HashSet::new();
    for dx in -steps..=steps {
        for dy in -steps..=steps {
            let g = (eye_g.0 + dx as f64 * SQUARE as f64, eye_g.1 + dy as f64 * SQUARE as f64);
            let Some(place @ ((cx, cy), (sx, sy))) = square_at(g) else {
                continue;
            };
            let (x0, y0) = (
                cx as f64 * 256.0 + sx as f64 * SQUARE as f64,
                cy as f64 * 256.0 + sy as f64 * SQUARE as f64,
            );
            let far = |lo: f64, eye: f64| (lo - eye).abs().max((lo + SQUARE as f64 - eye).abs());
            if far(x0, eye_g.0).hypot(far(y0, eye_g.1)) <= reach as f64 {
                places.insert(place);
            }
        }
    }
    Some(places)
}

/// The prints of `places` (`squares_in_reach`): their objects, but those
/// that move by themselves (physical, temporary, or moving now: a prim that
/// spins, `survey::in_print`) and the attachments
/// (`survey::object_print`: where each stands, its size, how it is turned
/// and its shape). A square with nothing on it has a print too:
/// what is removed counts. Never 0: 0 is a square kept with no print
/// (`FarTerrain::square_prints`), which an empty one is not. Only the
/// objects a picture can show: for the ground's (`floor` None), those that
/// reach under where it ends over the land they stand on; for a floor of
/// the sky's, those that reach into it. What is built in a skybox does not
/// picture the ground under it again. A floor's are one a layer, of the
/// objects that reach into each (`sky::Prints`): what has come of a floor
/// is what stands near the camera's height. The ground's is the first.
fn square_prints(
    world: &World,
    places: &HashSet<far_terrain::survey::Place>,
    floor: Option<far_terrain::sky::Floor>,
) -> HashMap<far_terrain::survey::Place, far_terrain::sky::Prints> {
    use crate::build::edits::FLAGS_USE_PHYSICS;
    use far_terrain::sky;
    use far_terrain::survey::{SQUARE, in_print, object_print, shape_print};
    let mut prints: HashMap<_, sky::Prints> = places.iter().map(|p| (*p, [0; sky::LAYERS])).collect();
    let Some((ox, oy)) = world.main_origin() else {
        return prints;
    };
    // (each square over its own region's water, as `Scene::survey`: a
    // lake's over a dam)
    let main_water = world.main_water_height();
    let waters: HashMap<far_terrain::Cell, f32> = places
        .iter()
        .map(|place| {
            let water = world
                .regions
                .get(&aurora_net::origin_to_handle(place.0.0 * 256, place.0.1 * 256))
                .and_then(|r| r.info.as_ref())
                .map_or(main_water, |i| i.water_height);
            (place.0, water)
        })
        .collect();
    // (the highest land loaded: the ground's picture ends over it at most)
    let highest = world
        .regions
        .values()
        .flat_map(|r| r.heightmap.heights.iter().copied())
        .filter(|h| h.is_finite())
        .fold(f32::MIN, f32::max);
    for (_, o) in world.objects.iter() {
        if o.pcode != aurora_prim::params::LL_PCODE_VOLUME || !in_print(o.update_flags, o.has_motion()) {
            continue;
        }
        let (mut local, mut z, mut turn) = (o.position, o.position.z, o.rotation);
        if o.parent_id != 0 {
            let Some(par) = world.objects.parent_of(o).and_then(|i| world.objects.get(i)) else {
                continue;
            };
            // (under a root that moves it moves too, and is not pictured)
            if par.is_avatar() || par.parent_id != 0 || par.update_flags & FLAGS_USE_PHYSICS != 0 || par.has_motion() {
                continue;
            }
            local = par.position + par.rotation * o.position;
            z = local.z;
            turn = par.rotation * o.rotation;
        }
        let Some(off) = world.region_offset(o.key.region) else {
            continue;
        };
        let g = (ox as f64 + (off.x + local.x) as f64, oy as f64 + (off.y + local.y) as f64);
        // in every square it reaches over, not only its centre's: a roof
        // overhanging the next square is in that square's picture too
        // (`Scene::survey` takes objects by their bounds)
        let reach = f64::from(o.scale.length() * 0.5).min(MAX_REACH);
        let at = off + local;
        let (low, high) = (z - reach as f32, z + reach as f32);
        // the layers it shows in, over a square whose water is at `water`
        let layers_over = |water: f32| {
            let centre_top = sky::ground_top(water, world.ground_height(at));
            // (the land under all of it, where its centre's does not settle
            // whether a picture shows it, `sky::print_bound`: read every
            // 8 m, wider under what reaches past 128 m)
            let under = |pick: fn(f32, f32) -> f32| {
                let steps = ((reach / 8.0).ceil() as i32).clamp(1, 16);
                let d = reach as f32 / steps as f32;
                (-steps..=steps)
                    .flat_map(|sy| (-steps..=steps).map(move |sx| Vec3::new(sx as f32 * d, sy as f32 * d, 0.0)))
                    .map(|by| sky::ground_top(water, world.ground_height(at + by)))
                    .fold(centre_top, pick)
            };
            let ground_top = match sky::print_bound(floor, low, centre_top, sky::ground_top(water, Some(highest))) {
                sky::Under::Centre => centre_top,
                sky::Under::Highest => under(f32::max),
                sky::Under::Lowest => under(f32::min),
            };
            sky::layers_shown(floor, (low, high), ground_top)
        };
        // (worked out for the squares asked only, once a water height:
        // nearly always the same for all of them)
        let mut shown: Option<(f32, u8)> = None;
        let mut print = None;
        let span = |c: f64| ((c - reach) / SQUARE as f64).floor() as i64..=((c + reach) / SQUARE as f64).floor() as i64;
        for gy in span(g.1) {
            for gx in span(g.0) {
                let Some(place) = global_square(gx, gy) else {
                    continue;
                };
                let Some(sums) = prints.get_mut(&place) else {
                    continue;
                };
                let water = waters.get(&place.0).copied().unwrap_or(main_water);
                let layers = match shown {
                    Some((of, layers)) if of.to_bits() == water.to_bits() => layers,
                    _ => {
                        let layers = layers_over(water);
                        shown = Some((water, layers));
                        layers
                    }
                };
                if layers == 0 {
                    continue;
                }
                let print = *print.get_or_insert_with(|| object_print(g, z, o.scale.to_array(), turn.to_array(), shape_print(&o.volume)));
                for (k, sum) in sums.iter_mut().enumerate() {
                    if layers & 1 << k != 0 {
                        *sum = sum.wrapping_add(print);
                    }
                }
            }
        }
    }
    // (0 is "not known": a square seen empty has a print of its own, so a
    // building rezzed there later is a change)
    for print in prints.values_mut().flatten() {
        *print = (*print).max(1);
    }
    prints
}

/// `square_prints` of the ground's pictures.
fn ground_prints(world: &World, places: &HashSet<far_terrain::survey::Place>) -> HashMap<far_terrain::survey::Place, u64> {
    square_prints(world, places, None)
        .into_iter()
        .map(|(place, print)| (place, print[0]))
        .collect()
}

/// How far past its centre an object's print reaches (m): the grid's
/// largest prims, without looping over hundreds of squares for a stray one.
const MAX_REACH: f64 = 256.0;

/// The square of the grid at a square index from the grid's corner.
fn global_square(gx: i64, gy: i64) -> Option<far_terrain::survey::Place> {
    use far_terrain::survey::SQUARES;
    let (gx, gy) = (u32::try_from(gx).ok()?, u32::try_from(gy).ok()?);
    Some(((gx / SQUARES, gy / SQUARES), (gx % SQUARES, gy % SQUARES)))
}

/// What the far terrain gives a frame (`App::far_terrain_frame`).
#[derive(Default)]
pub(super) struct FarOut {
    pub frame: Option<aurora_render::far_terrain::FarFrame>,
    pub survey: Option<std::sync::Arc<aurora_render::far_survey::Survey>>,
    pub surveying: bool,
}

/// The maps' own pictures: the surveys of the cells they asked for, and the
/// newer ones of those they show.
fn feed_map_surveys(far: &mut far_terrain::FarTerrain, maps: &mut crate::ui::map_surveys::MapSurveys) {
    if !maps.on() {
        return;
    }
    for cell in maps.take_wanted().into_iter().chain(maps.shown_cells()) {
        if let Some(survey) = far.survey_of(cell) {
            maps.put(cell, survey);
        }
    }
    for (cell, floor) in maps.take_sky_wanted() {
        if let Some(Some(sky)) = far.sky.of(cell) {
            maps.put_sky((cell, floor), sky);
        }
    }
}

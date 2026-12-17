//! Far terrain's place in the frame (far_terrain/): whether it is drawn, and
//! what it needs to know.

use super::*;
use crate::far_terrain::objects::{Limits, Step};
use crate::far_terrain::{self, Input};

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

    /// The Saved regions window: the list of the grid we are on, and each
    /// region forgotten taken from the far terrain and the map's tint at once.
    pub(super) fn far_regions_window(&mut self, ctx: &egui::Context, p: &crate::theme::Palette) {
        if !self.panels.far_regions {
            return;
        }
        let place = self.far_grid().filter(|_| self.in_world());
        if let Some(grid) = &place {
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
            place.as_deref(),
            restricted,
        );
        self.panels.far_regions = open;
        for cell in forgot {
            if let Some(far) = &mut self.far_terrain {
                far.forget(cell);
            }
            log::info!("far terrain: saved region {cell:?} forgotten");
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

    /// The ground under the clouds around `camera_m` (metres on
    /// the grid; world/cloud_ground.rs), made again when the camera moves a
    /// texel or every few seconds for the heights that come. The regions the
    /// viewer is connected to give their land; far terrain, while it is on,
    /// the map's regions and the heights kept of those visited.
    pub(super) fn make_cloud_ground(&mut self, camera_m: [f64; 2]) {
        use crate::world::cloud_ground::{self, Known, Sample};
        let centre = cloud_ground::centre_for(camera_m, self.world.cloud_ground.as_ref().map(|g| g.centre_m));
        let due = self.world.cloud_ground.as_ref().is_none_or(|g| g.centre_m != centre)
            || self
                .world
                .cloud_ground_made
                .is_none_or(|t| t.elapsed().as_secs_f32() > cloud_ground::EVERY_S);
        if !due {
            return;
        }
        self.world.cloud_ground_made = Some(std::time::Instant::now());
        let regions = &self.world.regions;
        let far = self.far_terrain.as_deref().and_then(|f| f.cloud_cells());
        let mut made = cloud_ground::build(centre, 0, |x, y| {
            if x < 0.0 || y < 0.0 {
                return Sample::Unknown;
            }
            let cell = ((x / 256.0) as u32, (y / 256.0) as u32);
            let (lx, ly) = ((x - f64::from(cell.0) * 256.0) as f32, (y - f64::from(cell.1) * 256.0) as f32);
            let handle = ((u64::from(cell.0) * 256) << 32) | (u64::from(cell.1) * 256);
            if let Some(r) = regions
                .get(&handle)
                .filter(|r| r.heightmap.size_x == 256 && r.heightmap.patch_received.iter().all(|p| *p))
            {
                let water = r.info.as_ref().map_or(20.0, |i| i.water_height);
                return Sample::Ground {
                    height: r.heightmap.sample(lx, ly),
                    water,
                };
            }
            let distance = ((x - camera_m[0]).hypot(y - camera_m[1])) as f32;
            match far.as_ref().map(|f| f.known(cell, distance)) {
                Some(Known::Sea) => Sample::Sea,
                Some(Known::Land(h)) => Sample::Ground {
                    height: h.between(lx, ly),
                    water: h.water,
                },
                Some(Known::Unknown) | None => Sample::Unknown,
            }
        });
        // (a new revision only when it changed: the texture is written then;
        // counted for the whole run, so that a relog's world never repeats
        // one the renderer has)
        if self
            .world
            .cloud_ground
            .as_ref()
            .is_none_or(|g| g.texels != made.texels || g.centre_m != made.centre_m)
        {
            made.revision = cloud_ground::next_revision();
            self.world.cloud_ground = Some(std::sync::Arc::new(made));
        }
    }

    /// This frame's far terrain, None while it is off or hidden. `studio`:
    /// the avatar studio's stage, which has no world around.
    pub(super) fn far_terrain_frame(&mut self, renderer: &Renderer, studio: bool) -> Option<aurora_render::far_terrain::FarFrame> {
        let distance = far_terrain::wanted(&self.settings).filter(|_| self.in_world());
        let Some(distance) = distance else {
            self.scene.set_void_water(None);
            if self.far_terrain.take().is_some() {
                log::info!("far terrain off");
            }
            return None;
        };
        // the map's pictures show the places around: under RLVa's rules for
        // the world map and the minimap (Aurora's own: nothing to compare
        // with in Firestorm, the strictest of the two)
        let hidden = studio || self.settings.debug.hidden_types.terrain || !crate::ui::minimap::header_image_shown(&self.world);
        if hidden {
            self.scene.set_void_water(None);
            return None;
        }
        // (as the map's own tiles: `map_tiles.configure`)
        let grid = self.far_grid();
        let objects_lead = self.far_objects_lead(renderer.gpu_culling());
        let far = self.far_terrain.get_or_insert_with(|| {
            log::info!("far terrain on: {distance:.0} m");
            let mut far = far_terrain::FarTerrain::new((!self.demo).then(crate::settings::asset_cache_dir));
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
        if !self.demo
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
        // (on OpenSim, once the region has said which grid it is on)
        let said = (!self.demo && self.settings.grid == crate::settings::GridChoice::Custom).then(|| far_terrain::GridSaid {
            features: self.world.main().is_some_and(|r| r.features_known),
            named: self.world.opensim_extras().is_some_and(|e| !e.grid_url.is_empty()),
            named_before: self.world.grid_named,
        });
        let keep = far_terrain::grid_sure(said);
        let mut frame = far.update(
            &mut self.world,
            &Input {
                eye: self.camera.position,
                distance,
                draw_distance: self.scene.draw_distance,
                radius: self.settings.planet_radius(),
                grid: grid.as_deref(),
                keep,
                survey: whole && keep && (self.demo || grid.is_some()),
                quiet,
                limits,
                dt: self.prev_dt,
                objects_lead,
                objects: far_terrain::objects_wanted(&self.settings) || crate::demo::far_terrain::scenario().is_some_and(|s| s.objects),
            },
        );
        // the void water at the area's sea level, as the far land
        self.scene.set_void_water(Some(far.sea()));
        // (no look while something is not drawn or not loaded: the objects
        // it leaves out would be taken for removed and dropped)
        if whole && let Some(cell) = far.take_look() {
            match self.scene.far_look(&self.world, cell, self.camera.position) {
                Some(look) => far.look_next(look),
                None => far.look_lost(cell),
            }
        }
        if whole && let Some(mut look) = far.look_on() {
            match self.scene.far_objects(&self.world, renderer, &mut look, far.look_time()) {
                Step::More => far.look_next(look),
                Step::Lost => far.look_lost(look.cell),
                Step::Done => {
                    let eye = self.camera.position - far_terrain::objects::corner(look.cell, look.origin);
                    far.looked(look.cell, look.done(eye));
                }
            }
        }
        if let Some(frame) = &mut frame
            && let Some((tag, place, reply)) = far.take_survey()
        {
            frame.survey = self.scene.survey(&self.world, place, tag, reply).map(std::sync::Arc::new);
        }
        frame
    }
}

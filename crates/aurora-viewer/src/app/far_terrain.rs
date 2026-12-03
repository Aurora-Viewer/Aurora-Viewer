//! Far terrain's place in the frame (far_terrain/): whether it is drawn, and
//! what it needs to know.

use super::*;
use crate::far_terrain::{self, Input};

impl App {
    /// This frame's far terrain, None while it is off or hidden. `studio`:
    /// the avatar studio's stage, which has no world around.
    pub(super) fn far_terrain_frame(&mut self, renderer: &Renderer, studio: bool) -> Option<aurora_render::far_terrain::FarFrame> {
        let distance = far_terrain::wanted(&self.settings).filter(|_| self.in_world());
        let Some(distance) = distance else {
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
            return None;
        }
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
        // (as the map's own tiles: `map_tiles.configure`)
        let grid = match self.settings.grid {
            _ if self.demo => None,
            crate::settings::GridChoice::SecondLife => Some("agni".to_owned()),
            crate::settings::GridChoice::SecondLifeBeta => Some("aditi".to_owned()),
            crate::settings::GridChoice::Custom => crate::grids::current(&self.settings, self.world.opensim_extras()),
        };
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
        // (nothing left to build around, and all of the world drawn)
        let stats = &self.scene.stats;
        let quiet = stats.geom_pending == 0 && stats.sync_backlog == 0 && stats.jobs < 8;
        let whole = self.settings.debug.hidden_types == Default::default() && !self.world.photo_isolation.applied();
        let mut frame = far.update(
            &mut self.world,
            &Input {
                eye: self.camera.position,
                distance,
                draw_distance: self.scene.draw_distance,
                radius: self.settings.planet_radius(),
                grid: grid.as_deref(),
                survey: whole && (self.demo || grid.is_some()),
                quiet,
                objects: far_terrain::objects_wanted(&self.settings) || crate::demo::far_terrain::scenario().is_some_and(|s| s.objects),
            },
        );
        if let Some(cell) = far.take_look()
            && let Some(found) = self.scene.far_objects(&self.world, renderer, cell, self.camera.position)
        {
            far.looked(cell, found);
        }
        if let Some(frame) = &mut frame
            && let Some((tag, place, reply)) = far.take_survey()
        {
            frame.survey = self.scene.survey(&self.world, place, tag, reply).map(std::sync::Arc::new);
        }
        frame
    }
}

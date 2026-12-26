//! Between two sessions: the login screen gives the card back what the last
//! place left on it.
//!
//! What nothing uses any more leaves as the frames of a world pass, and none
//! passes there: the meshes and the textures stayed for as long as the login
//! screen did. A card of 2 GB entered its next place past the driver's budget,
//! with 1.2 GB of meshes that nothing would show again: the textures there were
//! drawn at a twelfth of their size, and the memory that went back at last held
//! frames for a third of a second.

use super::*;
use std::time::Duration;

/// A card with room for all that was shown keeps its meshes this long, for a
/// login back to the same place. (Its textures stay as long as in a world.)
const KEPT: Duration = Duration::from_secs(120);

impl Scene {
    /// A session ends, its objects released. A logout comes here twice, when
    /// it is asked for and when the grid has answered: what was short the first
    /// time no longer looks it the second, and the sooner of the two holds.
    pub(super) fn begin_rest(&mut self, now: Instant) {
        // (under a pressure of the meshes too: the first frames of the next
        // login would let them go, `IdleGeometry::pop_due`)
        let short = self.textures.short() || self.geometry_pressure > 0;
        let leave = if short { now } else { now + KEPT };
        if self.meshes_leave.is_some_and(|at| at <= leave) {
            return;
        }
        self.meshes_leave = Some(leave);
        log::info!(
            "login screen: the {} meshes of the last place leave {}",
            self.geoms.len(),
            if short { "now" } else { "in two minutes" }
        );
    }

    /// A frame that shows no world. Before a first session there is nothing to
    /// give back, and nothing is done.
    pub(crate) fn rest(&mut self, renderer: &mut Renderer, texture_budget: u64) {
        let Some(from) = self.meshes_leave else { return };
        self.textures.maintain(renderer, &self.jobs, texture_budget);
        if self.rests(from, Instant::now()) {
            self.geom_gc(renderer);
        }
    }

    /// A frame that shows a world: the rest is over.
    pub(super) fn world_frame(&mut self) {
        self.meshes_leave = None;
        self.frame = self.frame.wrapping_add(1);
    }

    /// The meshes count their time in frames, which only a world has
    /// (`world_frame`): this is one too, once they may leave.
    fn rests(&mut self, from: Instant, now: Instant) -> bool {
        let leave = now >= from;
        self.frame = self.frame.wrapping_add(u32::from(leave));
        leave
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FRAME: Duration = Duration::from_micros(16_667);

    /// A scene that ends its session after `count` meshes were shown, under
    /// this pressure (`Scene::geometry_pressure`).
    fn left(count: u64, pressure: u8, now: Instant) -> Scene {
        let mut scene = Scene::new(Default::default(), Arc::new(AvatarLibrary::load()));
        scene.geometry_pressure = pressure;
        for hash in 0..count {
            let key = GeomKey::Prim { hash, lod: 2 };
            let face = MeshAlloc {
                vertex_offset: hash as u32 * 4000,
                vertex_count: 4000,
                index_offset: hash as u32 * 6000,
                index_count: 6000,
            };
            let geom = GpuGeom {
                faces: vec![Some(face)],
                min: Vec3::ZERO,
                max: Vec3::ONE,
                joint_bounds: vec![],
                pick_faces: vec![],
            };
            scene.geom_insert(key, GeomState::Ready(Arc::new(geom)));
            scene.geom_ref(key);
        }
        // (one that never came)
        scene.geom_insert(GeomKey::Prim { hash: count, lod: 2 }, GeomState::Failed);
        scene.frame += 1000;
        for hash in 0..count {
            scene.geom_unref(GeomKey::Prim { hash, lod: 2 });
        }
        scene.begin_rest(now);
        scene
    }

    /// Frames of the login screen, from `from` on, for that long. The meshes
    /// given back by the busiest of them, and by them all.
    fn login_screen(scene: &mut Scene, from: Instant, long: Duration) -> (usize, usize) {
        let (mut most, mut all) = (0, 0);
        for n in 0..(long.as_micros() / FRAME.as_micros()) as u32 {
            let mut freed = 0;
            if scene.rests(scene.meshes_leave.unwrap(), from + n * FRAME) {
                scene.collect_unused_geometry(|_| freed += 1);
            }
            most = most.max(freed);
            all += freed;
        }
        (most, all)
    }

    /// 1.2 GB of meshes, on the card where this was seen.
    #[test]
    fn a_card_that_was_short_has_its_memory_back_within_seconds() {
        for pressure in [1, 2] {
            let start = Instant::now();
            let mut scene = left(4000, pressure, start);
            let (most, all) = login_screen(&mut scene, start, Duration::from_secs(5));
            assert_eq!(all, 4000, "pressure {pressure}");
            assert!(most <= GEOM_FREED_PER_FRAME, "{most} in one frame");
            login_screen(&mut scene, start, Duration::from_secs(10));
            assert!(scene.geoms.is_empty(), "what never came goes too");
        }
    }

    #[test]
    fn a_card_with_room_keeps_its_meshes_for_a_quick_return() {
        let start = Instant::now();
        let mut scene = left(1000, 0, start);
        let frame = scene.frame;
        let quick = login_screen(&mut scene, start, KEPT);
        assert_eq!(quick, (0, 0));
        assert_eq!(scene.frame, frame, "their time has not begun to run");
        let (most, all) = login_screen(&mut scene, start + KEPT, Duration::from_secs(12));
        assert_eq!(all, 1000);
        assert!(most <= GEOM_FREED_PER_FRAME, "{most} in one frame");
        assert!(scene.geoms.is_empty());
    }

    /// The card was short for the textures alone: its meshes are in their way
    /// at the next login.
    #[test]
    fn a_card_short_for_its_textures_keeps_no_meshes_either() {
        let start = Instant::now();
        let mut scene = left(10, 0, start);
        assert_eq!(scene.meshes_leave, Some(start + KEPT));
        // (logged out from behind, a card with room is not short)
        scene.textures.set_short(false, true);
        scene.begin_rest(start);
        assert_eq!(scene.meshes_leave, Some(start + KEPT));
        let shortages: [fn(&mut TextureStreamer); 3] = [|t| t.set_short(true, false), |t| t.set_short(true, true), |t| t.crowd_behind()];
        for shortage in shortages {
            scene.meshes_leave = None;
            shortage(&mut scene.textures);
            scene.begin_rest(start);
            assert_eq!(scene.meshes_leave, Some(start));
        }
    }

    /// The grid's answer to a logout, a moment after it was asked for, ends the
    /// session again.
    #[test]
    fn a_logout_that_ends_twice_keeps_the_sooner_time() {
        let start = Instant::now();
        let mut scene = left(10, 0, start);
        scene.begin_rest(start + FRAME);
        assert_eq!(scene.meshes_leave, Some(start + KEPT), "a card with room");
        // the next place is short, and its textures are gone the second time
        scene.world_frame();
        assert_eq!(scene.meshes_leave, None);
        scene.textures.set_short(true, false);
        scene.begin_rest(start);
        scene.textures.set_short(false, false);
        scene.begin_rest(start + FRAME);
        assert_eq!(scene.meshes_leave, Some(start), "a card that was short");
        // and the one after it is not
        scene.world_frame();
        scene.begin_rest(start + FRAME);
        assert_eq!(scene.meshes_leave, Some(start + FRAME + KEPT));
    }
}

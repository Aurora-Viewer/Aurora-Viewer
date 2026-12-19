//! Adaptive geometry follows the viewer's texture memory readings so a
//! second driver query or an independent pressure loop is not needed.
//! LLVOVolume::calcLOD uses the wearer's extents for rigged attachments
//! in the Second Life viewer, Firestorm and Alchemy. Keep that common
//! distance and the ordinary extent for the entire outfit, even on modest cards.

use super::{Renderer, Scene, World, list_index};
use std::time::{Duration, Instant};

fn pressure(enabled: bool, modest: bool, guarding: bool) -> u8 {
    match (enabled, modest, guarding) {
        (true, _, true) => 2,
        (true, true, _) => 1,
        _ => 0,
    }
}

/// Texture uploads can briefly take the reading back below the limit
/// between two batches. On modest hardware wait for a stable recovery
/// before rebuilding distant outfits. Opting out always takes effect now.
fn stable_pressure(level: u8, until: &mut Option<Instant>, now: Instant) -> u8 {
    match level {
        2 => *until = Some(now + Duration::from_secs(3)),
        1 if until.is_some_and(|end| now < end) => return 2,
        _ => *until = None,
    }
    level
}

/// Keep a border for fast movement and large objects straddling the
/// far clip. Both the sync plan and the camera's event queue use it.
pub(super) fn far_edge(draw_distance: f32, radius: f32) -> f32 {
    draw_distance + 8.0 + 2.0 * radius
}

/// An explicit camera target asks for the original mesh, even on a tiny
/// rigid accessory. Distance zero selects the highest level, gives the
/// request close-up priority and leaves the inspector's override in charge.
pub(super) fn outfit_distance(distance: f32, focused: bool) -> f32 {
    if focused { 0.0 } else { distance }
}

/// When the arena is competing with texture pages, do not spend the
/// highest level on distant clothes still behind a logo or a small card.
/// A full wearer, a close-up and an explicit camera target keep the
/// normal choice. A target's effective distance is zero.
pub(super) fn preview_only(pressure: u8, own: bool, state: u32, distance: f32, fov_y: f32) -> bool {
    pressure >= 2 && !own && state & super::avatar_state::FULL == 0 && super::worn_seen(distance, fov_y) >= 4.0
}

impl Scene {
    /// Camera focus can change while both the eye and the wearer are still.
    /// Revisit the old and new outfits without waiting for the rotating
    /// checks of attachments positioned by the GPU.
    fn focus_outfit(&mut self, focus: Option<usize>) {
        let old = self.impostors.focus;
        if old == focus {
            return;
        }
        self.impostors.focus = focus;
        for (idx, _) in self.list_index.with(list_index::AVATAR_PART) {
            let owner = self.gpu[idx].owner_avatar;
            if owner.is_some() && (owner == old || owner == focus) {
                self.sets.dirty.insert(idx);
            }
        }
    }

    pub(crate) fn set_geometry_policy(
        &mut self,
        renderer: &mut Renderer,
        world: &World,
        adaptive: bool,
        modest: bool,
        focus: Option<usize>,
    ) {
        let next = pressure(
            adaptive && !self.textures.full_resolution && self.held_at.is_none(),
            modest,
            self.textures.guarding_memory(),
        );
        let next = stable_pressure(next, &mut self.geometry_guard_until, Instant::now());
        let wearer = focus.filter(|_| next > 0).and_then(|idx| Self::wearer_avatar(world, idx));
        self.focus_outfit(wearer.map(|(_, idx)| idx));
        if next != self.geometry_pressure || (next > 0 && self.geometry_watch_distance != self.draw_distance) {
            self.sets.lod.invalidate();
        }
        self.geometry_watch_distance = self.draw_distance;
        if self.geometry_pressure != next {
            log::info!(
                "geometry policy: pressure={next} arena_mb={} draw_distance={:.0}",
                renderer.geometry.bytes() >> 20,
                self.draw_distance
            );
            self.geometry_pressure = next;
        }
        renderer.geometry.set_pressure(next);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::{lod_for, sync_plan::AVATAR_LOD_RADIUS};

    #[test]
    fn small_cards_start_early_and_any_adaptive_card_can_react() {
        assert_eq!(pressure(false, true, true), 0);
        assert_eq!(pressure(true, false, false), 0);
        assert_eq!(pressure(true, true, false), 1);
        assert_eq!(pressure(true, false, true), 2);
        assert_eq!(pressure(true, true, true), 2);
    }

    #[test]
    fn recovery_needs_three_stable_seconds_but_disabling_is_immediate() {
        let start = Instant::now();
        let mut until = None;
        let mut step = |at, level| stable_pressure(level, &mut until, start + Duration::from_secs(at));
        assert_eq!(step(0, 1), 1);
        assert_eq!(step(1, 2), 2);
        assert_eq!(step(2, 1), 2);
        assert_eq!(step(3, 2), 2);
        assert_eq!(step(5, 1), 2);
        assert_eq!(step(6, 1), 1);
        assert_eq!(step(7, 2), 2);
        assert_eq!(step(7, 0), 0);
        assert_eq!(step(8, 1), 1);
    }

    #[test]
    fn a_slow_mesh_survives_collection_until_its_last_request_is_withdrawn() {
        use crate::scene::{GEOM_KEEP_FRAMES, GeomKey, GeomState};
        let (_, mut scene, _, _) = crate::scene::picking::tests::scene_with_two_objects();
        let idx = scene.gpu.len();
        scene.gpu.resize_with(idx + 2, Default::default);
        let id = uuid::Uuid::from_u128(41);
        let key = GeomKey::Mesh { id, lod: 2, alt: 0 };
        scene.meshes.want_variant(id, 2, 0);
        scene.geom_insert(key, GeomState::Pending);
        scene.update_mesh_demand(idx, Some(key), None);
        scene.update_mesh_demand(idx + 1, None, Some(key));
        scene.update_mesh_demand(idx, None, None);
        scene.cancel_superseded_meshes();
        for _ in 0..2 {
            scene.frame += GEOM_KEEP_FRAMES + 1;
            scene.collect_unused_geometry(|_| panic!("no ranges were allocated"));
            assert!(scene.geoms.contains_key(&key));
            assert!(scene.meshes.level_pending(&key));
        }
        scene.update_mesh_demand(idx + 1, None, None);
        scene.cancel_superseded_meshes();
        assert!(!scene.geoms.contains_key(&key));
        assert!(!scene.meshes.level_pending(&key));
    }

    #[test]
    fn an_outfit_keeps_its_extent_and_focus_brings_even_a_rigid_accessory_to_high() {
        let fov = 60_f32.to_radians();
        let at = |radius, distance, focused| lod_for(radius, outfit_distance(distance, focused), 1.125, fov);
        assert_eq!(at(AVATAR_LOD_RADIUS, 8.0, false), 3);
        assert!(at(AVATAR_LOD_RADIUS, 24.0, false) < 3);
        assert_eq!(at(AVATAR_LOD_RADIUS, 24.0, true), 3);
        assert!(at(0.05, 8.0, false) < 3);
        assert_eq!(at(0.05, 8.0, true), 3);
    }

    #[test]
    fn only_distant_outfits_behind_a_card_or_logo_use_a_preview_under_pressure() {
        use super::super::avatar_state::{FULL, LOADING};
        let fov = 60_f32.to_radians();
        for state in [0, LOADING] {
            assert!(preview_only(2, false, state, 8.0, fov));
            assert!(!preview_only(1, false, state, 8.0, fov));
            assert!(!preview_only(0, false, state, 8.0, fov));
            assert!(!preview_only(2, true, state, 8.0, fov));
            assert!(!preview_only(2, false, state | FULL, 8.0, fov));
            assert!(!preview_only(2, false, state, 8.0, fov / 3.0));
            assert!(!preview_only(2, false, state, outfit_distance(24.0, true), fov));
        }
    }

    #[test]
    fn changing_focus_rechecks_both_outfits_but_not_the_rest_of_the_crowd() {
        let (_, mut scene, _, _) = crate::scene::picking::tests::scene_with_two_objects();
        let start = scene.gpu.len();
        scene.gpu.resize_with(start + 6, Default::default);
        for i in 0..3 {
            let idx = start + i + 3;
            scene.gpu[idx].owner_avatar = Some(start + i);
            scene.list_index.set(idx, &scene.gpu[idx]);
        }
        scene.focus_outfit(Some(start));
        assert!(scene.sets.dirty.contains(start + 3));
        scene.sets.dirty.take();
        scene.focus_outfit(Some(start));
        assert!(!scene.sets.dirty.contains(start + 3));
        scene.focus_outfit(Some(start + 1));
        assert!(scene.sets.dirty.contains(start + 3));
        assert!(scene.sets.dirty.contains(start + 4));
        assert!(!scene.sets.dirty.contains(start + 5));
        scene.sets.dirty.take();
        scene.focus_outfit(None);
        assert!(scene.sets.dirty.contains(start + 4));
        assert!(!scene.sets.dirty.contains(start + 3));
    }

    #[test]
    fn edge_leaves_room_for_the_entire_object() {
        assert_eq!(far_edge(64.0, 12.0), 96.0);
    }
}

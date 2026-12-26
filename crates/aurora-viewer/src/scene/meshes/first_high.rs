//! A first view of a dense mesh can use its cached light version.
//! Slot zero stays reserved for the upload. A cache miss finishes that
//! original in the same worker, with no second trip through the queue.

use super::{GeomKey, HIGH_BANDS, MADE_NONE, MADE_UPLOADED, MeshEntry, MeshStreamer, Ordering, Plan, Uuid, planned};
use crate::scene::{GeomState, MeshNeed, Scene, sync_plan};

/// Requests can precede the header containing the skin. Remember what
/// each kind would need. A zero from a nearby user, a HUD, inspection
/// or foot support always wins.
#[derive(Clone, Copy, Default)]
pub(in crate::scene) struct HighView {
    pub object: u8,
    pub worn: u8,
}

impl MeshEntry {
    pub(super) fn prefer(&mut self, view: HighView) {
        self.first_view = Some(match self.first_view {
            Some(old) => HighView {
                object: old.object.min(view.object),
                worn: old.worn.min(view.worn),
            },
            None => view,
        });
    }

    fn preferred_high(&self) -> u8 {
        let view = self.first_view.unwrap_or_default();
        if self.skin.is_some() { view.worn } else { view.object }
    }

    /// Avoid extra reads on a cold download, an imported file, a
    /// lower level or a subsequent request for the original.
    pub(super) fn initial_high(&self, code: u8) -> u8 {
        if code != 3 || !self.after_load || self.plain || self.skin_bad || !(self.high_cached || self.local) || self.made(3, 0) != MADE_NONE
        {
            return 0;
        }
        let band = self.preferred_high();
        if (1..=HIGH_BANDS).contains(&band)
            && self.header.as_ref().is_some_and(|h| {
                h.actual_lod(3).is_some_and(|actual| {
                    self.face_count.is_some_and(|(lod, n)| lod == actual && (1..=255).contains(&n))
                        && planned(3, actual, h).0 == Plan::Lighten
                })
            })
        {
            band
        } else {
            0
        }
    }
}

impl MeshStreamer {
    pub(in crate::scene) fn need_for_view(&mut self, id: Uuid, lod: u8, alt: u8, need: MeshNeed) {
        if lod == 3
            && alt == 0
            && self.after_load
            && let Some(e) = self.entries.get_mut(&id)
            && !e.plain
            && e.made(3, 0) == MADE_NONE
        {
            e.prefer(need.high);
        }
        self.need(id, need.px, need.own);
    }

    /// Check the build token of the request, and account for the
    /// actual level prepared. Its original stays available on demand.
    fn finish_cached_high(&mut self, id: Uuid, band: u8, build: u64) -> Option<bool> {
        if !(1..=HIGH_BANDS).contains(&band) || !self.on_geometry_done(&id, 3, 0, build) {
            return None;
        }
        let entry = self.entries.get(&id)?;
        let needs_original = entry.preferred_high() < band;
        entry.made[super::made_slot(3, 0)].store(MADE_UPLOADED, Ordering::Relaxed);
        self.record_prepared(&id, 3, band);
        self.rebuilds.cached_first += 1;
        Some(needs_original)
    }
}

impl Scene {
    pub(in crate::scene) fn accept_cached_high(&mut self, id: Uuid, band: u8, build: u64) -> Option<GeomKey> {
        let original = GeomKey::Mesh { id, lod: 3, alt: 0 };
        let light = GeomKey::Mesh { id, lod: 3, alt: band };
        let needs_original = self.meshes.finish_cached_high(id, band, build)?;
        let entry = self.geoms.get(&original)?;
        if !matches!(entry.state, GeomState::Pending) {
            return None;
        }
        // A pin or a new close-up may have arrived during the read.
        // Leave that request intact. Never put reduced geometry in
        // the original's slot, even transiently.
        if entry.refs > 0 || needs_original || !self.lod_lighten {
            self.meshes.want_variant(id, 3, 0);
        } else {
            self.geoms.remove(&original);
            self.geom_pending = self.geom_pending.saturating_sub(1);
            self.sets.geometry_changed(sync_plan::wait_token(&original));
        }
        if self.geoms.contains_key(&light) {
            return None;
        }
        self.geom_insert(light, GeomState::Pending);
        Some(light)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::avatar::AvatarLibrary;
    use std::sync::Arc;

    #[test]
    fn only_a_cached_first_view_may_replace_the_upload_job() {
        let (asset, _) = crate::demo::lod_repair::asset(true).unwrap();
        let header = aurora_assets::parse_mesh_header(&asset).unwrap();
        let mut e = MeshEntry {
            after_load: true,
            header: Some(header),
            ..Default::default()
        };
        e.prefer(HighView { object: 2, worn: 3 });
        assert_eq!(e.initial_high(3), 0);
        e.high_cached = true;
        assert_eq!(e.initial_high(3), 0);
        e.face_count = Some((3, 0));
        assert_eq!(e.initial_high(3), 0);
        e.face_count = Some((2, 1));
        assert_eq!(e.initial_high(3), 0);
        e.face_count = Some((3, 1));
        assert_eq!(e.initial_high(3), 2);
        for code in [0, 1, 2, 7, 11, 15] {
            assert_eq!(e.initial_high(code), 0);
        }
        e.skin = Some(Arc::default());
        assert_eq!(e.initial_high(3), 3);
        e.prefer(HighView { object: 3, worn: 1 });
        assert_eq!(e.initial_high(3), 1);
        e.after_load = false;
        assert_eq!(e.initial_high(3), 0);
        e.after_load = true;
        e.plain = true;
        assert_eq!(e.initial_high(3), 0);
        e.plain = false;
        e.prefer(HighView::default());
        assert_eq!(e.initial_high(3), 0);
    }

    #[test]
    fn a_warm_level_has_its_own_slot_and_zoom_still_asks_for_the_original() {
        let mut scene = Scene::new(Default::default(), Arc::new(AvatarLibrary::load()));
        scene.lod_lighten = true;
        scene.meshes.after_load = true;
        for i in 1..=5 {
            let id = Uuid::from_u128(i);
            let original = GeomKey::Mesh { id, lod: 3, alt: 0 };
            let light = GeomKey::Mesh { id, lod: 3, alt: 2 };
            scene.geom_insert(original, GeomState::Pending);
            let build = scene.meshes.test_build(id, 3, 0);
            let need = |high| MeshNeed {
                px: 100.,
                own: false,
                high,
            };
            scene.meshes.need_for_view(id, 3, 0, need(HighView { object: 2, worn: 2 }));
            if i == 2 {
                scene.meshes.need_for_view(id, 3, 0, need(HighView::default()));
            }
            if i == 3 {
                scene.geom_ref(original);
            }
            if i == 4 {
                scene.meshes.want(id, 3);
            }
            if i == 5 {
                scene.meshes.need_for_view(id, 3, 0, need(HighView { object: 1, worn: 1 }));
            }
            let pending = scene.geom_pending;
            assert_eq!(scene.accept_cached_high(id, 2, build.wrapping_add(1)), None);
            assert_eq!(scene.geom_pending, pending);
            assert!(!scene.geoms.contains_key(&light));
            assert_eq!(scene.accept_cached_high(id, 2, build), Some(light));
            assert_eq!(scene.accept_cached_high(id, 2, build), None);
            assert_eq!(scene.geom_pending, pending + usize::from(i != 1));
            assert_eq!(scene.meshes.variant_wanted(&id, 3, 2), 2);
            assert_eq!(scene.meshes.variant_wanted(&id, 3, 0), 0);
            assert!(matches!(scene.geoms[&light].state, GeomState::Pending));
            assert_eq!(scene.geoms.contains_key(&original), i != 1);
            assert_eq!(scene.meshes.level_pending(&original), i != 1);
            if i == 1 {
                scene.meshes.want_variant(id, 3, 0);
                assert!(scene.meshes.level_pending(&original));
                assert_eq!(scene.meshes.entries[&id].initial_high(3), 0);
            }
        }
        assert_eq!(scene.meshes.rebuilds.cached_first, 5);
    }
}

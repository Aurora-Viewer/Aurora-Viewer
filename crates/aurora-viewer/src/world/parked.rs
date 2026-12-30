// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   [Firestorm] newview/llviewerobjectlist.cpp, newview/llviewerobjectlist.h,
//   newview/llworld.cpp, newview/llworld.h
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//   [Second Life viewer] newview/llviewerobject.cpp, newview/llvoavatar.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Regions out of reach.
//!
//! After a teleport, the simulator of the region left only closes its
//! circuit tens of seconds later (DisableSimulator, 50 s measured on Agni).
//! Until then Firestorm keeps the region and its objects
//! (process_disable_simulator -> LLWorld::removeRegion, llworld.cpp) and
//! simply does not walk a region that is not in view. Here every object in
//! the store costs the scene sync, the draw lists, the texture streaming and
//! the particles each frame wherever it is: a skybox ran at 320 frames a
//! second instead of 840 for those 50 s.
//!
//! The objects must be kept all the same: a simulator that has not closed
//! its circuit does not send again what it already sent. Back in the region
//! within those seconds, only the avatars and what they wear came anew.
//!
//! So the objects of a region out of reach of the agent's ([`reach_for`]:
//! twice the draw distance asked for, [`OUT_OF_REACH`] at most) are parked:
//! taken out of the store, which frees everything the scene held for them,
//! and kept here with the object events their region still sends. They
//! return as they were when the region is entered again or back in reach,
//! and go for good with the region (`RegionRemoved`). Its coarse locations
//! wait with them: the avatars there are not around either.

use super::World;
use super::objects::{ObjKey, Object};
use aurora_net::{NetEvent, RegionHandle, handle_to_origin};
use glam::Vec3;
use std::collections::HashSet;
use std::sync::Arc;
use uuid::Uuid;

/// Farther than this from the agent's region, nothing of a region can be
/// drawn. A following camera stays within the draw distance of the avatar
/// when constraints are on (`Camera::calc_camera_target`), and the view
/// draws that far again, so the reach is twice the largest draw distance.
/// A camera aimed at its own focus may stand farther on purpose (unlike
/// the Second Life viewer and Firestorm); parking still keys off the
/// agent's region, not that freer camera.
pub const OUT_OF_REACH: f64 = 2.0 * crate::settings::DRAW_DISTANCE_MAX as f64;

/// The reach for a draw distance: twice it (a following camera's offset
/// and the view), rounded up to 64 m so that a slider drag does not park
/// and unpark at every pixel, and never beyond [`OUT_OF_REACH`]. Regions
/// left behind while driving or flying are parked at that distance, not at
/// 2048 m: the store holds every object of the regions in between
/// otherwise (issues #4846 and #4712).
pub fn reach_for(draw_distance: f32) -> f64 {
    let d = f64::from(draw_distance.clamp(crate::settings::DRAW_DISTANCE_MIN, crate::settings::DRAW_DISTANCE_MAX));
    ((2.0 * d / 64.0).ceil() * 64.0).min(OUT_OF_REACH)
}

/// Metres between two regions, from their handles and sizes (0 when they
/// touch or overlap).
pub fn region_gap(a: (RegionHandle, (u32, u32)), b: (RegionHandle, (u32, u32))) -> f64 {
    let axis = |a0: u32, a_len: u32, b0: u32, b_len: u32| {
        let (a0, b0) = (f64::from(a0), f64::from(b0));
        (b0 - (a0 + f64::from(a_len))).max(a0 - (b0 + f64::from(b_len))).max(0.0)
    };
    let ((ax, ay), (bx, by)) = (handle_to_origin(a.0), handle_to_origin(b.0));
    axis(ax, a.1.0, bx, b.1.0).hypot(axis(ay, a.1.1, by, b.1.1))
}

/// What a parked region holds.
#[derive(Default)]
pub struct Parked {
    /// Its objects, in the order `ObjectStore::restore` takes them back.
    objects: Vec<Object>,
    /// Their GLTF material overrides.
    overrides: Vec<(ObjKey, Arc<[(u8, aurora_assets::material::PbrOverride)]>)>,
    /// Object events of the region received since, in order.
    events: Vec<NetEvent>,
    /// Its last coarse locations: the simulator left keeps sending them
    /// while the agent is its child, until it closes the region. Shown,
    /// they would keep the avatars there "around" (issue #1000).
    coarse: Option<Vec<(Uuid, Vec3)>>,
    /// How many lists it sent while parked.
    coarse_lists: usize,
    /// When it was parked: of two parked copies of an object (parked, then
    /// live in another region, parked again there), the later one is the
    /// object (`World::dying_with`).
    parked_at: Option<std::time::Instant>,
}

impl Parked {
    /// The ids of its objects: they die with the region
    /// (`World::stop_region_animation_sources`).
    pub(super) fn ids(&self) -> impl Iterator<Item = Uuid> + '_ {
        self.objects.iter().map(|o| o.full_id)
    }
}

impl World {
    /// Whether `id` is an object of a parked region: still known, as the
    /// Second Life viewer keeps a region's objects until it closes.
    pub(super) fn is_parked(&self, id: &Uuid) -> bool {
        self.object_is_parked(id)
    }

    /// Whether the object is parked out of reach (held in a parked
    /// region, out of the live store): a sound log reader tells such
    /// an absent object from one that is simply gone.
    pub fn object_is_parked(&self, id: &Uuid) -> bool {
        self.parked.values().any(|p| p.objects.iter().any(|o| o.full_id == *id))
    }

    /// Every parked object's id (held in a parked region, out of the
    /// live store), collected once for a caller that asks about many
    /// of them at once (a crossing's drop log) instead of rescanning
    /// every parked object per question.
    pub fn parked_ids(&self) -> std::collections::HashSet<Uuid> {
        self.parked.values().flat_map(|p| p.objects.iter().map(|o| o.full_id)).collect()
    }

    /// The objects of a parked region taken out of `parked` that die with
    /// it: not those another region parked later as well (the object went
    /// there and was parked again: that copy is the object now).
    pub(super) fn dying_with(&self, region: &Parked) -> Vec<Uuid> {
        // indexed once: two parked regions can hold tens of thousands each
        let later: HashSet<Uuid> = self
            .parked
            .values()
            .filter(|p| p.parked_at > region.parked_at)
            .flat_map(Parked::ids)
            .collect();
        region.ids().filter(|id| !later.contains(id)).collect()
    }
    /// An object event of a parked region waits for its objects: None when
    /// the event was put aside.
    pub(super) fn hold_for_parked(&mut self, ev: NetEvent) -> Option<NetEvent> {
        if self.parked.is_empty() {
            return Some(ev);
        }
        let handle = match &ev {
            NetEvent::ObjectUpdates { handle, .. }
            | NetEvent::SavedObjects { handle, .. }
            | NetEvent::ObjectsUnchanged { handle, .. }
            | NetEvent::TerseUpdates { handle, .. }
            | NetEvent::ObjectsKilled { handle, .. }
            | NetEvent::GltfOverrides { handle, .. }
            | NetEvent::CoarseLocations { handle, .. } => *handle,
            _ => return Some(ev),
        };
        let Some(p) = self.parked.get_mut(&handle) else {
            return Some(ev);
        };
        match ev {
            NetEvent::CoarseLocations { positions, .. } => {
                p.coarse = Some(positions);
                p.coarse_lists += 1;
                if p.coarse_lists == 1 {
                    log::info!(
                        "region {} still sends its coarse locations: held while out of reach",
                        self.regions.get(&handle).map_or("", |r| r.name.as_str())
                    );
                }
            }
            ev => p.events.push(ev),
        }
        None
    }

    /// The draw distance the user asked for (the end of the progressive steps,
    /// not the step in force): regions farther than twice it are out of
    /// reach. A change parks or unparks what it now puts out or in reach.
    pub fn set_reach_for_draw_distance(&mut self, draw_distance: f32) {
        let reach = reach_for(draw_distance);
        if reach != self.reach {
            self.reach = reach;
            self.park_far_regions();
        }
    }

    /// The agent has arrived in its region: the regions now out of reach
    /// are parked, those back in reach get their objects again.
    pub(super) fn park_far_regions(&mut self) {
        let Some(main) = self.main_region else {
            return;
        };
        let rect = |w: &World, h: RegionHandle| w.regions.get(&h).map(|r| (h, (r.heightmap.size_x, r.heightmap.size_y)));
        let Some(main_rect) = rect(self, main) else {
            return;
        };
        let (mut near, mut far) = (Vec::new(), Vec::new());
        for &h in self.regions.keys() {
            let gap = rect(self, h).map_or(0.0, |r| region_gap(main_rect, r));
            if h != main && gap > self.reach {
                far.push((h, gap));
            } else {
                near.push(h);
            }
        }
        for h in near {
            self.unpark_region(h);
        }
        for (h, gap) in far {
            self.park_region(h, gap);
        }
    }

    fn park_region(&mut self, handle: RegionHandle, gap: f64) {
        if self.parked.contains_key(&handle) {
            return;
        }
        // the arrival in a region this far always takes us off a seat left
        // here (the Second Life viewer gets off when the arrival's update
        // of our avatar has no parent: LLViewerObject::processUpdateMessage
        // → LLVOAvatar::setParent(NULL) → getOffObject, Second Life viewer,
        // indra/newview/llvoavatar.cpp): parking would detach the avatar
        // without the seat's stops otherwise (#6796)
        self.get_off_seat_in_region(handle);
        // LLViewerObjectList::killObject never destroys gAgentAvatarp: our
        // avatar moves to the agent's region with what it wears
        let kept = match (self.objects.index_of_uuid(&self.agent_id), self.main_region) {
            (Some(own), Some(main)) if main != handle => {
                self.objects.carry(own, handle, main);
                self.objects.subtree(own)
            }
            _ => Vec::new(),
        };
        let started = std::time::Instant::now();
        let objects = self.objects.park_region(handle, &kept);
        self.move_rekeyed();
        // what is parked cannot be seen: a look-at of an avatar left there
        // would follow us (on our head when it looked at us)
        self.forget_gone_look_ats();
        let keys: Vec<ObjKey> = self.gltf_overrides.keys().filter(|k| k.region == handle).copied().collect();
        let overrides = keys
            .into_iter()
            .filter_map(|k| self.gltf_overrides.remove(&k).map(|sides| (k, sides)))
            .collect();
        log::info!(
            "region {} is {gap:.0} m away: {} objects parked in {:.2} ms until it is closed or in reach again",
            self.regions.get(&handle).map_or("", |r| r.name.as_str()),
            objects.len(),
            started.elapsed().as_secs_f64() * 1e3
        );
        let coarse = self.coarse.remove(&handle);
        self.parked.insert(
            handle,
            Parked {
                objects,
                overrides,
                events: Vec::new(),
                coarse,
                coarse_lists: 0,
                parked_at: Some(started),
            },
        );
    }

    /// The objects of a parked region come back as they were, then take
    /// what their region sent in the meantime.
    pub(super) fn unpark_region(&mut self, handle: RegionHandle) {
        let Some(p) = self.parked.remove(&handle) else {
            return;
        };
        let started = std::time::Instant::now();
        let total = p.objects.len();
        // an object that came from elsewhere in the meantime is the newer
        // one: its parked self is dropped with what hung from it
        let mut dropped: HashSet<ObjKey> = HashSet::new();
        for obj in p.objects {
            let key = obj.key;
            if obj.parent_key().is_some_and(|k| dropped.contains(&k)) || self.objects.restore(obj).is_none() {
                dropped.insert(key);
            }
        }
        for (key, sides) in p.overrides {
            if self.objects.index_of(&key).is_some() {
                self.gltf_overrides.entry(key).or_insert(sides);
            }
        }
        // what came back while "Show Friends Only" is on goes out again,
        // before the scene sees it (the restore bypasses the update filter)
        self.friends_only_filter_present();
        let restored = started.elapsed();
        let events = p.events.len();
        for ev in p.events {
            self.apply(ev);
        }
        if let Some(positions) = p.coarse {
            self.coarse.insert(handle, positions);
        }
        log::info!(
            "region {} is in reach again: {} objects back in {:.2} ms, {events} events caught up in {:.2} ms",
            self.regions.get(&handle).map_or("", |r| r.name.as_str()),
            total - dropped.len(),
            restored.as_secs_f64() * 1e3,
            (started.elapsed() - restored).as_secs_f64() * 1e3
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// At exit the objects of the live store and of a parked region are let
    /// go, not freed on the main thread: what they hold stays referenced
    /// (freed, the counts would fall back to the test's own copies).
    #[test]
    fn the_live_and_the_parked_objects_are_let_go_at_exit() {
        // the live store
        let (mut world, _) = crate::world::derender::tests_support::demo_world();
        let live = world
            .objects
            .iter()
            .find_map(|(_, o)| o.te.clone())
            .expect("a live object with faces");
        let held = Arc::strong_count(&live);
        world.leak_at_exit();
        drop(world);
        assert_eq!(Arc::strong_count(&live), held, "the live store's objects");
        // a region parked after a far teleport
        let (mut world, handle) = crate::world::derender::tests_support::demo_world();
        world.park_region(handle, 1e6);
        let parked = world.parked[&handle]
            .objects
            .iter()
            .find_map(|o| o.te.clone())
            .expect("a parked object with faces");
        let held = Arc::strong_count(&parked);
        world.leak_at_exit();
        drop(world);
        assert_eq!(Arc::strong_count(&parked), held, "the parked region's objects");
    }

    /// A saved object that comes while its region is parked is still known as
    /// saved once the region is back, until the region sends it.
    #[test]
    fn an_object_saved_for_a_parked_region_comes_back_as_saved() {
        let (mut world, handle) = crate::world::derender::tests_support::demo_world();
        let prims = |e: NetEvent| match e {
            NetEvent::ObjectUpdates { objects, .. } => objects,
            _ => Vec::new(),
        };
        let mut saved = crate::demo::events()
            .into_iter()
            .flat_map(prims)
            .find(|o| o.parent_id == 0 && o.stands_in_region(world.agent_id))
            .expect("a prim of the demo");
        (saved.local_id, saved.full_id) = (987_020, Uuid::from_u128(987_020));
        world.park_region(handle, 1e6);
        let objects = vec![saved.clone()];
        world.apply(NetEvent::SavedObjects { handle, objects });
        assert!(world.objects.index_of_uuid(&saved.full_id).is_none(), "parked");
        world.unpark_region(handle);
        let is_saved = |world: &World| {
            let idx = world.objects.index_of_uuid(&saved.full_id).expect("back");
            world.objects.is_saved(idx)
        };
        assert!(is_saved(&world));
        let objects = vec![saved.clone()];
        world.apply(NetEvent::ObjectUpdates { handle, objects });
        assert!(!is_saved(&world));
    }

    const SIZE: (u32, u32) = (256, 256);

    #[test]
    fn a_region_back_from_parking_is_filtered_by_show_friends_only() {
        let (mut world, handle) = crate::world::derender::tests_support::demo_world();
        let wolf = crate::demo::DEMO_LOUP;
        world.park_region(handle, 1e6);
        assert!(world.objects.index_of_uuid(&wolf).is_none(), "parked");
        // switched on elsewhere (nothing present to take out), then the
        // region comes back: its non-friends must not be revealed
        world.set_friends_only(true);
        world.unpark_region(handle);
        assert!(world.objects.index_of_uuid(&wolf).is_none(), "hidden on return");
        assert!(world.objects.index_of_uuid(&world.agent_id).is_some(), "we stay");
        world.set_friends_only(false);
        assert!(world.objects.index_of_uuid(&wolf).is_some(), "back when it is off");
    }

    #[test]
    fn an_object_is_found_parked_only_while_its_region_is_parked() {
        let (mut world, handle) = crate::world::derender::tests_support::demo_world();
        let wolf = crate::demo::DEMO_LOUP;
        assert!(!world.parked_ids().contains(&wolf), "live in the store");
        world.park_region(handle, 1e6);
        assert!(world.parked_ids().contains(&wolf), "parked out of the live store");
        assert!(
            world.parked_ids().contains(&world.agent_id),
            "parking a region includes its agent object"
        );
        assert!(!world.parked_ids().contains(&Uuid::new_v4()), "an unknown object is nowhere");
        world.unpark_region(handle);
        assert!(!world.parked_ids().contains(&wolf), "back in the live store");
    }

    #[test]
    fn the_reach_follows_the_draw_distance_and_regions_left_behind_are_parked() {
        assert_eq!(reach_for(128.0), 256.0);
        assert_eq!(reach_for(170.0), 384.0);
        assert_eq!(reach_for(1024.0), OUT_OF_REACH);
        assert_eq!(reach_for(5000.0), OUT_OF_REACH);
        let (mut world, handle) = crate::world::derender::tests_support::demo_world();
        let (x, y) = aurora_net::handle_to_origin(handle);
        // a region of the same size, 1024 m to the east: 768 m of gap
        let far = aurora_net::origin_to_handle(x + 1024, y);
        let mut info = crate::demo::events()
            .into_iter()
            .find_map(|e| match e {
                NetEvent::RegionHandshake(info) => Some((*info).clone()),
                _ => None,
            })
            .expect("demo handshake");
        info.handle = far;
        world.apply(NetEvent::RegionHandshake(Arc::new(info)));
        world.main_region = Some(handle);
        world.set_reach_for_draw_distance(1024.0);
        assert!(!world.parked.contains_key(&far), "in reach at 1024 m");
        world.set_reach_for_draw_distance(128.0);
        assert!(world.parked.contains_key(&far), "left behind at 128 m");
        assert!(!world.parked.contains_key(&handle), "never the agent's region");
        world.set_reach_for_draw_distance(1024.0);
        assert!(!world.parked.contains_key(&far), "back in reach");
    }

    #[test]
    fn regions_out_of_reach_are_those_far_from_the_agent_region() {
        let at = |x: u32, y: u32| (aurora_net::origin_to_handle(x * 256, y * 256), SIZE);
        let main = at(1000, 1000);
        // itself, an edge neighbour and a corner neighbour touch it
        assert_eq!(region_gap(main, main), 0.0);
        assert_eq!(region_gap(main, at(1001, 1000)), 0.0);
        assert_eq!(region_gap(main, at(999, 1001)), 0.0);
        // two regions away on one axis, then on both; either way round
        assert_eq!(region_gap(main, at(1002, 1000)), 256.0);
        assert_eq!(region_gap(at(1002, 1000), main), 256.0);
        assert_eq!(region_gap(main, at(997, 996)), 512.0f64.hypot(768.0));
        // what a camera 1024 m from the avatar can show at a draw distance
        // of 1024 m is in reach (four regions away diagonally, about
        // 1086 m), a teleport across the map is not
        assert_eq!(OUT_OF_REACH, 2048.0);
        assert!(region_gap(main, at(1003, 1003)) < OUT_OF_REACH);
        assert!(region_gap(main, at(1005, 1004)) > 1024.0);
        assert!(region_gap(main, at(1005, 1004)) < OUT_OF_REACH);
        assert!(region_gap(main, at(1010, 1000)) > OUT_OF_REACH);
        assert!(region_gap(main, at(677, 1082)) > OUT_OF_REACH);
        // a large region reaches its far neighbours
        let wide = (aurora_net::origin_to_handle(1000 * 256, 1000 * 256), (1024, 1024));
        assert_eq!(region_gap(wide, at(1004, 1002)), 0.0);
        assert_eq!(region_gap(at(1005, 1002), wide), 256.0);
    }
}

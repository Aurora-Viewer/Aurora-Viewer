// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer sources (indra/):
//   [Second Life viewer] llmath/llvolumemgr.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//   [Second Life viewer] newview/llmeshrepository.cpp
//     Copyright (C) 2010-2014, Linden Research, Inc.
//     originally LGPL 2.1 only
// Translated to Rust and modified by the Aurora Viewer contributors from
// October 2026 on (dates in the Git history). LGPL 2.1 code is distributed
// here under GPL-3.0-or-later.
// See NOTICE.md.

//! The bytes of the meshes nothing uses any more.
//!
//! They stayed in memory until the viewer closed: a club where avatars come
//! and go brings new meshes by the hour, and each left its asset behind
//! (#6825). They are let go like the unused textures (`textures.rs`
//! `UNUSED_EVICT`), and only past a budget, the meshes unused the longest
//! first: what leaves and comes straight back finds them where they were.
//! What else is known of the mesh stays (its header, its skin, what its
//! levels hold), much smaller: whoever asks about it gets the same
//! answer, and wanted again, its bytes are read back from the disk cache.
//!
//! The Second Life viewer, Firestorm and Alchemy free the triangles of a mesh
//! with the last object that used it (`LLVolumeMgr::unrefVolume`,
//! `indra/llmath/llvolumemgr.cpp`), drop the skins nothing refers to every
//! 10 seconds and keep the headers (`LLMeshRepository::notifyLoadedMeshes`,
//! `indra/newview/llmeshrepository.cpp`); they read the mesh again from
//! their disk cache too.

use super::{Instant, MeshBytes, MeshEntry, MeshStreamer, Ordering, Stage, Uuid};
use std::collections::BTreeMap;
use std::time::Duration;

/// The bytes unused meshes may hold.
const BUDGET: usize = 256 << 20;
/// None goes sooner after its last use.
const AFTER: Duration = Duration::from_secs(45);
/// Most meshes let go in a frame: leaving a busy region leaves thousands.
const PER_FRAME: usize = 64;

/// The meshes nothing uses, those unused the longest first.
pub(super) struct Idle {
    /// What each held when its last use ended.
    meshes: BTreeMap<(Instant, Uuid), usize>,
    /// The sum of them.
    bytes: usize,
    /// What they may hold together (`BUDGET`).
    budget: usize,
    /// There is a disk cache to read them back from.
    cached: bool,
}

impl Idle {
    pub(super) fn new(cached: bool) -> Self {
        Idle {
            meshes: BTreeMap::new(),
            bytes: 0,
            budget: BUDGET,
            cached,
        }
    }

    /// A use of the mesh ended: listed when it was the last one.
    pub(super) fn add(&mut self, id: Uuid, e: &mut MeshEntry, now: Instant) {
        // (`Unwanted`: let go while it was downloaded, which goes on; its
        // bytes are listed, its stage left as is, so nothing more of it is
        // asked for)
        if !self.cached || e.idle_since.is_some() || !matches!(e.stage, Stage::Known | Stage::Unwanted) || e.bytes.is_empty() || !e.unused()
        {
            return;
        }
        e.idle_since = Some(now);
        // (read while it was in use: that is no reason to keep it now)
        *e.looked.get_mut() = false;
        let held = e.bytes.held();
        self.meshes.insert((now, id), held);
        self.bytes += held;
    }

    /// The mesh is wanted again.
    pub(super) fn remove(&mut self, id: Uuid, e: &mut MeshEntry) {
        if let Some(since) = e.idle_since.take()
            && let Some(held) = self.meshes.remove(&(since, id))
        {
            self.bytes -= held;
        }
    }

    /// The mesh unused the longest, when it is time for it to go.
    fn next(&mut self, now: Instant) -> Option<(Instant, Uuid)> {
        let first = self.meshes.first_entry().filter(|_| self.bytes > self.budget)?;
        if now.saturating_duration_since(first.key().0) < AFTER {
            return None;
        }
        let (key, held) = first.remove_entry();
        self.bytes -= held;
        Some(key)
    }
}

impl MeshStreamer {
    /// Let the bytes of meshes unused for long go: those taken this frame,
    /// to be freed away from it.
    pub(super) fn let_idle_go(&mut self, now: Instant) -> Vec<MeshBytes> {
        let mut gone = Vec::new();
        for _ in 0..PER_FRAME {
            let Some((since, id)) = self.idle.next(now) else {
                break;
            };
            // (a mesh held in memory may have taken its place)
            let Some(e) = self.entries.get_mut(&id).filter(|e| e.idle_since == Some(since)) else {
                continue;
            };
            e.idle_since = None;
            if e.looked.swap(false, Ordering::Relaxed) || e.unsaved() {
                // a window shows it without asking for it, or its file does
                // not have it all: the write takes its bytes from here, and
                // after one that failed they are nowhere else
                self.idle.add(id, e, now);
                continue;
            }
            e.on_disk = e.bytes.ranges();
            e.stage = Stage::New;
            gone.push(std::mem::take(&mut e.bytes));
        }
        gone
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::jobs::{JobResult, Jobs};
    use std::path::PathBuf;
    use std::sync::Arc;

    /// The size of the meshes below; two fit the budget.
    const HELD: usize = 1000;

    fn streamer() -> MeshStreamer {
        let mut s = MeshStreamer::new(PathBuf::from("cache"));
        s.idle.budget = 2 * HELD;
        s
    }

    /// A mesh held in memory, drawn by the scene.
    fn drawn(s: &mut MeshStreamer, n: u128) -> Uuid {
        let id = Uuid::from_u128(n);
        s.want_variant(id, 3, 0);
        let e = s.entries.get_mut(&id).expect("entry");
        e.wanted_lods.clear();
        e.stage = Stage::Known;
        e.bytes = MeshBytes::whole(Arc::new(vec![0; HELD]));
        id
    }

    /// The scene lets `id` go at `now`.
    fn left(s: &mut MeshStreamer, id: Uuid, now: Instant) {
        s.clock = now;
        s.leave_scene(&id);
    }

    /// Wait until the disk cache has the file of `id`.
    fn written(s: &MeshStreamer, id: Uuid) {
        let until = Instant::now() + Duration::from_secs(30);
        while s.entries[&id].unsaved() {
            assert!(Instant::now() < until, "its write never ended");
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    fn held(s: &MeshStreamer, ids: &[Uuid]) -> Vec<bool> {
        ids.iter().map(|id| !s.entries[id].bytes.is_empty()).collect()
    }

    #[test]
    fn the_meshes_unused_the_longest_go_past_the_budget() {
        let mut s = streamer();
        let start = Instant::now();
        let ids: Vec<Uuid> = (1..=5).map(|n| drawn(&mut s, n)).collect();
        // (the last one stays in the scene)
        for (i, &id) in [ids[2], ids[0], ids[1], ids[3]].iter().enumerate() {
            left(&mut s, id, start + Duration::from_secs(i as u64));
        }
        // a moment after they left: all where they were
        assert!(s.let_idle_go(start + AFTER - Duration::from_millis(1)).is_empty());
        assert_eq!(held(&s, &ids), [true; 5]);
        // the first two to leave, then the rest fits the budget
        assert_eq!(s.let_idle_go(start + AFTER).len(), 1);
        assert_eq!(held(&s, &ids), [true, true, false, true, true]);
        assert_eq!(s.let_idle_go(start + AFTER * 100).len(), 1);
        assert_eq!(held(&s, &ids), [false, true, false, true, true]);
        assert!(s.let_idle_go(start + AFTER * 200).is_empty());
        assert_eq!(s.idle.bytes, 2 * HELD);
    }

    #[test]
    fn what_comes_back_in_time_keeps_its_bytes() {
        let mut s = streamer();
        s.idle.budget = 0;
        let start = Instant::now();
        let id = drawn(&mut s, 1);
        left(&mut s, id, start);
        s.want_variant(id, 3, 0);
        assert!(s.let_idle_go(start + AFTER * 2).is_empty());
        assert_eq!((s.entries[&id].stage == Stage::Known, held(&s, &[id])), (true, vec![true]));
        // gone again: its time starts again
        s.entries.get_mut(&id).expect("entry").wanted_lods.clear();
        left(&mut s, id, start + AFTER * 2);
        assert!(s.let_idle_go(start + AFTER * 2 + AFTER / 2).is_empty());
        assert_eq!(s.let_idle_go(start + AFTER * 3).len(), 1);
        assert_eq!((s.idle.bytes, s.idle.meshes.len()), (0, 0));
    }

    /// The inspector, an export, a build, a window reading its bytes: each
    /// keeps the mesh of a scene that let it go, and so does a mesh that
    /// could not be read back.
    #[test]
    fn a_mesh_in_use_stays() {
        let mut s = streamer();
        s.idle.budget = 0;
        let start = Instant::now();
        let late = start + AFTER * 2;
        let [inspected, exported, building, shown, local] = [1, 2, 3, 4, 5].map(|n| drawn(&mut s, n));
        s.want_physics(inspected, true);
        s.want(exported, 3);
        let build = s.entries.get_mut(&building).expect("entry").begin_build(0).expect("build");
        s.entries.get_mut(&local).expect("entry").local = true;
        for id in [inspected, exported, building, shown, local] {
            left(&mut s, id, start);
        }
        let _ = s.view(&shown);
        assert!(s.let_idle_go(late).is_empty());
        assert_eq!(held(&s, &[inspected, exported, building, shown, local]), [true; 5]);
        // each use ends: its time starts there
        s.clock = late;
        s.want_physics(inspected, false);
        assert!(s.on_geometry_done(&building, 0, 0, build));
        assert!(s.let_idle_go(late + AFTER / 2).is_empty());
        assert_eq!(s.let_idle_go(late + AFTER).len(), 3);
        assert_eq!(
            held(&s, &[inspected, exported, building, shown, local]),
            [false, true, false, false, true]
        );

        let mut s = MeshStreamer::new(PathBuf::new());
        s.idle.budget = 0;
        let id = drawn(&mut s, 1);
        left(&mut s, id, start);
        assert!(s.let_idle_go(late).is_empty(), "there is no disk cache");
    }

    /// Downloaded bytes of `len` at `start`, parsed; `header`: the first
    /// ones, with the header.
    fn part(start: usize, len: usize, header: bool) -> super::super::MeshArrival {
        let mut bytes = MeshBytes::default();
        bytes.add(start, Arc::new(vec![0; len]));
        super::super::MeshArrival {
            bytes,
            header: header.then(|| aurora_assets::MeshHeader {
                header_size: 0,
                lods: [Some((0, 1)); 4],
                skin: None,
                physics_convex: None,
                physics_mesh: None,
                version: 1,
                creator: Uuid::nil(),
            }),
            face_count: None,
            skin: None,
            invalid: None,
            truncated: false,
            extra: false,
            started_high: None,
            request: None,
        }
    }

    /// Bytes still being parsed when the last object left, and those of a
    /// part that arrives once nothing uses its mesh, go like the others.
    #[test]
    fn bytes_that_arrive_after_the_last_use_are_counted() {
        let mut s = streamer();
        let start = Instant::now();
        let id = Uuid::from_u128(1);
        s.want_variant(id, 3, 0);
        s.entries.get_mut(&id).expect("entry").stage = Stage::Fetching;
        left(&mut s, id, start);
        assert!(s.entries[&id].stage == Stage::Unwanted);
        assert!(s.keep(id, part(0, HELD, true), true));
        assert!(s.entries[&id].stage == Stage::Unwanted && !s.entries[&id].has_work());
        assert_eq!(s.idle.bytes, HELD);

        let other = drawn(&mut s, 2);
        left(&mut s, other, start);
        assert!(s.keep(other, part(2 * HELD, HELD / 2, false), true));
        assert_eq!(s.idle.bytes, 2 * HELD + HELD / 2);
        // past the budget now: the first to leave goes
        assert_eq!(s.let_idle_go(start + AFTER).len(), 1);
        assert_eq!(held(&s, &[id, other]), [false, true]);
    }

    /// Read while the scene still drew it (the footprints of the maps, the
    /// hover height): that keeps it no longer once nothing uses it.
    #[test]
    fn a_mesh_read_while_in_use_goes_at_its_time() {
        let mut s = streamer();
        s.idle.budget = 0;
        let start = Instant::now();
        let id = drawn(&mut s, 1);
        let _ = s.view(&id);
        left(&mut s, id, start);
        assert!(s.let_idle_go(start + AFTER - Duration::from_millis(1)).is_empty());
        assert_eq!(s.let_idle_go(start + AFTER).len(), 1);
    }

    /// Let go and gone from the disk cache, its header known: an answer of
    /// the server that is no mesh is refused as at a first visit, neither
    /// held nor saved.
    #[test]
    fn a_download_that_is_no_mesh_is_refused_with_its_header_known() {
        let asset = crate::scene::physics_shapes::demo_asset(false).expect("asset");
        let header = aurora_assets::parse_mesh_header(&asset).expect("header");
        let mut s = streamer();
        let id = Uuid::from_u128(1);
        s.want_physics(id, true);
        let e = s.entries.get_mut(&id).expect("entry");
        (e.header, e.stage) = (Some(header.clone()), Stage::Fetching);
        let page = MeshBytes::whole(Arc::new(b"<html>try again later</html>".to_vec()));
        assert!(!s.keep(id, super::super::arrival(page, Some(header.clone()), false), true));
        let e = &s.entries[&id];
        assert!(e.bytes.is_empty() && e.header.is_some() && e.stage == Stage::Failed && e.retry_at.is_some());

        // the mesh itself is kept, and nobody has to look at it again
        s.changed_meta.clear();
        let whole = MeshBytes::whole(Arc::new(asset));
        assert!(s.keep(id, super::super::arrival(whole, Some(header), false), true));
        assert!(s.entries[&id].holds_level(3) && s.changed_meta.is_empty());
    }

    #[test]
    fn a_region_left_behind_goes_over_several_frames() {
        let mut s = streamer();
        s.idle.budget = 0;
        let start = Instant::now();
        for n in 0..PER_FRAME as u128 + 6 {
            let id = drawn(&mut s, n);
            left(&mut s, id, start);
        }
        assert_eq!(s.let_idle_go(start + AFTER).len(), PER_FRAME);
        assert_eq!(s.let_idle_go(start + AFTER).len(), 6);
    }

    /// After a lost device the scene draws nothing yet: what it asks for
    /// again stays, the rest goes in time.
    #[test]
    fn a_lost_device_leaves_no_mesh_held_for_good() {
        let mut s = streamer();
        s.idle.budget = 0;
        let start = Instant::now();
        let [back, gone] = [1, 2].map(|n| drawn(&mut s, n));
        s.clock = start;
        s.gpu_reset();
        s.want_variant(back, 3, 0);
        assert_eq!(s.let_idle_go(start + AFTER).len(), 1);
        assert_eq!(held(&s, &[back, gone]), [true, false]);
    }

    /// Wanted again, a mesh let go is read back from the disk cache, with
    /// no download, and what is known of it never left.
    #[test]
    fn a_mesh_let_go_is_read_back_from_the_disk_cache() {
        let dir = std::env::temp_dir().join(format!("aurora-mesh-idle-{}", Uuid::new_v4()));
        let mut s = MeshStreamer::new(dir.clone());
        s.idle.budget = 0;
        let (jobs, rx) = Jobs::new();
        let rt = tokio::runtime::Builder::new_current_thread().build().expect("runtime");
        let (fetcher, _results) = aurora_net::Fetcher::new(rt.handle(), reqwest::Client::new(), 1, Default::default());
        let rig = crate::scene::avatar::AvatarLibrary::load().rig.clone();
        let asset = crate::scene::physics_shapes::demo_asset(false).expect("asset");
        let id = Uuid::from_u128(1);
        let bytes = MeshBytes::whole(Arc::new(asset));
        bytes.save(&super::super::cache_path(&dir, &id).expect("path")).expect("saved");
        let cap = Some("https://assets.example/cap");
        let read = |s: &mut MeshStreamer| {
            s.update(&jobs, &fetcher, cap, &rig);
            assert!(s.entries[&id].stage == Stage::Reading);
            loop {
                match rx.recv_timeout(Duration::from_secs(30)).expect("job result") {
                    JobResult::MeshCache { id, arrival } => break s.on_cache(id, arrival.map(|a| *a)),
                    _ => continue,
                }
            }
            assert!(s.entries[&id].stage == Stage::Known && s.entries[&id].bytes.is_whole());
        };
        s.want_physics(id, true);
        read(&mut s);
        let (faces, sizes) = (s.face_count(&id), s.meta(&id).expect("meta").lod_bytes);
        assert!(faces.is_some());
        s.changed_meta.clear();

        s.want_physics(id, false);
        assert_eq!(s.let_idle_go(Instant::now() + AFTER * 2).len(), 1);
        let e = &s.entries[&id];
        assert!(e.bytes.is_empty() && e.has_level(3) && !e.holds_level(3));
        assert_eq!(s.face_count(&id), faces);
        assert_eq!(s.meta(&id).expect("meta").lod_bytes, sizes);
        assert!(s.view(&id).expect("view").lod_section(3).is_none());

        s.want_physics(id, true);
        read(&mut s);
        assert!(s.entries[&id].on_disk.is_empty() && s.entries[&id].holds_level(3));
        assert_eq!(s.face_count(&id), faces);
        assert!(s.changed_meta.is_empty(), "nobody has to look at it again");
        assert_eq!(s.requests, 0);

        // its file is gone: downloaded, as at its first visit
        s.want_physics(id, false);
        let _ = s.view(&id);
        assert!(s.let_idle_go(Instant::now() + AFTER * 2).is_empty(), "looked at meanwhile");
        assert_eq!(s.let_idle_go(Instant::now() + AFTER * 4).len(), 1);
        let _ = std::fs::remove_dir_all(&dir);
        s.want_physics(id, true);
        s.update(&jobs, &fetcher, cap, &rig);
        s.on_cache(id, None);
        assert!(s.entries[&id].on_disk.is_empty());
        s.update(&jobs, &fetcher, cap, &rig);
        assert_eq!((s.entries[&id].stage == Stage::Fetching, s.requests), (true, 1));

        // that download fails (a 503): asked again at its retry time
        s.entries.get_mut(&id).expect("entry").inflight.clear();
        s.fail(id, Duration::ZERO, false);
        assert!(s.entries[&id].stage == Stage::Failed && s.entries[&id].has_work());
        s.update(&jobs, &fetcher, cap, &rig);
        assert_eq!((s.entries[&id].stage == Stage::Known, s.requests), (true, 2));
    }

    /// A part downloaded before the last use of its mesh ended, still parsed
    /// when its time to go comes: the mesh stays until the part is kept,
    /// then goes like the others with all it holds.
    #[test]
    fn a_mesh_whose_part_is_still_parsed_stays_until_it_is_kept() {
        let dir = std::env::temp_dir().join(format!("aurora-mesh-idle-{}", Uuid::new_v4()));
        let mut s = MeshStreamer::new(dir.clone());
        s.idle.budget = 0;
        let (jobs, rx) = Jobs::new();
        let start = Instant::now();
        let id = drawn(&mut s, 1);
        let key = super::super::FETCH_KIND_MESH | 1;
        s.by_key.insert(key, id);
        let e = s.entries.get_mut(&id).expect("entry");
        e.bytes = MeshBytes::default();
        e.bytes.add(0, Arc::new(vec![0; HELD]));
        e.inflight.push((key, Some((HELD, HELD))));
        let reply = aurora_net::FetchResult {
            key,
            status: 206,
            complete: true,
            total: None,
            offset: HELD as u64,
            data: Ok(vec![0; HELD]),
            cancelled: false,
        };
        s.on_fetch(reply, &jobs);
        left(&mut s, id, start);
        assert!(s.let_idle_go(start + AFTER * 2).is_empty());
        let (id, arrival) = loop {
            match rx.recv_timeout(Duration::from_secs(30)).expect("job result") {
                JobResult::MeshPart { id, arrival } => break (id, arrival),
                _ => continue,
            }
        };
        s.clock = start + AFTER * 2;
        s.on_part(id, *arrival, &jobs);
        let e = &s.entries[&id];
        assert!(e.stage == Stage::Known && e.bytes.holds((HELD, HELD)));
        assert_eq!(s.idle.bytes, 2 * HELD);
        written(&s, id);
        assert_eq!(s.let_idle_go(start + AFTER * 3).len(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The disk is full, or the cache folder cannot be written: the bytes
    /// are nowhere else and stay, without another try at each frame. The
    /// next block writes them all, and the mesh goes like the others.
    #[test]
    fn a_mesh_whose_write_failed_stays() {
        let dir = std::env::temp_dir().join(format!("aurora-mesh-idle-{}", Uuid::new_v4()));
        // (a file where the folder should be: every write fails)
        std::fs::write(&dir, b"").expect("file");
        let mut s = MeshStreamer::new(dir.clone());
        s.idle.budget = 0;
        let (jobs, _rx) = Jobs::new();
        let start = Instant::now();
        let id = drawn(&mut s, 1);
        let write = |s: &mut MeshStreamer| {
            s.save_raw(&jobs, id);
            let until = Instant::now() + Duration::from_secs(30);
            while s.entries[&id].saving.strong_count() != 0 {
                assert!(Instant::now() < until, "its write never ended");
                std::thread::sleep(Duration::from_millis(1));
            }
        };
        write(&mut s);
        left(&mut s, id, start);
        assert!(s.let_idle_go(start + AFTER).is_empty());
        assert!(s.let_idle_go(start + AFTER * 2).is_empty());
        assert_eq!((held(&s, &[id]), s.idle.bytes), (vec![true], HELD));
        assert_eq!(s.submit_saves(&jobs), 0, "not tried again by itself");

        std::fs::remove_file(&dir).expect("removed");
        let path = super::super::cache_path(&dir, &id).expect("path");
        std::fs::create_dir_all(path.parent().expect("folder")).expect("folder");
        write(&mut s);
        assert_eq!(s.let_idle_go(start + AFTER * 3).len(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Its last object left before its skin came: the skin is not asked for
    /// until something uses the mesh again, so no reply comes for a mesh
    /// already let go.
    #[test]
    fn a_mesh_nothing_uses_does_not_ask_for_its_skin() {
        let mut s = streamer();
        s.idle.budget = 0;
        let (jobs, _rx) = Jobs::new();
        let rt = tokio::runtime::Builder::new_current_thread().build().expect("runtime");
        let (fetcher, _results) = aurora_net::Fetcher::new(rt.handle(), reqwest::Client::new(), 1, Default::default());
        let rig = crate::scene::avatar::AvatarLibrary::load().rig.clone();
        let cap = Some("https://assets.example/cap");
        let start = Instant::now();
        let ids = [1, 2].map(|n| drawn(&mut s, n));
        for id in ids {
            let mut header = part(0, HELD, true).header.expect("header");
            header.skin = Some((4 * HELD, HELD));
            s.entries.get_mut(&id).expect("entry").header = Some(header);
            left(&mut s, id, start);
            // (a block still parsed when it left)
            assert!(s.keep(id, part(2 * HELD, HELD, false), true));
        }
        s.update(&jobs, &fetcher, cap, &rig);
        assert_eq!(s.requests, 0);
        let [gone, back] = ids;
        s.want_variant(back, 3, 0);
        s.update(&jobs, &fetcher, cap, &rig);
        assert_eq!((s.requests, s.entries[&back].inflight.len()), (1, 1));
        assert_eq!(s.let_idle_go(start + AFTER).len(), 1);
        assert_eq!((held(&s, &[gone, back]), s.idle.bytes), (vec![false, true], 0));
    }

    /// A generated level asked for while the scene loads, taken at once
    /// because its blocks let go are on disk: its file gone, it waits like
    /// the others, and is downloaded once the scene is calm.
    #[test]
    fn a_generated_level_taken_from_disk_waits_after_a_cache_miss() {
        let dir = std::env::temp_dir().join(format!("aurora-mesh-idle-{}", Uuid::new_v4()));
        let mut s = MeshStreamer::new(dir.clone());
        s.idle.budget = 0;
        let (jobs, _rx) = Jobs::new();
        let rt = tokio::runtime::Builder::new_current_thread().build().expect("runtime");
        let (fetcher, _results) = aurora_net::Fetcher::new(rt.handle(), reqwest::Client::new(), 1, Default::default());
        let rig = crate::scene::avatar::AvatarLibrary::load().rig.clone();
        let cap = Some("https://assets.example/cap");
        let asset = crate::scene::physics_shapes::demo_asset(false).expect("asset");
        let header = aurora_assets::parse_mesh_header(&asset).expect("header");
        let start = Instant::now();
        let id = drawn(&mut s, 1);
        let e = s.entries.get_mut(&id).expect("entry");
        e.header = Some(header);
        e.bytes = MeshBytes::whole(Arc::new(asset));
        e.made[super::super::made_slot(2, 0)].store(super::super::MADE_GENERATED, Ordering::Relaxed);
        left(&mut s, id, start);
        assert_eq!(s.let_idle_go(start + AFTER).len(), 1);
        assert!(s.entries[&id].has_level(2) && !s.entries[&id].holds_level(2));

        s.after_load = true;
        s.set_hold(true, start + AFTER);
        s.want_variant(id, 2, 0);
        assert!(s.entries[&id].wanted_lods.contains(&2), "taken at once");
        s.update(&jobs, &fetcher, cap, &rig);
        assert!(s.entries[&id].stage == Stage::Reading);
        // the file is gone
        s.on_cache(id, None);
        let e = &s.entries[&id];
        assert!(e.wanted_lods.is_empty() && e.held.contains(&2));
        s.update(&jobs, &fetcher, cap, &rig);
        assert_eq!(s.requests, 0);
        // calm: downloaded
        s.set_hold(false, start + AFTER);
        s.update(&jobs, &fetcher, cap, &rig);
        assert_eq!((s.entries[&id].stage == Stage::Fetching, s.requests), (true, 1));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Let go, its header known: a download from the start of the asset
    /// that is no mesh is refused as at a first visit, neither held nor
    /// saved.
    #[test]
    fn a_part_from_the_start_that_is_no_mesh_is_refused_with_its_header_known() {
        let asset = crate::scene::physics_shapes::demo_asset(false).expect("asset");
        let header = aurora_assets::parse_mesh_header(&asset).expect("header");
        let mut s = streamer();
        let id = Uuid::from_u128(1);
        s.want_physics(id, true);
        let e = s.entries.get_mut(&id).expect("entry");
        (e.header, e.stage) = (Some(header.clone()), Stage::Fetching);
        let mut page = MeshBytes::default();
        page.add(0, Arc::new(b"<html>try again later</html>".repeat(200)));
        assert!(!s.keep(id, super::super::arrival(page, Some(header.clone()), false), true));
        assert!(s.entries[&id].bytes.is_empty());

        // the start of the mesh itself is kept
        let mut start = MeshBytes::default();
        start.add(0, Arc::new(asset[..asset.len() / 2].to_vec()));
        assert!(s.keep(id, super::super::arrival(start, Some(header), false), true));
        assert!(!s.entries[&id].bytes.is_empty());
    }

    /// A lighter version of the high level asked for while the scene loads,
    /// tried from the disk cache alone because its blocks let go are on
    /// disk: the mesh file gone, it waits like the others.
    #[test]
    fn a_lighter_high_level_tried_from_disk_waits_after_a_cache_miss() {
        let dir = std::env::temp_dir().join(format!("aurora-mesh-idle-{}", Uuid::new_v4()));
        let mut s = MeshStreamer::new(dir.clone());
        s.idle.budget = 0;
        let (jobs, _rx) = Jobs::new();
        let rt = tokio::runtime::Builder::new_current_thread().build().expect("runtime");
        let (fetcher, _results) = aurora_net::Fetcher::new(rt.handle(), reqwest::Client::new(), 1, Default::default());
        let rig = crate::scene::avatar::AvatarLibrary::load().rig.clone();
        let cap = Some("https://assets.example/cap");
        let asset = crate::scene::physics_shapes::demo_asset(false).expect("asset");
        let header = aurora_assets::parse_mesh_header(&asset).expect("header");
        let start = Instant::now();
        let id = drawn(&mut s, 1);
        let e = s.entries.get_mut(&id).expect("entry");
        e.header = Some(header);
        e.bytes = MeshBytes::whole(Arc::new(asset));
        e.made[super::super::made_slot(3, 0)].store(super::super::MADE_UPLOADED, Ordering::Relaxed);
        left(&mut s, id, start);
        assert_eq!(s.let_idle_go(start + AFTER).len(), 1);

        s.after_load = true;
        s.set_hold(true, start + AFTER);
        s.want_variant(id, 3, 1);
        let lighter = super::super::wanted_code(3, 1);
        let e = &s.entries[&id];
        assert!(e.kept_tries != 0 && e.wanted_lods.contains(&lighter), "tried");
        s.update(&jobs, &fetcher, cap, &rig);
        assert!(s.entries[&id].stage == Stage::Reading);
        // the file is gone
        s.on_cache(id, None);
        let e = &s.entries[&id];
        assert!(e.wanted_lods.is_empty() && e.held.contains(&lighter) && e.kept_tries == 0);
        s.update(&jobs, &fetcher, cap, &rig);
        assert_eq!(s.requests, 0);
        // calm: downloaded
        s.set_hold(false, start + AFTER);
        s.update(&jobs, &fetcher, cap, &rig);
        assert_eq!((s.entries[&id].stage == Stage::Fetching, s.requests), (true, 1));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A level asked for again after its mesh was let go, held back while
    /// the scene loads, its file gone meanwhile: once let go, downloaded.
    #[test]
    fn a_level_held_back_during_the_read_back_goes_on_after_a_cache_miss() {
        let dir = std::env::temp_dir().join(format!("aurora-mesh-idle-{}", Uuid::new_v4()));
        let mut s = MeshStreamer::new(dir.clone());
        s.idle.budget = 0;
        let (jobs, rx) = Jobs::new();
        let rt = tokio::runtime::Builder::new_current_thread().build().expect("runtime");
        let (fetcher, _results) = aurora_net::Fetcher::new(rt.handle(), reqwest::Client::new(), 1, Default::default());
        let rig = crate::scene::avatar::AvatarLibrary::load().rig.clone();
        let asset = crate::scene::physics_shapes::demo_asset(false).expect("asset");
        let id = Uuid::from_u128(1);
        MeshBytes::whole(Arc::new(asset))
            .save(&super::super::cache_path(&dir, &id).expect("path"))
            .expect("saved");
        let cap = Some("https://assets.example/cap");
        s.want_physics(id, true);
        s.update(&jobs, &fetcher, cap, &rig);
        loop {
            match rx.recv_timeout(Duration::from_secs(30)).expect("job result") {
                JobResult::MeshCache { id, arrival } => break s.on_cache(id, arrival.map(|a| *a)),
                _ => continue,
            }
        }
        s.want_physics(id, false);
        assert_eq!(s.let_idle_go(Instant::now() + AFTER * 2).len(), 1);

        // asked for while calm: read back
        s.entries.get_mut(&id).expect("entry").wanted_lods.insert(3);
        s.update(&jobs, &fetcher, cap, &rig);
        assert!(s.entries[&id].stage == Stage::Reading);
        // the scene loads: the level waits (`set_hold`)
        let since = Instant::now();
        let e = s.entries.get_mut(&id).expect("entry");
        e.wanted_lods.remove(&3);
        e.held.insert(3);
        e.held_since = Some(since);
        s.held.push_back((id, since));
        // the file is gone
        s.on_cache(id, None);
        assert!(s.let_go_of(id, since, false));
        assert!(s.entries[&id].has_work());
        s.update(&jobs, &fetcher, cap, &rig);
        assert_eq!((s.entries[&id].stage == Stage::Fetching, s.requests), (true, 1));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A grid with one asset: what the streamer asks for is answered from
    /// it, and what the jobs give back is handed to the streamer.
    struct Grid {
        jobs: Jobs,
        rx: crossbeam_channel::Receiver<JobResult>,
        _rt: tokio::runtime::Runtime,
        fetcher: aurora_net::Fetcher,
        rig: Arc<crate::scene::anim::Rig>,
        asset: Vec<u8>,
    }

    /// The vertices, the weights (both as text) and the indices of each face.
    type Faces = Vec<(String, String, Vec<u16>)>;

    impl Grid {
        fn new(asset: impl FnOnce(&crate::scene::avatar::AvatarLibrary) -> Vec<u8>) -> Self {
            let lib = crate::scene::avatar::AvatarLibrary::load();
            let (jobs, rx) = Jobs::with_parallelism(4);
            let rt = tokio::runtime::Builder::new_current_thread().build().expect("runtime");
            let (fetcher, _results) = aurora_net::Fetcher::new(rt.handle(), reqwest::Client::new(), 1, Default::default());
            Grid {
                jobs,
                rx,
                _rt: rt,
                fetcher,
                rig: lib.rig.clone(),
                asset: asset(&lib),
            }
        }

        /// Frames until `done`, or a level of `id` is built: its faces, and
        /// whether the job that read the asset went on to build it.
        fn frames(&self, s: &mut MeshStreamer, id: Uuid, done: impl Fn(&MeshEntry) -> bool) -> Option<(Faces, bool)> {
            let until = Instant::now() + Duration::from_secs(30);
            let mut went_on = false;
            while !done(&s.entries[&id]) {
                assert!(Instant::now() < until, "the mesh never came");
                s.update(&self.jobs, &self.fetcher, Some("https://assets.example/cap"), &self.rig);
                for (key, range) in s.entries[&id].inflight.clone() {
                    if !s.by_key.contains_key(&key) {
                        continue; // answered, still parsed
                    }
                    let (start, len) = range.map_or((0, self.asset.len()), |r| s.entries[&id].bytes.request(r));
                    let reply = aurora_net::FetchResult {
                        key,
                        status: if range.is_some() { 206 } else { 200 },
                        complete: range.is_none(),
                        total: None,
                        offset: start as u64,
                        data: Ok(self.asset[start..(start + len).min(self.asset.len())].to_vec()),
                        cancelled: false,
                    };
                    s.on_mesh_reply(reply, &self.jobs, &self.rig);
                }
                match self.rx.recv_timeout(Duration::from_millis(5)) {
                    Ok(JobResult::MeshCache { id, arrival }) => {
                        went_on |= arrival.as_ref().is_some_and(|a| a.started_high.is_some());
                        s.on_cache(id, arrival.map(|a| *a));
                    }
                    Ok(JobResult::MeshPart { id, arrival }) => {
                        went_on |= arrival.started_high.is_some();
                        s.on_part(id, *arrival, &self.jobs);
                    }
                    Ok(JobResult::Geometry { key, geom, .. }) => {
                        let crate::scene::GeomKey::Mesh { id, lod, alt } = key else {
                            panic!("not a mesh");
                        };
                        assert!(s.on_geometry_done(&id, lod, alt, geom.mesh_build));
                        let faces = geom.faces.iter().flatten().map(|f| match f {
                            crate::scene::jobs::FaceUpload::Memory(g) => {
                                (format!("{:?}", g.vertices), format!("{:?}", g.skin), g.indices.to_vec())
                            }
                            crate::scene::jobs::FaceUpload::Staged(_) => panic!("there is no device"),
                        });
                        return Some((faces.collect(), went_on));
                    }
                    _ => {}
                }
            }
            None
        }

        /// The level `lod` as built from the asset, never let go.
        fn reference(&self, lod: u8) -> Faces {
            let mut s = MeshStreamer::new(PathBuf::new());
            let id = Uuid::from_u128(99);
            s.want_variant(id, lod, 0);
            let (faces, _) = self.frames(&mut s, id, |_| false).expect("built");
            assert!(!faces.is_empty());
            faces
        }
    }

    /// Downloaded whole and built by the job that read it, its file still
    /// waiting for the writer when its time to go comes: what is written is
    /// the mesh, and it comes back from there as it was.
    #[test]
    fn a_mesh_whose_file_waits_for_the_writer_comes_back_as_it_was() {
        let dir = std::env::temp_dir().join(format!("aurora-mesh-idle-{}", Uuid::new_v4()));
        let grid = Grid::new(super::super::tests::rigged_asset);
        let reference = grid.reference(3);
        let mut s = MeshStreamer::new(dir.clone());
        s.idle.budget = 0;
        // the writer is busy
        let (release, busy) = crossbeam_channel::bounded::<()>(1);
        assert!(grid.jobs.try_raw_write(usize::MAX, || move || {
            let _ = busy.recv();
        }));
        let id = Uuid::from_u128(1);
        s.want_variant(id, 3, 0);
        let (faces, went_on) = grid.frames(&mut s, id, |_| false).expect("built");
        assert!(went_on && faces == reference);
        assert!(s.entries[&id].save_pending && s.entries[&id].bytes.is_whole());

        let start = Instant::now();
        left(&mut s, id, start);
        let early = s.let_idle_go(start + AFTER * 2).len();
        release.send(()).expect("writer");
        let until = Instant::now() + Duration::from_secs(30);
        while s.submit_saves(&grid.jobs) != 0 {
            assert!(Instant::now() < until, "the writer never came back");
            std::thread::sleep(Duration::from_millis(1));
        }
        written(&s, id);
        assert_eq!(early + s.let_idle_go(start + AFTER * 4).len(), 1);
        assert!(s.entries[&id].bytes.is_empty());

        s.want_variant(id, 3, 0);
        let (faces, went_on) = grid.frames(&mut s, id, |_| false).expect("built again");
        assert_eq!(s.requests, 1, "it was downloaded a second time");
        assert!(faces == reference && !went_on);
        let bytes = std::mem::take(&mut s.entries.get_mut(&id).expect("entry").bytes);
        assert!(bytes.is_whole() && *bytes.into_parts()[0].1 == grid.asset);
        assert_eq!(early, 0, "let go before its file was written");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Only its start downloaded, and kept from the writer for the blocks
    /// that follow, when its time to go comes: wanted again, the rest is
    /// asked for from where that start ends.
    #[test]
    fn a_mesh_let_go_after_its_start_goes_on_from_there() {
        let dir = std::env::temp_dir().join(format!("aurora-mesh-idle-{}", Uuid::new_v4()));
        let grid = Grid::new(|_| crate::demo::lod_repair::asset(false).expect("asset").0);
        let reference = grid.reference(0);
        let mut s = MeshStreamer::new(dir.clone());
        s.idle.budget = 0;
        let id = Uuid::from_u128(1);
        s.want_variant(id, 0, 0);
        assert!(grid.frames(&mut s, id, |e| !e.bytes.is_empty()).is_none());
        let held = s.entries[&id].bytes.ranges();
        assert_eq!(held, [(0, 8 << 10)]);
        assert!(s.entries[&id].save_after.is_some());

        let start = Instant::now();
        left(&mut s, id, start);
        let early = s.let_idle_go(start + AFTER * 2).len();
        s.save_due(&grid.jobs, start + AFTER * 2);
        written(&s, id);
        assert_eq!(early + s.let_idle_go(start + AFTER * 4).len(), 1);
        assert!(s.entries[&id].bytes.is_empty());

        s.want_variant(id, 0, 0);
        let (faces, _) = grid.frames(&mut s, id, |_| false).expect("built");
        assert!(faces == reference);
        assert_eq!(s.requests, 2, "its start was downloaded a second time");
        assert!(s.downloaded <= grid.asset.len() as u64);
        let bytes = std::mem::take(&mut s.entries.get_mut(&id).expect("entry").bytes);
        for (at, part) in bytes.into_parts() {
            assert!(grid.asset[at..at + part.len()] == **part);
        }
        assert_eq!(early, 0, "let go before its file was written");
        let _ = std::fs::remove_dir_all(&dir);
    }
}

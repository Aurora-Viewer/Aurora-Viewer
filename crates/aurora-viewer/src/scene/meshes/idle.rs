//! The files of the meshes that nothing uses any more.
//!
//! They stayed in memory until the end of the session: after a tour of a
//! quarter of an hour, 55,000 meshes held 3.3 GB. Those of the place just left
//! are of use at the return, which reads nothing from the disk then: they stay,
//! up to a part of the PC's memory. Past it the ones unused for the longest
//! leave. What is known of their meshes stays (header, skin): something that
//! wants one again has its file read from the disk cache.

use std::collections::VecDeque;

use super::{FastMap, Jobs, MeshBytes, MeshEntry, MeshStreamer, Ordering, Stage, Uuid, finest_in};

/// A frame looks at so many of them at most.
const AT_ONCE: usize = 256;

/// What those files may hold together: a sixteenth of the PC's `memory`, from
/// 128 MB to 1 GB. `asked` is `AURORA_MESH_IDLE_MB`.
fn room(memory: Option<u64>, asked: Option<&str>) -> usize {
    const MB: u64 = 1 << 20;
    let bytes = match asked.and_then(|mb| mb.trim().parse::<u64>().ok()) {
        Some(mb) => mb.saturating_mul(MB),
        None => (memory.unwrap_or(0) / 16).clamp(128 * MB, 1024 * MB),
    };
    usize::try_from(bytes).unwrap_or(usize::MAX)
}

pub(super) struct Idle {
    /// The meshes found unused, in that order (`MeshEntry::idle`: its number
    /// here, so long as nothing has used it since).
    queue: VecDeque<(u32, Uuid)>,
    last: u32,
    room: usize,
    /// The bytes that are to leave.
    excess: usize,
    /// The files that left since the last pass, and their bytes.
    left: (usize, usize),
}

impl Default for Idle {
    fn default() -> Self {
        let memory = crate::sys_probe::system_memory().map(|m| m.total);
        Idle {
            queue: VecDeque::new(),
            last: 0,
            room: room(memory, std::env::var("AURORA_MESH_IDLE_MB").ok().as_deref()),
            excess: 0,
            left: (0, 0),
        }
    }
}

impl Idle {
    /// The pass over the meshes (`MeshStreamer::count_held`) comes to this one.
    pub(super) fn seen(&mut self, id: Uuid, e: &mut MeshEntry, unused: bool) {
        if !unused {
            e.idle = 0;
        } else if e.idle == 0 {
            self.last = self.last.checked_add(1).unwrap_or(1);
            e.idle = self.last;
            self.queue.push_back((self.last, id));
        }
    }

    /// The pass is over: so many bytes are of no use. Without a disk cache
    /// (`kept` false) they all stay, as nothing could give them back but the
    /// network.
    pub(super) fn counted(&mut self, bytes: usize, unused: usize, kept: bool, entries: &FastMap<Uuid, MeshEntry>) {
        self.excess = if kept { unused.saturating_sub(self.room) } else { 0 };
        // (those that something used since they were listed are still there)
        if self.queue.len() > 2 * entries.len() + 1024 {
            self.queue.retain(|(number, id)| entries.get(id).is_some_and(|e| e.idle == *number));
        }
        let (files, gone) = std::mem::take(&mut self.left);
        if files > 0 {
            log::info!(
                "mesh files: {files} that nothing used left the memory ({} MB), {} MB stay, of which {} MB unused",
                gone >> 20,
                bytes >> 20,
                unused >> 20
            );
        }
    }
}

impl MeshEntry {
    /// Its file is in the disk cache alone, or on its way back from there.
    pub(super) fn rests(&self) -> bool {
        self.header.is_some() && matches!(self.stage, Stage::New | Stage::Reading)
    }

    /// Its file leaves the memory. None: something uses it, or the disk cache
    /// does not have it.
    fn rest(&mut self) -> Option<MeshBytes> {
        let waits = self.save_pending || self.save_after.is_some() || self.saving.strong_count() != 0;
        let saved = !waits && !self.unsaved.load(Ordering::Acquire);
        (saved && self.stage == Stage::Known && self.unused()).then(|| {
            self.stage = Stage::New;
            self.rested = self.header.as_ref().and_then(|header| finest_in(header, &self.bytes));
            std::mem::take(&mut self.bytes)
        })
    }
}

impl MeshStreamer {
    /// The files past the room leave, a few at each frame.
    pub(super) fn rest(&mut self, jobs: &Jobs) {
        let mut gone = Vec::new();
        for _ in 0..AT_ONCE {
            if self.idle.excess == 0 {
                break;
            }
            let Some((number, id)) = self.idle.queue.pop_front() else {
                self.idle.excess = 0;
                break;
            };
            let Some(e) = self.entries.get_mut(&id).filter(|e| e.idle == number) else {
                continue;
            };
            // (the next pass lists again one that stays)
            e.idle = 0;
            if let Some(bytes) = e.rest() {
                let held = bytes.held();
                self.idle.excess = self.idle.excess.saturating_sub(held);
                self.idle.left = (self.idle.left.0 + 1, self.idle.left.1 + held);
                gone.push(bytes);
            }
        }
        if !gone.is_empty() {
            jobs.discard(gone);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    use super::super::tests::{asset_of, failed, idle_fetcher, reply, rigged_asset, take_part};
    use super::super::{HeldBytes, NoFaces, arrival, cache_path};
    use super::*;
    use crate::object_stage::{self, Group, Input, Place};
    use crate::scene::jobs::JobResult;
    use crate::scene::mesh_pack;

    fn id(n: u128) -> Uuid {
        Uuid::from_u128(n)
    }

    /// Meshes of 100 bytes over a cache folder, which goes at the end.
    struct Bench {
        dir: PathBuf,
        s: MeshStreamer,
        jobs: Jobs,
        results: crossbeam_channel::Receiver<JobResult>,
    }

    impl Drop for Bench {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    impl Bench {
        /// `meshes` that the scene draws, their levels built.
        fn new(room: usize, meshes: std::ops::RangeInclusive<u128>) -> Self {
            let dir = std::env::temp_dir().join(format!("aurora-mesh-idle-{}", Uuid::new_v4()));
            let mut s = MeshStreamer::new(dir.clone());
            s.idle.room = room;
            for n in meshes {
                let e = s.entries.entry(id(n)).or_default();
                (e.bytes, e.stage, e.in_scene) = (MeshBytes::whole(Arc::new(vec![0; 100])), Stage::Known, true);
            }
            let (jobs, results) = Jobs::new();
            Bench { dir, s, jobs, results }
        }

        fn of(&mut self, n: u128) -> &mut MeshEntry {
            self.s.entries.get_mut(&id(n)).expect("a mesh")
        }

        /// A whole pass over the meshes, then as many frames as it takes.
        fn pass(&mut self) -> Vec<u128> {
            while !self.s.count_held() {}
            while self.s.idle.excess > 0 {
                self.s.rest(&self.jobs);
            }
            self.held()
        }

        /// Those whose file is in memory.
        fn held(&self) -> Vec<u128> {
            let held = self.s.entries.iter().filter(|(_, e)| !e.bytes.is_empty());
            let mut held: Vec<u128> = held.map(|(id, _)| id.as_u128()).collect();
            held.sort_unstable();
            held
        }

        fn leaves(&mut self, n: u128) {
            self.s.leave_scene(&id(n));
        }
    }

    #[test]
    fn those_unused_for_the_longest_leave_past_the_room() {
        let mut b = Bench::new(250, 1..=5);
        assert_eq!(b.pass(), [1, 2, 3, 4, 5]);
        b.leaves(4);
        assert_eq!(b.pass(), [1, 2, 3, 4, 5]);
        b.leaves(2);
        assert_eq!(b.pass(), [1, 2, 3, 4, 5]);
        b.leaves(5);
        assert_eq!(b.pass(), [1, 2, 3, 5]);
        b.leaves(1);
        assert_eq!(b.pass(), [1, 3, 5]);
        assert_eq!(b.pass(), [1, 3, 5]);
        assert_eq!(
            b.s.held_bytes(),
            HeldBytes {
                meshes: 3,
                bytes: 300,
                unused: 200
            }
        );
    }

    #[test]
    fn a_new_use_starts_its_turn_over() {
        for seen in [true, false] {
            let mut b = Bench::new(250, 1..=3);
            for n in [1, 2] {
                b.leaves(n);
                b.pass();
            }
            // drawn again, then no more: whether a pass came meanwhile or not
            b.s.want_variant(id(1), 3, 0);
            if seen {
                b.pass();
            }
            b.leaves(1);
            b.leaves(3);
            assert_eq!(b.pass(), [1, 3], "{seen}");
        }
    }

    #[test]
    fn what_is_of_use_stays_and_what_the_disk_does_not_have() {
        let mut b = Bench::new(0, 1..=9);
        (2..=9).for_each(|n| b.leaves(n));
        b.of(2).local = true;
        b.s.want_physics(id(3), true);
        b.s.want(id(4), 3);
        b.of(5).save_pending = true;
        b.of(6).save_after = Some(Instant::now());
        let writer = Arc::new(());
        b.of(7).saving = Arc::downgrade(&writer);
        b.of(8).stage = Stage::Failed;
        assert_eq!(b.pass(), [1, 2, 3, 4, 5, 6, 7, 8]);
        // each reason ends
        b.s.want_physics(id(3), false);
        b.of(4).external = 0;
        b.of(4).wanted_lods.clear();
        b.of(5).save_pending = false;
        b.of(6).save_after = None;
        drop(writer);
        b.of(8).stage = Stage::Known;
        assert_eq!(b.pass(), [1, 2]);
    }

    /// The disk is full, or its folder is lost: what it could not take stays, until
    /// it does.
    #[test]
    fn one_that_could_not_be_saved_stays() {
        let mut b = Bench::new(0, 1..=1);
        let save = |b: &mut Bench| {
            b.s.save_raw(&b.jobs, id(1));
            assert!(b.jobs.finish_with_mesh_saves(Duration::from_secs(60), || b.s.submit_saves(&b.jobs)));
        };
        // (a file in the place of the folder)
        let folder = b.dir.join("mesh");
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&b.dir).expect("a folder");
        std::fs::write(&folder, b"").expect("a file");
        save(&mut b);
        b.leaves(1);
        assert_eq!(b.pass(), [1]);
        std::fs::remove_file(&folder).expect("the file goes");
        std::fs::create_dir(&folder).expect("a folder");
        save(&mut b);
        assert!(b.pass().is_empty());
    }

    #[test]
    fn without_a_disk_cache_they_all_stay() {
        let mut b = Bench::new(0, 1..=3);
        b.s.tangents = Arc::new(super::super::tangent_cache::Store::new(PathBuf::new(), None));
        b.leaves(1);
        assert_eq!(b.pass(), [1, 2, 3]);
    }

    #[test]
    fn a_frame_looks_at_a_few_of_them() {
        let mut b = Bench::new(0, 1..=600);
        (1..=600).for_each(|n| b.leaves(n));
        while !b.s.count_held() {}
        let left: Vec<usize> = (0..4)
            .map(|_| {
                b.s.rest(&b.jobs);
                b.held().len()
            })
            .collect();
        assert_eq!(left, [344, 88, 0, 0]);
        assert_eq!(b.s.idle.left, (600, 60_000));
        assert!(b.s.idle.queue.is_empty() && b.s.idle.excess == 0);
    }

    /// Something comes and goes, and the room is never full: their list does
    /// not grow for all that.
    #[test]
    fn the_list_holds_each_of_them_once() {
        let mut b = Bench::new(1000, 1..=3);
        for _ in 0..1200 {
            b.of(1).in_scene = true;
            b.pass();
            b.leaves(1);
            b.pass();
        }
        assert!(b.s.idle.queue.len() < 1031, "{}", b.s.idle.queue.len());
        b.s.idle.room = 0;
        assert_eq!(b.pass(), [2, 3]);
    }

    /// Of a mesh whose file left the memory, what is known stays; wanted again,
    /// the file is read from the disk, and only then from the network.
    #[test]
    fn one_that_left_is_read_from_the_disk_when_it_is_wanted() {
        let (_runtime, fetcher) = idle_fetcher();
        let library = crate::scene::avatar::AvatarLibrary::load();
        let whole = MeshBytes::whole(Arc::new(rigged_asset(&library)));
        let cap = Some("https://assets.example/cap");
        for on_disk in [true, false] {
            let mut b = Bench::new(0, 1..=1);
            let path = cache_path(&b.dir, &id(1)).expect("a cache folder");
            if on_disk {
                whole.save(&path).expect("saved");
            }
            b.of(1).bytes = MeshBytes::default();
            assert!(b.s.keep(id(1), arrival(whole.clone(), None, true), true));
            let (faces, revision) = (b.s.face_count(&id(1)), b.s.skin_revision(&id(1)));
            b.s.changed_meta.clear();
            b.leaves(1);
            assert!(b.pass().is_empty() && b.of(1).rests());
            assert!(faces.is_some() && b.s.face_count(&id(1)) == faces);
            assert!(revision > 0 && b.s.skin_revision(&id(1)) == revision && b.s.skin(&id(1)).is_some());
            assert_eq!(b.s.counts(), (1, 0, 0));
            // nothing wants it: it is not read
            b.s.update(&b.jobs, &fetcher, cap, &library.rig);
            assert!(b.of(1).stage == Stage::New && b.jobs.pending() == 0);

            b.s.want_variant(id(1), 0, 0);
            b.s.update(&b.jobs, &fetcher, cap, &library.rig);
            assert!(b.of(1).stage == Stage::Reading && b.of(1).rests());
            let read = b.results.recv_timeout(Duration::from_secs(60)).expect("a result");
            let JobResult::MeshCache { arrival, .. } = read else {
                panic!("the file first");
            };
            b.s.on_cache(id(1), 0, arrival.map(|a| *a));
            assert_eq!(b.held() == [1], on_disk);
            assert_eq!(b.of(1).stage, if on_disk { Stage::Known } else { Stage::ToFetch });
            assert_eq!(b.s.skin_revision(&id(1)), revision);
            assert!(b.s.changed_meta.is_empty(), "nothing new is known of it");
            b.s.update(&b.jobs, &fetcher, cap, &library.rig);
            assert_eq!(b.s.requests, u64::from(!on_disk));
            assert_eq!(b.of(1).building.len(), usize::from(on_disk));
        }
    }

    /// Neither the memory nor the disk has the file any more, and the server
    /// fails now and then: it is asked for until it comes.
    #[test]
    fn one_that_the_disk_lost_is_asked_again_after_a_failure() {
        let (_runtime, fetcher) = idle_fetcher();
        let library = crate::scene::avatar::AvatarLibrary::load();
        let asset = rigged_asset(&library);
        let cap = Some("https://assets.example/cap");
        let mut b = Bench::new(0, 1..=1);
        b.of(1).bytes = MeshBytes::default();
        let whole = MeshBytes::whole(Arc::new(asset.clone()));
        assert!(b.s.keep(id(1), arrival(whole, None, true), true));
        b.leaves(1);
        assert!(b.pass().is_empty());
        b.s.want_variant(id(1), 0, 0);
        b.s.update(&b.jobs, &fetcher, cap, &library.rig);
        let read = b.results.recv_timeout(Duration::from_secs(60)).expect("a result");
        assert!(matches!(read, JobResult::MeshCache { arrival: None, .. }));
        b.s.on_cache(id(1), 0, None);
        for attempt in 1..=6 {
            b.s.update(&b.jobs, &fetcher, cap, &library.rig);
            assert_eq!(b.s.requests, attempt, "one request until the retry time");
            let (key, _) = b.of(1).inflight[0];
            b.s.on_fetch(failed(key, 503), &b.jobs);
            assert_eq!(b.s.counts().1, 0, "nothing is under way");
            b.s.update(&b.jobs, &fetcher, cap, &library.rig);
            b.of(1).retry_at = Some(Instant::now());
        }
        b.s.update(&b.jobs, &fetcher, cap, &library.rig);
        let (key, range) = b.of(1).inflight[0];
        let (start, len) = range.expect("a part of it");
        b.s.on_fetch(reply(key, &asset[start..asset.len().min(start + len)], start), &b.jobs);
        take_part(&mut b.s, &b.jobs, &b.results);
        assert!(b.of(1).buildable() && !b.s.failed(&id(1)));
    }

    /// What comes first of a mesh that has two levels: all but the finest.
    fn coarse(asset: &[u8]) -> MeshBytes {
        let header = aurora_assets::parse_mesh_header(asset).expect("a header");
        let mut some = MeshBytes::default();
        for (start, len) in [Some((0, header.header_size)), header.skin, header.lods[2]].into_iter().flatten() {
            some.add(start, Arc::new(asset[start..start + len].to_vec()));
        }
        some
    }

    /// The disk had lost it, and only its coarse levels came again: once it has left, it
    /// is not looked for at a level that the disk does not have.
    #[test]
    fn one_that_comes_back_coarser_is_known_by_that_level() {
        let asset = asset_of(&crate::scene::avatar::AvatarLibrary::load(), false, 2);
        let mut b = Bench::new(0, 1..=1);
        b.of(1).bytes = MeshBytes::default();
        for (bytes, lod) in [(MeshBytes::whole(Arc::new(asset.clone())), 3), (coarse(&asset), 2)] {
            let path = cache_path(&b.dir, &id(1)).expect("a cache folder");
            let _ = std::fs::remove_file(&path);
            bytes.save(&path).expect("saved");
            (b.of(1).stage, b.of(1).in_scene) = (Stage::Fetching, true);
            assert!(b.s.keep(id(1), arrival(bytes, None, true), true));
            b.leaves(1);
            assert!(b.pass().is_empty() && b.of(1).rests());
            let (finest, faces) = b.s.finest_held(&id(1)).expect("a level");
            assert_eq!(finest, lod);
            assert!(faces().is_ok_and(|faces| !faces.is_empty()));
        }
    }

    /// The maps go on drawing what it is seen as from above.
    #[test]
    fn the_triangles_of_one_that_left_are_read_from_the_disk() {
        let library = crate::scene::avatar::AvatarLibrary::load();
        let whole = MeshBytes::whole(Arc::new(asset_of(&library, false, 1)));
        let triangles = |b: &Bench| {
            let (lod, faces) = b.s.finest_held(&id(1)).expect("a level");
            let faces = faces().map(|faces| faces.into_iter().map(|f| (f.positions, f.indices)).collect::<Vec<_>>());
            (lod, faces)
        };
        // from a file of its own, then from the pack of the meshes
        let store = mesh_pack::Bench::new();
        for pack in [None, Some(store.pack())] {
            let mut b = Bench::new(0, 1..=1);
            b.s.pack = pack;
            b.of(1).bytes = MeshBytes::default();
            assert!(b.s.keep(id(1), arrival(whole.clone(), None, true), true));
            let held = triangles(&b);
            assert!(held.0 == 3 && held.1.as_ref().is_ok_and(|faces| !faces.is_empty()));
            b.leaves(1);
            assert!(b.pass().is_empty() && b.of(1).rests());
            // (the disk does not have it)
            assert_eq!(triangles(&b), (3, Err(NoFaces::Gone)));
            let path = cache_path(&b.dir, &id(1)).expect("a cache folder");
            mesh_pack::save(b.s.pack.as_deref(), &path, &id(1), &whole);
            assert_eq!(path.exists(), b.s.pack.is_none());
            assert!(triangles(&b) == held);
        }
    }

    /// An object in the 3D view of Inspect and Area Search. Its mesh is the only one of
    /// the bench: the scene may have no use for what the window lists.
    struct View {
        b: Bench,
        world: crate::world::World,
        scene: crate::scene::Scene,
        group: Group,
    }

    impl View {
        const MESH: u128 = crate::demo::ANIMESH_MESH.as_u128();

        fn new() -> View {
            let library = Arc::new(crate::scene::avatar::AvatarLibrary::load());
            let mut world = crate::world::World::new(library.clone());
            for event in crate::demo::events().into_iter().chain(crate::demo::animesh_events()) {
                world.apply(event);
            }
            let (root, object) = world.objects.iter().find(|(_, o)| o.key.local_id == 9200).expect("an animesh");
            let group = Group {
                root: object.full_id,
                prims: crate::build::family(&world, root),
            };
            let mut b = Bench::new(0, View::MESH..=View::MESH);
            b.of(View::MESH).bytes = MeshBytes::default();
            let scene = crate::scene::Scene::new(b.dir.clone(), library);
            View { b, world, scene, group }
        }

        /// The memory has this of the mesh.
        fn comes(&mut self, bytes: MeshBytes) {
            self.b.of(View::MESH).stage = Stage::Fetching;
            assert!(self.b.s.keep(id(View::MESH), arrival(bytes, None, true), true));
        }

        fn leaves(&mut self) {
            self.b.leaves(View::MESH);
            assert!(self.b.pass().is_empty() && self.b.of(View::MESH).rests());
        }

        fn input(&mut self) -> Input {
            std::mem::swap(&mut self.scene.meshes, &mut self.b.s);
            let input = Input::capture(&self.world, &self.scene, std::slice::from_ref(&self.group), Place::World);
            std::mem::swap(&mut self.scene.meshes, &mut self.b.s);
            input
        }

        fn update(&mut self, stage: &mut object_stage::Stage, now: Instant) {
            let (group, ctx) = (self.group.clone(), egui::Context::default());
            std::mem::swap(&mut self.scene.meshes, &mut self.b.s);
            let of = |_: &Uuid| Some(group.clone());
            stage.update(&self.world, &self.scene, &[group.root], of, Place::World, &ctx, now);
            std::mem::swap(&mut self.scene.meshes, &mut self.b.s);
        }
    }

    #[test]
    fn one_that_left_is_shown_in_the_3d_view() {
        let mut view = View::new();
        let whole = MeshBytes::whole(Arc::new(rigged_asset(&view.world.avatar_lib)));
        let file = cache_path(&view.b.dir, &id(View::MESH)).expect("a cache folder");
        whole.save(&file).expect("saved");
        view.comes(whole);
        let shown = |view: &mut View| {
            let input = view.input();
            let key = input.key;
            let model = input.prepare(&view.world.avatar_lib, None).model.expect("the animesh").model;
            (key, model.parts.iter().map(|part| part.vertices.len()).collect::<Vec<_>>())
        };
        let held = shown(&mut view);
        view.leaves();
        assert_eq!(shown(&mut view), held);
    }

    /// Two levels of a mesh may have blocks of the same length.
    #[test]
    fn a_finer_level_makes_another_model_in_the_3d_view() {
        let mut view = View::new();
        let asset = asset_of(&view.world.avatar_lib, true, 2);
        let header = aurora_assets::parse_mesh_header(&asset).expect("a header");
        assert_eq!(header.lods[2].expect("a level").1, header.lods[3].expect("another one").1);
        view.comes(coarse(&asset));
        let before = view.input().key;
        view.comes(MeshBytes::whole(Arc::new(asset)));
        assert_ne!(view.input().key, before);
    }

    /// What the 3D view has of a mesh stays until something finer comes: while it is
    /// downloaded again, its coarse levels first, and when the disk has lost the finer one.
    #[test]
    fn one_that_is_lost_stays_as_it_was_in_the_3d_view() {
        let mut view = View::new();
        let (mesh, asset) = (id(View::MESH), asset_of(&view.world.avatar_lib, true, 2));
        let whole = MeshBytes::whole(Arc::new(asset.clone()));
        let mut shown = None;
        let mut shows = |view: &mut View| {
            let made = view.input().prepare(&view.world.avatar_lib, shown.as_ref());
            shown = made.model;
            (shown.as_ref().and_then(|model| model.level_of(&mesh)), made.gone.len())
        };
        view.comes(coarse(&asset));
        assert_eq!(shows(&mut view), (Some(2), 0));
        // (the view did not look while the memory had it)
        view.comes(whole.clone());
        view.leaves();
        assert_eq!(shows(&mut view), (Some(2), 1));
        view.comes(whole);
        assert_eq!(shows(&mut view), (Some(3), 0));
        view.leaves();
        view.b.of(View::MESH).stage = Stage::Fetching;
        assert!(view.b.s.finest_level(&mesh).is_none());
        assert_eq!(shows(&mut view), (Some(3), 0));
        view.comes(coarse(&asset));
        assert_eq!(shows(&mut view), (Some(3), 0));
    }

    /// Neither the memory nor the disk has it: the view does without, and does not make
    /// its model again until one of them does.
    #[test]
    fn one_that_the_disk_lost_comes_back_in_the_3d_view() {
        for disk in [false, true] {
            let mut view = View::new();
            let whole = MeshBytes::whole(Arc::new(rigged_asset(&view.world.avatar_lib)));
            view.comes(whole.clone());
            view.leaves();
            let (mut stage, begin) = (object_stage::Stage::default(), Instant::now());
            let mut looks = 0;
            // looks until that many models were made, and some more times (every second: the
            // disk is asked again meanwhile)
            let mut look = |view: &mut View, models: u64| {
                let mut more = 40;
                while more > 0 && begin.elapsed() < Duration::from_secs(60) {
                    looks += 1;
                    view.update(&mut stage, begin + Duration::from_secs(looks));
                    more -= usize::from(stage.serial() >= models);
                    std::thread::sleep(Duration::from_millis(2));
                }
                (stage.serial(), stage.model().is_ok())
            };
            assert_eq!(look(&mut view, 1), (1, false));
            if disk {
                let file = cache_path(&view.b.dir, &id(View::MESH)).expect("a cache folder");
                whole.save(&file).expect("saved");
            } else {
                view.comes(whole);
            }
            assert_eq!(look(&mut view, 2), (2, true), "{disk}");
        }
    }

    #[test]
    fn their_room_is_a_part_of_the_memory_of_the_pc() {
        let gb = |n: u64| Some(n << 30);
        let mb = |n: usize| n << 20;
        for (memory, bytes) in [
            (gb(128), mb(1024)),
            (gb(16), mb(1024)),
            (gb(8), mb(512)),
            (gb(1), mb(128)),
            (None, mb(128)),
        ] {
            assert_eq!(room(memory, None), bytes, "{memory:?}");
        }
        assert_eq!(room(gb(8), Some(" 40 ")), mb(40));
        assert_eq!(room(gb(8), Some("0")), 0);
        assert_eq!(room(gb(8), Some("much")), mb(512));
        assert!(room(None, Some("99999999999999999")) >= mb(1024));
    }
}

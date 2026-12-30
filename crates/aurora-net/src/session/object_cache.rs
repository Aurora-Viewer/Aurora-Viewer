// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/llviewerregion.cpp, newview/llviewerregion.h
//     Copyright (C) 2010-2013, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! The session's side of the per-region object caches (objcache.rs): which
//! simulator has which cache, and their files kept off the session loop.
//!
//! The loop serves every circuit: while it reads or writes a file, nothing is
//! received, acknowledged or answered, and what the simulators send piles up
//! in the socket. A cache file is therefore read by a blocking task, and
//! RegionHandshakeReply leaves once it is loaded, since its "cache empty" bit
//! tells the simulator whether to send cache probes. The caches are written
//! by one writer, in the order their snapshots were taken.
//!
//! Firestorm reads the file in its RegionHandshake handler, on the main
//! thread (LLViewerRegion::unpackRegionHandshake → loadObjectCache), and
//! sends the same reply right after.

use super::{NetEvent, Session, emit};
use crate::objcache::{CacheMiss, RegionObjectCache, Snapshot, Taken};
use crate::objects::{ObjectUpdate, parse_gltf_override};
use aurora_msg::msgs::RegionHandshakeReply;
use std::collections::HashMap;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};
use tokio::sync::mpsc;
use tokio::task::JoinHandle;
use uuid::Uuid;

/// Changed caches are written this often, so that a crash loses little.
const SAVE_PERIOD: Duration = Duration::from_secs(120);

/// REGION_HANDSHAKE_SUPPORTS_SELF_APPEARANCE (llviewerregion.cpp).
const SUPPORTS_SELF_APPEARANCE: u32 = 0x4;
/// "Send all cacheable objects" (`sVOCacheCullingEnabled`).
const SEND_ALL_CACHEABLE: u32 = 0x1;
/// "The cache file is empty, no need to send cache probes."
const CACHE_EMPTY: u32 = 0x2;

/// A cache file that was read, on its way back to the session.
pub(super) struct Loaded {
    sim: SocketAddr,
    region_id: Uuid,
    /// `ObjectCaches::cleared` when the read started.
    cleared: u64,
    cache: RegionObjectCache,
    took: Duration,
}

struct Writer {
    queue: mpsc::UnboundedSender<(u64, Snapshot)>,
    task: JoinHandle<()>,
}

pub(super) struct ObjectCaches {
    /// Directory of the files (None = no cache).
    dir: Option<PathBuf>,
    /// The login server of the session: each grid has its own files
    /// (`file_id`).
    login_uri: String,
    caches: HashMap<SocketAddr, RegionObjectCache>,
    /// Simulators whose file is being read, with the region it is for and its
    /// CacheID: their RegionHandshakeReply waits for it.
    loading: HashMap<SocketAddr, (Uuid, Uuid)>,
    loaded: mpsc::UnboundedSender<Loaded>,
    /// Started with the first snapshot.
    writer: Option<Writer>,
    last_save: Instant,
    /// How many times the user cleared the cache: what was read or snapshot
    /// before is not wanted any more.
    cleared: Arc<AtomicU64>,
}

impl ObjectCaches {
    /// The receiver yields the files that were read: each goes to
    /// `Session::on_object_cache_loaded`.
    pub fn new(dir: Option<PathBuf>, login_uri: &str) -> (ObjectCaches, mpsc::UnboundedReceiver<Loaded>) {
        let (loaded, files) = mpsc::unbounded_channel();
        let caches = ObjectCaches {
            dir,
            login_uri: login_uri.to_owned(),
            caches: HashMap::new(),
            loading: HashMap::new(),
            loaded,
            writer: None,
            last_save: Instant::now(),
            cleared: Arc::default(),
        };
        (caches, files)
    }

    pub fn get(&self, sim: SocketAddr) -> Option<&RegionObjectCache> {
        self.caches.get(&sim)
    }

    pub fn get_mut(&mut self, sim: SocketAddr) -> Option<&mut RegionObjectCache> {
        self.caches.get_mut(&sim)
    }

    /// Has the file of a simulator's region read, unless its cache is there
    /// already. True when the reply to the handshake has to wait for it.
    fn load(&mut self, sim: SocketAddr, region_id: Uuid, cache_id: Uuid) -> bool {
        let Some(dir) = self.dir.clone() else {
            return false;
        };
        if region_id.is_nil() {
            return false;
        }
        if let Some(cache) = self.caches.get_mut(&sim) {
            keep_for(cache, sim, cache_id);
            return false;
        }
        // a handshake sent again while the file is being read
        if self
            .loading
            .insert(sim, (region_id, cache_id))
            .is_some_and(|(id, _)| id == region_id)
        {
            return true;
        }
        let loaded = self.loaded.clone();
        let cleared = self.cleared.load(Ordering::Relaxed);
        let file = file_id(&self.login_uri, sim, region_id);
        tokio::task::spawn_blocking(move || {
            let start = Instant::now();
            let cache = RegionObjectCache::load(&dir, file);
            let _ = loaded.send(Loaded {
                sim,
                region_id,
                cleared,
                cache,
                took: start.elapsed(),
            });
        });
        true
    }

    /// Takes a file that was read. False when nobody waits for it any more:
    /// the simulator is gone, or it now stands for another region.
    fn accept(&mut self, file: Loaded) -> bool {
        let Some(&(_, cache_id)) = self.loading.get(&file.sim).filter(|(id, _)| *id == file.region_id) else {
            return false;
        };
        self.loading.remove(&file.sim);
        let mut cache = match &self.dir {
            // the cache was cleared while the file was being read
            Some(dir) if file.cleared != self.cleared.load(Ordering::Relaxed) => {
                RegionObjectCache::empty(dir, file_id(&self.login_uri, file.sim, file.region_id))
            }
            _ => file.cache,
        };
        keep_for(&mut cache, file.sim, cache_id);
        self.caches.insert(file.sim, cache);
        true
    }

    /// The simulator is gone, or is now another region: its cache is
    /// written and dropped. True when a handshake was waiting for a file
    /// read, which is cancelled: its reply is then the caller's to send.
    pub fn forget(&mut self, sim: SocketAddr) -> bool {
        let waiting = self.loading.remove(&sim).is_some();
        if let Some(mut cache) = self.caches.remove(&sim) {
            let snapshot = cache.snapshot();
            self.write(snapshot);
        }
        waiting
    }

    /// What no longer waits or no longer holds (`RegionObjectCache::overdue`).
    pub fn overdue(&mut self, now: Instant) -> Vec<(SocketAddr, Taken)> {
        let caches = self.caches.iter_mut().map(|(sim, cache)| (*sim, cache.overdue(now)));
        caches.filter(|(_, taken)| !taken.ask.is_empty()).collect()
    }

    /// Writes the caches that changed, every `SAVE_PERIOD`.
    pub fn save_when_due(&mut self, now: Instant) {
        if now.duration_since(self.last_save) > SAVE_PERIOD {
            self.last_save = now;
            self.save();
        }
    }

    pub fn save(&mut self) {
        let snapshots: Vec<_> = self.caches.values_mut().filter_map(RegionObjectCache::snapshot).collect();
        for snapshot in snapshots {
            self.write(Some(snapshot));
        }
    }

    /// The user cleared the cache on disk: nothing held, being read or
    /// waiting for the writer goes back to it.
    pub fn clear(&mut self) {
        self.cleared.fetch_add(1, Ordering::Relaxed);
        for cache in self.caches.values_mut() {
            cache.reset();
        }
    }

    fn write(&mut self, snapshot: Option<Snapshot>) {
        let Some(snapshot) = snapshot else {
            return;
        };
        let cleared = &self.cleared;
        let writer = self.writer.get_or_insert_with(|| {
            let (queue, snapshots) = mpsc::unbounded_channel();
            let cleared = cleared.clone();
            Writer {
                queue,
                task: tokio::task::spawn_blocking(move || write_all(snapshots, &cleared)),
            }
        });
        let _ = writer.queue.send((cleared.load(Ordering::Relaxed), snapshot));
    }

    /// Waits until everything handed to the writer is on disk (end of the
    /// session: the next one reads these files).
    pub async fn flush(&mut self) {
        if let Some(Writer { queue, task }) = self.writer.take() {
            drop(queue);
            let _ = task.await;
        }
    }
}

fn keep_for(cache: &mut RegionObjectCache, sim: SocketAddr, cache_id: Uuid) {
    if cache.keep_for(cache_id) {
        log::info!("object cache of {sim}: the region has another CacheID, what was saved is dropped");
    }
}

/// The id the cache of a region is filed under: the login server and the
/// region and, off Second Life, the simulator's address too. A region id is
/// only unique on its own grid, and the login of an open grid also leads to
/// regions of other grids (Hypergrid). Second Life moves its regions from one
/// host to another: their address is left out, or a region would be sent in
/// full again after each move.
fn file_id(login_uri: &str, sim: SocketAddr, region_id: Uuid) -> Uuid {
    use crate::login::{is_linden_login, login_authority};
    use sha2::{Digest, Sha256};
    let mut hash = Sha256::new().chain_update(region_id.as_bytes());
    if is_linden_login(login_uri) {
        hash.update(login_authority(login_uri).unwrap_or_default());
    } else {
        // (one host can serve several grids, each under a path of its own)
        let address = reqwest::Url::parse(login_uri.trim()).map(String::from);
        hash.update(address.as_deref().unwrap_or(login_uri).trim_end_matches('/'));
        hash.update([0]);
        hash.update(sim.to_string());
    }
    let mut id = [0; 16];
    id.copy_from_slice(&hash.finalize()[..16]);
    Uuid::from_bytes(id)
}

/// The writer: one file at a time, in the order of the snapshots, so that
/// two of the same region never write over each other and the latest wins.
fn write_all(mut snapshots: mpsc::UnboundedReceiver<(u64, Snapshot)>, cleared: &AtomicU64) {
    while let Some((taken, snapshot)) = snapshots.blocking_recv() {
        if taken != cleared.load(Ordering::Relaxed) {
            continue;
        }
        let start = Instant::now();
        match snapshot.write() {
            Ok(bytes) => log::info!(
                "object cache written: {} objects, {} KiB in {:.1} ms",
                snapshot.len(),
                bytes / 1024,
                start.elapsed().as_secs_f32() * 1000.0
            ),
            Err(e) => log::warn!("object cache not written ({} objects): {e}", snapshot.len()),
        }
    }
}

impl Session<'_> {
    /// Answers a RegionHandshake: at once when the cache of the region is
    /// known (or there is none), else when its file has been read.
    pub(super) fn answer_region_handshake(&mut self, from: SocketAddr, region_id: Uuid, cache_id: Uuid) {
        if !self.object_cache.load(from, region_id, cache_id) {
            // (a known region may have another CacheID now)
            self.settle_saved(Instant::now());
            self.send_region_handshake_reply(from);
        }
    }

    /// The saved objects that waited too long for their root, or that another
    /// CacheID has dropped, are asked for (`RegionObjectCache::overdue`).
    pub(super) fn settle_saved(&mut self, now: Instant) {
        for (sim, mut taken) in self.object_cache.overdue(now) {
            self.hide_saved(sim, &mut taken);
            self.show_saved(sim, taken);
        }
    }

    /// A known simulator is now another region: the cache of the region it
    /// was is let go, and a handshake waiting for that file is answered
    /// now, without a cache, or the simulator never starts sending.
    pub(super) fn let_object_cache_go(&mut self, sim: SocketAddr) {
        if self.object_cache.forget(sim) {
            self.send_region_handshake_reply(sim);
        }
    }

    pub(super) fn on_object_cache_loaded(&mut self, file: Loaded) {
        let (sim, took) = (file.sim, file.took);
        if !self.object_cache.accept(file) {
            return;
        }
        log::info!(
            "object cache for {}: {} entries, read in {:.1} ms",
            self.sims.get(&sim).map_or("", |s| s.name.as_str()),
            self.object_cache.get(sim).map_or(0, RegionObjectCache::len),
            took.as_secs_f32() * 1000.0
        );
        self.send_region_handshake_reply(sim);
    }

    /// The saved objects that what the region sends now replaces leave the
    /// scene, before this comes in.
    pub(super) fn hide_saved(&mut self, from: SocketAddr, taken: &mut Taken) {
        if !taken.gone.is_empty() {
            let (handle, local_ids) = (self.handle_of(from), std::mem::take(&mut taken.gone));
            log::info!("object cache: {} saved objects were out of date, replaced", local_ids.len());
            emit(self.sh, NetEvent::ObjectsKilled { handle, local_ids });
        }
    }

    /// Shows the saved objects taken from the cache, and asks the region for
    /// the others.
    pub(super) fn show_saved(&mut self, from: SocketAddr, taken: Taken) {
        let Taken {
            objects,
            mut ask,
            outdated,
            refused,
            ..
        } = taken;
        if refused > 0 {
            log::info!("object cache: {refused} saved objects are asked for again");
        }
        ask.sort_unstable();
        ask.dedup();
        self.sh.stats.object_cache_hits.fetch_add(objects.len() as u64, Ordering::Relaxed);
        self.sh.stats.object_cache_misses.fetch_add(ask.len() as u64, Ordering::Relaxed);
        crate::probe::objects(crate::probe::ObjectKind::CacheHit, objects.len());
        crate::probe::objects(crate::probe::ObjectKind::CacheMiss, ask.len());
        let misses: Vec<_> = ask
            .iter()
            .map(|id| (*id, if outdated.contains(id) { CacheMiss::Crc } else { CacheMiss::Total }))
            .collect();
        crate::probe::objects(
            crate::probe::ObjectKind::CacheMissCrc,
            misses.iter().filter(|(_, miss)| *miss == CacheMiss::Crc).count(),
        );
        self.trace_read(from, crate::worn_trace::Form::Cached, &objects);
        let handle = self.handle_of(from);
        if crate::worn_trace::enabled() {
            self.sh.stats.worn.lock().asked(handle, &ask, Instant::now());
        }
        // the simulator does not resend the overrides of a cache hit
        let cache = self.object_cache.get(from);
        let overrides: Vec<_> = objects
            .iter()
            .filter_map(|o| cache.and_then(|c| c.gltf_override(o.local_id)).and_then(parse_gltf_override))
            .collect();
        let (sent, saved): (Vec<_>, Vec<_>) = objects.into_iter().partition(|o| cache.is_some_and(|c| c.is_sent(o.local_id)));
        if !sent.is_empty() {
            let local_ids = sent.iter().map(|o| o.local_id).collect();
            emit(self.sh, NetEvent::ObjectsUnchanged { handle, local_ids });
            emit(self.sh, NetEvent::ObjectUpdates { handle, objects: sent });
        }
        if !saved.is_empty() {
            emit(self.sh, NetEvent::SavedObjects { handle, objects: saved });
        }
        for (local_id, sides) in overrides {
            emit(self.sh, NetEvent::GltfOverrides { handle, local_id, sides });
        }
        self.request_objects(from, &misses);
    }

    /// Objects the region has just sent, some of them asked for by the last
    /// `NetCommand::CheckObjects`. A cache hit (ObjectUpdateCached) is no
    /// answer.
    pub(super) fn answer_check(&mut self, from: SocketAddr, objects: &[ObjectUpdate]) {
        let Some(sim) = self.sims.get_mut(&from) else { return };
        let handle = sim.handle;
        let Some((check, unanswered)) = &mut sim.check else { return };
        let mut answers = |o: &ObjectUpdate| {
            let at = unanswered.iter().position(|id| *id == o.local_id);
            at.map(|at| unanswered.swap_remove(at)).is_some()
        };
        let objects: Vec<_> = objects.iter().filter(|o| answers(o)).cloned().collect();
        if !objects.is_empty() {
            emit(
                self.sh,
                NetEvent::ObjectsAnswered {
                    handle,
                    check: *check,
                    objects,
                },
            );
        }
    }

    /// The reply that lets the simulator start sending
    /// (LLViewerRegion::unpackRegionHandshake).
    fn send_region_handshake_reply(&mut self, to: SocketAddr) {
        let mut reply = RegionHandshakeReply::default();
        reply.agent_data.agent_id = self.agent_id();
        reply.agent_data.session_id = self.session_id();
        let cache_empty = self.object_cache.get(to).is_none_or(RegionObjectCache::is_empty);
        reply.region_info.flags = SUPPORTS_SELF_APPEARANCE | SEND_ALL_CACHEABLE | if cache_empty { CACHE_EMPTY } else { 0 };
        self.send(to, &reply, true);
    }
}

#[cfg(test)]
mod tests {
    use super::super::*;
    use super::*;

    fn temp_dir() -> PathBuf {
        std::env::temp_dir().join(format!("aurora-objc-{}", Uuid::new_v4()))
    }

    const SECOND_LIFE: &str = "https://login.agni.lindenlab.com/cgi-bin/login.cgi";
    const OPEN_GRID: &str = "http://grid.example:8002/";
    const CACHE_ID: Uuid = Uuid::from_u128(0xcac4e);

    /// A cache file of one object for this region.
    fn write_file(dir: &std::path::Path, file_id: Uuid) {
        let mut cache = RegionObjectCache::empty(dir, file_id);
        cache.keep_for(CACHE_ID);
        cache.put(7, 1, 0, &[1, 2, 3]);
        cache.snapshot().expect("changed").write().expect("written");
    }

    async fn next(files: &mut mpsc::UnboundedReceiver<Loaded>) -> Loaded {
        tokio::time::timeout(Duration::from_secs(5), files.recv())
            .await
            .expect("file read in time")
            .expect("file")
    }

    #[tokio::test]
    async fn the_handshake_is_answered_once_the_cache_is_read() {
        let dir = temp_dir();
        let (cached, fresh) = (Uuid::new_v4(), Uuid::new_v4());

        let sock = Arc::new(UdpSocket::bind("127.0.0.1:0").await.expect("viewer socket"));
        let simulators = [
            UdpSocket::bind("127.0.0.1:0").await.expect("simulator"),
            UdpSocket::bind("127.0.0.1:0").await.expect("simulator"),
            UdpSocket::bind("127.0.0.1:0").await.expect("simulator"),
        ];
        let addrs = simulators.each_ref().map(|s| s.local_addr().expect("address"));
        write_file(&dir, file_id(SECOND_LIFE, addrs[0], cached));
        let (events, _received) = crossbeam_channel::unbounded();
        let sh = Shared {
            http: crate::test_http_client(),
            login_http: crate::test_http_client(),
            caps_http: crate::test_http_client(),
            events: crate::EventSender(events),
            controls: Arc::new(Mutex::new(AgentControls::default())),
            stats: Arc::new(NetStats::default()),
            object_cache_dir: Arc::new(Mutex::new(None)),
            agent_language: Arc::new(Mutex::new(("en".into(), false))),
            bandwidth_kbps: Default::default(),
            viewer_stats: Default::default(),
            viewer_stats_posts: Default::default(),
            seen_avatars: Default::default(),
            login_cancel: Default::default(),
        };
        let login = Arc::new(LoginResponse {
            agent_id: Uuid::from_u128(1),
            session_id: Uuid::from_u128(2),
            secure_session_id: Uuid::nil(),
            first_name: String::new(),
            last_name: String::new(),
            sim_ip: Ipv4Addr::LOCALHOST,
            sim_port: addrs[0].port(),
            circuit_code: 0,
            region_x: 0,
            region_y: 0,
            region_size_x: 256,
            region_size_y: 256,
            seed_capability: String::new(),
            look_at: Vec3::ZERO,
            message: String::new(),
            agent_appearance_service: String::new(),
            inventory_root: Uuid::nil(),
            mfa_hash: None,
            raw: Llsd::Undef,
        });
        let (eq_tx, _) = mpsc::unbounded_channel();
        let (caps_tx, _) = mpsc::unbounded_channel();
        let (notecard_copy_tx, _) = mpsc::unbounded_channel();
        let (inventory_move_tx, _) = mpsc::unbounded_channel();
        let (inventory_udp_tx, _) = mpsc::unbounded_channel();
        let (object_cache, mut files) = ObjectCaches::new(Some(dir.clone()), SECOND_LIFE);
        let mut session = Session {
            default_perms: Default::default(),
            language_posted: Default::default(),
            sh: &sh,
            sock: std::sync::Arc::new(crate::circuit_socket::CircuitSocket::direct(sock)),
            login,
            second_life: false,
            sims: addrs.map(|addr| (addr, Sim::new(addr, 10))).into(),
            main: Some(addrs[0]),
            last_run_sent: None,
            eq_tx,
            caps_tx,
            notecard_copy_tx,
            inventory_move_tx,
            inventory_udp_tx,
            appearance_serial: 0,
            appearance_queue: Default::default(),
            own_profile: None,
            notecard_copies: HashMap::new(),
            offer_hosts: Default::default(),
            agent_update: AgentUpdateRule::new(Instant::now()),
            control_flags: 0,
            one_shot: 0,
            cam_warned: false,
            far: FarStep::new(Instant::now()),
            refuse_neighbours: false,
            fov: DEFAULT_FOV,
            interest_regions: Vec::new(),
            interest_list: crate::InterestListMode::Default,
            logout_started: None,
            finished: false,
            agent_moved: false,
            viewer_stats: Default::default(),
            render_info: crate::render_info::Schedule::new(Instant::now()),
            regions_visited: Default::default(),
            cam_requested_at: None,
            login_arrival: false,
            agent_parcel: None,
            pending_named_tp: None,
            object_cache,
            throttle: crate::throttle::Throttle::new(crate::throttle::DEFAULT_KBPS, Instant::now()),
            social: Default::default(),
            tasks: Default::default(),
            login_tasks: Default::default(),
            ending: None,
            land: Default::default(),
            estate_invoice: uuid::Uuid::nil(),
            terrain_raw: Default::default(),
            decode_failures: HashMap::new(),
            udp_banned: Default::default(),
            udp_banned_seen: HashMap::new(),
            rejected_full: Default::default(),
            inventory_uploads: Default::default(),
            asset_imports: Default::default(),
            inventory_previews: Default::default(),
            inventory_reads: None,
            inventory_folder_scope: Arc::default(),
            script_transfers: Default::default(),
            inventory_callbacks: HashMap::new(),
            inventory_copies: inventory_copies::Pending::default(),
            attach_queue: Default::default(),
            inventory_merchant_pending: false,
            next_inventory_callback: 0,
            images: Default::default(),
        };
        let waiting = |session: &Session, sim: usize| session.sims[&addrs[sim]].circuit.unacked_count();
        let handshake = |region_id: Uuid| {
            let mut m = RegionHandshake::default();
            m.region_info2.region_id = region_id;
            m.region_info.cache_id = CACHE_ID;
            m
        };
        async fn reply_flags(simulator: &UdpSocket) -> u32 {
            let mut datagram = [0; 1200];
            let (size, _) = tokio::time::timeout(Duration::from_secs(2), simulator.recv_from(&mut datagram))
                .await
                .expect("reply in time")
                .expect("reply");
            let packet = parse_packet(&datagram[..size]).expect("datagram");
            assert_eq!(packet.id, RegionHandshakeReply::ID);
            let reply: RegionHandshakeReply = packet.decode().expect("reply");
            reply.region_info.flags
        }

        // a region with a cache file: no reply before the file is read, and
        // the simulator sending its handshake again does not read it twice
        session.on_region_handshake(addrs[0], handshake(cached));
        session.on_region_handshake(addrs[0], handshake(cached));
        assert_eq!(waiting(&session, 0), 0, "the reply waits for the cache");
        session.on_object_cache_loaded(next(&mut files).await);
        assert_eq!(waiting(&session, 0), 1);
        assert_eq!(reply_flags(&simulators[0]).await, SUPPORTS_SELF_APPEARANCE | SEND_ALL_CACHEABLE);
        assert!(session.object_cache.get(addrs[0]).is_some_and(|c| c.get(7, 1).is_some()));
        assert!(files.try_recv().is_err(), "one read for two handshakes");
        // a later handshake of a region whose cache is loaded: answered at once
        session.on_region_handshake(addrs[0], handshake(cached));
        assert_eq!(waiting(&session, 0), 2);

        // the region restarts with another CacheID: what is held of it goes,
        // and it is told to send everything
        let mut restarted = handshake(cached);
        restarted.region_info.cache_id = Uuid::from_u128(0xd1f);
        session.on_region_handshake(addrs[0], restarted);
        assert!(session.object_cache.get(addrs[0]).is_some_and(RegionObjectCache::is_empty));
        assert_eq!(reply_flags(&simulators[0]).await, SUPPORTS_SELF_APPEARANCE | SEND_ALL_CACHEABLE);
        assert_eq!(
            reply_flags(&simulators[0]).await,
            SUPPORTS_SELF_APPEARANCE | SEND_ALL_CACHEABLE | CACHE_EMPTY
        );

        // a region seen for the first time: "cache empty"
        session.on_region_handshake(addrs[1], handshake(fresh));
        assert_eq!(waiting(&session, 1), 0);
        session.on_object_cache_loaded(next(&mut files).await);
        assert_eq!(
            reply_flags(&simulators[1]).await,
            SUPPORTS_SELF_APPEARANCE | SEND_ALL_CACHEABLE | CACHE_EMPTY
        );

        // no region id: nothing to read, answered at once
        session.on_region_handshake(addrs[2], handshake(Uuid::nil()));
        assert_eq!(waiting(&session, 2), 1);
        assert_eq!(
            reply_flags(&simulators[2]).await,
            SUPPORTS_SELF_APPEARANCE | SEND_ALL_CACHEABLE | CACHE_EMPTY
        );

        // a neighbour announced as another region: the cache of the region
        // it was is let go, and its next handshake reads the new region's
        assert!(session.object_cache.get(addrs[1]).is_some());
        session.on_eq_event(crate::caps::EqEvent {
            sim: addrs[0],
            message: "EnableSimulator".into(),
            body: aurora_llsd::llsd_map! {
                "SimulatorInfo" => Llsd::Array(vec![aurora_llsd::llsd_map! {
                    "Handle" => Llsd::Binary(20u64.to_be_bytes().to_vec()),
                    "IP" => Llsd::Binary(vec![127, 0, 0, 1]),
                    "Port" => i32::from(addrs[1].port()),
                    "RegionSizeX" => 256,
                    "RegionSizeY" => 256,
                }]),
            },
        });
        assert_eq!(session.sims[&addrs[1]].handle, 20);
        assert!(session.object_cache.get(addrs[1]).is_none(), "the old region's cache is let go");
        session.on_region_handshake(addrs[1], handshake(cached));
        session.on_object_cache_loaded(next(&mut files).await);
        assert!(session.object_cache.get(addrs[1]).is_some_and(|c| c.get(7, 1).is_some()));

        // a neighbour moved while its handshake waits for a file read: the
        // read is dropped, the reply goes now ("cache empty"), and the late
        // file is not used
        session.on_region_handshake(addrs[2], handshake(fresh));
        let replies = waiting(&session, 2);
        session.on_eq_event(crate::caps::EqEvent {
            sim: addrs[0],
            message: "EnableSimulator".into(),
            body: aurora_llsd::llsd_map! {
                "SimulatorInfo" => Llsd::Array(vec![aurora_llsd::llsd_map! {
                    "Handle" => Llsd::Binary(50u64.to_be_bytes().to_vec()),
                    "IP" => Llsd::Binary(vec![127, 0, 0, 1]),
                    "Port" => i32::from(addrs[2].port()),
                    "RegionSizeX" => 256,
                    "RegionSizeY" => 256,
                }]),
            },
        });
        assert_eq!(
            reply_flags(&simulators[2]).await,
            SUPPORTS_SELF_APPEARANCE | SEND_ALL_CACHEABLE | CACHE_EMPTY
        );
        session.on_object_cache_loaded(next(&mut files).await);
        assert!(session.object_cache.get(addrs[2]).is_none(), "the cancelled read is not used");
        // the reply and the UseCircuitCode sent again, nothing more
        assert_eq!(waiting(&session, 2), replies + 2);

        // a simulator that left while its file was being read gets nothing
        session.remove_sim(addrs[1]);
        session.add_sim(addrs[1], 10, (256, 256), false);
        session.on_region_handshake(addrs[1], handshake(cached));
        session.remove_sim(addrs[1]);
        session.on_object_cache_loaded(next(&mut files).await);
        assert!(session.object_cache.get(addrs[1]).is_none());

        session.object_cache.flush().await;
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A viewer in a region of a stand-in simulator, and what it says.
    struct Bench {
        sh: Shared,
        sock: Arc<UdpSocket>,
        simulator: UdpSocket,
        sim: SocketAddr,
        received: crossbeam_channel::Receiver<(Instant, NetEvent)>,
    }

    /// What the viewer is told: the ids of objects, the local ids of those gone.
    type Told = Vec<(&'static str, Vec<u128>)>;

    impl Bench {
        async fn new() -> Bench {
            let sock = Arc::new(UdpSocket::bind("127.0.0.1:0").await.expect("viewer socket"));
            let simulator = UdpSocket::bind("127.0.0.1:0").await.expect("simulator");
            let (events, received) = crossbeam_channel::unbounded();
            sock.writable().await.expect("socket ready");
            Bench {
                sh: script_dialog_tests::test_shared(events),
                sock,
                sim: simulator.local_addr().expect("address"),
                simulator,
                received,
            }
        }

        fn session(&self) -> Session<'_> {
            let sims = [(self.sim, Sim::new(self.sim, 10))].into();
            script_dialog_tests::test_session(&self.sh, self.sock.clone(), sims, self.sim)
        }

        /// The compressed form of a plain box, its CRC 7.
        fn object(id: u128, local_id: u32) -> Vec<u8> {
            let mut d = vec![0; 84 + 1 + 23 + 4];
            d[..16].copy_from_slice(Uuid::from_u128(id).as_bytes());
            d[16..20].copy_from_slice(&local_id.to_le_bytes());
            d[20] = aurora_prim::params::LL_PCODE_VOLUME;
            d[22..26].copy_from_slice(&7u32.to_le_bytes());
            d
        }

        fn save(&self, session: &mut Session, objects: &[(u128, u32)]) {
            let mut saved = RegionObjectCache::empty(&temp_dir(), Uuid::new_v4());
            for &(id, local_id) in objects {
                saved.put(local_id, 7, 0, &Self::object(id, local_id));
            }
            session.object_cache.caches.insert(self.sim, saved);
        }

        fn dispatch<M: Msg>(&self, session: &mut Session, message: &M) -> Told {
            let mut bytes = Vec::new();
            aurora_msg::build_packet(message, 1, false, false, &[], &mut bytes);
            session.dispatch(self.sim, &parse_packet(&bytes).expect("packet")).expect("read");
            let ids = |objects: Vec<crate::objects::ObjectUpdate>| objects.iter().map(|o| o.full_id.as_u128()).collect::<Vec<_>>();
            let told = self.received.try_iter().filter_map(|(_, event)| match event {
                NetEvent::SavedObjects { handle: 10, objects } => Some(("saved", ids(objects))),
                NetEvent::ObjectUpdates { handle: 10, objects } => Some(("sent", ids(objects))),
                NetEvent::ObjectsUnchanged { handle: 10, local_ids } => {
                    Some(("unchanged", local_ids.into_iter().map(u128::from).collect()))
                }
                NetEvent::ObjectsAnswered {
                    handle: 10,
                    check: 1,
                    objects,
                } => Some(("answered 1", ids(objects))),
                NetEvent::ObjectsAnswered {
                    handle: 10,
                    check: 3,
                    objects,
                } => Some(("answered 3", ids(objects))),
                NetEvent::ObjectsKilled { handle: 10, mut local_ids } => {
                    local_ids.sort_unstable();
                    Some(("gone", local_ids.into_iter().map(u128::from).collect()))
                }
                _ => None,
            });
            told.collect()
        }

        /// The region names saved objects by their local ids and CRC.
        fn names(&self, session: &mut Session, local_ids: &[u32]) -> Told {
            let object_data = local_ids.iter().map(|&id| msgs::object_update_cached::ObjectData {
                id,
                crc: 7,
                update_flags: 0,
            });
            let named = ObjectUpdateCached {
                object_data: object_data.collect(),
                ..Default::default()
            };
            self.dispatch(session, &named)
        }

        /// The region sends an object itself.
        fn sends(&self, session: &mut Session, id: u128, local_id: u32) -> Told {
            let sent = ObjectUpdateCompressed {
                object_data: vec![msgs::object_update_compressed::ObjectData {
                    update_flags: 0,
                    data: Self::object(id, local_id),
                }],
                ..Default::default()
            };
            self.dispatch(session, &sent)
        }

        /// The region sends an object in the uncompressed form.
        fn sends_in_full(&self, session: &mut Session, id: u128, local_id: u32) -> Told {
            let sent = msgs::ObjectUpdate {
                object_data: vec![msgs::object_update::ObjectData {
                    id: local_id,
                    full_id: Uuid::from_u128(id),
                    crc: 7,
                    p_code: aurora_prim::params::LL_PCODE_VOLUME,
                    object_data: vec![0; 60],
                    ..Default::default()
                }],
                ..Default::default()
            };
            self.dispatch(session, &sent)
        }

        /// The local ids of the next request.
        async fn asked(&self) -> Vec<u32> {
            let mut datagram = [0; 1200];
            let (size, _) = tokio::time::timeout(Duration::from_secs(2), self.simulator.recv_from(&mut datagram))
                .await
                .expect("in time")
                .expect("request");
            let request: RequestMultipleObjects = parse_packet(&datagram[..size]).expect("datagram").decode().expect("request");
            request.object_data.iter().map(|o| o.id).collect()
        }
    }

    /// A saved object is shown as one, and what the region sends against it
    /// comes after it has left the scene.
    #[tokio::test]
    async fn what_the_region_sends_replaces_what_the_file_showed() {
        let bench = Bench::new().await;
        let mut session = bench.session();
        // the file and the region do not agree on two objects
        bench.save(&mut session, &[(12, 100), (11, 200)]);
        assert_eq!(bench.names(&mut session, &[100, 200, 300]), [("saved", vec![12, 11])]);
        assert_eq!(bench.asked().await, [300]);
        assert_eq!(bench.sends(&mut session, 11, 100), [("gone", vec![100, 200]), ("sent", vec![11])]);
        assert_eq!(bench.asked().await, [200]);
        // these are saved, and count as sent when named again
        for (id, local_id) in [(12, 200), (13, 300)] {
            assert_eq!(bench.sends(&mut session, id, local_id), [("sent", vec![id])]);
        }
        assert_eq!(
            bench.names(&mut session, &[100, 200, 300]),
            [("unchanged", vec![100, 200, 300]), ("sent", vec![11, 12, 13])]
        );
        // one sent in full, which is not saved, is a miss when named again
        assert_eq!(bench.sends_in_full(&mut session, 13, 300), [("sent", vec![13])]);
        assert_eq!(
            bench.names(&mut session, &[100, 300]),
            [("unchanged", vec![100]), ("sent", vec![11])]
        );
        assert_eq!(bench.asked().await, [300]);
    }

    /// Each grid has its own file for a region id, and each simulator of an
    /// open grid; a Second Life region keeps its file when it moves to another
    /// host.
    #[tokio::test]
    async fn each_grid_has_its_own_files() {
        let dir = temp_dir();
        let region = Uuid::new_v4();
        let sim: SocketAddr = "127.0.0.1:13001".parse().expect("address");
        let moved: SocketAddr = "127.0.0.2:12035".parse().expect("address");
        let visit = async |login_uri: &str, sim: SocketAddr, saves: bool| {
            let (mut caches, mut files) = ObjectCaches::new(Some(dir.clone()), login_uri);
            assert!(caches.load(sim, region, CACHE_ID));
            let file = next(&mut files).await;
            assert!(caches.accept(file));
            let found = caches.get(sim).map_or(0, RegionObjectCache::len);
            if saves {
                caches.get_mut(sim).expect("cache").put(7, 1, 0, &[1]);
                caches.save();
                caches.flush().await;
            }
            found
        };
        const OTHER_GRID: &str = "http://other.example:8002/";
        const BETA_GRID: &str = "https://login.aditi.lindenlab.com/cgi-bin/login.cgi";
        const OTHER_HOST: &str = "http://login.agni.lindenlab.com.example/";
        const OTHER_PATH: &str = "http://grid.example:8002/second/";

        assert_eq!(visit(OPEN_GRID, sim, true).await, 0);
        assert_eq!(visit(OPEN_GRID, sim, false).await, 1, "the same grid, region and simulator");
        assert_eq!(visit("http://Grid.example:8002", sim, false).await, 1, "the same address");
        assert_eq!(visit(OPEN_GRID, moved, false).await, 0, "another simulator of the grid");
        for grid in [SECOND_LIFE, BETA_GRID, OTHER_GRID, OTHER_HOST, OTHER_PATH] {
            assert_eq!(visit(grid, sim, false).await, 0, "{grid}");
        }
        assert_eq!(visit(SECOND_LIFE, sim, true).await, 0);
        assert_eq!(visit(SECOND_LIFE, moved, false).await, 1, "a region moved to another host");
        assert_eq!(visit(BETA_GRID, sim, false).await, 0);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A check is answered by what the region sends after the question, once,
    /// for the last question.
    #[tokio::test]
    async fn the_region_answers_a_check_once() {
        let bench = Bench::new().await;
        let mut session = bench.session();
        // the file and the region do not agree on two objects
        bench.save(&mut session, &[(12, 100), (11, 200)]);
        let ask = |session: &mut Session, check: u64, local_ids: &[u32]| {
            session.on_command(NetCommand::CheckObjects {
                handle: 10,
                check,
                local_ids: local_ids.into(),
            });
        };
        assert_eq!(bench.sends(&mut session, 13, 300), [("sent", vec![13])], "before any question");
        ask(&mut session, 1, &[100]);
        assert_eq!(bench.asked().await, [100]);
        // the local id and the CRC match: the saved object is shown, no more
        assert_eq!(bench.names(&mut session, &[100, 200]), [("saved", vec![12, 11])]);
        // the region's object, once the older one has left the scene
        assert_eq!(
            bench.sends(&mut session, 11, 100),
            [("gone", vec![100, 200]), ("answered 1", vec![11]), ("sent", vec![11])]
        );
        assert_eq!(bench.asked().await, [200]);
        assert_eq!(bench.sends(&mut session, 11, 100), [("sent", vec![11])], "answered once");
        // a question that another one replaces has no answer any more
        ask(&mut session, 2, &[200]);
        ask(&mut session, 3, &[100, 300]);
        assert_eq!(bench.sends(&mut session, 12, 200), [("sent", vec![12])]);
        assert_eq!(bench.sends(&mut session, 13, 300), [("answered 3", vec![13]), ("sent", vec![13])]);
        // nor has one asked before the region changed on this circuit
        session.remove_sim(bench.sim);
        session.add_sim(bench.sim, 10, (256, 256), false);
        assert_eq!(bench.sends(&mut session, 11, 100), [("sent", vec![11])]);
    }

    #[tokio::test]
    async fn caches_are_written_off_the_loop_and_in_order() {
        let dir = temp_dir();
        let region = Uuid::new_v4();
        let sim: SocketAddr = "127.0.0.1:13001".parse().expect("address");
        let (mut caches, mut files) = ObjectCaches::new(Some(dir.clone()), OPEN_GRID);
        assert!(caches.load(sim, region, CACHE_ID));
        let file = next(&mut files).await;
        assert!(caches.accept(file));

        // a periodic write and the one of the simulator leaving, back to
        // back: the file holds the later content
        caches.get_mut(sim).expect("cache").put(1, 10, 0, &[1]);
        caches.save_when_due(Instant::now());
        assert!(caches.writer.is_none(), "not due yet");
        caches.save_when_due(Instant::now() + SAVE_PERIOD + Duration::from_secs(1));
        caches.get_mut(sim).expect("cache").put(2, 20, 0, &[2]);
        caches.forget(sim);
        assert!(caches.get(sim).is_none());
        caches.flush().await;
        let read = RegionObjectCache::load(&dir, file_id(OPEN_GRID, sim, region));
        assert_eq!(read.len(), 2);

        // back in the region: the session reads what the previous visit wrote
        assert!(caches.load(sim, region, CACHE_ID));
        let file = next(&mut files).await;
        assert!(caches.accept(file));
        assert_eq!(caches.get(sim).map(RegionObjectCache::len), Some(2));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn a_cleared_cache_does_not_come_back() {
        let dir = temp_dir();
        let (region, other) = (Uuid::new_v4(), Uuid::new_v4());
        let sim: SocketAddr = "127.0.0.1:13001".parse().expect("address");
        let neighbour: SocketAddr = "127.0.0.1:13002".parse().expect("address");
        write_file(&dir, file_id(OPEN_GRID, sim, region));
        let other_file = file_id(OPEN_GRID, neighbour, other);
        let (mut caches, mut files) = ObjectCaches::new(Some(dir.clone()), OPEN_GRID);

        // cleared while the file was being read: the cache starts empty
        assert!(caches.load(sim, region, CACHE_ID));
        caches.clear();
        let file = next(&mut files).await;
        assert!(caches.accept(file));
        assert_eq!(caches.get(sim).map(RegionObjectCache::len), Some(0));

        // cleared while a snapshot waited for the writer: it is not written
        assert!(caches.load(neighbour, other, CACHE_ID));
        let file = next(&mut files).await;
        assert!(caches.accept(file));
        caches.get_mut(neighbour).expect("cache").put(1, 10, 0, &[1]);
        let snapshot = caches.get_mut(neighbour).expect("cache").snapshot();
        caches.clear();
        let stale = caches.cleared.load(Ordering::Relaxed) - 1;
        let (queue, snapshots) = mpsc::unbounded_channel();
        let _ = queue.send((stale, snapshot.expect("changed")));
        drop(queue);
        let cleared = caches.cleared.clone();
        tokio::task::spawn_blocking(move || write_all(snapshots, &cleared))
            .await
            .expect("writer");
        assert!(RegionObjectCache::load(&dir, other_file).is_empty());
        assert_eq!(caches.get(neighbour).map(RegionObjectCache::len), Some(0));

        // what arrives after the clearing is cached again
        caches.get_mut(neighbour).expect("cache").put(2, 20, 0, &[2]);
        caches.save();
        caches.flush().await;
        assert_eq!(RegionObjectCache::load(&dir, other_file).len(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A prim that can be read and shown, as the simulator sends it.
    fn prim(local_id: u32, crc: u32) -> Vec<u8> {
        let mut u = crate::objects::parse_compressed(&[0; 200], 0).expect("a prim with nothing on it");
        (u.local_id, u.crc, u.pcode) = (local_id, crc, aurora_prim::params::LL_PCODE_VOLUME);
        // (the agent of these tests is 1)
        u.full_id = Uuid::from_u128(1000 + u128::from(local_id));
        crate::objects::encode_compressed(&u)
    }

    /// The `(CacheMissType, id)` blocks of the next RequestMultipleObjects;
    /// None when nothing comes.
    async fn requested(simulator: &UdpSocket) -> Option<Vec<(u8, u32)>> {
        let mut datagram = [0; 4096];
        let (size, _) = tokio::time::timeout(Duration::from_millis(300), simulator.recv_from(&mut datagram))
            .await
            .ok()?
            .expect("datagram");
        let packet = parse_packet(&datagram[..size]).expect("packet");
        assert_eq!(packet.id, RequestMultipleObjects::ID);
        let m: RequestMultipleObjects = packet.decode().expect("request");
        Some(m.object_data.iter().map(|o| (o.cache_miss_type, o.id)).collect())
    }

    /// #5955: each object is asked for with the type of its miss, as
    /// LLViewerRegion::probeCache and requestCacheMisses do.
    #[tokio::test]
    async fn an_announced_object_is_asked_for_with_the_type_of_its_miss() {
        let sock = Arc::new(UdpSocket::bind("127.0.0.1:0").await.expect("viewer socket"));
        let simulator = UdpSocket::bind("127.0.0.1:0").await.expect("simulator");
        let neighbour = UdpSocket::bind("127.0.0.1:0").await.expect("neighbour");
        let addr = simulator.local_addr().expect("address");
        let neighbour_addr = neighbour.local_addr().expect("address");
        sock.writable().await.expect("socket ready");
        let (events, received) = crossbeam_channel::unbounded();
        let sh = event_queue_tests::shared(crate::EventSender(events));
        let mut session = event_queue_tests::two_regions(&sh, sock, addr, neighbour_addr);
        // only the agent's region has a cache
        let mut cache = RegionObjectCache::empty(&temp_dir(), Uuid::new_v4());
        cache.put(1, 10, 0, &prim(1, 10));
        cache.put(2, 20, 0, &prim(2, 20));
        cache.put(3, 30, 0, &[1, 2, 3]);
        session.object_cache.caches.insert(addr, cache);
        let announce = |session: &mut Session, from: SocketAddr, objects: &[(u32, u32)]| {
            let m = ObjectUpdateCached {
                object_data: objects
                    .iter()
                    .map(|&(id, crc)| object_update_cached::ObjectData {
                        id,
                        crc,
                        ..Default::default()
                    })
                    .collect(),
                ..Default::default()
            };
            let mut bytes = Vec::new();
            aurora_msg::build_packet(&m, 1, true, false, &[], &mut bytes);
            session
                .dispatch(from, &parse_packet(&bytes).expect("packet"))
                .expect("announcement");
        };

        // held with the same CRC: shown from the cache, nothing is asked
        announce(&mut session, addr, &[(1, 10)]);
        assert_eq!(requested(&simulator).await, None);
        assert!(
            received
                .try_iter()
                .any(|(_, e)| matches!(e, NetEvent::SavedObjects { objects, .. } if objects.len() == 1 && objects[0].local_id == 1))
        );
        // not held
        announce(&mut session, addr, &[(4, 40)]);
        assert_eq!(requested(&simulator).await, Some(vec![(0, 4)]));
        // held with another CRC, and still so until the new data comes
        for _ in 0..2 {
            announce(&mut session, addr, &[(2, 21)]);
            assert_eq!(requested(&simulator).await, Some(vec![(1, 2)]));
        }
        // held with the same CRC, but its data cannot be read
        announce(&mut session, addr, &[(3, 30)]);
        assert_eq!(requested(&simulator).await, Some(vec![(0, 3)]));
        // all of them at once: one message, each id once
        announce(&mut session, addr, &[(4, 40), (2, 21), (1, 10), (3, 31), (5, 0), (2, 21)]);
        assert_eq!(requested(&simulator).await, Some(vec![(1, 2), (1, 3), (0, 4), (0, 5)]));
        assert_eq!(requested(&simulator).await, None);
        // a region without a cache
        announce(&mut session, neighbour_addr, &[(2, 21)]);
        assert_eq!(requested(&neighbour).await, Some(vec![(0, 2)]));

        // asked for by id (Reload avatar, Derender…): a total miss, even for
        // an object the cache holds
        let handle = session.sims[&addr].handle;
        session.on_command(NetCommand::RequestObjects {
            handle,
            local_ids: vec![1, 2],
        });
        assert_eq!(requested(&simulator).await, Some(vec![(0, 1), (0, 2)]));
    }

    /// The types stay with their objects across messages of 255 blocks.
    #[tokio::test]
    async fn a_long_request_keeps_the_type_of_each_object() {
        let sock = Arc::new(UdpSocket::bind("127.0.0.1:0").await.expect("viewer socket"));
        let simulator = UdpSocket::bind("127.0.0.1:0").await.expect("simulator");
        let addr = simulator.local_addr().expect("address");
        sock.writable().await.expect("socket ready");
        let (events, _received) = crossbeam_channel::unbounded();
        let sh = event_queue_tests::shared(crate::EventSender(events));
        let mut session = event_queue_tests::two_regions(&sh, sock, addr, "127.0.0.1:13002".parse().expect("address"));
        let objects: Vec<_> = (0..300u32)
            .map(|id| (id, if id % 3 == 0 { CacheMiss::Crc } else { CacheMiss::Total }))
            .collect();
        session.request_objects(addr, &objects);
        let first = requested(&simulator).await.expect("first message");
        let second = requested(&simulator).await.expect("second message");
        assert_eq!((first.len(), second.len()), (255, 45));
        let expected: Vec<_> = (0..300u32).map(|id| (u8::from(id % 3 == 0), id)).collect();
        assert_eq!([first, second].concat(), expected);
    }
}

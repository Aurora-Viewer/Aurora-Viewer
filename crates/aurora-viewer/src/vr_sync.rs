//! Built-in dual UDP + TCP VR multiplayer sync room (Host / Join, default port 25565).
//!
//! Streams compact 136-byte avatar-local head + body-offset + dual-hand pose packets at ~30 Hz
//! between Aurora Viewer instances so players in the same Second Life region see
//! each other's full 6-DOF head, arms, elbows, and wrists in real time.
//! Uses UDP first for low latency and falls back to TCP automatically if UDP is blocked.

use crate::camera::{VrSettings, VrSyncMode};
use crate::scene::vr_ik::{VrHandLocal, VrLocalTargets};
use glam::{Quat, Vec3};
use parking_lot::Mutex;
use std::collections::HashMap;
use std::io::{ErrorKind, Read, Write};
use std::net::{IpAddr, SocketAddr, TcpListener, TcpStream, ToSocketAddrs, UdpSocket};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use uuid::Uuid;

const MAGIC: [u8; 4] = *b"AVRS";
const VERSION: u8 = 3;
pub const PACKET_LEN: usize = 136;

const FLAG_HEAD: u8 = 1 << 0;
const FLAG_LEFT: u8 = 1 << 1;
const FLAG_RIGHT: u8 = 1 << 2;
const FLAG_BODY_OFFSET: u8 = 1 << 3;
const FLAG_BAD_ROOM: u8 = 1 << 7;

const SEND_INTERVAL: Duration = Duration::from_millis(33); // ~30 Hz
const KEEPALIVE_INTERVAL: Duration = Duration::from_secs(1);
const PEER_TIMEOUT: Duration = Duration::from_secs(5);
const POSE_EXPIRE: Duration = Duration::from_millis(750);
const RESOLVE_RETRY: Duration = Duration::from_secs(3);
const READ_TIMEOUT: Duration = Duration::from_millis(8);
const MAX_HAND_LOCAL_M: f32 = 5.0;
const SMOOTH_TAU_S: f32 = 0.030;
const MAX_PEERS: usize = 16;
const MAX_INBOUND: usize = 32;
const MAX_PACKETS_PER_TICK: usize = 128;
const HOST_ACK_COOLDOWN: Duration = Duration::from_millis(500);
const TCP_FALLBACK_DELAY: Duration = Duration::from_secs(2);
const TCP_RETRY_INTERVAL: Duration = Duration::from_secs(5);
const TCP_CONNECT_TIMEOUT: Duration = Duration::from_millis(1500);

#[derive(Debug, Clone, PartialEq, Eq)]
struct SyncConfig {
    mode: VrSyncMode,
    port: u16,
    host: String,
    room: String,
}

impl SyncConfig {
    fn from_settings(s: &VrSettings) -> Self {
        Self {
            mode: s.sync_mode,
            port: s.sync_port,
            host: s.sync_host.trim().to_owned(),
            room: s.sync_room.trim().to_owned(),
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct DecodedPacket {
    avatar_id: Uuid,
    region: u64,
    seq: u32,
    pose: Option<VrLocalTargets>,
}

#[derive(Debug, Clone, Copy)]
#[allow(clippy::large_enum_variant)]
enum DecodeResult {
    Valid(DecodedPacket),
    BadRoom,
    Invalid,
}

#[derive(Debug, Clone, Copy)]
struct InboundPose {
    region: u64,
    seq: u32,
    /// `None` retains a bounded clear tombstone so delayed older packets cannot
    /// resurrect a cleared pose.
    pose: Option<VrLocalTargets>,
    received: Instant,
}

#[derive(Debug, Clone, Copy)]
struct UdpPeer {
    region: u64,
    last_seen: Instant,
    last_tx: Instant,
    is_v6: bool,
    avatar_id: Option<Uuid>,
}

struct TcpTx {
    buf: [u8; PACKET_LEN],
    sent: usize,
    pending: bool,
    started: Option<Instant>,
}

impl Default for TcpTx {
    fn default() -> Self {
        Self {
            buf: [0u8; PACKET_LEN],
            sent: 0,
            pending: false,
            started: None,
        }
    }
}

impl TcpTx {
    /// Flush any partially written frame. Returns `false` if the stream failed
    /// or stayed blocked past `PEER_TIMEOUT`.
    fn flush(&mut self, stream: &mut TcpStream, now: Instant) -> bool {
        while self.pending {
            match stream.write(&self.buf[self.sent..PACKET_LEN]) {
                Ok(0) => return false,
                Ok(n) => {
                    self.sent += n;
                    if self.sent >= PACKET_LEN {
                        self.sent = 0;
                        self.pending = false;
                        self.started = None;
                    }
                }
                Err(ref e) if e.kind() == ErrorKind::Interrupted => continue,
                Err(ref e) if e.kind() == ErrorKind::WouldBlock => {
                    if self.started.is_some_and(|t| now.duration_since(t) > PEER_TIMEOUT) {
                        return false;
                    }
                    break;
                }
                Err(_) => return false,
            }
        }
        true
    }

    /// Queue and attempt to send one fixed-size 136-byte frame without breaking
    /// stream alignment on non-blocking partial writes.
    /// Returns `Ok(true)` if the frame was queued/sent, `Ok(false)` if skipped
    /// because a prior partial frame is still flushing, or `Err(())` on fatal error.
    fn send_frame(&mut self, stream: &mut TcpStream, frame: &[u8; PACKET_LEN], now: Instant) -> Result<bool, ()> {
        if !self.flush(stream, now) {
            return Err(());
        }
        if self.pending {
            return Ok(false);
        }
        self.buf = *frame;
        self.sent = 0;
        self.pending = true;
        self.started = Some(now);
        if !self.flush(stream, now) {
            return Err(());
        }
        Ok(true)
    }
}

struct TcpPeer {
    stream: TcpStream,
    region: u64,
    last_seen: Instant,
    last_tx: Instant,
    rx_buf: [u8; PACKET_LEN],
    rx_len: usize,
    tx: TcpTx,
    authenticated: bool,
    provisional_handover: bool,
    avatar_id: Option<Uuid>,
}

struct SharedState {
    local_avatar_id: Uuid,
    region: u64,
    own_pose: Option<VrLocalTargets>,
    own_rev: u64,
    inbound: HashMap<Uuid, InboundPose>,
    status: String,
}

impl Default for SharedState {
    fn default() -> Self {
        Self {
            local_avatar_id: Uuid::nil(),
            region: 0,
            own_pose: None,
            own_rev: 0,
            inbound: HashMap::new(),
            status: String::new(),
        }
    }
}

struct Worker {
    config: SyncConfig,
    stop: Arc<AtomicBool>,
    shared: Arc<Mutex<SharedState>>,
    handle: Option<JoinHandle<()>>,
}

impl Worker {
    fn signal_stop(&mut self) -> Option<JoinHandle<()>> {
        self.stop.store(true, Ordering::Release);
        self.handle.take()
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
    }
}

#[derive(Default)]
pub struct VrSync {
    worker: Option<Worker>,
    retiring: Vec<JoinHandle<()>>,
    smoothed: HashMap<Uuid, VrLocalTargets>,
    last_status: String,
}

impl Drop for VrSync {
    fn drop(&mut self) {
        if let Some(mut worker) = self.worker.take()
            && let Some(h) = worker.signal_stop()
        {
            let _ = h.join();
        }
        for h in self.retiring.drain(..) {
            let _ = h.join();
        }
    }
}

impl VrSync {
    pub fn tick(
        &mut self,
        dt: f32,
        local_avatar_id: Uuid,
        region: Option<u64>,
        own_local_pose: Option<VrLocalTargets>,
        settings: &VrSettings,
    ) -> HashMap<Uuid, VrLocalTargets> {
        self.retiring.retain(|h| !h.is_finished());
        let cfg = SyncConfig::from_settings(settings);
        if cfg.mode == VrSyncMode::Off {
            if let Some(mut old) = self.worker.take()
                && let Some(h) = old.signal_stop()
            {
                self.retiring.push(h);
            }
            self.smoothed.clear();
            self.last_status = aurora_i18n::tr!("vr-sync-mode-off").to_owned();
            return HashMap::new();
        }

        let need_restart = self.worker.as_ref().is_none_or(|w| w.config != cfg);
        if need_restart {
            let mut retire = std::mem::take(&mut self.retiring);
            if let Some(prev) = self.worker.take().and_then(|mut old| old.signal_stop()) {
                retire.push(prev);
            }
            self.smoothed.clear();
            self.worker = Some(spawn_worker(cfg, None, retire));
        }

        let Some(worker) = &self.worker else {
            return HashMap::new();
        };

        let region_val = region.unwrap_or(0);
        let now = Instant::now();
        let snapshot: Vec<(Uuid, VrLocalTargets)> = {
            let mut st = worker.shared.lock();
            if st.local_avatar_id != local_avatar_id
                || st.region != region_val
                || own_local_pose.is_some() != st.own_pose.is_some()
                || st.own_pose.is_some()
            {
                st.local_avatar_id = local_avatar_id;
                st.region = region_val;
                st.own_pose = own_local_pose;
                st.own_rev = st.own_rev.wrapping_add(1);
            }
            self.last_status.clone_from(&st.status);
            st.inbound
                .iter()
                .filter_map(|(id, p)| {
                    let pose = p.pose?;
                    (*id != local_avatar_id && region == Some(p.region) && now.duration_since(p.received) <= POSE_EXPIRE)
                        .then_some((*id, pose))
                })
                .collect()
        };

        let alpha = 1.0 - (-dt.clamp(0.001, 0.1) / SMOOTH_TAU_S).exp();
        let mut live_ids = HashMap::with_capacity(snapshot.len());
        for (id, pose) in snapshot {
            let next = match self.smoothed.get(&id) {
                Some(prev) => smooth_targets(*prev, pose, alpha),
                None => pose,
            };
            live_ids.insert(id, next);
        }
        self.smoothed = live_ids.clone();
        live_ids
    }

    pub fn status(&self) -> String {
        self.last_status.clone()
    }
}

fn spawn_worker(config: SyncConfig, bind_override: Option<SocketAddr>, retire: Vec<JoinHandle<()>>) -> Worker {
    let stop = Arc::new(AtomicBool::new(false));
    let shared = Arc::new(Mutex::new(SharedState {
        status: match config.mode {
            VrSyncMode::Off => aurora_i18n::tr!("vr-sync-mode-off").to_owned(),
            VrSyncMode::Host => aurora_i18n::tr!("vr-sync-status-starting", port = config.port),
            VrSyncMode::Join => aurora_i18n::tr!("vr-sync-status-connecting", host = config.host.as_str()),
        },
        ..Default::default()
    }));
    let stop_bg = Arc::clone(&stop);
    let shared_bg = Arc::clone(&shared);
    let cfg_bg = config.clone();
    let handle = std::thread::Builder::new()
        .name("aurora-vr-sync".to_owned())
        .spawn(move || {
            for prev in retire {
                let _ = prev.join();
            }
            if stop_bg.load(Ordering::Acquire) {
                return;
            }
            match cfg_bg.mode {
                VrSyncMode::Off => {}
                VrSyncMode::Host => run_host(cfg_bg, bind_override, stop_bg, shared_bg),
                VrSyncMode::Join => run_join(cfg_bg, stop_bg, shared_bg),
            }
        })
        .ok();
    Worker {
        config,
        stop,
        shared,
        handle,
    }
}

fn past(now: Instant, delta: Duration) -> Instant {
    now.checked_sub(delta).unwrap_or(now)
}

fn relay_frame(
    frame: &[u8; PACKET_LEN],
    pkt_region: u64,
    exclude_udp: Option<SocketAddr>,
    exclude_tcp: Option<SocketAddr>,
    udp_v4: &UdpSocket,
    udp_v6: Option<&UdpSocket>,
    udp_peers: &mut HashMap<SocketAddr, UdpPeer>,
    tcp_peers: &mut HashMap<SocketAddr, TcpPeer>,
    tcp_dead: &mut Vec<SocketAddr>,
    now: Instant,
) {
    for (&dst, info) in udp_peers.iter_mut() {
        if exclude_udp == Some(dst) {
            continue;
        }
        if info.region == 0 || pkt_region == 0 || info.region == pkt_region {
            let sock = if info.is_v6 {
                match udp_v6 {
                    Some(s) => s,
                    None => continue,
                }
            } else {
                udp_v4
            };
            if sock.send_to(frame, dst).is_ok() {
                info.last_tx = now;
            }
        }
    }
    for (&dst, peer) in tcp_peers.iter_mut() {
        if exclude_tcp == Some(dst) || !peer.authenticated {
            continue;
        }
        if peer.region == 0 || pkt_region == 0 || peer.region == pkt_region {
            match peer.tx.send_frame(&mut peer.stream, frame, now) {
                Ok(true) => peer.last_tx = now,
                Ok(false) => {}
                Err(()) => tcp_dead.push(dst),
            }
        }
    }
}

fn run_host(config: SyncConfig, bind_override: Option<SocketAddr>, stop: Arc<AtomicBool>, shared: Arc<Mutex<SharedState>>) {
    let bind_addr = bind_override.unwrap_or_else(|| SocketAddr::from(([0, 0, 0, 0], config.port)));
    // proxy-guard: opt-in peer-to-peer VR sync room host listener
    let udp_v4 = match UdpSocket::bind(bind_addr) {
        Ok(s) => s,
        Err(err) => {
            shared.lock().status = aurora_i18n::tr!("vr-sync-status-bind-failed", port = config.port, err = err.to_string());
            while !stop.load(Ordering::Acquire) {
                std::thread::sleep(Duration::from_millis(50));
            }
            return;
        }
    };
    let _ = udp_v4.set_read_timeout(Some(READ_TIMEOUT));
    let local_port = udp_v4.local_addr().map_or(config.port, |a| a.port());

    let tcp_v4 = match TcpListener::bind(SocketAddr::new(bind_addr.ip(), local_port)) {
        Ok(l) => {
            let _ = l.set_nonblocking(true);
            log::info!("VR Sync host TCP listener active on {}:{}", bind_addr.ip(), local_port);
            Some(l)
        }
        Err(err) => {
            log::warn!("VR Sync host could not bind TCP port {local_port}: {err} (continuing UDP-only)");
            None
        }
    };

    let (udp_v6, tcp_v6) = if bind_override.is_none() {
        let v6_addr = SocketAddr::new(IpAddr::V6(std::net::Ipv6Addr::UNSPECIFIED), local_port);
        let u6 = bind_ipv6_only_udp(v6_addr)
            .inspect(|_| log::info!("VR Sync host IPv6 UDP listener active on [::]:{local_port}"))
            .inspect_err(|err| log::warn!("VR Sync host could not bind IPv6 UDP [::]:{local_port}: {err}"))
            .ok();
        let t6 = bind_ipv6_only_tcp(v6_addr)
            .inspect(|_| log::info!("VR Sync host IPv6 TCP listener active on [::]:{local_port}"))
            .inspect_err(|err| log::warn!("VR Sync host could not bind IPv6 TCP [::]:{local_port}: {err}"))
            .ok();
        (u6, t6)
    } else {
        (None, None)
    };

    let tcp_active = tcp_v4.is_some() || tcp_v6.is_some();
    let proto = if tcp_active { "UDP+TCP" } else { "UDP" };
    let display_ip = detect_lan_ip().map(|ip| ip.to_string()).unwrap_or_else(|| "0.0.0.0".to_owned());
    let room_hash = hash_room(&config.room);
    log::info!("VR Sync host listening ({proto}) on 0.0.0.0:{local_port} (display {display_ip}:{local_port})");

    let mut udp_peers: HashMap<SocketAddr, UdpPeer> = HashMap::new();
    let mut tcp_peers: HashMap<SocketAddr, TcpPeer> = HashMap::new();
    let mut tcp_dead: Vec<SocketAddr> = Vec::new();
    let mut seq: u32 = 0;
    let mut rx_bad_room: u64 = 0;
    let now_init = Instant::now();
    let mut last_send = past(now_init, SEND_INTERVAL);
    let mut last_keepalive = past(now_init, KEEPALIVE_INTERVAL);
    let mut last_had_pose = false;
    let mut buf = [0u8; 256];
    let bad_room_frame = encode_bad_room();

    while !stop.load(Ordering::Acquire) {
        let (local_id, local_region, own_pose) = {
            let st = shared.lock();
            (st.local_avatar_id, st.region, st.own_pose)
        };
        tcp_dead.clear();

        // Accept pending TCP connections (IPv4 + optional IPv6).
        for listener in [tcp_v4.as_ref(), tcp_v6.as_ref()].into_iter().flatten() {
            for _ in 0..MAX_PEERS {
                match listener.accept() {
                    Ok((stream, src)) => {
                        let same_ip_udp_claim = udp_peers.iter().any(|(a, p)| a.ip() == src.ip() && p.avatar_id.is_some());
                        let same_ip_tcp_pending = tcp_peers.iter().any(|(a, p)| a.ip() == src.ip() && !p.authenticated);
                        let full = udp_peers.len() + tcp_peers.len() >= MAX_PEERS;
                        if full && !(same_ip_udp_claim && !same_ip_tcp_pending) {
                            drop(stream);
                            continue;
                        }
                        let _ = stream.set_nodelay(true);
                        let _ = stream.set_nonblocking(true);
                        let now = Instant::now();
                        log::debug!("VR Sync TCP connection accepted from {src}");
                        tcp_peers.insert(
                            src,
                            TcpPeer {
                                stream,
                                region: 0,
                                last_seen: now,
                                last_tx: past(now, HOST_ACK_COOLDOWN),
                                rx_buf: [0u8; PACKET_LEN],
                                rx_len: 0,
                                tx: TcpTx::default(),
                                authenticated: false,
                                provisional_handover: full,
                                avatar_id: None,
                            },
                        );
                    }
                    Err(ref e) if e.kind() == ErrorKind::WouldBlock => break,
                    Err(_) => break,
                }
            }
        }

        // Drain UDP sockets (IPv4 + optional IPv6).
        let udp_sources: [(bool, &UdpSocket); 2] = match udp_v6.as_ref() {
            Some(v6) => [(false, &udp_v4), (true, v6)],
            None => [(false, &udp_v4), (false, &udp_v4)],
        };
        let udp_count = if udp_v6.is_some() { 2 } else { 1 };
        for &(is_v6, sock) in &udp_sources[..udp_count] {
            for _ in 0..MAX_PACKETS_PER_TICK {
                match sock.recv_from(&mut buf) {
                    Ok((len, src)) => {
                        let now = Instant::now();
                        match classify_packet(&buf[..len], room_hash) {
                            DecodeResult::Valid(pkt) => {
                                let is_new = !udp_peers.contains_key(&src);
                                if is_new && udp_peers.len() + tcp_peers.len() >= MAX_PEERS {
                                    continue;
                                }
                                let existing_avatar = udp_peers.get(&src).and_then(|p| p.avatar_id);
                                let id_claimed_tcp =
                                    !pkt.avatar_id.is_nil() && tcp_peers.values().any(|p| p.avatar_id == Some(pkt.avatar_id));
                                let id_claimed_other_ip_udp = !pkt.avatar_id.is_nil()
                                    && (pkt.avatar_id == local_id
                                        || udp_peers.iter().any(|(&other_src, p)| {
                                            other_src != src && other_src.ip() != src.ip() && p.avatar_id == Some(pkt.avatar_id)
                                        }));
                                let id_mismatch = !pkt.avatar_id.is_nil() && existing_avatar.is_some_and(|id| id != pkt.avatar_id);
                                if id_claimed_tcp || id_claimed_other_ip_udp || id_mismatch {
                                    continue;
                                }
                                // Allow verified same-IP UDP port-rebind handover only when the incoming
                                // packet is fresh (never let a delayed packet kill an active TCP peer).
                                if !pkt.avatar_id.is_nil() {
                                    let has_other_same_ip_udp = udp_peers.iter().any(|(&other_src, p)| {
                                        other_src != src && other_src.ip() == src.ip() && p.avatar_id == Some(pkt.avatar_id)
                                    });
                                    if has_other_same_ip_udp {
                                        let stale = shared
                                            .lock()
                                            .inbound
                                            .get(&pkt.avatar_id)
                                            .is_some_and(|existing| pkt.seq.wrapping_sub(existing.seq) >= 0x8000_0000);
                                        if stale {
                                            continue;
                                        }
                                        udp_peers.retain(|&other_src, p| {
                                            !(other_src != src && other_src.ip() == src.ip() && p.avatar_id == Some(pkt.avatar_id))
                                        });
                                    }
                                }
                                let should_ack = match udp_peers.get_mut(&src) {
                                    Some(info) => {
                                        info.region = pkt.region;
                                        info.last_seen = now;
                                        info.is_v6 = is_v6;
                                        if info.avatar_id.is_none() && !pkt.avatar_id.is_nil() {
                                            info.avatar_id = Some(pkt.avatar_id);
                                        }
                                        now.duration_since(info.last_tx) >= HOST_ACK_COOLDOWN
                                    }
                                    None => {
                                        log::info!("VR Sync UDP peer joined: {src}");
                                        udp_peers.insert(
                                            src,
                                            UdpPeer {
                                                region: pkt.region,
                                                last_seen: now,
                                                last_tx: past(now, HOST_ACK_COOLDOWN),
                                                is_v6,
                                                avatar_id: (!pkt.avatar_id.is_nil()).then_some(pkt.avatar_id),
                                            },
                                        );
                                        true
                                    }
                                };

                                if should_ack {
                                    seq = seq.wrapping_add(1);
                                    let ack_pose =
                                        if local_id.is_nil() || (local_region != 0 && pkt.region != 0 && local_region != pkt.region) {
                                            None
                                        } else {
                                            own_pose
                                        };
                                    let ack = encode_packet(room_hash, local_id, local_region, seq, ack_pose);
                                    if let Err(err) = sock.send_to(&ack, src) {
                                        log::warn!("VR Sync host UDP ACK to {src} failed: {err}");
                                    } else if let Some(info) = udp_peers.get_mut(&src) {
                                        info.last_tx = now;
                                    }
                                }

                                if pkt.pose.is_some() || !pkt.avatar_id.is_nil() {
                                    let frame: [u8; PACKET_LEN] = buf[..PACKET_LEN].try_into().expect("checked length");
                                    relay_frame(
                                        &frame,
                                        pkt.region,
                                        Some(src),
                                        None,
                                        &udp_v4,
                                        udp_v6.as_ref(),
                                        &mut udp_peers,
                                        &mut tcp_peers,
                                        &mut tcp_dead,
                                        now,
                                    );
                                }
                                if !pkt.avatar_id.is_nil() && pkt.avatar_id != local_id {
                                    update_inbound(&mut shared.lock().inbound, pkt, now);
                                }
                            }
                            DecodeResult::BadRoom => {
                                rx_bad_room = rx_bad_room.saturating_add(1);
                                let _ = sock.send_to(&bad_room_frame, src);
                                log::debug!("VR Sync host rejected UDP packet from {src}: room code mismatch");
                            }
                            DecodeResult::Invalid => {}
                        }
                    }
                    Err(ref e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => break,
                    Err(ref e) if e.kind() == ErrorKind::ConnectionReset => continue,
                    Err(_) => break,
                }
            }
        }

        // Drain TCP peers (collect decoded frames first so we can relay cleanly without borrow conflicts).
        let mut tcp_relays: Vec<(SocketAddr, DecodedPacket, [u8; PACKET_LEN], Instant)> = Vec::new();
        let mut tcp_handovers: Vec<(SocketAddr, Uuid)> = Vec::new();
        let over_capacity = udp_peers.len() + tcp_peers.len() > MAX_PEERS;
        let tcp_addrs: Vec<SocketAddr> = tcp_peers.keys().copied().collect();
        for src in tcp_addrs {
            if tcp_dead.contains(&src) {
                continue;
            }
            let same_ip_udp_ids: Vec<Uuid> = udp_peers
                .iter()
                .filter(|&(&other_src, _)| other_src.ip() == src.ip())
                .filter_map(|(_, p)| p.avatar_id)
                .collect();
            let other_ip_claimed: Vec<Uuid> = udp_peers
                .iter()
                .filter(|&(&other_src, _)| other_src.ip() != src.ip())
                .filter_map(|(_, p)| p.avatar_id)
                .chain(
                    tcp_peers
                        .iter()
                        .filter(|&(&other_src, _)| other_src != src && other_src.ip() != src.ip())
                        .filter_map(|(_, p)| p.avatar_id),
                )
                .collect();
            let Some(peer) = tcp_peers.get_mut(&src) else {
                continue;
            };
            let now = Instant::now();
            if !peer.tx.flush(&mut peer.stream, now) {
                tcp_dead.push(src);
                continue;
            }
            let mut alive = true;
            for _ in 0..MAX_PACKETS_PER_TICK {
                let want = PACKET_LEN - peer.rx_len;
                match peer.stream.read(&mut peer.rx_buf[peer.rx_len..peer.rx_len + want]) {
                    Ok(0) => {
                        alive = false;
                        break;
                    }
                    Ok(n) => {
                        peer.rx_len += n;
                        // Early scanner defense (e.g. Minecraft probes on port 25565).
                        if peer.rx_len >= 4 && peer.rx_buf[0..4] != MAGIC {
                            log::debug!("VR Sync dropping non-AVRS TCP connection from {src}");
                            alive = false;
                            break;
                        }
                        if peer.rx_len == PACKET_LEN {
                            let frame = peer.rx_buf;
                            peer.rx_len = 0;
                            let rx_now = Instant::now();
                            match classify_packet(&frame, room_hash) {
                                DecodeResult::Valid(pkt) => {
                                    if !peer.authenticated
                                        && peer.provisional_handover
                                        && over_capacity
                                        && (pkt.avatar_id.is_nil() || !same_ip_udp_ids.contains(&pkt.avatar_id))
                                    {
                                        alive = false;
                                        break;
                                    }
                                    if !pkt.avatar_id.is_nil() {
                                        let id_taken = pkt.avatar_id == local_id || other_ip_claimed.contains(&pkt.avatar_id);
                                        let id_changed = peer.avatar_id.is_some_and(|id| id != pkt.avatar_id);
                                        if id_taken || id_changed {
                                            continue;
                                        }
                                        if peer.avatar_id.is_none() {
                                            peer.avatar_id = Some(pkt.avatar_id);
                                            tcp_handovers.push((src, pkt.avatar_id));
                                        }
                                    }
                                    if !peer.authenticated {
                                        log::info!("VR Sync TCP peer joined: {src}");
                                        peer.authenticated = true;
                                        peer.provisional_handover = false;
                                    }
                                    peer.region = pkt.region;
                                    peer.last_seen = rx_now;
                                    if rx_now.duration_since(peer.last_tx) >= HOST_ACK_COOLDOWN {
                                        seq = seq.wrapping_add(1);
                                        let ack_pose =
                                            if local_id.is_nil() || (local_region != 0 && pkt.region != 0 && local_region != pkt.region) {
                                                None
                                            } else {
                                                own_pose
                                            };
                                        let ack = encode_packet(room_hash, local_id, local_region, seq, ack_pose);
                                        match peer.tx.send_frame(&mut peer.stream, &ack, rx_now) {
                                            Ok(true) => peer.last_tx = rx_now,
                                            Ok(false) => {}
                                            Err(()) => {
                                                alive = false;
                                                break;
                                            }
                                        }
                                    }
                                    if pkt.pose.is_some() || !pkt.avatar_id.is_nil() {
                                        tcp_relays.push((src, pkt, frame, rx_now));
                                    }
                                    if !pkt.avatar_id.is_nil() && pkt.avatar_id != local_id {
                                        update_inbound(&mut shared.lock().inbound, pkt, rx_now);
                                    }
                                }
                                DecodeResult::BadRoom => {
                                    rx_bad_room = rx_bad_room.saturating_add(1);
                                    let _ = peer.stream.write(&bad_room_frame);
                                    log::debug!("VR Sync host rejected TCP peer {src}: room code mismatch");
                                    alive = false;
                                    break;
                                }
                                DecodeResult::Invalid => {
                                    alive = false;
                                    break;
                                }
                            }
                        }
                    }
                    Err(ref e) if e.kind() == ErrorKind::Interrupted => continue,
                    Err(ref e) if e.kind() == ErrorKind::WouldBlock => break,
                    Err(_) => {
                        alive = false;
                        break;
                    }
                }
            }
            if !alive {
                tcp_dead.push(src);
            }
        }

        // Select one winning TCP source per avatar (ignoring already-dead sources)
        // so competing same-IP handovers in one tick cannot mutually retire each other.
        let mut handover_winners: HashMap<Uuid, SocketAddr> = HashMap::new();
        for (src, avatar_id) in tcp_handovers {
            if !tcp_dead.contains(&src) {
                handover_winners.insert(avatar_id, src);
            }
        }
        for (avatar_id, winner_src) in handover_winners {
            udp_peers.retain(|&other_src, p| !(other_src.ip() == winner_src.ip() && p.avatar_id == Some(avatar_id)));
            for (&other_src, p) in &tcp_peers {
                if other_src != winner_src && other_src.ip() == winner_src.ip() && p.avatar_id == Some(avatar_id) {
                    tcp_dead.push(other_src);
                }
            }
        }

        for (src, pkt, frame, rx_now) in tcp_relays {
            relay_frame(
                &frame,
                pkt.region,
                None,
                Some(src),
                &udp_v4,
                udp_v6.as_ref(),
                &mut udp_peers,
                &mut tcp_peers,
                &mut tcp_dead,
                rx_now,
            );
        }

        let now = Instant::now();
        for dead in tcp_dead.drain(..) {
            tcp_peers.remove(&dead);
        }
        udp_peers.retain(|_, info| now.duration_since(info.last_seen) <= PEER_TIMEOUT);
        tcp_peers.retain(|_, peer| now.duration_since(peer.last_seen) <= PEER_TIMEOUT);

        let cleared = last_had_pose && own_pose.is_none();
        let should_send_pose = !local_id.is_nil() && own_pose.is_some() && now.duration_since(last_send) >= SEND_INTERVAL;
        let should_keepalive = now.duration_since(last_keepalive) >= KEEPALIVE_INTERVAL;

        if cleared || should_send_pose || should_keepalive {
            seq = seq.wrapping_add(1);
            // Keep sending our active pose on keepalive ticks so peers in the same
            // region never receive a spurious `pose: None` packet that clears our avatar.
            let pose_pkt = if !local_id.is_nil() && (cleared || should_send_pose || (should_keepalive && own_pose.is_some())) {
                Some(encode_packet(
                    room_hash,
                    local_id,
                    local_region,
                    seq,
                    if cleared { None } else { own_pose },
                ))
            } else {
                None
            };
            let keepalive_pkt = should_keepalive.then(|| encode_packet(room_hash, local_id, local_region, seq, None));
            for (&dst, info) in &mut udp_peers {
                let same_region = info.region == 0 || local_region == 0 || info.region == local_region;
                let sock = if info.is_v6 {
                    match udp_v6.as_ref() {
                        Some(s) => s,
                        None => continue,
                    }
                } else {
                    &udp_v4
                };
                if let Some(ref pkt) = pose_pkt
                    && same_region
                {
                    if sock.send_to(pkt, dst).is_ok() {
                        info.last_tx = now;
                    }
                } else if let Some(ref pkt) = keepalive_pkt
                    && sock.send_to(pkt, dst).is_ok()
                {
                    info.last_tx = now;
                }
            }
            for (&dst, peer) in &mut tcp_peers {
                if !peer.authenticated {
                    continue;
                }
                let same_region = peer.region == 0 || local_region == 0 || peer.region == local_region;
                let frame = if let Some(ref pkt) = pose_pkt
                    && same_region
                {
                    Some(pkt)
                } else {
                    keepalive_pkt.as_ref()
                };
                if let Some(frame) = frame {
                    match peer.tx.send_frame(&mut peer.stream, frame, now) {
                        Ok(true) => peer.last_tx = now,
                        Ok(false) => {}
                        Err(()) => tcp_dead.push(dst),
                    }
                }
            }
            for dead in tcp_dead.drain(..) {
                tcp_peers.remove(&dead);
            }
            if pose_pkt.is_some() {
                last_send = now;
                last_had_pose = own_pose.is_some();
            }
            if should_keepalive {
                last_keepalive = now;
            }
        }

        let mut st = shared.lock();
        st.inbound.retain(|_, p| now.duration_since(p.received) <= POSE_EXPIRE);
        let auth_tcp = tcp_peers.values().filter(|p| p.authenticated).count();
        let peer_count = udp_peers.len() + auth_tcp;
        let addr_label = format!("{display_ip}:{local_port}");
        st.status = if peer_count > 0 {
            aurora_i18n::tr!("vr-sync-status-hosting", proto = proto, addr = addr_label, count = peer_count)
        } else if rx_bad_room > 0 {
            aurora_i18n::tr!("vr-sync-status-hosting-mismatch", proto = proto, addr = addr_label)
        } else {
            aurora_i18n::tr!("vr-sync-status-hosting", proto = proto, addr = addr_label, count = 0usize)
        };
    }

    // Send final clear packet so peers immediately release our pose.
    let (local_id, local_region) = {
        let st = shared.lock();
        (st.local_avatar_id, st.region)
    };
    if !local_id.is_nil() {
        let clear = encode_packet(room_hash, local_id, local_region, seq.wrapping_add(1), None);
        for (&dst, info) in &udp_peers {
            let sock = if info.is_v6 {
                match udp_v6.as_ref() {
                    Some(s) => s,
                    None => continue,
                }
            } else {
                &udp_v4
            };
            let _ = sock.send_to(&clear, dst);
        }
        for peer in tcp_peers.values_mut().filter(|p| p.authenticated) {
            let _ = peer.tx.send_frame(&mut peer.stream, &clear, Instant::now());
        }
    }
}

fn bind_join_udp_for(addr: SocketAddr) -> std::io::Result<UdpSocket> {
    let bind_ip: SocketAddr = if addr.is_ipv6() {
        "[::]:0".parse::<SocketAddr>().expect("valid IPv6 unspecified")
    } else {
        SocketAddr::from(([0, 0, 0, 0], 0))
    };
    // proxy-guard: opt-in peer-to-peer VR sync room UDP client socket
    let sock = UdpSocket::bind(bind_ip)?;
    let _ = sock.set_read_timeout(Some(READ_TIMEOUT));
    Ok(sock)
}

fn run_join(config: SyncConfig, stop: Arc<AtomicBool>, shared: Arc<Mutex<SharedState>>) {
    let room_hash = hash_room(&config.room);
    let mut socket: Option<UdpSocket> = None;
    let mut candidates: Vec<SocketAddr> = Vec::new();
    let mut cand_idx: usize = 0;
    let mut host_addr: Option<SocketAddr> = None;
    let now_init = Instant::now();
    let mut started_at = now_init;
    let mut last_resolve = past(now_init, RESOLVE_RETRY);
    let mut last_host_rx: Option<Instant> = None;
    let mut tcp_stream: Option<TcpStream> = None;
    let mut tcp_tx = TcpTx::default();
    let mut tcp_rx_buf = [0u8; PACKET_LEN];
    let mut tcp_rx_len: usize = 0;
    let mut tcp_connected_at: Option<Instant> = None;
    let mut last_tcp_attempt: Option<Instant> = None;
    let mut last_tcp_err: Option<String> = None;
    let mut room_mismatch = false;
    let mut active_proto: &'static str = "UDP";
    let mut was_connected = false;
    let mut seq: u32 = 0;
    let mut tx_count: u64 = 0;
    let mut last_send_err: Option<String> = None;
    let mut last_send = past(now_init, SEND_INTERVAL);
    let mut last_keepalive = past(now_init, KEEPALIVE_INTERVAL);
    let mut last_had_pose = false;
    let mut buf = [0u8; 256];

    while !stop.load(Ordering::Acquire) {
        let now = Instant::now();
        if host_addr.is_none() && now.duration_since(last_resolve) >= RESOLVE_RETRY {
            last_resolve = now;
            match resolve_join_addrs(&config.host, config.port) {
                Ok(addrs) => {
                    candidates = addrs;
                    cand_idx = 0;
                    let mut bound = None;
                    for (i, &addr) in candidates.iter().enumerate() {
                        match bind_join_udp_for(addr) {
                            Ok(s) => {
                                bound = Some((i, addr, s));
                                break;
                            }
                            Err(err) => {
                                shared.lock().status = aurora_i18n::tr!("vr-sync-status-socket-failed", err = err.to_string());
                            }
                        }
                    }
                    if let Some((i, addr, s)) = bound {
                        cand_idx = i;
                        log::info!(
                            "VR Sync client targeting {addr} from {}",
                            s.local_addr().map_or_else(|_| "?".into(), |a| a.to_string())
                        );
                        socket = Some(s);
                        host_addr = Some(addr);
                        started_at = now;
                        last_send_err = None;
                        last_tcp_err = None;
                        room_mismatch = false;
                        shared.lock().status = aurora_i18n::tr!("vr-sync-status-waiting", addr = addr.to_string());
                    }
                }
                Err(err) => {
                    shared.lock().status = err;
                }
            }
        }

        let (local_id, local_region, own_pose) = {
            let st = shared.lock();
            (st.local_avatar_id, st.region, st.own_pose)
        };

        let mut rotate_candidate = false;
        if let (Some(target), Some(sock)) = (host_addr, socket.as_ref()) {
            let mut drop_tcp = false;
            if let Some(stream) = tcp_stream.as_mut() {
                // TCP mode: drain fixed 136-byte frames.
                let rx_tick = Instant::now();
                if !tcp_tx.flush(stream, rx_tick) {
                    drop_tcp = true;
                } else {
                    for _ in 0..MAX_PACKETS_PER_TICK {
                        let want = PACKET_LEN - tcp_rx_len;
                        match stream.read(&mut tcp_rx_buf[tcp_rx_len..tcp_rx_len + want]) {
                            Ok(0) => {
                                drop_tcp = true;
                                break;
                            }
                            Ok(n) => {
                                tcp_rx_len += n;
                                if tcp_rx_len >= 4 && tcp_rx_buf[0..4] != MAGIC {
                                    drop_tcp = true;
                                    break;
                                }
                                if tcp_rx_len == PACKET_LEN {
                                    tcp_rx_len = 0;
                                    match classify_packet(&tcp_rx_buf, room_hash) {
                                        DecodeResult::Valid(pkt) => {
                                            let rx_now = Instant::now();
                                            room_mismatch = false;
                                            active_proto = "TCP";
                                            last_host_rx = Some(rx_now);
                                            last_tcp_err = None;
                                            if !was_connected {
                                                was_connected = true;
                                                log::info!("VR Sync connected via TCP to host {target}");
                                            }
                                            if !pkt.avatar_id.is_nil() && pkt.avatar_id != local_id {
                                                update_inbound(&mut shared.lock().inbound, pkt, rx_now);
                                            }
                                        }
                                        DecodeResult::BadRoom => {
                                            room_mismatch = true;
                                            drop_tcp = true;
                                            log::warn!("VR Sync rejected by host {target}: room code mismatch");
                                            break;
                                        }
                                        DecodeResult::Invalid => {
                                            drop_tcp = true;
                                            break;
                                        }
                                    }
                                }
                            }
                            Err(ref e) if e.kind() == ErrorKind::Interrupted => continue,
                            Err(ref e) if e.kind() == ErrorKind::WouldBlock => break,
                            Err(_) => {
                                drop_tcp = true;
                                break;
                            }
                        }
                    }
                }
                if !drop_tcp {
                    let now = Instant::now();
                    let stale_rx = last_host_rx
                        .into_iter()
                        .chain(tcp_connected_at)
                        .max()
                        .is_some_and(|t| now.duration_since(t) > PEER_TIMEOUT);
                    if stale_rx {
                        drop_tcp = true;
                    }
                }
                if !drop_tcp {
                    // Brief sleep to keep CPU low while TCP is non-blocking.
                    std::thread::sleep(READ_TIMEOUT);
                }
            } else {
                // UDP mode: drain incoming datagrams from the selected host only.
                for _ in 0..MAX_PACKETS_PER_TICK {
                    match sock.recv_from(&mut buf) {
                        Ok((len, src)) => {
                            if src != target {
                                continue;
                            }
                            match classify_packet(&buf[..len], room_hash) {
                                DecodeResult::Valid(pkt) => {
                                    let rx_now = Instant::now();
                                    room_mismatch = false;
                                    active_proto = "UDP";
                                    last_host_rx = Some(rx_now);
                                    last_tcp_err = None;
                                    if !was_connected {
                                        was_connected = true;
                                        log::info!("VR Sync connected via UDP to host {target} (reply from {src})");
                                    }
                                    if !pkt.avatar_id.is_nil() && pkt.avatar_id != local_id {
                                        update_inbound(&mut shared.lock().inbound, pkt, rx_now);
                                    }
                                }
                                DecodeResult::BadRoom => {
                                    room_mismatch = true;
                                    log::warn!("VR Sync UDP rejected by host {target}: room code mismatch");
                                }
                                DecodeResult::Invalid => {}
                            }
                        }
                        Err(ref e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => break,
                        Err(ref e) if e.kind() == ErrorKind::ConnectionReset => continue,
                        Err(_) => break,
                    }
                }
            }

            if drop_tcp {
                tcp_stream = None;
                tcp_tx = TcpTx::default();
                tcp_rx_len = 0;
                tcp_connected_at = None;
            }

            let now = Instant::now();
            let host_alive = last_host_rx.is_some_and(|t| now.duration_since(t) <= PEER_TIMEOUT);

            // Automatic TCP fallback if UDP gets no response.
            if tcp_stream.is_none()
                && !host_alive
                && now.duration_since(started_at) >= TCP_FALLBACK_DELAY
                && last_tcp_attempt.is_none_or(|t| now.duration_since(t) >= TCP_RETRY_INTERVAL)
            {
                last_tcp_attempt = Some(now);
                // proxy-guard: opt-in peer-to-peer VR sync room TCP fallback
                match TcpStream::connect_timeout(&target, TCP_CONNECT_TIMEOUT) {
                    Ok(mut s) => {
                        let _ = s.set_nodelay(true);
                        let _ = s.set_nonblocking(true);
                        seq = seq.wrapping_add(1);
                        let hello = encode_packet(
                            room_hash,
                            local_id,
                            local_region,
                            seq,
                            if local_id.is_nil() { None } else { own_pose },
                        );
                        let mut tx = TcpTx::default();
                        match tx.send_frame(&mut s, &hello, Instant::now()) {
                            Ok(_) => {
                                tx_count = tx_count.saturating_add(1);
                                last_send = Instant::now();
                                last_keepalive = last_send;
                                tcp_connected_at = Some(last_send);
                                tcp_tx = tx;
                                tcp_rx_len = 0;
                                tcp_stream = Some(s);
                                last_tcp_err = None;
                                log::info!("VR Sync TCP fallback connected to {target}");
                            }
                            Err(()) => {
                                last_tcp_err = Some("TCP send failed immediately after connect".to_owned());
                            }
                        }
                    }
                    Err(err) => {
                        let msg = match err.kind() {
                            ErrorKind::ConnectionRefused => aurora_i18n::tr!("vr-sync-err-tcp-refused").to_owned(),
                            ErrorKind::TimedOut => aurora_i18n::tr!("vr-sync-err-tcp-timeout").to_owned(),
                            _ => aurora_i18n::tr!("vr-sync-err-tcp-other", err = err.to_string()),
                        };
                        log::info!("VR Sync TCP fallback to {target} failed: {msg}");
                        last_tcp_err = Some(msg);
                        if candidates.len() > 1 {
                            rotate_candidate = true;
                        }
                    }
                }
            }

            let now = Instant::now();
            let cleared = last_had_pose && own_pose.is_none();
            let should_send_pose = !local_id.is_nil() && own_pose.is_some() && now.duration_since(last_send) >= SEND_INTERVAL;
            let should_keepalive = now.duration_since(last_keepalive) >= KEEPALIVE_INTERVAL;

            if cleared || should_send_pose || should_keepalive {
                seq = seq.wrapping_add(1);
                let pkt = encode_packet(
                    room_hash,
                    local_id,
                    local_region,
                    seq,
                    if cleared || local_id.is_nil() { None } else { own_pose },
                );
                if let Some(stream) = tcp_stream.as_mut() {
                    match tcp_tx.send_frame(stream, &pkt, now) {
                        Ok(true) => {
                            tx_count = tx_count.saturating_add(1);
                            last_send_err = None;
                        }
                        Ok(false) => {}
                        Err(()) => {
                            tcp_stream = None;
                            tcp_tx = TcpTx::default();
                            tcp_rx_len = 0;
                            tcp_connected_at = None;
                        }
                    }
                } else {
                    match sock.send_to(&pkt, target) {
                        Ok(_) => {
                            tx_count = tx_count.saturating_add(1);
                            last_send_err = None;
                        }
                        Err(err) => {
                            log::warn!("VR Sync send to {target} failed: {err}");
                            last_send_err = Some(err.to_string());
                        }
                    }
                }
                last_send = now;
                if should_keepalive {
                    last_keepalive = now;
                }
                last_had_pose = own_pose.is_some();
            }

            let mut st = shared.lock();
            st.inbound.retain(|_, p| now.duration_since(p.received) <= POSE_EXPIRE);
            let vr_peers = st.inbound.values().filter(|p| p.pose.is_some()).count();
            let target_str = target.to_string();
            if room_mismatch {
                was_connected = false;
                st.status = aurora_i18n::tr!("vr-sync-status-wrong-room", addr = target_str);
            } else if last_host_rx.is_some_and(|t| now.duration_since(t) <= PEER_TIMEOUT) {
                st.status = aurora_i18n::tr!(
                    "vr-sync-status-connected",
                    proto = active_proto,
                    addr = target_str,
                    count = vr_peers
                );
            } else if let Some(ref err) = last_tcp_err {
                was_connected = false;
                st.status = aurora_i18n::tr!("vr-sync-status-waiting-err", addr = target_str, err = err.as_str());
            } else if let Some(ref err) = last_send_err {
                was_connected = false;
                st.status = aurora_i18n::tr!("vr-sync-status-send-error", addr = target_str, err = err.as_str());
            } else {
                was_connected = false;
                st.status = aurora_i18n::tr!("vr-sync-status-waiting-sent", addr = target_str, count = tx_count);
            }
        } else {
            std::thread::sleep(Duration::from_millis(25));
        }

        if rotate_candidate && candidates.len() > 1 {
            let now = Instant::now();
            for step in 1..candidates.len() {
                let next_idx = (cand_idx + step) % candidates.len();
                let next_addr = candidates[next_idx];
                if let Ok(next_sock) = bind_join_udp_for(next_addr) {
                    cand_idx = next_idx;
                    host_addr = Some(next_addr);
                    socket = Some(next_sock);
                    started_at = now;
                    last_tcp_attempt = None;
                    last_send_err = None;
                    room_mismatch = false;
                    log::info!("VR Sync client rotating to next resolved address {next_addr}");
                    break;
                }
            }
        }
    }

    if let Some(target) = host_addr {
        let (local_id, local_region) = {
            let st = shared.lock();
            (st.local_avatar_id, st.region)
        };
        if !local_id.is_nil() {
            let clear = encode_packet(room_hash, local_id, local_region, seq.wrapping_add(1), None);
            if let Some(mut stream) = tcp_stream {
                let _ = tcp_tx.send_frame(&mut stream, &clear, Instant::now());
            } else if let Some(sock) = socket.as_ref() {
                let _ = sock.send_to(&clear, target);
            }
        }
    }
}

fn update_inbound(inbound: &mut HashMap<Uuid, InboundPose>, pkt: DecodedPacket, now: Instant) {
    if pkt.avatar_id.is_nil() {
        return;
    }
    if !inbound.contains_key(&pkt.avatar_id) && inbound.len() >= MAX_INBOUND {
        return;
    }
    if let Some(existing) = inbound.get(&pkt.avatar_id)
        && pkt.seq.wrapping_sub(existing.seq) >= 0x8000_0000
    {
        return;
    }
    inbound.insert(
        pkt.avatar_id,
        InboundPose {
            region: pkt.region,
            seq: pkt.seq,
            pose: pkt.pose,
            received: now,
        },
    );
}

fn bind_ipv6_only_udp(addr: SocketAddr) -> std::io::Result<UdpSocket> {
    // proxy-guard: opt-in peer-to-peer VR sync room IPv6-only UDP host listener
    let sock = socket2::Socket::new(socket2::Domain::IPV6, socket2::Type::DGRAM, Some(socket2::Protocol::UDP))?;
    sock.set_only_v6(true)?;
    sock.set_nonblocking(true)?;
    sock.bind(&addr.into())?;
    Ok(sock.into())
}

fn bind_ipv6_only_tcp(addr: SocketAddr) -> std::io::Result<TcpListener> {
    // proxy-guard: opt-in peer-to-peer VR sync room IPv6-only TCP host listener
    let sock = socket2::Socket::new(socket2::Domain::IPV6, socket2::Type::STREAM, Some(socket2::Protocol::TCP))?;
    sock.set_only_v6(true)?;
    // Match std::net::TcpListener::bind on Unix so restarts don't fail with EADDRINUSE during TIME_WAIT.
    #[cfg(not(windows))]
    sock.set_reuse_address(true)?;
    sock.set_nonblocking(true)?;
    sock.bind(&addr.into())?;
    sock.listen(16)?;
    Ok(sock.into())
}

fn smooth_targets(prev: VrLocalTargets, next: VrLocalTargets, alpha: f32) -> VrLocalTargets {
    let head_rotation = match (prev.head_rotation, next.head_rotation) {
        (Some(a), Some(b)) => Some(a.slerp(b, alpha).normalize()),
        (_, b) => b,
    };
    let hands = [0usize, 1].map(|i| match (prev.hands[i], next.hands[i]) {
        (Some(a), Some(b)) => Some(VrHandLocal {
            position: a.position.lerp(b.position, alpha),
            rotation: a.rotation.slerp(b.rotation, alpha).normalize(),
            fingers: std::array::from_fn(|k| a.fingers[k] + (b.fingers[k] - a.fingers[k]) * alpha),
        }),
        (_, b) => b,
    });
    let body_offset = match (prev.body_offset, next.body_offset) {
        (Some(a), Some(b)) => Some(a.lerp(b, alpha)),
        (_, b) => b,
    };
    VrLocalTargets {
        head_rotation,
        hands,
        body_offset,
    }
}

pub fn hash_room(room: &str) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in room.trim().as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    hash
}

pub fn resolve_join_addrs(host: &str, default_port: u16) -> Result<Vec<SocketAddr>, String> {
    let raw = host.trim();
    let trimmed = raw
        .strip_prefix("udp://")
        .or_else(|| raw.strip_prefix("tcp://"))
        .or_else(|| raw.strip_prefix("ws://"))
        .or_else(|| raw.strip_prefix("wss://"))
        .or_else(|| raw.strip_prefix("http://"))
        .or_else(|| raw.strip_prefix("https://"))
        .unwrap_or(raw)
        .trim_end_matches('/');
    if trimmed.is_empty() {
        return Err(aurora_i18n::tr!("vr-sync-err-enter-host").to_owned());
    }
    if let Ok(addr) = trimmed.parse::<SocketAddr>() {
        return Ok(vec![addr]);
    }
    let candidate = if trimmed.contains(':') && !trimmed.starts_with('[') && trimmed.matches(':').count() > 1 {
        format!("[{trimmed}]:{default_port}")
    } else if trimmed.starts_with('[') && !trimmed.contains("]:") {
        format!("{trimmed}:{default_port}")
    } else if trimmed.contains(':') {
        trimmed.to_owned()
    } else {
        format!("{trimmed}:{default_port}")
    };
    let resolved = candidate
        .to_socket_addrs() // proxy-guard: opt-in peer-to-peer VR sync room host address lookup
        .map_err(|e| aurora_i18n::tr!("vr-sync-err-resolve", host = trimmed, err = e.to_string()))?;
    let mut v4 = Vec::new();
    let mut v6 = Vec::new();
    for addr in resolved {
        let bucket = if addr.is_ipv4() { &mut v4 } else { &mut v6 };
        if !bucket.contains(&addr) {
            bucket.push(addr);
        }
    }
    v4.extend(v6);
    if v4.is_empty() {
        Err(aurora_i18n::tr!("vr-sync-err-no-addr", host = trimmed))
    } else {
        Ok(v4)
    }
}

#[cfg(test)]
pub fn resolve_join_addr(host: &str, default_port: u16) -> Result<SocketAddr, String> {
    resolve_join_addrs(host, default_port)?
        .into_iter()
        .next()
        .ok_or_else(|| aurora_i18n::tr!("vr-sync-err-no-addr", host = host.trim()))
}

fn detect_lan_ip() -> Option<IpAddr> {
    let sock = UdpSocket::bind("0.0.0.0:0").ok()?; // proxy-guard: local routing table probe for LAN IP display (no traffic sent)
    sock.connect("1.1.1.1:80").ok()?;
    sock.local_addr().ok().map(|a| a.ip())
}

fn encode_bad_room() -> [u8; PACKET_LEN] {
    let mut buf = [0u8; PACKET_LEN];
    buf[0..4].copy_from_slice(&MAGIC);
    buf[4] = VERSION;
    buf[5] = FLAG_BAD_ROOM;
    buf
}

fn encode_packet(room_hash: u64, avatar_id: Uuid, region: u64, seq: u32, pose: Option<VrLocalTargets>) -> [u8; PACKET_LEN] {
    let mut buf = [0u8; PACKET_LEN];
    buf[0..4].copy_from_slice(&MAGIC);
    buf[4] = VERSION;
    let mut flags = 0u8;
    buf[6..14].copy_from_slice(&room_hash.to_le_bytes());
    buf[14..30].copy_from_slice(avatar_id.as_bytes());
    buf[30..38].copy_from_slice(&region.to_le_bytes());
    buf[38..42].copy_from_slice(&seq.to_le_bytes());

    if let Some(p) = pose {
        if let Some(q) = p.head_rotation.filter(|q| q.is_finite() && q.length_squared() > 0.5) {
            flags |= FLAG_HEAD;
            write_quat(&mut buf[42..58], q.normalize());
        }
        if let Some(l) = p.hands[0].filter(|h| h.position.is_finite() && h.rotation.is_finite() && h.rotation.length_squared() > 0.5) {
            flags |= FLAG_LEFT;
            write_vec3(&mut buf[58..70], l.position);
            write_quat(&mut buf[70..86], l.rotation.normalize());
            for (k, &c) in l.fingers.iter().enumerate() {
                buf[114 + k] = (if c.is_finite() { c.clamp(0.0, 1.0) } else { 0.0 } * 255.0).round() as u8;
            }
        }
        if let Some(r) = p.hands[1].filter(|h| h.position.is_finite() && h.rotation.is_finite() && h.rotation.length_squared() > 0.5) {
            flags |= FLAG_RIGHT;
            write_vec3(&mut buf[86..98], r.position);
            write_quat(&mut buf[98..114], r.rotation.normalize());
            for (k, &c) in r.fingers.iter().enumerate() {
                buf[119 + k] = (if c.is_finite() { c.clamp(0.0, 1.0) } else { 0.0 } * 255.0).round() as u8;
            }
        }
        if let Some(offset) = p.body_offset.filter(|v| v.is_finite()) {
            flags |= FLAG_BODY_OFFSET;
            write_vec3(&mut buf[124..136], crate::scene::vr_ik::clamp_visual_shift(offset));
        }
    }
    buf[5] = flags;
    buf
}

fn classify_packet(buf: &[u8], expected_room_hash: u64) -> DecodeResult {
    if buf.len() != PACKET_LEN || buf[0..4] != MAGIC || buf[4] != VERSION {
        return DecodeResult::Invalid;
    }
    let flags = buf[5];
    if flags == FLAG_BAD_ROOM {
        return DecodeResult::BadRoom;
    }
    let Ok(room_bytes) = buf[6..14].try_into() else {
        return DecodeResult::Invalid;
    };
    let room_hash = u64::from_le_bytes(room_bytes);
    if room_hash != expected_room_hash {
        return DecodeResult::BadRoom;
    }
    let Ok(id_bytes) = buf[14..30].try_into() else {
        return DecodeResult::Invalid;
    };
    let avatar_id = Uuid::from_bytes(id_bytes);
    if avatar_id.is_nil() && flags != 0 {
        return DecodeResult::Invalid;
    }
    let Ok(region_bytes) = buf[30..38].try_into() else {
        return DecodeResult::Invalid;
    };
    let Ok(seq_bytes) = buf[38..42].try_into() else {
        return DecodeResult::Invalid;
    };
    let region = u64::from_le_bytes(region_bytes);
    let seq = u32::from_le_bytes(seq_bytes);

    if flags == 0 {
        return DecodeResult::Valid(DecodedPacket {
            avatar_id,
            region,
            seq,
            pose: None,
        });
    }

    let head_rotation = if flags & FLAG_HEAD != 0 {
        let Some(q) = read_quat(&buf[42..58]) else {
            return DecodeResult::Invalid;
        };
        Some(q)
    } else {
        None
    };
    let left = if flags & FLAG_LEFT != 0 {
        let (Some(position), Some(rotation)) = (read_vec3(&buf[58..70]), read_quat(&buf[70..86])) else {
            return DecodeResult::Invalid;
        };
        let fingers = std::array::from_fn(|k| buf[114 + k] as f32 / 255.0);
        Some(VrHandLocal {
            position,
            rotation,
            fingers,
        })
    } else {
        None
    };
    let right = if flags & FLAG_RIGHT != 0 {
        let (Some(position), Some(rotation)) = (read_vec3(&buf[86..98]), read_quat(&buf[98..114])) else {
            return DecodeResult::Invalid;
        };
        let fingers = std::array::from_fn(|k| buf[119 + k] as f32 / 255.0);
        Some(VrHandLocal {
            position,
            rotation,
            fingers,
        })
    } else {
        None
    };

    let body_offset = if flags & FLAG_BODY_OFFSET != 0 {
        let Some(v) = read_vec3(&buf[124..136]) else {
            return DecodeResult::Invalid;
        };
        Some(crate::scene::vr_ik::clamp_visual_shift(v))
    } else {
        None
    };

    DecodeResult::Valid(DecodedPacket {
        avatar_id,
        region,
        seq,
        pose: Some(VrLocalTargets {
            head_rotation,
            hands: [left, right],
            body_offset,
        }),
    })
}

#[cfg(test)]
fn decode_packet(buf: &[u8], expected_room_hash: u64) -> Option<DecodedPacket> {
    match classify_packet(buf, expected_room_hash) {
        DecodeResult::Valid(pkt) => Some(pkt),
        DecodeResult::BadRoom | DecodeResult::Invalid => None,
    }
}

fn write_vec3(dst: &mut [u8], v: Vec3) {
    dst[0..4].copy_from_slice(&v.x.to_le_bytes());
    dst[4..8].copy_from_slice(&v.y.to_le_bytes());
    dst[8..12].copy_from_slice(&v.z.to_le_bytes());
}

fn write_quat(dst: &mut [u8], q: Quat) {
    dst[0..4].copy_from_slice(&q.x.to_le_bytes());
    dst[4..8].copy_from_slice(&q.y.to_le_bytes());
    dst[8..12].copy_from_slice(&q.z.to_le_bytes());
    dst[12..16].copy_from_slice(&q.w.to_le_bytes());
}

fn read_vec3(src: &[u8]) -> Option<Vec3> {
    let v = Vec3::new(
        f32::from_le_bytes(src[0..4].try_into().ok()?),
        f32::from_le_bytes(src[4..8].try_into().ok()?),
        f32::from_le_bytes(src[8..12].try_into().ok()?),
    );
    (v.is_finite() && v.length() <= MAX_HAND_LOCAL_M).then_some(v)
}

fn read_quat(src: &[u8]) -> Option<Quat> {
    let q = Quat::from_xyzw(
        f32::from_le_bytes(src[0..4].try_into().ok()?),
        f32::from_le_bytes(src[4..8].try_into().ok()?),
        f32::from_le_bytes(src[8..12].try_into().ok()?),
        f32::from_le_bytes(src[12..16].try_into().ok()?),
    );
    (q.is_finite() && q.length_squared() > 0.5).then(|| q.normalize())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pick_free_port() -> u16 {
        for _ in 0..32 {
            let tcp = TcpListener::bind("127.0.0.1:0").expect("bind ephemeral tcp");
            let port = tcp.local_addr().expect("tcp local addr").port();
            if UdpSocket::bind(SocketAddr::from(([127, 0, 0, 1], port))).is_ok() {
                drop(tcp);
                return port;
            }
        }
        panic!("could not find a free UDP+TCP port pair");
    }

    #[test]
    fn vr_sync_packet_roundtrip_and_validation() {
        let room = hash_room("friends");
        let id = Uuid::new_v4();
        let region = 0x1234_5678_9abc_def0;
        let pose = VrLocalTargets {
            head_rotation: Some(Quat::from_rotation_z(0.5).normalize()),
            hands: [
                Some(VrHandLocal {
                    position: Vec3::new(0.3, 0.2, 0.4),
                    rotation: Quat::from_rotation_x(0.4).normalize(),
                    fingers: [0.1, 0.25, 0.5, 0.75, 1.0],
                }),
                Some(VrHandLocal {
                    position: Vec3::new(0.35, -0.25, 0.45),
                    rotation: Quat::from_rotation_y(-0.3).normalize(),
                    fingers: [0.9, 0.0, 0.8, 0.7, 0.6],
                }),
            ],
            body_offset: Some(Vec3::new(0.14, -0.09, -0.32)),
        };
        let bytes = encode_packet(room, id, region, 42, Some(pose));
        assert_eq!(bytes.len(), PACKET_LEN);

        let decoded = decode_packet(&bytes, room).expect("decode valid packet");
        assert_eq!(decoded.avatar_id, id);
        assert_eq!(decoded.region, region);
        assert_eq!(decoded.seq, 42);
        let p = decoded.pose.expect("pose present");
        assert!(p.head_rotation.unwrap().angle_between(pose.head_rotation.unwrap()) < 1e-5);
        assert!(p.body_offset.unwrap().distance(pose.body_offset.unwrap()) < 1e-5);
        assert!(p.hands[0].unwrap().position.distance(pose.hands[0].unwrap().position) < 1e-5);
        assert!(p.hands[1].unwrap().rotation.angle_between(pose.hands[1].unwrap().rotation) < 1e-5);
        for k in 0..5 {
            assert!((p.hands[0].unwrap().fingers[k] - pose.hands[0].unwrap().fingers[k]).abs() < 0.01);
            assert!((p.hands[1].unwrap().fingers[k] - pose.hands[1].unwrap().fingers[k]).abs() < 0.01);
        }

        // Wrong room classified as BadRoom.
        assert!(matches!(classify_packet(&bytes, hash_room("other")), DecodeResult::BadRoom));
        assert!(matches!(classify_packet(&encode_bad_room(), room), DecodeResult::BadRoom));
        assert!(decode_packet(&bytes, hash_room("other")).is_none());

        // Clear packet decodes with pose = None.
        let clear = encode_packet(room, id, region, 43, None);
        assert!(decode_packet(&clear, room).expect("clear").pose.is_none());

        // Bad magic rejected as Invalid.
        let mut bad_magic = bytes;
        bad_magic[0] = b'X';
        assert!(matches!(classify_packet(&bad_magic, room), DecodeResult::Invalid));

        // Out-of-range hand position rejected.
        let mut bad_pos = bytes;
        write_vec3(&mut bad_pos[58..70], Vec3::new(50.0, 0.0, 0.0));
        assert!(matches!(classify_packet(&bad_pos, room), DecodeResult::Invalid));

        // Out-of-range body offset rejected.
        let mut bad_body = bytes;
        write_vec3(&mut bad_body[124..136], Vec3::new(50.0, 0.0, 0.0));
        assert!(matches!(classify_packet(&bad_body, room), DecodeResult::Invalid));
    }

    #[test]
    fn vr_sync_resolve_join_addr_defaults_to_25565() {
        assert_eq!(
            resolve_join_addr("127.0.0.1", 25565).unwrap(),
            "127.0.0.1:25565".parse::<SocketAddr>().unwrap()
        );
        assert_eq!(
            resolve_join_addr("192.168.1.50:25599", 25565).unwrap(),
            "192.168.1.50:25599".parse::<SocketAddr>().unwrap()
        );
        assert_eq!(
            resolve_join_addr("udp://127.0.0.1", 25565).unwrap(),
            "127.0.0.1:25565".parse::<SocketAddr>().unwrap()
        );
        assert_eq!(
            resolve_join_addr("tcp://127.0.0.1:25566/", 25565).unwrap(),
            "127.0.0.1:25566".parse::<SocketAddr>().unwrap()
        );
        assert!(resolve_join_addr("   ", 25565).is_err());
    }

    #[test]
    fn vr_sync_host_relays_between_two_peers_and_clears() {
        let port = pick_free_port();
        let host_id = Uuid::new_v4();
        let peer_a_id = Uuid::new_v4();
        let peer_b_id = Uuid::new_v4();
        let region = 999u64;

        let host_cfg = SyncConfig {
            mode: VrSyncMode::Host,
            port,
            host: String::new(),
            room: "testroom".to_owned(),
        };
        let mut host = VrSync::default();
        host.worker = Some(spawn_worker(host_cfg, Some(SocketAddr::from(([127, 0, 0, 1], port))), Vec::new()));

        let join_settings = VrSettings {
            sync_mode: VrSyncMode::Join,
            sync_port: port,
            sync_host: "127.0.0.1".to_owned(),
            sync_room: "testroom".to_owned(),
            ..Default::default()
        };
        let mut peer_a = VrSync::default();
        let mut peer_b = VrSync::default();

        let host_pose = VrLocalTargets {
            head_rotation: Some(Quat::from_rotation_z(0.25).normalize()),
            hands: [None, None],
            body_offset: Some(Vec3::new(0.12, -0.05, -0.25)),
        };
        let a_pose = VrLocalTargets {
            head_rotation: Some(Quat::from_rotation_z(-0.35).normalize()),
            hands: [
                Some(VrHandLocal {
                    position: Vec3::new(0.25, 0.2, 0.4),
                    rotation: Quat::IDENTITY,
                    fingers: [0.0; 5],
                }),
                None,
            ],
            body_offset: Some(Vec3::new(-0.08, 0.11, -0.15)),
        };

        let mut host_got_a = false;
        let mut b_got_host = false;
        let mut b_got_a = false;
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline && !(host_got_a && b_got_host && b_got_a) {
            {
                let mut st = host.worker.as_ref().unwrap().shared.lock();
                st.local_avatar_id = host_id;
                st.region = region;
                st.own_pose = Some(host_pose);
                host_got_a |= st.inbound.get(&peer_a_id).is_some_and(|p| p.pose.is_some());
            }
            let _ = peer_a.tick(0.016, peer_a_id, Some(region), Some(a_pose), &join_settings);
            let b_remote = peer_b.tick(0.016, peer_b_id, Some(region), None, &join_settings);
            if let Some(p) = b_remote.get(&host_id) {
                assert!(p.body_offset.unwrap().distance(host_pose.body_offset.unwrap()) < 1e-5);
                b_got_host = true;
            }
            if let Some(p) = b_remote.get(&peer_a_id) {
                assert!(p.body_offset.unwrap().distance(a_pose.body_offset.unwrap()) < 1e-5);
                b_got_a = true;
            }
            std::thread::sleep(Duration::from_millis(15));
        }

        assert!(host_got_a, "host should receive peer A pose");
        assert!(b_got_host, "peer B should receive host pose");
        assert!(b_got_a, "peer B should receive peer A pose relayed through host");

        // Hold for > KEEPALIVE_INTERVAL (1.0s) and confirm peer B never loses the host pose.
        let keepalive_end = Instant::now() + Duration::from_millis(1250);
        while Instant::now() < keepalive_end {
            let _ = peer_a.tick(0.016, peer_a_id, Some(region), Some(a_pose), &join_settings);
            let b_remote = peer_b.tick(0.016, peer_b_id, Some(region), None, &join_settings);
            assert!(
                b_remote.contains_key(&host_id),
                "host keepalive tick must not wipe active host pose on client"
            );
            std::thread::sleep(Duration::from_millis(15));
        }

        // Clearing peer A's pose removes it from peer B.
        let clear_deadline = Instant::now() + Duration::from_secs(1);
        let mut cleared = false;
        while Instant::now() < clear_deadline {
            let _ = peer_a.tick(0.016, peer_a_id, Some(region), None, &join_settings);
            let b_remote = peer_b.tick(0.016, peer_b_id, Some(region), None, &join_settings);
            if !b_remote.contains_key(&peer_a_id) {
                cleared = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(15));
        }
        assert!(cleared, "clearing peer A should clear it on peer B");
    }

    #[test]
    fn vr_sync_connects_before_login_and_across_different_regions() {
        let port = pick_free_port();
        let host_cfg = SyncConfig {
            mode: VrSyncMode::Host,
            port,
            host: String::new(),
            room: "prelogin".to_owned(),
        };
        let mut host = VrSync::default();
        host.worker = Some(spawn_worker(host_cfg, Some(SocketAddr::from(([127, 0, 0, 1], port))), Vec::new()));
        let join_settings = VrSettings {
            sync_mode: VrSyncMode::Join,
            sync_port: port,
            sync_host: "127.0.0.1".to_owned(),
            sync_room: "prelogin".to_owned(),
            ..Default::default()
        };
        let mut client = VrSync::default();

        // Phase 1: Both on login screen (Uuid::nil(), no region).
        let client_addr = format!("127.0.0.1:{port}");
        let host_addr = format!(
            "{}:{port}",
            detect_lan_ip().map(|ip| ip.to_string()).unwrap_or_else(|| "0.0.0.0".to_owned())
        );
        let expected_client_udp = aurora_i18n::tr!(
            "vr-sync-status-connected",
            proto = "UDP",
            addr = client_addr.as_str(),
            count = 0usize
        );
        let expected_client_tcp = aurora_i18n::tr!(
            "vr-sync-status-connected",
            proto = "TCP",
            addr = client_addr.as_str(),
            count = 0usize
        );
        let expected_host_both = aurora_i18n::tr!(
            "vr-sync-status-hosting",
            proto = "UDP+TCP",
            addr = host_addr.as_str(),
            count = 1usize
        );
        let expected_host_udp = aurora_i18n::tr!("vr-sync-status-hosting", proto = "UDP", addr = host_addr.as_str(), count = 1usize);
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut connected_prelogin = false;
        while Instant::now() < deadline {
            let _ = client.tick(0.016, Uuid::nil(), None, None, &join_settings);
            let host_status = host.worker.as_ref().unwrap().shared.lock().status.clone();
            let client_ok = client.status() == expected_client_udp || client.status() == expected_client_tcp;
            let host_ok = host_status == expected_host_both || host_status == expected_host_udp;
            if client_ok && host_ok {
                connected_prelogin = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(15));
        }
        assert!(connected_prelogin, "host & client must connect before login");

        // Phase 2: Different regions keep connection alive without applying cross-region poses.
        let host_id = Uuid::new_v4();
        let client_id = Uuid::new_v4();
        let host_pose = VrLocalTargets {
            head_rotation: Some(Quat::IDENTITY),
            hands: [None, None],
            body_offset: None,
        };
        let expected_client_udp_1 = aurora_i18n::tr!(
            "vr-sync-status-connected",
            proto = "UDP",
            addr = client_addr.as_str(),
            count = 1usize
        );
        let expected_client_tcp_1 = aurora_i18n::tr!(
            "vr-sync-status-connected",
            proto = "TCP",
            addr = client_addr.as_str(),
            count = 1usize
        );
        let deadline = Instant::now() + Duration::from_millis(400);
        while Instant::now() < deadline {
            {
                let mut st = host.worker.as_ref().unwrap().shared.lock();
                st.local_avatar_id = host_id;
                st.region = 100;
                st.own_pose = Some(host_pose);
            }
            let remote = client.tick(0.016, client_id, Some(200), None, &join_settings);
            assert!(remote.is_empty(), "cross-region pose must not be applied");
            assert!(
                client.status() == expected_client_udp
                    || client.status() == expected_client_tcp
                    || client.status() == expected_client_udp_1
                    || client.status() == expected_client_tcp_1,
                "unexpected status: {}",
                client.status()
            );
            std::thread::sleep(Duration::from_millis(15));
        }
    }

    #[test]
    fn vr_sync_tcp_fallback_connects_and_relays_when_udp_blocked() {
        // Bind a TCP-only mock host on an ephemeral port (UDP has no listener, simulating blocked UDP).
        let tcp_listener = TcpListener::bind("127.0.0.1:0").expect("bind tcp mock host");
        let port = tcp_listener.local_addr().expect("local addr").port();
        let room_hash = hash_room("tcpfallback");
        let host_id = Uuid::new_v4();
        let region = 777u64;
        let stop_mock = Arc::new(AtomicBool::new(false));
        let stop_bg = Arc::clone(&stop_mock);
        let saw_scanner_disconnect = Arc::new(AtomicBool::new(false));
        let scanner_bg = Arc::clone(&saw_scanner_disconnect);

        let host_thread = std::thread::spawn(move || {
            let _ = tcp_listener.set_nonblocking(true);
            while !stop_bg.load(Ordering::Acquire) {
                if let Ok((mut stream, _)) = tcp_listener.accept() {
                    let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
                    let mut buf = [0u8; PACKET_LEN];
                    if stream.read_exact(&mut buf).is_ok() && matches!(classify_packet(&buf, room_hash), DecodeResult::Valid(_)) {
                        let host_pose = VrLocalTargets {
                            head_rotation: Some(Quat::from_rotation_z(0.2).normalize()),
                            hands: [None, None],
                            body_offset: None,
                        };
                        let ack = encode_packet(room_hash, host_id, region, 1, Some(host_pose));
                        let _ = stream.write_all(&ack);
                        std::thread::sleep(Duration::from_millis(200));
                    } else {
                        scanner_bg.store(true, Ordering::Release);
                    }
                }
                std::thread::sleep(Duration::from_millis(10));
            }
        });

        let join_settings = VrSettings {
            sync_mode: VrSyncMode::Join,
            sync_port: port,
            sync_host: "127.0.0.1".to_owned(),
            sync_room: "tcpfallback".to_owned(),
            ..Default::default()
        };
        let mut client = VrSync::default();
        let client_id = Uuid::new_v4();
        let mock_addr = format!("127.0.0.1:{port}");
        let expected_tcp_0 = aurora_i18n::tr!("vr-sync-status-connected", proto = "TCP", addr = mock_addr.as_str(), count = 0usize);
        let expected_tcp_1 = aurora_i18n::tr!("vr-sync-status-connected", proto = "TCP", addr = mock_addr.as_str(), count = 1usize);
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut connected_tcp = false;
        let mut got_host_pose = false;
        while Instant::now() < deadline {
            let remote = client.tick(0.016, client_id, Some(region), None, &join_settings);
            if client.status() == expected_tcp_0 || client.status() == expected_tcp_1 {
                connected_tcp = true;
            }
            if remote.contains_key(&host_id) {
                got_host_pose = true;
            }
            if connected_tcp && got_host_pose {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        stop_mock.store(true, Ordering::Release);
        let _ = host_thread.join();

        assert!(
            connected_tcp,
            "client should fall back to TCP when UDP is blocked, status={}",
            client.status()
        );
        assert!(got_host_pose, "client should receive host pose over TCP");

        // Also verify real host drops non-AVRS TCP scanner garbage immediately.
        let real_port = pick_free_port();
        let host_cfg = SyncConfig {
            mode: VrSyncMode::Host,
            port: real_port,
            host: String::new(),
            room: "scanroom".to_owned(),
        };
        let mut host = VrSync::default();
        host.worker = Some(spawn_worker(
            host_cfg,
            Some(SocketAddr::from(([127, 0, 0, 1], real_port))),
            Vec::new(),
        ));
        let real_addr = format!(
            "{}:{real_port}",
            detect_lan_ip().map(|ip| ip.to_string()).unwrap_or_else(|| "0.0.0.0".to_owned())
        );
        let expected_ready_0 = aurora_i18n::tr!(
            "vr-sync-status-hosting",
            proto = "UDP+TCP",
            addr = real_addr.as_str(),
            count = 0usize
        );
        let expected_ready_1 = aurora_i18n::tr!(
            "vr-sync-status-hosting",
            proto = "UDP+TCP",
            addr = real_addr.as_str(),
            count = 1usize
        );
        let ready_deadline = Instant::now() + Duration::from_secs(1);
        while Instant::now() < ready_deadline {
            if host.worker.as_ref().unwrap().shared.lock().status == expected_ready_0 {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        let mut scanner = TcpStream::connect(SocketAddr::from(([127, 0, 0, 1], real_port))).expect("connect scanner");
        let _ = scanner.set_read_timeout(Some(Duration::from_secs(2)));
        scanner.write_all(b"MC_PROBE_GARBAGE").expect("write garbage");
        let mut junk = [0u8; 8];
        let res = scanner.read(&mut junk);
        let closed = match res {
            Ok(0) => true,
            Err(ref e) => matches!(
                e.kind(),
                ErrorKind::ConnectionReset | ErrorKind::ConnectionAborted | ErrorKind::BrokenPipe
            ),
            _ => false,
        };
        assert!(closed, "real host must close non-AVRS TCP scanner, got {res:?}");
        assert_ne!(host.worker.as_ref().unwrap().shared.lock().status, expected_ready_1);
    }

    #[test]
    fn vr_sync_reports_room_code_mismatch() {
        let port = pick_free_port();
        let host_cfg = SyncConfig {
            mode: VrSyncMode::Host,
            port,
            host: String::new(),
            room: "alpha".to_owned(),
        };
        let mut host = VrSync::default();
        host.worker = Some(spawn_worker(host_cfg, Some(SocketAddr::from(([127, 0, 0, 1], port))), Vec::new()));
        let join_settings = VrSettings {
            sync_mode: VrSyncMode::Join,
            sync_port: port,
            sync_host: "127.0.0.1".to_owned(),
            sync_room: "beta".to_owned(),
            ..Default::default()
        };
        let mut client = VrSync::default();
        let client_addr = format!("127.0.0.1:{port}");
        let host_addr = format!(
            "{}:{port}",
            detect_lan_ip().map(|ip| ip.to_string()).unwrap_or_else(|| "0.0.0.0".to_owned())
        );
        let expected_client = aurora_i18n::tr!("vr-sync-status-wrong-room", addr = client_addr.as_str());
        let expected_host_both = aurora_i18n::tr!("vr-sync-status-hosting-mismatch", proto = "UDP+TCP", addr = host_addr.as_str());
        let expected_host_udp = aurora_i18n::tr!("vr-sync-status-hosting-mismatch", proto = "UDP", addr = host_addr.as_str());
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut client_saw = false;
        let mut host_saw = false;
        while Instant::now() < deadline && !(client_saw && host_saw) {
            let _ = client.tick(0.016, Uuid::nil(), None, None, &join_settings);
            let hs = host.worker.as_ref().unwrap().shared.lock().status.clone();
            client_saw |= client.status() == expected_client;
            host_saw |= hs == expected_host_both || hs == expected_host_udp;
            std::thread::sleep(Duration::from_millis(15));
        }
        assert!(client_saw, "client should report Wrong room code, got: {}", client.status());
        assert!(
            host_saw,
            "host should report room code mismatch, got: {}",
            host.worker.as_ref().unwrap().shared.lock().status
        );
    }

    #[test]
    fn vr_sync_tcp_fallback_handover_replaces_same_ip_udp_claim() {
        let port = pick_free_port();
        let room = "handover";
        let room_hash = hash_room(room);
        let host_id = Uuid::new_v4();
        let client_id = Uuid::new_v4();
        let region = 42u64;
        let host_cfg = SyncConfig {
            mode: VrSyncMode::Host,
            port,
            host: String::new(),
            room: room.to_owned(),
        };
        let mut host = VrSync::default();
        host.worker = Some(spawn_worker(host_cfg, Some(SocketAddr::from(([127, 0, 0, 1], port))), Vec::new()));
        {
            let mut st = host.worker.as_ref().unwrap().shared.lock();
            st.local_avatar_id = host_id;
            st.region = region;
        }
        let host_addr = SocketAddr::from(([127, 0, 0, 1], port));
        let host_label = format!(
            "{}:{port}",
            detect_lan_ip().map(|ip| ip.to_string()).unwrap_or_else(|| "0.0.0.0".to_owned())
        );
        let expected_ready_0 = aurora_i18n::tr!(
            "vr-sync-status-hosting",
            proto = "UDP+TCP",
            addr = host_label.as_str(),
            count = 0usize
        );
        let ready_deadline = Instant::now() + Duration::from_secs(2);
        while Instant::now() < ready_deadline {
            if host.worker.as_ref().unwrap().shared.lock().status == expected_ready_0 {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }

        // 1. Send a UDP packet from the client so the host registers a live UDP
        // claim for `client_id` (simulating asymmetric UDP where replies are lost).
        let udp = UdpSocket::bind("127.0.0.1:0").expect("bind client udp");
        let pose = VrLocalTargets {
            head_rotation: Some(Quat::IDENTITY),
            hands: [None, None],
            body_offset: None,
        };
        let udp_pkt = encode_packet(room_hash, client_id, region, 1, Some(pose));
        udp.send_to(&udp_pkt, host_addr).expect("send udp hello");
        let claimed_deadline = Instant::now() + Duration::from_secs(2);
        while Instant::now() < claimed_deadline {
            if host.worker.as_ref().unwrap().shared.lock().inbound.contains_key(&client_id) {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(
            host.worker.as_ref().unwrap().shared.lock().inbound.contains_key(&client_id),
            "host should record initial UDP claim"
        );

        // 2. Immediately open a TCP fallback connection from the same IP with the
        // same avatar ID without waiting for PEER_TIMEOUT.
        let mut tcp = TcpStream::connect(host_addr).expect("connect tcp fallback");
        tcp.set_read_timeout(Some(Duration::from_secs(2))).expect("set tcp timeout");
        let tcp_pkt = encode_packet(room_hash, client_id, region, 2, Some(pose));
        tcp.write_all(&tcp_pkt).expect("send tcp hello");
        let mut ack = [0u8; PACKET_LEN];
        tcp.read_exact(&mut ack)
            .expect("host must accept same-IP TCP fallback handover and reply with ACK");
        match classify_packet(&ack, room_hash) {
            DecodeResult::Valid(pkt) => assert_eq!(pkt.avatar_id, host_id),
            other => panic!("expected valid host ACK over TCP, got {other:?}"),
        }

        // 3. Send a follow-up TCP frame so the host completes a post-handover status
        // tick, then verify the peer count is 1 (proving the UDP claim was retired).
        let tcp_pkt2 = encode_packet(room_hash, client_id, region, 3, Some(pose));
        tcp.write_all(&tcp_pkt2).expect("send follow-up tcp pose");
        let seq_deadline = Instant::now() + Duration::from_secs(2);
        while Instant::now() < seq_deadline {
            if host
                .worker
                .as_ref()
                .unwrap()
                .shared
                .lock()
                .inbound
                .get(&client_id)
                .is_some_and(|p| p.seq == 3)
            {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        // Allow the status update at the end of that loop iteration to publish.
        std::thread::sleep(Duration::from_millis(25));
        let expected_ready_1 = aurora_i18n::tr!(
            "vr-sync-status-hosting",
            proto = "UDP+TCP",
            addr = host_label.as_str(),
            count = 1usize
        );
        assert_eq!(
            host.worker.as_ref().unwrap().shared.lock().status,
            expected_ready_1,
            "TCP handover must retire the superseded UDP claim so peer count stays 1"
        );
    }
}

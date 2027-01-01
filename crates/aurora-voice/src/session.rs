// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/llvoicewebrtc.cpp, llwebrtc/llwebrtc.cpp
//     Copyright (C) 2023, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! WebRTC connection to the Second Life voice server.
//!
//! The connection life cycle follows `LLVoiceWebRTCConnection::
//! connectionStateMachine` in Firestorm's `indra/newview/llvoicewebrtc.cpp`
//! (offer -> `ProvisionVoiceAccountRequest` -> answer -> ICE -> data channel
//! join -> position updates; logout + retry with a growing randomized delay
//! on failure), and the peer connection setup follows
//! `LLWebRTCPeerConnectionImpl::initializeConnection` in
//! `indra/llwebrtc/llwebrtc.cpp`. The microphone is encoded and sent by
//! [`crate::transmit`].
//! Copyright (C) Linden Research, Inc. and The Phoenix Firestorm Project.
//! Originally LGPL 2.1, distributed here under GPL-3.0-or-later (NOTICE.md).

use std::net::{IpAddr, Ipv4Addr, UdpSocket};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant, SystemTime};

use aurora_audio::VoiceSink;
use aurora_llsd::Llsd;
use parking_lot::Mutex;
use rtc::ice::mdns::MulticastDnsMode;
use rtc::media::Sample;
use rtc::media_stream::MediaStreamTrack;
use rtc::peer_connection::configuration::media_engine::MIME_TYPE_OPUS;
use rtc::rtp_transceiver::rtp_sender::{
    RTCRtpCodec, RTCRtpCodecParameters, RTCRtpCodingParameters, RTCRtpEncodingParameters, RtpCodecKind,
};
use tokio::sync::{Notify, mpsc, watch};
use webrtc::data_channel::{DataChannel, DataChannelEvent, RTCDataChannelInit};
use webrtc::media_stream::track_local::TrackLocal;
use webrtc::media_stream::track_local::static_sample::TrackLocalStaticSample;
use webrtc::media_stream::track_remote::{TrackRemote, TrackRemoteEvent};
use webrtc::peer_connection::{
    MediaEngine, PeerConnection, PeerConnectionBuilder, PeerConnectionEventHandler, RTCConfigurationBuilder, RTCIceCandidate,
    RTCIceConnectionState, RTCIceGatheringState, RTCIceServer, RTCPeerConnectionIceEvent, RTCPeerConnectionState, RTCSessionDescription,
    Registry, SettingEngineBuilder, StatsSelector, register_default_interceptors,
};

use crate::ice_report::{self, End, IceView};
use crate::link_stats::{self, ArrivalLag, LinkStats, RtcpView, STATS_PERIOD};
use crate::protocol::{self, AUDIO_TRACK_ID, DATA_CHANNEL_LABEL, LocalCandidate, STREAM_ID};
use crate::receive_gain::{GainRamp, ReceiveGain};
use crate::state::{LocalPrefs, ParticipantTable, SpatialState};
use crate::transmit::{FRAME_DURATION, OPUS_SILENCE, Payload, Transmitter, TxControl};
use crate::{VoiceConnectParams, VoiceHttp, VoiceStatus};

/// `UPDATE_THROTTLE_SECONDS`: state machine / position update period.
const UPDATE_PERIOD: Duration = Duration::from_millis(100);
/// `MAX_RETRY_WAIT_SECONDS`.
const MAX_RETRY_WAIT: Duration = Duration::from_secs(10);
/// `DISCONNECT_RENEGOTIATE_DELAY` (llwebrtc.cpp).
const DISCONNECT_RENEGOTIATE_DELAY: Duration = Duration::from_secs(10);
/// How long to wait for ICE gathering before sending the offer that holds the
/// candidates anyway ([`OfferOrder::CandidatesFirst`]).
const GATHER_TIMEOUT: Duration = Duration::from_secs(5);
/// How long the peer connection may take to come up after the answer.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(30);
/// Delay between two connectivity checks of one candidate pair (the
/// webrtc-rs default).
const ICE_CHECK_INTERVAL: Duration = Duration::from_millis(200);
/// Connectivity checks sent on one candidate pair before giving it up: enough
/// to cover [`CONNECT_TIMEOUT`], as libwebrtc keeps pinging. The webrtc-rs
/// default (7 checks, 1.4 s) gave up before some voice hosts answered, and a
/// failed pair is never checked again (issue #3364).
const ICE_MAX_CHECKS: u16 = 150;
const _: () = assert!(ICE_CHECK_INTERVAL.as_millis() * ICE_MAX_CHECKS as u128 >= CONNECT_TIMEOUT.as_millis());
const HTTP_TIMEOUT: Duration = Duration::from_secs(30);
/// Largest provisioning answer read: an SDP and a few keys take a few KB.
const MAX_REPLY_BYTES: usize = 1 << 20;
const LOGOUT_TIMEOUT: Duration = Duration::from_secs(5);
/// UDP port range used by llwebrtc (`set_min_port(60000)` / `set_max_port(60100)`).
const UDP_PORT_MIN: u16 = 60_000;
const UDP_PORT_MAX: u16 = 60_100;
/// How often the sender looks for microphone frames.
const TX_POLL: Duration = Duration::from_millis(10);

/// State shared between the API handle and the session thread.
pub(crate) struct Shared {
    pub status: Mutex<VoiceStatus>,
    pub participants: Mutex<ParticipantTable>,
    pub spatial: Mutex<SpatialState>,
    pub prefs: Mutex<LocalPrefs>,
    pub tx: TxControl,
    /// The viewer's own gain on the received voice (private calls).
    pub rx_gain: ReceiveGain,
    /// The viewer is quitting: the channel is left without its logout
    /// ([`crate::VoiceSession::close_for_exit`]).
    pub exiting: AtomicBool,
    /// The connection is to the agent's own region
    /// ([`crate::VoiceSession::set_primary`]).
    pub primary: AtomicBool,
    stable: AtomicBool,
}

impl Shared {
    pub(crate) fn new() -> Self {
        Self {
            status: Mutex::new(VoiceStatus::Connecting),
            participants: Mutex::new(ParticipantTable::default()),
            spatial: Mutex::new(SpatialState::default()),
            prefs: Mutex::new(LocalPrefs::default()),
            tx: TxControl::new(),
            rx_gain: ReceiveGain::default(),
            exiting: AtomicBool::new(false),
            primary: AtomicBool::new(true),
            stable: AtomicBool::new(false),
        }
    }

    fn set_status(&self, s: VoiceStatus) {
        *self.status.lock() = s;
    }
}

/// Commands from the API handle.
pub(crate) enum Cmd {
    /// Send a raw data-channel message (mute / gain).
    Data(String),
    Shutdown,
}

/// Events from webrtc callbacks.
enum Event {
    State(RTCPeerConnectionState),
    DataOpen(Arc<dyn DataChannel>),
    DataText(String),
    DataClosed(Arc<dyn DataChannel>),
    /// The region did not take our candidates ([`OfferOrder::OfferFirst`]).
    CandidatesRefused,
}

#[derive(Debug, PartialEq, Eq)]
enum Outcome {
    Shutdown,
    Retry,
    /// The region answered the offer, but no connection to its voice server
    /// came up.
    Unreachable,
    /// The region did not take our candidates, sent after its answer.
    Refused,
}

/// When the voice server learns our network addresses (ICE candidates).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum OfferOrder {
    /// The offer at once and the candidates after its answer, as the Second
    /// Life viewer and Firestorm do (LLWebRTCPeerConnectionImpl::OnSuccess
    /// and OnIceCandidate, llwebrtc.cpp). Some voice servers answer none of
    /// our checks otherwise (issue #3364).
    OfferFirst,
    /// The offer once the candidates are gathered, holding them: the only
    /// order before #3364, kept for a region without a signaling capability
    /// and as the other try of a connection that does not come up.
    /// Neither reference viewer has it.
    CandidatesFirst,
}

impl OfferOrder {
    fn other(self) -> Self {
        match self {
            Self::OfferFirst => Self::CandidatesFirst,
            Self::CandidatesFirst => Self::OfferFirst,
        }
    }

    /// The order an attempt can really use: without a signaling capability
    /// the offer is the only way to give our candidates.
    fn usable(self, signaling_cap_url: Option<&str>) -> Self {
        match signaling_cap_url {
            Some(url) if !url.is_empty() => self,
            _ => Self::CandidatesFirst,
        }
    }

    /// The order of the next attempt: the other one when the voice server
    /// could not be reached, or when the region refused our candidates twice
    /// in a row (`refused_before`: one failed request is no reason to leave
    /// an order that works). Not when our own link was `down` meanwhile.
    fn after(self, outcome: &Outcome, refused_before: bool, down: bool) -> Self {
        let switch = match outcome {
            Outcome::Unreachable => true,
            Outcome::Refused => refused_before,
            Outcome::Retry | Outcome::Shutdown => false,
        };
        if switch && !down { self.other() } else { self }
    }

    /// For the log.
    fn name(self) -> &'static str {
        match self {
            Self::OfferFirst => "our addresses after the answer",
            Self::CandidatesFirst => "our addresses in the offer",
        }
    }
}

/// Sub-second clock noise, the only randomness the retry jitter needs.
fn clock_nanos() -> u32 {
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map(|d| d.subsec_nanos())
        .unwrap_or(0)
}

/// A value in 0.5..1.5, like `(F32)rand() / RAND_MAX + 0.5f`.
fn jitter_secs() -> f32 {
    0.5 + (clock_nanos() % 1_000_000) as f32 / 1_000_000.0
}

pub(crate) async fn run(
    http: VoiceHttp,
    params: VoiceConnectParams,
    sink: VoiceSink,
    shared: Arc<Shared>,
    mut cmd_rx: mpsc::UnboundedReceiver<Cmd>,
) {
    if !protocol::is_webrtc_voice_server(&params.voice_server_type) {
        shared.set_status(VoiceStatus::Unsupported("Vivox regions not supported".to_string()));
        // Stay alive until dropped so the status remains observable.
        while let Some(cmd) = cmd_rx.recv().await {
            if matches!(cmd, Cmd::Shutdown) {
                break;
            }
        }
        return;
    }

    let sink = Arc::new(Mutex::new(sink));
    let mut link = http.link.clone();
    let mut delay = Duration::ZERO;
    let mut order = OfferOrder::OfferFirst;
    let mut refused = false;
    loop {
        tokio::select! {
            biased;
            _ = wait_shutdown(&mut cmd_rx) => break,
            ready = wait_for_link(&mut link, delay, &shared.primary) => if !ready {break;},
        }
        if !delay.is_zero() {
            crate::transport::retry();
        }
        let used = order.usable(params.signaling_cap_url.as_deref());
        let outcome = connect_once(&http, &params, &sink, &shared, &mut cmd_rx, used).await;
        if outcome == Outcome::Shutdown {
            break;
        }
        let down = was_down(link.as_ref());
        order = used.after(&outcome, refused, down);
        refused = outcome == Outcome::Refused && !down;
        let next = order.usable(params.signaling_cap_url.as_deref());
        if next != used {
            log::warn!("voice: no connection with {}, next try with {}", used.name(), next.name());
        }
        shared.participants.lock().clear();
        if shared.stable.swap(false, Ordering::Relaxed) {
            delay = Duration::ZERO;
        }
        delay = (delay + Duration::from_secs_f32(jitter_secs())).min(MAX_RETRY_WAIT);
    }
    shared.set_status(VoiceStatus::Disconnected);
}

/// Whether our own link is down, or was since [`wait_for_link`] last let an
/// attempt start: an outage can end before the attempt it broke.
fn was_down(link: Option<&watch::Receiver<bool>>) -> bool {
    link.is_some_and(|link| *link.borrow() || link.has_changed().unwrap_or(false))
}

// A change wakes an existing backoff. Stagger neighbour connections behind
// the primary after a recovery, without adding latency on a normal join.
async fn wait_for_link(link: &mut Option<watch::Receiver<bool>>, mut delay: Duration, primary: &AtomicBool) -> bool {
    let Some(link) = link else {
        if !delay.is_zero() {
            tokio::time::sleep(delay).await;
        }
        return true;
    };
    loop {
        let offline = *link.borrow_and_update();
        if offline {
            if link.changed().await.is_err() {
                return false;
            }
        } else {
            if delay.is_zero() {
                return true;
            }
            tokio::select! {
                _=tokio::time::sleep(delay)=>return true,
                changed=link.changed()=>if changed.is_err(){return false;},
            }
        }
        use std::hash::{BuildHasher, Hasher};
        let roll = std::collections::hash_map::RandomState::new().build_hasher().finish();
        delay = Duration::from_millis(if primary.load(Ordering::Relaxed) {
            roll % 250
        } else {
            250 + roll % 750
        });
    }
}

fn opus_capability() -> RTCRtpCodec {
    RTCRtpCodec {
        mime_type: MIME_TYPE_OPUS.to_owned(),
        clock_rate: 48_000,
        channels: 2,
        sdp_fmtp_line: "minptime=10;useinbandfec=1".to_owned(),
        rtcp_feedback: vec![],
    }
}

/// SSRC of a local track. webrtc 0.21 no longer draws it when the track is
/// bound: the application names it in the track's encoding.
fn random_ssrc() -> u32 {
    (uuid::Uuid::new_v4().as_u128() & u128::from(u32::MAX)) as u32
}

/// A free port of llwebrtc's range, probed from a random start like the
/// ephemeral port-range allocator of webrtc 0.17 (`EphemeralUDP`), which
/// 0.21 no longer has. Probed on `ip`, the address the sockets will take.
fn free_udp_port(mut available: impl FnMut(u16) -> bool) -> Option<u16> {
    let span = UDP_PORT_MAX - UDP_PORT_MIN + 1;
    let start = (clock_nanos() % u32::from(span)) as u16;
    (0..span).map(|i| UDP_PORT_MIN + (start + i) % span).find(|&port| available(port))
}

/// Whether an interface has an IPv6 address a peer can reach. Without one a
/// `[::]` bind is kept unexpanded by webrtc and would advertise `::`.
fn has_routable_ipv6() -> bool {
    rtc::shared::ifaces::ifaces().is_ok_and(|list| {
        list.iter().filter_map(|i| i.addr).any(|a| match a.ip() {
            IpAddr::V6(ip) => !ip.is_loopback() && !ip.is_unspecified() && !ip.is_unicast_link_local(),
            IpAddr::V4(_) => false,
        })
    })
}

/// Local UDP sockets for ICE: every interface, IPv4 and IPv6 (webrtc 0.17's
/// default network types), on one port of the llwebrtc range. webrtc 0.21
/// expands each wildcard into one socket per routable interface address.
fn udp_bind_addrs() -> Vec<String> {
    // The loopback tests probe on 127.0.0.1 too: a probe on every interface
    // has Windows Firewall ask about the test executable, each build anew
    #[cfg(test)]
    let loopback = tests::LOOPBACK_ONLY.load(Ordering::Relaxed);
    #[cfg(not(test))]
    let loopback = false;
    let probe = if loopback { Ipv4Addr::LOCALHOST } else { Ipv4Addr::UNSPECIFIED };
    // proxy-guard: a local bind probe, nothing sent; the viewer checks voice_allowed.
    let port = free_udp_port(|port| UdpSocket::bind((probe, port)).is_ok()).unwrap_or_else(|| {
        crate::transport::dynamic_port();
        log::warn!("voice: cannot restrict UDP ports: no free port in {UDP_PORT_MIN}..={UDP_PORT_MAX}");
        0
    });
    if loopback {
        return vec![format!("127.0.0.1:{port}")];
    }
    let mut addrs = vec![format!("0.0.0.0:{port}")];
    if has_routable_ipv6() {
        addrs.push(format!("[::]:{port}"));
    }
    addrs
}

async fn new_peer_connection(params: &VoiceConnectParams, handler: Arc<Handler>) -> Result<Arc<dyn PeerConnection>, String> {
    let urls = match &params.stun_servers {
        Some(list) => list.clone(),
        None => protocol::stun_servers_for_grid(&params.grid),
    };
    let ice_servers = if urls.is_empty() {
        vec![]
    } else {
        vec![RTCIceServer {
            urls,
            ..Default::default()
        }]
    };
    // Hold only during local setup. Avoid two voice threads probing the
    // same port before the wildcard expansion has actually bound it.
    static BIND: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    let _guard = BIND.lock().await;
    let udp_addrs = udp_bind_addrs();
    match build_peer_connection(&ice_servers, &udp_addrs, MulticastDnsMode::QueryOnly, handler.clone()).await {
        Ok(pc) => Ok(pc),
        Err(e) if e.contains("no udp_sockets or tcp_listeners") => {
            // Another process may still win the race.
            build_peer_connection(&ice_servers, &udp_bind_addrs(), MulticastDnsMode::QueryOnly, handler).await
        }
        // mDNS (resolving `.local` candidates) is opportunistic, as it was in
        // webrtc 0.17; 0.21 fails the whole build when its multicast socket
        // cannot be opened.
        Err(_) => {
            log::warn!("voice: WebRTC setup with mDNS failed, retrying without mDNS");
            build_peer_connection(&ice_servers, &udp_addrs, MulticastDnsMode::Disabled, handler).await
        }
    }
}

async fn build_peer_connection(
    ice_servers: &[RTCIceServer],
    udp_addrs: &[String],
    mdns: MulticastDnsMode,
    handler: Arc<Handler>,
) -> Result<Arc<dyn PeerConnection>, String> {
    let mut media = MediaEngine::default();
    media
        .register_codec(
            RTCRtpCodecParameters {
                rtp_codec: opus_capability(),
                payload_type: 111,
            },
            RtpCodecKind::Audio,
        )
        .map_err(|e| e.to_string())?;
    let registry = register_default_interceptors(Registry::new(), &mut media).map_err(|e| e.to_string())?;
    let settings = SettingEngineBuilder::new()
        .with_multicast_dns_mode(mdns)
        .with_ice_connection_attempts(Some(ICE_CHECK_INTERVAL), Some(ICE_MAX_CHECKS));
    #[cfg(test)]
    let settings = if tests::LOOPBACK_ONLY.load(Ordering::Relaxed) {
        tests::restrict_to_loopback(settings)
    } else {
        settings
    };
    let pc = PeerConnectionBuilder::new()
        .with_configuration(RTCConfigurationBuilder::new().with_ice_servers(ice_servers.to_vec()).build())
        .with_media_engine(media)
        .with_interceptor_registry(registry)
        .with_setting_engine(settings.build())
        .with_runtime(Arc::new(crate::transport::VoiceRuntime(handler.link.clone())))
        .with_handler(handler)
        .with_udp_addrs(udp_addrs.to_vec())
        .build()
        .await
        .map_err(|e| e.to_string())?;
    Ok(Arc::new(pc))
}

/// Peer connection callbacks. webrtc 0.21 awaits them inline on its driver,
/// so each one only records or forwards.
struct Handler {
    tasks: Mutex<tokio::task::JoinSet<()>>,
    link: Option<watch::Receiver<bool>>,
    events: mpsc::UnboundedSender<Event>,
    candidates: Mutex<Vec<LocalCandidate>>,
    gathered: Notify,
    /// Only feed the local track on a working DTLS/SRTP path.
    connected: Arc<AtomicBool>,
    /// The connection came up, even if it is lost since.
    reached: AtomicBool,
    order: OfferOrder,
    sink: Arc<Mutex<VoiceSink>>,
    shared: Arc<Shared>,
    stats: Arc<LinkStats>,
    stop: watch::Receiver<bool>,
}

impl Handler {
    fn spawn(&self, task: impl Future<Output = ()> + Send + 'static) {
        let active = crate::transport::Active::task();
        let mut tasks = self.tasks.lock();
        while tasks.try_join_next().is_some() {}
        tasks.spawn(async move {
            let _active = active;
            task.await;
        });
    }
}

#[async_trait::async_trait]
impl PeerConnectionEventHandler for Handler {
    async fn on_ice_candidate(&self, event: RTCPeerConnectionIceEvent) {
        self.candidates.lock().push(to_local_candidate(&event.candidate));
    }

    async fn on_ice_connection_state_change(&self, state: RTCIceConnectionState) {
        log::info!("voice: ICE {state}");
    }

    async fn on_ice_gathering_state_change(&self, state: RTCIceGatheringState) {
        if state == RTCIceGatheringState::Complete {
            self.gathered.notify_one();
        }
    }

    async fn on_connection_state_change(&self, state: RTCPeerConnectionState) {
        let connected = state == RTCPeerConnectionState::Connected;
        self.connected.store(connected, Ordering::Relaxed);
        if connected && !self.reached.swap(true, Ordering::Relaxed) {
            log::info!("voice: connected with {}", self.order.name());
        }
        let _ = self.events.send(Event::State(state));
    }

    async fn on_data_channel(&self, dc: Arc<dyn DataChannel>) {
        // The server may also open its own channel (`OnDataChannel`).
        self.spawn(watch_data_channel(dc, self.events.clone(), self.stop.clone()));
    }

    async fn on_track(&self, track: Arc<dyn TrackRemote>) {
        self.spawn(receive_audio(
            track,
            self.sink.clone(),
            self.shared.clone(),
            self.stats.clone(),
            self.stop.clone(),
        ));
    }
}

fn to_local_candidate(c: &RTCIceCandidate) -> LocalCandidate {
    LocalCandidate {
        foundation: c.foundation.clone(),
        component: c.component,
        protocol: c.protocol.to_string(),
        priority: c.priority,
        address: c.address.clone(),
        port: c.port,
        typ: c.typ.to_string(),
        related_address: c.related_address.clone(),
        related_port: c.related_port,
        tcp_type: c.tcp_type.to_ice().to_string(),
        // Audio is the first m-line (bundled), as with llwebrtc.
        sdp_mid: "0".to_string(),
        mline_index: 0,
    }
}

/// Posts `body` and reads the LLSD answer, on the runtime `http` names: a
/// shared client's connections must not belong to this session's runtime
/// ([`VoiceHttp`]). Dropped, it gives the request up, there as here.
async fn post_llsd(http: &VoiceHttp, url: &str, body: &Llsd, timeout: Duration) -> Result<Llsd, PostError> {
    let Some(runtime) = &http.runtime else {
        return post_llsd_here(&http.client, url, body, timeout).await;
    };
    struct AbortOnDrop(tokio::task::JoinHandle<Result<Llsd, PostError>>);
    impl Drop for AbortOnDrop {
        fn drop(&mut self) {
            self.0.abort();
        }
    }
    let (client, url, body) = (http.client.clone(), url.to_owned(), body.clone());
    let mut task = AbortOnDrop(runtime.spawn(async move { post_llsd_here(&client, &url, &body, timeout).await }));
    match (&mut task.0).await {
        Ok(reply) => reply,
        // the runtime of the requests ended: the viewer is quitting
        Err(_) => Err(PostError::Transport("request not completed".into())),
    }
}

async fn post_llsd_here(http: &reqwest::Client, url: &str, body: &Llsd, timeout: Duration) -> Result<Llsd, PostError> {
    let mut resp = http
        .post(url)
        .header("Content-Type", "application/llsd+xml")
        .header("Accept", "application/llsd+xml")
        .timeout(timeout)
        .body(aurora_llsd::to_xml_string(body))
        .send()
        .await
        .map_err(|e| PostError::Transport(e.without_url().to_string()))?;
    let status = resp.status().as_u16();
    if !(200..300).contains(&status) {
        return Err(PostError::Status(status));
    }
    let too_large = || PostError::Reply("reply too large".into());
    if resp.content_length().is_some_and(|n| n > MAX_REPLY_BYTES as u64) {
        return Err(too_large());
    }
    // read piece by piece so that the size is bounded before it is kept
    let mut bytes = Vec::new();
    while let Some(chunk) = resp.chunk().await.map_err(|e| PostError::Reply(e.without_url().to_string()))? {
        if bytes.len() + chunk.len() > MAX_REPLY_BYTES {
            return Err(too_large());
        }
        bytes.extend_from_slice(&chunk);
    }
    if bytes.iter().all(|b| b.is_ascii_whitespace()) {
        return Ok(Llsd::Undef);
    }
    aurora_llsd::from_xml(&bytes).map_err(|_| PostError::Reply("bad LLSD".into()))
}

#[derive(Debug)]
enum PostError {
    Status(u16),
    Transport(String),
    /// Accepted, with an answer that could not be read.
    Reply(String),
}

fn status_for_provision_error(e: &PostError) -> VoiceStatus {
    match e {
        // HTTP_CONFLICT -> ERROR_CHANNEL_FULL, HTTP_UNAUTHORIZED -> ERROR_CHANNEL_LOCKED.
        PostError::Status(409) => VoiceStatus::ChannelFull,
        PostError::Status(401) => VoiceStatus::ChannelLocked,
        PostError::Status(s) => VoiceStatus::Error(format!("voice provisioning failed: HTTP {s}")),
        PostError::Transport(t) | PostError::Reply(t) => VoiceStatus::Error(format!("voice provisioning failed: {t}")),
    }
}

/// 120 ms at 48 kHz: the longest Opus packet, per channel.
const MAX_OPUS_FRAME: usize = 5760;
/// Samples per channel concealed for one lost packet (the server sends 20 ms).
const PLC_FRAME: usize = 960;

/// Polls `fut` once without waiting: `Some` when it is ready now.
fn ready_now<F: std::future::Future>(fut: F) -> Option<F::Output> {
    let mut fut = std::pin::pin!(fut);
    let mut cx = std::task::Context::from_waker(std::task::Waker::noop());
    match fut.as_mut().poll(&mut cx) {
        std::task::Poll::Ready(v) => Some(v),
        std::task::Poll::Pending => None,
    }
}

/// Opus decoder state of the incoming track.
struct Playout {
    decoder: rusty_opus::OpusDecoder,
    pcm: Vec<f32>,
    last_seq: Option<u16>,
    lag: ArrivalLag,
    ramp: GainRamp,
}

impl Playout {
    /// `gain` is [`Shared::rx_gain`], read once per packet.
    fn packet(&mut self, packet: &rtc::rtp::Packet, gain: f32, sink: &Mutex<VoiceSink>, stats: &LinkStats) {
        let seq = packet.header.sequence_number;
        if let Some(prev) = self.last_seq {
            let gap = seq.wrapping_sub(prev).wrapping_sub(1);
            if gap > 0x8000 {
                // Late / duplicate packet: drop it.
                return;
            }
            // Conceal short losses (packet loss concealment).
            let concealed = gap.min(5);
            for _ in 0..concealed {
                if let Ok(n) = self.decoder.decode(&[], PLC_FRAME, &mut self.pcm) {
                    self.play(n, gain, sink);
                }
            }
            if gap > 0 {
                stats.rx_missing(u32::from(gap));
            }
            // more than is concealed: when the server stopped sending, for
            // the log of a test (the statistics only count per period)
            if gap > concealed {
                log::debug!("voice: {gap} packets missing in a row ({} ms)", u32::from(gap) * 20);
            }
        }
        self.last_seq = Some(seq);
        stats.rx_packet(self.lag.packet(Instant::now(), packet.header.timestamp));
        if packet.payload.is_empty() {
            return;
        }
        match self.decoder.decode(&packet.payload, MAX_OPUS_FRAME, &mut self.pcm) {
            Ok(n) => self.play(n, gain, sink),
            Err(e) => log::debug!("voice: undecodable Opus packet: {e:?}"),
        }
    }

    /// Plays the `n` stereo frames just decoded, at the gain.
    fn play(&mut self, n: usize, gain: f32, sink: &Mutex<VoiceSink>) {
        let len = (n * 2).min(self.pcm.len());
        self.ramp.apply(gain, &mut self.pcm[..len], 2);
        sink.lock().push(&self.pcm[..len], 2);
    }
}

/// Decodes the incoming Opus track into the Voice channel. Each wake takes
/// every event already queued; how many there were is the depth of
/// webrtc's track queue at that moment ([`LinkStats::rx_wake`]).
async fn receive_audio(
    track: Arc<dyn TrackRemote>,
    sink: Arc<Mutex<VoiceSink>>,
    shared: Arc<Shared>,
    stats: Arc<LinkStats>,
    mut stop: watch::Receiver<bool>,
) {
    let decoder = match rusty_opus::OpusDecoder::new(48_000, 2) {
        Ok(d) => d,
        Err(e) => {
            log::error!("voice: cannot create Opus decoder: {e:?}");
            return;
        }
    };
    let mut playout = Playout {
        decoder,
        pcm: vec![0.0f32; MAX_OPUS_FRAME * 2],
        last_seq: None,
        lag: ArrivalLag::default(),
        ramp: GainRamp::default(),
    };
    'run: loop {
        // webrtc 0.21 keeps a closed connection's track queues open, so the
        // session's stop signal also ends the loop.
        let mut event = tokio::select! {
            event = track.poll() => event,
            _ = stop.changed() => break,
        };
        let mut queued = 0u32;
        loop {
            match &event {
                Some(TrackRemoteEvent::OnRtpPacket(packet)) => playout.packet(packet, shared.rx_gain.get(), &sink, &stats),
                None | Some(TrackRemoteEvent::OnEnded) => break 'run,
                Some(_) => {}
            }
            queued += 1;
            match ready_now(track.poll()) {
                Some(next) => event = next,
                None => break,
            }
        }
        stats.rx_wake(queued, sink.lock().queued_frames());
    }
    log::debug!("voice: remote audio track ended");
}

/// Sends the microphone on the local track: Opus while transmitting, the
/// muted-track silence frame otherwise (and while no microphone delivers),
/// so the media path stays established in both directions. Frames produced
/// before the connection first comes up are dropped, as webrtc 0.17 did for
/// a track not yet bound to its DTLS transport (0.21 would log each one as
/// a send error).
async fn send_audio(
    track: Arc<TrackLocalStaticSample>,
    ssrc: u32,
    payload_type: u8,
    connected: Arc<AtomicBool>,
    shared: Arc<Shared>,
    stats: Arc<LinkStats>,
    mut stop: watch::Receiver<bool>,
) {
    let mut tx = Transmitter::new();
    let mut payloads: Vec<Payload> = Vec::with_capacity(4);
    let mut tick = tokio::time::interval(TX_POLL);
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    'run: loop {
        tokio::select! {
            _ = tick.tick() => {
                let mic = shared.tx.mic.lock().clone();
                if let Some(mic) = &mic {
                    stats.mic_backlog(mic.available());
                }
                let transmit = shared.tx.transmit();
                tx.poll(Instant::now(), mic.as_ref(), transmit, shared.tx.gain(), &mut payloads);
                shared.tx.set_level(tx.level(transmit));
                for payload in payloads.drain(..) {
                    if !connected.load(Ordering::Relaxed) {
                        continue;
                    }
                    let data = match payload {
                        Payload::Silence => bytes::Bytes::from_static(&OPUS_SILENCE),
                        Payload::Opus(v) => bytes::Bytes::from(v),
                    };
                    let sample = Sample {
                        data,
                        duration: FRAME_DURATION,
                        ..Sample::new(Instant::now())
                    };
                    // The wait is webrtc's driver queue being full (#2702).
                    let start = Instant::now();
                    if track.write_sample(ssrc, payload_type, &sample, &[]).await.is_err() {
                        break 'run;
                    }
                    stats.tx_packet(start.elapsed());
                }
            }
            _ = stop.changed() => break,
        }
    }
    shared.tx.set_level(0.0);
}

/// Forwards a data channel's open and text messages to the session loop
/// (webrtc 0.21 delivers them by polling the channel), until the channel or
/// the session ends.
async fn watch_data_channel(dc: Arc<dyn DataChannel>, ev_tx: mpsc::UnboundedSender<Event>, mut stop: watch::Receiver<bool>) {
    loop {
        let event = tokio::select! {
            event = dc.poll() => event,
            _ = stop.changed() => break,
        };
        match event {
            None | Some(DataChannelEvent::OnClose) => {
                let _ = ev_tx.send(Event::DataClosed(dc));
                break;
            }
            Some(DataChannelEvent::OnOpen) => {
                let _ = ev_tx.send(Event::DataOpen(dc.clone()));
            }
            Some(DataChannelEvent::OnMessage(msg)) => {
                if msg.is_string {
                    let text = String::from_utf8_lossy(&msg.data).to_string();
                    let _ = ev_tx.send(Event::DataText(text));
                } else {
                    log::warn!("voice: binary data received from data channel");
                }
            }
            Some(_) => {}
        }
    }
}

async fn logout(http: &VoiceHttp, url: &str, viewer_session: &Llsd) {
    let body = protocol::build_logout_request(viewer_session);
    if let Err(e) = post_llsd(http, url, &body, LOGOUT_TIMEOUT).await {
        log::debug!("voice logout failed: {e:?}");
    }
}

async fn connect_once(
    http: &VoiceHttp,
    params: &VoiceConnectParams,
    sink: &Arc<Mutex<VoiceSink>>,
    shared: &Arc<Shared>,
    cmd_rx: &mut mpsc::UnboundedReceiver<Cmd>,
    order: OfferOrder,
) -> Outcome {
    let (stop_tx, stop_rx) = watch::channel(false);
    let (ev_tx, ev_rx) = mpsc::unbounded_channel::<Event>();
    let handler = Arc::new(Handler {
        tasks: Mutex::default(),
        link: http.link.clone(),
        events: ev_tx,
        candidates: Mutex::new(Vec::new()),
        gathered: Notify::new(),
        connected: Arc::new(AtomicBool::new(false)),
        reached: AtomicBool::new(false),
        order,
        sink: sink.clone(),
        shared: shared.clone(),
        stats: Arc::new(LinkStats::default()),
        stop: stop_rx.clone(),
    });
    let setup = tokio::select! {
        result=new_peer_connection(params,handler.clone())=>result,
        _=wait_shutdown(cmd_rx)=>return Outcome::Shutdown,
    };
    let pc = match setup {
        Ok(pc) => pc,
        Err(e) => {
            log::warn!("voice: WebRTC setup failed");
            shared.set_status(VoiceStatus::Error(format!("WebRTC setup failed: {e}")));
            return Outcome::Retry;
        }
    };
    let outcome = negotiate_and_run(http, params, shared, cmd_rx, &pc, &handler, ev_rx, stop_rx).await;
    let _ = stop_tx.send(true);
    if !matches!(tokio::time::timeout(Duration::from_secs(1), pc.close()).await, Ok(Ok(_))) {
        crate::transport::close_error();
        log::warn!("voice: peer close failed or timed out");
    }
    let mut tasks = std::mem::take(&mut *handler.tasks.lock());
    tasks.shutdown().await;
    // shutdown can abort send_audio before it clears the last meter value.
    shared.tx.set_level(0.0);
    outcome
}

#[allow(clippy::too_many_arguments)]
async fn negotiate_and_run(
    http: &VoiceHttp,
    params: &VoiceConnectParams,
    shared: &Arc<Shared>,
    cmd_rx: &mut mpsc::UnboundedReceiver<Cmd>,
    pc: &Arc<dyn PeerConnection>,
    handler: &Arc<Handler>,
    mut ev_rx: mpsc::UnboundedReceiver<Event>,
    stop_rx: watch::Receiver<bool>,
) -> Outcome {
    let fail = |msg: String| {
        log::warn!("voice: {}", msg.split_once(':').map_or(msg.as_str(), |(context, _)| context));
        shared.set_status(VoiceStatus::Error(msg));
        Outcome::Retry
    };

    // Data channel "SLData", ordered (llwebrtc `initializeConnection`).
    let dc = match pc
        .create_data_channel(
            DATA_CHANNEL_LABEL,
            Some(RTCDataChannelInit {
                ordered: true,
                ..Default::default()
            }),
        )
        .await
    {
        Ok(dc) => dc,
        Err(e) => return fail(format!("cannot create data channel: {e}")),
    };
    handler.spawn(watch_data_channel(dc, handler.events.clone(), stop_rx.clone()));

    // Local audio track ("SLAudio" in stream "SLStream"): the microphone,
    // silent until transmission is enabled.
    let ssrc = random_ssrc();
    let local_track = match TrackLocalStaticSample::new(
        Instant::now(),
        MediaStreamTrack::new(
            STREAM_ID.to_owned(),
            AUDIO_TRACK_ID.to_owned(),
            AUDIO_TRACK_ID.to_owned(),
            RtpCodecKind::Audio,
            vec![RTCRtpEncodingParameters {
                rtp_coding_parameters: RTCRtpCodingParameters {
                    ssrc: Some(ssrc),
                    ..Default::default()
                },
                codec: opus_capability(),
                ..Default::default()
            }],
        ),
    ) {
        Ok(track) => Arc::new(track),
        Err(e) => return fail(format!("cannot create audio track: {e}")),
    };
    let sender = match pc.add_track(local_track.clone() as Arc<dyn TrackLocal>).await {
        Ok(sender) => sender,
        Err(e) => return fail(format!("cannot add audio track: {e}")),
    };

    // Offer, at once or after ICE gathering so that it carries our
    // candidates ([`OfferOrder`]).
    // webrtc-rs refuses a modified local description, so the offer is set
    // as generated and only the copy sent to the server is munged (the
    // munging only expresses what we want to *receive*: 48 kHz stereo).
    let offer = match pc.create_offer(None).await {
        Ok(o) => o,
        Err(e) => return fail(format!("cannot create offer: {e}")),
    };
    let bare_offer = (handler.order == OfferOrder::OfferFirst).then(|| offer.sdp.clone());
    if let Err(e) = pc.set_local_description(offer).await {
        return fail(format!("cannot set local description: {e}"));
    }
    let offer_sdp = if let Some(sdp) = bare_offer {
        log::info!("voice: offer sent without our addresses, which follow the answer");
        protocol::mangle_offer_sdp(&protocol::trickle_offer(&sdp))
    } else {
        tokio::select! {
            _=wait_shutdown(cmd_rx)=>return Outcome::Shutdown,
            _=handler.gathered.notified()=>{},
            _=tokio::time::sleep(GATHER_TIMEOUT)=>{
            log::info!("voice: ICE gathering not complete after {GATHER_TIMEOUT:?}, sending offer anyway");
        }}
        log::info!("voice: offer with {}", ice_report::offered_kinds(&handler.candidates.lock()));
        match pc.local_description().await {
            Some(d) => protocol::mangle_offer_sdp(&d.sdp),
            None => return fail("no local description".into()),
        }
    };

    // ProvisionVoiceAccountRequest with the offer.
    let body = protocol::build_provision_request(&offer_sdp, &params.channel);
    let result = tokio::select! {
        r = post_llsd(http, &params.provision_cap_url, &body, HTTP_TIMEOUT) => r,
        _ = wait_shutdown(cmd_rx) => return Outcome::Shutdown,
    };
    let answer = match result {
        Ok(llsd) => match protocol::parse_provision_response(&llsd) {
            Some(a) => a,
            None => return fail("invalid voice provision response".into()),
        },
        Err(e) => {
            let status = status_for_provision_error(&e);
            log::warn!("voice: provisioning failed: {e:?}");
            shared.set_status(status);
            return Outcome::Retry;
        }
    };
    let viewer_session = answer.viewer_session.clone();
    log::debug!("voice: answer ICE: {}", protocol::answer_ice_summary(&answer.sdp));

    let outcome = async {
        let remote = match RTCSessionDescription::answer(answer.sdp) {
            Ok(d) => d,
            Err(e) => return fail(format!("invalid answer SDP: {e}")),
        };
        if let Err(e) = pc.set_remote_description(remote).await {
            return fail(format!("cannot set remote description: {e}"));
        }
        // webrtc 0.21 stamps each sample with the payload type it is given;
        // use the one negotiated for the sender, as 0.17 did when binding.
        let payload_type = match sender.get_parameters().await {
            Ok(p) => match p.rtp_parameters.codecs.first() {
                Some(codec) => codec.payload_type,
                None => return fail("no audio codec negotiated".into()),
            },
            Err(e) => return fail(format!("cannot read audio sender parameters: {e}")),
        };

        // Trickle our candidates through VoiceSignalingRequest, then mark
        // gathering complete (processIceUpdatesCoro). When they are also in
        // the offer SDP, failures here are not fatal. A leave or a quit gives
        // them up: nothing more is sent for a session that logs out, and the
        // thread must have ended before the process exits.
        let signaling_url = params.signaling_cap_url.as_deref().filter(|u| !u.is_empty());
        let late_url = signaling_url.filter(|_| handler.order == OfferOrder::OfferFirst);
        if late_url.is_none()
            && let Some(url) = signaling_url
        {
            let list = std::mem::take(&mut *handler.candidates.lock());
            let trickle = async {
                if let Some(body) = protocol::build_ice_request(&list, false, &viewer_session)
                    && let Err(e) = post_llsd(http, url, &body, HTTP_TIMEOUT).await
                {
                    log::debug!("voice: ICE trickle failed: {e:?}");
                }
                if let Some(body) = protocol::build_ice_request(&[], true, &viewer_session)
                    && let Err(e) = post_llsd(http, url, &body, HTTP_TIMEOUT).await
                {
                    log::debug!("voice: ICE completion failed: {e:?}");
                }
            };
            tokio::select! {
                _ = trickle => {}
                _ = wait_shutdown(cmd_rx) => return Outcome::Shutdown,
            }
        }

        handler.spawn(send_audio(
            local_track.clone(),
            ssrc,
            payload_type,
            handler.connected.clone(),
            shared.clone(),
            handler.stats.clone(),
            stop_rx.clone(),
        ));
        let mut session = std::pin::pin!(session_loop(params, shared, cmd_rx, &mut ev_rx, pc, &handler.stats));
        if let Some(url) = late_url {
            tokio::select! {
                outcome = &mut session => return outcome,
                _ = send_candidates(http, url, &viewer_session, handler) => {}
            }
        }
        session.await
    }
    .await;

    handler.connected.store(false, Ordering::Relaxed);
    // breakVoiceConnectionCoro: tell the server we are leaving, unless the
    // viewer is quitting: LLVoiceWebRTCConnection::connectionStateMachine
    // (VOICE_STATE_DISCONNECT) skips this courtesy logout while shutting
    // down and only closes the connection.
    // A quit that comes while the logout is on its way gives it up too (a
    // session left moments before the quit, [`crate::ExitWait::with`]): its
    // thread must have ended before the process exits.
    if !shared.exiting.load(Ordering::Relaxed) {
        tokio::select! {
            _ = logout(http, &params.provision_cap_url, &viewer_session) => {}
            _ = wait_exiting(shared) => {}
        }
    }
    match outcome {
        Outcome::Retry if !handler.reached.load(Ordering::Relaxed) => Outcome::Unreachable,
        // it came up while the refusal was handled: its order works
        Outcome::Refused if handler.reached.load(Ordering::Relaxed) => Outcome::Retry,
        outcome => outcome,
    }
}

/// [`OfferOrder::OfferFirst`]: our candidates as ICE finds them, once the
/// offer is answered, then the end of them. Port of
/// LLVoiceWebRTCConnection::processIceUpdatesCoro (Second Life viewer and
/// Firestorm, indra/newview/llvoicewebrtc.cpp, originally LGPL 2.1), which
/// also restarts the session when the region does not take them. A failure to
/// send their end is only logged: the addresses are there.
async fn send_candidates(http: &VoiceHttp, url: &str, viewer_session: &Llsd, handler: &Handler) {
    let mut gathered = std::pin::pin!(handler.gathered.notified());
    let mut sent = Vec::new();
    loop {
        let done = tokio::select! {
            _ = &mut gathered => true,
            _ = tokio::time::sleep(UPDATE_PERIOD) => false,
        };
        let list = std::mem::take(&mut *handler.candidates.lock());
        if let Some(body) = protocol::build_ice_request(&list, false, viewer_session)
            && let Err(e) = post_llsd(http, url, &body, HTTP_TIMEOUT).await
            && !matches!(e, PostError::Reply(_))
        {
            log::warn!("voice: our addresses were not taken: {e:?}");
            let _ = handler.events.send(Event::CandidatesRefused);
            return;
        }
        sent.extend(list);
        if done {
            break;
        }
    }
    log::info!("voice: sent after the answer: {}", ice_report::offered_kinds(&sent));
    if let Some(body) = protocol::build_ice_request(&[], true, viewer_session)
        && let Err(e) = post_llsd(http, url, &body, HTTP_TIMEOUT).await
    {
        log::debug!("voice: ICE completion failed: {e:?}");
    }
}

/// Resolves once the viewer is quitting (`Shared::exiting`), looked at every
/// 10 ms like LLWebRTCVoiceClient::drainConnections.
async fn wait_exiting(shared: &Shared) {
    while !shared.exiting.load(Ordering::Relaxed) {
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

/// Resolves when a shutdown is requested (or the handle is gone).
async fn wait_shutdown(cmd_rx: &mut mpsc::UnboundedReceiver<Cmd>) {
    loop {
        match cmd_rx.recv().await {
            None | Some(Cmd::Shutdown) => return,
            Some(Cmd::Data(_)) => {}
        }
    }
}

// A slow ICE peer still gets its full connection budget. Bound a separate
// wait for the data channel after DTLS, even when ICE finishes at 29.9 s.
fn connection_expired(started: Instant, connected_at: Option<Instant>, joined: bool, now: Instant) -> bool {
    match connected_at {
        Some(connected) => !joined && now.duration_since(connected) > CONNECT_TIMEOUT,
        None => now.duration_since(started) > CONNECT_TIMEOUT,
    }
}

async fn session_loop(
    params: &VoiceConnectParams,
    shared: &Arc<Shared>,
    cmd_rx: &mut mpsc::UnboundedReceiver<Cmd>,
    ev_rx: &mut mpsc::UnboundedReceiver<Event>,
    pc: &Arc<dyn PeerConnection>,
    stats: &LinkStats,
) -> Outcome {
    let spatial = params.channel.is_spatial();
    let started = Instant::now();
    let mut joined_since = None;
    let mut connected_at = None;
    let mut disconnected_since: Option<Instant> = None;
    let mut data: Option<Arc<dyn DataChannel>> = None;
    let mut joined = false;
    // the primary state the server was last told (sendJoin's `mPrimary`)
    let mut sent_primary = !spatial;
    let mut tick = tokio::time::interval(UPDATE_PERIOD);
    let mut stats_tick = tokio::time::interval_at(tokio::time::Instant::now() + STATS_PERIOD, STATS_PERIOD);
    stats_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);

    loop {
        tokio::select! {
            _ = stats_tick.tick() => {
                // The period's counters are taken in any case, so that a
                // line covers the last period only.
                let window = stats.take();
                crate::transport::periodic_summary();
                if connected_at.is_some() && joined && disconnected_since.is_none() {
                    let report = pc.get_stats(Instant::now(), StatsSelector::None).await;
                    log::info!("{}", link_stats::line(&window, &RtcpView::from_report(&report)));
                }
            }
            cmd = cmd_rx.recv() => match cmd {
                None | Some(Cmd::Shutdown) => return Outcome::Shutdown,
                Some(Cmd::Data(msg)) => {
                    if let (Some(dc), true) = (&data, joined) {
                        let _ = dc.send_text(&msg).await;
                        log::debug!("voice: mute or volume sent, primary {sent_primary}");
                    }
                }
            },
            ev = ev_rx.recv() => match ev {
                None => {
                    shared.set_status(VoiceStatus::Connecting);
                    log::warn!("voice: the peer connection's events ended");
                    return Outcome::Retry;
                }
                Some(Event::State(s)) => {
                    log::info!("voice: peer connection {s}");
                    match s {
                        RTCPeerConnectionState::Connected => {
                            connected_at.get_or_insert_with(Instant::now);
                            disconnected_since = None;
                        }
                        RTCPeerConnectionState::Disconnected => {
                            shared.set_status(VoiceStatus::Connecting);
                            joined_since=None;
                            disconnected_since.get_or_insert_with(Instant::now);
                        }
                        RTCPeerConnectionState::Failed | RTCPeerConnectionState::Closed => {
                            log_end(pc, if connected_at.is_some() { End::Lost } else { End::Failed }, started).await;
                            shared.set_status(VoiceStatus::Error("voice connection lost".into()));
                            return Outcome::Retry;
                        }
                        _ => {}
                    }
                }
                Some(Event::DataClosed(dc)) => {
                    if data.as_ref().is_some_and(|active|Arc::ptr_eq(active,&dc)){
                        shared.set_status(VoiceStatus::DataChannelClosed);
                        return Outcome::Retry;
                    }
                }
                // Without our addresses the server may never answer: no
                // wait of 30 s for it. A connection already up did not need
                // them and goes on, where the reference viewers restart it.
                Some(Event::CandidatesRefused) => {
                    if connected_at.is_none() {
                        log_end(pc, End::Failed, started).await;
                        shared.set_status(VoiceStatus::Connecting);
                        return Outcome::Refused;
                    }
                }
                Some(Event::DataOpen(dc)) => {
                    // VOICE_STATE_WAIT_FOR_DATA_CHANNEL: join, then position.
                    // A spatial connection joins as non-primary (mPrimary is
                    // set false in VOICE_STATE_SESSION_ESTABLISHED, at each
                    // connection); the next update says if it is primary.
                    sent_primary = !spatial;
                    if dc.send_text(&protocol::join_message(sent_primary)).await.is_err(){
                        shared.set_status(VoiceStatus::JoinFailed);
                        return Outcome::Retry;
                    }
                    log::debug!("voice: join sent, primary {sent_primary} (data channel open)");
                    if spatial {
                        let msg = shared.spatial.lock().take_message(true);
                        if let Some(msg) = msg {
                            let _ = dc.send_text(&msg).await;
                            log::debug!("voice: position sent, primary {sent_primary}");
                        }
                    }
                    data = Some(dc);
                    joined = true;
                }
                Some(Event::DataText(text)) => {
                    match protocol::parse_data_message(&text) {
                        Ok(updates) => {
                            let reply = {
                                let prefs = shared.prefs.lock();
                                let primary_region = shared.primary.load(Ordering::Relaxed);
                                shared
                                    .participants
                                    .lock()
                                    .apply(&updates, &prefs, spatial, primary_region, params.agent_id)
                            };
                            if let (Some(reply), Some(dc)) = (reply, &data) {
                                let _ = dc.send_text(&reply).await;
                                log::debug!("voice: mute or volume sent, primary {sent_primary}");
                            }
                        }
                        Err(_) => log::warn!("voice: bad data channel message"),
                    }
                }
            },
            _ = tick.tick() => {
                if connected_at.is_some() && joined && disconnected_since.is_none() {
                    if joined_since.get_or_insert_with(Instant::now).elapsed()>=CONNECT_TIMEOUT {
                        shared.stable.store(true,Ordering::Relaxed);
                    }
                    if !matches!(*shared.status.lock(), VoiceStatus::Connected) {
                        shared.set_status(VoiceStatus::Connected);
                    }
                    if spatial {
                        // VOICE_STATE_SESSION_UP: the region we stand in
                        // changed this connection's primary state: sendJoin
                        let primary = shared.primary.load(Ordering::Relaxed);
                        if primary != sent_primary
                            && let Some(dc) = &data
                        {
                            let _ = dc.send_text(&protocol::join_message(primary)).await;
                            sent_primary = primary;
                            log::debug!("voice: join sent, primary {primary}");
                        }
                        let msg = shared.spatial.lock().take_message(false);
                        if let (Some(msg), Some(dc)) = (msg, &data) {
                            let _ = dc.send_text(&msg).await;
                            log::debug!("voice: position sent, primary {sent_primary}");
                        }
                    }
                }
                if let Some(since) = disconnected_since
                    && since.elapsed() > DISCONNECT_RENEGOTIATE_DELAY
                {
                    log_end(pc, if connected_at.is_some() { End::Lost } else { End::Failed }, started).await;
                    shared.set_status(VoiceStatus::Error("voice connection lost".into()));
                    return Outcome::Retry;
                }
                if connection_expired(started, connected_at, joined, Instant::now()) {
                    log_end(pc, End::TimedOut, started).await;
                    shared.set_status(VoiceStatus::Error("voice connection timed out".into()));
                    return Outcome::Retry;
                }
            }
        }
    }
}

/// Logs why a connection ends, from webrtc's statistics before the close
/// (crate::ice_report): the status the user sees says only "lost" or
/// "timed out", and the warning is what a log or the Dev Toolbox's J3 shows.
async fn log_end(pc: &Arc<dyn PeerConnection>, end: End, started: Instant) {
    let report = pc.get_stats(Instant::now(), StatsSelector::None).await;
    log::warn!("{}", IceView::from_report(&report).line(end, started.elapsed()));
}

#[cfg(test)]
#[path = "session_tests.rs"]
pub(crate) mod tests;

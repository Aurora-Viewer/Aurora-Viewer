//! End-to-end test against an in-process fake voice server on loopback:
//! LLSD provisioning over HTTP, a webrtc-rs answerer sending Opus and
//! data-channel messages and recording the client's Opus (microphone).
//! No external network is used (loopback-only ICE, no STUN, no mDNS).

use super::*;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::atomic::AtomicBool;

use aurora_audio::{MicCapture, PcmSink};
use glam::{DVec3, Quat};
use rtc::ice::network_type::NetworkType;
use uuid::Uuid;

use crate::{ChannelKind, VoiceConnectParams, VoiceHttp, VoiceSession};

pub(crate) static LOOPBACK_ONLY: AtomicBool = AtomicBool::new(false);

/// Loopback candidates only; the sockets themselves are bound on 127.0.0.1
/// (`udp_bind_addrs`), webrtc 0.21 having no IP filter.
pub(crate) fn restrict_to_loopback(settings: SettingEngineBuilder) -> SettingEngineBuilder {
    settings
        .with_include_loopback_candidate(true)
        .with_network_types(vec![NetworkType::Udp4])
        .with_multicast_dns_mode(MulticastDnsMode::Disabled)
}

#[derive(Default)]
struct ServerState {
    provision_bodies: Mutex<Vec<Llsd>>,
    logouts: Mutex<Vec<Llsd>>,
    /// The logout is received and its answer held back while this is set.
    hold_logout: std::sync::atomic::AtomicBool,
    /// The candidates posted to the signaling capability, their answer held
    /// back while `hold_ice` is set.
    ice: Mutex<Vec<Llsd>>,
    hold_ice: std::sync::atomic::AtomicBool,
    /// Posts of candidates still to answer with HTTP 500.
    refuse_ice: std::sync::atomic::AtomicUsize,
    /// Answers still to give without the server's address, so that nothing
    /// connects.
    unreachable: std::sync::atomic::AtomicUsize,
    data_messages: Mutex<Vec<String>>,
    peers: Mutex<Vec<Arc<dyn PeerConnection>>>,
    /// Opus payloads received from the client, in arrival order.
    rx_packets: Mutex<Vec<Vec<u8>>>,
}

/// Callbacks of the fake server's peer connection.
struct ServerHandler {
    state: Arc<ServerState>,
    other: Uuid,
    gathered: Notify,
    connected: Notify,
}

#[async_trait::async_trait]
impl PeerConnectionEventHandler for ServerHandler {
    async fn on_ice_gathering_state_change(&self, state: RTCIceGatheringState) {
        if state == RTCIceGatheringState::Complete {
            self.gathered.notify_one();
        }
    }

    async fn on_connection_state_change(&self, state: RTCPeerConnectionState) {
        if state == RTCPeerConnectionState::Connected {
            self.connected.notify_one();
        }
    }

    async fn on_data_channel(&self, dc: Arc<dyn DataChannel>) {
        let (state, other) = (self.state.clone(), self.other);
        tokio::spawn(async move {
            while let Some(event) = dc.poll().await {
                let DataChannelEvent::OnMessage(msg) = event else { continue };
                let text = String::from_utf8_lossy(&msg.data).to_string();
                let is_join = text.contains(r#""j""#);
                state.data_messages.lock().push(text);
                if is_join {
                    let roster = format!(r#"{{"{other}":{{"j":{{"p":true}},"v":true,"p":64}}}}"#);
                    let _ = dc.send_text(&roster).await;
                }
            }
        });
    }

    async fn on_track(&self, track: Arc<dyn TrackRemote>) {
        // Record what the client transmits.
        let state = self.state.clone();
        tokio::spawn(async move {
            while let Some(event) = track.poll().await {
                if let TrackRemoteEvent::OnRtpPacket(packet) = event {
                    state.rx_packets.lock().push(packet.payload.to_vec());
                }
            }
        });
    }
}

async fn make_answer(offer: String, state: Arc<ServerState>, other: Uuid) -> String {
    let mut media = MediaEngine::default();
    media.register_default_codecs().unwrap();
    let registry = register_default_interceptors(Registry::new(), &mut media).unwrap();
    let handler = Arc::new(ServerHandler {
        state: state.clone(),
        other,
        gathered: Notify::new(),
        connected: Notify::new(),
    });
    let pc: Arc<dyn PeerConnection> = Arc::new(
        PeerConnectionBuilder::new()
            .with_media_engine(media)
            .with_interceptor_registry(registry)
            .with_setting_engine(restrict_to_loopback(SettingEngineBuilder::new()).build())
            .with_handler(handler.clone())
            .with_udp_addrs(vec!["127.0.0.1:0"])
            .build()
            .await
            .unwrap(),
    );
    // Add the sending track first so the offered audio m-line is matched
    // with a sendrecv transceiver.
    let ssrc = random_ssrc();
    let track = Arc::new(
        TrackLocalStaticSample::new(
            Instant::now(),
            MediaStreamTrack::new(
                "srv-stream".into(),
                "srv-audio".into(),
                "srv-audio".into(),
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
        )
        .unwrap(),
    );
    let sender = pc.add_track(track.clone() as Arc<dyn TrackLocal>).await.unwrap();
    pc.set_remote_description(RTCSessionDescription::offer(offer).unwrap())
        .await
        .unwrap();
    let payload_type = sender.get_parameters().await.unwrap().rtp_parameters.codecs[0].payload_type;
    let answer = pc.create_answer(None).await.unwrap();
    pc.set_local_description(answer).await.unwrap();
    handler.gathered.notified().await;
    tokio::spawn(async move {
        handler.connected.notified().await;
        loop {
            let sample = Sample {
                data: bytes::Bytes::from_static(&OPUS_SILENCE),
                duration: Duration::from_millis(20),
                ..Sample::new(Instant::now())
            };
            if track.write_sample(ssrc, payload_type, &sample, &[]).await.is_err() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    });
    let sdp = pc.local_description().await.unwrap().sdp;
    state.peers.lock().push(pc);
    sdp
}

/// Minimal HTTP/1.1 server answering the provisioning capability.
fn start_fake_server(rt: tokio::runtime::Handle, state: Arc<ServerState>, other: Uuid) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    std::thread::spawn(move || {
        for conn in listener.incoming() {
            let Ok(mut sock) = conn else { return };
            let mut buf = Vec::new();
            let mut chunk = [0u8; 4096];
            let (head_end, content_len) = loop {
                let n = sock.read(&mut chunk).unwrap_or(0);
                if n == 0 {
                    break (0, 0);
                }
                buf.extend_from_slice(&chunk[..n]);
                if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                    let head = String::from_utf8_lossy(&buf[..pos]).to_ascii_lowercase();
                    let len = head
                        .lines()
                        .find_map(|l| l.strip_prefix("content-length:"))
                        .and_then(|v| v.trim().parse::<usize>().ok())
                        .unwrap_or(0);
                    break (pos + 4, len);
                }
            };
            if head_end == 0 {
                continue;
            }
            while buf.len() < head_end + content_len {
                let n = sock.read(&mut chunk).unwrap_or(0);
                if n == 0 {
                    break;
                }
                buf.extend_from_slice(&chunk[..n]);
            }
            let body = aurora_llsd::from_xml(&buf[head_end..]).unwrap_or_default();
            let mut status = "200 OK";
            let reply = if body.has("logout") {
                state.logouts.lock().push(body);
                while state.hold_logout.load(std::sync::atomic::Ordering::Relaxed) {
                    std::thread::sleep(Duration::from_millis(10));
                }
                "<llsd><undef /></llsd>".to_string()
            } else if body.has("candidates") || body.has("candidate") {
                state.ice.lock().push(body);
                while state.hold_ice.load(std::sync::atomic::Ordering::Relaxed) {
                    std::thread::sleep(Duration::from_millis(10));
                }
                let left = &state.refuse_ice;
                if left.load(std::sync::atomic::Ordering::Relaxed) > 0 {
                    left.fetch_sub(1, std::sync::atomic::Ordering::Relaxed);
                    status = "500 Internal Server Error";
                }
                "<llsd><undef /></llsd>".to_string()
            } else {
                let offer = body.get("jsep").get("sdp").to_string_value();
                state.provision_bodies.lock().push(body);
                let mut sdp = rt.block_on(make_answer(offer, state.clone(), other));
                let left = &state.unreachable;
                if left.load(std::sync::atomic::Ordering::Relaxed) > 0 {
                    left.fetch_sub(1, std::sync::atomic::Ordering::Relaxed);
                    sdp = protocol::trickle_offer(&sdp);
                }
                let mut jsep = Llsd::new_map();
                jsep.insert("type", "answer");
                jsep.insert("sdp", sdp);
                let mut resp = Llsd::new_map();
                resp.insert("jsep", jsep);
                resp.insert("viewer_session", "test-viewer-session");
                aurora_llsd::to_xml_string(&resp)
            };
            let _ = write!(
                sock,
                "HTTP/1.1 {status}\r\nContent-Type: application/llsd+xml\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                reply.len(),
                reply
            );
        }
    });
    format!("http://{addr}/cap/provision")
}

fn is_silence(p: &[u8]) -> bool {
    p == OPUS_SILENCE
}

/// Decodes `packets` with an independent Opus decoder; returns the RMS.
fn decoded_rms(packets: &[Vec<u8>]) -> f32 {
    let mut dec = opus_decoder::OpusDecoder::new(48_000, 2).unwrap();
    let mut pcm = vec![0.0f32; 5760 * 2];
    let (mut sum, mut count) = (0.0f64, 0usize);
    for p in packets {
        let n = dec.decode_float(p, &mut pcm, false).expect("decodable Opus");
        for v in &pcm[..n * 2] {
            sum += f64::from(*v) * f64::from(*v);
        }
        count += n * 2;
    }
    (sum / count.max(1) as f64).sqrt() as f32
}

/// For what only a hang should fail: a busy computer can take many seconds.
const HANG: Duration = Duration::from_secs(60);

/// Waits until the last `run` packets the server got are all silence, or all
/// voice, and returns them. One packet proves nothing: a busy computer can
/// keep the test's microphone from delivering for longer than the sender waits
/// for it, which then sends silence.
fn wait_for_run(state: &ServerState, what: &str, silent: bool, run: usize) -> Vec<Vec<u8>> {
    let mut found = Vec::new();
    wait_for(what, HANG, || {
        let packets = state.rx_packets.lock();
        let last = &packets[packets.len().saturating_sub(run)..];
        let done = last.len() == run && last.iter().all(|p| is_silence(p) == silent);
        if done {
            found = last.to_vec();
        }
        done
    });
    found
}

/// Microphone -> server: silence while muted, real Opus while transmitting.
fn check_transmission(session: &VoiceSession, state: &ServerState) {
    // Before anything is attached the muted track sends silence frames.
    state.rx_packets.lock().clear();
    wait_for("muted frames", HANG, || state.rx_packets.lock().len() >= 10);
    assert!(state.rx_packets.lock().iter().all(|p| is_silence(p)));

    // A virtual microphone fed in real time with a 440 Hz tone.
    let (mut feed, mic) = MicCapture::virtual_input();
    let feeding = Arc::new(AtomicBool::new(true));
    let feeder = {
        let feeding = feeding.clone();
        std::thread::spawn(move || {
            let start = Instant::now();
            let mut pushed = 0usize;
            while feeding.load(std::sync::atomic::Ordering::Relaxed) {
                let due = (start.elapsed().as_secs_f64() * 48_000.0) as usize;
                let chunk: Vec<f32> = (pushed..due)
                    .map(|i| 0.5 * (2.0 * std::f32::consts::PI * 440.0 * i as f32 / 48_000.0).sin())
                    .collect();
                feed.push(&chunk);
                pushed = due;
                std::thread::sleep(Duration::from_millis(5));
            }
        })
    };
    session.set_mic(Some(mic));
    // Attached but not transmitting: still silence.
    std::thread::sleep(Duration::from_millis(100));
    state.rx_packets.lock().clear();
    wait_for("muted frames with a mic", HANG, || state.rx_packets.lock().len() >= 10);
    assert!(state.rx_packets.lock().iter().all(|p| is_silence(p)));
    assert_eq!(session.own_level(), 0.0);

    // Push-to-talk pressed: decodable, non-silent Opus.
    session.set_transmit(true);
    assert!(session.is_transmitting());
    let voice = wait_for_run(state, "voice packets", false, 25);
    let rms = decoded_rms(&voice);
    assert!(rms > 0.2, "decoded RMS {rms}");
    wait_for("own level", HANG, || {
        session.own_level() > crate::SPEAKING_AUDIO_LEVEL && session.own_speaking()
    });

    // Released: back to silence frames.
    session.set_transmit(false);
    state.rx_packets.lock().clear();
    wait_for_run(state, "muted frames after release", true, 10);
    // Voice already on its way may still arrive: at most 2 s of it, so that a
    // release that keeps sending is still caught.
    let late = state.rx_packets.lock().iter().filter(|p| !is_silence(p)).count();
    assert!(late <= 100, "{late} voice packets after release");
    wait_for("own level back to zero", HANG, || session.own_level() == 0.0);

    session.set_mic(None);
    feeding.store(false, std::sync::atomic::Ordering::Relaxed);
    let _ = feeder.join();
}

fn wait_for(what: &str, timeout: Duration, mut cond: impl FnMut() -> bool) {
    let deadline = Instant::now() + timeout;
    while !cond() {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn provisioning_reply_size_is_bounded() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/cap", listener.local_addr().unwrap());
    let server = std::thread::spawn(move || {
        let (mut sock, _) = listener.accept().unwrap();
        let mut buf = [0u8; 4096];
        let _ = sock.read(&mut buf);
        // no length: the body runs until the connection closes
        let _ = sock.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: application/llsd+xml\r\nConnection: close\r\n\r\n");
        let pad = vec![b' '; 64 * 1024];
        for _ in 0..MAX_REPLY_BYTES / pad.len() + 2 {
            if sock.write_all(&pad).is_err() {
                break;
            }
        }
    });
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    let http = VoiceHttp::of_one_session(reqwest::Client::builder().no_proxy().build().unwrap());
    // unbounded, this all-blank body would read as an empty answer
    let reply = rt.block_on(post_llsd(&http, &url, &Llsd::Undef, Duration::from_secs(10)));
    assert!(
        matches!(reply, Err(PostError::Reply(ref e)) if e.contains("too large")),
        "{reply:?}"
    );
    server.join().unwrap();
}

#[test]
fn ready_now_takes_only_what_is_queued() {
    let (tx, mut rx) = mpsc::unbounded_channel::<u8>();
    assert_eq!(ready_now(rx.recv()), None);
    tx.send(1).unwrap();
    tx.send(2).unwrap();
    assert_eq!(ready_now(rx.recv()), Some(Some(1)));
    assert_eq!(ready_now(rx.recv()), Some(Some(2)));
    assert_eq!(ready_now(rx.recv()), None);
    drop(tx);
    assert_eq!(ready_now(rx.recv()), Some(None));
}

#[test]
fn loopback_webrtc_session() {
    LOOPBACK_ONLY.store(true, std::sync::atomic::Ordering::Relaxed);
    check_loopback_channel(ChannelKind::Local { parcel_local_id: Some(5) }, OfferOrder::OfferFirst);
    // Resident, group and conference calls all use this non-spatial channel.
    // Without a signaling capability our candidates go in the offer.
    check_loopback_channel(
        ChannelKind::Multiagent {
            channel_id: "test-private-call".into(),
            credentials: "test-call-credentials".into(),
        },
        OfferOrder::CandidatesFirst,
    );
    check_order_after(1);
    check_order_after(2);
    check_leave_while_signaling();
    check_quit_without_logout();
    check_quit_while_logging_out();
    check_quit_while_signaling();
    check_shutdown_during_stun();
    LOOPBACK_ONLY.store(false, std::sync::atomic::Ordering::Relaxed);
}

/// A real Binding request, deliberately unanswered. Cancelling gathering
/// must not wait for the STUN retry timeout or start provisioning.
fn check_shutdown_during_stun() {
    let stun = UdpSocket::bind("127.0.0.1:0").unwrap();
    stun.set_read_timeout(Some(Duration::from_secs(8))).unwrap();
    let provision = TcpListener::bind("127.0.0.1:0").unwrap();
    let params = VoiceConnectParams {
        provision_cap_url: format!("http://{}/provision", provision.local_addr().unwrap()),
        signaling_cap_url: None,
        agent_id: Uuid::from_u128(42),
        voice_server_type: "webrtc".into(),
        channel: ChannelKind::Local { parcel_local_id: None },
        grid: "local".into(),
        stun_servers: Some(vec![format!("stun:{}", stun.local_addr().unwrap())]),
    };
    let http = VoiceHttp::of_one_session(reqwest::Client::builder().no_proxy().build().unwrap());
    let session = VoiceSession::connect(http, params, VoiceSink::null());
    let mut packet = [0u8; 512];
    let (n, from) = stun.recv_from(&mut packet).expect("STUN binding request");
    assert!(from.ip().is_loopback() && n >= 20 && packet[..2] == [0, 1]);
    let closing = session.disconnect();
    wait_for("leave during STUN", Duration::from_secs(3), || closing.is_finished());
    provision.set_nonblocking(true).unwrap();
    assert_eq!(provision.accept().unwrap_err().kind(), std::io::ErrorKind::WouldBlock);
}

/// Quitting closes the connection without the logout, and the session's
/// thread ends within the viewer's wait.
fn check_quit_without_logout() {
    let server_rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    let state = Arc::new(ServerState::default());
    let url = start_fake_server(server_rt.handle().clone(), state.clone(), Uuid::from_u128(0x43));
    let params = VoiceConnectParams {
        provision_cap_url: url,
        signaling_cap_url: None,
        agent_id: Uuid::from_u128(0x42),
        voice_server_type: "webrtc".into(),
        channel: ChannelKind::Local { parcel_local_id: Some(5) },
        grid: "agni".into(),
        stun_servers: Some(vec![]),
    };
    let http = VoiceHttp::of_one_session(reqwest::Client::builder().no_proxy().build().unwrap());
    let (sink, _tap) = PcmSink::loopback(48_000);
    let session = VoiceSession::connect(http, params, sink);
    wait_for("connected", Duration::from_secs(30), || {
        session.status() == crate::VoiceStatus::Connected
    });

    assert!(
        session.close_for_exit().wait(Duration::from_secs(10)),
        "the session's thread did not end"
    );
    assert!(state.logouts.lock().is_empty(), "a logout was sent while quitting");
    let peers: Vec<_> = state.peers.lock().drain(..).collect();
    for pc in peers {
        let _ = server_rt.block_on(pc.close());
    }
}

/// A session left moments before the quit, its logout still on its way: the
/// quit gives the logout up, and the session's thread ends within the
/// viewer's wait (well under the logout's own 5 s).
fn check_quit_while_logging_out() {
    let server_rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    let state = Arc::new(ServerState::default());
    let url = start_fake_server(server_rt.handle().clone(), state.clone(), Uuid::from_u128(0x43));
    let params = VoiceConnectParams {
        provision_cap_url: url,
        signaling_cap_url: None,
        agent_id: Uuid::from_u128(0x42),
        voice_server_type: "webrtc".into(),
        channel: ChannelKind::Local { parcel_local_id: Some(5) },
        grid: "agni".into(),
        stun_servers: Some(vec![]),
    };
    let http = VoiceHttp::of_one_session(reqwest::Client::builder().no_proxy().build().unwrap());
    let (sink, _tap) = PcmSink::loopback(48_000);
    let session = VoiceSession::connect(http, params, sink);
    wait_for("connected", Duration::from_secs(30), || {
        session.status() == crate::VoiceStatus::Connected
    });

    state.hold_logout.store(true, std::sync::atomic::Ordering::Relaxed);
    let closing = session.disconnect();
    wait_for("logout", Duration::from_secs(10), || !state.logouts.lock().is_empty());
    assert!(!closing.is_finished(), "the session ended before its logout was answered");
    let started = Instant::now();
    assert!(
        crate::ExitWait::default().with([closing]).wait(Duration::from_secs(3)),
        "the thread of a session still logging out did not end"
    );
    assert!(
        started.elapsed() < Duration::from_secs(2),
        "the quit waited for the logout: {:?}",
        started.elapsed()
    );
    state.hold_logout.store(false, std::sync::atomic::Ordering::Relaxed);
    let peers: Vec<_> = state.peers.lock().drain(..).collect();
    for pc in peers {
        let _ = server_rt.block_on(pc.close());
    }
}

/// A quit while the candidates are on their way to the signaling capability
/// (its answer can take up to 30 s) gives them up, and the session's thread
/// ends within the viewer's wait.
fn check_quit_while_signaling() {
    let server_rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    let state = Arc::new(ServerState::default());
    let url = start_fake_server(server_rt.handle().clone(), state.clone(), Uuid::from_u128(0x43));
    let params = VoiceConnectParams {
        provision_cap_url: url.clone(),
        signaling_cap_url: Some(url),
        agent_id: Uuid::from_u128(0x42),
        voice_server_type: "webrtc".into(),
        channel: ChannelKind::Local { parcel_local_id: Some(5) },
        grid: "agni".into(),
        stun_servers: Some(vec![]),
    };
    let http = VoiceHttp::of_one_session(reqwest::Client::builder().no_proxy().build().unwrap());
    let (sink, _tap) = PcmSink::loopback(48_000);
    state.hold_ice.store(true, std::sync::atomic::Ordering::Relaxed);
    let session = VoiceSession::connect(http, params, sink);
    wait_for("candidates", Duration::from_secs(30), || !state.ice.lock().is_empty());

    let started = Instant::now();
    assert!(
        session.close_for_exit().wait(Duration::from_secs(3)),
        "the thread of a session still signaling did not end"
    );
    assert!(
        started.elapsed() < Duration::from_secs(2),
        "the quit waited for the signaling: {:?}",
        started.elapsed()
    );
    assert!(state.logouts.lock().is_empty(), "a logout was sent while quitting");
    state.hold_ice.store(false, std::sync::atomic::Ordering::Relaxed);
    let peers: Vec<_> = state.peers.lock().drain(..).collect();
    for pc in peers {
        let _ = server_rt.block_on(pc.close());
    }
}

/// A channel left while its candidates are on their way: none is sent for the
/// session once it logs out.
fn check_leave_while_signaling() {
    let server_rt = tokio::runtime::Builder::new_multi_thread().enable_all().build().unwrap();
    let state = Arc::new(ServerState::default());
    let url = start_fake_server(server_rt.handle().clone(), state.clone(), Uuid::from_u128(0x43));
    let params = VoiceConnectParams {
        provision_cap_url: url.clone(),
        signaling_cap_url: Some(url),
        agent_id: Uuid::from_u128(0x42),
        voice_server_type: "webrtc".into(),
        channel: ChannelKind::Local { parcel_local_id: Some(5) },
        grid: "agni".into(),
        stun_servers: Some(vec![]),
    };
    let http = VoiceHttp::of_one_session(reqwest::Client::builder().no_proxy().build().unwrap());
    let (sink, _tap) = PcmSink::loopback(48_000);
    state.hold_ice.store(true, Ordering::Relaxed);
    state.hold_logout.store(true, Ordering::Relaxed);
    let session = VoiceSession::connect(http, params, sink);
    wait_for("candidates", Duration::from_secs(30), || !state.ice.lock().is_empty());
    let closing = session.disconnect();
    // the server takes one request at a time: the candidates' answer, then
    // the logout, then whatever was sent meanwhile
    std::thread::sleep(Duration::from_millis(200));
    state.hold_ice.store(false, Ordering::Relaxed);
    wait_for("logout", Duration::from_secs(10), || !state.logouts.lock().is_empty());
    std::thread::sleep(Duration::from_millis(300));
    state.hold_logout.store(false, Ordering::Relaxed);
    wait_for("the end", Duration::from_secs(10), || closing.is_finished());
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(state.ice.lock().len(), 1, "candidates sent for a session already left");
    for pc in state.peers.lock().drain(..).collect::<Vec<_>>() {
        let _ = server_rt.block_on(pc.close());
    }
}

fn has_candidates(body: &Llsd) -> bool {
    body.get("jsep").get("sdp").as_str().contains("a=candidate:")
}

/// Our candidates sent after the answer do not connect: the region refuses
/// them `refusals` times, or, for 0, its answer names no voice server address
/// that could be reached. The next attempt is a session of its own and
/// connects: in the same order after one refusal, with the candidates in the
/// offer otherwise.
fn check_order_after(refusals: usize) {
    let server_rt = tokio::runtime::Builder::new_multi_thread().enable_all().build().unwrap();
    let state = Arc::new(ServerState::default());
    state.refuse_ice.store(refusals, Ordering::Relaxed);
    let refused = refusals > 0;
    let failed = refusals.max(1);
    state.unreachable.store(failed, Ordering::Relaxed);
    let url = start_fake_server(server_rt.handle().clone(), state.clone(), Uuid::from_u128(0x43));
    let params = VoiceConnectParams {
        provision_cap_url: url.clone(),
        signaling_cap_url: Some(url),
        agent_id: Uuid::from_u128(0x42),
        voice_server_type: "webrtc".into(),
        channel: ChannelKind::Local { parcel_local_id: Some(5) },
        grid: "agni".into(),
        stun_servers: Some(vec![]),
    };
    let http = VoiceHttp::of_one_session(reqwest::Client::builder().no_proxy().build().unwrap());
    let (sink, _tap) = PcmSink::loopback(48_000);
    let started = Instant::now();
    let session = VoiceSession::connect(http, params, sink);
    // a refusal is not waited on like a silent server
    let limit = if refused { CONNECT_TIMEOUT / 2 } else { CONNECT_TIMEOUT * 2 };
    wait_for("the next attempts", limit, || session.status() == crate::VoiceStatus::Connected);
    assert_eq!(started.elapsed() < CONNECT_TIMEOUT, refused);
    let offers: Vec<_> = state.provision_bodies.lock().iter().map(has_candidates).collect();
    assert_eq!(offers.len(), failed + 1);
    assert!(!offers[..failed].contains(&true), "{offers:?}");
    assert_eq!(offers[failed], refusals != 1, "{offers:?}");
    assert_eq!(state.logouts.lock().len(), failed, "the failed sessions are left");
    drop(session);
    wait_for("logout", Duration::from_secs(10), || state.logouts.lock().len() == failed + 1);
    for pc in state.peers.lock().drain(..).collect::<Vec<_>>() {
        let _ = server_rt.block_on(pc.close());
    }
}

/// Like issue #3364, no connection comes up: at the length of a real
/// connection timeout.
#[test]
#[ignore = "waits out the 30 s connection timeout, loopback only, alone"]
fn a_silent_voice_server_is_tried_with_the_other_order() {
    LOOPBACK_ONLY.store(true, Ordering::Relaxed);
    check_order_after(0);
    LOOPBACK_ONLY.store(false, Ordering::Relaxed);
}

#[test]
fn the_offer_order_changes_only_when_the_server_is_not_reached() {
    use OfferOrder::{CandidatesFirst, OfferFirst};
    for order in [OfferFirst, CandidatesFirst] {
        for refused_before in [false, true] {
            assert_eq!(order.after(&Outcome::Unreachable, refused_before, false), order.other());
            assert_eq!(
                order.after(&Outcome::Unreachable, refused_before, true),
                order,
                "our own link was down"
            );
            assert_eq!(order.after(&Outcome::Retry, refused_before, false), order, "what connected is kept");
        }
        assert_eq!(order.after(&Outcome::Refused, false, false), order, "one failed request");
        assert_eq!(order.after(&Outcome::Refused, true, false), order.other());
        assert_eq!(order.after(&Outcome::Refused, true, true), order);
        assert_eq!(order.usable(Some("http://sim/cap")), order);
        for none in [None, Some("")] {
            assert_eq!(order.usable(none), CandidatesFirst);
        }
    }
}

#[tokio::test(start_paused = true)]
async fn an_outage_over_before_the_attempt_ends_is_seen() {
    let (tx, rx) = watch::channel(false);
    let mut link = Some(rx);
    let primary = AtomicBool::new(true);
    assert!(!was_down(None));
    for _ in 0..2 {
        assert!(wait_for_link(&mut link, Duration::ZERO, &primary).await);
        assert!(!was_down(link.as_ref()));
        tx.send_replace(true);
        assert!(was_down(link.as_ref()));
        tx.send_replace(false);
        assert!(was_down(link.as_ref()));
    }
}

fn check_loopback_channel(channel: ChannelKind, order: OfferOrder) {
    let server_rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    let state = Arc::new(ServerState::default());
    let me = Uuid::from_u128(0x42);
    let other = Uuid::from_u128(0x43);
    let url = start_fake_server(server_rt.handle().clone(), state.clone(), other);

    let (sink, mut tap) = PcmSink::loopback(48_000);
    let params = VoiceConnectParams {
        signaling_cap_url: (order == OfferOrder::OfferFirst).then(|| url.clone()),
        provision_cap_url: url,
        agent_id: me,
        voice_server_type: "webrtc".into(),
        channel: channel.clone(),
        grid: "agni".into(),
        stun_servers: Some(vec![]),
    };
    let http = VoiceHttp::of_one_session(reqwest::Client::builder().no_proxy().build().unwrap());
    let session = VoiceSession::connect(http, params, sink);
    // the avatar's head, as the viewer gives it (1 m above the avatar)
    session.set_position(
        DVec3::new(256_100.0, 256_200.0, 23.0),
        Quat::IDENTITY,
        DVec3::new(256_101.0, 256_200.0, 24.0),
        Quat::IDENTITY,
    );

    let deadline = Instant::now() + Duration::from_secs(30);
    while session.status() != crate::VoiceStatus::Connected {
        assert!(
            Instant::now() < deadline,
            "not connected: {:?}; provision requests: {}; data messages: {:?}",
            session.status(),
            state.provision_bodies.lock().len(),
            state.data_messages.lock()
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    wait_for("participant", Duration::from_secs(10), || {
        session.participants().iter().any(|p| p.agent_id == other && p.speaking)
    });
    wait_for("decoded audio", Duration::from_secs(10), || tap.available() >= 960 * 2);
    let mut pcm = vec![0.0f32; 960 * 2];
    assert_eq!(tap.read(&mut pcm), 960 * 2);
    assert!(pcm.iter().all(|v| v.abs() < 0.01), "silence expected");

    {
        let bodies = state.provision_bodies.lock();
        let body = &bodies[0];
        match &channel {
            ChannelKind::Local { .. } => {
                assert_eq!(body.get("channel_type").as_str(), "local");
                assert_eq!(body.get("parcel_local_id"), &Llsd::Integer(5));
            }
            ChannelKind::Multiagent { channel_id, credentials } => {
                assert_eq!(body.get("channel_type").as_str(), "multiagent");
                assert_eq!(body.get("channel").as_str(), channel_id);
                assert_eq!(body.get("credentials").as_str(), credentials);
                assert!(!body.has("parcel_local_id"));
            }
        }
        assert_eq!(body.get("voice_server_type").as_str(), "webrtc");
        assert!(body.get("jsep").get("sdp").as_str().contains(protocol::OPUS_FMTP));
        assert_eq!(bodies.len(), 1, "connected at the first try");
        assert_eq!(has_candidates(body), order == OfferOrder::CandidatesFirst);
    }
    if order == OfferOrder::OfferFirst {
        wait_for("our candidates, then their end", Duration::from_secs(10), || {
            state.ice.lock().last().is_some_and(|b| b.get("candidate").has("completed"))
        });
        assert!(state.ice.lock()[0].has("candidates"));
    }
    if channel.is_spatial() {
        wait_for("position update", Duration::from_secs(5), || {
            state.data_messages.lock().iter().any(|m| m.starts_with(r#"{"sp":"#))
        });
        wait_for("primary join", Duration::from_secs(5), || {
            state.data_messages.lock().iter().any(|m| m == r#"{"j":{"p":true}}"#)
        });
        {
            // a spatial connection joins as non-primary, sends its position,
            // then says it is primary (connectionStateMachine)
            let msgs = state.data_messages.lock();
            assert_eq!(msgs[0], r#"{"j":{}}"#);
            assert!(msgs[1].starts_with(r#"{"sp":"#), "{msgs:?}");
            let pos = &msgs[1];
            assert!(pos.contains(r#""sp":{"x":25610000,"y":25620000,"z":2300}"#), "{pos}");
            assert_eq!(msgs.iter().filter(|m| m.starts_with(r#"{"j":"#)).count(), 2, "{msgs:?}");
        }
        // a crossing makes it a neighbour's connection: joined again as
        // non-primary, then primary again once we come back
        session.set_primary(false);
        wait_for("non-primary join", Duration::from_secs(5), || {
            state.data_messages.lock().iter().filter(|m| *m == r#"{"j":{}}"#).count() == 2
        });
        session.set_primary(true);
        wait_for("primary join again", Duration::from_secs(5), || {
            state.data_messages.lock().iter().filter(|m| *m == r#"{"j":{"p":true}}"#).count() == 2
        });
    }

    // Mute / volume are forwarded on the data channel.
    session.set_user_mute(other, true);
    wait_for("mute message", Duration::from_secs(5), || {
        state.data_messages.lock().iter().any(|m| m.starts_with(r#"{"m":"#))
    });

    check_transmission(&session, &state);

    // Exercise the periodic position path as well as the initial join.
    session.set_position(
        DVec3::new(256_110.0, 256_200.0, 23.0),
        Quat::from_rotation_z(1.0),
        DVec3::new(256_111.0, 256_200.0, 24.0),
        Quat::from_rotation_z(1.0),
    );
    if channel.is_spatial() {
        wait_for("moved position", Duration::from_secs(5), || {
            state.data_messages.lock().iter().any(|m| m.contains(r#""sp":{"x":25611000"#))
        });
    } else {
        std::thread::sleep(UPDATE_PERIOD * 3);
        let msgs = state.data_messages.lock();
        assert_eq!(msgs[0], r#"{"j":{"p":true}}"#);
        for msg in msgs.iter() {
            let value: serde_json::Value = serde_json::from_str(msg).unwrap();
            for key in ["sp", "sh", "lp", "lh"] {
                assert!(value.get(key).is_none(), "private call leaked spatial data: {msg}");
            }
        }
    }

    drop(session);
    wait_for("logout", Duration::from_secs(10), || !state.logouts.lock().is_empty());
    let logout = state.logouts.lock()[0].clone();
    assert_eq!(logout.get("viewer_session").as_str(), "test-viewer-session");
    assert_eq!(logout.get("logout"), &Llsd::Boolean(true));
    let peers: Vec<_> = state.peers.lock().drain(..).collect();
    for pc in peers {
        let _ = server_rt.block_on(pc.close());
    }
}

/// A keep-alive HTTP server, with the connections it accepted and the held
/// requests whose client went away before the answer.
struct KeepAliveServer {
    url: String,
    connections: Arc<std::sync::atomic::AtomicUsize>,
    given_up: Arc<std::sync::atomic::AtomicUsize>,
}

/// The first request of a connection is answered at once, the following
/// ones after `hold`, as an event queue holds a poll.
fn start_keep_alive_server(hold: Duration) -> KeepAliveServer {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let server = KeepAliveServer {
        url: format!("http://{}/", listener.local_addr().unwrap()),
        connections: Default::default(),
        given_up: Default::default(),
    };
    let (accepted, given_up) = (server.connections.clone(), server.given_up.clone());
    std::thread::spawn(move || {
        for sock in listener.incoming() {
            let Ok(mut sock) = sock else { break };
            accepted.fetch_add(1, Ordering::SeqCst);
            let given_up = given_up.clone();
            std::thread::spawn(move || {
                let mut pending = Vec::new();
                for request in 0.. {
                    // the head, then the body its Content-Length announces
                    let head_end = loop {
                        if let Some(at) = pending.windows(4).position(|w| w == b"\r\n\r\n") {
                            break at + 4;
                        }
                        let mut buf = [0u8; 4096];
                        match sock.read(&mut buf) {
                            Ok(n) if n > 0 => pending.extend_from_slice(&buf[..n]),
                            _ => return,
                        }
                    };
                    let head = String::from_utf8_lossy(&pending[..head_end]).to_ascii_lowercase();
                    let length = head
                        .lines()
                        .find_map(|l| l.strip_prefix("content-length:"))
                        .and_then(|v| v.trim().parse::<usize>().ok())
                        .unwrap_or(0);
                    while pending.len() < head_end + length {
                        let mut buf = [0u8; 4096];
                        match sock.read(&mut buf) {
                            Ok(n) if n > 0 => pending.extend_from_slice(&buf[..n]),
                            _ => return,
                        }
                    }
                    pending.drain(..head_end + length);
                    if request > 0 {
                        // held: nothing more comes unless the client leaves
                        sock.set_read_timeout(Some(hold)).unwrap();
                        if matches!(sock.read(&mut [0u8; 1]), Ok(0)) {
                            given_up.fetch_add(1, Ordering::SeqCst);
                            return;
                        }
                        sock.set_read_timeout(None).unwrap();
                    }
                    let body = "<llsd><map /></llsd>";
                    let reply = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/llsd+xml\r\nContent-Length: {}\r\n\r\n{body}",
                        body.len()
                    );
                    if sock.write_all(reply.as_bytes()).is_err() {
                        return;
                    }
                }
            });
        }
    });
    server
}

/// The end of a session leaves alone what others have in flight on a client
/// it shares with them: the connection its request opened is kept by the
/// client, reused here by a held poll (the simulator's event queue), and
/// outlives the session's runtime. Driven from that runtime, it took the
/// poll down with it ("runtime dropped the dispatch task"), and with the
/// poll the events of its answer: the agent's parcel after a crossing.
#[test]
fn a_shared_client_poll_outlives_the_session_runtime() {
    let server = start_keep_alive_server(Duration::from_millis(600));
    let url = server.url.clone();
    let client = reqwest::Client::builder().no_proxy().build().unwrap();
    let others = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .unwrap();
    let http = VoiceHttp::shared(client.clone(), others.handle().clone());
    let session = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .unwrap();
    session
        .block_on(post_llsd(&http, &url, &Llsd::Undef, Duration::from_secs(10)))
        .unwrap();
    let poll = others.spawn({
        let url = url.clone();
        async move { client.get(&url).send().await?.text().await }
    });
    // the poll is held by the server when the session ends
    std::thread::sleep(Duration::from_millis(200));
    session.shutdown_timeout(Duration::from_secs(2));
    let reply = others.block_on(poll).unwrap();
    assert_eq!(
        server.connections.load(Ordering::SeqCst),
        1,
        "the poll reuses the session's connection"
    );
    assert!(reply.is_ok(), "{reply:?}");
}

/// A request given up (a session shut down while it provisions) is given up
/// on the runtime that carries it too.
#[test]
fn a_dropped_post_is_given_up_on_the_shared_runtime() {
    let server = start_keep_alive_server(Duration::from_secs(30));
    let url = server.url.clone();
    let client = reqwest::Client::builder().no_proxy().build().unwrap();
    let others = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .unwrap();
    let http = VoiceHttp::shared(client, others.handle().clone());
    let session = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    session.block_on(async {
        // the first request of a connection is answered at once, the second held
        post_llsd(&http, &url, &Llsd::Undef, Duration::from_secs(10)).await.unwrap();
        let held = post_llsd(&http, &url, &Llsd::Undef, Duration::from_secs(60));
        assert!(tokio::time::timeout(Duration::from_millis(200), held).await.is_err());
    });
    wait_for("the request given up", Duration::from_secs(5), || {
        server.given_up.load(Ordering::SeqCst) == 1
    });
}

/// Run alone for process-wide sampling. The fake signaling service, separate
/// from the provisioning/logout service, holds each reply for two seconds.
#[test]
#[ignore = "isolated process measurement, loopback only"]
fn voice_shutdown_measurement() {
    LOOPBACK_ONLY.store(true, Ordering::Relaxed);
    let server = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    let state = Arc::new(ServerState::default());
    let provision = start_fake_server(server.handle().clone(), state.clone(), Uuid::from_u128(57));
    let mut sessions = Vec::new();
    let mut signals = Vec::new();
    eprintln!("sample: start");
    std::thread::sleep(Duration::from_millis(350));
    for _ in 0..4 {
        let signal = Arc::new(ServerState::default());
        signal.hold_ice.store(true, Ordering::Relaxed);
        let url = start_fake_server(server.handle().clone(), signal.clone(), Uuid::from_u128(56));
        signals.push(signal);
        let params = VoiceConnectParams {
            provision_cap_url: provision.clone(),
            signaling_cap_url: Some(url),
            agent_id: Uuid::from_u128(42),
            voice_server_type: "webrtc".into(),
            channel: ChannelKind::Local { parcel_local_id: None },
            grid: "local".into(),
            stun_servers: Some(vec![]),
        };
        let http = VoiceHttp::of_one_session(reqwest::Client::builder().no_proxy().build().unwrap());
        let (sink, tap) = PcmSink::loopback(48_000);
        sessions.push((VoiceSession::connect(http, params, sink), tap));
    }
    wait_for("signaling", Duration::from_secs(30), || {
        signals.iter().all(|s| !s.ice.lock().is_empty())
    });
    eprintln!("sample: connected");
    std::thread::sleep(Duration::from_millis(350));
    let start = Instant::now();
    let closing: Vec<_> = sessions.into_iter().map(|(s, _)| s.disconnect()).collect();
    eprintln!("sample: leaving");
    let release = signals.clone();
    let unblock = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_secs(2));
        for s in release {
            s.hold_ice.store(false, Ordering::Relaxed);
        }
    });
    wait_for("sessions closed", Duration::from_secs(10), || {
        closing.iter().all(crate::Closing::is_finished)
    });
    let elapsed = start.elapsed();
    crate::transport::assert_idle();
    eprintln!("sample: closed after {} ms", elapsed.as_millis());
    unblock.join().unwrap();
    let requests: usize = signals.iter().map(|s| s.ice.lock().len()).sum();
    eprintln!("signaling requests: {requests}, logouts: {}", state.logouts.lock().len());
    assert_eq!(requests, 4);
    assert_eq!(state.logouts.lock().len(), 4);
    assert!(elapsed < Duration::from_secs(2));
    let peers: Vec<_> = state.peers.lock().drain(..).collect();
    for pc in peers {
        server.block_on(pc.close()).unwrap();
    }
    std::thread::sleep(Duration::from_millis(400));
    LOOPBACK_ONLY.store(false, Ordering::Relaxed);
}

#[test]
fn port_exhaustion_checks_the_whole_range_once() {
    let mut ports = std::collections::BTreeSet::new();
    assert_eq!(
        free_udp_port(|port| {
            assert!(ports.insert(port));
            false
        }),
        None
    );
    assert_eq!(ports, (60000..=60100).collect());
    assert_eq!(free_udp_port(|port| port == 60100), Some(60100));
}

#[tokio::test(start_paused = true)]
async fn outage_recovery_wakes_retry_and_shutdown_interrupts_it() {
    let (tx, rx) = watch::channel(false);
    let primary = AtomicBool::new(true);
    let mut link = Some(rx);
    let mut worst = Duration::ZERO;
    for _ in 0..223 {
        // The network layer raises its hint at 12 s. One existing 10 s
        // retry has already run. Under the old timer alone, the next ones
        // would start at 20, 30, 40 and 50 s.
        let at = tokio::time::Instant::now();
        tokio::time::sleep(MAX_RETRY_WAIT).await;
        let recovery = async {
            tokio::time::sleep(Duration::from_secs(2)).await;
            tx.send_replace(true);
            tokio::time::sleep(Duration::from_secs(33)).await;
            tx.send_replace(false);
        };
        let retry = async {
            assert!(wait_for_link(&mut link, MAX_RETRY_WAIT, &primary).await);
            at.elapsed()
        };
        let (resumed, ()) = tokio::join!(retry, recovery);
        assert!(resumed >= Duration::from_secs(45), "retry during outage at {resumed:?}");
        let delay = resumed - Duration::from_secs(45);
        worst = worst.max(delay);
        assert!(delay <= Duration::from_millis(251));
        tokio::time::sleep(Duration::from_secs(95) - delay).await;
    }
    eprintln!("223 outages, worst primary retry delay {worst:?}");
    tx.send_replace(true);
    let (cmd, mut cmds) = mpsc::unbounded_channel();
    let shutdown = async {
        tokio::time::sleep(MAX_RETRY_WAIT * 2).await;
        cmd.send(Cmd::Shutdown).unwrap();
    };
    let waiting = async {
        tokio::select! {
            _ = wait_for_link(&mut link, MAX_RETRY_WAIT, &primary) => panic!("unexpected restart"),
            _ = wait_shutdown(&mut cmds) => {}
        }
    };
    tokio::join!(waiting, shutdown);
}

/// Exercise the real peer, offer, HTTP failure and close path repeatedly
/// on one runtime. No retry sleeps or grid traffic. Run in isolation for
/// the process-wide socket and task counters.
#[tokio::test]
#[ignore = "isolated process measurement, loopback only"]
async fn voice_failure_cycles() {
    LOOPBACK_ONLY.store(true, Ordering::Relaxed);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let params = VoiceConnectParams {
        provision_cap_url: format!("http://{}/provision", listener.local_addr().unwrap()),
        signaling_cap_url: None,
        agent_id: Uuid::from_u128(42),
        voice_server_type: "webrtc".into(),
        channel: ChannelKind::Local { parcel_local_id: None },
        grid: "local".into(),
        stun_servers: Some(vec![]),
    };
    let http = VoiceHttp::of_one_session(reqwest::Client::builder().no_proxy().build().unwrap());
    let sink = Arc::new(Mutex::new(VoiceSink::null()));
    let shared = Arc::new(Shared::new());
    let (_tx, mut rx) = mpsc::unbounded_channel();
    let start = Instant::now();
    for cycle in 1..=2000 {
        // Simulate a level left behind by a sender aborted before its epilogue.
        shared.tx.set_level(0.75);
        let reply = async {
            let (stream, _) = listener.accept().await.unwrap();
            let mut buf = [0u8; 8192];
            loop {
                stream.readable().await.unwrap();
                match stream.try_read(&mut buf) {
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => continue,
                    bytes => {
                        assert!(bytes.unwrap() > 0);
                        break;
                    }
                }
            }
            let mut response = &b"HTTP/1.1 503 Unavailable\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"[..];
            while !response.is_empty() {
                stream.writable().await.unwrap();
                match stream.try_write(response) {
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => continue,
                    sent => {
                        let n = sent.unwrap();
                        assert!(n > 0);
                        response = &response[n..];
                    }
                }
            }
        };
        let outcome = tokio::time::timeout(Duration::from_secs(10), async {
            tokio::join!(
                connect_once(&http, &params, &sink, &shared, &mut rx, OfferOrder::CandidatesFirst),
                reply
            )
            .0
        })
        .await
        .unwrap();
        assert!(matches!(outcome, Outcome::Retry));
        assert_eq!(shared.tx.level(), 0.0);
        tokio::task::yield_now().await;
        if cycle % 250 == 0 {
            eprintln!(
                "{cycle} cycles in {:?}, {} live Tokio tasks",
                start.elapsed(),
                tokio::runtime::Handle::current().metrics().num_alive_tasks()
            );
            crate::transport::assert_idle();
        }
    }
    LOOPBACK_ONLY.store(false, Ordering::Relaxed);
}

#[test]
fn late_connection_still_has_time_to_join_the_channel() {
    let start = Instant::now();
    let late = start + CONNECT_TIMEOUT - Duration::from_millis(100);
    let joined = late + Duration::from_secs(1);
    assert!(!connection_expired(start, None, false, late));
    assert!(connection_expired(start, None, false, joined));
    assert!(!connection_expired(start, Some(late), false, joined));
    assert!(!connection_expired(start, Some(late), true, joined + CONNECT_TIMEOUT));
    assert!(connection_expired(start, Some(late), false, joined + CONNECT_TIMEOUT));
}

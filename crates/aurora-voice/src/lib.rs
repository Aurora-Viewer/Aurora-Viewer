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

//! Second Life voice for Aurora Viewer (WebRTC).
//!
//! Second Life regions announce their voice backend in
//! `SimulatorFeatures["VoiceServerType"]`. For `"webrtc"` regions this crate
//! negotiates a WebRTC peer connection through the region's
//! `ProvisionVoiceAccountRequest` capability (SDP offer/answer), receives the
//! server-mixed Opus audio into an [`aurora_audio::VoiceSink`], tracks the
//! participant list from the "SLData" data channel and sends the listener
//! position on it. The microphone ([`aurora_audio::MicCapture`], attached
//! with [`VoiceSession::set_mic`]) is Opus-encoded and sent while
//! [`VoiceSession::set_transmit`] is on (push-to-talk / toggle are driven by
//! the application); otherwise silence is sent, like a muted track. Vivox
//! regions (proprietary SLVoice daemon) are not supported and report
//! [`VoiceStatus::Unsupported`].
//!
//! The crate takes plain inputs (capability URLs, ids, an HTTP client) and
//! does not depend on the viewer's networking crate.
//!
//! Protocol ported from Firestorm's `indra/newview/llvoicewebrtc.cpp` and
//! `indra/llwebrtc/llwebrtc.cpp`, Copyright (C) Linden Research, Inc. and
//! The Phoenix Firestorm Project, licensed under the GNU originally LGPL 2.1.

mod ice_report;
mod link_stats;
pub mod protocol;
mod receive_gain;
mod session;
mod state;
mod transmit;
mod transport;

use std::sync::{Arc, OnceLock};
use std::thread;
use std::time::{Duration, Instant};

use aurora_audio::{MicCapture, VoiceSink};
use glam::{DVec3, Quat};
use tokio::sync::mpsc;
use uuid::Uuid;

pub use protocol::{ChannelKind, is_webrtc_voice_server};
pub use state::Participant;

use session::{Cmd, Shared};

/// Connection state of a voice session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VoiceStatus {
    /// Negotiating with the voice server.
    Connecting,
    /// Audio is flowing and the session is joined.
    Connected,
    /// The region / channel uses an unsupported voice backend (Vivox).
    Unsupported(String),
    /// The channel is full (HTTP 409 from provisioning); retrying.
    ChannelFull,
    /// Not allowed in this channel (HTTP 401 from provisioning); retrying.
    ChannelLocked,
    /// The peer closed the data channel before the session ended.
    DataChannelClosed,
    /// The viewer could not send the channel join message.
    JoinFailed,
    /// Something failed; the session retries automatically.
    Error(String),
    /// The session was closed.
    Disconnected,
}

/// Everything needed to join a voice channel.
#[derive(Debug, Clone)]
pub struct VoiceConnectParams {
    /// The region's `ProvisionVoiceAccountRequest` capability URL.
    pub provision_cap_url: String,
    /// The region's `VoiceSignalingRequest` capability URL (ICE trickle).
    /// Optional: local candidates are also embedded in the offer SDP.
    pub signaling_cap_url: Option<String>,
    /// Our agent id (never removed from the participant list on "leave").
    pub agent_id: Uuid,
    /// `SimulatorFeatures["VoiceServerType"]` of the region ("" = Vivox).
    pub voice_server_type: String,
    /// Which channel to join.
    pub channel: ChannelKind,
    /// Grid id used to pick STUN servers ("agni" = main grid, "aditi" = beta).
    pub grid: String,
    /// STUN server URLs overriding the grid defaults (e.g. OpenSim's
    /// `SimulatorFeatures` STUN list). `None` = Second Life servers for `grid`.
    pub stun_servers: Option<Vec<String>>,
}

/// A running voice session. Dropping it (or calling
/// [`VoiceSession::disconnect`]) logs out of the channel in the background.
pub struct VoiceSession {
    shared: Arc<Shared>,
    cmd_tx: mpsc::UnboundedSender<Cmd>,
    agent_id: Uuid,
    thread: Option<thread::JoinHandle<()>>,
}

/// A session left ([`VoiceSession::disconnect`]): its thread logs out in the
/// background and ends on its own. Kept until [`Closing::is_finished`], so
/// that a quit in the meantime waits for it too ([`ExitWait::with`]).
#[must_use = "the viewer waits for a session still closing before it exits"]
pub struct Closing {
    shared: Arc<Shared>,
    thread: Option<thread::JoinHandle<()>>,
}

impl Closing {
    /// The session's thread has ended: nothing is left to wait for.
    pub fn is_finished(&self) -> bool {
        self.thread.as_ref().is_none_or(|thread| thread.is_finished())
    }
}

/// What the viewer asks of each of the voice's threads as it starts: its
/// priority. They must be on time every 10 ms, whatever the workers of the
/// textures and of the meshes do.
static THREAD_START: OnceLock<fn()> = OnceLock::new();

/// Set once, before the first session.
pub fn set_thread_start(start: fn()) {
    let _ = THREAD_START.set(start);
}

fn thread_starts() {
    if let Some(start) = THREAD_START.get() {
        start();
    }
}

/// The sessions closed for the viewer's exit, until their threads have ended
/// ([`VoiceSession::close_for_exit`], [`ExitWait::with`]).
#[derive(Default)]
#[must_use = "the viewer waits for the sessions' threads before it exits"]
pub struct ExitWait {
    threads: Vec<thread::JoinHandle<()>>,
}

impl ExitWait {
    /// Adds the sessions left earlier that are still closing: they give up
    /// their logout as the current one does, and are waited for with it.
    /// LLWebRTCVoiceClient::drainConnections shuts down and waits for every
    /// session (`sessionState::for_each(predShutdownSession)`).
    pub fn with(mut self, closing: impl IntoIterator<Item = Closing>) -> Self {
        for mut session in closing {
            session.shared.exiting.store(true, std::sync::atomic::Ordering::Relaxed);
            self.threads.extend(session.thread.take());
        }
        self
    }

    /// Waits up to `timeout`, for all of them together, for the sessions'
    /// threads to end; false if one is still running. Polled every 10 ms,
    /// like LLWebRTCVoiceClient::drainConnections.
    pub fn wait(self, timeout: Duration) -> bool {
        let deadline = Instant::now() + timeout;
        for thread in self.threads {
            while !thread.is_finished() {
                if Instant::now() >= deadline {
                    return false;
                }
                thread::sleep(Duration::from_millis(10));
            }
            let _ = thread.join();
        }
        true
    }
}

/// Largest accepted [`VoiceSession::set_mic_gain`] value.
pub const MAX_MIC_GAIN: f32 = transmit::MAX_MIC_GAIN;

/// `SPEAKING_AUDIO_LEVEL`: [`VoiceSession::own_level`] above which we count
/// as speaking.
pub const SPEAKING_AUDIO_LEVEL: f32 = transmit::SPEAKING_AUDIO_LEVEL;

impl std::fmt::Debug for VoiceSession {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("VoiceSession").field("status", &self.status()).finish()
    }
}

/// The HTTP client of a voice session and the runtime its requests run on.
///
/// A session has a runtime of its own, which ends with it, and the task that
/// drives an HTTP connection belongs to the runtime that opened it. Opened
/// from a session and kept by the client for the next request, a connection
/// would fail under whoever reuses it when that session ends: a poll of the
/// simulator's event queue for one, whose events are then lost (the agent's
/// parcel after a region crossing). The requests of a client other code
/// uses therefore run on a runtime that outlives the sessions.
#[derive(Clone)]
pub struct VoiceHttp {
    client: reqwest::Client,
    runtime: Option<tokio::runtime::Handle>,
    link: Option<tokio::sync::watch::Receiver<bool>>,
}

impl VoiceHttp {
    /// A client other code uses too: the requests run on `runtime`, the one
    /// that code runs on.
    pub fn shared(client: reqwest::Client, runtime: tokio::runtime::Handle) -> VoiceHttp {
        VoiceHttp {
            client,
            runtime: Some(runtime),
            link: None,
        }
    }

    /// A client of one session alone: the requests run on that session's
    /// runtime.
    pub fn of_one_session(client: reqwest::Client) -> VoiceHttp {
        VoiceHttp {
            client,
            runtime: None,
            link: None,
        }
    }

    /// Defer new connections while all simulator circuits are silent.
    pub fn with_connectivity(mut self, interrupted: tokio::sync::watch::Receiver<bool>) -> Self {
        self.link = Some(interrupted);
        self
    }
}

impl VoiceSession {
    /// Starts connecting in the background (dedicated thread with its own
    /// tokio runtime) and returns immediately. Received voice is pushed into
    /// `sink`. Non-WebRTC regions end up in [`VoiceStatus::Unsupported`]
    /// without any network traffic.
    pub fn connect(http: VoiceHttp, params: VoiceConnectParams, sink: VoiceSink) -> VoiceSession {
        // rustls' process-wide crypto provider is ambiguous when several
        // backends are compiled in (ring via webrtc, aws-lc-rs via reqwest);
        // webrtc's DTLS takes its own provider, the other rustls users do
        // not. Install aws-lc-rs unless the application already chose one.
        if rustls::crypto::CryptoProvider::get_default().is_none() {
            let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
        }
        let shared = Arc::new(Shared::new());
        let agent_id = params.agent_id;
        let (cmd_tx, cmd_rx) = mpsc::unbounded_channel();
        let thread_shared = shared.clone();
        let spawned = thread::Builder::new().name("aurora-voice".into()).spawn(move || {
            thread_starts();
            let rt = match tokio::runtime::Builder::new_multi_thread()
                .worker_threads(2)
                .thread_name("aurora-voice-rt")
                .on_thread_start(thread_starts)
                .enable_all()
                .build()
            {
                Ok(rt) => rt,
                Err(e) => {
                    *thread_shared.status.lock() = VoiceStatus::Error(format!("cannot start voice runtime: {e}"));
                    return;
                }
            };
            let active = transport::Active::session();
            rt.block_on(session::run(http, params, sink, thread_shared, cmd_rx));
            rt.shutdown_timeout(std::time::Duration::from_secs(2));
            drop(active);
            transport::summary();
        });
        let thread = match spawned {
            Ok(thread) => Some(thread),
            Err(e) => {
                *shared.status.lock() = VoiceStatus::Error(format!("cannot start voice thread: {e}"));
                None
            }
        };
        VoiceSession {
            shared,
            cmd_tx,
            agent_id,
            thread,
        }
    }

    /// Current connection status.
    pub fn status(&self) -> VoiceStatus {
        self.shared.status.lock().clone()
    }

    /// Participants of the channel, sorted by agent id. Positions are not
    /// part of the voice protocol: use the avatar positions from the world.
    /// Our own entry carries the local [`VoiceSession::own_level`] and
    /// speaking state (`predUpdateOwnVolume`).
    pub fn participants(&self) -> Vec<Participant> {
        let mut list = self.shared.participants.lock().list();
        let level = self.own_level();
        for p in list.iter_mut().filter(|p| p.agent_id == self.agent_id) {
            p.level = level;
            p.speaking = level > SPEAKING_AUDIO_LEVEL;
        }
        list
    }

    /// Attaches the microphone to send (`None` detaches it: silence is sent).
    /// It can be changed at any time, also before the session connects, and
    /// is kept across reconnections. The session reads (drains) the capture
    /// even while not transmitting, so it must be the capture's only reader.
    pub fn set_mic(&self, mic: Option<MicCapture>) {
        *self.shared.tx.mic.lock() = mic;
    }

    /// Whether a microphone is attached ([`VoiceSession::set_mic`]).
    pub fn has_mic(&self) -> bool {
        self.shared.tx.mic.lock().is_some()
    }

    /// Starts / stops transmitting the microphone (push-to-talk or toggle,
    /// driven by the application; off by default). When off, the track sends
    /// silence frames exactly like libwebrtc's muted track; switching ramps
    /// the gain over 20 ms to avoid clicks.
    pub fn set_transmit(&self, on: bool) {
        self.shared.tx.set_transmit(on);
    }

    /// Whether the microphone is being transmitted.
    pub fn is_transmitting(&self) -> bool {
        self.shared.tx.transmit()
    }

    /// Microphone gain applied to the sent voice (linear, clamped to
    /// 0..=[`MAX_MIC_GAIN`], default 1): Firestorm's `AudioLevelMic`
    /// (`setMicGain`). It multiplies [`MicCapture::set_gain`].
    pub fn set_mic_gain(&self, gain: f32) {
        self.shared.tx.set_gain(gain);
    }

    /// The microphone gain.
    pub fn mic_gain(&self) -> f32 {
        self.shared.tx.gain()
    }

    /// Our own speaking level, 0..1, smoothed over 300 ms, on Firestorm's
    /// participant scale (about 0.6 for a loud voice); 0 while not
    /// transmitting or not connected. For the "I'm speaking" indicator.
    pub fn own_level(&self) -> f32 {
        self.shared.tx.level()
    }

    /// `true` while [`VoiceSession::own_level`] is above
    /// [`SPEAKING_AUDIO_LEVEL`].
    pub fn own_speaking(&self) -> bool {
        self.own_level() > SPEAKING_AUDIO_LEVEL
    }

    /// Whether this spatial connection is to the agent's own region, the
    /// primary one (true from the start). Only the primary connection
    /// carries our voice: a neighbour region's is joined listen-only, so
    /// that nobody hears us twice. A change is told to the server with the
    /// join message again (`{"j":{"p":true}}` or `{"j":{}}`) at the next
    /// update, as LLVoiceWebRTCConnection::connectionStateMachine
    /// (VOICE_STATE_SESSION_UP) calls sendJoin when `mPrimary` changes; the
    /// server passes it to the other participants. The application keeps
    /// the microphone on the primary connection alone
    /// (LLVoiceWebRTCSpatialConnection::setMuteMic). Unused on a call.
    pub fn set_primary(&self, primary: bool) {
        self.shared.primary.store(primary, std::sync::atomic::Ordering::Relaxed);
    }

    /// Whether the connection is the primary one ([`VoiceSession::set_primary`]).
    pub fn is_primary(&self) -> bool {
        self.shared.primary.load(std::sync::atomic::Ordering::Relaxed)
    }

    /// Updates the spatial coordinates (global metres; rotations in the
    /// region frame). `avatar_pos` is the avatar's head: its position raised
    /// by 1 m, which the caller adds (LLWebRTCVoiceClient::updatePosition
    /// adds it once, and its "avatar" ear starts from that raised position);
    /// `listener_*` is the "ear": the camera,
    /// the avatar, or a mix, according to the user's ear-location setting.
    /// Updates are sent at most every 100 ms and only when they changed
    /// (moves > 10 cm, avatar turns > 4 degrees; listener turns have no angle
    /// threshold); the listener is kept within 50 m of the avatar.
    pub fn set_position(&self, avatar_pos: DVec3, avatar_rot: Quat, listener_pos: DVec3, listener_rot: Quat) {
        self.shared
            .spatial
            .lock()
            .update(avatar_pos, avatar_rot, listener_pos, listener_rot);
    }

    /// Sets a participant's volume (0..=1, 0.5 = default) for this viewer.
    pub fn set_user_volume(&self, id: Uuid, volume: f32) {
        let volume = if volume.is_finite() { volume.clamp(0.0, 1.0) } else { 0.5 };
        self.shared.prefs.lock().volumes.insert(id, volume);
        let _ = self.cmd_tx.send(Cmd::Data(protocol::user_gain_message(id, volume)));
    }

    /// The viewer's own volume on everything received (0..=1, 0.5 = as
    /// sent, 1 = 200 %), for a private call's channel, where the server
    /// ignores [`VoiceSession::set_user_volume`] and the received track
    /// carries the other resident's voice alone (see `receive_gain`). Keep it
    /// at 0.5 on a channel that mixes several voices. Kept across
    /// reconnections; changes ramp over 20 ms.
    pub fn set_receive_volume(&self, volume: f32) {
        self.shared.rx_gain.set_volume(volume);
    }

    /// Mutes / unmutes a participant for this viewer (mute list).
    pub fn set_user_mute(&self, id: Uuid, mute: bool) {
        {
            let mut prefs = self.shared.prefs.lock();
            if mute {
                prefs.mutes.insert(id);
            } else {
                prefs.mutes.remove(&id);
            }
        }
        let _ = self.cmd_tx.send(Cmd::Data(protocol::user_mute_message(id, mute)));
    }

    /// Leaves the channel (logout + close happen in the background). The
    /// viewer keeps what is returned while the session closes, to wait for
    /// it if it quits meanwhile.
    pub fn disconnect(mut self) -> Closing {
        Closing {
            shared: self.shared.clone(),
            thread: self.thread.take(),
        }
    }

    /// Leaves the channel because the viewer is quitting: the connection is
    /// closed without the logout request, and the viewer waits on the
    /// returned [`ExitWait`] before it exits, as
    /// LLWebRTCVoiceClient::terminate (indra/newview/llvoicewebrtc.cpp)
    /// drains the connections. A thread still running when the process
    /// exits can abort it on Linux: the exit frees the TLS library's random
    /// generator, which a new connection then finds gone.
    pub fn close_for_exit(mut self) -> ExitWait {
        self.shared.exiting.store(true, std::sync::atomic::Ordering::Relaxed);
        ExitWait {
            threads: self.thread.take().into_iter().collect(),
        }
    }
}

impl Drop for VoiceSession {
    /// The microphone leaves the session at once: the logout that follows
    /// can take up to its timeout, and the audio task sends until the peer
    /// connection closes after it. From the next poll (10 ms) the channel
    /// gets the muted track's silence, and the capture is free for the
    /// session that replaces this one (it must have a single reader).
    fn drop(&mut self) {
        self.shared.tx.set_transmit(false);
        *self.shared.tx.mic.lock() = None;
        let _ = self.cmd_tx.send(Cmd::Shutdown);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    fn params(server_type: &str) -> VoiceConnectParams {
        VoiceConnectParams {
            // Never contacted: Vivox regions stop before any request.
            provision_cap_url: "http://127.0.0.1:9/cap/provision".into(),
            signaling_cap_url: None,
            agent_id: Uuid::from_u128(7),
            voice_server_type: server_type.into(),
            channel: ChannelKind::Local { parcel_local_id: None },
            grid: "agni".into(),
            stun_servers: None,
        }
    }

    #[test]
    fn vivox_regions_are_reported_unsupported() {
        for kind in ["vivox", ""] {
            let s = VoiceSession::connect(VoiceHttp::of_one_session(reqwest::Client::new()), params(kind), VoiceSink::null());
            let deadline = Instant::now() + Duration::from_secs(5);
            loop {
                if let VoiceStatus::Unsupported(msg) = s.status() {
                    assert_eq!(msg, "Vivox regions not supported");
                    break;
                }
                assert!(Instant::now() < deadline, "{:?}", s.status());
                std::thread::sleep(Duration::from_millis(10));
            }
            assert!(s.participants().is_empty());
            // left, the session's thread ends on its own
            let closing = s.disconnect();
            let deadline = Instant::now() + Duration::from_secs(5);
            while !closing.is_finished() {
                assert!(Instant::now() < deadline, "the session's thread did not end");
                std::thread::sleep(Duration::from_millis(10));
            }
        }
    }

    #[test]
    fn user_prefs_are_recorded() {
        let s = VoiceSession::connect(
            VoiceHttp::of_one_session(reqwest::Client::new()),
            params("vivox"),
            VoiceSink::null(),
        );
        let id = Uuid::from_u128(9);
        s.set_user_volume(id, 2.0);
        s.set_user_mute(id, true);
        {
            let prefs = s.shared.prefs.lock();
            assert_eq!(prefs.volumes.get(&id), Some(&1.0));
            assert!(prefs.mutes.contains(&id));
        }
        s.set_user_mute(id, false);
        assert!(!s.shared.prefs.lock().mutes.contains(&id));
    }

    #[test]
    fn transmit_controls() {
        let s = VoiceSession::connect(
            VoiceHttp::of_one_session(reqwest::Client::new()),
            params("vivox"),
            VoiceSink::null(),
        );
        assert!(!s.is_transmitting());
        assert_eq!(s.mic_gain(), 1.0);
        s.set_mic_gain(3.0);
        assert_eq!(s.mic_gain(), 3.0);
        s.set_mic_gain(100.0);
        assert_eq!(s.mic_gain(), MAX_MIC_GAIN);
        s.set_transmit(true);
        assert!(s.is_transmitting());
        let (_feed, mic) = aurora_audio::MicCapture::virtual_input();
        s.set_mic(Some(mic));
        assert!(s.shared.tx.mic.lock().is_some());
        s.set_mic(None);
        assert_eq!(s.own_level(), 0.0);
        assert!(!s.own_speaking());

        // Our own participant entry reflects the local level.
        let me = Uuid::from_u128(7);
        let msg = format!(r#"{{"{me}":{{"j":{{"p":true}},"p":10}}}}"#);
        let updates = protocol::parse_data_message(&msg).unwrap();
        s.shared
            .participants
            .lock()
            .apply(&updates, &state::LocalPrefs::default(), true, true, me);
        s.shared.tx.set_level(0.5);
        let p = &s.participants()[0];
        assert_eq!(p.agent_id, me);
        assert_eq!(p.level, 0.5);
        assert!(p.speaking);
    }

    /// Leaving a channel (a drop) stops the microphone before the logout.
    #[test]
    fn a_dropped_session_lets_go_of_the_microphone() {
        let s = VoiceSession::connect(
            VoiceHttp::of_one_session(reqwest::Client::new()),
            params("vivox"),
            VoiceSink::null(),
        );
        let (_feed, mic) = aurora_audio::MicCapture::virtual_input();
        s.set_mic(Some(mic));
        s.set_transmit(true);
        let shared = s.shared.clone();
        drop(s);
        assert!(!shared.tx.transmit());
        assert!(shared.tx.mic.lock().is_none());
    }
}

// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   llmath/llcoordframe.cpp, llmath/llcoordframe.h,
//   newview/llviewermessage.cpp, newview/llviewerparcelmgr.cpp,
//   newview/llviewerparcelmgr.h, newview/llvoiceclient.cpp,
//   newview/llvoiceclient.h, newview/llvoicewebrtc.cpp,
//   newview/llvoicewebrtc.h, llwebrtc/llwebrtc.cpp, newview/llworld.cpp,
//   newview/llworld.h
//     Copyright (C) 2010-2023, Linden Research, Inc.
//     originally LGPL 2.1 only
//     with changes by PanteraPolnocy (FS:PP, only the agent's region)
//     with changes by Hecklezz (FS:TJ, STUN servers of an OpenSim region)
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Voice chat glue: one WebRTC session for the agent's region / parcel
//! channel (LLVoiceWebRTC spatial channel) or, during a call, for the call's
//! "multiagent" channel (startAdHocSession); the microphone capture and
//! push-to-talk. Vivox regions are not supported (proprietary daemon).
//!
//! On the region-wide channel, the neighbouring regions within 100 m are
//! joined too, listen-only, so that nearby voice carries across a region
//! border (LLWebRTCVoiceClient::updateNeighboringRegions and
//! estateSessionState::processConnectionStates, indra/newview/llvoicewebrtc.cpp,
//! originally LGPL 2.1). Our voice goes to our own region's server alone; a
//! crossing turns the neighbour's connection into the primary one, without
//! connecting again.

use crate::world::calls::{CallChannel, CallMember, ChannelStatus};
use aurora_audio::{AudioEngine, MicCapture, OVERDRIVEN_POWER_LEVEL};
use aurora_net::parcel_flags;
use aurora_voice::{ChannelKind, VoiceConnectParams, VoiceHttp, VoiceSession, VoiceStatus};
use glam::{DVec3, Quat};
use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};
use uuid::Uuid;

/// Channel the session is joined to.
#[derive(Debug, Clone, PartialEq)]
enum ChannelKey {
    Local {
        region: u64,
        /// None = estate (region-wide) channel.
        parcel: Option<i32>,
    },
    /// A call's channel (its id): the spatial channel is left meanwhile
    /// (LLWebRTCVoiceClient::leaveChannel before startAdHocSession).
    Call(String),
}

/// What the app knows this frame.
pub struct VoiceInputs<'a> {
    pub enabled: bool,
    pub in_world: bool,
    /// Offline demo: microphone only, no voice server.
    pub offline: bool,
    /// Preferences open on "Sound and voice": keep the microphone open for the meter.
    pub tuning: bool,
    pub engine: Option<&'a AudioEngine>,
    pub http: &'a VoiceHttp,
    pub agent_id: Uuid,
    /// Grid id for the STUN servers ("agni" / "aditi").
    pub grid: &'a str,
    /// The only STUN servers of another grid, those the agent's region
    /// names, none when it names none; None on Second Life, whose own are
    /// asked (getConnectionOptions, Firestorm,
    /// indra/newview/llvoicewebrtc.cpp).
    pub stun_servers: Option<&'a [String]>,
    pub region: Option<u64>,
    /// Current region permissions, unknown until its handshake arrives.
    pub region_flags: Option<u32>,
    pub caps: Option<&'a HashMap<String, String>>,
    /// SimulatorFeatures VoiceServerType ("" until known).
    pub voice_server: &'a str,
    pub parcel: Option<&'a aurora_net::ParcelInfo>,
    pub input_device: &'a str,
    pub mic_gain: f32,
    pub processing: aurora_audio::MicProcessing,
    pub ear: crate::settings::VoiceEar,
    pub transmit: bool,
    /// Close the microphone while muted (StopMicCaptureWhenMuted; [`MicGate`]).
    pub stop_mic_when_muted: bool,
    /// Global positions (metres) and rotations of the avatar and the camera.
    pub avatar: (DVec3, Quat),
    pub listener: (DVec3, Quat),
    /// Whether these two positions are places in the agent's region
    /// (`World::agent_placed`): false between a teleport's change of region
    /// and its arrival, while they are still those of the region left
    /// ([`held_place`]).
    pub placed: bool,
    /// The channel of the call in progress, joined instead of the spatial one.
    pub call: Option<&'a CallChannel>,
    /// The regions the viewer is connected to, the agent's included: the
    /// neighbours whose voice is heard across a border.
    pub regions: &'a [VoiceRegion<'a>],
    /// Preferences › Network and cache › "Only the region I am in" (the
    /// Legacy Viewer's FSDisableNeighbourRegionConnections): no neighbour's
    /// voice either.
    pub no_neighbour_regions: bool,
    /// The agent's position belongs to its main region: false from a
    /// crossing's or a teleport's region change until AgentMovementComplete,
    /// while the position is still the one in the region left
    /// (`World::movement_complete`).
    pub arrived: bool,
}

/// A region the viewer is connected to, for its voice channel.
#[derive(Debug, Clone, Copy)]
pub struct VoiceRegion<'a> {
    pub handle: u64,
    /// Width and depth, metres.
    pub size: (u32, u32),
    pub caps: &'a HashMap<String, String>,
    /// SimulatorFeatures VoiceServerType ("" until known).
    pub voice_server: &'a str,
    /// As `VoiceInputs::stun_servers`, for this region: its voice server may
    /// be reached through others than the agent's region names. (Firestorm
    /// asks those of the agent's region for a neighbour too.)
    pub stun_servers: Option<&'a [String]>,
}

/// The channel to be on ([`Voice::wanted`]): its key, its kind and the
/// region's provisioning and signalling capabilities; None to keep the
/// current call; or why there is none.
type Wanted = Result<Option<(ChannelKey, ChannelKind, String, Option<String>)>, String>;

/// One connection to a voice channel, with the mutes and volumes sent to it.
struct Link {
    session: VoiceSession,
    /// Participants muted for us on this connection (block list).
    muted: HashSet<Uuid>,
    /// Volumes sent to this connection, per resident.
    volumes: HashMap<Uuid, f32>,
    /// The STUN servers it was given (`VoiceConnectParams::stun_servers`).
    stun_servers: Option<Vec<String>>,
}

impl Link {
    fn new(session: VoiceSession, stun_servers: Option<&[String]>) -> Self {
        Self {
            session,
            stun_servers: stun_servers.map(<[String]>::to_vec),
            muted: HashSet::new(),
            volumes: HashMap::new(),
        }
    }

    fn connected(&self) -> bool {
        matches!(self.session.status(), VoiceStatus::Connected)
    }

    /// Its region names other STUN servers now, and it is not connected: it
    /// would try again with the old ones only. Firestorm reads the list at
    /// each attempt (getConnectionOptions); a connection that works stays.
    fn outdated(&self, stun_servers: Option<&[String]>) -> bool {
        self.stun_servers.as_deref() != stun_servers && !self.connected()
    }
}

/// Connection light shown in the top bar.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum VoiceLight {
    /// Voice turned off by the user.
    #[default]
    Off,
    Connecting,
    Connected,
    /// Not connected (no voice here, error, offline).
    Down,
}

#[derive(Default)]
pub struct Voice {
    pub light: VoiceLight,
    /// The primary connection: the one our voice goes to.
    session: Option<(ChannelKey, Link)>,
    /// The neighbouring regions' region-wide channels, listen-only, by
    /// region handle; only while `session` is on a region-wide channel.
    neighbours: HashMap<u64, Link>,
    /// The sessions left that are still logging out: a quit waits for them
    /// too (`close_for_exit`).
    closing: Vec<aurora_voice::Closing>,
    mic: Option<MicCapture>,
    mic_device: String,
    /// Whether the open microphone captures or is held closed.
    mic_gate: MicGate,
    /// Status line for the UI.
    pub status: String,
    pub connected: bool,
    /// Our speaking level (0..1) and the microphone meter (0..1).
    pub own_level: f32,
    pub mic_meter: f32,
    /// Raw microphone level (Firestorm scale, 0..1) while it is open.
    pub mic_level: f32,
    /// The viewer's own volume on the received voice given to the current
    /// session; `None` = never set (0.5, heard as sent).
    receive_volume: Option<f32>,
    /// The avatar's and the camera's last global positions that were places
    /// in the agent's region ([`held_place`]).
    last_place: Option<(DVec3, DVec3)>,
}

impl Voice {
    /// Drop capture and the transport; update reconnects to the wanted channel.
    pub fn restart(&mut self) {
        self.leave();
        self.mic = None;
        self.receive_volume = None;
        self.connected = false;
        self.own_level = 0.0;
        self.status.clear();
    }
    /// Leaves the current session, if any: its thread logs out in the
    /// background (the drop detaches the microphone at once), and is kept
    /// while it does, for a quit in the meantime.
    fn leave(&mut self) -> bool {
        self.leave_neighbours();
        self.leave_primary()
    }

    /// Leaves the primary connection alone: the neighbours' go on.
    fn leave_primary(&mut self) -> bool {
        self.closing.retain(|session| !session.is_finished());
        let Some((_, link)) = self.session.take() else { return false };
        self.closing.push(link.session.disconnect());
        true
    }

    /// Before the primary connection joins `key`: leaves the old one and,
    /// for another channel, the neighbours'. The same channel joined afresh
    /// with other STUN servers keeps the neighbours that work.
    fn make_room(&mut self, key: &ChannelKey) {
        if self.session.as_ref().is_some_and(|(current, _)| current == key) {
            self.leave_primary();
        } else {
            self.leave();
        }
    }

    /// Leaves every neighbouring region's channel.
    fn leave_neighbours(&mut self) {
        for (_, link) in self.neighbours.drain() {
            log::info!("voice: leaving neighbour region");
            self.closing.push(link.session.disconnect());
        }
    }

    /// A crossing onto a neighbour whose channel is already joined: that
    /// connection becomes the primary one and takes the microphone, the old
    /// region's becomes a neighbour's, listen-only; nothing reconnects
    /// (LLVoiceWebRTCConnection::connectionStateMachine, VOICE_STATE_SESSION_UP,
    /// and LLVoiceWebRTCSpatialConnection::setMuteMic). False when `key` is
    /// not such a crossing.
    fn promote(&mut self, key: &ChannelKey) -> bool {
        let Some((old_region, region)) = crossing(self.session.as_ref().map(|(k, _)| k), key) else {
            return false;
        };
        let Some(new) = self.neighbours.remove(&region) else { return false };
        if let Some((_, old)) = self.session.take() {
            old.session.set_transmit(false);
            old.session.set_mic(None);
            old.session.set_primary(false);
            self.neighbours.insert(old_region, old);
        }
        new.session.set_primary(true);
        new.session.set_mic(self.mic.clone());
        log::info!("voice: promoted a neighbouring region to primary");
        self.session = Some((key.clone(), new));
        self.receive_volume = None;
        true
    }

    /// The primary connection is on the channel `key`, and not to be joined
    /// afresh ([`Link::outdated`]).
    fn joined(&self, key: &ChannelKey, stun_servers: Option<&[String]>) -> bool {
        self.session
            .as_ref()
            .is_some_and(|(k, link)| k == key && !link.outdated(stun_servers))
    }

    /// Joins the neighbouring regions' channels within 100 m and leaves the
    /// others; none off the region-wide channel
    /// (estateSessionState::processConnectionStates).
    fn update_neighbours(&mut self, v: &VoiceInputs, engine: &AudioEngine) {
        let Some(wanted) = wanted_neighbours(self.session.as_ref().map(|(k, _)| k), v) else {
            return;
        };
        for handle in self.neighbours_to_leave(&wanted, v.regions) {
            if let Some(link) = self.neighbours.remove(&handle) {
                log::info!("voice: leaving neighbour region");
                self.closing.push(link.session.disconnect());
            }
        }
        for r in v.regions {
            if !wanted.contains(&r.handle) || self.neighbours.contains_key(&r.handle) {
                continue;
            }
            let Some(params) = neighbour_params(r, v) else {
                continue;
            };
            log::info!("voice: joining neighbour region (listen-only)");
            let session = VoiceSession::connect(v.http.clone(), params, engine.voice_sink());
            session.set_primary(false);
            self.neighbours.insert(r.handle, Link::new(session, r.stun_servers));
        }
    }

    /// The neighbours' channels to leave: those no longer `wanted`, and the
    /// outdated ones, joined afresh.
    fn neighbours_to_leave(&self, wanted: &HashSet<u64>, regions: &[VoiceRegion]) -> Vec<u64> {
        let outdated = |handle: u64, link: &Link| regions.iter().any(|r| r.handle == handle && link.outdated(r.stun_servers));
        self.neighbours
            .iter()
            .filter(|&(h, link)| !wanted.contains(h) || outdated(*h, link))
            .map(|(h, _)| *h)
            .collect()
    }

    /// The primary connection, then the neighbours'.
    fn links(&self) -> impl Iterator<Item = &Link> {
        self.session.iter().map(|(_, link)| link).chain(self.neighbours.values())
    }

    /// The participants of every connection, each listed once.
    fn participants(&self) -> Vec<aurora_voice::Participant> {
        merge_participants(self.links().map(|link| link.session.participants()))
    }

    /// The viewer quits: the session closes without its logout, the ones
    /// left moments ago give theirs up, and the microphone stops; the app
    /// waits on the returned handle before the process exits
    /// (aurora_voice::VoiceSession::close_for_exit, ExitWait::with).
    pub fn close_for_exit(&mut self) -> aurora_voice::ExitWait {
        self.mic = None;
        self.connected = false;
        // the neighbours' channels give up their logout too (ExitWait::with)
        for (_, link) in self.neighbours.drain() {
            self.closing.push(link.session.disconnect());
        }
        let current = self.session.take().map(|(_, link)| link.session.close_for_exit());
        current.unwrap_or_default().with(self.closing.drain(..))
    }
    /// A channel to join, None to keep the current one as it is (a call, or
    /// any channel until a teleport's arrival), or why to leave.
    fn wanted(v: &VoiceInputs, current: Option<&ChannelKey>) -> Wanted {
        if !v.enabled {
            return Err(aurora_i18n::tr!("common-voice-disabled").into());
        }
        // Voice (WebRTC) cannot go through the proxy of Preferences › Network
        // › Proxy and shows the real address to the voice servers and the
        // other speakers: off while a proxy is on, unless the user allowed
        // direct voice after its warning. Stricter than the Legacy Viewer,
        // whose voice always connects directly (llvoicewebrtc.cpp has no
        // proxy).
        if !aurora_proxy::rule().voice_allowed() {
            return Err(aurora_i18n::tr!("voice-off-proxy").into());
        }
        if !v.in_world {
            return Err(String::new());
        }
        if v.offline {
            return Err(aurora_i18n::tr!("voice-demo-mode-no-voice-server-the-microphone-drives-the").into());
        }
        if v.engine.is_none() {
            return Err(aurora_i18n::tr!("voice-no-audio-output").into());
        }
        Self::connection(v, current)
    }

    /// Region data is needed to join, not to maintain a non-spatial call.
    fn connection(v: &VoiceInputs, current: Option<&ChannelKey>) -> Wanted {
        // LLWebRTCVoiceClient::voiceConnectionCoro (indra/newview/llvoicewebrtc.cpp)
        // changes regional channels only in spatial voice. During a teleport,
        // region/caps/backend can disappear before the destination is ready;
        // leaving here logs out of the independent call on both ends.
        if let Some(ChannelKey::Call(id)) = current
            && v.call.is_some_and(|call| call.id == *id)
        {
            return Ok(None);
        }
        // Until a teleport's arrival the agent is still in the region left
        // ([`held_place`]): its channel and its neighbours' stay as they
        // are. LLVoiceWebRTCConnection::connectionStateMachine
        // (VOICE_STATE_SESSION_UP) compares each connection's region with
        // the agent's, which process_agent_movement_complete alone changes
        // at a teleport: sendJoin, primary or not, leaves in the same pass
        // of voiceConnectionCoro as the place arrived at, never before it.
        if !v.placed && current.is_some() {
            return Ok(None);
        }
        let region = v.region.ok_or_else(String::new)?;
        let caps = v.caps.ok_or_else(|| aurora_i18n::tr!("voice-waiting-for-region").to_owned())?;
        let provision = caps
            .get("ProvisionVoiceAccountRequest")
            .cloned()
            .ok_or_else(|| aurora_i18n::tr!("voice-voice-unavailable-in-this-region").to_owned())?;
        if v.voice_server.is_empty() {
            return Err(aurora_i18n::tr!("voice-waiting-for-region").into());
        }
        if !aurora_voice::is_webrtc_voice_server(v.voice_server) {
            return Err(aurora_i18n::tr!("voice-vivox-region-voice-is-not-supported").into());
        }
        let signaling = caps.get("VoiceSignalingRequest").cloned();
        let (key, channel) = match Self::channel(region, v.region_flags, v.parcel, v.call) {
            Ok(found) => found,
            Err(why) => region_wide_until_parcel(current, region, v).ok_or(why)?,
        };
        Ok(Some((key, channel, provision, signaling)))
    }

    /// A region entered before its parcel is known
    /// ([`region_wide_until_parcel`]): its region-wide channel goes on only
    /// when it is already joined, as the neighbour's connection that the
    /// crossing promotes. A region whose channel would have to be joined
    /// afresh (a teleport, "Only the region I am in") waits for its parcel
    /// first, as a first join does.
    fn through_crossing(&mut self, wanted: Wanted, current: Option<&ChannelKey>, parcel_known: bool) -> Wanted {
        let wait = matches!(
            &wanted,
            Ok(Some((key @ ChannelKey::Local { .. }, ..)))
                if !parcel_known && current != Some(key) && !self.promote(key)
        );
        if wait {
            Err(aurora_i18n::tr!("voice-waiting-for-parcel").into())
        } else {
            wanted
        }
    }

    /// LLWebRTCVoiceClient::voiceConnectionCoro (indra/newview/llvoicewebrtc.cpp):
    /// spatial voice needs both region and parcel permission; calls are independent.
    fn channel(
        region: u64,
        region_flags: Option<u32>,
        parcel: Option<&aurora_net::ParcelInfo>,
        call: Option<&CallChannel>,
    ) -> Result<(ChannelKey, ChannelKind), String> {
        if let Some(call) = call {
            let kind = ChannelKind::Multiagent {
                channel_id: call.id.clone(),
                credentials: call.credentials.clone(),
            };
            return Ok((ChannelKey::Call(call.id.clone()), kind));
        }
        if let Some(why) = spatial_voice_denied(region_flags, parcel) {
            return Err(why);
        }
        region_flags.ok_or_else(|| aurora_i18n::tr!("voice-waiting-for-region").to_owned())?;
        let parcel = parcel.ok_or_else(|| aurora_i18n::tr!("voice-waiting-for-parcel").to_owned())?;
        let parcel_id = (parcel.flags & parcel_flags::USE_ESTATE_VOICE_CHAN == 0).then_some(parcel.local_id);
        Ok((
            ChannelKey::Local { region, parcel: parcel_id },
            ChannelKind::Local {
                parcel_local_id: parcel_id,
            },
        ))
    }

    /// Apply a native-window microphone override without waiting for a frame.
    pub fn set_transmit(&self, transmit: bool) {
        if let Some((_, link)) = &self.session {
            link.session.set_transmit(transmit && self.mic.is_some());
        }
        // a paused microphone reopens now, not at the next frame ([`MicGate`])
        if transmit
            && self.connected
            && let Some(m) = &self.mic
        {
            m.set_paused(false);
        }
    }

    /// The microphone: open while voice is on in world, or for the settings
    /// meter. `open` never waits for the audio system
    /// ([`MicCapture::open_with`]): the handle is there at once, delivers
    /// nothing while its device is missing (we are heard by nobody, and
    /// still hear the others), and takes it by itself when it comes.
    fn update_mic(&mut self, v: &VoiceInputs, open: fn(Option<String>, bool) -> MicCapture) {
        let want_mic = v.enabled && (v.in_world || v.tuning);
        // with "Better in-world audio", the device itself is closed while
        // muted; this frame's connection state is last frame's
        let capturing = self.mic_gate.update(
            Instant::now(),
            capture_wanted(v.stop_mic_when_muted, v.tuning, v.transmit, self.connected || v.offline),
        );
        if want_mic && self.mic.is_none() {
            self.mic = Some(open(non_empty(v.input_device), !capturing));
            self.mic_device = v.input_device.to_owned();
        } else if !want_mic && self.mic.is_some() {
            // closing it removes Windows' "microphone in use" indicator
            self.mic = None;
            self.mic_gate = MicGate::default();
            if let Some((_, link)) = &self.session {
                link.session.set_mic(None);
            }
        }
        if let Some(m) = &self.mic {
            m.set_paused(!capturing);
            if self.mic_device != v.input_device {
                m.set_device(non_empty(v.input_device));
                self.mic_device = v.input_device.to_owned();
            }
            // one gain only (they multiply): on the capture, so the meter shows it
            m.set_gain(v.mic_gain);
            m.set_processing(v.processing, v.engine.map(AudioEngine::echo_reference));
            m.report_unanswered();
            self.mic_level = m.level();
            self.mic_meter = (m.level() / OVERDRIVEN_POWER_LEVEL).clamp(0.0, 1.0);
        } else {
            self.mic_meter = 0.0;
            self.mic_level = 0.0;
        }
    }

    pub fn update(&mut self, mut v: VoiceInputs) {
        self.closing.retain(|session| !session.is_finished());
        // until a teleport's arrival, voice stays where the agent was: for
        // the neighbours joined as for the positions sent
        (v.avatar.0, v.listener.0) = held_place(&mut self.last_place, v.placed, v.avatar.0, v.listener.0);
        self.update_mic(&v, MicCapture::open_with);

        // session for the current channel
        let current = self.session.as_ref().map(|(key, _)| key.clone());
        let outdated = self.session.as_ref().is_some_and(|(_, link)| link.outdated(v.stun_servers));
        // (a call to join afresh is asked for as one not joined yet)
        let kept = current.as_ref().filter(|key| !rejoin_call(key, outdated, &v));
        let wanted = Self::wanted(&v, kept);
        match self.through_crossing(wanted, current.as_ref(), v.parcel.is_some()) {
            Ok(Some((key, channel, provision, signaling))) => {
                // (asked of the session itself: a crossing just promoted it)
                if !self.joined(&key, v.stun_servers) && !self.promote(&key) {
                    // changing channel: leave the old one first (the drop
                    // detaches the microphone at once, then logs out)
                    self.make_room(&key);
                    if let Some(engine) = v.engine {
                        match &key {
                            ChannelKey::Local { .. } => log::info!("voice: joining local channel"),
                            ChannelKey::Call(_) => log::info!("voice: joining the call's channel"),
                        }
                        let params = VoiceConnectParams {
                            provision_cap_url: provision,
                            signaling_cap_url: signaling,
                            agent_id: v.agent_id,
                            voice_server_type: v.voice_server.to_owned(),
                            channel,
                            grid: v.grid.to_owned(),
                            stun_servers: v.stun_servers.map(<[String]>::to_vec),
                        };
                        let s = VoiceSession::connect(v.http.clone(), params, engine.voice_sink());
                        s.set_mic(self.mic.clone());
                        self.session = Some((key, Link::new(s, v.stun_servers)));
                        self.receive_volume = None;
                    }
                }
                if let Some(engine) = v.engine {
                    self.update_neighbours(&v, engine);
                }
            }
            Ok(None) => {}
            Err(why) => {
                if self.leave() {
                    log::info!("voice: leaving ({why})");
                }
                self.light = if v.enabled { VoiceLight::Down } else { VoiceLight::Off };
                self.status = if why.is_empty() {
                    aurora_i18n::tr!("common-offline").into()
                } else {
                    why
                };
                self.connected = false;
                self.own_level = 0.0;
                return;
            }
        }
        let Some((_, link)) = &self.session else {
            return;
        };
        let s = &link.session;
        s.set_transmit(v.transmit && self.mic.is_some());
        let (avatar, listener) = listening_positions(v.avatar, v.listener, v.ear);
        // every connection hears from where we stand (sessionState::sendData)
        for link in self.links() {
            link.session.set_position(avatar.0, avatar.1, listener.0, listener.1);
        }
        let status = s.status();
        self.connected = matches!(status, VoiceStatus::Connected);
        self.light = match status {
            VoiceStatus::Connecting => VoiceLight::Connecting,
            VoiceStatus::Connected => VoiceLight::Connected,
            _ => VoiceLight::Down,
        };
        self.own_level = s.own_level();
        self.status = match status {
            VoiceStatus::Connecting => aurora_i18n::tr!("common-connecting-to-voice").into(),
            VoiceStatus::Connected => aurora_i18n::tr!("common-voice-connected").into(),
            VoiceStatus::Unsupported(m) => aurora_i18n::tr!("voice-voice-not-supported", m = m.to_string()),
            VoiceStatus::ChannelFull => aurora_i18n::tr!("voice-voice-channel-full").into(),
            VoiceStatus::ChannelLocked => aurora_i18n::tr!("voice-voice-channel-locked").into(),
            VoiceStatus::DataChannelClosed => aurora_i18n::tr!("voice-data-channel-closed").into(),
            VoiceStatus::JoinFailed => aurora_i18n::tr!("voice-join-failed").into(),
            VoiceStatus::Error(e) => aurora_i18n::tr!("voice-voice-error", e = e.to_string()),
            VoiceStatus::Disconnected => aurora_i18n::tr!("voice-voice-disconnected").into(),
        };
    }

    /// The moderator mute of each participant of the nearby channel
    /// (LLWebRTCVoiceClient::getIsModeratorMuted), us included; None off
    /// the nearby channel or before it connects.
    pub fn nearby_moderation(&self) -> Option<HashMap<Uuid, bool>> {
        let (ChannelKey::Local { .. }, _) = self.session.as_ref()? else {
            return None;
        };
        self.connected
            .then(|| self.participants().into_iter().map(|p| (p.agent_id, p.moderator_muted)).collect())
    }

    /// Mute the participants we blocked (voice), unmute the others
    /// (LLVoiceClient::muteListChanged); only changes are sent. Every
    /// connection is told, a neighbour's included (sessionState::setUserMute).
    pub fn apply_blocks(&mut self, blocked: impl Fn(&Uuid) -> bool) {
        if !self.connected {
            return;
        }
        let participants = self.participants();
        let links = self.session.iter_mut().map(|(_, link)| link).chain(self.neighbours.values_mut());
        for link in links.filter(|link| link.connected()) {
            for p in &participants {
                let want = blocked(&p.agent_id);
                if want != link.muted.contains(&p.agent_id) {
                    link.session.set_user_mute(p.agent_id, want);
                    if want {
                        link.muted.insert(p.agent_id);
                    } else {
                        link.muted.remove(&p.agent_id);
                    }
                }
            }
        }
    }

    /// Each resident's volume (0..1, 0.5 as sent) for the participants of
    /// the session (LLSpeakerVolumeStorage, setUserVolume); only changes are
    /// sent, a resident without a saved volume is heard at 0.5.
    ///
    /// `p2p_peer` is the other resident of the private call in progress. The
    /// server ignores `setUserVolume` on a private call's channel, in the
    /// Legacy Viewer too (issue #2874), so the viewer also scales what it
    /// receives there, which is that resident's voice alone: better than the
    /// Legacy Viewer, where the slider does nothing. The request is still
    /// sent as the Legacy Viewer sends it.
    pub fn apply_volumes(&mut self, saved: &std::collections::BTreeMap<Uuid, f32>, p2p_peer: Option<Uuid>) {
        let Some((key, link)) = &self.session else {
            return;
        };
        let receive = receive_volume(key, p2p_peer, saved);
        if (receive - self.receive_volume.unwrap_or(0.5)).abs() > f32::EPSILON {
            link.session.set_receive_volume(receive);
            self.receive_volume = Some(receive);
        }
        if !self.connected {
            return;
        }
        // every connection, a neighbour's included (sessionState::setUserVolume)
        let participants = self.participants();
        let links = self.session.iter_mut().map(|(_, link)| link).chain(self.neighbours.values_mut());
        for link in links.filter(|link| link.connected()) {
            for p in &participants {
                let want = saved.get(&p.agent_id).copied().unwrap_or(0.5);
                let sent = link.volumes.get(&p.agent_id).copied().unwrap_or(0.5);
                if (want - sent).abs() > f32::EPSILON {
                    link.session.set_user_volume(p.agent_id, want);
                    link.volumes.insert(p.agent_id, want);
                }
            }
        }
    }

    /// The call's channel this frame: its state and participants (us
    /// included), `None` while the session is not on a call's channel.
    pub fn call_report(&self) -> Option<(ChannelStatus, Vec<CallMember>)> {
        let (ChannelKey::Call(_), link) = self.session.as_ref()? else {
            return None;
        };
        let s = &link.session;
        let status = match s.status() {
            VoiceStatus::Connecting
            | VoiceStatus::DataChannelClosed
            | VoiceStatus::JoinFailed
            | VoiceStatus::Error(_)
            | VoiceStatus::Disconnected => ChannelStatus::Connecting,
            VoiceStatus::Connected => ChannelStatus::Connected,
            VoiceStatus::ChannelFull | VoiceStatus::ChannelLocked => ChannelStatus::Full,
            VoiceStatus::Unsupported(_) => ChannelStatus::Failed,
        };
        let members = s
            .participants()
            .into_iter()
            .map(|p| CallMember {
                id: p.agent_id,
                level: p.level,
                speaking: p.speaking,
                muted: p.moderator_muted,
            })
            .collect();
        Some((status, members))
    }

    /// Voice participants: level (0..1) and speaking, including our local
    /// mic; the neighbouring regions' speakers too.
    pub fn levels(&self, agent_id: Uuid) -> HashMap<Uuid, (f32, bool)> {
        match &self.session {
            Some((_, link)) if self.connected => tag_levels(self.participants(), agent_id, link.session.own_level()),
            _ => HashMap::new(),
        }
    }
}

/// `MAX_AUDIO_DIST` (indra/newview/llvoicewebrtc.cpp): how far voice is heard.
const MAX_AUDIO_DIST: f64 = 50.0;

/// The eight directions LLWebRTCVoiceClient::updateNeighboringRegions looks
/// in for a neighbour, with its own rounding of the diagonals.
const NEIGHBOUR_DIRECTIONS: [(f64, f64); 8] = [
    (0.0, 1.0),
    (0.707, 0.707),
    (1.0, 0.0),
    (0.707, -0.707),
    (0.0, -1.0),
    (-0.707, -0.707),
    (-1.0, 0.0),
    (-0.707, 0.707),
];

/// The neighbouring regions whose voice channel is joined, `current`
/// excluded, sorted: the regions found 100 m (twice `MAX_AUDIO_DIST`, as the
/// camera can stray 50 m from the avatar) from the avatar in each of the
/// eight directions, from the avatar's position rather than the camera's,
/// as it moves more slowly. There is no hysteresis, as in the Legacy Viewer
/// (its TODO). None with `no_neighbour_regions`: the Legacy Viewer's
/// FSDisableNeighbourRegionConnections keeps the current region alone.
/// Port of LLWebRTCVoiceClient::updateNeighboringRegions
/// (indra/newview/llvoicewebrtc.cpp, originally LGPL 2.1), with
/// LLWorld::getRegionFromPosGlobal for the lookup.
fn neighbour_regions(avatar: DVec3, current: u64, regions: &[VoiceRegion], no_neighbour_regions: bool) -> Vec<u64> {
    if no_neighbour_regions || !avatar.is_finite() {
        return Vec::new();
    }
    let mut found: Vec<u64> = NEIGHBOUR_DIRECTIONS
        .iter()
        .filter_map(|&(dx, dy)| {
            let (x, y) = (avatar.x + 2.0 * MAX_AUDIO_DIST * dx, avatar.y + 2.0 * MAX_AUDIO_DIST * dy);
            regions.iter().find_map(|r| {
                let (x0, y0) = ((r.handle >> 32) as f64, (r.handle & 0xffff_ffff) as f64);
                let (w, d) = (f64::from(r.size.0), f64::from(r.size.1));
                (x >= x0 && x < x0 + w && y >= y0 && y < y0 + d).then_some(r.handle)
            })
        })
        .filter(|&handle| handle != current)
        .collect();
    found.sort_unstable();
    found.dedup();
    found
}

/// The neighbouring regions whose channel is wanted for the primary channel
/// `current`: none off the region-wide channel; `None` to keep the ones
/// joined, between a region change and the arrival (#5273). Then the main
/// region is already the new one but the agent's position is still the one
/// in the region left, and together they would name the wrong neighbours
/// (seen after a teleport next to a border: the real neighbour left and a
/// region two away joined, then the reverse at the arrival). The Legacy
/// Viewer has no such window: it changes the agent's region and the
/// avatar's position together, in process_agent_movement_complete
/// (indra/newview/llviewermessage.cpp; the region change in
/// process_teleport_finish is commented out), so its neighbours stay those
/// of the old position until then.
fn wanted_neighbours(current: Option<&ChannelKey>, v: &VoiceInputs) -> Option<HashSet<u64>> {
    match current {
        Some(ChannelKey::Local { parcel: None, .. }) if !v.arrived => None,
        Some(ChannelKey::Local { region, parcel: None }) => Some(
            neighbour_regions(v.avatar.0, *region, v.regions, v.no_neighbour_regions)
                .into_iter()
                .filter(|h| v.regions.iter().any(|r| r.handle == *h && joinable(r)))
                .collect(),
        ),
        _ => Some(HashSet::new()),
    }
}

/// A neighbour whose channel can be joined: a WebRTC voice region
/// (LLWebRTCVoiceClient::isRegionWebRTCEnabled) with its provisioning
/// capability. One whose SimulatorFeatures or capabilities are not there yet
/// is joined once they are, as the Legacy Viewer looks again at each update.
fn joinable(region: &VoiceRegion) -> bool {
    aurora_voice::is_webrtc_voice_server(region.voice_server) && region.caps.contains_key("ProvisionVoiceAccountRequest")
}

/// Whether the channel `current` is a call to join afresh: it is not
/// connected and tries STUN servers the region no longer names
/// ([`Link::outdated`]). Only through a region the agent is in and whose
/// data is there: between two regions the list is empty and says nothing,
/// and the call goes on as it is.
fn rejoin_call(current: &ChannelKey, outdated: bool, v: &VoiceInputs) -> bool {
    matches!(current, ChannelKey::Call(_))
        && outdated
        && v.placed
        && v.region.is_some()
        && v.caps.is_some_and(|caps| caps.contains_key("ProvisionVoiceAccountRequest"))
        && aurora_voice::is_webrtc_voice_server(v.voice_server)
}

/// What joins the region-wide channel of the neighbour `r` (no parcel id);
/// None without its provisioning capability.
fn neighbour_params(r: &VoiceRegion, v: &VoiceInputs) -> Option<VoiceConnectParams> {
    Some(VoiceConnectParams {
        provision_cap_url: r.caps.get("ProvisionVoiceAccountRequest")?.clone(),
        signaling_cap_url: r.caps.get("VoiceSignalingRequest").cloned(),
        agent_id: v.agent_id,
        voice_server_type: r.voice_server.to_owned(),
        channel: ChannelKind::Local { parcel_local_id: None },
        grid: v.grid.to_owned(),
        stun_servers: r.stun_servers.map(<[String]>::to_vec),
    })
}

/// The regions of a crossing from one region-wide channel to another's,
/// `(from, to)`: the channel of `to` may already be joined as a neighbour's.
/// None for anything else (a parcel's channel, a call, a first join).
fn crossing(current: Option<&ChannelKey>, wanted: &ChannelKey) -> Option<(u64, u64)> {
    match (current?, wanted) {
        (
            ChannelKey::Local {
                region: from,
                parcel: None,
            },
            ChannelKey::Local { region: to, parcel: None },
        ) if from != to => Some((*from, *to)),
        _ => None,
    }
}

/// The region-wide channel of `region` while the agent's parcel there is not
/// known yet, for an agent already on a region-wide channel: this region's
/// own, or the one of the region it just left. `MainRegionChanged` forgets
/// the parcel left, and the new one comes a moment after the arrival, or
/// much later when its message is lost: nearby voice must not stop
/// meanwhile. LLWebRTCVoiceClient::voiceConnectionCoro
/// (indra/newview/llvoicewebrtc.cpp, originally LGPL 2.1) keeps the estate
/// session through a crossing and takes the region-wide channel while the
/// agent has no parcel. Once the parcel comes, it decides as usual. None
/// when the region does not allow voice or is not known yet, on a call,
/// and off a region-wide channel; `Voice::through_crossing` then lets only
/// a channel already joined go on.
fn region_wide_until_parcel(current: Option<&ChannelKey>, region: u64, v: &VoiceInputs) -> Option<(ChannelKey, ChannelKind)> {
    let on_region_wide = matches!(current, Some(ChannelKey::Local { parcel: None, .. }));
    let allowed = v
        .region_flags
        .is_some_and(|flags| flags & aurora_net::region_flags::ALLOW_VOICE != 0);
    (on_region_wide && allowed && v.parcel.is_none() && v.call.is_none()).then_some((
        ChannelKey::Local { region, parcel: None },
        ChannelKind::Local { parcel_local_id: None },
    ))
}

/// The participants of several connections, each resident once. A
/// neighbour's server lists only the residents whose primary region it is
/// (`OnDataReceivedImpl` ignores the other joins), so a resident is
/// normally on one connection; one seen on two while crossing is merged:
/// the loudest level, speaking on either, the moderator mute of the first
/// connection (the primary one comes first). The Legacy Viewer keeps one
/// list for the channel (sessionState::addParticipant), the same result.
fn merge_participants(lists: impl Iterator<Item = Vec<aurora_voice::Participant>>) -> Vec<aurora_voice::Participant> {
    let mut merged: HashMap<Uuid, aurora_voice::Participant> = HashMap::new();
    for p in lists.flatten() {
        match merged.entry(p.agent_id) {
            std::collections::hash_map::Entry::Occupied(mut seen) => {
                let seen = seen.get_mut();
                seen.level = seen.level.max(p.level);
                seen.speaking |= p.speaking;
            }
            std::collections::hash_map::Entry::Vacant(slot) => {
                slot.insert(p);
            }
        }
    }
    let mut list: Vec<_> = merged.into_values().collect();
    list.sort_by_key(|p| p.agent_id);
    list
}

/// The viewer's own volume on what `key`'s channel sends: the private
/// call's other resident's saved volume on that call's channel, 0.5 (as
/// sent) on a channel that mixes several voices (nearby, conferences).
fn receive_volume(key: &ChannelKey, p2p_peer: Option<Uuid>, saved: &std::collections::BTreeMap<Uuid, f32>) -> f32 {
    match (key, p2p_peer) {
        (ChannelKey::Call(_), Some(peer)) => saved.get(&peer).copied().unwrap_or(0.5),
        _ => 0.5,
    }
}

/// Why the region or the parcel forbids nearby voice, `None` when it allows
/// it or is not known yet (LLViewerParcelMgr::allowAgentVoice,
/// indra/newview/llviewerparcelmgr.cpp, originally LGPL 2.1).
pub fn spatial_voice_denied(region_flags: Option<u32>, parcel: Option<&aurora_net::ParcelInfo>) -> Option<String> {
    if region_flags? & aurora_net::region_flags::ALLOW_VOICE == 0 {
        return Some(aurora_i18n::tr!("voice-voice-disabled-in-this-region").into());
    }
    (parcel?.flags & parcel_flags::ALLOW_VOICE_CHAT == 0).then(|| aurora_i18n::tr!("voice-voice-disabled-on-this-parcel").into())
}

fn tag_levels(participants: Vec<aurora_voice::Participant>, agent_id: Uuid, own_level: f32) -> HashMap<Uuid, (f32, bool)> {
    let mut levels: HashMap<_, _> = participants.into_iter().map(|p| (p.agent_id, (p.level, p.speaking))).collect();
    // Servers need not echo our own join. Local capture is authoritative,
    // as in LLWebRTCVoiceClient::predUpdateOwnVolume (originally LGPL 2.1).
    levels.insert(agent_id, (own_level, own_level > aurora_voice::SPEAKING_AUDIO_LEVEL));
    levels
}

/// The avatar's and the camera's global positions voice works from: the ones
/// given or, while they are not `placed`, the last ones that were.
///
/// Between a teleport's TeleportFinish and its AgentMovementComplete the
/// agent's region is already the new one, while both positions are still
/// local to the region left: on the new region's origin they name a place a
/// region or more away from the agent. Every voice connection is told the
/// position within 100 ms of a change (`VoiceSession::set_position`), so
/// the servers placed the listener there until the arrival. A walked
/// crossing has no such window: the positions move with the region
/// (`World::set_main_region`).
///
/// The Legacy Viewer has none either: process_teleport_finish leaves the
/// agent's region as it is (that block is commented out), and
/// process_agent_movement_complete (indra/newview/llviewermessage.cpp)
/// changes the region and the avatar's position together, so
/// LLWebRTCVoiceClient::updatePosition (indra/newview/llvoicewebrtc.cpp,
/// originally LGPL 2.1) goes on sending the place left until the arrival.
///
/// Only finite positions are kept; with none kept yet, the given ones pass.
fn held_place(last: &mut Option<(DVec3, DVec3)>, placed: bool, avatar: DVec3, camera: DVec3) -> (DVec3, DVec3) {
    if !placed {
        return last.unwrap_or((avatar, camera));
    }
    if avatar.is_finite() && camera.is_finite() {
        *last = Some((avatar, camera));
    }
    (avatar, camera)
}

/// LLVoiceWebRTC spatial ears: avatar head offset and a 50 m camera tether.
/// The 1 m head offset is added here and only here: `VoiceSession::set_position`
/// takes the head as it is, as LLWebRTCVoiceClient::updatePosition sends the
/// avatar 1 m up and hears the "avatar" ear from that same raised point.
fn listening_positions(mut avatar: (DVec3, Quat), camera: (DVec3, Quat), ear: crate::settings::VoiceEar) -> ((DVec3, Quat), (DVec3, Quat)) {
    avatar.0.z += 1.0;
    let listener = match ear {
        crate::settings::VoiceEar::Avatar => avatar,
        crate::settings::VoiceEar::Camera => (avatar.0 + (camera.0 - avatar.0).clamp_length_max(50.0), camera.1),
    };
    (avatar, listener)
}

/// `MUTE_FADE_DELAY_MS` (indra/newview/llvoicewebrtc.cpp): with
/// StopMicCaptureWhenMuted, the delay between muting and the end of the
/// capture, so that the 20 ms fade and the silence after it are sent first.
const MIC_STOP_DELAY: Duration = Duration::from_millis(500);

/// Whether the microphone should capture this frame. With
/// `stop_when_muted` (StopMicCaptureWhenMuted, the LL viewer 26.5's
/// "Bluetooth only: Better in-world audio", on), only while unmuted with the
/// voice audio up, or for the meter of the preferences (tuning); without
/// it, the whole time voice is on, as before 26.5. Port of
/// LLWebRTCImpl::workerStartRecording and intSetMute
/// (indra/llwebrtc/llwebrtc.cpp, originally LGPL 2.1).
fn capture_wanted(stop_when_muted: bool, tuning: bool, transmit: bool, audio_up: bool) -> bool {
    !stop_when_muted || tuning || (transmit && audio_up)
}

/// Turns [`capture_wanted`] into the microphone's state: it starts at once
/// and stops [`MIC_STOP_DELAY`] after it stopped being wanted. Unmuting
/// within that delay keeps it open: the LL viewer's `mute_sequence` cancels
/// the delayed stop the same way (LLWebRTCImpl::intSetMute). Closed until
/// first wanted, as the LL viewer holds capture off before the first unmute.
#[derive(Debug, Default)]
struct MicGate {
    active: bool,
    idle_since: Option<Instant>,
}

impl MicGate {
    /// Whether the microphone captures at `now`.
    fn update(&mut self, now: Instant, wanted: bool) -> bool {
        if wanted {
            self.active = true;
            self.idle_since = None;
        } else if self.active {
            let since = *self.idle_since.get_or_insert(now);
            if now.duration_since(since) >= MIC_STOP_DELAY {
                self.active = false;
                self.idle_since = None;
            }
        }
        self.active
    }
}

fn non_empty(s: &str) -> Option<String> {
    (!s.is_empty()).then(|| s.to_owned())
}

/// Firestorm's LLCoordFrame::getQuaternion (llcoordframe.cpp) uses forward,
/// left, up axes. The inverse render view contains right, up, backward axes.
/// Sending that render rotation directly turns the voice listener sideways.
pub(crate) fn listener_rotation(view: glam::Mat4) -> Quat {
    let world = view.inverse();
    Quat::from_mat3(&glam::Mat3::from_cols(
        -world.z_axis.truncate(),
        -world.x_axis.truncate(),
        world.y_axis.truncate(),
    ))
    .normalize()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_private_call_takes_its_peer_volume() {
        let (peer, other) = (Uuid::from_u128(2), Uuid::from_u128(3));
        let saved = std::collections::BTreeMap::from([(peer, 0.1), (other, 0.9)]);
        let call = ChannelKey::Call("call".into());
        let nearby = ChannelKey::Local { region: 7, parcel: None };
        assert_eq!(receive_volume(&call, Some(peer), &saved), 0.1);
        // no saved volume: heard as sent
        assert_eq!(receive_volume(&call, Some(Uuid::from_u128(4)), &saved), 0.5);
        // a conference mixes several voices: the server's gain only
        assert_eq!(receive_volume(&call, None, &saved), 0.5);
        // still on nearby voice while the call connects
        assert_eq!(receive_volume(&nearby, Some(peer), &saved), 0.5);
    }

    #[test]
    fn the_microphone_captures_while_unmuted_with_better_in_world_audio() {
        // (stop when muted, tuning, transmit, audio up)
        assert!(capture_wanted(true, false, true, true));
        assert!(!capture_wanted(true, false, false, true), "muted");
        assert!(!capture_wanted(true, false, true, false), "voice audio not up yet");
        assert!(capture_wanted(true, true, false, false), "the preferences' meter");
        // "Better voice": open the whole time voice is on
        assert!(capture_wanted(false, false, false, false));
        assert!(capture_wanted(false, false, true, true));
    }

    #[test]
    fn the_microphone_stops_half_a_second_after_muting_and_starts_at_once() {
        let t0 = Instant::now();
        let ms = |n| t0 + Duration::from_millis(n);
        let mut gate = MicGate::default();
        assert!(!gate.update(t0, false), "closed until first wanted");
        assert!(gate.update(ms(10), true), "unmuting opens it at once");
        assert!(gate.update(ms(20), false), "muted: still open for the fade");
        assert!(gate.update(ms(519), false));
        assert!(!gate.update(ms(520), false), "closed 500 ms after muting");
        assert!(!gate.update(ms(2000), false));
        assert!(gate.update(ms(2001), true));
    }

    #[test]
    fn unmuting_within_the_delay_cancels_the_stop() {
        let t0 = Instant::now();
        let ms = |n| t0 + Duration::from_millis(n);
        let mut gate = MicGate::default();
        gate.update(t0, true);
        gate.update(ms(100), false);
        assert!(gate.update(ms(400), true), "unmuted before the stop");
        // the next mute waits its own 500 ms, not what was left of the first
        assert!(gate.update(ms(500), false));
        assert!(gate.update(ms(999), false));
        assert!(!gate.update(ms(1000), false));
    }

    fn inputs(http: &VoiceHttp) -> VoiceInputs<'_> {
        VoiceInputs {
            enabled: true,
            in_world: true,
            offline: false,
            tuning: false,
            engine: None,
            http,
            agent_id: Uuid::from_u128(1),
            grid: "test",
            stun_servers: Some(&[]),
            region: Some(7),
            region_flags: Some(aurora_net::region_flags::ALLOW_VOICE),
            caps: None,
            voice_server: "webrtc",
            parcel: None,
            input_device: "",
            mic_gain: 1.0,
            processing: Default::default(),
            ear: crate::settings::VoiceEar::Avatar,
            transmit: true,
            stop_mic_when_muted: true,
            avatar: (DVec3::ZERO, Quat::IDENTITY),
            listener: (DVec3::ZERO, Quat::IDENTITY),
            placed: true,
            call: None,
            regions: &[],
            no_neighbour_regions: false,
            arrived: true,
        }
    }

    /// Windows' audio service can leave a request unanswered for more than a
    /// minute, and each frame waited 10 s for it.
    #[test]
    fn no_frame_waits_for_an_audio_system_that_does_not_answer() {
        aurora_audio::simulate_trouble(aurora_audio::AudioTrouble::NoAnswer, Duration::from_secs(120));
        let http = VoiceHttp::of_one_session(reqwest::Client::new());
        // offline, as in the demo: the microphone opens without a voice server
        let frame = |enabled| VoiceInputs {
            enabled,
            offline: true,
            ..inputs(&http)
        };
        let mut voice = Voice::default();
        let start = Instant::now();
        for _ in 0..200 {
            voice.update(frame(true));
        }
        assert!(voice.mic.as_ref().is_some_and(|m| !m.is_paused()), "its device was asked for");
        // turned off while the device opens, on again, then the viewer quits
        voice.update(frame(false));
        assert!(voice.mic.is_none());
        voice.update(frame(true));
        let _ = voice.close_for_exit();
        assert!(start.elapsed() < Duration::from_secs(2), "the frames waited {:?}", start.elapsed());
        aurora_audio::simulate_trouble(aurora_audio::AudioTrouble::NoAnswer, Duration::ZERO);
    }

    #[test]
    fn the_microphone_is_opened_once_and_not_at_every_frame() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        static OPENED: AtomicUsize = AtomicUsize::new(0);
        // delivers nothing, as one whose device is missing
        fn open(_: Option<String>, _: bool) -> MicCapture {
            OPENED.fetch_add(1, Ordering::Relaxed);
            MicCapture::virtual_input().1
        }
        let http = VoiceHttp::of_one_session(reqwest::Client::new());
        let mut voice = Voice::default();
        let mut frames = |enabled, input_device| {
            for _ in 0..100 {
                voice.update_mic(
                    &VoiceInputs {
                        enabled,
                        input_device,
                        ..inputs(&http)
                    },
                    open,
                );
            }
            (voice.mic.is_some(), OPENED.load(Ordering::Relaxed))
        };
        assert_eq!(frames(true, ""), (true, 1));
        // the handle the voice session has takes the other device
        assert_eq!(frames(true, "Headset"), (true, 1));
        assert_eq!(frames(false, "Headset"), (false, 1));
        assert_eq!(frames(true, "Headset"), (true, 2));
    }

    /// A teleport next to a border, as in the grid log: standing at x 5 in
    /// the middle region, the west region joined as a neighbour, then
    /// teleported to (247, 128) in the west one. Between TeleportFinish and
    /// the arrival, the main region is the west one but the position is
    /// still the old local one, which on the west region's origin lies by
    /// its own west edge: the neighbours are kept as they are. Once arrived,
    /// they are those of the real position.
    #[test]
    fn the_neighbours_wait_for_the_arrival_after_a_region_change() {
        let http = VoiceHttp::of_one_session(reqwest::Client::new());
        let caps = HashMap::from([("ProvisionVoiceAccountRequest".into(), "https://voice.invalid/provision".into())]);
        let regions = grid_regions(&caps);
        let (west, middle) = (grid_handle(0, 1), grid_handle(1, 1));
        let origin = |h: u64| DVec3::new((h >> 32) as f64, (h & 0xffff_ffff) as f64, 0.0);
        let estate = |region| ChannelKey::Local { region, parcel: None };
        let mut v = inputs(&http);
        v.regions = &regions;

        // in the middle region by its west edge: the west region joined
        v.avatar = (origin(middle) + DVec3::new(5.0, 128.0, 25.0), Quat::IDENTITY);
        assert_eq!(wanted_neighbours(Some(&estate(middle)), &v), Some(HashSet::from([west])));

        // TeleportFinish: the west region is the main one, the position
        // still (5, 128) local, so by the west region's own west edge
        v.arrived = false;
        v.avatar = (origin(west) + DVec3::new(5.0, 128.0, 25.0), Quat::IDENTITY);
        assert_eq!(
            wanted_neighbours(Some(&estate(west)), &v),
            None,
            "the neighbours are kept until the arrival, not those of the old position on the new region"
        );

        // AgentMovementComplete: the real position, by the west region's east edge
        v.arrived = true;
        v.avatar = (origin(west) + DVec3::new(247.0, 128.0, 25.0), Quat::IDENTITY);
        assert_eq!(wanted_neighbours(Some(&estate(west)), &v), Some(HashSet::from([middle])));

        // off the region-wide channel there are never neighbours, arrived or not
        v.arrived = false;
        let parcel = ChannelKey::Local {
            region: west,
            parcel: Some(3),
        };
        assert_eq!(wanted_neighbours(Some(&parcel), &v), Some(HashSet::new()));
        assert_eq!(wanted_neighbours(Some(&ChannelKey::Call("c".into())), &v), Some(HashSet::new()));
        assert_eq!(wanted_neighbours(None, &v), Some(HashSet::new()));
    }

    /// A handle of the 3 × 3 regions around (1000, 1000) on the grid map.
    fn grid_handle(dx: u64, dy: u64) -> u64 {
        (((1000 + dx) * 256) << 32) | ((1000 + dy) * 256)
    }

    fn grid_regions(caps: &HashMap<String, String>) -> Vec<VoiceRegion<'_>> {
        (0..3)
            .flat_map(|dx| (0..3).map(move |dy| (dx, dy)))
            .map(|(dx, dy)| VoiceRegion {
                handle: grid_handle(dx, dy),
                size: (256, 256),
                caps,
                voice_server: "webrtc",
                stun_servers: Some(&[]),
            })
            .collect()
    }

    /// A global position in the middle region, (x, y) metres from its corner.
    fn in_middle(x: f64, y: f64) -> DVec3 {
        DVec3::new(1001.0 * 256.0 + x, 1001.0 * 256.0 + y, 25.0)
    }

    /// LLWebRTCVoiceClient::updateNeighboringRegions: the regions 100 m away
    /// in eight directions, the current one aside.
    #[test]
    fn the_neighbours_within_100_m_are_joined() {
        let caps = HashMap::new();
        let regions = grid_regions(&caps);
        let middle = grid_handle(1, 1);
        // in the middle of the region: nothing within 100 m
        assert!(neighbour_regions(in_middle(128.0, 128.0), middle, &regions, false).is_empty());
        // 30 m from the east border: the east region alone
        assert_eq!(
            neighbour_regions(in_middle(226.0, 128.0), middle, &regions, false),
            vec![grid_handle(2, 1)]
        );
        // 99 m from it, still; 101 m, no longer (no hysteresis)
        assert_eq!(
            neighbour_regions(in_middle(157.0, 128.0), middle, &regions, false),
            vec![grid_handle(2, 1)]
        );
        assert!(neighbour_regions(in_middle(155.0, 128.0), middle, &regions, false).is_empty());
        // 30 m from the north-east corner: north, east and the corner's
        let mut corner = vec![grid_handle(1, 2), grid_handle(2, 1), grid_handle(2, 2)];
        corner.sort_unstable();
        assert_eq!(neighbour_regions(in_middle(226.0, 226.0), middle, &regions, false), corner);
        // a neighbour the viewer is not connected to is not joined
        let without_east: Vec<_> = regions.iter().copied().filter(|r| r.handle != grid_handle(2, 1)).collect();
        assert!(neighbour_regions(in_middle(226.0, 128.0), middle, &without_east, false).is_empty());
        // "Only the region I am in": none
        assert!(neighbour_regions(in_middle(226.0, 226.0), middle, &regions, true).is_empty());
        assert!(neighbour_regions(DVec3::NAN, middle, &regions, false).is_empty());
    }

    #[test]
    fn only_webrtc_neighbours_with_their_provisioning_are_joinable() {
        let caps = HashMap::from([("ProvisionVoiceAccountRequest".into(), "https://voice.invalid/provision".into())]);
        let none = HashMap::new();
        let region = |caps, voice_server| VoiceRegion {
            handle: 1,
            size: (256, 256),
            caps,
            voice_server,
            stun_servers: Some(&[]),
        };
        assert!(joinable(&region(&caps, "webrtc")));
        assert!(!joinable(&region(&caps, "vivox")));
        assert!(!joinable(&region(&caps, "")), "features not there yet");
        assert!(!joinable(&region(&none, "webrtc")), "capabilities not there yet");
    }

    #[test]
    fn only_a_crossing_between_region_wide_channels_reuses_a_neighbour() {
        let estate = |region| ChannelKey::Local { region, parcel: None };
        let parcel = |region| ChannelKey::Local { region, parcel: Some(3) };
        assert_eq!(crossing(Some(&estate(1)), &estate(2)), Some((1, 2)));
        assert_eq!(crossing(Some(&estate(1)), &estate(1)), None);
        assert_eq!(crossing(None, &estate(2)), None);
        // a parcel's own channel never crosses a border
        assert_eq!(crossing(Some(&parcel(1)), &estate(2)), None);
        assert_eq!(crossing(Some(&estate(1)), &parcel(2)), None);
        assert_eq!(crossing(Some(&ChannelKey::Call("c".into())), &estate(2)), None);
    }

    #[test]
    fn each_resident_is_listed_once_across_connections() {
        let p = |id, level, speaking, moderator_muted| aurora_voice::Participant {
            agent_id: Uuid::from_u128(id),
            level,
            speaking,
            moderator_muted,
        };
        let primary = vec![p(2, 0.1, false, true), p(3, 0.0, false, false)];
        let neighbour = vec![p(2, 0.6, true, false), p(4, 0.3, true, false)];
        let merged = merge_participants([primary, neighbour].into_iter());
        assert_eq!(merged, vec![p(2, 0.6, true, true), p(3, 0.0, false, false), p(4, 0.3, true, false)]);
    }

    fn vivox_session() -> VoiceSession {
        // never contacted: a Vivox region stops before any request
        let params = VoiceConnectParams {
            provision_cap_url: "http://127.0.0.1:9/cap/provision".into(),
            signaling_cap_url: None,
            agent_id: Uuid::from_u128(1),
            voice_server_type: "vivox".into(),
            channel: ChannelKind::Local { parcel_local_id: None },
            grid: "agni".into(),
            stun_servers: None,
        };
        VoiceSession::connect(
            VoiceHttp::of_one_session(reqwest::Client::new()),
            params,
            aurora_audio::VoiceSink::null(),
        )
    }

    /// Two OpenSim regions side by side can name other STUN servers: the
    /// neighbour's connection asks its own region's.
    #[test]
    fn a_neighbours_connection_asks_its_own_regions_stun_servers() {
        let caps = HashMap::from([("ProvisionVoiceAccountRequest".into(), "https://voice.invalid/provision".into())]);
        let http = VoiceHttp::of_one_session(reqwest::Client::new());
        let (here, there) = (["stun:here.invalid".to_owned()], ["stun:there.invalid".to_owned()]);
        let v = VoiceInputs {
            stun_servers: Some(&here),
            ..inputs(&http)
        };
        let mut region = grid_regions(&caps)[0];
        region.stun_servers = Some(&there);
        assert_eq!(neighbour_params(&region, &v).expect("joined").stun_servers, Some(there.to_vec()));
        // Second Life's: its own servers (VoiceConnectParams::stun_servers)
        region.stun_servers = None;
        assert_eq!(neighbour_params(&region, &v).expect("joined").stun_servers, None);
    }

    /// A region that names other STUN servers: a connection still trying with
    /// the old ones is joined afresh, the others stay.
    #[test]
    fn a_connection_that_tries_old_stun_servers_is_joined_afresh() {
        let caps = HashMap::new();
        let (old, new) = (["stun:old.invalid".to_owned()], ["stun:new.invalid".to_owned()]);
        let mut regions = grid_regions(&caps);
        regions.truncate(3);
        let handles: Vec<u64> = regions.iter().map(|r| r.handle).collect();
        let mut voice = Voice::default();
        for r in &mut regions {
            r.stun_servers = Some(&old);
            voice.neighbours.insert(r.handle, Link::new(vivox_session(), r.stun_servers));
        }
        let wanted: HashSet<u64> = handles.iter().copied().collect();
        assert!(voice.neighbours_to_leave(&wanted, &regions).is_empty());
        regions[1].stun_servers = Some(&new);
        assert_eq!(voice.neighbours_to_leave(&wanted, &regions), [handles[1]]);
        // no longer wanted, whatever its servers
        let fewer = HashSet::from([handles[0], handles[1]]);
        let mut leave = voice.neighbours_to_leave(&fewer, &regions);
        leave.sort_unstable();
        let mut both = [handles[1], handles[2]];
        both.sort_unstable();
        assert_eq!(leave, both);
    }

    /// A crossing onto a joined neighbour: its connection becomes the
    /// primary one with the microphone, the old region's a listen-only
    /// neighbour; the microphone is never on two connections.
    #[test]
    fn a_crossing_promotes_the_neighbour_and_moves_the_microphone() {
        let (_feed, mic) = aurora_audio::MicCapture::virtual_input();
        let mut voice = Voice {
            mic: Some(mic.clone()),
            ..Default::default()
        };
        let old = vivox_session();
        old.set_mic(Some(mic));
        voice.session = Some((ChannelKey::Local { region: 1, parcel: None }, Link::new(old, None)));
        let neighbour = vivox_session();
        neighbour.set_primary(false);
        voice.neighbours.insert(2, Link::new(neighbour, None));

        // a parcel's own channel next door is joined afresh
        assert!(!voice.promote(&ChannelKey::Local {
            region: 2,
            parcel: Some(5)
        }));
        assert!(voice.promote(&ChannelKey::Local { region: 2, parcel: None }));
        let (key, primary) = voice.session.as_ref().expect("primary");
        assert_eq!(key, &ChannelKey::Local { region: 2, parcel: None });
        assert!(primary.session.is_primary() && primary.session.has_mic());
        // the connection promoted is the one to keep: not left, then joined
        // again (`update`), unless its region names other STUN servers
        assert!(voice.joined(&ChannelKey::Local { region: 2, parcel: None }, None));
        assert!(!voice.joined(&ChannelKey::Local { region: 1, parcel: None }, None));
        assert!(!voice.joined(&ChannelKey::Local { region: 2, parcel: None }, Some(&[])));
        let former = &voice.neighbours[&1];
        assert!(!former.session.is_primary() && !former.session.has_mic() && !former.session.is_transmitting());
        assert_eq!(voice.neighbours.len(), 1);
        // a region not joined as a neighbour is not promoted
        assert!(!voice.promote(&ChannelKey::Local { region: 9, parcel: None }));
        // the same channel joined afresh keeps the neighbours, another one
        // does not
        voice.make_room(&ChannelKey::Local { region: 2, parcel: None });
        assert!(voice.session.is_none());
        assert_eq!(voice.neighbours.len(), 1);
        voice.session = Some((ChannelKey::Local { region: 2, parcel: None }, Link::new(vivox_session(), None)));
        voice.make_room(&ChannelKey::Local {
            region: 2,
            parcel: Some(5),
        });
        assert!(voice.session.is_none() && voice.neighbours.is_empty());
        // leaving drops the neighbours too
        voice.session = Some((ChannelKey::Local { region: 2, parcel: None }, Link::new(vivox_session(), None)));
        voice.neighbours.insert(1, Link::new(vivox_session(), None));
        assert!(voice.leave());
        assert!(voice.neighbours.is_empty());
        let _ = voice.close_for_exit().wait(Duration::from_secs(5));
    }

    /// LLWebRTCVoiceClient::voiceConnectionCoro: on a region-wide channel,
    /// a region entered keeps region-wide voice while its parcel is awaited.
    #[test]
    fn the_region_wide_channel_goes_on_while_the_parcel_is_awaited() {
        let http = VoiceHttp::of_one_session(reqwest::Client::new());
        let caps = HashMap::from([("ProvisionVoiceAccountRequest".into(), "https://voice.invalid/provision".into())]);
        let estate = |region| ChannelKey::Local { region, parcel: None };
        let waiting = Some(aurora_i18n::tr!("voice-waiting-for-parcel").to_owned());
        let mut v = inputs(&http);
        v.caps = Some(&caps);
        v.region = Some(8);
        // right after a crossing from region 7, and while staying in region 8
        for current in [estate(7), estate(8)] {
            let (key, kind, _, _) = Voice::connection(&v, Some(&current))
                .expect("region-wide voice goes on")
                .expect("a channel");
            assert_eq!(key, estate(8));
            assert_eq!(kind, ChannelKind::Local { parcel_local_id: None });
        }
        // a first join, a parcel's own channel and a call just left wait
        let own = ChannelKey::Local {
            region: 7,
            parcel: Some(3),
        };
        let call = ChannelKey::Call("c".into());
        for current in [None, Some(&own), Some(&call)] {
            assert_eq!(Voice::connection(&v, current).err(), waiting);
        }
        // the region entered must be known, and allow voice
        v.region_flags = None;
        assert_eq!(
            Voice::connection(&v, Some(&estate(7))).err(),
            Some(aurora_i18n::tr!("voice-waiting-for-region").to_owned())
        );
        v.region_flags = Some(0);
        assert_eq!(
            Voice::connection(&v, Some(&estate(7))).err(),
            Some(aurora_i18n::tr!("voice-voice-disabled-in-this-region").to_owned())
        );
        // the parcel, once it comes, decides as usual
        v.region_flags = Some(aurora_net::region_flags::ALLOW_VOICE);
        let own_channel = aurora_net::ParcelInfo {
            local_id: 42,
            flags: parcel_flags::ALLOW_VOICE_CHAT,
            ..Default::default()
        };
        v.parcel = Some(&own_channel);
        let (key, _, _, _) = Voice::connection(&v, Some(&estate(8))).expect("allowed").expect("a channel");
        assert_eq!(
            key,
            ChannelKey::Local {
                region: 8,
                parcel: Some(42)
            }
        );
        let silent = aurora_net::ParcelInfo::default();
        v.parcel = Some(&silent);
        assert_eq!(
            Voice::connection(&v, Some(&estate(8))).err(),
            Some(aurora_i18n::tr!("voice-voice-disabled-on-this-parcel").to_owned())
        );
    }

    /// A teleport onto a neighbour, or far away: from TeleportFinish to the
    /// arrival the region given is the new one, and the channels stay the
    /// ones of the region left. The arrival then decides, as before.
    #[test]
    fn the_channels_stay_as_they_are_until_the_arrival_of_a_teleport() {
        let http = VoiceHttp::of_one_session(reqwest::Client::new());
        let caps = HashMap::from([("ProvisionVoiceAccountRequest".into(), "https://voice.invalid/provision".into())]);
        let estate = |region| ChannelKey::Local { region, parcel: None };
        let own = ChannelKey::Local {
            region: 7,
            parcel: Some(3),
        };
        let mut v = inputs(&http);
        v.caps = Some(&caps);
        v.region = Some(8);
        v.placed = false;
        for current in [estate(7), own] {
            assert!(
                matches!(Voice::connection(&v, Some(&current)), Ok(None)),
                "no channel is changed before the arrival"
            );
        }
        // even when nothing of the new region is known yet
        v.caps = None;
        v.region_flags = None;
        assert!(matches!(Voice::connection(&v, Some(&estate(7))), Ok(None)));
        // voice turned off meanwhile still leaves
        v.enabled = false;
        assert!(Voice::wanted(&v, Some(&estate(7))).is_err());
        v.enabled = true;
        // with no channel joined there is nothing to keep: the usual wait
        v.caps = Some(&caps);
        v.region_flags = Some(aurora_net::region_flags::ALLOW_VOICE);
        assert_eq!(
            Voice::connection(&v, None).err(),
            Some(aurora_i18n::tr!("voice-waiting-for-parcel").to_owned())
        );
        // the arrival: the region entered takes over
        v.placed = true;
        let (key, ..) = Voice::connection(&v, Some(&estate(7)))
            .expect("region-wide voice goes on")
            .expect("a channel");
        assert_eq!(key, estate(8));
    }

    /// Before the parcel of a region entered is known, only a channel
    /// already joined goes on: the neighbour's, promoted.
    #[test]
    fn an_awaited_parcel_keeps_voice_only_on_a_joined_channel() {
        let estate = |region| ChannelKey::Local { region, parcel: None };
        let wanted = |region| -> Wanted {
            Ok(Some((
                estate(region),
                ChannelKind::Local { parcel_local_id: None },
                String::new(),
                None,
            )))
        };
        let waiting = Some(aurora_i18n::tr!("voice-waiting-for-parcel").to_owned());
        let mut voice = Voice {
            session: Some((estate(1), Link::new(vivox_session(), None))),
            ..Default::default()
        };
        let neighbour = vivox_session();
        neighbour.set_primary(false);
        voice.neighbours.insert(2, Link::new(neighbour, None));
        let key = |voice: &Voice| voice.session.as_ref().map(|(key, _)| key.clone());

        // a region whose channel is not joined (a teleport): the parcel first
        assert_eq!(voice.through_crossing(wanted(9), Some(&estate(1)), false).err(), waiting);
        assert_eq!(key(&voice), Some(estate(1)), "left by the caller, not here");
        // a crossing onto the joined neighbour: promoted at once
        assert!(voice.through_crossing(wanted(2), Some(&estate(1)), false).is_ok());
        assert_eq!(key(&voice), Some(estate(2)));
        assert!(voice.session.as_ref().is_some_and(|(_, link)| link.session.is_primary()));
        assert!(voice.neighbours.contains_key(&1) && voice.neighbours.len() == 1);
        // still no parcel a while later: nothing moves
        assert!(voice.through_crossing(wanted(2), Some(&estate(2)), false).is_ok());
        assert_eq!(key(&voice), Some(estate(2)));
        assert_eq!(voice.neighbours.len(), 1);
        // with the parcel known, the channel change is the caller's
        assert!(voice.through_crossing(wanted(9), Some(&estate(2)), true).is_ok());
        assert_eq!(key(&voice), Some(estate(2)));
        // a call's channel and a refusal pass through
        let call: Wanted = Ok(Some((
            ChannelKey::Call("c".into()),
            ChannelKind::Local { parcel_local_id: None },
            String::new(),
            None,
        )));
        assert!(voice.through_crossing(call, Some(&estate(2)), false).is_ok());
        assert_eq!(
            voice.through_crossing(Err("why".into()), Some(&estate(2)), false).err(),
            Some("why".to_owned())
        );
        let _ = voice.close_for_exit().wait(Duration::from_secs(5));
    }

    /// A call that is not connected, in a region that names other STUN
    /// servers: joined afresh with them, but never through a region whose
    /// data is missing, nor when it works.
    #[test]
    fn a_call_that_tries_old_stun_servers_is_joined_afresh() {
        let http = VoiceHttp::of_one_session(reqwest::Client::new());
        let caps = HashMap::from([("ProvisionVoiceAccountRequest".into(), "https://voice.invalid/provision".into())]);
        let call = CallChannel {
            id: "c".into(),
            credentials: String::new(),
        };
        let current = ChannelKey::Call("c".into());
        let (old, new) = (["stun:old.invalid".to_owned()], ["stun:new.invalid".to_owned()]);
        let link = Link::new(vivox_session(), Some(&old));
        assert!(!link.outdated(Some(&old)) && link.outdated(Some(&new)));
        let ready = VoiceInputs {
            caps: Some(&caps),
            call: Some(&call),
            stun_servers: Some(&new),
            ..inputs(&http)
        };
        assert!(rejoin_call(&current, link.outdated(ready.stun_servers), &ready));
        let (key, ..) = Voice::connection(&ready, None).expect("allowed").expect("joined");
        assert_eq!(key, current, "the same call");
        assert!(!rejoin_call(&current, false, &ready), "connected, or the same servers");
        assert!(!rejoin_call(&ChannelKey::Local { region: 7, parcel: None }, true, &ready));
        // the gaps of a teleport
        let none = HashMap::new();
        for gap in [
            |v: &mut VoiceInputs| v.placed = false,
            |v: &mut VoiceInputs| v.region = None,
            |v: &mut VoiceInputs| v.caps = None,
            |v: &mut VoiceInputs| v.voice_server = "",
        ] {
            let mut v = VoiceInputs {
                caps: Some(&caps),
                call: Some(&call),
                ..inputs(&http)
            };
            gap(&mut v);
            assert!(!rejoin_call(&current, true, &v));
        }
        let mut v = ready;
        v.caps = Some(&none);
        assert!(!rejoin_call(&current, true, &v), "capabilities not there yet");
    }

    #[test]
    fn the_current_call_survives_teleport_region_data_gaps() {
        let http = VoiceHttp::of_one_session(reqwest::Client::new());
        let call = CallChannel {
            id: "test-call".into(),
            credentials: "test-credentials".into(),
        };
        let current = ChannelKey::Call(call.id.clone());
        let caps = HashMap::from([("ProvisionVoiceAccountRequest".into(), "https://voice.invalid/provision".into())]);
        let empty_caps = HashMap::new();
        let forbidden_parcel = aurora_net::ParcelInfo::default();
        let mut v = inputs(&http);
        v.call = Some(&call);

        // Departure, no main region, arrival before seed caps and simulator
        // features, and a destination with no spatial voice. None means keep
        // the exact transport, rather than leave and provision the call again.
        for (region, caps, backend) in [
            (Some(7), Some(&caps), "webrtc"),
            (None, None, ""),
            (Some(8), None, ""),
            (Some(8), Some(&empty_caps), ""),
            (Some(8), Some(&empty_caps), "webrtc"),
            (Some(8), Some(&caps), ""),
            (Some(8), Some(&caps), "vivox"),
            (Some(8), Some(&caps), "webrtc"),
        ] {
            v.region = region;
            v.caps = caps;
            v.voice_server = backend;
            v.region_flags = Some(0);
            v.parcel = Some(&forbidden_parcel);
            assert!(
                Voice::connection(&v, Some(&current))
                    .expect("the call is independent of the destination")
                    .is_none()
            );
        }
    }

    #[test]
    fn call_hangup_and_channel_changes_still_require_the_destination() {
        let http = VoiceHttp::of_one_session(reqwest::Client::new());
        let call = CallChannel {
            id: "test-call".into(),
            credentials: "test-credentials".into(),
        };
        let current = ChannelKey::Call(call.id.clone());
        let other_call = ChannelKey::Call("other-call".into());
        let local = ChannelKey::Local {
            region: 7,
            parcel: Some(42),
        };
        let caps = HashMap::from([("ProvisionVoiceAccountRequest".into(), "https://voice.invalid/provision".into())]);
        let parcel = aurora_net::ParcelInfo {
            local_id: 42,
            flags: parcel_flags::ALLOW_VOICE_CHAT,
            ..Default::default()
        };
        let mut v = inputs(&http);
        v.call = Some(&call);
        for current in [None, Some(&other_call), Some(&local)] {
            assert!(Voice::connection(&v, current).is_err(), "a new call still needs provisioning");
        }
        v.caps = Some(&caps);
        let (key, kind, _, _) = Voice::connection(&v, Some(&other_call))
            .expect("the new call can join")
            .expect("join, not keep");
        assert_eq!(key, current);
        assert_eq!(
            kind,
            ChannelKind::Multiagent {
                channel_id: call.id.clone(),
                credentials: call.credentials.clone()
            }
        );

        v.call = None;
        assert!(
            Voice::connection(&v, Some(&current)).is_err(),
            "hangup waits for the destination parcel"
        );
        v.parcel = Some(&parcel);
        v.region = Some(8);
        let (key, kind, _, _) = Voice::connection(&v, Some(&current))
            .expect("nearby voice is ready")
            .expect("leave the call");
        assert_eq!(
            key,
            ChannelKey::Local {
                region: 8,
                parcel: Some(42)
            }
        );
        assert_eq!(kind, ChannelKind::Local { parcel_local_id: Some(42) });
        v.region_flags = Some(0);
        assert!(Voice::connection(&v, Some(&current)).is_err(), "hangup respects land restrictions");
        v.region = None;
        assert!(
            Voice::connection(&v, Some(&local)).is_err(),
            "spatial voice must not stay in the old region"
        );
    }

    #[test]
    fn keeping_a_call_never_bypasses_voice_disabled_logout_or_missing_audio() {
        let http = VoiceHttp::of_one_session(reqwest::Client::new());
        let call = CallChannel {
            id: "test-call".into(),
            credentials: String::new(),
        };
        let current = ChannelKey::Call(call.id.clone());
        let mut v = inputs(&http);
        v.call = Some(&call);
        v.enabled = false;
        assert_eq!(
            Voice::wanted(&v, Some(&current)).unwrap_err(),
            aurora_i18n::tr!("common-voice-disabled")
        );
        v.enabled = true;
        v.in_world = false;
        assert_eq!(Voice::wanted(&v, Some(&current)).unwrap_err(), "");
        v.in_world = true;
        v.offline = true;
        assert_eq!(
            Voice::wanted(&v, Some(&current)).unwrap_err(),
            aurora_i18n::tr!("voice-demo-mode-no-voice-server-the-microphone-drives-the")
        );
        v.offline = false;
        assert_eq!(
            Voice::wanted(&v, Some(&current)).unwrap_err(),
            aurora_i18n::tr!("voice-no-audio-output")
        );
    }

    #[test]
    fn nearby_voice_requires_both_region_and_parcel_permission() {
        for estate in [false, true] {
            for region_voice in [false, true] {
                for parcel_voice in [false, true] {
                    let parcel = aurora_net::ParcelInfo {
                        local_id: 42,
                        flags: if parcel_voice { parcel_flags::ALLOW_VOICE_CHAT } else { 0 }
                            | if estate { parcel_flags::USE_ESTATE_VOICE_CHAN } else { 0 },
                        ..Default::default()
                    };
                    let flags =
                        aurora_net::region_flags::ALLOW_DAMAGE | if region_voice { aurora_net::region_flags::ALLOW_VOICE } else { 0 };
                    let channel = Voice::channel(7, Some(flags), Some(&parcel), None);
                    if region_voice && parcel_voice {
                        let parcel_id = (!estate).then_some(42);
                        let (key, kind) = channel.expect("region and parcel allow voice");
                        assert_eq!(
                            key,
                            ChannelKey::Local {
                                region: 7,
                                parcel: parcel_id
                            }
                        );
                        assert!(matches!(kind, ChannelKind::Local { parcel_local_id } if parcel_local_id == parcel_id));
                    } else {
                        let expected = if region_voice {
                            aurora_i18n::tr!("voice-voice-disabled-on-this-parcel")
                        } else {
                            aurora_i18n::tr!("voice-voice-disabled-in-this-region")
                        };
                        assert_eq!(channel.err().as_deref(), Some(expected));
                    }
                }
            }
        }
    }

    #[test]
    fn nearby_voice_waits_for_current_region_and_parcel_permissions() {
        let parcel = aurora_net::ParcelInfo {
            flags: parcel_flags::ALLOW_VOICE_CHAT,
            ..Default::default()
        };
        assert_eq!(
            Voice::channel(7, None, Some(&parcel), None).err(),
            Some(aurora_i18n::tr!("voice-waiting-for-region").to_owned())
        );
        assert_eq!(
            Voice::channel(7, Some(aurora_net::region_flags::ALLOW_VOICE), None, None).err(),
            Some(aurora_i18n::tr!("voice-waiting-for-parcel").to_owned())
        );
    }

    #[test]
    fn speaking_is_denied_only_once_the_land_forbids_it() {
        let open = aurora_net::ParcelInfo {
            flags: parcel_flags::ALLOW_VOICE_CHAT,
            ..Default::default()
        };
        let closed = aurora_net::ParcelInfo::default();
        let voice = Some(aurora_net::region_flags::ALLOW_VOICE);
        // not known yet: the microphone is left as it is
        assert_eq!(spatial_voice_denied(None, Some(&closed)), None);
        assert_eq!(spatial_voice_denied(voice, None), None);
        assert_eq!(spatial_voice_denied(voice, Some(&open)), None);
        assert_eq!(
            spatial_voice_denied(voice, Some(&closed)).as_deref(),
            Some(aurora_i18n::tr!("voice-voice-disabled-on-this-parcel"))
        );
        assert_eq!(
            spatial_voice_denied(Some(0), None).as_deref(),
            Some(aurora_i18n::tr!("voice-voice-disabled-in-this-region"))
        );
    }

    #[test]
    fn calls_ignore_spatial_permissions_and_hangup_checks_them_again() {
        let parcel = aurora_net::ParcelInfo::default();
        let call = CallChannel {
            id: "test-call".into(),
            credentials: String::new(),
        };
        for flags in [None, Some(0), Some(aurora_net::region_flags::ALLOW_VOICE)] {
            for parcel in [None, Some(&parcel)] {
                let (key, kind) = Voice::channel(7, flags, parcel, Some(&call)).expect("calls are independent of land");
                assert_eq!(key, ChannelKey::Call(call.id.clone()));
                assert!(matches!(kind, ChannelKind::Multiagent { channel_id, .. } if channel_id == call.id));
                assert!(
                    Voice::channel(7, flags, parcel, None).is_err(),
                    "hangup must not join forbidden nearby voice"
                );
            }
        }
    }

    #[test]
    fn no_moderation_off_the_nearby_channel() {
        assert_eq!(Voice::default().nearby_moderation(), None);
    }

    /// A teleport next to a border, as on the grid: standing at (250, 128)
    /// in the middle region with the east one joined as a neighbour, then
    /// teleported to (6, 128) in the east one. From TeleportFinish to the
    /// arrival the positions given are the old local ones on the east
    /// region's origin, a whole region east of the agent: voice stays at the
    /// place left, then takes the arrival's.
    #[test]
    fn voice_stays_at_the_place_left_until_the_arrival_of_a_teleport() {
        let (middle, east) = (grid_handle(1, 1), grid_handle(2, 1));
        let origin = |h: u64| DVec3::new((h >> 32) as f64, (h & 0xffff_ffff) as f64, 0.0);
        let caps = HashMap::new();
        let regions = grid_regions(&caps);
        let mut last = None;

        // nothing kept yet: the given positions pass, placed or not
        let before = origin(middle) + DVec3::new(250.0, 128.0, 25.0);
        let camera_before = before + DVec3::new(-3.0, 0.0, 1.5);
        assert_eq!(held_place(&mut None, false, before, camera_before), (before, camera_before));
        assert_eq!(held_place(&mut last, true, before, camera_before), (before, camera_before));
        assert_eq!(neighbour_regions(before, middle, &regions, false), vec![east]);

        // TeleportFinish: the east region is the agent's, the positions still
        // the old local ones, now on its origin
        let moved = origin(east) - origin(middle);
        let (avatar, camera) = held_place(&mut last, false, before + moved, camera_before + moved);
        assert_eq!(
            (avatar, camera),
            (before, camera_before),
            "the servers are not told a place 256 m from the agent"
        );
        // the connections stay the same two: the region left is the neighbour
        assert_eq!(neighbour_regions(avatar, east, &regions, false), vec![middle]);
        // every frame of the window, not the first alone
        assert_eq!(
            held_place(&mut last, false, before + moved, camera_before + moved),
            (before, camera_before)
        );

        // AgentMovementComplete: the real place at once
        let after = origin(east) + DVec3::new(6.0, 128.0, 25.0);
        let camera_after = after + DVec3::new(3.0, 0.0, 1.5);
        assert_eq!(held_place(&mut last, true, after, camera_after), (after, camera_after));
        assert_eq!(neighbour_regions(after, east, &regions, false), vec![middle]);

        // a position that is not finite is never kept: the next window
        // still has the last real place
        let (avatar, _) = held_place(&mut last, true, DVec3::NAN, camera_after);
        assert!(avatar.is_nan());
        held_place(&mut last, true, after, DVec3::new(f64::INFINITY, 0.0, 0.0));
        assert_eq!(held_place(&mut last, false, DVec3::NAN, DVec3::NAN), (after, camera_after));
    }

    #[test]
    fn avatar_ears_follow_the_head_and_camera_ears_are_tethered() {
        use crate::settings::VoiceEar;
        let body = (DVec3::new(10.0, 20.0, 30.0), Quat::from_rotation_z(0.6));
        let camera = (DVec3::new(1010.0, 20.0, 31.0), Quat::IDENTITY);
        let (head, ear) = listening_positions(body, camera, VoiceEar::Avatar);
        assert_eq!(head.0, DVec3::new(10.0, 20.0, 31.0));
        assert_eq!(ear, head);
        let (_, ear) = listening_positions(body, camera, VoiceEar::Camera);
        assert!((ear.0.distance(head.0) - 50.0).abs() < 1e-8);
        assert_eq!(ear.1, camera.1);
    }

    #[test]
    fn voice_preferences_keep_defaults_and_survive_round_trip() {
        use crate::settings::{AudioSettings, VoiceEar};
        let mut a: AudioSettings = serde_json::from_str("{\"mic_gain\":0.75}").expect("old preferences");
        assert_eq!(a.voice_ear, VoiceEar::Camera);
        assert_eq!(a.media_sounds_ear, VoiceEar::Camera, "MediaSoundsEarLocation 0");
        assert_eq!(a.mic_processing(), aurora_audio::MicProcessing::default());
        assert!(
            a.lip_sync
                && a.voice_visualizer
                && a.voice_visualizer_self
                && a.voice_visualizer_dot
                && a.voice_visualizers_in_calls
                && a.conversation_voice_indicator
        );
        a.voice_ear = VoiceEar::Avatar;
        a.media_sounds_ear = VoiceEar::Avatar;
        a.voice_noise_suppression = 2;
        a.voice_echo_cancellation = false;
        a.lip_sync = false;
        a.voice_visualizer_self = false;
        a.conversation_voice_indicator = false;
        let restored: AudioSettings = serde_json::from_str(&serde_json::to_string(&a).expect("encode")).expect("decode");
        assert_eq!(restored, a);
        assert!(!a.world_voice_visualizer(true, false, false));
        assert!(a.world_voice_visualizer(false, true, false));
        a.voice_visualizers_in_calls = false;
        assert!(!a.world_voice_visualizer(false, true, false));
        assert!(a.world_voice_visualizer(false, false, false));
        a.voice_visualizer = false;
        assert!(!a.world_voice_visualizer(false, false, false));
    }

    #[test]
    fn voice_listener_uses_forward_left_up_axes() {
        use glam::Vec3;

        for forward in [
            Vec3::X,
            Vec3::Y,
            -Vec3::X,
            -Vec3::Y,
            Vec3::new(1.0, 2.0, 3.0).normalize(),
            Vec3::Z,
            -Vec3::Z,
        ] {
            let up = if forward.cross(Vec3::Z).length_squared() < 1e-6 {
                Vec3::Y
            } else {
                Vec3::Z
            };
            let view = glam::camera::rh::view::look_to_mat4(Vec3::new(8.0, 9.0, 10.0), forward, up);
            let rotation = listener_rotation(view);
            let left = up.cross(forward).normalize();
            let above = forward.cross(left);
            assert!((rotation * Vec3::X).abs_diff_eq(forward, 1e-5));
            assert!((rotation * Vec3::Y).abs_diff_eq(left, 1e-5));
            assert!((rotation * Vec3::Z).abs_diff_eq(above, 1e-5));
        }
    }

    #[test]
    fn own_tag_uses_local_mic_even_without_a_server_entry() {
        let me = Uuid::from_u128(1);
        let other = Uuid::from_u128(2);
        let levels = tag_levels(
            vec![aurora_voice::Participant {
                agent_id: other,
                level: 0.4,
                speaking: true,
                moderator_muted: false,
            }],
            me,
            0.5,
        );
        assert_eq!(levels[&me], (0.5, true));
        assert_eq!(levels[&other], (0.4, true));
        assert!(!levels.contains_key(&Uuid::from_u128(3)));
    }

    #[test]
    fn closed_local_mic_overrides_stale_server_speech() {
        let me = Uuid::from_u128(1);
        let levels = tag_levels(
            vec![aurora_voice::Participant {
                agent_id: me,
                level: 0.8,
                speaking: true,
                moderator_muted: false,
            }],
            me,
            0.0,
        );
        assert_eq!(levels[&me], (0.0, false));
        assert!(Voice::default().levels(me).is_empty());
    }
}

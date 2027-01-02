// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   [Firestorm] newview/fsfloaternearbychat.cpp, newview/fsnearbychathub.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     Copyright (C) 2012, Zi Ree @ Second Life
//     originally LGPL 2.1 only
//   [Firestorm] newview/llagent.cpp, newview/llagent.h,
//   newview/llagentlanguage.cpp,
//   newview/llagentlanguage.h, newview/llappearancemgr.cpp,
//   newview/llappearancemgr.h, newview/llappviewer.cpp, newview/llappviewer.h,
//   llmessage/llassetstorage.cpp, llmessage/llassetstorage.h,
//   newview/llattachmentsmgr.cpp, newview/llattachmentsmgr.h,
//   newview/llavataractions.cpp, newview/llavataractions.h,
//   llmessage/llavatarnamecache.cpp, llmessage/llavatarnamecache.h,
//   newview/llavatarpropertiesprocessor.cpp,
//   newview/llavatarpropertiesprocessor.h,
//   newview/llavatarrenderinfoaccountant.cpp,
//   newview/llavatarrenderinfoaccountant.h, newview/llcallingcard.cpp,
//   newview/llcallingcard.h, llmessage/llcircuit.cpp, llmessage/llcircuit.h,
//   newview/llenvironment.cpp, newview/llenvironment.h,
//   llmessage/llexperiencecache.cpp, llmessage/llexperiencecache.h,
//   newview/llfloaterexperienceprofile.cpp,
//   newview/llfloaterexperienceprofile.h, newview/llfloaterexperiences.cpp,
//   newview/llfloaterexperiences.h, newview/llfloaterregiondebugconsole.cpp,
//   newview/llfloaterregioninfo.cpp, newview/llfloaterregioninfo.h,
//   newview/llfloatertos.cpp, newview/llfloatertos.h, newview/llhudeffect.cpp,
//   newview/llhudeffect.h, newview/llhudeffectlookat.cpp,
//   newview/llhudeffectlookat.h, newview/llhudeffectresetskeleton.cpp,
//   newview/llhudeffectresetskeleton.h, newview/llhudeffecttrail.cpp,
//   newview/llhudeffecttrail.h, newview/llhudobject.cpp,
//   newview/llhudobject.h, newview/llimview.cpp, newview/llimview.h,
//   newview/llinventorymodel.cpp, newview/llinventorymodelbackgroundfetch.cpp,
//   newview/llinventorymodelbackgroundfetch.h, newview/lllogininstance.cpp,
//   newview/lllogininstance.h, newview/llmarketplacefunctions.cpp,
//   newview/llmarketplacefunctions.h, newview/llpanelavatar.cpp,
//   newview/llpanelavatar.h, newview/llpanelprofileclassifieds.cpp,
//   newview/llpanelprofileclassifieds.h, newview/llpanelprofilepicks.cpp,
//   newview/llpanelprofilepicks.h, newview/llregioninfomodel.cpp,
//   newview/llregioninfomodel.h, newview/llremoteparcelrequest.cpp,
//   newview/llremoteparcelrequest.h, newview/llselectmgr.cpp,
//   newview/llselectmgr.h, newview/llstartup.cpp, newview/llstartup.h,
//   newview/lltoolgrab.cpp, newview/lltoolgrab.h,
//   llinventory/lltransactionflags.cpp, llinventory/lltransactionflags.h,
//   newview/llviewercamera.cpp, newview/llviewercamera.h,
//   newview/llviewerdisplayname.cpp, newview/llviewerdisplayname.h,
//   newview/llviewergenericmessage.cpp, newview/llviewermenu.cpp,
//   newview/llviewermessage.cpp, newview/llviewerobject.cpp,
//   newview/llviewerobject.h, newview/llviewerparcelmgr.cpp,
//   newview/llviewerparcelmgr.h, newview/llviewerregion.cpp,
//   newview/llviewerregion.h, newview/llviewerstats.cpp,
//   newview/llviewerstats.h, newview/llviewerthrottle.cpp,
//   newview/llviewerthrottle.h, newview/llvoavatar.cpp, newview/llvoavatar.h,
//   newview/llvoavatarself.cpp, newview/llvoavatarself.h,
//   newview/llvoiceclient.cpp, newview/llvoicewebrtc.cpp, newview/llworld.cpp,
//   newview/llworldmapmessage.cpp, newview/llworldmapmessage.h,
//   llmessage/net.cpp
//     Copyright (C) 2002-2026, Linden Research, Inc.
//     originally LGPL 2.1 only
//     with changes by Kitty Barnett (SL:KB, outfit version sync before a
//     rebake), Ansariel Hiller (that sync as a coroutine; legacy baking
//     and region sizes on OpenSim), Cinder Roxley (FS:CR, variable region
//     sizes, after nhede Core and Revolution Smythe of the Angstrom Viewer)
//     and PanteraPolnocy (FS:PP, only the agent's region)
//   [Second Life viewer] llmessage/llmessagetemplate.cpp,
//   llmessage/lltemplatemessagereader.cpp, llmessage/message.cpp,
//   newview/llagent.cpp, newview/llagentlanguage.cpp, newview/llstartup.cpp,
//   newview/llstatusbar.cpp, newview/llviewercamera.cpp,
//   newview/llviewermessage.cpp, newview/llviewerobject.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//   [Second Life viewer] newview/llappviewer.cpp
//     Copyright (C) 2026, Linden Research, Inc.
//     originally LGPL 2.1 only
//   [Second Life viewer] newview/llviewerregion.cpp
//     Copyright (C) 2010-2013, Linden Research, Inc.
//     originally LGPL 2.1 only
//   [Second Life viewer] newview/llaisapi.cpp
//     Copyright (C) 2013, Linden Research, Inc.
//     originally LGPL 2.1 only
//   [Second Life viewer] newview/llviewerinventory.cpp
//     Copyright (C) 2026, Linden Research, Inc.
//     originally LGPL 2.1 only
//   [Firestorm] newview/lfsimfeaturehandler.cpp, newview/lfsimfeaturehandler.h
//     Copyright (C) 2013 Liru Færs
//     originally LGPL 2.1 or later
//     with changes by Beq Janus (grid status feed) and Christopher Colosi
//     (COLOSI, OpenSim currency)
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! The session task: owns the UDP socket and all simulator circuits,
//! drives login, capabilities, the event queue and agent updates.
//!
//! Message flow follows `newview/llstartup.cpp` and `llviewermessage.cpp`.

mod abuse_reports;
mod account;
mod appearance_queue;
mod asset_imports;
mod attach_queue;
mod build_cmds;
mod currency;
mod estate;
mod experience_events;
mod gestures;
mod god;
mod inventory_copies;
mod inventory_moves;
mod inventory_preview;
mod inventory_reads;
mod inventory_udp;
mod inventory_updates;
mod inventory_upload;
mod object_actions;
mod object_cache;
mod proxy;
mod render_info_net;
mod scripts;
mod sim_requests;
mod slm_net;
mod task_notecard;
mod terrain_raw;
mod wearable_save;

use crate::agent_update::{AgentUpdateRule, FarStep};
use crate::caps::{self, EqEvent, EqMessage};
use crate::circuit::{Circuit, Resend};
use crate::login::{self, LoginError, LoginRequest, LoginResponse};
use crate::objcache::{CacheMiss, Taken};
use crate::objects;
use crate::stats::NetStats;
use crate::terrain;
use crate::throttle::{self, Throttle};
use crate::transition;
use crate::types::*;
use aurora_llsd::Llsd;
use aurora_msg::msgs::{self, *};
use aurora_msg::{IncomingPacket, Msg, field_str, parse_packet, str_field};
use glam::Vec3;
use parking_lot::Mutex;
use std::collections::HashMap;
use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use tokio::net::UdpSocket;

use crate::circuit_socket::CircuitSocket;
use proxy::login_failed;
use tokio::sync::mpsc;
use tokio::task::JoinHandle;
use uuid::Uuid;

/// Mute list, groups and chat sessions.
#[path = "session_social.rs"]
mod social_net;

/// About Land: parcel selection, lists, covenant (land.rs).
#[path = "session_land.rs"]
mod land_net;

/// Instant messages kept while offline and the answers to offline offers.
#[path = "session_offline.rs"]
mod offline_net;

/// The transport of the grid's direct IM history requests.
#[path = "session_chat_service.rs"]
mod chat_service_net;

/// Directory search: queries, replies, event and group details (search.rs).
#[path = "session_search.rs"]
mod search_net;

/// The members, roles, titles and notices of a group (groups.rs).
#[path = "session_groups.rs"]
mod groups_net;
use crate::build::BUILD_PARCEL_SEQ;

/// A simulator silent this long is dead: the Legacy Viewer's circuit timeout
/// (llstartup.cpp, circuit_timeout = 100 s, LLCircuitData::checkPeriodTime).
/// 60 s cut sessions a laggy region or a short network outage would survive.
const SIM_TIMEOUT: Duration = Duration::from_secs(100);
/// How long a login waits for AgentMovementComplete before logging out
/// (STATE_AGENT_WAIT_TIMEOUT, llstartup.cpp). Only the login ends this way: a
/// teleport or crossing the region does not confirm keeps its session, and the
/// viewer stops waiting on its own (`NetCommand::ArrivalGivenUp`).
const LOGIN_ARRIVAL_TIMEOUT: Duration = Duration::from_secs(240);
/// DEFAULT_FIELD_OF_VIEW (60°): the camera's angle until the viewer gives its own.
const DEFAULT_FOV: f32 = std::f32::consts::FRAC_PI_3;
const PING_INTERVAL: Duration = Duration::from_secs(5);
/// How long after an answer that leaves the agent's region without the
/// inventory API its seed is asked again (`schedule_inventory_api_retry`):
/// at once the first time, then spaced out, and no more after the last.
const INVENTORY_API_RETRIES: [Duration; 3] = [Duration::ZERO, Duration::from_secs(2), Duration::from_secs(5)];
/// LL_SIM_STAT_FPS (llviewerstats.h): the SimStats stat of the frame rate.
const SIM_STAT_FPS: u32 = 1;

/// The largest region side a grid can announce (Constants.MaximumRegionSize,
/// OpenSim). The viewer sizes the region's land and parcel grids from it: a
/// broken or hostile simulator must not make it allocate gigabytes.
pub(crate) const MAX_REGION_SIDE: u32 = 4096;

/// A region side announced by the grid, held to 256..=[`MAX_REGION_SIDE`].
pub(crate) fn region_side(n: u32) -> u32 {
    n.clamp(256, MAX_REGION_SIDE)
}

/// Diagnostic: the RegionHandshake of a region the agent arrived in should
/// come along with AgentMovementComplete; without it the simulator never
/// sends terrain or objects (it waits for RegionHandshakeReply).
const HANDSHAKE_WARN_DELAY: Duration = Duration::from_secs(10);

#[derive(Clone, Copy)]
struct ParcelVoice {
    local_id: i32,
    allowed: bool,
    channel_region: Option<Uuid>,
}

impl ParcelVoice {
    /// LLWebRTCVoiceClient::setSpatialChannel (indra/newview/llvoicewebrtc.cpp).
    fn apply(self, region_id: Uuid, parcel: &mut ParcelInfo) {
        if parcel.local_id != self.local_id {
            return;
        }
        parcel.flags &= !parcel_flags::ALLOW_VOICE_CHAT;
        if self.allowed {
            parcel.flags |= parcel_flags::ALLOW_VOICE_CHAT;
        }
        if !region_id.is_nil() {
            parcel.flags &= !parcel_flags::USE_ESTATE_VOICE_CHAN;
            if self.channel_region == Some(region_id) {
                parcel.flags |= parcel_flags::USE_ESTATE_VOICE_CHAN;
            }
        }
    }
}

struct Sim {
    circuit: Circuit,
    handle: RegionHandle,
    bake_destination: crate::local_bakes::Destination,
    region_id: Uuid,
    /// Voice permission arriving before the initial agent-parcel properties.
    pending_voice: Option<ParcelVoice>,
    name: String,
    size: (u32, u32),
    seed: Option<String>,
    caps_requested: bool,
    /// The number of the seed's first request (`caps::next_queue`), until
    /// its answer, whatever it grants, is read; one that takes its place
    /// takes the number's too.
    seed_ask: Option<u64>,
    /// The same for the seed asked again beside it.
    seed_ask_again: Option<u64>,
    caps: Arc<HashMap<String, String>>,
    eq_task: Option<JoinHandle<()>>,
    /// The number of that event queue (`caps::next_queue`), 0 before the first.
    eq_queue: u64,
    /// That queue gave up, set before its news is sent: if the region was a
    /// neighbour, it is started again as the agent enters, read or not.
    eq_lost: Arc<AtomicBool>,
    /// The request of the seed capability, while it is asked for.
    caps_task: Option<JoinHandle<()>>,
    /// The same seed asked again (the region sent it twice), while asked.
    caps_again_task: Option<JoinHandle<()>>,
    /// Region features belong to this circuit, never to the next account.
    features_task: Option<JoinHandle<()>>,
    /// Whether the running features request may still publish: cleared,
    /// under its lock, before its region identity is retired. An abort
    /// alone cannot stop an answer already on its way to the viewer.
    features_live: Arc<Mutex<bool>>,
    /// World may hold another circuit's SimulatorFeatures for this handle:
    /// this circuit's own were deferred (it shared the agent's region's
    /// handle), cancelled, or replaced by another circuit's on the same
    /// handle. Asked when it becomes the agent's region.
    features_owed: bool,
    /// Set by this circuit's features request once its answer is published:
    /// until then the circuit still owes them (a request that fails leaves
    /// them owed). A new Arc for each request and each debt.
    features_answered: Arc<AtomicBool>,
    /// This circuit's last RegionHandshake, published for the handle it
    /// holds; dropped when its host answers for another region.
    handshake: Option<Arc<crate::types::RegionInfo>>,
    /// The last `NetCommand::CheckObjects` of this circuit, and the local
    /// ids the region has not answered.
    check: Option<(u64, Vec<u32>)>,
    /// The object capacity of this circuit's last SimStats, published again
    /// with its region info; dropped with it.
    max_tasks: Option<u32>,
    /// World may hold another circuit's region info for this handle: this
    /// circuit's handshake was held back (it shared the agent's region's
    /// handle) or another circuit's was published after it. Published
    /// again when it becomes the agent's region or the last holder.
    handshake_owed: bool,
    last_ping: Instant,
    time_dilation: f32,
    /// UseCircuitCode sequence; CompleteAgentMovement waits for its ack.
    ucc_seq: Option<u32>,
    pending_cam: bool,
    ucc_sent_at: Instant,
    /// Login circuit: CompleteAgentMovement strictly after the UseCircuitCode
    /// ack, and the login fails if it never comes (llstartup.cpp).
    ucc_login: bool,
    /// RegionHandshake handled (the simulator then waits for our reply).
    handshake_seen: bool,
    /// AgentMovementComplete from this region, for the handshake diagnostic.
    arrived_at: Option<Instant>,
    handshake_warned: bool,
    /// Packets received and packets that failed to decode (diagnostics).
    packets_in: u64,
    decode_failures: u64,
    /// The UseCircuitCode was acknowledged or given up (`region link`).
    link_up: bool,
    /// When the seed capability was last asked for (timelines).
    caps_asked_at: Option<Instant>,
    /// A seed set while CompleteAgentMovement waits to go to this region
    /// (`switch_region`): asked once that message is sent.
    seed_after_cam: bool,
    /// Seed requests made since the agent entered this region because its
    /// answer lacked the inventory API (`INVENTORY_API_RETRIES`).
    inventory_api_retries: usize,
    /// When the next of them goes out.
    inventory_api_retry_at: Option<Instant>,
    /// The interest list mode this region was last told
    /// (LLViewerRegion::mInterestListMode): the same one is not posted again.
    interest_list: InterestListMode,
    /// The queue of this region's InterestList posts: one task sends them
    /// in order, so a slow `360` can never land after the `default` that
    /// followed it.
    interest_tx: Option<mpsc::UnboundedSender<(String, InterestListMode)>>,
}

impl Sim {
    fn new(addr: SocketAddr, handle: RegionHandle) -> Sim {
        Sim {
            circuit: Circuit::new(addr),
            handle,
            bake_destination: crate::local_bakes::Destination::new(handle),
            region_id: Uuid::nil(),
            pending_voice: None,
            name: String::new(),
            size: (256, 256),
            seed: None,
            caps_requested: false,
            seed_ask: None,
            seed_ask_again: None,
            caps: Arc::new(HashMap::new()),
            eq_task: None,
            eq_queue: 0,
            eq_lost: Arc::default(),
            caps_task: None,
            caps_again_task: None,
            features_task: None,
            features_live: Arc::new(Mutex::new(false)),
            features_owed: false,
            features_answered: Arc::new(AtomicBool::new(false)),
            handshake: None,
            check: None,
            max_tasks: None,
            handshake_owed: false,
            last_ping: Instant::now(),
            time_dilation: 1.0,
            ucc_seq: None,
            pending_cam: false,
            ucc_sent_at: Instant::now(),
            ucc_login: false,
            handshake_seen: false,
            arrived_at: None,
            handshake_warned: false,
            packets_in: 0,
            decode_failures: 0,
            link_up: false,
            caps_asked_at: None,
            seed_after_cam: false,
            inventory_api_retries: 0,
            inventory_api_retry_at: None,
            interest_list: InterestListMode::Default,
            interest_tx: None,
        }
    }

    fn tick_circuit(&mut self, sock: &CircuitSocket, stats: &NetStats, is_main: bool) {
        self.circuit.tick_with_bakes(sock, stats, |destination| {
            is_main && self.bake_destination == destination && crate::local_bakes::supported(&self.caps)
        });
    }

    /// Stop the features request, and keep an answer already on its way
    /// from being published.
    fn cancel_features(&mut self) {
        if let Some(old) = self.features_task.take() {
            old.abort();
        }
        *self.features_live.lock() = false;
    }

    /// World may hold another circuit's features for this handle.
    fn owe_features(&mut self) {
        self.features_owed = true;
        self.features_answered = Arc::new(AtomicBool::new(false));
    }

    /// Owed, and no answer of its own published since.
    fn owes_features(&self) -> bool {
        self.features_owed && !self.features_answered.load(Ordering::Acquire)
    }

    /// Owed, with no request of its own running to make them good.
    fn features_to_ask(&self) -> bool {
        self.owes_features() && !*self.features_live.lock()
    }

    /// An answer of its seed capability, asked or about to be, may still
    /// bring the event queue that none has brought yet.
    fn seed_awaited(&self) -> bool {
        !self.caps.contains_key("EventQueueGet") && (self.seed_ask.is_some() || self.seed_ask_again.is_some() || self.seed_after_cam)
    }

    fn start_event_queue(&mut self, addr: SocketAddr, url: String, sh: &Shared, tx: &mpsc::UnboundedSender<EqMessage>) {
        transition::link(|| format!("event queue of region {} started", transition::grid(self.handle)));
        if let Some(t) = self.eq_task.take() {
            t.abort();
        }
        self.eq_queue = caps::next_queue();
        self.eq_lost = Arc::default();
        self.eq_task = Some(tokio::spawn(caps::event_queue_loop(
            sh.caps_http.clone(),
            url,
            (addr, self.eq_queue, self.eq_lost.clone()),
            tx.clone(),
            sh.stats.clone(),
        )));
    }

    fn bake_event(&self) -> NetEvent {
        NetEvent::BakeDestination {
            destination: self.bake_destination,
            caps: self.caps.clone(),
        }
    }
}

impl Drop for Sim {
    fn drop(&mut self) {
        if let Some(t) = self.eq_task.take() {
            t.abort();
        }
        if let Some(t) = self.caps_task.take() {
            t.abort();
        }
        if let Some(t) = self.caps_again_task.take() {
            t.abort();
        }
        self.cancel_features();
    }
}

pub(crate) struct Shared {
    pub http: reqwest::Client,
    /// `http` with the login's own HTTP redirects (`login::redirect_policy`).
    pub login_http: reqwest::Client,
    pub caps_http: reqwest::Client,
    pub events: crate::EventSender,
    pub controls: Arc<Mutex<AgentControls>>,
    pub stats: Arc<NetStats>,
    /// Directory of the per-region object caches (None = disabled).
    pub object_cache_dir: Arc<Mutex<Option<std::path::PathBuf>>>,
    pub agent_language: Arc<Mutex<(String, bool)>>,
    /// Bandwidth setting, in kb/s (`NetClient::set_bandwidth`).
    pub bandwidth_kbps: Arc<std::sync::atomic::AtomicU32>,
    /// The viewer's part of the viewer statistics (`NetClient::set_viewer_stats`).
    pub viewer_stats: Arc<Mutex<crate::viewer_stats::ViewerSide>>,
    /// Reports being posted (`NetClient::wait_viewer_stats`).
    pub viewer_stats_posts: Arc<crate::viewer_stats::PostsInFlight>,
    /// The avatars the viewer sees (`NetClient::set_seen_avatars`).
    pub seen_avatars: Arc<Mutex<Vec<crate::render_info::SeenAvatar>>>,
    /// The cancel of the login in progress (`NetClient::cancel_login`).
    pub login_cancel: Arc<crate::login_cancel::LoginCancel>,
}

/// How long one appearance request may hold the queue.
const APPEARANCE_REQUEST_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(60);

/// One POST of the COF version to UpdateAvatarAppearance: whether it
/// succeeded, and the version the server expects when it says.
async fn post_appearance_request(http: &reqwest::Client, request: appearance_queue::Request) -> (bool, Option<i32>) {
    let appearance_queue::Request { cof_version, url } = request;
    let body = aurora_llsd::to_xml(&aurora_llsd::llsd_map! { "cof_version" => cof_version });
    let exchange = async {
        let resp = http
            .post(&url)
            .header("Content-Type", "application/llsd+xml")
            .header("Accept", "application/llsd+xml")
            .body(body)
            .send()
            .await?;
        let status = resp.status();
        let bytes = crate::http_body::read(resp, crate::http_body::SMALL_REPLY).await.ok();
        Ok::<_, reqwest::Error>((status, bytes.and_then(|b| aurora_llsd::from_xml(&b).ok())))
    };
    match tokio::time::timeout(APPEARANCE_REQUEST_TIMEOUT, exchange).await {
        Ok(Ok((status, Some(d)))) => {
            let ok = status.is_success() && d["success"].as_bool();
            if !ok {
                log::warn!(
                    "appearance request for COF {cof_version} failed: HTTP {status} {}",
                    d["error"].to_string_value()
                );
            }
            (ok, d.has("expected").then(|| d["expected"].as_i32()))
        }
        Ok(Ok((status, None))) => {
            log::warn!("appearance request for COF {cof_version}: HTTP {status}");
            (false, None)
        }
        Ok(Err(e)) => {
            log::warn!("appearance request failed: {}", e.without_url());
            (false, None)
        }
        Err(_) => {
            log::warn!("appearance request for COF {cof_version}: no answer");
            (false, None)
        }
    }
}

/// LLFloaterPermsDefault's session state (sCapSent and the masks to post).
#[derive(Default)]
struct DefaultPerms {
    masks: Option<caps::ObjectPermMasks>,
    /// A post succeeded: shared with the post's task, which sets it.
    sent: Arc<std::sync::atomic::AtomicBool>,
}

/// apply_udp_blacklist (indra/newview/llstartup.cpp),
/// LLMessageSystem::banUdpMessage (indra/llmessage/message.cpp) and
/// LLMessageTemplate::banUdp (indra/llmessage/llmessagetemplate.cpp): the
/// login reply's `udp_blacklist`, message names separated by commas. A name
/// the template does not know is logged and skipped, and a message the
/// template marks Deprecated stays as it is.
fn udp_banned(csv: &str) -> std::collections::HashSet<aurora_msg::MsgId> {
    if !csv.trim().is_empty() {
        log::info!("udp_blacklist: {csv}");
    }
    csv.split(',')
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .filter_map(|name| {
            let Some(id) = aurora_msg::message_id(name) else {
                log::warn!("udp_blacklist names an unknown message: {name}");
                return None;
            };
            if aurora_msg::message_info(id).is_some_and(|i| i.deprecated) {
                log::info!("udp_blacklist: {name} is already Deprecated, left as it is");
                return None;
            }
            Some(id)
        })
        .collect()
}

struct Session<'a> {
    sh: &'a Shared,
    sock: Arc<CircuitSocket>,
    login: Arc<LoginResponse>,
    /// The login is Linden Lab's (`login::is_linden_login`): the seed
    /// request carries the Second Life viewer's list exactly
    /// (`caps::requested_caps`).
    second_life: bool,
    sims: HashMap<SocketAddr, Sim>,
    main: Option<SocketAddr>,
    last_run_sent: Option<(SocketAddr, bool)>,
    eq_tx: mpsc::UnboundedSender<EqMessage>,
    caps_tx: CapsSender,
    notecard_copy_tx: mpsc::UnboundedSender<(u32, Result<(), String>)>,
    inventory_move_tx: mpsc::UnboundedSender<inventory_moves::Request>,
    inventory_udp_tx: mpsc::UnboundedSender<inventory_udp::Request>,
    /// AgentSetAppearance messages sent this session (their SerialNum).
    appearance_serial: u32,
    /// UpdateAvatarAppearance requests: one at a time, the newest version.
    appearance_queue: Arc<Mutex<appearance_queue::AppearanceQueue>>,
    /// Our profile as last received (AvatarPropertiesReply), which a grid
    /// without `AgentProfile` needs whole to save a change.
    own_profile: Option<crate::profile::OwnProfile>,
    notecard_copies: HashMap<u32, (Uuid, Uuid, bool)>,
    /// The circuit each inventory offer came in on (LLOfferInfo::mHost).
    offer_hosts: crate::offer_hosts::OfferHosts,
    /// When an AgentUpdate leaves (agent_update.rs).
    agent_update: AgentUpdateRule,
    /// Control flags of the last `NetCommand::AgentControls`.
    control_flags: u32,
    one_shot: u32,
    /// "No agent updates" already reported for this CompleteAgentMovement.
    cam_warned: bool,
    /// AgentUpdate's `Far`, from the draw distance of the viewer's controls
    /// (agent_update.rs).
    far: FarStep,
    /// FSDisableNeighbourRegionConnections, while the agent stands inside its
    /// region: EnableSimulator for another region is ignored.
    refuse_neighbours: bool,
    /// The camera's vertical viewing angle, last told to the simulator.
    fov: f32,
    /// The interest list mode asked of the regions (LLAgent::mInterestListMode).
    interest_list: InterestListMode,
    /// The regions in the 360 mode whatever the line above says.
    interest_regions: Vec<RegionHandle>,
    /// LLFloaterPermsDefault for this session: the default object
    /// permissions to post, and whether a post succeeded (sCapSent).
    default_perms: DefaultPerms,
    /// LLAgentLanguage::update for this session: a post has left and has not
    /// failed. Shared with the post's task, which clears it on a failure.
    language_posted: Arc<std::sync::atomic::AtomicBool>,
    logout_started: Option<Instant>,
    finished: bool,
    agent_moved: bool,
    /// When Linden Lab's viewer statistics leave (viewer_stats.rs), and the
    /// regions the agent arrived in (LLAgent::mRegionsVisited).
    viewer_stats: crate::viewer_stats::Schedule,
    /// When each region is told about the avatars we see and asked about
    /// ours (render_info.rs).
    render_info: crate::render_info::Schedule,
    regions_visited: std::collections::HashSet<u64>,
    cam_requested_at: Option<Instant>,
    /// The first arrival of this session is still awaited (STATE_AGENT_WAIT).
    login_arrival: bool,
    /// Last confirmed agent parcel in the main region, including its geometry.
    agent_parcel: Option<Arc<ParcelInfo>>,
    /// Teleport by region name waiting for its MapBlockReply (lowercase name, position).
    pending_named_tp: Option<(String, Uuid)>,
    /// Object cache of each region, its files read and written off this
    /// loop (session/object_cache.rs).
    object_cache: object_cache::ObjectCaches,
    /// What the agent's simulator is asked to send at most (throttle.rs).
    throttle: Throttle,
    /// Mute list download, groups, chat sessions (session_social.rs).
    social: social_net::SocialNet,
    tasks: object_actions::TaskRequests,
    /// The requests of `spawn_for_login`, ended with the session.
    login_tasks: tokio::task::JoinSet<()>,
    /// What the viewer is told once they have ended (`tell_end`).
    ending: Option<NetEvent>,
    /// Covenant transfer of the About Land floater (session_land.rs).
    land: land_net::LandNet,
    /// Invoice of the last EstateOwnerMessage `getinfo` (session/estate.rs).
    estate_invoice: Uuid,
    /// The RAW terrain file going by Xfer (session/terrain_raw.rs).
    terrain_raw: terrain_raw::RawXfers,
    /// Decode failures per message name, to rate-limit their warnings.
    decode_failures: HashMap<&'static str, u64>,
    /// Messages the login reply's `udp_blacklist` names: dropped when they
    /// come by UDP (`udp_banned`).
    udp_banned: std::collections::HashSet<aurora_msg::MsgId>,
    /// Those received by UDP, per name, to rate-limit their warnings.
    udp_banned_seen: HashMap<&'static str, u64>,
    /// ObjectUpdate blocks `objects::parse_full` did not read, by simulator
    /// and size: warned once each (issue #2747).
    rejected_full: std::collections::HashSet<(SocketAddr, usize)>,
    inventory_uploads: inventory_upload::Uploads,
    asset_imports: asset_imports::Imports,
    inventory_previews: inventory_preview::Previews,
    inventory_reads: Option<inventory_reads::Reader>,
    inventory_folder_scope: Arc<()>,
    script_transfers: scripts::ScriptTransfers,
    inventory_callbacks: HashMap<u32, (Instant, bool)>,
    inventory_copies: inventory_copies::Pending,
    attach_queue: attach_queue::AttachQueue,
    inventory_merchant_pending: bool,
    next_inventory_callback: u32,
    /// Bakes fetched from the simulator with `RequestImage` (`image_udp`).
    images: crate::image_udp::Fetch,
}

/// The packet counters the bandwidth asked is adjusted from.
fn packets_counted(stats: &NetStats) -> throttle::Counted {
    throttle::Counted {
        received: stats.packets_in.load(Ordering::Relaxed),
        lost: stats.packets_lost.load(Ordering::Relaxed),
    }
}

fn emit(sh: &Shared, ev: NetEvent) {
    let _ = sh.events.send(ev);
}

/// A folder made without AIS, known to the viewer before anything goes in
/// it (createNewCategoryCoro's updateCategory): the server's own updates
/// for the items then find their folder instead of Lost And Found.
/// The end of a SimulatorFeatures request: its answer is published, or on
/// failure World's features for the handle are reset when they may be
/// another circuit's (`replaces`), the circuit staying owed. Under the
/// gate's lock, held through the send: the region is retired after this
/// reaches the viewer, or nothing is sent.
fn finish_features(
    events: &crate::EventSender,
    live: &Mutex<bool>,
    answered: &AtomicBool,
    replaces: bool,
    handle: RegionHandle,
    answer: Option<NetEvent>,
) {
    let mut live = live.lock();
    if !*live {
        log::info!("SimulatorFeatures for region {handle:x} dropped: the region identity was retired");
        return;
    }
    *live = false;
    match answer {
        Some(answer) => {
            let _ = events.send(answer);
            answered.store(true, Ordering::Release);
        }
        None if replaces => {
            let _ = events.send(NetEvent::SimulatorFeaturesUnknown { handle });
        }
        None => {}
    }
}

fn announce_folder(events: &crate::EventSender, folder: crate::inventory::InvFolder) {
    let _ = events.send(NetEvent::InventoryUpdated {
        bulk: false,
        folders: vec![folder],
        items: Vec::new(),
    });
}

/// A `FetchInventory2` item read's timeout: the Legacy Viewer's
/// `initHttpRequest` (llinventorymodel.cpp, `setTransferTimeout(300)`).
/// Deliberate difference: one try, where llcorehttp retries on top.
const LEGACY_ITEM_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(300);

/// Items read, items the server says do not exist, and failed reads.
fn send_item_reads(events: &crate::EventSender, reads: crate::inventory::ais::ItemReads, attachment: bool, coalesced: bool) {
    if !reads.items.is_empty() {
        let _ = events.send(if attachment || coalesced {
            NetEvent::AttachmentInventoryItems {
                items: reads.items,
                coalesced,
            }
        } else {
            NetEvent::InventoryItems(reads.items)
        });
    }
    if !reads.missing.is_empty() {
        let _ = events.send(NetEvent::InventoryItemsMissing {
            items: reads.missing,
            attachment,
            coalesced,
        });
    }
    if !reads.failed.is_empty() {
        log::debug!("{} inventory item reads failed", reads.failed.len());
        let _ = events.send(NetEvent::InventoryItemsFailed {
            items: reads.failed,
            attachment,
            coalesced,
        });
    }
}

/// (simulator, number of the request, seed asked, its capabilities or why
/// they did not come)
type CapsSender = mpsc::UnboundedSender<(SocketAddr, u64, String, Result<HashMap<String, String>, String>)>;

/// One request of a seed capability, answered on the session loop
/// (on_seed_answer).
async fn resolve_seed_task(http: reqwest::Client, tx: CapsSender, addr: SocketAddr, ask: u64, seed: String, second_life: bool) {
    let alive = tx.clone();
    let r = caps::resolve_seed(&http, &seed, second_life, caps::SeedRetry::FIRESTORM, move || !alive.is_closed())
        .await
        .map_err(|e| e.to_string());
    let _ = tx.send((addr, ask, seed, r));
}

/// The names of the capabilities `new` grants and `old` did not, for the
/// log: the names only (a capability's URL is a secret), a dozen at most,
/// and none that is not written like a capability name.
fn new_capability_names(old: &HashMap<String, String>, new: &HashMap<String, String>) -> String {
    const SHOWN: usize = 12;
    let gained: Vec<&str> = new.keys().filter(|name| !old.contains_key(*name)).map(String::as_str).collect();
    let mut names: Vec<&str> = gained
        .iter()
        .copied()
        .filter(|name| name.len() <= 64 && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'))
        .collect();
    names.sort_unstable();
    names.truncate(SHOWN);
    let gained = gained.len();
    match (names.is_empty(), gained - names.len()) {
        (_, 0) => names.join(", "),
        (true, more) => format!("{more} more"),
        (false, more) => format!("{} and {more} more", names.join(", ")),
    }
}

fn ip_from_llsd(v: &Llsd) -> Option<Ipv4Addr> {
    match v {
        Llsd::Binary(b) if b.len() == 4 => Some(Ipv4Addr::new(b[0], b[1], b[2], b[3])),
        Llsd::String(s) => s.parse().ok(),
        Llsd::Integer(i) => Some(Ipv4Addr::from((*i as u32).to_be_bytes())),
        _ => None,
    }
}

/// Run one complete session (login .. logout/disconnect).
pub(crate) async fn run_session(sh: &Shared, req: LoginRequest, attempt: u64, cmd_rx: &mut mpsc::UnboundedReceiver<NetCommand>) {
    emit(
        sh,
        NetEvent::LoginProgress {
            message: aurora_i18n::tr!("session-connecting-to-login-server").into(),
            fraction: 0.1,
        },
    );
    // The proxy first (LLStartUp::startLLProxy, before the login): a proxy
    // that cannot be used stops here, before any request leaves.
    // Both waits stop on a cancel by hand (#5035): nothing has been sent to
    // the grid's simulators yet, and dropping the request ends it.
    let Some(proxy) = sh.login_cancel.until(attempt, proxy::start(sh)).await else {
        log::info!("login cancelled while starting the proxy");
        emit(sh, NetEvent::LoginCanceled);
        return;
    };
    let mut association = match proxy {
        Ok(association) => association,
        Err(error) => {
            emit(sh, login_failed(error));
            return;
        }
    };
    let Some(answer) = sh.login_cancel.until(attempt, login::login(&sh.login_http, &req)).await else {
        log::info!("login cancelled while waiting for the login server");
        emit(sh, NetEvent::LoginCanceled);
        return;
    };
    let login = match answer {
        Ok(l) => Arc::new(l),
        Err(e) => {
            // questions for the user (terms, a two-factor code, another
            // server, no encryption) are no failures, and the terms are long
            if !e.is_question() {
                log::warn!("login failed: {e}");
            }
            let (mfa, tos) = (matches!(e, LoginError::MfaRequired(_)), matches!(e, LoginError::TosRequired(_)));
            let critical = matches!(e, LoginError::CriticalMessage(_));
            let bad_credentials = matches!(&e, LoginError::Refused { reason, .. } if reason == "key");
            let previous_session = e.previous_session();
            // The grid's own words (LLLoginInstance shows the message as it
            // comes), without the "login refused (presence)" prefix.
            let error = match &e {
                LoginError::Refused { message, .. } if previous_session && !message.trim().is_empty() => message.trim().to_owned(),
                // the text to read or accept, as LLFloaterTOS shows it
                LoginError::TosRequired(message) | LoginError::CriticalMessage(message) if !message.trim().is_empty() => {
                    message.trim().to_owned()
                }
                _ => e.to_string(),
            };
            emit(
                sh,
                NetEvent::LoginFailed {
                    error,
                    mfa_required: mfa,
                    tos_required: tos,
                    critical_required: critical,
                    bad_credentials,
                    previous_session,
                    next_server: match &e {
                        LoginError::NextServer(server) => Some(server.clone()),
                        _ => None,
                    },
                    unencrypted_server: match e {
                        LoginError::Unencrypted(server) => Some(server),
                        _ => None,
                    },
                },
            );
            return;
        }
    };
    emit(sh, NetEvent::LoggedIn(login.clone()));
    emit(
        sh,
        NetEvent::LoginProgress {
            message: aurora_i18n::tr!("common-connecting-to-region").into(),
            fraction: 0.3,
        },
    );

    // the relay's family: an IPv6 proxy needs an IPv6 socket
    let ipv6 = association.as_ref().is_some_and(|a| a.relay().is_ipv6());
    let sock = match crate::circuit_socket::bind(ipv6).await {
        Ok(s) => {
            size_socket_buffers(&s);
            let s = Arc::new(s);
            Arc::new(match association.as_ref() {
                Some(a) => CircuitSocket::relayed(s, a.relay(), a.announced()),
                None => CircuitSocket::direct(s),
            })
        }
        Err(e) => {
            emit(
                sh,
                NetEvent::LoginFailed {
                    error: aurora_i18n::tr!("session-udp-bind-failed", e = format!("{}", e)),
                    mfa_required: false,
                    tos_required: false,
                    critical_required: false,
                    bad_credentials: false,
                    previous_session: false,
                    next_server: None,
                    unencrypted_server: None,
                },
            );
            return;
        }
    };

    // The session only learns the control flags from the changes handed to
    // it: start both sides from none, whatever the previous session left.
    *sh.controls.lock() = AgentControls::default();
    let (eq_tx, mut eq_rx) = mpsc::unbounded_channel();
    let (caps_tx, mut caps_rx) = mpsc::unbounded_channel();
    let (notecard_copy_tx, mut notecard_copy_rx) = mpsc::unbounded_channel();
    let (inventory_move_tx, mut inventory_move_rx) = mpsc::unbounded_channel();
    let (inventory_udp_tx, mut inventory_udp_rx) = mpsc::unbounded_channel();
    let (object_cache, mut object_cache_rx) = object_cache::ObjectCaches::new(sh.object_cache_dir.lock().clone(), &req.login_uri);
    let mut s = Session {
        sh,
        sock: sock.clone(),
        login: login.clone(),
        second_life: login::is_linden_login(&req.login_uri),
        sims: HashMap::new(),
        main: None,
        last_run_sent: None,
        eq_tx,
        caps_tx,
        agent_update: AgentUpdateRule::new(Instant::now()),
        control_flags: 0,
        one_shot: 0,
        cam_warned: false,
        far: FarStep::new(Instant::now()),
        refuse_neighbours: false,
        fov: DEFAULT_FOV,
        interest_list: InterestListMode::Default,
        interest_regions: Vec::new(),
        default_perms: DefaultPerms::default(),
        language_posted: Arc::default(),
        logout_started: None,
        finished: false,
        agent_moved: false,
        viewer_stats: Default::default(),
        render_info: crate::render_info::Schedule::new(Instant::now()),
        regions_visited: Default::default(),
        cam_requested_at: None,
        login_arrival: true,
        agent_parcel: None,
        pending_named_tp: None,
        object_cache,
        throttle: Throttle::new(sh.bandwidth_kbps.load(Ordering::Relaxed) as f32, Instant::now()).counting_from(packets_counted(&sh.stats)),
        social: Default::default(),
        tasks: Default::default(),
        login_tasks: Default::default(),
        ending: None,
        land: Default::default(),
        estate_invoice: Uuid::nil(),
        terrain_raw: Default::default(),
        decode_failures: HashMap::new(),
        udp_banned: udp_banned(login.raw["udp_blacklist"].as_str()),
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
        notecard_copy_tx,
        inventory_move_tx,
        inventory_udp_tx,
        appearance_serial: 0,
        appearance_queue: Default::default(),
        own_profile: None,
        notecard_copies: HashMap::new(),
        offer_hosts: Default::default(),
        inventory_merchant_pending: false,
        next_inventory_callback: 0,
        images: Default::default(),
    };

    log::info!(
        "simulator bandwidth: setting {:.0} kb/s, {:.0} asked at first ({:.0} for the objects)",
        s.throttle.setting(),
        s.throttle.asked(),
        throttle::group(s.throttle.asked())[4]
    );
    let addr = SocketAddr::V4(SocketAddrV4::new(login.sim_ip, login.sim_port));
    s.add_sim(addr, login.region_handle(), (login.region_size_x, login.region_size_y), true);
    s.set_main(addr, login.seed_capability.clone());
    s.complete_agent_movement(addr);

    let mut buf = vec![0u8; 16384];
    let mut tick = tokio::time::interval(Duration::from_millis(25));
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    while !s.finished {
        // What woke the loop is handled before anything else is read: the
        // longest of these is how long the circuits went unserved
        // (`NetStats::loop_busy`, in the "net summary" log line).
        let woke;
        tokio::select! {
            r = sock.recv_from(&mut buf) => {
                woke = Instant::now();
                match r {
                    Ok(Some((range, from))) => s.on_datagram(&buf[range], from),
                    Ok(None) => {}
                    Err(e) => {
                        // Windows reports ICMP port unreachable as recv errors.
                        log::debug!("udp recv error: {e}");
                    }
                }
            }
            _ = tick.tick() => {
                woke = Instant::now();
                s.tick();
            }
            _ = proxy::closed(&mut association) => {
                // the proxy ended the relay: the circuits are gone with it,
                // and nothing may go direct instead
                woke = Instant::now();
                log::warn!("SOCKS 5 control channel closed: session ended");
                s.finish(NetEvent::Disconnected {
                        reason: aurora_i18n::tr!("proxy-socks-lost").into(),
                        lost: true,
                    });
            }
            c = cmd_rx.recv() => {
                woke = Instant::now();
                match c {
                    Some(c) => s.on_command(c),
                    None => break,
                }
            }
            Some(m) = eq_rx.recv() => {
                woke = Instant::now();
                match m {
                    EqMessage::Event(e) => s.on_eq_event(e),
                    EqMessage::Lost(sim, queue) => s.on_eq_lost(sim, queue),
                    EqMessage::Answer(answer) => emit(s.sh, *answer),
                }
            }
            Some((addr, ask, seed, caps)) = caps_rx.recv() => {
                woke = Instant::now();
                s.on_seed_answer(addr, ask, &seed, caps);
            }
            Some((callback, result)) = notecard_copy_rx.recv() => {
                woke = Instant::now();
                s.notecard_copy_http(callback, result);
            }
            Some(request) = inventory_move_rx.recv() => {
                woke = Instant::now();
                s.inventory_move(request);
            }
            Some(request) = inventory_udp_rx.recv() => {
                woke = Instant::now();
                s.inventory_udp(request);
            }
            Some(file) = object_cache_rx.recv() => {
                woke = Instant::now();
                s.on_object_cache_loaded(file);
            }
        }
        sh.stats.loop_busy(woke);
    }
    s.tell_end().await;
    s.object_cache.save();
    sh.stats.connectivity.observe(Instant::now(), None);
    s.end(Instant::now());
    // The next session reads the files this one leaves.
    s.object_cache.flush().await;
}

/// Buffers Firestorm asks for its socket (`RECEIVE_BUFFER_SIZE` and
/// `SEND_BUFFER_SIZE`, llmessage/net.cpp).
const RECEIVE_BUFFER_SIZE: usize = 800_000;
const SEND_BUFFER_SIZE: usize = 200_000;

/// Sizes the buffers of the circuits' socket like Firestorm's `start_net`.
/// The system's default (64 KiB on Windows) holds a few dozen datagrams of
/// object updates: on arrival the region and its neighbours send theirs at
/// once, and what does not fit is lost — resent a second later when it was
/// reliable, gone when it was a position update. Returns (receive, send) as
/// obtained.
fn size_socket_buffers(sock: &UdpSocket) -> (usize, usize) {
    let sock = socket2::SockRef::from(sock);
    let sizes = |sock: &socket2::SockRef| (sock.recv_buffer_size().unwrap_or(0), sock.send_buffer_size().unwrap_or(0));
    let before = sizes(&sock);
    if let Err(e) = sock.set_recv_buffer_size(RECEIVE_BUFFER_SIZE) {
        log::warn!("udp socket: receive buffer not resized ({e})");
    }
    if let Err(e) = sock.set_send_buffer_size(SEND_BUFFER_SIZE) {
        log::warn!("udp socket: send buffer not resized ({e})");
    }
    let after = sizes(&sock);
    log::info!(
        "udp socket buffers: receive {} bytes (system default {}), send {} bytes (system default {})",
        after.0,
        before.0,
        after.1,
        before.1
    );
    after
}

impl Session<'_> {
    fn agent_id(&self) -> uuid::Uuid {
        self.login.agent_id
    }
    fn session_id(&self) -> uuid::Uuid {
        self.login.session_id
    }

    fn send<M: Msg>(&mut self, addr: SocketAddr, msg: &M, reliable: bool) {
        if let Some(sim) = self.sims.get_mut(&addr) {
            let _ = sim.circuit.send(&self.sock, &self.sh.stats, msg, reliable);
        }
    }

    /// AgentFOV with the camera's real vertical angle
    /// (LLViewerCamera::setView: GenCounter 0, reliable).
    fn send_fov(&mut self, to: SocketAddr) {
        let fov = agent_fov(self.agent_id(), self.session_id(), self.login.circuit_code, self.fov);
        self.send(to, &fov, true);
    }

    /// What the Second Life viewer asks once the login region confirmed the
    /// arrival, and never again at a teleport or a crossing
    /// (process_agent_movement_complete sends none of it): the L$ balance and
    /// the groups (llstartup.cpp, STATE_INVENTORY_SEND:
    /// LLStatusBar::sendMoneyBalanceRequest,
    /// LLAgent::sendAgentDataUpdateRequest). The economy data only off Second
    /// Life, as Firestorm (llstartup.cpp, "OpenSim legacy economy support"):
    /// the Second Life viewer never asks for it. The viewing angle is not
    /// here: AgentFOV goes to the agent's region when the angle changes and
    /// at no other time (LLViewerCamera::setView, `NetCommand::SetFov`).
    fn send_login_requests(&mut self, to: SocketAddr) {
        let mut balance = MoneyBalanceRequest::default();
        balance.agent_data.agent_id = self.agent_id();
        balance.agent_data.session_id = self.session_id();
        self.send(to, &balance, true);
        let mut groups = AgentDataUpdateRequest::default();
        groups.agent_data.agent_id = self.agent_id();
        groups.agent_data.session_id = self.session_id();
        self.send(to, &groups, true);
        if !self.second_life {
            self.send(to, &EconomyDataRequest::default(), true);
        }
    }

    fn send_main<M: Msg>(&mut self, msg: &M, reliable: bool) {
        if let Some(a) = self.main {
            self.send(a, msg, reliable);
        }
    }

    /// The session ends, for this reason; the loop then tells it.
    fn finish(&mut self, ending: NetEvent) {
        self.ending.get_or_insert(ending);
        self.finished = true;
    }

    /// The viewer told that the session has ended, after the last word of
    /// its requests: they are stopped first, and waited for.
    async fn tell_end(&mut self) {
        // (the features requests are the circuits' own)
        for sim in self.sims.values_mut() {
            sim.cancel_features();
        }
        self.login_tasks.shutdown().await;
        if let Some(ending) = self.ending.take() {
            emit(self.sh, ending);
        }
    }

    /// Once the session's loop is over (logout, lost connection, login
    /// abandoned, arrival timed out): the circuits end here. The Second Life
    /// viewer never sends CloseCircuit (it only handles one, close_circuit
    /// in llmessage/message.cpp): its quit relies on LogoutRequest and
    /// LogoutReply (LLAppViewer::sendLogoutRequest, process_logout_reply's
    /// forceQuit), and LLMessageSystem::disableCircuit forgets a circuit
    /// locally. Aurora sent one on every circuit, which made a simulator
    /// drop the agent or its child presence at once where it would have
    /// timed them out (#5950). What it still sends is the last ack pass of
    /// the frame that ended the session ([`Circuit::flush_collected_acks`]):
    /// the acks that waited past the collection time at `now`, as
    /// PacketAck.
    fn end(&mut self, now: Instant) {
        for (addr, sim) in &mut self.sims {
            let acked = sim.circuit.flush_collected_acks(now, &self.sock, &self.sh.stats);
            log::debug!("circuit {addr} ended{}", if acked { " (its last acks sent)" } else { "" });
        }
        self.sh.stats.sim_count.store(0, Ordering::Relaxed);
        *self.sh.stats.simulator_motion.lock() = Default::default();
        self.sh.stats.simulators.lock().clear();
    }

    /// LLAppViewer::sendLogoutRequest: the region ends this session.
    fn send_logout_request(&mut self) {
        let mut m = LogoutRequest::default();
        m.agent_data.agent_id = self.agent_id();
        m.agent_data.session_id = self.session_id();
        self.send_main(&m, true);
    }

    /// `login`: the first region of the session, whose UseCircuitCode has
    /// llstartup.cpp's own resend policy.
    /// Close the circuit of another entry holding `handle`, as
    /// LLWorld::addRegion (Second Life viewer, indra/newview/llworld.cpp)
    /// removes the old region before creating the new one: a neighbour
    /// restarted on another host keeps one circuit per handle, and
    /// `sim_for_handle` has one answer. The agent's own region is left
    /// alone (there removeRegion disconnects). `addr` is the entry the
    /// announcement is for: it is the one taking the handle.
    fn close_handle_holder(&mut self, handle: RegionHandle, addr: SocketAddr) {
        // (every one: two retained neighbours can hold the same handle)
        let replaced: Vec<SocketAddr> = self
            .sims
            .iter()
            .filter(|(old, sim)| **old != addr && sim.handle == handle && self.main != Some(**old))
            .map(|(old, _)| *old)
            .collect();
        for old in replaced {
            log::warn!("region {handle:x} announced on {addr}: its circuit to {old} is closed");
            self.remove_sim(old);
        }
    }

    fn add_sim(&mut self, addr: SocketAddr, handle: RegionHandle, size: (u32, u32), login: bool) {
        if self.sims.contains_key(&addr) {
            return;
        }
        self.close_handle_holder(handle, addr);

        let mut sim = Sim::new(addr, handle);
        sim.size = size;
        self.sims.insert(addr, sim);
        let m = self.use_circuit_code();
        if let Some(sim) = self.sims.get_mut(&addr) {
            let policy = if login { Resend::LOGIN_USE_CIRCUIT_CODE } else { Resend::DEFAULT };
            let seq = sim.circuit.send_reliable_with(&self.sock, &self.sh.stats, &m, policy);
            sim.ucc_seq = Some(seq);
            sim.ucc_sent_at = Instant::now();
            sim.ucc_login = login;
        }
        transition::link(|| format!("UseCircuitCode sent to region {} ({addr})", transition::grid(handle)));
        self.sh.stats.sim_count.store(self.sims.len() as u32, Ordering::Relaxed);
    }

    fn use_circuit_code(&self) -> UseCircuitCode {
        let mut m = UseCircuitCode::default();
        m.circuit_code.code = self.login.circuit_code;
        m.circuit_code.session_id = self.session_id();
        m.circuit_code.id = self.agent_id();
        m
    }

    /// UseCircuitCode once more to a simulator whose circuit is already
    /// open. process_enable_simulator (llworld.cpp) and
    /// process_teleport_finish (llviewermessage.cpp) send it every time,
    /// whether LLWorld::addRegion knew the region or not: a simulator hears
    /// from the viewer each time it is announced (on the grid a region
    /// repeats EnableSimulator for each neighbour about once a minute).
    /// Nothing waits for this one's acknowledgement: the circuit is up.
    fn use_circuit_again(&mut self, addr: SocketAddr, why: &str) {
        let m = self.use_circuit_code();
        let Some(sim) = self.sims.get_mut(&addr) else {
            return;
        };
        sim.circuit.send_reliable_with(&self.sock, &self.sh.stats, &m, Resend::DEFAULT);
        log::debug!("UseCircuitCode sent again to region {:x} ({why})", sim.handle);
        transition::link(|| {
            format!(
                "UseCircuitCode sent again to region {} ({addr}): {why}",
                transition::grid(sim.handle)
            )
        });
    }

    /// The agent's region moves to `addr`: every other circuit on its handle
    /// (a retained neighbour, whichever main came before) loses its
    /// SimulatorFeatures request, whose answer would replace the new main's
    /// in World, and owes its features and region info if it becomes main
    /// again.
    ///
    /// The new main owes its own too when another circuit shares its
    /// handle: World may hold that one's, even when the new main never had
    /// its own deferred (a circuit added after them, before its
    /// capabilities and its handshake came).
    fn region_to_new_main(&mut self, addr: SocketAddr) {
        let Some(handle) = self.sims.get(&addr).map(|sim| sim.handle) else {
            return;
        };
        let mut shared = false;
        for (_, sim) in self.sims.iter_mut().filter(|(other, sim)| **other != addr && sim.handle == handle) {
            sim.cancel_features();
            sim.owe_features();
            sim.handshake_owed = true;
            shared = true;
        }
        if shared && let Some(sim) = self.sims.get_mut(&addr) {
            // (a request of its own still running makes them good)
            if !*sim.features_live.lock() {
                sim.owe_features();
            }
            sim.handshake_owed = true;
        }
    }

    fn set_main(&mut self, addr: SocketAddr, seed: String) {
        let changed = self.main != Some(addr);
        if changed {
            self.region_to_new_main(addr);
        }
        if changed {
            self.inventory_folder_scope = Arc::default();
            // A retained neighbour can become main again with the same
            // seed before the viewer has processed either handoff.
            if let Some(previous) = self.main.and_then(|old| self.sims.get_mut(&old)) {
                previous.bake_destination = crate::local_bakes::Destination::new(previous.handle);
            }
        }
        self.main = Some(addr);
        let reset = self.set_seed(addr, seed);
        // its event queue gave up while it was a neighbour: the agent's
        // region cannot do without. The reference leaves it stopped, and the
        // session goes on without teleports nor IM sessions; one that gives
        // up again ends the session (on_eq_lost). (A new seed has cleared the
        // capabilities: theirs starts one.)
        if changed
            && let Some(sim) = self.sims.get_mut(&addr)
            && sim.eq_lost.load(Ordering::Acquire)
            && let Some(url) = sim.caps.get("EventQueueGet").cloned()
        {
            sim.start_event_queue(addr, url, self.sh, &self.eq_tx);
        }
        // features owed (deferred, cancelled or replaced by another circuit
        // on its handle): asked with the capabilities it kept; without them
        // (a new seed clears them) World's, another circuit's, are reset
        // until its seed's answer asks them (on_caps)
        if let Some(sim) = self.sims.get(&addr)
            && sim.features_to_ask()
        {
            let handle = sim.handle;
            match sim.caps.get("SimulatorFeatures").cloned() {
                Some(url) => self.request_features(addr, handle, url),
                None if reset => {}
                None => emit(self.sh, NetEvent::SimulatorFeaturesUnknown { handle }),
            }
        }
        // its region info, held back or replaced by another circuit's
        if self.sims.get(&addr).is_some_and(|sim| sim.handshake_owed) {
            self.publish_handshake(addr);
        }
        if changed {
            self.sync_inventory_reader(false);
            self.agent_parcel = None;
            if let Some(sim) = self.sims.get_mut(&addr) {
                sim.pending_voice = None;
            }
            // capabilities of a neighbour we already know: no new caps event
            if self.sims.get(&addr).is_some_and(|s| !s.caps.is_empty()) {
                self.request_environment(None);
            }
        }
        let handle = self.sims.get(&addr).map_or(0, |sim| sim.handle);
        self.publish_motion();
        emit(self.sh, NetEvent::MainRegionChanged { handle });
    }

    /// LLViewerRegion::setSeedCapability. A new seed drops the capabilities
    /// until its own arrive: a request sent meanwhile on the old ones could
    /// fail, inventory and outfit changes first. The same seed again is
    /// asked a second time (requestBaseCapabilitiesCompleteCoro): the first
    /// answer of a neighbour lacks the inventory capabilities, and the
    /// crossing or EstablishAgentCommunication that makes it the agent's
    /// region repeats its seed (#750). Every seed (login,
    /// EstablishAgentCommunication, TeleportFinish, CrossedRegion) gets the
    /// scheme libcurl would guess here, so one seed has one spelling.
    ///
    /// A features request still running used the old seed's capability: a
    /// new seed cancels it at once, though its own request may wait
    /// (`ask_seed`). World's features of the handle, another circuit's or
    /// those the old seed gave, are reset: nothing else would replace them
    /// if the new seed lacks the capability. True when it reset them.
    fn set_seed(&mut self, addr: SocketAddr, seed: String) -> bool {
        let Some(sim) = self.sims.get_mut(&addr) else {
            return false;
        };
        let seed = crate::curl_url::ensure_scheme_owned(seed);
        // set_main also comes through here for an already connected
        // neighbour. Publish its identity before any requests from it.
        if sim.bake_destination.handle != sim.handle || sim.seed.as_ref().is_some_and(|old| old != &seed) {
            sim.bake_destination = crate::local_bakes::Destination::new(sim.handle);
        }
        let changed = sim.seed.as_ref() != Some(&seed);
        let handle = sim.handle;
        let mut stale = false;
        if changed {
            // (asked, or published and not replaced by another circuit's)
            stale = *sim.features_live.lock() || sim.features_answered.load(Ordering::Acquire);
            sim.cancel_features();
            if stale {
                sim.owe_features();
            }
            sim.seed = Some(seed);
            sim.caps_requested = false;
            sim.seed_ask = None;
            sim.seed_ask_again = None;
            sim.caps = Arc::default();
            if let Some(old) = sim.caps_again_task.take() {
                old.abort();
            }
        }
        if self.main == Some(addr) {
            emit(self.sh, sim.bake_event());
            if changed {
                self.inventory_folder_scope = Arc::default();
                self.sync_inventory_reader(false);
            }
        }
        let reset = stale && !self.shadows_main(addr, handle);
        if reset {
            emit(self.sh, NetEvent::SimulatorFeaturesUnknown { handle });
        }
        self.ask_seed(addr);
        reset
    }

    /// The request of the seed `set_seed` just took: the first one, or the
    /// same seed again when it was asked before. While CompleteAgentMovement
    /// waits to go to that region the request waits with it, and
    /// `send_complete_agent_movement` starts it: process_crossed_region and
    /// process_teleport_finish (Second Life viewer,
    /// indra/newview/llviewermessage.cpp, originally LGPL 2.1) call
    /// send_complete_agent_movement, then setSeedCapability. A seed that
    /// reaches the region before it has taken the agent in is answered as a
    /// neighbour's, without the inventory API (#5740).
    fn ask_seed(&mut self, addr: SocketAddr) {
        let Some(sim) = self.sims.get_mut(&addr) else {
            return;
        };
        if sim.pending_cam {
            sim.seed_after_cam = true;
            return;
        }
        sim.seed_after_cam = false;
        if sim.caps_requested {
            self.request_caps_again(addr);
        } else {
            // never asked, or given up before: asked from the start
            self.request_caps(addr);
        }
    }

    /// Queue CompleteAgentMovement until UseCircuitCode is acknowledged
    /// (llstartup.cpp waits for gGotUseCircuitCodeAck).
    fn complete_agent_movement(&mut self, addr: SocketAddr) {
        if let Some(sim) = self.sims.get_mut(&addr) {
            sim.pending_cam = true;
        }
        self.cam_requested_at = Some(Instant::now());
        self.cam_warned = false;
    }

    fn send_complete_agent_movement(&mut self, addr: SocketAddr) {
        self.last_run_sent = None;
        transition::step(|| format!("CompleteAgentMovement sent to region {}", transition::grid(self.handle_of(addr))));
        let mut m = CompleteAgentMovement::default();
        m.agent_data.agent_id = self.agent_id();
        m.agent_data.session_id = self.session_id();
        m.agent_data.circuit_code = self.login.circuit_code;
        self.send(addr, &m, true);

        self.send_throttle(addr);

        let mut hw = AgentHeightWidth::default();
        hw.agent_data.agent_id = self.agent_id();
        hw.agent_data.session_id = self.session_id();
        hw.agent_data.circuit_code = self.login.circuit_code;
        hw.height_width_block.height = 1080;
        hw.height_width_block.width = 1920;
        self.send(addr, &hw, true);

        // the seed that waited for this message (`ask_seed`)
        if self.sims.get(&addr).is_some_and(|sim| sim.seed_after_cam) {
            self.ask_seed(addr);
        }
    }

    /// AgentThrottle: what this simulator may send per second on each
    /// channel (LLViewerThrottleGroup::sendToSim).
    fn send_throttle(&mut self, addr: SocketAddr) {
        self.sh
            .stats
            .throttle_asked_kbps
            .store(self.throttle.asked() as u32, Ordering::Relaxed);
        let mut t = AgentThrottle::default();
        t.agent_data.agent_id = self.agent_id();
        t.agent_data.session_id = self.session_id();
        t.agent_data.circuit_code = self.login.circuit_code;
        t.throttle.gen_counter = 0;
        t.throttle.throttles = self.throttle.bits_per_second().iter().flat_map(|f| f.to_le_bytes()).collect();
        self.send(addr, &t, true);
    }

    /// The bandwidth asked follows the setting, and the link every five
    /// seconds (LLViewerThrottle::updateDynamicThrottle); a change goes to
    /// the agent's simulator, as Firestorm's does.
    fn update_throttle(&mut self, now: Instant) {
        let setting = self.sh.bandwidth_kbps.load(Ordering::Relaxed) as f32;
        let mut changed = false;
        if setting != self.throttle.setting() {
            self.throttle = Throttle::new(setting, now).counting_from(packets_counted(&self.sh.stats));
            log::info!("simulator bandwidth: setting {setting:.0} kb/s, {:.0} asked", self.throttle.asked());
            changed = true;
        }
        self.throttle.note_backlog(self.sh.events.waiting());
        if let Some(lost) = self.throttle.update_from(now, packets_counted(&self.sh.stats)) {
            log::info!(
                "simulator bandwidth: {:.0} kb/s asked ({lost:.1} % of the packets lost in the last 5 s, {} events waiting)",
                self.throttle.asked(),
                self.sh.events.waiting()
            );
            changed = true;
        }
        if changed && let Some(main) = self.main {
            self.send_throttle(main);
        }
    }

    fn request_caps(&mut self, addr: SocketAddr) {
        let Some(sim) = self.sims.get_mut(&addr) else {
            return;
        };
        let Some(seed) = sim.seed.clone() else {
            return;
        };
        if sim.caps_requested || seed.is_empty() {
            return;
        }
        sim.caps_requested = true;
        let ask = caps::next_queue();
        sim.seed_ask = Some(ask);
        sim.caps_asked_at = Some(Instant::now());
        transition::step(|| format!("seed capability asked of region {}", transition::grid(sim.handle)));
        let http = self.sh.caps_http.clone();
        let tx = self.caps_tx.clone();
        // (one request per simulator: a new seed takes the place of the old)
        if let Some(old) = sim.caps_task.take() {
            old.abort();
        }
        sim.cancel_features();
        sim.caps_task = Some(tokio::spawn(resolve_seed_task(http, tx, addr, ask, seed, self.second_life)));
    }

    /// The seed the region already had, asked again beside the first
    /// request (which keeps going): on_caps keeps the larger answer.
    fn request_caps_again(&mut self, addr: SocketAddr) {
        let Some(sim) = self.sims.get_mut(&addr) else {
            return;
        };
        let Some(seed) = sim.seed.clone().filter(|s| !s.is_empty()) else {
            return;
        };
        transition::step(|| format!("seed capability asked again of region {} (same seed)", transition::grid(sim.handle)));
        let http = self.sh.caps_http.clone();
        let tx = self.caps_tx.clone();
        if let Some(old) = sim.caps_again_task.take() {
            old.abort();
        }
        let ask = caps::next_queue();
        sim.seed_ask_again = Some(ask);
        sim.caps_again_task = Some(tokio::spawn(resolve_seed_task(http, tx, addr, ask, seed, self.second_life)));
    }

    // The viewer keys regions by handle. A previous simulator retained
    // as a neighbour must not replace or remove the current region's map.
    fn shadows_main(&self, addr: SocketAddr, handle: RegionHandle) -> bool {
        self.main
            .is_some_and(|main| main != addr && self.sims.get(&main).is_some_and(|sim| sim.handle == handle))
    }

    /// The answer of the seed request `ask`, awaited no more. One whose place
    /// another took had sent it already: it is read, and the other awaited.
    fn on_seed_answer(&mut self, addr: SocketAddr, ask: u64, seed: &str, r: Result<HashMap<String, String>, String>) {
        if let Some(sim) = self.sims.get_mut(&addr) {
            sim.seed_ask.take_if(|awaited| *awaited == ask);
            sim.seed_ask_again.take_if(|awaited| *awaited == ask);
        }
        self.on_caps(addr, seed, r);
    }

    fn on_caps(&mut self, addr: SocketAddr, seed: &str, r: Result<HashMap<String, String>, String>) {
        // the region has another seed since: the answer of a stale request
        // (mHttpResponderID in LLViewerRegionImpl::requestBaseCapabilitiesCoro)
        if self.sims.get(&addr).is_some_and(|sim| sim.seed.as_deref() != Some(seed)) {
            log::info!("capabilities for {addr}: answer to a previous seed ignored");
            return;
        }
        // a second answer to the seed: it replaces the capabilities only
        // when it grants more (requestBaseCapabilitiesCompleteCoro); an
        // event queue and region features already there keep going
        if let Some(sim) = self.sims.get_mut(&addr)
            && !sim.caps.is_empty()
        {
            match r {
                Ok(caps) if caps.len() > sim.caps.len() => {
                    log::info!(
                        "{} capabilities for {} ({}) asked again, {} before; new: {}",
                        caps.len(),
                        addr,
                        sim.name,
                        sim.caps.len(),
                        new_capability_names(&sim.caps, &caps)
                    );
                    transition::step(|| {
                        format!(
                            "seed capability of region {} asked again: {} capabilities, {} before",
                            transition::grid(sim.handle),
                            caps.len(),
                            sim.caps.len()
                        )
                    });
                    // ModifyRegion granted only now: the handshake could not ask it
                    let modify_new = !sim.caps.contains_key("ModifyRegion") && caps.contains_key("ModifyRegion");
                    let caps = Arc::new(caps);
                    let inventory_cap_changed = [
                        "InventoryAPIv3",
                        "LibraryAPIv3",
                        "FetchInventoryDescendents2",
                        "FetchLibDescendents2",
                    ]
                    .iter()
                    .any(|name| sim.caps.get(*name) != caps.get(*name));
                    // the features, owed or never asked (the first answer
                    // lacked their capability), are asked with this one
                    let features = caps
                        .get("SimulatorFeatures")
                        .filter(|_| sim.features_to_ask() || !sim.caps.contains_key("SimulatorFeatures"))
                        .cloned();
                    let queue = caps
                        .get("EventQueueGet")
                        .filter(|_| !sim.caps.contains_key("EventQueueGet"))
                        .cloned();
                    sim.caps = caps.clone();
                    if let Some(url) = queue {
                        sim.start_event_queue(addr, url, self.sh, &self.eq_tx);
                    }
                    let handle = sim.handle;
                    let terrain_handle = (sim.handshake_seen && modify_new).then_some(handle);
                    if self.main == Some(addr) {
                        if inventory_cap_changed {
                            self.inventory_folder_scope = Arc::default();
                        }
                        self.sync_inventory_reader(true);
                    }
                    if !self.shadows_main(addr, handle) {
                        emit(self.sh, NetEvent::Capabilities { handle, caps });
                    }
                    if let Some(handle) = terrain_handle {
                        self.request_terrain_transforms(handle);
                    }
                    if let Some(url) = features {
                        if self.shadows_main(addr, handle) {
                            if let Some(sim) = self.sims.get_mut(&addr) {
                                sim.owe_features();
                            }
                        } else {
                            self.request_features(addr, handle, url);
                        }
                    }
                }
                Ok(caps) => log::info!("{} capabilities for {addr} asked again, {} kept", caps.len(), sim.caps.len()),
                Err(e) => log::warn!("capabilities for {addr} asked again failed, {} kept: {e}", sim.caps.len()),
            }
            if self.sims.get(&addr).is_some_and(|sim| !sim.caps.contains_key("EventQueueGet")) {
                self.old_event_queue_lost(addr);
            }
            self.schedule_inventory_api_retry(addr);
            return;
        }
        let caps = match r {
            Ok(c) => c,
            Err(e) => {
                log::warn!("capabilities for {addr} failed for good: {e}");
                transition::step(|| format!("seed capability of region {} failed: {e}", transition::grid(self.handle_of(addr))));
                // asked again when the region is entered again
                // (set_main), not before: every attempt was made
                if let Some(sim) = self.sims.get_mut(&addr) {
                    sim.caps_requested = false;
                }
                if self.main == Some(addr) {
                    self.sync_inventory_reader(true);
                    emit(
                        self.sh,
                        NetEvent::Alert {
                            message: aurora_i18n::tr!(
                                "session-region-capabilities-are-unavailable-textures-inventory-and-teleports-will",
                                e = e.to_string()
                            ),
                        },
                    );
                    self.old_event_queue_lost(addr);
                }
                return;
            }
        };
        let Some(sim) = self.sims.get_mut(&addr) else {
            return;
        };
        log::info!("{} capabilities for {} ({})", caps.len(), addr, sim.name);
        transition::step(|| {
            format!(
                "seed capability of region {}: {} capabilities in {:.0} ms",
                transition::grid(sim.handle),
                caps.len(),
                sim.caps_asked_at.map_or(0.0, |t| t.elapsed().as_secs_f32() * 1000.0)
            )
        });
        if let Some(eq) = caps.get("EventQueueGet").cloned() {
            sim.start_event_queue(addr, eq, self.sh, &self.eq_tx);
        }
        let caps = Arc::new(caps);
        sim.caps = caps.clone();
        if !caps.contains_key("EventQueueGet") {
            self.old_event_queue_lost(addr);
        }
        let Some(sim) = self.sims.get_mut(&addr) else {
            return;
        };
        let handle = sim.handle;
        let features = caps.get("SimulatorFeatures").cloned().map(|u| (handle, u));
        let terrain_handle = sim.handshake_seen.then_some(handle);
        if self.main == Some(addr) {
            self.sync_inventory_reader(true);
        }
        if !self.shadows_main(addr, handle) {
            emit(self.sh, NetEvent::Capabilities { handle, caps });
        }
        // LLAvatarRenderInfoAccountant::scanNewRegion (setCapabilitiesReceived)
        self.render_info.new_region(handle, Instant::now());
        if let Some(handle) = terrain_handle {
            self.request_terrain_transforms(handle);
        }
        // (not for a neighbour holding the agent's region's handle: its
        // answer would replace that region's features in World; owed until
        // it becomes main)
        if let Some((handle, url)) = features {
            if self.shadows_main(addr, handle) {
                if let Some(sim) = self.sims.get_mut(&addr) {
                    sim.owe_features();
                }
            } else {
                self.request_features(addr, handle, url);
            }
        }
        if self.sims.get(&addr).is_some_and(|s| self.interest_regions.contains(&s.handle)) {
            self.post_interest_list(addr);
        }
        if self.main == Some(addr) {
            self.post_agent_language_once();
            // LLViewerRegion::setCapabilitiesReceived: sendInitialPerms,
            // until one post has succeeded this session
            if self.default_perms.masks.is_some() && !self.default_perms.sent.load(Ordering::Relaxed) {
                self.post_default_perms();
            }
            // LLEnvironment::onRegionChange -> requestRegion once caps arrive
            self.request_environment(None);
            // LLAgent::capabilityReceivedCallback: the 360° snapshot's mode
            // again for the agent's region
            if self.interest_list != InterestListMode::Default {
                self.post_interest_list(addr);
            }
            if self.inventory_merchant_pending {
                self.inventory_merchant_pending = false;
                self.on_command(NetCommand::RequestInventoryMerchant);
            }
        }
        self.schedule_inventory_api_retry(addr);
    }

    /// Second Life grants the inventory API (AIS) to the region the agent is
    /// in: an answer without it was given as to a neighbour, the seed having
    /// reached the region before it took the agent in (#5740). No inventory
    /// change can be sent until it comes (`fetch_without_ais`), so the seed
    /// is asked again, a few times at most (`INVENTORY_API_RETRIES`). The
    /// Second Life viewer asks a repeated seed once
    /// (LLViewerRegionImpl::requestBaseCapabilitiesCompleteCoro,
    /// indra/newview/llviewerregion.cpp) and keeps what it has: these extra
    /// requests are Aurora's, made only where its inventory would stay
    /// unavailable for the whole stay in the region.
    fn schedule_inventory_api_retry(&mut self, addr: SocketAddr) {
        if !self.second_life || self.main != Some(addr) {
            return;
        }
        let Some(sim) = self.sims.get_mut(&addr) else {
            return;
        };
        if sim.caps.is_empty() || sim.caps.contains_key("InventoryAPIv3") {
            sim.inventory_api_retry_at = None;
            return;
        }
        match INVENTORY_API_RETRIES.get(sim.inventory_api_retries) {
            Some(delay) => sim.inventory_api_retry_at = Some(Instant::now() + *delay),
            None => log::warn!(
                "capabilities for {addr} ({}): no inventory API after {} more requests, inventory changes stay unavailable there",
                sim.name,
                sim.inventory_api_retries
            ),
        }
    }

    /// The request `schedule_inventory_api_retry` planned, once the region
    /// has confirmed the arrival (AgentMovementComplete): asked before, the
    /// seed would be answered as to a neighbour again.
    fn retry_inventory_api(&mut self, now: Instant) {
        if !self.agent_moved {
            return;
        }
        let Some(addr) = self.main else {
            return;
        };
        let Some(sim) = self.sims.get_mut(&addr) else {
            return;
        };
        if sim.pending_cam || sim.seed_after_cam || sim.inventory_api_retry_at.is_none_or(|at| now < at) {
            return;
        }
        // a request still out: its answer decides
        if sim.caps_again_task.as_ref().is_some_and(|task| !task.is_finished()) {
            return;
        }
        sim.inventory_api_retry_at = None;
        sim.inventory_api_retries += 1;
        log::info!(
            "capabilities for {addr} ({}): no inventory API in the answer, seed asked again ({} of {})",
            sim.name,
            sim.inventory_api_retries,
            INVENTORY_API_RETRIES.len()
        );
        self.request_caps_again(addr);
    }

    /// SimulatorFeatures (LLViewerRegion::requestSimulatorFeatures): the voice
    /// server type, hover support and RenderMaterials limits.
    fn request_features(&mut self, addr: SocketAddr, handle: RegionHandle, url: String) {
        if !self.sims.contains_key(&addr) {
            return;
        }
        // this answer replaces what World has for the handle: every other
        // circuit on it owes its own again, and its request still running
        // is cancelled, so that it cannot answer after this one
        let mut shared = false;
        for (other, sim) in self.sims.iter_mut() {
            if *other != addr && sim.handle == handle {
                shared = true;
                sim.cancel_features();
                sim.owe_features();
            }
        }
        let Some(sim) = self.sims.get_mut(&addr) else { return };
        // World may hold another circuit's (one on the handle now, or one
        // that left it): reset now, so that its grid or its attachment limit
        // does not pass for this one's until the answer comes, and again if
        // this request fails
        let replaces = shared || sim.owes_features();
        if replaces {
            emit(self.sh, NetEvent::SimulatorFeaturesUnknown { handle });
        }
        sim.cancel_features();
        // owed until the answer is published
        sim.owe_features();
        let answered = sim.features_answered.clone();
        let live = Arc::new(Mutex::new(true));
        sim.features_live = live.clone();
        let http = self.sh.caps_http.clone();
        let events = self.sh.events.clone();
        sim.features_task = Some(tokio::spawn(async move {
            let answer = match caps::simulator_features(&http, &url, caps::SeedRetry::SIMULATOR_FEATURES).await {
                Ok(v) => {
                    let voice_server_type = v["VoiceServerType"].to_string_value();
                    let rate = &v["RenderMaterialsCapability"];
                    let materials_rate = (!rate.is_undef()).then(|| rate.as_f32());
                    let max = &v["MaxMaterialsPerTransaction"];
                    let materials_max = (!max.is_undef()).then(|| max.as_u32());
                    let avatar_hover_height = v["AvatarHoverHeightEnabled"].as_bool();
                    let lsl_syntax_id = v["LSLSyntaxId"].as_uuid();
                    let lua_scripts = v["LuaScriptsEnabled"].as_bool();
                    let group_chat_post_links = v["GroupChatPostLinksEnabled"].as_bool();
                    let game_control = v["GameControlEnabled"].as_bool();
                    // OpenSim names MaxAgentAttachments at the top level
                    // (LLAgentBenefits::getAttachmentLimit); Second Life does not.
                    let max_agent_attachments = crate::types::max_agent_attachments(&v);
                    // an OpenSim grid's status feed and page
                    // (LFSimFeatureHandler::setSupportedFeatures)
                    let extras = &v["OpenSimExtras"];
                    let grid_status_feed = extras["GridStatusRSS"].to_string_value();
                    let grid_status_page = extras["GridStatus"].to_string_value();
                    let currency_base_uri = extras["currency-base-uri"].to_string_value();
                    let opensim = crate::types::OpenSimExtras::from_llsd(extras);
                    let currency_symbol = extras["currency"].to_string_value();
                    let export_supported = extras["ExportSupported"].as_bool();
                    log::info!("SimulatorFeatures received: avatar hover height {avatar_hover_height}");
                    Some(NetEvent::SimulatorFeatures {
                        handle,
                        animated_object_max_tris: v["AnimatedObjects"]["AnimatedObjectMaxTris"].as_i32().max(0) as u32,
                        voice_server_type,
                        avatar_hover_height,
                        materials_rate,
                        materials_max,
                        lsl_syntax_id,
                        lua_scripts,
                        grid_status_feed,
                        grid_status_page,
                        currency_base_uri,
                        opensim,
                        currency_symbol,
                        export_supported,
                        group_chat_post_links,
                        game_control,
                        max_agent_attachments,
                    })
                }
                Err(_) => {
                    log::warn!("SimulatorFeatures unavailable after retries");
                    None
                }
            };
            finish_features(&events, &live, &answered, replaces, handle, answer);
        }));
    }

    /// Fetch the EEP environment of the main region, or of one of its parcels
    /// (LLEnvironment::coroRequestEnvironment: `ExtEnvironment?parcelid=N`).
    fn request_environment(&mut self, parcel: Option<i32>) {
        let Some(sim) = self.main.and_then(|a| self.sims.get(&a)) else {
            return;
        };
        let Some(mut url) = sim.caps.get("ExtEnvironment").cloned() else {
            return;
        };
        if let Some(p) = parcel {
            url.push_str(&format!("?parcelid={p}"));
        }
        let http = self.sh.caps_http.clone();
        let events = self.sh.events.clone();
        let handle = sim.handle;
        // the answer carries what was asked: requests are independent tasks
        // whose answers may arrive out of order (the viewer drops stale ones,
        // as LLEnvironment::recordEnvironment does)
        let parcel_id = parcel.unwrap_or(-1);
        self.spawn_for_login(async move {
            // Asked at login, this comes before the grid has placed the
            // agent: OpenSim answers 503 with `Retry-After: 5` until then
            // (EnvironmentModule.GetExtEnvironmentSettings, no ScenePresence).
            // Asked once, the region's sky never came (issue #4857).
            match caps::get_xml_retried(&http, &url, "ExtEnvironment", crate::fetch::RetryPolicy::FIRESTORM).await {
                Ok(answer) => {
                    // coroRequestEnvironment: an answer without "environment" is ignored
                    let environment = &answer["environment"];
                    if environment.is_undef() {
                        log::info!("ExtEnvironment (parcel {parcel_id}): no environment in the answer");
                        return;
                    }
                    let _ = events.send(NetEvent::Environment {
                        handle,
                        parcel_id,
                        environment: environment.clone(),
                    });
                }
                Err(e) => log::warn!("ExtEnvironment (parcel {parcel_id}) failed: {e}"),
            }
        });
    }

    /// ParcelProperties (event queue): request the parcel environment when
    /// the agent enters another parcel or its environment version changes
    /// (LLViewerParcelMgr::processParcelProperties).
    fn on_parcel_properties(&mut self, sim: SocketAddr, b: &Llsd) {
        if b["ParcelData"][0]["RequestResult"].as_i32() == crate::land::PARCEL_RESULT_NO_DATA {
            return;
        }
        // COLLISION_NOT_IN_GROUP / BANNED / NOT_ON_LIST_PARCEL_SEQ_ID: ban lines
        let seq = b["ParcelData"][0]["SequenceID"].as_i32();
        if matches!(seq, -20000 | -30000 | -40000) {
            let pd = &b["ParcelData"][0];
            let flags = match &pd["ParcelFlags"] {
                Llsd::Binary(v) if v.len() == 4 => u32::from_be_bytes([v[0], v[1], v[2], v[3]]),
                other => other.as_i32() as u32,
            };
            let bitmap = match &pd["Bitmap"] {
                Llsd::Binary(v) => v.clone(),
                _ => Vec::new(),
            };
            emit(
                self.sh,
                NetEvent::ParcelCollision {
                    handle: self.handle_of(sim),
                    kind: match seq {
                        -30000 => 1,
                        -20000 => 2,
                        _ => 3,
                    },
                    use_pass: flags & (1 << 11) != 0, // PF_USE_PASS_LIST
                    bitmap,
                },
            );
            return;
        }
        let info = crate::land::parse_parcel_properties(b);
        if matches!(
            info.sequence_id,
            crate::land::SELECTED_PARCEL_SEQ_ID | crate::land::HOVERED_PARCEL_SEQ_ID
        ) || info.sequence_id >= BUILD_PARCEL_SEQ
        {
            self.refresh_agent_parcel(sim, &info);
        }
        if info.sequence_id == crate::land::SELECTED_PARCEL_SEQ_ID {
            // the About Land selection, in whichever region it lies
            let handle = self.handle_of(sim);
            let result = info.request_result;
            emit(
                self.sh,
                NetEvent::Land(crate::land::LandEvent::Selected {
                    handle,
                    info: Arc::new(info),
                    result,
                }),
            );
            return;
        }
        if info.sequence_id == crate::land::HOVERED_PARCEL_SEQ_ID {
            // the hover tips' parcel (LLViewerParcelMgr::processParcelProperties
            // keeps it apart from the agent's and the selection's)
            let handle = self.handle_of(sim);
            emit(
                self.sh,
                NetEvent::HoverParcel {
                    handle,
                    parcel: Arc::new(info),
                },
            );
            return;
        }
        if info.sequence_id >= BUILD_PARCEL_SEQ {
            // the build tools' requests (capacity line, land tool), any region
            let handle = self.handle_of(sim);
            let sequence = info.sequence_id;
            emit(
                self.sh,
                NetEvent::SelectedParcel {
                    handle,
                    sequence,
                    parcel: Arc::new(info),
                },
            );
            return;
        }
        if self.main != Some(sim) || info.sequence_id < 0 {
            // other regions, hover requests
            if info.sequence_id >= 0 {
                log::info!(
                    "agent parcel notification from region {:x} ignored: not the agent's region (local id {})",
                    self.handle_of(sim),
                    info.local_id
                );
            }
            return;
        }
        // LLViewerParcelMgr::processParcelProperties accepts sequence zero
        // unconditionally, otherwise only a newer agent-parcel notification.
        if info.sequence_id != 0 && self.agent_parcel.as_ref().is_some_and(|p| info.sequence_id <= p.sequence_id) {
            log::info!(
                "agent parcel notification ignored: sequence {} after {} (local id {})",
                info.sequence_id,
                self.agent_parcel.as_ref().map_or(0, |p| p.sequence_id),
                info.local_id
            );
            return;
        }
        let local_id = info.local_id;
        self.publish_agent_parcel(Arc::new(info));
        emit(
            self.sh,
            NetEvent::AgentParcelChanged {
                handle: self.handle_of(sim),
                local_id,
            },
        );
    }

    /// LLViewerParcelMgr::processParcelProperties also unpacks a selected or
    /// hovered parcel into the agent parcel when both region and local id match.
    /// Keep the agent's bitmap, bounds and notification sequence: a selection
    /// can describe a rectangle instead of the parcel occupied by the agent.
    fn refresh_agent_parcel(&mut self, sim: SocketAddr, info: &ParcelInfo) {
        if self.main != Some(sim) {
            return;
        }
        let Some(current) = self.agent_parcel.as_ref().filter(|p| p.local_id == info.local_id) else {
            return;
        };
        let mut updated = info.clone();
        updated.sequence_id = current.sequence_id;
        updated.request_result = current.request_result;
        updated.bitmap.clone_from(&current.bitmap);
        updated.aabb_min = current.aabb_min;
        updated.aabb_max = current.aabb_max;
        // Keep the shared snapshot on identical refreshes: its identity is
        // used by the viewer's parcel visibility cache.
        if &updated == current.as_ref() {
            return;
        }
        self.publish_agent_parcel(Arc::new(updated));
    }

    fn publish_agent_parcel(&mut self, mut info: Arc<ParcelInfo>) {
        if let Some(sim) = self.main.and_then(|addr| self.sims.get_mut(&addr))
            && let Some(voice) = sim.pending_voice.take()
        {
            voice.apply(sim.region_id, Arc::make_mut(&mut info));
        }
        let (local_id, version) = (info.local_id, info.env_version);
        let environment_changed = self.agent_parcel.as_ref().map(|p| (p.local_id, p.env_version)) != Some((local_id, version));
        self.agent_parcel = Some(info.clone());
        emit(self.sh, NetEvent::AgentParcel(info));
        if environment_changed {
            self.request_environment(Some(local_id));
        }
    }

    /// LLViewerParcelVoiceInfo::post (indra/newview/llvoiceclient.cpp): the
    /// simulator also pushes voice changes without a ParcelProperties reply.
    /// Keep only the spatial permission/channel kind, never call credentials.
    fn on_parcel_voice_info(&mut self, sim: SocketAddr, body: &Llsd) {
        if self.main != Some(sim) {
            return;
        }
        let Llsd::Integer(local_id) = body["parcel_local_id"] else {
            return;
        };
        let (allowed, channel_region) = match &body["voice_credentials"]["channel_uri"] {
            Llsd::String(uri) | Llsd::Uri(uri) => (!uri.is_empty(), Uuid::parse_str(uri).ok()),
            Llsd::Uuid(id) => (true, Some(*id)),
            _ => return,
        };
        let voice = ParcelVoice {
            local_id,
            allowed,
            channel_region,
        };
        let Some(current) = self.agent_parcel.as_ref() else {
            if let Some(sim) = self.sims.get_mut(&sim) {
                sim.pending_voice = Some(voice);
            }
            return;
        };
        if current.local_id != local_id {
            return;
        }
        let mut updated = (**current).clone();
        let region_id = self.sims.get(&sim).map_or(Uuid::nil(), |sim| sim.region_id);
        voice.apply(region_id, &mut updated);
        if updated.flags != current.flags {
            self.agent_parcel = Some(Arc::new(updated));
            emit(
                self.sh,
                NetEvent::ParcelVoiceInfo {
                    handle: self.handle_of(sim),
                    local_id,
                    allowed,
                    use_estate: (!region_id.is_nil()).then_some(channel_region == Some(region_id)),
                },
            );
        }
    }

    /// Retire a region identity after its circuit or handle is gone.
    /// World keys a region by handle, where the Second Life viewer has one
    /// LLViewerRegion per circuit: while another circuit still holds the
    /// handle (the agent's region, or a neighbour retained after two
    /// handoffs on the same handle), the region stays in World, and only
    /// the last holder removes it. A remaining neighbour's capabilities are
    /// published again, even when it has none yet, and its SimulatorFeatures
    /// asked again (without capabilities, its seed's answer asks them),
    /// since the retired circuit's may be the ones World has; the agent's
    /// region never had a neighbour's (`shadows_main`).
    fn retire_region(&mut self, addr: SocketAddr, handle: RegionHandle) {
        let mut holders = self.sims.iter().filter(|(other, sim)| **other != addr && sim.handle == handle);
        let Some((&holder, _)) = holders.next() else {
            emit(self.sh, NetEvent::RegionRemoved { handle });
            if crate::worn_trace::enabled() {
                self.sh.stats.worn.lock().region_gone(handle);
            }
            return;
        };
        if self.shadows_main(addr, handle) {
            return;
        }
        // (even none yet: World must not keep the retired circuit's)
        let caps = self.sims.get(&holder).map(|sim| sim.caps.clone()).unwrap_or_default();
        log::info!("region {handle:x}: circuit {addr} retired, {holder} still holds it");
        let features = caps.get("SimulatorFeatures").cloned();
        emit(self.sh, NetEvent::Capabilities { handle, caps });
        if let Some(url) = features {
            self.request_features(holder, handle, url);
        } else {
            // no capability to ask them with: World must not keep the
            // retired circuit's (its seed's answer asks them, on_caps)
            emit(self.sh, NetEvent::SimulatorFeaturesUnknown { handle });
            if let Some(sim) = self.sims.get_mut(&holder) {
                sim.owe_features();
            }
        }
        // the retired circuit's region info may be the one World has
        if self.sims.get(&holder).is_some_and(|sim| sim.handshake_owed) {
            self.publish_handshake(holder);
        }
    }

    /// A neighbour's known host now answers for region `handle`: what was
    /// published for its old handle (retired by the caller) is published
    /// again for the new one, as a new LLViewerRegion gets its region
    /// state once it has capabilities (setCapabilitiesReceived ->
    /// requestSimulatorFeatures). The seed may stay the same, so nothing
    /// else would do it. The caller has cancelled the features request of
    /// the old handle before retiring it.
    fn move_region(&mut self, addr: SocketAddr, handle: RegionHandle) {
        // the object cache of the region the host was is written and let go:
        // the next handshake reads the file of the region it is now
        self.let_object_cache_go(addr);
        let shadows = self.shadows_main(addr, handle);
        let Some(sim) = self.sims.get_mut(&addr) else { return };
        sim.handle = handle;
        sim.bake_destination = crate::local_bakes::Destination::new(handle);
        // its handshake described the region it was; the region it is now
        // has its own
        sim.handshake = None;
        sim.check = None;
        sim.max_tasks = None;
        let caps = sim.caps.clone();
        if shadows {
            sim.owe_features();
            sim.handshake_owed = true;
        } else {
            if !caps.is_empty() {
                emit(
                    self.sh,
                    NetEvent::Capabilities {
                        handle,
                        caps: caps.clone(),
                    },
                );
            }
            if let Some(url) = caps.get("SimulatorFeatures").cloned() {
                self.request_features(addr, handle, url);
            }
        }
        // the 360° snapshot's mode is chosen by handle
        self.post_interest_list(addr);
    }

    fn remove_sim(&mut self, addr: SocketAddr) {
        self.object_cache.forget(addr);
        self.images.circuit_closed(addr);
        if let Some(mut sim) = self.sims.remove(&addr) {
            sim.cancel_features();
            transition::link(|| {
                format!(
                    "circuit to region {} ({addr}) closed after {:.0} s",
                    transition::grid(sim.handle),
                    sim.ucc_sent_at.elapsed().as_secs_f32()
                )
            });
            self.retire_region(addr, sim.handle);
        }
        if self.main == Some(addr) {
            self.main = None;
            self.inventory_folder_scope = Arc::default();
            self.sync_inventory_reader(false);
        }
        self.sh.stats.sim_count.store(self.sims.len() as u32, Ordering::Relaxed);
    }

    fn publish_motion(&self) {
        {
            let mut all = self.sh.stats.simulators.lock();
            all.clear();
            all.extend(self.sims.values().map(|sim| crate::stats::SimulatorMotion {
                handle: Some(sim.handle),
                time_dilation: sim.time_dilation,
                last_packet: Some(sim.circuit.last_recv),
            }));
        }
        *self.sh.stats.simulator_motion.lock() = self
            .main
            .and_then(|addr| self.sims.get(&addr))
            .map_or_else(Default::default, |sim| crate::stats::SimulatorMotion {
                handle: Some(sim.handle),
                time_dilation: sim.time_dilation,
                last_packet: Some(sim.circuit.last_recv),
            });
    }

    // LLViewerObject::processUpdateMessage: U16 region time dilation is
    // scaled by 65535, and belongs to the sending simulator, not every circuit.
    fn set_time_dilation(&mut self, from: SocketAddr, value: u16) {
        if let Some(sim) = self.sims.get_mut(&from) {
            sim.time_dilation = value as f32 / 65535.0;
        }
        self.publish_motion();
    }

    // ----------------------------------------------------------------- tick

    fn observe_connectivity(&self, now: Instant) {
        // last_recv is initialized when a circuit is created. During a
        // handoff agent_moved resets, but monitoring continues after the
        // first login arrival. Only an actual packet ends an interruption.
        if !self.login_arrival
            && let Some(last) = self
                .sims
                .values()
                .filter(|sim| sim.packets_in > 0)
                .map(|sim| sim.circuit.last_recv)
                .max()
        {
            self.sh.stats.connectivity.observe(now, Some(now.saturating_duration_since(last)));
        }
    }

    fn tick(&mut self) {
        self.flush_host_images(Instant::now());
        if self.logout_started.is_none() && self.viewer_stats.due(Instant::now(), self.agent_moved) {
            self.send_viewer_stats();
        }
        if self.logout_started.is_none() {
            self.scan_render_info(Instant::now());
        }
        self.expire_task_inventory();
        self.expire_script_transfers();
        self.expire_inventory_uploads();
        self.expire_terrain_raw();
        self.expire_asset_imports();
        self.expire_inventory_previews();
        for completion in self.inventory_copies.expire(Instant::now()) {
            self.finish_inventory_copies(completion);
        }
        for request in self.inventory_copies.expire_singles(Instant::now()) {
            emit(
                self.sh,
                NetEvent::InventoryItemCopied {
                    request,
                    result: Err(aurora_i18n::tr!("inventory-copy-unconfirmed").into()),
                },
            );
        }
        let before = self.inventory_callbacks.len();
        self.inventory_callbacks
            .retain(|_, (sent, _)| sent.elapsed() < Duration::from_secs(60));
        for (_, (editor, notecard, open)) in self
            .notecard_copies
            .extract_if(|callback, _| !self.inventory_callbacks.contains_key(callback))
        {
            emit(
                self.sh,
                NetEvent::NotecardInventoryCopied {
                    editor,
                    notecard,
                    open,
                    result: Err(aurora_i18n::tr!("session-a-creation-or-copy-was-not-confirmed-reload-the").into()),
                },
            );
        }
        if before != self.inventory_callbacks.len() {
            emit(
                self.sh,
                NetEvent::InventoryOperationFailed(aurora_i18n::tr!("session-a-creation-or-copy-was-not-confirmed-reload-the").into()),
            );
        }
        let now = Instant::now();
        self.send_queued_attachment(now);
        self.publish_motion();
        self.object_cache.save_when_due(now);
        self.settle_saved(now);
        let stats = self.sh.stats.clone();
        // Deferred CompleteAgentMovement once UseCircuitCode is acked. At
        // login it waits for the ack itself, as llstartup.cpp STATE_WORLD_WAIT
        // does (gGotUseCircuitCodeAck); elsewhere 2 s are enough.
        let mut ready = Vec::new();
        let mut ucc_failed = false;
        for (addr, s) in self.sims.iter_mut() {
            let dropped = s.circuit.take_dropped();
            if !s.link_up
                && let Some(q) = s.ucc_seq
            {
                let given_up = dropped.contains(&q);
                if given_up || !s.circuit.is_unacked(q) {
                    s.link_up = true;
                    let ms = s.ucc_sent_at.elapsed().as_secs_f32() * 1000.0;
                    transition::link(|| {
                        let region = transition::grid(s.handle);
                        if given_up {
                            format!("circuit to region {region} ({addr}) not acknowledged: UseCircuitCode given up after {ms:.0} ms")
                        } else {
                            format!("circuit to region {region} ({addr}) up: UseCircuitCode acknowledged after {ms:.0} ms")
                        }
                    });
                }
            }
            if !s.pending_cam {
                continue;
            }
            let ucc_dropped = s.ucc_seq.is_some_and(|q| dropped.contains(&q));
            if s.ucc_login && ucc_dropped {
                ucc_failed = true;
            } else if s.ucc_seq.is_none_or(|q| !s.circuit.is_unacked(q) && !ucc_dropped)
                || (!s.ucc_login && s.ucc_sent_at.elapsed() > Duration::from_secs(2))
            {
                ready.push(*addr);
            }
        }
        if ucc_failed {
            // use_circuit_callback: the region never acknowledged our circuit
            // (notification LoginPacketNeverReceived), back to the login screen
            log::warn!("UseCircuitCode never acknowledged by the login region: login abandoned");
            self.finish(NetEvent::Disconnected {
                reason: aurora_i18n::tr!("session-we-are-having-trouble-connecting-you-there-may-be").into(),
                lost: true,
            });
            return;
        }
        for addr in ready {
            if let Some(sim) = self.sims.get_mut(&addr) {
                sim.pending_cam = false;
            }
            self.send_complete_agent_movement(addr);
        }
        self.retry_inventory_api(now);
        self.check_region_handshake();
        transition::tick(&self.sh.stats);
        if let Some(t) = self.cam_requested_at {
            // diagnostic: no AgentUpdate is sent until AgentMovementComplete
            if !self.agent_moved && !self.cam_warned && t.elapsed() > Duration::from_secs(5) {
                self.cam_warned = true;
                log::warn!("no AgentMovementComplete 5 s after CompleteAgentMovement: agent updates (movement) paused");
            }
            if self.login_arrival && !self.agent_moved && t.elapsed() > LOGIN_ARRIVAL_TIMEOUT {
                // STATE_AGENT_WAIT's timeout (llstartup.cpp): "Session was
                // created, don't just hang up on server, send a logout
                // request", or the grid keeps this session and the next
                // login finds it still there.
                self.send_logout_request();
                self.finish(NetEvent::Disconnected {
                    reason: aurora_i18n::tr!("session-the-region-did-not-respond-in-time-agentmovementcomplete").into(),
                    lost: true,
                });
                return;
            }
        }
        self.observe_connectivity(now);
        let mut unacked = 0;
        let mut ping_targets = Vec::new();
        let mut dead = Vec::new();
        for (addr, sim) in self.sims.iter_mut() {
            sim.tick_circuit(&self.sock, &stats, self.main == Some(*addr));
            unacked += sim.circuit.unacked_count();
            if now.duration_since(sim.last_ping) > PING_INTERVAL {
                sim.last_ping = now;
                ping_targets.push(*addr);
            }
            if now.duration_since(sim.circuit.last_recv) > SIM_TIMEOUT {
                dead.push(*addr);
            }
        }
        // Circuit ticks confirm expired holes before this five-second
        // sample, so a genuine loss is not deferred to the next sample.
        self.update_throttle(now);
        stats.unacked.store(unacked as u32, Ordering::Relaxed);
        for addr in ping_targets {
            if let Some(sim) = self.sims.get_mut(&addr) {
                let (id, oldest) = sim.circuit.next_ping();
                let mut m = StartPingCheck::default();
                m.ping_id.ping_id = id;
                m.ping_id.oldest_unacked = oldest;
                let _ = sim.circuit.send(&self.sock, &stats, &m, false);
            }
        }
        for addr in dead {
            let was_main = self.main == Some(addr);
            log::warn!("simulator {addr} timed out");
            self.remove_sim(addr);
            if was_main {
                self.finish(NetEvent::Disconnected {
                    reason: aurora_i18n::tr!("session-connection-to-the-region-was-lost").into(),
                    lost: true,
                });
                return;
            }
        }

        if let Some(t) = self.logout_started
            && t.elapsed() > Duration::from_secs(6)
        {
            self.finish(NetEvent::LoggedOut);
            return;
        }

        if self.agent_moved && self.logout_started.is_none() {
            self.maybe_send_agent_update(now);
        } else {
            // (a key pressed during a teleport is not an input delay)
            self.sh.stats.forget_control_change();
        }
    }

    /// Warn once when the region the agent arrived in has not sent its
    /// RegionHandshake: nothing else would show why terrain and objects
    /// never arrive. Firestorm has no recovery here (there is no message to
    /// request a handshake again): the simulator resends it until acked.
    fn check_region_handshake(&mut self) {
        let Some(sim) = self.main.and_then(|a| self.sims.get_mut(&a)) else {
            return;
        };
        if sim.handshake_seen || sim.handshake_warned || sim.arrived_at.is_none_or(|t| t.elapsed() < HANDSHAKE_WARN_DELAY) {
            return;
        }
        sim.handshake_warned = true;
        let stats = &self.sh.stats;
        log::warn!(
            "no RegionHandshake from {} {} s after AgentMovementComplete: no terrain or objects will arrive \
             (from this region: {} packets, {} decode failures; session: {} duplicates, {} reliable packets given up)",
            sim.circuit.addr,
            HANDSHAKE_WARN_DELAY.as_secs(),
            sim.packets_in,
            sim.decode_failures,
            stats.duplicates.load(Ordering::Relaxed),
            stats.dropped_reliable.load(Ordering::Relaxed),
        );
    }

    /// The tick's look at the controls: the keep-alive, the follow-up of a
    /// flag change, and what moved without being handed over. The flags are
    /// those of the last command, so that they only ever change in the
    /// order the viewer changed them.
    fn maybe_send_agent_update(&mut self, now: Instant) {
        let mut c = *self.sh.controls.lock();
        c.control_flags = self.control_flags;
        self.send_agent_update_if_due(c, now);
    }

    /// Controls handed over by the viewer because they changed enough to
    /// leave now (`NetCommand::AgentControls`).
    /// sendGameControlData (llappviewer.cpp): to the agent's region,
    /// unreliable, before the AgentUpdate of the same frame (the viewer sends
    /// this command first).
    fn send_game_control(&mut self, p: crate::types::GameControlPacket) {
        if self.logout_started.is_some() {
            return;
        }
        let mut m = GameControlData::default();
        m.agent_data.agent_id = self.agent_id();
        m.agent_data.session_id = self.session_id();
        m.agent_data.packet = p.packet;
        m.agent_data.action_mode = p.action_mode;
        m.axes = p.axes.into_iter().map(|value| game_control_data::Axes { value }).collect();
        m.buttons = p.buttons.map(|flags| game_control_data::Buttons { flags }).into_iter().collect();
        m.mode_axes = p.mode_axes.into_iter().map(|value| game_control_data::ModeAxes { value }).collect();
        m.mode_buttons = p
            .mode_buttons
            .map(|flags| game_control_data::ModeButtons { flags })
            .into_iter()
            .collect();
        self.send_main(&m, false);
    }

    fn on_agent_controls(&mut self, c: AgentControls) {
        self.control_flags = c.control_flags;
        if self.agent_moved && self.logout_started.is_none() {
            self.send_agent_update_if_due(c, Instant::now());
        }
    }

    fn send_agent_update_if_due(&mut self, mut c: AgentControls, now: Instant) {
        c.control_flags = crate::script_controls::mask_left_button(c.control_flags | self.one_shot, c.alt_or_ctrl);
        let flags_changed = c.control_flags != self.agent_update.sent_flags();
        if self.agent_update.should_send(&c, now) {
            self.sh.stats.agent_update_sent(flags_changed);
            let mut m = AgentUpdate::default();
            let a = &mut m.agent_data;
            a.agent_id = self.agent_id();
            a.session_id = self.session_id();
            a.body_rotation = c.body_rotation;
            a.head_rotation = c.head_rotation;
            a.state = c.state;
            a.camera_center = c.camera_center;
            a.camera_at_axis = c.camera_at;
            a.camera_left_axis = c.camera_left;
            a.camera_up_axis = c.camera_up;
            // the draw distance the viewer hands with its controls each
            // frame (#2810: a value of the session's own stayed at 128 m)
            a.far = self.far.far(c.far.clamp(32.0, 1024.0), now);
            a.control_flags = c.control_flags;
            a.flags = c.flags;
            let far = a.far;
            self.send_main(&m, false);
            if crate::worn_trace::enabled() {
                self.sh.stats.worn.lock().camera(&c, far, now);
            }
            self.one_shot = 0;
        }
    }

    // -------------------------------------------------------------- commands

    fn on_command(&mut self, c: NetCommand) {
        if self.on_object_action_command(&c)
            || self.on_social_command(&c)
            || self.on_offline_command(&c)
            || self.on_chat_service_command(&c)
            || self.on_search_command(&c)
            || self.on_groups_command(&c)
        {
            return;
        }
        match c {
            NetCommand::UpdateAgentLanguage => {
                self.language_posted.store(false, Ordering::Relaxed);
                self.post_agent_language_once();
            }
            NetCommand::SetHoverHeight { region, request, value } => self.set_hover_height(region, request, value),
            NetCommand::SetDefaultObjectPerms { masks, initial } => {
                self.default_perms.masks = Some(masks);
                if !initial || !self.default_perms.sent.load(Ordering::Relaxed) {
                    self.post_default_perms();
                }
            }
            NetCommand::SetMaturityPreference(maturity) => self.set_maturity_preference(maturity),
            NetCommand::SetHomeLocation { position, look_at } => self.set_home_location(position, look_at),
            NetCommand::RequestUserInfo => self.request_user_info(),
            NetCommand::UpdateUserInfo {
                directory_visibility,
                im_via_email,
            } => self.update_user_info(directory_visibility, im_via_email),
            NetCommand::ServerReleaseNotes => self.fetch_server_release_notes(),
            NetCommand::FetchPathfinding { request, region, kind } => self.fetch_pathfinding(request, region, kind),
            NetCommand::SimConsole(command) => self.send_sim_console(command),
            NetCommand::ModerateVoice { target, mute } => self.moderate_voice(target, mute),
            NetCommand::FetchLslSyntax { id, cache_dir } => self.fetch_lsl_syntax(id, cache_dir),
            NetCommand::Login(_) => {
                // still numbered, so the logins after it keep their cancels
                self.sh.login_cancel.next_attempt();
                log::warn!("already logged in");
            }
            NetCommand::Logout => {
                if self.logout_started.is_none() {
                    // LLAppViewer::requestQuit: a last report, then the logout
                    if self.agent_moved {
                        self.send_viewer_stats();
                    }
                    self.send_logout_request();
                    self.logout_started = Some(Instant::now());
                }
            }
            NetCommand::ArrivalGivenUp => {
                log::warn!("no AgentMovementComplete in time: agent updates resume, session kept");
                self.agent_moved = true;
                self.cam_requested_at = None;
                self.post_agent_language_once();
            }
            NetCommand::Chat {
                message,
                channel,
                chat_type,
            } => {
                // SL limits chat to 1023 bytes; longer lines leave in parts
                // (message_split). An empty line (a typing notice, a
                // gesture's bare "/-1234", #2095) is sent once, as
                // send_chat_from_viewer does: "Don't break null messages".
                let mut parts = crate::message_split::message_parts(&message);
                if parts.is_empty() {
                    parts.push("");
                }
                for part in parts {
                    // really_send_chat_from_viewer (fsnearbychathub.cpp): an
                    // avatar cannot speak on a negative channel, the
                    // simulator drops such a ChatFromViewer. The line goes
                    // as a ScriptDialogReply from the agent itself, its
                    // text as the button label (a 255-byte field), which
                    // llListen hears on that channel like a dialog answer.
                    if channel < 0 {
                        let mut end = part.len().min(254);
                        while !part.is_char_boundary(end) {
                            end -= 1;
                        }
                        let mut m = ScriptDialogReply::default();
                        m.agent_data.agent_id = self.agent_id();
                        m.agent_data.session_id = self.session_id();
                        m.data.object_id = self.agent_id();
                        m.data.chat_channel = channel;
                        m.data.button_index = 0;
                        m.data.button_label = str_field(&part[..end]);
                        self.send_main(&m, true);
                        continue;
                    }
                    let mut m = ChatFromViewer::default();
                    m.agent_data.agent_id = self.agent_id();
                    m.agent_data.session_id = self.session_id();
                    m.chat_data.message = str_field(part);
                    m.chat_data.type_ = chat_type.to_u8();
                    m.chat_data.channel = channel;
                    self.send_main(&m, true);
                }
            }
            NetCommand::RequestObjects { handle, local_ids } => {
                if let Some(addr) = self.sim_for_handle(handle) {
                    self.request_by_id(addr, &local_ids);
                }
            }
            NetCommand::CheckObjects { handle, check, local_ids } => {
                if let Some(addr) = self.sim_for_handle(handle) {
                    self.request_by_id(addr, &local_ids);
                    if let Some(sim) = self.sims.get_mut(&addr) {
                        sim.check = Some((check, local_ids));
                    }
                }
            }
            NetCommand::ChatReply { message, channel } => {
                if let Some(packet) = crate::chat_reply::packet(self.agent_id(), self.session_id(), channel, &message) {
                    self.send_main(&packet, true);
                }
            }
            NetCommand::TeleportHome => {
                let mut m = TeleportLandmarkRequest::default();
                m.info.agent_id = self.agent_id();
                m.info.session_id = self.session_id();
                m.info.landmark_id = uuid::Uuid::nil();
                self.send_main(&m, true);
                transition::begin(
                    transition::Kind::Teleport,
                    || "TeleportLandmarkRequest (home) sent".to_string(),
                    &self.sh.stats,
                );
            }
            NetCommand::TeleportCancel => {
                // LLAgent::teleportCancel: reliable, to the region we leave
                log::info!("Sending TeleportCancel");
                let mut m = TeleportCancel::default();
                m.info.agent_id = self.agent_id();
                m.info.session_id = self.session_id();
                self.send_main(&m, true);
                transition::end(Some(transition::Kind::Teleport), "cancelled (TeleportCancel sent)", &self.sh.stats);
            }
            NetCommand::CancelRegionRestart => {
                // LLPanelRegionInfo::sendEstateOwnerMessage("restart", {"-1"}),
                // to the agent's region, with the invoice of the Region /
                // Estate window's last `getinfo` (LLFloaterRegionInfo::
                // getLastInvoice: nil when the window was never opened)
                let mut m = EstateOwnerMessage::default();
                m.agent_data.agent_id = self.agent_id();
                m.agent_data.session_id = self.session_id();
                m.agent_data.transaction_id = uuid::Uuid::nil();
                m.method_data.method = str_field("restart");
                m.method_data.invoice = self.estate_invoice;
                m.param_list = vec![msgs::estate_owner_message::ParamList {
                    parameter: str_field("-1"),
                }];
                log::info!("Sending estate request 'restart' (-1: cancel)");
                self.send_main(&m, true);
            }
            NetCommand::TeleportTo { handle, position, look_at } => {
                let mut m = TeleportLocationRequest::default();
                m.agent_data.agent_id = self.agent_id();
                m.agent_data.session_id = self.session_id();
                m.info.region_handle = handle;
                m.info.position = position;
                m.info.look_at = look_at;
                self.send_main(&m, true);
                transition::begin(
                    transition::Kind::Teleport,
                    || format!("TeleportLocationRequest sent (region {})", transition::grid(handle)),
                    &self.sh.stats,
                );
            }
            NetCommand::TeleportToRegion { request, name, .. } => {
                // LLWorldMapMessage::sendNamedRegionRequest: the reply gives the grid position
                self.pending_named_tp = Some((name.trim().to_lowercase(), request));
                let mut m = MapNameRequest::default();
                m.agent_data.agent_id = self.agent_id();
                m.agent_data.session_id = self.session_id();
                m.agent_data.flags = 2; // LAYER_FLAG
                m.name_data.name = str_field(name.trim());
                self.send_main(&m, true);
            }
            NetCommand::RefuseNeighbourRegions(on) => self.refuse_neighbours = on,
            NetCommand::SetFov(angle) => {
                if angle.is_finite() && angle > 0.0 && angle != self.fov {
                    self.fov = angle;
                    if let Some(main) = self.main {
                        self.send_fov(main);
                    }
                }
            }
            // LLAgent::changeInterestListMode: every region alive with its
            // capabilities, the ones already in that mode unaffected
            NetCommand::SetInterestListMode(mode) => {
                if mode != self.interest_list {
                    self.interest_list = mode;
                    let addrs: Vec<SocketAddr> = self.sims.keys().copied().collect();
                    for addr in addrs {
                        self.post_interest_list(addr);
                    }
                }
            }
            NetCommand::SetInterestListRegions(regions) => {
                let before = std::mem::replace(&mut self.interest_regions, regions);
                let changed = before.iter().chain(&self.interest_regions);
                let addrs: Vec<SocketAddr> = self
                    .sims
                    .iter()
                    .filter(|(_, s)| changed.clone().any(|h| *h == s.handle))
                    .map(|(a, _)| *a)
                    .collect();
                for addr in addrs {
                    self.post_interest_list(addr);
                }
            }
            NetCommand::OfferInventory {
                session,
                to,
                id,
                message,
                bucket,
                receipt,
            } => {
                if session == self.session_id() && !self.finished && self.logout_started.is_none() {
                    let offer = self.im_dialog(to, crate::offer_hosts::INVENTORY_OFFERED, id, &message, bucket);
                    if let Some(sim) = self.main.and_then(|addr| self.sims.get_mut(&addr)) {
                        sim.circuit.send_offer(&self.sock, &self.sh.stats, &offer, receipt);
                    }
                }
            }
            NetCommand::CheckInventoryOffer { session, items, reply } => {
                if session == self.session_id() && !self.finished && self.logout_started.is_none() {
                    self.fetch_items(items, self.agent_id(), false, Some(reply));
                }
            }
            NetCommand::SendImDialog {
                to,
                dialog,
                id,
                message,
                bucket,
            } => {
                let m = self.im_dialog(to, dialog, id, &message, bucket);
                // an offer's answer goes to the simulator that holds it, a
                // neighbour's included; anything else through the agent's region
                match self.offer_hosts.answer_to(dialog, id, |host| self.sims.contains_key(&host)) {
                    Some(host) => self.send(host, &m, true),
                    None => self.send_main(&m, true),
                }
            }
            NetCommand::AcceptLure { lure_id, godlike } => {
                let mut m = TeleportLureRequest::default();
                m.info.agent_id = self.agent_id();
                m.info.session_id = self.session_id();
                m.info.lure_id = lure_id;
                // TELEPORT_FLAGS_VIA_GODLIKE_LURE | DISABLE_CANCEL, else VIA_LURE
                m.info.teleport_flags = if godlike { (1 << 8) | (1 << 11) } else { 1 << 2 };
                self.send_main(&m, true);
                transition::begin(
                    transition::Kind::Teleport,
                    || "TeleportLureRequest sent".to_string(),
                    &self.sh.stats,
                );
            }
            NetCommand::AcceptFriendship { transaction, folder } => {
                let mut m = AcceptFriendship::default();
                m.agent_data.agent_id = self.agent_id();
                m.agent_data.session_id = self.session_id();
                m.transaction_block.transaction_id = transaction;
                m.folder_data = vec![accept_friendship::FolderData { folder_id: folder }];
                self.send_main(&m, true);
            }
            NetCommand::DeclineFriendship { transaction } => {
                let mut m = DeclineFriendship::default();
                m.agent_data.agent_id = self.agent_id();
                m.agent_data.session_id = self.session_id();
                m.transaction_block.transaction_id = transaction;
                self.send_main(&m, true);
            }
            NetCommand::ScriptDialogReply {
                sender,
                object_id,
                channel,
                index,
                label,
            } => {
                let mut m = ScriptDialogReply::default();
                m.agent_data.agent_id = self.agent_id();
                m.agent_data.session_id = self.session_id();
                m.data.object_id = object_id;
                m.data.chat_channel = channel;
                m.data.button_index = index;
                m.data.button_label = str_field(&label);
                // callback_script_dialog (indra/newview/llviewermessage.cpp)
                // answers the exact sender, even when it is a neighbour or
                // the agent has changed regions while the menu stayed open.
                if let Some(to) = sender.or(self.main) {
                    if self.sims.contains_key(&to) {
                        if sender.is_some() {
                            log::info!(
                                "script dialog reply: channel={channel}, button={index}, label_bytes={}, sender_is_main={}",
                                label.len(),
                                self.main == Some(to),
                            );
                        }
                        self.send(to, &m, true);
                    } else {
                        log::warn!("script dialog reply not sent: source circuit is closed (channel={channel}, button={index})");
                    }
                }
            }
            NetCommand::ScriptAnswer {
                task_id,
                item_id,
                questions,
                region,
            } => {
                let mut m = ScriptAnswerYes::default();
                m.agent_data.agent_id = self.agent_id();
                m.agent_data.session_id = self.session_id();
                m.data.task_id = task_id;
                m.data.item_id = item_id;
                m.data.questions = questions;
                // script_question_cb answers the simulator that asked (the
                // object's, a neighbour's for an object across the border)
                match self.sim_for_handle(region) {
                    Some(addr) => self.send(addr, &m, true),
                    None => self.send_main(&m, true),
                }
            }
            NetCommand::ExperienceInfo(ids) => self.request_experiences(ids),
            NetCommand::GroupExperiences(group) => self.request_group_experiences(group),
            NetCommand::MyExperiences => self.request_my_experiences(),
            NetCommand::ExperiencePermission { experience, change } => self.experience_permission(experience, change),
            NetCommand::ExperienceAdmin(experience) => self.experience_admin(experience),
            NetCommand::ExperienceQuery {
                handle,
                parcel,
                experiences,
            } => self.query_experiences(handle, parcel, experiences),
            NetCommand::UpdateExperience { experience, body } => self.update_experience(experience, body),
            NetCommand::Touch { handle, local_id } => {
                // a click is a grab immediately followed by a release
                // (LLToolGrab), each sent once, unreliable, as the Legacy
                // Viewer's send_ObjectGrab_message / send_ObjectDeGrab_message
                // (lltoolgrab.cpp): the simulator gets the click exactly as
                // it expects it, never a resend of it. To the object's region:
                // a local id names another object in each
                let Some(addr) = self.sim_for_handle(handle) else { return };
                let mut g = ObjectGrab::default();
                g.agent_data.agent_id = self.agent_id();
                g.agent_data.session_id = self.session_id();
                g.object_data.local_id = local_id;
                g.object_data.grab_offset = Vec3::ZERO;
                self.send(addr, &g, false);
                let mut d = ObjectDeGrab::default();
                d.agent_data.agent_id = self.agent_id();
                d.agent_data.session_id = self.session_id();
                d.object_data.local_id = local_id;
                self.send(addr, &d, false);
            }
            NetCommand::RequestSit { handle, target, offset } => {
                // handle_object_sit (Firestorm llviewermenu.cpp) sends to the
                // object's region, which can differ from the agent's region.
                if let Some(addr) = self.sim_for_handle(handle) {
                    let mut m = AgentRequestSit::default();
                    m.agent_data.agent_id = self.agent_id();
                    m.agent_data.session_id = self.session_id();
                    m.target_object.target_id = target;
                    m.target_object.offset = offset;
                    self.send(addr, &m, true);
                }
            }
            NetCommand::RequestObjectProperties { handle, object } => {
                if let Some(addr) = self.sim_for_handle(handle) {
                    let mut m = RequestObjectPropertiesFamily::default();
                    m.agent_data.agent_id = self.agent_id();
                    m.agent_data.session_id = self.session_id();
                    m.object_data.object_id = object;
                    self.send(addr, &m, true);
                }
            }
            NetCommand::RequestReportObjectProperties { handle, object } => self.request_report_object(handle, object),
            NetCommand::RequestAbuseCategories { language } => self.request_abuse_categories(&language),
            NetCommand::SendAbuseReport(report) => self.send_abuse_report(*report),
            NetCommand::RequestPayPrice { handle, object } => {
                if let Some(addr) = self.sim_for_handle(handle) {
                    let mut m = RequestPayPrice::default();
                    m.object_data.object_id = object;
                    self.send(addr, &m, true);
                }
            }
            NetCommand::BuyObject {
                handle,
                local_id,
                folder,
                sale_type,
                price,
                group_id,
            } => {
                // Port of LLSelectMgr::sendBuy / packBuyObjectIDs and
                // packAgentGroupAndCatID (indra/newview/llselectmgr.cpp): the
                // AgentData carries gAgent.getGroupID(), the active group,
                // which the simulator gives the bought object (#2793).
                if (1..=3).contains(&sale_type)
                    && price >= 0
                    && !folder.is_nil()
                    && let Some(addr) = self.sim_for_handle(handle)
                {
                    let mut m = ObjectBuy::default();
                    m.agent_data.agent_id = self.agent_id();
                    m.agent_data.session_id = self.session_id();
                    m.agent_data.group_id = group_id;
                    m.agent_data.category_id = folder;
                    m.object_data.push(object_buy::ObjectData {
                        object_local_id: local_id,
                        sale_type,
                        sale_price: price,
                    });
                    self.send(addr, &m, true);
                }
            }
            NetCommand::PayObject {
                handle,
                object,
                amount,
                description,
            } => {
                // Port of give_money (llviewermessage.cpp): TRANS_PAY_OBJECT,
                // no group transfer flags, destination is the actual clicked prim.
                if amount > 0
                    && !object.is_nil()
                    && let Some(addr) = self.sim_for_handle(handle)
                {
                    let mut m = MoneyTransferRequest::default();
                    m.agent_data.agent_id = self.agent_id();
                    m.agent_data.session_id = self.session_id();
                    m.money_data.source_id = self.agent_id();
                    m.money_data.dest_id = object;
                    m.money_data.amount = amount;
                    m.money_data.transaction_type = 5008;
                    m.money_data.description = str_field(&description);
                    self.send(addr, &m, true);
                }
            }
            NetCommand::PayResident {
                to,
                group,
                amount,
                message,
            } => {
                // Port of give_money (llviewermessage.cpp): TRANS_GIFT, the
                // destination-is-a-group bit of pack_transaction_flags, and
                // the payment message as the description.
                if amount > 0
                    && !to.is_nil()
                    && let Some(addr) = self.main
                {
                    let mut m = MoneyTransferRequest::default();
                    m.agent_data.agent_id = self.agent_id();
                    m.agent_data.session_id = self.session_id();
                    m.money_data.source_id = self.agent_id();
                    m.money_data.dest_id = to;
                    m.money_data.flags = if group { 2 } else { 0 };
                    m.money_data.amount = amount;
                    m.money_data.transaction_type = 5001;
                    m.money_data.description = str_field(&message);
                    self.send(addr, &m, true);
                }
            }
            NetCommand::RequestProfile(id) => {
                let cap = self
                    .main
                    .and_then(|a| self.sims.get(&a))
                    .and_then(|s| s.caps.get("AgentProfile").cloned());
                match cap {
                    Some(url) => {
                        // LLAvatarPropertiesProcessor: GET <AgentProfile>/<avatar id>
                        let http = self.sh.caps_http.clone();
                        let events = self.sh.events.clone();
                        self.spawn_for_login(async move {
                            let url = format!("{}/{id}", url.trim_end_matches('/'));
                            match caps::get_xml(&http, &url).send().await {
                                Ok(resp) if resp.status().is_success() => {
                                    if let Ok(v) = crate::http_body::read(resp, crate::http_body::CAPABILITY_REPLY)
                                        .await
                                        .map_err(|_| ())
                                        .and_then(|b| aurora_llsd::from_xml(&b).map_err(|_| ()))
                                    {
                                        match crate::profile::parse_agent_profile(id, &v) {
                                            Some(p) => {
                                                let _ = events.send(NetEvent::AvatarProfile(Box::new(p)));
                                            }
                                            None => log::debug!("AgentProfile {id}: reply about another avatar"),
                                        }
                                    }
                                }
                                Ok(resp) => log::debug!("AgentProfile {id}: HTTP {}", resp.status()),
                                Err(e) => log::debug!("AgentProfile {id}: {}", e.without_url()),
                            }
                        });
                    }
                    None => {
                        let mut m = AvatarPropertiesRequest::default();
                        m.agent_data.agent_id = self.agent_id();
                        m.agent_data.session_id = self.session_id();
                        m.agent_data.avatar_id = id;
                        self.send_main(&m, true);
                        // what AgentProfile would have carried
                        // (LLAvatarPropertiesProcessor::sendAvatarPicksRequest,
                        // sendAvatarNotesRequest); the groups come with the
                        // properties
                        self.send_generic("avatarpicksrequest", &[id.to_string()]);
                        self.send_generic("avatarnotesrequest", &[id.to_string()]);
                    }
                }
            }
            NetCommand::UpdateProfile { target, data } => self.update_profile(target, data),
            NetCommand::PickInfoRequest { creator, pick } => {
                // LLAvatarPropertiesProcessor::sendPickInfoRequest
                self.send_generic("pickinforequest", &[creator.to_string(), pick.to_string()]);
            }
            NetCommand::PickUpdate(pick) => {
                // LLPanelProfilePick::sendUpdate
                let mut m = PickInfoUpdate::default();
                m.agent_data.agent_id = self.agent_id();
                m.agent_data.session_id = self.session_id();
                let d = &mut m.data;
                d.pick_id = pick.id;
                d.creator_id = self.agent_id();
                d.top_pick = false;
                d.parcel_id = pick.parcel;
                d.name = str_field(&pick.name);
                d.desc = str_field(&pick.desc);
                d.snapshot_id = pick.snapshot;
                d.pos_global = pick.pos_global;
                d.sort_order = 0;
                d.enabled = true;
                self.send_main(&m, true);
            }
            NetCommand::PickDelete(id) => {
                let mut m = PickDelete::default();
                m.agent_data.agent_id = self.agent_id();
                m.agent_data.session_id = self.session_id();
                m.data.pick_id = id;
                self.send_main(&m, true);
            }
            NetCommand::ClassifiedsRequest(id) => self.send_generic("avatarclassifiedsrequest", &[id.to_string()]),
            NetCommand::ClassifiedInfoRequest(id) => {
                let mut m = ClassifiedInfoRequest::default();
                m.agent_data.agent_id = self.agent_id();
                m.agent_data.session_id = self.session_id();
                m.data.classified_id = id;
                self.send_main(&m, true);
            }
            NetCommand::ClassifiedDelete(id) => {
                let mut m = ClassifiedDelete::default();
                m.agent_data.agent_id = self.agent_id();
                m.agent_data.session_id = self.session_id();
                m.data.classified_id = id;
                self.send_main(&m, true);
            }
            NetCommand::ClassifiedUpdate(c) => {
                // LLAvatarPropertiesProcessor::sendClassifiedInfoUpdate; the
                // simulator fills ParcelID and ParentEstate on the way
                let mut m = ClassifiedInfoUpdate::default();
                m.agent_data.agent_id = self.agent_id();
                m.agent_data.session_id = self.session_id();
                let d = &mut m.data;
                d.classified_id = c.id;
                d.category = c.category;
                d.name = str_field(&c.name);
                d.desc = str_field(&c.desc);
                d.parcel_id = c.parcel;
                d.parent_estate = 0;
                d.snapshot_id = c.snapshot;
                d.pos_global = c.pos_global;
                d.classified_flags = c.flags;
                d.price_for_listing = c.price;
                self.send_main(&m, true);
            }
            NetCommand::ClassifiedStatsRequest(id) => {
                // LLPanelProfileClassified::onOpen: the stats of the new table
                // when the capability exists
                let Some(url) = self.main_cap("SearchStatRequest") else {
                    return;
                };
                let http = self.sh.caps_http.clone();
                let events = self.sh.events.clone();
                tokio::spawn(async move {
                    let body = aurora_llsd::llsd_map! { "classified_id" => id };
                    match caps::post_llsd(&http, &url, &body).await {
                        Ok(reply) => {
                            let stats = crate::profile::ClassifiedStats::from_llsd(&reply);
                            let _ = events.send(NetEvent::ClassifiedStats { id, stats });
                        }
                        Err(e) => log::warn!("SearchStatRequest {id}: {e}"),
                    }
                });
            }
            NetCommand::ClassifiedClick { kind, classified } => {
                let Some(url) = self.main_cap("SearchStatTracking") else {
                    return;
                };
                let http = self.sh.caps_http.clone();
                let body = crate::profile::click_body(kind, &classified);
                tokio::spawn(async move {
                    if let Err(e) = caps::post_llsd(&http, &url, &body).await {
                        log::info!("SearchStatTracking click report not sent: {e}");
                    }
                });
            }
            NetCommand::Land(l) => self.on_land_command(l),
            NetCommand::Estate(e) => self.on_estate_command(e),
            NetCommand::RequestGodlikePowers { godlike } => self.request_godlike(godlike),
            NetCommand::God(c) => self.on_god_command(c),
            NetCommand::ParcelInfoRequest(id) => {
                let mut m = ParcelInfoRequest::default();
                m.agent_data.agent_id = self.agent_id();
                m.agent_data.session_id = self.session_id();
                m.data.parcel_id = id;
                self.send_main(&m, true);
            }
            NetCommand::RemoteParcelRequest {
                handle,
                position,
                region_id,
            } => self.remote_parcel_request(handle, position, region_id),
            NetCommand::RegionHandleRequest(region_id) => {
                let mut m = RegionHandleRequest::default();
                m.request_block.region_id = region_id;
                self.send_main(&m, true);
            }
            NetCommand::GrantUserRights { friend, rights } => {
                // LLAvatarActions / LLAvatarTracker::sendRightsGrantedUpdate
                let mut m = GrantUserRights::default();
                m.agent_data.agent_id = self.agent_id();
                m.agent_data.session_id = self.session_id();
                m.rights.push(msgs::grant_user_rights::Rights {
                    agent_related: friend,
                    related_rights: rights,
                });
                self.send_main(&m, true);
            }
            NetCommand::LookAt {
                effect,
                target,
                offset,
                kind,
                duration,
            } => {
                let mut m = ViewerEffect::default();
                m.agent_data.agent_id = self.agent_id();
                m.agent_data.session_id = self.session_id();
                m.effect
                    .push(lookat_effect(self.agent_id(), effect, target, offset, kind, duration));
                self.send_main(&m, false);
            }
            NetCommand::PointAt {
                effect,
                target,
                offset,
                kind,
                duration,
            } => {
                let mut m = ViewerEffect::default();
                m.agent_data.agent_id = self.agent_id();
                m.agent_data.session_id = self.session_id();
                m.effect
                    .push(pointat_effect(self.agent_id(), effect, target, offset, kind, duration));
                self.send_main(&m, false);
            }
            NetCommand::ResetSkeleton {
                effect,
                target,
                animations,
            } => {
                let mut m = ViewerEffect::default();
                m.agent_data.agent_id = self.agent_id();
                m.agent_data.session_id = self.session_id();
                m.effect.push(reset_skeleton_effect(self.agent_id(), effect, target, animations));
                self.send_main(&m, false);
            }
            NetCommand::Beam {
                effect,
                target,
                position,
                color,
                duration,
            } => {
                let mut m = ViewerEffect::default();
                m.agent_data.agent_id = self.agent_id();
                m.agent_data.session_id = self.session_id();
                m.effect
                    .push(beam_effect(self.agent_id(), effect, target, position, color, duration));
                self.send_main(&m, false);
            }
            NetCommand::SetAlwaysRun(run) => {
                let Some(region) = self.main else { return };
                if !self.sims.contains_key(&region) || self.last_run_sent == Some((region, run)) {
                    return;
                }
                self.last_run_sent = Some((region, run));
                let mut m = SetAlwaysRun::default();
                m.agent_data.agent_id = self.agent_id();
                m.agent_data.session_id = self.session_id();
                m.agent_data.always_run = run;
                self.send_main(&m, true);
            }
            NetCommand::RequestNames(ids) => {
                for chunk in ids.chunks(64) {
                    let m = UUIDNameRequest {
                        uuid_name_block: chunk.iter().map(|id| uuid_name_request::UUIDNameBlock { id: *id }).collect(),
                    };
                    self.send_main(&m, true);
                }
            }
            NetCommand::RequestDisplayNames(ids) => self.request_display_names(ids),
            NetCommand::SetDisplayName { old, new } => self.set_display_name(old, new),
            NetCommand::ImReply {
                to,
                message,
                busy,
                offline,
            } => {
                let name = format!("{} {}", self.login.first_name, self.login.last_name);
                if let Some(packet) = crate::im_reply::packet(self.agent_id(), self.session_id(), &name, to, &message, busy, offline) {
                    self.send_main(&packet, true);
                }
            }
            NetCommand::SendIm { to, message } => {
                // longer than one IM: several in a row (LLIMModel::sendMessage)
                for part in crate::message_split::message_parts(&message) {
                    self.send_im(to, part, 0);
                }
            }
            NetCommand::OfferTeleport { to, message } => {
                let mut m = StartLure::default();
                m.agent_data.agent_id = self.agent_id();
                m.agent_data.session_id = self.session_id();
                m.info.lure_type = 0;
                m.info.message = str_field(&message);
                m.target_data
                    .extend(to.into_iter().map(|target_id| start_lure::TargetData { target_id }));
                self.send_main(&m, true);
            }
            NetCommand::MapBlockRequest {
                min_x,
                min_y,
                max_x,
                max_y,
                null_sims,
            } => {
                // LLWorldMapMessage::sendMapBlockRequest
                let mut m = MapBlockRequest::default();
                m.agent_data.agent_id = self.agent_id();
                m.agent_data.session_id = self.session_id();
                m.agent_data.flags = if null_sims { 0x0001_0000 } else { 2 }; // MAP_SIM_RETURN_NULL_SIMS / LAYER_FLAG
                m.position_data.min_x = min_x;
                m.position_data.min_y = min_y;
                m.position_data.max_x = max_x;
                m.position_data.max_y = max_y;
                self.send_main(&m, true);
            }
            NetCommand::MapNameRequest { name } => {
                let mut m = MapNameRequest::default();
                m.agent_data.agent_id = self.agent_id();
                m.agent_data.session_id = self.session_id();
                m.agent_data.flags = 2; // LAYER_FLAG
                m.name_data.name = str_field(name.trim());
                self.send_main(&m, true);
            }
            NetCommand::MapItemRequest { item_type, handle } => {
                let mut m = MapItemRequest::default();
                m.agent_data.agent_id = self.agent_id();
                m.agent_data.session_id = self.session_id();
                m.agent_data.flags = 2; // LAYER_FLAG
                m.request_data.item_type = item_type;
                m.request_data.region_handle = handle;
                self.send_main(&m, true);
            }
            NetCommand::TrackAgent(prey) => {
                let mut m = TrackAgent::default();
                m.agent_data.agent_id = self.agent_id();
                m.agent_data.session_id = self.session_id();
                m.target_data.prey_id = prey;
                self.send_main(&m, true);
            }
            NetCommand::FindAgent(prey) => {
                let mut m = FindAgent::default();
                m.agent_block.hunter = self.agent_id();
                m.agent_block.prey = prey;
                // SpaceIP is filled in by the simulator
                m.location_block.push(find_agent::LocationBlock {
                    global_x: 0.0,
                    global_y: 0.0,
                });
                self.send_main(&m, true);
            }
            NetCommand::TeleportLandmark(asset) => {
                let mut m = TeleportLandmarkRequest::default();
                m.info.agent_id = self.agent_id();
                m.info.session_id = self.session_id();
                m.info.landmark_id = asset;
                self.send_main(&m, true);
                transition::begin(
                    transition::Kind::Teleport,
                    || "TeleportLandmarkRequest sent".to_string(),
                    &self.sh.stats,
                );
            }
            NetCommand::FetchInventory { folders, owner, library } => self.fetch_inventory(folders, owner, library),
            NetCommand::FetchInventoryTree {
                request,
                parent,
                children,
                depth,
                owner,
                library,
            } => self.fetch_inventory_tree(request, parent, children, depth, owner, library),
            NetCommand::InventoryItemsKnown { items, owner } => {
                if let Some(reader) = &self.inventory_reads {
                    reader.known(owner, &items);
                }
            }
            NetCommand::FetchItems { items, owner } => self.fetch_items(items, owner, false, None),
            NetCommand::FetchAttachmentItems { items } => self.fetch_items(items, self.agent_id(), true, None),
            NetCommand::FetchInventoryOrphans { request } => {
                let ais = self.main_cap("InventoryAPIv3");
                let legacy = self.main_cap("FetchInventoryDescendents2");
                let http = self.sh.caps_http.clone();
                let events = self.sh.events.clone();
                let owner = self.agent_id();
                tokio::spawn(async move {
                    let result = crate::inventory::orphans::fetch(&http, ais.as_deref(), legacy.as_deref(), owner).await;
                    let _ = events.send(NetEvent::InventoryOrphansFetched {
                        request,
                        owner,
                        result: result.map_err(str::to_owned),
                    });
                });
            }
            NetCommand::EditInventory { request, change } => {
                if change.operations.is_empty() && !change.copies.is_empty() && change.copies.len() <= 2048 && !change.refresh.is_empty() {
                    emit(
                        self.sh,
                        NetEvent::InventoryEdited {
                            request,
                            result: Ok(crate::inventory::operations::Reply {
                                contents: Vec::new(),
                                folders: Vec::new(),
                                moves_queued: false,
                                refresh: change.refresh,
                                copies: change.copies,
                                removed: change.removed,
                                created: HashMap::new(),
                            }),
                        },
                    );
                    return;
                }
                if change.move_only() {
                    let result = change
                        .operations
                        .iter()
                        .try_for_each(|op| {
                            let crate::inventory::operations::Operation::Patch { id, folder, body } = op else {
                                return Ok(());
                            };
                            let parent = body["parent_id"].as_uuid();
                            if id.is_nil() || parent.is_nil() {
                                return Err(aurora_i18n::tr!("inventory-move-invalid-target").into());
                            }
                            self.queue_inventory_move(crate::inventory::operations::InventoryMove {
                                id: *id,
                                parent,
                                folder: *folder,
                            })
                        })
                        .map(|()| crate::inventory::operations::Reply {
                            contents: Vec::new(),
                            folders: Vec::new(),
                            moves_queued: true,
                            refresh: change.refresh,
                            copies: Vec::new(),
                            removed: change.removed,
                            created: HashMap::new(),
                        });
                    emit(self.sh, NetEvent::InventoryEdited { request, result });
                    return;
                }
                // Without AIS, once the seed has answered: the capabilities
                // arrive together, so the fetch service without AIS is no
                // grid still logging in (AISAPI::isAvailable).
                if let Some(fetch_cap) = self.fetch_without_ais() {
                    let http = self.sh.caps_http.clone();
                    let events = self.sh.events.clone();
                    let owner = self.agent_id();
                    let moves = self.inventory_move_tx.clone();
                    let edits = self.inventory_udp_tx.clone();
                    let create_cap = self.main_cap("CreateInventoryCategory");
                    tokio::spawn(async move {
                        let result = crate::inventory::operations::mutate_udp(
                            &http,
                            create_cap.as_deref(),
                            &fetch_cap,
                            owner,
                            change,
                            |movement| inventory_moves::submit(moves.clone(), movement),
                            |edit| inventory_udp::submit(edits.clone(), edit),
                            |progress| {
                                let _ = events.send(NetEvent::InventoryProgress { request, progress });
                            },
                            &|folder| announce_folder(&events, folder),
                        )
                        .await;
                        let _ = events.send(NetEvent::InventoryEdited { request, result });
                    });
                    return;
                }
                let folder_creation = (change.defer_folder_contents || !change.copies.is_empty())
                    && change
                        .operations
                        .iter()
                        .all(|op| matches!(op, crate::inventory::operations::Operation::Folder { .. }));
                let fetch = if folder_creation {
                    Some(String::new())
                } else {
                    self.main_cap("FetchInventoryDescendents2")
                };
                let Some((cap, fetch_cap)) = self.main_cap("InventoryAPIv3").zip(fetch) else {
                    emit(
                        self.sh,
                        NetEvent::InventoryEdited {
                            request,
                            result: Err(aurora_i18n::tr!("session-the-inventory-server-is-not-available-yet").into()),
                        },
                    );
                    return;
                };
                let http = self.sh.caps_http.clone();
                let events = self.sh.events.clone();
                let owner = self.agent_id();
                let moves = self.inventory_move_tx.clone();
                tokio::spawn(async move {
                    let result = crate::inventory::operations::mutate_with_progress(
                        &http,
                        &cap,
                        &fetch_cap,
                        owner,
                        change,
                        |movement| inventory_moves::submit(moves.clone(), movement),
                        |progress| {
                            let _ = events.send(NetEvent::InventoryProgress { request, progress });
                        },
                    )
                    .await;
                    let _ = events.send(NetEvent::InventoryEdited { request, result });
                });
            }
            NetCommand::UploadInventoryThumbnail {
                request,
                item,
                folder,
                parent,
                data,
            } => {
                let caps = self
                    .main_cap("InventoryThumbnailUpload")
                    .zip(self.main_cap("InventoryAPIv3"))
                    .zip(self.main_cap("FetchInventoryDescendents2"));
                let http = self.sh.caps_http.clone();
                let events = self.sh.events.clone();
                let owner = self.agent_id();
                tokio::spawn(async move {
                    let result = async {
                        let ((upload, ais), fetch) = caps
                            .ok_or_else(|| aurora_i18n::tr!("session-the-server-does-not-support-uploading-inventory-images").to_owned())?;
                        let asset = crate::inventory::thumbnail::upload(&http, &upload, item, folder, data).await?;
                        crate::inventory::operations::mutate(
                            &http,
                            &ais,
                            &fetch,
                            owner,
                            crate::inventory::thumbnail::patch(item, folder, parent, asset),
                        )
                        .await
                    }
                    .await;
                    let _ = events.send(NetEvent::InventoryEdited { request, result });
                });
            }
            NetCommand::UploadAsset { request, upload } => self.import_asset(request, upload),
            NetCommand::QuoteMesh { request, upload } => self.quote_mesh(request, upload),
            NetCommand::UploadMesh { request, token } => self.upload_mesh(request, token),
            NetCommand::DiscardMeshQuote(token) => self.discard_mesh_quote(token),
            NetCommand::RequestBalance => {
                let mut message = MoneyBalanceRequest::default();
                message.agent_data.agent_id = self.agent_id();
                message.agent_data.session_id = self.session_id();
                self.send_main(&message, true);
            }
            NetCommand::CurrencyQuote { helper, amount } => self.currency_quote(helper, amount),
            NetCommand::BuyCurrency { helper, quote, password } => self.buy_currency(helper, quote, password),
            NetCommand::LandToolPreflight {
                helper,
                billable_area,
                currency_buy,
            } => self.land_tool_preflight(helper, billable_area, currency_buy),
            NetCommand::LandToolBuy { helper, request } => self.land_tool_buy(helper, request),
            NetCommand::FetchInventoryThumbnail { request, asset, resize } => {
                let cap = self.main_cap("ViewerAsset");
                let http = self.sh.caps_http.clone();
                let events = self.sh.events.clone();
                tokio::spawn(async move {
                    let result = if let Some(cap) = cap {
                        crate::inventory::operations::preview(&http, &cap, "texture_id", asset).await
                    } else {
                        Err(aurora_i18n::tr!("session-this-region-does-not-support-uploading-this-image").into())
                    };
                    let _ = events.send(NetEvent::InventoryThumbnailSource {
                        request,
                        asset,
                        resize,
                        result,
                    });
                });
            }
            NetCommand::RequestInventoryMerchant => {
                if self.main.and_then(|a| self.sims.get(&a)).is_none_or(|s| s.caps.is_empty()) {
                    self.inventory_merchant_pending = true;
                    return;
                }
                let events = self.sh.events.clone();
                let http = self.sh.caps_http.clone();
                let cap = self.main_cap("DirectDelivery");
                tokio::spawn(async move {
                    let result = if let Some(cap) = cap {
                        match http
                            .get(format!("{}/merchant", cap.trim_end_matches('/')))
                            .timeout(Duration::from_secs(20))
                            .send()
                            .await
                        {
                            Ok(r) if r.status().is_success() => Ok(true),
                            Ok(r) if matches!(r.status().as_u16(), 404 | 503) => Ok(false),
                            _ => Err(aurora_i18n::tr!("session-the-marketplace-service-is-unavailable").into()),
                        }
                    } else {
                        Ok(false)
                    };
                    let _ = events.send(NetEvent::InventoryMerchant(result));
                });
            }
            NetCommand::RequestMerchantStatus => {
                let events = self.sh.events.clone();
                let http = self.sh.caps_http.clone();
                let cap = self.main_cap("DirectDelivery");
                tokio::spawn(async move {
                    // getMerchantStatusCoro: no capability is a connection failure
                    let status = match cap {
                        None => crate::slm::MerchantStatus::ConnectionFailure(String::new()),
                        Some(cap) => match http
                            .get(format!("{}/merchant", cap.trim_end_matches('/')))
                            .timeout(Duration::from_secs(20))
                            .send()
                            .await
                        {
                            Ok(r) => {
                                let reason = r.status().canonical_reason().unwrap_or("").to_owned();
                                crate::slm::merchant_status(r.status().as_u16(), &reason)
                            }
                            Err(e) => crate::slm::MerchantStatus::ConnectionFailure(e.without_url().to_string()),
                        },
                    };
                    let _ = events.send(NetEvent::MerchantStatus(status));
                });
            }
            NetCommand::Slm(request) => {
                let events = self.sh.events.clone();
                let http = self.sh.caps_http.clone();
                let cap = self.main_cap("DirectDelivery");
                tokio::spawn(async move {
                    let reply = slm_net::slm_request(&http, cap.as_deref(), &request).await;
                    let _ = events.send(NetEvent::Slm { request, reply });
                });
            }
            NetCommand::PreviewInventoryItem(it) => {
                // Protected inventory assets require the simulator to check
                // the item permissions (LLAssetStorage::getInvItemAsset).
                if matches!(it.asset_type, 7 | 10) {
                    self.preview_inventory_document(it);
                    return;
                }
                let Some(cap) = self.main_cap("ViewerAsset") else {
                    emit(
                        self.sh,
                        NetEvent::InventoryPreview {
                            item: it.id,
                            asset: it.asset_id,
                            result: Err(aurora_i18n::tr!("session-this-region-does-not-support-uploading-this-content").into()),
                        },
                    );
                    return;
                };
                let http = self.sh.caps_http.clone();
                let events = self.sh.events.clone();
                tokio::spawn(async move {
                    let kind = match it.asset_type {
                        13 => "bodypart_id",
                        5 => "clothing_id",
                        21 => "gesture_id",
                        56 => "settings_id",
                        57 => "material_id",
                        _ => "",
                    };
                    let result = crate::inventory::operations::preview(&http, &cap, kind, it.asset_id).await;
                    let _ = events.send(NetEvent::InventoryPreview {
                        item: it.id,
                        asset: it.asset_id,
                        result,
                    });
                });
            }
            NetCommand::LoadGesture { item, asset } => self.load_gesture(item, asset),
            NetCommand::SetGestureActive { item, asset, active } => self.set_gesture_active(item, asset, active),
            NetCommand::GestureSound { asset, position } => self.gesture_sound(asset, position),
            NetCommand::PreviewTaskNotecard { handle, object, item } => self.preview_task_notecard(handle, object, *item),
            NetCommand::SaveTaskNotecard {
                request,
                handle,
                object,
                item,
                data,
            } => self.save_task_notecard(request, handle, object, item, data),
            NetCommand::LoadScript {
                request,
                target,
                handle,
                owner,
                asset,
            } => self.load_script(request, target, handle, owner, asset),
            NetCommand::LoadScriptExperiences { request, target, handle } => self.load_script_experiences(request, target, handle),
            NetCommand::SaveScript {
                request,
                target,
                handle,
                options,
                source,
            } => self.save_script(request, target, handle, options, source),
            NetCommand::Bridge { request, command } => {
                let events = self.sh.events.clone();
                tokio::spawn(async move {
                    let result = crate::bridge::send(command).await;
                    let _ = events.send(NetEvent::BridgeReply { request, result });
                });
            }
            NetCommand::BridgeQuery { request, endpoint, query } => {
                let events = self.sh.events.clone();
                tokio::spawn(async move {
                    let result = crate::bridge::query::send(endpoint, query).await;
                    let _ = events.send(NetEvent::BridgeQueryReply { request, result });
                });
            }
            NetCommand::SaveWearable {
                request,
                item,
                data,
                copy_name,
            } => self.save_wearable(request, *item, data, copy_name),
            NetCommand::CreateInventoryWearable {
                parent,
                kind,
                name,
                data,
                permissions,
            } => self.create_wearable(parent, kind, name, data, permissions),
            NetCommand::CreateSettingsItem {
                request,
                parent,
                name,
                subtype,
                next_owner_mask,
                data,
            } => self.create_settings_item(request, parent, name, subtype, next_owner_mask, data),
            NetCommand::RestoreInventoryObject(it) => {
                let mut m = RezRestoreToWorld::default();
                m.agent_data.agent_id = self.agent_id();
                m.agent_data.session_id = self.session_id();
                m.inventory_data.item_id = it.id;
                m.inventory_data.folder_id = it.parent;
                m.inventory_data.creator_id = it.creator;
                m.inventory_data.owner_id = it.owner;
                m.inventory_data.base_mask = it.base_mask;
                m.inventory_data.owner_mask = it.owner_mask;
                m.inventory_data.group_mask = it.group_mask;
                m.inventory_data.everyone_mask = it.everyone_mask;
                m.inventory_data.next_owner_mask = it.next_owner_mask;
                m.inventory_data.type_ = it.asset_type as i8;
                m.inventory_data.inv_type = it.inv_type as i8;
                m.inventory_data.flags = it.flags;
                m.inventory_data.name = str_field(&it.name);
                m.inventory_data.description = str_field(&it.desc);
                m.inventory_data.creation_date = it.created_at as i32;
                m.inventory_data.group_id = it.group_id;
                m.inventory_data.group_owned = it.group_owned;
                m.inventory_data.sale_type = it.sale_type;
                m.inventory_data.sale_price = it.sale_price;
                m.inventory_data.crc = crate::inventory::operations::checksum(&it);
                self.send_main(&m, true);
            }
            NetCommand::SaveInventoryContent {
                request,
                item,
                asset_type,
                lua,
                data,
            } => {
                let name = match asset_type {
                    7 => "UpdateNotecardAgentInventory",
                    10 => "UpdateScriptAgent",
                    21 => "UpdateGestureAgentInventory",
                    56 => "UpdateSettingsAgentInventory",
                    57 => "UpdateMaterialAgentInventory",
                    _ => "",
                };
                let Some((cap, fetch)) = self.main_cap(name).zip(self.main_cap("FetchInventory2")) else {
                    emit(
                        self.sh,
                        NetEvent::InventoryContentSaved {
                            request,
                            item,
                            result: Err(aurora_i18n::tr!("session-saving-is-unavailable-in-this-region").into()),
                        },
                    );
                    return;
                };
                let http = self.sh.caps_http.clone();
                let events = self.sh.events.clone();
                let owner = self.agent_id();
                tokio::spawn(async move {
                    let result =
                        crate::inventory::operations::save_content_for(&http, &cap, &fetch, owner, item, asset_type, lua, data).await;
                    let _ = events.send(NetEvent::InventoryContentSaved { request, item, result });
                });
            }
            NetCommand::CopyInventoryItems(items) => {
                for it in items {
                    let callback = self.inventory_callback(false);
                    let m = inventory_copies::message(self.agent_id(), self.session_id(), callback, &it);
                    self.send_main(&m, true);
                }
            }
            NetCommand::CopyInventoryItem { request, copy } => self.copy_inventory_item(request, copy),
            NetCommand::FinishInventoryCopies { request, reply } => self.start_inventory_copies(request, reply),
            NetCommand::CopyNotecardInventory {
                editor,
                open,
                handle,
                object,
                notecard,
                item,
            } => {
                let cap = handle
                    .and_then(|handle| self.sim_for_handle(handle))
                    .or(self.main)
                    .and_then(|addr| self.sims.get(&addr))
                    .and_then(|sim| sim.caps.get("CopyInventoryFromNotecard"))
                    .cloned();
                let Some(cap) = cap else {
                    emit(
                        self.sh,
                        NetEvent::NotecardCopySubmitted {
                            editor,
                            notecard,
                            result: Err(aurora_i18n::tr!("notecard-copy-unavailable").into()),
                        },
                    );
                    return;
                };
                let callback = self.inventory_callback(false);
                self.notecard_copies.insert(callback, (editor, notecard, open));
                let body = crate::inventory::notecard::copy_body(notecard, object, item.id, callback);
                let http = self.sh.caps_http.clone();
                let replies = self.notecard_copy_tx.clone();
                tokio::spawn(async move {
                    let result = caps::post_llsd(&http, &cap, &body)
                        .await
                        .map(|_| ())
                        .map_err(|_| aurora_i18n::tr!("notecard-copy-failed").to_owned());
                    let _ = replies.send((callback, result));
                });
            }
            NetCommand::CreateNotecardItem {
                request,
                parent,
                name,
                data,
                permissions,
            } => {
                self.create_notecard_item(request, parent, name, data, permissions);
            }
            NetCommand::CreateScriptItem {
                request,
                parent,
                name,
                description,
                source,
            } => self.create_script_item(request, parent, name, description, source),
            NetCommand::CreateInventoryItem {
                parent,
                kind,
                name,
                permissions,
            } => {
                let (asset, inventory, subtype) = kind.types();
                let mut m = CreateInventoryItem::default();
                m.agent_data.agent_id = self.agent_id();
                m.agent_data.session_id = self.session_id();
                m.inventory_block.folder_id = parent;
                m.inventory_block.callback_id = self.inventory_callback(true);
                m.inventory_block.next_owner_mask = permissions.map_or(0x7fff_ffff, |rights| rights.next_owner);
                if let Some(rights) = permissions {
                    self.remember_creation_permissions(m.inventory_block.callback_id, parent, i32::from(asset), rights);
                }
                m.inventory_block.type_ = asset;
                m.inventory_block.inv_type = inventory;
                m.inventory_block.wearable_type = subtype;
                m.inventory_block.name = str_field(&name);
                self.send_main(&m, true);
            }
            NetCommand::RezAttachments(list) => {
                // one object per message, one message per tick
                // (LLAttachmentsMgr::requestAttachments)
                if list.len() > 1 {
                    log::info!(
                        "attachments: {} requests queued, sent one at a time",
                        list.len() + self.attach_queue.len()
                    );
                }
                self.attach_queue.push(list, Instant::now());
                self.send_queued_attachment(Instant::now());
            }
            NetCommand::DetachObject { handle, local_id } => {
                if let Some(addr) = self.sim_for_handle(handle) {
                    self.send(
                        addr,
                        &crate::attachment_detach::packet(self.agent_id(), self.session_id(), local_id),
                        true,
                    );
                }
            }
            NetCommand::DetachAttachments(items) => {
                for item_id in items {
                    let mut m = DetachAttachmentIntoInv::default();
                    m.object_data.agent_id = self.agent_id();
                    m.object_data.item_id = item_id;
                    self.send_main(&m, true);
                }
            }
            NetCommand::SetInventoryFavorite { item, favorite } => {
                if self.fetch_without_ais().is_some() {
                    emit(
                        self.sh,
                        NetEvent::InventoryFavoriteUpdated {
                            item,
                            result: Err(aurora_i18n::tr!("session-inventory-change-not-supported-on-this-grid").into()),
                        },
                    );
                    return;
                }
                let caps = self.main_cap("InventoryAPIv3").zip(self.main_cap("FetchInventory2"));
                let Some((cap, fetch_cap)) = caps else {
                    emit(
                        self.sh,
                        NetEvent::InventoryFavoriteUpdated {
                            item,
                            result: Err(aurora_i18n::tr!("session-the-inventory-server-is-not-available-yet").into()),
                        },
                    );
                    return;
                };
                let http = self.sh.caps_http.clone();
                let events = self.sh.events.clone();
                let owner = self.agent_id();
                tokio::spawn(async move {
                    let result = crate::outfits::set_favorite(&http, &cap, &fetch_cap, owner, item, favorite).await;
                    let _ = events.send(NetEvent::InventoryFavoriteUpdated { item, result });
                });
            }
            NetCommand::UpdateOutfitCategory { request, change } => {
                if let Some(fetch_cap) = self.fetch_without_ais() {
                    let http = self.sh.caps_http.clone();
                    let events = self.sh.events.clone();
                    let owner = self.agent_id();
                    let moves = self.inventory_move_tx.clone();
                    let edits = self.inventory_udp_tx.clone();
                    tokio::spawn(async move {
                        let result = crate::outfits::categories::mutate_udp(
                            &http,
                            &fetch_cap,
                            owner,
                            change,
                            |movement| inventory_moves::submit(moves, movement),
                            |edit| inventory_udp::submit(edits, edit),
                        )
                        .await;
                        let _ = events.send(NetEvent::OutfitUpdated { request, result });
                    });
                    return;
                }
                let caps = self.main_cap("InventoryAPIv3").zip(self.main_cap("FetchInventoryDescendents2"));
                let Some((cap, fetch_cap)) = caps else {
                    emit(
                        self.sh,
                        NetEvent::OutfitUpdated {
                            request,
                            result: Err(aurora_i18n::tr!("session-the-inventory-server-is-not-available-yet").into()),
                        },
                    );
                    return;
                };
                let http = self.sh.caps_http.clone();
                let events = self.sh.events.clone();
                let owner = self.agent_id();
                let moves = self.inventory_move_tx.clone();
                tokio::spawn(async move {
                    let result = crate::outfits::categories::mutate(&http, &cap, &fetch_cap, owner, change, |movement| {
                        inventory_moves::submit(moves, movement)
                    })
                    .await;
                    let _ = events.send(NetEvent::OutfitUpdated { request, result });
                });
            }
            NetCommand::UpdateOutfit { request, change } => {
                if let Some(fetch_cap) = self.fetch_without_ais() {
                    let http = self.sh.caps_http.clone();
                    let events = self.sh.events.clone();
                    let owner = self.agent_id();
                    let edits = self.inventory_udp_tx.clone();
                    let create_cap = self.main_cap("CreateInventoryCategory");
                    tokio::spawn(async move {
                        let result = crate::outfits::mutate_udp(
                            &http,
                            create_cap.as_deref(),
                            &fetch_cap,
                            owner,
                            change,
                            |edit| inventory_udp::submit(edits.clone(), edit),
                            &|folder| {
                                announce_folder(&events, folder.clone());
                                let _ = events.send(NetEvent::OutfitFolderCreated(folder));
                            },
                        )
                        .await;
                        let _ = events.send(NetEvent::OutfitUpdated { request, result });
                    });
                    return;
                }
                let caps = self.main_cap("InventoryAPIv3").zip(self.main_cap("FetchInventoryDescendents2"));
                let Some((cap, fetch_cap)) = caps else {
                    emit(
                        self.sh,
                        NetEvent::OutfitUpdated {
                            request,
                            result: Err(aurora_i18n::tr!("session-the-inventory-server-is-not-available-yet").into()),
                        },
                    );
                    return;
                };
                let http = self.sh.caps_http.clone();
                let events = self.sh.events.clone();
                let owner = self.agent_id();
                tokio::spawn(async move {
                    let result = crate::outfits::mutate(&http, &cap, &fetch_cap, owner, change, &|folder| {
                        let _ = events.send(NetEvent::OutfitFolderCreated(folder));
                    })
                    .await;
                    let _ = events.send(NetEvent::OutfitUpdated { request, result });
                });
            }
            NetCommand::UploadBake { permit, request, j2c } => {
                let Some(cap) = self
                    .bake_region(&permit)
                    .and_then(|addr| self.sims.get(&addr)?.caps.get("UploadBakedTexture").cloned())
                else {
                    emit(
                        self.sh,
                        NetEvent::BakeUploaded {
                            request,
                            result: Err(aurora_i18n::tr!("local-bakes-the-bake-could-not-be-uploaded").into()),
                        },
                    );
                    return;
                };
                let http = self.sh.caps_http.clone();
                let events = self.sh.events.clone();
                tokio::spawn(async move {
                    let result = crate::local_bakes::upload(&http, &cap, j2c, &permit).await;
                    if let Err(e) = &result {
                        log::warn!("local bake: {e}");
                    }
                    let _ = events.send(NetEvent::BakeUploaded { request, result });
                });
            }
            NetCommand::SetAppearance {
                permit,
                appearance,
                dispatched,
            } => {
                let agent = self.agent_id();
                let session = self.session_id();
                let Some(sim) = self.bake_region(&permit).and_then(|addr| self.sims.get_mut(&addr)) else {
                    let _ = dispatched.try_send(crate::local_bakes::Dispatch::Stale);
                    return;
                };
                // pre-incremented: the first is 1 (LLAgent::sendAgentSetAppearance)
                self.appearance_serial = self.appearance_serial.wrapping_add(1);
                let m = crate::local_bakes::agent_set_appearance(agent, session, self.appearance_serial, &appearance);
                sim.circuit.send_bake(&self.sock, &self.sh.stats, &m, permit, Some(dispatched));
            }
            NetCommand::QueryCachedBakes { permit, serial, keys } => {
                let agent = self.agent_id();
                let session = self.session_id();
                let Some(sim) = self.bake_region(&permit).and_then(|addr| self.sims.get_mut(&addr)) else {
                    return;
                };
                let m = crate::local_bakes::agent_cached_texture(agent, session, serial, &keys);
                sim.circuit.send_bake(&self.sock, &self.sh.stats, &m, permit, None);
            }
            NetCommand::RequestServerAppearance { cof_version } => self.request_server_appearance(cof_version),
            NetCommand::IncrementCofVersion => self.increment_cof_version(),
            NetCommand::AvatarTexturesRequest(id) => self.send_generic("avatartexturesrequest", &[id.to_string()]),
            NetCommand::DummyWearablesUpdate => {
                // the 4 standard placeholder ids LL's viewer sends
                let mut m = AgentIsNowWearing::default();
                m.agent_data.agent_id = self.agent_id();
                m.agent_data.session_id = self.session_id();
                m.wearable_data = [
                    (1u8, "db5a4e5f-9da3-44c8-992d-1181c5795498"),
                    (2, "6969c7cc-f72f-4a76-a19b-c293cce8ce4f"),
                    (3, "7999702b-b291-48f9-8903-c91dfb828408"),
                    (4, "566cb59e-ef60-41d7-bfa6-e0f293fbea40"),
                ]
                .iter()
                .map(|(t, id)| agent_is_now_wearing::WearableData {
                    item_id: uuid::Uuid::parse_str(id).unwrap_or_default(),
                    wearable_type: *t,
                })
                .collect();
                self.send_main(&m, true);
            }
            NetCommand::OneShotControl(f) => self.one_shot |= f,
            NetCommand::AgentControls(c) => self.on_agent_controls(c),
            NetCommand::GameControlData(p) => self.send_game_control(p),
            NetCommand::ForceAgentUpdate => {
                self.agent_update.force();
                if self.agent_moved && self.logout_started.is_none() {
                    self.maybe_send_agent_update(Instant::now());
                }
            }
            NetCommand::ClearObjectCache => self.object_cache.clear(),
            NetCommand::SyncHostImages(wants) => {
                // (a want the simulator already answered missing: the viewer
                // is told again, else its texture would wait for nothing)
                for id in self.images.sync(&wants) {
                    if let Some((region, generation)) = self.images.request(&id) {
                        emit(
                            self.sh,
                            NetEvent::HostImage {
                                id,
                                region,
                                generation,
                                bytes: None,
                            },
                        );
                    }
                }
                self.flush_host_images(Instant::now());
            }
            NetCommand::Build(b) => self.on_build(b),
            // handled by on_social_command
            NetCommand::RequestMuteList { .. }
            | NetCommand::UpdateMute { .. }
            | NetCommand::RemoveMute { .. }
            | NetCommand::RequestGroups
            | NetCommand::ActivateGroup(_)
            | NetCommand::LeaveGroup(_)
            | NetCommand::SetGroupFlags { .. }
            | NetCommand::TerminateFriendship(_)
            | NetCommand::OfferCallingCard { .. }
            | NetCommand::AnswerCallingCard { .. }
            | NetCommand::AgentAnimation { .. }
            | NetCommand::AgentAnimations { .. }
            | NetCommand::AgentAnimationChanges { .. }
            | NetCommand::AnimationStateReset
            | NetCommand::RevokePermissions { .. }
            | NetCommand::ForceScriptControlRelease
            | NetCommand::ObjectGrab { .. }
            | NetCommand::ObjectGrabUpdate { .. }
            | NetCommand::ObjectRelease { .. }
            | NetCommand::RequestTaskInventory { .. }
            | NetCommand::ChatSession { .. }
            | NetCommand::ModerateText { .. }
            | NetCommand::Call { .. } => {}
            // handled by on_offline_command
            NetCommand::RequestOfflineMessages
            | NetCommand::RequestOfflineMessagesLegacy
            | NetCommand::AnswerOfflineFriendship { .. }
            | NetCommand::AnswerOfflineGroupInvite { .. } => {}
            // handled by on_chat_service_command
            NetCommand::ChatServiceRequest { .. } => {}
            // handled by on_groups_command
            NetCommand::GroupMembersRequest { .. }
            | NetCommand::GroupRoleDataRequest { .. }
            | NetCommand::GroupRoleMembersRequest { .. }
            | NetCommand::GroupTitlesRequest { .. }
            | NetCommand::GroupTitleUpdate { .. }
            | NetCommand::GroupNoticesListRequest(_)
            | NetCommand::GroupNoticeRequest(_)
            | NetCommand::EjectGroupMembers { .. }
            | NetCommand::GroupRoleChanges { .. }
            | NetCommand::GroupBans { .. }
            | NetCommand::BanInGroups { .. }
            | NetCommand::GroupRoleUpdate { .. }
            | NetCommand::UpdateGroupInfo { .. }
            | NetCommand::CreateGroup { .. }
            | NetCommand::JoinGroup(_)
            | NetCommand::InviteToGroup { .. }
            | NetCommand::GroupLandQuery { .. }
            | NetCommand::SetGroupContribution { .. }
            | NetCommand::GroupAccount(_) => {}
            // handled by on_search_command
            NetCommand::DirQuery { .. }
            | NetCommand::EventInfoRequest(_)
            | NetCommand::GroupProfileRequest(_)
            | NetCommand::ProductInfoRequest => {}
        }
    }

    /// LLAvatarNameCache::requestNamesViaCapability: GET
    /// `<GetDisplayNames>/?ids=<id>&ids=<id>…`, URLs kept under ~3500
    /// characters. Without the capability (or on an HTTP error) the ids are
    /// handed back as failed, for the legacy UUIDNameRequest.
    fn request_display_names(&mut self, ids: Vec<uuid::Uuid>) {
        const NAME_URL_SEND_THRESHOLD: usize = 3500;
        let cap = self
            .main
            .and_then(|a| self.sims.get(&a))
            .and_then(|s| s.caps.get("GetDisplayNames").cloned());
        let Some(cap) = cap else {
            emit(self.sh, NetEvent::DisplayNamesFailed(ids));
            return;
        };
        // caps are granted without the slash the query needs
        let base = if cap.ends_with('/') { cap } else { format!("{cap}/") };
        let mut batches: Vec<(String, Vec<uuid::Uuid>)> = Vec::new();
        for id in ids {
            match batches.last_mut() {
                Some((url, list)) if url.len() <= NAME_URL_SEND_THRESHOLD => {
                    url.push_str("&ids=");
                    url.push_str(&id.to_string());
                    list.push(id);
                }
                _ => batches.push((format!("{base}?ids={id}"), vec![id])),
            }
        }
        for (url, ids) in batches {
            let http = self.sh.caps_http.clone();
            let events = self.sh.events.clone();
            self.spawn_for_login(async move {
                let ev = match caps::get_xml(&http, &url).send().await {
                    Ok(resp) if resp.status().is_success() => {
                        // Cache-Control: max-age=<seconds> (expirationFromCacheControl)
                        let max_age = resp.headers().get("cache-control").and_then(|v| v.to_str().ok()).and_then(|s| {
                            s.split(',')
                                .filter_map(|p| p.trim().strip_prefix("max-age="))
                                .find_map(|v| v.trim().parse::<u64>().ok())
                        });
                        match crate::http_body::read(resp, crate::http_body::CAPABILITY_REPLY)
                            .await
                            .ok()
                            .and_then(|b| aurora_llsd::from_xml(&b).ok())
                        {
                            Some(v) if v.is_map() => {
                                let names = v["agents"]
                                    .as_array()
                                    .iter()
                                    .map(AvatarNameData::from_llsd)
                                    .filter(|n| !n.id.is_nil())
                                    .collect();
                                let bad_ids = v["bad_ids"]
                                    .as_array()
                                    .iter()
                                    .map(|i| i.as_uuid())
                                    .filter(|i| !i.is_nil())
                                    .collect();
                                NetEvent::DisplayNames { names, bad_ids, max_age }
                            }
                            _ => {
                                log::warn!("GetDisplayNames: invalid reply for {} ids", ids.len());
                                NetEvent::DisplayNamesFailed(ids)
                            }
                        }
                    }
                    Ok(resp) => {
                        log::warn!("GetDisplayNames: HTTP {} for {} ids", resp.status(), ids.len());
                        NetEvent::DisplayNamesFailed(ids)
                    }
                    Err(e) => {
                        log::warn!("GetDisplayNames: {}", e.without_url());
                        NetEvent::DisplayNamesFailed(ids)
                    }
                };
                let _ = events.send(ev);
            });
        }
    }

    /// LLViewerDisplayName::set: POST {display_name: [old, new]} to
    /// SetDisplayName. The answer comes later as SetDisplayNameReply on the
    /// event queue; only a failed POST is reported here.
    fn set_display_name(&mut self, old: String, new: String) {
        let cap = self
            .main
            .and_then(|a| self.sims.get(&a))
            .and_then(|s| s.caps.get("SetDisplayName").cloned());
        let Some(url) = cap else {
            emit(
                self.sh,
                NetEvent::SetDisplayNameReply {
                    status: 0,
                    reason: "unsupported".into(),
                    content: Llsd::Undef,
                },
            );
            return;
        };
        log::info!("SetDisplayName: {old:?} -> {new:?}");
        let mut body = Llsd::new_map();
        body.insert("display_name", Llsd::Array(vec![Llsd::from(old), Llsd::from(new)]));
        let http = self.sh.caps_http.clone();
        let events = self.sh.events.clone();
        tokio::spawn(async move {
            // the People API answers errors in the language asked for
            let resp = http
                .post(&url)
                .header("Content-Type", "application/llsd+xml")
                .header("Accept", "application/llsd+xml")
                .header("Accept-Language", aurora_i18n::grid_language())
                .body(aurora_llsd::to_xml(&body))
                .send()
                .await;
            let failed = match resp {
                Ok(r) if r.status().is_success() => None,
                Ok(r) => Some((r.status().as_u16() as i32, r.status().to_string())),
                Err(e) => Some((0, e.without_url().to_string())),
            };
            if let Some((status, reason)) = failed {
                log::warn!("SetDisplayName failed: {reason}");
                let _ = events.send(NetEvent::SetDisplayNameReply {
                    status,
                    reason,
                    content: Llsd::Undef,
                });
            }
        });
    }

    /// LLPanelProfileTab saveAgentUserInfoCoro: PUT <AgentProfile>/<target>;
    /// without the capability (OpenSim), the notes are an AvatarNotesUpdate
    /// and our own profile an AvatarPropertiesUpdate.
    fn update_profile(&mut self, target: uuid::Uuid, data: Llsd) {
        let cap = self
            .main
            .and_then(|a| self.sims.get(&a))
            .and_then(|s| s.caps.get("AgentProfile").cloned());
        let Some(url) = cap else {
            let own = (target == self.agent_id()).then_some(self.own_profile.as_ref()).flatten();
            if !data.has("notes")
                && let Some(profile) = own.and_then(|own| own.with_change(&data))
            {
                let mut m = AvatarPropertiesUpdate::default();
                m.agent_data.agent_id = self.agent_id();
                m.agent_data.session_id = self.session_id();
                m.properties_data.image_id = profile.sl_image;
                m.properties_data.fl_image_id = profile.fl_image;
                m.properties_data.about_text = str_field(&profile.sl_about);
                m.properties_data.fl_about_text = str_field(&profile.fl_about);
                m.properties_data.allow_publish = profile.allow_publish;
                // a profile is never mature (sendAvatarPropertiesUpdate)
                m.properties_data.mature_publish = false;
                m.properties_data.profile_url = str_field(&profile.profile_url);
                self.send_main(&m, true);
                self.own_profile = Some(profile);
                return;
            }
            if data.has("notes") {
                let mut m = AvatarNotesUpdate::default();
                m.agent_data.agent_id = self.agent_id();
                m.agent_data.session_id = self.session_id();
                m.data.target_id = target;
                m.data.notes = str_field(data["notes"].as_str());
                self.send_main(&m, true);
            } else {
                emit(
                    self.sh,
                    NetEvent::ProfileSaveFailed {
                        target,
                        reason: aurora_i18n::tr!("session-the-region-does-not-provide-the-agentprofile-capability").into(),
                    },
                );
            }
            return;
        };
        let http = self.sh.caps_http.clone();
        let events = self.sh.events.clone();
        tokio::spawn(async move {
            let url = format!("{}/{target}", url.trim_end_matches('/'));
            let resp = http
                .put(&url)
                .header("Content-Type", "application/llsd+xml")
                .header("Accept", "application/llsd+xml")
                .body(aurora_llsd::to_xml(&data))
                .send()
                .await;
            let reason = match resp {
                Ok(r) if r.status().is_success() => return,
                Ok(r) => format!("HTTP {}", r.status().as_u16()),
                Err(e) => e.without_url().to_string(),
            };
            log::warn!("AgentProfile PUT {target}: {reason}");
            let _ = events.send(NetEvent::ProfileSaveFailed { target, reason });
        });
    }

    /// send_generic_message (llviewergenericmessage.cpp): one parameter
    /// block per string, an empty one when there are none.
    fn send_generic(&mut self, method: &str, params: &[String]) {
        let mut m = GenericMessage::default();
        m.agent_data.agent_id = self.agent_id();
        m.agent_data.session_id = self.session_id();
        m.method_data.method = str_field(method);
        let blocks: Vec<&str> = if params.is_empty() {
            vec![""]
        } else {
            params.iter().map(String::as_str).collect()
        };
        m.param_list = blocks
            .into_iter()
            .map(|p| msgs::generic_message::ParamList { parameter: str_field(p) })
            .collect();
        self.send_main(&m, true);
    }

    fn im_dialog(&self, to: uuid::Uuid, dialog: u8, id: uuid::Uuid, message: &str, bucket: Vec<u8>) -> ImprovedInstantMessage {
        let mut m = ImprovedInstantMessage::default();
        m.agent_data.agent_id = self.agent_id();
        m.agent_data.session_id = self.session_id();
        let b = &mut m.message_block;
        b.to_agent_id = to;
        b.dialog = dialog;
        b.id = id;
        b.from_agent_name = str_field(&format!("{} {}", self.login.first_name, self.login.last_name));
        b.message = str_field(message);
        b.binary_bucket = if bucket.is_empty() { vec![0] } else { bucket };
        m
    }

    fn send_im(&mut self, to: uuid::Uuid, text: &str, dialog: u8) {
        let mut m = ImprovedInstantMessage::default();
        m.agent_data.agent_id = self.agent_id();
        m.agent_data.session_id = self.session_id();
        let b = &mut m.message_block;
        b.from_group = false;
        b.to_agent_id = to;
        b.offline = 0;
        b.dialog = dialog;
        // Session id for 1:1 IMs is agent XOR other (LLIMMgr::computeSessionID).
        let a = self.agent_id().as_u128();
        b.id = uuid::Uuid::from_u128(a ^ to.as_u128());
        b.timestamp = 0;
        b.from_agent_name = str_field(&format!("{} {}", self.login.first_name, self.login.last_name));
        b.message = str_field(text);
        b.binary_bucket = vec![0];
        self.send_main(&m, true);
    }

    fn fetch_inventory(&mut self, folders: Vec<uuid::Uuid>, owner: uuid::Uuid, library: bool) {
        let scope = Arc::downgrade(&self.inventory_folder_scope);
        if !library && let Some(cap) = self.main_cap("InventoryAPIv3") {
            let http = self.sh.caps_http.clone();
            let events = self.sh.events.clone();
            tokio::spawn(async move {
                crate::inventory::ais::read_folders(&http, &cap, owner, &folders, |reads| {
                    if !reads.contents.is_empty() {
                        let _ = events.send(NetEvent::InventoryContents(reads.contents));
                    }
                    // Each AIS GET already read a single folder. Preserve
                    // successful siblings and report only real failures.
                    for (id, error) in reads.failures {
                        log::warn!("inventory fetch of {id} failed: {error}");
                        let _ = events.send(NetEvent::InventoryFetchFailed {
                            folders: vec![id],
                            too_big: error.kind == crate::inventory::ais::FetchFailure::TooBig,
                            status: error.status,
                            read_scope: Some(scope.clone()),
                        });
                    }
                })
                .await;
            });
            return;
        }
        let cap_name = if library {
            "FetchLibDescendents2"
        } else {
            "FetchInventoryDescendents2"
        };
        let url = self
            .main
            .and_then(|a| self.sims.get(&a))
            .and_then(|s| s.caps.get(cap_name).cloned());
        let Some(url) = url else {
            emit(
                self.sh,
                NetEvent::InventoryFetchFailed {
                    folders,
                    too_big: false,
                    status: None,
                    read_scope: None,
                },
            );
            return;
        };
        let http = self.sh.caps_http.clone();
        let events = self.sh.events.clone();
        tokio::spawn(async move {
            // BGFolderHttpHandler::processFailure: a batch refused with 403 is
            // too large and split; only a folder refused alone is over the
            // limit (InventoryLimitReachedAIS). A superseded capability's
            // refusal is handed back for retry on the current region.
            let mut batches: Vec<Vec<uuid::Uuid>> = folders.chunks(16).rev().map(<[uuid::Uuid]>::to_vec).collect();
            while let Some(chunk) = batches.pop() {
                let body = crate::inventory::fetch_request_body(&chunk, owner);
                match caps::post_llsd_as(&http, &url, &body, crate::probe::HttpKind::Inventory).await {
                    Ok(v) => {
                        let contents = crate::inventory::parse_fetch_response(&v);
                        let _ = events.send(NetEvent::InventoryContents(contents));
                    }
                    Err(caps::CapsError::Status(403)) if chunk.len() > 1 && scope.strong_count() > 0 => {
                        let (first, second) = chunk.split_at(chunk.len() / 2);
                        batches.push(second.to_vec());
                        batches.push(first.to_vec());
                    }
                    Err(e) => {
                        log::warn!("inventory fetch failed: {e}");
                        let status = match &e {
                            caps::CapsError::Status(status) => Some(*status),
                            _ => None,
                        };
                        let _ = events.send(NetEvent::InventoryFetchFailed {
                            too_big: status == Some(403),
                            folders: chunk,
                            status,
                            read_scope: Some(scope.clone()),
                        });
                    }
                }
            }
        });
    }

    /// LLInventoryModelBackgroundFetch::bulkFetchViaAis: AIS reads whole
    /// subtrees (the library through LibraryAPIv3). Without AIS, bulkFetch
    /// asks for the folders alone and the walk goes down one level at a time.
    fn fetch_inventory_tree(
        &mut self,
        request: u64,
        parent: uuid::Uuid,
        children: Vec<uuid::Uuid>,
        depth: i32,
        owner: uuid::Uuid,
        library: bool,
    ) {
        let ais = self.main_cap(if library { "LibraryAPIv3" } else { "InventoryAPIv3" });
        let legacy = self.main_cap(if library {
            "FetchLibDescendents2"
        } else {
            "FetchInventoryDescendents2"
        });
        let read_scope = (ais.is_some() || legacy.is_some()).then(|| Arc::downgrade(&self.inventory_folder_scope));
        let http = self.sh.caps_http.clone();
        let events = self.sh.events.clone();
        tokio::spawn(async move {
            let count = if children.is_empty() { 1 } else { children.len() };
            let result = if let Some(cap) = ais {
                crate::inventory::ais::fetch_tree(&http, &cap, owner, parent, &children, depth).await
            } else if let Some(url) = legacy {
                let folders = if children.is_empty() { vec![parent] } else { children };
                let body = crate::inventory::fetch_request_body(&folders, owner);
                caps::post_llsd_as(&http, &url, &body, crate::probe::HttpKind::Inventory)
                    .await
                    .map(|v| crate::inventory::parse_fetch_response(&v))
                    .map_err(crate::inventory::ais::FetchError::from)
            } else {
                Err(crate::inventory::ais::FetchError::new(
                    crate::inventory::ais::FetchFailure::Fatal,
                    None,
                ))
            };
            if let Err(error) = result {
                log::warn!("background inventory fetch of {parent} failed ({count} folders, depth {depth}): {error}");
            }
            let _ = events.send(NetEvent::InventoryTreeFetched {
                request,
                result,
                read_scope,
            });
        });
    }

    /// LLAgentLanguage::update (indra/newview/llagentlanguage.cpp): the
    /// interface language and whether scripts may read it, to the agent
    /// region's UpdateAgentLanguage. The Second Life viewer posts it once a
    /// session, at login once the region has confirmed the arrival
    /// (llstartup.cpp, STATE_INVENTORY_SEND), and at no region change: the
    /// simulator hands it to the next region. Firestorm posts it again when
    /// LanguageIsPublic changes (LLAgentLanguage::init); here a language or
    /// privacy change does (`NetCommand::UpdateAgentLanguage`), the language
    /// changing without a restart.
    ///
    /// Called when the arrival is confirmed and when the agent region's
    /// capabilities come, whichever is last; a change made during a region
    /// change waits for the arrival the same way. Posted at CrossedRegion or
    /// TeleportFinish, before AgentMovementComplete, it was refused about
    /// once in two (grid reading of 2026-12-11: 5 refusals in 12 region
    /// changes, HTTP 4xx). One difference on purpose: a post that failed is
    /// tried again at the next arrival, where the Second Life viewer leaves
    /// the session without a language.
    fn post_agent_language_once(&self) {
        if !self.agent_moved || self.language_posted.load(Ordering::Relaxed) {
            return;
        }
        let Some(url) = self.main_cap("UpdateAgentLanguage") else { return };
        self.language_posted.store(true, Ordering::Relaxed);
        let (language, public) = self.sh.agent_language.lock().clone();
        let body = caps::agent_language_body(&language, public);
        let http = self.sh.caps_http.clone();
        let posted = self.language_posted.clone();
        tokio::spawn(async move {
            // (the error never holds the capability URL)
            if let Err(e) = caps::post_llsd(&http, &url, &body).await {
                posted.store(false, Ordering::Relaxed);
                log::warn!("Could not update agent language: {e}");
            }
        });
    }

    /// send_viewer_stats (indra/newview/llviewerstats.cpp): Linden Lab's
    /// viewer statistics to the agent region's `ViewerStats` capability
    /// (viewer_stats.rs). The schedule moves on even when the capability is
    /// missing, like the Legacy Viewer's timer.
    fn send_viewer_stats(&mut self) {
        let side = self.sh.viewer_stats.lock().clone();
        let sim_fps = self.viewer_stats.sent(Instant::now(), side.frames, side.render_time);
        let Some(url) = self.main_cap("ViewerStats") else {
            log::debug!("no ViewerStats capability: viewer statistics not sent");
            return;
        };
        let counters = crate::viewer_stats::NetCounters::read(&self.sh.stats);
        let unix_now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs() as i64);
        let mut body = crate::viewer_stats::body(&side, &counters, sim_fps, unix_now, self.regions_visited.len());
        log::debug!(
            "sending viewer statistics: {}",
            aurora_llsd::to_xml_string(&crate::viewer_stats::loggable(&body))
        );
        // (added after the log line: the session id never goes to the log)
        if let Llsd::Map(m) = &mut body {
            m.insert("session_id".into(), Llsd::Uuid(self.login.session_id));
        }
        let http = self.sh.caps_http.clone();
        let posts = self.sh.viewer_stats_posts.clone();
        posts.begin();
        tokio::spawn(async move {
            crate::viewer_stats::post(&http, &url, &body).await;
            posts.end();
        });
    }

    /// LLViewerRegion::setInterestListMode: the mode posted to one region's
    /// InterestList capability, `{"mode": "360" | "default"}` (nothing
    /// without the capability, nothing to a region already in that mode);
    /// the reply only logged.
    fn post_interest_list(&mut self, addr: SocketAddr) {
        let Some(sim) = self.sims.get_mut(&addr) else { return };
        let mode = interest_mode(self.interest_list, &self.interest_regions, sim.handle);
        // (a region whose capabilities have not come is left for their
        // arrival, as LLAgent::changeInterestListMode skips it)
        let Some(url) = sim.caps.get("InterestList").cloned() else { return };
        if sim.interest_list == mode {
            return;
        }
        sim.interest_list = mode;
        let handle = sim.handle;
        let http = self.sh.caps_http.clone();
        let tx = sim.interest_tx.get_or_insert_with(|| {
            let (tx, rx) = mpsc::unbounded_channel();
            tokio::spawn(interest_list_worker(rx, INTEREST_LIST_TIMEOUT, move |url, mode| {
                let http = http.clone();
                async move {
                    let body = caps::interest_list_body(mode);
                    match caps::post_llsd(&http, &url, &body).await {
                        Ok(_) => log::info!("InterestList mode {} posted to region {handle}", mode.as_str()),
                        Err(e) => log::warn!("InterestList mode {} not posted to region {handle}: {e}", mode.as_str()),
                    }
                }
            }));
            tx
        });
        let _ = tx.send((url, mode));
    }

    /// Only the current simulator may receive this round's bakes. The
    /// viewer revokes the permit when it cancels the round.
    fn bake_region(&self, permit: &crate::local_bakes::Permit) -> Option<SocketAddr> {
        let addr = self.main?;
        let sim = self.sims.get(&addr)?;
        (permit.destination()? == sim.bake_destination && crate::local_bakes::supported(&sim.caps)).then_some(addr)
    }

    /// The capability of the agent's region (cloned for a request task).
    fn main_cap(&self, name: &str) -> Option<String> {
        self.main.and_then(|a| self.sims.get(&a)).and_then(|s| s.caps.get(name).cloned())
    }

    fn sync_inventory_reader(&self, seed_resolved: bool) {
        if let Some(reader) = &self.inventory_reads {
            let seed_resolved = seed_resolved
                || self
                    .main
                    .and_then(|addr| self.sims.get(&addr))
                    .is_some_and(|sim| !sim.caps.is_empty());
            reader.retarget(self.main_cap("InventoryAPIv3"), seed_resolved);
        }
    }

    /// A request whose answer is this login's alone: it ends with the
    /// session. A region that does not answer has it told, or asked again,
    /// up to minutes later, when the next login would take it for its own.
    fn spawn_for_login(&mut self, request: impl Future<Output = ()> + Send + 'static) {
        while self.login_tasks.try_join_next().is_some() {}
        self.login_tasks.spawn(request);
    }

    /// LLAgent::sendMaturityPreferenceToServer: always answered, a missing
    /// capability or a failed request as None (handlePreferredMaturityError).
    fn set_maturity_preference(&mut self, maturity: u8) {
        let url = self.main_cap("UpdateAgentInformation");
        let body = caps::maturity_preference_body(maturity);
        let http = self.sh.caps_http.clone();
        let events = self.sh.events.clone();
        self.spawn_for_login(async move {
            let result = match url {
                Some(url) => caps::send_cap_body(http.post(&url).timeout(caps::REPLY_TIMEOUT), &body)
                    .await
                    .ok()
                    .map(|reply| caps::maturity_preference_reply(&reply)),
                None => None,
            };
            if result.is_none() {
                log::warn!("Could not update the maturity preference");
            }
            let _ = events.send(NetEvent::MaturityPreference(result));
        });
    }

    /// LLExperienceCache::requestExperiences: the details of experiences, on
    /// a task; the answer always names every one asked for.
    fn request_experiences(&self, ids: Vec<Uuid>) {
        let base = self.main_cap("GetExperienceInfo");
        let http = self.sh.caps_http.clone();
        let events = self.sh.events.clone();
        tokio::spawn(async move {
            let details = crate::experience::fetch_info(&http, base.as_deref(), &ids).await;
            let _ = events.send(NetEvent::ExperienceInfo(details));
        });
    }

    /// LLExperienceCache::getGroupExperiences, on a task.
    fn request_group_experiences(&self, group: Uuid) {
        let cap = self.main_cap("GroupExperiences");
        let http = self.sh.caps_http.clone();
        let events = self.sh.events.clone();
        tokio::spawn(async move {
            let ids = crate::experience::fetch_group_experiences(&http, cap.as_deref(), group).await;
            let _ = events.send(NetEvent::GroupExperiences { group, ids });
        });
    }

    /// LLFloaterExperiences::refreshContents: the lists of every tab, each
    /// on its own task so that one slow capability does not hold the others.
    fn request_my_experiences(&self) {
        use crate::experience::{ExperienceListKind as K, fetch_lists};
        for caps in [
            (&[K::Allowed, K::Blocked][..], "GetExperiences"),
            (&[K::Admin][..], "GetAdminExperiences"),
            (&[K::Contributor][..], "GetCreatorExperiences"),
            (&[K::Owned][..], "AgentExperiences"),
        ] {
            let (kinds, name) = caps;
            let cap = self.main_cap(name);
            let http = self.sh.caps_http.clone();
            let events = self.sh.events.clone();
            let kinds = kinds.to_vec();
            tokio::spawn(async move {
                for (kind, ids) in fetch_lists(&http, cap.as_deref(), &kinds).await {
                    let _ = events.send(NetEvent::ExperienceList { kind, ids });
                }
            });
        }
    }

    /// LLExperienceCache::get / set / forgetExperiencePermission.
    fn experience_permission(&self, experience: Uuid, change: crate::experience::ExperiencePermissionChange) {
        let cap = self.main_cap("ExperiencePreferences");
        let http = self.sh.caps_http.clone();
        let events = self.sh.events.clone();
        tokio::spawn(async move {
            let result = crate::experience::permission(&http, cap.as_deref(), experience, change).await;
            if let Err(e) = &result {
                log::warn!("experience {experience} permission ({change:?}): {e}");
            }
            let _ = events.send(NetEvent::ExperiencePermission {
                experience,
                change,
                result,
            });
        });
    }

    /// LLFloaterExperienceProfile::experienceIsAdmin: an administrator may
    /// edit only where the region has UpdateExperience.
    fn experience_admin(&self, experience: Uuid) {
        let update = self.main_cap("UpdateExperience").is_some();
        let cap = self.main_cap("IsExperienceAdmin");
        let http = self.sh.caps_http.clone();
        let events = self.sh.events.clone();
        tokio::spawn(async move {
            let admin = update && crate::experience::is_admin(&http, cap.as_deref(), experience).await;
            let _ = events.send(NetEvent::ExperienceAdmin { experience, admin });
        });
    }

    /// DayInjection::testExperiencesOnParcelCoro, on a task. A command that
    /// waited across a region change asks nothing: the parcel's local id
    /// means another parcel there.
    fn query_experiences(&self, handle: RegionHandle, parcel: i32, experiences: Vec<Uuid>) {
        let Some(sim) = self.main.and_then(|a| self.sims.get(&a)).filter(|sim| sim.handle == handle) else {
            return;
        };
        let Some(cap) = sim.caps.get("ExperienceQuery").cloned() else {
            log::info!("ExperienceQuery: not offered by region {handle:x}");
            return;
        };
        let http = self.sh.caps_http.clone();
        let events = self.sh.events.clone();
        tokio::spawn(async move {
            match crate::experience::refused_on_parcel(&http, &cap, parcel, &experiences).await {
                Ok(refused) => {
                    log::info!(
                        "ExperienceQuery (parcel {parcel}): {} asked, {} refused",
                        experiences.len(),
                        refused.len()
                    );
                    if !refused.is_empty() {
                        let _ = events.send(NetEvent::ExperiencesRefused {
                            handle,
                            parcel,
                            experiences: refused,
                        });
                    }
                }
                Err(e) => log::warn!("ExperienceQuery (parcel {parcel}): {e}"),
            }
        });
    }

    /// LLExperienceCache::updateExperience, on a task.
    fn update_experience(&self, experience: Uuid, body: aurora_llsd::Llsd) {
        let cap = self.main_cap("UpdateExperience");
        let http = self.sh.caps_http.clone();
        let events = self.sh.events.clone();
        tokio::spawn(async move {
            let result = crate::experience::update(&http, cap.as_deref(), experience, &body).await;
            if let Err(e) = &result {
                log::warn!("experience {experience} update: {e}");
            }
            let _ = events.send(NetEvent::ExperienceUpdated { experience, result });
        });
    }

    /// LLVOAvatarSelf::sendHoverHeight. A delayed command must never write
    /// to a different region after teleporting; never log a capability URL.
    fn set_hover_height(&self, region: RegionHandle, request: u64, value: f32) {
        let url = self
            .main
            .and_then(|address| self.sims.get(&address))
            .filter(|sim| sim.handle == region)
            .and_then(|sim| sim.caps.get("AgentPreferences"))
            .cloned();
        let body = caps::hover_height_body(value);
        let http = self.sh.caps_http.clone();
        let events = self.sh.events.clone();
        tokio::spawn(async move {
            // (neither reason holds the capability URL)
            let result = match (url, body) {
                (Some(url), Some(body)) => {
                    let post = caps::post_llsd(&http, &url, &body);
                    match tokio::time::timeout(Duration::from_secs(20), post).await {
                        Ok(Ok(_)) => Ok(()),
                        Ok(Err(e)) => Err(e.to_string()),
                        Err(_) => Err("timeout".to_owned()),
                    }
                }
                (None, _) => Err("the agent's region changed, or it has no AgentPreferences capability".to_owned()),
                (_, None) => Err("not a number".to_owned()),
            };
            if let Err(reason) = &result {
                log::warn!("Could not update avatar hover height: {reason}");
            }
            let _ = events.send(NetEvent::HoverHeightUpdated {
                region,
                request,
                success: result.is_ok(),
            });
        });
    }

    /// LLFloaterPermsDefault::updateCap / updateCapCoro: the masks to the
    /// agent region's AgentPreferences, tried MAX_HTTP_RETRIES (5) times,
    /// RETRY_TIMEOUT (5 s) apart. Without the capability yet, the region's
    /// capabilities post them when they arrive (`on_caps`). One difference
    /// on purpose: once a post has succeeded (sCapSent), updateCapCoro shows
    /// the DefaultObjectPermissions alert at each new failure reason during
    /// the retries; here the failure is told once, with the last reason,
    /// after the fifth try, so a passing outage shows one alert, not five.
    fn post_default_perms(&self) {
        let Some(masks) = self.default_perms.masks else {
            return;
        };
        let Some(url) = self
            .main
            .and_then(|address| self.sims.get(&address))
            .and_then(|sim| sim.caps.get("AgentPreferences"))
            .cloned()
        else {
            log::debug!("default object permissions: AgentPreferences not available yet");
            return;
        };
        let body = caps::default_object_perms_body(masks);
        let http = self.sh.caps_http.clone();
        let events = self.sh.events.clone();
        let sent = self.default_perms.sent.clone();
        tokio::spawn(async move {
            let mut reason = String::new();
            for attempt in 1..=5 {
                match tokio::time::timeout(Duration::from_secs(20), caps::post_llsd(&http, &url, &body)).await {
                    Ok(Ok(_)) => {
                        sent.store(true, Ordering::Relaxed);
                        log::info!("default object permissions sent to the simulator");
                        let _ = events.send(NetEvent::DefaultObjectPermsSent { result: Ok(()) });
                        return;
                    }
                    Ok(Err(e)) => reason = e.to_string(),
                    Err(_) => reason = "timeout".into(),
                }
                if attempt < 5 {
                    tokio::time::sleep(Duration::from_secs(5)).await;
                }
            }
            log::warn!("Unable to send default permissions ({reason}), giving up for now");
            let _ = events.send(NetEvent::DefaultObjectPermsSent { result: Err(reason) });
        });
    }

    fn notecard_copy_http(&mut self, callback: u32, result: Result<(), String>) {
        let Some((editor, notecard, open)) = self.notecard_copies.get(&callback).copied() else {
            return;
        };
        if let Err(reason) = result {
            self.notecard_copies.remove(&callback);
            self.inventory_callbacks.remove(&callback);
            emit(
                self.sh,
                NetEvent::NotecardInventoryCopied {
                    editor,
                    notecard,
                    open,
                    result: Err(reason),
                },
            );
        } else {
            emit(
                self.sh,
                NetEvent::NotecardCopySubmitted {
                    editor,
                    notecard,
                    result: Ok(()),
                },
            );
        }
    }

    fn fetch_items(
        &mut self,
        items: Vec<uuid::Uuid>,
        owner: uuid::Uuid,
        attachment: bool,
        offer_reply: Option<crossbeam_channel::Sender<crate::inventory::ais::ItemReads>>,
    ) {
        use crate::inventory::ais::ItemReads;
        let ais = (owner == self.agent_id()).then(|| self.main_cap("InventoryAPIv3")).flatten();
        // Offer verification must read the server afresh and return through
        // its private channel (#3957). It cannot share or be canceled by
        // ordinary inventory work that the model already considers known.
        if offer_reply.is_none()
            && let Some(cap) = ais.as_deref()
        {
            let reader = self
                .inventory_reads
                .get_or_insert_with(|| inventory_reads::Reader::new(self.sh.caps_http.clone(), self.sh.events.clone()));
            reader.enqueue(owner, items, cap.to_owned(), attachment);
            return;
        }
        let legacy = self.main_cap("FetchInventory2");
        let http = self.sh.caps_http.clone();
        let events = self.sh.events.clone();
        let private = offer_reply.is_some();
        let read = async move {
            let mut all = ItemReads::default();
            let mut receive = |mut reads: ItemReads| {
                if private {
                    all.items.append(&mut reads.items);
                    all.missing.append(&mut reads.missing);
                    all.failed.append(&mut reads.failed);
                } else {
                    send_item_reads(&events, reads, attachment, false);
                }
            };
            if let Some(cap) = ais {
                for chunk in items.chunks(crate::inventory::ais::ITEM_CHUNK) {
                    receive(crate::inventory::ais::read_items(&http, &cap, owner, chunk).await);
                }
            } else if let Some(url) = legacy {
                for chunk in items.chunks(50) {
                    let body = crate::inventory::fetch_items_body(chunk, owner);
                    // (each chunk answers within LEGACY_ITEM_TIMEOUT, so the
                    // viewer's one-read-at-a-time claim outlasts it)
                    let posted = tokio::time::timeout(LEGACY_ITEM_TIMEOUT, caps::post_llsd(&http, &url, &body))
                        .await
                        .unwrap_or_else(|_| Err(caps::CapsError::Http("timed out".to_owned())));
                    let reads = match posted {
                        Ok(doc) => crate::inventory::item_reads(&doc, chunk),
                        Err(e) => {
                            log::warn!("item fetch failed: {e}");
                            ItemReads {
                                failed: chunk.to_vec(),
                                ..Default::default()
                            }
                        }
                    };
                    receive(reads);
                }
            } else {
                receive(ItemReads {
                    failed: items,
                    ..Default::default()
                });
            }
            all
        };
        tokio::spawn(async move {
            if let Some(reply) = offer_reply {
                // A stalled inventory server must release the private check.
                // Dropping its sender leaves the original reserved for a manual recheck.
                if let Ok(reads) = tokio::time::timeout(crate::inventory::ais::REQUEST_TIMEOUT, read).await {
                    let _ = reply.try_send(reads);
                }
            } else {
                read.await;
            }
        });
    }

    /// LLAppearanceMgr::serverAppearanceUpdateCoro: POST the COF version;
    /// the server bakes the outfit and sends a new AvatarAppearance.
    fn request_server_appearance(&mut self, cof_version: i32) {
        transition::step(|| format!("appearance asked (UpdateAvatarAppearance, outfit version {cof_version})"));
        let Some(url) = self.main_cap("UpdateAvatarAppearance") else {
            log::warn!("no UpdateAvatarAppearance capability: appearance not requested");
            emit(
                self.sh,
                NetEvent::AppearanceRequestResult {
                    cof_version,
                    success: false,
                    expected: None,
                },
            );
            return;
        };
        let request = appearance_queue::Request { cof_version, url };
        let Some(first) = self.appearance_queue.lock().request(request) else {
            return;
        };
        let queue = self.appearance_queue.clone();
        let http = self.sh.caps_http.clone();
        let events = self.sh.events.clone();
        tokio::spawn(async move {
            appearance_queue::drain(&queue, first, |request| {
                let http = http.clone();
                let events = events.clone();
                async move {
                    let cof_version = request.cof_version;
                    let (success, expected) = post_appearance_request(&http, request).await;
                    if success {
                        log::info!("server appearance requested for COF version {cof_version}");
                    }
                    let _ = events.send(NetEvent::AppearanceRequestResult {
                        cof_version,
                        success,
                        expected,
                    });
                    success
                }
            })
            .await;
        });
    }

    /// LLAppearanceMgr::syncCofVersionAndRefreshCoro: GET the capability,
    /// which steps the Current Outfit folder's version on the server and
    /// answers it ({"version": n}); retried as Firestorm does (BAKE_RETRY_*:
    /// five more times, 1, 3, 7, 15 then 31 s apart).
    fn increment_cof_version(&mut self) {
        transition::step(|| "outfit version increment asked (IncrementCOFVersion)".to_string());
        /// BAKE_RETRY_MAX_COUNT (llappearancemgr.cpp).
        const BAKE_RETRY_MAX: u32 = 5;
        let Some(url) = self.main_cap("IncrementCOFVersion") else {
            log::warn!("no IncrementCOFVersion capability: COF version not stepped");
            emit(self.sh, NetEvent::CofVersionIncremented(None));
            return;
        };
        let http = self.sh.caps_http.clone();
        let events = self.sh.events.clone();
        let queue = self.appearance_queue.clone();
        self.spawn_for_login(async move {
            let mut retries = 0u32;
            let version = loop {
                let result = caps::get_xml(&http, &url).send().await;
                let reply = match result {
                    Ok(resp) if resp.status().is_success() => {
                        let doc = crate::http_body::read(resp, crate::http_body::SMALL_REPLY)
                            .await
                            .ok()
                            .and_then(|b| aurora_llsd::from_xml(&b).ok());
                        match doc {
                            Some(d) if d.has("version") => Ok(d["version"].as_i32()),
                            _ => Err("malformed response".to_string()),
                        }
                    }
                    Ok(resp) => Err(format!("HTTP {}", resp.status().as_u16())),
                    Err(e) => Err(e.without_url().to_string()),
                };
                match reply {
                    Ok(v) => {
                        log::info!("Current Outfit folder version stepped to {v}");
                        break Some(v);
                    }
                    Err(e) if retries < BAKE_RETRY_MAX => {
                        retries += 1;
                        let wait = 2u64.pow(retries) - 1;
                        log::warn!("COF version increment failed: {e}; retry {retries} in {wait} s");
                        tokio::time::sleep(std::time::Duration::from_secs(wait)).await;
                    }
                    Err(e) => {
                        log::warn!("COF version increment failed: {e}; giving up");
                        break None;
                    }
                }
            };
            if let Some(v) = version {
                queue.lock().stepped(v);
            }
            let _ = events.send(NetEvent::CofVersionIncremented(version));
        });
    }

    /// An ObjectUpdate block `objects::parse_full` did not read (an
    /// ObjectData size it does not know): the object is dropped, and the
    /// simulator, which sent it, does not send it again. Warned once per
    /// simulator and size, then counted (issue #2747: avatars whose worn
    /// objects never show). The Legacy Viewer also reads the 16, 32 and 48
    /// byte sizes (LLViewerObject::processUpdateMessage, OUT_FULL); this
    /// only says whether the grid sends them.
    fn note_rejected_full(&mut self, from: SocketAddr, b: &aurora_msg::msgs::object_update::ObjectData) {
        let size = b.object_data.len();
        self.sh.stats.objects_unread.fetch_add(1, Ordering::Relaxed);
        self.trace_unread(from, crate::worn_trace::Form::Full, b.full_id, b.id);
        if self.rejected_full.insert((from, size)) {
            log::warn!(
                "ObjectUpdate block not read: ObjectData of {size} bytes (object {}, local id {}, pcode {}, parent {}, attach state {}) \
                 from region {}; the next ones of this size from this region are counted, not logged",
                b.full_id,
                b.id,
                b.p_code,
                b.parent_id,
                b.state,
                transition::grid(self.handle_of(from)),
            );
        }
    }

    /// The same for an ObjectUpdateCompressed block, cut short (issue
    /// #1858): warned for the first ones, then counted.
    fn note_rejected_compressed(&mut self, from: SocketAddr, data: &[u8], update_flags: u32) {
        let n = self.sh.stats.objects_unread.fetch_add(1, Ordering::Relaxed);
        let ids = objects::compressed_ids(data);
        if let Some((id, local_id)) = ids {
            self.trace_unread(from, crate::worn_trace::Form::Compressed, id, local_id);
        }
        if n < 20 {
            log::warn!(
                "ObjectUpdateCompressed block not read: {} bytes, flags {update_flags:#x} ({}) from region {}",
                data.len(),
                ids.map_or("no id".to_string(), |(id, local_id)| format!("object {id}, local id {local_id}")),
                transition::grid(self.handle_of(from)),
            );
        }
    }

    /// AURORA_WORN_TRACE (worn_trace.rs): objects read from a message, and
    /// one that could not be.
    fn trace_read(&self, from: SocketAddr, form: crate::worn_trace::Form, objects: &[objects::ObjectUpdate]) {
        if crate::worn_trace::enabled() && !objects.is_empty() {
            let handle = self.handle_of(from);
            self.sh.stats.worn.lock().read(handle, form, objects, Instant::now());
        }
    }

    fn trace_unread(&self, from: SocketAddr, form: crate::worn_trace::Form, id: Uuid, local_id: u32) {
        if crate::worn_trace::enabled() {
            let handle = self.handle_of(from);
            self.sh.stats.worn.lock().unread(handle, form, id, local_id, Instant::now());
        }
    }

    /// Objects asked for by id, not because the simulator named them: always
    /// a total miss, like LLViewerObject::requestObjectUpdate and
    /// LLViewerRegion::addCacheMissFull (Second Life viewer,
    /// indra/newview/llviewerobject.cpp, llviewerregion.cpp).
    fn request_by_id(&mut self, addr: SocketAddr, local_ids: &[u32]) {
        let objects: Vec<_> = local_ids.iter().map(|&id| (id, CacheMiss::Total)).collect();
        self.request_objects(addr, &objects);
    }

    /// Asks a simulator for objects, each with why it is asked for
    /// (LLViewerRegion::requestCacheMisses, Second Life viewer,
    /// indra/newview/llviewerregion.cpp: a type per block, 255 blocks per
    /// message).
    fn request_objects(&mut self, addr: SocketAddr, objects: &[(u32, CacheMiss)]) {
        crate::probe::objects(crate::probe::ObjectKind::Requested, objects.len());
        for chunk in objects.chunks(255) {
            let mut m = RequestMultipleObjects::default();
            m.agent_data.agent_id = self.agent_id();
            m.agent_data.session_id = self.session_id();
            m.object_data = chunk
                .iter()
                .map(|&(id, miss)| request_multiple_objects::ObjectData {
                    cache_miss_type: miss as u8,
                    id,
                })
                .collect();
            self.send(addr, &m, true);
        }
    }

    // --------------------------------------------------------- event queue

    /// The simulator of a region. A previous simulator retained as a
    /// neighbour can share the agent's region handle (`shadows_main`): the
    /// agent's own circuit answers then, never the first one the map yields.
    fn sim_for_handle(&self, handle: RegionHandle) -> Option<SocketAddr> {
        if let Some(main) = self.main.filter(|main| self.sims.get(main).is_some_and(|sim| sim.handle == handle)) {
            return Some(main);
        }
        self.sims.iter().find(|(_, s)| s.handle == handle).map(|(a, _)| *a)
    }

    /// The answer to a new seed starts no event queue: the old one, if it
    /// gave up while the answer was awaited, is lost after all.
    fn old_event_queue_lost(&mut self, addr: SocketAddr) {
        let lost = |sim: &Sim| sim.eq_lost.load(Ordering::Acquire) && !sim.seed_awaited();
        if self.main == Some(addr) && self.sims.get(&addr).is_some_and(lost) {
            self.disconnect_without_events(addr);
        }
    }

    /// The event queue of a simulator gave up. Like LLEventPollImpl (the end
    /// of eventPollCoro): without the queue of the agent's region teleports,
    /// IM sessions, parcel events and region crossings all fail and nothing
    /// gets better before a new login, so the session ends now with the
    /// "connection lost" message; a neighbour only loses its own events.
    ///
    /// The region still answers on UDP, so it is told the session ends:
    /// LLAppViewer::forceDisconnect sends a LogoutRequest once the session
    /// has started (`sendSimpleLogoutRequest`, once per session), or the
    /// region keeps the agent and the next arrival there finds it still in
    /// place (#2748). The silent region of `tick` gets none: its circuit is
    /// dead, and LLMessageSystem::sendMessage drops what is sent to a dead
    /// circuit.
    fn on_eq_lost(&mut self, addr: SocketAddr, queue: u64) {
        transition::link(|| format!("event queue of region {} gave up", transition::grid(self.handle_of(addr))));
        // (a queue replaced since, after a new seed capability, is not lost.
        // Told by its number: its task may not be marked finished yet)
        if self.sims.get(&addr).is_none_or(|sim| sim.eq_queue != queue) {
            return;
        }
        if self.main != Some(addr) {
            log::warn!("event queue of neighbour {addr} lost: it stays without its events until the agent enters it");
            return;
        }
        // (the old seed's queue runs until the new one's answer starts
        // another: if none does, `on_caps` comes back here)
        if self.sims.get(&addr).is_some_and(Sim::seed_awaited) {
            log::warn!("event queue of the agent's region {addr} lost: its new seed capability may start another");
            return;
        }
        self.disconnect_without_events(addr);
    }

    fn disconnect_without_events(&mut self, addr: SocketAddr) {
        log::warn!("event queue of the agent's region {addr} lost: disconnecting");
        // (STATE_STARTED: the first arrival is behind; a logout under way
        // has already sent its request)
        if !self.login_arrival && self.logout_started.is_none() {
            self.send_logout_request();
        }
        self.finish(NetEvent::Disconnected {
            reason: aurora_i18n::tr!("session-connection-to-the-region-was-lost").into(),
            lost: true,
        });
    }

    fn on_eq_event(&mut self, e: EqEvent) {
        log::debug!("EQ {} from {}", e.message, e.sim);
        if transition::running() && self.main == Some(e.sim) {
            transition::step_once("first event", || format!("first event queue event of the region ({})", e.message));
        }
        let b = &e.body;
        if self.on_inventory_eq(&e) || self.on_experience_eq(&e) {
            return;
        }
        if self.on_social_eq(&e.message, b)
            || self.on_land_eq(&e.message, self.handle_of(e.sim), b)
            || self.on_search_eq(&e.message, b)
            || self.on_groups_eq(&e.message, b)
            || self.on_build_eq(&e.message, self.handle_of(e.sim), b)
        {
            return;
        }
        match e.message.as_str() {
            "OpenRegionInfo" => {
                if let Some(sim) = self.sims.get(&e.sim) {
                    let value = &b["MaxLinkCount"];
                    let max_children = (!value.is_undef()).then(|| {
                        let value = value.as_i32();
                        if value < 0 { 10000 } else { value as u32 }
                    });
                    emit(
                        self.sh,
                        NetEvent::RegionLinkLimit {
                            handle: sim.handle,
                            max_children,
                        },
                    );
                    emit(
                        self.sh,
                        NetEvent::OpenRegionSettings {
                            handle: sim.handle,
                            settings: Box::new(crate::open_region::OpenRegionSettings::from_llsd(b)),
                        },
                    );
                }
            }
            "EnableSimulator" => {
                for info in b["SimulatorInfo"].as_array() {
                    // queued by the poller of a circuit closed since: the
                    // Second Life viewer's poller (LLEventPoll) stops with
                    // its region; this check is Aurora's own guard on what
                    // was already queued
                    if !self.sims.contains_key(&e.sim) {
                        log::info!("EnableSimulator from {}, whose circuit is closed: ignored", e.sim);
                        break;
                    }
                    let handle = info["Handle"].as_u64();
                    let Some(ip) = ip_from_llsd(&info["IP"]) else {
                        continue;
                    };
                    let port = info["Port"].as_i32() as u16;
                    let size = (region_side(info["RegionSizeX"].as_u32()), region_side(info["RegionSizeY"].as_u32()));
                    let addr = SocketAddr::V4(SocketAddrV4::new(ip, port));
                    // process_enable_simulator (llworld.cpp): no circuit to a
                    // neighbour; the simulator keeps its child agent
                    if self.refuse_neighbours && self.main.is_some_and(|main| main != addr) {
                        transition::link(|| {
                            format!(
                                "EnableSimulator region {} ({addr}) ignored: neighbours off",
                                transition::grid(handle)
                            )
                        });
                        continue;
                    }
                    transition::link(|| {
                        let known = if self.sims.contains_key(&addr) {
                            ", circuit already open"
                        } else {
                            ""
                        };
                        format!("EnableSimulator region {} ({addr}){known}", transition::grid(handle))
                    });
                    if self.sims.contains_key(&addr) {
                        let previous = self.sims.get(&addr).map(|sim| sim.handle);
                        if self.main == Some(addr) && previous != Some(handle) {
                            // The agent's own region keeps its identity:
                            // in the Second Life viewer addRegion only adds
                            // a second region for the host, and the host's
                            // messages still reach the agent's region (the
                            // first one getRegion finds). Only an arrival
                            // (switch_region) changes the agent's region.
                            log::warn!(
                                "EnableSimulator announces region {handle:x} on {addr}, the agent's region {:x}: kept",
                                previous.unwrap_or_default()
                            );
                        } else {
                            // Known host, possibly a new handle: the circuit
                            // and its event queue stay, only what the host
                            // is now is rewritten, and UseCircuitCode is
                            // resent below. Another entry holding the new
                            // handle is closed first, as in add_sim.
                            self.close_handle_holder(handle, addr);
                            if let Some(previous) = previous.filter(|previous| *previous != handle) {
                                // World keys its objects and region state
                                // by handle. Retire the old identity before
                                // the entry changes, or those objects
                                // outlive it; a features answer for it is
                                // stopped first, or it brings it back.
                                if let Some(sim) = self.sims.get_mut(&addr) {
                                    sim.cancel_features();
                                }
                                self.retire_region(addr, previous);
                                self.move_region(addr, handle);
                            }
                            if let Some(sim) = self.sims.get_mut(&addr) {
                                sim.size = size;
                            }
                        }
                        self.use_circuit_again(addr, "EnableSimulator");
                    } else {
                        self.add_sim(addr, handle, size, false);
                    }
                }
            }
            "EstablishAgentCommunication" => {
                let ipport = b["sim-ip-and-port"].as_str();
                transition::link(|| format!("EstablishAgentCommunication for {ipport}"));
                let seed = b["seed-capability"].as_str().to_owned();
                if let Ok(addr) = ipport.parse::<SocketAddr>() {
                    self.set_seed(addr, seed);
                }
            }
            "TeleportFinish" => {
                let info = &b["Info"][0];
                // process_teleport_finish: only our own agent's
                if info["AgentID"].as_uuid() != self.login.agent_id {
                    log::warn!("TeleportFinish for another agent ({}): ignored", info["AgentID"].as_uuid());
                    return;
                }
                transition::step(|| {
                    format!(
                        "TeleportFinish to region {}, flags {:#x}",
                        transition::grid(info["RegionHandle"].as_u64()),
                        info["TeleportFlags"].as_u64()
                    )
                });
                emit(
                    self.sh,
                    NetEvent::TeleportFinished {
                        handle: info["RegionHandle"].as_u64(),
                        flying: info["TeleportFlags"].as_u64() & (1 << 13) != 0,
                    },
                );
                log::info!(
                    "TeleportFinish: region {:x}, flags {:#x}",
                    info["RegionHandle"].as_u64(),
                    info["TeleportFlags"].as_u64()
                );
                self.far.teleported();
                self.switch_region(
                    info["RegionHandle"].as_u64(),
                    ip_from_llsd(&info["SimIP"]),
                    info["SimPort"].as_i32() as u16,
                    info["SeedCapability"].as_str().to_owned(),
                    (region_side(info["RegionSizeX"].as_u32()), region_side(info["RegionSizeY"].as_u32())),
                    true,
                );
            }
            "CrossedRegion" => {
                let rd = &b["RegionData"][0];
                // process_crossed_region: only our own agent and session
                let agent = &b["AgentData"][0];
                if agent["AgentID"].as_uuid() != self.login.agent_id || agent["SessionID"].as_uuid() != self.login.session_id {
                    log::warn!("CrossedRegion with another agent or session id: ignored");
                    return;
                }
                transition::begin(
                    transition::Kind::Crossing,
                    || format!("CrossedRegion to region {}", transition::grid(rd["RegionHandle"].as_u64())),
                    &self.sh.stats,
                );
                self.switch_region(
                    rd["RegionHandle"].as_u64(),
                    ip_from_llsd(&rd["SimIP"]),
                    rd["SimPort"].as_i32() as u16,
                    rd["SeedCapability"].as_str().to_owned(),
                    (region_side(rd["RegionSizeX"].as_u32()), region_side(rd["RegionSizeY"].as_u32())),
                    false,
                );
            }
            "ParcelProperties" => {
                let sim = e.sim;
                self.on_parcel_properties(sim, b);
            }
            "ParcelVoiceInfo" => self.on_parcel_voice_info(e.sim, b),
            "LandStatReply" => {
                let sim = e.sim;
                self.on_land_stat_reply(sim, b);
            }
            "TeleportFailed" => {
                let reason = b["Info"][0]["Reason"].as_str().to_owned();
                let alert = &b["AlertInfo"][0];
                let code = alert["Message"].as_str().to_owned();
                transition::end(
                    Some(transition::Kind::Teleport),
                    &format!(
                        "failed (TeleportFailed: {reason}{})",
                        if code.is_empty() { String::new() } else { format!(", {code}") }
                    ),
                    &self.sh.stats,
                );
                // handle_teleport_access_blocked: a refusal for the rating
                let extra = crate::teleport_access::extra_bytes(&alert["ExtraParams"]);
                if let Some(blocked) = crate::teleport_access::from_alert_info(&code, &extra) {
                    emit(self.sh, NetEvent::TeleportAccessBlocked(blocked));
                }
                emit(self.sh, crate::teleport_failed::event(reason, Some((code, &extra))));
            }
            "DisableSimulator" => {
                transition::link(|| {
                    format!(
                        "DisableSimulator from region {} (event queue)",
                        transition::grid(self.handle_of(e.sim))
                    )
                });
                if self.main != Some(e.sim) {
                    self.remove_sim(e.sim);
                }
            }
            // the region console's output (ConsoleResponseNode,
            // llfloaterregiondebugconsole.cpp)
            "SimConsoleResponse" => {
                emit(self.sh, NetEvent::SimConsoleReply(Ok(crate::sim_console::response_text(b))));
            }
            // LLSetDisplayNameReply (llviewerdisplayname.cpp)
            "SetDisplayNameReply" => {
                let status = b["status"].as_i32();
                let reason = b["reason"].to_string_value();
                log::info!("SetDisplayNameReply: {status} {reason}");
                emit(
                    self.sh,
                    NetEvent::SetDisplayNameReply {
                        status,
                        reason,
                        content: b["content"].clone(),
                    },
                );
            }
            // LLDisplayNameUpdate (llviewerdisplayname.cpp)
            "DisplayNameUpdate" => {
                let mut name = AvatarNameData::from_llsd(&b["agent"]);
                let agent_id = b["agent_id"].as_uuid();
                if !agent_id.is_nil() {
                    name.id = agent_id;
                }
                if !name.id.is_nil() {
                    let old_display_name = b["old_display_name"].to_string_value();
                    emit(self.sh, NetEvent::DisplayNameUpdate { name, old_display_name });
                }
            }
            _ => {}
        }
    }

    /// The agent's region becomes this one. `teleport`: TeleportFinish, which
    /// tells the destination about this viewer again even when its circuit
    /// is open (process_teleport_finish: UseCircuitCode, then
    /// CompleteAgentMovement); CrossedRegion sends CompleteAgentMovement
    /// alone (process_crossed_region).
    fn switch_region(&mut self, handle: RegionHandle, ip: Option<Ipv4Addr>, port: u16, seed: String, size: (u32, u32), teleport: bool) {
        let Some(ip) = ip else {
            log::warn!("region switch without IP");
            return;
        };
        let addr = SocketAddr::V4(SocketAddrV4::new(ip, port));
        if let Some(sim) = self.sims.get(&addr) {
            transition::step(|| {
                format!(
                    "circuit to region {} already open for {:.1} s (UseCircuitCode {}), capabilities {}",
                    transition::grid(handle),
                    sim.ucc_sent_at.elapsed().as_secs_f32(),
                    if sim.link_up { "acknowledged" } else { "not acknowledged yet" },
                    if sim.caps.is_empty() { "not known yet" } else { "known" }
                )
            });
        }
        let previous = self.main.filter(|m| *m != addr);
        // a known host now answering for another region: LLWorld::addRegion
        // gives the new handle a new LLViewerRegion, with no handshake or
        // features yet. Here one circuit per host: the region it was has no
        // circuit left and is retired (kept while another circuit holds its
        // handle), and what described it (its handshake, its features
        // request, its object cache) goes with it, as on EnableSimulator
        let moved_from = self.sims.get(&addr).map(|sim| sim.handle).filter(|old| *old != handle);
        if teleport && self.sims.contains_key(&addr) {
            self.use_circuit_again(addr, "TeleportFinish");
        } else {
            self.add_sim(addr, handle, size, false);
        }
        if let Some(sim) = self.sims.get_mut(&addr) {
            sim.handle = handle;
            sim.inventory_api_retries = 0;
            sim.inventory_api_retry_at = None;
            if moved_from.is_some() {
                sim.cancel_features();
                sim.owe_features();
                sim.handshake = None;
                sim.check = None;
                sim.max_tasks = None;
                sim.handshake_owed = false;
            }
        }
        // (while the agent's region is on the old handle, World has its own)
        let retired = moved_from.filter(|old| !self.shadows_main(addr, *old));
        if moved_from.is_some() {
            self.let_object_cache_go(addr);
            // (set_main compares hosts: the agent's own host on a new
            // handle takes that handle over from the circuits on it)
            self.region_to_new_main(addr);
        }
        self.agent_moved = false;
        // CompleteAgentMovement is queued first: the seed `set_main` takes
        // is asked once it has gone (`ask_seed`)
        self.complete_agent_movement(addr);
        self.set_main(addr, seed);
        // after MainRegionChanged: a neighbour left on the old handle
        // publishes its region info again, and its no-fly flag must not
        // land the agent, which has left that handle
        if let Some(old) = retired {
            self.retire_region(addr, old);
        }
        if let Some(previous) = previous.filter(|p| self.sims.contains_key(p)) {
            transition::step(|| format!("previous region {} kept as a neighbour", transition::grid(self.handle_of(previous))));
        }
    }

    // ------------------------------------------------------------- packets

    fn on_datagram(&mut self, data: &[u8], from: SocketAddr) {
        let stats = &self.sh.stats;
        stats.packets_in.fetch_add(1, Ordering::Relaxed);
        stats.bytes_in.fetch_add(data.len() as u64, Ordering::Relaxed);
        let pkt = match parse_packet(data) {
            Ok(p) => p,
            Err(e) => {
                log::debug!("bad packet from {from}: {e}");
                stats.decode_errors.fetch_add(1, Ordering::Relaxed);
                return;
            }
        };
        if pkt.flags & aurora_msg::PacketFlags::ZEROCODED != 0 {
            stats.zero_coded_in.fetch_add(1, Ordering::Relaxed);
            stats.zero_coded_bytes_in.fetch_add(data.len() as u64, Ordering::Relaxed);
            stats.zero_decoded_bytes_in.fetch_add(pkt.expanded_len as u64, Ordering::Relaxed);
        }
        let Some(sim) = self.sims.get_mut(&from) else {
            log::debug!("packet from {from}, which is not one of our circuits");
            stats.off_circuit.fetch_add(1, Ordering::Relaxed);
            return;
        };
        sim.packets_in += 1;
        crate::probe::message_in(pkt.id, data.len());
        if !sim.circuit.on_receive(pkt.flags, pkt.sequence, &pkt.acks) {
            stats.duplicates.fetch_add(1, Ordering::Relaxed);
            return;
        }
        sim.circuit.note_sequence(pkt.sequence, pkt.resent(), stats);
        if let Some(download) = crate::viewer_stats::Download::of(pkt.id) {
            let bytes = crate::viewer_stats::counted_size(data.len(), pkt.acks.len());
            match download {
                crate::viewer_stats::Download::Object => stats.object_bytes.fetch_add(bytes, Ordering::Relaxed),
                crate::viewer_stats::Download::World => stats.world_bytes.fetch_add(bytes, Ordering::Relaxed),
            };
        }
        // LLTemplateMessageReader::validateMessage: a message the template
        // marks UDPBlackListed, or the login reply's udp_blacklist names,
        // comes through the event queue only. One that arrives by UDP is
        // neither read nor acked (LLMessageSystem::checkMessages).
        if aurora_msg::message_info(pkt.id).is_some_and(|i| i.udp_blacklisted) || self.udp_banned.contains(&pkt.id) {
            let name = aurora_msg::message_info(pkt.id).map(|i| i.name).unwrap_or("?");
            let n = self.udp_banned_seen.entry(name).or_default();
            *n += 1;
            if *n <= 3 || n.is_multiple_of(100) {
                log::warn!("received {name} by UDP from {from}, which the grid sends only through the event queue: ignored (#{n})");
            }
            return;
        }
        match self.dispatch(from, &pkt) {
            // ack only now (the handler may also have removed the circuit)
            Ok(()) => {
                if let Some(sim) = self.sims.get_mut(&from) {
                    sim.circuit.accept(pkt.flags, pkt.sequence);
                }
            }
            Err(e) => self.on_decode_failure(from, &pkt, &e),
        }
    }

    /// A known message that does not decode is not acked (the simulator
    /// resends it, as for LL's message system) and is logged: a lost
    /// RegionHandshake, for one, leaves the region without terrain or
    /// objects. Warnings are rate-limited per message.
    fn on_decode_failure(&mut self, from: SocketAddr, pkt: &IncomingPacket, e: &aurora_msg::DecodeError) {
        self.sh.stats.decode_errors.fetch_add(1, Ordering::Relaxed);
        if let Some(sim) = self.sims.get_mut(&from) {
            sim.decode_failures += 1;
        }
        let name = aurora_msg::message_info(pkt.id).map(|i| i.name).unwrap_or("?");
        let n = self.decode_failures.entry(name).or_default();
        *n += 1;
        if *n <= 3 || n.is_multiple_of(100) {
            log::warn!(
                "failed to decode {name} from {from} (#{n}, seq {}{}{}, {} body bytes): {e}",
                pkt.sequence,
                if pkt.reliable() {
                    ", reliable: not acked, will be resent"
                } else {
                    ""
                },
                if pkt.resent() { ", resent" } else { "" },
                pkt.body.len(),
            );
        }
    }

    fn handle_of(&self, addr: SocketAddr) -> RegionHandle {
        self.sims.get(&addr).map(|s| s.handle).unwrap_or(0)
    }

    /// `LLMessageSystem::sendSemiReliable` (indra/llmessage/message.cpp):
    /// one reliable send, never resent, given up after
    /// `max(1 s, 5 × getPingDelayAveraged())`, the circuit's own timeout
    /// for a reliable packet (`timeout: None`).
    fn send_semi<M: Msg>(&mut self, addr: SocketAddr, msg: &M) {
        let Some(sim) = self.sims.get_mut(&addr) else {
            return;
        };
        let _ = sim.circuit.send_reliable_with(
            &self.sock,
            &self.sh.stats,
            msg,
            Resend {
                timeout: None,
                max_retries: 0,
            },
        );
    }

    fn flush_host_images(&mut self, now: Instant) {
        // a region without a circuit keeps its requests due: they leave when
        // it connects, not 10 s later (LLMessageSystem drops a send to an
        // unknown host, and Firestorm waits for its next pass)
        let mut images = std::mem::take(&mut self.images);
        let batches = images.take_outbound(now, |region| self.sim_for_handle(region), |addr| self.sims.contains_key(&addr));
        for (id, region, generation) in images.take_reopened() {
            emit(self.sh, NetEvent::HostImageReopened { id, region, generation });
        }
        self.images = images;
        for batch in batches {
            let message = crate::image_udp::request_message(self.agent_id(), self.session_id(), &batch.items);
            self.send_semi(batch.to, &message);
        }
    }

    /// Whether `from` is the circuit the image is asked of, and still its
    /// region's: two can hold one handle while a region hands over.
    fn answers_host_image(&self, id: &Uuid, from: SocketAddr) -> bool {
        self.images.asked(id) == Some(from) && self.sim_for_handle(self.handle_of(from)) == Some(from)
    }

    fn on_image_data(&mut self, from: SocketAddr, pkt: &IncomingPacket) -> Result<(), aurora_msg::DecodeError> {
        let message: ImageData = pkt.decode()?;
        let id = message.image_id.id;
        if !self.answers_host_image(&id, from) {
            return Ok(());
        }
        let region = self.handle_of(from);
        if let Some(arrival) = self.images.header(
            id,
            region,
            message.image_id.packets,
            message.image_id.size,
            message.image_data.data,
            Instant::now(),
        ) {
            self.emit_host_image(id, region, arrival);
        }
        Ok(())
    }

    fn emit_host_image(&self, id: Uuid, region: u64, arrival: crate::image_udp::Arrival) {
        let Some((_, generation)) = self.images.request(&id) else {
            return;
        };
        let bytes = match arrival {
            crate::image_udp::Arrival::Complete(bytes) => Some(bytes),
            crate::image_udp::Arrival::GaveUp => {
                log::info!("host bake {id}: its packets never added up to its size, given up");
                None
            }
        };
        emit(
            self.sh,
            NetEvent::HostImage {
                id,
                region,
                generation,
                bytes,
            },
        );
    }

    fn on_image_packet(&mut self, from: SocketAddr, pkt: &IncomingPacket) -> Result<(), aurora_msg::DecodeError> {
        let message: ImagePacket = pkt.decode()?;
        let id = message.image_id.id;
        if !self.answers_host_image(&id, from) {
            return Ok(());
        }
        let region = self.handle_of(from);
        if let Some(arrival) = self
            .images
            .packet(id, region, message.image_id.packet, message.image_data.data, Instant::now())
        {
            self.emit_host_image(id, region, arrival);
        }
        Ok(())
    }

    fn on_image_missing(&mut self, from: SocketAddr, pkt: &IncomingPacket) -> Result<(), aurora_msg::DecodeError> {
        let message: ImageNotInDatabase = pkt.decode()?;
        let id = message.image_id.id;
        if !self.answers_host_image(&id, from) {
            return Ok(());
        }
        if self.images.not_in_database(id, self.handle_of(from))
            && let Some((region, generation)) = self.images.request(&id)
        {
            emit(
                self.sh,
                NetEvent::HostImage {
                    id,
                    region,
                    generation,
                    bytes: None,
                },
            );
        }
        Ok(())
    }

    fn dispatch(&mut self, from: SocketAddr, pkt: &IncomingPacket) -> Result<(), aurora_msg::DecodeError> {
        let id = pkt.id;
        if self.dispatch_inventory_upload(from, pkt)?
            || self.dispatch_inventory_preview(from, pkt)?
            || self.dispatch_script_transfer(from, pkt)?
            || self.dispatch_object_actions(from, pkt)?
            || self.dispatch_terrain_raw(from, pkt)?
            || self.dispatch_social(from, pkt)?
            || self.dispatch_estate(from, pkt)?
            || self.dispatch_land(from, pkt)?
            || self.dispatch_search(from, pkt)?
            || self.dispatch_groups(pkt)?
            || self.dispatch_build(pkt)?
            || self.dispatch_god(pkt)?
        {
            return Ok(());
        }
        if id == ImageData::ID {
            return self.on_image_data(from, pkt);
        } else if id == ImagePacket::ID {
            return self.on_image_packet(from, pkt);
        } else if id == ImageNotInDatabase::ID {
            return self.on_image_missing(from, pkt);
        }
        if id == PacketAck::ID {
            let m: PacketAck = pkt.decode()?;
            if let Some(sim) = self.sims.get_mut(&from) {
                sim.circuit.ack_received(m.packets.iter().map(|p| p.id));
            }
        } else if id == StartPingCheck::ID {
            let m: StartPingCheck = pkt.decode()?;
            let mut r = CompletePingCheck::default();
            r.ping_id.ping_id = m.ping_id.ping_id;
            self.send(from, &r, false);
        } else if id == CompletePingCheck::ID {
            let m: CompletePingCheck = pkt.decode()?;
            let is_main = self.main == Some(from);
            if let Some(sim) = self.sims.get_mut(&from)
                && let Some(rtt) = sim.circuit.on_ping_reply(m.ping_id.ping_id)
                && is_main
            {
                self.sh.stats.ping_ms.store(rtt.as_millis() as u32, Ordering::Relaxed);
                self.sh
                    .stats
                    .ping_avg_ms
                    .store(sim.circuit.rtt.as_millis() as u32, Ordering::Relaxed);
            }
        } else if id == ObjectUpdate::ID {
            let m: ObjectUpdate = pkt.decode()?;
            self.set_time_dilation(from, m.region_data.time_dilation);
            if transition::running() && self.main == Some(from) {
                transition::step_once("first objects", || "first object update of the region (ObjectUpdate)".to_string());
            }
            let mut objects = Vec::with_capacity(m.object_data.len());
            for b in &m.object_data {
                match objects::parse_full(b) {
                    Some(u) => objects.push(u),
                    None => self.note_rejected_full(from, b),
                }
            }
            self.attach_queue
                .observe(objects.iter().map(|o| o.name_values.as_str()), Instant::now());
            self.sh.stats.note_objects_full(self.handle_of(from), objects.len() as u64);
            crate::probe::objects(crate::probe::ObjectKind::Full, objects.len());
            self.trace_read(from, crate::worn_trace::Form::Full, &objects);
            let mut taken = Taken::default();
            let me = self.agent_id();
            if let Some(cache) = self.object_cache.get_mut(from) {
                for o in &objects {
                    cache.sent(o, me, &mut taken);
                    // (only the compressed form is saved)
                    cache.forget_saved(o.local_id);
                }
            }
            self.hide_saved(from, &mut taken);
            self.answer_check(from, &objects);
            if !objects.is_empty() {
                emit(
                    self.sh,
                    NetEvent::ObjectUpdates {
                        handle: self.handle_of(from),
                        objects,
                    },
                );
            }
            self.show_saved(from, taken);
        } else if id == ObjectUpdateCompressed::ID {
            let m: ObjectUpdateCompressed = pkt.decode()?;
            self.set_time_dilation(from, m.region_data.time_dilation);
            if transition::running() && self.main == Some(from) {
                transition::step_once("first objects", || {
                    "first object update of the region (ObjectUpdateCompressed)".to_string()
                });
            }
            let mut unread = Vec::new();
            let mut taken = Taken::default();
            let me = self.agent_id();
            let mut cache = self.object_cache.get_mut(from);
            let objects: Vec<_> = m
                .object_data
                .iter()
                .filter_map(|b| {
                    let Some(u) = objects::parse_compressed(&b.data, b.update_flags) else {
                        unread.push(b);
                        return None;
                    };
                    if let Some(c) = cache.as_mut()
                        && c.sent(&u, me, &mut taken)
                    {
                        c.put(u.local_id, u.crc, b.update_flags, &b.data);
                    }
                    Some(u)
                })
                .collect();
            self.attach_queue
                .observe(objects.iter().map(|o| o.name_values.as_str()), Instant::now());
            self.sh.stats.note_objects_full(self.handle_of(from), objects.len() as u64);
            crate::probe::objects(crate::probe::ObjectKind::Compressed, objects.len());
            for b in unread {
                self.note_rejected_compressed(from, &b.data, b.update_flags);
            }
            self.trace_read(from, crate::worn_trace::Form::Compressed, &objects);
            self.hide_saved(from, &mut taken);
            self.answer_check(from, &objects);
            if !objects.is_empty() {
                emit(
                    self.sh,
                    NetEvent::ObjectUpdates {
                        handle: self.handle_of(from),
                        objects,
                    },
                );
            }
            self.show_saved(from, taken);
        } else if id == ImprovedTerseObjectUpdate::ID {
            let m: ImprovedTerseObjectUpdate = pkt.decode()?;
            self.set_time_dilation(from, m.region_data.time_dilation);
            let updates: Vec<_> = m.object_data.iter().filter_map(objects::parse_terse).collect();
            crate::probe::objects(crate::probe::ObjectKind::Terse, updates.len());
            if crate::worn_trace::enabled() {
                let handle = self.handle_of(from);
                self.sh.stats.worn.lock().moved(handle, updates.iter().map(|t| t.local_id));
            }
            if !updates.is_empty() {
                emit(
                    self.sh,
                    NetEvent::TerseUpdates {
                        handle: self.handle_of(from),
                        updates,
                    },
                );
            }
        } else if id == ObjectUpdateCached::ID {
            let m: ObjectUpdateCached = pkt.decode()?;
            self.set_time_dilation(from, m.region_data.time_dilation);
            if transition::running() && self.main == Some(from) {
                transition::step_once("first objects", || {
                    "first object update of the region (ObjectUpdateCached)".to_string()
                });
            }
            crate::probe::objects(crate::probe::ObjectKind::Cached, m.object_data.len());
            // cache hits (same CRC) are applied locally, misses requested
            let me = self.agent_id();
            let named = m.object_data.iter().map(|o| (o.id, o.crc, o.update_flags));
            let taken = match self.object_cache.get_mut(from) {
                Some(cache) => cache.take(named, me, Instant::now()),
                None => Taken {
                    ask: named.map(|(id, ..)| id).collect(),
                    ..Taken::default()
                },
            };
            self.show_saved(from, taken);
        } else if id == GenericStreamingMessage::ID {
            let m: GenericStreamingMessage = pkt.decode()?;
            if m.method_data.method == objects::METHOD_GLTF_MATERIAL_OVERRIDE {
                let payload = &m.data_block.data;
                match objects::parse_gltf_override(payload) {
                    Some((local_id, sides)) => {
                        if let Some(c) = self.object_cache.get_mut(from) {
                            c.set_gltf_override(local_id, (!sides.is_empty()).then_some(payload.as_slice()));
                        }
                        emit(
                            self.sh,
                            NetEvent::GltfOverrides {
                                handle: self.handle_of(from),
                                local_id,
                                sides,
                            },
                        );
                    }
                    None => log::warn!("malformed GLTF material override ({} bytes)", payload.len()),
                }
            } else {
                log::debug!("GenericStreamingMessage: unknown method {:#06x}", m.method_data.method);
            }
        } else if id == PayPriceReply::ID {
            let m: PayPriceReply = pkt.decode()?;
            emit(
                self.sh,
                NetEvent::PayPrice {
                    object: m.object_data.object_id,
                    default: m.object_data.default_pay_price,
                    buttons: m.button_data.iter().take(4).map(|b| b.pay_button).collect(),
                },
            );
        } else if id == ObjectProperties::ID {
            let m: ObjectProperties = pkt.decode()?;
            emit(self.sh, NetEvent::ObjectProperties(build_cmds::parse_properties(&m)));
        } else if id == ObjectPropertiesFamily::ID {
            let m: ObjectPropertiesFamily = pkt.decode()?;
            emit(self.sh, NetEvent::ObjectProperties(vec![build_cmds::parse_family(&m)]));
        } else if id == KillObject::ID {
            let m: KillObject = pkt.decode()?;
            crate::probe::objects(crate::probe::ObjectKind::Killed, m.object_data.len());
            let local_ids: Vec<u32> = m.object_data.iter().map(|o| o.id).collect();
            // gone from the region: out of its cache too, overrides included
            // (LLViewerRegion::killCacheEntry, #4994)
            if let Some(c) = self.object_cache.get_mut(from) {
                c.kill(&local_ids);
            }
            if crate::worn_trace::enabled() {
                let handle = self.handle_of(from);
                let ids = m.object_data.iter().map(|o| o.id);
                self.sh.stats.worn.lock().killed(handle, ids, Instant::now());
            }
            emit(
                self.sh,
                NetEvent::ObjectsKilled {
                    handle: self.handle_of(from),
                    local_ids,
                },
            );
        } else if id == LayerData::ID {
            let m: LayerData = pkt.decode()?;
            if let Some(grid) = terrain::decode_wind_layer(m.layer_id.type_, &m.layer_data.data) {
                emit(
                    self.sh,
                    NetEvent::Wind {
                        handle: self.handle_of(from),
                        grid: Box::new(grid),
                    },
                );
            }
            let patches = terrain::decode_land_layer(m.layer_id.type_, &m.layer_data.data);
            if !patches.is_empty() {
                emit(
                    self.sh,
                    NetEvent::Terrain {
                        handle: self.handle_of(from),
                        patches,
                    },
                );
            }
        } else if id == ScriptDialog::ID {
            let m: ScriptDialog = pkt.decode()?;
            let d = &m.data;
            log::info!(
                "script dialog received: channel={}, buttons={}, sender_is_main={}",
                d.chat_channel,
                m.buttons.len(),
                self.main == Some(from),
            );
            let owner = format!("{} {}", field_str(&d.first_name), field_str(&d.last_name));
            // process_script_dialog: the OwnerData block is missing from
            // older simulators (getNumberOfBlocks("OwnerData")): nil then
            let owner_id = m.owner_data.first().map_or(Uuid::nil(), |o| o.owner_id);
            emit(
                self.sh,
                NetEvent::ScriptDialog {
                    sender: from,
                    object_id: d.object_id,
                    object_name: field_str(&d.object_name),
                    owner_name: owner.trim().to_owned(),
                    owner_id,
                    message: field_str(&d.message),
                    channel: d.chat_channel,
                    buttons: m.buttons.iter().map(|b| field_str(&b.button_label)).collect(),
                },
            );
        } else if id == SaveAssetIntoInventory::ID {
            let message: SaveAssetIntoInventory = pkt.decode()?;
            if message.agent_data.agent_id == self.agent_id() {
                emit(self.sh, NetEvent::AttachmentAssetSaved(message.inventory_data.item_id));
            }
        } else if id == ScriptQuestion::ID {
            let m: ScriptQuestion = pkt.decode()?;
            let d = &m.data;
            // the Experience block is missing from older simulators: read
            // as zeros, a nil experience (process_script_question, msg->has)
            emit(
                self.sh,
                NetEvent::ScriptQuestion {
                    task_id: d.task_id,
                    item_id: d.item_id,
                    object_name: field_str(&d.object_name),
                    owner_name: field_str(&d.object_owner),
                    questions: d.questions,
                    experience: m.experience.experience_id,
                    region: self.handle_of(from),
                },
            );
        } else if id == LoadURL::ID {
            let m: LoadURL = pkt.decode()?;
            let d = &m.data;
            emit(
                self.sh,
                NetEvent::LoadUrl {
                    object_name: field_str(&d.object_name),
                    object_id: d.object_id,
                    owner_id: d.owner_id,
                    owner_is_group: d.owner_is_group,
                    message: field_str(&d.message),
                    url: field_str(&d.url),
                },
            );
        } else if id == ScriptTeleportRequest::ID {
            let m: ScriptTeleportRequest = pkt.decode()?;
            emit(self.sh, script_teleport_request(&m));
        } else if id == MeanCollisionAlert::ID {
            // the Victim of each block is us (the viewer reads gAgentID)
            let m: MeanCollisionAlert = pkt.decode()?;
            let list = m
                .mean_collision
                .iter()
                .map(|b| MeanCollision {
                    perp: b.perp,
                    time: b.time,
                    magnitude: b.mag,
                    kind: b.type_,
                })
                .collect();
            emit(self.sh, NetEvent::MeanCollisions(list));
        } else if id == AvatarSitResponse::ID {
            // the simulator sits us itself unless it asks for the autopilot walk
            // (process_avatar_sit_response); we skip the walk and sit at once
            let m: AvatarSitResponse = pkt.decode()?;
            let st = &m.sit_transform;
            emit(
                self.sh,
                NetEvent::SitResponse {
                    object: m.sit_object.id,
                    camera_eye: st.camera_eye_offset,
                    camera_at: st.camera_at_offset,
                    force_mouselook: st.force_mouselook,
                    auto_pilot: st.auto_pilot,
                    sit_rotation: st.sit_rotation,
                },
            );
            if m.sit_transform.auto_pilot {
                let mut s = AgentSit::default();
                s.agent_data.agent_id = self.agent_id();
                s.agent_data.session_id = self.session_id();
                self.send(from, &s, true);
            }
        } else if id == SetFollowCamProperties::ID || id == ClearFollowCamProperties::ID {
            if let Some(event) = follow_cam_event(pkt, self.handle_of(from))? {
                emit(self.sh, event);
            }
        } else if id == CameraConstraint::ID {
            // the plane the simulator keeps our camera in front of (process_camera_constraint)
            if self.main == Some(from) {
                let m: CameraConstraint = pkt.decode()?;
                emit(self.sh, NetEvent::CameraConstraint(m.camera_collide_plane.plane));
            }
        } else if id == AvatarPicksReply::ID {
            let m: AvatarPicksReply = pkt.decode()?;
            let picks = m.data.iter().map(|p| (p.pick_id, field_str(&p.pick_name))).collect();
            emit(
                self.sh,
                NetEvent::AvatarPicks {
                    target: m.agent_data.target_id,
                    picks,
                },
            );
        } else if id == AvatarNotesReply::ID {
            let m: AvatarNotesReply = pkt.decode()?;
            emit(
                self.sh,
                NetEvent::AvatarNotes {
                    target: m.data.target_id,
                    notes: field_str(&m.data.notes),
                },
            );
        } else if id == AvatarGroupsReply::ID {
            let m: AvatarGroupsReply = pkt.decode()?;
            let groups = m
                .group_data
                .iter()
                .map(|g| crate::profile::ProfileGroup {
                    id: g.group_id,
                    name: field_str(&g.group_name),
                    insignia: g.group_insignia_id,
                })
                .collect();
            emit(
                self.sh,
                NetEvent::AvatarGroups {
                    avatar: m.agent_data.avatar_id,
                    groups,
                },
            );
        } else if id == PickInfoReply::ID {
            let m: PickInfoReply = pkt.decode()?;
            let d = &m.data;
            let pick = crate::PickInfo {
                id: d.pick_id,
                creator: d.creator_id,
                parcel: d.parcel_id,
                name: field_str(&d.name),
                desc: field_str(&d.desc),
                snapshot: d.snapshot_id,
                sim_name: field_str(&d.sim_name),
                pos_global: d.pos_global,
                sort_order: d.sort_order,
                enabled: d.enabled,
            };
            emit(self.sh, NetEvent::PickInfo(Box::new(pick)));
        } else if id == AvatarClassifiedReply::ID {
            let m: AvatarClassifiedReply = pkt.decode()?;
            emit(
                self.sh,
                NetEvent::AvatarClassifieds {
                    target: m.agent_data.target_id,
                    list: m.data.iter().map(|d| (d.classified_id, field_str(&d.name))).collect(),
                },
            );
        } else if id == ClassifiedInfoReply::ID {
            let m: ClassifiedInfoReply = pkt.decode()?;
            let d = &m.data;
            let c = crate::ClassifiedInfo {
                id: d.classified_id,
                creator: d.creator_id,
                creation_date: d.creation_date,
                expiration_date: d.expiration_date,
                category: d.category,
                name: field_str(&d.name),
                desc: field_str(&d.desc),
                parcel: d.parcel_id,
                snapshot: d.snapshot_id,
                sim_name: field_str(&d.sim_name),
                pos_global: d.pos_global,
                parcel_name: field_str(&d.parcel_name),
                flags: d.classified_flags,
                price: d.price_for_listing,
            };
            emit(self.sh, NetEvent::ClassifiedInfo(Box::new(c)));
        } else if id == RegionIDAndHandleReply::ID {
            let m: RegionIDAndHandleReply = pkt.decode()?;
            let b = &m.reply_block;
            emit(
                self.sh,
                NetEvent::RegionIdHandle {
                    region_id: b.region_id,
                    handle: b.region_handle,
                },
            );
        } else if id == ParcelInfoReply::ID {
            let m: ParcelInfoReply = pkt.decode()?;
            let d = &m.data;
            // LLRemoteParcelInfoProcessor::processParcelInfoReply
            let p = crate::ParcelSummary {
                id: d.parcel_id,
                owner: d.owner_id,
                name: field_str(&d.name),
                desc: field_str(&d.desc),
                actual_area: d.actual_area,
                billable_area: d.billable_area,
                flags: d.flags,
                sim_name: field_str(&d.sim_name),
                global: glam::DVec3::new(d.global_x as f64, d.global_y as f64, d.global_z as f64),
                snapshot: d.snapshot_id,
                dwell: d.dwell,
                sale_price: d.sale_price,
                auction_id: d.auction_id,
            };
            emit(self.sh, NetEvent::ParcelInfo(Box::new(p)));
        } else if id == ChangeUserRights::ID {
            let m: ChangeUserRights = pkt.decode()?;
            emit(
                self.sh,
                NetEvent::UserRights {
                    agent: m.agent_data.agent_id,
                    rights: m.rights.iter().map(|r| (r.agent_related, r.related_rights)).collect(),
                },
            );
        } else if id == AgentCachedTextureResponse::ID {
            if self.main != Some(from) {
                return Ok(());
            }
            let m: AgentCachedTextureResponse = pkt.decode()?;
            emit(
                self.sh,
                NetEvent::CachedBakes {
                    serial: m.agent_data.serial_num,
                    faces: m.wearable_data.iter().map(|w| (w.texture_index, w.texture_id)).collect(),
                },
            );
        } else if id == RebakeAvatarTextures::ID {
            let Some(sim) = self.sims.get(&from).filter(|_| self.main == Some(from)) else {
                return Ok(());
            };
            let m: RebakeAvatarTextures = pkt.decode()?;
            let source = sim.bake_destination;
            emit(
                self.sh,
                NetEvent::RebakeRequested {
                    source,
                    texture: m.texture_data.texture_id,
                },
            );
        } else if id == AvatarPropertiesReply::ID {
            let m: AvatarPropertiesReply = pkt.decode()?;
            let pd = &m.properties_data;
            // processAvatarPropertiesReply: no groups, picks nor notes here
            let (caption_index, caption_text) = crate::profile::parse_charter_member(&pd.charter_member);
            if m.agent_data.avatar_id == self.agent_id() {
                self.own_profile = Some(crate::profile::OwnProfile {
                    sl_image: pd.image_id,
                    fl_image: pd.fl_image_id,
                    sl_about: field_str(&pd.about_text),
                    fl_about: field_str(&pd.fl_about_text),
                    allow_publish: pd.flags & crate::profile::flags::ALLOW_PUBLISH != 0,
                    profile_url: field_str(&pd.profile_url),
                });
            }
            let p = crate::AvatarProfile {
                id: m.agent_data.avatar_id,
                sl_image: pd.image_id,
                fl_image: pd.fl_image_id,
                partner: pd.partner_id,
                sl_about: field_str(&pd.about_text),
                fl_about: field_str(&pd.fl_about_text),
                born: crate::profile::parse_pdt_date(&field_str(&pd.born_on)),
                online: Some(pd.flags & crate::profile::flags::ONLINE != 0),
                flags: pd.flags,
                caption_index,
                caption_text,
                legacy: true,
                ..Default::default()
            };
            emit(self.sh, NetEvent::AvatarProfile(Box::new(p)));
        } else if id == msgs::RegionInfo::ID {
            // estate changes: water height, and the region environment may
            // have changed (LLRegionInfoModel update -> LLEnvironment::requestRegion)
            let m: msgs::RegionInfo = pkt.decode()?;
            if let Some(handle) = self.sims.get(&from).map(|s| s.handle) {
                let height = m.region_info.water_height;
                // the circuit's region info stays current, for when it is
                // published again (`publish_handshake`); not published while
                // it holds the agent's region's handle, which it would replace
                let shadows = self.shadows_main(from, handle);
                if height.is_finite() {
                    if let Some(info) = self.sims.get_mut(&from).and_then(|sim| sim.handshake.as_mut()) {
                        Arc::make_mut(info).water_height = height;
                    }
                    if !shadows {
                        self.owe_region_info(from, handle);
                        emit(self.sh, NetEvent::WaterHeight { handle, height });
                    }
                }
                if self.main == Some(from) {
                    self.request_environment(None);
                }
                if !shadows {
                    let info = crate::estate::region_details(&m);
                    emit(
                        self.sh,
                        NetEvent::Estate(crate::estate::EstateEvent::RegionInfo {
                            handle,
                            info: Arc::new(info),
                        }),
                    );
                }
            }
        } else if id == SimStats::ID {
            // process_sim_stats: the region flags ride along (an estate manager
            // turning off fly, voice, push... shows without a new handshake)
            let m: SimStats = pkt.decode()?;
            // LL_SIM_STAT_FPS paces GameControlData, from whichever region
            // sends it (process_sim_stats)
            if let Some(fps) = m.stat.iter().find(|s| s.stat_id == SIM_STAT_FPS) {
                emit(self.sh, NetEvent::SimFrameRate(fps.stat_value));
            }
            if let Some(handle) = self.sims.get(&from).map(|s| s.handle) {
                // the flags we use are all in the low 32 bits
                let flags = m
                    .region_info
                    .first()
                    .map_or(m.region.region_flags, |r| r.region_flags_extended as u32);
                let max_tasks = m.region.object_capacity;
                // kept in the circuit's region info, published only when it
                // does not hold the agent's region's handle (a neighbour's
                // no-fly flag would land the agent)
                if let Some(sim) = self.sims.get_mut(&from) {
                    sim.max_tasks = Some(max_tasks);
                    if let Some(info) = sim.handshake.as_mut() {
                        Arc::make_mut(info).region_flags = flags;
                    }
                }
                if !self.shadows_main(from, handle) {
                    self.owe_region_info(from, handle);
                    emit(self.sh, NetEvent::RegionFlags { handle, flags, max_tasks });
                }
                // the Region / Estate window reads the agent's region's
                if self.main == Some(from) {
                    let stats = crate::estate::SimStats {
                        values: m.stat.iter().map(|s| (s.stat_id, s.stat_value)).collect(),
                        object_capacity: max_tasks,
                    };
                    emit(
                        self.sh,
                        NetEvent::Estate(crate::estate::EstateEvent::Stats {
                            handle,
                            stats: Arc::new(stats),
                        }),
                    );
                }
            }
        } else if id == HealthMessage::ID {
            let m: HealthMessage = pkt.decode()?;
            emit(self.sh, NetEvent::Health(m.health_data.health));
        } else if id == ViewerFrozenMessage::ID {
            // process_frozen_message (freeze.rs)
            let m: ViewerFrozenMessage = pkt.decode()?;
            emit(self.sh, NetEvent::Frozen(m.frozen_data.data));
        } else if id == RegionHandshake::ID {
            let m: RegionHandshake = pkt.decode()?;
            self.on_region_handshake(from, m);
            if self.main == Some(from) {
                transition::step(|| format!("RegionHandshake from region {}, reply sent", transition::grid(self.handle_of(from))));
            }
        } else if id == AgentMovementComplete::ID {
            // A late arrival from the region left would switch the viewer
            // back while its bakes still belong to the current circuit.
            if self.main != Some(from) {
                return Ok(());
            }
            let m: AgentMovementComplete = pkt.decode()?;
            transition::step(|| format!("AgentMovementComplete from region {}", transition::grid(m.data.region_handle)));
            // (a crossing settles in a few seconds; a teleport ends when the
            // viewer hides its screen, this is the longest it waits)
            transition::arrived(match transition::current() {
                Some(transition::Kind::Crossing) => Duration::from_secs(5),
                _ => Duration::from_secs(20),
            });
            self.agent_moved = true;
            let first_arrival = self.regions_visited.is_empty();
            self.regions_visited.insert(m.data.region_handle);
            self.cam_requested_at = None;
            self.far.movement_complete(self.login_arrival, Instant::now());
            self.login_arrival = false;
            // gLastVersionChannel: the server version the Region / Estate
            // window shows
            emit(
                self.sh,
                NetEvent::Estate(crate::estate::EstateEvent::SimVersion {
                    handle: m.data.region_handle,
                    version: aurora_msg::field_str(&m.sim_data.channel_version),
                }),
            );
            if let Some(sim) = self.sims.get_mut(&from) {
                if sim.handle != m.data.region_handle {
                    sim.handle = m.data.region_handle;
                    sim.bake_destination = crate::local_bakes::Destination::new(sim.handle);
                    emit(self.sh, sim.bake_event());
                }
                sim.arrived_at.get_or_insert_with(Instant::now);
            }
            emit(
                self.sh,
                NetEvent::AgentMovementComplete {
                    handle: m.data.region_handle,
                    position: m.data.position,
                    look_at: m.data.look_at,
                },
            );
            if first_arrival {
                self.send_login_requests(from);
            }
            self.post_agent_language_once();
            self.maybe_send_agent_update(Instant::now());
        } else if id == ChatFromSimulator::ID {
            let m: ChatFromSimulator = pkt.decode()?;
            let c = &m.chat_data;
            // typing start/stop are no lines: the typing state of the
            // avatar (name tag, radar, nearby chat), as LLVOAvatar::mTyping
            // CHAT_AUDIBLE_FULLY == 1 (faint = 0, inaudible = -1 → 255)
            let chat_type = ChatType::from_u8(c.chat_type);
            let notice = matches!(chat_type, ChatType::StartTyping | ChatType::StopTyping);
            if notice && c.audible == 1 && c.source_type == 1 {
                emit(
                    self.sh,
                    NetEvent::NearbyTyping {
                        avatar: c.source_id,
                        typing: chat_type == ChatType::StartTyping,
                    },
                );
            }
            if !notice && c.audible == 1 {
                emit(
                    self.sh,
                    NetEvent::Chat(ChatMessage {
                        from_name: field_str(&c.from_name),
                        source_id: c.source_id,
                        owner_id: c.owner_id,
                        source_type: match c.source_type {
                            0 => ChatSourceType::System,
                            1 => ChatSourceType::Agent,
                            _ => ChatSourceType::Object,
                        },
                        chat_type: ChatType::from_u8(c.chat_type),
                        region: self.sims.get(&from).map(|sim| sim.handle),
                        position: c.position,
                        message: field_str(&c.message),
                    }),
                );
            }
        } else if id == ImprovedInstantMessage::ID {
            let m: ImprovedInstantMessage = pkt.decode()?;
            let b = &m.message_block;
            if self.offer_hosts.received(b.dialog, b.id, from) && self.main != Some(from) {
                log::info!(
                    "inventory offer (IM dialog {}) came in through the circuit of region {}, not the agent's: its answer goes back there",
                    b.dialog,
                    self.handle_of(from)
                );
            }
            // every dialog, IM_TYPING_START / STOP included: the world turns
            // those into "is typing", never into a line
            emit(
                self.sh,
                NetEvent::InstantMessage(InstantMessage {
                    from_agent_id: m.agent_data.agent_id,
                    from_name: field_str(&b.from_agent_name),
                    to_agent_id: b.to_agent_id,
                    dialog: b.dialog,
                    session_id: b.id,
                    message: field_str(&b.message),
                    offline: b.offline != 0,
                    from_group: b.from_group,
                    binary_bucket: b.binary_bucket.clone(),
                    timestamp: b.timestamp,
                }),
            );
        } else if id == msgs::AvatarAppearance::ID {
            let m: msgs::AvatarAppearance = pkt.decode()?;
            emit(
                self.sh,
                NetEvent::Appearance(crate::types::AvatarAppearance {
                    avatar_id: m.sender.id,
                    texture_entry: aurora_prim::parse_texture_entry(&m.object_data.texture_entry).map(Arc::new),
                    visual_params: m.visual_param.iter().map(|p| p.param_value).collect(),
                    cof_version: m.appearance_data.first().map(|a| a.cof_version).unwrap_or(0),
                    appearance_version: m.appearance_data.first().map(|a| a.appearance_version).unwrap_or(0),
                    hover_height: m.appearance_hover.first().map(|h| h.hover_height.z).unwrap_or(0.0),
                    attachments: objects::listed_attachments(m.attachment_block.iter().map(|a| (a.id, a.attachment_point))),
                }),
            );
        } else if id == SimulatorViewerTimeMessage::ID {
            let m: SimulatorViewerTimeMessage = pkt.decode()?;
            let t = &m.time_info;
            if self.main == Some(from) {
                emit(
                    self.sh,
                    NetEvent::Sun(SunInfo {
                        sun_direction: t.sun_direction,
                        sun_phase: t.sun_phase,
                        sec_per_day: t.sec_per_day,
                        usec_since_start: t.usec_since_start,
                    }),
                );
            }
        } else if id == CoarseLocationUpdate::ID {
            let m: CoarseLocationUpdate = pkt.decode()?;
            let size = self.sims.get(&from).map_or((256, 256), |sim| sim.size);
            let positions = m
                .location
                .iter()
                .zip(m.agent_data.iter())
                .map(|(l, a)| (a.agent_id, coarse_position(l.x, l.y, l.z, size)))
                .collect();
            emit(
                self.sh,
                NetEvent::CoarseLocations {
                    handle: self.handle_of(from),
                    positions,
                },
            );
        } else if id == AlertMessage::ID {
            let m: AlertMessage = pkt.decode()?;
            let msg = field_str(&m.alert_data.message);
            self.attach_queue.on_alert(&msg, Instant::now());
            // attempt_standard_notification: a named notification (AlertInfo)
            // is the viewer's to word; then process_alert_core's system
            // messages (OpenSim's restart notices, the cancellation)
            use crate::region_restart::{self, Restart};
            let named = m
                .alert_info
                .first()
                .and_then(|info| region_restart::from_alert_info(&field_str(&info.message), &info.extra_params));
            // the home location's answers (process_special_alert_messages,
            // the HomePositionSet notifications)
            let home = m
                .alert_info
                .first()
                .and_then(|info| crate::home::from_alert_info(&field_str(&info.message)))
                .or_else(|| crate::home::from_text(&msg));
            // who froze us and for how long (AvatarFrozen…, freeze.rs)
            let freeze = m
                .alert_info
                .first()
                .and_then(|info| crate::freeze::from_alert_info(&field_str(&info.message), &info.extra_params));
            if let Some(alert) = freeze {
                emit(self.sh, NetEvent::FreezeAlert(alert));
            } else if let Some(alert) = home {
                emit(self.sh, NetEvent::HomeAlert(alert));
            } else {
                match named.map(Restart::Notice).or_else(|| region_restart::from_text(&msg)) {
                    Some(Restart::Notice(notice)) => emit(self.sh, NetEvent::RegionRestart(notice)),
                    Some(Restart::Cancelled) => emit(self.sh, NetEvent::RegionRestartCancelled),
                    None if !msg.is_empty() => emit(self.sh, NetEvent::Alert { message: msg }),
                    None => {}
                }
            }
        } else if id == AgentAlertMessage::ID {
            let m: AgentAlertMessage = pkt.decode()?;
            let message = field_str(&m.alert_data.message);
            self.attach_queue.on_alert(&message, Instant::now());
            match crate::home::from_text(&message) {
                Some(alert) => emit(self.sh, NetEvent::HomeAlert(alert)),
                None => emit(self.sh, NetEvent::Alert { message }),
            }
        } else if id == UserInfoReply::ID {
            // process_user_info_reply: the UDP answer to UserInfoRequest
            let m: UserInfoReply = pkt.decode()?;
            emit(self.sh, NetEvent::UserInfo(Ok(crate::user_info::from_udp(&m))));
        } else if id == ScriptControlChange::ID {
            // LLAgent::processScriptControlChange: the counts are the viewer's
            let m: ScriptControlChange = pkt.decode()?;
            let blocks = m.data.iter().map(|d| (d.take_controls, d.controls, d.pass_to_agent)).collect();
            emit(self.sh, NetEvent::ScriptControlChange(blocks));
        } else if id == KickUser::ID {
            let m: KickUser = pkt.decode()?;
            self.finish(NetEvent::Disconnected {
                reason: field_str(&m.user_info.reason),
                lost: false,
            });
        } else if id == LogoutReply::ID {
            self.finish(NetEvent::LoggedOut);
        } else if id == DisableSimulator::ID {
            if self.main == Some(from) {
                self.finish(NetEvent::Disconnected {
                    reason: aurora_i18n::tr!("session-the-region-closed-the-connection").into(),
                    lost: true,
                });
            } else {
                transition::link(|| format!("DisableSimulator from region {}", transition::grid(self.handle_of(from))));
                self.remove_sim(from);
            }
        } else if id == ParcelOverlay::ID {
            // LLViewerParcelMgr::processParcelOverlay: 1024 cells of the
            // region's 4 m grid per message (property lines, for sale)
            let m: ParcelOverlay = pkt.decode()?;
            let size = self.sims.get(&from).map_or((256, 256), |sim| sim.size);
            emit(
                self.sh,
                NetEvent::ParcelOverlay {
                    handle: self.handle_of(from),
                    size,
                    sequence: m.parcel_data.sequence_id,
                    data: m.parcel_data.data,
                },
            );
        } else if id == MapBlockReply::ID {
            let m: MapBlockReply = pkt.decode()?;
            if let Some((want, request)) = self.pending_named_tp.clone() {
                // MapSearchModule::AddFinalBlock repeats the requested name
                // with access 255: that terminator is never a destination.
                let found = m.data.iter().find(|d| d.access != 255 && field_str(&d.name).to_lowercase() == want);
                match found {
                    Some(d) => {
                        self.pending_named_tp = None;
                        let handle = ((d.x as u64 * 256) << 32) | (d.y as u64 * 256);
                        emit(
                            self.sh,
                            NetEvent::TeleportRegionResolved {
                                request,
                                result: Ok(handle),
                            },
                        );
                    }
                    // a name search answers with prefix matches and an empty
                    // end-of-list marker; other replies come from map browsing,
                    // and a check of one empty cell (MAP_SIM_RETURN_NULL_SIMS)
                    // answers with an empty name too
                    None if m.agent_data.flags & 0x0001_0000 == 0
                        && m.data.iter().all(|d| {
                            let n = field_str(&d.name).to_lowercase();
                            n.is_empty() || n.starts_with(&want)
                        }) =>
                    {
                        self.pending_named_tp = None;
                        emit(
                            self.sh,
                            NetEvent::TeleportRegionResolved {
                                request,
                                result: Err(aurora_i18n::tr!("session-region-not-found", want = want.to_string())),
                            },
                        );
                    }
                    None => {}
                }
            }
            // LLWorldMapMessage::processMapBlockReply
            let blocks = m
                .data
                .iter()
                .enumerate()
                .map(|(i, d)| {
                    let (mut sx, mut sy) = m.size.get(i).map(|s| (s.size_x, s.size_y)).unwrap_or((256, 256));
                    if sx == 0 || sx % 16 != 0 || sy % 16 != 0 {
                        (sx, sy) = (256, 256);
                    }
                    MapBlock {
                        x: d.x,
                        y: d.y,
                        name: field_str(&d.name),
                        access: d.access,
                        region_flags: d.region_flags,
                        water_height: d.water_height,
                        agents: d.agents,
                        map_image_id: d.map_image_id,
                        size_x: sx,
                        size_y: sy,
                    }
                })
                .collect();
            emit(
                self.sh,
                NetEvent::MapBlocks {
                    blocks,
                    null_sims: m.agent_data.flags != 2,
                },
            );
        } else if id == MapItemReply::ID {
            let m: MapItemReply = pkt.decode()?;
            let items = m
                .data
                .iter()
                .map(|d| MapItem {
                    x: d.x,
                    y: d.y,
                    id: d.id,
                    extra: d.extra,
                    extra2: d.extra2,
                    name: field_str(&d.name),
                })
                .collect();
            emit(
                self.sh,
                NetEvent::MapItems {
                    item_type: m.request_data.item_type,
                    items,
                },
            );
        } else if id == FindAgent::ID {
            // LLAvatarTracker::processAgentFound: the answer reuses the request
            let m: FindAgent = pkt.decode()?;
            if let Some(l) = m.location_block.first() {
                emit(
                    self.sh,
                    NetEvent::AgentFound {
                        prey: m.agent_block.prey,
                        x: l.global_x,
                        y: l.global_y,
                    },
                );
            }
        } else if id == UUIDNameReply::ID {
            let m: UUIDNameReply = pkt.decode()?;
            let names = m
                .uuid_name_block
                .iter()
                .map(|b| (b.id, field_str(&b.first_name), field_str(&b.last_name)))
                .collect();
            emit(self.sh, NetEvent::Names(names));
        } else if id == OnlineNotification::ID {
            let m: OnlineNotification = pkt.decode()?;
            emit(
                self.sh,
                NetEvent::FriendsOnline {
                    ids: m.agent_block.iter().map(|b| b.agent_id).collect(),
                    online: true,
                },
            );
        } else if id == OfflineNotification::ID {
            let m: OfflineNotification = pkt.decode()?;
            emit(
                self.sh,
                NetEvent::FriendsOnline {
                    ids: m.agent_block.iter().map(|b| b.agent_id).collect(),
                    online: false,
                },
            );
        } else if id == GenericMessage::ID {
            let m: GenericMessage = pkt.decode()?;
            self.on_experience_generic(
                m.agent_data.agent_id,
                &m.method_data.method,
                m.method_data.invoice,
                &m.param_list
                    .iter()
                    .take(3)
                    .map(|parameter| parameter.parameter.as_slice())
                    .collect::<Vec<_>>(),
            );
            if let Some(parameter) = m.param_list.first() {
                self.on_inventory_generic(m.agent_data.agent_id, &m.method_data.method, &parameter.parameter);
                self.on_url_floater_generic(m.agent_data.agent_id, &m.method_data.method, &parameter.parameter);
            }
            self.on_social_generic(m.agent_data.agent_id, &m.method_data.method);
        } else if id == LargeGenericMessage::ID {
            let m: LargeGenericMessage = pkt.decode()?;
            self.on_experience_generic(
                m.agent_data.agent_id,
                &m.method_data.method,
                m.method_data.invoice,
                &m.param_list
                    .iter()
                    .take(3)
                    .map(|parameter| parameter.parameter.as_slice())
                    .collect::<Vec<_>>(),
            );
            if let Some(parameter) = m.param_list.first() {
                self.on_inventory_generic(m.agent_data.agent_id, &m.method_data.method, &parameter.parameter);
                self.on_url_floater_generic(m.agent_data.agent_id, &m.method_data.method, &parameter.parameter);
            }
            self.on_social_generic(m.agent_data.agent_id, &m.method_data.method);
        } else if id == UpdateCreateInventoryItem::ID {
            let m: UpdateCreateInventoryItem = pkt.decode()?;
            if m.agent_data.agent_id == self.agent_id() {
                let mut created = Vec::new();
                let items = m
                    .inventory_data
                    .iter()
                    .map(|it| {
                        let item = crate::inventory::operations::item_from_udp(it);
                        self.asset_created(it.callback_id, &item);
                        self.accept_inventory_copy(it.callback_id, &item);
                        if let Some((editor, notecard, open)) = self.notecard_copies.remove(&it.callback_id) {
                            emit(
                                self.sh,
                                NetEvent::NotecardInventoryCopied {
                                    editor,
                                    notecard,
                                    open,
                                    result: Ok(item.clone()),
                                },
                            );
                        }
                        if self.inventory_callbacks.remove(&it.callback_id).is_some_and(|(_, new)| new) {
                            created.push(item.clone());
                        }
                        item
                    })
                    .collect();
                emit(
                    self.sh,
                    NetEvent::InventoryUpdated {
                        bulk: false,
                        folders: Vec::new(),
                        items,
                    },
                );
                for item in created {
                    emit(self.sh, NetEvent::InventoryCreated(item));
                }
            }
        } else if let Some(events) = inventory_updates::descendents(pkt, self.agent_id())? {
            for event in events {
                emit(self.sh, event);
            }
        } else if let Some(events) = inventory_updates::removals_and_moves(pkt, self.agent_id())? {
            for event in events {
                emit(self.sh, event);
            }
        } else if id == BulkUpdateInventory::ID {
            let m: BulkUpdateInventory = pkt.decode()?;
            if m.agent_data.agent_id == self.agent_id() {
                let mut created = Vec::new();
                let items = m
                    .item_data
                    .iter()
                    .map(|it| {
                        let new = self.inventory_callbacks.remove(&it.callback_id).is_some_and(|(_, new)| new);

                        let item = crate::inventory::InvItem {
                            id: it.item_id,
                            parent: it.folder_id,
                            asset_id: it.asset_id,
                            name: field_str(&it.name),
                            desc: field_str(&it.description),
                            asset_type: i32::from(it.type_),
                            inv_type: i32::from(it.inv_type),
                            flags: it.flags,
                            creator: it.creator_id,
                            owner: it.owner_id,
                            base_mask: it.base_mask,
                            owner_mask: it.owner_mask,
                            group_id: it.group_id,
                            group_owned: it.group_owned,
                            group_mask: it.group_mask,
                            everyone_mask: it.everyone_mask,
                            next_owner_mask: it.next_owner_mask,
                            sale_type: it.sale_type,
                            sale_price: it.sale_price,
                            created_at: i64::from(it.creation_date),
                            ..Default::default()
                        };
                        self.accept_inventory_copy(it.callback_id, &item);
                        if new {
                            created.push(item.clone());
                        }
                        self.asset_created(it.callback_id, &item);
                        if let Some((editor, notecard, open)) = self.notecard_copies.remove(&it.callback_id) {
                            emit(
                                self.sh,
                                NetEvent::NotecardInventoryCopied {
                                    editor,
                                    notecard,
                                    open,
                                    result: Ok(item.clone()),
                                },
                            );
                        }
                        item
                    })
                    .collect();
                let folders: Vec<_> = m
                    .folder_data
                    .iter()
                    .filter(|f| !f.folder_id.is_nil())
                    .map(|f| crate::inventory::InvFolder {
                        id: f.folder_id,
                        parent: f.parent_id,
                        name: field_str(&f.name),
                        type_default: i32::from(f.type_),
                        version: -1,
                        ..Default::default()
                    })
                    .collect();
                let delivered = folders.iter().map(|folder: &crate::inventory::InvFolder| folder.id).collect();
                emit(
                    self.sh,
                    NetEvent::InventoryUpdated {
                        folders,
                        items,
                        bulk: true,
                    },
                );
                if !m.agent_data.transaction_id.is_nil() {
                    emit(
                        self.sh,
                        NetEvent::InventoryDelivery {
                            transaction: m.agent_data.transaction_id,
                            folders: delivered,
                        },
                    );
                }
                for item in created {
                    emit(self.sh, NetEvent::InventoryCreated(item));
                }
            }
        } else if id == AvatarAnimation::ID {
            let m: AvatarAnimation = pkt.decode()?;
            // Our old simulator can still send reliable animation packets
            // after a teleport. Only the current agent circuit owns our state.
            if m.sender.id == self.agent_id() && self.main != Some(from) {
                return Ok(());
            }
            emit(
                self.sh,
                NetEvent::AvatarAnimations {
                    avatar: m.sender.id,
                    anims: m.animation_list.iter().map(|a| (a.anim_id, a.anim_sequence_id)).collect(),
                    sources: m.animation_source_list.iter().map(|s| s.object_id).collect(),
                },
            );
        } else if id == ObjectAnimation::ID {
            let m: ObjectAnimation = pkt.decode()?;
            emit(
                self.sh,
                NetEvent::AvatarAnimations {
                    avatar: m.sender.id,
                    anims: m.animation_list.iter().map(|a| (a.anim_id, a.anim_sequence_id)).collect(),
                    sources: Vec::new(),
                },
            );
        } else if id == EconomyData::ID {
            let message: EconomyData = pkt.decode()?;
            if message.info.price_upload >= 0 {
                emit(self.sh, NetEvent::UploadCost(message.info.price_upload));
            }
        } else if id == MoneyBalanceReply::ID {
            let m: MoneyBalanceReply = pkt.decode()?;
            self.asset_imports.balance = Some(m.money_data.money_balance);
            if m.transaction_info.transaction_type != 0 {
                emit(
                    self.sh,
                    NetEvent::MoneyTransaction {
                        id: m.money_data.transaction_id,
                        success: m.money_data.transaction_success,
                        kind: m.transaction_info.transaction_type,
                        source: m.transaction_info.source_id,
                        source_group: m.transaction_info.is_source_group,
                        dest: m.transaction_info.dest_id,
                        dest_group: m.transaction_info.is_dest_group,
                        amount: m.transaction_info.amount,
                        item: field_str(&m.transaction_info.item_description),
                        description: field_str(&m.money_data.description),
                    },
                );
            }
            emit(self.sh, NetEvent::Balance(m.money_data.money_balance));
            emit(
                self.sh,
                NetEvent::LandHoldings {
                    credit: m.money_data.square_meters_credit,
                    committed: m.money_data.square_meters_committed,
                },
            );
        } else if id == TeleportStart::ID {
            let m: TeleportStart = pkt.decode()?;
            if transition::current() == Some(transition::Kind::Teleport) {
                transition::step(|| "TeleportStart".to_string());
            } else {
                transition::begin(
                    transition::Kind::Teleport,
                    || "TeleportStart (begun by the simulator)".to_string(),
                    &self.sh.stats,
                );
            }
            emit(
                self.sh,
                NetEvent::TeleportStarted {
                    flags: m.info.teleport_flags,
                },
            );
        } else if id == TeleportProgress::ID {
            let m: TeleportProgress = pkt.decode()?;
            transition::step(|| format!("TeleportProgress '{}'", field_str(&m.info.message)));
            emit(
                self.sh,
                NetEvent::TeleportProgress {
                    message: field_str(&m.info.message),
                    flags: m.info.teleport_flags,
                },
            );
        } else if id == TeleportFailed::ID {
            let m: TeleportFailed = pkt.decode()?;
            let alert = m
                .alert_info
                .first()
                .map(|info| (field_str(&info.message), info.extra_params.as_slice()));
            transition::end(
                Some(transition::Kind::Teleport),
                &format!(
                    "failed (TeleportFailed: {}{})",
                    field_str(&m.info.reason),
                    alert
                        .as_ref()
                        .filter(|(code, _)| !code.is_empty())
                        .map_or(String::new(), |(code, _)| format!(", {code}"))
                ),
                &self.sh.stats,
            );
            // handle_teleport_access_blocked: a refusal for the rating
            if let Some(blocked) = alert
                .as_ref()
                .and_then(|(code, extra)| crate::teleport_access::from_alert_info(code, extra))
            {
                emit(self.sh, NetEvent::TeleportAccessBlocked(blocked));
            }
            emit(self.sh, crate::teleport_failed::event(field_str(&m.info.reason), alert));
        } else if id == ParcelMediaCommandMessage::ID {
            let m: ParcelMediaCommandMessage = pkt.decode()?;
            let c = &m.command_block;
            emit(
                self.sh,
                NetEvent::ParcelMediaCommand {
                    flags: c.flags,
                    command: c.command,
                    time: c.time,
                },
            );
        } else if id == ParcelMediaUpdate::ID {
            let m: ParcelMediaUpdate = pkt.decode()?;
            let (d, x) = (&m.data_block, &m.data_block_extended);
            emit(
                self.sh,
                NetEvent::ParcelMediaUpdate {
                    url: field_str(&d.media_url),
                    media_id: d.media_id,
                    auto_scale: d.media_auto_scale != 0,
                    mime: field_str(&x.media_type),
                    desc: field_str(&x.media_desc),
                    width: x.media_width,
                    height: x.media_height,
                    looping: x.media_loop != 0,
                },
            );
        } else if id == ViewerEffect::ID {
            let m: ViewerEffect = pkt.decode()?;
            for e in &m.effect {
                if let Some((source, target, offset, kind)) = parse_lookat(e) {
                    emit(
                        self.sh,
                        NetEvent::LookAt {
                            effect: e.id,
                            source,
                            target,
                            offset,
                            kind,
                            duration: e.duration,
                        },
                    );
                } else if let Some((source, target, offset, kind)) = parse_pointat(e) {
                    emit(
                        self.sh,
                        NetEvent::PointAt {
                            effect: e.id,
                            source,
                            target,
                            offset,
                            kind,
                            duration: e.duration,
                        },
                    );
                } else if let Some((target, animations)) = parse_reset_skeleton(e) {
                    emit(
                        self.sh,
                        NetEvent::ResetSkeleton {
                            source: e.agent_id,
                            target,
                            animations,
                        },
                    );
                } else if let Some((source, target, position, color)) = parse_beam(e) {
                    emit(
                        self.sh,
                        NetEvent::Beam {
                            effect: e.id,
                            source,
                            target,
                            position,
                            color,
                            duration: e.duration,
                        },
                    );
                }
            }
        } else if id == SoundTrigger::ID {
            let m: SoundTrigger = pkt.decode()?;
            let d = &m.sound_data;
            emit(
                self.sh,
                NetEvent::SoundTrigger {
                    sound: d.sound_id,
                    owner: d.owner_id,
                    object: d.object_id,
                    parent: d.parent_id,
                    handle: d.handle,
                    position: d.position,
                    gain: d.gain,
                },
            );
        } else if id == AttachedSound::ID {
            let m: AttachedSound = pkt.decode()?;
            let d = &m.data_block;
            emit(
                self.sh,
                NetEvent::AttachedSound {
                    object: d.object_id,
                    sound: d.sound_id,
                    owner: d.owner_id,
                    gain: d.gain,
                    flags: d.flags,
                },
            );
        } else if id == AttachedSoundGainChange::ID {
            let m: AttachedSoundGainChange = pkt.decode()?;
            emit(
                self.sh,
                NetEvent::AttachedSoundGain {
                    object: m.data_block.object_id,
                    gain: m.data_block.gain,
                },
            );
        } else if id == PreloadSound::ID {
            let m: PreloadSound = pkt.decode()?;
            emit(
                self.sh,
                NetEvent::PreloadSounds(
                    m.data_block
                        .iter()
                        .map(|b| SoundPreload {
                            sound: b.sound_id,
                            object: b.object_id,
                            owner: b.owner_id,
                        })
                        .collect(),
                ),
            );
        } else if id == TeleportLocal::ID {
            // This emits AgentMovementComplete too.
            if self.main != Some(from) {
                return Ok(());
            }
            let m: TeleportLocal = pkt.decode()?;
            transition::step(|| "TeleportLocal (inside the region)".to_string());
            transition::arrived(Duration::from_secs(2));
            // process_teleport_local: flying from the teleport flags, then an
            // agent update at once (send_agent_update(true, true))
            const TELEPORT_FLAGS_IS_FLYING: u32 = 1 << 13;
            let flags = m.info.teleport_flags;
            log::info!(
                "TeleportLocal: position {:.1?}, flags {flags:#x}, agent updates {}",
                m.info.position,
                if self.agent_moved {
                    "on"
                } else {
                    "off (waiting AgentMovementComplete)"
                }
            );
            // the agent is in this region: keep (or start) sending its updates
            self.agent_moved = true;
            self.cam_requested_at = None;
            self.login_arrival = false;
            self.agent_update.force();
            emit(
                self.sh,
                NetEvent::TeleportLocal {
                    flying: flags & TELEPORT_FLAGS_IS_FLYING != 0,
                },
            );
            emit(
                self.sh,
                NetEvent::AgentMovementComplete {
                    handle: self.handle_of(from),
                    position: m.info.position,
                    look_at: m.info.look_at,
                },
            );
        }
        Ok(())
    }

    /// `addr` publishes region info for `handle` (its handshake, or a later
    /// water height, flags or capacity): World no longer has that of the
    /// other circuits on it, which owe theirs again.
    fn owe_region_info(&mut self, addr: SocketAddr, handle: RegionHandle) {
        for (other, sim) in self.sims.iter_mut() {
            if *other != addr && sim.handle == handle {
                sim.handshake_owed = true;
            }
        }
    }

    /// Publishes `addr`'s last RegionHandshake for the handle it holds now.
    /// World keys region info by handle: every other circuit on it owes its
    /// own again. The object capacity, which only SimStats carries, goes
    /// with it once known.
    fn publish_handshake(&mut self, addr: SocketAddr) {
        let Some(sim) = self.sims.get(&addr) else { return };
        let Some(stored) = sim.handshake.clone() else { return };
        let (handle, size, is_main, max_tasks) = (sim.handle, sim.size, self.main == Some(addr), sim.max_tasks);
        self.owe_region_info(addr, handle);
        if let Some(sim) = self.sims.get_mut(&addr) {
            sim.handshake_owed = false;
        }
        let info = if stored.handle == handle && (stored.size_x, stored.size_y) == size && stored.is_main == is_main {
            stored
        } else {
            let mut info = (*stored).clone();
            info.handle = handle;
            (info.size_x, info.size_y) = size;
            info.is_main = is_main;
            Arc::new(info)
        };
        let flags = info.region_flags;
        emit(self.sh, NetEvent::RegionHandshake(info));
        if let Some(max_tasks) = max_tasks {
            emit(self.sh, NetEvent::RegionFlags { handle, flags, max_tasks });
        }
    }

    fn on_region_handshake(&mut self, from: SocketAddr, m: RegionHandshake) {
        let r = &m.region_info;
        let is_main = self.main == Some(from);
        let (handle, size) = match self.sims.get_mut(&from) {
            Some(sim) => {
                sim.name = field_str(&r.sim_name);
                sim.region_id = m.region_info2.region_id;
                sim.handshake_seen = true;
                (sim.handle, sim.size)
            }
            None => return,
        };
        log::info!(
            "region handshake from {from}: {}{}",
            field_str(&r.sim_name),
            if is_main { " (main)" } else { "" }
        );
        let info = crate::types::RegionInfo {
            handle,
            name: field_str(&r.sim_name),
            region_id: m.region_info2.region_id,
            water_height: r.water_height,
            sim_access: r.sim_access,
            region_flags: r.region_flags,
            terrain_base: [r.terrain_base0, r.terrain_base1, r.terrain_base2, r.terrain_base3],
            terrain_detail: crate::types::terrain_detail_or_default([
                r.terrain_detail0,
                r.terrain_detail1,
                r.terrain_detail2,
                r.terrain_detail3,
            ]),
            terrain_start_height: [
                r.terrain_start_height00,
                r.terrain_start_height01,
                r.terrain_start_height10,
                r.terrain_start_height11,
            ],
            terrain_height_range: [
                r.terrain_height_range00,
                r.terrain_height_range01,
                r.terrain_height_range10,
                r.terrain_height_range11,
            ],
            size_x: size.0,
            size_y: size.1,
            is_main,
            owner: r.sim_owner,
            is_estate_manager: r.is_estate_manager,
            product_name: field_str(&m.region_info3.product_name),
            billable_factor: r.billable_factor,
        };
        // (not for a neighbour holding the agent's region's handle: World
        // keys region info by handle; owed until it becomes main)
        let shadows = self.shadows_main(from, handle);
        if let Some(sim) = self.sims.get_mut(&from) {
            sim.handshake = Some(Arc::new(info));
            sim.handshake_owed = shadows;
        }
        if !shadows {
            self.publish_handshake(from);
        }
        if is_main {
            emit(
                self.sh,
                NetEvent::LoginProgress {
                    message: aurora_i18n::tr!("session-joined-region", value0 = field_str(&r.sim_name).to_string()),
                    fraction: 0.6,
                },
            );
        }
        // The region's object cache is loaded before the simulator starts
        // sending (LLViewerRegion::loadObjectCache): the reply tells it
        // whether there is one.
        self.answer_region_handshake(from, m.region_info2.region_id, r.cache_id);
        self.request_terrain_transforms(handle);
    }
}

/// LLHUDObject::LL_HUD_EFFECT_LOOKAT.
const HUD_EFFECT_LOOKAT: u8 = 14;
/// LLHUDObject::LL_HUD_EFFECT_POINTAT; same binary layout as look-at.
const HUD_EFFECT_POINTAT: u8 = 15;
/// LLHUDEffectLookAt type data: source avatar (16), target object (16),
/// target offset or global position (3 x F64), look-at type (1).
const LOOKAT_PKT_SIZE: usize = 57;

fn lookat_effect(
    agent: uuid::Uuid,
    effect: uuid::Uuid,
    target: uuid::Uuid,
    offset: [f64; 3],
    kind: u8,
    duration: f32,
) -> msgs::viewer_effect::Effect {
    let mut d = Vec::with_capacity(LOOKAT_PKT_SIZE);
    d.extend_from_slice(agent.as_bytes());
    d.extend_from_slice(target.as_bytes());
    for v in offset {
        d.extend_from_slice(&v.to_le_bytes());
    }
    d.push(kind);
    msgs::viewer_effect::Effect {
        id: effect,
        agent_id: agent,
        type_: HUD_EFFECT_LOOKAT,
        duration,
        // LLHUDEffect::packData: RGBA (the look-at color is unused)
        color: vec![255, 255, 255, 255],
        type_data: d,
    }
}

/// Object-sourced messages from established circuits, as in
/// process_set/clear_follow_cam_properties. An old region can still clear
/// its source after the agent crosses into a neighbour.
fn follow_cam_event(pkt: &IncomingPacket, handle: RegionHandle) -> Result<Option<NetEvent>, aurora_msg::DecodeError> {
    if pkt.id == SetFollowCamProperties::ID {
        let m: SetFollowCamProperties = pkt.decode()?;
        Ok(Some(NetEvent::SetFollowCam {
            handle,
            object: m.object_data.object_id,
            properties: m.camera_property.into_iter().map(|p| (p.type_, p.value)).collect(),
        }))
    } else if pkt.id == ClearFollowCamProperties::ID {
        let m: ClearFollowCamProperties = pkt.decode()?;
        Ok(Some(NetEvent::ClearFollowCam {
            object: m.object_data.object_id,
        }))
    } else {
        Ok(None)
    }
}

/// A CoarseLocationUpdate position in metres. Its X and Y are bytes, so a
/// region past 256 m sends them scaled to fit (SceneGraph.cs, OpenSim), and
/// the viewer scales them back (LLViewerRegion::updateCoarseLocations, there
/// with the width on both axes). Z is in steps of 4 m.
fn coarse_position(x: u8, y: u8, z: u8, size: (u32, u32)) -> Vec3 {
    Vec3::new(
        f32::from(x) * size.0 as f32 / 256.0,
        f32::from(y) * size.1 as f32 / 256.0,
        f32::from(z) * 4.0,
    )
}

/// The mode of one region: the one asked of all, or everything.
fn interest_mode(all: InterestListMode, regions: &[RegionHandle], handle: RegionHandle) -> InterestListMode {
    if regions.contains(&handle) {
        InterestListMode::Capture360
    } else {
        all
    }
}

/// How long one InterestList post may take: the caps client only bounds
/// the connection, and a region that takes the request and never answers
/// must not hold the next mode (the closing `default`) for good.
const INTEREST_LIST_TIMEOUT: Duration = Duration::from_secs(30);

/// One region's InterestList posts, in the order asked and one at a time
/// (the Legacy Viewer's posts are independent coroutines; a slow reply
/// must not reorder the modes here). Modes queued while one is being
/// posted are folded into the last, which is the one the region must end on.
/// A post with no reply after `timeout` ([`INTEREST_LIST_TIMEOUT`]) is
/// given up.
async fn interest_list_worker<F, Fut>(mut rx: mpsc::UnboundedReceiver<(String, InterestListMode)>, timeout: Duration, post: F)
where
    F: Fn(String, InterestListMode) -> Fut,
    Fut: std::future::Future<Output = ()>,
{
    while let Some(mut latest) = rx.recv().await {
        while let Ok(next) = rx.try_recv() {
            latest = next;
        }
        let mode = latest.1;
        if tokio::time::timeout(timeout, post(latest.0, mode)).await.is_err() {
            log::warn!("InterestList mode {} had no reply in {timeout:?}: given up", mode.as_str());
        }
    }
}

#[cfg(test)]
mod coarse_tests {
    use super::*;

    #[test]
    fn coarse_positions_scale_back_with_each_axis_of_the_region() {
        assert_eq!(coarse_position(100, 200, 10, (256, 256)), Vec3::new(100.0, 200.0, 40.0));
        assert_eq!(coarse_position(100, 200, 10, (1024, 512)), Vec3::new(400.0, 400.0, 40.0));
    }
}

#[cfg(test)]
mod region_side_tests {
    use super::*;

    #[test]
    fn announced_region_sides_are_held_to_the_grid_limits() {
        assert_eq!(region_side(0), 256);
        assert_eq!(region_side(256), 256);
        assert_eq!(region_side(1024), 1024);
        assert_eq!(region_side(MAX_REGION_SIDE), MAX_REGION_SIDE);
        assert_eq!(region_side(u32::MAX), MAX_REGION_SIDE);
    }
}

#[cfg(test)]
mod follow_cam_tests {
    use super::*;

    fn packet(message: &impl Msg) -> IncomingPacket {
        let mut bytes = Vec::new();
        aurora_msg::build_packet(message, 1, true, false, &[], &mut bytes);
        parse_packet(&bytes).expect("packet")
    }

    #[test]
    fn simulator_camera_packets_decode_with_source_region_and_order() {
        let object = uuid::Uuid::from_u128(123);
        let mut message = SetFollowCamProperties::default();
        message.object_data.object_id = object;
        message.camera_property = vec![
            msgs::set_follow_cam_properties::CameraProperty { type_: 12, value: 1.0 },
            msgs::set_follow_cam_properties::CameraProperty { type_: 7, value: 6.0 },
            msgs::set_follow_cam_properties::CameraProperty { type_: 14, value: 128.0 },
        ];
        let set = packet(&message);
        assert!(matches!(
            follow_cam_event(&set, 20),
            Ok(Some(NetEvent::SetFollowCam { handle: 20, .. }))
        ));
        match follow_cam_event(&set, 10).expect("decode").expect("event") {
            NetEvent::SetFollowCam {
                handle,
                object: source,
                properties,
            } => {
                assert_eq!((handle, source), (10, object));
                assert_eq!(properties, vec![(12, 1.0), (7, 6.0), (14, 128.0)]);
            }
            event => panic!("unexpected {event:?}"),
        }
        let mut clear = ClearFollowCamProperties::default();
        clear.object_data.object_id = object;
        let clear = packet(&clear);
        assert!(matches!(follow_cam_event(&clear, 20), Ok(Some(NetEvent::ClearFollowCam { object: source })) if source == object));
    }

    #[test]
    fn truncated_camera_packets_fail_without_emitting_an_event() {
        for id in [SetFollowCamProperties::ID, ClearFollowCamProperties::ID] {
            let packet = IncomingPacket {
                flags: 0,
                sequence: 1,
                id,
                body: vec![0; 8],
                acks: vec![],
                expanded_len: 0,
            };
            assert!(follow_cam_event(&packet, 10).is_err());
        }
    }
}

/// llMapDestination, as process_script_teleport_request reads it
/// (indra/newview/llviewermessage.cpp, originally LGPL 2.1): without an
/// Options block the map opens and centres on the place.
fn script_teleport_request(m: &ScriptTeleportRequest) -> NetEvent {
    NetEvent::ScriptTeleportRequest {
        object_name: field_str(&m.data.object_name),
        region: field_str(&m.data.sim_name),
        position: m.data.sim_position,
        flags: m.options.first().map_or(beacon::SHOW_MAP | beacon::FOCUS_MAP, |o| o.flags),
    }
}

#[cfg(test)]
mod script_teleport_tests {
    use super::*;

    fn request(options: Vec<u32>) -> ScriptTeleportRequest {
        let mut m = ScriptTeleportRequest::default();
        m.data.object_name = str_field("Club door");
        m.data.sim_name = str_field("YIFF");
        m.data.sim_position = Vec3::new(168.4, 149.6, 3010.2);
        m.options = options
            .into_iter()
            .map(|flags| msgs::script_teleport_request::Options { flags })
            .collect();
        m
    }

    fn decoded(m: &ScriptTeleportRequest) -> ScriptTeleportRequest {
        let mut bytes = Vec::new();
        aurora_msg::build_packet(m, 1, true, false, &[], &mut bytes);
        parse_packet(&bytes).expect("packet").decode().expect("decode")
    }

    #[test]
    fn map_destination_reads_the_place_and_opens_the_map_by_default() {
        match script_teleport_request(&decoded(&request(vec![]))) {
            NetEvent::ScriptTeleportRequest {
                object_name,
                region,
                position,
                flags,
            } => {
                assert_eq!((object_name.as_str(), region.as_str()), ("Club door", "YIFF"));
                assert_eq!(position, Vec3::new(168.4, 149.6, 3010.2));
                assert_eq!(flags, beacon::SHOW_MAP | beacon::FOCUS_MAP);
            }
            event => panic!("unexpected {event:?}"),
        }
    }

    #[test]
    fn map_destination_keeps_the_options_the_script_sent() {
        for flags in [0, beacon::SHOW_MAP, beacon::FOCUS_MAP] {
            assert!(matches!(
                script_teleport_request(&decoded(&request(vec![flags]))),
                NetEvent::ScriptTeleportRequest { flags: f, .. } if f == flags
            ));
        }
    }
}

fn parse_lookat(e: &msgs::viewer_effect::Effect) -> Option<(uuid::Uuid, uuid::Uuid, [f64; 3], u8)> {
    parse_attention(e, HUD_EFFECT_LOOKAT)
}

fn pointat_effect(
    agent: uuid::Uuid,
    effect: uuid::Uuid,
    target: uuid::Uuid,
    offset: [f64; 3],
    kind: u8,
    duration: f32,
) -> msgs::viewer_effect::Effect {
    let mut e = lookat_effect(agent, effect, target, offset, kind, duration);
    e.type_ = HUD_EFFECT_POINTAT;
    e
}

fn parse_pointat(e: &msgs::viewer_effect::Effect) -> Option<(uuid::Uuid, uuid::Uuid, [f64; 3], u8)> {
    parse_attention(e, HUD_EFFECT_POINTAT)
}

fn parse_attention(e: &msgs::viewer_effect::Effect, effect_type: u8) -> Option<(uuid::Uuid, uuid::Uuid, [f64; 3], u8)> {
    if e.type_ != effect_type || e.type_data.len() != LOOKAT_PKT_SIZE {
        return None;
    }
    let d = &e.type_data;
    let source = uuid::Uuid::from_slice(&d[0..16]).ok()?;
    let target = uuid::Uuid::from_slice(&d[16..32]).ok()?;
    let mut offset = [0.0f64; 3];
    for (i, v) in offset.iter_mut().enumerate() {
        let b: [u8; 8] = d[32 + i * 8..40 + i * 8].try_into().ok()?;
        *v = f64::from_le_bytes(b);
        if !v.is_finite() {
            return None;
        }
    }
    Some((source, target, offset, d[56]))
}

/// LLHUDObject::LL_HUD_EFFECT_RESET_SKELETON.
const HUD_EFFECT_RESET_SKELETON: u8 = 19;
/// LLHUDEffectResetSkeleton type data: target object (16), then a byte of
/// which only bit 0 is read (reset the animations too).
const RESET_SKELETON_PKT_SIZE: usize = 17;

#[cfg(test)]
mod pointat_tests {
    use super::*;

    #[test]
    fn pointat_roundtrip_matches_the_legacy_packet_and_rejects_bad_data() {
        let source = uuid::Uuid::new_v4();
        let target = uuid::Uuid::new_v4();
        let effect = uuid::Uuid::new_v4();
        let mut packet = ViewerEffect::default();
        packet
            .effect
            .push(pointat_effect(source, effect, target, [0.125, -2.5, 300.0], 1, f32::MAX / 4.0));
        let mut data = aurora_msg::Writer::new();
        packet.encode_body(&mut data);
        let decoded = ViewerEffect::decode(&data.buf).expect("decode effect");
        let e = &decoded.effect[0];
        assert_eq!(e.type_, 15);
        assert_eq!(e.id, effect);
        assert_eq!(e.type_data.len(), 57);
        assert_eq!(&e.type_data[32..40], &0.125f64.to_le_bytes());
        assert_eq!(parse_pointat(e), Some((source, target, [0.125, -2.5, 300.0], 1)));
        assert!(parse_lookat(e).is_none());
        let mut invalid = e.clone();
        invalid.type_data[32..40].copy_from_slice(&f64::NAN.to_le_bytes());
        assert!(parse_pointat(&invalid).is_none());
        invalid.type_data.pop();
        assert!(parse_pointat(&invalid).is_none());
    }
}

/// LLHUDEffectResetSkeleton::packData, with LLHUDEffect's defaults: a 1 s
/// duration and an unused colour (LLColor4U(): opaque black).
fn reset_skeleton_effect(agent: uuid::Uuid, effect: uuid::Uuid, target: uuid::Uuid, animations: bool) -> msgs::viewer_effect::Effect {
    let mut d = Vec::with_capacity(RESET_SKELETON_PKT_SIZE);
    d.extend_from_slice(target.as_bytes());
    d.push(u8::from(animations));
    msgs::viewer_effect::Effect {
        id: effect,
        agent_id: agent,
        type_: HUD_EFFECT_RESET_SKELETON,
        duration: 1.0,
        color: vec![0, 0, 0, 255],
        type_data: d,
    }
}

/// LLHUDEffectResetSkeleton::unpackData: (target, reset the animations); a
/// nil target is the sender itself, a packet of another size is dropped.
fn parse_reset_skeleton(e: &msgs::viewer_effect::Effect) -> Option<(uuid::Uuid, bool)> {
    if e.type_ != HUD_EFFECT_RESET_SKELETON || e.type_data.len() != RESET_SKELETON_PKT_SIZE {
        return None;
    }
    let target = uuid::Uuid::from_slice(&e.type_data[0..16]).ok()?;
    let target = if target.is_nil() { e.agent_id } else { target };
    Some((target, e.type_data[16] & 1 != 0))
}

/// LLHUDObject::LL_HUD_EFFECT_BEAM: the selection and give beams.
const HUD_EFFECT_BEAM: u8 = 7;
/// LLHUDEffectSpiral type data: source object (16), target object (16),
/// target global position (3 x F64; zero when the target is an object).
const BEAM_PKT_SIZE: usize = 56;

/// What a beam effect carries: its source, target object (nil for none),
/// global position and RGBA colour.
type BeamData = (uuid::Uuid, uuid::Uuid, [f64; 3], [u8; 4]);

/// LLHUDEffectSpiral::packData, with LLHUDEffect::packData's header: our
/// avatar as the source, the target object or else the global position.
fn beam_effect(
    agent: uuid::Uuid,
    effect: uuid::Uuid,
    target: uuid::Uuid,
    position: [f64; 3],
    color: [u8; 4],
    duration: f32,
) -> msgs::viewer_effect::Effect {
    let mut d = Vec::with_capacity(BEAM_PKT_SIZE);
    d.extend_from_slice(agent.as_bytes());
    d.extend_from_slice(target.as_bytes());
    for v in position {
        d.extend_from_slice(&v.to_le_bytes());
    }
    msgs::viewer_effect::Effect {
        id: effect,
        agent_id: agent,
        type_: HUD_EFFECT_BEAM,
        duration,
        color: color.to_vec(),
        type_data: d,
    }
}

/// LLHUDEffectSpiral::unpackData: a packet of another size, or a position
/// that is not finite, is dropped ("Spiral effect with bad size").
fn parse_beam(e: &msgs::viewer_effect::Effect) -> Option<BeamData> {
    if e.type_ != HUD_EFFECT_BEAM || e.type_data.len() != BEAM_PKT_SIZE {
        return None;
    }
    let d = &e.type_data;
    let source = uuid::Uuid::from_slice(&d[0..16]).ok()?;
    let target = uuid::Uuid::from_slice(&d[16..32]).ok()?;
    let mut position = [0.0f64; 3];
    for (i, v) in position.iter_mut().enumerate() {
        let b: [u8; 8] = d[32 + i * 8..40 + i * 8].try_into().ok()?;
        *v = f64::from_le_bytes(b);
        if !v.is_finite() {
            return None;
        }
    }
    // LLHUDEffect::unpackData reads four bytes; a short field keeps the
    // effect's white default
    let mut color = [255u8; 4];
    for (c, b) in color.iter_mut().zip(&e.color) {
        *c = *b;
    }
    Some((source, target, position, color))
}

#[cfg(test)]
mod beam_tests {
    use super::*;

    #[test]
    fn a_beam_roundtrips_the_legacy_packet_and_bad_data_is_dropped() {
        let agent = uuid::Uuid::new_v4();
        let target = uuid::Uuid::new_v4();
        let effect = uuid::Uuid::new_v4();
        let mut packet = ViewerEffect::default();
        packet
            .effect
            .push(beam_effect(agent, effect, target, [256.5, -3.25, 4096.0], [10, 20, 30, 200], 0.7));
        let mut data = aurora_msg::Writer::new();
        packet.encode_body(&mut data);
        let decoded = ViewerEffect::decode(&data.buf).expect("decode effect");
        let e = &decoded.effect[0];
        assert_eq!(e.type_, 7);
        assert_eq!(e.type_data.len(), 56);
        assert_eq!((e.id, e.agent_id, e.duration), (effect, agent, 0.7));
        assert_eq!(parse_beam(e), Some((agent, target, [256.5, -3.25, 4096.0], [10, 20, 30, 200])));
        // the look-at's parser does not take it, nor this one a look-at
        assert!(parse_lookat(e).is_none());
        let look = lookat_effect(agent, effect, target, [0.0; 3], 1, 1.0);
        assert!(parse_beam(&look).is_none());
        let mut short = e.clone();
        short.type_data.pop();
        assert!(parse_beam(&short).is_none());
        let mut nan = e.clone();
        nan.type_data[40..48].copy_from_slice(&f64::NAN.to_le_bytes());
        assert!(parse_beam(&nan).is_none());
        let mut no_color = e.clone();
        no_color.color.clear();
        assert_eq!(parse_beam(&no_color).map(|b| b.3), Some([255; 4]));
    }
}

/// AgentFOV as LLViewerCamera::setView fills it: the generation counter
/// stays 0.
fn agent_fov(agent_id: Uuid, session_id: Uuid, circuit_code: u32, vertical_angle: f32) -> AgentFOV {
    let mut fov = AgentFOV::default();
    fov.agent_data.agent_id = agent_id;
    fov.agent_data.session_id = session_id;
    fov.agent_data.circuit_code = circuit_code;
    fov.fov_block.gen_counter = 0;
    fov.fov_block.vertical_angle = vertical_angle;
    fov
}

#[cfg(test)]
mod agent_fov_tests {
    use super::*;

    #[test]
    fn agent_fov_carries_the_real_angle() {
        let m = agent_fov(Uuid::from_u128(1), Uuid::from_u128(2), 77, 0.75);
        assert_eq!(m.agent_data.agent_id, Uuid::from_u128(1));
        assert_eq!(m.agent_data.session_id, Uuid::from_u128(2));
        assert_eq!(m.agent_data.circuit_code, 77);
        assert_eq!(m.fov_block.gen_counter, 0);
        assert_eq!(m.fov_block.vertical_angle, 0.75);
        // until the viewer gives its own: 60°, not the 1.0 rad sent before
        assert!((DEFAULT_FOV - 60f32.to_radians()).abs() < 1e-6);
    }
}

#[cfg(test)]
mod reset_skeleton_tests {
    use super::*;

    #[test]
    fn reset_skeleton_effect_round_trips_like_firestorm() {
        let (me, effect) = (uuid::Uuid::from_u128(7), uuid::Uuid::from_u128(9));
        let e = reset_skeleton_effect(me, effect, me, true);
        assert_eq!(e.type_, 19);
        assert_eq!(e.type_data.len(), 17);
        assert_eq!(&e.type_data[..16], me.as_bytes());
        assert_eq!(e.type_data[16], 1);
        assert_eq!(parse_reset_skeleton(&e), Some((me, true)));
        let e = reset_skeleton_effect(me, effect, me, false);
        assert_eq!(parse_reset_skeleton(&e), Some((me, false)));
    }

    #[test]
    fn a_nil_target_is_the_sender_and_only_bit_0_counts() {
        let sender = uuid::Uuid::from_u128(5);
        let mut e = reset_skeleton_effect(sender, uuid::Uuid::from_u128(1), uuid::Uuid::nil(), false);
        e.type_data[16] = 0b10;
        assert_eq!(parse_reset_skeleton(&e), Some((sender, false)));
        // wrong size or type: not a reset
        e.type_data.push(0);
        assert_eq!(parse_reset_skeleton(&e), None);
        let look = lookat_effect(sender, uuid::Uuid::from_u128(1), sender, [0.0; 3], 0, 1.0);
        assert_eq!(parse_reset_skeleton(&look), None);
    }
}

impl Session<'_> {
    /// The fetch service, on a grid that has it and no AIS (OpenSim). `None`
    /// on a grid with AIS, and until the region's capabilities have come.
    ///
    /// Never on Second Life, where every region has AIS for its own agent:
    /// one that lacks it answered its seed as to a neighbour (#5740), and
    /// that answer does carry the fetch service. The changes then wait
    /// for AIS (`schedule_inventory_api_retry`) instead of going over the
    /// circuit: the Second Life viewer's link_inventory_array
    /// (indra/newview/llviewerinventory.cpp, originally LGPL 2.1) has no
    /// message path, AISAPI::CreateInventory (indra/newview/llaisapi.cpp)
    /// gives up without the capability, and the grid answers a
    /// LinkInventoryItem with the alert "Cannot create requested inventory.".
    fn fetch_without_ais(&self) -> Option<String> {
        if self.second_life {
            return None;
        }
        self.main_cap("FetchInventoryDescendents2")
            .filter(|_| self.main_cap("InventoryAPIv3").is_none())
    }

    fn inventory_callback(&mut self, created: bool) -> u32 {
        loop {
            self.next_inventory_callback = self.next_inventory_callback.wrapping_add(1).max(1);
            if let std::collections::hash_map::Entry::Vacant(entry) = self.inventory_callbacks.entry(self.next_inventory_callback) {
                entry.insert((Instant::now(), created));
                return self.next_inventory_callback;
            }
        }
    }
}

#[cfg(test)]
mod socket_tests {
    use super::*;

    #[tokio::test]
    async fn the_socket_gets_the_buffers_asked_for() {
        let sock = UdpSocket::bind("127.0.0.1:0").await.expect("socket");
        let system = socket2::SockRef::from(&sock).recv_buffer_size().expect("size");
        let (receive, send) = size_socket_buffers(&sock);
        // A system may cap what it grants (Linux: net.core.rmem_max) or
        // round it up, but never gives less than before.
        assert!(receive >= system.min(RECEIVE_BUFFER_SIZE), "{receive} < {system}");
        #[cfg(windows)]
        assert_eq!((receive, send), (RECEIVE_BUFFER_SIZE, SEND_BUFFER_SIZE));
        #[cfg(not(windows))]
        assert!(send > 0);
    }
}

#[cfg(test)]
mod event_queue_tests {
    use super::*;

    fn parcel_event(sim: SocketAddr, sequence: i32, local_id: i32, flags: u32) -> EqEvent {
        EqEvent {
            sim,
            message: "ParcelProperties".into(),
            body: aurora_llsd::llsd_map! {
                "ParcelData" => Llsd::Array(vec![aurora_llsd::llsd_map! {
                    "RequestResult" => crate::land::PARCEL_RESULT_SUCCESS,
                    "SequenceID" => sequence,
                    "LocalID" => local_id,
                    "ParcelFlags" => Llsd::Binary(flags.to_be_bytes().to_vec()),
                    "Name" => "Updated parcel",
                    "Bitmap" => Llsd::Binary(vec![0x42; 512]),
                    "AABBMin" => Llsd::Array(vec![0.into(), 0.into(), 0.into()]),
                    "AABBMax" => Llsd::Array(vec![128.into(), 128.into(), 0.into()]),
                    "SeeAVs" => flags != 0,
                    "AnyAVSounds" => flags != 0,
                    "GroupAVSounds" => flags != 0,
                    "MusicURL" => "https://music.invalid/live",
                    "MediaURL" => "https://media.invalid/page"
                }]),
                "ParcelEnvironmentBlock" => Llsd::Array(vec![aurora_llsd::llsd_map! {
                    "ParcelEnvironmentVersion" => 3
                }]),
                "ParcelExtendedFlags" => Llsd::Array(vec![aurora_llsd::llsd_map! {
                    "Flags" => Llsd::Binary((if flags != 0 { crate::land::PEF_OBSCURE_MOAP } else { 0 }).to_be_bytes().to_vec())
                }])
            },
        }
    }

    fn parcel_block<'a>(event: &'a mut EqEvent, name: &str) -> &'a mut Llsd {
        let Llsd::Map(blocks) = &mut event.body else { panic!("event map") };
        let Some(Llsd::Array(rows)) = blocks.get_mut(name) else {
            panic!("parcel block")
        };
        rows.first_mut().expect("parcel row")
    }

    fn voice_event(sim: SocketAddr, local_id: i32, uri: Llsd) -> EqEvent {
        EqEvent {
            sim,
            message: "ParcelVoiceInfo".into(),
            body: aurora_llsd::llsd_map! {
                "parcel_local_id" => local_id,
                "voice_credentials" => aurora_llsd::llsd_map! { "channel_uri" => uri }
            },
        }
    }

    #[tokio::test]
    async fn parcel_voice_notifications_disable_reenable_and_switch_spatial_channels() {
        use crate::parcel_flags as pf;
        let sock = Arc::new(UdpSocket::bind("127.0.0.1:0").await.expect("viewer socket"));
        let main = "127.0.0.1:13001".parse().unwrap();
        let (events, received) = crossbeam_channel::unbounded();
        let sh = shared(crate::EventSender(events));
        let mut session = two_regions(&sh, sock, main, "127.0.0.1:13002".parse().unwrap());
        let region = Uuid::from_u128(1247);
        let mut handshake = RegionHandshake::default();
        handshake.region_info2.region_id = region;
        session.on_region_handshake(main, handshake);
        session.on_eq_event(parcel_event(
            main,
            7,
            42,
            pf::SOUND_LOCAL | pf::ALLOW_VOICE_CHAT | pf::USE_ESTATE_VOICE_CHAN,
        ));
        let original = session.agent_parcel.clone().unwrap();
        received.try_iter().for_each(drop);
        for (uri, expected) in [
            (Llsd::from(""), pf::SOUND_LOCAL),
            (
                Llsd::from(region.to_string()),
                pf::SOUND_LOCAL | pf::ALLOW_VOICE_CHAT | pf::USE_ESTATE_VOICE_CHAN,
            ),
            (Llsd::from(format!("{region}-42")), pf::SOUND_LOCAL | pf::ALLOW_VOICE_CHAT),
            (Llsd::from(""), pf::SOUND_LOCAL),
            (
                Llsd::Uuid(region),
                pf::SOUND_LOCAL | pf::ALLOW_VOICE_CHAT | pf::USE_ESTATE_VOICE_CHAN,
            ),
        ] {
            session.on_eq_event(voice_event(main, 42, uri.clone()));
            assert!(received.try_iter().any(|(_, e)| matches!(e, NetEvent::ParcelVoiceInfo {
                handle: 10, local_id: 42, allowed, use_estate: Some(estate)
            } if allowed == (expected & pf::ALLOW_VOICE_CHAT != 0) && estate == (expected & pf::USE_ESTATE_VOICE_CHAN != 0))));
            let updated = session.agent_parcel.clone().unwrap();
            assert_eq!(updated.flags, expected);
            assert_eq!(updated.bitmap, original.bitmap);
            assert_eq!(updated.music_url, original.music_url);
            session.on_eq_event(voice_event(main, 42, uri));
            assert!(received.is_empty(), "identical voice notification preserves live caches");
            assert!(Arc::ptr_eq(session.agent_parcel.as_ref().unwrap(), &updated));
        }
    }

    #[tokio::test]
    async fn a_null_ground_layer_of_the_handshake_keeps_its_default_texture() {
        use crate::types::DEFAULT_TERRAIN_DETAIL;
        let sock = Arc::new(UdpSocket::bind("127.0.0.1:0").await.expect("viewer socket"));
        let main = "127.0.0.1:13001".parse().unwrap();
        let (events, received) = crossbeam_channel::unbounded();
        let sh = shared(crate::EventSender(events));
        let mut session = two_regions(&sh, sock, main, "127.0.0.1:13002".parse().unwrap());
        let mut ground = |ids: [Uuid; 4]| {
            let mut handshake = RegionHandshake::default();
            let r = &mut handshake.region_info;
            (r.terrain_detail0, r.terrain_detail1, r.terrain_detail2, r.terrain_detail3) = (ids[0], ids[1], ids[2], ids[3]);
            received.try_iter().for_each(drop);
            session.on_region_handshake(main, handshake);
            received
                .try_iter()
                .find_map(|(_, e)| match e {
                    NetEvent::RegionHandshake(info) => Some(info.terrain_detail),
                    _ => None,
                })
                .expect("the handshake reaches the world")
        };
        // some mainland regions: four null ids, the default ground in the Second Life viewer
        assert_eq!(ground([Uuid::nil(); 4]), DEFAULT_TERRAIN_DETAIL);
        let own = Uuid::from_u128(0x7e44);
        assert_eq!(
            ground([Uuid::nil(), own, Uuid::nil(), own]),
            [DEFAULT_TERRAIN_DETAIL[0], own, DEFAULT_TERRAIN_DETAIL[2], own]
        );
        assert_eq!(ground([own; 4]), [own; 4], "a region's own ground is kept");
    }

    #[tokio::test]
    async fn parcel_voice_notifications_reject_other_parcels_regions_and_malformed_data() {
        let sock = Arc::new(UdpSocket::bind("127.0.0.1:0").await.expect("viewer socket"));
        let main = "127.0.0.1:13001".parse().unwrap();
        let other = "127.0.0.1:13002".parse().unwrap();
        let (events, received) = crossbeam_channel::unbounded();
        let sh = shared(crate::EventSender(events));
        let mut session = two_regions(&sh, sock, main, other);
        session.on_eq_event(parcel_event(main, 7, 0, crate::parcel_flags::ALLOW_VOICE_CHAT));
        let original = session.agent_parcel.clone().unwrap();
        received.try_iter().for_each(drop);
        let mut missing_id = voice_event(main, 0, "".into());
        if let Llsd::Map(body) = &mut missing_id.body {
            body.remove("parcel_local_id");
        }
        for event in [
            voice_event(other, 0, "".into()),
            voice_event(main, 42, "".into()),
            voice_event(main, 0, Llsd::Undef),
            missing_id,
        ] {
            session.on_eq_event(event);
            assert!(received.is_empty());
            assert!(Arc::ptr_eq(session.agent_parcel.as_ref().unwrap(), &original));
        }
    }

    #[tokio::test]
    async fn early_parcel_voice_notifications_wait_for_the_matching_agent_parcel() {
        for local_id in [42, 43] {
            let sock = Arc::new(UdpSocket::bind("127.0.0.1:0").await.expect("viewer socket"));
            let main = "127.0.0.1:13001".parse().unwrap();
            let (events, received) = crossbeam_channel::unbounded();
            let sh = shared(crate::EventSender(events));
            let mut session = two_regions(&sh, sock, main, "127.0.0.1:13002".parse().unwrap());
            session.on_eq_event(voice_event(main, 42, "".into()));
            assert!(received.is_empty());
            session.on_eq_event(parcel_event(main, 7, local_id, crate::parcel_flags::ALLOW_VOICE_CHAT));
            let current = session.agent_parcel.as_ref().unwrap();
            assert_eq!(current.flags & crate::parcel_flags::ALLOW_VOICE_CHAT != 0, local_id != 42);
            assert!(session.sims[&main].pending_voice.is_none());
            // A later confirmed properties update is authoritative again.
            session.on_eq_event(parcel_event(main, 8, local_id, crate::parcel_flags::ALLOW_VOICE_CHAT));
            assert_ne!(
                session.agent_parcel.as_ref().unwrap().flags & crate::parcel_flags::ALLOW_VOICE_CHAT,
                0
            );
        }
    }

    #[tokio::test]
    async fn parcel_selection_refreshes_live_permissions_without_replacing_agent_geometry() {
        use crate::{land, parcel_flags as pf};
        let sock = Arc::new(UdpSocket::bind("127.0.0.1:0").await.expect("viewer socket"));
        let main = "127.0.0.1:13001".parse().unwrap();
        let (events, received) = crossbeam_channel::unbounded();
        let sh = shared(crate::EventSender(events));
        let mut session = two_regions(&sh, sock, main, "127.0.0.1:13002".parse().unwrap());
        let mut initial = parcel_event(main, 7, 42, 0);
        parcel_block(&mut initial, "ParcelData").insert("MusicURL", "https://music.invalid/old");
        parcel_block(&mut initial, "ParcelData").insert("MediaURL", "https://media.invalid/old");
        session.on_eq_event(initial);
        let original = session.agent_parcel.clone().expect("agent parcel");
        received.try_iter().for_each(drop);

        let flags = pf::ALLOW_VOICE_CHAT
            | pf::USE_ESTATE_VOICE_CHAN
            | pf::SOUND_LOCAL
            | pf::ALLOW_FLY
            | pf::CREATE_OBJECTS
            | pf::ALLOW_OTHER_SCRIPTS
            | pf::RESTRICT_PUSHOBJECT;
        for sequence in [land::SELECTED_PARCEL_SEQ_ID, land::HOVERED_PARCEL_SEQ_ID, BUILD_PARCEL_SEQ + 1] {
            for flags in [flags, 0] {
                let mut event = parcel_event(main, sequence, 42, flags);
                // A selection rectangle/hover must not become the agent's parcel mask.
                parcel_block(&mut event, "ParcelData").insert("Bitmap", Llsd::Binary(Vec::new()));
                parcel_block(&mut event, "ParcelData").insert("AABBMax", Llsd::Array(vec![4.into(), 4.into(), 0.into()]));
                session.on_eq_event(event);
                let events: Vec<_> = received.try_iter().map(|(_, event)| event).collect();
                let NetEvent::AgentParcel(parcel) = &events[0] else {
                    panic!("live permissions before selection observers")
                };
                assert_eq!(parcel.flags, flags);
                assert_eq!(parcel.see_avatars, flags != 0);
                assert_eq!(parcel.any_av_sounds, flags != 0);
                assert_eq!(parcel.group_av_sounds, flags != 0);
                assert_eq!(parcel.media.obscure_moap, flags != 0);
                assert_eq!(parcel.music_url, "https://music.invalid/live");
                assert_eq!(parcel.media_url, "https://media.invalid/page");
                assert_eq!(parcel.bitmap, original.bitmap);
                assert_eq!(parcel.aabb_max, original.aabb_max);
                assert_eq!(parcel.sequence_id, original.sequence_id);
                assert_eq!(events.len(), 2);
                assert!(match &events[1] {
                    NetEvent::Land(land::LandEvent::Selected { .. }) => sequence == land::SELECTED_PARCEL_SEQ_ID,
                    NetEvent::HoverParcel { .. } => sequence == land::HOVERED_PARCEL_SEQ_ID,
                    NetEvent::SelectedParcel { .. } => sequence == BUILD_PARCEL_SEQ + 1,
                    _ => false,
                });
                let current = session.agent_parcel.clone().unwrap();
                session.on_eq_event(parcel_event(main, sequence, 42, flags));
                assert!(!received.try_iter().any(|(_, e)| matches!(e, NetEvent::AgentParcel(_))));
                assert!(
                    Arc::ptr_eq(session.agent_parcel.as_ref().unwrap(), &current),
                    "identical refresh preserves live caches"
                );
            }
        }
    }

    #[tokio::test]
    async fn parcel_replies_for_other_land_or_regions_cannot_change_live_permissions() {
        let sock = Arc::new(UdpSocket::bind("127.0.0.1:0").await.expect("viewer socket"));
        let main = "127.0.0.1:13001".parse().unwrap();
        let other = "127.0.0.1:13002".parse().unwrap();
        let (events, received) = crossbeam_channel::unbounded();
        let sh = shared(crate::EventSender(events));
        let mut session = two_regions(&sh, sock, main, other);
        session.on_eq_event(parcel_event(main, crate::land::SELECTED_PARCEL_SEQ_ID, 42, 0));
        assert!(session.agent_parcel.is_none(), "a selection alone cannot locate the agent");
        assert!(!received.try_iter().any(|(_, e)| matches!(e, NetEvent::AgentParcel(_))));
        session.on_eq_event(parcel_event(main, 7, 42, 0));
        let original = session.agent_parcel.clone().unwrap();
        received.try_iter().for_each(drop);
        for sequence in [
            crate::land::SELECTED_PARCEL_SEQ_ID,
            crate::land::HOVERED_PARCEL_SEQ_ID,
            BUILD_PARCEL_SEQ + 1,
        ] {
            for (sim, local_id) in [(main, 43), (other, 42)] {
                session.on_eq_event(parcel_event(sim, sequence, local_id, crate::parcel_flags::ALLOW_VOICE_CHAT));
                assert!(!received.try_iter().any(|(_, e)| matches!(e, NetEvent::AgentParcel(_))));
                assert!(Arc::ptr_eq(session.agent_parcel.as_ref().unwrap(), &original));
            }
        }
    }

    #[tokio::test]
    async fn parcel_notifications_reject_no_data_and_old_sequences_but_accept_zero() {
        let sock = Arc::new(UdpSocket::bind("127.0.0.1:0").await.expect("viewer socket"));
        let main = "127.0.0.1:13001".parse().unwrap();
        let (events, received) = crossbeam_channel::unbounded();
        let sh = shared(crate::EventSender(events));
        let mut session = two_regions(&sh, sock, main, "127.0.0.1:13002".parse().unwrap());
        session.on_eq_event(parcel_event(main, 7, 42, 0));
        let original = session.agent_parcel.clone().unwrap();
        received.try_iter().for_each(drop);
        for sequence in [
            0,
            8,
            crate::land::SELECTED_PARCEL_SEQ_ID,
            crate::land::HOVERED_PARCEL_SEQ_ID,
            BUILD_PARCEL_SEQ + 1,
        ] {
            let mut event = parcel_event(main, sequence, 42, crate::parcel_flags::ALLOW_VOICE_CHAT);
            parcel_block(&mut event, "ParcelData").insert("RequestResult", crate::land::PARCEL_RESULT_NO_DATA);
            session.on_eq_event(event);
            assert!(received.is_empty());
            assert!(Arc::ptr_eq(session.agent_parcel.as_ref().unwrap(), &original));
        }
        for sequence in [6, 7] {
            session.on_eq_event(parcel_event(main, sequence, 43, crate::parcel_flags::ALLOW_VOICE_CHAT));
            assert!(received.is_empty());
            assert!(Arc::ptr_eq(session.agent_parcel.as_ref().unwrap(), &original));
        }
        let handle = session.handle_of(main);
        for (sequence, local_id) in [(8, 43), (0, 42)] {
            session.on_eq_event(parcel_event(main, sequence, local_id, crate::parcel_flags::ALLOW_VOICE_CHAT));
            // the parcel first, then LLAgent::changeParcels
            let events: Vec<_> = received.try_iter().map(|(_, e)| e).collect();
            let parcel = events
                .iter()
                .position(|e| matches!(e, NetEvent::AgentParcel(p) if p.local_id == local_id));
            let changed = events
                .iter()
                .position(|e| matches!(e, NetEvent::AgentParcelChanged { handle: h, local_id: id } if (*h, *id) == (handle, local_id)));
            assert!(parcel.is_some() && parcel < changed, "{parcel:?} {changed:?}");
        }
        // the same parcel sent again is a change too (its settings may differ)
        session.on_eq_event(parcel_event(main, 9, 42, 0));
        assert!(
            received
                .try_iter()
                .any(|(_, e)| matches!(e, NetEvent::AgentParcelChanged { handle: h, local_id: 42 } if h == handle))
        );
    }

    /// The parcel check asks the agent's region only, and a refusal comes
    /// back with the region and the parcel it is about.
    #[tokio::test]
    async fn the_parcel_query_answers_the_refused_experiences_of_the_agents_region() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let server = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("server");
        let url = format!("http://{}/query", server.local_addr().unwrap());
        let sock = Arc::new(UdpSocket::bind("127.0.0.1:0").await.expect("viewer socket"));
        let main = "127.0.0.1:13001".parse().unwrap();
        let (events, received) = crossbeam_channel::unbounded();
        let sh = shared(crate::EventSender(events));
        let mut session = two_regions(&sh, sock, main, "127.0.0.1:13002".parse().unwrap());
        let handle = session.handle_of(main);
        let experience = Uuid::from_u128(0xE1);
        // no capability yet, then another region: nothing is asked
        session.query_experiences(handle, 42, vec![experience]);
        Arc::make_mut(&mut session.sims.get_mut(&main).unwrap().caps).insert("ExperienceQuery".into(), url);
        session.query_experiences(handle + 1, 42, vec![experience]);
        session.query_experiences(handle, 43, vec![experience]);
        let mut socket = server.accept().await.unwrap().0;
        let mut request = vec![0; 4096];
        let n = socket.read(&mut request).await.unwrap();
        let request = String::from_utf8_lossy(&request[..n]).into_owned();
        assert!(
            request.starts_with(&format!("GET /query?parcelid=43&experiences={experience} ")),
            "{request}"
        );
        let mut answers = std::collections::BTreeMap::new();
        answers.insert(experience.to_string(), Llsd::Boolean(false));
        let body = aurora_llsd::to_xml(&aurora_llsd::llsd_map! { "experiences" => Llsd::Map(answers) });
        let head = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/llsd+xml\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            body.len()
        );
        socket.write_all(head.as_bytes()).await.unwrap();
        socket.write_all(&body).await.unwrap();
        crate::test_http::finish(socket);
        let answer = tokio::time::timeout(std::time::Duration::from_secs(10), async {
            loop {
                if let Ok((_, event)) = received.try_recv() {
                    return event;
                }
                tokio::time::sleep(std::time::Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("an answer");
        assert!(matches!(
            answer,
            NetEvent::ExperiencesRefused { handle: h, parcel: 43, experiences } if h == handle && experiences == [experience]
        ));
    }

    #[tokio::test]
    async fn parcel_selection_reloads_the_live_environment_only_when_its_version_changes() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let sock = Arc::new(UdpSocket::bind("127.0.0.1:0").await.expect("viewer socket"));
        let main = "127.0.0.1:13001".parse().unwrap();
        let (events, _) = crossbeam_channel::unbounded();
        let sh = shared(crate::EventSender(events));
        let mut session = two_regions(&sh, sock, main, "127.0.0.1:13002".parse().unwrap());
        session.on_eq_event(parcel_event(main, 7, 42, 0));
        let server = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        session.sims.get_mut(&main).unwrap().caps = Arc::new(HashMap::from([(
            "ExtEnvironment".into(),
            format!("http://{}/environment", server.local_addr().unwrap()),
        )]));
        let mut event = parcel_event(main, crate::land::SELECTED_PARCEL_SEQ_ID, 42, 0);
        parcel_block(&mut event, "ParcelEnvironmentBlock").insert("ParcelEnvironmentVersion", 4);
        session.on_eq_event(event);
        let (mut stream, _) = tokio::time::timeout(Duration::from_secs(5), server.accept())
            .await
            .unwrap()
            .unwrap();
        let mut request = vec![0; 4096];
        let size = tokio::time::timeout(Duration::from_secs(5), stream.read(&mut request))
            .await
            .unwrap()
            .unwrap();
        assert!(String::from_utf8_lossy(&request[..size]).starts_with("GET /environment?parcelid=42 "));
        let body = aurora_llsd::to_xml(&Llsd::new_map());
        stream
            .write_all(format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len()).as_bytes())
            .await
            .unwrap();
        stream.write_all(&body).await.unwrap();
        crate::test_http::finish(stream);
        let mut event = parcel_event(main, crate::land::SELECTED_PARCEL_SEQ_ID, 42, 0);
        parcel_block(&mut event, "ParcelEnvironmentBlock").insert("ParcelEnvironmentVersion", 4);
        session.on_eq_event(event);
        assert!(tokio::time::timeout(Duration::from_millis(200), server.accept()).await.is_err());
        assert_eq!(session.agent_parcel.as_ref().unwrap().env_version, 4);
    }

    /// OpenSim answers 503 with `Retry-After` until the grid has placed the
    /// agent, a few seconds after the first request at login (issue #4857).
    #[tokio::test]
    async fn the_region_environment_is_asked_again_until_the_region_is_ready() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let sock = Arc::new(UdpSocket::bind("127.0.0.1:0").await.expect("viewer socket"));
        let main = "127.0.0.1:13001".parse().unwrap();
        let (events, received) = crossbeam_channel::unbounded();
        let sh = shared(crate::EventSender(events));
        let mut session = two_regions(&sh, sock, main, "127.0.0.1:13002".parse().unwrap());
        let handle = session.sims[&main].handle;
        let server = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        session.sims.get_mut(&main).unwrap().caps = Arc::new(HashMap::from([(
            "ExtEnvironment".into(),
            format!("http://{}/environment", server.local_addr().unwrap()),
        )]));
        session.request_environment(None);
        let mut environment = Llsd::new_map();
        environment.insert("parcel_id", -1);
        let mut answer = Llsd::new_map();
        answer.insert("environment", environment);
        let body = aurora_llsd::to_xml(&answer);
        // (2 s: the first wait is 1 s when the server names none)
        let mut asked = Vec::new();
        for (status, body) in [("503 Service Unavailable\r\nRetry-After: 2", &[][..]), ("200 OK", &body[..])] {
            assert!(received.try_iter().all(|(_, e)| !matches!(e, NetEvent::Environment { .. })));
            let (mut stream, _) = tokio::time::timeout(Duration::from_secs(5), server.accept())
                .await
                .expect("the region is asked again")
                .unwrap();
            asked.push(std::time::Instant::now());
            let mut request = vec![0; 4096];
            let size = stream.read(&mut request).await.unwrap();
            assert!(String::from_utf8_lossy(&request[..size]).starts_with("GET /environment "));
            stream
                .write_all(format!("HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len()).as_bytes())
                .await
                .unwrap();
            stream.write_all(body).await.unwrap();
            crate::test_http::finish(stream);
        }
        let event = tokio::task::spawn_blocking(move || {
            std::iter::from_fn(|| received.recv_timeout(Duration::from_secs(5)).ok())
                .map(|(_, event)| event)
                .find(|event| matches!(event, NetEvent::Environment { .. }))
        });
        assert!(matches!(
            event.await.unwrap(),
            Some(NetEvent::Environment { handle: h, parcel_id: -1, .. }) if h == handle
        ));
        assert!(asked[1] - asked[0] > Duration::from_millis(1500), "the server's wait is kept");
    }

    /// A parcel's environment is asked of its own region, whatever region the
    /// agent is in by then; one that is gone fails that parcel's request.
    #[tokio::test]
    async fn a_parcel_environment_goes_to_its_own_region() {
        use crate::land::{LandCommand, LandEvent};
        use tokio::io::AsyncReadExt;
        let sock = Arc::new(UdpSocket::bind("127.0.0.1:0").await.expect("viewer socket"));
        let (main, neighbour) = ("127.0.0.1:13001".parse().unwrap(), "127.0.0.1:13002".parse().unwrap());
        let (events, received) = crossbeam_channel::unbounded();
        let sh = shared(crate::EventSender(events));
        let mut session = two_regions(&sh, sock, main, neighbour);
        let server = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        for (sim, path) in [(main, "main"), (neighbour, "neighbour")] {
            session.sims.get_mut(&sim).unwrap().caps = Arc::new(HashMap::from([(
                "ExtEnvironment".into(),
                format!("http://{}/{path}", server.local_addr().unwrap()),
            )]));
        }
        let handle = session.sims[&neighbour].handle;
        for (command, method) in [
            (LandCommand::EnvironmentRequest { handle, local_id: 42 }, "GET"),
            (LandCommand::EnvironmentReset { handle, local_id: 42 }, "DELETE"),
        ] {
            session.on_command(NetCommand::Land(command));
            let (mut stream, _) = tokio::time::timeout(Duration::from_secs(5), server.accept())
                .await
                .unwrap()
                .unwrap();
            let mut request = vec![0; 4096];
            let size = stream.read(&mut request).await.unwrap();
            assert!(String::from_utf8_lossy(&request[..size]).starts_with(&format!("{method} /neighbour?parcelid=42 ")));
            crate::test_http::finish(stream);
        }
        session.sims.remove(&neighbour);
        while received.try_recv().is_ok() {}
        session.on_command(NetCommand::Land(LandCommand::EnvironmentRequest { handle, local_id: 43 }));
        assert!(received.try_iter().any(|event| matches!(
            event,
            (_, NetEvent::Land(LandEvent::Environment { handle: h, local_id: 43, request: None, result: Err(_) })) if h == handle
        )));
        // an update's answer names the update, a failure's too
        let id = Uuid::from_u128(9);
        session.on_command(NetCommand::Land(LandCommand::EnvironmentApplyDay {
            handle,
            local_id: 43,
            track: None,
            day: aurora_llsd::Llsd::new_map(),
            flags: 0,
            day_length: -1,
            day_offset: -1,
            request: Some(id),
        }));
        assert!(received.try_iter().any(|event| matches!(
            event,
            (_, NetEvent::Land(LandEvent::Environment { request: Some(r), result: Err(_), .. })) if r == id
        )));
    }

    #[tokio::test]
    async fn run_updates_only_send_on_changes_and_resync_after_region_arrival() {
        let sock = Arc::new(UdpSocket::bind("127.0.0.1:0").await.expect("viewer socket"));
        sock.writable().await.expect("writable UDP socket");
        let main = UdpSocket::bind("127.0.0.1:0").await.expect("main simulator");
        let neighbour = UdpSocket::bind("127.0.0.1:0").await.expect("neighbour simulator");
        let main_addr = main.local_addr().unwrap();
        let neighbour_addr = neighbour.local_addr().unwrap();
        let (events, _received) = crossbeam_channel::unbounded();
        let sh = shared(crate::EventSender(events));
        let mut session = two_regions(&sh, sock, main_addr, neighbour_addr);
        let packets = || sh.stats.packets_out.load(std::sync::atomic::Ordering::Relaxed);
        let initial = packets();
        session.on_command(NetCommand::SetAlwaysRun(false));
        session.on_command(NetCommand::SetAlwaysRun(false));
        session.on_command(NetCommand::SetAlwaysRun(true));
        session.on_command(NetCommand::SetAlwaysRun(true));
        assert_eq!(packets() - initial, 2);
        session.main = Some(neighbour_addr);
        session.on_command(NetCommand::SetAlwaysRun(true));
        assert_eq!(packets() - initial, 3);
        session.send_complete_agent_movement(neighbour_addr);
        let before = packets();
        session.on_command(NetCommand::SetAlwaysRun(true));
        assert_eq!(packets() - before, 1, "arrival resynchronizes unchanged run preference");
    }

    /// ChatFromSimulator.Position is region-local (message_template.msg).
    /// Keep the circuit's handle with the queued event: the agent can cross
    /// into another region before the viewer consumes the message.
    #[tokio::test]
    async fn nearby_chat_keeps_its_sending_circuit_and_region_local_position() {
        let sock = Arc::new(UdpSocket::bind("127.0.0.1:0").await.expect("viewer socket"));
        let main: SocketAddr = "127.0.0.1:13001".parse().unwrap();
        let neighbour: SocketAddr = "127.0.0.1:13002".parse().unwrap();
        let unknown: SocketAddr = "127.0.0.1:13003".parse().unwrap();
        let (events, received) = crossbeam_channel::unbounded();
        let sh = shared(crate::EventSender(events));
        let mut session = two_regions(&sh, sock, main, neighbour);
        session.sims.get_mut(&main).unwrap().handle = 0;
        let mut message = ChatFromSimulator::default();
        message.chat_data.source_id = Uuid::from_u128(2009);
        message.chat_data.owner_id = Uuid::from_u128(2010);
        message.chat_data.source_type = 2;
        message.chat_data.audible = 1;
        message.chat_data.position = Vec3::new(14.0, 40.0, 22.0);
        message.chat_data.message = str_field("hello");
        for chat_type in [ChatType::Whisper, ChatType::Normal, ChatType::Shout] {
            message.chat_data.chat_type = chat_type.to_u8();
            let mut bytes = Vec::new();
            aurora_msg::build_packet(&message, 1, true, false, &[], &mut bytes);
            let packet = parse_packet(&bytes).expect("chat packet");
            for source in [main, neighbour, unknown] {
                session.dispatch(source, &packet).expect("dispatch");
            }
        }
        session.main = Some(neighbour);
        let chats: Vec<_> = received
            .try_iter()
            .filter_map(|(_, event)| match event {
                NetEvent::Chat(chat) => Some(chat),
                _ => None,
            })
            .collect();
        assert_eq!(chats.len(), 9);
        for (group, chat_type) in chats
            .as_chunks::<3>()
            .0
            .iter()
            .zip([ChatType::Whisper, ChatType::Normal, ChatType::Shout])
        {
            for (chat, region) in group.iter().zip([Some(0), Some(20), None]) {
                assert_eq!(chat.region, region);
                assert_eq!(chat.chat_type, chat_type);
                assert_eq!(chat.position, message.chat_data.position);
                assert_eq!(chat.source_id, message.chat_data.source_id);
                assert_eq!(chat.owner_id, message.chat_data.owner_id);
            }
        }
    }

    #[tokio::test]
    async fn inventory_offer_keeps_its_wire_dialog_and_an_old_login_cannot_send_or_read() {
        use crate::InventoryOfferStatus::{Acknowledged, Transmitted};
        use crossbeam_channel::{TryRecvError, unbounded};

        let sock = Arc::new(UdpSocket::bind("127.0.0.1:0").await.unwrap());
        sock.writable().await.unwrap();
        let simulator = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let main = simulator.local_addr().unwrap();
        let neighbour = "127.0.0.1:13002".parse().unwrap();
        let (events, received) = unbounded();
        let sh = shared(crate::EventSender(events));
        let mut session = two_regions(&sh, sock, main, neighbour);
        let current = session.session_id();
        let previous = Uuid::from_u128(94);
        let id = Uuid::from_u128(10);
        let to = Uuid::from_u128(11);
        let mut bucket = vec![6];
        bucket.extend_from_slice(Uuid::from_u128(12).as_bytes());
        let offer = |login, receipt| NetCommand::OfferInventory {
            session: login,
            to,
            id,
            message: "Fixture".into(),
            bucket: bucket.clone(),
            receipt,
        };
        let (send, stale) = unbounded();
        session.on_command(offer(previous, send));
        assert_eq!(stale.try_recv(), Err(TryRecvError::Disconnected));
        let (send, stale) = unbounded();
        session.on_command(NetCommand::CheckInventoryOffer {
            session: previous,
            items: vec![id],
            reply: send,
        });
        assert_eq!(stale.try_recv(), Err(TryRecvError::Disconnected));

        let (send, receipt) = unbounded();
        session.on_command(offer(current, send));
        assert_eq!(receipt.try_recv(), Ok(Transmitted));
        let mut bytes = [0; 1500];
        let (len, _) = tokio::time::timeout(Duration::from_secs(2), simulator.recv_from(&mut bytes))
            .await
            .unwrap()
            .unwrap();
        let packet = parse_packet(&bytes[..len]).unwrap();
        let wire: ImprovedInstantMessage = packet.decode().unwrap();
        assert_eq!(wire.message_block.dialog, 4);
        assert_eq!(wire.message_block.to_agent_id, to);
        assert_eq!(wire.message_block.id, id);
        assert_eq!(wire.message_block.message, str_field("Fixture"));
        assert_eq!(wire.message_block.binary_bucket, bucket);
        session.main = Some(neighbour);
        session.sims.get_mut(&main).unwrap().circuit.ack_received([packet.sequence]);
        assert_eq!(receipt.try_recv(), Ok(Acknowledged));
        assert_eq!(receipt.try_recv(), Err(TryRecvError::Disconnected));

        // Absence of a read capability is inconclusive. Only the requester
        // receives the result, even when it arrives from a different region.
        let (send, reply) = unbounded();
        session.on_command(NetCommand::CheckInventoryOffer {
            session: current,
            items: vec![id],
            reply: send,
        });
        let reads = tokio::task::spawn_blocking(move || reply.recv_timeout(Duration::from_secs(2)))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(reads.failed, [id]);
        assert!(reads.items.is_empty() && reads.missing.is_empty());
        assert!(received.try_recv().is_err());
        session.logout_started = Some(Instant::now());
        let (send, closing) = unbounded();
        session.on_command(offer(current, send));
        assert_eq!(closing.try_recv(), Err(TryRecvError::Disconnected));
    }

    /// #3347: an object in a neighbouring region (camera shopping) offers
    /// through that region's circuit; its answer goes back there, as
    /// LLOfferInfo::mHost, not to the agent's region, which would not know
    /// the transaction. A resident's offer from the agent's region stays there.
    #[tokio::test]
    async fn an_offers_answer_goes_back_to_the_region_that_sent_it() {
        let sock = Arc::new(UdpSocket::bind("127.0.0.1:0").await.expect("viewer socket"));
        sock.writable().await.expect("writable UDP socket");
        let main = UdpSocket::bind("127.0.0.1:0").await.expect("main simulator");
        let neighbour = UdpSocket::bind("127.0.0.1:0").await.expect("neighbour simulator");
        let main_addr = main.local_addr().unwrap();
        let neighbour_addr = neighbour.local_addr().unwrap();
        let (events, _received) = crossbeam_channel::unbounded();
        let sh = shared(crate::EventSender(events));
        let mut session = two_regions(&sh, sock, main_addr, neighbour_addr);
        let offer = |session: &mut Session<'_>, from: SocketAddr, dialog: u8, transaction: Uuid| {
            let mut m = ImprovedInstantMessage::default();
            m.message_block.dialog = dialog;
            m.message_block.id = transaction;
            let mut bytes = Vec::new();
            aurora_msg::build_packet(&m, 1, true, false, &[], &mut bytes);
            session
                .dispatch(from, &parse_packet(&bytes).expect("offer packet"))
                .expect("dispatch");
        };
        let answer = |session: &mut Session<'_>, dialog: u8, transaction: Uuid| {
            session.on_command(NetCommand::SendImDialog {
                to: Uuid::from_u128(7),
                dialog,
                id: transaction,
                message: String::new(),
                bucket: Vec::new(),
            });
        };
        async fn answered(sim: &UdpSocket) -> Option<(u8, Uuid)> {
            let mut bytes = [0; 1500];
            let (size, _) = tokio::time::timeout(Duration::from_millis(500), sim.recv_from(&mut bytes))
                .await
                .ok()?
                .ok()?;
            let packet = parse_packet(&bytes[..size]).ok()?;
            let m: ImprovedInstantMessage = packet.decode().ok()?;
            Some((m.message_block.dialog, m.message_block.id))
        }
        let task = Uuid::from_u128(31);
        offer(&mut session, neighbour_addr, 9, task); // IM_TASK_INVENTORY_OFFERED
        answer(&mut session, 10, task); // IM_TASK_INVENTORY_ACCEPTED
        assert_eq!(answered(&neighbour).await, Some((10, task)));
        let resident = Uuid::from_u128(32);
        offer(&mut session, main_addr, 4, resident); // IM_INVENTORY_OFFERED
        answer(&mut session, 6, resident); // IM_INVENTORY_DECLINED
        assert_eq!(answered(&main).await, Some((6, resident)));
        // the neighbour's circuit closed before the answer: the agent's region
        session.sims.remove(&neighbour_addr);
        answer(&mut session, 11, task); // IM_TASK_INVENTORY_DECLINED
        assert_eq!(answered(&main).await, Some((11, task)));
    }

    #[tokio::test]
    async fn only_the_main_circuit_can_request_a_rebake_or_answer_the_cache_query() {
        let sock = Arc::new(UdpSocket::bind("127.0.0.1:0").await.unwrap());
        let main = "127.0.0.1:13001".parse().unwrap();
        let neighbour = "127.0.0.1:13002".parse().unwrap();
        let (events, received) = crossbeam_channel::unbounded();
        let sh = shared(crate::EventSender(events));
        let mut session = two_regions(&sh, sock, main, neighbour);
        let mut rebake = RebakeAvatarTextures::default();
        rebake.texture_data.texture_id = Uuid::from_u128(42);
        let mut cache = AgentCachedTextureResponse::default();
        cache.agent_data.agent_id = session.agent_id();
        cache.agent_data.session_id = session.session_id();
        cache.agent_data.serial_num = 7;
        let mut request = Vec::new();
        let mut answer = Vec::new();
        aurora_msg::build_packet(&rebake, 1, true, false, &[], &mut request);
        aurora_msg::build_packet(&cache, 2, true, false, &[], &mut answer);
        for (current, other) in [(main, neighbour), (neighbour, main)] {
            session.main = Some(current);
            for from in [other, current] {
                session.dispatch(from, &parse_packet(&request).unwrap()).unwrap();
                session.dispatch(from, &parse_packet(&answer).unwrap()).unwrap();
                if from == other {
                    assert!(received.is_empty(), "neighbour or former main circuit");
                    continue;
                }
                let sim = &session.sims[&current];
                assert!(matches!(
                    received.try_recv(),
                    Ok((_, NetEvent::RebakeRequested { source, texture }))
                        if source == sim.bake_destination && texture == rebake.texture_data.texture_id
                ));
                assert!(matches!(received.try_recv(), Ok((_, NetEvent::CachedBakes { serial: 7, .. }))));
            }
        }
    }

    #[tokio::test]
    async fn a_corrected_arrival_handle_updates_the_bake_destination_once() {
        let sock = Arc::new(UdpSocket::bind("127.0.0.1:0").await.unwrap());
        let main = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let here = main.local_addr().unwrap();
        let (events, received) = crossbeam_channel::unbounded();
        let sh = shared(crate::EventSender(events));
        let old = "127.0.0.1:13002".parse().unwrap();
        let mut session = two_regions(&sh, sock, here, old);
        let mut arrival = AgentMovementComplete::default();
        arrival.data.region_handle = 33;
        for sequence in 1..=2 {
            let mut bytes = Vec::new();
            aurora_msg::build_packet(&arrival, sequence, true, false, &[], &mut bytes);
            session.dispatch(here, &parse_packet(&bytes).unwrap()).unwrap();
        }
        let destination = session.sims[&here].bake_destination;
        assert_eq!(destination.handle, 33);
        let mut updates = received.try_iter().filter_map(|(_, event)| match event {
            NetEvent::BakeDestination { destination: d, .. } => Some(d),
            _ => None,
        });
        assert_eq!(updates.next(), Some(destination));
        assert_eq!(updates.next(), None);
        arrival.data.region_handle = session.sims[&old].handle;
        let mut bytes = Vec::new();
        aurora_msg::build_packet(&arrival, 3, true, false, &[], &mut bytes);
        session.dispatch(old, &parse_packet(&bytes).unwrap()).unwrap();
        bytes.clear();
        aurora_msg::build_packet(&TeleportLocal::default(), 4, true, false, &[], &mut bytes);
        session.dispatch(old, &parse_packet(&bytes).unwrap()).unwrap();
        assert!(received.is_empty(), "a late arrival cannot change the viewer's bake region");
    }

    fn enable_local_bakes(sim: &mut Sim) {
        sim.caps = Arc::new(HashMap::from([
            ("UploadBakedTexture".to_owned(), "https://cap.invalid/".to_owned()),
            ("FetchInventoryDescendents2".to_owned(), "https://cap.invalid/".to_owned()),
        ]));
    }

    fn bake_query(round: &crate::local_bakes::Round, serial: i32) -> NetCommand {
        NetCommand::QueryCachedBakes {
            permit: round.permit(),
            serial,
            keys: vec![(Uuid::from_u128(42), 11)],
        }
    }

    fn retry_bake_queries(session: &mut Session<'_>, addr: SocketAddr) {
        let sim = session.sims.get_mut(&addr).unwrap();
        crate::circuit::rewind(&mut sim.circuit, Duration::from_secs(6));
        sim.tick_circuit(&session.sock, &session.sh.stats, session.main == Some(addr));
    }

    #[tokio::test]
    async fn a_bake_destination_publishes_only_its_own_seed_capabilities() {
        let sock = Arc::new(UdpSocket::bind("127.0.0.1:0").await.unwrap());
        let (here, old) = ("127.0.0.1:9001".parse().unwrap(), "127.0.0.1:9002".parse().unwrap());
        let (events, received) = crossbeam_channel::unbounded();
        let sh = shared(crate::EventSender(events));
        let mut session = two_regions(&sh, sock, here, old);
        let seed = "http://127.0.0.1:9/seed".to_owned();
        let sim = session.sims.get_mut(&here).unwrap();
        sim.pending_cam = true;
        sim.seed = Some(seed.clone());
        enable_local_bakes(sim);
        let previous = sim.bake_destination;
        session.set_seed(here, seed.clone());
        assert!(received.try_iter().any(|(_, ev)| matches!(ev,
            NetEvent::BakeDestination { destination, caps } if destination == previous && crate::local_bakes::supported(&caps))));
        session.set_seed(here, "http://127.0.0.1:9/replacement".to_owned());
        assert!(received.try_iter().any(|(_, ev)| matches!(ev,
            NetEvent::BakeDestination { destination, caps } if destination != previous && caps.is_empty())));

        // The previous simulator still answers its seed on the same handle.
        let mut neighbour = Sim::new(old, previous.handle);
        neighbour.seed = Some(seed.clone());
        session.sims.insert(old, neighbour);
        let mut caps = HashMap::from([("UpdateAvatarAppearance".to_owned(), "https://cap.invalid/".to_owned())]);
        session.on_caps(old, &seed, Ok(caps.clone()));
        caps.insert("ViewerAsset".to_owned(), "https://cap.invalid/".to_owned());
        session.on_caps(old, &seed, Ok(caps));
        assert_eq!(session.sims[&old].caps.len(), 2);
        session.remove_sim(old);
        assert!(
            !received
                .try_iter()
                .any(|(_, ev)| matches!(ev, NetEvent::Capabilities { .. } | NetEvent::RegionRemoved { .. }))
        );
    }

    #[tokio::test]
    async fn bake_query_waiting_for_its_first_write_expires_with_the_round() {
        let sock = Arc::new(UdpSocket::bind("127.0.0.1:0").await.unwrap());
        sock.writable().await.unwrap();
        let main = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let here = main.local_addr().unwrap();
        let (events, _received) = crossbeam_channel::unbounded();
        let sh = shared(crate::EventSender(events));
        let mut session = two_regions(&sh, sock, here, "127.0.0.1:9".parse().unwrap());
        let sim = session.sims.get_mut(&here).unwrap();
        enable_local_bakes(sim);
        // The IPv4 socket cannot write to an IPv6 peer. Queue two rounds
        // before restoring the socket, then cancel just the first one.
        sim.circuit.addr = "[::1]:9".parse().unwrap();
        let old = crate::local_bakes::Round::new(sim.bake_destination);
        let current = crate::local_bakes::Round::new(sim.bake_destination);
        session.on_command(bake_query(&old, 1));
        session.on_command(bake_query(&current, 2));
        assert_eq!(sh.stats.packets_out.load(Ordering::Relaxed), 0);
        let circuit = &mut session.sims.get_mut(&here).unwrap().circuit;
        assert_eq!(circuit.unacked_count(), 2);
        circuit.addr = here;
        drop(old);
        retry_bake_queries(&mut session, here);
        assert_eq!(sh.stats.packets_out.load(Ordering::Relaxed), 1);
        assert_eq!(session.sims[&here].circuit.unacked_count(), 1);

        // After the first write the reliable packet survives round release.
        drop(current);
        retry_bake_queries(&mut session, here);
        assert_eq!(sh.stats.packets_out.load(Ordering::Relaxed), 2);
    }

    #[tokio::test]
    async fn bake_query_cannot_reuse_an_earlier_activation_of_the_same_main_circuit() {
        let sock = Arc::new(UdpSocket::bind("127.0.0.1:0").await.unwrap());
        sock.writable().await.unwrap();
        let main = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let (here, there) = (main.local_addr().unwrap(), "127.0.0.1:9".parse().unwrap());
        let (events, received) = crossbeam_channel::unbounded();
        let sh = shared(crate::EventSender(events));
        let mut session = two_regions(&sh, sock, here, there);
        let seed = "http://127.0.0.1:9/seed".to_owned();
        for sim in session.sims.values_mut() {
            sim.pending_cam = true; // defer seed requests
            sim.seed = Some(seed.clone());
        }
        let sim = session.sims.get_mut(&here).unwrap();
        enable_local_bakes(sim);
        sim.circuit.addr = "[::1]:9".parse().unwrap();
        let old = crate::local_bakes::Round::new(sim.bake_destination);
        session.set_main(here, seed.clone());
        session.on_command(bake_query(&old, 1));
        assert_eq!(session.sims[&here].circuit.unacked_count(), 1, "duplicate seed");
        session.sims.get_mut(&here).unwrap().circuit.addr = here;
        session.set_main(there, seed.clone());
        session.set_main(here, seed);
        // The viewer still owns the old round until it drains the events.
        let current = crate::local_bakes::Round::new(session.sims[&here].bake_destination);
        assert_ne!(old.destination(), current.destination());
        assert!(
            received
                .try_iter()
                .any(|(_, ev)| matches!(ev, NetEvent::BakeDestination { destination: d, .. } if d == current.destination()))
        );
        retry_bake_queries(&mut session, here);
        assert_eq!(sh.stats.packets_out.load(Ordering::Relaxed), 0, "queued before handoff");
        session.on_command(bake_query(&old, 2));
        assert_eq!(session.sims[&here].circuit.unacked_count(), 0, "late command from the old round");
        session.on_command(bake_query(&current, 3));
        assert_eq!(session.sims[&here].circuit.unacked_count(), 1);
        assert_eq!(sh.stats.packets_out.load(Ordering::Relaxed), 1);
    }

    #[tokio::test]
    async fn local_bakes_require_the_original_circuit_and_a_live_round_at_dispatch() {
        use crate::local_bakes::{Appearance, Dispatch};

        let sock = Arc::new(UdpSocket::bind("127.0.0.1:0").await.unwrap());
        sock.writable().await.unwrap();
        let main = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let other = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let (here, there) = (main.local_addr().unwrap(), other.local_addr().unwrap());
        let (events, _received) = crossbeam_channel::unbounded();
        let sh = shared(crate::EventSender(events));
        let mut session = two_regions(&sh, sock, here, there);
        // A Hypergrid handoff can reuse the handle while changing the circuit.
        session.sims.insert(there, Sim::new(there, 10));
        for sim in session.sims.values_mut() {
            enable_local_bakes(sim);
        }
        let round = crate::local_bakes::Round::new(session.sims[&here].bake_destination);
        let target = round.permit();
        let queue = |session: &mut Session<'_>| {
            let (dispatched, receipt) = crossbeam_channel::bounded(1);
            session.on_command(NetCommand::SetAppearance {
                permit: target.clone(),
                appearance: Box::new(Appearance {
                    size: Vec3::ONE,
                    cache: vec![],
                    texture_entry: vec![],
                    params: vec![1],
                }),
                dispatched,
            });
            receipt
        };
        let dispatch = |session: &mut Session<'_>| queue(session).try_recv().unwrap();
        let query = bake_query(&round, 7);
        session.on_command(query.clone());
        assert_eq!(dispatch(&mut session), Dispatch::Sent);
        assert_eq!(sh.stats.packets_out.load(Ordering::Relaxed), 2);
        session.main = Some(there);
        assert_eq!(dispatch(&mut session), Dispatch::Stale);
        session.on_command(query);
        session.main = Some(here);
        let caps = session.sims[&here].caps.clone();
        Arc::make_mut(&mut session.sims.get_mut(&here).unwrap().caps)
            .insert("UpdateAvatarAppearance".to_owned(), "https://cap.invalid/".to_owned());
        assert_eq!(dispatch(&mut session), Dispatch::Stale, "the region now provides central baking");
        session.sims.get_mut(&here).unwrap().caps = caps;
        // The IPv4 socket cannot write to this IPv6 peer. Enqueuing the
        // reliable packet alone cannot make the viewer mark the outfit sent.
        session.sims.get_mut(&here).unwrap().circuit.addr = "[::1]:9".parse().unwrap();
        let pending = queue(&mut session);
        assert_eq!(pending.try_recv(), Err(crossbeam_channel::TryRecvError::Empty));
        drop(round);
        assert_eq!(dispatch(&mut session), Dispatch::Stale, "the outfit changed before dispatch");
        session.remove_sim(here);
        assert_eq!(pending.try_recv(), Ok(Dispatch::Unsent));
        assert_eq!(session.appearance_serial, 2);
        assert_eq!(sh.stats.packets_out.load(Ordering::Relaxed), 2);
    }

    #[tokio::test]
    async fn remote_teleport_flags_reach_the_viewer_and_old_circuits_cannot_replace_own_animations() {
        let sock = Arc::new(UdpSocket::bind("127.0.0.1:0").await.expect("viewer socket"));
        let main: SocketAddr = "127.0.0.1:13001".parse().unwrap();
        let old: SocketAddr = "127.0.0.1:13002".parse().unwrap();
        let (events, received) = crossbeam_channel::unbounded();
        let sh = shared(crate::EventSender(events));
        let mut session = two_regions(&sh, sock, main, old);
        for flags in [0, 1 << 13, 1 << 2] {
            session.on_eq_event(EqEvent {
                sim: main,
                message: "TeleportFinish".into(),
                body: aurora_llsd::llsd_map! {
                    "Info" => Llsd::Array(vec![aurora_llsd::llsd_map! {
                        "RegionHandle" => 10,
                        "TeleportFlags" => flags,
                        "AgentID" => session.agent_id()
                    }])
                },
            });
            assert!(received.try_iter().any(|(_, event)| matches!(event,
                NetEvent::TeleportFinished { handle: 10, flying } if flying == (flags & (1 << 13) != 0)
            )));
        }
        let own = session.agent_id();
        for (avatar, source, accepted) in [(own, old, false), (own, main, true), (Uuid::from_u128(33), old, true)] {
            let mut message = AvatarAnimation::default();
            message.sender.id = avatar;
            let mut bytes = Vec::new();
            aurora_msg::build_packet(&message, 1, true, false, &[], &mut bytes);
            session
                .dispatch(source, &parse_packet(&bytes).expect("animation packet"))
                .expect("dispatch");
            assert_eq!(
                received
                    .try_iter()
                    .any(|(_, event)| matches!(event, NetEvent::AvatarAnimations { avatar: id, .. } if id == avatar)),
                accepted
            );
        }
    }

    #[tokio::test]
    async fn dropping_a_circuit_cancels_its_pending_simulator_features() {
        let addr = "127.0.0.1:13001".parse().expect("local address");
        let mut sim = Sim::new(addr, 10);
        let (started, ready) = tokio::sync::oneshot::channel();
        let (finished, canceled) = tokio::sync::oneshot::channel::<()>();
        sim.features_task = Some(tokio::spawn(async move {
            let _ = started.send(());
            std::future::pending::<()>().await;
            let _ = finished.send(());
        }));
        ready.await.expect("feature request started");
        drop(sim);
        assert!(
            tokio::time::timeout(Duration::from_secs(1), canceled)
                .await
                .expect("request canceled")
                .is_err()
        );
    }

    async fn finished_task() -> JoinHandle<()> {
        let task = tokio::spawn(async {});
        while !task.is_finished() {
            tokio::task::yield_now().await;
        }
        task
    }

    pub(super) fn shared(events: crate::EventSender) -> Shared {
        Shared {
            http: crate::test_http_client(),
            login_http: crate::test_http_client(),
            caps_http: crate::test_http_client(),
            events,
            controls: Arc::new(Mutex::new(AgentControls::default())),
            stats: Arc::new(NetStats::default()),
            object_cache_dir: Arc::new(Mutex::new(None)),
            agent_language: Arc::new(Mutex::new(("en".into(), false))),
            bandwidth_kbps: Default::default(),
            viewer_stats: Default::default(),
            viewer_stats_posts: Default::default(),
            seen_avatars: Default::default(),
            login_cancel: Default::default(),
        }
    }

    /// The agent in `main_addr` (handle 10), `neighbour_addr` (20) beside.
    pub(super) fn two_regions(sh: &Shared, sock: Arc<UdpSocket>, main_addr: SocketAddr, neighbour_addr: SocketAddr) -> Session<'_> {
        let login = Arc::new(LoginResponse {
            agent_id: Uuid::from_u128(1),
            session_id: Uuid::from_u128(2),
            secure_session_id: Uuid::nil(),
            first_name: String::new(),
            last_name: String::new(),
            sim_ip: Ipv4Addr::LOCALHOST,
            sim_port: main_addr.port(),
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
        Session {
            sh,
            sock: std::sync::Arc::new(crate::circuit_socket::CircuitSocket::direct(sock)),
            login,
            second_life: false,
            sims: [(main_addr, Sim::new(main_addr, 10)), (neighbour_addr, Sim::new(neighbour_addr, 20))].into(),
            main: Some(main_addr),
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
            interest_list: InterestListMode::Default,
            interest_regions: Vec::new(),
            default_perms: DefaultPerms::default(),
            language_posted: Arc::default(),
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
            object_cache: object_cache::ObjectCaches::new(None, "").0,
            throttle: crate::throttle::Throttle::new(crate::throttle::DEFAULT_KBPS, Instant::now()),
            social: Default::default(),
            tasks: Default::default(),
            login_tasks: Default::default(),
            ending: None,
            land: Default::default(),
            estate_invoice: Uuid::nil(),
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
        }
    }

    #[tokio::test]
    async fn only_live_circuits_can_end_an_outage_during_handoff() {
        let sock = Arc::new(UdpSocket::bind("127.0.0.1:0").await.unwrap());
        let main = "127.0.0.1:13001".parse().unwrap();
        let other = "127.0.0.1:13002".parse().unwrap();
        let (events, _received) = crossbeam_channel::unbounded();
        let sh = shared(crate::EventSender(events));
        let mut session = two_regions(&sh, sock, main, other);
        session.agent_moved = false;
        session.login_arrival = true;
        let now = Instant::now();
        let region = session.sims.get_mut(&main).unwrap();
        region.packets_in = 1;
        region.circuit.last_recv = now - Duration::from_secs(12);
        session.observe_connectivity(now);
        assert!(!sh.stats.connectivity.interrupted(), "initial login is still pending");
        session.login_arrival = false;
        session.observe_connectivity(now - Duration::from_millis(1));
        assert!(!sh.stats.connectivity.interrupted());
        session.observe_connectivity(now);
        assert!(sh.stats.connectivity.interrupted());
        session.sims.get_mut(&other).unwrap().packets_in = 1;
        session.observe_connectivity(now);
        assert!(!sh.stats.connectivity.interrupted());
    }

    #[tokio::test]
    async fn rlva_named_region_resolution_emits_a_ticket_without_sending_a_teleport() {
        let sock = Arc::new(UdpSocket::bind("127.0.0.1:0").await.expect("viewer socket"));
        let main = UdpSocket::bind("127.0.0.1:0").await.expect("offline simulator");
        let addr = main.local_addr().unwrap();
        let (events, received) = crossbeam_channel::unbounded();
        let sh = shared(crate::EventSender(events));
        let mut session = two_regions(&sh, sock.clone(), addr, "127.0.0.1:13002".parse().unwrap());
        let request = Uuid::from_u128(33);
        session.pending_named_tp = Some(("region".into(), request));
        let mut reply = MapBlockReply::default();
        reply.data.push(msgs::map_block_reply::Data {
            x: 1000,
            y: 2000,
            name: str_field("Region"),
            ..Default::default()
        });
        let mut bytes = Vec::new();
        aurora_msg::build_packet(&reply, 1, true, false, &[], &mut bytes);
        sock.writable().await.unwrap();
        session.dispatch(addr, &parse_packet(&bytes).unwrap()).unwrap();
        assert!(received.try_iter().any(|(_, event)| matches!(event, NetEvent::TeleportRegionResolved { request: id, result: Ok(handle) } if id == request && handle == crate::origin_to_handle(256_000, 512_000))));
        assert!(session.pending_named_tp.is_none());
        // Dispatch must not enqueue a TeleportLocationRequest before the
        // viewer can recheck newly received locks or a cancelled destination.
        let mut buf = [0; 4096];
        assert!(
            tokio::time::timeout(Duration::from_millis(30), main.recv_from(&mut buf))
                .await
                .is_err()
        );
    }

    /// The answer about an empty map cell comes while a region is looked for
    /// by name: it says nothing about that region.
    #[tokio::test]
    async fn an_empty_map_cell_does_not_fail_a_named_teleport() {
        let sock = Arc::new(UdpSocket::bind("127.0.0.1:0").await.expect("viewer socket"));
        let main = "127.0.0.1:13001".parse().expect("simulator");
        let (events, received) = crossbeam_channel::unbounded();
        let sh = shared(crate::EventSender(events));
        let mut session = two_regions(&sh, sock.clone(), main, "127.0.0.1:13002".parse().expect("neighbour"));
        sock.writable().await.expect("viewer socket ready");
        session.pending_named_tp = Some(("region".into(), Uuid::from_u128(33)));
        for (flags, resolved) in [(0x0001_0000, false), (2, true)] {
            let mut reply = MapBlockReply::default();
            reply.agent_data.flags = flags;
            reply.data.push(msgs::map_block_reply::Data {
                access: 255,
                ..Default::default()
            });
            let mut bytes = Vec::new();
            aurora_msg::build_packet(&reply, 1, true, false, &[], &mut bytes);
            session.dispatch(main, &parse_packet(&bytes).expect("map reply")).expect("dispatch");
            assert_eq!(session.pending_named_tp.is_none(), resolved, "flags {flags:x}");
            let told = received
                .try_iter()
                .any(|(_, event)| matches!(event, NetEvent::TeleportRegionResolved { result: Err(_), .. }));
            assert_eq!(told, resolved);
        }
    }

    #[tokio::test]
    async fn hypergrid_named_teleport_ignores_the_map_terminator() {
        let sock = Arc::new(UdpSocket::bind("127.0.0.1:0").await.expect("viewer socket"));
        sock.writable().await.expect("viewer socket ready");
        let simulator = UdpSocket::bind("127.0.0.1:0").await.expect("simulator socket");
        let main = simulator.local_addr().expect("simulator address");
        let (events, received) = crossbeam_channel::unbounded();
        let sh = shared(crate::EventSender(events));
        let mut session = two_regions(&sh, sock, main, "127.0.0.1:9".parse().expect("neighbour"));
        let destination = "gate.example:8002:My Region";
        let position = Vec3::new(12.0, 34.0, 56.0);
        for found in [false, true] {
            let ticket = Uuid::from_u128(100 + u128::from(found));
            session.on_command(NetCommand::TeleportToRegion {
                request: ticket,
                name: destination.into(),
                position,
                look_at: Vec3::X,
            });
            let mut datagram = [0; 4096];
            let (len, _) = tokio::time::timeout(Duration::from_secs(2), simulator.recv_from(&mut datagram))
                .await
                .expect("map request")
                .expect("packet");
            let request: MapNameRequest = parse_packet(&datagram[..len]).expect("datagram").decode().expect("map request");
            assert_eq!(field_str(&request.name_data.name), destination);
            assert_eq!(request.agent_data.flags, 2);
            let mut reply = MapBlockReply::default();
            reply.agent_data.agent_id = session.agent_id();
            reply.agent_data.flags = 2;
            if found {
                reply.data.push(msgs::map_block_reply::Data {
                    name: str_field(destination),
                    x: 100,
                    y: 200,
                    access: 13,
                    ..Default::default()
                });
            }
            reply.data.push(msgs::map_block_reply::Data {
                name: str_field(destination),
                access: 255,
                ..Default::default()
            });
            let mut bytes = Vec::new();
            aurora_msg::build_packet(&reply, 1, true, false, &[], &mut bytes);
            session.dispatch(main, &parse_packet(&bytes).expect("map reply")).expect("dispatch");
            assert!(session.pending_named_tp.is_none());
            let result = received
                .try_iter()
                .find_map(|(_, event)| match event {
                    NetEvent::TeleportRegionResolved { request, result } if request == ticket => Some(result),
                    _ => None,
                })
                .expect("region resolution ticket");
            assert!(
                simulator.try_recv_from(&mut datagram).is_err(),
                "resolution must preserve the viewer's RLVa approval step"
            );
            if found {
                let handle = result.expect("resolved region");
                assert_eq!(handle, ((100 * 256_u64) << 32) | (200 * 256));
                session.on_command(NetCommand::TeleportTo {
                    handle,
                    position,
                    look_at: Vec3::X,
                });
                let (len, _) = tokio::time::timeout(Duration::from_secs(2), simulator.recv_from(&mut datagram))
                    .await
                    .expect("teleport")
                    .expect("packet");
                let teleport: TeleportLocationRequest = parse_packet(&datagram[..len]).expect("packet").decode().expect("teleport request");
                assert_eq!(teleport.info.region_handle, ((100 * 256_u64) << 32) | (200 * 256));
                assert_eq!(teleport.info.position, position);
            } else {
                assert!(
                    simulator.try_recv_from(&mut datagram).is_err(),
                    "no teleport to the nonexistent handle zero"
                );
                assert!(result.is_err());
            }
        }
    }

    #[tokio::test]
    async fn a_lost_event_queue_ends_the_session_only_for_the_agents_region() {
        let sock = Arc::new(UdpSocket::bind("127.0.0.1:0").await.expect("viewer socket"));
        let main_addr: SocketAddr = "127.0.0.1:13001".parse().expect("address");
        let neighbour_addr: SocketAddr = "127.0.0.1:13002".parse().expect("address");
        let (events, received) = crossbeam_channel::unbounded();
        let sh = shared(crate::EventSender(events));
        let mut session = two_regions(&sh, sock, main_addr, neighbour_addr);
        let set_queue = |session: &mut Session, addr: SocketAddr, task: JoinHandle<()>| {
            let sim = session.sims.get_mut(&addr).expect("simulator");
            if let Some(old) = sim.eq_task.replace(task) {
                old.abort();
            }
            sim.eq_queue = caps::next_queue();
            sim.eq_queue
        };

        // a neighbour that lost its queue only loses its own events
        let queue = set_queue(&mut session, neighbour_addr, finished_task().await);
        session.on_eq_lost(neighbour_addr, queue);
        assert!(!session.finished);
        assert!(received.is_empty());

        // the agent's region asked for a new queue since (new seed
        // capability): the old one giving up is not a loss
        let old = set_queue(&mut session, main_addr, finished_task().await);
        set_queue(&mut session, main_addr, tokio::spawn(std::future::pending()));
        session.on_eq_lost(main_addr, old);
        assert!(!session.finished);
        assert!(received.is_empty());

        // the seed capability: the answer to a seed the region no longer
        // has is ignored; a seed given up is asked again when the region is
        // entered again, and only the agent's region tells the user
        for addr in [main_addr, neighbour_addr] {
            let sim = session.sims.get_mut(&addr).expect("simulator");
            sim.seed = Some("https://sim.example/new".into());
            sim.caps_requested = true;
        }
        let caps = HashMap::from([("ViewerAsset".to_owned(), "https://sim.example/asset".to_owned())]);
        session.on_caps(main_addr, "https://sim.example/old", Ok(caps));
        assert!(session.sims[&main_addr].caps.is_empty());
        assert!(received.is_empty());
        session.on_caps(neighbour_addr, "https://sim.example/new", Err("status 503".into()));
        assert!(!session.sims[&neighbour_addr].caps_requested);
        assert!(received.is_empty());
        session.on_caps(main_addr, "https://sim.example/new", Err("status 503".into()));
        assert!(!session.sims[&main_addr].caps_requested);
        let (_, event) = received.try_recv().expect("alert");
        assert!(matches!(event, NetEvent::Alert { .. }), "{event:?}");

        // its queue really stopped: the session ends, as in Firestorm, also
        // when the news comes before its task is marked finished
        let queue = set_queue(&mut session, main_addr, tokio::spawn(std::future::pending()));
        session.on_eq_lost(main_addr, queue);
        assert!(session.finished);
        let event = session.ending.take().expect("disconnection");
        // a lost link, not a kick: the viewer offers to reconnect
        assert!(matches!(event, NetEvent::Disconnected { lost: true, .. }), "{event:?}");
    }

    /// The agent's region cannot do without its event queue: one that gave up
    /// while the region was a neighbour is started again as the agent enters,
    /// with the capabilities kept; one that runs is left alone.
    #[tokio::test]
    async fn a_neighbours_lost_event_queue_starts_again_when_the_agent_enters() {
        let sock = Arc::new(UdpSocket::bind("127.0.0.1:0").await.expect("viewer socket"));
        let main_addr: SocketAddr = "127.0.0.1:13001".parse().expect("address");
        let neighbour_addr: SocketAddr = "127.0.0.1:13002".parse().expect("address");
        let (events, _received) = crossbeam_channel::unbounded();
        let sh = shared(crate::EventSender(events));
        let mut session = two_regions(&sh, sock, main_addr, neighbour_addr);
        let seed = "https://sim.example/seed";
        let lost = caps::next_queue();
        let sim = session.sims.get_mut(&neighbour_addr).expect("simulator");
        sim.seed = Some(seed.into());
        sim.caps_requested = true;
        sim.caps = Arc::new(HashMap::from([("EventQueueGet".to_owned(), "http://127.0.0.1:9/queue".to_owned())]));
        sim.eq_queue = lost;
        sim.eq_task = Some(finished_task().await);
        // (as the loop does before it sends its news)
        sim.eq_lost.store(true, Ordering::Release);

        // the crossing is read before that news
        session.set_main(neighbour_addr, seed.into());
        let started = session.sims[&neighbour_addr].eq_queue;
        assert!(started != lost && !session.sims[&neighbour_addr].eq_lost.load(Ordering::Acquire));
        // then the news of the old one: not a loss
        session.on_eq_lost(neighbour_addr, lost);
        assert!(!session.finished);

        session.set_main(main_addr, "https://sim.example/main".into());
        session.set_main(neighbour_addr, seed.into());
        assert_eq!(session.sims[&neighbour_addr].eq_queue, started);
        // a new seed: the queue of the old one may give up before the new
        // seed's answer starts another
        session.set_main(neighbour_addr, "https://sim.example/other".into());
        session.sims[&neighbour_addr].eq_lost.store(true, Ordering::Release);
        session.on_eq_lost(neighbour_addr, started);
        assert!(!session.finished);
        let sim = session.sims.get_mut(&neighbour_addr).expect("simulator");
        let url = "http://127.0.0.1:9/queue".to_owned();
        sim.start_event_queue(neighbour_addr, url.clone(), session.sh, &session.eq_tx);
        sim.caps = Arc::new(HashMap::from([("EventQueueGet".to_owned(), url)]));
        let current = sim.eq_queue;
        session.on_eq_lost(neighbour_addr, current);
        assert!(session.finished, "given up again, in the agent's region");

        // a new seed again, whose answer starts none: lost after all
        session.finished = false;
        let last = "https://sim.example/last";
        session.set_main(neighbour_addr, last.into());
        seed_answer(&mut session, neighbour_addr, Err("no answer".into()));
        assert!(!session.finished, "the old queue still runs");
        session.set_main(main_addr, "https://sim.example/main".into());
        session.set_main(neighbour_addr, last.into());
        session.sims[&neighbour_addr].eq_lost.store(true, Ordering::Release);
        session.on_eq_lost(neighbour_addr, current);
        assert!(!session.finished);
        seed_answer(&mut session, neighbour_addr, Err("no answer".into()));
        assert!(session.finished);

        // answered, without a queue
        session.finished = false;
        session.set_main(main_addr, "https://sim.example/main".into());
        session.set_main(neighbour_addr, last.into());
        session.on_eq_lost(neighbour_addr, current);
        assert!(!session.finished);
        let without = HashMap::from([("Other".to_owned(), "http://127.0.0.1:9/other".to_owned())]);
        seed_answer(&mut session, neighbour_addr, Ok(without));
        assert!(session.finished);

        // answered with nothing at all, before the old queue gives up: no
        // answer is awaited any more
        session.finished = false;
        session.set_main(main_addr, "https://sim.example/main".into());
        let empty = "https://sim.example/empty";
        session.set_main(neighbour_addr, empty.into());
        session.sims.get_mut(&neighbour_addr).expect("simulator").eq_lost = Arc::default();
        seed_answer(&mut session, neighbour_addr, Ok(HashMap::new()));
        assert!(!session.finished, "the old queue still runs");
        session.on_eq_lost(neighbour_addr, current);
        assert!(session.finished);

        // the same seed asked twice, the first answered with nothing: the
        // other answer may still start a queue
        session.finished = false;
        session.set_main(main_addr, "https://sim.example/main".into());
        let twice = "https://sim.example/twice";
        session.set_main(neighbour_addr, twice.into());
        session.request_caps_again(neighbour_addr);
        session.sims[&neighbour_addr].eq_lost.store(true, Ordering::Release);
        seed_answer(&mut session, neighbour_addr, Ok(HashMap::new()));
        session.on_eq_lost(neighbour_addr, current);
        assert!(!session.finished, "asked again, not answered");
        seed_answer(&mut session, neighbour_addr, Err("no answer".into()));
        assert!(session.finished);

        // the first answer grants something, but no queue: the other one
        // starts it, or the old queue is lost for good
        let grants = |names: &[&str]| {
            Ok(names
                .iter()
                .map(|name| (name.to_string(), "http://127.0.0.1:9/cap".to_owned()))
                .collect())
        };
        for (n, second) in [grants(&["Other"]), grants(&["Other", "EventQueueGet"])].into_iter().enumerate() {
            session.finished = false;
            session.set_main(main_addr, "https://sim.example/main".into());
            let seed = format!("https://sim.example/partial{n}");
            session.set_main(neighbour_addr, seed.clone());
            session.request_caps_again(neighbour_addr);
            session.sims[&neighbour_addr].eq_lost.store(true, Ordering::Release);
            seed_answer(&mut session, neighbour_addr, grants(&["Other"]));
            let before = session.sims[&neighbour_addr].eq_queue;
            session.on_eq_lost(neighbour_addr, before);
            assert!(!session.finished, "asked again, not answered");
            seed_answer(&mut session, neighbour_addr, second);
            let started = session.sims[&neighbour_addr].eq_queue != before;
            assert_eq!((session.finished, started), (n == 0, n == 1));
        }

        // a request whose place another took, its answer sent or not, counts
        // once: the other one is awaited, and nothing after it
        for sent in [false, true] {
            session.finished = false;
            session.set_main(main_addr, "https://sim.example/main".into());
            let seed = format!("https://sim.example/replaced-{sent}");
            session.set_main(neighbour_addr, seed.clone());
            session.sims[&neighbour_addr].eq_lost.store(true, Ordering::Release);
            let first = session.sims[&neighbour_addr].seed_ask.expect("asked");
            session.request_caps_again(neighbour_addr);
            let again = session.sims[&neighbour_addr].seed_ask_again.expect("asked again");
            session.request_caps_again(neighbour_addr);
            let newest = session.sims[&neighbour_addr].seed_ask_again.expect("asked a third time");
            if sent {
                session.on_seed_answer(neighbour_addr, again, &seed, Err("no answer".into()));
            }
            session.on_seed_answer(neighbour_addr, newest, &seed, Err("no answer".into()));
            session.on_eq_lost(neighbour_addr, current);
            assert!(!session.finished, "the first request is still out");
            // given up: the region sends its seed once more
            session.request_caps(neighbour_addr);
            let last = session.sims[&neighbour_addr].seed_ask.expect("asked from the start");
            assert_ne!(last, first);
            if sent {
                session.on_seed_answer(neighbour_addr, first, &seed, Err("no answer".into()));
                assert!(!session.finished, "the newest request is still out");
            }
            session.on_seed_answer(neighbour_addr, last, &seed, Err("no answer".into()));
            assert!(session.finished, "none is out any more");
        }
    }

    /// The oldest seed request out for `addr` is answered.
    fn seed_answer(session: &mut Session<'_>, addr: SocketAddr, r: Result<HashMap<String, String>, String>) {
        let sim = &session.sims[&addr];
        let ask = sim.seed_ask.or(sim.seed_ask_again).expect("a request out");
        let seed = sim.seed.clone().expect("seed");
        session.on_seed_answer(addr, ask, &seed, r);
    }

    /// A login's request that answers at the very moment of the logout is
    /// heard before it, or never.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn nothing_of_a_login_is_heard_after_its_end() {
        let sock = Arc::new(UdpSocket::bind("127.0.0.1:0").await.expect("viewer socket"));
        let addresses = ["127.0.0.1:13001", "127.0.0.1:13002"].map(|a| a.parse().expect("address"));
        let (events, received) = crossbeam_channel::unbounded();
        let sh = shared(crate::EventSender(events));
        let mut session = two_regions(&sh, sock, addresses[0], addresses[1]);
        let events = sh.events.clone();
        session.spawn_for_login(async move {
            loop {
                let _ = events.send(NetEvent::MaturityPreference(None));
                tokio::task::yield_now().await;
            }
        });
        // (it runs)
        tokio::time::timeout(Duration::from_secs(10), async {
            while received.is_empty() {
                tokio::time::sleep(Duration::from_millis(1)).await;
            }
        })
        .await
        .expect("an answer");
        // and a region's features, whose answer is there too
        let sim = session.sims.get_mut(&addresses[0]).expect("simulator");
        *sim.features_live.lock() = true;
        let (live, answered) = (sim.features_live.clone(), sim.features_answered.clone());
        session.finish(NetEvent::LoggedOut);
        session.tell_end().await;
        finish_features(&sh.events, &live, &answered, true, 0, None);
        tokio::time::sleep(Duration::from_millis(50)).await;
        let last = received.try_iter().last().map(|(_, event)| event);
        assert!(matches!(last, Some(NetEvent::LoggedOut)), "{last:?}");
    }

    /// A region that does not answer: what was asked of it goes with the
    /// login, and the next one is told nothing about it.
    #[tokio::test]
    async fn unanswered_requests_end_with_their_login() {
        use tokio::io::AsyncReadExt;
        let sock = Arc::new(UdpSocket::bind("127.0.0.1:0").await.expect("viewer socket"));
        let main_addr: SocketAddr = "127.0.0.1:13001".parse().expect("address");
        let (events, received) = crossbeam_channel::unbounded();
        let sh = shared(crate::EventSender(events));
        let mut session = two_regions(&sh, sock, main_addr, "127.0.0.1:13002".parse().expect("address"));
        let region = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("region");
        let url = format!("http://{}/cap", region.local_addr().expect("address"));
        let names = ["UpdateAgentInformation", "IncrementCOFVersion"];
        session.sims.get_mut(&main_addr).expect("simulator").caps =
            Arc::new(names.map(|name| (name.to_owned(), url.clone())).into_iter().collect());
        session.set_maturity_preference(21);
        session.increment_cof_version();
        let mut asked = Vec::new();
        for _ in names {
            let accepted = tokio::time::timeout(Duration::from_secs(10), region.accept()).await;
            asked.push(accepted.expect("asked").expect("connection").0);
        }
        // (the session itself stays while its object cache is written)
        session.tell_end().await;
        for mut connection in asked {
            let mut request = Vec::new();
            // (closed: well before the time a region has to answer)
            let closed = tokio::time::timeout(Duration::from_secs(10), connection.read_to_end(&mut request)).await;
            assert!(closed.is_ok(), "still waiting for its answer");
        }
        assert!(received.is_empty());
    }

    /// #750: the first answer to a neighbour's seed lacks the inventory
    /// capabilities; the crossing repeats that seed, which is asked again,
    /// and the larger answer is kept.
    #[tokio::test]
    async fn a_repeated_seed_is_asked_again_and_the_larger_answer_kept() {
        let sock = Arc::new(UdpSocket::bind("127.0.0.1:0").await.expect("viewer socket"));
        let main_addr: SocketAddr = "127.0.0.1:13001".parse().expect("address");
        let neighbour_addr: SocketAddr = "127.0.0.1:13002".parse().expect("address");
        let (events, received) = crossbeam_channel::unbounded();
        let sh = shared(crate::EventSender(events));
        let mut session = two_regions(&sh, sock, main_addr, neighbour_addr);
        // (nothing answers there: the requests only have to start)
        let seed = "http://127.0.0.1:9/neighbour-seed".to_owned();
        let caps = |names: &[&str]| -> HashMap<String, String> {
            names.iter().map(|n| (n.to_string(), format!("http://127.0.0.1:9/{n}"))).collect()
        };
        let child = caps(&["GetTexture", "ViewerAsset"]);
        let agent = caps(&["GetTexture", "ViewerAsset", "InventoryAPIv3", "FetchInventoryDescendents2"]); // gitleaks:allow -- public capability names
        let caps_events = |received: &crossbeam_channel::Receiver<_>| {
            received
                .try_iter()
                .filter_map(|(_, event)| match event {
                    NetEvent::Capabilities { handle, caps } => Some((handle, caps.len())),
                    NetEvent::Alert { message } => panic!("alert: {message}"),
                    _ => None,
                })
                .collect::<Vec<_>>()
        };

        // EstablishAgentCommunication: the neighbour's seed, its first answer
        let previous_read = Arc::downgrade(&session.inventory_folder_scope);
        session.set_seed(neighbour_addr, seed.clone());
        assert!(session.sims[&neighbour_addr].caps_requested);
        session.on_caps(neighbour_addr, &seed, Ok(child.clone()));
        assert_eq!(caps_events(&received), [(20, 2)]);
        assert_eq!(
            previous_read.strong_count(),
            1,
            "a neighbour's seed does not invalidate the main region"
        );

        // the crossing gives the same seed: its capabilities stay meanwhile
        session.switch_region(
            20,
            Some(Ipv4Addr::LOCALHOST),
            neighbour_addr.port(),
            seed.clone(),
            (256, 256),
            false,
        );
        assert_eq!(session.main, Some(neighbour_addr));
        assert_eq!(previous_read.strong_count(), 0, "the old region's folder read expired");
        let destination = session.sims[&neighbour_addr].bake_destination;
        assert!(
            received
                .try_iter()
                .any(|(_, ev)| matches!(ev, NetEvent::BakeDestination { destination: d, .. } if d == destination))
        );
        // asked again once CompleteAgentMovement has gone to the region
        assert!(session.sims[&neighbour_addr].caps_again_task.is_none());
        session.tick();
        assert!(session.sims[&neighbour_addr].caps_again_task.is_some());
        assert_eq!(session.main_cap("ViewerAsset").as_deref(), Some("http://127.0.0.1:9/ViewerAsset"));
        assert_eq!(session.main_cap("InventoryAPIv3"), None);
        // the seed has not answered: no reason to think the grid lacks AIS
        assert_eq!(session.fetch_without_ais(), None);

        // the second answer grants more: it takes the place of the first;
        // a smaller or failed one afterwards changes nothing
        session.on_caps(neighbour_addr, &seed, Ok(agent.clone()));
        assert_eq!(
            session.sims[&neighbour_addr].bake_destination, destination,
            "same seed with more capabilities"
        );
        assert!(session.main_cap("InventoryAPIv3").is_some());
        assert_eq!(session.fetch_without_ais(), None);
        session.on_caps(neighbour_addr, &seed, Ok(child));
        session.on_caps(neighbour_addr, &seed, Err("status 503".into()));
        assert_eq!(session.sims[&neighbour_addr].caps.len(), 4);
        assert_eq!(caps_events(&received), [(20, 4)]);

        // a new seed drops them until its own answer comes; the answer to
        // the old seed still on its way is ignored
        let active_read = Arc::downgrade(&session.inventory_folder_scope);
        let new_seed = "http://127.0.0.1:9/new-seed".to_owned();
        session.set_seed(neighbour_addr, new_seed.clone());
        assert_ne!(session.sims[&neighbour_addr].bake_destination, destination);
        assert_eq!(
            active_read.strong_count(),
            0,
            "replacing the active seed invalidates its folder reads"
        );
        assert!(session.sims[&neighbour_addr].caps.is_empty());
        assert!(session.sims[&neighbour_addr].caps_again_task.is_none());
        session.on_caps(neighbour_addr, &seed, Ok(agent.clone()));
        assert!(session.sims[&neighbour_addr].caps.is_empty());
        session.on_caps(neighbour_addr, &new_seed, Ok(agent));
        assert!(session.main_cap("InventoryAPIv3").is_some());
        assert_eq!(session.fetch_without_ais(), None);
        assert_eq!(caps_events(&received), [(20, 4)]);
    }

    /// A seed sent once without its scheme (EstablishAgentCommunication)
    /// and once with it (the crossing) is the same seed: its capabilities
    /// stay and it is asked again, as in #750.
    #[tokio::test]
    async fn a_seed_with_and_without_its_scheme_is_the_same_seed() {
        let sock = Arc::new(UdpSocket::bind("127.0.0.1:0").await.expect("viewer socket"));
        let main_addr: SocketAddr = "127.0.0.1:13011".parse().expect("address");
        let neighbour_addr: SocketAddr = "127.0.0.1:13012".parse().expect("address");
        let (events, _received) = crossbeam_channel::unbounded();
        let sh = shared(crate::EventSender(events));
        let mut session = two_regions(&sh, sock, main_addr, neighbour_addr);
        let seed = "http://127.0.0.1:9/neighbour-seed";
        let caps = HashMap::from([("ViewerAsset".to_owned(), "http://127.0.0.1:9/ViewerAsset".to_owned())]);

        session.set_seed(neighbour_addr, "127.0.0.1:9/neighbour-seed".to_owned());
        assert_eq!(session.sims[&neighbour_addr].seed.as_deref(), Some(seed));
        // the answer carries the stored spelling: it is not taken for a stale one
        session.on_caps(neighbour_addr, seed, Ok(caps));
        assert_eq!(session.sims[&neighbour_addr].caps.len(), 1);

        session.switch_region(
            20,
            Some(Ipv4Addr::LOCALHOST),
            neighbour_addr.port(),
            seed.to_owned(),
            (256, 256),
            false,
        );
        assert_eq!(session.main, Some(neighbour_addr));
        assert_eq!(session.sims[&neighbour_addr].caps.len(), 1);
        // (the request waits for CompleteAgentMovement, sent by the tick)
        assert!(session.sims[&neighbour_addr].seed_after_cam);
        session.tick();
        assert!(session.sims[&neighbour_addr].caps_again_task.is_some());
    }

    /// process_crossed_region and process_teleport_finish (Second Life
    /// viewer, indra/newview/llviewermessage.cpp) send CompleteAgentMovement
    /// to the region, then set its seed: nothing is asked of it before, a
    /// seed it gave as a neighbour (the crossing) like a new one (the
    /// teleport). A seed outside a region change is asked at once.
    #[tokio::test]
    async fn a_region_change_asks_the_seed_once_complete_agent_movement_has_gone() {
        let sock = Arc::new(UdpSocket::bind("127.0.0.1:0").await.expect("viewer socket"));
        let main = UdpSocket::bind("127.0.0.1:0").await.expect("simulator");
        let neighbour = UdpSocket::bind("127.0.0.1:0").await.expect("neighbour simulator");
        let main_addr = main.local_addr().expect("simulator address");
        let neighbour_addr = neighbour.local_addr().expect("neighbour address");
        let (events, _received) = crossbeam_channel::unbounded();
        let sh = shared(crate::EventSender(events));
        let mut session = two_regions(&sh, sock.clone(), main_addr, neighbour_addr);
        sock.writable().await.expect("socket ready");

        // EstablishAgentCommunication: the neighbour's seed (`region_change`'s)
        let seed = "http://127.0.0.1:9/seed".to_owned();
        session.set_seed(neighbour_addr, seed.clone());
        assert!(session.sims[&neighbour_addr].caps_requested);
        let caps = HashMap::from([("ViewerAsset".to_owned(), "http://127.0.0.1:9/ViewerAsset".to_owned())]);
        session.on_caps(neighbour_addr, &seed, Ok(caps));

        // the crossing repeats it: asked again after CompleteAgentMovement
        session.on_eq_event(region_change(main_addr, "CrossedRegion", "RegionData", neighbour_addr, 20));
        assert_eq!(session.main, Some(neighbour_addr));
        let sim = &session.sims[&neighbour_addr];
        assert!(sim.pending_cam && sim.seed_after_cam);
        assert!(sim.caps_again_task.is_none());
        let got = messages_at(&neighbour).await;
        assert!(!got.contains(&"CompleteAgentMovement"), "{got:?}");
        session.tick();
        let got = messages_at(&neighbour).await;
        assert!(got.contains(&"CompleteAgentMovement"), "{got:?}");
        let sim = &session.sims[&neighbour_addr];
        assert!(!sim.pending_cam && !sim.seed_after_cam);
        assert!(sim.caps_again_task.is_some());

        // a teleport with a seed the region never gave: its first request
        // waits the same way
        session.on_eq_event(region_change(neighbour_addr, "TeleportFinish", "Info", main_addr, 10));
        assert_eq!(session.main, Some(main_addr));
        let sim = &session.sims[&main_addr];
        assert_eq!(sim.seed.as_deref(), Some(seed.as_str()));
        assert!(sim.seed_after_cam && !sim.caps_requested);
        session.tick();
        let got = messages_at(&main).await;
        assert!(got.contains(&"CompleteAgentMovement"), "{got:?}");
        let sim = &session.sims[&main_addr];
        assert!(sim.caps_requested && !sim.seed_after_cam);
    }

    /// LLAgentLanguage::update: the language goes to the region once a
    /// session, when the arrival is confirmed and the capabilities are known
    /// (llstartup.cpp, STATE_INVENTORY_SEND). A region change posts nothing.
    /// A language or privacy change posts again, after the arrival when it
    /// is made during a region change, and a post the region refused is
    /// tried again at the next arrival.
    #[tokio::test]
    async fn the_agent_language_is_posted_at_login_and_on_a_change_not_at_each_region() {
        /// The next post to the language capability, answered with `status`.
        async fn language_post(server: &tokio::net::TcpListener, status: &str) {
            use tokio::io::{AsyncReadExt, AsyncWriteExt};
            let (mut stream, _) = tokio::time::timeout(Duration::from_secs(5), server.accept())
                .await
                .expect("a language post")
                .expect("connection");
            let mut request = vec![0; 4096];
            let size = tokio::time::timeout(Duration::from_secs(5), stream.read(&mut request))
                .await
                .expect("request")
                .expect("request read");
            assert!(String::from_utf8_lossy(&request[..size]).starts_with("POST /language "));
            stream
                .write_all(format!("HTTP/1.1 {status}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").as_bytes())
                .await
                .expect("answer");
            crate::test_http::finish(stream);
        }
        async fn no_post(server: &tokio::net::TcpListener, why: &str) {
            assert!(
                tokio::time::timeout(Duration::from_millis(200), server.accept()).await.is_err(),
                "{why}"
            );
        }
        /// AgentMovementComplete from `from`.
        fn arrival(session: &mut Session<'_>, from: SocketAddr, sequence: u32) {
            let mut complete = AgentMovementComplete::default();
            complete.data.region_handle = session.sims[&from].handle;
            let mut bytes = Vec::new();
            aurora_msg::build_packet(&complete, sequence, true, false, &[], &mut bytes);
            session.dispatch(from, &parse_packet(&bytes).expect("packet")).expect("dispatch");
        }

        let sock = Arc::new(UdpSocket::bind("127.0.0.1:0").await.expect("viewer socket"));
        let main: SocketAddr = "127.0.0.1:13001".parse().expect("address");
        let neighbour: SocketAddr = "127.0.0.1:13002".parse().expect("address");
        let (events, _received) = crossbeam_channel::unbounded();
        let sh = shared(crate::EventSender(events));
        let mut session = two_regions(&sh, sock.clone(), main, neighbour);
        sock.writable().await.expect("socket ready");
        let server = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("server");
        let caps = HashMap::from([(
            "UpdateAgentLanguage".to_owned(),
            format!("http://{}/language", server.local_addr().expect("server address")),
        )]);
        // (the seed of `region_change`'s events: the regions keep their capabilities)
        let seed = "http://127.0.0.1:9/seed".to_owned();
        let posted = session.language_posted.clone();

        // login: the capabilities first, nothing before the arrival is confirmed
        session.set_seed(main, seed.clone());
        session.on_caps(main, &seed, Ok(caps.clone()));
        no_post(&server, "not before AgentMovementComplete").await;
        assert!(!posted.load(Ordering::Relaxed));
        arrival(&mut session, main, 1);
        language_post(&server, "200 OK").await;
        assert!(posted.load(Ordering::Relaxed));

        // a crossing into a neighbour whose capabilities are known: nothing
        session.set_seed(neighbour, seed.clone());
        session.on_caps(neighbour, &seed, Ok(caps.clone()));
        session.on_eq_event(region_change(main, "CrossedRegion", "RegionData", neighbour, 20));
        assert_eq!(session.main, Some(neighbour));
        session.tick();
        arrival(&mut session, neighbour, 2);
        no_post(&server, "the simulator hands the language to the next region").await;

        // changed during a teleport: posted once the arrival is confirmed
        session.on_eq_event(region_change(neighbour, "TeleportFinish", "Info", main, 10));
        assert_eq!(session.main, Some(main));
        session.on_command(NetCommand::UpdateAgentLanguage);
        no_post(&server, "not before AgentMovementComplete").await;
        session.tick();
        arrival(&mut session, main, 3);
        // refused: the next arrival tries again
        language_post(&server, "403 Forbidden").await;
        tokio::time::timeout(Duration::from_secs(5), async {
            while posted.load(Ordering::Relaxed) {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("the refusal is taken");
        session.on_eq_event(region_change(main, "CrossedRegion", "RegionData", neighbour, 20));
        session.tick();
        arrival(&mut session, neighbour, 4);
        language_post(&server, "200 OK").await;

        // a change with the agent in its region: posted at once
        session.on_command(NetCommand::UpdateAgentLanguage);
        language_post(&server, "200 OK").await;
        assert!(posted.load(Ordering::Relaxed));
    }

    /// #5740: on Second Life a region entered while it still answers its
    /// seed as to a neighbour has the fetch service and no inventory API.
    /// That is no grid without AIS: nothing is edited over the circuit
    /// (the grid answers a LinkInventoryItem with "Cannot create requested
    /// inventory."), and the seed is asked again once the region has
    /// confirmed the arrival. Another grid keeps its circuit path.
    #[tokio::test]
    async fn on_second_life_a_region_without_the_inventory_api_is_asked_again() {
        let caps = |names: &[&str]| -> HashMap<String, String> {
            names.iter().map(|n| (n.to_string(), format!("http://127.0.0.1:9/{n}"))).collect()
        };
        // what the grid grants to a neighbour, and to the agent's region
        let child = caps(&["GetTexture", "FetchInventory2", "FetchInventoryDescendents2"]); // gitleaks:allow -- public capability names
        let agent = caps(&["GetTexture", "FetchInventory2", "FetchInventoryDescendents2", "InventoryAPIv3"]); // gitleaks:allow -- public capability names
        let seed = "http://127.0.0.1:9/neighbour-seed".to_owned();
        let later = |seconds: u64| Instant::now() + Duration::from_secs(seconds);

        for second_life in [true, false] {
            let sock = Arc::new(UdpSocket::bind("127.0.0.1:0").await.expect("viewer socket"));
            let main_addr: SocketAddr = "127.0.0.1:13021".parse().expect("address");
            let neighbour_addr: SocketAddr = "127.0.0.1:13022".parse().expect("address");
            let (events, received) = crossbeam_channel::unbounded();
            let sh = shared(crate::EventSender(events));
            let mut session = two_regions(&sh, sock, main_addr, neighbour_addr);
            session.second_life = second_life;

            // a neighbour without the inventory API is as it should be
            session.set_seed(neighbour_addr, seed.clone());
            session.on_caps(neighbour_addr, &seed, Ok(child.clone()));
            assert!(session.sims[&neighbour_addr].inventory_api_retry_at.is_none());

            // the crossing: the seed asked again is answered as before
            session.switch_region(
                20,
                Some(Ipv4Addr::LOCALHOST),
                neighbour_addr.port(),
                seed.clone(),
                (256, 256),
                false,
            );
            session.tick();
            seed_answered(&mut session, neighbour_addr, &seed, child.clone()).await;
            assert!(session.main_cap("FetchInventoryDescendents2").is_some());
            assert_eq!(session.main_cap("InventoryAPIv3"), None);

            if !second_life {
                // OpenSim: the fetch service alone is a grid without AIS
                assert!(session.fetch_without_ais().is_some());
                assert!(session.sims[&neighbour_addr].inventory_api_retry_at.is_none());
                session.agent_moved = true;
                session.retry_inventory_api(later(60));
                assert_eq!(session.sims[&neighbour_addr].inventory_api_retries, 0);
                continue;
            }

            // a link waits for AIS instead of going over the circuit
            assert_eq!(session.fetch_without_ais(), None);
            let cof = Uuid::from_u128(3);
            session.on_command(NetCommand::EditInventory {
                request: Uuid::from_u128(7),
                change: crate::inventory::operations::Mutation {
                    operations: vec![crate::inventory::operations::Operation::Links {
                        parent: cof,
                        links: Vec::new(),
                    }],
                    refresh: vec![cof],
                    ..Default::default()
                },
            });
            let refused = received.try_iter().find_map(|(_, event)| match event {
                NetEvent::InventoryEdited { result, .. } => Some(result.err()),
                _ => None,
            });
            assert_eq!(
                refused,
                Some(Some(
                    aurora_i18n::tr!("session-the-inventory-server-is-not-available-yet").to_string()
                ))
            );

            // asked again, but not before the region has confirmed the arrival
            assert!(session.sims[&neighbour_addr].inventory_api_retry_at.is_some());
            session.retry_inventory_api(later(60));
            assert_eq!(session.sims[&neighbour_addr].inventory_api_retries, 0);
            session.agent_moved = true;
            session.retry_inventory_api(Instant::now());
            let sim = &session.sims[&neighbour_addr];
            assert_eq!(sim.inventory_api_retries, 1);
            assert!(sim.inventory_api_retry_at.is_none());

            // that answer has the inventory API: nothing more is asked
            seed_answered(&mut session, neighbour_addr, &seed, agent.clone()).await;
            assert!(session.main_cap("InventoryAPIv3").is_some());
            assert!(session.sims[&neighbour_addr].inventory_api_retry_at.is_none());
            session.retry_inventory_api(later(60));
            assert_eq!(session.sims[&neighbour_addr].inventory_api_retries, 1);
        }
    }

    /// A region that keeps answering without the inventory API is asked a
    /// few more times, further and further apart, then left alone; the next
    /// time the agent enters it the count starts again.
    #[tokio::test]
    async fn the_seed_of_a_region_without_the_inventory_api_is_asked_a_few_times_only() {
        let sock = Arc::new(UdpSocket::bind("127.0.0.1:0").await.expect("viewer socket"));
        let main_addr: SocketAddr = "127.0.0.1:13031".parse().expect("address");
        let neighbour_addr: SocketAddr = "127.0.0.1:13032".parse().expect("address");
        let (events, _received) = crossbeam_channel::unbounded();
        let sh = shared(crate::EventSender(events));
        let mut session = two_regions(&sh, sock, main_addr, neighbour_addr);
        session.second_life = true;
        let seed = "http://127.0.0.1:9/neighbour-seed".to_owned();
        let child = HashMap::from([(
            "FetchInventoryDescendents2".to_owned(), // gitleaks:allow -- public capability name
            "http://127.0.0.1:9/fetch".to_owned(),
        )]);
        let later = |seconds: u64| Instant::now() + Duration::from_secs(seconds);
        let retries = |session: &Session<'_>| session.sims[&neighbour_addr].inventory_api_retries;

        session.set_seed(neighbour_addr, seed.clone());
        session.on_caps(neighbour_addr, &seed, Ok(child.clone()));
        let enter = |session: &mut Session<'_>| {
            session.switch_region(
                20,
                Some(Ipv4Addr::LOCALHOST),
                neighbour_addr.port(),
                seed.clone(),
                (256, 256),
                false,
            );
            session.tick();
            session.agent_moved = true;
        };
        enter(&mut session);

        // at once, then 2 s and 5 s after the answers that follow
        seed_answered(&mut session, neighbour_addr, &seed, child.clone()).await;
        session.retry_inventory_api(Instant::now());
        assert_eq!(retries(&session), 1);
        seed_answered(&mut session, neighbour_addr, &seed, child.clone()).await;
        session.retry_inventory_api(Instant::now());
        assert_eq!(retries(&session), 1);
        session.retry_inventory_api(later(3));
        assert_eq!(retries(&session), 2);
        seed_answered(&mut session, neighbour_addr, &seed, child.clone()).await;
        session.retry_inventory_api(later(3));
        assert_eq!(retries(&session), 2);
        session.retry_inventory_api(later(6));
        assert_eq!(retries(&session), INVENTORY_API_RETRIES.len());

        // no more after the last
        seed_answered(&mut session, neighbour_addr, &seed, child.clone()).await;
        assert!(session.sims[&neighbour_addr].inventory_api_retry_at.is_none());
        session.retry_inventory_api(later(60));
        assert_eq!(retries(&session), INVENTORY_API_RETRIES.len());

        // a request still out decides: none is added beside it
        enter(&mut session);
        assert_eq!(retries(&session), 0);
        session.on_caps(neighbour_addr, &seed, Ok(child.clone()));
        let sim = session.sims.get_mut(&neighbour_addr).expect("simulator");
        if let Some(out) = sim.caps_again_task.replace(tokio::spawn(std::future::pending())) {
            out.abort();
        }
        session.retry_inventory_api(later(60));
        assert_eq!(retries(&session), 0);
        seed_answered(&mut session, neighbour_addr, &seed, child).await;
        session.retry_inventory_api(later(60));
        assert_eq!(retries(&session), 1);
    }

    /// The seed request that was out for `addr` has ended, with this answer.
    async fn seed_answered(session: &mut Session<'_>, addr: SocketAddr, seed: &str, caps: HashMap<String, String>) {
        let ended = finished_task().await;
        if let Some(out) = session.sims.get_mut(&addr).expect("simulator").caps_again_task.replace(ended) {
            out.abort();
        }
        session.on_caps(addr, seed, Ok(caps));
    }

    #[test]
    fn the_new_capabilities_are_named_without_their_urls() {
        let caps = |names: &[&str]| -> HashMap<String, String> {
            names
                .iter()
                .map(|n| (n.to_string(), format!("https://sim.example/cap/{n}")))
                .collect()
        };
        let old = caps(&["GetTexture", "ViewerAsset"]);
        let new = caps(&["ViewerAsset", "GetTexture", "LibraryAPIv3", "InventoryAPIv3"]); // gitleaks:allow -- public capability names
        assert_eq!(new_capability_names(&old, &new), "InventoryAPIv3, LibraryAPIv3"); // gitleaks:allow -- public capability names
        assert_eq!(new_capability_names(&new, &old), "");
        // a name that is no capability name is counted, not written
        let mut odd = new.clone();
        odd.insert("two words\n".to_owned(), String::new());
        assert_eq!(new_capability_names(&new, &odd), "1 more");
        assert_eq!(new_capability_names(&old, &odd), "InventoryAPIv3, LibraryAPIv3 and 1 more"); // gitleaks:allow -- public capability names
        // a dozen at most
        let many: Vec<String> = (0..20).map(|n| format!("Cap{n:02}")).collect();
        let many = caps(&many.iter().map(String::as_str).collect::<Vec<_>>());
        let listed = new_capability_names(&HashMap::new(), &many);
        assert!(
            listed.starts_with("Cap00, Cap01, ") && listed.ends_with("Cap11 and 8 more"),
            "{listed}"
        );
    }

    /// The names of the messages a simulator has received so far.
    async fn messages_at(sim: &UdpSocket) -> Vec<&'static str> {
        let mut names = Vec::new();
        let mut bytes = [0; 1500];
        while let Ok(Ok((size, _))) = tokio::time::timeout(Duration::from_millis(200), sim.recv_from(&mut bytes)).await {
            let packet = parse_packet(&bytes[..size]).expect("packet");
            if packet.id == UseCircuitCode::ID {
                let m: UseCircuitCode = packet.decode().expect("UseCircuitCode");
                assert!(packet.reliable());
                assert_eq!(m.circuit_code.id, Uuid::from_u128(1));
                assert_eq!(m.circuit_code.session_id, Uuid::from_u128(2));
                names.push("UseCircuitCode");
            } else if packet.id == CompleteAgentMovement::ID {
                names.push("CompleteAgentMovement");
            } else {
                names.push("other");
            }
        }
        names
    }

    fn region_change(sim: SocketAddr, message: &str, block: &str, to: SocketAddr, handle: u64) -> EqEvent {
        // the agent and session of `two_regions`' login
        region_change_as(sim, message, block, to, handle, Uuid::from_u128(1), Uuid::from_u128(2))
    }

    fn region_change_as(sim: SocketAddr, message: &str, block: &str, to: SocketAddr, handle: u64, agent: Uuid, session: Uuid) -> EqEvent {
        let SocketAddr::V4(to) = to else {
            panic!("an IPv4 simulator");
        };
        let handle_key = if message == "EnableSimulator" { "Handle" } else { "RegionHandle" };
        let (ip_key, port_key) = if message == "EnableSimulator" {
            ("IP", "Port")
        } else {
            ("SimIP", "SimPort")
        };
        EqEvent {
            sim,
            message: message.into(),
            body: aurora_llsd::llsd_map! {
                block => Llsd::Array(vec![aurora_llsd::llsd_map! {
                    handle_key => Llsd::Binary(handle.to_be_bytes().to_vec()),
                    ip_key => Llsd::Binary(to.ip().octets().to_vec()),
                    port_key => i32::from(to.port()),
                    "SeedCapability" => "http://127.0.0.1:9/seed",
                    "TeleportFlags" => 0x2010,
                    "AgentID" => agent
                }]),
                "AgentData" => Llsd::Array(vec![aurora_llsd::llsd_map! {
                    "AgentID" => agent,
                    "SessionID" => session
                }])
            },
        }
    }

    /// process_teleport_finish and process_crossed_region
    /// (indra/newview/llviewermessage.cpp) act only on our own agent's ids.
    #[tokio::test]
    async fn a_region_change_for_another_agent_or_session_is_ignored() {
        let sock = Arc::new(UdpSocket::bind("127.0.0.1:0").await.expect("viewer socket"));
        let main = UdpSocket::bind("127.0.0.1:0").await.expect("simulator");
        let neighbour = UdpSocket::bind("127.0.0.1:0").await.expect("neighbour simulator");
        let main_addr = main.local_addr().expect("simulator address");
        let neighbour_addr = neighbour.local_addr().expect("neighbour address");
        let (events, _received) = crossbeam_channel::unbounded();
        let sh = shared(crate::EventSender(events));
        let mut session = two_regions(&sh, sock, main_addr, neighbour_addr);

        let (us, our_session, other) = (Uuid::from_u128(1), Uuid::from_u128(2), Uuid::from_u128(9));
        session.on_eq_event(region_change_as(
            main_addr,
            "TeleportFinish",
            "Info",
            neighbour_addr,
            20,
            other,
            our_session,
        ));
        assert_eq!(session.main, Some(main_addr));
        session.on_eq_event(region_change_as(
            main_addr,
            "CrossedRegion",
            "RegionData",
            neighbour_addr,
            20,
            us,
            other,
        ));
        assert_eq!(session.main, Some(main_addr));
        session.on_eq_event(region_change_as(
            main_addr,
            "CrossedRegion",
            "RegionData",
            neighbour_addr,
            20,
            Uuid::nil(),
            Uuid::nil(),
        ));
        assert_eq!(session.main, Some(main_addr));

        session.on_eq_event(region_change(main_addr, "CrossedRegion", "RegionData", neighbour_addr, 20));
        assert_eq!(session.main, Some(neighbour_addr));
    }

    /// apply_udp_blacklist (indra/newview/llstartup.cpp): names separated
    /// by commas; LLMessageSystem::banUdpMessage skips unknown names.
    #[test]
    fn the_login_udp_list_is_read_by_name() {
        let banned = udp_banned("ChatFromSimulator, NoSuchMessage,,ImprovedInstantMessage,ObjectScale");
        // ObjectScale is Deprecated in the template: LLMessageTemplate::banUdp leaves it
        assert_eq!(banned.len(), 2);
        assert!(banned.contains(&ChatFromSimulator::ID));
        assert!(banned.contains(&ImprovedInstantMessage::ID));
        assert!(udp_banned("").is_empty());
    }

    /// LLTemplateMessageReader::validateMessage: a message the login reply
    /// bans from UDP is neither read nor acked when it comes that way.
    #[tokio::test]
    async fn a_message_banned_from_udp_is_ignored_when_it_comes_by_udp() {
        let sock = Arc::new(UdpSocket::bind("127.0.0.1:0").await.expect("viewer socket"));
        let main = UdpSocket::bind("127.0.0.1:0").await.expect("simulator");
        let neighbour = UdpSocket::bind("127.0.0.1:0").await.expect("neighbour simulator");
        let main_addr = main.local_addr().expect("simulator address");
        let neighbour_addr = neighbour.local_addr().expect("neighbour address");
        let (events, received) = crossbeam_channel::unbounded();
        let sh = shared(crate::EventSender(events));
        let mut session = two_regions(&sh, sock, main_addr, neighbour_addr);
        let mut chat = ChatFromSimulator::default();
        chat.chat_data.chat_type = 1;
        chat.chat_data.audible = 1;
        chat.chat_data.message = b"hello\0".to_vec();
        let mut bytes = Vec::new();

        let acks = |session: &Session<'_>| session.sims[&main_addr].circuit.pending_ack_count();
        assert_eq!(acks(&session), 0);

        // named by the login reply: not read, not acked, and its resend neither
        session.udp_banned = udp_banned("ChatFromSimulator");
        aurora_msg::build_packet(&chat, 1, true, false, &[], &mut bytes);
        session.on_datagram(&bytes, main_addr);
        bytes.clear();
        aurora_msg::build_packet(&chat, 1, true, true, &[], &mut bytes);
        session.on_datagram(&bytes, main_addr);
        assert!(received.try_iter().next().is_none());
        assert_eq!(acks(&session), 0);

        // marked UDPBlackListed in the template: the same, with no login list
        session.udp_banned.clear();
        let finish = TeleportFinish::default();
        bytes.clear();
        aurora_msg::build_packet(&finish, 2, true, false, &[], &mut bytes);
        session.on_datagram(&bytes, main_addr);
        assert_eq!(session.main, Some(main_addr));
        assert_eq!(acks(&session), 0);

        // allowed: read and acked
        bytes.clear();
        aurora_msg::build_packet(&chat, 3, true, false, &[], &mut bytes);
        session.on_datagram(&bytes, main_addr);
        assert!(received.try_iter().next().is_some());
        assert_eq!(acks(&session), 1);
    }

    /// #5949: the balance and group requests go out once, at the login
    /// arrival, as the Second Life viewer's STATE_INVENTORY_SEND; a teleport
    /// or crossing sends none of them, nor AgentFOV. The economy data is asked
    /// only off Second Life (Firestorm), and only at login.
    #[tokio::test]
    async fn the_login_requests_go_out_at_the_first_arrival_only() {
        // the ids of the messages that reach a simulator within a short wait
        async fn sent_to(sim: &UdpSocket) -> Vec<aurora_msg::MsgId> {
            let mut ids = Vec::new();
            let mut datagram = [0; 1500];
            while let Ok(Ok((size, _))) = tokio::time::timeout(Duration::from_millis(200), sim.recv_from(&mut datagram)).await {
                ids.push(parse_packet(&datagram[..size]).expect("datagram").id);
            }
            ids
        }
        let login_requests = [
            MoneyBalanceRequest::ID,
            AgentDataUpdateRequest::ID,
            EconomyDataRequest::ID,
            AgentFOV::ID,
        ];
        let count = |ids: &[aurora_msg::MsgId], id: aurora_msg::MsgId| ids.iter().filter(|&&sent| sent == id).count();
        for second_life in [true, false] {
            let sock = Arc::new(UdpSocket::bind("127.0.0.1:0").await.expect("viewer socket"));
            let main = UdpSocket::bind("127.0.0.1:0").await.expect("simulator");
            let neighbour = UdpSocket::bind("127.0.0.1:0").await.expect("neighbour simulator");
            let main_addr = main.local_addr().expect("simulator address");
            let neighbour_addr = neighbour.local_addr().expect("neighbour address");
            sock.writable().await.expect("socket ready");
            let (events, _received) = crossbeam_channel::unbounded();
            let sh = shared(crate::EventSender(events));
            let mut session = two_regions(&sh, sock, main_addr, neighbour_addr);
            session.second_life = second_life;
            let mut bytes = Vec::new();
            let mut arrive = |session: &mut Session<'_>, from: SocketAddr, handle: u64, sequence: u32| {
                let mut arrival = AgentMovementComplete::default();
                arrival.agent_data.agent_id = session.agent_id();
                arrival.agent_data.session_id = session.session_id();
                arrival.data.region_handle = handle;
                bytes.clear();
                aurora_msg::build_packet(&arrival, sequence, true, false, &[], &mut bytes);
                session.on_datagram(&bytes, from);
            };

            // the login arrival: balance and groups, the economy off Second Life
            arrive(&mut session, main_addr, 10, 1);
            let login = sent_to(&main).await;
            assert_eq!(count(&login, MoneyBalanceRequest::ID), 1, "second_life {second_life}");
            assert_eq!(count(&login, AgentDataUpdateRequest::ID), 1, "second_life {second_life}");
            assert_eq!(
                count(&login, EconomyDataRequest::ID),
                usize::from(!second_life),
                "second_life {second_life}"
            );
            assert_eq!(count(&login, AgentFOV::ID), 0, "second_life {second_life}");

            // a crossing, then a return to the first region: none of them
            session.set_main(neighbour_addr, String::new());
            arrive(&mut session, neighbour_addr, 20, 1);
            session.set_main(main_addr, String::new());
            arrive(&mut session, main_addr, 10, 2);
            let later = [sent_to(&neighbour).await, sent_to(&main).await].concat();
            for id in login_requests {
                assert_eq!(count(&later, id), 0, "{id:?} after a crossing, second_life {second_life}");
            }
        }
    }

    /// process_teleport_finish sends UseCircuitCode to the destination
    /// before CompleteAgentMovement even when LLWorld::addRegion already
    /// knew the region, and process_enable_simulator sends it at every
    /// EnableSimulator; process_crossed_region sends CompleteAgentMovement
    /// alone.
    #[tokio::test]
    async fn an_open_circuit_gets_use_circuit_code_again_at_a_teleport_and_at_enable_simulator() {
        let sock = Arc::new(UdpSocket::bind("127.0.0.1:0").await.expect("viewer socket"));
        let main = UdpSocket::bind("127.0.0.1:0").await.expect("simulator");
        let neighbour = UdpSocket::bind("127.0.0.1:0").await.expect("neighbour simulator");
        let main_addr = main.local_addr().expect("simulator address");
        let neighbour_addr = neighbour.local_addr().expect("neighbour address");
        let (events, _received) = crossbeam_channel::unbounded();
        let sh = shared(crate::EventSender(events));
        let mut session = two_regions(&sh, sock.clone(), main_addr, neighbour_addr);
        sock.writable().await.expect("socket ready");
        assert_eq!(session.main, Some(main_addr));

        // a teleport to the neighbour: UseCircuitCode again, then
        // CompleteAgentMovement at the next tick (nothing waits for an ack)
        session.on_eq_event(region_change(main_addr, "TeleportFinish", "Info", neighbour_addr, 20));
        assert_eq!(session.main, Some(neighbour_addr));
        session.tick();
        let got = messages_at(&neighbour).await;
        assert_eq!(got.iter().filter(|n| **n == "UseCircuitCode").count(), 1, "{got:?}");
        let ucc = got.iter().position(|n| *n == "UseCircuitCode").expect("UseCircuitCode");
        let cam = got
            .iter()
            .position(|n| *n == "CompleteAgentMovement")
            .expect("CompleteAgentMovement");
        assert!(ucc < cam, "{got:?}");

        // the destination announces the region left: it is told again
        assert!(!messages_at(&main).await.contains(&"UseCircuitCode"));
        session.on_eq_event(region_change(neighbour_addr, "EnableSimulator", "SimulatorInfo", main_addr, 10));
        assert_eq!(messages_at(&main).await, ["UseCircuitCode"]);
        assert_eq!(session.sims.len(), 2);

        // walking back: CompleteAgentMovement alone
        session.on_eq_event(region_change(neighbour_addr, "CrossedRegion", "RegionData", main_addr, 10));
        assert_eq!(session.main, Some(main_addr));
        session.tick();
        let got = messages_at(&main).await;
        assert!(got.contains(&"CompleteAgentMovement"), "{got:?}");
        assert!(!got.contains(&"UseCircuitCode"), "{got:?}");
    }

    fn enable_simulator(sim: SocketAddr, to: SocketAddr, handle: u64, size: (u32, u32)) -> EqEvent {
        let SocketAddr::V4(to) = to else {
            panic!("an IPv4 simulator");
        };
        EqEvent {
            sim,
            message: "EnableSimulator".into(),
            body: aurora_llsd::llsd_map! {
                "SimulatorInfo" => Llsd::Array(vec![aurora_llsd::llsd_map! {
                    "Handle" => Llsd::Binary(handle.to_be_bytes().to_vec()),
                    "IP" => Llsd::Binary(to.ip().octets().to_vec()),
                    "Port" => i32::from(to.port()),
                    "RegionSizeX" => size.0,
                    "RegionSizeY" => size.1,
                }]),
            },
        }
    }

    /// EnableSimulator for a known address with another handle rewrites
    /// the entry's handle and size in place: the circuit stays, and
    /// UseCircuitCode is still resent.
    #[tokio::test]
    async fn enable_simulator_for_a_known_address_updates_its_handle_and_size() {
        let sock = Arc::new(UdpSocket::bind("127.0.0.1:0").await.expect("viewer socket"));
        let main = UdpSocket::bind("127.0.0.1:0").await.expect("simulator");
        let neighbour = UdpSocket::bind("127.0.0.1:0").await.expect("neighbour simulator");
        let main_addr = main.local_addr().expect("simulator address");
        let neighbour_addr = neighbour.local_addr().expect("neighbour address");
        let (events, received) = crossbeam_channel::unbounded();
        let sh = shared(crate::EventSender(events));
        let mut session = two_regions(&sh, sock.clone(), main_addr, neighbour_addr);
        // the neighbour's retained capabilities, a SimulatorFeatures request
        // still running for its old handle, and a 360° snapshot that covers
        // the new handle
        let caps: HashMap<String, String> = [("InterestList".to_string(), "http://127.0.0.1:9/interest".to_string())].into();
        let pending = tokio::spawn(std::future::pending::<()>());
        let old_features = pending.abort_handle();
        let old_gate = Arc::new(Mutex::new(true));
        {
            let sim = session.sims.get_mut(&neighbour_addr).expect("neighbour");
            sim.caps = Arc::new(caps);
            sim.features_task = Some(pending);
            sim.features_live = old_gate.clone();
        }
        session.interest_regions = vec![30];
        sock.writable().await.expect("socket ready");

        session.on_eq_event(enable_simulator(main_addr, neighbour_addr, 30, (512, 256)));

        let sim = &session.sims[&neighbour_addr];
        assert_eq!(sim.handle, 30, "the announced handle replaces the stale one");
        assert_eq!(sim.size, (512, 256));
        assert_eq!(sim.bake_destination.handle, 30, "bakes follow the new region identity");
        assert!(sim.features_task.is_none(), "no SimulatorFeatures capability to ask again");
        assert_eq!(sim.interest_list, InterestListMode::Capture360, "the new handle's mode is posted");
        assert_eq!(session.sim_for_handle(30), Some(neighbour_addr));
        assert_eq!(session.sim_for_handle(20), None);
        assert_eq!(session.sims.len(), 2, "no second circuit for the same host");
        assert_eq!(session.sims[&main_addr].handle, 10);
        let events: Vec<_> = received.try_iter().map(|(_, event)| event).collect();
        let retired = events
            .iter()
            .position(|event| matches!(event, NetEvent::RegionRemoved { handle: 20 }))
            .expect("the old region identity is retired");
        let republished = events
            .iter()
            .position(|event| matches!(event, NetEvent::Capabilities { handle: 30, caps } if caps.contains_key("InterestList")))
            .expect("the retained capabilities are published for the new handle");
        assert!(retired < republished, "{events:?}");
        tokio::task::yield_now().await;
        assert!(old_features.is_finished(), "the request for the old handle is cancelled");
        assert!(
            !*old_gate.lock(),
            "an answer already on its way for the old handle is not published"
        );
        assert_eq!(messages_at(&neighbour).await, ["UseCircuitCode"]);
    }

    /// EnableSimulator announcing another handle on the agent's own host
    /// leaves the agent's region as it is, as the Second Life viewer keeps
    /// gAgent's region: World keeps its main region (inventory writes need
    /// it), the bakes keep their destination, and UseCircuitCode is resent.
    #[tokio::test]
    async fn enable_simulator_for_the_main_region_keeps_the_agents_region() {
        let sock = Arc::new(UdpSocket::bind("127.0.0.1:0").await.expect("viewer socket"));
        let main = UdpSocket::bind("127.0.0.1:0").await.expect("simulator");
        let neighbour = UdpSocket::bind("127.0.0.1:0").await.expect("neighbour simulator");
        let main_addr = main.local_addr().expect("simulator address");
        let neighbour_addr = neighbour.local_addr().expect("neighbour address");
        let (events, received) = crossbeam_channel::unbounded();
        let sh = shared(crate::EventSender(events));
        let mut session = two_regions(&sh, sock.clone(), main_addr, neighbour_addr);
        sock.writable().await.expect("socket ready");
        let old_destination = session.sims[&main_addr].bake_destination;

        session.on_eq_event(enable_simulator(neighbour_addr, main_addr, 11, (512, 512)));

        let sim = &session.sims[&main_addr];
        assert_eq!(sim.handle, 10);
        assert_eq!(sim.size, (256, 256));
        assert_eq!(sim.bake_destination, old_destination);
        assert_eq!(session.main, Some(main_addr));
        assert_eq!(session.sim_for_handle(10), Some(main_addr));
        let events: Vec<_> = received.try_iter().map(|(_, event)| event).collect();
        assert!(
            !events
                .iter()
                .any(|event| matches!(event, NetEvent::RegionRemoved { .. } | NetEvent::BakeDestination { .. })),
            "the agent's region stays in World: {events:?}"
        );
        assert_eq!(messages_at(&main).await, ["UseCircuitCode"]);
    }

    /// The new handle of a known address closes another entry holding
    /// it, as add_sim does -- except the agent's own region, which is
    /// never closed this way.
    #[tokio::test]
    async fn enable_simulator_for_a_known_address_closes_the_old_holder_of_its_new_handle() {
        let sock = Arc::new(UdpSocket::bind("127.0.0.1:0").await.expect("viewer socket"));
        let main = UdpSocket::bind("127.0.0.1:0").await.expect("simulator");
        let neighbour = UdpSocket::bind("127.0.0.1:0").await.expect("neighbour simulator");
        let other = UdpSocket::bind("127.0.0.1:0").await.expect("another simulator");
        let main_addr = main.local_addr().expect("simulator address");
        let neighbour_addr = neighbour.local_addr().expect("neighbour address");
        let other_addr = other.local_addr().expect("another address");
        let (events, received) = crossbeam_channel::unbounded();
        let sh = shared(crate::EventSender(events));
        let mut session = two_regions(&sh, sock.clone(), main_addr, neighbour_addr);
        session.sims.insert(other_addr, Sim::new(other_addr, 30));
        sock.writable().await.expect("socket ready");

        session.on_eq_event(enable_simulator(main_addr, neighbour_addr, 30, (256, 256)));

        assert!(!session.sims.contains_key(&other_addr), "the old holder's circuit is closed");
        assert_eq!(session.sim_for_handle(30), Some(neighbour_addr));
        assert!(
            received
                .try_iter()
                .any(|(_, event)| matches!(event, NetEvent::RegionRemoved { handle: 30 })),
            "the old holder is announced as removed"
        );

        // announcing the agent's own handle on the neighbour keeps the
        // main region, as add_sim keeps it
        // (with capabilities of its own, which must not replace the agent's
        // region's in World)
        session.sims.get_mut(&neighbour_addr).expect("neighbour").caps =
            Arc::new([("SimulatorFeatures".to_string(), "http://127.0.0.1:9/features".to_string())].into());
        received.try_iter().for_each(drop);
        session.on_eq_event(enable_simulator(main_addr, neighbour_addr, 10, (256, 256)));
        assert!(session.sims.contains_key(&main_addr));
        assert_eq!(session.main, Some(main_addr));
        assert_eq!(session.sims[&neighbour_addr].handle, 10);
        assert_eq!(
            session.sim_for_handle(10),
            Some(main_addr),
            "the agent's circuit answers for its handle"
        );
        assert!(
            session.sims[&neighbour_addr].features_task.is_none(),
            "no features asked for the agent's handle"
        );
        let events: Vec<_> = received.try_iter().map(|(_, event)| event).collect();
        assert!(
            !events.iter().any(|event| matches!(event, NetEvent::Capabilities { .. })),
            "{events:?}"
        );
    }

    /// The agent's circuit answers for its handle whatever the map's order,
    /// when a retained neighbour shares it.
    /// After two handoffs on the same handle (A/10, then B/10, then the
    /// agent leaves for C/30), A and B are both neighbours holding handle
    /// 10. Closing A keeps the region in World, with B's capabilities; the
    /// region goes only with its last holder.
    #[tokio::test]
    async fn a_region_stays_while_another_circuit_holds_its_handle() {
        let sock = Arc::new(UdpSocket::bind("127.0.0.1:0").await.expect("viewer socket"));
        let c = UdpSocket::bind("127.0.0.1:0").await.expect("simulator C");
        let b = UdpSocket::bind("127.0.0.1:0").await.expect("simulator B");
        let a = UdpSocket::bind("127.0.0.1:0").await.expect("simulator A");
        let c_addr = c.local_addr().expect("address C");
        let b_addr = b.local_addr().expect("address B");
        let a_addr = a.local_addr().expect("address A");
        let (events, received) = crossbeam_channel::unbounded();
        let sh = shared(crate::EventSender(events));
        let mut session = two_regions(&sh, sock.clone(), c_addr, b_addr);
        session.sims.get_mut(&c_addr).expect("C").handle = 30;
        let b_caps: Arc<HashMap<String, String>> = Arc::new(
            [
                ("EventQueueGet".to_string(), "http://127.0.0.1:9/b".to_string()),
                ("SimulatorFeatures".to_string(), "http://127.0.0.1:9/b-features".to_string()),
            ]
            .into(),
        );
        {
            let sim = session.sims.get_mut(&b_addr).expect("B");
            sim.handle = 10;
            sim.caps = b_caps.clone();
        }
        session.sims.insert(a_addr, Sim::new(a_addr, 10));
        sock.writable().await.expect("socket ready");

        session.on_eq_event(enable_simulator(c_addr, b_addr, 10, (256, 256)));

        assert!(!session.sims.contains_key(&a_addr), "A's circuit is closed");
        assert_eq!(session.sim_for_handle(10), Some(b_addr));
        let events: Vec<_> = received.try_iter().map(|(_, event)| event).collect();
        assert!(
            !events.iter().any(|event| matches!(event, NetEvent::RegionRemoved { .. })),
            "B still holds region 10: {events:?}"
        );
        assert!(
            events
                .iter()
                .any(|event| matches!(event, NetEvent::Capabilities { handle: 10, caps } if Arc::ptr_eq(caps, &b_caps))),
            "World gets B's capabilities for the region: {events:?}"
        );
        assert!(
            session.sims[&b_addr].features_task.is_some(),
            "B's region features are asked again: World may have A's"
        );

        // B has no capabilities yet (its seed is still asked) and another
        // retained circuit published its own: closing that one leaves World
        // with B's, none, rather than the closed circuit's
        let d = UdpSocket::bind("127.0.0.1:0").await.expect("simulator D");
        let d_addr = d.local_addr().expect("address D");
        let mut d_sim = Sim::new(d_addr, 10);
        d_sim.caps = Arc::new([("EventQueueGet".to_string(), "http://127.0.0.1:9/d".to_string())].into());
        session.sims.insert(d_addr, d_sim);
        session.sims.get_mut(&b_addr).expect("B").caps = Arc::default();
        session.on_eq_event(enable_simulator(c_addr, b_addr, 10, (256, 256)));
        assert!(!session.sims.contains_key(&d_addr), "D's circuit is closed");
        let events: Vec<_> = received.try_iter().map(|(_, event)| event).collect();
        assert!(
            !events.iter().any(|event| matches!(event, NetEvent::RegionRemoved { .. })),
            "B still holds region 10: {events:?}"
        );
        assert!(
            events
                .iter()
                .any(|event| matches!(event, NetEvent::Capabilities { handle: 10, caps } if caps.is_empty())),
            "the closed circuit's capabilities are cleared: {events:?}"
        );

        session.remove_sim(b_addr);
        assert!(
            received
                .try_iter()
                .any(|(_, event)| matches!(event, NetEvent::RegionRemoved { handle: 10 })),
            "the last holder removes the region"
        );
    }

    /// A region announced on a new host closes every other retained circuit
    /// holding its handle, not only the first the map yields; the agent's
    /// region is still never closed this way.
    #[tokio::test]
    async fn a_new_host_closes_every_retained_holder_of_its_handle() {
        let sock = Arc::new(UdpSocket::bind("127.0.0.1:0").await.expect("viewer socket"));
        let c = UdpSocket::bind("127.0.0.1:0").await.expect("simulator C");
        let b = UdpSocket::bind("127.0.0.1:0").await.expect("simulator B");
        let a = UdpSocket::bind("127.0.0.1:0").await.expect("simulator A");
        let e = UdpSocket::bind("127.0.0.1:0").await.expect("simulator E");
        let (c_addr, b_addr) = (c.local_addr().expect("address C"), b.local_addr().expect("address B"));
        let (a_addr, e_addr) = (a.local_addr().expect("address A"), e.local_addr().expect("address E"));
        let (events, received) = crossbeam_channel::unbounded();
        let sh = shared(crate::EventSender(events));
        let mut session = two_regions(&sh, sock.clone(), c_addr, b_addr);
        session.sims.get_mut(&c_addr).expect("C").handle = 30;
        session.sims.get_mut(&b_addr).expect("B").handle = 10;
        session.sims.insert(a_addr, Sim::new(a_addr, 10));
        sock.writable().await.expect("socket ready");

        session.on_eq_event(enable_simulator(c_addr, e_addr, 10, (256, 256)));

        assert!(!session.sims.contains_key(&a_addr), "A's circuit is closed");
        assert!(!session.sims.contains_key(&b_addr), "B's circuit is closed");
        assert_eq!(session.sim_for_handle(10), Some(e_addr));
        assert_eq!(session.sims.len(), 2, "the agent's region and E");
        assert!(
            received
                .try_iter()
                .any(|(_, event)| matches!(event, NetEvent::RegionRemoved { handle: 10 })),
            "the old identity is retired with its last old holder"
        );

        // the agent's region keeps its circuit when another host announces
        // its handle
        session.on_eq_event(enable_simulator(c_addr, e_addr, 30, (256, 256)));
        assert!(session.sims.contains_key(&c_addr));
        assert_eq!(session.sim_for_handle(30), Some(c_addr));
    }

    /// An EnableSimulator its poller queued before the circuit closed is not
    /// applied: it can neither open a circuit nor move a neighbour.
    #[tokio::test]
    async fn enable_simulator_from_a_closed_circuit_is_ignored() {
        let sock = Arc::new(UdpSocket::bind("127.0.0.1:0").await.expect("viewer socket"));
        let main = UdpSocket::bind("127.0.0.1:0").await.expect("simulator");
        let neighbour = UdpSocket::bind("127.0.0.1:0").await.expect("neighbour simulator");
        let gone = UdpSocket::bind("127.0.0.1:0").await.expect("closed simulator");
        let other = UdpSocket::bind("127.0.0.1:0").await.expect("announced simulator");
        let main_addr = main.local_addr().expect("simulator address");
        let neighbour_addr = neighbour.local_addr().expect("neighbour address");
        let gone_addr = gone.local_addr().expect("closed address");
        let other_addr = other.local_addr().expect("announced address");
        let (events, received) = crossbeam_channel::unbounded();
        let sh = shared(crate::EventSender(events));
        let mut session = two_regions(&sh, sock.clone(), main_addr, neighbour_addr);
        sock.writable().await.expect("socket ready");

        session.on_eq_event(enable_simulator(gone_addr, neighbour_addr, 30, (256, 256)));
        session.on_eq_event(enable_simulator(gone_addr, other_addr, 40, (256, 256)));

        assert_eq!(session.sims[&neighbour_addr].handle, 20, "the neighbour keeps its region");
        assert!(!session.sims.contains_key(&other_addr), "no circuit opened");
        assert!(received.try_iter().next().is_none());
        assert!(messages_at(&neighbour).await.is_empty());
    }

    /// A retained neighbour holding the agent's region's handle does not ask
    /// SimulatorFeatures when its capabilities come: its answer would
    /// replace the agent's region's features in World.
    #[tokio::test]
    async fn a_neighbour_sharing_the_agents_handle_asks_no_features() {
        let sock = Arc::new(UdpSocket::bind("127.0.0.1:0").await.expect("viewer socket"));
        let main_addr: SocketAddr = "127.0.0.1:13020".parse().expect("address");
        let neighbour_addr: SocketAddr = "127.0.0.1:13021".parse().expect("address");
        let (events, _received) = crossbeam_channel::unbounded();
        let sh = shared(crate::EventSender(events));
        let mut session = two_regions(&sh, sock, main_addr, neighbour_addr);
        let seed = "http://127.0.0.1:9/seed".to_owned();
        {
            let sim = session.sims.get_mut(&neighbour_addr).expect("neighbour");
            sim.handle = 10;
            sim.seed = Some(seed.clone());
        }
        let caps = HashMap::from([("SimulatorFeatures".to_owned(), "http://127.0.0.1:9/features".to_owned())]);
        session.on_caps(neighbour_addr, &seed, Ok(caps.clone()));
        assert!(session.sims[&neighbour_addr].features_task.is_none());
        assert!(session.sims[&neighbour_addr].features_owed, "asked when it becomes main");

        // its own handle again: asked as usual
        let sim = session.sims.get_mut(&neighbour_addr).expect("neighbour");
        sim.handle = 20;
        sim.caps = Arc::default();
        session.on_caps(neighbour_addr, &seed, Ok(caps));
        assert!(session.sims[&neighbour_addr].features_task.is_some());
    }

    /// A retained neighbour taking over the agent's region on the same
    /// handle: the former main's SimulatorFeatures answer still on its way is
    /// dropped, and the new main's features, not asked while it shared the
    /// handle, are asked with its capabilities as they are (same seed).
    #[tokio::test]
    async fn a_same_handle_takeover_moves_the_features_to_the_new_main() {
        let sock = Arc::new(UdpSocket::bind("127.0.0.1:0").await.expect("viewer socket"));
        let a_addr: SocketAddr = "127.0.0.1:13030".parse().expect("address");
        let b_addr: SocketAddr = "127.0.0.1:13031".parse().expect("address");
        let (events, _received) = crossbeam_channel::unbounded();
        let sh = shared(crate::EventSender(events));
        let mut session = two_regions(&sh, sock, a_addr, b_addr);
        let seed = "http://127.0.0.1:9/seed-b".to_owned();
        let pending = tokio::spawn(std::future::pending::<()>());
        let a_request = pending.abort_handle();
        let a_gate = Arc::new(Mutex::new(true));
        {
            let a = session.sims.get_mut(&a_addr).expect("A");
            a.features_task = Some(pending);
            a.features_live = a_gate.clone();
        }
        {
            let b = session.sims.get_mut(&b_addr).expect("B");
            b.handle = 10;
            b.seed = Some(seed.clone());
            b.caps_requested = true;
            // deferred while it shared the agent's handle (on_caps)
            b.features_owed = true;
            b.caps = Arc::new(HashMap::from([(
                "SimulatorFeatures".to_owned(),
                "http://127.0.0.1:9/features-b".to_owned(),
            )]));
        }

        session.set_main(b_addr, seed);

        assert!(!*a_gate.lock(), "A's late answer is not published");
        tokio::task::yield_now().await;
        assert!(a_request.is_finished(), "A's request is cancelled");
        assert!(session.sims[&b_addr].features_task.is_some(), "B's features are asked");
        assert!(!session.sims[&b_addr].caps.is_empty(), "B keeps its capabilities");
    }

    /// The agent's region moving to a circuit on another handle leaves the
    /// former main's features request alone: it is that region's.
    #[tokio::test]
    async fn a_takeover_on_another_handle_keeps_the_former_mains_features() {
        let sock = Arc::new(UdpSocket::bind("127.0.0.1:0").await.expect("viewer socket"));
        let a_addr: SocketAddr = "127.0.0.1:13032".parse().expect("address");
        let b_addr: SocketAddr = "127.0.0.1:13033".parse().expect("address");
        let (events, _received) = crossbeam_channel::unbounded();
        let sh = shared(crate::EventSender(events));
        let mut session = two_regions(&sh, sock, a_addr, b_addr);
        let seed = "http://127.0.0.1:9/seed-b".to_owned();
        let a_gate = Arc::new(Mutex::new(true));
        {
            let a = session.sims.get_mut(&a_addr).expect("A");
            a.features_task = Some(tokio::spawn(std::future::pending::<()>()));
            a.features_live = a_gate.clone();
        }
        {
            let b = session.sims.get_mut(&b_addr).expect("B");
            b.seed = Some(seed.clone());
            b.caps_requested = true;
            b.caps = Arc::new(HashMap::from([(
                "SimulatorFeatures".to_owned(),
                "http://127.0.0.1:9/features-b".to_owned(),
            )]));
        }

        session.set_main(b_addr, seed);

        assert!(*a_gate.lock(), "A's region still gets its features");
        assert!(session.sims[&a_addr].features_task.is_some());
        assert!(session.sims[&b_addr].features_task.is_none(), "asked when its capabilities came");
    }

    /// A, B on handle 10 and C on 30, each with its seed and capabilities.
    fn three_circuits(sh: &Shared, sock: Arc<UdpSocket>, a: SocketAddr, b: SocketAddr, c: SocketAddr) -> Session<'_> {
        let mut session = two_regions(sh, sock, a, b);
        session.sims.insert(c, Sim::new(c, 30));
        for (addr, handle) in [(a, 10), (b, 10), (c, 30)] {
            let sim = session.sims.get_mut(&addr).expect("circuit");
            sim.handle = handle;
            sim.seed = Some(format!("http://127.0.0.1:9/seed-{}", addr.port()));
            sim.caps_requested = true;
            sim.caps = Arc::new(HashMap::from([(
                "SimulatorFeatures".to_owned(),
                format!("http://127.0.0.1:9/features-{}", addr.port()),
            )]));
        }
        session
    }

    fn promote(session: &mut Session<'_>, addr: SocketAddr) {
        let seed = session.sims[&addr].seed.clone().expect("seed");
        session.set_main(addr, seed);
    }

    /// A/10, then B/10, then C/30, then A/10 again: B's features request,
    /// started when it became main, is cancelled when A comes back, though
    /// the main just before A was C on another handle.
    #[tokio::test]
    async fn a_return_to_a_handle_cancels_every_other_circuits_features() {
        let sock = Arc::new(UdpSocket::bind("127.0.0.1:0").await.expect("viewer socket"));
        let (a, b, c): (SocketAddr, SocketAddr, SocketAddr) = (
            "127.0.0.1:13040".parse().expect("A"),
            "127.0.0.1:13041".parse().expect("B"),
            "127.0.0.1:13042".parse().expect("C"),
        );
        let (events, _received) = crossbeam_channel::unbounded();
        let sh = shared(crate::EventSender(events));
        let mut session = three_circuits(&sh, sock, a, b, c);
        session.sims.get_mut(&b).expect("B").features_owed = true;

        promote(&mut session, b);
        let b_gate = session.sims[&b].features_live.clone();
        assert!(*b_gate.lock(), "B asks its features as main");
        promote(&mut session, c);
        assert!(*b_gate.lock(), "C is on another handle");
        promote(&mut session, a);

        assert!(!*b_gate.lock(), "B's answer cannot replace A's");
        assert!(session.sims[&b].features_owed);
    }

    /// A/10, then B/10, then C/30, then A/10 again, with unchanged seeds:
    /// A's request cancelled when B took over, and B's features published
    /// since, are made good when A is main again.
    #[tokio::test]
    async fn a_circuit_main_again_asks_the_features_it_owes() {
        let sock = Arc::new(UdpSocket::bind("127.0.0.1:0").await.expect("viewer socket"));
        let (a, b, c): (SocketAddr, SocketAddr, SocketAddr) = (
            "127.0.0.1:13043".parse().expect("A"),
            "127.0.0.1:13044".parse().expect("B"),
            "127.0.0.1:13045".parse().expect("C"),
        );
        let (events, _received) = crossbeam_channel::unbounded();
        let sh = shared(crate::EventSender(events));
        let mut session = three_circuits(&sh, sock, a, b, c);
        let a_gate = Arc::new(Mutex::new(true));
        {
            let sim = session.sims.get_mut(&a).expect("A");
            sim.features_task = Some(tokio::spawn(std::future::pending::<()>()));
            sim.features_live = a_gate.clone();
        }
        session.sims.get_mut(&b).expect("B").features_owed = true;

        promote(&mut session, b);
        assert!(!*a_gate.lock(), "A's request is cancelled");
        assert!(session.sims[&a].features_owed);
        promote(&mut session, c);
        assert!(session.sims[&c].features_task.is_none(), "C owes nothing");
        promote(&mut session, a);

        let sim = &session.sims[&a];
        assert!(sim.features_task.is_some(), "A asks its features again");
        assert!(*sim.features_live.lock());
        assert!(!sim.features_to_ask(), "its request is running");
        assert!(session.sims[&b].features_owed, "World now has A's for handle 10");
    }

    /// With the agent on C/30, neighbours A and B both on handle 10: A's
    /// features were answered and never cancelled, then B's answer replaced
    /// them in World. A owes its own when it becomes main.
    #[tokio::test]
    async fn features_replaced_by_another_circuit_are_owed() {
        let sock = Arc::new(UdpSocket::bind("127.0.0.1:0").await.expect("viewer socket"));
        let (a, b, c): (SocketAddr, SocketAddr, SocketAddr) = (
            "127.0.0.1:13046".parse().expect("A"),
            "127.0.0.1:13047".parse().expect("B"),
            "127.0.0.1:13048".parse().expect("C"),
        );
        let (events, received) = crossbeam_channel::unbounded();
        let sh = shared(crate::EventSender(events));
        let mut session = three_circuits(&sh, sock, a, b, c);
        session.main = Some(c);
        assert!(!session.sims[&a].features_owed && !session.sims[&b].features_owed);
        received.try_iter().for_each(drop);

        let url = session.sims[&b].caps["SimulatorFeatures"].clone();
        session.request_features(b, 10, url);
        let events: Vec<_> = received.try_iter().map(|(_, event)| event).collect();
        assert!(
            matches!(events.as_slice(), [NetEvent::SimulatorFeaturesUnknown { handle: 10 }]),
            "World forgets A's at once: {events:?}"
        );
        assert!(session.sims[&a].features_owed, "B's answer replaces A's");
        promote(&mut session, a);

        assert!(session.sims[&a].features_task.is_some(), "A's features replace B's");
        assert!(!*session.sims[&b].features_live.lock(), "B's answer cannot follow");
    }

    /// A circuit closing leaves B on its handle without a SimulatorFeatures
    /// capability: World's features of the handle, A's, are reset rather
    /// than lent to B, and B owes its own.
    #[tokio::test]
    async fn a_survivor_without_the_features_capability_resets_them() {
        let sock = Arc::new(UdpSocket::bind("127.0.0.1:0").await.expect("viewer socket"));
        let (a, b, c): (SocketAddr, SocketAddr, SocketAddr) = (
            "127.0.0.1:13049".parse().expect("A"),
            "127.0.0.1:13050".parse().expect("B"),
            "127.0.0.1:13051".parse().expect("C"),
        );
        let (events, received) = crossbeam_channel::unbounded();
        let sh = shared(crate::EventSender(events));
        let mut session = three_circuits(&sh, sock, a, b, c);
        session.main = Some(c);
        session.sims.get_mut(&b).expect("B").caps = Arc::default();

        session.remove_sim(a);

        let events: Vec<_> = received.try_iter().map(|(_, event)| event).collect();
        assert!(
            events
                .iter()
                .any(|event| matches!(event, NetEvent::SimulatorFeaturesUnknown { handle: 10 })),
            "{events:?}"
        );
        assert!(!events.iter().any(|event| matches!(event, NetEvent::RegionRemoved { .. })));
        assert!(session.sims[&b].features_owed);
    }

    /// With the agent on C/30, A's features request on handle 10 still
    /// running: B's request on 10 cancels it, so A cannot answer after B
    /// and leave World with A's while B is not owed.
    #[tokio::test]
    async fn a_later_features_request_on_a_handle_cancels_the_earlier_one() {
        let sock = Arc::new(UdpSocket::bind("127.0.0.1:0").await.expect("viewer socket"));
        let (a, b, c): (SocketAddr, SocketAddr, SocketAddr) = (
            "127.0.0.1:13052".parse().expect("A"),
            "127.0.0.1:13053".parse().expect("B"),
            "127.0.0.1:13054".parse().expect("C"),
        );
        let (events, _received) = crossbeam_channel::unbounded();
        let sh = shared(crate::EventSender(events));
        let mut session = three_circuits(&sh, sock, a, b, c);
        session.main = Some(c);
        let a_gate = Arc::new(Mutex::new(true));
        {
            let sim = session.sims.get_mut(&a).expect("A");
            sim.features_task = Some(tokio::spawn(std::future::pending::<()>()));
            sim.features_live = a_gate.clone();
        }

        let url = session.sims[&b].caps["SimulatorFeatures"].clone();
        session.request_features(b, 10, url);

        assert!(!*a_gate.lock(), "A's answer cannot follow B's");
        assert!(session.sims[&a].features_task.is_none());
        assert!(session.sims[&a].features_owed);
        assert!(*session.sims[&b].features_live.lock());
    }

    /// B, on the agent's handle, becomes main without its SimulatorFeatures
    /// capability nor its handshake: World's features, A's, are reset
    /// rather than kept for B, and B's handshake is published when it
    /// comes.
    #[tokio::test]
    async fn a_main_without_the_features_capability_resets_them() {
        let sock = Arc::new(UdpSocket::bind("127.0.0.1:0").await.expect("viewer socket"));
        let (a, b, c): (SocketAddr, SocketAddr, SocketAddr) = (
            "127.0.0.1:13055".parse().expect("A"),
            "127.0.0.1:13056".parse().expect("B"),
            "127.0.0.1:13057".parse().expect("C"),
        );
        let (events, received) = crossbeam_channel::unbounded();
        let sh = shared(crate::EventSender(events));
        let mut session = three_circuits(&sh, sock, a, b, c);
        session.on_region_handshake(a, handshake_of(0xA));
        // B was added after A, before its capabilities and its handshake
        session.sims.get_mut(&b).expect("B").caps = Arc::default();
        assert!(!session.sims[&b].features_owed);
        received.try_iter().for_each(drop);

        promote(&mut session, b);

        let events: Vec<_> = received.try_iter().map(|(_, event)| event).collect();
        assert!(
            events
                .iter()
                .any(|event| matches!(event, NetEvent::SimulatorFeaturesUnknown { handle: 10 })),
            "{events:?}"
        );
        assert!(session.sims[&b].features_owed, "asked once its capabilities come");
        assert!(session.sims[&a].features_owed);
        assert!(session.sims[&b].handshake_owed, "World has A's region info");
        session.on_region_handshake(b, handshake_of(0xB));
        let published = handshakes(&received);
        assert_eq!(published.len(), 1);
        assert_eq!(published[0].region_id, Uuid::from_u128(0xB));
        assert!(published[0].is_main);
    }

    /// B, with the capability, becomes main on A's handle: World forgets
    /// A's features at once, not when B's answer comes.
    #[tokio::test]
    async fn a_main_that_asks_its_features_resets_those_of_the_circuit_before() {
        let sock = Arc::new(UdpSocket::bind("127.0.0.1:0").await.expect("viewer socket"));
        let (a, b, c): (SocketAddr, SocketAddr, SocketAddr) = (
            "127.0.0.1:13155".parse().expect("A"),
            "127.0.0.1:13156".parse().expect("B"),
            "127.0.0.1:13157".parse().expect("C"),
        );
        let (events, received) = crossbeam_channel::unbounded();
        let sh = shared(crate::EventSender(events));
        let mut session = three_circuits(&sh, sock, a, b, c);
        received.try_iter().for_each(drop);

        promote(&mut session, b);

        assert!(session.sims[&b].features_task.is_some(), "B asks its own");
        let resets = |events: &crossbeam_channel::Receiver<_>| {
            events
                .try_iter()
                .filter(|(_, event): &(_, NetEvent)| matches!(event, NetEvent::SimulatorFeaturesUnknown { handle: 10 }))
                .count()
        };
        assert_eq!(resets(&received), 1);
        // C, alone on its handle, has nothing of another circuit to forget
        promote(&mut session, c);
        assert_eq!(resets(&received), 0);
    }

    /// A second, larger answer to a neighbour's seed brings the
    /// SimulatorFeatures capability its first answer lacked: the features
    /// are asked with it.
    #[tokio::test]
    async fn a_larger_seed_answer_asks_the_features_it_brings() {
        let sock = Arc::new(UdpSocket::bind("127.0.0.1:0").await.expect("viewer socket"));
        let (a, b, c): (SocketAddr, SocketAddr, SocketAddr) = (
            "127.0.0.1:13064".parse().expect("A"),
            "127.0.0.1:13065".parse().expect("B"),
            "127.0.0.1:13066".parse().expect("C"),
        );
        let (events, _received) = crossbeam_channel::unbounded();
        let sh = shared(crate::EventSender(events));
        let mut session = three_circuits(&sh, sock, a, b, c);
        session.main = Some(c);
        let features = session.sims[&b].caps["SimulatorFeatures"].clone();
        let seed = session.sims[&b].seed.clone().expect("seed");
        session.sims.get_mut(&b).expect("B").caps = Arc::new(HashMap::from([("Foo".to_owned(), "http://127.0.0.1:9/foo".to_owned())]));

        session.on_caps(
            b,
            &seed,
            Ok(HashMap::from([
                ("Foo".to_owned(), "http://127.0.0.1:9/foo".to_owned()),
                ("SimulatorFeatures".to_owned(), features),
            ])),
        );

        let sim = &session.sims[&b];
        assert!(sim.features_task.is_some());
        assert!(!sim.features_to_ask(), "its request is running");
        assert!(session.sims[&a].features_owed, "B's answer replaces A's");
    }

    fn handshake_of(region: u128) -> RegionHandshake {
        let mut handshake = RegionHandshake::default();
        handshake.region_info2.region_id = Uuid::from_u128(region);
        handshake
    }

    fn handshakes(received: &crossbeam_channel::Receiver<(Instant, NetEvent)>) -> Vec<Arc<crate::types::RegionInfo>> {
        received
            .try_iter()
            .filter_map(|(_, event)| match event {
                NetEvent::RegionHandshake(info) => Some(info),
                _ => None,
            })
            .collect()
    }

    /// A neighbour on the agent's region's handle: its handshake would
    /// replace that region's name, water and terrain in World. Held back,
    /// and published when it becomes main.
    #[tokio::test]
    async fn a_neighbour_on_the_agents_handle_holds_its_handshake_back() {
        let sock = Arc::new(UdpSocket::bind("127.0.0.1:0").await.expect("viewer socket"));
        let (a, b, c): (SocketAddr, SocketAddr, SocketAddr) = (
            "127.0.0.1:13058".parse().expect("A"),
            "127.0.0.1:13059".parse().expect("B"),
            "127.0.0.1:13060".parse().expect("C"),
        );
        let (events, received) = crossbeam_channel::unbounded();
        let sh = shared(crate::EventSender(events));
        let mut session = three_circuits(&sh, sock, a, b, c);
        session.on_region_handshake(a, handshake_of(0xA));
        assert_eq!(handshakes(&received).len(), 1, "the agent's region's");

        session.on_region_handshake(b, handshake_of(0xB));
        assert!(handshakes(&received).is_empty(), "B's is held back");
        assert!(session.sims[&b].handshake_owed);

        promote(&mut session, b);
        let published = handshakes(&received);
        assert_eq!(published.len(), 1);
        assert_eq!(published[0].region_id, Uuid::from_u128(0xB));
        assert_eq!(published[0].handle, 10);
        assert!(published[0].is_main);
        assert!(session.sims[&a].handshake_owed, "World now has B's");

        promote(&mut session, c);
        promote(&mut session, a);
        let published = handshakes(&received);
        assert_eq!(published.len(), 1);
        assert_eq!(published[0].region_id, Uuid::from_u128(0xA));
    }

    /// With the agent on C/30, A's then B's handshakes on handle 10: when B
    /// closes, A's is published again, World having B's.
    #[tokio::test]
    async fn a_survivor_publishes_its_handshake_again() {
        let sock = Arc::new(UdpSocket::bind("127.0.0.1:0").await.expect("viewer socket"));
        let (a, b, c): (SocketAddr, SocketAddr, SocketAddr) = (
            "127.0.0.1:13061".parse().expect("A"),
            "127.0.0.1:13062".parse().expect("B"),
            "127.0.0.1:13063".parse().expect("C"),
        );
        let (events, received) = crossbeam_channel::unbounded();
        let sh = shared(crate::EventSender(events));
        let mut session = three_circuits(&sh, sock, a, b, c);
        session.main = Some(c);
        session.on_region_handshake(a, handshake_of(0xA));
        session.on_region_handshake(b, handshake_of(0xB));
        assert_eq!(handshakes(&received).len(), 2);
        assert!(session.sims[&a].handshake_owed);

        session.remove_sim(b);

        let published = handshakes(&received);
        assert_eq!(published.len(), 1);
        assert_eq!(published[0].region_id, Uuid::from_u128(0xA));
        assert!(!published[0].is_main);
    }

    /// A features request that fails leaves its circuit owing them, and
    /// resets World's features of the handle when they may be another
    /// circuit's: the next promotion asks again.
    #[tokio::test]
    async fn a_failed_features_request_stays_owed() {
        let sock = Arc::new(UdpSocket::bind("127.0.0.1:0").await.expect("viewer socket"));
        let (a, b, c): (SocketAddr, SocketAddr, SocketAddr) = (
            "127.0.0.1:13067".parse().expect("A"),
            "127.0.0.1:13068".parse().expect("B"),
            "127.0.0.1:13069".parse().expect("C"),
        );
        let (events, received) = crossbeam_channel::unbounded();
        let sh = shared(crate::EventSender(events));
        let mut session = three_circuits(&sh, sock, a, b, c);
        session.main = Some(c);
        session.sims.get_mut(&a).expect("A").owe_features();
        let url = session.sims[&a].caps["SimulatorFeatures"].clone();
        session.request_features(a, 10, url);
        let (gate, answered) = {
            let sim = session.sims.get_mut(&a).expect("A");
            sim.features_task.take().expect("request").abort();
            (sim.features_live.clone(), sim.features_answered.clone())
        };
        assert!(session.sims[&a].owes_features(), "owed until the answer is published");
        received.try_iter().for_each(drop);

        // its retries are exhausted
        finish_features(&sh.events, &gate, &answered, true, 10, None);

        let events: Vec<_> = received.try_iter().map(|(_, event)| event).collect();
        assert!(
            matches!(events.as_slice(), [NetEvent::SimulatorFeaturesUnknown { handle: 10 }]),
            "{events:?}"
        );
        assert!(session.sims[&a].features_to_ask());
        promote(&mut session, a);
        assert!(session.sims[&a].features_task.is_some(), "asked again");

        // a published answer pays the debt; a late one after a cancel does not
        let (gate, answered) = (session.sims[&a].features_live.clone(), session.sims[&a].features_answered.clone());
        finish_features(
            &sh.events,
            &gate,
            &answered,
            true,
            10,
            Some(NetEvent::SimulatorFeaturesUnknown { handle: 10 }),
        );
        assert!(!session.sims[&a].owes_features());
        received.try_iter().for_each(drop);
        let late_gate = Arc::new(Mutex::new(false));
        let late = Arc::new(AtomicBool::new(false));
        finish_features(&sh.events, &late_gate, &late, true, 10, None);
        assert!(received.try_iter().next().is_none(), "a cancelled request sends nothing");
    }

    /// B, holding the agent's region's handle, keeps its handshake back;
    /// a later RegionInfo and SimStats from it are not published either,
    /// but kept in its region info: promoted, B publishes the latest.
    #[tokio::test]
    async fn a_held_back_handshake_keeps_the_latest_region_info() {
        let sock = Arc::new(UdpSocket::bind("127.0.0.1:0").await.expect("viewer socket"));
        let (a, b, c): (SocketAddr, SocketAddr, SocketAddr) = (
            "127.0.0.1:13070".parse().expect("A"),
            "127.0.0.1:13071".parse().expect("B"),
            "127.0.0.1:13072".parse().expect("C"),
        );
        let (events, received) = crossbeam_channel::unbounded();
        let sh = shared(crate::EventSender(events));
        let mut session = three_circuits(&sh, sock, a, b, c);
        let mut handshake = handshake_of(0xB);
        handshake.region_info.water_height = 20.0;
        session.on_region_handshake(b, handshake);
        received.try_iter().for_each(drop);

        let mut bytes = Vec::new();
        let mut region_info = msgs::RegionInfo::default();
        region_info.region_info.water_height = 25.0;
        aurora_msg::build_packet(&region_info, 1, false, false, &[], &mut bytes);
        session.on_datagram(&bytes, b);
        let mut stats = SimStats::default();
        stats.region.region_flags = region_flags::BLOCK_FLY;
        stats.region.object_capacity = 30_000;
        bytes.clear();
        aurora_msg::build_packet(&stats, 2, false, false, &[], &mut bytes);
        session.on_datagram(&bytes, b);

        let events: Vec<_> = received.try_iter().map(|(_, event)| event).collect();
        assert!(
            !events.iter().any(|event| matches!(
                event,
                NetEvent::WaterHeight { .. } | NetEvent::RegionFlags { .. } | NetEvent::Estate(_)
            )),
            "B would replace the agent's region's: {events:?}"
        );
        promote(&mut session, b);
        let events: Vec<_> = received.try_iter().map(|(_, event)| event).collect();
        let published = events
            .iter()
            .position(|event| {
                matches!(event, NetEvent::RegionHandshake(info)
                    if info.water_height == 25.0 && info.region_flags == region_flags::BLOCK_FLY)
            })
            .expect("B's latest region info");
        assert!(
            events[published..].iter().any(|event| matches!(
                event,
                NetEvent::RegionFlags {
                    handle: 10,
                    flags: region_flags::BLOCK_FLY,
                    max_tasks: 30_000,
                }
            )),
            "its object capacity too: {events:?}"
        );
    }

    /// B/10 is promoted again with its features request still running. The
    /// same seed keeps the request; a new seed cancels it at once and
    /// resets World's features, A's, though the new seed's own request
    /// waits for CompleteAgentMovement. A new seed for a circuit that is
    /// not promoted (EstablishAgentCommunication) does the same.
    #[tokio::test]
    async fn a_new_seed_cancels_the_features_asked_with_the_old_one() {
        let sock = Arc::new(UdpSocket::bind("127.0.0.1:0").await.expect("viewer socket"));
        let (a, b, c): (SocketAddr, SocketAddr, SocketAddr) = (
            "127.0.0.1:13079".parse().expect("A"),
            "127.0.0.1:13080".parse().expect("B"),
            "127.0.0.1:13081".parse().expect("C"),
        );
        for (new_seed, promoted) in [(false, true), (true, true), (true, false)] {
            let (events, received) = crossbeam_channel::unbounded();
            let sh = shared(crate::EventSender(events));
            let mut session = three_circuits(&sh, sock.clone(), a, b, c);
            promote(&mut session, b);
            let gate = session.sims[&b].features_live.clone();
            assert!(*gate.lock(), "B asks its features");
            promote(&mut session, c);
            received.try_iter().for_each(drop);

            let seed = if new_seed {
                "http://127.0.0.1:9/seed-new".to_owned()
            } else {
                session.sims[&b].seed.clone().expect("seed")
            };
            if promoted {
                session.switch_region(10, Some(Ipv4Addr::LOCALHOST), b.port(), seed, (256, 256), true);
                assert!(session.sims[&b].seed_after_cam, "the seed's request waits");
            } else {
                session.set_seed(b, seed);
            }

            assert_eq!(*gate.lock(), !new_seed);
            assert!(session.sims[&b].owes_features());
            let resets = received
                .try_iter()
                .filter(|(_, event)| matches!(event, NetEvent::SimulatorFeaturesUnknown { handle: 10 }))
                .count();
            assert_eq!(resets, usize::from(new_seed), "new seed {new_seed}, promoted {promoted}");
        }
    }

    /// B's features were published, then its seed changes: they are reset
    /// and owed, as the new seed may lack the capability. The same seed
    /// keeps them.
    #[tokio::test]
    async fn a_new_seed_resets_the_features_published_with_the_old_one() {
        let sock = Arc::new(UdpSocket::bind("127.0.0.1:0").await.expect("viewer socket"));
        let (a, b, c): (SocketAddr, SocketAddr, SocketAddr) = (
            "127.0.0.1:13085".parse().expect("A"),
            "127.0.0.1:13086".parse().expect("B"),
            "127.0.0.1:13087".parse().expect("C"),
        );
        for new_seed in [false, true] {
            let (events, received) = crossbeam_channel::unbounded();
            let sh = shared(crate::EventSender(events));
            let mut session = three_circuits(&sh, sock.clone(), a, b, c);
            session.main = Some(c);
            // (alone on its handle: nothing else makes B owe its features)
            session.sims.remove(&a);
            let sim = session.sims.get_mut(&b).expect("B");
            sim.owe_features();
            sim.features_answered.store(true, Ordering::Release);
            let seed = if new_seed {
                "http://127.0.0.1:9/seed-new".to_owned()
            } else {
                sim.seed.clone().expect("seed")
            };

            session.set_main(b, seed);

            assert_eq!(session.sims[&b].owes_features(), new_seed);
            let resets = received
                .try_iter()
                .filter(|(_, event)| matches!(event, NetEvent::SimulatorFeaturesUnknown { handle: 10 }))
                .count();
            assert_eq!(resets, usize::from(new_seed));
        }
    }

    /// A teleport on the agent's own host leaves handle 10 to B, whose
    /// region blocks flying: B's region info is published only once World
    /// knows that the agent has left the handle.
    #[tokio::test]
    async fn a_survivor_publishes_after_the_agent_has_left_its_handle() {
        let sock = Arc::new(UdpSocket::bind("127.0.0.1:0").await.expect("viewer socket"));
        let (a, b, c): (SocketAddr, SocketAddr, SocketAddr) = (
            "127.0.0.1:13088".parse().expect("A"),
            "127.0.0.1:13089".parse().expect("B"),
            "127.0.0.1:13090".parse().expect("C"),
        );
        let (events, received) = crossbeam_channel::unbounded();
        let sh = shared(crate::EventSender(events));
        let mut session = three_circuits(&sh, sock, a, b, c);
        let mut handshake = handshake_of(0xB);
        handshake.region_info.region_flags = region_flags::BLOCK_FLY;
        session.on_region_handshake(b, handshake);
        session.sims.get_mut(&b).expect("B").max_tasks = Some(30_000);
        received.try_iter().for_each(drop);
        let seed = session.sims[&a].seed.clone().expect("seed");

        session.switch_region(50, Some(Ipv4Addr::LOCALHOST), a.port(), seed, (256, 256), true);

        let events: Vec<_> = received.try_iter().map(|(_, event)| event).collect();
        let at = |wanted: fn(&NetEvent) -> bool| events.iter().position(wanted).expect("published");
        let left = at(|event| matches!(event, NetEvent::MainRegionChanged { handle: 50 }));
        assert!(left < at(|event| matches!(event, NetEvent::RegionHandshake(info) if info.handle == 10)));
        assert!(
            left < at(|event| matches!(
                event,
                NetEvent::RegionFlags {
                    handle: 10,
                    max_tasks: 30_000,
                    ..
                }
            ))
        );
    }

    /// With the agent on C/30, B's handshake on handle 10, then A's
    /// SimStats or RegionInfo on it: World has A's values, so B publishes
    /// its own again when A closes.
    #[tokio::test]
    async fn a_later_update_from_another_circuit_is_undone_when_it_closes() {
        let sock = Arc::new(UdpSocket::bind("127.0.0.1:0").await.expect("viewer socket"));
        let (a, b, c): (SocketAddr, SocketAddr, SocketAddr) = (
            "127.0.0.1:13082".parse().expect("A"),
            "127.0.0.1:13083".parse().expect("B"),
            "127.0.0.1:13084".parse().expect("C"),
        );
        let mut stats = SimStats::default();
        stats.region.region_flags = region_flags::BLOCK_FLY;
        let mut region_info = msgs::RegionInfo::default();
        region_info.region_info.water_height = 25.0;
        let (mut stats_bytes, mut region_info_bytes) = (Vec::new(), Vec::new());
        aurora_msg::build_packet(&stats, 1, false, false, &[], &mut stats_bytes);
        aurora_msg::build_packet(&region_info, 1, false, false, &[], &mut region_info_bytes);
        for bytes in [stats_bytes, region_info_bytes] {
            let (events, received) = crossbeam_channel::unbounded();
            let sh = shared(crate::EventSender(events));
            let mut session = three_circuits(&sh, sock.clone(), a, b, c);
            session.main = Some(c);
            session.on_region_handshake(b, handshake_of(0xB));
            assert!(!session.sims[&b].handshake_owed);
            session.on_datagram(&bytes, a);
            assert!(session.sims[&b].handshake_owed, "World has A's values");
            received.try_iter().for_each(drop);

            session.remove_sim(a);

            let published = handshakes(&received);
            assert_eq!(published.len(), 1);
            assert_eq!(published[0].region_id, Uuid::from_u128(0xB));
            assert_eq!(published[0].region_flags, 0);
            assert_eq!(published[0].water_height, 0.0);
        }
    }

    /// A teleport to a known host that now answers for another region:
    /// the region it was is retired, and its handshake, which described
    /// that region, is not replayed under the new handle.
    #[tokio::test]
    async fn a_teleport_to_a_moved_host_drops_its_handshake() {
        let sock = Arc::new(UdpSocket::bind("127.0.0.1:0").await.expect("viewer socket"));
        let (a, b, c): (SocketAddr, SocketAddr, SocketAddr) = (
            "127.0.0.1:13073".parse().expect("A"),
            "127.0.0.1:13074".parse().expect("B"),
            "127.0.0.1:13075".parse().expect("C"),
        );
        let (events, received) = crossbeam_channel::unbounded();
        let sh = shared(crate::EventSender(events));
        let mut session = three_circuits(&sh, sock, a, b, c);
        session.main = Some(c);
        session.sims.get_mut(&a).expect("A").handle = 20;
        session.on_region_handshake(b, handshake_of(0xB));
        session.sims.get_mut(&b).expect("B").handshake_owed = true;
        received.try_iter().for_each(drop);
        let seed = session.sims[&b].seed.clone().expect("seed");

        session.switch_region(50, Some(Ipv4Addr::LOCALHOST), b.port(), seed, (256, 256), true);

        let events: Vec<_> = received.try_iter().map(|(_, event)| event).collect();
        assert!(
            !events.iter().any(|event| matches!(event, NetEvent::RegionHandshake(_))),
            "{events:?}"
        );
        assert!(events.iter().any(|event| matches!(event, NetEvent::RegionRemoved { handle: 10 })));
        let sim = &session.sims[&b];
        assert_eq!(sim.handle, 50);
        assert!(sim.handshake.is_none());
        assert!(sim.features_task.is_some(), "its features asked for the new handle");
    }

    /// A teleport to another region on the agent's own host, a neighbour
    /// on the destination handle still asking its features: the
    /// neighbour's request is cancelled, so its answer cannot replace the
    /// agent's region's, and the agent's region owes its own.
    #[tokio::test]
    async fn a_teleport_on_the_agents_host_takes_the_new_handle_over() {
        let sock = Arc::new(UdpSocket::bind("127.0.0.1:0").await.expect("viewer socket"));
        let (a, b, c): (SocketAddr, SocketAddr, SocketAddr) = (
            "127.0.0.1:13076".parse().expect("A"),
            "127.0.0.1:13077".parse().expect("B"),
            "127.0.0.1:13078".parse().expect("C"),
        );
        let (events, received) = crossbeam_channel::unbounded();
        let sh = shared(crate::EventSender(events));
        let mut session = three_circuits(&sh, sock, a, b, c);
        session.main = Some(c);
        session.sims.remove(&b);
        let a_gate = Arc::new(Mutex::new(true));
        {
            let sim = session.sims.get_mut(&a).expect("A");
            sim.features_task = Some(tokio::spawn(std::future::pending::<()>()));
            sim.features_live = a_gate.clone();
        }
        received.try_iter().for_each(drop);

        session.switch_region(
            10,
            Some(Ipv4Addr::LOCALHOST),
            c.port(),
            "http://127.0.0.1:9/seed-new".to_owned(),
            (256, 256),
            true,
        );

        assert!(!*a_gate.lock(), "A's answer cannot replace the agent's region's");
        assert!(session.sims[&a].features_owed);
        assert!(session.sims[&c].owes_features());
        let events: Vec<_> = received.try_iter().map(|(_, event)| event).collect();
        assert!(
            events
                .iter()
                .any(|event| matches!(event, NetEvent::SimulatorFeaturesUnknown { handle: 10 })),
            "the new seed's answer asks them: {events:?}"
        );
        assert!(events.iter().any(|event| matches!(event, NetEvent::RegionRemoved { handle: 30 })));
    }

    #[tokio::test]
    async fn sim_for_handle_prefers_the_agents_circuit() {
        let sock = Arc::new(UdpSocket::bind("127.0.0.1:0").await.expect("viewer socket"));
        let main_addr: SocketAddr = "127.0.0.1:13010".parse().expect("address");
        let (events, _received) = crossbeam_channel::unbounded();
        let sh = shared(crate::EventSender(events));
        // each map has its own hash order: several of them cover both orders
        for n in 0..16u16 {
            let neighbour_addr: SocketAddr = format!("127.0.0.1:{}", 13100 + n).parse().expect("address");
            let mut session = two_regions(&sh, sock.clone(), main_addr, neighbour_addr);
            session.sims.get_mut(&neighbour_addr).expect("neighbour").handle = 10;
            assert_eq!(session.sim_for_handle(10), Some(main_addr));
            session.main = None;
            assert!(session.sim_for_handle(10).is_some());
        }
    }
}

#[cfg(test)]
mod script_dialog_tests {
    use super::*;

    pub(in crate::session) fn test_shared(events: crossbeam_channel::Sender<(Instant, NetEvent)>) -> Shared {
        Shared {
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
        }
    }

    pub(in crate::session) fn test_login(main_port: u16) -> Arc<LoginResponse> {
        Arc::new(LoginResponse {
            agent_id: Uuid::from_u128(1),
            session_id: Uuid::from_u128(2),
            secure_session_id: Uuid::nil(),
            first_name: String::new(),
            last_name: String::new(),
            sim_ip: Ipv4Addr::LOCALHOST,
            sim_port: main_port,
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
        })
    }

    #[tokio::test]
    async fn a_legacy_inventory_batch_refused_after_crossing_is_not_split_on_the_old_capability() {
        use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

        let server = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let old_addr = server.local_addr().unwrap();
        let mut old_sim = Sim::new(old_addr, 10);
        old_sim.caps = Arc::new([("FetchInventoryDescendents2".into(), format!("http://{old_addr}/inventory"))].into());
        let neighbour = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let new_addr = neighbour.local_addr().unwrap();
        let sock = Arc::new(UdpSocket::bind("127.0.0.1:0").await.unwrap());
        let (events, received) = crossbeam_channel::unbounded();
        let sh = test_shared(events);
        let sims = [(old_addr, old_sim), (new_addr, Sim::new(new_addr, 20))].into();
        let mut session = test_session(&sh, sock, sims, old_addr);
        let folders = vec![Uuid::from_u128(3), Uuid::from_u128(4)];
        session.fetch_inventory(folders.clone(), Uuid::from_u128(1), false);

        let (stream, _) = tokio::time::timeout(Duration::from_secs(5), server.accept())
            .await
            .unwrap()
            .unwrap();
        let mut stream = BufReader::new(stream);
        let mut request_line = String::new();
        tokio::time::timeout(Duration::from_secs(5), stream.read_line(&mut request_line))
            .await
            .unwrap()
            .unwrap();
        assert!(request_line.starts_with("POST /inventory "));
        session.set_main(new_addr, String::new());
        stream
            .write_all(b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
            .await
            .unwrap();
        crate::test_http::finish(stream.into_inner());

        let failed = tokio::task::spawn_blocking(move || {
            let deadline = std::time::Instant::now() + Duration::from_secs(5);
            while let Ok((_, event)) = received.recv_deadline(deadline) {
                if let NetEvent::InventoryFetchFailed {
                    folders,
                    too_big,
                    status,
                    read_scope,
                } = event
                {
                    return Some((folders, too_big, status, read_scope));
                }
            }
            None
        });
        tokio::select! {
            next = server.accept() => panic!("the expired capability received another request: {}", next.is_ok()),
            result = failed => {
                let (failed_folders, too_big, status, scope) = result.unwrap().expect("failure event for the original batch");
                assert_eq!(failed_folders, folders);
                assert!(too_big);
                assert_eq!(status, Some(403));
                assert_eq!(scope.expect("source capability lifetime").strong_count(), 0);
            }
        }
    }

    #[tokio::test]
    async fn ais_folder_reads_keep_a_successful_sibling_when_the_previous_region_refuses_one() {
        use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

        let server = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let old_addr = server.local_addr().unwrap();
        let mut old_sim = Sim::new(old_addr, 10);
        old_sim.caps = Arc::new([("InventoryAPIv3".into(), format!("http://{old_addr}/inventory"))].into());
        let neighbour = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let new_addr = neighbour.local_addr().unwrap();
        let sock = Arc::new(UdpSocket::bind("127.0.0.1:0").await.unwrap());
        let (events, received) = crossbeam_channel::unbounded();
        let sh = test_shared(events);
        let sims = [(old_addr, old_sim), (new_addr, Sim::new(new_addr, 20))].into();
        let mut session = test_session(&sh, sock, sims, old_addr);
        let owner = Uuid::from_u128(1);
        let good = Uuid::from_u128(3);
        let refused = Uuid::from_u128(4);
        session.fetch_inventory(vec![good, refused], owner, false);

        let mut reads = tokio::time::timeout(Duration::from_secs(5), async {
            let mut reads = HashMap::new();
            for _ in 0..2 {
                let (stream, _) = server.accept().await.unwrap();
                let mut stream = BufReader::new(stream);
                let mut request = String::new();
                stream.read_line(&mut request).await.unwrap();
                let id = [good, refused]
                    .into_iter()
                    .find(|id| request.starts_with(&format!("GET /inventory/category/{id}/children?depth=0 ")))
                    .expect("single-folder AIS request");
                assert!(reads.insert(id, stream.into_inner()).is_none());
            }
            reads
        })
        .await
        .expect("both folder reads reached the old capability");

        session.set_main(new_addr, String::new());
        let mut failure_stream = reads.remove(&refused).unwrap();
        failure_stream
            .write_all(b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
            .await
            .unwrap();
        crate::test_http::finish(failure_stream);

        let body = aurora_llsd::to_xml(&aurora_llsd::llsd_map! {
            "category_id" => good, "agent_id" => owner, "version" => 3,
            "_embedded" => aurora_llsd::llsd_map! {
                "categories" => Llsd::new_map(), "items" => Llsd::new_map(), "links" => Llsd::new_map()
            }
        });
        let mut good_stream = reads.remove(&good).unwrap();
        let header = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/llsd+xml\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            body.len()
        );
        good_stream.write_all(header.as_bytes()).await.unwrap();
        good_stream.write_all(&body).await.unwrap();
        crate::test_http::finish(good_stream);

        let outcomes = tokio::task::spawn_blocking(move || {
            let deadline = std::time::Instant::now() + Duration::from_secs(5);
            let mut reported_good = false;
            let mut reported_refusal = false;
            while let Ok((_, event)) = received.recv_deadline(deadline) {
                match event {
                    NetEvent::InventoryContents(contents) => {
                        assert_eq!(contents.len(), 1);
                        assert_eq!(contents[0].folder_id, good);
                        reported_good = true;
                    }
                    NetEvent::InventoryFetchFailed {
                        folders,
                        too_big,
                        status,
                        read_scope,
                    } => {
                        assert_eq!(folders, [refused]);
                        assert!(too_big);
                        assert_eq!(status, Some(403));
                        assert_eq!(read_scope.expect("source capability lifetime").strong_count(), 0);
                        reported_refusal = true;
                    }
                    _ => {}
                }
                if reported_good && reported_refusal {
                    return true;
                }
            }
            false
        });

        tokio::select! {
            next = server.accept() => panic!("the expired AIS capability received another request: {}", next.is_ok()),
            result = outcomes => assert!(result.unwrap(), "both folder outcomes must be delivered"),
        }
    }

    #[tokio::test]
    async fn an_ais_folder_listing_arrives_while_its_sibling_is_still_being_read() {
        use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

        let server = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = server.local_addr().unwrap();
        let mut sim = Sim::new(addr, 10);
        sim.caps = Arc::new([("InventoryAPIv3".into(), format!("http://{addr}/inventory"))].into());
        let sock = Arc::new(UdpSocket::bind("127.0.0.1:0").await.unwrap());
        let (events, received) = crossbeam_channel::unbounded();
        let sh = test_shared(events);
        let mut session = test_session(&sh, sock, [(addr, sim)].into(), addr);
        let owner = Uuid::from_u128(1);
        let quick = Uuid::from_u128(3);
        let held = Uuid::from_u128(4);
        session.fetch_inventory(vec![held, quick], owner, false);

        let mut reads = tokio::time::timeout(Duration::from_secs(5), async {
            let mut reads = HashMap::new();
            for _ in 0..2 {
                let (stream, _) = server.accept().await.unwrap();
                let mut stream = BufReader::new(stream);
                let mut request = String::new();
                stream.read_line(&mut request).await.unwrap();
                let id = [quick, held]
                    .into_iter()
                    .find(|id| request.starts_with(&format!("GET /inventory/category/{id}/children?depth=0 ")))
                    .expect("single-folder AIS request");
                assert!(reads.insert(id, stream.into_inner()).is_none());
            }
            reads
        })
        .await
        .expect("both folder reads are open");

        let next_listing = |received: crossbeam_channel::Receiver<(Instant, NetEvent)>| {
            tokio::task::spawn_blocking(move || {
                let deadline = std::time::Instant::now() + Duration::from_secs(5);
                while let Ok((_, event)) = received.recv_deadline(deadline) {
                    if let NetEvent::InventoryContents(contents) = event {
                        return contents.iter().map(|c| c.folder_id).collect::<Vec<_>>();
                    }
                }
                Vec::new()
            })
        };
        // the second read stays open until the first listing has arrived
        for id in [quick, held] {
            let body = aurora_llsd::to_xml(&aurora_llsd::llsd_map! {
                "category_id" => id, "agent_id" => owner, "version" => 3,
                "_embedded" => aurora_llsd::llsd_map! {
                    "categories" => Llsd::new_map(), "items" => Llsd::new_map(), "links" => Llsd::new_map()
                }
            });
            let header = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/llsd+xml\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            let mut stream = reads.remove(&id).unwrap();
            stream.write_all(header.as_bytes()).await.unwrap();
            stream.write_all(&body).await.unwrap();
            crate::test_http::finish(stream);
            assert_eq!(next_listing(received.clone()).await.unwrap(), [id]);
        }
    }

    pub(in crate::session) fn test_session<'a>(
        sh: &'a Shared,
        sock: Arc<UdpSocket>,
        sims: HashMap<SocketAddr, Sim>,
        main: SocketAddr,
    ) -> Session<'a> {
        let (eq_tx, _) = mpsc::unbounded_channel();
        let (caps_tx, _) = mpsc::unbounded_channel();
        let (notecard_copy_tx, _) = mpsc::unbounded_channel();
        let (inventory_move_tx, _) = mpsc::unbounded_channel();
        let (inventory_udp_tx, _) = mpsc::unbounded_channel();
        Session {
            sh,
            sock: std::sync::Arc::new(crate::circuit_socket::CircuitSocket::direct(sock)),
            login: test_login(main.port()),
            second_life: false,
            sims,
            main: Some(main),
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
            interest_list: InterestListMode::Default,
            interest_regions: Vec::new(),
            default_perms: DefaultPerms::default(),
            language_posted: Arc::default(),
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
            object_cache: super::object_cache::ObjectCaches::new(None, "").0,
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
            inventory_copies: super::inventory_copies::Pending::default(),
            attach_queue: Default::default(),
            inventory_merchant_pending: false,
            next_inventory_callback: 0,
            images: Default::default(),
        }
    }

    #[tokio::test]
    async fn abuse_report_udp_uses_the_complaint_database_type() {
        let sock = Arc::new(UdpSocket::bind("127.0.0.1:0").await.expect("viewer socket"));
        let main = UdpSocket::bind("127.0.0.1:0").await.expect("simulator");
        let main_addr = main.local_addr().expect("simulator address");
        let (events, received) = crossbeam_channel::unbounded();
        let sh = test_shared(events);
        let mut session = test_session(&sh, sock.clone(), [(main_addr, Sim::new(main_addr, 10))].into(), main_addr);
        sock.writable().await.expect("socket ready");
        let report = crate::abuse_report::AbuseReport {
            category: 45,
            abuser_id: Uuid::from_u128(42),
            summary: "Spam".into(),
            details: "Repeated adverts".into(),
            ..Default::default()
        };
        session.on_command(NetCommand::SendAbuseReport(Box::new(report.clone())));
        let mut bytes = [0; 1500];
        let (size, _) = tokio::time::timeout(Duration::from_secs(2), main.recv_from(&mut bytes))
            .await
            .expect("report reaches simulator")
            .expect("datagram");
        let packet = parse_packet(&bytes[..size]).expect("packet");
        assert!(packet.reliable());
        let message: msgs::UserReport = packet.decode().expect("UserReport");
        // EReportType values are fixed in the server database, not ordinal.
        assert_eq!(message.report_data.report_type, 3);
        assert_eq!(message.agent_data.agent_id, Uuid::from_u128(1));
        assert_eq!(message.agent_data.session_id, Uuid::from_u128(2));
        assert_eq!(message.report_data.category, 45);
        assert_eq!(message.report_data.abuser_id, report.abuser_id);
        assert_eq!(message.report_data.summary, str_field(&report.summary));
        assert_eq!(message.report_data.details, str_field(&report.details));
        assert!(received.try_iter().any(|(_, e)| matches!(e, NetEvent::AbuseReportSent(Ok(())))));
    }

    /// LLSelectMgr::sendBuy packs the AgentData with packAgentGroupAndCatID:
    /// the active group (nil for none) and the destination folder, one
    /// reliable ObjectBuy to the object's region (#2793).
    #[tokio::test]
    async fn object_buy_carries_the_active_group_and_the_folder() {
        let sock = Arc::new(UdpSocket::bind("127.0.0.1:0").await.expect("viewer socket"));
        let sim = UdpSocket::bind("127.0.0.1:0").await.expect("simulator");
        let sim_addr = sim.local_addr().expect("simulator address");
        let (events, _) = crossbeam_channel::unbounded();
        let sh = test_shared(events);
        let mut session = test_session(&sh, sock.clone(), [(sim_addr, Sim::new(sim_addr, 10))].into(), sim_addr);
        sock.writable().await.expect("socket ready");
        let folder = Uuid::from_u128(60);
        for group_id in [Uuid::from_u128(77), Uuid::nil()] {
            session.on_command(NetCommand::BuyObject {
                handle: 10,
                local_id: 971,
                folder,
                sale_type: 2,
                price: 10,
                group_id,
            });
            let mut bytes = [0; 1500];
            let (size, _) = tokio::time::timeout(Duration::from_secs(2), sim.recv_from(&mut bytes))
                .await
                .expect("purchase reaches the simulator")
                .expect("datagram");
            let packet = parse_packet(&bytes[..size]).expect("packet");
            assert_eq!(packet.id, ObjectBuy::ID);
            assert!(packet.reliable());
            let m: ObjectBuy = packet.decode().expect("ObjectBuy");
            assert_eq!(m.agent_data.agent_id, Uuid::from_u128(1));
            assert_eq!(m.agent_data.session_id, Uuid::from_u128(2));
            assert_eq!(m.agent_data.group_id, group_id);
            assert_eq!(m.agent_data.category_id, folder);
            assert_eq!(m.object_data.len(), 1);
            let o = &m.object_data[0];
            assert_eq!((o.object_local_id, o.sale_type, o.sale_price), (971, 2, 10));
        }
    }

    #[tokio::test]
    async fn a_region_announced_on_a_new_host_replaces_the_old_one() {
        const HERE: RegionHandle = 10;
        const NEIGHBOUR: RegionHandle = 20;
        const SIZE: (u32, u32) = (256, 256);
        let sock = Arc::new(UdpSocket::bind("127.0.0.1:0").await.expect("viewer socket"));
        let hosts = [
            UdpSocket::bind("127.0.0.1:0").await.expect("the agent's simulator"),
            UdpSocket::bind("127.0.0.1:0").await.expect("the neighbour's old host"),
            UdpSocket::bind("127.0.0.1:0").await.expect("the neighbour's new host"),
            UdpSocket::bind("127.0.0.1:0").await.expect("another host"),
        ];
        let [main_addr, old_addr, new_addr, other_addr] = hosts.each_ref().map(|host| host.local_addr().expect("address"));
        let (events, received) = crossbeam_channel::unbounded();
        let sh = test_shared(events);
        let sims = [(main_addr, Sim::new(main_addr, HERE)), (old_addr, Sim::new(old_addr, NEIGHBOUR))].into();
        let mut session = test_session(&sh, sock.clone(), sims, main_addr);
        sock.writable().await.expect("socket ready");

        // the neighbour restarted on another host: one circuit for its handle
        session.add_sim(new_addr, NEIGHBOUR, SIZE, false);
        assert!(!session.sims.contains_key(&old_addr), "the old host's circuit is closed");
        assert_eq!(session.sim_for_handle(NEIGHBOUR), Some(new_addr));
        assert!(
            received
                .try_iter()
                .any(|(_, event)| matches!(event, NetEvent::RegionRemoved { handle: NEIGHBOUR }))
        );

        // the agent's own region is never closed this way
        session.add_sim(other_addr, HERE, SIZE, false);
        assert!(session.sims.contains_key(&main_addr));
        assert_eq!(session.main, Some(main_addr));
    }

    /// #2810: AgentUpdate's Far is the draw distance of the viewer's
    /// controls (the simulator connects the neighbours within it), not a
    /// value of the session's own that stayed at 128 m.
    #[tokio::test]
    async fn agent_update_asks_for_the_viewers_draw_distance() {
        let sock = Arc::new(UdpSocket::bind("127.0.0.1:0").await.expect("viewer socket"));
        let main = UdpSocket::bind("127.0.0.1:0").await.expect("simulator");
        let main_addr = main.local_addr().expect("simulator address");
        let (events, _received) = crossbeam_channel::unbounded();
        let sh = test_shared(events);
        let mut session = test_session(&sh, sock.clone(), [(main_addr, Sim::new(main_addr, 10))].into(), main_addr);
        session.agent_moved = true;
        sock.writable().await.expect("socket ready");
        let far_sent = |session: &mut Session<'_>| {
            session.agent_update.force();
            session.on_agent_controls(AgentControls {
                far: 290.0,
                ..Default::default()
            });
        };
        async fn next_far(sim: &UdpSocket) -> f32 {
            let mut datagram = [0; 1500];
            let (size, _) = tokio::time::timeout(Duration::from_secs(2), sim.recv_from(&mut datagram))
                .await
                .expect("an AgentUpdate reaches the region")
                .expect("datagram");
            let packet = parse_packet(&datagram[..size]).expect("packet");
            let update: msgs::AgentUpdate = packet.decode().expect("AgentUpdate");
            update.agent_data.far
        }
        far_sent(&mut session);
        assert_eq!(next_far(&main).await, 290.0);
        // a login arrival asks for half of it first (send_agent_update)
        session.far.movement_complete(true, Instant::now());
        far_sent(&mut session);
        assert_eq!(next_far(&main).await, 145.0);
    }

    /// The next LogoutRequest the simulator receives, past the other packets
    /// a tick sends (pings, agent updates).
    async fn logout_request_from(sim: &UdpSocket) -> LogoutRequest {
        let mut datagram = [0; 1500];
        loop {
            let (size, _) = tokio::time::timeout(Duration::from_secs(2), sim.recv_from(&mut datagram))
                .await
                .expect("a LogoutRequest reaches the region")
                .expect("packet");
            let packet = parse_packet(&datagram[..size]).expect("datagram");
            if packet.id == LogoutRequest::ID {
                assert!(packet.reliable());
                return packet.decode().expect("LogoutRequest");
            }
        }
    }

    /// #5950: a logout asks the agent's region with LogoutRequest; once its
    /// LogoutReply ends the session, no region gets a CloseCircuit. The
    /// last ack pass sends only the acks that waited past the collection
    /// time (LLCircuit::sendAcks): the neighbour's old one goes out as a
    /// PacketAck, the LogoutReply's own, just collected, does not.
    #[tokio::test]
    async fn the_end_of_a_session_sends_no_close_circuit() {
        let sock = Arc::new(UdpSocket::bind("127.0.0.1:0").await.expect("viewer socket"));
        let main = UdpSocket::bind("127.0.0.1:0").await.expect("main simulator");
        let neighbour = UdpSocket::bind("127.0.0.1:0").await.expect("neighbour simulator");
        let (main_addr, neighbour_addr) = (main.local_addr().expect("main"), neighbour.local_addr().expect("neighbour"));
        let (events, _received) = crossbeam_channel::unbounded();
        let sh = test_shared(events);
        sock.writable().await.expect("socket ready");
        /// What a region receives within a short wait: each packet's message
        /// and the ids a PacketAck acknowledges.
        async fn received_by(sim: &UdpSocket) -> Vec<(aurora_msg::MsgId, Vec<u32>)> {
            let mut packets = Vec::new();
            let mut datagram = [0; 1500];
            while let Ok(Ok((size, _))) = tokio::time::timeout(Duration::from_millis(300), sim.recv_from(&mut datagram)).await {
                let packet = parse_packet(&datagram[..size]).expect("datagram");
                let acked = if packet.id == PacketAck::ID {
                    packet
                        .decode::<PacketAck>()
                        .expect("PacketAck")
                        .packets
                        .iter()
                        .map(|p| p.id)
                        .collect()
                } else {
                    Vec::new()
                };
                packets.push((packet.id, acked));
            }
            packets
        }
        let sims = [(main_addr, Sim::new(main_addr, 10)), (neighbour_addr, Sim::new(neighbour_addr, 20))].into();
        let mut session = test_session(&sh, sock.clone(), sims, main_addr);
        session.sh.stats.sim_count.store(2, Ordering::Relaxed);
        // a reliable message from the neighbour, acked long ago by now
        let mut bytes = Vec::new();
        aurora_msg::build_packet(&SimulatorViewerTimeMessage::default(), 41, true, false, &[], &mut bytes);
        session.on_datagram(&bytes, neighbour_addr);
        let neighbour_circuit = &mut session.sims.get_mut(&neighbour_addr).expect("neighbour").circuit;
        assert_eq!(neighbour_circuit.pending_ack_count(), 1);
        // one clock for the whole test: the end reads no time of its own
        let now = Instant::now();
        neighbour_circuit.date_acks(now.checked_sub(Duration::from_secs(1)).expect("uptime"));

        session.on_command(NetCommand::Logout);
        logout_request_from(&main).await;
        let mut reply = LogoutReply::default();
        reply.agent_data.agent_id = Uuid::from_u128(1);
        reply.agent_data.session_id = Uuid::from_u128(2);
        reply.inventory_data.push(Default::default());
        let mut bytes = Vec::new();
        aurora_msg::build_packet(&reply, 7, true, false, &[], &mut bytes);
        session.on_datagram(&bytes, main_addr);
        assert!(session.finished);
        assert!(matches!(session.ending, Some(NetEvent::LoggedOut)));
        let main_circuit = &mut session.sims.get_mut(&main_addr).expect("main").circuit;
        assert_eq!(main_circuit.pending_ack_count(), 1, "the reply's ack waits");
        // collected as the session ends, whatever time the test took
        main_circuit.date_acks(now);
        session.end(now);

        let to_main = received_by(&main).await;
        let to_neighbour = received_by(&neighbour).await;
        for (name, packets) in [("main", &to_main), ("neighbour", &to_neighbour)] {
            assert!(
                packets.iter().all(|(id, _)| *id != CloseCircuit::ID && *id != LogoutRequest::ID),
                "no CloseCircuit, no second LogoutRequest to the {name} region: {packets:?}"
            );
        }
        assert!(to_main.is_empty(), "the LogoutReply's fresh ack goes with the circuit: {to_main:?}");
        assert_eq!(to_neighbour, [(PacketAck::ID, vec![41])], "the neighbour's waited ack is sent");
        assert_eq!(sh.stats.sim_count.load(Ordering::Relaxed), 0);
    }

    #[tokio::test]
    async fn a_session_ends_with_a_logout_request_answered_or_timed_out() {
        let sock = Arc::new(UdpSocket::bind("127.0.0.1:0").await.expect("viewer socket"));
        let main = UdpSocket::bind("127.0.0.1:0").await.expect("main simulator");
        let main_addr = main.local_addr().expect("main address");
        let (events, _received) = crossbeam_channel::unbounded();
        let sh = test_shared(events);
        let one_sim = || [(main_addr, Sim::new(main_addr, 10))].into();
        let ago = |seconds| Instant::now().checked_sub(Duration::from_secs(seconds)).expect("uptime");
        sock.writable().await.expect("socket ready");

        // Log out: one LogoutRequest, the session ends on the region's reply.
        let mut session = test_session(&sh, sock.clone(), one_sim(), main_addr);
        session.on_command(NetCommand::Logout);
        let request = logout_request_from(&main).await;
        assert_eq!(
            (request.agent_data.agent_id, request.agent_data.session_id),
            (Uuid::from_u128(1), Uuid::from_u128(2))
        );
        assert!(session.logout_started.is_some() && !session.finished);
        session.on_command(NetCommand::Logout);
        assert!(main.try_recv_from(&mut [0; 1500]).is_err(), "asked once");
        let mut reply = LogoutReply::default();
        reply.agent_data.agent_id = Uuid::from_u128(1);
        reply.agent_data.session_id = Uuid::from_u128(2);
        reply.inventory_data.push(Default::default());
        let mut bytes = Vec::new();
        aurora_msg::build_packet(&reply, 1, true, false, &[], &mut bytes);
        session
            .dispatch(main_addr, &parse_packet(&bytes).expect("reply packet"))
            .expect("dispatch reply");
        assert!(session.finished);
        assert!(matches!(session.ending.take(), Some(NetEvent::LoggedOut)));

        // No reply: the session ends 6 s later all the same (LOGOUT_REQUEST_TIME).
        let mut session = test_session(&sh, sock.clone(), one_sim(), main_addr);
        session.on_command(NetCommand::Logout);
        logout_request_from(&main).await;
        session.tick();
        assert!(!session.finished, "waits for the reply");
        session.logout_started = Some(ago(7));
        session.tick();
        assert!(session.finished);
        assert!(matches!(session.ending.take(), Some(NetEvent::LoggedOut)));

        // The region never confirms the arrival (a previous session of the
        // account still there, #956): STATE_AGENT_WAIT's time-out logs the
        // new session out before going back to the login screen.
        let mut session = test_session(&sh, sock.clone(), one_sim(), main_addr);
        session.login_arrival = true;
        session.cam_requested_at = Some(ago(239));
        session.tick();
        assert!(!session.finished);
        session.cam_requested_at = Some(ago(241));
        session.tick();
        logout_request_from(&main).await;
        assert!(session.finished);
        assert!(matches!(session.ending.take(), Some(NetEvent::Disconnected { lost: true, .. })));

        // A teleport or crossing the region does not confirm keeps the session
        // however long it takes, and giving up on it resumes the agent updates
        // (send_agent_update only checks the teleport state).
        let mut session = test_session(&sh, sock.clone(), one_sim(), main_addr);
        session.cam_requested_at = Some(ago(241));
        session.tick();
        assert!(!session.finished);
        assert!(session.ending.is_none());
        session.on_command(NetCommand::ArrivalGivenUp);
        assert!(session.agent_moved);
        assert!(session.cam_requested_at.is_none());
    }

    /// #2748: the agent's region whose event queue gave up still hears UDP,
    /// and is told the session ends (LLAppViewer::forceDisconnect), or it
    /// keeps the agent and refuses the next arrival.
    #[tokio::test]
    async fn a_lost_event_queue_logs_the_session_out_once_it_has_started() {
        let sock = Arc::new(UdpSocket::bind("127.0.0.1:0").await.expect("viewer socket"));
        let main = UdpSocket::bind("127.0.0.1:0").await.expect("main simulator");
        let main_addr = main.local_addr().expect("main address");
        let (events, _received) = crossbeam_channel::unbounded();
        let sh = test_shared(events);
        sock.writable().await.expect("socket ready");
        async fn lost_queue<'a>(sh: &'a Shared, sock: Arc<UdpSocket>, main_addr: SocketAddr) -> Session<'a> {
            let mut session = test_session(sh, sock, [(main_addr, Sim::new(main_addr, 10))].into(), main_addr);
            // a queue that really stopped
            let queue = tokio::spawn(async {});
            while !queue.is_finished() {
                tokio::task::yield_now().await;
            }
            session.sims.get_mut(&main_addr).expect("simulator").eq_task = Some(queue);
            session
        }
        // No LogoutRequest reaches the region within a short wait.
        async fn no_logout_request(sim: &UdpSocket) {
            let mut datagram = [0; 1500];
            while let Ok(Ok((size, _))) = tokio::time::timeout(Duration::from_millis(300), sim.recv_from(&mut datagram)).await {
                let packet = parse_packet(&datagram[..size]).expect("datagram");
                assert_ne!(packet.id, LogoutRequest::ID, "no LogoutRequest");
            }
        }
        let disconnected = |session: &Session<'_>| matches!(session.ending, Some(NetEvent::Disconnected { lost: true, .. }));

        // A started session: one reliable LogoutRequest, then "connection lost".
        let mut session = lost_queue(&sh, sock.clone(), main_addr).await;
        session.on_eq_lost(main_addr, 0);
        let request = logout_request_from(&main).await;
        assert_eq!(
            (request.agent_data.agent_id, request.agent_data.session_id),
            (Uuid::from_u128(1), Uuid::from_u128(2))
        );
        assert!(session.finished);
        assert!(disconnected(&session));

        // Before the first arrival (STATE_AGENT_WAIT) the session ends without
        // one, as forceDisconnect before STATE_STARTED.
        let mut session = lost_queue(&sh, sock.clone(), main_addr).await;
        session.login_arrival = true;
        session.on_eq_lost(main_addr, 0);
        no_logout_request(&main).await;
        assert!(session.finished);
        assert!(disconnected(&session));

        // A logout under way already sent its request: it is not sent twice
        // (mLogoutRequestSent).
        let mut session = lost_queue(&sh, sock.clone(), main_addr).await;
        session.on_command(NetCommand::Logout);
        logout_request_from(&main).await;
        session.on_eq_lost(main_addr, 0);
        no_logout_request(&main).await;
        assert!(session.finished);
        assert!(disconnected(&session));
    }

    /// A `ViewerStats` capability: the body of every POST it receives.
    async fn stats_capability() -> (String, mpsc::UnboundedReceiver<String>) {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("listener");
        let url = format!("http://{}/stats", listener.local_addr().expect("address"));
        let (tx, rx) = mpsc::unbounded_channel();
        tokio::spawn(async move {
            while let Ok((mut stream, _)) = listener.accept().await {
                let mut request = Vec::new();
                let mut chunk = [0; 8192];
                // the headers, then as much body as Content-Length says
                let body = loop {
                    let n = stream.read(&mut chunk).await.unwrap_or(0);
                    if n == 0 {
                        break None;
                    }
                    request.extend_from_slice(&chunk[..n]);
                    let text = String::from_utf8_lossy(&request).into_owned();
                    let Some((head, body)) = text.split_once("\r\n\r\n") else {
                        continue;
                    };
                    let length = head
                        .lines()
                        .find_map(|l| l.to_ascii_lowercase().strip_prefix("content-length:").map(|v| v.trim().to_owned()))
                        .and_then(|v| v.parse::<usize>().ok())
                        .unwrap_or(0);
                    if body.len() >= length {
                        break Some(body.to_owned());
                    }
                };
                // `Connection: close`: `finish` shuts this connection, so the
                // client must not keep it for the next report (a report sent
                // on it before the client saw the end was drained and lost)
                let reply =
                    "HTTP/1.1 200 OK\r\nContent-Type: application/llsd+xml\r\nContent-Length: 13\r\nConnection: close\r\n\r\n<llsd></llsd>";
                let _ = stream.write_all(reply.as_bytes()).await;
                crate::test_http::finish(stream);
                if let Some(body) = body {
                    let _ = tx.send(body);
                }
            }
        });
        (url, rx)
    }

    #[tokio::test]
    async fn viewer_statistics_leave_on_arrival_every_five_minutes_and_at_logout() {
        let sock = Arc::new(UdpSocket::bind("127.0.0.1:0").await.expect("viewer socket"));
        let main = UdpSocket::bind("127.0.0.1:0").await.expect("main simulator");
        let main_addr = main.local_addr().expect("main address");
        let (events, _received) = crossbeam_channel::unbounded();
        let sh = test_shared(events);
        sh.viewer_stats.lock().version = "Aurora Viewer 0.7.5.0".into();
        let (url, mut posted) = stats_capability().await;
        let mut sim = Sim::new(main_addr, 10);
        sim.caps = Arc::new([("ViewerStats".to_string(), url)].into());
        let mut session = test_session(&sh, sock.clone(), [(main_addr, sim)].into(), main_addr);
        async fn next(posted: &mut mpsc::UnboundedReceiver<String>) -> String {
            tokio::time::timeout(Duration::from_secs(5), posted.recv())
                .await
                .expect("a report reaches the capability")
                .expect("body")
        }
        let none = |posted: &mut mpsc::UnboundedReceiver<String>| posted.try_recv().is_err();

        // not before the agent arrived
        session.tick();
        tokio::time::sleep(Duration::from_millis(200)).await;
        assert!(none(&mut posted));

        // at once on arrival, with the session id and the viewer's values
        session.agent_moved = true;
        session.regions_visited.insert(10);
        session.tick();
        let first = next(&mut posted).await;
        assert!(first.contains("Aurora Viewer 0.7.5.0"), "{first}");
        assert!(first.contains(&Uuid::from_u128(2).to_string()), "the session id: {first}");
        assert!(first.contains("<key>regions_visited</key><integer>1</integer>"), "{first}");

        // then not again before the period is over
        session.tick();
        tokio::time::sleep(Duration::from_millis(200)).await;
        assert!(none(&mut posted));
        session.viewer_stats = {
            let mut s = crate::viewer_stats::Schedule::default();
            let ago = Instant::now().checked_sub(crate::viewer_stats::SEND_PERIOD).expect("uptime");
            s.sent(ago, 0, 0.0);
            s
        };
        session.tick();
        next(&mut posted).await;

        // and a last one at logout, before the LogoutRequest
        session.on_command(NetCommand::Logout);
        next(&mut posted).await;
        logout_request_from(&main).await;
        // none while the logout runs
        session.tick();
        tokio::time::sleep(Duration::from_millis(200)).await;
        assert!(none(&mut posted));
    }

    #[tokio::test]
    async fn script_dialog_replies_reach_the_original_simulator_with_exact_wire_fields() {
        let sock = Arc::new(UdpSocket::bind("127.0.0.1:0").await.expect("viewer socket"));
        let main = UdpSocket::bind("127.0.0.1:0").await.expect("main simulator");
        let neighbour = UdpSocket::bind("127.0.0.1:0").await.expect("object simulator");
        let main_addr = main.local_addr().expect("main address");
        let neighbour_addr = neighbour.local_addr().expect("object address");
        let (events, received) = crossbeam_channel::unbounded();
        let sh = test_shared(events);
        let sims = [(main_addr, Sim::new(main_addr, 10)), (neighbour_addr, Sim::new(neighbour_addr, 20))].into();
        let mut session = test_session(&sh, sock.clone(), sims, main_addr);
        sock.writable().await.expect("socket ready");
        let object = Uuid::from_u128(3);
        // Main-region HUD, neighbouring object's menu and a menu answered
        // after crossing all retain the actual packet sender.
        for (origin, current) in [(&main, main_addr), (&neighbour, main_addr), (&main, neighbour_addr)] {
            session.main = Some(current);
            let origin_addr = origin.local_addr().expect("origin");
            for channel in [i32::MIN, -42, 0, 42, i32::MAX] {
                let mut menu = ScriptDialog::default();
                menu.data.object_id = object;
                menu.data.chat_channel = channel;
                menu.data.object_name = str_field("HUD");
                menu.buttons = ["  Keep spaces  ", "✓ Sélection", " "]
                    .into_iter()
                    .map(|label| msgs::script_dialog::Buttons {
                        button_label: str_field(label),
                    })
                    .collect();
                // the owner's block on new simulators only: nil without it
                let owner = (channel > 0).then(|| Uuid::from_u128(0x0E));
                menu.owner_data = owner
                    .map(|owner_id| msgs::script_dialog::OwnerData { owner_id })
                    .into_iter()
                    .collect();
                let mut bytes = Vec::new();
                aurora_msg::build_packet(&menu, 1, true, false, &[], &mut bytes);
                session
                    .dispatch(origin_addr, &parse_packet(&bytes).expect("menu packet"))
                    .expect("dispatch menu");
                let NetEvent::ScriptDialog {
                    sender,
                    object_id,
                    owner_id,
                    channel: received_channel,
                    buttons,
                    ..
                } = received.try_recv().expect("menu event").1
                else {
                    panic!("script menu")
                };
                assert_eq!(sender, origin_addr);
                assert_eq!((object_id, received_channel), (object, channel));
                assert_eq!(owner_id, owner.unwrap_or_default());
                for (index, label) in buttons.into_iter().enumerate() {
                    session.on_command(NetCommand::ScriptDialogReply {
                        sender: Some(sender),
                        object_id,
                        channel,
                        index: index as i32,
                        label: label.clone(),
                    });
                    let mut datagram = [0; 1200];
                    let (size, _) = tokio::time::timeout(Duration::from_secs(2), origin.recv_from(&mut datagram))
                        .await
                        .expect("reply reaches menu sender")
                        .expect("reply packet");
                    let packet = parse_packet(&datagram[..size]).expect("reply datagram");
                    assert!(packet.reliable());
                    let reply: ScriptDialogReply = packet.decode().expect("dialog reply");
                    assert_eq!(reply.agent_data.agent_id, Uuid::from_u128(1));
                    assert_eq!(reply.agent_data.session_id, Uuid::from_u128(2));
                    assert_eq!(reply.data.object_id, object);
                    assert_eq!(reply.data.chat_channel, channel);
                    assert_eq!(reply.data.button_index, index as i32);
                    assert_eq!(reply.data.button_label, str_field(&label));
                    assert!(session.sims[&sender].circuit.is_unacked(packet.sequence));
                }
                let other = if origin_addr == main_addr { &neighbour } else { &main };
                assert!(other.try_recv_from(&mut [0; 1200]).is_err(), "no reply to the other simulator");
            }
        }
        // Avatar chat on negative channels (bridge discovery) is still
        // intentionally sent through the current simulator.
        session.main = Some(main_addr);
        session.on_command(NetCommand::ScriptDialogReply {
            sender: None,
            object_id: Uuid::from_u128(1),
            channel: -42,
            index: 0,
            label: "probe".into(),
        });
        let mut datagram = [0; 1200];
        tokio::time::timeout(Duration::from_secs(2), main.recv_from(&mut datagram))
            .await
            .expect("bridge probe reaches main")
            .expect("probe packet");
        // A closed source must never redirect an old menu's answer to main.
        session.sims.remove(&neighbour_addr);
        session.on_command(NetCommand::ScriptDialogReply {
            sender: Some(neighbour_addr),
            object_id: object,
            channel: -42,
            index: 0,
            label: "old menu".into(),
        });
        assert!(main.try_recv_from(&mut datagram).is_err());

        // Chat on a negative channel (a gesture's "/-4242 ping", #952) goes
        // as the agent's own dialog answer, as really_send_chat_from_viewer
        // does; a positive channel stays a ChatFromViewer.
        // An empty line (a gesture's bare "/-1234", #2095) still goes once.
        let long = "é".repeat(200);
        for (channel, message) in [(-4242, "ping"), (-1, long.as_str()), (5, "cmd"), (-1234, ""), (7, "")] {
            session.on_command(NetCommand::Chat {
                message: message.into(),
                channel,
                chat_type: ChatType::Normal,
            });
            let (size, _) = tokio::time::timeout(Duration::from_secs(2), main.recv_from(&mut datagram))
                .await
                .expect("channel chat reaches main")
                .expect("channel chat packet");
            let packet = parse_packet(&datagram[..size]).expect("channel chat datagram");
            assert!(packet.reliable());
            if channel < 0 {
                assert_eq!(packet.id, ScriptDialogReply::ID);
                let reply: ScriptDialogReply = packet.decode().expect("negative channel as a dialog answer");
                assert_eq!(reply.agent_data.agent_id, Uuid::from_u128(1));
                assert_eq!(reply.data.object_id, Uuid::from_u128(1));
                assert_eq!((reply.data.chat_channel, reply.data.button_index), (channel, 0));
                let label = field_str(&reply.data.button_label);
                assert!(label.len() <= 254 && message.starts_with(&label) && label.is_empty() == message.is_empty());
                assert_eq!(reply.data.button_label.len(), label.len() + 1, "kept its NUL");
            } else {
                assert_eq!(packet.id, ChatFromViewer::ID);
                let chat: ChatFromViewer = packet.decode().expect("positive channel chat");
                assert_eq!(
                    (chat.chat_data.channel, field_str(&chat.chat_data.message)),
                    (channel, message.to_owned())
                );
            }
        }

        // A line or an IM longer than 1023 bytes leaves as several messages
        // cut between words (LLIMModel::sendMessage), never truncated (#1925).
        let words = "word ".repeat(520);
        let words = words.trim_end();
        let friend = Uuid::from_u128(77);
        let mut large = [0; 4096];
        for im in [false, true] {
            session.on_command(if im {
                NetCommand::SendIm {
                    to: friend,
                    message: words.into(),
                }
            } else {
                NetCommand::Chat {
                    message: words.into(),
                    channel: 0,
                    chat_type: ChatType::Normal,
                }
            });
            let mut parts = Vec::new();
            for _ in 0..3 {
                let (size, _) = tokio::time::timeout(Duration::from_secs(2), main.recv_from(&mut large))
                    .await
                    .expect("message part reaches main")
                    .expect("message part packet");
                let packet = parse_packet(&large[..size]).expect("message part datagram");
                parts.push(if im {
                    let m: ImprovedInstantMessage = packet.decode().expect("IM part");
                    assert_eq!((m.message_block.to_agent_id, m.message_block.dialog), (friend, 0));
                    field_str(&m.message_block.message)
                } else {
                    let m: ChatFromViewer = packet.decode().expect("chat part");
                    field_str(&m.chat_data.message)
                });
            }
            assert!(parts.iter().all(|p| p.len() <= 1023 && p.ends_with("word")), "{im}");
            assert_eq!(parts.join(" "), words);
            assert!(main.try_recv_from(&mut large).is_err(), "three parts only");
        }
    }

    /// The next packets the region receives, decoded as `M`, past the
    /// others (pings, agent updates) until `n` of them arrived.
    pub(in crate::session) async fn received<M: Msg>(sim: &UdpSocket, n: usize) -> Vec<M> {
        let mut datagram = [0; 1500];
        let mut out = Vec::new();
        while out.len() < n {
            let (size, _) = tokio::time::timeout(Duration::from_secs(2), sim.recv_from(&mut datagram))
                .await
                .expect("the packet reaches the region")
                .expect("packet");
            let packet = parse_packet(&datagram[..size]).expect("datagram");
            if packet.id == M::ID {
                assert!(packet.reliable());
                out.push(packet.decode().expect("message"));
            }
        }
        out
    }
    /// A click (grab, release) and a spin go out once and unreliable, as the
    /// Legacy Viewer's lltoolgrab.cpp sends them (`sendMessage`): never kept
    /// for a resend (#4948).
    #[tokio::test]
    async fn clicks_and_spins_go_out_once_unreliable_like_the_legacy_viewer() {
        let sock = Arc::new(UdpSocket::bind("127.0.0.1:0").await.expect("viewer socket"));
        let sim = UdpSocket::bind("127.0.0.1:0").await.expect("simulator");
        let sim_addr = sim.local_addr().expect("simulator address");
        let (events, _received) = crossbeam_channel::unbounded();
        let sh = test_shared(events);
        let sims = [(sim_addr, Sim::new(sim_addr, 10))].into();
        let mut session = test_session(&sh, sock.clone(), sims, sim_addr);
        sock.writable().await.expect("socket ready");
        let object = Uuid::from_u128(7);
        let commands = [
            NetCommand::Touch { handle: 10, local_id: 42 },
            NetCommand::ObjectGrab {
                handle: 10,
                local_id: 42,
                offset: Vec3::ZERO,
                surface: TouchSurface::default(),
            },
            NetCommand::ObjectRelease {
                handle: 10,
                local_id: 42,
                surface: TouchSurface::default(),
            },
            NetCommand::Build(crate::build::BuildCmd::SpinStart {
                handle: 10,
                object_id: object,
            }),
            NetCommand::Build(crate::build::BuildCmd::SpinStop {
                handle: 10,
                object_id: object,
            }),
        ];
        // (Touch is a grab and a release: two packets)
        let expected = [
            "ObjectGrab",
            "ObjectDeGrab",
            "ObjectGrab",
            "ObjectDeGrab",
            "ObjectSpinStart",
            "ObjectSpinStop",
        ];
        for command in commands {
            session.on_command(command);
        }
        for name in expected {
            let mut datagram = [0; 1200];
            let (size, _) = tokio::time::timeout(Duration::from_secs(2), sim.recv_from(&mut datagram))
                .await
                .expect("the packet reaches the simulator")
                .expect("packet");
            let packet = parse_packet(&datagram[..size]).expect("datagram");
            let got = match name {
                "ObjectGrab" => packet.decode::<ObjectGrab>().map(|m| m.object_data.local_id == 42),
                "ObjectDeGrab" => packet.decode::<ObjectDeGrab>().map(|m| m.object_data.local_id == 42),
                "ObjectSpinStart" => packet.decode::<ObjectSpinStart>().map(|m| m.object_data.object_id == object),
                _ => packet.decode::<ObjectSpinStop>().map(|m| m.object_data.object_id == object),
            };
            assert!(got.is_ok_and(|ok| ok), "{name} in order");
            assert!(!packet.reliable(), "{name} is not reliable");
            assert!(
                !session.sims[&sim_addr].circuit.is_unacked(packet.sequence),
                "{name} is not kept for a resend"
            );
        }
        assert!(sim.try_recv_from(&mut [0; 1200]).is_err(), "nothing else");
    }

    /// A touch goes to the object's region, not to the agent's, and a long
    /// unlink leaves no prim out (LLSelectMgr::sendListToRegions: 254 a
    /// message).
    #[tokio::test]
    async fn object_commands_reach_their_region_whole() {
        let sock = Arc::new(UdpSocket::bind("127.0.0.1:0").await.expect("viewer socket"));
        let main = UdpSocket::bind("127.0.0.1:0").await.expect("the agent's region");
        let neighbour = UdpSocket::bind("127.0.0.1:0").await.expect("neighbour");
        let (main_addr, addr) = (main.local_addr().expect("address"), neighbour.local_addr().expect("address"));
        let (events, _received) = crossbeam_channel::unbounded();
        let sh = test_shared(events);
        let sims = [(main_addr, Sim::new(main_addr, 10)), (addr, Sim::new(addr, 20))].into();
        let mut session = test_session(&sh, sock.clone(), sims, main_addr);
        sock.writable().await.expect("socket ready");
        session.on_command(NetCommand::Touch { handle: 20, local_id: 42 });
        for id in [ObjectGrab::ID, ObjectDeGrab::ID] {
            let mut datagram = [0; 1500];
            let (size, _) = tokio::time::timeout(Duration::from_secs(2), neighbour.recv_from(&mut datagram))
                .await
                .expect("the packet reaches the object's region")
                .expect("packet");
            assert_eq!(parse_packet(&datagram[..size]).expect("datagram").id, id);
        }
        let prims: Vec<u32> = (1..=400).collect();
        session.on_command(NetCommand::Build(crate::build::BuildCmd::Delink {
            handle: 20,
            local_ids: prims.clone(),
        }));
        let messages: Vec<ObjectDelink> = received(&neighbour, 2).await;
        let sent: Vec<u32> = messages
            .iter()
            .flat_map(|m| m.object_data.iter().map(|o| o.object_local_id))
            .collect();
        assert_eq!(sent, prims);
        let ids: Vec<Uuid> = (1..=300).map(Uuid::from_u128).collect();
        session.on_command(NetCommand::Build(crate::build::BuildCmd::Undo {
            handle: 20,
            ids: ids.clone(),
            group_id: Uuid::nil(),
        }));
        let mut undone = Vec::new();
        while undone.len() < ids.len() {
            let messages: Vec<Undo> = received(&neighbour, 1).await;
            undone.extend(messages[0].object_data.iter().map(|o| o.object_id));
        }
        assert_eq!(undone, ids);
        assert!(main.try_recv_from(&mut [0; 1500]).is_err(), "nothing for the agent's region");
    }
}

#[cfg(test)]
mod interest_list_tests {
    use super::*;

    #[test]
    fn a_region_asked_for_everything_is_the_only_one() {
        use InterestListMode::{Capture360, Default};
        assert_eq!(interest_mode(Default, &[7], 7), Capture360);
        assert_eq!(interest_mode(Default, &[7], 8), Default);
        assert_eq!(interest_mode(Capture360, &[], 8), Capture360, "Area Search asks all of them");
        assert_eq!(interest_mode(Capture360, &[7], 7), Capture360);
    }

    /// A slow `360` post finishes before the `default` asked after it is
    /// sent, and the region ends on the latest mode.
    #[tokio::test]
    async fn interest_list_posts_are_ordered_and_end_on_the_latest() {
        let (tx, rx) = mpsc::unbounded_channel();
        let log = Arc::new(Mutex::new(Vec::new()));
        let seen = log.clone();
        let worker = tokio::spawn(interest_list_worker(rx, INTEREST_LIST_TIMEOUT, move |_url, mode| {
            let seen = seen.clone();
            async move {
                if mode == InterestListMode::Capture360 {
                    tokio::time::sleep(Duration::from_millis(60)).await;
                }
                seen.lock().push(mode);
            }
        }));
        tx.send(("u".into(), InterestListMode::Capture360)).expect("queue");
        tokio::time::sleep(Duration::from_millis(10)).await;
        tx.send(("u".into(), InterestListMode::Default)).expect("queue");
        drop(tx);
        worker.await.expect("worker");
        assert_eq!(*log.lock(), vec![InterestListMode::Capture360, InterestListMode::Default]);
    }

    /// A post that never answers is given up, and the mode asked after it
    /// (the closing `default`) is still sent.
    #[tokio::test]
    async fn a_post_with_no_reply_does_not_hold_the_next_mode() {
        let (tx, rx) = mpsc::unbounded_channel();
        let log = Arc::new(Mutex::new(Vec::new()));
        let seen = log.clone();
        let worker = tokio::spawn(interest_list_worker(rx, Duration::from_millis(50), move |_url, mode| {
            let seen = seen.clone();
            async move {
                if mode == InterestListMode::Capture360 {
                    std::future::pending::<()>().await;
                }
                seen.lock().push(mode);
            }
        }));
        tx.send(("u".into(), InterestListMode::Capture360)).expect("queue");
        tokio::time::sleep(Duration::from_millis(10)).await;
        tx.send(("u".into(), InterestListMode::Default)).expect("queue");
        drop(tx);
        worker.await.expect("worker");
        assert_eq!(*log.lock(), vec![InterestListMode::Default]);
    }

    /// Modes queued behind a post in flight fold into the last one.
    #[tokio::test]
    async fn queued_modes_fold_into_the_last() {
        let (tx, rx) = mpsc::unbounded_channel();
        for mode in [
            InterestListMode::Capture360,
            InterestListMode::Default,
            InterestListMode::Capture360,
        ] {
            tx.send(("u".into(), mode)).expect("queue");
        }
        drop(tx);
        let log = Arc::new(Mutex::new(Vec::new()));
        let seen = log.clone();
        interest_list_worker(rx, INTEREST_LIST_TIMEOUT, move |_url, mode| {
            let seen = seen.clone();
            async move { seen.lock().push(mode) }
        })
        .await;
        assert_eq!(*log.lock(), vec![InterestListMode::Capture360]);
    }
}

#[cfg(test)]
mod login_cancel_tests {
    use super::*;
    use std::time::Duration;

    /// A login stuck on a server that never answers ends at once on a
    /// cancel by hand (#5035): `LoginCanceled`, the request dropped, no
    /// `LoginFailed` and no 90-second wait.
    #[tokio::test]
    async fn a_login_waiting_for_the_server_ends_on_a_cancel() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("listener");
        let url = format!("http://{}/login", listener.local_addr().expect("address"));
        let (held_tx, mut held_rx) = tokio::sync::mpsc::unbounded_channel();
        tokio::spawn(async move {
            // accept and hold the connections, never answering
            while let Ok((socket, _)) = listener.accept().await {
                if held_tx.send(socket).is_err() {
                    return;
                }
            }
        });
        let (tx, rx) = crossbeam_channel::unbounded();
        let sh = super::script_dialog_tests::test_shared(tx);
        let req = LoginRequest {
            login_uri: url,
            username: "synthetic".into(),
            password: "x".into(),
            start: login::StartLocation::Last,
            agree_to_tos: false,
            read_critical: false,
            mfa_token: String::new(),
            mfa_hash: String::new(),
            mac: String::new(),
            id0: String::new(),
            last_exec: Default::default(),
            platform: Default::default(),
            accepted_next_servers: Vec::new(),
            accepted_unencrypted: Vec::new(),
        };
        let (_cmd_tx, mut cmd_rx) = mpsc::unbounded_channel();
        let started = Instant::now();
        let attempt = sh.login_cancel.send();
        assert_eq!(sh.login_cancel.next_attempt(), attempt);
        let session = run_session(&sh, req, attempt, &mut cmd_rx);
        let cancel = async {
            // the request has reached the server: the session waits for it
            let mut socket = held_rx.recv().await.expect("the login reached the server");
            sh.login_cancel.cancel();
            // the dropped request closes its connection
            let mut buf = [0u8; 4096];
            loop {
                match tokio::io::AsyncReadExt::read(&mut socket, &mut buf).await {
                    Ok(0) | Err(_) => break,
                    Ok(_) => {}
                }
            }
        };
        let ((), ()) = tokio::time::timeout(Duration::from_secs(20), async { tokio::join!(session, cancel) })
            .await
            .expect("the cancel ends the session and its request");
        assert!(started.elapsed() < Duration::from_secs(20));
        let events: Vec<NetEvent> = rx.try_iter().map(|(_, e)| e).collect();
        assert!(matches!(events.last(), Some(NetEvent::LoginCanceled)), "{events:?}");
        assert!(
            !events
                .iter()
                .any(|e| matches!(e, NetEvent::LoginFailed { .. } | NetEvent::LoggedIn(_))),
            "{events:?}"
        );
    }
}

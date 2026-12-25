// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   [Firestorm] newview/llagentlanguage.cpp, newview/llagentlanguage.h,
//     newview/llappcorehttp.cpp, newview/llappcorehttp.h,
//     newview/llviewermessage.cpp, newview/llviewermessage.h
//     Copyright (C) 2010-2014, Linden Research, Inc.
//     originally LGPL 2.1 only
//   [Second Life viewer] newview/llappcorehttp.cpp,
//     llcorehttp/_httplibcurl.cpp
//     Copyright (C) 2012-2014, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Aurora Viewer network layer: login, UDP circuits, capabilities, event
//! queue and HTTP asset fetching, running on a dedicated tokio runtime.

pub mod abuse_report;
mod agent_update;
mod attachment_detach;
pub mod bridge;
pub mod build;
pub mod caps;
mod chat_reply;
pub mod chat_service;
pub mod circuit;
mod circuit_socket;
pub mod connectivity;
mod curl_url;
pub mod currency;
pub mod estate;
pub mod experience;
pub mod fetch;
mod fetch_hosts;
mod fetch_pace;
pub mod freeze;
pub mod god;
pub mod group_money;
pub mod groups;
pub mod home;
pub mod http_body;
mod im_reply;
pub mod inventory;
pub mod land;
pub mod land_tool;
pub mod local_bakes;
pub mod login;
mod login_cancel;
pub mod lsl_syntax;
pub mod message_split;
pub mod objcache;
pub mod objects;
mod offer_hosts;
pub mod offline_im;
pub mod open_region;
pub mod outfits;
mod packet_loss;
pub mod pathfinding;
pub mod postcard;
pub mod probe;
pub mod profile;
pub mod region_restart;
pub mod release_notes;
pub mod render_info;
pub mod script_controls;
pub mod scripts;
pub mod search;
mod session;
pub mod sim_console;
mod sim_tls;
pub mod slm;
pub mod social;
pub mod stats;
pub mod task_inventory;
pub mod teleport_access;
pub mod teleport_failed;
pub mod terrain;
#[cfg(test)]
mod test_http;
pub mod text_validation;
pub mod throttle;
pub mod trans;
pub mod transition;
pub mod types;
pub mod url_floater;
pub mod user_info;
pub mod viewer_stats;
pub mod voice_moderation;
pub mod worn_trace;
pub mod xmlrpc;

pub use fetch::{FetchRequest, FetchResult, Fetcher, Lane};
pub use login::{LoginRequest, LoginResponse, StartLocation};
pub use profile::{AvatarProfile, ClassifiedInfo, ParcelSummary, PickInfo, ProfileGroup};
pub use sim_tls::{
    AnchorSubject, ExtraAnchor, ExtraAnchors, Refusal, describe_extra_anchors, install_extra_anchors, installed_extra_anchors,
};
pub use social::{CallMethod, GroupMembership, HistoryLine, MuteListSource, SessionAgent, SessionInvite, SessionMethod, VoiceInvite};
pub use stats::{NetStats, NetStatsSnapshot};
pub use types::*;

use fetch_hosts::AssetClients;
use parking_lot::Mutex;
use std::sync::Arc;
use tokio::sync::mpsc;

/// The session's side of the event channel: every event leaves with the
/// time it was sent, so the viewer can tell how long it waited.
#[derive(Clone)]
pub(crate) struct EventSender(crossbeam_channel::Sender<(std::time::Instant, NetEvent)>);

impl EventSender {
    /// False once the viewer is gone.
    pub(crate) fn send(&self, ev: NetEvent) -> bool {
        self.0.send((std::time::Instant::now(), ev)).is_ok()
    }

    /// Events the viewer has not taken yet.
    pub(crate) fn waiting(&self) -> usize {
        self.0.len()
    }
}

/// Handle owned by the viewer: send commands, poll events.
pub struct NetClient {
    rt: tokio::runtime::Runtime,
    cmd_tx: mpsc::UnboundedSender<NetCommand>,
    /// Events of the session, each with the time the network side sent it.
    pub events: crossbeam_channel::Receiver<(std::time::Instant, NetEvent)>,
    pub controls: Arc<Mutex<AgentControls>>,
    /// The controls last handed to the session as a command.
    pushed_controls: Mutex<AgentControls>,
    pub stats: Arc<NetStats>,
    pub fetcher: Fetcher,
    pub fetch_results: crossbeam_channel::Receiver<FetchResult>,
    /// `AURORA_FETCH_SLOTS` holds the downloads for this launch.
    fetch_slots_fixed: bool,
    object_cache_dir: Arc<Mutex<Option<std::path::PathBuf>>>,
    agent_language: Arc<Mutex<(String, bool)>>,
    /// Bandwidth setting, in kb/s (throttle.rs).
    bandwidth_kbps: Arc<std::sync::atomic::AtomicU32>,
    caps_http: reqwest::Client,
    /// For what is not capability traffic: no extra trust anchor (`web_http`).
    web_http: reqwest::Client,
    /// The viewer's part of Linden Lab's viewer statistics (viewer_stats.rs).
    viewer_stats: Arc<Mutex<viewer_stats::ViewerSide>>,
    viewer_stats_posts: Arc<viewer_stats::PostsInFlight>,
    /// The avatars the viewer sees, for the regions' render info (render_info.rs).
    seen_avatars: Arc<Mutex<Vec<render_info::SeenAvatar>>>,
    /// The cancel of the login in progress (`cancel_login`).
    login_cancel: Arc<login_cancel::LoginCancel>,
}

#[derive(Debug, thiserror::Error)]
pub enum NetError {
    #[error("io: {0}")]
    Io(#[from] std::io::Error),
    #[error("http client: {0}")]
    Http(String),
}

/// The TLS configuration of every client of the simulator's capability
/// traffic (capabilities, assets, bridge, release notes): sim_tls.rs has the
/// rules, the user's extra trust anchors (`proxy.extra_ca_pem`) among them.
pub(crate) fn simulator_tls() -> Result<rustls::ClientConfig, NetError> {
    sim_tls::client_config().map_err(|e| NetError::Http(format!("simulator TLS: {e}")))
}

/// The same rules without the extra trust anchors, for the web hosts the
/// viewer reaches (map tiles, the OpenID cookie, media type probes).
pub(crate) fn web_tls() -> Result<rustls::ClientConfig, NetError> {
    sim_tls::web_client_config().map_err(|e| NetError::Http(format!("simulator TLS: {e}")))
}

/// How many asset downloads may be under way at once.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum AssetConnections {
    /// Follow the link (`fetch_pace.rs`): from 24 up to 192 while it keeps
    /// up. Aurora's default. Fewer to another grid's host (`fetch_hosts.rs`),
    /// in this mode and in `Limited`.
    #[default]
    Adaptive,
    /// A fixed 24 requests and at most 32 kept connections per host, like
    /// the Legacy Viewer's bounded llcorehttp policy
    /// (`LLAppCoreHttp::init_data`, llappcorehttp.cpp). Some network
    /// adapter drivers lose the link until a reboot under the adaptive
    /// pace's connections (#1545, #1546).
    Limited,
    /// The user's own number, whatever the grid: it replaces the pace, and
    /// the limits of another grid's hosts (`fetch_hosts.rs`).
    ///
    /// **Different from the Second Life viewer**, which has a setting per
    /// kind of asset (`TextureFetchConcurrency`, `Mesh2MaxConcurrentRequests`,
    /// `init_data` in llappcorehttp.cpp), each for connections of its own:
    /// Aurora's downloads share one queue, so one number bounds them all.
    Custom(usize),
}

/// The range of a custom number of downloads at once: up to what the
/// adaptive pace may reach.
pub const CUSTOM_FETCH_SLOTS: std::ops::RangeInclusive<usize> = 2..=fetch_pace::MAX;

impl AssetConnections {
    /// The requests under way at once; None: they follow the link.
    fn fixed(self) -> Option<usize> {
        match self {
            AssetConnections::Adaptive => None,
            AssetConnections::Limited => Some(LIMITED_FETCH_SLOTS),
            AssetConnections::Custom(n) => Some(n),
        }
    }

    /// For the log.
    fn describe(self) -> String {
        let others = fetch_hosts::describe();
        match self {
            AssetConnections::Adaptive => format!(
                "adaptive ({} to {} requests at once), at most {others}",
                fetch_pace::MIN,
                fetch_pace::MAX
            ),
            AssetConnections::Limited => format!("limited to {LIMITED_FETCH_SLOTS} requests at once, at most {others}"),
            AssetConnections::Custom(n) => format!("custom, {n} requests at once whatever the host"),
        }
    }
}

/// Idle connections the capabilities client keeps per simulator between
/// requests: the Second Life viewer's whole pool for ordinary capability
/// requests (`AP_DEFAULT`, 8 connections, `LLAppCoreHttp::init_data`,
/// llappcorehttp.cpp), so that a burst to one simulator reuses them. Each
/// request under way still has a connection of its own (HTTP/1.1), and each
/// region's event queue poll holds one (#3626).
const CAPS_IDLE_PER_HOST: usize = 8;

/// How long the capabilities client keeps an idle connection, where reqwest
/// keeps it 90 s. The Second Life viewer's curl (7.54.1) keeps its idle
/// connections with no age limit, but its pools hold at most 8 connections
/// in all, whatever the number of simulators (CURLMOPT_MAX_TOTAL_CONNECTIONS,
/// `HttpLibcurl::policyUpdated`, _httplibcurl.cpp); reqwest can only bound
/// them per host, so with a dozen neighbouring simulators their idle
/// connections are let go sooner instead. A region's render info request
/// goes out at the first 5 s scan after its 15 s (render_info.rs), up to
/// about 20 s after the last answer: 30 s keeps its connection open for it
/// instead of a new handshake with each simulator every 20 s (#3626).
const CAPS_IDLE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(30);

/// The connection pool of the capabilities client, and of the web client
/// beside it (`web_http`): `CAPS_IDLE_PER_HOST` connections kept per host,
/// for `idle_timeout` (`CAPS_IDLE_TIMEOUT`; a test passes a shorter one).
fn caps_pool(builder: reqwest::ClientBuilder, idle_timeout: std::time::Duration) -> reqwest::ClientBuilder {
    builder.pool_max_idle_per_host(CAPS_IDLE_PER_HOST).pool_idle_timeout(idle_timeout)
}

/// Requests under way at once in the limited mode.
pub const LIMITED_FETCH_SLOTS: usize = 24;

/// The profile that built the viewer, as the measurement variables see it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Build {
    /// `dev`, `ci` or `debugging`.
    Development,
    /// `release`: what users run.
    Published,
}

/// The viewer was built with a development profile (`set_development_build`).
static DEVELOPMENT: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Tells the network the viewer's build profile, at start, before any
/// client: `AURORA_THROTTLE_MAX_KBPS` and `AURORA_FETCH_SLOTS` are read by
/// development builds only.
pub fn set_development_build(on: bool) {
    DEVELOPMENT.store(on, std::sync::atomic::Ordering::Relaxed);
}

fn build() -> Build {
    if DEVELOPMENT.load(std::sync::atomic::Ordering::Relaxed) {
        return Build::Development;
    }

    Build::Published
}

/// `AURORA_FETCH_SLOTS` read for this launch.
fn fetch_slots_override() -> Option<usize> {
    fetch_slots_from(std::env::var("AURORA_FETCH_SLOTS").ok().as_deref(), build())
}

/// `AURORA_FETCH_SLOTS=<n>` (1 to 256): the requests under way at once
/// fixed for one launch, to compare, whatever the mode. A measurement
/// variable (docs/TESTING.md): a published build ignores it.
fn fetch_slots_from(value: Option<&str>, build: Build) -> Option<usize> {
    if build == Build::Published {
        return None;
    }

    match value.map(|v| v.trim().parse::<usize>()) {
        Some(Ok(n)) if (1..=256).contains(&n) => {
            log::info!("asset fetch: {n} requests at once (AURORA_FETCH_SLOTS)");
            Some(n)
        }
        Some(_) => {
            log::warn!("AURORA_FETCH_SLOTS: expected 1 to 256, ignored");
            None
        }
        None => None,
    }
}

/// The HTTP client of the tests that talk to a local `127.0.0.1` server.
/// `reqwest::Client::new()` reads `http_proxy` / `https_proxy` from the
/// environment and sends the loopback requests to that proxy: the tests then
/// fail or wait for ever (#3903). The viewer's own clients (`NetClient::new`)
/// keep the user's proxy.
#[cfg(test)]
pub(crate) fn test_http_client() -> reqwest::Client {
    reqwest::Client::builder().no_proxy().build().expect("HTTP client")
}

impl NetClient {
    pub fn new(asset_connections: AssetConnections) -> Result<NetClient, NetError> {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(3)
            .thread_name("aurora-net")
            .enable_all()
            .build()?;
        // Login (public host): standard verification, plus Linden Lab's own CA.
        let ll_ca = reqwest::Certificate::from_pem_bundle(include_bytes!("../lindenlab.pem")).unwrap_or_default();
        let http = aurora_proxy::http_client(|b| {
            b.user_agent(aurora_version::user_agent())
                .connect_timeout(std::time::Duration::from_secs(15))
                .tls_certs_merge(ll_ca.clone())
        })
        .map_err(|e| NetError::Http(e.to_string()))?;
        // The login request itself: the same, with redirects to the same
        // server only (login::next_server decides on the others).
        let login_http = aurora_proxy::http_client(|b| {
            b.user_agent(aurora_version::user_agent())
                .connect_timeout(std::time::Duration::from_secs(15))
                .tls_certs_merge(ll_ca)
                .redirect(login::redirect_policy())
        })
        .map_err(|e| NetError::Http(e.to_string()))?;
        // Capabilities / assets: Linden Lab's CA for any simulator name (as
        // llcorehttp, mVerifyHost = false), public authorities and the
        // user's extra authorities (proxy.extra_ca_pem) only for the host's
        // own name (sim_tls.rs).
        let caps_tls = simulator_tls()?;
        let caps_http = aurora_proxy::http_client(|b| {
            caps_pool(b, CAPS_IDLE_TIMEOUT)
                .user_agent(aurora_version::user_agent())
                .connect_timeout(std::time::Duration::from_secs(15))
                .tls_backend_preconfigured(caps_tls)
        })
        .map_err(|e| NetError::Http(e.to_string()))?;
        // Web hosts (map tiles, the OpenID cookie of the login, the media
        // type probes of parcel media): the same, but an extra authority
        // never vouches for them. Its pool has the settings of the
        // capabilities client's (`caps_pool`: the two clients share the
        // limits, not the connections), the ones these requests had before
        // they got a client of their own.
        let web_tls = web_tls()?;
        let web_http = aurora_proxy::http_client(|b| {
            caps_pool(b, CAPS_IDLE_TIMEOUT)
                .user_agent(aurora_version::user_agent())
                .connect_timeout(std::time::Duration::from_secs(15))
                .tls_backend_preconfigured(web_tls)
        })
        .map_err(|e| NetError::Http(e.to_string()))?;
        let (cmd_tx, mut cmd_rx) = mpsc::unbounded_channel::<NetCommand>();
        let (ev_tx, ev_rx) = crossbeam_channel::unbounded();
        let controls = Arc::new(Mutex::new(AgentControls::default()));
        let stats = Arc::new(NetStats::default());
        let object_cache_dir = Arc::new(Mutex::new(None));
        let bandwidth_kbps = Arc::new(std::sync::atomic::AtomicU32::new(throttle::DEFAULT_KBPS as u32));
        let agent_language = Arc::new(Mutex::new((aurora_i18n::grid_language().to_owned(), true)));
        let viewer_stats = Arc::new(Mutex::new(viewer_stats::ViewerSide::default()));
        let viewer_stats_posts = Arc::new(viewer_stats::PostsInFlight::default());
        let seen_avatars = Arc::new(Mutex::new(Vec::new()));
        // Asset GETs (ViewerAsset, bake service): same trust as the caps,
        // but like Firestorm's llcorehttp GET (curl without
        // CURLOPT_ENCODING): no Accept-Encoding and no transparent
        // decoding, a 30 s connect timeout and up to 10 redirects. Some
        // assets are served with an odd Content-Encoding that must not
        // make the fetch fail.
        let slots_override = fetch_slots_override();
        // (the override lifts the other grids' limits too, to compare)
        let mode = slots_override.map_or(asset_connections, AssetConnections::Custom);
        if slots_override.is_none() {
            log::info!("asset fetch: {}", mode.describe());
        }
        let asset_tls = simulator_tls()?;
        let asset_client = |pool: &dyn Fn(reqwest::ClientBuilder) -> reqwest::ClientBuilder| {
            aurora_proxy::http_client(|b| {
                // an answer that stops arriving is given up long before a mesh's
                // transfer timeout (fetch::STALL_TIMEOUT)
                fetch::cut_when_stalled(
                    pool(b)
                        .user_agent(aurora_version::user_agent())
                        .connect_timeout(std::time::Duration::from_secs(30))
                        .gzip(false)
                        .redirect(reqwest::redirect::Policy::limited(10))
                        .tls_backend_preconfigured(asset_tls.clone()),
                    fetch::STALL_TIMEOUT,
                )
            })
            .map_err(|e| NetError::Http(e.to_string()))
        };
        // (connections kept for every request a mode may have)
        let most = fetch_pace::MAX.max(slots_override.unwrap_or_default());
        let clients = AssetClients::build(most, asset_client)?;
        let (fetcher, fetch_results) = Fetcher::paced(rt.handle(), clients, mode, stats.clone());

        let shared_caps_http = caps_http.clone();
        let login_cancel = Arc::new(login_cancel::LoginCancel::default());
        let shared = session::Shared {
            http,
            login_http,
            caps_http,
            events: EventSender(ev_tx),
            controls: controls.clone(),
            stats: stats.clone(),
            object_cache_dir: object_cache_dir.clone(),
            agent_language: agent_language.clone(),
            bandwidth_kbps: bandwidth_kbps.clone(),
            viewer_stats: viewer_stats.clone(),
            viewer_stats_posts: viewer_stats_posts.clone(),
            seen_avatars: seen_avatars.clone(),
            login_cancel: login_cancel.clone(),
        };
        rt.spawn(async move {
            while let Some(cmd) = cmd_rx.recv().await {
                match cmd {
                    NetCommand::Login(req) => {
                        let attempt = shared.login_cancel.next_attempt();
                        session::run_session(&shared, *req, attempt, &mut cmd_rx).await;
                    }
                    // Session-scoped offers cannot be submitted offline. Drop the receipt
                    // without exposing a login session or inventory bucket in diagnostics.
                    NetCommand::OfferInventory { .. } | NetCommand::CheckInventoryOffer { .. } => {}
                    // (the offline demo moves its agent every frame)
                    NetCommand::AgentControls(_) | NetCommand::ForceAgentUpdate => {}
                    other => log::debug!("ignoring command while offline: {other:?}"),
                }
            }
        });

        Ok(NetClient {
            rt,
            cmd_tx,
            events: ev_rx,
            controls,
            pushed_controls: Mutex::new(AgentControls::default()),
            stats,
            fetcher,
            fetch_results,
            fetch_slots_fixed: slots_override.is_some(),
            object_cache_dir,
            bandwidth_kbps,
            agent_language,
            caps_http: shared_caps_http,
            web_http,
            viewer_stats,
            viewer_stats_posts,
            seen_avatars,
            login_cancel,
        })
    }

    /// Before the process ends: wait, `timeout` at most, for the viewer
    /// statistics reports still being posted (the last one leaves with the
    /// logout). Returns at once when none is; true when they all finished.
    pub fn wait_viewer_stats(&self, timeout: std::time::Duration) -> bool {
        self.viewer_stats_posts.wait(timeout)
    }

    /// The viewer's part of the next viewer statistics report, refreshed
    /// about once a second; the session posts it on its own schedule
    /// (viewer_stats.rs).
    pub fn set_viewer_stats(&self, side: viewer_stats::ViewerSide) {
        *self.viewer_stats.lock() = side;
    }

    /// The avatars the viewer sees, refreshed every few seconds: the
    /// session reports them to their regions on its own schedule
    /// (render_info.rs).
    pub fn set_seen_avatars(&self, avatars: Vec<render_info::SeenAvatar>) {
        *self.seen_avatars.lock() = avatars;
    }

    /// Directory for the per-region object caches (None disables them);
    /// applies to the next session.
    pub fn set_object_cache_dir(&self, dir: Option<std::path::PathBuf>) {
        *self.object_cache_dir.lock() = dir;
    }

    /// The most the simulators may send, all channels together, in kb/s
    /// (Firestorm's `ThrottleBandwidthKBPS`); a session under way asks its
    /// simulator for it within a tick.
    pub fn set_bandwidth(&self, kbps: f32) {
        let kbps = kbps.clamp(*throttle::SETTING_KBPS.start(), *throttle::SETTING_KBPS.end());
        self.bandwidth_kbps.store(kbps as u32, std::sync::atomic::Ordering::Relaxed);
    }

    /// How many asset downloads may be under way at once, from now on; those
    /// under way finish. Nothing changes while `AURORA_FETCH_SLOTS` holds
    /// them for this launch.
    pub fn set_asset_connections(&self, mode: AssetConnections) {
        if !self.fetch_slots_fixed {
            self.fetcher.set_connections(mode);
        }
    }

    /// LLAgentLanguage::update: keep the choice offline and refresh the sim.
    pub fn set_agent_language(&self, language: &str, public: bool) {
        let next = (language.to_owned(), public);
        let mut saved = self.agent_language.lock();
        if *saved != next {
            *saved = next;
            drop(saved);
            self.send(NetCommand::UpdateAgentLanguage);
        }
    }

    /// Controls of this frame, sent by the session with its next AgentUpdate.
    /// A change of their flags (a key pressed or released) is timed until
    /// that update leaves (`NetStats::take_peaks`).
    ///
    /// The session reads them on its own tick, which is enough for the
    /// keep-alive; what must leave sooner is handed to it right away: every
    /// change of the flags, in order, and whatever moved past the thresholds
    /// of `send_agent_update` since the last hand-over (the session then
    /// applies its limit of 125 updates a second).
    pub fn set_controls(&self, c: AgentControls) {
        let flags_changed = {
            let mut controls = self.controls.lock();
            let changed = c.control_flags != controls.control_flags;
            self.stats.note_controls(changed);
            *controls = c;
            changed
        };
        let mut pushed = self.pushed_controls.lock();
        if flags_changed || c.update_worthy(&pushed) {
            *pushed = c;
            self.send(NetCommand::AgentControls(c));
        }
    }

    pub fn send(&self, cmd: NetCommand) {
        let _ = self.cmd_tx.send(cmd);
    }

    /// Send a login. A cancel asked before it does not cover it: the next
    /// `cancel_login` does.
    pub fn login(&self, req: LoginRequest) {
        self.login_cancel.send();
        self.send(NetCommand::Login(Box::new(req)));
    }

    /// Stop the logins sent so far while they wait for the proxy or the
    /// login server (or still wait in the queue): such a session ends with
    /// `NetEvent::LoginCanceled`, sending nothing. Once the login has its answer this does nothing: the
    /// session is then ended by a `NetCommand::Logout` (#5035).
    pub fn cancel_login(&self) {
        self.login_cancel.cancel();
    }

    pub fn runtime(&self) -> &tokio::runtime::Handle {
        self.rt.handle()
    }

    /// HTTP client for the simulator's capabilities (the voice provisioning
    /// and signalling ones, the postcard and legacy materials ones too). It
    /// trusts the extra authorities of `proxy.extra_ca_pem`, as the asset,
    /// bridge and release notes clients do (`simulator_tls`), and follows
    /// the redirects of a capability under the same rules. Never for a web
    /// address: that is `web_http`.
    /// Its requests run on [`NetClient::runtime`]: a connection opened from a
    /// runtime that ends fails under the request that reuses it, an event
    /// queue poll included.
    pub fn caps_http(&self) -> reqwest::Client {
        self.caps_http.clone()
    }

    /// HTTP client for web hosts that are not capabilities: the map tiles,
    /// the login's OpenID cookie, the media type probes of parcel media.
    /// The simulator rules of `caps_http`, with no extra trust anchor.
    pub fn web_http(&self) -> reqwest::Client {
        self.web_http.clone()
    }
}

#[cfg(test)]
mod asset_limit_tests {
    use super::*;

    #[test]
    fn each_mode_has_its_number_and_the_log_says_it() {
        assert_eq!(AssetConnections::Adaptive.fixed(), None);
        assert_eq!(AssetConnections::Limited.fixed(), Some(24));
        assert_eq!(AssetConnections::Custom(7).fixed(), Some(7));
        assert_eq!(CUSTOM_FETCH_SLOTS, 2..=192);

        let others = "at most 18 requests at once per host and 34 in all outside Second Life and this computer";
        assert_eq!(
            AssetConnections::Adaptive.describe(),
            format!("adaptive (24 to 192 requests at once), {others}")
        );
        assert_eq!(
            AssetConnections::Limited.describe(),
            format!("limited to 24 requests at once, {others}")
        );
        // (the other grids' limits do not hold with a custom number)
        assert_eq!(
            AssetConnections::Custom(60).describe(),
            "custom, 60 requests at once whatever the host"
        );
    }

    #[test]
    fn a_published_build_ignores_the_fetch_slots_variable() {
        assert_eq!(fetch_slots_from(Some("256"), Build::Development), Some(256));
        assert_eq!(fetch_slots_from(Some("256"), Build::Published), None);
    }
}

#[cfg(test)]
mod caps_pool_tests {
    use super::*;

    /// After a burst of 40 requests at once, the capabilities client keeps
    /// `CAPS_IDLE_PER_HOST` of the 40 connections open, then none once they
    /// have been idle for its timeout; in between, a request reuses one
    /// (#3626).
    #[tokio::test]
    async fn the_capabilities_client_lets_its_idle_connections_go() {
        use std::sync::atomic::Ordering;
        use std::time::Duration;
        let (addr, counts) = crate::test_http::keep_alive_server(Duration::from_millis(50)).await;
        let idle = Duration::from_secs(1);
        let http = caps_pool(reqwest::Client::builder().no_proxy(), idle).build().expect("HTTP client");
        let url = format!("http://{addr}/cap");
        let mut burst = tokio::task::JoinSet::new();
        for _ in 0..40 {
            let (http, url) = (http.clone(), url.clone());
            burst.spawn(async move { http.get(url).send().await?.bytes().await });
        }
        while let Some(reply) = burst.join_next().await {
            assert_eq!(reply.expect("request").expect("reply").as_ref(), b"ok");
        }
        assert!(
            counts.accepted.load(Ordering::SeqCst) > CAPS_IDLE_PER_HOST,
            "a connection per request"
        );
        // the connections are back in the pool, well within the timeout
        tokio::time::sleep(Duration::from_millis(100)).await;
        let accepted = counts.accepted.load(Ordering::SeqCst);
        let reply = http.get(&url).send().await.expect("request").bytes().await.expect("reply");
        assert_eq!(reply.as_ref(), b"ok");
        assert_eq!(counts.accepted.load(Ordering::SeqCst), accepted, "an idle connection reused");
        let open = || counts.open.load(Ordering::SeqCst);
        assert!(
            crate::test_http::eventually(Duration::from_millis(500), || open() <= CAPS_IDLE_PER_HOST).await,
            "{} kept open",
            open()
        );
        assert!(
            crate::test_http::eventually(idle * 2 + Duration::from_secs(2), || open() == 0).await,
            "{} still open after the idle timeout",
            open()
        );
    }
}

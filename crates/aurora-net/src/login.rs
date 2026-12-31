// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   [Firestorm] newview/fsgridhandler.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     Copyright (C) 2012, arminweatherwax
//     Authors: James Cook, Richard Nelson
//     originally LGPL 2.1 only
//   [Firestorm] newview/fsgridhandler.h
//     Copyright (C) 2010, Linden Research, Inc.
//     Copyright (C) 2012, arminweatherwax
//     Authors: James Cook
//     originally LGPL 2.1 only
//   [Firestorm] newview/llappviewer.cpp, newview/llappviewer.h,
//   viewer_components/login/lllogin.cpp, viewer_components/login/lllogin.h,
//   newview/lllogininstance.cpp, newview/lllogininstance.h,
//   newview/llmachineid.cpp, newview/llmachineid.h, llcommon/llsys.cpp,
//   newview/llviewerregion.cpp, newview/llviewerregion.h,
//   newview/llxmlrpctransaction.cpp, newview/llxmlrpctransaction.h
//     Copyright (C) 2010-2026, Linden Research, Inc.
//     originally LGPL 2.1 only
//   [Second Life viewer] newview/llpanellogin.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//   [Firestorm] newview/fspanellogin.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//   [Second Life viewer] llcorehttp/_httpoprequest.cpp
//     Copyright (C) 2012-2014, Linden Research, Inc.
//     originally LGPL 2.1 only
//   [Second Life viewer] llxml/llxmlnode.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     Author: Tom Yedwab
//     originally LGPL 2.1 only
//   [Second Life viewer] newview/app_settings/settings.xml
//     no copyright line in the file
//     originally the sources' LICENSE (LGPL 2.1)
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! XML-RPC login (`login_to_simulator`), modelled on
//! `newview/lllogininstance.cpp`.

use crate::http_body;
use crate::xmlrpc;
use aurora_llsd::{Llsd, Map};
use glam::Vec3;
use std::net::Ipv4Addr;
use uuid::Uuid;

pub const SL_MAIN_GRID: &str = "https://login.agni.lindenlab.com/cgi-bin/login.cgi";
pub const SL_BETA_GRID: &str = "https://login.aditi.lindenlab.com/cgi-bin/login.cgi";

pub const CHANNEL: &str = "Aurora Viewer";

/// How long one login request may take, from the connection to the last
/// byte of the reply: LoginSRVTimeout (90 s by default,
/// indra/newview/app_settings/settings.xml), which
/// LLLoginInstance::constructAuthParams (indra/newview/lllogininstance.cpp)
/// hands to each XML-RPC request as its whole transfer timeout
/// (LLXMLRPCTransaction::Impl::init, indra/newview/llxmlrpctransaction.cpp),
/// with no retry (LOGIN_MAX_RETRIES = 0). Without it a request that stalls
/// (a network that changed under it, a server that accepts and never
/// answers) waited for the system's own TCP timeout, minutes (#5035).
pub const LOGIN_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(90);

#[derive(Debug, Clone)]
pub enum StartLocation {
    Last,
    Home,
    Region { name: String, x: u32, y: u32, z: u32 },
}

impl StartLocation {
    pub fn to_login_string(&self) -> String {
        match self {
            StartLocation::Last => "last".into(),
            StartLocation::Home => "home".into(),
            StartLocation::Region { name, x, y, z } => format!("uri:{name}&{x}&{y}&{z}"),
        }
    }
}

#[derive(Debug, Clone)]
pub struct LoginRequest {
    pub login_uri: String,
    /// "First Last" or a single username (last name "Resident").
    pub username: String,
    pub password: String,
    pub start: StartLocation,
    pub agree_to_tos: bool,
    pub read_critical: bool,
    pub mfa_token: String,
    pub mfa_hash: String,
    /// The device ids of LLLoginInstance::constructAuthParams
    /// (lllogininstance.cpp:232, 239), hashed by the viewer.
    pub mac: String,
    pub id0: String,
    /// How the previous session of this account ended.
    pub last_exec: LastExec,
    /// The system the viewer runs on, read by the viewer.
    pub platform: Platform,
    /// The other login servers (`login_authority`) the user agreed to
    /// continue this login on (`LoginError::NextServer`).
    pub accepted_next_servers: Vec<String>,
    /// The login servers (`login_authority`) the user agreed to log in to
    /// without encryption (`LoginError::Unencrypted`).
    pub accepted_unencrypted: Vec<String>,
}

/// The system a login names (LLAppViewer::init's setPlatformInfo with
/// LLOSInfo, indra/llcommon/llsys.cpp): `platform_version`, the dotted
/// "major.minor.build" of getOSVersionString, and `platform_string`, the
/// short name of getOSStringSimple. Read by the viewer, which has the
/// system probe; an unknown version is left out of the request.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Platform {
    pub version: String,
    pub name: String,
}

impl Platform {
    /// Windows from its build number (the registry's CurrentBuildNumber):
    /// every build from 10240 (Windows 10) on is NT 10.0, and LLOSInfo
    /// names builds from 22000 on Windows 11; "64-bit" on x86-64, as it
    /// adds for PROCESSOR_ARCHITECTURE_AMD64. Rust programs need Windows 10.
    pub fn windows(build: &str, x86_64: bool) -> Platform {
        let bits = if x86_64 { " 64-bit" } else { "" };
        match build.trim().parse::<u32>() {
            Ok(build) if build >= 10240 => Platform {
                version: format!("10.0.{build}"),
                name: format!("Microsoft Windows {}{bits}", if build >= 22000 { 11 } else { 10 }),
            },
            _ => Platform {
                version: String::new(),
                name: format!("Microsoft Windows{bits}"),
            },
        }
    }

    /// macOS from its product version ("14.5"): "14.5.0" and "macOS
    /// 14.5.0", as LLGetDarwinOSInfo's major, minor and bugfix numbers.
    pub fn macos(product: &str) -> Platform {
        match dotted(product) {
            Some(version) => Platform {
                name: format!("macOS {version}"),
                version,
            },
            None => Platform {
                version: String::new(),
                name: "macOS".into(),
            },
        }
    }

    /// Linux from its kernel release (uname's, "6.8.0-45-generic"): the
    /// version "6.8.0", and "Linux 6.8", LLOSInfo's name cut at the second
    /// dot. Deliberate difference: the Legacy Viewer's version on Linux is
    /// glibc's; the kernel's is the system's own.
    pub fn linux(release: &str) -> Platform {
        match dotted(release) {
            Some(version) => Platform {
                name: format!("Linux {}", version.rsplit_once('.').map_or(version.as_str(), |(head, _)| head)),
                version,
            },
            None => Platform {
                version: String::new(),
                name: "Linux".into(),
            },
        }
    }
}

/// The first one to three numbers of `s` ("14.5", "6.8.0-45-generic"),
/// as "major.minor.build" with zeros for the missing ones.
fn dotted(s: &str) -> Option<String> {
    let numbers: Vec<u32> = s
        .trim()
        .split(|c: char| !c.is_ascii_digit())
        .take_while(|part| !part.is_empty())
        .take(3)
        .map_while(|part| part.parse().ok())
        .collect();
    let major = *numbers.first()?;
    Some(format!(
        "{major}.{}.{}",
        numbers.get(1).copied().unwrap_or(0),
        numbers.get(2).copied().unwrap_or(0)
    ))
}

/// What the login server is told of the previous run (lllogininstance.cpp
/// `last_exec_event` / `last_exec_duration` / `last_exec_session_id`,
/// eLastExecEvent in llappviewer.h): the session id only when that run did
/// not end cleanly, as the Legacy Viewer reads it from its exec marker.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LastExec {
    pub event: i32,
    /// Seconds, or -1 when unknown.
    pub duration: i32,
    pub session_id: Uuid,
}

impl LastExec {
    /// LAST_EXEC_NORMAL
    pub const NORMAL: i32 = 0;
    /// LAST_EXEC_UNKNOWN: the run ended without a clean exit, cause unknown.
    pub const UNKNOWN: i32 = 9;
}

impl Default for LastExec {
    fn default() -> Self {
        Self {
            event: Self::NORMAL,
            duration: -1,
            session_id: Uuid::nil(),
        }
    }
}

#[derive(Debug, Clone)]
pub struct LoginResponse {
    pub agent_id: Uuid,
    pub session_id: Uuid,
    pub secure_session_id: Uuid,
    pub first_name: String,
    pub last_name: String,
    pub sim_ip: Ipv4Addr,
    pub sim_port: u16,
    pub circuit_code: u32,
    pub region_x: u32,
    pub region_y: u32,
    pub region_size_x: u32,
    pub region_size_y: u32,
    pub seed_capability: String,
    pub look_at: Vec3,
    pub message: String,
    pub agent_appearance_service: String,
    pub inventory_root: Uuid,
    pub mfa_hash: Option<String>,
    pub raw: Llsd,
}

impl LoginResponse {
    pub fn region_handle(&self) -> u64 {
        ((self.region_x as u64) << 32) | self.region_y as u64
    }
}

#[derive(Debug, thiserror::Error)]
pub enum LoginError {
    #[error("network error: {0}")]
    Http(String),
    /// The login server answered with an HTTP error status (a 500 when it
    /// fails on its side). The Legacy Viewer shows its "server_is_down"
    /// text for it (LLXMLRPCTransaction::Impl::setStatus,
    /// indra/newview/llxmlrpctransaction.cpp), not the raw status; the code
    /// stays in the text for support.
    #[error("{}", server_error_text(*.0))]
    Server(u16),
    #[error("{0}")]
    XmlRpc(#[from] xmlrpc::XmlRpcError),
    /// The address answered (HTTP 200), but not with an XML-RPC login reply:
    /// most often a web page, when the grid's web site address was given as
    /// its login URI (#3884). The Legacy Viewer shows its catch-all
    /// "server_is_down" text there (StatusXMLRPCError with no message,
    /// LLXMLRPCTransaction::Impl::setStatus, indra/newview/llxmlrpctransaction.cpp),
    /// never the parser's words; the parser's error goes to the log.
    #[error("{}", aurora_i18n::tr!("login-not-a-login-server"))]
    NotALoginServer,
    /// An `https://` login reached a port that answered the TLS hello in
    /// plain http (the grid's usual `http://host:8002/` written with
    /// `https://`): the handshake fails before any request, which reqwest
    /// only calls "error sending request". Told only for the first request
    /// of the login, before any redirect, so nothing was sent. The cause goes
    /// to the log.
    #[error("{}", aurora_i18n::tr!("login-not-https"))]
    NotHttps,
    #[error("login refused ({reason}): {message}")]
    Refused {
        reason: String,
        message: String,
        /// `message_id` of the extended errors (`LoginFailedPendingLogout`…).
        message_id: String,
    },
    #[error("two-factor authentication required: {0}")]
    MfaRequired(String),
    #[error("terms of service must be accepted: {0}")]
    TosRequired(String),
    #[error("critical message must be read: {0}")]
    CriticalMessage(String),
    #[error("malformed login response: {0}")]
    Malformed(&'static str),
    /// The login server sends the login on to another server (its
    /// `login_authority`): the user decides, and the next attempt names it
    /// in `LoginRequest::accepted_next_servers`.
    #[error("the login continues on {0}")]
    NextServer(String),
    /// The login would go to this server (its `login_authority`) over plain
    /// `http`: nothing is sent until the user agrees, and the next attempt
    /// names it in `LoginRequest::accepted_unencrypted` (`unencrypted_server`).
    #[error("the login to {0} would not be encrypted")]
    Unencrypted(String),
    /// The login was not sent on (`NextServer::Refuse`).
    #[error("{0}")]
    Stopped(&'static str),
    /// A login request had no complete reply within its time limit
    /// (`LOGIN_TIMEOUT`, in seconds here).
    #[error("{}", aurora_i18n::tr!("login-timed-out", seconds = *.0))]
    TimedOut(u64),
}

/// The user's text for an HTTP error status of the login server.
fn server_error_text(status: u16) -> String {
    aurora_i18n::tr!("login-server-error", status = status.to_string())
}

impl LoginError {
    /// Something the user is asked before the login goes on, not a failure.
    pub fn is_question(&self) -> bool {
        matches!(
            self,
            LoginError::MfaRequired(_)
                | LoginError::TosRequired(_)
                | LoginError::CriticalMessage(_)
                | LoginError::NextServer(_)
                | LoginError::Unencrypted(_)
        )
    }

    /// The grid still holds a session of this account: the login server
    /// asks to wait while it logs it out (reason "presence", and the
    /// LoginFailedPendingLogout / LoginFailedLoggingOutSession /
    /// LogoutFailed* message ids of the Legacy Viewer's strings.xml, which it
    /// shows as they come, LLLoginInstance::handleLoginFailure).
    pub fn previous_session(&self) -> bool {
        match self {
            LoginError::Refused { reason, message_id, .. } => {
                reason == "presence"
                    || matches!(
                        message_id.as_str(),
                        "LoginFailedPendingLogout"
                            | "LoginFailedLoggingOutSession"
                            | "LoginFailedAlreadyLoggedIn"
                            | "LogoutFailedLoggingOut"
                            | "LogoutFailedStillLoggingOut"
                            | "LogoutFailedLogoutBegun"
                            | "LogoutFailedPendingLogin"
                            | "LogoutSucceeded"
                    )
            }
            _ => false,
        }
    }
}

/// The error of a `login` answer that is neither true nor indeterminate.
fn refusal(v: &Llsd) -> LoginError {
    let reason = v["reason"].as_str().to_owned();
    let message = v["message"].as_str().to_owned();
    let message_id = v["message_id"].as_str().to_owned();
    match reason.as_str() {
        "mfa_challenge" => LoginError::MfaRequired(message),
        "tos" => LoginError::TosRequired(message),
        "critical" => LoginError::CriticalMessage(message),
        _ => LoginError::Refused {
            reason,
            message,
            message_id,
        },
    }
}

/// The first and last names of what is typed. Second Life also takes
/// "first_last"; another grid's names may hold an underscore, so it is no
/// separator there (LLPanelLogin::getFields, Second Life viewer,
/// indra/newview/llpanellogin.cpp; FSPanelLogin::getFields, Firestorm,
/// indra/newview/fspanellogin.cpp).
fn split_username(username: &str, second_life: bool) -> (String, String) {
    let t = username.trim();
    let mut parts = t
        .split(|c| matches!(c, ' ' | '.') || (second_life && c == '_'))
        .filter(|s| !s.is_empty());
    let first = parts.next().unwrap_or("").to_owned();
    let last = parts.next().unwrap_or("Resident").to_owned();
    (first, last)
}

/// `$1$` + md5 hex of the password (SL truncates passwords to 16 chars).
pub fn hash_password(password: &str, truncate16: bool) -> String {
    if password.len() == 35 && password.starts_with("$1$") {
        return password.to_owned();
    }
    let p: String = if truncate16 {
        password.chars().take(16).collect()
    } else {
        password.to_owned()
    };
    format!("$1${:x}", md5::compute(p.as_bytes()))
}

/// Where the login request of `login_uri` goes, as the HTTP client reads the
/// address: the scheme and the host in lower case, no default port, `/` for
/// an empty path, no fragment (never sent). Everything else counts as typed,
/// the final `/` of a path and the case of a query included: two addresses
/// written the same here reach the same server and page, and only those. An
/// address the client cannot read stays as typed.
pub fn login_target(login_uri: &str) -> String {
    match reqwest::Url::parse(login_uri.trim()) {
        Ok(mut url) => {
            url.set_fragment(None);
            url.into()
        }
        Err(_) => login_uri.trim().to_owned(),
    }
}

/// The password form the login sends to this grid (what a remembered
/// password keeps).
pub fn login_hash(login_uri: &str, password: &str) -> String {
    hash_password(password, is_linden_login(login_uri))
}

/// The login server's host, lower case, with its port when one is given.
pub fn login_authority(uri: &str) -> Option<String> {
    let url = reqwest::Url::parse(uri.trim()).ok()?;
    let host = url.host_str()?.trim_end_matches('.').to_ascii_lowercase();
    Some(match url.port() {
        Some(port) => format!("{host}:{port}"),
        None => host,
    })
}

/// A Linden Lab login server: its host is lindenlab.com or one of its
/// subdomains (the host itself, not a mere mention of the name anywhere in
/// the address).
pub fn is_linden_login(uri: &str) -> bool {
    login_authority(uri).is_some_and(|authority| {
        let host = authority.split(':').next().unwrap_or("");
        host == "lindenlab.com" || host.ends_with(".lindenlab.com")
    })
}

/// A device identifier (`mac`, `id0`, the viewer statistics' serial) as the
/// grid of `login_uri` gets it. Linden Lab's grids get the real hash, as
/// with their own viewer (the Third Party Viewer Policy: machine bans must
/// hold). Any other grid gets the md5 hex of that hash and of the grid's
/// login host: the same form and length, steady for this machine on this
/// grid, but unlike the real one and unlike any other grid's, so that grids
/// cannot match a machine between them nor learn the Second Life one. An
/// empty identifier (none could be read) stays empty. Deliberate difference:
/// the Legacy Viewer sends the same LLMachineID / llHashedUniqueID values to
/// every grid (LLLoginInstance::constructAuthParams).
pub fn device_id_for(login_uri: &str, id: &str) -> String {
    if id.is_empty() || is_linden_login(login_uri) {
        return id.to_owned();
    }
    let authority = login_authority(login_uri).unwrap_or_default();
    format!("{:x}", md5::compute(format!("{id}\n{authority}")))
}

/// The network adapter address of the viewer statistics as the grid of
/// `login_uri` gets it: the real one on Linden Lab's grids, else six bytes
/// derived the same way as `device_id_for` (locally administered and
/// unicast, so that it reads as an address and never as a vendor's).
pub fn adapter_for(login_uri: &str, node: Option<[u8; 6]>) -> Option<[u8; 6]> {
    let node = node?;
    if is_linden_login(login_uri) {
        return Some(node);
    }
    let authority = login_authority(login_uri).unwrap_or_default();
    let mut text = node.iter().map(|b| format!("{b:02x}")).collect::<String>();
    text.push('\n');
    text.push_str(&authority);
    let digest = md5::compute(text);
    let mut out = [0u8; 6];
    out.copy_from_slice(&digest[..6]);
    out[0] = (out[0] | 0x02) & !0x01;
    Some(out)
}

/// Whether a login may go on from the server at `from` to `to` (an
/// "indeterminate" answer's `next_url`, or the `Location` of an HTTP
/// redirect).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NextServer {
    /// The same server (host and port; `http` to `https` included), or one
    /// Linden Lab login server to another.
    Follow,
    /// Another server, by its `login_authority`: the user is asked first.
    Ask(String),
    /// Not sent: an encrypted login would go on unencrypted, or the
    /// address is not an `http(s)` one.
    Refuse,
}

/// Where a login may be sent on to. `accepted` are the servers the user
/// already agreed to (`LoginRequest::accepted_next_servers`). Deliberate
/// difference: the Legacy Viewer sends the login on to any `next_url`
/// (LLLogin::Impl::loginCoro, viewer_components/login/lllogin.cpp) and
/// through any HTTP redirect (llcorehttp's CURLOPT_FOLLOWLOCATION), with
/// the password, the second factor and the device ids of the first grid.
pub fn next_server(from: &str, to: &str, accepted: &[String]) -> NextServer {
    let (Ok(from_url), Ok(to_url)) = (reqwest::Url::parse(from.trim()), reqwest::Url::parse(to.trim())) else {
        return NextServer::Refuse;
    };
    let encrypted = to_url.scheme() == "https";
    if !matches!(to_url.scheme(), "https" | "http") || (from_url.scheme() == "https" && !encrypted) {
        return NextServer::Refuse;
    }
    let (Some(here), Some(there)) = (login_authority(from), login_authority(to)) else {
        return NextServer::Refuse;
    };
    if here == there || (is_linden_login(from) && is_linden_login(to)) || accepted.contains(&there) {
        NextServer::Follow
    } else {
        NextServer::Ask(there)
    }
}

/// The login server of `uri` when a login sent there would travel
/// unencrypted: an `http` address off this machine, by its
/// `login_authority`. `None` for `https` and for this machine itself
/// (`localhost`, a loopback address: a local OpenSim never leaves it).
/// Deliberate difference, stricter: the Legacy Viewer sends the password
/// hash to an `http` login address without a word (LLLogin::Impl::loginCoro,
/// viewer_components/login/lllogin.cpp; FSGridHandler even adds `http://` to
/// an address typed without a scheme, indra/newview/fsgridhandler.cpp).
pub fn unencrypted_server(uri: &str) -> Option<String> {
    let url = reqwest::Url::parse(uri.trim()).ok()?;
    if url.scheme() != "http" {
        return None;
    }
    let host = url.host_str()?.trim_start_matches('[').trim_end_matches(']').trim_end_matches('.');
    let loopback = match host.parse::<std::net::IpAddr>() {
        Ok(ip) => ip.is_loopback(),
        Err(_) => host.eq_ignore_ascii_case("localhost") || host.to_ascii_lowercase().ends_with(".localhost"),
    };
    if loopback { None } else { login_authority(uri) }
}

tokio::task_local! {
    /// Whether the client followed a redirect of its own during the login
    /// request being sent ([`redirect_policy`]). A failure on a later hop
    /// still carries the address first asked: reqwest updates it from a
    /// successful response only.
    static REDIRECTED: std::cell::Cell<bool>;
}

/// The HTTP redirects of the login request: followed by the client only
/// when `next_server` follows them on its own; the others come back to
/// `login`, which asks or refuses (a 307 / 308 resends the request).
pub fn redirect_policy() -> reqwest::redirect::Policy {
    reqwest::redirect::Policy::custom(|attempt| {
        if attempt.previous().len() >= 10 {
            return attempt.error(aurora_i18n::tr!("login-too-many-redirects"));
        }
        let follow = attempt
            .previous()
            .last()
            .is_some_and(|from| next_server(from.as_str(), attempt.url().as_str(), &[]) == NextServer::Follow);
        if follow {
            // (absent for the other requests made with this policy)
            let _ = REDIRECTED.try_with(|redirected| redirected.set(true));
            attempt.follow()
        } else {
            attempt.stop()
        }
    })
}

/// `Ok` when the login may go on from `from` to `to`.
fn go_on(from: &str, to: &str, accepted: &[String]) -> Result<(), LoginError> {
    match next_server(from, to, accepted) {
        NextServer::Follow => Ok(()),
        NextServer::Ask(server) => Err(LoginError::NextServer(server)),
        NextServer::Refuse => Err(LoginError::Stopped(aurora_i18n::tr!("login-next-server-refused"))),
    }
}

/// The login request's parameters for the server at `uri`: the device ids
/// are those this server gets (`device_id_for`), the password's form that
/// of the account's grid.
fn build_params(req: &LoginRequest, uri: &str) -> Llsd {
    let (first, last) = split_username(&req.username, is_linden_login(&req.login_uri));
    let mut p = Map::new();
    p.insert("first".into(), first.into());
    p.insert("last".into(), last.into());
    p.insert(
        "passwd".into(),
        hash_password(&req.password, is_linden_login(&req.login_uri)).into(),
    );
    p.insert("start".into(), req.start.to_login_string().into());
    p.insert("channel".into(), CHANNEL.into());
    p.insert("version".into(), aurora_version::login_version().into());
    p.insert(
        "platform".into(),
        if cfg!(windows) {
            "win"
        } else if cfg!(target_os = "macos") {
            "mac"
        } else {
            "lnx"
        }
        .into(),
    );
    // the real system (LLOSInfo), or no version at all when it is unknown
    if !req.platform.version.is_empty() {
        p.insert("platform_version".into(), req.platform.version.clone().into());
    }
    let name = if req.platform.name.is_empty() {
        std::env::consts::OS
    } else {
        req.platform.name.as_str()
    };
    p.insert("platform_string".into(), name.into());
    p.insert("address_size".into(), 64.into());
    // the real hashes on Linden Lab's grids only (device_id_for)
    p.insert("mac".into(), device_id_for(uri, &req.mac).into());
    p.insert("id0".into(), device_id_for(uri, &req.id0).into());
    // the HostID setting, empty outside hosted instances (lllogininstance.cpp:240)
    p.insert("host_id".into(), "".into());
    p.insert("agree_to_tos".into(), req.agree_to_tos.into());
    p.insert("read_critical".into(), req.read_critical.into());
    p.insert("last_exec_event".into(), req.last_exec.event.into());
    p.insert("last_exec_duration".into(), req.last_exec.duration.into());
    p.insert("last_exec_session_id".into(), req.last_exec.session_id.to_string().into());
    p.insert("extended_errors".into(), true.into());
    p.insert("host_id".into(), "".into());
    // Every whitespace is stripped from the token, as the Second Life viewer,
    // Firestorm and Alchemy do in handleMFAChallenge (lllogininstance.cpp,
    // SL-17034): authenticator apps display the code in two groups of three
    // digits, and the login server refuses the spaced form (`reason: key`).
    let token: String = req.mfa_token.chars().filter(|c| !c.is_whitespace()).collect();
    p.insert("token".into(), token.into());
    p.insert("mfa_hash".into(), req.mfa_hash.clone().into());
    let options: Vec<Llsd> = [
        "inventory-root",
        "inventory-skeleton",
        "inventory-lib-root",
        "inventory-lib-owner",
        "inventory-skel-lib",
        "initial-outfit",
        "gestures",
        "display_names",
        "event_categories",
        "event_notifications",
        "classified_categories",
        "adult_compliant",
        "buddy-list",
        "newuser-config",
        "ui-config",
        "advanced-mode",
        "max-agent-groups",
        "map-server-url",
        "voice-config",
        "tutorial_setting",
        "login-flags",
        "global-textures",
    ]
    .iter()
    .map(|s| Llsd::from(*s))
    .collect();
    p.insert("options".into(), Llsd::Array(options));
    Llsd::Map(p)
}

/// Parse "[r0.1, r0.9, r0]" style vectors used by the login response.
pub fn parse_ll_vector(s: &str) -> Option<Vec3> {
    let cleaned: String = s.chars().filter(|c| !matches!(c, '[' | ']' | 'r' | ' ')).collect();
    let mut it = cleaned.split(',').map(|p| p.parse::<f32>().ok());
    Some(Vec3::new(it.next()??, it.next()??, it.next()??))
}

fn parse_success(v: Llsd) -> Result<LoginResponse, LoginError> {
    let uuid = |k: &str| v[k].as_uuid();
    let agent_id = uuid("agent_id");
    if agent_id.is_nil() {
        return Err(LoginError::Malformed("agent_id"));
    }
    let sim_ip: Ipv4Addr = v["sim_ip"].as_str().parse().map_err(|_| LoginError::Malformed("sim_ip"))?;
    let sim_port = u16::try_from(v["sim_port"].as_i32()).map_err(|_| LoginError::Malformed("sim_port"))?;
    let inventory_root = v["inventory-root"][0]["folder_id"].as_uuid();
    let size = |k: &str| crate::session::region_side(u32::try_from(v[k].as_i32()).unwrap_or(256));
    Ok(LoginResponse {
        agent_id,
        session_id: uuid("session_id"),
        secure_session_id: uuid("secure_session_id"),
        first_name: v["first_name"].as_str().trim_matches('"').to_owned(),
        last_name: v["last_name"].as_str().trim_matches('"').to_owned(),
        sim_ip,
        sim_port,
        circuit_code: v["circuit_code"].as_u32(),
        region_x: v["region_x"].as_u32(),
        region_y: v["region_y"].as_u32(),
        region_size_x: size("region_size_x"),
        region_size_y: size("region_size_y"),
        // The login seed is handed to `CURLOPT_URL` as received
        // (`LLViewerRegion::setSeedCapability`). A missing scheme is guessed.
        seed_capability: crate::curl_url::ensure_scheme(v["seed_capability"].as_str()).into_owned(),
        look_at: parse_ll_vector(v["look_at"].as_str()).unwrap_or(Vec3::X),
        message: v["message"].as_str().to_owned(),
        agent_appearance_service: v["agent_appearance_service"].as_str().to_owned(),
        inventory_root,
        mfa_hash: match v["mfa_hash"].as_str() {
            "" => None,
            s => Some(s.to_owned()),
        },
        raw: v,
    })
}

/// How large a login reply may be: its body, and the heap of its parse; and
/// how long each login request may take, its reply included.
#[derive(Debug, Clone, Copy)]
struct ReplyLimits {
    read: usize,
    tree: usize,
    time: std::time::Duration,
}

/// The limits of a real login (#5999, #5035).
const LOGIN_LIMITS: ReplyLimits = ReplyLimits {
    read: http_body::LOGIN_REPLY,
    tree: http_body::LOGIN_TREE_BYTES,
    time: LOGIN_TIMEOUT,
};

/// The log line of a login reply that could not be read. A reply over the
/// limit names it: the login screen only says "reply too large" (#5999).
fn read_failure(error: &http_body::BodyError, limit: usize) -> String {
    match error {
        http_body::BodyError::TooLarge => format!("login reply over {limit} bytes refused"),
        http_body::BodyError::Transport(e) => format!("login reply could not be read ({e})"),
    }
}

/// A transport failure with every cause under it ("error sending request:
/// client error (Connect): invalid peer certificate: UnknownIssuer"):
/// reqwest's own text alone does not tell a refused connection from a
/// certificate or a proxy failure. A cause that repeats the text before it
/// is left out, and addresses keep only their host (`fetch::redact_urls`).
///
/// A plain-text answer to the TLS hello, an HTTP error page or another
/// service's banner, is told as [`LoginError::NotHttps`] only when it is
/// certain that nothing was sent: the login's first request (`first`: no
/// redirect before it, the login's or the client's own), failing at the
/// `https://` address asked. rustls does not tell which service answered:
/// the message says only that the port does not use https, and to take the
/// login URI as the grid gives it. A
/// connection dropped or reset during the hello is not told that way: a
/// firewall or a TLS server can do it too, so its cause is shown like any
/// other failure's.
///
/// Firestorm shows its own texts for a few curl codes, a host it cannot
/// resolve and certificate or SSL failures (`couldnt_resolve_host`,
/// `ssl_peer_certificate`, `ssl_connect_error`), and `server_is_down` for
/// anything else, the curl code going to the log
/// (LLXMLRPCTransaction::Impl::setHttpStatus and setStatus,
/// indra/newview/llxmlrpctransaction.cpp). Showing the cause itself, and
/// naming the https-on-a-plain-port mistake, is a deliberate difference: a
/// grid owner or a user can tell the failures apart.
fn transport_error(uri: &str, first: bool, e: reqwest::Error) -> LoginError {
    let asked = reqwest::Url::parse(uri).ok().filter(|url| url.scheme() == "https");
    // a connect error: the handshake itself failed. A server that completes
    // it and then answers in plain text gives the same rustls error, but
    // after the login was written.
    let at_asked = first && e.is_connect() && asked.is_some() && e.url() == asked.as_ref();
    let e = e.without_url();
    let mut text = e.to_string();
    let mut plain_text = false;
    let mut source = std::error::Error::source(&e);
    while let Some(cause) = source {
        plain_text |= answered_in_plain_text(cause);
        let cause_text = cause.to_string();
        if !text.ends_with(&cause_text) {
            text.push_str(": ");
            text.push_str(&cause_text);
        }
        source = cause.source();
    }
    let text = crate::fetch::redact_urls(&text);
    if plain_text && at_asked {
        log::warn!("login: the server answered the TLS hello in plain text, nothing sent ({text})");
        return LoginError::NotHttps;
    }
    LoginError::Http(text)
}

/// rustls' error when the first bytes back are not a TLS record (an HTTP
/// reply, `HTTP/1.1 400`, or any other service's): `InvalidContentType`.
fn answered_in_plain_text(cause: &(dyn std::error::Error + 'static)) -> bool {
    matches!(
        wrapped::<rustls::Error>(cause),
        Some(rustls::Error::InvalidMessage(rustls::InvalidMessage::InvalidContentType))
    )
}

/// `cause` as a `T`, also inside `io::Error`s (the connector nests them:
/// `Other` around `InvalidData` around rustls' error), whose `source()`
/// skips the error they wrap.
fn wrapped<'a, T: std::error::Error + 'static>(cause: &'a (dyn std::error::Error + 'static)) -> Option<&'a T> {
    let mut current = cause;
    for _ in 0..4 {
        if let Some(found) = current.downcast_ref::<T>() {
            // an io::Error searched for: the innermost one tells the cause
            let deeper = current
                .downcast_ref::<std::io::Error>()
                .and_then(std::io::Error::get_ref)
                .and_then(|inner| wrapped::<T>(inner));
            return deeper.or(Some(found));
        }
        current = current.downcast_ref::<std::io::Error>().and_then(std::io::Error::get_ref)?;
    }
    None
}

/// Perform the login exchange, following "indeterminate" redirects where
/// `next_server` allows. `http` follows its HTTP redirects with
/// `redirect_policy`.
pub async fn login(http: &reqwest::Client, req: &LoginRequest) -> Result<LoginResponse, LoginError> {
    login_within(http, req, LOGIN_LIMITS).await
}

/// [`login`], with each request and its reply held to `limits` (the tests
/// give smaller ones).
async fn login_within(http: &reqwest::Client, req: &LoginRequest, limits: ReplyLimits) -> Result<LoginResponse, LoginError> {
    let mut uri = req.login_uri.clone();
    let mut method = "login_to_simulator".to_owned();
    let accepted = &req.accepted_next_servers;
    for attempt in 0..5 {
        let first = attempt == 0;
        // the first request as the next ones: nothing goes out over plain
        // http to a server the user has not agreed to (the client's own
        // redirects stay on this server, or move to https)
        if let Some(server) = unencrypted_server(&uri)
            && !req.accepted_unencrypted.contains(&server)
        {
            return Err(LoginError::Unencrypted(server));
        }
        let body = xmlrpc::build_call(&method, &build_params(req, &uri));
        // (timed: the login server's reply tells the grid's clock too)
        let req = http.post(&uri).header("Content-Type", "text/xml").body(body);
        // The time limit covers the whole request, the reply's body included,
        // as CURLOPT_TIMEOUT does; only the login request has it, not the
        // other clients built like `login_http`.
        let exchange = async {
            let (sent, redirected) = REDIRECTED
                .scope(std::cell::Cell::new(false), async {
                    let sent = crate::caps::send_timed(req, crate::caps::GridReply::Login).await;
                    (sent, REDIRECTED.with(std::cell::Cell::get))
                })
                .await;
            let resp = sent.map_err(|e| transport_error(&uri, first && !redirected, e))?;
            let status = resp.status();
            // where the client's own redirects (same server) ended
            let at = resp.url().clone();
            // a redirect the client stopped at: another server, asked or refused
            if matches!(status.as_u16(), 307 | 308)
                && let Some(next) = resp
                    .headers()
                    .get(reqwest::header::LOCATION)
                    .and_then(|location| location.to_str().ok())
                    .and_then(|location| at.join(location).ok())
            {
                return Ok((status, at, Some(next), Vec::new()));
            }
            // The Second Life viewer keeps the whole body, without a limit
            // (LLCore::HttpOpRequest::writeCallback, indra/llcorehttp/_httpoprequest.cpp,
            // then LLXMLRPCTransaction::Handler::onCompleted), and hands it to
            // expat in one call (LLXMLNode::parseBuffer, indra/llxml/llxmlnode.cpp);
            // Firestorm does the same. Aurora stops at a limit far above real
            // accounts instead, against an endless reply, and says why in the
            // log (#5999).
            let bytes = http_body::read(resp, limits.read).await.map_err(|e| {
                log::warn!("{}", read_failure(&e, limits.read));
                LoginError::Http(e.to_string())
            })?;
            Ok::<_, LoginError>((status, at, None, bytes))
        };
        let Ok(reply) = tokio::time::timeout(limits.time, exchange).await else {
            log::warn!("login: no complete reply within {} s", limits.time.as_secs_f32());
            return Err(LoginError::TimedOut(limits.time.as_secs()));
        };
        let (status, at, redirect, bytes) = reply?;
        if let Some(next) = redirect {
            go_on(at.as_str(), next.as_str(), accepted)?;
            uri = next.into();
            continue;
        }
        if !status.is_success() {
            return Err(LoginError::Server(status.as_u16()));
        }
        let v = match xmlrpc::parse_response_with_max_tree(&bytes, limits.tree) {
            Ok(v) => v,
            // a fault is the login server's own answer
            Err(fault @ xmlrpc::XmlRpcError::Fault { .. }) => return Err(fault.into()),
            // too large to parse is too large to read: the same words on the
            // login screen, not "not a login server"
            Err(xmlrpc::XmlRpcError::Xml(e)) if e.msg == aurora_llsd::xml::TOO_LARGE => {
                log::warn!(
                    "login reply of {} bytes refused: its parsed tree would be over {} bytes",
                    bytes.len(),
                    limits.tree
                );
                return Err(LoginError::Http(http_body::BodyError::TooLarge.to_string()));
            }
            Err(e) => {
                log::warn!("the login address did not send a login reply ({e}; {} bytes)", bytes.len());
                return Err(LoginError::NotALoginServer);
            }
        };
        match v["login"].to_string_value().as_str() {
            "true" => return parse_success(v),
            "indeterminate" => {
                let next = v["next_url"].as_str();
                if next.is_empty() {
                    return Err(LoginError::Malformed("indeterminate without next_url"));
                }
                // a relative address stays on this server
                let next = at
                    .join(next)
                    .map_err(|_| LoginError::Stopped(aurora_i18n::tr!("login-next-server-refused")))?;
                go_on(at.as_str(), next.as_str(), accepted)?;
                uri = next.into();
                let m = v["next_method"].as_str();
                if !m.is_empty() {
                    method = m.to_owned();
                }
                continue;
            }
            _ => return Err(refusal(&v)),
        }
    }
    Err(LoginError::Malformed(aurora_i18n::tr!("login-too-many-redirects")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_login_seed_without_a_scheme_is_fetched_as_http() {
        let mut m = Map::new();
        m.insert("agent_id".into(), Llsd::Uuid(Uuid::from_u128(1)));
        m.insert("sim_ip".into(), "127.0.0.1".into());
        m.insert("sim_port".into(), 9000.into());
        m.insert("seed_capability".into(), "grid.example:8002/cap/seed".into());
        let login = parse_success(Llsd::Map(m)).expect("login");
        assert_eq!(login.seed_capability, "http://grid.example:8002/cap/seed");
    }

    #[test]
    fn username_split() {
        for second_life in [true, false] {
            let split = |name| split_username(name, second_life);
            assert_eq!(split("jane"), ("jane".into(), "Resident".into()));
            assert_eq!(split("Jane Doe"), ("Jane".into(), "Doe".into()));
            assert_eq!(split("jane.doe"), ("jane".into(), "doe".into()));
        }
        assert_eq!(split_username("jane_doe", true), ("jane".into(), "doe".into()));
        assert_eq!(split_username("jane_x doe", false), ("jane_x".into(), "doe".into()));
    }

    #[test]
    fn password_hash() {
        // md5("test") = 098f6bcd4621d373cade4e832627b4f6
        assert_eq!(hash_password("test", true), "$1$098f6bcd4621d373cade4e832627b4f6");
        // truncated to 16 chars on SL
        assert_eq!(hash_password("0123456789abcdefXYZ", true), hash_password("0123456789abcdef", true));
    }

    #[test]
    fn the_second_factor_token_is_sent_without_whitespace() {
        // Authenticator apps display the code as two groups of three digits
        // ("123 456"); the login server refuses that form, as the reference
        // viewers strip every whitespace before sending (SL-17034).
        let req = |mfa_token: &str| LoginRequest {
            login_uri: SL_MAIN_GRID.into(),
            username: "synthetic".into(),
            password: "x".into(),
            start: StartLocation::Last,
            agree_to_tos: false,
            read_critical: false,
            mfa_token: mfa_token.into(),
            mfa_hash: String::new(),
            mac: String::new(),
            id0: String::new(),
            last_exec: LastExec::default(),
            platform: Platform::default(),
            accepted_next_servers: Vec::new(),
            accepted_unencrypted: Vec::new(),
        };
        for (entered, sent) in [
            ("123456", "123456"),
            ("123 456", "123456"),
            (" 123\t456\n", "123456"),
            ("", ""),
            ("   ", ""),
        ] {
            let p = build_params(&req(entered), SL_MAIN_GRID);
            assert_eq!(p["token"].as_str(), sent, "{entered:?}");
        }
    }

    #[test]
    fn a_session_still_on_the_grid_is_told_apart_from_other_refusals() {
        let answer = |reason: &str, id: &str| {
            let mut m = Map::new();
            m.insert("login".into(), "false".into());
            m.insert("reason".into(), reason.into());
            m.insert("message".into(), "The system is logging you out right now.".into());
            m.insert("message_id".into(), id.into());
            refusal(&Llsd::Map(m))
        };
        assert!(answer("presence", "").previous_session());
        assert!(answer("", "LoginFailedLoggingOutSession").previous_session());
        assert!(answer("other", "LoginFailedPendingLogout").previous_session());
        assert!(!answer("key", "LoginFailedAuthenticationFailed").previous_session());
        assert!(!answer("tos", "").previous_session());
        let LoginError::Refused { message, .. } = answer("presence", "LoginFailedPendingLogout") else {
            panic!("a presence answer is a refusal");
        };
        assert_eq!(message, "The system is logging you out right now.");
    }

    #[test]
    fn the_previous_run_goes_to_the_login_server() {
        let session = Uuid::from_u128(7);
        let req = LoginRequest {
            login_uri: SL_MAIN_GRID.into(),
            username: "synthetic".into(),
            password: "x".into(),
            start: StartLocation::Last,
            agree_to_tos: false,
            read_critical: false,
            mfa_token: String::new(),
            mfa_hash: String::new(),
            mac: String::new(),
            id0: String::new(),
            last_exec: LastExec {
                event: LastExec::UNKNOWN,
                duration: 42,
                session_id: session,
            },
            platform: Platform::default(),
            accepted_next_servers: Vec::new(),
            accepted_unencrypted: Vec::new(),
        };
        let p = build_params(&req, SL_MAIN_GRID);
        assert_eq!(p["last_exec_event"].as_i32(), LastExec::UNKNOWN);
        assert_eq!(p["last_exec_duration"].as_i32(), 42);
        assert_eq!(p["last_exec_session_id"].as_str(), session.to_string());
        let clean = build_params(
            &LoginRequest {
                last_exec: LastExec::default(),
                ..req
            },
            SL_MAIN_GRID,
        );
        assert_eq!(clean["last_exec_event"].as_i32(), 0);
        assert_eq!(clean["last_exec_duration"].as_i32(), -1);
        assert_eq!(clean["last_exec_session_id"].as_str(), Uuid::nil().to_string());
    }

    #[test]
    fn only_linden_lab_hosts_are_linden_grids() {
        for uri in [
            SL_MAIN_GRID,
            SL_BETA_GRID,
            "https://LOGIN.agni.lindenlab.com./cgi-bin/login.cgi",
            "https://lindenlab.com/",
        ] {
            assert!(is_linden_login(uri), "{uri}");
        }
        for uri in [
            "https://grid.example:8002/",
            "https://lindenlab.com.grid.example/",
            "https://grid.example/lindenlab.com",
            "https://login.agni.lindenlab.com@grid.example/",
            "https://notlindenlab.com/",
            "not an address",
            "",
        ] {
            assert!(!is_linden_login(uri), "{uri}");
        }
        // the names and the password's form follow the same rule
        let long = "a password of more than sixteen";
        for (uri, linden) in [
            ("https://LOGIN.agni.LindenLab.com/cgi-bin/login.cgi", true),
            ("https://grid.example/lindenlab.com", false),
        ] {
            assert_eq!(login_hash(uri, long), hash_password(long, linden));
            let mut req = synthetic_request(uri, &[]);
            req.username = "jane_doe".into();
            let params = build_params(&req, uri);
            assert_eq!(params["last"].as_str(), if linden { "doe" } else { "Resident" });
        }
    }

    #[test]
    fn other_grids_get_their_own_device_ids() {
        let real = format!("{:x}", md5::compute("synthetic machine"));
        // Linden Lab: the real hash, as with their viewer
        assert_eq!(device_id_for(SL_MAIN_GRID, &real), real);
        assert_eq!(device_id_for(SL_BETA_GRID, &real), real);
        let a = device_id_for("https://grid.example:8002/", &real);
        let b = device_id_for("https://other.example/", &real);
        for derived in [&a, &b] {
            // same form: 32 lower case hex digits
            assert_eq!(derived.len(), 32);
            assert!(derived.chars().all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase()));
            assert_ne!(*derived, real);
        }
        assert_ne!(a, b, "two grids cannot match the machine");
        // steady for one grid, whatever the path or the case of its host
        assert_eq!(device_id_for("https://GRID.example:8002/other/path", &real), a);
        // a host merely naming Linden Lab is another grid
        assert_ne!(device_id_for("https://lindenlab.com.grid.example/", &real), real);
        // nothing read stays nothing
        assert_eq!(device_id_for("https://grid.example/", ""), "");
    }

    #[test]
    fn the_login_sends_the_device_ids_of_its_grid() {
        let real_mac = format!("{:x}", md5::compute("synthetic adapter"));
        let real_id0 = format!("{:x}", md5::compute("synthetic disk"));
        let req = |login_uri: &str| LoginRequest {
            login_uri: login_uri.into(),
            username: "synthetic".into(),
            password: "x".into(),
            start: StartLocation::Last,
            agree_to_tos: false,
            read_critical: false,
            mfa_token: String::new(),
            mfa_hash: String::new(),
            mac: real_mac.clone(),
            id0: real_id0.clone(),
            last_exec: LastExec::default(),
            platform: Platform::windows("26200", true),
            accepted_next_servers: Vec::new(),
            accepted_unencrypted: Vec::new(),
        };
        let linden = build_params(&req(SL_MAIN_GRID), SL_MAIN_GRID);
        assert_eq!(linden["mac"].as_str(), real_mac);
        assert_eq!(linden["id0"].as_str(), real_id0);
        let other = build_params(&req("https://grid.example:8002/"), "https://grid.example:8002/");
        assert_eq!(other["mac"].as_str(), device_id_for("https://grid.example:8002/", &real_mac));
        assert_eq!(other["id0"].as_str(), device_id_for("https://grid.example:8002/", &real_id0));
        assert_ne!(other["mac"].as_str(), real_mac);
        assert_ne!(other["id0"].as_str(), real_id0);
        // sent on to another grid: that grid's ids, never the first one's
        let moved = build_params(&req(SL_MAIN_GRID), "https://grid.example:8002/");
        assert_eq!(moved["mac"].as_str(), other["mac"].as_str());
        assert_eq!(moved["id0"].as_str(), other["id0"].as_str());
        // the password keeps the form of the account's grid
        assert_eq!(moved["passwd"].as_str(), linden["passwd"].as_str());
    }

    #[test]
    fn a_login_goes_on_alone_only_to_the_same_server() {
        let grid = "https://grid.example:8002/login";
        let none: &[String] = &[];
        // the same server: its path, the case of its host, http to https
        assert_eq!(next_server(grid, "https://GRID.example:8002/other", none), NextServer::Follow);
        assert_eq!(
            next_server("http://grid.example/", "https://grid.example/", none),
            NextServer::Follow
        );
        assert_eq!(
            next_server("http://grid.example/", "http://grid.example/next", none),
            NextServer::Follow
        );
        // one Linden Lab login server to another
        assert_eq!(
            next_server(SL_MAIN_GRID, "https://login2.lindenlab.com/cgi-bin/login.cgi", none),
            NextServer::Follow
        );
        // another server, another port, a host merely naming the first: asked
        for to in [
            "https://other.example/",
            "https://grid.example:9000/",
            "https://grid.example.other.example:8002/",
            "https://grid.example:8002@other.example/",
        ] {
            assert!(matches!(next_server(grid, to, none), NextServer::Ask(_)), "{to}");
        }
        assert_eq!(
            next_server(grid, "https://Other.example/", none),
            NextServer::Ask("other.example".into())
        );
        assert!(matches!(
            next_server(SL_MAIN_GRID, "https://lindenlab.com.other.example/", none),
            NextServer::Ask(_)
        ));
        assert!(matches!(
            next_server("http://grid.example/", "http://other.example/", none),
            NextServer::Ask(_)
        ));
        // once agreed, that server only
        let agreed = ["other.example".to_owned()];
        assert_eq!(next_server(grid, "https://other.example/next", &agreed), NextServer::Follow);
        assert!(matches!(next_server(grid, "https://third.example/", &agreed), NextServer::Ask(_)));
        // encrypted to unencrypted, or no web address: never, agreed or not
        for to in [
            "http://grid.example:8002/",
            "http://other.example/",
            "ftp://other.example/",
            "file:///login",
            "",
            "not an address",
        ] {
            assert_eq!(next_server(grid, to, &agreed), NextServer::Refuse, "{to}");
        }
        assert_eq!(
            next_server(SL_MAIN_GRID, "http://login.agni.lindenlab.com/", none),
            NextServer::Refuse
        );
    }

    /// The login names the real system, as LLOSInfo writes it, and leaves
    /// out a version it does not know.
    #[test]
    fn the_login_names_the_real_system() {
        assert_eq!(
            Platform::windows("26200", true),
            Platform {
                version: "10.0.26200".into(),
                name: "Microsoft Windows 11 64-bit".into()
            }
        );
        assert_eq!(Platform::windows("19045", false).name, "Microsoft Windows 10");
        assert_eq!(Platform::windows("", true).version, "");
        assert_eq!(
            Platform::macos("14.5"),
            Platform {
                version: "14.5.0".into(),
                name: "macOS 14.5.0".into()
            }
        );
        assert_eq!(Platform::macos("15.1.1").version, "15.1.1");
        assert_eq!(
            Platform::linux("6.8.0-45-generic"),
            Platform {
                version: "6.8.0".into(),
                name: "Linux 6.8".into()
            }
        );
        assert_eq!(Platform::linux("6.17-rc1").name, "Linux 6.17");
        assert_eq!(Platform::linux("unknown").version, "");
        let req = |platform: Platform| LoginRequest {
            login_uri: SL_MAIN_GRID.into(),
            username: "synthetic".into(),
            password: "x".into(),
            start: StartLocation::Last,
            agree_to_tos: false,
            read_critical: false,
            mfa_token: String::new(),
            mfa_hash: String::new(),
            mac: String::new(),
            id0: String::new(),
            last_exec: LastExec::default(),
            platform,
            accepted_next_servers: Vec::new(),
            accepted_unencrypted: Vec::new(),
        };
        let p = build_params(&req(Platform::windows("26200", true)), SL_MAIN_GRID);
        assert_eq!(p["platform_version"].as_str(), "10.0.26200");
        assert_eq!(p["platform_string"].as_str(), "Microsoft Windows 11 64-bit");
        let unknown = build_params(&req(Platform::default()), SL_MAIN_GRID);
        assert!(!unknown.has("platform_version"));
        assert_eq!(unknown["platform_string"].as_str(), std::env::consts::OS);
    }

    /// A loopback login server: each connection gets the next reply
    /// (status line, extra header lines, XML-RPC body); `hits` counts the
    /// requests it read.
    async fn login_server(replies: Vec<(&'static str, String, String)>) -> (String, std::sync::Arc<std::sync::atomic::AtomicUsize>) {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("listener");
        let url = format!("http://{}/login", listener.local_addr().expect("address"));
        let hits = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let counted = hits.clone();
        tokio::spawn(async move {
            for (status, headers, body) in replies {
                let Ok((mut socket, _)) = listener.accept().await else { return };
                let mut bytes = Vec::new();
                loop {
                    let mut buffer = [0; 8192];
                    let len = socket.read(&mut buffer).await.expect("read");
                    assert!(len > 0);
                    bytes.extend_from_slice(&buffer[..len]);
                    if let Some(start) = bytes.windows(4).position(|b| b == b"\r\n\r\n") {
                        let head = String::from_utf8_lossy(&bytes[..start]).to_ascii_lowercase();
                        let length = head
                            .lines()
                            .find_map(|l| l.strip_prefix("content-length:").and_then(|v| v.trim().parse::<usize>().ok()))
                            .unwrap_or(0);
                        if bytes.len() >= start + 4 + length {
                            break;
                        }
                    }
                }
                counted.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                let head = format!(
                    "HTTP/1.1 {status}\r\n{headers}Content-Type: text/xml\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                socket.write_all(head.as_bytes()).await.expect("write");
                socket.write_all(body.as_bytes()).await.expect("write");
                crate::test_http::finish(socket);
            }
        });
        (url, hits)
    }

    /// An XML-RPC login answer with these string members.
    fn answer(members: &[(&str, &str)]) -> String {
        let members: String = members
            .iter()
            .map(|(name, value)| format!("<member><name>{name}</name><value><string>{value}</string></value></member>"))
            .collect();
        format!(
            "<?xml version='1.0'?><methodResponse><params><param><value><struct>{members}</struct></value></param></params></methodResponse>"
        )
    }

    fn wrong_password() -> String {
        answer(&[("login", "false"), ("reason", "key"), ("message", "synthetic refusal")])
    }

    fn synthetic_request(login_uri: &str, accepted: &[String]) -> LoginRequest {
        LoginRequest {
            login_uri: login_uri.into(),
            username: "synthetic".into(),
            password: "x".into(),
            start: StartLocation::Last,
            agree_to_tos: false,
            read_critical: false,
            mfa_token: String::new(),
            mfa_hash: String::new(),
            mac: String::new(),
            id0: String::new(),
            last_exec: LastExec::default(),
            platform: Platform::default(),
            accepted_next_servers: accepted.to_vec(),
            accepted_unencrypted: Vec::new(),
        }
    }

    fn authority_of(url: &str) -> String {
        login_authority(url).expect("an authority")
    }

    #[test]
    fn plain_http_off_this_machine_is_unencrypted() {
        assert_eq!(unencrypted_server("http://Grid.Example:8002/"), Some("grid.example:8002".into()));
        assert_eq!(unencrypted_server(" HTTP://grid.example/login "), Some("grid.example".into()));
        assert_eq!(unencrypted_server("http://192.168.1.20:9000/"), Some("192.168.1.20:9000".into()));
        for encrypted in ["https://grid.example:8002/", SL_MAIN_GRID, SL_BETA_GRID] {
            assert_eq!(unencrypted_server(encrypted), None, "{encrypted}");
        }
        // this machine: nothing travels
        for local in [
            "http://localhost:9000/",
            "http://LOCALHOST./",
            "http://grid.localhost:9000/",
            "http://127.0.0.1:9000/",
            "http://127.5.0.1/",
            "http://[::1]:9000/",
        ] {
            assert_eq!(unencrypted_server(local), None, "{local}");
        }
        // a name that only mentions localhost is another machine
        assert_eq!(
            unencrypted_server("http://localhost.grid.example/"),
            Some("localhost.grid.example".into())
        );
        assert_eq!(unencrypted_server("not an address"), None);
    }

    #[tokio::test]
    async fn a_failed_connection_is_told_with_its_cause() {
        let http = reqwest::Client::builder()
            .no_proxy()
            .redirect(redirect_policy())
            .build()
            .expect("client");
        // a port nothing listens on: reqwest's own text is only "error
        // sending request"; the cause under it says why
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("port");
        let grid = format!("http://{}/", listener.local_addr().expect("address"));
        drop(listener);
        let failed = login(&http, &synthetic_request(&grid, &[])).await;
        let Err(LoginError::Http(text)) = &failed else {
            panic!("{failed:?}")
        };
        assert!(text.starts_with("error sending request: "), "{text}");
        assert!(text.len() > "error sending request: ".len() + 5, "{text}");
        assert!(!text.contains(&grid), "the address stays out: {text}");
    }

    /// A port without TLS asked with https://: it reads the TLS hello, then
    /// answers with `answer` and waits, or drops the connection at once.
    async fn plain_port(answer: Option<&'static [u8]>) -> u16 {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("port");
        let port = listener.local_addr().expect("address").port();
        tokio::spawn(async move {
            use tokio::io::{AsyncReadExt, AsyncWriteExt};
            if let Ok((mut socket, _)) = listener.accept().await {
                let mut hello = [0u8; 512];
                let _ = socket.read(&mut hello).await;
                if let Some(answer) = answer {
                    let _ = socket.write_all(answer).await;
                    // until the client gives up
                    while matches!(socket.read(&mut hello).await, Ok(n) if n > 0) {}
                }
            }
        });
        port
    }

    #[tokio::test]
    async fn https_to_a_plain_http_port_is_told_as_such() {
        let http = reqwest::Client::builder()
            .no_proxy()
            .redirect(redirect_policy())
            .build()
            .expect("client");
        // an HTTP server, another service (the message holds for it too: the
        // port does not use https), and a dropped connection
        let answers: [Option<&[u8]>; 3] = [
            Some(b"HTTP/1.1 400 Bad Request\r\nContent-Length: 0\r\n\r\n"),
            Some(b"SSH-2.0-OpenSSH_9.9\r\n"),
            None,
        ];
        for answer in answers {
            let port = plain_port(answer).await;
            let failed = login(&http, &synthetic_request(&format!("https://127.0.0.1:{port}/"), &[])).await;
            if answer.is_some() {
                assert!(matches!(failed, Err(LoginError::NotHttps)), "{failed:?}");
            } else {
                // a dropped hello may be a firewall or a TLS server: its cause
                // is shown, not "does not use https"
                let Err(LoginError::Http(text)) = &failed else {
                    panic!("{failed:?}")
                };
                assert!(text.starts_with("error sending request: "), "{text}");
            }
        }
    }

    /// A TLS server that completes the handshake and reads the login, then
    /// answers in plain text; with `redirect`, it sends the login on to
    /// another page of its own instead, and answers that connection's TLS
    /// hello in plain text. Tells whether the login reached it.
    fn plain_text_after_tls(redirect: bool) -> (u16, std::thread::JoinHandle<bool>) {
        use std::io::{Read, Write};
        let key = rcgen::KeyPair::generate().expect("key");
        let cert = rcgen::CertificateParams::new(vec!["localhost".to_owned()])
            .and_then(|params| params.self_signed(&key))
            .expect("certificate");
        let key = rustls::pki_types::PrivatePkcs8KeyDer::from(key.serialize_der());
        let config = rustls::ServerConfig::builder_with_provider(rustls::crypto::aws_lc_rs::default_provider().into())
            .with_safe_default_protocol_versions()
            .expect("protocol versions")
            .with_no_client_auth()
            .with_single_cert(vec![cert.der().clone()], key.into())
            .expect("server");
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("port");
        let port = listener.local_addr().expect("address").port();
        let server = std::thread::spawn(move || {
            let (mut socket, _) = listener.accept().expect("connection");
            let mut tls = rustls::ServerConnection::new(config.into()).expect("session");
            let mut request = [0u8; 4096];
            let mut stream = rustls::Stream::new(&mut tls, &mut socket);
            let read = stream.read(&mut request).unwrap_or(0);
            if redirect {
                let _ = stream
                    .write_all(b"HTTP/1.1 307 Temporary Redirect\r\nLocation: /next\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
                tls.send_close_notify();
                let _ = tls.write_tls(&mut socket);
                socket = listener.accept().expect("the redirected connection").0;
                let _ = socket.read(&mut request);
            }
            let _ = socket.write_all(b"HTTP/1.1 400 Bad Request\r\nContent-Length: 0\r\n\r\n");
            // until the client gives up
            while matches!(socket.read(&mut request), Ok(n) if n > 0) {}
            read > 0
        });
        (port, server)
    }

    #[tokio::test]
    async fn plain_text_after_the_handshake_is_not_told_as_nothing_sent() {
        let http = reqwest::Client::builder()
            .no_proxy()
            .redirect(redirect_policy())
            .danger_accept_invalid_certs(true)
            .build()
            .expect("client");
        // at once, or on the page the client's own redirect went on to: the
        // error then names the first address all the same
        for redirect in [false, true] {
            let (port, server) = plain_text_after_tls(redirect);
            let failed = login(&http, &synthetic_request(&format!("https://localhost:{port}/"), &[])).await;
            let Err(LoginError::Http(text)) = &failed else {
                panic!("redirect {redirect}: {failed:?}")
            };
            assert!(text.contains("InvalidContentType"), "the same rustls error: {text}");
            assert!(server.join().expect("server"), "the login was sent");
        }
    }

    #[test]
    fn a_question_to_the_user_is_not_a_failure() {
        for question in [
            LoginError::MfaRequired(String::new()),
            LoginError::TosRequired(String::new()),
            LoginError::CriticalMessage(String::new()),
            LoginError::NextServer(String::new()),
            LoginError::Unencrypted(String::new()),
        ] {
            assert!(question.is_question(), "{question:?}");
        }
        for failure in [LoginError::NotHttps, LoginError::Http(String::new()), LoginError::TimedOut(1)] {
            assert!(!failure.is_question(), "{failure:?}");
        }
    }

    #[tokio::test]
    async fn plain_http_gets_the_login_only_once_agreed() {
        let http = reqwest::Client::builder()
            .no_proxy()
            .redirect(redirect_policy())
            .build()
            .expect("client");
        // the first request: nothing is sent, whatever else was agreed to
        let grid = "http://grid.example:8002/";
        let mut req = synthetic_request(grid, &["grid.example:8002".into()]);
        let asked = login(&http, &req).await;
        assert!(
            matches!(&asked, Err(LoginError::Unencrypted(server)) if server == "grid.example:8002"),
            "{asked:?}"
        );
        // agreed to another server only: still asked
        req.accepted_unencrypted = vec!["other.example:8002".into()];
        let asked = login(&http, &req).await;
        assert!(
            matches!(&asked, Err(LoginError::Unencrypted(server)) if server == "grid.example:8002"),
            "{asked:?}"
        );
        // a later hop to plain http is asked too, even to a server agreed
        // to as the next one
        let next = answer(&[
            ("login", "indeterminate"),
            ("next_url", grid),
            ("next_method", "login_to_simulator"),
        ]);
        let (local, hits) = login_server(vec![("200 OK", String::new(), next)]).await;
        let asked = login(&http, &synthetic_request(&local, &["grid.example:8002".into()])).await;
        assert!(
            matches!(&asked, Err(LoginError::Unencrypted(server)) if server == "grid.example:8002"),
            "{asked:?}"
        );
        assert_eq!(hits.load(std::sync::atomic::Ordering::SeqCst), 1);
        // a server on this machine gets the login as before
        let (local, hits) = login_server(vec![("200 OK", String::new(), wrong_password())]).await;
        let refused = login(&http, &synthetic_request(&local, &[])).await;
        assert!(
            matches!(&refused, Err(LoginError::Refused { reason, .. }) if reason == "key"),
            "{refused:?}"
        );
        assert_eq!(hits.load(std::sync::atomic::Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn another_server_gets_the_login_only_once_agreed() {
        let http = reqwest::Client::builder()
            .no_proxy()
            .redirect(redirect_policy())
            .build()
            .expect("client");
        // "indeterminate" to another server: nothing sent there, the user is asked
        let (other, other_hits) = login_server(vec![("200 OK", String::new(), wrong_password())]).await;
        let next = answer(&[
            ("login", "indeterminate"),
            ("next_url", &other),
            ("next_method", "login_to_simulator"),
        ]);
        let (grid, _) = login_server(vec![("200 OK", String::new(), next.clone()), ("200 OK", String::new(), next)]).await;
        let asked = login(&http, &synthetic_request(&grid, &[])).await;
        assert!(
            matches!(&asked, Err(LoginError::NextServer(server)) if *server == authority_of(&other)),
            "{asked:?}"
        );
        assert_eq!(other_hits.load(std::sync::atomic::Ordering::SeqCst), 0);
        // agreed: the login goes on there
        let agreed = login(&http, &synthetic_request(&grid, &[authority_of(&other)])).await;
        assert!(
            matches!(agreed, Err(LoginError::Refused { ref reason, .. }) if reason == "key"),
            "{agreed:?}"
        );
        assert_eq!(other_hits.load(std::sync::atomic::Ordering::SeqCst), 1);

        // an HTTP 307 to another server: stopped by the client, asked the same way
        let (other, other_hits) = login_server(vec![("200 OK", String::new(), wrong_password())]).await;
        let (grid, _) = login_server(vec![("307 Temporary Redirect", format!("Location: {other}\r\n"), String::new())]).await;
        let asked = login(&http, &synthetic_request(&grid, &[])).await;
        assert!(
            matches!(&asked, Err(LoginError::NextServer(server)) if *server == authority_of(&other)),
            "{asked:?}"
        );
        assert_eq!(other_hits.load(std::sync::atomic::Ordering::SeqCst), 0);
    }

    /// #3884: a grid's web site given as its login URI answers 200 with a
    /// page, and the login error was the XML parser's ("mismatched end tag").
    #[tokio::test]
    async fn a_web_page_instead_of_a_login_reply_is_told_as_a_wrong_address() {
        let http = reqwest::Client::builder()
            .no_proxy()
            .redirect(redirect_policy())
            .build()
            .expect("client");
        let page = "<!DOCTYPE html><html><head><title>A grid</title></head><body><p>Welcome<br></body></html>";
        let not_a_reply = "<?xml version=\"1.0\"?><rss><channel/></rss>";
        for body in [page, not_a_reply, ""] {
            let (grid, _) = login_server(vec![("200 OK", String::new(), body.to_owned())]).await;
            let failed = login(&http, &synthetic_request(&grid, &[])).await;
            assert!(matches!(failed, Err(LoginError::NotALoginServer)), "{body:?}: {failed:?}");
            let text = failed.expect_err("an error").to_string();
            assert_eq!(text, aurora_i18n::tr!("login-not-a-login-server").to_string());
            assert!(!text.contains("xml") && !text.contains("byte"), "{text}");
        }
        // a fault stays the login server's own answer
        let fault = "<?xml version=\"1.0\"?><methodResponse><fault><value><struct>\
            <member><name>faultCode</name><value><int>4</int></value></member>\
            <member><name>faultString</name><value><string>Too many parameters.</string></value></member>\
            </struct></value></fault></methodResponse>";
        let (grid, _) = login_server(vec![("200 OK", String::new(), fault.to_owned())]).await;
        let failed = login(&http, &synthetic_request(&grid, &[])).await;
        assert!(
            matches!(failed, Err(LoginError::XmlRpc(xmlrpc::XmlRpcError::Fault { code: 4, .. }))),
            "{failed:?}"
        );
    }

    /// A successful login reply written as the login server writes it
    /// (Python's xmlrpc.client: a newline after each tag pair), its
    /// inventory skeleton holding `folders` folders under the root.
    fn login_reply(folders: usize) -> String {
        use std::fmt::Write as _;
        let member = |s: &mut String, name: &str, value: &str| {
            let _ = write!(
                s,
                "<member>\n<name>{name}</name>\n<value><string>{value}</string></value>\n</member>\n"
            );
        };
        let root = Uuid::from_u128(1);
        let mut s = String::from("<?xml version='1.0'?>\n<methodResponse>\n<params>\n<param>\n<value><struct>\n");
        member(&mut s, "login", "true");
        member(&mut s, "agent_id", &Uuid::from_u128(0xa9e7).to_string());
        member(&mut s, "sim_ip", "127.0.0.1");
        s.push_str("<member>\n<name>sim_port</name>\n<value><int>13000</int></value>\n</member>\n");
        let _ = write!(
            s,
            "<member>\n<name>inventory-root</name>\n<value><array><data>\n<value><struct>\n\
             <member>\n<name>folder_id</name>\n<value><string>{root}</string></value>\n</member>\n\
             </struct></value>\n</data></array></value>\n</member>\n"
        );
        s.push_str("<member>\n<name>inventory-skeleton</name>\n<value><array><data>\n");
        for i in 0..folders {
            s.push_str("<value><struct>\n");
            member(&mut s, "folder_id", &Uuid::from_u128(i as u128 + 2).to_string());
            member(&mut s, "parent_id", &root.to_string());
            member(&mut s, "name", &format!("Folder {i}"));
            s.push_str("<member>\n<name>type_default</name>\n<value><int>-1</int></value>\n</member>\n");
            let _ = write!(
                s,
                "<member>\n<name>version</name>\n<value><int>{}</int></value>\n</member>\n",
                i % 50 + 1
            );
            s.push_str("</struct></value>\n");
        }
        s.push_str("</data></array></value>\n</member>\n</struct></value>\n</param>\n</params>\n</methodResponse>\n");
        s
    }

    /// #5999: the 32 MiB this limit was at first refused an account of
    /// 80,633 folders (a 38,770,590-byte reply). The parse of a skeleton
    /// asks for about the same bytes per byte of XML whatever its size
    /// (within 2 % from 2,000 to 100,000 folders), so a small reply tells
    /// what one at the limit takes.
    #[test]
    fn a_login_reply_at_its_limit_fits_its_tree_budget() {
        const { assert!(http_body::LOGIN_REPLY > 5 * 38_770_590) };
        let folders = 2_000;
        let reply = login_reply(folders);
        // shaped like the measured reply: about 481 bytes per folder
        let per_folder = reply.len() / folders;
        assert!((460..=500).contains(&per_folder), "{per_folder} bytes per folder");
        let cost = aurora_llsd::xml::tree_cost(reply.as_bytes()).expect("a login reply") as u128;
        let at_limit = cost * http_body::LOGIN_REPLY as u128 / reply.len() as u128;
        if cfg!(target_pointer_width = "64") {
            // a tenth to spare for the growth steps of the largest lists
            assert!(
                at_limit * 10 / 9 <= http_body::LOGIN_TREE_BYTES as u128,
                "{at_limit} bytes for a reply at the limit, {} allowed",
                http_body::LOGIN_TREE_BYTES
            );
        } else {
            // a 32-bit build stops well inside its address space instead
            assert!(http_body::LOGIN_TREE_BYTES <= isize::MAX as usize / 2);
        }
        // the cap of every other document would refuse it: the login needs its own
        assert!(at_limit > aurora_llsd::xml::MAX_TREE_BYTES as u128, "{at_limit}");
        // and a real login is held to these two
        assert_eq!(
            (LOGIN_LIMITS.read, LOGIN_LIMITS.tree),
            (http_body::LOGIN_REPLY, http_body::LOGIN_TREE_BYTES)
        );
    }

    /// The warnings a test logs on its own thread (a `#[tokio::test]` runs
    /// its tasks on it).
    mod warnings {
        use std::cell::RefCell;

        struct Capture;

        thread_local! {
            static CAPTURED: RefCell<Option<Vec<String>>> = const { RefCell::new(None) };
        }

        impl log::Log for Capture {
            fn enabled(&self, metadata: &log::Metadata) -> bool {
                metadata.level() <= log::Level::Warn
            }

            fn log(&self, record: &log::Record) {
                let _ = CAPTURED.try_with(|captured| {
                    if let Some(lines) = captured.borrow_mut().as_mut() {
                        lines.push(record.args().to_string());
                    }
                });
            }

            fn flush(&self) {}
        }

        static CAPTURE: Capture = Capture;

        /// Start keeping this thread's warnings.
        pub fn start() {
            // (the first test installs it for the whole test binary)
            let _ = log::set_logger(&CAPTURE);
            log::set_max_level(log::LevelFilter::Warn);
            CAPTURED.with(|captured| *captured.borrow_mut() = Some(Vec::new()));
        }

        /// The warnings since [`start`].
        pub fn taken() -> Vec<String> {
            CAPTURED.with(|captured| captured.borrow_mut().take().unwrap_or_default())
        }
    }

    fn plain_client() -> reqwest::Client {
        reqwest::Client::builder()
            .no_proxy()
            .redirect(redirect_policy())
            .build()
            .expect("client")
    }

    /// The login path with small limits: a reply over the read limit, or under
    /// it with a parse over the tree limit, fails as "reply too large" and
    /// logs which limit; a reply under both logs in.
    #[tokio::test]
    async fn a_login_reply_over_either_limit_is_refused_and_logged_with_the_limit() {
        let http = plain_client();
        let folders = 200;
        let reply = login_reply(folders);
        let tree = aurora_llsd::xml::tree_cost(reply.as_bytes()).expect("a login reply");
        let too_large = || LoginError::Http(http_body::BodyError::TooLarge.to_string()).to_string();

        // over the read limit
        warnings::start();
        let read = reply.len() - 1;
        let (grid, _) = login_server(vec![("200 OK", String::new(), reply.clone())]).await;
        let limits = ReplyLimits {
            read,
            tree,
            ..LOGIN_LIMITS
        };
        let failed = login_within(&http, &synthetic_request(&grid, &[]), limits).await;
        assert!(
            matches!(&failed, Err(LoginError::Http(text)) if text == "reply too large"),
            "{failed:?}"
        );
        assert_eq!(failed.expect_err("refused").to_string(), too_large());
        assert_eq!(too_large(), "network error: reply too large");
        let logged = warnings::taken();
        assert!(
            logged.iter().any(|l| l == &format!("login reply over {read} bytes refused")),
            "{logged:?}"
        );

        // under the read limit, over the tree limit: not "not a login server"
        warnings::start();
        let (grid, _) = login_server(vec![("200 OK", String::new(), reply.clone())]).await;
        let limits = ReplyLimits {
            read: reply.len(),
            tree: tree - 1,
            ..LOGIN_LIMITS
        };
        let failed = login_within(&http, &synthetic_request(&grid, &[]), limits).await;
        assert!(
            matches!(&failed, Err(LoginError::Http(text)) if text == "reply too large"),
            "{failed:?}"
        );
        let logged = warnings::taken();
        let line = format!(
            "login reply of {} bytes refused: its parsed tree would be over {} bytes",
            reply.len(),
            tree - 1
        );
        assert!(logged.contains(&line), "{logged:?}");

        // under both
        warnings::start();
        let (grid, _) = login_server(vec![("200 OK", String::new(), reply.clone())]).await;
        let limits = ReplyLimits {
            read: reply.len(),
            tree,
            ..LOGIN_LIMITS
        };
        let login = login_within(&http, &synthetic_request(&grid, &[]), limits)
            .await
            .expect("logged in");
        assert_eq!(crate::inventory::parse_skeleton(&login.raw["inventory-skeleton"]).len(), folders);
        let logged = warnings::taken();
        assert!(!logged.iter().any(|l| l.starts_with("login reply")), "{logged:?}");
    }

    #[tokio::test]
    async fn a_large_inventory_s_login_reply_logs_in() {
        let http = plain_client();
        let folders = 2_000;
        let (grid, _) = login_server(vec![("200 OK", String::new(), login_reply(folders))]).await;
        let login = login(&http, &synthetic_request(&grid, &[])).await.expect("logged in");
        assert_eq!(login.inventory_root, Uuid::from_u128(1));
        assert_eq!(crate::inventory::parse_skeleton(&login.raw["inventory-skeleton"]).len(), folders);
    }

    #[test]
    fn a_login_reply_that_cannot_be_read_is_logged_with_its_reason() {
        let line = read_failure(&http_body::BodyError::Transport("connection reset".into()), 10);
        assert_eq!(line, "login reply could not be read (connection reset)");
    }

    #[tokio::test]
    async fn an_http_error_of_the_login_server_is_told_as_the_server_s_problem() {
        let http = reqwest::Client::builder()
            .no_proxy()
            .redirect(redirect_policy())
            .build()
            .expect("client");
        let (grid, _) = login_server(vec![("500 Internal Server Error", String::new(), String::new())]).await;
        let failed = login(&http, &synthetic_request(&grid, &[])).await;
        assert!(matches!(failed, Err(LoginError::Server(500))), "{failed:?}");
        let text = failed.expect_err("an error").to_string();
        assert!(text.contains("500"), "{text}");
        assert!(!text.contains("Internal Server Error"), "{text}");
    }

    /// A real login's limits with a short time limit, for the tests that
    /// wait for it.
    fn short_wait() -> ReplyLimits {
        ReplyLimits {
            time: std::time::Duration::from_millis(300),
            ..LOGIN_LIMITS
        }
    }

    /// #5035: a login server that accepts the connection and never answers
    /// (or a network that changed under the request) ends the login with
    /// a clear error once the time limit is reached, instead of waiting for
    /// the system's TCP timeout.
    #[tokio::test]
    async fn a_login_server_that_never_answers_times_out() {
        let http = reqwest::Client::builder()
            .no_proxy()
            .redirect(redirect_policy())
            .build()
            .expect("client");
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("listener");
        let url = format!("http://{}/login", listener.local_addr().expect("address"));
        let (held_tx, mut held_rx) = tokio::sync::mpsc::unbounded_channel();
        tokio::spawn(async move {
            // accept and hold the connections, never reading nor answering
            while let Ok((socket, _)) = listener.accept().await {
                if held_tx.send(socket).is_err() {
                    return;
                }
            }
        });
        let started = std::time::Instant::now();
        let failed = login_within(&http, &synthetic_request(&url, &[]), short_wait()).await;
        assert!(matches!(failed, Err(LoginError::TimedOut(0))), "{failed:?}");
        assert!(started.elapsed() < std::time::Duration::from_secs(10), "{:?}", started.elapsed());
        assert!(held_rx.try_recv().is_ok(), "the request reached the server");
        // the user's text names the limit and is not the network's own words
        let text = LoginError::TimedOut(LOGIN_TIMEOUT.as_secs()).to_string();
        assert_eq!(text, aurora_i18n::tr!("login-timed-out", seconds = 90u64).to_string());
        assert!(text.contains("90"), "{text}");
        assert_eq!(LOGIN_TIMEOUT, std::time::Duration::from_secs(90));
    }

    /// A reply that starts but stalls before its end counts against the
    /// same limit: it covers the whole request, the body included.
    #[tokio::test]
    async fn a_login_reply_that_stalls_midway_times_out() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let http = reqwest::Client::builder()
            .no_proxy()
            .redirect(redirect_policy())
            .build()
            .expect("client");
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("listener");
        let url = format!("http://{}/login", listener.local_addr().expect("address"));
        tokio::spawn(async move {
            let Ok((mut socket, _)) = listener.accept().await else { return };
            // the whole request first, as a server does
            let mut bytes = Vec::new();
            let mut buffer = [0; 8192];
            loop {
                let Ok(len) = socket.read(&mut buffer).await else { return };
                if len == 0 {
                    return;
                }
                bytes.extend_from_slice(&buffer[..len]);
                if let Some(start) = bytes.windows(4).position(|b| b == b"\r\n\r\n") {
                    let head = String::from_utf8_lossy(&bytes[..start]).to_ascii_lowercase();
                    let length = head
                        .lines()
                        .find_map(|l| l.strip_prefix("content-length:").and_then(|v| v.trim().parse::<usize>().ok()))
                        .unwrap_or(0);
                    if bytes.len() >= start + 4 + length {
                        break;
                    }
                }
            }
            let _ = socket
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/xml\r\nContent-Length: 1000\r\n\r\n<?xml")
                .await;
            // hold the connection open without the rest of the body
            std::future::pending::<()>().await;
            drop(socket);
        });
        let failed = login_within(&http, &synthetic_request(&url, &[]), short_wait()).await;
        assert!(matches!(failed, Err(LoginError::TimedOut(_))), "{failed:?}");
    }

    #[tokio::test]
    async fn the_same_server_is_followed_without_a_question() {
        let http = reqwest::Client::builder()
            .no_proxy()
            .redirect(redirect_policy())
            .build()
            .expect("client");
        // a 307 to another path, then a relative next_url: the same server
        let (grid, hits) = login_server(vec![
            ("307 Temporary Redirect", "Location: /login2\r\n".into(), String::new()),
            (
                "200 OK",
                String::new(),
                answer(&[("login", "indeterminate"), ("next_url", "/login3")]),
            ),
            ("200 OK", String::new(), wrong_password()),
        ])
        .await;
        let refused = login(&http, &synthetic_request(&grid, &[])).await;
        assert!(
            matches!(refused, Err(LoginError::Refused { ref reason, .. }) if reason == "key"),
            "{refused:?}"
        );
        assert_eq!(hits.load(std::sync::atomic::Ordering::SeqCst), 3);
    }

    #[test]
    fn other_grids_get_their_own_adapter_address() {
        let node = [0x00, 0x1b, 0x21, 0x3c, 0x4d, 0x5e];
        assert_eq!(adapter_for(SL_MAIN_GRID, Some(node)), Some(node));
        assert_eq!(adapter_for("https://grid.example/", None), None);
        let a = adapter_for("https://grid.example/", Some(node)).expect("an address");
        let b = adapter_for("https://other.example/", Some(node)).expect("an address");
        assert_ne!(a, node);
        assert_ne!(a, b);
        // locally administered, unicast
        assert_eq!(a[0] & 0x03, 0x02);
        assert_eq!(adapter_for("https://grid.example/", Some(node)), Some(a));
    }

    #[test]
    fn ll_vector() {
        let v = parse_ll_vector("[r0.98, r0.17, r0]").unwrap();
        assert!((v.x - 0.98).abs() < 1e-6 && (v.y - 0.17).abs() < 1e-6 && v.z == 0.0);
    }
}

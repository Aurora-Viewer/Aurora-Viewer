// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   [Second Life viewer] llcorehttp/_httpinternal.h
//     Copyright (C) 2012-2013, Linden Research, Inc.
//     originally LGPL 2.1 only
//   [Second Life viewer] llcorehttp/_httpoprequest.cpp
//     Copyright (C) 2012-2014, Linden Research, Inc.
//     originally LGPL 2.1 only
//   [Second Life viewer] llmessage/llcorehttputil.cpp
//     Copyright (C) 2014, Linden Research, Inc.
//     originally LGPL 2.1 only
//   [Second Life viewer] newview/llviewermedia.cpp, newview/llviewermedia.h,
//   newview/llwebprofile.cpp, newview/llwebprofile.h
//     Copyright (C) 2010-2011, Linden Research, Inc.
//     originally LGPL 2.1 only
//   [Firestorm] llimage/llimagepng.cpp, llimage/llimagepng.h,
//   newview/llpanelsnapshotprofile.cpp, newview/llviewermedia.cpp,
//   newview/llviewermedia.h, newview/llviewernetwork.cpp,
//   newview/llwebprofile.cpp, newview/llwebprofile.h
//     Copyright (C) 2010-2011, Linden Research, Inc.
//     originally LGPL 2.1 only
//   [Firestorm] newview/fsgridhandler.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     Copyright (C) 2012, arminweatherwax
//     Authors: James Cook, Richard Nelson
//     originally LGPL 2.1 only
//   [Firestorm] newview/skins/default/xui/en/panel_snapshot_profile.xml
//     Copyright (C) Linden Research, Inc. and The Phoenix Firestorm Project, Inc.
//     originally the sources' LICENSE (LGPL 2.1)
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Photos to the profile feed (LLWebProfile::uploadImageCoro / buildPostData
//! and LLViewerMedia::getOpenIDCookieCoro, LLPanelSnapshotProfile,
//! indra/newview, originally LGPL 2.1). The web profile is reached with the
//! OpenID cookie of the login (`media::openid`): a first GET of the profile
//! gives its own session cookie (the "auth cookie"), then
//! `snapshots/s3_upload_config` gives the form of the storage the PNG is
//! posted to, whose 303 is followed to finish the post.
//!
//! The cookies are session secrets: never logged.

use super::Aspect;
use reqwest::Url;
use reqwest::cookie::{CookieStore, Jar};
use reqwest::header::{COOKIE, LOCATION, REFERER, SET_COOKIE};
use serde::{Deserialize, Serialize};
use std::time::Duration;

/// LLWebProfile::MAX_WEB_DATASIZE: a larger PNG is likely refused.
pub const MAX_WEB_DATASIZE: usize = 8 * 1024 * 1024;
/// The caption's text editor (panel_snapshot_profile.xml, max_length).
pub const MAX_CAPTION: usize = 700;
/// buildPostData's boundary.
const BOUNDARY: &str = "----------------------------0123abcdefab";
const TIMEOUT: Duration = Duration::from_secs(60);
/// HTTP_REDIRECTS_DEFAULT (llcorehttp/_httpinternal.h): CURLOPT_MAXREDIRS.
const MAX_REDIRECTS: usize = 10;
/// LLViewerMedia::getHeaders' Content-Type (HTTP_CONTENT_XML).
const CONTENT_XML: &str = "application/xml";

/// The sizes of panel_snapshot_profile.xml's combo (Current Window,
/// 640x480, 800x600, 1024x768), as long sides with the chosen proportions
/// (LastSnapshotToProfileResolution: 640 by default).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ProfileSize {
    Window,
    S640,
    S800,
    S1024,
}

impl ProfileSize {
    pub const ALL: [ProfileSize; 4] = [ProfileSize::S640, ProfileSize::S800, ProfileSize::S1024, ProfileSize::Window];

    pub fn side(self) -> Option<u32> {
        match self {
            ProfileSize::S640 => Some(640),
            ProfileSize::S800 => Some(800),
            ProfileSize::S1024 => Some(1024),
            ProfileSize::Window => None,
        }
    }
}

/// The size of a photo for the profile: the preset as its long side with
/// the proportions, or the window's size.
pub fn capture_size(aspect: Aspect, size: ProfileSize, window: (u32, u32)) -> (u32, u32) {
    match size.side() {
        Some(long) => super::photo_size(aspect, super::Resolution::Custom, sides(aspect, long, window), window),
        None => super::photo_size(aspect, super::Resolution::Window, [0, 0], window),
    }
}

fn sides(aspect: Aspect, long: u32, window: (u32, u32)) -> [u32; 2] {
    let ratio = aspect.ratio((window.0.max(1), window.1.max(1)));
    if ratio >= 1.0 {
        [long, (long as f32 / ratio).round() as u32]
    } else {
        [(long as f32 * ratio).round() as u32, long]
    }
}

/// The grid's web profile address (LLGridManager::getWebProfileURL):
/// Second Life's, the beta grid's, or the `web_profile_url` of the login.
pub fn grid_web_profile(grid: &crate::settings::GridChoice, login_url: &str) -> Option<String> {
    match grid {
        crate::settings::GridChoice::SecondLife => Some("https://my.secondlife.com/".to_owned()),
        crate::settings::GridChoice::SecondLifeBeta => Some("https://my.secondlife-beta.com/".to_owned()),
        crate::settings::GridChoice::Custom => {
            // a grid names a web page, never a file
            Some(login_url.to_owned()).filter(|u| crate::link_trust::refused_scheme(u).is_none())
        }
    }
}

/// The grid's web profile address, lowercase like getProfileURL("").
pub fn profile_url(base: &str) -> Option<String> {
    let base = base.trim();
    if base.is_empty() {
        return None;
    }
    let mut url = base.to_lowercase();
    if !url.ends_with('/') {
        url.push('/');
    }
    Some(url)
}

/// What a post needs: the profile's address, the OpenID cookie of the
/// login (raw, as Firestorm sends it), the host of the sign-in it belongs
/// to (the login's `openid_url`) and the user agent.
#[derive(Clone)]
pub struct Web {
    pub profile: String,
    pub openid: String,
    pub openid_host: String,
    pub user_agent: String,
}

impl Web {
    /// Whether a step of the web profile's redirects carries the OpenID
    /// cookie and names the step before it (Referer). libcurl 7.54.1, the
    /// Second Life viewer's, keeps a Cookie header of the request on every
    /// host it is redirected to (the stripping came with 7.83), and
    /// CURLOPT_AUTOREFERER names the previous address there: the sign-in
    /// host, which needs the cookie to recognise the login, gets it
    /// (#5142). Deliberately stricter: only the profile's host and the
    /// sign-in's, the two hosts of that chain, so that neither the session
    /// cookie nor a sign-in's return address leaves the grid's sites; and
    /// only over HTTPS, but on this computer (the demo's web profile).
    pub(super) fn trusted_step(&self, url: &Url) -> bool {
        let Some(host) = url.host_str() else {
            return false;
        };
        if url.scheme() != "https" && !is_loopback(host) {
            return false;
        }
        let profile = Url::parse(&self.profile).ok();
        host.eq_ignore_ascii_case(&self.openid_host)
            || profile
                .as_ref()
                .and_then(Url::host_str)
                .is_some_and(|p| p.eq_ignore_ascii_case(host))
    }
}

/// `localhost` or a loopback address: the demo's web profile, never a grid.
fn is_loopback(host: &str) -> bool {
    host.eq_ignore_ascii_case("localhost")
        || host
            .trim_start_matches('[')
            .trim_end_matches(']')
            .parse::<std::net::IpAddr>()
            .is_ok_and(|a| a.is_loopback())
}

/// Scheme, host and path of an address, for the log: never its query,
/// which can hold a session's return address.
fn log_url(url: &Url) -> String {
    format!("{}://{}{}", url.scheme(), url.host_str().unwrap_or(""), url.path())
}

/// Where a post stopped (logged; the window says it failed, like
/// reportImageUploadStatus).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// The web profile gave no session cookie.
    NoCookie,
    /// The upload configuration was refused (HTTP status).
    Config(u16),
    /// The upload configuration could not be read.
    ConfigData,
    /// The image was refused (HTTP status).
    Upload(u16),
    /// No address to finish the post.
    NoRedirect,
    /// The post's last step failed (HTTP status).
    Finish(u16),
    Network,
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::NoCookie => write!(f, "the web profile gave no cookie"),
            Error::Config(s) => write!(f, "upload configuration refused (HTTP {s})"),
            Error::ConfigData => write!(f, "upload configuration unreadable"),
            Error::Upload(s) => write!(f, "image refused (HTTP {s})"),
            Error::NoRedirect => write!(f, "no address after the upload"),
            Error::Finish(s) => write!(f, "post not finished (HTTP {s})"),
            Error::Network => write!(f, "network error"),
        }
    }
}

/// LLURI::escape: everything but the unreserved characters percent-encoded.
pub fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for b in text.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// LLWebProfile::buildDefaultHeaders (LLViewerMedia::getHeaders) and the
/// auth cookie appended to them. One Content-Type only: the form's POST
/// replaces getHeaders' own (`httpHeaders->remove(CONTENT_TYPE)` in
/// uploadImageCoro), and a storage refuses a form sent with two (#5142).
fn request(
    http: &reqwest::Client,
    method: reqwest::Method,
    url: &str,
    web: &Web,
    auth: &str,
    content_type: &str,
) -> reqwest::RequestBuilder {
    http.request(method, url)
        .header("Accept", "*/*")
        .header("Content-Type", content_type)
        .header("Cookie", web.openid.as_str())
        .header("User-Agent", web.user_agent.as_str())
        .header("Cookie", auth)
        .timeout(TIMEOUT)
}

/// getOpenIDCookieCoro: the web profile with the OpenID cookie, redirects
/// followed; the last Set-Cookie of its last answer, path stripped, is the
/// auth cookie of the posts.
///
/// The redirects are followed here as libcurl follows them for LLCore
/// (_httpoprequest.cpp): its cookie engine is on (CURLOPT_COOKIEFILE ""),
/// so a cookie a step of the chain sets (the web profile's session, set
/// on the way back from the OpenID sign-in) goes with the next steps;
/// the OpenID cookie, a header of our own, goes with the steps on the
/// sign-in's host too, and each step names the one before
/// (CURLOPT_AUTOREFERER), both on the grid's hosts only
/// (`Web::trusted_step`). reqwest leaves its cookie store out
/// of a request that carries a Cookie header, and drops a Cookie header
/// and the cookies a redirect sets on another host: hence the loop
/// (#5142). The hosts and statuses of the chain are logged, never a
/// cookie.
pub async fn auth_cookie(web: &Web) -> Result<String, Error> {
    let http = aurora_proxy::http_client(|b| b.redirect(reqwest::redirect::Policy::none())).map_err(|_| Error::Network)?;
    let first = Url::parse(&web.profile).map_err(|_| Error::Network)?;
    let jar = Jar::default();
    let (mut url, mut referer) = (first, None::<Url>);
    let mut chain = Vec::new();
    // One deadline for the whole chain, as CURLOPT_TIMEOUT bounds a
    // transfer and its redirects together: a slow chain never holds the
    // post longer than one request would.
    let deadline = std::time::Instant::now() + TIMEOUT;
    for _ in 0..=MAX_REDIRECTS {
        let left = deadline.saturating_duration_since(std::time::Instant::now());
        if left.is_zero() {
            log::warn!("photo: web profile: timed out after {}", chain.join(" -> "));
            return Err(Error::Network);
        }
        let mut r = http
            .get(url.clone())
            .header("Accept", "*/*")
            .header("User-Agent", web.user_agent.as_str())
            .timeout(left);
        let trusted = web.trusted_step(&url);
        if trusted {
            r = r.header(COOKIE, web.openid.as_str());
        }
        if let Some(cookies) = jar.cookies(&url) {
            r = r.header(COOKIE, cookies);
        }
        if let Some(from) = &referer
            && trusted
        {
            r = r.header(REFERER, from.as_str());
        }
        let response = r.send().await.map_err(|_| Error::Network)?;
        let (status, headers) = (response.status(), response.headers());
        chain.push(format!("{} {}", status.as_u16(), log_url(&url)));
        jar.set_cookies(&mut headers.get_all(SET_COOKIE).iter(), &url);
        let next = matches!(status.as_u16(), 301 | 302 | 303 | 307 | 308)
            .then(|| headers.get(LOCATION)?.to_str().ok().and_then(|l| url.join(l).ok()))
            .flatten();
        if let Some(next) = next {
            referer = Some(std::mem::replace(&mut url, next));
            continue;
        }
        log::info!("photo: web profile session: {}", chain.join(" -> "));
        if !status.is_success() {
            log::warn!("photo: web profile: HTTP {}", status.as_u16());
            return Err(Error::NoCookie);
        }
        let cookie = crate::media::openid::last_set_cookie(headers)
            .map(|c| c.split(';').next().unwrap_or("").trim().to_owned())
            .filter(|c| !c.is_empty());
        if cookie.is_none() {
            log::warn!("photo: web profile: no cookie in its answer");
        }
        return cookie.ok_or(Error::NoCookie);
    }
    log::warn!("photo: web profile: more than {MAX_REDIRECTS} redirects: {}", chain.join(" -> "));
    Err(Error::NoCookie)
}

/// uploadImageCoro: the upload configuration, the form posted to its URL,
/// then the 303's address.
pub async fn post(web: &Web, auth: &str, png: Vec<u8>, caption: &str, add_location: bool) -> Result<(), Error> {
    // setFollowRedirects(false): the 303 is read, then followed by hand
    let http = aurora_proxy::http_client(|b| b.redirect(reqwest::redirect::Policy::none())).map_err(|_| Error::Network)?;
    let config_url = format!(
        "{}snapshots/s3_upload_config?caption={}&add_loc={}",
        web.profile,
        escape(caption),
        if add_location { "1" } else { "0" }
    );
    let response = request(&http, reqwest::Method::GET, &config_url, web, auth, CONTENT_XML)
        .send()
        .await
        .map_err(|_| Error::Network)?;
    if !response.status().is_success() {
        // where a refusal sends us (a sign-in page: the session was not
        // accepted), without the query
        let to = response
            .headers()
            .get(LOCATION)
            .and_then(|l| l.to_str().ok())
            .and_then(|l| Url::parse(&config_url).ok()?.join(l).ok());
        if let Some(to) = to {
            log::warn!(
                "photo: upload configuration: HTTP {} to {}",
                response.status().as_u16(),
                log_url(&to)
            );
        }
        return Err(Error::Config(response.status().as_u16()));
    }
    let bytes = response.bytes().await.map_err(|_| Error::Network)?;
    let config: serde_json::Value = serde_json::from_slice(&bytes).map_err(|_| Error::ConfigData)?;
    let upload_url = config["url"].as_str().filter(|u| !u.is_empty()).ok_or(Error::ConfigData)?;
    let body = form(&config["data"], &png);
    let multipart = format!("multipart/form-data; boundary={BOUNDARY}");
    let response = request(&http, reqwest::Method::POST, upload_url, web, auth, &multipart)
        .body(body)
        .send()
        .await
        .map_err(|_| Error::Network)?;
    let status = response.status();
    if !status.is_success() && status != reqwest::StatusCode::SEE_OTHER {
        return Err(Error::Upload(status.as_u16()));
    }
    let location = response
        .headers()
        .get(reqwest::header::LOCATION)
        .and_then(|v| v.to_str().ok())
        .filter(|l| !l.is_empty())
        .map(str::to_owned)
        .ok_or(Error::NoRedirect)?;
    let response = request(&http, reqwest::Method::GET, &location, web, auth, CONTENT_XML)
        .send()
        .await
        .map_err(|_| Error::Network)?;
    if response.status() != reqwest::StatusCode::OK {
        return Err(Error::Finish(response.status().as_u16()));
    }
    Ok(())
}

/// buildPostData: the storage form's fields, in the order the server needs,
/// then the PNG.
pub fn form(data: &serde_json::Value, png: &[u8]) -> Vec<u8> {
    let mut body = Vec::with_capacity(png.len() + 2048);
    for name in [
        "key",
        "AWSAccessKeyId",
        "acl",
        "Content-Type",
        "policy",
        "signature",
        "success_action_redirect",
    ] {
        let value = match &data[name] {
            serde_json::Value::String(s) => s.clone(),
            serde_json::Value::Null => String::new(),
            other => other.to_string(),
        };
        body.extend_from_slice(format!("--{BOUNDARY}\r\nContent-Disposition: form-data; name=\"{name}\"\r\n\r\n{value}\r\n").as_bytes());
    }
    body.extend_from_slice(
        format!(
            "--{BOUNDARY}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"snapshot.png\"\r\nContent-Type: image/png\r\n\r\n"
        )
        .as_bytes(),
    );
    body.extend_from_slice(png);
    body.extend_from_slice(format!("\r\n--{BOUNDARY}--\r\n").as_bytes());
    body
}

/// The PNG of a photo (RGBA rows top to bottom), like LLImagePNG.
pub fn encode_png(width: u32, height: u32, rgba: &[u8]) -> Result<Vec<u8>, String> {
    if rgba.len() != width as usize * height as usize * 4 {
        return Err("photo pixels".into());
    }
    let rgb: Vec<u8> = rgba.as_chunks::<4>().0.iter().flat_map(|p| [p[0], p[1], p[2]]).collect();
    let mut out = Vec::new();
    let progress = std::sync::atomic::AtomicU32::new(0);
    super::save::encode(&mut out, width, height, &rgb, super::FileFormat::Png, 0, &progress)?;
    Ok(out)
}

pub mod demo;

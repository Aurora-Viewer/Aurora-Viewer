// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   llcorehttp/_httpoprequest.cpp
//     Copyright (C) 2012-2014, Linden Research, Inc.
//     originally LGPL 2.1 only
//   llmessage/llcorehttputil.cpp
//     Copyright (C) 2014, Linden Research, Inc.
//     originally LGPL 2.1 only
//   newview/llviewermedia.cpp, newview/llviewermedia.h
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! OpenID cookie of the Second Life web pages (web profiles), as
//! LLViewerMedia::openIDSetupCoro / openIDCookieResponse / parseRawCookie
//! (`newview/llviewermedia.cpp`, originally LGPL 2.1): the login answer
//! carries `openid_url` and `openid_token`; the token is posted to the URL
//! and the `Set-Cookie` of the answer is given to the browsers that show
//! my.secondlife.com, which then know who we are; the raw value is what
//! the photo posts send to the web profile (mOpenIDCookie).
//!
//! The token and the cookie are session secrets: never logged.

use aurora_media::Cookie;
use parking_lot::Mutex;
use std::sync::Arc;

#[derive(Default, Clone)]
pub struct OpenId {
    cookie: Arc<Mutex<Option<Cookie>>>,
    /// The `Set-Cookie` value as received.
    raw: Arc<Mutex<Option<String>>>,
}

impl OpenId {
    /// Post the login token (once per session).
    pub fn start(&self, runtime: &tokio::runtime::Handle, http: reqwest::Client, url: String, token: String) {
        self.clear();
        let Some((scheme, authority)) = url
            .split_once("://")
            .map(|(s, rest)| (s.to_owned(), rest.split('/').next().unwrap_or("").to_owned()))
        else {
            return;
        };
        let (slot, raw_slot) = (self.cookie.clone(), self.raw.clone());
        runtime.spawn(async move {
            let resp = http
                .post(&url)
                .header("Accept", "*/*")
                .header("Content-Type", "application/x-www-form-urlencoded")
                .body(token)
                .send()
                .await;
            let raw = match resp {
                Ok(r) if r.status().is_success() => last_set_cookie(r.headers()).map(str::to_owned),
                Ok(r) => {
                    log::warn!("OpenID: HTTP {}", r.status().as_u16());
                    None
                }
                Err(e) => {
                    log::warn!("OpenID: {}", e.without_url());
                    None
                }
            };
            let Some(raw) = raw else {
                log::warn!("OpenID: no cookie in the answer");
                return;
            };
            match parse_raw_cookie(&raw, &scheme, &authority) {
                Some(c) => {
                    log::info!("OpenID: cookie received for {}", c.domain);
                    *slot.lock() = Some(c);
                    *raw_slot.lock() = Some(raw);
                }
                None => log::warn!("OpenID: unreadable cookie"),
            }
        });
    }

    pub fn cookie(&self) -> Option<Cookie> {
        self.cookie.lock().clone()
    }

    /// The raw cookie (LLViewerMedia::getHeaders' Cookie header).
    pub fn raw(&self) -> Option<String> {
        self.raw.lock().clone()
    }

    pub fn clear(&self) {
        *self.cookie.lock() = None;
        *self.raw.lock() = None;
    }
}

/// The `Set-Cookie` the Second Life viewer reads from an answer: the last
/// one. LLCore keeps every header of the last answer of a redirect chain
/// (HttpOpRequest::headerCallback starts over at each status line), and
/// HttpCoroHandler::buildHttpResult copies them into an LLSD map, where a
/// later `set-cookie` replaces an earlier one (llcorehttputil.cpp).
pub fn last_set_cookie(headers: &reqwest::header::HeaderMap) -> Option<&str> {
    headers
        .get_all(reqwest::header::SET_COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .rfind(|v| !v.is_empty())
}

/// parseRawCookie + the host / CEF URL of getOpenIDCookie: "name=value;..."
/// for `scheme://authority`; path "/", http-only and secure like Firestorm.
fn parse_raw_cookie(raw: &str, scheme: &str, authority: &str) -> Option<Cookie> {
    let (name, rest) = raw.split_once('=')?;
    let (value, _) = rest.split_once(';')?;
    // [user[:password]@]host[:port]
    let host = authority.rsplit_once('@').map_or(authority, |(_, h)| h);
    let host = host.rsplit_once(':').map_or(host, |(h, _)| h);
    Some(Cookie {
        uri: format!("{scheme}://{authority}"),
        name: name.to_owned(),
        value: value.to_owned(),
        domain: host.to_owned(),
        path: "/".into(),
        httponly: true,
        secure: true,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn raw_cookie() {
        let c = parse_raw_cookie("session=abc123; Path=/; HttpOnly", "https", "id.example.com:443").expect("cookie");
        assert_eq!((c.name.as_str(), c.value.as_str()), ("session", "abc123"));
        assert_eq!(
            (c.domain.as_str(), c.uri.as_str()),
            ("id.example.com", "https://id.example.com:443")
        );
        // LL needs the ';' after the value
        assert!(parse_raw_cookie("session=abc123", "https", "id.example.com").is_none());
    }

    #[test]
    fn the_last_set_cookie_wins() {
        let mut headers = reqwest::header::HeaderMap::new();
        assert_eq!(last_set_cookie(&headers), None);
        for cookie in ["balancer=1; path=/", "session=abc; path=/; HttpOnly"] {
            headers.append(reqwest::header::SET_COOKIE, reqwest::header::HeaderValue::from_static(cookie));
        }
        assert_eq!(last_set_cookie(&headers), Some("session=abc; path=/; HttpOnly"));
    }
}

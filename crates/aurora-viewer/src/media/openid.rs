// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   [Second Life viewer] llcorehttp/_httpoprequest.cpp
//     Copyright (C) 2012-2014, Linden Research, Inc.
//     originally LGPL 2.1 only
//   [Second Life viewer] llmessage/llcorehttputil.cpp
//     Copyright (C) 2014, Linden Research, Inc.
//     originally LGPL 2.1 only
//   [Second Life viewer] newview/llviewermedia.cpp, newview/llviewermedia.h
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//   [Firestorm] newview/llviewermedia.cpp, newview/llviewermedia.h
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

/// The OpenID cookie of the current login: parsed (its host is the
/// sign-in's) and the `Set-Cookie` value as received, kept together so
/// that a reader never pairs one login's cookie with another's host.
#[derive(Default)]
struct Current {
    /// Bumped by each login and each clear: the answer of an earlier
    /// login's sign-in, coming late, is dropped (#5142).
    login: u64,
    cookie: Option<(Cookie, String)>,
}

#[derive(Default, Clone)]
pub struct OpenId {
    current: Arc<Mutex<Current>>,
}

impl OpenId {
    /// Post the login token (once per session).
    pub fn start(&self, runtime: &tokio::runtime::Handle, http: reqwest::Client, url: String, token: String) {
        let login = self.clear();
        let Some((scheme, authority)) = url
            .split_once("://")
            .map(|(s, rest)| (s.to_owned(), rest.split('/').next().unwrap_or("").to_owned()))
        else {
            return;
        };
        let current = self.current.clone();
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
                    let domain = c.domain.clone();
                    if publish(&current, login, c, raw) {
                        log::info!("OpenID: cookie received for {domain}");
                    } else {
                        log::info!("OpenID: the answer of an earlier login is dropped");
                    }
                }
                None => log::warn!("OpenID: unreadable cookie"),
            }
        });
    }

    pub fn cookie(&self) -> Option<Cookie> {
        self.current().map(|(c, _)| c)
    }

    /// The parsed cookie and the raw one (LLViewerMedia::getHeaders'
    /// Cookie header), of the same login.
    pub fn current(&self) -> Option<(Cookie, String)> {
        self.current.lock().cookie.clone()
    }

    /// Forget the cookie; a sign-in still running publishes nothing.
    /// Returns the new login's number.
    pub fn clear(&self) -> u64 {
        let mut current = self.current.lock();
        current.login = current.login.wrapping_add(1);
        current.cookie = None;
        current.login
    }
}

/// Keep the cookie of a sign-in if its login is still the current one.
fn publish(current: &Mutex<Current>, login: u64, cookie: Cookie, raw: String) -> bool {
    let mut current = current.lock();
    if current.login != login {
        return false;
    }
    current.cookie = Some((cookie, raw));
    true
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

    /// A sign-in of an earlier login that answers late is dropped: the
    /// cookie and its host always come from the same login.
    #[test]
    fn a_late_sign_in_of_an_earlier_login_is_dropped() {
        let openid = OpenId::default();
        let cookie = |host: &str| parse_raw_cookie("session=abc; Path=/", "https", host).expect("cookie");
        let first = openid.clear();
        let second = openid.clear();
        assert!(!publish(
            &openid.current,
            first,
            cookie("id.one.example"),
            "session=old; Path=/".into()
        ));
        assert_eq!(openid.current(), None);
        assert!(publish(
            &openid.current,
            second,
            cookie("id.two.example"),
            "session=abc; Path=/".into()
        ));
        let (c, raw) = openid.current().expect("current");
        assert_eq!((c.domain.as_str(), raw.as_str()), ("id.two.example", "session=abc; Path=/"));
        // a logout forgets it, and the sign-in still running is dropped too
        openid.clear();
        assert!(!publish(
            &openid.current,
            second,
            cookie("id.two.example"),
            "session=abc; Path=/".into()
        ));
        assert_eq!(openid.cookie(), None);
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

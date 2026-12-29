// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/floatermedialists.cpp
//     Copyright (C) 2011, Sione Lomu
//     Copyright (C) 2011, The Phoenix Firestorm Project, Inc.
//     originally LGPL 2.1 only
//   newview/fscommon.cpp, newview/fscommon.h
//     Copyright (c) 2012 Ansariel Hiller @ Second Life
//     originally LGPL 2.1 only
//   newview/llviewerparcelmedia.cpp, newview/llviewerparcelmedia.h
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Media filter: asks before a parcel media, a media on a prim or the parcel
//! music reaches a site it has no rule for, and keeps the account's allow /
//! deny list. Port of the media filter of LLViewerParcelMedia
//! (filterMediaUrl, filterAudioUrl, the callback_media_alert* answers,
//! extractDomain, saveDomainFilterList / loadDomainFilterList) and of
//! FloaterMediaLists (indra/newview/llviewerparcelmedia.cpp,
//! floatermedialists.cpp, originally LGPL 2.1).
//!
//! The list is the account's `medialist.xml`, in the Legacy Viewer's format
//! (an LLSD array of `{domain, action}` maps): a list made there can be
//! copied over.
//!
//! Deliberate differences, each for the resident:
//! * media on a prim is filtered too (the Legacy Viewer filters the parcel
//!   media and music only), and the check comes before anything reaches the
//!   site, the request that discovers the media type included; media on
//!   our worn items (attachments, HUDs), whoever made them, is not asked
//!   about by default (the list's refusals still apply), closer to the
//!   Legacy Viewer, which asks about no prim media at all;
//! * a domain rule matches that domain and its subdomains at a dot
//!   (`example.com` no longer matches `badexample.com`), and the most
//!   precise rule wins (the URL, then the longest domain) instead of the
//!   first one added;
//! * "only this time" holds for that URL until logout, instead of until
//!   another URL is asked about;
//! * a `data:` URL is asked about under the domain "data", as the Legacy
//!   Viewer's extractDomain reads it (a page it holds can load any site,
//!   and what a page loads afterwards is never filtered, there as here);
//!   `about:blank` loads without a question;
//! * media from the world comes from the web: any other address (a script, a
//!   file, a page of the browser's own, a program's link...) never loads,
//!   whatever the list says and with the filter off too; `rtsp:` only where a
//!   video plugin plays it (macOS, Linux);
//! * one question that offers to remember the answer, instead of two in a
//!   row, with the first use's explanation in it (FirstMediaFilter) instead
//!   of a dialog before it.

use aurora_llsd::{Llsd, Map};
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::time::{Duration, Instant};

/// The account's file, as the Legacy Viewer names it (LL_PATH_PER_SL_ACCOUNT).
pub const FILE: &str = "medialist.xml";

/// A question nothing asks for any more (the media went away, the music
/// stopped) is dropped after this.
const STALE: Duration = Duration::from_secs(2);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Allow,
    Deny,
}

impl Action {
    fn as_str(self) -> &'static str {
        match self {
            Action::Allow => "allow",
            Action::Deny => "deny",
        }
    }
}

/// One entry of the list: a domain (with its subdomains) or a whole URL.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rule {
    pub pattern: String,
    pub action: Action,
}

impl Rule {
    pub fn is_url(&self) -> bool {
        self.pattern.contains("://")
    }
}

/// What asks to load.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    ParcelMedia,
    PrimMedia,
    Music,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    Allow,
    Deny,
    /// No rule: the question is asked, nothing loads until it is answered.
    Ask,
}

/// What an answer is kept for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Remember {
    /// This URL, until logout.
    #[default]
    Once,
    /// The domain, in the list.
    Domain,
    /// The URL, in the list.
    Url,
}

#[derive(Debug, Clone)]
pub struct Question {
    pub url: String,
    pub domain: String,
    pub source: Source,
    last_seen: Instant,
}

/// A change made in the preferences' list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Edit {
    /// A domain (or a URL) typed by the resident, allowed or denied; an
    /// entry for the same domain changes.
    Set(String, Action),
    Remove(String),
}

#[derive(Default)]
pub struct MediaFilter {
    rules: Vec<Rule>,
    /// The account's file (none in the demo: nothing is written).
    path: Option<PathBuf>,
    /// "Only this time" answers, by URL.
    session: HashMap<String, Action>,
    questions: VecDeque<Question>,
    /// URLs just denied from the question: the refusal that follows is
    /// not told in the chat a second time.
    just_denied: HashSet<String>,
    /// Lines for the local chat (FSCommon::report_to_nearby_chat), drained
    /// by the app.
    pub messages: Vec<String>,
    /// Radio intent survives refusals. Suppress the same refusal on successive
    /// frames, as LLViewerParcelMedia::filterAudioUrl does with mAudioLastURL.
    denied_music: Option<String>,
}

/// Schemes whose URLs name no site: asked about under the scheme's name,
/// as extractDomain makes `data:text/html,...` the domain "data".
const HOSTLESS: [&str; 3] = ["data", "about", "mailto"];

/// Schemes media from the world loads, besides `about:blank`: the web, a page
/// written in its own address (`data:`), and a radio's `icy:` (HTTP).
const ACCEPTED: [&str; 4] = ["http", "https", "data", "icy"];

/// Schemes the browser reads as such even before a number, where
/// `computer:8000` is a host and its port.
const NEVER_A_HOST: [&str; 10] = [
    "javascript",
    "vbscript",
    "file",
    "blob",
    "filesystem",
    "view-source",
    "chrome",
    "chrome-extension",
    "chrome-devtools",
    "devtools",
];

fn is_scheme(s: &str) -> bool {
    s.starts_with(|c: char| c.is_ascii_alphabetic()) && s.chars().all(|c| c.is_ascii_alphanumeric() || "+-.".contains(c))
}

/// The scheme of a URL, lower case, when it has one (`host:port` has none).
fn scheme_of(url: &str) -> Option<String> {
    let (scheme, rest) = url.split_once(':')?;
    let port = !rest.starts_with("//")
        && rest
            .split(['/', '?', '#'])
            .next()
            .is_some_and(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()));
    let scheme = is_scheme(scheme).then(|| scheme.to_ascii_lowercase())?;
    (!port || NEVER_A_HOST.contains(&scheme.as_str())).then_some(scheme)
}

/// A URL as the browser reads it: without the spaces and control characters
/// around it, nor the tabs and line breaks in it.
fn as_read(url: &str) -> String {
    url.trim_matches(|c: char| c.is_whitespace() || c.is_control())
        .chars()
        .filter(|c| !matches!(c, '\t' | '\n' | '\r'))
        .collect()
}

/// Whether a URL without a scheme starts with a host. One that starts with
/// anything else (`//`, `\\`, `/`, `~`...) is a path, which the browser may
/// take for a file.
fn starts_with_host(url: &str) -> bool {
    let host = url.split(['/', '?', '#', '\\']).next().unwrap_or("");
    host.starts_with(|c: char| c.is_alphanumeric() || c == '[') && host.chars().all(|c| c.is_alphanumeric() || "-._:@[]".contains(c))
}

/// The scheme of a media URL that never loads from the world (any but
/// `ACCEPTED` and `about:blank`), for the chat line and the log; `None` for
/// any other URL. A path is a `file`.
pub fn refused_scheme(url: &str) -> Option<String> {
    let url = as_read(url);
    let Some(scheme) = scheme_of(&url) else {
        return (!url.is_empty() && !starts_with_host(&url)).then(|| "file".to_owned());
    };
    let accepted = match scheme.as_str() {
        "about" => {
            let page = url["about:".len()..].split(['?', '#']).next().unwrap_or("");
            page.eq_ignore_ascii_case("blank")
        }
        "rtsp" => !aurora_media::browser_plays_video(),
        scheme => ACCEPTED.contains(&scheme),
    };
    (!accepted).then_some(scheme)
}

/// The URL a plugin is given: one without a scheme is a web address, told to
/// the browser rather than left for it to guess.
pub fn address(url: &str) -> String {
    let url = as_read(url);
    if url.is_empty() || scheme_of(&url).is_some() {
        url
    } else {
        format!("http://{url}")
    }
}

/// What a URL leads to, before any rule.
#[derive(Debug, PartialEq, Eq)]
enum Target {
    /// A site, by its domain (a pseudo-domain for `data:`).
    Site(String),
    /// `about:blank`: an empty page.
    Blank,
    /// A scheme `refused_scheme` names.
    Refused(String),
}

fn target(url: &str) -> Target {
    let url = url.trim();
    if let Some(scheme) = refused_scheme(url) {
        return Target::Refused(scheme);
    }
    match domain(url) {
        Some(host) => Target::Site(host),
        // extractDomain keeps what comes before the first ":" of a URL
        // without "//" ("data"); `about:blank` is all that is left of
        // `about:`, and an empty URL loads nothing
        None => match scheme_of(url) {
            Some(scheme) if scheme != "about" => Target::Site(scheme),
            _ => Target::Blank,
        },
    }
}

/// LLViewerParcelMedia::extractDomain: the host of a URL, lower case,
/// without the scheme, the user, the port nor the path; a URL without a
/// scheme starts with its host. `None` for a URL without a host (`data:`,
/// `about:`, `file:///`): `target` names those.
pub fn domain(url: &str) -> Option<String> {
    let url = url.trim();
    let rest = match url.find("://") {
        Some(i) if is_scheme(&url[..i]) => &url[i + 3..],
        _ => {
            let scheme = url.split(':').next().unwrap_or("");
            if url.contains(':') && HOSTLESS.iter().any(|s| scheme.eq_ignore_ascii_case(s)) {
                return None;
            }
            url
        }
    };
    let host = rest.split(['/', '?', '#', '\\']).next().unwrap_or("");
    let host = host.rsplit_once('@').map_or(host, |(_, h)| h);
    let host = if let Some(v6) = host.strip_prefix('[') {
        v6.split(']').next().unwrap_or("")
    } else {
        host.split(':').next().unwrap_or("")
    };
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    (!host.is_empty()).then_some(host)
}

/// The list's answer for a URL: its own entry, else the most precise
/// domain.
fn rule_for(rules: &[Rule], url: &str, host: &str) -> Option<Action> {
    if let Some(r) = rules.iter().find(|r| r.is_url() && r.pattern == url) {
        return Some(r.action);
    }
    rules
        .iter()
        .filter(|r| !r.is_url() && covers(&r.pattern, host))
        .max_by_key(|r| r.pattern.len())
        .map(|r| r.action)
}

/// A domain rule covers the domain itself and its subdomains.
fn covers(pattern: &str, host: &str) -> bool {
    host == pattern || host.strip_suffix(pattern).is_some_and(|sub| sub.ends_with('.'))
}

/// What the preferences' field makes of a typed entry (onWhitelistAdd /
/// handleAddDomainCallback): a URL stays whole when it has a path,
/// anything else becomes its domain.
fn pattern_of(typed: &str) -> Option<String> {
    let typed = typed.trim();
    if typed.contains("://") {
        let host = domain(typed)?;
        let path = typed.split_once("://").map_or("", |(_, r)| r.trim_start_matches(|c| c != '/'));
        return Some(if path.trim_matches('/').is_empty() {
            host
        } else {
            typed.to_string()
        });
    }
    domain(&format!("http://{typed}"))
}

/// The rules of a `medialist.xml`.
pub fn parse(bytes: &[u8]) -> Result<Vec<Rule>, String> {
    let data = aurora_llsd::from_xml(bytes).map_err(|e| format!("{e:?}"))?;
    let mut filter = MediaFilter::default();
    for entry in data.as_array() {
        let action = match entry.get("action").as_str() {
            "allow" => Action::Allow,
            "deny" => Action::Deny,
            _ => continue,
        };
        if let Some(pattern) = pattern_of(entry.get("domain").as_str()) {
            filter.put(pattern, action);
        }
    }
    Ok(filter.rules)
}

impl MediaFilter {
    /// loadDomainFilterList: the account's list.
    pub fn load(path: PathBuf) -> Self {
        let mut filter = MediaFilter {
            path: Some(path.clone()),
            ..MediaFilter::default()
        };
        // a save of it still under way (a logout's) lands first
        crate::saves::wait_for(&path, crate::saves::BEFORE_READ);
        let file = crate::tolerant::read_list(path.clone());
        filter.path = file.save_to;
        let Some(bytes) = file.bytes else { return filter };
        match parse(&bytes) {
            Ok(rules) => filter.rules = rules,
            Err(e) => {
                log::warn!("media filter list unreadable: {e}");
                crate::tolerant::backup_bytes(&path, bytes);
                return filter;
            }
        }
        log::info!("media filter: {} entries", filter.rules.len());
        filter
    }

    /// A Legacy Viewer's rules added to the list, adding only: a pattern
    /// the list has keeps its answer. The number of rules added; on a failed
    /// save the list stays as it was, in the file too.
    pub fn merge(&mut self, rules: Vec<Rule>) -> std::io::Result<usize> {
        let before = self.rules.len();
        for rule in rules {
            if !self.rules.iter().any(|r| r.pattern == rule.pattern) {
                self.rules.push(rule);
            }
        }
        let added = self.rules.len() - before;
        if added > 0 {
            if let Err(e) = self.write_now() {
                self.rules.truncate(before);
                return Err(e);
            }
            // again by the save thread, flushed to the disk, after any save
            // of the file it still holds
            self.save();
            // the questions a new rule settles go too
            let (rules, session) = (&self.rules, &self.session);
            self.questions
                .retain(|o| !session.contains_key(&o.url) && rule_for(rules, &o.url, &o.domain).is_none());
        }
        Ok(added)
    }

    /// saveDomainFilterList, written by a save thread (saves.rs): an edit
    /// does not wait for the disk on the frame.
    fn save(&self) {
        let Some((path, xml)) = self.file() else {
            return;
        };
        crate::saves::replace(path.clone(), move || {
            if let Some(dir) = path.parent() {
                let _ = std::fs::create_dir_all(dir);
            }
            if let Err(e) = crate::atomic_file::write(&path, &xml) {
                log::warn!("media filter list not saved: {e}");
            }
        });
    }

    /// In one step, for the import, which has to know it worked: a full
    /// disk leaves the old list. No disk flush, on the frame thread: the
    /// save that follows flushes it.
    fn write_now(&self) -> std::io::Result<()> {
        let Some((path, xml)) = self.file() else {
            return Ok(());
        };
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        crate::atomic_file::publish(&path, &xml)
    }

    /// The file's path and contents.
    fn file(&self) -> Option<(PathBuf, Vec<u8>)> {
        let path = self.path.as_ref()?;
        let list = self
            .rules
            .iter()
            .map(|r| {
                let mut m = Map::new();
                m.insert("domain".into(), Llsd::from(r.pattern.as_str()));
                m.insert("action".into(), Llsd::from(r.action.as_str()));
                Llsd::Map(m)
            })
            .collect();
        Some((path.clone(), aurora_llsd::to_xml(&Llsd::Array(list))))
    }

    pub fn rules(&self) -> &[Rule] {
        &self.rules
    }

    /// filterMediaUrl / filterAudioUrl, called every frame for what wants
    /// to load: the list, then this session's answers, else the question.
    /// A refusal is told in the local chat.
    pub fn check(&mut self, url: &str, source: Source) -> Verdict {
        let url = url.trim();
        let notify = source != Source::Music || self.denied_music.as_deref() != Some(url);
        let verdict = self.decide(url, source, true, notify);
        if source == Source::Music {
            match verdict {
                Verdict::Deny if notify => self.denied_music = Some(url.to_owned()),
                Verdict::Deny => {}
                _ => self.denied_music = None,
            }
        }
        verdict
    }

    /// The same for a media the resident trusts without being asked (on
    /// worn items they made): a site the list or this session refused stays
    /// refused, any other loads, and no question is queued.
    pub fn check_trusted(&mut self, url: &str, source: Source) -> Verdict {
        self.decide(url, source, false, true)
    }

    /// A URL that never loads (`refused_scheme`): told in the local chat,
    /// whether the filter is on or not. True when refused.
    pub fn refuse_scheme(&mut self, url: &str, source: Source) -> bool {
        let Some(scheme) = refused_scheme(url) else {
            return false;
        };
        log::info!("media filter: a {scheme}: URL blocked");
        let what = format!("{scheme}:");
        self.messages.push(match source {
            Source::Music => aurora_i18n::tr!("media-filter-music-blocked", domain = what),
            _ => aurora_i18n::tr!("media-filter-media-blocked", domain = what),
        });
        true
    }

    fn decide(&mut self, url: &str, source: Source, ask: bool, notify: bool) -> Verdict {
        let url = url.trim();
        let host = match target(url) {
            Target::Site(host) => host,
            Target::Blank => return Verdict::Allow,
            Target::Refused(_) => {
                if notify {
                    self.refuse_scheme(url, source);
                }
                return Verdict::Deny;
            }
        };
        match rule_for(&self.rules, url, &host).or_else(|| self.session.get(url).copied()) {
            Some(Action::Allow) => Verdict::Allow,
            Some(Action::Deny) => {
                if !self.just_denied.remove(url) && notify {
                    log::info!("media filter: {host} blocked");
                    self.messages.push(match source {
                        Source::Music => aurora_i18n::tr!("media-filter-music-blocked", domain = host),
                        _ => aurora_i18n::tr!("media-filter-media-blocked", domain = host),
                    });
                }
                Verdict::Deny
            }
            None if !ask => Verdict::Allow,
            None => {
                let now = Instant::now();
                match self.questions.iter_mut().find(|q| q.url == url) {
                    Some(q) => q.last_seen = now,
                    None => {
                        log::info!("media filter: asking about {host}");
                        self.questions.push_back(Question {
                            url: url.to_string(),
                            domain: host,
                            source,
                            last_seen: now,
                        });
                    }
                }
                Verdict::Ask
            }
        }
    }

    /// The question to show (one at a time, the oldest first); those
    /// nothing asks for any more are dropped.
    pub fn question(&mut self) -> Option<&Question> {
        self.questions.retain(|q| q.last_seen.elapsed() < STALE);
        self.questions.front()
    }

    /// callback_media_alert2 / callback_media_alert_single: the answer to
    /// the question about `url`, kept as `remember` says.
    pub fn answer(&mut self, url: &str, allow: bool, remember: Remember) {
        let Some(i) = self.questions.iter().position(|q| q.url == url) else {
            return;
        };
        let Some(q) = self.questions.remove(i) else {
            return;
        };
        let action = if allow { Action::Allow } else { Action::Deny };
        let music = q.source == Source::Music;
        let told = match (remember, allow, music) {
            (Remember::Once, ..) => None,
            (Remember::Domain, true, false) => Some(aurora_i18n::tr!("media-filter-media-domain-allowed", domain = q.domain.clone())),
            (Remember::Domain, false, false) => Some(aurora_i18n::tr!("media-filter-media-domain-blocked", domain = q.domain.clone())),
            (Remember::Domain, true, true) => Some(aurora_i18n::tr!("media-filter-music-domain-allowed", domain = q.domain.clone())),
            (Remember::Domain, false, true) => Some(aurora_i18n::tr!("media-filter-music-domain-blocked", domain = q.domain.clone())),
            (Remember::Url, true, false) => Some(aurora_i18n::tr!("media-filter-media-url-allowed", url = q.url.clone())),
            (Remember::Url, false, false) => Some(aurora_i18n::tr!("media-filter-media-url-blocked", url = q.url.clone())),
            (Remember::Url, true, true) => Some(aurora_i18n::tr!("media-filter-music-url-allowed", url = q.url.clone())),
            (Remember::Url, false, true) => Some(aurora_i18n::tr!("media-filter-music-url-blocked", url = q.url.clone())),
        };
        self.messages.extend(told);
        match remember {
            Remember::Once => {
                self.session.insert(q.url.clone(), action);
            }
            Remember::Domain => self.set(q.domain.clone(), action),
            Remember::Url => self.set(q.url.clone(), action),
        }
        if !allow {
            self.just_denied.insert(q.url.clone());
        }
        // the questions this answer settles go too
        let (rules, session) = (&self.rules, &self.session);
        self.questions
            .retain(|o| !session.contains_key(&o.url) && rule_for(rules, &o.url, &o.domain).is_none());
    }

    /// A change from the preferences' list.
    pub fn apply(&mut self, edit: Edit) {
        match edit {
            Edit::Set(typed, action) => {
                if let Some(pattern) = pattern_of(&typed) {
                    self.set(pattern, action);
                }
            }
            Edit::Remove(pattern) => {
                let before = self.rules.len();
                self.rules.retain(|r| r.pattern != pattern);
                if self.rules.len() != before {
                    self.save();
                }
            }
        }
    }

    /// An entry added, or changed when the list has it already.
    fn set(&mut self, pattern: String, action: Action) {
        self.put(pattern, action);
        self.save();
    }

    fn put(&mut self, pattern: String, action: Action) {
        match self.rules.iter_mut().find(|r| r.pattern == pattern) {
            Some(r) => r.action = action,
            None => self.rules.push(Rule { pattern, action }),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parcel_music_refusals_are_quiet_but_rule_changes_and_consent_are_rechecked() {
        let mut filter = MediaFilter::default();
        let station = "https://radio.example/live";
        assert_eq!(filter.check(station, Source::Music), Verdict::Ask);
        assert_eq!(filter.questions.len(), 1);
        filter.answer(station, false, Remember::Once);
        let messages = filter.messages.len();
        for _ in 0..8 {
            assert_eq!(filter.check(station, Source::Music), Verdict::Deny);
        }
        assert_eq!(filter.messages.len(), messages);
        filter.apply(Edit::Set("radio.example".into(), Action::Allow));
        assert_eq!(filter.check(station, Source::Music), Verdict::Allow);
        filter.apply(Edit::Set("radio.example".into(), Action::Deny));
        for _ in 0..8 {
            assert_eq!(filter.check(station, Source::Music), Verdict::Deny);
        }
        assert_eq!(filter.messages.len(), messages + 1, "a newly blocked station is still reported");
        filter.apply(Edit::Remove("radio.example".into()));
        assert_eq!(filter.check("https://new.example/live", Source::Music), Verdict::Ask);
        assert_eq!(filter.questions.len(), 1);
        filter.answer("https://new.example/live", true, Remember::Once);
        assert_eq!(filter.check("https://new.example/live", Source::Music), Verdict::Allow);
    }

    #[test]
    fn parcel_music_refused_by_the_list_is_told_once_per_url() {
        // LLViewerParcelMedia::filterAudioUrl reports MediaFilterAudioContentBlocked
        // for each blocked station, not on every frame's recheck.
        let mut f = MediaFilter::default();
        f.apply(Edit::Set("blocked.example".into(), Action::Deny));
        for _ in 0..10 {
            assert_eq!(f.check("https://blocked.example/a", Source::Music), Verdict::Deny);
        }
        assert_eq!(f.messages.len(), 1);
        assert_eq!(f.check("https://blocked.example/b", Source::Music), Verdict::Deny);
        assert_eq!(f.messages.len(), 2, "a new denied music URL is told again");
    }

    #[test]
    fn merge_adds_only_and_settles_the_questions_it_answers() {
        let rule = |pattern: &str, action| Rule {
            pattern: pattern.into(),
            action,
        };
        let mut f = MediaFilter::default();
        f.apply(Edit::Set("kept.example".into(), Action::Allow));
        assert_eq!(f.check("http://new.example/a", Source::ParcelMedia), Verdict::Ask);
        let legacy = vec![rule("kept.example", Action::Deny), rule("new.example", Action::Deny)];
        assert_eq!(f.merge(legacy.clone()).unwrap(), 1);
        assert_eq!(f.rules, [rule("kept.example", Action::Allow), rule("new.example", Action::Deny)]);
        assert!(f.question().is_none());
        assert_eq!(f.merge(legacy).unwrap(), 0);
    }

    #[test]
    fn a_merge_that_cannot_be_saved_leaves_the_list_as_it_was() {
        let rule = |pattern: &str| Rule {
            pattern: pattern.into(),
            action: Action::Deny,
        };
        let dir = std::env::temp_dir().join(format!("aurora-media-filter-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        // the file's folder is a file
        std::fs::write(dir.join("taken"), "").unwrap();
        let mut f = MediaFilter {
            rules: vec![rule("kept.example")],
            path: Some(dir.join("taken").join(FILE)),
            ..MediaFilter::default()
        };
        assert!(f.merge(vec![rule("new.example")]).is_err());
        assert_eq!(f.rules, [rule("kept.example")]);
        f.path = Some(dir.join(FILE));
        assert_eq!(f.merge(vec![rule("new.example")]).unwrap(), 1);
        assert_eq!(MediaFilter::load(dir.join(FILE)).rules.len(), 2);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn an_edit_saved_before_a_merge_never_lands_after_it() {
        let dir = std::env::temp_dir().join(format!("aurora-media-filter-{}", uuid::Uuid::new_v4()));
        let path = dir.join(FILE);
        let mut f = MediaFilter::load(path.clone());
        // ordinary edits go to the writer, one after the other
        for i in 0..20 {
            f.apply(Edit::Set(format!("edit{i}.example"), Action::Allow));
        }
        let rule = Rule {
            pattern: "imported.example".into(),
            action: Action::Deny,
        };
        assert_eq!(f.merge(vec![rule]).unwrap(), 1);
        crate::saves::wait_for(&path, crate::saves::BEFORE_READ);
        assert_eq!(MediaFilter::load(path).rules, f.rules);
        assert_eq!(f.rules.len(), 21);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn domain_is_the_host_alone() {
        assert_eq!(domain("http://Example.COM/video.mp4").as_deref(), Some("example.com"));
        assert_eq!(
            domain("https://user:pa@ss@media.example.com:8443/x?y#z").as_deref(),
            Some("media.example.com")
        );
        assert_eq!(domain("rtsp://stream.example.net:554").as_deref(), Some("stream.example.net"));
        assert_eq!(domain("http://example.com?tracking=1").as_deref(), Some("example.com"));
        assert_eq!(domain("http://[2001:db8::1]:8000/live").as_deref(), Some("2001:db8::1"));
        assert_eq!(domain("http://example.com./").as_deref(), Some("example.com"));
        // no scheme: the host comes first
        assert_eq!(domain("radio.example.org:8000/live").as_deref(), Some("radio.example.org"));
        // no host: nothing to ask about, whatever the page holds
        assert_eq!(domain("data:text/html,<p>hello</p>"), None);
        assert_eq!(domain("data:text/html,<img src='http://tracker.example/p'>"), None);
        assert_eq!(domain("about:blank"), None);
        assert_eq!(domain("file:///C:/page.html"), None);
    }

    #[test]
    fn a_domain_rule_covers_its_subdomains_at_a_dot() {
        assert!(covers("example.com", "example.com"));
        assert!(covers("example.com", "media.example.com"));
        assert!(!covers("example.com", "badexample.com"));
        assert!(!covers("media.example.com", "example.com"));
    }

    #[test]
    fn the_most_precise_rule_wins() {
        let mut f = MediaFilter::default();
        f.set("example.com".into(), Action::Allow);
        f.set("ads.example.com".into(), Action::Deny);
        f.set("http://ads.example.com/ok.mp4".into(), Action::Allow);
        assert_eq!(f.check("http://www.example.com/", Source::ParcelMedia), Verdict::Allow);
        assert_eq!(f.check("http://ads.example.com/", Source::ParcelMedia), Verdict::Deny);
        assert_eq!(f.check("http://ads.example.com/ok.mp4", Source::ParcelMedia), Verdict::Allow);
        assert_eq!(f.messages.len(), 1, "the refusal is told");
    }

    #[test]
    fn an_unknown_site_is_asked_about_once() {
        let mut f = MediaFilter::default();
        assert_eq!(f.check("http://a.example/1", Source::PrimMedia), Verdict::Ask);
        assert_eq!(f.check("http://a.example/1", Source::PrimMedia), Verdict::Ask);
        assert_eq!(f.check("http://b.example/", Source::Music), Verdict::Ask);
        assert_eq!(f.question().map(|q| q.domain.as_str()), Some("a.example"));
        assert_eq!(f.questions.len(), 2);
    }

    #[test]
    fn a_data_page_is_asked_about_as_the_domain_data() {
        let mut f = MediaFilter::default();
        let page = "data:text/html,<script>location='http://a.example/'</script>";
        assert_eq!(f.check(page, Source::PrimMedia), Verdict::Ask);
        assert_eq!(f.question().map(|q| q.domain.as_str()), Some("data"));
        // a worn item does not ask, but a refusal of "data" holds
        assert_eq!(f.check_trusted("DATA:text/plain,x", Source::PrimMedia), Verdict::Allow);
        f.answer(page, false, Remember::Domain);
        assert_eq!(
            f.rules,
            vec![Rule {
                pattern: "data".into(),
                action: Action::Deny
            }]
        );
        assert_eq!(f.check("data:text/html,other", Source::ParcelMedia), Verdict::Deny);
        assert_eq!(f.check_trusted("data:text/html,other", Source::PrimMedia), Verdict::Deny);
        // remembered as allowed, as in the Legacy Viewer's list
        f.apply(Edit::Set("data".into(), Action::Allow));
        assert_eq!(f.check(page, Source::PrimMedia), Verdict::Allow);
        // an empty page needs no question
        let mut f = MediaFilter::default();
        for url in ["about:blank", "About:Blank", "about:blank#top", ""] {
            assert_eq!(f.check(url, Source::PrimMedia), Verdict::Allow, "{url:?}");
        }
        assert!(f.question().is_none());
    }

    #[test]
    fn scripts_files_and_browser_pages_never_load() {
        for url in [
            "javascript:alert(1)",
            "javascript:1",
            " JavaScript:void(0)",
            "java\tscript:alert(1)",
            "\u{1}javascript:alert(1)",
            "vbscript:msgbox(1)",
            "file:///C:/Users/x/secret.txt",
            "FILE://server/share/page.html",
            "file:page.html",
            "blob:https://a.example/0e346d8b-4433-4d66-a6b0-fd37083abc4c",
            "filesystem:https://a.example/temporary/x",
            "view-source:file:///C:/x",
            "chrome://settings",
            "devtools://devtools/bundled/inspector.html",
            "about:version",
            "about:srcdoc",
            "file:1",
            // a path is a file too, however it is written
            "//computer/folder/film.mp4",
            r"\\computer\folder\film.mp4",
            r"/\computer/folder",
            "\u{a0}//computer/folder",
            "\t/\t/computer/folder",
            "/etc/passwd",
            "~/film.mp4",
            r"C:\film.mp4",
            "C|/film.mp4",
            // no media of the web
            "ftp://a.example/film.mp4",
            "smb://computer/folder",
            "mailto:someone@a.example",
            "secondlife:///app/agent/x/about",
            "search-ms:query=x",
        ] {
            assert!(refused_scheme(url).is_some(), "{url:?}");
            let mut f = MediaFilter::default();
            // whatever the list says, trusted or not
            f.apply(Edit::Set("javascript".into(), Action::Allow));
            f.apply(Edit::Set("file".into(), Action::Allow));
            assert_eq!(f.check(url, Source::PrimMedia), Verdict::Deny, "{url:?}");
            assert_eq!(f.check_trusted(url, Source::PrimMedia), Verdict::Deny, "{url:?}");
            assert_eq!(f.check(url, Source::Music), Verdict::Deny, "{url:?}");
            assert!(f.question().is_none(), "{url:?}");
            assert_eq!(f.messages.len(), 3, "told each time: {url:?}");
        }
        // only the scheme is named, never the rest of the URL
        let mut f = MediaFilter::default();
        f.check("file:///C:/Users/x/secret.txt", Source::ParcelMedia);
        assert!(f.messages[0].contains("file:") && !f.messages[0].contains("secret"));
        for url in [
            "http://a.example/file:x",
            "https://a.example/?u=javascript:1",
            "radio.example.org:8000/live",
            "localhost:8000",
            "mynas:8000/live",
            "www.example.com",
            "été.example/film.mp4",
            "[2001:db8::1]:8000/live",
            " https://a.example/x\n",
            "HTTP://a.example/x",
            "icy://radio.example:8000/",
            "about:blank",
            "data:text/html,x",
            "",
        ] {
            assert_eq!(refused_scheme(url), None, "{url:?}");
        }
        // only a video plugin plays it
        assert_eq!(
            refused_scheme("rtsp://stream.example.net:554").is_some(),
            aurora_media::browser_plays_video()
        );
    }

    #[test]
    fn the_browser_is_given_a_whole_address() {
        assert_eq!(address("www.example.com/film.mp4"), "http://www.example.com/film.mp4");
        assert_eq!(address(" radio.example.org:8000/live\n"), "http://radio.example.org:8000/live");
        for whole in ["https://a.example/x", "data:text/html,a b", "about:blank", ""] {
            assert_eq!(address(whole), whole);
        }
    }

    #[test]
    fn answers_are_kept_as_asked() {
        let mut f = MediaFilter::default();
        // only this time: this URL, not the domain
        f.check("http://a.example/1", Source::ParcelMedia);
        f.answer("http://a.example/1", true, Remember::Once);
        assert_eq!(f.check("http://a.example/1", Source::ParcelMedia), Verdict::Allow);
        assert_eq!(f.check("http://a.example/2", Source::ParcelMedia), Verdict::Ask);
        assert!(f.rules.is_empty());
        // the domain: every URL of it, and the other questions about it go
        f.check("http://media.b.example/3", Source::PrimMedia);
        f.check("http://b.example/4", Source::PrimMedia);
        f.answer("http://b.example/4", false, Remember::Domain);
        assert!(f.questions.iter().all(|q| !q.domain.ends_with("b.example")));
        assert_eq!(
            f.rules,
            vec![Rule {
                pattern: "b.example".into(),
                action: Action::Deny
            }]
        );
        // the refusal right after the answer is not told twice
        let told = f.messages.len();
        assert_eq!(f.check("http://b.example/4", Source::PrimMedia), Verdict::Deny);
        assert_eq!(f.messages.len(), told);
        assert_eq!(f.check("http://b.example/4", Source::PrimMedia), Verdict::Deny);
        assert_eq!(f.messages.len(), told + 1);
        // the URL alone
        f.check("http://c.example/5", Source::Music);
        f.answer("http://c.example/5", true, Remember::Url);
        assert_eq!(f.check("http://c.example/6", Source::Music), Verdict::Ask);
        // a rule outweighs an earlier answer of the session
        f.apply(Edit::Set("a.example".into(), Action::Deny));
        assert_eq!(f.check("http://a.example/1", Source::ParcelMedia), Verdict::Deny);
    }

    #[test]
    fn trusted_media_is_never_asked_about_but_refusals_hold() {
        let mut f = MediaFilter::default();
        // no rule: loads, no question
        assert_eq!(f.check_trusted("http://a.example/1", Source::PrimMedia), Verdict::Allow);
        assert!(f.question().is_none());
        // the list's refusal, for the domain or the exact address
        f.apply(Edit::Set("b.example".into(), Action::Deny));
        f.apply(Edit::Set("http://c.example/x".into(), Action::Deny));
        assert_eq!(f.check_trusted("http://media.b.example/", Source::PrimMedia), Verdict::Deny);
        assert_eq!(f.check_trusted("http://c.example/x", Source::PrimMedia), Verdict::Deny);
        assert_eq!(f.messages.len(), 2, "the refusals are told");
        // a refusal of this session too
        f.check("http://d.example/", Source::PrimMedia);
        f.answer("http://d.example/", false, Remember::Once);
        assert_eq!(f.check_trusted("http://d.example/", Source::PrimMedia), Verdict::Deny);
        // the same site elsewhere is still asked about
        assert_eq!(f.check("http://a.example/1", Source::PrimMedia), Verdict::Ask);
    }

    #[test]
    fn questions_nothing_asks_for_go_away() {
        let mut f = MediaFilter::default();
        f.check("http://a.example/", Source::ParcelMedia);
        f.questions[0].last_seen = Instant::now() - STALE;
        assert!(f.question().is_none());
    }

    #[test]
    fn typed_entries_become_domains_unless_they_have_a_path() {
        assert_eq!(pattern_of(" Example.com ").as_deref(), Some("example.com"));
        assert_eq!(pattern_of("example.com/some/page").as_deref(), Some("example.com"));
        assert_eq!(pattern_of("https://example.com/").as_deref(), Some("example.com"));
        assert_eq!(
            pattern_of("https://example.com/live.mp3").as_deref(),
            Some("https://example.com/live.mp3")
        );
        assert_eq!(pattern_of(""), None);
        let mut f = MediaFilter::default();
        f.apply(Edit::Set("example.com".into(), Action::Allow));
        f.apply(Edit::Set("EXAMPLE.com".into(), Action::Deny));
        assert_eq!(f.rules.len(), 1);
        assert_eq!(f.rules[0].action, Action::Deny);
        f.apply(Edit::Remove("example.com".into()));
        assert!(f.rules.is_empty());
    }

    #[test]
    fn the_list_reads_and_writes_the_legacy_file() {
        let dir = std::env::temp_dir().join(format!("aurora-media-filter-{}", uuid::Uuid::new_v4()));
        let path = dir.join(FILE);
        std::fs::create_dir_all(&dir).expect("dir");
        // as the Legacy Viewer writes it
        std::fs::write(
            &path,
            "<?xml version=\"1.0\" ?>\n<llsd>\n<array>\n<map><key>action</key><string>allow</string><key>domain</key><string>example.com</string></map>\n<map><key>action</key><string>deny</string><key>domain</key><string>http://tracker.example/pixel</string></map>\n<map><key>action</key><string>maybe</string><key>domain</key><string>odd.example</string></map>\n</array>\n</llsd>\n",
        )
        .expect("write");
        let mut f = MediaFilter::load(path.clone());
        assert_eq!(f.rules.len(), 2);
        assert_eq!(f.check("http://www.example.com/", Source::ParcelMedia), Verdict::Allow);
        assert_eq!(f.check("http://tracker.example/pixel", Source::ParcelMedia), Verdict::Deny);
        f.apply(Edit::Set("radio.example".into(), Action::Deny));
        let again = MediaFilter::load(path);
        assert_eq!(again.rules, f.rules);
        let _ = std::fs::remove_dir_all(&dir);
    }
}

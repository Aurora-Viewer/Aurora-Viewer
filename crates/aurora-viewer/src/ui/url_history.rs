// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/llurlhistory.cpp, newview/llurlhistory.h,
//   newview/llfloaterwebcontent.cpp, newview/llstartup.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//   newview/llappviewer.cpp
//     Copyright (C) 2026, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! The addresses visited in the web windows, the list of their address
//! field: LLURLHistory's "browser" collection (indra/newview/
//! llurlhistory.cpp, originally LGPL 2.1), which every LLFloaterWebContent
//! fills (set_current_url) and lists (initializeURLHistory). The last
//! address first, 10 at most (MAX_URL_COUNT), each kept as its scheme, host
//! and path, without the query and the fragment (LLURLHistory::addURL), for
//! the account (`url_history.json` in the account's folder, as
//! `url_history.xml` sits in the Legacy Viewer's per-account folder).
//!
//! Aurora differences: the file is written at each new address, off the
//! frame (`crate::saves`), where the Legacy Viewer writes it when the viewer
//! closes (LLAppViewer::cleanup); only web pages (http and https with a
//! host) are kept, never `about:blank` or a local `file:` page; a user name
//! or password written in an address (`https://user:pass@host`) is never
//! kept, LLURI::authority keeps it.

use std::path::PathBuf;

pub const FILE: &str = "url_history.json";

/// MAX_URL_COUNT of llurlhistory.cpp.
pub const MAX: usize = 10;

/// LLURLHistory::addURL's simplified address (`scheme://authority` and
/// the path), for a web page; None for anything else.
pub fn simplified(url: &str) -> Option<String> {
    let url = super::web_browser::external_address(url)?;
    let (scheme, rest) = url.split_once("://")?;
    let end = rest.find(['/', '\\', '?', '#']).unwrap_or(rest.len());
    let (authority, after) = rest.split_at(end);
    let host = authority.rsplit('@').next().unwrap_or(authority);
    let path_end = after.find(['?', '#']).unwrap_or(after.len());
    Some(format!("{}://{host}{}", scheme.to_ascii_lowercase(), &after[..path_end]))
}

/// The account's visited addresses, newest first.
#[derive(Default)]
pub struct UrlHistory {
    list: Vec<String>,
    /// The account's file; None in the demo and before a login, where the
    /// list stays in memory.
    path: Option<PathBuf>,
}

impl UrlHistory {
    /// The account's list, read at login (LLStartUp: LLURLHistory::loadFile
    /// once the account's folder is known). A missing or unreadable file is
    /// an empty list.
    pub fn load(path: PathBuf) -> UrlHistory {
        crate::saves::wait_for(&path, crate::saves::BEFORE_READ);
        let list = match std::fs::read(&path) {
            Ok(bytes) => parsed(&bytes).unwrap_or_else(|e| {
                log::warn!("cannot read the visited addresses: {e}");
                Vec::new()
            }),
            Err(e) => {
                if e.kind() != std::io::ErrorKind::NotFound {
                    log::warn!("cannot read the visited addresses: {e}");
                }
                Vec::new()
            }
        };
        UrlHistory { list, path: Some(path) }
    }

    /// `AURORA_DEMO_URL_HISTORY`: the addresses of `text` (separated by `|`),
    /// the first newest, for the run.
    pub fn demo(text: &str) -> UrlHistory {
        let mut history = UrlHistory::default();
        for url in text.split('|').rev() {
            remember(&mut history.list, url);
        }
        history
    }

    /// The addresses, newest first.
    pub fn entries(&self) -> &[String] {
        &self.list
    }

    /// A page was shown (set_current_url: removeURL then addURL): it comes
    /// first, and the file is written when the list changed.
    pub fn visit(&mut self, url: &str) {
        if !remember(&mut self.list, url) {
            return;
        }
        let Some(path) = self.path.clone() else { return };
        let bytes = match serde_json::to_vec(&self.list) {
            Ok(bytes) => bytes,
            Err(e) => {
                log::warn!("cannot save the visited addresses: {e}");
                return;
            }
        };
        let file = path.clone();
        crate::saves::replace(path, move || {
            let written = file
                .parent()
                .map_or(Ok(()), std::fs::create_dir_all)
                .and_then(|_| crate::atomic_file::write(&file, &bytes));
            if let Err(e) = written {
                log::warn!("cannot save the visited addresses: {e}");
            }
        });
    }
}

/// `url` first in `list`, once, the list kept to [`MAX`]; whether the list
/// changed.
fn remember(list: &mut Vec<String>, url: &str) -> bool {
    let Some(url) = simplified(url) else { return false };
    if list.first() == Some(&url) {
        return false;
    }
    list.retain(|known| *known != url);
    list.insert(0, url);
    list.truncate(MAX);
    true
}

/// A saved list, kept to what the field may show: a file edited by hand
/// never reaches the menu as it is.
fn parsed(bytes: &[u8]) -> Result<Vec<String>, serde_json::Error> {
    let saved: Vec<String> = serde_json::from_slice(bytes)?;
    let mut list = Vec::new();
    for url in saved.iter().rev() {
        remember(&mut list, url);
    }
    Ok(list)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_address_is_kept_without_its_query_like_the_legacy_history() {
        assert_eq!(
            simplified("https://marketplace.secondlife.com/products/search?search[keywords]=hair#top").as_deref(),
            Some("https://marketplace.secondlife.com/products/search")
        );
        assert_eq!(simplified("HTTPS://Example.org").as_deref(), Some("https://Example.org"));
        assert_eq!(
            simplified("http://example.org:8080/a/b").as_deref(),
            Some("http://example.org:8080/a/b")
        );
        assert_eq!(
            simplified("https://user:secret@example.org/x").as_deref(),
            Some("https://example.org/x")
        );
        for not_web in ["about:blank", "file:///C:/page.html", "javascript:alert(1)", "https://", ""] {
            assert_eq!(simplified(not_web), None, "{not_web:?}");
        }
    }

    #[test]
    fn the_last_address_comes_first_once_and_ten_are_kept() {
        let mut history = UrlHistory::default();
        history.visit("https://example.org/a");
        history.visit("https://example.org/b?x=1");
        history.visit("https://example.org/a?y=2");
        assert_eq!(history.entries(), ["https://example.org/a", "https://example.org/b"]);
        for n in 0..12 {
            history.visit(&format!("https://example.org/{n}"));
        }
        assert_eq!(history.entries().len(), MAX);
        assert_eq!(history.entries()[0], "https://example.org/11");
        history.visit("about:blank");
        assert_eq!(history.entries()[0], "https://example.org/11");
    }

    #[test]
    fn the_list_comes_back_for_the_same_account() {
        let root = std::env::temp_dir().join(format!("aurora-url-history-{}", uuid::Uuid::new_v4()));
        let path = root.join("account").join(FILE);
        assert!(UrlHistory::load(path.clone()).entries().is_empty());
        let mut history = UrlHistory::load(path.clone());
        history.visit("https://example.org/one");
        history.visit("https://example.org/two");
        assert!(crate::saves::wait_for(&path, std::time::Duration::from_secs(10)));
        assert_eq!(
            UrlHistory::load(path.clone()).entries(),
            ["https://example.org/two", "https://example.org/one"]
        );
        // a file edited by hand keeps only web pages, once each
        std::fs::write(&path, br#"["https://a.example/x?q=1","javascript:alert(1)","https://a.example/x"]"#).unwrap();
        assert_eq!(UrlHistory::load(path.clone()).entries(), ["https://a.example/x"]);
        std::fs::write(&path, b"not a list").unwrap();
        assert!(UrlHistory::load(path).entries().is_empty());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn the_demo_list_keeps_its_order() {
        let history = UrlHistory::demo("https://a.example/1|https://b.example/2");
        assert_eq!(history.entries(), ["https://a.example/1", "https://b.example/2"]);
    }
}

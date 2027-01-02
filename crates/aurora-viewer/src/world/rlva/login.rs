// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/llstartup.cpp, newview/llstartup.h
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//   newview/rlvcommon.cpp
//     Copyright (c) 2009-2020, Kitty Barnett
//     originally LGPL 2.1
//   newview/rlvcommon.h
//     Copyright (c) 2009-2020, Kitty Barnett
//     originally LGPL 2.1
//   newview/rlvhandler.cpp
//     Copyright (c) 2009-2018, Kitty Barnett
//     originally LGPL 2.1
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! RlvSettings::updateLoginLastLocation and LLStartUp's start SLURL override
//! (rlvcommon.cpp, rlvcommon.h, llstartup.cpp, LGPL 2.1). Only next-login
//! flags persist, keyed by avatar UUID and by a one-way hash of the grid and
//! login name, so an account whose UUID was never saved (Remember username
//! off) is still found. Ordered, coalesced writes run off the frame thread.
//! Only a running RLVa changes them, as in Firestorm, where RlvHandler alone
//! calls updateLoginLastLocation: they are kept, unread, while it does not
//! run. As in Firestorm (RLVaLoginLastLocation, default true), an account
//! with no stored flag logs in at the last location. Session restrictions
//! are never serialized.
use crossbeam_channel::{Receiver, Sender, TrySendError};
use std::{collections::BTreeMap, path::PathBuf, thread::JoinHandle};
use uuid::Uuid;

type Flags = BTreeMap<String, bool>;

/// Lowercase only the URL scheme and host. Path and query case stay as typed
/// so custom-grid login URLs that differ only there remain distinct keys.
/// Trailing slashes on a non-empty path are kept: the login client keys
/// accounts by the stored URI string, so `/cgi-bin/login.cgi` and
/// `/cgi-bin/login.cgi/` must not collapse. An empty path is written as `/`
/// so `https://host` and `https://host/` share one key, and so do a query or
/// fragment with and without that slash (`https://host?mode=Grid` and
/// `https://host/?mode=Grid`). Bare non-URL grid labels are left trimmed only
/// (no forced lowercasing of the whole string).
fn normalize_grid_uri(grid: &str) -> String {
    let grid = grid.trim();
    let Some(scheme_end) = grid.find("://") else {
        return grid.to_owned();
    };
    let scheme = &grid[..scheme_end];
    let rest = &grid[scheme_end + 3..];
    let auth_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let authority = &rest[..auth_end];
    let after = &rest[auth_end..];
    let (userinfo, hostport) = match authority.rsplit_once('@') {
        Some((user, hostport)) => (Some(user), hostport),
        None => (None, authority),
    };
    // Host is case-insensitive per URL rules; keep a port's digits as written.
    let hostport = if hostport.starts_with('[') {
        hostport.to_lowercase()
    } else if let Some((host, port)) = hostport.rsplit_once(':') {
        format!("{}:{port}", host.to_lowercase())
    } else {
        hostport.to_lowercase()
    };
    let mut out = String::with_capacity(grid.len() + 1);
    out.push_str(&scheme.to_lowercase());
    out.push_str("://");
    if let Some(user) = userinfo {
        out.push_str(user);
        out.push('@');
    }
    out.push_str(&hostport);
    // Empty remainder, or a query/fragment with no path, needs the root slash
    // so `https://host?x` and `https://host/?x` (and `#frag` / `/#frag`) match.
    if after.is_empty() || after.starts_with('?') || after.starts_with('#') {
        out.push('/');
    }
    out.push_str(after);
    out
}

/// One account on one grid, as a one-way digest: no login name is written
/// to disk. Case, spaces, `first.last` and a bare name (last name Resident)
/// all give the same key.
fn account_key(grid: &str, login: &str) -> String {
    use sha2::{Digest, Sha256};
    let words: Vec<String> = login.replace('.', " ").split_whitespace().map(str::to_lowercase).collect();
    let name = match words.as_slice() {
        [] => String::new(),
        [first] => format!("{first} resident"),
        [first, last, ..] => format!("{first} {last}"),
    };
    let grid = normalize_grid_uri(grid);
    let mut hash = Sha256::new();
    hash.update(grid.as_bytes());
    hash.update([0]);
    hash.update(name.as_bytes());
    let digest = hash.finalize();
    let mut key = String::from("acct:");
    for byte in digest {
        key.push_str(&format!("{byte:02x}"));
    }
    key
}

struct Writer {
    sender: Option<Sender<Flags>>,
    discard: Receiver<Flags>,
    worker: Option<JoinHandle<()>>,
}

impl Writer {
    fn start(path: PathBuf) -> Option<Self> {
        let (sender, writes) = crossbeam_channel::bounded::<Flags>(1);
        let discard = writes.clone();
        let worker = std::thread::Builder::new().name("aurora-rlva-login".into()).spawn(move || {
            // a refused write is tried again, and once more when the
            // writer goes (save_retry)
            crate::save_retry::write_latest("RLVa next-login state", &writes, |flags| {
                if let Some(parent) = path.parent() {
                    std::fs::create_dir_all(parent)?;
                }
                let bytes = serde_json::to_vec(flags).map_err(std::io::Error::other)?;
                crate::atomic_file::write(&path, &bytes)
            });
        });
        match worker {
            Ok(worker) => Some(Self {
                sender: Some(sender),
                discard,
                worker: Some(worker),
            }),
            Err(error) => {
                log::warn!("Cannot start RLVa next-login storage: {error}");
                None
            }
        }
    }

    fn save(&self, mut flags: Flags) {
        let Some(sender) = &self.sender else {
            return;
        };
        loop {
            match sender.try_send(flags) {
                Ok(()) | Err(TrySendError::Disconnected(_)) => return,
                Err(TrySendError::Full(latest)) => {
                    flags = latest;
                    let _ = self.discard.try_recv();
                }
            }
        }
    }
}

impl Drop for Writer {
    fn drop(&mut self) {
        self.sender.take();
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

#[derive(Default)]
pub struct State {
    flags: Flags,
    /// The account of the login in progress, and the avatar it arrived as.
    session: Option<String>,
    session_agent: Option<Uuid>,
    path: Option<PathBuf>,
    writer: Option<Writer>,
}

impl State {
    /// Read once before the first frame, alongside ordinary settings. The
    /// file holds hashed account keys as well as UUID/boolean entries; no
    /// account names or credentials.
    pub fn load(path: PathBuf) -> Self {
        let flags = match std::fs::read(&path) {
            Ok(bytes) => {
                crate::disk_io::read(crate::disk_io::Origin::Other, bytes.len());
                if bytes.len() <= 1024 * 1024 {
                    serde_json::from_slice(&bytes).unwrap_or_default()
                } else {
                    Flags::new()
                }
            }
            Err(_) => Flags::new(),
        };
        Self {
            flags,
            session: None,
            session_agent: None,
            path: Some(path),
            writer: None,
        }
    }

    /// A login starts for this account: later `update` calls store under it.
    /// Called before the login request, so logout never leaves the previous
    /// account's key in place for the next one.
    pub fn begin_session(&mut self, grid: &str, login: &str) {
        self.session = Some(account_key(grid, login));
        self.session_agent = None;
    }

    /// Whether this login must use the last location, as Firestorm's
    /// `LLStartUp::idle_startup` (llstartup.cpp) does with
    /// `RlvSettings::getLoginLastLocation` (rlvcommon.h): the flag defaults to
    /// true (`RLVaLoginLastLocation`, `settings_per_account.xml`), so an
    /// account with no stored flag logs in at the last location, and a stored
    /// false keeps the chosen start. A remembered avatar UUID is read first;
    /// with none known, or none stored, the grid and login name key is used.
    /// `update` stores the flag only after the avatar has arrived with RLVa
    /// running, true when `@tploc` is set or the avatar sits under `@unsit`
    /// (`RlvSettings::updateLoginLastLocation`).
    pub fn requires_last(&self, enabled: bool, agent: Option<Uuid>, grid: &str, login: &str) -> bool {
        if !enabled {
            return false;
        }
        agent
            .and_then(|agent| self.flags.get(&agent.to_string()))
            .or_else(|| self.flags.get(&account_key(grid, login)))
            .copied()
            .unwrap_or(true)
    }

    /// Called every frame, on the login screen too, where RLVa does not run
    /// before the first login (`switch.rs`): without a running RLVa and an
    /// agent arrived in the world, nothing changes. The flag goes under the
    /// avatar UUID and under the session's account key; an avatar other than
    /// the first one of the session only gets its UUID.
    pub fn update(&mut self, running: bool, agent: Uuid, ready: bool, locked: bool) {
        if !running || !ready || agent.is_nil() {
            return;
        }
        let account = match self.session_agent {
            None => {
                self.session_agent = Some(agent);
                self.session.clone()
            }
            Some(first) if first == agent => self.session.clone(),
            Some(_) => None,
        };
        let mut changed = self.flags.insert(agent.to_string(), locked) != Some(locked);
        if let Some(account) = account {
            changed |= self.flags.insert(account, locked) != Some(locked);
        }
        if !changed {
            return;
        }
        if self.writer.is_none()
            && let Some(path) = &self.path
        {
            self.writer = Writer::start(path.clone());
        }
        if let Some(writer) = &self.writer {
            writer.save(self.flags.clone());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const GRID: &str = "https://login.example.org/cgi-bin/login.cgi";

    fn last(state: &State, agent: Option<Uuid>, login: &str) -> bool {
        state.requires_last(true, agent, GRID, login)
    }

    #[test]
    fn a_missing_flag_means_last_location_as_in_firestorm() {
        let state = State::default();
        assert!(last(&state, None, "ada.lovelace"));
        assert!(last(&state, Some(Uuid::from_u128(1)), "ada.lovelace"));
        assert!(!state.requires_last(false, None, GRID, "ada.lovelace"));
    }

    #[test]
    fn a_flag_under_grid_and_login_name_is_found_without_a_uuid() {
        let a = Uuid::from_u128(1);
        let mut state = State::default();
        state.begin_session(GRID, "Ada Lovelace");
        state.update(true, a, true, false);
        assert!(!last(&state, None, "ada.lovelace"), "unlocked logout lets the chosen start hold");
        state.update(true, a, true, true);
        assert!(last(&state, None, "ada.lovelace"));
        state.update(true, a, true, false);
        assert!(!last(&state, None, "ada.lovelace"));
        state.update(true, a, false, true);
        assert!(!last(&state, None, "ada.lovelace"), "incomplete crossings cannot change it");
    }

    #[test]
    fn name_case_spaces_dots_and_bare_names_are_one_account() {
        let mut state = State::default();
        state.begin_session(GRID, "  Ada.Lovelace ");
        state.update(true, Uuid::from_u128(1), true, false);
        for name in ["ada lovelace", "ADA LOVELACE", "ada.lovelace", "Ada  Lovelace"] {
            assert!(!last(&state, None, name), "{name}");
        }
        let mut bare = State::default();
        bare.begin_session(GRID, "Zed");
        bare.update(true, Uuid::from_u128(2), true, false);
        for name in ["zed", "Zed Resident", "zed.resident", "ZED.RESIDENT"] {
            assert!(!last(&bare, None, name), "{name}");
        }
        assert!(last(&bare, None, "zed.other"));
    }

    #[test]
    fn a_stored_lock_still_forces_the_last_location() {
        let mut state = State::default();
        state.begin_session(GRID, "ada.lovelace");
        state.update(true, Uuid::from_u128(1), true, true);
        assert!(last(&state, None, "Ada Lovelace"));
        assert!(last(&state, Some(Uuid::from_u128(1)), "other.name"));
    }

    #[test]
    fn another_account_or_grid_is_not_affected() {
        let mut state = State::default();
        state.begin_session(GRID, "ada.lovelace");
        state.update(true, Uuid::from_u128(1), true, false);
        assert!(!last(&state, None, "ada.lovelace"));
        assert!(last(&state, None, "grace.hopper"), "another account keeps Firestorm's default");
        assert!(state.requires_last(true, None, "https://login.other.org/cgi-bin/login.cgi", "ada.lovelace"));
        // scheme and host are case-insensitive; path case and a non-root trailing
        // slash stay distinct (see grid_uri_key_preserves_path_identity).
        assert!(!state.requires_last(true, None, "HTTPS://LOGIN.EXAMPLE.ORG/cgi-bin/login.cgi", "ada.lovelace"));
        assert!(state.requires_last(true, None, "HTTPS://LOGIN.EXAMPLE.ORG/cgi-bin/login.cgi/", "ada.lovelace"));
    }

    #[test]
    fn grid_uri_key_preserves_path_identity() {
        let login = "ada.lovelace";
        let base = account_key("https://Login.Example.ORG/cgi-bin/login.cgi", login);
        assert_eq!(
            base,
            account_key("HTTPS://login.example.org/cgi-bin/login.cgi", login),
            "scheme and host case must not change the key"
        );
        assert_ne!(
            base,
            account_key("https://login.example.org/CGI-BIN/Login.cgi", login),
            "path case differences must stay distinct"
        );
        assert_ne!(
            base,
            account_key("https://login.example.org/cgi-bin/login.cgi/", login),
            "a trailing slash on a non-root path must stay distinct"
        );
        assert_eq!(
            account_key("https://Login.Example.ORG/", login),
            account_key("HTTPS://login.example.org/", login),
            "root path still matches across scheme and host case"
        );
        assert_eq!(
            account_key("https://login.example.org", login),
            account_key("https://login.example.org/", login),
            "an empty URL path and a root slash must share one key"
        );
    }

    #[test]
    fn grid_uri_key_treats_query_and_fragment_without_a_slash_as_root() {
        let login = "ada.lovelace";
        assert_eq!(
            account_key("https://login.example.org?mode=Grid", login),
            account_key("https://login.example.org/?mode=Grid", login),
            "a query with no path must share the root-slash key"
        );
        assert_eq!(
            account_key("https://login.example.org#frag", login),
            account_key("https://login.example.org/#frag", login),
            "a fragment with no path must share the root-slash key"
        );
        assert_eq!(
            normalize_grid_uri("https://login.example.org?mode=Grid"),
            "https://login.example.org/?mode=Grid"
        );
        assert_eq!(
            normalize_grid_uri("https://login.example.org#frag"),
            "https://login.example.org/#frag"
        );
        assert_eq!(
            normalize_grid_uri("https://login.example.org/?mode=Grid"),
            "https://login.example.org/?mode=Grid"
        );
        assert_ne!(
            account_key("https://login.example.org/cgi-bin/login.cgi?mode=Grid", login),
            account_key("https://login.example.org/?mode=Grid", login),
            "a non-root path with a query must stay distinct from the root"
        );
    }

    #[test]
    fn a_remembered_avatar_reads_its_uuid_flag_first() {
        let a = Uuid::from_u128(1);
        let mut state = State::default();
        state.begin_session(GRID, "ada.lovelace");
        state.update(true, a, true, true);
        // the account key says locked, the avatar's own flag says free
        state.flags.insert(a.to_string(), false);
        assert!(!last(&state, Some(a), "ada.lovelace"));
        assert!(last(&state, None, "ada.lovelace"));
        // an unknown avatar falls back to the account key
        assert!(last(&state, Some(Uuid::from_u128(9)), "ada.lovelace"));
    }

    #[test]
    fn logout_never_writes_the_previous_avatar_under_the_next_account() {
        let a = Uuid::from_u128(1);
        let b = Uuid::from_u128(2);
        let mut state = State::default();
        state.begin_session(GRID, "ada.lovelace");
        state.update(true, a, true, true);
        state.begin_session(GRID, "grace.hopper");
        // the old avatar's frames before the new one arrives
        state.update(true, Uuid::nil(), true, true);
        state.update(true, b, true, false);
        assert!(!last(&state, None, "grace.hopper"));
        assert!(last(&state, None, "ada.lovelace"));
        // a second avatar in the same session only gets its UUID
        state.update(true, a, true, true);
        assert!(!last(&state, None, "grace.hopper"));
    }

    /// The viewer's start: the login screen's frames run before RLVa does,
    /// and must leave what the last session stored.
    #[test]
    fn login_screen_frames_and_rlva_off_starts_neither_read_nor_write_the_flag() {
        use crate::world::rlva::switch::Switch;
        let free = Uuid::from_u128(1);
        let locked = Uuid::from_u128(2);
        let mut state = State::default();
        state.begin_session(GRID, "free.one");
        state.update(true, free, true, false);
        state.begin_session(GRID, "locked.one");
        state.update(true, locked, true, true);
        let before = state.flags.clone();

        let mut switch = Switch::new(true);
        switch.follow(true, true);
        state.begin_session(GRID, "free.one");
        state.update(switch.running(), Uuid::nil(), false, false);
        switch.login_starts(true);
        assert!(!state.requires_last(switch.running(), Some(free), GRID, "free.one"));
        assert!(state.requires_last(switch.running(), None, GRID, "locked.one"));

        let off = Switch::new(false);
        state.begin_session(GRID, "locked.one");
        state.update(off.running(), locked, true, false);
        assert!(!state.requires_last(off.running(), None, GRID, "locked.one"), "not read");
        assert_eq!(state.flags, before, "not written");
        assert!(state.requires_last(true, None, GRID, "locked.one"));
    }

    #[test]
    fn rlva_login_state_coalesces_writes_flushes_the_latest_and_stores_no_login_name() {
        let directory = std::env::temp_dir().join(format!("aurora-rlva-login-{}", Uuid::new_v4()));
        let path = directory.join("login.json");
        let a = Uuid::from_u128(1);
        {
            let mut state = State::load(path.clone());
            state.begin_session(GRID, "Ada.Lovelace");
            for locked in [true, false, true, false, true] {
                state.update(true, a, true, locked);
            }
        }
        let text = std::fs::read_to_string(&path).unwrap();
        for plain in ["Ada", "lovelace", "Lovelace", "example.org"] {
            assert!(!text.contains(plain), "{plain} must not be on disk: {text}");
        }
        {
            let mut restored = State::load(path.clone());
            assert!(last(&restored, None, "ada lovelace"));
            assert_eq!(restored.flags.len(), 2);
            restored.begin_session(GRID, "ada.lovelace");
            restored.update(true, a, true, false);
            restored.update(false, Uuid::nil(), false, false);
        }
        let restored = State::load(path.clone());
        assert!(!last(&restored, None, "ada lovelace"), "shutdown flushes the latest snapshot");
        assert!(!last(&restored, Some(a), "x"));
        drop(restored);
        std::fs::remove_file(&path).unwrap();
        std::fs::remove_dir(&directory).unwrap();
    }
}

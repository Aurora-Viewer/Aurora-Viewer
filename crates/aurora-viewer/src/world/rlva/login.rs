// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/llstartup.cpp, newview/llstartup.h
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//   newview/rlvactions.cpp, newview/rlvcommon.cpp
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
//! (rlvcommon.cpp, llstartup.cpp, LGPL 2.1). Only avatar UUIDs and next-login
//! flags persist. Ordered, coalesced writes run off the frame thread. Only a
//! running RLVa changes them, as in Firestorm, where RlvHandler alone calls
//! updateLoginLastLocation: they are kept, unread, while it does not run.
//! Session restrictions are never serialized.
use crossbeam_channel::{Receiver, Sender, TrySendError};
use std::{collections::BTreeMap, path::PathBuf, thread::JoinHandle};
use uuid::Uuid;

type Flags = BTreeMap<Uuid, bool>;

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

/// The account a login is for, before its avatar UUID is known. Firestorm
/// keeps this flag in the per-account settings, in a folder named after the
/// login name and the grid (`setLindenUserDir` in LLStartUp, before the
/// forced last location is read), so a name not remembered on the login
/// screen still finds it.
/// Aurora only knows the UUID of a remembered name: a name that is not
/// remembered is stored as a one-way hash of the grid and the name, in the
/// same UUID-keyed file, so the file still holds no account names. The name
/// is read the way the login sends it (`split_username`): "name",
/// "Name Resident" and "name.resident" are one account, as Firestorm's
/// canonical `first_last` user id is.
pub fn account_key(login_uri: &str, username: &str) -> Uuid {
    use sha2::{Digest, Sha256};
    let (first, last) = aurora_net::login::split_username(username);
    let mut hash = Sha256::new();
    hash.update(b"aurora-rlva-login\0");
    hash.update(login_uri.trim().as_bytes());
    hash.update(b"\0");
    hash.update(format!("{first} {last}").to_lowercase().as_bytes());
    let digest = hash.finalize();
    let mut bytes = [0u8; 16];
    bytes.copy_from_slice(&digest[..16]);
    uuid::Builder::from_custom_bytes(bytes).into_uuid()
}

/// RlvSettings::updateLoginLastLocation's value: `@tploc`, or a sitting
/// avatar that `@unsit` keeps from standing (!RlvActions::canStand).
pub fn locked(tploc: bool, sitting: bool, unsit: bool) -> bool {
    tploc || (sitting && unsit)
}

#[derive(Default)]
pub struct State {
    flags: Flags,
    path: Option<PathBuf>,
    writer: Option<Writer>,
    /// `account_key` of the latest login, written beside the avatar's UUID.
    account: Option<Uuid>,
}

impl State {
    /// Read once before the first frame, alongside ordinary settings. Only
    /// a small UUID/boolean catalogue is read; no account names or credentials.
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
            path: Some(path),
            writer: None,
            account: None,
        }
    }

    /// A login starts for this account (`account_key`): its flag is read
    /// when the avatar's UUID is not known, and written with it in world.
    pub fn login_as(&mut self, account: Uuid) {
        self.account = Some(account);
    }

    pub fn requires_last(&self, enabled: bool, agent: Option<Uuid>) -> bool {
        enabled
            && agent
                .and_then(|agent| self.flags.get(&agent))
                .or_else(|| self.account.and_then(|account| self.flags.get(&account)))
                .copied()
                .unwrap_or(true)
    }

    /// Called every frame, on the login screen too, where RLVa does not run
    /// before the first login (`switch.rs`): without a running RLVa and an
    /// agent arrived in the world, nothing changes. Clearing the flags there
    /// forced every first login to the last location.
    pub fn update(&mut self, running: bool, agent: Uuid, ready: bool, locked: bool) {
        if !running || !ready || agent.is_nil() {
            return;
        }
        let mut changed = self.flags.insert(agent, locked) != Some(locked);
        if let Some(account) = self.account {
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
    #[test]
    fn rlva_next_login_policy_keeps_native_initial_last_location_and_account_isolation() {
        let a = Uuid::from_u128(1);
        let b = Uuid::from_u128(2);
        let mut state = State::default();
        assert!(!state.requires_last(false, None));
        assert!(state.requires_last(true, None), "the native per-account flag defaults to true");
        assert!(state.requires_last(true, Some(a)));
        state.update(true, a, true, false);
        assert!(!state.requires_last(true, Some(a)));
        assert!(state.requires_last(true, Some(b)));
        state.update(true, a, true, true);
        assert!(state.requires_last(true, Some(a)));
        state.update(true, a, false, false);
        assert!(state.requires_last(true, Some(a)), "incomplete crossings cannot clear a lock");
        assert!(!state.requires_last(false, Some(a)));
    }

    /// The viewer's start: the login screen's frames run before RLVa does,
    /// and must leave what the last session stored.
    #[test]
    fn the_login_screen_keeps_the_stored_flags_until_rlva_runs() {
        use crate::world::rlva::switch::Switch;
        let free = Uuid::from_u128(1);
        let locked = Uuid::from_u128(2);
        let mut state = State::default();
        state.update(true, free, true, false);
        state.update(true, locked, true, true);

        let mut switch = Switch::new(true);
        switch.follow(true, true);
        state.update(switch.running(), Uuid::nil(), false, false);
        switch.login_starts(true);
        assert!(
            !state.requires_last(switch.running(), Some(free)),
            "the chosen start location holds"
        );
        assert!(state.requires_last(switch.running(), Some(locked)));

        // a session without RLVa neither reads nor changes them
        let off = Switch::new(false);
        state.update(off.running(), locked, true, false);
        assert!(!state.requires_last(off.running(), Some(locked)));
        assert!(state.requires_last(true, Some(locked)));
        assert!(!state.requires_last(true, Some(free)));
    }

    /// A name not remembered on the login screen: the avatar's UUID is not
    /// known when the start location is chosen, so the account's hashed
    /// name finds what the last session stored (#5469).
    #[test]
    fn a_name_not_remembered_keeps_its_flag_by_account() {
        let directory = std::env::temp_dir().join(format!("aurora-rlva-login-{}", Uuid::new_v4()));
        let path = directory.join("login.json");
        let uri = "https://login.agni.lindenlab.com/cgi-bin/login.cgi";
        let agent = Uuid::from_u128(7);
        {
            let mut state = State::load(path.clone());
            state.login_as(account_key(uri, "Some Resident"));
            assert!(state.requires_last(true, None), "an account never seen starts at the last location");
            state.update(true, agent, true, false);
        }
        let stored = std::fs::read_to_string(&path).unwrap().to_lowercase();
        assert!(!stored.contains("resident"), "no name is stored: {stored}");
        let mut state = State::load(path.clone());
        for typed in [" some resident ", "some", "Some", "some.resident", "SOME RESIDENT"] {
            state.login_as(account_key(uri, typed));
            assert!(!state.requires_last(true, None), "the chosen start location holds for {typed:?}");
        }
        assert!(!state.requires_last(true, Some(agent)));
        state.login_as(account_key(uri, "Other Resident"));
        assert!(state.requires_last(true, None), "accounts stay apart");
        state.login_as(account_key("https://other.grid/login", "Some Resident"));
        assert!(state.requires_last(true, None), "grids stay apart");

        // the login screen's frames (RLVa not running, no avatar yet) and a
        // start with RLVa off neither change nor read the account's flag
        state.login_as(account_key(uri, "Some Resident"));
        state.update(false, Uuid::nil(), false, false);
        state.update(false, agent, true, true);
        assert!(!state.requires_last(true, None));
        assert!(!state.requires_last(false, None));

        // a lock held at logout reaches the account's name too
        state.update(true, agent, true, true);
        assert!(state.requires_last(true, None));
        drop(state);
        std::fs::remove_file(&path).unwrap();
        std::fs::remove_dir(&directory).unwrap();
    }

    #[test]
    fn tploc_or_a_locked_sitting_forces_the_next_login_to_the_last_location() {
        assert!(!locked(false, false, false));
        assert!(locked(true, false, false), "@tploc");
        assert!(!locked(false, false, true), "@unsit while standing");
        assert!(!locked(false, true, false), "sitting without @unsit");
        assert!(locked(false, true, true), "sitting under @unsit");
    }

    /// A remembered account reads its avatar's flag first, as before: a
    /// file written by an older build has only that one.
    #[test]
    fn a_remembered_account_reads_its_avatar_flag_first() {
        let uri = "https://login.agni.lindenlab.com/cgi-bin/login.cgi";
        let agent = Uuid::from_u128(9);
        let mut state = State::default();
        state.update(true, agent, true, false);
        state.login_as(account_key(uri, "Some Resident"));
        assert!(!state.requires_last(true, Some(agent)), "an older build's file still holds");
        assert!(state.requires_last(true, None), "its name was never stored");
        state.flags.insert(account_key(uri, "Some Resident"), true);
        assert!(!state.requires_last(true, Some(agent)), "the avatar's flag wins");
        assert_ne!(account_key(uri, "Some Resident"), Uuid::nil());
    }

    #[test]
    fn rlva_login_state_coalesces_writes_and_flushes_the_latest_without_frame_thread_io() {
        let directory = std::env::temp_dir().join(format!("aurora-rlva-login-{}", Uuid::new_v4()));
        let path = directory.join("login.json");
        let a = Uuid::from_u128(1);
        {
            let mut state = State::load(path.clone());
            for locked in [true, false, true, false, true] {
                state.update(true, a, true, locked);
            }
        }
        {
            let mut restored = State::load(path.clone());
            assert!(restored.requires_last(true, Some(a)));
            assert_eq!(restored.flags.len(), 1);
            restored.update(true, a, true, false);
            restored.update(false, Uuid::nil(), false, false);
        }
        let restored = State::load(path.clone());
        assert!(!restored.requires_last(true, Some(a)), "shutdown flushes the latest snapshot");
        drop(restored);
        std::fs::remove_file(&path).unwrap();
        std::fs::remove_dir(&directory).unwrap();
    }
}

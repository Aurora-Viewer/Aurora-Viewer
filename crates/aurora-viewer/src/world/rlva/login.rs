// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/llstartup.cpp, newview/llstartup.h
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//   newview/rlvcommon.cpp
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
//! Only a stored true forces the last location. Firestorm's
//! RLVaLoginLastLocation defaults to true, and 0.9.14 emptied this catalogue
//! on the login screen, so that default replaced Home, a favourite and a
//! region whenever RLVa was enabled. Session restrictions are never
//! serialized.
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

#[derive(Default)]
pub struct State {
    flags: Flags,
    path: Option<PathBuf>,
    writer: Option<Writer>,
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
        }
    }

    /// Whether this login must use the last location. RLVa being enabled is
    /// not enough: the account needs a flag stored `true`.
    ///
    /// Firestorm's `RLVaLoginLastLocation` defaults to true
    /// (`settings_per_account.xml`; `RlvSettings::getLoginLastLocation` in
    /// rlvcommon.h), and `LLStartUp::idle_startup` (llstartup.cpp) then
    /// forces `SIM_LOCATION_LAST`. Aurora leaves the chosen start until a
    /// session stores a lock: 0.9.14 cleared this catalogue on the login
    /// screen, so Firestorm's default sent Home, a favourite and a region to
    /// the last location with no `@tploc` and no sit under `@unsit` (#5469).
    /// `update` stores true only after the avatar
    /// has arrived with RLVa running and `@tploc` set, or while sitting under
    /// `@unsit` (`RlvSettings::updateLoginLastLocation`).
    pub fn requires_last(&self, enabled: bool, agent: Option<Uuid>) -> bool {
        enabled && agent.is_some_and(|agent| self.flags.get(&agent).copied() == Some(true))
    }

    /// Called every frame, on the login screen too, where RLVa does not run
    /// before the first login (`switch.rs`): without a running RLVa and an
    /// agent arrived in the world, nothing changes. Clearing the flags there
    /// forced every first login to the last location.
    pub fn update(&mut self, running: bool, agent: Uuid, ready: bool, locked: bool) {
        if !running || !ready || agent.is_nil() {
            return;
        }
        if self.flags.insert(agent, locked) == Some(locked) {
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
    fn rlva_next_login_forces_last_only_when_a_lock_was_stored() {
        let a = Uuid::from_u128(1);
        let b = Uuid::from_u128(2);
        let mut state = State::default();
        assert!(!state.requires_last(false, None));
        // A missing flag is not a lock. Firestorm's RLVaLoginLastLocation
        // defaults to true, and 0.9.14 had emptied this catalogue, so that
        // default sent Home (and a favourite, and a region) to the last
        // location whenever RLVa was enabled (#5469).
        assert!(
            !state.requires_last(true, None),
            "RLVa enabled, with no account yet, keeps the chosen start location"
        );
        assert!(
            !state.requires_last(true, Some(a)),
            "a missing per-account flag is not a teleport lock"
        );
        state.update(true, a, true, false);
        assert!(!state.requires_last(true, Some(a)));
        assert!(
            !state.requires_last(true, Some(b)),
            "another account with no stored lock keeps its chosen start"
        );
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

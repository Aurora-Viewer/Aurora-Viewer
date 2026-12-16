// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/llpreviewnotecard.cpp, newview/llpreviewnotecard.h
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! The saved interfaces were the notecards of `#Aurora/Aurora Interfaces`
//! until 2026-12-03. The first time an account logs in with the PC's list
//! (`saved::Library`), its notecards are read into it, once: every notecard
//! of the folder that may be read (LLPreviewNotecard::loadAsset,
//! indra/newview/llpreviewnotecard.cpp: the shared COPY-aware rule of the
//! notecard picker) and that holds an interface. Nothing is changed in the
//! inventory, and an interface the list already holds under that name is
//! not added twice (`Library::add`).
//!
//! An interface keeps its notecard's id: the selected interface, the eyes
//! and the shortcuts saved before still name it. One the list already held
//! under another id is given back in `finished`, for those to follow.
//!
//! A notecard that could not be downloaded leaves the account to be read
//! again at its next login; what was added stays, and is not added again.
use super::{library, saved};
use crate::{ui::inventory::context_notecards, world::inventory::Inventory};
use aurora_net::{
    NetCommand,
    inventory::notecard::{MAX_TEXT_BYTES, Notecard},
};
use std::{
    collections::{HashMap, VecDeque},
    time::{Duration, Instant},
};
use uuid::Uuid;

/// How often the folder is looked for while the inventory loads.
const POLL: Duration = Duration::from_millis(250);
/// How long a notecard's download is waited for.
const PATIENCE: Duration = Duration::from_secs(60);

struct Download {
    item: Uuid,
    asset: Uuid,
    name: String,
    since: Instant,
}

#[derive(Default)]
enum Phase {
    /// The folder is not known yet.
    #[default]
    Waiting,
    Reading {
        queue: VecDeque<Uuid>,
        current: Option<Download>,
        /// A download failed: the account is read again at its next login.
        failed: bool,
    },
    /// Nothing more to do in this session.
    Done,
}

#[derive(Default)]
pub(super) struct State {
    phase: Phase,
    polled: Option<Instant>,
    /// The notecards whose interface the list held under another id.
    renamed: HashMap<Uuid, Uuid>,
    finished: Option<HashMap<Uuid, Uuid>>,
}

impl State {
    /// The account's notecards are being read.
    pub fn running(&self) -> bool {
        matches!(self.phase, Phase::Reading { .. })
    }

    /// Once the reading ends: the notecards whose interface is in the list
    /// under another id (most often none).
    pub fn take_finished(&mut self) -> Option<HashMap<Uuid, Uuid>> {
        self.finished.take()
    }

    fn finish(&mut self, library: &mut saved::Library, account: Uuid, complete: bool) {
        if complete {
            library.set_migrated(account);
        }
        self.phase = Phase::Done;
        self.finished = Some(std::mem::take(&mut self.renamed));
    }

    /// One step of the reading, each frame in the world: the download to
    /// ask for, if any.
    pub fn step(&mut self, inv: &mut Inventory, library: &mut saved::Library, account: Uuid) -> Option<NetCommand> {
        if matches!(self.phase, Phase::Done) {
            return None;
        }
        if account.is_nil() || library.migrated(account) {
            self.phase = Phase::Done;
            return None;
        }
        if matches!(self.phase, Phase::Waiting) {
            if self.polled.is_some_and(|at| at.elapsed() < POLL) || inv.root.is_nil() {
                return None;
            }
            self.polled = Some(Instant::now());
            match library::resolve(inv) {
                Ok(library::Path::Loading) => return None,
                // an account that never saved an interface
                Ok(library::Path::Missing { .. }) => {
                    self.finish(library, account, true);
                    return None;
                }
                Ok(library::Path::Ready(folder)) => {
                    let queue: VecDeque<Uuid> = library::notecards(inv, folder).map(|item| item.id).collect();
                    log::info!("saved interfaces: reading {} notecard(s) of {}", queue.len(), library::path());
                    self.phase = Phase::Reading {
                        queue,
                        current: None,
                        failed: false,
                    };
                }
                // the folder cannot be read in this session: tried again at
                // the next login
                Err(_) => {
                    self.finish(library, account, false);
                    return None;
                }
            }
        }
        let Phase::Reading { queue, current, failed } = &mut self.phase else {
            return None;
        };
        if current.as_ref().is_some_and(|download| download.since.elapsed() > PATIENCE) {
            *current = None;
            *failed = true;
        }
        if current.is_some() {
            return None;
        }
        // @viewnote (RLVa) forbids reading notecards: wait, the restriction
        // may be lifted during the session
        if !inv.can_preview(7) {
            return None;
        }
        while let Some(id) = queue.pop_front() {
            // a notecard that may not be copied is not read, as in the
            // notecard picker; one deleted or moved meanwhile is skipped
            let Some(item) = context_notecards::available(inv, id).cloned() else {
                continue;
            };
            *current = Some(Download {
                item: item.id,
                asset: item.asset_id,
                name: item.name.clone(),
                since: Instant::now(),
            });
            return Some(NetCommand::PreviewInventoryItem(item));
        }
        let complete = !*failed;
        self.finish(library, account, complete);
        None
    }

    /// A notecard's download came back. True when it was this reading's.
    pub fn loaded(
        &mut self,
        inv: &Inventory,
        library: &mut saved::Library,
        item: Uuid,
        asset: Uuid,
        result: &Result<Vec<u8>, String>,
    ) -> bool {
        let Phase::Reading { current, failed, .. } = &mut self.phase else {
            return false;
        };
        if !current.as_ref().is_some_and(|download| download.item == item) {
            return false;
        }
        let Some(download) = current.take() else { return false };
        // the rights are checked again when the download returns, as for an
        // import: they may have changed meanwhile
        if !inv.can_preview(7)
            || asset != download.asset
            || !context_notecards::available(inv, item).is_some_and(|item| item.asset_id == download.asset)
        {
            return true;
        }
        let bytes = match result {
            Ok(bytes) => bytes,
            Err(reason) => {
                log::warn!("saved interfaces: the notecard \"{}\" could not be read ({reason})", download.name);
                *failed = true;
                return true;
            }
        };
        let added = if bytes.len() > MAX_TEXT_BYTES + 4096 {
            Err(aurora_i18n::tr!("toolbar-notecard-invalid").to_owned())
        } else {
            Notecard::decode(bytes).and_then(|note| library.add(item, &download.name, &note.text))
        };
        match added {
            Ok(saved::Added::New(id, name)) => {
                log::info!("saved interfaces: \"{name}\" read from its notecard");
                if id != item {
                    self.renamed.insert(item, id);
                }
            }
            Ok(saved::Added::Existing(id)) if id != item => {
                self.renamed.insert(item, id);
            }
            Ok(saved::Added::Existing(_)) => {}
            // another notecard of the folder, not an interface: left alone
            Err(_) => log::info!("saved interfaces: the notecard \"{}\" holds no interface", download.name),
        }
        true
    }
}

//! The per-account record of Advanced Deformation, in the account folder
//! (`advanced_deformation.json`, written atomically): whether it is
//! unlocked and on, the symmetry, the last saved values, and every deformer
//! Aurora made, linking the shape item, the deformer item, its mesh asset,
//! the fingerprint of its overrides and the configuration it came from.
//!
//! The record is local: a viewer may not hide data of its own in items,
//! names or assets (AGENTS.md section 2). When the record has no values for
//! the shape, they come back from the worn deformer's own overrides
//! (`engine::recover`), and only from a deformer this account made: the
//! record is a file anyone can edit, so it is never trusted alone
//! (`Store::verified`), and a PC without the record of the upload recovers
//! nothing.

use super::Values;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use uuid::Uuid;

pub const FILE: &str = "advanced_deformation.json";
/// The record's format; an older one is read, a newer one left alone.
pub const VERSION: u32 = 1;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Deformer {
    pub item: Uuid,
    pub asset: Uuid,
    pub fingerprint: String,
    /// The shape item it was made for (its overrides include that shape).
    pub shape: Uuid,
    pub name: String,
    pub values: Values,
    /// Version of the configuration format that made it.
    pub config_version: u32,
    /// Unix seconds.
    pub created: i64,
    /// L$ paid, as the upload's receipt says.
    #[serde(default)]
    pub cost: i32,
    /// The account that uploaded it. A record without one (an older file)
    /// is never verified: its deformer is not recovered nor taken off.
    #[serde(default)]
    pub uploader: Uuid,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Store {
    pub version: u32,
    /// The unlock dialog was accepted once.
    pub unlocked: bool,
    /// "Don't show this message again" ticked in that dialog: it no longer
    /// comes back when the Advanced tab is chosen.
    pub hide_notice: bool,
    /// The global On / Off.
    pub enabled: bool,
    pub symmetry: bool,
    /// The values of the last save, by shape item.
    pub values: std::collections::BTreeMap<Uuid, Values>,
    pub deformers: Vec<Deformer>,
}

impl Default for Store {
    fn default() -> Self {
        Self {
            version: VERSION,
            unlocked: false,
            hide_notice: false,
            enabled: false,
            symmetry: true,
            values: Default::default(),
            deformers: Vec::new(),
        }
    }
}

impl Store {
    pub fn path(agent: &Uuid) -> PathBuf {
        crate::settings::account_dir(agent).join(FILE)
    }

    /// The record, or a fresh one when missing or unreadable (logged).
    pub fn load(path: &Path) -> Self {
        let Ok(bytes) = std::fs::read(path) else {
            return Self::default();
        };
        match serde_json::from_slice::<Store>(&bytes) {
            Ok(mut store) if store.version <= VERSION => {
                store.version = VERSION;
                for values in store.values.values_mut() {
                    *values = std::mem::take(values).known();
                }
                store
            }
            Ok(store) => {
                log::warn!("advanced deformation: record version {} is newer, ignored", store.version);
                Self::default()
            }
            Err(error) => {
                log::warn!("advanced deformation: unreadable record {}: {error}", path.display());
                Self::default()
            }
        }
    }

    pub fn save(&self, path: &Path) {
        if let Some(parent) = path.parent()
            && let Err(error) = std::fs::create_dir_all(parent)
        {
            log::warn!("advanced deformation: no folder for the record: {error}");
            return;
        }
        match serde_json::to_vec_pretty(self) {
            Ok(bytes) => {
                if let Err(error) = crate::atomic_file::write(path, &bytes) {
                    log::warn!("advanced deformation: record not saved: {error}");
                }
            }
            Err(error) => log::warn!("advanced deformation: record not encoded: {error}"),
        }
    }

    pub fn by_item(&self, item: &Uuid) -> Option<&Deformer> {
        self.deformers.iter().find(|d| d.item == *item)
    }

    /// The deformers with these overrides whose item still exists (`exists`
    /// is asked for a verified item of this account: `Store::verified`).
    pub fn reusable<'a>(&'a self, fingerprint: &'a str, exists: impl Fn(&Uuid) -> bool + 'a) -> Option<&'a Deformer> {
        self.deformers
            .iter()
            .rev()
            .find(|d| d.fingerprint == fingerprint && exists(&d.item))
    }

    /// Whether the record names this item at all. Only for our own
    /// bookkeeping; anything that reads, recovers, wears or takes off a
    /// deformer asks `verified`.
    pub fn is_ours(&self, item: &Uuid) -> bool {
        self.by_item(item).is_some()
    }

    /// Whether `item` is a deformer this account made: the record says this
    /// account uploaded it, and the inventory item itself says this account
    /// created it. The record alone is a local file and proves nothing: a
    /// bought, given or transferred deformer of another creator never
    /// passes, whatever the file says. Anything unknown (no item, a nil
    /// creator or agent, a record without its uploader) fails.
    pub fn verified(&self, item: Option<&aurora_net::inventory::InvItem>, agent: Uuid) -> bool {
        let Some(item) = item else {
            return false;
        };
        if agent.is_nil() || item.creator.is_nil() || item.creator != agent {
            return false;
        }
        self.by_item(&item.id).is_some_and(|d| d.uploader == agent)
    }

    /// Records a deformer `uploader` (this account) just made or found.
    pub fn record(&mut self, mut deformer: Deformer, uploader: Uuid) {
        deformer.uploader = uploader;
        self.deformers.retain(|d| d.item != deformer.item);
        self.deformers.push(deformer);
    }

    /// Records of items that no longer exist in the inventory are dropped.
    pub fn forget_missing(&mut self, exists: impl Fn(&Uuid) -> bool) -> bool {
        let before = self.deformers.len();
        self.deformers.retain(|d| exists(&d.item));
        before != self.deformers.len()
    }
}

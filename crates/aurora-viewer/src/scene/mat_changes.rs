//! Which objects a material change rebuilds.
//!
//! A material arriving (glTF asset, legacy material of a region, or one
//! that will never load) bumps the material generation. The faces built
//! with that material, or with the default while it loaded, must be built
//! again; the other objects using materials did not change. Rebuilding
//! every material user at each new material made bursts of full syncs in a
//! busy place: at KB (2026-10-16), ~135 objects rebuilt per frame for a few
//! seconds every time someone's materials arrived, `sync` at 8 to 10 ms.
//! Each changed material now notes the generation it changed at, and an
//! object is stale only when one of its own materials changed after it was
//! built.

use std::collections::HashMap;
use std::hash::BuildHasher;
use uuid::Uuid;

/// AURORA_MATERIAL_REBUILD: `all` rebuilds every material user at each
/// material change, as before; `alt` alternates the two ways by the second
/// (one second in three the old way).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Targeted,
    All,
    Alternate,
}

pub fn mode() -> Mode {
    static MODE: std::sync::OnceLock<Mode> = std::sync::OnceLock::new();
    *MODE.get_or_init(|| match std::env::var("AURORA_MATERIAL_REBUILD").as_deref() {
        Ok("all") => Mode::All,
        Ok("alt") => Mode::Alternate,
        _ => Mode::Targeted,
    })
}

static ALL_NOW: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Whether this second rebuilds every material user (the old way).
pub fn all_now() -> bool {
    match mode() {
        Mode::All => true,
        Mode::Targeted => false,
        Mode::Alternate => ALL_NOW.load(std::sync::atomic::Ordering::Relaxed),
    }
}

/// `AURORA_MATERIAL_REBUILD=alt`: the way of second `n` (true: the old
/// way). None without `alt`.
pub fn alternate(n: u64) -> Option<bool> {
    (mode() == Mode::Alternate).then(|| {
        let old = n.is_multiple_of(3);
        ALL_NOW.store(old, std::sync::atomic::Ordering::Relaxed);
        old
    })
}

// A quick rejection for a sparse batch. Equal UUIDs always give the same
// tag within this scene. A collision only triggers an extra exact check.
const TAGS: usize = 8192;

/// The generation at which each material last changed.
#[derive(Default)]
pub struct MatChanges {
    at: HashMap<Uuid, u64>,
    hash: foldhash::fast::RandomState,
    /// A tag of zero ends the list. In first position it means to check
    /// all the object's materials (more than four tags, or still stale).
    users: Vec<[u16; 4]>,
    /// The tags of the changes since the last material user scan.
    pending: Vec<bool>,
}

impl MatChanges {
    /// Material `id` changed; `generation` is the material generation once
    /// the change is counted.
    pub fn note(&mut self, id: Uuid, generation: u64) {
        self.at.insert(id, generation);
        if self.pending.is_empty() {
            self.pending.resize(TAGS + 1, false);
        }
        let tag = self.tag(&id);
        self.pending[tag as usize] = true;
    }

    fn tag(&self, id: &Uuid) -> u16 {
        (self.hash.hash_one(id) as usize % TAGS + 1) as u16
    }

    /// Called after every full sync of a material user. No removal needed:
    /// the scan follows material_users and adding a slot overwrites its tags.
    pub(super) fn watch(&mut self, idx: usize, ids: &[Uuid], stale: bool) {
        if self.users.len() <= idx {
            self.users.resize(idx + 1, [0; 4]);
        }
        let mut tags = [0; 4];
        if !stale {
            let mut used = 0;
            for id in ids {
                let tag = self.tag(id);
                if tags.contains(&tag) {
                    continue;
                }
                if used == tags.len() {
                    tags = [0; 4];
                    break;
                }
                tags[used] = tag;
                used += 1;
            }
        }
        self.users[idx] = tags;
    }

    /// Only for targeted rebuilds. Preserve the order of the user set.
    #[inline]
    pub(super) fn candidate(&self, idx: usize) -> bool {
        let Some(tags) = self.users.get(idx) else {
            return true;
        };
        if tags[0] == 0 || self.pending.is_empty() {
            return true;
        }
        for &tag in tags {
            if tag == 0 {
                break;
            }
            if self.pending[tag as usize] {
                return true;
            }
        }
        false
    }

    /// An object in the backlog can still need the same material at the
    /// next change even when no new change concerns it.
    pub(super) fn retry(&mut self, idx: usize) {
        if let Some(tags) = self.users.get_mut(idx) {
            *tags = [0; 4];
        }
    }

    pub(super) fn checked(&mut self) {
        self.pending.clear();
    }

    pub(super) fn clear_users(&mut self) {
        self.users.clear();
        self.pending.clear();
    }

    /// Whether faces built at generation `built` with `ids` must be built
    /// again, the generation being `current` now.
    pub fn stale(&self, ids: &[Uuid], built: u64, current: u64) -> bool {
        if ids.is_empty() || built == current {
            return false;
        }
        if all_now() {
            return true;
        }
        ids.iter().any(|id| self.at.get(id).is_some_and(|&g| g > built))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sparse_changes_keep_unfinished_users_and_reused_slots() {
        let mut c = MatChanges::default();
        let a = Uuid::from_u128(1);
        let b = (2..).map(Uuid::from_u128).find(|id| c.tag(id) != c.tag(&a)).unwrap();
        c.watch(1, &[a, a], false);
        c.watch(2, &[b], false);
        c.watch(3, &[b], true);
        c.note(a, 2);
        assert!(c.candidate(1));
        assert!(!c.candidate(2));
        assert!(c.candidate(3));
        assert!(c.candidate(4));
        c.retry(1);
        c.checked();
        c.note(b, 3);
        assert!(c.candidate(1), "still waiting in the backlog");
        c.watch(1, &[a], false);
        assert!(!c.candidate(1));
        c.watch(1, &[b], false);
        assert!(c.candidate(1), "new occupant");
        c.checked();
        assert!(c.candidate(1), "a generation without reported IDs");
    }

    #[test]
    fn a_tag_collision_does_not_make_another_material_stale() {
        let mut c = MatChanges::default();
        let mut seen = std::collections::HashMap::new();
        let (a, b) = (0..=TAGS as u128)
            .map(Uuid::from_u128)
            .find_map(|id| seen.insert(c.tag(&id), id).map(|other| (id, other)))
            .unwrap();
        c.watch(0, &[a], false);
        c.note(b, 2);
        assert!(c.candidate(0));
        assert!(!c.stale(&[a], 1, 2));
        let mut ids = Vec::new();
        for n in 1..=TAGS as u128 {
            let id = Uuid::from_u128(n);
            if c.tag(&id) != c.tag(&b) && !ids.iter().any(|other| c.tag(other) == c.tag(&id)) {
                ids.push(id);
                if ids.len() == 5 {
                    break;
                }
            }
        }
        assert_eq!(ids.len(), 5);
        c.watch(0, &ids, false);
        assert!(c.candidate(0), "more tags than the short list holds");
    }

    #[test]
    fn only_the_users_of_a_changed_material_are_stale() {
        let (a, b) = (Uuid::from_u128(1), Uuid::from_u128(2));
        let mut c = MatChanges::default();
        // built at generation 3, then material b arrives (generation 4)
        c.note(b, 4);
        assert!(!c.stale(&[a], 3, 4), "an object using a only is not rebuilt");
        assert!(c.stale(&[a, b], 3, 4), "an object using b is rebuilt");
        // built after the arrival: up to date
        assert!(!c.stale(&[b], 4, 4));
        assert!(!c.stale(&[b], 4, 5), "a later change of another material");
        // no materials: never stale
        assert!(!c.stale(&[], 0, 9));
    }

    #[test]
    fn an_older_change_does_not_rebuild_again() {
        let a = Uuid::from_u128(7);
        let mut c = MatChanges::default();
        c.note(a, 2);
        assert!(c.stale(&[a], 1, 2));
        assert!(!c.stale(&[a], 2, 6), "built after a's change: other materials changed since");
    }
}

//! The owners of objects read for "Derender everything they own"
//! (world/owner_derender.rs), kept from one session to the next.
//!
//! An object's owner is not in its update, and each one is read from the
//! simulator (ObjectSelect / ObjectDeselect, app/owner_derender.rs). Without
//! this memory a saved rule would read every object of every region again at
//! each login, automatically, which is load on the simulator for no gain:
//! an object keeps its UUID across sessions and region restarts. So an owner
//! read once is kept here, and read again only after `KEEP_MINUTES` (an
//! object sold or deeded since then would otherwise keep its old owner).
//!
//! A cache of the account (`aurora_owner_memory.bin`, next to the rules'
//! file), not a setting: it is not in the settings backups, and a file that
//! cannot be read only means the owners are read again.

use std::collections::HashMap;
use std::path::PathBuf;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use uuid::Uuid;

/// The account's file, next to `aurora_owner_derender.xml`.
pub const FILE: &str = "aurora_owner_memory.bin";

/// The file starts with this, then one `ENTRY` per object: its UUID, its
/// owner's, and the minute (since 1970, little endian) the owner was read.
const MAGIC: &[u8; 5] = b"AOWN1";
const ENTRY: usize = 36;

/// Objects remembered: past this many, the oldest half is forgotten.
const MAX: usize = 100_000;

/// An owner read longer ago than this is read again.
const KEEP_MINUTES: u32 = 30 * 24 * 60;

/// New owners are written at most this often, and at the next login or at
/// exit (`save`).
const SAVE_EVERY: Duration = Duration::from_secs(120);

#[derive(Default)]
pub struct OwnerMemory {
    /// Object → (owner, minute read).
    owners: HashMap<Uuid, (Uuid, u32)>,
    path: Option<PathBuf>,
    changed: bool,
    saved_at: Option<Instant>,
}

fn now_minutes() -> u32 {
    let secs = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
    u32::try_from(secs / 60).unwrap_or(u32::MAX)
}

impl OwnerMemory {
    pub fn load(path: PathBuf) -> Self {
        crate::saves::wait_for(&path, crate::saves::BEFORE_READ);
        let owners = match std::fs::read(&path) {
            Ok(bytes) => parse(&bytes, now_minutes()),
            Err(e) => {
                if e.kind() != std::io::ErrorKind::NotFound {
                    log::warn!("owner memory not read: {e}");
                }
                HashMap::new()
            }
        };
        log::info!("owner memory: {} objects", owners.len());
        OwnerMemory {
            owners,
            path: Some(path),
            changed: false,
            saved_at: Some(Instant::now()),
        }
    }

    pub fn get(&self, object: &Uuid) -> Option<Uuid> {
        self.owners.get(object).map(|(owner, _)| *owner)
    }

    pub fn contains(&self, object: &Uuid) -> bool {
        self.owners.contains_key(object)
    }

    pub fn insert(&mut self, object: Uuid, owner: Uuid) {
        self.insert_at(object, owner, now_minutes());
    }

    fn insert_at(&mut self, object: Uuid, owner: Uuid, minute: u32) {
        if self.owners.len() >= MAX && !self.owners.contains_key(&object) {
            // the newest half stays
            let mut all: Vec<_> = self.owners.drain().collect();
            all.sort_unstable_by_key(|(_, (_, at))| std::cmp::Reverse(*at));
            all.truncate(MAX / 2);
            self.owners = all.into_iter().collect();
        }
        if self.owners.insert(object, (owner, minute)).is_none_or(|(old, _)| old != owner) {
            self.changed = true;
        }
    }

    /// Written in the background when owners were added and the last write
    /// is `SAVE_EVERY` old (each frame while a rule exists).
    pub fn save_if_due(&mut self, now: Instant) {
        if self.changed && self.saved_at.is_none_or(|at| now.saturating_duration_since(at) >= SAVE_EVERY) {
            self.save();
        }
    }

    /// Written now, if anything was added: before another login and at exit.
    pub fn save(&mut self) {
        if !self.changed {
            return;
        }
        let Some(path) = self.path.clone() else {
            return;
        };
        self.changed = false;
        self.saved_at = Some(Instant::now());
        let bytes = encode(&self.owners);
        crate::saves::replace(path.clone(), move || {
            let tmp = path.with_extension("bin.tmp");
            if let Err(e) = std::fs::write(&tmp, &bytes).and_then(|()| std::fs::rename(&tmp, &path)) {
                // a cache: the owners are read again next time
                log::warn!("owner memory not saved: {e}");
            }
        });
    }

    #[cfg(test)]
    pub fn clear(&mut self) {
        self.owners.clear();
    }
}

fn encode(owners: &HashMap<Uuid, (Uuid, u32)>) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(MAGIC.len() + owners.len() * ENTRY);
    bytes.extend_from_slice(MAGIC);
    for (object, (owner, minute)) in owners {
        bytes.extend_from_slice(object.as_bytes());
        bytes.extend_from_slice(owner.as_bytes());
        bytes.extend_from_slice(&minute.to_le_bytes());
    }
    bytes
}

/// The owners of a file, those read more than `KEEP_MINUTES` before `now`
/// left out. Another format, or a cut file, gives what it can.
fn parse(bytes: &[u8], now: u32) -> HashMap<Uuid, (Uuid, u32)> {
    let Some(body) = bytes.strip_prefix(MAGIC.as_slice()) else {
        if !bytes.is_empty() {
            log::warn!("owner memory: unknown format, owners read again");
        }
        return HashMap::new();
    };
    let mut owners = HashMap::with_capacity(body.len() / ENTRY);
    for chunk in body.as_chunks::<ENTRY>().0 {
        let (Ok(object), Ok(owner), Ok(minute)) = (
            Uuid::from_slice(&chunk[..16]),
            Uuid::from_slice(&chunk[16..32]),
            <[u8; 4]>::try_from(&chunk[32..]).map(u32::from_le_bytes),
        ) else {
            continue;
        };
        if object.is_nil() || owner.is_nil() || now.saturating_sub(minute) > KEEP_MINUTES || owners.len() >= MAX {
            continue;
        }
        owners.insert(object, (owner, minute));
    }
    owners
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn owners_survive_a_save_and_old_ones_are_read_again() {
        let now = 29_000_000;
        let mut owners = HashMap::new();
        owners.insert(Uuid::from_u128(1), (Uuid::from_u128(100), now - 10));
        owners.insert(Uuid::from_u128(2), (Uuid::from_u128(200), now - KEEP_MINUTES - 1));
        owners.insert(Uuid::from_u128(3), (Uuid::nil(), now));
        let back = parse(&encode(&owners), now);
        assert_eq!(back.len(), 1);
        assert_eq!(back[&Uuid::from_u128(1)], (Uuid::from_u128(100), now - 10));
    }

    #[test]
    fn a_cut_or_foreign_file_gives_what_it_can() {
        assert!(parse(b"", 0).is_empty());
        assert!(parse(b"<llsd/>", 0).is_empty());
        let mut owners = HashMap::new();
        owners.insert(Uuid::from_u128(1), (Uuid::from_u128(100), 5));
        let mut bytes = encode(&owners);
        bytes.extend_from_slice(&[1, 2, 3]);
        assert_eq!(parse(&bytes, 5).len(), 1);
    }

    #[test]
    fn a_full_memory_forgets_its_oldest_half() {
        let mut memory = OwnerMemory::default();
        let owner = Uuid::from_u128(7);
        for n in 0..MAX as u128 {
            memory.insert_at(Uuid::from_u128(n + 1), owner, n as u32);
        }
        assert_eq!(memory.owners.len(), MAX);
        memory.insert_at(Uuid::from_u128(u128::MAX), owner, MAX as u32);
        assert_eq!(memory.owners.len(), MAX / 2 + 1);
        // the newest stay, the oldest went
        assert!(memory.contains(&Uuid::from_u128(MAX as u128)));
        assert!(!memory.contains(&Uuid::from_u128(1)));
    }

    #[test]
    fn only_a_new_or_changed_owner_needs_a_write() {
        let mut memory = OwnerMemory::default();
        memory.insert_at(Uuid::from_u128(1), Uuid::from_u128(2), 0);
        assert!(memory.changed);
        memory.changed = false;
        memory.insert_at(Uuid::from_u128(1), Uuid::from_u128(2), 1);
        assert!(!memory.changed);
        memory.insert_at(Uuid::from_u128(1), Uuid::from_u128(3), 2);
        assert!(memory.changed);
    }
}

// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   llcommon/llassettype.cpp, llcommon/llassettype.h,
//   newview/llavataractions.cpp, newview/llavataractions.h,
//   newview/llviewerobject.cpp, newview/llviewerobject.h,
//   newview/llviewerobjectlist.cpp, newview/llviewerobjectlist.h,
//   llmessage/llxorcipher.cpp, llmessage/llxorcipher.h
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//     with changes by Ansariel Hiller (FS:Ansariel, Show Friends Only)
//   newview/fsassetblacklist.cpp, newview/fsassetblacklist.h,
//   newview/fsfloaterassetblacklist.cpp, newview/fsfloaterassetblacklist.h
//     Copyright (C) 2012, Wolfspirit Magic
//     Copyright (C) 2016, Ansariel Hiller
//     originally LGPL 2.1 only
//     with changes by Cinder Roxley (FS:CR, blacklist obfuscation) and Xenhat
//     Liamano (patch, temporary blocks listed)
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Derender and the asset blacklist of objects, residents, sounds and
//! animations. Port of FSAssetBlacklist (indra/newview/fsassetblacklist.cpp)
//! for its object, resident, sound and animation entries, and of the derender list of LLViewerObjectList
//! (mDerendered, addDerenderedItem / resetDerenderList,
//! indra/newview/llviewerobjectlist.cpp, originally LGPL 2.1).
//!
//! A derendered object or avatar is taken out of the world, with what hangs
//! from it, and its updates are dropped while its entry lasts: nothing of it
//! is drawn, heard or clicked, at no cost to the frame (the check is made
//! per object update, and not at all while the list is empty). A temporary
//! entry lasts until the next teleport (FSTempDerenderUntilTeleport, on by
//! default) or until the Asset blacklist window clears it; a permanent one
//! is written to the account's `asset_blacklist.xml`, in the Legacy
//! Viewer's format (UUIDs XOR-masked, LLSD XML), and survives relogs.
//!
//! Deliberate difference: the Legacy Viewer waits for the simulator to send
//! an object again once it leaves the list (a removed object may stay away
//! until the next teleport). Aurora puts it back at once from the last
//! update it kept, then asks the simulator for it (RequestMultipleObjects).
//!
//! "Show Friends Only" (FSRenderFriendsOnly, `friends_only.rs`) hides the
//! avatars that are not friends through the same machinery. Port of
//! LLViewerObjectList::isNonFriendDerendered (indra/newview/llviewerobjectlist.cpp,
//! originally LGPL 2.1). Same deliberate difference: switched off, they come
//! back at once instead of at the next teleport, unless a real derender
//! entry also hides them.

use super::objects::{ObjKey, StillFrame, is_still_frame, same_still_frame};
use aurora_llsd::Llsd;
use aurora_net::RegionHandle;
use aurora_net::objects::ObjectUpdate;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use uuid::Uuid;

/// The account's file, as the Legacy Viewer names it (LL_PATH_PER_SL_ACCOUNT).
pub const FILE: &str = "asset_blacklist.xml";

/// FSAssetBlacklist's MAGIC_ID: the key that masks the UUIDs of the file.
const MAGIC_ID: Uuid = Uuid::from_u128(0x3c11_5e51_04f4_523c_9fa6_98af_f103_4730);

/// LLAssetType values of the file's entries Aurora acts on.
const AT_OBJECT: i32 = 6;
const AT_SOUND: i32 = 1;
const AT_ANIMATION: i32 = 20;
const AT_PERSON: i32 = 45;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Object,
    Resident,
    /// 0: asset UUID; 1/2/4: owner's worn/rezzed/gesture sounds.
    Sound(u8),
    /// An animation asset, never played on any avatar (AT_ANIMATION).
    Animation,
}

impl Kind {
    fn asset_type(self) -> i32 {
        match self {
            Kind::Object => AT_OBJECT,
            Kind::Resident => AT_PERSON,
            Kind::Sound(_) => AT_SOUND,
            Kind::Animation => AT_ANIMATION,
        }
    }
}

/// FSAssetBlacklistData.
#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    pub name: String,
    /// The object's region (empty for a resident, as derenderObject leaves it).
    pub region: String,
    pub kind: Kind,
    /// When it was added, in seconds since the epoch (UTC).
    pub date: i64,
    pub permanent: bool,
}

/// One blacklist row: a complete entry (flag 0), or one sound category.
/// FSFloaterAssetBlacklist::addElementToList / removeElements use the same
/// UUID with a separate flag for each category, keeping the saved bitmask.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct RowId {
    pub id: Uuid,
    pub flag: u8,
}

impl RowId {
    pub fn whole(id: Uuid) -> Self {
        Self { id, flag: 0 }
    }
}

/// An object kept out of the world: the entry that hides it and its last
/// full update, to put it back without waiting for the simulator.
struct Hidden {
    by: Uuid,
    update: Option<ObjectUpdate>,
    /// Its texture animation at rate 0, taken out of `update` when the
    /// texture entry there is the one to show as it is.
    still: Option<StillFrame>,
}

impl Hidden {
    /// The next full update of an object already hidden (`before`): one that
    /// changes the texture over the same still frame is its script's.
    fn next(by: Uuid, mut update: ObjectUpdate, before: Option<&Hidden>) -> Hidden {
        let replaced = update.texture_anim.filter(|anim| {
            before.is_some_and(|h| match (&h.still, &h.update) {
                (Some(s), _) => same_still_frame(&s.anim, anim) && (s.over.is_none() || s.over != update.texture_entry),
                (None, Some(u)) => u.texture_anim.is_some_and(|a| same_still_frame(&a, anim)) && u.texture_entry != update.texture_entry,
                (None, None) => false,
            })
        });
        if replaced.is_some() {
            update.texture_anim = None;
        }
        Hidden {
            by,
            update: Some(update),
            still: replaced.map(StillFrame::replaced),
        }
    }
}

/// An object update dropped: the key it hides, the entry that hides it,
/// and whether this key is hidden for the first time (what already hangs
/// from it in the world must go too).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Dropped {
    pub key: ObjKey,
    pub by: Uuid,
    pub newly: bool,
}

/// Objects to put back after entries left the list: their last updates, and
/// the local ids to ask the simulator for, by region.
#[derive(Default, Debug)]
pub struct Restore {
    pub updates: Vec<(RegionHandle, ObjectUpdate)>,
    pub stills: Vec<(ObjKey, StillFrame)>,
    pub requests: HashMap<RegionHandle, Vec<u32>>,
}

/// The entries of an `asset_blacklist.xml`.
#[derive(Debug, Default)]
pub struct FileEntries {
    entries: Vec<(Uuid, Entry)>,
    /// Asset types Aurora does not act on, kept as they came.
    other: Vec<(String, Llsd)>,
}

impl FileEntries {
    pub fn len(&self) -> usize {
        self.entries.len() + self.other.len()
    }

    pub fn from_xml(bytes: &[u8]) -> Result<Self, String> {
        let data = aurora_llsd::from_xml(bytes).map_err(|e| format!("{e:?}"))?;
        let mut file = FileEntries::default();
        for (key, value) in data.as_map().into_iter().flatten() {
            let Ok(masked) = Uuid::parse_str(key) else {
                continue;
            };
            let id = mask(masked);
            if id.is_nil() {
                continue;
            }
            // Derender entries, sound asset/owner categories and animations
            // share the legacy file; preserve unsupported asset types below.
            let kind = match value.get("asset_type").as_i32() {
                AT_OBJECT => Kind::Object,
                AT_PERSON => Kind::Resident,
                AT_SOUND => Kind::Sound(value.get("asset_blacklist_flag").as_i32() as u8),
                AT_ANIMATION => Kind::Animation,
                _ => {
                    file.other.push((key.clone(), value.clone()));
                    continue;
                }
            };
            file.entries.push((
                id,
                Entry {
                    name: value.get("asset_name").as_str().to_owned(),
                    region: value.get("asset_region").as_str().to_owned(),
                    kind,
                    date: parse_date(value.get("asset_date").as_str()),
                    permanent: true,
                },
            ));
        }
        Ok(file)
    }
}

#[derive(Default)]
pub struct Derender {
    entries: HashMap<Uuid, Entry>,
    /// The file's entries of other asset types (textures): Aurora does
    /// not act on them and writes them back as they came.
    other: Vec<(String, Llsd)>,
    hidden: HashMap<ObjKey, Hidden>,
    path: Option<PathBuf>,
    /// "Show Friends Only" is on: avatars that are not friends are hidden.
    friends_only: bool,
    /// The temporary location-menu filter hides every other resident, including friends.
    hide_other_avatars: bool,
    /// Avatars hidden by either filter (their attachments hang from them in `hidden`).
    avatar_filter_hid: HashSet<Uuid>,
    /// The avatars kept out of the world whose own snapshot is held in
    /// `hidden` (by either policy): the scene keeps their loading and rez
    /// history while they are away. A kill or a region leaving ends it, so
    /// an avatar sent again is a first arrival.
    kept: HashSet<Uuid>,
    /// RequestMultipleObjects waiting for the app.
    requests: Vec<(RegionHandle, Vec<u32>)>,
    /// Bumped on every change of the list (the window's rows).
    pub generation: u64,
}

/// XOR with MAGIC_ID (LLXORCipher over the 16 bytes): the same to mask and
/// to unmask.
fn mask(id: Uuid) -> Uuid {
    let (a, b) = (id.as_bytes(), MAGIC_ID.as_bytes());
    let mut out = [0u8; 16];
    for i in 0..16 {
        out[i] = a[i] ^ b[i];
    }
    Uuid::from_bytes(out)
}

/// "YYYY-MM-DD HH:MM:SS", the file's asset_date (LLDate::asString without
/// the T and the Z).
fn format_date(secs: i64) -> String {
    let (y, m, d) = aurora_net::profile::civil_from_days(secs.div_euclid(86_400));
    let t = secs.rem_euclid(86_400);
    format!("{y:04}-{m:02}-{d:02} {:02}:{:02}:{:02}", t / 3600, t / 60 % 60, t % 60)
}

/// Seconds of an asset_date, its fraction of a second ignored; 0 if unreadable.
fn parse_date(s: &str) -> i64 {
    let s = s.trim().trim_end_matches('Z');
    let (day, time) = s.split_once([' ', 'T']).unwrap_or((s, "00:00:00"));
    let num = |v: Option<&str>| v.and_then(|v| v.split('.').next()?.trim().parse::<i64>().ok());
    let mut d = day.split('-');
    let (Some(y), Some(m), Some(dd)) = (num(d.next()), num(d.next()), num(d.next())) else {
        return 0;
    };
    let mut t = time.split(':');
    let (h, mi, sec) = (num(t.next()).unwrap_or(0), num(t.next()).unwrap_or(0), num(t.next()).unwrap_or(0));
    // a year or a time that overflows (a file of another viewer) is unreadable
    if !(-1_000_000..=1_000_000).contains(&y) {
        return 0;
    }
    let day = aurora_net::profile::days_from_civil(y, m.clamp(1, 12) as u32, dd.clamp(1, 31) as u32) * 86_400;
    [h.checked_mul(3600), mi.checked_mul(60), Some(sec)]
        .into_iter()
        .try_fold(day, |total, part| total.checked_add(part?))
        .unwrap_or(0)
}

pub fn now_secs() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

/// The lists whose write was refused: tried again (`save_retry`), once more
/// at exit, and read from here by a login meanwhile.
/// FSAssetBlacklist::saveBlacklist writes once and warns.
static OWED: crate::save_retry::OwedFiles = crate::save_retry::OwedFiles::new("aurora-asset-blacklist", "asset blacklist");

/// The viewer closing: a list still owed is tried once more.
pub fn save_before_exit() {
    OWED.finish();
}

impl Derender {
    /// FSAssetBlacklist::loadBlacklist: the account's permanent entries.
    pub fn load(path: PathBuf) -> Self {
        let mut list = Derender {
            path: Some(path.clone()),
            ..Derender::default()
        };
        crate::saves::wait_for(&path, crate::saves::BEFORE_READ);
        // a list whose last write was refused is read from memory
        let bytes = OWED.owed(&path).or_else(|| {
            let file = crate::tolerant::read_list(path.clone());
            list.path = file.save_to;
            file.bytes
        });
        let Some(bytes) = bytes else { return list };
        match FileEntries::from_xml(&bytes) {
            Ok(file) => {
                list.entries = file.entries.into_iter().collect();
                list.other = file.other;
            }
            Err(e) => {
                log::warn!("asset blacklist unreadable: {e}");
                crate::tolerant::backup_bytes(&path, bytes);
                return list;
            }
        }
        log::info!("asset blacklist: {} entries", list.entries.len());
        list
    }

    /// A Legacy Viewer's entries added to the list, adding only: an entry
    /// the list has keeps its name and date, and takes the file's sound
    /// categories and permanence. Saved once. The number of entries added
    /// or updated, and the new objects and residents, to take out of the
    /// world; on a failed save the list stays as it was, in the file too.
    fn merge(&mut self, file: FileEntries) -> std::io::Result<(usize, Vec<Uuid>)> {
        let (entries, other) = (self.entries.clone(), self.other.len());
        let mut changed = 0;
        let mut hide = Vec::new();
        for (id, entry) in file.entries {
            let Some(old) = self.entries.get_mut(&id) else {
                if matches!(entry.kind, Kind::Object | Kind::Resident) {
                    hide.push(id);
                }
                self.entries.insert(id, entry);
                changed += 1;
                continue;
            };
            let kind = match (old.kind, entry.kind) {
                (Kind::Sound(a), Kind::Sound(b)) if a != 0 && b != 0 => Kind::Sound(a | b),
                (kind, _) => kind,
            };
            if kind != old.kind || !old.permanent {
                old.kind = kind;
                old.permanent = true;
                changed += 1;
            }
        }
        for (key, value) in file.other {
            if !self.other.iter().any(|(k, _)| *k == key) {
                self.other.push((key, value));
                changed += 1;
            }
        }
        if changed > 0 {
            if let Err(e) = self.write_now() {
                self.entries = entries;
                self.other.truncate(other);
                return Err(e);
            }
            // again by the save thread, flushed to the disk, after any save
            // it still holds
            self.save();
            self.generation = self.generation.wrapping_add(1);
        }
        Ok((changed, hide))
    }

    /// FSAssetBlacklist::saveBlacklist, written by a save thread (saves.rs):
    /// an edit no longer waits for the disk on the frame.
    fn save(&self) {
        let Some((path, xml)) = self.file() else {
            return;
        };
        crate::saves::replace(path.clone(), move || {
            if let Err(e) = OWED.write(&path, xml) {
                log::warn!("asset blacklist not saved ({e}); kept, tried again later");
            }
        });
    }

    /// In one step, for a caller that has to know it worked: a full disk
    /// leaves the old file. No disk flush: on the frame thread; the save
    /// that follows flushes it.
    fn write_now(&self) -> std::io::Result<()> {
        let Some((path, xml)) = self.file() else {
            return Ok(());
        };
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        crate::atomic_file::publish(&path, &xml)
    }

    /// The file's path and contents: the permanent entries only.
    fn file(&self) -> Option<(std::path::PathBuf, Vec<u8>)> {
        let path = self.path.as_ref()?;
        let mut map = aurora_llsd::Map::new();
        for (key, value) in &self.other {
            map.insert(key.clone(), value.clone());
        }
        for (id, e) in self.entries.iter().filter(|(_, e)| e.permanent) {
            let mut data = aurora_llsd::Map::new();
            data.insert("asset_name".into(), Llsd::from(e.name.as_str()));
            data.insert("asset_region".into(), Llsd::from(e.region.as_str()));
            data.insert("asset_type".into(), Llsd::from(e.kind.asset_type()));
            let flags = match e.kind {
                Kind::Sound(flags) => i32::from(flags),
                _ => 0,
            };
            data.insert("asset_blacklist_flag".into(), Llsd::from(flags));
            data.insert("asset_date".into(), Llsd::from(format_date(e.date)));
            data.insert("asset_permanent".into(), Llsd::from(true));
            map.insert(mask(*id).to_string(), Llsd::Map(data));
        }
        Some((path.clone(), aurora_llsd::to_xml(&Llsd::Map(map))))
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty() && self.hidden.is_empty()
    }

    /// The object under this key is kept out of the world.
    pub fn hides_key(&self, key: &ObjKey) -> bool {
        self.hidden.contains_key(key)
    }

    pub fn contains(&self, id: &Uuid) -> bool {
        self.entries
            .get(id)
            .is_some_and(|e| matches!(e.kind, Kind::Object | Kind::Resident))
    }

    pub fn sound_blocked(&self, asset: Uuid, owner: Uuid, flag: u8) -> bool {
        self.entries.get(&asset).is_some_and(|e| e.kind == Kind::Sound(0))
            || (!owner.is_nil()
                && self
                    .entries
                    .get(&owner)
                    .is_some_and(|e| matches!(e.kind, Kind::Sound(flags) if flags & flag != 0)))
    }

    /// FSAssetBlacklist::isBlacklisted(id, AT_ANIMATION).
    pub fn animation_blocked(&self, id: &Uuid) -> bool {
        self.entries.get(id).is_some_and(|e| e.kind == Kind::Animation)
    }

    pub fn owner_sound_flags(&self, owner: Uuid) -> u8 {
        match self.entries.get(&owner).map(|e| e.kind) {
            Some(Kind::Sound(flags)) => flags & 7,
            _ => 0,
        }
    }

    /// The name kept with an owner's sound categories.
    pub fn owner_sound_name(&self, owner: &Uuid) -> Option<&str> {
        self.entries
            .get(owner)
            .filter(|e| matches!(e.kind, Kind::Sound(_)) && !e.name.is_empty())
            .map(|e| e.name.as_str())
    }

    /// An owner's sound categories can be kept: the list holds one entry
    /// for an id, and no other kind of entry (a derendered resident) has
    /// this one.
    pub fn can_hold_sounds(&self, owner: &Uuid) -> bool {
        !owner.is_nil() && self.entries.get(owner).is_none_or(|e| matches!(e.kind, Kind::Sound(_)))
    }

    /// Set one category without changing the other two, using the same saved
    /// mask as Sound Explorer. OFF removes only that category's row.
    pub fn set_sound_category(&mut self, owner: Uuid, flag: u8, blocked: bool, mut entry: Entry) {
        if owner.is_nil()
            || !matches!(flag, 1 | 2 | 4)
            || self.entries.get(&owner).is_some_and(|e| !matches!(e.kind, Kind::Sound(_)))
            || (self.owner_sound_flags(owner) & flag != 0) == blocked
        {
            return;
        }
        if blocked {
            entry.kind = Kind::Sound(flag);
            self.add_sounds([(owner, entry)]);
        } else {
            self.remove_rows(&[RowId { id: owner, flag }]);
        }
    }

    #[cfg(test)]
    pub fn add_sound(&mut self, id: Uuid, entry: Entry) {
        self.add_sounds(std::iter::once((id, entry)));
    }

    /// One selection is saved once, including when many rows share an owner.
    pub fn add_sounds(&mut self, entries: impl IntoIterator<Item = (Uuid, Entry)>) {
        let mut save = false;
        let mut changed = false;
        for (id, mut entry) in entries {
            if id.is_nil() {
                continue;
            }
            if let Kind::Sound(flags) = entry.kind
                && flags != 0
                && let Some(Entry {
                    kind: Kind::Sound(old), ..
                }) = self.entries.get(&id)
                && *old != 0
            {
                entry.kind = Kind::Sound(flags | old);
            }
            save |= entry.permanent || self.entries.get(&id).is_some_and(|e| e.permanent);
            self.entries.insert(id, entry);
            changed = true;
        }
        if changed {
            self.generation = self.generation.wrapping_add(1);
        }
        if save {
            self.save();
        }
    }

    /// The list, for the window.
    pub fn entries(&self) -> impl Iterator<Item = (&Uuid, &Entry)> {
        self.entries.iter()
    }

    pub fn has_row(&self, row: RowId) -> bool {
        self.entries.get(&row.id).is_some_and(|entry| match entry.kind {
            Kind::Sound(flags) if flags != 0 => row.flag != 0 && flags & row.flag == row.flag,
            _ => row.flag == 0,
        })
    }

    /// FSAssetBlacklist::addNewItemToBlacklist: an entry made again takes
    /// the new name, date and permanence.
    pub fn add(&mut self, id: Uuid, entry: Entry) {
        let save = entry.permanent || self.entries.get(&id).is_some_and(|e| e.permanent);
        self.entries.insert(id, entry);
        self.generation += 1;
        if save {
            self.save();
        }
    }

    /// LLViewerObjectList::processObjectUpdate / createObject: the update
    /// of a derendered object, or of what hangs from one, is dropped (and
    /// kept, to put the object back without waiting for the simulator).
    #[cfg(test)]
    pub fn filter(&mut self, region: RegionHandle, u: &ObjectUpdate) -> Option<Dropped> {
        self.filter_avatar(region, u, false)
    }

    /// `filter`, with `hide_avatar` when either temporary visibility filter
    /// hides this update's avatar: the caller knows the friends.
    pub fn filter_avatar(&mut self, region: RegionHandle, u: &ObjectUpdate, hide_avatar: bool) -> Option<Dropped> {
        if self.is_empty() && !hide_avatar {
            return None;
        }
        if hide_avatar {
            self.avatar_filter_hid.insert(u.full_id);
        }
        let key = ObjKey {
            region,
            local_id: u.local_id,
        };
        let by = if hide_avatar
            || self
                .entries
                .get(&u.full_id)
                .is_some_and(|e| matches!(e.kind, Kind::Object | Kind::Resident))
        {
            Some(u.full_id)
        } else if u.parent_id != 0 && !u.is_avatar() {
            // (an avatar sitting on it stays, as markDead's getOffObject)
            self.hidden
                .get(&ObjKey {
                    region,
                    local_id: u.parent_id,
                })
                .map(|h| h.by)
        } else {
            None
        };
        let Some(by) = by else {
            // it was hidden with a parent it has left (unlinked, detached)
            if let Some(h) = self.hidden.remove(&key) {
                self.unkeep(&h);
            }
            return None;
        };
        if u.is_avatar() && by == u.full_id {
            self.kept.insert(by);
        }
        let hidden = Hidden::next(by, u.clone(), self.hidden.get(&key));
        let newly = self.hidden.insert(key, hidden).is_none();
        Some(Dropped { key, by, newly })
    }

    /// Objects taken out of the world by `by`, with what they looked like.
    pub fn hide(&mut self, by: Uuid, objects: Vec<(ObjKey, ObjectUpdate, Option<StillFrame>)>) {
        for (key, update, still) in objects {
            if update.is_avatar() && update.full_id == by {
                self.kept.insert(by);
            }
            let update = Some(update);
            self.hidden.insert(key, Hidden { by, update, still });
        }
    }

    /// Another key of `hidden` still holds this avatar's own snapshot. During
    /// a region crossing the new region's update can come before the old
    /// region's kill: the avatar is then held under both keys for a moment.
    fn still_holds_avatar(&self, id: &Uuid) -> bool {
        self.hidden
            .values()
            .any(|h| h.update.as_ref().is_some_and(|u| u.is_avatar() && u.full_id == *id))
    }

    /// An avatar's own snapshot leaves `hidden`: its history goes with it,
    /// unless it is still held under another key.
    fn unkeep(&mut self, h: &Hidden) {
        if let Some(u) = &h.update
            && u.is_avatar()
            && u.full_id == h.by
            && !self.still_holds_avatar(&u.full_id)
        {
            self.kept.remove(&u.full_id);
        }
    }

    /// An avatar the simulator killed or whose region left is gone for
    /// good: neither temporary visibility filter has anything to bring back.
    /// Killed in the region it left while the next one already sent it, it
    /// is still there: its marks stay, so switching off brings it back.
    fn forget_departed(&mut self, h: &Hidden) {
        let Some(u) = &h.update else {
            return;
        };
        if !u.is_avatar() || self.still_holds_avatar(&u.full_id) {
            return;
        }
        self.unkeep(h);
        self.avatar_filter_hid.remove(&u.full_id);
    }

    /// A terse update of an object kept out of the world: its snapshot
    /// follows, so it comes back where it is now.
    pub fn apply_terse(&mut self, key: &ObjKey, t: &aurora_net::objects::TerseUpdate) {
        let Some(Hidden {
            update: Some(u), still, ..
        }) = self.hidden.get_mut(key)
        else {
            return;
        };
        u.state = t.state;
        u.position = t.position;
        u.rotation = t.rotation;
        u.velocity = t.velocity;
        u.acceleration = t.acceleration;
        u.angular_velocity = t.angular_velocity;
        if t.foot_plane.is_some() {
            u.foot_plane = t.foot_plane;
        }
        if t.texture_entry.is_some() {
            u.texture_entry = t.texture_entry.clone();
            // it replaces a still frame, as in the world
            if let Some(anim) = u.texture_anim.take_if(|a| is_still_frame(a)) {
                *still = Some(StillFrame::replaced(anim));
            } else if let Some(still) = still {
                still.over = None;
            }
        }
    }

    /// Objects listed before their name came (ObjectPropertiesFamily asked
    /// for at the derender).
    pub fn unnamed(&self) -> Vec<Uuid> {
        self.entries
            .iter()
            .filter(|(_, e)| e.kind == Kind::Object && e.name.is_empty())
            .map(|(id, _)| *id)
            .collect()
    }

    pub fn rename(&mut self, id: &Uuid, name: &str) {
        let Some(e) = self.entries.get_mut(id).filter(|e| e.name != name) else {
            return;
        };
        e.name = name.to_owned();
        let permanent = e.permanent;
        self.generation += 1;
        if permanent {
            self.save();
        }
    }

    /// The simulator killed it: its local id may be given to another object.
    pub fn forget_key(&mut self, key: &ObjKey) {
        if let Some(h) = self.hidden.remove(key) {
            self.forget_departed(&h);
        }
    }

    /// The region left the world.
    pub fn forget_region(&mut self, region: RegionHandle) {
        let gone: Vec<ObjKey> = self.hidden.keys().filter(|k| k.region == region).copied().collect();
        for key in gone {
            if let Some(h) = self.hidden.remove(&key) {
                self.forget_departed(&h);
            }
        }
    }

    /// FSAssetBlacklist::removeItemsFromBlacklist: what they hid comes back.
    pub fn remove(&mut self, ids: &[Uuid]) -> Restore {
        self.remove_rows(&ids.iter().copied().map(RowId::whole).collect::<Vec<_>>())
    }

    /// Remove only selected categories; aggregate multiple rows before saving.
    /// FSAssetBlacklist::removeFlagsFromItem (fsassetblacklist.cpp).
    pub fn remove_rows(&mut self, rows: &[RowId]) -> Restore {
        let mut flags_by_id = HashMap::<Uuid, (u8, bool)>::new();
        for row in rows {
            let removal = flags_by_id.entry(row.id).or_default();
            removal.0 |= row.flag;
            removal.1 |= row.flag == 0;
        }
        let mut save = false;
        let mut changed = false;
        let mut gone = Vec::new();
        for (id, (flags, full)) in flags_by_id {
            if !full {
                let Some(e) = self.entries.get_mut(&id) else {
                    continue;
                };
                let Kind::Sound(current) = e.kind else {
                    continue;
                };
                let remaining = current & !flags;
                if current == remaining {
                    continue;
                }
                save |= e.permanent;
                changed = true;
                if remaining != 0 {
                    e.kind = Kind::Sound(remaining);
                    continue;
                }
            }
            if let Some(e) = self.entries.remove(&id) {
                save |= e.permanent;
                changed = true;
                gone.push(id);
            }
        }
        if !changed {
            return Restore::default();
        }
        self.generation = self.generation.wrapping_add(1);
        if save {
            self.save();
        }
        self.release(&gone)
    }

    /// LLViewerObjectList::resetDerenderList: the temporary entries go (at a
    /// teleport, FSTempDerenderUntilTeleport, or "Clear temporary").
    pub fn clear_temporary(&mut self) -> Restore {
        let temporary: Vec<Uuid> = self.entries.iter().filter(|(_, e)| !e.permanent).map(|(id, _)| *id).collect();
        self.remove(&temporary)
    }

    /// The avatar is kept out of the world on purpose (a derender entry or
    /// "Show Friends Only") and its snapshot is held, so it is not a new
    /// arrival when it comes back.
    pub fn hides_resident(&self, id: &Uuid) -> bool {
        self.kept.contains(id)
    }

    /// "Show Friends Only" is on (FSRenderFriendsOnly).
    pub fn friends_only(&self) -> bool {
        self.friends_only
    }

    pub(super) fn hide_other_avatars(&self) -> bool {
        self.hide_other_avatars
    }

    pub(super) fn set_hide_other_avatars(&mut self, on: bool) {
        self.hide_other_avatars = on;
    }

    /// Start hiding the avatars that are not friends; the caller takes out
    /// those already in the world (`World::set_friends_only`).
    pub(super) fn begin_friends_only(&mut self) {
        self.friends_only = true;
    }

    /// An avatar taken out by either temporary visibility filter.
    pub(super) fn avatar_filter_hides(&mut self, id: Uuid) {
        self.avatar_filter_hid.insert(id);
    }

    /// The avatars currently hidden by either temporary visibility filter.
    pub(super) fn avatar_filter_hidden(&self) -> Vec<Uuid> {
        self.avatar_filter_hid.iter().copied().collect()
    }

    /// Switched off: avatars come back except those a derender entry or
    /// the all-other-avatars filter also hides.
    pub(super) fn end_friends_only(&mut self) -> Restore {
        self.friends_only = false;
        if self.hide_other_avatars {
            return Restore::default();
        }
        let ids: Vec<Uuid> = std::mem::take(&mut self.avatar_filter_hid).into_iter().collect();
        self.release(&ids)
    }

    /// An avatar is no longer hidden by either filter: it comes back unless
    /// a separate derender entry hides it too.
    pub(super) fn avatar_filter_spares(&mut self, id: Uuid) -> Restore {
        if self.avatar_filter_hid.remove(&id) {
            self.release(&[id])
        } else {
            Restore::default()
        }
    }

    fn release(&mut self, ids: &[Uuid]) -> Restore {
        let mut restore = Restore::default();
        // an entry removed from the list does not bring back an avatar
        // either temporary avatar filter still hides; an entry also stays
        let ids: Vec<Uuid> = ids
            .iter()
            .copied()
            .filter(|id| !self.avatar_filter_hid.contains(id) && !self.contains(id))
            .collect();
        let keys: Vec<ObjKey> = self.hidden.iter().filter(|(_, h)| ids.contains(&h.by)).map(|(k, _)| *k).collect();
        for key in keys {
            let Some(h) = self.hidden.remove(&key) else {
                continue;
            };
            self.unkeep(&h);
            if let Some(u) = h.update {
                restore.updates.push((key.region, u));
            }
            restore.stills.extend(h.still.map(|still| (key, still)));
            restore.requests.entry(key.region).or_default().push(key.local_id);
        }
        for (region, ids) in &mut restore.requests {
            ids.sort_unstable();
            self.requests.push((*region, ids.clone()));
        }
        restore
    }

    /// The region is asked for these objects with the next requests.
    pub fn ask_again(&mut self, handle: RegionHandle, local_ids: Vec<u32>) {
        self.requests.push((handle, local_ids));
    }

    /// RequestMultipleObjects for what came back, taken by the app.
    pub fn take_requests(&mut self) -> Vec<(RegionHandle, Vec<u32>)> {
        std::mem::take(&mut self.requests)
    }

    #[cfg(test)]
    pub fn hidden_updates(&self) -> Vec<ObjectUpdate> {
        self.hidden.values().filter_map(|h| h.update.clone()).collect()
    }

    #[cfg(test)]
    pub fn hidden_count(&self) -> usize {
        self.hidden.len()
    }
}

impl super::World {
    /// derenderObject / LLAvatarActions::onDerenderAvatarNameLookup: the
    /// entry is listed and the object (an avatar, a linkset, something
    /// worn) leaves the world with what hangs from it. Returns true when
    /// our avatar sat on it and was taken off (the app stands it up).
    pub fn derender(&mut self, id: Uuid, entry: Entry) -> bool {
        if id == self.agent_id || id.is_nil() {
            return false;
        }
        self.derender.add(id, entry);
        match self.objects.index_of_uuid(&id) {
            Some(idx) => self.take_out(idx, id),
            None => false,
        }
    }

    /// A Legacy Viewer's list added to ours (`Derender::merge`): what it
    /// names leaves the world as with `derender`, our own avatar excepted,
    /// though its sounds can be blocked like anyone's (`sound_blacklisted`).
    /// The number of entries added or updated, and whether our avatar sat
    /// on one of them and was taken off (the app stands it up).
    pub fn merge_derender(&mut self, mut file: FileEntries) -> std::io::Result<(usize, bool)> {
        let me = self.agent_id;
        file.entries.retain(|(id, entry)| *id != me || matches!(entry.kind, Kind::Sound(_)));
        let (changed, hide) = self.derender.merge(file)?;
        let mut unseated = false;
        for id in hide {
            if let Some(idx) = self.objects.index_of_uuid(&id) {
                unseated |= self.take_out(idx, id);
            }
        }
        Ok((changed, unseated))
    }

    /// Entries removed from the list (the Asset blacklist window).
    pub fn underender(&mut self, ids: &[Uuid]) {
        let restore = self.derender.remove(ids);
        self.put_back(restore);
    }

    pub fn remove_blacklist_rows(&mut self, rows: &[RowId]) {
        let restore = self.derender.remove_rows(rows);
        self.put_back(restore);
    }

    /// LLViewerObjectList::resetDerenderList: at a teleport
    /// (FSTempDerenderUntilTeleport) or by "Clear temporary".
    pub fn clear_temporary_derenders(&mut self) {
        let restore = self.derender.clear_temporary();
        self.put_back(restore);
    }

    /// An update dropped for key `key` hid it for the first time: what
    /// already was in the world under it goes too (an attachment that came
    /// before its derendered wearer, after a relog).
    pub(super) fn hide_key(&mut self, key: ObjKey, by: Uuid) -> bool {
        if let Some(idx) = self.objects.index_of(&key) {
            return self.take_out(idx, by);
        }
        let mut unseated = false;
        for child in self.objects.children_of(&key).to_vec() {
            if self.objects.get(child).is_some_and(|o| !o.is_avatar()) {
                unseated |= self.take_out(child, by);
            }
        }
        unseated
    }

    /// Take object `idx` and what hangs from it out of the world, keeping
    /// how they looked to put them back. Avatars sitting on it stay, where
    /// they are drawn (LLViewerObject::markDead: getOffObject).
    pub(super) fn take_out(&mut self, idx: usize, by: Uuid) -> bool {
        let unseated = self.get_off_linkset(idx);
        let tree = self.objects.subtree(idx);
        let mut kept = Vec::with_capacity(tree.len());
        for &i in &tree {
            if let Some(o) = self.objects.get(i) {
                self.scripted_camera.clear(o.full_id);
                let mut u = crate::build::replace::demo_update(o);
                // (its still frame, if any, is in the texture entry kept, or
                // its script has replaced it: not to be written again)
                u.texture_anim = o.copied_tex_anim();
                kept.push((o.key, u, o.still_frame()));
            }
        }
        log::info!("derender {by}: {} objects out of the world", kept.len());
        self.objects.remove_idx(idx);
        self.derender.hide(by, kept);
        self.forget_gone_look_ats();
        unseated
    }

    /// Objects back from the list: their last look at once, then what the
    /// simulator sends for them (the requests the app takes).
    pub(super) fn put_back(&mut self, restore: Restore) {
        let mut by_region: HashMap<RegionHandle, Vec<ObjectUpdate>> = HashMap::new();
        for (region, u) in restore.updates {
            by_region.entry(region).or_default().push(u);
        }
        for (handle, objects) in by_region {
            if self.regions.contains_key(&handle) {
                let _ = self.apply(aurora_net::NetEvent::ObjectUpdates { handle, objects });
            }
        }
        for (key, still) in restore.stills {
            self.objects.restore_still_frame(&key, still);
        }
    }
}

/// What the tests of `friends_only.rs` share with these.
#[cfg(test)]
pub(super) mod tests_support {
    pub(in crate::world) use super::tests::{demo_world, entry as entry_for_tests};
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file_entry(id: Uuid, asset_type: i32, flags: i32, name: &str) -> (String, Llsd) {
        let mut data = aurora_llsd::Map::new();
        data.insert("asset_name".into(), Llsd::from(name));
        data.insert("asset_type".into(), Llsd::from(asset_type));
        data.insert("asset_blacklist_flag".into(), Llsd::from(flags));
        data.insert("asset_date".into(), Llsd::from("2024-01-02 03:04:05"));
        (mask(id).to_string(), Llsd::Map(data))
    }

    fn legacy_file(entries: Vec<(String, Llsd)>) -> FileEntries {
        let bytes = aurora_llsd::to_xml(&Llsd::Map(entries.into_iter().collect()));
        FileEntries::from_xml(&bytes).expect("a list")
    }

    #[test]
    fn merge_adds_only_and_a_second_merge_changes_nothing() {
        let (kept, sounds, new, texture, temporary) = (
            Uuid::from_u128(1),
            Uuid::from_u128(2),
            Uuid::from_u128(3),
            Uuid::from_u128(4),
            Uuid::from_u128(5),
        );
        let file = || {
            legacy_file(vec![
                file_entry(kept, AT_OBJECT, 0, "theirs"),
                file_entry(sounds, AT_SOUND, 2, "owner"),
                file_entry(new, AT_PERSON, 0, "new"),
                file_entry(texture, 0, 0, "a texture"),
                file_entry(temporary, AT_OBJECT, 0, "for good"),
            ])
        };
        let mut list = Derender::default();
        list.add(
            kept,
            Entry {
                name: "ours".into(),
                ..entry(Kind::Object, true)
            },
        );
        list.add(sounds, entry(Kind::Sound(1), true));
        list.add(temporary, entry(Kind::Object, false));

        let (changed, hide) = list.merge(file()).expect("no file to save");
        assert_eq!(changed, 4, "new, its texture, the sound category, the permanence");
        assert_eq!(hide, [new]);
        assert_eq!(list.entries[&kept].name, "ours");
        assert_eq!(list.entries[&sounds].kind, Kind::Sound(3));
        assert_eq!(list.entries[&new].date, parse_date("2024-01-02 03:04:05"));
        assert!(list.entries[&temporary].permanent);

        let generation = list.generation;
        assert_eq!(list.merge(file()).expect("no file to save"), (0, Vec::new()));
        assert_eq!(list.generation, generation);
    }

    #[test]
    fn merge_derender_takes_new_objects_out_of_the_world_but_never_ourselves() {
        let (mut world, _) = demo_world();
        let me = world.agent_id;
        let object = world
            .objects
            .iter()
            .find(|(_, o)| o.key.local_id == 101)
            .expect("a demo object")
            .1
            .full_id;
        let file = vec![file_entry(me, AT_PERSON, 0, "me"), file_entry(object, AT_OBJECT, 0, "an object")];
        let (changed, unseated) = world.merge_derender(legacy_file(file)).expect("no file to save");
        assert_eq!((changed, unseated), (1, false));
        assert!(!world.derender.contains(&me));
        assert!(world.objects.index_of_uuid(&object).is_none());
    }

    #[test]
    fn merge_derender_keeps_a_sound_rule_on_ourselves() {
        let (mut world, _) = demo_world();
        let me = world.agent_id;
        let file = vec![file_entry(me, AT_SOUND, 4, "my gestures")];
        assert_eq!(world.merge_derender(legacy_file(file)).expect("no file to save"), (1, false));
        assert!(world.derender.sound_blocked(Uuid::nil(), me, 4));
    }

    fn update(local_id: u32, full_id: u128, parent_id: u32) -> ObjectUpdate {
        use glam::{Quat, Vec3};
        ObjectUpdate {
            local_id,
            full_id: Uuid::from_u128(full_id),
            parent_id,
            pcode: aurora_prim::params::LL_PCODE_VOLUME,
            state: 0,
            crc: 0,
            material: 3,
            click_action: 0,
            scale: Vec3::ONE,
            position: Vec3::ZERO,
            rotation: Quat::IDENTITY,
            velocity: Vec3::ZERO,
            acceleration: Vec3::ZERO,
            angular_velocity: Vec3::ZERO,
            update_flags: 0,
            owner_id: Uuid::nil(),
            volume: Default::default(),
            texture_entry: None,
            extra: Default::default(),
            name_values: String::new(),
            text: String::new(),
            text_color: [0; 4],
            media_url: String::new(),
            tree_species: None,
            texture_anim: None,
            foot_plane: None,
            particles: Default::default(),
            sound: Default::default(),
        }
    }

    pub(in crate::world) fn entry(kind: Kind, permanent: bool) -> Entry {
        Entry {
            name: "Lantern".into(),
            region: "Plaza".into(),
            kind,
            date: 1_700_000_000,
            permanent,
        }
    }

    #[test]
    fn the_file_masks_uuids_like_the_legacy_viewer() {
        // the key of the Legacy Viewer's file for a nil-masked id is MAGIC_ID
        assert_eq!(mask(Uuid::nil()), MAGIC_ID);
        let id = Uuid::from_u128(0x1234_5678_9abc_def0_1234_5678_9abc_def0);
        assert_eq!(mask(mask(id)), id);
        assert_eq!(format_date(1_700_000_000), "2023-11-14 22:13:20");
        assert_eq!(parse_date("2023-11-14 22:13:20"), 1_700_000_000);
        // LLDate keeps hundredths of a second
        assert_eq!(parse_date("2023-11-14 22:13:20.53"), 1_700_000_000);
        assert_eq!(parse_date("garbage"), 0);
    }

    #[test]
    fn a_date_too_large_to_count_is_unreadable() {
        assert_eq!(parse_date("9223372036854775807-01-01 00:00:00"), 0);
        assert_eq!(parse_date("2023-11-14 9223372036854775807:00:00"), 0);
        assert_eq!(parse_date("2023-11-14 00:00:9223372036854775807"), 0);
    }

    #[test]
    fn animation_entries_persist_as_the_legacy_asset_type_and_never_derender() {
        let dir = std::env::temp_dir().join(format!("aurora-animation-blacklist-{}", Uuid::new_v4()));
        let path = dir.join(FILE);
        let anim = Uuid::from_u128(404);
        let mut list = Derender::load(path.clone());
        list.add(anim, entry(Kind::Animation, true));
        // written by a save thread (saves.rs)
        assert!(crate::saves::wait_for(&path, std::time::Duration::from_secs(10)));
        let saved = aurora_llsd::from_xml(&std::fs::read(&path).expect("saved")).expect("llsd");
        assert_eq!(saved.get(&mask(anim).to_string()).get("asset_type").as_i32(), AT_ANIMATION);
        let mut list = Derender::load(path.clone());
        assert!(list.animation_blocked(&anim));
        assert!(!list.animation_blocked(&Uuid::from_u128(405)));
        assert!(!list.contains(&anim), "an animation never hides an object");
        assert!(!list.sound_blocked(anim, Uuid::nil(), 0));
        list.remove(&[anim]);
        assert!(!Derender::load(path).animation_blocked(&anim));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn sound_explorer_sound_flags_persist_merge_and_never_derender_the_owner() {
        let dir = std::env::temp_dir().join(format!("aurora-sound-blacklist-{}", Uuid::new_v4()));
        let path = dir.join(FILE);
        let owner = Uuid::from_u128(101);
        let asset = Uuid::from_u128(202);
        let mut list = Derender::load(path.clone());
        list.add_sound(owner, entry(Kind::Sound(1), true));
        list.add_sound(owner, entry(Kind::Sound(4), true));
        list.add_sound(asset, entry(Kind::Sound(0), true));
        let mut list = Derender::load(path);
        assert!(list.sound_blocked(asset, Uuid::nil(), 0));
        assert!(list.sound_blocked(Uuid::nil(), owner, 1));
        assert!(list.sound_blocked(Uuid::nil(), owner, 4));
        assert!(!list.sound_blocked(Uuid::nil(), owner, 2));
        assert!(
            !list.contains(&owner),
            "sound categories never affect water effects or derender checks"
        );
        assert!(list.filter(1, &update(11, 101, 0)).is_none());
        assert!(list.remove(&[owner, asset]).updates.is_empty());
        assert!(list.is_empty());
        assert!(Derender::load(dir.join(FILE)).is_empty());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn avatar_sound_category_switches_set_and_clear_independent_persistent_bits() {
        let dir = std::env::temp_dir().join(format!("aurora-avatar-sound-categories-{}", Uuid::new_v4()));
        let path = dir.join(FILE);
        let owner = Uuid::from_u128(101);
        let asset = Uuid::from_u128(202);
        let mut list = Derender::load(path.clone());
        list.add_sound(asset, entry(Kind::Sound(0), true));
        for flag in [1, 2, 4] {
            list.set_sound_category(owner, flag, true, entry(Kind::Sound(flag), true));
        }
        assert_eq!(list.owner_sound_flags(owner), 7);
        let generation = list.generation;
        list.set_sound_category(owner, 1, true, entry(Kind::Sound(1), true));
        assert_eq!(list.generation, generation, "setting an existing state is idempotent");
        list.set_sound_category(owner, 2, false, entry(Kind::Sound(2), true));
        let mut list = Derender::load(path.clone());
        assert_eq!(list.owner_sound_flags(owner), 5);
        assert!(!list.sound_blocked(Uuid::nil(), owner, 2));
        assert!(list.sound_blocked(Uuid::nil(), owner, 1) && list.sound_blocked(Uuid::nil(), owner, 4));
        assert!(!list.contains(&owner), "muting categories never hides the avatar");
        for flag in [1, 4] {
            list.set_sound_category(owner, flag, false, entry(Kind::Sound(flag), true));
        }
        let mut list = Derender::load(path);
        assert_eq!(list.owner_sound_flags(owner), 0);
        assert!(list.entries().all(|(id, _)| *id == asset), "only the unrelated sound asset remains");
        for (owner, flag) in [(owner, 0), (owner, 3), (Uuid::nil(), 1)] {
            list.set_sound_category(owner, flag, true, entry(Kind::Sound(flag), true));
        }
        assert_eq!(list.entries().count(), 1);
        let hidden = Uuid::from_u128(303);
        list.add(hidden, entry(Kind::Resident, false));
        list.set_sound_category(hidden, 1, true, entry(Kind::Sound(1), true));
        assert!(list.contains(&hidden), "sound switches cannot replace a derender entry");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn blacklist_sound_categories_can_be_removed_independently_across_relogs() {
        let dir = std::env::temp_dir().join(format!("aurora-blacklist-rows-{}", Uuid::new_v4()));
        let path = dir.join(FILE);
        let owner = Uuid::from_u128(101);
        let asset = Uuid::from_u128(202);
        let mut list = Derender::load(path.clone());
        list.add_sounds([(owner, entry(Kind::Sound(7), true)), (asset, entry(Kind::Sound(0), true))]);
        let rezzed = RowId { id: owner, flag: 2 };
        assert!(list.has_row(rezzed));
        let restore = list.remove_rows(&[rezzed]);
        assert!(restore.updates.is_empty() && restore.requests.is_empty());
        let mut list = Derender::load(path.clone());
        assert!(!list.has_row(rezzed));
        assert!(!list.sound_blocked(Uuid::nil(), owner, 2));
        assert!(list.sound_blocked(Uuid::nil(), owner, 1) && list.sound_blocked(Uuid::nil(), owner, 4));
        assert!(list.sound_blocked(asset, Uuid::nil(), 0));
        let worn = RowId { id: owner, flag: 1 };
        let gesture = RowId { id: owner, flag: 4 };
        list.remove_rows(&[worn, gesture, worn]);
        let mut list = Derender::load(path);
        assert!(
            !list.entries.contains_key(&owner),
            "last selected category removes the saved owner entry"
        );
        assert!(list.has_row(RowId::whole(asset)), "an unrelated blocked asset stays");
        list.add(owner, entry(Kind::Object, true));
        list.remove_rows(&[rezzed]);
        assert!(list.contains(&owner), "a stale category cannot remove a replacement object entry");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn sound_explorer_owner_categories_follow_linked_attachments_and_gestures() {
        let (mut world, _) = demo_world();
        let owner = Uuid::from_u128(999);
        let asset = Uuid::from_u128(777);
        let worn = world.objects.iter().find(|(_, o)| o.key.local_id == 9100).unwrap().1.full_id;
        let rezzed = world.objects.iter().find(|(_, o)| o.key.local_id == 101).unwrap().1.full_id;
        world.derender.add_sound(owner, entry(Kind::Sound(1), false));
        assert!(world.sound_blacklisted(asset, worn, owner));
        assert!(!world.sound_blacklisted(asset, rezzed, owner));
        assert!(!world.sound_blacklisted(asset, owner, owner));
        world.derender.add_sound(owner, entry(Kind::Sound(4), false));
        assert!(world.sound_blacklisted(asset, owner, owner));
        assert!(!world.sound_blacklisted(asset, rezzed, owner));
        world.derender.add_sound(owner, entry(Kind::Sound(2), false));
        assert!(world.sound_blacklisted(asset, rezzed, owner));
        world.derender.remove(&[owner]);
        assert!(!world.sound_blacklisted(asset, worn, owner));
    }

    #[test]
    fn permanent_entries_survive_a_relog_and_others_are_kept_untouched() {
        let dir = std::env::temp_dir().join(format!("aurora-blacklist-{}", Uuid::new_v4()));
        let path = dir.join(FILE);
        // a sound entry written by the Legacy Viewer, which Aurora keeps
        let sound = Uuid::from_u128(77);
        let mut legacy = aurora_llsd::Map::new();
        let mut data = aurora_llsd::Map::new();
        data.insert("asset_name".into(), Llsd::from("Loud"));
        data.insert("asset_type".into(), Llsd::from(1));
        data.insert("asset_date".into(), Llsd::from("2024-01-02 03:04:05"));
        legacy.insert(mask(sound).to_string(), Llsd::Map(data));
        std::fs::create_dir_all(&dir).expect("dir");
        std::fs::write(&path, aurora_llsd::to_xml(&Llsd::Map(legacy))).expect("write");

        let mut list = Derender::load(path.clone());
        assert!(list.sound_blocked(sound, Uuid::nil(), 0));
        let (avatar, object) = (Uuid::from_u128(1), Uuid::from_u128(2));
        list.add(avatar, entry(Kind::Resident, true));
        list.add(object, entry(Kind::Object, false));

        let again = Derender::load(path.clone());
        assert!(again.contains(&avatar));
        assert!(!again.contains(&object), "a temporary entry is not written");
        assert_eq!(again.entries.get(&avatar), Some(&entry(Kind::Resident, true)));
        let raw = aurora_llsd::from_xml(&std::fs::read(&path).expect("read")).expect("llsd");
        assert!(raw.has(&mask(sound).to_string()), "the sound entry is written back");
        assert!(raw.has(&mask(avatar).to_string()));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_derendered_object_and_what_hangs_from_it_are_dropped_until_removed() {
        let mut list = Derender::default();
        // nothing listed: everything passes
        assert!(list.filter(1, &update(10, 100, 0)).is_none());
        let avatar = Uuid::from_u128(100);
        list.add(avatar, entry(Kind::Resident, false));
        assert!(matches!(list.filter(1, &update(10, 100, 0)), Some(Dropped { newly: true, .. })));
        // its attachment, then a prim linked to the attachment
        assert!(matches!(list.filter(1, &update(11, 101, 10)), Some(Dropped { by, .. }) if by == avatar));
        assert!(list.filter(1, &update(12, 102, 11)).is_some());
        // the same key again is not new
        assert!(matches!(list.filter(1, &update(10, 100, 0)), Some(Dropped { newly: false, .. })));
        // another region's object with the same local id is not hidden
        assert!(list.filter(2, &update(11, 201, 0)).is_none());
        assert_eq!(list.hidden_count(), 3);

        let restore = list.remove(&[avatar]);
        assert_eq!(restore.updates.len(), 3);
        assert_eq!(restore.requests.get(&1), Some(&vec![10, 11, 12]));
        assert_eq!(list.take_requests(), vec![(1, vec![10, 11, 12])]);
        assert!(list.is_empty());
        assert!(list.filter(1, &update(10, 100, 0)).is_none());
    }

    /// The demo's plaza in a world: Violet Wolf (9001) wears a hat (9100)
    /// and an orb (9101).
    pub(in crate::world) fn demo_world() -> (super::super::World, RegionHandle) {
        use aurora_net::NetEvent;
        let mut world = super::super::World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        world.agent_id = crate::demo::DEMO_AGENT;
        let mut handle = 0;
        for ev in crate::demo::events() {
            if let NetEvent::ObjectUpdates { handle: h, .. } = &ev {
                handle = *h;
                world.main_region = Some(*h);
                world.ensure_region(*h, (256, 256));
            }
            if matches!(ev, NetEvent::ObjectUpdates { .. }) {
                let _ = world.apply(ev);
            }
        }
        (world, handle)
    }

    #[test]
    fn derendering_an_avatar_takes_what_it_wears_and_putting_it_back_restores_both() {
        use aurora_net::NetEvent;
        let (mut world, handle) = demo_world();
        let wolf = crate::demo::DEMO_LOUP;
        let hat = crate::demo::wolf_hat();
        let wolf_key = world
            .objects
            .get(world.objects.index_of_uuid(&wolf).expect("wolf"))
            .expect("wolf")
            .key;
        let worn = |w: &super::super::World| {
            w.objects
                .index_of_uuid(&wolf)
                .and_then(|i| w.objects.get(i))
                .map_or(0, |o| w.objects.children_of(&o.key).len())
        };
        assert_eq!(worn(&world), 2);
        assert!(!world.derender(wolf, entry(Kind::Resident, false)));
        assert!(world.objects.index_of_uuid(&wolf).is_none());
        assert!(world.objects.index_of_uuid(&hat).is_none());
        // the simulator sends them again: dropped
        let resent = world.derender.hidden.values().filter_map(|h| h.update.clone()).collect::<Vec<_>>();
        assert_eq!(resent.len(), 3);
        let _ = world.apply(NetEvent::ObjectUpdates {
            handle,
            objects: resent.clone(),
        });
        assert!(world.objects.index_of_uuid(&wolf).is_none());
        assert!(world.objects.index_of_uuid(&hat).is_none());
        // a teleport: the temporary entry goes, everything comes back at
        // once and is asked for again
        world.begin_teleport(false);
        assert_eq!(worn(&world), 2);
        assert_eq!(
            world.objects.get(world.objects.index_of_uuid(&wolf).expect("back")).map(|o| o.key),
            Some(wolf_key)
        );
        let requests = world.derender.take_requests();
        assert_eq!(requests.len(), 1);
        assert_eq!(requests[0].1.len(), 3);
    }

    /// A texture animation at rate 0 (`Object::bake_still_frame`): what an
    /// object showed when it was hidden is what comes back, and the region's
    /// answer, then the cache's confirmation, keep a still frame.
    #[test]
    fn a_still_frame_comes_back_from_a_derender_and_from_the_cache() {
        use aurora_net::NetEvent;
        use aurora_net::objects::TextureAnim;
        let (mut world, handle) = demo_world();
        let key = ObjKey {
            region: handle,
            local_id: 101,
        };
        let offset = |w: &super::super::World| {
            let o = w.objects.get(w.objects.index_of(&key).expect("prim")).expect("prim");
            let f = o.te.as_ref().expect("texture entry").face(0);
            [f.offset_s, f.offset_t]
        };
        let mut sent = crate::build::replace::demo_update(world.objects.get(world.objects.index_of(&key).expect("prim")).expect("prim"));
        let id = sent.full_id;
        // frame 5 of a 4 x 4 sheet
        sent.texture_anim = Some(TextureAnim {
            mode: TextureAnim::ON,
            face: -1,
            size_x: 4,
            size_y: 4,
            start: 5.0,
            length: 1.0,
            rate: 0.0,
        });
        let send = |w: &mut super::super::World, u: &ObjectUpdate| {
            let _ = w.apply(NetEvent::ObjectUpdates {
                handle,
                objects: vec![u.clone()],
            });
        };
        send(&mut world, &sent);
        let frame = [-0.125, 0.125];
        assert_eq!(offset(&world), frame);
        let answer = |w: &mut super::super::World, u: &ObjectUpdate| {
            for (region, ids) in w.derender.take_requests() {
                w.objects.asked_again(region, &ids);
            }
            send(w, u);
        };
        world.derender(id, entry(Kind::Object, false));
        world.underender(&[id]);
        assert_eq!(offset(&world), frame);
        answer(&mut world, &sent);
        assert_eq!(offset(&world), frame, "after the region's answer");

        // a script has moved the texture since: its place comes back
        let mut te = (**sent.texture_entry.as_ref().expect("texture entry")).clone();
        for f in &mut te.faces {
            (f.offset_s, f.offset_t) = (0.375, -0.375);
        }
        let mut moved = sent.clone();
        moved.texture_entry = Some(std::sync::Arc::new(te));
        send(&mut world, &moved);
        assert_eq!(offset(&world), [0.375, -0.375]);
        world.derender(id, entry(Kind::Object, false));
        world.underender(&[id]);
        assert_eq!(offset(&world), [0.375, -0.375]);
        answer(&mut world, &moved);
        assert_eq!(offset(&world), [0.375, -0.375], "after the region's answer");

        // moved while it is hidden, by a terse update or by a full one
        for terse in [true, false] {
            world.objects.remove_idx(world.objects.index_of(&key).expect("prim"));
            send(&mut world, &sent);
            world.derender(id, entry(Kind::Object, false));
            send(&mut world, &sent);
            if terse {
                let t = aurora_net::objects::TerseUpdate {
                    local_id: key.local_id,
                    state: sent.state,
                    is_avatar: false,
                    foot_plane: None,
                    position: sent.position,
                    velocity: sent.velocity,
                    acceleration: sent.acceleration,
                    rotation: sent.rotation,
                    angular_velocity: sent.angular_velocity,
                    texture_entry: moved.texture_entry.clone(),
                };
                let _ = world.apply(NetEvent::TerseUpdates { handle, updates: vec![t] });
            } else {
                send(&mut world, &moved);
            }
            world.underender(&[id]);
            assert_eq!(offset(&world), [0.375, -0.375], "terse {terse}");
            answer(&mut world, &moved);
            assert_eq!(offset(&world), [0.375, -0.375], "terse {terse}, answered");
        }

        // from the object cache, then confirmed by the region
        world.objects.remove_idx(world.objects.index_of(&key).expect("prim"));
        world.apply(NetEvent::SavedObjects {
            handle,
            objects: vec![sent.clone()],
        });
        assert_eq!(offset(&world), frame);
        send(&mut world, &sent);
        assert_eq!(offset(&world), frame, "confirmed");
        // named again by the region, as it was: read from the cache
        let at = std::time::Instant::now();
        let local_ids = vec![key.local_id];
        world.apply_received(NetEvent::ObjectsUnchanged { handle, local_ids }, at);
        let objects = vec![sent.clone()];
        world.apply_received(NetEvent::ObjectUpdates { handle, objects }, at);
        assert_eq!(offset(&world), frame, "named again");
        // a client-side copy shows it too, with nothing to draw over it
        let o = world.objects.get(world.objects.index_of(&key).expect("prim")).expect("prim");
        for copy in [
            super::super::mirror::copy_of(o, Uuid::from_u128(77), 7, 0),
            super::super::avatar_cache::capture::drawing_update(o),
        ] {
            assert_eq!((copy.texture_anim, copy.texture_entry), (None, o.te.clone()));
        }
    }

    #[test]
    fn a_worn_object_alone_can_be_derendered_and_a_relog_keeps_it_out() {
        use aurora_net::NetEvent;
        let (mut world, handle) = demo_world();
        let wolf = crate::demo::DEMO_LOUP;
        let hat = crate::demo::wolf_hat();
        let hat_update = {
            let o = world.objects.get(world.objects.index_of_uuid(&hat).expect("hat")).expect("hat");
            crate::build::replace::demo_update(o)
        };
        assert!(!world.derender(hat, entry(Kind::Object, true)));
        assert!(world.objects.index_of_uuid(&hat).is_none());
        assert!(world.objects.index_of_uuid(&wolf).is_some(), "its wearer stays");
        // after a relog the hat comes first, then its wearer
        world.derender.hidden.clear();
        let _ = world.apply(NetEvent::ObjectUpdates {
            handle,
            objects: vec![hat_update],
        });
        assert!(world.objects.index_of_uuid(&hat).is_none());
        world.underender(&[hat]);
        assert!(world.objects.index_of_uuid(&hat).is_some());
    }

    /// "Edit linked parts" then Derender (#3384): one child prim of our worn
    /// linkset goes, its root and the rest of the linkset stay.
    #[test]
    fn a_linked_part_alone_can_be_derendered_and_comes_back_linked() {
        use aurora_net::NetEvent;
        let (mut world, handle) = demo_world();
        for ev in crate::demo::worn::events() {
            let _ = world.apply(ev);
        }
        let key = |local_id| ObjKey { region: handle, local_id };
        let (root, child) = (key(crate::demo::worn::ROOT), key(crate::demo::worn::CHILD));
        let id_of = |w: &super::super::World, k: &ObjKey| w.objects.get(w.objects.index_of(k).expect("prim")).expect("prim").full_id;
        let child_id = id_of(&world, &child);
        let children = |w: &super::super::World| {
            w.objects
                .index_of(&root)
                .map(|i| w.objects.get(i).map_or(0, |o| w.objects.children_of(&o.key).len()))
        };
        assert_eq!(children(&world), Some(1));
        assert!(!world.derender(child_id, entry(Kind::Object, false)));
        assert!(world.objects.index_of(&child).is_none());
        assert_eq!(children(&world), Some(0), "the root stays, without the part");
        // the simulator sends the whole linkset again: the part stays out
        let resent = world.derender.hidden.values().filter_map(|h| h.update.clone()).collect::<Vec<_>>();
        assert_eq!(resent.len(), 1);
        let _ = world.apply(NetEvent::ObjectUpdates { handle, objects: resent });
        assert!(world.objects.index_of(&child).is_none());
        assert_eq!(children(&world), Some(0));
        world.underender(&[child_id]);
        assert_eq!(children(&world), Some(1), "back in its linkset");
    }

    #[test]
    fn an_attachment_that_came_before_its_derendered_wearer_goes_with_it() {
        use aurora_net::NetEvent;
        let (mut world, handle) = demo_world();
        let wolf = crate::demo::DEMO_LOUP;
        let hat = crate::demo::wolf_hat();
        let wolf_update =
            crate::build::replace::demo_update(world.objects.get(world.objects.index_of_uuid(&wolf).expect("wolf")).expect("wolf"));
        // listed (a relog with a permanent entry) while the hat is already here
        world.derender.add(wolf, entry(Kind::Resident, false));
        let key = world
            .objects
            .get(world.objects.index_of_uuid(&wolf).expect("wolf"))
            .expect("wolf")
            .key;
        world.objects.remove_idx(world.objects.index_of(&key).expect("wolf"));
        // (the hat stays an orphan until its wearer's update)
        let hat_update = {
            let mut u = wolf_update.clone();
            u.full_id = hat;
            u.local_id = 9100;
            u.parent_id = key.local_id;
            u.pcode = aurora_prim::params::LL_PCODE_VOLUME;
            u
        };
        let _ = world.apply(NetEvent::ObjectUpdates {
            handle,
            objects: vec![hat_update],
        });
        assert!(world.objects.index_of_uuid(&hat).is_some());
        let _ = world.apply(NetEvent::ObjectUpdates {
            handle,
            objects: vec![wolf_update],
        });
        assert!(world.objects.index_of_uuid(&wolf).is_none());
        assert!(world.objects.index_of_uuid(&hat).is_none());
    }

    #[test]
    fn a_teleport_clears_only_the_temporary_entries() {
        let mut list = Derender::default();
        let (temporary, permanent) = (Uuid::from_u128(5), Uuid::from_u128(6));
        list.add(temporary, entry(Kind::Object, false));
        list.add(permanent, entry(Kind::Object, true));
        list.hide(temporary, vec![(ObjKey { region: 1, local_id: 50 }, update(50, 5, 0), None)]);
        list.hide(permanent, vec![(ObjKey { region: 1, local_id: 60 }, update(60, 6, 0), None)]);
        let restore = list.clear_temporary();
        assert_eq!(restore.requests.get(&1), Some(&vec![50]));
        assert!(!list.contains(&temporary));
        assert!(list.contains(&permanent));
        assert_eq!(list.hidden_count(), 1);
        // a killed or left object is forgotten
        list.forget_key(&ObjKey { region: 1, local_id: 60 });
        assert_eq!(list.hidden_count(), 0);
    }
}

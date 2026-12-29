//! The saved objects shown on this visit, and those the region is asked for.
//!
//! The simulator names a saved object by its local id and CRC alone
//! (ObjectUpdateCached). What stands in the region is taken from the file
//! ([`RegionObjectCache::take`]): prims, trees and grass, a part once its root
//! is known. Avatars and what they wear are a cache miss: the region is asked
//! for them. What is taken stays marked as saved (`Known::saved`) until the
//! region sends it, and what it sends replaces it
//! ([`RegionObjectCache::sent`]).

use super::{CacheMiss, RegionObjectCache};
use crate::objects::{ObjectUpdate, compressed_ids, compressed_parent, parse_compressed};
use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};
use uuid::Uuid;

/// How long a saved child waits for the region to name its root before the
/// region is asked for the child itself.
const ROOT_WAIT: Duration = Duration::from_secs(5);

/// An object shown on this visit.
struct Known {
    id: Uuid,
    parent: u32,
    /// `ObjectUpdate::stands_in_region`.
    stands: bool,
    /// Read from the file, and not sent by the region since.
    saved: bool,
}

impl Known {
    fn is_root(&self) -> bool {
        self.stands && self.parent == 0
    }
}

#[derive(Default)]
pub(super) struct Visit {
    /// By local id.
    known: HashMap<u32, Known>,
    /// The local id of each of them.
    by_id: HashMap<Uuid, u32>,
    /// Saved children named before their root, by its local id, and since
    /// when.
    orphans: HashMap<u32, (Instant, Vec<ObjectUpdate>)>,
    /// Roots of parts with a page that the region has sent, by local id: the
    /// page waits for them too.
    awaited: HashSet<u32>,
    /// What was shown from the file before the region changed its CacheID
    /// (`RegionObjectCache::drop_shown`), for the next `overdue`.
    dropped: Taken,
    /// Objects sent under the CRC they were saved with, but not the same.
    differing: u32,
}

/// What the cache makes of the region's words.
#[derive(Default)]
pub struct Taken {
    /// Saved objects to show.
    pub objects: Vec<ObjectUpdate>,
    /// Local ids to ask the region for.
    pub ask: Vec<u32>,
    /// Of those, the ones the region names with another CRC than the saved
    /// one (`CacheMiss::Crc`). The others are a total miss.
    pub outdated: HashSet<u32>,
    /// Of those asked for, the ones whose saved object is not one to show.
    pub refused: usize,
    /// Local ids shown from the file under which the region has something
    /// else: they leave the scene before what it sends comes in.
    pub gone: Vec<u32>,
}

impl Visit {
    pub(super) fn forget(&mut self, local_id: u32) {
        if let Some(k) = self.known.remove(&local_id)
            && self.by_id.get(&k.id) == Some(&local_id)
        {
            self.by_id.remove(&k.id);
        }
    }

    fn note(&mut self, u: &ObjectUpdate, stands: bool, saved: bool) {
        self.forget(u.local_id);
        self.by_id.insert(u.full_id, u.local_id);
        let known = Known {
            id: u.full_id,
            parent: u.parent_id,
            stands,
            saved,
        };
        self.known.insert(u.local_id, known);
    }

    fn is_sent(&self, local_id: u32) -> bool {
        self.known.get(&local_id).is_some_and(|k| !k.saved)
    }

    /// Shows a saved object, and with a root the children that waited for it.
    fn show(&mut self, u: ObjectUpdate, taken: &mut Taken) {
        // the same object at two local ids: one of them is out of date
        if let Some(&at) = self.by_id.get(&u.full_id)
            && at != u.local_id
        {
            taken.refused += 1;
            taken.ask.push(u.local_id);
            if !self.is_sent(at) {
                taken.ask.push(at);
            }
            return;
        }
        if !self.is_sent(u.local_id) {
            self.note(&u, true, true);
            // a page waits for the region to send its object and the root
            if u.has_media() || self.awaited.contains(&u.local_id) {
                taken.ask.push(u.local_id);
                if u.parent_id != 0 && !self.is_sent(u.parent_id) {
                    taken.ask.push(u.parent_id);
                }
            }
        }
        let root = (u.parent_id == 0).then_some(u.local_id);
        taken.objects.push(u);
        if let Some(root) = root {
            self.adopt(root, taken);
        }
    }

    fn adopt(&mut self, root: u32, taken: &mut Taken) {
        for child in self.orphans.remove(&root).map_or_else(Vec::new, |(_, children)| children) {
            // (the region has sent it meanwhile)
            if !self.is_sent(child.local_id) {
                self.show(child, taken);
            }
        }
    }

    /// The region sends other bytes under the CRC of the saved ones. How often
    /// that happens, and with what, is not known: the first ones are logged.
    pub(super) fn differs(&mut self, local_id: u32, saved: &[u8], sent: &[u8]) {
        // (the position and the rotation of the compressed form)
        const PLACE: std::ops::Range<usize> = 40..64;
        let but_place = |d: &[u8]| [&d[..PLACE.start.min(d.len())], &d[PLACE.end.min(d.len())..]].concat();
        self.differing += 1;
        if self.differing <= 20 {
            let what = if but_place(saved) == but_place(sent) {
                "another place"
            } else {
                "other content"
            };
            log::info!("object cache: local id {local_id} has {what} under the CRC it was saved with");
        }
    }

    pub(super) fn killed(&mut self, local_id: u32) {
        self.forget(local_id);
        self.orphans.remove(&local_id);
        for (_, children) in self.orphans.values_mut() {
            children.retain(|c| c.local_id != local_id);
        }
    }
}

impl RegionObjectCache {
    /// Whether the region has sent this object itself on this visit.
    pub fn is_sent(&self, local_id: u32) -> bool {
        self.visit.is_sent(local_id)
    }

    /// The objects the region names by local id, CRC and flags. It may name
    /// a child before its root: the child waits for it, as it would in the
    /// scene.
    pub fn take(&mut self, named: impl IntoIterator<Item = (u32, u32, u32)>, me: Uuid, now: Instant) -> Taken {
        let mut taken = Taken::default();
        for (local_id, crc, update_flags) in named {
            let Some(u) = self.get(local_id, crc).and_then(|e| parse_compressed(&e.data, update_flags)) else {
                if self.miss(local_id, crc) == CacheMiss::Crc {
                    taken.outdated.insert(local_id);
                }
                taken.ask.push(local_id);
                continue;
            };
            if (u.local_id, u.crc) != (local_id, crc) || !u.stands_in_region(me) {
                taken.refused += 1;
                taken.ask.push(local_id);
            } else if u.parent_id == 0 || self.visit.known.get(&u.parent_id).is_some_and(Known::is_root) {
                self.visit.show(u, &mut taken);
            } else {
                let (_, children) = self.visit.orphans.entry(u.parent_id).or_insert_with(|| (now, Vec::new()));
                children.push(u);
            }
        }
        taken
    }

    /// An object the region sends itself, before it is shown: what it replaces
    /// of the file is `gone`. True when it stands in the region: only then is
    /// it saved.
    pub fn sent(&mut self, u: &ObjectUpdate, me: Uuid, taken: &mut Taken) -> bool {
        let stands = u.stands_in_region(me);
        // (its saved record, if its root came just before in the same message)
        taken.objects.retain(|o| o.local_id != u.local_id);
        if self.outdates_file(u) {
            self.drop_file(taken);
            taken.ask.retain(|&at| at != u.local_id);
        }
        let was = self.visit.known.get(&u.local_id);
        let another = was.is_some_and(|k| k.saved && k.id != u.full_id);
        let was_root = was.is_some_and(Known::is_root);
        if another {
            taken.gone.push(u.local_id);
            self.ask_sent_parts(&[u.local_id].into(), taken);
        }
        // the overrides of another object are not this one's
        if self
            .entries
            .get(&u.local_id)
            .is_some_and(|e| compressed_ids(&e.data).is_some_and(|(id, _)| id != u.full_id))
        {
            self.overrides.remove(&u.local_id);
        }
        if was_root && (another || !stands || u.parent_id != 0) {
            self.drop_children(u.local_id, taken);
        }
        if let Some(&elsewhere) = self.visit.by_id.get(&u.full_id)
            && elsewhere != u.local_id
        {
            if self.is_sent(elsewhere) {
                self.visit.forget(elsewhere);
            } else {
                self.drop_children(elsewhere, taken);
                self.drop_saved(elsewhere, taken);
                self.ask_sent_parts(&[elsewhere].into(), taken);
            }
        }
        self.visit.note(u, stands, false);
        if stands && u.parent_id == 0 {
            self.visit.adopt(u.local_id, taken);
        }
        // (a page waits for the root of its object too)
        if stands && u.parent_id != 0 && u.has_media() && !self.is_sent(u.parent_id) {
            self.visit.awaited.insert(u.parent_id);
            if self.visit.known.contains_key(&u.parent_id) {
                taken.ask.push(u.parent_id);
            }
        }
        if !stands {
            self.dirty |= self.entries.remove(&u.local_id).is_some();
            if let Some((_, children)) = self.visit.orphans.remove(&u.local_id) {
                taken.refused += children.len();
                taken.ask.extend(children.iter().map(|c| c.local_id));
            }
        }
        stands
    }

    /// The region has sent this object in a form that is not saved: what the
    /// file has of it is older, and is not shown again.
    pub fn forget_saved(&mut self, local_id: u32) {
        self.dirty |= self.entries.remove(&local_id).is_some();
    }

    /// Whether the file has another object, kind of object or parent under
    /// the very local id and CRC the region sends now: it is then out of
    /// date, since a region gives another CRC to an object it changes. A place
    /// that differs says less: OpenSim reads the one of a physical object as
    /// it sends it, whatever its CRC. Any other difference is only logged
    /// (`put`).
    fn outdates_file(&self, u: &ObjectUpdate) -> bool {
        const PCODE: usize = 20;
        !self.is_sent(u.local_id)
            && self.get(u.local_id, u.crc).is_some_and(|e| {
                compressed_ids(&e.data) != Some((u.full_id, u.local_id))
                    || e.data.get(PCODE) != Some(&u.pcode)
                    || compressed_parent(&e.data) != Some(u.parent_id)
            })
    }

    /// The file is out of date: all that was shown from it leaves the scene
    /// and is asked for.
    fn drop_file(&mut self, taken: &mut Taken) {
        log::warn!(
            "object cache: the file of the region ({} objects) is out of date, dropped",
            self.entries.len()
        );
        self.hide_file(taken);
        // (what the region has sent since stays)
        let visit = &self.visit;
        self.entries.retain(|&at, _| visit.is_sent(at));
        self.overrides.retain(|&at, _| visit.is_sent(at));
        self.dirty = true;
    }

    /// All that was shown from the file, and the parts that wait for their
    /// root.
    fn hide_file(&mut self, taken: &mut Taken) {
        let shown: HashSet<u32> = self.visit.known.iter().filter(|(_, k)| k.saved).map(|(&at, _)| at).collect();
        for &local_id in &shown {
            self.drop_saved(local_id, taken);
        }
        self.ask_sent_parts(&shown, taken);
        let waiting = self.visit.orphans.drain().flat_map(|(_, (_, children))| children);
        taken.ask.extend(waiting.map(|c| c.local_id));
    }

    /// The region has another CacheID: what this visit shows from the file
    /// goes too, with the next `overdue`.
    pub(super) fn drop_shown(&mut self) {
        let mut dropped = std::mem::take(&mut self.visit.dropped);
        self.hide_file(&mut dropped);
        self.visit.dropped = dropped;
    }

    fn drop_saved(&mut self, local_id: u32, taken: &mut Taken) {
        self.visit.forget(local_id);
        taken.objects.retain(|o| o.local_id != local_id);
        self.dirty |= self.entries.remove(&local_id).is_some();
        self.overrides.remove(&local_id);
        taken.gone.push(local_id);
        taken.ask.push(local_id);
    }

    /// What the region has sent under these saved objects leaves the scene
    /// with them, or gets up: the region is asked for it again.
    fn ask_sent_parts(&self, gone: &HashSet<u32>, taken: &mut Taken) {
        let known = self.visit.known.iter();
        taken
            .ask
            .extend(known.filter(|(_, k)| !k.saved && gone.contains(&k.parent)).map(|(&at, _)| at));
    }

    /// The parts shown from the file under a root that another object replaces
    /// or that is one no more.
    fn drop_children(&mut self, root: u32, taken: &mut Taken) {
        let known = self.visit.known.iter();
        let children: Vec<u32> = known.filter(|(_, k)| k.saved && k.parent == root).map(|(&at, _)| at).collect();
        for local_id in children {
            self.drop_saved(local_id, taken);
        }
    }

    /// Children whose root did not come in time, and what another CacheID has
    /// dropped: the region is asked for them.
    pub fn overdue(&mut self, now: Instant) -> Taken {
        let mut taken = std::mem::take(&mut self.visit.dropped);
        let Visit { known, orphans, .. } = &mut self.visit;
        orphans.retain(|_, (since, children)| {
            let waits = now.duration_since(*since) < ROOT_WAIT;
            if !waits {
                let unsent = children
                    .iter()
                    .map(|c| c.local_id)
                    .filter(|at| known.get(at).is_none_or(|k| k.saved));
                taken.ask.extend(unsent);
            }
            waits
        });
        taken
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::objects::encode_compressed;
    use aurora_prim::params::{LL_PCODE_LEGACY_AVATAR, LL_PCODE_VOLUME};
    use std::path::Path;

    const ME: Uuid = Uuid::from_u128(1000);

    /// A prim as the region sends it. Its CRC is 7.
    fn prim(local_id: u32, id: u128, parent_id: u32) -> ObjectUpdate {
        let mut u = parse_compressed(&[0; 200], 0).expect("a prim with nothing on it");
        (u.local_id, u.crc, u.parent_id, u.pcode) = (local_id, 7, parent_id, LL_PCODE_VOLUME);
        u.full_id = Uuid::from_u128(id);
        u
    }

    fn worn(mut u: ObjectUpdate, state: u8) -> ObjectUpdate {
        u.state = state;
        u
    }

    fn avatar(local_id: u32, id: Uuid) -> ObjectUpdate {
        let mut u = prim(local_id, id.as_u128(), 0);
        u.pcode = LL_PCODE_LEGACY_AVATAR;
        u
    }

    /// A cache just read from a file with these objects in it.
    fn file(objects: &[ObjectUpdate]) -> RegionObjectCache {
        let mut c = RegionObjectCache::empty(Path::new("none"), Uuid::new_v4());
        for u in objects {
            c.put(u.local_id, u.crc, 0, &encode_compressed(u));
        }
        c.snapshot();
        c
    }

    /// Shown, asked for, gone.
    type Said = (Vec<u32>, Vec<u32>, Vec<u32>);

    fn said(taken: Taken) -> Said {
        let mut said = (taken.objects.iter().map(|u| u.local_id).collect(), taken.ask, taken.gone);
        said.1.sort_unstable();
        said.2.sort_unstable();
        said
    }

    fn name(c: &mut RegionObjectCache, named: &[u32]) -> Said {
        said(c.take(named.iter().map(|&at| (at, 7, 0)), ME, Instant::now()))
    }

    fn send(c: &mut RegionObjectCache, u: &ObjectUpdate) -> Said {
        let mut taken = Taken::default();
        if c.sent(u, ME, &mut taken) {
            c.put(u.local_id, u.crc, 0, &encode_compressed(u));
        }
        said(taken)
    }

    const NOTHING: Said = (Vec::new(), Vec::new(), Vec::new());

    #[test]
    fn a_saved_avatar_or_worn_object_is_a_miss() {
        let mut item = prim(5, 5, 0);
        item.name_values = format!("AttachItemID STRING RW SV {ME}");
        let mut c = file(&[
            avatar(1, ME),
            worn(prim(2, 2, 1), 0x32),
            avatar(3, Uuid::from_u128(3)),
            prim(4, ME.as_u128(), 0),
            item,
            prim(6, 6, 0),
        ]);
        assert_eq!(name(&mut c, &[1, 2, 3, 4, 5, 6]), (vec![6], vec![1, 2, 3, 4, 5], vec![]));
    }

    /// The record itself has to be the one named.
    #[test]
    fn a_record_of_another_local_id_or_crc_is_a_miss() {
        let mut c = file(&[prim(3, 3, 0)]);
        let (moved, mut old) = (prim(9, 1, 0), prim(2, 2, 0));
        old.crc = 6;
        c.put(1, 7, 0, &encode_compressed(&moved));
        c.put(2, 7, 0, &encode_compressed(&old));
        assert_eq!(name(&mut c, &[1, 2, 3]), (vec![3], vec![1, 2], vec![]));
    }

    #[test]
    fn a_saved_child_waits_for_its_root() {
        let mut c = file(&[prim(10, 10, 0), prim(11, 11, 10), prim(12, 12, 10), prim(21, 21, 20)]);
        // the children first, over two messages and in one
        assert_eq!(name(&mut c, &[11]), NOTHING);
        assert_eq!(name(&mut c, &[12, 10]), (vec![10, 11, 12], vec![], vec![]));
        assert_eq!(name(&mut c, &[11]).0, [11], "a root known already");
        // a root that is not saved, and comes from the region
        assert_eq!(name(&mut c, &[20, 21]), (vec![], vec![20], vec![]));
        assert_eq!(send(&mut c, &prim(20, 20, 0)), (vec![21], vec![], vec![]));
        // a child the region sends while it waits is not shown as it was
        let mut c = file(&[prim(10, 10, 0), prim(11, 11, 10)]);
        assert_eq!(name(&mut c, &[11]), NOTHING);
        send(&mut c, &prim(11, 11, 10));
        assert_eq!(name(&mut c, &[10]), (vec![10], vec![], vec![]));
    }

    /// A part the region sends right after its root, in the same message, is
    /// not followed by its saved record that waited for the root.
    #[test]
    fn a_part_sent_with_its_root_is_not_shown_as_it_was() {
        let mut c = file(&[prim(10, 10, 0), prim(11, 11, 10), prim(12, 12, 10)]);
        assert_eq!(name(&mut c, &[11, 12]), NOTHING);
        let mut part = prim(11, 11, 10);
        part.crc = 8;
        let mut taken = Taken::default();
        for u in [prim(10, 10, 0), part] {
            c.sent(&u, ME, &mut taken);
        }
        assert_eq!(said(taken), (vec![12], vec![], vec![]));
        assert!(c.is_sent(11) && !c.is_sent(12));
    }

    #[test]
    fn a_part_that_is_killed_does_not_come_back_with_its_root() {
        let mut c = file(&[prim(10, 10, 0), prim(11, 11, 10), prim(12, 12, 10)]);
        assert_eq!(name(&mut c, &[11, 12]), NOTHING);
        c.kill(&[11]);
        assert_eq!(name(&mut c, &[10]), (vec![10, 12], vec![], vec![]));
    }

    /// The CacheID changes during the visit: what was shown from the file
    /// leaves and is asked for, once; what the region has sent stays.
    #[test]
    fn another_cache_id_drops_what_was_shown() {
        let mut c = file(&[prim(1, 1, 0), prim(2, 2, 0), prim(31, 31, 30)]);
        assert_eq!(name(&mut c, &[1, 2, 31]).0, [1, 2]);
        send(&mut c, &prim(2, 2, 0));
        assert!(c.keep_for(Uuid::from_u128(5)));
        assert_eq!(said(c.overdue(Instant::now())), (vec![], vec![1, 31], vec![1]));
        assert!(c.is_empty() && c.is_sent(2));
        assert_eq!(said(c.overdue(Instant::now())), NOTHING);
        assert_eq!(send(&mut c, &prim(30, 30, 0)), NOTHING, "no part waits for it");
    }

    /// A part the region has sent leaves the scene with the saved root it is
    /// under: it is asked for again, whatever made the root go.
    #[test]
    fn a_part_sent_under_a_root_that_goes_is_asked_for() {
        let shown = || {
            let mut c = file(&[prim(10, 10, 0), prim(11, 11, 10), prim(12, 12, 10)]);
            assert_eq!(name(&mut c, &[10, 11, 12]).0, [10, 11, 12]);
            assert_eq!(send(&mut c, &prim(12, 12, 10)), NOTHING);
            c
        };
        // another CacheID
        let mut c = shown();
        assert!(c.keep_for(Uuid::from_u128(5)));
        assert_eq!(said(c.overdue(Instant::now())), (vec![], vec![10, 11, 12], vec![10, 11]));
        // another object at its local id
        let mut other = prim(10, 99, 0);
        other.crc = 8;
        assert_eq!(send(&mut shown(), &other), (vec![], vec![11, 12], vec![10, 11]));
        // the root itself at another local id
        let mut moved = prim(20, 10, 0);
        moved.crc = 8;
        assert_eq!(send(&mut shown(), &moved), (vec![], vec![10, 11, 12], vec![10, 11]));
    }

    /// The page of a part the region has sent waits for its root too, whichever
    /// is known first.
    #[test]
    fn the_root_of_a_page_is_asked_for() {
        let mut page = prim(11, 11, 10);
        page.media_url = "x-mv:0000000001/00000000-0000-0000-0000-000000000000".into();
        page.crc = 8;
        for root_first in [true, false] {
            let mut c = file(&[prim(10, 10, 0), prim(11, 11, 10)]);
            if root_first {
                assert_eq!(name(&mut c, &[10]), (vec![10], vec![], vec![]));
                assert_eq!(send(&mut c, &page), (vec![], vec![10], vec![]));
            } else {
                assert_eq!(send(&mut c, &page), NOTHING);
                assert_eq!(name(&mut c, &[10]), (vec![10], vec![10], vec![]));
            }
            send(&mut c, &prim(10, 10, 0));
            assert_eq!(send(&mut c, &page), NOTHING);
        }
    }

    /// A saved part is shown under a root that stands in the region; under
    /// anything else the region is asked for it.
    #[test]
    fn a_saved_child_needs_a_root_that_stands_in_the_region() {
        let start = Instant::now();
        let objects = [
            prim(10, 10, 0),
            prim(11, 11, 10),
            prim(31, 31, 30),
            prim(41, 41, 40),
            prim(51, 51, 11),
        ];
        // the region sends them before the parts are named, or after
        for sent_first in [true, false] {
            let mut c = file(&objects);
            let live = [avatar(30, Uuid::from_u128(30)), worn(prim(40, 40, 30), 0x32)];
            let mut asked = Vec::new();
            let send_all = |c: &mut RegionObjectCache, asked: &mut Vec<u32>| {
                for u in &live {
                    asked.extend(send(c, u).1);
                }
            };
            if sent_first {
                send_all(&mut c, &mut asked);
            }
            assert_eq!(name(&mut c, &[10, 11, 31, 41, 51]), (vec![10, 11], vec![], vec![]));
            if !sent_first {
                send_all(&mut c, &mut asked);
                assert_eq!(asked, [31, 41], "their root is none");
            }
            assert!(c.overdue(start).ask.is_empty());
            asked.extend(c.overdue(Instant::now() + ROOT_WAIT).ask);
            asked.sort_unstable();
            assert_eq!(asked, [31, 41, 51]);
            assert!(c.overdue(Instant::now() + ROOT_WAIT * 2).ask.is_empty(), "asked once");
        }
        // a root that is put on takes no saved part along
        let mut c = file(&objects);
        assert_eq!(name(&mut c, &[10, 11]).0, [10, 11]);
        let mut put_on = worn(prim(10, 10, 30), 0x20);
        put_on.crc = 8;
        assert_eq!(send(&mut c, &put_on), (vec![], vec![11], vec![11]));
    }

    /// The region sends an object the file had elsewhere, or as another one:
    /// what was shown leaves first, with its parts.
    #[test]
    fn what_the_region_sends_replaces_what_was_shown() {
        // object 1 is shown at 100 with a part; the region has it at 200
        let mut c = file(&[prim(100, 1, 0), prim(101, 3, 100), prim(300, 4, 0)]);
        assert_eq!(name(&mut c, &[100, 101, 300]).0, [100, 101, 300]);
        assert_eq!(send(&mut c, &prim(200, 1, 0)), (vec![], vec![100, 101], vec![100, 101]));
        assert_eq!(name(&mut c, &[300, 200]), (vec![300, 200], vec![], vec![]));
        // the overrides saved for another object are not replayed on it
        let mut c = file(&[prim(100, 1, 0), prim(300, 4, 0)]);
        for at in [100, 300] {
            c.set_gltf_override(at, Some(b"x"));
        }
        let mut replaced = prim(100, 9, 0);
        replaced.crc = 8;
        send(&mut c, &replaced);
        send(&mut c, &prim(300, 4, 0));
        assert_eq!((c.gltf_override(100), c.gltf_override(300)), (None, Some(&b"x"[..])));
        // the other way round: it is there already when the file says 100
        let mut c = file(&[prim(100, 1, 0)]);
        send(&mut c, &prim(200, 1, 0));
        assert_eq!(name(&mut c, &[100]), (vec![], vec![100], vec![]));
        // twice in the file: the region is asked for both
        let mut c = file(&[prim(100, 1, 0), prim(200, 1, 0)]);
        assert_eq!(name(&mut c, &[100, 200]), (vec![100], vec![100, 200], vec![]));
    }

    /// Another object under the same local id and CRC: the whole file goes,
    /// what was shown from it too, and what the region sent itself stays.
    #[test]
    fn a_file_out_of_date_is_dropped() {
        let saved = [prim(1, 1, 0), prim(2, 2, 0), prim(3, 3, 0), prim(31, 31, 30)];
        let truths: [fn(&mut ObjectUpdate); 3] = [
            |u| u.full_id = Uuid::from_u128(9),
            |u| u.pcode = LL_PCODE_LEGACY_AVATAR,
            |u| u.parent_id = 3,
        ];
        for truth in truths {
            let mut c = file(&saved);
            send(&mut c, &prim(3, 3, 0));
            assert_eq!(name(&mut c, &[1, 2, 31]).0, [1, 2]);
            let mut sent = prim(1, 1, 0);
            truth(&mut sent);
            assert_eq!(send(&mut c, &sent), (vec![], vec![2, 31], vec![1, 2]));
            assert!(c.get(2, 7).is_none() && c.get(3, 7).is_some() && c.snapshot().is_some());
        }
        // a new CRC, or another place: the file stays
        let mut c = file(&saved);
        let mut changed = prim(1, 1, 3);
        changed.crc = 8;
        assert_eq!(send(&mut c, &changed), NOTHING);
        let mut moved = prim(2, 2, 0);
        moved.position.x = 3.0;
        assert_eq!(send(&mut c, &moved), NOTHING);
        assert_eq!(c.len(), 4);
    }

    #[test]
    fn a_saved_object_is_marked_until_the_region_sends_it() {
        let mut page = prim(1, 1, 0);
        page.media_url = "x-mv:0000000001/00000000-0000-0000-0000-000000000000".into();
        let mut part = page.clone();
        (part.local_id, part.full_id, part.parent_id) = (3, Uuid::from_u128(3), 2);
        let mut c = file(&[page.clone(), prim(2, 2, 0), part]);
        assert_eq!(name(&mut c, &[1]), (vec![1], vec![1], vec![]), "a page is asked for");
        assert_eq!(name(&mut c, &[2, 3]), (vec![2, 3], vec![2, 3], vec![]), "and its root");
        assert!(!c.is_sent(1) && !c.is_sent(2));
        assert_eq!(send(&mut c, &page), NOTHING);
        assert!(c.is_sent(1));
        assert_eq!(name(&mut c, &[1]), (vec![1], vec![], vec![]));
        c.kill(&[1]);
        assert!(!c.is_sent(1));
    }

    /// The record of an object that the region has since sent in full does not
    /// come back.
    #[test]
    fn a_saved_record_does_not_outlive_an_object_sent_in_full() {
        let mut c = file(&[prim(1, 1, 0), prim(2, 2, 0)]);
        assert_eq!(name(&mut c, &[1, 2]).0, [1, 2]);
        let mut elsewhere = prim(1, 1, 0);
        elsewhere.position.x = 50.0;
        assert!(c.sent(&elsewhere, ME, &mut Taken::default()));
        c.forget_saved(1);
        assert_eq!(name(&mut c, &[1, 2]), (vec![2], vec![1], vec![]), "a miss");
        assert!(c.is_sent(1) && c.snapshot().is_some());
    }

    #[test]
    fn what_does_not_stand_in_the_region_is_not_saved() {
        let mut c = file(&[prim(7, 7, 0)]);
        let mut put_on = worn(prim(7, 7, 1), 0x20);
        put_on.crc = 8;
        send(&mut c, &put_on);
        assert!(c.is_empty() && c.snapshot().is_some());
    }
}

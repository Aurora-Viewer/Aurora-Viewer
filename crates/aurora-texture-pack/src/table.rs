//! Which record answers for each texture, in memory.

use crate::Id;
use crate::index::{Entry, Item};
use crate::segment::Sheet;
use std::collections::hash_map::{Entry as Slot, HashMap};
use std::hash::{BuildHasher, Hasher, RandomState};
use std::sync::Arc;

/// A record: the sheet that holds it, and its place there.
pub type Spot = (Arc<Sheet>, u32);

fn entry((sheet, at): &Spot) -> Entry<'_> {
    Entry::at(&sheet.entries, *at)
}

/// Of two records of a texture the greater one is kept: the finer, then the
/// newer, then the copy, or the one on the disk of what was in memory. All
/// viewers choose the same, in whatever order they meet them.
fn rank(spot: &Spot) -> (u32, u64, Option<u64>, u64) {
    let e = entry(spot);
    (e.grade(), e.stamp(), spot.0.segment().map(|s| s.name), e.place())
}

/// The best record of each texture, and the textures forgotten.
#[derive(Default)]
pub struct Table {
    records: HashMap<Id, Spot, IdHash>,
    /// Records that a finer but older one beats. The segments are read in no
    /// order: what says that the finer one is forgotten may come last, and these
    /// are not. (One that is older as well is forgotten with it.)
    beaten: HashMap<Id, Vec<Spot>>,
    /// Their records with this stamp or an older one are over.
    forgotten: HashMap<Id, u64>,
}

impl Table {
    pub fn reserve(&mut self, records: usize) {
        self.records.reserve(records);
    }

    pub fn len(&self) -> usize {
        self.records.len()
    }

    pub fn add(&mut self, sheet: &Arc<Sheet>, at: u32, item: Item) {
        let e = match item {
            Item::Record(e) => e,
            Item::Forgotten { id, stamp } => return self.forget(&id, stamp),
        };
        if self.is_over(&e) {
            return;
        }
        let mut spot = (sheet.clone(), at);
        match self.records.entry(e.id()) {
            Slot::Vacant(slot) => {
                slot.insert(spot);
            }
            Slot::Occupied(mut slot) => {
                let best = slot.get_mut();
                if rank(best) < rank(&spot) {
                    std::mem::swap(best, &mut spot);
                }
                if entry(&spot).stamp() > entry(best).stamp() {
                    self.beaten.entry(e.id()).or_default().push(spot);
                }
            }
        }
    }

    pub fn forget(&mut self, id: &Id, stamp: u64) {
        let last = self.forgotten.entry(*id).or_default();
        *last = stamp.max(*last);
        if self.best(id).is_some_and(|e| e.stamp() <= stamp) {
            self.drop_best(id);
        }
    }

    /// Takes out a record of a sheet that leaves. (An older and coarser one that
    /// another segment may have is found again at the next start.)
    pub fn remove(&mut self, sheet: &Arc<Sheet>, at: u32, item: Item) {
        let Item::Record(e) = item else { return };
        if let Some(beaten) = self.beaten.get_mut(&e.id()) {
            beaten.retain(|(s, a)| *a != at || !Arc::ptr_eq(s, sheet));
        }
        if self.is_best(&e.id(), sheet, at) {
            self.drop_best(&e.id());
        }
    }

    /// The best of those it beat takes its place.
    fn drop_best(&mut self, id: &Id) {
        self.records.remove(id);
        for spot in self.beaten.remove(id).unwrap_or_default() {
            self.add(&spot.0, spot.1, Item::Record(entry(&spot)));
        }
    }

    pub fn get(&self, id: &Id) -> Option<&Spot> {
        self.records.get(id)
    }

    /// The same, with those just given, which are not here yet.
    pub fn get_with<'a>(&'a self, id: &Id, given: Option<&'a Table>) -> Option<&'a Spot> {
        let here = self.get(id);
        match given {
            None => here,
            Some(given) => here.into_iter().chain(given.get(id)).max_by_key(|spot| rank(spot)),
        }
    }

    /// The last stamp of the records of this texture that are over, if any are.
    pub fn forgotten(&self, id: &Id) -> Option<u64> {
        self.forgotten.get(id).copied()
    }

    /// Whether it is among the records that were forgotten.
    pub fn is_over(&self, e: &Entry) -> bool {
        // (most of the time none was, and nothing has to be looked for)
        !self.forgotten.is_empty() && self.forgotten.get(&e.id()).is_some_and(|&stamp| e.stamp() <= stamp)
    }

    pub fn best(&self, id: &Id) -> Option<Entry<'_>> {
        self.get(id).map(entry)
    }

    pub fn is_best(&self, id: &Id, sheet: &Arc<Sheet>, at: u32) -> bool {
        self.get(id).is_some_and(|(s, a)| *a == at && Arc::ptr_eq(s, sheet))
    }

    /// Whether a new record of this grade would answer for the texture.
    pub fn wants(&self, id: &Id, grade: u32, given: Option<&Table>) -> bool {
        self.get_with(id, given).is_none_or(|spot| entry(spot).grade() < grade)
    }

    /// Whether what waits in memory is still worth writing: it answers for its
    /// texture, or it is a copy of the very record that does.
    pub fn needs(&self, sheet: &Arc<Sheet>) -> bool {
        let e = Entry::at(&sheet.entries, 0);
        let there = self.best(&e.id()).map(|b| (b.grade(), b.stamp()));
        there == Some((e.grade(), e.stamp()))
    }

    pub fn clear(&mut self) {
        self.records.clear();
        self.beaten.clear();
    }

    #[cfg(test)]
    pub fn ids(&self) -> Vec<Id> {
        self.records.keys().copied().collect()
    }
}

/// Two multiplications under a key of this run: others can choose ids, not
/// where they fall. SipHash, the usual one, takes six times as long, which
/// counts for thousands of questions in a frame.
#[derive(Clone)]
struct IdHash(u64, u64);

impl Default for IdHash {
    fn default() -> IdHash {
        let random = || RandomState::new().build_hasher().finish();
        IdHash(random() | 1, random())
    }
}

impl BuildHasher for IdHash {
    type Hasher = IdHasher;

    fn build_hasher(&self) -> IdHasher {
        IdHasher { key: self.0, at: self.1 }
    }
}

struct IdHasher {
    key: u64,
    at: u64,
}

impl Hasher for IdHasher {
    fn write(&mut self, bytes: &[u8]) {
        for part in bytes.chunks(8) {
            let mut word = [0; 8];
            word[..part.len()].copy_from_slice(part);
            let product = u128::from(self.at ^ u64::from_le_bytes(word)) * u128::from(self.key);
            self.at = product as u64 ^ (product >> 64) as u64;
        }
    }

    /// The length, which comes before the bytes: ids all have the same.
    fn write_usize(&mut self, _: usize) {}

    fn finish(&self) -> u64 {
        self.at
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::disk::{Disk, Way};
    use crate::index::{self, Record};
    use crate::seal::{Key, Seal};
    use crate::segment::{Segment, Source};
    use crate::tests::{KEY, Rng, Toy};

    /// What a sheet says of a texture: a record of some grade, or that it is
    /// forgotten.
    struct Said {
        sheet: Arc<Sheet>,
        id: Id,
        stamp: u64,
        grade: Option<u32>,
    }

    /// The segments are read side by side, and those of other viewers when the
    /// folder is looked at: whatever comes first, the finest record that is not
    /// forgotten answers.
    #[test]
    fn the_order_of_reading_does_not_matter() {
        let key: Arc<dyn Key> = Toy(KEY).key(&[0; 16]).expect("a key").into();
        // (nothing is read from the data here: any file will do)
        let data = std::env::current_exe().expect("a test has a file");
        let segment = |name| {
            let data = Disk::open(&data, Way::Read, false).expect("it is there");
            let old = false.into();
            Arc::new(Segment { name, data, old })
        };
        let segments = [segment(1), segment(2), segment(3)];
        let mut rng = Rng(5);
        let mut second = 0;
        for turn in 0..3000 {
            let mut said: Vec<Said> = (0..1 + rng.below(7) as u64)
                .map(|page: u64| {
                    let (id, stamp) = ([rng.below(2) as u8; 16], 1 + rng.below(6) as u64);
                    let grade = (rng.below(3) > 0).then(|| 1 + rng.below(3) as u32);
                    let mut bytes = Vec::new();
                    match grade {
                        None => index::add_forgotten(&mut bytes, &id, stamp),
                        Some(grade) => index::add_record(
                            &mut bytes,
                            &Record {
                                id: &id,
                                stamp,
                                place: page * index::STEP as u64,
                                grade,
                                kind: 0,
                                sizes: &[],
                                tags: Some(&[]),
                                meta: &[],
                            },
                        ),
                    }
                    let source = Source::Disk(segments[rng.below(3)].clone(), key.clone());
                    let sheet = Arc::new(Sheet {
                        entries: bytes,
                        stamp,
                        source,
                    });
                    Said { sheet, id, stamp, grade }
                })
                .collect();
            // the plain rule, for the sheets that `there` keeps
            let right = |said: &[Said], id: Id, there: &dyn Fn(&Said) -> bool| {
                let of = || said.iter().filter(move |s| s.id == id);
                let over = of().filter(|s| s.grade.is_none()).map(|s| s.stamp).max().unwrap_or(0);
                let valid = of().filter(|s| s.grade.is_some() && s.stamp > over && there(s));
                valid.map(|s| rank(&(s.sheet.clone(), 0))).max()
            };
            for _ in 0..4 {
                for i in (1..said.len()).rev() {
                    said.swap(i, rng.below(i + 1));
                }
                let mut table = Table::default();
                let act = |table: &mut Table, act: fn(&mut Table, &Arc<Sheet>, u32, Item), s: &Said| {
                    index::items(&s.sheet.entries).for_each(|(at, item)| act(table, &s.sheet, at, item));
                };
                said.iter().for_each(|s| act(&mut table, Table::add, s));
                let best = |table: &Table, id| table.get(&id).map(rank);
                let before = [[0; 16], [1; 16]].map(|id| {
                    assert_eq!(best(&table, id), right(&said, id, &|_| true), "turn {turn}");
                    best(&table, id)
                });
                // a segment leaves: another record answers, if it is right
                let gone = Some(1 + rng.below(3) as u64);
                let stays = |s: &Said| s.sheet.segment().map(|s| s.name) != gone;
                said.iter().filter(|s| !stays(s)).for_each(|s| act(&mut table, Table::remove, s));
                for (id, before) in [[0; 16], [1; 16]].into_iter().zip(before) {
                    let now = best(&table, id);
                    if before.is_none_or(|b| b.2 != gone) {
                        assert_eq!(now, before, "turn {turn}");
                    } else if now.is_some() {
                        assert!(now <= right(&said, id, &stays), "turn {turn}");
                        second += 1;
                    }
                }
            }
        }
        assert!(second > 100, "{second}: too few went that far");
    }
}

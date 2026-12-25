//! Records just given, on their way to the queue and the table.
//!
//! Whoever gives a record leaves it here: it takes no lock that another thread
//! may keep. The pack's own thread takes in what is here some dozens of times a
//! second, and meanwhile it is found like the rest. So the viewer's workers never
//! have in hand what a frame needs: they are below normal, and on a busy PC one
//! may lose its processor at any moment, for seconds (`priority`).
//!
//! Nobody ever waits here. A place is one thread's alone from the moment it is
//! taken until its record is whole; then those who have the table look at it, and
//! only who has it to change it empties it. So the lock of a place, there for the
//! compiler, is always free, and a thread that is stopped keeps no more than the
//! place it was filling.

use crate::Id;
use crate::index::Item;
use crate::locks::sound;
use crate::queue::Waiting;
use crate::table::Table;
use std::sync::RwLock;
use std::sync::atomic::AtomicU64;
use std::sync::atomic::Ordering::{Acquire, Relaxed, Release, SeqCst};

/// Of 64 places each. A disk may keep the pack's thread for seconds, and twenty
/// workers make some hundreds of textures in one.
const WORDS: usize = 64;

pub struct Inbox {
    places: Box<[RwLock<Option<Waiting>>]>,
    /// A bit for each of those that some thread fills, or that hold a record.
    taken: [AtomicU64; WORDS],
    /// Those that hold a record: none, most of the time.
    full: [AtomicU64; WORDS],
}

impl Default for Inbox {
    fn default() -> Inbox {
        Inbox {
            places: (0..64 * WORDS).map(|_| RwLock::default()).collect(),
            taken: [const { AtomicU64::new(0) }; WORDS],
            full: [const { AtomicU64::new(0) }; WORDS],
        }
    }
}

impl Inbox {
    pub fn is_empty(&self) -> bool {
        self.words().next().is_none()
    }

    /// The words that hold something. (SeqCst: see `Inner::sleep`.)
    pub fn words(&self) -> impl Iterator<Item = usize> {
        (0..WORDS).filter(|&word| self.full[word].load(SeqCst) != 0)
    }

    /// False: there is no place left.
    pub fn push(&self, record: Waiting) -> bool {
        // (the lowest bit that is not set)
        let one_more = |taken: u64| (taken != u64::MAX).then(|| taken | (taken + 1));
        for (word, taken) in self.taken.iter().enumerate() {
            if let Ok(before) = taken.try_update(Acquire, Relaxed, one_more) {
                let bit = before.trailing_ones() as usize;
                *sound(self.places[64 * word + bit].write()) = Some(record);
                self.full[word].fetch_or(1 << bit, SeqCst);
                return true;
            }
        }
        false
    }

    /// The best record here of each of these textures, for who looks in `table`
    /// and wants to know what is not in it yet. None: there is nothing, as usual.
    pub fn best(&self, ids: &[Id], table: &Table) -> Option<Table> {
        let mut best = None;
        for word in self.words() {
            for place in places(word, self.full[word].load(Acquire)) {
                if let Some(record) = &*sound(self.places[place].read()) {
                    let e = record.entry();
                    // (of many textures, those that were not asked for do no harm)
                    let asked = ids.len() > 1 || ids.first() == Some(&e.id());
                    if asked && !table.is_over(&e) {
                        best.get_or_insert_with(Table::default).add(&record.sheet, 0, Item::Record(e));
                    }
                }
            }
        }
        best
    }

    /// Takes those of a word, to be put in the table before anybody else looks at
    /// it.
    pub fn take(&self, word: usize, _: &mut Table) -> Vec<Waiting> {
        let full = self.full[word].swap(0, Acquire);
        let records = places(word, full)
            .filter_map(|place| sound(self.places[place].write()).take())
            .collect();
        self.taken[word].fetch_and(!full, Release);
        records
    }
}

fn places(word: usize, bits: u64) -> impl Iterator<Item = usize> {
    (0..64).filter(move |bit| bits >> bit & 1 != 0).map(move |bit| 64 * word + bit)
}

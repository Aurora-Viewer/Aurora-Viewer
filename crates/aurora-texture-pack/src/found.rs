//! What is known of a texture, from memory, and how its bytes are read.

use crate::Id;
use crate::index::{self, Entry};
use crate::locks::Held;
use crate::pack::Inner;
use crate::pages::{PAGE, Pages};
use crate::queue;
use crate::seal::{Key, Place};
use crate::segment::{Segment, Sheet, Source};
use crate::silence::Missed;
use crate::table::Table;
use std::ops::{Bound, Deref, Range, RangeBounds};
use std::sync::atomic::Ordering::{Acquire, Relaxed};
use std::sync::{Arc, RwLockReadGuard};

/// What is known of a texture, from memory alone.
#[derive(Clone)]
pub enum Answer {
    /// The index is still being read, for two seconds at most, or is being
    /// changed this very moment: ask again at the next frame.
    Unknown,
    /// It is not there.
    Absent,
    Here(Found),
}

impl Answer {
    /// The record, if there is one and it is known.
    pub(crate) fn found(self) -> Option<Found> {
        match self {
            Answer::Here(found) => Some(found),
            _ => None,
        }
    }
}

/// Answers for each of `ids`, in order. `table`: None when it could not be had
/// without waiting.
pub fn answers<'a>(
    pack: &'a Arc<Inner>,
    table: Option<Held<RwLockReadGuard<'a, Table>>>,
    ids: &'a [Id],
) -> impl Iterator<Item = Answer> + use<'a> {
    let mut missed = false;
    let given = table.as_ref().and_then(|table| pack.inbox.best(ids, table));
    // (with the table in hand: nothing was put there since)
    let known = pack.whole.load(Acquire) || pack.late();
    ids.iter().enumerate().map(move |(i, id)| {
        let Some(table) = &table else { return Answer::Unknown };
        let answer = match table.get_with(id, given.as_ref()) {
            Some((sheet, at)) => Answer::Here(Found {
                pack: pack.clone(),
                sheet: sheet.clone(),
                at: *at,
            }),
            None if known => {
                missed = true;
                Answer::Absent
            }
            None => Answer::Unknown,
        };
        // only said, not woken for: the writer sees it when it next wakes, for
        // the texture that is missing if not before
        if missed && i + 1 == ids.len() {
            pack.missed.store(true, Relaxed);
        }
        answer
    })
}

/// A record of the pack. It stays readable as long as this lives, whatever
/// leaves the pack meanwhile.
#[derive(Clone)]
pub struct Found {
    pub(crate) pack: Arc<Inner>,
    pub(crate) sheet: Arc<Sheet>,
    pub(crate) at: u32,
}

/// The record asked for cannot be had: it was damaged, or the disk does not
/// answer. Do as if it had never been there.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Lost;

impl std::fmt::Display for Lost {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("a record of the texture pack cannot be read")
    }
}

impl std::error::Error for Lost {}

/// Bytes of a record, in memory. What was read from the disk is in memory of
/// the pack, which goes back there with this.
pub struct Lent {
    memory: Memory,
    range: Range<usize>,
}

enum Memory {
    /// Of a record that waits to be written, as its maker gave them.
    Waiting(Arc<Sheet>),
    Read(Scratch),
}

/// Memory for a read, given back at the end.
struct Scratch {
    pack: Arc<Inner>,
    /// None once given back.
    pages: Option<Pages>,
}

/// Says that the disk is in use as long as it lives.
struct Reading<'a>(&'a Inner);

impl Reading<'_> {
    fn new(pack: &Inner) -> Reading<'_> {
        pack.reading.fetch_add(1, Relaxed);
        Reading(pack)
    }
}

impl Drop for Reading<'_> {
    fn drop(&mut self) {
        self.0.read_ended();
        self.0.reading.fetch_sub(1, Relaxed);
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        if let Some(pages) = self.pages.take() {
            self.pack.give_back(pages);
        }
    }
}

impl Deref for Lent {
    type Target = [u8];

    fn deref(&self) -> &[u8] {
        let all = match &self.memory {
            Memory::Read(scratch) => scratch.pages.as_deref().unwrap_or_default(),
            Memory::Waiting(sheet) => sheet.waiting().unwrap_or_default(),
        };
        &all[self.range.clone()]
    }
}

impl AsRef<[u8]> for Lent {
    fn as_ref(&self) -> &[u8] {
        self
    }
}

impl Found {
    fn entry(&self) -> Entry<'_> {
        Entry::at(&self.sheet.entries, self.at)
    }

    /// What the caller said the bytes are.
    pub fn kind(&self) -> u32 {
        self.entry().kind()
    }

    pub fn grade(&self) -> u32 {
        self.entry().grade()
    }

    pub fn meta(&self) -> &[u8] {
        self.entry().meta()
    }

    pub fn parts(&self) -> usize {
        self.entry().parts()
    }

    /// Bytes of a part.
    pub fn size(&self, part: usize) -> usize {
        self.entry().size_of(part) as usize
    }

    /// Whether it is on the disk, and not only in memory on its way there.
    pub fn is_written(&self) -> bool {
        self.sheet.segment().is_some()
    }

    /// It is over, for all viewers, with the older ones of its texture. One that
    /// came since it was found stays, which [`crate::Pack::forget`] takes too.
    /// Not in a frame.
    pub fn forget(&self) {
        let e = self.entry();
        queue::forget(&self.pack, e.id(), Some(e.stamp()));
    }

    /// The bytes of `parts`, one after the other: in one call to the disk, which
    /// reads them and hardly more (`index::cuts`), or none for a record that
    /// is still in memory. Not in a frame.
    ///
    /// After an error the record is gone from the pack. But when the disk does not
    /// answer (`silence`) it stays there: the error comes after a second, and at
    /// once until the disk answers again.
    pub fn read(&self, parts: impl RangeBounds<usize>) -> Result<Lent, Lost> {
        let e = self.entry();
        let start = match parts.start_bound() {
            Bound::Included(&part) => part,
            Bound::Excluded(&part) => part.saturating_add(1),
            Bound::Unbounded => 0,
        };
        let end = match parts.end_bound() {
            Bound::Included(&part) => part.saturating_add(1),
            Bound::Excluded(&part) => part,
            Bound::Unbounded => usize::MAX,
        };
        let end = end.min(e.parts());
        let range = e.start_of(start.min(end))..e.start_of(end);
        match &self.sheet.source {
            Source::Memory(_) => Ok(Lent {
                memory: Memory::Waiting(self.sheet.clone()),
                range,
            }),
            Source::Disk(segment, key) => {
                let reading = Reading::new(&self.pack);
                let read = self.open(segment, &**key, &e, range);
                drop(reading);
                match &read {
                    Err(Missed::Damaged) => self.pack.lose(&e),
                    Err(Missed::Silence) => {
                        self.pack.counts.late.fetch_add(1, Relaxed);
                    }
                    Ok(_) => {
                        if segment.old.load(Relaxed)
                            // (else the next time)
                            && let Some(mut queue) = self.pack.queue_now()
                            && queue.renew(&self.sheet, self.at)
                        {
                            drop(queue);
                            self.pack.wake();
                        }
                    }
                }
                read.map_err(|_| Lost)
            }
        }
    }

    /// Every byte of the record, for the writer that copies it: neither a use of
    /// the texture nor of the disk by the viewer.
    pub(crate) fn whole(&self) -> Result<Lent, Lost> {
        let e = self.entry();
        match &self.sheet.source {
            Source::Memory(_) => self.read(..),
            Source::Disk(segment, key) => self.open(segment, &**key, &e, 0..e.len() as usize).map_err(|_| Lost),
        }
    }

    /// Reads the chunks that hold `range` of the record, and opens them.
    fn open(&self, segment: &Segment, key: &dyn Key, e: &Entry, range: Range<usize>) -> Result<Lent, Missed> {
        if range.is_empty() {
            return Ok(Lent {
                memory: Memory::Waiting(self.sheet.clone()),
                range: 0..0,
            });
        }
        let some = || e.chunks().enumerate().filter(|(_, c)| c.start < range.end && range.start < c.end);
        let from = some().next().map_or(range.start, |(_, c)| c.start);
        let to = some().last().map_or(from, |(_, c)| c.end);
        // the whole pages that they lie in
        let place = e.place() + from as u64;
        let before = (place % PAGE as u64) as usize;
        let len = (before + to - from).next_multiple_of(PAGE);
        let mut scratch = Scratch {
            pack: self.pack.clone(),
            pages: Some(self.pack.read(&segment.data, place - before as u64, len)?),
        };
        let bytes = &mut scratch.pages.as_deref_mut().unwrap_or_default()[..len];
        // where the record would start in them
        let shift = |at: usize| before + at - from;
        for (i, chunk) in some() {
            let nonce = Place::Data(e.place() + chunk.start as u64).nonce();
            let sealed = &mut bytes[shift(chunk.start)..shift(chunk.end)];
            if !key.open(nonce, &index::bound(&e.id(), i, e.len()), sealed, &e.tag(i)) {
                return Err(Missed::Damaged);
            }
        }
        Ok(Lent {
            range: shift(range.start)..shift(range.end),
            memory: Memory::Read(scratch),
        })
    }
}

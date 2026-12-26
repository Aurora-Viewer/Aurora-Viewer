//! Records on their way to the disk, and what the writer does next.
//!
//! Nobody waits for the disk: a record is refused when too much is waiting, and
//! lost when it cannot be written. It answers for its texture from the moment
//! it is here, read from memory until it is on the disk. It is written some
//! seconds later: by then a texture that comes closer has been replaced by a
//! finer version, which is written alone.

use crate::index::{self, Entry, Item, LONGEST, PARTS, Record};
use crate::pack::{Inner, clock};
use crate::priority::{Quick, hasten};
use crate::replaced::Replaced;
use crate::segment::{Sheet, Source};
use crate::stats::Refusal;
use crate::table::Table;
use crate::{Bytes, Id};
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::Ordering::Relaxed;
use std::thread::JoinHandle;
use std::time::{Duration, Instant, SystemTime};

#[cfg(test)]
mod tests;

/// A record is written after this, once the disk is quiet... In the trace of an
/// arrival followed by a walk (79,000 textures in 13 minutes) one record in ten
/// was replaced within that time.
const AGE: Duration = Duration::from_secs(5);
/// ... and after this whatever happens.
const LATE: Duration = Duration::from_secs(10);
/// How long the writer sleeps while some record waits: it takes in what was
/// given, and looks whether the disk is quiet, or whether so much waits that this
/// no longer matters.
pub const SOON: Duration = Duration::from_millis(20);
/// So much waits that the writer does not mind who uses the disk: this, or a
/// quarter of what may wait when that is less.
const PRESSED: usize = 32 << 20;
/// How long the disk must have been left alone before an old record is copied to
/// the front.
const REST: Duration = Duration::from_secs(1);
/// The folder is looked at for the work of other viewers this often at most,
/// when textures are missing.
const LOOK: Duration = Duration::from_millis(250);
/// Memory kept for later is given back when nothing was written or read for this
/// long.
const IDLE: Duration = Duration::from_secs(5);
/// Nothing is taken for this long after a write that failed (disk full, folder
/// gone).
const AFTER_FAILURE: Duration = Duration::from_secs(30);
/// Records written at once, at most, however small...
const RECORDS: usize = 1 << 14;
/// ... and textures forgotten. What tells of them all is one block of the index,
/// which is read again as a whole: 24 MB, a kilobyte a record and 32 bytes a
/// texture, far below what is read at once (`segment::LONG_INDEX`).
const MARKS: usize = 1 << 18;
/// Old records that wait to be copied, at most.
const RENEWALS: usize = 1 << 14;
/// Files that wait for a quiet moment to be removed: beyond this many (2 MB of
/// names) any moment will do.
const LEFT: usize = 1 << 14;

/// A record to write.
#[derive(Clone, Copy, Debug)]
pub struct New<'a> {
    pub id: Id,
    /// The caller's: what the bytes are.
    pub kind: u32,
    /// How good the record is: it replaces one of a lower grade, and is not
    /// taken when one as good is there.
    pub grade: u32,
    /// The caller's: 255 bytes at most, in memory as long as the record is in
    /// the pack.
    pub meta: &'a [u8],
    /// The sizes of the parts, 32 at most: those that are read alone first.
    pub sizes: &'a [u32],
}

/// A record that waits.
pub struct Waiting {
    pub sheet: Arc<Sheet>,
    /// Those that were given first come first: the stamp of a new record.
    order: u64,
    len: usize,
    since: Instant,
    /// When it was made, by the PC's clock, which goes on while the PC sleeps.
    pub made: u64,
    /// Of an old record, whose stamp it bears, and which answers until this is
    /// written.
    pub copy: bool,
    /// To be removed once it is.
    pub file: Option<Replaced>,
}

impl Waiting {
    pub fn entry(&self) -> Entry<'_> {
        Entry::at(&self.sheet.entries, 0)
    }

    pub fn len(&self) -> usize {
        self.len
    }

    /// Its bytes, one part after the other.
    pub fn bytes(&self) -> &[u8] {
        self.sheet.waiting().unwrap_or_default()
    }

    /// The same record, as if it were given with this stamp.
    pub fn given_at(self, stamp: u64) -> Waiting {
        /// (others may have the sheet of before: its bytes stay where they are)
        struct Same(Arc<Sheet>);
        impl AsRef<[u8]> for Same {
            fn as_ref(&self) -> &[u8] {
                self.0.waiting().unwrap_or_default()
            }
        }
        let mut entries = self.sheet.entries.clone();
        index::set_stamp(&mut entries, stamp);
        let sheet = Arc::new(Sheet {
            entries,
            stamp,
            source: Source::Memory(Box::new(Same(self.sheet))),
        });
        Waiting {
            sheet,
            order: stamp,
            ..self
        }
    }
}

/// Textures forgotten: their records with this stamp or an older one are over.
pub type Marks = HashMap<Id, u64>;

/// What the writer does next.
pub enum Step {
    /// Nothing for now; for as long as this, or until it is woken.
    Wait(Option<Duration>),
    /// Some records, or only the textures forgotten.
    Write(Vec<Waiting>),
    /// Copy an old record that was used to the front.
    Renew(Arc<Sheet>, u32),
    /// See what other viewers did.
    Look,
    /// Remove a file whose place a record has taken.
    Remove(Replaced),
    /// Keep the budget.
    Tidy,
    /// Remove everything.
    Clear,
    /// Give back the memory kept for later.
    Trim,
    Stop,
}

/// All that is asked of the writer.
#[derive(Default)]
pub struct Queue {
    /// In their order.
    waiting: VecDeque<Waiting>,
    /// What was forgotten and is not written yet, and since when.
    marks: Marks,
    marked: Option<Instant>,
    /// What was forgotten before the index was read: when, and when again
    /// (`Inner::catch_up`).
    early: HashMap<Id, (u64, u64)>,
    /// Old records that were used, and the textures of those and of the copies
    /// that wait: a record that is read ten times is copied once.
    renewals: VecDeque<(Arc<Sheet>, u32)>,
    renewed: HashSet<Id>,
    /// Files whose place records have taken, which are on the disk.
    replaced: VecDeque<Replaced>,
    /// When the last look at the folder began, and how long it took.
    pub looked: Option<(Instant, Duration)>,
    clear: bool,
    tidy: bool,
    /// How many threads wait for everything to be written, now and whatever is
    /// going on.
    pub hurry: usize,
    /// Stop when there is nothing left, or at this time.
    pub end: Option<Instant>,
    /// The writer is at a step that whoever waits for it waits for too.
    pub working: bool,
    /// The writer knows which priority the viewer gave it: others may raise it.
    pub settled: bool,
    /// Since when there has been nothing to do.
    idle: Option<Instant>,
}

impl Queue {
    /// Every record of this texture with this stamp or an older one is over: to
    /// be written.
    fn mark(&mut self, id: Id, stamp: u64) {
        let last = self.marks.entry(id).or_default();
        *last = stamp.max(*last);
        self.marked.get_or_insert_with(Instant::now);
    }

    /// The index is read, whose stamps are later than some that were given
    /// meanwhile: what was forgotten then is forgotten now.
    pub fn forget_again(&mut self, pack: &Inner, table: &mut Table) {
        let mut early = std::mem::take(&mut self.early);
        for (id, (_, again)) in &mut early {
            *again = pack.stamp();
            table.forget(id, *again);
            self.mark(*id, *again);
        }
        self.early = early;
    }

    /// Whether the texture of a record that was given before the index was read has
    /// been forgotten since it was given.
    fn is_forgotten_since(&self, pack: &Inner, table: &Table, record: &Waiting) -> bool {
        let id = record.entry().id();
        table.forgotten(&id).is_some_and(|last| match self.early.get(&id) {
            Some(&(first, again)) if again == last => record.order < first,
            // (the index said so, or it was forgotten after that was read)
            _ => !pack.is_behind(last),
        })
    }

    /// Whether the disk says all that was forgotten, as far as it was asked to.
    pub fn has_said_all(&self) -> bool {
        self.marks.is_empty()
    }

    /// Makes the writer quick: somebody waits for it. It goes back by itself once
    /// nobody does (`Writer::pace`).
    pub fn raise(&self, writer: &JoinHandle<()>) {
        if self.settled {
            hasten(writer);
        }
    }

    /// An old record was used; true when the writer has to be told.
    pub fn renew(&mut self, sheet: &Arc<Sheet>, at: u32) -> bool {
        let id = Entry::at(&sheet.entries, at).id();
        if self.renewals.len() == RENEWALS || !self.renewed.insert(id) {
            return false;
        }
        self.renewals.push_back((sheet.clone(), at));
        self.renewals.len() == 1
    }

    /// The copy of this texture is on the disk, or will not be made.
    pub fn renewal_over(&mut self, id: &Id) {
        self.renewed.remove(id);
    }

    /// Nothing is left to write. The records that waited are given back, for
    /// their memory to go once no lock is held: it is the caller's.
    #[must_use]
    pub fn clear(&mut self, pack: &Inner, table: &mut Table) -> VecDeque<Waiting> {
        for word in pack.inbox.words() {
            self.waiting.extend(pack.inbox.take(word, table));
        }
        count_off(pack, &self.waiting);
        self.marks.clear();
        self.early.clear();
        self.renewals.clear();
        self.renewed.clear();
        // (what took their place is gone)
        pack.counts.replaced.fetch_sub(self.replaced.len(), Relaxed);
        self.replaced.clear();
        self.marked = None;
        self.clear = true;
        std::mem::take(&mut self.waiting)
    }

    pub fn tidy(&mut self) {
        self.tidy = true;
    }

    /// The look at the folder is over. The next one waits ten times as long as it
    /// took: with every processor taken it took 0.7 s, and the writer did little
    /// else.
    pub fn look_over(&mut self) {
        if let Some((begun, took)) = &mut self.looked {
            *took = begun.elapsed();
        }
    }

    fn is_pressed(pack: &Inner) -> bool {
        pack.counts.waiting.load(Relaxed) > PRESSED.min(pack.options.waiting / 4)
    }

    /// Nothing is left to do, or only to say again later what could not be
    /// written.
    pub fn is_empty(&self, pack: &Inner) -> bool {
        let records = self.waiting.is_empty() && pack.inbox.is_empty();
        let marks = self.marks.is_empty() || self.leaves_alone(pack);
        records && marks && !self.clear && !self.tidy && !self.working
    }

    /// Whether nothing goes to the disk for now, after a failure. At the end
    /// there is no later: it is tried once more.
    fn leaves_alone(&self, pack: &Inner) -> bool {
        self.end.is_none() && !pack.left_alone().is_zero()
    }

    /// Hands over what was forgotten since the last time, to be written; None
    /// while the disk is left alone.
    pub fn take_marks(&mut self, pack: &Inner) -> Option<Marks> {
        if self.leaves_alone(pack) {
            return None;
        }
        let some = some_of(&mut self.marks);
        // (else the others are due like these, and come next)
        if self.marks.is_empty() {
            self.marked = None;
        }
        Some(some)
    }

    /// These records are over, written or not.
    pub fn over(&mut self, pack: &Inner, records: &[Waiting]) {
        count_off(pack, records);
        for copy in records.iter().filter(|w| w.copy) {
            self.renewal_over(&copy.entry().id());
        }
        self.idle = None;
    }

    /// Records on the disk have taken the place of these files, which are to go
    /// when nothing presses.
    pub fn replace(&mut self, pack: &Inner, files: impl Iterator<Item = Replaced>) {
        let before = self.replaced.len();
        self.replaced.extend(files);
        pack.counts.replaced.fetch_add(self.replaced.len() - before, Relaxed);
    }

    /// The disk refused: it is left alone for a while. Records can be made
    /// again, but what was forgotten has to be said, later then.
    pub fn failed(&mut self, pack: &Inner, marks: Marks) {
        pack.leave_alone(AFTER_FAILURE);
        if self.end.is_none() {
            for (id, stamp) in marks {
                self.mark(id, stamp);
            }
        }
    }

    /// Takes in what was given since the last time. What turns out not to be
    /// needed is `gone`, for its memory to go once no lock is held: it is the
    /// caller's.
    pub fn take_in(&mut self, pack: &Inner, gone: &mut Vec<Waiting>) {
        // (64 at a time: no frame gets an answer meanwhile)
        for word in pack.inbox.words() {
            // (else the next time: some thread reads there, and may be stopped)
            let Some(mut table) = pack.table_mut_now() else { return };
            self.take_word(pack, &mut table, word, gone);
        }
    }

    /// The same for those of a word of the inbox, by who has the table.
    pub fn take_word(&mut self, pack: &Inner, table: &mut Table, word: usize, gone: &mut Vec<Waiting>) {
        for record in pack.inbox.take(word, table) {
            self.enter(pack, table, record, gone);
        }
    }

    /// Takes a record, which is counted already, unless it is not the best of its
    /// texture: then it is `gone`. So is the coarser one that still waited.
    fn enter(&mut self, pack: &Inner, table: &mut Table, mut record: Waiting, gone: &mut Vec<Waiting>) {
        let id = record.entry().id();
        if pack.is_behind(record.order) && !self.is_forgotten_since(pack, table, &record) {
            record = record.given_at(pack.stamp());
        }
        let e = record.entry();
        let worse = in_memory(table, &id);
        if table.wants(&id, e.grade(), None) {
            table.add(&record.sheet, 0, Item::Record(e));
        }
        // (it may have been forgotten since it was made)
        if table.is_best(&id, &record.sheet, 0) {
            if let Some(worse) = worse.and_then(|order| self.leave(pack, order)) {
                // (one that was made later is still there, among those beaten)
                table.remove(&worse.sheet, 0, Item::Record(worse.entry()));
                gone.push(worse);
            }
            self.insert(record);
        } else {
            count_off(pack, [&record]);
            gone.push(record);
        }
    }

    /// The last one, but for threads that overtake each other.
    fn insert(&mut self, record: Waiting) {
        let after = self.waiting.iter().rposition(|w| w.order < record.order).map_or(0, |i| i + 1);
        self.waiting.insert(after, record);
    }

    /// Takes out a record that is over, unless it is on its way to the disk
    /// already.
    fn leave(&mut self, pack: &Inner, order: u64) -> Option<Waiting> {
        let at = self.waiting.binary_search_by_key(&order, |w| w.order).ok()?;
        let record = self.waiting.remove(at)?;
        count_off(pack, [&record]);
        Some(record)
    }

    /// The same for the copy of an old record of this texture, with this stamp or
    /// an older one.
    fn leave_copy(&mut self, pack: &Inner, id: &Id, stamp: u64) -> Option<Waiting> {
        // (most of the time there is none, and nothing has to be looked for)
        if !self.renewed.contains(id) {
            return None;
        }
        let is_it = |w: &&Waiting| w.copy && w.entry().id() == *id && w.entry().stamp() <= stamp;
        let order = self.waiting.iter().find(is_it)?.order;
        self.renewal_over(id);
        self.leave(pack, order)
    }

    /// Whether somebody waits for all this to be written.
    pub fn is_hurried(&self) -> bool {
        self.hurry > 0 || self.end.is_some()
    }

    /// Decides what comes next.
    pub fn step(&mut self, pack: &Inner, now: Instant) -> Step {
        let step = self.next(pack, now);
        // (nobody waits for a file to be removed, nor for an old record to be copied)
        self.working = !matches!(step, Step::Wait(_) | Step::Remove(_) | Step::Renew(..));
        step
    }

    fn next(&mut self, pack: &Inner, now: Instant) -> Step {
        let since = |t: Instant| now.saturating_duration_since(t);
        if std::mem::take(&mut self.clear) {
            return Step::Clear;
        }
        if self.end.is_some_and(|end| now >= end || self.is_empty(pack)) {
            return Step::Stop;
        }
        let hurry = self.is_hurried();
        let pressed = Self::is_pressed(pack);
        let quiet = pack.quiet(now, Duration::ZERO);
        let due = |w: &Waiting| {
            let age = since(w.since);
            hurry || pressed || age >= LATE || (quiet && age >= AGE)
        };
        if self.waiting.front().is_some_and(due) {
            return Step::Write(self.take(pack.sizes.block));
        }
        let marks_due = self.marked.is_some_and(|t| hurry || since(t) >= AGE);
        if marks_due && !self.leaves_alone(pack) {
            return Step::Write(Vec::new());
        }
        if pack.missed.load(Relaxed) && self.looked.is_none_or(|(begun, took)| since(begun) >= LOOK.max(10 * took)) {
            pack.missed.store(false, Relaxed);
            self.looked = Some((now, Duration::ZERO));
            return Step::Look;
        }
        if std::mem::take(&mut self.tidy) {
            return Step::Tidy;
        }
        // (as many copies as fit in a block, then they are written)
        let calm = pack.counts.waiting.load(Relaxed) < pack.sizes.block && pack.quiet(now, REST);
        if calm && let Some((sheet, at)) = self.renewals.pop_front() {
            return Step::Renew(sheet, at);
        }
        if (calm || self.replaced.len() > LEFT)
            && let Some(file) = self.replaced.pop_front()
        {
            return Step::Remove(file);
        }
        self.wait(pack, now)
    }

    /// Nothing now: when will there be something?
    fn wait(&mut self, pack: &Inner, now: Instant) -> Step {
        let left = |t: Instant| AGE.saturating_sub(now.saturating_duration_since(t));
        let records = (!self.waiting.is_empty() || !pack.inbox.is_empty()).then_some(SOON);
        let marks = self.marked.map(|t| left(t).max(pack.left_alone()).max(SOON));
        let later = (!self.renewals.is_empty() || !self.replaced.is_empty()).then_some(REST / 4);
        if let Some(t) = records.into_iter().chain(marks).chain(later).min() {
            let end = self.end.map(|end| end.saturating_duration_since(now));
            return Step::Wait(Some(end.map_or(t, |end| t.min(end))));
        }
        if !pack.kept.load(Relaxed) {
            return Step::Wait(None);
        }
        let idle = now.saturating_duration_since(*self.idle.get_or_insert(now));
        if idle >= IDLE && pack.quiet(now, IDLE) {
            // (what cannot be given back yet is seen to after as long)
            self.idle = None;
            Step::Trim
        } else {
            Step::Wait(Some(IDLE.saturating_sub(idle).max(REST)))
        }
    }

    /// The oldest records, as many as fit in a block and [`RECORDS`] at most, one
    /// at least.
    fn take(&mut self, block: usize) -> Vec<Waiting> {
        let mut room = block;
        let fits = |w: &Waiting| {
            let left = room.checked_sub(w.len().next_multiple_of(index::STEP));
            room = left.unwrap_or(0);
            left.is_some()
        };
        let count = self.waiting.iter().take(RECORDS).map(fits).take_while(|&fits| fits).count();
        self.waiting.drain(..count.max(1)).collect()
    }
}

/// Takes out as many textures forgotten as one block may tell of ([`MARKS`]).
pub fn some_of(marks: &mut Marks) -> Marks {
    if marks.len() <= MARKS {
        return std::mem::take(marks);
    }
    let some: Vec<Id> = marks.keys().take(MARKS).copied().collect();
    some.iter().filter_map(|id| marks.remove_entry(id)).collect()
}

/// The place in the queue of the record that answers for this texture, if that
/// is one of memory.
fn in_memory(table: &Table, id: &Id) -> Option<u64> {
    let (sheet, _) = table.get(id)?;
    sheet.segment().is_none().then_some(sheet.stamp)
}

/// These no longer wait there.
fn count_off<'a>(pack: &Inner, records: impl IntoIterator<Item = &'a Waiting>) {
    let len: usize = records.into_iter().map(Waiting::len).sum();
    pack.counts.waiting.fetch_sub(len, Relaxed);
}

/// A record that is ready to wait; None: it is not what a record may be.
fn made(pack: &Inner, new: &New, bytes: Bytes, old: Option<u64>) -> Option<Waiting> {
    let len = (*bytes).as_ref().len();
    let said: u64 = new.sizes.iter().map(|&size| u64::from(size)).sum();
    if said != len as u64 || said > u64::from(LONGEST) || new.sizes.len() > PARTS || new.meta.len() > 255 {
        return None;
    }
    let order = pack.stamp();
    let stamp = old.unwrap_or(order);
    let mut entries = Vec::with_capacity(256);
    let record = Record {
        id: &new.id,
        stamp,
        place: 0,
        grade: new.grade,
        kind: new.kind,
        sizes: new.sizes,
        tags: None,
        meta: new.meta,
    };
    index::add_record(&mut entries, &record);
    let sheet = Arc::new(Sheet {
        entries,
        stamp,
        source: Source::Memory(bytes),
    });
    Some(Waiting {
        sheet,
        order,
        len,
        since: Instant::now(),
        made: clock(),
        copy: old.is_some(),
        file: None,
    })
}

/// Whether a record of this grade is taken now, as far as can be told without
/// waiting: the writer sees to the rest.
pub fn wants(pack: &Inner, id: &Id, grade: u32) -> bool {
    pack.takes(0).is_ok() && is_better(pack, id, grade)
}

/// Waits until a record of `len` bytes would be taken, `within` that time.
/// (Without a lock: the writer needs them, and whoever waits here may lose its
/// processor.)
pub fn wait_for_room(pack: &Inner, len: usize, within: Duration) -> bool {
    let begin = Instant::now();
    while let Err(why) = pack.takes(len) {
        let left = within.saturating_sub(begin.elapsed());
        // (there is never room for more than may wait, and none to wait for on a
        // disk that has refused)
        if left.is_zero() || len > pack.options.waiting || why == Refusal::Failing {
            pack.counts.refuse(why);
            return false;
        }
        std::thread::sleep(SOON.min(left));
    }
    true
}

fn is_better(pack: &Inner, id: &Id, grade: u32) -> bool {
    pack.table_now().is_none_or(|table| {
        let given = pack.inbox.best(std::slice::from_ref(id), &table);
        table.wants(id, grade, given.as_ref())
    })
}

/// Takes a record, whose parts are in `bytes` one after the other: it is found
/// from now on. `file` goes once it is on the disk, unless somebody has written there
/// since that date. False: it is not taken.
pub fn put(pack: &Inner, new: &New, bytes: Bytes, file: Option<(PathBuf, SystemTime)>) -> bool {
    if !is_better(pack, &new.id, new.grade) {
        return false;
    }
    let Some(mut record) = made(pack, new, bytes, None) else {
        return false;
    };
    record.file = file.map(|(file, date)| Replaced { id: new.id, file, date });
    let len = record.len;
    // (counted first: it may be taken in, and off, before this comes back)
    let taken = pack.count_in(len).and_then(|()| {
        if pack.inbox.push(record) {
            return Ok(());
        }
        pack.counts.waiting.fetch_sub(len, Relaxed);
        Err(Refusal::Crowded)
    });
    match taken {
        Ok(()) => pack.wake_from_long(),
        Err(why) => pack.counts.refuse(why),
    }
    taken.is_ok()
}

/// Has the copy of an old record written, the one that has this stamp: for the
/// writer alone, which makes one only when little waits.
pub fn copy(pack: &Inner, new: &New, bytes: Bytes, stamp: u64) -> bool {
    let Some(record) = made(pack, new, bytes, Some(stamp)) else {
        return false;
    };
    pack.counts.waiting.fetch_add(record.len, Relaxed);
    pack.queue().insert(record);
    true
}

/// Every record of this texture is over, for all viewers: all that were made up to
/// now, or those with this stamp or an older one. The one that still waits leaves
/// its memory at once, and is never written.
pub fn forget(pack: &Inner, id: Id, until: Option<u64>) {
    // (from both locks to the waking of the writer: once up, once down)
    let quick = Quick::this();
    let (mut queue, mut table) = pack.both();
    // (else it wakes by itself, or sees this when it has done what it is doing)
    let wake = queue.marked.is_none() || queue.hurry > 0;
    // (with the queue in hand: it comes before `Inner::catch_up`, or after)
    let stamp = until.unwrap_or_else(|| pack.stamp());
    let waits = in_memory(&table, &id).filter(|&order| order <= stamp);
    table.forget(&id, stamp);
    drop(table);
    let gone = [waits.and_then(|order| queue.leave(pack, order)), queue.leave_copy(pack, &id, stamp)];
    queue.mark(id, stamp);
    if until.is_none() && pack.is_early() {
        queue.early.insert(id, (stamp, stamp));
    }
    drop(queue);
    if wake {
        pack.wake();
    }
    drop(quick);
    // (its memory is the caller's: it goes once no lock is held)
    drop(gone);
}

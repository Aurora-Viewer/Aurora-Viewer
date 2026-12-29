//! The pack's own thread, the only one that changes its files: what is written,
//! what other viewers did, and what leaves.

use crate::Id;
use crate::disk::{Disk, Way, speed};
use crate::found::Found;
use crate::index::{self, Entry, Item, Record, STEP};
use crate::pack::{Inner, clock};
use crate::pages::{PAGE, Pages};
use crate::priority::{Given, NORMAL, QUICK};
use crate::queue::{self, Marks, New, Queue, Step, Waiting};
use crate::replaced::Folders;
use crate::seal::{Key, Place};
use crate::segment::{self, Known, Sheet};
use std::collections::{BTreeMap, HashMap, HashSet, btree_map::Entry as Slot};
use std::io;
use std::sync::Arc;
use std::sync::atomic::Ordering::Relaxed;
use std::time::Instant;

/// Microseconds after which no viewer can still be about to write a record made
/// before a texture was forgotten: they write within seconds, or not at all. (A
/// thread or a PC may be stopped for longer: what has waited for half of this is
/// not written, and what a stop in the middle of the write brings later than this
/// all the same is forgotten at once. The PC's clock tells, which goes on while it
/// sleeps: one that is set forward counts as a wait, and what waited then is made
/// again.)
pub const SETTLED: u64 = 600_000_000;
/// How many of the newest segments may be gone on with. What is written further
/// back would leave before what is older.
const TRIED: usize = 8;

/// The segment this viewer writes in, which nobody else does. A place of its
/// files is written once under its key.
struct Current {
    name: u64,
    index: Disk,
    data: Disk,
    key: Arc<dyn Key>,
    index_at: u64,
    data_at: u64,
}

/// The segments, and which one is written.
#[derive(Default)]
pub struct Writer {
    known: BTreeMap<u64, Known>,
    current: Option<Current>,
    /// The segment that was in use when the budget was last looked after.
    tidied: Option<u64>,
    /// Every segment of the folder could be read at the last look.
    knows_all: bool,
    /// Memory for the records that are sealed, kept from one write to the next.
    block: Option<Pages>,
    /// Bytes that copies of old records may still take: what new ones brought.
    credit: i64,
    /// Those of the files whose place records take.
    folders: Folders,
    /// The priority that the viewer gave its thread.
    given: Given,
}

fn sealing_failed() -> io::Error {
    io::Error::other("the texture pack could not be sealed")
}

/// Fills what lies between two records or after the last one, so that it says
/// nothing of what this memory held before. It is sealed like them: in clear it
/// would tell where they end, and their sizes are enough to know some.
fn fill(key: &dyn Key, place: u64, gap: &mut [u8]) -> io::Result<()> {
    gap.fill(0);
    // (the place of an empty one is that of the next record)
    if !gap.is_empty() {
        key.seal(Place::Data(place).nonce(), &[], gap).ok_or_else(sealing_failed)?;
    }
    Ok(())
}

/// What the thread of the pack does, until the pack is closed.
pub fn run(pack: &Arc<Inner>) {
    let _ = pack.writer.set(std::thread::current());
    let mut writer = Writer::default();
    writer.load(pack);
    writer.work(pack, true);
}

impl Writer {
    /// Reads the index, the first thing to do.
    pub fn load(&mut self, pack: &Arc<Inner>) {
        self.known = pack.read_index().into_iter().map(|k| (k.segment.name, k)).collect();
        // nobody waits for what follows
        if let Some(started) = pack.options.started {
            started();
        }
        // (nobody has raised this thread until now)
        self.given = Given::now();
        let mut queue = pack.queue();
        queue.settled = true;
        self.pace(&queue);
        drop(queue);
        // a crash may have left half of a segment
        let _ = self.look(pack);
        segment::remove_orphans(&pack.folder);
        self.tidy(pack);
        if crate::disk::DIRECT && pack.options.direct.is_none() {
            speed::again(&pack.folder);
            // (a new folder: else the first write would do it, with an arrival
            // behind it, which took 17 s once with every processor taken)
            pack.direct();
        }
    }

    /// Does what there is to do. `wait`: then waits for more, until the pack is
    /// closed.
    pub fn work(&mut self, pack: &Arc<Inner>, wait: bool) {
        loop {
            let mut gone = Vec::new();
            let mut queue = pack.queue();
            queue.take_in(pack, &mut gone);
            let step = queue.step(pack, Instant::now());
            self.pace(&queue);
            drop(queue);
            let last = match step {
                Step::Wait(_) => !wait,
                Step::Stop => true,
                _ => false,
            };
            // Nothing may wait between a look at the queue that finds nothing and
            // this sleep: it would take for itself that the thread is woken. What
            // the memory of others does when it goes is not known: then the queue
            // is looked at again.
            if let Step::Wait(time) = step
                && gone.is_empty()
                && !last
            {
                pack.sleep(time);
                continue;
            }
            drop(gone);
            self.act(pack, step);
            pack.queue().working = false;
            pack.idle.notify_all();
            if last {
                return;
            }
        }
    }

    /// Goes on as fast as the queue asks for, which is in hand. Never below
    /// normal with the viewer's workers: these left this thread no processor for
    /// seconds, and what waited reached its limit. Quick while somebody waits for
    /// it: whoever starts to says so there and raises this thread, with the lock in
    /// hand too, so that neither undoes what the other did.
    fn pace(&self, queue: &Queue) {
        self.given.at_least(if queue.is_hurried() { QUICK } else { NORMAL });
    }

    pub fn act(&mut self, pack: &Arc<Inner>, step: Step) {
        match step {
            Step::Wait(_) | Step::Stop => {}
            Step::Write(records) => self.write(pack, records),
            Step::Renew(sheet, at) => self.renew(pack, sheet, at),
            // (a folder that cannot be read now is looked at again later)
            Step::Look => {
                let _ = self.look(pack);
                pack.queue().look_over();
            }
            Step::Remove(file) => {
                // (everything may have been removed since, or its segment has left; and
                // another viewer may have done it, which only the disk tells)
                let name = pack.table().get(&file.id).and_then(|(sheet, _)| Some(sheet.segment()?.name));
                if name.is_some_and(|name| segment::file(&pack.folder, name, "index").exists())
                    && let Some(len) = self.folders.remove(&file)
                {
                    pack.counts.freed.fetch_add(len, Relaxed);
                }
                pack.counts.replaced.fetch_sub(1, Relaxed);
            }
            Step::Tidy => self.tidy(pack),
            Step::Clear => {
                let _ = self.clear(pack);
            }
            Step::Trim => {
                self.block = None;
                pack.give_all_back();
            }
        }
    }

    fn write(&mut self, pack: &Inner, records: Vec<Waiting>) {
        // (what a copy was made of stays where it is)
        let count_lost = |records: &[Waiting]| {
            let new = records.iter().filter(|w| !w.copy).count();
            pack.counts.lost.fetch_add(new as u64, Relaxed);
        };
        let oldest = clock().saturating_sub(SETTLED / 2);
        let (late, records): (Vec<_>, Vec<_>) = records.into_iter().partition(|w| w.made < oldest);
        count_lost(&late);
        let marks = pack.queue().take_marks(pack);
        // (records taken before a failure are lost with it)
        let mut lost = true;
        let mut too_late = Vec::new();
        if let Some(marks) = marks {
            lost = self.store(pack, &records, &marks, 0).is_err();
            if lost {
                self.current = None;
                // (it sees what is left of a start, and a folder that is gone)
                let _ = self.look(pack);
                self.sweep(pack);
                pack.queue().failed(pack, marks);
            } else {
                let oldest = clock().saturating_sub(SETTLED);
                for w in records.iter().filter(|w| w.made < oldest) {
                    too_late.push((w.entry().id(), w.entry().stamp()));
                }
                self.tidy(pack);
            }
        }
        if lost {
            count_lost(&records);
        }
        // they are on the disk now, or nowhere: either way no longer in memory
        for (records, lost) in [(late, true), (records, lost)] {
            for record in &records {
                pack.remove(&record.sheet);
            }
            if lost {
                self.answer_again(pack, &records);
            }
            pack.queue().over(pack, &records);
        }
        // (what others forgot of them meanwhile may be said nowhere any more)
        for (id, stamp) in too_late {
            queue::forget(pack, id, Some(stamp));
        }
    }

    /// What the disk has of the textures of these records, whose place they had
    /// taken: they are lost, and it answers again.
    fn answer_again(&self, pack: &Inner, lost: &[Waiting]) {
        let ids: HashSet<Id> = lost.iter().map(|w| w.entry().id()).collect();
        if ids.is_empty() {
            return;
        }
        for sheet in self.known.values().flat_map(|k| &k.sheets) {
            for (at, item) in index::items(&sheet.entries) {
                if matches!(&item, Item::Record(e) if ids.contains(&e.id())) {
                    pack.table_mut().add(sheet, at, item);
                }
            }
        }
    }

    /// Seals some records and the textures forgotten, writes them in a segment that
    /// is newer than `after`, and makes them known: the data first, then the
    /// entries that tell of them.
    fn store(&mut self, pack: &Inner, records: &[Waiting], marks: &Marks, after: u64) -> io::Result<()> {
        // What others forgot or removed since has to be known first: a copy bears
        // the stamp of the old record, and a segment that is gone tells nobody
        // what is forgotten.
        if !marks.is_empty() || records.iter().any(|w| w.copy) {
            self.look(pack)?;
        }
        let live: Vec<&Waiting> = {
            let table = pack.table();
            records.iter().filter(|w| table.needs(&w.sheet)).collect()
        };
        if live.is_empty() && marks.is_empty() {
            return Ok(());
        }
        // one after the other, up to the end of a page
        let len: usize = live.iter().map(|w| w.len().next_multiple_of(STEP)).sum();
        let len = len.next_multiple_of(PAGE);
        let kept = self.block.take().filter(|kept| kept.size() >= len);
        let mut memory = kept.unwrap_or_else(|| Pages::new(if len > 0 { len.max(pack.sizes.block) } else { 0 }));
        let block = &mut memory[..len];
        let current = self.current(pack, len as u64, after)?;
        let base = current.data_at;
        let mut body = Vec::new();
        for (id, stamp) in marks {
            index::add_forgotten(&mut body, id, *stamp);
        }
        let mut at = 0;
        for w in &live {
            let (e, place, end) = (w.entry(), base + at as u64, at + w.len());
            block[at..end].copy_from_slice(w.bytes());
            let mut tags = Vec::new();
            for (i, chunk) in e.chunks().enumerate() {
                let nonce = Place::Data(place + chunk.start as u64).nonce();
                let plain = &mut block[at + chunk.start..at + chunk.end];
                let tag = current.key.seal(nonce, &index::bound(&e.id(), i, e.len()), plain);
                tags.push(tag.ok_or_else(sealing_failed)?);
            }
            let sizes: Vec<u32> = e.sizes().collect();
            let record = Record {
                id: &e.id(),
                stamp: e.stamp(),
                place,
                grade: e.grade(),
                kind: e.kind(),
                sizes: &sizes,
                tags: Some(&tags),
                meta: e.meta(),
            };
            index::add_record(&mut body, &record);
            at = end.next_multiple_of(STEP);
            fill(&*current.key, base + end as u64, &mut block[end..at])?;
        }
        fill(&*current.key, base + at as u64, &mut block[at..])?;
        // (the places are used up, whatever happens next)
        current.data_at += len as u64;
        if len > 0 {
            current.data.write(base, block)?;
        }
        let at = current.index_at;
        let sealed = index::entries(&*current.key, at, &body).ok_or_else(sealing_failed)?;
        current.index_at += sealed.len() as u64;
        current.index.write(at, &sealed)?;
        // on the disk: from here on they are read there
        let (name, end) = (current.name, current.index_at);
        if let Some(known) = self.known.get_mut(&name) {
            known.add(body);
            known.end = end;
            if let Some(sheet) = known.sheets.last() {
                pack.add(sheet);
            }
        }
        // (what is longer than usual is not kept)
        self.block = Some(memory).filter(|memory| memory.size() == pack.sizes.block);
        pack.kept.store(true, Relaxed);
        pack.counts.written.fetch_add(live.len() as u64, Relaxed);
        pack.queue().replace(pack, live.iter().filter_map(|w| w.file.clone()));
        for w in live {
            let len = w.len() as i64;
            if w.copy {
                pack.counts.copied.fetch_add(1, Relaxed);
                self.credit -= len;
            } else {
                self.credit += len;
            }
        }
        Ok(())
    }

    /// The segment to write in, with room for `need` bytes: the one in use, else
    /// the newest with room left that nobody writes in, else a new one. Neither one
    /// of the older half, nor one that is as old as `after`.
    fn current(&mut self, pack: &Inner, need: u64, after: u64) -> io::Result<&mut Current> {
        let (least, most) = pack.sizes.segment;
        let size = (pack.budget.load(Relaxed) / 64).clamp(least, most);
        let room = |index: u64, data: u64| index < size / 32 && (data == 0 || data + need <= size);
        let is_new = |k: &Known| k.segment.name > after && !k.segment.old.load(Relaxed);
        let goes_on = |c: &Current| room(c.index_at, c.data_at) && self.known.get(&c.name).is_some_and(is_new);
        if !self.current.as_ref().is_some_and(goes_on) {
            self.current = None;
            let newest = self.known.values().rev().take(TRIED);
            let left = newest.filter(|k| is_new(k) && k.end > 0 && room(k.end, k.data_end));
            let names: Vec<u64> = left.map(|k| k.segment.name).collect();
            for name in names {
                // refused: another viewer writes there
                let path = segment::file(&pack.folder, name, "index");
                let Ok(index) = Disk::open(&path, Way::Alone, false) else {
                    continue;
                };
                // it may have written until a moment ago
                let Some(known) = self.known.get_mut(&name) else { continue };
                let read = Self::grow(pack, known).is_ok() && index.len().is_ok_and(|len| len >= known.end);
                if !read || !room(known.end, known.data_end) {
                    continue;
                }
                let (index_at, data_at) = (known.end, known.data_end);
                // (some program may have its data, and let nobody write there)
                if self.begin(pack, name, index, index_at, data_at).is_ok() {
                    break;
                }
            }
            if self.current.is_none() {
                let (name, index) = self.new_segment(pack)?;
                self.begin(pack, name, index, 0, 0)?;
            }
        }
        self.current.as_mut().ok_or_else(|| io::ErrorKind::NotFound.into())
    }

    /// The index file of a new segment, empty and held.
    fn new_segment(&self, pack: &Inner) -> io::Result<(u64, Disk)> {
        let last = self.known.keys().next_back().copied();
        let make = || {
            let salt = pack.seal.salt().ok_or_else(sealing_failed)?;
            let random = u64::from_le_bytes(std::array::from_fn(|i| salt[i]));
            let name = segment::name_after(last, clock() / 1000, random);
            let index = Disk::open(&segment::file(&pack.folder, name, "index"), Way::New, false)?;
            Ok((name, index))
        };
        // the folder may have been removed by hand; and on Unix a file is made,
        // then held: another viewer that looks in between takes it for what a
        // crash left, and removes it
        make().or_else(|_: io::Error| {
            std::fs::create_dir_all(&pack.folder)?;
            make()
        })
    }

    /// Begins a run, under a key of its own: whatever a crash left beyond these
    /// places is written over, and no place is written twice under one key.
    fn begin(&mut self, pack: &Inner, name: u64, index: Disk, index_at: u64, data_at: u64) -> io::Result<()> {
        let data = Disk::open(&segment::file(&pack.folder, name, "data"), Way::Write, pack.direct())?;
        let magic: &[u8] = if index_at == 0 { &index::MAGIC } else { &[] };
        let run = index::run(&*pack.seal, index_at + magic.len() as u64, clock());
        let (block, key) = run.ok_or_else(sealing_failed)?;
        index.cut(index_at)?;
        index.write(index_at, &[magic, &block].concat())?;
        let key: Arc<dyn Key> = key.into();
        let known = match self.known.entry(name) {
            Slot::Occupied(slot) => slot.into_mut(),
            Slot::Vacant(slot) => slot.insert(pack.known(name)?),
        };
        known.end = index_at + (magic.len() + block.len()) as u64;
        known.key = Some(key.clone());
        self.current = Some(Current {
            name,
            index,
            data,
            key,
            index_at: known.end,
            data_at,
        });
        Ok(())
    }

    /// Takes in what is new in a segment.
    fn grow(pack: &Inner, known: &mut Known) -> io::Result<()> {
        let from = known.grow(&*pack.seal, &mut Vec::new())?;
        for sheet in &known.sheets[from..] {
            pack.add(sheet);
        }
        Ok(())
    }

    /// The segments that are there.
    fn names(pack: &Inner) -> io::Result<Vec<u64>> {
        match segment::names(&pack.folder) {
            // no folder any more: somebody removed it by hand, nothing is left
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Vec::new()),
            names => names,
        }
    }

    /// Takes in what other viewers did in the folder since the last look.
    fn look(&mut self, pack: &Inner) -> io::Result<()> {
        let names = Self::names(pack)?;
        let gone: Vec<u64> = self.known.keys().copied().filter(|n| names.binary_search(n).is_err()).collect();
        for name in gone {
            self.leave(pack, name);
        }
        self.knows_all = true;
        for name in names {
            if self.writes_in(name) {
                continue;
            }
            let known = match self.known.entry(name) {
                Slot::Occupied(slot) => slot.into_mut(),
                Slot::Vacant(slot) => match pack.known(name) {
                    Ok(known) => slot.insert(known),
                    // without its data: somebody is making or removing it, or a
                    // crash left half of it, which nobody holds
                    Err(e) if e.kind() == io::ErrorKind::NotFound => {
                        let _ = Self::remove_half(pack, name);
                        continue;
                    }
                    // held by some other program for a moment: later
                    Err(_) => {
                        self.knows_all = false;
                        continue;
                    }
                },
            };
            self.knows_all &= Self::grow(pack, known).is_ok();
        }
        Ok(())
    }

    fn writes_in(&self, name: u64) -> bool {
        self.current.as_ref().is_some_and(|c| c.name == name)
    }

    /// Forgets a segment whose files are no longer there.
    fn leave(&mut self, pack: &Inner, name: u64) {
        if self.writes_in(name) {
            self.current = None;
        }
        for sheet in self.known.remove(&name).iter().flat_map(|k| &k.sheets) {
            pack.remove(sheet);
        }
    }

    /// Removes the empty files that a start leaves when the disk is full.
    fn sweep(&mut self, pack: &Inner) {
        let names: Vec<u64> = self.known.values().filter(|k| k.empty()).map(|k| k.segment.name).collect();
        for name in names {
            // another viewer may be making it: then it holds it, or has written
            // in it since
            let still = || match self.known.get(&name) {
                Some(known) if known.empty() => Ok(()),
                _ => Err(io::ErrorKind::ResourceBusy.into()),
            };
            if Self::unlink(pack, name, still).is_ok() {
                self.leave(pack, name);
            }
        }
    }

    /// Says which segments are old, and removes the oldest until the budget is
    /// kept.
    fn tidy(&mut self, pack: &Inner) {
        self.sweep(pack);
        let budget = pack.budget.load(Relaxed);
        let mut newer = 0;
        for known in self.known.values().rev() {
            known.segment.old.store(newer > budget / 2, Relaxed);
            newer += known.size();
        }
        // others may have made room already; or they write too, which is looked at
        // with each new segment
        let writes_in = self.current.as_ref().map(|c| c.name);
        let is_new = std::mem::replace(&mut self.tidied, writes_in) != writes_in;
        let is_kept = pack.count(self.known.values()) <= budget;
        if is_kept && !is_new || self.look(pack).is_err() {
            return;
        }
        let mut total = pack.count(self.known.values());
        // those that nobody can read first, then the oldest
        let mut order: Vec<(bool, u64)> = self.known.values().map(|k| (k.end > 0, k.segment.name)).collect();
        order.sort_unstable();
        for (_, name) in order {
            if total <= budget {
                break;
            }
            // refused for those that somebody writes in, this viewer included; and
            // for those that another viewer removes, which tidies at this moment too:
            // without a look they would count as still there, and newer ones would
            // leave in their place
            if self.known.contains_key(&name) && self.remove(pack, name).is_err() {
                let _ = self.look(pack);
            }
            // (some of what it said may have been written elsewhere)
            total = pack.count(self.known.values());
        }
    }

    /// Removes the files of a segment that nobody writes in, once `before` is
    /// done: nobody else removes it meanwhile.
    fn unlink(pack: &Inner, name: u64, before: impl FnOnce() -> io::Result<()>) -> io::Result<()> {
        let index = segment::file(&pack.folder, name, "index");
        let _alone = Disk::open(&index, Way::Alone, false)?;
        before()?;
        match std::fs::remove_file(segment::file(&pack.folder, name, "data")) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
            _ => std::fs::remove_file(index),
        }
    }

    /// Removes the index of a segment that has no data, if nobody holds it.
    pub fn remove_half(pack: &Inner, name: u64) -> io::Result<()> {
        let data = segment::file(&pack.folder, name, "data");
        // (its viewer may have made them since, written there and closed)
        Self::unlink(pack, name, || match data.try_exists() {
            Ok(false) => Ok(()),
            _ => Err(io::ErrorKind::ResourceBusy.into()),
        })
    }

    /// Removes a segment, its textures and its files.
    pub fn remove(&mut self, pack: &Inner, name: u64) -> io::Result<()> {
        Self::unlink(pack, name, || {
            // another viewer may have written there since the last look; nobody does
            // now. What cannot be read at this moment may tell of textures forgotten:
            // the segment stays. (One of which nothing was ever read leaves all the
            // same: so does this one after the next start, if its disk is ill.)
            if let Some(known) = self.known.get_mut(&name) {
                let read = Self::grow(pack, known);
                if known.end > 0 {
                    read?;
                }
            }
            // (one that cannot be read now may have an older record of any texture)
            let recent = if self.knows_all { clock().saturating_sub(SETTLED) } else { 0 };
            let mut marks = self.still_needed(name, recent);
            while !marks.is_empty() {
                // (what the disk refused left a hole: nothing goes behind it, where
                // nobody would read)
                self.store(pack, &[], &queue::some_of(&mut marks), name)
                    .inspect_err(|_| self.current = None)?;
            }
            Ok(())
        })?;
        self.leave(pack, name);
        Ok(())
    }

    /// What a segment says is forgotten and has to be said again once it is
    /// gone: no other segment says so, and one holds an older record of the
    /// texture, or may get one, for what was forgotten after `recent`.
    ///
    /// Another viewer may be removing a segment that says the same at this very
    /// moment, or have removed it since the last look: so of two only the older one
    /// counts on the other, and what is said again goes to a newer one
    /// ([`Writer::store`]). The newest one that says it is always there.
    pub fn still_needed(&self, name: u64, recent: u64) -> Marks {
        let mut marks: HashMap<Id, (u64, bool)> = HashMap::new();
        for (id, stamp) in self.known.get(&name).iter().flat_map(|k| k.forgotten()) {
            let mark = marks.entry(id).or_default();
            *mark = (stamp.max(mark.0), mark.1 || stamp > recent);
        }
        if marks.is_empty() {
            return Marks::new();
        }
        for (&other, known) in self.known.iter().filter(|(n, _)| **n != name) {
            let stays = other > name;
            for (_, item) in known.sheets.iter().flat_map(|s| index::items(&s.entries)) {
                match item {
                    Item::Record(e) => {
                        if let Some(mark) = marks.get_mut(&e.id()) {
                            mark.1 |= e.stamp() <= mark.0;
                        }
                    }
                    Item::Forgotten { id, stamp } => {
                        if marks.get(&id).is_some_and(|mark| stamp > mark.0 || stays && stamp == mark.0) {
                            marks.remove(&id);
                        }
                    }
                }
            }
        }
        let needed = marks.into_iter().filter(|(_, (_, needed))| *needed);
        needed.map(|(id, (stamp, _))| (id, stamp)).collect()
    }

    /// Removes everything, what other viewers write included: they see it at
    /// their next look.
    fn clear(&mut self, pack: &Inner) -> io::Result<()> {
        self.current = None;
        // (with what an earlier one had to leave, which has no index any more)
        let mut left = segment::remove_orphans(&pack.folder);
        for name in Self::names(pack)? {
            self.leave(pack, name);
            // (data that some program holds leave the next time that all is cleared, or at
            // the next start: they have no index then)
            for kind in ["data", "index"] {
                let removed = std::fs::remove_file(segment::file(&pack.folder, name, kind));
                left += usize::from(removed.is_err_and(|e| e.kind() != io::ErrorKind::NotFound));
            }
        }
        pack.counts.left.store(left, Relaxed);
        pack.count(self.known.values());
        Ok(())
    }

    /// Has an old record that is still used copied to the front, as far as new
    /// ones pay for it: copies never write more than new textures do.
    fn renew(&mut self, pack: &Arc<Inner>, sheet: Arc<Sheet>, at: u32) {
        let id = Entry::at(&sheet.entries, at).id();
        if !self.copy(pack, sheet, at) {
            pack.queue().renewal_over(&id);
        }
    }

    /// Reads a record, for the next write. False: it is not needed, too much, or
    /// damaged (the next who reads it will say so).
    fn copy(&self, pack: &Arc<Inner>, sheet: Arc<Sheet>, at: u32) -> bool {
        let e = Entry::at(&sheet.entries, at);
        let credit = self.credit + (pack.budget.load(Relaxed) / 16) as i64;
        if i64::from(e.len()) > credit || !pack.table().is_best(&e.id(), &sheet, at) {
            return false;
        }
        let found = Found {
            pack: pack.clone(),
            sheet: sheet.clone(),
            at,
        };
        let Ok(bytes) = found.whole() else { return false };
        let sizes: Vec<u32> = e.sizes().collect();
        let new = New {
            id: e.id(),
            kind: e.kind(),
            grade: e.grade(),
            meta: e.meta(),
            sizes: &sizes,
        };
        // (`bytes` hold the pack, which would hold them for as long as they wait)
        queue::copy(pack, &new, Box::new(bytes.to_vec()), e.stamp())
    }

    /// Whether it keeps memory for the next write.
    #[cfg(test)]
    pub fn kept(&self) -> bool {
        self.block.is_some()
    }

    /// How many times the segments say that a texture is forgotten.
    #[cfg(test)]
    pub fn marks(&self) -> usize {
        self.known.values().map(|k| k.forgotten().count()).sum()
    }
}

//! What the handles and the writer of a pack share, and the index read at the
//! start.

use crate::disk::{self, Disk, speed};
use crate::inbox::Inbox;
use crate::index::{self, Entry, Item};
use crate::locks::{self, Held, TRIES, sound};
use crate::pages::Pages;
use crate::priority::{Quick, hasten};
use crate::queue::{self, Queue};
use crate::seal::Seal;
use crate::segment::{self, Known, Sheet};
use crate::silence::{Missed, Silence};
use crate::stats::{Counts, Refusal, Stats};
use crate::table::Table;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering::{Acquire, Relaxed, Release, SeqCst};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock, RwLock, RwLockReadGuard, RwLockWriteGuard, mpsc};
use std::thread::Thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// How long the index may take before what is not found counts as absent: a disk
/// that hangs must not hold back textures that the network has.
pub const PATIENCE: Duration = Duration::from_secs(2);
/// How long the disk counts as in use after a read.
const CALM: Duration = Duration::from_millis(30);
/// Entries put in the table, or taken out, under one hold of its lock: some
/// microseconds.
const AT_ONCE: usize = 64;
/// Segments opened side by side when the index is read. Their threads wait more
/// than they work: whatever guards the PC looks at a file before it is opened,
/// which took 0.6 ms on a PC at rest, and 50 to 700 with every processor taken
/// by others, 7 s once (i9-12900K, December 2026).
const READERS: usize = 32;
/// Bytes of memory kept for the next reads, at most: what twenty workers use,
/// each with a large texture.
const SPARE: usize = 32 << 20;
/// Memory of this size or more is kept. The system takes 0.1 ms to give 1.6 MB
/// that is new, a third of the time of their read; the allocator is quick for
/// less.
const LARGE: usize = 64 << 10;

/// How a pack is opened.
#[derive(Clone, Debug)]
pub struct Options {
    /// Bytes the folder may take on the disk, all viewers together.
    pub budget: u64,
    /// Bytes that may wait in memory to be written; more are not taken. At an
    /// arrival a quarter of it waits, 32 MB at most. All of it does only when the
    /// disk is slow, or when files are slow to open: with every processor taken by
    /// others, the two files of a new segment took 3 to 5 s, whatever the priority
    /// of the thread (an antivirus answers for each; i9-12900K, December 2026).
    pub waiting: usize,
    /// Past the system's cache (Windows only) or through it; None: what suits
    /// the drive, measured once for the folder.
    pub direct: Option<bool>,
    /// The name of its own threads, by which the viewer's monitor and its crash
    /// reports know them: one for each pack that is open. (Linux keeps 15 bytes.)
    pub name: &'static str,
    /// Called once by the pack's own thread, as soon as it has read the index: the
    /// viewer tells its background threads there which cores to leave to the
    /// frame. The pack sees to the priority of its own.
    pub started: Option<fn()>,
}

impl Default for Options {
    fn default() -> Options {
        Options {
            budget: 20 << 30,
            waiting: 128 << 20,
            direct: None,
            name: "aurora-texcache",
            started: None,
        }
    }
}

/// Sizes that the tests make smaller, to go through many segments without
/// writing gigabytes.
#[derive(Clone, Copy)]
pub struct Sizes {
    /// Bytes of a block of records, written in one go.
    pub block: usize,
    /// Bytes of the data of a segment, at least and at most.
    pub segment: (u64, u64),
}

impl Default for Sizes {
    fn default() -> Sizes {
        Sizes {
            block: 8 << 20,
            segment: (16 << 20, 512 << 20),
        }
    }
}

pub struct Inner {
    pub folder: PathBuf,
    pub seal: Arc<dyn Seal>,
    pub options: Options,
    pub sizes: Sizes,
    direct: OnceLock<bool>,
    /// What `Options::budget` has become.
    pub budget: AtomicU64,
    table: RwLock<Table>,
    /// All that was on the disk at the start is in the table.
    pub whole: AtomicBool,
    /// A frame could not have the table: until it can, it tries once each time.
    /// It may ask thousands of times while the thread that has it is stopped.
    stopped: AtomicBool,
    /// Whoever changes the table waits for it (for the figures alone).
    held: AtomicBool,
    queue: Mutex<Queue>,
    /// Records given that are not in these two yet.
    pub inbox: Inbox,
    /// The pack's own thread, once it runs.
    pub writer: OnceLock<Thread>,
    /// It may sleep for long: whoever gives a record wakes it.
    asleep: AtomicBool,
    /// Goes with the queue: the writer has done something, or has nothing to do,
    /// or the index is read.
    pub idle: Condvar,
    /// Memory for the next reads.
    scratch: Mutex<Vec<Pages>>,
    pub silence: Silence,
    /// The writer has memory to give back when nothing has happened for a while.
    pub kept: AtomicBool,
    /// The last stamp given.
    stamp: AtomicU64,
    /// Known once the index is read: up to which stamp those that were given
    /// before are to be given again ([`Inner::catch_up`]); 0: none.
    early: OnceLock<u64>,
    start: Instant,
    /// Reads under way.
    pub reading: AtomicUsize,
    /// When the last one ended: ms since `start`, plus one.
    read: AtomicU64,
    /// Until when nothing is written nor taken: ms since `start`.
    refused: AtomicU64,
    /// The viewer has better things to do.
    pub busy: AtomicBool,
    /// A texture was missing: the writer looks at what other viewers wrote.
    pub missed: AtomicBool,
    pub counts: Counts,
}

/// Microseconds since 1970: records do not come faster than that. (By the
/// millisecond, the last of a thousand given at once would be a second ahead of what
/// another viewer forgets after it.)
pub fn clock() -> u64 {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_micros() as u64);
    #[cfg(test)]
    let now = now + STOPPED.get();
    now
}

#[cfg(test)]
thread_local! {
    /// For how long the PC was stopped, as far as this thread can tell (µs).
    pub static STOPPED: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

impl Inner {
    pub fn new(folder: &Path, seal: Arc<dyn Seal>, options: &Options) -> Inner {
        Inner {
            folder: folder.into(),
            seal,
            options: options.clone(),
            sizes: Sizes::default(),
            direct: OnceLock::new(),
            budget: options.budget.into(),
            table: RwLock::default(),
            whole: false.into(),
            stopped: false.into(),
            held: false.into(),
            queue: Mutex::default(),
            inbox: Inbox::default(),
            writer: OnceLock::new(),
            asleep: false.into(),
            idle: Condvar::new(),
            scratch: Mutex::default(),
            silence: Silence::default(),
            kept: false.into(),
            stamp: 0.into(),
            early: OnceLock::new(),
            start: Instant::now(),
            reading: 0.into(),
            read: 0.into(),
            refused: 0.into(),
            busy: false.into(),
            missed: false.into(),
            counts: Counts::default(),
        }
    }

    pub fn table(&self) -> Held<RwLockReadGuard<'_, Table>> {
        locks::table(&self.table)
    }

    /// To change it. Meanwhile no frame gets an answer.
    pub fn table_mut(&self) -> Held<RwLockWriteGuard<'_, Table>> {
        self.held.store(true, Relaxed);
        let table = locks::table_mut(&self.table, !self.whole.load(Relaxed));
        self.held.store(false, Relaxed);
        table
    }

    pub fn queue(&self) -> Held<MutexGuard<'_, Queue>> {
        locks::mutex(&self.queue)
    }

    /// The table for a frame, and for whoever does without rather than wait.
    pub fn table_now(&self) -> Option<Held<RwLockReadGuard<'_, Table>>> {
        let stopped = self.stopped.load(Relaxed);
        let table = locks::table_now(&self.table, if stopped { 1 } else { TRIES });
        if table.is_none() != stopped {
            self.stopped.store(!stopped, Relaxed);
        }
        table
    }

    /// To change it, for who does without rather than wait.
    pub fn table_mut_now(&self) -> Option<Held<RwLockWriteGuard<'_, Table>>> {
        let table = locks::table_mut_now(&self.table);
        self.held.store(table.is_none(), Relaxed);
        table
    }

    /// The queue, and the table to change it: whoever waits for the queue does not
    /// wait for the threads that look in the table.
    pub fn both(&self) -> (Held<MutexGuard<'_, Queue>>, Held<RwLockWriteGuard<'_, Table>>) {
        loop {
            let queue = self.queue();
            if let Some(table) = self.table_mut_now() {
                return (queue, table);
            }
            drop(queue);
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    pub fn queue_now(&self) -> Option<Held<MutexGuard<'_, Queue>>> {
        locks::mutex_now(&self.queue)
    }

    /// There is something for the writer. If it is not asleep it looks again
    /// before it is, whatever it was doing: it misses nothing, without a lock.
    pub fn wake(&self) {
        if let Some(writer) = self.writer.get() {
            writer.unpark();
        }
    }

    /// The same for a record just given, which the writer finds by itself if it
    /// wakes soon: who wakes it may lose its processor to it, for 1 to 4 ms.
    pub fn wake_from_long(&self) {
        if self.asleep.swap(false, SeqCst) {
            self.wake();
        }
    }

    /// The writer has nothing to do for as long as this, or until it is woken.
    pub fn sleep(&self, time: Option<Duration>) {
        // Whoever gives a record leaves it in the inbox, then looks whether this
        // thread is asleep, which says so first, and looks in the inbox then: one
        // of the two sees what the other did.
        let long = time.is_none_or(|time| time > queue::SOON);
        self.asleep.store(long, SeqCst);
        if !long || self.inbox.is_empty() {
            match time {
                None => std::thread::park(),
                Some(time) => std::thread::park_timeout(time),
            }
        }
        self.asleep.store(false, SeqCst);
    }

    /// Whether a record of `len` bytes is taken now, or why not.
    pub fn takes(&self, len: usize) -> Result<(), Refusal> {
        self.with(self.counts.waiting.load(Relaxed), len).map(drop)
    }

    /// The same, and it is among those that wait: two threads never have the same
    /// room.
    pub fn count_in(&self, len: usize) -> Result<(), Refusal> {
        let mut why = Refusal::Slow;
        let with = |waiting| self.with(waiting, len).map_err(|refusal| why = refusal).ok();
        let counted = self.counts.waiting.try_update(Relaxed, Relaxed, with);
        counted.map(drop).map_err(|_| why)
    }

    /// Bytes that wait with `len` more, or why these are not taken.
    fn with(&self, waiting: usize, len: usize) -> Result<usize, Refusal> {
        let all = waiting.saturating_add(len);
        if !self.left_alone().is_zero() {
            Err(Refusal::Failing)
        } else if all <= self.options.waiting {
            Ok(all)
        } else if self.held.load(Relaxed) {
            Err(Refusal::Held)
        } else {
            Err(Refusal::Slow)
        }
    }

    /// The disk refused: it is left alone for this long.
    pub fn leave_alone(&self, time: Duration) {
        let end = self.start.elapsed() + time;
        self.refused.store(end.as_millis() as u64, Relaxed);
    }

    /// How long it still is.
    pub fn left_alone(&self) -> Duration {
        match self.refused.load(Relaxed) {
            0 => Duration::ZERO,
            end => Duration::from_millis(end).saturating_sub(self.start.elapsed()),
        }
    }

    /// Whether the index has been read, waiting for it `within` that time.
    pub fn wait(&self, within: Duration) -> bool {
        let whole = || self.whole.load(Acquire);
        if !whole() && !within.is_zero() {
            drop(self.queue().wait_while(&self.idle, within, |_| !whole()));
        }
        whole()
    }

    /// What is left of the time that its reading may take.
    pub fn patience(&self) -> Duration {
        PATIENCE.saturating_sub(self.start.elapsed())
    }

    /// Memory for a read of `len` bytes.
    pub fn pages(&self, len: usize) -> Pages {
        if len < LARGE {
            return Pages::new(len);
        }
        let fits = |pages: &Pages| (len..=4 * len).contains(&pages.size());
        // (another thread has it: new memory is had sooner)
        let Some(mut spare) = locks::mutex_now(&self.scratch) else {
            return Pages::new(len.next_power_of_two());
        };
        let found = spare.iter().position(fits).map(|i| spare.swap_remove(i));
        drop(spare);
        found.unwrap_or_else(|| Pages::new(len.next_power_of_two()))
    }

    /// It is no longer used: kept for the next one, or given back.
    pub fn give_back(&self, pages: Pages) {
        if pages.size() < LARGE {
            return;
        }
        let Some(mut spare) = locks::mutex_now(&self.scratch) else {
            return;
        };
        if pages.size() + spare.iter().map(Pages::size).sum::<usize>() <= SPARE {
            spare.push(pages);
        }
        drop(spare);
        self.keeps();
    }

    /// The writer has memory to give back later. (If it misses this, it does a
    /// little later still.)
    fn keeps(&self) {
        if !self.kept.swap(true, Relaxed) {
            self.wake();
        }
    }

    pub fn give_all_back(&self) {
        // (first: more may come meanwhile)
        self.kept.store(false, Relaxed);
        let all = std::mem::take(&mut *locks::mutex(&self.scratch));
        drop(all);
        if self.silence.keeps_some() {
            self.keeps();
        }
    }

    /// Reads whole pages: `len` bytes of a file, from the place `at` on.
    pub fn read(&self, from: &Disk, at: u64, len: usize) -> Result<Pages, Missed> {
        if !self.silence.is_over() {
            return Err(Missed::Silence);
        }
        let read = from.read_within(at, self.pages(len), len, self.pieces(len), self.silence.patience);
        let late = matches!(read, Err(Some(_)));
        let read = self.silence.heard(read);
        if late {
            self.keeps();
        }
        read
    }

    /// Whether the index should have been read by now.
    pub fn late(&self) -> bool {
        self.patience().is_zero()
    }

    /// A time that is never given twice, and later than all those of the pack that
    /// have been read.
    pub fn stamp(&self) -> u64 {
        let now = clock();
        let next = |last: u64| now.max(last.saturating_add(1));
        next(self.stamp.update(Relaxed, Relaxed, next))
    }

    /// The index is read, and what was given or forgotten meanwhile came after all
    /// that it tells of. The stamps do not say so if the PC's clock was set back
    /// since the last run, which left some that are still to come: then they are
    /// given again.
    ///
    /// (Those that lie between the opening and this moment are of another viewer,
    /// which writes meanwhile by the same clock: they say what came first, and what
    /// it forgets stays so.)
    fn catch_up(&self, known: &[Known]) {
        let last = known.iter().flat_map(|k| &k.sheets).map(|sheet| sheet.stamp).max();
        let is_behind = last.is_some_and(|last| last > clock());
        // (their memory goes once no lock is held)
        let mut gone = Vec::new();
        let (mut queue, mut table) = self.both();
        // (those that come from now on are later than the last one)
        let early = if is_behind { self.stamp.load(Relaxed) } else { 0 };
        let _ = self.early.set(early);
        if is_behind {
            queue.forget_again(self, &mut table);
            // (now: nobody finds in between that they are over)
            for word in self.inbox.words() {
                queue.take_word(self, &mut table, word, &mut gone);
            }
        }
    }

    /// Whether the index is still being read.
    pub fn is_early(&self) -> bool {
        self.early.get().is_none()
    }

    /// Whether this stamp was given so early that it may be behind those of the
    /// index.
    pub fn is_behind(&self, stamp: u64) -> bool {
        self.early.get().is_some_and(|&early| stamp <= early)
    }

    /// Past the system's cache or through it.
    pub fn direct(&self) -> bool {
        *self
            .direct
            .get_or_init(|| disk::DIRECT && self.options.direct.unwrap_or_else(|| speed::fast(&self.folder)))
    }

    /// The end of a read.
    pub fn read_ended(&self) {
        self.read.store(self.start.elapsed().as_millis() as u64 + 1, Relaxed);
    }

    /// No read under way nor just over, and a viewer that has nothing better to
    /// do.
    pub fn quiet(&self, now: Instant, since: Duration) -> bool {
        let read = self.read.load(Relaxed);
        let over = || now.saturating_duration_since(self.start) >= Duration::from_millis(read) + since.max(CALM);
        !self.busy.load(Relaxed) && self.reading.load(Relaxed) == 0 && (read == 0 || over())
    }

    /// Calls to have under way at once to read `len` bytes: one reader alone
    /// gets 5.8 GB/s with four of 256 KB, 3.8 with one of 1 MB; several readers
    /// keep the drive busy by themselves.
    pub fn pieces(&self, len: usize) -> usize {
        if self.reading.load(Relaxed) > 1 {
            1
        } else {
            len.div_ceil(256 << 10)
        }
    }

    /// A record whose bytes are not what was written: it goes, here and for the
    /// next start.
    pub fn lose(&self, e: &Entry) {
        self.counts.damaged.fetch_add(1, Relaxed);
        queue::forget(self, e.id(), Some(e.stamp()));
    }

    pub fn stats(&self) -> Stats {
        if let Some(table) = self.table_now() {
            self.counts.textures.store(table.len(), Relaxed);
        }
        self.counts.stats()
    }

    /// Opens a segment that is there.
    pub fn known(&self, name: u64) -> io::Result<Known> {
        Known::open(&self.folder, name, self.direct())
    }

    /// Puts the records of a sheet in the table, or takes them out, holding it
    /// for a moment at a time.
    pub fn add(&self, sheet: &Arc<Sheet>) {
        self.each(sheet, AT_ONCE, Table::add);
    }

    pub fn remove(&self, sheet: &Arc<Sheet>) {
        self.each(sheet, AT_ONCE, Table::remove);
    }

    fn each(&self, sheet: &Arc<Sheet>, at_once: usize, act: fn(&mut Table, &Arc<Sheet>, u32, Item)) {
        self.stamp.fetch_max(sheet.stamp, Relaxed);
        let mut items = index::items(&sheet.entries).peekable();
        while items.peek().is_some() {
            let mut table = self.table_mut();
            for (at, item) in items.by_ref().take(at_once) {
                act(&mut table, sheet, at, item);
            }
        }
    }

    /// Bytes that these segments take on the disk, said in the figures too.
    pub fn count<'a>(&self, all: impl IntoIterator<Item = &'a Known>) -> u64 {
        let sizes: Vec<u64> = all.into_iter().map(Known::size).collect();
        let bytes = sizes.iter().sum();
        self.counts.segments.store(sizes.len(), Relaxed);
        self.counts.bytes.store(bytes, Relaxed);
        bytes
    }

    /// Reads the index, the newest segments first and many side by side. What is
    /// found can be used as soon as it is there.
    pub fn read_index(self: &Arc<Self>) -> Vec<Known> {
        let _quick = Quick::this();
        let _told = IndexRead(self);
        let mut all = segment::list(&self.folder).unwrap_or_default();
        all.reverse();
        // a record takes 130 to 260 bytes of index
        let records = all.iter().map(|(_, bytes)| bytes >> 8).sum::<u64>().min(1 << 24);
        self.table_mut().reserve(records as usize);
        let pack = self.clone();
        let known = side_by_side(self.options.name, all, move |(name, _), bytes| {
            let mut known = pack.known(name).ok()?;
            // one that cannot be read now is empty until the next look
            let _ = known.grow(&*pack.seal, bytes);
            for sheet in &known.sheets {
                // (all at once: what is not found yet is not known in any case)
                pack.each(sheet, usize::MAX, Table::add);
            }
            Some(known)
        });
        let known: Vec<Known> = known.into_iter().flatten().collect();
        self.catch_up(&known);
        self.count(&known);
        known
    }

    #[cfg(test)]
    pub fn kept_for_reads(&self) -> usize {
        sound(self.scratch.lock()).len()
    }

    /// As if the last read were long over.
    #[cfg(test)]
    pub fn rest(&self) {
        self.read.store(0, Relaxed);
    }

    /// As if the PC's clock were so far ahead.
    #[cfg(test)]
    pub fn set_ahead(&self, time: Duration) {
        self.stamp.fetch_max(clock() + time.as_micros() as u64, Relaxed);
    }

    /// As if it were opened so much later: its index is not late until then.
    #[cfg(test)]
    pub fn opened_later(&mut self, time: Duration) {
        self.start += time;
    }

    /// As if it had been opened long ago.
    #[cfg(test)]
    pub fn opened_long_ago(&mut self) {
        self.start = self.start.checked_sub(2 * PATIENCE).expect("the PC has been on for some seconds");
    }
}

/// Says at the end that the index is read, whatever happened: nobody waits for
/// ever.
struct IndexRead<'a>(&'a Inner);

impl Drop for IndexRead<'_> {
    fn drop(&mut self) {
        // (with the lock that goes with `idle`, so that nobody misses it)
        let queue = self.0.queue();
        self.0.whole.store(true, Release);
        drop(queue);
        self.0.idle.notify_all();
    }
}

/// `work` on each of `items`, by this thread and some others, [`READERS`] at
/// most, each with memory that it keeps from one to the next. A thread that is
/// slow to start is not waited for: the others do its part. The results come in
/// any order.
fn side_by_side<T, R>(name: &str, items: Vec<T>, work: impl Fn(T, &mut Vec<u8>) -> R + Send + Sync + 'static) -> Vec<R>
where
    T: Send + 'static,
    R: Send + 'static,
{
    let count = items.len();
    let shared = Arc::new((Mutex::new(items.into_iter()), work));
    let (done, results) = mpsc::channel();
    let run = move || {
        let mut bytes = Vec::new();
        let next = || sound(shared.0.lock()).next();
        while let Some(item) = next() {
            let _ = done.send((shared.1)(item, &mut bytes));
        }
    };
    for _ in 1..count.min(READERS) {
        // (the system may have none to give)
        if let Ok(thread) = std::thread::Builder::new().name(name.into()).spawn(run.clone()) {
            hasten(&thread);
        }
    }
    run();
    // (then nothing more is sent once the others are done, one that panicked included)
    drop(run);
    results.iter().take(count).collect()
}

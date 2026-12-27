//! The disk cache of decoded textures: one pack in a few files, sealed, written
//! some seconds after they are on the screen. The standard library alone.
//!
//! A return to a known place brings back thousands of textures at once. With a
//! file for each, the time goes into opening files and into finding out which
//! ones are not there: with every processor taken, one opening took Windows up
//! to 1.26 s. Here the index is in memory, and a read is one call on a file that
//! is open already. A file for each against the pack (i9-12900K, 990 PRO, NTFS,
//! sealed at 13 GB/s, 190 KB a texture, other programs on half of the
//! processors, December 2026):
//!
//! | | files | pack |
//! |---|---|---|
//! | 2,000 textures that are not there | 3,349 ms, 22 threads | 0.010 ms, one thread |
//! | 1,500 that come back, 280 MB, 8 threads | 260 ms | 49 ms |
//! | 1,500 others, 472 MB, the files in the system's cache | 187 ms | 74 ms |
//! | 600 new ones, 171 MB, from memory to the disk | 2,547 ms | 42 ms |
//!
//! # In the viewer
//!
//! One [`Pack`] for the whole program, opened at the start and never waited for.
//! (What is to have a share of the disk of its own, such as the meshes, has a pack
//! of its own in another folder: within a budget the oldest records leave,
//! whatever they are.)
//!
//! - In a frame, [`Pack::ask_all`] for all the new textures together. `Absent`:
//!   to the network at once. `Unknown`: ask again at the next frame. `Here`: a
//!   worker calls [`Found::read`].
//! - The parts of a record are the resolutions, from the smallest to the finest:
//!   a texture seen from afar reads the first ones, some kilobytes, and the
//!   sizes of all of them are known without the disk ([`Found::size`]).
//! - After a decoding, [`Pack::put`] takes the bytes as they are, without a copy.
//!   From then on they are found and read, from memory until they are on the
//!   disk: a texture that comes back into view has not to be decoded again.
//!   [`Pack::wants`] tells beforehand whether they are worth making.
//! - A finer version of a texture replaces the coarser one ([`New::grade`]),
//!   which is not written at all when it still waits: coming closer to a texture
//!   goes through several of them within seconds.
//! - What had a file of its own until now comes in with [`Pack::put_instead_of`]:
//!   the pack removes the file at a quiet moment, once it has the record on the
//!   disk.
//! - What must not be lost is given by a thread that may wait, once there is room
//!   for it ([`Pack::wait_for_room`]).
//! - [`Pack::busy`] while there are better things to do, [`Pack::close`] at the
//!   exit.
//!
//! # On the disk
//!
//! The folder holds segments, pairs of files `<name>.data` and `<name>.index`,
//! and a note on the speed of the drive (`disk::speed`).
//!
//! - `.data`: records, each from a multiple of 16 bytes on, its parts one after
//!   the other. They are sealed by chunks that end where parts end
//!   (`index::cuts`), so that the first parts are read without the others.
//! - `.index`: sealed blocks, only ever added, that say of each record what it
//!   is, where it lies and the tags of its chunks (`index`). To open a pack is to
//!   read these files, and nothing else.
//! - A segment is full at a 64th of the budget, 16 to 512 MB. The oldest ones
//!   leave when the budget is passed. What is read in the older half is written
//!   again at the front, as many bytes as new records brought and a sixteenth of
//!   the budget at most.
//! - One viewer at a time writes in a segment, which it holds alone. Each time
//!   one begins there it adds a salt, and seals under the key that comes from it:
//!   no place is sealed twice under one key, whatever a crash left half written.
//!
//! Another format needs another magic (`index::MAGIC`): the files of the old one
//! are then nobody's, and the first to leave when room is needed.
//!
//! # What can go wrong
//!
//! What comes back is the right texture or nothing. A chunk is bound to its
//! place, its texture and the length of its record; an entry is written after
//! the bytes it tells of; what does not open is as if it had never been there.
//! Each of these has its tests, in `tests`:
//!
//! - a viewer killed or the power gone at any byte, a disk that is full at any
//!   byte, bytes that changed, files of another time or of another installation,
//!   the folder removed by hand (`damage`);
//! - a disk that hangs, in the middle of a write (`writing`), of a read
//!   (`silence`; on Windows alone can a thread leave the one it has begun) or at
//!   the start (`viewers`);
//! - several viewers on one folder, one of them killed, the better of two
//!   versions, a texture that one of them forgets, a clock that was set back since
//!   the last run (`viewers`);
//! - the budget, and what is forgotten when the segment that says so leaves
//!   (`space`).
//!
//! # What the files tell without the key
//!
//! When a viewer began to write there, how much is there, and about how many
//! textures were written at a time, hence the size of one that was written by
//! itself. Not which ones they are, nor whether two installations hold the same:
//! no id is in clear anywhere, names of files included, nor where one record
//! ends and the next begins.
//!
//! # Threads
//!
//! Any thread asks, reads and gives records. The pack's own one (`writer`) is
//! alone to change the files: it writes, looks at what other viewers did, and
//! keeps the budget. Nobody waits for it, but in [`Pack::flush`] and
//! [`Pack::close`], and whoever has the table (`table`) takes no other lock: no
//! two threads wait for each other.
//!
//! On a busy PC any thread may be stopped for seconds, a lock in hand
//! (`priority`). So a frame that asks, and a worker that gives a record, never
//! wait for one (`locks`): the worker leaves it where nobody else is (`inbox`),
//! the pack's own thread puts it in its place, and is quick where it may be
//! waited for: while it reads the index, changes the table, or writes at the
//! exit. Twenty workers below normal, 10,000 records of 190 KB in five seconds,
//! every processor wanted by others, three times (December 2026): 15 calls of
//! [`Pack::put`] over 1 ms (4 of the same threads that do nothing instead), the
//! longest 24 ms; a frame without an answer 8 times, 1.5 ms at most.
#![warn(clippy::undocumented_unsafe_blocks)]

mod disk;
mod found;
mod inbox;
mod index;
mod locks;
mod pack;
mod pages;
mod priority;
mod queue;
mod replaced;
mod seal;
mod segment;
mod silence;
mod stats;
mod table;
#[cfg(test)]
mod tests;
mod writer;

pub use found::{Answer, Found, Lent, Lost};
pub use pack::Options;
pub use queue::New;
pub use seal::{Key, Seal};
pub use stats::Stats;

use pack::Inner;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::Ordering::{Acquire, Relaxed};
use std::thread::JoinHandle;
use std::time::{Duration, Instant, SystemTime};

/// A texture, as the caller names it.
pub type Id = [u8; 16];
/// The bytes of a record, in the memory of whoever made them.
type Bytes = Box<dyn AsRef<[u8]> + Send + Sync>;

/// How long [`Pack::close`] waits for the block that is being written.
const GRACE: Duration = Duration::from_secs(1);

/// The pack of a folder, open. Several viewers may have the same folder open at
/// once.
pub struct Pack {
    inner: Arc<Inner>,
    writer: Option<JoinHandle<()>>,
}

impl Pack {
    /// Opens the pack of `folder`, which is made if it is not there. Comes back
    /// at once: the pack's own thread reads the index, some milliseconds during
    /// which what is not found yet is [`Answer::Unknown`].
    pub fn open(folder: &Path, seal: Arc<dyn Seal>, options: &Options) -> io::Result<Pack> {
        Pack::start(Inner::new(folder, seal, options))
    }

    fn start(inner: Inner) -> io::Result<Pack> {
        std::fs::create_dir_all(&inner.folder)?;
        let inner = Arc::new(inner);
        let shared = inner.clone();
        let writer = std::thread::Builder::new()
            .name(inner.options.name.into())
            .spawn(move || writer::run(&shared))?;
        Ok(Pack {
            inner,
            writer: Some(writer),
        })
    }

    /// What is known of a texture, from memory alone and without a wait, on any
    /// thread.
    pub fn ask(&self, id: &Id) -> Answer {
        let mut answers = found::answers(&self.inner, self.inner.table_now(), std::slice::from_ref(id));
        answers.next().unwrap_or(Answer::Unknown)
    }

    /// The same for many textures at once, in their order: a frame may ask for
    /// thousands.
    pub fn ask_all(&self, ids: &[Id]) -> Vec<Answer> {
        found::answers(&self.inner, self.inner.table_now(), ids).collect()
    }

    /// Whether the index has been read.
    pub fn ready(&self) -> bool {
        self.inner.whole.load(Acquire)
    }

    /// The same, waiting for it `within` that time: not in a frame.
    pub fn wait(&self, within: Duration) -> bool {
        self.inner.wait(within)
    }

    /// The best record of a texture, for a thread that may wait until it is
    /// known, two seconds at most from the opening: an index that takes longer
    /// does not hold back each texture in turn.
    pub fn find(&self, id: &Id) -> Option<Found> {
        self.find_all(std::slice::from_ref(id)).pop().flatten()
    }

    /// The same for several at once, in their order.
    pub fn find_all(&self, ids: &[Id]) -> Vec<Option<Found>> {
        // (whoever reads the index has the table for a whole segment at a time: when
        // it takes too long, the table is not waited for either)
        let known = self.wait(self.inner.patience());
        let table = if known { Some(self.inner.table()) } else { self.inner.table_now() };
        found::answers(&self.inner, table, ids).map(Answer::found).collect()
    }

    /// Whether [`Pack::put`] would take a record of this grade: to be asked
    /// before its bytes are made. No, when one as good is there or waits, or when
    /// the disk does not keep up.
    pub fn wants(&self, id: &Id, grade: u32) -> bool {
        queue::wants(&self.inner, id, grade)
    }

    /// Takes a record, whose parts are in `bytes` one after the other. From here
    /// on [`Pack::ask`] answers with it, read from this very memory until it is
    /// on the disk. A coarser record that still waits is never written.
    ///
    /// This waits neither for the disk nor for another thread. False: it is not
    /// taken, as [`Pack::wants`] says.
    pub fn put(&self, new: &New, bytes: impl AsRef<[u8]> + Send + Sync + 'static) -> bool {
        queue::put(&self.inner, new, Box::new(bytes), None)
    }

    /// [`Pack::put`], for what a file of its own has held until now, or may have:
    /// once this record is on the disk, the pack removes `file`, when there is
    /// nothing better to do. The file stays if the record cannot be written, if what
    /// answers for its texture by then is not on the disk (it has left the pack, or
    /// a finer one waits), or if somebody has written in the file since `date`. That
    /// is the date of the file when these bytes were read there, as the handle that
    /// read them tells it; or the present time, for a file that is of no use any
    /// more, whatever is in it. One that is left at the exit stays, and so does one
    /// that came to its folder after the first was removed there: the pack answers
    /// first.
    ///
    /// Only for a file that can be made or downloaded again: its date is looked at
    /// just before it goes, and what somebody writes there in between goes with it;
    /// and if the power goes, the system may not have put on the disk yet what was
    /// written last, whose file is gone.
    pub fn put_instead_of(&self, file: PathBuf, date: SystemTime, new: &New, bytes: impl AsRef<[u8]> + Send + Sync + 'static) -> bool {
        queue::put(&self.inner, new, Box::new(bytes), Some((file, date)))
    }

    /// Whether there is room for a record of `len` bytes, waiting for it `within`
    /// that time: for what must not be lost, on a thread that has nothing better to
    /// do. False counts as a record refused; at once after a write that failed.
    /// (Another thread may take the room: [`Pack::put`] has the last word.)
    pub fn wait_for_room(&self, len: usize, within: Duration) -> bool {
        queue::wait_for_room(&self.inner, len, within)
    }

    /// Every record of this texture made until now is over, those that wait to
    /// be written included: here at once, for the other viewers and the next start
    /// once that is written, some seconds later ([`Pack::flush`] tells). If the power
    /// goes, the system may not have put on the drive yet what was written last: then
    /// an older record answers again. (So does one that another viewer has just
    /// written, if the PC's clock was set back while both run: their stamps no longer
    /// tell which came first.) Not in a frame: this waits for the threads that look in
    /// the table.
    pub fn forget(&self, id: &Id) {
        queue::forget(&self.inner, *id, None);
    }

    /// Bytes the folder may take from now on. As often as one likes: nothing
    /// wakes for a budget that is the same.
    pub fn set_budget(&self, bytes: u64) {
        if self.inner.budget.swap(bytes, Relaxed) != bytes {
            self.inner.queue().tidy();
            self.inner.wake();
        }
    }

    /// The viewer says whether it has better things to do than to let the
    /// writer work.
    pub fn busy(&self, busy: bool) {
        self.inner.busy.store(busy, Relaxed);
    }

    /// Removes every texture that is there, from the disk a moment later:
    /// [`Pack::flush`] waits for that. Until then, what was just being written or read
    /// from the index may still be found. (What another viewer writes once it has
    /// looked at the folder again stays, and so does a segment of which some other
    /// program holds both files at that moment.)
    pub fn clear(&self) {
        let (mut queue, mut table) = self.inner.both();
        table.clear();
        let waited = queue.clear(&self.inner, &mut table);
        drop(table);
        drop(queue);
        self.inner.wake();
        drop(waited);
    }

    /// Writes what waits, now; false when `within` was not enough, or when the disk
    /// refused to keep what was forgotten: it is asked again later. (The records that
    /// it refused are lost, [`Stats::lost`].) True: the system has it all, and puts it
    /// on the drive by itself. What [`Pack::clear`] had to leave is in [`Stats::left`].
    pub fn flush(&self, within: Duration) -> bool {
        let mut queue = self.inner.queue();
        queue.hurry += 1;
        if let Some(writer) = &self.writer {
            queue.raise(writer);
        }
        self.inner.wake();
        let (mut queue, done) = queue.wait_while(&self.inner.idle, within, |queue| !queue.is_empty(&self.inner));
        queue.hurry -= 1;
        done && queue.has_said_all()
    }

    /// Without a wait: what is changed this very moment is said as it was the
    /// last time.
    pub fn stats(&self) -> Stats {
        self.inner.stats()
    }

    /// [`Stats::bytes`] alone.
    pub fn bytes(&self) -> u64 {
        self.inner.counts.bytes.load(Relaxed)
    }

    /// Whether the disk answers, as far as is known, for whoever could wait for
    /// a record: no, from a read that was given up (`silence`) until it is over,
    /// or until another one is good. So somebody has to try from time to time.
    /// From memory alone: a frame may ask.
    pub fn answers(&self) -> bool {
        self.inner.silence.answers()
    }

    /// Writes what waits for `within` at most, and stops: this comes back a
    /// second later at most, even from a disk that no longer answers. What is
    /// left is lost: a record will be made again one day, and a texture that was
    /// forgotten may be found again. ([`Pack::flush`] tells whether there is any.)
    pub fn close(mut self, within: Duration) {
        self.stop(within);
    }

    fn stop(&mut self, within: Duration) {
        let Some(writer) = self.writer.take() else { return };
        // (a century, for whoever says "for ever": no `Instant` can tell that)
        let end = Instant::now() + within.min(Duration::from_secs(100 * 365 * 86_400));
        let mut queue = self.inner.queue();
        queue.end = Some(end);
        queue.raise(&writer);
        drop(queue);
        self.inner.wake();
        // left to itself after that, the thread stops at its next step. (It is not
        // joined: all that it had is closed by then, but the system ends a thread
        // only once the reads that it gave up are over.)
        while !writer.is_finished() && Instant::now() <= end + GRACE {
            std::thread::sleep(Duration::from_millis(1));
        }
    }
}

/// As [`Pack::close`], for a second at most.
impl Drop for Pack {
    fn drop(&mut self) {
        self.stop(Duration::from_secs(1));
    }
}

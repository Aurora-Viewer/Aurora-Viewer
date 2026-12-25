//! What outlives a texture: the cells of its blocks, the places where textures are made, and what the workers have in hand.
//!
//! A thread keeps nothing once it has left the workshop: threads come and go, some of them once and never again. All of it is common, and
//! the large part comes straight from the system (`memory`).
//!
//! It goes back there too. What has served is taken first when something is needed, so what nobody needs is always the same: once a second,
//! all that has waited here the whole time goes, whoever works meanwhile. An arrival that goes on keeps what it uses; somebody who walks
//! about, and asks for a few textures a second, is left with what these take. And once nobody has worked for a second, everything goes.
//! Measured in December 2026: six arrivals of 2,000 textures leave 470 MB with 20 workers and 130 MB with 3; after two seconds of walking
//! 31 to 48 MB of it are left, and 11 to 21.

mod cells;
#[cfg(test)]
mod tests;
mod waiting;

pub use cells::Cells;

use super::hand::Hand;
use super::site::{Rare, Site};
use crate::file::Texture;
use crate::memory;
use cells::Lots;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;
use waiting::Waiting;

/// How long something waits before it goes back: longer than between two textures of an arrival, even on a slow line.
const PAUSE: Duration = Duration::from_secs(1);
/// Places of textures that wait: more than workers ever have open. (Threads that kept some of their own won nothing: measured in December
/// 2026, by turns, x0.94 to x0.99 of the speed.)
const MOST_SITES: usize = 512;

/// (What a panic would leave there is whole.)
pub fn lock<T>(of: &Mutex<T>) -> MutexGuard<'_, T> {
    of.lock().unwrap_or_else(PoisonError::into_inner)
}

pub struct Stock {
    cells: Mutex<Lots>,
    /// What the threads that have left had in hand.
    hands: Mutex<Waiting<Box<Hand>>>,
    sites: Mutex<Waiting<Box<Site>>>,
    /// The decoders of the files that are not for the fast path: as many as there were such files in the making at once.
    rare: Mutex<Waiting<Box<Rare>>>,
    /// What the beginnings of files say, for the textures that go on from an earlier picture.
    beginnings: Mutex<Waiting<Box<Texture>>>,
    /// Threads at work.
    at_work: AtomicUsize,
    /// Somebody has worked, or given something back, since the keeper has last looked.
    is_used: AtomicBool,
    has_keeper: AtomicBool,
    pause: Duration,
}

/// That of the program.
pub static STOCK: Stock = Stock::new(PAUSE);

impl Stock {
    pub const fn new(pause: Duration) -> Stock {
        Stock {
            cells: Mutex::new(Lots::new()),
            hands: Mutex::new(Waiting::new()),
            sites: Mutex::new(Waiting::new()),
            rare: Mutex::new(Waiting::new()),
            beginnings: Mutex::new(Waiting::new()),
            at_work: AtomicUsize::new(0),
            is_used: AtomicBool::new(false),
            has_keeper: AtomicBool::new(false),
            pause,
        }
    }

    pub fn cells(&'static self) -> Cells {
        Cells::new(&self.cells)
    }

    /// What a thread works with, for as long as `work` runs: that of the last one that has left. Whoever asks again inside (a source that
    /// decodes) gets another one. After a panic of `work` it is gone.
    pub fn with_hand<T>(&'static self, work: impl FnOnce(&mut Hand) -> T) -> T {
        self.at_work.fetch_add(1, SeqCst);
        let _at_work = AtWork(self);
        let last = lock(&self.hands).take();
        let mut hand = last.unwrap_or_else(|| Box::new(Hand::new(self)));
        let made = work(&mut hand);
        hand.tools.cells.leave();
        lock(&self.hands).put(hand);
        made
    }

    /// A place for a texture.
    pub fn site(&self) -> Box<Site> {
        let last = lock(&self.sites).take();
        last.unwrap_or_default()
    }

    /// One that is empty.
    pub fn put_site(&'static self, site: Box<Site>) {
        let mut sites = lock(&self.sites);
        let one_too_many = if sites.len() < MOST_SITES {
            sites.put(site);
            None
        } else {
            Some(site)
        };
        drop(sites);
        drop(one_too_many);
        // (a texture that somebody has kept for longer than the workers were there)
        if self.at_work.load(SeqCst) == 0 {
            self.watch()
        }
    }

    /// A decoder for a file that is not for the fast path.
    pub fn with_rare<T>(&self, work: impl FnOnce(&mut Rare) -> T) -> T {
        with_last(&self.rare, work)
    }

    /// Room for what the beginning of a file says.
    pub fn with_beginning<T>(&self, work: impl FnOnce(&mut Texture) -> T) -> T {
        with_last(&self.beginnings, work)
    }

    /// Something may go back to the system: it will, once nobody has needed it for a while. A thread that sleeps most of the time sees to
    /// it, for as long as there is something: nobody else is there to see the time pass.
    fn watch(&'static self) {
        self.is_used.store(true, SeqCst);
        if self.has_keeper.load(SeqCst) || self.has_keeper.swap(true, SeqCst) {
            return;
        }
        let keeper = std::thread::Builder::new().name("j2k at rest".into()).stack_size(128 << 10);
        if keeper.spawn(|| self.keep()).is_err() {
            self.has_keeper.store(false, SeqCst);
            self.give_back();
        }
    }

    /// What the keeper does, until nobody works any more and all is gone.
    fn keep(&self) {
        loop {
            std::thread::sleep(self.pause);
            if self.is_used.swap(false, SeqCst) || self.at_work.load(SeqCst) > 0 {
                self.give_back_unused();
                continue;
            }
            self.give_back();
            self.has_keeper.store(false, SeqCst);
            // (unless somebody has worked meanwhile, who saw that there was one)
            let is_over = !self.is_used.load(SeqCst) && self.at_work.load(SeqCst) == 0;
            if is_over || self.has_keeper.swap(true, SeqCst) {
                return;
            }
        }
    }

    /// The system has back what nobody has needed since the last time, whoever works. (What goes from one stock to another here, as the
    /// memory of a hand does, goes on to the system the next time.)
    fn give_back_unused(&self) {
        let hands = lock(&self.hands).unused();
        let sites = lock(&self.sites).unused();
        let rare = lock(&self.rare).unused();
        let beginnings = lock(&self.beginnings).unused();
        drop((hands, sites, rare, beginnings));
        let lots = lock(&self.cells).unused();
        drop(lots);
        memory::give_back_unused(|| true);
    }

    /// The system has back all that nobody uses.
    pub fn give_back(&self) {
        let hands = lock(&self.hands).all();
        let sites = lock(&self.sites).all();
        let rare = lock(&self.rare).all();
        let beginnings = lock(&self.beginnings).all();
        drop((hands, sites, rare, beginnings));
        let lots = lock(&self.cells).idle();
        drop(lots);
        memory::give_back(|| self.at_work.load(SeqCst) == 0);
    }
}

/// Does something with the last one that waits there, or with a new one. (A panic drops it: nobody knows what it is left with.)
fn with_last<T: Default, R>(waiting: &Mutex<Waiting<Box<T>>>, work: impl FnOnce(&mut T) -> R) -> R {
    let last = lock(waiting).take();
    let mut one = last.unwrap_or_default();
    let made = work(&mut one);
    lock(waiting).put(one);
    made
}

/// A thread at work.
struct AtWork(&'static Stock);

impl Drop for AtWork {
    fn drop(&mut self) {
        self.0.at_work.fetch_sub(1, SeqCst);
        self.0.watch()
    }
}

//! A disk that stops answering, for as long as it does not.
//!
//! A drive may answer nothing for tens of seconds, until the system starts it
//! again: seen on an NVMe one in December 2026, with every worker of the viewer in
//! a read. For that time what is on the disk is as if it were not there: a read
//! that has waited for a second is given up, and nothing more is asked. So a
//! worker loses a second, once, and goes on with the network.
//!
//! A read that comes back is the sign that the disk answers again. One of them may
//! never do, of a bad place that the drive tries again and again: so one more is
//! let through from time to time, and is a sign as good.
//!
//! Windows alone lets a thread leave a read that it has begun, and not in a folder
//! that it compresses or encrypts: there and on the other systems it is waited
//! for, and there is never a silence.

use crate::disk::Adrift;
use crate::locks;
use crate::pages::Pages;
use std::sync::Mutex;
use std::sync::atomic::AtomicU64;
use std::sync::atomic::Ordering::Relaxed;
use std::time::{Duration, Instant};

/// How long the disk may take to answer a read. (A hard disk that was at rest may
/// need longer to start: the network does as well meanwhile.)
const PATIENCE: Duration = Duration::from_secs(1);
/// While it does not answer, one read goes through in so long.
const PAUSE: Duration = Duration::from_secs(5);

/// Why a record is not to be had.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Missed {
    /// Its bytes are not what was written, or the disk says that it cannot read
    /// them.
    Damaged,
    /// The disk does not answer: that says nothing of the record.
    Silence,
}

pub struct Silence {
    /// Reads that were given up, and may still be under way.
    adrift: Mutex<Vec<Adrift>>,
    /// When to try again: ms since `start`. 0: the disk answers.
    again: AtomicU64,
    start: Instant,
    /// (The tests change both.)
    pub patience: Duration,
    pub pause: Duration,
}

impl Default for Silence {
    fn default() -> Silence {
        Silence {
            adrift: Mutex::default(),
            again: 0.into(),
            start: Instant::now(),
            patience: PATIENCE,
            pause: PAUSE,
        }
    }
}

impl Silence {
    /// Whether the disk answers, as far as is known: no, until a read that was
    /// given up is over, or until another one is good.
    pub fn answers(&self) -> bool {
        self.again.load(Relaxed) == 0 || self.take_back()
    }

    /// Whether the disk is to be asked.
    pub fn is_over(&self) -> bool {
        let again = self.again.load(Relaxed);
        if again == 0 || self.take_back() {
            return true;
        }
        // (one thread goes, the others see that the time is another)
        let now = self.start.elapsed().as_millis() as u64;
        now >= again && self.again.compare_exchange(again, self.next(), Relaxed, Relaxed).is_ok()
    }

    /// When to try again if the disk does not answer now.
    fn next(&self) -> u64 {
        (self.start.elapsed() + self.pause).as_millis() as u64
    }

    /// Takes note of what came of a read.
    pub fn heard(&self, read: Result<Pages, Option<Adrift>>) -> Result<Pages, Missed> {
        match read {
            Ok(pages) => {
                // (it is 0 already, most of the time)
                if self.again.load(Relaxed) != 0 {
                    self.again.store(0, Relaxed);
                }
                Ok(pages)
            }
            Err(None) => Err(Missed::Damaged),
            Err(Some(left)) => {
                // (in this order: it may be over by now, and whoever sees that takes
                // the pause back)
                self.again.store(self.next(), Relaxed);
                locks::mutex(&self.adrift).push(left);
                Err(Missed::Silence)
            }
        }
    }

    /// Whether memory is still held for reads that were given up, once that of
    /// those that are over by now is given back.
    pub fn keeps_some(&self) -> bool {
        self.take_back();
        !locks::mutex(&self.adrift).is_empty()
    }

    /// Gives back the memory of the reads that are over by now; whether there was
    /// one.
    fn take_back(&self) -> bool {
        // (another thread has them: it will tell)
        let Some(mut adrift) = locks::mutex_now(&self.adrift) else {
            return false;
        };
        let over: Vec<Adrift> = adrift.extract_if(.., |left| left.is_over()).collect();
        drop(adrift);
        if !over.is_empty() {
            self.again.store(0, Relaxed);
        }
        !over.is_empty()
    }

    /// As if the time to try again had come.
    #[cfg(all(test, windows))]
    pub fn long_ago(&self) {
        self.again.store(1, Relaxed);
    }

    /// Nobody has tried since.
    #[cfg(all(test, windows))]
    pub fn is_long_ago(&self) -> bool {
        self.again.load(Relaxed) == 1
    }
}

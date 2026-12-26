//! How a worker opens the next texture, and where it puts it.

use super::super::asked::{Asked, To};
use super::super::board::Waits;
use super::super::core_kind::CoreKind;
use super::super::hand::Tools;
use super::super::held::Held;
use super::super::machines::{LanesRule, Load};
use super::super::site::Stop;
use super::super::stay::Counted;
use super::super::stock::lock;
use super::Worker;
use crate::picture::Error;
use crate::record;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::Ordering::*;
use std::time::Instant;

/// Work that is worth calling somebody, in nanoseconds: a few times what it takes a thread to wake up.
pub const WORTH: usize = 150_000;
/// What a byte of a block takes, in nanoseconds.
pub const BYTE: usize = 45;
/// Blocks from which on a texture is on the board even when nobody is idle; and one that somebody looks at.
const LARGE: usize = 64;
const SPLIT: usize = 8;
/// Strips from which on a texture that comes from its record is on the board even when nobody is idle: whoever has nothing more to do later
/// finds some of them there.
///
/// Measured in December 2026 on 2,000 real textures, all from their records, 20 workers, BC7, by turns: if each worker makes its own and
/// takes strips of others only when nothing waits any more, all are there after 42 ms, and the most urgent tenth after 0.7 on average; if
/// the strips go before the next texture, 55 and 2.3; if nothing is shared, 69 instead of 47. 8, 4 or 2 make no difference.
const HIGH: usize = 8;
/// What each worker may spend on later textures while an earlier one has blocks to start, in nanoseconds. The lanes want many blocks, and
/// the headers of a file take next to nothing (`HEADERS`); but a texture that comes from its record is made when it is opened, like one of
/// a single colour, and brings no block; and a disk takes its time.
///
/// Measured in December 2026, 4 workers, a file with a thousand records behind it: there after 197 ms without a limit, after 4 to 6 with
/// this one. An arrival of 2,000 textures, nine in ten from their records, 20 workers, by turns: the most urgent tenth after 0.96 ms on
/// average instead of 3.7, for 4 % more processor time, since fewer blocks go in the lanes together. A third or three times as much makes
/// no difference.
pub const SPARE: u64 = 300_000;
const HEADERS: u64 = 20_000;
/// Blocks that count as open for each worker when the lanes are at work, and when they are not: a little less than there are, for the small
/// cores have fewer of them and end them sooner.
const OPEN_IN_LANES: usize = 28;
const OPEN: usize = 7;

/// What came of asking the source for a texture.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Next {
    /// It has blocks to start.
    Blocks,
    /// It is made already, or somebody else's business.
    Made,
    /// Something else goes first now, though there may be others.
    Later,
    Nothing,
}

impl Next {
    /// One was opened, and nothing stands against another one.
    pub fn is_open(self) -> bool {
        matches!(self, Next::Blocks | Next::Made)
    }
}

impl Worker<'_> {
    /// Opens the next texture of the source. `waits`: the oldest one that has blocks to start; it lets the workers spend `spare`
    /// nanoseconds each on others that nobody looks at.
    pub(super) fn open_next(&mut self, waits: Option<Waits>, spare: u64) -> Next {
        if self.is_asked_for() {
            return Next::Nothing;
        }
        let is_too_long = |(_, then): Waits| {
            let workers = self.shop.workers.load(Relaxed) as u64;
            self.shop.spent.load(Relaxed).saturating_sub(then) > spare * workers
        };
        let holds = self.in_machine.has_blocks();
        let would_wait = || (holds || waits.is_some()) && self.ask(|source| source.slow()).unwrap_or(false);
        if waits.is_some_and(is_too_long) || would_wait() {
            // (it has something to do, and does not leave)
            self.has_begun = true;
            return Next::Later;
        }
        let begin = Instant::now();
        let asked = self.ask(|source| {
            let (key, order) = source.next()?;
            let number = self.shop.opened.fetch_add(1, Relaxed) + 1;
            Some(Asked::new(order, To::Source(key), number))
        });
        let Some(asked) = asked.flatten() else {
            return Next::Nothing;
        };
        self.has_begun = true;
        let is_soon = asked.is_soon();
        let had_news = std::mem::take(&mut self.has_news);
        self.open(asked);
        let has_blocks = self.has_news;
        self.has_news |= had_news;
        // the system may have moved this thread to the other kind of core
        self.is_to_stop |= CoreKind::here() != self.core;
        if !is_soon {
            let took = begin.elapsed().as_nanos() as u64;
            let own = if has_blocks { took.saturating_sub(HEADERS) } else { took };
            self.shop.spent.fetch_add(own, Relaxed);
        }
        if has_blocks {
            return Next::Blocks;
        }
        // A thousand like this one in a row would hold up the blocks in the machine; and if nobody looks at it, the strips of a file too,
        // that is nearly there, and a block on the shelf.
        let do_others_wait = || self.shop.board.signals.ready_of_files() > 0 || self.shop.shelf.count() > 0;
        if holds || !is_soon && do_others_wait() {
            Next::Later
        } else {
            Next::Made
        }
    }

    /// Reads the headers of a texture and puts it where its work will be found: on the board, or here (`has_news`: there are blocks to
    /// start). Gives it if it is on the board, or if it is one that is made step by step after all the others.
    pub(super) fn open(&mut self, asked: Asked) -> Option<Held> {
        let is_soon = asked.is_soon();
        let work = estimate(&asked);
        let idle = if work >= 2 * WORTH && !asked.is_late {
            self.crowd.idle()
        } else {
            0
        };
        let shop = self.shop;
        let coming = (idle > 0).then(|| Counted::new(&shop.opening));
        // whoever is called now is awake when the headers are read
        let called = idle.min(work / WORTH);
        if called > 0 {
            self.crowd.invite(called);
        }

        let mut site = Held::new(shop.stock);
        let alone = site.alone().expect("nobody else knows it yet");
        let bounds = shop.bounds(&asked);
        let read = catch_unwind(AssertUnwindSafe(|| alone.open(&asked, bounds, self.tools)));
        match read {
            Ok(Ok(())) => {}
            Ok(Err(Stop::Never(error))) => {
                self.tell(asked.to, Err(error));
                return None;
            }
            Ok(Err(Stop::Later)) => {
                // (its memory serves for the next one)
                drop(site);
                let asked = Asked { is_late: true, ..asked };
                if !self.is_for_one {
                    shop.behind.put(asked);
                    return None;
                }
                // This thread has nothing else to do. (The general decoder makes the pixels right there, and does not trip: this does not
                // come back here with the lock.)
                let _turn = lock(&shop.callers);
                return self.open(Asked { by_general: true, ..asked });
            }
            Err(_) => {
                // what this thread keeps may be in any state
                *self.tools = Tools::new(shop.stock);
                self.tell(asked.to, Err(Error::Damaged("the headers made the decoder panic")));
                return None;
            }
        }
        alone.spent = shop.spent.load(Relaxed);
        alone.crew = shop.workers.load(Relaxed) + called;
        let (crew, load, strips) = (alone.crew, alone.load(), alone.strips_of_record());
        if alone.is_made() {
            self.end(&site);
            return None;
        }
        if asked.is_late && !self.is_for_one {
            return Some(site);
        }
        self.has_news |= load.blocks > 0;

        // From its record: whoever opens it makes it, at once, one strip after the other. Others may come and take some, and have to if
        // blocks in the machine of this worker would wait for all of it.
        let holds = self.in_machine.has_blocks();
        let are_strips_shared = strips > 1 && (idle > 0 || is_soon || holds || strips >= HIGH);
        let are_blocks_shared = load.blocks >= LARGE || idle > 0 && load.blocks > 1 || is_soon && load.blocks >= SPLIT && crew > 1;
        if are_strips_shared || are_blocks_shared {
            // (few hands and many blocks: the lanes are the faster way for that one too)
            let is_rush = is_soon && !LanesRule::is_plenty(load.each(crew));
            let site = self.put_up(site, is_rush, if is_rush { crew } else { crew * self.open_each() });
            drop(coming);
            if are_strips_shared && !holds {
                self.make_ready(&site);
            }
            return Some(site);
        }
        if is_soon {
            self.decode_by_hand(&site, usize::MAX);
        } else if load.blocks == 0 {
            self.make_ready(&site);
        } else {
            self.own_load += load;
            self.own.push_back(site);
        }
        None
    }

    /// Somebody has nothing to do: there may be something for him here.
    pub(super) fn hand_out(&mut self) {
        if self.has_own() && (self.shop.looking.load(Relaxed) > 0 || self.crowd.idle() > 0) {
            self.share_own();
        }
    }

    /// The textures that only this worker knows go on the board, but for those of whose blocks somebody has some.
    pub(super) fn share_own(&mut self) {
        let open = self.open_each() * self.shop.workers.load(Relaxed);
        for mut site in std::mem::take(&mut self.own) {
            if site.alone().is_none() {
                self.own.push_back(site);
                continue;
            }
            let load = site.load();
            self.own_load -= load;
            // (it has failed meanwhile, in the hands of someone who went on with a block of it: nobody would take it down from the board)
            if load.blocks > 0 {
                self.put_up(site, false, open);
            }
        }
        if self.own.is_empty() {
            self.own_load = Load::default();
        }
    }

    /// That texture goes on the board. `open`: how many blocks are open at the same time in the whole workshop, about.
    fn put_up(&self, mut site: Held, is_rush: bool, open: usize) -> Held {
        let alone = site.alone().expect("nobody else knows it yet");
        alone.share(&self.shop.board.signals, is_rush, open);
        self.shop.board.put_up(site.clone());
        site
    }

    /// Blocks that each worker has open, as far as this one can tell from what it does itself; a small core tells nothing of the others.
    fn open_each(&self) -> usize {
        if self.is_in_lanes || self.core == CoreKind::Small {
            OPEN_IN_LANES
        } else {
            OPEN
        }
    }
}

/// What a texture costs, in nanoseconds, before anything is read but its size: `BYTE` for each byte of its blocks, of which there is one a
/// pixel at most, and 4.5 a pixel for all the rest, the blocks of a record too.
pub fn estimate(asked: &Asked) -> usize {
    let bytes = asked.from.bytes();
    let side = |side: u32| (side.unbounded_shr(asked.discard) as usize).max(1);
    let (width, height) = size_of(bytes);
    let pixels = side(width) * side(height);
    let decoded = if record::Start::marks(bytes) { 0 } else { bytes.len().min(pixels) };
    decoded * BYTE + pixels.min(1 << 26) * 9 / 2
}

/// Width and height of the whole picture; anything if this is no file of ours.
fn size_of(bytes: &[u8]) -> (u32, u32) {
    if let Some(record) = record::head(bytes) {
        return (record.width as u32, record.height as u32);
    }
    let Some(start) = bytes.first_chunk::<24>() else {
        return (0, 0);
    };
    let long = |at: usize| u32::from_be_bytes([start[at], start[at + 1], start[at + 2], start[at + 3]]);
    (long(8).saturating_sub(long(16)), long(12).saturating_sub(long(20)))
}

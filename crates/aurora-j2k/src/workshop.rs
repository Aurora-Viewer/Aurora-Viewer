//! The workshop: textures from their bytes to RGBA8, mips and BC7, by as many threads as there are.
//!
//! All workers run the same loop: the next block of the textures that are open, the most urgent first, or of a new one.
//! - A large texture is on the *board*, and all the workers that are there share it: it is over long before one worker alone would have
//!   made it, and the next one follows. A small one stays with the worker that opened it: three blocks are not worth a word to the others.
//! - On the board every block has its *hour*: a long one takes ten times the time of a short one, and starts that much earlier, before
//!   blocks of strips and textures that are more urgent, so that all those of a strip end together (`site::plan`).
//! - A strip is made as soon as it can be, by whoever looks for a block next, unless somebody has nothing else to do.
//! - A texture that comes from its record has no blocks to start, only strips, and is made much sooner than from its file (3.6 times at
//!   full size, 16 times at 1/8): whoever opens it makes it at once. A large one is on the board as well, for those who find nothing else.
//! - The next textures are opened before the last ones are started, for the lanes want many blocks at once. But a texture in front does not
//!   wait for those behind it: while it has blocks to start, each worker spends a fraction of a millisecond on later ones, no more
//!   (`worker::opening`).
//! - A block whose samples are all alike is told without being decoded (`one_value`).
//! - When there are blocks enough, they go into the *lanes* of the worker, that ask for a block when they have room for one: the lanes stay
//!   full from one texture to the next, however small, and run dry when nothing waits any more. With fewer blocks, and for short ones on
//!   the small cores, another machine has 16 of them open at a time, and asks for more in the same way. The last few are decoded one by
//!   one.
//! - When nothing is left to start, the lanes empty one by one, and their last blocks, often long ones, would hold the worker as long as if
//!   they were full. So once those who have nothing to do can take them all, they leave, in the middle of a pass, for the *shelf*, and go
//!   on in the hands of whoever is free: nothing is decoded twice, and all workers end together.
//! - A picture far larger than the others, and a file made up to take a lot of memory, come *after all the others*, one at a time
//!   (`behind`): a worker who has found nothing else to do makes a block or a piece of it, then looks around again.
//! - A block spends milliseconds in the lanes, among many others. A texture that somebody looks at (`Want::soon`) does not go there:
//!   whoever sees it decodes its blocks one by one, between two blocks of his lanes, that wait meanwhile. Unless it has blocks enough for
//!   the lanes of every worker: they are the faster way for that one too.
//!
//! # Why it holds
//! - *Nobody uses a texture that is gone.* Whoever works on one holds it (`held`): its bytes, its memory and its counters live as long as
//!   he does. The memory serves again for whoever finds that he was the last.
//! - *Nobody waits.* A worker that finds nothing to take leaves (after a moment, if others are about to give something). The one that ends
//!   the last piece of a texture gives it away, whoever it is.
//! - *Nothing is forgotten.* A piece becomes ready through a worker, and no worker leaves before it has found that no piece is ready on the
//!   board, or in the textures that only it knows, after the last thing it did. So what is ready always has somebody who will look
//!   (`tests::whoever_leaves_forgets_nothing` goes through every order of these steps). The same goes for the blocks of the shelf: whoever
//!   put some there finds them again before it leaves, unless others took them; and for what comes after all the others: whoever has made a
//!   step of it looks there again.
//! - *Nobody holds a lock for long*: the board's is held to look through a few textures, never during any work.

mod asked;
mod behind;
mod board;
mod core_kind;
mod hand;
mod held;
mod machines;
mod made;
mod one_value;
mod order;
mod shared;
mod shelf;
mod signals;
mod site;
mod source;
mod stay;
mod stock;
#[cfg(test)]
mod tests;
mod worker;

pub use made::{Made, Picture, Record};
pub use order::{Bytes, Order, Want};
pub use source::{Crowd, Nobody, Source};

use crate::picture::Error;
use asked::{Asked, To, Waiter};
use behind::Queue;
use board::Board;
use shelf::Shelf;
use site::Bounds;
use stay::{Counted, Stay};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering::*};
use std::time::{Duration, Instant};
use stock::{STOCK, Stock};
use worker::Worker;

/// How long a worker without anything to do looks whether the others give something, as long as something is about to come. Whatever comes
/// later calls somebody (`Worker::call_more`).
///
/// Measured in December 2026 at the pace of the network (2,000 textures at 300 Mbit/s, 20 workers, by turns): 20 microseconds take 1.08
/// times less processor time than 150, and nine textures in ten are there after 0.50 ms instead of 0.44.
const STAY: Duration = Duration::from_micros(20);
/// The same for the caller of [`Workshop::one`], who has nothing else to do and is not woken up in no time.
const WAIT: Duration = Duration::from_micros(150);

/// What the workers share. One does for the whole program; everyone who works in it gives the same source.
pub struct Workshop {
    stock: &'static Stock,
    /// The large textures that are not over.
    board: Board,
    /// Large textures whose headers are being read: they are on the board in a moment.
    opening: AtomicUsize,
    /// Textures that the source has given; and the nanoseconds that all workers have spent on more than their headers.
    opened: AtomicUsize,
    spent: AtomicU64,
    /// Workers inside; those that decode on a small core; those that look for something to do; those whose lanes are at work, who have
    /// blocks to give.
    workers: AtomicUsize,
    on_small_cores: AtomicUsize,
    looking: AtomicUsize,
    in_lanes: AtomicUsize,
    /// Those that look at the board once more before they leave ([`Stay`]).
    staying: AtomicUsize,
    /// Blocks out of the lanes.
    shelf: Shelf,
    /// What comes after all the others. And the turn of those that the callers of [`Workshop::one`] make themselves.
    behind: Queue,
    callers: Mutex<()>,
    /// What a texture may take, and what those may that are made one at a time.
    usual_bounds: Bounds,
    late_bounds: Bounds,
    /// Blocks leave the lanes whenever they may.
    #[cfg(test)]
    is_restless: bool,
    /// A panic comes with that one of the blocks in hand, the next one being number 1.
    #[cfg(test)]
    panics_at: AtomicUsize,
}

impl Default for Workshop {
    fn default() -> Workshop {
        Workshop::with(&STOCK, Bounds::USUAL, Bounds::MOST)
    }
}

impl Workshop {
    pub fn new() -> Workshop {
        Workshop::default()
    }

    /// A worker has one more block in hand, for a machine or by itself: where the panics come that the tests ask for.
    #[cfg(test)]
    fn has_block_in_hand(&self) {
        assert!(self.panics_at.fetch_sub(1, Relaxed) != 1, "on purpose, with a block in hand");
    }

    fn with(stock: &'static Stock, usual_bounds: Bounds, late_bounds: Bounds) -> Workshop {
        Workshop {
            stock,
            board: Board::default(),
            opening: AtomicUsize::new(0),
            opened: AtomicUsize::new(0),
            spent: AtomicU64::new(0),
            workers: AtomicUsize::new(0),
            on_small_cores: AtomicUsize::new(0),
            looking: AtomicUsize::new(0),
            in_lanes: AtomicUsize::new(0),
            staying: AtomicUsize::new(0),
            shelf: Shelf::default(),
            behind: Queue::default(),
            callers: Mutex::new(()),
            usual_bounds,
            late_bounds,
            #[cfg(test)]
            is_restless: false,
            #[cfg(test)]
            panics_at: AtomicUsize::new(0),
        }
    }

    /// What a worker does: takes textures from `source` and makes them, with whoever is there, until there is nothing to take, or until it
    /// is asked for elsewhere. `crowd` is asked for more hands when a large texture comes. A panic of either stops there.
    pub fn work(&self, source: &dyn Source, crowd: &dyn Crowd) {
        let (_inside, mut stay) = (Counted::new(&self.workers), Stay::new(&self.staying));
        self.stock.with_hand(|hand| {
            let mut worker = Worker::new(self, source, crowd, &mut hand.tools);
            let mut looking = None;
            loop {
                if worker.is_called_away() {
                    worker.put_back();
                    if stay.goes() {
                        break;
                    }
                }
                if worker.decode(&mut hand.machines) || worker.help() || worker.make_late() {
                    looking = None;
                    continue;
                }
                let (since, _looks) = looking.get_or_insert_with(|| (Instant::now(), Counted::new(&self.looking)));
                if self.is_something_coming() && since.elapsed() <= STAY {
                    spin();
                    continue;
                }
                // (it still has textures of its own if it was asked for elsewhere just when it looked for a block, and no more a moment
                // later)
                if stay.ends(|| !worker.has_own() && self.has_nothing_to_do()) {
                    break;
                }
                looking = None;
            }
        })
    }

    /// Makes one texture before all the others, and waits for it. This thread works on that one only. (A file that takes more memory than
    /// any texture of the grid may have to wait for others.)
    pub fn one(&self, order: Order, crowd: &dyn Crowd) -> Result<Made, Error> {
        let waiter = Waiter::new();
        let asked = Asked::new(order, To::Caller(waiter.clone()), 0);
        let _inside = Counted::new(&self.workers);
        self.stock.with_hand(|hand| {
            let mut worker = Worker::for_one(self, crowd, asked, &mut hand.tools);
            let mut since = None;
            while !waiter.is_there() {
                if worker.decode(&mut hand.machines) || worker.help() {
                    since = None;
                } else if since.get_or_insert_with(Instant::now).elapsed() <= WAIT {
                    spin();
                } else {
                    // the others have the rest in hand: the last of them wakes this thread
                    waiter.sleep();
                }
            }
        });
        waiter.take()
    }

    /// Something may come in a moment: a large texture that is being opened, blocks that others have in their lanes, pieces that wait for
    /// their last blocks. No more workers wait for these than there are: when textures come one by one, as they do from the network, a
    /// quarter of the time of all workers went in there.
    fn is_something_coming(&self) -> bool {
        self.opening.load(Acquire) > 0 || self.in_lanes.load(Relaxed) > 0 || self.looking.load(Relaxed) <= self.board.coming()
    }

    /// A worker finds nothing here: it may leave, even if it is the last one.
    fn has_nothing_to_do(&self) -> bool {
        self.shelf.count() == 0 && !self.behind.has_more() && !self.board.has_work()
    }

    /// What a texture may take.
    fn bounds(&self, asked: &Asked) -> Bounds {
        if asked.is_late {
            self.late_bounds
        } else if asked.is_soon() {
            // (what somebody looks at does not wait for being large)
            Bounds {
                texels: usize::MAX,
                ..self.usual_bounds
            }
        } else {
            self.usual_bounds
        }
    }
}

/// A moment, for the other threads of the core.
fn spin() {
    for _ in 0..16 {
        std::hint::spin_loop();
    }
}

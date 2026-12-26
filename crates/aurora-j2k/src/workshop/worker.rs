//! One worker: which block it decodes next, and how.
//!
//! Where it finds them is in `opening` (the textures of the source) and `feed` (what its machine asks for); what it does once some are
//! over, in `pieces`.

mod feed;
mod opening;
mod pieces;
#[cfg(test)]
mod tests;

use super::Workshop;
use super::asked::Asked;
use super::board::{Look, Waits};
use super::core_kind::CoreKind;
use super::hand::Tools;
use super::held::Held;
use super::machines::{LanesRule, Load, Machines, SEVERAL_FROM};
use super::shelf::Loose;
use super::site::Site;
use super::source::{Crowd, Nobody, Source};
use super::stay::Counted;
use crate::block::{Feed, Job};
use crate::lanes::Begun;
use crate::single::{self, OpenBlock};
use feed::InMachine;
use opening::{Next, SPARE};
use std::collections::VecDeque;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::Ordering::*;

/// Blocks of a texture of the board decoded one by one before the worker looks around again.
const AGAIN: usize = 16;
/// How many small textures a worker may open past the first one of the board: they pass before it, for they are over in no time and it
/// takes everybody a while.
const PASS: usize = 4;

pub struct Worker<'w> {
    shop: &'w Workshop,
    source: &'w dyn Source,
    crowd: &'w dyn Crowd,
    tools: &'w mut Tools,
    /// It is there for one texture only: `wanted`, if the others know it too.
    is_for_one: bool,
    wanted: Option<Held>,
    /// Textures that only this worker knows and that have blocks to start, the most urgent first; and all these blocks.
    own: VecDeque<Held>,
    own_load: Load,
    in_machine: InMachine,
    /// The kind of core that this thread was on when it chose how to decode, and when the lanes are the way there.
    core: CoreKind,
    lanes: Option<LanesRule>,
    is_in_lanes: bool,
    /// The machine gets no more blocks: another one suits those that wait, or this thread has moved to the other kind of core.
    is_to_stop: bool,
    /// The source has given something since the blocks in sight were last counted.
    has_news: bool,
    /// It has started something.
    has_begun: bool,
    /// It leaves: the blocks in its machine go to the others.
    is_leaving: bool,
}

impl<'w> Worker<'w> {
    pub fn new(shop: &'w Workshop, source: &'w dyn Source, crowd: &'w dyn Crowd, tools: &'w mut Tools) -> Worker<'w> {
        Worker {
            shop,
            source,
            crowd,
            tools,
            is_for_one: false,
            wanted: None,
            own: VecDeque::new(),
            own_load: Load::default(),
            in_machine: InMachine::default(),
            core: CoreKind::Large,
            lanes: None,
            is_in_lanes: false,
            is_to_stop: false,
            has_news: false,
            has_begun: false,
            is_leaving: false,
        }
    }

    /// One that makes this texture only.
    pub fn for_one(shop: &'w Workshop, crowd: &'w dyn Crowd, asked: Asked, tools: &'w mut Tools) -> Worker<'w> {
        let mut worker = Worker::new(shop, &Nobody, crowd, tools);
        worker.is_for_one = true;
        worker.wanted = worker.open(asked);
        worker
    }

    /// It is asked for elsewhere, and others stay here.
    pub fn is_called_away(&self) -> bool {
        self.shop.staying.load(Relaxed) > 1 && self.is_asked_for()
    }

    fn is_asked_for(&self) -> bool {
        self.ask(|source| source.leaves()).unwrap_or(false)
    }

    /// Asks the source. `None`: it panicked.
    fn ask<T>(&self, question: impl FnOnce(&dyn Source) -> T) -> Option<T> {
        catch_unwind(AssertUnwindSafe(|| question(self.source))).ok()
    }

    /// How many of those who may come have nothing to do. A panic there counts as nobody: this worker may have a texture in hand, which goes
    /// on.
    fn idle(&self) -> usize {
        catch_unwind(AssertUnwindSafe(|| self.crowd.idle())).unwrap_or(0)
    }

    /// Calls so many of them. (After a panic they do not come, which they never have to.)
    fn invite(&self, count: usize) {
        _ = catch_unwind(AssertUnwindSafe(|| self.crowd.invite(count)));
    }

    /// There are textures that only this worker knows.
    pub fn has_own(&self) -> bool {
        !self.own.is_empty()
    }

    /// It leaves: these go to the others.
    pub fn put_back(&mut self) {
        self.share_own();
        // (one of whose blocks somebody else has cannot go on the board any more: it ends here)
        while let Some(site) = self.take_own() {
            self.decode_by_hand(&site, usize::MAX);
        }
    }

    /// Decodes blocks, in the way that suits their number and this core. False: there was none, not on the shelf either.
    pub fn decode(&mut self, machines: &mut Machines) -> bool {
        self.core = CoreKind::here();
        self.lanes = machines.lanes_rule(self.core);
        (self.is_to_stop, self.has_news, self.has_begun) = (false, true, false);
        let shop = self.shop;
        let _on_small_core = (self.core == CoreKind::Small).then(|| Counted::new(&shop.on_small_cores));
        if self.are_for_lanes() {
            self.run(machines, true);
            if self.has_begun {
                return true;
            }
        }
        if self.has_loose() || machines.have_several() && self.are_several() {
            self.run(machines, false);
            return self.has_begun;
        }
        self.hurry();
        self.help();
        if let Some(site) = self.find() {
            self.decode_by_hand(&site, if site.is_shared() { AGAIN } else { usize::MAX });
        }
        self.has_begun
    }

    /// The lanes, or the machine for a few blocks, until they have nothing left. Only the latter takes blocks from the shelf.
    fn run(&mut self, machines: &mut Machines, in_lanes: bool) {
        self.is_in_lanes = in_lanes;
        let shop = self.shop;
        let _in_lanes = in_lanes.then(|| Counted::new(&shop.in_lanes));
        // SAFETY: the cells come from `Feed::cell`: each is that of its block alone until the block is over.
        let run = catch_unwind(AssertUnwindSafe(|| unsafe { machines.feed(in_lanes, self) }));
        self.is_in_lanes = false;
        if run.is_err() {
            // (the texture that it took blocks from as well: one of them may have been on its way in)
            *machines = Machines::new();
            self.give_up_machine();
        }
        self.let_current_go();
    }

    /// The lanes are not at work, though there are blocks enough for them now, that suit them.
    fn are_for_lanes(&mut self) -> bool {
        let Some(rule) = self.lanes.filter(|_| self.has_news && !self.is_in_lanes) else {
            return false;
        };
        // (no more textures are opened than it takes to see that their blocks are short)
        let sight = self.in_sight(|load| rule.is_settled(load));
        rule.suits(sight)
    }

    /// There are blocks enough to have several open. (Whoever waits for one texture wants its last block soon, and an open one is a slow
    /// one.)
    fn are_several(&mut self) -> bool {
        !self.is_for_one && self.in_sight(|load| load.blocks >= SEVERAL_FROM).blocks >= SEVERAL_FROM
    }

    /// What there is to start for this worker. Textures are opened until that `is_enough`, as long as there are some and the others can
    /// wait.
    fn in_sight(&mut self, is_enough: impl Fn(Load) -> bool) -> Load {
        if self.is_for_one {
            let of = |site: &Held| site.load().each(site.hands.load(Relaxed).max(site.crew));
            return self.wanted.as_ref().map_or(Load::default(), of);
        }
        loop {
            let look = self.look();
            let mut sight = self.own_load;
            sight += look.share;
            self.has_news = false;
            if is_enough(sight) {
                return sight;
            }
            // the texture that it takes blocks from, those that only it knows, those of the board
            let current = self.in_machine.current().filter(|site| site.has_blocks());
            let first = current.or(self.own.front()).map(|site| site.waits());
            match self.open_next(first.into_iter().chain(look.oldest).min(), SPARE) {
                Next::Blocks | Next::Made => {}
                Next::Later => {
                    self.has_news = true;
                    return sight;
                }
                Next::Nothing => return sight,
            }
        }
    }

    fn look(&self) -> Look {
        self.shop.board.look(self.shop.workers.load(Relaxed))
    }

    /// The texture that the next blocks come from. `None`: there is none.
    fn find(&mut self) -> Option<Held> {
        loop {
            // what only this worker knows goes first: nobody else will do it
            if let Some(site) = self.take_own() {
                return Some(site);
            }
            if self.is_for_one {
                return self.wanted.clone().filter(|site| site.has_blocks());
            }
            let look = self.look();
            let is_board_first = LanesRule::is_plenty(look.share) || look.oldest.is_some_and(|oldest| !self.lets_pass(oldest));
            if is_board_first || !self.open_next(look.oldest, SPARE).is_open() {
                return if self.takes_late_ones() { look.last } else { look.first };
            }
        }
    }

    /// The first of the textures that only this worker knows.
    fn take_own(&mut self) -> Option<Held> {
        let site = self.own.pop_front()?;
        // (one that has failed meanwhile has nothing to start any more, and was counted with what it had)
        if self.own.is_empty() {
            self.own_load = Load::default();
        } else {
            self.own_load -= site.load();
        }
        Some(site)
    }

    /// Not many textures have been opened since that one.
    fn lets_pass(&self, (number, _): Waits) -> bool {
        self.shop.opened.load(Relaxed).saturating_sub(number) < PASS * self.shop.workers.load(Relaxed)
    }

    /// The lanes of a small core are at work: a block takes twice the time there, so it is one of a texture that is due later. (Else the
    /// most urgent tenth of an arrival at full size comes after 23 ms instead of 15.)
    fn takes_late_ones(&self) -> bool {
        self.core == CoreKind::Small && self.is_in_lanes
    }

    /// Decodes blocks of that texture one by one, so many at most, and makes its pieces as they become ready. (Only those that nobody waits
    /// for let others pass: so this never goes deeper into itself.)
    fn decode_by_hand(&mut self, site: &Held, most: usize) {
        {
            let _hand = Counted::new(&site.hands);
            for _ in 0..most {
                if !site.asked().is_soon() {
                    self.hurry();
                }
                if site.is_shared() && self.is_called_away() {
                    break;
                }
                let Some(block) = site.take() else { break };
                if !self.decode_now(site, block) {
                    break;
                }
                self.make_ready(site);
                self.call_more();
            }
        }
        self.make_ready(site);
    }

    /// Decodes a block on this thread, before anything else. False: its texture cannot be made that way.
    fn decode_now(&mut self, site: &Held, block: u32) -> bool {
        self.has_begun = true;
        let map = catch_unwind(AssertUnwindSafe(|| {
            #[cfg(test)]
            self.shop.has_block_in_hand();
            // SAFETY: the caller holds the texture.
            let mut job = unsafe { site.job(block) };
            if let Some(map) = site.at_hand(block, &job, self.tools) {
                return Some(map);
            }
            job.out = site.cell(block, &mut self.tools.cells);
            // SAFETY: the cell is this block's until it is over.
            unsafe { self.tools.one.block(&job) }
        }));
        self.end_block(site, block, map.ok().flatten())
    }

    /// That block is over on this thread. No `map`: it could not be decoded, and nobody knows what the decoder is left with. False: its
    /// texture cannot be made that way.
    fn end_block(&mut self, site: &Held, block: u32, map: Option<u64>) -> bool {
        let Some(map) = map else {
            self.tools.one = single::Decoder::new();
            if site.give_up() {
                self.end(site);
            }
            return false;
        };
        site.end_block(block, map, self.tools);
        true
    }

    /// Nobody is free for the blocks of the shelf: the longest one goes on here at once.
    fn take_over(&mut self) {
        if self.shop.shelf.count() == 0 || self.shop.looking.load(Relaxed) > 0 {
            return;
        }
        let Some(Loose { site, block, begun }) = self.shop.shelf.pick(self.whose()) else {
            return;
        };
        self.has_begun = true;
        let out = site.cell(block, &mut self.tools.cells);
        // SAFETY: the texture is held here.
        let job = Job {
            out,
            ..unsafe { site.job(block) }
        };
        let mut rest = Rest {
            begun: Some((begun, job)),
            map: None,
        };
        // SAFETY: the cell is this block's until it is over.
        let run = catch_unwind(AssertUnwindSafe(|| unsafe { self.tools.one.feed(&mut rest) }));
        if self.end_block(&site, block, rest.map.filter(|_| run.is_ok())) && !site.is_shared() {
            self.make_ready(&site);
        }
    }

    /// The texture whose blocks it takes from the shelf. `None`: any.
    fn whose(&self) -> Option<&Held> {
        self.wanted.as_ref().filter(|_| self.is_for_one)
    }

    /// There are blocks on the shelf that this worker may take.
    fn has_loose(&self) -> bool {
        self.shop.shelf.has_one_of(self.whose())
    }

    /// Blocks of the textures that somebody looks at, before all the rest. The next ones of the source may be looked at too: the small
    /// ones, that are over in no time, pass before a large one.
    fn hurry(&mut self) {
        while !self.is_for_one && self.shop.board.signals.rush.load(Relaxed) > 0 && !self.is_called_away() {
            let has_work = |site: &Site| site.has_blocks() || site.is_from_record() && site.has_pieces();
            let Some(site) = self.shop.board.find(|site| site.is_rush() && has_work(site)) else {
                return;
            };
            if !self.lets_pass(site.waits()) || !self.open_next(Some(site.waits()), 0).is_open() {
                self.decode_by_hand(&site, usize::MAX);
            }
        }
    }
}

/// A block that another machine has begun, for the decoder of single ones to end.
struct Rest<'a> {
    begun: Option<(Begun, Job<'a>)>,
    map: Option<u64>,
}

impl<'a> Feed<'a> for Rest<'a> {
    fn next(&mut self) -> Option<(u32, Job<'a>)> {
        None
    }
    fn resume(&mut self, block: &mut OpenBlock) -> Option<(u32, Job<'a>, usize)> {
        let (begun, job) = self.begun.take()?;
        Some((0, job, begun.open(block)))
    }
    fn done(&mut self, _tag: u32, map: u64) {
        self.map = Some(map)
    }
    fn refused(&mut self, _tag: u32) {}
}

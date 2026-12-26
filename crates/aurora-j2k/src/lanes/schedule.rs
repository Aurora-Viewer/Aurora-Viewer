//! Which block is where: the lanes get a new one as long as there are some, and each goes from one kind of pass to the next until its end.

use super::begun::{Begun, Leaving, complete};
use super::close;
use super::in_flight::InFlight;
use super::refinement::Refiner;
use super::registers::{Kind, inlined};
use super::round::{self, Units};
use super::unit::lanes_of;
use crate::block::{Feed, Job};
use crate::single::Decoder;
use crate::single::close::Depth;
use crate::single::passes::{CLEANUP, FIRST_PASS, REFINEMENT};
use std::collections::VecDeque;
use std::ops::{Index, IndexMut};

/// Blocks in flight at most. With 32 lanes, some 110 are when the units and the refiner have what they need: 64 left lanes empty, and more
/// than 96 were a little better than 96. With 16, 56 went as fast as 64 and more, in less memory (December 2026).
const fn slots(lanes: usize) -> usize {
    if lanes > 16 { 128 } else { 56 }
}
/// The bytes of the longest segment that is taken. The memory of a stream stays with its slot, so that a file could make all of them grow:
/// one that is longer goes to `single`. None of 137,000 real blocks was, and 14 planes that cost all their bits make less than half of it.
pub const LONGEST: usize = 16 << 10;
/// Blocks of so few samples go to `single` as well: a lane would spend more time on the changes of their passes than on their decisions.
/// With 32 lanes, it is x0.94 of the time where they are many, in the small sizes of lossless textures, and the same elsewhere; from 64
/// samples on, the small sizes of the others lose, up to x1.12. With 16 lanes, which gain less, 64 are 1 to 3 % better than 16 at all small
/// sizes, 128 the same, and 256 worse (December 2026).
const fn tiny(lanes: usize) -> usize {
    if lanes > 16 { 16 } else { 64 }
}
/// Once nothing is left to start and so few blocks are in flight, `single` ends them. A round of the two units takes the time of some
/// thirty decisions made one by one, however few it brings. Measured in December 2026 by lists of 32 to 512 blocks at three sizes: with 32
/// lanes, the same time from 24 to 40, within 2 %; with 16, 24 are the best or within 2 % of it, but for lists of 48 blocks of 190 bytes,
/// which would rather have 32 (5 %).
const fn last(lanes: usize) -> usize {
    if lanes > 16 { 32 } else { 24 }
}

/// The blocks in flight, by number. The memory of one is made when it is first needed.
#[derive(Default)]
pub struct Slots(Vec<Option<Box<InFlight>>>);

impl Slots {
    #[cfg(test)]
    pub fn of(blocks: Vec<Option<Box<InFlight>>>) -> Slots {
        Slots(blocks)
    }
    /// The memory of that one leaves with the block.
    pub fn take(&mut self, number: u16) -> Box<InFlight> {
        self.0[usize::from(number)].take().expect("a block in flight")
    }
}
impl Index<u16> for Slots {
    type Output = InFlight;
    fn index(&self, number: u16) -> &InFlight {
        self.0[usize::from(number)].as_deref().expect("a block in flight")
    }
}
impl IndexMut<u16> for Slots {
    fn index_mut(&mut self, number: u16) -> &mut InFlight {
        self.0[usize::from(number)].as_deref_mut().expect("a block in flight")
    }
}

pub struct Schedule<K: Kind> {
    blocks: Slots,
    free: Vec<u16>,
    /// Blocks that wait for a lane, before a significance pass and before a clean-up.
    waiting: [VecDeque<u16>; 2],
    refiner: Refiner<K>,
    /// The block of the lanes that serve nobody, which have its address. (So it is in a `Vec`: a `Box` that is moved would claim to be the
    /// only way to it.)
    _nobody: Vec<InFlight>,
}

/// What a call brings: where the blocks come from, and what is known of them.
pub struct Batch<'f, 'a> {
    feed: &'f mut dyn Feed<'a>,
    single: &'f mut Decoder,
    /// The job of each block in flight, under the number that the feed knows it by.
    jobs: Vec<Option<(u32, Job<'a>)>>,
    /// A block has come or gone since the lanes were last filled.
    pub news: bool,
    /// The feed had nothing when it was last asked. It is asked again once a block is over.
    dry: bool,
}

impl<'f, 'a> Batch<'f, 'a> {
    /// For lanes of that kind.
    pub fn new<K: Kind>(feed: &'f mut dyn Feed<'a>, single: &'f mut Decoder) -> Self {
        Batch {
            feed,
            single,
            jobs: vec![None; slots(K::LANES)],
            news: true,
            dry: false,
        }
    }
}

impl<K: Kind> Schedule<K> {
    const SLOTS: usize = slots(K::LANES);
    const LAST: usize = last(K::LANES);
    const TINY: usize = tiny(K::LANES);

    /// For these units, whose lanes have no block.
    pub fn new(units: &mut Units<K>) -> Schedule<K> {
        let mut nobody = vec![*InFlight::new()];
        let at = nobody.as_mut_ptr();
        for unit in [&mut units.significance, &mut units.cleanup] {
            unit.paths.nobody(K::LANES, at);
        }
        Schedule {
            blocks: Slots::default(),
            free: Vec::new(),
            waiting: Default::default(),
            // SAFETY: the units have the registers of a `K`.
            refiner: unsafe { Refiner::new() },
            _nobody: nobody,
        }
    }

    /// Decodes what the feed gives, until it gives nothing more and all blocks are over.
    ///
    /// # Safety
    /// The cells of the batch are as `Lanes::feed` asks. The units are those that `self` was made for.
    pub unsafe fn run(&mut self, units: &mut Units<K>, batch: &mut Batch) {
        loop {
            if batch.news {
                // SAFETY: asked of the caller.
                unsafe { self.fill_lanes(units, batch) }
            }
            let [significance, cleanup] = [units.significance.live, units.cleanup.live].map(|live| live.count_ones() as usize);
            if significance + cleanup == 0 {
                debug_assert!(self.free.len() == self.blocks.0.len());
                return;
            }
            if batch.dry {
                let shared = batch.feed.share();
                if shared || significance + cleanup + self.refiner.len() <= Self::LAST {
                    // SAFETY: asked of the caller.
                    unsafe { self.leave(units, batch, shared) }
                    continue;
                }
            }
            // A round of both takes 1.75 times that of one: a unit that has less than three quarters of the blocks of the other waits for
            // more.
            // SAFETY: asked of the caller.
            unsafe {
                if 4 * cleanup < 3 * significance {
                    round::one::<K, false>(units, self, batch);
                } else if 4 * significance < 3 * cleanup {
                    round::one::<K, true>(units, self, batch);
                } else {
                    round::both(units, self, batch);
                }
            }
        }
    }

    /// Gives blocks to the lanes that have none.
    ///
    /// # Safety
    /// That of [`Schedule::run`].
    #[inline(never)]
    pub unsafe fn fill_lanes(&mut self, units: &mut Units<K>, batch: &mut Batch) {
        let work = inlined(
            #[inline(always)]
            move || {
                // SAFETY: asked of the caller.
                unsafe { self.fill_lanes_here(units, batch) }
            },
        );
        // SAFETY: the units have the registers of a `K`.
        unsafe { K::with(work) }
    }
    /// # Safety
    /// That of [`Schedule::fill_lanes`].
    #[inline(always)]
    unsafe fn fill_lanes_here(&mut self, units: &mut Units<K>, batch: &mut Batch) {
        while batch.news {
            batch.news = false;
            // SAFETY: asked of the caller.
            unsafe {
                self.fill_unit::<false>(units, batch);
                self.fill_unit::<true>(units, batch);
            }
            // The refinements wait until there are enough of them to fill their lanes. Once nothing is left to start, a block that waits
            // there is one that the lanes here lack: they go as soon as more of them wait than are at work here
            let live = (units.significance.live.count_ones() + units.cleanup.live.count_ones()) as usize;
            let (waiting, last) = (self.refiner.len(), batch.dry || live == 0);
            if waiting >= K::LANES || last && waiting > live {
                // SAFETY: asked of the caller.
                unsafe {
                    for number in self.refiner.run(&mut self.blocks, last) {
                        self.route(batch, number);
                    }
                }
            }
        }
    }

    /// The same for one unit. New blocks begin with a clean-up.
    ///
    /// # Safety
    /// That of [`Schedule::run`].
    #[inline(always)]
    unsafe fn fill_unit<const CLEANUP: bool>(&mut self, units: &mut Units<K>, batch: &mut Batch) {
        loop {
            let (unit, known) = units.of(CLEANUP);
            if unit.live.count_ones() as usize == K::LANES {
                return;
            }
            let waiting = self.waiting[usize::from(CLEANUP)].pop_front();
            // SAFETY: asked of the caller.
            let Some(number) = waiting.or_else(|| if CLEANUP { unsafe { self.open(batch) } } else { None }) else {
                return;
            };
            let lane = unit.live.trailing_ones() as usize;
            let block = &mut self.blocks[number];
            unit.enter(lane, number, block);
            // SAFETY: asked of the caller; the block stays in its box, and nothing here touches it before its lane has left it.
            unsafe {
                if !unit.begin_pass::<CLEANUP>(&known.tables, lane, block) {
                    self.pass_over::<CLEANUP>(units, lane, batch);
                }
            }
        }
    }

    /// Opens the next block, if there is one and room for it.
    ///
    /// # Safety
    /// That of [`Schedule::run`].
    #[inline(never)]
    unsafe fn open(&mut self, batch: &mut Batch) -> Option<u16> {
        let work = inlined(
            #[inline(always)]
            move || {
                // SAFETY: asked of the caller.
                unsafe { self.open_here(batch) }
            },
        );
        // SAFETY: the refiner has the registers of a `K`.
        unsafe { K::with(work) }
    }
    /// # Safety
    /// That of [`Schedule::open`].
    #[inline(always)]
    unsafe fn open_here(&mut self, batch: &mut Batch) -> Option<u16> {
        while !batch.dry && (!self.free.is_empty() || self.blocks.0.len() < Self::SLOTS) {
            let Some((tag, mut job)) = batch.feed.next() else {
                batch.dry = true;
                break;
            };
            if !job.in_bounds() {
                batch.feed.refused(tag);
                continue;
            }
            if job.data.len() > LONGEST || usize::from(job.w) * usize::from(job.h) <= Self::TINY {
                if job.out.is_null() {
                    job.out = batch.feed.cell(tag);
                }
                // SAFETY: asked of the caller.
                let map = unsafe { batch.single.block(&job) };
                batch.feed.done(tag, map.expect("a job within its bounds"));
                continue;
            }
            let number = self.free.pop().unwrap_or_else(|| {
                self.blocks.0.push(None);
                self.blocks.0.len() as u16 - 1
            });
            let block = self.blocks.0[usize::from(number)].get_or_insert_with(InFlight::new);
            // SAFETY: the refiner has the registers of a `K`.
            unsafe { block.open::<K>(&job) }
            batch.jobs[usize::from(number)] = Some((tag, job));
            return Some(number);
        }
        None
    }

    /// Some lanes have found no tile in eight stripes: their passes are over, but for a few.
    ///
    /// # Safety
    /// That of [`Schedule::run`]; the lanes have blocks, and have just left their tiles.
    #[inline(never)]
    pub unsafe fn passes_over<const CLEANUP: bool>(&mut self, units: &mut Units<K>, lanes: u32, batch: &mut Batch) {
        let work = inlined(
            #[inline(always)]
            move || {
                // SAFETY: asked of the caller.
                unsafe { self.passes_over_here::<CLEANUP>(units, lanes, batch) }
            },
        );
        // SAFETY: the units have the registers of a `K`.
        unsafe { K::with(work) }
    }
    /// # Safety
    /// That of [`Schedule::passes_over`].
    #[inline(always)]
    unsafe fn passes_over_here<const CLEANUP: bool>(&mut self, units: &mut Units<K>, lanes: u32, batch: &mut Batch) {
        for lane in lanes_of(lanes) {
            let (unit, known) = units.of(CLEANUP);
            // SAFETY: asked of the caller.
            unsafe {
                if !unit.look_further::<CLEANUP>(&known.tables, lane) {
                    self.pass_over::<CLEANUP>(units, lane, batch);
                }
            }
        }
    }

    /// # Safety
    /// That of [`Schedule::passes_over`].
    #[inline(never)]
    unsafe fn pass_over<const CLEANUP_UNIT: bool>(&mut self, units: &mut Units<K>, lane: usize, batch: &mut Batch) {
        let work = inlined(
            #[inline(always)]
            move || {
                // SAFETY: asked of the caller.
                unsafe { self.pass_over_here::<CLEANUP_UNIT>(units, lane, batch) }
            },
        );
        // SAFETY: the units have the registers of a `K`.
        unsafe { K::with(work) }
    }
    /// # Safety
    /// That of [`Schedule::pass_over`].
    #[inline(always)]
    unsafe fn pass_over_here<const CLEANUP_UNIT: bool>(&mut self, units: &mut Units<K>, lane: usize, batch: &mut Batch) {
        let (unit, _) = units.of(CLEANUP_UNIT);
        let number = unit.numbers[lane];
        let block = &mut self.blocks[number];
        unit.leave_block(lane, block);
        if block.next % 3 == CLEANUP {
            // SAFETY: the units have the registers of a `K`.
            unsafe { block.add_new::<K>(block.next) }
        }
        block.next += 1;
        // SAFETY: asked of the caller.
        unsafe { self.route(batch, number) }
    }

    /// A block goes where its next pass is, or is over.
    ///
    /// # Safety
    /// That of [`Schedule::run`].
    unsafe fn route(&mut self, batch: &mut Batch, number: u16) {
        batch.news = true;
        match self.blocks[number].kind() {
            Some(REFINEMENT) => self.refiner.push(number),
            Some(kind) => self.waiting[usize::from(kind == CLEANUP)].push_back(number),
            None => {
                let (tag, mut job) = batch.jobs[usize::from(number)].take().expect("a block in flight has its job");
                if job.out.is_null() {
                    job.out = batch.feed.cell(tag);
                }
                let block = &mut self.blocks[number];
                if block.end > FIRST_PASS && (block.end - 1) % 3 != CLEANUP {
                    // (its last pass is not a clean-up)
                    // SAFETY: the refiner has the registers of a `K`.
                    unsafe { block.add_new::<K>(block.end) }
                }
                let block = &self.blocks[number];
                // SAFETY: asked of the caller.
                let map = unsafe {
                    if block.source.broken {
                        batch.single.block(&job).expect("a job within its bounds")
                    } else {
                        close::samples::<K>(block, Depth::of(&job), job.out)
                    }
                };
                self.free.push(number);
                batch.feed.done(tag, map);
                batch.dry = false;
            }
        }
    }

    /// The blocks in flight leave, each with the tile that its pass goes on with: for other threads if the feed has asked for them, or
    /// else, as the last ones, for `single`, which has sixteen open at a time. At the edge of a tile, all are out within 25,000 cycles; at
    /// that of a pass, the longest one would keep the lanes running nearly empty for half a million.
    ///
    /// # Safety
    /// That of [`Schedule::run`].
    #[cold]
    unsafe fn leave(&mut self, units: &mut Units<K>, batch: &mut Batch, shared: bool) {
        let mut blocks: Vec<(u16, usize)> = Vec::with_capacity(Self::SLOTS);
        for waiting in &mut self.waiting {
            blocks.extend(waiting.drain(..).map(|number| (number, 0)));
        }
        if shared {
            blocks.extend(self.refiner.waiting.drain(..).map(|number| (number, 0)));
        }
        // SAFETY: asked of the caller.
        unsafe {
            round::halt::<K, false>(units);
            round::halt::<K, true>(units);
            for unit in [&mut units.significance, &mut units.cleanup] {
                for lane in lanes_of(unit.live) {
                    let number = unit.numbers[lane];
                    blocks.push((number, unit.paths.tile(lane) + 1));
                    unit.leave_block(lane, &mut self.blocks[number]);
                }
            }
            // (a refinement has no tile to be left at)
            let refined = self.refiner.run(&mut self.blocks, true);
            blocks.extend(refined.into_iter().map(|number| (number, 0)));
        }
        self.free.extend(blocks.iter().map(|(number, _)| number));
        for (number, tile) in &blocks {
            // SAFETY: the units have the registers of a `K`.
            unsafe { complete::<K>(&mut self.blocks[*number], *tile) }
        }
        if shared {
            for (number, tile) in blocks {
                let (tag, _) = batch.jobs[usize::from(number)].take().expect("a block in flight has its job");
                batch.feed.begun(tag, Begun::new(self.blocks.take(number), tile));
            }
        } else {
            let mut leaving = Leaving {
                blocks,
                slots: &mut self.blocks,
                jobs: &mut batch.jobs,
                feed: &mut *batch.feed,
            };
            // SAFETY: asked of the caller.
            unsafe { batch.single.feed(&mut leaving) }
        }
        (batch.dry, batch.news) = (false, true);
    }
}

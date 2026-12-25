//! One texture in the making, shared by all who work on it: from its blocks to RGBA8, mips and BC7.
//!
//! The work past the blocks is cut into pieces that wait for each other only where they must (`pieces`). Whoever ends the last thing that a
//! piece waits for makes it ready, and whoever is free takes it. The cut depends on the picture alone, and a piece gives the same bytes
//! whoever makes it: so does the texture, whatever the number of threads.
//!
//! Each part of a texture has a file, with the counters that pass its memory from one thread to the next: the order in which the blocks
//! start (`plan`), where their samples are (`places`), the pixels (`pixels`) and what their alpha is like (`alphas`), the BC7 blocks
//! (`packs`), the record for the caller's cache (`keeping`). Its headers are read, and its work is cut, in `opening`; the pieces are made
//! in `making`.
//!
//! A texture that comes from its record has no blocks to decode: its strips read theirs themselves, on the way.

mod alphas;
mod keeping;
mod making;
mod opening;
mod packs;
mod pieces;
mod pixels;
mod places;
mod plan;
mod rare;
mod room;
#[cfg(test)]
mod tests;

pub use opening::{Bounds, Stop};
pub use rare::Rare;

use super::asked::Asked;
use super::hand::Tools;
use super::machines::Load;
use super::made::{Picture, Record};
use super::one_value;
use super::order::Want;
use super::signals::Signals;
use super::stock::Cells;
use crate::bands::Class;
use crate::block::{Cell, Job};
use crate::file::{InRecord, Texture};
use alphas::Alphas;
use keeping::Keeping;
use packs::Packs;
use pieces::{Pieces, has_whole_blocks};
use pixels::{Pixels, SMALLEST};
use places::Places;
use plan::Plan;
use std::ptr::null_mut;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::*};
use std::sync::{Arc, OnceLock};

/// The place where a texture is made. Its memory serves for the next one.
#[derive(Default)]
pub struct Site {
    // What whoever opens it writes, before anybody else knows it.
    /// Its number in this program; 0 for none. By it a thread knows that its strips are those of this texture.
    id: u64,
    asked: Option<Asked>,
    way: Way,
    /// The headers, the blocks and the strips. They count for nothing once the general decoder has made the pixels.
    texture: Texture,
    /// The blocks that an earlier picture has left, and where its record has them.
    known: Vec<InRecord>,
    has_alpha_channel: bool,
    discard: u32,
    is_complete: bool,
    /// How many will work on it, as far as one could tell when it was opened.
    pub crew: usize,
    /// What the workers had spent on others when it was opened (`Workshop`).
    pub spent: u64,
    is_shared: bool,
    rush: Rush,

    // What its pieces share.
    plan: Plan,
    places: Places,
    pieces: Pieces,
    /// Strips that are still to be made.
    strips_left: AtomicUsize,
    pixels: Pixels,
    alphas: Alphas,
    packs: Packs,
    keeping: Keeping,
    class: OnceLock<Class>,
    one_colour: OnceLock<[u8; 4]>,
    /// Workers that have blocks of it in their machine, or that take some.
    pub hands: AtomicUsize,
}

/// How the pixels are made.
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
enum Way {
    /// From the blocks of a file, by the fast path.
    #[default]
    File,
    /// From a record: the strips read the blocks.
    Record,
    /// By the general decoder, all at once.
    General,
}

/// A texture on the board that goes before all the others, for as long as it has something to start.
#[derive(Default)]
struct Rush {
    counted: Option<Arc<Signals>>,
    is_over: AtomicBool,
}

impl Rush {
    fn begin(&mut self, signals: &Arc<Signals>) {
        signals.rush.fetch_add(1, Relaxed);
        (self.counted, self.is_over) = (Some(signals.clone()), AtomicBool::new(false));
    }

    fn end(&self) {
        if let Some(signals) = &self.counted
            && !self.is_over.swap(true, Relaxed)
        {
            signals.rush.fetch_sub(1, Relaxed);
        }
    }
}

impl Site {
    /// What the last texture has left goes. Nobody else holds this one.
    pub fn clear(&mut self, cells: &mut Cells) {
        debug_assert_eq!(*self.hands.get_mut(), 0, "whoever has blocks of it holds it");
        debug_assert!(
            !self.pieces.are_over() || self.places.are_empty(),
            "the last strip that reads a block closes it"
        );
        self.rush.end();
        self.rush.counted = None;
        self.places.clear(cells);
        self.plan.set(std::iter::empty());
        self.pieces.clear();
        self.pixels.clear();
        self.packs.clear();
        self.keeping.set(false, 0);
        self.known.clear();
        (self.class, self.one_colour) = Default::default();
        self.is_shared = false;
        // (last: the jobs of the blocks lead into these bytes)
        self.asked = None;
    }

    fn want(&self) -> Want {
        self.asked.as_ref().map_or(Want::default(), |asked| asked.want)
    }

    /// The file or the record.
    fn bytes(&self) -> &[u8] {
        self.asked.as_ref().map_or(&[], |asked| asked.from.bytes())
    }

    /// Strips that are cut out of it: none if its pixels came all at once.
    fn strip_count(&self) -> usize {
        if self.way == Way::General { 0 } else { self.texture.strips().len() }
    }

    // --- what the workers ask

    /// What the workshop was asked for.
    pub fn asked(&self) -> &Asked {
        self.asked.as_ref().expect("a texture that is open")
    }

    /// Its place, and what the workers had spent on others when it was opened.
    pub fn waits(&self) -> (usize, u64) {
        (self.asked().number, self.spent)
    }

    /// It goes on the board, known to others from now on. `is_rush`: before everything. `open`: how many blocks will be open at the same
    /// time in the whole workshop, about.
    pub fn share(&mut self, signals: &Arc<Signals>, is_rush: bool, open: usize) {
        if self.way == Way::File {
            self.plan.by_hours(self.texture.strips(), open, &signals.clock);
        }
        self.pieces.count_in(signals, self.is_from_record());
        if is_rush && (self.is_from_record() || self.has_blocks()) {
            self.rush.begin(signals);
        }
        self.is_shared = true;
    }

    pub fn is_shared(&self) -> bool {
        self.is_shared
    }

    /// It goes before all the others.
    pub fn is_rush(&self) -> bool {
        self.rush.counted.is_some()
    }

    pub fn is_by_general(&self) -> bool {
        self.way == Way::General
    }

    /// Its blocks are read, not decoded: there are only strips to make.
    pub fn is_from_record(&self) -> bool {
        self.way == Way::Record
    }

    /// Strips that are made from its record.
    pub fn strips_of_record(&self) -> usize {
        if self.is_from_record() { self.strip_count() } else { 0 }
    }

    /// It was made while it was read, for it has one colour: no piece will ever end it.
    pub fn is_made(&self) -> bool {
        self.pieces.all().is_empty()
    }

    /// Somebody has seen to it that it is over, whole or not.
    pub fn is_over(&self) -> bool {
        self.is_made() || self.pieces.is_told()
    }

    pub fn is_broken(&self) -> bool {
        self.pieces.is_broken()
    }

    // --- its blocks

    /// Some block is not started yet.
    pub fn has_blocks(&self) -> bool {
        self.plan.has_blocks()
    }

    /// Those that are not started yet.
    pub fn load(&self) -> Load {
        self.plan.load()
    }

    /// The hour at which its next block should start, on the board. The end of times: it has none.
    pub fn hour(&self) -> i64 {
        self.plan.hour()
    }

    /// The next block, for the caller alone.
    pub fn take(&self) -> Option<u32> {
        let (block, is_last) = self.plan.take()?;
        if is_last {
            self.rush.end();
        }
        Some(block)
    }

    /// That block, without its cell.
    ///
    /// # Safety
    /// It is used only for as long as the caller holds the texture.
    pub unsafe fn job(&self, block: u32) -> Job<'static> {
        let job = self.texture.job(self.bytes(), block as usize, null_mut());
        // SAFETY: its bytes are those of the file, or of a block that came in several parts; the texture has both, and moves or frees
        // neither before its last holder has gone.
        unsafe { std::mem::transmute::<Job<'_>, Job<'static>>(job) }
    }

    /// Bytes of a block.
    pub fn length_of(&self, block: u32) -> usize {
        self.texture.blocks()[block as usize].length as usize
    }

    /// The cell of a block that is about to be written.
    pub fn cell(&self, block: u32, cells: &mut Cells) -> *mut Cell {
        self.places.open(block, cells)
    }

    /// The samples of a block, in its cell, with their map, if no decoder is needed: an earlier picture has left them, or they are all
    /// alike. `None`: it is to be decoded, and has no cell yet.
    pub fn at_hand(&self, block: u32, job: &Job, tools: &mut Tools) -> Option<u64> {
        let Tools { reader, cells, .. } = tools;
        if let Some(form) = self.known_form(block) {
            let cell = self.places.open(block, cells);
            // SAFETY: the cell is this block's until it is over.
            let map = reader.read(form, job.planes, unsafe { &mut *cell });
            if map.is_none() {
                self.places.close(block as usize, cells);
            }
            return map;
        }
        let value = one_value::value(job)?;
        let out = self.places.open(block, cells);
        // SAFETY: as above.
        Some(unsafe { one_value::fill(&Job { out, ..*job }, value) })
    }

    /// A block as an earlier picture has left it.
    fn known_form(&self, block: u32) -> Option<&[u8]> {
        let place = self.known.get(block as usize)?;
        let (record, _) = self.asked().earlier.as_ref()?;
        place.of(record.bytes())
    }

    /// A block is over: whoever waits for it may go on.
    pub fn end_block(&self, block: u32, map: u64, tools: &mut Tools) {
        let blocks = self.texture.blocks();
        // SAFETY: its decoder has just written it, and those that wait for it do not know yet.
        let is_last = unsafe {
            self.keeping
                .add(blocks, block as usize, self.places.cell(block), map, &mut tools.form)
        };
        if is_last {
            self.pieces.free_record();
        }
        let ready = |strip| self.pieces.free(strip);
        self.places.end(block, &blocks[block as usize], map, &mut tools.cells, ready);
    }

    // --- its pieces

    /// Some piece may be taken.
    pub fn has_pieces(&self) -> bool {
        self.pieces.has_ready()
    }

    /// Pieces that nobody has taken, ready or not.
    pub fn coming(&self) -> usize {
        self.pieces.coming()
    }

    /// The first piece that is ready, for the caller alone.
    pub fn claim(&self) -> Option<usize> {
        self.pieces.claim()
    }

    /// One that reads what piece `last`, which the caller has just made, wrote or read: it is still in his caches.
    pub fn claim_near(&self, last: usize) -> Option<usize> {
        self.pieces.claim_near(last)
    }

    /// It will never be whole. True: it is up to the caller to say so.
    #[must_use]
    pub fn give_up(&self) -> bool {
        self.plan.stop();
        self.rush.end();
        self.pieces.give_up()
    }

    // --- what comes out

    /// What was made. `None` before it is over, or if it never will be.
    pub fn picture(&self) -> Option<Picture<'_>> {
        if !self.pieces.are_over() {
            return None;
        }
        let one_colour = self.one_colour.get().copied();
        let made = self.pixels.levels();
        // (every texel and every block of a picture of one colour are the same: the first ones do for 4 x 4 texels)
        let is_small = self.want().small_flat && one_colour.is_some() && has_whole_blocks(&made[0]);
        let levels = if is_small { &SMALLEST[..] } else { made };
        let last = levels.last()?;
        Some(Picture {
            levels,
            // SAFETY: all the pieces are over.
            pixels: unsafe { self.pixels.bytes(last.start + last.bytes()) }?,
            // SAFETY: as above.
            packed: unsafe { self.packs.bytes(packs::size_of_all(levels)) },
            alpha: *self.class.get()?,
            has_alpha_channel: self.has_alpha_channel,
            discard: self.discard,
            is_complete: self.is_complete,
            one_colour,
        })
    }

    /// Its record, for whoever asks first, once it is over.
    pub fn take_record(&self) -> Option<Record> {
        self.keeping.take()
    }
}

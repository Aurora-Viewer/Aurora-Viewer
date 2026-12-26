//! What the machine of a worker asks for: its next block, and where blocks go that leave it.

#[cfg(test)]
mod tests;

use super::super::held::Held;
use super::super::shelf::Loose;
use super::Worker;
use crate::block::{Cell, Feed, Job};
use crate::lanes::Begun;
use crate::single::OpenBlock;
use std::sync::atomic::Ordering::*;

/// Blocks that a worker takes from a texture before it looks at the board again, for one that should start sooner elsewhere.
const RUN: usize = 8;
/// Blocks that the machine for a few of them has open at a time.
const SEVERAL: usize = 16;
/// Bits of a tag that are the number of the block. The others are the place of its texture.
const BLOCK_BITS: u32 = 24;

/// The textures whose blocks are in the machine.
#[derive(Default)]
pub struct InMachine {
    /// Each keeps its place for as long as it has blocks there: their tags lead to it.
    places: Vec<Option<Place>>,
    /// Blocks there, of all of them.
    blocks: usize,
    /// The place of the texture that the next blocks come from, for so many more.
    current: Option<usize>,
    run: usize,
}

struct Place {
    site: Held,
    blocks: usize,
    /// The machine takes blocks of it. Otherwise it only goes on with some from the shelf, and what there is to start in that texture is
    /// the business of whoever has put them there.
    has_started: bool,
}

impl InMachine {
    pub fn has_blocks(&self) -> bool {
        self.blocks > 0
    }

    /// The texture that the next blocks come from.
    pub fn current(&self) -> Option<&Held> {
        self.places[self.current?].as_ref().map(|place| &place.site)
    }

    /// The place of a texture, a new one if it has none yet.
    fn place_of(&mut self, site: Held) -> usize {
        let is_there = |place: &Option<Place>| place.as_ref().is_some_and(|place| place.site.is_same(&site));
        if let Some(number) = self.places.iter().position(is_there) {
            return number;
        }
        let number = self.places.iter().position(Option::is_none).unwrap_or(self.places.len());
        if number == self.places.len() {
            self.places.push(None);
        }
        assert!(number < 1 << (u32::BITS - BLOCK_BITS), "the machine has not that many blocks");
        site.hands.fetch_add(1, Relaxed);
        self.places[number] = Some(Place {
            site,
            blocks: 0,
            has_started: false,
        });
        number
    }

    /// One more block of that place goes into the machine. Its tag.
    fn count(&mut self, number: usize, block: u32) -> u32 {
        self.blocks += 1;
        if let Some(place) = &mut self.places[number] {
            place.blocks += 1;
        }
        (number as u32) << BLOCK_BITS | block
    }

    /// The place of a block, and its number there.
    fn find(&self, tag: u32) -> (usize, u32) {
        ((tag >> BLOCK_BITS) as usize, tag & ((1 << BLOCK_BITS) - 1))
    }

    fn at(&self, number: usize) -> &Place {
        self.places[number]
            .as_ref()
            .expect("a texture keeps its place while it has blocks in the machine")
    }

    /// A block has left the machine.
    fn take_out(&mut self, tag: u32) -> (Held, u32) {
        let (number, block) = self.find(tag);
        self.blocks -= 1;
        let place = self.places[number]
            .as_mut()
            .expect("a texture keeps its place while it has blocks in the machine");
        place.blocks -= 1;
        (place.site.clone(), block)
    }

    /// Each texture could go on elsewhere without the blocks in the machine. One that only this worker knows could not go on the board any
    /// more once somebody else holds it, and has blocks to start.
    fn may_all_leave(&self) -> bool {
        let may_leave = |place: &Place| !place.has_started || place.site.is_shared() || !place.site.has_blocks();
        self.places.iter().flatten().all(may_leave)
    }
}

impl Worker<'_> {
    /// The machine takes no more blocks from the texture that it took them from.
    pub(super) fn let_current_go(&mut self) {
        if let Some(number) = self.in_machine.current.take() {
            self.let_go(number);
        }
    }

    /// Without a block in the machine, nor any to come from there, a texture is nothing to it any more.
    fn let_go(&mut self, number: usize) {
        if self.in_machine.current == Some(number) {
            return;
        }
        let Some(Place { site, has_started, .. }) = self.in_machine.places[number].take_if(|place| place.blocks == 0) else {
            return;
        };
        site.hands.fetch_sub(1, Relaxed);
        // (it was left before all of it was taken)
        if has_started && !site.is_shared() && site.has_blocks() {
            self.own_load += site.load();
            self.own.push_front(site);
        }
    }

    /// The machine has panicked with blocks of these textures in it.
    pub(super) fn give_up_machine(&mut self) {
        for place in std::mem::take(&mut self.in_machine).places.into_iter().flatten() {
            place.site.hands.fetch_sub(1, Relaxed);
            if place.site.give_up() {
                self.end(&place.site);
            }
        }
    }

    /// The next block of the current texture that has to be decoded. Those whose samples are at hand are over at once: one whose samples
    /// are all alike would stay in its lane as long as a block of some kilobytes. `None`: it has none left, or has given enough in a row.
    fn take_from_current(&mut self) -> Option<(u32, Job<'static>)> {
        let number = self.in_machine.current?;
        while self.in_machine.run > 0 {
            self.in_machine.run -= 1;
            let site = &self.in_machine.at(number).site;
            let block = site.take()?;
            #[cfg(test)]
            assert!(self.shop.panics_at.fetch_sub(1, Relaxed) != 1, "on purpose, with a block in hand");
            self.has_begun = true;
            // SAFETY: the texture is held here for as long as it has blocks in the machine.
            let job = unsafe { site.job(block) };
            let map = site.at_hand(block, &job, self.tools);
            let tag = self.in_machine.count(number, block);
            let Some(map) = map else {
                return Some((tag, job));
            };
            self.done(tag, map);
        }
        None
    }
}

impl Feed<'static> for Worker<'_> {
    fn next(&mut self) -> Option<(u32, Job<'static>)> {
        self.is_leaving = self.is_called_away();
        if self.is_leaving {
            return None;
        }
        self.is_to_stop |= self.are_for_lanes();
        if self.is_to_stop {
            return None;
        }
        self.hurry();
        self.take_over();
        self.hand_out();
        // a texture that is nearly there before a new block
        self.help_between_blocks();
        loop {
            let block = self.take_from_current();
            if block.is_some() {
                return block;
            }
            self.let_current_go();
            let site = self.find()?;
            self.in_machine.run = if site.is_shared() && !self.takes_late_ones() {
                RUN
            } else {
                usize::MAX
            };
            let number = self.in_machine.place_of(site);
            if let Some(place) = &mut self.in_machine.places[number] {
                place.has_started = true;
            }
            self.in_machine.current = Some(number);
        }
    }

    fn cell(&mut self, tag: u32) -> *mut Cell {
        let (number, block) = self.in_machine.find(tag);
        self.in_machine.at(number).site.cell(block, &mut self.tools.cells)
    }

    fn done(&mut self, tag: u32, map: u64) {
        let (site, block) = self.in_machine.take_out(tag);
        site.end_block(block, map, self.tools);
        // The pieces of a texture on the board are for whoever looks for a block next, this worker most often (`next`). The one that waits
        // for its texture leaves them to those who help as long as it has blocks in hand.
        if !site.is_shared() || self.is_for_one && (!self.in_machine.has_blocks() || site.hands.load(Relaxed) == 1) {
            self.make_ready(&site);
        }
        self.let_go(self.in_machine.find(tag).0);
        self.call_more();
    }

    fn refused(&mut self, tag: u32) {
        // (the headers have let nothing through that no decoder takes; and a panic here ends in the general decoder)
        panic!("block {tag} is out of its bounds")
    }

    /// Yes if the others have hands for all of them, or if no new block will come.
    fn share(&mut self) -> bool {
        #[cfg(test)]
        if self.shop.is_restless {
            return true;
        }
        if self.is_to_stop {
            return true;
        }
        if self.is_leaving {
            return self.in_machine.may_all_leave();
        }
        let looking = self.shop.looking.load(Relaxed);
        looking > 0 && SEVERAL * (looking + 1) >= self.in_machine.blocks + self.shop.shelf.count()
    }

    fn begun(&mut self, tag: u32, begun: Begun) {
        let (site, block) = self.in_machine.take_out(tag);
        self.shop.shelf.put(Loose { site, block, begun });
        self.let_go(self.in_machine.find(tag).0);
    }

    fn resume(&mut self, open: &mut OpenBlock) -> Option<(u32, Job<'static>, usize)> {
        if self.is_called_away() {
            return None;
        }
        let Loose { site, block, begun } = self.shop.shelf.pick(self.whose())?;
        self.has_begun = true;
        // SAFETY: the texture is held here for as long as it has blocks in the machine.
        let job = unsafe { site.job(block) };
        let number = self.in_machine.place_of(site);
        Some((self.in_machine.count(number, block), job, begun.open(open)))
    }
}

//! How the pieces of a texture are made.

use super::super::hand::Tools;
use super::pieces::{Pack, Piece};
use super::{Site, Way};
use crate::bands::{Class, Decoded, LEVELS_BY_STRIP, StripMaker, finish};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::Ordering::*;

impl Site {
    /// Makes piece `number`, which the caller has claimed. A panic ends the texture, not the thread; so do samples that the fast path
    /// cannot hold. True: the texture is over, whole or not, and it is up to the caller to say so.
    #[must_use]
    pub fn make(&self, number: usize, tools: &mut Tools) -> bool {
        // (of one that was given up there is nothing to make any more)
        let made = if self.is_broken() {
            Ok(true)
        } else {
            catch_unwind(AssertUnwindSafe(|| self.make_piece(number, tools)))
        };
        if made.is_err() {
            // what the pieces keep may be in any state
            *tools = Tools::new(tools.stock);
        }
        if made.unwrap_or(false) {
            self.pieces.end_one()
        } else {
            self.give_up()
        }
    }

    /// False: the fast path cannot make this picture.
    fn make_piece(&self, number: usize, tools: &mut Tools) -> bool {
        match self.pieces.all()[number] {
            Piece::Strip(strip) => return self.make_strip(strip, tools),
            Piece::Record => self.keeping.put_together(&self.texture, self.bytes()),
            Piece::End => {
                self.end_picture();
                let is_held = |level: usize, strip| self.packs.is_held(strip) || level > 0 && !self.alphas.is_opaque(strip);
                for (number, pack) in self.pieces.packs() {
                    if pack.strip.is_none_or(|strip| is_held(pack.level, strip)) {
                        self.pieces.free(number);
                    }
                }
            }
            Piece::Pack(pack) => self.make_pack(pack, tools),
            Piece::All => return self.make_all(tools),
        }
        true
    }

    fn make_strip(&self, strip: usize, tools: &mut Tools) -> bool {
        let Some(is_opaque) = self.fill_strip(strip, tools) else {
            return false;
        };
        if self.packs.is_on() {
            let rows = self.texture.rows(strip, 0);
            // (those of a texture that is refused already are over at once)
            let may_go = !self.packs.are_wanted()
                // SAFETY: the strip is made.
                || unsafe { self.packs.may_go(strip, rows, &self.pixels, is_opaque, &mut tools.keep) };
            if may_go {
                // The mips of a cut-out texture get their alpha once the whole picture is known. An opaque strip keeps its own.
                for (number, _) in self.pieces.packs_of(strip).filter(|(_, pack)| pack.level == 0 || is_opaque) {
                    self.pieces.free(number);
                }
            }
        }
        if self.strips_left.fetch_sub(1, AcqRel) == 1 {
            if self.is_from_record() {
                self.rush.end();
            }
            self.pieces.free_end(self.strip_count());
        }
        true
    }

    /// Everything, for a picture that has one strip and few texels.
    fn make_all(&self, tools: &mut Tools) -> bool {
        if self.fill_strip(0, tools).is_none() {
            return false;
        }
        // SAFETY: the one strip is made, and nobody else is here.
        if let Some(colour) = unsafe { self.pixels.one_colour() } {
            let _ = self.one_colour.set(colour);
        }
        self.end_picture();
        if self.packs.is_on() {
            // SAFETY: the picture is made, and nobody else is here.
            unsafe {
                self.packs
                    .make_all(&self.pixels, self.alphas.is_seen_through(None), &mut tools.keep)
            }
        }
        if self.keeping.is_on() {
            self.keeping.put_together(&self.texture, self.bytes());
        }
        true
    }

    /// The pixels of a strip whose blocks are over; whether they are opaque. `None`: some samples went past what this path can hold. The
    /// cells that no other strip will read are free again.
    fn fill_strip(&self, strip: usize, tools: &mut Tools) -> Option<bool> {
        let texture = &self.texture;
        // (the strip after the last one that this thread has made goes on from there)
        if tools.strips_of != self.id {
            tools.strips.start(texture);
            tools.strips_of = self.id;
        }
        let picture = self.pixels.start();
        if self.way == Way::Record {
            let record = self.bytes();
            let Tools { strips, reader, .. } = tools;
            let mut read = |block: usize, cell: &mut _| reader.read(texture.kept(record, block)?, texture.blocks()[block].planes, cell);
            // SAFETY: the record is the same as when the texture was opened, and the rows of the strip are its own.
            unsafe { strips.alone_reading(texture, strip, &mut read, picture) }
        } else {
            let Tools {
                strips, decoded, cells, ..
            } = tools;
            // those that it reads are among the blocks that it would wait for if the strips were made in order
            let is_read = |block: &usize| {
                let [first, last] = texture.blocks()[*block].readers.alone.map(usize::from);
                (first..=last).contains(&strip)
            };
            let blocks = || (0..texture.strips()[strip].needs).filter(is_read);
            decoded.clear();
            decoded.resize(texture.blocks().len(), Decoded::default());
            for block in blocks() {
                decoded[block] = self.places.decoded(block);
            }
            // SAFETY: its blocks are over, for the last of them has set the bit of this piece; and its rows are its own.
            unsafe { strips.alone(texture, strip, decoded, picture) }
            for block in blocks() {
                self.places.was_read(block, cells);
            }
        }
        self.count_strip(strip, &mut tools.strips)
    }

    /// What a strip that is made has to say.
    fn count_strip(&self, strip: usize, strips: &mut StripMaker) -> Option<bool> {
        if strips.is_beyond() {
            return None;
        }
        if self.keeping.is_on() && strips.is_beyond_when_halved() {
            self.keeping.refuse();
        }
        Some(self.alphas.add_strip(strip, strips.take_alpha()))
    }

    /// What needs the whole picture: its lowest levels, the class of its alpha, and what follows from that.
    fn end_picture(&self) {
        let strips = self.strip_count();
        if strips > 0 {
            // SAFETY: every strip is made, and no pack reads the levels that this writes.
            unsafe { finish(&self.texture, self.pixels.start()) }
        }
        let levels = self.pixels.levels();
        let class = self.alphas.class(levels[0].width * levels[0].height);
        let _ = self.class.set(class);
        if let (Class::Mask, Some(cutoff)) = (class, self.want().cutoff) {
            // An opaque strip would keep its alpha of 255; its texels may be under a pack right now, and are left alone.
            let raised = |level: usize| {
                let is_cut = strips > 1 && level < LEVELS_BY_STRIP;
                let whole = (!is_cut).then(|| 0..levels[level].height);
                let cut = (0..if is_cut { strips } else { 0 }).filter(|&strip| !self.alphas.is_opaque(strip));
                whole.into_iter().chain(cut.map(move |strip| self.texture.rows(strip, level)))
            };
            // SAFETY: the picture is made, and the packs of these rows wait for this piece.
            unsafe { self.pixels.keep_coverage(cutoff, raised) }
        }
    }

    fn make_pack(&self, pack: Pack, tools: &mut Tools) {
        let has_alpha = self.alphas.is_seen_through(pack.strip);
        // SAFETY: the texels of these rows are made, for the strip or the end has set the bit of this piece; the blocks are its own.
        unsafe { self.packs.make(pack, &self.pixels, has_alpha, &mut tools.keep) }
    }
}

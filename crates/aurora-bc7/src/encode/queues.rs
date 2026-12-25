//! Where the blocks that need the same kernel wait for one another.

use super::{in_place::InPlace, tally::NONE};
use crate::{
    first_look::Seen,
    forms::OFF,
    one_line::Found,
    texels::{BATCH, GROUPS, LANES},
};

/// What a block waits for: the kernel of that name.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Next {
    WithAlpha,
    WithAlphaAgain,
    Opaque,
}

/// A block, where it goes, and what is known of it.
#[derive(Clone, Copy)]
pub(super) struct Waiting {
    pub(super) from: *const u8,
    pub(super) to: *mut u8,
    /// What it loses as it is written so far, as its kernel says it.
    pub(super) loss: u32,
    pub(super) level: u8,
    /// Of the bands of the call, the one where it is; `NONE` if it will not stay where it is.
    pub(super) band: u8,
    pub(super) next: Next,
    /// With an alpha, once it has had its first look: the form it has, the low byte of its code (what is apart is the alpha).
    pub(super) form: u8,
}
impl Waiting {
    pub(super) const NONE: Waiting = Waiting {
        from: std::ptr::null(),
        to: std::ptr::null_mut(),
        loss: 0,
        level: NONE,
        band: NONE,
        next: Next::WithAlpha,
        form: 0,
    };

    /// Its squared error so far.
    pub(super) fn error(&self) -> u32 {
        if self.next == Next::Opaque {
            self.loss
        } else {
            (self.loss & !OFF) >> 8
        }
    }
}

/// Copies of blocks that wait for the same kernel.
#[repr(C, align(64))]
pub(super) struct Queue {
    pub(super) texels: [[u8; 64]; BATCH],
    /// (The pointers are only good for the call that has put them there: so for all of them here.)
    pub(super) blocks: [Waiting; BATCH],
    pub(super) len: usize,
}
impl Queue {
    const EMPTY: Queue = Queue {
        texels: [[0; 64]; BATCH],
        blocks: [Waiting::NONE; BATCH],
        len: 0,
    };

    /// Adds the block at `from`, its rows `stride` bytes apart.
    ///
    /// # Safety
    ///
    /// 4 rows of 16 bytes at `from`.
    #[inline(always)]
    pub(super) unsafe fn add(&mut self, from: *const u8, stride: usize, block: Waiting) {
        let texels = &mut self.texels[self.len];
        for (y, row) in texels.as_chunks_mut::<16>().0.iter_mut().enumerate() {
            // SAFETY: by contract.
            *row = unsafe { from.add(y * stride).cast::<[u8; 16]>().read_unaligned() };
        }
        self.blocks[self.len] = block;
        self.len += 1;
    }
}

/// Blocks of which nothing is known yet, copied side by side, as they would be in a level.
#[repr(C, align(64))]
pub(super) struct Strip {
    pub(super) rows: [[u8; 16 * BATCH]; 4],
    /// Where they go, and which band of the call they are of.
    pub(super) to: [*mut u8; BATCH],
    pub(super) band: [u8; BATCH],
    pub(super) len: usize,
}

/// All that waits. Kept from one call to the next, for the memory alone.
pub(crate) struct Queues {
    /// What a level does not hold as it is, at its edges, or not enough of to fill the lanes, when it is small.
    pub(super) strip: Strip,
    /// What a band has that is read where it is, and what the strip has.
    pub(super) in_place: [InPlace; 2],
    /// What the kernels `first_look` and `one_line` have said last; the blocks that the first one could not write where they go.
    pub(super) seen: Seen,
    pub(super) aside: [[u8; 16 * LANES]; GROUPS],
    pub(super) found: Found,
    pub(super) one_colour: Queue,
    pub(super) with_alpha: Queue,
    pub(super) opaque: Queue,
    /// Those that the kernels of the two last ones leave poor, or off. They are few: they wait here to fill the lanes.
    pub(super) with_alpha_again: Queue,
    pub(super) opaque_again: Queue,
    /// When a level may be refused, blocks that take long, still where they were: those of this level that count and are off so
    /// far; the others, of all the levels.
    pub(super) in_doubt: Vec<Waiting>,
    pub(super) later: Vec<Waiting>,
}
impl Queues {
    pub(crate) fn new() -> Self {
        Queues {
            strip: Strip {
                rows: [[0; 16 * BATCH]; 4],
                to: [std::ptr::null_mut(); BATCH],
                band: [NONE; BATCH],
                len: 0,
            },
            in_place: [const { InPlace::EMPTY }; 2],
            seen: Seen::NOTHING,
            aside: [[0; 16 * LANES]; GROUPS],
            found: Found::NOTHING,
            one_colour: Queue::EMPTY,
            with_alpha: Queue::EMPTY,
            opaque: Queue::EMPTY,
            with_alpha_again: Queue::EMPTY,
            opaque_again: Queue::EMPTY,
            in_doubt: vec![],
            later: vec![],
        }
    }

    /// Forgets what a call has left, one that was cut short too, and gives the memory of the lists back.
    pub(crate) fn clear(&mut self) {
        self.strip.len = 0;
        for queue in [
            &mut self.one_colour,
            &mut self.with_alpha,
            &mut self.opaque,
            &mut self.with_alpha_again,
            &mut self.opaque_again,
        ] {
            queue.len = 0;
        }
        for list in [&mut self.in_doubt, &mut self.later] {
            list.clear();
            // (a texture of noise puts most of its blocks here, 24 bytes each)
            list.shrink_to(1 << 12);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        Keep, encode_into,
        tests::pictures::{Dice, image},
    };

    /// A call that is cut short leaves blocks everywhere, at addresses that nobody has any more.
    #[test]
    fn nothing_waits_when_a_call_begins() {
        let mut queues = Queues::new();
        // (each by its name: whoever adds a field has to say here whether something waits in it)
        let Queues {
            strip,
            in_place: _,
            seen: _,
            aside: _,
            found: _,
            one_colour,
            with_alpha,
            opaque,
            with_alpha_again,
            opaque_again,
            in_doubt,
            later,
        } = &mut queues;
        let all = [one_colour, with_alpha, opaque, with_alpha_again, opaque_again];
        all.into_iter().for_each(|queue| queue.len = 5);
        [in_doubt, later].into_iter().for_each(|list| list.push(Waiting::NONE));
        strip.len = 5;

        queues.clear();
        let of_queues = [
            queues.one_colour.len,
            queues.with_alpha.len,
            queues.opaque.len,
            queues.with_alpha_again.len,
            queues.opaque_again.len,
        ];
        assert_eq!(of_queues, [0; 5]);
        assert_eq!((queues.strip.len, queues.in_doubt.len(), queues.later.len()), (0, 0, 0));
    }

    /// Noise, which puts most of its blocks in the lists: that memory is not kept until the next call.
    #[test]
    fn the_lists_are_short_between_two_calls() {
        let mut dice = Dice(5);
        let texels = image(512, 256, |_, _| std::array::from_fn(|_| (128 + dice.around(12)) as u8));
        let (mut keep, mut blocks) = (Keep::default(), vec![0; 512 * 256]);
        assert!(encode_into(&[(512, 256, &texels)], true, &mut blocks, &mut keep));
        for list in [&keep.queues.in_doubt, &keep.queues.later] {
            assert!(list.is_empty() && list.capacity() <= 1 << 12, "{}", list.capacity());
        }
    }
}

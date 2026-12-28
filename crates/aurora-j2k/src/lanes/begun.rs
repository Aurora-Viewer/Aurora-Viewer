//! A block that leaves the lanes before its end, to go on where blocks are decoded one by one (`single`), which has its own words for the
//! same things.

use super::in_flight::{InFlight, LINE};
use super::registers::Kind;
use super::schedule::{LONGEST, Slots};
use super::tables::{context_of, state_of};
use crate::block::{Cell, Feed, Job};
use crate::single::OpenBlock;
use crate::single::coder::{Coder, FULL, Registers, Source};
use crate::single::lanes::tables::state_word_of;
use crate::single::passes::{CLEANUP, FIRST_PASS, REFINEMENT, SIGNIFICANCE};
use crate::single::stream::Stream;
use crate::single::tables::{States, UNIFORM, state_word};
use crate::single::tile::{Stripe, columns};

/// Such a block, on its way to another thread, with the tile that its next pass goes on with. All that it needs moves with it, 12 KB and
/// its segment, that stay where they are: a pointer changes hands.
pub struct Begun {
    block: Box<InFlight>,
    tile: usize,
}
const _: () = {
    const fn goes_to_other_threads<T: Send>() {}
    goes_to_other_threads::<Begun>()
};

impl Begun {
    /// `block` is [`complete`].
    pub(super) fn new(block: Box<InFlight>, tile: usize) -> Begun {
        Begun { block, tile }
    }

    /// Puts it in the words of `single`, for the feed of a decoder to hand on (`Feed::resume`). Gives the number of its next pass.
    pub fn open(mut self, to: &mut OpenBlock) -> usize {
        hand_over(&mut self.block, self.tile, to)
    }
}

/// The lanes write the new samples of a plane at the end of its last pass only: for a block that leaves at tile `tile` of its next pass, it
/// is now.
///
/// # Safety
/// This processor is a `K`.
pub(super) unsafe fn complete<K: Kind>(block: &mut InFlight, tile: usize) {
    let next = block.next;
    // (nothing is missing in the planes that are over)
    if tile > 0 || next % 3 == REFINEMENT || next > FIRST_PASS && next % 3 == CLEANUP {
        // SAFETY: asked of the caller.
        unsafe { block.add_new::<K>(next) }
    }
}

/// The last blocks of a run, by number, each with the tile that its next pass goes on with: a feed for the one-by-one decoder of the
/// machine. They are [`complete`].
pub struct Leaving<'l, 'a> {
    pub blocks: Vec<(u16, usize)>,
    pub slots: &'l mut Slots,
    pub jobs: &'l mut [Option<(u32, Job<'a>)>],
    pub feed: &'l mut dyn Feed<'a>,
}

impl<'a> Feed<'a> for Leaving<'_, 'a> {
    /// (New blocks are for the lanes, once they are asked again.)
    fn next(&mut self) -> Option<(u32, Job<'a>)> {
        None
    }
    fn resume(&mut self, block: &mut OpenBlock) -> Option<(u32, Job<'a>, usize)> {
        let (number, tile) = self.blocks.pop()?;
        let (tag, job) = self.jobs[usize::from(number)].take().expect("a block in flight has its job");
        Some((tag, job, hand_over(&mut self.slots[number], tile, block)))
    }
    fn cell(&mut self, tag: u32) -> *mut Cell {
        self.feed.cell(tag)
    }
    fn done(&mut self, tag: u32, map: u64) {
        self.feed.done(tag, map)
    }
    fn refused(&mut self, tag: u32) {
        unreachable!("block {tag} was begun: it was in its bounds")
    }
}

/// Puts `block`, which is [`complete`], in the words of `single`, whose next pass, the one that is given back, begins with tile `tile`.
fn hand_over(block: &mut InFlight, tile: usize, to: &mut OpenBlock) -> usize {
    let next = block.next;
    std::mem::swap(&mut to.stream, &mut block.source.stream);
    if block.source.stream.bits.capacity() > 2 * LONGEST {
        // A slot keeps its memory, and `single` takes segments of any length. (That of a slot may grow to twice what it needs.)
        block.source.stream = Stream::default();
    }
    to.clear(block.size.0.into(), block.size.1.into());
    (to.first_tile, to.carries, to.broken) = (tile, block.source.carries, block.source.broken);
    // the planes that have had a pass, that of the pass under way included
    let planes = (next + usize::from(tile > 0)).div_ceil(3);
    for plane in 0..planes {
        to.clear_plane(plane);
    }
    // The visited samples serve from the significance pass, which starts from none, to the clean-up, which forgets them as it goes
    let visited = match next % 3 {
        SIGNIFICANCE => 0..tile,
        CLEANUP => tile..8 * block.stripes,
        _ => 0..8 * block.stripes,
    };
    for stripe in 0..to.stripes {
        for across in 0..to.tiles {
            let (at, tile) = (Stripe::new(stripe).tile(across), 8 * stripe + across);
            // the strings hold the columns beside a tile; what they hold of the rows above and below is out of date
            const ROWS: u64 = 0b01_1110 | columns(0b01_1110, 9);
            let string = |line: &[u8]| {
                let bytes = &line[6 * across..];
                u64::from_le_bytes(*bytes.first_chunk().expect("8 bytes from any tile on")) & ROWS
            };
            let line = LINE * (stripe + 1)..LINE * (stripe + 2);
            to.significant[at] = string(&block.significant.0[line.clone()]);
            to.negative[at] = string(&block.negative.0[line]);
            to.refined[at] = with_border(block.refined[tile]);
            if visited.contains(&tile) {
                to.visited[at] = with_border(block.visited[tile]);
            }
            for (to, from) in to.magnitude[..planes].iter_mut().zip(&block.magnitude) {
                to[at] = with_border(from[tile]);
            }
        }
    }
    let mut states = [States::INITIAL[UNIFORM]; 19];
    for (number, state) in block.states.into_iter().enumerate() {
        states[context_of(block.band, number)] = state_word(state_of(state), 0);
    }
    states[14..17].copy_from_slice(&block.refining.map(state_word_of));
    to.states = States::of(states);
    // The 16 bits of the interval are at the bottom of the register: those of its fraction come with the next shift
    let interval = u64::from(block.coder.interval);
    to.coder = Coder {
        registers: Registers {
            interval,
            code: u64::from(block.coder.distance).wrapping_sub(interval),
            scale: FULL,
        },
        source: Source {
            taken: block.coder.taken.into(),
            late: to.stream.late[to.carries],
            end: to.stream.len(),
            bits: to.stream.bits.as_ptr(),
        },
    };
    next
}

/// The word of a tile with six bits a column, those of the border being zeros.
fn with_border(word: u32) -> u64 {
    // four columns every 24 bits, then two every 12
    const PAIRS: u64 = 0xFF | 0xFF << 24;
    const EVEN: u64 = 0b1111 | 0b1111 << 12 | 0b1111 << 24 | 0b1111 << 36;
    let fours = u64::from(word & 0xFFFF) | u64::from(word >> 16) << 24;
    let columns = fours & PAIRS | (fours & PAIRS << 8) << 4;
    (columns & EVEN) << 7 | (columns & EVEN << 4) << 9
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lanes::registers::plain::Plain;

    /// The slot of a block that leaves gets the stream that `single` had in return. It keeps the memory of an ordinary one.
    #[test]
    fn a_slot_does_not_get_the_memory_of_a_long_segment() {
        let (mut slot, mut open) = (InFlight::new(), OpenBlock::new());
        let job = Job {
            data: &[0x55; 100],
            w: 64,
            h: 64,
            band: 0,
            planes: 8,
            passes: 22,
            lossless: false,
            out: std::ptr::null_mut(),
        };
        for (length, rooms) in [(100 << 10, 0..=2 * LONGEST), (3000, 3000..=2 * LONGEST)] {
            open.open(&vec![0x55; length], 64, 64);
            // SAFETY: the plain registers ask for nothing of the processor.
            unsafe { slot.open::<Plain<16>>(&job) };
            hand_over(&mut slot, 0, &mut open);
            let room = slot.source.stream.bits.capacity();
            assert!(rooms.contains(&room), "{room} bytes after a segment of {length}");
        }
    }

    #[test]
    fn a_tile_gets_a_border_of_zeros() {
        for bit in 0..32 {
            assert_eq!(with_border(1 << bit), 1 << (6 * (bit / 4 + 1) + bit % 4 + 1));
        }
        assert_eq!(with_border(!0), columns(0b01_1110, 8));
    }
}

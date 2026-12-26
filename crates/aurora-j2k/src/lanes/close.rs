//! The samples of a block whose passes are over, from its words: a stripe at a time, all its planes together.

use super::in_flight::{InFlight, LINE, TILES, Words};
use super::registers::{Kind, Register, inlined};
use super::stripe;
use crate::block::{Cell, SIDE};
use crate::single::close::Depth;

/// Rows of the same area, one below the other, in a cell and in what takes the samples of the areas that are empty.
#[repr(C, align(32))]
struct Nowhere([i16; 8 * SIDE]);

/// Writes the samples of the 8 x 8 areas that hold something, and gives their map (see `Blocks::run`).
///
/// A register has eight tiles: a stripe of the widest blocks. The two stripes of a row of areas go into one when the block has four tiles
/// across at most, as nearly all those of the small sizes have (x0.99 of the whole time there, 2026-12-23).
///
/// # Safety
/// This processor is a `K`; the cell is valid for writes, and nothing else touches it.
pub unsafe fn samples<K: Kind>(block: &InFlight, depth: Depth, out: *mut Cell) -> u64 {
    let work = inlined(
        #[inline(always)]
        move || {
            let mut nowhere = std::mem::MaybeUninit::<Nowhere>::uninit();
            let nowhere = nowhere.as_mut_ptr().cast::<i16>();
            let narrow = block.size.0 <= 32 && block.stripes.is_multiple_of(2);
            let mut map = 0;
            // SAFETY: asked of the caller.
            let planes = unsafe { Planes::<K::Stripe>::new(block, depth) };
            for pair in 0..block.stripes.div_ceil(2) {
                // SAFETY: asked of the caller: the cell has the eight rows of this pair.
                let areas = unsafe {
                    let rows = out.cast::<i16>().add(8 * pair * SIDE);
                    if narrow {
                        planes.narrow_areas(2 * pair, rows, nowhere)
                    } else {
                        planes.areas(2 * pair, rows, nowhere)
                    }
                };
                map |= u64::from(areas) << (8 * pair);
            }
            map
        },
    );
    // SAFETY: asked of the caller.
    unsafe { K::with(work) }
}

/// Where the first sample of each of the eight areas goes: into `rows`, or `nowhere`. An empty area is written as well, but elsewhere:
/// nothing foretells which ones are.
#[inline(always)]
fn places(areas: u8, rows: *mut i16, nowhere: *mut i16) -> [*mut i16; 8] {
    std::array::from_fn(|area| {
        let from = if areas >> area & 1 == 1 { rows } else { nowhere };
        from.wrapping_add(8 * area)
    })
}

/// Row `y` of the eight areas: the first and the fifth are in the first register, and so on.
///
/// # Safety
/// The places are valid for the writes of eight samples `y` rows further.
#[inline(always)]
unsafe fn write_row<S: Register>(to: &[*mut i16; 8], y: usize, samples: [S; 4]) {
    for (i, samples) in samples.into_iter().enumerate() {
        // SAFETY: asked of the caller.
        unsafe { samples.write_sides(to[i].add(y * SIDE).cast(), to[i + 4].add(y * SIDE).cast()) }
    }
}

/// The bits of the samples of a block, a half step the lowest one.
///
/// All the bits of a sample go through together, a plane a register, as those of a number in two's complement. Then eight planes at a time
/// are turned over, and give a byte of each sample.
struct Planes<'a, S> {
    block: &'a InFlight,
    /// The planes that were told are those from `middle + 1` to `highest`; what they leave open is told by its middle, one lower.
    middle: usize,
    highest: usize,
    /// The words of each of them, by the bit that it gives; zeros for the bits above, up to those of eight planes from any middle on.
    of: [&'a Words; BITS + 8],
    uneven: bool,
    /// Nothing is open.
    whole: bool,
    zero: S,
}
const BITS: usize = 16;
static NONE: Words = [0; TILES];

impl<S: Register> Planes<'_, S> {
    /// # Safety
    /// The processor has the instructions of these registers.
    #[inline(always)]
    unsafe fn new(block: &InFlight, depth: Depth) -> Planes<'_, S> {
        let (middle, highest) = (depth.below as usize, depth.below as usize + depth.told);
        Planes {
            block,
            middle,
            highest,
            of: std::array::from_fn(|bit| {
                if bit > middle && bit <= highest {
                    &block.magnitude[highest - bit]
                } else {
                    &NONE
                }
            }),
            uneven: depth.uneven,
            whole: depth.lossless && middle == 0,
            // SAFETY: asked of the caller.
            zero: unsafe { S::zero() },
        }
    }

    /// The areas of two stripes: those that hold something are written, and told, a bit each.
    ///
    /// # Safety
    /// `rows` and `nowhere` are valid for the writes of eight rows of a cell, and nothing else touches them.
    #[inline(always)]
    unsafe fn areas(&self, stripe: usize, rows: *mut i16, nowhere: *mut i16) -> u8 {
        // SAFETY: `zero` is a register.
        let read = |stripe: usize| unsafe { stripe::read::<S>(&self.block.words, stripe) };
        let upper = read(stripe);
        // (what is there below the last stripe is of another block)
        let lower = if stripe + 1 < self.block.stripes {
            read(stripe + 1)
        } else {
            self.zero
        };
        let areas = !(upper | lower).zeros_32() as u8;
        if areas != 0 {
            let to = places(areas, rows, nowhere);
            for (half, significant) in [upper, lower].into_iter().enumerate() {
                let to = to.map(|to| to.wrapping_add(4 * half * SIDE));
                // SAFETY: eight samples in each of four rows for each area, that nobody else touches.
                unsafe {
                    if significant.is_zero() {
                        for y in 0..4 {
                            write_row(&to, y, [self.zero; 4]);
                        }
                    } else {
                        self.tiles::<false>(stripe + half, significant, &to);
                    }
                }
            }
        }
        areas
    }

    /// The same when there are two stripes of four tiles at most: both at once.
    ///
    /// # Safety
    /// That of [`Planes::areas`].
    #[inline(always)]
    unsafe fn narrow_areas(&self, stripe: usize, rows: *mut i16, nowhere: *mut i16) -> u8 {
        // SAFETY: `zero` is a register.
        let significant: S = unsafe { stripe::read_halves(&self.block.words, stripe) };
        let held = !significant.zeros_32() as u8;
        let areas = (held | held >> 4) & 0b1111;
        if areas != 0 {
            let [a, b, c, d, ..] = places(areas, rows, nowhere);
            let below = |to: *mut i16| to.wrapping_add(4 * SIDE);
            let to = [a, b, c, d, below(a), below(b), below(c), below(d)];
            // SAFETY: eight samples in each of four rows for each half of an area, that nobody else touches.
            unsafe { self.tiles::<true>(stripe, significant, &to) }
        }
        areas
    }

    /// The four rows of eight tiles that have significant samples: a stripe, or with `HALVES` the left half of it and that of the next one.
    ///
    /// # Safety
    /// That of [`write_row`], for four rows.
    #[inline(always)]
    unsafe fn tiles<const HALVES: bool>(&self, stripe: usize, significant: S, to: &[*mut i16; 8]) {
        let zero = self.zero;
        let read = inlined(
            #[inline(always)]
            |words: &Words| {
                // SAFETY: `zero` is a register.
                unsafe {
                    if HALVES {
                        stripe::read_halves::<S>(words, stripe)
                    } else {
                        stripe::read::<S>(words, stripe)
                    }
                }
            },
        );
        // SAFETY: the same.
        let negative = unsafe { signs::<S, HALVES>(self.block, stripe) } & significant;
        let coarse = if self.uneven {
            significant.without(read(&self.block.visited))
        } else {
            zero
        };
        // a negative number is the complement of the bits above its lowest one
        let plane = inlined(
            #[inline(always)]
            |bit: usize| read(self.of[bit]) ^ negative,
        );
        // the bytes of row `y`: those of tiles 0 and 1, 4 and 5; then of 2 and 3, 6 and 7
        let across = inlined(
            #[inline(always)]
            |bytes: &[S; 8], y: usize| [bytes[y].zip_low_8(bytes[y + 4]), bytes[y].zip_high_8(bytes[y + 4])],
        );
        // the lowest bit of all numbers is their middle, one higher in the coarse ones
        let lowest = significant ^ coarse;

        if self.highest < self.middle + 7 && !self.whole {
            // eight planes from the middle on, with the sign, hold all that most blocks have
            let mut bits = [lowest; 8];
            for (more, to) in bits.iter_mut().enumerate().skip(1) {
                *to = plane(self.middle + more);
            }
            bits[1] = bits[1] | coarse;
            turn_planes(&mut bits);
            // The byte is unpacked to the top of its sample. A multiplication takes it where it belongs, and its sign with it: down, by a
            // number that has 15 bits behind the point; or up
            let down = self.middle < 8;
            // SAFETY: the same.
            let scale = unsafe { S::all_16(if down { 1 << (7 + self.middle) } else { 1 << (self.middle - 8) }) };
            for y in 0..4 {
                let [a, b] = across(&bits, y);
                let mut samples = [zero.zip_low_8(a), zero.zip_high_8(a), zero.zip_low_8(b), zero.zip_high_8(b)];
                for samples in &mut samples {
                    *samples = if down {
                        samples.mul_fraction_16(scale)
                    } else {
                        samples.mul_16(scale)
                    };
                }
                // SAFETY: asked of the caller.
                unsafe { write_row(to, y, samples) }
            }
            return;
        }

        let mut bits = [zero; BITS];
        if self.whole {
            // The last plane is there: nothing is open, but for the coarse samples, whose middle is a 1 in that plane, where they have a
            // zero. As the lowest bit of a number may then be anywhere, its complement plus one is worked out bit after bit
            let mut carry = negative;
            for (bit, to) in bits.iter_mut().enumerate().skip(1) {
                let more = if bit == 1 { coarse } else { zero };
                let own = plane(bit) ^ more;
                *to = own ^ carry;
                carry = own & carry;
            }
        } else {
            for (bit, to) in bits.iter_mut().enumerate().skip(self.middle) {
                *to = plane(bit);
            }
            bits[self.middle] = lowest;
            bits[self.middle + 1] = bits[self.middle + 1] | coarse;
        }
        let [low, high] = bits.as_chunks_mut().0 else {
            unreachable!("two eights in {BITS}")
        };
        turn_planes(low);
        turn_planes(high);
        for y in 0..4 {
            let ([a, b], [c, d]) = (across(low, y), across(high, y));
            // SAFETY: asked of the caller.
            unsafe { write_row(to, y, [a.zip_low_8(c), a.zip_high_8(c), b.zip_low_8(d), b.zip_high_8(d)]) }
        }
    }
}

/// The negative samples of eight tiles, as `Planes::tiles` has them, from the strings of their stripes.
///
/// # Safety
/// The processor has the instructions of these registers.
#[inline(always)]
unsafe fn signs<S: Register, const HALVES: bool>(block: &InFlight, stripe: usize) -> S {
    /// Two tiles six bytes apart, in eight each; then the four bytes that are left of each, side by side.
    static APART: [u8; 16] = [0, 1, 2, 3, 4, 5, 6, 7, 6, 7, 8, 9, 10, 11, 12, 13];
    static TOGETHER: [u8; 16] = [0, 1, 3, 4, 8, 9, 11, 12, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80];
    let kept = inlined(
        #[inline(always)]
        |words: S, mask: u64| {
            // SAFETY: asked of the caller.
            words & unsafe { S::all_64(mask) }
        },
    );
    // four tiles, from number `first` on
    let four = inlined(
        #[inline(always)]
        |stripe: usize, first: usize| {
            let string = &block.negative.0[LINE * (stripe + 1)..][..LINE];
            let two = |tile: usize| string[6 * tile..][..16].as_ptr();
            // SAFETY: asked of the caller; 16 bytes in each.
            let (tiles, apart, together) = unsafe { (S::read_sides(two(first), two(first + 2)), S::sides(&APART), S::sides(&TOGETHER)) };
            let tiles = tiles.look_up(apart);
            // the four rows of the even columns, then of the others: two columns every 12 bits, then four every 24
            let columns = kept(tiles.down_64::<7>(), 0x00F0_0F00_F00F) | kept(tiles.down_64::<9>(), 0x0F00_F00F_00F0);
            let columns = kept(columns, 0xFF00_00FF) | kept(columns.down_64::<4>(), 0xFF_0000_FF00);
            columns.look_up(together)
        },
    );
    let (left, right) = (four(stripe, 0), if HALVES { four(stripe + 1, 0) } else { four(stripe, 4) });
    left.first_pairs(right)
}

/// Eight planes of a stripe, the lowest first, become bytes: byte `i` of register `j` is the sample at bit `8 * i + j` of the stripe.
#[inline(always)]
fn turn_planes<S: Register>(planes: &mut [S; 8]) {
    /// Rows and columns are exchanged by halves, quarters, neighbours: here, `DISTANCE` apart.
    #[inline(always)]
    fn swap<S: Register, const DISTANCE: i32>(rows: &mut [S; 8], kept: u8) {
        for a in 0..8 {
            let b = a + DISTANCE as usize;
            if a & DISTANCE as usize == 0 {
                // SAFETY: the processor has registers.
                let kept = unsafe { S::all_8(kept) };
                let differ = (rows[a].down_64::<DISTANCE>() ^ rows[b]) & kept;
                rows[b] = rows[b] ^ differ;
                rows[a] = rows[a] ^ differ.up_64::<DISTANCE>();
            }
        }
    }
    swap::<S, 4>(planes, 0x0F);
    swap::<S, 2>(planes, 0x33);
    swap::<S, 1>(planes, 0x55);
}

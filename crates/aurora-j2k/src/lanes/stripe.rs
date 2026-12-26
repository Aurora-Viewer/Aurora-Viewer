//! The eight tiles of a stripe in one register, a word each.
//!
//! Every function here is compiled into those that call it (`Kind::with`).

use super::in_flight::Words;
use super::registers::Register;

/// # Safety
/// The processor has the instructions of these registers.
#[inline(always)]
pub unsafe fn read<S: Register>(words: &Words, stripe: usize) -> S {
    let eight = &words.as_chunks::<8>().0[stripe];
    // SAFETY: asked of the caller; 32 bytes.
    unsafe { S::read(eight.as_ptr().cast()) }
}

/// The first four tiles of a stripe, then those of the one below it.
///
/// # Safety
/// That of [`read`].
#[inline(always)]
pub unsafe fn read_halves<S: Register>(words: &Words, stripe: usize) -> S {
    let two = &words.as_chunks::<8>().0[stripe..][..2];
    // SAFETY: asked of the caller; 16 bytes in each.
    unsafe { S::read_sides(two[0].as_ptr().cast(), two[1].as_ptr().cast()) }
}

#[inline(always)]
pub fn write<S: Register>(words: &mut Words, stripe: usize, register: S) {
    const { assert!(S::BYTES == 32) }
    let eight = &mut words.as_chunks_mut::<8>().0[stripe];
    // SAFETY: 32 bytes.
    unsafe { register.write(eight.as_mut_ptr().cast()) }
}

/// The stripes of a block one after the other, each with those above and below it, which are empty past its edges.
pub struct Rolling<S> {
    stripes: usize,
    given: usize,
    /// The last two that were read.
    above: S,
    own: S,
}

impl<S: Register> Rolling<S> {
    /// # Safety
    /// That of [`read`].
    #[inline(always)]
    pub unsafe fn new(stripes: usize) -> Rolling<S> {
        // SAFETY: asked of the caller.
        let zero = unsafe { S::zero() };
        Rolling {
            stripes,
            given: 0,
            above: zero,
            own: zero,
        }
    }

    #[inline(always)]
    pub fn next(&mut self, words: &Words) -> [S; 3] {
        // SAFETY: the processor has registers.
        unsafe {
            if self.given == 0 {
                self.own = read(words, 0);
            }
            self.given += 1;
            let below = if self.given < self.stripes {
                read(words, self.given)
            } else {
                S::zero()
            };
            let three = [self.above, self.own, below];
            (self.above, self.own) = (self.own, below);
            three
        }
    }
}

/// The samples of the middle stripe that have a neighbour among those of the three.
#[inline(always)]
pub fn neighbours<S: Register>([above, own, below]: [S; 3]) -> S {
    // SAFETY: the processor has registers.
    let (all, zero) = unsafe { (|mask: u32| S::all_32(mask), S::zero()) };
    let within = own.up_32::<1>() & all(0xEEEE_EEEE) | own.down_32::<1>() & all(0x7777_7777);
    let from_beside = above.down_32::<3>() & all(0x1111_1111) | below.up_32::<3>() & all(0x8888_8888);
    let up_and_down = within | from_beside;
    // with the samples themselves, for the columns on both sides, which may be in the tile before or in the next one
    let column = up_and_down | own;
    let across = column.up_32::<4>() | column.down_32::<4>();
    let from_tiles = column.after_word(zero).down_32::<28>() | column.before_word(zero).up_32::<28>();
    (up_and_down | across) | from_tiles
}

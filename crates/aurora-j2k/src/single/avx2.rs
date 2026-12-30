//! For the x86-64 processors with AVX2, BMI1, BMI2, LZCNT and POPCNT: Intel since 2013, AMD since 2015.

use super::coder::{Coder, FULL, Registers, Source};
use super::laid_out;
use super::open_block::{Desk, OpenBlock};
use super::passes::{self, Arithmetic, Floating, Left, Operations};
use super::portable::LOW_FIVE;
use super::tables::{AGAIN, ALONE, DECISION, FIRST};
use super::tile::{BOTTOM, BOTTOM_LINE, Four, Stripe, TOP_LINE, Tiles};
use std::arch::asm;
use std::arch::x86_64::*;
use std::mem::offset_of;

pub struct Avx2;

/// The states that follow the more likely symbol, and the less likely one.
const MORE: usize = offset_of!(Desk, next_states);
const LESS: usize = MORE + size_of::<[u64; 256]>();
/// Where the bits of the segment come from.
const SOURCE: usize = offset_of!(Desk, coder) + offset_of!(Coder, source);

/// The decision of `Portable::step`, for the text of an `asm!`: the compiler brings back a branch, or one conditional move too many, in one
/// place or another. `scale` is also in `i` when it ends; `qe`, `less_than` and `sum` are spoilt.
macro_rules! decision {
    () => {
        concat!(
            "movzx {i:e}, {state:l}\n",
            "shrx {qe}, {state}, {scale}\n",
            "mov {next}, [{desk} + {i}*8 + {more}]\n",
            "sub {interval}, {qe}\n",
            "mov {less_than}, {interval}\n",
            "sub {less_than}, {qe}\n", // below zero: the rest is the smaller part
            "mov {sum}, {code}\n",
            "add {sum}, {qe}\n", // below zero: the code is in the rest
            "cmovs {code}, {sum}\n",
            "cmovns {interval}, {qe}\n",
            "xor {sum}, {less_than}\n", // below zero: the likely symbol
            "cmovns {next}, [{desk} + {i}*8 + {less}]\n",
            "lzcnt {i}, {interval}\n",
            "cmp {i:e}, {scale:e}\n", // no shift, no new state
            "cmovne {state}, {next}\n",
            "mov {scale}, {i}\n",
        )
    };
}

impl Operations for Avx2 {
    #[inline(always)]
    unsafe fn step(registers: &mut Registers, desk: &Desk, state: &mut u64) -> u64 {
        let next: u64;
        // SAFETY: it reads the two tables of the desk alone, 256 entries each, at the low byte of the state word; the processor has BMI2
        // and LZCNT, which is asked of the caller.
        unsafe {
            asm!(
                decision!(),
                desk = in(reg) desk,
                state = inout(reg) *state,
                interval = inout(reg) registers.interval,
                code = inout(reg) registers.code,
                scale = inout(reg) registers.scale,
                next = out(reg) next,
                i = out(reg) _,
                qe = out(reg) _,
                less_than = out(reg) _,
                sum = out(reg) _,
                more = const MORE,
                less = const LESS,
                options(nostack, readonly, pure),
            )
        }
        next
    }

    #[inline(always)]
    unsafe fn near(block: &mut OpenBlock, stripe: Stripe) -> u32 {
        // SAFETY: asked of the caller.
        unsafe { near(block, stripe) }
    }

    #[inline(always)]
    unsafe fn left(block: &mut OpenBlock, stripe: Stripe, left: &mut Left) -> u32 {
        // SAFETY: asked of the caller.
        unsafe { what_is_left(block, stripe, left) }
    }
}

/// A pass, with these instructions.
#[target_feature(enable = "avx2,bmi1,bmi2,lzcnt,popcnt")]
pub fn pass<const BAND: usize, const KIND: usize>(desk: &mut Desk, block: &mut OpenBlock, plane: usize) {
    // SAFETY: `Avx2` wants the instructions that this function is compiled with.
    unsafe { passes::pass::<Avx2, BAND, KIND>(desk, block, plane) }
}

/// The first and the third step of a refinement (see `laid_out`) for those of these processors whose PEXT is slow.
#[target_feature(enable = "avx2,bmi1,bmi2,lzcnt,popcnt")]
pub fn lay_out(_desk: &mut Desk, block: &mut OpenBlock) {
    laid_out::lay_out(block);
}
#[target_feature(enable = "avx2,bmi1,bmi2,lzcnt,popcnt")]
pub fn put_back(block: &mut OpenBlock, plane: usize) {
    laid_out::put_back(block, plane);
}

/// Second step, for one block: what is left of its decisions, one after the other. Nearly all of them have the contexts [`AGAIN`] and
/// [`FIRST`], whose states stay in registers and change places when the context changes: no branch is ever guessed wrong.
#[target_feature(enable = "avx2,bmi1,bmi2,lzcnt,popcnt")]
pub fn decode(desk: &mut Desk, block: &mut OpenBlock) {
    let list = &block.refinement;
    let (mut k, mut n) = (list.done, list.alones_done());
    // the state of the last context met, and that of the other one; whether the last one was `FIRST`
    let (mut state, mut other) = (desk.states[AGAIN], desk.states[FIRST]);
    let mut was_first = 0;
    loop {
        let stop = block.refinement.alone(n);
        while k < stop {
            let mut count = (64 - k % 64).min(stop - k);
            let first = block.refinement.first.since(k);
            let changes = first ^ (first << 1 | was_first);
            // the decisions come in from below, and this bit falls out at the top after `count` of them
            let mut ones = 1u64 << (64 - count);
            let cut: u64;
            // SAFETY: what `step` reads, once a decision, and `Registers::refill`, whose reads stay in the stream of the block; it writes
            // to nothing but the count of the bits taken, in the desk. The processor has BMI1, BMI2 and LZCNT, as this function wants.
            unsafe {
                asm!(
                    "2:",
                    // the other state, if the context changes
                    "shr {changes}, 1",
                    "mov {i}, {state}",
                    "cmovc {state}, {other}",
                    "cmovc {other}, {i}",
                    // the decision
                    decision!(),
                    "cmp {i:e}, {full}",
                    "ja 4f",
                    "3:",
                    "bt {next:e}, 7",
                    "adc {ones}, {ones}",
                    "jnc 2b",
                    "xor {i:e}, {i:e}",
                    "jmp 5f",
                    // new bits of the segment, from the place that `qe` now is
                    "4:",
                    "sub {i}, 8",
                    "mov {qe}, [{desk} + {taken}]",
                    "lea {less_than}, [{qe} + {i}]",
                    "cmp {less_than}, [{desk} + {late}]",
                    "ja 6f",
                    "shlx {interval}, {interval}, {i}",
                    "shlx {code}, {code}, {i}",
                    "mov [{desk} + {taken}], {less_than}",
                    "cmp {qe}, [{desk} + {end}]",
                    "cmova {qe}, [{desk} + {end}]",
                    "mov {sum}, {qe}",
                    "shr {sum}, 3",
                    "add {sum}, [{desk} + {bits}]",
                    "mov {sum}, [{sum}]",
                    "bswap {sum}",
                    "and {qe:e}, 7",
                    "shlx {sum}, {sum}, {qe}",
                    "neg {i}",
                    "shrx {sum}, {sum}, {i}",
                    "add {code}, {sum}",
                    "mov {scale:e}, 8",
                    "jmp 3b",
                    // a late carry is on the way: `Registers::refill` knows what to do, and it goes on here after that
                    "6:",
                    "bt {next:e}, 7",
                    "adc {ones}, {ones}",
                    "setnc {i:l}",
                    "movzx {i:e}, {i:l}",
                    "5:",
                    desk = in(reg) &raw mut *desk,
                    interval = inout(reg) desk.coder.registers.interval,
                    code = inout(reg) desk.coder.registers.code,
                    scale = inout(reg) desk.coder.registers.scale,
                    state = inout(reg) state,
                    other = inout(reg) other,
                    changes = inout(reg) changes => _,
                    ones = inout(reg) ones,
                    i = out(reg) cut,
                    next = out(reg) _,
                    qe = out(reg) _,
                    less_than = out(reg) _,
                    sum = out(reg) _,
                    more = const MORE,
                    less = const LESS,
                    full = const FULL,
                    taken = const SOURCE + offset_of!(Source, taken),
                    late = const SOURCE + offset_of!(Source, late),
                    end = const SOURCE + offset_of!(Source, end),
                    bits = const SOURCE + offset_of!(Source, bits),
                    options(nostack),
                )
            }
            if cut != 0 {
                // it left before the end: how far it went, the bit that has not fallen out yet tells
                let done = (63 - ones.leading_zeros() as usize) - (64 - count);
                ones ^= 1 << (64 - count + done);
                count = done;
            }
            block.refinement.ones.set_since(k, ones.reverse_bits() >> (64 - count));
            was_first = first >> (count - 1) & 1;
            k += count;
            let Coder { registers, source } = &mut desk.coder;
            if registers.scale > FULL {
                // SAFETY: the desk has the decoder of the block.
                unsafe { registers.refill(source, block) }
            }
        }
        if k == block.refinement.count {
            break;
        }
        // SAFETY: the same, and the processor has what `Avx2` wants, as this function does.
        let mut coder = unsafe { Floating::<Avx2>::take(desk) };
        let decision = coder.decide(desk, block, ALONE);
        coder.leave(desk);
        block.refinement.ones.set_since(k, u64::from(decision & DECISION != 0));
        (k, n) = (k + 1, n + 1);
    }
    if was_first == 1 {
        (state, other) = (other, state);
    }
    (desk.states[AGAIN], desk.states[FIRST]) = (state, other);
}

/// `Operations::near`, four tiles at a time. (Those that the block does not have are empty.)
#[target_feature(enable = "avx2,bmi1,bmi2,lzcnt,popcnt")]
#[inline]
fn near(block: &mut OpenBlock, stripe: Stripe) -> u32 {
    let mut tiles = 0;
    for (half, i) in stripe.fours().into_iter().enumerate() {
        bring_borders(&mut block.negative, i);
        let significant = bring_borders(&mut block.significant, i);
        let near = _mm256_and_si256(_mm256_andnot_si256(significant, around(significant)), load(block.valid.four(i)));
        tiles |= filled(near) << (4 * half);
    }
    tiles
}

/// `Operations::left`, four tiles at a time: the operations of `portable::what_is_left`.
#[target_feature(enable = "avx2,bmi1,bmi2,lzcnt,popcnt")]
#[inline]
fn what_is_left(block: &mut OpenBlock, stripe: Stripe, left: &mut Left) -> u32 {
    let mut tiles = 0;
    let (all_items, all_whole) = (left.items.as_chunks_mut().0, left.whole.as_chunks_mut().0);
    for (half, i) in stripe.fours().into_iter().enumerate() {
        bring_borders(&mut block.negative, i);
        let significant = bring_borders(&mut block.significant, i);
        let valid = load(block.valid.four(i));
        let samples = _mm256_andnot_si256(_mm256_or_si256(significant, load(block.visited.four(i))), valid);
        *block.visited.four_mut(i) = [0; 4];
        let sides = _mm256_or_si256(_mm256_slli_epi64::<6>(significant), _mm256_srli_epi64::<6>(significant));
        let beside = _mm256_or_si256(significant, sides);
        let low_five = all(LOW_FIVE);
        let touched = _mm256_or_si256(beside, _mm256_add_epi64(_mm256_and_si256(beside, low_five), low_five));
        let whole = _mm256_andnot_si256(touched, _mm256_slli_epi64::<1>(_mm256_and_si256(valid, all(BOTTOM))));
        // 32 - 1: the five lower bits of a column, four of them its rows
        let columns = _mm256_sub_epi64(whole, _mm256_srli_epi64::<5>(whole));
        let whole = _mm256_srli_epi64::<4>(whole);
        let items = _mm256_or_si256(_mm256_andnot_si256(columns, samples), whole);
        store(&mut all_items[half], items);
        store(&mut all_whole[half], whole);
        tiles |= filled(items) << (4 * half);
    }
    tiles
}

/// Four tiles with the rows above and below them.
#[target_feature(enable = "avx2")]
#[inline]
pub fn with_borders(tiles: &Tiles, i: Four) -> __m256i {
    let above = _mm256_srli_epi64::<4>(_mm256_and_si256(load(tiles.four_above(i)), all(BOTTOM_LINE)));
    let below = _mm256_slli_epi64::<4>(_mm256_and_si256(load(tiles.four_below(i)), all(TOP_LINE)));
    _mm256_or_si256(load(tiles.four(i)), _mm256_or_si256(above, below))
}

/// The same, written back.
#[target_feature(enable = "avx2")]
#[inline]
fn bring_borders(tiles: &mut Tiles, i: Four) -> __m256i {
    let words = with_borders(tiles, i);
    store(tiles.four_mut(i), words);
    words
}

/// `tile::around`, in four tiles.
#[target_feature(enable = "avx2")]
#[inline]
fn around(set: __m256i) -> __m256i {
    let column = _mm256_or_si256(set, _mm256_or_si256(_mm256_slli_epi64::<1>(set), _mm256_srli_epi64::<1>(set)));
    _mm256_or_si256(
        column,
        _mm256_or_si256(_mm256_slli_epi64::<6>(column), _mm256_srli_epi64::<6>(column)),
    )
}

/// The same word four times.
#[target_feature(enable = "avx2")]
#[inline]
pub fn all(word: u64) -> __m256i {
    _mm256_set1_epi64x(word as i64)
}

/// Which of the four words are not zero, a bit each.
#[target_feature(enable = "avx2")]
#[inline]
pub fn filled(words: __m256i) -> u32 {
    let empty = _mm256_castsi256_pd(_mm256_cmpeq_epi64(words, _mm256_setzero_si256()));
    _mm256_movemask_pd(empty) as u32 ^ 0b1111
}

#[target_feature(enable = "avx2")]
#[inline]
pub fn load(from: &[u64; 4]) -> __m256i {
    // SAFETY: 32 bytes, wherever they are.
    unsafe { _mm256_loadu_si256(from.as_ptr().cast()) }
}

#[target_feature(enable = "avx2")]
#[inline]
pub fn store(to: &mut [u64; 4], words: __m256i) {
    // SAFETY: the same.
    unsafe { _mm256_storeu_si256(to.as_mut_ptr().cast(), words) }
}

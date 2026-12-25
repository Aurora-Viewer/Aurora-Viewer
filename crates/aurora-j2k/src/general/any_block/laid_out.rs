//! A refinement pass in three steps, for the processors whose PEXT and PDEP are operations like the others: laid out as a list of
//! decisions, decoded, put back in the tiles.
//!
//! Nothing becomes significant during such a pass: its samples and their contexts are known before its first decision. What is left between
//! two decisions is then next to nothing: one state in the place of another when the context changes. (Measured in December 2026 on blocks
//! of 8 bits a sample: a third less time than `passes::refinement`.)

use super::bmi2::{Bmi2, LESS, MORE, decision};
use super::coder::{Arithmetic, Desk, FULL, Floating, Registers, Segment, TABLES};
use super::samples::Samples;
use super::tables::{AGAIN, ALONE, DECISION, FIRST, States};
use super::tile::touching;
use std::arch::asm;
use std::arch::x86_64::*;

/// The pass, laid out. Its memory serves for the next one.
#[derive(Default)]
pub struct LaidOut {
    /// The tiles that have something to refine: their places, and these samples.
    tiles: Vec<(u32, u64)>,
    /// Whether the context of each decision is [`FIRST`]. It is [`AGAIN`] for the others, but for those of `alone`.
    first: Bits,
    /// What the decisions gave.
    ones: Bits,
    /// The decisions whose context is [`ALONE`], in order, then their number.
    alone: Vec<u32>,
}

/// A bit a decision, the first one lowest. There are 512 bytes for the 4096 decisions of the largest pass, and 8 to read or to write from
/// any of them.
struct Bits([u8; 8 * 65]);

impl Default for Bits {
    fn default() -> Self {
        Bits([0; _])
    }
}

impl Bits {
    /// 57 bits or more, from number `k` on.
    #[inline(always)]
    fn from(&self, k: u32) -> u64 {
        u64::from_le_bytes(*self.0[(k / 8) as usize..].first_chunk().expect("8 bytes more than bits")) >> (k % 8)
    }

    /// Writes `bits` from number `k` on: 57 at most, zeros above. What came before stays, and what was there is lost.
    #[inline(always)]
    fn set(&mut self, k: u32, bits: u64) {
        let to = self.0[(k / 8) as usize..].first_chunk_mut().expect("8 bytes more than bits");
        let before = u64::from(to[0]) & ((1 << (k % 8)) - 1);
        *to = (before | bits << (k % 8)).to_le_bytes();
    }
}

/// The pass of a block, on its last plane.
#[target_feature(enable = "avx2,bmi1,bmi2,lzcnt,popcnt")]
pub fn refinement(registers: &mut Registers, desk: &mut Desk, samples: &mut Samples) {
    let list = &mut desk.laid_out;
    list.lay_out(samples);
    list.decode(registers, &mut desk.states, &mut desk.segment);
    list.put_back(samples);
}

impl LaidOut {
    #[target_feature(enable = "avx2,bmi1,bmi2,lzcnt,popcnt")]
    fn lay_out(&mut self, samples: &mut Samples) {
        self.tiles.clear();
        self.alone.clear();
        let mut count = 0;
        let groups = samples.groups();
        let words = samples.words();
        for group in groups {
            for i in group.first..group.first + group.tiles {
                let (significant, set) = words.to_refine(i);
                if set == 0 {
                    continue;
                }
                let first = set & !words.refined[i];
                words.refined[i] |= set;
                let mut alone = first & !touching(significant);
                while alone != 0 {
                    let before = set & (alone.isolate_lowest_one() - 1);
                    self.alone.push(count + before.count_ones());
                    alone &= alone - 1;
                }
                self.first.set(count, _pext_u64(first, set));
                self.tiles.push((i as u32, set));
                count += set.count_ones();
            }
        }
        self.alone.push(count);
    }

    /// The decisions, one after the other. Nearly all of them have the contexts [`AGAIN`] and [`FIRST`], whose states stay in registers and
    /// change places when the context changes: no branch is ever guessed wrong.
    #[target_feature(enable = "avx2,bmi1,bmi2,lzcnt,popcnt")]
    fn decode(&mut self, registers: &mut Registers, states: &mut States, segment: &mut Segment) {
        // the state of the last context met, and that of the other one; whether the last one was `FIRST`
        let (mut state, mut other) = (states[AGAIN], states[FIRST]);
        let mut was_first = 0;
        let mut k = 0;
        for (n, &stop) in self.alone.iter().enumerate() {
            while k < stop {
                let count = (stop - k).min(56);
                let first = self.first.from(k) & ((1 << count) - 1);
                let changes = first ^ (first << 1 | was_first);
                let likely = if changes == 0 { take_likely(registers, state, count) } else { 0 };
                if likely > 0 {
                    self.ones.set(k, if state & 1 == 0 { 0 } else { (1 << likely) - 1 });
                    k += likely;
                    continue;
                }
                // (a decision alone, if it is one that the likely ones have led to)
                let count = if state >> 48 < SKEWED { 1 } else { count };
                let (ones, done) = run(registers, [&mut state, &mut other], changes, count);
                self.ones.set(k, ones);
                was_first = first >> (done - 1) & 1;
                k += done;
                if registers.scale > FULL {
                    registers.refill(segment);
                }
            }
            if n + 1 < self.alone.len() {
                // SAFETY: this function has what `Bmi2` wants.
                let mut coder = unsafe { Floating::<Bmi2>::take(registers) };
                let decision = coder.step(segment, &mut states[ALONE]);
                *registers = coder.leave();
                self.ones.set(k, u64::from(decision & DECISION != 0));
                k += 1;
            }
        }
        if was_first == 1 {
            (state, other) = (other, state);
        }
        (states[AGAIN], states[FIRST]) = (state, other);
    }

    #[target_feature(enable = "avx2,bmi1,bmi2,lzcnt,popcnt")]
    fn put_back(&self, samples: &mut Samples) {
        let words = samples.words();
        let mut k = 0;
        for &(i, set) in &self.tiles {
            // (32 samples at most)
            words.plane[i as usize] |= _pdep_u64(self.ones.from(k), set);
            k += set.count_ones();
        }
    }
}

/// Below that, the likely decisions of a context are taken some at a time: there are 20 or more between two that are looked at.
const SKEWED: u64 = 0x400;

/// Takes decisions of a context that give its likely symbol and change nothing but the interval, `count` at most, and says how many: all or
/// none, unless the context is [`SKEWED`]. That is how it goes in the late planes of a block.
#[target_feature(enable = "avx2,bmi1,bmi2,lzcnt,popcnt")]
#[inline]
fn take_likely(registers: &mut Registers, state: u64, count: u32) -> u32 {
    // SAFETY: this function has what `Bmi2` wants.
    let mut coder = unsafe { Floating::<Bmi2>::take(registers) };
    let (room, qe) = (coder.room(), state >> 48);
    let mut likely = u64::from(count);
    if likely * qe > room {
        if qe >= SKEWED {
            return 0;
        }
        likely = (room * u64::from(TABLES.inverses[(state & 127) as usize])) >> 32;
    }
    coder.shrink(likely * qe);
    *registers = coder.leave();
    likely as u32
}

/// Up to `count` decisions of two contexts, 1 to 64, until new bits of the segment are due: what they gave, the first one lowest, and how
/// many they are. `states`: that of the last context met, then the other one; `changes`: before which decisions they change places.
#[target_feature(enable = "avx2,bmi1,bmi2,lzcnt,popcnt")]
#[inline]
fn run(registers: &mut Registers, [state, other]: [&mut u64; 2], changes: u64, count: u32) -> (u64, u32) {
    // the decisions come in from below, and this bit falls out at the top after `count` of them
    let mut ones = 1u64 << (64 - count);
    let is_over: u64;
    // SAFETY: it reads the two arrays of `next_states` alone, 256 entries each, at the low byte of the state word; the processor has BMI2
    // and LZCNT, as this function wants.
    unsafe {
        asm!(
            "2:",
            // the other state, if the context changes
            "shr {changes}, 1",
            "mov {i}, {state}",
            "cmovc {state}, {other}",
            "cmovc {other}, {i}",
            decision!(),
            "bt {next:e}, 7",
            "adc {ones}, {ones}",
            "jc 3f",
            "cmp {scale:e}, {full}",
            "jbe 2b",
            // (there is no carry here, and there is one when it comes from above)
            "3:",
            "setc {i:l}",
            "movzx {i:e}, {i:l}",
            tables = in(reg) &raw const TABLES,
            interval = inout(reg) registers.interval,
            code = inout(reg) registers.code,
            scale = inout(reg) registers.scale,
            state = inout(reg) *state,
            other = inout(reg) *other,
            changes = inout(reg) changes => _,
            ones = inout(reg) ones,
            i = out(reg) is_over,
            next = out(reg) _,
            qe = out(reg) _,
            less_than = out(reg) _,
            sum = out(reg) _,
            more = const MORE,
            less = const LESS,
            full = const FULL,
            options(nostack, readonly),
        )
    }
    let mut done = count;
    if is_over == 0 {
        // where the bit that has not fallen out is
        let top = 63 - ones.leading_zeros();
        done = top - (64 - count);
        ones ^= 1 << top;
    }
    (ones.reverse_bits() >> (64 - done), done)
}

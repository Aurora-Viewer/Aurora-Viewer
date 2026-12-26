//! A batch of [`super::EightLanes`] with AVX2: vectors put its decisions in order and take its bits to the strings, and the steps between
//! the two are one loop in assembly.
//!
//! A step takes thirteen instructions, two of them being all that the choice between the parts of the interval needs: a comparison, and an
//! addition that takes its carry into the number of a table's row. The compiler makes nearly twice as many of it: it does not know that an
//! addition sets flags, and runs out of registers.

use super::super::super::instructions::Avx2;
use super::super::registers::{KEPT, ROWS, Row, take_out};
use super::super::{CodeString, SMALL_GROUP};
use super::{BATCH, LANES, Registers};
use std::arch::asm;
use std::arch::x86_64::*;
use std::mem::offset_of;

/// A byte for each lane, for each step of the groups of a batch.
type Steps = [[[u8; LANES]; SMALL_GROUP]; BATCH];

/// What a batch needs beside the registers.
#[repr(C, align(64))]
pub struct Memory {
    /// The contexts, whose places the shifts of the steps take; and eight times the values.
    steps: Steps,
    values: Steps,
    /// Where `steps` ends in this batch, and [`KEPT`]: the loop has no register left for them.
    end: *const u8,
    kept: u64,
}

impl Memory {
    pub fn new() -> Self {
        Memory {
            steps: [[[0; LANES]; SMALL_GROUP]; BATCH],
            values: [[[0; LANES]; SMALL_GROUP]; BATCH],
            end: std::ptr::null(),
            kept: KEPT,
        }
    }
}

/// [`super::code`].
pub fn code(_: Avx2, lanes: &mut Registers, lists: &[&[u8]; LANES], count: usize, strings: &mut [CodeString; LANES]) -> u32 {
    #[target_feature(enable = "avx2,bmi1,bmi2,lzcnt,popcnt")]
    fn code(lanes: &mut Registers, lists: &[&[u8]; LANES], count: usize, strings: &mut [CodeString; LANES]) -> u32 {
        for four in 0..count.div_ceil(4) {
            by_step(&mut lanes.memory, lists, four);
        }
        steps(lanes, count);
        to_strings(lanes, count, strings)
    }
    if count == 0 {
        return 0;
    }
    // SAFETY: the proof says that the processor has the instructions.
    unsafe { code(lanes, lists, count, strings) }
}

/// The decisions of four groups, the first ones of every list, then the second ones, and so on.
#[inline]
#[target_feature(enable = "avx2")]
fn by_step(memory: &mut Memory, lists: &[&[u8]; LANES], four: usize) {
    const FOUR: usize = 4 * SMALL_GROUP;
    let mut lists: [__m256i; LANES] = std::array::from_fn(|k| {
        let own: &[u8; FOUR] = lists[k][four * FOUR..]
            .first_chunk()
            .expect("a list goes on to a multiple of four groups");
        // SAFETY: 32 bytes.
        unsafe { _mm256_loadu_si256(own.as_ptr().cast()) }
    });
    // Rows to columns, in three rounds, each list with the one four further. In the end a vector has two steps of a group in its low half,
    // and the same two of the group after the next one in its high half.
    for _ in 0..3 {
        let before = lists;
        for k in 0..4 {
            lists[2 * k] = _mm256_unpacklo_epi8(before[k], before[k + 4]);
            lists[2 * k + 1] = _mm256_unpackhi_epi8(before[k], before[k + 4]);
        }
    }
    let steps = memory.steps[4 * four..].as_flattened_mut().as_chunks_mut::<4>().0;
    let values = memory.values[4 * four..].as_flattened_mut().as_chunks_mut::<4>().0;
    let mut store = |half: usize, steps_of: __m256i| {
        let context = _mm256_and_si256(steps_of, _mm256_set1_epi8(63));
        let value = _mm256_and_si256(_mm256_srli_epi16::<4>(steps_of), _mm256_set1_epi8(8));
        // SAFETY: 32 bytes each, at a multiple of 32 of an aligned array.
        unsafe {
            _mm256_store_si256(steps[half].as_mut_ptr().cast(), context);
            _mm256_store_si256(values[half].as_mut_ptr().cast(), value);
        }
    };
    for (two, pair) in lists.as_chunks::<2>().0.iter().enumerate() {
        store(two, _mm256_permute2x128_si256::<0x20>(pair[0], pair[1]));
        store(two + 4, _mm256_permute2x128_si256::<0x31>(pair[0], pair[1]));
    }
}

/// A step of lane `$k`, whose register is `$x`.
macro_rules! step {
    ($k:literal $x:literal) => {
        concat!(
            // its context
            "movzx {place:e}, byte ptr [{steps} + ", $k, "]\n",
            "mov {context}, qword ptr [{lanes} + 8 * {place} + {SIZE} * ", $k, "]\n",
            // the row for the value, and the number in it for the length of the interval
            "movzx {row:e}, {context:x}\n",
            "cmp {", $x, "}, {context}\n",
            "adc {row:l}, byte ptr [{steps} + {VALUES} + ", $k, "]\n",
            // the part of the interval that the value has; when its highest bit is set, it is long enough, and the context learns nothing
            "and {", $x, "}, qword ptr [{rows} + 8 * {row} + {KEPT}]\n",
            "add {", $x, "}, qword ptr [{rows} + 8 * {row} + {ADDED}]\n",
            "mov {row}, qword ptr [{rows} + 8 * {row} + {NEXT}]\n",
            "cmovs {row}, {context}\n",
            "mov qword ptr [{lanes} + 8 * {place} + {SIZE} * ", $k, "], {row}\n",
            // it grows back
            "lzcnt {place}, {", $x, "}\n",
            "shlx {", $x, "}, {", $x, "}, {place}\n",
            "mov byte ptr [{steps} + ", $k, "], {place:l}\n",
        )
    };
}

/// Lane `$k` after a group: its register is written down, and the bits that have left it are taken out.
macro_rules! after {
    ($k:literal $x:literal) => {
        concat!(
            "mov qword ptr [{steps} + {AFTER} + 8 * ",
            $k,
            "], {",
            $x,
            "}\n",
            "and {",
            $x,
            "}, qword ptr [{lanes} + {ONLY}]\n",
        )
    };
}

/// The steps of `count` groups, one at least.
///
/// Never part of its caller: the loop takes every register but those of the stack and of the frame, and a function with vectors on its
/// stack may keep one more to find them, which stops the build in some profiles.
#[inline(never)]
#[target_feature(enable = "avx2,bmi1,bmi2,lzcnt,popcnt")]
fn steps(lanes: &mut Registers, count: usize) {
    const MEMORY: usize = offset_of!(Registers, memory);
    const STEPS: usize = MEMORY + offset_of!(Memory, steps);
    // the row of `after` that a group writes is as far from the first one as the end of its steps is from the first step
    const GROUP_SIZE: usize = LANES * SMALL_GROUP;
    const { assert!(size_of::<[u64; LANES]>() == GROUP_SIZE && STEPS.is_multiple_of(GROUP_SIZE)) };
    // (the loop finds them where `lanes` starts)
    const { assert!(offset_of!(Registers, contexts) == 0) };
    let [mut x0, mut x1, mut x2, mut x3, mut x4, mut x5, mut x6, mut x7] = lanes.now;
    let all: *mut Registers = lanes;
    let first = all.cast::<u8>().wrapping_add(STEPS);
    assert!(0 < count && count <= BATCH);
    // SAFETY: all that is written is in `lanes`, by `all` alone: the steps have places of contexts there, under 64. All that is read is
    // there, too, or in `ROWS`, where the contexts have places, both those of `lanes` and those of the table.
    unsafe {
        (*all).memory.end = first.wrapping_add(count * GROUP_SIZE);
        asm!(
            "2:",
            step!(0 "x0"), step!(1 "x1"), step!(2 "x2"), step!(3 "x3"), step!(4 "x4"), step!(5 "x5"), step!(6 "x6"), step!(7 "x7"),
            "add {steps}, {LANES}",
            "test {steps:l}, {GROUP_SIZE} - 1",
            "jnz 2b",
            after!(0 "x0"), after!(1 "x1"), after!(2 "x2"), after!(3 "x3"), after!(4 "x4"), after!(5 "x5"), after!(6 "x6"), after!(7 "x7"),
            "cmp {steps}, qword ptr [{lanes} + {END}]",
            "jne 2b",
            x0 = inout(reg) x0, x1 = inout(reg) x1, x2 = inout(reg) x2, x3 = inout(reg) x3,
            x4 = inout(reg) x4, x5 = inout(reg) x5, x6 = inout(reg) x6, x7 = inout(reg) x7,
            lanes = in(reg) all,
            rows = in(reg) ROWS.as_ptr(),
            steps = inout(reg) first => _,
            place = out(reg) _, context = out(reg) _, row = out(reg) _,
            SIZE = const size_of::<super::Contexts>(),
            VALUES = const offset_of!(Memory, values) - offset_of!(Memory, steps),
            KEPT = const offset_of!(Row, kept),
            ADDED = const offset_of!(Row, added),
            NEXT = const offset_of!(Row, next),
            AFTER = const offset_of!(Registers, after) as isize - STEPS as isize,
            ONLY = const MEMORY + offset_of!(Memory, kept),
            END = const MEMORY + offset_of!(Memory, end),
            LANES = const LANES,
            GROUP_SIZE = const GROUP_SIZE,
            options(nostack),
        );
    }
    lanes.now = [x0, x1, x2, x3, x4, x5, x6, x7];
}

/// How many bits the lanes have lost in each of four groups.
type Counts = [[u8; LANES]; 4];

/// Takes the bits that have left the registers during `count` groups to the strings, and writes the sums of the shifts down. Gives the set
/// of the lanes that got lost.
#[inline]
#[target_feature(enable = "avx2,bmi1,bmi2,lzcnt,popcnt")]
fn to_strings(lanes: &mut Registers, count: usize, strings: &mut [CodeString; LANES]) -> u32 {
    // groups in which nothing leaves, up to a whole number of fours
    let whole = count.next_multiple_of(4);
    lanes.memory.steps[count..whole].fill([[0; LANES]; SMALL_GROUP]);
    lanes.after[count + 1..=whole].fill([0; LANES]);
    let (mut tails, mut shifts, mut lost) = (Tails::of(strings), _mm_setzero_si128(), 0);
    for from in (0..whole).step_by(4) {
        let counts = counts(lanes.memory.steps[from..].first_chunk().expect("a whole number of fours"));
        for (own, sum) in counts.iter().zip(&mut lanes.shifts[from + 1..]) {
            // SAFETY: 8 bytes, and 16.
            unsafe {
                shifts = _mm_add_epi16(shifts, _mm_cvtepu8_epi16(_mm_loadl_epi64(own.as_ptr().cast())));
                _mm_storeu_si128(sum.as_mut_ptr().cast(), shifts);
            }
        }
        let after = lanes.after[from + 1..].first_chunk().expect("a whole number of fours");
        // (no sum is beyond a byte when no group has more than 31)
        let most = |k: usize| counts.iter().fold(0_u8, |sum, own| sum.wrapping_add(own[k]));
        let fit = counts.as_flattened().iter().fold(0, |all, count| all | count) < 32 && (0..LANES).all(|k| most(k) <= 56);
        if fit {
            tails.append(&counts, after, strings);
        } else {
            tails.settle(strings);
            lost |= one_by_one(&counts, after, strings);
            tails = Tails::of(strings);
        }
    }
    tails.settle(strings);
    lost
}

/// The shifts of each group, all its steps together.
#[inline]
#[target_feature(enable = "avx2")]
fn counts(steps: &[[[u8; LANES]; SMALL_GROUP]; 4]) -> Counts {
    let group = |group: usize| {
        let steps = steps[group].as_ptr().cast::<__m256i>();
        // SAFETY: 64 bytes.
        unsafe { _mm256_add_epi8(_mm256_loadu_si256(steps), _mm256_loadu_si256(steps.add(1))) }
    };
    let two = |a, b| _mm256_add_epi8(_mm256_unpacklo_epi64(a, b), _mm256_unpackhi_epi64(a, b));
    let (first, last) = (two(group(0), group(1)), two(group(2), group(3)));
    let sums = _mm256_add_epi8(
        _mm256_permute2x128_si256::<0x20>(first, last),
        _mm256_permute2x128_si256::<0x31>(first, last),
    );
    let mut counts = [[0; LANES]; 4];
    // SAFETY: 32 bytes.
    unsafe { _mm256_storeu_si256(counts.as_mut_ptr().cast(), sums) };
    counts
}

/// What the strings have after their last whole byte: these bits, and so many.
struct Tails {
    bits: [__m256i; 2],
    counts: [__m256i; 2],
}

#[inline]
#[target_feature(enable = "avx2")]
fn load(numbers: &[u64]) -> __m256i {
    let four: &[u64; 4] = numbers.first_chunk().expect("four lanes");
    // SAFETY: 32 bytes.
    unsafe { _mm256_loadu_si256(four.as_ptr().cast()) }
}

#[inline]
#[target_feature(enable = "avx2")]
fn store(numbers: [__m256i; 2]) -> [u64; LANES] {
    let mut to = [0; LANES];
    // SAFETY: 32 bytes each.
    unsafe {
        _mm256_storeu_si256(to.as_mut_ptr().cast(), numbers[0]);
        _mm256_storeu_si256(to[4..].as_mut_ptr().cast(), numbers[1]);
    }
    to
}

impl Tails {
    #[inline]
    #[target_feature(enable = "avx2")]
    fn of(strings: &[CodeString; LANES]) -> Self {
        let (bits, counts) = (
            strings.each_ref().map(|string| string.tail),
            strings.each_ref().map(|string| u64::from(string.tail_bits)),
        );
        Tails {
            bits: [load(&bits), load(&bits[4..])],
            counts: [load(&counts), load(&counts[4..])],
        }
    }

    #[inline]
    #[target_feature(enable = "avx2")]
    fn settle(&self, strings: &mut [CodeString; LANES]) {
        let (bits, counts) = (store(self.bits), store(self.counts));
        for (string, (bits, count)) in strings.iter_mut().zip(bits.iter().zip(counts)) {
            (string.tail, string.tail_bits) = (*bits, count as u32);
        }
    }

    /// Appends four groups to the strings: 31 bits at most each, and 56 all together.
    #[inline]
    #[target_feature(enable = "avx2,bmi1,bmi2,lzcnt,popcnt")]
    fn append(&mut self, counts: &Counts, after: &[[u64; LANES]; 4], strings: &mut [CodeString; LANES]) {
        let zero = _mm256_setzero_si256();
        let (mut words, mut wholes, mut carries) = ([zero; 2], [zero; 2], 0);
        for half in 0..2 {
            let group = |group: usize| {
                // what is above the start of the interval, and under its length
                let field = _mm256_broadcastsi128_si256(_mm_setr_epi8(2, 3, 4, 5, -1, -1, -1, -1, 10, 11, 12, 13, -1, -1, -1, -1));
                let own: &[u8; 4] = counts[group][4 * half..].first_chunk().expect("four lanes");
                let count = _mm256_cvtepu8_epi64(_mm_cvtsi32_si128(i32::from_le_bytes(*own)));
                (_mm256_shuffle_epi8(load(&after[group][4 * half..]), field), count)
            };
            let join = |(bits, count), (next_bits, next_count)| {
                let bits = _mm256_add_epi64(_mm256_sllv_epi64(bits, next_count), next_bits);
                (bits, _mm256_add_epi64(count, next_count))
            };
            let new = join(join(group(0), group(1)), join(group(2), group(3)));
            let (all, total) = join((self.bits[half], self.counts[half]), new);
            let carry = _mm256_sllv_epi64(all, _mm256_sub_epi64(_mm256_set1_epi64x(63), total));
            carries |= (_mm256_movemask_pd(_mm256_castsi256_pd(carry)) as u32) << (4 * half);
            let (left, one) = (_mm256_and_si256(total, _mm256_set1_epi64x(7)), _mm256_set1_epi64x(1));
            self.bits[half] = _mm256_and_si256(all, _mm256_sub_epi64(_mm256_sllv_epi64(one, left), one));
            self.counts[half] = left;
            words[half] = _mm256_add_epi64(carry, carry);
            wholes[half] = _mm256_srli_epi64::<3>(total);
        }
        let (words, wholes) = (store(words), store(wholes));
        for (string, (&word, whole)) in strings.iter_mut().zip(words.iter().zip(wholes)) {
            string.push(word, whole as usize);
        }
        while carries != 0 {
            let k = carries.trailing_zeros() as usize;
            carries &= carries - 1;
            strings[k].carry(wholes[k] as usize);
        }
    }
}

/// The same for any counts, one group and one lane after the other. Gives the set of the lanes that had more bits than fit in a register.
#[cold]
fn one_by_one(counts: &Counts, after: &[[u64; LANES]; 4], strings: &mut [CodeString; LANES]) -> u32 {
    let mut lost = 0;
    for (counts, registers) in counts.iter().zip(after) {
        for (k, (&count, mut register)) in counts.iter().zip(*registers).enumerate() {
            lost |= u32::from(count > 31) << k;
            strings[k].add(take_out(&mut register), u32::from(count).min(31));
        }
    }
    lost
}

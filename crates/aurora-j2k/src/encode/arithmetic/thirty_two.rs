//! Thirty-two blocks in step, each in a lane of AVX2 vectors.
//!
//! A step codes a decision of every block. The states that a context has in all lanes are one vector, so a step looks for the state of each
//! lane among the fifteen vectors of the contexts that learn; all the rest is tables and additions. The bits that leave the intervals pile
//! up in 16 bits a lane, under a one that tells how many they are, and go to the strings after each group.

mod lanes;

use super::super::instructions::Avx2;
use super::eight::UnderWay;
use super::{CodeString, CoderState, GROUP, LEARNING, REFINED, STATES, Source};
pub use lanes::Lanes;
use std::arch::asm;
use std::arch::x86_64::*;

/// The contexts that a step chooses from: the fewer there are, the faster it is. So those of refined samples, which are alone in their
/// passes, change places there with the first ones.
const AT_ONCE: usize = 15;

/// Decisions, or parts of them, of the 32 lanes.
type Bytes = [u8; 32];
/// Numbers of 16 bits: lanes 0 to 7 and 16 to 23, then the others, which is the order that interleaving two vectors of bytes gives.
type Words = [[u16; 16]; 2];
/// Numbers of 64 bits, in the order that comes out of `Words` when they are interleaved twice more.
type Longs = [[u64; 4]; 8];

/// Where a lane is in `Words`, and in `Longs`.
fn word_of(lane: usize) -> (usize, usize) {
    (lane / 8 % 2, lane % 8 + lane / 16 * 8)
}

fn long_of(lane: usize) -> (usize, usize) {
    (lane % 16 / 2, lane % 2 + lane / 16 * 2)
}

/// There is one only where there is an [`Avx2`].
#[repr(C, align(32))]
pub struct ThirtyTwoLanes {
    /// By context, as in [`CoderState`].
    contexts: [Bytes; LEARNING],
    range: Words,
    low: Words,
    /// The bits of the strings that follow their last whole byte, and how many.
    tail: Longs,
    tail_bits: Longs,
    /// The decisions of a group by step.
    steps: Steps,
    /// The bits that leave the lanes during a group: one row a step at most, and one more; and three to fill up to a multiple of four.
    leaving: [Words; GROUP + 4],
}

#[repr(C, align(32))]
struct Steps([Bytes; GROUP]);

impl ThirtyTwoLanes {
    pub fn new(_: Avx2) -> Self {
        ThirtyTwoLanes {
            contexts: [[0; 32]; LEARNING],
            range: [[0x8000; 16]; 2],
            low: [[0; 16]; 2],
            tail: [[0; 4]; 8],
            tail_bits: [[0; 4]; 8],
            steps: Steps([[0; 32]; GROUP]),
            leaving: [[[0; 16]; 2]; GROUP + 4],
        }
    }

    /// [`Lanes::run`].
    pub fn run(&mut self, lanes: &mut Lanes, source: &mut impl Source) -> Vec<UnderWay> {
        #[target_feature(enable = "avx2,bmi1,bmi2,lzcnt,popcnt")]
        fn run(coder: &mut ThirtyTwoLanes, lanes: &mut Lanes, source: &mut impl Source) -> Vec<UnderWay> {
            lanes.run(coder, source)
        }
        // SAFETY: a `ThirtyTwoLanes` is the proof that the processor has the instructions.
        unsafe { run(self, lanes, source) }
    }

    /// A lane goes on from `state`, and with this string.
    fn start(&mut self, lane: usize, state: &CoderState, string: &CodeString) {
        self.contexts
            .iter_mut()
            .zip(state.contexts)
            .for_each(|(lanes, state)| lanes[lane] = state);
        let (vector, place) = word_of(lane);
        (self.range[vector][place], self.low[vector][place]) = (state.range, state.low);
        let (vector, place) = long_of(lane);
        (self.tail[vector][place], self.tail_bits[vector][place]) = (string.tail, string.tail_bits.into());
    }

    /// The contexts of refined samples and the first ones change places.
    fn swap_refined(&mut self, lane: usize) {
        let (first, others) = self.contexts.split_at_mut(REFINED.into());
        first
            .iter_mut()
            .zip(others)
            .for_each(|(a, b)| std::mem::swap(&mut a[lane], &mut b[lane]));
    }

    /// The bits of a lane's string that are still here go there.
    fn settle(&mut self, lane: usize, string: &mut CodeString) {
        let (vector, place) = long_of(lane);
        (string.tail, string.tail_bits) = (self.tail[vector][place], self.tail_bits[vector][place] as u32);
    }

    fn state(&self, lane: usize) -> CoderState {
        let (low, range) = self.interval(lane);
        let contexts = std::array::from_fn(|context| self.contexts[context][lane]);
        CoderState { contexts, low, range }
    }

    /// Where a lane's interval starts, and its length.
    fn interval(&self, lane: usize) -> (u16, u16) {
        let (vector, place) = word_of(lane);
        (self.low[vector][place], self.range[vector][place])
    }

    /// The set of the lanes whose pass ends `now`.
    #[inline(always)]
    fn due(&self, ends: &[u32; 32], now: u32) -> u32 {
        // SAFETY: a `ThirtyTwoLanes` is the proof that the processor has the instructions.
        unsafe { due(ends, now) }
    }

    /// Codes a group of every lane, the one that is `at` groups after its pointer. Gives the set of the lanes that had more bits at once
    /// than there is room for, bit `k` for lane `k`: their strings are wrong.
    ///
    /// # Safety
    /// These groups can be read.
    #[inline(always)]
    unsafe fn code(&mut self, lists: &[*const u8; 32], at: usize, strings: &mut [CodeString; 32]) -> u32 {
        // SAFETY: a `ThirtyTwoLanes` is the proof that the processor has the instructions; the caller promises the groups.
        unsafe { group(self, lists, at, strings) }
    }
}

#[inline]
#[target_feature(enable = "avx2")]
fn load(bytes: &Bytes) -> __m256i {
    // SAFETY: 32 bytes.
    unsafe { _mm256_loadu_si256(bytes.as_ptr().cast()) }
}

#[inline]
#[target_feature(enable = "avx2")]
fn load_words(words: &Words) -> [__m256i; 2] {
    // SAFETY: 32 bytes each.
    unsafe {
        [
            _mm256_loadu_si256(words[0].as_ptr().cast()),
            _mm256_loadu_si256(words[1].as_ptr().cast()),
        ]
    }
}

#[inline]
#[target_feature(enable = "avx2")]
fn store_words(to: &mut Words, words: [__m256i; 2]) {
    // SAFETY: 32 bytes each.
    unsafe {
        _mm256_storeu_si256(to[0].as_mut_ptr().cast(), words[0]);
        _mm256_storeu_si256(to[1].as_mut_ptr().cast(), words[1]);
    }
}

#[inline]
#[target_feature(enable = "avx2")]
fn due(ends: &[u32; 32], now: u32) -> u32 {
    let now = _mm256_set1_epi32(now as i32);
    let eight = |from: usize| {
        let eight: &[u32; 8] = ends[from..].first_chunk().expect("32 lanes");
        // SAFETY: 32 bytes.
        _mm256_cmpeq_epi32(now, unsafe { _mm256_loadu_si256(eight.as_ptr().cast()) })
    };
    let low = _mm256_packs_epi32(eight(0), eight(8));
    let bytes = _mm256_packs_epi16(low, _mm256_packs_epi32(eight(16), eight(24)));
    _mm256_movemask_epi8(_mm256_permutevar8x32_epi32(bytes, _mm256_setr_epi32(0, 4, 1, 5, 2, 6, 3, 7))) as u32
}

/// [`ThirtyTwoLanes::code`].
///
/// # Safety
/// The same.
#[inline]
#[target_feature(enable = "avx2,bmi1,bmi2,lzcnt,popcnt")]
unsafe fn group(coder: &mut ThirtyTwoLanes, lists: &[*const u8; 32], at: usize, strings: &mut [CodeString; 32]) -> u32 {
    // SAFETY: the caller promises the groups.
    unsafe { by_step(lists, at, &mut coder.steps) };
    let (rows, lost) = steps(coder);
    // rows that say that nothing has left, up to a whole number of fours
    coder.leaving[rows..rows.next_multiple_of(4)].fill([[2; 16]; 2]);
    for from in (0..rows).step_by(4) {
        to_strings(coder, from, strings);
    }
    lost
}

/// The first decision of every list, then the second ones, and so on.
///
/// # Safety
/// As for [`ThirtyTwoLanes::code`].
#[inline]
#[target_feature(enable = "avx2")]
unsafe fn by_step(lists: &[*const u8; 32], at: usize, to: &mut Steps) {
    // sixteen lists: register `r` then has their decisions number `r`, in its low half, and `r + 16`
    let half = |from: usize| -> [__m256i; 16] {
        // SAFETY: a group, as the caller promises.
        let mut lists: [__m256i; 16] =
            std::array::from_fn(|k| unsafe { _mm256_loadu_si256(lists[from + k].wrapping_add(at * GROUP).cast()) });
        // rows to columns: four times, each with the one eight further
        for _ in 0..4 {
            let before = lists;
            for k in 0..8 {
                lists[2 * k] = _mm256_unpacklo_epi8(before[k], before[k + 8]);
                lists[2 * k + 1] = _mm256_unpackhi_epi8(before[k], before[k + 8]);
            }
        }
        lists
    };
    let (first, last) = (half(0), half(16));
    let (early, late) = to.0.split_at_mut(GROUP / 2);
    for (r, (early, late)) in early.iter_mut().zip(late).enumerate() {
        // SAFETY: 32 bytes each.
        unsafe {
            _mm256_storeu_si256(early.as_mut_ptr().cast(), _mm256_permute2x128_si256::<0x20>(first[r], last[r]));
            _mm256_storeu_si256(late.as_mut_ptr().cast(), _mm256_permute2x128_si256::<0x31>(first[r], last[r]));
        }
    }
}

/// What a step needs of the states, sixteen of them in a register, twice.
#[repr(C, align(32))]
struct Tables([[Bytes; 3]; 5]);

/// The tables: the high byte of `qe` and its low one;
const QE_HIGH: usize = 0;
const QE_LOW: usize = 1;
/// by how many bits an interval of `qe` grows back when that is under 0x1000, and 0 otherwise;
const GROWTH: usize = 2;
/// the next states, 64 more telling that the more likely value changes.
const NEXT_LIKELY: usize = 3;
const NEXT_UNLIKELY: usize = 4;

static TABLES: Tables = {
    let mut tables = [[[0; 32]; 3]; 5];
    let mut i = 0;
    while i < STATES.len() {
        let state = STATES[i];
        let small = 0 < state.qe && state.qe < 0x1000;
        let row = [
            (state.qe >> 8) as u8,
            state.qe as u8,
            if small { state.qe.leading_zeros() as u8 } else { 0 },
            state.next_likely,
            state.next_unlikely | (state.switch as u8) << 6,
        ];
        let mut table = 0;
        while table < row.len() {
            tables[table][i / 16][i % 16] = row[table];
            tables[table][i / 16][i % 16 + 16] = row[table];
            table += 1;
        }
        i += 1;
    }
    Tables(tables)
};

/// The number of each context that a step chooses from, in all lanes.
#[repr(C, align(32))]
struct Names([Bytes; AT_ONCE]);

static NAMES: Names = {
    let mut names = [[0; 32]; AT_ONCE];
    let mut context = 0;
    while context < AT_ONCE {
        names[context] = [context as u8; 32];
        context += 1;
    }
    Names(names)
};

/// The steps of a group. Each row of `leaving` is what has left the lanes since the row before, under a one. Gives how many rows, and the
/// set of the lanes that got lost.
#[inline]
#[target_feature(enable = "avx2")]
fn steps(coder: &mut ThirtyTwoLanes) -> (usize, u32) {
    let zero = _mm256_setzero_si256();
    // nothing has left: a one, and under it a place for the carry
    let nothing = _mm256_set1_epi16(2);
    let (mut range, mut low) = (load_words(&coder.range), load_words(&coder.low));
    let mut leaving = [nothing; 2];
    let (mut rows, mut lost) = (0, 0);
    let mut contexts = coder.contexts.as_mut_ptr().cast::<__m256i>();
    // by context, the lanes whose decision has it: for the step under way and the next one
    let mut lanes_of = [[zero; AT_ONCE]; 2];
    // The states of the lanes for the contexts of a step.
    macro_rules! find {
        ($at:expr, $context:expr; $($c:literal)*) => {{
            let mut found = zero;
            $(
                let lanes = _mm256_cmpeq_epi8($context, load(&NAMES.0[$c]));
                lanes_of[$at % 2][$c] = lanes;
                // SAFETY: one of the vectors of `coder.contexts`, which is aligned.
                found = _mm256_or_si256(found, _mm256_and_si256(lanes, unsafe { _mm256_load_si256(contexts.add($c)) }));
            )*
            found
        }};
    }
    macro_rules! states {
        ($at:expr) => {{
            // (without the bit that the contexts of refined samples have more than those whose places they take)
            let context = _mm256_and_si256(load(&coder.steps.0[$at]), _mm256_set1_epi8(63 & !REFINED as i8));
            // the contexts that do not learn are called by their state
            let fixed = _mm256_and_si256(context, _mm256_cmpgt_epi8(context, _mm256_set1_epi8(31)));
            let found = [
                find!($at, context; 0 1 2 3 4),
                find!($at, context; 5 6 7 8 9),
                find!($at, context; 10 11 12 13 14),
            ];
            let found = _mm256_or_si256(_mm256_or_si256(found[0], found[1]), _mm256_or_si256(found[2], fixed));
            (context, found)
        }};
    }
    let (mut context, mut state) = states!(0);
    for at in 0..GROUP {
        // in the highest bit, whether the value is the less likely one
        let decision = load(&coder.steps.0[at]);
        let unlikely = _mm256_cmpgt_epi8(zero, _mm256_xor_si256(_mm256_add_epi8(state, state), decision));
        // a shuffle takes one of 16 bytes by the low bits of a place, and gives 0 where its highest bit is set
        let number = _mm256_and_si256(state, _mm256_set1_epi8(63));
        let beyond = _mm256_set1_epi8(0x70);
        let places = [
            _mm256_adds_epu8(number, beyond),
            _mm256_adds_epu8(_mm256_sub_epi8(number, _mm256_set1_epi8(16)), beyond),
            _mm256_sub_epi8(number, _mm256_set1_epi8(32)),
        ];
        let table = |which: usize| -> __m256i {
            let part = |k: usize| _mm256_shuffle_epi8(load(&TABLES.0[which][k]), places[k]);
            _mm256_or_si256(_mm256_or_si256(part(0), part(1)), part(2))
        };
        // Growing back is a product: by 16 to 0x8000 for a small `qe`, high and low byte apart,
        let (qe_high, qe_low, growth) = (table(QE_HIGH), table(QE_LOW), table(GROWTH));
        let powers = _mm256_broadcastsi128_si256(_mm_setr_epi8(0, 2, 4, 8, 16, 32, 64, -128, 0, 0, 0, 0, 0, 0, 0, 0));
        let small_low = _mm256_shuffle_epi8(powers, growth);
        let powers = _mm256_broadcastsi128_si256(_mm_setr_epi8(0, 0, 0, 0, 0, 0, 0, 0, 1, 2, 4, 8, 16, 32, 64, -128));
        let small_high = _mm256_shuffle_epi8(powers, growth);
        // and by 1 to 8 for all other parts, as their highest four bits tell.
        let by_top = _mm256_broadcastsi128_si256(_mm_setr_epi8(0, 8, 4, 4, 2, 2, 2, 2, 1, 1, 1, 1, 1, 1, 1, 1));
        let (mut settled, mut times, mut out, mut overflow) = ([zero; 2], [zero; 2], [zero; 2], [zero; 2]);
        for half in 0..2 {
            let words = |low, high| {
                if half == 0 {
                    _mm256_unpacklo_epi8(low, high)
                } else {
                    _mm256_unpackhi_epi8(low, high)
                }
            };
            let qe = words(qe_low, qe_high);
            let rest = _mm256_sub_epi16(range[half], qe);
            // The larger part goes to the more likely value. The upper one is `rest` long.
            let upper = _mm256_xor_si256(_mm256_cmpeq_epi16(_mm256_min_epu16(qe, rest), qe), words(unlikely, unlikely));
            let below = _mm256_and_si256(qe, upper);
            let start = _mm256_add_epi16(low[half], below);
            let no_carry = _mm256_cmpeq_epi16(_mm256_max_epu16(start, below), start);
            let part = _mm256_or_si256(_mm256_and_si256(rest, upper), _mm256_xor_si256(qe, below));
            let product = _mm256_or_si256(
                _mm256_shuffle_epi8(by_top, _mm256_srli_epi16::<12>(part)),
                _mm256_andnot_si256(upper, words(small_low, small_high)),
            );
            settled[half] = _mm256_srai_epi16::<15>(part);
            range[half] = _mm256_mullo_epi16(part, product);
            low[half] = _mm256_mullo_epi16(start, product);
            // the bits that leave, and the carry, which is just above them
            out[half] = _mm256_add_epi16(_mm256_mulhi_epu16(start, product), _mm256_andnot_si256(no_carry, product));
            let mut full = _mm256_mulhi_epu16(leaving[half], product);
            // SAFETY: a text without an instruction. Without it, the compiler makes both halves of the products in 32 bits.
            unsafe { asm!("/* {0} */", inout(ymm_reg) full, options(pure, nomem, nostack, preserves_flags)) };
            (overflow[half], times[half]) = (full, product);
        }
        let overflow = _mm256_or_si256(overflow[0], overflow[1]);
        if _mm256_testz_si256(overflow, overflow) == 0 {
            // some lane has no room left: a new row for all
            store_words(&mut coder.leaving[rows], leaving);
            rows += 1;
            leaving = [nothing; 2];
            // (15 bits at once, which only the smallest `qe` asks for, do not even fit in an empty row)
            let most = _mm256_set1_epi16(i16::MIN);
            let two = [_mm256_cmpeq_epi16(times[0], most), _mm256_cmpeq_epi16(times[1], most)];
            lost |= _mm256_movemask_epi8(_mm256_packs_epi16(two[0], two[1])) as u32;
        }
        for half in 0..2 {
            leaving[half] = _mm256_add_epi16(_mm256_mullo_epi16(leaving[half], times[half]), out[half]);
        }
        // a context learns when the interval had to grow back
        let next = _mm256_or_si256(
            _mm256_andnot_si256(unlikely, table(NEXT_LIKELY)),
            _mm256_and_si256(unlikely, table(NEXT_UNLIKELY)),
        );
        let next = _mm256_xor_si256(next, _mm256_and_si256(state, _mm256_set1_epi8(64)));
        let change = _mm256_andnot_si256(_mm256_packs_epi16(settled[0], settled[1]), _mm256_xor_si256(next, state));
        // The next step looks for its states before the changes of this one are written, so that it does not wait for them. A lane that has
        // the same context again takes its state from here.
        if at + 1 < GROUP {
            let (next_context, found) = states!(at + 1);
            let again = _mm256_cmpeq_epi8(next_context, context);
            state = _mm256_blendv_epi8(found, _mm256_xor_si256(state, change), again);
            context = next_context;
        }
        macro_rules! learn {
            ($($c:literal)*) => { $(
                let own = _mm256_and_si256(lanes_of[at % 2][$c], change);
                // SAFETY: as in `find`.
                unsafe { _mm256_store_si256(contexts.add($c), _mm256_xor_si256(_mm256_load_si256(contexts.add($c)), own)) };
            )* };
        }
        learn!(0 1 2 3 4 5 6 7 8 9 10 11 12 13 14);
        // SAFETY: a text without an instruction. Without it, the compiler has the contexts twice, there and on its stack.
        unsafe { asm!("/* {0} */", inout(reg) contexts, options(nostack, preserves_flags)) };
    }
    store_words(&mut coder.leaving[rows], leaving);
    store_words(&mut coder.range, range);
    store_words(&mut coder.low, low);
    (rows + 1, lost)
}

/// Appends four rows of `leaving` to the strings: a number of 56 bits at most for each lane, and a carry.
#[inline]
#[target_feature(enable = "avx2")]
fn to_strings(coder: &mut ThirtyTwoLanes, from: usize, strings: &mut [CodeString; 32]) {
    let zero = _mm256_setzero_si256();
    let four: &[Words; 4] = coder.leaving[from..].first_chunk().expect("a whole number of fours");
    let rows = four.map(|row| load_words(&row));
    // two rows into numbers of 32 bits, without the one above, and how many bits they have
    let join = |a: __m256i, b: __m256i, high: bool| -> (__m256i, __m256i) {
        let wide = |row| {
            if high {
                _mm256_unpackhi_epi16(row, zero)
            } else {
                _mm256_unpacklo_epi16(row, zero)
            }
        };
        // the exponent of a float tells where the one is: above a place for the carry, then the bits that count
        let count = |row| {
            let exponent = _mm256_srli_epi32::<23>(_mm256_castps_si256(_mm256_cvtepi32_ps(row)));
            _mm256_sub_epi32(exponent, _mm256_set1_epi32(127 + 1))
        };
        let without_one = |row, count| _mm256_sub_epi32(row, _mm256_sllv_epi32(_mm256_set1_epi32(2), count));
        let (a, b) = (wide(a), wide(b));
        let (count_a, count_b) = (count(a), count(b));
        let bits = _mm256_add_epi32(_mm256_sllv_epi32(without_one(a, count_a), count_b), without_one(b, count_b));
        (bits, _mm256_add_epi32(count_a, count_b))
    };
    // for each lane: its next bytes, the first one lowest, how many, and whether it has a carry
    let (mut words, mut counts, mut carries) = ([[0_u64; 4]; 8], [[0_u64; 4]; 8], 0);
    for quarter in 0..4 {
        let (vector, high) = (quarter / 2, quarter % 2 == 1);
        let (first, first_count) = join(rows[0][vector], rows[1][vector], high);
        let (last, last_count) = join(rows[2][vector], rows[3][vector], high);
        let count = _mm256_add_epi32(first_count, last_count);
        for half in 0..2 {
            let wide = |numbers| {
                if half == 0 {
                    _mm256_unpacklo_epi32(numbers, zero)
                } else {
                    _mm256_unpackhi_epi32(numbers, zero)
                }
            };
            let k = 2 * quarter + half;
            let bits = _mm256_add_epi64(_mm256_sllv_epi64(wide(first), wide(last_count)), wide(last));
            // SAFETY: 32 bytes.
            let (tail, tail_bits) = unsafe {
                (
                    _mm256_loadu_si256(coder.tail[k].as_ptr().cast()),
                    _mm256_loadu_si256(coder.tail_bits[k].as_ptr().cast()),
                )
            };
            let all = _mm256_add_epi64(_mm256_sllv_epi64(tail, wide(count)), bits);
            // (a lane that got lost may tell any number)
            let total = _mm256_and_si256(_mm256_add_epi64(tail_bits, wide(count)), _mm256_set1_epi64x(63));
            let carry = _mm256_sllv_epi64(all, _mm256_sub_epi64(_mm256_set1_epi64x(63), total));
            carries |= (_mm256_movemask_pd(_mm256_castsi256_pd(carry)) as u32) << (4 * k);
            let left = _mm256_and_si256(total, _mm256_set1_epi64x(7));
            let one = _mm256_set1_epi64x(1);
            let tail = _mm256_and_si256(all, _mm256_sub_epi64(_mm256_sllv_epi64(one, left), one));
            let turned = _mm256_broadcastsi128_si256(_mm_setr_epi8(7, 6, 5, 4, 3, 2, 1, 0, 15, 14, 13, 12, 11, 10, 9, 8));
            let word = _mm256_shuffle_epi8(_mm256_add_epi64(carry, carry), turned);
            // SAFETY: 32 bytes each.
            unsafe {
                _mm256_storeu_si256(coder.tail[k].as_mut_ptr().cast(), tail);
                _mm256_storeu_si256(coder.tail_bits[k].as_mut_ptr().cast(), left);
                _mm256_storeu_si256(words[k].as_mut_ptr().cast(), word);
                _mm256_storeu_si256(counts[k].as_mut_ptr().cast(), _mm256_srli_epi64::<3>(total));
            }
        }
    }
    let lane_of = |k: usize, place: usize| 2 * k + place % 2 + place / 2 * 16;
    for (k, (words, counts)) in words.iter().zip(&counts).enumerate() {
        for (place, (word, count)) in words.iter().zip(counts).enumerate() {
            strings[lane_of(k, place)].push(u64::from_be(*word), *count as usize);
        }
    }
    while carries != 0 {
        let first = carries.trailing_zeros() as usize;
        carries &= carries - 1;
        strings[lane_of(first / 4, first % 4)].carry(counts[first / 4][first % 4] as usize);
    }
}

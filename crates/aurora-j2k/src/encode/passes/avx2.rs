//! Sets of samples in a vector of 256 bits.

use super::super::arithmetic::ONE;
use super::super::instructions::Avx2;
use super::codes::{ALONE, FIRST, FOUR, SECOND, one_by_one};
use super::sets::{Machine, Set, WRITTEN};
use std::arch::asm;
use std::arch::x86_64::*;
use std::ops::{BitAnd, BitOr, BitXor, Not};

/// There is one only where there is an [`Avx2`]: it comes from [`Machine::load`], or from another one.
#[derive(Clone, Copy)]
pub struct Vector(__m256i);

impl BitAnd for Vector {
    type Output = Self;
    #[inline(always)]
    fn bitand(self, other: Self) -> Self {
        // SAFETY: a `Vector` is the proof that the processor has AVX2.
        Vector(unsafe { _mm256_and_si256(self.0, other.0) })
    }
}

impl BitOr for Vector {
    type Output = Self;
    #[inline(always)]
    fn bitor(self, other: Self) -> Self {
        // SAFETY: a `Vector` is the proof that the processor has AVX2.
        Vector(unsafe { _mm256_or_si256(self.0, other.0) })
    }
}

impl BitXor for Vector {
    type Output = Self;
    #[inline(always)]
    fn bitxor(self, other: Self) -> Self {
        // SAFETY: a `Vector` is the proof that the processor has AVX2.
        Vector(unsafe { _mm256_xor_si256(self.0, other.0) })
    }
}

impl Not for Vector {
    type Output = Self;
    #[inline(always)]
    fn not(self) -> Self {
        // SAFETY: a `Vector` is the proof that the processor has AVX2.
        Vector(unsafe { _mm256_xor_si256(self.0, _mm256_set1_epi8(-1)) })
    }
}

impl Set for Vector {
    #[inline(always)]
    fn store(self, rows: &mut [u64], y: usize) {
        let four: &mut [u64; 4] = rows[y..].first_chunk_mut().expect("a stripe has four rows");
        // SAFETY: 32 bytes; a `Vector` is the proof that the processor has AVX2.
        unsafe { _mm256_storeu_si256(four.as_mut_ptr().cast(), self.0) };
    }

    #[inline(always)]
    fn is_empty(self) -> bool {
        // SAFETY: a `Vector` is the proof that the processor has AVX2.
        unsafe { _mm256_testz_si256(self.0, self.0) == 1 }
    }

    #[inline(always)]
    fn further<const COLUMNS: i32>(self) -> Self {
        // SAFETY: a `Vector` is the proof that the processor has AVX2.
        Vector(unsafe { _mm256_slli_epi64::<COLUMNS>(self.0) })
    }

    #[inline(always)]
    fn back<const COLUMNS: i32>(self) -> Self {
        // SAFETY: a `Vector` is the proof that the processor has AVX2.
        Vector(unsafe { _mm256_srli_epi64::<COLUMNS>(self.0) })
    }

    #[inline(always)]
    fn down(self, above: Self) -> Self {
        // SAFETY: a `Vector` is the proof that the processor has AVX2.
        Vector(unsafe { _mm256_alignr_epi8::<8>(self.0, _mm256_permute2x128_si256::<0x21>(above.0, self.0)) })
    }

    #[inline(always)]
    fn up(self, below: Self) -> Self {
        // SAFETY: a `Vector` is the proof that the processor has AVX2.
        Vector(unsafe { _mm256_alignr_epi8::<8>(_mm256_permute2x128_si256::<0x21>(self.0, below.0), self.0) })
    }
}

impl Machine for Avx2 {
    type Set = Vector;
    /// In four parts.
    type Sum = Vector;
    type Bytes = Eights;

    #[inline(always)]
    fn load(self, rows: &[u64], y: usize) -> Vector {
        let four: &[u64; 4] = rows[y..].first_chunk().expect("a stripe has four rows");
        // SAFETY: 32 bytes; `self` is the proof that the processor has AVX2.
        Vector(unsafe { _mm256_loadu_si256(four.as_ptr().cast()) })
    }

    #[inline(always)]
    fn count(self, count: Vector, set: Vector) -> Vector {
        // SAFETY: `self` is the proof that the processor has AVX2.
        Vector(unsafe { add_count(count.0, set.0) })
    }

    #[inline(always)]
    fn no_sum(self) -> Vector {
        self.none()
    }

    #[inline(always)]
    fn twice_and(self, sum: Vector, count: Vector) -> Vector {
        // SAFETY: `self` is the proof that the processor has AVX2.
        Vector(unsafe { _mm256_add_epi64(_mm256_add_epi64(sum.0, sum.0), _mm256_sad_epu8(count.0, _mm256_setzero_si256())) })
    }

    #[inline(always)]
    fn total(self, sum: Vector) -> i32 {
        // SAFETY: `self` is the proof that the processor has AVX2.
        unsafe {
            let two = _mm_add_epi64(_mm256_castsi256_si128(sum.0), _mm256_extracti128_si256::<1>(sum.0));
            _mm_cvtsi128_si32(_mm_add_epi64(two, _mm_unpackhi_epi64(two, two)))
        }
    }

    #[inline(always)]
    fn arrange(self, bytes: &[Vector; 8]) -> Eights {
        // SAFETY: `self` is the proof that the processor has AVX2.
        unsafe { arrange(bytes) }
    }

    #[inline(always)]
    fn take_out<const COUNT: usize>(
        self,
        bytes: &Eights,
        members: [Vector; COUNT],
        groups: usize,
        to: [&mut [u8; WRITTEN]; COUNT],
    ) -> [usize; COUNT] {
        // SAFETY: `self` is the proof that the processor has AVX2 and POPCNT.
        unsafe { take_out(bytes, members, groups, to) }
    }

    #[inline(always)]
    fn decisions(self, codes: &[u8], count: usize, to: &mut [u8]) -> usize {
        // SAFETY: `self` is the proof that the processor has AVX2, BMI2 and POPCNT.
        unsafe { decisions(codes, count, to) }
    }
}

/// [`Machine::count`], which has a byte for each eight columns of a row: `count` and the bits of the same byte of `set`, eight at most.
#[inline]
#[target_feature(enable = "avx2")]
fn add_count(count: __m256i, set: __m256i) -> __m256i {
    let ones = _mm256_broadcastsi128_si256(_mm_setr_epi8(0, 1, 1, 2, 1, 2, 2, 3, 1, 2, 2, 3, 2, 3, 3, 4));
    let four = _mm256_set1_epi8(15);
    let (low, high) = (_mm256_and_si256(set, four), _mm256_and_si256(_mm256_srli_epi64::<4>(set), four));
    _mm256_add_epi8(
        count,
        _mm256_add_epi8(_mm256_shuffle_epi8(ones, low), _mm256_shuffle_epi8(ones, high)),
    )
}

/// For any set among eight samples, two columns of four, where its members are, in the order of the scan. Row `r` of column `c` is bit
/// `2 r + c` of the set, and byte `2 r + c` of the eight. (One more entry, so that 16 bytes can be read anywhere.)
static PLACES: [u64; 257] = {
    let mut table = [0; 257];
    let mut set = 0;
    while set < 256 {
        let (mut i, mut found) = (0, 0);
        while i < 8 {
            let place = i % 4 * 2 + i / 4;
            if set >> place & 1 == 1 {
                table[set] |= (place as u64) << (8 * found);
                found += 1;
            }
            i += 1;
        }
        set += 1;
    }
    table
};

/// The bytes of a stripe, those of two columns together: the eight of the columns `8 g + 2 j` and the next one is number `8 j + g`.
pub struct Eights([[__m256i; 2]; 4]);

/// [`Machine::arrange`].
#[inline]
#[target_feature(enable = "avx2")]
fn arrange(bytes: &[Vector; 8]) -> Eights {
    let mut eights = [[_mm256_setzero_si256(); 2]; 4];
    let order = _mm256_setr_epi32(0, 4, 1, 5, 2, 6, 3, 7);
    for (eights, two) in eights.iter_mut().zip(bytes.as_chunks::<2>().0) {
        // rows 0 and 2, and 1 and 3, column by column; then 0 and 1, and 2 and 3: groups 0 to 3, then the others
        let (mut even, mut odd) = (_mm256_unpacklo_epi8(two[0].0, two[1].0), _mm256_unpackhi_epi8(two[0].0, two[1].0));
        // SAFETY: a text without an instruction. Not knowing that these two are unchanged, the compiler keeps the four shuffles as they are
        // written; it makes six of them otherwise.
        unsafe { asm!("/* {0} {1} */", inout(ymm_reg) even, inout(ymm_reg) odd, options(pure, nomem, nostack, preserves_flags)) };
        eights[0] = _mm256_permutevar8x32_epi32(_mm256_unpacklo_epi16(even, odd), order);
        eights[1] = _mm256_permutevar8x32_epi32(_mm256_unpackhi_epi16(even, odd), order);
    }
    Eights(eights)
}

/// [`Machine::take_out`]. Where there are several sets, those that have no member are passed over: a quarter are such ones.
#[inline]
#[target_feature(enable = "avx2,popcnt")]
fn take_out<const COUNT: usize>(
    eights: &Eights,
    members: [Vector; COUNT],
    groups: usize,
    to: [&mut [u8; WRITTEN]; COUNT],
) -> [usize; COUNT] {
    const { assert!(COUNT <= 3) };
    let mut ends = to.map(|to| to.as_mut_ptr());
    let starts = ends;
    if COUNT == 1 {
        // SAFETY: there is room for [`WRITTEN`] bytes.
        unsafe { take_out_of::<1>(eights, &members, groups, &mut ends) };
    } else {
        // the sets that have members come first
        let (mut some, mut to) = (members, ends);
        let (mut which, mut count) = ([0; COUNT], 0);
        for (k, &members) in members.iter().enumerate() {
            (which[count], some[count], to[count]) = (k, members, ends[k]);
            count += usize::from(!members.is_empty());
        }
        // SAFETY: there is room for [`WRITTEN`] bytes in each.
        unsafe {
            match count {
                0 => {}
                1 => take_out_of::<1>(eights, &some, groups, &mut to),
                2 => take_out_of::<2>(eights, &some, groups, &mut to),
                _ => take_out_of::<3>(eights, &some, groups, &mut to),
            }
        }
        for (&k, &to) in which.iter().zip(&to).take(count) {
            ends[k] = to;
        }
    }
    std::array::from_fn(|k| ends[k] as usize - starts[k] as usize)
}

/// For the first `COUNT` sets of `members`: a shuffle for each of the eights takes the members of a set out. `ends` moves past them.
///
/// # Safety
/// [`WRITTEN`] bytes can be written from each of the first `COUNT` places of `ends` on.
#[inline]
#[target_feature(enable = "avx2,popcnt")]
unsafe fn take_out_of<const COUNT: usize>(Eights(eights): &Eights, members: &[Vector], groups: usize, ends: &mut [*mut u8]) {
    let ends: &mut [*mut u8; COUNT] = ends.first_chunk_mut().expect("there are as many sets");
    let mut sets = [_mm256_setzero_si256(); COUNT];
    for (set, members) in sets.iter_mut().zip(members) {
        *set = eights_of(members.0);
    }
    let mut to = *ends;
    // SAFETY: a text without an instruction, then reads of `eights` and `sets` at numbers under 32, and of `PLACES` at a byte, which has
    // one more entry; and eight bytes written past those of the members before, which are 248 at most. Not knowing what `eights` and `sets`
    // hold, the compiler reads them from memory; it would take each eight out of a register otherwise, which is slower.
    unsafe {
        let (mut eight, mut set) = (eights.as_ptr().cast::<u8>(), sets.as_ptr().cast::<u8>());
        asm!("/* {0} {1} */", inout(reg) eight, inout(reg) set, options(nostack, preserves_flags));
        for g in 0..8 {
            // (the count is not that of the loop, which stays unrolled so)
            if g == groups {
                break;
            }
            for j in 0..4 {
                let bytes = _mm_loadl_epi64(eight.add(8 * (8 * j + g)).cast());
                for (k, to) in to.iter_mut().enumerate() {
                    let members = usize::from(*set.add(32 * k + 8 * j + g));
                    let found = _mm_shuffle_epi8(bytes, _mm_loadu_si128(PLACES.as_ptr().add(members).cast()));
                    _mm_storel_epi64(to.cast(), found);
                    *to = to.add(members.count_ones() as usize);
                }
            }
        }
    }
    *ends = to;
}

/// A set as the bytes of [`Eights`] are: the members of the eight of number `8 j + g` are byte `g` of row `j`.
#[inline]
#[target_feature(enable = "avx2")]
fn eights_of(members: __m256i) -> __m256i {
    // Two exchanges of bits do it: between the rows of a pair by two columns, then between the pairs by four.
    let two = _mm256_setr_epi64x(2, 64, 2, 64);
    let stay = _mm256_setr_epi64x(
        0x3333_3333_3333_3333,
        !0x3333_3333_3333_3333,
        0x3333_3333_3333_3333,
        !0x3333_3333_3333_3333,
    );
    let other = _mm256_shuffle_epi32::<0x4E>(members);
    let moved = _mm256_or_si256(
        _mm256_sllv_epi64(other, two),
        _mm256_srlv_epi64(other, _mm256_shuffle_epi32::<0x4E>(two)),
    );
    let sets = _mm256_or_si256(_mm256_and_si256(members, stay), _mm256_andnot_si256(stay, moved));
    let four = _mm256_setr_epi64x(4, 4, 64, 64);
    let stay = _mm256_setr_epi64x(
        0x0F0F_0F0F_0F0F_0F0F,
        0x0F0F_0F0F_0F0F_0F0F,
        !0x0F0F_0F0F_0F0F_0F0F,
        !0x0F0F_0F0F_0F0F_0F0F,
    );
    let other = _mm256_permute4x64_epi64::<0x4E>(sets);
    let moved = _mm256_or_si256(
        _mm256_sllv_epi64(other, four),
        _mm256_srlv_epi64(other, _mm256_permute4x64_epi64::<0x4E>(four)),
    );
    _mm256_or_si256(_mm256_and_si256(sets, stay), _mm256_andnot_si256(stay, moved))
}

/// For eight pairs of bytes, some of which only have their first one (those in the set), where the bytes are.
static PAIRS: [[u8; 16]; 256] = {
    let mut table = [[0; 16]; 256];
    let mut alone = 0;
    while alone < 256 {
        let (mut pair, mut found) = (0, 0);
        while pair < 8 {
            table[alone][found] = 2 * pair;
            found += 1;
            if alone >> pair & 1 == 0 {
                table[alone][found] = 2 * pair + 1;
                found += 1;
            }
            pair += 1;
        }
        alone += 1;
    }
    table
};

/// [`Machine::decisions`], 32 codes at a time.
#[inline]
#[target_feature(enable = "avx2,bmi2,popcnt")]
fn decisions(codes: &[u8], count: usize, to: &mut [u8]) -> usize {
    assert!(codes.len() >= count + 32 && to.len() >= 4 * count + 64);
    // SAFETY: 16 bytes.
    let twice = |table: &[u8; 16]| _mm256_broadcastsi128_si256(unsafe { _mm_loadu_si128(table.as_ptr().cast()) });
    let (firsts, seconds) = (twice(&FIRST), twice(&SECOND));
    let half = _mm256_set1_epi8(15);
    let (mut from, mut written) = (0, 0);
    while from < count {
        // SAFETY: 32 bytes, which are there as `from` is under `count`.
        let here = unsafe { _mm256_loadu_si256(codes.as_ptr().add(from).cast()) };
        let first = _mm256_shuffle_epi8(firsts, _mm256_and_si256(here, half));
        let second = _mm256_shuffle_epi8(seconds, _mm256_and_si256(_mm256_srli_epi16::<4>(here), half));
        let fours = _mm256_movemask_epi8(_mm256_slli_epi16::<1>(first)) as u32;
        let alone = _mm256_cmpeq_epi8(second, _mm256_setzero_si256());
        let first = _mm256_xor_si256(first, _mm256_andnot_si256(alone, _mm256_set1_epi8(ONE as i8)));
        let alone = _mm256_movemask_epi8(alone) as u32;
        // the two decisions of each code side by side: those of the codes 0 to 7 and 16 to 23, then the others
        let (even, odd) = (_mm256_unpacklo_epi8(first, second), _mm256_unpackhi_epi8(first, second));
        let eights = alone.to_le_bytes();
        // SAFETY: 16 bytes each. No code before these has given more than four decisions, so `written` is 4 `from` at most, and what is
        // written ends 64 bytes further at most.
        let end = unsafe {
            let places = |low: usize, high: usize| {
                let rows = [&PAIRS[usize::from(eights[low])], &PAIRS[usize::from(eights[high])]];
                _mm256_loadu2_m128i(rows[1].as_ptr().cast(), rows[0].as_ptr().cast())
            };
            let (even, odd) = (_mm256_shuffle_epi8(even, places(0, 2)), _mm256_shuffle_epi8(odd, places(1, 3)));
            let found = [
                _mm256_castsi256_si128(even),
                _mm256_castsi256_si128(odd),
                _mm256_extracti128_si256::<1>(even),
                _mm256_extracti128_si256::<1>(odd),
            ];
            found.into_iter().zip(eights).fold(written, |at, (found, alone)| {
                _mm_storeu_si128(to.as_mut_ptr().add(at).cast(), found);
                at + 16 - alone.count_ones() as usize
            })
        };
        // How many of these codes count: not those past the last one, nor those from the first one of four decisions on, which the tables
        // do not have. (One code in two hundred is such a one.)
        let usable = (count - from).min(fours.trailing_zeros() as usize);
        if usable == 32 {
            (from, written) = (from + 32, end);
            continue;
        }
        written += 2 * usable - _bzhi_u32(alone, usable as u32).count_ones() as usize;
        from += usable;
        if from < count {
            written += one_by_one(&codes[from..from + 1], &mut to[written..]);
            from += 1;
        }
    }
    written
}

// (`FOUR` is alone in its bit: no context has a number so high)
const _: () = assert!(SECOND[ALONE as usize] == 0 && FOUR == 0x40);

//! The first and the third step of a refinement (see `laid_out`) with PEXT and PDEP, for the processors that run them at full speed. There,
//! three steps are the best way for a block that refines by itself too.

use super::avx2::{decode, filled, load, store, with_borders};
use super::laid_out::ROOM;
use super::open_block::{Desk, OpenBlock};
use super::tile::Stripe;
use std::arch::x86_64::*;

/// The pass of a block that refines by itself.
#[target_feature(enable = "avx2,bmi1,bmi2,lzcnt,popcnt")]
pub fn pass(desk: &mut Desk, block: &mut OpenBlock, plane: usize) {
    lay_out(desk, block);
    decode(desk, block);
    put_back(block, plane);
}

/// First step.
#[target_feature(enable = "avx2,bmi1,bmi2,lzcnt,popcnt")]
pub fn lay_out(desk: &mut Desk, block: &mut OpenBlock) {
    // The tiles that have something to refine are brought to the front, four at a time and without a branch on how many they are; and with
    // them their samples refined for the first time, and those of these that touch no significant one.
    let Desk { first, alone, .. } = desk;
    let list = &mut block.refinement;
    let mut n = 0;
    let mut any_alone = _mm256_setzero_si256();
    for stripe in 0..block.stripes {
        for i in Stripe::new(stripe).fours() {
            let significant = with_borders(&block.significant, i);
            let set = _mm256_andnot_si256(
                load(block.visited.four(i)),
                _mm256_and_si256(significant, load(block.valid.four(i))),
            );
            let refined = load(block.refined.four(i));
            store(block.refined.four_mut(i), _mm256_or_si256(refined, set));
            let new = _mm256_andnot_si256(refined, set);
            let new_alone = _mm256_andnot_si256(touching(significant), new);
            any_alone = _mm256_or_si256(any_alone, new_alone);
            let some = filled(set) as usize;
            let order = load(&TO_THE_FRONT[some]);
            for (to, words) in [(&mut list.set, set), (&mut *first, new), (&mut *alone, new_alone)] {
                store(four_from(to, n), _mm256_permutevar8x32_epi32(words, order));
            }
            let places = i.number() as u32 * 0x0101_0101 + NUMBERS[some];
            list.place[n..n + 4].copy_from_slice(&places.to_le_bytes());
            n += some.count_ones() as usize;
        }
    }
    list.tiles = n;
    // The list, written 8 bytes at a time from the byte where the next decision goes.
    let any_alone = _mm256_testz_si256(any_alone, any_alone) == 0;
    let (mut k, mut word, mut alones) = (0, 0, 0);
    for ((&set, &first), &alone) in list.set[..n].iter().zip(&*first).zip(&*alone) {
        if any_alone {
            let mut alone = _pext_u64(alone, set);
            while alone != 0 {
                list.alone[alones] = (k + alone.trailing_zeros() as usize) as u16;
                alones += 1;
                alone &= alone - 1;
            }
        }
        word |= _pext_u64(first, set) << (k % 8);
        list.first.set_word_at(k / 8, word);
        let next = k + set.count_ones() as usize;
        word >>= 8 * (next / 8 - k / 8);
        k = next;
    }
    (list.count, list.done, list.alones) = (k, 0, alones);
}

#[inline(always)]
fn four_from(words: &mut [u64; ROOM], n: usize) -> &mut [u64; 4] {
    words[n..].first_chunk_mut().expect("three more words than tiles")
}

/// `passes::touching`, in four tiles.
#[target_feature(enable = "avx2")]
#[inline]
fn touching(significant: __m256i) -> __m256i {
    let above_and_below = _mm256_or_si256(_mm256_slli_epi64::<1>(significant), _mm256_srli_epi64::<1>(significant));
    let column = _mm256_or_si256(significant, above_and_below);
    _mm256_or_si256(
        above_and_below,
        _mm256_or_si256(_mm256_slli_epi64::<6>(column), _mm256_srli_epi64::<6>(column)),
    )
}

/// For each set of the four words of a register, the order of its halves that brings these words to the front; and their numbers, a byte
/// each.
static TO_THE_FRONT: [[u64; 4]; 16] = {
    let (mut order, mut some) = ([[0; 4]; 16], 0);
    while some < 16 {
        let (mut word, mut n) = (0, 0);
        while word < 4 {
            if some >> word & 1 == 1 {
                order[some][n] = (2 * word) | ((2 * word + 1) << 32);
                n += 1;
            }
            word += 1;
        }
        some += 1;
    }
    order
};
static NUMBERS: [u32; 16] = {
    let (mut numbers, mut some) = ([0; 16], 0);
    while some < 16 {
        let (mut word, mut n) = (0, 0);
        while word < 4 {
            if some >> word & 1 == 1 {
                numbers[some] |= word << (8 * n);
                n += 1;
            }
            word += 1;
        }
        some += 1;
    }
    numbers
};

/// Third step.
#[target_feature(enable = "avx2,bmi1,bmi2,lzcnt,popcnt")]
pub fn put_back(block: &mut OpenBlock, plane: usize) {
    let list = &block.refinement;
    let magnitude = &mut block.magnitude[plane].0;
    let mut k = 0;
    for (&set, &place) in list.set[..list.tiles].iter().zip(&list.place) {
        // 32 samples at most, from the byte where the first one is
        let ones = list.ones.word_at(k / 8) >> (k % 8);
        magnitude[usize::from(place)] |= _pdep_u64(ones, set);
        k += set.count_ones() as usize;
    }
}

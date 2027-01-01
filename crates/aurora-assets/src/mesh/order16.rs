//! Specialized 16-bit ordering for ordinary mesh faces. Adapted from
//! meshoptimizer 1.3's vcacheoptimizer.cpp as shipped in meshopt 0.7.0.
//! MIT notice from meshoptimizer.h, also reproduced in NOTICE.md.
//! Recheck the score tables and output order when upgrading meshopt.
/*
 * Copyright (c) 2016-2026 Arseny Kapoulkine
 *
 * Permission is hereby granted, free of charge, to any person
 * obtaining a copy of this software and associated documentation
 * files (the "Software"), to deal in the Software without
 * restriction, including without limitation the rights to use,
 * copy, modify, merge, publish, distribute, sublicense, and/or sell
 * copies of the Software, and to permit persons to whom the
 * Software is furnished to do so, subject to the following
 * conditions:
 *
 * The above copyright notice and this permission notice shall be
 * included in all copies or substantial portions of the Software.
 *
 * THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND,
 * EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES
 * OF MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND
 * NONINFRINGEMENT. IN NO EVENT SHALL THE AUTHORS OR COPYRIGHT
 * HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER LIABILITY,
 * WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING
 * FROM, OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR
 * OTHER DEALINGS IN THE SOFTWARE.
 */

use std::cell::RefCell;

thread_local! {
    static TABLES: RefCell<aurora_mesh::order::Scratch> = RefCell::default();
}

// Faces of any size: `aurora_mesh::order` keeps two sizes of tables, gives
// back those of the largest faces, and refuses by itself what would take
// a time without measure.
#[inline]
fn fits(input: &[u16]) -> bool {
    input.len() >= 6 && input.len().is_multiple_of(3)
}

// Each pair owns a disjoint, increasing vertex range. Its first
// triangle can only select the second one or advance the input cursor.
// No live vertex survives a pair. A final lone triangle is also safe.
// Check every index before skipping the sort.
#[inline(never)]
fn isolated_pairs(input: &[u16], count: usize) -> bool {
    let mut lower = 0;
    for pair in input.chunks(6) {
        let mut hi = 0;
        for &idx in pair {
            if usize::from(idx) < lower {
                return false;
            }
            hi = hi.max(idx);
        }
        if hi as usize >= count {
            return false;
        }
        lower = usize::from(hi) + 1;
    }
    true
}

// Welded ribbons (notably double-sided hair) often come in exactly
// the order the optimizer emits. Each run starts with three fresh
// consecutive ids. Each further triangle shares an edge with the last
// and appends a fresh id. After the first edge, the shared edge always
// includes the id the last triangle introduced.
//
// Only the next triangle touches two cached vertices. All later
// neighbors share at most one, the same surviving vertex. Discount its
// score on both sides: the next triangle still has the expiring vertex
// (at least 0.779 + 0.995) and a fresh one. A later neighbor has only
// fresh vertices, one used at least twice (at most 0.995 + 0.713).
// There is no tie. Between runs the input cursor takes the next one.
#[inline(never)]
fn strips(input: &[u16], count: usize) -> bool {
    let (mut first, mut second) = (usize::MAX, usize::MAX);
    let mut next = 0;
    let mut initial = false;
    for &[a, b, c] in input.as_chunks::<3>().0 {
        let lo = usize::from(a.min(b).min(c));
        let hi = usize::from(a.max(b).max(c));
        let mid = usize::from(a ^ b ^ c) ^ lo ^ hi;
        let start = (lo >= next) & (lo + 2 == hi) & (lo + 1 == mid);
        let last_edge = (mid + 1 == next) & ((lo == first) | (lo == second));
        let first_edge = initial & (lo == first) & (mid == second);
        let follow = (hi == next) & (last_edge | first_edge);
        if (hi >= count) | !(start | follow) {
            return false;
        }
        (first, second, next, initial) = (lo, mid, hi + 1, start);
    }
    true
}

pub(super) fn reorder(input: &mut [u16], count: usize) -> bool {
    sort(input, count, None)
}

pub(super) fn sorted(input: &[u16], count: usize) -> Option<(Vec<u16>, Vec<u32>)> {
    if !fits(input) {
        return None;
    }
    let mut sorted = input.to_vec();
    let ids = reorder_with_sources(&mut sorted, count)?;
    Some((sorted, ids))
}

pub(super) fn reorder_with_sources(input: &mut [u16], count: usize) -> Option<Vec<u32>> {
    let mut ids = Vec::new();
    sort(input, count, Some(&mut ids)).then_some(ids)
}

// Avoid preparing a whole table for isolated pairs and ribbons. The same
// proof allows an implicit identity permutation in the tangent cache.
fn sort(input: &mut [u16], count: usize, mut sources: Option<&mut Vec<u32>>) -> bool {
    if !fits(input) {
        return false;
    }
    if (input.len().div_ceil(2) <= count && isolated_pairs(input, count)) || (input.len() / 3 + 2 <= count && strips(input, count)) {
        return true;
    }
    if let Some(ids) = &mut sources {
        ids.reserve_exact(input.len() / 3);
    }
    TABLES.with_borrow_mut(|mem| aurora_mesh::order::reorder(input, count, mem, sources))
}

#[cfg(test)]
mod tests {
    use super::super::{
        adaptive_triangle_order, adaptive_triangle_order_with_sources, legacy_triangle_order, try_triangle_order_with_sources,
    };
    use super::*;

    fn reference(input: &[u16], count: usize) -> Vec<u16> {
        let wide: Vec<_> = input.iter().map(|&v| u32::from(v)).collect();
        meshopt::optimize_vertex_cache(&wide, count).into_iter().map(|v| v as u16).collect()
    }

    fn check_sources(input: &[u16], count: usize, expected: &[u16], selected: bool) {
        let result = try_triangle_order_with_sources(input, count);
        assert_eq!(result.is_some(), selected);
        let mut in_place = input.to_vec();
        let sources = adaptive_triangle_order_with_sources(&mut in_place, count);
        assert_eq!(sources.as_ref(), result.as_ref().map(|(_, ids)| ids));
        assert_eq!(in_place, if selected { expected } else { input });
        let Some((ordered, ids)) = result else { return };
        assert_eq!(ordered, expected);
        if ids.is_empty() {
            assert_eq!(ordered, input);
            return;
        }
        let source = input.as_chunks::<3>().0;
        assert_eq!(ids.len(), source.len());
        let mut seen = vec![false; source.len()];
        for (tri, id) in ordered.as_chunks::<3>().0.iter().zip(ids) {
            assert!(!std::mem::replace(&mut seen[id as usize], true));
            assert_eq!(tri, &source[id as usize]);
        }
    }

    fn check(mut input: Vec<u16>, count: usize) -> bool {
        let expected = reference(&input, count);
        let mut probe = input.clone();
        let handled = reorder(&mut probe, count);
        check_sources(&input, count, &expected, handled);
        let expected = if handled { expected } else { input.clone() };
        assert_eq!(probe, expected);
        assert_eq!(adaptive_triangle_order(&mut input, count), handled);
        assert_eq!(input, expected);
        handled
    }

    /// The library's order, also when it leaves the face as it is.
    fn check_selection(mut input: Vec<u16>, count: usize, selected: bool) {
        let mut expected = input.clone();
        legacy_triangle_order(&mut expected, count);
        check_sources(&input, count, &expected, selected);
        assert_eq!(adaptive_triangle_order(&mut input, count), selected);
        assert_eq!(input, expected);
    }

    #[test]
    fn disjoint_strips_in_either_winding_need_no_sort() {
        // Both directions of a hair card. The second triangle can
        // continue on any edge. Later ones can keep either endpoint.
        for edge in [[0u16, 1], [0, 2], [1, 2]] {
            for mask in 0u16..256 {
                let mut input = vec![0, 1, 2, edge[0], 3, edge[1]];
                let mut pair = edge;
                for i in 0..8 {
                    let keep = pair[usize::from(mask >> i & 1)];
                    pair = [keep, i + 3];
                    input.extend([i + 4, pair[1], pair[0]]);
                }
                input.extend([12, 14, 13, 12, 15, 13, 15, 16, 13]);
                assert!(strips(&input, 17));
                assert_eq!(input, reference(&input, 17));
                assert!(check(input, 17));
            }
        }
        let mut hair: Vec<u16> = (1..2048).flat_map(|i| [0, i, i + 1]).collect();
        assert!(strips(&hair, 2049));
        assert!(check(hair.clone(), 2049));
        hair[36] = 40;
        assert!(!strips(&hair, 2049));
        assert!(check(hair, 2049));
        for broken in [[1, 2, 3], [0, 1, 4], [3, 0, 3], [0, 3, 5], [0, 2, 4]] {
            let mut input = vec![0, 1, 2, 0, 2, 3];
            input.extend(broken);
            assert!(!strips(&input, 8));
            assert!(check(input, 8));
        }
    }

    #[test]
    fn selection_limits_and_invalid_indices_preserve_parity() {
        check_selection((0..93).collect(), 93, true);
        check_selection((0..96).collect(), 96, true);
        check_selection((0..96).collect(), 97, true);
        check_selection((0..97).collect(), 97, false);
        let mut invalid: Vec<_> = (0..96).collect();
        invalid[43] = 96;
        check_selection(invalid, 96, false);
        let mut all: Vec<_> = (0..=u16::MAX).collect();
        all.extend([u16::MAX - 2, u16::MAX - 1]);
        assert!(isolated_pairs(&all, 65536));
        assert!(check(all, 65536));
        for triangles in [32_769, 65_534, 65_535, 65_536, 131_072, 131_073, 300_000] {
            let mut values: Vec<_> = (0..=u16::MAX).cycle().take(triangles * 3).collect();
            values[441] = values[442];
            check_selection(values, 65536, true);
        }
    }

    /// A vertex shared by a hundred thousand triangles: sorting them takes a
    /// time that grows with the square of their number, whoever does it. The
    /// face is drawn in the order of its asset instead.
    #[test]
    fn a_face_around_a_single_vertex_keeps_the_order_of_its_asset() {
        // (their order would change: every other triangle first)
        let mut fan: Vec<u16> = (0..100_000u32)
            .flat_map(|t| [0, (t * 2 % 60_001) as u16 + 1, (t * 2 % 60_001) as u16 + 2])
            .collect();
        let asset = fan.clone();
        assert!(!adaptive_triangle_order(&mut fan, 65536));
        assert_eq!(fan, asset);
        assert!(try_triangle_order_with_sources(&fan, 65536).is_none());
        assert!(adaptive_triangle_order_with_sources(&mut fan, 65536).is_none());
        assert_eq!(fan, asset);
        // (the same triangles, few enough of them)
        fan.truncate(3 * 1000);
        assert!(adaptive_triangle_order(&mut fan, 65536));
        assert_ne!(fan, asset[..3000]);
        assert_eq!(fan, reference(&asset[..3000], 65536));
    }

    #[test]
    fn isolated_cards_pass_selection_but_need_full_index_validation() {
        let mut cards = Vec::new();
        for i in (0u16..64).step_by(4) {
            cards.extend([i, i + 1, i + 2, i, i + 2, i + 3]);
        }
        cards.extend([64, 65, 66]);
        assert!(isolated_pairs(&cards, 67));
        check_selection(cards.clone(), 67, true);

        // A shared vertex in an unsampled pair needs normal reordering.
        // An out-of-range one must leave the entire input untouched.
        cards[30] = 0;
        assert!(!isolated_pairs(&cards, 67));
        check_selection(cards.clone(), 67, true);
        cards[30] = u16::MAX;
        assert!(!isolated_pairs(&cards, 67));
        check_selection(cards, 67, false);
    }

    #[test]
    fn disjoint_pairs_and_counter_widths_match_meshoptimizer() {
        let pairs = vec![2, 0, 1, 1, 3, 2, 4, 4, 4, 6, 5, 7, 9, 8, 10];
        assert!(isolated_pairs(&pairs, 11));
        assert!(check(pairs, 11));
        assert!(!isolated_pairs(&[0, 1, 2, 0, 2, 3, 4, 5, 2], 6));
        assert!(!isolated_pairs(&[0, 1, 2, 0, 2, 3, 4, 5, 6], 6));
        assert!(check(vec![0, 1, 2, 3, 4, 5, 0, 1, 6], 7));
        // Probe both widths of the vectorized sorter and the original
        // thresholds of the seam cache without building a quadratic fan.
        let count = 16383;
        for nt in [10923, 10924, 32768, 65528, 65529, 65536] {
            let input: Vec<u16> = (0..nt)
                .flat_map(|j| {
                    let a = (j % count) as u16;
                    [a, ((j + 1) % count) as u16, ((j + 2) % count) as u16]
                })
                .collect();
            assert!(check(input, count));
        }
    }

    #[test]
    fn stable_ties_disconnected_components_and_duplicate_corners() {
        assert!(check(
            vec![0, 1, 2, 6, 7, 8, 2, 3, 0, 9, 10, 9, 9, 9, 11, 0, 4, 5, 0, 5, 1, 1, 5, 2],
            12
        ));
        assert!(check(vec![0; 9], 1));
        for degree in [8u16, 9, 10, 12, 13, 16, 32, 128, 1000] {
            let fan = (1..=degree).flat_map(|i| [0u16, i, i + 1]).collect();
            assert!(check(fan, degree as usize + 2));
        }
        assert!(check(vec![0, 1, 2, 0, 2, 3], 4));
        assert!(check(vec![0, 1, 2, 0, 1, 2, 0, 1, 2, 2, 1, 0], 3));
    }

    #[test]
    fn rejection_keeps_the_original_order() {
        for (mut indices, n) in [(vec![], 0), (vec![0, 1, 2], 3), (vec![1; 7], 2), (vec![1, 0, 2, 2, 0, 4], 4)] {
            let original = indices.clone();
            assert!(!reorder(&mut indices, n));
            assert_eq!(indices, original);
            assert!(!adaptive_triangle_order(&mut indices, n));
            assert_eq!(indices, original);
            assert!(adaptive_triangle_order_with_sources(&mut indices, n).is_none());
            assert_eq!(indices, original);
        }
        // (more vertices than corners: those no triangle uses change nothing)
        assert!(check(vec![0, 1, 2, 2, 1, 3], 64));
        assert!(check(vec![0, 1, 2, 2, 1, 65535], 65536));
        let mut pair = [0, 1, 2, 2, 1, 3];
        assert_eq!(adaptive_triangle_order_with_sources(&mut pair, usize::MAX), Some(Vec::new()));
        assert_eq!(pair, [0, 1, 2, 2, 1, 3]);
    }

    #[test]
    fn exhausted_vertices_leave_gaps_and_duplicate_corners_age_individually() {
        // Repeated centers, unused slots and long-lived spokes keep moving
        // through cache boundaries, including the final three positions.
        for spokes in [15u16, 16, 17, 18, 19, 32, 63] {
            let mut input = Vec::new();
            for i in 1..=spokes {
                let next = 1 + i % spokes;
                input.extend([0, i, next, i, i, spokes + i, 0, 0, i]);
            }
            for i in (1..=spokes).rev() {
                input.extend([i, spokes + i, 1 + i % spokes]);
            }
            assert!(check(input, usize::from(spokes) * 2 + 1));
        }
    }

    #[test]
    fn random_triangle_lists_match_the_linked_meshoptimizer() {
        let mut state = 0x5eef012bu32;
        let mut next = || {
            state = state.wrapping_mul(1664525).wrapping_add(1013904223);
            state >> 8
        };
        let mut hit = 0;
        for _ in 0..512 {
            let count = 3 + next() as usize % 160;
            let n = (count.div_ceil(3) + next() as usize % count).max(2);
            let v = (0..3 * n).map(|_| (next() as usize % count) as u16).collect();
            hit += usize::from(check(v, count));
        }
        assert_eq!(hit, 512);
    }
}

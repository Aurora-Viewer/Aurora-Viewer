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

const MAX_TRIANGLES: usize = 32768;
const MAX_VERTICES: usize = 16384;

#[inline]
fn fits(input: &[u16], count: usize) -> bool {
    input.len() <= 3 * MAX_TRIANGLES && count <= MAX_VERTICES && count <= input.len() && input.len().is_multiple_of(3)
}

#[inline(always)]
fn edge(a: [u16; 3], b: [u16; 3]) -> bool {
    let found = |id| ((id == b[0]) | (id == b[1]) | (id == b[2])) as u8;
    found(a[0]) + found(a[1]) + found(a[2]) == 2
}

// The library is faster on regular strips. Sample the first and last
// three triangles, using the middle three only to break a tie. Comparing
// corners directly also works after welding has renumbered the vertices.
#[inline]
pub(super) fn choose(input: &[u16], count: usize) -> bool {
    if input.len() < 3 * 32 || !fits(input, count) {
        return false;
    }
    let tris = input.as_chunks::<3>().0;
    let connected = |i: usize| {
        let [a, b, c] = *tris[i..].first_chunk::<3>().unwrap();
        edge(a, b) && edge(b, c)
    };
    let first = connected(0);
    let last = connected(tris.len() - 3);
    if first == last {
        return !first;
    }
    !connected(tris.len() / 2 - 1)
}

// The current triangle is guaranteed to occur in the live prefix. A short
// list may share a SIMD load with its neighbor, but the first match belongs
// to this list, even for triangles with repeated corners.
#[inline(always)]
fn find_triangle(refs: &[u16], now: u16) -> usize {
    #[cfg(all(target_arch = "x86_64", target_feature = "sse2"))]
    {
        use std::arch::x86_64::*;
        let head = refs.first_chunk::<8>().unwrap();
        // SAFETY: SSE2 is enabled and refs contains at least eight u16s.
        let mask = unsafe {
            let ids = _mm_loadu_si128(head.as_ptr().cast());
            _mm_movemask_epi8(_mm_cmpeq_epi16(ids, _mm_set1_epi16(now as i16)))
        };
        if mask != 0 {
            return mask.trailing_zeros() as usize / 2;
        }
        8 + refs[8..]
            .iter()
            .position(|&id| id == now)
            .expect("current triangle is still adjacent")
    }
    #[cfg(not(all(target_arch = "x86_64", target_feature = "sse2")))]
    refs.iter().position(|&id| id == now).expect("current triangle is still adjacent")
}

// Cache positions 16 through 18 just left the simulated cache.
const POSITION: [f32; 19] = [
    0.779, 0.791, 0.789, 0.981, 0.843, 0.726, 0.847, 0.882, 0.867, 0.799, 0.642, 0.613, 0.600, 0.568, 0.372, 0.234, 0.0, 0.0, 0.0,
];
const LIVE: [f32; 9] = [0.0, 0.995, 0.713, 0.450, 0.404, 0.059, 0.005, 0.147, 0.006];

// Sum the same f32 operands once for every (cache position, live count).
// Position 16 and above represents a vertex that just left the cache.
const VALUES: [[f32; 9]; 19] = {
    let mut scores = [[0.; 9]; 19];
    let mut i = 0;
    while i < 19 {
        let mut j = 0;
        while j < 9 {
            scores[i][j] = POSITION[i] + LIVE[j];
            j += 1;
        }
        i += 1;
    }
    scores
};

// The maximum live count and the last offset are both bounded by
// input.len() + 2 * count, including padding. Store the two counters in
// 16 bits when that bound fits, otherwise retain full 32-bit counters.
trait Slot: Copy + Default {
    fn from_index(n: usize) -> Self;
    fn index(self) -> usize;
}

impl Slot for u16 {
    fn from_index(n: usize) -> Self {
        debug_assert!(n <= u16::MAX as usize);
        n as Self
    }
    fn index(self) -> usize {
        self as usize
    }
}

impl Slot for u32 {
    fn from_index(n: usize) -> Self {
        n as Self
    }
    fn index(self) -> usize {
        self as usize
    }
}

#[derive(Default, Clone, Copy)]
struct Vertex<S> {
    score: f32,
    count: S,
    offset: S,
}

// Each pair owns a disjoint, increasing vertex range. Its first
// triangle can only select the second one or advance the input cursor.
// No live vertex survives a pair. A final lone triangle is also safe.
// The selector admits these faces because three consecutive triangles
// always cross a pair boundary. Check every index before skipping the sort.
#[inline(never)]
fn isolated_pairs(input: &[u16], count: usize) -> bool {
    let mut lower = 0;
    for pair in input.chunks(6) {
        let mut hi = 0;
        for &idx in pair {
            if idx < lower {
                return false;
            }
            hi = hi.max(idx);
        }
        if hi as usize >= count {
            return false;
        }
        lower = hi + 1; // fits() caps the vertex count below u16::MAX.
    }
    true
}

pub(super) fn reorder(input: &mut [u16], count: usize) -> bool {
    if input.len() < 6 || !fits(input, count) {
        return false;
    }
    if input.len() <= count * 2 && isolated_pairs(input, count) {
        return true;
    }
    // All rejection paths leave the input intact. Bound scratch allocations
    // and let the library handle large or sparse meshes.
    if input.len() + 2 * count <= u16::MAX as usize {
        order_with::<u16>(input, count)
    } else {
        order_with::<u32>(input, count)
    }
}

fn order_with<S: Slot>(input: &mut [u16], count: usize) -> bool {
    let tris = input.as_chunks::<3>().0;
    let mut vertices = vec![Vertex::<S>::default(); count];
    for &id in input.iter() {
        let Some(v) = vertices.get_mut(id as usize) else { return false };
        v.count = S::from_index(v.count.index() + 1);
    }
    // Reserve at least two slots per vertex for the unrolled score updates.
    // Extra padding at the end permits an eight-lane search at any offset.
    // The sentinel has a score of negative infinity. It cannot win a tie
    // or change score as the remaining vertices are processed.
    let sentinel = tris.len() as u16;
    let mut total = 0; // At most input.len() + 2 * count, well within u32.
    for v in &mut vertices {
        v.score = LIVE[v.count.index().min(8)];
        v.offset = S::from_index(total);
        total += v.count.index().max(2);
        v.count = S::from_index(0);
    }
    let mut refs = vec![sentinel; total + 8];
    for (i, t) in tris.iter().enumerate() {
        for &idx in t {
            let v = &mut vertices[idx as usize];
            refs[v.offset.index() + v.count.index()] = i as u16;
            v.count = S::from_index(v.count.index() + 1);
        }
    }
    // Preserve the addition order of meshopt_optimizeVertexCacheTable.
    let mut scores = Vec::with_capacity(tris.len() + 1);
    scores.extend(tris.iter().map(|t| {
        let [a, b, c] = t.map(|i| vertices[i as usize].score);
        a + b + c
    }));
    scores.push(f32::NEG_INFINITY);
    let mut ordered = Vec::with_capacity(tris.len());
    // Each entry carries the index and its original cache position. A vertex
    // with no live triangles cannot occur in a later triangle. We can drop
    // it from the list as long as its slot still counts for later entries.
    // Three new corners are followed by at most sixteen previous entries.
    let mut old = &mut [(0u16, 0u16); 19];
    let mut cache = &mut [(0u16, 0u16); 19];
    let mut used = 0usize;
    let mut cursor = 1;
    let mut now = 0usize;
    loop {
        let tri = tris[now];
        ordered.push(tri);
        scores[now] = f32::NEG_INFINITY;
        let [a, b, c] = tri;
        // Each occurrence, including a repeated index, removes the first
        // live match by swapping in the last one. This order breaks ties.
        for id in tri {
            let v = &mut vertices[id as usize];
            let adj = &mut refs[v.offset.index()..];
            let j = find_triangle(adj, now as u16);
            debug_assert!(j < v.count.index());
            v.count = S::from_index(v.count.index() - 1);
            adj[j] = adj[v.count.index()];
            adj[v.count.index()] = sentinel;
        }
        let mut best = 0i32;
        let mut next = 0u16;
        let mut len = 0;
        for (pos, idx) in tri.into_iter().enumerate() {
            if vertices[idx as usize].count.index() != 0 {
                cache[len] = (idx, pos as u16);
                len += 1;
            }
        }
        // Only a, b and c just lost live triangles. Remove every old copy
        // of them, including repeated corners. Each retained entry moves
        // by three positions minus the number removed before it.
        let mut removed = 0;
        for &(idx, pos) in &old[..used] {
            cache[len] = (idx, pos + 3 - removed);
            let take = (idx != a) & (idx != b) & (idx != c);
            removed += u16::from(!take);
            len += usize::from(take);
        }
        // Positions stay strictly increasing. Score evictions at 16..=18
        // once before retaining only the prefix still inside the cache.
        used = 0;
        for &(idx, pos) in &cache[..len] {
            used += usize::from(pos < 16);
            let v = &mut vertices[idx as usize];
            let row = &VALUES[pos as usize];
            let updated = row[v.count.index().min(8)];
            let delta = updated - v.score;
            v.score = updated;
            let mut visit = |t: u16| {
                let score = &mut scores[t as usize];
                *score += delta;
                // Only positive scores can beat zero. Their integer bit
                // patterns sort in the same order. Keep the first equal score.
                let bits = score.to_bits() as i32;
                if bits > best {
                    best = bits;
                    next = t;
                }
            };
            let adj = &refs[v.offset.index()..];
            visit(adj[0]);
            visit(adj[1]);
            if v.count.index() > 2 {
                for &t in &adj[2..v.count.index()] {
                    visit(t);
                }
            }
        }
        std::mem::swap(&mut old, &mut cache);
        if best > 0 {
            now = next as usize;
        } else {
            while cursor < tris.len() && scores[cursor] == f32::NEG_INFINITY {
                cursor += 1;
            }
            if cursor == tris.len() {
                break;
            }
            now = cursor;
            cursor += 1;
        }
    }
    if ordered.len() != tris.len() {
        return false;
    }
    input.copy_from_slice(ordered.as_flattened());
    true
}

#[cfg(test)]
mod tests {
    use super::super::{adaptive_triangle_order, legacy_triangle_order};
    use super::*;

    fn reference(input: &[u16], count: usize) -> Vec<u16> {
        let wide: Vec<_> = input.iter().map(|&v| u32::from(v)).collect();
        meshopt::optimize_vertex_cache(&wide, count).into_iter().map(|v| v as u16).collect()
    }

    fn check(mut input: Vec<u16>, count: usize) -> bool {
        let expected = reference(&input, count);
        let mut probe = input.clone();
        let handled = reorder(&mut probe, count);
        if handled {
            assert_eq!(probe, expected);
        } else {
            assert_eq!(probe, input);
        }
        let selected = choose(&input, count);
        assert_eq!(adaptive_triangle_order(&mut input, count), selected && handled);
        assert_eq!(input, expected);
        handled
    }

    fn check_selection(mut input: Vec<u16>, count: usize, selected: bool) {
        let mut expected = input.clone();
        legacy_triangle_order(&mut expected, count);
        assert_eq!(adaptive_triangle_order(&mut input, count), selected);
        assert_eq!(input, expected);
    }

    #[test]
    fn majority_of_connected_samples_keeps_the_library_orderer() {
        // Each bit turns one of the three samples into an edge-connected strip.
        for mask in 0u8..8 {
            let mut input: Vec<_> = (0u16..96).collect();
            for (bit, triangle) in [0, 15, 29].into_iter().enumerate() {
                if mask & (1 << bit) != 0 {
                    let i = triangle * 3;
                    input[i..i + 9].copy_from_slice(&[0, 1, 2, 2, 1, 3, 2, 3, 4]);
                }
            }
            check_selection(input, 96, mask.count_ones() < 2);
        }
    }

    #[test]
    fn selection_limits_and_invalid_indices_preserve_parity() {
        check_selection((0..93).collect(), 93, false);
        check_selection((0..96).collect(), 96, true);
        check_selection((0..96).collect(), 97, false);
        check_selection((0..97).collect(), 97, false);
        let mut invalid: Vec<_> = (0..96).collect();
        invalid[43] = 96;
        assert!(choose(&invalid, 96));
        check_selection(invalid, 96, false);

        let mut large: Vec<_> = (0..16384u16).cycle().take(3 * 32768).collect();
        check_selection(large.clone(), 16384, true);
        large.extend([2, 4, 8]);
        check_selection(large, 16384, false);
        check_selection((0..16385u16).chain([0]).collect(), 16385, false);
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
        assert!(choose(&cards, 67));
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
        // With 16,383 vertices the narrow upper bound is exactly 65,535.
        // The next triangle switches to wide offsets. Exercise that path
        // through the largest supported input without quadratic fans.
        let count = 16383;
        for nt in [10923, 10924, 32768] {
            let input: Vec<u16> = (0..nt)
                .flat_map(|j| {
                    let a = (j % count) as u16;
                    [a, ((j + 1) % count) as u16, ((j + 2) % count) as u16]
                })
                .collect();
            let mut wide = input.clone();
            assert!(order_with::<u32>(&mut wide, count));
            assert_eq!(wide, reference(&input, count));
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
    fn rejection_keeps_original_order_for_fallback() {
        for (mut indices, n) in [
            (vec![], 0),
            (vec![0, 1, 2], 3),
            (vec![1; 7], 2),
            (vec![1, 0, 2, 2, 0, 4], 4),
            (vec![0, 1, 2, 2, 1, 3], 64),
        ] {
            let original = indices.clone();
            assert!(!reorder(&mut indices, n));
            assert_eq!(indices, original);
            assert!(!adaptive_triangle_order(&mut indices, n));
            assert_eq!(indices, original);
        }
        assert!(!check(vec![0, 1, 2, 2, 1, 3], 64));
        assert!(!check(vec![0, 1, 2, 2, 1, 65535], 65536));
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

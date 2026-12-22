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

use std::borrow::Cow;

// Keep the GPU's u16 indices. A large face can still need more than
// 16 bits for a triangle id. Limit the temporary arrays independently.
const MAX_TRIANGLES: usize = 131_072;
const MAX_VERTICES: usize = u16::MAX as usize + 1;

#[inline]
fn fits(input: &[u16], count: usize) -> bool {
    input.len() <= 3 * MAX_TRIANGLES && count <= MAX_VERTICES && count <= input.len() && input.len().is_multiple_of(3)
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

// The ids stored in each vertex's list are triangle numbers. Only
// these and the reserved sentinel need the wider search on large faces.
trait Triangle: Slot {
    fn locate(adj: &[Self], id: Self) -> usize;
}
impl Triangle for u16 {
    #[inline(always)]
    fn locate(adj: &[Self], id: Self) -> usize {
        find_triangle(adj, id)
    }
}
impl Triangle for u32 {
    #[inline(always)]
    fn locate(adj: &[Self], id: Self) -> usize {
        #[cfg(all(target_arch = "x86_64", target_feature = "sse2"))]
        {
            use std::arch::x86_64::*;
            let head = adj.first_chunk::<4>().unwrap();
            // SAFETY: SSE2 is enabled and head contains four u32s.
            let mask = unsafe {
                let ids = _mm_loadu_si128(head.as_ptr().cast());
                _mm_movemask_epi8(_mm_cmpeq_epi32(ids, _mm_set1_epi32(id as i32)))
            };
            if mask != 0 {
                return mask.trailing_zeros() as usize / 4;
            }
            4 + adj[4..].iter().position(|&n| n == id).expect("current triangle is still adjacent")
        }
        #[cfg(not(all(target_arch = "x86_64", target_feature = "sse2")))]
        adj.iter().position(|&n| n == id).expect("current triangle is still adjacent")
    }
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
    match sorted(input, count, None) {
        None => return false,
        Some(Cow::Owned(ordered)) => input.copy_from_slice(&ordered),
        Some(Cow::Borrowed(_)) => {}
    }
    true
}

// The tangent cache needs the pre-sort indices for its seam table. Give it
// the sorted buffer directly and record the triangle IDs during emission.
pub(super) fn sorted<'a>(input: &'a [u16], count: usize, sources: Option<&mut Vec<u32>>) -> Option<Cow<'a, [u16]>> {
    if input.len() < 6 || !fits(input, count) {
        return None;
    }
    if input.len() <= count * 2 && isolated_pairs(input, count) {
        return Some(Cow::Borrowed(input));
    }
    if input.len() / 3 + 2 <= count && strips(input, count) {
        return Some(Cow::Borrowed(input));
    }
    // All rejection paths leave the input intact. Bound scratch allocations
    // and let the library handle large or sparse meshes.
    let ordered = if input.len() + 2 * count <= u16::MAX as usize {
        order_with::<u16, u16>(input, count, sources)
    } else if input.len() / 3 <= u16::MAX as usize {
        order_with::<u32, u16>(input, count, sources)
    } else {
        order_with::<u32, u32>(input, count, sources)
    }?;
    Some(Cow::Owned(ordered))
}

fn order_with<S: Slot, T: Triangle>(input: &[u16], count: usize, mut sources: Option<&mut Vec<u32>>) -> Option<Vec<u16>> {
    let tris = input.as_chunks::<3>().0;
    let mut vertices = vec![Vertex::<S>::default(); count];
    for &id in input.iter() {
        let v = vertices.get_mut(id as usize)?;
        v.count = S::from_index(v.count.index() + 1);
    }
    // Reserve at least two slots per vertex for the unrolled score updates.
    // Extra padding at the end permits an eight-lane search at any offset.
    // The sentinel has a score of negative infinity. It cannot win a tie
    // or change score as the remaining vertices are processed.
    let sentinel = T::from_index(tris.len());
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
            refs[v.offset.index() + v.count.index()] = T::from_index(i);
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
    if let Some(ids) = &mut sources {
        ids.reserve_exact(tris.len());
    }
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
        if let Some(ids) = &mut sources {
            ids.push(now as u32);
        }
        scores[now] = f32::NEG_INFINITY;
        let [a, b, c] = tri;
        // Each occurrence, including a repeated index, removes the first
        // live match by swapping in the last one. This order breaks ties.
        for id in tri {
            let v = &mut vertices[id as usize];
            let adj = &mut refs[v.offset.index()..];
            let j = T::locate(adj, T::from_index(now));
            debug_assert!(j < v.count.index());
            v.count = S::from_index(v.count.index() - 1);
            adj[j] = adj[v.count.index()];
            adj[v.count.index()] = sentinel;
        }
        let mut best = 0i32;
        let mut next = T::from_index(0);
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
            let mut visit = |t: T| {
                let score = &mut scores[t.index()];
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
            now = next.index();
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
    (ordered.len() == tris.len()).then(|| ordered.into_flattened())
}

#[cfg(test)]
mod tests {
    use super::super::{adaptive_triangle_order, legacy_triangle_order, try_triangle_order_with_sources};
    use super::*;

    fn reference(input: &[u16], count: usize) -> Vec<u16> {
        let wide: Vec<_> = input.iter().map(|&v| u32::from(v)).collect();
        meshopt::optimize_vertex_cache(&wide, count).into_iter().map(|v| v as u16).collect()
    }

    fn check_sources(input: &[u16], count: usize, expected: &[u16], selected: bool) {
        let result = try_triangle_order_with_sources(input, count);
        assert_eq!(result.is_some(), selected);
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
        if handled {
            assert_eq!(probe, expected);
        } else {
            assert_eq!(probe, input);
        }
        assert_eq!(adaptive_triangle_order(&mut input, count), handled);
        assert_eq!(input, expected);
        handled
    }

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
        check_selection((0..96).collect(), 97, false);
        check_selection((0..97).collect(), 97, false);
        let mut invalid: Vec<_> = (0..96).collect();
        invalid[43] = 96;
        check_selection(invalid, 96, false);
        let mut all: Vec<_> = (0..=u16::MAX).collect();
        all.extend([u16::MAX - 2, u16::MAX - 1]);
        assert!(isolated_pairs(&all, 65536));
        assert!(check(all, 65536));
        for triangles in [32_769, 65_534, 65_535, 65_536, MAX_TRIANGLES, MAX_TRIANGLES + 1] {
            let mut values: Vec<_> = (0..=u16::MAX).cycle().take(triangles * 3).collect();
            values[441] = values[442];
            check_selection(values, 65536, triangles <= MAX_TRIANGLES);
        }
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
        // With 16,383 vertices the narrow upper bound is exactly 65,535.
        // The next triangle switches to wide offsets. Exercise that path
        // on larger inputs without quadratic fans.
        let count = 16383;
        for nt in [10923, 10924, 32768] {
            let input: Vec<u16> = (0..nt)
                .flat_map(|j| {
                    let a = (j % count) as u16;
                    [a, ((j + 1) % count) as u16, ((j + 2) % count) as u16]
                })
                .collect();
            let wide = order_with::<u32, u16>(&input, count, None).unwrap();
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

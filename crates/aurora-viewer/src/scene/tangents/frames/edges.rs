// Altered order and tie handling for Aurora's indexed triangles. It
// reproduces the edge order of MikkTSpace and bevy_mikktspace 1.0.0
// only where a different pairing could change a packed direction.
// Copyright (C) 2011 by Morten S. Mikkelsen
//
// This software is provided 'as-is', without any express or implied
// warranty.  In no event will the authors be held liable for any damages
// arising from the use of this software.
//
// Permission is granted to anyone to use this software for any purpose,
// including commercial applications, and to alter it and redistribute it
// freely, subject to the following restrictions:
//
// 1. The origin of this software must not be misrepresented; you must not
//    claim that you wrote the original software. If you use this software
//    in a product, an acknowledgment in the product documentation would be
//    appreciated but is not required.
// 2. Altered source versions must be plainly marked as such, and must not be
//    misrepresented as being the original software.
// 3. This notice may not be removed or altered from any source distribution.
//
// Copyright (c) 2017 The mikktspace Library Developers
//
// Permission is hereby granted, free of charge, to any
// person obtaining a copy of this software and associated
// documentation files (the "Software"), to deal in the
// Software without restriction, including without
// limitation the rights to use, copy, modify, merge,
// publish, distribute, sublicense, and/or sell copies of
// the Software, and to permit persons to whom the Software
// is furnished to do so, subject to the following
// conditions:
//
// The above copyright notice and this permission notice
// shall be included in all copies or substantial portions
// of the Software.
//
// THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF
// ANY KIND, EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED
// TO THE WARRANTIES OF MERCHANTABILITY, FITNESS FOR A
// PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT
// SHALL THE AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY
// CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION
// OF CONTRACT, TORT OR OTHERWISE, ARISING FROM, OUT OF OR
// IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER
// DEALINGS IN THE SOFTWARE.
//

//! Match opposite directed edges, including at non-manifold ties.
use super::{Mesh, NONE, Point, Sample, Triangle, Work, next, prev, unit};
use glam::Vec3;
// Bucket by the lower endpoint and join opposite directions in face
// order. A non-manifold edge consumes each of its incidences once.
#[derive(Clone, Copy)]
struct Pending {
    node: u32,
    start: u32,
    end: u32,
    direction: bool,
}

pub(super) fn partners(ix: &[u16], triangles: &[Triangle], count: usize) -> Vec<u32> {
    let mut links = vec![NONE; ix.len()];
    let mut first = vec![NONE; count];
    for (tri, basis) in triangles.iter().enumerate().rev() {
        if basis.flat {
            continue;
        }
        let k = tri * 3;
        let [a, b, c] = std::array::from_fn(|i| ix[k + i] as usize);
        links[k + 2] = std::mem::replace(&mut first[c.min(a)], (k + 2) as u32);
        links[k + 1] = std::mem::replace(&mut first[b.min(c)], (k + 1) as u32);
        links[k] = std::mem::replace(&mut first[a.min(b)], k as u32);
    }
    let mut edge = vec![
        Pending {
            node: NONE,
            start: NONE,
            end: NONE,
            direction: false
        };
        count
    ];
    let mut mate = links;
    let mut multiple = false;
    for (lo, mut e) in first.into_iter().enumerate() {
        while e != NONE {
            let i = e as usize;
            let chain = std::mem::replace(&mut mate[i], NONE);
            let turn = ix[i] as usize == lo;
            let hi = if turn { ix[next(i)] } else { ix[i] };
            let q = &mut edge[hi as usize];
            if q.node != lo as u32 || q.start == NONE {
                *q = Pending {
                    node: lo as u32,
                    start: e,
                    end: e,
                    direction: turn,
                };
            } else if turn == q.direction {
                multiple = true;
                mate[q.end as usize] = e;
                q.end = e;
            } else {
                let other = q.start;
                q.start = std::mem::replace(&mut mate[other as usize], e);
                mate[i] = other;
            }
            e = chain;
        }
    }
    if !multiple {
        return mate;
    }
    for i in 0..mate.len() {
        let j = mate[i];
        if j != NONE && mate[j as usize] != i as u32 {
            mate[i] = NONE;
        }
    }
    mate
}

// Visible seams depend on how equivalent endpoints are numbered. Work
// out the matching corner order using original corner IDs as payload.
pub(super) fn direction(span: Vec3) -> usize {
    if span.y > span.x && span.y > span.z {
        1
    } else if span.z > span.x {
        2
    } else {
        0
    }
}
// An endpoint's rank lies within its first and last occurrence. The
// lower bound for any triangle's largest edge is the middle of its
// three first occurrences. Ignore every bucket unable to reach it.
fn mid([a, b, c]: [u32; 3]) -> u32 {
    a.min(b).max(c.min(a.max(b)))
}

fn span_info(pts: &[Point], ix: &[u16], triangles: &[Triangle]) -> (Vec<[u32; 2]>, u32) {
    let mut limits = vec![[NONE, 0]; pts.len()];
    for (i, &id) in ix.iter().enumerate() {
        let l = &mut limits[id as usize];
        l[0] = l[0].min(i as u32);
        l[1] = i as u32;
    }
    let floor = ix
        .as_chunks::<3>()
        .0
        .iter()
        .zip(triangles)
        .rev()
        .filter(|(_, tri)| !tri.flat)
        .take(16)
        .map(|(abc, _)| mid(abc.map(|v| limits[v as usize][0])))
        .max()
        .unwrap_or(0);
    (limits, floor)
}

// Keep payloads as corner indices. Splitting only the bins that may
// contain a decisive endpoint avoids sorting the entire vertex buffer.
pub(super) fn partition(bin: &mut [u32], pos: &impl Fn(u32) -> Vec3, todo: &mut Vec<std::ops::Range<usize>>) {
    let bounds = |list: &[u32]| {
        list.iter()
            .fold((Vec3::splat(f32::INFINITY), Vec3::splat(f32::NEG_INFINITY)), |(lo, hi), &i| {
                (lo.min(pos(i)), hi.max(pos(i)))
            })
    };

    if bin.len() < 2 {
        return;
    }
    todo.push(0..bin.len());
    while let Some(range) = todo.pop() {
        let (lo, hi) = bounds(&bin[range.clone()]);
        let axis = direction(hi - lo);
        let pivot = (hi[axis] + lo[axis]) * 0.5;
        if !(lo[axis] < pivot && pivot < hi[axis]) {
            continue;
        }
        let mut r = range.end;
        let mut l = range.start;
        while l < r {
            if pos(bin[l])[axis] < pivot {
                l += 1;
                continue;
            }
            r -= 1;
            if pos(bin[r])[axis] < pivot {
                bin.swap(l, r);
                l += 1;
            }
        }
        if l - range.start > 1 {
            todo.push(range.start..l);
        }
        if range.end - l > 1 {
            todo.push(l..range.end);
        }
    }
}

fn ordering(pts: &[Point], ix: &[u16], triangles: &[Triangle], limits: &[[u32; 2]], floor: u32) -> Vec<u32> {
    let pos = |i: u32| pts[ix[i as usize] as usize].xyz;
    let mut lo = Vec3::splat(f32::INFINITY);
    let mut hi = Vec3::splat(f32::NEG_INFINITY);
    for (point, l) in pts.iter().zip(limits) {
        if l[0] != NONE {
            lo = lo.min(point.xyz);
            hi = hi.max(point.xyz);
        }
    }
    let d = direction(hi - lo);
    let mut selected = [u16::MAX; 2048];
    let mut used = 0;
    let mut slot = Vec::<u16>::with_capacity(pts.len());
    for p in pts {
        let key = ((((p.xyz[d] - lo[d]) / (hi[d] - lo[d])) * 2048.0) as u16).min(2047);
        slot.push(key);
    }
    // Bins do not interact. Compact the suffix's bins only, keeping
    // the original order of entries within each selected bin.
    for &v in &ix[floor as usize..] {
        let key = slot[v as usize] as usize;
        if selected[key] == u16::MAX {
            selected[key] = used;
            used += 1;
        }
    }
    let mut buf = [0u32; 2048];
    let ends = &mut buf[..used as usize];
    for bin in &mut slot {
        *bin = selected[*bin as usize];
    }
    for &v in ix {
        let bin = slot[v as usize];
        if bin != u16::MAX {
            ends[bin as usize] += 1;
        }
    }
    let mut total = 0;
    for n in ends.iter_mut() {
        let base = total;
        total += *n;
        *n = base;
    }
    let mut list = vec![0u32; total as usize];
    let mut add = |c: usize| {
        let bin = slot[ix[c] as usize];
        if bin != u16::MAX {
            let next = &mut ends[bin as usize];
            list[*next as usize] = c as u32;
            *next += 1;
        }
    };
    if triangles.iter().any(|a| a.flat) {
        for collapsed in [false, true] {
            for (tri, basis) in triangles.iter().enumerate() {
                if basis.flat == collapsed {
                    for j in 0..3 {
                        add(3 * tri + j)
                    }
                }
            }
        }
    } else {
        for c in 0..ix.len() {
            add(c)
        }
    }
    let mut todo = Vec::new();
    let mut offset = 0;
    for &end in ends.iter() {
        let bin = &mut list[offset..end as usize];
        offset = end as usize;
        partition(bin, &pos, &mut todo);
    }
    let mut tag = vec![0; pts.len()];
    for c in list.into_iter().rev() {
        tag[ix[c as usize] as usize] = c;
    }
    tag
}

// At the final vertex the reference triangle convention leaves the
// outgoing edges in partition order. Reproduce only that final run.
// None when the sort to reproduce looks at its keys too many times: its
// pivots can be foreseen, and some orders make it look at each for each.
pub(super) fn tail_edges(mesh: &Mesh, triangles: &[Triangle], mates: &mut [u32], work: &mut Work) -> Option<()> {
    let (pts, ix) = (mesh.points, mesh.corners);
    let (limits, floor) = span_info(pts, ix, triangles);
    // Only vertices encountered at/after the lower bound can take part
    // in the last run. With at most two viable edges no tie can change
    // any pairing. Typically this examines just the last few triangles.
    if floor > 0 && ix.len() - floor as usize <= 96 {
        let first = ix[floor as usize..].iter().map(|&v| limits[v as usize][0]).min().unwrap_or(0) as usize / 3;
        let mut available = 0;
        for tri in ix[3 * first..].as_chunks::<3>().0 {
            let [a, b, c] = tri.map(|v| u32::from(limits[v as usize][1] >= floor));
            available += a * b + b * c + c * a;
            if available > 2 {
                break;
            }
        }
        if available <= 2 {
            return Some(());
        }
    }
    let ids = ordering(pts, ix, triangles, &limits, floor);
    let mut hi = floor;
    let mut count = 0u32;
    for (abc, b) in ix.as_chunks::<3>().0.iter().zip(triangles) {
        if b.flat {
            continue;
        }
        let rank = mid(abc.map(|v| ids[v as usize]));
        if rank > hi {
            hi = rank;
            count = 0;
        }
        count += u32::from(rank == hi);
    }
    if count < 3 {
        return Some(());
    }
    // At most a few disputed endpoints can be cheaper to check
    // directly. Otherwise reproduce their exact partition order.
    if count <= 16 {
        let mut endpoints = Vec::new();
        for (i, &a) in ix.iter().enumerate() {
            if mates[i] == NONE || (mates[i] as usize) < i {
                continue;
            }
            let b = ix[next(i)];
            if ids[a as usize].min(ids[b as usize]) == hi {
                endpoints.extend([a, b]);
            }
        }
        endpoints.sort_unstable();
        endpoints.dedup();
        if endpoints
            .into_iter()
            .all(|v| fixed_code(mesh, v, limits[v as usize], triangles, mates, &ids, hi))
        {
            return Some(());
        }
    }
    let ids = if floor > 0 { ordering(pts, ix, triangles, &limits, 0) } else { ids };
    let ranks = |e: u32| {
        let a = ids[ix[e as usize] as usize];
        let b = ids[ix[next(e as usize)] as usize];
        (a.min(b), a.max(b))
    };
    let mut order = Vec::with_capacity(ix.len());
    let mut hi = 0;
    let mut count = 0;
    for (tri, basis) in triangles.iter().enumerate() {
        if basis.flat {
            continue;
        }
        for e in 3 * tri..3 * tri + 3 {
            let rank = ranks(e as u32).0;
            if rank > hi {
                hi = rank;
                count = 0;
            }
            count += usize::from(rank == hi);
            order.push((rank, e as u32));
        }
    }
    if count < 3 {
        return Some(());
    }
    let mut todo = vec![(0..order.len(), 39871946u32)];
    while let Some((r, random)) = todo.pop() {
        if r.len() <= 2 {
            if r.len() == 2 && order[r.start].0 > order[r.start + 1].0 {
                order.swap(r.start, r.start + 1);
            }
            continue;
        }
        work.take(r.len())?;
        let pick = random.wrapping_add(random.rotate_left(random & 31)).wrapping_add(3);
        let rank = order[r.start + pick as usize % r.len()].0;
        let mut a = r.start;
        let mut b = r.end;
        loop {
            while a < b && order[a].0 < rank {
                a += 1
            }
            while a < b && order[b - 1].0 > rank {
                b -= 1
            }
            if a >= b {
                break;
            }
            b -= 1;
            order.swap(a, b);
            a += 1;
        }
        if rank == hi && b - r.start > 1 {
            todo.push((r.start..b, pick));
        }
        if r.end - a > 1 {
            todo.push((a..r.end, pick));
        }
    }
    let from = order.len() - count;
    let mut list: Vec<_> = order[from..].iter().map(|&(_, edge)| edge).collect();
    let suffix = &mut list[..];
    for &e in suffix.iter() {
        mates[e as usize] = NONE;
    }
    let mut l = 0;
    while l < suffix.len() {
        let mut r = l + 1;
        let key = ranks(suffix[l]).1;
        while r < suffix.len() && ranks(suffix[r]).1 == key {
            r += 1;
        }
        if r < suffix.len() {
            suffix[l..r].sort_unstable();
        }
        let mut unmatched = std::collections::VecDeque::<u32>::new();
        for &e in &suffix[l..r] {
            if unmatched.front().is_some_and(|&j| ix[j as usize] != ix[e as usize]) {
                let j = unmatched.pop_front().unwrap();
                mates[e as usize] = j;
                mates[j as usize] = e;
            } else {
                unmatched.push_back(e);
            }
        }
        l = r;
    }
    Some(())
}

// Try removing all disputed edges. Any final pairing can only join
// the remaining components. The packed result is then unambiguous if
// every union of those components yields the same code in input order.
fn fixed_code(mesh: &Mesh, vertex: u16, span: [u32; 2], triangles: &[Triangle], mates: &[u32], ids: &[u32], hi: u32) -> bool {
    let ix = mesh.corners;
    let mut list = Vec::new();
    let mut normal = None;
    let mut hand = None;
    for c in span[0] as usize..=span[1] as usize {
        if ix[c] != vertex || triangles[c / 3].flat {
            continue;
        }
        let a = &triangles[c / 3];
        let n = mesh.base[mesh.face.indices[c] as usize].normal;
        if !a.valid || n != *normal.get_or_insert(n) || a.flip != *hand.get_or_insert(a.flip) || list.len() == 24 {
            return false;
        }
        list.push(c);
    }
    if list.len() < 2 {
        return true;
    }
    let mut groups = [0u32; 24];
    for (i, &c) in list.iter().enumerate() {
        groups[i] = 1 << i;
        for e in [c, prev(c)] {
            let partner = mates[e];
            if partner == NONE || hi == ids[ix[e] as usize].min(ids[ix[next(e)] as usize]) {
                continue;
            }
            let neighbor = if e == c { next(partner as usize) } else { partner as usize };
            if neighbor >= c {
                continue;
            }
            let Ok(j) = list[..i].binary_search(&neighbor) else { return false };
            let union = groups[i] | groups[j];
            for group in &mut groups[..=i] {
                if *group & union != 0 {
                    *group = union
                }
            }
        }
    }
    let mut parts = [0u32; 6];
    let mut len = 0;
    for (i, &group) in groups[..list.len()].iter().enumerate() {
        if group.trailing_zeros() as usize == i {
            if len == parts.len() {
                return false;
            }
            parts[len] = group;
            len += 1;
        }
    }
    if len == 1 {
        return true;
    }
    let samples: Vec<_> = list.iter().map(|&c| Sample::at(c, mesh.points, ix)).collect();
    if samples.iter().enumerate().any(|(i, a)| samples[..i].iter().any(|b| !a.includes(b))) {
        return false;
    }
    let mut common = None;
    for subset in 1..1usize << len {
        let mut mask = 0u32;
        for (i, &component) in parts[..len].iter().enumerate() {
            if subset & (1 << i) != 0 {
                mask |= component
            }
        }
        let mut sum = Vec3::ZERO;
        while mask != 0 {
            sum += samples[mask.trailing_zeros() as usize].term;
            mask &= mask - 1;
        }
        let code = mesh.pack(list[0], unit(sum), triangles[list[0] / 3].flip);
        if code != *common.get_or_insert(code) {
            return false;
        }
    }
    true
}

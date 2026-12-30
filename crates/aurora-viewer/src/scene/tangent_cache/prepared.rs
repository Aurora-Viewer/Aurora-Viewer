//! What is kept of a face: the tangent of each of its vertices, the corners that a
//! seam gives a vertex of their own, and the order in which its triangles are
//! drawn. Whatever else a vertex has (its place, its normal, its texture
//! coordinates, its joints) comes from the asset each time.
//!
//! Some 3 bytes a triangle, numbers in little endian:
//! - one byte of flags, the number of vertices less one (u16) and that of odd
//!   sources (u16);
//! - the tangent of each vertex, the byte that the card reads;
//! - the vertex of the asset that each comes from. It is most often the one after
//!   all those that came before, and takes nothing; an odd one says its place and
//!   its source (u16 each). With too many of these, all the sources are written
//!   ([`LISTED`]);
//! - the triangles as they are drawn, each as the way to it from the one after the
//!   last ([`write_step`]): one byte for most of them;
//! - the seams: each corner that does not have the first vertex made of its source,
//!   as the way to it from the one before (a byte) and its vertex (u16).

use crate::scene::jobs::{CacheOrder, order_mesh, order_mesh_for_cache};
use crate::scene::tangents::{Layout, Welded};
use aurora_render::Vertex;

/// Split at its seams, the face would have more vertices than its indices can
/// name: it keeps those of the asset, with a tangent for each.
const ORIGINAL: u8 = 1;
const LISTED: u8 = 2;
/// The triangles are drawn as they come in the asset.
const IN_ORDER: u8 = 4;
/// Who sorted them did not say where each one went: they are sorted again.
const UNSORTED: u8 = 8;
/// In the place of a way to a seam: a longer one, a number of corners where a seam
/// has its vertex, then the rest of it.
const FAR: u8 = 255;

/// Puts the triangles of a face that was just made in the order in which they are
/// drawn, and gives what is kept of it. `vertices` and `original`: those of the
/// asset, and its indices.
pub(super) fn keep(vertices: &[Vertex], original: &[u16], layout: &mut Layout) -> Vec<u8> {
    let tangents = |part: &mut Vec<u8>, vertices: &[Vertex]| part.extend(vertices.iter().map(|v| v.normal[3] as u8));
    let welded = match layout {
        Layout::Indexed(welded) => welded,
        Layout::Original => {
            let mut part = Vec::with_capacity(1 + vertices.len());
            part.push(ORIGINAL);
            tangents(&mut part, vertices);
            return part;
        }
    };
    let count = welded.vertices.len();
    #[cfg(test)]
    assert!(
        welded
            .indices
            .iter()
            .map(|&i| welded.sources[usize::from(i)])
            .eq(original.iter().copied())
    );
    let arrangement = order_mesh_for_cache(&mut welded.indices, count);
    let (order, ids, right): (u8, &[u32], &[u16]) = match &arrangement {
        CacheOrder::Same => (IN_ORDER, &[], &welded.indices),
        CacheOrder::Sources(ids) => (0, ids, &welded.indices),
        CacheOrder::SortOnRead(unsorted) => (UNSORTED, &[], unsorted),
    };

    let (mut odd, mut next) = (Vec::new(), 0);
    for (at, &source) in welded.sources.iter().enumerate() {
        if usize::from(source) != next {
            odd.extend([at as u16, source]);
        }
        next = next.max(usize::from(source) + 1);
    }
    // next is the largest source plus one. Check it before indexing.
    if next > vertices.len() || welded.sources.len() != count {
        return Vec::new();
    }
    let (listed, pairs, said) = if odd.len() < count {
        (0, odd.len() / 2, &odd)
    } else {
        (LISTED, 0, &welded.sources)
    };
    let Ok(last) = u16::try_from(count.wrapping_sub(1)) else {
        return Vec::new();
    };
    let mut part = Vec::with_capacity(5 + count + 2 * said.len() + original.len() / 2);
    part.push(order | listed);
    part.extend([last, pairs as u16].map(u16::to_le_bytes).as_flattened());
    tangents(&mut part, &welded.vertices);
    part.extend(said.iter().flat_map(|n| n.to_le_bytes()));

    let mut next_triangle = 0;
    for &id in ids {
        write_step(&mut part, &mut next_triangle, id);
    }
    // Every welded corner still names its original source, even after
    // sorting. The reader picks the first vertex of each source, so only
    // second and later vertices ever need a seam record.
    if odd.is_empty() {
        return part;
    }
    let mut seen = vec![false; next];
    let split: Vec<bool> = welded
        .sources
        .iter()
        .map(|&v| std::mem::replace(&mut seen[usize::from(v)], true))
        .collect();
    if split.contains(&true) {
        write_seams(&mut part, right, |_, v| split[usize::from(v)]);
    }
    part
}

/// The face that a part was kept of, from the same vertices and indices of its
/// asset. None: this is no part of it, nor of any that they make.
pub(super) fn restore(part: &[u8], vertices: &mut [Vertex], original: &[u16]) -> Option<Layout> {
    let (&flags, rest) = part.split_first()?;
    if flags == ORIGINAL {
        if rest.len() != vertices.len() {
            return None;
        }
        for (vertex, &tangent) in vertices.iter_mut().zip(rest) {
            vertex.normal[3] = tangent as i8;
        }
        return Some(Layout::Original);
    }
    let (&[a, b, c, d], rest) = rest.split_first_chunk()?;
    let count = usize::from(u16::from_le_bytes([a, b])) + 1;
    let pairs = usize::from(u16::from_le_bytes([c, d]));
    let (tangents, rest) = rest.split_at_checked(count)?;
    let listed = flags & LISTED != 0;
    let (said, rest) = rest.split_at_checked(if listed { 2 * count } else { 4 * pairs })?;
    let sources = if listed {
        said.as_chunks().0.iter().map(|&n| u16::from_le_bytes(n)).collect()
    } else {
        in_sequence(said, count)?
    };
    let first = first_vertices(&sources, vertices.len())?;

    let mut steps = Steps { bytes: rest, next: 0 };
    let mut indices = if flags & (IN_ORDER | UNSORTED) == 0 {
        corners(original, &first, &mut steps)?
    } else {
        corners(original, &first, 0..)?
    };
    read_seams(steps.bytes, &mut indices, count)?;
    if flags & UNSORTED != 0 {
        order_mesh(&mut indices, count);
    }
    let vertex = |(&source, &tangent): (&u16, &u8)| {
        let mut vertex = vertices[usize::from(source)];
        vertex.normal[3] = tangent as i8;
        vertex
    };
    Some(Layout::Indexed(Welded {
        vertices: sources.iter().zip(tangents).map(vertex).collect(),
        indices,
        sources,
    }))
}

/// The sources of `count` vertices, from the odd ones.
fn in_sequence(odd: &[u8], count: usize) -> Option<Vec<u16>> {
    let (mut sources, mut next) = (Vec::with_capacity(count), 0);
    let mut follow = |sources: &mut Vec<u16>, to: usize, source: usize| {
        let run = next..next + to.checked_sub(sources.len())?;
        next = run.end.max(source);
        sources.extend(run.map(|source| source as u16));
        Some(())
    };
    for &[a, b, c, d] in odd.as_chunks().0 {
        let source = u16::from_le_bytes([c, d]);
        follow(&mut sources, usize::from(u16::from_le_bytes([a, b])), usize::from(source) + 1)?;
        sources.push(source);
    }
    follow(&mut sources, count, 0)?;
    Some(sources)
}

/// The first vertex made of each vertex of the asset; of one that is not used, any.
/// None: a source is not one of them.
fn first_vertices(sources: &[u16], vertices: usize) -> Option<Vec<u16>> {
    let mut first = vec![0; vertices];
    for (at, &source) in sources.iter().enumerate().rev() {
        *first.get_mut(usize::from(source))? = at as u16;
    }
    Some(first)
}

/// The triangles of `order`, their corners each with the first vertex made of its
/// source. None: there are fewer, or one that the asset has not.
fn corners(original: &[u16], first: &[u16], mut order: impl Iterator<Item = u32>) -> Option<Vec<u16>> {
    let (triangles, _) = original.as_chunks::<3>();
    let mut corners = vec![0; original.len()];
    for to in corners.as_chunks_mut::<3>().0 {
        let from = triangles.get(order.next()? as usize)?;
        *to = from.map(|source| first.get(usize::from(source)).copied().unwrap_or(0));
    }
    Some(corners)
}

/// The corners whose vertex is not the one that the reader has for them.
fn write_seams(part: &mut Vec<u8>, right: &[u16], split: impl Fn(usize, u16) -> bool) {
    let mut last = 0;
    for (at, &right) in right.iter().enumerate() {
        if !split(at, right) {
            continue;
        }
        while at - last >= usize::from(FAR) {
            let way = u16::try_from(at - last).unwrap_or(u16::MAX);
            part.push(FAR);
            part.extend(way.to_le_bytes());
            last += usize::from(way);
        }
        part.push((at - last) as u8);
        part.extend(right.to_le_bytes());
        last = at;
    }
}

/// None: these are not the seams of so many corners and `count` vertices.
fn read_seams(seams: &[u8], corners: &mut [u16], count: usize) -> Option<()> {
    let (seams, []) = seams.as_chunks::<3>() else { return None };
    let mut at = 0;
    for &[way, a, b] in seams {
        let number = u16::from_le_bytes([a, b]);
        if way == FAR {
            at += usize::from(number);
            continue;
        }
        at += usize::from(way);
        if usize::from(number) >= count {
            return None;
        }
        *corners.get_mut(at)? = number;
    }
    Some(())
}

/// The way from the triangle `next`, the one after the last, to `id`. Those of a
/// strip follow one another, and the start of another strip is seldom far.
fn write_step(part: &mut Vec<u8>, next: &mut u32, id: u32) {
    let way = id.wrapping_sub(*next) as i32;
    *next = id.wrapping_add(1);
    let code = ((way << 1) ^ (way >> 31)) as u32;
    match code {
        0..192 => part.push(code as u8),
        192..0x3f00 => part.extend([192 + (code >> 8) as u8, code as u8]),
        _ => {
            part.push(255);
            part.extend(code.to_le_bytes());
        }
    }
}

/// The triangles that [`write_step`] wrote. What follows them is left in `bytes`.
struct Steps<'a> {
    bytes: &'a [u8],
    next: u32,
}

impl Iterator for Steps<'_> {
    type Item = u32;

    #[inline]
    fn next(&mut self) -> Option<u32> {
        let (&head, rest) = self.bytes.split_first()?;
        let (code, rest) = match head {
            0..192 => (u32::from(head), rest),
            192..255 => {
                let (&low, rest) = rest.split_first()?;
                (u32::from(head - 192) << 8 | u32::from(low), rest)
            }
            255 => {
                let (&code, rest) = rest.split_first_chunk()?;
                (u32::from_le_bytes(code), rest)
            }
        };
        let way = (code >> 1) ^ 0u32.wrapping_sub(code & 1);
        let id = self.next.wrapping_add(way);
        (self.bytes, self.next) = (rest, id.wrapping_add(1));
        Some(id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::jobs::mesh_order_name;
    use std::collections::HashMap;

    /// Numbers as good as drawn at random.
    fn draw(seed: u64) -> impl FnMut(usize) -> usize {
        let mut x = seed;
        move |below| {
            x = x.wrapping_mul(0x5851_F42D_4C95_7F2D).wrapping_add(0x1405_7B7E_F767_814F);
            (x >> 33) as usize % below
        }
    }

    /// `corners` corners of `count` vertices, one in `seams` of them with another
    /// tangent than the others of its vertex; the vertices of the face as they are
    /// met, or in any order.
    fn face(count: usize, corners: usize, seams: usize, met: bool, seed: u64) -> (Vec<Vertex>, Vec<u16>, Welded) {
        let mut draw = draw(seed);
        let vertices: Vec<_> = (0..count)
            .map(|i| Vertex::new([i as f32, 0.5, -0.0], [0., 0., 1.], [0.25, i as f32]))
            .collect();
        let mut original = Vec::new();
        for corner in 0..corners {
            // (strips, and now and then a vertex from anywhere)
            let next = (corner / 3 + corner % 3) % count;
            original.push(if draw(20) == 0 { draw(count) } else { next } as u16);
        }
        let (mut numbers, mut welded) = (HashMap::new(), Welded::default());
        for &source in &original {
            let tangent = if draw(seams) == 0 { draw(3) as i8 - 1 } else { source as i8 | 64 };
            let new = numbers.len() as u16;
            let index = *numbers.entry((source, tangent)).or_insert(new);
            if index == new && welded.vertices.len() == usize::from(new) {
                let mut vertex = vertices[usize::from(source)];
                vertex.normal[3] = tangent;
                welded.vertices.push(vertex);
                welded.sources.push(source);
            }
            welded.indices.push(index);
        }
        if !met {
            let count = welded.vertices.len();
            let mut to: Vec<_> = (0..count).collect();
            (1..count).for_each(|i| to.swap(i, draw(i + 1)));
            let was = welded.clone();
            for (i, &to) in to.iter().enumerate() {
                (welded.vertices[to], welded.sources[to]) = (was.vertices[i], was.sources[i]);
            }
            welded.indices.iter_mut().for_each(|i| *i = to[usize::from(*i)] as u16);
        }
        (vertices, original, welded)
    }

    fn same(a: &Welded, b: &Welded) -> bool {
        let vertex = |v: &Vertex| (v.pos.map(f32::to_bits), v.normal, v.uv.map(f32::to_bits));
        (&a.indices, &a.sources) == (&b.indices, &b.sources) && a.vertices.iter().map(vertex).eq(b.vertices.iter().map(vertex))
    }

    fn welded(layout: Option<Layout>) -> Welded {
        layout.and_then(Layout::welded).expect("welded")
    }

    #[test]
    fn a_face_comes_back_with_its_seams_whatever_the_order_of_its_vertices() {
        let mut kinds = [0; 16];
        for (n, seams) in [(3, 1), (4, 2), (9, 5), (50, 40), (300, 4), (2000, 9000), (30_000, 30)]
            .into_iter()
            .enumerate()
        {
            for (corners, met) in [
                (3, true),
                (6, true),
                (9, false),
                (3 * seams.0, true),
                (6 * seams.0, false),
                (6 * seams.0, true),
            ] {
                let (vertices, original, right) = face(seams.0, corners, seams.1, met, n as u64);
                let mut made = Layout::Indexed(right.clone());
                let part = keep(&vertices, &original, &mut made);
                kinds[usize::from(part[0])] += 1;
                let made = welded(Some(made));
                assert!(same(&made, &crate::scene::tangent_cache::ordered(right)));
                let mut again = vertices.clone();
                assert!(
                    same(&welded(restore(&part, &mut again, &original)), &made),
                    "{corners} corners of {}",
                    seams.0
                );
            }
        }
        // each way to write the sources, sorted triangles or not (another order
        // than the one of the game says less)
        let all = [0, LISTED, IN_ORDER].iter().all(|&kind| kinds[usize::from(kind)] > 0);
        assert!(all || mesh_order_name() != "adaptive", "{kinds:?}");
    }

    /// What the sort does not say where it put is sorted again.
    #[test]
    fn a_face_without_its_order_is_sorted_again() {
        let (vertices, original, right) = face(400, 2400, 9, true, 5);
        let mut made = Layout::Indexed(right.clone());
        let part = keep(&vertices, &original, &mut made);
        if mesh_order_name() != "adaptive" {
            return;
        }
        assert_eq!(part[0], LISTED);
        // the same without the triangles: its seams are those of the first order
        let first = first_vertices(&right.sources, vertices.len()).unwrap();
        let read = corners(&original, &first, 0..).unwrap();
        let mut bytes = part[..5 + 3 * right.vertices.len()].to_vec();
        bytes[0] |= UNSORTED;
        write_seams(&mut bytes, &right.indices, |i, v| read[i] != v);
        let back = welded(restore(&bytes, &mut vertices.clone(), &original));
        assert!(same(&back, &welded(Some(made))));
    }

    #[test]
    fn only_a_second_vertex_from_the_same_source_needs_a_seam_record() {
        let vertices = vec![Vertex::default(); 65536];
        for source in [1, u16::MAX] {
            let original = [u16::MAX, 0, source];
            let mut face = Welded {
                vertices: vec![Vertex::default(); 3],
                sources: original.to_vec(),
                indices: vec![0, 1, 2],
            };
            for (i, vertex) in face.vertices.iter_mut().enumerate() {
                vertex.normal[3] = i as i8;
            }
            let mut made = Layout::Indexed(face.clone());
            let bytes = keep(&vertices, &original, &mut made);
            // Three tangents, three listed sources. Only the repeated
            // source has one more record, for corner 2 and vertex 2.
            let mut expected = vec![IN_ORDER | LISTED, 2, 0, 0, 0, 0, 1, 2, 255, 255, 0, 0];
            expected.extend(source.to_le_bytes());
            if source == u16::MAX {
                expected.extend([2, 2, 0]);
            }
            assert_eq!(bytes, expected);
            assert!(same(&welded(restore(&bytes, &mut vertices.clone(), &original)), &face));
            assert!(keep(&vertices[..65535], &original, &mut made).is_empty());
        }
    }

    #[test]
    fn a_seam_follows_its_triangle_past_a_duplicate() {
        let vertices = vec![Vertex::default(); 6];
        let original = [0, 1, 2, 3, 4, 5, 0, 1, 2, 0, 1, 2];
        let mut face = Welded {
            vertices: vec![Vertex::default(); 7],
            sources: vec![0, 1, 2, 3, 4, 5, 0],
            indices: vec![0, 1, 2, 3, 4, 5, 0, 1, 2, 6, 1, 2],
        };
        face.vertices[6].normal[3] = 42;
        let mut layout = Layout::Indexed(face.clone());
        let bytes = keep(&vertices, &original, &mut layout);
        // Vertex 6 shares source 0. Only its corner needs a seam.
        let mut expected = vec![bytes[0], 6, 0, 1, 0, 0, 0, 0, 0, 0, 0, 42, 6, 0, 0, 0];
        if mesh_order_name() == "adaptive" {
            // Triangles 0, 2, 3, 1. Corner 9 moved to 6.
            assert_eq!(bytes[0], 0);
            expected.extend([0, 2, 0, 5, 6, 6, 0]);
        } else {
            assert!(matches!(bytes[0], IN_ORDER | UNSORTED));
            expected.extend([9, 6, 0]);
        }
        assert_eq!(bytes, expected);
        let drawn = super::super::ordered(face);
        assert!(same(&welded(Some(layout)), &drawn));
        assert!(same(&welded(restore(&bytes, &mut vertices.clone(), &original)), &drawn));
    }

    #[test]
    fn a_face_that_keeps_its_vertices_has_a_tangent_for_each() {
        let mut vertices = vec![Vertex::default(); 300];
        for (i, vertex) in vertices.iter_mut().enumerate() {
            vertex.normal[3] = i as i8;
        }
        let part = keep(&vertices, &[0, 1, 2], &mut Layout::Original);
        assert_eq!(part.len(), 301);
        let mut again = vec![Vertex::default(); 300];
        assert!(matches!(restore(&part, &mut again, &[]), Some(Layout::Original)));
        assert!(again.iter().zip(&vertices).all(|(a, b)| a.normal == b.normal));
        for count in [299, 301] {
            assert!(restore(&part, &mut vec![Vertex::default(); count], &[]).is_none());
        }
    }

    /// Whatever the bytes, no panic, and no index without its vertex.
    #[test]
    fn a_part_that_is_harmed_gives_a_face_that_can_be_drawn_or_none() {
        for (count, corners, seams, met) in [(5, 12, 3, true), (40, 180, 4, true), (40, 180, 4, false), (90, 90, 50, false)] {
            let (vertices, original, right) = face(count, corners, seams, met, 3);
            let part = keep(&vertices, &original, &mut Layout::Indexed(right));
            let look = |bytes: &[u8]| {
                let Some(Layout::Indexed(face)) = restore(bytes, &mut vertices.clone(), &original) else {
                    return false;
                };
                assert_eq!((face.indices.len(), face.sources.len()), (original.len(), face.vertices.len()));
                assert!(face.indices.iter().all(|&i| usize::from(i) < face.vertices.len()));
                assert!(face.sources.iter().all(|&i| usize::from(i) < vertices.len()));
                true
            };
            assert!(look(&part));
            for bit in 0..8 * part.len() {
                let mut harmed = part.clone();
                harmed[bit / 8] ^= 1 << (bit % 8);
                look(&harmed);
            }
            // (an end that is lost is seen: what is there says how much there is)
            for len in 0..part.len() {
                assert!(!look(&part[..len]) || (part.len() - len).is_multiple_of(3), "{len} bytes");
            }
            assert!(!look(&[&part[..], &[0]].concat()));
            // other faces
            assert!(restore(&part, &mut vertices[..1].to_vec(), &original).is_none());
            if part[0] & (IN_ORDER | UNSORTED) == 0 {
                assert!(restore(&part, &mut vertices.clone(), &original[3..]).is_none());
            }
        }
    }

    #[test]
    fn a_source_that_does_not_follow_the_others_has_its_place() {
        let read = |odd: &[[u16; 2]]| {
            let bytes: Vec<u8> = odd.as_flattened().iter().flat_map(|n| n.to_le_bytes()).collect();
            in_sequence(&bytes, 6)
        };
        assert_eq!(read(&[]), Some(vec![0, 1, 2, 3, 4, 5]));
        assert_eq!(read(&[[2, 7], [4, 1]]), Some(vec![0, 1, 7, 8, 1, 9]));
        // a place that is taken, and one after the end
        assert!(read(&[[2, 7], [2, 1]]).is_none() && read(&[[6, 3]]).is_none());
    }

    #[test]
    fn a_seam_is_written_however_far_it_is_from_the_last_one() {
        let far = usize::from(u16::MAX);
        for (places, steps) in [
            (&[][..], 0),
            (&[0, 1, 255, 510, 764], 6),
            (&[255 + far, 260 + 2 * far], 5),
            (&[399_999], 8),
        ] {
            let read = vec![0; 400_000];
            let mut right = read.clone();
            places.iter().for_each(|&at| right[at] = 7);
            let mut bytes = Vec::new();
            write_seams(&mut bytes, &right, |i, v| read[i] != v);
            assert_eq!(bytes.len(), 3 * steps, "{places:?}");
            let read = |bytes: &[u8], corners, count| {
                let mut back = vec![0; corners];
                read_seams(bytes, &mut back, count).map(|()| back)
            };
            assert_eq!(read(&bytes, 400_000, 8), Some(right));
            if let Some(&last) = places.last() {
                // a vertex too few, and a corner
                assert!(read(&bytes, 400_000, 7).is_none());
                assert!(read(&bytes, last, 8).is_none() && read(&bytes, last + 1, 8).is_some());
            }
            bytes.push(0);
            assert!(read(&bytes, 400_000, 8).is_none());
        }
    }

    #[test]
    fn the_way_from_a_triangle_to_the_next_is_written_whatever_it_is() {
        let ids = [
            0,
            1,
            2,
            98,
            2,
            97,
            1,
            200,
            8300,
            200,
            8200,
            100,
            1 << 20,
            0,
            u32::MAX,
            0,
            1 << 31,
            5,
            u32::MAX - 1,
            u32::MAX,
            0,
            1,
        ];
        let (mut bytes, mut next, mut sizes) = (Vec::new(), 0, Vec::new());
        for &id in &ids {
            let before = bytes.len();
            write_step(&mut bytes, &mut next, id);
            sizes.push(bytes.len() - before);
        }
        assert_eq!(sizes[..12], [1, 1, 1, 1, 2, 1, 2, 2, 5, 5, 2, 5][..]);
        bytes.extend([7; 4]);
        let mut steps = Steps { bytes: &bytes, next: 0 };
        assert!(steps.by_ref().take(ids.len()).eq(ids));
        assert_eq!(steps.bytes, [7; 4]);
        for cut in [&[192][..], &[255, 1, 2, 3], &[]] {
            assert!(Steps { bytes: cut, next: 0 }.next().is_none());
        }
    }
}

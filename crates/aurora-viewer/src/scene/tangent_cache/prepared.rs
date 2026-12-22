//! Tangents and triangle order for a large face. Keep the codes of
//! welded vertices once, in first-use order. Only corners at tangent
//! seams need an explicit index. All other source numbers follow from
//! the original triangles, even on a mesh with unused vertices.
//!
//! A compact file must take less room than the corner codes. Retain the
//! ordinary representation on a face with too many seams or collisions.

use super::{HEADER, Key, Vertex, Welded};
use std::borrow::Cow;

mod order;

// Also bump this tag when the triangle ordering algorithm changes output.
pub(super) const TAG: &[u8; 5] = b"AUTG\x04";
// Limit temporary triangle lists. Larger inputs use the corner format.
pub(super) const MAX_CORNERS: usize = 3 << 17;
const ENTRY: usize = 6;
const DIRECT: u32 = 1 << 31;
const SAME_ORDER: u32 = 1 << 30;

/// This module and the corner format both require the source indices
/// checked by the store. A welded vertex gets its index at first use.
/// The result has one byte per vertex followed by the rare (corner,
/// index) overrides and the GPU permutation of the resulting triangles.
pub(super) fn encode(
    key: &Key,
    vertices: usize,
    original: &[u16],
    w: &Welded,
    ordered: &[u16],
    triangle_ids: Option<Vec<u32>>,
) -> Option<Vec<u8>> {
    let count = w.sources.len();
    let corners = original.len();
    if !(1..=65536).contains(&count)
        || vertices > 65536
        || count != w.vertices.len()
        || corners > MAX_CORNERS
        || corners != w.indices.len()
        || corners != ordered.len()
        || !corners.is_multiple_of(3)
        || count + 12 >= corners
    {
        return None;
    }
    let direct = count == vertices && original == w.indices && w.sources.iter().enumerate().all(|(i, &v)| i == usize::from(v));
    let same_order = w.indices == ordered;
    let mut flags = count as u32;
    if direct {
        flags |= DIRECT;
    }
    if same_order {
        flags |= SAME_ORDER;
    }

    let mut body = Vec::with_capacity(corners);
    body.extend_from_slice(&flags.to_le_bytes());
    body.extend_from_slice(&0u32.to_le_bytes());
    body.extend(w.vertices.iter().map(|v| v.normal[3] as u8));
    if !direct {
        let mut first = vec![u32::MAX; vertices];
        let mut split = false;
        for (i, &src) in w.sources.iter().enumerate() {
            let at = first.get_mut(usize::from(src))?;
            if *at == u32::MAX {
                *at = i as u32;
            } else {
                split = true;
            }
        }
        if split {
            for (corner, (&src, &index)) in original.iter().zip(&w.indices).enumerate() {
                if *first.get(usize::from(src))? != u32::from(index) {
                    if body.len() + ENTRY >= corners {
                        return None;
                    }
                    body.extend_from_slice(&(corner as u32).to_le_bytes());
                    body.extend_from_slice(&index.to_le_bytes());
                }
            }
        }
    }
    let start = body.len();
    body[4..8].copy_from_slice(&(start as u32).to_le_bytes());
    if !same_order {
        if let Some(ids) = &triangle_ids {
            if ids.len() != corners / 3 {
                return None;
            }
            order::write_ids(&mut body, ids);
        } else {
            order::write(&mut body, &w.indices, ordered, count)?;
        }
    }
    drop(triangle_ids);
    if body.len() > corners * 2 {
        return None;
    }
    file(key, &body, corners)
}

// The leading word is the size after expansion, zero for plain data.
// Keep the capacity within the writer's existing per-face reservation.
fn file(key: &Key, body: &[u8], corners: usize) -> Option<Vec<u8>> {
    let mut bytes = Vec::with_capacity(HEADER + corners);
    bytes.extend_from_slice(TAG);
    bytes.extend_from_slice(key);
    let compressed = lz4_flex::block::compress_prepend_size(body);
    if compressed.len() < corners && compressed.len() < body.len() + 4 {
        bytes.extend_from_slice(&compressed);
        return Some(bytes);
    }
    if body.len() + 4 >= corners {
        return None;
    }
    bytes.extend_from_slice(&0u32.to_le_bytes());
    bytes.extend_from_slice(body);
    Some(bytes)
}

fn expand(payload: &[u8], corners: usize) -> Option<Cow<'_, [u8]>> {
    let (size, body) = payload.split_first_chunk::<4>()?;
    let size = u32::from_le_bytes(*size) as usize;
    if size == 0 {
        return Some(Cow::Borrowed(body));
    }
    if size > 2 * corners {
        return None;
    }
    let mut out = vec![0; size];
    let len = lz4_flex::block::decompress_into(body, &mut out).ok()?;
    (size == len).then_some(Cow::Owned(out))
}

/// Rebuild sources for skinning and apply the permutation only for the
/// matching draw order. Direct faces need no index remap.
pub(super) fn restore(vertices: &[Vertex], original: &[u16], payload: &[u8], apply_order: bool) -> Option<Welded> {
    if original.len() > MAX_CORNERS || !original.len().is_multiple_of(3) || vertices.len() > 65536 || payload.len() >= original.len() {
        return None;
    }
    let body = expand(payload, original.len())?;
    let (header, rest) = body.split_first_chunk::<8>()?;
    let [a, b, c, d, e, f, g, h] = *header;
    let flags = u32::from_le_bytes([a, b, c, d]);
    let start = u32::from_le_bytes([e, f, g, h]) as usize;
    let count = (flags & !(DIRECT | SAME_ORDER)) as usize;
    if !(1..=65536).contains(&count) || count > original.len() {
        return None;
    }
    let (table, order) = rest.split_at_checked(start.checked_sub(8)?)?;
    let (codes, edges) = table.split_at_checked(count)?;
    let (seams, tail) = edges.as_chunks::<ENTRY>();
    if !tail.is_empty() || codes.contains(&128) || (flags & SAME_ORDER != 0) != order.is_empty() {
        return None;
    }

    if flags & DIRECT != 0 {
        if count != vertices.len() || !seams.is_empty() {
            return None;
        }
        let indices = if apply_order && !order.is_empty() {
            order::read(original, order)?
        } else {
            original.to_vec()
        };
        let mut vertices = vertices.to_vec();
        for (v, &code) in vertices.iter_mut().zip(codes) {
            v.normal[3] = code as i8;
        }
        let sources = (0..count).map(|i| i as u16).collect();
        return Some(Welded {
            vertices,
            indices,
            sources,
        });
    }
    let mut w = split(vertices, original, codes, seams)?;
    if apply_order && !order.is_empty() {
        w.indices = order::read(&w.indices, order)?;
    }
    Some(w)
}

fn split(vertices: &[Vertex], original: &[u16], codes: &[u8], seams: &[[u8; ENTRY]]) -> Option<Welded> {
    // No spare u16 sentinel when every vertex is in use.
    let mut first = vec![u32::MAX; vertices.len()];
    let mut indices = Vec::with_capacity(original.len());
    let mut sources = Vec::with_capacity(codes.len());
    if seams.is_empty() {
        for &src in original {
            let at = first.get_mut(usize::from(src))?;
            if *at == u32::MAX {
                *at = sources.len() as u32;
                sources.push(src);
            }
            indices.push(*at as u16);
        }
    } else {
        let mut entries = seams
            .iter()
            .map(|&[a, b, c, d, e, f]| (u32::from_le_bytes([a, b, c, d]) as usize, u16::from_le_bytes([e, f])));
        let mut patch = entries.next();
        // A seam can only refer back to a live source. Its first use
        // claims exactly the next output index. Further uses must agree.
        for (corner, &src) in original.iter().enumerate() {
            let at = first.get_mut(usize::from(src))?;
            let index = if let Some((pos, id)) = patch
                && pos == corner
            {
                if *at == u32::MAX || *at == u32::from(id) {
                    return None;
                }
                patch = entries.next();
                u32::from(id)
            } else {
                if *at == u32::MAX {
                    *at = sources.len() as u32;
                }
                *at
            };
            if index as usize == sources.len() {
                sources.push(src);
            } else if *sources.get(index as usize)? != src {
                return None;
            }
            indices.push(index as u16);
        }
        if patch.is_some() {
            return None;
        }
    }
    if sources.len() != codes.len() {
        return None;
    }
    let vertices = sources
        .iter()
        .zip(codes)
        .map(|(&s, &code)| {
            let mut v = vertices[usize::from(s)];
            v.normal[3] = code as i8;
            v
        })
        .collect();
    Some(Welded {
        vertices,
        indices,
        sources,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::tangents::weld_packed;

    #[test]
    fn splits_and_different_draw_orders_recover_the_current_vertices_and_skin_sources() {
        let vertices: Vec<_> = (0..256)
            .map(|i| Vertex::new([i as f32, 0.0, 0.0], [0.0, 0.0, 1.0], [0.0; 2]))
            .collect();
        for step in [1, 2, 19] {
            let indices: Vec<_> = (0..256u16).map(|i| (i * step) % 256).cycle().take(6 * 256).collect();
            for mirrors in [false, true] {
                let mut codes = vec![3; indices.len()];
                if mirrors {
                    codes[256] = 255;
                    codes[512] = 255;
                    codes[1024] = 0;
                    codes[1200] = 129;
                }
                let w = weld_packed(&vertices, &indices, &codes).unwrap();
                let mut sorted = w.indices.clone();
                sorted.as_chunks_mut::<3>().0.reverse();
                let file = encode(&[19; 32], vertices.len(), &indices, &w, &sorted, None).unwrap();
                // Equal triples may exchange IDs. Both encodings must recover
                // the same ordered indices and the same welded skin sources.
                let ids = (0..(sorted.len() / 3) as u32).rev().collect();
                let traced = encode(&[19; 32], vertices.len(), &indices, &w, &sorted, Some(ids)).unwrap();
                let direct = restore(&vertices, &indices, &traced[HEADER..], true).unwrap();
                assert_eq!(direct.indices, sorted);
                assert_eq!(direct.sources, w.sources);
                assert!(file.len() < HEADER + indices.len());
                assert!(file.capacity() <= HEADER + indices.len());
                let payload = &file[HEADER..];
                let unsorted = restore(&vertices, &indices, payload, false).unwrap();
                assert_eq!(unsorted.indices, w.indices);
                let replay = restore(&vertices, &indices, payload, true).unwrap();
                assert_eq!(replay.indices, sorted);
                assert_eq!(replay.sources, w.sources);
                let vertex = |v: &Vertex| (v.pos.map(f32::to_bits), v.normal, v.uv.map(f32::to_bits));
                assert!(replay.vertices.iter().map(vertex).eq(w.vertices.iter().map(vertex)));
                assert!(direct.vertices.iter().map(vertex).eq(w.vertices.iter().map(vertex)));
                let mut changed = vertices.clone();
                changed[0].pos[1] = 42.0;
                let replay = restore(&changed, &indices, payload, true).unwrap();
                for (v, &s) in replay.vertices.iter().zip(&replay.sources) {
                    assert_eq!(v.pos, changed[usize::from(s)].pos);
                }
            }
        }
    }

    #[test]
    fn keep_the_corner_format_when_every_vertex_is_split() {
        let vertices = vec![Vertex::default(); 4];
        let indices: Vec<_> = (0..4).cycle().take(96).collect();
        let codes: Vec<_> = (0..96).map(|i| (i / 4) as u8).collect();
        let w = weld_packed(&vertices, &indices, &codes).unwrap();
        assert!(encode(&[0; 32], 4, &indices, &w, &w.indices, None).is_none());
    }

    #[test]
    fn invalid_tangents_and_split_tables_are_rejected() {
        let vertices = vec![Vertex::default(); 3];
        let indices: Vec<_> = [0, 1, 2].into_iter().cycle().take(90).collect();
        let mut codes = vec![0; indices.len()];
        codes[3] = 4;
        codes[6] = 4;
        let w = weld_packed(&vertices, &indices, &codes).unwrap();
        let file = encode(&[0; 32], 3, &indices, &w, &w.indices, None).unwrap();
        let payload = &file[HEADER..];
        let rejected = |data: &[u8]| restore(&vertices, &indices, data, true).is_none();
        assert!(rejected(&payload[..3]));
        assert!(rejected(&payload[..payload.len() - 1]));
        let mut plain = vec![0; 4];
        plain.extend_from_slice(&expand(payload, indices.len()).unwrap());
        assert!(!rejected(&plain));
        for (i, value) in [
            (0, 255),  // expansion size
            (4, 0),    // no vertices
            (8, 1),    // table end
            (12, 128), // invalid packed tangent
            (16, 0),   // split at first use
            (16, 99),  // corner past the end
            (20, 4),   // index past the last vertex
            (20, 0),   // names the base vertex
            (22, 3),   // same corner twice
            (22, 7),   // same split with a different source
        ] {
            let mut bad = plain.clone();
            bad[i] = value;
            assert!(rejected(&bad), "offset {i}, value {value}");
        }
    }
}

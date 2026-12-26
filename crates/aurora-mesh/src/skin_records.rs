// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer sources (indra/):
//   [Second Life viewer] newview/llskinningutil.cpp
//     Copyright (C) 2015, Linden Research, Inc.
//     originally LGPL 2.1 only
// Translated to Rust and modified by the Aurora Viewer contributors from October
// 2026 on (dates in the Git history). LGPL 2.1 code is distributed here under
// GPL-3.0-or-later.
// See NOTICE.md.

//! The skin records of a face, next to its vertices in the GPU's memory: four joints of the mesh's palette and four weights as unorm16.
//!
//! The result is the plain loop of [`plain`], bit for bit. What makes it fast:
//! - a weight's `(trunc(clamp(w) * 131070) + 1) >> 1` is `trunc(clamp(w) * 65535 + 0.49999997)`, two operations less, and exact for every
//!   float (a test goes through all of them);
//! - joints go through the map 16 or 32 at a time, in tables of 16 entries prepared once per mesh ([`JointMap`]);
//! - when the tangents' weld has reordered the vertices, five groups of eight in six are still consecutive: only the others are gathered
//!   one by one, and no list of records in the first order is ever made.
//!
//! Follows `LLSkinningUtil::getPerVertexSkinMatrix` for the joints clamped to the palette (Second Life viewer,
//! indra/newview/llskinningutil.cpp, originally LGPL 2.1).
use crate::cpu::{Path, path};
use crate::vertex::SkinVertex;

#[cfg(test)]
mod tests;
#[cfg(target_arch = "x86_64")]
mod x86;

/// Joints that the tables of 16 hold; a longer map takes the portable way.
#[cfg(target_arch = "x86_64")]
const TABLED: usize = 128;

/// A mesh's map from its skin's joints to the palette, prepared once for all its faces. Joints past its end take its last entry.
#[derive(Clone)]
pub struct JointMap {
    /// By joint, the last entry repeated to the end.
    all: [u8; 256],
    #[cfg(target_arch = "x86_64")]
    steps: Steps,
    /// The last joint of the map.
    #[cfg(target_arch = "x86_64")]
    top: u8,
}

/// Tables of 16 joints, each one xored with the one before.
#[cfg(target_arch = "x86_64")]
#[derive(Clone)]
#[repr(align(16))]
struct Steps([[u8; 16]; TABLED / 16]);

impl JointMap {
    /// `None` for an empty map.
    pub fn new(map: &[u8]) -> Option<Self> {
        let last = *map.last()?;
        let map = &map[..map.len().min(256)];
        let mut all = [last; 256];
        all[..map.len()].copy_from_slice(map);
        Some(Self {
            all,
            #[cfg(target_arch = "x86_64")]
            steps: Steps(std::array::from_fn(|i| {
                std::array::from_fn(|k| all[16 * i + k] ^ if i == 0 { 0 } else { all[16 * (i - 1) + k] })
            })),
            #[cfg(target_arch = "x86_64")]
            top: (map.len() - 1) as u8,
        })
    }
}

/// A face's rigging: `n` is its number of vertices, before any weld.
#[derive(Clone, Copy)]
pub struct Rigging<'a> {
    pub n: usize,
    pub joints: &'a [[u8; 4]],
    pub weights: &'a [[f32; 4]],
    /// The first vertex of each record, when the weld has made others.
    pub sources: Option<&'a [u16]>,
}

/// The records of a face, in a vector of exactly that capacity. `None` when a source is not one of the `n` vertices.
pub fn records(face: Rigging, map: &JointMap) -> Option<Vec<SkinVertex>> {
    let mut out = Vec::with_capacity(face.sources.map_or(face.n, <[u16]>::len));
    records_into(face, map, &mut out).then_some(out)
}

/// Replaces the content of `out` with the records of a face, reusing its memory. False, and `out` empty, when a source is not one of the
/// `n` vertices.
#[inline]
pub fn records_into(face: Rigging, map: &JointMap, out: &mut Vec<SkinVertex>) -> bool {
    records_on(path(), face, map, out)
}

/// [`records_into`] with the instructions chosen by the caller, for tests and measures. An unsupported path falls back to the portable one.
pub fn records_on(path: Path, face: Rigging, map: &JointMap, out: &mut Vec<SkinVertex>) -> bool {
    out.clear();
    let Rigging {
        n,
        joints,
        weights,
        sources,
    } = face;
    let count = sources.map_or(n, <[u16]>::len);
    let sources = match sources.map(|s| (s, orders_on(path, s))) {
        Some((s, (top, _))) if top as usize >= n && !s.is_empty() => return false,
        // the weld changed nothing, five faces in six
        Some((s, (_, true))) if s.len() == n => None,
        s => s.map(|s| s.0),
    };
    if joints.len() != n || weights.len() != n {
        // no rigging, or not one per vertex: the first joint holds the whole face
        out.reserve_exact(count);
        out.extend(std::iter::repeat_n(
            SkinVertex {
                joints: [map.all[0]; 4],
                weights: [u16::MAX, 0, 0, 0],
            },
            count,
        ));
        return true;
    }
    if count == 0 {
        return true;
    }
    out.reserve_exact(count);
    #[cfg(target_arch = "x86_64")]
    if path != Path::Portable && path != Path::Sse41 && path.supported() && (map.top as usize) < TABLED {
        let input = x86::Input {
            n,
            count,
            joints: joints.as_ptr(),
            weights: weights.as_ptr(),
            sources: sources.map_or(std::ptr::null(), <[u16]>::as_ptr),
        };
        // SAFETY: the processor has the path's instructions (checked above); `joints` and `weights` have `n >= 1` elements; `sources`,
        // unless null, has `count` elements below `n`, and without it `count` is `n`; `out` has room for `count` records, all of which are
        // written.
        unsafe {
            if path == Path::Avx2 {
                x86::with_avx2(&input, map, out.as_mut_ptr());
            } else {
                x86::with_avx(&input, map, out.as_mut_ptr());
            }
            out.set_len(count);
        }
        return true;
    }
    portable(joints, weights, sources, map, out);
    true
}

/// Every processor: the weights of a block in one plain loop that compilers turn into vectors, then the records one by one.
fn portable(joints: &[[u8; 4]], weights: &[[f32; 4]], sources: Option<&[u16]>, map: &JointMap, out: &mut Vec<SkinVertex>) {
    const BLOCK: usize = 32;
    let mut packed = [[0u16; 4]; BLOCK];
    let mut finish = |joints: &[[u8; 4]], weights: &[[f32; 4]]| {
        for (o, &w) in packed.as_flattened_mut().iter_mut().zip(weights.as_flattened()) {
            *o = weight(w);
        }
        out.extend(joints.iter().zip(&packed).map(|(j, w)| SkinVertex {
            joints: j.map(|j| map.all[j as usize]),
            weights: *w,
        }));
    };
    let Some(sources) = sources else {
        joints.chunks(BLOCK).zip(weights.chunks(BLOCK)).for_each(|(j, w)| finish(j, w));
        return;
    };
    let (mut j, mut w) = ([[0u8; 4]; BLOCK], [[0.0f32; 4]; BLOCK]);
    for some in sources.chunks(BLOCK) {
        for ((j, w), &s) in j.iter_mut().zip(&mut w).zip(some) {
            (*j, *w) = (joints[s as usize], weights[s as usize]);
        }
        finish(&j[..some.len()], &w[..some.len()]);
    }
}

/// [`orders`] compiled for the path: SSE2 has no maximum of unsigned words. The call is not worth it for the smallest faces.
#[inline(always)]
fn orders_on(path: Path, sources: &[u16]) -> (u16, bool) {
    #[cfg(target_arch = "x86_64")]
    if sources.len() >= 32 && path.supported() {
        match path {
            // SAFETY: the processor has the path's instructions, checked above.
            Path::Avx2 => return unsafe { x86::orders_avx2(sources) },
            // SAFETY: as above.
            Path::Avx => return unsafe { x86::orders_avx(sources) },
            _ => {}
        }
    }
    let _ = path;
    orders(sources)
}

/// The highest source, and whether each one is its own place.
#[inline(always)]
fn orders(sources: &[u16]) -> (u16, bool) {
    let (mut top, mut off) = (0, 0);
    for (i, &s) in sources.iter().enumerate() {
        top = s.max(top);
        off |= s ^ i as u16;
    }
    (top, off == 0 && sources.len() <= 1 << 16)
}

/// The largest float below one half: added to a value of at most 65535 before the fraction is dropped, it rounds halves up and nothing
/// else.
const HALF: f32 = 0.499_999_97;

#[inline(always)]
fn weight(w: f32) -> u16 {
    // NaN fails the first test and becomes 0
    let w = if w > 0.0 { w } else { 0.0 };
    let w = if w < 1.0 { w } else { 1.0 };
    // SAFETY: between 0 and 65535.5.
    unsafe { (w * 65535.0 + HALF).to_int_unchecked::<i32>() as u16 }
}

/// The plain loop: the definition of the result. For tests, and to read what the rest computes. A source past the end is refused as well.
#[cfg(test)]
pub fn plain(face: Rigging, map: &[u8]) -> Option<Vec<SkinVertex>> {
    let Rigging {
        n,
        joints,
        weights,
        sources,
    } = face;
    let first = *map.first()?;
    let rigged = joints.len() == n && weights.len() == n;
    let record = |k: usize| {
        if rigged {
            let weight = |w: f32| (((w.clamp(0.0, 1.0) * 131070.0) as u32 + 1) >> 1) as u16;
            SkinVertex {
                joints: joints[k].map(|j| map[(j as usize).min(map.len() - 1)]),
                weights: weights[k].map(weight),
            }
        } else {
            SkinVertex {
                joints: [first; 4],
                weights: [u16::MAX, 0, 0, 0],
            }
        }
    };
    match sources {
        None => Some((0..n).map(record).collect()),
        Some(s) => s.iter().map(|&s| (usize::from(s) < n).then(|| record(s.into()))).collect(),
    }
}

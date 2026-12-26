// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer sources (indra/):
//   [Second Life viewer] llmath/llvolume.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Translated to Rust and modified by the Aurora Viewer contributors from October
// 2026 on (dates in the Git history). LGPL 2.1 code is distributed here under
// GPL-3.0-or-later.
// See NOTICE.md.

//! The skin weights of a face: per vertex, up to four (joint, `u16` weight) influences, ended by 0xFF or by the fourth. Records
//! are 1, 4, 7, 10 or 12 bytes long, so each vertex waits for the one before.
//!
//! The kernels find the starts of the records apart from what they do with them: see [`avx2`] and [`narrow`].
//!
//! Follows `LLVolume::unpackVolumeFacesInternal` (Second Life viewer, indra/llmath/llvolume.cpp, originally LGPL 2.1).

#[cfg(target_arch = "x86_64")]
use crate::cpu::{Path, path};
use crate::llsd::Stream;
use crate::unpack::{quotient, renew};

#[cfg(target_arch = "x86_64")]
mod avx2;
#[cfg(target_arch = "x86_64")]
mod narrow;

const END: u8 = 0xFF;
const LOW: f32 = 0.001;
const HIGH: f32 = 0.999;
/// The vector kernels keep the weights 65,536 times too large: exact, and the scale leaves with the division by their sum.
#[cfg(target_arch = "x86_64")]
const SCALE: f32 = 65536.0;
/// What a vertex without influences, or with a single one, weighs.
const RIGID: [f32; 4] = [1.0, 0.0, 0.0, 0.0];

/// What the stream had for the vertices asked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Read {
    pub vertices: usize,
    /// Bytes after the last vertex read.
    pub left: usize,
}

/// Replaces `joints` and `weights` with `count` entries. Vertices the stream does not have get joints 0 and a rigid weight.
pub fn unpack(stream: Stream<'_>, count: usize, joints: &mut Vec<[u8; 4]>, weights: &mut Vec<[f32; 4]>) -> Read {
    // The kernels write eight vertices at a time. A count that has no such multiple has no room in memory either.
    let room = count.checked_next_multiple_of(8).expect("a count of vertices");
    renew(joints, room);
    renew(weights, room);
    #[cfg(not(target_arch = "x86_64"))]
    let done = 0;
    #[cfg(target_arch = "x86_64")]
    let done = {
        let (to_joints, to_weights) = (joints.as_mut_ptr(), weights.as_mut_ptr());
        // SAFETY: the CPU has what the path is named after, and both vectors have the room asked for.
        let (vertices, bytes) = unsafe {
            match path() {
                Path::Avx2 => avx2::unpack(stream, count, to_joints, to_weights),
                Path::Sse41 | Path::Avx => narrow::unpack_sse(stream, count, to_joints, to_weights),
                Path::Portable => (0, 0),
            }
        };
        // SAFETY: the kernels say how many entries they wrote.
        unsafe {
            joints.set_len(vertices);
            weights.set_len(vertices);
        }
        bytes
    };
    // All of it without the kernel; with it, the last records at most.
    let mut rest = &stream.bytes()[done..];
    while joints.len() < count && !rest.is_empty() {
        let (j, w, used) = record(rest);
        joints.push(j);
        weights.push(w);
        rest = &rest[used..];
    }
    let read = Read {
        vertices: joints.len(),
        left: rest.len(),
    };
    joints.resize(count, [0; 4]);
    weights.resize(count, RIGID);
    read
}

/// One vertex and the bytes it takes, from a stream that is not empty.
fn record(s: &[u8]) -> ([u8; 4], [f32; 4], usize) {
    let Some(b) = s.first_chunk::<12>() else { return last_record(s) };
    match b {
        [END, ..] => ([0; 4], RIGID, 1),
        [_, _, _, END, ..] => ([b[0], 0, 0, 0], RIGID, 4),
        [_, _, _, _, _, _, END, ..] => influences::<2>(b),
        [_, _, _, _, _, _, _, _, _, END, ..] => influences::<3>(b),
        _ => influences::<4>(b),
    }
}

#[inline(always)]
fn influences<const N: usize>(b: &[u8; 12]) -> ([u8; 4], [f32; 4], usize) {
    let (mut joints, mut weights) = ([0; 4], [0.0; 4]);
    let mut sum = 0.0;
    for i in 0..N {
        joints[i] = b[i * 3];
        weights[i] = quotient(u16::from_le_bytes([b[i * 3 + 1], b[i * 3 + 2]])).clamp(LOW, HIGH);
        sum += weights[i];
    }
    (joints, weights.map(|w| w / sum), if N == 4 { 12 } else { 3 * N + 1 })
}

/// [`record`] near the end of the stream: an influence that is cut is dropped with what is left of it.
#[cold]
fn last_record(s: &[u8]) -> ([u8; 4], [f32; 4], usize) {
    let mut whole = [END; 12];
    let mut at = 0;
    while at < 12 && s.len() - at >= 3 && s[at] != END {
        whole[at..at + 3].copy_from_slice(&s[at..at + 3]);
        at += 3;
    }
    let (joints, weights, used) = record(&whole);
    // Either the end mark is there, or what stands in its place is the cut influence, or nothing.
    (joints, weights, if s.get(at) == Some(&END) { used } else { s.len() })
}

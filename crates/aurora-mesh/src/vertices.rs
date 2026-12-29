// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer sources (indra/):
//   [Second Life viewer] newview/app_settings/shaders/class1/avatar/avatarSkinV.glsl,
//     newview/app_settings/shaders/class1/avatar/objectSkinV.glsl
//     Copyright (C) 2007, Linden Research, Inc.
//     originally LGPL 2.1 only
// Translated to Rust and modified by the Aurora Viewer contributors from October
// 2026 on (dates in the Git history). LGPL 2.1 code is distributed here under
// GPL-3.0-or-later.
// See NOTICE.md.

//! The GPU's vertices of a decoded face: positions through the bind shape, normals as snorm8 codes, uvs as they are, and the box.
//!
//! The result is the plain loop of [`plain`], bit for bit but for the sign and the payload of a NaN; everything else is a faster way to the
//! same bytes.
//!
//! Where the time goes, and what is done about it:
//! - a normal's code needs `1 / sqrt(l)`, two trips through the divider. The kernels take the processor's reciprocal square root estimate
//!   and one Newton step instead, and compute each code with 16 more bits of fraction. The error of that value is bounded ([`TIE`]); a
//!   component whose fraction lies nearer to a rounding tie than the bound is the only one that could round the other way, and its batch is
//!   computed again with the plain formula (a few batches in a thousand, or all of them in a face made for it: twice the time of the plain
//!   loop);
//! - a bind shape is nearly always a scale of the axes, in their own order or with two of them exchanged: one product and one sum per
//!   component give what the whole matrix gives, as long as no position is infinite or NaN (which is checked, once, at the end of the
//!   face);
//! - half of the faces have fewer than eight vertices: one batch of their own, whose two halves overlap, instead of a padded copy.
use crate::MeshFace;
use crate::cpu::{Path, path};
use crate::vertex::Vertex;
#[cfg(test)]
use crate::vertex::pack_snorm;
use glam::{Mat3, Mat4, Vec3};

mod portable;
#[cfg(target_arch = "x86_64")]
mod sse2;
#[cfg(test)]
mod tests;
#[cfg(target_arch = "x86_64")]
mod x86;

/// How far, in 1/65536 of a code, the kernels' value may be from the plain formula's.
///
/// With `u = 2^-24`, relative to the exact value: the plain chain (three products, two sums, root, division, two products) is within `5.5
/// u`. The kernels': `l` as above `1.5 u`, the Newton step from an estimate good to `1.5 * 2^-12` within `2 u` once centred, its roundings
/// `4 u`, the last product `1 u` (none with a fused product). Together `14 u` of at most `127 * 65536`, that is 7, then 0.75 at most for
/// the last sum and the conversion to an integer; and `2 u` (1) more where the squares are so small that they lose bits.
#[cfg(target_arch = "x86_64")]
const TIE: i32 = 9;
/// The same for a length near 1: its sum `2.5 u`, `1 - d / 2` for `|d| <= 2^-11` within `1.5 u`, its roundings `1 u`, the last product `1
/// u`, with the plain chain `11.5 u`: 5.75, and 0.75.
const TIE_UNIT: i32 = 7;
/// Where the or of the lengths' bits starts: the bits that all lengths near 1 have, or none has.
#[cfg(target_arch = "x86_64")]
const UNIT_START: i32 = 0x4000_0000;

/// What a kernel does with the axes: as [`Axes`], or without a bind shape.
#[cfg(target_arch = "x86_64")]
const SAME: u8 = 0;
#[cfg(target_arch = "x86_64")]
const SWAP_YZ: u8 = 1;
#[cfg(target_arch = "x86_64")]
const SWAP_XY: u8 = 2;
#[cfg(target_arch = "x86_64")]
const ANY: u8 = 3;
#[cfg(target_arch = "x86_64")]
const STILL: u8 = 4;

/// A mesh's bind shape, prepared once for all its faces.
#[derive(Clone, Debug)]
pub struct Bind {
    matrix: Mat4,
    /// The inverse transpose, for the normals.
    normal: Mat3,
    axes: Axes,
    /// With `axes` other than `Any`: the only factor of each output component, and its translation.
    scale: [f32; 3],
    shift: [f32; 3],
    normal_scale: [f32; 3],
}

/// Which input component each output component comes from, when it comes from one only.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Axes {
    /// x, y, z: seven bind shapes in ten.
    Same,
    /// x, z, y.
    SwapYz,
    /// y, x, z.
    SwapXy,
    /// The whole matrix is needed.
    Any,
}

impl Bind {
    pub fn matrix(&self) -> Mat4 {
        self.matrix
    }

    pub fn new(matrix: Mat4) -> Self {
        let normal = Mat3::from_mat4(matrix).inverse().transpose();
        let shift = matrix.w_axis.truncate().to_array();
        let mut bind = Self {
            matrix,
            normal,
            axes: Axes::Any,
            scale: [0.0; 3],
            shift,
            normal_scale: [0.0; 3],
        };
        // `s * x + t` is the whole sum when the other factors are zeros: a zero times a finite number only adds a zero, which can change
        // nothing but the sign of a zero, and adding `t` settles that sign unless `t` is -0.0.
        if shift.iter().all(|t| t.is_finite() && t.to_bits() != 1 << 31) {
            for (axes, from) in [(Axes::Same, [0, 1, 2]), (Axes::SwapYz, [0, 2, 1]), (Axes::SwapXy, [1, 0, 2])] {
                let factors = |m: Mat3| -> Option<[f32; 3]> {
                    let mut out = [0.0; 3];
                    for (r, &c) in from.iter().enumerate() {
                        let row = m.row(r).to_array();
                        let alone = (0..3).all(|k| {
                            if k == c {
                                row[k].is_finite() && row[k] != 0.0
                            } else {
                                row[k] == 0.0
                            }
                        });
                        if !alone {
                            return None;
                        }
                        out[r] = row[c];
                    }
                    Some(out)
                };
                if let (Some(scale), Some(normal_scale)) = (factors(Mat3::from_mat4(matrix)), factors(normal)) {
                    (bind.axes, bind.scale, bind.normal_scale) = (axes, scale, normal_scale);
                    break;
                }
            }
        }
        bind
    }
}

/// The box of one face's positions, as the kernels return it.
#[derive(Clone, Copy)]
struct Bounds {
    min: [f32; 3],
    max: [f32; 3],
    /// No position is infinite or NaN: their sum is a number. May be false for enormous finite ones too. (A sum, as products of tiny
    /// positions are subnormal numbers, a hundred times slower.)
    finite: bool,
}
#[cfg(target_arch = "x86_64")]
impl Bounds {
    /// Of a face to be done another way.
    const NONE: Bounds = Bounds {
        min: [0.0; 3],
        max: [0.0; 3],
        finite: false,
    };
}

/// The input of the kernels: `n` elements behind each pointer.
#[derive(Clone, Copy)]
struct Streams {
    n: usize,
    positions: *const f32,
    normals: *const f32,
    uvs: *const f32,
}

/// The vertices of `face`, in a vector of exactly that capacity. `None`, and `min` and `max` as they were, when there is nothing to draw.
pub fn vertices(face: &MeshFace, bind: Option<&Bind>, min: &mut Vec3, max: &mut Vec3) -> Option<Vec<Vertex>> {
    let n = face.positions.len();
    // the capacity at once is a shorter way than the growth of an empty vector, which counts for small faces
    let mut out = Vec::with_capacity(if n > 1 << 16 || face.indices.len() < 3 { 0 } else { n });
    vertices_into(face, bind, min, max, &mut out).then_some(out)
}

/// Replaces the content of `out` with the vertices of `face`, reusing its memory. False, `out` empty, and `min` and `max` as they were,
/// when there is nothing to draw.
#[inline]
pub fn vertices_into(face: &MeshFace, bind: Option<&Bind>, min: &mut Vec3, max: &mut Vec3, out: &mut Vec<Vertex>) -> bool {
    vertices_on(path(), face, bind, min, max, out)
}

/// [`vertices_into`] with the instructions chosen by the caller, for tests and measures. An unsupported path falls back to the portable
/// one.
#[inline]
pub fn vertices_on(path: Path, face: &MeshFace, bind: Option<&Bind>, min: &mut Vec3, max: &mut Vec3, out: &mut Vec<Vertex>) -> bool {
    out.clear();
    let n = face.positions.len();
    if n == 0 || n > 1 << 16 || face.indices.len() < 3 {
        return false;
    }
    if face.normals.len() < n || face.uvs.len() < n {
        return padded(path, face, bind, min, max, out);
    }
    out.reserve_exact(n);
    let s = Streams {
        n,
        positions: face.positions.as_ptr().cast(),
        normals: face.normals.as_ptr().cast(),
        uvs: face.uvs.as_ptr().cast(),
    };
    let to = out.as_mut_ptr();
    let bounds = match path {
        // SAFETY: the processor has the path's instructions (checked here); each stream has `n` elements; `out` has room for `n` vertices.
        #[cfg(target_arch = "x86_64")]
        Path::Avx2 if path.supported() => unsafe { x86::with_avx2(&s, bind, to) },
        // SAFETY: as above.
        #[cfg(target_arch = "x86_64")]
        Path::Avx if path.supported() => unsafe { x86::with_avx(&s, bind, to) },
        // SAFETY: as above, with instructions that every x86-64 has.
        #[cfg(target_arch = "x86_64")]
        Path::Sse41 => unsafe { sse2::fill(&s, bind, to) },
        // SAFETY: as above, no special instruction.
        _ => unsafe { portable::fill(&s, bind, to) },
    };
    // SAFETY: every path writes the `n` vertices.
    unsafe { out.set_len(n) };
    if bounds.finite {
        let (low, high) = (min.min(Vec3::from_array(bounds.min)), max.max(Vec3::from_array(bounds.max)));
        if low.cmpeq(Vec3::ZERO).any() || high.cmpeq(Vec3::ZERO).any() {
            zero_bounds(out, low, high, min, max);
        } else {
            (*min, *max) = (low, high);
        }
    } else {
        extreme(face, bind, min, max, out);
    }
    true
}

/// The sign of a zero in the box is the one of the last zero met (glam keeps the right-hand side of a tie).
#[cold]
fn zero_bounds(out: &[Vertex], low: Vec3, high: Vec3, min: &mut Vec3, max: &mut Vec3) {
    let settle = |bound: f32, before: f32, k: usize| {
        if bound != 0.0 {
            return bound;
        }
        out.iter().rev().map(|v| v.pos[k]).find(|&c| c == 0.0).unwrap_or(before)
    };
    let (a, b) = (min.to_array(), max.to_array());
    *min = Vec3::from_array(std::array::from_fn(|k| settle(low[k], a[k], k)));
    *max = Vec3::from_array(std::array::from_fn(|k| settle(high[k], b[k], k)));
}

/// The box with one more vertex. What is not a number is left out: the vertices met before must stay in the box, which says where the
/// mesh may be drawn, and a triangle with such a corner is not.
fn grow(min: &mut Vec3, max: &mut Vec3, p: Vec3) {
    let lost = p.is_nan_mask();
    (*min, *max) = (Vec3::select(lost, *min, min.min(p)), Vec3::select(lost, *max, max.max(p)));
}

/// An infinite or NaN position: the short sum of a bind shape no longer holds.
#[cold]
fn extreme(face: &MeshFace, bind: Option<&Bind>, min: &mut Vec3, max: &mut Vec3, out: &mut [Vertex]) {
    for (v, &p) in out.iter_mut().zip(&face.positions) {
        let p = Vec3::from_array(p);
        let p = bind.map_or(p, |b| b.matrix.transform_point3(p));
        grow(min, max, p);
        v.pos = p.to_array();
    }
}

/// A face with fewer normals or uvs than positions: completed, then as any other. The decoder never makes one, bounded by 65,536 vertices.
#[cold]
fn padded(path: Path, face: &MeshFace, bind: Option<&Bind>, min: &mut Vec3, max: &mut Vec3, out: &mut Vec<Vertex>) -> bool {
    let n = face.positions.len();
    let mut full = MeshFace {
        positions: face.positions.clone(),
        indices: vec![0; 3],
        ..MeshFace::default()
    };
    full.normals = face
        .normals
        .iter()
        .copied()
        .chain(std::iter::repeat([0.0, 0.0, 1.0]))
        .take(n)
        .collect();
    full.uvs = face.uvs.iter().copied().chain(std::iter::repeat([0.0; 2])).take(n).collect();
    vertices_on(path, &full, bind, min, max, out)
}

/// The plain loop: the definition of the result. For tests, and to read what the rest computes.
#[cfg(test)]
pub fn plain(face: &MeshFace, bind: Option<Mat4>, min: &mut Vec3, max: &mut Vec3) -> Option<Vec<Vertex>> {
    let n = face.positions.len();
    if n == 0 || n > 1 << 16 || face.indices.len() < 3 {
        return None;
    }
    let bind = bind.map(Bind::new);
    let vertex = |i: usize| {
        let (mut p, mut m) = (
            Vec3::from_array(face.positions[i]),
            face.normals.get(i).map_or(Vec3::Z, |&m| Vec3::from_array(m)),
        );
        if let Some(b) = &bind {
            (p, m) = (b.matrix.transform_point3(p), b.normal * m);
        }
        grow(min, max, p);
        Vertex {
            pos: p.to_array(),
            normal: code(m.to_array()),
            uv: face.uvs.get(i).copied().unwrap_or_default(),
        }
    };
    Some((0..n).map(vertex).collect())
}

/// A normal's codes, by the plain formula.
#[inline(always)]
#[cfg(test)]
fn code(m: [f32; 3]) -> [i8; 4] {
    let l = (m[0] * m[0] + m[1] * m[1]) + m[2] * m[2];
    let inverse = 1.0 / l.sqrt();
    let unit = if inverse.is_finite() && inverse > 0.0 {
        m.map(|c| c * inverse)
    } else {
        [0.0, 0.0, 1.0]
    };
    [pack_snorm(unit[0]), pack_snorm(unit[1]), pack_snorm(unit[2]), 0]
}

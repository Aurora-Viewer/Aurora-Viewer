// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer sources (indra/):
//   [Second Life viewer] llmath/llvolume.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//   [Second Life viewer] newview/app_settings/shaders/class1/avatar/avatarSkinV.glsl,
//     newview/app_settings/shaders/class1/avatar/objectSkinV.glsl,
//     newview/app_settings/shaders/class1/deferred/materialV.glsl
//     Copyright (C) 2007, Linden Research, Inc.
//     originally LGPL 2.1 only
// Translated to Rust and modified by the Aurora Viewer contributors from October
// 2026 on (dates in the Git history). LGPL 2.1 code is distributed here under
// GPL-3.0-or-later.
// See NOTICE.md.
//
// Follows the rules of MikkTSpace, Copyright (C) 2011 Morten S. Mikkelsen (zlib) and (c) 2017 The mikktspace Library Developers (MIT):
// notices in ../tangents.rs and NOTICE.md.

//! The rules on one triangle, one corner or one vertex at a time, for every input: what the lanes send here is what they do not
//! handle themselves (vanishing or huge vectors, angles on the edge of a code). The order of the operations is the rule.
use core::f32::consts::TAU;
use glam::{Mat4, Vec3};

/// Where the unit vectors stop being ordinary: a component above this counts.
pub const TINY: f32 = f32::MIN_POSITIVE;

pub fn dot(a: Vec3, b: Vec3) -> f32 {
    (a.x * b.x + a.y * b.y) + a.z * b.z
}
fn times(a: Vec3, r: f32) -> Vec3 {
    Vec3::new(a.x * r, a.y * r, a.z * r)
}
/// `a` at length 1, or `a` itself when all its components are tiny.
pub fn unit(a: Vec3) -> Vec3 {
    if a.x.abs() > TINY || a.y.abs() > TINY || a.z.abs() > TINY {
        times(a, 1.0 / dot(a, a).sqrt())
    } else {
        a
    }
}
/// `a` at length 1, or `other` when its length has no usable inverse.
pub fn unit_or(a: Vec3, other: Vec3) -> Vec3 {
    let r = 1.0 / dot(a, a).sqrt();
    if r.is_finite() && r > 0.0 { times(a, r) } else { other }
}
/// `a` without its part along `n`.
pub fn flat(a: Vec3, n: Vec3) -> Vec3 {
    let k = dot(n, a);
    Vec3::new(a.x - k * n.x, a.y - k * n.y, a.z - k * n.z)
}

/// A vertex as the kernels keep it: `[px, py, pz, u, nx, ny, nz, v]`.
pub fn place(r: &[f32; 8]) -> Vec3 {
    Vec3::new(r[0], r[1], r[2])
}
pub fn normal(r: &[f32; 8]) -> Vec3 {
    Vec3::new(r[4], r[5], r[6])
}

/// The derivatives of a triangle's positions along u and v, unit length and turned by its hand.
#[derive(Clone, Copy)]
pub struct Healthy {
    pub mirrored: bool,
    pub s: Vec3,
    pub t: Vec3,
}
/// `None` for a triangle without usable uv area. The three positions are distinct (the caller has checked).
pub fn derivatives(r: [&[f32; 8]; 3]) -> Option<Healthy> {
    let (e1, e2) = (place(r[1]) - place(r[0]), place(r[2]) - place(r[0]));
    let (du1, dv1, du2, dv2) = (r[1][3] - r[0][3], r[1][7] - r[0][7], r[2][3] - r[0][3], r[2][7] - r[0][7]);
    let area = du1 * dv2 - dv1 * du2;
    let s = Vec3::new(dv2 * e1.x - dv1 * e2.x, dv2 * e1.y - dv1 * e2.y, dv2 * e1.z - dv1 * e2.z);
    let t = Vec3::new(du1 * e2.x - du2 * e1.x, du1 * e2.y - du2 * e1.y, du1 * e2.z - du2 * e1.z);
    let size = area.abs();
    if size > TINY && dot(s, s).sqrt() / size > TINY && dot(t, t).sqrt() / size > TINY {
        let hand = if area > 0.0 { 1.0 } else { -1.0 };
        return Some(Healthy {
            mirrored: area <= 0.0,
            s: times(unit(s), hand),
            t: times(unit(t), hand),
        });
    }
    None
}

/// What a healthy triangle brings at its corner `k`: its derivatives across the normal there, and the angle.
pub fn corner(r: [&[f32; 8]; 3], h: &Healthy, k: usize) -> (Vec3, Vec3, f32) {
    let (n, p) = (normal(r[k]), place(r[k]));
    let e = unit(flat(place(r[(k + 1) % 3]) - p, n));
    let f = unit(flat(place(r[(k + 2) % 3]) - p, n));
    // A NaN stays one.
    let x = dot(e, f).clamp(-1.0, 1.0);
    (unit(flat(h.s, n)), unit(flat(h.t, n)), f64::from(x).acos() as f32)
}

/// The code of a tangent `r` (unit length, across nothing in particular) for a vertex's packed normal; `hand` < 0: mirrored.
pub fn pack(packed: [i8; 4], r: Vec3, mirrored: bool) -> i8 {
    let q = |b: i8| (f32::from(b) / 127.0).max(-1.0);
    let q = Vec3::new(q(packed[0]), q(packed[1]), q(packed[2]));
    let r0 = 1.0 / dot(q, q).sqrt();
    if !(r0.is_finite() && r0 > 0.0) {
        return 0;
    }
    let n = times(q, r0);
    let z = if n.z >= 0.0 { 1.0 } else { -1.0 };
    let a = -1.0 / (z + n.z);
    let b = (n.x * n.y) * a;
    let x = dot(r, Vec3::new(1.0 + ((z * n.x) * n.x) * a, z * b, (-z) * n.x));
    let y = dot(r, Vec3::new(b, z + (n.y * n.y) * a, -n.y));
    let angle = if x * x + y * y > 1e-12 { y.atan2(x) } else { 0.0 };
    let turn = if angle < 0.0 { angle + TAU } else { angle };
    let step = (((turn / TAU * 254.0) as i32 + 1) >> 1) % 127;
    let code = (step + 1) as i8;
    if mirrored { -code } else { code }
}

/// From the sum of a fan to the code of one of its vertices.
pub fn code(packed: [i8; 4], sum: Vec3, mirrored: bool, scale: Vec3, bind: Option<&Mat4>) -> i8 {
    let raw = unit(sum);
    let mut r = unit_or(Vec3::new(raw.x * scale.x, raw.y * scale.y, raw.z * scale.z), Vec3::X);
    if let Some(m) = bind {
        let row = |i: usize| (m.x_axis[i] * r.x + m.y_axis[i] * r.y) + m.z_axis[i] * r.z;
        r = unit_or(Vec3::new(row(0), row(1), row(2)), Vec3::X);
    }
    pack(packed, r, mirrored)
}

/// The volume tangents: `LLCalculateTangentArray` (Second Life viewer, indra/llmath/llvolume.cpp, originally LGPL 2.1). One per vertex, on
/// the vertices themselves: those of the prims and sculpts, and the last resort of a mesh face that cannot have its own. For each vertex,
/// the sum of its triangles' dP/ds made orthogonal to the normal, its hand from the sum of their dP/dt. An index past the vertices leaves
/// its triangle out.
pub fn volume(vertices: &mut [super::Vertex], indices: &[u16]) {
    let mut sums = vec![[Vec3::ZERO; 2]; vertices.len()];
    for t in indices.as_chunks::<3>().0 {
        let at = [usize::from(t[0]), usize::from(t[1]), usize::from(t[2])];
        let [Some(a), Some(b), Some(c)] = at.map(|i| vertices.get(i)) else {
            continue;
        };
        let p = Vec3::from_array(a.pos);
        let (e1, e2) = (Vec3::from_array(b.pos) - p, Vec3::from_array(c.pos) - p);
        let (du1, dv1, du2, dv2) = (b.uv[0] - a.uv[0], b.uv[1] - a.uv[1], c.uv[0] - a.uv[0], c.uv[1] - a.uv[1]);
        let d = du1 * dv2 - du2 * dv1;
        let r = if d * d > f32::EPSILON {
            1.0 / d
        } else if d > 0.0 {
            1024.0
        } else {
            -1024.0
        };
        let s = times(times(e1, dv2) - times(e2, dv1), r);
        let t = times(times(e2, du1) - times(e1, du2), r);
        for i in at {
            sums[i][0] += s;
            sums[i][1] += t;
        }
    }
    for (v, [s, t]) in vertices.iter_mut().zip(sums) {
        let n = Vec3::new(
            f32::from(v.normal[0]) / 127.0,
            f32::from(v.normal[1]) / 127.0,
            f32::from(v.normal[2]) / 127.0,
        );
        let p = flat(s, n);
        let square = dot(p, p);
        let (r, mirrored) = if square > 1e-5 {
            let c = Vec3::new(n.y * s.z - s.y * n.z, n.z * s.x - s.z * n.x, n.x * s.y - s.x * n.y);
            (times(p, 1.0 / square.sqrt()), dot(c, t) < 0.0)
        } else {
            (Vec3::Z, false)
        };
        // A tangent that is not finite has no code; `pack` answers 0 for a null normal first, which is 0 too.
        v.normal[3] = if r.is_finite() { pack(v.normal, r, mirrored) } else { 0 };
    }
}

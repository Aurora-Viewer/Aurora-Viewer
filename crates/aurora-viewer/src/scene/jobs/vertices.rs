//! Mesh vertex preparation before the tangent cache. The comparison modes
//! keep the same vertex layout, cache keys, skin weights and tangent code.

use aurora_assets::MeshFace;
use aurora_render::Vertex;
use glam::Vec3;
use std::sync::OnceLock;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Scalar,
    P18,
    Four,
    Auto,
}

fn mode() -> Mode {
    static MODE: OnceLock<Mode> = OnceLock::new();
    *MODE.get_or_init(|| match std::env::var("AURORA_VERTEX_BATCHES").as_deref() {
        Ok("0") => Mode::Scalar,
        Ok("p18") => Mode::P18,
        Ok("four") => Mode::Four,
        _ => Mode::Auto,
    })
}

pub(crate) fn vertex_mode_name() -> &'static str {
    match mode() {
        Mode::Scalar => "scalar",
        Mode::P18 => "p18",
        Mode::Four => "p26-four",
        Mode::Auto => match aurora_mesh::cpu::path() {
            aurora_mesh::cpu::Path::Avx2 => "quasar-avx2",
            aurora_mesh::cpu::Path::Avx => "quasar-avx",
            aurora_mesh::cpu::Path::Sse41 => "quasar-sse41",
            aurora_mesh::cpu::Path::Portable => "quasar-portable",
        },
    }
}

type Transform = Option<(glam::Mat4, glam::Mat3)>;

#[inline]
fn normal_components<const FAST: bool>(n: [Vec3; 4]) -> [glam::Vec4; 3] {
    use glam::Vec4;
    #[cfg(all(target_arch = "x86_64", target_feature = "sse2"))]
    if FAST {
        use std::arch::x86_64::*;
        // SAFETY: SSE2 is a baseline feature on this target. The arrays
        // and registers hold the same twelve f32 values without padding.
        return unsafe {
            let [a, b, c] = std::mem::transmute::<[[f32; 3]; 4], [__m128; 3]>(n.map(|v| v.to_array()));
            // Same XYZ transpose as packed_normals_8, one SSE2 lane group.
            let t0 = _mm_shuffle_ps::<0b01_00_10_01>(a, b);
            let t1 = _mm_shuffle_ps::<0b10_01_11_10>(b, c);
            [
                _mm_shuffle_ps::<0b10_00_11_00>(a, t1),
                _mm_shuffle_ps::<0b11_01_10_00>(t0, t1),
                _mm_shuffle_ps::<0b11_00_11_01>(t0, c),
            ]
            .map(Vec4::from)
        };
    }
    [
        Vec4::from_array(n.map(|v| v.x)),
        Vec4::from_array(n.map(|v| v.y)),
        Vec4::from_array(n.map(|v| v.z)),
    ]
}

#[inline]
fn packed_normals<const FAST: bool>(n: [Vec3; 4]) -> [[i8; 4]; 4] {
    use glam::Vec4;
    let [x, y, z] = normal_components::<FAST>(n);
    // Keep Vec3::normalize_or's operation order and its fallback to +Z.
    let inv = Vec4::ONE / (x * x + y * y + z * z).sqrt();
    let valid = inv.cmpgt(Vec4::ZERO) & inv.cmplt(Vec4::splat(f32::INFINITY));
    let scale = |v: Vec4, fallback: Vec4| Vec4::select(valid, v * inv, fallback).clamp(-Vec4::ONE, Vec4::ONE) * 254.0;
    #[cfg(all(target_arch = "x86_64", target_feature = "sse2"))]
    if FAST {
        use std::arch::x86_64::*;
        // SAFETY: this block is compiled only for targets with SSE2. All
        // intrinsics operate on registers, with no loads from raw pointers.
        return unsafe {
            let pack = |v: Vec4| {
                let t = _mm_cvttps_epi32(_mm_set_ps(v.w, v.z, v.y, v.x));
                // A nonnegative lane adds one before the arithmetic shift.
                // This rounds half steps away from zero, like pack_snorm.
                let bias = _mm_cmpgt_epi32(t, _mm_set1_epi32(-1));
                _mm_srai_epi32::<1>(_mm_sub_epi32(t, bias))
            };
            let x = pack(scale(x, Vec4::ZERO));
            let y = pack(scale(y, Vec4::ZERO));
            let z = pack(scale(z, Vec4::ONE));
            let bytes = _mm_packs_epi16(_mm_packs_epi32(x, y), _mm_packs_epi32(z, _mm_setzero_si128()));
            // XXXX YYYY ZZZZ 0000 -> XZ pairs followed by Y0 pairs -> XYZ0.
            let pairs = _mm_unpacklo_epi8(bytes, _mm_srli_si128::<8>(bytes));
            let packed = _mm_unpacklo_epi8(pairs, _mm_srli_si128::<8>(pairs));
            // Both types hold 16 bytes, and all byte patterns are valid.
            std::mem::transmute::<__m128i, [[i8; 4]; 4]>(packed)
        };
    }
    {
        use glam::IVec4;
        let pack = |v: Vec4, fallback: Vec4| {
            let twice = scale(v, fallback).as_ivec4();
            // The sign shift cancels the bias for negative values.
            ((twice + IVec4::ONE + (twice >> 31u32)) >> 1u32).to_array()
        };
        let a = pack(x, Vec4::ZERO);
        let b = pack(y, Vec4::ZERO);
        let c = pack(z, Vec4::ONE);
        std::array::from_fn(|i| [a[i] as i8, b[i] as i8, c[i] as i8, 0])
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
#[inline]
fn packed_normals_8(n: [[f32; 3]; 8]) -> [[i8; 4]; 8] {
    use std::arch::x86_64::*;
    // Transpose two groups of four XYZ triples in parallel, one per 128-bit lane.
    // SAFETY: six registers contain exactly 24 f32 values, without padding.
    let lanes = unsafe { std::mem::transmute::<[[f32; 3]; 8], [__m128; 6]>(n) };
    let join = |i: usize| _mm256_insertf128_ps::<1>(_mm256_castps128_ps256(lanes[i]), lanes[i + 3]);
    let (a, b, c) = (join(0), join(1), join(2));
    // Interleaved YZ from the first two vertices, XY from the next two.
    let t0 = _mm256_shuffle_ps::<0b01_00_10_01>(a, b);
    let t1 = _mm256_shuffle_ps::<0b10_01_11_10>(b, c);
    let x = _mm256_shuffle_ps::<0b10_00_11_00>(a, t1);
    let y = _mm256_shuffle_ps::<0b11_01_10_00>(t0, t1);
    let z = _mm256_shuffle_ps::<0b11_00_11_01>(t0, c);
    let one = _mm256_set1_ps(1.);
    let zero = _mm256_setzero_ps();
    let square = |v| _mm256_mul_ps(v, v);
    let len2 = _mm256_add_ps(_mm256_add_ps(square(x), square(y)), square(z));
    // Keep the scalar order of operations, division and fallback to +Z.
    let inv = _mm256_div_ps(one, _mm256_sqrt_ps(len2));
    let valid = _mm256_and_ps(
        _mm256_cmp_ps::<_CMP_GT_OQ>(inv, zero),
        _mm256_cmp_ps::<_CMP_LT_OQ>(inv, _mm256_set1_ps(f32::INFINITY)),
    );
    let pack = |v, fallback| {
        let v = _mm256_blendv_ps(fallback, _mm256_mul_ps(v, inv), valid);
        let v = _mm256_min_ps(one, _mm256_max_ps(_mm256_set1_ps(-1.), v));
        let t = _mm256_cvttps_epi32(_mm256_mul_ps(v, _mm256_set1_ps(254.)));
        // As in packed_normals, round half steps away from zero.
        let bias = _mm256_cmpgt_epi32(t, _mm256_set1_epi32(-1));
        _mm256_srai_epi32::<1>(_mm256_sub_epi32(t, bias))
    };
    let xy = _mm256_packs_epi32(pack(x, zero), pack(y, zero));
    let z0 = _mm256_packs_epi32(pack(z, one), _mm256_setzero_si256());
    let bytes = _mm256_packs_epi16(xy, z0);
    // Each 128-bit lane contains XXXX YYYY ZZZZ 0000.
    let order = _mm256_broadcastsi128_si256(_mm_setr_epi8(0, 4, 8, 12, 1, 5, 9, 13, 2, 6, 10, 14, 3, 7, 11, 15));
    let packed = _mm256_shuffle_epi8(bytes, order);
    // SAFETY: both types hold 32 bytes and accept every bit pattern.
    unsafe { std::mem::transmute::<__m256i, [[i8; 4]; 8]>(packed) }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
fn static_vertex_batches(f: &MeshFace, min: &mut Vec3, max: &mut Vec3, batches: &mut Vec<[Vertex; 4]>) {
    let positions = f.positions.as_chunks::<8>().0;
    let normals = f.normals.as_chunks::<8>().0;
    let uvs = f.uvs.as_chunks::<8>().0;
    for ((p, n), uv) in positions.iter().zip(normals).zip(uvs) {
        let codes = packed_normals_8(*n);
        // Keep the input order for ties, signed zeros and NaNs.
        for &v in p {
            let v = Vec3::from_array(v);
            *min = min.min(v);
            *max = max.max(v);
        }
        for start in [0, 4] {
            batches.push(std::array::from_fn(|j| {
                let i = start + j;
                Vertex {
                    pos: p[i],
                    normal: codes[i],
                    uv: uv[i],
                }
            }));
        }
    }
}

/// Handle groups of four, including the end of a wider run. P18 writes
/// individual vertices to the output, P26 writes a whole group per push.
#[inline(always)]
fn groups_of_four<const FAST: bool>(
    f: &MeshFace,
    start: usize,
    transform: Transform,
    min: &mut Vec3,
    max: &mut Vec3,
    mut emit: impl FnMut([Vertex; 4]),
) {
    let positions = f.positions[start..].as_chunks::<4>().0;
    let normals = f.normals[start..].as_chunks::<4>().0;
    let uvs = f.uvs[start..].as_chunks::<4>().0;
    for ((p, n), uv) in positions.iter().zip(normals).zip(uvs) {
        let mut p = p.map(Vec3::from_array);
        let mut n = n.map(Vec3::from_array);
        if let Some((m, nm)) = transform {
            p = p.map(|x| m.transform_point3(x));
            n = n.map(|x| nm * x);
        }
        let codes = packed_normals::<FAST>(n);
        // Preserve the original order for ties, signed zeros and NaNs.
        for v in p {
            *min = min.min(v);
            *max = max.max(v);
        }
        let batch: [Vertex; 4] = std::array::from_fn(|i| Vertex {
            pos: p[i].to_array(),
            normal: codes[i],
            uv: uv[i],
        });
        emit(batch);
    }
}

// Keep the main four-wide loop separate so there is no transform check
// in the loop on CPUs without AVX2. The caller handles the scalar tail.
#[inline(never)]
fn static_vertex_batches_4(f: &MeshFace, min: &mut Vec3, max: &mut Vec3, batches: &mut Vec<[Vertex; 4]>) {
    groups_of_four::<true>(f, 0, None, min, max, |group| batches.push(group));
}

#[inline(always)]
fn p26_batches<const WIDE: bool>(
    f: &MeshFace,
    transform: Transform,
    min: &mut Vec3,
    max: &mut Vec3,
    static_batches: impl FnOnce(&mut Vec3, &mut Vec3, &mut Vec<[Vertex; 4]>),
) -> (Vec<Vertex>, usize) {
    let count = f.positions.len();
    let mut batches = Vec::with_capacity(count.div_ceil(4));
    if count >= 32 && transform.is_none() {
        static_batches(min, max, &mut batches);
    }
    let start = batches.len() * 4;
    groups_of_four::<true>(f, start, transform, min, max, |group| batches.push(group));
    (batches.into_flattened(), if WIDE { start } else { 0 })
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
fn vertex_batches_avx2(f: &MeshFace, transform: Transform, min: &mut Vec3, max: &mut Vec3) -> (Vec<Vertex>, usize) {
    p26_batches::<true>(f, transform, min, max, |lo, hi, batches| static_vertex_batches(f, lo, hi, batches))
}

fn batches(f: &MeshFace, transform: Transform, min: &mut Vec3, max: &mut Vec3, mode: Mode) -> (Vec<Vertex>, usize) {
    let count = f.positions.len();
    if mode == Mode::Scalar || f.normals.len() != count || f.uvs.len() != count {
        return (Vec::with_capacity(count), 0);
    }
    if mode == Mode::P18 {
        let mut verts = Vec::with_capacity(count);
        groups_of_four::<false>(f, 0, transform, min, max, |group| verts.extend_from_slice(&group));
        return (verts, 0);
    }
    #[cfg(target_arch = "x86_64")]
    if mode == Mode::Auto && std::is_x86_feature_detected!("avx2") {
        // SAFETY: this is the only entry into the specialized implementation.
        return unsafe { vertex_batches_avx2(f, transform, min, max) };
    }
    p26_batches::<false>(f, transform, min, max, |lo, hi, batches| {
        static_vertex_batches_4(f, lo, hi, batches)
    })
}

pub(super) fn mesh_vertices(
    f: &MeshFace,
    shared: &aurora_mesh::build::Shared,
    bounds: &mut aurora_mesh::build::Bounds,
    out: &mut Vec<Vertex>,
) -> bool {
    let path = mode();
    if path != Mode::Auto {
        // Explicit A/B diagnostics with the older packing kernels.
        let transform = shared.matrix().map(|m| (m, glam::Mat3::from_mat4(m).inverse().transpose()));
        let Some(v) = prepare(f, transform, &mut bounds.min, &mut bounds.max, path) else {
            return false;
        };
        *out = v;
        return true;
    }
    let start = crate::deep_profile::timer();
    let drawn = shared.vertices_into(f, bounds, out);
    if drawn && start.is_some() {
        let wide = aurora_mesh::cpu::path() >= aurora_mesh::cpu::Path::Avx;
        crate::deep_profile::mesh_vertices_prepared(start, out.len(), 0, if wide { out.len() } else { 0 });
    }
    drawn
}

fn prepare(f: &MeshFace, transform: Transform, min: &mut Vec3, max: &mut Vec3, mode: Mode) -> Option<Vec<Vertex>> {
    let count = f.positions.len();
    if count == 0 || f.indices.len() < 3 || count > 65536 {
        return None;
    }
    let start = crate::deep_profile::timer();
    let (mut verts, wide) = batches(f, transform, min, max, mode);
    // Tail, missing attributes or the scalar comparison run.
    let batched = verts.len();
    for i in batched..count {
        let mut v = Vec3::from_array(f.positions[i]);
        let mut n = f.normals.get(i).map(|n| Vec3::from_array(*n)).unwrap_or(Vec3::Z);
        if let Some((m, nm)) = transform {
            v = m.transform_point3(v);
            n = nm * n;
        }
        let n = n.normalize_or(Vec3::Z);
        *min = min.min(v);
        *max = max.max(v);
        let uv = f.uvs.get(i).copied().unwrap_or([0.0, 0.0]);
        verts.push(Vertex::new(v.to_array(), n.to_array(), uv));
    }

    crate::deep_profile::mesh_vertices_prepared(start, batched, count - batched, wide);
    Some(verts)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn four_vertex_normals_match_the_renderer() {
        let scalar = |n: Vec3| Vertex::new([0.; 3], n.normalize_or(Vec3::Z).to_array(), [0.; 2]).normal;
        let mut state = 0x75af4e9bu32;
        let specials = [Vec3::ZERO, -Vec3::Z, Vec3::splat(f32::NAN), Vec3::splat(f32::INFINITY)];
        assert_eq!(packed_normals::<true>(specials), specials.map(scalar));
        for id in 0..4096 {
            let lanes = std::array::from_fn(|_| {
                Vec3::from_array(std::array::from_fn(|_| {
                    state = state.wrapping_mul(1664525).wrapping_add(1013904223);
                    if id % 2 == 0 {
                        f32::from_bits(state)
                    } else {
                        state as i32 as f32 * (1.0 / 2147483648.)
                    }
                }))
            });
            assert_eq!(packed_normals::<true>(lanes), lanes.map(scalar));
            assert_eq!(packed_normals::<false>(lanes), lanes.map(scalar));
            #[cfg(target_arch = "x86_64")]
            if std::is_x86_feature_detected!("avx2") {
                let eight = std::array::from_fn(|i| if i < 4 { lanes[i] } else { -lanes[7 - i] });
                // SAFETY: this test is guarded by the same runtime check as the dispatcher.
                let got = unsafe { packed_normals_8(eight.map(|v| v.to_array())) };
                assert_eq!(got, eight.map(scalar));
            }
        }
        for i in -127..127 {
            let half = (2 * i + 1) as f32 / 254.;
            let n = |x: f32| Vec3::new(x, (1. - x * x).sqrt(), -0.);
            let lanes = [n(half.next_down()), n(half), n(half.next_up()), Vec3::Z];
            assert_eq!(packed_normals::<true>(lanes), lanes.map(scalar));
        }
    }

    #[test]
    fn vertex_batches_preserve_bounds_uvs_and_short_streams() {
        let transform = glam::Mat4::from_rotation_x(0.37) * glam::Mat4::from_scale(Vec3::new(0.75, 4., 1.2));
        for count in (3usize..16).chain(31..=42) {
            for (short_normals, short_uvs) in [(false, false), (true, false), (false, true), (true, true)] {
                let mut f = aurora_assets::MeshFace {
                    positions: (0..count)
                        .map(|i| [-(i as f32), if i % 2 == 0 { 0. } else { -0. }, (i as f32).sin()])
                        .collect(),
                    normals: (0..count).map(|i| [0.31, i as f32 - 4.0, -0.5]).collect(),
                    uvs: (0..count).map(|i| [i as f32 / 16.0, -(i as f32)]).collect(),
                    indices: vec![0, 1, 2],
                    ..Default::default()
                };
                if short_normals {
                    f.normals.truncate(count - 1);
                }
                if short_uvs {
                    f.uvs.clear();
                }
                for xform in [None, Some(transform)] {
                    for path in [Mode::P18, Mode::Four, Mode::Auto] {
                        let nm = xform.map(|m| glam::Mat3::from_mat4(m).inverse().transpose());
                        let mut lo = Vec3::splat(f32::MAX);
                        let mut hi = Vec3::splat(f32::MIN);
                        let vertices = prepare(&f, xform.zip(nm), &mut lo, &mut hi, path).unwrap();
                        assert_eq!(vertices.len(), count);
                        let mut min = Vec3::splat(f32::MAX);
                        let mut max = Vec3::splat(f32::MIN);
                        for (i, v) in vertices.iter().enumerate() {
                            let p = Vec3::from_array(f.positions[i]);
                            let p = xform.map_or(p, |m| m.transform_point3(p));
                            let n = f.normals.get(i).map(|n| Vec3::from_array(*n)).unwrap_or(Vec3::Z);
                            let expected = Vertex::new(
                                p.to_array(),
                                nm.map_or(n, |m| m * n).normalize_or(Vec3::Z).to_array(),
                                f.uvs.get(i).copied().unwrap_or_default(),
                            );
                            assert_eq!(v.pos.map(f32::to_bits), expected.pos.map(f32::to_bits));
                            assert_eq!(v.normal, expected.normal);
                            assert_eq!(v.uv.map(f32::to_bits), expected.uv.map(f32::to_bits));
                            min = min.min(p);
                            max = max.max(p);
                        }
                        assert_eq!(lo.to_array().map(f32::to_bits), min.to_array().map(f32::to_bits));
                        assert_eq!(hi.to_array().map(f32::to_bits), max.to_array().map(f32::to_bits));
                    }
                }
            }
        }
    }

    #[test]
    fn dispatch_and_tail_counts_match_the_actual_input() {
        let m = glam::Mat4::from_rotation_z(-0.3) * glam::Mat4::from_scale(Vec3::new(1.5, 0.5, 3.));
        let transform = Some((m, glam::Mat3::from_mat4(m).inverse().transpose()));
        for count in [
            0, 3, 7, 8, 15, 16, 31, 32, 33, 34, 35, 36, 37, 38, 39, 40, 63, 64, 65, 1027, 65536, 65537,
        ] {
            let f = MeshFace {
                positions: (0..count)
                    .map(|i| [-(i as f32), if i % 2 == 0 { 0. } else { -0. }, (i as f32 * 0.03).sin()])
                    .collect(),
                normals: (0..count)
                    .map(|i| match i % 7 {
                        0 => [0.; 3],
                        1 => [0., f32::INFINITY, 0.],
                        _ => [i as f32, -0.75, 0.01],
                    })
                    .collect(),
                uvs: (0..count).map(|i| [i as f32, -0.]).collect(),
                indices: vec![0, 1, 2],
                ..Default::default()
            };
            for trans in [None, transform] {
                let mut a = Vec3::splat(f32::MAX);
                let mut b = Vec3::splat(f32::MIN);
                let reference = prepare(&f, trans, &mut a, &mut b, Mode::Scalar);
                assert_eq!(reference.is_some(), (1..=65536).contains(&count));
                for path in [Mode::P18, Mode::Four, Mode::Auto] {
                    let mut lo = Vec3::splat(f32::MAX);
                    let mut hi = Vec3::splat(f32::MIN);
                    let actual = prepare(&f, trans, &mut lo, &mut hi, path);
                    assert_eq!(lo.to_array().map(f32::to_bits), a.to_array().map(f32::to_bits));
                    assert_eq!(hi.to_array().map(f32::to_bits), b.to_array().map(f32::to_bits));
                    assert_eq!(actual.as_ref().map(Vec::len), reference.as_ref().map(Vec::len));
                    for (v, w) in actual.iter().flatten().zip(reference.iter().flatten()) {
                        assert_eq!(v.pos.map(f32::to_bits), w.pos.map(f32::to_bits));
                        assert_eq!(v.normal, w.normal);
                        assert_eq!(v.uv.map(f32::to_bits), w.uv.map(f32::to_bits));
                    }
                    if actual.is_some() {
                        let (groups, wide) = batches(&f, trans, &mut lo, &mut hi, path);
                        assert_eq!(groups.len(), count / 4 * 4);
                        #[cfg(target_arch = "x86_64")]
                        let enabled = std::is_x86_feature_detected!("avx2");
                        #[cfg(not(target_arch = "x86_64"))]
                        let enabled = false;
                        let use_wide = enabled && path == Mode::Auto && trans.is_none() && count >= 32;
                        assert_eq!(wide, if use_wide { count / 8 * 8 } else { 0 });
                    }
                }
            }
        }
    }
}

//! Aurora P16 with P26 updates, an altered SIMD implementation based on Bevy MikkTSpace
//! 1.0.0. The original copyright and license notices are in mod legacy.
//! The caller retains the original inputs for the reference fallback.
//! The compatibility target is the packed GPU vertex stream, including
//! source and split order. This does not expose unquantized tangents.

use super::{Vec2, Vec3, Vertex, Welded, pack_tangent};
#[inline(always)]
fn norm(v: Vec3) -> Vec3 {
    if v.abs().max_element() > f32::MIN_POSITIVE {
        v * v.length().recip()
    } else {
        v
    }
}
#[inline(always)]
fn project(a: Vec3, n: Vec3) -> Vec3 {
    a - n * n.dot(a)
}
#[derive(Clone, Copy, Default)]
struct Acc {
    sum: Vec3,
    s0: Vec3,
    t0: Vec3,
    hand: i8,
}
// MikkTSpace welds identical position/normal/UV triples for the
// derivative evaluation. Retain the original indices for final welding.
// Ordinary indexed meshes do not need a remapping allocation.
fn canonical(p: &[Vec3], n: &[Vec3], uv: &[[f32; 2]], base: &[Vertex]) -> Result<Option<Vec<u16>>, usize> {
    let mut remap: Option<Vec<u16>> = None;
    let size = (p.len() * 2).next_power_of_two();
    let mut keys = vec![u16::MAX; size];
    for (i, &[s, t]) in uv.iter().enumerate() {
        let hash = ((s + 0.).to_bits().wrapping_mul(0x9e3779b9) ^ (t + 0.).to_bits().wrapping_mul(0x85ebca6b))
            ^ (p[i].z + 0.).to_bits().wrapping_mul(0x27d4eb2d)
            ^ (p[i].x + 0.).to_bits().wrapping_mul(0xc2b2ae35)
            ^ (p[i].y + 0.).to_bits().wrapping_mul(0x165667b1);
        let mut h = (hash ^ hash >> 16) as usize & (size - 1);
        for k in 0..=32 {
            let j = keys[h] as usize;
            if j == 65535 {
                keys[h] = i as u16;
                break;
            }
            if p[j] == p[i] && uv[j] == uv[i] && n[j] == n[i] {
                // The legacy weld uses component equality, including ±0.
                // For packing we also need the same uploaded normal.
                if base[i].normal != base[j].normal {
                    return Err(12);
                }
                remap.get_or_insert_with(|| (0..p.len() as u16).collect())[i] = j as u16;
                break;
            }
            if k == 32 {
                return Err(13);
            }
            h = (h + 1) & (size - 1);
        }
    }
    Ok(remap)
}
fn regular(ix: &[u16], nv: usize, uv: &[[f32; 2]]) -> Option<usize> {
    let w = *ix.get(5)? as usize;
    if w < 2 || w >= nv || !nv.is_multiple_of(w) || ix.len() != 6 * (w - 1) * (nv / w - 1) {
        return None;
    }
    for j in 0..(nv / w - 1) {
        for (i, t) in ix[j * (w - 1) * 6..(j + 1) * (w - 1) * 6].as_chunks::<6>().0.iter().enumerate() {
            let a = (j * w + i) as u16;
            let d = a + w as u16;
            if *t != [a, a + 1, d + 1, a, d + 1, d] {
                return None;
            }
        }
    }
    for k in 1..nv {
        if k % w != 0 {
            if uv[k][0] <= uv[k - 1][0] || uv[k][1] != uv[k - 1][1] {
                return None;
            }
        } else if uv[k][1] <= uv[k - 1][1] {
            return None;
        }
    }
    Some(w)
}
// A subnormal squared projection can yield a vector substantially longer
// than one after normalization. In that case testing against the first
// corner cannot rule out opposite directions within the fan. Let precise
// check all pairs. The unnormalized T dot also excludes tiny projections.
const UNIT_LIMIT: f32 = 1.00001;

#[inline(always)]
fn compatible(acc: &Acc, s: Vec3, t: Vec3) -> bool {
    acc.s0.dot(s) > 0.01 && acc.t0.dot(t) > 0.01 && acc.s0.length_squared() <= UNIT_LIMIT && s.length_squared() <= UNIT_LIMIT
}

#[inline(always)]
fn step(slow: &mut bool, acc: &mut Acc, n: Vec3, a: Vec3, b: Vec3, s: Vec3, t: Vec3, hand: i8) -> bool {
    let ss = norm(project(s, n));
    let tt = project(t, n);
    if acc.hand == 0 {
        acc.s0 = ss;
        acc.t0 = tt;
        acc.hand = hand;
    } else if acc.hand != hand || !compatible(acc, ss, tt) {
        acc.hand = 2;
        *slow = true;
        return true;
    }
    let v = norm(project(a, n));
    let w = norm(project(b, n));
    let angle = (v.dot(w).clamp(-1., 1.) as f64).acos() as f32;
    acc.sum += ss * angle;
    true
}
// A failed guard never mutates the input. The caller must pass the
// original data to Bevy MikkTSpace, including for unsupported topology.
pub(super) fn attempt(f: &aurora_assets::MeshFace, base: &[Vertex], bind: Option<glam::Mat4>, scale: Vec3) -> Result<Welded, usize> {
    #[cfg(any(target_arch = "x86_64", target_arch = "x86"))]
    if std::is_x86_feature_detected!("avx2") {
        // SAFETY: the AVX2 variant is entered only after runtime detection.
        return unsafe { attempt_avx2(f, base, bind, scale) };
    }
    attempt_inner(f, base, bind, scale)
}

#[cfg(any(target_arch = "x86_64", target_arch = "x86"))]
#[target_feature(enable = "avx2")]
unsafe fn attempt_avx2(f: &aurora_assets::MeshFace, base: &[Vertex], bind: Option<glam::Mat4>, scale: Vec3) -> Result<Welded, usize> {
    attempt_inner(f, base, bind, scale)
}
#[inline(always)]
fn attempt_inner(f: &aurora_assets::MeshFace, base: &[Vertex], bind: Option<glam::Mat4>, scale: Vec3) -> Result<Welded, usize> {
    let nv = f.positions.len();
    let ix = &f.indices;
    if nv == 0
        || nv > 65535
        || ix.len() < 3
        || !ix.len().is_multiple_of(3)
        || f.normals.len() != nv
        || f.uvs.len() != nv
        || base.len() != nv
        || bind.is_some_and(|m| !m.is_finite())
        || !scale.is_finite()
        || scale.min_element() <= 0.
    {
        return Err(1);
    }
    let mut p: Vec<_> = f.positions.iter().map(|&x| Vec3::from_array(x) * scale).collect();
    let mut n: Vec<_> = f
        .normals
        .iter()
        .map(|&x| (Vec3::from_array(x) / scale).normalize_or_zero())
        .collect();
    let uv = &f.uvs;
    // Ordered comparisons reject both infinities and NaNs. A reduction
    // over the stream avoids a branch per component on valid faces.
    fn bounded(src: &[f32], limit: f32) -> bool {
        let (groups, tail) = src.as_chunks::<4>();
        let m = Vec4::splat(limit);
        let mut valid = Vec4::ZERO.cmple(m);
        for &group in groups {
            valid &= Vec4::from_array(group).abs().cmple(m);
        }
        valid.all() && tail.iter().all(|x| x.abs() <= limit)
    }
    let valid_p = p.iter().fold(true, |ok, v| ok & v.abs().cmple(Vec3::splat(1e8)).all());
    let valid_uv = bounded(uv.as_flattened(), 1e8);
    let valid_n = bounded(f.normals.as_flattened(), f32::MAX);
    if !(valid_p & valid_uv & valid_n) {
        return Err(2);
    }
    let grid = regular(ix, nv, uv);
    if grid.is_none() {
        if ix.iter().copied().max().is_some_and(|id| id as usize >= nv) {
            return Err(3);
        }
        if let Some(mut map) = canonical(&p, &n, uv, base)? {
            // Compress before building adjacency. Canonical indices
            // always precede their duplicates, so p and n compact in place.
            let mut cc = Vec::with_capacity(nv);
            let mut bb = Vec::with_capacity(nv);
            for j in 0..nv {
                let root = map[j] as usize;
                if root == j {
                    let k = cc.len();
                    p[k] = p[j];
                    n[k] = n[j];
                    cc.push(uv[j]);
                    bb.push(base[j]);
                    map[j] = k as u16;
                } else {
                    map[j] = map[root];
                }
            }
            p.truncate(cc.len());
            n.truncate(cc.len());
            let ids: Vec<_> = ix.iter().map(|&v| map[v as usize]).collect();
            let blocked = ambiguous(&p, &ids, None, &|edges| redundant(&p, &ids, &n, &cc, &bb, bind, scale, edges))?;
            let merged = irregular(&p, &n, &cc, &ids, &bb, bind, scale, &blocked)?;
            // No index is reused in an expanded triangle list. Preserve
            // every source and skip the table that normally tracks splits.
            if ix.len() == nv && ix.iter().enumerate().all(|(i, &v)| v as usize == i) {
                let mut vertices = base.to_vec();
                for (v, &idx) in vertices.iter_mut().zip(&merged.indices) {
                    v.normal[3] = merged.vertices[idx as usize].normal[3];
                }
                return Ok(Welded {
                    vertices,
                    indices: ix.to_vec(),
                    sources: ix.to_vec(),
                });
            }
            let bytes: Vec<_> = merged
                .indices
                .iter()
                .map(|&idx| merged.vertices[idx as usize].normal[3] as u8)
                .collect();
            return super::weld_packed(base, ix, &bytes).ok_or(14);
        }
    }
    let blocked = ambiguous(&p, ix, grid, &|edges| redundant(&p, ix, &n, uv, base, bind, scale, edges))?;
    let Some(w) = grid else {
        return irregular(&p, &n, uv, ix, base, bind, scale, &blocked);
    };
    let mut slow = false;
    let mut accum = vec![Acc::default(); nv];
    let (mut bottom, mut top) = (0, 0);

    let tri_list = ix.as_chunks::<3>().0;
    let mut num = 0;
    let aligned = (w - 1).is_multiple_of(4);
    // For new widths only replace complete SIMD quartets. A partial row
    // ending at a pole or requiring precise evaluation uses the old path.
    let tail = cfg!(all(target_arch = "x86_64", target_os = "windows")) && w >= 14 && tri_list.len().is_multiple_of(4);
    if w >= 5 && (aligned || tail) {
        let processed = if aligned {
            grid_strip::<false>(&p, &n, uv, w, &mut accum, &mut slow)
        } else {
            grid_strip::<true>(&p, &n, uv, w, &mut accum, &mut slow)
        };
        if let Some(done) = processed {
            num = done;
        } else {
            accum.fill(Acc::default());
            slow = false;
        }
    }
    while num < tri_list.len() {
        if num + 4 <= tri_list.len()
            && num % 4 == 0
            && quartet(&p, &n, uv, tri_list[num..num + 4].try_into().unwrap(), &mut accum, &mut slow)
        {
            num += 4;
            continue;
        }
        let tri = tri_list[num];
        num += 1;
        let num = num - 1;
        let [i, j, k] = tri.map(usize::from);
        let [a, b, c] = [p[i], p[j], p[k]];
        if a == b || b == c || c == a {
            if num < 2 * (w - 1) && num % 2 == 0 && a == b {
                bottom += 1;
            } else if num >= ix.len() / 3 - 2 * (w - 1) && num % 2 == 1 && b == c {
                top += 1;
            } else {
                return Err(4);
            }
            continue;
        }
        let [u, v, w] = tri.map(|q| Vec2::from_array(uv[q as usize]));
        let d = v - u;
        let e = w - u;
        let area = d.perp_dot(e);
        if !(area.abs() > 1e-20 && area.abs() < 1e15) {
            return Err(5);
        }
        let hand = if area > 0. { 1i8 } else { -1 };
        let ab = b - a;
        let ac = c - a;
        let bc = c - b;
        let s = ab * e.y - ac * d.y;
        let t = ac * d.x - ab * e.x;
        if s.length_squared() < 1e-25 || t.length_squared() < 1e-25 {
            return Err(6);
        }
        let s = norm(s) * hand as f32;
        let t = norm(t) * hand as f32;
        if !step(&mut slow, &mut accum[i], n[i], ab, ac, s, t, hand)
            || !step(&mut slow, &mut accum[j], n[j], bc, -ab, s, t, hand)
            || !step(&mut slow, &mut accum[k], n[k], -ac, -bc, s, t, hand)
        {
            return Err(8);
        }
    }
    if (bottom > 0 && bottom != w - 1) || (top > 0 && top != w - 1) || nv / w < 2 + (bottom > 0) as usize + (top > 0) as usize {
        return Err(9);
    }

    for &(i, j) in &blocked {
        accum[i as usize].hand = 2;
        accum[j as usize].hand = 2;
        slow = true;
    }
    if slow {
        return precise(&p, &n, uv, ix, base, bind, scale, &accum, &blocked);
    }
    emit_unsplit(ix, base, &accum, scale, bind)
}

// Pack four tangents in original order. Use scalar atan2 for
// ambiguous angles and reject the batch if a vector needs normalize_or.
#[inline(always)]
fn pack_four(base: &[Vertex], acc: &[Acc], scale: Vec3, bind: Option<glam::Mat4>) -> Option<[i8; 4]> {
    let lanes = [0, 1, 2, 3];
    let hands = lanes.map(|i| acc[i].hand);
    if hands.iter().any(|&h| h != 1 && h != -1) {
        return None;
    }
    let check = |v: V| {
        let q = v.dot(v);
        (q.cmpgt(Vec4::ZERO).all() && q.is_finite()).then(|| v.mul(Vec4::ONE / q.sqrt()))
    };
    let t = check(V::from(lanes.map(|i| acc[i].sum)))?;
    let mut t = check(V(t.0 * scale.x, t.1 * scale.y, t.2 * scale.z))?;
    if let Some(m) = bind {
        let transform = |k: usize| t.2 * m.z_axis[k] + (t.1 * m.y_axis[k] + t.0 * m.x_axis[k]);
        t = check(V(transform(0), transform(1), transform(2)))?;
    }
    let unpack = |k: usize| (Vec4::from_array(lanes.map(|i| base[i].normal[k] as f32)) / 127.).max(Vec4::NEG_ONE);
    let V(nx, ny, nz) = check(V(unpack(0), unpack(1), unpack(2)))?;
    let s = Vec4::select(nz.cmpge(Vec4::ZERO), Vec4::ONE, Vec4::NEG_ONE);
    let a = Vec4::NEG_ONE / (s + nz);
    let b = nx * ny * a;
    let x = t.dot(V(Vec4::ONE + s * nx * nx * a, s * b, -s * nx));
    let y = t.dot(V(b, s + ny * ny * a, -ny));
    // Reduce atan2 to |u| <= tan(pi/8), where the next term
    // of the alternating series is bounded by 0.415^13/13 < 9e-7.
    // Fall back within 49 microradians of every code boundary.
    use std::f32::consts::{FRAC_PI_2, FRAC_PI_4, PI, TAU};
    let (a, b) = (x.abs(), y.abs());
    let z = a.min(b) / a.max(b);
    let mid = z.cmpgt(Vec4::splat(0.41421357));
    let u = Vec4::select(mid, (z - Vec4::ONE) / (z + Vec4::ONE), z);
    let r = u * u;
    let s = r * r;
    let c0 = Vec4::ONE - r * (1. / 3.);
    let c1 = Vec4::splat(1. / 5.) - r * (1. / 7.);
    let c2 = Vec4::splat(1. / 9.) - r * (1. / 11.);
    let phi = u * (c0 + s * (c1 + s * c2));
    let phi = Vec4::select(mid, phi + Vec4::splat(FRAC_PI_4), phi);
    let phi = Vec4::select(a.cmplt(b), Vec4::splat(FRAC_PI_2) - phi, phi);
    let phi = Vec4::select(x.cmplt(Vec4::ZERO), Vec4::splat(PI) - phi, phi);
    let turn = Vec4::select(y.cmplt(Vec4::ZERO), Vec4::splat(TAU) - phi, phi);
    let twice = Vec4::select((x * x + y * y).cmpgt(Vec4::splat(1e-12)), turn / TAU * 254., Vec4::ZERO);
    Some(lanes.map(|i| {
        let w = twice[i] as i32;
        let step = if (twice[i] - (w | 1) as f32).abs() > 0.002 && x[i] * x[i] + y[i] * y[i] > 1e-8 {
            ((w + 1) >> 1) % 127
        } else {
            return packed(base[i], norm(acc[i].sum), hands[i], scale, bind);
        };
        hands[i] * (step + 1) as i8
    }))
}
#[inline(always)]
fn pack_batch(base: &[Vertex], acc: &[Acc], scale: Vec3, bind: Option<glam::Mat4>) -> Vec<i8> {
    let mut first = Vec::with_capacity(base.len());
    let mut j = 0;
    while j < base.len() {
        if j + 4 <= base.len()
            && let Some(bytes) = pack_four(&base[j..j + 4], &acc[j..j + 4], scale, bind)
        {
            first.extend_from_slice(&bytes);
            j += 4;
            continue;
        }
        let a = acc[j];
        first.push(match a.hand {
            0 => packed(base[j], Vec3::X, -1, scale, bind),
            2 => 0,
            hand => packed(base[j], norm(a.sum), hand, scale, bind),
        });
        j += 1;
    }
    first
}

// Preserve first-encounter order without a hash table when there are no splits.
#[inline(always)]
fn emit_unsplit(ix: &[u16], base: &[Vertex], accum: &[Acc], scale: Vec3, bind: Option<glam::Mat4>) -> Result<Welded, usize> {
    let first = pack_batch(base, accum, scale, bind);
    let nv = base.len();
    let mut out = Welded {
        vertices: Vec::with_capacity(nv),
        indices: Vec::with_capacity(ix.len()),
        sources: Vec::with_capacity(nv),
    };
    let mut remap = vec![u16::MAX; nv];
    for &src in ix {
        let a = src as usize;
        if remap[a] == u16::MAX {
            let mut v = base[a];
            v.normal[3] = first[a];
            remap[a] = out.vertices.len() as u16;
            out.vertices.push(v);
            out.sources.push(src);
        }
        out.indices.push(remap[a]);
    }
    Ok(out)
}

#[derive(Default, Copy, Clone)]
struct Corner {
    next: u16,
    prev: u16,
    index: u32,
    s: Vec3,
    t: Vec3,
    weight: Vec3,
    hand: i8,
}
#[inline]
fn packed(v: Vertex, mut t: Vec3, hand: i8, scale: Vec3, bind: Option<glam::Mat4>) -> i8 {
    t = (t * scale).normalize_or(Vec3::X);
    if let Some(m) = bind {
        t = m.transform_vector3(t).normalize_or(Vec3::X);
    }
    pack_tangent(v.normal, t.to_array(), hand as f32)
}
// Evaluate only the remaining corners, in original triangle order. The
// usual UV mirror split can be made without building a global edge table.
fn precise(
    p: &[Vec3],
    n: &[Vec3],
    uv: &[[f32; 2]],
    ix: &[u16],
    base: &[Vertex],
    bind: Option<glam::Mat4>,
    scale: Vec3,
    acc: &[Acc],
    blocked: &[(u16, u16)],
) -> Result<Welded, usize> {
    let mut first = pack_batch(base, acc, scale, bind);
    let mut heads = vec![0u32; p.len()];
    let mut pool = Vec::with_capacity(128);
    pool.push((0u32, 0u32));
    let mut bytes = vec![0u8; ix.len()];
    let mut splits = false;
    for (i, &v) in ix.iter().enumerate().rev() {
        let j = v as usize;
        if acc[j].hand == 2 {
            pool.push((i as u32, heads[j]));
            heads[j] = (pool.len() - 1) as u32;
        }
    }
    let mut cs = [Corner::default(); 48];
    for j in 0..p.len() {
        let mut h = heads[j] as usize;
        if acc[j].hand != 2 {
            continue;
        }
        let mut len = 0;
        while h != 0 {
            let idx = pool[h].0 as usize;
            h = pool[h].1 as usize;
            let block = idx / 3 * 3;
            let [ia, ib, ic] = [ix[block], ix[block + 1], ix[block + 2]].map(usize::from);
            let [a, b, c] = [p[ia], p[ib], p[ic]];
            if a == b || b == c || c == a {
                continue;
            }
            if len >= cs.len() {
                return Err(7);
            }
            let next = ix[block + (idx + 1) % 3];
            let prev = ix[block + (idx + 2) % 3];
            for v in &cs[..len] {
                if v.next == next || v.prev == prev {
                    return Err(10);
                }
            }
            let [u, v, w] = [ia, ib, ic].map(|q| Vec2::from_array(uv[q]));
            let d = v - u;
            let e = w - u;
            let area = d.perp_dot(e);
            if !(area.abs() > 1e-20 && area.abs() < 1e15) {
                return Err(5);
            }
            let sign = if area > 0. { 1i8 } else { -1 };
            let ab = b - a;
            let ac = c - a;
            let s = ab * e.y - ac * d.y;
            let t = ac * d.x - ab * e.x;
            if s.length_squared() < 1e-25 || t.length_squared() < 1e-25 {
                return Err(6);
            }
            let sn = norm(project(norm(s) * sign as f32, n[j]));
            let tn = norm(project(norm(t) * sign as f32, n[j]));
            let e0 = norm(project(p[next as usize] - p[j], n[j]));
            let e1 = norm(project(p[prev as usize] - p[j], n[j]));
            let angle = (e0.dot(e1).clamp(-1., 1.) as f64).acos() as f32;
            cs[len] = Corner {
                next,
                prev,
                index: idx as u32,
                s: sn,
                t: tn,
                weight: sn * angle,
                hand: sign,
            };
            len += 1;
        }
        if len == 0 {
            first[j] = packed(base[j], Vec3::X, -1, scale, bind);
            continue;
        }
        let mut free = (1u64 << len) - 1;
        while free != 0 {
            let root = free.trailing_zeros() as usize;
            let hand = cs[root].hand;
            let mut queue = 1u64 << root;
            let mut group = queue;
            free &= !queue;
            while queue != 0 {
                let c = cs[queue.trailing_zeros() as usize];
                queue &= queue - 1;
                let mut other = free;
                while other != 0 {
                    let k = other.trailing_zeros() as usize;
                    other &= other - 1;
                    let v = cs[k];
                    if v.hand == hand && (c.next == v.prev || c.prev == v.next) {
                        if !blocked.is_empty() {
                            let allowed = |d: u16| !blocked.contains(&(j as u16, d)) && !blocked.contains(&(d, j as u16));
                            if !(c.next == v.prev && allowed(c.next) || c.prev == v.next && allowed(c.prev)) {
                                continue;
                            }
                        }
                        let bit = 1 << k;
                        queue |= bit;
                        group |= bit;
                        free &= !bit;
                    }
                }
            }
            let mut q = group;
            let mut shared = None;
            while q != 0 {
                let i = q.trailing_zeros() as usize;
                q &= q - 1;
                let mut same = group;
                let mut bits = group & !(1 << i);
                while bits != 0 {
                    let k = bits.trailing_zeros() as usize;
                    bits &= bits - 1;
                    if !(cs[i].s.dot(cs[k].s) > -1. && cs[i].t.dot(cs[k].t) > -1.) {
                        same &= !(1 << k);
                    }
                }
                let code = if let Some(code) = shared.filter(|_| same == group) {
                    code
                } else {
                    let mut sum = Vec3::ZERO;
                    let mut b = same;
                    while b != 0 {
                        sum += cs[b.trailing_zeros() as usize].weight;
                        b &= b - 1;
                    }
                    let c = packed(base[j], norm(sum), hand, scale, bind);
                    if same == group {
                        shared = Some(c);
                    }
                    c
                };
                if i == 0 {
                    first[j] = code;
                }
                splits |= code != first[j];
                bytes[cs[i].index as usize] = code as u8;
            }
        }
    }
    if splits {
        // Search only codes emitted for this source. The 48-corner limit
        // above bounds the chain length. Keep index 65535 available.
        let capacity = (p.len() + pool.len()).min(ix.len()).min(65536);
        let mut out = Welded {
            vertices: Vec::with_capacity(capacity),
            indices: Vec::with_capacity(ix.len()),
            sources: Vec::with_capacity(capacity),
        };
        heads.fill(u32::MAX);
        let mut links = Vec::<u32>::with_capacity(capacity);
        'corner: for (&src, byte) in ix.iter().zip(bytes) {
            let j = src as usize;
            let code = if byte == 0 { first[j] } else { byte as i8 };
            let mut k = heads[j];
            while k != u32::MAX {
                if out.vertices[k as usize].normal[3] == code {
                    out.indices.push(k as u16);
                    continue 'corner;
                }
                k = links[k as usize];
            }
            let dst = u16::try_from(out.vertices.len()).map_err(|_| 14usize)?;
            let mut v = base[j];
            v.normal[3] = code;
            links.push(heads[j]);
            heads[j] = u32::from(dst);
            out.vertices.push(v);
            out.indices.push(dst);
            out.sources.push(src);
        }
        return Ok(out);
    }
    let nv = p.len();
    let mut out = Welded {
        vertices: Vec::with_capacity(nv),
        indices: Vec::with_capacity(ix.len()),
        sources: Vec::with_capacity(nv),
    };
    let mut remap = vec![u16::MAX; nv];
    for &src in ix {
        let j = src as usize;
        if remap[j] == u16::MAX {
            let mut v = base[j];
            v.normal[3] = first[j];
            remap[j] = out.vertices.len() as u16;
            out.vertices.push(v);
            out.sources.push(src);
        }
        out.indices.push(remap[j]);
    }
    Ok(out)
}

// Indexed meshes with arbitrary triangle order. Each healthy triangle is solved
// once, and its three references go to per-vertex incidence lists.
#[derive(Clone, Copy, Default)]
struct GenLink {
    prev: u16,
    next: u16,
    link: u32,
}

// A strip between two contiguous contours advances one endpoint
// at a time. Every shared edge has opposite winding and the next strip
// begins on the previous upper contour. This proves one fan per vertex.
fn contour_strip(tris: &[[u16; 3]], nv: usize) -> bool {
    let mut a = 0usize;
    let mut b = tris[0][2] as usize;
    let mut end = b;
    if end < 2 {
        return false;
    }
    for &[i, v, k] in tris {
        if i as usize != a || k as usize != b {
            if a + 1 != end || b <= end || i as usize != end || k as usize != b + 1 {
                return false;
            }
            a = end;
            b += 1;
            end = b;
        }
        let left = v as usize == a + 1;
        if !left && v as usize != b + 1 {
            return false;
        }
        a += left as usize;
        b += (!left) as usize;
    }
    a + 1 == end && b > end && b + 1 == nv
}

// Keep the large connectivity loop out of the expanded and indexed
// callers. Inlining both copies increases register pressure on x86-64.
#[inline(never)]
fn irregular(
    p: &[Vec3],
    n: &[Vec3],
    uv: &[[f32; 2]],
    ix: &[u16],
    base: &[Vertex],
    bind: Option<glam::Mat4>,
    scale: Vec3,
    blocked: &[(u16, u16)],
) -> Result<Welded, usize> {
    let nv = p.len();
    let mut slow = false;
    let mut accum = vec![Acc::default(); nv];
    let strip = contour_strip(ix.as_chunks::<3>().0, nv);
    let mut heads = vec![u32::MAX; if strip { 0 } else { nv }];
    let mut nexts = Vec::with_capacity(if strip { 0 } else { ix.len() });

    let tri_list = ix.as_chunks::<3>().0;
    let mut num = 0;
    while num < tri_list.len() {
        if num + 4 <= tri_list.len() && quartet(p, n, uv, tri_list[num..num + 4].try_into().unwrap(), &mut accum, &mut slow) {
            if !strip {
                // A successful quartet has three distinct positions per triangle.
                // All link heads can therefore be read before any of them change.
                for &[a, b, c] in &tri_list[num..num + 4] {
                    let len = nexts.len() as u32;
                    let group = [
                        GenLink {
                            next: b,
                            prev: c,
                            link: heads[a as usize],
                        },
                        GenLink {
                            next: c,
                            prev: a,
                            link: heads[b as usize],
                        },
                        GenLink {
                            next: a,
                            prev: b,
                            link: heads[c as usize],
                        },
                    ];
                    nexts.extend_from_slice(&group);
                    heads[a as usize] = len;
                    heads[b as usize] = len + 1;
                    heads[c as usize] = len + 2;
                }
            }
            num += 4;
            continue;
        }
        let tri = tri_list[num];
        num += 1;
        let [i, j, k] = tri.map(usize::from);
        let [a, b, c] = [p[i], p[j], p[k]];
        if a == b || b == c || c == a {
            if strip {
                return Err(4);
            }
            continue;
        }
        let [u, v, w] = tri.map(|q| Vec2::from_array(uv[q as usize]));
        let d = v - u;
        let e = w - u;
        let area = d.perp_dot(e);
        if !(area.abs() > 1e-20 && area.abs() < 1e15) {
            return Err(5);
        }
        let hand = if area > 0. { 1i8 } else { -1 };
        let ab = b - a;
        let ac = c - a;
        let bc = c - b;
        let s = ab * e.y - ac * d.y;
        let t = ac * d.x - ab * e.x;
        if s.length_squared() < 1e-25 || t.length_squared() < 1e-25 {
            return Err(6);
        }
        let s = norm(s) * hand as f32;
        let t = norm(t) * hand as f32;
        if !strip {
            for x in 0..3 {
                let v = tri[x] as usize;
                nexts.push(GenLink {
                    next: tri[(x + 1) % 3],
                    prev: tri[(x + 2) % 3],
                    link: heads[v],
                });
                heads[v] = (nexts.len() - 1) as u32;
            }
        }
        step(&mut slow, &mut accum[i], n[i], ab, ac, s, t, hand);
        step(&mut slow, &mut accum[j], n[j], bc, -ab, s, t, hand);
        step(&mut slow, &mut accum[k], n[k], -ac, -bc, s, t, hand);
    }

    if !strip {
        // Each directed edge must occur only once. Testing j->next at
        // every vertex also proves the corresponding prev->j uniqueness.
        let mut incoming = vec![(u16::MAX, 0u16); nv];
        for j in 0..nv {
            if accum[j].hand == 2 {
                continue;
            } // checked in precise
            let mut h = heads[j];
            if h == u32::MAX {
                continue;
            }
            let first = nexts[h as usize];
            if first.link == u32::MAX {
                continue;
            }
            // Two incident triangles need just one shared, oppositely
            // directed edge. Two copies of an outgoing edge are invalid.
            let second = nexts[first.link as usize];
            if second.link == u32::MAX {
                if first.next == second.next {
                    return Err(10);
                }
                if first.prev != second.next && second.prev != first.next {
                    accum[j].hand = 2;
                    slow = true;
                }
                continue;
            }
            let begin = first.next;
            let mut endpoints = 0u16;
            let mut k = 0;
            while h != u32::MAX {
                let c = nexts[h as usize];
                h = c.link;
                let inc = &mut incoming[c.next as usize];
                if inc.0 == j as u16 {
                    return Err(10);
                }
                *inc = (j as u16, c.prev);
                endpoints ^= c.next ^ c.prev;
                k += 1;
            }
            // A single cycle must visit all edges before returning to begin.
            // On an open chain only its endpoints survive XOR. From the tail
            // resume at the candidate head and verify it reaches begin.
            let mut cursor = begin;
            let mut jumped = false;
            while k != 0 {
                let link = incoming[cursor as usize];
                if link.0 != j as u16 {
                    if jumped {
                        break;
                    }
                    jumped = true;
                    cursor ^= endpoints;
                    if cursor as usize >= nv {
                        break;
                    }
                    continue;
                }
                cursor = link.1;
                k -= 1;
                if cursor == begin {
                    break;
                }
            }
            if k != 0 || (jumped && cursor != begin) {
                accum[j].hand = 2;
                slow = true;
            }
        }
    }
    for &(i, j) in blocked {
        accum[i as usize].hand = 2;
        accum[j as usize].hand = 2;
        slow = true;
    }
    // Release the fan links before allocating corner and split tables.
    drop(nexts);
    drop(heads);
    if slow {
        return precise(p, n, uv, ix, base, bind, scale, &accum, blocked);
    }
    emit_unsplit(ix, base, &accum, scale, bind)
}

// The lower endpoint key of the final seam is at least the second first
// occurrence of any valid triangle. In an ordinary row-major grid the
// last boundary edge first occurs in the final two cells. Therefore only
// six vertices and the legacy spatial bins touching them can affect it.
fn ambiguous(p: &[Vec3], ix: &[u16], grid: Option<usize>, check: &impl Fn(&[(u16, u16)]) -> bool) -> Result<Vec<(u16, u16)>, usize> {
    if ix.len() > (i32::MAX as usize) / 4 {
        return Err(15);
    }
    if let Some(w) = grid {
        let n = p.len();
        if w >= 3 && n / w >= 2 && p[n - 1] != p[n - 2] && p[n - 1] != p[n - w - 2] && p[n - 2] != p[n - w - 2] {
            let reps = legacy::grid_six(p, ix, w);
            let mut last = LastEdges::new();
            // The final two quads, plus one opposing triangle at each
            // interior boundary (two above, one to the left).
            let tail = ix.len() - 12;
            let good = |offset: usize| {
                let [a, b, c] = [0, 1, 2].map(|i| p[ix[offset + i] as usize]);
                a != b && b != c && c != a
            };
            for (i, [a, b, c]) in [[0, 1, 4], [0, 4, 3], [1, 2, 5], [1, 5, 4]].into_iter().enumerate() {
                if good(tail + i * 3) {
                    last.triangle([reps[a], reps[b], reps[c]])?;
                }
            }
            if w > 3 && good(tail - 6) {
                last.add(reps[0], reps[3])?;
            }
            if n / w > 2 {
                let above = tail - 6 * (w - 1);
                if good(above + 3) {
                    last.add(reps[0], reps[1])?;
                }
                if good(above + 9) {
                    last.add(reps[1], reps[2])?;
                }
            }
            return last.finish(p, ix, check);
        }
    }
    // Each representative is a corner of one index. Each triangle can
    // contribute only one candidate to LastEdges. Fewer than three uses
    // of every index makes the final tie impossible.
    if ix.len() <= 2 * p.len() {
        let mut uses = vec![0u8; p.len()];
        if ix.iter().all(|&id| {
            let count = &mut uses[id as usize];
            *count += 1;
            *count <= 2
        }) {
            return Ok(Vec::new());
        }
    }
    let mut lazy = legacy::Resolver::new(p, ix);
    let mut last = LastEdges::new();
    for &[a, b, c] in ix.as_chunks::<3>().0.iter().rev() {
        let [i, j, k] = [a, b, c].map(usize::from);
        let x = lazy.bounds[i].1;
        let y = lazy.bounds[j].1;
        let z = lazy.bounds[k].1;
        if x.max(y).min(x.min(y).max(z)) < last.highest {
            continue;
        }
        if p[i] == p[j] || p[j] == p[k] || p[k] == p[i] {
            continue;
        }
        last.triangle([lazy.resolve(a), lazy.resolve(b), lazy.resolve(c)])?;
    }
    drop(lazy);
    last.finish(p, ix, check)
}
struct LastEdges {
    highest: u32,
    others: [u32; 96],
    count: usize,
}
impl LastEdges {
    fn new() -> Self {
        Self {
            highest: 0,
            others: [0; 96],
            count: 0,
        }
    }
    #[inline]
    fn add(&mut self, u: u32, v: u32) -> Result<(), usize> {
        let lo = u.min(v);
        if lo < self.highest {
            return Ok(());
        }
        if lo > self.highest {
            self.highest = lo;
            self.count = 0;
        }
        if self.count == self.others.len() {
            return Err(15);
        }
        self.others[self.count] = u.max(v);
        self.count += 1;
        Ok(())
    }
    #[inline]
    fn triangle(&mut self, [x, y, z]: [u32; 3]) -> Result<(), usize> {
        // Only the largest min endpoint in this triangle can ever
        // participate in the final tie since all three are distinct.
        let (lo, hi) = (x.min(y), x.max(y));
        if x == y || y == z || x == z {
            return Err(15);
        }
        self.add(hi.min(z.max(lo)), z.max(hi))
    }
    fn finish(mut self, p: &[Vec3], ix: &[u16], check: &impl Fn(&[(u16, u16)]) -> bool) -> Result<Vec<(u16, u16)>, usize> {
        if self.count < 3 {
            return Ok(vec![]);
        }
        let h = &mut self.others[..self.count];
        h.sort_unstable();
        if h[0] == h[self.count - 1] {
            return Ok(vec![]);
        }
        let mut edges = Vec::new();
        for pair in h.windows(2) {
            if pair[0] == pair[1] {
                edges.push((ix[self.highest as usize], ix[pair[0] as usize]));
            }
        }
        if edges.is_empty() || (edges.len() <= 3 && ix.len() >= 1024 && check(&edges)) {
            return Ok(vec![]);
        }
        Ok(broken_pair(p, ix, &representatives(p, ix), self.highest))
    }
}

// Prove that every possible cut of the last tie gives identical packed
// results. The only affected fans are the endpoints of the tied edges.
// Keep the full incident list of each endpoint in original triangle order.
fn redundant(
    p: &[Vec3],
    ix: &[u16],
    n: &[Vec3],
    uv: &[[f32; 2]],
    base: &[Vertex],
    bind: Option<glam::Mat4>,
    scale: Vec3,
    edges: &[(u16, u16)],
) -> bool {
    let mut ids = vec![u16::MAX; p.len()];
    let mut orig = Vec::new();
    for &(a, b) in edges {
        for v in [a, b] {
            if ids[v as usize] == u16::MAX {
                ids[v as usize] = orig.len() as u16;
                orig.push(v as usize);
            }
        }
    }
    let count = orig.len() as u16;
    let mut sub = Vec::new();
    for tri in ix.as_chunks::<3>().0 {
        if tri.iter().any(|&v| ids[v as usize] < count) {
            for &v in tri {
                let id = &mut ids[v as usize];
                if *id == u16::MAX {
                    *id = orig.len() as u16;
                    orig.push(v as usize);
                }
                sub.push(*id);
            }
            if sub.len() > 1024 {
                return false;
            }
        }
    }
    let pp: Vec<_> = orig.iter().map(|&i| p[i]).collect();
    let nn: Vec<_> = orig.iter().map(|&i| n[i]).collect();
    let uu: Vec<_> = orig.iter().map(|&i| uv[i]).collect();
    let bb: Vec<_> = orig.iter().map(|&i| base[i]).collect();
    let mut aa = vec![Acc::default(); orig.len()];
    for a in &mut aa[..count as usize] {
        a.hand = 2;
    }
    let calc = |blocked: &[(u16, u16)]| precise(&pp, &nn, &uu, &sub, &bb, bind, scale, &aa, blocked);
    let Ok(a) = calc(&[]) else {
        return false;
    };
    let mut blocked = Vec::new();
    for mask in 1..1usize << edges.len() {
        blocked.clear();
        for (i, &(s, t)) in edges.iter().enumerate() {
            if mask & (1 << i) != 0 {
                blocked.push((ids[s as usize], ids[t as usize]));
            }
        }
        let Ok(b) = calc(&blocked) else {
            return false;
        };
        if a.indices != b.indices || a.sources != b.sources || a.vertices.iter().zip(&b.vertices).any(|(x, y)| x.normal[3] != y.normal[3]) {
            return false;
        }
    }
    true
}

// Replicate only the partition containing the largest key in the legacy
// algorithm. The lower partitions cannot affect ordering within this one.
fn broken_pair(p: &[Vec3], ix: &[u16], reps: &[u32], highest: u32) -> Vec<(u16, u16)> {
    let mut keys = Vec::with_capacity(ix.len());
    for &[a, b, c] in ix.as_chunks::<3>().0 {
        let [i, j, k] = [a, b, c].map(usize::from);
        if p[i] == p[j] || p[j] == p[k] || p[k] == p[i] {
            continue;
        }
        let [x, y, z] = [reps[i], reps[j], reps[k]];
        for (u, v) in [(x, y), (y, z), (z, x)] {
            keys.push((u.min(v), u.max(v)));
        }
    }
    let seed = 39871946u32;
    fn partition_high(mut a: &mut [(u32, u32)], mut seed: u32, high: u32) {
        while a.len() > 2 {
            seed = seed.wrapping_add(seed.rotate_left(seed % 32)).wrapping_add(3);
            let pivot = a[seed as usize % a.len()].0;
            let (mut l, mut r) = (0, a.len() - 1);
            while l <= r {
                while a[l].0 < pivot {
                    l += 1;
                }
                while a[r].0 > pivot {
                    r -= 1;
                }
                if l <= r {
                    a.swap(l, r);
                    l += 1;
                    r = r.saturating_sub(1);
                }
            }
            if pivot == high {
                partition_high(&mut a[..=r], seed, high);
            }
            a = &mut a[l..];
        }
        if a.len() == 2 && a[0].0 > a[1].0 {
            a.swap(0, 1)
        }
    }
    partition_high(&mut keys, seed, highest);
    let hi = keys.iter().rev().take_while(|x| x.0 == highest).count();
    let tail = &keys[keys.len() - hi..];
    let mut blocked = Vec::new();
    for (i, entry) in tail.iter().enumerate() {
        if tail[(i + 1)..].iter().skip_while(|q| *q == entry).any(|q| q == entry) {
            blocked.push((ix[entry.0 as usize], ix[entry.1 as usize]));
        }
    }
    blocked
}

mod legacy {
    use glam::Vec3;
    // Prototype based on the behavior of bevy_mikktspace 1.0.0,
    // src/mikktspace/weld_vertices_legacy.rs. Altered for indexed triangles
    // with unique attribute tuples. The notices from MikkTSpace and the
    // Rust implementation follow.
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

    // Packed corner numbers preserve the order of Bevy's face * 4 + local
    // encoding for triangles, even when a collapsed triangle was moved last.
    // Tie order is X, Z, Y for both the outer bins and the subdivisions.
    #[inline]
    fn axis(span: Vec3) -> usize {
        let best = if span.z > span.x { 2 } else { 0 };
        if span.y > span[best] { 1 } else { best }
    }

    #[derive(Copy, Clone, Default)]
    struct Bin {
        end: u32,
        mixed: bool,
    }

    // Keep the coordinates together during repeated partition passes.
    #[derive(Copy, Clone, Default)]
    struct Entry {
        pos: Vec3,
        corner: u32,
    }

    fn partition(mut entries: &mut [Entry]) {
        while entries.len() > 1 {
            let mut lo = entries[0].pos;
            let mut hi = lo;
            for x in &entries[1..] {
                lo = lo.min(x.pos);
                hi = hi.max(x.pos);
            }
            let k = axis(hi - lo);
            // The caller should defer extreme coordinates that can overflow
            // this sum to Bevy. A failed split there may leave a vertex with
            // several representatives and this output only allows one.
            let cut = (lo[k] + hi[k]) * 0.5;
            if cut <= lo[k] || cut >= hi[k] {
                break;
            }

            // Match the exact inward swaps of the legacy weld. In particular
            // entries equal to the splitting coordinate belong on the right.
            let mut left = 0;
            let mut right = entries.len();
            while left < right {
                if entries[left].pos[k] < cut {
                    left += 1;
                    continue;
                }
                right -= 1;
                if entries[right].pos[k] < cut {
                    entries.swap(left, right);
                    left += 1;
                }
            }
            let (a, b) = entries.split_at_mut(left);
            // Only recurse into the smaller half to bound stack depth.
            let (small, big) = if a.len() <= b.len() { (a, b) } else { (b, a) };
            if small.len() > 1 {
                partition(small);
            }
            entries = big;
        }
    }

    pub(super) fn grid_six(p: &[glam::Vec3], ix: &[u16], w: usize) -> [u32; 6] {
        use glam::Vec3;
        let n = p.len();
        let mut lo = p[0];
        let mut hi = lo;
        for &pos in &p[1..] {
            lo = lo.min(pos);
            hi = hi.max(pos);
        }
        let span = hi - lo;
        let k = axis(span);
        let bin = |v: Vec3| ((((v[k] - lo[k]) / span[k]).clamp(0., 1.) * 2048.) as usize).min(2047);
        let ids = [n - w - 3, n - w - 2, n - w - 1, n - 3, n - 2, n - 1];
        let mut bins = [u8::MAX; 2048];
        let mut used = 0;
        for &id in &ids {
            let b = &mut bins[bin(p[id])];
            if *b == u8::MAX {
                *b = used;
                used += 1;
            }
        }
        let mut members = [const { Vec::<Entry>::new() }; 6];
        let mut seen = [0usize; 6];
        for (v, &pos) in p.iter().enumerate() {
            let id = bins[bin(pos)];
            if id == u8::MAX {
                continue;
            }
            seen[id as usize] += 1;
            let entries = &mut members[id as usize];
            let (row, col) = (v / w, v % w);
            let cell = (row * (w - 1) + col) * 6;
            let mut push = |c: usize| {
                let i = c - c % 3;
                let [a, b, c1] = [0, 1, 2].map(|j| p[ix[i + j] as usize]);
                let collapsed = a == b || b == c1 || c1 == a;
                entries.push(Entry {
                    pos,
                    corner: c as u32 | ((collapsed as u32) << 31),
                });
            };
            if row > 0 {
                let up = cell - 6 * (w - 1);
                if col > 0 {
                    push(up - 4);
                    push(up - 2);
                }
                if col < w - 1 {
                    push(up + 5);
                }
            }
            if v < n - w {
                if col > 0 {
                    push(cell - 5);
                }
                if col < w - 1 {
                    push(cell);
                    push(cell + 3);
                }
            }
        }
        let mut reps = [u32::MAX; 6];
        for (bin_num, entries) in members[..used as usize].iter_mut().enumerate() {
            // Recreate stable ordering with collapsed triangles at the end.
            if seen[bin_num] > 1 {
                entries.sort_unstable_by_key(|e| e.corner);
                partition(entries);
            } else {
                // Already sorted for ordinary faces, only a leading collapsed
                // corner can change which occurrence wins.
                if entries[0].corner >> 31 != 0 {
                    entries.sort_unstable_by_key(|e| e.corner);
                }
            }
            for item in entries {
                let corner = item.corner & 0x7fff_ffff;
                let v = ix[corner as usize] as usize;
                let j = if v >= n - 3 { v - (n - 3) + 3 } else { v.wrapping_sub(n - 3 - w) };
                if j < 6 && ids[j] == v && reps[j] == u32::MAX {
                    reps[j] = corner;
                }
            }
        }
        reps
    }

    pub(super) struct Resolver<'a> {
        p: &'a [Vec3],
        ix: &'a [u16],
        pub(super) bounds: Vec<(u32, u32)>,
        bucket: Vec<u16>,
        head: Vec<u32>,
        next: Vec<u32>,
        scratch: Vec<Entry>,
    }
    impl<'a> Resolver<'a> {
        pub(super) fn new(p: &'a [Vec3], ix: &'a [u16]) -> Self {
            let mut bounds = vec![(u32::MAX, 0); p.len()];
            for (i, &v) in ix.iter().enumerate() {
                let b = &mut bounds[v as usize];
                b.0 = b.0.min(i as u32);
                b.1 = i as u32;
            }
            let mut lo = Vec3::splat(f32::INFINITY);
            let mut hi = Vec3::splat(f32::NEG_INFINITY);
            for (&(a, _), &pos) in bounds.iter().zip(p) {
                if a != u32::MAX {
                    lo = lo.min(pos);
                    hi = hi.max(pos);
                }
            }
            let span = hi - lo;
            let k = axis(span);
            let bucket: Vec<u16> = p
                .iter()
                .map(|pos| ((((pos[k] - lo[k]) / span[k]).clamp(0., 1.) * 2048.) as u16).min(2047))
                .collect();
            let mut head = vec![u32::MAX; 2048];
            let mut next = vec![0; ix.len()];
            for (i, (&v, dst)) in ix.iter().zip(&mut next).enumerate().rev() {
                let h = &mut head[bucket[v as usize] as usize];
                *dst = *h;
                *h = i as u32;
            }
            Self {
                p,
                ix,
                bounds,
                bucket,
                head,
                next,
                scratch: Vec::new(),
            }
        }
        #[inline(always)]
        pub(super) fn resolve(&mut self, v: u16) -> u32 {
            let (a, b) = self.bounds[v as usize];
            if a == b { a } else { self.replay(v) }
        }
        #[inline(never)]
        fn replay(&mut self, v: u16) -> u32 {
            let mut j = self.head[self.bucket[v as usize] as usize];
            self.scratch.clear();
            let mut collapsed = false;
            while j != u32::MAX {
                let t = (j - j % 3) as usize;
                let [a, b, c] = [0, 1, 2].map(|i| self.p[self.ix[t + i] as usize]);
                let deg = a == b || b == c || c == a;
                collapsed |= deg;
                self.scratch.push(Entry {
                    pos: self.p[self.ix[j as usize] as usize],
                    corner: j | ((deg as u32) << 31),
                });
                j = self.next[j as usize];
            }
            if collapsed {
                self.scratch.sort_unstable_by_key(|e| e.corner);
            }
            partition(&mut self.scratch);
            for e in &self.scratch {
                let id = e.corner & 0x7fff_ffff;
                let b = &mut self.bounds[self.ix[id as usize] as usize];
                if b.0 != b.1 {
                    *b = (id, id);
                }
            }
            self.bounds[v as usize].0
        }
    }
    pub(super) fn representatives(p: &[glam::Vec3], ix: &[u16]) -> Vec<u32> {
        use glam::Vec3;
        const EMPTY: u32 = u32::MAX;
        const BINS: usize = 2048;

        let triangles = ix.as_chunks::<3>().0;
        let ix = triangles.as_flattened();
        assert!(ix.len() <= u32::MAX as usize);
        let mut reps = vec![EMPTY; p.len()];
        if ix.is_empty() {
            return reps;
        }

        let mut counts = vec![0u32; p.len()];
        for &id in ix {
            counts[id as usize] += 1;
        }
        let mut lo = Vec3::splat(f32::INFINITY);
        let mut hi = Vec3::splat(f32::NEG_INFINITY);
        let mut repeated = false;
        for (&n, &pos) in counts.iter().zip(p) {
            if n == 0 {
                continue;
            }
            lo = lo.min(pos);
            hi = hi.max(pos);
            repeated |= n > 1;
        }
        if !repeated {
            for (i, &id) in ix.iter().enumerate() {
                reps[id as usize] = i as u32;
            }
            return reps;
        }

        // Stable counting sort. The index is reused for every occurrence of
        // a vertex. Single-vertex bins never need to be materialized.
        let span = hi - lo;
        let k = axis(span);
        let mut bins = [Bin::default(); BINS];
        for (n, &pos) in counts.iter_mut().zip(p) {
            if *n == 0 {
                continue;
            }
            let fraction = (pos[k] - lo[k]) / span[k];
            let key = ((fraction.clamp(0., 1.) * BINS as f32) as usize).min(BINS - 1);
            let b = &mut bins[key];
            b.mixed |= b.end != 0;
            b.end += *n;
            *n = key as u32;
        }
        let mut size = 0u32;
        for b in &mut bins {
            let length = b.end;
            b.end = size;
            if b.mixed {
                size += length;
            }
        }
        let mut entries = vec![Entry::default(); size as usize];
        let mut append = |base: usize| {
            for (offset, &index) in ix[base..base + 3].iter().enumerate() {
                let j = base + offset;
                let v = index as usize;
                let bin = &mut bins[counts[v] as usize];
                if bin.mixed {
                    entries[bin.end as usize] = Entry {
                        pos: p[v],
                        corner: j as u32,
                    };
                    bin.end += 1;
                } else if reps[v] == EMPTY {
                    reps[v] = j as u32;
                }
            }
        };
        let mut deferred = Vec::new();
        for (i, tri) in triangles.iter().enumerate() {
            let [a, b, c] = tri.map(|v| p[v as usize]);
            if a == b || a == c || b == c {
                deferred.push(3 * i);
            } else {
                append(3 * i);
            }
        }
        for i in deferred {
            append(i);
        }

        let mut start = 0;
        for b in &bins {
            if !b.mixed {
                continue;
            }
            let end = b.end as usize;
            let part = &mut entries[start..end];
            partition(part);
            // All copies of an index necessarily land in the same leaf.
            // Tuple uniqueness lets us skip the quadratic attribute search.
            for entry in part {
                let slot = &mut reps[ix[entry.corner as usize] as usize];
                if *slot == EMPTY {
                    *slot = entry.corner;
                }
            }
            start = end;
        }
        reps
    }
}
use legacy::representatives;

// Four independent triangles. All amounts accumulated in original face order.
use glam::Vec4;
#[derive(Clone, Copy)]
struct V(Vec4, Vec4, Vec4);
impl V {
    #[inline(always)]
    fn from(a: [Vec3; 4]) -> Self {
        Self(
            Vec4::from_array(a.map(|v| v.x)),
            Vec4::from_array(a.map(|v| v.y)),
            Vec4::from_array(a.map(|v| v.z)),
        )
    }
    #[inline(always)]
    fn lane(self, i: usize) -> Vec3 {
        Vec3::new(self.0[i], self.1[i], self.2[i])
    }
    #[inline(always)]
    fn dot(self, o: Self) -> Vec4 {
        self.0 * o.0 + self.1 * o.1 + self.2 * o.2
    }
    #[inline(always)]
    fn sub(self, b: Self) -> Self {
        Self(self.0 - b.0, self.1 - b.1, self.2 - b.2)
    }
    #[inline(always)]
    fn mul(self, b: Vec4) -> Self {
        Self(self.0 * b, self.1 * b, self.2 * b)
    }
    #[inline(always)]
    fn neg(self) -> Self {
        Self(-self.0, -self.1, -self.2)
    }
    #[inline(always)]
    fn proj(self, n: Self) -> Self {
        self.sub(n.mul(self.dot(n)))
    }
    #[inline(always)]
    fn unit(self) -> Self {
        let q = self.dot(self);
        let mut inv = Vec4::ONE / q.sqrt();
        if !q.cmpgt(Vec4::splat(1e-30)).all() {
            inv = Vec4::select(
                self.0
                    .abs()
                    .max(self.1.abs())
                    .max(self.2.abs())
                    .cmpgt(Vec4::splat(f32::MIN_POSITIVE)),
                inv,
                Vec4::ONE,
            );
        }
        self.mul(inv)
    }
}
#[derive(Clone, Copy)]
struct Weighted {
    s: V,
    t: V,
    add: V,
}
#[inline(always)]
fn update_lane(acc: &mut Acc, w: Weighted, l: usize, hand: i8, slow: &mut bool) {
    let (ss, tt) = (w.s.lane(l), w.t.lane(l));
    if acc.hand == 0 {
        acc.s0 = ss;
        acc.t0 = tt;
        acc.hand = hand;
    } else if acc.hand != hand || !compatible(acc, ss, tt) {
        acc.hand = 2;
        *slow = true;
        return;
    }
    acc.sum += w.add.lane(l);
}
#[inline(always)]
fn weighted(n: V, a: V, b: V, s: V, t: V) -> Weighted {
    let ss = s.proj(n).unit();
    // Both inputs are normalized. The projected T has length at
    // most 1 (up to roundoff), so a raw dot > 0.01 also proves
    // the two directions cannot be opposite. Handle other fans precisely.
    let tt = t.proj(n);
    // SIMD min/max can turn a NaN into -1. Match the scalar clamp,
    // including underflow in the length of a projected edge.
    let raw = a.proj(n).unit().dot(b.proj(n).unit());
    let dot = Vec4::select(raw.is_nan_mask(), raw, raw.clamp(Vec4::NEG_ONE, Vec4::ONE));
    let angle = acos4(dot);
    Weighted {
        s: ss,
        t: tt,
        add: ss.mul(angle),
    }
}
// Share one four-triangle kernel between grids and irregular faces.
#[inline(never)]
fn quartet(p: &[Vec3], n: &[Vec3], uv: &[[f32; 2]], ids: [[u16; 3]; 4], acc: &mut [Acc], slow: &mut bool) -> bool {
    let [ia, ib, ic] = [0, 1, 2].map(|i| ids.map(|t| t[i] as usize));
    let [pa, pb, pc] = [ia, ib, ic].map(|idx| V::from(idx.map(|j| p[j])));
    let a = pb.sub(pa);
    let b = pc.sub(pa);
    let c = pc.sub(pb);
    let [u, v, w] = [ia, ib, ic].map(|idx| [0, 1].map(|j| Vec4::from_array(idx.map(|i| uv[i][j]))));
    let (x, y, z, h) = (v[0] - u[0], v[1] - u[1], w[0] - u[0], w[1] - u[1]);
    let area = x * h - y * z;
    let sign = Vec4::select(area.cmpgt(Vec4::ZERO), Vec4::ONE, -Vec4::ONE);
    let s = a.mul(h).sub(b.mul(y));
    let t = b.mul(x).sub(a.mul(z));
    let valid = area.abs().cmpgt(Vec4::splat(1e-20))
        & area.abs().cmplt(Vec4::splat(1e15))
        & s.dot(s).cmpgt(Vec4::splat(1e-25))
        & t.dot(t).cmpgt(Vec4::splat(1e-25))
        & a.dot(a).cmpgt(Vec4::ZERO)
        & b.dot(b).cmpgt(Vec4::ZERO)
        & c.dot(c).cmpgt(Vec4::ZERO);
    if !valid.all() {
        return false;
    }
    let s = s.mul(Vec4::ONE / s.dot(s).sqrt()).mul(sign);
    let t = t.mul(Vec4::ONE / t.dot(t).sqrt()).mul(sign);
    let va = weighted(V::from(ia.map(|k| n[k])), a, b, s, t);
    let vb = weighted(V::from(ib.map(|k| n[k])), c, a.neg(), s, t);
    let vc = weighted(V::from(ic.map(|k| n[k])), b.neg(), c.neg(), s, t);
    for l in 0..4 {
        let hand = sign[l] as i8;
        update_lane(&mut acc[ia[l]], va, l, hand, slow);
        update_lane(&mut acc[ib[l]], vb, l, hand, slow);
        update_lane(&mut acc[ic[l]], vc, l, hand, slow);
    }
    true
}

// asin(sqrt(z))/sqrt(z), z in [0,1/4]. Coefficients from the first twelve
// Chebyshev terms of the Maclaurin series. Keep a wide uncertainty interval.
// Only accept lanes whose two endpoints round to the same f32.
#[inline(always)]
fn acos4(x: Vec4) -> Vec4 {
    use glam::DVec4 as D;
    let v = x.as_dvec4();
    let a = v.abs();
    let neg = v.cmplt(D::ZERO);
    let inner = a.cmplt(D::splat(0.5));
    let z = D::select(inner, a * a, (D::ONE - a) * 0.5);
    let y = z * z;
    let c: [f64; 12] = [
        0.9999999999999993,
        0.16666666666691038,
        0.07499999995408865,
        0.044642860521552835,
        0.030381816387064286,
        0.022375010773355714,
        0.017312742541416192,
        0.014331428867288788,
        0.009341805849102689,
        0.01836006367187217,
        -0.011868766418672495,
        0.03163257403612036,
    ];
    let h0 = D::splat(c[0]) + z * c[1];
    let h1 = D::splat(c[2]) + z * c[3];
    let h2 = D::splat(c[4]) + z * c[5];
    let h3 = D::splat(c[6]) + z * c[7];
    let h4 = D::splat(c[8]) + z * c[9];
    let h5 = D::splat(c[10]) + z * c[11];
    let poly = (h0 + h1 * y) + (y * y) * ((h2 + h3 * y) + (y * y) * (h4 + h5 * y));
    let t = D::select(inner, D::splat(std::f64::consts::FRAC_PI_2) - a * poly, z.sqrt() * (poly + poly));
    let r = D::select(neg, D::splat(std::f64::consts::PI) - t, t);
    let tol = r * 1e-11;
    let mut lo = (r - tol).as_vec4();
    let hi = (r + tol).as_vec4();
    if lo != hi {
        for i in 0..4 {
            if lo[i] != hi[i] {
                lo[i] = (x[i] as f64).acos() as f32;
            }
        }
    }
    lo
}

// Four adjacent grid cells. For each column, first reproduce C0 C1 D
// from the strip above, then B A0 A1 from this strip. This is precisely
// the scalar order at the shared vertex. Only the unfinished row must
// keep reference directions. Singular rows return to the triangle path.
impl V {
    #[inline(always)]
    fn plus(self, b: Self) -> Self {
        Self(self.0 + b.0, self.1 + b.1, self.2 + b.2)
    }
    #[inline(always)]
    fn left(self, prev: Vec3) -> Self {
        fn shift(v: Vec4, x: f32) -> Vec4 {
            Vec4::new(x, v.x, v.y, v.z)
        }
        Self(shift(self.0, prev.x), shift(self.1, prev.y), shift(self.2, prev.z))
    }
}
impl Weighted {
    #[inline(always)]
    fn prev(self, prev: Option<Self>, start: Self, lane: usize) -> Self {
        let (s, t, w) = if let Some(q) = prev {
            (q.s.lane(lane), q.t.lane(lane), q.add.lane(lane))
        } else {
            (start.s.lane(0), start.t.lane(0), Vec3::ZERO)
        };
        Self {
            s: self.s.left(s),
            t: self.t.left(t),
            add: self.add.left(w),
        }
    }
    #[inline(always)]
    fn compatible(self, other: Self) -> u32 {
        (self.s.dot(other.s).cmpgt(Vec4::splat(0.01))
            & self.t.dot(other.t).cmpgt(Vec4::splat(0.01))
            & self.s.dot(self.s).cmple(Vec4::splat(UNIT_LIMIT))
            & other.s.dot(other.s).cmple(Vec4::splat(UNIT_LIMIT)))
        .bitmask()
    }
    #[inline(always)]
    fn accumulate(&mut self, mask: &mut u32, other: Self) {
        *mask &= self.compatible(other);
        self.add = self.add.plus(other.add);
    }
    #[inline(always)]
    fn store(self, mask: u32, dst: &mut [Acc], slow: &mut bool, keep: bool) {
        *slow |= mask != 15;
        for (l, lane) in dst[..4].iter_mut().enumerate() {
            lane.sum = self.add.lane(l);
            lane.hand = if mask & (1 << l) == 0 { 2 } else { 1 };
            if keep {
                lane.s0 = self.s.lane(l);
                lane.t0 = self.t.lane(l);
            }
        }
    }
}

#[inline(always)]
fn grid_strip<const TAIL: bool>(p: &[Vec3], n: &[Vec3], uv: &[[f32; 2]], w: usize, acc: &mut [Acc], slow: &mut bool) -> Option<usize> {
    let end = p.len() - w;
    let pole = p[end] == p[end + 1];
    let last = if pole { end - w } else { end };
    if last == 0 || p[0] == p[1] || (TAIL && pole) {
        return None;
    }
    let blocks = (w - 1).div_ceil(4);
    let mut pending: Vec<(Weighted, u32)> = Vec::with_capacity(blocks);
    for row in (0..last).step_by(w) {
        let mut left: Option<[Weighted; 3]> = None;
        let y = Vec4::splat(uv[row + w][1] - uv[row][1]);
        for j in 0..blocks {
            // The final vector may overlap the previous one. Each vector
            // owns its vertical history in pending[j]. Both write the same
            // completed values for the overlap, in the same triangle order.
            let col = if TAIL { (4 * j).min(w - 5) } else { 4 * j };
            // With overlap, the left neighbor is inside the previous vector.
            let lane = if TAIL && j > 0 { (col - 1) % 4 } else { 3 };
            let i = row + col;
            let load = |v: &[Vec3], a: usize| V::from(v[a..a + 4].try_into().unwrap());
            let a = load(p, i);
            let b = load(p, i + 1);
            let d = load(p, i + w);
            let c = load(p, i + w + 1);
            let ab = b.sub(a);
            let ac = c.sub(a);
            let ad = d.sub(a);
            let bc = c.sub(b);
            let cd = d.sub(c);
            let u = |a: usize| Vec4::from_array(std::array::from_fn(|l| uv[a + l][0]));
            let ua = u(i);
            let x = u(i + 1) - ua;
            let z = u(i + w + 1) - ua;
            let r = u(i + w) - ua;
            let s0 = if TAIL {
                // Keep the quartet path's signed zero for the horizontal UV difference.
                let dy = Vec4::from_array(std::array::from_fn(|l| uv[i + l + 1][1] - uv[i + l][1]));
                ab.mul(y).sub(ac.mul(dy))
            } else {
                ab.mul(y)
            };
            let t0 = ac.mul(x).sub(ab.mul(z));
            let s1 = ac.mul(y).sub(ad.mul(y));
            let t1 = ad.mul(z).sub(ac.mul(r));
            let area0 = x * y;
            let area1 = z * y - y * r;
            let valid = area0.cmpgt(Vec4::splat(1e-20))
                & area1.cmpgt(Vec4::splat(1e-20))
                & area0.cmplt(Vec4::splat(1e15))
                & area1.cmplt(Vec4::splat(1e15))
                & s0.dot(s0).cmpgt(Vec4::splat(1e-25))
                & t0.dot(t0).cmpgt(Vec4::splat(1e-25))
                & s1.dot(s1).cmpgt(Vec4::splat(1e-25))
                & t1.dot(t1).cmpgt(Vec4::splat(1e-25))
                & ac.dot(ac).cmpgt(Vec4::ZERO)
                & ad.dot(ad).cmpgt(Vec4::ZERO)
                & bc.dot(bc).cmpgt(Vec4::ZERO);
            if !valid.all() {
                return None;
            }
            let unit = |v: V| v.mul(Vec4::ONE / v.dot(v).sqrt());
            let (s0, t0, s1, t1) = (unit(s0), unit(t0), unit(s1), unit(t1));
            let na = load(n, i);
            let nc = load(n, i + w + 1);
            let va = weighted(na, ab, ac, s0, t0);
            let va1 = weighted(na, ac, ad, s1, t1);
            let vb = weighted(load(n, i + 1), bc, ab.neg(), s0, t0);
            let incoming = vb.prev(left.map(|l| l[0]), va, lane);
            let (mut top, mut good) = if row == 0 { (incoming, 15) } else { pending[j] };
            if row != 0 {
                top.accumulate(&mut good, incoming);
            }
            top.accumulate(&mut good, va);
            top.accumulate(&mut good, va1);
            top.store(good, &mut acc[i..i + 4], slow, false);
            let vc = weighted(nc, ac.neg(), bc.neg(), s0, t0);
            let vc1 = weighted(nc, cd, ac.neg(), s1, t1);
            let vd = weighted(load(n, i + w), ad.neg(), cd.neg(), s1, t1);
            let mut bottom = vc.prev(left.map(|l| l[1]), vd, lane);
            let mut valid = 15;
            bottom.accumulate(&mut valid, vc1.prev(left.map(|l| l[2]), vd, lane));
            bottom.accumulate(&mut valid, vd);
            if row + w == last {
                bottom.store(valid, &mut acc[i + w..i + w + 4], slow, pole);
            } else if row == 0 {
                pending.push((bottom, valid));
            } else {
                pending[j] = (bottom, valid);
            }
            left = Some([vb, vc, vc1]);
        }
        let [vb, vc, vc1] = left?;
        update_lane(&mut acc[row + w - 1], vb, 3, 1, slow);
        update_lane(&mut acc[row + 2 * w - 1], vc, 3, 1, slow);
        update_lane(&mut acc[row + 2 * w - 1], vc1, 3, 1, slow);
        if TAIL && *slow {
            return None;
        }
    }
    Some((last / w) * 2 * (w - 1))
}

#[cfg(test)]
mod tests {
    use super::*;
    use aurora_assets::MeshFace;
    use glam::Mat4;

    fn check(f: &MeshFace, bind: Option<Mat4>) {
        let scale = Vec3::from_array(f.normalized_scale.unwrap_or([1.; 3]));
        let base: Vec<_> = f
            .positions
            .iter()
            .zip(&f.normals)
            .zip(&f.uvs)
            .map(|((&p, &n), &uv)| Vertex::new(p, n, uv))
            .collect();
        let raw = super::super::mesh_corner_tangents(&f.positions, &f.normals, &f.uvs, &f.indices, scale).unwrap();
        let reference = super::super::weld(&base, &f.indices, &raw, bind).unwrap();
        for candidate in [attempt(f, &base, bind, scale), attempt_inner(f, &base, bind, scale)] {
            let got = candidate.expect("the fast path must be exercised");
            assert_eq!(got.sources, reference.sources);
            assert_eq!(got.indices, reference.indices);
            assert_eq!(got.vertices.len(), reference.vertices.len());
            for (a, b) in got.vertices.iter().zip(&reference.vertices) {
                assert_eq!(a.pos.map(f32::to_bits), b.pos.map(f32::to_bits));
                assert_eq!(a.normal, b.normal);
                assert_eq!(a.uv.map(f32::to_bits), b.uv.map(f32::to_bits));
            }
        }
    }

    fn panel(width: u16, height: u16) -> MeshFace {
        let mut f = MeshFace {
            normalized_scale: Some([0.75, 1.8, 1.3]),
            ..Default::default()
        };
        for y in 0..height {
            for x in 0..width {
                let (u, v) = (f32::from(x) / f32::from(width - 1), f32::from(y) / f32::from(height - 1));
                f.positions.push([u, v, 0.12 * (6.0 * u + 2.0 * v).sin()]);
                f.normals.push([-0.6 * (6. * u + 2. * v).cos(), 0.1, 1.]);
                f.uvs.push([u + 0.07 * v, v]);
                if x + 1 < width && y + 1 < height {
                    let i = y * width + x;
                    f.indices.extend([i, i + 1, i + width + 1, i, i + width + 1, i + width]);
                }
            }
        }
        f
    }

    #[test]
    fn disjoint_fans_reuse_only_identical_packed_codes() {
        let mut f = panel(9, 3);
        // Several disconnected groups, including a mirrored island,
        // share the central source. Reverse their first-use order too.
        f.indices = vec![13, 0, 1, 13, 1, 2, 13, 3, 4, 13, 5, 6, 13, 8, 7, 13, 25, 24, 13, 24, 23, 13, 20, 19];
        check(&f, None);
        f.indices.as_chunks_mut::<3>().0.reverse();
        check(&f, Some(Mat4::from_rotation_x(0.35)));
    }

    #[test]
    fn pairs_and_disconnected_islands_preserve_seams() {
        let mut f = panel(8, 2);
        // Two independent quads, two triangles sharing only one vertex
        // and an isolated triangle. Revisit each orientation and winding.
        f.indices = vec![0, 1, 9, 0, 9, 8, 2, 3, 11, 2, 11, 10, 4, 5, 13, 4, 12, 6, 6, 7, 15];
        check(&f, None);
        f.indices.as_chunks_mut::<3>().0.reverse();
        check(&f, Some(Mat4::from_rotation_x(0.35)));
    }

    #[test]
    fn strip_boundaries_and_disordered_faces() {
        for width in [5, 7, 9, 13, 14, 15, 16, 17, 18, 19, 20, 33] {
            check(&panel(width, 9), None);
            let mut f = panel(width, 8);
            check(&f, Some(Mat4::from_rotation_x(0.35)));
            f.indices.as_chunks_mut::<3>().0.reverse();
            for point in &mut f.uvs {
                point[0] = (point[0] - 0.43).abs();
            }
            check(&f, None);
        }
    }

    #[test]
    fn duplicated_vertices_retain_their_sources() {
        let f = panel(17, 8);
        let mut soup = MeshFace::default();
        for &src in &f.indices {
            let i = usize::from(src);
            soup.positions.push(f.positions[i]);
            soup.normals.push(f.normals[i]);
            soup.uvs.push(f.uvs[i]);
            soup.indices.push(u16::try_from(soup.indices.len()).unwrap());
        }
        check(&soup, None);
    }

    #[test]
    fn scalar_pack_agrees_at_every_half_step() {
        let v = Vertex::new([0.; 3], [0., 0., 1.], [0.; 2]);
        for step in 0..127 {
            let a = (step as f32 + 0.5) * (std::f32::consts::TAU / 127.);
            for hand in [-1, 1] {
                let acc = [-0.00006, -0.0000002, 0.0000002, 0.00006].map(|d| {
                    let (y, x) = (a + d).sin_cos();
                    Acc {
                        sum: Vec3::new(x, y, 0.),
                        hand,
                        ..Default::default()
                    }
                });
                let codes = pack_four(&[v; 4], &acc, Vec3::ONE, None).unwrap();
                for (value, code) in acc.iter().zip(codes) {
                    assert_eq!(code, packed(v, norm(value.sum), hand, Vec3::ONE, None));
                }
            }
        }
    }

    #[test]
    fn projection_underflow_keeps_the_reference_fallback() {
        let mut f = MeshFace::default();
        for j in 0u16..4 {
            let y = 3. * f32::from(j);
            f.positions.extend([[0., y, 0.], [1e-30, y, 1.], [0., y + 1., 0.]]);
            f.normals.extend([[0., 0., 1.]; 3]);
            f.uvs.extend([[0., 0.], [0., 1.], [1., 0.]]);
            f.indices.extend([j * 3, j * 3 + 1, j * 3 + 2]);
        }
        check(&f, None);
    }

    #[test]
    fn subnormal_projections_check_every_pair_in_the_fan() {
        let mut f = MeshFace {
            positions: vec![
                [0., 0., 0.],
                [1., 0., 0.],
                [0., -1., 0.],
                [-1e-24, -8.8e-23, -1.],
                [0., 1., 0.],
                [5., 5., 0.],
                [6., 5., 0.],
                [5., 6., 0.],
            ],
            normals: vec![[0., 0., 1.]; 8],
            uvs: vec![
                [0., 0.],
                [1., 0.],
                [0., 1.],
                [-1., 4.4e-23],
                [0., -1. / 3.],
                [0., 0.],
                [1., 0.],
                [0., 1.],
            ],
            indices: vec![0, 1, 2, 0, 2, 3, 0, 3, 4, 5, 6, 7],
            ..Default::default()
        };
        check(&f, None);
        // The last triangle fills the SIMD batch. Without it, use the scalar tail.
        f.indices.truncate(9);
        check(&f, None);
    }

    #[test]
    fn rejects_invalid_components_in_all_lanes_and_tails() {
        let mut f = panel(5, 3);
        let base = vec![Vertex::new([0.; 3], [0., 0., 1.], [0.; 2]); f.positions.len()];
        let run = |f: &MeshFace| attempt_inner(f, &base, None, Vec3::ONE);
        for id in 0..f.positions.len() {
            for x in [f32::INFINITY, f32::NEG_INFINITY, f32::NAN, 1e8_f32.next_up(), -1e8_f32.next_up()] {
                for k in 0..2 {
                    let old = f.uvs[id][k];
                    f.uvs[id][k] = x;
                    assert!(matches!(run(&f), Err(2)));
                    f.uvs[id][k] = old;
                }
                for k in 0..3 {
                    let old = f.positions[id][k];
                    f.positions[id][k] = x;
                    assert!(matches!(run(&f), Err(2)));
                    f.positions[id][k] = old;
                    if !x.is_finite() {
                        let old = f.normals[id][k];
                        f.normals[id][k] = x;
                        assert!(matches!(run(&f), Err(2)));
                        f.normals[id][k] = old;
                    }
                }
            }
        }
        for i in 0..f.indices.len() {
            let old = f.indices[i];
            f.indices[i] = f.positions.len() as u16;
            assert!(matches!(run(&f), Err(3)));
            f.indices[i] = old;
        }
    }

    #[test]
    fn singular_uvs_and_bad_indices_request_the_reference() {
        let mut f = panel(5, 5);
        let base = vec![Vertex::new([0.; 3], [0., 0., 1.], [0.; 2]); f.positions.len()];
        f.uvs.fill([0.; 2]);
        assert!(attempt(&f, &base, None, Vec3::ONE).is_err());
        let expected = super::super::reference(&f, &mut base.clone(), None, Vec3::ONE).unwrap();
        let actual = super::super::generate(&f, &mut base.clone(), None).unwrap();
        assert_eq!(actual.indices, expected.indices);
        assert_eq!(actual.sources, expected.sources);
        assert!(actual.vertices.iter().zip(&expected.vertices).all(|(a, b)| a.normal == b.normal));
        f.indices[0] = u16::MAX;
        assert!(attempt(&f, &base, None, Vec3::ONE).is_err());
        assert!(super::super::generate(&f, &mut base.clone(), None).is_none());
    }
}

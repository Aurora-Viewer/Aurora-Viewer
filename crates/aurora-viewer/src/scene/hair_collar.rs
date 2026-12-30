//! Hair contact on the curved transition between neck and shoulder.
//!
//! A horizontal ring at the top of a shoulder can be several centimetres
//! wider than the next one. Projecting radially there kicks a whole row of
//! hair sideways. Instead, look down and in at 45 degrees. In a meridian
//! of the posed cage, q = height - radius parametrises the surface and
//! d(q) = height + radius is its depth. A straight neck has slope +1, a
//! flat shoulder -1. Both are well conditioned, including through the turn.
use super::appendage_physics::smoothstep;
use super::hair_chest::soft_ramp;
use aurora_render::SkinBind;
use glam::{Vec2, Vec3, Vec4};
use std::f32::consts::TAU;

const ANGLES: usize = 32;
const ROWS: usize = 48;
const STEP: f32 = 0.008;
const ZERO: f32 = 36.0;
const SIZE: usize = ANGLES * ROWS;
pub(super) const BLOCKS: usize = SIZE / 16;
pub(super) const EMPTY: SkinBind = SkinBind {
    inverse_bind: [[0.0; 4]; 4],
    joint: [0; 4],
};

fn cell(x: i32, y: usize) -> usize {
    y * ANGLES + (x as usize & (ANGLES - 1))
}

// Evaluate the actual plane / triangle intersections, including along
// panel borders. An angular raster of the vertices alone would shrink
// coarse shoulders and leave holes between the segments.
fn trace(points: impl Iterator<Item = Vec3>, triangles: &[[usize; 3]], neck: Vec3, scale: f32) -> Option<Vec<f32>> {
    let axes: [Vec2; ANGLES] = std::array::from_fn(|i| Vec2::from_angle(i as f32 * TAU / ANGLES as f32));
    let mut depths = vec![f32::NEG_INFINITY; SIZE];
    let mut work = 32_768usize;
    let uv: Vec<_> = points
        .map(|point| {
            let p = (point - neck) / scale;
            if (-0.22..0.21).contains(&p.z) && p.is_finite() {
                p.extend(p.y.atan2(p.x) * (ANGLES as f32 / TAU))
            } else {
                Vec4::splat(f32::NAN)
            }
        })
        .collect();
    for &[i, j, k] in triangles {
        let first = uv[i].w;
        if !first.is_finite() || !uv[j].w.is_finite() || !uv[k].w.is_finite() {
            continue;
        }
        let face = [uv[i].truncate(), uv[j].truncate(), uv[k].truncate()];
        let unwrap = |p: f32| {
            let t = p - first;
            first + t - (t / ANGLES as f32).round() * ANGLES as f32
        };
        let b = unwrap(uv[j].w);
        let c = unwrap(uv[k].w);
        let lo = first.min(b).min(c);
        let hi = first.max(b).max(c);
        if hi - lo >= (ANGLES / 2) as f32 {
            continue;
        }
        for col in (lo - 1e-4).ceil() as i32..=(hi + 1e-4).floor() as i32 {
            work = work.checked_sub(1)?;
            let axis = axes[cell(col, 0)];
            let dist = face.map(|p| axis.perp_dot(p.truncate()));
            let mut low = Vec2::new(f32::INFINITY, 0.0);
            let mut high = Vec2::new(f32::NEG_INFINITY, 0.0);
            for (i, j) in [(0, 1), (1, 2), (2, 0)] {
                if dist[i] * dist[j] > 0.0 && dist[i].abs() > 1e-6 {
                    continue;
                }
                let t = if dist[i].abs() <= 1e-6 {
                    0.0
                } else {
                    dist[i] / (dist[i] - dist[j])
                };
                let p = face[i].lerp(face[j], t);
                let r = axis.dot(p.truncate());
                if !(0.010..=0.37).contains(&r) {
                    continue;
                }
                let hit = Vec2::new((p.z - r) / STEP + ZERO, p.z + r);
                if hit.x < low.x {
                    low = hit;
                }
                if hit.x > high.x {
                    high = hit;
                }
            }
            if high.x - low.x <= 1e-5 || high.x < 0.0 || low.x > (ROWS - 1) as f32 {
                continue;
            }
            let start = (low.x - 1e-4).ceil().max(0.0) as usize;
            let end = ((high.x + 1e-4).floor() as usize).min(ROWS - 1);
            work = work.checked_sub((end + 1).saturating_sub(start))?;
            for row in start..=end {
                let d = low.y + (high.y - low.y) * ((row as f32 - low.x) / (high.x - low.x));
                let depth = &mut depths[cell(col, row)];
                *depth = depth.max(d);
            }
        }
    }
    Some(depths)
}

/// Return whether any of the diagonal rays produced usable contacts.
/// Failure leaves the zeroed section intact, including on budget exhaustion.
pub(super) fn write(points: impl Iterator<Item = Vec3>, triangles: &[[usize; 3]], neck: Vec3, scale: f32, dst: &mut [SkinBind]) -> bool {
    let Some(mut depths) = trace(points, triangles, neck, scale) else {
        return false;
    };
    let mut covered = false;
    // Seal single missing samples between matching panels. Wider or
    // mismatched cuts stay on the fallback, with a feathered boundary.
    let original = depths.clone();
    for y in 1..ROWS - 1 {
        for x in 0..ANGLES as i32 {
            let i = cell(x, y);
            if depths[i].is_finite() {
                continue;
            }
            for (a, b) in [(i - ANGLES, i + ANGLES), (cell(x - 1, y), cell(x + 1, y))] {
                if (original[a] - original[b]).abs() < 0.022 {
                    depths[i] = (original[a] + original[b]) * 0.5;
                    break;
                }
            }
        }
    }
    // One exact 24-bit integer per ray. Store a centred normal so two
    // neighbouring cards see a continuous gradient across a cell edge.
    for y in 1..ROWS - 1 {
        for x in 0..ANGLES as i32 {
            let i = cell(x, y);
            let d = depths[i];
            if !(-0.145..0.44).contains(&d) {
                continue;
            }
            let before = depths[i - ANGLES];
            let after = depths[i + ANGLES];
            let l = depths[cell(x - 1, y)];
            let r = depths[cell(x + 1, y)];
            if ![l, r, before, after].iter().all(|v| v.is_finite()) {
                continue;
            }
            let depth = ((d * 6400.0).round() as i32 + 1024) as u32;
            let gradient = |s: f32| (32.0 + 16.0 * s.clamp(-1.875, 1.875)).round() as u32;
            let radius = (0.5 * (d - (y as f32 - ZERO) * STEP)).max(0.025);
            let dq = gradient((after - before) / (2.0 * STEP));
            let dt = gradient((r - l) * ANGLES as f32 / (2.0 * TAU * radius));
            dst[i / 16].inverse_bind[i / 4 % 4][i % 4] = (depth | (dq << 12) | (dt << 18)) as f32;
            covered = true;
        }
    }
    covered
}

fn read(src: &[SkinBind], i: usize) -> Vec4 {
    let bits = src[i / 16].inverse_bind[i / 4 % 4][i % 4] as u32;
    if bits == 0 {
        return Vec4::ZERO;
    }
    Vec4::new(
        ((bits & 4095) as f32 - 1024.0) / 6400.0,
        (((bits >> 12) & 63) as f32 - 32.0) / 16.0,
        ((bits >> 18) as f32 - 32.0) / 16.0,
        1.0,
    )
}

// Mirrored in hair_collar_contact, raster and ray tracing. Return a push
// and confidence separately. Measured clear air is a valid zero push.
pub(super) fn contact(src: &[SkinBind], point: Vec3, scale: f32, margin: f32) -> (Vec3, f32) {
    let p = point / scale;
    let r = p.truncate().length();
    let row = (p.z - r) / STEP + ZERO;
    if !(1.0..(ROWS - 2) as f32).contains(&row) || !(0.016..0.220).contains(&r) || !(-0.153..0.15).contains(&p.z) {
        return (Vec3::ZERO, 0.0);
    }
    let col = p.y.atan2(p.x) * (ANGLES as f32 / TAU) + ANGLES as f32;
    let u = col.fract();
    let ix = col as i32;
    let sample = |row| read(src, cell(ix, row)).lerp(read(src, cell(ix + 1, row)), u);
    let h = sample(row as usize).lerp(sample(row as usize + 1), row.fract());
    let weight = smoothstep(0.10, 0.90, h.w)
        * smoothstep(0.016, 0.045, r)
        * (1.0 - smoothstep(0.16, 0.220, r))
        * smoothstep(-0.153, -0.090, p.z)
        * (1.0 - smoothstep(0.085, 0.15, p.z));
    if weight <= 0.0 {
        return (Vec3::ZERO, 0.0);
    }
    let hit = h.truncate() / h.w;
    let radial = p.with_z(0.0) / r;
    let n = radial * (1.0 + hit.y) - Vec3::Z.cross(radial) * hit.z + Vec3::Z * (1.0 - hit.y);
    let len = n.length();
    let amount = soft_ramp((hit.x - r - p.z) * scale / len + margin, 0.003).min(0.11 * scale);
    (n * (amount / len), weight)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn empty() -> Vec<SkinBind> {
        vec![EMPTY; BLOCKS]
    }

    // A vertical neck and flat shoulder. Deliberately rotate the edges
    // off the sample rays. The last edge crosses the angular wrap.
    fn sample(scale: f32, cut: bool) -> Vec<SkinBind> {
        const N: usize = 64;
        let offset = Vec3::new(0.012, 0.003, 0.231);
        let mut points = Vec::new();
        let mut triangles = Vec::new();
        for (row, (radius, z)) in [(0.060, 0.13), (0.060, -0.021), (0.195, -0.021)].into_iter().enumerate() {
            for i in 0..N {
                let axis = Vec2::from_angle(TAU * (i as f32 + 0.37) / N as f32);
                points.push(offset + scale * (axis * radius).extend(z));
                if row > 0 && (!cut || (6..N - 6).contains(&i)) {
                    let a = (row - 1) * N + i;
                    let b = (row - 1) * N + (i + 1) % N;
                    triangles.push([a, b, b + N]);
                    triangles.push([a, b + N, a + N]);
                }
            }
        }
        let mut out = empty();
        assert!(write(points.into_iter(), &triangles, offset, scale, &mut out));
        out
    }

    #[test]
    fn neck_is_radial_but_the_top_of_a_shoulder_pushes_up_instead_of_out() {
        for scale in [0.65, 1.0, 1.65] {
            let map = sample(scale, false);
            for j in -65..=65 {
                let n = Vec2::from_angle(TAU * j as f32 / 65.0).extend(0.0);
                let (push, w) = contact(&map, scale * (n * 0.052 + Vec3::Z * 0.024), scale, 0.002);
                assert!(
                    w > 0.999 && push.distance(n * (0.008 * scale + 0.002)) < 0.0004,
                    "neck: {j} {push:?} {w}"
                );
                let (push, w) = contact(&map, scale * (n * 0.12 - Vec3::Z * 0.029), scale, 0.002);
                assert!(
                    w > 0.999 && push.distance(Vec3::Z * (0.008 * scale + 0.002)) < 0.0004,
                    "shoulder: {j} {push:?} {w}"
                );
            }
        }
    }

    #[test]
    fn clear_air_over_the_collar_overrides_a_broad_fit_but_a_hidden_cut_does_not() {
        let above = Vec3::new(0.115, 0.0, 0.018);
        let (push, w) = contact(&sample(1.0, false), above, 1.0, 0.002);
        assert_eq!(push, Vec3::ZERO);
        assert!(w > 0.999);
        let map = sample(1.0, true);
        assert_eq!(contact(&map, above, 1.0, 0.002), (Vec3::ZERO, 0.0));
        assert!(contact(&map, above.with_x(-0.115), 1.0, 0.002).1 > 0.999);
        for p in [Vec3::NAN, Vec3::ZERO, Vec3::Z, Vec3::X, Vec3::NEG_Z] {
            assert_eq!(contact(&map, p, 1.0, 0.002), (Vec3::ZERO, 0.0));
        }
    }

    #[test]
    fn collar_budget_abandons_the_whole_projection_on_extreme_overdraw() {
        let points = [
            Vec3::new(0.04, 0.03, 0.11),
            Vec3::new(0.04, -0.03, -0.1),
            Vec3::new(0.18, -0.02, 0.1),
        ];
        let mut dst = empty();
        assert!(!write(points.into_iter(), &vec![[0, 1, 2]; 2048], Vec3::ZERO, 1.0, &mut dst));
        assert!(dst.iter().all(|b| b.inverse_bind == [[0.0; 4]; 4]));
    }
}

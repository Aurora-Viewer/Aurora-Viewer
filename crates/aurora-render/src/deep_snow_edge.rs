//! Deep snow's edge distance and edge field: the twins of env.wgsl
//! `snow_erfinv_share` and `snow_edge_distance` (the base map, `fs_snow_base`,
//! takes its distance to an upper surface's edge from them), and of the edge
//! field drawn from the base map (`fs_snow_edge`, `snow_edge_in`,
//! `snow_edge_slope`, `snow_edge_at`) with the snow's shoulder over it
//! (`snow_round`, `vs_snow_mesh`), with tests of the edge distance, the
//! end mask, the field and the shoulder.

/// erfinv(1 - 2 s) for a share `s` in (0, 1), single precision (M. Giles,
/// 2010), from the share itself so the tails keep their precision.
pub(crate) fn erfinv_share(share: f32) -> f32 {
    let mut w = -(4.0 * share * (1.0 - share)).ln();
    let mut p;
    if w < 5.0 {
        w -= 2.5;
        p = 2.810_226_4e-8_f32;
        for c in [
            3.432_739_4e-7,
            -3.523_387_7e-6,
            -4.391_506_5e-6,
            0.000_218_580_87,
            -0.001_253_725,
            -0.004_177_681_6,
            0.246_640_73,
            1.501_409_4,
        ] {
            p = c + p * w;
        }
    } else {
        w = w.sqrt() - 3.0;
        p = -0.000_200_214_26_f32;
        for c in [
            0.000_100_950_56,
            0.001_349_343_2,
            -0.003_673_428_4,
            0.005_739_507_7,
            -0.007_622_461_3,
            0.009_438_870_5,
            1.001_674,
            2.832_976_8,
        ] {
            p = c + p * w;
        }
    }
    p * (1.0 - 2.0 * share)
}

/// The signed distance (m, + inside) to where a surface ends, from its share
/// among the texels round a point weighed by a Gaussian of one texel.
pub(crate) fn edge_distance(share: f32, texel: f32) -> f32 {
    -std::f32::consts::SQRT_2 * erfinv_share(share.clamp(1e-6, 1.0 - 1e-6)) * texel
}

/// env.wgsl `SNOW_EDGE_TEXEL`: the edge field's texel, every other of the
/// base map's (`SNOW_BASE_TEXEL`).
pub(crate) const EDGE_TEXEL: f32 = 0.16;
pub(crate) const BASE_TEXEL: f32 = 0.08;
/// env.wgsl `SNOW_EDGE_SHOULDER`, `SNOW_EDGE_REACH`, `SNOW_BASE_NEAR`.
pub(crate) const EDGE_SHOULDER: f32 = 0.45;
pub(crate) const EDGE_REACH: f32 = 0.6;
pub(crate) const BASE_NEAR: f32 = 0.3;
/// env.wgsl `SNOW_EDGE_JUMP`: 85 % of `SNOW_FILL_STEP`.
pub(crate) const EDGE_JUMP: f32 = 0.42 * 0.85;
const NONE: f32 = -1e9;

/// A texel of the base map as `fs_snow_base` writes it: the upper surface,
/// the lower one (`NONE`: none), how far in from the upper's edge, and
/// whether it is known (w over 0.25).
#[derive(Clone, Copy, Debug)]
pub(crate) struct BaseTexel {
    pub upper: f32,
    pub lower: f32,
    pub inset: f32,
    pub known: bool,
}

impl BaseTexel {
    pub(crate) const UNKNOWN: Self = Self {
        upper: NONE,
        lower: NONE,
        inset: 0.0,
        known: false,
    };

    /// env.wgsl `snow_base_own`, none where it is not known.
    pub(crate) fn own(&self) -> f32 {
        if !self.known {
            NONE
        } else if self.inset > 0.0 {
            self.upper
        } else {
            self.lower
        }
    }
}

/// env.wgsl `snow_edge_slope`: the rise a metre toward the neighbour (`a`
/// ahead, `b` behind, heights or `NONE`) that changes the least.
pub(crate) fn edge_slope(a: f32, h: f32, b: f32) -> f32 {
    let da = if a > -1e8 { a - h } else { 1e9 };
    let db = if b > -1e8 { h - b } else { 1e9 };
    let d = if da.abs() < db.abs() { da } else { db };
    if d.abs() > 1e8 { 0.0 } else { (d / BASE_TEXEL).clamp(-1.0, 1.0) }
}

/// env.wgsl `snow_edge_in`: how much of base texel `v` (the shelter map's
/// height `shelter` there) the snow may lie on, for a field texel whose
/// surface would stand at `plane` there, `d` m off.
pub(crate) fn edge_in(v: BaseTexel, shelter: f32, plane: f32, d: f32, water: f32) -> f32 {
    if v.known
        && v.upper > -1e8
        && (v.upper - plane).abs() < 0.1 + 0.25 * d
        && v.inset.abs() < BASE_NEAR * 0.97
        && (v.lower < -1e8 || v.upper - v.lower > EDGE_JUMP)
    {
        return (0.5 + v.inset / EDGE_TEXEL).clamp(0.0, 1.0);
    }
    let mut h = v.own();
    if h < -1e8 {
        h = shelter;
    }
    if h < -1e8 || h < water || h < plane - EDGE_JUMP { 0.0 } else { 1.0 }
}

/// env.wgsl `snow_edge_texel_surface`: the surface whose field base texel
/// `(i, j)` holds when not its own (`NONE`: its own).
pub(crate) fn texel_surface(base: &dyn Fn(i32, i32) -> BaseTexel, i: i32, j: i32) -> f32 {
    let v = base(i, j);
    if v.known {
        let drop = v.upper > -1e8 && (v.lower < -1e8 || v.upper - v.lower > EDGE_JUMP);
        return if drop && v.inset <= 0.0 && v.inset.abs() < BASE_NEAR * 0.97 {
            v.upper
        } else {
            NONE
        };
    }
    let mut top = NONE;
    for b in -2..=2 {
        for a in -2..=2 {
            let n = base(i + a, j + b);
            if n.known {
                top = top.max(n.own());
            }
        }
    }
    top
}

/// env.wgsl `fs_snow_edge`: the field at its texel `(fx, fy)` over a base
/// map `base(i, j)` and the shelter map's heights at those texels, and the
/// surface it is of.
pub(crate) fn edge_field(
    base: &dyn Fn(i32, i32) -> BaseTexel,
    shelter: &dyn Fn(i32, i32) -> f32,
    fx: i32,
    fy: i32,
    water: f32,
) -> (f32, f32) {
    let (px, py) = (2 * fx, 2 * fy);
    let water = water + 0.05;
    let mut h = base(px, py).own();
    let upper = texel_surface(base, px, py);
    let own = upper < -1e8;
    if !own {
        h = upper;
    }
    if h < water {
        return (-EDGE_REACH, h);
    }
    let slope = if own {
        [
            edge_slope(base(px + 1, py).own(), h, base(px - 1, py).own()),
            edge_slope(base(px, py + 1).own(), h, base(px, py - 1).own()),
        ]
    } else {
        [0.0; 2]
    };
    let (mut share, mut sum) = (0.0, 0.0);
    for j in -4..=4 {
        for i in -4..=4 {
            let w = (-0.5 * (i * i + j * j) as f32).exp();
            let at = [i as f32 * EDGE_TEXEL, j as f32 * EDGE_TEXEL];
            let plane = h + slope[0] * at[0] + slope[1] * at[1];
            let (qx, qy) = (px + 2 * i, py + 2 * j);
            share += w * edge_in(base(qx, qy), shelter(qx, qy), plane, at[0].hypot(at[1]), water);
            sum += w;
        }
    }
    (edge_distance(share / sum, EDGE_TEXEL).clamp(-EDGE_REACH, EDGE_REACH), h)
}

/// env.wgsl `snow_edge_at`: the field (`field[j][i]`, `size` a side) at `(x,
/// y)` m from the base map's corner for the surface at `z`, bilinear between
/// its texels of that surface, and whether there are any.
pub(crate) fn edge_at(field: &[Vec<(f32, f32)>], x: f32, y: f32, z: f32) -> (f32, bool) {
    let size = field.len() as f32;
    let (qx, qy) = (x / EDGE_TEXEL - 0.25, y / EDGE_TEXEL - 0.25);
    if qx < 0.0 || qy < 0.0 || qx > size - 2.0 || qy > size - 2.0 {
        return (EDGE_REACH, true);
    }
    let (i, j) = (qx.floor() as usize, qy.floor() as usize);
    let (fx, fy) = (qx.fract(), qy.fract());
    let (mut sum, mut weight) = (0.0, 0.0);
    for (a, b) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
        let (f, h) = field[j + b][i + a];
        let w = if a == 0 { 1.0 - fx } else { fx } * if b == 0 { 1.0 - fy } else { fy };
        let d = ((a as f32 - fx) * EDGE_TEXEL).hypot((b as f32 - fy) * EDGE_TEXEL);
        if (h - z).abs() < 0.1 + d {
            sum += f * (w + 1e-4);
            weight += w + 1e-4;
        }
    }
    if weight < 1e-6 { (EDGE_REACH, false) } else { (sum / weight, true) }
}

/// env.wgsl `snow_round`: how much of deep snow's height stands `edge` m in
/// from its end, and how fast that falls (per m).
pub(crate) fn round(edge: f32) -> (f32, f32) {
    let u = (edge / EDGE_SHOULDER).min(1.0);
    if u >= 0.0 {
        (0.5 * u * (3.0 - u * u), 1.5 * (1.0 - u * u) / EDGE_SHOULDER)
    } else {
        ((1.5 * u).max(-2.0), 1.5 / EDGE_SHOULDER)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // a shelter map's texel, 80 m over 512
    const TEXEL: f32 = 80.0 / 512.0;

    /// The surface's share round `(x, y)` (m) over a 9 x 9 window of texels
    /// of a mask `on(x, y)` at the texels' centres, the window on the texel
    /// nearest, as fs_snow_base reads it.
    fn share_at(x: f32, y: f32, on: &dyn Fn(f32, f32) -> bool) -> f32 {
        let (sx, sy) = (x / TEXEL - 0.5, y / TEXEL - 0.5);
        let (cx, cy) = (sx.round(), sy.round());
        let (mut s, mut sum) = (0.0, 0.0);
        for j in -4..=4 {
            for i in -4..=4 {
                let (tx, ty) = (cx + i as f32, cy + j as f32);
                let (ox, oy) = (tx - sx, ty - sy);
                let w = (-0.5 * (ox * ox + oy * oy)).exp();
                if on((tx + 0.5) * TEXEL, (ty + 0.5) * TEXEL) {
                    s += w;
                }
                sum += w;
            }
        }
        s / sum
    }

    #[test]
    fn erfinv_share_inverts_the_error_function() {
        assert!(erfinv_share(0.5).abs() < 1e-6);
        // erf(0.5) = 0.520_499_9: the share 1 - 2 s = 0.5205 at s = 0.239_75
        assert!((erfinv_share(0.239_75) - 0.5).abs() < 1e-4);
        assert!((erfinv_share(1.0 - 0.239_75) + 0.5).abs() < 1e-4);
        // the tails (w >= 5): erf(2) = 0.995_322_3
        assert!((erfinv_share(0.002_338_85) - 2.0).abs() < 1e-3);
    }

    // A straight end at 0, 10, 30 and 45 degrees, off
    // the texels' lattice. Within 2 texels of the line the distance is the
    // signed distance to it within half a texel, and along the line it
    // wobbles by much less: a smooth curve, not the texels' staircase.
    #[test]
    fn a_straight_edge_at_any_angle_is_its_distance() {
        let mid = 24.0 * TEXEL + 0.037;
        for deg in [0.0_f32, 10.0, 30.0, 45.0] {
            let (nx, ny) = (deg.to_radians().cos(), deg.to_radians().sin());
            let dist = |x: f32, y: f32| (x - mid) * nx + (y - mid) * ny;
            let on = |x: f32, y: f32| dist(x, y) >= 0.0;
            let (mut sum, mut sum2, mut count) = (0.0, 0.0, 0.0);
            for j in 0..200 {
                let t = (j as f32 / 199.0 - 0.5) * 48.0 * TEXEL / 3.0;
                for off in [0.0, 1.0, 2.0] {
                    let x = mid - ny * t + nx * off * TEXEL;
                    let y = mid + nx * t + ny * off * TEXEL;
                    let err = edge_distance(share_at(x, y, &on), TEXEL) - dist(x, y);
                    assert!(err.abs() <= 0.5 * TEXEL + 1e-4, "{deg} degrees, {off} texels out: {err}");
                    if off == 0.0 {
                        sum += err;
                        sum2 += err * err;
                        count += 1.0;
                    }
                }
            }
            let mean = sum / count;
            let wobble = (sum2 / count - mean * mean).max(0.0).sqrt();
            assert!(wobble < 0.15 * TEXEL, "{deg} degrees: {wobble}");
        }
    }

    #[test]
    fn far_from_an_edge_the_distance_is_past_the_shoulder() {
        let on = |x: f32, _: f32| x >= 4.0 * TEXEL;
        // Aurora's base map keeps 0.3 m of it (`SNOW_BASE_NEAR`)
        assert!(edge_distance(share_at(20.0 * TEXEL, 3.0, &on), TEXEL) >= 0.3);
        assert!(edge_distance(share_at(1.5 * TEXEL, 3.0, &on), TEXEL) < -0.2);
    }

    // ---- the edge field (`fs_snow_edge`) over a base map made of a
    // straight edge: texels of SIDE x SIDE at 8 cm, the field's of half
    const SIDE: i32 = 96;
    const WATER: f32 = 10.0;

    /// The base map `fs_snow_base` writes round a straight edge (`dist`: + on
    /// the upper surface, at `upper` m) above `lower` (or nothing that is
    /// ground: a face going down, at `face` m in the shelter map), and its
    /// edge field.
    struct Edge<'a> {
        dist: &'a dyn Fn(f32, f32) -> f32,
        upper: &'a dyn Fn(f32, f32) -> f32,
        lower: Option<f32>,
        face: f32,
    }

    impl Edge<'_> {
        fn centre(i: i32) -> f32 {
            (i as f32 + 0.5) * BASE_TEXEL
        }

        fn base(&self, i: i32, j: i32) -> BaseTexel {
            if !(0..SIDE).contains(&i) || !(0..SIDE).contains(&j) {
                return BaseTexel::UNKNOWN;
            }
            let (x, y) = (Self::centre(i), Self::centre(j));
            let d = (self.dist)(x, y);
            let upper = (self.upper)(x, y);
            match (d > 0.0, self.lower) {
                (true, Some(lower)) if d < BASE_NEAR => BaseTexel {
                    upper,
                    lower,
                    inset: d.min(BASE_NEAR * 0.98),
                    known: true,
                },
                (true, None) if d < BASE_NEAR => BaseTexel {
                    upper,
                    lower: NONE,
                    inset: d.min(BASE_NEAR * 0.98),
                    known: true,
                },
                (true, _) => BaseTexel {
                    upper,
                    lower: NONE,
                    inset: BASE_NEAR,
                    known: true,
                },
                (false, Some(lower)) if -d < BASE_NEAR => BaseTexel {
                    upper,
                    lower,
                    inset: d,
                    known: true,
                },
                (false, Some(lower)) => BaseTexel {
                    upper: lower,
                    lower: NONE,
                    inset: BASE_NEAR,
                    known: true,
                },
                (false, None) => BaseTexel::UNKNOWN,
            }
        }

        fn shelter(&self, i: i32, j: i32) -> f32 {
            let (x, y) = (Self::centre(i), Self::centre(j));
            if (self.dist)(x, y) > 0.0 {
                (self.upper)(x, y)
            } else {
                self.lower.unwrap_or(self.face)
            }
        }

        fn field(&self) -> Vec<Vec<(f32, f32)>> {
            let base = |i, j| self.base(i, j);
            let shelter = |i, j| self.shelter(i, j);
            (0..SIDE / 2)
                .map(|fy| (0..SIDE / 2).map(|fx| edge_field(&base, &shelter, fx, fy, WATER)).collect())
                .collect()
        }
    }

    fn flat(z: f32) -> impl Fn(f32, f32) -> f32 {
        move |_, _| z
    }

    /// The field for the surface at `z` (past its end where it has none
    /// there).
    fn on(field: &[Vec<(f32, f32)>], x: f32, y: f32, z: f32) -> f32 {
        match edge_at(field, x, y, z) {
            (f, true) => f,
            _ => -EDGE_REACH,
        }
    }

    // The field: a straight end (a ledge's top 1 m over
    // the ground) at 0, 10, 30 and 45 degrees, off the texels' lattice.
    // Within 2 texels of the line the field is the signed distance to it
    // within a quarter of a texel (the base map's own distance places the
    // line between the texels), out to the shoulder within 6 cm, and along
    // the line it wobbles by much less than a texel.
    #[test]
    fn the_edge_field_is_the_distance_to_a_drop_at_any_angle() {
        let mid = 0.5 * SIDE as f32 * BASE_TEXEL + 0.037;
        for deg in [0.0_f32, 10.0, 30.0, 45.0] {
            let (nx, ny) = (deg.to_radians().cos(), deg.to_radians().sin());
            let dist = |x: f32, y: f32| (x - mid) * nx + (y - mid) * ny;
            let edge = Edge {
                dist: &dist,
                upper: &flat(12.0),
                lower: Some(11.0),
                face: 11.0,
            };
            let field = edge.field();
            let (mut sum, mut sum2, mut count) = (0.0, 0.0, 0.0);
            for j in 0..200 {
                let t = (j as f32 / 199.0 - 0.5) * SIDE as f32 * BASE_TEXEL / 3.0;
                for off in [-1.0, 0.0, 1.0, 2.0, 2.8] {
                    let x = mid - ny * t + nx * off * EDGE_TEXEL;
                    let y = mid + nx * t + ny * off * EDGE_TEXEL;
                    let err = on(&field, x, y, 12.0) - dist(x, y);
                    let tol = if off > 2.0 { 0.06 } else { 0.25 * EDGE_TEXEL };
                    assert!(err.abs() <= tol, "{deg} degrees, {off} texels in: {err}");
                    if off == 0.0 {
                        sum += err;
                        sum2 += err * err;
                        count += 1.0;
                    }
                }
            }
            let mean = sum / count;
            let wobble = (sum2 / count - mean * mean).max(0.0).sqrt();
            assert!(wobble < 0.1 * EDGE_TEXEL, "{deg} degrees: {wobble}");
        }
    }

    // The mask: what ends the layer and what does not.
    #[test]
    fn the_layer_ends_at_a_drop_and_not_at_a_wall_or_a_step_it_fills() {
        let mid = 0.5 * SIDE as f32 * BASE_TEXEL + 0.011;
        let dist = |x: f32, _: f32| x - mid;
        let at = |field: &Vec<Vec<(f32, f32)>>, d: f32, z: f32| on(field, mid + d, mid, z);
        // a block 1 m high: its top ends at its edge, the ground at its foot
        // keeps its snow up to the wall (within 30 cm the base map's texels
        // there hold the top's field, past its end: the ground's snow is
        // the base map's fill there, `vs_snow_mesh`)
        let block = Edge {
            dist: &dist,
            upper: &flat(12.0),
            lower: Some(11.0),
            face: 11.0,
        };
        let field = block.field();
        assert!(at(&field, 0.0, 12.0).abs() < 0.03, "the top's edge: {}", at(&field, 0.0, 12.0));
        assert!(at(&field, 0.3, 12.0) > 0.25, "the top 30 cm in");
        for d in [-0.35, -0.5, -1.0] {
            assert!(
                at(&field, d, 11.0) >= EDGE_SHOULDER,
                "the ground {d} m from the wall's foot: {}",
                at(&field, d, 11.0)
            );
        }
        // a kerb 20 cm high is a step the snow fills: no end on either side
        let kerb = Edge {
            dist: &dist,
            upper: &flat(11.2),
            lower: Some(11.0),
            face: 11.0,
        };
        let field = kerb.field();
        for d in [-0.3, -0.05, 0.05, 0.3] {
            let z = if d > 0.0 { 11.2 } else { 11.0 };
            assert!(at(&field, d, z) >= EDGE_SHOULDER, "{d} m from a kerb's edge: {}", at(&field, d, z));
        }
        // a drop into what is no ground (a face going down, a pit): the end
        let pit = Edge {
            dist: &dist,
            upper: &flat(12.0),
            lower: None,
            face: 10.5,
        };
        let field = pit.field();
        assert!(at(&field, 0.0, 12.0).abs() < 0.03, "the pit's edge: {}", at(&field, 0.0, 12.0));
        assert!(at(&field, -0.2, 12.0) < -0.1, "past it");
        // nothing at all past an edge: the end
        let none = Edge {
            dist: &dist,
            upper: &flat(12.0),
            lower: None,
            face: NONE,
        };
        assert!(at(&none.field(), 0.0, 12.0).abs() < 0.03);
        // a 10 degree slope keeps its snow; under the water's 5 cm, none
        let rise = 10.0_f32.to_radians().tan();
        let slope = Edge {
            dist: &|_, _| 10.0,
            upper: &|x, _| 11.0 + x * rise,
            lower: None,
            face: NONE,
        };
        assert!(at(&slope.field(), 0.0, 11.0 + mid * rise) >= EDGE_SHOULDER);
        let wet = Edge {
            dist: &|_, _| 10.0,
            upper: &flat(WATER + 0.04),
            lower: None,
            face: NONE,
        };
        assert!((edge_at(&wet.field(), mid, mid, WATER + 0.04).0 + EDGE_REACH).abs() < 1e-5);
        // a shore: the ground ends where it goes under the water
        let shore = Edge {
            dist: &dist,
            upper: &flat(WATER + 0.5),
            lower: Some(WATER - 0.5),
            face: NONE,
        };
        assert!(at(&shore.field(), 0.0, WATER + 0.5).abs() < 0.03);
    }

    // At a drop's edge the grid's
    // corners stand at the shoulder over the field, those past it on down
    // along the same line (`snow_round`), so where the field is 0 the snow
    // meets the surface whatever the triangles. Along the field's 0 contour,
    // inside each triangle of cells 4 to 24 cm at any angle, the snow stands
    // within the shoulder's bend over a cell of the surface (for 20 cm of
    // snow, under 4 mm at 24 cm cells, about 1 mm at 16 cm), where the
    // shoulder of before (a square's bend over at most 28.5 cm, past the
    // edge down at 1 / depth a metre, on the same distance) stood up to 35
    // and 17 mm: the teeth, a cell apart, it left along a ledge's top.
    #[test]
    fn the_snow_meets_the_surface_along_the_end_whatever_the_cells() {
        let deep = 0.2_f32;
        let before = |f: f32| {
            if f >= 0.0 {
                let w = (1.6 * deep).clamp(0.08, BASE_NEAR * 0.95);
                let u = (f / w).clamp(0.0, 1.0);
                1.0 - (1.0 - u) * (1.0 - u)
            } else {
                (f / deep).max(-0.6)
            }
        };
        let mid = 0.5 * SIDE as f32 * BASE_TEXEL + 0.0137;
        for deg in [0.0_f32, 20.0, 30.0, 45.0] {
            let (nx, ny) = (deg.to_radians().cos(), deg.to_radians().sin());
            let dist = |x: f32, y: f32| (x - mid) * nx + (y - mid) * ny;
            let field = Edge {
                dist: &dist,
                upper: &flat(12.0),
                lower: Some(11.0),
                face: 11.0,
            }
            .field();
            for cell in [0.04_f32, 0.08, 0.16, 0.24] {
                let origin = mid - 1.0 + 0.0071;
                // the corners' field and heights over the upper surface, now
                // and before
                let corner = |i: i32, j: i32| {
                    let (x, y) = (origin + i as f32 * cell, origin + j as f32 * cell);
                    let f = on(&field, x, y, 12.0);
                    (f, deep * round(f).0, deep * before(f))
                };
                let (mut worst, mut worst_before) = (0.0_f32, 0.0_f32);
                let cells = (2.0 / cell) as i32;
                for j in 0..cells {
                    for i in 0..cells {
                        // the cell's two triangles, as the grid splits it
                        for tri in [[(0, 0), (1, 0), (1, 1)], [(0, 0), (1, 1), (0, 1)]] {
                            let c = tri.map(|(a, b)| corner(i + a, j + b));
                            // where the field crosses 0 along each side
                            for k in 0..3 {
                                let (a, b) = (c[k], c[(k + 1) % 3]);
                                if (a.0 > 0.0) != (b.0 > 0.0) {
                                    let t = a.0 / (a.0 - b.0);
                                    worst = worst.max((a.1 + (b.1 - a.1) * t).abs());
                                    worst_before = worst_before.max((a.2 + (b.2 - a.2) * t).abs());
                                }
                            }
                        }
                    }
                }
                let tol = 0.15 * deep * (cell / EDGE_SHOULDER).powi(3);
                assert!(worst <= tol + 2e-4, "{deg} degrees, {cell} m cells: {worst} m (within {tol})");
                if cell >= 0.08 {
                    assert!(
                        worst < 0.7 * worst_before,
                        "{deg} degrees, {cell} m cells: {worst} m, before {worst_before} m"
                    );
                }
            }
        }
    }

    // Two lattices give the same height at the same
    // world points (the field is the world's, not the grid's): equal where
    // their corners coincide, and the coarse one within its interpolation's
    // error of the fine one (on the upper surface and as far past its end
    // as a cell's corner goes on down).
    #[test]
    fn two_cell_sizes_give_the_same_shoulder() {
        let mid = 0.5 * SIDE as f32 * BASE_TEXEL + 0.041;
        let (nx, ny) = (30.0_f32.to_radians().cos(), 30.0_f32.to_radians().sin());
        let dist = |x: f32, y: f32| (x - mid) * nx + (y - mid) * ny;
        let field = Edge {
            dist: &dist,
            upper: &flat(12.0),
            lower: Some(11.0),
            face: 11.0,
        }
        .field();
        let height = |x: f32, y: f32| 0.25 * round(on(&field, x, y, 12.0)).0;
        for s in [0.04_f32, 0.08, 0.16] {
            let tol = 0.25 * (2.0 / (EDGE_SHOULDER * EDGE_SHOULDER)) * (2.0 * s) * (2.0 * s) / 8.0 * 2.0 + 1e-3;
            let x0 = mid - 1.2;
            for j in 0..(2.0 / s) as i32 {
                for i in 0..(2.0 / s) as i32 {
                    let (x, y) = (x0 + i as f32 * s, mid - 1.0 + j as f32 * s);
                    let (cx, cy) = (x0 + (i / 2) as f32 * 2.0 * s, mid - 1.0 + (j / 2) as f32 * 2.0 * s);
                    if dist(cx, cy)
                        .min(dist(cx + 2.0 * s, cy + 2.0 * s))
                        .min(dist(cx + 2.0 * s, cy))
                        .min(dist(cx, cy + 2.0 * s))
                        < -0.15
                    {
                        continue;
                    }
                    let (fx, fy) = ((x - cx) / (2.0 * s), (y - cy) / (2.0 * s));
                    let lerp = |a: f32, b: f32, t: f32| a + (b - a) * t;
                    let coarse = lerp(
                        lerp(height(cx, cy), height(cx + 2.0 * s, cy), fx),
                        lerp(height(cx, cy + 2.0 * s), height(cx + 2.0 * s, cy + 2.0 * s), fx),
                        fy,
                    );
                    if i % 2 == 0 && j % 2 == 0 {
                        assert!((coarse - height(x, y)).abs() < 1e-6);
                    }
                    assert!(
                        (coarse - height(x, y)).abs() <= tol,
                        "{s} m: {} over {tol} at {}",
                        (coarse - height(x, y)).abs(),
                        dist(x, y)
                    );
                }
            }
        }
    }

    #[test]
    fn the_shoulder_goes_on_down_past_the_end_along_its_line() {
        assert_eq!(round(0.0).0, 0.0);
        assert_eq!(round(EDGE_SHOULDER).0, 1.0);
        assert_eq!(round(1.0).0, 1.0);
        // its slope the same either side of the end
        assert!((round(1e-4).1 - round(-1e-4).1).abs() < 1e-3);
        assert!((round(-0.1).0 + 0.1 * 1.5 / EDGE_SHOULDER).abs() < 1e-6);
        // and no bend at the end, on either side
        let bend = |f: f32| (round(f + 0.01).0 - 2.0 * round(f).0 + round(f - 0.01).0) / 1e-4;
        assert!(bend(0.0).abs() < 0.2, "{}", bend(0.0));
        assert_eq!(round(-5.0).0, -2.0);
    }
}

//! What the instruments are made of: arcs with round ends, scales and flat
//! shapes. Angles are in degrees, clockwise from the top.

use egui::{Color32, Mesh, Painter, Pos2, Shape, Stroke, Vec2, pos2, vec2};

/// The point of the circle of radius `r` around `c` at `angle`.
pub fn polar(c: Pos2, r: f32, angle: f32) -> Pos2 {
    let a = angle.to_radians();
    c + vec2(a.sin(), -a.cos()) * r
}

pub fn mix(a: Color32, b: Color32, t: f32) -> Color32 {
    a.lerp_to_gamma(b, t.clamp(0.0, 1.0))
}

fn vertex(mesh: &mut Mesh, at: Pos2, color: Color32) -> u32 {
    let index = mesh.vertices.len() as u32;
    mesh.colored_vertex(at, color);
    index
}

/// The part of a ring between the radii `r` and the angles `a`, its color
/// given by the angle and 0 (inner edge) to 1 (outer edge). A mesh has no
/// smoothing: its edges fade over a pixel.
pub fn band(painter: &Painter, c: Pos2, r: [f32; 2], a: [f32; 2], color: impl Fn(f32, f32) -> Color32) {
    let half = 0.5 / painter.pixels_per_point();
    if r[1] <= r[0] + 2.0 * half || a[1] <= a[0] {
        return;
    }
    let inner = if r[0] > half { r[0] - half } else { 0.0 };
    let rows = [
        (inner, 0.0, r[0] <= half),
        (r[0] + half, 0.0, true),
        (r[1] - half, 1.0, true),
        (r[1] + half, 1.0, false),
    ];
    let steps = ((a[1] - a[0]) / 4.0).ceil().max(1.0) as u32;
    let mut mesh = Mesh::default();
    for i in 0..=steps {
        let angle = a[0] + (a[1] - a[0]) * i as f32 / steps as f32;
        for (radius, t, solid) in rows {
            let color = if solid { color(angle, t) } else { Color32::TRANSPARENT };
            vertex(&mut mesh, polar(c, radius, angle), color);
        }
    }
    for i in 0..steps {
        for row in 0..3 {
            let (at, next) = (i * 4 + row, (i + 1) * 4 + row);
            mesh.add_triangle(at, at + 1, next);
            mesh.add_triangle(next, at + 1, next + 1);
        }
    }
    painter.add(Shape::mesh(mesh));
}

/// An arc of the circle of radius `r`, `width` thick, with round ends.
/// `color` is opaque: the ends lie over the arc.
pub fn arc(painter: &Painter, c: Pos2, r: f32, width: f32, a: [f32; 2], color: impl Fn(f32) -> Color32) {
    let a = [a[0].min(a[1]), a[0].max(a[1])];
    band(painter, c, [r - width * 0.5, r + width * 0.5], a, |angle, _| color(angle));
    for end in a {
        painter.circle_filled(polar(c, r, end), width * 0.5, color(end));
    }
}

pub fn filled(painter: &Painter, points: Vec<Pos2>, color: Color32) {
    painter.add(Shape::convex_polygon(points, color, Stroke::NONE));
}

/// `points` (around the origin, y down), turned clockwise by `angle` and
/// placed at `c`.
pub fn turned(c: Pos2, scale: f32, angle: f32, points: &[(f32, f32)]) -> Vec<Pos2> {
    let (sin, cos) = angle.to_radians().sin_cos();
    points
        .iter()
        .map(|(x, y)| c + vec2(x * cos - y * sin, x * sin + y * cos) * scale)
        .collect()
}

/// The side of the line through `at` that `down` points to, inside the
/// circle: what is under the horizon.
pub fn under(c: Pos2, r: f32, down: Vec2, offset: f32) -> Vec<Pos2> {
    const STEPS: usize = 48;
    let half = offset.clamp(-0.98, 0.98).acos();
    let middle = down.y.atan2(down.x);
    (0..=STEPS)
        .map(|i| {
            let angle = middle - half + 2.0 * half * i as f32 / STEPS as f32;
            c + vec2(angle.cos(), angle.sin()) * r
        })
        .collect()
}

/// What of a convex outline is inside the circle.
pub fn in_circle(points: &[Pos2], c: Pos2, r: f32) -> Vec<Pos2> {
    const SIDES: usize = 60;
    let mut out = points.to_vec();
    for i in 0..SIDES {
        let (sin, cos) = (std::f32::consts::TAU * i as f32 / SIDES as f32).sin_cos();
        let beyond = |at: Pos2| (at - c).dot(vec2(cos, sin)) - r;
        let mut kept = Vec::with_capacity(out.len() + 1);
        for (k, b) in out.iter().enumerate() {
            let a = out[(k + out.len() - 1) % out.len()];
            let (da, db) = (beyond(a), beyond(*b));
            if (da > 0.0) != (db > 0.0) {
                kept.push(a + (*b - a) * (da / (da - db)));
            }
            if db <= 0.0 {
                kept.push(*b);
            }
        }
        out = kept;
        if out.len() < 3 {
            return Vec::new();
        }
    }
    out
}

/// The part inside the circle of a picture whose corners are given (north-
/// west, north-east, south-east, south-west).
pub fn round_picture(painter: &Painter, texture: egui::TextureId, corners: [Pos2; 4], c: Pos2, r: f32, tint: Color32) {
    let (east, south) = (corners[1] - corners[0], corners[3] - corners[0]);
    let (width, height) = (east.length_sq(), south.length_sq());
    if width <= 0.0 || height <= 0.0 {
        return;
    }
    let mut mesh = Mesh::with_texture(texture);
    for at in in_circle(&corners, c, r) {
        let from = at - corners[0];
        mesh.vertices.push(egui::epaint::Vertex {
            pos: at,
            uv: pos2(from.dot(east) / width, from.dot(south) / height),
            color: tint,
        });
    }
    for i in 2..mesh.vertices.len() as u32 {
        mesh.add_triangle(0, i - 1, i);
    }
    painter.add(Shape::mesh(mesh));
}

/// The end of a scale that holds `need`, and the step between its figures:
/// 1, 2 or 5 times a power of ten, at most ten steps.
pub fn scale(need: f32) -> (f32, f32) {
    let need = if need.is_finite() { need.max(0.1) } else { 0.1 };
    let power = 10f32.powf((need / 10.0).log10().floor());
    let step = [1.0, 2.0, 5.0, 10.0]
        .into_iter()
        .map(|k| k * power)
        .find(|step| step * 10.0 >= need * 0.999)
        .unwrap_or(10.0 * power);
    ((need / step - 0.001).ceil().max(1.0) * step, step)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_scale_holds_its_figure_in_at_most_ten_round_steps() {
        for (need, full, step) in [
            (16.0, 16.0, 2.0),
            (95.0, 100.0, 10.0),
            (101.0, 120.0, 20.0),
            (4.2, 4.5, 0.5),
            (10.0, 10.0, 1.0),
        ] {
            let (f, s) = scale(need);
            assert!((f - full).abs() < 0.01 && (s - step).abs() < 0.01, "{need}: {f} {s}");
        }
        for need in [0.0, -3.0, f32::NAN, f32::INFINITY, 1e9] {
            let (f, s) = scale(need);
            assert!(f > 0.0 && s > 0.0 && f / s < 10.5, "{need}: {f} {s}");
        }
    }

    #[test]
    fn a_picture_is_cut_at_the_circle() {
        let c = pos2(50.0, 50.0);
        let square = |side: f32| {
            [
                c + vec2(-side, -side),
                c + vec2(side, -side),
                c + vec2(side, side),
                c + vec2(-side, side),
            ]
        };
        let cut = in_circle(&square(100.0), c, 20.0);
        assert!(cut.len() > 20 && cut.iter().all(|at| (*at - c).length() < 20.1));
        // whole inside, and far outside
        assert_eq!(in_circle(&square(5.0), c, 20.0).len(), 4);
        assert!(in_circle(&square(5.0), pos2(500.0, 0.0), 20.0).is_empty());
    }

    #[test]
    fn angles_run_clockwise_from_the_top() {
        let at = polar(Pos2::ZERO, 10.0, 90.0);
        assert!((at - pos2(10.0, 0.0)).length() < 1e-4);
        let up = turned(Pos2::ZERO, 1.0, 90.0, &[(0.0, -10.0)])[0];
        assert!((up - at).length() < 1e-4);
    }
}

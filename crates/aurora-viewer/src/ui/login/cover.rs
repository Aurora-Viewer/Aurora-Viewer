//! The cover of an account card on the login screen: the last place's
//! picture (or the card's Aurora gradient, before a first visit) from edge to
//! edge at the top of the card, melting into its glass, with the profile
//! picture, the name and the place standing on it (`carousel.rs`). One
//! picture per card instead of a portrait block above a separate place
//! thumbnail.

use egui::epaint::{Mesh, Vertex};
use egui::{Color32, Pos2, Rect, Shape, TextureId, Vec2};
use std::f32::consts::FRAC_PI_2;

/// How the cover fades out down its height: (fraction of the height,
/// opacity). Solid down to the profile picture's middle, then an eased fall
/// to nothing, so the picture ends in the glass and not on an edge, and the
/// name written over its lower part stays readable on a bright sky. The
/// opacity is carried by the vertices: whatever is behind the card shows
/// through, a glass or an opaque skin alike, with no colour of our own to
/// match.
const FADE: [(f32, f32); 5] = [(0.0, 1.0), (0.42, 1.0), (0.66, 0.55), (0.86, 0.18), (1.0, 0.0)];

/// Rows that round each top corner.
const ARC_ROWS: usize = 4;

/// Opacity of the cover at `t`, a fraction of its height.
fn fade(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    FADE.windows(2).find(|pair| t <= pair[1].0).map_or(0.0, |pair| {
        let ((t0, a0), (t1, a1)) = (pair[0], pair[1]);
        a0 + (a1 - a0) * ((t - t0) / (t1 - t0))
    })
}

/// The part of a picture of `size` that fills a frame of `aspect` (width /
/// height) without stretching it, in texture coordinates: the whole height,
/// centred across, for a wider picture; the whole width for a taller one,
/// `bias` down its height (0 keeps the top, 0.5 the middle), since the face
/// of a portrait is in its upper part.
pub(super) fn crop(size: Vec2, aspect: f32, bias: f32) -> Rect {
    let whole = Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0));
    if !(size.x > 0.0 && size.y > 0.0 && aspect.is_finite() && aspect > 0.0) {
        return whole;
    }
    let source = size.x / size.y;
    if source > aspect {
        let width = aspect / source;
        Rect::from_min_size(Pos2::new((1.0 - width) / 2.0, 0.0), Vec2::new(width, 1.0))
    } else {
        let height = source / aspect;
        Rect::from_min_size(Pos2::new(0.0, (1.0 - height) * bias.clamp(0.0, 1.0)), Vec2::new(1.0, height))
    }
}

/// The cover over `rect` as rows of two vertices, top to bottom: the top
/// corners rounded by `radius`, each row's left and right colours from
/// `colors`, faded by `FADE`; `uv` is the part of `texture` the rect shows.
fn mesh(rect: Rect, radius: f32, texture: TextureId, uv: Rect, colors: (Color32, Color32)) -> Mesh {
    let mut mesh = Mesh::with_texture(texture);
    if !rect.is_positive() {
        return mesh;
    }
    let radius = radius.clamp(0.0, (rect.width() / 2.0).min(rect.height()));
    // (depth from the top, inset from each side)
    let mut rows = Vec::with_capacity(ARC_ROWS + FADE.len() + 1);
    if radius > 0.0 {
        for step in 0..ARC_ROWS {
            let angle = step as f32 / ARC_ROWS as f32 * FRAC_PI_2;
            rows.push((radius - radius * angle.cos(), radius - radius * angle.sin()));
        }
        rows.push((radius, 0.0));
    }
    rows.extend(
        FADE.iter()
            .map(|&(t, _)| (t * rect.height(), 0.0))
            .filter(|&(depth, _)| radius == 0.0 || depth > radius),
    );
    for (depth, inset) in rows {
        let alpha = fade(depth / rect.height());
        for (x, color) in [(rect.left() + inset, colors.0), (rect.right() - inset, colors.1)] {
            let pos = Pos2::new(x, rect.top() + depth);
            let at = (pos - rect.min) / rect.size();
            mesh.vertices.push(Vertex {
                pos,
                uv: uv.min + at * uv.size(),
                color: color.gamma_multiply(alpha),
            });
        }
    }
    let rows = (mesh.vertices.len() / 2) as u32;
    for row in 0..rows.saturating_sub(1) {
        let (a, b, c, d) = (2 * row, 2 * row + 1, 2 * row + 2, 2 * row + 3);
        mesh.add_triangle(a, b, d);
        mesh.add_triangle(a, d, c);
    }
    mesh
}

/// The place's picture as the cover, cropped to fill `rect` without
/// stretching.
pub(super) fn picture(rect: Rect, radius: f32, texture: &egui::TextureHandle) -> Shape {
    let uv = crop(texture.size_vec2(), rect.width() / rect.height().max(1.0), 0.5);
    let tint = crate::ui::widgets::PICTURE_TINT;
    Shape::mesh(mesh(rect, radius, texture.id(), uv, (tint, tint)))
}

/// The cover of an account with no place yet: the card's gradient, `left`
/// across its top left and `right` across its top right.
pub(super) fn gradient(rect: Rect, radius: f32, left: Color32, right: Color32) -> Shape {
    let uv = Rect::from_min_max(egui::epaint::WHITE_UV, egui::epaint::WHITE_UV);
    Shape::mesh(mesh(rect, radius, TextureId::default(), uv, (left, right)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect() -> Rect {
        Rect::from_min_size(Pos2::new(10.0, 20.0), Vec2::new(264.0, 148.0))
    }

    #[test]
    fn the_cover_is_solid_at_the_top_and_gone_at_the_bottom() {
        assert_eq!(fade(0.0), 1.0);
        assert_eq!(fade(0.42), 1.0);
        assert_eq!(fade(1.0), 0.0);
        let mut last = 1.0;
        for step in 0..=100 {
            let alpha = fade(step as f32 / 100.0);
            assert!(alpha <= last + f32::EPSILON, "the fade never comes back");
            last = alpha;
        }
    }

    #[test]
    fn a_wide_picture_keeps_its_height_and_a_tall_one_its_width() {
        // a 16:9 place picture in a 16:9 cover: the whole picture
        let uv = crop(Vec2::new(512.0, 288.0), 512.0 / 288.0, 0.5);
        assert!((uv.width() - 1.0).abs() < 1e-5 && (uv.height() - 1.0).abs() < 1e-5);
        // a 16:9 picture in a square: the middle of its width
        let uv = crop(Vec2::new(512.0, 288.0), 1.0, 0.25);
        assert!((uv.height() - 1.0).abs() < 1e-5);
        assert!((uv.center().x - 0.5).abs() < 1e-5);
        assert!((uv.width() - 288.0 / 512.0).abs() < 1e-5);
        // a portrait in a square: the whole width, nearer its top
        let uv = crop(Vec2::new(300.0, 400.0), 1.0, 0.25);
        assert!((uv.width() - 1.0).abs() < 1e-5);
        assert!((uv.height() - 0.75).abs() < 1e-5);
        assert!((uv.top() - 0.0625).abs() < 1e-5);
        // nothing to measure: the whole picture
        assert_eq!(crop(Vec2::ZERO, 1.0, 0.5), Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)));
        assert_eq!(
            crop(Vec2::splat(64.0), f32::NAN, 0.5),
            Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0))
        );
    }

    #[test]
    fn the_mesh_stays_in_its_rect_and_fades_into_the_card() {
        let uv = Rect::from_min_max(Pos2::new(0.2, 0.0), Pos2::new(0.8, 1.0));
        for radius in [0.0, 3.0, 12.0] {
            let mesh = mesh(rect(), radius, TextureId::User(1), uv, (Color32::RED, Color32::BLUE));
            assert!(mesh.is_valid());
            assert_eq!(mesh.vertices.len() % 2, 0);
            assert_eq!(mesh.indices.len(), (mesh.vertices.len() / 2 - 1) * 6);
            for vertex in &mesh.vertices {
                assert!(rect().expand(1e-3).contains(vertex.pos));
                assert!(uv.expand(1e-5).contains(vertex.uv));
            }
            let top = &mesh.vertices[..2];
            let bottom = &mesh.vertices[mesh.vertices.len() - 2..];
            assert!(top.iter().all(|vertex| vertex.color.a() == 255));
            assert!(bottom.iter().all(|vertex| vertex.color.a() == 0));
            assert!(bottom.iter().all(|vertex| vertex.pos.y == rect().bottom()));
            // the top row is inset by the corner radius on both sides
            assert!((top[0].pos.x - (rect().left() + radius)).abs() < 1e-3);
            assert!((top[1].pos.x - (rect().right() - radius)).abs() < 1e-3);
            // rows go down, never up
            assert!(mesh.vertices.windows(2).all(|pair| pair[1].pos.y >= pair[0].pos.y));
        }
    }

    #[test]
    fn an_empty_rect_draws_nothing() {
        let empty = Rect::from_min_size(Pos2::new(5.0, 5.0), Vec2::new(0.0, 40.0));
        let mesh = mesh(empty, 3.0, TextureId::default(), rect(), (Color32::RED, Color32::RED));
        assert!(mesh.vertices.is_empty() && mesh.indices.is_empty());
    }
}

// Ported from MCD Next (tools/make_appearance_icons.py),
// Copyright (C) 2026 novamcdowell (McDowells), contributed by the author under GPL-3.0-or-later.

//! The Shape Studio's region pictograms, MCD Next's own artwork drawn as
//! vectors: a silhouette (the face, or the body) in a quiet colour, the part
//! a slider edits over it in the accent colour. Two layers, as MCD's
//! `ic_region_base_*` and `ic_region_<name>` icons, on MCD's 28-unit grid.

use crate::shape_editor::studio::Region;
use egui::{Color32, Painter, Pos2, Rect, Shape, Stroke};

/// MCD's drawing grid.
const GRID: f32 = 28.0;

struct Pen<'a> {
    painter: &'a Painter,
    rect: Rect,
    color: Color32,
}

impl Pen<'_> {
    fn p(&self, x: f32, y: f32) -> Pos2 {
        self.rect.min + egui::vec2(x, y) * (self.rect.width() / GRID)
    }

    fn k(&self) -> f32 {
        self.rect.width() / GRID
    }

    fn poly(&self, pts: &[(f32, f32)]) {
        let points: Vec<Pos2> = pts.iter().map(|&(x, y)| self.p(x, y)).collect();
        self.painter.add(Shape::convex_polygon(points, self.color, Stroke::NONE));
    }

    fn ellipse(&self, cx: f32, cy: f32, rx: f32, ry: f32) {
        let pts: Vec<(f32, f32)> = (0..24)
            .map(|i| {
                let a = i as f32 / 24.0 * std::f32::consts::TAU;
                (cx + rx * a.cos(), cy + ry * a.sin())
            })
            .collect();
        self.poly(&pts);
    }

    /// A line with round caps and joins, `w` grid units wide.
    fn line(&self, pts: &[(f32, f32)], w: f32) {
        let width = (w * self.k()).max(1.0);
        let points: Vec<Pos2> = pts.iter().map(|&(x, y)| self.p(x, y)).collect();
        for q in &points {
            self.painter.circle_filled(*q, width * 0.5, self.color);
        }
        self.painter.add(Shape::line(points, Stroke::new(width, self.color)));
    }
}

fn quad(p0: (f32, f32), c: (f32, f32), p1: (f32, f32)) -> Vec<(f32, f32)> {
    (0..=16)
        .map(|i| {
            let t = i as f32 / 16.0;
            let (a, b, d) = ((1.0 - t) * (1.0 - t), 2.0 * (1.0 - t) * t, t * t);
            (a * p0.0 + b * c.0 + d * p1.0, a * p0.1 + b * c.1 + d * p1.1)
        })
        .collect()
}

fn cubic(p0: (f32, f32), c0: (f32, f32), c1: (f32, f32), p1: (f32, f32)) -> Vec<(f32, f32)> {
    (0..=16)
        .map(|i| {
            let t = i as f32 / 16.0;
            let u = 1.0 - t;
            let (a, b, c, d) = (u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t);
            (a * p0.0 + b * c0.0 + c * c1.0 + d * p1.0, a * p0.1 + b * c0.1 + c * c1.1 + d * p1.1)
        })
        .collect()
}

fn neck(pen: &Pen) {
    pen.poly(&[(11.2, 17.0), (16.8, 17.0), (16.8, 22.0), (11.2, 22.0)]);
}

fn face_base(pen: &Pen) {
    let mut shoulders = cubic((3.0, 27.0), (3.8, 23.0), (7.4, 21.0), (14.0, 21.0));
    shoulders.extend(cubic((14.0, 21.0), (20.6, 21.0), (24.2, 23.0), (25.0, 27.0)));
    pen.poly(&shoulders);
    neck(pen);
    pen.ellipse(14.0, 11.0, 7.0, 8.3);
}

fn torso(pen: &Pen) {
    pen.poly(&[(9.5, 7.2), (18.5, 7.2), (17.9, 15.2), (10.1, 15.2)]);
}

fn hips(pen: &Pen) {
    pen.poly(&[(10.2, 15.0), (17.8, 15.0), (18.1, 18.0), (9.9, 18.0)]);
}

fn arms(pen: &Pen) {
    pen.line(&[(9.6, 7.6), (7.4, 15.5)], 2.0);
    pen.line(&[(18.4, 7.6), (20.6, 15.5)], 2.0);
}

fn legs(pen: &Pen) {
    pen.line(&[(11.6, 18.0), (11.6, 26.4)], 2.4);
    pen.line(&[(16.4, 18.0), (16.4, 26.4)], 2.4);
}

fn body_base(pen: &Pen) {
    pen.ellipse(14.0, 3.4, 2.4, 2.4);
    torso(pen);
    hips(pen);
    arms(pen);
    legs(pen);
}

fn part(pen: &Pen, region: Region) {
    match region {
        Region::Head => pen.ellipse(14.0, 11.0, 7.0, 8.3),
        Region::Brow => {
            pen.line(&quad((8.6, 7.6), (11.0, 6.0), (13.0, 7.4)), 1.6);
            pen.line(&quad((15.0, 7.4), (17.0, 6.0), (19.4, 7.6)), 1.6);
        }
        Region::Eyes => {
            pen.ellipse(11.0, 10.0, 1.9, 1.2);
            pen.ellipse(17.0, 10.0, 1.9, 1.2);
        }
        Region::Ears => {
            pen.ellipse(6.8, 11.5, 1.6, 2.6);
            pen.ellipse(21.2, 11.5, 1.6, 2.6);
        }
        Region::Nose => pen.poly(&[(14.0, 9.5), (15.6, 14.4), (12.4, 14.4)]),
        Region::Mouth => pen.ellipse(14.0, 16.2, 2.9, 1.1),
        Region::Chin => {
            let mut c = quad((10.6, 17.6), (14.0, 20.4), (17.4, 17.6));
            c.extend(quad((17.4, 17.6), (16.8, 19.4), (14.0, 19.3)));
            c.extend(quad((14.0, 19.3), (11.2, 19.4), (10.6, 17.6)));
            // the crescent is not convex: drawn as its outline's fan
            let k: Vec<Pos2> = c.iter().map(|&(x, y)| pen.p(x, y)).collect();
            let centre = pen.p(14.0, 18.9);
            let mut mesh = egui::Mesh::default();
            mesh.colored_vertex(centre, pen.color);
            for q in &k {
                mesh.colored_vertex(*q, pen.color);
            }
            for i in 1..k.len() as u32 {
                mesh.add_triangle(0, i, i + 1);
            }
            pen.painter.add(Shape::mesh(mesh));
        }
        Region::Cheeks => {
            pen.ellipse(10.0, 13.4, 1.7, 1.7);
            pen.ellipse(18.0, 13.4, 1.7, 1.7);
        }
        Region::Jaw => {
            let mut j = quad((7.2, 12.5), (7.8, 19.0), (14.0, 19.5));
            j.extend(quad((14.0, 19.5), (20.2, 19.0), (20.8, 12.5)));
            pen.line(&j, 1.6);
        }
        Region::Neck => neck(pen),
        Region::Height => {
            pen.line(&[(24.0, 2.0), (24.0, 26.0)], 1.2);
            pen.line(&[(22.4, 3.6), (24.0, 2.0), (25.6, 3.6)], 1.2);
            pen.line(&[(22.4, 24.4), (24.0, 26.0), (25.6, 24.4)], 1.2);
        }
        Region::Thick => {
            torso(pen);
            pen.line(&[(4.0, 11.0), (7.0, 11.0)], 1.2);
            pen.line(&[(21.0, 11.0), (24.0, 11.0)], 1.2);
        }
        Region::Shoulders => pen.line(&[(8.4, 7.3), (19.6, 7.3)], 2.2),
        Region::Chest => {
            pen.ellipse(12.0, 10.0, 2.0, 1.6);
            pen.ellipse(16.0, 10.0, 2.0, 1.6);
        }
        Region::Belly => pen.ellipse(14.0, 13.4, 3.2, 1.9),
        Region::Arms => arms(pen),
        Region::Hands => {
            pen.ellipse(7.1, 16.6, 1.6, 1.6);
            pen.ellipse(20.9, 16.6, 1.6, 1.6);
        }
        Region::Hips => hips(pen),
        Region::Butt => {
            pen.ellipse(12.2, 17.4, 2.0, 2.0);
            pen.ellipse(15.8, 17.4, 2.0, 2.0);
        }
        Region::Legs => legs(pen),
        Region::Knees => {
            pen.ellipse(11.6, 22.0, 1.6, 1.6);
            pen.ellipse(16.4, 22.0, 1.6, 1.6);
        }
        Region::Feet => {
            pen.line(&[(10.0, 26.6), (13.0, 26.6)], 2.0);
            pen.line(&[(15.0, 26.6), (18.0, 26.6)], 2.0);
        }
    }
}

/// The pictogram of `region` in `rect` (square): the silhouette in `base`,
/// the edited part in `lit`.
pub fn paint(painter: &Painter, rect: Rect, region: Region, base: Color32, lit: Color32) {
    let rect = Rect::from_center_size(rect.center(), egui::Vec2::splat(rect.width().min(rect.height())));
    let pen = Pen {
        painter,
        rect,
        color: base,
    };
    if region.face() {
        face_base(&pen);
    } else {
        body_base(&pen);
    }
    part(&Pen { color: lit, ..pen }, region);
}

/// A pictogram as a widget of `size` points.
pub fn show(ui: &mut egui::Ui, region: Region, size: f32, base: Color32, lit: Color32) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(egui::Vec2::splat(size), egui::Sense::hover());
    if ui.is_rect_visible(rect) {
        paint(ui.painter(), rect, region, base, lit);
    }
    response
}

/// The pose bar's pictograms, in the style of the region pictograms: a
/// figure with its arms down (Standard), at 45° (A) or level (T).
pub fn paint_pose(painter: &Painter, rect: Rect, pose: crate::shape_editor::pose::Pose, color: Color32) {
    use crate::shape_editor::pose::Pose;
    let rect = Rect::from_center_size(rect.center(), egui::Vec2::splat(rect.width().min(rect.height())));
    let pen = Pen { painter, rect, color };
    pen.ellipse(14.0, 4.0, 2.6, 2.6);
    pen.poly(&[(11.4, 8.0), (16.6, 8.0), (16.2, 17.0), (11.8, 17.0)]);
    pen.line(&[(12.4, 17.0), (11.2, 26.0)], 2.2);
    pen.line(&[(15.6, 17.0), (16.8, 26.0)], 2.2);
    let (left, right): ([(f32, f32); 2], [(f32, f32); 2]) = match pose {
        Pose::T => ([(11.0, 9.0), (3.0, 9.0)], [(17.0, 9.0), (25.0, 9.0)]),
        Pose::A => ([(11.0, 9.0), (5.0, 15.0)], [(17.0, 9.0), (23.0, 15.0)]),
        _ => ([(11.0, 9.0), (9.6, 17.5)], [(17.0, 9.0), (18.4, 17.5)]),
    };
    pen.line(&left, 1.8);
    pen.line(&right, 1.8);
}

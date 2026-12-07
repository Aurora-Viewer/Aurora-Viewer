//! Where the world map draws: the flat map (`minimap::View`, global meters
//! to points around the camera) or the globe (`globe::GlobeView`). The map's
//! tiles, regions, people, items, marks, tooltips and clicks go through it,
//! so that both show the same map. On the globe a place on the far side has
//! no screen point (`None`): it is not drawn and cannot be clicked.

use super::globe::GlobeView;
use crate::ui::minimap::View;
use egui::{Pos2, Rect, pos2};
use glam::DVec2;

pub enum Projection {
    Flat(View),
    Globe(GlobeView),
}

impl Projection {
    /// Screen point of a global position (meters). The flat map has one for
    /// every position, off the map too (its tracking arrows need it).
    pub fn to_screen(&self, x: f64, y: f64) -> Option<Pos2> {
        match self {
            Projection::Flat(v) => Some(v.to_screen(x, y)),
            Projection::Globe(g) => g.to_screen(DVec2::new(x, y) / 256.0),
        }
    }

    /// Global position (meters) under a screen point.
    pub fn to_global(&self, p: Pos2) -> Option<(f64, f64)> {
        match self {
            Projection::Flat(v) => Some(v.to_global(p)),
            Projection::Globe(g) => g.to_place(p).map(|g| (g.x * 256.0, g.y * 256.0)),
        }
    }

    /// The screen box of a global box (meters); on the globe, of the part of
    /// its corners and edge middles that faces us (a region across the rim
    /// keeps its name and shading), none when all of it is behind.
    pub fn box_rect(&self, x0: f64, y0: f64, x1: f64, y1: f64) -> Option<Rect> {
        match self {
            Projection::Flat(v) => Some(Rect::from_two_pos(v.to_screen(x0, y0), v.to_screen(x1, y1))),
            Projection::Globe(_) => {
                let (xm, ym) = ((x0 + x1) * 0.5, (y0 + y1) * 0.5);
                let mut r = Rect::NOTHING;
                for (x, y) in [(x0, y0), (xm, y0), (x1, y0), (x1, ym), (x1, y1), (xm, y1), (x0, y1), (x0, ym)] {
                    if let Some(p) = self.to_screen(x, y) {
                        r.extend_with(p);
                    }
                }
                r.is_positive().then_some(r)
            }
        }
    }

    /// The global box (meters) of what the map shows in `rect`.
    pub fn bounds(&self, rect: Rect) -> Option<((f64, f64), (f64, f64))> {
        match self {
            Projection::Flat(v) => Some((v.to_global(rect.left_bottom()), v.to_global(rect.right_top()))),
            Projection::Globe(g) => g
                .visible_bounds(rect)
                .map(|(lo, hi)| ((lo.x * 256.0, lo.y * 256.0), (hi.x * 256.0, hi.y * 256.0))),
        }
    }

    /// Whether a map tile over the global box (meters) `x`, `y`, `size` a
    /// side may show: always on the flat map, not behind the globe's rim.
    pub fn tile_shows(&self, x: f64, y: f64, size: f64) -> bool {
        match self {
            Projection::Flat(_) => true,
            Projection::Globe(g) => g.tile_shows(x / 256.0, y / 256.0, size / 256.0),
        }
    }

    /// One map tile over the global box (meters) `x`, `y`, `size` a side.
    pub fn paint_tile(&self, painter: &egui::Painter, tex: egui::TextureId, x: f64, y: f64, size: f64) {
        match self {
            Projection::Flat(v) => {
                let r = Rect::from_two_pos(v.to_screen(x, y + size), v.to_screen(x + size, y));
                painter.image(tex, r, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), egui::Color32::WHITE);
            }
            Projection::Globe(g) => g.paint_tile(painter, tex, x / 256.0, y / 256.0, size / 256.0),
        }
    }
}

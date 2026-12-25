// Copyright (C) 2026 novamcdowell (McDowells) and the Aurora Viewer
// contributors, GPL-3.0-or-later: an extension of the planet ported from
// MCD Next (MCDUnreal/Source/MCDNext/MCDPlanet.cpp), at the author's request.
// See NOTICE.md.

//! The grid's map on Discover's planet, once it is seen close
//! (`place_search::planet::Lens`): the world map's sea and tiles, from its
//! tile cache (`ui/map_tiles.rs`) and at its levels of detail, laid on the
//! globe as it lights up, then flat, north up.
//!
//! The planet is drawn before the app has the tiles at hand: a frame lists
//! the tiles it wants, and draws those the app gave (`serve`) for the list of
//! the frame before. Nothing is downloaded that the world map would not load
//! at the same zoom: the tiles in view at one level, and the coarsest ones,
//! which the planet's land comes from; none on the way to a far place.

use crate::place_search::planet::{GRID, Lens};
use crate::ui::map_tiles::{MAP_LEVELS, MapTiles, scale_to_level};
use crate::ui::worldmap::{OCEAN, TILE_FADE, fade_in};
use egui::{Color32, Mesh, Pos2, Rect, TextureHandle, pos2};
use glam::DVec2;
use std::collections::HashMap;
use std::f64::consts::FRAC_1_SQRT_2;
use std::time::Duration;

/// A tile of the world map: its level, and its south-west corner in regions.
pub type Tile = (u32, u32, u32);

/// While a tile lies on the globe its patch is cut into squares of this many
/// degrees of arc, at most `CUTS` a side.
const CUT: f64 = 2.5;
const CUTS: usize = 16;
/// The part of the grid looked through for the tiles that fit the zoom is at
/// most this many times what the flat map shows (`fitting_level`).
const MOST: f64 = 4.0;

#[derive(Default)]
pub struct Ground {
    /// The tiles the last frame wanted, the coarsest first; the level that
    /// fits its zoom, and whether its tiles may be loaded.
    wanted: Vec<Tile>,
    finest: u32,
    load: bool,
    /// Those the app had: the texture and how long ago it came, or none
    /// where the grid has no tile (the open sea).
    given: HashMap<Tile, Option<(TextureHandle, Duration)>>,
}

/// The regions a tile spans.
fn span(level: u32) -> u32 {
    1 << (level - 1)
}

/// A tile as it is seen in one frame, cut into `cuts` squares a side.
struct Patch {
    tile: Tile,
    cuts: usize,
    /// The corners of the squares, row by row from the south-west one: where
    /// each is seen in the window, and how much it faces the viewer.
    points: Vec<(Pos2, f64)>,
}

impl Patch {
    /// `c`: the globe's centre.
    fn new(lens: &Lens, c: Pos2, tile: Tile) -> Patch {
        let (level, x, y) = tile;
        let span = span(level) as f64;
        let cuts = if lens.flat >= 1.0 {
            1
        } else {
            ((span * lens.spread.longest_angle().to_degrees() / CUT).ceil() as usize).clamp(1, CUTS)
        };
        let step = span / cuts as f64;
        let points = (0..=cuts)
            .flat_map(|j| (0..=cuts).map(move |i| DVec2::new(x as f64 + i as f64 * step, y as f64 + j as f64 * step)))
            .map(|g| {
                let (at, facing) = lens.at(g);
                (pos2(c.x + at.x as f32, c.y + at.y as f32), facing)
            })
            .collect();
        Patch { tile, cuts, points }
    }

    fn seen_in(&self, rect: Rect) -> bool {
        self.points.iter().any(|p| p.1 > 0.0) && {
            let mut seen = Rect::NOTHING;
            self.points.iter().for_each(|p| seen.extend_with(p.0));
            seen.intersects(rect)
        }
    }

    /// The squares wholly in front, with the tile's picture on them; none
    /// where only a corner is, at the globe's rim (egui-wgpu panics on a mesh
    /// without triangles).
    fn mesh(&self, tex: egui::TextureId, tint: Color32) -> Option<Mesh> {
        let mut mesh = Mesh::with_texture(tex);
        let row = self.cuts + 1;
        for (k, &(pos, _)) in self.points.iter().enumerate() {
            let along = |n: usize| n as f32 / self.cuts as f32;
            // the picture's top row is the north edge
            let uv = pos2(along(k % row), 1.0 - along(k / row));
            mesh.vertices.push(egui::epaint::Vertex { pos, uv, color: tint });
        }
        for j in 0..self.cuts {
            for i in 0..self.cuts {
                let a = j * row + i;
                let square = [a, a + 1, a + row + 1, a + row];
                if square.iter().all(|&k| self.points[k].1 > 0.0) {
                    let [a, b, c, d] = square.map(|k| k as u32);
                    mesh.add_triangle(a, b, c);
                    mesh.add_triangle(a, c, d);
                }
            }
        }
        (!mesh.indices.is_empty()).then_some(mesh)
    }
}

/// The tiles of one level that `rect` shows, among those of the part of the
/// grid it may show (`in_view`).
fn patches(lens: &Lens, c: Pos2, rect: Rect, (lo, hi): (DVec2, DVec2), level: u32) -> Vec<Patch> {
    let span = span(level);
    // no point of a tile is further from its middle than this, neither in
    // the window nor towards the viewer
    let most = span as f64 * FRAC_1_SQRT_2 * lens.spread.longest_angle() * lens.radius;
    let near = rect.expand(most as f32);
    let along = |lo: f64, hi: f64| (lo as u32 / span * span..(hi.ceil() as u32).min(GRID)).step_by(span as usize);
    let mut out = Vec::new();
    for y in along(lo.y, hi.y) {
        for x in along(lo.x, hi.x) {
            let (at, facing) = lens.at(DVec2::new(x as f64, y as f64) + span as f64 * 0.5);
            if facing * lens.radius <= -most || !near.contains(pos2(c.x + at.x as f32, c.y + at.y as f32)) {
                continue;
            }
            let patch = Patch::new(lens, c, (level, x, y));
            if patch.seen_in(rect) {
                out.push(patch);
            }
        }
    }
    out
}

/// The part of the grid (south-west and north-east corners) that `rect` may
/// show: the whole grid while the globe may not fill it.
fn in_view(lens: &Lens, rect: Rect, c: Pos2) -> (DVec2, DVec2) {
    const SIDE: usize = 8;
    let whole = (DVec2::ZERO, DVec2::splat(GRID as f64));
    if lens.light < 1.0 {
        return whole;
    }
    let (mut lo, mut hi) = (DVec2::MAX, DVec2::MIN);
    for j in 0..=SIDE {
        for i in 0..=SIDE {
            let at = rect.lerp_inside(egui::vec2(i as f32, j as f32) / SIDE as f32) - c;
            // none at the edge, over the globe's far side: nothing is there
            if let Some(g) = lens.grid_at(DVec2::new(at.x as f64, at.y as f64)) {
                (lo, hi) = (lo.min(g), hi.max(g));
            }
        }
    }
    // the globe bends what is between the points looked at
    let more = (hi - lo) * 0.1 * (1.0 - lens.flat);
    ((lo - more).max(whole.0), (hi + more).min(whole.1))
}

/// The level that fits the zoom; a coarser one where the part of the grid in
/// view (`in_view`) is many times what the flat map shows. While it flattens
/// over the globe's far side, the rest of the grid lies close together there.
fn fitting_level(lens: &Lens, rect: Rect, (lo, hi): (DVec2, DVec2)) -> u32 {
    let part = hi - lo;
    // laid flat at this scale, the part takes `MOST` windows
    let scale = (MOST * rect.area() as f64 / (part.x * part.y)).sqrt();
    scale_to_level(lens.scale.min(scale) as f32)
}

impl Ground {
    /// Paints the map over `rect` as far as it has come out (`lens.light`):
    /// the sea, then the tiles, the coarser ones under those still to come.
    /// `c`: the globe's centre. `load`: tiles not yet had are asked for.
    /// `still` (Reduce motion): a new tile shows at once.
    pub fn paint(&mut self, painter: &egui::Painter, rect: Rect, c: Pos2, lens: &Lens, load: bool, still: bool) {
        self.wanted.clear();
        self.load = load;
        if lens.light <= 0.0 {
            self.given.clear();
            return;
        }
        let light = lens.light as f32;
        let sea = OCEAN.gamma_multiply(light);
        let reach = [rect.left_top(), rect.right_top(), rect.right_bottom(), rect.left_bottom()].map(|p| p.distance(c));
        if reach.into_iter().fold(0.0, f32::max) <= lens.radius as f32 {
            painter.rect_filled(rect, 0.0, sea);
        } else {
            painter.circle_filled(c, lens.radius as f32, sea);
        }
        let seen = in_view(lens, rect, c);
        // one level while they come out: two see-through ones over each
        // other would show where the finer ones are
        self.finest = if light < 1.0 { MAP_LEVELS } else { fitting_level(lens, rect, seen) };
        let layer = |level| patches(lens, c, rect, seen, level);
        let fade = if still { 0.0 } else { TILE_FADE };
        let shown = |tile: &Tile| match self.given.get(tile)? {
            Some((tex, age)) => Some((Some(tex.id()), fade_in(age.as_secs_f32(), fade))),
            None => Some((None, 1.0)),
        };
        let top = layer(self.finest);
        let whole = top.iter().all(|patch| shown(&patch.tile).is_some_and(|(_, a)| a >= 1.0));
        // under those still to come: the coarser ones, and the finer ones
        // had already (a zoom out), as on the world map
        let mut under: Vec<Patch> = (self.finest + 1..=MAP_LEVELS).rev().flat_map(layer).collect();
        if !whole && light >= 1.0 && self.finest > 1 {
            under.extend(layer(self.finest - 1));
        }
        self.wanted.extend(under.iter().chain(&top).map(|patch| patch.tile));
        for patch in under.iter().filter(|_| !whole).chain(&top) {
            let Some((Some(tex), a)) = shown(&patch.tile) else {
                continue;
            };
            // theme-guard: content — the map's tiles as they are
            let tint = Color32::WHITE.gamma_multiply(a * light);
            if let Some(mesh) = patch.mesh(tex, tint) {
                painter.add(mesh);
            }
        }
        if !whole {
            painter.ctx().request_repaint_after(Duration::from_millis(33));
        }
    }

    /// The tiles the last frame wanted, for the next one: from the world
    /// map's cache, those of the zoom's level and the coarsest loaded.
    /// `made_up`: the demo's, which has no map server.
    pub fn serve(&mut self, ctx: &egui::Context, tiles: &mut MapTiles, made_up: bool) {
        self.given.clear();
        // a few a frame, as they would come in
        let mut to_make = if made_up { 2 } else { 0 };
        for &(level, x, y) in &self.wanted {
            let load = self.load && (level == self.finest || level == MAP_LEVELS);
            if load && to_make > 0 && tiles.get(level, x, y, false).is_err() {
                to_make -= 1;
                let picture = crate::demo::place_search::map_tile(level, x, y);
                let name = format!("demo-map-{level}-{x}-{y}");
                tiles.insert_ready(level, x, y, ctx.load_texture(name, picture, egui::TextureOptions::LINEAR));
            }
            match tiles.get_with_age(level, x, y, load) {
                Ok(had) => _ = self.given.insert((level, x, y), Some(had)),
                Err(true) if !made_up => _ = self.given.insert((level, x, y), None),
                Err(_) => {}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::place_search::planet::{Spread, View, Window};
    use egui::vec2;

    /// The widened Discover, and the middle of its globe.
    const RECT: Rect = Rect {
        min: Pos2::ZERO,
        max: pos2(1180.0, 640.0),
    };
    const MIDDLE: Pos2 = pos2(528.0, 317.0);

    const WINDOW: Window = Window {
        radius: 256.0,
        reach: 727.0,
        map: true,
    };

    /// What it sees at `zoom` of a part of the grid like the main one's.
    fn lens(zoom: f64) -> Lens {
        let spread = Spread::around([(400.0, 400.0), (1820.0, 1720.0)]);
        let view = View {
            lon0: 10.0,
            zoom,
            ..View::default()
        };
        Lens::new(view, spread, WINDOW)
    }

    #[test]
    fn every_tile_in_view_is_there_and_few_others() {
        for zoom in [2.6, 3.3, 5.0, 9.0, 40.0, 1000.0] {
            let lens = lens(zoom);
            let level = scale_to_level(lens.scale as f32);
            let listed = patches(&lens, MIDDLE, RECT, in_view(&lens, RECT, MIDDLE), level);
            let span = span(level);
            for (i, j) in (0..=20).flat_map(|i| (0..=20).map(move |j| (i, j))) {
                let at = RECT.lerp_inside(vec2(i as f32, j as f32) / 20.0) - MIDDLE;
                let Some(g) = lens.grid_at(DVec2::new(at.x as f64, at.y as f64)) else {
                    continue;
                };
                if g.min_element() >= 0.0 && g.max_element() < GRID as f64 {
                    let tile = (level, g.x as u32 / span * span, g.y as u32 / span * span);
                    assert!(listed.iter().any(|patch| patch.tile == tile), "{tile:?} at zoom {zoom}");
                }
            }
            if lens.flat >= 1.0 {
                let most = |side: f32| (side as f64 / lens.scale / span as f64).ceil() as usize + 1;
                assert!(listed.len() <= most(RECT.width()) * most(RECT.height()), "zoom {zoom}");
            }
        }
    }

    /// The grid of a few regions, large on the globe, while its map flattens:
    /// no tile in view is left out where they are, and turned to the far
    /// side, where the rest of the grid lies close together and a corner of
    /// the window may show no place, no frame looks through all of it.
    #[test]
    fn a_small_grid_takes_no_more_tiles_than_a_large_one() {
        let spread = Spread::around([(1000.0, 1000.0)]);
        for step in 0..=20 {
            let zoom = 4.3 * 1.03f64.powi(step);
            for (lon0, tilt) in [(0.0, 0.0), (60.0, -25.0), (0.0, 65.0), (-170.0, 40.0), (120.0, -70.0)] {
                let view = View {
                    lon0,
                    tilt,
                    zoom,
                    ..View::default()
                };
                let lens = Lens::new(view, spread, WINDOW);
                assert!(lens.light >= 1.0, "zoom {zoom}");
                let part = in_view(&lens, RECT, MIDDLE);
                assert!(part.1 - part.0 != DVec2::splat(GRID as f64), "all of it at {view:?}");
                let level = fitting_level(&lens, RECT, part);
                let across = (part.1 - part.0) / span(level) as f64;
                assert!(across.x * across.y <= 256.0, "{across} at {view:?}");
                let listed = patches(&lens, MIDDLE, RECT, part, level);
                assert!(!listed.is_empty() && listed.len() < 180, "{} at {view:?}", listed.len());
                if lon0.abs() > 60.0 || tilt.abs() > 25.0 {
                    continue;
                }
                assert_eq!(level, scale_to_level(lens.scale as f32), "{view:?}");
                for (i, j) in (0..=20).flat_map(|i| (0..=20).map(move |j| (i, j))) {
                    let at = RECT.lerp_inside(vec2(i as f32, j as f32) / 20.0) - MIDDLE;
                    let g = lens.grid_at(DVec2::new(at.x as f64, at.y as f64)).expect("in front");
                    let (x, y) = (g.x as u32 / span(level) * span(level), g.y as u32 / span(level) * span(level));
                    assert!(listed.iter().any(|patch| patch.tile == (level, x, y)), "{g} at {view:?}");
                }
            }
        }
    }

    /// The picture's top row is the north edge, its left column the west one.
    #[test]
    fn a_tile_lies_north_up_on_its_regions() {
        for zoom in [1.0, 3.3, 40.0] {
            let lens = lens(zoom);
            let mesh = Patch::new(&lens, MIDDLE, (8, 1024, 1024))
                .mesh(egui::TextureId::default(), OCEAN)
                .expect("in front");
            let at = |uv: Pos2| mesh.vertices.iter().find(|v| v.uv == uv).expect("a corner").pos;
            for (corner, uv) in [
                (DVec2::new(1024.0, 1024.0), pos2(0.0, 1.0)),
                (DVec2::new(1152.0, 1152.0), pos2(1.0, 0.0)),
            ] {
                let (seen, _) = lens.at(corner);
                assert!(at(uv).distance(MIDDLE + vec2(seen.x as f32, seen.y as f32)) < 0.01);
            }
            assert!(at(pos2(0.0, 0.0)).y < at(pos2(0.0, 1.0)).y);
            assert!(at(pos2(0.0, 0.0)).x < at(pos2(1.0, 0.0)).x);
        }
    }

    #[test]
    fn nothing_behind_the_globe_is_drawn() {
        let lens = lens(1.0);
        let all = patches(&lens, MIDDLE, RECT, (DVec2::ZERO, DVec2::splat(GRID as f64)), 8);
        let (mut cut, mut whole) = (0, 0);
        for patch in &all {
            let indices = patch
                .mesh(egui::TextureId::default(), OCEAN)
                .map_or(Vec::new(), |mesh| mesh.indices);
            assert!(indices.iter().all(|&k| patch.points[k as usize].1 > 0.0));
            if indices.len() == patch.cuts * patch.cuts * 6 {
                whole += 1;
            } else {
                cut += 1;
            }
        }
        assert!(cut > 0 && whole > 0, "{cut} at the rim, {whole} in front");
        assert!(all.len() < (GRID / 128 * (GRID / 128)) as usize, "the far side is left out");
    }

    /// The viewer ends on a mesh without triangles (egui-wgpu panics): the
    /// globe is zoomed and turned as it lights up, with every tile there.
    #[test]
    fn every_mesh_drawn_has_triangles() {
        let ctx = egui::Context::default();
        let (mut ground, mut tiles) = (Ground::default(), MapTiles::new());
        let mut meshes = 0;
        for step in 0..60 {
            let zoom = 2.45 * 1.018f64.powi(step);
            let turned = View {
                lon0: step as f64 * 47.0 % 360.0 - 180.0,
                tilt: [18.0, -30.0, 60.0][step as usize % 3],
                ..lens(zoom).view
            };
            let near = lens(zoom);
            let lens = Lens::new(turned, near.spread, WINDOW);
            assert!(lens.light > 0.0 && lens.flat < 1.0, "zoom {zoom}");
            // what it wants, then with the tiles
            for _ in 0..2 {
                ground.serve(&ctx, &mut tiles, false);
                let out = ctx.run_ui(egui::RawInput::default(), |ui| {
                    ground.paint(ui.painter(), RECT, MIDDLE, &lens, true, true);
                });
                let out = crate::ui::login::test_output(out);
                for primitive in ctx.tessellate(out.shapes, 1.0) {
                    if let egui::epaint::Primitive::Mesh(mesh) = primitive.primitive {
                        assert!(!mesh.indices.is_empty(), "{turned:?}");
                        meshes += 1;
                    }
                }
                for &(level, x, y) in &ground.wanted {
                    let picture = egui::ColorImage::filled([1, 1], OCEAN);
                    let picture = ctx.load_texture(format!("{level}-{x}-{y}"), picture, Default::default());
                    tiles.insert_ready(level, x, y, picture);
                }
            }
        }
        assert!(meshes > 600, "{meshes}");
    }

    /// The tiles come for the frames after: the coarsest first, the zoom's
    /// own over them, and those alone once they are all there; zoomed out,
    /// the finer ones had already stand in. None is loaded on a flight.
    #[test]
    fn the_coarser_tiles_stand_in_for_those_to_come() {
        let ctx = egui::Context::default();
        let picture = ctx.load_texture("tile", egui::ColorImage::filled([1, 1], OCEAN), Default::default());
        let mut tiles = MapTiles::new();
        let mut ground = Ground::default();
        let small = Rect::from_center_size(MIDDLE, vec2(300.0, 200.0));
        let near = 512.0 / lens(1.0).scale;
        // the tiles drawn, by level
        let draw = |ground: &mut Ground, tiles: &mut MapTiles, zoom: f64| {
            ground.serve(&ctx, tiles, false);
            let drawn = ground.given.clone();
            let out = ctx.run_ui(egui::RawInput::default(), |ui| {
                ground.paint(ui.painter(), small, MIDDLE, &lens(zoom), true, true);
            });
            let out = crate::ui::login::test_output(out);
            let meshes = out.shapes.iter().filter(|s| matches!(s.shape, egui::Shape::Mesh(_))).count();
            let given = |level: u32| drawn.iter().filter(|(tile, had)| tile.0 == level && had.is_some()).count();
            (meshes, given(1), given(2), given(8))
        };
        assert_eq!(draw(&mut ground, &mut tiles, near).0, 0);
        assert_eq!(ground.finest, 1);
        let wanted = ground.wanted.clone();
        assert!(wanted.windows(2).all(|w| w[0].0 >= w[1].0), "the coarsest first: {wanted:?}");
        let of_level = |level: u32| wanted.iter().copied().filter(move |tile| tile.0 == level);
        // the coarsest, had already for the planet's land
        for (level, x, y) in of_level(8) {
            tiles.insert_ready(level, x, y, picture.clone());
        }
        let coarse = of_level(8).count();
        assert_eq!(draw(&mut ground, &mut tiles, near), (coarse, 0, 0, coarse));
        // the zoom's own
        let fine = of_level(1).count();
        for (level, x, y) in of_level(1) {
            tiles.insert_ready(level, x, y, picture.clone());
        }
        assert_eq!(draw(&mut ground, &mut tiles, near), (fine, fine, 0, coarse), "alone");
        // one level out, whose tiles are still to come
        draw(&mut ground, &mut tiles, near * 0.24);
        assert_eq!(ground.finest, 2);
        let (meshes, finer, own, coarse) = draw(&mut ground, &mut tiles, near * 0.24);
        assert!(finer > 0 && own == 0 && meshes == finer + coarse, "{meshes} {finer} {coarse}");
        // back to the globe: nothing is held
        draw(&mut ground, &mut tiles, 1.0);
        assert!(ground.wanted.is_empty() && ground.given.is_empty());
    }
}

//! The world map's sectors and the regions' borders. Not in the reference
//! viewers: Aurora's own.
//!
//! **Sectors** are named areas of Second Life's main grid (Agni): its
//! continents (Sansara, Heterocera, Bellisseria's parts…) and the named
//! stretches of sea and estates between them. They come from the community
//! atlas of Veyrn Ashrynthal (ATLAS Agni 1.0, used with the author's
//! permission, see NOTICE.md), bundled as it was published
//! (`assets/worldmap/atlas-agni-1.0.json`). The atlas covers its bounds with
//! no gap and no overlap; each sector is a closed polygon on the region grid
//! (a region is in it when its middle is) or rows of regions. Nothing of it
//! is sent anywhere or written to the grid: this viewer only draws it (the
//! shared experience rule of AGENTS.md).
//!
//! The atlas is built once, on a thread of its own the first time the map
//! asks for it ([`agni`]): a raster of the grid gives the borders between
//! sectors, merged into long segments, the sector under any region (rows of
//! runs), and each sector's label box, the widest band around the region
//! furthest from its border (a chessboard distance transform). The frame
//! only culls and draws, every line of a layer in one mesh.
//!
//! Far out the map shows the sectors' names; they fade as the regions' own
//! names come in (`DRAW_TEXT_THRESHOLD`), the way a map's country names give
//! way to its towns. The regions' borders, very faint, come in as the regions
//! grow large enough to tell apart, and only where regions are.

use super::projection::Projection;
use crate::world::worldmap::Sims;
use egui::{Color32, Mesh, Pos2, Rect, pos2, vec2};
use serde::Deserialize;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};

/// Agni's atlas as Veyrn Ashrynthal published it.
const AGNI: &str = include_str!("../../../assets/worldmap/atlas-agni-1.0.json");

/// No sector there (a hole a later atlas might have).
const NONE: u16 = u16::MAX;
/// The widest the atlas may span, in regions a side (Agni's is 2048).
const MAX_SIDE: i32 = 8192;

/// The regions' borders come in between these zooms (pixels per region),
/// up to this opacity: a hint of the grid, not a net over the map.
const REGION_BORDERS: (f32, f32) = (20.0, 56.0);
const REGION_BORDER_ALPHA: f32 = 0.16;
/// The sectors' borders come in as the sectors grow apart (pixels per
/// region: the globe seen whole is about 0.3), up to this opacity, and soften
/// up close, where the regions' own borders and names take over.
const SECTOR_BORDERS: (f32, f32) = (0.35, 1.2);
const SECTOR_BORDER_ALPHA: f32 = 0.34;
const SECTOR_BORDERS_SOFT: (f32, f32) = (96.0, 512.0);
/// The sectors' names give way to the regions' (`DRAW_TEXT_THRESHOLD`).
const NAMES_OUT: (f32, f32) = (48.0, 96.0);
/// A name's sizes, largest first (points): the largest that fits its box.
const TIERS: [f32; 4] = [20.0, 16.0, 13.5, 11.5];
/// The area above a name (`Bellisseria` over `Sunreach`), against its size.
const AREA_SHARE: f32 = 0.62;
/// On the globe a border is cut into pieces about this long on screen
/// (points), so that it follows the curve.
const GLOBE_PIECE: f32 = 24.0;

#[derive(Deserialize)]
struct File {
    bounds: [i32; 4],
    sectors: Vec<FileSector>,
}

#[derive(Deserialize)]
struct FileSector {
    #[serde(rename = "ref")]
    code: String,
    name: String,
    #[serde(default)]
    ring: Vec<[f64; 2]>,
    #[serde(default)]
    runs: Vec<[i32; 3]>,
}

/// A named area of the grid.
pub struct Sector {
    /// The atlas's reference (`21B`, `B1-Or`).
    pub code: String,
    /// The whole name (`Bellisseria — Sunreach`).
    pub name: String,
    /// The name drawn large, and the area it belongs to, drawn small above
    /// it (`Sunreach` under `Bellisseria`).
    title: String,
    area: Option<String>,
    /// The label's box in regions: its middle and half size; None for a
    /// sector the raster gave no region.
    label: Option<([f32; 2], [f32; 2])>,
}

/// An atlas of sectors, built.
pub struct Atlas {
    x0: i32,
    y0: i32,
    w: i32,
    h: i32,
    sectors: Vec<Sector>,
    /// The borders between sectors, in regions: x0, y0, x1, y1, each
    /// along an axis.
    borders: Vec<[f32; 4]>,
    /// Each row of the grid (from `y0`): its runs, as their first column
    /// (from `x0`) and sector.
    rows: Vec<Vec<(u16, u16)>>,
}

impl Atlas {
    /// An atlas from its JSON (the published format: `bounds`, and
    /// `sectors` with `ref`, `name`, and a `ring` or `runs`).
    pub fn parse(json: &str) -> Result<Atlas, String> {
        let file: File = serde_json::from_str(json).map_err(|e| e.to_string())?;
        Self::build(file)
    }

    fn build(file: File) -> Result<Atlas, String> {
        let [x0, y0, x1, y1] = file.bounds;
        let (w, h) = (x1.saturating_sub(x0), y1.saturating_sub(y0));
        if !(1..=MAX_SIDE).contains(&w) || !(1..=MAX_SIDE).contains(&h) {
            return Err(format!("bounds {:?} out of range", file.bounds));
        }
        if file.sectors.len() >= usize::from(NONE) {
            return Err(format!("{} sectors, too many", file.sectors.len()));
        }
        let (wu, hu) = (w as usize, h as usize);
        let mut grid = vec![NONE; wu * hu];
        for (i, s) in file.sectors.iter().enumerate() {
            let id = i as u16;
            if s.runs.is_empty() {
                fill_ring(&mut grid, (x0, y0, w, h), &s.ring, id);
            } else {
                for &[y, a, b] in &s.runs {
                    fill_run(
                        &mut grid,
                        (w, h),
                        y.saturating_sub(y0),
                        a.saturating_sub(x0),
                        b.saturating_sub(x0),
                        id,
                    );
                }
            }
        }
        let borders = borders(&grid, wu, hu, x0, y0);
        let rows = grid.chunks_exact(wu).map(runs_of).collect();
        let labels = label_boxes(&grid, wu, hu, file.sectors.len());
        let sectors = file
            .sectors
            .into_iter()
            .zip(labels)
            .map(|(s, label)| {
                let (area, title) = match s.name.split_once(" — ") {
                    Some((a, t)) if !a.trim().is_empty() && !t.trim().is_empty() => (Some(a.trim().to_owned()), t.trim().to_owned()),
                    _ => (None, s.name.trim().to_owned()),
                };
                Sector {
                    code: s.code,
                    name: s.name,
                    title,
                    area,
                    label: label.map(|(c, half)| ([c[0] + x0 as f32, c[1] + y0 as f32], half)),
                }
            })
            .collect();
        Ok(Atlas {
            x0,
            y0,
            w,
            h,
            sectors,
            borders,
            rows,
        })
    }

    /// The sector at a grid position (regions), None outside the atlas.
    pub fn at(&self, gx: f64, gy: f64) -> Option<&Sector> {
        if !gx.is_finite() || !gy.is_finite() {
            return None;
        }
        let x = gx.floor() as i64 - i64::from(self.x0);
        let y = gy.floor() as i64 - i64::from(self.y0);
        if !(0..i64::from(self.w)).contains(&x) || !(0..i64::from(self.h)).contains(&y) {
            return None;
        }
        let row = self.rows.get(y as usize)?;
        let i = row.partition_point(|r| i64::from(r.0) <= x).checked_sub(1)?;
        let id = row.get(i)?.1;
        (id != NONE).then(|| self.sectors.get(usize::from(id))).flatten()
    }
}

/// Agni's atlas, once built: None until then (the first call starts the
/// build, off the frame, and repaints when it is done) and if the bundled
/// file cannot be read.
pub fn agni(ctx: &egui::Context) -> Option<&'static Atlas> {
    static ATLAS: OnceLock<Option<Atlas>> = OnceLock::new();
    static STARTED: AtomicBool = AtomicBool::new(false);
    if let Some(atlas) = ATLAS.get() {
        return atlas.as_ref();
    }
    if !STARTED.swap(true, Ordering::AcqRel) {
        let ctx = ctx.clone();
        let spawned = std::thread::Builder::new().name("map-sectors".into()).spawn(move || {
            let start = std::time::Instant::now();
            let built = Atlas::parse(AGNI)
                .inspect(|a| {
                    log::info!(
                        "world map sectors: {} sectors, {} borders, built in {:.0?}",
                        a.sectors.len(),
                        a.borders.len(),
                        start.elapsed()
                    )
                })
                .inspect_err(|e| log::warn!("world map sectors: the bundled atlas cannot be read: {e}"))
                .ok();
            let _ = ATLAS.set(built);
            ctx.request_repaint();
        });
        if let Err(e) = spawned {
            log::warn!("world map sectors: no thread to build the atlas: {e}");
            let _ = ATLAS.set(None);
        }
    }
    None
}

/// Cells `a..b` of row `y` (from the atlas's corner) to `id`, clipped.
fn fill_run(grid: &mut [u16], (w, h): (i32, i32), y: i32, a: i32, b: i32, id: u16) {
    let (a, b) = (a.max(0), b.min(w));
    if !(0..h).contains(&y) || a >= b {
        return;
    }
    let row = y as usize * w as usize;
    grid[row + a as usize..row + b as usize].fill(id);
}

/// The cells of a closed polygon (regions) to `id`: those whose middle it
/// holds, by the even-odd rule. The ring may repeat its first point last.
fn fill_ring(grid: &mut [u16], (x0, y0, w, h): (i32, i32, i32, i32), ring: &[[f64; 2]], id: u16) {
    if ring.len() < 3 {
        return;
    }
    let lo = ring.iter().map(|p| p[1]).fold(f64::INFINITY, f64::min);
    let hi = ring.iter().map(|p| p[1]).fold(f64::NEG_INFINITY, f64::max);
    if !lo.is_finite() || !hi.is_finite() {
        return;
    }
    let first = (lo.floor() as i64).max(i64::from(y0));
    let last = (hi.ceil() as i64).min(i64::from(y0) + i64::from(h));
    let mut xs: Vec<f64> = Vec::new();
    for y in first..last {
        let cy = y as f64 + 0.5;
        xs.clear();
        for (i, p) in ring.iter().enumerate() {
            let q = &ring[(i + 1) % ring.len()];
            if (p[1] > cy) != (q[1] > cy) {
                xs.push(p[0] + (cy - p[1]) * (q[0] - p[0]) / (q[1] - p[1]));
            }
        }
        xs.sort_by(f64::total_cmp);
        for [from, to] in xs.as_chunks::<2>().0 {
            // the cells whose middle x + 0.5 lies in [from, to)
            let a = (from - 0.5).ceil() as i64 - i64::from(x0);
            let b = (to - 0.5).ceil() as i64 - i64::from(x0);
            let clip = |v: i64| v.clamp(0, i64::from(w)) as i32;
            fill_run(grid, (w, h), (y - i64::from(y0)) as i32, clip(a), clip(b), id);
        }
    }
}

/// The lines between cells of different sectors, merged along each row and
/// column, in regions.
fn borders(grid: &[u16], w: usize, h: usize, x0: i32, y0: i32) -> Vec<[f32; 4]> {
    let mut out = Vec::new();
    let gx = |x: usize| (x0 + x as i32) as f32;
    let gy = |y: usize| (y0 + y as i32) as f32;
    // between rows y - 1 and y
    for y in 1..h {
        let (below, above) = (&grid[(y - 1) * w..y * w], &grid[y * w..(y + 1) * w]);
        let mut start = None;
        for x in 0..=w {
            let edge = x < w && below[x] != above[x];
            match (edge, start) {
                (true, None) => start = Some(x),
                (false, Some(s)) => {
                    out.push([gx(s), gy(y), gx(x), gy(y)]);
                    start = None;
                }
                _ => {}
            }
        }
    }
    // between columns x - 1 and x
    for x in 1..w {
        let mut start = None;
        for y in 0..=h {
            let edge = y < h && grid[y * w + x - 1] != grid[y * w + x];
            match (edge, start) {
                (true, None) => start = Some(y),
                (false, Some(s)) => {
                    out.push([gx(x), gy(s), gx(x), gy(y)]);
                    start = None;
                }
                _ => {}
            }
        }
    }
    out
}

/// A row's runs: their first column and sector.
fn runs_of(row: &[u16]) -> Vec<(u16, u16)> {
    let mut out: Vec<(u16, u16)> = Vec::new();
    for (x, &id) in row.iter().enumerate() {
        if out.last().is_none_or(|&(_, last)| last != id) {
            out.push((x as u16, id));
        }
    }
    out
}

/// Each sector's label box (cells, from the atlas's corner): its middle and
/// half size. The anchor is the cell furthest from any other sector (the
/// chessboard distance, the atlas's edge counting as another), the most
/// central of those; the box is the band of rows around it, half as tall
/// as the square that fits there, as wide as all its rows stay in the
/// sector.
fn label_boxes(grid: &[u16], w: usize, h: usize, count: usize) -> Vec<Option<([f32; 2], [f32; 2])>> {
    let at = |x: isize, y: isize| -> u16 {
        if x < 0 || y < 0 || x >= w as isize || y >= h as isize {
            NONE
        } else {
            grid[y as usize * w + x as usize]
        }
    };
    let mut d = vec![0u16; w * h];
    let mut pass = |order: &mut dyn Iterator<Item = usize>, mask: [(isize, isize); 4]| {
        for i in order {
            let id = grid[i];
            if id == NONE {
                continue;
            }
            let (x, y) = ((i % w) as isize, (i / w) as isize);
            let mut best = if d[i] == 0 { u16::MAX } else { d[i] };
            for (dx, dy) in mask {
                let (nx, ny) = (x + dx, y + dy);
                let v = if at(nx, ny) == id {
                    d[ny as usize * w + nx as usize].saturating_add(1)
                } else {
                    1
                };
                best = best.min(v);
            }
            d[i] = best;
        }
    };
    pass(&mut (0..w * h), [(-1, 0), (-1, -1), (0, -1), (1, -1)]);
    pass(&mut (0..w * h).rev(), [(1, 0), (1, 1), (0, 1), (-1, 1)]);

    let mut far = vec![0u16; count];
    for (i, &id) in grid.iter().enumerate() {
        if let Some(f) = far.get_mut(usize::from(id)) {
            *f = (*f).max(d[i]);
        }
    }
    // the middle of each sector's furthest cells, then the one nearest it
    let mut sum = vec![(0.0f64, 0.0f64, 0u32); count];
    for (i, &id) in grid.iter().enumerate() {
        if id != NONE && d[i] == far[usize::from(id)] {
            let s = &mut sum[usize::from(id)];
            *s = (s.0 + (i % w) as f64, s.1 + (i / w) as f64, s.2 + 1);
        }
    }
    let mut pick = vec![(usize::MAX, f64::INFINITY); count];
    for (i, &id) in grid.iter().enumerate() {
        if id == NONE || d[i] != far[usize::from(id)] {
            continue;
        }
        let s = sum[usize::from(id)];
        let (mx, my) = (s.0 / f64::from(s.2), s.1 / f64::from(s.2));
        let dist = ((i % w) as f64 - mx).powi(2) + ((i / w) as f64 - my).powi(2);
        if dist < pick[usize::from(id)].1 {
            pick[usize::from(id)] = (i, dist);
        }
    }
    (0..count)
        .map(|id| {
            let (i, _) = pick[id];
            if i == usize::MAX {
                return None;
            }
            let (ax, ay) = (i % w, i / w);
            let band = usize::from(far[id].saturating_sub(1) / 2);
            let rows = ay.saturating_sub(band)..=(ay + band).min(h - 1);
            let inside = |x: usize| rows.clone().all(|y| grid[y * w + x] == id as u16);
            let mut l = ax;
            while l > 0 && inside(l - 1) {
                l -= 1;
            }
            let mut r = ax + 1;
            while r < w && inside(r) {
                r += 1;
            }
            Some(([(l + r) as f32 / 2.0, ay as f32 + 0.5], [(r - l) as f32 / 2.0, band as f32 + 0.5]))
        })
        .collect()
}

/// 0 below `a`, 1 above `b`, smooth between.
fn ramp(v: f32, (a, b): (f32, f32)) -> f32 {
    let t = ((v - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// A hairline from `a` to `b`: full at its middle, nothing a point to each
/// side, so it stays smooth at any angle (the globe's curves).
fn hairline(mesh: &mut Mesh, a: Pos2, b: Pos2, color: Color32) {
    let along = b - a;
    let len = along.length();
    if len < 0.01 {
        return;
    }
    let n = vec2(-along.y, along.x) / len;
    let base = mesh.vertices.len() as u32;
    for p in [a, b] {
        mesh.colored_vertex(p - n, Color32::TRANSPARENT);
        mesh.colored_vertex(p, color);
        mesh.colored_vertex(p + n, Color32::TRANSPARENT);
    }
    for k in 0..2 {
        let (o, m) = (base + k, base + k + 1);
        mesh.add_triangle(o, m, o + 3);
        mesh.add_triangle(m, m + 3, o + 3);
    }
}

/// A line between two grid points (regions), cut into pieces on the globe
/// so that it follows the curve; a piece behind the rim is left out.
fn line(mesh: &mut Mesh, proj: &Projection, a: (f64, f64), b: (f64, f64), scale: f32, color: Color32) {
    let pieces = match proj {
        Projection::Flat(_) => 1,
        Projection::Globe(_) => {
            let len = ((b.0 - a.0).abs() + (b.1 - a.1).abs()) as f32;
            ((len * scale / GLOBE_PIECE).ceil() as usize).clamp(1, 64)
        }
    };
    let point = |t: f64| proj.to_screen((a.0 + (b.0 - a.0) * t) * 256.0, (a.1 + (b.1 - a.1) * t) * 256.0);
    let mut last = point(0.0);
    for k in 1..=pieces {
        let next = point(k as f64 / pieces as f64);
        if let (Some(p), Some(q)) = (last, next) {
            hairline(mesh, p, q, color);
        }
        last = next;
    }
}

/// The view's box in regions, a little wider, None when nothing shows.
fn view_box(proj: &Projection, rect: Rect) -> Option<[f64; 4]> {
    let ((x0, y0), (x1, y1)) = proj.bounds(rect)?;
    Some([x0 / 256.0 - 1.0, y0 / 256.0 - 1.0, x1 / 256.0 + 1.0, y1 / 256.0 + 1.0])
}

/// The borders of the regions in view (`visible`, by their corner), very
/// faint.
pub fn paint_region_borders(painter: &egui::Painter, proj: &Projection, visible: &[(u32, u32)], sims: &Sims, scale: f32) {
    let alpha = ramp(scale, REGION_BORDERS) * REGION_BORDER_ALPHA;
    if alpha <= 0.004 {
        return;
    }
    let color = Color32::from_white_alpha((alpha * 255.0) as u8);
    let mut mesh = Mesh::default();
    for (a, b) in region_border_lines(visible, sims) {
        line(&mut mesh, proj, a, b, scale, color);
    }
    if !mesh.is_empty() {
        painter.add(mesh);
    }
}

/// The lines of the regions' borders, in regions: each region's west and
/// south sides whole, and the stretches of its east and north sides where
/// no region lies beyond (that region draws them as its own west or south
/// side). Cell by cell, so that a large OpenSim region beside a smaller
/// one keeps the stretch of its side the smaller one does not reach.
fn region_border_lines(visible: &[(u32, u32)], sims: &Sims) -> Vec<((f64, f64), (f64, f64))> {
    let mut lines = Vec::new();
    // the runs of cells along a side with nothing beyond, as lines
    let mut open_runs = |cells: u32, beyond: &dyn Fn(u32) -> bool, at: &dyn Fn(u32) -> (f64, f64)| {
        let mut start = None;
        for k in 0..=cells {
            let open = k < cells && !beyond(k);
            match (open, start) {
                (true, None) => start = Some(k),
                (false, Some(s)) => {
                    lines.push((at(s), at(k)));
                    start = None;
                }
                _ => {}
            }
        }
    };
    let mut sides = Vec::new();
    for &(x, y) in visible {
        let Some(s) = sims.get(&(x, y)) else {
            continue;
        };
        let (w, h) = ((s.size_x / 256).max(1), (s.size_y / 256).max(1));
        let (x0, y0) = (f64::from(x), f64::from(y));
        let (x1, y1) = (x0 + f64::from(w), y0 + f64::from(h));
        sides.push(((x0, y0), (x0, y1)));
        sides.push(((x0, y0), (x1, y0)));
        let east = x.saturating_add(w);
        open_runs(h, &|k| sims.at(east, y.saturating_add(k)).is_some(), &|k| (x1, y0 + f64::from(k)));
        let north = y.saturating_add(h);
        open_runs(w, &|k| sims.at(x.saturating_add(k), north).is_some(), &|k| (x0 + f64::from(k), y1));
    }
    lines.extend(sides);
    lines
}

/// The sectors' borders, and their names when `names` (not under RLVa
/// `@showloc`), faded by the zoom (`scale`, pixels per region). The borders
/// stay under `@showloc`, like the map's tiles: Firestorm's map hides the
/// regions' names there (LLWorldMapView::draw, canShowLocation), not the map.
pub fn paint_sectors(painter: &egui::Painter, proj: &Projection, rect: Rect, atlas: &Atlas, scale: f32, names: bool) {
    let Some([vx0, vy0, vx1, vy1]) = view_box(proj, rect) else {
        return;
    };
    let alpha = ramp(scale, SECTOR_BORDERS) * (1.0 - 0.5 * ramp(scale, SECTOR_BORDERS_SOFT)) * SECTOR_BORDER_ALPHA;
    if alpha > 0.004 {
        let color = Color32::from_white_alpha((alpha * 255.0) as u8);
        let mut mesh = Mesh::default();
        for &[x0, y0, x1, y1] in &atlas.borders {
            let (x0, y0, x1, y1) = (f64::from(x0), f64::from(y0), f64::from(x1), f64::from(y1));
            if x1 < vx0 || x0 > vx1 || y1 < vy0 || y0 > vy1 {
                continue;
            }
            line(&mut mesh, proj, (x0, y0), (x1, y1), scale, color);
        }
        if !mesh.is_empty() {
            painter.add(mesh);
        }
    }
    let fade = 1.0 - ramp(scale, NAMES_OUT);
    if names && fade > 0.01 {
        let family = crate::ui::fonts::semibold(painter.ctx());
        for s in &atlas.sectors {
            label(painter, proj, rect, s, scale, fade, &family);
        }
    }
}

/// A sector's name in its box, at the largest size that fits; none when
/// even the smallest does not.
fn label(painter: &egui::Painter, proj: &Projection, rect: Rect, s: &Sector, scale: f32, fade: f32, family: &egui::FontFamily) {
    let Some((c, half)) = s.label else {
        return;
    };
    let (cx, cy) = (f64::from(c[0]), f64::from(c[1]));
    let Some(at) = proj.to_screen(cx * 256.0, cy * 256.0) else {
        return;
    };
    // pixels per region here: the flat map's scale; on the globe, measured
    let ppr = match proj {
        Projection::Flat(_) => scale,
        Projection::Globe(_) => proj.to_screen((cx + 1.0) * 256.0, cy * 256.0).map_or(0.0, |q| q.distance(at)),
    };
    let (bw, bh) = (2.0 * half[0] * ppr * 0.9, 2.0 * half[1] * ppr);
    if bh < TIERS[TIERS.len() - 1] || !Rect::from_center_size(at, vec2(bw, bh)).intersects(rect) {
        return;
    }
    // theme-guard: content — the map's names, white over its pictures as the regions' own
    let white = Color32::WHITE.gamma_multiply(0.92 * fade);
    let shadow = Color32::from_black_alpha((190.0 * fade) as u8);
    for size in TIERS {
        let title = painter.layout_no_wrap(s.title.clone(), egui::FontId::new(size, family.clone()), white);
        let area = s
            .area
            .as_ref()
            .map(|a| painter.layout_no_wrap(a.clone(), egui::FontId::new(size * AREA_SHARE, family.clone()), white));
        let width = title.size().x.max(area.as_ref().map_or(0.0, |g| g.size().x));
        let height = title.size().y + area.as_ref().map_or(0.0, |g| g.size().y);
        if width > bw || height > bh {
            continue;
        }
        let mut top = at.y - height / 2.0;
        for g in area.into_iter().chain(std::iter::once(title)) {
            let p = pos2(at.x - g.size().x / 2.0, top);
            top += g.size().y;
            painter.galley_with_override_text_color(p + vec2(1.0, 1.0), g.clone(), shadow);
            painter.galley(p, g, white);
        }
        return;
    }
}

/// The tooltip's line for the sector under a grid position (regions): its
/// name, and its reference when that differs (`Harbour Mouth · H08`).
pub fn tooltip(atlas: &Atlas, gx: f64, gy: f64) -> Option<String> {
    atlas.at(gx, gy).map(|s| {
        let name = if s.code == s.name {
            s.name.clone()
        } else {
            format!("{} · {}", s.name, s.code)
        };
        aurora_i18n::tr!("ui-worldmap-sector-tip", name = name)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A 6 × 4 atlas from (100, 200): a polygon sector on the west half, a
    /// sector of runs on the east half, and Bellisseria's kind of name.
    const SMALL: &str = r#"{
        "bounds": [100, 200, 106, 204],
        "sectors": [
            {"ref": "W", "name": "Westmark", "ring": [[100,200],[103,200],[103,204],[100,204],[100,200]]},
            {"ref": "E1", "name": "Bellisseria — Sunreach", "runs": [[200,103,106],[201,103,106],[202,103,106],[203,103,106]]}
        ]
    }"#;

    /// Agni's atlas, built once for the tests.
    fn agni_atlas() -> &'static Atlas {
        static ATLAS: OnceLock<Atlas> = OnceLock::new();
        ATLAS.get_or_init(|| Atlas::parse(AGNI).expect("Agni's atlas"))
    }

    #[test]
    fn a_region_is_in_the_sector_that_holds_its_middle() {
        let atlas = Atlas::parse(SMALL).expect("atlas");
        assert_eq!(atlas.sectors.len(), 2);
        assert_eq!(atlas.at(100.0, 200.0).map(|s| s.code.as_str()), Some("W"));
        assert_eq!(atlas.at(102.9, 203.9).map(|s| s.code.as_str()), Some("W"));
        assert_eq!(atlas.at(103.0, 200.5).map(|s| s.code.as_str()), Some("E1"));
        assert_eq!(atlas.at(105.99, 203.0).map(|s| s.code.as_str()), Some("E1"));
        // outside the atlas, and not a number
        for (x, y) in [(99.9, 201.0), (106.0, 201.0), (101.0, 199.9), (101.0, 204.0), (f64::NAN, 201.0)] {
            assert!(atlas.at(x, y).is_none(), "{x}, {y}");
        }
    }

    #[test]
    fn the_border_between_two_sectors_is_one_line() {
        let atlas = Atlas::parse(SMALL).expect("atlas");
        assert_eq!(atlas.borders, vec![[103.0, 200.0, 103.0, 204.0]]);
    }

    #[test]
    fn a_name_with_its_area_splits_in_two_lines() {
        let atlas = Atlas::parse(SMALL).expect("atlas");
        let east = atlas.at(104.0, 201.0).expect("east");
        assert_eq!(east.name, "Bellisseria — Sunreach");
        assert_eq!((east.title.as_str(), east.area.as_deref()), ("Sunreach", Some("Bellisseria")));
        let west = atlas.at(101.0, 201.0).expect("west");
        assert_eq!((west.title.as_str(), west.area.as_deref()), ("Westmark", None));
    }

    #[test]
    fn a_label_sits_inside_its_sector() {
        let atlas = Atlas::parse(SMALL).expect("atlas");
        for s in &atlas.sectors {
            let (c, half) = s.label.expect("label");
            let (l, r) = (c[0] - half[0], c[0] + half[0]);
            let (b, t) = (c[1] - half[1], c[1] + half[1]);
            for (x, y) in [
                (l + 0.01, b + 0.01),
                (r - 0.01, t - 0.01),
                (l + 0.01, t - 0.01),
                (r - 0.01, b + 0.01),
            ] {
                assert_eq!(atlas.at(f64::from(x), f64::from(y)).map(|o| o.code.as_str()), Some(s.code.as_str()));
            }
        }
    }

    #[test]
    fn a_label_box_is_the_widest_band_around_the_furthest_region() {
        // a 9 × 5 sector alone: its middle row's middle cell, the band of
        // its three middle rows, the whole width
        let atlas = Atlas::parse(
            r#"{"bounds": [0, 0, 9, 5], "sectors": [{"ref": "A", "name": "A", "runs": [[0,0,9],[1,0,9],[2,0,9],[3,0,9],[4,0,9]]}]}"#,
        )
        .expect("atlas");
        let (c, half) = atlas.sectors[0].label.expect("label");
        assert_eq!((c, half), ([4.5, 2.5], [4.5, 1.5]));
    }

    #[test]
    fn a_broken_atlas_is_refused() {
        assert!(Atlas::parse("not json").is_err());
        assert!(Atlas::parse(r#"{"bounds": [0, 0, 0, 10], "sectors": []}"#).is_err());
        assert!(Atlas::parse(r#"{"bounds": [0, 0, 99999, 10], "sectors": []}"#).is_err());
        // a sector with neither ring nor runs, or a ring too short, holds nothing
        let atlas = Atlas::parse(
            r#"{"bounds": [0, 0, 2, 2], "sectors": [{"ref": "X", "name": "X"}, {"ref": "Y", "name": "Y", "ring": [[0,0],[1,1]]}]}"#,
        )
        .expect("atlas");
        assert!(atlas.at(0.5, 0.5).is_none());
        assert!(atlas.sectors.iter().all(|s| s.label.is_none()));
    }

    #[test]
    fn agni_s_atlas_covers_its_grid_and_names_its_continents() {
        let atlas = agni_atlas();
        assert_eq!(atlas.sectors.len(), 394);
        assert_eq!((atlas.x0, atlas.y0, atlas.w, atlas.h), (0, 256, 1920, 1793));
        // every region of the atlas is in a sector
        assert!(atlas.rows.iter().all(|row| row.iter().all(|r| r.1 != NONE)));
        // a continent, and the corners
        let name = |x: f64, y: f64| atlas.at(x, y).map(|s| s.name.as_str());
        assert_eq!(name(1005.5, 970.5), Some("Sansara"));
        assert!(name(0.0, 256.0).is_some());
        assert!(name(1919.9, 2048.9).is_some());
        // every sector has a label box, inside it
        for s in &atlas.sectors {
            let (c, _) = s.label.unwrap_or_else(|| panic!("{} has no label", s.code));
            assert_eq!(
                atlas.at(f64::from(c[0]), f64::from(c[1])).map(|o| o.code.as_str()),
                Some(s.code.as_str())
            );
        }
        // the author's kit counts 5,460 lines, its 4 last the atlas's frame,
        // which is no border between sectors
        assert_eq!(atlas.borders.len(), 5456);
    }

    /// The author's acceptance cases (Veyrn's ATLAS kit 1.0, as delivered,
    /// its column names in French): a global position in meters, then
    /// `OK` and the sector's reference and name, or `HORS_CADRE` (outside
    /// the atlas). They cover every sector, the atlas's edges and the
    /// sides of a border to a thousandth of a meter.
    #[test]
    fn agni_s_atlas_passes_its_author_s_cases() {
        let atlas = agni_atlas();
        let cases = include_str!("fixtures/atlas-agni-1.0-cases.csv");
        let mut seen = std::collections::HashSet::new();
        let mut count = 0;
        for line in cases
            .trim_start_matches('\u{feff}')
            .lines()
            .skip(1)
            .filter(|l| !l.trim().is_empty())
        {
            let f: Vec<&str> = line.trim_end_matches('\r').split(';').collect();
            assert_eq!(f.len(), 8, "{line}");
            let (x, y): (f64, f64) = (f[1].parse().expect("x"), f[2].parse().expect("y"));
            let found = atlas.at(x / 256.0, y / 256.0).map(|s| (s.code.as_str(), s.name.as_str()));
            match f[5] {
                "OK" => assert_eq!(found, Some((f[6], f[7])), "case {}", f[0]),
                "HORS_CADRE" => assert_eq!(found, None, "case {}", f[0]),
                other => panic!("case {}: unknown state {other}", f[0]),
            }
            if let Some((code, _)) = found {
                seen.insert(code);
            }
            count += 1;
        }
        assert_eq!((count, seen.len()), (417, 394));
    }

    /// The regions' borders: each side drawn once, and a large OpenSim
    /// region beside smaller ones keeps the stretches of its east and north
    /// sides that they do not reach.
    #[test]
    fn region_borders_keep_the_stretches_no_neighbour_draws() {
        let sim = |cells: u32| crate::world::worldmap::SimInfo {
            name: String::new(),
            access: 13,
            flags: 0,
            image: uuid::Uuid::nil(),
            size_x: cells * 256,
            size_y: cells * 256,
        };
        let mut sims = Sims::default();
        sims.insert((10, 10), sim(4));
        sims.insert((14, 10), sim(1));
        sims.insert((10, 14), sim(1));
        let lines = region_border_lines(&[(10, 10), (14, 10), (10, 14)], &sims);
        // the small regions' west and south sides take the first cell of
        // the large one's east and north sides; the other three cells stay
        assert!(lines.contains(&((14.0, 10.0), (14.0, 11.0))), "{lines:?}");
        assert!(lines.contains(&((14.0, 11.0), (14.0, 14.0))), "{lines:?}");
        assert!(lines.contains(&((10.0, 14.0), (11.0, 14.0))), "{lines:?}");
        assert!(lines.contains(&((11.0, 14.0), (14.0, 14.0))), "{lines:?}");
        assert!(!lines.contains(&((14.0, 10.0), (14.0, 14.0))), "{lines:?}");
        // a small region with nothing beyond draws its east and north sides
        assert!(lines.contains(&((15.0, 10.0), (15.0, 11.0))), "{lines:?}");
        assert!(lines.contains(&((14.0, 11.0), (15.0, 11.0))), "{lines:?}");
        // 3 regions: 2 sides each, the large one's 2 open runs, the small
        // ones' 2 sides each
        assert_eq!(lines.len(), 3 * 2 + 2 + 2 * 2, "{lines:?}");
    }
}

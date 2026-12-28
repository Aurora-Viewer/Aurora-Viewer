//! The sea grid (`WaterGround::sea`, 128 cells over 512 m around the
//! camera): the depth the wind's sea (aurora_render::water_sea) feels, and
//! sheltered water, where what stands still in the water or just above it
//! calms it. The shaders and the CPU samplers read it the same way.
//!
//! Two things per cell: how calm it is kept by something crossing the water
//! there (a hull, a wall, a house's foundations; not a buoy nor a piling,
//! which the waves pass round: `SMALL`), spread a
//! few metres around and further downwind, its lee; and the clearance up to
//! the lowest underside above the water (a deck, a floor on stilts), under
//! which the crests are kept. The Legacy Viewer's water has no waves to
//! shelter.
//!
//! Prims are boxes here (their scale and rotation). A mesh's box is no
//! stand-in for its shape: the meshes are drawn into the shore map
//! (aurora_render::water_shore, seen from below the water) and read by
//! their real shape once it comes back; until then a mesh shelters round
//! the core of its box. What moves or is physical is left to the caller to
//! leave out: a boat must not calm the water it rides.

use aurora_render::water_effects::{FAR_EXTENT, FarSea, OPEN_CLEARANCE, OPEN_DEPTH, OPEN_SEA};
use aurora_render::water_shore::{NONE, ShoreCell};
use glam::{Quat, Vec2, Vec3};

use aurora_render::water_effects::{LAND_DEPTH, SEA_GRID};

/// Cells baked around the grid on every side, so that its smoothing
/// finds the same neighbours wherever the grid is centred: a cell keeps
/// its value as the grid follows the camera (no waves popping).
const MARGIN: usize = 24;
/// How much of a mesh's box (across) calms the water round it.
const MESH_CORE: f32 = 0.6;
/// How far under the still water a prim must reach to cross it (m): the
/// shore map's view begins this far under the lowest water.
pub(super) const PIERCE: f32 = 0.3;
/// Undersides higher than this above the water leave the waves alone (m).
const OVERHEAD: f32 = OPEN_CLEARANCE;
/// How much sea is left right at what crosses the water.
const CALMEST: f32 = 0.15;
/// Radius of the calm around a crossing (m), and how much further it
/// reaches downwind (its lee).
const RADIUS: f32 = 5.0;
const LEE: f32 = 3.0;

/// One prim, as its world box.
#[derive(Debug, Clone, Copy)]
pub struct ShelterBox {
    pub center: Vec3,
    pub rotation: Quat,
    /// Half its scale.
    pub half: Vec3,
    /// A mesh or a sculpt: its box is a poor stand-in for its shape (a reef
    /// rock's box covers far more water than the rock), so it calms only
    /// round its core and caps no clearance (decks and floors are boxes).
    pub mesh: bool,
}

impl ShelterBox {
    /// The heights where a vertical line at `xy` enters and leaves the
    /// box, if it meets it (slab test in the box's own frame).
    pub(super) fn span(&self, xy: Vec2, from: f32) -> Option<(f32, f32)> {
        let inv = self.rotation.inverse();
        let o = inv * (xy.extend(from) - self.center);
        let d = inv * Vec3::Z;
        let (mut near, mut far) = (f32::NEG_INFINITY, f32::INFINITY);
        for axis in 0..3 {
            let (o, d, h) = (o[axis], d[axis], self.half[axis]);
            if d.abs() < 1e-6 {
                if o.abs() > h {
                    return None;
                }
                continue;
            }
            let (a, b) = ((-h - o) / d, (h - o) / d);
            near = near.max(a.min(b));
            far = far.min(a.max(b));
        }
        (near <= far).then_some((from + near, from + far))
    }

    /// The box's corners' bounds: xy, and lowest and highest z.
    fn bounds(&self) -> (Vec2, Vec2, f32, f32) {
        let (mut lo, mut hi) = (Vec3::splat(f32::INFINITY), Vec3::splat(f32::NEG_INFINITY));
        for i in 0..8 {
            let corner = Vec3::new(
                if i & 1 == 0 { -1.0 } else { 1.0 },
                if i & 2 == 0 { -1.0 } else { 1.0 },
                if i & 4 == 0 { -1.0 } else { 1.0 },
            ) * self.half;
            let p = self.center + self.rotation * corner;
            lo = lo.min(p);
            hi = hi.max(p);
        }
        (lo.truncate(), hi.truncate(), lo.z, hi.z)
    }
}

/// What is narrower than this across in both ways (m) stands in the waves
/// without holding them (a buoy, a post, a piling): they pass round it. As a
/// crossing it calmed the water round it and held it under its top, a disc
/// of still water a dozen metres wide that stood up from every trough
/// (the human, 2026-11-30).
const SMALL: f32 = 2.5;
/// A shore map's crossing alone in its cell, with none beside it, holds
/// nothing under this share of the cell (a mesh buoy); a wall crosses a run
/// of cells, a pontoon fills its own.
const SMALL_SHARE: f32 = 0.25;

/// How much of a cell an underside of the shore map must cover to hold the
/// cell's crests under it (a deck's edge over a corner of a cell does not;
/// `lowest` then spreads what holds to the cells around).
const UNDER_SHARE: f32 = 0.25;

/// The grid over `origin`..`origin + extent` (cells as the water ground's,
/// `levels` its water height per cell), for `boxes` and a wind blowing
/// toward `wind` (zero: no lee). Per cell: [calm, clearance]. With `shore`
/// (aurora_render::water_shore: the meshes seen from below, per cell), the
/// meshes stand in the water by their real shape and their boxes are left
/// out; the prims keep their boxes, near enough their shape (what is
/// small, `SMALL` and `SMALL_SHARE`, holds nothing).
pub fn bake(
    origin: Vec2,
    extent: f32,
    size: usize,
    levels: &[f32],
    boxes: &[ShelterBox],
    wind: Vec2,
    shore: Option<&[ShoreCell]>,
) -> Vec<[f32; 2]> {
    let mut grid = vec![[1.0, OPEN_CLEARANCE]; size * size];
    let shore = shore.filter(|s| s.len() == size * size);
    if levels.len() != size * size || !extent.is_finite() || extent <= 0.0 || (boxes.is_empty() && shore.is_none()) {
        return grid;
    }
    let cell = extent / size as f32;
    let centre = |x: usize, y: usize| origin + (Vec2::new(x as f32, y as f32) + Vec2::splat(0.5)) * cell;
    let index = |p: Vec2| {
        let c = ((p - origin) / cell).floor();
        (c.x >= 0.0 && c.y >= 0.0 && c.x < size as f32 && c.y < size as f32).then(|| c.y as usize * size + c.x as usize)
    };
    let mut crossed = vec![false; size * size];
    if let Some(cells) = shore {
        let solid = |i: usize| cells[i].inside > 0.0 && cells[i].top < NONE && cells[i].top >= levels[i] - PIERCE;
        // (a crossing alone in its cell and thin in it: something small)
        let alone = |i: usize| {
            let (x, y) = ((i % size) as i32, (i / size) as i32);
            !(-1..=1).any(|dy| {
                (-1..=1).any(|dx| {
                    let (nx, ny) = (x + dx, y + dy);
                    (dx, dy) != (0, 0)
                        && nx >= 0
                        && ny >= 0
                        && nx < size as i32
                        && ny < size as i32
                        && solid(ny as usize * size + nx as usize)
                })
            })
        };
        for (i, c) in cells.iter().enumerate() {
            let water = levels[i];
            // seen from inside a solid cut just under the water: it crosses
            // it, and holds the sea under its top (a floor laid at the
            // water); unless the cut was under a lower region's water and
            // all of it lies under this one's; not something small standing
            // in the waves (`SMALL_SHARE`)
            if solid(i) && !(c.inside < SMALL_SHARE && alone(i)) {
                crossed[i] = true;
                grid[i][1] = grid[i][1].min((c.top - water).max(0.0));
            }
            // an underside over most of the cell: under the water, it
            // reaches into it from above (a hull, a floor's foot); over it,
            // the crests stay under it
            if c.under >= UNDER_SHARE && c.underside < NONE {
                let h = c.underside - water;
                if (-PIERCE..=0.0).contains(&h) {
                    crossed[i] = true;
                    grid[i][1] = 0.0;
                } else if h > 0.0 && h < OVERHEAD {
                    grid[i][1] = grid[i][1].min(h);
                }
            }
        }
    }
    for b in boxes {
        if !(b.center.is_finite() && b.rotation.is_finite() && b.half.is_finite()) {
            continue;
        }
        // a mesh is on the shore map, by its shape
        if b.mesh && shore.is_some() {
            continue;
        }
        // a mesh shelters round the core of its box only
        let core;
        let b = if b.mesh {
            core = ShelterBox {
                half: Vec3::new(b.half.x * MESH_CORE, b.half.y * MESH_CORE, b.half.z),
                ..*b
            };
            &core
        } else {
            b
        };
        let (lo, hi, bottom, top) = b.bounds();
        // the waves pass round something small (`SMALL`)
        if (hi - lo).max_element() < SMALL {
            continue;
        }
        let Some(home) = index(b.center.truncate()) else {
            continue;
        };
        let water = levels[home];
        if top < water - PIERCE || bottom > water + OVERHEAD {
            continue;
        }
        // a box thinner than a cell (a thin wall) still marks the cells it
        // stands in
        let mesh = b.mesh;
        let reach = |water: f32, (enter, leave): (f32, f32), i: usize, grid: &mut Vec<[f32; 2]>, crossed: &mut Vec<bool>| {
            if leave < water - PIERCE {
                return;
            }
            if enter <= water {
                crossed[i] = true;
                // (a mesh's box is not its shape: a reef rock's would hold
                // the sea flat over all the water it spans)
                if mesh {
                    return;
                }
                // what crosses the water holds it under its top too: a floor
                // laid at the water keeps the sea from showing through it
                // (a piling or a wall stands higher than any crest)
                grid[i][1] = grid[i][1].min((leave - water).max(0.0));
            } else if enter - water < OVERHEAD {
                grid[i][1] = grid[i][1].min(enter - water);
            }
        };
        reach(water, (bottom, top), home, &mut grid, &mut crossed);
        let first = ((lo - origin) / cell)
            .floor()
            .clamp(Vec2::ZERO, Vec2::splat(size as f32 - 1.0))
            .as_uvec2();
        let last = ((hi - origin) / cell)
            .floor()
            .clamp(Vec2::ZERO, Vec2::splat(size as f32 - 1.0))
            .as_uvec2();
        for y in first.y as usize..=last.y as usize {
            for x in first.x as usize..=last.x as usize {
                let i = y * size + x;
                if let Some(span) = b.span(centre(x, y), levels[i] - PIERCE) {
                    reach(levels[i], span, i, &mut grid, &mut crossed);
                }
            }
        }
    }
    // the calm spreads from what crosses the water, further downwind
    let toward = wind.try_normalize();
    let reach_cells = ((RADIUS * if toward.is_some() { LEE } else { 1.0 }) / cell).ceil() as i32;
    for (i, _) in crossed.iter().enumerate().filter(|(_, c)| **c) {
        let (cx, cy) = ((i % size) as i32, (i / size) as i32);
        for dy in -reach_cells..=reach_cells {
            for dx in -reach_cells..=reach_cells {
                let (x, y) = (cx + dx, cy + dy);
                if x < 0 || y < 0 || x >= size as i32 || y >= size as i32 {
                    continue;
                }
                let offset = Vec2::new(dx as f32, dy as f32) * cell;
                let distance = match toward {
                    Some(t) => {
                        let along = offset.dot(t);
                        let across = offset.perp_dot(t);
                        let along = if along > 0.0 { along / LEE } else { along };
                        (along * along + across * across).sqrt()
                    }
                    None => offset.length(),
                };
                let t = (distance / RADIUS).clamp(0.0, 1.0);
                let calm = CALMEST + (1.0 - CALMEST) * t * t * (3.0 - 2.0 * t);
                let j = y as usize * size + x as usize;
                grid[j][0] = grid[j][0].min(calm);
            }
        }
    }
    grid
}

/// The grid the waves read (`WaterGround::sea`): per cell the wave depth
/// (`heights`' depth, bounded to `OPEN_DEPTH`, land at 0, smoothed over
/// about 2 cells either side so that a step of the bed, a region's edge or
/// a cell of unknown ground slopes the sea instead of raising a wall of
/// water) and the shelter (smoothed over a cell, then quantized as the
/// texture keeps it). (The viewer bakes in two halves, `sample_ground`
/// then `bake_grid` on a worker; the tests in one.)
#[cfg(test)]
pub fn sea_grid(
    origin: Vec2,
    extent: f32,
    ground_water: impl Fn(Vec2) -> [f32; 2] + Sync,
    boxes: &[ShelterBox],
    wind: Vec2,
    swell: Swell,
) -> Vec<[f32; 8]> {
    bake_grid(
        origin,
        extent,
        &sample_ground(origin, extent, ground_water),
        boxes,
        wind,
        swell,
        None,
        None,
    )
}

/// The ground and the water heights `sea_grid` bakes from, its margin
/// included (the part that reads the world: quick, on the caller's thread).
pub fn sample_ground(origin: Vec2, extent: f32, ground_water: impl Fn(Vec2) -> [f32; 2] + Sync) -> Vec<[f32; 2]> {
    let n = SEA_GRID + 2 * MARGIN;
    let cell = extent / SEA_GRID as f32;
    let from = origin - Vec2::splat(MARGIN as f32 * cell);
    // row by row through frame_par: called from the frame, a plain rayon
    // loop held it for a pool worker on a busy region (#4121)
    let rows: Vec<usize> = (0..n).collect();
    crate::frame_par::fold(
        &rows,
        crate::frame_par::Grain { chunk: 4, per_helper: 8 },
        Vec::new,
        |mut heights, &row| {
            heights.extend((0..n).map(|column| ground_water(from + (Vec2::new(column as f32, row as f32) + Vec2::splat(0.5)) * cell)));
            heights
        },
    )
    .into_iter()
    .flatten()
    .collect()
}

/// `sea_grid` from `sample_ground`'s heights (the slow part: the
/// refraction's marching, the shadow and the shelter; on a worker). `far`:
/// the sea round it (water_far.rs), whose land shelters this one's water
/// too, and into whose exposure this one's turns by its edge.
pub fn bake_grid(
    origin: Vec2,
    extent: f32,
    heights: &[[f32; 2]],
    boxes: &[ShelterBox],
    wind: Vec2,
    swell: Swell,
    shore: Option<&[ShoreCell]>,
    far: Option<&super::water_far::FarGrid>,
) -> Vec<[f32; 8]> {
    let n = SEA_GRID + 2 * MARGIN;
    if heights.len() != n * n {
        return Vec::new();
    }
    let cell = extent / SEA_GRID as f32;
    let from = origin - Vec2::splat(MARGIN as f32 * cell);
    let depth: Vec<f32> = heights.iter().map(|h| (h[1] - h[0]).clamp(-LAND_DEPTH, OPEN_DEPTH)).collect();
    let depth = smooth(&smooth(&smooth(&depth, n, 2), n, 2), n, 2);
    // (the marching's first-order fronts leave a cell-sized ripple in the
    // shallows, which the swell's direction would draw as tiles: smoothed,
    // a linear field stays as it is)
    let toward = swell.toward.try_normalize().unwrap_or(Vec2::X);
    let (travel, label) = refract(&depth, n, cell, from, origin, swell);
    let travel = smooth(&smooth(&travel, n, 1), n, 1);
    let label = smooth(&smooth(&label, n, 1), n, 1);
    // (spread some 15 m either side: the sets of the two arms fade out
    // into it instead of meeting at a step)
    let seam = smooth(&smooth(&seams(&label, n, cell), n, 2), n, 2)
        .iter()
        .map(|s| (s * 2.5).min(1.0))
        .collect::<Vec<f32>>();
    let (reach, chop) = exposure(&depth, n, cell, swell.toward, far.map(|f| (&*f.land, from)));
    // (land takes the water's beside it before the smoothing: counted as
    // open, it made a sheltered lake's shore look exposed to the ocean)
    let (reach, chop) = (from_water(&reach, &depth, n), from_water(&chop, &depth, n));
    let (reach, chop) = (smooth(&smooth(&reach, n, 2), n, 2), smooth(&smooth(&chop, n, 2), n, 2));
    let lakes = from_water(&lakes(&depth, n), &depth, n);
    let inner = |i: usize| (i / SEA_GRID + MARGIN) * n + i % SEA_GRID + MARGIN;
    let around = far.map(|f| FarSea {
        cells: f.cells.clone(),
        origin: f.origin.to_array(),
        blend: 1.0,
        ..Default::default()
    });
    let levels: Vec<f32> = (0..SEA_GRID * SEA_GRID).map(|i| heights[inner(i)][1]).collect();
    let shelter = bake(origin, extent, SEA_GRID, &levels, boxes, wind, shore);
    let calm: Vec<f32> = shelter.iter().map(|c| c[0]).collect();
    let clearance: Vec<f32> = shelter.iter().map(|c| c[1]).collect();
    // (the clearance spreads a cell before it is smoothed: averaged with
    // open neighbours, a small floor's would no longer hold the crests;
    // then it rises gently away from what holds it, `ramp`)
    let clearance = ramp(&lowest(&clearance, SEA_GRID), SEA_GRID, CLEARANCE_RISE);
    let (calm, clearance) = (smooth(&calm, SEA_GRID, 1), smooth(&clearance, SEA_GRID, 1));
    let mut cells: Vec<[f32; 8]> = (0..SEA_GRID * SEA_GRID)
        .map(|i| {
            let [c, h] = aurora_render::water_effects::quantize_shelter(calm[i], clearance[i]);
            // the refraction as its offset from the open sea's plane wave:
            // open water then follows the swell as it turns, with no jump
            // when the grid is baked again for a new direction
            let centre = origin + (Vec2::new((i % SEA_GRID) as f32, (i / SEA_GRID) as f32) + Vec2::splat(0.5)) * cell;
            let offset = travel[inner(i)] - (centre - origin).dot(toward);
            let open = faded(centre - origin, extent) * (1.0 - lakes[inner(i)]);
            let [_, far_reach, far_chop] = around.as_ref().map_or(OPEN_SEA, |f| f.at(centre));
            let opened = |v: f32, to: f32| v + (to - v) * open;
            let [r, k] =
                aurora_render::water_effects::quantize_exposure(opened(reach[inner(i)], far_reach), opened(chop[inner(i)], far_chop));
            // and the ray label's, across the open sea's way (the swell's
            // sets lie along it: water_sets), back to the open sea's by
            // the grid's edge, as the point read past it takes; its seam
            // as the bake found it, the label's whole jump (faded with the
            // label, the seam was gone 200 m behind an island while the
            // jump was still there, and the sets stepped across it)
            let across = Vec2::new(-toward.y, toward.x);
            // (a lake's too: past the edge it is the open sea's)
            let label = (label[inner(i)] - (centre - origin).dot(across)) * (1.0 - faded(centre - origin, extent));
            [depth[inner(i)], c, h, offset, r, k, label, seam[inner(i)]]
        })
        .collect();
    edge_over_land(&mut cells, |i| {
        // (and the cells that smoothing the travel, twice over a cell each
        // way, mixed land's into)
        let at = inner(i);
        (at / n - 2..=at / n + 2).any(|y| (at % n - 2..=at % n + 2).any(|x| depth[y * n + x] <= LAND))
    });
    cells
}

/// The swell's travel and ray label (their offsets) of the grid's outermost
/// cells on or beside `land`, taken from the water's either side along the
/// edge, in a straight line from one to the other (the open sea's where the
/// whole edge is land). Past the grid the edge's offsets go on for good
/// (`WaterGround::sea_cell`), and land's, where the swell gains 160 m a cell
/// (`index`), drew the sea beyond a coast that crosses the edge in stripes
/// a cell or two wide, out to the horizon. (The row inside the edge keeps
/// its own: they part under the land and in the shallows at its foot.)
/// Where the swell comes much later on one side of a narrow headland than
/// on the other, the line is still steep, and short waves can show past it.
pub(super) fn edge_over_land(cells: &mut [[f32; 8]], land: impl Fn(usize) -> bool) {
    const N: usize = SEA_GRID;
    if cells.len() != N * N {
        return;
    }
    // the edge's cells, once round the grid
    let last = N - 1;
    let ring: Vec<usize> = (0..last)
        .chain((0..last).map(|y| y * N + last))
        .chain((0..last).map(|x| last * N + last - x))
        .chain((0..last).map(|y| (last - y) * N))
        .collect();
    let water: Vec<usize> = (0..ring.len()).filter(|&r| !land(ring[r])).collect();
    let Some(&first) = water.first() else {
        for &i in &ring {
            (cells[i][3], cells[i][6]) = (0.0, 0.0);
        }
        return;
    };
    let ends = water[1..].iter().copied().chain([first + ring.len()]);
    for (&from, to) in water.iter().zip(ends) {
        let (a, b) = (cells[ring[from]], cells[ring[to % ring.len()]]);
        for r in from + 1..to {
            let t = (r - from) as f32 / (to - from) as f32;
            let cell = &mut cells[ring[r % ring.len()]];
            for k in [3, 6] {
                cell[k] = a[k] + (b[k] - a[k]) * t;
            }
        }
    }
}

/// The main swell the sea grid refracts: the way it travels (unit) and its
/// wavenumber in open water (rad/m).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Swell {
    pub toward: Vec2,
    pub k: f32,
}

/// The wave depth (m) down to which a cell is land to the swell.
pub(super) const LAND: f32 = 0.02;

/// How much slower than in open water (`OPEN_DEPTH`) the swell travels
/// `depth` deep, the refraction index: shallow water slows it (Eckart's
/// form of the dispersion relation, k·d ≈ k0·d / √tanh(k0·d)), up to 6
/// times; land it cannot cross, but it can be reached across (for the
/// swash) at a cost no wave takes when water goes round.
fn index(depth: f32, k: f32) -> f32 {
    if depth <= LAND {
        return 40.0;
    }
    ((k * OPEN_DEPTH).tanh() / (k * depth.max(0.05)).tanh()).sqrt().clamp(1.0, 6.0)
}

/// The swell's travel per cell of an `n`-square grid of `cell` m from
/// `from`: how far along it the swell has come, in open-water metres from
/// `origin` (its phase there is k · travel). Fast marching (the eikonal
/// |∇travel| = index) from the edges the swell comes in by, where it is
/// the open sea's plane wave: it slows and shortens in the shallows, turns
/// to face every shore and wraps round islands, its two arms crossing in
/// their lee. In open water it is the plane wave exactly (the first-order
/// update keeps linear fields). Water no swell reaches but across land (a
/// pond, a strait behind an island as long as the grid) has the crossing
/// taken out, so that where the swell comes to it first it is the plane
/// wave: the grid's edge has no leap to it (`edge_over_land`). Cells it
/// cannot reach keep the plane.
/// With it, the ray label: which of the open sea's rays reaches each cell,
/// as its distance across the open sea's way from `origin`, carried along
/// the rays from the upwind cells the travel comes from (weighted as the
/// travel's gradient: the first-order upwind transport of a value constant
/// along the rays). In open water it is the plane's across the way
/// exactly; it bends with the rays as they turn to a shore or round an
/// island, and jumps where the two arms cross in the lee (`seams`).
fn refract(depth: &[f32], n: usize, cell: f32, from: Vec2, origin: Vec2, swell: Swell) -> (Vec<f32>, Vec<f32>) {
    let toward = swell.toward.try_normalize().unwrap_or(Vec2::X);
    let centre = |i: usize| from + (Vec2::new((i % n) as f32, (i / n) as f32) + Vec2::splat(0.5)) * cell;
    let plane = |i: usize| (centre(i) - origin).dot(toward);
    let across = Vec2::new(-toward.y, toward.x);
    let plane_across = |i: usize| (centre(i) - origin).dot(across);
    let mut travel = vec![f32::INFINITY; n * n];
    let mut label: Vec<f32> = (0..n * n).map(plane_across).collect();
    let mut starts = Vec::new();
    for i in 0..n * n {
        let (x, y) = (i % n, i / n);
        // the edges the swell comes in by (their outward normal against it)
        let entering = (x == 0 && toward.x > 1e-3)
            || (x == n - 1 && toward.x < -1e-3)
            || (y == 0 && toward.y > 1e-3)
            || (y == n - 1 && toward.y < -1e-3);
        if entering && depth[i] > LAND {
            travel[i] = plane(i);
            starts.push(i);
        }
    }
    let k = swell.k.max(1e-4);
    march(depth, n, cell, k, &starts, false, &mut travel, &mut label);
    let water = |i: usize| depth[i] > LAND;
    let mut seen = vec![false; n * n];
    // the water joined to `start`'s
    let mut joined = |start: usize| {
        let mut cells = Vec::new();
        if !std::mem::replace(&mut seen[start], true) {
            cells.push(start);
        }
        let mut at = 0;
        while let Some(&i) = cells.get(at) {
            at += 1;
            let (x, y) = (i % n, i / n);
            let sides = [
                (x > 0, i.wrapping_sub(1)),
                (x + 1 < n, i + 1),
                (y > 0, i.wrapping_sub(n)),
                (y + 1 < n, i + n),
            ];
            for (_, j) in sides.into_iter().filter(|s| s.0) {
                if water(j) && !std::mem::replace(&mut seen[j], true) {
                    cells.push(j);
                }
            }
        }
        cells
    };
    for &i in &starts {
        joined(i);
    }
    let mut taken = false;
    for i in (0..n * n).filter(|&i| water(i)) {
        let cells = joined(i);
        let late = cells.iter().map(|&j| travel[j] - plane(j)).fold(f32::INFINITY, f32::min);
        // (all of it: a whole number of waves would be another number as the
        // wind lengthens them, and the water went flat as one grid faded
        // into the next)
        if late.is_finite() {
            taken = true;
            for j in cells {
                travel[j] -= late;
            }
        }
    }
    if taken {
        // (land again from the water now round it, or the leap would be at
        // the shore, in its surf)
        let shores: Vec<usize> = (0..n * n).filter(|&i| water(i) && travel[i].is_finite()).collect();
        for i in (0..n * n).filter(|&i| !water(i)) {
            travel[i] = f32::INFINITY;
        }
        // (its label stays the first marching's)
        march(depth, n, cell, k, &shores, true, &mut travel, &mut label.clone());
    }
    let travel = (0..n * n)
        .map(|i| if travel[i].is_finite() { travel[i] } else { plane(i) })
        .collect();
    (travel, label)
}

/// A travel, in the order of the marching.
#[derive(PartialEq)]
struct Key(f32);
impl Eq for Key {}
impl PartialOrd for Key {
    fn partial_cmp(&self, o: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(o))
    }
}
impl Ord for Key {
    fn cmp(&self, o: &Self) -> std::cmp::Ordering {
        self.0.total_cmp(&o.0)
    }
}

/// `refract`'s fast marching, from the cells of `starts` with the `travel`
/// and the ray `label` they have; over land alone (`land_only`), or over all.
#[allow(clippy::too_many_arguments)]
fn march(depth: &[f32], n: usize, cell: f32, k: f32, starts: &[usize], land_only: bool, travel: &mut [f32], label: &mut [f32]) {
    use std::cmp::Reverse;
    let mut done = vec![false; n * n];
    let mut heap: std::collections::BinaryHeap<_> = starts.iter().map(|&i| Reverse((Key(travel[i]), i))).collect();
    while let Some(Reverse((Key(t), i))) = heap.pop() {
        if done[i] || t > travel[i] {
            continue;
        }
        done[i] = true;
        let (x, y) = ((i % n) as i32, (i / n) as i32);
        for (dx, dy) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
            let (nx, ny) = (x + dx, y + dy);
            if nx < 0 || ny < 0 || nx >= n as i32 || ny >= n as i32 {
                continue;
            }
            let j = ny as usize * n + nx as usize;
            if done[j] || (land_only && depth[j] > LAND) {
                continue;
            }
            // the upwind (done) neighbours on each axis, with their labels
            let at = |x: i32, y: i32| {
                if x < 0 || y < 0 || x >= n as i32 || y >= n as i32 {
                    return (f32::INFINITY, 0.0);
                }
                let c = y as usize * n + x as usize;
                if done[c] { (travel[c], label[c]) } else { (f32::INFINITY, 0.0) }
            };
            let lower = |p: (f32, f32), q: (f32, f32)| if q.0 < p.0 { q } else { p };
            let (a, la) = lower(at(nx - 1, ny), at(nx + 1, ny));
            let (b, lb) = lower(at(nx, ny - 1), at(nx, ny + 1));
            let f = cell * index(depth[j], k);
            let (t, l) = if (a - b).abs() >= f || !a.is_finite() || !b.is_finite() {
                if a < b { (a + f, la) } else { (b + f, lb) }
            } else {
                let t = (a + b + (2.0 * f * f - (a - b) * (a - b)).sqrt()) * 0.5;
                // (the label from both, as the rays come in between them)
                let (wa, wb) = ((t - a).max(0.0), (t - b).max(0.0));
                (t, (wa * la + wb * lb) / (wa + wb).max(1e-6))
            };
            if t < travel[j] {
                travel[j] = t;
                label[j] = l;
                heap.push(Reverse((Key(t), j)));
            }
        }
    }
}

/// Where the swell's two arms cross in an island's lee (0 elsewhere, 1 on
/// the seam), from the ray label of an `n`-square grid of `cell` m
/// (`refract`): there it jumps from one arm's rays to the other's, and a
/// set laid along it would jump with it. Across the open sea's way the
/// label grows a metre a metre; it is a seam from 1.6 times as fast, whole
/// from 3 (where rays converge on an island's open side the label stays
/// under it: the test island's front, not a headland's, measured).
fn seams(label: &[f32], n: usize, cell: f32) -> Vec<f32> {
    let at = |x: usize, y: usize| label[y.min(n - 1) * n + x.min(n - 1)];
    (0..n * n)
        .map(|i| {
            let (x, y) = (i % n, i / n);
            let gx = at(x + 1, y) - at(x.saturating_sub(1), y);
            let gy = at(x, y + 1) - at(x, y.saturating_sub(1));
            let spans = |c: usize| if c == 0 || c == n - 1 { 1.0 } else { 2.0 };
            let g = Vec2::new(gx / (spans(x) * cell), gy / (spans(y) * cell)).length();
            let t = ((g - 1.6) / 1.4).clamp(0.0, 1.0);
            t * t * (3.0 - 2.0 * t)
        })
        .collect()
}

/// How exposed each cell is to the sea (1 open, less sheltered by land):
/// how much of the open sea's swell reaches it, and how much wind chop it
/// can build. A fan of rays looks back up the swell (`toward` is the way it
/// goes), up to 400 m, each weighed by how much of a wind sea comes from
/// its side (the square of the cosine). The share that find open water
/// (beyond that, or beyond the grid) is how much swell comes in, bending
/// round an island but not into a lake; the open water they cross, the
/// fetch, is how much chop the wind raises there (a lake of 200 m builds
/// short chop and no swell). Over the whole fan, as the effective fetch of
/// the coasts' engineers (Saville, 1954): by the middle ray alone, the calm
/// behind an island was a band as wide as it, straight-sided, down to the
/// grid's edge, a square of still water on the sea. The caller smooths
/// both, which softens the shadow's edges the way diffraction does. A ray
/// that leaves the grid goes on over `beyond`: the far land, and where this
/// grid's corner lies in the world.
fn exposure(depth: &[f32], n: usize, cell: f32, toward: Vec2, beyond: Option<(&FarLand, Vec2)>) -> (Vec<f32>, Vec<f32>) {
    /// The rays on either side of the middle one, and the angle between
    /// them.
    const SIDE: i32 = 6;
    const APART: f32 = 11.25;
    const REACH: f32 = 400.0;
    /// The fetch (m) that raises the whole chop; a ray that meets no land
    /// counts for twice that, so that a shore along the wind, which closes
    /// half the fan, leaves the sea off it whole.
    const FULL: f32 = 800.0;
    let back = -toward.try_normalize().unwrap_or(Vec2::X);
    let steps = (REACH / cell).ceil() as usize;
    let rays: Vec<(Vec2, f32)> = (-SIDE..=SIDE)
        .map(|k| {
            let angle = (k as f32 * APART).to_radians();
            (Vec2::from_angle(angle).rotate(back), angle.cos().powi(2))
        })
        .collect();
    let total: f32 = rays.iter().map(|r| r.1).sum();
    let land = |i: usize| depth[i] < 0.3;
    // how many cells off the land is (a chamfer distance, at most 1.083
    // times the true one): a ray leaps over the open water
    let far: Vec<f32> = (0..n * n).map(|i| if land(i) { 0.0 } else { 2.0 * n as f32 }).collect();
    let far = ramp(&far, n, 1.0);
    // how far a ray goes over water before land (None: open)
    let meets = |start: Vec2, dir: Vec2| {
        let mut s = 1;
        while s <= steps {
            let p = start + dir * s as f32;
            if p.x < 0.0 || p.y < 0.0 || p.x >= n as f32 || p.y >= n as f32 {
                let (land, from) = beyond?;
                return land.meets(from + start * cell, dir, s as f32 * cell, REACH);
            }
            let i = p.y as usize * n + p.x as usize;
            if land(i) {
                return Some(s as f32 * cell);
            }
            // (the cells' corners left to it on both sides)
            let mut leap = far[i] / 1.083 - 1.5;
            if beyond.is_some() {
                // (nor over the edge, past which there may be land)
                leap = leap.min(p.min_element().min(n as f32 - p.max_element()));
            }
            s += (leap as usize).max(1);
        }
        None
    };
    (0..n * n)
        .map(|i| {
            if depth[i] <= 0.0 {
                return (f32::NAN, f32::NAN);
            }
            let start = Vec2::new((i % n) as f32, (i / n) as f32) + Vec2::splat(0.5);
            let (mut swell, mut fetch) = (0.0, 0.0);
            for &(dir, weight) in &rays {
                match meets(start, dir) {
                    None => {
                        swell += weight;
                        fetch += weight * 2.0 * FULL;
                    }
                    Some(d) => {
                        let t = ((d - 100.0) / (REACH - 100.0)).clamp(0.0, 1.0);
                        let t = t * t * (3.0 - 2.0 * t);
                        swell += weight * t;
                        // (the whole chop again as the land gets too far
                        // to count)
                        fetch += weight * (d + (FULL - d) * t);
                    }
                }
            }
            let (swell, fetch) = (swell / total, fetch / total);
            // the swell needs a long way of open water to build, the chop a
            // short one (and grows with the swell that comes in)
            let built = (fetch / 1500.0).clamp(0.0, 1.0);
            let reach = swell.max(built * built * (3.0 - 2.0 * built));
            let chop = (fetch / FULL).sqrt().clamp(0.05, 1.0) * (0.6 + 0.4 * reach);
            (reach, chop)
        })
        .unzip()
}

/// The land round the sea grid on the far sea's cells (`FarSea`), and how far
/// it is from each.
pub struct FarLand {
    origin: Vec2,
    /// The water's depth over each cell's highest ground (m).
    depth: std::sync::Arc<[f32]>,
    /// How many cells off the land is (as `exposure`'s `far`).
    off: std::sync::Arc<[f32]>,
}

/// The far sea's cells (m).
const FAR_CELL: f32 = FAR_EXTENT / SEA_GRID as f32;

impl FarLand {
    /// `depths`: `SEA_GRID` cells a side from `origin`.
    pub fn new(origin: Vec2, depths: &[f32]) -> FarLand {
        let off: Vec<f32> = depths.iter().map(|d| if *d < 0.3 { 0.0 } else { 2.0 * SEA_GRID as f32 }).collect();
        FarLand {
            origin,
            off: ramp(&off, SEA_GRID, 1.0).into(),
            depth: depths.into(),
        }
    }

    /// It in coordinates moved `by` (m).
    pub fn moved(&self, by: Vec2) -> FarLand {
        FarLand {
            origin: self.origin + by,
            depth: self.depth.clone(),
            off: self.off.clone(),
        }
    }

    /// How far from `start` (m), from `at` on and up to `reach`, a ray along
    /// `dir` meets land.
    fn meets(&self, start: Vec2, dir: Vec2, mut at: f32, reach: f32) -> Option<f32> {
        while at <= reach {
            let c = (start + dir * at - self.origin) / FAR_CELL;
            if c.x < 0.0 || c.y < 0.0 || c.x >= SEA_GRID as f32 || c.y >= SEA_GRID as f32 {
                return None;
            }
            let off = self.off.get(c.y as usize * SEA_GRID + c.x as usize)?;
            if *off <= 0.0 {
                return Some(at);
            }
            // (half a cell at least: a corner is not leapt over)
            at += ((off / 1.083 - 1.5) * FAR_CELL).max(FAR_CELL * 0.5);
        }
        None
    }

    /// Which of the cells within reach of the sea grid at `at` are land:
    /// what that grid's exposure takes from here. Whether any is.
    pub fn mark(&self, at: Vec2, extent: f32, h: &mut impl std::hash::Hasher) -> bool {
        use std::hash::Hash;
        let mut some = false;
        let lo = ((at - Vec2::splat(400.0) - self.origin) / FAR_CELL).floor().as_ivec2();
        let hi = ((at + Vec2::splat(extent + 400.0) - self.origin) / FAR_CELL).ceil().as_ivec2();
        let side = SEA_GRID as i32;
        for y in lo.y.clamp(0, side)..hi.y.clamp(0, side) {
            for x in lo.x.clamp(0, side)..hi.x.clamp(0, side) {
                let land = self.off[(y * side + x) as usize] <= 0.0;
                land.hash(h);
                some |= land;
            }
        }
        some
    }
}

/// The far sea over `land` for a swell going `toward`: per cell its wave
/// depth, how much of the swell reaches it and the chop there (`exposure`,
/// as the sea grid's). A cell is as shallow as over its highest ground (the
/// waves end before the shore, never past it), and its last cells are open
/// sea, as all there is past them.
pub fn bake_far(land: &FarLand, toward: Vec2) -> Vec<[f32; 3]> {
    const OUT: f32 = 4.0;
    let n = SEA_GRID;
    if land.depth.len() != n * n {
        return Vec::new();
    }
    let depth: Vec<f32> = land.depth.iter().map(|d| d.clamp(-LAND_DEPTH, OPEN_DEPTH)).collect();
    let (reach, chop) = exposure(&depth, n, FAR_CELL, toward, None);
    let (reach, chop) = (from_water(&reach, &depth, n), from_water(&chop, &depth, n));
    let soft = |v: &[f32]| smooth(&smooth(v, n, 1), n, 1);
    let (reach, chop, sloped) = (soft(&reach), soft(&chop), smooth(&depth, n, 1));
    (0..n * n)
        .map(|i| {
            let (x, y) = (i % n, i / n);
            let edge = x.min(y).min(n - 1 - x).min(n - 1 - y) as f32;
            let t = (edge / OUT).clamp(0.0, 1.0);
            let t = t * t * (3.0 - 2.0 * t);
            let [r, c] = aurora_render::water_effects::quantize_exposure(1.0 + (reach[i] - 1.0) * t, 1.0 + (chop[i] - 1.0) * t);
            [OPEN_DEPTH + (sloped[i].min(depth[i]) - OPEN_DEPTH) * t, r, c]
        })
        .collect()
}

/// How far into the far sea's waves (the open sea's without one) a place
/// `at` m from the grid's corner is taken (0..1), so that land's calm never
/// ends at the grid's edge: cut there, it drew the edge, a straight line, on
/// the sea. Round, from a
/// little over half the way out to just short of the edge.
fn faded(at: Vec2, extent: f32) -> f32 {
    let half = extent * 0.5;
    let t = (((at - Vec2::splat(half)).length() / half - 0.55) / 0.4).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// The water that no way of water joins to the grid's edge (1; 0 the sea,
/// NaN land): a lake, whose calm goes on all the way to its shores.
fn lakes(depth: &[f32], n: usize) -> Vec<f32> {
    let mut lake: Vec<f32> = depth.iter().map(|d| if *d > 0.0 { 1.0 } else { f32::NAN }).collect();
    let mut reached: Vec<usize> = (0..n * n)
        .filter(|i| i % n == 0 || i % n == n - 1 || i / n == 0 || i / n == n - 1)
        .collect();
    while let Some(i) = reached.pop() {
        // (land, or the sea already)
        if lake[i] != 1.0 {
            continue;
        }
        lake[i] = 0.0;
        let (x, y) = (i % n, i / n);
        if x > 0 {
            reached.push(i - 1);
        }
        if x + 1 < n {
            reached.push(i + 1);
        }
        if y > 0 {
            reached.push(i - n);
        }
        if y + 1 < n {
            reached.push(i + n);
        }
    }
    lake
}

/// `values` on land (NaN there) filled from the water beside it, a cell a
/// pass for 6 passes (the swash runs up the beach with its sea's values);
/// land further in takes 1.
fn from_water(values: &[f32], depth: &[f32], n: usize) -> Vec<f32> {
    let mut v = values.to_vec();
    if v.len() != n * n || depth.len() != n * n {
        return v;
    }
    for _ in 0..6 {
        let prev = v.clone();
        for i in 0..n * n {
            if !prev[i].is_nan() {
                continue;
            }
            let (x, y) = ((i % n) as i32, (i / n) as i32);
            let (mut sum, mut count) = (0.0, 0);
            for (dx, dy) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
                let (nx, ny) = (x + dx, y + dy);
                if nx >= 0 && ny >= 0 && nx < n as i32 && ny < n as i32 {
                    let o = prev[(ny * n as i32 + nx) as usize];
                    if !o.is_nan() {
                        sum += o;
                        count += 1;
                    }
                }
            }
            if count > 0 {
                v[i] = sum / count as f32;
            }
        }
    }
    v.iter().map(|x| if x.is_nan() { 1.0 } else { *x }).collect()
}

/// Each cell's lowest value among its own and its 8 neighbours'.
/// How much the clearance rises per cell away from what holds the crests
/// (m): beside a deck the crests come back over a few cells instead of
/// standing up at its edge (a marina's decks drew a hard line round the
/// sea they held, the human, 2026-11-30).
const CLEARANCE_RISE: f32 = 1.0;

/// `values` over a `size`-square grid, each no higher than a neighbour's
/// plus `rise` per cell between them (a two-pass chamfer distance; the
/// diagonals 1.4 cells).
fn ramp(values: &[f32], size: usize, rise: f32) -> Vec<f32> {
    let mut out = values.to_vec();
    if values.len() != size * size {
        return out;
    }
    let n = size as i32;
    let diagonal = rise * std::f32::consts::SQRT_2;
    let step = |out: &mut Vec<f32>, x: i32, y: i32, neighbours: &[(i32, i32, f32)]| {
        let i = (y * n + x) as usize;
        for &(dx, dy, r) in neighbours {
            let (nx, ny) = (x + dx, y + dy);
            if nx >= 0 && ny >= 0 && nx < n && ny < n {
                out[i] = out[i].min(out[(ny * n + nx) as usize] + r);
            }
        }
    };
    let before = [(-1, 0, rise), (0, -1, rise), (-1, -1, diagonal), (1, -1, diagonal)];
    let after = [(1, 0, rise), (0, 1, rise), (1, 1, diagonal), (-1, 1, diagonal)];
    for y in 0..n {
        for x in 0..n {
            step(&mut out, x, y, &before);
        }
    }
    for y in (0..n).rev() {
        for x in (0..n).rev() {
            step(&mut out, x, y, &after);
        }
    }
    out
}

fn lowest(values: &[f32], size: usize) -> Vec<f32> {
    if values.len() != size * size {
        return values.to_vec();
    }
    let n = size as i32;
    (0..size * size)
        .map(|i| {
            let (x, y) = ((i % size) as i32, (i / size) as i32);
            let mut low = values[i];
            for dy in -1..=1 {
                for dx in -1..=1 {
                    let (nx, ny) = (x + dx, y + dy);
                    if nx >= 0 && ny >= 0 && nx < n && ny < n {
                        low = low.min(values[(ny * n + nx) as usize]);
                    }
                }
            }
            low
        })
        .collect()
}

/// A box blur of `radius` cells over a `size`-square grid (edges clamped).
fn smooth(values: &[f32], size: usize, radius: i32) -> Vec<f32> {
    if values.len() != size * size {
        return values.to_vec();
    }
    let n = size as i32;
    let pass = |src: &[f32], dx: i32, dy: i32| -> Vec<f32> {
        (0..size * size)
            .map(|i| {
                let (x, y) = ((i % size) as i32, (i / size) as i32);
                let sum: f32 = (-radius..=radius)
                    .map(|k| {
                        let (sx, sy) = ((x + k * dx).clamp(0, n - 1), (y + k * dy).clamp(0, n - 1));
                        src[(sy * n + sx) as usize]
                    })
                    .sum();
                sum / (2 * radius + 1) as f32
            })
            .collect()
    };
    pass(&pass(values, 1, 0), 0, 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIZE: usize = 64;
    const SWELL: Swell = Swell { toward: Vec2::X, k: 0.1 };
    fn bake_one(b: ShelterBox, wind: Vec2) -> Vec<[f32; 2]> {
        // 128 m from the origin: 2 m cells, still water at 20 m
        bake(Vec2::ZERO, 128.0, SIZE, &[20.0; SIZE * SIZE], &[b], wind, None)
    }
    fn at(grid: &[[f32; 2]], x: f32, y: f32) -> [f32; 2] {
        grid[(y / 2.0) as usize * SIZE + (x / 2.0) as usize]
    }

    /// Land past the sea grid's edge shelters the water in it, as much as
    /// the far sea beside it says.
    #[test]
    fn land_past_the_grid_calms_the_sea_in_it() {
        use super::super::water_far::Far;
        // land all along, from 300 m up the swell of the grid's corner
        let up = |p: Vec2| if (-300.0..-100.0).contains(&p.x) { 30.0 } else { 0.0 };
        let mut far = Far::default();
        far.settle(&super::super::land_map::tests::land(up), SWELL.toward);
        let bake = |far: Option<&super::super::water_far::FarGrid>| {
            let heights = sample_ground(Vec2::ZERO, 512.0, |p| [up(p), 20.0]);
            bake_grid(Vec2::ZERO, 512.0, &heights, &[], Vec2::ZERO, SWELL, None, far)
        };
        let reach = |g: &[[f32; 8]], x: usize| g[64 * SEA_GRID + x][4];
        let (alone, with) = (bake(None), bake(far.grid().map(|g| &**g)));
        assert!(reach(&alone, 40) > 0.99, "past its margin it sees none: {}", reach(&alone, 40));
        assert!(reach(&with, 40) < 0.9, "{}", reach(&with, 40));
        // at its edge, the far sea's own
        let edge = far.sea(1e6).at(Vec2::new(2.0, 258.0))[1];
        assert!((reach(&with, 0) - edge).abs() < 0.02, "{} {edge}", reach(&with, 0));
        // and further down the swell the sea is open again
        assert!(reach(&with, 100) > 0.9, "{}", reach(&with, 100));
    }

    #[test]
    fn a_mesh_rock_does_not_hold_the_sea_over_its_whole_box() {
        // a rock's box 20 m across through the water, its top 0.3 m above it
        let rock = |mesh: bool| ShelterBox {
            center: Vec3::new(64.0, 64.0, 19.0),
            rotation: Quat::IDENTITY,
            half: Vec3::new(10.0, 10.0, 1.3),
            mesh,
        };
        let levels = vec![20.0; 128 * 128];
        let at = |grid: &[[f32; 2]], x: f32| grid[64 * 128 + x as usize];
        let as_box = bake(Vec2::ZERO, 128.0, 128, &levels, &[rock(false)], Vec2::ZERO, None);
        let as_mesh = bake(Vec2::ZERO, 128.0, 128, &levels, &[rock(true)], Vec2::ZERO, None);
        // a box prim crossing the water caps it under its top (a floor at
        // the water); a mesh's box does not
        assert!(at(&as_box, 58.0)[1] < 0.5);
        assert_eq!(at(&as_mesh, 58.0)[1], OPEN_CLEARANCE);
        // near the edge of its box (8 m off its centre) the mesh's water is
        // calmer than open water no more than it is round its core
        assert!(at(&as_mesh, 56.0)[0] > at(&as_box, 56.0)[0]);
    }

    /// A shore map (SIZE² cells of 2 m) with `f` per cell's centre.
    fn shore_map(f: impl Fn(f32, f32) -> ShoreCell) -> Vec<ShoreCell> {
        (0..SIZE * SIZE)
            .map(|i| f((i % SIZE) as f32 * 2.0 + 1.0, (i / SIZE) as f32 * 2.0 + 1.0))
            .collect()
    }
    const OPEN: ShoreCell = ShoreCell {
        inside: 0.0,
        top: NONE,
        under: 0.0,
        underside: NONE,
    };

    #[test]
    fn a_mesh_on_the_shore_map_shelters_where_it_really_stands() {
        // the rock's box is 20 m across, the rock itself 4 m round its
        // centre: seen from inside the cut under the water, its top 0.3 m up
        let rock = ShelterBox {
            center: Vec3::new(64.0, 64.0, 19.0),
            rotation: Quat::IDENTITY,
            half: Vec3::new(10.0, 10.0, 1.3),
            mesh: true,
        };
        let map = shore_map(|x, y| {
            if Vec2::new(x - 64.0, y - 64.0).length() < 2.0 {
                ShoreCell {
                    inside: 1.0,
                    top: 20.3,
                    ..OPEN
                }
            } else {
                OPEN
            }
        });
        let grid = bake(Vec2::ZERO, 128.0, SIZE, &[20.0; SIZE * SIZE], &[rock], Vec2::ZERO, Some(&map));
        // at the rock: the calmest, the sea held under its top
        let [calm, clearance] = at(&grid, 65.0, 65.0);
        assert!(
            (calm - CALMEST).abs() < 1e-5 && (clearance - 0.3).abs() < 1e-4,
            "{calm} {clearance}"
        );
        // 8 m off, inside its box but past the calm's reach: open water
        // (by its box's core the mesh calmed it)
        assert_eq!(at(&grid, 73.0, 65.0), [1.0, OPEN_CLEARANCE]);
        let by_box = bake_one(rock, Vec2::ZERO);
        assert!(at(&by_box, 69.0, 65.0)[0] < at(&grid, 69.0, 65.0)[0]);
    }

    #[test]
    fn a_mesh_deck_on_the_shore_map_caps_the_waves_and_a_hull_crosses_the_water() {
        let map = shore_map(|x, y| match (x, y) {
            // a deck 0.8 m over the water, over all of its cells
            (x, y) if (10.0..20.0).contains(&x) && (10.0..20.0).contains(&y) => ShoreCell {
                under: 1.0,
                underside: 20.8,
                ..OPEN
            },
            // a deck's edge over a corner of a cell only
            (x, y) if (30.0..32.0).contains(&x) && (30.0..32.0).contains(&y) => ShoreCell {
                under: 0.1,
                underside: 20.8,
                ..OPEN
            },
            // a hull's bottom 0.2 m under the water
            (x, y) if (40.0..42.0).contains(&x) && (40.0..42.0).contains(&y) => ShoreCell {
                under: 1.0,
                underside: 19.8,
                ..OPEN
            },
            // a mesh's top 0.5 m under the water, all of it under it: this
            // cell's water is higher than the lowest the map was cut under
            (x, y) if (50.0..52.0).contains(&x) && (50.0..52.0).contains(&y) => ShoreCell {
                inside: 1.0,
                top: 19.5,
                ..OPEN
            },
            _ => OPEN,
        });
        let grid = bake(Vec2::ZERO, 128.0, SIZE, &[20.0; SIZE * SIZE], &[], Vec2::ZERO, Some(&map));
        let [calm, clearance] = at(&grid, 15.0, 15.0);
        assert_eq!(calm, 1.0, "a deck does not calm the sea");
        assert!((clearance - 0.8).abs() < 1e-4, "{clearance}");
        assert_eq!(at(&grid, 31.0, 31.0), [1.0, OPEN_CLEARANCE], "a corner of underside holds nothing");
        assert_eq!(at(&grid, 41.0, 41.0), [CALMEST, 0.0], "a hull crosses the water");
        assert_eq!(at(&grid, 51.0, 51.0), [1.0, OPEN_CLEARANCE], "all under the water");
    }

    #[test]
    fn without_a_shore_map_the_boxes_stand_for_the_meshes() {
        let rock = ShelterBox {
            center: Vec3::new(64.0, 64.0, 19.0),
            rotation: Quat::IDENTITY,
            half: Vec3::new(10.0, 10.0, 1.3),
            mesh: true,
        };
        // a map of the wrong size is no map
        let short = vec![OPEN; 3];
        let levels = [20.0; SIZE * SIZE];
        assert_eq!(
            bake(Vec2::ZERO, 128.0, SIZE, &levels, &[rock], Vec2::ZERO, Some(&short)),
            bake(Vec2::ZERO, 128.0, SIZE, &levels, &[rock], Vec2::ZERO, None)
        );
        assert!(at(&bake_one(rock, Vec2::ZERO), 65.0, 65.0)[0] < 0.5, "its box's core calms the sea");
    }

    #[test]
    fn a_wall_calms_around_it_and_further_downwind_a_piling_nothing() {
        // a thin wall across the wind
        let wall = ShelterBox {
            center: Vec3::new(64.5, 64.5, 19.0),
            rotation: Quat::IDENTITY,
            half: Vec3::new(0.15, 3.0, 3.0),
            mesh: false,
        };
        let grid = bake_one(wall, Vec2::X);
        assert!((at(&grid, 64.5, 64.5)[0] - CALMEST).abs() < 1e-5, "{:?}", at(&grid, 64.5, 64.5));
        assert!(at(&grid, 72.5, 64.5)[0] < 0.9, "the lee, 8 m downwind: {:?}", at(&grid, 72.5, 64.5));
        assert_eq!(at(&grid, 56.5, 64.5)[0], 1.0, "8 m upwind is open");
        assert_eq!(at(&grid, 20.5, 20.5), [1.0, OPEN_CLEARANCE]);
        // a piling, or a buoy, stands in the waves: they pass round it
        let piling = ShelterBox {
            half: Vec3::new(0.15, 0.15, 3.0),
            ..wall
        };
        let grid = bake_one(piling, Vec2::X);
        assert_eq!(at(&grid, 64.5, 64.5), [1.0, OPEN_CLEARANCE], "a piling");
        assert_eq!(at(&grid, 72.5, 64.5), [1.0, OPEN_CLEARANCE], "nor its lee");
    }

    #[test]
    fn a_deck_caps_the_waves_under_it_without_calming_them() {
        let deck = ShelterBox {
            center: Vec3::new(64.0, 64.0, 20.9),
            rotation: Quat::IDENTITY,
            half: Vec3::new(6.0, 2.0, 0.1),
            mesh: false,
        };
        let grid = bake_one(deck, Vec2::ZERO);
        let [calm, clearance] = at(&grid, 61.0, 64.5);
        assert_eq!(calm, 1.0);
        assert!((clearance - 0.8).abs() < 1e-4, "{clearance}");
        assert_eq!(at(&grid, 64.5, 70.5)[1], OPEN_CLEARANCE, "beside the deck");
    }

    #[test]
    fn a_floor_at_the_water_holds_the_sea_under_it() {
        let floor = ShelterBox {
            center: Vec3::new(64.0, 64.0, 20.0),
            rotation: Quat::IDENTITY,
            half: Vec3::new(5.0, 5.0, 0.1),
            mesh: false,
        };
        let grid = bake_one(floor, Vec2::ZERO);
        let [_, clearance] = at(&grid, 64.5, 64.5);
        assert!(clearance <= 0.1 + 1e-5, "{clearance}");
    }

    #[test]
    fn what_lies_under_the_water_or_high_above_it_shelters_nothing() {
        for z in [10.0, 30.0] {
            let b = ShelterBox {
                center: Vec3::new(64.0, 64.0, z),
                rotation: Quat::IDENTITY,
                half: Vec3::splat(2.0),
                mesh: false,
            };
            assert!(bake_one(b, Vec2::X).iter().all(|c| *c == [1.0, OPEN_CLEARANCE]), "{z}");
        }
    }

    #[test]
    fn a_cliff_of_the_bed_or_unknown_ground_slopes_the_wave_depth() {
        // shallow (1 m) west of x 256, unknown ground (100 m under) east
        let ground_water = |p: Vec2| if p.x < 256.0 { [19.0, 20.0] } else { [-80.0, 20.0] };
        let grid = sea_grid(Vec2::ZERO, 512.0, ground_water, &[], Vec2::ZERO, SWELL);
        let row: Vec<f32> = (56..72).map(|x| grid[10 * SEA_GRID + x][0]).collect();
        assert!(row.windows(2).all(|w| w[1] >= w[0]), "monotonic: {row:?}");
        assert!(row.windows(2).all(|w| w[1] - w[0] < OPEN_DEPTH * 0.3), "no step: {row:?}");
        assert_eq!(grid[10 * SEA_GRID][0], 1.0);
        assert_eq!(grid[10 * SEA_GRID + 127][0], OPEN_DEPTH);
        assert_eq!([grid[0][1], grid[0][2]], [1.0, OPEN_CLEARANCE]);
        // land counts below 0, and a cell keeps its value as the grid moves
        let island = |p: Vec2| {
            if p.distance(Vec2::splat(300.0)) < 40.0 {
                [23.0, 20.0]
            } else {
                [10.0, 20.0]
            }
        };
        let a = sea_grid(Vec2::ZERO, 512.0, island, &[], Vec2::ZERO, SWELL);
        let b = sea_grid(Vec2::splat(64.0), 512.0, island, &[], Vec2::ZERO, SWELL);
        let at =
            |g: &[[f32; 8]], origin: f32, x: f32, y: f32| g[((y - origin) / 4.0) as usize * SEA_GRID + ((x - origin) / 4.0) as usize][0];
        assert!(at(&a, 0.0, 302.0, 302.0) < 0.0, "land: {}", at(&a, 0.0, 302.0, 302.0));
        assert_eq!(at(&a, 0.0, 338.0, 302.0), at(&b, 64.0, 338.0, 302.0), "stable as the grid moves");
    }

    #[test]
    fn the_swell_refracts_round_an_island_and_leaves_a_shadow() {
        // open water 20 m deep, an island at (256, 256) in a shallow shelf,
        // the swell going east (+x), its plane travel x from the origin
        let island = |p: Vec2| {
            let r = p.distance(Vec2::splat(256.0));
            let ground = if r < 30.0 { 22.0 } else { 20.0 - (r - 30.0).min(60.0) / 3.0 };
            [ground, 20.0]
        };
        let swell = Swell {
            toward: Vec2::new(0.8, 0.6),
            k: 0.08,
        };
        let g = sea_grid(Vec2::ZERO, 512.0, island, &[], Vec2::ZERO, swell);
        let cell = |x: f32, y: f32| g[(y / 4.0) as usize * SEA_GRID + (x / 4.0) as usize];
        // open water far from the island: the plane wave
        // (the travel is kept as its offset from that plane)
        let far = cell(50.0, 450.0);
        assert!(far[3].abs() < 2.0, "{}", far[3]);
        assert_eq!(far[4], 1.0, "no shadow in open water");
        // the shallows slow it: more travel than the plane on the way in
        let shelf = Vec2::splat(256.0) - swell.toward * 45.0;
        let s = cell(shelf.x, shelf.y);
        assert!(s[3] > 1.0, "the shallows lag behind the plane: {}", s[3]);
        // and behind the island, downwave, the swell is dimmed
        let lee = Vec2::splat(256.0) + swell.toward * 70.0;
        assert!(cell(lee.x, lee.y)[4] < 0.7, "shadow: {}", cell(lee.x, lee.y)[4]);
    }

    /// A long, narrow headland the swell would cross sooner than go round:
    /// the water behind it, joined to the sea round its end, has no leap
    /// from a cell to the next.
    #[test]
    fn the_water_behind_a_long_headland_has_no_leap() {
        let wall = |p: Vec2| (p.x - 256.0).abs() < 10.0 && p.y < 400.0;
        for (toward, sea) in [(Vec2::X, 19.5), (-Vec2::X, 19.5), (Vec2::X, 10.0)] {
            let ground = |p: Vec2| [if wall(p) { 23.0 } else { sea }, 20.0];
            let g = sea_grid(Vec2::ZERO, 512.0, ground, &[], Vec2::ZERO, Swell { toward, k: 0.1 });
            let at = |x: usize, y: usize| g[y * SEA_GRID + x][3];
            let mut worst = (0.0, 0, 0);
            for y in 0..SEA_GRID - 1 {
                // (the headland is cells 61 to 66; the shores either side,
                // where land's own travel is mixed in, left out)
                for x in (0..52).chain(75..SEA_GRID - 1) {
                    let step = (at(x + 1, y) - at(x, y)).abs().max((at(x, y + 1) - at(x, y)).abs());
                    if step > worst.0 {
                        worst = (step, x, y);
                    }
                }
            }
            assert!(worst.0 < 30.0, "{toward}, ground at {sea}: {worst:?}");
        }
    }

    /// A beach behind an island as long as the grid, which the swell reaches
    /// only across the island: it slows toward the beach as it would without
    /// the island, with no leap at the shore, and the crossing is taken out.
    #[test]
    fn a_beach_behind_a_long_island_keeps_its_swell_to_the_shore() {
        let beach = |p: Vec2| 10.0 + ((p.x - 380.0) / 12.0).max(0.0);
        let island = |p: Vec2| if (p.x - 40.0).abs() < 16.0 { 23.0 } else { beach(p) };
        let swell = Swell { toward: Vec2::X, k: 0.1 };
        let open = sea_grid(Vec2::ZERO, 512.0, |p| [beach(p), 20.0], &[], Vec2::ZERO, swell);
        let behind = sea_grid(Vec2::ZERO, 512.0, |p| [island(p), 20.0], &[], Vec2::ZERO, swell);
        let row = SEA_GRID / 2 * SEA_GRID;
        let shore = (40..SEA_GRID).find(|x| open[row + x][0] <= LAND).expect("a shore");
        for x in 40..shore {
            let step = |g: &[[f32; 8]]| g[row + x + 1][3] - g[row + x][3];
            let (a, b) = (step(&open), step(&behind));
            assert!((a - b).abs() < 1.0, "cell {x} of {shore}: {b} m, {a} without the island");
        }
        // (what is left is the depth's own delay, from the island on: less
        // than over the whole way from the grid's side)
        let (late, whole) = (behind[row + 40][3], open[row + 40][3]);
        assert!(late > 0.0 && late < whole, "{late} m, {whole} without the island");
        // the wind lengthens the waves a little: the next grid's are still
        // in step with this one's, for the fade from one to the other
        let k = swell.k * 0.96;
        let longer = sea_grid(Vec2::ZERO, 512.0, |p| [island(p), 20.0], &[], Vec2::ZERO, Swell { k, ..swell });
        for x in 20..shore {
            let apart = (longer[row + x][3] - behind[row + x][3]) * k;
            assert!(apart.abs() < 0.8, "cell {x} of {shore}: {apart} rad");
        }
    }

    /// A coast crossing the grid's edge: the swell's offsets there go on
    /// past the grid, over the sea beyond the land, and must not leap from a
    /// cell to the next (by 160 m on land: stripes, seen from the air).
    #[test]
    fn a_coast_at_the_grids_edge_leaves_no_stripes_past_it() {
        // in water 20 m deep: a headland 160 m across over each edge in turn,
        // an island on a corner, a coast that goes on well past the edge with
        // a pond on it, and islands that cut the grid in two
        let square = |p: Vec2, at: Vec2, half: f32| (p - at).abs().max_element() < half;
        let over = |at: Vec2| move |p: Vec2| square(p, at, 80.0);
        let coast = |p: Vec2| p.x > 200.0 && !square(p, Vec2::new(400.0, 512.0), 50.0);
        let across = |p: Vec2| (p.x + p.y - 512.0).abs() < 60.0;
        let along = |p: Vec2| (p.x - 256.0).abs() < 40.0;
        let lands: [Box<dyn Fn(Vec2) -> bool + Sync>; 8] = [
            Box::new(over(Vec2::new(256.0, 512.0))),
            Box::new(over(Vec2::new(512.0, 200.0))),
            Box::new(over(Vec2::new(300.0, 0.0))),
            Box::new(over(Vec2::new(0.0, 256.0))),
            Box::new(over(Vec2::splat(512.0))),
            Box::new(coast),
            Box::new(across),
            Box::new(along),
        ];
        let last = SEA_GRID - 1;
        for (at, land) in lands.iter().enumerate() {
            for toward in [Vec2::X, -Vec2::X, Vec2::Y, -Vec2::Y, Vec2::new(-0.6, 0.8), Vec2::new(0.8, 0.6)] {
                let ground = |p: Vec2| [if land(p) { 23.0 } else { -80.0 }, 20.0];
                let g = sea_grid(Vec2::ZERO, 512.0, ground, &[], Vec2::ZERO, Swell { toward, k: 0.1 });
                for side in 0..4 {
                    let cell = |j: usize| {
                        g[match side {
                            0 => j,
                            1 => last * SEA_GRID + j,
                            2 => j * SEA_GRID,
                            _ => j * SEA_GRID + last,
                        }]
                    };
                    for k in [3, 6] {
                        let step = (1..SEA_GRID).map(|j| (cell(j)[k] - cell(j - 1)[k]).abs()).fold(0.0, f32::max);
                        // (what is left is real, spread under the land: the
                        // swell comes late round a long island)
                        assert!(step < 20.0, "land {at}, {toward}, side {side}, value {k}: {step} m in a cell");
                    }
                }
            }
        }
        // nothing but land all round: the open sea's
        let g = sea_grid(Vec2::ZERO, 512.0, |_| [23.0, 20.0], &[], Vec2::ZERO, SWELL);
        assert_eq!([g[5][3], g[5][6]], [0.0, 0.0]);
    }

    #[test]
    fn a_lake_gets_no_swell_and_short_chop() {
        // a round lake 160 m across in open land
        let lake = |p: Vec2| {
            let r = p.distance(Vec2::splat(256.0));
            [if r < 80.0 { 16.0 } else { 22.0 }, 20.0]
        };
        let swell = Swell { toward: Vec2::X, k: 0.08 };
        let g = sea_grid(Vec2::ZERO, 512.0, lake, &[], Vec2::ZERO, swell);
        let middle = g[64 * SEA_GRID + 64];
        assert!(middle[4] < 0.15, "no ocean swell in a lake: {}", middle[4]);
        assert!(middle[5] > 0.05 && middle[5] < 0.5, "short chop: {}", middle[5]);
        // open sea all round: both whole
        let sea = sea_grid(Vec2::ZERO, 512.0, |_| [0.0, 20.0], &[], Vec2::ZERO, swell);
        assert_eq!([sea[64 * SEA_GRID + 64][4], sea[64 * SEA_GRID + 64][5]], [1.0, 1.0]);
    }

    /// The swell's ray label (its sets lie along it: water_sets) is the open
    /// sea's plane across its way where it comes in and far out; it bends
    /// with the rays round an island, the two arms pulled in toward each
    /// other in its lee, and jumps where they cross: a seam there some 50 m
    /// wide, the sets fading out over it, and none on either flank.
    #[test]
    fn the_ray_label_bends_round_an_island_and_marks_the_seam_in_its_lee() {
        let island = |p: Vec2| {
            let r = p.distance(Vec2::splat(256.0));
            let ground = if r < 30.0 { 22.0 } else { 20.0 - (r - 30.0).min(60.0) / 3.0 };
            [ground, 20.0]
        };
        let swell = Swell {
            toward: Vec2::new(0.8, 0.6),
            k: 0.08,
        };
        let g = sea_grid(Vec2::ZERO, 512.0, island, &[], Vec2::ZERO, swell);
        let across = Vec2::new(-0.6, 0.8);
        let at = |back: f32, side: f32| {
            let p = Vec2::splat(256.0) + swell.toward * back + across * side;
            g[(p.y / 4.0) as usize * SEA_GRID + (p.x / 4.0) as usize]
        };
        for side in (-100..=100).step_by(20).map(|s| s as f32) {
            let up = at(-60.0, side);
            assert!(up[6].abs() < 1.0 && up[7] < 0.01, "coming in, {side}: {up:?}");
        }
        let far = g[(450 / 4) * SEA_GRID + 50 / 4];
        assert!(far[6].abs() < 0.5 && far[7] < 0.01, "far out: {far:?}");
        for back in [40.0, 80.0] {
            assert!(at(back, -40.0)[6] < -10.0 && at(back, 40.0)[6] > 10.0, "the arms turn in: {back}");
            assert!(at(back, 0.0)[7] > 0.9, "the seam: {back}");
            for side in [-20.0, 20.0] {
                let seam = at(back, side)[7];
                assert!(seam > 0.1 && seam < 0.6, "fading out over it: {back} {side} {seam}");
            }
            assert!(at(back, -40.0)[7] < 0.05 && at(back, 40.0)[7] < 0.05, "none on the flanks: {back}");
        }
        // the seam whole as far as the lee goes, out where the grid fades to
        // the open sea (the jump goes on there: faded with it, the sets
        // stepped across it 200 m behind the island), the label back to the
        // open sea's by the grid's edge
        for back in [120.0, 160.0, 200.0, 230.0] {
            assert!(at(back, 0.0)[7] > 0.9, "the seam far behind: {back}");
        }
        for side in (-60..=60).step_by(10).map(|s| s as f32) {
            assert!(at(230.0, side)[6].abs() < 5.0, "by the edge, {side}: {:?}", at(230.0, side));
        }
        // and off the seam, never a step in the label from a cell of water
        // to the next (4 m: a twentieth of a set)
        let step = (0..SEA_GRID)
            .flat_map(|y| (1..SEA_GRID).map(move |x| y * SEA_GRID + x))
            .filter(|&i| g[i][0] > 0.5 && g[i - 1][0] > 0.5)
            .map(|i| (g[i][6] - g[i - 1][6]).abs() * (1.0 - g[i][7].max(g[i - 1][7])))
            .fold(0.0, f32::max);
        assert!(step < 5.0, "{step}");
    }

    #[test]
    fn the_calm_behind_an_island_tapers_and_is_gone_before_the_grid_ends() {
        // a square island 160 m across in deep water, the swell going east
        let island = |p: Vec2| {
            let inside = (48.0..208.0).contains(&p.x) && (176.0..336.0).contains(&p.y);
            [if inside { 23.0 } else { -80.0 }, 20.0]
        };
        let g = sea_grid(Vec2::ZERO, 512.0, island, &[], Vec2::ZERO, SWELL);
        let cell = |x: usize, y: usize| g[y * SEA_GRID + x];
        // calm water right behind it, the open sea's again well before the
        // grid's edge (a straight line of calm water was left there)
        assert!(cell(56, 64)[5] < 0.45, "behind it: {}", cell(56, 64)[5]);
        assert!(
            cell(120, 64)[4] > 0.9 && cell(120, 64)[5] > 0.95,
            "by the grid's edge: {:?}",
            cell(120, 64)
        );
        // narrower and narrower downwind, not a band as wide as the island
        let calm = |x: usize| (0..SEA_GRID).filter(|&y| cell(x, y)[5] < 0.8).count();
        let (near, far) = (calm(56), calm(84));
        assert!(far * 3 < near * 2, "calm cells across: {near} near it, {far} further off");
        // and no hard side to it: never a tenth of the sea from a cell to
        // the next
        let step = (56..120)
            .flat_map(|x| (1..SEA_GRID).map(move |y| (x, y)))
            .map(|(x, y)| (cell(x, y)[5] - cell(x, y - 1)[5]).abs())
            .fold(0.0, f32::max);
        assert!(step < 0.1, "{step}");
        // the sea in front of it and to its sides is the open one
        assert_eq!([cell(4, 64)[4], cell(4, 64)[5]], [1.0, 1.0]);
        assert_eq!([cell(40, 8)[4], cell(40, 8)[5]], [1.0, 1.0]);
    }

    #[test]
    fn no_calm_is_cut_at_the_grids_edge_and_a_lake_there_keeps_its_own() {
        // land as wide as a region, its lee shore 90 m from the grid's edge
        let land = |p: Vec2| {
            let inside = (166.0..422.0).contains(&p.x) && (128.0..384.0).contains(&p.y);
            [if inside { 23.0 } else { -80.0 }, 20.0]
        };
        let g = sea_grid(Vec2::ZERO, 512.0, land, &[], Vec2::ZERO, SWELL);
        let cell = |x: usize, y: usize| g[y * SEA_GRID + x];
        assert!(cell(107, 64)[5] < 0.5, "calm right behind it: {}", cell(107, 64)[5]);
        for y in 0..SEA_GRID {
            let at = cell(127, y);
            assert!(at[4] > 0.95 && at[5] > 0.95, "the edge at row {y}: {at:?}");
        }
        // a lake in the corner, land all round, stays a lake
        let lake = |p: Vec2| [if p.distance(Vec2::splat(452.0)) < 40.0 { 16.0 } else { 22.0 }, 20.0];
        let g = sea_grid(Vec2::ZERO, 512.0, lake, &[], Vec2::ZERO, SWELL);
        let at = g[113 * SEA_GRID + 113];
        assert!(at[4] < 0.15 && at[5] < 0.5, "the lake: {at:?}");
    }

    #[test]
    fn a_tilted_ramp_meets_the_water_where_it_dips() {
        // a 20 m plank sloping 2 m over its length, its middle at the water
        let ramp = ShelterBox {
            center: Vec3::new(64.0, 64.0, 20.0),
            rotation: Quat::from_rotation_y(0.1),
            half: Vec3::new(10.0, 1.0, 0.05),
            mesh: false,
        };
        let grid = bake_one(ramp, Vec2::ZERO);
        assert!(at(&grid, 59.0, 64.5)[1] > 0.2, "raised end: {:?}", at(&grid, 59.0, 64.5));
        assert!(at(&grid, 69.0, 64.5)[0] < 0.5, "dipped end crosses: {:?}", at(&grid, 69.0, 64.5));
    }

    #[test]
    fn the_clearance_rises_gently_away_from_a_deck() {
        let size = 9;
        let mut values = vec![OPEN_CLEARANCE; size * size];
        values[4 * size + 4] = 0.5;
        let out = ramp(&values, size, CLEARANCE_RISE);
        assert_eq!(out[4 * size + 4], 0.5, "the deck itself");
        assert!((out[4 * size + 5] - 1.5).abs() < 1e-5, "a cell beside it");
        assert!((out[4 * size + 7] - 3.5).abs() < 1e-5, "three cells away");
        assert_eq!(out[0], OPEN_CLEARANCE, "open water further off");
    }
}

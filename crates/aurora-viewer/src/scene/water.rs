// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/llenvironment.cpp, newview/llenvironment.h, newview/llvowater.cpp,
//   newview/llvowater.h
//     Copyright (C) 2010-2011, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Water surfaces: one quad per known region at that region's own water
//! height, plus "void" water at the agent region's height around them
//! (LLVOWater / LLVOVoidWater).

use crate::world::World;
use aurora_render::{DrawCmd, DrawRecord, MeshAlloc, Renderer, Vertex};
use glam::{Mat4, Vec2, Vec3};

/// Void water: region-sized cells within this many regions of the main
/// one, then four large slabs out to `VOID_EXTENT`, or as far as the
/// horizon of a curved planet (`void_reach`).
const VOID_CELLS: i32 = 4;
const VOID_EXTENT: f32 = 16384.0;
/// The farthest the void water reaches on a curved planet (m): the
/// horizon from ~3 km up on the Earth. Region coordinates in single
/// precision step by ~3 cm there, beyond the horizon.
const VOID_EXTENT_MAX: f32 = 262_144.0;
/// On a curved planet the slabs are grids whose lines run on from the
/// region cells' (every 256 m) and grow apart by this factor outwards. A
/// flat cell of side s strays from the drop's parabola by s² / 8R wherever
/// it lies, so the cells at the region block, as fine as its own, leave no
/// crack along it, and the far ones, about a fifth of their distance wide,
/// stray by under a pixel's angle.
const SLAB_GROWTH: f32 = 1.2;

/// How far the void water must reach from the main region's origin: to
/// the horizon seen from `eye` (with a margin) on a curved planet, rounded
/// up to a power of two so that the water is rebuilt only when the camera
/// climbs or descends a long way; `VOID_EXTENT` when flat.
pub fn void_reach(eye: Vec3, water: f32, radius: Option<f32>) -> f32 {
    let Some(radius) = radius else {
        return VOID_EXTENT;
    };
    let height = (eye.z - water).max(2.0);
    // the horizon plus the camera's distance from the origin, and a margin
    let reach = aurora_render::curvature::horizon_distance(height, radius) * 1.25 + eye.truncate().length();
    if !reach.is_finite() {
        return VOID_EXTENT_MAX;
    }
    ((reach.max(VOID_EXTENT) as u64).next_power_of_two() as f32).min(VOID_EXTENT_MAX)
}

struct Tile {
    origin: Vec3,
    size: Vec2,
    record: u32,
    patches: Vec<(u32, Vec3, Vec2)>,
    /// A slab's own graded grid (curved planet), in region metres.
    mesh: Option<MeshAlloc>,
}

/// The lines of the slabs' grids along one axis (curved planet): the region
/// block's, every 256 m from `lo` to `hi`, then further apart by
/// SLAB_GROWTH out to ±`reach`. All four slabs take theirs from this list,
/// so that their shared edges and the block's have the same vertices.
fn slab_lines(lo: f32, hi: f32, reach: f32) -> Vec<f32> {
    let outwards = |from: f32, sign: f32| {
        let mut lines = Vec::new();
        let (mut at, mut step) = (from, 256.0);
        while (reach - at * sign) > step * 0.5 {
            at += step * sign;
            lines.push(at);
            step *= SLAB_GROWTH;
        }
        // the last line on the edge
        match lines.last_mut() {
            Some(last) => *last = reach * sign,
            None => lines.push(reach * sign),
        }
        lines
    };
    let mut lines: Vec<f32> = outwards(lo, -1.0).into_iter().rev().collect();
    let cells = ((hi - lo) / 256.0).round() as i32;
    lines.extend((0..=cells).map(|i| lo + i as f32 * 256.0));
    lines.extend(outwards(hi, 1.0));
    lines
}

#[derive(Default)]
pub struct WaterGpu {
    quad: Option<MeshAlloc>,
    /// The slabs' graded grids on a curved planet (`slab_lines`).
    slabs: Vec<MeshAlloc>,
    /// How far the curling wave moves the surface past the waves' own reach
    /// (m, aurora_render::water_barrel), for what is in view.
    pub bulge: f32,
    /// Where the curling waves keep the waves' grids fine.
    pub fine: Fine,
    /// How far the void water reaches now (`void_reach`).
    reach: f32,
    /// The patches' grids by level (`lod_level`): a whole patch's for the
    /// levels from `WHOLE_FROM` up, and each of its 16 m squares' for the
    /// finest up to `WHOLE_FROM` (16 a level), whose whole grid would pass
    /// 16-bit indices.
    lod: Vec<Option<MeshAlloc>>,
    lod_sub: Vec<Option<MeshAlloc>>,
    tiles: Vec<Tile>,
    records: Vec<u32>,
    key: u64,
    /// The agent region's water height (LLEnvironment::getWaterHeight),
    /// the plane the blended faces are drawn before or after the water by.
    pub height: Option<f32>,
    /// The void water's height when it is not the agent region's: the
    /// area's sea level while the far terrain is drawn (`FarTerrain::sea`),
    /// so that a region with a lake or a dam of its own neither floods nor
    /// drains the land around. None: the agent region's, as LLVOVoidWater.
    pub void_height: Option<f32>,
    /// The connected regions' water (min x, min y, max x, max y), as last
    /// built: past it lies the void water.
    area: Option<[f32; 4]>,
}

impl WaterGpu {
    /// Where the void water lies at its own height, and that height, for
    /// the shading of what is seen under it (`FrameParams::void_water`);
    /// None while it is the agent region's.
    pub fn void_water(&self) -> Option<([f32; 4], f32)> {
        self.area.zip(self.void_height)
    }

    pub fn clear(&mut self, renderer: &mut Renderer) {
        for r in self.records.drain(..) {
            renderer.records.free(r);
        }
        for mesh in self.quad.take().into_iter().chain(self.slabs.drain(..)) {
            renderer.free_mesh(mesh);
        }
        for grid in self.lod.drain(..).chain(self.lod_sub.drain(..)).flatten() {
            renderer.free_mesh(grid);
        }
        self.tiles.clear();
        self.key = 0;
    }

    /// Rebuild the water records when regions, sizes or heights change, or
    /// the void water must reach further (`radius`: planet curvature's, m).
    /// `waves`: enhanced water draws its waves' shape (`draws`' quality).
    pub fn sync(&mut self, renderer: &mut Renderer, world: &World, eye: Vec3, radius: Option<f32>, waves: bool) {
        // the waves' grids, made the first time they are drawn: some 9 MB of
        // meshes nothing draws with them off (every patch one quad)
        if waves && self.lod.is_empty() {
            self.lod = (WHOLE_FROM..=LOD_TOP).map(|level| lod_mesh(renderer, level, None)).collect();
            self.lod_sub = (0..=SQUARES_TO)
                .flat_map(|level| (0..16).map(move |sub| (level, sub)))
                .map(|(level, sub)| lod_mesh(renderer, level, Some(sub)))
                .collect();
        }
        let curved = radius.is_some();
        let mut reach = void_reach(eye, self.void_height.unwrap_or(world.main_water_height()), radius);
        // kept until it is four times what is needed: a camera at the height
        // of a threshold does not rebuild the water at each crossing
        if curved && reach < self.reach && reach * 4.0 > self.reach {
            reach = self.reach;
        }
        let Some(main) = world.main_region else {
            self.height = None;
            return;
        };
        // (offset, size, height) of every region with known water
        let mut regions: Vec<(Vec3, (u32, u32), f32)> = Vec::new();
        for (h, r) in &world.regions {
            let (Some(info), Some(offset)) = (r.info.as_ref(), world.region_offset(*h)) else {
                continue;
            };
            regions.push((offset, (info.size_x.max(256), info.size_y.max(256)), info.water_height));
        }
        regions.sort_by(|a, b| a.0.x.total_cmp(&b.0.x).then(a.0.y.total_cmp(&b.0.y)));
        let main_height = world.main_water_height();
        let void_height = self.void_height.unwrap_or(main_height);
        self.height = Some(main_height);
        let mut key = main ^ 0x5157_4154_4552;
        for (o, s, hgt) in &regions {
            key = key.rotate_left(7).wrapping_mul(0x100_0000_01B3)
                ^ (o.x.to_bits() as u64)
                ^ ((o.y.to_bits() as u64) << 32)
                ^ ((s.0 as u64) << 16)
                ^ (hgt.to_bits() as u64).rotate_left(40);
        }
        key ^= (main_height.to_bits() as u64) << 3;
        key ^= (void_height.to_bits() as u64).rotate_left(47);
        key ^= (reach.to_bits() as u64).rotate_left(23) ^ u64::from(curved) << 61;
        if key == self.key && self.quad.is_some() {
            return;
        }
        for r in self.records.drain(..) {
            renderer.records.free(r);
        }
        for slab in self.slabs.drain(..) {
            renderer.free_mesh(slab);
        }
        if self.quad.is_none() {
            self.quad = mesh(renderer, 1);
        }
        if self.quad.is_none() {
            return;
        }
        self.key = key;
        self.reach = reach;
        self.area = regions.iter().fold(None, |area: Option<[f32; 4]>, (o, s, _)| {
            let [x0, y0, x1, y1] = area.unwrap_or([f32::MAX, f32::MAX, f32::MIN, f32::MIN]);
            Some([x0.min(o.x), y0.min(o.y), x1.max(o.x + s.0 as f32), y1.max(o.y + s.1 as f32)])
        });
        self.tiles.clear();
        let mut add = |renderer: &mut Renderer, x: f32, y: f32, w: f32, h: f32, z: f32| {
            let mut allocate = |x: f32, y: f32, w: f32, h: f32| {
                let model = Mat4::from_translation(Vec3::new(x, y, z)) * Mat4::from_scale(Vec3::new(w, h, 1.0));
                let record = renderer.records.alloc(DrawRecord {
                    model: model.to_cols_array_2d(),
                    ..Default::default()
                });
                self.records.push(record);
                record
            };
            let record = allocate(x, y, w, h);
            let mut patches = Vec::new();
            if w.max(h) > 64.0 && w.max(h) <= 2048.0 {
                let nx = (w / 64.0).ceil() as u32;
                let ny = (h / 64.0).ceil() as u32;
                let size = Vec2::new(w / nx as f32, h / ny as f32);
                for j in 0..ny {
                    for i in 0..nx {
                        let origin = Vec3::new(x + i as f32 * size.x, y + j as f32 * size.y, z);
                        patches.push((allocate(origin.x, origin.y, size.x, size.y), origin, size));
                    }
                }
            }
            self.tiles.push(Tile {
                origin: Vec3::new(x, y, z),
                size: Vec2::new(w, h),
                record,
                patches,
                mesh: None,
            });
        };
        for (o, s, hgt) in &regions {
            add(renderer, o.x, o.y, s.0 as f32, s.1 as f32, *hgt);
        }
        // void water cells not covered by a region
        let covered = |x: f32, y: f32| {
            regions
                .iter()
                .any(|(o, s, _)| x >= o.x && x < o.x + s.0 as f32 && y >= o.y && y < o.y + s.1 as f32)
        };
        for j in -VOID_CELLS..=VOID_CELLS {
            for i in -VOID_CELLS..=VOID_CELLS {
                let (x, y) = (i as f32 * 256.0, j as f32 * 256.0);
                if !covered(x + 128.0, y + 128.0) {
                    add(renderer, x, y, 256.0, 256.0, void_height);
                }
            }
        }
        let lo = -VOID_CELLS as f32 * 256.0;
        let hi = (VOID_CELLS + 1) as f32 * 256.0;
        let e = reach;
        // (x, y, width, height): north, south, west, east
        let slabs = [
            (-e, hi, 2.0 * e, e - hi),
            (-e, -e, 2.0 * e, e + lo),
            (-e, lo, e + lo, hi - lo),
            (hi, lo, e - hi, hi - lo),
        ];
        if !curved {
            for (x, y, w, h) in slabs {
                add(renderer, x, y, w, h, void_height);
            }
            return;
        }
        // A curved planet bends them at their vertices: graded grids on
        // shared lines, in region metres (a record placing them at the
        // water's height only)
        let lines = slab_lines(lo, hi, e);
        for (x, y, w, h) in slabs {
            let within = |a: f32, b: f32| {
                lines
                    .iter()
                    .copied()
                    .filter(|&l| l >= a - 0.5 && l <= b + 0.5)
                    .collect::<Vec<f32>>()
            };
            let Some(slab) = grid_mesh(renderer, &within(x, x + w), &within(y, y + h)) else {
                continue;
            };
            let record = renderer.records.alloc(DrawRecord {
                model: Mat4::from_translation(Vec3::new(0.0, 0.0, void_height)).to_cols_array_2d(),
                ..Default::default()
            });
            self.records.push(record);
            self.tiles.push(Tile {
                origin: Vec3::new(x, y, void_height),
                size: Vec2::new(w, h),
                record,
                patches: Vec::new(),
                mesh: Some(slab),
            });
            self.slabs.push(slab);
        }
    }

    /// `radius`: planet curvature's (m), None when flat. `quality`: the
    /// waves' (None: no waves, every patch one quad).
    ///
    /// The waves' shape is drawn on a ring of detail round the camera: each
    /// 64 m patch, or each 16 m square of the nearest patches, takes the
    /// grid its nearest point needs (`lod_level`: its cells growing with the
    /// distance), and env.wgsl's `water_lod_morph` slides each vertex onto
    /// the coarser grid as its own distance grows. A vertex's place depends
    /// on where it is in the world and how far from the camera, never on the
    /// patch it belongs to: neighbouring patches of different grids meet
    /// without a crack, and nothing swims as the camera moves. (Patches by
    /// distance bands, 24, 160 and 320 m, drew the 2 to 4 m chop of a lake
    /// flat past 24 m and the waves' shape ended at a line some 300 m out.)
    pub fn draws(&self, view: &super::CullView, quality: Option<u8>, radius: Option<f32>) -> impl Iterator<Item = DrawCmd> + '_ {
        let view = *view;
        let curvature = aurora_render::curvature::Curvature::new(view.eye, radius);
        let quality = quality.filter(|_| !self.lod.is_empty() && self.lod_sub.len() == 16 * (SQUARES_TO as usize + 1));
        let reach = quality.map_or(0.0, lod_reach);
        let quad = self.quad;
        let cmd = |a: MeshAlloc, record: u32| DrawCmd {
            index_count: a.index_count,
            first_index: a.index_offset,
            base_vertex: a.vertex_offset as i32,
            record,
            bounds: [0.0; 4],
        };
        let bulge = self.bulge.max(0.0);
        self.tiles.iter().flat_map(move |tile| {
            let own = tile.mesh;
            let subdivide = quality.is_some() && !tile.patches.is_empty() && nearest(view.eye, tile.origin, tile.size) < reach;
            std::iter::once((tile.record, tile.origin, tile.size))
                .chain(tile.patches.iter().copied())
                .enumerate()
                .flat_map(move |(i, (record, origin, size))| {
                    let mut picks: [Option<MeshAlloc>; 16] = [None; 16];
                    let center = origin + size.extend(0.0) * 0.5;
                    // drawn lower than it lies by up to the drop at its
                    // farthest corner (the frustum test is flat)
                    let far = (view.eye.truncate() - center.truncate()).abs() + size * 0.5;
                    let sag = curvature.drop_at(view.eye.truncate() + far);
                    let drawn = (i == 0) != subdivide
                        && view.sphere_visible(center - Vec3::Z * sag * 0.5, size.length() * 0.5 + 0.7 + bulge + sag * 0.5);
                    if drawn {
                        picks[0] = own.or(quad);
                    }
                    // the waves' grids: a patch of the regions' 64 m lattice
                    // (a region's, or a void cell's)
                    if drawn
                        && let (None, Some(q)) = (own, quality)
                        && (size - Vec2::splat(PATCH)).abs().max_element() < 0.01
                    {
                        let level = |origin: Vec3, size: Vec2| lod_level(self.fine.distance(view.eye, origin, size, q), q);
                        match level(origin, size) {
                            None => {}
                            Some(l) if l >= WHOLE_FROM && Some(l) == lod_level(nearest(view.eye, origin, size), q) => {
                                picks[0] = self.lod[(l - WHOLE_FROM) as usize]
                            }
                            // the nearest patches, and those a curling wave
                            // stands on, by their 16 m squares, each at its
                            // own nearest point's level
                            Some(_) => {
                                for (sub, pick) in picks.iter_mut().enumerate() {
                                    let square = origin + (Vec2::new((sub % 4) as f32, (sub / 4) as f32) * PATCH / 4.0).extend(0.0);
                                    let l = level(square, Vec2::splat(PATCH / 4.0)).map_or(SQUARES_TO, |l| l.min(SQUARES_TO));
                                    *pick = self.lod_sub[(l as usize) * 16 + sub];
                                }
                            }
                        }
                    }
                    picks.into_iter().flatten().map(move |a| cmd(a, record))
                })
        })
    }
}

/// The side of the water's patches (m): a quarter of a region, on the
/// lattice every region and void cell lies on.
const PATCH: f32 = 64.0;
/// The finest cells of the waves' grids (m): level `l`'s are `LOD_C0 · 2^l`
/// (`lod_cell`), from 12.5 cm to 32 m at `LOD_TOP`, every one dividing the
/// coarser ones and the patch.
const LOD_C0: f32 = 0.125;
const LOD_TOP: u32 = 8;
/// The levels from which a patch takes one grid; under it, its 16 m squares
/// take theirs (a whole patch at 12.5 cm would pass 16-bit indices).
const WHOLE_FROM: u32 = 2;
/// The coarsest level the 16 m squares have (4 m cells).
const SQUARES_TO: u32 = 5;
/// What marks the waves' grids' vertices for env.wgsl (`uv.y`): this plus
/// the grid's cells across its patch.
const LOD_MARK: f32 = 1000.0;

/// Level `level`'s cells (m).
fn lod_cell(level: u32) -> f32 {
    LOD_C0 * (1u32 << level) as f32
}

/// The waves' grids at `quality` (0 low to 3 ultra): the finest level they
/// take, and how many cells away from the camera a level's cell holds
/// (level `l` out to `k · lod_cell(l)`, the cells growing with the
/// distance: about the same size on the screen). Same as env.wgsl
/// `water_lod_params`.
pub(super) fn lod_params(quality: u8) -> (u32, f32) {
    match quality.min(3) {
        0 => (2, 32.0),
        1 => (1, 48.0),
        2 => (0, 64.0),
        _ => (0, 96.0),
    }
}

/// How far from the camera the waves reach (m) at `quality`: common.wgsl
/// `water_fx_wave` (and the mesh's `water_fx_wave_mesh`) flattens them over
/// the last 14 % of it, by the same 3D
/// distance, so a patch past it is one flat quad and the grids meeting it
/// are flat along their shared edge. (The far water keeps the swell in its
/// normals.) Half as far at low quality: past it a whole region's water is
/// one quad, a few draws where the 64 m patches out to a kilometre were
/// some five hundred, more than the rest of the scene.
fn wave_reach(quality: u8) -> f32 {
    if quality == 0 { 500.0 } else { 1000.0 }
}

/// How far from the camera the waves' grids reach (m) at `quality`: past
/// it a patch is one quad.
fn lod_reach(quality: u8) -> f32 {
    let (_, k) = lod_params(quality);
    (k * lod_cell(LOD_TOP)).min(wave_reach(quality))
}

/// The level of the grid a point `distance` m from the camera needs at
/// `quality`: the finest of those whose reach (`k · lod_cell`) is past it,
/// None past them all or past the waves' (`wave_reach`).
pub(super) fn lod_level(distance: f32, quality: u8) -> Option<u32> {
    let (finest, k) = lod_params(quality);
    if distance >= lod_reach(quality) {
        return None;
    }
    (finest..=LOD_TOP).find(|&level| distance < k * lod_cell(level))
}

/// Where the curling waves keep the waves' grids fine, however far from the
/// camera: env.wgsl `water_lod_distance`, for whole squares of water.
#[derive(Debug, Clone, Default)]
pub struct Fine(Vec<FineCrest>);

#[derive(Debug, Clone)]
struct FineCrest {
    /// The way it goes, and where the box it keeps fine lies along it and
    /// along its crest (m).
    way: Vec2,
    from: Vec2,
    to: Vec2,
    /// Its least height, and its greatest share of the eased distance.
    height: f32,
    on: f32,
}

impl Fine {
    pub fn of(curls: &aurora_render::water_barrel::Curls) -> Self {
        let crests = curls.crests.iter().zip(&curls.nodes).take(curls.count());
        Self(
            crests
                .filter_map(|([[x, y, ahead, along], [spacing, top, ..]], nodes)| {
                    // (between two nodes it is between them: their bounds)
                    let least = |k: usize| nodes.iter().map(|n| n[k]).fold(f32::MAX, f32::min);
                    let most = |k: usize| nodes.iter().map(|n| n[k]).fold(f32::MIN, f32::max);
                    // (the patches are chosen before the waves go on a
                    // frame, `App`: a little more than they need, so that no
                    // crack opens as they move)
                    let on = (2.0 * most(3) + 0.15).min(1.0);
                    if most(3) <= 0.0 || most(2) <= 0.9 || least(2) >= 5.25 {
                        return None;
                    }
                    let round = 12.0 + 2.5 * top + 2.0;
                    let length = spacing * (nodes.len() - 1) as f32;
                    Some(FineCrest {
                        way: Vec2::new(*x, *y),
                        from: Vec2::new(ahead + least(0) - round, along - 0.1),
                        to: Vec2::new(ahead + most(0) + round, along + length + 0.1),
                        height: 0.95 * least(1),
                        on,
                    })
                })
                .collect(),
        )
    }

    /// The least distance any point of the square at `origin` counts as for
    /// its grid at `quality`.
    fn distance(&self, eye: Vec3, origin: Vec3, size: Vec2, quality: u8) -> f32 {
        let far = nearest(eye, origin, size);
        let (_, k) = lod_params(quality);
        let cell = k * 0.25 * [2.0, 1.5, 1.0, 1.0][quality.min(3) as usize];
        let middle = origin.truncate() + size * 0.5;
        let near = |c: &&FineCrest| {
            let at = Vec2::new(middle.dot(c.way), middle.dot(c.way.perp()));
            let half = 0.5 * Vec2::new(size.dot(c.way.abs()), size.dot(c.way.perp().abs()));
            (at + half).cmpge(c.from).all() && (at - half).cmple(c.to).all()
        };
        (self.0.iter().filter(near))
            .map(|c| far + (far.min(cell * c.height.max(1.19)) - far) * c.on)
            .fold(far, f32::min)
    }
}

/// The distance from `eye` to the nearest point of the square at `origin`
/// (its height the water's) `size` across.
fn nearest(eye: Vec3, origin: Vec3, size: Vec2) -> f32 {
    let near = (eye.truncate() - origin.truncate()).clamp(Vec2::ZERO, size) + origin.truncate();
    eye.distance(near.extend(origin.z))
}

/// Where env.wgsl's `water_lod_morph` puts a grid vertex of level `level`
/// at `p` (region metres, on its level's lattice), `distance` what a point
/// counts as far from the camera (`water_lod_distance`), at `quality`: slid onto each coarser level's lattice as its
/// distance passes three quarters of that level's reach, all the way by
/// its reach (the distance from which `lod_level` gives patches that
/// coarser grid). For the tests.
#[cfg(test)]
fn lod_morph(p: Vec2, level: u32, quality: u8, distance: impl Fn(Vec2) -> f32) -> Vec2 {
    let (_, k) = lod_params(quality);
    let mut q = p;
    for l in level..=LOD_TOP {
        let c = lod_cell(l);
        let top = k * c;
        let d = distance(q);
        let t = ((d - 0.75 * top) / (0.25 * top)).clamp(0.0, 1.0);
        let m = t * t * (3.0 - 2.0 * t);
        if m <= 0.0 {
            break;
        }
        // (the odd lines of this lattice onto the even ones: the coarser's)
        let index = (q / c).round();
        let odd = index - (index / 2.0).floor() * 2.0;
        q -= odd * c * m;
    }
    q
}

/// A waves' grid of level `level` over a whole patch, or over its 16 m
/// square `sub` (0 to 15, row by row): unit coordinates across the patch,
/// marked for env.wgsl (`LOD_MARK` plus its cells across the patch).
fn lod_mesh(renderer: &mut Renderer, level: u32, sub: Option<usize>) -> Option<MeshAlloc> {
    let cells = (PATCH / lod_cell(level)).round() as usize;
    let (n, from, span) = match sub {
        Some(s) => (cells / 4, Vec2::new((s % 4) as f32, (s / 4) as f32) * 0.25, 0.25),
        None => (cells, Vec2::ZERO, 1.0),
    };
    let mark = LOD_MARK + cells as f32;
    let mut vertices = Vec::with_capacity((n + 1) * (n + 1));
    for y in 0..=n {
        for x in 0..=n {
            let u = from + Vec2::new(x as f32, y as f32) * (span / n as f32);
            vertices.push(Vertex::new([u.x, u.y, 0.0], [0.0, 0.0, 1.0], [u.x, mark]));
        }
    }
    let mut indices = Vec::with_capacity(n * n * 6);
    for y in 0..n {
        for x in 0..n {
            let i = (y * (n + 1) + x) as u16;
            let j = i + (n + 1) as u16;
            indices.extend_from_slice(&[i, i + 1, j + 1, i, j + 1, j]);
        }
    }
    renderer.upload_mesh(&vertices, &indices)
}

/// A grid on these lines (region metres), at z 0.
fn grid_mesh(renderer: &mut Renderer, xs: &[f32], ys: &[f32]) -> Option<MeshAlloc> {
    let (nx, ny) = (xs.len(), ys.len());
    if nx < 2 || ny < 2 || nx * ny > u16::MAX as usize {
        return None;
    }
    let mut vertices = Vec::with_capacity(nx * ny);
    for &y in ys {
        for &x in xs {
            vertices.push(Vertex::new([x, y, 0.0], [0.0, 0.0, 1.0], [x / 256.0, y / 256.0]));
        }
    }
    let mut indices = Vec::with_capacity((nx - 1) * (ny - 1) * 6);
    for row in 0..ny - 1 {
        for col in 0..nx - 1 {
            let i = (row * nx + col) as u16;
            let j = i + nx as u16;
            indices.extend_from_slice(&[i, i + 1, j + 1, i, j + 1, j]);
        }
    }
    renderer.upload_mesh(&vertices, &indices)
}

/// A unit grid `n` cells a side.
fn mesh(renderer: &mut Renderer, n: usize) -> Option<MeshAlloc> {
    let mut vertices = Vec::with_capacity((n + 1) * (n + 1));
    for y in 0..=n {
        for x in 0..=n {
            let u = x as f32 / n as f32;
            let v = y as f32 / n as f32;
            vertices.push(Vertex::new([u, v, 0.0], [0.0, 0.0, 1.0], [u, v]));
        }
    }
    let mut indices = Vec::with_capacity(n * n * 6);
    for y in 0..n {
        for x in 0..n {
            let i = (y * (n + 1) + x) as u16;
            let j = i + (n + 1) as u16;
            indices.extend_from_slice(&[i, i + 1, j + 1, i, j + 1, j]);
        }
    }
    renderer.upload_mesh(&vertices, &indices)
}

#[cfg(test)]
mod tests {
    use super::*;
    use aurora_render::water_barrel::Curls;

    const EARTH: Option<f32> = Some(aurora_render::curvature::EARTH_RADIUS);

    /// The finest grid by the camera, each level out to its reach, coarser
    /// with the distance, none past the waves' reach (a flat quad).
    #[test]
    fn the_waves_grids_coarsen_with_the_distance() {
        assert_eq!(lod_level(0.0, 2), Some(0));
        assert_eq!(lod_level(7.9, 2), Some(0));
        assert_eq!(lod_level(8.1, 2), Some(1));
        assert_eq!(lod_level(999.0, 2), Some(7));
        assert_eq!(lod_level(1000.0, 2), None, "past the waves' reach");
        assert_eq!(lod_level(0.0, 0), Some(2), "low quality's finest");
        for q in 0..4 {
            let mut last = 0;
            for d in 0..3000 {
                if let Some(level) = lod_level(d as f32, q) {
                    assert!(level >= last, "{q}: {d} m");
                    last = level;
                }
            }
            assert_eq!(lod_reach(q), wave_reach(q), "{q}");
        }
        // a whole patch's grid stays within 16-bit indices; a square's too
        assert!((PATCH / lod_cell(WHOLE_FROM) + 1.0).powi(2) < u16::MAX as f32);
        assert!((PATCH / 4.0 / lod_cell(0) + 1.0).powi(2) < u16::MAX as f32);
    }

    /// env.wgsl `water_lod_distance`.
    fn counts_as(p: Vec2, z: f32, eye: Vec3, quality: u8, curls: &Curls) -> f32 {
        let smooth = |a: f32, b: f32, v: f32| {
            let t = ((v - a) / (b - a)).clamp(0.0, 1.0);
            t * t * (3.0 - 2.0 * t)
        };
        let far = eye.distance(p.extend(z));
        let cell = lod_params(quality).1 * 0.25 * [2.0, 1.5, 1.0, 1.0][quality as usize];
        let mut d = far;
        for c in 0..curls.count() {
            let ([x, y, ahead, along], [spacing, ..]) = (curls.crests[c][0], curls.crests[c][1]);
            let way = Vec2::new(x, y);
            let at = Vec2::new(p.dot(way) - ahead, p.dot(way.perp()) - along);
            let f = at.y / spacing;
            if f <= 0.0 || f >= 23.0 {
                continue;
            }
            let i = (f + 0.5).floor();
            let s = f - i;
            let i = i as usize;
            let parts = [
                (i.saturating_sub(1), 0.5 * (0.5 - s) * (0.5 - s)),
                (i, 0.75 - s * s),
                ((i + 1).min(23), 0.5 * (0.5 + s) * (0.5 + s)),
            ];
            let node: [f32; 4] = std::array::from_fn(|k| parts.iter().map(|&(i, w)| curls.nodes[c][i][k] * w).sum());
            let on = (2.0 * node[3]).min(1.0)
                * smooth(1.0, 2.0, node[2])
                * (1.0 - smooth(4.2, 5.2, node[2]))
                * (1.0 - smooth(0.0, 12.0, (at.x - node[0]).abs() - 2.5 * node[1]));
            d = d.min(far + (far.min(cell * node[1].max(1.25)) - far) * on);
        }
        d
    }

    /// The vertices of the edge x = `x` of the patch at `origin` (64 m, on
    /// water at `z`) as `WaterGpu::draws` draws it from `eye` at `quality`
    /// (its whole grid, its 16 m squares' or one quad) and env.wgsl morphs
    /// them.
    fn drawn_edge(origin: Vec2, x: f32, z: f32, eye: Vec3, quality: u8, curls: &Curls) -> Vec<Vec2> {
        let fine = Fine::of(curls);
        let level_of = |origin: Vec2, size: f32| lod_level(fine.distance(eye, origin.extend(z), Vec2::splat(size), quality), quality);
        let column = if (x - origin.x).abs() < 1.0 { 0 } else { 3 };
        let mut out = Vec::new();
        let mut along = |from: f32, length: f32, level: Option<u32>| {
            let Some(level) = level else {
                out.extend([Vec2::new(x, from), Vec2::new(x, from + length)]);
                return;
            };
            let c = lod_cell(level);
            for i in 0..=(length / c).round() as usize {
                out.push(lod_morph(Vec2::new(x, from + i as f32 * c), level, quality, |p| {
                    counts_as(p, z, eye, quality, curls)
                }));
            }
        };
        let alone = lod_level(nearest(eye, origin.extend(z), Vec2::splat(PATCH)), quality);
        match level_of(origin, PATCH) {
            Some(level) if level < WHOLE_FROM || Some(level) != alone => {
                for row in 0..4 {
                    let square = origin + Vec2::new(column as f32, row as f32) * 16.0;
                    let level = level_of(square, 16.0).map_or(SQUARES_TO, |l| l.min(SQUARES_TO));
                    along(square.y, 16.0, Some(level));
                }
            }
            level => along(origin.y, PATCH, level),
        }
        out
    }

    /// Two patches side by side, each drawn at the level its own nearest
    /// point needs and morphed by where its vertices are: every vertex of
    /// their shared edge on one side lands on a vertex on the other,
    /// wherever the camera is, so no crack opens between grids of different
    /// levels (and as the camera moves, a vertex only slides).
    #[test]
    fn neighbouring_patches_meet_without_a_crack() {
        let mut seed = 0x2545_f491_u32;
        let mut next = || {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            seed as f32 / u32::MAX as f32
        };
        let (z, a, b) = (20.0, Vec2::new(0.0, 0.0), Vec2::new(64.0, 0.0));
        for round in 0..400 {
            let eye = Vec3::new(-300.0 + 700.0 * next(), -300.0 + 700.0 * next(), z + 0.5 + 250.0 * next() * next());
            // (from the hundredth on, a curling wave somewhere over them)
            let mut curls = Curls::default();
            if round >= 100 {
                let way = Vec2::from_angle(std::f32::consts::TAU * next());
                let middle = Vec2::new(40.0 + 48.0 * next(), 64.0 * next());
                let (height, stage, share) = (0.4 + 4.0 * next(), 1.0 + 3.8 * next(), next());
                curls.crests[0] = [
                    [way.x, way.y, middle.dot(way), middle.dot(way.perp()) - 30.0],
                    [2.6, height, -60.0, 60.0],
                ];
                curls.nodes[0] = std::array::from_fn(|i| [(i as f32 * 0.4).sin() * 5.0, height, stage + 0.02 * i as f32, share]);
            }
            for quality in 0..4 {
                let left = drawn_edge(a, 64.0, z, eye, quality, &curls);
                let right = drawn_edge(b, 64.0, z, eye, quality, &curls);
                for (from, to) in [(&left, &right), (&right, &left)] {
                    for p in from {
                        assert!(
                            to.iter().any(|q| q.distance(*p) < 1e-3),
                            "{p} has no match across the edge (eye {eye}, quality {quality})"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn the_slabs_lines_follow_the_cells_then_grow_out_to_the_edge() {
        let (lo, hi) = (-1024.0, 1280.0);
        for reach in [VOID_EXTENT, 131_072.0, VOID_EXTENT_MAX] {
            let lines = slab_lines(lo, hi, reach);
            assert_eq!((lines[0], *lines.last().unwrap()), (-reach, reach));
            assert!(lines.windows(2).all(|w| w[1] > w[0]), "{lines:?}");
            // every cell line of the block, then 256 m on both sides
            for i in 0..=9 {
                assert!(lines.contains(&(lo + i as f32 * 256.0)));
            }
            assert!(lines.contains(&(hi + 256.0)) && lines.contains(&(lo - 256.0)));
            // a cell is at most about a fifth of its distance from the main region
            // wide (the camera's region, around 128, 128), so that it strays
            // from the drop by under a pixel's angle
            for w in lines.windows(2).filter(|w| w[0] >= hi) {
                assert!(w[1] - w[0] <= (w[0] - 128.0) * 0.3, "{w:?}");
            }
            // small enough for one slab's u16 indices
            assert!(lines.len() * lines.len() / 2 < u16::MAX as usize, "{}", lines.len());
        }
    }

    #[test]
    fn flat_void_water_keeps_its_extent() {
        assert_eq!(void_reach(Vec3::new(128.0, 128.0, 5000.0), 20.0, None), VOID_EXTENT);
    }

    #[test]
    fn curved_void_water_reaches_past_the_horizon() {
        for (z, eye) in [
            (30.0, Vec3::new(128.0, 128.0, 30.0)),
            (120.0, Vec3::new(700.0, -300.0, 120.0)),
            (1020.0, Vec3::new(128.0, 128.0, 1020.0)),
        ] {
            let reach = void_reach(eye, 20.0, EARTH);
            let horizon = aurora_render::curvature::horizon_distance(z - 20.0, EARTH.unwrap());
            // every slab's far edge lies past the horizon, in every direction
            assert!(reach - eye.x.abs().max(eye.y.abs()) > horizon, "{z} m: {reach} vs {horizon}");
            assert!(reach >= VOID_EXTENT && reach.log2().fract() == 0.0, "{reach}");
        }
        // standing on the water: the regions' own extent already reaches it
        assert_eq!(void_reach(Vec3::new(128.0, 128.0, 22.0), 20.0, EARTH), VOID_EXTENT);
        // from very high up, capped
        assert_eq!(void_reach(Vec3::new(0.0, 0.0, 50_000.0), 20.0, EARTH), VOID_EXTENT_MAX);
    }
}

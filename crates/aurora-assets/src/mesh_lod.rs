//! Levels of detail generated from a decoded mesh: Aurora's own simplifier.
//!
//! One run takes the faces of a mesh (its finest level) and returns a chain
//! of coarser levels, each within a triangle budget and an error bound. It
//! is written for meshes as the grid serves them and for use while the
//! viewer runs: a mesh of some ten thousand triangles costs a few
//! milliseconds on one background thread.
//!
//! The method is a quadric error simplifier (Garland and Heckbert, "Surface
//! Simplification Using Quadric Error Metrics", 1997) with the attribute
//! term of Hoppe ("New Quadric Metric for Simplifying Meshes with Appearance
//! Attributes", 1999) for the texture coordinates and the normals. Collapses
//! are applied in
//! passes of independent collapses sorted by cost, the structure the
//! meshoptimizer library made common, instead of one priority queue: the
//! data stays in flat arrays that are rebuilt after each pass.
//!
//! What it does for the content of the grid:
//! - **Every vertex of a level is a vertex of the source** (a collapse moves
//!   a vertex onto a neighbour). Skin weights, normals and texture
//!   coordinates are never blended, so a rigged mesh keeps valid weights.
//!   (The normals are averaged first when a width of detail is given, and
//!   the vertices of two layers may be moved apart: see below.)
//! - **Texture seams and material boundaries are costs, not locks.** A
//!   position shared by several texture islands or faces holds one quadric
//!   per island; a collapse pairs each island with the one of the target
//!   that distorts the texture least, and is refused only when the target
//!   lacks one of the materials.
//! - **Split normals do not block anything**: flat-shaded meshes, whose
//!   every triangle owns its vertices, simplify like smooth ones. Each
//!   corner then takes the vertex of the target whose normal is closest.
//! - **The light counts too.** A fine relief (a seam, a fold, a bevel)
//!   moves the surface by less than the error allows and turns its normals
//!   a lot: without them in the error it is flattened, and the object
//!   catches the light differently. Each vertex holds how its normal varies
//!   over its triangles (`Shading`), and a collapse costs what the normals
//!   drawn afterwards differ from it (`LodOptions::normal_weight`). A
//!   smooth curve costs nothing: its normals follow the surface.
//! - **A relief too fine to show does not count.** A level drawn from far
//!   away covers a relief with a few pixels, which show its mean normal and
//!   nothing of its waves. With `LodOptions::normal_detail`, the normals
//!   are first averaged over that width along the surface
//!   (`smoothed_normals`), as the smaller images of a normal map are: the
//!   level is compared with these normals and draws them. The finer relief
//!   then costs little to take away, and what is left of it is not lit
//!   from the normal of one of its waves. Hard edges stay: the average does
//!   not cross a vertex split for its normal. So do the normals of a bead
//!   or of a coarse round shape, which turn too much from one vertex to the
//!   next to have a mean (`TURNING`), and those of a mesh without relief
//!   (`STILL`).
//! - **Faces weld across their boundaries**, including the small gaps the
//!   16-bit positions of two faces leave between them, so that no crack
//!   opens between materials.
//! - **Layers stay in their order** (`layers`): a stripe laid on a pair of
//!   trousers, closer to the cloth than the error of the level, is put back
//!   over it once the level is made (`LodOptions::layers`).
//! - **Double-sided shells** (the same triangles a second time, reversed)
//!   follow their front side instead of locking the mesh.
//! - **All the levels come from one run**: the error of a level is measured
//!   against the source, not against the level before it.

use crate::MeshFace;

pub mod deviation;
mod layers;
pub mod repair;

/// The limits of one generated level.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LodTarget {
    /// The level stops as soon as it has at most this many triangles.
    pub max_triangles: usize,
    /// No collapse past this error, as a fraction of the mesh's largest
    /// dimension. Infinite: the triangle budget alone decides.
    pub max_error: f32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LodOptions {
    /// What a slide of the texture counts against a move of the surface of
    /// the same length. 0 ignores the texture coordinates.
    pub uv_weight: f32,
    /// Extra cost of merging vertices that follow different joints.
    pub skin_weight: f32,
    /// What an open edge counts against the triangle next to it.
    pub border_weight: f32,
    /// What a turn of the normals counts against a move of the surface: the
    /// length, as a fraction of the mesh's largest dimension, that a turn
    /// of one radian is worth. 0 ignores the normals.
    pub normal_weight: f32,
    /// The width under which a relief does not show where the levels are
    /// drawn from, as a fraction of the mesh's largest dimension: the
    /// normals are averaged over it, for the error and in the levels. 0
    /// keeps the normals of the source.
    pub normal_detail: f32,
    /// Two surfaces laid one on the other stay in their order (`layers`):
    /// without it, the lower one can come out through the other.
    pub layers: bool,
}

impl Default for LodOptions {
    fn default() -> Self {
        Self {
            uv_weight: 0.3,
            skin_weight: 0.5,
            border_weight: 4.0,
            normal_weight: 0.04,
            normal_detail: 0.0,
            layers: false,
        }
    }
}

/// One generated level: the faces in the source's order (a face left with no
/// triangle stays as an empty face, so material slots keep their index).
#[derive(Debug, Clone, Default)]
pub struct LodLevel {
    /// Source vertex of each output vertex, per face. Empty when simplification
    /// was not possible and the input was returned unchanged.
    pub source_vertices: Vec<Vec<u32>>,
    pub faces: Vec<MeshFace>,
    pub triangles: usize,
    /// Largest error of the collapses that led here, as a fraction of the
    /// mesh's largest dimension.
    pub error: f32,
}

impl LodLevel {
    fn original(faces: &[MeshFace]) -> Self {
        Self {
            faces: faces.to_vec(),
            source_vertices: Vec::new(),
            triangles: faces.iter().map(|f| f.indices.len() / 3).sum(),
            error: 0.0,
        }
    }
}

/// The version of the levels this simplifier and `repair` make: raise it
/// with any change that makes other levels, so that the levels the viewer
/// kept in its cache are made again. 2 was a trial that left triangles
/// out of the levels, dropped since: its number is not used again.
pub const VERSION: u32 = 4;

/// No vertex of a level moves farther than this on an axis (`layers`), in the
/// coordinates of its face, where an uploaded mesh fills a box of side 1. It
/// matters along the thin side of a flat mesh only.
pub const FARTHEST: f32 = 0.5;

/// Simplify `faces` down to each target in turn; targets go from the finest
/// to the coarsest. Never fails: a mesh it cannot reduce comes back as it is.
pub fn simplify(faces: &[MeshFace], targets: &[LodTarget], options: &LodOptions) -> Vec<LodLevel> {
    let Some(mut work) = Work::build(faces, options) else {
        return vec![LodLevel::original(faces); targets.len()];
    };
    targets
        .iter()
        .map(|target| {
            work.reduce(target);
            work.snapshot()
        })
        .collect()
}

const NONE: u32 = u32::MAX;
const NEXT: [usize; 3] = [1, 2, 0];
const PREV: [usize; 3] = [2, 0, 1];
/// A vertex whose collapses were refused this often waits for its
/// neighbourhood to change.
const MAX_FAILS: u8 = 3;
/// Past this many triangles around a vertex it only receives collapses,
const MAX_FAN: u32 = 96;
/// and past this many it does not even receive them: what a collapse costs
/// stays bounded whatever the mesh (the grid serves hostile ones too).
const MAX_HUB: u32 = 256;
/// Islands one position may hold; past it the position stays where it is.
const MAX_CHAIN: u8 = 250;
/// Vertices of an island compared for the closest normal.
const MAX_NORMALS: usize = 32;
/// Entries of one cell read when welding the open edges.
const WELD_WALK: usize = 64;
const MAX_PASSES: usize = 96;
/// Islands of one position that a collapse can carry; a position with more stays.
const MAX_ISLANDS: usize = 8;
/// Neighbours of a position that moves.
const RING: usize = 64;
/// Prefers short edges among collapses of the same error (flat areas).
const TIE: f32 = 1e-5;
/// cos 75°: a collapse may not turn a triangle further than that.
const FLIP_COS: f32 = 0.25;
/// How far past the cost of the last collapse a level needs a pass may go.
const PASS_BAND: f32 = 1.5;
/// How far past that a pass nearly at its level goes to finish it.
const FINISH_BAND: f32 = 4.0;
/// Positions from which a pass asks for the memory of its next collapses
/// (`Work::warm_ahead`): under it a mesh sits in the processor's cache and
/// asking only costs (measured on 6,000 meshes of the grid: from 4,000
/// positions the meshes under 8,000 triangles lose nothing, those over
/// 65,000 gain 11 %). The tests ask from the first position, so that every
/// mesh they simplify runs it.
const WARM_FROM: usize = if cfg!(test) { 1 } else { 4000 };
/// Candidates between two steps of that asking: the time one step's memory
/// takes to arrive.
const WARM_STEP: usize = 3;
/// Corners of a position whose triangles are asked for.
const WARM_FAN: usize = 16;
/// Largest weight of a texture slide across a triangle, against one along it.
const UV_STRETCH: f32 = 16.0;
/// Passes that average the normals over the width of detail: what it
/// costs stays bounded for a mesh much finer than that width.
const MAX_SMOOTH: usize = 8;
/// Vertices of one point looked at for the same normal (the two sides of a
/// texture seam).
const SEAM_WALK: usize = 16;
/// cos 2.5°: two normals of one point are the same normal.
const SAME_NORMAL: f32 = 0.999;
/// How long the mean of the normals around a vertex is, next to each of
/// them, when they are averaged: under it they turn too much from one
/// vertex to the next (a bead, a rivet, a coarse round shape) for their
/// mean to be what is seen, and the vertex keeps its normal.
const TURNING: f32 = 0.97;
/// The turn, in radians (0.3°), under which the first pass of the average
/// changes nothing that shows: when no normal turns that much, the mesh has
/// no relief to average and keeps the normals of its source, without the
/// other passes.
const STILL: f32 = 0.005;

type V3 = [f32; 3];

#[inline]
fn sub(a: V3, b: V3) -> V3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
#[inline]
fn dot(a: V3, b: V3) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
#[inline]
fn cross(a: V3, b: V3) -> V3 {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

/// `w` times the squared value of `n·p + d`, added to a quadratic form:
/// `a` (xx, yy, zz, xy, xz, yz), its linear part `b` and its constant `c`.
#[inline]
fn add_form(a: &mut [f32; 6], b: &mut V3, c: &mut f32, n: V3, d: f32, w: f32) {
    a[0] += w * n[0] * n[0];
    a[1] += w * n[1] * n[1];
    a[2] += w * n[2] * n[2];
    a[3] += w * n[0] * n[1];
    a[4] += w * n[0] * n[2];
    a[5] += w * n[1] * n[2];
    b[0] += w * d * n[0];
    b[1] += w * d * n[1];
    b[2] += w * d * n[2];
    *c += w * d * d;
}

/// The value of such a form at `p`.
#[inline]
fn form_at(a: &[f32; 6], b: &V3, c: f32, p: V3) -> f32 {
    let [x, y, z] = p;
    a[0] * x * x
        + a[1] * y * y
        + a[2] * z * z
        + 2.0 * (a[3] * x * y + a[4] * x * z + a[5] * y * z)
        + 2.0 * (b[0] * x + b[1] * y + b[2] * z)
        + c
}

/// How the normal of one vertex varies over its triangles: the attribute
/// term again, held by each vertex because the vertices of an island differ
/// by their normal. The error of drawing the vertex at `p` with the normal
/// `s` is `geo + w s·s − 2 s·lin`, with `(geo, lin)` from [`Shading::at`]:
/// `lin / w` is the normal its triangles lead to at `p`.
#[derive(Clone, Copy, Default)]
struct Shading {
    a: [f32; 6],
    b: V3,
    c: f32,
    g: [V3; 3],
    d: V3,
    /// Weight of the triangles counted; 0: no normal to keep.
    w: f32,
}

impl Shading {
    fn add(&mut self, o: &Shading) {
        for i in 0..6 {
            self.a[i] += o.a[i];
        }
        for i in 0..3 {
            self.b[i] += o.b[i];
            self.d[i] += o.d[i];
            for k in 0..3 {
                self.g[k][i] += o.g[k][i];
            }
        }
        self.c += o.c;
        self.w += o.w;
    }

    /// The component `k` of the normal is `g·p + d` over a triangle of
    /// weight `w`.
    fn component(&mut self, k: usize, g: V3, d: f32, w: f32) {
        add_form(&mut self.a, &mut self.b, &mut self.c, g, d, w);
        for i in 0..3 {
            self.g[k][i] += w * g[i];
        }
        self.d[k] += w * d;
    }

    #[inline]
    fn at(&self, p: V3) -> (f32, V3) {
        (
            form_at(&self.a, &self.b, self.c, p),
            std::array::from_fn(|k| dot(self.g[k], p) + self.d[k]),
        )
    }
}

/// Error quadric of one texture island around a position: the planes of its
/// triangles, and how its texture coordinates vary over them.
#[derive(Clone, Copy, Default)]
struct Quadric {
    /// xx, yy, zz, xy, xz, yz
    a: [f32; 6],
    b: V3,
    c: f32,
    w: f32,
    g: [V3; 2],
    d: [f32; 2],
    /// Weight of the triangles that carry texture coordinates.
    wa: f32,
}

impl Quadric {
    fn add(&mut self, o: &Quadric) {
        for i in 0..6 {
            self.a[i] += o.a[i];
        }
        for i in 0..3 {
            self.b[i] += o.b[i];
            self.g[0][i] += o.g[0][i];
            self.g[1][i] += o.g[1][i];
        }
        self.c += o.c;
        self.w += o.w;
        self.d[0] += o.d[0];
        self.d[1] += o.d[1];
        self.wa += o.wa;
    }

    /// `w` times the squared value of `n·p + d`.
    fn form(&mut self, n: V3, d: f32, w: f32) {
        add_form(&mut self.a, &mut self.b, &mut self.c, n, d, w);
    }

    fn plane(&mut self, n: V3, d: f32, w: f32) {
        self.form(n, d, w);
        self.w += w;
    }

    /// A coordinate that is `g·p + d` over a triangle of weight `w`.
    fn attribute(&mut self, k: usize, g: V3, d: f32, w: f32) {
        self.form(g, d, w);
        for i in 0..3 {
            self.g[k][i] += w * g[i];
        }
        self.d[k] += w * d;
    }

    /// The part of the error that does not depend on the coordinates chosen
    /// at `p`, and what each coordinate multiplies.
    #[inline]
    fn at(&self, p: V3) -> (f32, [f32; 2]) {
        let geo = form_at(&self.a, &self.b, self.c, p);
        (geo, [dot(self.g[0], p) + self.d[0], dot(self.g[1], p) + self.d[1]])
    }

    #[inline]
    fn with_uv(&self, geo: f32, lin: [f32; 2], s: [f32; 2]) -> f32 {
        geo + self.wa * (s[0] * s[0] + s[1] * s[1]) - 2.0 * (s[0] * lin[0] + s[1] * lin[1])
    }
}

/// A welded point and the first of its islands.
#[derive(Clone, Copy)]
struct Pos {
    p: V3,
    island: u32,
}

#[derive(Clone, Copy)]
struct Island {
    /// Texture coordinates, in lengths of the surface.
    uv: [f32; 2],
    /// The next island of the same position.
    next: u32,
    face: u16,
}

/// Mixes a position's number, for the sums that tell open edges.
#[inline]
fn mix(n: u32) -> u32 {
    let h = (n ^ (n >> 16)).wrapping_mul(0x045D_9F3B);
    (h ^ (h >> 15)).wrapping_mul(0x2C1B_3C6D)
}

/// No collapse to do.
const NO_CAND: Cand = Cand {
    key: f32::INFINITY,
    err: f32::INFINITY,
    u: NONE,
    n: NONE,
};

#[derive(Clone, Copy)]
struct Cand {
    key: f32,
    err: f32,
    /// The position that moves, and the neighbour it moves onto.
    u: u32,
    n: u32,
}

/// Asks the processor for the memory of `slice[i]` ahead of its use: the
/// collapses of a large mesh read addresses scattered over tables that do
/// not fit its cache, and wait for each. Changes nothing that is computed;
/// does nothing where the processor has no such request we can make (ARM).
#[inline(always)]
fn warm<T>(slice: &[T], i: usize) {
    #[cfg(target_arch = "x86_64")]
    if let Some(item) = slice.get(i) {
        use std::arch::x86_64::{_MM_HINT_T0, _mm_prefetch};
        let first = std::ptr::from_ref(item).cast::<i8>();
        // SAFETY: a prefetch reads nothing and cannot fault; both addresses
        // are inside the item borrowed above.
        unsafe {
            _mm_prefetch::<{ _MM_HINT_T0 }>(first);
            if size_of::<T>() > 64 {
                _mm_prefetch::<{ _MM_HINT_T0 }>(first.add(size_of::<T>() - 1));
            }
        }
    }
    #[cfg(not(target_arch = "x86_64"))]
    let _ = (slice, i);
}

#[cfg(test)]
thread_local! {
    /// How often each shortcut of the simplifier was held to the plain way
    /// on this thread: a collapse refused for its fan passed over, a skin
    /// read from the table, normals averaged, memory asked ahead.
    static HELD: std::cell::Cell<[u32; 4]> = const { std::cell::Cell::new([0; 4]) };
}

#[cfg(test)]
fn held(shortcut: usize) {
    HELD.with(|h| {
        let mut counts = h.get();
        counts[shortcut] += 1;
        h.set(counts);
    });
}

/// The joints and weights a position follows the skeleton with.
type Skin = Option<([u8; 4], [f32; 4])>;

/// What the averaging of the normals holds of one vertex, side by side: a
/// pass reads and writes the two ends of each edge, wherever they are.
#[derive(Clone, Copy, Default)]
struct Mix {
    raw: V3,
    area: f32,
    current: V3,
    /// The weights the vertex takes in the first pass.
    taken: f32,
    next: V3,
    /// Touched by a link, and whether the first pass preserved the original.
    mixed: bool,
    kept: bool,
}

/// (a vertex without a normal of its own takes its neighbours')
#[inline]
fn facing(own: V3, other: V3) -> f32 {
    if own == [0.0; 3] { 1.0 } else { dot(own, other).max(0.0) }
}

/// The passes of `Work::smoothed_normals`. Each cell starts with its
/// source normal and incident area. Each link carries one share for both
/// ends of the edge. Keep this table for all passes instead of building
/// a second, larger one with two weights per link. Empty when
/// no vertex is averaged or the first pass turns no normal.
fn averaged_normals(mut cells: Vec<Mix>, mut links: Vec<(u32, u32, f32)>, rep: &[u32], passes: usize) -> Vec<V3> {
    for pass in 0..passes {
        // (an edge between two triangles is met twice: so is the vertex itself)
        for c in &mut cells {
            c.next = c.current.map(|v| v * 2.0 * c.area);
        }
        for &(a, b, share) in &links {
            let (a, b) = (a as usize, b as usize);
            let (ra, ca) = (cells[a].raw, cells[a].current);
            let (rb, cb) = (cells[b].raw, cells[b].current);
            let wa = share * cells[a].area * facing(rb, ca);
            let wb = share * cells[b].area * facing(ra, cb);
            for j in 0..3 {
                cells[a].next[j] += wb * cb[j];
                cells[b].next[j] += wa * ca[j];
            }
            if pass == 0 {
                cells[a].taken += wb;
                cells[b].taken += wa;
                cells[a].mixed = true;
                cells[b].mixed = true;
            }
        }
        let (mut any, mut fixed, mut turn) = (false, false, 0f32);
        for c in &mut cells {
            if c.kept || !c.mixed {
                continue;
            }
            let len = dot(c.next, c.next).sqrt();
            // normals that turn that much around a vertex have no mean to
            // show: it keeps its own (one without a normal takes any)
            let whole = c.taken + 2.0 * c.area;
            if pass == 0 && c.raw != [0.0; 3] && (!len.is_finite() || len < TURNING * whole) {
                c.kept = true;
                fixed = true;
            } else if len.is_finite() && len > 0.0 {
                c.current = c.next.map(|v| v / len);
                any = true;
                if pass == 0 {
                    let d = sub(c.current, c.raw);
                    turn = turn.max(dot(d, d));
                }
            }
        }
        if !any || (pass == 0 && turn < STILL * STILL) {
            return Vec::new();
        }
        if pass == 0 && passes > 1 && fixed {
            // nothing moves between two vertices that keep their normals
            links.retain(|&(a, b, _)| !(cells[a as usize].kept && cells[b as usize].kept));
        }
    }
    cells
        .iter()
        .zip(rep)
        .map(|(cell, &group)| {
            let other = &cells[group as usize];
            if other.mixed && !other.kept { other.current } else { cell.raw }
        })
        .collect()
}

/// [`averaged_normals`] as it was written first, each table apart: what the
/// tests hold it to, to the bit.
#[cfg(test)]
fn averaged_normals_plain(raw: &[V3], area: &[f32], links: &[(u32, u32, f32)], rep: &[u32], passes: usize) -> Vec<V3> {
    let nv = raw.len();
    let mut links = links.to_vec();
    let mut current = raw.to_vec();
    let mut next = vec![[0f32; 3]; nv];
    let mut mixed = vec![false; nv];
    let mut taken = vec![0f32; nv];
    let mut kept = vec![false; nv];
    for pass in 0..passes {
        for x in 0..nv {
            next[x] = current[x].map(|v| v * 2.0 * area[x]);
        }
        for &(a, b, share) in &links {
            let (a, b) = (a as usize, b as usize);
            let wa = share * area[a] * facing(raw[b], current[a]);
            let wb = share * area[b] * facing(raw[a], current[b]);
            for j in 0..3 {
                next[a][j] += wb * current[b][j];
                next[b][j] += wa * current[a][j];
            }
            if pass == 0 {
                taken[a] += wb;
                taken[b] += wa;
                mixed[a] = true;
                mixed[b] = true;
            }
        }
        let (mut any, mut turn) = (false, 0f32);
        for x in 0..nv {
            if kept[x] || !mixed[x] {
                continue;
            }
            let len = dot(next[x], next[x]).sqrt();
            let whole = taken[x] + 2.0 * area[x];
            if pass == 0 && raw[x] != [0.0; 3] && (!len.is_finite() || len < TURNING * whole) {
                kept[x] = true;
            } else if len.is_finite() && len > 0.0 {
                current[x] = next[x].map(|v| v / len);
                any = true;
                if pass == 0 {
                    let d = sub(current[x], raw[x]);
                    turn = turn.max(dot(d, d));
                }
            }
        }
        if !any || (pass == 0 && turn < STILL * STILL) {
            return Vec::new();
        }
        if pass == 0 {
            links.retain(|&(a, b, _)| !(kept[a as usize] && kept[b as usize]));
        }
    }
    (0..nv)
        .map(|x| {
            let group = rep[x] as usize;
            if mixed[group] && !kept[group] { current[group] } else { raw[x] }
        })
        .collect()
}

/// Names used below: a *position* is a welded point of the mesh, an *island*
/// is the vertices of one position that share a face and texture
/// coordinates (they differ by their normal at most), a *vertex* is a vertex
/// of the source, numbered across the faces.
struct Work<'a> {
    faces: &'a [MeshFace],
    base: Vec<u32>,
    options: LodOptions,

    // per vertex
    vp: Vec<u32>,
    /// The island of each vertex.
    va: Vec<u32>,
    v_next: Vec<u32>,
    vmap: Vec<u32>,
    /// Vertices drawn by a triangle in the current pass.
    v_live: Vec<bool>,
    /// Empty when the normals do not count (`shaded`).
    shade: Vec<Shading>,
    /// The normal of each vertex averaged over the width of detail
    /// (`LodOptions::normal_detail`); empty when the levels keep the
    /// normals of the source.
    smooth: Vec<V3>,

    // per island
    a_head: Vec<u32>,
    isl: Vec<Island>,
    a_live: Vec<bool>,
    quad: Vec<Quadric>,

    // per position
    pos: Vec<Pos>,
    /// A length of `pos` in the coordinates of the faces, for each axis.
    unit: V3,
    /// Zero when every edge at the position is used once each way (no open edge).
    p_open: Vec<u32>,
    /// Positions with more islands than a collapse may look through.
    heavy: Vec<bool>,
    pmap: Vec<u32>,
    touched: Vec<bool>,
    /// A mark identifies the neighbours of the current collapse. A fresh
    /// value per attempt also discards a partial set on an early return.
    marks: Vec<u16>,
    marker: u16,
    fails: Vec<u8>,
    adj_start: Vec<u32>,
    adj_count: Vec<u32>,
    adj: Vec<u32>,
    live: Vec<u32>,

    // triangles that take part in the topology
    tri_v: Vec<[u32; 3]>,
    tri_p: Vec<[u32; 3]>,
    /// Copies of the triangle (the back of a double-sided shell) that follow it.
    dups: Vec<u8>,
    passive: Vec<[u32; 3]>,

    /// The normals count in the error of a collapse.
    shaded: bool,
    max_err: f32,
    sorted: Vec<Cand>,
    ring: Vec<(u32, u8)>,
    /// The collapse each position would rather do as last measured (`n`
    /// is `NONE` for none), and whether what it depends on changed since.
    best: Vec<Cand>,
    stale: Vec<bool>,
    /// Positions whose preferred collapse was refused for what their fan is
    /// (a ring too long, an edge that more than two triangles share):
    /// refused again as long as nothing around them changes (`stale`).
    stuck: Vec<bool>,
    /// The triangles of the source, for the order of its layers.
    source: Vec<[u32; 3]>,
    /// The skin at each position when it affects the choice of edge.
    /// No collapse changes the first vertex of the first island.
    p_skin: Vec<Skin>,
}

/// Only differences in the skin can affect the choice of edge. If
/// every skinned vertex follows the same joint at full weight, the
/// shared weight is at least one, so `skin_distance` is always zero.
/// Incomplete skins already contribute zero. Keep the general path for
/// infinite weights, for which even a zero distance affects the key.
fn needs_skin_cost(faces: &[MeshFace], weight: f32) -> bool {
    if weight <= 0.0 || weight.is_nan() {
        return false;
    }
    let mut joint = None;
    for face in faces {
        if face.joints.len() != face.positions.len() || face.weights.len() != face.positions.len() {
            continue;
        }
        for (joints, weights) in face.joints.iter().zip(&face.weights) {
            if weights[0] != 1.0 || joints[0] != *joint.get_or_insert(joints[0]) || !weight.is_finite() {
                return true;
            }
        }
    }
    false
}

fn position_key(p: V3) -> [u32; 3] {
    p.map(|v| if v == 0.0 { 0 } else { v.to_bits() })
}

fn hash3(k: [u32; 3]) -> usize {
    let h = k[0].wrapping_mul(0x9E37_79B1) ^ k[1].wrapping_mul(0x85EB_CA77) ^ k[2].wrapping_mul(0xC2B2_AE3D);
    (h ^ (h >> 15)) as usize
}

fn table_size(n: usize) -> usize {
    (n * 2).next_power_of_two().max(16)
}

fn find(parent: &mut [u32], mut x: u32) -> u32 {
    while parent[x as usize] != x {
        parent[x as usize] = parent[parent[x as usize] as usize];
        x = parent[x as usize];
    }
    x
}

impl<'a> Work<'a> {
    fn build(faces: &'a [MeshFace], options: &LodOptions) -> Option<Work<'a>> {
        if faces.len() > u16::MAX as usize {
            return None;
        }
        let mut base = Vec::with_capacity(faces.len() + 1);
        let mut nv = 0usize;
        for f in faces {
            base.push(nv as u32);
            nv += f.positions.len();
        }
        base.push(nv as u32);
        if nv == 0 || nv >= NONE as usize / 4 {
            return None;
        }

        // The proportions the creator modelled, in a unit box.
        let scale = faces.iter().find_map(|f| f.normalized_scale).unwrap_or([1.0; 3]);
        let (mut lo, mut hi) = ([f32::INFINITY; 3], [f32::NEG_INFINITY; 3]);
        let mut face_eps = Vec::with_capacity(faces.len());
        for f in faces {
            let (mut flo, mut fhi) = ([f32::INFINITY; 3], [f32::NEG_INFINITY; 3]);
            for p in &f.positions {
                for k in 0..3 {
                    let v = p[k] * scale[k];
                    flo[k] = flo[k].min(v);
                    fhi[k] = fhi[k].max(v);
                }
            }
            for k in 0..3 {
                lo[k] = lo[k].min(flo[k]);
                hi[k] = hi[k].max(fhi[k]);
            }
            face_eps.push((0..3).map(|k| fhi[k] - flo[k]).fold(0f32, f32::max));
        }
        let extent = (0..3).map(|k| hi[k] - lo[k]).fold(0f32, f32::max);
        if !extent.is_finite() || extent <= 0.0 || lo.iter().chain(&hi).any(|v| !v.is_finite()) {
            return None;
        }
        let inv = 1.0 / extent;
        // Each face stores its points on a 16-bit grid of its own box: the
        // same point in two faces can differ by a step of the coarser grid.
        for eps in &mut face_eps {
            *eps = if eps.is_finite() { *eps * inv * (1.5 / 65535.0) } else { 0.0 };
        }
        let center: V3 = std::array::from_fn(|k| (lo[k] + hi[k]) * 0.5);

        // Positions: vertices at exactly the same point.
        let mut vp = vec![NONE; nv];
        let mut pos: Vec<Pos> = Vec::with_capacity(nv);
        {
            let size = table_size(nv);
            let mask = size - 1;
            let mut table = vec![NONE; size];
            let mut x = 0usize;
            for f in faces {
                for raw in &f.positions {
                    let p: V3 = std::array::from_fn(|k| (raw[k] * scale[k] - center[k]) * inv);
                    if p.iter().any(|v| !v.is_finite()) {
                        return None;
                    }
                    let key = position_key(p);
                    let mut h = hash3(key) & mask;
                    loop {
                        let e = table[h];
                        if e == NONE {
                            table[h] = pos.len() as u32;
                            vp[x] = pos.len() as u32;
                            pos.push(Pos { p, island: NONE });
                            break;
                        }
                        if position_key(pos[e as usize].p) == key {
                            vp[x] = e;
                            break;
                        }
                        h = (h + 1) & mask;
                    }
                    x += 1;
                }
            }
        }

        let mut w = Work {
            faces,
            base,
            options: *options,
            vp,
            va: vec![NONE; nv],
            v_next: vec![NONE; nv],
            vmap: (0..nv as u32).collect(),
            v_live: Vec::new(),
            shade: Vec::new(),
            smooth: Vec::new(),
            a_head: Vec::new(),
            isl: Vec::new(),
            a_live: Vec::new(),
            quad: Vec::new(),
            pos,
            unit: scale.map(|s| extent / s),
            p_open: Vec::new(),
            heavy: Vec::new(),
            pmap: Vec::new(),
            touched: Vec::new(),
            marks: Vec::new(),
            marker: 0,
            fails: Vec::new(),
            adj_start: Vec::new(),
            adj_count: Vec::new(),
            adj: Vec::new(),
            live: Vec::new(),
            tri_v: Vec::new(),
            tri_p: Vec::new(),
            dups: Vec::new(),
            passive: Vec::new(),
            shaded: options.normal_weight.is_finite()
                && options.normal_weight > 0.0
                && faces
                    .iter()
                    .any(|f| !f.positions.is_empty() && f.normals.len() == f.positions.len()),
            max_err: 0.0,
            sorted: Vec::new(),
            ring: Vec::new(),
            best: Vec::new(),
            stale: Vec::new(),
            stuck: Vec::new(),
            source: Vec::new(),
            p_skin: Vec::new(),
        };
        w.triangles_from_faces();
        if w.tri_v.is_empty() {
            return None;
        }
        w.reset_positions();
        w.rebuild_adjacency();
        if w.split_duplicates() {
            w.rebuild_adjacency();
        }
        if w.weld_borders(&face_eps) {
            w.reset_positions();
            w.rebuild_adjacency();
        }
        if options.layers {
            w.source = w.tri_p.clone();
        }
        w.islands();
        w.quadrics();
        // Allocate the pass state only after the last weld, and after
        // normal smoothing has released its temporary edges and vertices.
        let np = w.pos.len();
        w.pmap = (0..np as u32).collect();
        w.touched = vec![false; np];
        w.fails = vec![0; np];
        w.best = vec![NO_CAND; np];
        w.stale = vec![true; np];
        w.stuck = vec![false; np];
        w.marks = vec![0; np];
        if needs_skin_cost(faces, options.skin_weight) {
            w.p_skin = (0..w.pos.len() as u32).map(|p| w.skin_of(p)).collect();
        }
        Some(w)
    }

    fn face_of(&self, x: u32) -> usize {
        self.base.partition_point(|&b| b <= x) - 1
    }

    fn triangles_from_faces(&mut self) {
        let total: usize = self.faces.iter().map(|f| f.indices.len() / 3).sum();
        self.tri_v.reserve(total);
        self.tri_p.reserve(total);
        for (f, face) in self.faces.iter().enumerate() {
            let count = face.positions.len();
            let base = self.base[f];
            for t in face.indices.as_chunks::<3>().0 {
                if t.iter().any(|&i| usize::from(i) >= count) {
                    continue;
                }
                let v = t.map(|i| base + u32::from(i));
                let p = v.map(|x| self.vp[x as usize]);
                if p[0] != p[1] && p[1] != p[2] && p[0] != p[2] {
                    self.tri_v.push(v);
                    self.tri_p.push(p);
                }
            }
        }
        self.dups = vec![0; self.tri_v.len()];
    }

    /// Set aside the triangles that repeat another one's three positions,
    /// whatever the winding: the back of a double-sided shell, or a plain
    /// copy. They follow the first one instead of taking part in the
    /// topology. Two such triangles meet at their lowest position, so each
    /// position compares the triangles it is the lowest of.
    fn split_duplicates(&mut self) -> bool {
        let mut passive = vec![false; self.tri_v.len()];
        let mut found = false;
        let mut mine: Vec<(u32, u32, u32)> = Vec::new();
        for &u in &self.live {
            mine.clear();
            for &c in self.corners(u) {
                let tp = self.tri_p[(c >> 2) as usize];
                let k = (c & 3) as usize;
                let (a, b) = (tp[NEXT[k]], tp[PREV[k]]);
                if u < a && u < b {
                    mine.push((a.min(b), a.max(b), c >> 2));
                }
            }
            if mine.len() < 2 {
                continue;
            }
            mine.sort_unstable();
            let mut first = 0;
            for i in 1..mine.len() {
                if (mine[i].0, mine[i].1) == (mine[first].0, mine[first].1) {
                    passive[mine[i].2 as usize] = true;
                    let d = &mut self.dups[mine[first].2 as usize];
                    *d = d.saturating_add(1);
                    found = true;
                } else {
                    first = i;
                }
            }
        }
        if !found {
            return false;
        }
        let mut kept = 0;
        for t in 0..self.tri_v.len() {
            if passive[t] {
                self.passive.push(self.tri_v[t]);
            } else {
                self.tri_v[kept] = self.tri_v[t];
                self.tri_p[kept] = self.tri_p[t];
                self.dups[kept] = self.dups[t];
                kept += 1;
            }
        }
        self.tri_v.truncate(kept);
        self.tri_p.truncate(kept);
        self.dups.truncate(kept);
        true
    }

    fn reset_positions(&mut self) {
        let np = self.pos.len();
        self.p_open = vec![0; np];
        self.adj_start = vec![0; np];
        self.adj_count = vec![0; np];
        self.live = (0..np as u32).collect();
    }

    /// Each position's corners (triangle * 4 + corner), from the triangles,
    /// and whether all its edges are closed: the sum of its neighbours down
    /// the edges that leave it, less those of the edges that reach it.
    fn rebuild_adjacency(&mut self) {
        for &p in &self.live {
            self.adj_count[p as usize] = 0;
            self.p_open[p as usize] = 0;
        }
        for t in &self.tri_p {
            let h = t.map(mix);
            for k in 0..3 {
                let p = t[k] as usize;
                self.adj_count[p] += 1;
                self.p_open[p] = self.p_open[p].wrapping_add(h[NEXT[k]]).wrapping_sub(h[PREV[k]]);
            }
        }
        let adj_count = &self.adj_count;
        self.live.retain(|&p| adj_count[p as usize] > 0);
        let mut offset = 0;
        for &p in &self.live {
            self.adj_start[p as usize] = offset;
            offset += self.adj_count[p as usize];
            self.adj_count[p as usize] = 0;
        }
        self.adj.resize(offset as usize, 0);
        for (t, tp) in self.tri_p.iter().enumerate() {
            for (k, &p) in tp.iter().enumerate() {
                let p = p as usize;
                self.adj[(self.adj_start[p] + self.adj_count[p]) as usize] = (t as u32) << 2 | k as u32;
                self.adj_count[p] += 1;
            }
        }
    }

    fn corners(&self, p: u32) -> &[u32] {
        let start = self.adj_start[p as usize] as usize;
        &self.adj[start..start + self.adj_count[p as usize] as usize]
    }

    /// The neighbours of `u` with the directions their edge is used in
    /// (1: `u` to the neighbour, 2: back).
    fn ring_of(&self, u: u32, ring: &mut Vec<(u32, u8)>) {
        ring.clear();
        for &c in self.corners(u) {
            let tp = self.tri_p[(c >> 2) as usize];
            let k = (c & 3) as usize;
            for (n, bit) in [(tp[NEXT[k]], 1u8), (tp[PREV[k]], 2u8)] {
                match ring.iter_mut().find(|e| e.0 == n) {
                    Some(e) => e.1 |= bit,
                    None => ring.push((n, bit)),
                }
            }
        }
    }

    /// Weld the open edges that meet within the step of their faces' grids,
    /// so that no crack opens along a seam or between two materials. Two
    /// points closer than the step of both their grids are one point. Across
    /// faces the coarser grid decides, and a welded point then takes one
    /// position of each face at most, the closest first: the detail of a
    /// small face, finer than the grid of a large one, stays as modelled.
    fn weld_borders(&mut self, face_eps: &[f32]) -> bool {
        let reach = face_eps.iter().copied().fold(0f32, f32::max);
        let border: Vec<u32> = self.live.iter().copied().filter(|&u| self.p_open[u as usize] != 0).collect();
        if border.len() < 2 || reach <= 0.0 {
            return false;
        }
        let np = self.pos.len();
        // the faces each position belongs to, and the coarsest of their grids
        let mut mask = vec![0u64; np];
        let mut tol = vec![(f32::INFINITY, 0f32); np];
        for (f, &eps) in face_eps.iter().enumerate() {
            for x in self.base[f]..self.base[f + 1] {
                let p = self.vp[x as usize] as usize;
                mask[p] |= 1 << f.min(63);
                tol[p] = (tol[p].0.min(eps), tol[p].1.max(eps));
            }
        }
        let cell = reach * 4.0;
        let coord = |v: f32| ((v + 1.0) / cell) as u32;
        let size = table_size(border.len());
        let slot = |c: [u32; 3]| hash3(c) & (size - 1);
        let mut head = vec![NONE; size];
        let mut next = vec![NONE; border.len()];
        for (i, &u) in border.iter().enumerate() {
            let h = slot(self.pos[u as usize].p.map(coord));
            next[i] = head[h];
            head[h] = i as u32;
        }
        // (distance, the two positions, closer than both grids' steps)
        let mut pairs: Vec<(f32, u32, u32, bool)> = Vec::new();
        for &u in &border {
            let p = self.pos[u as usize].p;
            let (a, b) = (p.map(|v| coord(v - reach)), p.map(|v| coord(v + reach)));
            // Only distinct corners, still x first: equal-distance
            // welds must see the same pairs in the same order.
            let ends = |i: usize| [a[i], b[i]].into_iter().take(1 + usize::from(a[i] != b[i]));
            for z in ends(2) {
                for y in ends(1) {
                    for x in ends(0) {
                        let c = [x, y, z];
                        let mut i = head[slot(c)];
                        let mut steps = 0;
                        while i != NONE && steps < WELD_WALK {
                            steps += 1;
                            let o = border[i as usize];
                            if o > u {
                                let q = self.pos[o as usize].p;
                                let d = (0..3).map(|k| (p[k] - q[k]).abs()).fold(0f32, f32::max);
                                let (tu, to) = (tol[u as usize], tol[o as usize]);
                                let same = d <= tu.0.min(to.0);
                                if same || (d <= tu.1.max(to.1) && mask[u as usize] & mask[o as usize] == 0) {
                                    pairs.push((d, u, o, same));
                                }
                            }
                            i = next[i as usize];
                        }
                    }
                }
            }
        }
        if pairs.is_empty() {
            return false;
        }
        pairs.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
        let mut parent: Vec<u32> = (0..np as u32).collect();
        for &(_, u, o, same) in &pairs {
            let (ru, ro) = (find(&mut parent, u), find(&mut parent, o));
            if ru != ro && (same || mask[ru as usize] & mask[ro as usize] == 0) {
                let (keep, gone) = (ru.min(ro), ru.max(ro));
                parent[gone as usize] = keep;
                mask[keep as usize] |= mask[gone as usize];
            }
        }
        let mut renumber = vec![NONE; np];
        let mut positions = Vec::with_capacity(np);
        for p in 0..np as u32 {
            let root = find(&mut parent, p) as usize;
            if renumber[root] == NONE {
                renumber[root] = positions.len() as u32;
                positions.push(self.pos[root]);
            }
            renumber[p as usize] = renumber[root];
        }
        self.pos = positions;
        for p in &mut self.vp {
            *p = renumber[*p as usize];
        }
        let mut kept = 0;
        for t in 0..self.tri_v.len() {
            let p = self.tri_v[t].map(|x| self.vp[x as usize]);
            if p[0] != p[1] && p[1] != p[2] && p[0] != p[2] {
                self.tri_v[kept] = self.tri_v[t];
                self.tri_p[kept] = p;
                self.dups[kept] = self.dups[t];
                kept += 1;
            }
        }
        self.tri_v.truncate(kept);
        self.tri_p.truncate(kept);
        self.dups.truncate(kept);
        let vp = &self.vp;
        self.passive.retain(|t| {
            let p = t.map(|x| vp[x as usize]);
            p[0] != p[1] && p[1] != p[2] && p[0] != p[2]
        });
        true
    }

    /// Group the vertices of each position into islands: same face, same
    /// texture coordinates (taken from the middle of the face's range, to
    /// keep the sums of the quadrics small).
    fn islands(&mut self) {
        // A position usually owns one island. Reserve room for seams,
        // never more than there are vertices.
        let capacity = self.pos.len().next_power_of_two().min(self.vp.len());
        self.a_head.reserve_exact(capacity);
        self.isl.reserve_exact(capacity);
        let mut count = vec![0u8; self.pos.len()];
        self.heavy = vec![false; self.pos.len()];
        for (f, face) in self.faces.iter().enumerate() {
            let textured = self.options.uv_weight > 0.0 && face.uvs.len() == face.positions.len();
            let mut middle = [0f32; 2];
            if textured {
                let (mut lo, mut hi) = ([f32::INFINITY; 2], [f32::NEG_INFINITY; 2]);
                for uv in face.uvs.iter().filter(|uv| uv[0].is_finite() && uv[1].is_finite()) {
                    for k in 0..2 {
                        lo[k] = lo[k].min(uv[k]);
                        hi[k] = hi[k].max(uv[k]);
                    }
                }
                if lo[0] <= hi[0] {
                    middle = [(lo[0] + hi[0]) * 0.5, (lo[1] + hi[1]) * 0.5];
                }
            }
            for i in 0..face.positions.len() {
                let x = self.base[f] as usize + i;
                let uv = match face.uvs.get(i).filter(|_| textured) {
                    Some(c) if c[0].is_finite() && c[1].is_finite() => [c[0] - middle[0], c[1] - middle[1]],
                    _ => [0.0; 2],
                };
                let p = self.vp[x] as usize;
                let mut a = self.pos[p].island;
                while a != NONE && !(usize::from(self.isl[a as usize].face) == f && self.isl[a as usize].uv == uv) {
                    a = self.isl[a as usize].next;
                }
                if a == NONE {
                    if count[p] == MAX_CHAIN {
                        // too many to tell apart: the position will not move
                        self.heavy[p] = true;
                        self.va[x] = self.pos[p].island;
                        continue;
                    }
                    count[p] += 1;
                    a = self.a_head.len() as u32;
                    self.a_head.push(NONE);
                    self.isl.push(Island {
                        uv,
                        next: self.pos[p].island,
                        face: f as u16,
                    });
                    self.pos[p].island = a;
                }
                self.v_next[x] = self.a_head[a as usize];
                self.a_head[a as usize] = x as u32;
                self.va[x] = a;
            }
        }
    }

    /// The normal of each vertex averaged over the surface around it, about
    /// `radius` away: passes in which each vertex takes a share of the
    /// normals at the other end of its edges, by the area of their
    /// triangles and the less the longer the edge (none from `radius` on),
    /// as many passes as the mean edge is small next to `radius`
    /// (`MAX_SMOOTH` at most: a mesh much finer than that is averaged over
    /// less). Vertices of one point with the same normal are one vertex
    /// here (the two sides of a texture seam); a vertex split for its
    /// normal is not crossed, so a hard edge keeps its two normals. A
    /// vertex takes a normal by how much it faces its own, and nothing from
    /// one that faces away, so an averaged normal stays within a quarter
    /// turn of the source's. Where the normals turn much from one vertex to
    /// the next (`TURNING`: a bead, a rivet, a coarse round shape), their
    /// mean is not what is seen, and it would only bend normals that follow
    /// the surface, which cost nothing: such a vertex keeps its normal. So
    /// does a vertex with no edge that short, and the result is empty when
    /// no vertex is averaged, or when the first pass turns no normal
    /// (`STILL`: a smooth mesh): the normals of the source stand.
    /// A normal that is not a direction (not a number, without a length or
    /// of a length no float holds) counts for nothing in the others.
    fn smoothed_normals(&self, radius: f32) -> Vec<V3> {
        // At the finest level it is common for every edge to be wider
        // than the filter. Otherwise the number of short edges gives
        // the space to reserve for links, one per triangle and edge.
        let r2 = radius * radius;
        let short = |tri: &[u32; 3]| {
            let p = tri.map(|i| self.pos[i as usize].p);
            (0..3)
                .filter(|&k| {
                    let d = sub(p[NEXT[k]], p[k]);
                    dot(d, d) < r2
                })
                .count()
        };
        let short_edges = self.tri_p.iter().map(short).sum::<usize>()
            + self.passive.iter().map(|t| short(&t.map(|x| self.vp[x as usize]))).sum::<usize>();
        if short_edges == 0 {
            return Vec::new();
        }
        let nv = self.vp.len();
        let mut cells = vec![Mix::default(); nv];
        for (f, face) in self.faces.iter().enumerate() {
            if face.normals.len() == face.positions.len() {
                for (i, n) in face.normals.iter().enumerate() {
                    let len = dot(*n, *n).sqrt();
                    if len.is_finite() && len > 0.0 {
                        let c = &mut cells[self.base[f] as usize + i];
                        c.raw = n.map(|v| v / len);
                        c.current = c.raw;
                    }
                }
            }
        }
        // the vertices of one point that share a normal: the first of them
        let mut rep: Vec<u32> = (0..nv as u32).collect();
        let mut here: Vec<u32> = Vec::with_capacity(SEAM_WALK);
        for p in &self.pos {
            here.clear();
            let mut a = p.island;
            'point: while a != NONE {
                let mut y = self.a_head[a as usize];
                while y != NONE {
                    if here.len() == SEAM_WALK {
                        break 'point;
                    }
                    if let Some(&z) = here
                        .iter()
                        .find(|&&z| dot(cells[z as usize].raw, cells[y as usize].raw) > SAME_NORMAL)
                    {
                        rep[y as usize] = rep[z as usize];
                    }
                    here.push(y);
                    y = self.v_next[y as usize];
                }
                a = self.isl[a as usize].next;
            }
        }

        let count = self.tri_v.len() + self.passive.len();
        let triangle = |i: usize| {
            if i < self.tri_v.len() {
                self.tri_v[i]
            } else {
                self.passive[i - self.tri_v.len()]
            }
        };
        // the edges that mix two vertices and their share (once per triangle
        // that holds them), the area around each vertex, the mean edge
        let mut links = Vec::with_capacity(short_edges);

        let (mut total, mut edges) = (0f64, 0usize);
        for i in 0..count {
            let tv = triangle(i);
            let p = tv.map(|x| self.pos[self.vp[x as usize] as usize].p);
            for k in 0..3 {
                let d = sub(p[NEXT[k]], p[k]);
                let len2 = dot(d, d);
                if len2.is_finite() {
                    total += f64::from(len2.sqrt());
                    edges += 1;
                    let (a, b) = (rep[tv[k] as usize], rep[tv[NEXT[k]] as usize]);
                    if len2 < r2 && a != b {
                        links.push((a, b, 1.0 - len2 / r2));
                    }
                }
            }
            let n = cross(sub(p[1], p[0]), sub(p[2], p[0]));
            let a = dot(n, n).sqrt();
            if a.is_finite() {
                for x in tv {
                    cells[rep[x as usize] as usize].area += a;
                }
            }
        }
        if links.is_empty() {
            return Vec::new();
        }
        let mean = (total / edges.max(1) as f64) as f32;
        let passes = ((0.4 * r2 / (mean * mean)).ceil() as usize).clamp(1, MAX_SMOOTH);

        #[cfg(test)]
        let plain = {
            let (raw, area): (Vec<_>, Vec<_>) = cells.iter().map(|c| (c.raw, c.area)).unzip();
            averaged_normals_plain(&raw, &area, &links, &rep, passes)
        };
        let smooth = averaged_normals(cells, links, &rep, passes);
        #[cfg(test)]
        {
            held(2);
            assert!(
                smooth.len() == plain.len() && smooth.iter().zip(&plain).all(|(a, b)| a.map(f32::to_bits) == b.map(f32::to_bits)),
                "the averaged normals differ from those of the plain passes"
            );
        }
        smooth
    }

    /// The normal vertex `x` of face `f` is compared and drawn with.
    #[inline]
    fn normal_of(&self, f: usize, x: u32) -> Option<V3> {
        match self.smooth.get(x as usize) {
            Some(n) => Some(*n),
            None => self.faces[f].normals.get((x - self.base[f]) as usize).copied(),
        }
    }

    fn quadrics(&mut self) {
        // The large per-vertex and per-island arrays are not needed
        // until the smoothing pass is over.
        if self.shaded {
            let detail = self.options.normal_detail;
            if detail.is_finite() && detail > 0.0 {
                self.smooth = self.smoothed_normals(detail * 0.5);
            }
            self.shade = vec![Shading::default(); self.vp.len()];
        }
        self.v_live = vec![false; self.vp.len()];
        self.a_live = vec![false; self.isl.len()];
        self.quad = vec![Quadric::default(); self.isl.len()];
        for i in 0..self.tri_v.len() + self.passive.len() {
            let tv = if i < self.tri_v.len() {
                self.tri_v[i]
            } else {
                self.passive[i - self.tri_v.len()]
            };
            for x in tv {
                self.v_live[x as usize] = true;
            }
            let islands = tv.map(|x| self.va[x as usize]);
            let [p0, p1, p2] = tv.map(|x| self.pos[self.vp[x as usize] as usize].p);
            let (e1, e2) = (sub(p1, p0), sub(p2, p0));
            let n = cross(e1, e2);
            let len = dot(n, n).sqrt();
            if len <= 0.0 || !len.is_finite() {
                for a in islands {
                    self.a_live[a as usize] = true;
                }
                continue;
            }
            let area = len * 0.5;
            let unit = n.map(|v| v / len);
            let mut q = Quadric::default();
            q.plane(unit, -dot(unit, p0), area);
            // How each texture coordinate varies over the triangle. Its
            // weight turns texture units into lengths of the surface, by the
            // ratio of the two areas the triangle covers: a slide of the
            // texture then counts the same wherever the texture is dense.
            let s = islands.map(|a| self.isl[a as usize].uv);
            let (du1, du2) = ([s[1][0] - s[0][0], s[1][1] - s[0][1]], [s[2][0] - s[0][0], s[2][1] - s[0][1]]);
            let uv_area = (du1[0] * du2[1] - du1[1] * du2[0]).abs() * 0.5;
            let (d11, d12, d22) = (dot(e1, e1), dot(e1, e2), dot(e2, e2));
            let det = d11 * d22 - d12 * d12;
            if uv_area > 0.0 && det > 0.0 {
                let mut textured = true;
                let mut steepest = 0f32;
                let mut grads = [([0f32; 3], 0f32); 2];
                for (k, grad) in grads.iter_mut().enumerate() {
                    let (ga, gb) = ((du1[k] * d22 - du2[k] * d12) / det, (du2[k] * d11 - du1[k] * d12) / det);
                    let g: V3 = std::array::from_fn(|i| ga * e1[i] + gb * e2[i]);
                    let d = s[0][k] - dot(g, p0);
                    textured &= d.is_finite() && g.iter().all(|v| v.is_finite());
                    steepest = steepest.max(dot(g, g));
                    *grad = (g, d);
                }
                // (a texture stretched to a sliver counts at most UV_STRETCH slides)
                let weight = (area * area / uv_area).min(UV_STRETCH * area / steepest) * self.options.uv_weight.powi(2);
                if textured && weight.is_finite() && weight > 0.0 {
                    for (k, (g, d)) in grads.into_iter().enumerate() {
                        q.attribute(k, g, d, weight);
                    }
                    q.wa = weight;
                }
            }
            for a in islands {
                self.quad[a as usize].add(&q);
                self.a_live[a as usize] = true;
            }
            // How the normal varies over the triangle, for each of its
            // vertices: a turn of the normals counts as a length of the
            // surface (`normal_weight`).
            let f = self.face_of(tv[0]);
            let face = &self.faces[f];
            if self.shaded && det > 0.0 && face.normals.len() == face.positions.len() {
                let [n0, n1, n2] = tv.map(|x| self.normal_of(f, x).unwrap_or([0.0; 3]));
                let weight = area * self.options.normal_weight.powi(2);
                let mut shading = Shading::default();
                let mut lit = weight.is_finite() && weight > 0.0;
                for k in 0..3 {
                    let (d1, d2) = (n1[k] - n0[k], n2[k] - n0[k]);
                    let (ga, gb) = ((d1 * d22 - d2 * d12) / det, (d2 * d11 - d1 * d12) / det);
                    let g: V3 = std::array::from_fn(|i| ga * e1[i] + gb * e2[i]);
                    let d = n0[k] - dot(g, p0);
                    lit &= d.is_finite() && g.iter().all(|v| v.is_finite());
                    shading.component(k, g, d, weight);
                }
                if lit {
                    shading.w = weight;
                    for x in tv {
                        self.shade[x as usize].add(&shading);
                    }
                }
            }
        }
        // An open edge holds its line: a plane through it, square to its triangle.
        let mut ring = Vec::new();
        for i in 0..self.live.len() {
            let u = self.live[i];
            if self.p_open[u as usize] == 0 || self.adj_count[u as usize] > MAX_FAN {
                continue;
            }
            self.ring_of(u, &mut ring);
            for j in 0..self.adj_count[u as usize] {
                let c = self.adj[(self.adj_start[u as usize] + j) as usize];
                let (t, k) = ((c >> 2) as usize, (c & 3) as usize);
                let (tp, tv) = (self.tri_p[t], self.tri_v[t]);
                // each open edge once, from the end it leaves
                let n = tp[NEXT[k]];
                if ring.iter().any(|e| e.0 == n && e.1 == 1) {
                    let [pu, pn, po] = [u, n, tp[PREV[k]]].map(|p| self.pos[p as usize].p);
                    let edge = sub(pn, pu);
                    let side = cross(edge, cross(edge, sub(po, pu)));
                    let len = dot(side, side).sqrt();
                    if len > 0.0 && len.is_finite() {
                        let unit = side.map(|v| v / len);
                        let weight = self.options.border_weight * dot(edge, edge);
                        for x in [tv[k], tv[NEXT[k]]] {
                            self.quad[self.va[x as usize] as usize].plane(unit, -dot(unit, pu), weight);
                        }
                    }
                }
            }
        }
    }

    fn triangles(&self) -> usize {
        self.tri_v.len() + self.passive.len()
    }

    /// The islands of `u` that still have triangles, when they fit.
    #[inline]
    fn live_islands(&self, u: u32, out: &mut [u32; MAX_ISLANDS]) -> Option<usize> {
        let mut count = 0;
        let mut a = self.pos[u as usize].island;
        while a != NONE {
            if self.a_live[a as usize] {
                if count == MAX_ISLANDS {
                    return None;
                }
                out[count] = a;
                count += 1;
            }
            a = self.isl[a as usize].next;
        }
        Some(count)
    }

    /// The error of moving a position onto its neighbour `n`: each of its
    /// `islands` goes to the island of `n`, in its face, that fits it best
    /// (`pick`, when given, receives them). `None` when `n` lacks a face.
    #[inline]
    fn cost(&self, islands: &[u32], n: u32, mut pick: Option<&mut [u32; MAX_ISLANDS]>) -> Option<f32> {
        let target = self.pos[n as usize];
        let (mut total, mut weight) = (0f32, 0f32);
        for (slot, &a) in islands.iter().enumerate() {
            let q = &self.quad[a as usize];
            let (geo, lin) = q.at(target.p);
            let face = self.isl[a as usize].face;
            let (mut best, mut to) = (f32::INFINITY, NONE);
            let mut b = target.island;
            while b != NONE {
                let other = self.isl[b as usize];
                if other.face == face {
                    let mut e = q.with_uv(geo, lin, other.uv);
                    // The shading term is non-negative. A tie keeps the
                    // first island, also when choosing a destination.
                    if self.shaded && (to == NONE || e < best) {
                        e += self.shading(a, b, target.p);
                    }
                    if e < best || to == NONE {
                        (best, to) = (e, b);
                    }
                }
                b = other.next;
            }
            if to == NONE {
                return None;
            }
            if let Some(pick) = pick.as_deref_mut() {
                pick[slot] = to;
            }
            total += best;
            weight += q.w;
        }
        Some(if weight > 0.0 { total.max(0.0) / weight } else { 0.0 })
    }

    /// What the normals of island `a` lose once its vertices are drawn at
    /// `p` as vertices of island `b` (of the same face): the sum of
    /// [`Self::heir`] over the vertices a triangle draws.
    #[inline]
    fn shading(&self, a: u32, b: u32, p: V3) -> f32 {
        let x = self.a_head[a as usize];
        if self.v_next[x as usize] != NONE && self.v_next[self.a_head[b as usize] as usize] != NONE {
            let error = self.shading_many(x, b, p);
            #[cfg(test)]
            assert_eq!(error.to_bits(), self.shading_walk(x, b, p).to_bits(), "split normals");
            error
        } else {
            self.shading_walk(x, b, p)
        }
    }

    #[inline]
    fn shading_walk(&self, mut x: u32, b: u32, p: V3) -> f32 {
        let mut total = 0.0;
        for _ in 0..MAX_NORMALS {
            if x == NONE {
                break;
            }
            if self.v_live[x as usize] && self.shade[x as usize].w > 0.0 {
                total += self.heir(x, b, p).0;
            }
            x = self.v_next[x as usize];
        }
        total
    }

    fn shading_many(&self, mut x: u32, b: u32, p: V3) -> f32 {
        // A flat-shaded patch has many normals on both ends of an edge.
        // Each live source sees the same target normals, in the same order.
        let mut targets = [([0f32; 3], 0f32); MAX_NORMALS];
        let f = usize::from(self.isl[b as usize].face);
        let mut y = self.a_head[b as usize];
        let mut count = 0;
        for _ in 0..MAX_NORMALS {
            if y == NONE {
                break;
            }
            if let Some(s) = self.normal_of(f, y) {
                targets[count] = (s, dot(s, s));
                count += 1;
            }
            y = self.v_next[y as usize];
        }
        let mut total = 0.0;
        for _ in 0..MAX_NORMALS {
            if x == NONE {
                break;
            }
            let q = &self.shade[x as usize];
            if self.v_live[x as usize] && q.w > 0.0 {
                let (geo, lin) = q.at(p);
                let mut best = f32::INFINITY;
                for &(normal, len2) in &targets[..count] {
                    let e = q.w * len2 - 2.0 * dot(normal, lin);
                    if e < best {
                        best = e;
                    }
                }
                if best.is_finite() {
                    total += (geo + best).max(0.0);
                }
            }
            x = self.v_next[x as usize];
        }
        total
    }

    /// The vertex of island `b` that vertex `x` (which has a [`Shading`],
    /// in the same face) becomes at `p`: the one whose normal is closest to
    /// what the triangles of `x` lead to there, and the error of that
    /// normal. For a flat-shaded mesh this is the closest normal; on a
    /// smooth curve the normal of the place, at no cost.
    fn heir(&self, x: u32, b: u32, p: V3) -> (f32, u32) {
        let q = &self.shade[x as usize];
        let (geo, lin) = q.at(p);
        let f = usize::from(self.isl[b as usize].face);
        let head = self.a_head[b as usize];
        let (mut best, mut pick) = (f32::INFINITY, head);
        let mut y = head;
        for _ in 0..MAX_NORMALS {
            if y == NONE {
                break;
            }
            if let Some(s) = self.normal_of(f, y) {
                let e = q.w * dot(s, s) - 2.0 * dot(s, lin);
                if e < best {
                    (best, pick) = (e, y);
                }
            }
            y = self.v_next[y as usize];
        }
        // (normals that are not numbers: no error to tell)
        if best.is_finite() {
            ((geo + best).max(0.0), pick)
        } else {
            (0.0, head)
        }
    }

    /// How differently two positions follow the skeleton: 0 for the same
    /// joints and weights, 1 for no joint in common.
    fn skin_distance(&self, u: u32, n: u32) -> f32 {
        let (a, b) = (self.p_skin[u as usize], self.p_skin[n as usize]);
        #[cfg(test)]
        {
            held(1);
            let bits = |s: Skin| s.map(|(joints, weights)| (joints, weights.map(f32::to_bits)));
            assert!(
                bits(a) == bits(self.skin_of(u)) && bits(b) == bits(self.skin_of(n)),
                "positions {u} and {n}: a skin changed since it was read"
            );
        }
        let (Some((ja, wa)), Some((jb, wb))) = (a, b) else {
            return 0.0;
        };
        let mut shared = 0.0;
        for i in 0..4 {
            if wa[i] > 0.0 {
                for j in 0..4 {
                    if ja[i] == jb[j] && wb[j] > 0.0 {
                        shared += wa[i].min(wb[j]);
                        break;
                    }
                }
            }
        }
        (1.0 - shared).clamp(0.0, 1.0)
    }

    /// The joints and weights of position `p`: those of the first vertex of
    /// its first island, when its face is rigged.
    fn skin_of(&self, p: u32) -> Skin {
        let a = self.pos[p as usize].island;
        if a == NONE {
            return None;
        }
        let x = self.a_head[a as usize];
        let f = usize::from(self.isl[a as usize].face);
        let (face, i) = (&self.faces[f], (x - self.base[f]) as usize);
        (face.weights.len() == face.positions.len() && face.joints.len() == face.positions.len()).then(|| (face.joints[i], face.weights[i]))
    }

    /// Measure and sort the collapses. False if every error is over
    /// `limit`: this pass cannot change the mesh.
    ///
    /// A position's collapse depends on its own fan, its islands and their
    /// quadrics, the shading of its vertices and its failures: what changes
    /// only at the positions a pass touched, their neighbours, and those a
    /// collapse refused (`mark_stale`). The others keep the collapse
    /// measured before, the same to the bit; later passes, which touch a
    /// few positions, cost those few.
    fn evaluate(&mut self, limit: f32) -> bool {
        // Stable counting sort by exponent and leading bits of the cost.
        // Count as we measure. The cached result is already available in
        // live order for the scatter, so no second list needs to be built.
        const BUCKETS: usize = 1 << 12;
        let bucket = |c: &Cand| (c.key.max(0.0).to_bits() >> 19) as usize;
        let mut count = [0u32; BUCKETS + 1];
        let mut best_of = std::mem::take(&mut self.best);
        let mut stale = std::mem::take(&mut self.stale);
        let mut ring = std::mem::take(&mut self.ring);
        let mut eligible = false;
        for &u in &self.live {
            let c = if stale[u as usize] {
                let fresh = self.measure(u, &mut ring);
                best_of[u as usize] = fresh;
                stale[u as usize] = false;
                self.stuck[u as usize] = false;
                fresh
            } else {
                let cached = best_of[u as usize];
                #[cfg(test)]
                {
                    let fresh = self.measure(u, &mut ring);
                    assert!(
                        fresh.n == cached.n && fresh.key.to_bits() == cached.key.to_bits() && fresh.err.to_bits() == cached.err.to_bits(),
                        "position {u}: kept collapse differs from a new measure"
                    );
                }
                cached
            };
            if c.n != NONE {
                // Even a candidate over the limit counts towards the cost
                // at the rank used by reduce. Only skip the entire sort.
                eligible |= c.err <= limit;
                count[bucket(&c) + 1] += 1;
            }
        }

        self.best = best_of;
        self.stale = stale;
        self.ring = ring;
        if !eligible {
            return false;
        }
        for i in 0..BUCKETS {
            count[i + 1] += count[i];
        }
        self.sorted.resize(count[BUCKETS] as usize, NO_CAND);
        for &u in &self.live {
            let c = self.best[u as usize];
            if c.n != NONE {
                let slot = &mut count[bucket(&c)];
                self.sorted[*slot as usize] = c;
                *slot += 1;
            }
        }
        true
    }

    /// Four edges from one lit vertex on a single island. Grouping
    /// adjacent candidates lets the compiler vectorize the two quadratic
    /// forms without changing the order of sums, comparisons or ties.
    /// A seam or a split normal sends the group through `cost` instead.
    #[inline]
    fn single_costs(&self, pu: V3, ids: [u32; 4], (face, q, shade): (u16, &Quadric, &Shading)) -> Option<[(f32, f32); 4]> {
        let targets = ids.map(|n| self.pos[n as usize]);
        let islands = targets.map(|p| self.isl[p.island as usize]);
        if islands.iter().any(|a| a.next != NONE || a.face != face) {
            return None;
        }
        let vertices = targets.map(|p| self.a_head[p.island as usize]);
        if vertices.iter().any(|&v| self.v_next[v as usize] != NONE) {
            return None;
        }
        let f = usize::from(face);
        let start = self.base[f];
        let normals = self
            .smooth
            .get(start as usize..self.base[f + 1] as usize)
            .unwrap_or(&self.faces[f].normals);
        if normals.len() != self.faces[f].positions.len() {
            return None;
        }
        let normals = vertices.map(|v| normals[(v - start) as usize]);
        Some(std::array::from_fn(|i| {
            let p = targets[i].p;
            let (geo, lin) = q.at(p);
            let mut e = q.with_uv(geo, lin, islands[i].uv);
            let (geo, lin) = shade.at(p);
            let normal = normals[i];
            let best = shade.w * dot(normal, normal) - 2.0 * dot(normal, lin);
            if best.is_finite() {
                e += (geo + best).max(0.0);
            }
            let err = if q.w > 0.0 { e.max(0.0) / q.w } else { 0.0 };
            let d = sub(pu, p);
            (err, dot(d, d))
        }))
    }

    /// The collapse position `u` would rather do (`NO_CAND` for none).
    fn measure(&self, u: u32, ring: &mut Vec<(u32, u8)>) -> Cand {
        let fails = self.fails[u as usize];
        if fails > MAX_FAILS || self.adj_count[u as usize] > MAX_FAN || self.heavy[u as usize] {
            return NO_CAND;
        }
        let mut islands = [NONE; MAX_ISLANDS];
        let Some(count) = self.live_islands(u, &mut islands) else {
            return NO_CAND;
        };
        let pu = self.pos[u as usize].p;
        let skin = if self.p_skin.is_empty() { 0.0 } else { self.options.skin_weight };
        let mut best = [(f32::INFINITY, 0f32, NONE); MAX_FAILS as usize + 1];
        let keep = usize::from(fails) + 1;
        let mut offer = |n: u32, err: f32, len2: f32| {
            let mut key = err + TIE * len2;
            if skin > 0.0 {
                // A skin difference can only increase the cost.
                if key >= best[keep - 1].0 {
                    return;
                }
                let s = self.skin_distance(u, n);
                key += skin * s * s * len2;
            }
            if !key.is_finite() || !err.is_finite() {
                return;
            }
            let mut entry = (key, err, n);
            for slot in &mut best[..keep] {
                if entry.0 < slot.0 {
                    std::mem::swap(slot, &mut entry);
                }
            }
        };
        let cost = |n: u32| {
            let err = self.cost(&islands[..count], n, None)?;
            let d = sub(pu, self.pos[n as usize].p);
            Some((err, dot(d, d)))
        };
        if self.p_open[u as usize] == 0 {
            // A closed fan names each neighbour once as the next corner.
            let single = if count == 1 && self.shaded {
                let a = islands[0] as usize;
                let x = self.a_head[a] as usize;
                (self.v_next[x] == NONE && self.v_live[x] && self.shade[x].w > 0.0)
                    .then(|| (self.isl[a].face, &self.quad[a], &self.shade[x]))
            } else {
                None
            };
            for chunk in self.corners(u).chunks(4) {
                // Repeat the first corner to fill a short final group.
                // Only real neighbours are offered, in their original order.
                let ids = std::array::from_fn(|i| {
                    let &c = chunk.get(i).unwrap_or(&chunk[0]);
                    self.tri_p[(c >> 2) as usize][NEXT[(c & 3) as usize]]
                });
                if let Some(costs) = single.and_then(|source| self.single_costs(pu, ids, source)) {
                    for i in 0..chunk.len() {
                        let (err, len2) = costs[i];
                        #[cfg(test)]
                        {
                            let (e, d) = cost(ids[i]).expect("single island");
                            assert_eq!((err.to_bits(), len2.to_bits()), (e.to_bits(), d.to_bits()));
                        }
                        offer(ids[i], err, len2);
                    }
                } else {
                    for &n in &ids[..chunk.len()] {
                        if let Some((err, len2)) = cost(n) {
                            offer(n, err, len2);
                        }
                    }
                }
            }
        } else {
            // A position on an open edge only moves along it.
            self.ring_of(u, ring);
            for &(n, bits) in ring.iter() {
                if bits != 3
                    && let Some((err, len2)) = cost(n)
                {
                    offer(n, err, len2);
                }
            }
        }
        // After a refusal, the next best target.
        let (key, err, n) = best[keep - 1];
        if n == NONE {
            return NO_CAND;
        }
        Cand { key, err, u, n }
    }

    /// Asks for the memory the collapses a few candidates past `sorted[i]`
    /// will read (`warm`), in the order one address leads to the next: the
    /// two positions, then their corners and first island, then their
    /// triangles, second island and first vertex, then the positions around
    /// the one that moves. Each step reads what the one before asked for,
    /// `WARM_STEP` candidates earlier. Nothing here changes what a collapse
    /// computes.
    #[inline]
    fn warm_ahead(&self, sorted: &[Cand], i: usize, limit: f32) {
        let at = |steps: usize| {
            sorted
                .get(i + steps * WARM_STEP)
                .filter(|c| c.err <= limit)
                .map(|c| (c.u as usize, c.n as usize))
        };
        // (a collapse that `collapse` turns away at once reads nothing more)
        let open = |&(u, n): &(usize, usize)| !self.touched[u] && self.pmap[n] == n as u32 && self.pmap[u] == u as u32;
        if let Some((u, n)) = at(4) {
            for p in [u, n] {
                warm(&self.touched, p);
                warm(&self.pmap, p);
                warm(&self.fails, p);
                warm(&self.stale, p);
                warm(&self.pos, p);
                warm(&self.adj_start, p);
                warm(&self.adj_count, p);
            }
            warm(&self.heavy, n);
        }
        if let Some((u, n)) = at(3).filter(open) {
            for p in [u, n] {
                let start = self.adj_start[p] as usize;
                warm(&self.adj, start);
                warm(&self.adj, start + (self.adj_count[p] as usize).saturating_sub(1));
                let a = self.pos[p].island as usize;
                warm(&self.isl, a);
                warm(&self.a_live, a);
                warm(&self.a_head, a);
                warm(&self.quad, a);
            }
        }
        if let Some((u, n)) = at(2).filter(open) {
            for p in [u, n] {
                for &c in self.corners(p as u32).iter().take(WARM_FAN) {
                    warm(&self.tri_p, (c >> 2) as usize);
                }
                let a = self.pos[p].island;
                if a != NONE {
                    let next = self.isl[a as usize].next as usize;
                    warm(&self.isl, next);
                    warm(&self.a_live, next);
                    warm(&self.a_head, next);
                    warm(&self.quad, next);
                    let x = self.a_head[a as usize] as usize;
                    warm(&self.v_live, x);
                    warm(&self.v_next, x);
                    warm(&self.vmap, x);
                    warm(&self.shade, x);
                    warm(&self.smooth, x);
                }
            }
        }
        if let Some((u, _)) = at(1).filter(open) {
            for &c in self.corners(u as u32).iter().take(WARM_FAN) {
                for q in self.tri_p[(c >> 2) as usize] {
                    warm(&self.pmap, q as usize);
                    warm(&self.pos, q as usize);
                    warm(&self.stale, q as usize);
                }
            }
        }
    }

    /// Move position `u` onto `n` if the surface allows it now; the number
    /// of triangles that go.
    fn collapse(&mut self, u: u32, n: u32) -> Option<u32> {
        if self.touched[u as usize] || self.pmap[n as usize] != n || self.pmap[u as usize] != u {
            return None;
        }
        if self.heavy[n as usize] || self.adj_count[n as usize] > MAX_HUB {
            self.fails[u as usize] += 1;
            self.stale[u as usize] = true;
            return None;
        }
        let (pu, pn) = (self.pos[u as usize].p, self.pos[n as usize].p);
        let (mut removed, mut dups) = (0u32, 0u32);
        let mut thirds = [NONE; 2];
        let mut flipped = false;
        // Count each neighbour once, even across a non-manifold edge.
        if self.marker == u16::MAX {
            self.marks.fill(0);
            self.marker = 0;
        }
        self.marker += 1;
        let mut ring_len = 0;
        let corners = |p: u32| {
            let start = self.adj_start[p as usize] as usize;
            &self.adj[start..start + self.adj_count[p as usize] as usize]
        };
        for &c in corners(u) {
            let (t, k) = ((c >> 2) as usize, (c & 3) as usize);
            let tp = self.tri_p[t];
            let (a, b) = (self.pmap[tp[NEXT[k]] as usize], self.pmap[tp[PREV[k]] as usize]);
            if a == b {
                continue;
            }
            for m in [a, b] {
                if m != n && self.marks[m as usize] != self.marker {
                    if ring_len == RING {
                        self.stuck[u as usize] = true;
                        return None;
                    }
                    self.marks[m as usize] = self.marker;
                    ring_len += 1;
                }
            }
            if a == n || b == n {
                if removed < 2 {
                    thirds[removed as usize] = if a == n { b } else { a };
                }
                removed += 1;
                dups += u32::from(self.dups[t]);
                continue;
            }
            let (pa, pb) = (self.pos[a as usize].p, self.pos[b as usize].p);
            let before = cross(sub(pa, pu), sub(pb, pu));
            let after = cross(sub(pa, pn), sub(pb, pn));
            flipped |= dot(before, after) <= FLIP_COS * (dot(before, before) * dot(after, after)).sqrt();
        }
        if removed == 0 || removed > 2 {
            self.stuck[u as usize] = true;
            return None;
        }
        if flipped {
            self.fails[u as usize] += 1;
            self.stale[u as usize] = true;
            return None;
        }
        // The two positions may share no neighbour besides the corners of
        // the triangles that go: the surface would fold onto itself.
        // Clear the mark on the first match, so that a second triangle
        // cannot count the same shared neighbour twice.
        let mut common = 0;
        for &c in corners(n) {
            let tp = self.tri_p[(c >> 2) as usize];
            let k = (c & 3) as usize;
            let (a, b) = (self.pmap[tp[NEXT[k]] as usize], self.pmap[tp[PREV[k]] as usize]);
            if a == b {
                continue;
            }
            for m in [a, b] {
                if self.marks[m as usize] == self.marker {
                    common += 1;
                    self.marks[m as usize] = 0;
                }
            }
        }
        let expected = if removed == 2 && thirds[0] != thirds[1] { 2 } else { 1 };
        if common != expected {
            self.fails[u as usize] += 1;
            self.stale[u as usize] = true;
            return None;
        }

        // Pair the islands as `cost` did and hand over their quadrics.
        let (mut from, mut to) = ([NONE; MAX_ISLANDS], [NONE; MAX_ISLANDS]);
        let count = self.live_islands(u, &mut from)?;
        // A single target island leaves no choice within its face.
        let first = self.pos[n as usize].island;
        let target = self.isl[first as usize];
        if target.next == NONE {
            if from[..count].iter().any(|&a| self.isl[a as usize].face != target.face) {
                return None;
            }
            to[..count].fill(first);
            #[cfg(test)]
            {
                let mut picked = [NONE; MAX_ISLANDS];
                assert!(self.cost(&from[..count], n, Some(&mut picked)).is_some());
                assert_eq!(to, picked);
            }
        } else {
            self.cost(&from[..count], n, Some(&mut to))?;
        }
        for i in 0..count {
            let q = self.quad[from[i] as usize];
            self.quad[to[i] as usize].add(&q);
            self.a_live[to[i] as usize] = true;
            let face = usize::from(self.isl[from[i] as usize].face);
            let mut x = self.a_head[from[i] as usize];
            while x != NONE {
                self.vmap[x as usize] = if self.shaded && self.v_live[x as usize] && self.shade[x as usize].w > 0.0 {
                    // as `cost` counted it, and the vertex it becomes
                    // answers for its triangles from now on
                    let head = self.a_head[to[i] as usize];
                    let y = if self.v_next[head as usize] == NONE {
                        head
                    } else {
                        self.heir(x, to[i], pn).1
                    };
                    let q = self.shade[x as usize];
                    self.shade[y as usize].add(&q);
                    y
                } else {
                    self.closest_normal(face, x, to[i])
                };
                x = self.v_next[x as usize];
            }
        }
        // what measured the collapses of `u`'s fan changes: its triangles,
        // the vertices they draw, the quadrics and shading `n` takes
        let start = self.adj_start[u as usize] as usize;
        for i in start..start + self.adj_count[u as usize] as usize {
            let t = (self.adj[i] >> 2) as usize;
            for q in self.tri_p[t] {
                self.stale[q as usize] = true;
                self.stale[self.pmap[q as usize] as usize] = true;
            }
        }
        self.stale[n as usize] = true;
        self.pmap[u as usize] = n;
        self.touched[u as usize] = true;
        self.touched[n as usize] = true;
        self.fails[n as usize] = 0;
        Some(removed + dups)
    }

    /// The vertex of island `to` whose normal is closest to that of `x`.
    fn closest_normal(&self, face: usize, x: u32, to: u32) -> u32 {
        let head = self.a_head[to as usize];
        if self.v_next[head as usize] == NONE {
            return head;
        }
        let f = &self.faces[face];
        if f.normals.len() != f.positions.len() {
            return head;
        }
        let base = self.base[face];
        let normal = f.normals[(x - base) as usize];
        let (mut best, mut pick) = (f32::NEG_INFINITY, head);
        let mut y = head;
        for _ in 0..MAX_NORMALS {
            if y == NONE {
                break;
            }
            let d = dot(normal, f.normals[(y - base) as usize]);
            if d > best {
                (best, pick) = (d, y);
            }
            y = self.v_next[y as usize];
        }
        pick
    }

    /// Drop the triangles that collapsed and renew what is derived from them.
    fn compact(&mut self) {
        // Only triangles that survive this pass keep their vertices live.
        self.v_live.fill(false);
        self.a_live.fill(false);
        let mut kept = 0;
        for t in 0..self.tri_v.len() {
            let p = self.tri_p[t].map(|p| self.pmap[p as usize]);
            if p[0] == p[1] || p[1] == p[2] || p[0] == p[2] {
                continue;
            }
            let v = self.tri_v[t].map(|x| self.vmap[x as usize]);
            // the islands and the vertices still drawn
            for x in v {
                self.a_live[self.va[x as usize] as usize] = true;
                self.v_live[x as usize] = true;
            }
            self.tri_v[kept] = v;
            self.tri_p[kept] = p;
            self.dups[kept] = self.dups[t];
            kept += 1;
        }
        self.tri_v.truncate(kept);
        self.tri_p.truncate(kept);
        self.dups.truncate(kept);
        let mut kept = 0;
        for t in 0..self.passive.len() {
            let was = self.passive[t];
            let v = was.map(|x| self.vmap[x as usize]);
            let p = v.map(|x| self.vp[x as usize]);
            if v != was {
                // (its vertices drawn or not: the shading of their positions)
                for x in was.into_iter().chain(v) {
                    self.stale[self.vp[x as usize] as usize] = true;
                }
            }
            if p[0] == p[1] || p[1] == p[2] || p[0] == p[2] {
                continue;
            }
            for x in v {
                self.a_live[self.va[x as usize] as usize] = true;
                self.v_live[x as usize] = true;
            }
            self.passive[kept] = v;
            kept += 1;
        }
        self.passive.truncate(kept);
        for &p in &self.live {
            self.touched[p as usize] = false;
        }
        self.rebuild_adjacency();
    }

    fn reduce(&mut self, target: &LodTarget) {
        let limit = if target.max_error.is_nan() {
            0.0
        } else {
            target.max_error.max(0.0).powi(2)
        };
        for _ in 0..MAX_PASSES {
            let count = self.triangles();
            if count <= target.max_triangles {
                break;
            }
            let budget = (count - target.max_triangles) as u32;
            if !self.evaluate(limit) {
                break;
            }
            let sorted = std::mem::take(&mut self.sorted);
            // The level needs about `budget / 2` more collapses, so the
            // costs past the one of that rank belong to no level this fine:
            // they wait for a later pass, when the cheap ones are done and
            // what they left has been measured again. A pass that is nearly
            // there finishes the level instead of leaving a pass for a few,
            // with collapses that cost about as much; one that could apply
            // none of the cheap ones (their neighbours moved) takes the next.
            // Past that, a pass that went on whatever the cost took the
            // dearest collapses of the mesh before the cheap ones the next
            // pass frees: under a ceiling with no error bound, the two
            // triangles of a picture over its frame's backing (human report
            // of 2026-12-08: frames drawn black from a few metres).
            let needed = (budget / 2) as usize;
            let goal = sorted.get(needed).map_or(f32::INFINITY, |c| c.key * PASS_BAND);
            let (mut removed, mut applied) = (0u32, false);
            let ahead = cfg!(target_arch = "x86_64") && self.pos.len() >= WARM_FROM;
            for (i, c) in sorted.iter().enumerate() {
                if ahead {
                    #[cfg(test)]
                    held(3);
                    self.warm_ahead(&sorted, i, limit);
                }
                if removed >= budget {
                    break;
                }
                let finishing = (budget - removed).saturating_mul(8) <= budget && c.key <= goal * FINISH_BAND;
                if c.key > goal && applied && !finishing {
                    break;
                }
                if c.err > limit {
                    continue;
                }
                // Refused before for what the fan of `u` is, and nothing
                // around `u` changed since: it is the same collapse
                // (`best` kept it) of the same fan, refused again, and that
                // refusal changes nothing. Unless `n` grew into a hub in
                // the meantime, which `collapse` counts against `u` first.
                let (u, n) = (c.u as usize, c.n as usize);
                if self.stuck[u] && !self.stale[u] && self.adj_count[n] <= MAX_HUB {
                    #[cfg(test)]
                    {
                        held(0);
                        let fails = self.fails[u];
                        assert!(
                            self.collapse(c.u, c.n).is_none() && !self.stale[u] && self.fails[u] == fails,
                            "position {u}: a collapse refused for its fan is not refused the same again"
                        );
                    }
                    continue;
                }
                let Some(gone) = self.collapse(c.u, c.n) else { continue };
                removed += gone;
                applied = true;
                self.max_err = self.max_err.max(c.err);
            }
            self.sorted = sorted;
            if !applied {
                break;
            }
            self.compact();
        }
    }

    /// Gather a single final level. The two large arrays of quadrics can
    /// give their memory back before the output faces are allocated.
    fn finish(mut self) -> LodLevel {
        self.quad = Vec::new();
        self.shade = Vec::new();
        self.snapshot()
    }

    fn snapshot(&self) -> LodLevel {
        let mut level = LodLevel {
            faces: Vec::with_capacity(self.faces.len()),
            source_vertices: Vec::with_capacity(self.faces.len()),
            triangles: self.triangles(),
            error: self.max_err.sqrt(),
        };
        let moves = layers::moves(&self.pos, &self.source, &self.tri_p, level.error);
        // Both streams stay in face order: compaction is stable and a
        // collapse maps a vertex only to one in its own material. Consume
        // the two runs directly, including empty slots and the back sides.
        let (mut front, mut back) = (self.tri_v.as_slice(), self.passive.as_slice());
        for (f, source) in self.faces.iter().enumerate() {
            let base = self.base[f];
            let mut face = MeshFace {
                normalized_scale: source.normalized_scale,
                ..MeshFace::default()
            };
            let end = self.base[f + 1];
            let take = |tri: &[u32; 3]| tri[0] < end;
            let (active, rest) = front.split_at(front.partition_point(take));
            front = rest;
            let (passive, rest) = back.split_at(back.partition_point(take));
            back = rest;
            let indices = 3 * (active.len() + passive.len());
            let mut remap = vec![NONE; source.positions.len()];
            let mut order = Vec::with_capacity(indices.min(source.positions.len()));
            face.indices.reserve_exact(indices);
            for &x in active.as_flattened().iter().chain(passive.as_flattened()) {
                let i = (x - base) as usize;
                if remap[i] == NONE {
                    remap[i] = order.len() as u32;
                    order.push(i as u32);
                }
                // a level only holds vertices of its source, which a u16 indexed
                face.indices.push(remap[i] as u16);
            }
            let count = source.positions.len();
            face.positions = order.iter().map(|&i| source.positions[i as usize]).collect();
            if !moves.is_empty() {
                for (p, &i) in face.positions.iter_mut().zip(&order) {
                    let by = moves[self.vp[(base + i) as usize] as usize];
                    // (untouched to the bit where nothing moves)
                    for k in (0..3).filter(|&k| by[k] != 0.0) {
                        p[k] += (by[k] * self.unit[k]).clamp(-FARTHEST, FARTHEST);
                    }
                }
            }
            if source.normals.len() == count {
                face.normals = if self.smooth.is_empty() {
                    order.iter().map(|&i| source.normals[i as usize]).collect()
                } else {
                    order.iter().map(|&i| self.smooth[(base + i) as usize]).collect()
                };
            }
            if source.uvs.len() == count {
                face.uvs = order.iter().map(|&i| source.uvs[i as usize]).collect();
            }
            if source.joints.len() == count && source.weights.len() == count {
                face.joints = order.iter().map(|&i| source.joints[i as usize]).collect();
                face.weights = order.iter().map(|&i| source.weights[i as usize]).collect();
            }
            level.faces.push(face);
            level.source_vertices.push(order);
        }
        level
    }
}

#[cfg(test)]
mod tests {
    use std::collections::{HashMap, HashSet};

    use super::*;

    /// A grid of `nu` by `nv` quads over `f(u, v) -> (position, normal)`.
    fn grid(nu: usize, nv: usize, f: impl Fn(f32, f32) -> (V3, V3)) -> MeshFace {
        let mut face = MeshFace::default();
        for j in 0..=nv {
            for i in 0..=nu {
                let (u, v) = (i as f32 / nu as f32, j as f32 / nv as f32);
                let (p, n) = f(u, v);
                face.positions.push(p);
                face.normals.push(n);
                face.uvs.push([u, v]);
            }
        }
        let row = (nu + 1) as u16;
        for j in 0..nv as u16 {
            for i in 0..nu as u16 {
                let a = j * row + i;
                face.indices.extend_from_slice(&[a, a + 1, a + row + 1, a, a + row + 1, a + row]);
            }
        }
        face
    }

    /// A sphere whose seam and poles hold the very same points.
    fn sphere(center: V3, radius: f32, nu: usize, nv: usize) -> MeshFace {
        grid(nu, nv, |u, v| {
            let i = (u * nu as f32).round() as usize % nu;
            let a = i as f32 / nu as f32 * std::f32::consts::TAU;
            let b = v * std::f32::consts::PI;
            let n = if v == 0.0 {
                [0.0, 0.0, 1.0]
            } else if v == 1.0 {
                [0.0, 0.0, -1.0]
            } else {
                [a.cos() * b.sin(), a.sin() * b.sin(), b.cos()]
            };
            (std::array::from_fn(|k| center[k] + n[k] * radius), n)
        })
    }

    fn plane(n: usize) -> MeshFace {
        grid(n, n, |u, v| ([u, v, 0.0], [0.0, 0.0, 1.0]))
    }

    fn append(into: &mut MeshFace, other: &MeshFace) {
        let base = into.positions.len() as u16;
        into.positions.extend_from_slice(&other.positions);
        into.normals.extend_from_slice(&other.normals);
        into.uvs.extend_from_slice(&other.uvs);
        into.indices.extend(other.indices.iter().map(|i| i + base));
    }

    fn triangles(faces: &[MeshFace]) -> usize {
        faces.iter().map(|f| f.indices.len() / 3).sum()
    }

    fn count_only(max_triangles: usize) -> LodTarget {
        LodTarget {
            max_triangles,
            max_error: f32::INFINITY,
        }
    }

    fn bits(p: V3) -> [u32; 3] {
        p.map(f32::to_bits)
    }

    /// Mean angle, in radians and by area, between the normals a level
    /// draws and those of its source at the same places: one point a
    /// triangle of the level, against the closest point of the same face of
    /// the source.
    fn shading_error(level: &[MeshFace], source: &[MeshFace]) -> f32 {
        let corners = |f: &MeshFace, t: &[u16; 3]| t.map(|i| (f.positions[usize::from(i)], f.normals[usize::from(i)]));
        let at = |c: &[(V3, V3); 3], v: f32, w: f32| -> (V3, V3) {
            let mix = |a: V3, b: V3, c: V3| -> V3 { std::array::from_fn(|k| a[k] + (b[k] - a[k]) * v + (c[k] - a[k]) * w) };
            let n = mix(c[0].1, c[1].1, c[2].1);
            let len = dot(n, n).sqrt().max(f32::MIN_POSITIVE);
            (mix(c[0].0, c[1].0, c[2].0), n.map(|x| x / len))
        };
        let (mut sum, mut total) = (0f32, 0f32);
        for (f, face) in level.iter().enumerate() {
            for (i, t) in face.indices.as_chunks::<3>().0.iter().enumerate() {
                let c = corners(face, t);
                let (v, w) = [(0.2, 0.3), (0.5, 0.2), (0.3, 0.5)][i % 3];
                let (p, drawn) = at(&c, v, w);
                let area = {
                    let n = cross(sub(c[1].0, c[0].0), sub(c[2].0, c[0].0));
                    dot(n, n).sqrt()
                };
                let mut best = (f32::INFINITY, drawn);
                for s in source[f].indices.as_chunks::<3>().0 {
                    let c = corners(&source[f], s);
                    let (d2, v, w) = deviation::closest(p, &[c[0].0, c[1].0, c[2].0]);
                    if d2 < best.0 {
                        best = (d2, at(&c, v, w).1);
                    }
                }
                sum += dot(drawn, best.1).clamp(-1.0, 1.0).acos() * area;
                total += area;
            }
        }
        sum / total.max(f32::MIN_POSITIVE)
    }

    /// A sheet 1 across with a fine relief: waves `height` high, `waves` of
    /// them across, and the normals of that surface.
    fn relief(n: usize, waves: f32, height: f32) -> MeshFace {
        let k = waves * std::f32::consts::TAU;
        grid(n, n, |u, v| {
            let (dx, dy) = (
                height * k * (k * u).cos() * (k * v).sin(),
                height * k * (k * u).sin() * (k * v).cos(),
            );
            let len = (dx * dx + dy * dy + 1.0).sqrt();
            ([u, v, height * (k * u).sin() * (k * v).sin()], [-dx / len, -dy / len, 1.0 / len])
        })
    }

    /// A fine relief moves the surface by less than the error allows and
    /// turns its normals: the level keeps the light of its source, with the
    /// triangles that takes. A smooth shape costs nothing more.
    #[test]
    fn the_normals_hold_the_light_of_a_relief() {
        let source = [relief(96, 12.0, 0.0015)];
        let target = LodTarget {
            max_triangles: 0,
            max_error: 0.0021,
        };
        let level = |source: &[MeshFace], normal_weight: f32| {
            let options = LodOptions {
                normal_weight,
                ..LodOptions::default()
            };
            simplify(source, &[target], &options).remove(0)
        };
        let weight = LodOptions::default().normal_weight;
        let (flat, lit) = (level(&source, 0.0), level(&source, weight));
        // without the normals the relief goes, within the error
        let (before, after) = (shading_error(&flat.faces, &source), shading_error(&lit.faces, &source));
        assert!(before > 0.05, "{before}");
        assert!(after < 0.02 && after * 3.0 < before, "{after} from {before}");
        assert!(
            lit.triangles > flat.triangles * 2 && lit.triangles * 2 < triangles(&source),
            "{} and {} of {}",
            lit.triangles,
            flat.triangles,
            triangles(&source)
        );
        assert!(lit.error <= 0.0021 && flat.error <= 0.0021);
        assert_well_formed(&lit, &source);

        // a smooth curve: its normals follow the surface, at no cost
        let ball = [sphere([0.0; 3], 1.0, 96, 48)];
        let (flat, lit) = (level(&ball, 0.0), level(&ball, weight));
        assert!(
            lit.triangles.abs_diff(flat.triangles) * 20 < flat.triangles,
            "{} and {}",
            lit.triangles,
            flat.triangles
        );
        assert!(shading_error(&lit.faces, &ball) < 0.002);

        // normals that are not numbers, and weights out of any range
        let mut broken = relief(48, 6.0, 0.0015);
        for (i, n) in broken.normals.iter_mut().enumerate() {
            match i % 7 {
                0 => *n = [f32::NAN; 3],
                3 => *n = [f32::INFINITY, 0.0, -f32::INFINITY],
                5 => *n = [1e30, -1e30, 1e30],
                _ => {}
            }
        }
        let count = triangles(std::slice::from_ref(&broken));
        for normal_weight in [weight, 1e30, f32::INFINITY, f32::NAN, -1.0] {
            let options = LodOptions {
                normal_weight,
                ..LodOptions::default()
            };
            let level = simplify(std::slice::from_ref(&broken), &[target], &options).remove(0);
            assert!(level.triangles > 0 && level.triangles <= count, "weight {normal_weight}");
            assert!(
                level.error.is_finite() && level.error <= 0.0021,
                "weight {normal_weight}: {}",
                level.error
            );
        }
    }

    /// A relief a few pixels wide where its level is drawn from shows its
    /// mean normal, not its waves: with the width of detail the level drops
    /// it and draws that mean normal. A relief wider than that, a level
    /// seen from close and a hard edge are left as they are.
    #[test]
    fn a_relief_too_fine_to_show_does_not_count() {
        let level = |source: &[MeshFace], max_error: f32, normal_weight: f32, normal_detail: f32| {
            let options = LodOptions {
                normal_weight,
                normal_detail,
                ..LodOptions::default()
            };
            let target = LodTarget {
                max_triangles: 0,
                max_error,
            };
            simplify(source, &[target], &options).remove(0)
        };
        let weight = LodOptions::default().normal_weight;
        // the largest angle, in radians, between a normal and straight up
        let tilt = |faces: &[MeshFace]| {
            let mut worst = 0f32;
            for n in faces.iter().flat_map(|f| &f.normals) {
                worst = worst.max(n[2].clamp(-1.0, 1.0).acos());
            }
            worst
        };

        // far away, waves 0.08 wide under a detail of 0.085
        let fine = [relief(96, 12.0, 0.0015)];
        let (far, detail) = (0.0085, 0.085);
        let (flat, lit, seen) = (
            level(&fine, far, 0.0, 0.0),
            level(&fine, far, weight, 0.0),
            level(&fine, far, weight, detail),
        );
        assert!(
            seen.triangles * 4 < lit.triangles && seen.triangles <= flat.triangles * 4,
            "{} against {} with the normals and {} without",
            seen.triangles,
            lit.triangles,
            flat.triangles
        );
        assert!(seen.error <= far, "{}", seen.error);
        assert_well_formed(&seen, &fine);
        // what is left of it is lit from averaged normals, which turn less
        // than half of what a wave's do
        let (waves, left) = (tilt(&fine), tilt(&seen.faces));
        assert!(waves > 0.1 && tilt(&lit.faces) > 0.05, "{waves}");
        assert!(left * 2.0 < waves, "{left} from {waves}");
        for n in seen.faces.iter().flat_map(|f| &f.normals) {
            assert!((dot(*n, *n) - 1.0).abs() < 1e-4, "{n:?}");
        }

        // from close the same relief shows: no edge is that short, and the
        // level is the one made without a width
        let near = 0.0006;
        assert_eq!(level(&fine, near, weight, near * 10.0).faces, level(&fine, near, weight, 0.0).faces);

        // a relief wider than the detail stays, and its light with it
        let broad = [relief(96, 3.0, 0.006)];
        let (lit, seen) = (level(&broad, 0.0021, weight, 0.0), level(&broad, 0.0021, weight, 0.021));
        assert!(
            lit.triangles.abs_diff(seen.triangles) * 10 < lit.triangles,
            "{} and {}",
            seen.triangles,
            lit.triangles
        );
        let (before, after) = (shading_error(&lit.faces, &broad), shading_error(&seen.faces, &broad));
        assert!(after < before * 1.2 + 0.002, "{after} from {before}");

        // a hard edge: the vertices split for their normal are not mixed
        let mut cube = MeshFace::default();
        for (n, a, b) in [
            ([1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]),
            ([-1.0, 0.0, 0.0], [0.0, 0.0, 1.0], [0.0, 1.0, 0.0]),
            ([0.0, 1.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]),
            ([0.0, -1.0, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0]),
            ([0.0, 0.0, 1.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
            ([0.0, 0.0, -1.0], [0.0, 1.0, 0.0], [1.0, 0.0, 0.0]),
        ] {
            let side = grid(12, 12, |u, v| {
                let p: V3 = std::array::from_fn(|k| 0.5 * n[k] + (u - 0.5) * a[k] + (v - 0.5) * b[k]);
                (p, n)
            });
            append(&mut cube, &side);
        }
        let cube = [cube];
        let seen = level(&cube, 0.01, weight, 0.4);
        assert!(seen.triangles < triangles(&cube) / 4, "{}", seen.triangles);
        for n in &seen.faces[0].normals {
            let axis = n.iter().filter(|v| v.abs() > 1.0 - 1e-5).count();
            let rest = n.iter().filter(|v| v.abs() < 1e-5).count();
            assert!(axis == 1 && rest == 2, "{n:?}");
        }

        // the two sides of a texture seam hold one normal, before and after
        let ball = [sphere([0.0; 3], 1.0, 32, 16)];
        let seen = level(&ball, 0.004, weight, 0.3);
        assert!(seen.triangles < triangles(&ball), "{}", seen.triangles);
        let mut normals: HashMap<[u32; 3], V3> = HashMap::new();
        let face = &seen.faces[0];
        for (p, n) in face.positions.iter().zip(&face.normals) {
            // (the poles hold more vertices than are looked at for one normal)
            if p[2].abs() < 0.99 {
                let first = *normals.entry(bits(*p)).or_insert(*n);
                assert!(dot(first, *n) > 1.0 - 1e-5, "{first:?} and {n:?} at {p:?}");
            }
        }
        assert!(shading_error(&seen.faces, &ball) < 0.02);

        // a bead on a sheet: its normals turn too much to have a mean, and
        // each one stays as it is
        let centre = [0.5, 0.5, 0.012];
        let mut beaded = plane(12);
        append(&mut beaded, &sphere(centre, 0.01, 8, 6));
        let beaded = [beaded];
        let (lit, seen) = (level(&beaded, 0.0005, weight, 0.0), level(&beaded, 0.0005, weight, 0.2));
        let face = &seen.faces[0];
        let mut bead = 0;
        for (p, n) in face.positions.iter().zip(&face.normals) {
            if p[2] > 0.001 {
                let out = sub(*p, centre).map(|v| v / 0.01);
                assert!(dot(out, *n) > 0.999, "{n:?} at {p:?}");
                bead += 1;
            }
        }
        assert!(bead > 8, "{bead}");
        // (normals bent on a round shape would cost it triangles)
        assert!(
            seen.triangles.abs_diff(lit.triangles) * 20 <= lit.triangles,
            "{} and {}",
            seen.triangles,
            lit.triangles
        );
        // a round shape of few sides keeps its normals too
        let coarse = [sphere([0.0; 3], 1.0, 12, 6)];
        assert_eq!(level(&coarse, far, weight, detail).faces, level(&coarse, far, weight, 0.0).faces);

        // normals that are not numbers, and widths out of any range
        let mut broken = relief(48, 6.0, 0.0015);
        for (i, n) in broken.normals.iter_mut().enumerate() {
            match i % 7 {
                0 => *n = [f32::NAN; 3],
                2 => *n = [0.0; 3],
                3 => *n = [f32::INFINITY, 0.0, -f32::INFINITY],
                5 => *n = [1e30, -1e30, 1e30],
                _ => {}
            }
        }
        let broken = [broken];
        for width in [0.085, 1e-30, 1e30, f32::MAX, f32::INFINITY, f32::NAN, -1.0] {
            let made = level(&broken, far, weight, width);
            assert!(made.triangles > 0 && made.triangles <= triangles(&broken), "width {width}");
            assert!(made.error.is_finite() && made.error <= far, "width {width}: {}", made.error);
            assert_well_formed(&made, &broken);
            // an averaged normal is a direction, or nothing
            if width.is_finite() && width >= 0.085 {
                for n in &made.faces[0].normals {
                    let len = dot(*n, *n).sqrt();
                    assert!(len == 0.0 || (len - 1.0).abs() < 1e-4, "width {width}: {n:?}");
                }
            }
        }
    }

    fn degenerate(face: &MeshFace, t: &[u16]) -> bool {
        let p = [0, 1, 2].map(|k| bits(face.positions[usize::from(t[k])]));
        p[0] == p[1] || p[1] == p[2] || p[0] == p[2]
    }

    /// How many triangles use each edge, by the points it joins.
    fn edge_uses(faces: &[MeshFace]) -> HashMap<([u32; 3], [u32; 3]), u32> {
        let mut uses = HashMap::new();
        for face in faces {
            for t in face.indices.as_chunks::<3>().0 {
                for k in 0..3 {
                    let a = bits(face.positions[usize::from(t[k])]);
                    let b = bits(face.positions[usize::from(t[NEXT[k]])]);
                    *uses.entry((a.min(b), a.max(b))).or_insert(0) += 1;
                }
            }
        }
        uses
    }

    fn assert_well_formed(level: &LodLevel, source: &[MeshFace]) {
        assert_eq!(level.faces.len(), source.len());
        assert_eq!(level.triangles, triangles(&level.faces));
        assert!(level.error.is_finite() && level.error >= 0.0);
        for (face, from) in level.faces.iter().zip(source) {
            assert_eq!(face.indices.len() % 3, 0);
            assert!(face.indices.iter().all(|&i| usize::from(i) < face.positions.len()));
            let with_normals = from.normals.len() == from.positions.len();
            assert_eq!(face.normals.len(), if with_normals { face.positions.len() } else { 0 });
            assert_eq!(face.normalized_scale, from.normalized_scale);
        }
    }

    #[test]
    fn levels_stay_within_their_triangle_budget() {
        let source = [sphere([0.0; 3], 1.0, 48, 24)];
        let total = triangles(&source);
        let targets = [count_only(total / 2), count_only(total / 8), count_only(total / 32)];
        let levels = simplify(&source, &targets, &LodOptions::default());
        assert_eq!(levels.len(), 3);
        let mut last_error = 0.0;
        for (level, target) in levels.iter().zip(&targets) {
            assert_well_formed(level, &source);
            assert!(
                level.triangles <= target.max_triangles,
                "{} > {}",
                level.triangles,
                target.max_triangles
            );
            // no further than asked: a collapse takes two triangles
            assert!(
                level.triangles + 4 > target.max_triangles,
                "{} for {}",
                level.triangles,
                target.max_triangles
            );
            assert!(level.error >= last_error);
            last_error = level.error;
        }
    }

    #[test]
    fn a_closed_surface_stays_closed() {
        let source = [sphere([0.0; 3], 1.0, 40, 20)];
        let level = &simplify(&source, &[count_only(200)], &LodOptions::default())[0];
        assert!(level.triangles <= 200 && level.triangles > 100);
        assert!(edge_uses(&level.faces).values().all(|&n| n == 2));
    }

    #[test]
    fn a_rigid_attachment_keeps_its_skin_without_a_table_of_weights() {
        let mut rigid = sphere([0.0; 3], 1.0, 24, 12);
        rigid.joints = vec![[17, 0, 0, 0]; rigid.positions.len()];
        rigid.weights = vec![[1.0, 0.0, 0.0, 0.0]; rigid.positions.len()];
        let mut faces = [MeshFace::default(), sphere([3.0; 3], 0.5, 12, 6), rigid];
        let options = LodOptions::default();
        let target = count_only(150);
        let mut fast = Work::build(&faces, &options).unwrap();
        assert!(fast.p_skin.is_empty());
        fast.reduce(&target);
        let level = fast.finish();
        let mut plain = Work::build(&faces, &options).unwrap();
        plain.p_skin = (0..plain.pos.len() as u32).map(|p| plain.skin_of(p)).collect();
        plain.reduce(&target);
        let reference = plain.finish();
        assert_eq!(level.source_vertices, reference.source_vertices);
        assert_eq!(level.faces, reference.faces);
        assert_eq!(level.error.to_bits(), reference.error.to_bits());
        assert!(!level.faces[2].weights.is_empty());

        // One different joint or one partial weight is enough to need
        // the general path, even if it is the very last vertex.
        let weight = options.skin_weight;
        assert!(needs_skin_cost(&faces, f32::INFINITY));
        faces[2].joints.last_mut().unwrap()[0] = 18;
        assert!(needs_skin_cost(&faces, weight));
        assert!(!needs_skin_cost(&faces, 0.0));
        faces[2].joints.last_mut().unwrap()[0] = 17;
        faces[2].weights.last_mut().unwrap()[0] = 1.0 - f32::EPSILON;
        assert!(needs_skin_cost(&faces, weight));
        faces[2].weights.pop();
        assert!(!needs_skin_cost(&faces, weight));
    }

    #[test]
    fn every_vertex_comes_from_the_source() {
        let mut source = sphere([0.0; 3], 1.0, 32, 16);
        let count = source.positions.len();
        source.joints = (0..count).map(|i| [(i % 5) as u8, (i % 3) as u8, 0, 0]).collect();
        source.weights = (0..count).map(|i| [0.25 + (i % 4) as f32 * 0.125, 0.0, 0.0, 0.0]).collect();
        for (i, w) in source.weights.iter_mut().enumerate() {
            w[1] = 1.0 - w[0];
            // tell the vertices apart
            source.uvs[i][0] += i as f32 * 1e-4;
        }
        let vertex = |f: &MeshFace, i: usize| {
            (
                bits(f.positions[i]),
                bits(f.normals[i]),
                f.uvs[i].map(f32::to_bits),
                f.joints[i],
                f.weights[i].map(f32::to_bits),
            )
        };
        let known: HashSet<_> = (0..count).map(|i| vertex(&source, i)).collect();
        let source = [source];
        let level = &simplify(&source, &[count_only(triangles(&source) / 6)], &LodOptions::default())[0];
        assert_well_formed(level, &source);
        let face = &level.faces[0];
        assert_eq!(level.source_vertices.len(), 1);
        assert_eq!(level.source_vertices[0].len(), face.positions.len());
        assert_eq!(face.joints.len(), face.positions.len());
        assert_eq!(face.weights.len(), face.positions.len());
        for (i, &number) in level.source_vertices[0].iter().enumerate() {
            assert!(known.contains(&vertex(face, i)), "vertex {i} is not one of the source");
            assert_eq!(vertex(face, i), vertex(&source[0], number as usize));
        }
    }

    #[test]
    fn a_wrapped_neighbour_mark_keeps_the_same_faces_and_back_sides() {
        let front = plane(16);
        let mut back = front.clone();
        for normal in &mut back.normals {
            *normal = normal.map(|v| -v);
        }
        for triangle in back.indices.as_chunks_mut::<3>().0 {
            triangle.swap(1, 2);
        }
        let source = [front, MeshFace::default(), back, sphere([3.0, 0.0, 0.0], 0.5, 16, 8)];
        let options = LodOptions::default();
        let mut plain = Work::build(&source, &options).expect("two-sided sheet and sphere");
        let mut wrapped = Work::build(&source, &options).expect("same mesh");
        // The first attempt must discard old marks even if the previous
        // position was refused halfway through collecting its neighbours.
        wrapped.marker = u16::MAX;
        wrapped.marks.fill(1);
        for target in [count_only(512), count_only(128)] {
            plain.reduce(&target);
            wrapped.reduce(&target);
            let (a, b) = (plain.snapshot(), wrapped.snapshot());
            assert_ne!(wrapped.marker, u16::MAX);
            assert_well_formed(&b, &source);
            assert_eq!(a.faces, b.faces);
            assert_eq!(a.error.to_bits(), b.error.to_bits());
            assert_eq!(a.source_vertices, b.source_vertices);
            assert!(b.faces[1].indices.is_empty());
            assert!(!b.faces[0].indices.is_empty());
            assert_eq!(b.faces[0].indices.len(), b.faces[2].indices.len());
        }
    }

    #[test]
    fn source_numbers_are_local_to_each_material_even_across_an_empty_face() {
        let faces = [plane(8), MeshFace::default(), sphere([3.0, 0.0, 0.0], 1.0, 24, 12)];
        let levels = simplify(&faces, &[count_only(300), count_only(100)], &LodOptions::default());
        for level in levels {
            assert_eq!(level.source_vertices.len(), faces.len());
            assert!(level.source_vertices[1].is_empty());
            for ((face, order), source) in level.faces.iter().zip(&level.source_vertices).zip(&faces) {
                assert_eq!(order.len(), face.positions.len());
                for (i, &number) in order.iter().enumerate() {
                    assert_eq!(bits(face.positions[i]), bits(source.positions[number as usize]));
                }
            }
        }
        let empty = simplify(&[MeshFace::default()], &[count_only(1)], &LodOptions::default());
        assert!(empty[0].source_vertices.is_empty());
    }

    #[test]
    fn the_error_bound_stops_the_reduction() {
        let source = [sphere([0.0; 3], 1.0, 48, 24)];
        let drawn = source[0].indices.chunks(3).filter(|t| !degenerate(&source[0], t)).count();
        let bound = |max_error| LodTarget {
            max_triangles: 0,
            max_error,
        };
        let levels = simplify(&source, &[bound(0.0), bound(0.01)], &LodOptions::default());
        // nothing on a sphere is free
        assert_eq!(levels[0].triangles, drawn);
        assert!(
            levels[1].triangles < drawn / 2 && levels[1].triangles > 8,
            "{}",
            levels[1].triangles
        );
        assert!(levels[1].error <= 0.01);
        // not a number bounds like zero
        assert_eq!(simplify(&source, &[bound(f32::NAN)], &LodOptions::default())[0].triangles, drawn);
    }

    #[test]
    fn a_flat_area_costs_nothing() {
        let source = [plane(24)];
        let target = LodTarget {
            max_triangles: 0,
            max_error: 1e-4,
        };
        let level = &simplify(&source, &[target], &LodOptions::default())[0];
        assert!(level.triangles <= 32, "{}", level.triangles);
        assert!(level.triangles >= 2);
        // the outline did not move: the four corners are still there
        let kept: HashSet<_> = level.faces[0].positions.iter().map(|p| bits(*p)).collect();
        for corner in [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [1.0, 1.0, 0.0]] {
            assert!(kept.contains(&bits(corner)));
        }
    }

    #[test]
    fn the_texture_holds_the_surface_where_it_bends() {
        // A flat sheet whose texture folds along the middle: nothing but
        // the texture tells the two halves apart.
        let mut source = plane(20);
        for (uv, p) in source.uvs.iter_mut().zip(&source.positions) {
            *uv = [(p[0] - 0.5).abs(), p[1]];
        }
        let source = [source];
        let target = LodTarget {
            max_triangles: 0,
            max_error: 1e-3,
        };
        let level = &simplify(&source, &[target], &LodOptions::default())[0];
        assert!(level.triangles < 200, "{}", level.triangles);
        let face = &level.faces[0];
        for t in face.indices.as_chunks::<3>().0 {
            let x = [0, 1, 2].map(|k| face.positions[usize::from(t[k])][0]);
            let lo = x.iter().copied().fold(f32::INFINITY, f32::min);
            let hi = x.iter().copied().fold(0.0, f32::max);
            assert!(!(lo < 0.49 && hi > 0.51), "a triangle crosses the fold: {x:?}");
        }
    }

    #[test]
    fn a_flat_shaded_mesh_simplifies() {
        // every triangle with its own three vertices
        let smooth = sphere([0.0; 3], 1.0, 32, 16);
        let mut source = MeshFace::default();
        for t in smooth.indices.as_chunks::<3>().0 {
            for &i in t {
                source.indices.push(source.positions.len() as u16);
                source.positions.push(smooth.positions[usize::from(i)]);
                source.normals.push(smooth.normals[usize::from(t[0])]);
                source.uvs.push(smooth.uvs[usize::from(i)]);
            }
        }
        let source = [source];
        let level = &simplify(&source, &[count_only(120)], &LodOptions::default())[0];
        assert_well_formed(level, &source);
        assert!(level.triangles <= 120 && level.triangles > 60, "{}", level.triangles);
    }

    #[test]
    fn a_double_sided_shell_keeps_both_sides() {
        let front = grid(16, 16, |u, v| ([u, v, 0.2 * (u * 5.0).sin() * (v * 4.0).cos()], [0.0, 0.0, 1.0]));
        let mut back = front.clone();
        for t in back.indices.as_chunks_mut::<3>().0 {
            t.swap(1, 2);
        }
        let mut source = front;
        append(&mut source, &back);
        let source = [source];
        let quarter = triangles(&source) / 4;
        let level = &simplify(&source, &[count_only(quarter)], &LodOptions::default())[0];
        assert!(level.triangles <= quarter && level.triangles > 40, "{}", level.triangles);
        let mut sides: HashMap<[[u32; 3]; 3], u32> = HashMap::new();
        let face = &level.faces[0];
        for t in face.indices.as_chunks::<3>().0 {
            let mut p = [0, 1, 2].map(|k| bits(face.positions[usize::from(t[k])]));
            p.sort_unstable();
            *sides.entry(p).or_insert(0) += 1;
        }
        assert!(sides.values().all(|&n| n == 2));
    }

    fn bump(x: f32, y: f32) -> f32 {
        0.1 * (x * 9.0).sin() * (y * 7.0).cos()
    }

    #[test]
    fn two_materials_stay_joined() {
        // one sheet cut in two faces along x = 0.5
        let left = grid(12, 24, |u, v| ([u * 0.5, v, bump(u * 0.5, v)], [0.0, 0.0, 1.0]));
        let right = grid(12, 24, |u, v| ([0.5 + u * 0.5, v, bump(0.5 + u * 0.5, v)], [0.0, 0.0, 1.0]));
        let source = [left, right];
        let level = &simplify(&source, &[count_only(triangles(&source) / 8)], &LodOptions::default())[0];
        assert_well_formed(level, &source);
        assert!(level.faces.iter().all(|f| !f.indices.is_empty()));
        let on_cut = |face: &MeshFace| -> HashSet<[u32; 3]> {
            let used: HashSet<u16> = face.indices.iter().copied().collect();
            (0..face.positions.len())
                .filter(|&i| used.contains(&(i as u16)) && face.positions[i][0] == 0.5)
                .map(|i| bits(face.positions[i]))
                .collect()
        };
        let (a, b) = (on_cut(&level.faces[0]), on_cut(&level.faces[1]));
        assert!(a.len() >= 2 && a.len() < 25, "{}", a.len());
        assert_eq!(a, b, "the cut opened");
    }

    #[test]
    fn faces_on_their_own_grids_weld() {
        // the same cut, each face rounded to the 16-bit grid of its own box
        let mut left = grid(12, 24, |u, v| ([u * 0.5, v, bump(u * 0.5, v)], [0.0, 0.0, 1.0]));
        let mut right = grid(8, 24, |u, v| ([0.5 + u * 0.3, v, bump(0.5 + u * 0.3, v)], [0.0, 0.0, 1.0]));
        for face in [&mut left, &mut right] {
            let (mut lo, mut hi) = ([f32::INFINITY; 3], [f32::NEG_INFINITY; 3]);
            for p in &face.positions {
                for k in 0..3 {
                    lo[k] = lo[k].min(p[k]);
                    hi[k] = hi[k].max(p[k]);
                }
            }
            for p in &mut face.positions {
                for k in 0..3 {
                    let step = (hi[k] - lo[k]) / 65535.0;
                    p[k] = lo[k] + ((p[k] - lo[k]) / step).round() * step;
                }
            }
        }
        let source = [left, right];
        let work = Work::build(&source, &LodOptions::default()).expect("a mesh");
        // the 25 points of the cut are one position each
        assert_eq!(work.pos.len(), 13 * 25 + 9 * 25 - 25);
        // ... so that no edge along it is open
        let open = work.live.iter().filter(|&&p| work.p_open[p as usize] != 0).count();
        assert_eq!(open, 2 * 25 + 2 * (12 + 8) - 4 + 2);
    }

    #[test]
    fn detail_finer_than_a_neighbours_grid_is_not_welded() {
        // a small ring whose points all lie within a step of the large face's grid
        let large = plane(4);
        let tiny = grid(8, 1, |u, v| {
            let a = u * 5.0;
            (
                [1.0 + 2e-6 * a.cos() * (1.0 + v), 0.5 + 2e-6 * a.sin() * (1.0 + v), 0.0],
                [0.0, 0.0, 1.0],
            )
        });
        let points: HashSet<_> = tiny.positions.iter().map(|p| bits(*p)).collect();
        let source = [large, tiny];
        let work = Work::build(&source, &LodOptions::default()).expect("a mesh");
        // one point of the ring at most joined the large face
        assert!(work.pos.len() + 1 >= 25 + points.len(), "{} positions", work.pos.len());
    }

    #[test]
    fn material_slots_keep_their_index() {
        let body = sphere([0.0; 3], 1.0, 32, 16);
        let speck = sphere([0.0, 0.0, 1.05], 0.01, 6, 4);
        let source = [MeshFace::default(), body, speck];
        // (a part folds away in two passes, flat between them: a count the
        // second one is well past)
        let level = &simplify(&source, &[count_only(100)], &LodOptions::default())[0];
        assert_well_formed(level, &source);
        assert!(level.faces[0].indices.is_empty());
        assert!(!level.faces[1].indices.is_empty());
        // the speck went with its material; the slot is still there
        assert!(level.faces[2].indices.is_empty());
        assert!(level.triangles <= 100);
    }

    #[test]
    fn detached_specks_fold_away() {
        let mut source = sphere([0.0; 3], 1.0, 32, 16);
        for i in 0..40 {
            let a = i as f32 * 0.7;
            let n = [a.cos() * 0.8, a.sin() * 0.8, 0.6];
            append(&mut source, &sphere(n.map(|v| v * 1.03), 0.03, 6, 4));
        }
        let source = [source];
        // fewer triangles than a tetrahedron for each speck would take
        let level = &simplify(&source, &[count_only(100)], &LodOptions::default())[0];
        assert_well_formed(level, &source);
        assert!(level.triangles <= 100, "{}", level.triangles);
        // ... and the body kept most of them
        let face = &level.faces[0];
        let on_body = face
            .indices
            .as_chunks::<3>()
            .0
            .iter()
            .filter(|t| {
                t.iter()
                    .all(|&i| dot(face.positions[usize::from(i)], face.positions[usize::from(i)]) < 1.0001)
            })
            .count();
        assert!(on_body * 2 > level.triangles, "{on_body} of {}", level.triangles);
    }

    #[test]
    fn a_stored_scale_passes_through() {
        // a long shape stored in a unit cube: judged on its real proportions
        let mut source = sphere([0.0; 3], 0.5, 32, 16);
        source.normalized_scale = Some([20.0, 1.0, 1.0]);
        let source = [source];
        let level = &simplify(&source, &[count_only(100)], &LodOptions::default())[0];
        assert_well_formed(level, &source);
        assert!(level.triangles <= 100);
    }

    #[test]
    fn broken_input_comes_back_without_a_panic() {
        let targets = [count_only(10), count_only(0)];
        let options = LodOptions::default();
        assert_eq!(simplify(&[], &targets, &options).len(), 2);
        assert_eq!(simplify(&[MeshFace::default()], &targets, &options)[1].triangles, 0);

        let mut holes = sphere([0.0; 3], 1.0, 16, 8);
        holes.positions[5] = [f32::NAN, 0.0, 0.0];
        assert_eq!(simplify(&[holes.clone()], &targets, &options)[0].faces.len(), 1);
        holes.positions[5] = [f32::INFINITY, 0.0, 0.0];
        assert_eq!(simplify(&[holes], &targets, &options)[0].faces.len(), 1);

        let mut ragged = sphere([0.0; 3], 1.0, 16, 8);
        ragged.indices[4] = 60_000;
        ragged.indices.push(3);
        ragged.normals.truncate(7);
        ragged.uvs[9] = [f32::NAN, f32::INFINITY];
        ragged.joints = vec![[0; 4]; 3];
        let levels = simplify(std::slice::from_ref(&ragged), &targets, &options);
        let face = &levels[0].faces[0];
        assert!(levels[0].triangles <= 10);
        assert!(face.normals.is_empty() && face.joints.is_empty());
        assert!(face.indices.iter().all(|&i| usize::from(i) < face.positions.len()));

        let flat = MeshFace {
            positions: vec![[1.0, 1.0, 1.0]; 30],
            indices: (0..30).collect(),
            ..MeshFace::default()
        };
        assert_eq!(simplify(&[flat], &targets, &options)[0].faces.len(), 1);
        let wild = LodOptions {
            uv_weight: f32::NAN,
            skin_weight: f32::INFINITY,
            border_weight: -3.0,
            normal_weight: f32::NAN,
            normal_detail: f32::NAN,
            layers: true,
        };
        let levels = simplify(&[ragged], &targets, &wild);
        assert_eq!(levels.len(), 2);
        assert!(
            levels[1].faces[0]
                .indices
                .iter()
                .all(|&i| usize::from(i) < levels[1].faces[0].positions.len())
        );
    }

    /// The simplifier's shortcuts make the levels of the plain way: it holds
    /// each of them to that way itself in a test build, at every use (a
    /// collapse it passes over is tried and must be refused again, a skin
    /// read from the table is read again from the mesh, the normals are
    /// averaged both ways and compared to the bit; asking for memory ahead
    /// computes nothing). So every test of this module checks them, and
    /// this one checks that a shape made for them does take each: a rigged
    /// relief, and three sheets that leave one edge the same way round, so
    /// that the collapses along that edge, the only ones its points may
    /// do, take three triangles and are refused pass after pass.
    #[test]
    fn the_shortcuts_are_held_to_the_plain_way() {
        let mut source = relief(24, 6.0, 0.004);
        let count = source.positions.len();
        source.joints = (0..count).map(|i| [(i % 5) as u8, (i % 3) as u8, 0, 0]).collect();
        source.weights = (0..count)
            .map(|i| {
                let w = 0.25 + (i % 4) as f32 * 0.125;
                [w, 1.0 - w, 0.0, 0.0]
            })
            .collect();
        for turn in 0..3 {
            let (sin, cos) = (turn as f32 * std::f32::consts::TAU / 3.0).sin_cos();
            let sheet = grid(4, 20, |u, v| ([2.0 + u * 0.2 * cos, u * 0.2 * sin, v], [-sin, cos, 0.0]));
            append(&mut source, &sheet);
        }
        // (the sheets follow one joint: nothing but their shape holds them)
        source.joints.resize(source.positions.len(), [0; 4]);
        source.weights.resize(source.positions.len(), [1.0, 0.0, 0.0, 0.0]);
        let options = LodOptions {
            normal_detail: 0.2,
            ..LodOptions::default()
        };
        let before = HELD.with(std::cell::Cell::get);
        let levels = simplify(&[source.clone()], &[count_only(600), count_only(200), count_only(60)], &options);
        let after = HELD.with(std::cell::Cell::get);
        assert_eq!(levels.len(), 3);
        for level in &levels {
            assert_well_formed(level, std::slice::from_ref(&source));
        }
        let took: [u32; 4] = std::array::from_fn(|i| after[i] - before[i]);
        assert!(took[0] > 0, "no collapse refused for its fan was passed over: {took:?}");
        assert!(took[1] > 0, "no skin was read from the table: {took:?}");
        assert!(took[2] > 0, "no normal was averaged: {took:?}");
        if cfg!(target_arch = "x86_64") {
            assert!(took[3] > 0, "no memory was asked ahead: {took:?}");
        }
    }

    #[test]
    fn a_hub_of_thousands_of_triangles_stays_cheap() {
        // one point shared by every triangle, each with its own corner there
        let mut source = MeshFace::default();
        let count = 20_000usize;
        for i in 0..count {
            let (a, b) = (i as f32 * 0.001, (i + 1) as f32 * 0.001);
            source.indices.extend([0usize, 1, 2].map(|k| (i * 3 + k) as u16));
            source
                .positions
                .extend([[0.0; 3], [a.cos(), a.sin(), a * 0.1], [b.cos(), b.sin(), b * 0.1]]);
            source.uvs.extend([[i as f32, 0.0], [a, 1.0], [b, 1.0]]);
        }
        let source = [source];
        let start = std::time::Instant::now();
        let levels = simplify(&source, &[count_only(1000), count_only(0)], &LodOptions::default());
        assert_well_formed(&levels[0], &source);
        assert!(start.elapsed().as_secs() < 20);
    }
}

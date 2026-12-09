//! The layers of what avatars wear, counted on request from the test bar
//! of the levels of detail (app/lod_repair_bar.rs,
//! `AURORA_LOD_REPAIR_BAR`): a face of a rigged mesh that lies on another
//! one, a few millimetres over it or at the same place, as the tattoo and
//! effect layers of a mesh body lie on its skin. Each costs its triangles
//! once more and, blended, its pixels in the blended pass, even where its
//! texture is clear. Nothing is drawn differently: the count tells what
//! leaving the empty ones out, or merging the others into the face under
//! them, would save, before anything is built for it.
//!
//! The rigged meshes of every avatar present are posed on the processor
//! as their skeletons pose them now (the high levels as uploaded, the
//! faces drawn now). A blended or cut-out face is a layer when nearly all
//! of its vertices are within [`NEAR`] of the surface of other faces that
//! are at least as opaque (`lying`); it is then classed by what merging
//! it would take (`Kind`), its texture read once at a small size for its
//! most opaque texel. What is not rigged and the system body neither
//! count nor carry layers, and a layer over a face that is not drawn is
//! not one.
//!
//! A trial (app/lod_layers_trial.rs) can then hide the layers found empty
//! or able to merge (`Off`, `Scene::hide_layers`), to measure what
//! drawing them costs: the picture is wrong meanwhile, a skin without
//! its layers.

use super::meshes::MeshView;
use super::textures::{self, PreviewSource};
use super::worn_cover::{attachment_name, attachment_root, joint_matrices, posed};
use super::{GeomKey, Pass, Scene, texture_cache};
use crate::world::World;
use glam::{Mat4, Vec2, Vec3};
use rayon::prelude::*;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::Instant;
use uuid::Uuid;

/// How far from the surface of another face a vertex still lies on it, in
/// metres: the layers of mesh bodies are a fraction of a millimetre to a
/// few millimetres apart, fitted clothes further.
pub const NEAR: f32 = 0.005;
/// The share of the vertices of a face that have to lie on other faces
/// for it to be a layer, and of those whose texture coordinates have to
/// be the ones under them for both to share them.
const SHARE: f32 = 0.9;
/// Vertices of a face that are looked at, evenly taken.
const SAMPLES: usize = 2000;
/// Texture coordinates this close are the same (4 texels of 1024).
const UV_NEAR: f32 = 0.004;
/// Under this opacity nothing of a face shows (`classify_alpha`'s 12).
const CLEAR: f32 = 12.5 / 255.0;
/// The side its texture is read at for that, in pixels.
const TEXTURE_SIDE: u32 = 512;
/// Side of the cells the looked-at vertices are filed in, in metres, and
/// the most cells along an axis (larger cells beyond).
const CELL: f32 = 2.0 * NEAR;
const CELLS: usize = 96;
/// Attachments named in the log for each avatar: those with the most
/// layers.
const NAMED: usize = 8;
/// Upper bounds of the gaps the layers are counted by, in metres.
pub const GAPS: [f32; 4] = [0.0005, 0.0015, 0.003, NEAR];

/// What of a face decides how it could be merged.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Look {
    pub pass: Pass,
    /// A glTF material, else a Blinn-Phong face.
    pub pbr: bool,
    /// It has a normal or a specular map of its own.
    pub maps: bool,
    /// Its gloss shows where its texture is clear (`legacy_glare`).
    pub glare: bool,
    pub glow: bool,
    /// Its texture is animated.
    pub animated: bool,
    /// The most opaque texel of its texture, times its face alpha; None
    /// when the texture could not be read.
    pub opacity: Option<f32>,
}

/// A drawn face, as posed.
#[derive(Clone, Debug, Default)]
pub struct Face {
    pub positions: Vec<Vec3>,
    /// Empty without texture coordinates.
    pub uvs: Vec<Vec2>,
    pub indices: Vec<u32>,
    pub pass: Pass,
}

/// What a layer lies on.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Lying {
    /// The face most of its vertices lie on.
    pub base: usize,
    /// The median distance of its vertices to what they lie on, in metres.
    pub gap: f32,
    /// It has the texture coordinates of what is under it.
    pub same_uv: bool,
}

/// How opaque a pass is: a face lies on faces at least as opaque as it.
fn rank(pass: Pass) -> Option<u8> {
    match pass {
        Pass::Opaque | Pass::OpaqueTwoSided => Some(2),
        Pass::Mask | Pass::MaskTwoSided => Some(1),
        Pass::Blend => Some(0),
        Pass::Hidden => None,
    }
}

struct Hit {
    rank: u8,
    gap: f32,
    face: u32,
    same_uv: bool,
}

struct Sample {
    face: u32,
    rank: u8,
    at: Vec3,
    uv: Option<Vec2>,
    hit: Option<Hit>,
}

/// The looked-at vertices by cell, to find those near a triangle.
struct Grid {
    lo: Vec3,
    cell: f32,
    dims: [usize; 3],
    /// Where the vertices of each cell start in `items`, and one more.
    starts: Vec<u32>,
    items: Vec<u32>,
}

impl Grid {
    fn new(samples: &[Sample]) -> Grid {
        let (mut lo, mut hi) = (Vec3::MAX, Vec3::MIN);
        for s in samples {
            lo = lo.min(s.at);
            hi = hi.max(s.at);
        }
        let cell = ((hi - lo).max_element() / CELLS as f32).max(CELL);
        let dims = ((hi - lo) / cell).to_array().map(|d| d as usize + 1);
        let mut grid = Grid {
            lo,
            cell,
            dims,
            starts: vec![0; dims[0] * dims[1] * dims[2] + 1],
            items: vec![0; samples.len()],
        };
        let cells: Vec<usize> = samples
            .iter()
            .map(|s| {
                let c = ((s.at - lo) / cell).to_array();
                let c = [0, 1, 2].map(|axis| (c[axis] as usize).min(dims[axis] - 1));
                grid.index(c[0], c[1], c[2])
            })
            .collect();
        for &c in &cells {
            grid.starts[c + 1] += 1;
        }
        for c in 1..grid.starts.len() {
            grid.starts[c] += grid.starts[c - 1];
        }
        let mut next = grid.starts.clone();
        for (s, &c) in cells.iter().enumerate() {
            grid.items[next[c] as usize] = s as u32;
            next[c] += 1;
        }
        grid
    }

    fn index(&self, x: usize, y: usize, z: usize) -> usize {
        (z * self.dims[1] + y) * self.dims[0] + x
    }

    /// The cells a box touches: the first and the last along each axis;
    /// None when it touches none.
    fn range(&self, lo: Vec3, hi: Vec3) -> Option<([usize; 3], [usize; 3])> {
        let first = ((lo - self.lo) / self.cell).floor().to_array();
        let last = ((hi - self.lo) / self.cell).floor().to_array();
        let (mut a, mut b) = ([0; 3], [0; 3]);
        for axis in 0..3 {
            if last[axis] < 0.0 || first[axis] >= self.dims[axis] as f32 {
                return None;
            }
            a[axis] = first[axis].max(0.0) as usize;
            b[axis] = (last[axis] as usize).min(self.dims[axis] - 1);
        }
        Some((a, b))
    }
}

/// The point of the triangle `a b c` nearest to `p`, and its weights on
/// the three corners.
fn nearest(p: Vec3, a: Vec3, b: Vec3, c: Vec3) -> (Vec3, [f32; 3]) {
    let (ab, ac, ap) = (b - a, c - a, p - a);
    let (d1, d2) = (ab.dot(ap), ac.dot(ap));
    if d1 <= 0.0 && d2 <= 0.0 {
        return (a, [1.0, 0.0, 0.0]);
    }
    let bp = p - b;
    let (d3, d4) = (ab.dot(bp), ac.dot(bp));
    if d3 >= 0.0 && d4 <= d3 {
        return (b, [0.0, 1.0, 0.0]);
    }
    let vc = d1 * d4 - d3 * d2;
    if vc <= 0.0 && d1 >= 0.0 && d3 <= 0.0 {
        let v = d1 / (d1 - d3);
        return (a + ab * v, [1.0 - v, v, 0.0]);
    }
    let cp = p - c;
    let (d5, d6) = (ab.dot(cp), ac.dot(cp));
    if d6 >= 0.0 && d5 <= d6 {
        return (c, [0.0, 0.0, 1.0]);
    }
    let vb = d5 * d2 - d1 * d6;
    if vb <= 0.0 && d2 >= 0.0 && d6 <= 0.0 {
        let w = d2 / (d2 - d6);
        return (a + ac * w, [1.0 - w, 0.0, w]);
    }
    let va = d3 * d6 - d5 * d4;
    if va <= 0.0 && d4 - d3 >= 0.0 && d5 - d6 >= 0.0 {
        let w = (d4 - d3) / ((d4 - d3) + (d5 - d6));
        return (b + (c - b) * w, [0.0, 1.0 - w, w]);
    }
    let all = 1.0 / (va + vb + vc);
    let (v, w) = (vb * all, vc * all);
    (a + ab * v + ac * w, [1.0 - v - w, v, w])
}

/// For each face, what it lies on when it is a layer: a blended or
/// cut-out face of which [`SHARE`] of the vertices looked at are within
/// [`NEAR`] of the surface of other faces at least as opaque. Of two
/// faces that lie on each other, the one with the fewer triangles is the
/// layer.
pub fn lying(faces: &[Face]) -> Vec<Option<Lying>> {
    let mut samples: Vec<Sample> = Vec::new();
    let mut spans = Vec::with_capacity(faces.len());
    for (fi, face) in faces.iter().enumerate() {
        let start = samples.len();
        if let Some(rank @ 0..=1) = rank(face.pass) {
            let step = face.positions.len().div_ceil(SAMPLES).max(1);
            for vi in (0..face.positions.len()).step_by(step) {
                let at = face.positions[vi];
                if at.is_finite() {
                    samples.push(Sample {
                        face: fi as u32,
                        rank,
                        at,
                        uv: face.uvs.get(vi).copied(),
                        hit: None,
                    });
                }
            }
        }
        spans.push(start..samples.len());
    }
    if samples.is_empty() {
        return vec![None; faces.len()];
    }
    let grid = Grid::new(&samples);
    for (fi, face) in faces.iter().enumerate() {
        let Some(rank) = rank(face.pass) else {
            continue;
        };
        for t in face.indices.as_chunks::<3>().0 {
            let [Some(a), Some(b), Some(c)] = t.map(|i| face.positions.get(i as usize).copied()) else {
                continue;
            };
            if !(a.is_finite() && b.is_finite() && c.is_finite()) {
                continue;
            }
            let (lo, hi) = (a.min(b).min(c) - NEAR, a.max(b).max(c) + NEAR);
            let Some((first, last)) = grid.range(lo, hi) else {
                continue;
            };
            for z in first[2]..=last[2] {
                for y in first[1]..=last[1] {
                    let row = grid.index(first[0], y, z);
                    let (from, to) = (grid.starts[row] as usize, grid.starts[row + last[0] - first[0] + 1] as usize);
                    for &s in &grid.items[from..to] {
                        let sample = &mut samples[s as usize];
                        if sample.face == fi as u32 || rank < sample.rank {
                            continue;
                        }
                        let p = sample.at;
                        if p.cmplt(lo).any() || p.cmpgt(hi).any() {
                            continue;
                        }
                        let (on, weights) = nearest(p, a, b, c);
                        let gap = p.distance(on);
                        if gap.is_nan() || gap > NEAR {
                            continue;
                        }
                        // the most opaque face in reach, then the nearest
                        if sample
                            .hit
                            .as_ref()
                            .is_some_and(|h| rank < h.rank || (rank == h.rank && gap >= h.gap))
                        {
                            continue;
                        }
                        let under = t.map(|i| face.uvs.get(i as usize).copied());
                        let same_uv = match (sample.uv, under) {
                            (Some(uv), [Some(ua), Some(ub), Some(uc)]) => {
                                let apart = uv - (ua * weights[0] + ub * weights[1] + uc * weights[2]);
                                // (a whole repeat apart is the same texel)
                                (apart - apart.round()).abs().max_element() <= UV_NEAR
                            }
                            _ => false,
                        };
                        sample.hit = Some(Hit {
                            rank,
                            gap,
                            face: fi as u32,
                            same_uv,
                        });
                    }
                }
            }
        }
    }
    let mut found: Vec<Option<Lying>> = spans
        .into_iter()
        .map(|span| {
            let looked = &samples[span];
            let hits: Vec<&Hit> = looked.iter().filter_map(|s| s.hit.as_ref()).collect();
            if hits.is_empty() || (hits.len() as f32) < SHARE * looked.len() as f32 {
                return None;
            }
            let mut bases: Vec<u32> = hits.iter().map(|h| h.face).collect();
            bases.sort_unstable();
            let base = bases.chunk_by(|a, b| a == b).max_by_key(|run| run.len())?[0];
            let mut gaps: Vec<f32> = hits.iter().map(|h| h.gap).collect();
            gaps.sort_by(f32::total_cmp);
            let same = hits.iter().filter(|h| h.same_uv).count();
            Some(Lying {
                base: base as usize,
                gap: gaps[gaps.len() / 2],
                same_uv: same as f32 >= SHARE * hits.len() as f32,
            })
        })
        .collect();
    for a in 0..found.len() {
        let Some(b) = found[a].map(|l| l.base) else {
            continue;
        };
        if b > a && found[b].is_some_and(|l| l.base == a) {
            let under = if faces[a].indices.len() >= faces[b].indices.len() { a } else { b };
            found[under] = None;
        }
    }
    found
}

/// What merging a layer into the face under it would take.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// Nothing of it shows: it could be left out as it is.
    Empty,
    /// Its texture could not be read: empty or not is not known.
    Unread,
    /// Its texture, or the one under it, is animated: no merging.
    Animated,
    /// One is a glTF material and the other a Blinn-Phong face: no merging.
    Mixed,
    /// It does not have the texture coordinates of what is under it.
    OtherUv,
    /// It glows: merging it takes an emission map.
    Glow,
    /// Its colour and its normal and specular maps, or its gloss, merge.
    Maps,
    /// Its colour alone merges.
    Plain,
}

pub const KINDS: usize = 8;

/// The kind of a layer that looks like `layer` over a face that looks
/// like `base`.
pub fn kind(layer: &Look, base: &Look, same_uv: bool) -> Kind {
    match layer.opacity {
        None => return Kind::Unread,
        Some(opacity) if opacity <= CLEAR && !layer.glare && !layer.glow => return Kind::Empty,
        Some(_) => {}
    }
    if layer.animated || base.animated {
        Kind::Animated
    } else if layer.pbr != base.pbr {
        Kind::Mixed
    } else if !same_uv {
        Kind::OtherUv
    } else if layer.glow {
        Kind::Glow
    } else if layer.maps || layer.glare {
        Kind::Maps
    } else {
        Kind::Plain
    }
}

/// Faces, their triangles and their surface in square metres.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Tally {
    pub faces: u32,
    pub triangles: u32,
    pub area: f32,
}

impl Tally {
    /// A face as posed.
    fn of(face: &Face) -> Tally {
        let mut tally = Tally {
            faces: 1,
            ..Tally::default()
        };
        for t in face.indices.as_chunks::<3>().0 {
            if let [Some(a), Some(b), Some(c)] = t.map(|i| face.positions.get(i as usize).copied()) {
                let area = 0.5 * (b - a).cross(c - a).length();
                if area.is_finite() {
                    tally.triangles += 1;
                    tally.area += area;
                }
            }
        }
        tally
    }

    pub fn add(&mut self, other: &Tally) {
        self.faces += other.faces;
        self.triangles += other.triangles;
        self.area += other.area;
    }
}

/// The count of an avatar, of one of its attachments or of all avatars.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Layers {
    /// Every face drawn of its rigged meshes, and the blended ones.
    pub drawn: Tally,
    pub blended: Tally,
    /// Its layers, by `Kind`.
    pub kinds: [Tally; KINDS],
    /// Those that merge (`Kind::Maps`, `Kind::Plain`) by what they lie
    /// on: a blended face, a cut-out one, an opaque one.
    pub onto: [Tally; 3],
    /// Its layers by their gap: under each of [`GAPS`].
    pub gaps: [u32; 4],
}

impl Layers {
    pub fn add(&mut self, other: &Layers) {
        self.drawn.add(&other.drawn);
        self.blended.add(&other.blended);
        for (mine, theirs) in self.kinds.iter_mut().zip(&other.kinds) {
            mine.add(theirs);
        }
        for (mine, theirs) in self.onto.iter_mut().zip(&other.onto) {
            mine.add(theirs);
        }
        for (mine, theirs) in self.gaps.iter_mut().zip(&other.gaps) {
            *mine += theirs;
        }
    }

    pub fn of(&self, kind: Kind) -> Tally {
        self.kinds[kind as usize]
    }

    /// All its layers.
    pub fn layers(&self) -> Tally {
        let mut all = Tally::default();
        for kind in &self.kinds {
            all.add(kind);
        }
        all
    }

    /// Its layers that merge into the face under them.
    pub fn merging(&self) -> Tally {
        let mut merging = self.of(Kind::Maps);
        merging.add(&self.of(Kind::Plain));
        merging
    }

    /// One more face, with its kind, the pass of what it lies on and its
    /// gap when it is a layer.
    fn count(&mut self, size: &Tally, pass: Pass, layer: Option<(Kind, Pass, f32)>) {
        self.drawn.add(size);
        if pass == Pass::Blend {
            self.blended.add(size);
        }
        let Some((kind, under, gap)) = layer else {
            return;
        };
        self.kinds[kind as usize].add(size);
        if matches!(kind, Kind::Maps | Kind::Plain) {
            self.onto[usize::from(rank(under).unwrap_or(0))].add(size);
        }
        let bin = GAPS.iter().position(|&most| gap <= most).unwrap_or(GAPS.len() - 1);
        self.gaps[bin] += 1;
    }

    /// The count as the log writes it.
    fn text(&self) -> String {
        let tally = |t: Tally| format!("{}/{}/{:.2}", t.faces, t.triangles, t.area);
        let layers = self.layers();
        format!(
            "drawn {}, of which blended {}; layers {} ({:.1} % of the triangles drawn): empty {}, merging by colour {}, merging with their maps {}, \
             glowing {}, other texture coordinates {}, other material system {}, animated {}, texture not read {}; \
             the merging ones lie on opaque {}, cut-out {}, blended {}; \
             gaps up to 0.5 mm {}, 1.5 mm {}, 3 mm {}, 5 mm {}",
            tally(self.drawn),
            tally(self.blended),
            tally(layers),
            100.0 * layers.triangles as f32 / self.drawn.triangles.max(1) as f32,
            tally(self.of(Kind::Empty)),
            tally(self.of(Kind::Plain)),
            tally(self.of(Kind::Maps)),
            tally(self.of(Kind::Glow)),
            tally(self.of(Kind::OtherUv)),
            tally(self.of(Kind::Mixed)),
            tally(self.of(Kind::Animated)),
            tally(self.of(Kind::Unread)),
            tally(self.onto[2]),
            tally(self.onto[1]),
            tally(self.onto[0]),
            self.gaps[0],
            self.gaps[1],
            self.gaps[2],
            self.gaps[3]
        )
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct AttachmentLayers {
    pub name: String,
    pub layers: Layers,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct AvatarLayers {
    pub distance: f32,
    /// Rigged meshes counted, and those left out (not loaded yet, or
    /// without a readable high level).
    pub meshes: u32,
    pub left_out: u32,
    pub layers: Layers,
    /// Those with layers, the most triangles in layers first.
    pub attachments: Vec<AttachmentLayers>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Report {
    pub avatars: Vec<AvatarLayers>,
    /// Textures of layers read, and those that could not be.
    pub textures: (u32, u32),
    pub seconds: f32,
    /// The faces of the layers that are empty or merge, as an object of
    /// the scene and the number of its face: what a trial hides
    /// (`Scene::set_layers_off`).
    pub off: Vec<(u32, u8)>,
}

impl Report {
    pub fn total(&self) -> Layers {
        let mut total = Layers::default();
        for a in &self.avatars {
            total.add(&a.layers);
        }
        total
    }

    /// Avatars with at least one layer, and with one that is empty or
    /// merges.
    pub fn with_layers(&self) -> (usize, usize) {
        let any = |a: &&AvatarLayers| a.layers.layers().faces > 0;
        let useful = |a: &&AvatarLayers| a.layers.of(Kind::Empty).faces + a.layers.merging().faces > 0;
        (self.avatars.iter().filter(any).count(), self.avatars.iter().filter(useful).count())
    }

    /// The count in the log, an avatar a line and its attachments below.
    pub fn log(&self) {
        log::info!(
            "worn layers: each count is faces/triangles/square metres; a layer is a blended or cut-out face within {} mm of faces at least as opaque",
            NEAR * 1000.0
        );
        for (i, a) in self.avatars.iter().enumerate() {
            log::info!(
                "worn layers: avatar {} of {}, {:.1} m away, {} rigged meshes ({} left out): {}",
                i + 1,
                self.avatars.len(),
                a.distance,
                a.meshes,
                a.left_out,
                a.layers.text()
            );
            for part in a.attachments.iter().take(NAMED) {
                log::info!("worn layers:   '{}': {}", part.name, part.layers.text());
            }
        }
        let (any, useful) = self.with_layers();
        log::info!(
            "worn layers: {} avatars in {:.1} s ({} with layers, {} with an empty or a merging one; {} textures read, {} not): {}",
            self.avatars.len(),
            self.seconds,
            any,
            useful,
            self.textures.0,
            self.textures.1,
            self.total().text()
        );
    }
}

/// A count under way on its own thread.
pub struct Count {
    rx: mpsc::Receiver<Report>,
    pub avatars: usize,
}

impl Count {
    /// Its report once it has one: `Some(None)` when its thread ended
    /// without one.
    pub fn poll(&self) -> Option<Option<Report>> {
        match self.rx.try_recv() {
            Ok(report) => Some(Some(report)),
            Err(mpsc::TryRecvError::Empty) => None,
            Err(mpsc::TryRecvError::Disconnected) => Some(None),
        }
    }
}

/// A face drawn of a rigged mesh.
struct Drawn {
    te: usize,
    look: Look,
    tex: Uuid,
    alpha: f32,
}

/// A rigged mesh an avatar wears, as drawn now.
struct Worn {
    /// Its object in the scene.
    object: u32,
    mesh: MeshView,
    faces: Vec<Drawn>,
    /// Its attachment, in `Wearer::attachments`.
    attachment: usize,
}

struct Wearer {
    distance: f32,
    /// The matrices of its skeleton now.
    palette: Vec<Mat4>,
    worn: Vec<Worn>,
    attachments: Vec<String>,
    /// Rigged meshes it wears that could not be read (still loading).
    left_out: u32,
}

/// A face of a wearer once posed and looked at: what the count keeps.
struct Seen {
    /// Its object in the scene and the number of the face.
    face: (u32, u8),
    look: Look,
    tex: Uuid,
    alpha: f32,
    attachment: usize,
    size: Tally,
    lying: Option<Lying>,
}

/// The faces of a wearer's meshes, posed and looked at, and the meshes
/// that could not be read.
fn seen(wearer: &Wearer, rig: &super::anim::Rig) -> (Vec<Seen>, u32) {
    let (mut faces, mut drawn, mut left_out) = (Vec::new(), Vec::new(), wearer.left_out);
    for worn in &wearer.worn {
        let decoded = worn
            .mesh
            .lod_section(3)
            .and_then(|section| aurora_assets::decode_mesh_lod(section).ok());
        let (Some(decoded), Some(skin)) = (decoded, worn.mesh.skin.as_deref()) else {
            left_out += 1;
            continue;
        };
        let joints = joint_matrices(skin, rig, &wearer.palette);
        let before = faces.len();
        for d in &worn.faces {
            let Some(face) = decoded.get(d.te).filter(|f| !f.is_empty()) else {
                continue;
            };
            let Some(positions) = posed(face, &joints) else {
                continue;
            };
            let uvs = if face.uvs.len() == positions.len() {
                face.uvs.iter().map(|uv| Vec2::from_array(*uv)).collect()
            } else {
                Vec::new()
            };
            faces.push(Face {
                positions,
                uvs,
                indices: face.indices.iter().map(|&i| u32::from(i)).collect(),
                pass: d.look.pass,
            });
            drawn.push((d, worn));
        }
        if faces.len() == before {
            left_out += 1;
        }
    }
    let found = lying(&faces);
    let seen = faces
        .iter()
        .zip(drawn)
        .zip(found)
        .map(|((face, (d, worn)), lying)| Seen {
            face: (worn.object, d.te as u8),
            look: d.look,
            tex: d.tex,
            alpha: d.alpha,
            attachment: worn.attachment,
            size: Tally::of(face),
            lying,
        })
        .collect();
    (seen, left_out)
}

/// The most opaque texel of a texture, read at [`TEXTURE_SIDE`] at most:
/// None when it cannot be read.
fn most_opaque(mut source: PreviewSource, id: Uuid) -> Option<f32> {
    if textures::is_builtin_transparent(&id) {
        return Some(0.0);
    }
    if let (Some(decoded), Some((width, height))) = (source.decoded, source.size) {
        source.decoded = Some(decoded.max(texture_cache::discard_for_side(width, height, TEXTURE_SIDE)));
    }
    let image = source.bake_image(id)?;
    let most = image.rgba.as_chunks::<4>().0.iter().map(|texel| texel[3]).max()?;
    Some(f32::from(most) / 255.0)
}

fn count(wearers: &[Wearer], sources: &HashMap<Uuid, PreviewSource>, cache_dir: &Path, rig: &super::anim::Rig) -> Report {
    let start = Instant::now();
    let seen: Vec<(Vec<Seen>, u32)> = wearers.par_iter().map(|wearer| seen(wearer, rig)).collect();
    // the textures of the layers, each read once
    let mut wanted: Vec<Uuid> = seen
        .iter()
        .flat_map(|(faces, _)| faces.iter().filter(|f| f.lying.is_some()).map(|f| f.tex))
        .collect();
    wanted.sort_unstable();
    wanted.dedup();
    let opacity: HashMap<Uuid, Option<f32>> = wanted
        .par_iter()
        .map(|id| {
            let source = sources.get(id).cloned().map(|source| source.with_files(cache_dir, id));
            (*id, source.and_then(|source| most_opaque(source, *id)))
        })
        .collect();
    let read = opacity.values().filter(|o| o.is_some()).count() as u32;
    let mut off = Vec::new();
    let avatars = wearers
        .iter()
        .zip(&seen)
        .map(|(wearer, (faces, left_out))| {
            let mut total = Layers::default();
            let mut parts = vec![Layers::default(); wearer.attachments.len()];
            for face in faces {
                let layer = face.lying.and_then(|lying| {
                    let base = faces.get(lying.base)?;
                    let look = Look {
                        opacity: opacity.get(&face.tex).copied().flatten().map(|o| o * face.alpha),
                        ..face.look
                    };
                    Some((kind(&look, &base.look, lying.same_uv), base.look.pass, lying.gap))
                });
                if matches!(layer, Some((Kind::Empty | Kind::Maps | Kind::Plain, ..))) {
                    off.push(face.face);
                }
                total.count(&face.size, face.look.pass, layer);
                if let Some(part) = parts.get_mut(face.attachment) {
                    part.count(&face.size, face.look.pass, layer);
                }
            }
            let mut attachments: Vec<AttachmentLayers> = wearer
                .attachments
                .iter()
                .zip(parts)
                .filter(|(_, layers)| layers.layers().faces > 0)
                .map(|(name, layers)| AttachmentLayers {
                    name: name.clone(),
                    layers,
                })
                .collect();
            attachments.sort_by_key(|a| std::cmp::Reverse(a.layers.layers().triangles));
            AvatarLayers {
                distance: wearer.distance,
                meshes: (wearer.worn.len() as u32 + wearer.left_out).saturating_sub(*left_out),
                left_out: *left_out,
                layers: total,
                attachments,
            }
        })
        .collect();
    Report {
        avatars,
        textures: (read, wanted.len() as u32 - read),
        seconds: start.elapsed().as_secs_f32(),
        off,
    }
}

/// The faces a trial hides: those of the layers the last count found
/// empty or able to merge, and whether they are hidden now. A face is
/// named by its object's place in the scene, which another object may
/// take once it is gone: a trial is short, and a new count names them
/// again.
#[derive(Default)]
pub struct Off {
    faces: HashSet<(u32, u8)>,
    hidden: bool,
    /// Texture slots whose faces are to be classed again, for the next
    /// sync: those of the faces that were just hidden or shown.
    pub(super) slots: Vec<u32>,
}

impl Off {
    /// Face `te` of object `idx` is not drawn now.
    pub(super) fn hides(&self, idx: usize, te: u8) -> bool {
        self.hidden && u32::try_from(idx).is_ok_and(|idx| self.faces.contains(&(idx, te)))
    }

    pub fn len(&self) -> usize {
        self.faces.len()
    }

    pub fn is_empty(&self) -> bool {
        self.faces.is_empty()
    }
}

impl Scene {
    /// The avatar `avatar`, `distance` from the camera, with the rigged
    /// meshes it wears as they are drawn now, and in `sources` the
    /// textures of its faces that can be layers; None when it wears none.
    fn layered(&self, world: &World, avatar: usize, distance: f32, sources: &mut HashMap<Uuid, PreviewSource>) -> Option<Wearer> {
        let palette = self.skeleton_now(world, avatar)?;
        let (mut roots, mut attachments, mut worn, mut left_out) = (Vec::new(), Vec::new(), Vec::new(), 0);
        for (idx, g) in self.gpu.iter().enumerate() {
            if g.owner_avatar != Some(avatar) || !g.rigged || g.hud || g.is_avatar {
                continue;
            }
            let animation = world.objects.get(idx).and_then(|o| o.tex_anim);
            let faces: Vec<Drawn> = g
                .faces
                .iter()
                .filter(|f| f.pass != Pass::Hidden)
                .map(|f| Drawn {
                    te: usize::from(f.te_index),
                    look: Look {
                        pass: f.pass,
                        pbr: f.pbr_alpha.is_some(),
                        maps: !f.aux_tex[0].is_nil() || !f.aux_tex[1].is_nil(),
                        glare: f.legacy_glare,
                        glow: f.glow && !f.rez_glow,
                        animated: animation.is_some_and(|a| super::tex_anim_targets(a.face, usize::from(f.te_index))),
                        opacity: None,
                    },
                    tex: f.tex_id,
                    alpha: f.te_alpha,
                })
                .collect();
            if faces.is_empty() {
                // (nothing of it is drawn: nothing to count)
                continue;
            }
            let view = match g.geom {
                Some(GeomKey::Mesh { id, .. }) => self.meshes.view(&id),
                _ => None,
            };
            // (a face whose texture has not come counts as opaque until
            // then: not read before it is known)
            let Some(mesh) = view.filter(|v| g.tex_known && v.skin.as_ref().is_some_and(|s| !s.joint_names.is_empty())) else {
                left_out += 1;
                continue;
            };
            for face in faces.iter().filter(|f| matches!(rank(f.look.pass), Some(0..=1))) {
                sources
                    .entry(face.tex)
                    .or_insert_with(|| self.textures.preview_source_unnamed(&face.tex));
            }
            let root = attachment_root(world, idx);
            let attachment = roots.iter().position(|r| *r == root).unwrap_or_else(|| {
                roots.push(root);
                attachments.push(attachment_name(world, root));
                roots.len() - 1
            });
            worn.push(Worn {
                object: idx as u32,
                mesh,
                faces,
                attachment,
            });
        }
        (!worn.is_empty()).then_some(Wearer {
            distance,
            palette,
            worn,
            attachments,
            left_out,
        })
    }

    /// Starts counting the layers of what every avatar present wears, the
    /// nearest to `eye` first, on a thread of its own: None when none of
    /// them wears a rigged mesh.
    pub fn count_worn_layers(&self, world: &World, eye: Vec3) -> Option<Count> {
        let mut present: Vec<(f32, usize)> = self
            .gpu
            .iter()
            .enumerate()
            .filter(|(_, g)| g.is_avatar)
            .map(|(idx, g)| (g.center.distance(eye), idx))
            .collect();
        present.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut sources = HashMap::new();
        let wearers: Vec<Wearer> = present
            .into_iter()
            .filter_map(|(distance, avatar)| self.layered(world, avatar, distance, &mut sources))
            .collect();
        if wearers.is_empty() {
            return None;
        }
        let avatars = wearers.len();
        let rig = self.avatar_lib.rig.clone();
        let cache_dir: PathBuf = self.textures.cache_dir().to_owned();
        let (tx, rx) = mpsc::channel();
        std::thread::Builder::new()
            .name("worn-layers".to_owned())
            .spawn(move || {
                let _ = tx.send(count(&wearers, &sources, &cache_dir, &rig));
            })
            .ok()?;
        Some(Count { rx, avatars })
    }

    /// The texture slots of the faces a trial hides, as they are drawn
    /// now, for `Off::slots`.
    fn layers_off_slots(&self) -> Vec<u32> {
        let mut slots: Vec<u32> = self
            .layers_off
            .faces
            .iter()
            .filter_map(|&(idx, te)| self.gpu.get(idx as usize)?.faces.iter().find(|f| f.te_index == te))
            .map(|f| f.base_slot)
            .collect();
        slots.sort_unstable();
        slots.dedup();
        slots
    }

    /// Of the faces a trial hides, those that are not drawn now, and those
    /// still in the scene: all of them in a turn that hides them, none in
    /// the others, which the trial writes to the log to be checked.
    pub fn layers_hidden_now(&self) -> (usize, usize) {
        let faces = self
            .layers_off
            .faces
            .iter()
            .filter_map(|&(idx, te)| self.gpu.get(idx as usize)?.faces.iter().find(|f| f.te_index == te));
        faces.fold((0, 0), |(hidden, found), f| {
            (hidden + usize::from(f.pass == Pass::Hidden), found + 1)
        })
    }

    /// The faces a trial may hide from now on (`Report::off`), shown
    /// until `hide_layers`: those of the count before are shown again.
    pub fn set_layers_off(&mut self, faces: &[(u32, u8)]) {
        self.hide_layers(false);
        self.layers_off.faces = faces.iter().copied().collect();
    }

    /// Hide the layers the last count found empty or able to merge, or
    /// show them again: their faces are classed again at the next sync
    /// (`reclassify_slots`), and those built meanwhile follow
    /// (`finish_faces`).
    pub fn hide_layers(&mut self, hidden: bool) {
        if self.layers_off.hidden == hidden {
            return;
        }
        self.layers_off.hidden = hidden;
        let mut slots = self.layers_off_slots();
        self.layers_off.slots.append(&mut slots);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A ball of `radius`, `rings` by `2 * rings` quads, its texture
    /// coordinates moved by `shift` across.
    fn ball(radius: f32, rings: u32, pass: Pass, shift: f32) -> Face {
        let around = 2 * rings;
        let (mut positions, mut uvs) = (Vec::new(), Vec::new());
        for i in 0..=rings {
            let polar = std::f32::consts::PI * i as f32 / rings as f32;
            for j in 0..=around {
                let turn = std::f32::consts::TAU * j as f32 / around as f32;
                positions.push(Vec3::new(polar.sin() * turn.cos(), polar.sin() * turn.sin(), polar.cos()) * radius);
                uvs.push(Vec2::new(j as f32 / around as f32 + shift, i as f32 / rings as f32));
            }
        }
        let mut indices = Vec::new();
        for i in 0..rings {
            for j in 0..around {
                let (a, b) = (i * (around + 1) + j, i * (around + 1) + j + 1);
                let (c, d) = (a + around + 1, b + around + 1);
                indices.extend([a, c, d, a, d, b]);
            }
        }
        Face {
            positions,
            uvs,
            indices,
            pass,
        }
    }

    #[test]
    fn a_blended_face_just_over_another_is_a_layer_of_it() {
        let found = lying(&[ball(0.5, 32, Pass::Opaque, 0.0), ball(0.501, 32, Pass::Blend, 0.0)]);
        assert_eq!(found[0], None, "the skin lies on nothing");
        let layer = found[1].expect("a layer");
        assert_eq!((layer.base, layer.same_uv), (0, true));
        assert!((layer.gap - 0.001).abs() < 0.0002, "{}", layer.gap);
        // at the same place
        let found = lying(&[ball(0.5, 32, Pass::Opaque, 0.0), ball(0.5, 32, Pass::Blend, 0.0)]);
        assert!(found[1].is_some_and(|l| l.gap < 1e-5 && l.same_uv));
        // a fitted cloth, 2 cm over the skin, is not one
        let found = lying(&[ball(0.5, 32, Pass::Opaque, 0.0), ball(0.52, 32, Pass::Blend, 0.0)]);
        assert_eq!(found, [None, None]);
        // nor is an opaque face over another
        let found = lying(&[ball(0.5, 32, Pass::Opaque, 0.0), ball(0.501, 32, Pass::Opaque, 0.0)]);
        assert_eq!(found, [None, None]);
    }

    #[test]
    fn a_layer_cut_another_way_still_lies_on_the_surface() {
        let found = lying(&[ball(0.5, 32, Pass::Opaque, 0.0), ball(0.501, 20, Pass::Blend, 0.0)]);
        assert!(found[1].is_some_and(|l| l.base == 0), "{found:?}");
    }

    #[test]
    fn a_layer_with_other_texture_coordinates_is_told_apart() {
        let found = lying(&[ball(0.5, 32, Pass::Opaque, 0.0), ball(0.501, 32, Pass::Blend, 0.3)]);
        assert!(found[1].is_some_and(|l| !l.same_uv));
        // a whole repeat apart, they are the same
        let found = lying(&[ball(0.5, 32, Pass::Opaque, 0.0), ball(0.501, 32, Pass::Blend, 1.0)]);
        assert!(found[1].is_some_and(|l| l.same_uv));
        // without texture coordinates under it
        let mut bare = ball(0.5, 32, Pass::Opaque, 0.0);
        bare.uvs.clear();
        let found = lying(&[bare, ball(0.501, 32, Pass::Blend, 0.0)]);
        assert!(found[1].is_some_and(|l| !l.same_uv));
    }

    #[test]
    fn a_face_lies_on_what_is_at_least_as_opaque() {
        // a cut-out skin under two blended layers: both lie on it, and it
        // lies on neither
        let found = lying(&[
            ball(0.5, 32, Pass::Mask, 0.0),
            ball(0.501, 32, Pass::Blend, 0.0),
            ball(0.502, 32, Pass::Blend, 0.0),
        ]);
        assert_eq!(found[0], None);
        assert_eq!(found[1].map(|l| l.base), Some(0));
        assert_eq!(found[2].map(|l| l.base), Some(0));
        // two blended faces with nothing under them: one layer, on the
        // one with the more triangles
        let found = lying(&[ball(0.5, 32, Pass::Blend, 0.0), ball(0.501, 24, Pass::Blend, 0.0)]);
        assert_eq!(found[0], None);
        assert_eq!(found[1].map(|l| l.base), Some(0));
        // a face that is not drawn carries no layer
        let found = lying(&[ball(0.5, 32, Pass::Hidden, 0.0), ball(0.501, 32, Pass::Blend, 0.0)]);
        assert_eq!(found, [None, None]);
    }

    #[test]
    fn a_layer_is_classed_by_what_merging_it_takes() {
        let skin = Look {
            pass: Pass::Opaque,
            ..Look::default()
        };
        let layer = Look {
            pass: Pass::Blend,
            opacity: Some(1.0),
            ..Look::default()
        };
        assert_eq!(kind(&layer, &skin, true), Kind::Plain);
        assert_eq!(kind(&Look { maps: true, ..layer }, &skin, true), Kind::Maps);
        assert_eq!(kind(&Look { glow: true, ..layer }, &skin, true), Kind::Glow);
        assert_eq!(kind(&layer, &skin, false), Kind::OtherUv);
        assert_eq!(kind(&Look { pbr: true, ..layer }, &skin, true), Kind::Mixed);
        assert_eq!(kind(&Look { pbr: true, ..layer }, &Look { pbr: true, ..skin }, true), Kind::Plain);
        assert_eq!(kind(&Look { animated: true, ..layer }, &skin, true), Kind::Animated);
        assert_eq!(kind(&layer, &Look { animated: true, ..skin }, true), Kind::Animated);
        assert_eq!(kind(&Look { opacity: None, ..layer }, &skin, true), Kind::Unread);
        // a clear texture: empty whatever else, unless its gloss or its
        // glow still shows
        let clear = Look {
            opacity: Some(0.02),
            ..layer
        };
        assert_eq!(kind(&clear, &skin, false), Kind::Empty);
        assert_eq!(kind(&Look { animated: true, ..clear }, &skin, true), Kind::Empty);
        assert_eq!(kind(&Look { glare: true, ..clear }, &skin, true), Kind::Maps);
        assert_eq!(kind(&Look { glow: true, ..clear }, &skin, true), Kind::Glow);
    }

    #[test]
    fn a_count_files_its_layers_and_adds_up() {
        let size = Tally {
            faces: 1,
            triangles: 10,
            area: 0.5,
        };
        let mut layers = Layers::default();
        layers.count(&size, Pass::Opaque, None);
        layers.count(&size, Pass::Blend, None);
        layers.count(&size, Pass::Blend, Some((Kind::Plain, Pass::Opaque, 0.001)));
        layers.count(&size, Pass::Mask, Some((Kind::Maps, Pass::Mask, 0.004)));
        layers.count(&size, Pass::Blend, Some((Kind::Empty, Pass::Opaque, 0.0)));
        assert_eq!((layers.drawn.faces, layers.blended.faces), (5, 3));
        assert_eq!((layers.layers().triangles, layers.merging().triangles), (30, 20));
        assert_eq!(layers.of(Kind::Empty).faces, 1);
        assert_eq!(layers.onto.map(|t| t.faces), [0, 1, 1]);
        assert_eq!(layers.gaps, [1, 1, 0, 1]);
        let report = Report {
            avatars: vec![
                AvatarLayers {
                    layers,
                    ..AvatarLayers::default()
                },
                AvatarLayers::default(),
            ],
            ..Report::default()
        };
        assert_eq!(report.total(), layers);
        assert_eq!(report.with_layers(), (1, 1));
    }

    #[test]
    fn the_surface_of_a_face_is_that_of_its_triangles() {
        let face = Face {
            positions: vec![Vec3::ZERO, Vec3::X, Vec3::Y, Vec3::new(f32::NAN, 0.0, 0.0)],
            indices: vec![0, 1, 2, 0, 1, 3, 0, 1, 9],
            ..Face::default()
        };
        let tally = Tally::of(&face);
        assert_eq!((tally.faces, tally.triangles), (1, 1));
        assert!((tally.area - 0.5).abs() < 1e-6);
    }
}

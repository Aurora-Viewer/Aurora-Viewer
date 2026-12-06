//! Light copies of the objects of the regions seen, kept on this PC so that
//! they can be shown from afar (`aurora_render::far_objects`).
//!
//! Nothing is asked of the grid. While a region is loaded and near, what the
//! scene draws of it is looked at now and then (`Scene::far_objects`): each
//! object of some size becomes a small mesh with a colour at its vertices.
//! An object that was in range and is not there any more is dropped from
//! what is kept; one out of range is kept as it was last seen. The viewer's
//! object cache (aurora_net::objcache) cannot do it: it says neither where a
//! region is nor that an object was removed.
//!
//! Left out: avatars and what they wear, what moves, temporary objects, the
//! small ones, what is hidden, and what is high over the land (skyboxes).

use super::heights::{Cell, Kept};
use crate::scene::{GpuGeom, textures::PreviewSource};
use aurora_render::far_objects::{FarModel, LOWEST, ModelVertex, SPAN};
use glam::{Mat4, Vec2, Vec3};
use std::collections::{HashMap, HashSet};
use std::io::{Read, Write};
use std::sync::Arc;
use std::time::{Duration, Instant};
use uuid::Uuid;

/// Objects smaller than that are left out (radius, m).
pub const SMALLEST: f32 = 1.5;
/// What is that high over the land is not shown from afar (m).
pub const CEILING: f32 = 120.0;
/// FLAGS_TEMPORARY_ON_REZ.
pub const TEMPORARY: u32 = 1 << 29;
/// An object is under the land when all of it is that much under (m).
const BURIED: f32 = 0.05;
/// An object hides what it holds when it is of the size of a building
/// (radius, m), with that much room inside at least (m³, a shed), and every
/// face of it opaque. Bigger ones are left alone: a mesh island's box holds
/// what stands on its hills.
const SHELL: std::ops::RangeInclusive<f32> = 3.0..=32.0;
const SHELL_ROOM: f32 = 48.0;

/// Whether an object (its centre's height and its radius) is all under the
/// land around it (`land`: the heights at its centre and on its sides). From
/// afar nothing of it shows.
pub fn buried(center_z: f32, radius: f32, land: impl IntoIterator<Item = f32>) -> bool {
    let lowest = land.into_iter().fold(f32::MAX, f32::min);
    lowest < f32::MAX && center_z + radius < lowest - BURIED
}

/// Whether a ball (centre, radius) is all inside the box that `model` makes
/// of the unit box (an object's: its scale, turn and place).
pub fn inside(model: Mat4, center: Vec3, radius: f32) -> bool {
    let from = center - model.w_axis.truncate();
    [model.x_axis, model.y_axis, model.z_axis].iter().all(|axis| {
        let axis = axis.truncate();
        let side = axis.length();
        side > 0.0 && (from.dot(axis) / side).abs() + radius <= side * 0.5
    })
}
/// How much of the light objects a machine is given to draw and to make.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Limits {
    /// How far they are drawn (m).
    pub reach: f32,
    /// Regions drawn at most, the nearest ones.
    pub regions: usize,
    /// The smallest object drawn (pixels across).
    pub pixels: f32,
}

impl Limits {
    const LOW: Limits = Limits {
        reach: 1024.0,
        regions: 32,
        pixels: 8.0,
    };
    const MEDIUM: Limits = Limits {
        reach: 1536.0,
        regions: 64,
        pixels: 6.0,
    };
    pub const HIGH: Limits = Limits {
        reach: 2560.0,
        regions: aurora_render::far_objects::MAX_MODELS,
        pixels: aurora_render::far_objects::PIXELS,
    };

    /// For this machine. What could not be read lowers nothing.
    pub fn of(integrated: bool, vram_mb: Option<u64>, cores: usize) -> Limits {
        let under = |mb| vram_mb.is_some_and(|v| v < mb);
        if integrated || under(4000) || cores <= 4 {
            Limits::LOW
        } else if under(7000) || cores <= 8 {
            Limits::MEDIUM
        } else {
            Limits::HIGH
        }
    }

    /// `AURORA_FAR_OBJECTS_TIER`.
    pub fn named(name: &str) -> Option<Limits> {
        match name.trim() {
            "low" => Some(Limits::LOW),
            "medium" => Some(Limits::MEDIUM),
            "high" => Some(Limits::HIGH),
            _ => None,
        }
    }
}
/// Triangles and objects kept of a region at most: the biggest ones.
const TRIANGLES: usize = 30_000;
const OBJECTS: usize = 4000;
/// Corners of the same place, in parts of an object's radius.
const WELD: f32 = 1.0 / 4096.0;
/// The side of the textures looked at for their colours.
const SWATCH: u32 = 32;
/// A texture repeated more than that on a face is one colour from afar.
const REPEATS: f32 = 2.0;
/// Of a blended surface, less than that is not shown.
const THIN: f32 = 0.35;

/// A region is looked at once it has been near this long, then that often,
/// one at a time.
const SETTLED: Duration = Duration::from_secs(12);
const AGAIN: Duration = Duration::from_secs(120);
const BETWEEN: Duration = Duration::from_secs(3);
/// A region found as it was is left alone twice as long, up to that.
const AGAIN_MOST: Duration = Duration::from_secs(600);
/// Frames longer than that are slow (s): the looks wait, up to `PATIENCE`.
pub const SLOW: f32 = 0.040;
const PATIENCE: Duration = Duration::from_secs(60);

const MAGIC: [u8; 4] = *b"AFOB";
/// Raised when the format changes: an older file is a miss.
const VERSION: u16 = 1;
/// The most a file may hold once inflated.
const MOST: u64 = 32 << 20;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Vertex {
    /// From the object's centre, in 32767ths of its radius.
    pub at: [i16; 3],
    /// sRGB; alpha is how much of the surface is there.
    pub color: [u8; 4],
}

/// One object.
#[derive(Debug, Clone, PartialEq)]
pub struct Light {
    pub id: u64,
    /// From the region's corner (m).
    pub center: [f32; 3],
    pub radius: f32,
    pub vertices: Vec<Vertex>,
    pub indices: Vec<u16>,
}

impl Light {
    /// A block (the demo's): its middle from the region's corner, half its
    /// sides, its colours from the foot to the top.
    pub fn block(id: u64, center: Vec3, half: Vec3, foot: [u8; 4], top: [u8; 4]) -> Light {
        let mut light = Light {
            id,
            center: center.to_array(),
            radius: half.length(),
            vertices: Vec::new(),
            indices: vec![
                0, 2, 1, 1, 2, 3, 4, 5, 6, 5, 7, 6, 0, 1, 4, 1, 5, 4, 2, 6, 3, 3, 6, 7, 0, 4, 2, 2, 4, 6, 1, 3, 5, 3, 7, 5,
            ],
        };
        for k in 0..8u32 {
            let side = |bit: u32| if k & bit != 0 { 1.0 } else { -1.0 };
            let p = center + half * Vec3::new(side(1), side(2), side(4));
            light.vertices.push(light.vertex(p, if k & 4 != 0 { top } else { foot }));
        }
        light
    }

    /// Whether it is better than one made later of the same object at the
    /// same place: seen from farther away a mesh is coarser, and its
    /// textures may not have come (`whole`).
    fn better(&self, new: &Light, whole: bool) -> bool {
        let moved = Vec3::from_array(self.center).distance(Vec3::from_array(new.center));
        moved < 0.05 && (self.radius - new.radius).abs() < 0.05 && (!whole || self.indices.len() > new.indices.len() * 2)
    }

    fn vertex(&self, p: Vec3, color: [u8; 4]) -> Vertex {
        let at = (p - Vec3::from_array(self.center)) / self.radius.max(1e-3) * 32767.0;
        Vertex {
            at: at.to_array().map(|v| v.round().clamp(-32767.0, 32767.0) as i16),
            color,
        }
    }

    fn place(&self, v: &Vertex) -> Vec3 {
        Vec3::from_array(self.center) + Vec3::from_array(v.at.map(|v| f32::from(v) / 32767.0)) * self.radius
    }
}

/// What is kept of a region, the biggest objects first.
#[derive(Debug, Clone, PartialEq)]
pub struct RegionObjects {
    /// When it was last looked at (seconds since 1970).
    pub seen: u64,
    pub objects: Vec<Light>,
}

impl RegionObjects {
    /// The biggest of these objects.
    pub fn of(seen: u64, mut objects: Vec<Light>) -> RegionObjects {
        objects.sort_by(|a, b| b.radius.total_cmp(&a.radius).then(a.id.cmp(&b.id)));
        objects.truncate(OBJECTS);
        let mut triangles = 0;
        objects.retain(|o| {
            let more = triangles + o.indices.len() / 3;
            let fits = more <= TRIANGLES;
            if fits {
                triangles = more;
            }
            fits
        });
        RegionObjects { seen, objects }
    }

    /// The mesh the GPU draws it as, known by `id`.
    pub fn model(&self, id: u64) -> Option<FarModel> {
        let mut objects = Vec::with_capacity(self.objects.len());
        let (mut ends, mut vertices, mut indices) = (Vec::new(), Vec::new(), Vec::new());
        for o in &self.objects {
            let base = vertices.len() as u32;
            let number = objects.len() as u32;
            vertices.extend(o.vertices.iter().map(|v| ModelVertex::new(o.place(v), number, v.color)));
            indices.extend(o.indices.iter().map(|i| base + u32::from(*i)));
            ends.push(indices.len() as u32);
            objects.push([o.center[0], o.center[1], o.center[2], o.radius]);
        }
        FarModel::new(id, objects, ends, vertices, indices)
    }
}

impl Kept for RegionObjects {
    const EXTENSION: &'static str = "obj";

    fn encode(&self, key: u64, handle: u64) -> Vec<u8> {
        let mut body = Vec::new();
        for o in &self.objects {
            body.extend_from_slice(&o.id.to_le_bytes());
            for v in o.center.iter().chain([&o.radius]) {
                body.extend_from_slice(&v.to_le_bytes());
            }
            body.extend_from_slice(&(o.vertices.len() as u16).to_le_bytes());
            body.extend_from_slice(&(o.indices.len() as u32).to_le_bytes());
            for v in &o.vertices {
                for c in v.at {
                    body.extend_from_slice(&c.to_le_bytes());
                }
                body.extend_from_slice(&v.color);
            }
            for i in &o.indices {
                body.extend_from_slice(&i.to_le_bytes());
            }
        }
        let mut out = Vec::new();
        out.extend_from_slice(&MAGIC);
        out.extend_from_slice(&VERSION.to_le_bytes());
        out.extend_from_slice(&(self.objects.len() as u16).to_le_bytes());
        out.extend_from_slice(&key.to_le_bytes());
        out.extend_from_slice(&handle.to_le_bytes());
        out.extend_from_slice(&self.seen.to_le_bytes());
        let mut deflate = flate2::write::ZlibEncoder::new(out, flate2::Compression::fast());
        // (into memory: cannot fail)
        let _ = deflate.write_all(&body);
        deflate.finish().unwrap_or_default()
    }

    fn decode(data: &[u8], key: u64, handle: u64) -> Option<RegionObjects> {
        let mut head = Bytes(data);
        if head.take::<4>()? != MAGIC || u16::from_le_bytes(head.take()?) != VERSION {
            return None;
        }
        let count = usize::from(u16::from_le_bytes(head.take()?));
        if u64::from_le_bytes(head.take()?) != key || u64::from_le_bytes(head.take()?) != handle || count > OBJECTS {
            return None;
        }
        let seen = u64::from_le_bytes(head.take()?);
        let mut body = Vec::new();
        flate2::read::ZlibDecoder::new(head.0).take(MOST).read_to_end(&mut body).ok()?;
        let mut body = Bytes(&body);
        let mut objects = Vec::with_capacity(count);
        for _ in 0..count {
            let id = u64::from_le_bytes(body.take()?);
            let center = [body.float()?, body.float()?, body.float()?];
            let radius = body.float().filter(|r| *r > 0.0)?;
            let vertices = usize::from(u16::from_le_bytes(body.take()?));
            let indices = u32::from_le_bytes(body.take()?) as usize;
            if indices > TRIANGLES * 3 || !indices.is_multiple_of(3) {
                return None;
            }
            let vertices = (0..vertices)
                .map(|_| {
                    let at = [body.take()?, body.take()?, body.take()?].map(i16::from_le_bytes);
                    Some(Vertex { at, color: body.take()? })
                })
                .collect::<Option<Vec<_>>>()?;
            let indices = (0..indices)
                .map(|_| {
                    let i = u16::from_le_bytes(body.take()?);
                    (usize::from(i) < vertices.len()).then_some(i)
                })
                .collect::<Option<Vec<_>>>()?;
            objects.push(Light {
                id,
                center,
                radius,
                vertices,
                indices,
            });
        }
        Some(RegionObjects::of(seen, objects))
    }

    fn same(&self, other: &Self) -> bool {
        self.objects == other.objects
    }
}

struct Bytes<'a>(&'a [u8]);

impl Bytes<'_> {
    fn take<const N: usize>(&mut self) -> Option<[u8; N]> {
        let (first, rest) = self.0.split_first_chunk::<N>()?;
        self.0 = rest;
        Some(*first)
    }

    fn float(&mut self) -> Option<f32> {
        Some(f32::from_le_bytes(self.take()?)).filter(|v| v.is_finite())
    }
}

/// How a face of an object is drawn.
pub struct Face {
    /// In the geometry.
    pub face: usize,
    /// To the region's corner.
    pub model: Mat4,
    /// Linear.
    pub color: [f32; 4],
    /// Scale and offset of the texture, and its turn; None: where a place of
    /// the face is on it is not known.
    pub uv: Option<([f32; 4], f32)>,
    pub pbr: bool,
    /// What its alpha leaves out is not drawn.
    pub see_through: bool,
    pub texture: Uuid,
}

/// An object the scene draws.
pub struct Part {
    pub id: u64,
    pub center: Vec3,
    pub radius: f32,
    pub geometry: Arc<GpuGeom>,
    pub faces: Vec<Face>,
}

impl Part {
    /// Its box, when it hides what it holds (`SHELL`).
    fn shell(&self) -> Option<Mat4> {
        let first = self.faces.first()?;
        if !SHELL.contains(&self.radius) || self.faces.iter().any(|f| f.see_through) {
            return None;
        }
        let m = first.model;
        let room = m.x_axis.truncate().length() * m.y_axis.truncate().length() * m.z_axis.truncate().length();
        (room >= SHELL_ROOM).then_some(m)
    }
}

/// The parts inside a closed building (another part's `shell`), which no
/// one sees from afar: their copies would only take room.
fn enclosed(parts: &[Part]) -> HashSet<u64> {
    let shells: Vec<(u64, Vec3, f32, Mat4)> = parts.iter().filter_map(|p| Some((p.id, p.center, p.radius, p.shell()?))).collect();
    parts
        .iter()
        .filter(|p| {
            shells.iter().any(|&(id, center, radius, model)| {
                id != p.id && p.radius < radius && center.distance(p.center) + p.radius <= radius && inside(model, p.center, p.radius)
            })
        })
        .map(|p| p.id)
        .collect()
}

/// The colour of a face whose texture has not come: a grey (the next look
/// has it), or magenta with `AURORA_FAR_OBJECTS_MISSING=1`, to tell it from
/// a grey that is one.
fn missing() -> [f32; 4] {
    static TINT: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    if *TINT.get_or_init(|| std::env::var("AURORA_FAR_OBJECTS_MISSING").is_ok_and(|v| v.trim() == "1")) {
        [1.0, 0.0, 1.0, 1.0]
    } else {
        [0.35, 0.35, 0.35, 1.0]
    }
}

/// What was found of a region (`Scene::far_objects`).
#[derive(Default)]
pub struct Found {
    pub parts: Vec<Part>,
    /// The objects there are that are not drawn (yet).
    pub others: HashSet<u64>,
    /// Their textures.
    pub textures: HashMap<Uuid, PreviewSource>,
    /// The textures' folder.
    pub folder: std::path::PathBuf,
    /// The camera from the region's corner, and the draw distance.
    pub eye: Vec3,
    pub reach: f32,
    /// Changes with anything of it that shows.
    pub mark: u64,
}

/// A region being looked at, a few of the world's objects a frame.
pub struct Look {
    pub cell: Cell,
    /// The main region's place when it started: another one moves everything.
    pub origin: (u32, u32),
    /// The next of the world's slots.
    pub next: usize,
    pub found: Found,
}

impl Look {
    /// The whole region has been looked at, the camera now at `eye` (from its
    /// corner): what is in range has to have been so all along.
    pub fn done(mut self, eye: Vec3) -> Found {
        self.found.reach = (self.found.reach - self.found.eye.distance(eye)).max(0.0);
        // (what was removed is told by where it was seen from)
        let place = (self.found.eye / 32.0).round().as_ivec3();
        self.found.note(&(place, (self.found.reach / 32.0) as i32));
        self.found
    }
}

/// What a frame's part of a look comes to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    More,
    Done,
    /// It has to start over.
    Lost,
}

/// What is kept of a region, and whether all of its textures had come.
pub struct KeptObjects {
    pub objects: RegionObjects,
    pub whole: bool,
}

impl Found {
    /// Adds something to the mark.
    pub fn note(&mut self, what: &impl std::hash::Hash) {
        use std::hash::{DefaultHasher, Hasher};
        let mut hasher = DefaultHasher::new();
        hasher.write_u64(self.mark);
        what.hash(&mut hasher);
        self.mark = hasher.finish();
    }

    pub fn add(&mut self, part: Part) {
        let bits = |v: &[f32]| v.iter().map(|v| v.to_bits()).collect::<Vec<_>>();
        self.note(&(
            part.id,
            bits(&part.center.to_array()),
            part.radius.to_bits(),
            Arc::as_ptr(&part.geometry) as usize,
        ));
        for f in &part.faces {
            self.note(&(
                f.face,
                f.texture,
                bits(&f.model.to_cols_array()),
                bits(&f.color),
                f.see_through,
                f.pbr,
            ));
            self.note(&f.uv.map(|(st, turn)| (bits(&st), turn.to_bits())));
        }
        self.parts.push(part);
    }

    /// What is kept of the region from now on. Off the frame: it reads
    /// textures from the disk and simplifies meshes.
    pub fn keep(self, old: Option<&RegionObjects>, seen: u64) -> KeptObjects {
        let mut swatches = HashMap::new();
        let mut parts = self.parts;
        parts.sort_by(|a, b| b.radius.total_cmp(&a.radius));
        let before: HashMap<u64, &Light> = old.iter().flat_map(|o| &o.objects).map(|o| (o.id, o)).collect();
        // (what is inside a building is there, but not kept)
        let there: HashSet<u64> = parts.iter().map(|p| p.id).collect();
        let enclosed = enclosed(&parts);
        parts.retain(|p| !enclosed.contains(&p.id));
        let mut objects: Vec<Light> = parts
            .iter()
            .take(OBJECTS)
            .filter_map(|part| {
                for face in &part.faces {
                    swatches.entry(face.texture).or_insert_with(|| {
                        let source = self.textures.get(&face.texture)?.clone().with_files(&self.folder, &face.texture);
                        let image = source.image_at_size(face.texture, SWATCH)?;
                        Swatch::of(&image)
                    });
                }
                let new = part.light(&swatches)?;
                let whole = part.faces.iter().all(|f| swatches.get(&f.texture).is_some_and(Option::is_some));
                Some(match before.get(&part.id) {
                    Some(old) if old.better(&new, whole) => (*old).clone(),
                    _ => new,
                })
            })
            .collect();
        for o in old.map(|o| &o.objects[..]).unwrap_or_default() {
            let gone = self.eye.distance(Vec3::from_array(o.center)) + o.radius < self.reach * 0.9;
            // (one just found is the newer; one in range that is not there
            // was removed)
            if !there.contains(&o.id) && (self.others.contains(&o.id) || !gone) {
                objects.push(o.clone());
            }
        }
        KeptObjects {
            objects: RegionObjects::of(seen, objects),
            whole: swatches.values().all(Option::is_some),
        }
    }
}

/// A texture's colours, a few texels of it.
pub struct Swatch {
    size: [usize; 2],
    /// Linear, with alpha.
    texels: Vec<[f32; 4]>,
    /// Their mean, each weighed by its alpha.
    mean: [f32; 4],
}

fn linear(c: u8) -> f32 {
    let c = f32::from(c) / 255.0;
    if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
}

fn encoded(c: f32) -> u8 {
    let c = c.clamp(0.0, 1.0);
    let c = if c <= 0.003_130_8 {
        c * 12.92
    } else {
        1.055 * c.powf(1.0 / 2.4) - 0.055
    };
    (c * 255.0).round() as u8
}

impl Swatch {
    pub fn of(image: &aurora_render::preview::Image) -> Option<Swatch> {
        let size = image.size.map(|v| v as usize);
        let texels: Vec<[f32; 4]> = image
            .rgba
            .as_chunks::<4>()
            .0
            .iter()
            .map(|[r, g, b, a]| [linear(*r), linear(*g), linear(*b), f32::from(*a) / 255.0])
            .collect();
        if texels.is_empty() || texels.len() != size[0] * size[1] {
            return None;
        }
        let mut sum = [0.0f32; 4];
        for t in &texels {
            for k in 0..3 {
                sum[k] += t[k] * t[3];
            }
            sum[3] += t[3];
        }
        let weight = sum[3].max(1e-3);
        let mean = [sum[0] / weight, sum[1] / weight, sum[2] / weight, sum[3] / texels.len() as f32];
        Some(Swatch { size, texels, mean })
    }

    /// At a place of the texture, which repeats.
    fn at(&self, uv: Vec2) -> [f32; 4] {
        if !uv.is_finite() {
            return self.mean;
        }
        let texel = |v: f32, n: usize| (((v - v.floor()) * n as f32) as usize).min(n - 1);
        self.texels[texel(uv.y, self.size[1]) * self.size[0] + texel(uv.x, self.size[0])]
    }
}

/// Where a place of a face is on its texture: `te_uv` of object.wgsl.
fn on_texture(uv: [f32; 2], ([sx, sy, ox, oy], turn): ([f32; 4], f32), pbr: bool) -> Vec2 {
    let (sin, cos) = turn.sin_cos();
    if pbr {
        let v = Vec2::new(uv[0] * sx, (1.0 - uv[1]) * sy);
        return Vec2::new(cos * v.x + sin * v.y + ox, -sin * v.x + cos * v.y + oy);
    }
    let (s, t) = (uv[0] - 0.5, uv[1] - 0.5);
    let (s, t) = (s * cos + t * sin, t * cos - s * sin);
    Vec2::new(s * sx + ox + 0.5, 1.0 - (t * sy + oy + 0.5))
}

/// How many triangles an object is worth.
fn budget(radius: f32) -> usize {
    ((8.0 * radius * radius) as usize).clamp(16, 1200)
}

impl Part {
    /// The light copy: each face simplified to its share of the triangles,
    /// with its colours. None when nothing of it is left.
    pub fn light(&self, swatches: &HashMap<Uuid, Option<Swatch>>) -> Option<Light> {
        let mut light = Light {
            id: self.id,
            center: self.center.to_array(),
            radius: self.radius,
            vertices: Vec::new(),
            indices: Vec::new(),
        };
        let faces: Vec<_> = self
            .faces
            .iter()
            .filter_map(|f| Some((f, self.geometry.pick_faces.get(f.face)?.as_ref()?)))
            .collect();
        let whole: usize = faces.iter().map(|(_, g)| g.indices.len()).sum();
        for (face, geometry) in faces {
            let swatch = swatches.get(&face.texture).and_then(Option::as_ref);
            let mean = swatch.map_or_else(missing, |s| s.mean);
            let there = if face.see_through { mean[3] * face.color[3].min(1.0) } else { 1.0 };
            if there < THIN {
                continue;
            }
            let places: Vec<Vec3> = geometry
                .positions
                .iter()
                .map(|p| face.model.transform_point3(Vec3::from_array(*p)))
                .collect();
            let share = (budget(self.radius) * geometry.indices.len()).div_ceil(whole.max(1)).max(2);
            let indices = simplified(&places, &geometry.indices, share, self.radius);
            let one = |p: Vec3| p.cmpge(Vec3::new(LOWEST, LOWEST, f32::MIN)).all() && p.x <= LOWEST + SPAN && p.y <= LOWEST + SPAN;
            let detailed = swatch.filter(|_| {
                let [sx, sy, ..] = face.uv.map_or([f32::MAX; 4], |(st, _)| st);
                there > 0.95 && sx.abs().max(sy.abs()) <= REPEATS && geometry.uvs.len() == places.len()
            });
            let mut kept: HashMap<u32, u16> = HashMap::new();
            for triangle in indices.as_chunks::<3>().0 {
                if !triangle.iter().all(|i| places.get(*i as usize).is_some_and(|p| one(*p))) {
                    continue;
                }
                if light.vertices.len() + 3 > usize::from(u16::MAX) {
                    break;
                }
                for &i in triangle {
                    let number = *kept.entry(i).or_insert_with(|| {
                        let texel = match (detailed, face.uv) {
                            (Some(s), Some(uv)) => s.at(on_texture(geometry.uvs[i as usize], uv, face.pbr)),
                            _ => mean,
                        };
                        let [r, g, b] = std::array::from_fn(|k| encoded(texel[k] * face.color[k]));
                        let a = (there.clamp(0.0, 1.0) * 255.0).round() as u8;
                        light.vertices.push(light.vertex(places[i as usize], [r, g, b, a]));
                        (light.vertices.len() - 1) as u16
                    });
                    light.indices.push(number);
                }
            }
        }
        (!light.indices.is_empty()).then_some(light)
    }
}

/// At most about `triangles` triangles of a face, keeping its shape.
fn simplified(places: &[Vec3], indices: &[u16], triangles: usize, radius: f32) -> Vec<u32> {
    // corners at the same place are one: a seam in the texture would keep
    // both its sides
    let unit = radius.max(0.01) * WELD;
    let mut first: HashMap<[i32; 3], u32> = HashMap::new();
    let welded: Vec<u32> = places
        .iter()
        .enumerate()
        .map(|(k, p)| *first.entry((*p / unit).to_array().map(|v| v.round() as i32)).or_insert(k as u32))
        .collect();
    let mut whole: Vec<u32> = Vec::with_capacity(indices.len());
    for t in indices.as_chunks::<3>().0 {
        let Some([a, b, c]) = t
            .iter()
            .map(|i| welded.get(usize::from(*i)).copied())
            .collect::<Option<Vec<_>>>()
            .and_then(|t| <[u32; 3]>::try_from(t).ok())
        else {
            continue;
        };
        if a != b && b != c && a != c && places[a as usize].is_finite() && places[b as usize].is_finite() && places[c as usize].is_finite()
        {
            whole.extend([a, b, c]);
        }
    }
    let target = triangles * 3;
    if whole.len() <= target {
        return whole;
    }
    let corners: Vec<[f32; 3]> = places.iter().map(|p| if p.is_finite() { p.to_array() } else { [0.0; 3] }).collect();
    let fine = meshopt::simplify_decoder(&whole, &corners, target, 0.15, meshopt::SimplifyOptions::None, None);
    if !fine.is_empty() && fine.len() <= target * 2 {
        return fine;
    }
    let rough = meshopt::simplify_sloppy_decoder(&whole, &corners, target, 0.5, None);
    if rough.is_empty() && fine.len() <= target * 8 {
        fine
    } else {
        rough
    }
}

/// Chooses the regions to look at, one at a time.
#[derive(Default)]
pub struct Looks {
    near: HashMap<Cell, Instant>,
    /// When each was looked at, and how long it is left alone.
    done: HashMap<Cell, (Instant, Duration)>,
    last: Option<Instant>,
    /// Since when a region waits for the frames to be fast enough.
    held: Option<Instant>,
}

impl Looks {
    /// A region could not be looked at: later.
    pub fn later(&mut self, cell: Cell) -> bool {
        self.done.remove(&cell);
        false
    }

    /// What a look found: the region as it was, or not.
    pub fn found(&mut self, cell: Cell, changed: bool) {
        if let Some((_, wait)) = self.done.get_mut(&cell) {
            *wait = if changed { AGAIN } else { (*wait * 2).min(AGAIN_MOST) };
        }
    }

    /// The next region to look at, `loaded` those there are, from a place of
    /// the grid (m). `slow`: the frames are, it can wait.
    pub fn next(
        &mut self,
        loaded: impl Iterator<Item = Cell>,
        eye: (f64, f64),
        draw_distance: f32,
        slow: bool,
        now: Instant,
    ) -> Option<Cell> {
        if self.last.is_some_and(|t| now.duration_since(t) < BETWEEN) {
            return None;
        }
        self.last = Some(now);
        let near: Vec<(f64, Cell)> = loaded
            .map(|c| (away(c, eye), c))
            .filter(|(d, _)| *d < f64::from(draw_distance))
            .collect();
        self.near.retain(|cell, _| near.iter().any(|(_, c)| c == cell));
        for (_, cell) in &near {
            self.near.entry(*cell).or_insert(now);
        }
        let cell = near
            .into_iter()
            .filter(|(_, c)| self.near.get(c).is_some_and(|t| now.duration_since(*t) >= SETTLED))
            .filter(|(_, c)| self.done.get(c).is_none_or(|(t, wait)| now.duration_since(*t) >= *wait))
            .min_by(|a, b| a.0.total_cmp(&b.0))?
            .1;
        if slow && now.duration_since(*self.held.get_or_insert(now)) < PATIENCE {
            return None;
        }
        self.held = None;
        let wait = self.done.get(&cell).map_or(AGAIN, |(_, wait)| *wait);
        self.done.insert(cell, (now, wait));
        Some(cell)
    }
}

/// A region's corner from the main region's (m).
pub fn corner(cell: Cell, origin: (u32, u32)) -> Vec3 {
    let from = |cell: u32, origin: u32| (f64::from(cell) * 256.0 - f64::from(origin)) as f32;
    Vec3::new(from(cell.0, origin.0), from(cell.1, origin.1), 0.0)
}

/// How far a region is from a place of the grid (m).
pub fn away(cell: Cell, eye: (f64, f64)) -> f64 {
    let outside = |corner: u32, e: f64| {
        let lo = f64::from(corner) * 256.0;
        (lo - e).max(e - lo - 256.0).max(0.0)
    };
    outside(cell.0, eye.0).hypot(outside(cell.1, eye.1))
}

/// An object's number in what is kept.
pub fn number(id: Uuid) -> u64 {
    let (high, low) = id.as_u64_pair();
    high ^ low.rotate_left(32)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::picking::PickFace;

    /// A grid of `n` x `n` squares over 2 m, on top of a box's height.
    fn sheet(n: usize, bump: impl Fn(usize, usize) -> f32) -> PickFace {
        let (mut positions, mut uvs, mut indices) = (Vec::new(), Vec::new(), Vec::new());
        for y in 0..=n {
            for x in 0..=n {
                let (u, v) = (x as f32 / n as f32, y as f32 / n as f32);
                positions.push([u - 0.5, v - 0.5, bump(x, y)]);
                uvs.push([u, v]);
            }
        }
        for y in 0..n {
            for x in 0..n {
                let a = (y * (n + 1) + x) as u16;
                let c = a + n as u16 + 1;
                indices.extend([a, a + 1, c + 1, a, c + 1, c]);
            }
        }
        PickFace::new(positions, uvs, indices)
    }

    fn geometry(face: PickFace) -> Arc<GpuGeom> {
        Arc::new(GpuGeom {
            faces: vec![None],
            min: Vec3::splat(-0.5),
            max: Vec3::splat(0.5),
            joint_bounds: Vec::new(),
            pick_faces: vec![Some(face)],
        })
    }

    fn part(id: u64, center: Vec3, radius: f32, texture: Uuid) -> Part {
        Part {
            id,
            center,
            radius,
            geometry: geometry(sheet(40, |_, _| 0.0)),
            faces: vec![Face {
                face: 0,
                model: Mat4::from_scale_rotation_translation(Vec3::splat(radius), glam::Quat::IDENTITY, center),
                color: [1.0, 1.0, 1.0, 1.0],
                uv: Some(([1.0, 1.0, 0.0, 0.0], 0.0)),
                pbr: false,
                see_through: false,
                texture,
            }],
        }
    }

    fn lights(ids: &[u64]) -> Vec<Light> {
        ids.iter()
            .map(|id| {
                part(*id, Vec3::new(*id as f32, 100.0, 30.0), 3.0, Uuid::nil())
                    .light(&HashMap::new())
                    .expect("light")
            })
            .collect()
    }

    fn ids(r: &RegionObjects) -> Vec<u64> {
        let mut ids: Vec<u64> = r.objects.iter().map(|o| o.id).collect();
        ids.sort_unstable();
        ids
    }

    #[test]
    fn a_region_s_objects_come_back_from_their_file() {
        let kept = RegionObjects::of(1_700_000_000, lights(&[3, 5, 9]));
        let data = kept.encode(11, 22);
        assert_eq!(RegionObjects::decode(&data, 11, 22), Some(kept.clone()));
        assert_eq!(RegionObjects::decode(&data, 12, 22), None, "another grid's");
        assert_eq!(RegionObjects::decode(&data, 11, 23), None, "another region's");
        for cut in [0, 3, 20, data.len() / 2, data.len() - 1] {
            // (zlib may give all of it without its last bytes)
            let back = RegionObjects::decode(&data[..cut], 11, 22);
            assert!(back.is_none() || back.as_ref() == Some(&kept), "{cut}");
        }
        let mut newer = data;
        newer[4] += 1;
        assert_eq!(RegionObjects::decode(&newer, 11, 22), None);
    }

    #[test]
    fn a_mesh_keeps_its_shape_with_few_triangles() {
        let light = part(1, Vec3::new(100.0, 100.0, 30.0), 3.0, Uuid::nil())
            .light(&HashMap::new())
            .expect("light");
        let triangles = light.indices.len() / 3;
        assert!(triangles > 0 && triangles <= budget(3.0) * 2, "{triangles} of 3200");
        let (lo, hi) = light
            .vertices
            .iter()
            .map(|v| light.place(v))
            .fold((Vec3::MAX, Vec3::MIN), |(lo, hi), p| (lo.min(p), hi.max(p)));
        assert!((hi - lo).x > 2.8 && (hi - lo).y > 2.8, "{lo} {hi}");
        let model = RegionObjects::of(0, vec![light]).model(7).expect("model");
        assert_eq!((model.objects.len(), model.ends.len()), (1, 1));
    }

    #[test]
    fn an_object_removed_in_range_goes_and_one_out_of_range_stays() {
        let old = RegionObjects::of(1, lights(&[1, 2, 3, 200]));
        let found = || Found {
            parts: vec![part(1, Vec3::new(1.0, 100.0, 30.0), 3.0, Uuid::nil())],
            others: HashSet::from([2]),
            eye: Vec3::new(0.0, 100.0, 30.0),
            reach: 64.0,
            ..Default::default()
        };
        // 1 seen again, 2 not drawn yet, 3 gone, 200 too far to tell
        assert_eq!(ids(&found().keep(Some(&old), 2).objects), [1, 2, 200]);
        assert_eq!(ids(&found().keep(None, 2).objects), [1]);
        // seen from near it, 200 is gone as well
        let near = Found { reach: 512.0, ..found() };
        assert_eq!(ids(&near.keep(Some(&old), 2).objects), [1, 2]);
    }

    #[test]
    fn a_copy_made_from_farther_away_does_not_take_the_better_one_s_place() {
        let texture = Uuid::from_u128(5);
        let at = Vec3::new(100.0, 100.0, 30.0);
        let coarse = |center| Part {
            geometry: geometry(sheet(1, |_, _| 0.0)),
            ..part(1, center, 3.0, texture)
        };
        let bumpy = |center| Part {
            geometry: geometry(sheet(40, |x, y| ((x * 7 + y * 13) % 5) as f32 * 0.1)),
            ..part(1, center, 3.0, texture)
        };
        let swatch = |color: u8| {
            let image = aurora_render::preview::Image {
                size: [1, 1],
                rgba: vec![color, color, color, 255].into(),
            };
            HashMap::from([(texture, Swatch::of(&image))])
        };
        let fine = bumpy(at).light(&swatch(200)).expect("light");
        let far = coarse(at).light(&swatch(200)).expect("light");
        assert!(fine.better(&far, true), "{} and {}", fine.indices.len(), far.indices.len());
        // a new colour of the same shape counts, a texture not come does not
        let painted = bumpy(at).light(&swatch(90)).expect("light");
        assert!(!fine.better(&painted, true));
        assert!(fine.better(&painted, false));
        // elsewhere it is the newer one that counts
        let moved = coarse(at + Vec3::X).light(&swatch(200)).expect("light");
        assert!(!fine.better(&moved, true));
    }

    #[test]
    fn a_surface_takes_its_texture_s_colours() {
        // red on the left, blue on the right
        let image = aurora_render::preview::Image {
            size: [2, 1],
            rgba: vec![255, 0, 0, 255, 0, 0, 255, 255].into(),
        };
        let texture = Uuid::from_u128(5);
        let swatches = HashMap::from([(texture, Swatch::of(&image))]);
        let part = part(1, Vec3::new(100.0, 100.0, 30.0), 3.0, texture);
        let light = part.light(&swatches).expect("light");
        for v in &light.vertices {
            let x = light.place(v).x;
            if x < 99.5 {
                assert_eq!(v.color, [255, 0, 0, 255], "{x}");
            }
            if (100.5..101.4).contains(&x) {
                assert_eq!(v.color, [0, 0, 255, 255], "{x}");
            }
        }
        // where it repeats, its mean
        let mut many = part;
        many.faces[0].uv = Some(([8.0, 8.0, 0.0, 0.0], 0.0));
        let light = many.light(&swatches).expect("light");
        assert!(
            light.vertices.iter().all(|v| v.color == [188, 0, 188, 255]),
            "{:?}",
            light.vertices[0]
        );
    }

    #[test]
    fn leaves_are_there_in_part_and_glass_is_not() {
        let image = |alpha: u8| aurora_render::preview::Image {
            size: [1, 1],
            rgba: vec![0, 128, 0, alpha].into(),
        };
        let texture = Uuid::from_u128(5);
        let light = |alpha| {
            let mut part = part(1, Vec3::new(100.0, 100.0, 30.0), 3.0, texture);
            part.faces[0].see_through = true;
            part.light(&HashMap::from([(texture, Swatch::of(&image(alpha)))]))
        };
        assert!(light(40).is_none());
        assert_eq!(light(128).expect("leaves").vertices[0].color, [0, 128, 0, 128]);
    }

    #[test]
    fn the_biggest_objects_of_a_crowded_region_are_kept() {
        let mut all = lights(&[1]);
        let each = all[0].indices.len() / 3;
        for id in 2..(TRIANGLES / each + 50) as u64 {
            let mut one = all[0].clone();
            (one.id, one.radius) = (id, 3.0 + id as f32 * 0.01);
            all.push(one);
        }
        let kept = RegionObjects::of(0, all);
        let triangles: usize = kept.objects.iter().map(|o| o.indices.len() / 3).sum();
        assert!(triangles <= TRIANGLES && triangles > TRIANGLES - each);
        assert!(!kept.objects.iter().any(|o| o.id == 1), "the smallest");
    }

    #[test]
    fn a_part_past_what_its_region_s_mesh_can_hold_is_cut() {
        let light = part(1, Vec3::new(-63.0, 100.0, 30.0), 3.0, Uuid::nil()).light(&HashMap::new());
        for l in light.iter() {
            assert!(l.vertices.iter().all(|v| l.place(v).x >= LOWEST - 0.01));
        }
        assert!(
            part(1, Vec3::new(-90.0, 100.0, 30.0), 3.0, Uuid::nil())
                .light(&HashMap::new())
                .is_none()
        );
    }

    #[test]
    fn regions_are_looked_at_in_turn_once_they_have_settled() {
        let start = Instant::now();
        let mut looks = Looks::default();
        let mut at = |s: u64, eye: (f64, f64)| {
            let cells = [(1000, 1000), (1001, 1000), (1009, 1000)];
            looks.next(cells.into_iter(), eye, 128.0, false, start + Duration::from_secs(s))
        };
        let eye = (256_200.0, 256_100.0);
        assert_eq!(at(0, eye), None, "just come");
        assert_eq!(at(13, eye), Some((1000, 1000)), "the nearest");
        assert_eq!(at(14, eye), None, "one at a time");
        assert_eq!(at(17, eye), Some((1001, 1000)));
        assert_eq!(at(21, eye), None, "the third is too far");
        assert_eq!(at(13 + 121, eye), Some((1000, 1000)), "again");
    }

    #[test]
    fn a_region_found_as_it_was_is_left_alone_longer() {
        let start = Instant::now();
        let mut looks = Looks::default();
        let cell = (1000, 1000);
        let at = |looks: &mut Looks, s: u64| {
            looks.next(
                [cell].into_iter(),
                (256_100.0, 256_100.0),
                128.0,
                false,
                start + Duration::from_secs(s),
            )
        };
        assert_eq!(at(&mut looks, 0), None);
        assert_eq!(at(&mut looks, 13), Some(cell));
        looks.found(cell, false);
        assert_eq!(at(&mut looks, 13 + 130), None);
        assert_eq!(at(&mut looks, 13 + 241), Some(cell));
        looks.found(cell, true);
        assert_eq!(at(&mut looks, 13 + 241 + 121), Some(cell), "changed: the usual wait");
        for _ in 0..9 {
            looks.found(cell, false);
        }
        assert_eq!(at(&mut looks, 13 + 241 + 121 + 601), Some(cell), "ten minutes at most");
    }

    #[test]
    fn slow_frames_put_a_look_off_but_not_for_ever() {
        let start = Instant::now();
        let mut looks = Looks::default();
        let mut at = |s: u64, slow| {
            looks.next(
                [(1000, 1000)].into_iter(),
                (256_100.0, 256_100.0),
                128.0,
                slow,
                start + Duration::from_secs(s),
            )
        };
        assert_eq!(at(0, true), None);
        assert_eq!(at(13, true), None, "slow");
        assert_eq!(at(60, true), None);
        assert_eq!(at(74, true), Some((1000, 1000)), "a minute later all the same");
        assert_eq!(at(200, true), None);
        assert_eq!(at(204, false), Some((1000, 1000)), "fast again");
    }

    #[test]
    fn the_mark_changes_with_what_shows_and_with_where_it_is_seen_from() {
        let look = |color: f32, eye: Vec3| {
            let mut found = Found {
                reach: 128.0,
                ..Default::default()
            };
            let mut part = part(1, Vec3::new(10.0, 10.0, 30.0), 3.0, Uuid::nil());
            part.geometry = GEOMETRY.with(Arc::clone);
            part.faces[0].color[0] = color;
            found.add(part);
            let look = Look {
                cell: (1, 1),
                origin: (0, 0),
                next: 0,
                found,
            };
            let mut found = look.done(eye);
            found.eye = eye;
            found
        };
        thread_local!(static GEOMETRY: Arc<GpuGeom> = part(1, Vec3::ZERO, 3.0, Uuid::nil()).geometry);
        let one = look(1.0, Vec3::ZERO).mark;
        assert_eq!(one, look(1.0, Vec3::ZERO).mark);
        assert_ne!(one, look(0.5, Vec3::ZERO).mark);
        let moved = look(1.0, Vec3::new(100.0, 0.0, 0.0));
        assert_ne!(one, moved.mark);
        assert!((moved.reach - 28.0).abs() < 1e-3, "in range all along");
    }

    #[test]
    fn a_weaker_machine_is_given_less() {
        assert_eq!(Limits::of(false, Some(24_000), 32), Limits::HIGH);
        assert_eq!(Limits::of(false, None, 32), Limits::HIGH, "unknown lowers nothing");
        assert_eq!(Limits::of(false, Some(6144), 32), Limits::MEDIUM);
        assert_eq!(Limits::of(false, Some(24_000), 8), Limits::MEDIUM);
        assert_eq!(Limits::of(true, Some(24_000), 32), Limits::LOW);
        assert_eq!(Limits::of(false, Some(2048), 32), Limits::LOW);
        assert_eq!(Limits::of(false, Some(24_000), 4), Limits::LOW);
        assert_eq!(Limits::named("low"), Some(Limits::LOW));
        assert_eq!(Limits::named("x"), None);
    }

    #[test]
    fn what_is_all_under_the_land_is_left_out() {
        assert!(buried(10.0, 2.0, [20.0, 19.0, 21.0]), "under every height around");
        assert!(!buried(10.0, 2.0, [20.0, 11.5, 21.0]), "out of the slope on one side");
        assert!(!buried(30.0, 2.0, [20.0]), "on the land");
        assert!(!buried(10.0, 2.0, []), "no land known");
    }

    #[test]
    fn what_stands_inside_a_closed_building_is_left_out() {
        // a house of 12 x 10 x 6 m, turned
        let turn = glam::Quat::from_rotation_z(0.6);
        let at = Vec3::new(100.0, 100.0, 25.0);
        let house = Mat4::from_scale_rotation_translation(Vec3::new(12.0, 10.0, 6.0), turn, at);
        assert!(inside(house, at + turn * Vec3::new(3.0, 2.0, 0.0), 1.5));
        assert!(!inside(house, at + turn * Vec3::new(5.0, 0.0, 0.0), 1.5), "through a wall");
        assert!(!inside(house, at + Vec3::new(0.0, 0.0, 4.0), 1.5), "on the roof");

        let with = |id: u64, center: Vec3, radius: f32, model: Mat4, see_through: bool| {
            let mut p = part(id, center, radius, Uuid::nil());
            p.faces[0].model = model;
            p.faces[0].see_through = see_through;
            p
        };
        let sofa = |id: u64| part(id, at + turn * Vec3::new(2.0, 1.0, -1.0), 1.6, Uuid::nil());
        let radius = Vec3::new(6.0, 5.0, 3.0).length();
        let found = enclosed(&[with(1, at, radius, house, false), sofa(2)]);
        assert_eq!(found, HashSet::from([2]), "the sofa, not the house");
        assert!(
            enclosed(&[with(1, at, radius, house, true), sofa(2)]).is_empty(),
            "behind glass it shows"
        );
        let island = Mat4::from_scale_rotation_translation(Vec3::new(120.0, 120.0, 40.0), glam::Quat::IDENTITY, at);
        assert!(
            enclosed(&[with(1, at, 85.0, island, false), sofa(2)]).is_empty(),
            "an island's box holds what stands on it"
        );
        let shed = Mat4::from_scale_rotation_translation(Vec3::new(3.0, 3.0, 3.0), glam::Quat::IDENTITY, at);
        assert!(
            enclosed(&[with(1, at, 2.6, shed, false), part(2, at, 0.5, Uuid::nil())]).is_empty(),
            "too small a room"
        );
    }
}

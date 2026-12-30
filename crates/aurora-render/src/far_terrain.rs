//! Far terrain (Aurora's own, off by default): the land past the draw
//! distance, as a few hundred low-detail patches of the world map.
//!
//! The viewer (far_terrain/ there) chooses the patches and makes their data
//! in the background: a grid of heights and a compressed picture each. Here
//! they are kept on the GPU, culled and given their detail by a compute
//! shader (far_terrain_cull.wgsl), and drawn last in scene pass A, where
//! most of what is hidden is already covered (far_terrain.wgsl). It takes
//! no part in the prepass, the shadows, the probes nor the picking passes.

use crate::compute_modules::ComputeModules;
use crate::far_objects::{Camera, FarModelDraw, FarObjects};
use crate::pipeline_cache::CachedPipelines;
use bytemuck::{Pod, Zeroable};
use glam::{Mat4, Vec3, Vec4};
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

/// Vertices along a patch's side.
pub const SIDE: usize = 33;
/// Heights kept along it: one more on either side, for the light along the
/// border to be its neighbour's.
pub const KEPT: usize = SIDE + 2;
/// Texels along a patch's picture.
pub const PICTURE: u32 = 256;
/// Grid steps between the vertices of each level of detail.
pub const STRIDES: [usize; 4] = [1, 2, 4, 32];
/// Patches kept on the GPU at most (44 MB of compressed pictures).
pub const MAX_PATCHES: u32 = 512;
/// Patches sent to the GPU in one frame at most.
const UPLOADS: usize = 24;
/// Frames a patch no longer drawn keeps its place.
const KEPT_FRAMES: u64 = 240;

/// A plain block for something that stands on the land: its corner and sides
/// in 256ths of the patch, its foot and top (m).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FarBlock {
    pub x: u8,
    pub y: u8,
    pub w: u8,
    pub h: u8,
    pub foot: f32,
    pub top: f32,
}

/// Blocks on a patch at most.
pub const BLOCKS: usize = 128;

/// One patch's data, the same wherever it is drawn. Built off the frame.
pub struct FarPatch {
    /// Never given twice: what the GPU's copy is known by.
    pub id: u64,
    /// `KEPT` x `KEPT` heights (m), south-west first; the outer ones are
    /// not drawn.
    pub heights: Vec<f32>,
    /// BC7 mips of the `PICTURE` px map picture, north up.
    pub picture: crate::bc7::Chain,
    /// What stands on it, at most `BLOCKS`.
    pub blocks: Vec<FarBlock>,
    /// How far each level of detail strays from the finest (m).
    pub errors: [f32; 4],
    /// Lowest and highest (m).
    pub range: [f32; 2],
    /// Whether the last frame drew it (`FarPatch::shown`).
    shown: AtomicBool,
}

impl FarPatch {
    /// None when a size is wrong.
    pub fn new(id: u64, heights: Vec<f32>, picture: crate::bc7::Chain, mut blocks: Vec<FarBlock>) -> Option<FarPatch> {
        let fits = picture.first().is_some_and(|(w, h, _)| (*w, *h) == (PICTURE, PICTURE)) && picture.len() == mips() as usize;
        if heights.len() != KEPT * KEPT || !fits || heights.iter().any(|h| !h.is_finite()) {
            return None;
        }
        let drawn: Vec<f32> = (0..SIDE * SIDE).map(|k| heights[at(k % SIDE, k / SIDE)]).collect();
        blocks.retain(|b| b.foot.is_finite() && b.top.is_finite() && b.w > 0 && b.h > 0);
        blocks.truncate(BLOCKS);
        let tops = blocks.iter().map(|b| b.top);
        let range = drawn
            .iter()
            .copied()
            .chain(tops)
            .fold([f32::MAX, f32::MIN], |[lo, hi], h| [lo.min(h), hi.max(h)]);
        Some(FarPatch {
            id,
            errors: STRIDES.map(|s| level_error(&drawn, s)),
            range,
            heights,
            picture,
            blocks,
            shown: AtomicBool::new(false),
        })
    }
}

impl FarPatch {
    /// Whether the last frame drew it: asked of a frame, a patch waits for
    /// the pipelines (some seconds the first time) and for its turn to be
    /// sent to the GPU. What it hides is still seen until then.
    pub fn shown(&self) -> bool {
        self.shown.load(Ordering::Relaxed)
    }

    /// Its height (m) at the share (`x`, `y`) of its sides.
    pub fn height(&self, x: f32, y: f32) -> f32 {
        let last = (SIDE - 1) as f32;
        let (fx, fy) = (x.clamp(0.0, 1.0) * last, y.clamp(0.0, 1.0) * last);
        let (i, j) = ((fx as usize).min(SIDE - 2), (fy as usize).min(SIDE - 2));
        let (tx, ty) = (fx - i as f32, fy - j as f32);
        let h = |i, j| self.heights[at(i, j)];
        let (south, north) = (
            h(i, j) * (1.0 - tx) + h(i + 1, j) * tx,
            h(i, j + 1) * (1.0 - tx) + h(i + 1, j + 1) * tx,
        );
        south * (1.0 - ty) + north * ty
    }
}

/// Where a patch keeps the height of one of its vertices.
pub fn at(x: usize, y: usize) -> usize {
    (y + 1) * KEPT + x + 1
}

/// A patch where a frame draws it.
#[derive(Clone)]
pub struct FarDraw {
    pub patch: Arc<FarPatch>,
    /// South-west corner (region m) and side (m).
    pub origin: [f32; 2],
    pub size: f32,
    /// The 8 x 8 chunks of 32 m with real terrain, row by row from the
    /// south; only a single region's patch has any.
    pub real: Option<[u32; 2]>,
}

/// A 256 m square with real terrain: its corner (region m), and its chunks
/// as `FarDraw::real`.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct RealLand {
    pub origin: [f32; 2],
    pub real: [u32; 2],
}

impl RealLand {
    /// Whether `p` is in the column of one of its chunks, at any height.
    fn holds(&self, p: Vec3) -> bool {
        let (x, y) = ((p.x - self.origin[0]) / 256.0, (p.y - self.origin[1]) / 256.0);
        if !(0.0..1.0).contains(&x) || !(0.0..1.0).contains(&y) {
            return false;
        }
        let chunk = (y * 8.0) as u32 * 8 + (x * 8.0) as u32;
        self.real[(chunk / 32) as usize] & (1 << (chunk % 32)) != 0
    }
}

/// What a frame draws.
#[derive(Clone)]
pub struct FarFrame {
    pub draws: Arc<Vec<FarDraw>>,
    /// The light objects of the regions around, the nearest first.
    pub models: Arc<Vec<FarModelDraw>>,
    /// The smallest of their objects drawn (pixels across).
    pub model_pixels: f32,
    /// The real terrain, drawn whole however far it is.
    pub land: Arc<Vec<RealLand>>,
    /// Past that (m from the camera), what is not on it is the far
    /// terrain's, the sea included.
    pub start: f32,
    /// The width of the blocks' crossfade (m).
    pub band: f32,
    /// Where the real objects end (the draw distance): the blocks start.
    pub objects: f32,
    /// How much nearer than `objects` the light objects already show, drawn
    /// a little behind the real ones (m): while the scene's objects fade at
    /// the draw distance, a copy is there before its object fades out and
    /// until it has faded in, so one dissolves into the other. 0: none.
    pub objects_lead: f32,
    /// How far it goes (m), and the last part it fades out over.
    pub reach: f32,
    pub fade: f32,
    /// The water's height, and the height nothing is drawn under.
    pub water: f32,
    pub floor: f32,
    /// A square of the land around to survey with this frame.
    pub survey: Option<Arc<crate::far_survey::Survey>>,
}

/// (not the patches' data: thousands of numbers each)
impl std::fmt::Debug for FarFrame {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FarFrame")
            .field("draws", &self.draws.len())
            .field("models", &self.models.len())
            .field("start", &self.start)
            .field("reach", &self.reach)
            .finish_non_exhaustive()
    }
}

impl FarFrame {
    /// Whether the far terrain is what is drawn at `p`: where the real one
    /// has not come. The sea all around it is not (its points are lost with
    /// it only past `start`).
    pub fn covers(&self, eye: Vec3, p: Vec3) -> bool {
        let real = self.land.iter().any(|land| land.holds(p));
        if !real && !self.draws.is_empty() && eye.distance(p) > self.start {
            return true;
        }
        if self.models.iter().any(|m| m.covers(eye, p, self.objects)) {
            return true;
        }
        self.draws.iter().any(|d| {
            let (x, y) = ((p.x - d.origin[0]) / d.size, (p.y - d.origin[1]) / d.size);
            if !(0.0..1.0).contains(&x) || !(0.0..1.0).contains(&y) {
                return false;
            }
            let (bx, by) = (x * 256.0, y * 256.0);
            // (the real ground beside a block is not it: a wall's points are
            // read a little off it, the ground's are near the ground)
            let around = if real && p.z < d.patch.height(x, y) + 1.0 { 0.0 } else { 1.0 };
            if eye.distance(p) > self.objects
                && d.patch.blocks.iter().any(|b| {
                    let (x0, y0) = (f32::from(b.x) - around, f32::from(b.y) - around);
                    let (x1, y1) = (f32::from(b.x) + f32::from(b.w) + around, f32::from(b.y) + f32::from(b.h) + around);
                    bx >= x0 && bx <= x1 && by >= y0 && by <= y1 && p.z < b.top + 1.0
                })
            {
                return true;
            }
            // (a little under its highest: what stands on it is not it)
            !real && p.z > self.water + 0.5 && p.z < d.patch.range[1] + 2.0
        })
    }
}

/// How far the grid with a vertex every `stride` strays from the whole one.
fn level_error(heights: &[f32], stride: usize) -> f32 {
    if stride <= 1 {
        return 0.0;
    }
    let at = |x: usize, y: usize| heights[y * SIDE + x];
    let mut worst = 0.0f32;
    for y in 0..SIDE {
        for x in 0..SIDE {
            let (x0, y0) = (
                (x / stride * stride).min(SIDE - 1 - stride),
                (y / stride * stride).min(SIDE - 1 - stride),
            );
            let (fx, fy) = ((x - x0) as f32 / stride as f32, (y - y0) as f32 / stride as f32);
            let (a, b) = (at(x0, y0), at(x0 + stride, y0));
            let (c, d) = (at(x0, y0 + stride), at(x0 + stride, y0 + stride));
            // the two triangles of the cell, split from south-west to north-east
            let h = if fx >= fy {
                a + (b - a) * fx + (d - b) * fy
            } else {
                a + (c - a) * fy + (d - c) * fx
            };
            worst = worst.max((at(x, y) - h).abs());
        }
    }
    worst
}

/// The four levels' triangles, one after the other: (indices, first index and
/// count of each). The grid's vertices come first, then each edge's again
/// for the skirt that hides the steps between neighbours of other levels.
fn indices() -> (Vec<u16>, [(u32, u32); 4]) {
    let mut out: Vec<u16> = Vec::new();
    let mut ranges = [(0, 0); 4];
    let last = SIDE - 1;
    let top = |edge: usize, k: usize| match edge {
        0 => k,
        1 => k * SIDE + last,
        2 => last * SIDE + k,
        _ => k * SIDE,
    } as u16;
    let hung = |edge: usize, k: usize| (SIDE * SIDE + edge * SIDE + k) as u16;
    for (range, stride) in ranges.iter_mut().zip(STRIDES) {
        let first = out.len();
        for y in (0..last).step_by(stride) {
            for x in (0..last).step_by(stride) {
                let a = (y * SIDE + x) as u16;
                let b = a + stride as u16;
                let c = a + (stride * SIDE) as u16;
                let d = c + stride as u16;
                out.extend_from_slice(&[a, b, d, a, d, c]);
            }
        }
        for edge in 0..4 {
            for k in (0..last).step_by(stride) {
                // left to right seen from outside
                let (l, r) = if edge < 2 { (k, k + stride) } else { (k + stride, k) };
                out.extend_from_slice(&[
                    hung(edge, l),
                    hung(edge, r),
                    top(edge, r),
                    hung(edge, l),
                    top(edge, r),
                    top(edge, l),
                ]);
            }
        }
        *range = (first as u32, (out.len() - first) as u32);
    }
    (out, ranges)
}

/// Triangles of each level of detail.
pub fn level_triangles() -> [u32; 4] {
    indices().1.map(|(_, n)| n / 3)
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Node {
    origin: [f32; 2],
    size: f32,
    slot: u32,
    heights: [f32; 2],
    skirt: f32,
    real: u32,
    mask: [u32; 2],
    blocks: [u32; 2],
    errors: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Params {
    planes: [[f32; 4]; 5],
    eye: [f32; 4],
    reach: [f32; 4],
    sea: [f32; 4],
    jitter: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Args {
    index_count: u32,
    instance_count: u32,
    first_index: u32,
    base_vertex: i32,
    first_instance: u32,
}

fn profiled() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("AURORA_PROFILE").is_some())
}

/// Reference of `cull` in far_terrain_cull.wgsl (kept line for line): the
/// level a patch is drawn at, None when it is not.
fn cull(node: &Node, far: &Params) -> Option<usize> {
    let [ex, ey, ez, pixels] = far.eye;
    let (lo, hi) = (node.origin, node.origin.map(|v| v + node.size));
    let outside = |lo: f32, hi: f32, e: f32| (lo - e).max(e - hi).max(0.0);
    let near = outside(lo[0], hi[0], ex).hypot(outside(lo[1], hi[1], ey));
    let farthest = (lo[0] - ex)
        .abs()
        .max((hi[0] - ex).abs())
        .hypot((lo[1] - ey).abs().max((hi[1] - ey).abs()));
    if near > far.reach[2] {
        return None;
    }
    let bend = far.sea[3];
    let bottom = node.heights[0] - node.skirt - farthest * farthest * bend;
    let top = node.heights[1] - near * near * bend;
    if bend > 0.0 {
        let up = (ez - far.sea[0]).max(1.0);
        let stands = (node.heights[1] - far.sea[0]).max(0.0);
        if near > ((up / bend).sqrt() + (stands / bend).sqrt()) * 1.02 {
            return None;
        }
    }
    let center = Vec3::new((lo[0] + hi[0]) * 0.5, (lo[1] + hi[1]) * 0.5, (top + bottom) * 0.5);
    let half = Vec3::new(node.size * 0.5, node.size * 0.5, (top - bottom) * 0.5);
    for p in far.planes {
        let n = Vec3::new(p[0], p[1], p[2]);
        if n.dot(center) + p[3] + n.abs().dot(half) < 0.0 {
            return None;
        }
    }
    let eye = Vec3::new(ex, ey, ez);
    let nearest = eye.clamp(Vec3::new(lo[0], lo[1], node.heights[0]), Vec3::new(hi[0], hi[1], node.heights[1]));
    let allowed = PIXELS * eye.distance(nearest).max(1.0) / pixels;
    Some((1..4).rfind(|&l| node.errors[l] <= allowed).unwrap_or(0))
}

/// The shader's: an error of fewer pixels does not show.
const PIXELS: f32 = 1.5;

/// The skirt's depth (m): past the coarsest level's error, and past the
/// step between two neighbours one size apart.
fn skirt(size: f32, range: [f32; 2]) -> f32 {
    (size * 0.01 + (range[1] - range[0]) * 0.1).clamp(4.0, 80.0)
}

/// What the pipelines depend on: samples, the G-buffer, Ray Reconstruction's
/// base colour, the shaders' optional paths (the scene's).
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) struct Key {
    pub samples: u32,
    pub gbuf: Option<wgpu::TextureFormat>,
    pub albedo: bool,
    pub paths: crate::shader_paths::ShaderPaths,
}

pub(crate) struct Formats {
    pub color: wgpu::TextureFormat,
    pub depth: wgpu::TextureFormat,
}

/// The frame's camera, as the far terrain needs it.
pub(crate) struct View {
    pub view_proj: Mat4,
    pub eye: Vec3,
    pub pixels_per_radian: f32,
    /// Planet curvature's 1 / 2R.
    pub curvature: f32,
    /// The dither's offset.
    pub jitter: f32,
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct BlockArgs {
    vertex_count: u32,
    instance_count: u32,
    first_vertex: u32,
    first_instance: u32,
}

/// A block as the shader reads it.
fn packed(b: &FarBlock) -> [f32; 4] {
    [f32::from_bits(u32::from_le_bytes([b.x, b.y, b.w, b.h])), b.foot, b.top, 0.0]
}

/// Bytes of a patch's blocks on the GPU.
const BLOCK_BYTES: u64 = (BLOCKS * 16) as u64;

/// Takes in that the frame draws `now`, after one that drew `was`.
fn mark(was: &mut Vec<Arc<FarPatch>>, now: Vec<Arc<FarPatch>>) {
    let ids: std::collections::HashSet<u64> = now.iter().map(|p| p.id).collect();
    for patch in was.iter().filter(|p| !ids.contains(&p.id)) {
        patch.shown.store(false, Ordering::Relaxed);
    }
    for patch in &now {
        patch.shown.store(true, Ordering::Relaxed);
    }
    *was = now;
}

struct Store {
    capacity: u32,
    blocks: wgpu::Buffer,
    block_args: wgpu::Buffer,
    pictures: wgpu::Texture,
    heights: wgpu::Buffer,
    nodes: wgpu::Buffer,
    visible: wgpu::Buffer,
    draw_group: wgpu::BindGroup,
    cull_group: wgpu::BindGroup,
}

struct Slot {
    id: u64,
    used: u64,
}

pub(crate) struct FarTerrain {
    draw_layout: wgpu::BindGroupLayout,
    cull_layout: wgpu::BindGroupLayout,
    cull: wgpu::ComputePipeline,
    sampler: wgpu::Sampler,
    indices: wgpu::Buffer,
    ranges: [(u32, u32); 4],
    params: wgpu::Buffer,
    args: wgpu::Buffer,
    /// BC7, or the decoded pictures where the device has no BC textures.
    format: wgpu::TextureFormat,
    store: Option<Store>,
    objects: FarObjects,
    slots: Vec<Option<Slot>>,
    places: HashMap<u64, u32>,
    pipeline: Option<(Key, [wgpu::RenderPipeline; 3])>,
    building: Option<(Key, std::sync::mpsc::Receiver<[wgpu::RenderPipeline; 3]>)>,
    frame: u64,
    /// Patches the frame may draw (0: none).
    count: u32,
    /// Whether the frame has its pipelines and its parameters.
    ready: bool,
    /// The patches the last frame drew.
    shown: Vec<Arc<FarPatch>>,
    triangles: u32,
    /// Some patch has blocks on it.
    blocks: bool,
    /// The video memory refused the store: not asked again for a while.
    refused: Option<std::time::Instant>,
}

/// The scene's shaders with the far terrain's behind them.
pub(crate) fn shader_source(features: wgpu::Features, paths: crate::shader_paths::ShaderPaths) -> String {
    format!(
        "{}\n{}\n{}\n{}",
        crate::renderer::common_shader_for(paths),
        paths.apply(&crate::object_shader_source(features)),
        crate::env_shader_source(features),
        include_str!("shaders/far_terrain.wgsl"),
    )
}

fn mips() -> u32 {
    PICTURE.ilog2() + 1
}

pub(crate) fn buffer(device: &wgpu::Device, label: &str, size: u64, usage: wgpu::BufferUsages) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some(label),
        size,
        usage: usage | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

fn entry(binding: u32, visibility: wgpu::ShaderStages, ty: wgpu::BindingType) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility,
        ty,
        count: None,
    }
}

fn storage(read_only: bool) -> wgpu::BindingType {
    wgpu::BindingType::Buffer {
        ty: wgpu::BufferBindingType::Storage { read_only },
        has_dynamic_offset: false,
        min_binding_size: None,
    }
}

const UNIFORM: wgpu::BindingType = wgpu::BindingType::Buffer {
    ty: wgpu::BufferBindingType::Uniform,
    has_dynamic_offset: false,
    min_binding_size: None,
};

/// (turned off, or the device lost: nothing is drawn any more)
impl Drop for FarTerrain {
    fn drop(&mut self) {
        mark(&mut self.shown, Vec::new());
    }
}

impl FarTerrain {
    pub fn new(device: &wgpu::Device, queue: &wgpu::Queue) -> FarTerrain {
        use wgpu::ShaderStages as S;
        let draw_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("far terrain"),
            entries: &[
                entry(0, S::VERTEX, storage(true)),
                entry(1, S::VERTEX, storage(true)),
                entry(2, S::VERTEX, storage(true)),
                entry(3, S::VERTEX_FRAGMENT, UNIFORM),
                entry(
                    4,
                    S::FRAGMENT,
                    wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2Array,
                        multisampled: false,
                    },
                ),
                entry(5, S::FRAGMENT, wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering)),
                entry(6, S::VERTEX, storage(true)),
            ],
        });
        let cull_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("far terrain cull"),
            entries: &[
                entry(0, S::COMPUTE, storage(true)),
                entry(1, S::COMPUTE, storage(false)),
                entry(2, S::COMPUTE, storage(false)),
                entry(3, S::COMPUTE, UNIFORM),
                entry(4, S::COMPUTE, storage(false)),
            ],
        });
        let module = device.create_compute_module(wgpu::ShaderModuleDescriptor {
            label: Some("far terrain cull"),
            source: wgpu::ShaderSource::Wgsl(include_str!("shaders/far_terrain_cull.wgsl").into()),
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("far terrain cull"),
            bind_group_layouts: &[Some(&cull_layout)],
            immediate_size: 0,
        });
        let cull = device.create_compute_pipeline_cached(&wgpu::ComputePipelineDescriptor {
            label: Some("far terrain cull"),
            layout: Some(&layout),
            module: &module,
            entry_point: Some("cull"),
            compilation_options: Default::default(),
            cache: None,
        });
        let (data, ranges) = indices();
        // (a write is a multiple of four bytes)
        let bytes: &[u8] = bytemuck::cast_slice(&data);
        let index_buffer = buffer(device, "far terrain indices", bytes.len() as u64, wgpu::BufferUsages::INDEX);
        queue.write_buffer(&index_buffer, 0, bytes);
        let format = if device.features().contains(wgpu::Features::TEXTURE_COMPRESSION_BC) {
            wgpu::TextureFormat::Bc7RgbaUnormSrgb
        } else {
            wgpu::TextureFormat::Rgba8UnormSrgb
        };
        FarTerrain {
            draw_layout,
            cull_layout,
            cull,
            sampler: device.create_sampler(&wgpu::SamplerDescriptor {
                label: Some("far terrain"),
                mag_filter: wgpu::FilterMode::Linear,
                min_filter: wgpu::FilterMode::Linear,
                mipmap_filter: wgpu::MipmapFilterMode::Linear,
                anisotropy_clamp: 8,
                ..Default::default()
            }),
            indices: index_buffer,
            ranges,
            params: buffer(
                device,
                "far terrain params",
                std::mem::size_of::<Params>() as u64,
                wgpu::BufferUsages::UNIFORM,
            ),
            args: buffer(
                device,
                "far terrain draws",
                4 * std::mem::size_of::<Args>() as u64,
                wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::INDIRECT,
            ),
            format,
            store: None,
            objects: FarObjects::new(device),
            slots: Vec::new(),
            places: HashMap::new(),
            pipeline: None,
            building: None,
            frame: 0,
            count: 0,
            ready: false,
            shown: Vec::new(),
            triangles: 0,
            blocks: false,
            refused: None,
        }
    }

    /// The store for `capacity` patches; an earlier one's pictures and
    /// heights are copied over by `grow`.
    fn make_store(&self, device: &wgpu::Device, capacity: u32) -> Store {
        let pictures = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("far terrain pictures"),
            size: wgpu::Extent3d {
                width: PICTURE,
                height: PICTURE,
                depth_or_array_layers: capacity,
            },
            mip_level_count: mips(),
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: self.format,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let storage = wgpu::BufferUsages::STORAGE;
        let heights = buffer(
            device,
            "far terrain heights",
            u64::from(capacity) * (KEPT * KEPT * 4) as u64,
            storage | wgpu::BufferUsages::COPY_SRC,
        );
        let nodes = buffer(
            device,
            "far terrain patches",
            u64::from(capacity) * std::mem::size_of::<Node>() as u64,
            storage,
        );
        let visible = buffer(device, "far terrain visible", u64::from(capacity) * 4 * 4, storage);
        let blocks = buffer(
            device,
            "far terrain blocks",
            u64::from(capacity) * BLOCK_BYTES,
            storage | wgpu::BufferUsages::COPY_SRC,
        );
        let block_args = buffer(
            device,
            "far terrain block draws",
            u64::from(capacity) * std::mem::size_of::<BlockArgs>() as u64,
            storage | wgpu::BufferUsages::INDIRECT,
        );
        let view = pictures.create_view(&wgpu::TextureViewDescriptor {
            dimension: Some(wgpu::TextureViewDimension::D2Array),
            ..Default::default()
        });
        let bind = |binding, resource| wgpu::BindGroupEntry { binding, resource };
        let draw_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("far terrain"),
            layout: &self.draw_layout,
            entries: &[
                bind(0, nodes.as_entire_binding()),
                bind(1, heights.as_entire_binding()),
                bind(2, visible.as_entire_binding()),
                bind(3, self.params.as_entire_binding()),
                bind(4, wgpu::BindingResource::TextureView(&view)),
                bind(5, wgpu::BindingResource::Sampler(&self.sampler)),
                bind(6, blocks.as_entire_binding()),
            ],
        });
        let cull_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("far terrain cull"),
            layout: &self.cull_layout,
            entries: &[
                bind(0, nodes.as_entire_binding()),
                bind(1, self.args.as_entire_binding()),
                bind(2, visible.as_entire_binding()),
                bind(3, self.params.as_entire_binding()),
                bind(4, block_args.as_entire_binding()),
            ],
        });
        Store {
            capacity,
            blocks,
            block_args,
            pictures,
            heights,
            nodes,
            visible,
            draw_group,
            cull_group,
        }
    }

    /// Room for `wanted` patches, the ones already there kept. Whether some
    /// were copied over.
    fn grow(&mut self, device: &wgpu::Device, encoder: &mut wgpu::CommandEncoder, wanted: u32) -> bool {
        let most = device.limits().max_texture_array_layers.min(MAX_PATCHES);
        let capacity = wanted.next_multiple_of(64).clamp(64, most);
        if self.store.as_ref().is_some_and(|s| s.capacity >= capacity) {
            return false;
        }
        if self.refused.is_some_and(|t| t.elapsed().as_secs() < 30) {
            return false;
        }
        let (store, refused) = crate::gpu_alloc::scoped(device, || self.make_store(device, capacity));
        if refused {
            log::warn!("far terrain: the video memory refused {capacity} patches");
            self.refused = Some(std::time::Instant::now());
            return false;
        }
        if let Some(old) = &self.store {
            for level in 0..mips() {
                let side = (PICTURE >> level).max(1);
                // (a compressed level is copied in whole blocks)
                let side = if self.format.is_compressed() {
                    side.next_multiple_of(4)
                } else {
                    side
                };
                let at = |texture| wgpu::TexelCopyTextureInfo {
                    texture,
                    mip_level: level,
                    origin: wgpu::Origin3d::ZERO,
                    aspect: wgpu::TextureAspect::All,
                };
                encoder.copy_texture_to_texture(
                    at(&old.pictures),
                    at(&store.pictures),
                    wgpu::Extent3d {
                        width: side,
                        height: side,
                        depth_or_array_layers: old.capacity,
                    },
                );
            }
            encoder.copy_buffer_to_buffer(&old.heights, 0, &store.heights, 0, old.heights.size());
            encoder.copy_buffer_to_buffer(&old.blocks, 0, &store.blocks, 0, old.blocks.size());
        }
        self.slots.resize_with(capacity as usize, || None);
        self.store.replace(store).is_some()
    }

    fn upload(&self, queue: &wgpu::Queue, slot: u32, patch: &FarPatch) {
        let Some(store) = &self.store else { return };
        queue.write_buffer(
            &store.heights,
            u64::from(slot) * (KEPT * KEPT * 4) as u64,
            bytemuck::cast_slice(&patch.heights),
        );
        if !patch.blocks.is_empty() {
            let blocks: Vec<[f32; 4]> = patch.blocks.iter().map(packed).collect();
            queue.write_buffer(&store.blocks, u64::from(slot) * BLOCK_BYTES, bytemuck::cast_slice(&blocks));
        }
        for (level, (w, h, blocks)) in patch.picture.iter().enumerate() {
            let decoded;
            let compressed = self.format.is_compressed();
            let (bytes, row, size) = if compressed {
                (blocks, w.div_ceil(4) * 16, (w.next_multiple_of(4), h.next_multiple_of(4)))
            } else {
                let Some(d) = crate::bc7::decode_level(blocks, *w, *h) else {
                    return;
                };
                decoded = d;
                (&decoded, w * 4, (*w, *h))
            };
            queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: &store.pictures,
                    mip_level: level as u32,
                    origin: wgpu::Origin3d { x: 0, y: 0, z: slot },
                    aspect: wgpu::TextureAspect::All,
                },
                bytes,
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(row),
                    rows_per_image: None,
                },
                wgpu::Extent3d {
                    width: size.0,
                    height: size.1,
                    depth_or_array_layers: 1,
                },
            );
        }
    }

    /// A place for `id`: its own, a free one, or that of a patch no longer
    /// drawn. None when all are in use.
    fn place(&mut self, id: u64) -> Option<(u32, bool)> {
        if let Some(&slot) = self.places.get(&id) {
            if let Some(Some(s)) = self.slots.get_mut(slot as usize) {
                s.used = self.frame;
            }
            return Some((slot, false));
        }
        let free = self.slots.iter().position(Option::is_none).or_else(|| {
            let (i, used) = self
                .slots
                .iter()
                .enumerate()
                .filter_map(|(i, s)| s.as_ref().map(|s| (i, s.used)))
                .min_by_key(|&(_, used)| used)?;
            (used + 2 < self.frame).then_some(i)
        })?;
        if let Some(old) = self.slots[free].replace(Slot { id, used: self.frame }) {
            self.places.remove(&old.id);
        }
        self.places.insert(id, free as u32);
        Some((free as u32, true))
    }

    /// The pipeline for `key`, made on a thread of its own the first time;
    /// nothing is drawn until it is there.
    fn follow_pipeline(&mut self, device: &wgpu::Device, layouts: [&wgpu::BindGroupLayout; 3], key: Key, formats: Formats, wait: bool) {
        if self.pipeline.as_ref().is_some_and(|(k, _)| *k == key) {
            return;
        }
        if self.building.as_ref().is_none_or(|(k, _)| *k != key) {
            let (tx, rx) = std::sync::mpsc::sync_channel(1);
            let (device, far) = (device.clone(), [self.draw_layout.clone(), self.objects.layout().clone()]);
            let [frame, records, textures] = layouts.map(Clone::clone);
            let cache = crate::pipeline_cache::capture(&device);
            let spawned = std::thread::Builder::new().name("aurora-far-terrain".into()).spawn(move || {
                let _cache = crate::pipeline_cache::enter(&cache);
                let _ = tx.send(make_pipeline(
                    &device,
                    [&frame, &records, &textures],
                    [&far[0], &far[1]],
                    key,
                    formats,
                ));
            });
            if let Err(e) = spawned {
                log::error!("far terrain: cannot start its pipeline thread: {e}");
            }
            self.building = Some((key, rx));
        }
        let Some((_, rx)) = &self.building else { return };
        let made = if wait { rx.recv().ok() } else { rx.try_recv().ok() };
        if let Some(pipeline) = made {
            self.pipeline = Some((key, pipeline));
            self.building = None;
        }
    }

    /// The frame's patches: the new ones sent to the GPU, then all culled.
    /// `wait`: a photo waits for what it needs.
    #[allow(clippy::too_many_arguments)]
    pub fn prepare(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        layouts: [&wgpu::BindGroupLayout; 3],
        key: Key,
        formats: Formats,
        far: &FarFrame,
        view: View,
        wait: bool,
    ) {
        let View {
            view_proj,
            eye,
            pixels_per_radian,
            curvature,
            jitter,
        } = view;
        self.frame += 1;
        self.count = 0;
        self.triangles = 0;
        self.ready = false;
        self.follow_pipeline(device, layouts, key, formats, wait);
        if self.pipeline.as_ref().is_none_or(|(k, _)| *k != key) {
            mark(&mut self.shown, Vec::new());
            return;
        }
        let planes = crate::gpu_cull::view_planes(view_proj);
        let params = |count: u32| Params {
            planes: std::array::from_fn(|i| planes[i].to_array()),
            eye: eye.extend(pixels_per_radian.max(1.0)).to_array(),
            reach: [0.0, 0.0, far.reach, far.fade],
            sea: Vec4::new(far.water, far.floor, count as f32, curvature).to_array(),
            jitter: [jitter, far.objects, far.band, 0.0],
        };
        let drawn = self.prepare_patches(device, queue, encoder, far, &params, wait);
        mark(&mut self.shown, drawn);
        // (where all the land has come no patch is left, the objects are)
        queue.write_buffer(&self.params, 0, bytemuck::bytes_of(&params(self.count)));
        self.objects.prepare(
            device,
            queue,
            &self.params,
            &far.models,
            far.objects - far.objects_lead,
            far.objects_lead > 0.0,
            &Camera {
                eye,
                planes,
                pixels_per_radian,
                smallest: far.model_pixels,
                curvature,
            },
            wait,
        );
        self.ready = true;
    }

    /// The patches' part of `prepare`: those the frame draws.
    fn prepare_patches(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        far: &FarFrame,
        params: &dyn Fn(u32) -> Params,
        wait: bool,
    ) -> Vec<Arc<FarPatch>> {
        if far.draws.is_empty() {
            return Vec::new();
        }
        // (with room for the patches they take the place of)
        // (what is kept is copied by this frame's commands, after its writes:
        // nothing new may be written with them)
        let grown = self.grow(device, encoder, far.draws.len() as u32 * 5 / 4);
        let Some(capacity) = self.store.as_ref().map(|s| s.capacity) else {
            return Vec::new();
        };
        let mut nodes = Vec::with_capacity(far.draws.len().min(capacity as usize));
        let mut drawn = Vec::with_capacity(nodes.capacity());
        let mut uploads = 0;
        for draw in far.draws.iter() {
            let known = self.places.contains_key(&draw.patch.id);
            if !known && (grown || (uploads >= UPLOADS && !wait)) {
                continue;
            }
            let Some((slot, new)) = self.place(draw.patch.id) else {
                continue;
            };
            if new {
                uploads += 1;
                self.upload(queue, slot, &draw.patch);
            }
            drawn.push(draw.patch.clone());
            nodes.push(Node {
                origin: draw.origin,
                size: draw.size,
                slot,
                heights: draw.patch.range,
                skirt: skirt(draw.size, draw.patch.range),
                real: u32::from(draw.real.is_some()),
                mask: draw.real.unwrap_or_default(),
                blocks: [draw.patch.blocks.len() as u32, 0],
                errors: draw.patch.errors,
            });
        }
        // what nothing has drawn for a while gives its place back
        if self.frame.is_multiple_of(60) {
            for s in &mut self.slots {
                if let Some(slot) = s
                    && slot.used + KEPT_FRAMES < self.frame
                {
                    self.places.remove(&slot.id);
                    *s = None;
                }
            }
        }
        let count = nodes.len() as u32;
        let Some(store) = self.store.as_ref().filter(|_| count > 0) else {
            return Vec::new();
        };
        queue.write_buffer(&store.nodes, 0, bytemuck::cast_slice(&nodes));
        let args: [Args; 4] = std::array::from_fn(|level| Args {
            index_count: self.ranges[level].1,
            instance_count: 0,
            first_index: self.ranges[level].0,
            base_vertex: 0,
            first_instance: level as u32 * count,
        });
        queue.write_buffer(&self.args, 0, bytemuck::cast_slice(&args));
        let block_args: Vec<BlockArgs> = (0..count)
            .map(|i| BlockArgs {
                vertex_count: 30,
                instance_count: 0,
                first_vertex: 0,
                first_instance: i * BLOCKS as u32,
            })
            .collect();
        queue.write_buffer(&store.block_args, 0, bytemuck::cast_slice(&block_args));
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("far terrain cull"),
            timestamp_writes: None,
        });
        pass.set_pipeline(&self.cull);
        pass.set_bind_group(0, &store.cull_group, &[]);
        pass.dispatch_workgroups(count.div_ceil(64), 1, 1);
        drop(pass);
        self.count = count;
        self.blocks = nodes.iter().any(|n| n.blocks[0] > 0);
        if profiled() {
            let levels = level_triangles();
            let params = params(count);
            self.triangles = nodes
                .iter()
                .filter_map(|n| Some(levels[cull(n, &params)?] + n.blocks[0] * 10))
                .sum();
        }
        drawn
    }

    /// Draws what `prepare` kept, in scene pass A, with the scene's groups 0
    /// to 2 bound; the index buffer is bound again by whoever draws after.
    pub fn draw(&self, pass: &mut wgpu::RenderPass<'_>) {
        let (Some((_, [ground, blocks, models])), true) = (&self.pipeline, self.ready) else {
            return;
        };
        if let Some(store) = self.store.as_ref().filter(|_| self.count > 0) {
            pass.set_pipeline(ground);
            pass.set_bind_group(3, &store.draw_group, &[]);
            pass.set_index_buffer(self.indices.slice(..), wgpu::IndexFormat::Uint16);
            pass.multi_draw_indexed_indirect(&self.args, 0, 4);
            if self.blocks {
                pass.set_pipeline(blocks);
                pass.multi_draw_indirect(&store.block_args, 0, self.count);
            }
        }
        if !self.objects.is_empty() {
            pass.set_pipeline(models);
            self.objects.draw(pass);
        }
    }

    /// Patches handed to the GPU this frame, triangles of those in view
    /// (under `AURORA_PROFILE`), and video memory held (bytes).
    pub fn stats(&self) -> (u32, u32, u64) {
        let bytes = self.store.as_ref().map_or(0, |s| {
            let picture: u64 = (0..mips())
                .map(|l| {
                    let side = u64::from((PICTURE >> l).max(1));
                    if self.format.is_compressed() {
                        side.next_multiple_of(4).pow(2)
                    } else {
                        side * side * 4
                    }
                })
                .sum();
            u64::from(s.capacity) * picture + s.heights.size() + s.blocks.size() + s.nodes.size() + s.visible.size()
        });
        let (triangles, objects) = self.objects.stats();
        (self.count, self.triangles + triangles, bytes + objects)
    }
}

fn make_pipeline(
    device: &wgpu::Device,
    scene: [&wgpu::BindGroupLayout; 3],
    far: [&wgpu::BindGroupLayout; 2],
    key: Key,
    formats: Formats,
) -> [wgpu::RenderPipeline; 3] {
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("far terrain"),
        source: wgpu::ShaderSource::Wgsl(shader_source(device.features(), key.paths).into()),
    });
    let layouts = far.map(|far| {
        device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("far terrain"),
            bind_group_layouts: &[scene[0], scene[1], scene[2], far].map(Some),
            immediate_size: 0,
        })
    });
    let vertices = [Some(wgpu::VertexBufferLayout {
        array_stride: size_of::<crate::far_objects::ModelVertex>() as u64,
        step_mode: wgpu::VertexStepMode::Vertex,
        attributes: &crate::far_objects::ATTRIBUTES,
    })];
    // the scene's alpha holds the glow: colour only
    let mut targets = vec![Some(wgpu::ColorTargetState {
        format: formats.color,
        blend: None,
        write_mask: wgpu::ColorWrites::COLOR,
    })];
    if let Some(format) = key.gbuf {
        let target = |format| {
            Some(wgpu::ColorTargetState {
                format,
                blend: None,
                write_mask: wgpu::ColorWrites::ALL,
            })
        };
        targets.push(target(format));
        if key.albedo {
            targets.push(target(crate::renderer::ALBEDO_FORMAT));
        }
    }
    let make = |label, models: bool, vs, fs, fs_g| {
        device.create_render_pipeline_cached(&wgpu::RenderPipelineDescriptor {
            label: Some(label),
            layout: Some(&layouts[usize::from(models)]),
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some(vs),
                compilation_options: Default::default(),
                buffers: if models { &vertices } else { &[] },
            },
            primitive: wgpu::PrimitiveState {
                // (a simplified mesh may have lost its other side)
                cull_mode: (!models).then_some(wgpu::Face::Back),
                ..Default::default()
            },
            depth_stencil: Some(wgpu::DepthStencilState {
                format: formats.depth,
                depth_write_enabled: Some(true),
                depth_compare: Some(wgpu::CompareFunction::GreaterEqual),
                stencil: wgpu::StencilState::default(),
                bias: wgpu::DepthBiasState::default(),
            }),
            multisample: wgpu::MultisampleState {
                count: key.samples,
                mask: !0,
                alpha_to_coverage_enabled: false,
            },
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some(if key.gbuf.is_some() { fs_g } else { fs }),
                compilation_options: Default::default(),
                targets: &targets,
            }),
            multiview_mask: None,
            cache: None,
        })
    };
    [
        make("far terrain", false, "vs_far", "fs_far", "fs_far_g"),
        make("far terrain blocks", false, "vs_far_block", "fs_far_block", "fs_far_block_g"),
        make("far objects", true, "vs_far_model", "fs_far_model", "fs_far_model_g"),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_levels_cover_the_grid_with_fewer_and_fewer_triangles() {
        let (data, ranges) = indices();
        assert_eq!(
            level_triangles(),
            [32 * 32 * 2 + 4 * 32 * 2, 16 * 16 * 2 + 4 * 16 * 2, 8 * 8 * 2 + 4 * 8 * 2, 2 + 8]
        );
        assert!(data.iter().all(|&i| (i as usize) < SIDE * SIDE + 4 * SIDE));
        for (first, count) in ranges {
            // the ground's triangles face up
            let flat = |i: u16| {
                let i = i as usize;
                glam::Vec2::new((i % SIDE) as f32, (i / SIDE) as f32)
            };
            let mut area = 0.0;
            for t in data[first as usize..(first + count) as usize].as_chunks::<3>().0 {
                if t.iter().all(|&i| (i as usize) < SIDE * SIDE) {
                    let (a, b, c) = (flat(t[0]), flat(t[1]), flat(t[2]));
                    assert!((b - a).perp_dot(c - a) > 0.0);
                    area += (b - a).perp_dot(c - a) * 0.5;
                }
            }
            assert_eq!(area, 32.0 * 32.0);
        }
    }

    #[test]
    fn the_skirt_faces_outwards() {
        let (data, ranges) = indices();
        let place = |i: u16| {
            let i = i as usize;
            let last = SIDE - 1;
            let (x, y, z) = if i < SIDE * SIDE {
                (i % SIDE, i / SIDE, 1.0)
            } else {
                let (edge, k) = ((i - SIDE * SIDE) / SIDE, (i - SIDE * SIDE) % SIDE);
                match edge {
                    0 => (k, 0, 0.0),
                    1 => (last, k, 0.0),
                    2 => (k, last, 0.0),
                    _ => (0, k, 0.0),
                }
            };
            Vec3::new(x as f32, y as f32, z)
        };
        let middle = Vec3::new(16.0, 16.0, 0.5);
        for (first, count) in ranges {
            for t in data[first as usize..(first + count) as usize].as_chunks::<3>().0 {
                if t.iter().all(|&i| (i as usize) < SIDE * SIDE) {
                    continue;
                }
                let (a, b, c) = (place(t[0]), place(t[1]), place(t[2]));
                assert!((b - a).cross(c - a).dot(a - middle) > 0.0, "{t:?}");
            }
        }
    }

    fn picture() -> crate::bc7::Chain {
        let mips = crate::build_mips(PICTURE, PICTURE, vec![128; (PICTURE * PICTURE * 4) as usize], mips());
        crate::bc7::encode_opaque(&mips)
    }

    /// A patch hides what is under it from the frame that draws it, not
    /// from the one that asks for it, and until one that does not.
    #[test]
    fn a_patch_is_shown_while_frames_draw_it() {
        let patch = |id| Arc::new(FarPatch::new(id, vec![20.0; KEPT * KEPT], picture(), Vec::new()).expect("patch"));
        let (a, b) = (patch(1), patch(2));
        assert!(!a.shown() && !b.shown(), "asked for");
        let mut last = Vec::new();
        mark(&mut last, vec![a.clone()]);
        assert!(a.shown() && !b.shown());
        mark(&mut last, vec![a.clone(), b.clone()]);
        assert!(a.shown() && b.shown());
        mark(&mut last, vec![b.clone()]);
        assert!(!a.shown() && b.shown());
        mark(&mut last, Vec::new());
        assert!(!b.shown() && last.is_empty());
    }

    #[test]
    fn a_level_strays_by_what_it_skips() {
        let mut heights = vec![20.0; KEPT * KEPT];
        let flat = FarPatch::new(1, heights.clone(), picture(), Vec::new()).expect("patch");
        assert_eq!(flat.errors, [0.0; 4]);
        // a slope is kept by every level
        for (i, h) in heights.iter_mut().enumerate() {
            *h = (i % KEPT) as f32 * 2.0 + (i / KEPT) as f32;
        }
        let slope = FarPatch::new(2, heights.clone(), picture(), Vec::new()).expect("patch");
        assert!(slope.errors.iter().all(|e| *e < 1e-4), "{:?}", slope.errors);
        assert_eq!(slope.range, [3.0, 99.0]);
        // a peak between the coarse vertices is lost by them
        heights[at(17, 17)] += 50.0;
        let peak = FarPatch::new(3, heights.clone(), picture(), Vec::new()).expect("patch");
        assert_eq!(peak.errors[0], 0.0);
        assert!(peak.errors[1] >= 49.9 && peak.errors[3] >= 49.9, "{:?}", peak.errors);
        // broken data is no patch
        assert!(FarPatch::new(4, vec![0.0; 10], picture(), Vec::new()).is_none());
        heights[0] = f32::NAN;
        assert!(FarPatch::new(5, heights, picture(), Vec::new()).is_none());
        assert!(FarPatch::new(6, vec![0.0; KEPT * KEPT], Vec::new(), Vec::new()).is_none());
    }

    #[test]
    fn only_what_the_far_terrain_draws_is_not_pointed_at() {
        let patch = Arc::new(FarPatch::new(1, vec![30.0; KEPT * KEPT], picture(), Vec::new()).expect("patch"));
        let draw = |x: f32, real| FarDraw {
            patch: patch.clone(),
            origin: [x, 0.0],
            size: 256.0,
            real,
        };
        let far = FarFrame {
            // the first region's south-west chunk has real land, the second none
            draws: Arc::new(vec![draw(0.0, Some([1, 0])), draw(256.0, None)]),
            models: Arc::default(),
            model_pixels: crate::far_objects::PIXELS,
            land: Arc::new(vec![RealLand {
                origin: [0.0, 0.0],
                real: [1, 0],
            }]),
            start: 540.0,
            objects: 400.0,
            objects_lead: 0.0,
            band: 60.0,
            reach: 4000.0,
            fade: 400.0,
            water: 20.0,
            floor: 5.0,
            survey: None,
        };
        let eye = Vec3::new(10.0, 10.0, 40.0);
        assert!(!far.covers(eye, Vec3::new(5.0, 5.0, 30.0)), "real land");
        assert!(far.covers(eye, Vec3::new(100.0, 5.0, 30.0)), "a chunk not come yet");
        assert!(far.covers(eye, Vec3::new(300.0, 50.0, 30.0)), "a region not come yet");
        assert!(!far.covers(eye, Vec3::new(300.0, 50.0, 20.0)), "the sea over it");
        assert!(!far.covers(eye, Vec3::new(300.0, 50.0, 90.0)), "an object above it");
        assert!(far.covers(eye, Vec3::new(10.0, 570.0, 30.0)), "past its start");
        assert!(!far.covers(eye, Vec3::new(10.0, 520.0, 30.0)));
        let away = Vec3::new(10.0, -2000.0, 40.0);
        assert!(!far.covers(away, Vec3::new(5.0, 5.0, 30.0)), "real land, however far");
        assert!(far.covers(away, Vec3::new(100.0, 5.0, 30.0)), "not its chunk");
        let none = FarFrame {
            draws: Arc::default(),
            ..far
        };
        assert!(!none.covers(away, Vec3::new(100.0, 5.0, 20.0)), "no far terrain at all");
    }

    #[test]
    fn the_real_ground_beside_a_block_is_pointed_at() {
        // sloping up to the east, a building 10 to 20 m from the south-west
        let heights = (0..KEPT * KEPT).map(|k| 22.0 + (k % KEPT) as f32).collect();
        let block = FarBlock {
            x: 10,
            y: 10,
            w: 10,
            h: 10,
            foot: 23.0,
            top: 40.0,
        };
        let patch = Arc::new(FarPatch::new(1, heights, picture(), vec![block]).expect("patch"));
        assert!((patch.height(0.0, 0.5) - 23.0).abs() < 1e-3 && (patch.height(1.0, 1.0) - 55.0).abs() < 1e-3);
        let real = [u32::MAX; 2];
        let far = FarFrame {
            draws: Arc::new(vec![FarDraw {
                patch,
                origin: [0.0, 0.0],
                size: 256.0,
                real: Some(real),
            }]),
            models: Arc::default(),
            model_pixels: crate::far_objects::PIXELS,
            land: Arc::new(vec![RealLand { origin: [0.0, 0.0], real }]),
            start: 160.0,
            objects: 128.0,
            objects_lead: 0.0,
            band: 32.0,
            reach: 4000.0,
            fade: 400.0,
            water: 20.0,
            floor: 5.0,
            survey: None,
        };
        let eye = Vec3::new(15.0, -600.0, 100.0);
        let ground = |x: f32| 23.0 + x / 8.0;
        assert!(!far.covers(eye, Vec3::new(20.5, 15.0, ground(20.5))), "the ground at its foot");
        assert!(far.covers(eye, Vec3::new(20.5, 15.0, 35.0)), "its wall");
        assert!(far.covers(eye, Vec3::new(15.0, 15.0, 40.0)), "its roof");
        assert!(!far.covers(eye, Vec3::new(40.0, 15.0, ground(40.0))), "the ground farther");
    }

    #[test]
    fn patches_out_of_view_or_past_the_horizon_are_culled_and_far_ones_coarser() {
        let view = glam::camera::rh::view::look_to_mat4(Vec3::new(0.0, 0.0, 30.0), Vec3::Y, Vec3::Z);
        let proj = glam::camera::rh::proj::directx::perspective_infinite_reverse(1.0, 1.5, 0.1);
        let planes = crate::gpu_cull::view_planes(proj * view);
        let params = |curvature: f32| Params {
            planes: std::array::from_fn(|i| planes[i].to_array()),
            eye: [0.0, 0.0, 30.0, 1000.0],
            reach: [0.0, 0.0, 16_000.0, 1000.0],
            sea: [20.0, 10.0, 1.0, curvature],
            jitter: [0.0; 4],
        };
        let node = |y: f32, top: f32| Node {
            origin: [-128.0, y],
            size: 256.0,
            slot: 0,
            heights: [15.0, top],
            skirt: 4.0,
            real: 0,
            mask: [0; 2],
            blocks: [0; 2],
            errors: [0.0, 1.0, 4.0, 20.0],
        };
        let flat = params(0.0);
        assert_eq!(cull(&node(300.0, 40.0), &flat), Some(0), "near: the finest");
        assert_eq!(cull(&node(-600.0, 40.0), &flat), None, "behind the camera");
        assert_eq!(cull(&node(700.0, 40.0), &flat), Some(1));
        assert_eq!(cull(&node(3000.0, 40.0), &flat), Some(2));
        assert_eq!(cull(&node(15_000.0, 40.0), &flat), Some(3));
        assert_eq!(cull(&node(16_500.0, 40.0), &flat), None, "out of reach");
        // a planet of 1,000 km: the horizon is 4.5 km away from 10 m up
        let small = params(0.5 / 1.0e6);
        assert_eq!(cull(&node(9_000.0, 21.0), &small), None, "under the horizon");
        assert!(cull(&node(9_000.0, 80.0), &small).is_some(), "a hill over it");
    }

    #[test]
    fn the_shaders_validate() {
        let valid = |src: &str| {
            let module = naga::front::wgsl::parse_str(src).map_err(|e| e.emit_to_string(src))?;
            naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::all())
                .validate(&module)
                .map_err(|e| e.emit_to_string(src))
        };
        for paths in [crate::shader_paths::ShaderPaths::ALL, crate::shader_paths::ShaderPaths::NONE] {
            if let Err(e) = valid(&shader_source(wgpu::Features::empty(), paths)) {
                panic!("{e}");
            }
        }
        if let Err(e) = valid(include_str!("shaders/far_terrain_cull.wgsl")) {
            panic!("{e}");
        }
    }

    #[test]
    fn the_buffers_match_the_shaders() {
        assert_eq!(std::mem::size_of::<Node>(), 64);
        assert_eq!(std::mem::size_of::<Params>(), 9 * 16);
        assert_eq!(std::mem::size_of::<Args>(), 20);
        assert_eq!(std::mem::size_of::<BlockArgs>(), 16);
        let b = FarBlock {
            x: 1,
            y: 2,
            w: 3,
            h: 255,
            foot: 20.0,
            top: 31.5,
        };
        let [packed, foot, top, _] = packed(&b);
        let bits = packed.to_bits();
        assert_eq!([bits & 0xff, bits >> 8 & 0xff, bits >> 16 & 0xff, bits >> 24], [1, 2, 3, 255]);
        assert_eq!((foot, top), (20.0, 31.5));
    }
}

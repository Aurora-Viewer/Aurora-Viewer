//! FSR frame generation (Preferences › Graphics › Image › AMD FidelityFX
//! Super Resolution › FSR Frame
//! Generation): the interpolation of AMD FidelityFX Frame Interpolation
//! 1.1.3, ported to WGSL from the FidelityFX SDK 1.1.4 (MIT licence, see
//! NOTICE.md; `shaders/frame_gen.wgsl`). The host side follows
//! ffx_frameinterpolation.cpp (ffxFrameInterpolationPrepare and
//! ffxFrameInterpolationDispatch: the passes, their order and their sizes).
//!
//! The frames are taken after the post-processing, before the name tags,
//! the HUD attachments and the windows, and interpolated; the generated
//! frame and the real one are shown in turn by the pacing thread
//! (frame_gen_present.rs). The test modes of `AURORA_FG_PROTO` write them
//! to files instead, with the GPU time of the passes in the log:
//!
//! - `mid`: every other frame, the frame between two real frames is made
//!   from the one before and the one after it, its motion the two frames'
//!   motions composed (`compose` in the shader), so that the real frame in
//!   the middle is the reference to measure it against;
//! - `live`: each frame, the frame half way to the last one, from this
//!   frame's motion, as frame generation would show it (a film at twice the
//!   frame rate with the real frames).
//!
//! - `present`: `live`, shown, as the option does, whatever the settings
//!   (the presentation's statistics in the log).
//!
//! The optical flow (AMD FidelityFX Optical Flow 1.1.2, from the same SDK,
//! `shaders/frame_gen_flow.wgsl`) finds what moves without motion vectors
//! (particles, water, scrolling textures); `AURORA_FG_PROTO_FLOW=0` leaves
//! it out, as the SDK without it.
//!
//! `AURORA_FG_PROTO_DIR=<folder>` and `AURORA_FG_PROTO_FRAMES=<first>-<last>`
//! write the frames of that range as PPM files there (`real_<n>.ppm`,
//! `gen_<n>.ppm` in `mid`, `live_<n>.ppm` between frames n - 1 and n), and
//! `frames.csv` gives each frame's animation time.
//!
//! On macOS, Apple MetalFX's frame interpolator makes the generated frame
//! instead (Preferences › Graphics › Image › Frame generation,
//! metalfx_fg.rs): the frames are taken, kept and shown the same way, and
//! none of AMD's passes or buffers is made.

use crate::compute_modules::ComputeModules;
use crate::pipeline_cache::CachedPipelines;
use bytemuck::{Pod, Zeroable};
use glam::{Mat4, Vec2};
use std::io::Write;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};

const MOTION_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
const PYRAMID_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
const OUTPUT_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
const FINAL_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;
/// Levels the inpainting reads (ffx_frameinterpolation_common.h,
/// ffx_frameinterpolation_inpainting.h).
const MV_LEVELS: u32 = 11;
const COLOR_LEVELS: u32 = 10;
/// Timestamps: prepare begin and end, interpolation begin and end.
const STAMPS: u32 = 4;
/// The optical flow's pyramid (ffx_opticalflow.cpp
/// advancedAlgorithmIterations) and its block size.
const FLOW_LEVELS: usize = 7;
const FLOW_BLOCK: u32 = 8;

/// `AURORA_FG_FLOW_FULL=1`: the optical flow searches its finest level too,
/// as the SDK (read once). Without it the finest vectors are the half-size
/// level's, upscaled: the flow costs about a quarter.
fn flow_full() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("AURORA_FG_FLOW_FULL").is_ok_and(|v| v.trim() == "1"))
}

/// `AURORA_FG_PROTO_FLOW=0`: no optical flow (read once).
fn flow_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("AURORA_FG_PROTO_FLOW").map_or(true, |v| v.trim() != "0"))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Mode {
    Mid,
    Live,
}

/// `AURORA_FG_PROTO`, read once.
pub(crate) fn mode() -> Option<Mode> {
    static MODE: std::sync::OnceLock<Option<Mode>> = std::sync::OnceLock::new();
    *MODE.get_or_init(|| match std::env::var("AURORA_FG_PROTO").ok()?.trim() {
        "mid" => Some(Mode::Mid),
        "live" | "1" | "present" => Some(Mode::Live),
        _ => None,
    })
}

/// `AURORA_FG_PROTO=present`: the frames shown, read once.
pub(crate) fn presents() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("AURORA_FG_PROTO").is_ok_and(|v| v.trim() == "present"))
}

/// AMD's frame generation is wanted: its setting (`RenderSettings::fsr_fg`,
/// which `AURORA_FSR_FG` turns on on any system), but on macOS, where it
/// is never made (`FrameGen::for_setting`) and MetalFX's has its place.
/// Asked for there, it was refused for good, and MetalFX's with it when
/// turned on later; or it kept MetalFX's frames coming with MetalFX's own
/// switch off.
pub(crate) fn amd_wanted(setting: bool) -> bool {
    setting && cfg!(not(target_os = "macos"))
}

fn frame_range() -> Option<(u64, u64)> {
    let v = std::env::var("AURORA_FG_PROTO_FRAMES").ok()?;
    let (a, b) = v.trim().split_once('-')?;
    Some((a.trim().parse().ok()?, b.trim().parse().ok()?))
}

/// Whether frame `n`'s time is written beside the pictures of `frames`: the
/// frames asked for, and two each side to place them.
fn time_kept((a, b): (u64, u64), n: u64) -> bool {
    (a.saturating_sub(2)..=b.saturating_add(2)).contains(&n)
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct FgU {
    reproj: [[f32; 4]; 4],
    render_size: [i32; 2],
    display_size: [i32; 2],
    device_to_view: [f32; 4],
    jitter: [f32; 2],
    tan_half_fov: f32,
    frame_index: u32,
    motion_on: u32,
    mv_levels: i32,
    color_levels: i32,
    of_on: u32,
    of_tex_size: [i32; 2],
    of_field_size: [i32; 2],
    debug: u32,
    pad: [u32; 3],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct OfU {
    display_size: [i32; 2],
    level: u32,
    level_count: u32,
    luma_size: [i32; 2],
    src_size: [i32; 2],
    of_size: [i32; 2],
    next_size: [i32; 2],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct LevelU {
    src_size: [i32; 2],
    dst_size: [i32; 2],
}

/// What the frame gives the interpolation.
pub(crate) struct FrameInputs<'a> {
    /// The frame's renderer index.
    pub index: u64,
    /// The scene drawn at the window's size, before the interface.
    pub scene: &'a wgpu::Texture,
    /// Reverse-Z depth, at the render size.
    pub depth: &'a wgpu::TextureView,
    /// The prepass's motion (zw), when it wrote it this frame.
    pub motion: Option<&'a wgpu::TextureView>,
    pub render_size: (u32, u32),
    /// Current camera to the previous one (`FrameU::motion_reproj`).
    pub reproj: Mat4,
    pub proj: Mat4,
    /// In pixels, y down.
    pub jitter: Vec2,
    /// The scene moved as a whole, or the frames do not follow.
    pub reset: bool,
    /// The camera's position (region metres) and view, to see it jump.
    pub camera_pos: glam::Vec3,
    pub view: Mat4,
    /// The frame's animation time (s).
    pub time: f32,
    /// The camera's planes and its vertical field of view (radians), for
    /// MetalFX.
    pub near: f32,
    pub far: f32,
    pub fov_y: f32,
}

struct Pipelines {
    prepare: wgpu::ComputePipeline,
    compose: wgpu::ComputePipeline,
    reconstruct_prev: wgpu::ComputePipeline,
    reconstruct_interp: wgpu::ComputePipeline,
    game_field: wgpu::ComputePipeline,
    mv_pyramid0: wgpu::ComputePipeline,
    mv_pyramid: wgpu::ComputePipeline,
    disocclusion: wgpu::ComputePipeline,
    interpolate: wgpu::ComputePipeline,
    color_pyramid0: wgpu::ComputePipeline,
    color_pyramid: wgpu::ComputePipeline,
    inpaint: wgpu::ComputePipeline,
    of_field: wgpu::ComputePipeline,
    prepare_luma: wgpu::ComputePipeline,
    luma_pyramid: wgpu::ComputePipeline,
    search: wgpu::ComputePipeline,
    median: wgpu::ComputePipeline,
    upscale: wgpu::ComputePipeline,
    sampler: wgpu::Sampler,
    uniform: wgpu::Buffer,
    empty_motion: wgpu::TextureView,
}

/// A pyramid: its texture, one view a level, the whole, and each level's
/// sizes in a uniform.
struct Pyramid {
    levels: Vec<wgpu::TextureView>,
    whole: wgpu::TextureView,
    sizes: Vec<(wgpu::Buffer, (u32, u32))>,
}

/// A pyramid's levels from `base` down to one pixel, at most `max`.
fn levels(base: (u32, u32), max: u32) -> u32 {
    (32 - base.0.max(base.1).max(1).leading_zeros()).min(max)
}

impl Pyramid {
    fn new(device: &wgpu::Device, label: &str, base: (u32, u32), max_levels: u32) -> Pyramid {
        let base = (base.0.max(1), base.1.max(1));
        let count = levels(base, max_levels);
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some(label),
            size: wgpu::Extent3d {
                width: base.0,
                height: base.1,
                depth_or_array_layers: 1,
            },
            mip_level_count: count,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: PYRAMID_FORMAT,
            usage: wgpu::TextureUsages::STORAGE_BINDING | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        let levels = (0..count)
            .map(|l| {
                texture.create_view(&wgpu::TextureViewDescriptor {
                    base_mip_level: l,
                    mip_level_count: Some(1),
                    ..Default::default()
                })
            })
            .collect();
        let size = |l: u32| ((base.0 >> l).max(1), (base.1 >> l).max(1));
        let sizes = (0..count)
            .map(|l| {
                let dst = size(l);
                // level 0 reduces the source, twice its size
                let src = if l == 0 { (base.0 * 2, base.1 * 2) } else { size(l - 1) };
                let u = LevelU {
                    src_size: [src.0 as i32, src.1 as i32],
                    dst_size: [dst.0 as i32, dst.1 as i32],
                };
                // (wgpu's `create_buffer_init` panics on a buffer the memory
                // refused: this one comes back invalid, and the error scope
                // around the set says so, gpu_alloc.rs)
                let buffer = crate::gpu_alloc::buffer_init(device, label, bytemuck::bytes_of(&u), wgpu::BufferUsages::UNIFORM);
                (buffer, dst)
            })
            .collect();
        Pyramid {
            levels,
            whole: texture.create_view(&wgpu::TextureViewDescriptor::default()),
            sizes,
        }
    }
}

/// A picture read back, its rows as the GPU laid them out: converted and
/// written by the files' thread, off the render thread.
struct Picture {
    name: String,
    size: (u32, u32),
    row: u32,
    bgra: bool,
    data: Vec<u8>,
}

fn write_ppm(dir: &std::path::Path, p: Picture) {
    let mut rgb = Vec::with_capacity((p.size.0 * p.size.1 * 3) as usize);
    for y in 0..p.size.1 {
        let row = &p.data[(y * p.row) as usize..(y * p.row + p.size.0 * 4) as usize];
        for px in row.as_chunks::<4>().0 {
            if p.bgra {
                rgb.extend_from_slice(&[px[2], px[1], px[0]]);
            } else {
                rgb.extend_from_slice(&px[..3]);
            }
        }
    }
    let path = dir.join(format!("{}.ppm", p.name));
    let written = std::fs::File::create(&path).and_then(|f| {
        let mut f = std::io::BufWriter::new(f);
        write!(f, "P6\n{} {}\n255\n", p.size.0, p.size.1)?;
        f.write_all(&rgb)
    });
    if let Err(e) = written {
        log::warn!("frame gen: {} not written: {e}", path.display());
    }
}

/// The resources of one render and display size.
/// The frames kept and the generated one, whoever interpolates.
struct Frames {
    render: (u32, u32),
    display: (u32, u32),
    scene_format: wgpu::TextureFormat,
    /// The last three frames (`index % 3`), the window's values as they are.
    scene: [(wgpu::Texture, wgpu::TextureView); 3],
    /// The generated frame: a storage texture AMD's last pass writes, or a
    /// render target in the scenes' format for MetalFX.
    result: (wgpu::Texture, wgpu::TextureView),
    /// MetalFX alone writes `result`, in commands wgpu does not see: wgpu
    /// would count it unwritten and clear it before the pass that reads it,
    /// after MetalFX drew into it. A clear wgpu tracks, once, marks it
    /// written (metalfx.rs does the same); still to do while true.
    unwritten: bool,
}

/// What the frames kept are read and copied with: by wgpu's copies, AMD's
/// passes, MetalFX and the pass that composes the interface.
const SCENE_USAGE: wgpu::TextureUsages = wgpu::TextureUsages::COPY_DST
    .union(wgpu::TextureUsages::COPY_SRC)
    .union(wgpu::TextureUsages::TEXTURE_BINDING);

/// The generated frame as MetalFX writes it.
const METALFX_RESULT_USAGE: wgpu::TextureUsages = wgpu::TextureUsages::RENDER_ATTACHMENT
    .union(wgpu::TextureUsages::COPY_SRC)
    .union(wgpu::TextureUsages::TEXTURE_BINDING);

impl Frames {
    fn new(device: &wgpu::Device, render: (u32, u32), display: (u32, u32), scene_format: wgpu::TextureFormat, metalfx: bool) -> Frames {
        let scene = std::array::from_fn(|_| {
            crate::renderer::make_view(device, "frame gen scene", display.0, display.1, scene_format, 1, SCENE_USAGE)
        });
        let result = if metalfx {
            crate::renderer::make_view(
                device,
                "frame gen result",
                display.0,
                display.1,
                scene_format,
                1,
                METALFX_RESULT_USAGE,
            )
        } else {
            storage_view(device, "frame gen result", display, FINAL_FORMAT, true)
        };
        Frames {
            render,
            display,
            scene_format,
            scene,
            result,
            unwritten: metalfx,
        }
    }
}

/// AMD's interpolation's buffers and textures, at the frames' sizes.
struct Sized {
    dilated_depth: wgpu::Buffer,
    /// Each frame's dilated motion to the frame before (`index % 2`).
    motion: [wgpu::TextureView; 2],
    /// Two frames' motion (`mid`).
    pair: wgpu::TextureView,
    rec_prev: wgpu::Buffer,
    rec_interp: wgpu::Buffer,
    field_x: wgpu::Buffer,
    field_y: wgpu::Buffer,
    mv_pyramid: Pyramid,
    disocclusion: wgpu::TextureView,
    output: wgpu::TextureView,
    color_pyramid: Pyramid,
    flow: Flow,
}

/// The optical flow's resources: each level's luma for the last three
/// frames, the vectors of each level, the vector field, and each level's
/// uniform.
struct Flow {
    luma: [Vec<wgpu::Buffer>; 3],
    estimate: Vec<wgpu::Buffer>,
    filtered: Vec<wgpu::Buffer>,
    sizes: Vec<(u32, u32)>,
    field_x: wgpu::Buffer,
    field_y: wgpu::Buffer,
    field_size: (u32, u32),
    uniforms: Vec<wgpu::Buffer>,
    luma_sizes: Vec<(u32, u32)>,
}

fn sized_buffer(device: &wgpu::Device, label: &str, size: (u32, u32), bytes: u64) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some(label),
        size: u64::from(size.0.max(1)) * u64::from(size.1.max(1)) * bytes,
        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

impl Flow {
    fn new(device: &wgpu::Device, display: (u32, u32)) -> Flow {
        let luma_sizes: Vec<(u32, u32)> = (0..FLOW_LEVELS)
            .map(|l| ((display.0 >> l).max(1), (display.1 >> l).max(1)))
            .collect();
        let mut sizes = vec![(display.0.div_ceil(FLOW_BLOCK), display.1.div_ceil(FLOW_BLOCK))];
        for l in 1..FLOW_LEVELS {
            let (w, h) = sizes[l - 1];
            sizes.push((w.div_ceil(2), h.div_ceil(2)));
        }
        let field_size = ((display.0 / FLOW_BLOCK).max(1), (display.1 / FLOW_BLOCK).max(1));
        let uniforms = (0..FLOW_LEVELS)
            .map(|l| {
                let u = OfU {
                    display_size: [display.0 as i32, display.1 as i32],
                    level: l as u32,
                    level_count: FLOW_LEVELS as u32,
                    luma_size: [luma_sizes[l].0 as i32, luma_sizes[l].1 as i32],
                    src_size: {
                        let s = luma_sizes[l.saturating_sub(1)];
                        [s.0 as i32, s.1 as i32]
                    },
                    of_size: [sizes[l].0 as i32, sizes[l].1 as i32],
                    next_size: if l > 0 {
                        [sizes[l - 1].0 as i32, sizes[l - 1].1 as i32]
                    } else {
                        [0, 0]
                    },
                };
                crate::gpu_alloc::buffer_init(device, "frame gen flow level", bytemuck::bytes_of(&u), wgpu::BufferUsages::UNIFORM)
            })
            .collect();
        Flow {
            luma: std::array::from_fn(|_| luma_sizes.iter().map(|&s| sized_buffer(device, "frame gen luma", s, 4)).collect()),
            estimate: sizes
                .iter()
                .map(|&s| sized_buffer(device, "frame gen flow estimate", s, 8))
                .collect(),
            filtered: sizes.iter().map(|&s| sized_buffer(device, "frame gen flow", s, 8)).collect(),
            sizes,
            field_x: sized_buffer(device, "frame gen flow field x", field_size, 4),
            field_y: sized_buffer(device, "frame gen flow field y", field_size, 4),
            field_size,
            uniforms,
            luma_sizes,
        }
    }
}

fn storage_view(
    device: &wgpu::Device,
    label: &str,
    size: (u32, u32),
    format: wgpu::TextureFormat,
    copy: bool,
) -> (wgpu::Texture, wgpu::TextureView) {
    crate::renderer::make_view(
        device,
        label,
        size.0,
        size.1,
        format,
        1,
        wgpu::TextureUsages::STORAGE_BINDING
            | wgpu::TextureUsages::TEXTURE_BINDING
            | if copy {
                wgpu::TextureUsages::COPY_SRC
            } else {
                wgpu::TextureUsages::empty()
            },
    )
}

fn pixel_buffer(device: &wgpu::Device, label: &str, size: (u32, u32)) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some(label),
        size: u64::from(size.0.max(1)) * u64::from(size.1.max(1)) * 4,
        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

impl Sized {
    fn new(device: &wgpu::Device, render: (u32, u32), display: (u32, u32)) -> Sized {
        Sized {
            dilated_depth: pixel_buffer(device, "frame gen dilated depth", render),
            motion: std::array::from_fn(|_| storage_view(device, "frame gen motion", render, MOTION_FORMAT, false).1),
            pair: storage_view(device, "frame gen pair motion", render, MOTION_FORMAT, false).1,
            rec_prev: pixel_buffer(device, "frame gen previous depth", render),
            rec_interp: pixel_buffer(device, "frame gen interpolated depth", render),
            field_x: pixel_buffer(device, "frame gen game field x", render),
            field_y: pixel_buffer(device, "frame gen game field y", render),
            mv_pyramid: Pyramid::new(device, "frame gen vector pyramid", (render.0 / 2, render.1 / 2), MV_LEVELS),
            disocclusion: storage_view(device, "frame gen disocclusion", render, wgpu::TextureFormat::Rgba8Unorm, false).1,
            output: storage_view(device, "frame gen output", display, OUTPUT_FORMAT, false).1,
            color_pyramid: Pyramid::new(device, "frame gen colour pyramid", (display.0 / 2, display.1 / 2), COLOR_LEVELS),
            flow: Flow::new(device, display),
        }
    }
}

/// A picture on its way back to be written.
struct Readback {
    name: String,
    buffer: wgpu::Buffer,
    size: (u32, u32),
    row: u32,
    bgra: bool,
    state: Arc<AtomicU8>,
    mapping: bool,
    /// Its copy's commands were taken for the frame's submit
    /// (`take_commands`); not so, the frame was skipped and nothing was
    /// copied.
    taken: bool,
}

const WAITING: u8 = 0;
const MAPPED: u8 = 1;
const FAILED: u8 = 2;

const FREE: u8 = 0;
const QUEUED: u8 = 1;
const MAPPING: u8 = 2;
const READY: u8 = 3;

struct Timer {
    queries: wgpu::QuerySet,
    resolve: wgpu::Buffer,
    /// Readbacks of the resolved stamps (`FREE`, `QUEUED`, `MAPPING`,
    /// `READY`), and whether their frame interpolated.
    ring: Vec<(wgpu::Buffer, Arc<AtomicU8>, bool)>,
    next: usize,
    period_ns: f32,
    prepare_ms: Vec<f32>,
    interpolate_ms: Vec<f32>,
}

/// How long the window's size must hold before frame generation starts
/// again after a resize: longer than the gap between two steps of a drag
/// (one frame), short enough not to be noticed.
const RESIZE_HOLD: std::time::Duration = std::time::Duration::from_millis(300);

/// Whether the window's size has held since its last change (`resized`):
/// frame generation pauses while it is being resized, since each new size
/// rebuilds its images and its pacing thread (about 11 ms in demo at
/// 1954 x 1077, RTX 5070) on top of the swapchain's own rebuild, on every
/// frame of a drag; it starts again once, at the final size.
pub(crate) fn resize_settled(resized: Option<std::time::Instant>, now: std::time::Instant) -> bool {
    resized.is_none_or(|t| now.saturating_duration_since(t) >= RESIZE_HOLD)
}

/// `AURORA_FG_PROTO_DEBUG`: a view of the interpolation's inputs (read
/// once).
fn debug_view() -> u32 {
    static VIEW: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
    *VIEW.get_or_init(|| {
        std::env::var("AURORA_FG_PROTO_DEBUG")
            .ok()
            .and_then(|v| v.trim().parse().ok())
            .unwrap_or(0)
    })
}

/// How far the camera may move between two frames (m) and turn (the cosine
/// of the angle) before frame generation takes it as a cut: no frame is
/// made between a place and another. Flying, a vehicle at 100 m/s at
/// 10 fps, or a fast turn in mouselook, stay under them.
const JUMP_METRES: f32 = 15.0;
const JUMP_COS: f32 = 0.5;

/// Whether the camera jumped from `before` to `now` (position, view).
fn camera_jumped(before: (glam::Vec3, Mat4), now: (glam::Vec3, Mat4)) -> bool {
    let forward = |view: Mat4| {
        // the view's third row is the camera's back axis in the world
        let r = view.row(2).truncate();
        r.normalize_or_zero()
    };
    before.0.distance(now.0) > JUMP_METRES || forward(before.1).dot(forward(now.1)) < JUMP_COS
}

/// How long frame generation stays off after its pacing thread ended by
/// itself (a copy failed on its queue): a queue that keeps failing is not
/// made again, with its images, at every frame.
const PRESENT_HOLD: std::time::Duration = std::time::Duration::from_secs(30);

/// Whether the pacing thread has not ended by itself for a while
/// (`failed`: the last time it did).
pub(crate) fn present_settled(failed: Option<std::time::Instant>, now: std::time::Instant) -> bool {
    failed.is_none_or(|t| now.saturating_duration_since(t) >= PRESENT_HOLD)
}

/// How long frame generation stays off after video memory refused
/// something: long enough not to take its memory again, and be refused
/// again, every few seconds.
const MEMORY_HOLD: std::time::Duration = std::time::Duration::from_secs(30);

/// Whether video memory has refused nothing for a while (`full`: the last
/// refusal, `gpu_alloc::full_since`). Frame generation is the first to give
/// its memory back: about 600 MB at 3840 x 2047 (its interpolation
/// buffers and the pacing thread's six window-sized images), which the
/// world needs more than its generated frames. Seen on the grid
/// (2026-11-28): with ray tracing at 4K and other programs holding a third
/// of the card, the traced shadows' structures were refused.
pub(crate) fn memory_settled(full: Option<std::time::Instant>, now: std::time::Instant) -> bool {
    full.is_none_or(|t| now.saturating_duration_since(t) >= MEMORY_HOLD)
}

/// Apple's interpolation in AMD's place (metalfx_fg.rs).
#[derive(Default)]
struct MetalFxGen {
    maker: crate::metalfx_fg::Maker,
    interpolation: Option<crate::metalfx_fg::Interpolation>,
    /// MetalFX's command buffer of the frame being encoded, for the
    /// renderer to submit after the frame's own (`take_commands`).
    commands: Option<wgpu::CommandBuffer>,
    /// The time of the frame before (s).
    time: Option<f32>,
    /// The generated frame read back for the files, to submit after
    /// `commands`: MetalFX writes the result after the frame's own
    /// encoder, and the next frame may make the result again.
    read: Option<wgpu::CommandBuffer>,
}

/// The files of `AURORA_FG_PROTO_DIR`: the folder, the frames wanted, the
/// thread that writes the pictures and the frames' times.
type Files = (
    Option<PathBuf>,
    Option<(u64, u64)>,
    Option<std::sync::mpsc::Sender<Picture>>,
    Option<std::fs::File>,
);

fn files() -> Files {
    let dir = std::env::var_os("AURORA_FG_PROTO_DIR").map(PathBuf::from);
    let frames_wanted = frame_range();
    let writer = dir.as_ref().and_then(|dir| {
        if let Err(e) = std::fs::create_dir_all(dir) {
            log::warn!("frame gen: {} not made: {e}", dir.display());
            return None;
        }
        let (tx, rx) = std::sync::mpsc::channel::<Picture>();
        let dir = dir.clone();
        std::thread::Builder::new()
            .name("frame gen files".into())
            .spawn(move || {
                for picture in rx {
                    write_ppm(&dir, picture);
                }
            })
            .ok()
            .map(|_| tx)
    });
    let csv = dir.as_ref().and_then(|dir| {
        let mut f = std::fs::File::create(dir.join("frames.csv")).ok()?;
        writeln!(f, "frame,time").ok()?;
        Some(f)
    });
    (dir, frames_wanted, writer, csv)
}

pub(crate) struct FrameGen {
    mode: Mode,
    /// AMD's interpolation; None while MetalFX interpolates.
    pipelines: Option<Pipelines>,
    metalfx: Option<MetalFxGen>,
    frames: Option<Frames>,
    sized: Option<Sized>,
    /// The frame before's index, and the one before it, when they follow.
    last: Option<u64>,
    before_last: Option<u64>,
    /// The frame encoded and not yet taken for its submit (`take_commands`).
    staged: Option<u64>,
    /// Interpolations since the last reset.
    since_reset: u32,
    /// The last frame's camera (`camera_jumped`).
    camera: Option<(glam::Vec3, Mat4)>,
    /// The first frame of the `mid` pairs.
    mid_start: Option<u64>,
    dir: Option<PathBuf>,
    /// The frames written to files (`AURORA_FG_PROTO_FRAMES`).
    frames_wanted: Option<(u64, u64)>,
    readbacks: Vec<Readback>,
    writer: Option<std::sync::mpsc::Sender<Picture>>,
    csv: Option<std::fs::File>,
    timer: Option<Timer>,
    logged_inputs: bool,
    /// Whether the last frame had the objects' motion (logged when it changes).
    had_motion: Option<bool>,
    /// The scene slot of the frame generated with this frame, for `present`.
    generated: Option<usize>,
    /// The frames are shown (`present_target`, `present`).
    present: bool,
    /// Frames are generated now (`set_enabled`).
    enabled: bool,
    presenter: Option<crate::frame_gen_present::Presenter>,
    /// When the pacing thread last ended by itself (`present_settled`).
    present_failed: Option<std::time::Instant>,
}

fn compute(device: &wgpu::Device, module: &wgpu::ShaderModule, entry: &str) -> wgpu::ComputePipeline {
    device.create_compute_pipeline_cached(&wgpu::ComputePipelineDescriptor {
        label: Some(entry),
        layout: None,
        module,
        entry_point: Some(entry),
        compilation_options: Default::default(),
        cache: None,
    })
}

fn tex(binding: u32, view: &wgpu::TextureView) -> wgpu::BindGroupEntry<'_> {
    wgpu::BindGroupEntry {
        binding,
        resource: wgpu::BindingResource::TextureView(view),
    }
}

fn buf(binding: u32, buffer: &wgpu::Buffer) -> wgpu::BindGroupEntry<'_> {
    wgpu::BindGroupEntry {
        binding,
        resource: buffer.as_entire_binding(),
    }
}

fn group(device: &wgpu::Device, pipeline: &wgpu::ComputePipeline, entries: &[wgpu::BindGroupEntry]) -> wgpu::BindGroup {
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("frame gen"),
        layout: &pipeline.get_bind_group_layout(0),
        entries,
    })
}

fn dispatch(pass: &mut wgpu::ComputePass, pipeline: &wgpu::ComputePipeline, group: &wgpu::BindGroup, size: (u32, u32)) {
    pass.set_pipeline(pipeline);
    pass.set_bind_group(0, group, &[]);
    pass.dispatch_workgroups(size.0.div_ceil(8), size.1.div_ceil(8), 1);
}

impl FrameGen {
    /// Frame generation as Preferences › Graphics turns it on: presented,
    /// with no files and no GPU timing. With `metalfx`, Apple's
    /// interpolation (macOS): `None` where MetalFX has none. Without, AMD's:
    /// `None` but on Vulkan (not macOS).
    pub(crate) fn for_setting(device: &wgpu::Device, queue: &wgpu::Queue, metalfx: bool) -> Option<FrameGen> {
        if metalfx {
            if crate::metalfx_fg::support() != crate::MetalFxSupport::Ready {
                log::info!("frame generation: no MetalFX frame interpolation on this Mac, not used");
                return None;
            }
            log::info!("frame generation: on (MetalFX)");
            // (its frames to files where a folder is given: the only way
            // to look at one, there being no test mode of its own)
            return Some(Self::metalfx(files()));
        }
        #[cfg(not(target_os = "macos"))]
        // SAFETY: only whether the device is Vulkan is read.
        let vulkan = unsafe { device.as_hal::<wgpu::hal::api::Vulkan>() }.is_some();
        #[cfg(target_os = "macos")]
        let vulkan = false;
        if !vulkan {
            log::info!("frame generation: Vulkan only, not used");
            return None;
        }
        let mut fg = FrameGen::new(device, queue, Mode::Live, true);
        fg.timer = None;
        fg.dir = None;
        fg.writer = None;
        fg.csv = None;
        log::info!("frame generation: on");
        Some(fg)
    }

    /// MetalFX's frame generation, its files given (the tests give none:
    /// [`files`] starts `frames.csv` anew in the folder of the
    /// environment).
    fn metalfx((dir, frames_wanted, writer, csv): Files) -> FrameGen {
        FrameGen {
            mode: Mode::Live,
            pipelines: None,
            metalfx: Some(MetalFxGen::default()),
            frames: None,
            sized: None,
            last: None,
            before_last: None,
            staged: None,
            since_reset: 0,
            camera: None,
            mid_start: None,
            dir,
            frames_wanted,
            readbacks: Vec::new(),
            writer,
            csv,
            timer: None,
            logged_inputs: false,
            had_motion: None,
            generated: None,
            presenter: None,
            present_failed: None,
            present: true,
            enabled: true,
        }
    }

    /// The test modes of `AURORA_FG_PROTO` (`present`: shown too).
    pub(crate) fn new(device: &wgpu::Device, queue: &wgpu::Queue, mode: Mode, present: bool) -> FrameGen {
        let module = device.create_compute_module(wgpu::ShaderModuleDescriptor {
            label: Some("frame gen"),
            source: wgpu::ShaderSource::Wgsl(include_str!("shaders/frame_gen.wgsl").into()),
        });
        let flow = device.create_compute_module(wgpu::ShaderModuleDescriptor {
            label: Some("frame gen flow"),
            source: wgpu::ShaderSource::Wgsl(include_str!("shaders/frame_gen_flow.wgsl").into()),
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("frame gen"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let uniform = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("frame gen"),
            size: std::mem::size_of::<FgU>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let empty_motion = crate::renderer::make_view(
            device,
            "frame gen no motion",
            1,
            1,
            MOTION_FORMAT,
            1,
            wgpu::TextureUsages::TEXTURE_BINDING,
        )
        .1;
        let pipelines = Pipelines {
            prepare: compute(device, &module, "prepare"),
            compose: compute(device, &module, "compose"),
            reconstruct_prev: compute(device, &module, "reconstruct_prev"),
            reconstruct_interp: compute(device, &module, "reconstruct_interp"),
            game_field: compute(device, &module, "game_field"),
            mv_pyramid0: compute(device, &module, "mv_pyramid0"),
            mv_pyramid: compute(device, &module, "mv_pyramid"),
            disocclusion: compute(device, &module, "disocclusion"),
            interpolate: compute(device, &module, "interpolate"),
            color_pyramid0: compute(device, &module, "color_pyramid0"),
            color_pyramid: compute(device, &module, "color_pyramid"),
            inpaint: compute(device, &module, "inpaint"),
            of_field: compute(device, &module, "of_field"),
            prepare_luma: compute(device, &flow, "prepare_luma"),
            luma_pyramid: compute(device, &flow, "luma_pyramid"),
            search: compute(device, &flow, "search"),
            median: compute(device, &flow, "median"),
            upscale: compute(device, &flow, "upscale"),
            sampler,
            uniform,
            empty_motion,
        };

        let (dir, frames_wanted, writer, csv) = files();
        let timer = device.features().contains(wgpu::Features::TIMESTAMP_QUERY).then(|| Timer {
            queries: device.create_query_set(&wgpu::QuerySetDescriptor {
                label: Some("frame gen"),
                ty: wgpu::QueryType::Timestamp,
                count: STAMPS,
            }),
            resolve: device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("frame gen stamps"),
                size: u64::from(STAMPS) * 8,
                usage: wgpu::BufferUsages::QUERY_RESOLVE | wgpu::BufferUsages::COPY_SRC,
                mapped_at_creation: false,
            }),
            ring: (0..4)
                .map(|_| {
                    let b = device.create_buffer(&wgpu::BufferDescriptor {
                        label: Some("frame gen stamps read"),
                        size: crate::readback::readback_size(u64::from(STAMPS) * 8),
                        usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
                        mapped_at_creation: false,
                    });
                    (b, Arc::new(AtomicU8::new(FREE)), false)
                })
                .collect(),
            next: 0,
            period_ns: queue.get_timestamp_period(),
            prepare_ms: Vec::new(),
            interpolate_ms: Vec::new(),
        });
        log::info!(
            "frame gen: {mode:?}, files {}, frames {frames_wanted:?}, GPU timing {}",
            dir.as_ref().map_or("none".into(), |d| d.display().to_string()),
            if timer.is_some() { "on" } else { "off" }
        );
        FrameGen {
            mode,
            pipelines: Some(pipelines),
            metalfx: None,
            frames: None,
            sized: None,
            last: None,
            before_last: None,
            staged: None,
            since_reset: 0,
            camera: None,
            mid_start: None,
            dir,
            frames_wanted,
            readbacks: Vec::new(),
            writer,
            csv,
            timer,
            logged_inputs: false,
            had_motion: None,
            generated: None,
            presenter: None,
            present_failed: None,
            present,
            enabled: true,
        }
    }

    /// Whether frames are generated now (the setting and what the frame
    /// allows); off, the pacing thread ends, before wgpu's swapchain is
    /// used again.
    pub(crate) fn set_enabled(&mut self, on: bool) {
        if self.enabled && !on {
            // its images and buffers go too: off, its memory is the world's
            self.presenter = None;
            self.frames = None;
            self.sized = None;
            if let Some(m) = &mut self.metalfx {
                m.interpolation = None;
                m.commands = None;
                m.read = None;
                m.time = None;
                // (sizes refused are asked again once it is on)
                m.maker.ask_again();
            }
            self.generated = None;
            self.camera = None;
            self.last = None;
            self.before_last = None;
            self.since_reset = 0;
        }
        self.enabled = on;
    }

    /// The pacing thread ended (its thread joined, its images let go), the
    /// rest kept: the next `present_target` starts another.
    pub(crate) fn stop_presenting(&mut self) {
        if self.presenter.take().is_some() {
            self.generated = None;
        }
    }

    /// With `present`, the texture frame `frame` is drawn into instead of
    /// the swapchain image, at its size and format.
    pub(crate) fn present_target(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        lost: &crate::device_lost::DeviceLost,
        surface: &std::sync::Arc<wgpu::Surface<'static>>,
        config: &wgpu::SurfaceConfiguration,
        frame: u64,
    ) -> Option<wgpu::Texture> {
        if !self.present || !self.enabled {
            return None;
        }
        // The pacing thread ended by itself (a copy failed on its queue,
        // `RawPresent::failed`) or releases nothing any more (a copy the
        // GPU never ends): the frames handed to it would be shown by
        // nobody, the window keeping its last image. The window presents
        // its own, and frame generation stays off a while (`presents`).
        if self.presenter.as_ref().is_some_and(|p| p.ended()) {
            self.pacing_ended();
        }
        // (asked here too: the renderer turns it off for that while, but
        // not the test modes)
        if !self.presents(std::time::Instant::now()) {
            return None;
        }
        let size = (config.width, config.height);
        // (a vsync change too: the pacing thread paces by the present mode)
        if self
            .presenter
            .as_ref()
            .is_none_or(|p| p.size != size || p.format != config.format || p.mode != config.present_mode)
        {
            log::info!(
                "frame gen: presenting {}x{} {:?} ({})",
                size.0,
                size.1,
                config.format,
                crate::present::name(config.present_mode)
            );
            // (the old one's thread ends first: one swapchain user)
            self.presenter = None;
            let (presenter, refused) = crate::gpu_alloc::scoped(device, || {
                crate::frame_gen_present::Presenter::new(device, queue, lost, surface.clone(), config)
            });
            if refused {
                // (noted: frame generation stays off a while, `memory_settled`)
                log::warn!("frame gen: out of video memory for the pacing thread's images");
                return None;
            }
            if !presenter.running() {
                // (no thread to present them: the window presents its own)
                log::warn!("frame gen: the pacing thread could not be started");
                return None;
            }
            self.presenter = Some(presenter);
        }
        let target = self.presenter.as_mut()?.target(device, frame);
        if target.is_none() {
            if self.presenter.as_ref().is_some_and(|p| p.ended()) {
                // (the pacing thread ended while this frame waited for its
                // image, which a copy still queued may read, or released
                // nothing through two waits)
                self.pacing_ended();
            }
            // (or its image still held by a hung GPU, and no memory for
            // the spare one: the pacing thread ends and the window presents
            // its own frames; noted, frame generation stays off a while,
            // `memory_settled`)
            self.presenter = None;
        }
        target
    }

    /// The pacing thread ended by itself: its presenter goes, and frame
    /// generation stays off a while (`presents`).
    fn pacing_ended(&mut self) {
        log::warn!("frame gen: the pacing thread ended, off for {PRESENT_HOLD:?} (the window presents its own frames)");
        self.presenter = None;
        self.generated = None;
        self.present_failed = Some(std::time::Instant::now());
    }

    /// Whether its frames can be shown at `now`: not for a while after the
    /// pacing thread ended by itself (`present_settled`). The renderer
    /// turns frame generation off meanwhile, its memory given back.
    pub(crate) fn presents(&self, now: std::time::Instant) -> bool {
        present_settled(self.present_failed, now)
    }

    /// What frame generation adds to the input's way to the screen (ms):
    /// the real image is presented half a frame after the generated one.
    pub(crate) fn added_latency_ms(&self) -> f32 {
        self.presenter.as_ref().map_or(0.0, |p| p.added_ms())
    }

    /// At the end of frame `frame`, drawn into `present_target`: the
    /// generated frame, if one was made, and the real one to the pacing
    /// thread. `labelled`: the generated frame with the world labels moved
    /// onto it and the window's image after those labels (fg_labels.rs), in
    /// the place of the generated frame and the scene before the interface.
    /// `shown`: the generated frame with its interface already
    /// (fg_interface.rs), shown as it is.
    pub(crate) fn present(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        frame: u64,
        labelled: Option<(&wgpu::TextureView, &wgpu::TextureView)>,
        shown: Option<&wgpu::TextureView>,
    ) {
        let generated = self.generated.take();
        let wanted = self.wanted(frame);
        let Some(pr) = self.presenter.as_mut() else {
            return;
        };
        let picture = generated.and_then(|slot| self.frames.as_ref().map(|s| labelled.unwrap_or((&s.result.1, &s.scene[slot].1))));
        let shown_generated = picture.is_some();
        // (with its interface already: its "scene" is the real frame itself,
        // so nothing is taken from it)
        let real = pr.real_view(frame).clone();
        let picture = picture.map(|p| shown.map_or(p, |shown| (shown, &real)));
        let handed = pr.present(device, queue, frame, picture);
        // the test modes' files: the frames as shown, the images moving
        // the labels
        if handed && wanted {
            let (real, composed) = pr.shown_images(frame);
            let (real, composed) = (real.clone(), composed.clone());
            let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("frame gen readback"),
            });
            let first = self.readbacks.len();
            self.read_back(device, &mut encoder, format!("shown_{frame}"), &real);
            if shown_generated {
                self.read_back(device, &mut encoder, format!("shown_live_{frame}"), &composed);
            }
            if let Some((moved, after_labels)) = labelled.filter(|_| shown_generated) {
                self.read_back(device, &mut encoder, format!("moved_{frame}"), moved.texture());
                self.read_back(device, &mut encoder, format!("labelled_{frame}"), after_labels.texture());
            }
            // (submitted here, after the frame's own commands)
            for r in &mut self.readbacks[first..] {
                r.taken = true;
            }
            queue.submit([encoder.finish()]);
        }
    }

    /// The frame generated with this frame, before its `present`: the
    /// window's values as they are, at its size. None when none was made or
    /// none will be shown.
    pub(crate) fn generated_picture(&self) -> Option<&wgpu::TextureView> {
        self.generated.filter(|_| self.presenter.is_some())?;
        self.frames.as_ref().map(|f| &f.result.1)
    }

    /// [`Self::generated_picture`], and the scene of the real frame before
    /// its interface.
    pub(crate) fn generated_pictures(&self) -> Option<(&wgpu::TextureView, &wgpu::TextureView)> {
        let slot = self.generated.filter(|_| self.presenter.is_some())?;
        self.frames.as_ref().map(|f| (&f.result.1, &f.scene[slot].1))
    }

    /// Whether its frames are being shown (a pacing thread runs).
    pub(crate) fn presenting(&self) -> bool {
        self.presenter.is_some()
    }

    fn wanted(&self, frame: u64) -> bool {
        self.dir.is_some() && self.frames_wanted.is_some_and(|(a, b)| (a..=b).contains(&frame))
    }

    fn read_back(&mut self, device: &wgpu::Device, encoder: &mut wgpu::CommandEncoder, name: String, texture: &wgpu::Texture) {
        let (w, h) = (texture.width(), texture.height());
        let row = (w * 4).div_ceil(256) * 256;
        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("frame gen readback"),
            size: crate::readback::readback_size(u64::from(row) * u64::from(h)),
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        encoder.copy_texture_to_buffer(
            texture.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(row),
                    rows_per_image: Some(h),
                },
            },
            wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
        );
        let bgra = matches!(
            texture.format(),
            wgpu::TextureFormat::Bgra8Unorm | wgpu::TextureFormat::Bgra8UnormSrgb
        );
        self.readbacks.push(Readback {
            name,
            buffer,
            size: (w, h),
            row,
            bgra,
            state: Arc::new(AtomicU8::new(WAITING)),
            mapping: false,
            taken: false,
        });
    }

    /// Interpolate with this frame: called after the post-processing,
    /// before the interface is drawn over the scene.
    pub(crate) fn encode(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, encoder: &mut wgpu::CommandEncoder, f: FrameInputs) {
        self.drop_staged();
        self.harvest();
        self.generated = None;
        if !self.enabled {
            return;
        }
        let display = (f.scene.width(), f.scene.height());
        let render = (f.render_size.0.max(1), f.render_size.1.max(1));
        let scene_format = f.scene.format().remove_srgb_suffix();
        if !matches!(scene_format, wgpu::TextureFormat::Bgra8Unorm | wgpu::TextureFormat::Rgba8Unorm) {
            if !self.logged_inputs {
                log::warn!(
                    "frame gen: the scene's format {:?} is not 8-bit RGBA, nothing done",
                    f.scene.format()
                );
                self.logged_inputs = true;
            }
            return;
        }
        if self.had_motion != Some(f.motion.is_some()) {
            log::info!(
                "frame gen: frame {}, render {}x{}, display {}x{}, objects' motion {}",
                f.index,
                render.0,
                render.1,
                display.0,
                display.1,
                if f.motion.is_some() {
                    "from the prepass"
                } else {
                    "none (the camera's only)"
                }
            );
            self.had_motion = Some(f.motion.is_some());
        }
        if self
            .frames
            .as_ref()
            .is_none_or(|s| s.render != render || s.display != display || s.scene_format != scene_format)
        {
            self.frames = None;
            self.sized = None;
            if let Some(m) = &mut self.metalfx {
                m.interpolation = None;
            }
            let metalfx = self.metalfx.is_some();
            let ((frames, sized), refused) = crate::gpu_alloc::scoped(device, || {
                (
                    Frames::new(device, render, display, scene_format, metalfx),
                    (!metalfx).then(|| Sized::new(device, render, display)),
                )
            });
            self.last = None;
            self.before_last = None;
            if refused {
                log::warn!("frame gen: out of video memory for its buffers");
                return;
            }
            self.frames = Some(frames);
            self.sized = sized;
        }
        let n = f.index;
        let follows = |prev: Option<u64>, by: u64| prev.is_some_and(|p| p + by == n);
        // a camera cut (said by the renderer, or a jump of the camera: a
        // teleport in the region, a camera snapped elsewhere), or a frame
        // missed: the interpolation starts again
        let jumped = self.camera.is_some_and(|before| camera_jumped(before, (f.camera_pos, f.view)));
        self.camera = Some((f.camera_pos, f.view));
        if f.reset || jumped || !follows(self.last, 1) {
            self.since_reset = 0;
            self.mid_start = None;
            self.last = None;
            self.before_last = None;
        }
        if let Some(csv) = &mut self.csv
            && self.frames_wanted.is_some_and(|frames| time_kept(frames, n))
        {
            let _ = writeln!(csv, "{n},{:.6}", f.time);
        }

        let fr = self.frames.as_mut().expect("made above");
        let slot = (n % 3) as usize;
        encoder.copy_texture_to_texture(
            f.scene.as_image_copy(),
            fr.scene[slot].0.as_image_copy(),
            wgpu::Extent3d {
                width: display.0,
                height: display.1,
                depth_or_array_layers: 1,
            },
        );
        if std::mem::take(&mut fr.unwritten) {
            encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("frame gen result clear"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &fr.result.1,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                ..Default::default()
            });
        }

        // which interpolation this frame makes
        let pair = match self.mode {
            Mode::Live => follows(self.last, 1).then_some(1),
            Mode::Mid => {
                let start = *self.mid_start.get_or_insert(n);
                (follows(self.last, 1) && follows(self.before_last, 2) && (n - start).is_multiple_of(2)).then_some(2)
            }
        };
        if self.metalfx.is_some() {
            self.encode_metalfx(device, queue, encoder, &f, slot, pair.is_some());
        } else {
            self.encode_amd(device, queue, encoder, &f, slot, pair);
        }

        // the files
        let real_wanted = self.wanted(n);
        let gen_name = match pair {
            Some(2) => Some(format!("gen_{}", n - 1)),
            Some(_) => Some(format!("live_{n}")),
            None => None,
        };
        let gen_wanted = match pair {
            Some(2) => self.wanted(n - 1),
            Some(_) => self.wanted(n),
            None => false,
        };
        let frames = self.frames.take().expect("made above");
        if real_wanted {
            self.read_back(device, encoder, format!("real_{n}"), &frames.scene[slot].0);
        }
        if self.metalfx.is_some() {
            // (MetalFX writes the result after this encoder: read after
            // its commands, in this frame, while the result is this one)
            let read = (self.generated.is_some() && self.wanted(n)).then(|| {
                let mut after = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
                    label: Some("frame gen readback"),
                });
                self.read_back(device, &mut after, format!("live_{n}"), &frames.result.0);
                after.finish()
            });
            if let Some(m) = &mut self.metalfx {
                m.read = read;
            }
        } else if let (true, Some(name)) = (gen_wanted, gen_name) {
            self.read_back(device, encoder, name, &frames.result.0);
        }
        self.frames = Some(frames);

        self.before_last = self.last;
        self.last = Some(n);
        self.staged = Some(n);
    }

    /// Forgets a frame that was encoded and never taken for its submit (an
    /// encoder thread failed and the renderer dropped the frame): nothing
    /// of it ran. Its pictures are not read, MetalFX's commands and the
    /// generated frame's readback are not handed to a later frame, and it
    /// is not the frame before of the next one, whose copy of the scene
    /// would be an older frame's: the interpolation starts again.
    fn drop_staged(&mut self) {
        if self.staged.take().is_none() {
            return;
        }
        self.readbacks.retain(|r| r.taken);
        if let Some(m) = &mut self.metalfx {
            m.commands = None;
            m.read = None;
        }
        self.generated = None;
        self.last = None;
        self.before_last = None;
    }

    /// MetalFX's interpolation between this frame and the one before
    /// (`follows`: there is one), into a command buffer the renderer submits
    /// after the frame's own (`take_commands`). No frame is generated while
    /// the interpolator is being made, or where MetalFX refuses.
    fn encode_metalfx(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        f: &FrameInputs,
        slot: usize,
        follows: bool,
    ) {
        let fr = self.frames.as_ref().expect("made by encode");
        let m = self.metalfx.as_mut().expect("asked by encode");
        m.commands = None;
        m.read = None;
        let delta = m.time.replace(f.time).map_or(0.0, |before| f.time - before);
        if !follows {
            return;
        }
        if m.interpolation.is_none() {
            let Some(interpolator) = m.maker.interpolator(device, fr.render, fr.display, fr.scene_format) else {
                return;
            };
            let usages = (SCENE_USAGE, METALFX_RESULT_USAGE);
            m.interpolation = crate::metalfx_fg::Interpolation::new(device, queue, interpolator, fr.render, fr.display, usages);
            if m.interpolation.is_none() {
                m.maker.refuse(fr.render, fr.display, fr.scene_format);
                return;
            }
            // (frames went by while it was made: its first is a new start)
            self.since_reset = 0;
        }
        let Some(interpolation) = m.interpolation.as_mut() else {
            return;
        };
        let frame = crate::metalfx_fg::Frame {
            color: &fr.scene[slot].0,
            prev_color: &fr.scene[(slot + 2) % 3].0,
            output: &fr.result.0,
            depth: f.depth,
            motion: f.motion,
            reproj: f.reproj,
            jitter: f.jitter,
            near: f.near,
            far: f.far,
            fov_y: f.fov_y,
            delta,
            reset: self.since_reset == 0,
        };
        match interpolation.encode(device, encoder, &frame) {
            Some(commands) => {
                m.commands = Some(commands);
                // (MetalFX's first frames after a reset are the newer
                // scene as it is: not shown)
                if self.since_reset >= crate::metalfx_fg::WARM_UP {
                    self.generated = Some(slot);
                }
                self.since_reset += 1;
            }
            None => {
                m.interpolation = None;
                m.maker.refuse(fr.render, fr.display, fr.scene_format);
            }
        }
    }

    /// MetalFX's command buffer of frame `index`, just encoded, then the
    /// generated frame's readback for the files, to submit in this order
    /// after the frame's encoders and before `present`. Taken once the
    /// frame is to be submitted, by every generator: what it encoded counts
    /// from then on, its pictures are read (`Readback::taken`) and it is
    /// the frame before of the next one. A frame that encoded none (a
    /// photo) is handed nothing, and nothing of a frame dropped before it
    /// (`drop_staged`).
    pub(crate) fn take_commands(&mut self, index: u64) -> impl Iterator<Item = wgpu::CommandBuffer> + use<> {
        if self.staged != Some(index) {
            self.drop_staged();
            return None.into_iter().chain(None);
        }
        self.staged = None;
        for r in &mut self.readbacks {
            r.taken = true;
        }
        let m = self.metalfx.as_mut();
        let (commands, read) = m.map_or((None, None), |m| (m.commands.take(), m.read.take()));
        commands.into_iter().chain(read)
    }

    /// MetalFX interpolates: the prepass writes the motion vectors for it
    /// while frames are generated, whatever the anti-aliasing, and the
    /// blended faces theirs (renderer.rs `BlendMotionReader`).
    pub(crate) fn wants_motion(&self) -> bool {
        self.enabled && self.metalfx.is_some()
    }

    /// AMD's interpolation with this frame: its inputs every frame, and the
    /// frame between this one and the one `pair` frames before.
    fn encode_amd(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        f: &FrameInputs,
        slot: usize,
        pair: Option<u64>,
    ) {
        let n = f.index;
        let fr = self.frames.as_ref().expect("made by encode");
        let s = self.sized.as_ref().expect("made by encode");
        let p = self.pipelines.as_ref().expect("AMD's interpolation");
        let (render, display) = (fr.render, fr.display);
        let fov_x = 1.0 / f.proj.x_axis.x;
        let fov_y = 1.0 / f.proj.y_axis.y;
        let [x, y] = crate::fsr::device_to_view(f.proj);
        let u = FgU {
            reproj: f.reproj.to_cols_array_2d(),
            render_size: [render.0 as i32, render.1 as i32],
            display_size: [display.0 as i32, display.1 as i32],
            device_to_view: [x, y, fov_x.abs(), fov_y.abs()],
            jitter: f.jitter.to_array(),
            tan_half_fov: fov_x.abs(),
            frame_index: self.since_reset,
            motion_on: u32::from(f.motion.is_some()),
            mv_levels: s.mv_pyramid.levels.len() as i32,
            color_levels: s.color_pyramid.levels.len() as i32,
            of_on: u32::from(flow_on()),
            of_tex_size: [s.flow.sizes[0].0 as i32, s.flow.sizes[0].1 as i32],
            of_field_size: [s.flow.field_size.0 as i32, s.flow.field_size.1 as i32],
            debug: debug_view(),
            pad: [0; 3],
        };
        queue.write_buffer(&p.uniform, 0, bytemuck::bytes_of(&u));

        let cur_motion = &s.motion[(n % 2) as usize];
        let old_motion = &s.motion[((n + 1) % 2) as usize];
        let ub = || buf(0, &p.uniform);
        let sampler = || wgpu::BindGroupEntry {
            binding: 1,
            resource: wgpu::BindingResource::Sampler(&p.sampler),
        };
        let timer = self.timer.as_ref();
        // ---- the motion's input, every frame
        {
            let g = group(
                device,
                &p.prepare,
                &[
                    ub(),
                    tex(2, f.depth),
                    tex(3, f.motion.unwrap_or(&p.empty_motion)),
                    buf(10, &s.dilated_depth),
                    tex(11, cur_motion),
                ],
            );
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("frame gen prepare"),
                timestamp_writes: timer.map(|t| wgpu::ComputePassTimestampWrites {
                    query_set: &t.queries,
                    beginning_of_pass_write_index: Some(0),
                    end_of_pass_write_index: Some(1),
                }),
            });
            dispatch(&mut pass, &p.prepare, &g, render);
            if flow_on() {
                let fl = &s.flow;
                let luma = &fl.luma[slot];
                let g = group(
                    device,
                    &p.prepare_luma,
                    &[buf(0, &fl.uniforms[0]), tex(1, &fr.scene[slot].1), buf(2, &luma[0])],
                );
                dispatch(&mut pass, &p.prepare_luma, &g, display);
                for l in 1..FLOW_LEVELS {
                    let g = group(
                        device,
                        &p.luma_pyramid,
                        &[buf(0, &fl.uniforms[l]), buf(2, &luma[l]), buf(3, &luma[l - 1])],
                    );
                    dispatch(&mut pass, &p.luma_pyramid, &g, fl.luma_sizes[l]);
                }
            }
        }
        let mut interpolated = false;
        if let Some(span) = pair {
            let prev_scene = &fr.scene[((n + 3 - span) % 3) as usize].1;
            let cur_scene = &fr.scene[slot].1;
            for b in [&s.rec_prev, &s.rec_interp, &s.field_x, &s.field_y, &s.flow.field_x, &s.flow.field_y] {
                encoder.clear_buffer(b, 0, None);
            }
            // the optical flow's groups: each level's search, filter and
            // upscale to the finer level
            let fl = &s.flow;
            let (cur_luma, prev_luma) = (&fl.luma[slot], &fl.luma[((n + 3 - span) % 3) as usize]);
            let flow_groups: Vec<_> = if flow_on() {
                (0..FLOW_LEVELS)
                    .rev()
                    .map(|l| {
                        let u = || buf(0, &fl.uniforms[l]);
                        let search = group(
                            device,
                            &p.search,
                            &[u(), buf(4, &cur_luma[l]), buf(5, &prev_luma[l]), buf(6, &fl.estimate[l])],
                        );
                        let median = group(device, &p.median, &[u(), buf(7, &fl.estimate[l]), buf(8, &fl.filtered[l])]);
                        let upscale = (l > 0).then(|| {
                            group(
                                device,
                                &p.upscale,
                                &[
                                    u(),
                                    buf(4, &cur_luma[l]),
                                    buf(5, &prev_luma[l]),
                                    buf(9, &fl.filtered[l]),
                                    buf(10, &fl.estimate[l - 1]),
                                ],
                            )
                        });
                        (l, search, median, upscale)
                    })
                    .collect()
            } else {
                Vec::new()
            };
            let g_of_field = group(
                device,
                &p.of_field,
                &[
                    ub(),
                    sampler(),
                    tex(4, prev_scene),
                    tex(5, cur_scene),
                    buf(42, &fl.field_x),
                    buf(43, &fl.field_y),
                    buf(44, &fl.filtered[0]),
                ],
            );
            let motion = if span == 2 { &s.pair } else { cur_motion };
            let groups = [
                (span == 2).then(|| {
                    group(
                        device,
                        &p.compose,
                        &[ub(), tex(6, old_motion), tex(12, cur_motion), tex(13, &s.pair)],
                    )
                }),
                Some(group(
                    device,
                    &p.reconstruct_prev,
                    &[ub(), tex(14, motion), buf(15, &s.dilated_depth), buf(20, &s.rec_prev)],
                )),
                Some(group(
                    device,
                    &p.reconstruct_interp,
                    &[ub(), tex(14, motion), buf(15, &s.dilated_depth), buf(21, &s.rec_interp)],
                )),
                Some(group(
                    device,
                    &p.game_field,
                    &[
                        ub(),
                        sampler(),
                        tex(4, prev_scene),
                        tex(5, cur_scene),
                        tex(14, motion),
                        buf(15, &s.dilated_depth),
                        buf(22, &s.field_x),
                        buf(23, &s.field_y),
                    ],
                )),
            ];
            let level_group = |pipeline: &wgpu::ComputePipeline, pyramid: &Pyramid, l: usize, source: &[wgpu::BindGroupEntry]| {
                // (the levels after the first read no frame uniform)
                let mut entries = vec![buf(7, &pyramid.sizes[l].0), tex(30, &pyramid.levels[l])];
                if l > 0 {
                    entries.push(tex(31, &pyramid.levels[l - 1]));
                } else {
                    entries.push(ub());
                }
                entries.extend_from_slice(source);
                group(device, pipeline, &entries)
            };
            let mv_levels: Vec<_> = (0..s.mv_pyramid.levels.len())
                .map(|l| {
                    if l == 0 {
                        level_group(&p.mv_pyramid0, &s.mv_pyramid, 0, &[buf(24, &s.field_x), buf(25, &s.field_y)])
                    } else {
                        level_group(&p.mv_pyramid, &s.mv_pyramid, l, &[])
                    }
                })
                .collect();
            let g_disocc = group(
                device,
                &p.disocclusion,
                &[
                    ub(),
                    buf(15, &s.dilated_depth),
                    buf(24, &s.field_x),
                    buf(25, &s.field_y),
                    buf(26, &s.rec_interp),
                    buf(27, &s.rec_prev),
                    tex(32, &s.mv_pyramid.whole),
                    tex(33, &s.disocclusion),
                ],
            );
            let g_interp = group(
                device,
                &p.interpolate,
                &[
                    ub(),
                    sampler(),
                    tex(4, prev_scene),
                    tex(5, cur_scene),
                    buf(24, &s.field_x),
                    buf(25, &s.field_y),
                    tex(32, &s.mv_pyramid.whole),
                    tex(34, &s.disocclusion),
                    tex(35, &s.output),
                    buf(40, &s.flow.field_x),
                    buf(41, &s.flow.field_y),
                ],
            );
            let color_levels: Vec<_> = (0..s.color_pyramid.levels.len())
                .map(|l| {
                    if l == 0 {
                        level_group(&p.color_pyramid0, &s.color_pyramid, 0, &[tex(36, &s.output)])
                    } else {
                        level_group(&p.color_pyramid, &s.color_pyramid, l, &[])
                    }
                })
                .collect();
            let g_inpaint = group(
                device,
                &p.inpaint,
                &[ub(), tex(36, &s.output), tex(37, &s.color_pyramid.whole), tex(38, &fr.result.1)],
            );

            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("frame gen interpolation"),
                timestamp_writes: timer.map(|t| wgpu::ComputePassTimestampWrites {
                    query_set: &t.queries,
                    beginning_of_pass_write_index: Some(2),
                    end_of_pass_write_index: Some(3),
                }),
            });
            let [g_compose, g_rec_prev, g_rec_interp, g_field] = &groups;
            if let Some(g) = g_compose {
                dispatch(&mut pass, &p.compose, g, render);
            }
            dispatch(&mut pass, &p.reconstruct_prev, g_rec_prev.as_ref().expect("made"), render);
            dispatch(&mut pass, &p.reconstruct_interp, g_rec_interp.as_ref().expect("made"), render);
            dispatch(&mut pass, &p.game_field, g_field.as_ref().expect("made"), render);
            for (l, g) in mv_levels.iter().enumerate() {
                let pipeline = if l == 0 { &p.mv_pyramid0 } else { &p.mv_pyramid };
                dispatch(&mut pass, pipeline, g, s.mv_pyramid.sizes[l].1);
            }
            dispatch(&mut pass, &p.disocclusion, &g_disocc, render);
            for (l, search, median, upscale) in &flow_groups {
                // (the finest level's search, three quarters of the flow's
                // work, only with AURORA_FG_FLOW_FULL: its vectors are then
                // the half-size level's, upscaled and matched at full size)
                if *l > 0 || flow_full() {
                    pass.set_pipeline(&p.search);
                    pass.set_bind_group(0, search, &[]);
                    pass.dispatch_workgroups(fl.sizes[*l].0, fl.sizes[*l].1, 1);
                }
                dispatch(&mut pass, &p.median, median, fl.sizes[*l]);
                if let Some(g) = upscale {
                    dispatch(&mut pass, &p.upscale, g, fl.sizes[*l - 1]);
                }
            }
            if !flow_groups.is_empty() {
                dispatch(&mut pass, &p.of_field, &g_of_field, fl.field_size);
            }
            dispatch(&mut pass, &p.interpolate, &g_interp, display);
            for (l, g) in color_levels.iter().enumerate() {
                let pipeline = if l == 0 { &p.color_pyramid0 } else { &p.color_pyramid };
                dispatch(&mut pass, pipeline, g, s.color_pyramid.sizes[l].1);
            }
            dispatch(&mut pass, &p.inpaint, &g_inpaint, display);
            drop(pass);
            interpolated = true;
            // (the first after a reset is the current frame: none to show)
            if self.since_reset > 0 {
                self.generated = Some(slot);
            }
            self.since_reset += 1;
        }
        if let Some(t) = &mut self.timer {
            let i = t.next;
            if t.ring[i].1.load(Ordering::Acquire) == FREE {
                encoder.resolve_query_set(&t.queries, 0..STAMPS, &t.resolve, 0);
                encoder.copy_buffer_to_buffer(&t.resolve, 0, &t.ring[i].0, 0, u64::from(STAMPS) * 8);
                t.ring[i].1.store(QUEUED, Ordering::Release);
                t.ring[i].2 = interpolated;
                t.next = (i + 1) % t.ring.len();
            }
        }
    }

    /// After the frame's submit: the mappings of what it read back begin.
    pub(crate) fn after_submit(&mut self) {
        for r in &mut self.readbacks {
            if !r.mapping {
                r.mapping = true;
                let state = r.state.clone();
                r.buffer.map_async(wgpu::MapMode::Read, .., move |result| {
                    state.store(if result.is_ok() { MAPPED } else { FAILED }, Ordering::Release);
                });
            }
        }
        if let Some(t) = &mut self.timer {
            for (buffer, state, _) in &mut t.ring {
                if state.load(Ordering::Acquire) == QUEUED {
                    state.store(MAPPING, Ordering::Release);
                    let state = state.clone();
                    buffer.map_async(wgpu::MapMode::Read, .., move |result| {
                        state.store(if result.is_ok() { READY } else { FREE }, Ordering::Release);
                    });
                }
            }
        }
    }

    /// What the GPU has finished: the pictures to their files, the stamps
    /// to the log.
    fn harvest(&mut self) {
        let mut kept = Vec::new();
        for r in self.readbacks.drain(..) {
            match r.state.load(Ordering::Acquire) {
                MAPPED => {
                    let data = match r.buffer.slice(..).get_mapped_range() {
                        Ok(data) => data,
                        Err(e) => {
                            log::warn!("frame gen: {} not read back: {e}", r.name);
                            continue;
                        }
                    };
                    let picture = Picture {
                        name: r.name,
                        size: r.size,
                        row: r.row,
                        bgra: r.bgra,
                        data: data.to_vec(),
                    };
                    drop(data);
                    r.buffer.unmap();
                    if let Some(w) = &self.writer {
                        let _ = w.send(picture);
                    }
                }
                FAILED => log::warn!("frame gen: {} not read back", r.name),
                _ => kept.push(r),
            }
        }
        self.readbacks = kept;
        if let Some(t) = &mut self.timer {
            for (buffer, state, interpolated) in &mut t.ring {
                if state.load(Ordering::Acquire) == READY {
                    let stamps: Vec<u64> = match buffer.slice(..).get_mapped_range() {
                        Ok(data) => bytemuck::cast_slice(&data[..STAMPS as usize * 8]).to_vec(),
                        Err(_) => vec![0; STAMPS as usize],
                    };
                    buffer.unmap();
                    state.store(FREE, Ordering::Release);
                    let ms = |a: u64, b: u64| b.saturating_sub(a) as f32 * t.period_ns / 1e6;
                    t.prepare_ms.push(ms(stamps[0], stamps[1]));
                    if *interpolated {
                        t.interpolate_ms.push(ms(stamps[2], stamps[3]));
                    }
                }
            }
            if t.prepare_ms.len() >= 120 {
                let mean = |v: &[f32]| {
                    if v.is_empty() {
                        0.0
                    } else {
                        v.iter().sum::<f32>() / v.len() as f32
                    }
                };
                let max = |v: &[f32]| v.iter().copied().fold(0.0f32, f32::max);
                log::info!(
                    "frame gen GPU: prepare {:.3} ms (max {:.3}), interpolation {:.3} ms (max {:.3}) over {} interpolations",
                    mean(&t.prepare_ms),
                    max(&t.prepare_ms),
                    mean(&t.interpolate_ms),
                    max(&t.interpolate_ms),
                    t.interpolate_ms.len()
                );
                t.prepare_ms.clear();
                t.interpolate_ms.clear();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_times_kept_are_the_frames_asked_and_two_each_side_to_the_last_number() {
        assert!(!time_kept((10, 12), 7) && time_kept((10, 12), 8) && time_kept((10, 12), 14) && !time_kept((10, 12), 15));
        assert!(time_kept((0, 3), 0) && time_kept((0, 3), 5));
        // (`AURORA_FG_PROTO_FRAMES=0-18446744073709551615`: every frame)
        assert!(time_kept((0, u64::MAX), 2) && time_kept((0, u64::MAX), u64::MAX));
    }

    /// The shaders validate with no optional capability, and write to
    /// SPIR-V and MSL one entry point at a time, as wgpu writes them; the
    /// uniforms' sizes are the WGSL structs'.
    #[test]
    fn frame_gen_shaders_are_valid() {
        for (source, uniform, size) in [
            (include_str!("shaders/frame_gen.wgsl"), "Fg", std::mem::size_of::<FgU>()),
            (include_str!("shaders/frame_gen_flow.wgsl"), "Of", std::mem::size_of::<OfU>()),
            (
                include_str!("shaders/frame_gen_present.wgsl"),
                "Present",
                std::mem::size_of::<crate::frame_gen_present::PresentU>(),
            ),
        ] {
            let module = naga::front::wgsl::parse_str(source).unwrap_or_else(|e| panic!("{}", e.emit_to_string(source)));
            let info = naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::empty())
                .validate(&module)
                .unwrap_or_else(|e| panic!("{e:?}"));
            let ty = module
                .types
                .iter()
                .find(|(_, t)| t.name.as_deref() == Some(uniform))
                .map(|(_, t)| t.inner.size(module.to_ctx()))
                .expect("uniform struct");
            assert_eq!(ty as usize, size, "{uniform}");
            for ep in &module.entry_points {
                let spv = naga::back::spv::PipelineOptions {
                    shader_stage: ep.stage,
                    entry_point: ep.name.clone(),
                };
                naga::back::spv::write_vec(&module, &info, &naga::back::spv::Options::default(), Some(&spv))
                    .unwrap_or_else(|e| panic!("{}: {e:?}", ep.name));
                let msl = naga::back::msl::PipelineOptions {
                    entry_point: Some((ep.stage, ep.name.clone())),
                    ..Default::default()
                };
                let options = naga::back::msl::Options {
                    lang_version: (2, 4),
                    ..Default::default()
                };
                naga::back::msl::write_string(&module, &info, &options, &msl).unwrap_or_else(|e| panic!("{}: {e:?}", ep.name));
            }
        }
    }

    #[test]
    fn amds_frame_generation_is_never_asked_for_on_a_mac() {
        assert!(!amd_wanted(false));
        assert_eq!(amd_wanted(true), cfg!(not(target_os = "macos")));
    }

    /// MetalFX's frame generation on a device that has it, every picture
    /// wanted (read back, written nowhere, whatever folder the environment
    /// names); None, said, where MetalFX has none.
    #[cfg(target_os = "macos")]
    fn metalfx_gen() -> Option<(wgpu::Device, wgpu::Queue, FrameGen)> {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
            backends: crate::BACKENDS,
            ..wgpu::InstanceDescriptor::new_without_display_handle()
        });
        let Ok(adapter) = pollster::block_on(instance.request_adapter(&Default::default())) else {
            eprintln!("skipped: no GPU adapter");
            return None;
        };
        let (device, queue) = pollster::block_on(adapter.request_device(&Default::default())).expect("GPU device");
        if crate::metalfx_fg::support_on(&device) != crate::MetalFxSupport::Ready {
            eprintln!("skipped: no MetalFX frame interpolation on this system");
            return None;
        }
        let fg = FrameGen::metalfx((Some(PathBuf::new()), Some((0, u64::MAX / 2)), None, None));
        Some((device, queue, fg))
    }

    /// The colour of the scenes [`still_frame`] draws, and its bytes in the
    /// window's format (BGRA).
    #[cfg(target_os = "macos")]
    const SCENE: (wgpu::Color, [u8; 4]) = (
        wgpu::Color {
            r: 0.2,
            g: 0.4,
            b: 0.8,
            a: 1.0,
        },
        [204, 102, 51, 255],
    );

    /// One frame of a still camera over a scene of [`SCENE`]'s colour, the
    /// window `side` pixels each way.
    #[cfg(target_os = "macos")]
    fn still_frame(fg: &mut FrameGen, device: &wgpu::Device, queue: &wgpu::Queue, index: u64, side: u32) {
        frame_of(fg, device, queue, index, side, SCENE.0);
    }

    /// One frame of a still camera over a scene of one colour.
    #[cfg(target_os = "macos")]
    fn frame_of(fg: &mut FrameGen, device: &wgpu::Device, queue: &wgpu::Queue, index: u64, side: u32, colour: wgpu::Color) {
        let commands = frame_encoded(fg, device, queue, index, side, colour);
        let commands: Vec<_> = std::iter::once(commands).chain(fg.take_commands(index)).collect();
        queue.submit(commands);
    }

    /// The frame's own commands, encoded and not submitted.
    #[cfg(target_os = "macos")]
    fn frame_encoded(
        fg: &mut FrameGen,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        index: u64,
        side: u32,
        colour: wgpu::Color,
    ) -> wgpu::CommandBuffer {
        let texture = |format, usage| {
            device.create_texture(&wgpu::TextureDescriptor {
                label: None,
                size: wgpu::Extent3d {
                    width: side,
                    height: side,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage,
                view_formats: &[],
            })
        };
        let attachment = wgpu::TextureUsages::RENDER_ATTACHMENT;
        let scene = texture(wgpu::TextureFormat::Bgra8Unorm, attachment | wgpu::TextureUsages::COPY_SRC);
        let depth = texture(wgpu::TextureFormat::Depth32Float, attachment | wgpu::TextureUsages::TEXTURE_BINDING);
        let mut encoder = device.create_command_encoder(&Default::default());
        drop(encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: None,
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &scene.create_view(&Default::default()),
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(colour),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        }));
        fg.encode(
            device,
            queue,
            &mut encoder,
            FrameInputs {
                index,
                scene: &scene,
                depth: &depth.create_view(&Default::default()),
                motion: None,
                render_size: (side, side),
                reproj: Mat4::IDENTITY,
                proj: Mat4::IDENTITY,
                jitter: Vec2::ZERO,
                reset: false,
                camera_pos: glam::Vec3::ZERO,
                view: Mat4::IDENTITY,
                time: index as f32 / 60.0,
                near: 0.1,
                far: 256.0,
                fov_y: 1.0,
            },
        );
        encoder.finish()
    }

    /// Still frames until one generates: its number.
    #[cfg(target_os = "macos")]
    fn until_made(fg: &mut FrameGen, device: &wgpu::Device, queue: &wgpu::Queue, next: &mut u64, side: u32) -> u64 {
        let started = std::time::Instant::now();
        loop {
            still_frame(fg, device, queue, *next, side);
            *next += 1;
            if fg.generated.is_some() {
                return *next - 1;
            }
            assert!(
                started.elapsed() < std::time::Duration::from_secs(30),
                "no frame generated after 30 s"
            );
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
    }

    /// MetalFX's generated frame is read back in the frame that made it,
    /// after MetalFX's own commands: read before them, the picture is the
    /// result as it was, not the frame; and a result made again in the next
    /// frame (the window resized, frame generation turned off and on) takes
    /// nothing from its picture and gives none in its name.
    #[cfg(target_os = "macos")]
    #[test]
    fn a_generated_frames_picture_is_read_before_its_result_is_made_again_gpu() {
        let _gpu = crate::test_gpu::lock();
        let Some((device, queue, mut fg)) = metalfx_gen() else {
            return;
        };
        // the pictures read in a generated frame's name: their sizes
        let read = |fg: &FrameGen, made: u64| -> Vec<(u32, u32)> {
            let name = format!("live_{made}");
            fg.readbacks.iter().filter(|r| r.name == name).map(|r| r.size).collect()
        };
        // the middle pixel of the picture read in a generated frame's name
        let middle = |fg: &FrameGen, made: u64| -> [u8; 4] {
            let name = format!("live_{made}");
            let r = fg.readbacks.iter().find(|r| r.name == name).expect("its picture");
            r.buffer.slice(..).map_async(wgpu::MapMode::Read, |r| r.expect("the readback"));
            device.poll(wgpu::PollType::wait_indefinitely()).expect("the GPU");
            let data = r.buffer.slice(..).get_mapped_range().expect("the mapped readback");
            let at = ((r.size.1 / 2) * r.row + (r.size.0 / 2) * 4) as usize;
            let pixel = [data[at], data[at + 1], data[at + 2], data[at + 3]];
            drop(data);
            r.buffer.unmap();
            pixel
        };
        let is = |pixel: [u8; 4], colour: [u8; 4]| pixel.iter().zip(colour).all(|(a, b)| a.abs_diff(b) <= 6);
        let mut next = 0;
        let made = until_made(&mut fg, &device, &queue, &mut next, 256);
        assert_eq!(read(&fg, made), [(256, 256)], "read in the frame that made it");
        let pixel = middle(&fg, made);
        assert!(
            is(pixel, SCENE.1),
            "the picture is not the frame MetalFX made of two like scenes: {pixel:?}"
        );
        // the whole scene changes colour: MetalFX makes the newer scene of
        // the two (seen on an Apple M5 Pro, macOS 27.2). Read before its
        // commands, the picture is the frame made before, of the old colour
        let other = wgpu::Color {
            r: 0.8,
            g: 0.4,
            b: 0.2,
            a: 1.0,
        };
        frame_of(&mut fg, &device, &queue, next, 256, other);
        let pixel = middle(&fg, next);
        assert!(
            is(pixel, [51, 102, 204, 255]),
            "live_{next} read before MetalFX wrote it: {pixel:?}"
        );
        next += 1;
        // the window resized
        still_frame(&mut fg, &device, &queue, next, 128);
        assert_eq!(
            read(&fg, made),
            [(256, 256)],
            "live_{made} read again, from the result of another size"
        );
        next += 1;
        let made = until_made(&mut fg, &device, &queue, &mut next, 128);
        assert_eq!(read(&fg, made), [(128, 128)]);
        let pixel = middle(&fg, made);
        assert!(is(pixel, SCENE.1), "the picture after the resize is not the frame: {pixel:?}");
        fg.set_enabled(false);
        fg.set_enabled(true);
        still_frame(&mut fg, &device, &queue, next, 128);
        assert_eq!(
            read(&fg, made),
            [(128, 128)],
            "live_{made} read again, from the result made after it was turned off"
        );
    }

    /// A frame the renderer does not submit (an encoder thread failed: it
    /// drops the frame's commands and takes none of these) leaves no
    /// picture to read: its copies never ran, and the next frame's submit
    /// would map buffers nothing was written to.
    #[cfg(target_os = "macos")]
    #[test]
    fn a_frame_never_submitted_leaves_no_picture_to_read_gpu() {
        let _gpu = crate::test_gpu::lock();
        let Some((device, queue, mut fg)) = metalfx_gen() else {
            return;
        };
        let pictures = |fg: &FrameGen, n: u64| -> usize {
            let names = [format!("real_{n}"), format!("live_{n}")];
            fg.readbacks.iter().filter(|r| names.contains(&r.name)).count()
        };
        let mut next = 0;
        let made = until_made(&mut fg, &device, &queue, &mut next, 256);
        assert_eq!(pictures(&fg, made), 2, "the frame's and the generated one's");
        // encoded, then dropped with MetalFX's commands and the readback's
        let skipped = next;
        drop(frame_encoded(&mut fg, &device, &queue, skipped, 256, SCENE.0));
        assert_eq!(pictures(&fg, skipped), 2, "asked for while it was encoded");
        still_frame(&mut fg, &device, &queue, skipped + 1, 256);
        assert_eq!(pictures(&fg, skipped), 0, "pictures of a frame whose copies never ran");
        assert_eq!(pictures(&fg, made), 2, "a submitted frame's pictures stay");
    }

    /// A photo after a frame the renderer dropped: the photo encodes no
    /// frame generation and still takes its commands for its submit. The
    /// dropped frame's are not handed to it (MetalFX's would run a frame
    /// late, over inputs that were never drawn), and its pictures are not
    /// read.
    #[cfg(target_os = "macos")]
    #[test]
    fn a_frame_never_submitted_hands_nothing_to_a_frame_that_encoded_none_gpu() {
        let _gpu = crate::test_gpu::lock();
        let Some((device, queue, mut fg)) = metalfx_gen() else {
            return;
        };
        let mut next = 0;
        until_made(&mut fg, &device, &queue, &mut next, 256);
        let skipped = next;
        drop(frame_encoded(&mut fg, &device, &queue, skipped, 256, SCENE.0));
        assert_eq!(fg.take_commands(skipped + 1).count(), 0, "the commands of a frame that was dropped");
        assert!(
            fg.readbacks
                .iter()
                .all(|r| r.name != format!("real_{skipped}") && r.name != format!("live_{skipped}")),
            "pictures of a frame whose copies never ran"
        );
    }

    /// The frame after one the renderer dropped starts again: the dropped
    /// frame's copy of the scene never ran, and MetalFX would be given that
    /// texture, an older frame's, as the frame before.
    #[cfg(target_os = "macos")]
    #[test]
    fn the_frame_after_one_never_submitted_starts_again_gpu() {
        let _gpu = crate::test_gpu::lock();
        let Some((device, queue, mut fg)) = metalfx_gen() else {
            return;
        };
        let mut next = 0;
        until_made(&mut fg, &device, &queue, &mut next, 256);
        let skipped = next;
        drop(frame_encoded(&mut fg, &device, &queue, skipped, 256, SCENE.0));
        still_frame(&mut fg, &device, &queue, skipped + 1, 256);
        let named = |name: String| fg.readbacks.iter().filter(|r| r.name == name).count();
        assert_eq!(named(format!("real_{}", skipped + 1)), 1, "the frame's own picture");
        assert_eq!(
            named(format!("live_{}", skipped + 1)),
            0,
            "no frame made from one that was never drawn"
        );
        // and the frames that follow it are interpolated again
        let mut next = skipped + 2;
        until_made(&mut fg, &device, &queue, &mut next, 256);
    }

    /// Sizes the viewer refused are asked again once frame generation was
    /// off and is on: the video memory that refused the interpolation's
    /// textures, for which it goes off a while (`memory_settled`), can be
    /// free by then. Kept, the refusal left the window without generated
    /// frames until it was resized.
    #[cfg(target_os = "macos")]
    #[test]
    fn refused_sizes_generate_again_once_it_was_off_gpu() {
        let _gpu = crate::test_gpu::lock();
        let Some((device, queue, mut fg)) = metalfx_gen() else {
            return;
        };
        let mut next = 0;
        until_made(&mut fg, &device, &queue, &mut next, 256);
        let m = fg.metalfx.as_mut().expect("MetalFX's");
        m.interpolation = None;
        m.maker.refuse((256, 256), (256, 256), wgpu::TextureFormat::Bgra8Unorm);
        for _ in 0..3 {
            still_frame(&mut fg, &device, &queue, next, 256);
            next += 1;
        }
        assert!(
            fg.metalfx.as_ref().is_some_and(|m| m.interpolation.is_none()),
            "refused sizes were set up again while frame generation stayed on"
        );
        fg.set_enabled(false);
        fg.set_enabled(true);
        until_made(&mut fg, &device, &queue, &mut next, 256);
    }

    #[test]
    fn resizing_pauses_until_the_size_holds() {
        let t = std::time::Instant::now();
        assert!(resize_settled(None, t));
        assert!(!resize_settled(Some(t), t));
        assert!(!resize_settled(Some(t), t + RESIZE_HOLD / 2));
        assert!(resize_settled(Some(t), t + RESIZE_HOLD));
        // (a clock read before the resize was stamped)
        assert!(!resize_settled(Some(t + RESIZE_HOLD), t));
    }

    #[test]
    fn a_teleport_or_a_snapped_camera_is_a_cut() {
        let at = |x: f32, yaw: f32| {
            let eye = glam::Vec3::new(x, 0.0, 20.0);
            // a level camera turned by `yaw` about the up axis (z)
            let camera = Mat4::from_translation(eye) * Mat4::from_rotation_z(yaw) * Mat4::from_rotation_x(std::f32::consts::FRAC_PI_2);
            (eye, camera.inverse())
        };
        // walking, flying fast, turning in mouselook
        assert!(!camera_jumped(at(0.0, 0.0), at(0.5, 0.1)));
        assert!(!camera_jumped(at(0.0, 0.0), at(10.0, 0.0)));
        assert!(!camera_jumped(at(0.0, 0.0), at(0.0, 0.9)));
        // a teleport in the region, a camera turned round
        assert!(camera_jumped(at(0.0, 0.0), at(200.0, 0.0)));
        assert!(camera_jumped(at(0.0, 0.0), at(0.0, 2.5)));
    }

    #[test]
    fn a_pacing_thread_that_ended_holds_it_off_a_while() {
        let t = std::time::Instant::now();
        assert!(present_settled(None, t));
        assert!(!present_settled(Some(t), t));
        assert!(!present_settled(Some(t), t + PRESENT_HOLD / 2));
        assert!(present_settled(Some(t), t + PRESENT_HOLD));
        assert!(!present_settled(Some(t + PRESENT_HOLD), t));
    }

    #[test]
    fn full_memory_holds_it_off_a_while() {
        let t = std::time::Instant::now();
        assert!(memory_settled(None, t));
        assert!(!memory_settled(Some(t), t));
        assert!(!memory_settled(Some(t), t + MEMORY_HOLD / 2));
        assert!(memory_settled(Some(t), t + MEMORY_HOLD));
        assert!(!memory_settled(Some(t + MEMORY_HOLD), t));
    }

    #[test]
    fn the_pyramids_go_down_to_one_pixel() {
        assert_eq!(levels((1160, 652), MV_LEVELS), 11);
        assert_eq!(levels((960, 540), COLOR_LEVELS), 10);
        assert_eq!(levels((618, 348), COLOR_LEVELS), 10);
        assert_eq!(levels((1, 1), COLOR_LEVELS), 1);
    }
}

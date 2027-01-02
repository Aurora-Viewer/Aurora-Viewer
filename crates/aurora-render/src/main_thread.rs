// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/llviewerstats.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! The renderer as the scene sees it: the main thread's half.
//!
//! Who owns what:
//!
//! - **Main thread, here.** What to draw: the scene's stores and their CPU
//!   side — draw records and their face table ([`RecordStore`]), the object
//!   table of the GPU culling ([`CullTables`]), the geometry arena's
//!   allocators, the texture pages, slots and locations ([`TextureTable`]),
//!   joint palettes and skin bindings, the staging memory and the copies
//!   streamed from it ([`UploadQueue`]), the settings and the window size.
//!   The main thread creates GPU resources (creation has no ordering and
//!   the device is shared), but it never writes to them and never submits:
//!   every write goes to the journal of the frame being built (writes.rs).
//! - **Render thread, `Backend` (renderer.rs).** How to draw: the surface,
//!   pipelines, render targets, per-frame uniforms, egui, the compute
//!   culling and its bins, occlusion, readbacks. It is the only user of the
//!   queue.
//!
//! [`Renderer::render`] closes the frame on the main thread: the mirrors'
//! dirty ranges join the journal, and the journal, the streamed copies, the
//! handles of the scene's buffers as they are now, the camera, the CPU
//! draw lists and the interface leave as one frame packet (packet.rs). The
//! render thread replays the journal, then draws; meanwhile the main thread
//! is already on the next frame, whose writes go to another journal. So a
//! frame is always drawn with the data of one frame, whole.
//!
//! What comes back with the next hand-over (render_thread.rs): the frame's
//! statistics and the readbacks, each tied to the frame that asked —
//! the depth under the cursor (kept with the camera it was drawn with), the
//! culling counts, GPU timers. Two things wait for the render thread
//! instead: a frame that carries a capture (the same frame is captured as
//! before, and the caller reads `captured` right after), and the depth
//! under a click ([`Renderer::pick_world`]), which runs after the frame in
//! flight.

use crate::arena::{GeometryArena, MeshAlloc, RecordStore};
use crate::device_lost::DeviceLost;
use crate::gpu_cull::{CullObject, CullTables, GpuCull, NO_OBJECT};
use crate::packet::{AvatarMarks, FramePacket, FrameResult, SceneGpu, Spent, SurfaceState, capture_for};
use crate::render_thread::{Done, Host, Job, thread_wanted};
use crate::renderer::{Backend, BackendInit, RenderError};
use crate::textures::{MipLevel, TextureTable};
use crate::types::*;
use crate::upload::{StagedMesh, StagedTexture, StagingPool, UploadQueue};
use crate::writes::GpuWrites;
use glam::{Mat4, Vec3, Vec4};
use std::sync::Arc;
use std::time::{Duration, Instant};

#[derive(Debug, Clone)]
pub struct GpuInfo {
    pub name: String,
    pub backend: String,
    pub driver: String,
    pub bindless: bool,
    pub timestamps: bool,
    /// Elements a shader can bind in the array of texture pages: the pages
    /// the texture table can hold (its textures: `TextureTable::capacity`).
    pub max_textures: u32,
    /// Device-local heap size (MB), retained for adapter selection and the
    /// existing viewer-statistics protocol.
    pub vram_mb: Option<u64>,
    /// Classified dedicated heap capacity (MB); unlike `vram_mb`, this is
    /// zero when an integrated adapter exposes one unified shared heap.
    pub dedicated_mb: Option<u64>,
    /// Separate host-visible system memory (MB) available to an integrated
    /// GPU, when Vulkan exposes a distinct shared heap.
    pub shared_mb: Option<u64>,
    /// Integrated GPU (shares the system memory).
    pub integrated: bool,
    /// The PCI vendor id and the largest 2D texture side the adapter takes
    /// (Linden Lab's viewer statistics).
    pub vendor_id: u32,
    pub max_texture_size: u32,
    /// The names of the adapters that can present to the window, in the
    /// log's order: the choice of Preferences › Graphics.
    pub adapters: Vec<String>,
    /// Why the dedicated GPU may not be the one drawing (shown under that
    /// choice too).
    pub notice: Option<crate::adapter_choice::Notice>,
    /// Why a software renderer draws, when one does (#3740): the login
    /// screen, Preferences, the stall box and the crash report say it.
    pub software: Option<crate::adapter_choice::Software>,
    /// The Vulkan driver's version and limits (Linden Lab's viewer
    /// statistics); None on another backend.
    pub vulkan: Option<VulkanLimits>,
    /// Whether this device ray-traces (Preferences › Graphics › Ray
    /// tracing).
    pub ray_tracing: crate::RayTracingSupport,
    /// Whether DLSS can draw (Preferences › Graphics › FSR).
    pub dlss: crate::DlssSupport,
    /// The folder DLSS looks in for the user's files; None without the
    /// `dlss` feature.
    pub dlss_folder: Option<String>,
    /// Whether Apple MetalFX can draw (Preferences › Graphics ›
    /// Anti-aliasing), on a Mac.
    pub metalfx: crate::MetalFxSupport,
    /// Whether Apple MetalFX can interpolate frames (Preferences ›
    /// Graphics › Image), on a Mac.
    pub metalfx_fg: crate::MetalFxSupport,
    /// Whether direct presentation is offered on this card (Preferences ›
    /// Graphics › Smoothness; `present::direct_offered`).
    pub direct_present: bool,
}

impl GpuInfo {
    /// A discrete card with a known, small local heap.
    pub fn small_discrete(&self) -> bool {
        !self.integrated && self.vram_mb.is_some_and(|mb| mb < crate::vram::SMALL_CARD_MB)
    }

    /// Both independently reported heaps, without counting a unified heap twice.
    pub fn memory_label(&self) -> String {
        gpu_memory_label(self.dedicated_mb, self.shared_mb, self.integrated, self.vram_mb)
    }
}

/// What Linden Lab's viewer statistics report of the Vulkan driver, in
/// place of the Legacy Viewer's OpenGL limits (LLGLManager::asLLSD) and
/// with its Vulkan probe (llviewerstats.cpp): read once, when the device
/// opens.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct VulkanLimits {
    /// The loader's instance version (vkEnumerateInstanceVersion; 1.0 for
    /// a loader without it), as wgpu read it.
    pub instance_version: u32,
    /// The most samples both a colour and a depth framebuffer take
    /// (GL_MAX_SAMPLES).
    pub max_samples: u32,
    /// maxPerStageDescriptorSampledImages (GL_MAX_TEXTURE_IMAGE_UNITS).
    pub texture_units: u32,
    /// maxSampleMaskWords (GL_MAX_SAMPLE_MASK_WORDS).
    pub sample_mask_words: u32,
    /// The most samples of a sampled colour, depth and integer image
    /// (GL_MAX_COLOR_TEXTURE_SAMPLES, _DEPTH_, GL_MAX_INTEGER_SAMPLES).
    pub color_samples: u32,
    pub depth_samples: u32,
    pub integer_samples: u32,
}

/// The part of a range of skin bindings to send that is in a list of `len`.
fn skin_binds_range(dirty: std::ops::Range<usize>, len: usize) -> std::ops::Range<usize> {
    dirty.start.min(len)..dirty.end.min(len)
}

/// Merge changes to the current palettes in place and return the ranges
/// to seed in the previous palettes. Every range is in matrices. With a
/// larger buffer all slots start from this pose. If growth failed the
/// retained prefix still gets one full upload, but its history is valid
/// except for the slots that have just changed hands.
fn palette_uploads(
    current: &mut Vec<std::ops::Range<usize>>,
    posed: &[usize],
    fresh: &[usize],
    per: usize,
    len: usize,
    capacity: usize,
    grew: bool,
) -> Vec<std::ops::Range<usize>> {
    let fits = len.min(capacity);
    let mut previous = Vec::new();
    let slot = |&s: &usize| {
        let start = s.saturating_mul(per);
        start..start.saturating_add(per).min(fits)
    };
    if grew {
        previous.push(0..fits);
    } else {
        previous.extend(fresh.iter().map(slot).filter(|r| r.start < r.end));
        crate::rt_shadows::merge(&mut previous);
    }
    if grew || fits < len {
        current.clear();
        if fits != 0 {
            current.push(0..fits);
        }
    } else {
        current.extend_from_slice(&previous);
        current.extend(posed.iter().map(slot));
        current.retain_mut(|r| {
            r.end = r.end.min(fits);
            r.start < r.end
        });
        crate::rt_shadows::merge(current);
    }
    previous
}

/// Only the GPU needs the bits of a live morph mask. RT's CPU motion
/// estimate compares palette values as distances, so keep its original
/// 0/1 moving flags. Only skeleton slots have them, never the static
/// delta bank or slots of rigid movers.
fn rt_moving_flags(palettes: &mut [[[f32; 4]; 4]], slots: impl Iterator<Item = u32>, count: usize) {
    if palettes.is_empty() || count == 0 {
        return;
    }
    let end = crate::types::AVATAR_SNOW as usize;
    let first = end - count.div_ceil(16);
    debug_assert!(first >= crate::types::LIVE_MORPH_WEIGHTS as usize);
    for slot in slots {
        let base = slot as usize * crate::types::PALETTE_STRIDE as usize;
        if let Some(tail) = palettes.get_mut(base + first..base + end) {
            for flag in tail.iter_mut().flatten().flatten().rev().take(count) {
                *flag = f32::from(*flag != 0.0);
            }
        }
    }
}

/// Packet buffers kept for the next frames (one in flight, one being built).
const SPARE_PACKETS: usize = 2;

/// A frame the GPU has kept this long is a stall, not a slow frame (the
/// slowest real frames, a first frame with every pipeline to make, take
/// well under a second on the render thread).
pub const STALL_AFTER: Duration = Duration::from_secs(2);
/// While stalled, how long each frame waits for the GPU before the main
/// thread goes on: the window stays alive, the loop does not spin.
const STALL_POLL: Duration = Duration::from_millis(50);
/// How long a frame carrying a capture is waited for.
const CAPTURE_WAIT: Duration = Duration::from_secs(10);
/// The longest the frame pacing waits for the GPU (pacing.rs): a frame of
/// 10 frames per second, well past any frame drawn in a busy region.
pub(crate) const GPU_WAIT: Duration = Duration::from_millis(100);
/// AURORA_PROFILE: a wait for the GPU this long or more, and at least
/// twice the GPU's time for a frame's passes, is named in the log with what
/// the frames around it carried (`gpu wait:`); at most [`WAIT_LINES`] a
/// second.
const LONG_WAIT_MS: f32 = 10.0;
const WAIT_LINES: u32 = 10;

/// A GPU wait worth a `gpu wait:` line: long, and long for this GPU (a GPU
/// that takes 12 ms a frame keeps the main thread waiting about that long
/// in every frame).
fn long_gpu_wait(waited_ms: f32, gpu_ms: f32) -> bool {
    waited_ms >= LONG_WAIT_MS && waited_ms >= 2.0 * gpu_ms
}

/// Bytes of the interface's textures a frame writes (egui: fonts, images).
fn ui_texture_bytes(delta: &egui::TexturesDelta) -> u64 {
    delta
        .set
        .values()
        .flatten()
        .map(|d| (d.image.width() * d.image.height() * d.image.bytes_per_pixel()) as u64)
        .sum()
}

/// Interface texture changes kept while the GPU is stalled. Cleared when
/// dropped with the renderer: egui's debug builds refuse to drop a delta
/// not applied, and nobody draws any more then.
#[derive(Default)]
struct HeldTextures(egui::TexturesDelta);

impl Drop for HeldTextures {
    fn drop(&mut self) {
        self.0.clear();
    }
}

/// The device as the viewer's exit leaves it: once told it is the exit
/// (`Renderer::leak_device_at_exit`), it decides as it is dropped, after
/// the host (the renderer's field before it). The render thread has then
/// finished its last frame and been joined, so a window outside whose
/// first swapchain that frame made counts too; a thread left behind in the
/// GPU keeps the device anyway, its frame unfinished.
struct ExitDevice {
    device: wgpu::Device,
    at_exit: bool,
}

impl Drop for ExitDevice {
    fn drop(&mut self) {
        if !self.at_exit {
            return;
        }
        if let Some(why) = crate::outside::device_kept_at_exit() {
            log::info!("the device is left to the process at exit: {why}");
            std::mem::forget(self.device.clone());
        }
    }
}

/// Only the two header marks read by `avatar_snowed` and `avatar_water`.
/// Track what actually reached the palette buffer, even on a device with
/// no ray tracing. A partial pose upload may touch neither header, or just
/// one. In particular a dry sky says nothing about snow or water still
/// on an avatar, its clothes or an attached animesh.
#[derive(Default)]
struct AvatarWeather {
    marks: Vec<[bool; 2]>,
}

impl AvatarWeather {
    fn write(&mut self, mats: &[[[f32; 4]; 4]], a: usize, b: usize) {
        use crate::types::{AVATAR_SNOW, AVATAR_SNOW_MARK, AVATAR_WATER, PALETTE_STRIDE};
        let stride = PALETTE_STRIDE as usize;
        let end = b.div_ceil(stride);
        if self.marks.len() < end {
            self.marks.resize(end, [false; 2]);
        }
        for (slot, marks) in self.marks[..end].iter_mut().enumerate().skip(a / stride) {
            for (mark, offset) in marks.iter_mut().zip([AVATAR_SNOW, AVATAR_WATER]) {
                let i = slot * stride + offset as usize;
                if (a..b).contains(&i) {
                    *mark = mats[i][3][3] == AVATAR_SNOW_MARK;
                }
            }
        }
    }

    fn marks(&self) -> AvatarMarks {
        AvatarMarks {
            snow: self.marks.iter().any(|m| m[0]),
            water: self.marks.iter().any(|m| m[1]),
        }
    }

    /// Whether the skeleton `o` goes with is marked with either: what is worn,
    /// or an avatar's own body. Coarser than the culling's rule (cull.wgsl
    /// `weathered`), which needs the pose, and never drier.
    fn shows(&self, o: &CullObject) -> bool {
        use crate::gpu_cull::object_flags::{AVATAR, RIGGED};
        let body = o.flags & AVATAR != 0;
        let entry = if body { o.binds } else { o.anchor };
        match entry.checked_sub(1) {
            Some(entry) => self
                .marks
                .get((entry / crate::types::PALETTE_STRIDE) as usize)
                .is_none_or(|m| m[0] || m[1]),
            None => body || o.flags & RIGGED != 0,
        }
    }

    fn blend_class(&self, material: BlendMaterial, palettes: usize, needs_weather: bool) -> BlendClass {
        use BlendMaterial::{Palette, Static};
        // The draw always chooses the full shader for a weather run.
        // Do not request extra pipelines for those faces, even in Split.
        if needs_weather {
            return BlendClass::Full;
        }
        match material {
            Static(class) => class,
            Palette(class, slot) if usize::from(slot) < palettes && self.marks.get(usize::from(slot)) == Some(&[false; 2]) => class,
            _ => BlendClass::Full,
        }
    }
}

/// Handles of the scene's buffers (reference counted: no GPU work).
fn scene_gpu(
    records: &RecordStore,
    cull: &CullTables,
    textures: &TextureTable,
    geometry: &GeometryArena,
    palettes: &wgpu::Buffer,
    prev_palettes: &wgpu::Buffer,
    skin_binds: &wgpu::Buffer,
    avatar_marks: AvatarMarks,
    bind_generation: u64,
) -> SceneGpu {
    debug_assert!(prev_palettes.size() >= palettes.size());
    let (record_slots, face_count) = records.gpu_slots();
    SceneGpu {
        avatar_marks,
        records: records.buffer.clone(),
        palettes: palettes.clone(),
        skin_binds: skin_binds.clone(),
        skin_products: records.skin_products.frame(),
        prev_models: records.prev_models.clone(),
        prev_palettes: prev_palettes.clone(),
        records_key: (records.generation, bind_generation),
        faces: records.faces.buffer().clone(),
        face_count,
        objects: cull.objects.buffer().clone(),
        object_count: cull.objects.gpu_len(),
        joint_boxes: cull.boxes.buffer().clone(),
        record_slots,
        textures: textures.bind_group.clone(),
        vertices: geometry.vertex_buffer.clone(),
        skin: geometry.skin_buffer.clone(),
        skin_installed: geometry.skin_slots.installed(),
        skin_slots: geometry.skin_slots.faces.clone(),
        indices: geometry.index_buffer.clone(),
    }
}

pub struct Renderer {
    /// Where the backend runs. First field: dropped first, so the render
    /// thread has left before the scene's stores go.
    host: Host,
    /// Right after the host: the device kept at the exit is decided once
    /// the render thread has left (`ExitDevice`).
    exit_device: ExitDevice,
    vr: Arc<crate::vr_control::Control>,
    #[cfg(any(target_os = "linux", target_os = "windows", target_os = "macos"))]
    _xr_graphics: Option<crate::xr_device::Graphics>,
    pub device: wgpu::Device,
    pub info: GpuInfo,
    pub geometry: GeometryArena,
    /// Ranges written before another face of the same mesh was refused.
    /// Their staged copies must leave this frame before reusing them.
    cancelled_meshes: Vec<MeshAlloc>,
    /// Copies of the streamed data staged by background jobs (upload.rs),
    /// submitted just before the frame.
    pub uploads: UploadQueue,
    pub records: RecordStore,
    pub textures: TextureTable,
    /// Video memory budget and use of the moment, as the driver reports
    /// them (vram.rs).
    pub video_memory: crate::vram::VideoMemoryProbe,
    /// The skin bind or palette buffer could not grow: when to try again.
    palette_backoff: crate::gpu_alloc::Backoff,
    previous_backoff: crate::gpu_alloc::Backoff,
    /// Use the current pose for both samples until the history can
    /// accommodate every joint the vertex and compute shaders can read.
    history_short: bool,
    /// Keep optional skinning allocations behind pending uploads, even
    /// while a failed allocation is waiting for its retry.
    palettes_short: bool,
    binds_short: bool,
    skin_bind_backoff: crate::gpu_alloc::Backoff,
    /// The scene's tables of the GPU-driven draw lists (gpu_cull.rs).
    pub cull: CullTables,
    /// Queue writes of the frame being built (writes.rs).
    writes: GpuWrites,
    palette_buffer: wgpu::Buffer,
    /// The palettes as the last frame drew them (the motion vectors): the
    /// renderer copies `palette_buffer` into it at the end of each frame
    /// (`motion_history.rs`). The same size, unless video memory was full
    /// when the palettes grew.
    prev_palette_buffer: wgpu::Buffer,
    avatar_weather: AvatarWeather,
    /// What `palette_buffer` holds, kept when the device traces: the
    /// ray-traced shadows build a skeleton again only when it moved
    /// (rt_shadows.rs).
    rt_palettes: Vec<[[f32; 4]; 4]>,
    /// Its entries written since the ray tracer last read it.
    rt_written: Vec<std::ops::Range<usize>>,
    rt_poses: crate::rt_shadows::PoseTracker,
    /// The last frame's `Faces::waiting` and `Faces::behind`.
    rt_waiting: (u32, f32),
    /// The next frame starts the motion history again (`cut_motion_history`).
    motion_cut: bool,
    /// `FrameParams::exposure_cut` of a frame not sent, kept for the next.
    exposure_cut: bool,
    /// Sent with the next frame ([`Self::ray_tracing_sooner`]).
    rt_sooner: bool,
    /// A film of the live view is being recorded: ray tracing put aside for
    /// want of video memory does not come back in the middle of it.
    pub ray_tracing_held: bool,
    /// `shift_world`'s moves not yet sent with a frame.
    world_shift: [f32; 2],
    /// `rebase_world` was called since the last frame.
    rt_rebased: bool,
    /// The last frame gathered the faces to trace.
    rt_gathered: bool,
    /// The ray tracer the render thread last drew with (`FrameResult::rt`,
    /// 0 without one), and the one the faces were last gathered for.
    rt_made: u32,
    rt_followed: u32,
    /// Counts the frames whose changes of still casters were not told one by
    /// one (`StillChanges::lost`).
    still_lost: u64,
    /// The objects whose cast shadow changed, emptied at each frame.
    still_casters: Vec<u32>,
    /// Palette bytes written since the last frame (AURORA_PROFILE).
    palettes_uploaded: u64,
    /// Bytes of vertices deformed in place this frame (profile).
    vertices_uploaded: u64,
    /// Bytes of geometry written into the arena since the start (vertices,
    /// skin weights, indices): what the profile reports per second.
    pub geometry_uploaded: u64,
    skin_bind_buffer: wgpu::Buffer,
    /// Bumped when the palette or skin binding buffer is reallocated (the
    /// render thread rebuilds the records bind group).
    bind_generation: u64,
    /// The device can draw the GPU lists (and AURORA_CPU_CULL is not set).
    gpu_cull: bool,
    size: (u32, u32),
    /// The window is 0 x 0 (minimised): `size` keeps the last real size.
    minimised: bool,
    presentation: crate::present::Presentation,
    /// `SurfaceState::fg_allowed`.
    fg_allowed: bool,
    /// `SurfaceState::fg_rate`.
    fg_rate: crate::fg_count::FgRate,
    settings: RenderSettings,
    msaa_supported: Vec<u32>,
    blend_exact_supported: bool,
    /// The surface can be read back (captures).
    can_capture: bool,
    output_format: wgpu::TextureFormat,
    /// Texture animation clock (tex_anim.rs), shared with the backend.
    anim_clock: crate::tex_anim::AnimClock,
    /// Inverse view-projection of the last frame built (cursor rays).
    last_inv_vp: Mat4,
    last_view: Mat4,
    /// Pixel to read the depth of in the next frame, and the last answer.
    hover_request: Option<(u32, u32)>,
    /// The pixel last asked.
    hover_asked: Option<(u32, u32)>,
    hover_latest: Option<Vec3>,
    /// The camera and the far terrain last drawn (`past_real_terrain`).
    far_pick: Option<(Vec3, crate::far_terrain::FarFrame)>,
    /// Clicks whose depth leaves with the next frame, the answers that
    /// came back, and the ticket of the next click.
    pick_requests: Vec<crate::pick::ClickRequest>,
    pick_answers: Vec<crate::pick::ClickAnswer>,
    pick_ticket: u64,
    /// The same for the faces drawn under a pixel (`request_drawn`).
    drawn_requests: Vec<crate::drawn_pick::DrawnRequest>,
    /// Those already handed over and given up since: told to the render
    /// thread with the next frame.
    drawn_forgotten: Vec<u64>,
    drawn_answers: Vec<crate::drawn_pick::DrawnAnswer>,
    /// The poser's part pick read back last (`take_part_pick`).
    part_pick: Option<(u32, [u32; 2])>,
    /// Frames handed over.
    frames: u64,
    /// The renderer's side of the last frame result, and whether it came
    /// since the last `render` returned.
    last_stats: RenderStats,
    /// When unused targets were returned and when growth may resume.
    /// The latter is also the cutoff for the tickets that can try early.
    released_for_uploads: Option<(Instant, Instant)>,
    /// Last measured order, across calls with multiple completed frames.
    last_blend: BlendDraw,
    /// The GPU times the frames applied brought since the last call
    /// returned: two may be applied in one call (a photo's), and none is
    /// lost nor given twice.
    gpu_new: crate::gpu_times::GpuSums,
    gpu_outside: Option<crate::gpu_outside::GpuOutside>,
    /// Frame results come back since the start.
    returned: u64,
    /// `RenderStats::probe_slots` of the last frame that said (0: none yet).
    probe_slots_seen: u32,
    /// `RenderStats::probe_set` of that frame.
    probe_set_seen: u32,
    /// First sky face skipped before the packet could be sent.
    pending_sky_start: bool,
    fresh: bool,
    /// Frame pacing (pacing.rs, on unless AURORA_FRAME_PACING=0): what the
    /// GPU has finished, as the backend tells it; the last wait.
    gpu_frames: Arc<crate::pacing::GpuFrames<wgpu::SubmissionIndex>>,
    gpu_waited: Duration,
    /// AURORA_PROFILE: the video memory work of the last frames handed over
    /// (index, work, journal bytes), for the line of a long GPU wait.
    recent_work: std::collections::VecDeque<(u64, crate::types::MemoryWork, u64)>,
    /// Lines of long GPU waits written: since when, how many.
    wait_lines: (Instant, u32),
    /// DLSS frame generation on sl-ngx's presenter (Linux): the last frame
    /// handed over for the window (no output, no capture), whose taking by
    /// the presenter the next frame's input waits for (`reflex_sleep`),
    /// and that wait.
    #[cfg_attr(not(all(feature = "dlss", target_os = "linux")), allow(dead_code, reason = "Linux's DLSS only"))]
    window_frame: Option<u64>,
    present_paced: Duration,
    /// When the frame being built began reading its input.
    input_at: Option<Instant>,
    /// The same for the pacing's gate (`input_at` leaves with the packet),
    /// and the gate: whether the GPU alone sets the pace (pacing.rs).
    frame_began: Option<Instant>,
    pace_gate: crate::pacing::Gate,
    /// When the frame handed over last read its input.
    handed_input: Option<Instant>,
    /// The bound of the wait for the GPU after the frame handed over last
    /// (pacing.rs, `Gate::period_cap`); the render thread has it from
    /// `GpuFrames::bound`.
    pace_until: Option<Instant>,
    /// When the frame before read its input: the frames' pace for the gate
    /// while they do not wait for the GPU.
    last_input: Option<Instant>,
    /// The last `wait_for_gpu`, between that input and the next, waited
    /// (the gate on).
    paced: bool,
    /// The main and the render threads' times of the frame handed over last,
    /// and the GPU's, then the same with the frame's length (ms): `spare_time`.
    worked: Option<[Option<f32>; 3]>,
    last_frame: Option<(f32, [Option<f32>; 3])>,
    spare: Vec<Spent>,
    failed: bool,
    /// The render thread has held a frame past [`STALL_AFTER`]: frames are
    /// not built until it is free again (see `render`).
    stalled: bool,
    /// The interface's texture changes of the frames not built meanwhile:
    /// they leave with the next one (a lost font atlas update would leave
    /// glyphs missing for the rest of the session).
    held_textures: HeldTextures,
    /// The instance the device comes from: the surfaces of the interface's
    /// windows outside the viewer's are made from it (outside.rs).
    instance: wgpu::Instance,
    /// Windows outside opened and closed, and their frames, since the last
    /// frame handed over; they leave with the next one.
    outside: crate::outside::Packet,
    /// What the render thread answered about them, until the caller takes it.
    outside_events: Vec<crate::OutsideEvent>,
    /// Set to request a copy of the next presented frame.
    pub capture_request: bool,
    /// Capture the 3D view without the interface (next frame) into `captured`.
    pub capture_scene: bool,
    /// Last captured frame (width, height, RGBA8).
    pub captured: Option<(u32, u32, Vec<u8>)>,
    /// `order_pending` of the frame `captured` shows: `last_stats` may be a
    /// later frame's when the picture came late (`CAPTURE_WAIT`).
    captured_order_pending: bool,
    /// Its `second_view_preparing`, likewise.
    captured_second_preparing: bool,
    /// A frame of a film for the next frame (film_readback.rs): not waited
    /// for, its pixels come in `films` with a later frame. A photo asked
    /// meanwhile goes first.
    pub film_request: Option<crate::FilmRequest>,
    /// The film frames read back, in the order they were asked: the
    /// caller takes them.
    pub films: Vec<crate::FilmFrame>,
    /// Film frames sent and answered, for `films_in_flight`.
    films_sent: u64,
    films_answered: u64,
    /// A photo for the next frame: it is drawn offscreen at its own size
    /// (see `frame_size`), waited for, and its image put in `snapshot`. A
    /// face of a 360° capture (`SnapshotSpec::cube`) is not waited for: it is
    /// taken out of this slot when the frame carrying it is sent, and stays
    /// on the GPU.
    pub snapshot_request: Option<crate::SnapshotSpec>,
    /// The answer to the last photo: its image (width, height, RGBA8), or
    /// None when it could not be drawn.
    pub snapshot: Option<Option<(u32, u32, Vec<u8>)>>,
    /// The panorama to project from the six faces the cube holds, with the
    /// next frame (equirect.rs); it comes in `equirect` a few frames later.
    pub equirect_request: Option<Box<crate::EquirectJob>>,
    /// The answer to the last panorama asked (width, height, RGBA8), or
    /// None when it could not be made.
    pub equirect: Option<crate::EquirectAnswer>,
    /// The photo asked left with a frame the GPU had not finished within
    /// `CAPTURE_WAIT`: its answer comes with a later frame, which does not
    /// draw it again (a second answer would be taken for the next part).
    snapshot_sent: bool,
    /// That photo was given up (`drop_snapshot`): its answer is not kept.
    snapshot_dropped: bool,
    /// Count the luminance histogram of the next frame shown at that
    /// exposure (asked each frame the photo viewfinder shows it).
    pub histogram_request: Option<f32>,
    /// The last histogram counted, from black to white.
    pub histogram: Option<Box<[u32; crate::HISTOGRAM_BINS]>>,
    /// A small picture of the next frame's 3D view without the interface,
    /// tagged by the caller; it comes in `thumbnails` a few frames later
    /// (thumbnail.rs), or never when it could not be made.
    pub thumbnail_request: Option<u64>,
    /// The small pictures made, until the caller takes them.
    pub thumbnails: Vec<crate::Thumbnail>,
    /// The sea grid's shore maps made (`DrawLists::water_shore`), until the
    /// caller takes them.
    pub shore_maps: Vec<crate::water_shore::ShoreMap>,
    /// Slots whose texture writes the render thread could not make, until
    /// the caller takes them (`take_lost_textures`).
    lost_textures: Vec<u32>,
    /// The second camera's view to draw after the next frame
    /// (second_view.rs); asked again every frame the window is open.
    pub second_view: Option<crate::second_view::SecondViewJob>,
    /// The window's present gate, for the next frame to take
    /// ([`Renderer::set_present_gate`]).
    present_gate: Option<Box<dyn crate::present_gate::PresentGate>>,
    /// Set by the device-lost callback (device_lost.rs).
    lost: DeviceLost,
    /// Reads the driver's fault report at a loss; `lost` holds it weakly.
    _fault_report: std::sync::Arc<crate::gpu_diagnostics::Recorder>,
    /// AURORA_DEMO_GPU_LOST: the frame the device is taken as lost at.
    demo_lost: Option<u64>,
    /// AURORA_DEMO_GPU_HANG: the frame a real GPU hang is submitted at, and
    /// the queue it goes on, let go once it is submitted.
    demo_hang: Option<(u64, wgpu::Queue)>,
}

impl Renderer {
    /// Create the renderer on the native graphics backend for the given window, on
    /// the GPU `gpu` asks for (`adapter_choice::Wanted`: empty for the
    /// automatic choice).
    ///
    /// The surface is made from the window's raw handles and does not keep
    /// the window alive: after a device loss the surface is abandoned, never
    /// dropped (`Backend::drop`), and an `Arc` of the window inside it kept
    /// the old window open behind a new one. The renderer's host keeps
    /// `window` instead, dropped after the backend, or kept by a render
    /// thread left behind in the driver (`render_thread::KeepAlive`).
    ///
    /// `xr`: open the GPU device through the VR runtime (OpenXR), which VR
    /// needs from the start. Off, the runtime is never loaded: some load a
    /// driver of their own that crashes the start on PCs that never use VR
    /// (#2309: SteamVR's `vrclient` into AMD's `amdlvr64`). VR then asks
    /// for a restart (`VrState::Unavailable`).
    ///
    /// The device is opened with ray queries where the graphics card has
    /// them, whatever the settings ask (`GpuInfo::ray_tracing`): ray
    /// tracing turned on later needs no other device.
    ///
    /// `start`: the settings of the first frames, asked once the card is
    /// known. The scene's pipelines are compiled for them, once;
    /// `apply_settings` applies the rest of them, or others.
    pub fn new<W>(
        window: Arc<W>,
        width: u32,
        height: u32,
        presentation: crate::present::Presentation,
        gpu: &str,
        xr: bool,
        start: impl FnOnce(&GpuInfo) -> RenderSettings,
    ) -> Result<Renderer, RenderError>
    where
        W: wgpu::rwh::HasWindowHandle + wgpu::rwh::HasDisplayHandle + Send + Sync + 'static,
    {
        crate::start_progress::enter(crate::start_progress::Phase::GpuDevice);
        let desc = || {
            let mut desc = wgpu::InstanceDescriptor::new_without_display_handle();
            desc.backends = crate::BACKENDS;
            desc.flags = gpu_instance_flags(std::env::var_os("AURORA_GPU_VALIDATION").as_deref());
            desc
        };
        // the card opened through the VR runtime, watched by the viewer
        // (`start_progress::VrStep`): over once the device is open and the
        // runtime's eye size read, or as soon as the start goes on without
        // the runtime
        #[cfg(any(target_os = "linux", target_os = "windows", target_os = "macos"))]
        let mut vr_step = xr.then(crate::start_progress::VrStep::begin);
        #[cfg(any(target_os = "linux", target_os = "windows", target_os = "macos"))]
        #[allow(unused_mut)] // reassigned only by the Windows AMD-layer fallback below
        let mut xr_graphics = {
            let demo_xr = std::env::var_os("AURORA_DEMO_XR_DEVICE").is_some() || std::env::var_os("AURORA_DEMO_XR_WORLD").is_some();
            if !xr && !demo_xr {
                log::info!("OpenXR not opened at start: VR is not set up at startup");
                None
            } else {
                match crate::xr_device::Graphics::new(desc().flags) {
                    Ok(graphics) => Some(graphics),
                    Err(e) => {
                        log::info!("OpenXR initialization unavailable: {e}");
                        if demo_xr {
                            return Err(RenderError::Device(e.to_string()));
                        }
                        vr_step = None;
                        None
                    }
                }
            }
        };
        #[cfg(any(target_os = "linux", target_os = "windows", target_os = "macos"))]
        #[allow(unused_mut)] // reassigned only by the Windows enumeration retries below
        let mut instance = xr_graphics.as_ref().map_or_else(
            || crate::dlss::instance(&desc()).unwrap_or_else(|| wgpu::Instance::new(desc())),
            |g| g.instance.clone(),
        );
        #[cfg(not(any(target_os = "linux", target_os = "windows", target_os = "macos")))]
        let _ = xr; // no VR on the other systems
        #[cfg(not(any(target_os = "linux", target_os = "windows", target_os = "macos")))]
        #[allow(unused_mut)] // reassigned only by the Windows enumeration retries below
        let mut instance = wgpu::Instance::new(desc());
        // ---- the GPU: every adapter listed, then tried in our order
        // (adapter_choice.rs), the next one if one fails to open
        let mut adapters = pollster::block_on(instance.enumerate_adapters(crate::BACKENDS));
        // Vulkan showed the cards only once Dozen was let back in: no driver
        // of the card's maker at this start (the start's message says so,
        // #6148)
        #[allow(unused_mut)] // set only by the Windows retries below
        let mut dozen_only = false;
        // Some AMD switchable-graphics layer versions return VK_INCOMPLETE
        // from physical-device enumeration on hybrid laptops. Preserve the
        // normal path, but try a fresh plain instance without the layer before
        // allowing Dozen back in. These lines do not start with "GPU: ":
        // the crash report takes the first such line for the card of the
        // session and its notice (crash/summary.rs, gpu_in, gpu_notice_in).
        #[cfg(windows)]
        if adapters.is_empty() {
            let keep = std::env::var("AURORA_VULKAN_LAYERS").ok();
            let amd_allowed = crate::vulkan_layers::amd_retry_allowed(
                keep.as_deref(),
                std::env::var_os(crate::vulkan_layers::AMD_SWITCHABLE_DISABLE_VARIABLE).is_some(),
            );
            let retries = crate::vulkan_layers::retry_plan(true, amd_allowed, crate::vulkan_drivers::was_disabled());
            for retry in retries {
                if !adapters.is_empty() {
                    break;
                }
                log::warn!(
                    "Vulkan raw physical-device count before {retry:?}: {}",
                    crate::vulkan_layers::physical_device_count_probe()
                );
                match retry {
                    crate::vulkan_layers::EnumerationRetry::AmdSwitchableOff => {
                        if !crate::vulkan_layers::disable_amd_switchable_for_retry(true) {
                            continue;
                        }
                        log::info!(
                            "Vulkan loader environment after AMD-layer override: {}",
                            crate::vulkan_layers::loader_environment().join(", ")
                        );
                        log::warn!(
                            "Vulkan listed no graphics card; trying again without {}",
                            crate::vulkan_layers::AMD_SWITCHABLE_LAYER
                        );
                    }
                    crate::vulkan_layers::EnumerationRetry::DozenIn => {
                        if !crate::vulkan_drivers::allow_again() {
                            continue;
                        }
                        log::info!(
                            "Vulkan loader environment after Dozen override: {}",
                            crate::vulkan_layers::loader_environment().join(", ")
                        );
                        log::warn!("GPU: no Vulkan adapter without Dozen (Vulkan on Direct3D 12): trying again with it");
                    }
                }
                // Every retry uses a plain instance. OpenXR owns an instance
                // and cannot later open an adapter from a different one.
                drop(instance);
                xr_graphics = None;
                vr_step = None;
                instance = wgpu::Instance::new(desc());
                // a device from the plain instance has no DLSS extensions
                crate::dlss::forget_instance();
                adapters = pollster::block_on(instance.enumerate_adapters(crate::BACKENDS));
                if adapters.is_empty() {
                    log::warn!(
                        "Vulkan raw physical-device count after {retry:?}: {}",
                        crate::vulkan_layers::physical_device_count_probe()
                    );
                } else if retry == crate::vulkan_layers::EnumerationRetry::AmdSwitchableOff {
                    log::warn!(
                        "Vulkan adapter enumeration recovered without AMD's switchable graphics layer; updating the AMD driver from amd.com may prevent this issue"
                    );
                } else {
                    log::info!("Vulkan adapter enumeration recovered after allowing Dozen");
                    dozen_only = true;
                }
            }
        }
        if adapters.is_empty() {
            #[cfg(windows)]
            log::error!(
                "Vulkan lists no graphics card after all retries; AMD switchable layer disabled={}; raw physical-device count: {}",
                std::env::var_os(crate::vulkan_layers::AMD_SWITCHABLE_DISABLE_VARIABLE).is_some(),
                crate::vulkan_layers::physical_device_count_probe()
            );
            // The raw count above says whether the call failed or found none
            return Err(RenderError::no_card_listed());
        }
        // SAFETY: `window` goes to the host with the backend that owns the
        // surface and drops after it (`Host`'s field order and join), or
        // stays with a render thread left behind; an abandoned surface is
        // never used again once its device is lost.
        let surface = unsafe {
            let target =
                wgpu::SurfaceTargetUnsafe::from_display_and_window(&*window, &*window).map_err(|e| RenderError::Surface(e.to_string()))?;
            instance.create_surface_unsafe(target)
        }
        .map_err(|e| RenderError::Surface(e.to_string()))?;
        let memories: Vec<(Option<u64>, Option<u64>)> = adapters
            .iter()
            .map(|adapter| crate::vram::heap_sizes_mb(adapter).unwrap_or((detect_vram_mb(adapter), None)))
            .collect();
        let candidates: Vec<crate::adapter_choice::Candidate> = adapters
            .iter()
            .map(|a| {
                let info = a.get_info();
                crate::adapter_choice::Candidate {
                    name: info.name,
                    kind: crate::adapter_choice::Kind::from_wgpu(info.device_type),
                    // Keep adapter selection's existing device-local size
                    // preference unchanged; shared RAM is reported separately.
                    vram_mb: detect_vram_mb(a),
                    surface: a.is_surface_supported(&surface),
                }
            })
            .collect();
        for (i, c) in candidates.iter().enumerate() {
            log::info!(
                "GPU adapter {i}: {} ({}, {}, {})",
                c.name,
                c.kind.label(),
                gpu_memory_label(
                    memories[i].0,
                    memories[i].1,
                    c.kind == crate::adapter_choice::Kind::Integrated,
                    c.vram_mb,
                ),
                if c.surface { "can present" } else { "cannot present to the window" }
            );
        }
        let notice = if cfg!(target_os = "macos") {
            None
        } else {
            // (the loader asked only on Windows, where Optimus is)
            crate::adapter_choice::hint(&candidates, || {
                cfg!(windows) && crate::vulkan_layers::installed(crate::adapter_choice::OPTIMUS_LAYER)
            })
        };
        if let Some(n) = notice {
            log::warn!("GPU: {}", n.log_line());
        }
        let wanted = crate::adapter_choice::Wanted::parse(gpu);
        let plan = crate::adapter_choice::plan(&candidates, &wanted);
        if let Some(w) = plan.reason.warning(gpu.trim()) {
            log::warn!("{w}");
        }
        let mut opened = None;
        let mut failed: Vec<(usize, String)> = Vec::new();
        let mut failure = RenderError::NoAdapter("no native GPU adapter can present to the window".into());
        for (n, &i) in plan.order.iter().enumerate() {
            #[cfg(any(target_os = "linux", target_os = "windows", target_os = "macos"))]
            let opened_device = open_device(&adapters[i], xr_graphics.as_ref());
            #[cfg(not(any(target_os = "linux", target_os = "windows", target_os = "macos")))]
            let opened_device = open_device(&adapters[i]);
            match opened_device {
                Ok(o) => {
                    let why = match (n, plan.reason) {
                        (0, crate::adapter_choice::Reason::Wanted) => "the one asked for (AURORA_GPU or Preferences › Graphics)",
                        (0, _) => "automatic: discrete before integrated, then the most video memory",
                        _ => "the ones before it failed to open",
                    };
                    log::info!("GPU adapter {i} chosen: {why}");
                    opened = Some((i, o));
                    break;
                }
                Err(e) => {
                    log::warn!("GPU adapter {i} ({}) could not be opened: {e}", candidates[i].name);
                    failed.push((i, e.to_string()));
                    failure = e;
                }
            }
        }
        // no card opened: the first one tried that lacks a feature Aurora
        // needs, for the start's message (#6148), else the last error
        let Some((index, o)) = opened else {
            return Err(match crate::adapter_choice::lacking(&candidates, &failed, dozen_only) {
                Some((gpu, lack, driver)) => RenderError::Lacks { gpu, lack, driver },
                None => failure,
            });
        };
        let software = crate::adapter_choice::software(&candidates, &plan, index, &failed, gpu);
        if let Some(s) = &software {
            // a warning, so the crash report's GPU row skips it and its
            // notice row finds it (aurora-viewer's crash/summary.rs)
            log::warn!("GPU: {}", s.log_line());
        }
        let adapter = adapters.swap_remove(index);
        let (dedicated_mb, shared_mb) = memories[index];
        let vram_mb = candidates[index].vram_mb;
        let ainfo = adapter.get_info();
        log::info!(
            "GPU: {} ({:?}, driver {} {}, memory {})",
            ainfo.name,
            ainfo.backend,
            ainfo.driver,
            ainfo.driver_info,
            gpu_memory_label(
                dedicated_mb,
                shared_mb,
                ainfo.device_type == wgpu::DeviceType::IntegratedGpu,
                vram_mb,
            )
        );
        let OpenedDevice {
            device,
            queue,
            alim,
            bindless,
            timestamps,
            adapter_specific,
            max_textures,
            ray_tracing,
            fault_report,
        } = o;
        // the runtime's own eye size, its last call of the VR step; the
        // renderer's setup after it is not the runtime's
        #[cfg(any(target_os = "linux", target_os = "windows", target_os = "macos"))]
        let xr_resolution = xr_graphics.as_ref().and_then(|g| {
            let (runtime, system) = g.binding();
            crate::xr_frame::default_resolution(&runtime, system, device.limits().max_texture_dimension_2d)
        });
        #[cfg(any(target_os = "linux", target_os = "windows", target_os = "macos"))]
        drop(vr_step);
        let adapters: Vec<String> = candidates.into_iter().filter(|c| c.surface).map(|c| c.name).collect();
        // The same error every frame (a write into a buffer that could not
        // be made) wrote millions of lines a minute: once, then a count.
        let throttle = std::sync::Mutex::new(crate::gpu_alloc::LogThrottle::new(std::time::Duration::from_secs(10)));
        device.on_uncaptured_error(Arc::new(move |e: wgpu::Error| {
            let text = error_text(&e);
            // (a submit rejected is no news of the GPU's work, device_lost.rs)
            crate::device_lost::note_gpu_error();
            // (a frame rejected for a ray-tracing level never built: the
            // levels are made again, rt_levels.rs)
            crate::rt_levels::note_gpu_error(&text);
            // (a frame rejected for a folded pipeline: the generic ones
            // draw from the next, pipeline_fold.rs)
            crate::renderer::note_fold_gpu_error(&text);
            if matches!(e, wgpu::Error::OutOfMemory { .. }) {
                crate::gpu_alloc::note_full();
            }
            let line = throttle
                .lock()
                .ok()
                .and_then(|mut t| t.note(&format!("wgpu error: {text}"), std::time::Instant::now()));
            if let Some(line) = line {
                log::error!("{line}");
            }
        }));
        // A driver reset (TDR), a removed card or another program taking the
        // GPU: said in the log, where the crash report finds it, and nothing
        // waits on the device any more (device_lost.rs). `Destroyed` is the
        // device's own end at shutdown.
        let lost = DeviceLost::for_new_renderer().with_fault_report(&fault_report);
        // AURORA_GPU_START_FAIL=lost: as if the driver lost the device now
        if std::env::var("AURORA_GPU_START_FAIL").is_ok_and(|mode| mode == "lost") {
            log::error!("GPU device lost (Unknown): AURORA_GPU_START_FAIL");
            lost.set_by("start");
        }
        let on_lost = lost.clone();
        device.set_device_lost_callback(move |reason, message| match reason {
            wgpu::DeviceLostReason::Destroyed => log::info!("GPU device released: {message}"),
            _ => {
                on_lost.note_reason(reason, &message);
                on_lost.set_by("callback");
                // hang or fault, for the crash report (device_lost.rs): read
                // before the log writes, since a submit another thread makes
                // after the loss still adds its submission to the record
                let work = on_lost.work_at_loss();
                // a replaced renderer's device lost late leaves the running
                // renderer's cache in use
                if on_lost.is_current() {
                    crate::pipeline_cache::device_lost();
                }
                log::error!("GPU device lost ({reason:?}): {message}");
                log::error!("GPU work at the loss: {work}");
            }
        });
        let info = GpuInfo {
            name: ainfo.name.clone(),
            backend: format!("{:?}", ainfo.backend),
            driver: format!("{} {}", ainfo.driver, ainfo.driver_info),
            bindless,
            timestamps,
            max_textures,
            vram_mb,
            dedicated_mb,
            shared_mb,
            integrated: ainfo.device_type == wgpu::DeviceType::IntegratedGpu,
            vendor_id: ainfo.vendor,
            max_texture_size: alim.max_texture_dimension_2d,
            adapters,
            notice,
            software,
            vulkan: vulkan_limits(&adapter),
            ray_tracing,
            // (of this device: one opened before it for DLSS says nothing of
            // a VR headset's opened without the DLSS extensions)
            dlss: crate::dlss::support_on(&device),
            dlss_folder: crate::dlss::folder_named(),
            metalfx: crate::metalfx::support_on(&device),
            metalfx_fg: crate::metalfx_fg::support_on(&device),
            direct_present: crate::present::direct_offered(ainfo.vendor),
        };

        // ---- the scene's stores; what they write at creation is replayed
        // with the first frame
        let mut writes = GpuWrites::default();
        // (as many textures as the table has slots; `max_textures` bounds
        // the pages they are grouped in)
        let slots = crate::textures::slot_capacity(std::env::var("AURORA_TEXTURE_SLOTS").ok().as_deref());
        let mut textures = TextureTable::new_with_integrated(&device, &mut writes, slots, max_textures, 8, info.integrated);
        // (an integrated card takes its textures from the memory of the PC)
        if info.small_discrete() {
            textures.start_small();
        }
        let mut geometry = GeometryArena::open(&device);
        let records = RecordStore::new(&device);
        let cull = CullTables::new(&device);
        let palette_buffer = Self::make_palette_buffer(&device, 64 * 160);
        let prev_palette_buffer = device.create_buffer(&Self::prev_palette_desc(64 * 160));
        let skin_bind_buffer = Self::make_skin_bind_buffer(&device, 256);
        // staging memory of the streamed uploads, created once here: in the
        // memory of the PC, or in chunks, fewer of them where the CPU can map
        // little video memory (no Resizable BAR), which the large pool would
        // fill alone (#2171)
        let mappable_mb = crate::vram::mappable_mb(&adapter);
        let pool_size =
            crate::upload::PoolSize::choose_for(info.integrated, crate::vram::unified_memory(&adapter), info.vram_mb, mappable_mb);
        let mut uploads = UploadQueue::for_device(&device, pool_size);
        log::info!(
            "staging pool: {} MB in {}, largest region {} MB (mappable video memory: {})",
            uploads.pool().bytes() >> 20,
            uploads.pool().place(),
            uploads.pool().largest_region_bytes() >> 20,
            mappable_mb.map_or_else(|| "none".to_owned(), |mb| format!("{mb} MB"))
        );
        let gpu_cull = GpuCull::supported(&device);
        let prepare_skin = gpu_cull && crate::renderer::skin_slots_supported(&ainfo, &device);
        geometry.skin_slots.source = uploads.configure_skin_slots(crate::SkinSlotWeights::configure(prepare_skin));
        log::info!(
            "draw lists: {}",
            if gpu_cull {
                "culled on the GPU (multi_draw_indexed_indirect_count)"
            } else {
                "built on the CPU (no MULTI_DRAW_INDIRECT_COUNT, or AURORA_CPU_CULL)"
            }
        );
        let anim_clock = crate::tex_anim::AnimClock::new(Instant::now());
        let video_memory = crate::vram::VideoMemoryProbe::new(adapter.clone(), &device);
        let pacing = std::env::var("AURORA_FRAME_PACING").ok();
        let gpu_frames = Arc::new(crate::pacing::GpuFrames::new(crate::pacing::wanted(pacing.as_deref())));
        let pace_gate = crate::pacing::Gate::new(crate::pacing::always(pacing.as_deref()));
        #[cfg(any(target_os = "linux", target_os = "windows", target_os = "macos"))]
        let vr = Arc::new(crate::vr_control::Control::new(xr_graphics.is_some()));
        #[cfg(not(any(target_os = "linux", target_os = "windows", target_os = "macos")))]
        let vr = Arc::new(crate::vr_control::Control::new(false));
        #[cfg(any(target_os = "linux", target_os = "windows", target_os = "macos"))]
        if xr_graphics.is_some() {
            vr.set_default_resolution(xr_resolution);
        }
        // the compiled pipelines of the earlier starts (pipeline_cache.rs),
        // before the first one is made
        crate::pipeline_cache::open(&device, &ainfo);
        crate::start_progress::enter(crate::start_progress::Phase::Pipelines);
        // AURORA_DEMO_GPU_HANG: a real hang needs the queue on this thread
        // (one of the list for each renderer of the run, as `demo_lost`)
        let demo_renderer = crate::device_lost::DEMO_RENDERERS.load(std::sync::atomic::Ordering::Relaxed);
        let demo_hang = crate::device_lost::demo_frame_of(
            std::env::var_os("AURORA_DEMO").is_some(),
            std::env::var("AURORA_DEMO_GPU_HANG").ok().as_deref(),
            demo_renderer,
        )
        .map(|frame| (frame, queue.clone()));
        // The reserved slots are allocated in order. A failed allocation
        // returns its slot for reuse. Only the last one (MATTE, after the
        // terrain ramp) proves the table was complete before any replay.
        let missing_defaults = textures.size_of(crate::textures::MATTE) != Some((1, 1));
        let backend = Backend::new(BackendInit {
            vr: vr.clone(),
            lost_fixed_alpha: Arc::new(missing_defaults.into()),
            gpu_frames: gpu_frames.clone(),
            small_mappable: mappable_mb.is_some_and(|mb| mb < crate::vram::SMALL_MAPPABLE_MB),
            thin_budget: info.small_discrete().then(|| video_memory.ahead_budget(info.vram_mb.unwrap_or(0))),
            device: device.clone(),
            queue,
            surface: Some(Arc::new(surface)),
            surface_caps: None,
            window: crate::present::WindowHandles::wayland(&instance, &*window),
            external: false,
            output_format: None,
            #[cfg(any(target_os = "linux", target_os = "windows", target_os = "macos"))]
            xr: xr_graphics.as_ref().map(|g| g.binding()),
            adapter,
            width,
            height,
            presentation,
            timestamps,
            adapter_specific,
            gpu_cull,
            tex_layout: textures.layout.clone(),
            tex_layout_entries: textures.layout_entries.clone(),
            instance_flags: desc().flags,
            start: start(&info),
            scene: Some(scene_gpu(
                &records,
                &cull,
                &textures,
                &geometry,
                &palette_buffer,
                &prev_palette_buffer,
                &skin_bind_buffer,
                AvatarMarks::DRY,
                0,
            )),
            anim_clock,
            lost: lost.clone(),
        })?;
        // counted once made: a recovery's start that failed is tried again
        crate::device_lost::DEMO_RENDERERS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let msaa_supported = backend.msaa_supported().to_vec();
        let blend_exact_supported = backend.blend_exact_supported();
        let can_capture = backend.can_capture();
        let output_format = backend.output_format();
        let host = Host::new(
            backend,
            window,
            thread_wanted(std::env::var("AURORA_RENDER_THREAD").ok().as_deref()),
        );
        log::info!(
            "renderer: {}",
            if host.threaded() {
                "frames drawn by the render thread"
            } else {
                "frames drawn on the main thread (AURORA_RENDER_THREAD=0)"
            }
        );
        crate::start_progress::enter(crate::start_progress::Phase::Ready);
        crate::pipeline_cache::log_start();
        Ok(Renderer {
            host,
            exit_device: ExitDevice {
                device: device.clone(),
                at_exit: false,
            },
            vr,
            #[cfg(any(target_os = "linux", target_os = "windows", target_os = "macos"))]
            _xr_graphics: xr_graphics,
            device,
            info,
            geometry,
            cancelled_meshes: Vec::new(),
            uploads,
            records,
            textures,
            video_memory,
            palette_backoff: Default::default(),
            previous_backoff: Default::default(),
            history_short: false,
            palettes_short: false,
            binds_short: false,
            skin_bind_backoff: Default::default(),
            cull,
            writes,
            palette_buffer,
            prev_palette_buffer,
            motion_cut: false,
            exposure_cut: false,
            rt_sooner: false,
            ray_tracing_held: false,
            world_shift: [0.0; 2],
            rt_rebased: false,
            rt_gathered: false,
            rt_made: 0,
            rt_followed: 0,
            still_lost: 0,
            still_casters: Vec::new(),
            palettes_uploaded: 0,
            rt_palettes: Vec::new(),
            avatar_weather: AvatarWeather::default(),
            rt_written: Vec::new(),
            rt_poses: Default::default(),
            rt_waiting: (0, 0.0),
            vertices_uploaded: 0,
            geometry_uploaded: 0,
            skin_bind_buffer,
            bind_generation: 0,
            gpu_cull,
            size: (width.max(1), height.max(1)),
            minimised: width == 0 || height == 0,
            presentation,
            fg_allowed: true,
            fg_rate: Default::default(),
            settings: RenderSettings::default(),
            msaa_supported,
            blend_exact_supported,
            can_capture,
            output_format,
            anim_clock,
            last_inv_vp: Mat4::IDENTITY,
            last_view: Mat4::IDENTITY,
            hover_request: None,
            hover_asked: None,
            hover_latest: None,
            far_pick: None,
            pick_requests: Vec::new(),
            pick_answers: Vec::new(),
            pick_ticket: 0,
            drawn_requests: Vec::new(),
            drawn_forgotten: Vec::new(),
            drawn_answers: Vec::new(),
            part_pick: None,
            frames: 0,
            last_stats: RenderStats::default(),
            released_for_uploads: None,
            last_blend: BlendDraw::Unmeasured,
            gpu_new: Default::default(),
            gpu_outside: None,
            returned: 0,
            probe_slots_seen: 0,
            probe_set_seen: 0,
            pending_sky_start: false,
            fresh: false,
            gpu_frames,
            gpu_waited: Duration::ZERO,
            recent_work: std::collections::VecDeque::with_capacity(4),
            wait_lines: (Instant::now(), 0),
            window_frame: None,
            present_paced: Duration::ZERO,
            input_at: None,
            frame_began: None,
            pace_gate,
            handed_input: None,
            pace_until: None,
            last_input: None,
            worked: None,
            last_frame: None,
            paced: false,
            spare: Vec::new(),
            failed: false,
            stalled: false,
            held_textures: HeldTextures::default(),
            instance,
            outside: Default::default(),
            outside_events: Vec::new(),
            capture_request: false,
            capture_scene: false,
            captured: None,
            captured_order_pending: false,
            captured_second_preparing: false,
            film_request: None,
            films: Vec::new(),
            films_sent: 0,
            films_answered: 0,
            snapshot_request: None,
            snapshot: None,
            equirect_request: None,
            equirect: None,
            snapshot_sent: false,
            snapshot_dropped: false,
            histogram_request: None,
            histogram: None,
            thumbnail_request: None,
            thumbnails: Vec::new(),
            shore_maps: Vec::new(),
            lost_textures: Vec::new(),
            second_view: None,
            present_gate: None,
            lost,
            _fault_report: fault_report,
            // one of the list for each renderer of the run (a recovery's
            // counts its frames from 0 again)
            demo_lost: crate::device_lost::demo_frame_of(
                std::env::var_os("AURORA_DEMO").is_some(),
                std::env::var("AURORA_DEMO_GPU_LOST").ok().as_deref(),
                demo_renderer,
            ),
            demo_hang,
        })
    }

    /// The scene's buffers as they are now, for a frame packet.
    /// What changed among the casters that stand still since the last frame
    /// handed over, for the projectors' kept shadow maps and the sun's
    /// (held_projectors.rs, held_cascades.rs): where each one that came, went or moved was and
    /// is, and where each one whose faces or records changed stands.
    fn still_changes(&mut self) -> crate::held_projectors::StillChanges {
        use crate::gpu_cull::{NO_OBJECT, object_flags, stands_still, still_bounds};
        if !crate::held_projectors::enabled() && !crate::held_cascades::enabled() {
            return Default::default();
        }
        // (followed from the first frame on: what changed before is not known)
        let followed = self.cull.objects.watch_bounds(still_bounds) & self.records.watch_casters();
        let mut bounds = Vec::new();
        let told = self.cull.objects.take_bounds(&mut bounds, crate::held_projectors::MOST_CHANGES);
        let textures = &self.textures;
        self.records.mark_retextured(|texture| textures.revision_of(texture));
        self.still_casters.clear();
        self.records.take_casters(&mut self.still_casters);
        let mut changed = Vec::new();
        if !followed || !told || self.still_casters.len() > crate::held_projectors::MOST_CHANGES {
            self.still_lost += 1;
            bounds.clear();
        } else {
            let objects = &self.cull.objects;
            changed.extend(self.still_casters.iter().filter_map(|&id| {
                let o = objects.get(id as usize)?;
                (o.flags & object_flags::ACTIVE != 0 && stands_still(o, 0, NO_OBJECT)).then_some(o.sphere)
            }));
            bounds.extend(&changed);
        }
        if let Some(asked) = crate::held_cascades::asked() {
            self.tell_standing(&asked);
        }
        crate::held_projectors::StillChanges {
            lost: self.still_lost,
            bounds,
            changed,
        }
    }

    /// `AURORA_KEPT_SUN=check`: the casters that stand where a comparison
    /// found texels far off, as the tables have them now: those whose sphere
    /// is nearest the texels, and for each how far its sphere reaches, its
    /// part of the tile, its flags, what its faces are, whether a kept
    /// layer takes it, and how many of its faces the culling's rules
    /// (`gpu_cull::face_kept`) took into the layer in the frame of the
    /// comparison and in the frames that uncovered the texels, from what
    /// the culling was told then.
    fn tell_standing(&self, asked: &crate::held_cascades::Asked) {
        use crate::gpu_cull::{self, NO_OBJECT, object_flags, stands_still};
        let objects = self.cull.objects.entries();
        let faces = self.records.faces.entries();
        let k = asked.cascade;
        let mut there = Vec::new();
        let (mut touch, mut hold) = (0, 0);
        for (id, o) in objects.iter().enumerate() {
            if o.flags & object_flags::ACTIVE == 0 {
                continue;
            }
            let Some((rect, away)) = asked.part(o.sphere) else { continue };
            touch += u32::from(away == 0);
            hold += u32::from(asked.holds(&rect));
            if away <= 64 {
                // (first those as tall or as wide as the texels far off)
                let apart = rect
                    .height()
                    .abs_diff(asked.found.height())
                    .min(rect.width().abs_diff(asked.found.width()));
                there.push((away, apart, id, rect));
            }
        }
        there.sort_unstable_by_key(|t| (t.0, t.1));
        there.truncate(8);
        // (what stands still is where its own sphere says)
        let spheres: Vec<(Vec3, f32)> = objects
            .iter()
            .map(|o| (Vec3::new(o.sphere[0], o.sphere[1], o.sphere[2]), o.sphere[3]))
            .collect();
        let each: Vec<String> = there
            .iter()
            .map(|&(away, _, id, rect)| {
                let o = &objects[id];
                let own: Vec<usize> = (0..faces.len()).filter(|&i| faces[i].object == id as u32).collect();
                let bits = own
                    .iter()
                    .fold(0, |m, &i| m | faces[i].bits & !gpu_cull::FACE_FIRST | 1 << (8 + (faces[i].bits & gpu_cull::pass::BITS)));
                let (c, r) = spheres[id];
                let taken: Vec<String> = asked
                    .frames
                    .iter()
                    .map(|(before, told)| {
                        let Some(told) = told.as_deref() else {
                            return format!("{before} before: not kept");
                        };
                        // (the counts `GpuCull::prepare` gives a frame)
                        let mut told = *told;
                        (told.sizes[0], told.sizes[1]) = (faces.len() as u32, objects.len() as u32);
                        let told = &told;
                        let n = own
                            .iter()
                            .filter(|&&i| gpu_cull::face_kept(told, faces, objects, &spheres, i, 0) >> k & 1 != 0)
                            .count();
                        let yes = |on: bool| if on { "yes" } else { "no" };
                        format!(
                            "{before} before: {n} (kind {}, near {}, parts {}, tile {})",
                            yes(own.iter().any(|&i| gpu_cull::kept_kind(told, o, &faces[i]))),
                            yes(gpu_cull::kept_near(told, k, c, r)),
                            yes(gpu_cull::in_kept_rects(told, k, c, r)),
                            yes(gpu_cull::in_cascade(&Mat4::from_cols_array_2d(&told.cascades[k]), c, r)),
                        )
                    })
                    .collect();
                let (near, unsettled) = asked.takes(o.sphere);
                format!(
                    "object {id}, {away} texels away, r {:.2} m, x {}..{} y {}..{}, flags {:#x}, arrive {}, {} faces ({bits:#x}){}{}{}{}, faces taken: {}",
                    o.sphere[3],
                    rect.x0,
                    rect.x1,
                    rect.y0,
                    rect.y1,
                    o.flags,
                    o.arrive,
                    own.len(),
                    if stands_still(o, 0, NO_OBJECT) { ", still" } else { ", not still" },
                    if near { ", of the layer" } else { ", not of the layer" },
                    if unsettled { ", just changed" } else { "" },
                    if asked.holds(&rect) { ", holds them all" } else { "" },
                    taken.join(", "),
                )
            })
            .collect();
        log::info!(
            "kept sun check: cascade {k}: where texels are far off (x {}..{} y {}..{}), {touch} casters' spheres reach and {hold} hold them all; the nearest: {}",
            asked.found.x0,
            asked.found.x1,
            asked.found.y0,
            asked.found.y1,
            each.join("; "),
        );
    }

    fn scene_gpu(&self) -> SceneGpu {
        scene_gpu(
            &self.records,
            &self.cull,
            &self.textures,
            &self.geometry,
            &self.palette_buffer,
            if self.history_short {
                &self.palette_buffer
            } else {
                &self.prev_palette_buffer
            },
            &self.skin_bind_buffer,
            self.avatar_weather.marks(),
            self.bind_generation,
        )
    }

    fn make_skin_bind_buffer(device: &wgpu::Device, count: usize) -> wgpu::Buffer {
        device.create_buffer(&Self::skin_bind_desc(count))
    }

    /// A growing crowd can require a second buffer while the first
    /// is still in use. On small cards split each doubling above 16 MiB
    /// into four growth steps. This leaves room for more uploads without
    /// doubling a 16 MiB allocation for the first joint past its end.
    fn skin_bind_ceiling(count: usize, small: bool) -> u64 {
        let bytes = std::mem::size_of::<SkinBind>() as u64;
        let needed = (count as u64).saturating_mul(bytes);
        if !small || needed <= 16 << 20 {
            return u64::MAX;
        }
        let Some(next) = needed.checked_next_power_of_two() else {
            return u64::MAX;
        };
        needed.next_multiple_of(next / 8)
    }

    fn skin_bind_desc(count: usize) -> wgpu::BufferDescriptor<'static> {
        wgpu::BufferDescriptor {
            label: Some("skin binds"),
            size: (count.max(1) * std::mem::size_of::<SkinBind>()) as u64,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        }
    }

    /// Upload the skin bindings (inverse bind matrix + palette joint per
    /// mesh joint) referenced by `DrawRecord::flags[2]` of skinned records.
    /// Only the `dirty` entries of the list are written (a rigged mesh sets
    /// the range of its joints, at the end or in the place of a mesh gone),
    /// unless the buffer had to grow. The whole list sent again for every
    /// new rigged mesh was megabytes a frame while a crowd loads.
    /// Call even with no dirty ranges to retry a failed allocation.
    pub fn set_skin_binds(&mut self, binds: &[SkinBind], dirty: &[std::ops::Range<usize>]) {
        let size = std::mem::size_of::<SkinBind>();
        let bytes = std::mem::size_of_val(binds) as u64;
        self.binds_short = false;
        if bytes > self.skin_bind_buffer.size()
            && crate::gpu_alloc::grow_upload_buffer_to(
                &self.device,
                &mut self.skin_bind_buffer,
                &mut self.skin_bind_backoff,
                "skin binds",
                bytes,
                Self::skin_bind_ceiling(binds.len(), self.info.small_discrete()),
            )
        {
            self.bind_generation += 1;
            self.writes.write_buffer(&self.skin_bind_buffer, 0, bytemuck::cast_slice(binds));
            return;
        }
        // (what the buffer has no room for waits for its growth)
        let fits = self.skin_bind_buffer.size() as usize / size;
        self.binds_short = binds.len() > fits;
        for range in dirty {
            let dirty = skin_binds_range(range.clone(), binds.len().min(fits));
            if dirty.is_empty() {
                continue;
            }
            self.writes.write_buffer(
                &self.skin_bind_buffer,
                (dirty.start * size) as u64,
                bytemuck::cast_slice(&binds[dirty]),
            );
        }
    }

    fn make_palette_buffer(device: &wgpu::Device, matrices: usize) -> wgpu::Buffer {
        device.create_buffer(&Self::palette_desc(matrices))
    }

    fn palette_desc(matrices: usize) -> wgpu::BufferDescriptor<'static> {
        wgpu::BufferDescriptor {
            label: Some("joint palettes"),
            size: (matrices.max(1) * 64) as u64,
            // COPY_SRC: the previous palettes are copied from it
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        }
    }

    fn prev_palette_desc(matrices: usize) -> wgpu::BufferDescriptor<'static> {
        wgpu::BufferDescriptor {
            label: Some("previous joint palettes"),
            size: (matrices.max(1) * 64) as u64,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        }
    }

    /// The next frame has no motion: the scene moved as a whole (a new main
    /// region shifts every position), so last frame's matrices are not
    /// where this frame's things came from. The renderer takes the current
    /// ones as the previous ones before drawing it.
    pub fn cut_motion_history(&mut self) {
        self.motion_cut = true;
    }

    /// Every position moved by `by` (a border crossing: they are relative
    /// to the new region now). What the renderer keeps in world positions
    /// from frame to frame (the wetness and snow memory, the footprints'
    /// map) moves with them, so the crossing changes nothing on the ground:
    /// left where it was, the memory read 256 m off, and all of it was new
    /// to it (the snow and the wet ground started again, in a hard line).
    pub fn shift_world(&mut self, by: Vec3) {
        self.world_shift[0] += by.x;
        self.world_shift[1] += by.y;
    }

    /// The main region changed (a border crossing, a teleport): the scene
    /// writes every position again, relative to the new one, over the next
    /// frames. The ray-traced shadows then take a face's new place as an
    /// arrival and not as a move (rt_shadows.rs `StillTracker::rebase`).
    pub fn rebase_world(&mut self) {
        self.rt_rebased = true;
    }

    /// The skeletons whose ray-traced level had to be built again last
    /// frame and waits for a later one, and the farthest one of them stands
    /// from where its level shows it (m; a level follows its anchor, so
    /// this is what its pose moved it): how far behind it its traced
    /// shadow is.
    pub fn rt_skeletons_waiting(&self) -> (u32, f32) {
        self.rt_waiting
    }

    /// The same distance for one avatar, the one whose palette starts at
    /// matrix `base`: 0 when its levels are those of last frame's pose.
    pub fn rt_avatar_behind(&self, base: u32) -> f32 {
        self.rt_poses.behind(base, &self.rt_palettes)
    }

    /// Finish the CPU mirror after the upload, and prioritise our avatar
    /// when rebuilding traced levels (rt_shadows.rs `choose_rebuilds`).
    pub fn set_rt_avatar_palettes(&mut self, own: Option<u32>, slots: impl Iterator<Item = u32>, moving_flags: usize) {
        self.rt_poses.own = own;
        rt_moving_flags(&mut self.rt_palettes, slots, moving_flags);
    }

    /// Whether the ray tracer drew the last frame that came back: not while
    /// it is being made, after ray tracing was turned on.
    pub fn rt_tracing(&self) -> bool {
        self.last_stats.traced
    }

    /// Tickets issued from the refusal until growth can resume
    /// can use the space given back by the render thread. A new refusal
    /// or the end of the grace period closes that opportunity.
    pub fn upload_retry_window(&self, now: Instant) -> Option<(Instant, Instant)> {
        let released = self.released_for_uploads?;
        crate::shade_once::Reservation::retry_window(released, now, crate::gpu_alloc::full_since)
    }

    /// The frames come back so far: the same number twice means that
    /// [`Self::rt_tracing`] still speaks of the same frame.
    pub fn frames_returned(&self) -> u64 {
        self.returned
    }

    /// Remember the weather headers and, for ray tracing, the pose itself.
    fn mirror_palettes(&mut self, mats: &[[[f32; 4]; 4]], a: usize, b: usize) {
        let b = b.min(mats.len());
        if a >= b {
            return;
        }
        self.avatar_weather.write(mats, a, b);
        if !self.device.features().contains(crate::rt_shadows::FEATURES) {
            return;
        }
        if self.rt_palettes.len() < b {
            self.rt_palettes.resize(b, glam::Mat4::IDENTITY.to_cols_array_2d());
        }
        self.rt_palettes[a..b].copy_from_slice(&mats[a..b]);
        self.rt_written.push(a..b);
    }

    /// On logout no pose batch follows. Clear the retired headers in the
    /// existing allocation. The next owners seed their own motion history.
    pub fn clear_palette_headers(&mut self, mats: &[[[f32; 4]; 4]], headers: &[usize]) {
        let end = mats.len().min((self.palette_buffer.size() / 64) as usize);
        for &i in headers {
            if i < end {
                self.writes
                    .write_buffer(&self.palette_buffer, (i * 64) as u64, bytemuck::bytes_of(&mats[i]));
                self.palettes_uploaded += 64;
                self.mirror_palettes(mats, i, i + 1);
            }
        }
    }

    /// Upload the final matrices of this frame in one batch. Each posed
    /// slot already includes its anchors, weights, snow and water. A new
    /// slot, even one whose pose is held, also seeds its motion history.
    pub fn set_palette_updates(
        &mut self,
        mats: &[[[f32; 4]; 4]],
        posed: &[usize],
        fresh: &[usize],
        per: usize,
        mut moved: Vec<std::ops::Range<usize>>,
    ) {
        if mats.is_empty() {
            self.palettes_short = false;
            return;
        }
        let bytes = std::mem::size_of_val(mats) as u64;
        let grew = bytes > self.palette_buffer.size()
            && crate::gpu_alloc::grow_upload_buffer(
                &self.device,
                &mut self.palette_buffer,
                &mut self.palette_backoff,
                "joint palettes",
                bytes,
            );
        if grew {
            self.avatar_weather.marks.clear();
        }
        // History can fail to grow independently. Retry it even when the
        // current poses already fit. Reading both samples from the same
        // palette meanwhile avoids bogus motion from an out-of-range read.
        // A newly bound mesh can have a job in the unused tail before
        // its first pose. Give both bindings the same addressable range.
        let history_bytes = self.palette_buffer.size();
        self.palettes_short = bytes > history_bytes;
        let history_grew = history_bytes > self.prev_palette_buffer.size()
            && crate::gpu_alloc::grow_upload_buffer(
                &self.device,
                &mut self.prev_palette_buffer,
                &mut self.previous_backoff,
                "previous joint palettes",
                history_bytes,
            );
        let short = history_bytes > self.prev_palette_buffer.size();
        let reset = grew || history_grew || short != self.history_short;
        if reset {
            self.bind_generation += 1;
            self.history_short = short;
        }
        let capacity = (self.palette_buffer.size() / 64) as usize;
        let previous = palette_uploads(&mut moved, posed, fresh, per, mats.len(), capacity, reset);
        for r in moved {
            self.writes
                .write_buffer(&self.palette_buffer, (r.start * 64) as u64, bytemuck::cast_slice(&mats[r.clone()]));
            self.palettes_uploaded += (r.len() * 64) as u64;
            self.mirror_palettes(mats, r.start, r.end);
        }
        if short {
            return;
        }
        for r in previous {
            self.writes
                .write_buffer(&self.prev_palette_buffer, (r.start * 64) as u64, bytemuck::cast_slice(&mats[r]));
        }
    }

    /// Write block `block` of the avatars' wet memory (`cells`: at most
    /// `AVATAR_WET_JOINTS` entries, types.rs).
    pub fn set_avatar_wet(&mut self, block: usize, cells: &[[u32; 4]]) {
        use crate::types::{AVATAR_WET_BLOCKS, AVATAR_WET_JOINTS};
        if block >= AVATAR_WET_BLOCKS || cells.is_empty() {
            return;
        }
        let cells = &cells[..cells.len().min(AVATAR_WET_JOINTS)];
        self.writes.write_buffer(
            &self.records.skin_products.buffer,
            (block * AVATAR_WET_JOINTS * 16) as u64,
            bytemuck::cast_slice(cells),
        );
    }

    pub fn size(&self) -> (u32, u32) {
        self.size
    }

    /// The size the next frame is drawn at: the photo's when one is asked
    /// (its projection, levels of detail and HUD are laid out for it), the
    /// window's otherwise.
    pub fn frame_size(&self) -> (u32, u32) {
        self.snapshot_request.map_or(self.size, |s| (s.width, s.height))
    }

    /// The probe slots this device holds of the `slots` asked: the viewer
    /// places probes in those only, a capture for a slot beyond them would
    /// overwrite the last one.
    pub fn fitted_probe_slots(&self, slots: u32) -> u32 {
        crate::probes::Probes::fitted_slots(&self.device, slots)
    }

    /// The largest side a photo can be drawn at in one pass.
    pub fn max_texture_dimension(&self) -> u32 {
        self.device.limits().max_texture_dimension_2d
    }

    /// Whether a view of `pixels` can have the lists of the exact blend order
    /// (blend_exact.rs): a binding of the device holds them.
    pub fn blend_lists_fit(&self, pixels: u64) -> bool {
        crate::blend_exact::fits(pixels, self.device.limits().max_storage_buffer_binding_size)
    }

    /// The most pixels of a view that can have them (0: none can).
    pub fn blend_lists_most(&self) -> u64 {
        crate::blend_exact::most_pixels(self.device.limits().max_storage_buffer_binding_size)
    }

    /// The window was resized: the swapchain and the render targets follow
    /// with the next frame. Minimised (0 x 0), the last real size stays and
    /// the frames stop asking the swapchain for an image until it is back.
    pub fn resize(&mut self, width: u32, height: u32) {
        (self.size, self.minimised) = follow_window(self.size, width, height);
    }

    /// The draw lists can be culled on the GPU (`DrawLists::gpu`).
    pub fn gpu_culling(&self) -> bool {
        self.gpu_cull && GpuCull::fits(&self.device, self.records.faces.len(), self.cull.objects.len())
    }

    /// Whether build selection can draw the edges of the actual mesh triangles.
    pub fn supports_selection_wireframe(&self) -> bool {
        self.device
            .features()
            .intersects(wgpu::Features::POLYGON_MODE_LINE | wgpu::Features::SHADER_BARYCENTRICS)
    }

    /// Supported MSAA sample counts (besides 1).
    pub fn msaa_supported(&self) -> &[u32] {
        &self.msaa_supported
    }

    /// The surface can be read back: a capture asked of it answers.
    pub fn can_capture(&self) -> bool {
        self.can_capture
    }

    /// Whether the device can draw the blended faces in the exact order of
    /// their fragments (`RiggedBlendDepth::Exact`).
    pub fn blend_exact_supported(&self) -> bool {
        self.blend_exact_supported
    }

    /// Frames are drawn by the render thread (false: AURORA_RENDER_THREAD=0).
    pub fn threaded(&self) -> bool {
        self.host.threaded()
    }

    /// The render thread is gone (it panicked): nothing can be drawn any
    /// more, the viewer should close.
    pub fn failed(&self) -> bool {
        self.failed
    }

    /// The GPU device is lost for good (driver reset, card removed): nothing
    /// is drawn any more, the viewer should close.
    pub fn device_lost(&self) -> bool {
        self.lost.get()
    }

    /// How long the GPU has kept the frame in the render thread's hands,
    /// once that is past [`STALL_AFTER`]: no frame is drawn meanwhile, the
    /// window keeps answering. None while frames come.
    pub fn stalled_for(&self) -> Option<Duration> {
        let Host::Thread { owner, .. } = &self.host else {
            return None;
        };
        self.stalled.then(|| owner.held_for()).flatten()
    }

    /// Whether the last frame handed over was dropped, the render thread still
    /// holding the one before.
    pub fn frame_dropped(&self) -> bool {
        self.stalled
    }

    /// [`Renderer::stalled_for`] less the render thread's setup during the
    /// hold (`setup_work.rs`: NGX's start after a driver update held a frame
    /// 13 s on a card that answered), once that is still past
    /// [`STALL_AFTER`]: what the stall notice counts. The frames still wait
    /// the whole hold, and the crash records count it all (closed during a
    /// setup that hangs, the next start offers the safe graphics), naming
    /// the setup ([`Renderer::stall_setup`]).
    pub fn stalled_outside_setup(&self) -> Option<Duration> {
        let Host::Thread { owner, .. } = &self.host else {
            return None;
        };
        self.stalled
            .then(|| owner.held_outside_setup())
            .flatten()
            .filter(|held| *held >= STALL_AFTER)
    }

    /// The setup inside the frame held now ([`Renderer::stalled_for`]):
    /// how long (up to `SETUP_CAP`), and the setup running now if one is,
    /// for the crash records. `None` without a stall or without setup in it.
    pub fn stall_setup(&self) -> Option<(Duration, Option<&'static str>)> {
        let Host::Thread { owner, .. } = &self.host else {
            return None;
        };
        if !self.stalled {
            return None;
        }
        let (_, setup) = owner.held_and_setup()?;
        (!setup.is_zero()).then(|| (setup, owner.setup_running().map(|(what, _)| what)))
    }

    /// Before a frame is built: wait for the render thread to be free, at
    /// most [`STALL_AFTER`] (then [`STALL_POLL`] while it stays stuck).
    /// False when it is still held: the stores keep their writes for the
    /// frame that will leave once it is free, nothing is lost or replayed
    /// twice. Never waits on the GPU without a bound: a tester's window
    /// stayed white and frozen after login, its main thread parked here.
    fn render_thread_free(&mut self) -> bool {
        let Host::Thread { owner, .. } = &self.host else {
            return true;
        };
        let wait = if self.stalled { STALL_POLL } else { STALL_AFTER };
        match owner.wait_until_free(Instant::now() + wait) {
            Ok(true) => {
                if std::mem::take(&mut self.stalled) {
                    log::warn!("the graphics card finished its frame again: drawing resumes");
                }
                true
            }
            Ok(false) => {
                if !std::mem::replace(&mut self.stalled, true) {
                    let held = owner.held_for().unwrap_or(STALL_AFTER);
                    match owner.setup_running() {
                        Some((what, running)) => log::warn!(
                            "the render thread has held a frame for {held:?}, {running:?} of it in {what}: frames wait, the window keeps answering"
                        ),
                        None => {
                            log::warn!("the graphics card has not finished a frame for {held:?}: frames wait, the window keeps answering")
                        }
                    }
                }
                false
            }
            Err(_) => {
                self.fail();
                false
            }
        }
    }

    /// Give up the photo asked: not drawn, or its answer not kept when its
    /// frame is still on the GPU.
    pub fn drop_snapshot(&mut self) {
        self.snapshot_request = None;
        self.snapshot_dropped = self.snapshot_sent;
    }

    /// Apply quality settings: pipelines and targets are rebuilt by the
    /// backend with the next frame, only when needed. The lamps' quality
    /// `AURORA_RT_LAMPS` forces is applied here, so that the settings the
    /// frames report are the ones kept (`settings_applied`).
    pub fn apply_settings(&mut self, s: RenderSettings) {
        let s = RenderSettings {
            rt_tuning: crate::rt_shadows::forced_tuning(s.rt_tuning),
            ..s
        };
        if s.anisotropy != self.settings.anisotropy {
            self.textures.set_anisotropy(&self.device, s.anisotropy);
        }
        self.settings = s;
    }

    /// Rain prototype: keep the G-buffer while it rains (pipelines and
    /// targets follow with a later frame, as with any setting).
    pub fn set_rain_surfaces(&mut self, on: bool) {
        self.settings.rain_surfaces = on;
    }

    /// What the settings ask of the window's presentation, sent with the
    /// next frame.
    pub fn set_presentation(&mut self, presentation: crate::present::Presentation) {
        self.presentation = presentation;
    }

    /// The windowing side of the window's present gate (present_gate.rs):
    /// on a Wayland compositor without `wp_fifo_manager_v1`, a Fifo present
    /// then waits a bounded time for the compositor instead of the driver's
    /// unbounded wait. Sent with the next frame.
    pub fn set_present_gate(&mut self, gate: Box<dyn crate::present_gate::PresentGate>) {
        self.present_gate = Some(gate);
    }

    /// Frame generation may run on the next frames: only while the
    /// window is in front, or for a timed run, and not while power saving
    /// holds the frame rate (the viewer's `frame_generation_allowed`).
    /// Behind another workspace DLSS's stops, and the window presents in
    /// the vsync setting's mode until it is in front again
    /// (`Renderer::fg_on` on the render thread).
    pub fn set_frame_generation_allowed(&mut self, allowed: bool) {
        self.fg_allowed = allowed;
    }

    /// What holds the rate frame generation's frames are shown at on the next
    /// frames: the frame rate limit (`limit`, 0: none) and the rate of the
    /// window's screen (0: not reported, which holds nothing). DLSS makes no
    /// more frames for each one drawn than leave enough drawn under it
    /// (fg_count.rs).
    pub fn set_frame_generation_rate(&mut self, limit: f32, screen_hz: f32) {
        self.fg_rate = crate::fg_count::FgRate { limit, screen_hz };
    }

    pub fn vsync(&self) -> bool {
        self.presentation.vsync
    }

    pub fn presentation(&self) -> crate::present::Presentation {
        self.presentation
    }

    /// Presentation mode of the swapchain the window is shown by, as the
    /// backend reported it with the last frame it finished (None before the
    /// first).
    pub fn present_mode(&self) -> Option<wgpu::PresentMode> {
        self.last_stats.present_mode
    }

    /// DLSS drew the last frame the backend finished, and in which mode:
    /// None when FSR stood in for it (Help › About and the crash report
    /// name the upscaler that drew, not the setting's FSR 3.1).
    pub fn dlss_drawing(&self) -> Option<crate::DlssDrawing> {
        self.last_stats.dlss_drawing
    }

    /// Aurora Weather: snow lay on the ground in the last frame the backend
    /// finished. The app's footprints and snow work wait for it, or for snow
    /// falling.
    pub fn snow_lying(&self) -> bool {
        self.last_stats.snow_lying
    }

    /// The probe slots to place probes in: the `asked` ones the device fits,
    /// and no more than the backend holds while the video memory refuses a
    /// larger set (`RenderStats::probe_slots`). When the larger set is made
    /// after all, this grows; a smaller one made late changes nothing here
    /// (`Self::probe_set`).
    pub fn probe_slots_held(&self, asked: u32) -> u32 {
        let fitted = self.fitted_probe_slots(asked);
        match self.probe_slots_seen {
            0 => fitted,
            held => fitted.min(held),
        }
    }

    /// Which probe set the last finished frame was drawn with
    /// (`RenderStats::probe_set`): at another number than before, every probe
    /// is to be captured again. A new set holds nothing yet, and the
    /// window's, drawn with again after a headset session, holds none of the
    /// captures the eyes were given.
    pub fn probe_set(&self) -> u32 {
        self.probe_set_seen
    }

    /// The user made room in the video memory: ray tracing put aside for
    /// want of it ([`RenderStats::ray_tracing_aside`]) comes back as soon as a
    /// reading of the memory has its room, with no more wait (rt_aside.rs).
    pub fn ray_tracing_sooner(&mut self) {
        self.rt_sooner = true;
    }

    /// The last frame the backend finished was drawn with the settings last
    /// applied: false while the pipelines for new MSAA samples, SSR,
    /// another G-buffer format or a shader path turned on (the soft or sun
    /// shadows, the traced light: `ShaderPaths`) compile on their worker
    /// (#1746), and until the backend has seen them.
    pub fn settings_applied(&self) -> bool {
        self.last_stats.settings == Some(self.settings)
    }

    /// A photo taken now has everything the settings last applied draw:
    /// [`Self::settings_applied`], or the pipelines still compiling would
    /// draw the same picture (a set that only leaves unused shader paths out,
    /// or the photo window's, made before a mirror is in the view).
    pub fn photo_ready(&self) -> bool {
        self.last_stats.photo_settings == Some(self.settings)
    }

    /// The last frame the backend finished had the sorted order in place of
    /// the stochastic one, whose pipelines are still to come. Apart from
    /// [`Self::settings_applied`] and [`Self::photo_ready`]: a photo does not
    /// wait for them.
    pub fn order_pending(&self) -> bool {
        self.last_stats.order_pending
    }

    /// The second camera's picture is still to come: its renderer is being
    /// made on a worker, or waits for video memory (second_view.rs). For as
    /// long as that memory stays full.
    pub fn second_view_preparing(&self) -> bool {
        self.last_stats.second_view_preparing
    }

    /// [`Self::order_pending`] for the frame the last picture in `captured`
    /// shows.
    pub fn captured_order_pending(&self) -> bool {
        self.captured_order_pending
    }

    /// [`Self::second_view_preparing`] for that frame.
    pub fn captured_second_preparing(&self) -> bool {
        self.captured_second_preparing
    }

    /// Enhanced water's settings last applied (the scene's camera waterline,
    /// as the frame's: `WaterGround::camera_level`).
    pub fn water_effects(&self) -> crate::water_effects::WaterEffects {
        self.settings.water_effects
    }

    // ------------------------------------------------------------ resources

    pub fn upload_mesh(&mut self, vertices: &[Vertex], indices: &[u16]) -> Option<MeshAlloc> {
        self.geometry_uploaded += (std::mem::size_of_val(vertices) + std::mem::size_of_val(indices)) as u64;
        self.geometry
            .alloc(&self.device, &mut self.writes, &mut self.uploads, vertices, None, indices)
    }

    pub fn upload_skinned_mesh(&mut self, vertices: &[Vertex], skin: &[SkinVertex], indices: &[u16]) -> Option<MeshAlloc> {
        self.geometry_uploaded += (std::mem::size_of_val(vertices) + std::mem::size_of_val(skin) + std::mem::size_of_val(indices)) as u64;
        self.geometry
            .alloc(&self.device, &mut self.writes, &mut self.uploads, vertices, Some(skin), indices)
    }

    /// Upload a mesh staged by a background job (`mesh.data.ready()` must
    /// hold): the main thread only records the copies.
    pub fn upload_mesh_staged(&mut self, mesh: &StagedMesh) -> Option<MeshAlloc> {
        let skin = if mesh.skinned { std::mem::size_of::<SkinVertex>() } else { 0 };
        self.geometry_uploaded +=
            (mesh.vertex_count as usize * (std::mem::size_of::<Vertex>() + skin) + mesh.index_count as usize * 2) as u64;
        self.geometry.alloc_staged(&self.device, &mut self.writes, &mut self.uploads, mesh)
    }

    pub fn free_mesh(&mut self, m: MeshAlloc) {
        self.geometry.free(m);
    }

    /// A later CPU write in the same journal would run *before* a staged
    /// copy to this range. Wait until the copies have been handed off.
    pub fn cancel_mesh_upload(&mut self, m: MeshAlloc) {
        self.cancelled_meshes.push(m);
    }

    /// Grow the geometry arena now to hold that many vertices and indices
    /// (`GeometryArena::grow_ahead`): while a loading screen hides what
    /// the growth costs the GPU, and within what the video memory budget
    /// leaves free (another program or viewer may hold the rest).
    pub fn grow_geometry_ahead(&mut self, vertices: u32, indices: u32) -> bool {
        let allowance = self
            .video_memory
            .read(&self.device)
            .map(|m| crate::gpu_alloc::ahead_allowance(m.budget, m.usage));
        self.geometry
            .grow_ahead(&self.device, &mut self.writes, &mut self.uploads, vertices, indices, allowance)
    }

    /// Deform an existing allocation without touching indices or draw records.
    /// The write is queued with this frame; the render thread never waits.
    pub fn update_mesh_vertices(&mut self, mesh: MeshAlloc, vertices: &[Vertex]) -> bool {
        if vertices.len() != mesh.vertex_count as usize {
            return false;
        }
        self.writes.write_buffer(
            &self.geometry.vertex_buffer,
            mesh.vertex_offset as u64 * std::mem::size_of::<Vertex>() as u64,
            bytemuck::cast_slice(vertices),
        );
        self.vertices_uploaded += std::mem::size_of_val(vertices) as u64;
        true
    }

    pub fn create_texture(&mut self, mips: &[MipLevel]) -> Option<u32> {
        self.textures.create(&self.device, &mut self.writes, mips)
    }

    pub fn replace_texture(&mut self, slot: u32, mips: &[MipLevel]) -> bool {
        self.textures.replace(&self.device, &mut self.writes, slot, mips)
    }

    /// A streamed RGBA chain that could not be staged. On success the
    /// frame takes the large buffers; levels up to keep_side stay readable.
    pub fn replace_texture_streamed(&mut self, slot: u32, mips: &mut [(u32, u32, Vec<u8>)], keep_side: u32) -> bool {
        self.textures
            .replace_streamed(&self.device, &mut self.writes, slot, mips, keep_side)
    }

    /// At the viewer's exit only, before the renderer is dropped (winit's
    /// `exiting`): the device is left to the process when destroying it
    /// would fault in the driver (`outside::device_kept_at_exit`), decided
    /// as the renderer drops, once its render thread has left
    /// (`ExitDevice`). Never on a renderer a recovery or a remake replaces:
    /// each would keep a device more.
    pub fn leak_device_at_exit(&mut self) {
        self.exit_device.at_exit = true;
    }

    /// Staging memory shared with the background jobs (upload.rs).
    pub fn staging_pool(&self) -> Arc<StagingPool> {
        self.uploads.pool().clone()
    }

    /// Once a frame before the streamed copies: what the jobs staged so far
    /// becomes copyable as soon as they are done writing. `again`: later in
    /// the same frame, for what they staged meanwhile. `starved`: textures,
    /// or meshes, wait for that and none of them can be copied.
    pub fn prepare_uploads(&self, again: bool, starved: bool) {
        self.uploads.prepare_for(again, starved);
    }

    /// Replace a slot's texels with a mip chain staged by a background job
    /// (`staged.data.ready()` must hold): the main thread only records the
    /// copies. False when refused (size), as `replace_texture`.
    pub fn replace_texture_staged(&mut self, slot: u32, staged: &StagedTexture) -> bool {
        self.textures.replace_staged(&self.device, &mut self.uploads, slot, staged)
    }

    /// Overwrite part of a texture's level 0 in place (media frames).
    pub fn update_texture_region(&mut self, slot: u32, x: u32, y: u32, w: u32, h: u32, rgba: &[u8]) -> bool {
        self.textures.write_region(&mut self.writes, slot, x, y, w, h, rgba)
    }

    /// The texture slots whose texels were not written: video memory had
    /// no staging buffer for a texture write (write_staging.rs). A texture
    /// written over in place keeps its older texels. One the lost write
    /// gave a new layer shows the loading placeholder again (or the
    /// reserved texture it showed before) once the frame is answered: until
    /// then, a frame or two, what an earlier texture left in the layer. Its
    /// owner sends it again, through
    /// `replace_texture` or as when it was made, after a wait (memory is
    /// short). A slot freed or given to another texture since may be in the
    /// list: sending that one again costs an upload, nothing more.
    pub fn take_lost_textures(&mut self) -> Vec<u32> {
        std::mem::take(&mut self.lost_textures)
    }

    /// Whether the texels `create_texture` gave this slot may still be lost:
    /// the frame that writes them is not answered yet, or its answer named
    /// the slot and `take_lost_textures` was not asked since.
    pub fn texture_pending(&self, slot: u32) -> bool {
        self.textures.unanswered(slot) || self.lost_textures.contains(&slot)
    }

    /// A lost slot of the renderer's own (`take_lost_textures`): white, the
    /// flat normal, the placeholders, the terrain ramp. They are written at
    /// start-up, before anything else is on the GPU, and sent again here.
    /// False for a slot of the viewer's.
    pub fn send_texture_again(&mut self, slot: u32) -> bool {
        self.textures.send_reserved_again(&mut self.writes, slot)
    }

    pub fn free_texture(&mut self, slot: u32) {
        self.textures.free(slot);
    }

    // ---------------------------------------------------------------- frame

    /// Clock of the texture animations: the scene puts their time origins on
    /// it, the shaders read the current time from the frame uniforms.
    pub fn anim_clock(&self) -> crate::tex_anim::AnimClock {
        self.anim_clock
    }

    /// Take in what a frame gave back.
    fn apply(&mut self, mut r: FrameResult) {
        self.hover_latest = r.hover;
        if let Some(h) = r.histogram.take() {
            self.histogram = Some(h);
        }
        self.pick_answers.append(&mut r.picks);
        self.drawn_answers.append(&mut r.drawn);
        self.outside_events.append(&mut r.outside);
        if let Some(joint) = r.part_pick {
            self.part_pick = Some(joint);
        }
        // (the answer of a click given up while it was in flight is never
        // taken: the next ones push it out)
        const KEPT: usize = 16;
        if self.pick_answers.len() > KEPT {
            self.pick_answers.drain(..self.pick_answers.len() - KEPT);
        }
        if self.drawn_answers.len() > KEPT {
            self.drawn_answers.drain(..self.drawn_answers.len() - KEPT);
        }
        self.cull.last = r.cull;
        // (a caller that stopped taking them keeps the last few only)
        self.thumbnails.append(&mut r.thumbnails);
        if self.thumbnails.len() > KEPT {
            self.thumbnails.drain(..self.thumbnails.len() - KEPT);
        }
        self.shore_maps.append(&mut r.shore_maps);
        if self.shore_maps.len() > KEPT {
            self.shore_maps.drain(..self.shore_maps.len() - KEPT);
        }
        if let Some(e) = r.equirect.take() {
            self.equirect = Some(e);
        }
        if r.snapshot && std::mem::take(&mut self.snapshot_dropped) {
            // the answer of a photo given up: a photo asked since is drawn
            // with the next frame
            self.snapshot_sent = false;
        } else if r.snapshot {
            self.snapshot_request = None;
            self.snapshot_sent = false;
            self.snapshot = Some(r.captured);
        } else if let Some(c) = r.captured {
            self.captured = Some(c);
            self.captured_order_pending = r.stats.order_pending;
            self.captured_second_preparing = r.stats.second_view_preparing;
            self.capture_request = false;
            self.capture_scene = false;
        }
        self.films_answered += r.films.len() as u64;
        self.films.append(&mut r.films);
        // (before the owners send them again: a texture given a layer of
        // its own by that frame shows the loading grey meanwhile, not what
        // an earlier texture left in the layer)
        let back = self.textures.lost_in_frame(r.index, &r.lost_textures);
        if back > 0 {
            log::debug!("{back} textures whose texels were not written show the loading placeholder until sent again");
        }
        self.textures.still_lost(&mut r.lost_textures);
        crate::write_staging::merge_slots(&mut self.lost_textures, r.lost_textures.drain(..));
        // A capture can finish two frames in one call. Log each order
        // before combining the submissions delivered to the profiler.
        let draw = r.stats.blend_draw;
        if crate::renderer::profile() && draw != BlendDraw::Unmeasured && draw != self.last_blend {
            self.last_blend = draw;
            log::info!("blend draw changed to {:?}", draw);
        }
        if self.fresh {
            r.stats.blend_draw.include(self.last_stats.blend_draw);
        }
        self.last_stats = r.stats;
        // The render thread reports the release through the grace
        // period. Act on it only once. Never move the cutoff forward
        // to include tickets from retries.
        if let Some(released) = r.released_for_uploads
            && self.released_for_uploads.is_none_or(|(last, _)| last < released)
        {
            let now = Instant::now();
            let due = released + crate::gpu_alloc::Backoff::FIRST;
            let ready = if now < due && self.geometry.targets_returned(now, released) {
                now
            } else {
                due
            };
            self.released_for_uploads = Some((released, ready));
            if crate::renderer::profile() {
                log::info!(
                    "shade once: mesh retry after target release, seen_ms={} ready_ms={}",
                    now.saturating_duration_since(released).as_millis(),
                    ready.saturating_duration_since(released).as_millis()
                );
            }
        }
        self.gpu_new.merge(&r.stats.gpu_new);
        if let Some(outside) = &r.stats.gpu_outside {
            self.gpu_outside.get_or_insert_default().merge(outside);
        }
        self.returned += 1;
        if r.stats.probe_slots != 0 {
            self.probe_slots_seen = r.stats.probe_slots;
            self.probe_set_seen = r.stats.probe_set;
        }
        self.rt_made = r.rt;
        self.fresh = true;
        if self.spare.len() < SPARE_PACKETS {
            self.spare.push(r.spent);
        }
    }

    /// Film frames asked (`film_request`) whose pixels have not come back:
    /// a film asks for no more than a few at a time.
    pub fn films_in_flight(&self) -> u64 {
        self.films_sent.saturating_sub(self.films_answered) + u64::from(self.film_request.is_some())
    }

    fn fail(&mut self) {
        if !std::mem::replace(&mut self.failed, true) {
            log::error!("the render thread is gone: nothing can be drawn any more");
        }
        self.fail_picks();
    }

    /// Nobody will read the depth under the clicks still asked: they are
    /// answered like a click on nothing.
    fn fail_picks(&mut self) {
        let asked = self.pick_requests.drain(..).map(|(ticket, _, _)| (ticket, None));
        self.pick_answers.extend(asked);
        let asked = self.drawn_requests.drain(..).map(|(ticket, _, _, _)| (ticket, Default::default()));
        self.drawn_answers.extend(asked);
        self.drawn_forgotten.clear();
    }

    /// Close the frame and have it drawn: with a render thread the packet
    /// is handed over (after the frame before it is presented) and this
    /// returns at once, with the statistics of that frame before; without,
    /// the frame is drawn here. A frame that carries a capture is waited
    /// for: `captured` holds it when this returns.
    pub fn vr_default_resolution(&self) -> Option<[u32; 2]> {
        self.vr.default_resolution()
    }

    pub fn vr_state(&self) -> crate::VrState {
        self.vr.state()
    }
    pub fn vr_engaged(&self) -> bool {
        self.vr.state().engaged()
    }
    /// Latest coherent head pose; None on focus loss, stale tracking or contention.
    pub fn vr_head_pose(&self) -> Option<crate::HeadPose> {
        self.vr.head_pose()
    }
    /// The VR runtime announced it is closing (SteamVR quit by the user): VR
    /// is over for this renderer. The device was opened through the runtime,
    /// which ends the process a few seconds later unless this renderer is
    /// dropped by then: the viewer replaces it with one opened without the
    /// runtime (aurora-viewer's `gpu_recovery.rs`).
    pub fn vr_runtime_lost(&self) -> bool {
        self.vr.runtime_lost()
    }
    pub fn vr_focused(&self) -> bool {
        self.vr.focused()
    }
    pub fn set_vr_enabled(&self, on: bool) -> bool {
        self.vr.request(on)
    }

    pub fn render(&mut self, params: FrameParams, lists: &DrawLists, ui: Option<crate::EguiFrame>) -> RenderStats {
        self.render_with_texture_update(params, lists, ui, &mut |_| {})
    }

    /// Run the streamer's last texture decisions on this thread only
    /// when the frame can carry the corresponding GPU copies.
    pub fn render_with_texture_update(
        &mut self,
        params: FrameParams,
        lists: &DrawLists,
        ui: Option<crate::EguiFrame>,
        update: &mut dyn FnMut(&mut Self),
    ) -> RenderStats {
        self.render_output(params, lists, ui, None, update)
    }

    /// How many frames were built: one asked while the card still has the frame
    /// before is not, and this stays.
    pub fn frames_built(&self) -> u64 {
        self.frames
    }

    /// A window of the interface outside the viewer's (outside.rs): a
    /// surface on `window`, drawn by this renderer from the next frame on.
    /// `key` names it in the calls below. `sync` synchronizes it with its
    /// screen, which a window outside never is otherwise: only to measure.
    /// The render thread answers a surface it cannot draw to with
    /// [`crate::OutsideEvent::Failed`].
    pub fn open_outside<W>(&mut self, key: u64, window: Arc<W>, width: u32, height: u32, sync: bool) -> Result<(), RenderError>
    where
        W: wgpu::rwh::HasWindowHandle + wgpu::rwh::HasDisplayHandle + Send + Sync + 'static,
    {
        // SAFETY: `window` goes with the surface, in the change then in the
        // backend's entry, and both drop the surface first (their field
        // order, outside.rs).
        #[cfg(not(windows))]
        let surface = unsafe {
            let target =
                wgpu::SurfaceTargetUnsafe::from_display_and_window(&*window, &*window).map_err(|e| RenderError::Surface(e.to_string()))?;
            self.instance.create_surface_unsafe(target)
        }
        .map_err(|e| RenderError::Surface(e.to_string()))?;
        // Windows: made by the render thread, which destroys it too
        // (outside.rs `NewSurface`, #5344), from the handles read here
        // (winit gives them to this thread alone); a surface that cannot
        // be made comes back as `Failed`
        #[cfg(windows)]
        let surface: crate::outside::NewSurface = {
            // SAFETY: as above
            let target = unsafe { wgpu::SurfaceTargetUnsafe::from_display_and_window(&*window, &*window) }
                .map_err(|e| RenderError::Surface(e.to_string()))?;
            let handles = crate::outside::Handles(target);
            let instance = self.instance.clone();
            // SAFETY: the change's `keep` holds the window past the surface
            Box::new(move || unsafe { handles.surface(&instance) })
        };
        self.outside.changes.push(crate::outside::Change::Open {
            key,
            surface,
            keep: window,
            width,
            height,
            sync,
        });
        Ok(())
    }

    /// The window outside `key` is over: its surface is destroyed by the
    /// render thread, which answers [`crate::OutsideEvent::Closed`]. The
    /// native window is kept until then.
    pub fn close_outside(&mut self, key: u64) {
        self.outside.frames.retain(|(k, _)| *k != key);
        self.outside.changes.push(crate::outside::Change::Close(key));
    }

    /// What the window outside `key` shows from now on: drawn after the
    /// next frame of the viewer. Hand one when what it shows changed. The
    /// texture changes of its pass leave with the viewer's own interface,
    /// before it is drawn.
    pub fn draw_outside(&mut self, key: u64, mut frame: crate::OutsideFrame) {
        self.held_textures.0.append(std::mem::take(&mut frame.ui.textures_delta));
        self.outside.hand(key, frame);
    }

    /// What became of the windows outside since the last call.
    pub fn outside_events(&mut self) -> Vec<crate::OutsideEvent> {
        std::mem::take(&mut self.outside_events)
    }

    /// Draw a frame into a caller-owned texture instead of presenting the window.
    /// The target must belong to this renderer's device and match its output size
    /// and format. The texture stays alive until the render worker has submitted
    /// the frame; this call alone is not a GPU completion or OpenXR release fence.
    /// No egui shapes are drawn. World draw lists, including HUDs, are supplied
    /// by the caller. Each independent view needs its own rendering history;
    /// alternating eyes through this renderer would mix temporal state.
    pub fn render_to_texture(&mut self, params: FrameParams, lists: &DrawLists, texture: wgpu::Texture) -> RenderStats {
        self.render_output(params, lists, None, Some(texture), &mut |_| {})
    }

    /// Offline integration check of the complete world pass into an owned
    /// texture. Used only on a requested demo capture, not every frame.
    pub fn render_world_texture_capture(&mut self, params: FrameParams, lists: &DrawLists) -> RenderStats {
        self.capture_world_with_texture_update(params, lists, &mut |_| {})
    }

    /// Same texture handoff as the window frame for an offline capture.
    pub fn capture_world_with_texture_update(
        &mut self,
        params: FrameParams,
        lists: &DrawLists,
        update: &mut dyn FnMut(&mut Self),
    ) -> RenderStats {
        let texture = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("world output integration capture"),
            size: wgpu::Extent3d {
                width: self.size.0,
                height: self.size.1,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: self.output_format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        let mut world = DrawLists::default();
        world.copy_from(lists);
        world.strip_viewer_overlays();
        self.render_output(params, &world, None, Some(texture), update)
    }

    fn render_output(
        &mut self,
        params: FrameParams,
        lists: &DrawLists,
        ui: Option<crate::EguiFrame>,
        output: Option<wgpu::Texture>,
        update_textures: &mut dyn FnMut(&mut Self),
    ) -> RenderStats {
        let t0 = Instant::now();
        let mut ui = ui;
        let mut params = params;
        self.exposure_cut |= params.exposure_cut;
        self.far_pick = params.far_terrain.clone().map(|far| (params.camera_pos, far));
        if self.demo_hang.as_ref().is_some_and(|(frame, _)| *frame == self.frames)
            && let Some((_, queue)) = self.demo_hang.take()
        {
            crate::device_lost::demo_hang(&self.device, &queue);
            // the clone goes now: kept for the renderer's life it dropped
            // after `host`, so wgpu's last `Queue::drop` ran outside the
            // lost backend's guarded drop (render_thread.rs, #3915)
        }
        if self.demo_lost == Some(self.frames) && !self.lost.get() {
            self.lost.set_by("demo");
            log::error!("GPU device lost (Unknown): AURORA_DEMO_GPU_LOST at frame {}", self.frames);
            log::error!("GPU work at the loss: {}", self.lost.work_at_loss());
        }
        if self.lost.get() {
            // nothing reaches a lost device: no frame is built, the photo
            // asked is answered as failed, the clicks as on nothing
            self.writes.clear();
            self.fail_picks();
            if self.snapshot_request.take().is_some() {
                self.snapshot = Some(None);
            }
            self.snapshot_sent = false;
            self.snapshot_dropped = false;
            return RenderStats {
                render_thread: self.host.threaded(),
                ..Default::default()
            };
        }
        let held = !self.failed && !self.render_thread_free();
        carry_sky_start(&mut self.pending_sky_start, &mut params.probes.capture, held);
        if held {
            // the GPU still has the frame before: this one is not built,
            // the caller goes on (input, network, the stall notice)
            if let Some(ui) = ui.as_mut() {
                self.held_textures.0.append(std::mem::take(&mut ui.textures_delta));
            }
            return RenderStats {
                render_thread: true,
                wait_render_ms: t0.elapsed().as_secs_f32() * 1000.0,
                ..memory_said(&self.last_stats)
            };
        }
        // the back-pressure: the frame before still in the render thread's
        // hands (the hand-over below finds it free)
        let free_wait = t0.elapsed();
        if let Some(ui) = ui.as_mut()
            && !self.held_textures.0.is_empty()
        {
            let mut held = std::mem::take(&mut self.held_textures.0);
            held.append(std::mem::take(&mut ui.textures_delta));
            ui.textures_delta = held;
        }
        // ---- the scene's mirrors join the journal of this frame
        self.cull.objects.flush(&self.device, &mut self.writes);
        self.cull.boxes.flush(&self.device, &mut self.writes);
        let budget = if self.binds_short || self.palettes_short {
            crate::skin_products::Budget::Direct
        } else if self.history_short
            || self.cull.objects.gpu_len() < self.cull.objects.len()
            || self.cull.boxes.gpu_len() < self.cull.boxes.len()
        {
            crate::skin_products::Budget::Existing
        } else {
            crate::skin_products::Budget::Grow
        };
        self.records.flush_frame(&self.device, &mut self.writes, budget);
        // A busy render thread can skip several frames while the HUD and
        // previews change. Reserve and copy only after that wait, together.
        if !self.failed {
            update_textures(self);
        }
        self.textures.maintain(&self.device, &mut self.writes, &mut self.uploads, false);
        // (what the frame asks of video memory besides its passes)
        let mut memory_work = self.textures.take_work();
        memory_work.staged_bytes = self.uploads.take_copied();
        memory_work.grown_bytes = self.geometry.take_grown() + self.records.grown;
        memory_work.ui_texture_bytes = ui.as_ref().map_or(0, |ui| ui_texture_bytes(&ui.textures_delta));
        let mut uploads = self.uploads.take_frame();
        for mesh in self.cancelled_meshes.drain(..) {
            self.geometry.free(mesh);
        }
        self.geometry.end_frame(&mut uploads);
        let mut stats = RenderStats {
            memory_work,
            records_uploaded: self.records.uploaded,
            palettes_uploaded: std::mem::take(&mut self.palettes_uploaded),
            cull_uploaded: self.records.faces.uploaded + self.cull.objects.uploaded + self.cull.boxes.uploaded,
            vertices_uploaded: std::mem::take(&mut self.vertices_uploaded),
            journal_bytes: self.writes.bytes() as u64,
            textures: self.textures.live(),
            texture_bytes: self.textures.bytes(),
            texture_pages: self.textures.pages(),
            texture_page_bytes: self.textures.page_bytes(),
            geometry_bytes: self.geometry.bytes(),
            geometry_used: self.geometry.used_bytes(),
            records: self.records.live(),
            render_thread: self.host.threaded(),
            ..Default::default()
        };
        if self.failed {
            // nobody replays any more
            self.writes.clear();
            self.textures.writes_dropped();
            self.fail_picks();
            return stats;
        }
        // ---- the packet: this frame's journal leaves, an empty one (with
        // the memory of an earlier frame) takes its place
        let mut spent = self.spare.pop().unwrap_or_default();
        std::mem::swap(&mut self.writes, &mut spent.writes);
        self.textures.writes_sent(self.frames);
        spent.lists.copy_from(lists);
        // A late material edit may have changed a tint since sorting.
        // Use the records that went into this packet, not a scene hint.
        let rigged = &lists.blend[..lists.blend_depth.min(lists.blend.len())];
        spent.lists.blend_coverage.clear();
        spent
            .lists
            .blend_coverage
            .extend(rigged.iter().map(|cmd| self.records.packet_coverage(cmd.record)));
        spent.lists.blend_weather.clear();
        if self.avatar_weather.marks().any() {
            let (faces, objects) = (&self.records.faces, &self.cull.objects);
            let shows = |cmd: &DrawCmd| match faces.get(cmd.record as usize) {
                // (ban lines, portals: nobody's)
                Some(face) if face.object == NO_OBJECT => false,
                face => face
                    .and_then(|f| objects.get(f.object as usize))
                    .is_none_or(|o| self.avatar_weather.shows(o)),
            };
            spent.lists.blend_weather.extend(lists.blend.iter().map(shows));
        }
        let exact = lists.blend_depth_mode == crate::types::RiggedBlendDepth::Exact;
        if (lists.split_materials() || exact) && crate::oit_stochastic::method(self.settings.oit) == crate::oit_stochastic::Method::Off {
            let (slots, _) = self.records.gpu_slots();
            let palettes = (self.palette_buffer.size() / (64 * u64::from(crate::types::PALETTE_STRIDE))) as usize;
            let weather = &spent.lists.blend_weather;
            spent.lists.blend_materials.extend(lists.blend.iter().enumerate().map(|(i, cmd)| {
                let (material, texture) = self.records.packet_material(cmd.record);
                let class = self
                    .avatar_weather
                    .blend_class(material, palettes, weather.get(i).copied().unwrap_or(false));
                if class != BlendClass::Full && (cmd.record as usize) < slots && self.textures.ready_for_blend(texture) {
                    class
                } else {
                    BlendClass::Full
                }
            }));
        }
        // a photo first: the other captures wait for the next frame (and
        // for the answer of a photo still on the GPU)
        let mut film_begins = false;
        let capture = match self.snapshot_request {
            Some(_) if self.snapshot_sent => None,
            // a face of a 360° capture is sent and forgotten: nothing comes
            // back for it, the next face can be asked at once
            // (and so is a frame of a photo's sum before its last)
            Some(s) if s.cube.is_some() || s.more => {
                self.snapshot_request = None;
                Some(crate::packet::Capture::Snapshot(s))
            }
            Some(s) => Some(crate::packet::Capture::Snapshot(s)),
            // a film's frame next, sent and not waited for (film_readback.rs)
            None => match self.film_request.take() {
                Some(film) => {
                    params.film_dt = film.dt;
                    film_begins = film.first;
                    // (a sub-frame before a shutter's last is answered by
                    // nothing: the last carries the frame)
                    if film.shutter.is_none_or(|s| s.last()) {
                        self.films_sent += 1;
                    }
                    let spec = film.size.map(|(width, height)| crate::SnapshotSpec {
                        width,
                        height,
                        interface: false,
                        huds: film.huds,
                        photo: (width, height),
                        cube: None,
                        more: false,
                        id: 0,
                        preview: false,
                    });
                    Some(crate::packet::Capture::Film(film.tag, spec, film.shutter))
                }
                None => capture_for(self.capture_scene, self.capture_request, self.can_capture),
            },
        };
        self.last_inv_vp = (params.proj * params.view).inverse();
        self.last_view = params.view;
        let rt_camera = params.camera_pos;
        let rt_far = params.shadow_distance;
        let rt_shifted = std::mem::take(&mut self.rt_rebased) || self.world_shift != [0.0; 2];
        // Gathered for the ray tracer the render thread has: none while its
        // worker makes it (renderer.rs `RtBuild`). The levels a frame's
        // faces ask for are built by the one that draws it, and are not
        // asked for again while they stand.
        let rt_asked = crate::rt_shadows::traced(&self.device, false, &self.settings).shadows;
        let rt_on = rt_asked && self.rt_made != 0;
        // and on the frames that draw the sun shadows: not those of the
        // loading screen, nor while Shadows is off, which the render thread
        // would not trace. What changes meanwhile is still followed, and
        // the next frame gathered takes it, a moved world origin included.
        // (nor the Avatar Studio's, whose lamps' maps alone are drawn)
        let rt_gather = rt_on && params.shadows && !params.projector_shadows_only;
        let of_a_point = matches!(params.lens.map(|what| what.step), Some(crate::LensStep::Point(_)));
        let whole_poses = params.strobe.is_some_and(|what| what.step.compared());
        if !rt_on || self.rt_made != self.rt_followed {
            // turned off, or another ray tracer: nothing is followed for
            // it, and it starts from nothing
            if std::mem::take(&mut self.rt_gathered) {
                self.records.unwatch_changes();
                self.cull.objects.unwatch();
                self.rt_poses = Default::default();
            }
            self.rt_written.clear();
        }
        if rt_on && !rt_gather {
            self.rt_rebased = rt_shifted;
            // (the palettes' writes, kept as few ranges)
            crate::rt_shadows::merge(&mut self.rt_written);
        }
        self.rt_followed = self.rt_made;
        self.rt_gathered = rt_on;
        let still = self.still_changes();
        let index = self.frames;
        if crate::renderer::profile() {
            if self.recent_work.len() == 3 {
                self.recent_work.pop_front();
            }
            self.recent_work.push_back((index, stats.memory_work, stats.journal_bytes));
        }
        if output.is_none() && capture.is_none() {
            self.window_frame = Some(index);
        }
        self.handed_input = self.frame_began;
        // the video memory free, for frame generation to be made only with
        // room for it (dlss.rs `fg_room_for`): the last complete
        // sample, when its query began and wgpu's bytes allocated as it ran
        // (none without them), no driver call here. Each frame,
        // not only once frame generation is ready: DLSS turned on makes it
        // on its first frame
        #[cfg(all(feature = "dlss", any(target_os = "linux", all(windows, target_arch = "x86_64"))))]
        {
            crate::dlss::fg_memory(self.video_memory.fg_reading());
        }
        if let Some(told) = crate::ON_HANDED.get() {
            told(index);
        }
        // (the last sample, no driver call)
        let memory_free = (capture.is_some() || params.photo_job.is_some())
            .then(|| self.video_memory.free())
            .flatten();
        // (at each frame, as none there means that the memory cannot be read)
        let memory_reported = rt_asked.then(|| self.video_memory.free_reported()).flatten();
        params.exposure_cut = cut_for(&mut self.exposure_cut, params.scene_paused);
        let capture_under_way =
            crate::packet::draws_capture(capture.as_ref(), crate::packet::in_parts(&params)) || params.film_job.is_some();
        let packet = FramePacket {
            output,
            index,
            writes: spent.writes,
            uploads,
            scene: self.scene_gpu(),
            params,
            lists: spent.lists,
            ui,
            outside: std::mem::take(&mut self.outside),
            surface: SurfaceState {
                width: self.size.0,
                height: self.size.1,
                presentation: self.presentation,
                fg_allowed: self.fg_allowed,
                fg_rate: self.fg_rate,
                minimised: self.minimised,
            },
            settings: self.settings,
            hover: hover_due(self.hover_request.take(), &mut self.hover_asked, of_a_point),
            picks: std::mem::take(&mut self.pick_requests),
            drawn: std::mem::take(&mut self.drawn_requests),
            drawn_forgotten: std::mem::take(&mut self.drawn_forgotten),
            capture,
            capture_under_way,
            film_begins,
            memory_free,
            memory_reported,
            rt_sooner: std::mem::take(&mut self.rt_sooner),
            rt_held: self.ray_tracing_held,
            still,
            equirect: self.equirect_request.take(),
            histogram: self.histogram_request.take(),
            thumbnail: self.thumbnail_request.take(),
            second_view: self.second_view.take(),
            present_gate: self.present_gate.take(),
            motion_cut: std::mem::take(&mut self.motion_cut),
            world_shift: std::mem::take(&mut self.world_shift),
            input_at: self.input_at.take(),
            rt: rt_gather.then(|| {
                let mut faces = crate::rt_shadows::Faces::default();
                let free = self.video_memory.read(&self.device);
                crate::rt_shadows::budget_memory(free.map(|m| crate::gpu_alloc::ahead_allowance(m.budget, m.usage)));
                crate::rt_shadows::gather(
                    &mut self.records,
                    &mut self.cull,
                    &self.rt_palettes,
                    &mut self.rt_written,
                    rt_camera,
                    rt_far,
                    rt_shifted,
                    crate::rt_shadows::posed_ceiling(&self.device.limits()),
                    whole_poses,
                    &mut self.rt_poses,
                    &mut faces,
                );
                self.rt_waiting = (faces.waiting, faces.behind);
                std::sync::Arc::new(faces)
            }),
        };
        self.frames += 1;
        let built = t0.elapsed();
        // Reflex by Streamline (Windows): the frame leaves this thread, the
        // end of its simulation, whose start its sleep marked (dlss.rs
        // `win_simulation_end`); before the hand-over's wait for the render
        // thread, which is not the simulation's work. Every frame: its sleep
        // came before the main thread knew whether it would be the window's
        // or a photo drawn offscreen, and a start is never left open (the
        // render thread marks the submit of the window's frames alone)
        #[cfg(all(feature = "dlss", windows, target_arch = "x86_64"))]
        if !self.failed && !self.stalled && !self.lost.get() {
            crate::dlss::win_simulation_end(index as u32);
        }

        // ---- to the backend
        let mut results: [Option<Box<FrameResult>>; 2] = [None, None];
        let mut waited = free_wait;
        let mut gone = false;
        match &mut self.host {
            Host::Inline(backend, _) => results[0] = Some(Box::new(backend.render(packet))),
            Host::Thread { owner, .. } => {
                match owner.submit(Job::Frame(Box::new(packet))) {
                    Ok(s) => {
                        // (added to the wait before the packet: replaced,
                        // the back-pressure counted as the packet's work)
                        waited += s.waited;
                        if let Some(Done::Frame(r)) = s.previous {
                            results[0] = Some(r);
                        }
                    }
                    Err(_) => gone = true,
                }
                // (nor a film's frame: its pixels come back with a later frame)
                let cube_face = matches!(capture, Some(crate::packet::Capture::Snapshot(s)) if s.cube.is_some() || s.more)
                    || matches!(capture, Some(crate::packet::Capture::Film(..)));
                if capture.is_some() && !cube_face && !gone {
                    // the capture is read right after this call; a GPU that
                    // stops answering in it leaves it for a later frame
                    let t = Instant::now();
                    match owner.finish_until(t + CAPTURE_WAIT) {
                        Ok(Some(Done::Frame(r))) => {
                            if r.index != index {
                                log::warn!("capture: frame {} answered for frame {index}", r.index);
                            }
                            results[1] = Some(r);
                        }
                        Ok(_) => {
                            if matches!(capture, Some(crate::packet::Capture::Snapshot(_))) {
                                self.snapshot_sent = true;
                            }
                        }
                        Err(_) => gone = true,
                    }
                    waited += t.elapsed();
                }
            }
        }
        // (the render thread's loop tells it, where there is one)
        if !self.host.threaded()
            && let Some(told) = crate::ON_PRESENTED.get()
        {
            told(index);
        }
        for r in results.into_iter().flatten() {
            self.apply(*r);
        }
        if gone {
            self.fail();
        }

        // ---- statistics: the stores' side is this frame's, the backend's
        // side that of the last frame it finished (counted once)
        let main = stats;
        let fresh = std::mem::take(&mut self.fresh);
        if fresh {
            stats = self.last_stats;
        } else {
            // no result since the last call (first frame, frame after a
            // capture): the last readbacks stay, the timings are not
            // counted twice
            stats = RenderStats {
                video_memory_full: self.last_stats.video_memory_full,
                blend_exact_refused: self.last_stats.blend_exact_refused,
                ray_tracing_aside: self.last_stats.ray_tracing_aside,
                traced: self.last_stats.traced,
                window_refused: self.last_stats.window_refused,
                gpu_ms: self.last_stats.gpu_ms,
                gpu_pixels: self.last_stats.gpu_pixels,
                gpu_photo_ms: self.last_stats.gpu_photo_ms,
                gpu_snapshot: self.last_stats.gpu_snapshot,
                gpu_elements: self.last_stats.gpu_elements,
                shadow: ShadowStats {
                    gpu_ms: self.last_stats.shadow.gpu_ms,
                    ..Default::default()
                },
                gpu_depth: self.last_stats.gpu_depth,
                gpu_ssao: self.last_stats.gpu_ssao,
                gpu_contact: self.last_stats.gpu_contact,
                gpu_traced: self.last_stats.gpu_traced,
                gpu_clouds: self.last_stats.gpu_clouds,
                gpu_far: self.last_stats.gpu_far,
                far_terrain: self.last_stats.far_terrain,
                gpu_soft: self.last_stats.gpu_soft,
                gpu_bloom: self.last_stats.gpu_bloom,
                gpu_exposure: self.last_stats.gpu_exposure,
                gpu_fg: self.last_stats.gpu_fg,
                gpu_effects: self.last_stats.gpu_effects,
                gpu_weather: self.last_stats.gpu_weather,
                occluded: self.last_stats.occluded,
                visible_objects: self.last_stats.visible_objects,
                gpu_cull: self.last_stats.gpu_cull,
                present_mode: self.last_stats.present_mode,
                water_reflection: self.last_stats.water_reflection,
                mirror: self.last_stats.mirror,
                ..Default::default()
            };
        }
        stats.gpu_new = std::mem::take(&mut self.gpu_new);
        stats.gpu_outside = self.gpu_outside.take();
        stats.records_uploaded = main.records_uploaded;
        stats.palettes_uploaded = main.palettes_uploaded;
        stats.cull_uploaded = main.cull_uploaded;
        stats.vertices_uploaded = main.vertices_uploaded;
        stats.journal_bytes = main.journal_bytes;
        stats.memory_work = main.memory_work;
        stats.textures = main.textures;
        stats.texture_bytes = main.texture_bytes;
        stats.texture_pages = main.texture_pages;
        stats.texture_page_bytes = main.texture_page_bytes;
        stats.geometry_bytes = main.geometry_bytes;
        stats.geometry_used = main.geometry_used;
        if crate::renderer::profile() {
            stats.skin_slots = self.geometry.skin_slot_counts().map(|uploads| {
                let counted = &self.cull.last;
                crate::SkinSlotCounts {
                    sequence: counted.seq,
                    draws: counted.skin_jobs,
                    drawn_triangles: counted.skin_triangles,
                    matrices: counted.skin_keys,
                    ..uploads
                }
            });
        }
        stats.records = main.records;
        stats.render_thread = main.render_thread;
        let ms = |d: Duration| d.as_secs_f32() * 1000.0;
        stats.wait_render_ms = ms(waited);
        if stats.render_thread {
            // what the main thread spent: the packet and the hand-over
            stats.packet_ms = ms(t0.elapsed().saturating_sub(waited));
            stats.cpu_encode_ms = stats.packet_ms;
        } else {
            stats.packet_ms = ms(built);
            stats.cpu_encode_ms += stats.packet_ms;
        }
        stats.pace_ms = ms(self.gpu_waited + self.present_paced);
        // the pacing's gate (pacing.rs): this frame's main-thread time, from
        // its input to the hand-over, without the back-pressure; the render
        // thread's and the GPU's of the last frame finished, the swapchain
        // wait left out (the GPU's pace, not work)
        let mut on = None;
        if fresh && let Some(began) = self.frame_began.take() {
            let main = ms(began.elapsed().saturating_sub(waited));
            let render = stats.thread_ms - stats.cpu_phases[0];
            on = Some(self.pace_gate.update(main, render, stats.gpu_ms, Instant::now()));
            self.worked = Some([Some(main), Some(render), stats.gpu_ms]);
        }
        // the bound of the waits after the frame just handed over while a
        // queue drains (pacing.rs): its input and the frames' pace and a
        // quarter. Set before the waits are turned on, so that the first
        // wait once the gate turns on, the longest, is bounded too
        self.pace_until = self
            .handed_input
            .zip(self.pace_gate.period_cap())
            .map(|(began, cap)| began + cap.min(GPU_WAIT));
        self.gpu_frames.set_bound(self.frames.saturating_sub(1), self.pace_until);
        if let Some(on) = on {
            self.gpu_frames.set_active(on);
        }
        stats
    }

    /// The frame being built begins reading its input now (the start of
    /// the viewer's frame): its time to the screen is measured from here.
    pub fn mark_input(&mut self, at: Instant) {
        self.input_at = Some(at);
        self.frame_began = Some(at);
        // the frames' pace while they do not wait for the GPU: the bound of
        // the waits once the gate turns on (pacing.rs)
        let last = self.last_input.replace(at);
        let period = last.map(|last| at.saturating_duration_since(last).as_secs_f32() * 1000.0);
        self.last_frame = period.zip(self.worked.take());
        if let Some(period) = period
            && !self.paced
        {
            self.pace_gate.unpaced_period(period);
        }
    }

    /// What the main thread could have done more in the last frame, had it
    /// lasted `longest`, or as long as it did if that is more: the time that it
    /// slept, less what the other stages need to follow it. `apart`: a part of
    /// its work not to be counted. (Nothing when that frame was not built.)
    pub fn spare_time(&self, longest: Duration, apart: Duration) -> Duration {
        let Some((period, [Some(main), Some(render), gpu])) = self.last_frame else {
            return Duration::ZERO;
        };
        let ms = |d: Duration| d.as_secs_f32() * 1000.0;
        let main = (main - ms(apart)).max(0.0);
        let spare = crate::pacing::spare(period.max(ms(longest)), main, render, gpu.filter(|_| self.paced));
        Duration::try_from_secs_f32(spare / 1000.0).unwrap_or_default()
    }

    /// Once a frame is handed over and the frame limiter has waited, last
    /// before the next frame reads its input, while DLSS frame generation
    /// or Reflex alone runs on sl-ngx's presenter (Linux): the presenter's
    /// pace, until it has taken the last frame handed over for the window
    /// (dlss.rs `present_pace`, counted in the profile's pace), then
    /// Reflex's sleep, with Reflex (dlss.rs `reflex_sleep`); by Streamline
    /// (Windows, frame generation or Reflex alone): Reflex's sleep. The
    /// time it took; nothing without them, on a lost device, or while the
    /// render thread holds a frame.
    pub fn reflex_sleep(&mut self) -> Duration {
        self.present_paced = Duration::ZERO;
        #[cfg(all(feature = "dlss", target_os = "linux"))]
        if !self.failed && !self.stalled && !self.lost.get() {
            let t = Instant::now();
            if let Some(last) = self.window_frame
                && crate::dlss::present_pace(last.wrapping_add(1) as u32)
            {
                self.present_paced = t.elapsed();
            }
            crate::dlss::reflex_sleep();
            return t.elapsed();
        }
        // Windows: Streamline's, with the next frame's index (dlss.rs
        // `win_reflex_sleep`)
        #[cfg(all(feature = "dlss", windows, target_arch = "x86_64"))]
        if !self.failed && !self.stalled && !self.lost.get() {
            let t = Instant::now();
            if crate::dlss::win_reflex_sleep(self.frames as u32) {
                return t.elapsed();
            }
        }
        Duration::ZERO
    }

    /// Once a frame is handed over, before the next one reads its input:
    /// wait until the GPU has finished the frame before it (pacing.rs), at
    /// most until the frame's input is `Gate::period_cap` old, and
    /// [`GPU_WAIT`]. The time it took (nothing when the GPU is not the
    /// limit, or with AURORA_FRAME_PACING=0).
    pub fn wait_for_gpu(&mut self) -> Duration {
        self.gpu_waited = Duration::ZERO;
        self.paced = false;
        if !self.gpu_frames.active() || self.failed || self.stalled || self.lost.get() {
            return Duration::ZERO;
        }
        self.paced = true;
        // the frame handed over last, and the one before it
        let Some(before) = self.frames.checked_sub(2) else {
            return Duration::ZERO;
        };
        let t = Instant::now();
        // a queue left from the gate being off drains over several frames
        let until = self.pace_until.map_or(t + GPU_WAIT, |u| u.min(t + GPU_WAIT));
        if until <= t {
            return Duration::ZERO;
        }
        let news = match &self.host {
            // the render thread waits on the device and sends the news; a
            // timeout is a GPU that fell behind, or a queue that drains:
            // the frames go on, the stall notice is the render thread's
            // (`stalled_for`)
            Host::Thread { .. } => self.gpu_frames.wait_finished(before, until),
            // alone on the device: the wait is this thread's
            Host::Inline(backend, _) => {
                backend.finish_frames_before(before + 1, until);
                Instant::now() < until
            }
        };
        if news {
            // before the bound: the queue has drained
            self.pace_gate.drained();
        }
        self.gpu_waited = t.elapsed();
        self.note_long_wait(before);
        self.gpu_waited
    }

    /// AURORA_PROFILE: a wait for frame `before` far longer than the GPU's
    /// frames, named with what the last frames handed over carried besides
    /// their passes. The GPU's own side, the time outside its passes, is in
    /// the `gpu outside:` lines (gpu_outside.rs, AURORA_PROFILE_FRAMES).
    fn note_long_wait(&mut self, before: u64) {
        let waited = self.gpu_waited.as_secs_f32() * 1000.0;
        let gpu = self.last_stats.gpu_ms.unwrap_or(0.0);
        if !crate::renderer::profile() || !long_gpu_wait(waited, gpu) {
            return;
        }
        let now = Instant::now();
        if now.duration_since(self.wait_lines.0) >= Duration::from_secs(1) {
            self.wait_lines = (now, 0);
        }
        if self.wait_lines.1 >= WAIT_LINES {
            return;
        }
        self.wait_lines.1 += 1;
        let frames: Vec<String> = self
            .recent_work
            .iter()
            .map(|(i, work, journal)| format!("frame {i}: {}, journal {:.0} KB", work.text(), *journal as f64 / 1024.0))
            .collect();
        log::info!(
            "gpu wait: {waited:.1} ms for frame {before} (gpu {gpu:.2} ms a frame); {}",
            frames.join("; ")
        );
    }

    /// Ask for the world position of the opaque surface under a pixel of
    /// the last frame built (depth prepass read-back; None for the sky),
    /// without waiting for it: the request leaves with the next frame, the
    /// render thread copies the texel before it draws that frame, and
    /// [`Self::take_pick`] gives the answer one to three frames later. The
    /// ticket returned names the request.
    pub fn request_pick(&mut self, x: f32, y: f32) -> u64 {
        let ticket = self.pick_ticket;
        self.pick_ticket += 1;
        let (w, h) = self.size;
        if x < 0.0 || y < 0.0 || x >= w as f32 || y >= h as f32 || self.failed {
            self.pick_answers.push((ticket, None));
        } else {
            self.pick_requests.push((ticket, x as u32, y as u32));
        }
        ticket
    }

    /// The answer to a [`Self::request_pick`], once: None while it has not
    /// come back. When the render thread has already finished the frame
    /// handed over, its result is taken in now instead of with the next
    /// hand-over: with a frame cap or vertical sync the render thread is
    /// done long before the next frame starts, and the click is answered
    /// one frame after it was made instead of two.
    pub fn take_pick(&mut self, ticket: u64) -> Option<Option<Vec3>> {
        if !self.pick_answers.iter().any(|(t, _)| *t == ticket) {
            self.collect();
        }
        let i = self.pick_answers.iter().position(|(t, _)| *t == ticket)?;
        let point = self.pick_answers.swap_remove(i).1;
        Some(point.filter(|p| !self.past_real_terrain(*p)))
    }

    /// Take in the result of the frame handed over if the render thread is
    /// done with it, without waiting for it.
    fn collect(&mut self) {
        let Host::Thread { owner, .. } = &mut self.host else {
            return;
        };
        match owner.take_ready() {
            Ok(Some(Done::Frame(r))) => self.apply(*r),
            Ok(_) => {}
            Err(_) => self.fail(),
        }
    }

    /// Give up a [`Self::request_pick`] nobody waits for any more.
    pub fn forget_pick(&mut self, ticket: u64) {
        self.pick_requests.retain(|(t, _, _)| *t != ticket);
        self.pick_answers.retain(|(t, _)| *t != ticket);
    }

    /// Ask what the next frame draws under a pixel: the draw record and
    /// the surface point of the nearest opaque or masked face and of the
    /// nearest blended face in front of it, posed and placed as shown
    /// (a rigged mesh is where the GPU skins it). Nothing waits: the frame
    /// draws its faces once more through a camera narrowed to that pixel
    /// (drawn_pick.rs), and [`Self::take_drawn`] gives the answer a few
    /// frames later. Costs that pass, in that frame only.
    pub fn request_drawn(&mut self, x: f32, y: f32, mode: crate::DrawnMode) -> u64 {
        let ticket = self.pick_ticket;
        self.pick_ticket += 1;
        let (w, h) = self.size;
        if x < 0.0 || y < 0.0 || x >= w as f32 || y >= h as f32 || self.failed {
            self.drawn_answers.push((ticket, Default::default()));
        } else {
            self.drawn_requests.push((ticket, x as u32, y as u32, mode));
        }
        ticket
    }

    /// The answer to a [`Self::request_drawn`], once: None while it has
    /// not come back.
    pub fn take_drawn(&mut self, ticket: u64) -> Option<crate::Drawn> {
        if !self.drawn_answers.iter().any(|(t, _)| *t == ticket) {
            self.collect();
        }
        let i = self.drawn_answers.iter().position(|(t, _)| *t == ticket)?;
        Some(self.drawn_answers.swap_remove(i).1)
    }

    /// The poser's part under the cursor read back since the last call
    /// (part_pick.rs, asked with `FrameParams::part_pick`), with the window
    /// pixel it was read at: 0 when nothing of the subject is there,
    /// a part class otherwise.
    pub fn take_part_pick(&mut self) -> Option<(u32, [u32; 2])> {
        self.collect();
        self.part_pick.take()
    }

    /// Give up a [`Self::request_drawn`] nobody waits for any more: here,
    /// and on the render thread when it has left with a frame.
    pub fn forget_drawn(&mut self, ticket: u64) {
        let held = self.drawn_requests.len() + self.drawn_answers.len();
        self.drawn_requests.retain(|(t, _, _, _)| *t != ticket);
        self.drawn_answers.retain(|(t, _)| *t != ticket);
        if self.drawn_requests.len() + self.drawn_answers.len() == held {
            self.drawn_forgotten.push(ticket);
        }
    }

    /// Like [`Self::request_pick`], waiting for the answer: for the frame in
    /// flight on the render thread, then for everything the GPU has in its
    /// queue (16 to 20 ms in a region that keeps it busy). What a click did
    /// before; kept to compare the two (AURORA_CLICK_PICK).
    pub fn pick_world(&mut self, x: f32, y: f32) -> Option<Vec3> {
        let (w, h) = self.size;
        if x < 0.0 || y < 0.0 || x >= w as f32 || y >= h as f32 || self.failed {
            return None;
        }
        let mut frame = None;
        let mut gone = false;
        let hit = match &mut self.host {
            Host::Inline(backend, _) => backend.pick_world(x, y),
            Host::Thread { owner, .. } => {
                match owner.submit(Job::Pick { x, y }) {
                    Ok(s) => {
                        if let Some(Done::Frame(r)) = s.previous {
                            frame = Some(r);
                        }
                    }
                    Err(_) => gone = true,
                }
                match owner.finish() {
                    Ok(Some(Done::Pick(hit))) => hit,
                    Ok(_) => None,
                    Err(_) => {
                        gone = true;
                        None
                    }
                }
            }
        };
        if let Some(r) = frame {
            self.apply(*r);
        }
        if gone {
            self.fail();
        }
        hit.filter(|p| !self.past_real_terrain(*p))
    }

    /// Like `pick_world` for the hover cursor, without waiting for the GPU:
    /// asks for this pixel in the next frame and returns the last answer
    /// (a few frames old).
    pub fn hover_pick(&mut self, x: f32, y: f32) -> Option<Vec3> {
        let (w, h) = self.size;
        if x < 0.0 || y < 0.0 || x >= w as f32 || y >= h as f32 {
            return None;
        }
        self.hover_request = Some((x as u32, y as u32));
        self.hover_latest.filter(|p| !self.past_real_terrain(*p))
    }

    /// Whether a point read back from the depth is the far terrain's:
    /// nothing there can be pointed at or clicked.
    fn past_real_terrain(&self, p: Vec3) -> bool {
        self.far_pick.as_ref().is_some_and(|(eye, far)| far.covers(*eye, p))
    }

    /// World ray under a pixel of the last frame: origin on the near plane,
    /// unit direction.
    pub fn cursor_ray(&self, x: f32, y: f32) -> Option<(Vec3, Vec3)> {
        crate::pick::pixel_ray(self.last_inv_vp, self.size, x, y)
    }

    /// Camera/axes of the submitted frame, matching particle_vs billboards.
    /// Invert only for a particle click, not on every rendered frame.
    pub fn particle_view(&self) -> (Vec3, Vec3, Vec3) {
        let inv = self.last_view.inverse();
        (
            inv.w_axis.truncate(),
            inv.transform_vector3(Vec3::X).normalize_or(Vec3::X),
            inv.transform_vector3(Vec3::Y).normalize_or(Vec3::Z),
        )
    }

    /// Project a world position to screen pixels (None if behind camera).
    pub fn project(&self, f: &FrameParams, p: Vec3) -> Option<(f32, f32, f32)> {
        // where it is drawn, on the curved planet if any (curvature.rs)
        let p = crate::curvature::Curvature::new(f.camera_pos, f.curvature).bend(p);
        let c = f.proj * f.view * p.extend(1.0);
        if c.w <= 0.01 {
            return None;
        }
        let ndc = c.truncate() / c.w;
        let x = (ndc.x * 0.5 + 0.5) * self.size.0 as f32;
        let y = (0.5 - ndc.y * 0.5) * self.size.1 as f32;
        Some((x, y, c.w))
    }

    pub fn clear_color_default() -> Vec4 {
        Vec4::new(0.03, 0.04, 0.12, 1.0)
    }
}

/// What `Renderer::new` needs of an opened adapter.
struct OpenedDevice {
    device: wgpu::Device,
    queue: wgpu::Queue,
    alim: wgpu::Limits,
    bindless: bool,
    timestamps: bool,
    adapter_specific: bool,
    max_textures: u32,
    ray_tracing: crate::RayTracingSupport,
    /// Reads the driver's fault report at a loss (gpu_diagnostics).
    fault_report: std::sync::Arc<crate::gpu_diagnostics::Recorder>,
}

/// Whether a device ray-traces: `card` has ray queries, the device was
/// `opened` with them, and it is the VR runtime's (`vr`).
fn ray_tracing_support(card: bool, opened: bool, vr: bool) -> crate::RayTracingSupport {
    use crate::RayTracingSupport as Support;
    match (vr, card, opened) {
        (true, ..) => Support::Vr,
        (false, true, true) => Support::Ready,
        (false, true, false) => Support::NotOpened,
        (false, false, _) => Support::Unsupported,
    }
}

/// The blocks of video memory wgpu's allocator carves resources out of
/// (its `Performance` hint: 128 to 256 MB). Anything larger gets a block of
/// its own, given back to the driver the moment it is destroyed; a smaller
/// one only once its whole block is empty. With 16 MB blocks every render
/// target of a 4K window (16 to 64 MB each) has its own: when they shrink
/// (a window behind past its budget pauses its 3D drawing, #1808; a resize)
/// the driver gets their memory back at once. Demo crowd at 3840 x 2054:
/// the driver counted 2,585 MB for 1,772 MB of resources, 2,250 MB with
/// 16 MB blocks, and 2,640 MB against 1,385 MB once the 3D drawing paused;
/// the render thread's resource writes took 0.04 ms more a frame. Texture
/// pages have memory of their own (dedicated.rs), so the cost of a new
/// block under the allocator's lock, which ruled out 64 MB blocks for them,
/// no longer falls on the pages.
const MEMORY_BLOCK: u64 = 16 << 20;

/// Open `adapter` with the features the renderer needs and the optional
/// ones it has; an error when it lacks a needed one or the device fails.
fn open_device(
    adapter: &wgpu::Adapter,
    #[cfg(any(target_os = "linux", target_os = "windows", target_os = "macos"))] xr: Option<&crate::xr_device::Graphics>,
) -> Result<OpenedDevice, RenderError> {
    let afeat = adapter.features();
    let alim = adapter.limits();
    let bindless_feats =
        wgpu::Features::TEXTURE_BINDING_ARRAY | wgpu::Features::SAMPLED_TEXTURE_AND_STORAGE_BUFFER_ARRAY_NON_UNIFORM_INDEXING;
    let bindless = afeat.contains(bindless_feats) && alim.max_binding_array_elements_per_shader_stage >= 64;
    if !bindless {
        return Err(RenderError::Device(crate::adapter_choice::Lack::DescriptorIndexing.message()));
    }
    let mut features = bindless_feats;
    if afeat.contains(wgpu::Features::INDIRECT_FIRST_INSTANCE) {
        features |= wgpu::Features::INDIRECT_FIRST_INSTANCE;
    } else {
        return Err(RenderError::Device(crate::adapter_choice::Lack::FirstInstance.message()));
    }
    // The fragment stage of the world passes reads up to eight storage
    // buffers (the frame group's 9, 16, 24, the night sky's stars in
    // stars.rs, and 49, the long light list of light_list.rs; the records
    // and their fades at the draw distance; the texture pages; and one of
    // the fourth group: the water's gate, the blend order's fronts or the
    // stochastic transparency's), four more than wgpu's downlevel minimum.
    // wgpu gives 29 on Metal, drivers with descriptor indexing far more: say
    // so here rather than fail when the pipelines are made.
    const FRAGMENT_STORAGE_BUFFERS: u32 = 8;
    if alim.max_storage_buffers_per_shader_stage < FRAGMENT_STORAGE_BUFFERS {
        return Err(RenderError::Device(
            crate::adapter_choice::Lack::StorageBuffers {
                found: alim.max_storage_buffers_per_shader_stage,
                needed: FRAGMENT_STORAGE_BUFFERS,
            }
            .message(),
        ));
    }
    // ray tracing (rt_shadows.rs), not with VR: its ray queries from the
    // start, so that turning it on needs no other device
    #[cfg(any(target_os = "linux", target_os = "windows", target_os = "macos"))]
    let vr = xr.is_some();
    #[cfg(not(any(target_os = "linux", target_os = "windows", target_os = "macos")))]
    let vr = false;
    let ray_queries = afeat.contains(crate::rt_shadows::FEATURES);
    if !vr && ray_queries && crate::rt_shadows::wanted_at_open() {
        features |= crate::rt_shadows::FEATURES;
    }
    let timestamps = afeat.contains(wgpu::Features::TIMESTAMP_QUERY);
    if timestamps {
        features |= wgpu::Features::TIMESTAMP_QUERY;
        // GPU time by kind of element (performance panel)
        for f in [
            wgpu::Features::TIMESTAMP_QUERY_INSIDE_ENCODERS,
            wgpu::Features::TIMESTAMP_QUERY_INSIDE_PASSES,
        ] {
            if afeat.contains(f) {
                features |= f;
            }
        }
    }
    // needed for MSAA 8x on HDR targets (adapter-specific sample counts)
    let adapter_specific = afeat.contains(wgpu::Features::TEXTURE_ADAPTER_SPECIFIC_FORMAT_FEATURES);
    if adapter_specific {
        features |= wgpu::Features::TEXTURE_ADAPTER_SPECIFIC_FORMAT_FEATURES;
    }
    // the G-buffer's High precision in 16 normalized bits (renderer.rs
    // `gbuf_format`): asked whatever the settings say, so that Preferences
    // changes the precision on this device
    let gbuf_wide = crate::renderer::gbuf_wide(adapter);
    if gbuf_wide {
        features |= crate::renderer::GBUF_WIDE;
    }
    // (at the sample counts the card draws them at; the format in use is
    // in the renderer's "compiling the pipelines" line)
    log::info!(
        "G-buffer at High precision: {}",
        if gbuf_wide { "16 normalized bits" } else { "16-bit floats" }
    );
    // Debug wireframe and depth-tested edges of selected triangles.
    features |= afeat & (wgpu::Features::POLYGON_MODE_LINE | wgpu::Features::SHADER_BARYCENTRICS);
    // Keep the actual water triangles across the near plane. The portable
    // shader path restores their real depth when hardware clamp is absent.
    let portable_water =
        std::env::var_os("AURORA_DEMO").is_some() && std::env::var("AURORA_DEMO_WATER").is_ok_and(|mode| mode.contains("portable-depth"));
    if afeat.contains(wgpu::Features::DEPTH_CLIP_CONTROL) && !portable_water {
        features |= wgpu::Features::DEPTH_CLIP_CONTROL;
    }
    if afeat.contains(wgpu::Features::PARTIALLY_BOUND_BINDING_ARRAY) {
        features |= wgpu::Features::PARTIALLY_BOUND_BINDING_ARRAY;
    }
    // BC7 texture pages (textures.rs): a quarter of the video memory of
    // RGBA8 for the streamed textures; without it they stay RGBA8
    if afeat.contains(wgpu::Features::TEXTURE_COMPRESSION_BC) {
        features |= wgpu::Features::TEXTURE_COMPRESSION_BC;
    }
    // depth-based stochastic transparency (oit_stochastic.rs): the triangle
    // in the seed of a fragment's mask
    if afeat.contains(wgpu::Features::PRIMITIVE_INDEX) {
        features |= wgpu::Features::PRIMITIVE_INDEX;
    }
    // GPU draw lists (gpu_cull.rs): draw counts written by the GPU
    if afeat.contains(wgpu::Features::MULTI_DRAW_INDIRECT_COUNT) {
        features |= wgpu::Features::MULTI_DRAW_INDIRECT_COUNT;
    }
    // The depth test before the fragment shader that files blended
    // fragments (blend_exact.rs): only what shows is filed
    features |= afeat & crate::blend_exact::EARLY_TEST;
    // and their pass over the screen in one draw
    features |= afeat & crate::blend_exact::TWO_SOURCES;
    // and the places of their haze whole in its target
    features |= afeat & crate::blend_exact::WIDE_RANGE;
    // Aurora's own pipeline cache on disk (pipeline_cache.rs)
    features |= crate::pipeline_cache::feature(afeat);
    // naga's SampleMask built-in fixed on Vulkan (spirv_fix.rs)
    features |= crate::spirv_fix::feature(afeat);
    let in_all_pools = descriptors_in_all_pools(adapter);
    let max_textures = texture_page_limit(&alim, in_all_pools);
    if max_textures < texture_page_limit(&alim, None) {
        log::info!(
            "texture pages: {max_textures}, held to the driver's {} update-after-bind descriptors in all pools",
            in_all_pools.unwrap_or_default()
        );
    }
    // Before the device opens, which is where a driver that dislikes these
    // numbers stops: read back from the crash report (crash/summary.rs).
    log::info!(
        "GPU descriptors: {} in an array, {} sampled per stage, {} in all pools, {max_textures} texture pages",
        alim.max_binding_array_elements_per_shader_stage,
        alim.max_sampled_textures_per_shader_stage,
        in_all_pools.map_or_else(|| "unknown".to_string(), |n| n.to_string()),
    );
    let descriptor = |features: wgpu::Features| wgpu::DeviceDescriptor {
        label: Some("aurora"),
        required_features: features,
        required_limits: alim.clone(),
        experimental_features: if features.contains(crate::rt_shadows::FEATURES) {
            // SAFETY: wgpu's ray queries are experimental (its API may still
            // change). The device takes them on every card that has them, so
            // that ray tracing turns on without a new device; a ray is only
            // traced while that option, itself experimental, is on.
            unsafe { wgpu::ExperimentalFeatures::enabled() }
        } else {
            wgpu::ExperimentalFeatures::disabled()
        },
        memory_hints: wgpu::MemoryHints::Manual {
            suballocated_device_memory_block_size: MEMORY_BLOCK..MEMORY_BLOCK,
        },
        trace: wgpu::Trace::Off,
    };
    // A driver that lists ray queries and does not open with them keeps its
    // card: the device is opened without, and ray tracing is not offered.
    let asked = features;
    // (frame generation opens Vulkan with a second queue for its presents,
    // frame_gen_present.rs; a driver that refuses it opens as usual, and
    // frame generation then presents on wgpu's queue)
    crate::frame_gen_present::device_opening();
    crate::geometry_memory::device_opening();
    // The driver's own report of a loss, for the crash report
    // (gpu_diagnostics): asked for on each way the device opens, where the
    // driver offers it; a device that does not open with it opens without.
    let mut fault = crate::gpu_diagnostics::vulkan::Plan::query(adapter);
    // refused with the fault report (or the geometry's queue, which the same
    // plan asks for): without it first, the second queue and the features
    // kept; a second queue refused without it too leaves it to the one queue,
    // asked for again
    let open = |features: wgpu::Features, fault: &mut crate::gpu_diagnostics::vulkan::Plan| {
        let descriptor = descriptor(features);
        let asked = *fault;
        let two = loop {
            match crate::frame_gen_present::open_with_present_queue(adapter, &descriptor, fault) {
                Some(Err(e)) if fault.asks() => fault.refused(&e),
                two => break two,
            }
        };
        match two {
            Some(Ok(opened)) => return Ok(opened),
            Some(Err(e)) => {
                log::warn!("frame gen: the device does not open with a second queue ({e}): opened with one");
                *fault = asked;
            }
            None => {}
        }
        fault.or_without(|fault| crate::gpu_diagnostics::vulkan::open(adapter, &descriptor, fault))
    };
    // then without ray queries, the fault report asked for again (and given
    // up first again)
    let mut request = |fault: &mut crate::gpu_diagnostics::vulkan::Plan| {
        let asked = *fault;
        match open(features, fault) {
            Err(e) if features.contains(crate::rt_shadows::FEATURES) => {
                log::warn!("the GPU device does not open with ray queries ({e}): opened without them, no ray tracing");
                features.remove(crate::rt_shadows::FEATURES);
                *fault = asked;
                open(features, fault)
            }
            opened => opened,
        }
    };
    #[cfg(any(target_os = "linux", target_os = "windows", target_os = "macos"))]
    let (device, queue) = if let Some(xr) = xr {
        // (with the DLSS extensions when DLSS is set up: xr_device.rs tells
        // dlss.rs, as request_device does below)
        // (refused with the fault report: without it before DLSS, xr_device.rs)
        // (OpenXR makes the device: the geometry's memory grows by copies)
        fault.without_geometry();
        let graphics = xr
            .open(adapter, &descriptor(asked), &mut fault)
            .map_err(|e| RenderError::Device(e.to_string()))?;
        log::info!("OpenXR-compatible viewer graphics device: {}", adapter.get_info().name);
        graphics
    } else if let Some(opened) = crate::dlss::request_device(adapter, &descriptor(asked), alim.clone(), &fault) {
        // (the instance carries the DLSS extensions, dlss.rs)
        opened
    } else {
        request(&mut fault).map_err(RenderError::Device)?
    };
    #[cfg(not(any(target_os = "linux", target_os = "windows", target_os = "macos")))]
    let (device, queue) = request(&mut fault).map_err(RenderError::Device)?;
    let fault_report = crate::gpu_diagnostics::Recorder::new(&device, &fault);
    let ray_queries = ray_queries && features.contains(crate::rt_shadows::FEATURES) == asked.contains(crate::rt_shadows::FEATURES);
    Ok(OpenedDevice {
        device,
        queue,
        alim,
        bindless,
        timestamps,
        adapter_specific,
        max_textures,
        ray_tracing: ray_tracing_support(ray_queries, features.contains(crate::rt_shadows::FEATURES), vr),
        fault_report,
    })
}

/// The start error when the graphics API lists no adapter at all: Metal on
/// macOS, Vulkan elsewhere. It does not say the call failed: an empty list
/// may also be a success with no driver installed.
pub(crate) fn no_adapter_listed() -> &'static str {
    if cfg!(target_os = "macos") {
        "Metal lists no graphics card"
    } else {
        "Vulkan lists no graphics card"
    }
}

/// Size of the largest device-local memory heap (the GPU's own VRAM on a
/// discrete card), read from Vulkan.
#[cfg(not(target_os = "macos"))]
fn detect_vram_mb(adapter: &wgpu::Adapter) -> Option<u64> {
    use ash::vk;
    // SAFETY: the hal adapter is only borrowed for this call; the physical
    // device query does not change any state.
    let hal = unsafe { adapter.as_hal::<wgpu::hal::api::Vulkan>() }?;
    let instance = hal.shared_instance().raw_instance();
    let props = unsafe { instance.get_physical_device_memory_properties(hal.raw_physical_device()) };
    props
        .memory_heaps_as_slice()
        .iter()
        .filter(|h| h.flags.contains(vk::MemoryHeapFlags::DEVICE_LOCAL))
        .map(|h| h.size / (1024 * 1024))
        .max()
}

fn gpu_memory_label(dedicated: Option<u64>, shared: Option<u64>, integrated: bool, fallback_mb: Option<u64>) -> String {
    match (dedicated, shared) {
        (Some(dedicated), Some(shared)) => format!("{dedicated} MB dedicated + {shared} MB shared"),
        (_, None) if integrated => fallback_mb.map_or_else(|| "memory unknown".into(), |mb| format!("{mb} MB video memory")),
        (Some(dedicated), None) => format!("{dedicated} MB dedicated"),
        (None, Some(shared)) => format!("0 MB dedicated + {shared} MB shared"),
        (None, None) => "memory unknown".into(),
    }
}

/// The Vulkan driver's version and limits the viewer statistics report.
#[cfg(not(target_os = "macos"))]
fn vulkan_limits(adapter: &wgpu::Adapter) -> Option<VulkanLimits> {
    use ash::vk;
    // SAFETY: the hal adapter is only borrowed for this call; the physical
    // device query does not change any state.
    let hal = unsafe { adapter.as_hal::<wgpu::hal::api::Vulkan>() }?;
    let shared = hal.shared_instance();
    // SAFETY: as above.
    let limits = unsafe { shared.raw_instance().get_physical_device_properties(hal.raw_physical_device()) }.limits;
    // the highest sample count of a set (each flag is its own count)
    let most = |counts: vk::SampleCountFlags| 1u32 << (31 - counts.as_raw().max(1).leading_zeros());
    Some(VulkanLimits {
        instance_version: shared.instance_api_version(),
        max_samples: most(limits.framebuffer_color_sample_counts & limits.framebuffer_depth_sample_counts),
        texture_units: limits.max_per_stage_descriptor_sampled_images,
        sample_mask_words: limits.max_sample_mask_words,
        color_samples: most(limits.sampled_image_color_sample_counts),
        depth_samples: most(limits.sampled_image_depth_sample_counts),
        integer_samples: most(limits.sampled_image_integer_sample_counts),
    })
}

/// Metal: no Vulkan driver.
#[cfg(target_os = "macos")]
fn vulkan_limits(_adapter: &wgpu::Adapter) -> Option<VulkanLimits> {
    None
}

/// Memory the GPU can use well, read from Metal: the recommended working
/// set of the device (a share of the unified memory on Apple Silicon), the
/// figure the Legacy Viewer reads as `kCGLRPVideoMemoryMegabytes`
/// (indra/llwindow/llopenglview-objc.mm).
#[cfg(target_os = "macos")]
fn detect_vram_mb(adapter: &wgpu::Adapter) -> Option<u64> {
    use objc2_metal::MTLDevice;
    // SAFETY: the hal adapter is only borrowed for this call; reading a
    // device property changes no state.
    let hal = unsafe { adapter.as_hal::<wgpu::hal::api::Metal>() }?;
    let bytes = hal.raw_device().recommendedMaxWorkingSetSize();
    (bytes > 0).then_some(bytes / (1024 * 1024))
}

/// `maxUpdateAfterBindDescriptorsInAllPools`, which bounds the pools of the
/// binding arrays: wgpu keeps it to itself. `None` without the query
/// (a Vulkan 1.0 instance or device) or another backend.
#[cfg(not(target_os = "macos"))]
fn descriptors_in_all_pools(adapter: &wgpu::Adapter) -> Option<u32> {
    use ash::vk;
    // SAFETY: the hal adapter is only borrowed for this call; the physical
    // device queries do not change any state.
    let hal = unsafe { adapter.as_hal::<wgpu::hal::api::Vulkan>() }?;
    let shared = hal.shared_instance();
    let instance = shared.raw_instance();
    let pd = hal.raw_physical_device();
    // vkGetPhysicalDeviceProperties2 is core from Vulkan 1.1 only: ash
    // would panic on the missing entry point of a 1.0 instance.
    // SAFETY: as above.
    let device_version = unsafe { instance.get_physical_device_properties(pd) }.api_version;
    if shared.instance_api_version() < vk::API_VERSION_1_1 || device_version < vk::API_VERSION_1_1 {
        return None;
    }
    // Same structure for VK_EXT_descriptor_indexing and Vulkan 1.2; left
    // at 0 by a driver that has neither.
    let mut indexing = vk::PhysicalDeviceDescriptorIndexingProperties::default();
    let mut properties = vk::PhysicalDeviceProperties2::default().push_next(&mut indexing);
    // SAFETY: as above; the entry point exists (checked just before).
    unsafe { instance.get_physical_device_properties2(pd, &mut properties) };
    Some(indexing.max_update_after_bind_descriptors_in_all_pools)
}

#[cfg(target_os = "macos")]
fn descriptors_in_all_pools(_adapter: &wgpu::Adapter) -> Option<u32> {
    None
}

/// Sets wgpu-hal makes the first descriptor pool of a layout for, as soon
/// as the layout is created (`POOL_MIN_SETS`, wgpu-hal 30
/// src/vulkan/descriptor.rs). Check it again when wgpu is updated.
const WGPU_POOL_MIN_SETS: u32 = 64;

/// A wgpu error for the log. `Error::OutOfMemory` prints as "Out of Memory"
/// alone, and the call that failed is only in its sources: wgpu-core loses
/// the device on most out-of-memory results (`handle_hal_error`), so this
/// line is all that says which call ended the session (#2482). The other
/// errors already carry these lines; this is their layout, which the crash
/// report reads (aurora-viewer crash/summary.rs).
pub(crate) fn error_text(error: &wgpu::Error) -> String {
    use std::fmt::Write as _;
    let mut text = error.to_string();
    if matches!(error, wgpu::Error::OutOfMemory { .. }) {
        let mut source = std::error::Error::source(error);
        let mut indent = 2;
        if source.is_some() {
            text.push_str("\n\nCaused by:");
        }
        while let Some(cause) = source {
            let _ = write!(text, "\n{:indent$}{cause}", "");
            source = cause.source();
            indent += 2;
        }
    }
    text
}

/// Texture pages, the length of the "textures" binding array.
///
/// Binding-array entries have their own limit; they do not consume the
/// ordinary sampled-texture slots used by frame attachments. Their pool
/// does count against `descriptors_in_all_pools`: wgpu-hal sizes it for
/// `WGPU_POOL_MIN_SETS` sets of the layout without checking that total,
/// and a driver may refuse a larger pool. wgpu then loses the device as
/// out of memory. Intel's Windows driver (Iris Xe, 101.7092) allows
/// 1,048,576: 16384 pages made a pool of 1,048,704 and the viewer stopped
/// before the login screen (#1892). The pages are held to what fits.
fn texture_page_limit(limits: &wgpu::Limits, descriptors_in_all_pools: Option<u32>) -> u32 {
    let array = limits.max_binding_array_elements_per_shader_stage.clamp(64, 16384);
    // 0: a driver that did not fill the structure, not a real limit
    match descriptors_in_all_pools.filter(|&n| n > 0) {
        Some(total) => {
            let fit = (total / WGPU_POOL_MIN_SETS).saturating_sub(crate::textures::OTHER_DESCRIPTORS);
            array.min(fit).max(64)
        }
        None => array,
    }
}

/// The size to draw at and whether the window is minimised, for a window
/// now `width` x `height`: 0 x 0 (minimised) keeps the last real size.
fn follow_window(size: (u32, u32), width: u32, height: u32) -> ((u32, u32), bool) {
    if width == 0 || height == 0 {
        (size, true)
    } else {
        ((width, height), false)
    }
}

/// The instance flags for `AURORA_GPU_VALIDATION`'s value. Unset: none.
/// `gpu`: the Khronos layer's GPU-assisted checks too (out-of-bounds buffer
/// and descriptor accesses found by instrumenting the shaders; much slower).
/// Any other value: the layer's core checks, with its synchronization
/// validation, which wgpu-hal turns on whenever the layer offers
/// VK_EXT_validation_features (`vulkan/instance.rs`).
fn gpu_instance_flags(validation: Option<&std::ffi::OsStr>) -> wgpu::InstanceFlags {
    match validation {
        // No VALIDATION_INDIRECT_CALL: wgpu does not apply it to the GPU-culled
        // scene's multi_draw_indexed_indirect_count (cull.wgsl clamps those
        // ranges), and the CPU-built lists are range-checked when pushed.
        None => wgpu::InstanceFlags::empty(),
        Some(value) if value.eq_ignore_ascii_case("gpu") => wgpu::InstanceFlags::advanced_debugging(),
        Some(_) => wgpu::InstanceFlags::debugging(),
    }
}

/// The warning for a Vulkan instance made outside wgpu, which the
/// validation layer does not reach (docs/TESTING.md, *Details*): `None`
/// unless `AURORA_GPU_VALIDATION` asked for the layer, so a validation run
/// says what went unchecked instead of passing silently. It names that
/// instance only: one that finds no GPU is dropped for a plain instance,
/// which the layer does reach.
pub(crate) fn validation_unreached(flags: wgpu::InstanceFlags, instance: &str, instead: &str) -> Option<String> {
    flags.contains(wgpu::InstanceFlags::VALIDATION).then(|| {
        format!(
            "AURORA_GPU_VALIDATION: {instance} is made without the validation layer, so a device opened on it is not checked; to validate, {instead}"
        )
    })
}

/// Don't join the tail of one sky to the start of another. If the
/// first packet was skipped, the next sky face starts the cycle for
/// every view, even if the previous cycle's end was skipped too.
pub(crate) fn carry_sky_start(pending: &mut bool, capture: &mut Option<ProbeCapture>, held: bool) {
    if let Some(c) = capture
        && c.slot == 0
    {
        c.first |= *pending;
        *pending = held && c.first;
    }
}

/// The pixel whose depth the frame is asked. A frame seen from a point of a lens is a
/// hair beside the view: it is not asked for a pointer at rest again, whose answer would
/// go to and fro, and the focus on it with it.
fn hover_due(asked: Option<(u32, u32)>, last: &mut Option<(u32, u32)>, of_a_point: bool) -> Option<(u32, u32)> {
    let again = std::mem::replace(last, asked) == asked;
    asked.filter(|_| !(of_a_point && again))
}

/// The teleport's cut for the frame about to be sent, taken from `pending`:
/// kept past a frame that draws no scene (`FrameParams::scene_paused`), whose
/// picture is not the new place's, so the local exposure starts from the
/// first frame that shows it.
fn cut_for(pending: &mut bool, scene_paused: bool) -> bool {
    !scene_paused && std::mem::take(pending)
}

/// What a frame not built repeats of the last one finished: what the video
/// memory has no room for. All of it: ray tracing aside alone says that the
/// world is drawn, which one without room for the world did not say.
fn memory_said(last: &RenderStats) -> RenderStats {
    RenderStats {
        video_memory_full: last.video_memory_full,
        blend_exact_refused: last.blend_exact_refused,
        ray_tracing_aside: last.ray_tracing_aside,
        traced: last.traced,
        ..Default::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_crowd_can_use_a_smaller_joint_table_without_removing_a_joint() {
        let first = (16 << 20) / std::mem::size_of::<SkinBind>();
        assert_eq!(Renderer::skin_bind_ceiling(first, true), u64::MAX);
        for n in [first + 1, 240_004, 250_071, 262_144] {
            assert_eq!(Renderer::skin_bind_ceiling(n, true), 20 << 20);
            assert_eq!(Renderer::skin_bind_ceiling(n, false), u64::MAX);
        }
        assert_eq!(Renderer::skin_bind_ceiling(262_145, true), 24 << 20);
        for n in [300_000, 360_123, 419_431, 520_042, 800_034, 950_000] {
            let needed = (n * std::mem::size_of::<SkinBind>()) as u64;
            let cap = Renderer::skin_bind_ceiling(n, true);
            assert!((needed..=needed + needed / 4).contains(&cap));
            assert!(cap.is_multiple_of(4 << 20));
        }
    }

    /// A frame not built while the GPU stalls said that ray tracing was
    /// aside, but not that the world had no room either.
    #[test]
    fn a_frame_not_built_repeats_all_that_the_memory_has_no_room_for() {
        let said = |s: &RenderStats| (s.video_memory_full, s.ray_tracing_aside, s.blend_exact_refused, s.traced);
        for (full, aside) in [(false, false), (true, false), (false, true), (true, true)] {
            let last = RenderStats {
                video_memory_full: full,
                ray_tracing_aside: aside,
                blend_exact_refused: aside,
                traced: !aside,
                gpu_ms: Some(8.0),
                ..Default::default()
            };
            let kept = memory_said(&last);
            assert_eq!(said(&kept), said(&last));
            assert_eq!(kept.gpu_ms, None, "no new measure");
        }
    }

    #[test]
    fn a_pointer_at_rest_is_not_asked_of_the_points_of_a_lens() {
        let mut last = None;
        let mut due = |asked, point| hover_due(asked, &mut last, point);
        // a window's frame reads it, at rest too: what is under it may move
        assert_eq!(due(Some((5, 5)), false), Some((5, 5)));
        assert_eq!(due(Some((5, 5)), false), Some((5, 5)));
        assert_eq!(due(Some((5, 5)), true), None);
        assert_eq!(due(Some((9, 5)), true), Some((9, 5)), "it moved");
        assert_eq!(due(Some((9, 5)), true), None);
        assert_eq!(due(None, true), None);
        assert_eq!(due(Some((9, 5)), true), Some((9, 5)), "it comes back");
    }

    #[test]
    fn a_teleports_cut_waits_for_a_frame_that_draws_the_scene() {
        let mut pending = true;
        assert!(!cut_for(&mut pending, true));
        assert!(pending);
        assert!(cut_for(&mut pending, false));
        assert!(!pending);
        assert!(!cut_for(&mut pending, false));
    }

    /// Minimised (0 x 0), the window keeps its last real size and is marked
    /// minimised, so frames stop asking for a swapchain image; restored, it
    /// takes its size back and the mark goes.
    #[test]
    fn a_minimised_window_keeps_its_size_and_is_marked() {
        let size = (1920, 1009);
        assert_eq!(follow_window(size, 0, 0), (size, true));
        assert_eq!(follow_window(size, 0, 600), (size, true));
        assert_eq!(follow_window(size, 1920, 1009), (size, false));
        assert_eq!(follow_window(size, 1280, 720), ((1280, 720), false));
    }

    /// A wait is named when it is long, and long for this GPU.
    #[test]
    fn long_gpu_waits_are_named() {
        assert!(long_gpu_wait(22.0, 6.0));
        assert!(long_gpu_wait(10.0, 0.0), "no GPU time read yet");
        assert!(!long_gpu_wait(9.9, 2.0), "short");
        // a GPU at 12 ms a frame keeps every frame waiting about that long
        assert!(!long_gpu_wait(13.0, 12.0));
        assert!(long_gpu_wait(24.0, 12.0));
    }

    /// Each image the interface writes, at its size and depth.
    #[test]
    fn interface_texture_bytes() {
        let mut delta = egui::TexturesDelta::default();
        assert_eq!(ui_texture_bytes(&delta), 0);
        let image = |w, h| egui::epaint::ImageDelta::full(egui::ColorImage::filled([w, h], egui::Color32::BLACK), Default::default());
        delta.set.insert(egui::TextureId::Managed(1), vec![image(4, 2)].into());
        delta.set.insert(egui::TextureId::Managed(2), vec![image(1, 1), image(2, 2)].into());
        assert_eq!(ui_texture_bytes(&delta), (8 + 1 + 4) * 4);
        // (a delta dropped unapplied fails a debug assertion of epaint)
        delta.clear();
    }

    #[test]
    fn dry_avatars_follow_only_uploaded_headers_in_each_palette() {
        use crate::types::{AVATAR_SNOW, AVATAR_SNOW_MARK, AVATAR_WATER, PALETTE_STRIDE};
        let stride = PALETTE_STRIDE as usize;
        let mut mats = vec![glam::Mat4::IDENTITY.to_cols_array_2d(); 3 * stride];
        let snow = AVATAR_SNOW as usize;
        let water = stride + AVATAR_WATER as usize;
        let mut weather = AvatarWeather::default();
        weather.write(&mats, 0, mats.len());
        assert_eq!(weather.marks(), AvatarMarks::DRY);
        mats[snow][3][3] = AVATAR_SNOW_MARK;
        mats[water][3][3] = AVATAR_SNOW_MARK;
        weather.write(&mats, 0, snow);
        assert_eq!(weather.marks(), AvatarMarks::DRY);
        weather.write(&mats, snow, water + 1);
        assert_eq!(weather.marks(), AvatarMarks::BOTH);
        mats.fill([[0.0; 4]; 4]);
        weather.write(&mats, water, water + 1);
        let snowy = AvatarMarks { water: false, snow: true };
        assert_eq!(weather.marks(), snowy, "another slot still carries snow");
        use BlendClass::*;
        use BlendMaterial::{Palette, Static};
        assert_eq!(weather.blend_class(BlendMaterial::Full, 3, false), Full);
        for class in [Diffuse, Pbr, Legacy] {
            assert_eq!(weather.blend_class(Static(class), 0, false), class);
            assert_eq!(weather.blend_class(Palette(class, 0), 3, false), Full, "snow on this palette");
            assert_eq!(weather.blend_class(Palette(class, 1), 3, false), class);
            assert_eq!(weather.blend_class(Palette(class, 1), 1, false), Full, "short buffer");
            assert_eq!(weather.blend_class(Palette(class, 3), 4, false), Full, "untracked palette");
            assert_eq!(weather.blend_class(Static(class), 0, true), Full, "weather run");
            assert_eq!(weather.blend_class(Palette(class, 1), 3, true), Full, "weather run");
        }
        weather.write(&mats, snow, snow + 1);
        assert_eq!(weather.marks(), AvatarMarks::DRY);
        mats[water][3][3] = AVATAR_SNOW_MARK;
        weather.write(&mats, water, water + 1);
        weather.write(&mats, stride, water);
        let wet = AvatarMarks { water: true, snow: false };
        assert_eq!(weather.marks(), wet, "a partial pose must keep the wet memory");

        // who the marks are for, from what is worn: its anchor, or the first
        // entry of the palette for a body (each plus one)
        use crate::gpu_cull::object_flags::{AVATAR, RIGGED};
        let object = |flags, anchor, binds| CullObject {
            flags,
            anchor,
            binds,
            ..CullObject::NONE
        };
        let marked = (water / stride) as u32;
        let first = |slot: u32| slot * PALETTE_STRIDE + 1;
        for (slot, shows) in [(marked, true), (marked + 1, water / stride + 1 >= weather.marks.len())] {
            assert_eq!(weather.shows(&object(0, first(slot) + 5, 0)), shows, "worn on a bone");
            assert_eq!(weather.shows(&object(RIGGED, first(slot) + 5, 0)), shows, "rigged");
            assert_eq!(weather.shows(&object(AVATAR, 0, first(slot))), shows, "a body");
        }
        assert!(!weather.shows(&object(0, 0, 0)), "nobody's");
        assert!(
            weather.shows(&object(RIGGED, 0, 0)) && weather.shows(&object(AVATAR, 0, 0)),
            "not known yet"
        );
        for class in [Diffuse, Pbr, Legacy] {
            assert_eq!(weather.blend_class(Palette(class, 1), 3, false), Full);
            assert_eq!(weather.blend_class(Palette(class, 0), 3, false), class);
        }
    }

    /// An error and what caused it, as wgpu chains its `ContextError`.
    #[derive(Debug)]
    struct Chained(&'static str, Option<Box<Chained>>);

    impl std::fmt::Display for Chained {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str(self.0)
        }
    }

    impl std::error::Error for Chained {
        fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
            self.1.as_deref().map(|c| c as _)
        }
    }

    #[test]
    fn an_out_of_memory_error_names_the_call_that_failed() {
        let inner = Chained("Not enough memory left.", None);
        let source = Chained("In Device::create_bind_group, label = 'textures'", Some(Box::new(inner)));
        let error = wgpu::Error::OutOfMemory { source: Box::new(source) };
        assert_eq!(
            error_text(&error),
            "Out of Memory\n\nCaused by:\n  In Device::create_bind_group, label = 'textures'\n    Not enough memory left."
        );
    }

    #[test]
    fn a_validation_error_keeps_its_own_text() {
        let error = wgpu::Error::Validation {
            source: Box::new(Chained("not repeated", None)),
            description: "Validation Error\n\nCaused by:\n  In Queue::submit\n".to_owned(),
        };
        assert_eq!(error_text(&error), "Validation Error\n\nCaused by:\n  In Queue::submit\n");
    }

    #[test]
    fn indirect_call_validation_is_left_to_debugging() {
        assert!(!gpu_instance_flags(None).contains(wgpu::InstanceFlags::VALIDATION_INDIRECT_CALL));
        assert!(!gpu_instance_flags(None).contains(wgpu::InstanceFlags::DEBUG));
        assert!(gpu_instance_flags(Some("1".as_ref())).contains(wgpu::InstanceFlags::DEBUG));
    }

    /// `AURORA_GPU_VALIDATION=gpu` adds the layer's GPU-assisted checks; any
    /// other value keeps the core and synchronization ones alone.
    #[test]
    fn gpu_assisted_validation_only_when_asked() {
        let gpu = wgpu::InstanceFlags::GPU_BASED_VALIDATION;
        assert!(gpu_instance_flags(Some("gpu".as_ref())).contains(gpu | wgpu::InstanceFlags::VALIDATION));
        assert!(gpu_instance_flags(Some("GPU".as_ref())).contains(gpu));
        assert!(!gpu_instance_flags(Some("1".as_ref())).contains(gpu));
        assert!(gpu_instance_flags(Some("1".as_ref())).contains(wgpu::InstanceFlags::VALIDATION));
        assert!(!gpu_instance_flags(None).contains(wgpu::InstanceFlags::VALIDATION));
    }

    /// An instance the layer does not reach is named in the log for both
    /// validation values, and never without them.
    #[test]
    fn an_unchecked_instance_is_named_only_under_validation() {
        let named = |value: Option<&str>| {
            validation_unreached(
                gpu_instance_flags(value.map(AsRef::as_ref)),
                "the VR runtime's Vulkan instance",
                "start without VR",
            )
        };
        assert_eq!(named(None), None);
        for value in ["1", "gpu"] {
            let text = named(Some(value)).expect("validation asked for");
            assert!(
                text.contains("the VR runtime's Vulkan instance is made without the validation layer"),
                "{text}"
            );
            assert!(text.ends_with("to validate, start without VR"), "{text}");
        }
    }

    #[test]
    fn memory_summary_reports_distinct_heaps_without_fabricating_a_second_pool() {
        assert_eq!(
            gpu_memory_label(Some(512), Some(7800), true, Some(8312)),
            "512 MB dedicated + 7800 MB shared"
        );
        assert_eq!(gpu_memory_label(None, Some(16_000), true, None), "0 MB dedicated + 16000 MB shared");
        assert_eq!(gpu_memory_label(Some(8192), None, false, Some(8192)), "8192 MB dedicated");
        assert_eq!(gpu_memory_label(Some(16_000), None, true, Some(16_000)), "16000 MB video memory");
        assert_eq!(gpu_memory_label(None, None, false, None), "memory unknown");
    }

    #[test]
    fn bindless_pages_are_not_limited_by_ordinary_texture_slots() {
        let mut limits = wgpu::Limits {
            max_sampled_textures_per_shader_stage: 96,
            max_binding_array_elements_per_shader_stage: 1_000_000,
            ..Default::default()
        };
        assert_eq!(texture_page_limit(&limits, None), 16384);
        limits.max_binding_array_elements_per_shader_stage = 512;
        assert_eq!(texture_page_limit(&limits, None), 512);
    }

    #[test]
    fn texture_pages_fit_the_update_after_bind_pool() {
        let limits = wgpu::Limits {
            max_binding_array_elements_per_shader_stage: 1_048_576,
            ..Default::default()
        };
        // Intel Iris Xe on Windows: 64 sets of the layout fill the total
        let pages = texture_page_limit(&limits, Some(1_048_576));
        assert_eq!(pages, 16382);
        assert!(u64::from(WGPU_POOL_MIN_SETS) * u64::from(pages + crate::textures::OTHER_DESCRIPTORS) <= 1_048_576);
        // NVIDIA (u32::MAX) and RADV (67,108,863): unchanged
        assert_eq!(texture_page_limit(&limits, Some(u32::MAX)), 16384);
        assert_eq!(texture_page_limit(&limits, Some(67_108_863)), 16384);
        // unknown or not filled in: unchanged
        assert_eq!(texture_page_limit(&limits, Some(0)), 16384);
        // a smaller total, and never under the 64 pages of the bindless minimum
        assert_eq!(texture_page_limit(&limits, Some(262_144)), 4094);
        assert_eq!(texture_page_limit(&limits, Some(1000)), 64);
    }

    #[test]
    fn rt_palette_motion_ignores_mask_bits_but_keeps_real_weights() {
        let stride = crate::types::PALETTE_STRIDE as usize;
        let last = stride + crate::types::AVATAR_SNOW as usize - 1;
        let mut palettes = vec![[[3.0; 4]; 4]; 3 * stride];
        palettes[last][2] = [-1.25, 2.5, 0.5, 257.0];
        palettes[last][3] = [0.0, 1.0, 256.0, 16777215.0];
        let mut expected = palettes.clone();
        expected[last][2][3] = 1.0;
        expected[last][3] = [0.0, 1.0, 1.0, 1.0];
        // Slot zero is the bank, two contains movers, three did not fit.
        rt_moving_flags(&mut palettes, [1, 3].into_iter(), 5);
        assert_eq!(palettes, expected);
        palettes[last][2][3] = 0.0;
        palettes[last][3][1] = 257.0;
        rt_moving_flags(&mut palettes, [1].into_iter(), 5);
        expected[last][2][3] = 0.0;
        assert_eq!(palettes, expected);
    }

    #[test]
    fn palette_uploads_keep_the_union_without_filling_gaps_in_held_poses() {
        // The bank, two changes on a held pose, and tails covered by a
        // new and a posed slot. The last new slot is still unsized.
        let mut current = vec![0..10, 23..25, 24..26, 28..29, 34..36, 44..46, 60..62];
        let previous = palette_uploads(&mut current, &[1, 4, 1], &[3, 5, 3, 7], 10, 60, 80, false);
        assert_eq!(current, [0..20, 23..26, 28..29, 30..60]);
        assert_eq!(previous, [30..40, 50..60]);
    }

    #[test]
    fn palette_growth_seeds_the_whole_history_only_on_success() {
        let mut current = vec![12..15, 20..24, 31..32];
        let previous = palette_uploads(&mut current, &[1], &[2, 3, 4], 10, 50, 37, false);
        assert_eq!(current.len(), 1);
        assert_eq!(current[0], 0..37);
        assert_eq!(previous.len(), 1);
        assert_eq!(previous[0], 20..37);

        // No changes left when the retry finally succeeds.
        current.clear();
        let previous = palette_uploads(&mut current, &[], &[], 10, 50, 64, true);
        assert_eq!(current.len(), 1);
        assert_eq!(current[0], 0..50);
        assert_eq!(previous, current);
    }

    #[test]
    fn skin_binds_send_only_the_range_asked_for() {
        // a new mesh at the end of the list, or in the place of one gone
        assert_eq!(skin_binds_range(134..244, 244), 134..244);
        assert_eq!(skin_binds_range(20..54, 244), 20..54);
        // never past the list
        assert_eq!(skin_binds_range(200..300, 244), 200..244);
        assert!(skin_binds_range(300..320, 244).is_empty());
    }
}

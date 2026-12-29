// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/app_settings/shaders/class1/deferred/exposureF.glsl,
//   newview/pipeline.cpp
//     Copyright (C) 2010-2023, Linden Research, Inc.
//     originally LGPL 2.1 only
//   newview/app_settings/settings.xml
//     Copyright (C) Linden Research, Inc. and The Phoenix Firestorm Project, Inc.
//     originally the sources' LICENSE (LGPL 2.1)
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Automatic exposure of skies that are not classic, like the Legacy
//! Viewer's dynamic exposure (LLPipeline::generateLuminance /
//! generateExposure, pipeline.cpp, originally LGPL 2.1): each frame the
//! average luminance of the middle of the scene picks an exposure between
//! 1 / hdr_scale and hdr_scale of the sky (`sqrt(gamma) x 2`), eased towards
//! over about two seconds, and the post pass multiplies Preferences'
//! exposure by it. The Legacy Viewer reduces a 256 x 256 luminance target by
//! its mip chain and reads one texel; here one compute workgroup averages
//! the same grid (`shaders/exposure.wgsl`) and the result is copied into the
//! post pass's uniforms, with no read back to the CPU. Classic skies (probe
//! ambiance 0) get the exposure 1, as there. A truly dark scene stays darker
//! than in the Second Life viewer, on purpose, by the log-average of the same
//! grid, which a lamp entering or leaving the view hardly moves
//! (`shaders/exposure.wgsl` `dark_factor`).

use crate::compute_modules::ComputeModules;
use crate::pipeline_cache::CachedPipelines;
use bytemuck::{Pod, Zeroable};
use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};
use std::time::{Duration, Instant};

/// RenderDynamicExposureCoefficient (settings.xml): the average luminance
/// at which the exposure reaches its lowest value.
pub(crate) const COEFFICIENT: f32 = 0.5;
/// RenderDiffuseLuminanceScale (settings.xml): the weight of everything but
/// the sky in that average.
pub(crate) const DIFFUSE_SCALE: f32 = 0.5;
/// RenderDynamicExposureSpeedError / RenderDynamicExposureSpeedTarget
/// (pipeline.cpp defaults): what is left of a change after that many
/// seconds.
const SPEED_ERROR: f32 = 0.1;
const SPEED_TARGET: f32 = 2.0;
/// The log-average luminance under which a scene is truly dark, and the
/// stops above it over which it stops being (exposure.wgsl `dark_factor`).
const DARK_LOW: f32 = 0.0006;
const DARK_STOPS: f32 = 4.0;
/// The bytes of the state on the GPU (exposure.wgsl `state`).
const STATE_BYTES: u64 = 6 * 4;
/// How often the exposure is read back for the log (to compare with the
/// Legacy Viewer on the grid), and how long after a change of sky.
const LOG_INTERVAL: Duration = Duration::from_secs(30);
const LOG_AFTER_CHANGE: Duration = Duration::from_secs(4);

const IDLE: u8 = 0;
const ENCODED: u8 = 1;
const WAITING: u8 = 2;
const MAPPED: u8 = 3;
const FAILED: u8 = 4;

/// The range of the exposure under a sky (generateExposure without
/// RenderUseExposureSkySettings): [1 / hdr_scale, hdr_scale] on a sky with
/// a probe ambiance whose hdr scale is above 1, else exactly 1.
pub(crate) fn range(tone_mapped: bool, hdr_scale: f32) -> (f32, f32) {
    if tone_mapped && hdr_scale > 1.0 {
        (1.0 / hdr_scale, hdr_scale)
    } else {
        (1.0, 1.0)
    }
}

/// exposure.wgsl `dark_factor`, for the tests.
#[cfg(test)]
fn dark_factor(level: f32, (low, stops): (f32, f32)) -> f32 {
    let t = ((level.max(2.0f32.powi(-13)) / low).log2() / stops).clamp(0.0, 1.0);
    0.4 * 2.5f32.powf(t)
}

/// exposure.wgsl's easing, for the tests.
#[cfg(test)]
fn eased(prev: f32, goal: f32, dt: f32) -> f32 {
    prev + (goal - prev) * (1.0 - (SPEED_ERROR.ln() / SPEED_TARGET * dt).exp())
}

/// exposureF.glsl's target for an average luminance, and Aurora's dark scene
/// term by that average (mirrors the shader, for the tests).
#[cfg(test)]
fn target(average: f32, (lo, hi): (f32, f32)) -> f32 {
    let l = average.clamp(0.0, COEFFICIENT) / COEFFICIENT;
    let t = ((average - 0.003) / (0.015 - 0.003)).clamp(0.0, 1.0);
    let dark = if hi > 1.0 { 0.4 + 0.6 * t * t * (3.0 - 2.0 * t) } else { 1.0 };
    (hi + (lo - hi) * l * l) * dark
}

/// `AURORA_AUTO_EXPOSURE`: `0` off (exposure 1 on every sky), `1` or unset
/// on, `alt` on one second out of two (to compare in the same session).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Override {
    On,
    Off,
    Alternate,
}

impl Override {
    pub(crate) fn parse(v: Option<&str>) -> Override {
        match v.map(str::trim) {
            Some("0") | Some("off") => Override::Off,
            Some("alt") => Override::Alternate,
            _ => Override::On,
        }
    }

    fn from_env() -> Override {
        static ENV: std::sync::OnceLock<Override> = std::sync::OnceLock::new();
        *ENV.get_or_init(|| Override::parse(std::env::var("AURORA_AUTO_EXPOSURE").ok().as_deref()))
    }

    /// Whether the automatic exposure is on at `secs` seconds into the
    /// session.
    fn on(self, secs: u64) -> bool {
        match self {
            Override::On => true,
            Override::Off => false,
            Override::Alternate => secs.is_multiple_of(2),
        }
    }
}

/// `AURORA_EXPOSURE_LOCK=<0.1 to 4>`: the exposure of tone-mapped skies held
/// at that value for this launch, with the automatic exposure on or off, to
/// compare two builds or two settings at the same exposure. Not a number or
/// out of that range: ignored.
fn lock_env(v: Option<&str>) -> Option<f32> {
    let lock: f32 = v?.trim().parse().ok()?;
    (0.1..=4.0).contains(&lock).then_some(lock)
}

fn lock() -> Option<f32> {
    static ENV: std::sync::OnceLock<Option<f32>> = std::sync::OnceLock::new();
    *ENV.get_or_init(|| lock_env(std::env::var("AURORA_EXPOSURE_LOCK").ok().as_deref()))
}

/// `AURORA_EXPOSURE_DARK=mean|level`: a truly dark scene told by its average
/// luminance or by its log-average for this launch, in place of Preferences'
/// ("Steady brightness in dim rooms"). Anything else: Preferences'.
fn steady_env(v: Option<&str>) -> Option<bool> {
    match v?.trim() {
        "mean" => Some(false),
        "level" => Some(true),
        _ => None,
    }
}

/// `AURORA_EXPOSURE_DARK_BAND=<low>,<stops>`: another [`DARK_LOW`] and
/// [`DARK_STOPS`] for this launch, to compare in-world without a build.
fn band_env(v: Option<&str>) -> Option<(f32, f32)> {
    let (low, stops) = v?.split_once(',')?;
    let (low, stops): (f32, f32) = (low.trim().parse().ok()?, stops.trim().parse().ok()?);
    ((0.0002..=1.0).contains(&low) && (0.1..=16.0).contains(&stops)).then_some((low, stops))
}

/// The band of the dark scene's term, or none for the one by the average.
fn dark_band(steady: bool) -> Option<(f32, f32)> {
    static ENV: std::sync::OnceLock<(Option<bool>, Option<(f32, f32)>)> = std::sync::OnceLock::new();
    let (rule, band) = *ENV.get_or_init(|| {
        (
            steady_env(std::env::var("AURORA_EXPOSURE_DARK").ok().as_deref()),
            band_env(std::env::var("AURORA_EXPOSURE_DARK_BAND").ok().as_deref()),
        )
    });
    rule.unwrap_or(steady).then(|| band.unwrap_or((DARK_LOW, DARK_STOPS)))
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct ExposureU {
    a: [f32; 4],
    b: [f32; 4],
    c: [f32; 4],
}

/// Where the whole exposure the tone mapping applies (Preferences' times
/// the automatic one, post.wgsl `exposure`) sits in [`Exposure::state`]:
/// DLSS reads it there (dlss.rs), as NVIDIA's DLSS guide asks of an engine
/// that has its own exposure.
#[cfg_attr(
    not(all(feature = "dlss", any(target_os = "linux", all(windows, target_arch = "x86_64")))),
    allow(dead_code, reason = "DLSS only")
)]
pub(crate) const STATE_WHOLE_OFFSET: u64 = 12;

/// What the frame needs from the automatic exposure.
pub(crate) struct FrameExposure {
    /// The sky is tone mapped (probe ambiance above 0).
    pub(crate) tone_mapped: bool,
    /// "HDR and Emissive" (`RenderSettings::hdr`): off, the exposure is 1
    /// at once, without the easing.
    pub(crate) hdr: bool,
    /// Its hdr scale (`SkyParams::hdr_scale`).
    pub(crate) hdr_scale: f32,
    /// A photo: keep the exposure of the live view.
    pub(crate) hold: bool,
    /// A frame of an offline film, and the film's time since its last one
    /// (`FrameParams::film_dt`): the exposure eases by it, whatever the time
    /// the frame took to draw.
    pub(crate) film_dt: Option<f32>,
    /// "Steady brightness in dim rooms" (`RenderSettings::exposure_steady_dark`).
    pub(crate) steady_dark: bool,
    /// The glow of the last frame is there to add (RenderGlow).
    pub(crate) glow: bool,
    /// Preferences' exposure as the post pass takes it (`PostU::exposure`:
    /// 1 without HDR), for the whole exposure DLSS reads.
    pub(crate) scale: f32,
}

/// How a frame's exposure moved, for the local exposure, which goes by the
/// same clock (local_exposure.rs).
#[derive(Debug, Clone, Copy)]
pub(crate) struct Eased {
    /// The seconds eased over, and the speed (1/s).
    pub(crate) dt: f32,
    pub(crate) speed: f32,
    /// From its target at once, and the last exposure held.
    pub(crate) reset: bool,
    pub(crate) hold: bool,
    /// The most the curve gives under this sky; 0 where it takes nothing
    /// from a bright view that the shadows could be given back: the
    /// automatic exposure off or locked, or a sky without exposure.
    pub(crate) curve_max: f32,
}

pub(crate) struct Exposure {
    layout: wgpu::BindGroupLayout,
    reduce_pipeline: wgpu::ComputePipeline,
    finish_pipeline: wgpu::ComputePipeline,
    params: wgpu::Buffer,
    state: wgpu::Buffer,
    bg: Option<wgpu::BindGroup>,
    last: Option<Instant>,
    start: Instant,
    /// The automatic exposure was off last frame (`AURORA_AUTO_EXPOSURE`).
    was_off: bool,
    /// The last frame measured was a film's: the first of a film, and the
    /// window's first after one, start from their target.
    was_film: bool,
    /// The log's read back: a copy of `state`, its map state, when the next
    /// one is due, and the range it was taken with.
    readback: wgpu::Buffer,
    read_state: Arc<AtomicU8>,
    next_log: Instant,
    range: (f32, f32),
    read_range: (f32, f32),
    /// Whether the shadows could be given something back (`Eased::curve_max`),
    /// now and when the read back was taken.
    gives: bool,
    read_gives: bool,
}

impl Exposure {
    pub(crate) fn new(device: &wgpu::Device) -> Exposure {
        let tex = |binding, sample_type| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::COMPUTE,
            ty: wgpu::BindingType::Texture {
                sample_type,
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        };
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("auto exposure"),
            entries: &[
                tex(0, wgpu::TextureSampleType::Float { filterable: false }),
                tex(1, wgpu::TextureSampleType::Depth),
                tex(2, wgpu::TextureSampleType::Float { filterable: false }),
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 4,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Storage { read_only: false },
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
            ],
        });
        let module = device.create_compute_module(wgpu::ShaderModuleDescriptor {
            label: Some("auto exposure"),
            source: wgpu::ShaderSource::Wgsl(shader_source(device.features().contains(wgpu::Features::SUBGROUP))),
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("auto exposure"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let reduce_pipeline = device.create_compute_pipeline_cached(&wgpu::ComputePipelineDescriptor {
            label: Some("auto exposure reduce"),
            layout: Some(&pipeline_layout),
            module: &module,
            entry_point: Some("cs_exposure_reduce"),
            compilation_options: Default::default(),
            cache: None,
        });
        let finish_pipeline = device.create_compute_pipeline_cached(&wgpu::ComputePipelineDescriptor {
            label: Some("auto exposure finish"),
            layout: Some(&pipeline_layout),
            module: &module,
            entry_point: Some("cs_exposure_finish"),
            compilation_options: Default::default(),
            cache: None,
        });
        let params = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("auto exposure params"),
            size: std::mem::size_of::<ExposureU>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        // the exposure starts at 0: the first update takes its target at
        // once; the whole exposure at 1, for a DLSS frame drawn before the
        // first update, followed by 256 pairs of partial sums (2048 B).
        let mut init = [0.0f32; 6 + 2 * 256];
        init[3] = 1.0;
        let state = wgpu::util::DeviceExt::create_buffer_init(
            device,
            &wgpu::util::BufferInitDescriptor {
                label: Some("auto exposure state"),
                contents: bytemuck::cast_slice(&init),
                usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
            },
        );
        let readback = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("auto exposure read back"),
            size: crate::readback::readback_size(STATE_BYTES),
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let now = Instant::now();
        Exposure {
            layout,
            reduce_pipeline,
            finish_pipeline,
            params,
            state,
            bg: None,
            last: None,
            start: now,
            was_off: false,
            was_film: false,
            readback,
            read_state: Arc::new(AtomicU8::new(IDLE)),
            next_log: now + LOG_AFTER_CHANGE,
            range: (1.0, 1.0),
            read_range: (1.0, 1.0),
            gives: false,
            read_gives: false,
        }
    }

    /// Maps the read back copied this frame, once its commands are
    /// submitted (no wait: the log line comes a few frames later).
    pub(crate) fn after_submit(&mut self) {
        if self.read_state.load(Ordering::Acquire) != ENCODED {
            return;
        }
        self.read_state.store(WAITING, Ordering::Release);
        let state = self.read_state.clone();
        self.readback.map_async(wgpu::MapMode::Read, .., move |r| {
            state.store(if r.is_ok() { MAPPED } else { FAILED }, Ordering::Release);
        });
    }

    /// Logs the exposure the GPU delivered, and copies the next one when
    /// due.
    fn log(&mut self, encoder: &mut wgpu::CommandEncoder, now: Instant) {
        match self.read_state.load(Ordering::Acquire) {
            MAPPED => {
                if let Ok(view) = self.readback.get_mapped_range(..)
                    && let Some(b) = view.get(..STATE_BYTES as usize)
                {
                    let f = |i: usize| f32::from_le_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]]);
                    let (lo, hi) = self.read_range;
                    log::info!(
                        "auto exposure: {:.3} (target {:.3}, average luminance {:.3}, level {:.4}, range {lo:.3} to {hi:.3}, {:.3} stops to give back)",
                        f(0),
                        f(4),
                        f(8),
                        f(16),
                        if self.read_gives {
                            (hi / f(20).max(1e-6)).log2().clamp(0.0, 1.0)
                        } else {
                            0.0
                        }
                    );
                }
                self.readback.unmap();
                self.read_state.store(IDLE, Ordering::Release);
            }
            FAILED => self.read_state.store(IDLE, Ordering::Release),
            IDLE if now >= self.next_log => {
                encoder.copy_buffer_to_buffer(&self.state, 0, &self.readback, 0, STATE_BYTES);
                self.read_state.store(ENCODED, Ordering::Release);
                self.read_range = self.range;
                self.read_gives = self.gives;
                self.next_log = now + LOG_INTERVAL;
            }
            _ => {}
        }
    }

    /// Binds the scene image (resolved, before the tone mapping), its depth
    /// prepass and the glow; again whenever the targets are made anew.
    pub(crate) fn bind(&mut self, device: &wgpu::Device, scene: &wgpu::TextureView, depth: &wgpu::TextureView, glow: &wgpu::TextureView) {
        let view = |binding, v| wgpu::BindGroupEntry {
            binding,
            resource: wgpu::BindingResource::TextureView(v),
        };
        self.bg = Some(device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("auto exposure"),
            layout: &self.layout,
            entries: &[
                view(0, scene),
                view(1, depth),
                view(2, glow),
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: self.params.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: self.state.as_entire_binding(),
                },
            ],
        }));
    }

    /// Updates the exposure from the scene image and copies it to the 4
    /// bytes at `offset` of `post` (the post pass's uniforms, which the
    /// glow, the bloom and the tone mapping read afterwards).
    pub(crate) fn encode(
        &mut self,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        f: &FrameExposure,
        post: &wgpu::Buffer,
        offset: u64,
    ) -> Eased {
        let now = Instant::now();
        let passed = self.last.map_or(0.0, |t| now.duration_since(t).as_secs_f32());
        let dt = f.film_dt.unwrap_or(passed);
        let film = f.film_dt.is_some();
        let turned = !f.hold && film != self.was_film;
        if !f.hold {
            self.last = Some(now);
            self.was_film = film;
        }
        let on = Override::from_env().on(now.duration_since(self.start).as_secs());
        let (lo, hi) = if on { range(f.tone_mapped, f.hdr_scale) } else { (1.0, 1.0) };
        if (lo, hi) != self.range && !f.hold {
            self.range = (lo, hi);
            self.next_log = self.next_log.min(now + LOG_AFTER_CHANGE);
        }
        // an A/B switch shows at once, without the easing; and without HDR
        // there is no exposure to ease (LLPipeline::renderFinalize skips
        // generateExposure): 1 at once
        // (a classic sky, or no HDR, has no exposure to lock: 1 as ever)
        let lock = lock().filter(|_| f.tone_mapped && f.hdr);
        let reset = on == self.was_off || Override::from_env() == Override::Alternate || !f.hdr || lock.is_some() || turned;
        self.was_off = !on;
        let eased = Eased {
            dt,
            speed: -SPEED_ERROR.ln() / SPEED_TARGET,
            reset,
            hold: f.hold,
            curve_max: if on && lock.is_none() && hi > 1.0 { hi } else { 0.0 },
        };
        let Some(bg) = &self.bg else {
            return eased;
        };
        let (low, stops) = dark_band(f.steady_dark).unwrap_or((0.0, 1.0));
        let u = ExposureU {
            a: [dt, DIFFUSE_SCALE, if f.glow { 1.0 } else { 0.0 }, if reset { 1.0 } else { 0.0 }],
            b: [COEFFICIENT, lo, hi, if f.hold { -1.0 } else { eased.speed }],
            c: [f.scale, lock.unwrap_or(0.0), low, stops],
        };
        queue.write_buffer(&self.params, 0, bytemuck::bytes_of(&u));
        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("auto exposure"),
                timestamp_writes: None,
            });
            pass.set_bind_group(0, bg, &[]);
            pass.set_pipeline(&self.reduce_pipeline);
            pass.dispatch_workgroups(16, 16, 1);
            pass.set_pipeline(&self.finish_pipeline);
            pass.dispatch_workgroups(1, 1, 1);
        }
        encoder.copy_buffer_to_buffer(&self.state, 0, post, offset, 4);
        self.gives = eased.curve_max > 0.0;
        if !f.hold {
            self.log(encoder, now);
        }
        eased
    }

    /// The exposure's state on the GPU, the whole exposure at
    /// [`STATE_WHOLE_OFFSET`]: the last frame's when a frame's DLSS reads
    /// it, as the exposure is measured from DLSS's image (renderer.rs).
    pub(crate) fn state(&self) -> &wgpu::Buffer {
        &self.state
    }
}

/// `exposure.wgsl`, switching its 256-thread reduction to `subgroupAdd`
/// (one workgroup barrier instead of nine) when the device supports
/// `Features::SUBGROUP`.
pub(crate) fn shader_source(subgroups: bool) -> std::borrow::Cow<'static, str> {
    const BASE: &str = include_str!("shaders/exposure.wgsl");
    if !subgroups {
        return std::borrow::Cow::Borrowed(BASE);
    }
    const MARKER: &str = "// --- exposure entry ---";
    const SUBGROUP_ENTRY: &str = r#"@compute @workgroup_size(256)
fn cs_exposure_reduce(
    @builtin(workgroup_id) wg: vec3<u32>,
    @builtin(local_invocation_index) li: u32,
    @builtin(subgroup_invocation_id) sg_lane: u32,
    @builtin(subgroup_id) sg_id: u32,
    @builtin(num_subgroups) sg_count: u32,
    @builtin(subgroup_size) sg_size: u32,
) {
    if (p.b.w < 0.0) {
        return;
    }
    let lx = li & 15u;
    let ly = li >> 4u;
    let levels = cell_levels(vec2<u32>(wg.x * SIDE + lx, wg.y * SIDE + ly));
    // A partial subgroup can have inactive lanes in the final reduction.
    if (sg_count * sg_size != 256u) {
        partial[li] = levels;
        reduce_partials(li);
        if (li == 0u) {
            state.partials[wg.y * SIDE + wg.x] = partial[0];
        }
        return;
    }
    let sg_sum = subgroupAdd(levels);
    if (sg_lane == 0u) {
        partial[sg_id] = sg_sum;
    }
    workgroupBarrier();
    if (sg_id != 0u) {
        return;
    }
    var total = vec2<f32>(0.0);
    for (var k = sg_lane; k < sg_count; k += sg_size) {
        total += partial[k];
    }
    let grand = subgroupAdd(total);
    if (sg_lane == 0u) {
        state.partials[wg.y * SIDE + wg.x] = grand;
    }
}

@compute @workgroup_size(256)
fn cs_exposure_finish(
    @builtin(local_invocation_index) li: u32,
    @builtin(subgroup_invocation_id) sg_lane: u32,
    @builtin(subgroup_id) sg_id: u32,
    @builtin(num_subgroups) sg_count: u32,
    @builtin(subgroup_size) sg_size: u32,
) {
    if (p.b.w < 0.0) {
        // the exposure held; Preferences' may still change
        if (li == 0u) {
            state.values[3] = state.values[0] * p.c.x;
        }
        return;
    }
    if (sg_count * sg_size != 256u) {
        partial[li] = state.partials[li];
        reduce_partials(li);
        if (li == 0u) {
            finish_exposure(partial[0]);
        }
        return;
    }
    let sg_sum = subgroupAdd(state.partials[li]);
    if (sg_lane == 0u) {
        partial[sg_id] = sg_sum;
    }
    workgroupBarrier();
    if (sg_id != 0u) {
        return;
    }
    var total = vec2<f32>(0.0);
    for (var k = sg_lane; k < sg_count; k += sg_size) {
        total += partial[k];
    }
    let grand = subgroupAdd(total);
    if (sg_lane == 0u) {
        finish_exposure(grand);
    }
}
"#;
    match BASE.split_once(MARKER) {
        Some((head, _)) => std::borrow::Cow::Owned(format!("{head}{SUBGROUP_ENTRY}")),
        None => std::borrow::Cow::Borrowed(BASE),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The parameters match the shader's `Params` (three vec4), and DLSS
    /// reads the whole exposure where the shader writes it (`state[3]`).
    #[test]
    fn dlss_reads_the_whole_exposure_where_the_shader_writes_it() {
        assert_eq!(std::mem::size_of::<ExposureU>(), 3 * 16);
        assert_eq!(STATE_WHOLE_OFFSET, 3 * 4);
        let shader = include_str!("shaders/exposure.wgsl");
        assert!(shader.contains("c: vec4<f32>,"));
        assert!(shader.contains("state.values[3] = s * p.c.x;"));
        assert!(shader.contains("values: array<f32, 6>,"));
        assert_eq!(STATE_BYTES, 6 * 4);
    }

    #[test]
    fn classic_skies_keep_the_exposure_one() {
        assert_eq!(range(false, 2.0), (1.0, 1.0));
        // a gamma of 0.25 or less gives no range either
        assert_eq!(range(true, 1.0), (1.0, 1.0));
        assert_eq!(range(true, 0.5), (1.0, 1.0));
    }

    #[test]
    fn midday_ranges_from_half_to_twice() {
        // the library Midday: gamma 1, hdr scale sqrt(1) x 2
        let r = range(true, 2.0);
        assert_eq!(r, (0.5, 2.0));
        // a dim scene opens up, a bright one closes down, on a square curve
        assert!((target(0.015, r) - 2.0).abs() < 1e-2);
        assert_eq!(target(COEFFICIENT, r), 0.5);
        assert_eq!(target(10.0, r), 0.5);
        assert!((target(COEFFICIENT * 0.5, r) - 1.625).abs() < 1e-6);
    }

    #[test]
    fn truly_dark_scenes_stay_dark() {
        let r = range(true, 2.0);
        // an Aurora difference: the Legacy Viewer lifts them to 2
        assert!((target(0.002, r) - 0.8).abs() < 1e-3);
        // a dim interior and daylight keep the Legacy Viewer's exposure
        assert!((target(0.02, r) - 1.9976).abs() < 1e-3);
        assert!((target(0.17, r) - (2.0 - 1.5 * 0.1156)).abs() < 1e-3);
        // no exposure to lower on a classic sky
        assert_eq!(target(0.002, range(false, 2.0)), 1.0);
    }

    // a dim room keeps the exposure its light calls for whether its lamp is
    // in view or not; the plaza's level is far above the band, a room with no
    // light under it
    #[test]
    fn a_lamp_leaving_the_view_hardly_moves_a_dim_rooms_exposure() {
        let band = (DARK_LOW, DARK_STOPS);
        let near = |a: f32, b: f32| (a - b).abs() < 2e-3;
        assert!(near(dark_factor(0.0, band), 0.4));
        assert!(near(dark_factor(DARK_LOW, band), 0.4));
        assert!(near(dark_factor(0.0024, band), 0.4 * 2.5f32.powf(0.5)));
        assert!(near(dark_factor(0.0096, band), 1.0));
        assert!(near(dark_factor(3.0, band), 1.0));
        // the log-average with the strip in view and out of it, and what the
        // average made of the same turn
        let steady = dark_factor(0.0042, band) / dark_factor(0.0036, band);
        assert!(steady < 1.08, "{steady}");
        let r = range(true, 2.449);
        let average = target(0.0095, r) / target(0.0045, r);
        assert!(average > 1.5, "{average}");
        let shader = include_str!("shaders/exposure.wgsl");
        assert!(shader.contains("let t = clamp(log2(max(level, LEVEL_FLOOR) / low) / stops, 0.0, 1.0);"));
        assert!(shader.contains("return 0.4 * pow(2.5, t);"));
    }

    #[test]
    fn the_dark_rule_and_its_band_parse() {
        assert_eq!(steady_env(Some("mean")), Some(false));
        assert_eq!(steady_env(Some(" level ")), Some(true));
        for ignored in [None, Some(""), Some("1"), Some("lamp")] {
            assert_eq!(steady_env(ignored), None);
        }
        assert_eq!(band_env(Some("0.003, 2.3")), Some((0.003, 2.3)));
        for ignored in [None, Some("0.003"), Some("0,2"), Some("nan,2"), Some("0.003,0"), Some("a,b")] {
            assert_eq!(band_env(ignored), None, "{ignored:?}");
        }
    }

    // a film's exposure follows its own time: the same however fast its
    // frames are drawn, and in the time the window takes
    #[test]
    fn the_easing_goes_by_the_time_given_whatever_the_steps() {
        let run = |steps: u32, dt: f32| (0..steps).fold(1.0, |e, _| eased(e, 2.4, dt));
        assert!((run(30, 1.0 / 30.0) - run(200, 1.0 / 200.0)).abs() < 1e-3);
        assert!((run(1, 1.0) - run(10, 0.1)).abs() < 1e-3);
        let shader = include_str!("shaders/exposure.wgsl");
        assert!(shader.contains("let step = 1.0 - exp(-p.b.w * p.a.x);"));
    }

    #[test]
    fn lock_takes_a_value_in_its_range_only() {
        assert_eq!(lock_env(None), None);
        assert_eq!(lock_env(Some(" 2.45 ")), Some(2.45));
        assert_eq!(lock_env(Some("0.1")), Some(0.1));
        assert_eq!(lock_env(Some("4")), Some(4.0));
        for refused in ["0", "0.05", "4.5", "-1", "nan", "inf", "on", ""] {
            assert_eq!(lock_env(Some(refused)), None, "{refused}");
        }
        // the shader holds the exposure at it, after its dark scene term
        let shader = include_str!("shaders/exposure.wgsl");
        let dark = shader.find("smoothstep(0.003, 0.015, average)").expect("the dark scene term");
        let held = shader.find("goal = p.c.y;").expect("the lock");
        assert!(held > dark);
    }

    #[test]
    fn override_parses() {
        assert_eq!(Override::parse(None), Override::On);
        assert_eq!(Override::parse(Some("0")), Override::Off);
        assert_eq!(Override::parse(Some(" alt ")), Override::Alternate);
        assert!(Override::Alternate.on(4));
        assert!(!Override::Alternate.on(5));
    }
    #[test]
    fn subgroup_and_portable_exposure_shaders_validate() {
        use naga::valid::{Capabilities, ValidationFlags, Validator};
        let check = |src: &str, caps: Capabilities| {
            let module = naga::front::wgsl::parse_str(src).unwrap_or_else(|e| panic!("{}", e.emit_to_string(src)));
            Validator::new(ValidationFlags::all(), caps)
                .validate(&module)
                .unwrap_or_else(|e| panic!("{}", e.emit_to_string(src)));
        };
        let portable = shader_source(false);
        let subgroup = shader_source(true);
        assert!(subgroup.contains("subgroupAdd"), "subgroup variant must use subgroupAdd");
        check(&portable, Capabilities::empty());
        check(&subgroup, Capabilities::SUBGROUP);
    }

    #[test]
    #[ignore]
    fn subgroup_exposure_matches_portable_on_gpu() {
        let _gpu = crate::test_gpu::lock();
        let instance = wgpu::Instance::default();
        let Ok(adapter) = pollster::block_on(instance.request_adapter(&Default::default())) else {
            eprintln!("no GPU adapter: skipped");
            return;
        };
        if !adapter.features().contains(wgpu::Features::SUBGROUP) {
            eprintln!("adapter lacks SUBGROUP: skipped");
            return;
        }
        let run = |features: wgpu::Features| -> [f32; 6] {
            let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
                required_features: features,
                ..Default::default()
            }))
            .expect("GPU device");
            let (w, h) = (64u32, 64u32);
            let scene = device.create_texture(&wgpu::TextureDescriptor {
                label: Some("exposure test scene"),
                size: wgpu::Extent3d {
                    width: w,
                    height: h,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba32Float,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            });
            let mut pixels = Vec::with_capacity((w * h * 4) as usize);
            for y in 0..h {
                for x in 0..w {
                    pixels.extend_from_slice(&[x as f32 / w as f32, y as f32 / h as f32, 0.25, 1.0]);
                }
            }
            queue.write_texture(
                scene.as_image_copy(),
                bytemuck::cast_slice(&pixels),
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(w * 16),
                    rows_per_image: Some(h),
                },
                wgpu::Extent3d {
                    width: w,
                    height: h,
                    depth_or_array_layers: 1,
                },
            );
            let depth = device.create_texture(&wgpu::TextureDescriptor {
                label: Some("exposure test depth"),
                size: wgpu::Extent3d {
                    width: w,
                    height: h,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Depth32Float,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::RENDER_ATTACHMENT,
                view_formats: &[],
            });
            let glow = device.create_texture(&wgpu::TextureDescriptor {
                label: Some("exposure test glow"),
                size: wgpu::Extent3d {
                    width: 4,
                    height: 4,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba32Float,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            });
            let post = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("exposure test post"),
                size: 16,
                usage: wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            let readback = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("exposure test readback"),
                size: crate::readback::readback_size(STATE_BYTES),
                usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                mapped_at_creation: false,
            });
            let mut exp = Exposure::new(&device);
            exp.bind(
                &device,
                &scene.create_view(&Default::default()),
                &depth.create_view(&Default::default()),
                &glow.create_view(&Default::default()),
            );
            let mut encoder = device.create_command_encoder(&Default::default());
            {
                let _clear = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("clear depth"),
                    color_attachments: &[],
                    depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                        view: &depth.create_view(&Default::default()),
                        depth_ops: Some(wgpu::Operations {
                            load: wgpu::LoadOp::Clear(0.5),
                            store: wgpu::StoreOp::Store,
                        }),
                        stencil_ops: None,
                    }),
                    timestamp_writes: None,
                    occlusion_query_set: None,
                    multiview_mask: None,
                });
            }
            exp.encode(
                &queue,
                &mut encoder,
                &FrameExposure {
                    tone_mapped: true,
                    hdr: true,
                    hdr_scale: 2.0,
                    scale: 1.5,
                    hold: false,
                    glow: false,
                    film_dt: None,
                    steady_dark: true,
                },
                &post,
                0,
            );
            encoder.copy_buffer_to_buffer(&exp.state, 0, &readback, 0, STATE_BYTES);
            queue.submit([encoder.finish()]);
            readback.map_async(wgpu::MapMode::Read, .., |r| r.expect("readback"));
            device.poll(wgpu::PollType::wait_indefinitely()).expect("GPU completion");
            let bytes = readback.get_mapped_range(..).expect("mapped");
            [
                f32::from_le_bytes(bytes[0..4].try_into().expect("f32")),
                f32::from_le_bytes(bytes[4..8].try_into().expect("f32")),
                f32::from_le_bytes(bytes[8..12].try_into().expect("f32")),
                f32::from_le_bytes(bytes[12..16].try_into().expect("f32")),
                f32::from_le_bytes(bytes[16..20].try_into().expect("f32")),
                f32::from_le_bytes(bytes[20..24].try_into().expect("f32")),
            ]
        };
        let portable = run(wgpu::Features::empty());
        let subgroup = run(wgpu::Features::SUBGROUP);
        assert!(portable[2] > 0.05 && portable[2].is_finite(), "{portable:?}");
        for i in 0..portable.len() {
            assert!(
                (portable[i] - subgroup[i]).abs() < 1e-5,
                "field {i}: portable {} vs subgroup {}",
                portable[i],
                subgroup[i]
            );
        }
    }
}

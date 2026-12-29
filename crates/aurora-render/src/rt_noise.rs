//! `AURORA_RT_NOISE=1` (docs/TESTING.md), a measure of the traced lights'
//! speckle: how far, in percent of each light, the dots of the sun's shadow,
//! of the local lights' share, of the bounced light and of the sky's share
//! stand out of their surface, on the pixels whose history has just begun,
//! on those it is young on and on those it has settled on. The shader
//! measures (shaders/rt_noise.wgsl, a pixel of four a frame, after the
//! passes wrote what the shading reads); this reads its sums back a few
//! frames late, without waiting on the GPU, and logs a line every
//! [`REPORT`] frames. The numbers are the viewer's own image's: nothing
//! else changes.

use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};

use bytemuck::{Pod, Zeroable};

use crate::compute_modules::ComputeModules;
use crate::pipeline_cache::CachedPipelines;

/// The copies of the sums (rt_noise.wgsl `SLOTS`), the words of each
/// (`WORDS`) and where the lights' values begin in them (`VALUES`).
const SLOTS: usize = 16;
const WORDS: usize = 96;
/// Where the counts of why the sun's history is short begin (rt_noise.wgsl
/// `WHY`), and what each counts of the pixels measured, "short" being under
/// 12 frames: rt_lights.wgsl `diag_note`'s notes.
const WHY: usize = 80;
const WHY_NAMES: [&str; 11] = [
    "short",
    "short+new",
    "short+surface-moved",
    "short+shadow-moves",
    "short+brought",
    "short+sharp",
    "short+none",
    "surface-moved",
    "shadow-moves",
    "extra-rays",
    "short+held",
];
const VALUES: usize = 48;
/// Where the sun's dark end begins in them (`DARK`), and its unit
/// (`DARK_UNIT`).
const DARK: usize = 56;
const DARK_UNIT: f64 = 256.0;
/// The kinds of shadow it tells apart (`DARK_KINDS`): soft, sharp.
const DARK_KINDS: usize = 2;
const SIGNALS: usize = 4;
const STRIDES: usize = 2;
const AGES: usize = 3;
/// rt_noise.wgsl `SQUARE_UNIT`, `VALUE_UNIT`.
const SQUARE_UNIT: f64 = 16384.0;
const VALUE_UNIT: f64 = 256.0;
const ALL: u64 = (SLOTS * WORDS) as u64;
const NAMES: [&str; SIGNALS] = ["sun", "lamps", "bounce", "sky"];
/// The frames between two lines of the log.
const REPORT: u32 = 30;
const RING: usize = 3;

/// `NoiseMeter::ring` states, as the profile's `Timer`'s.
const FREE: u8 = 0;
const WRITTEN: u8 = 1;
const MAPPING: u8 = 2;
const MAPPED: u8 = 3;

/// `AURORA_RT_NOISE=1`: the meter runs.
pub(crate) fn asked() -> bool {
    std::env::var("AURORA_RT_NOISE").is_ok_and(|v| v.trim() == "1")
}

/// The pass's shader. With `AURORA_RT_LIGHTS_DIAG=rays` the note's third
/// word holds the ray view's note in place of the frame's ray count
/// (rt_shadows.rs `LIGHTS_NOTE_RAYS`): `extra-rays` then counts nothing.
fn source(rays: bool) -> String {
    let source = include_str!("shaders/rt_noise.wgsl");
    if rays {
        source.replace("note.z > 1u,", "false,")
    } else {
        source.to_string()
    }
}

/// The pass's constants (must match `Params` in rt_noise.wgsl).
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct NoiseU {
    size: [u32; 4],
    scale: [f32; 4],
}

/// What the pass reads: the mask the shading reads, the share's history
/// with its frames and its guide, the indirect light's result, its history
/// and the sky's share's, each a traced pixel (None without it).
pub(crate) struct NoiseViews<'a> {
    pub(crate) mask: &'a wgpu::TextureView,
    pub(crate) share: &'a wgpu::TextureView,
    pub(crate) guide: &'a wgpu::TextureView,
    pub(crate) gi: Option<(&'a wgpu::TextureView, &'a wgpu::TextureView, &'a wgpu::TextureView, u32)>,
    pub(crate) black: &'a wgpu::TextureView,
    /// rt_lights.wgsl `diag_note`'s notes (rt_shadows.rs `lights_note`).
    pub(crate) note: &'a wgpu::TextureView,
}

pub(crate) struct NoiseMeter {
    layout: wgpu::BindGroupLayout,
    pipeline: wgpu::ComputePipeline,
    uniform: wgpu::Buffer,
    sums: wgpu::Buffer,
    ring: Vec<(wgpu::Buffer, Arc<AtomicU8>)>,
    next: usize,
    /// The sums of the frames read back since the last line.
    kept: Vec<u64>,
    samples: u32,
    frames: u32,
    frame: u32,
    /// What the bounced light is multiplied by: 1 over its mean, as the
    /// last line found it.
    scale: f32,
}

impl NoiseMeter {
    pub(crate) fn new(device: &wgpu::Device) -> Self {
        let texture = |binding: u32| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::COMPUTE,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: false },
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        };
        let buffer = |binding: u32, ty: wgpu::BufferBindingType| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::COMPUTE,
            ty: wgpu::BindingType::Buffer {
                ty,
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        };
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("rt noise"),
            entries: &[
                buffer(0, wgpu::BufferBindingType::Uniform),
                texture(1),
                texture(2),
                texture(3),
                texture(4),
                texture(5),
                texture(6),
                buffer(7, wgpu::BufferBindingType::Storage { read_only: false }),
                wgpu::BindGroupLayoutEntry {
                    binding: 8,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Uint,
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
            ],
        });
        let module = device.create_compute_module(wgpu::ShaderModuleDescriptor {
            label: Some("rt noise"),
            source: wgpu::ShaderSource::Wgsl(source(crate::rt_shadows::rays_noted()).into()),
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("rt noise"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = device.create_compute_pipeline_cached(&wgpu::ComputePipelineDescriptor {
            label: Some("rt noise"),
            layout: Some(&pipeline_layout),
            module: &module,
            entry_point: Some("cs_noise"),
            compilation_options: Default::default(),
            cache: None,
        });
        let uniform = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("rt noise constants"),
            size: std::mem::size_of::<NoiseU>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let sums = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("rt noise sums"),
            size: ALL * 4,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let ring = (0..RING)
            .map(|_| {
                let b = device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("rt noise readback"),
                    size: crate::readback::readback_size(ALL * 4),
                    usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                });
                (b, Arc::new(AtomicU8::new(FREE)))
            })
            .collect();
        log::warn!("rt noise: on (AURORA_RT_NOISE=1, a measure: the image is the viewer's)");
        NoiseMeter {
            layout,
            pipeline,
            uniform,
            sums,
            ring,
            next: 0,
            kept: vec![0; WORDS],
            samples: 0,
            frames: 0,
            frame: 0,
            scale: 1.0,
        }
    }

    /// Before a frame's pass: the sums of the frames before are mapped or
    /// read; every [`REPORT`] frames, the log's line.
    fn harvest(&mut self) -> Option<String> {
        for (buffer, state) in &self.ring {
            match state.load(Ordering::Acquire) {
                WRITTEN => {
                    state.store(MAPPING, Ordering::Release);
                    let state = state.clone();
                    buffer.slice(..).map_async(wgpu::MapMode::Read, move |r| {
                        state.store(if r.is_ok() { MAPPED } else { FREE }, Ordering::Release);
                    });
                }
                MAPPED => {
                    if let Ok(data) = buffer.slice(..).get_mapped_range() {
                        let mut words = vec![0u32; ALL as usize];
                        bytemuck::cast_slice_mut::<u32, u8>(&mut words).copy_from_slice(&data[..ALL as usize * 4]);
                        add_slots(&mut self.kept, &words);
                        self.samples += 1;
                    }
                    buffer.unmap();
                    state.store(FREE, Ordering::Release);
                }
                _ => {}
            }
        }
        self.frames += 1;
        if self.frames < REPORT || self.samples == 0 {
            return None;
        }
        let read = Reading::of(&self.kept, self.scale);
        // the bounced light is measured against its own mean: the next
        // frames' by this one
        if read.mean[2] > 1e-6 {
            self.scale = (1.0 / read.mean[2]) as f32;
        }
        self.samples = 0;
        self.frames = 0;
        let all = self.kept[WHY].max(1) as f64;
        let why: Vec<String> = WHY_NAMES
            .iter()
            .enumerate()
            .map(|(i, name)| format!("{name} {:.1}", 100.0 * self.kept[WHY + 1 + i] as f64 / all))
            .collect();
        let line = format!("{} why(% of pixels) {}", read.line(), why.join(" "));
        self.kept.iter_mut().for_each(|s| *s = 0);
        Some(line)
    }

    /// After the traced passes of a frame: measures what they left.
    pub(crate) fn encode(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        size: (u32, u32),
        views: NoiseViews<'_>,
    ) {
        if let Some(text) = self.harvest() {
            // (which half `AURORA_RT_AB`'s alternation is in: 1, 2, or 0
            // without it)
            log::info!("{text} ab {}", crate::rt_shadows::ab_marker());
        }
        let (gi, gi_frames, sky_frames, step) = views.gi.unwrap_or((views.black, views.black, views.black, 0));
        queue.write_buffer(
            &self.uniform,
            0,
            bytemuck::bytes_of(&NoiseU {
                size: [size.0, size.1, step, self.frame],
                scale: [self.scale, 0.0, 0.0, 0.0],
            }),
        );
        self.frame = self.frame.wrapping_add(1);
        fn view(binding: u32, v: &wgpu::TextureView) -> wgpu::BindGroupEntry<'_> {
            wgpu::BindGroupEntry {
                binding,
                resource: wgpu::BindingResource::TextureView(v),
            }
        }
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("rt noise"),
            layout: &self.layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: self.uniform.as_entire_binding(),
                },
                view(1, views.mask),
                view(2, views.share),
                view(3, views.guide),
                view(4, gi),
                view(5, gi_frames),
                view(6, sky_frames),
                wgpu::BindGroupEntry {
                    binding: 7,
                    resource: self.sums.as_entire_binding(),
                },
                view(8, views.note),
            ],
        });
        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("rt noise"),
                timestamp_writes: None,
            });
            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(0, &group, &[]);
            pass.dispatch_workgroups(size.0.div_ceil(16), size.1.div_ceil(16), 1);
        }
        let (readback, state) = &self.ring[self.next];
        if state.load(Ordering::Acquire) == FREE {
            encoder.copy_buffer_to_buffer(&self.sums, 0, readback, 0, ALL * 4);
            state.store(WRITTEN, Ordering::Release);
            self.next = (self.next + 1) % RING;
        }
        encoder.clear_buffer(&self.sums, 0, None);
    }
}

/// Adds the slots' copies of the sums (`words`, as rt_noise.wgsl lays them
/// out) into `kept`.
fn add_slots(kept: &mut [u64], words: &[u32]) {
    for slot in words.as_chunks::<WORDS>().0 {
        for (sum, &w) in kept.iter_mut().zip(slot) {
            *sum += u64::from(w);
        }
    }
}

/// What the sums say: each light's noise in percent of it (the bounced
/// light's, of its mean), a pixel away and three away, by its history's
/// age, with the share of the pixels measured of each age and the light's
/// mean.
struct Reading {
    noise: [[[f64; AGES]; STRIDES]; SIGNALS],
    share: [[f64; AGES]; SIGNALS],
    mean: [f64; SIGNALS],
    /// The sun's where little of it arrives, in percent of what the pixel
    /// shows there, and the share of the sun's pixels that are such.
    dark: [[[f64; AGES]; STRIDES]; DARK_KINDS],
    dark_share: [f64; DARK_KINDS],
}

impl Reading {
    /// `scale`: what the bounced light was multiplied by.
    fn of(kept: &[u64], scale: f32) -> Self {
        let mut read = Reading {
            noise: [[[0.0; AGES]; STRIDES]; SIGNALS],
            share: [[0.0; AGES]; SIGNALS],
            mean: [0.0; SIGNALS],
            dark: [[[0.0; AGES]; STRIDES]; DARK_KINDS],
            dark_share: [0.0; DARK_KINDS],
        };
        for s in 0..SIGNALS {
            for k in 0..STRIDES {
                let at = |age: usize| ((s * STRIDES + k) * AGES + age) * 2;
                let all: u64 = (0..AGES).map(|age| kept[at(age) + 1]).sum();
                for age in 0..AGES {
                    let (square, n) = (kept[at(age)] as f64, kept[at(age) + 1] as f64);
                    if n > 0.0 {
                        read.noise[s][k][age] = 100.0 * (square / SQUARE_UNIT / n).sqrt();
                    }
                    if k == 0 && all > 0 {
                        read.share[s][age] = 100.0 * n / all as f64;
                    }
                }
            }
            let (value, n) = (kept[VALUES + s * 2] as f64, kept[VALUES + s * 2 + 1] as f64);
            if n > 0.0 {
                read.mean[s] = value / VALUE_UNIT / n;
            }
        }
        let sun: u64 = (0..AGES).map(|age| kept[age * 2 + 1]).sum();
        for kind in 0..DARK_KINDS {
            let at = |k: usize, age: usize| DARK + ((kind * STRIDES + k) * AGES + age) * 2;
            for k in 0..STRIDES {
                for age in 0..AGES {
                    let (square, n) = (kept[at(k, age)] as f64, kept[at(k, age) + 1] as f64);
                    if n > 0.0 {
                        read.dark[kind][k][age] = 100.0 * (square / DARK_UNIT / n).sqrt();
                    }
                }
            }
            let dark: u64 = (0..AGES).map(|age| kept[at(0, age) + 1]).sum();
            if sun > 0 {
                read.dark_share[kind] = 100.0 * dark as f64 / sun as f64;
            }
        }
        // (the bounced light's mean, in its own units)
        if scale > 0.0 {
            read.mean[2] /= f64::from(scale);
        }
        read
    }

    fn line(&self) -> String {
        let parts: Vec<String> = (0..SIGNALS)
            .map(|s| {
                let ages = |v: [f64; AGES], digits: usize| format!("{:.digits$}/{:.digits$}/{:.digits$}", v[0], v[1], v[2]);
                format!(
                    "{} dots {} blotches {} (pixels {}%, mean {:.3})",
                    NAMES[s],
                    ages(self.noise[s][0], 2),
                    ages(self.noise[s][1], 2),
                    ages(self.share[s], 1),
                    self.mean[s],
                )
            })
            .collect();
        let ages = |v: [f64; AGES]| format!("{:.1}/{:.1}/{:.1}", v[0], v[1], v[2]);
        let kind = |i: usize| {
            format!(
                "dots {} blotches {} (pixels {:.2}%)",
                ages(self.dark[i][0]),
                ages(self.dark[i][1]),
                self.dark_share[i]
            )
        };
        format!(
            "rt noise (% of each light, new/young/settled): {}; sun's dark end (% of what the pixel shows): soft {}, sharp {}",
            parts.join("; "),
            kind(0),
            kind(1),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The slots add up, and the line gives each light's noise in percent
    /// by age, the share of the pixels of each age and the light's mean.
    #[test]
    fn sums_read_as_percent() {
        let mut words = vec![0u32; ALL as usize];
        // the lamps' dots (light 1, a pixel away), in two slots: 1000 new
        // pixels of variance 0.0004 (2 %), 3000 settled of 0.000025 (0.5 %)
        for slot in [0, 9] {
            let w = &mut words[slot * WORDS..(slot + 1) * WORDS];
            let at = |age: usize| (STRIDES * AGES + age) * 2;
            w[at(0)] = (500.0 * 0.0004 * SQUARE_UNIT) as u32;
            w[at(0) + 1] = 500;
            w[at(2)] = (1500.0 * 0.000025 * SQUARE_UNIT) as u32;
            w[at(2) + 1] = 1500;
            w[VALUES + 2] = (2000.0 * 0.75 * VALUE_UNIT) as u32;
            w[VALUES + 3] = 2000;
            // the bounced light: its mean 1 once multiplied by 4
            w[VALUES + 4] = (100.0 * VALUE_UNIT) as u32;
            w[VALUES + 5] = 100;
            // the sun: 400 settled pixels, 40 of them at its dark end with
            // dots a tenth of what they show
            w[2 * 2 + 1] = 200;
            w[DARK + 2 * 2] = (20.0 * 0.01 * DARK_UNIT) as u32;
            w[DARK + 2 * 2 + 1] = 20;
        }
        let mut kept = vec![0; WORDS];
        add_slots(&mut kept, &words);
        let read = Reading::of(&kept, 4.0);
        assert!((read.noise[1][0][0] - 2.0).abs() < 0.01, "{}", read.noise[1][0][0]);
        assert!((read.noise[1][0][2] - 0.5).abs() < 0.01, "{}", read.noise[1][0][2]);
        assert_eq!(read.noise[1][1], [0.0; AGES]);
        assert!((read.share[1][0] - 25.0).abs() < 1e-9);
        assert!((read.share[1][2] - 75.0).abs() < 1e-9);
        assert!((read.mean[1] - 0.75).abs() < 1e-9);
        assert!((read.mean[2] - 0.25).abs() < 1e-9);
        assert!((read.dark[0][0][2] - 10.0).abs() < 0.2, "{}", read.dark[0][0][2]);
        assert!((read.dark_share[0] - 10.0).abs() < 1e-9);
        assert_eq!(read.dark_share[1], 0.0);
        let text = read.line();
        assert!(text.ends_with("; sun's dark end (% of what the pixel shows): soft dots 0.0/0.0/10.0 blotches 0.0/0.0/0.0 (pixels 10.00%), sharp dots 0.0/0.0/0.0 blotches 0.0/0.0/0.0 (pixels 0.00%)"), "{text}");
        assert!(
            text.starts_with("rt noise (% of each light, new/young/settled): sun dots 0.00/0.00/0.00"),
            "{text}"
        );
        assert!(
            text.contains("; lamps dots 2.00/0.00/0.50 blotches 0.00/0.00/0.00 (pixels 25.0/0.0/75.0%, mean 0.750)"),
            "{text}"
        );
    }

    /// `AURORA_RT_LIGHTS_DIAG=rays` writes its own note where the frame's
    /// ray count stands: the meter must not read it as a count.
    #[test]
    fn the_ray_views_note_is_not_counted_as_extra_rays() {
        assert_eq!(source(false).matches("note.z > 1u,").count(), 1);
        assert_eq!(source(true).matches("note.z > 1u,").count(), 0);
        assert_eq!(source(true).len(), source(false).len() - "note.z > 1u,".len() + "false,".len());
    }

    /// The shader's layout is this file's, and what it divides the least
    /// difference by is what that least averages to for noise of size 1:
    /// each of the four differences is a pixel less the mean of two others,
    /// of variance 1.5.
    #[test]
    fn least_of_matches_noise() {
        let source = include_str!("shaders/rt_noise.wgsl");
        assert!(source.contains(&format!("const SLOTS: u32 = {SLOTS}u;")));
        assert!(source.contains(&format!("const WORDS: u32 = {WORDS}u;")));
        assert!(source.contains(&format!("const VALUES: u32 = {VALUES}u;")));
        assert!(source.contains("const LEAST_OF: vec3<f32> = vec3<f32>(0.788, 0.543, 0.418);"));
        assert_eq!(VALUES, SIGNALS * STRIDES * AGES * 2);
        assert!(source.contains(&format!("const DARK: u32 = {DARK}u;")));
        assert!(source.contains(&format!("const DARK_UNIT: f32 = {DARK_UNIT:.1};")));
        assert_eq!(DARK, VALUES + SIGNALS * 2);
        assert!(source.contains(&format!("const DARK_KINDS: u32 = {DARK_KINDS}u;")));
        assert_eq!(WHY, DARK + DARK_KINDS * STRIDES * AGES * 2);
        assert_eq!(WORDS, WHY + 16);
        // a pixel and its eight neighbours, of normal noise by a fixed
        // sequence (Box-Muller over a PCG hash)
        let mut state = 7u32;
        let mut uniform = move || {
            state = state.wrapping_mul(747796405).wrapping_add(2891336453);
            let w = ((state >> ((state >> 28) + 4)) ^ state).wrapping_mul(277803737);
            f64::from(((w >> 22) ^ w) >> 8) / 16777216.0
        };
        let mut normal = move || {
            let (a, b) = (uniform().max(1e-12), uniform());
            (-2.0 * a.ln()).sqrt() * (std::f64::consts::TAU * b).cos()
        };
        let mut least = [0.0f64; 3];
        let runs = 200_000;
        for _ in 0..runs {
            let centre = normal();
            let mut low = f64::MAX;
            for side in 0..4 {
                let apart = centre - 0.5 * (normal() + normal());
                low = low.min(apart * apart);
                if side >= 1 {
                    least[side - 1] += low;
                }
            }
        }
        for (found, expected) in least.iter().zip([0.788, 0.543, 0.418]) {
            let mean = found / f64::from(runs);
            assert!((mean - expected).abs() < 0.02, "{mean} against {expected}");
        }
    }
}

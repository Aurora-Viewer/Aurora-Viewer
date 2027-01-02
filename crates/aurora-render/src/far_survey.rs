//! Far terrain's surveys (Aurora's own): squares of land drawn straight from
//! above while they are loaded, for the far terrain to draw later from what
//! was seen instead of the world map's picture.
//!
//! The ground first, then what stands on it cut at several heights: what
//! hangs in the air (a sign, a skybox) only shows in the high cuts, with
//! nothing under it in the low ones (the viewer's far_terrain/survey.rs
//! decides). See-through faces (a lake's water, glass) are kept apart, the
//! topmost over each pixel of a cut, to be laid over what is under them. The
//! pictures are read back without waiting for the GPU, as the
//! thumbnails are (thumbnail.rs), and sent to whoever asked.

use crate::pipeline_cache::CachedPipelines;
use crate::types::{DrawCmd, DrawIndexedIndirect};
use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::mpsc::Sender;

/// Pixels along a survey's side.
pub const PIXELS: u32 = 128;
/// How far over the ground each layer is cut (m). Each about twice the one
/// before, so that what stands is told from what hangs over it
/// (`far_terrain/survey.rs`, `standing`); the last is how high the pictures
/// go: a sky platform up to 450 m over the land shows, as on the grid's own
/// map, what is higher does not (human choice, 2026-12-15).
pub const CUTS: [f32; 6] = [12.0, 24.0, 48.0, 96.0, 192.0, 450.0];
/// Every cut drawn (`Survey::cuts`).
pub const ALL_CUTS: u8 = (1 << CUTS.len()) - 1;
/// The lowest cut alone, always drawn: where `Survey::cuts` starts.
pub const FIRST_CUT: u8 = 1;

/// The cuts (a bit each, `Survey::cuts`) that something reaching from `low`
/// to `high` (m) adds to: those it shows in more than in the cut below.
/// `base`: the lowest and highest the ground (or the sea) may be under it.
/// A cut nothing adds to is the one below it again, and is not drawn. The
/// lowest cut is not told here: it is always drawn.
pub fn cuts_reached(base: [f32; 2], low: f32, high: f32) -> u8 {
    (1..CUTS.len())
        .filter(|&k| high > base[0] + CUTS[k - 1] && low <= base[1] + CUTS[k])
        .fold(0, |mask, k| mask | 1 << k)
}

/// The ground, then the cuts.
const LAYERS: u32 = 1 + CUTS.len() as u32;
/// What a pixel with nothing holds.
const NOTHING: f32 = -1.0e9;
/// Surveys in flight at once: past it one is dropped (asked again later).
const IN_FLIGHT: usize = 2;
/// A heights' row (4 bytes a pixel) is a multiple of 256 bytes as it is, so
/// is a colours'.
const ROW: u32 = PIXELS * 4;
const _: () = assert!(ROW.is_multiple_of(256));

/// A square to survey: what is drawn, and who to tell.
#[derive(Clone)]
pub struct Survey {
    /// South-west corner (region m) and side (m).
    pub corner: [f32; 2],
    pub size: f32,
    /// The lowest and highest of what is drawn (m).
    pub range: [f32; 2],
    pub water: f32,
    /// A floor of the sky instead of the ground: its bottom (m) and how high
    /// each of its layers is (m). The cuts are then those layers, each
    /// showing the highest of what stands between where the ground's picture
    /// ends (the last of `CUTS` over the ground, or the floor's bottom if
    /// that is higher) and its own top. A floor has fewer layers than there
    /// are cuts: `cuts` names those drawn.
    pub slab: Option<[f32; 2]>,
    pub terrain: Vec<DrawCmd>,
    pub terrain_pbr: Vec<DrawCmd>,
    pub objects: Vec<DrawCmd>,
    /// The blended faces of `objects` again, for their see-through parts.
    pub see_through: Vec<DrawCmd>,
    /// The cuts to draw, a bit each (`FIRST_CUT`, `cuts_reached`): one that
    /// nothing adds to takes the picture of the cut below it.
    pub cuts: u8,
    pub tag: u64,
    pub reply: Sender<Picture>,
}

impl std::fmt::Debug for Survey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Survey")
            .field("tag", &self.tag)
            .field("objects", &self.objects.len())
            .finish_non_exhaustive()
    }
}

/// A survey read back: rows of `PIXELS`, the first one the north edge.
pub struct Picture {
    pub tag: u64,
    pub water: f32,
    /// The ground, then each of `CUTS`.
    pub layers: Vec<Layer>,
}

#[derive(Clone)]
pub struct Layer {
    /// sRGB colours; alpha 0 where nothing was drawn, or where the texture is
    /// still loading.
    pub rgba: Vec<u8>,
    /// Heights (m), far under everything where nothing was drawn.
    pub heights: Vec<f32>,
    /// A cut's (none for the ground): the topmost see-through face over what
    /// stands in it, sRGB; alpha its opacity (0 none, 254 at most), 255 where
    /// its texture is still loading.
    pub veil: Vec<u8>,
}

/// How long after a pipeline thread that failed the next one is started.
const PIPELINES_AGAIN: std::time::Duration = std::time::Duration::from_secs(5);

/// Where a thread making something stands, read from its channel.
enum Built<T> {
    Made(T),
    Building,
    /// It ended without sending anything.
    Lost,
}

fn built<T>(rx: &std::sync::mpsc::Receiver<T>) -> Built<T> {
    use std::sync::mpsc::TryRecvError;
    match rx.try_recv() {
        Ok(made) => Built::Made(made),
        Err(TryRecvError::Empty) => Built::Building,
        Err(TryRecvError::Disconnected) => Built::Lost,
    }
}

/// What the shader goes by for a cut (far_survey.wgsl, `survey`).
fn cut_uniform(k: usize, cut: f32, slab: Option<[f32; 2]>, water: f32) -> [f32; 4] {
    match slab {
        Some([bottom, layer]) => [bottom + layer * (k + 1) as f32, water, bottom, CUTS[CUTS.len() - 1]],
        None => [cut, water, 0.0, 0.0],
    }
}

const ENCODED: u8 = 0;
const WAITING: u8 = 1;
const MAPPED: u8 = 2;
const FAILED: u8 = 3;

struct Flight {
    buffer: wgpu::Buffer,
    tag: u64,
    water: f32,
    cuts: u8,
    reply: Sender<Picture>,
    state: Arc<AtomicU8>,
}

struct Pipelines {
    terrain: wgpu::RenderPipeline,
    terrain_pbr: wgpu::RenderPipeline,
    objects: wgpu::RenderPipeline,
    see_through: wgpu::RenderPipeline,
}

struct Targets {
    colors: wgpu::Texture,
    heights: wgpu::Texture,
    veils: wgpu::Texture,
    depth: wgpu::TextureView,
    cut_groups: Vec<wgpu::BindGroup>,
    /// A cut's, with its own heights to see over (`veil_layout`).
    veil_groups: Vec<wgpu::BindGroup>,
    indirect: wgpu::Buffer,
}

pub(crate) struct Surveyor {
    cut_layout: wgpu::BindGroupLayout,
    veil_layout: wgpu::BindGroupLayout,
    cuts: wgpu::Buffer,
    targets: Option<Targets>,
    pipelines: Option<Pipelines>,
    building: Option<std::sync::mpsc::Receiver<Pipelines>>,
    /// When the pipelines' thread last failed (not started, or ended without
    /// them): the next one waits `PIPELINES_AGAIN`.
    failed: Option<std::time::Instant>,
    /// The last survey drawn: a frame drawn twice (a photo's tiles) surveys once.
    last: u64,
    flights: Vec<Flight>,
}

pub(crate) const COLOR: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;
pub(crate) const HEIGHT: wgpu::TextureFormat = wgpu::TextureFormat::R32Float;

/// The optional shader paths of the surveys (shader_paths.rs): every one
/// but the settings' (`ShaderPaths::SETTINGS`).
fn survey_paths() -> crate::shader_paths::ShaderPaths {
    use crate::shader_paths::ShaderPaths;
    ShaderPaths::SCREEN | ShaderPaths::PROBE | ShaderPaths::MIRROR | ShaderPaths::WATER_FX | ShaderPaths::WEATHER | ShaderPaths::DEBUG
}

/// The scene's shaders with the surveys' behind them.
pub(crate) fn shader_source(features: wgpu::Features) -> String {
    format!(
        "{}\n{}\n{}\n{}",
        // (drawn without light: none of the settings' optional paths, the
        // soft and sun shadows and the ray tracer's; the frame's paths kept)
        crate::renderer::common_shader_for(survey_paths()),
        survey_paths().apply(&crate::object_shader_source(features)),
        crate::env_shader_source(features),
        include_str!("shaders/far_survey.wgsl"),
    )
}

fn picture(device: &wgpu::Device, label: &str, format: wgpu::TextureFormat, layers: u32, extra: wgpu::TextureUsages) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d {
            width: PIXELS,
            height: PIXELS,
            depth_or_array_layers: layers,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | extra,
        view_formats: &[],
    })
}

fn layer(texture: &wgpu::Texture, index: u32) -> wgpu::TextureView {
    texture.create_view(&wgpu::TextureViewDescriptor {
        dimension: Some(wgpu::TextureViewDimension::D2),
        base_array_layer: index,
        array_layer_count: Some(1),
        ..Default::default()
    })
}

/// What a survey is drawn with: the scene's groups and buffers, and the
/// uniforms of its own view.
pub(crate) struct Scene<'a> {
    pub frame: &'a wgpu::BindGroup,
    pub records: &'a wgpu::BindGroup,
    pub textures: &'a wgpu::BindGroup,
    pub vertices: &'a wgpu::Buffer,
    pub skin: &'a wgpu::Buffer,
    pub indices: &'a wgpu::Buffer,
    /// Indices in `indices`, which no draw goes past.
    pub index_limit: u32,
    pub record_slots: usize,
}

impl Surveyor {
    pub fn new(device: &wgpu::Device) -> Surveyor {
        let uniform = wgpu::BindGroupLayoutEntry {
            binding: 0,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        };
        let heights = |binding| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: false },
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        };
        let cut_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("far survey"),
            entries: &[uniform, heights(1)],
        });
        // (the cut's own heights too: read by the see-through pass, written
        // by the one before it)
        let veil_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("far survey see-through"),
            entries: &[uniform, heights(1), heights(2)],
        });
        Surveyor {
            cut_layout,
            veil_layout,
            cuts: device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("far survey cuts"),
                size: 256 * CUTS.len() as u64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }),
            targets: None,
            pipelines: None,
            building: None,
            failed: None,
            last: 0,
            flights: Vec::new(),
        }
    }

    fn make_targets(&self, device: &wgpu::Device, draws: usize) -> Targets {
        use wgpu::TextureUsages as U;
        let colors = picture(device, "far survey colours", COLOR, LAYERS, U::COPY_SRC);
        let heights = picture(device, "far survey heights", HEIGHT, LAYERS, U::COPY_SRC | U::TEXTURE_BINDING);
        let veils = picture(device, "far survey see-through", COLOR, CUTS.len() as u32, U::COPY_SRC);
        let depth = picture(
            device,
            "far survey depth",
            crate::renderer::DEPTH_FORMAT,
            1,
            U::TRANSIENT_ATTACHMENT,
        );
        let ground = layer(&heights, 0);
        let group = |k: u64, layout: &wgpu::BindGroupLayout, own: Option<&wgpu::TextureView>| {
            let cut = wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                    buffer: &self.cuts,
                    offset: 256 * k,
                    size: std::num::NonZeroU64::new(16),
                }),
            };
            let ground = wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::TextureView(&ground),
            };
            let entries: Vec<wgpu::BindGroupEntry> = match own {
                Some(own) => vec![
                    cut,
                    ground,
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: wgpu::BindingResource::TextureView(own),
                    },
                ],
                None => vec![cut, ground],
            };
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("far survey"),
                layout,
                entries: &entries,
            })
        };
        let cut_groups = (0..CUTS.len() as u64).map(|k| group(k, &self.cut_layout, None)).collect();
        let veil_groups = (0..CUTS.len() as u64)
            .map(|k| group(k, &self.veil_layout, Some(&layer(&heights, k as u32 + 1))))
            .collect();
        Targets {
            depth: depth.create_view(&Default::default()),
            colors,
            heights,
            veils,
            cut_groups,
            veil_groups,
            indirect: device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("far survey draws"),
                size: (draws.max(256).next_power_of_two() * std::mem::size_of::<DrawIndexedIndirect>()) as u64,
                usage: wgpu::BufferUsages::INDIRECT | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }),
        }
    }

    /// Made on a thread of its own: no survey until they are there.
    fn follow_pipelines(&mut self, device: &wgpu::Device, layouts: [&wgpu::BindGroupLayout; 3]) -> bool {
        if self.pipelines.is_some() {
            return true;
        }
        match self.building.as_ref().map(built) {
            Some(Built::Made(made)) => {
                self.pipelines = Some(made);
                self.building = None;
                return true;
            }
            // (one thread at a time: none started while one compiles)
            Some(Built::Building) => return false,
            // a thread that ended without its pipelines (it panicked): another
            // is started, later, or no survey would ever be drawn again
            Some(Built::Lost) => {
                log::error!("far survey: its pipeline thread ended without its pipelines");
                self.building = None;
                self.failed = Some(std::time::Instant::now());
                return false;
            }
            None => {}
        }
        if self.failed.is_some_and(|t| t.elapsed() < PIPELINES_AGAIN) {
            return false;
        }
        let (tx, rx) = std::sync::mpsc::sync_channel(1);
        let (device, cut, veil) = (device.clone(), self.cut_layout.clone(), self.veil_layout.clone());
        let [frame, records, textures] = layouts.map(Clone::clone);
        let cache = crate::pipeline_cache::capture(&device);
        let spawned = std::thread::Builder::new().name("aurora-far-survey".into()).spawn(move || {
            let _cache = crate::pipeline_cache::enter(&cache);
            let _ = tx.send(make_pipelines(&device, [&frame, &records, &textures, &cut, &veil]));
        });
        match spawned {
            Ok(_) => self.building = Some(rx),
            // (its receiver not kept: it would read as a thread still at work)
            Err(e) => {
                log::error!("far survey: cannot start its pipeline thread: {e}");
                self.failed = Some(std::time::Instant::now());
            }
        }
        false
    }

    /// Whether `survey` can be drawn this frame (the caller then writes its
    /// view's uniforms and calls `encode`).
    pub fn ready(&mut self, device: &wgpu::Device, layouts: [&wgpu::BindGroupLayout; 3], survey: &Survey) -> bool {
        let ready = self.follow_pipelines(device, layouts);
        ready && survey.tag != self.last && self.flights.len() < IN_FLIGHT
    }

    pub fn encode(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        survey: &Survey,
        scene: &Scene<'_>,
    ) {
        self.last = survey.tag;
        let args: Vec<DrawIndexedIndirect> = survey
            .terrain
            .iter()
            .chain(&survey.terrain_pbr)
            .chain(&survey.objects)
            .chain(&survey.see_through)
            .map(|c| {
                let mut d = DrawIndexedIndirect::from(c);
                crate::gpu_cull::bound_cpu_draw(&mut d, scene.index_limit, scene.record_slots);
                d
            })
            .collect();
        let stride = std::mem::size_of::<DrawIndexedIndirect>() as u64;
        let bytes = args.len() as u64 * stride;
        if self.targets.as_ref().is_none_or(|t| t.indirect.size() < bytes) {
            let (targets, refused) = crate::gpu_alloc::scoped(device, || self.make_targets(device, args.len()));
            if refused {
                log::warn!("far survey: refused by the video memory");
                return;
            }
            self.targets = Some(targets);
        }
        let readback = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("far survey readback"),
            size: crate::readback::readback_size(u64::from(ROW * PIXELS) * u64::from(LAYERS * 2 + CUTS.len() as u32)),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let (Some(t), Some(pipes)) = (&self.targets, &self.pipelines) else {
            return;
        };
        queue.write_buffer(&t.indirect, 0, bytemuck::cast_slice(&args));
        for (k, cut) in CUTS.iter().enumerate() {
            queue.write_buffer(
                &self.cuts,
                256 * k as u64,
                bytemuck::bytes_of(&cut_uniform(k, *cut, survey.slab, survey.water)),
            );
        }
        let ranges = {
            let (a, b, c, d) = (
                survey.terrain.len(),
                survey.terrain_pbr.len(),
                survey.objects.len(),
                survey.see_through.len(),
            );
            [(0, a), (a, b), (a + b, c), (a + b + c, d)].map(|(first, n)| (first as u64 * stride, n as u32))
        };
        for index in 0..LAYERS {
            // (a cut nothing adds to: not drawn, `read` gives it the cut
            // below)
            if index > 0 && survey.cuts & 1 << (index - 1) == 0 {
                continue;
            }
            let (color, height) = (layer(&t.colors, index), layer(&t.heights, index));
            let clear = |value: wgpu::Color| wgpu::Operations {
                load: wgpu::LoadOp::Clear(value),
                store: wgpu::StoreOp::Store,
            };
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("far survey"),
                color_attachments: &[
                    Some(wgpu::RenderPassColorAttachment {
                        view: &color,
                        depth_slice: None,
                        resolve_target: None,
                        ops: clear(wgpu::Color::TRANSPARENT),
                    }),
                    Some(wgpu::RenderPassColorAttachment {
                        view: &height,
                        depth_slice: None,
                        resolve_target: None,
                        ops: clear(wgpu::Color {
                            r: f64::from(NOTHING),
                            g: 0.0,
                            b: 0.0,
                            a: 0.0,
                        }),
                    }),
                ],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &t.depth,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(0.0),
                        store: wgpu::StoreOp::Discard,
                    }),
                    stencil_ops: None,
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_bind_group(0, scene.frame, &[]);
            pass.set_bind_group(1, scene.records, &[]);
            pass.set_bind_group(2, scene.textures, &[]);
            pass.set_vertex_buffer(0, scene.vertices.slice(..));
            pass.set_vertex_buffer(1, scene.skin.slice(..));
            pass.set_index_buffer(scene.indices.slice(..), wgpu::IndexFormat::Uint16);
            let draws: &[(&wgpu::RenderPipeline, (u64, u32))] = if index == 0 {
                &[(&pipes.terrain, ranges[0]), (&pipes.terrain_pbr, ranges[1])]
            } else {
                pass.set_bind_group(3, &t.cut_groups[index as usize - 1], &[]);
                &[(&pipes.objects, ranges[2])]
            };
            for (pipeline, (offset, count)) in draws {
                if *count > 0 {
                    pass.set_pipeline(pipeline);
                    pass.multi_draw_indexed_indirect(&t.indirect, *offset, *count);
                }
            }
            drop(pass);
            // the cut's see-through faces over what stands in it, the topmost
            // one (its own depth)
            if index == 0 {
                continue;
            }
            let veil = layer(&t.veils, index - 1);
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("far survey see-through"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &veil,
                    depth_slice: None,
                    resolve_target: None,
                    ops: clear(wgpu::Color::TRANSPARENT),
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &t.depth,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(0.0),
                        store: wgpu::StoreOp::Discard,
                    }),
                    stencil_ops: None,
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            let (offset, count) = ranges[3];
            if count > 0 {
                pass.set_bind_group(0, scene.frame, &[]);
                pass.set_bind_group(1, scene.records, &[]);
                pass.set_bind_group(2, scene.textures, &[]);
                pass.set_bind_group(3, &t.veil_groups[index as usize - 1], &[]);
                pass.set_vertex_buffer(0, scene.vertices.slice(..));
                pass.set_vertex_buffer(1, scene.skin.slice(..));
                pass.set_index_buffer(scene.indices.slice(..), wgpu::IndexFormat::Uint16);
                pass.set_pipeline(&pipes.see_through);
                pass.multi_draw_indexed_indirect(&t.indirect, offset, count);
            }
        }
        for (k, texture) in [&t.colors, &t.heights, &t.veils].into_iter().enumerate() {
            encoder.copy_texture_to_buffer(
                texture.as_image_copy(),
                wgpu::TexelCopyBufferInfo {
                    buffer: &readback,
                    layout: wgpu::TexelCopyBufferLayout {
                        offset: k as u64 * u64::from(ROW * PIXELS) * u64::from(LAYERS),
                        bytes_per_row: Some(ROW),
                        rows_per_image: Some(PIXELS),
                    },
                },
                texture.size(),
            );
        }
        self.flights.push(Flight {
            buffer: readback,
            tag: survey.tag,
            water: survey.water,
            cuts: survey.cuts | FIRST_CUT,
            reply: survey.reply.clone(),
            state: Arc::new(AtomicU8::new(ENCODED)),
        });
    }

    /// Maps what this frame copied, once its commands are submitted.
    pub fn after_submit(&mut self) {
        for flight in &self.flights {
            if flight.state.load(Ordering::Acquire) != ENCODED {
                continue;
            }
            flight.state.store(WAITING, Ordering::Release);
            let state = flight.state.clone();
            flight.buffer.map_async(wgpu::MapMode::Read, .., move |r| {
                state.store(if r.is_ok() { MAPPED } else { FAILED }, Ordering::Release);
            });
        }
    }

    /// Sends what the GPU is through with, from a worker.
    pub fn deliver(&mut self) {
        let mut index = 0;
        while index < self.flights.len() {
            match self.flights[index].state.load(Ordering::Acquire) {
                MAPPED => {
                    let flight = self.flights.swap_remove(index);
                    let spawned = std::thread::Builder::new().name("aurora-far-survey".into()).spawn(move || {
                        let picture = flight
                            .buffer
                            .get_mapped_range(..)
                            .ok()
                            .and_then(|view| read(&view, flight.tag, flight.water, flight.cuts));
                        flight.buffer.unmap();
                        if let Some(picture) = picture {
                            let _ = flight.reply.send(picture);
                        }
                    });
                    if let Err(e) = spawned {
                        log::warn!("far survey: no worker thread ({e})");
                    }
                }
                FAILED => {
                    self.flights.swap_remove(index);
                }
                _ => index += 1,
            }
        }
    }
}

/// The layers of a readback; None when it is too short. A cut not drawn
/// (`cuts`, a bit each) is the one below it.
fn read(data: &[u8], tag: u64, water: f32, cuts: u8) -> Option<Picture> {
    let size = (ROW * PIXELS) as usize;
    let part = |k: usize| data.get(k * size..(k + 1) * size);
    let mut layers: Vec<Layer> = Vec::with_capacity(LAYERS as usize);
    for k in 0..LAYERS as usize {
        if k > 1 && cuts & 1 << (k - 1) == 0 {
            let below = layers.last()?.clone();
            layers.push(below);
            continue;
        }
        layers.push({
            Layer {
                rgba: part(k)?.to_vec(),
                heights: part(LAYERS as usize + k)?
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .map(|b| f32::from_le_bytes(*b))
                    .collect(),
                veil: match k {
                    0 => Vec::new(),
                    _ => part(2 * LAYERS as usize + k - 1)?.to_vec(),
                },
            }
        });
    }
    Some(Picture { tag, water, layers })
}

fn make_pipelines(device: &wgpu::Device, layouts: [&wgpu::BindGroupLayout; 5]) -> Pipelines {
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("far survey"),
        source: wgpu::ShaderSource::Wgsl(shader_source(device.features()).into()),
    });
    let [frame, records, textures, cut, veil] = layouts;
    let layout = |groups: &[Option<&wgpu::BindGroupLayout>]| {
        device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("far survey"),
            bind_group_layouts: groups,
            immediate_size: 0,
        })
    };
    let ground = layout(&[Some(frame), Some(records), Some(textures)]);
    let objects = layout(&[Some(frame), Some(records), Some(textures), Some(cut)]);
    let see_through = layout(&[Some(frame), Some(records), Some(textures), Some(veil)]);
    let buffers = [Some(crate::renderer::vertex_layout()), Some(crate::renderer::skin_layout())];
    let target = |format| {
        Some(wgpu::ColorTargetState {
            format,
            blend: None,
            write_mask: wgpu::ColorWrites::ALL,
        })
    };
    let make = |label, layout: &wgpu::PipelineLayout, vs, fs, targets: &[Option<wgpu::ColorTargetState>]| {
        device.create_render_pipeline_cached(&wgpu::RenderPipelineDescriptor {
            label: Some(label),
            layout: Some(layout),
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some(vs),
                compilation_options: Default::default(),
                buffers: &buffers,
            },
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: Some(wgpu::DepthStencilState {
                format: crate::renderer::DEPTH_FORMAT,
                depth_write_enabled: Some(true),
                depth_compare: Some(wgpu::CompareFunction::Greater),
                stencil: wgpu::StencilState::default(),
                bias: wgpu::DepthBiasState::default(),
            }),
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some(fs),
                compilation_options: Default::default(),
                targets,
            }),
            multiview_mask: None,
            cache: None,
        })
    };
    let both = [target(COLOR), target(HEIGHT)];
    Pipelines {
        terrain: make("far survey terrain", &ground, "vs_terrain", "fs_survey_terrain", &both),
        terrain_pbr: make("far survey terrain pbr", &ground, "vs_terrain_pbr", "fs_survey_terrain_pbr", &both),
        objects: make("far survey objects", &objects, "vs_main", "fs_survey_object", &both),
        see_through: make(
            "far survey see-through",
            &see_through,
            "vs_main",
            "fs_survey_see_through",
            &[target(COLOR)],
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pipeline_thread_gone_without_its_pipelines_is_told_from_one_at_work() {
        let (tx, rx) = std::sync::mpsc::sync_channel::<u8>(1);
        assert!(matches!(built(&rx), Built::Building), "nothing sent yet");
        tx.send(7).expect("room for one");
        drop(tx);
        assert!(matches!(built(&rx), Built::Made(7)), "sent, then ended: still taken");
        assert!(matches!(built(&rx), Built::Lost));
        let (tx, rx) = std::sync::mpsc::sync_channel::<u8>(1);
        drop(tx);
        assert!(matches!(built(&rx), Built::Lost), "ended, or never started, with nothing sent");
    }

    #[test]
    fn the_shader_validates() {
        let src = shader_source(wgpu::Features::empty());
        let module = match naga::front::wgsl::parse_str(&src) {
            Ok(m) => m,
            Err(e) => panic!("{}", e.emit_to_string(&src)),
        };
        let checked = naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::all()).validate(&module);
        if let Err(e) = checked {
            panic!("{}", e.emit_to_string(&src));
        }
    }

    #[test]
    fn a_slab_s_cuts_are_its_layers_and_the_ground_s_stay_over_the_land() {
        // the ground: each cut that far over the land, no slab
        assert_eq!(cut_uniform(1, CUTS[1], None, 20.0), [CUTS[1], 20.0, 0.0, 0.0]);
        // a floor from 950 m in layers of 62.5 m: each cut ends a layer,
        // counted from the sea, and nothing under the floor's bottom shows
        let top = CUTS[CUTS.len() - 1];
        assert_eq!(cut_uniform(0, CUTS[0], Some([950.0, 62.5]), 20.0), [1012.5, 20.0, 950.0, top]);
        assert_eq!(cut_uniform(3, CUTS[3], Some([950.0, 62.5]), 20.0), [1200.0, 20.0, 950.0, top]);
    }

    #[test]
    fn a_readback_is_taken_apart_layer_by_layer() {
        let size = (ROW * PIXELS) as usize;
        let mut data = vec![0u8; size * (LAYERS as usize * 2 + CUTS.len())];
        data[size * 2] = 77;
        let at = size * (LAYERS as usize + 3) + 4;
        data[at..at + 4].copy_from_slice(&42.5f32.to_le_bytes());
        // the see-through faces of the second cut (layer 2)
        data[size * (LAYERS as usize * 2 + 1) + 3] = 76;
        let p = read(&data, 9, 20.0, ALL_CUTS).expect("picture");
        assert_eq!((p.tag, p.layers.len()), (9, LAYERS as usize));
        assert_eq!(p.layers[2].rgba[0], 77);
        assert_eq!(p.layers[3].heights[1], 42.5);
        assert!(p.layers[0].veil.is_empty(), "none for the ground");
        assert_eq!((p.layers[2].veil[3], p.layers[1].veil[3]), (76, 0));
        assert!(read(&data[..data.len() - 1], 9, 20.0, ALL_CUTS).is_none());
        // a cut not drawn is the one below it, whatever was left there
        data[size * 4] = 55;
        let p = read(&data, 9, 20.0, ALL_CUTS & !(1 << 3)).expect("picture");
        assert_eq!((p.layers[3].rgba[0], p.layers[4].rgba[0], p.layers[5].rgba[0]), (0, 0, 0));
        assert_eq!((p.layers[4].heights[1], p.layers[4].veil.len()), (42.5, p.layers[3].veil.len()));
    }

    #[test]
    fn a_cut_is_drawn_only_where_something_adds_to_it() {
        // the ground between 20 and 30 m: a house up to 40 m adds to the
        // 24 m cut at most (it may stand where the ground is at 20)
        assert_eq!(cuts_reached([20.0, 30.0], 20.0, 40.0), 1 << 1);
        // under the lowest cut everywhere: nothing more than it
        assert_eq!(cuts_reached([20.0, 30.0], 20.0, 31.0), 0);
        // a platform 300 m up: the last cut alone, not the 192 m one
        assert_eq!(cuts_reached([20.0, 20.0], 319.0, 321.0), 1 << 5);
        // a tower from the ground to 300 m: every cut
        assert_eq!(cuts_reached([20.0, 20.0], 20.0, 320.0) | FIRST_CUT, ALL_CUTS);
        // over the last cut: none
        assert_eq!(cuts_reached([20.0, 20.0], 500.0, 520.0), 0);
    }
}

// Ported from MCD Next (the planet view of MCDUnreal/Source/MCDNext/MCDPlanet.cpp:
// the author's own logic, no Unreal Engine code; the author's planet shader
// given with the Aurora mockup, 2026-12-03),
// Copyright (C) 2026 novamcdowell (McDowells), contributed by the author under
// GPL-3.0-or-later.
// See NOTICE.md.

//! Discover's planet: the grid drawn as a holographic globe
//! (`shaders/planet.wgsl`). A paint-callback region like the panorama viewer
//! (`panorama.rs`): the render thread draws it into a target of its own,
//! which egui shows as a mesh, so the window needs no readback and no GPU
//! wait. The map (land as a signed distance to the coast, activity, surface
//! detail) is made by the viewer from the grid and uploaded only when it
//! changes; a frame only writes the view's uniform and draws one triangle.

use bytemuck::{Pod, Zeroable};
use std::{
    collections::{HashMap, HashSet},
    sync::{Arc, Weak},
};

pub use crate::preview::Image;

/// How the globe is seen.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PlanetParams {
    /// The longitude in the middle and the tilt to the north, in radians.
    pub lon0: f32,
    pub tilt: f32,
    /// The globe's centre, as a fraction of the region's width and height,
    /// and its radius as a fraction of the region's height.
    pub centre: [f32; 2],
    pub radius: f32,
    /// Seconds, for the stars and the breathing of the heat.
    pub time: f32,
    pub heat: bool,
    /// The atmosphere's strength.
    pub glow: f32,
    /// The lights move (false under Reduce motion: still stars, aurora and
    /// grid).
    pub motion: bool,
    /// The sky (stars, nebulae, aurora) fills the region; else plain space.
    pub sky: bool,
}

/// A planet to draw into the rectangle of an egui callback.
pub struct PlanetRegion {
    id: egui::Id,
    map: Arc<Image>,
    params: PlanetParams,
}

impl PlanetRegion {
    pub(crate) fn id(&self) -> egui::Id {
        self.id
    }
}

/// Whether two callbacks of one place show the same planet.
pub(crate) fn same(a: &egui::PaintCallback, b: &egui::PaintCallback) -> Option<bool> {
    let (a, b) = (
        a.callback.downcast_ref::<PlanetRegion>()?,
        b.callback.downcast_ref::<PlanetRegion>()?,
    );
    Some(a.id == b.id && Arc::ptr_eq(&a.map, &b.map) && a.params == b.params)
}

/// Adds the planet to `painter` over `rect`. `id` names its render target.
pub fn paint_in(painter: &egui::Painter, rect: egui::Rect, id: egui::Id, map: Arc<Image>, params: PlanetParams) {
    painter.add(egui::Shape::Callback(egui::PaintCallback {
        rect,
        callback: Arc::new(PlanetRegion { id, map, params }),
    }));
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Uniform {
    a: [f32; 4],
    b: [f32; 4],
    c: [f32; 4],
    d: [f32; 4],
}

impl Uniform {
    /// `scale`: target pixels per point.
    fn new(p: PlanetParams, size: [u32; 2], map: [u32; 2], scale: f32) -> Self {
        let (w, h) = (size[0] as f32, size[1] as f32);
        let flag = |b: bool| if b { 1.0 } else { 0.0 };
        Uniform {
            a: [p.lon0, p.tilt, h * p.radius, p.time],
            b: [w, h, flag(p.heat), p.glow],
            c: [w * p.centre[0], h * p.centre[1], map[0] as f32, map[1] as f32],
            d: [flag(p.motion), scale, flag(p.sky), 0.0],
        }
    }
}

struct Pipelines {
    layout: wgpu::BindGroupLayout,
    planet: wgpu::RenderPipeline,
    sampler: wgpu::Sampler,
}

impl Pipelines {
    fn new(device: &wgpu::Device) -> Self {
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("planet"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("planet"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("planet"),
            source: wgpu::ShaderSource::Wgsl(include_str!("shaders/planet.wgsl").into()),
        });
        use crate::pipeline_cache::CachedPipelines;
        let planet = device.create_render_pipeline_cached(&wgpu::RenderPipelineDescriptor {
            label: Some("planet"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_full"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_planet"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: wgpu::TextureFormat::Rgba8Unorm,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            multiview_mask: None,
            cache: None,
        });
        // around the longitude the map repeats, over the poles it clamps
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("planet"),
            address_mode_u: wgpu::AddressMode::Repeat,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        Self { layout, planet, sampler }
    }
}

/// A map on the GPU.
struct Source {
    view: wgpu::TextureView,
    size: [u32; 2],
}

impl Source {
    fn new(device: &wgpu::Device, queue: &wgpu::Queue, image: &Image) -> Option<Self> {
        let [w, h] = image.size;
        let limit = device.limits().max_texture_dimension_2d;
        if w == 0 || h == 0 || w > limit || h > limit || image.rgba.len() != w as usize * h as usize * 4 {
            return None;
        }
        let extent = wgpu::Extent3d {
            width: w,
            height: h,
            depth_or_array_layers: 1,
        };
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("planet map"),
            size: extent,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        queue.write_texture(
            texture.as_image_copy(),
            &image.rgba,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(w * 4),
                rows_per_image: Some(h),
            },
            extent,
        );
        Some(Source {
            view: texture.create_view(&Default::default()),
            size: [w, h],
        })
    }
}

struct Draw<'a> {
    uniform: &'a wgpu::Buffer,
    source: Option<&'a Source>,
    target: &'a wgpu::TextureView,
    size: [u32; 2],
    scale: f32,
    params: PlanetParams,
}

fn draw(device: &wgpu::Device, queue: &wgpu::Queue, encoder: &mut wgpu::CommandEncoder, pipelines: &Pipelines, d: Draw) {
    let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some("planet"),
        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
            view: d.target,
            depth_slice: None,
            resolve_target: None,
            ops: wgpu::Operations {
                load: wgpu::LoadOp::Clear(wgpu::Color {
                    r: 0.027,
                    g: 0.043,
                    b: 0.094,
                    a: 1.0,
                }),
                store: wgpu::StoreOp::Store,
            },
        })],
        depth_stencil_attachment: None,
        timestamp_writes: None,
        occlusion_query_set: None,
        multiview_mask: None,
    });
    let Some(source) = d.source else {
        return;
    };
    queue.write_buffer(
        d.uniform,
        0,
        bytemuck::bytes_of(&Uniform::new(d.params, d.size, source.size, d.scale)),
    );
    let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("planet"),
        layout: &pipelines.layout,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: d.uniform.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::TextureView(&source.view),
            },
            wgpu::BindGroupEntry {
                binding: 2,
                resource: wgpu::BindingResource::Sampler(&pipelines.sampler),
            },
        ],
    });
    pass.set_pipeline(&pipelines.planet);
    pass.set_bind_group(0, &group, &[]);
    pass.draw(0..3, 0..1);
}

struct Target {
    size: [u32; 2],
    color: wgpu::TextureView,
    texture: egui::TextureId,
    uniform: wgpu::Buffer,
    last: Option<(Weak<Image>, PlanetParams)>,
}

/// The planets' targets and maps on the GPU, owned by `preview::Cache`.
#[derive(Default)]
pub(crate) struct Cache {
    pipelines: Option<Pipelines>,
    targets: HashMap<egui::Id, Target>,
    sources: HashMap<usize, (Weak<Image>, Option<Source>)>,
    used: HashSet<usize>,
    shown: crate::preview::Shown<egui::Id>,
    shown_maps: crate::preview::Shown<usize>,
}

impl Cache {
    /// The mesh that shows `region` in `rect`, drawn first when the view or
    /// the map changed.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn render(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        egui: &mut egui_wgpu::Renderer,
        region: &PlanetRegion,
        rect: egui::Rect,
        scale: f32,
    ) -> egui::Mesh {
        let pipelines = self.pipelines.get_or_insert_with(|| Pipelines::new(device));
        let size = crate::preview::target_size(rect.size(), scale);
        if self.targets.get(&region.id).is_none_or(|t| t.size != size) {
            if let Some(old) = self.targets.remove(&region.id) {
                egui.free_texture(&old.texture);
            }
            let color = device
                .create_texture(&wgpu::TextureDescriptor {
                    label: Some("planet view"),
                    size: wgpu::Extent3d {
                        width: size[0],
                        height: size[1],
                        depth_or_array_layers: 1,
                    },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: wgpu::TextureFormat::Rgba8Unorm,
                    usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
                    view_formats: &[],
                })
                .create_view(&Default::default());
            let texture = egui.register_native_texture(device, &color, wgpu::FilterMode::Linear);
            let uniform = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("planet view"),
                size: std::mem::size_of::<Uniform>() as u64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            self.targets.insert(
                region.id,
                Target {
                    size,
                    color,
                    texture,
                    uniform,
                    last: None,
                },
            );
        }
        let key = Arc::as_ptr(&region.map) as *const () as usize;
        self.used.insert(key);
        if self
            .sources
            .get(&key)
            .is_some_and(|(owner, _)| owner.upgrade().is_none_or(|a| !Arc::ptr_eq(&a, &region.map)))
        {
            self.sources.remove(&key);
        }
        let source = self
            .sources
            .entry(key)
            .or_insert_with(|| (Arc::downgrade(&region.map), Source::new(device, queue, &region.map)));
        let target = self.targets.get_mut(&region.id).expect("planet target initialized");
        let drawn = target
            .last
            .as_ref()
            .is_some_and(|(map, params)| *params == region.params && map.upgrade().is_some_and(|a| Arc::ptr_eq(&a, &region.map)));
        if !drawn {
            target.last = Some((Arc::downgrade(&region.map), region.params));
            draw(
                device,
                queue,
                encoder,
                pipelines,
                Draw {
                    uniform: &target.uniform,
                    source: source.1.as_ref(),
                    target: &target.color,
                    size: target.size,
                    scale: target.size[1] as f32 / rect.height().max(1.0),
                    params: region.params,
                },
            );
        }
        let mut mesh = egui::Mesh::with_texture(target.texture);
        mesh.add_rect_with_uv(
            rect,
            egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
            egui::Color32::WHITE,
        );
        mesh
    }

    pub(crate) fn show(&mut self, shower: crate::preview::Shower, seen: HashSet<egui::Id>) {
        self.shown.set(shower, seen);
        self.shown_maps.set(shower, std::mem::take(&mut self.used));
    }

    pub(crate) fn keep_outside(&mut self, alive: impl Fn(u64) -> bool) -> bool {
        let viewers = self.shown.keep_outside(&alive);
        self.shown_maps.keep_outside(&alive) || viewers
    }

    /// Forgets the planets no window shows and the maps nobody holds.
    pub(crate) fn retain(&mut self, egui: &mut egui_wgpu::Renderer) {
        let (shown, maps) = (&self.shown, &self.shown_maps);
        self.targets.retain(|id, target| {
            if shown.has(id) {
                true
            } else {
                egui.free_texture(&target.texture);
                false
            }
        });
        self.sources.retain(|key, (owner, _)| owner.strong_count() > 0 && maps.has(key));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_uniform_has_the_shader_layout() {
        assert_eq!(std::mem::size_of::<Uniform>(), 64);
        let p = PlanetParams {
            lon0: 0.0,
            tilt: 0.3,
            centre: [0.5, 0.5],
            radius: 0.42,
            time: 1.0,
            heat: true,
            glow: 1.0,
            motion: true,
            sky: true,
        };
        let u = Uniform::new(p, [800, 600], [1024, 512], 1.25);
        assert!((u.a[2] - 252.0).abs() < 1e-3, "the radius follows the height");
        assert_eq!(u.c, [400.0, 300.0, 1024.0, 512.0]);
        assert_eq!(u.d, [1.0, 1.25, 1.0, 0.0]);
    }

    #[test]
    fn planet_shader_is_valid_for_vulkan_and_metal() {
        let source = include_str!("shaders/planet.wgsl");
        let module = naga::front::wgsl::parse_str(source).unwrap_or_else(|e| panic!("{}", e.emit_to_string(source)));
        let info = naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::empty())
            .validate(&module)
            .unwrap_or_else(|e| panic!("{e:?}"));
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
            naga::back::msl::write_string(
                &module,
                &info,
                &naga::back::msl::Options {
                    lang_version: (2, 4),
                    ..Default::default()
                },
                &msl,
            )
            .unwrap_or_else(|e| panic!("{}: {e:?}", ep.name));
        }
    }
}

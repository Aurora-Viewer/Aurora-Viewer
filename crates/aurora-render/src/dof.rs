// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer, Firestorm and Alchemy sources (indra/):
//   newview/app_settings/shaders/class1/deferred/cofF.glsl,
//   newview/app_settings/shaders/class1/deferred/dofCombineF.glsl,
//   newview/pipeline.cpp,
//   newview/app_settings/shaders/class1/deferred/postDeferredF.glsl
//     Copyright (C) 2007-2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//   [Alchemy] newview/app_settings/shaders/class1/deferred/postDeferredF.glsl
//     Copyright (C) 2007, Linden Research, Inc.
//     originally LGPL 2.1 only
//     with changes by Zanibar (shaped aperture, spherical aberration)
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Alchemy's changes to these sources: Copyright (C) Alchemy
// Viewer Project. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Depth of field (LLPipeline::renderDoF, newview/pipeline.cpp, and its
//! shaders cofF.glsl / postDeferredF.glsl / dofCombineF.glsl, originally
//! LGPL 2.1): the circle of confusion of Firestorm's thin lens, the blur
//! Aurora's (`shaders/dof.wgsl`): half-resolution far and near fields, the
//! near one spread from a dilated tile map, laid over the sharp image. The
//! lens's opening gives the blur its shape and its rim, and small bright
//! points become discs of light (bokeh.rs) when it asks for them.
//! Its targets exist only while the effect is on: off, it costs nothing.

use crate::DepthOfField;
use crate::bokeh::{self, Bokeh};
use crate::pipeline_cache::CachedPipelines;
use bytemuck::{Pod, Zeroable};
use glam::Mat4;

const HALF_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
const TILE_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::R16Float;
/// Half pixels per tile of the near blur map (TILE in dof.wgsl).
const TILE: u32 = 16;

/// How many tiles around each one its near blur is looked for in, with a
/// blur of `max_coc` pixels of the image at most (`fs_dilate`): those its
/// disk reaches, and half a tile more, over which the gather smooths the map.
fn tiles_around(max_coc: f32) -> u32 {
    let tile = TILE as f32;
    ((max_coc * 0.5 + tile * 0.5) / tile).ceil().max(1.0) as u32
}

/// How far, in pixels of the image, the depth of field of a pixel reads
/// the image around it with a blur of `max_coc` pixels at most: the near
/// blur of the tiles around its own and around the next one, half a tile
/// away at most (the dilated map, smoothed), always farther than its disk,
/// with the taps of the setup and the composite. A photo drawn in tiles
/// draws this much around each one. `highlights`: with the lens's discs,
/// which read farther (`DepthOfField::highlights` over 0), in an image of
/// `pixel` pixels for each of the window's.
pub fn tile_reach(max_coc: f32, pixel: f32, highlights: bool) -> u32 {
    let blur = (tiles_around(max_coc) + 1) * 2 * TILE + TILE + 6;
    if highlights {
        blur.max(bokeh::reach(max_coc, pixel) + 6)
    } else {
        blur
    }
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct DofU {
    inv_proj: [[f32; 4]; 4],
    lens: [f32; 4],
    sizes: [f32; 4],
    tiles: [f32; 4],
    /// Focus peaking: colour, 1 when on.
    peak: [f32; 4],
    /// The far end of the sharp zone (m), the image's pixels for each of
    /// the window's (`DepthOfField::pixel`), `tiles_around`, the lens's rim.
    band: [f32; 4],
    /// The lens's opening (`bokeh::iris`).
    iris: [f32; 4],
}

/// The module's source.
pub(crate) fn source() -> String {
    format!("{}\n{}", include_str!("shaders/iris.wgsl"), include_str!("shaders/dof.wgsl"))
}

/// The tiles of the discs `lens` draws (`bokeh::tile`), None when it draws none.
fn disc_tile(lens: &DepthOfField, cutout: bool) -> Option<u32> {
    bokeh::drawn(lens, cutout).then(|| bokeh::tile(lens.pixel))
}

struct Targets {
    size: (u32, u32),
    half: wgpu::TextureView,
    tiles: wgpu::TextureView,
    dilated: wgpu::TextureView,
    far: wgpu::TextureView,
    near: wgpu::TextureView,
    /// The lens's discs, while it draws some.
    discs: Option<bokeh::Targets>,
    out: wgpu::TextureView,
    /// The post pass's bind group reading `out`.
    post_bg: wgpu::BindGroup,
}

pub(crate) struct Dof {
    layout: wgpu::BindGroupLayout,
    buffer: wgpu::Buffer,
    sampler: wgpu::Sampler,
    setup: wgpu::RenderPipeline,
    tiles: wgpu::RenderPipeline,
    dilate: wgpu::RenderPipeline,
    blur: wgpu::RenderPipeline,
    composite: wgpu::RenderPipeline,
    /// Made with the first lens that draws discs.
    bokeh: Option<Bokeh>,
    targets: Option<Targets>,
}

/// What the post pass reads, given to the targets' bind group.
pub(crate) struct PostInputs<'a> {
    pub layout: &'a wgpu::BindGroupLayout,
    pub sampler: &'a wgpu::Sampler,
    pub buffer: &'a wgpu::Buffer,
    pub glow: &'a wgpu::TextureView,
}

impl PostInputs<'_> {
    /// The post pass's bind group reading `picture`.
    pub(crate) fn group(&self, device: &wgpu::Device, label: &str, picture: &wgpu::TextureView) -> wgpu::BindGroup {
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some(label),
            layout: self.layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(picture),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(self.sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: self.buffer.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::TextureView(self.glow),
                },
            ],
        })
    }
}

fn tex(binding: u32, sample_type: wgpu::TextureSampleType) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::FRAGMENT,
        ty: wgpu::BindingType::Texture {
            sample_type,
            view_dimension: wgpu::TextureViewDimension::D2,
            multisampled: false,
        },
        count: None,
    }
}

impl Dof {
    pub(crate) fn new(device: &wgpu::Device, hdr: wgpu::TextureFormat) -> Dof {
        let float = wgpu::TextureSampleType::Float { filterable: true };
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("dof"),
            entries: &[
                tex(0, float),
                tex(1, wgpu::TextureSampleType::Depth),
                tex(2, float),
                tex(3, float),
                wgpu::BindGroupLayoutEntry {
                    binding: 4,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 5,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
            ],
        });
        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("dof params"),
            size: std::mem::size_of::<DofU>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("dof"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("dof"),
            source: wgpu::ShaderSource::Wgsl(source().into()),
        });
        let pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("dof"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipe = |label: &str, fs: &str, formats: &[wgpu::TextureFormat]| {
            let targets: Vec<Option<wgpu::ColorTargetState>> = formats
                .iter()
                .map(|f| {
                    Some(wgpu::ColorTargetState {
                        format: *f,
                        blend: None,
                        write_mask: wgpu::ColorWrites::ALL,
                    })
                })
                .collect();
            device.create_render_pipeline_cached(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(&pl),
                vertex: wgpu::VertexState {
                    module: &module,
                    entry_point: Some("vs_dof"),
                    compilation_options: Default::default(),
                    buffers: &[],
                },
                fragment: Some(wgpu::FragmentState {
                    module: &module,
                    entry_point: Some(fs),
                    compilation_options: Default::default(),
                    targets: &targets,
                }),
                primitive: wgpu::PrimitiveState::default(),
                depth_stencil: None,
                multisample: wgpu::MultisampleState::default(),
                multiview_mask: None,
                cache: None,
            })
        };
        Dof {
            setup: pipe("dof setup", "fs_setup", &[HALF_FORMAT]),
            tiles: pipe("dof tiles", "fs_tiles", &[TILE_FORMAT]),
            dilate: pipe("dof dilate", "fs_dilate", &[TILE_FORMAT]),
            blur: pipe("dof blur", "fs_blur", &[HALF_FORMAT, HALF_FORMAT]),
            composite: pipe("dof composite", "fs_composite", &[hdr]),
            layout,
            buffer,
            sampler,
            bokeh: None,
            targets: None,
        }
    }

    /// The targets are dropped with the effect.
    pub(crate) fn release(&mut self) {
        self.targets = None;
    }

    /// What `ensure_targets` made could not be: all of it is made again at the next
    /// try.
    pub(crate) fn refused(&mut self) {
        self.release();
        self.bokeh = None;
    }

    /// Whether the targets of an image of `size` through `lens` are made
    /// (`ensure_targets` would make nothing).
    pub(crate) fn has_targets(&self, size: (u32, u32), scene: (u32, u32), lens: &DepthOfField, cutout: bool) -> bool {
        let made = disc_tile(lens, cutout).map(|tile| (tile, scene));
        self.targets
            .as_ref()
            .is_some_and(|t| t.size == size && t.discs.as_ref().map(bokeh::Targets::made_for) == made)
    }

    /// The mask of the scene's lights, while the lens draws discs: the renderer
    /// draws them into it before `encode`.
    pub(crate) fn lights(&self) -> Option<&wgpu::TextureView> {
        Some(&self.targets.as_ref()?.discs.as_ref()?.lights)
    }

    /// The targets of an image of `size` through `lens`, made if needed (the
    /// renderer makes them first, checked: renderer.rs `first_use`). `scene`: the
    /// size the scene is drawn at, smaller with an upscaler.
    pub(crate) fn ensure_targets(
        &mut self,
        device: &wgpu::Device,
        size: (u32, u32),
        scene: (u32, u32),
        lens: &DepthOfField,
        cutout: bool,
        hdr: wgpu::TextureFormat,
        post: &PostInputs,
    ) {
        if self.targets.as_ref().is_none_or(|t| t.size != size) {
            let usage = wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING;
            let view = |label: &str, w: u32, h: u32, f: wgpu::TextureFormat| crate::renderer::make_view(device, label, w, h, f, 1, usage).1;
            let (hw, hh) = (size.0.div_ceil(2), size.1.div_ceil(2));
            let (tw, th) = (hw.div_ceil(TILE), hh.div_ceil(TILE));
            let out = view("dof out", size.0, size.1, hdr);
            let post_bg = post.group(device, "post (dof)", &out);
            self.targets = Some(Targets {
                size,
                half: view("dof half", hw, hh, HALF_FORMAT),
                tiles: view("dof tiles", tw, th, TILE_FORMAT),
                dilated: view("dof tiles dilated", tw, th, TILE_FORMAT),
                far: view("dof far", hw, hh, HALF_FORMAT),
                near: view("dof near", hw, hh, HALF_FORMAT),
                discs: None,
                out,
                post_bg,
            });
        }
        let made = disc_tile(lens, cutout).map(|tile| (tile, scene));
        let t = self.targets.as_mut().expect("targets made above");
        if t.discs.as_ref().map(bokeh::Targets::made_for) != made {
            let half = (size.0.div_ceil(2), size.1.div_ceil(2));
            t.discs = made.map(|(tile, scene)| bokeh::Targets::new(device, half, tile, scene));
        }
        if made.is_some() && self.bokeh.is_none() {
            self.bokeh = Some(Bokeh::new(device));
        }
    }

    /// The effect over `input` (the scene, after TAA) with the depth of the
    /// frame; returns the post pass's bind group reading the result, and the
    /// result itself for the pass that follows (the motion blur, which read
    /// `input` again and so drew the image without this effect, #5762).
    /// `lights`: a mask of the lights in place of `Dof::lights`.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn encode(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        input: &wgpu::TextureView,
        depth: &wgpu::TextureView,
        proj: Mat4,
        size: (u32, u32),
        params: &DepthOfField,
        hdr: wgpu::TextureFormat,
        post: &PostInputs,
        cutout: bool,
        lights: Option<&wgpu::TextureView>,
    ) -> (&wgpu::BindGroup, &wgpu::TextureView) {
        let (hw, hh) = (size.0.div_ceil(2), size.1.div_ceil(2));
        let max_coc = params.max_coc.max(0.5);
        let u = DofU {
            inv_proj: proj.inverse().to_cols_array_2d(),
            lens: [params.coc_scale, params.focus, max_coc, params.samples.clamp(8, 128) as f32],
            sizes: [size.0 as f32, size.1 as f32, hw as f32, hh as f32],
            tiles: [
                hw.div_ceil(TILE) as f32,
                hh.div_ceil(TILE) as f32,
                if params.debug { 1.0 } else { 0.0 },
                if cutout { 1.0 } else { 0.0 },
            ],
            peak: match params.peaking {
                Some([r, g, b]) => [r, g, b, 1.0],
                None => [0.0; 4],
            },
            band: [
                params.focus_far.max(params.focus),
                params.pixel.max(1.0),
                tiles_around(max_coc) as f32,
                params.rim.clamp(-1.0, 1.0),
            ],
            iris: bokeh::iris(params.blades),
        };
        queue.write_buffer(&self.buffer, 0, bytemuck::bytes_of(&u));
        // (the renderer's are made already, its mask of the scene's own size)
        let scene = self
            .targets
            .as_ref()
            .and_then(|t| Some(t.discs.as_ref()?.made_for().1))
            .unwrap_or(size);
        self.ensure_targets(device, size, scene, params, cutout, hdr, post);
        let (layout, sampler, buffer) = (&self.layout, &self.sampler, &self.buffer);
        let (setup, tiles_pipe, dilate, blur, composite) = (&self.setup, &self.tiles, &self.dilate, &self.blur, &self.composite);
        let t = self.targets.as_ref().expect("targets made above");
        let bg = |a: &wgpu::TextureView, b: &wgpu::TextureView, c: &wgpu::TextureView| {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("dof"),
                layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(a),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::TextureView(depth),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: wgpu::BindingResource::TextureView(b),
                    },
                    wgpu::BindGroupEntry {
                        binding: 3,
                        resource: wgpu::BindingResource::TextureView(c),
                    },
                    wgpu::BindGroupEntry {
                        binding: 4,
                        resource: wgpu::BindingResource::Sampler(sampler),
                    },
                    wgpu::BindGroupEntry {
                        binding: 5,
                        resource: buffer.as_entire_binding(),
                    },
                ],
            })
        };
        let run = |encoder: &mut wgpu::CommandEncoder,
                   label: &str,
                   targets: &[&wgpu::TextureView],
                   pipe: &wgpu::RenderPipeline,
                   group: &wgpu::BindGroup| {
            let attachments: Vec<Option<wgpu::RenderPassColorAttachment>> = targets
                .iter()
                .map(|v| {
                    Some(wgpu::RenderPassColorAttachment {
                        view: v,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                            store: wgpu::StoreOp::Store,
                        },
                    })
                })
                .collect();
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some(label),
                color_attachments: &attachments,
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_pipeline(pipe);
            pass.set_bind_group(0, group, &[]);
            pass.draw(0..3, 0..1);
        };
        run(encoder, "dof setup", &[&t.half], setup, &bg(input, &t.tiles, &t.tiles));
        run(encoder, "dof tiles", &[&t.tiles], tiles_pipe, &bg(&t.half, &t.half, &t.half));
        run(encoder, "dof dilate", &[&t.dilated], dilate, &bg(&t.tiles, &t.half, &t.half));
        run(encoder, "dof blur", &[&t.far, &t.near], blur, &bg(&t.half, &t.dilated, &t.tiles));
        let (mut far, mut near) = (&t.far, &t.near);
        if let (Some(bokeh), Some(discs)) = (&self.bokeh, &t.discs) {
            let blurred = bokeh::Blurred {
                image: input,
                half: &t.half,
                far,
                near,
                lights: lights.unwrap_or(&discs.lights),
            };
            bokeh.encode(device, queue, encoder, &blurred, discs, params);
            (far, near) = (&discs.far, &discs.near);
        }
        run(encoder, "dof composite", &[&t.out], composite, &bg(input, far, near));

        (&t.post_bg, &t.out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HDR: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
    /// The rows and columns of the view.
    const SIDE: u32 = 96;

    /// A plane of a scene, light or dark, facing the camera.
    struct Plane {
        /// The image's column it ends at, from where the one before it does.
        to: u32,
        /// Its circle, in the view's pixels: positive in front of the focus.
        circle: f32,
        light: bool,
    }

    /// Planes side by side, from the left.
    struct Scene<'a> {
        /// The rows and columns of the view.
        side: u32,
        /// The image's pixels for each of the view's.
        scale: u32,
        /// The largest blur, in the view's pixels.
        largest: f32,
        planes: &'a [Plane],
        /// A cut-out photo: nothing is drawn where it is dark.
        cutout: bool,
    }

    /// A plane, dark on its left half and light on its right one, out of
    /// focus by a circle of `circle` of the view's pixels (positive in front
    /// of the focus), drawn at `scale` times the view's size and reduced to
    /// it: the light along its middle row.
    fn edge(device: &wgpu::Device, queue: &wgpu::Queue, scale: u32, circle: f32) -> Vec<f32> {
        let side = SIDE * scale;
        let scene = Scene {
            side: SIDE,
            scale,
            largest: 10.0,
            planes: &[
                Plane {
                    to: side / 2,
                    circle,
                    light: false,
                },
                Plane {
                    to: side,
                    circle,
                    light: true,
                },
            ],
            cutout: false,
        };
        drawn(device, queue, &scene)
    }

    /// The scene through the depth of field, reduced to the view's size: the
    /// light along its middle row.
    fn drawn(device: &wgpu::Device, queue: &wgpu::Queue, scene: &Scene) -> Vec<f32> {
        drawn_with_alpha(device, queue, scene).into_iter().map(|[light, _]| light).collect()
    }

    /// The same, with the image's alpha (what shows through a cut-out photo).
    fn drawn_with_alpha(device: &wgpu::Device, queue: &wgpu::Queue, scene: &Scene) -> Vec<[f32; 2]> {
        let scale = scene.scale;
        let side = scene.side * scale;
        let (near, focus) = (0.1, 8.0);
        // (no circle behind the focus is as large as this one, infinity's)
        let infinity = 2.0 * scene.largest;
        let plane_at = |x: u32| scene.planes.iter().find(|p| x < p.to).expect("a plane at each column");
        let view = |label, format, usage| crate::renderer::make_view(device, label, side, side, format, 1, usage);
        let read = wgpu::TextureUsages::TEXTURE_BINDING;
        let (input, input_view) = view("test scene", HDR, read | wgpu::TextureUsages::COPY_DST);
        // (half floats: 0 and 1)
        let (one, through) = (0x3C00, if scene.cutout { 0x3C00 } else { 0 });
        let pixels: Vec<[u16; 4]> = (0..side * side)
            .map(|i| {
                if plane_at(i % side).light {
                    [one, one, one, one - through]
                } else {
                    [0, 0, 0, through]
                }
            })
            .collect();
        queue.write_texture(
            input.as_image_copy(),
            bytemuck::cast_slice(&pixels),
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(side * 8),
                rows_per_image: None,
            },
            input.size(),
        );
        let (_, depth) = view(
            "test depth",
            wgpu::TextureFormat::Depth32Float,
            read | wgpu::TextureUsages::RENDER_ATTACHMENT,
        );
        let plane = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: None,
            source: wgpu::ShaderSource::Wgsl(
                r#"
@vertex
fn plane(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    return vec4<f32>(f32((i << 1u) & 2u) * 2.0 - 1.0, f32(i & 2u) * 2.0 - 1.0, 0.0, 1.0);
}"#
                .into(),
            ),
        });
        let plane = device.create_render_pipeline_cached(&wgpu::RenderPipelineDescriptor {
            label: None,
            layout: None,
            vertex: wgpu::VertexState {
                module: &plane,
                entry_point: Some("plane"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: Default::default(),
            depth_stencil: Some(wgpu::DepthStencilState {
                format: wgpu::TextureFormat::Depth32Float,
                depth_write_enabled: Some(true),
                depth_compare: Some(wgpu::CompareFunction::Always),
                stencil: Default::default(),
                bias: Default::default(),
            }),
            multisample: Default::default(),
            fragment: None,
            multiview_mask: None,
            cache: None,
        });
        let mut encoder = device.create_command_encoder(&Default::default());
        {
            // (the viewport gives a plane its columns and its depth)
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &depth,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(near / focus),
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: None,
                }),
                ..Default::default()
            });
            pass.set_pipeline(&plane);
            let mut from = 0;
            for p in scene.planes {
                let empty = scene.cutout && !p.light;
                let depth = if empty { 0.0 } else { near / focus * (1.0 + p.circle / infinity) };
                pass.set_viewport(from as f32, 0.0, (p.to - from) as f32, side as f32, depth, depth);
                pass.draw(0..3, 0..1);
                from = p.to;
            }
        }
        let float = wgpu::TextureSampleType::Float { filterable: true };
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: None,
            entries: &[
                tex(0, float),
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                tex(3, float),
            ],
        });
        let post = device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: 256,
            usage: wgpu::BufferUsages::UNIFORM,
            mapped_at_creation: false,
        });
        let mut dof = Dof::new(device, HDR);
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let pixel = scale as f32;
        let (_, blurred) = dof.encode(
            device,
            queue,
            &mut encoder,
            &input_view,
            &depth,
            glam::camera::rh::proj::directx::perspective_infinite_reverse(1.0, 1.0, near),
            (side, side),
            &DepthOfField {
                coc_scale: infinity * pixel,
                focus,
                focus_far: focus,
                max_coc: scene.largest * pixel,
                pixel,
                samples: 61,
                debug: false,
                peaking: None,
                highlights: 0.0,
                blades: 0,
                rim: 0.0,
            },
            HDR,
            &PostInputs {
                layout: &layout,
                sampler: &sampler,
                buffer: &post,
                glow: &input_view,
            },
            scene.cutout,
            None,
        );
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: None,
            source: wgpu::ShaderSource::Wgsl(
                r#"
@group(0) @binding(0) var image: texture_2d<f32>;
@group(0) @binding(1) var<storage, read_write> row: array<vec2<f32>>;
@compute @workgroup_size(1)
fn read(@builtin(global_invocation_id) id: vec3<u32>) {
    let side = arrayLength(&row);
    let scale = textureDimensions(image).x / side;
    var sum = vec2<f32>(0.0);
    // (the middle eight rows: the gather's grain evened out)
    for (var y = 0u; y < scale * 8u; y++) {
        for (var x = 0u; x < scale; x++) {
            sum += textureLoad(image, vec2<u32>(id.x, side / 2u - 4u) * scale + vec2<u32>(x, y), 0).ra;
        }
    }
    row[id.x] = sum / f32(scale * scale * 8u);
}"#
                .into(),
            ),
        });
        let pipeline = device.create_compute_pipeline_cached(&wgpu::ComputePipelineDescriptor {
            label: None,
            layout: None,
            module: &module,
            entry_point: Some("read"),
            compilation_options: Default::default(),
            cache: None,
        });
        let row = device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: u64::from(scene.side) * 8,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &pipeline.get_bind_group_layout(0),
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(blurred),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: row.as_entire_binding(),
                },
            ],
        });
        {
            let mut pass = encoder.begin_compute_pass(&Default::default());
            pass.set_pipeline(&pipeline);
            pass.set_bind_group(0, &group, &[]);
            pass.dispatch_workgroups(scene.side, 1, 1);
        }
        queue.submit([encoder.finish()]);
        let row: Vec<[f32; 2]> = crate::test_gpu::read(device, queue, &row);
        // (no comparison below fails on a pixel that is not a number)
        assert!(row.iter().flatten().all(|v| v.is_finite()), "not a number: {row:?}");
        row
    }

    /// How wide the step from dark to light is, in the view's pixels: the
    /// light missing on one side of the edge and too much on the other.
    fn spread(row: &[f32]) -> f32 {
        let half = row.len() / 2;
        row[..half].iter().sum::<f32>() + row[half..].iter().map(|v| 1.0 - v).sum::<f32>()
    }

    /// A photo has more pixels than the view it was framed in: 1.5 times its
    /// rows and more for a 4K one, 3 times with the photo quality. The blur
    /// the view leaves out as too small was drawn in it, and a subject shown
    /// sharp came out soft.
    #[test]
    fn a_photo_blurs_what_its_viewfinder_shows_blurred_and_no_more() {
        let _gpu = crate::test_gpu::lock();
        let Some((device, queue)) = crate::test_gpu::device() else {
            return;
        };
        let mut wrong = Vec::new();
        for circle in [1.0, 1.5, 1.8, 2.5, 3.0, 4.0, 6.0, 9.0, -0.8, -1.5, -2.0, -3.0, -6.0, -9.0] {
            let view = spread(&edge(&device, &queue, 1, circle));
            for scale in [2, 3] {
                let photo = spread(&edge(&device, &queue, scale, circle));
                // never blurrier than the view; up to half a pixel sharper,
                // the view being gathered at half of the window's pixels
                if photo > view + 0.1 || photo < view - 0.5 {
                    wrong.push(format!("circle {circle}: view {view:.2}, photo at {scale} times {photo:.2}"));
                }
            }
        }
        // what the viewfinder's scale calls sharp is sharp in the photo too
        for circle in [1.5, -1.0] {
            let photo = spread(&edge(&device, &queue, 3, circle));
            assert!(photo < 0.1, "circle {circle}, in the sharp range: {photo:.2}");
        }
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }

    /// How much of its light a blurred plane spreads `x` times its circle past
    /// its straight silhouette: the share of a disk beyond a line that far
    /// from its centre.
    fn past_the_silhouette(x: f32) -> f32 {
        if x < 1.0 {
            (x.acos() - x * (1.0 - x * x).sqrt()) / std::f32::consts::PI
        } else {
            0.0
        }
    }

    /// The light of a foreground blurred by `circle` pixels, up to its
    /// `silhouette` in an image of `side` pixels, against what its disks
    /// spread behind it: what is wrong with it, if anything.
    fn reach(device: &wgpu::Device, queue: &wgpu::Queue, side: u32, circle: f32, silhouette: u32) -> Option<String> {
        let scene = Scene {
            side,
            scale: 1,
            largest: circle,
            planes: &[
                Plane {
                    to: silhouette,
                    circle,
                    light: true,
                },
                Plane {
                    to: side,
                    circle: 0.0,
                    light: false,
                },
            ],
            cutout: false,
        };
        let row = drawn(device, queue, &scene);
        let (mut short, mut long) = ((0.0, 0), (0.0, 0));
        // (but the silhouette itself, smoothed from half resolution)
        for x in silhouette + 4..side {
            let past = (x - silhouette) as f32 + 0.5;
            let missing = past_the_silhouette(past / circle) - row[x as usize];
            if missing > short.0 {
                short = (missing, x - silhouette);
            }
            if -missing > long.0 {
                long = (-missing, x - silhouette);
            }
        }
        // (the upsampling lays it a pixel or two wider)
        (short.0 > 0.02 || long.0 > 0.03).then(|| {
            format!(
                "circle {circle}, silhouette at {silhouette} of {side}: {:.3} of the light missing at {} pixels, {:.3} too much at {}",
                short.0, short.1, long.0, long.1
            )
        })
    }

    /// The tiles tell how far a blurred foreground reaches over what is
    /// behind it. Each looked at its neighbours only, whatever the blur: past
    /// a circle of 16 pixels the soft edge was cut short, and by another
    /// length wherever the silhouette fell in its tile. 72 and 192 pixels are
    /// a largest blur of 24 and 64 in a photo of three times the view's rows.
    #[test]
    fn a_blurred_foreground_reaches_as_far_as_its_circle() {
        let _gpu = crate::test_gpu::lock();
        let Some((device, queue)) = crate::test_gpu::device() else {
            return;
        };
        let mut wrong = Vec::new();
        for circle in [10.0, 16.0, 24.0, 30.0, 48.0, 72.0, 192.0] {
            // on the border of two tiles, then in one
            for silhouette in [224, 234, 244] {
                wrong.extend(reach(&device, &queue, 448, circle, silhouette));
            }
        }
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }

    /// The map holds whole tiles, and an image rarely does: read from one side
    /// of the image to the other, it was off by up to a tile at the right and
    /// the bottom, where it cut the soft edge short.
    #[test]
    fn a_blurred_foreground_reaches_as_far_in_an_image_of_any_size() {
        let _gpu = crate::test_gpu::lock();
        let Some((device, queue)) = crate::test_gpu::device() else {
            return;
        };
        let mut wrong = Vec::new();
        // 418 pixels: thirteen tiles and two pixels
        for circle in [10.0, 16.0, 48.0] {
            for silhouette in [320, 330, 352] {
                wrong.extend(reach(&device, &queue, 418, circle, silhouette));
            }
        }
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }

    /// A surface a little behind the focus, its own blur a few pixels, looks
    /// the same with a blurred foreground beside it, beyond that one's reach.
    /// What is behind the focus was gathered as far as the foreground's blur
    /// goes: the far background showed through the surface, in dots.
    #[test]
    fn a_blurred_foreground_lets_no_background_through_what_is_before_it() {
        let _gpu = crate::test_gpu::lock();
        let Some((device, queue)) = crate::test_gpu::device() else {
            return;
        };
        let mut wrong = Vec::new();
        for circle in [-1.5, -3.0, -6.0] {
            let beside = |foreground: f32| {
                let planes = [
                    Plane {
                        to: 128,
                        circle: foreground,
                        light: true,
                    },
                    Plane {
                        to: 220,
                        circle,
                        light: true,
                    },
                    Plane {
                        to: 448,
                        circle: -40.0,
                        light: false,
                    },
                ];
                let scene = Scene {
                    side: 448,
                    scale: 1,
                    largest: 60.0,
                    planes: &planes,
                    cutout: false,
                };
                drawn(&device, &queue, &scene)
            };
            let (alone, with) = (beside(circle), beside(60.0));
            // (the foreground reaches the column 188)
            for x in 192..448 {
                let by = with[x] - alone[x];
                if by.abs() > 0.02 {
                    wrong.push(format!(
                        "circle {circle}, column {x}: {:.3}, {:.3} without the foreground",
                        with[x], alone[x]
                    ));
                }
            }
        }
        assert!(wrong.is_empty(), "{} columns\n{}", wrong.len(), wrong.join("\n"));
    }

    /// Where the light of a blurred foreground is wrong by more than `most`:
    /// the worst of the columns from `from` to `to`, against `expected`.
    fn worst(row: &[f32], from: u32, to: u32, most: f32, expected: impl Fn(u32) -> f32) -> Option<String> {
        let off = |x: u32| row[x as usize] - expected(x);
        let x = (from..to).max_by(|&a, &b| off(a).abs().total_cmp(&off(b).abs()))?;
        (off(x).abs() > most).then(|| format!("{:.3} at column {x} instead of {:.3}", row[x as usize], expected(x)))
    }

    /// The light a foreground up to `silhouette` has left at the column `x`,
    /// on either side of it: half of it at the silhouette itself.
    fn across_the_silhouette(x: u32, silhouette: u32, circle: f32) -> f32 {
        let past = (x as f32 + 0.5 - silhouette as f32) / circle;
        if past < 0.0 {
            1.0 - past_the_silhouette(-past)
        } else {
            past_the_silhouette(past)
        }
    }

    /// A blurred foreground fades evenly across its silhouette, whatever is
    /// behind it. It was full up to it and half gone right after: a line
    /// followed its outline, and another crossed what was behind it where that
    /// came in front of the focus, full too from there on.
    #[test]
    fn a_blurred_foreground_fades_across_its_silhouette() {
        let _gpu = crate::test_gpu::lock();
        let Some((device, queue)) = crate::test_gpu::device() else {
            return;
        };
        let mut wrong = Vec::new();
        for circle in [16.0, 40.0, 64.0] {
            for behind in [-circle, -6.0, 0.0, 1.5, 3.0, 6.0] {
                for silhouette in [224, 235] {
                    let planes = [
                        Plane {
                            to: silhouette,
                            circle,
                            light: true,
                        },
                        Plane {
                            to: 448,
                            circle: behind,
                            light: false,
                        },
                    ];
                    let scene = Scene {
                        side: 448,
                        scale: 1,
                        largest: 64.0,
                        planes: &planes,
                        cutout: false,
                    };
                    let row = drawn(&device, &queue, &scene);
                    let expected = |x| across_the_silhouette(x, silhouette, circle);
                    wrong.extend(
                        worst(&row, 100, 348, 0.1, expected)
                            .map(|w| format!("circle {circle} before {behind}, silhouette at {silhouette}: {w}")),
                    );
                }
            }
        }
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }

    /// A blurred foreground narrower than its blur (a head, an arm) has no
    /// pixel its light covers whole: its own sharp image showed in the middle
    /// of its halo.
    #[test]
    fn a_blurred_foreground_narrower_than_its_blur_shows_nothing_sharp() {
        let _gpu = crate::test_gpu::lock();
        let Some((device, queue)) = crate::test_gpu::device() else {
            return;
        };
        let mut wrong = Vec::new();
        for width in [8, 24, 48] {
            for behind in [-40.0, 0.0, 3.0] {
                let (from, to) = (224 - width / 2, 224 + width / 2);
                let plane = |to, circle, light| Plane { to, circle, light };
                let planes = [plane(from, behind, false), plane(to, 48.0, true), plane(448, behind, false)];
                let scene = Scene {
                    side: 448,
                    scale: 1,
                    largest: 64.0,
                    planes: &planes,
                    cutout: false,
                };
                let row = drawn(&device, &queue, &scene);
                let expected = |x| across_the_silhouette(x, to, 48.0) - across_the_silhouette(x, from, 48.0);
                wrong.extend(worst(&row, 100, 348, 0.1, expected).map(|w| format!("{width} wide before {behind}: {w}")));
            }
        }
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }

    /// A narrow gap between two blurred surfaces (an arm along a body) is
    /// blurred away: beside it as in it, the light is what it leaves. Beside
    /// it, what is seen in it counted more than the surface past it: a crease.
    #[test]
    fn a_narrow_gap_in_a_blurred_foreground_leaves_no_crease() {
        let _gpu = crate::test_gpu::lock();
        let Some((device, queue)) = crate::test_gpu::device() else {
            return;
        };
        let mut wrong = Vec::new();
        for right in [48.0, 40.0, 30.0, 24.0] {
            // (the floor seen in it: sharp, or in front of the focus too)
            for behind in [0.0, 6.0, 12.0, 18.0, 24.0] {
                let plane = |to, circle, light| Plane { to, circle, light };
                let planes = [plane(221, 48.0, true), plane(227, behind, false), plane(448, right, true)];
                let scene = Scene {
                    side: 448,
                    scale: 1,
                    largest: 64.0,
                    planes: &planes,
                    cutout: false,
                };
                let row = drawn(&device, &queue, &scene);
                // (its four whole columns of the half resolution are 5
                // hundredths of the larger disk and up to 15 of the smaller)
                wrong.extend(worst(&row, 205, 243, 0.08, |_| 0.91).map(|w| format!("circles 48 and {right} before {behind}: {w}")));
            }
        }
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }

    /// The pixels right past a silhouette hold some of the foreground's colour
    /// (antialiased) with the depth of what is behind it: they showed sharp
    /// under its blur, a dotted line along it.
    #[test]
    fn a_blurred_foregrounds_antialiased_edge_does_not_show() {
        let _gpu = crate::test_gpu::lock();
        let Some((device, queue)) = crate::test_gpu::device() else {
            return;
        };
        let mut wrong = Vec::new();
        for circle in [16.0, 48.0] {
            for silhouette in [224, 235] {
                let plane = |to, circle, light| Plane { to, circle, light };
                let planes = [
                    plane(silhouette, circle, true),
                    plane(silhouette + 1, 0.0, true),
                    plane(448, 0.0, false),
                ];
                let scene = Scene {
                    side: 448,
                    scale: 1,
                    largest: 64.0,
                    planes: &planes,
                    cutout: false,
                };
                let row = drawn(&device, &queue, &scene);
                let expected = |x| across_the_silhouette(x, silhouette, circle);
                // (a whole pixel of it, the most there can be: some stays in the
                // half resolution's colour)
                wrong.extend(worst(&row, 100, 348, 0.2, expected).map(|w| format!("circle {circle}, silhouette at {silhouette}: {w}")));
            }
        }
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }

    /// In a cut-out photo a blurred foreground lets through, on both sides of
    /// its silhouette, what its light leaves uncovered, and its colour is
    /// never darkened by the emptiness behind it.
    #[test]
    fn a_blurred_foreground_fades_into_the_emptiness_of_a_cut_out_photo() {
        let _gpu = crate::test_gpu::lock();
        let Some((device, queue)) = crate::test_gpu::device() else {
            return;
        };
        let mut wrong = Vec::new();
        for circle in [16.0, 48.0] {
            let plane = |to, circle, light| Plane { to, circle, light };
            let planes = [plane(224, circle, true), plane(448, 0.0, false)];
            let scene = Scene {
                side: 448,
                scale: 1,
                largest: 64.0,
                planes: &planes,
                cutout: true,
            };
            let row = drawn_with_alpha(&device, &queue, &scene);
            let cover: Vec<f32> = row.iter().map(|[_, through]| 1.0 - through).collect();
            let expected = |x| across_the_silhouette(x, 224, circle);
            wrong.extend(worst(&cover, 100, 348, 0.1, expected).map(|w| format!("circle {circle}, covered: {w}")));
            // (drawn over black: what is covered is as light as the foreground)
            let light: Vec<f32> = row.iter().map(|[light, _]| *light).collect();
            wrong.extend(worst(&light, 100, 348, 0.02, |x| cover[x as usize]).map(|w| format!("circle {circle}, light: {w}")));
        }
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }

    /// A surface of a cut-out photo all but at the focus is not taken for its
    /// emptiness, which is told by a circle of its own (`EMPTY` in dof.wgsl):
    /// the photo had a hole there, along a blurred foreground.
    #[test]
    fn a_surface_near_the_focus_is_no_hole_in_a_cut_out_photo() {
        let _gpu = crate::test_gpu::lock();
        let Some((device, queue)) = crate::test_gpu::device() else {
            return;
        };
        let mut wrong = Vec::new();
        // (that circle and those around it, by half the steps the distance has
        // there: one of them is rounded to it)
        for step in -48..=48 {
            let circle = -(1.0 / 1024.0) + step as f32 / 2_097_152.0;
            let plane = |to, circle, light| Plane { to, circle, light };
            let planes = [plane(48, 4.0, true), plane(96, circle, true)];
            let scene = Scene {
                side: 96,
                scale: 1,
                largest: 4.0,
                planes: &planes,
                cutout: true,
            };
            let row = drawn_with_alpha(&device, &queue, &scene);
            let through: Vec<f32> = row.iter().map(|[_, through]| *through).collect();
            wrong.extend(worst(&through, 0, 96, 0.01, |_| 0.0).map(|w| format!("circle {circle:e}, seen through: {w}")));
        }
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }

    /// A photo drawn in parts has around each one all that its blur reads:
    /// the disk, and the tiles the map tells it of, half a tile further than
    /// they were looked for in.
    #[test]
    fn a_part_of_a_photo_has_around_it_what_its_blur_reads() {
        for largest in [1.0, 10.0, 16.0, 17.0, 48.0, 192.0, 768.0] {
            let map = (tiles_around(largest) + 1) * 2 * TILE + TILE;
            let read = map.max(largest as u32);
            let reach = |highlights| tile_reach(largest, 3.0, highlights);
            assert!(reach(false) >= read, "{largest}: {} of {read}", reach(false));
            assert!(reach(true) >= read);
        }
    }
}

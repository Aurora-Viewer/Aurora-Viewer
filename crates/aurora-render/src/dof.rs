// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/app_settings/shaders/class1/deferred/cofF.glsl,
//   newview/app_settings/shaders/class1/deferred/dofCombineF.glsl,
//   newview/pipeline.cpp,
//   newview/app_settings/shaders/class1/deferred/postDeferredF.glsl
//     Copyright (C) 2007-2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Depth of field (LLPipeline::renderDoF, newview/pipeline.cpp, and its
//! shaders cofF.glsl / postDeferredF.glsl / dofCombineF.glsl, originally
//! LGPL 2.1): the circle of confusion of Firestorm's thin lens, the blur
//! Aurora's (`shaders/dof.wgsl`): half-resolution far and near fields, the
//! near one spread from a dilated tile map, laid over the sharp image.
//! Its targets exist only while the effect is on: off, it costs nothing.

use crate::DepthOfField;
use crate::pipeline_cache::CachedPipelines;
use bytemuck::{Pod, Zeroable};
use glam::Mat4;

const HALF_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
const TILE_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::R16Float;
/// Half pixels per tile of the near blur map (TILE in dof.wgsl).
const TILE: u32 = 16;

/// How far, in pixels of the image, the depth of field of a pixel reads
/// the image around it with a blur of `max_coc` pixels at most: its disk,
/// and the near blur of its tile and the next one (the dilated map), with
/// the taps of the setup and the composite. A photo drawn in tiles draws
/// this much around each one.
pub fn tile_reach(max_coc: f32) -> u32 {
    max_coc.max(0.0).ceil() as u32 + 2 * 2 * TILE + 2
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
    /// the window's (`DepthOfField::pixel`), then padding.
    band: [f32; 4],
}

struct Targets {
    size: (u32, u32),
    half: wgpu::TextureView,
    tiles: wgpu::TextureView,
    dilated: wgpu::TextureView,
    far: wgpu::TextureView,
    near: wgpu::TextureView,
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
    targets: Option<Targets>,
}

/// What the post pass reads, given to the targets' bind group.
pub(crate) struct PostInputs<'a> {
    pub layout: &'a wgpu::BindGroupLayout,
    pub sampler: &'a wgpu::Sampler,
    pub buffer: &'a wgpu::Buffer,
    pub glow: &'a wgpu::TextureView,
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
            source: wgpu::ShaderSource::Wgsl(include_str!("shaders/dof.wgsl").into()),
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
            targets: None,
        }
    }

    /// The targets are dropped with the effect.
    pub(crate) fn release(&mut self) {
        self.targets = None;
    }

    /// Whether the targets for `size` are made (`ensure_targets` would
    /// make nothing).
    pub(crate) fn has_targets(&self, size: (u32, u32)) -> bool {
        self.targets.as_ref().is_some_and(|t| t.size == size)
    }

    /// The targets for `size`, made if needed (the renderer makes them
    /// first, checked: renderer.rs `first_use`).
    pub(crate) fn ensure_targets(&mut self, device: &wgpu::Device, size: (u32, u32), hdr: wgpu::TextureFormat, post: &PostInputs) {
        if self.targets.as_ref().is_none_or(|t| t.size != size) {
            let usage = wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING;
            let view = |label: &str, w: u32, h: u32, f: wgpu::TextureFormat| crate::renderer::make_view(device, label, w, h, f, 1, usage).1;
            let (hw, hh) = (size.0.div_ceil(2), size.1.div_ceil(2));
            let (tw, th) = (hw.div_ceil(TILE), hh.div_ceil(TILE));
            let out = view("dof out", size.0, size.1, hdr);
            let post_bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("post (dof)"),
                layout: post.layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(&out),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::Sampler(post.sampler),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: post.buffer.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 3,
                        resource: wgpu::BindingResource::TextureView(post.glow),
                    },
                ],
            });
            self.targets = Some(Targets {
                size,
                half: view("dof half", hw, hh, HALF_FORMAT),
                tiles: view("dof tiles", tw, th, TILE_FORMAT),
                dilated: view("dof tiles dilated", tw, th, TILE_FORMAT),
                far: view("dof far", hw, hh, HALF_FORMAT),
                near: view("dof near", hw, hh, HALF_FORMAT),
                out,
                post_bg,
            });
        }
    }

    /// The effect over `input` (the scene, after TAA) with the depth of the
    /// frame; returns the post pass's bind group reading the result, and the
    /// result itself for the pass that follows (the motion blur, which read
    /// `input` again and so drew the image without this effect, #5762).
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
    ) -> (&wgpu::BindGroup, &wgpu::TextureView) {
        let (hw, hh) = (size.0.div_ceil(2), size.1.div_ceil(2));
        let u = DofU {
            inv_proj: proj.inverse().to_cols_array_2d(),
            lens: [
                params.coc_scale,
                params.focus,
                params.max_coc.max(0.5),
                params.samples.clamp(8, 128) as f32,
            ],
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
            band: [params.focus_far.max(params.focus), params.pixel.max(1.0), 0.0, 0.0],
        };
        queue.write_buffer(&self.buffer, 0, bytemuck::bytes_of(&u));
        self.ensure_targets(device, size, hdr, post);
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
        run(encoder, "dof composite", &[&t.out], composite, &bg(input, &t.far, &t.near));

        (&t.post_bg, &t.out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HDR: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
    /// The rows and columns of the view.
    const SIDE: u32 = 96;

    /// A plane, dark on its left half and light on its right one, out of
    /// focus by a circle of `circle` of the view's pixels (positive in front
    /// of the focus), drawn at `scale` times the view's size and reduced to
    /// it: the light along its middle row.
    fn edge(device: &wgpu::Device, queue: &wgpu::Queue, scale: u32, circle: f32) -> Vec<f32> {
        let side = SIDE * scale;
        let near = 0.1;
        let (focus, z) = (8.0, if circle > 0.0 { 5.0 } else { 20.0 });
        let view = |label, format, usage| crate::renderer::make_view(device, label, side, side, format, 1, usage);
        let read = wgpu::TextureUsages::TEXTURE_BINDING;
        let (input, input_view) = view("test scene", HDR, read | wgpu::TextureUsages::COPY_DST);
        // (half floats: 0 and 1)
        let pixels: Vec<[u16; 4]> = (0..side * side)
            .map(|i| if i % side < side / 2 { [0; 4] } else { [0x3C00; 4] })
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
        let mut encoder = device.create_command_encoder(&Default::default());
        drop(encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &depth,
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Clear(near / z),
                    store: wgpu::StoreOp::Store,
                }),
                stencil_ops: None,
            }),
            ..Default::default()
        }));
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
                coc_scale: circle * pixel * z / (focus - z),
                focus,
                focus_far: focus,
                max_coc: 10.0 * pixel,
                pixel,
                samples: 61,
                debug: false,
                peaking: None,
            },
            HDR,
            &PostInputs {
                layout: &layout,
                sampler: &sampler,
                buffer: &post,
                glow: &input_view,
            },
            false,
        );
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: None,
            source: wgpu::ShaderSource::Wgsl(
                r#"
@group(0) @binding(0) var image: texture_2d<f32>;
@group(0) @binding(1) var<storage, read_write> row: array<f32>;
@compute @workgroup_size(1)
fn read(@builtin(global_invocation_id) id: vec3<u32>) {
    let side = arrayLength(&row);
    let scale = textureDimensions(image).x / side;
    var sum = 0.0;
    // (the middle eight rows: the gather's grain evened out)
    for (var y = 0u; y < scale * 8u; y++) {
        for (var x = 0u; x < scale; x++) {
            sum += textureLoad(image, vec2<u32>(id.x, side / 2u - 4u) * scale + vec2<u32>(x, y), 0).r;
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
            size: u64::from(SIDE) * 4,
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
            pass.dispatch_workgroups(SIDE, 1, 1);
        }
        queue.submit([encoder.finish()]);
        crate::test_gpu::read(device, queue, &row)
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
}

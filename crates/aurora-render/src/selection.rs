// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/llface.cpp, newview/llface.h, newview/pipeline.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Selected material faces: visible coverage, an exterior halo, and a brief
//! selection pulse. The mask uses the posed triangles, so closed surfaces,
//! holes and disconnected mesh islands work without topology reconstruction.
//! Screen-space passes run after post processing to avoid TAA trails and keep
//! the material untouched once the pulse ends. No work without selected faces.
//!
//! Faces picked with the build tool's Select face mode also get the Legacy
//! Viewer's face-select pattern (LLPipeline::renderSelectedFaces,
//! LLFace::renderSelected, indra/newview/pipeline.cpp and llface.cpp,
//! originally LGPL 2.1): the grid texture IMG_FACE_SELECT, white at half
//! alpha, laid on the face with the face's own texture coordinates, so it
//! follows the repeats, offset, rotation and planar mapping of the diffuse
//! (PBR: base color) map. The world's pattern is blended into the HDR scene
//! with the debug overlays, before tone mapping, as LL's renderHighlights
//! (`fs_selection_pattern_hdr` in object.wgsl); the HUDs' over the finished
//! HUD image (`begin_pattern`, `fs_selection_pattern`).

use crate::pipeline_cache::CachedPipelines;
use bytemuck::{Pod, Zeroable};
pub(crate) mod outline_batches;
mod prim_outlines;
pub(crate) use prim_outlines::PrimOutlines;
#[cfg(test)]
mod tests;

/// A selection pass only reads depth. With reversed Z a viewport at depth 1
/// passes every in-frustum fragment, including through another selected prim.
/// Clipping, XY projection and the scene depth texture are unchanged.
pub(crate) fn selection_viewport(pass: &mut wgpu::RenderPass<'_>, size: [u32; 2], occlusion: bool) {
    let min_depth = if occlusion { 0.0 } else { 1.0 };
    pass.set_viewport(0.0, 0.0, size[0] as f32, size[1] as f32, min_depth, 1.0);
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Params {
    color: [f32; 4],
    pulse: f32,
    output_srgb: f32,
    scale: f32,
    no_separator: f32,
}

pub(crate) struct Overlay {
    pub mask: wgpu::TextureView,
    horizontal: wgpu::TextureView,
    groups: [wgpu::BindGroup; 2],
    buffer: wgpu::Buffer,
    hover_groups: [wgpu::BindGroup; 2],
    hover_buffer: wgpu::Buffer,
    spread: wgpu::RenderPipeline,
    composite: wgpu::RenderPipeline,
    pub size: [u32; 2],
    output_srgb: bool,
    /// Parts resolve their nearest coverage in private depth; selection
    /// coverage continues to read the scene depth without changing it.
    write_depth: bool,
}

impl Overlay {
    pub fn new(device: &wgpu::Device, format: wgpu::TextureFormat, size: [u32; 2]) -> Self {
        Self::build(device, format, size, wgpu::TextureFormat::R8Unorm, "fs_composite")
    }

    /// The poser's hovered part (Aurora's own): its mask holds the part's
    /// share in red, graded where the weights pass to another part (a
    /// knuckle, the neck), and the subject's coverage in green. The tint
    /// fades with the share on the subject; the halo is drawn only off it,
    /// on the outer outline, never across the body at a part's seam.
    pub fn new_part(device: &wgpu::Device, format: wgpu::TextureFormat, size: [u32; 2]) -> Self {
        Self::build(device, format, size, wgpu::TextureFormat::Rg8Unorm, "fs_composite_part")
    }

    fn build(
        device: &wgpu::Device,
        format: wgpu::TextureFormat,
        size: [u32; 2],
        mask_format: wgpu::TextureFormat,
        composite_entry: &str,
    ) -> Self {
        let image = |label, format| {
            device
                .create_texture(&wgpu::TextureDescriptor {
                    label: Some(label),
                    size: wgpu::Extent3d {
                        width: size[0],
                        height: size[1],
                        depth_or_array_layers: 1,
                    },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format,
                    usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
                    view_formats: &[],
                })
                .create_view(&Default::default())
        };
        let mask = image("selected face coverage", mask_format);
        let horizontal = image("selected face horizontal halo", wgpu::TextureFormat::R8Unorm);
        let params_buffer = |label| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size: std::mem::size_of::<Params>() as u64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            })
        };
        let buffer = params_buffer("selection overlay parameters");
        let hover_buffer = params_buffer("selection hover overlay parameters");
        let texture_entry = |binding| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: false },
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        };
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("selection overlay"),
            entries: &[
                texture_entry(0),
                texture_entry(1),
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
            ],
        });
        let group = |second: &wgpu::TextureView, uniform: &wgpu::Buffer| {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("selection overlay"),
                layout: &layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(&mask),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::TextureView(second),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: uniform.as_entire_binding(),
                    },
                ],
            })
        };
        // Never bind the horizontal target while the spread pass writes it.
        let groups = [group(&mask, &buffer), group(&horizontal, &buffer)];
        let hover_groups = [group(&mask, &hover_buffer), group(&horizontal, &hover_buffer)];
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("selection overlay"),
            source: wgpu::ShaderSource::Wgsl(include_str!("shaders/selection.wgsl").into()),
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("selection overlay"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = |label, entry, format, blend| {
            device.create_render_pipeline_cached(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(&pipeline_layout),
                vertex: wgpu::VertexState {
                    module: &module,
                    entry_point: Some("vs_fullscreen"),
                    buffers: &[],
                    compilation_options: Default::default(),
                },
                fragment: Some(wgpu::FragmentState {
                    module: &module,
                    entry_point: Some(entry),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format,
                        blend,
                        write_mask: wgpu::ColorWrites::COLOR,
                    })],
                }),
                primitive: Default::default(),
                depth_stencil: None,
                multisample: Default::default(),
                multiview_mask: None,
                cache: None,
            })
        };
        let spread = pipeline("selection halo horizontal", "fs_spread", wgpu::TextureFormat::R8Unorm, None);
        let composite = pipeline(
            "selection halo composite",
            composite_entry,
            format,
            Some(wgpu::BlendState::ALPHA_BLENDING),
        );
        Self {
            mask,
            horizontal,
            groups,
            buffer,
            hover_groups,
            hover_buffer,
            spread,
            composite,
            size,
            output_srgb: format.is_srgb(),
            write_depth: mask_format == wgpu::TextureFormat::Rg8Unorm,
        }
    }

    pub fn update(&self, queue: &wgpu::Queue, color: [f32; 4], pulse: f32, scale: f32) {
        queue.write_buffer(
            &self.buffer,
            0,
            bytemuck::bytes_of(&Params {
                color,
                pulse,
                output_srgb: f32::from(self.output_srgb),
                scale: scale.clamp(0.75, 3.0),
                no_separator: 0.0,
            }),
        );
    }

    /// Thinner exterior outline for hover targets so they stay distinct from
    /// already-selected silhouettes.
    pub fn update_hover(&self, queue: &wgpu::Queue, color: [f32; 4], scale: f32) {
        queue.write_buffer(
            &self.hover_buffer,
            0,
            bytemuck::bytes_of(&Params {
                color,
                pulse: 0.0,
                output_srgb: f32::from(self.output_srgb),
                scale: (scale * 0.42).clamp(0.32, 1.5),
                no_separator: 1.0,
            }),
        );
    }

    pub fn begin_mask<'a>(&self, encoder: &'a mut wgpu::CommandEncoder, depth: &wgpu::TextureView) -> wgpu::RenderPass<'a> {
        encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("selected face coverage"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &self.mask,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: depth,
                depth_ops: self.write_depth.then_some(wgpu::Operations {
                    load: wgpu::LoadOp::Load,
                    store: wgpu::StoreOp::Store,
                }),
                stencil_ops: None,
            }),
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        })
    }

    pub fn encode(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        timestamps: Option<wgpu::RenderPassTimestampWrites<'_>>,
    ) {
        self.encode_with(encoder, target, timestamps, &self.groups);
    }

    pub fn encode_hover(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        timestamps: Option<wgpu::RenderPassTimestampWrites<'_>>,
    ) {
        self.encode_with(encoder, target, timestamps, &self.hover_groups);
    }

    fn encode_with(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        mut timestamps: Option<wgpu::RenderPassTimestampWrites<'_>>,
        groups: &[wgpu::BindGroup; 2],
    ) {
        for (i, (view, pipeline)) in [(&self.horizontal, &self.spread), (target, &self.composite)]
            .into_iter()
            .enumerate()
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("selection exterior halo"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: if i == 0 {
                            wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT)
                        } else {
                            wgpu::LoadOp::Load
                        },
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: if i == 1 { timestamps.take() } else { None },
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_pipeline(pipeline);
            pass.set_bind_group(0, &groups[i], &[]);
            pass.draw(0..3, 0..1);
        }
    }
}

/// The HUD face-select pattern's pass: blended over `target` (the finished
/// HUD image) behind the depth of what was drawn there, which it reads only.
pub(crate) fn begin_pattern<'a>(
    encoder: &'a mut wgpu::CommandEncoder,
    target: &wgpu::TextureView,
    depth: &wgpu::TextureView,
) -> wgpu::RenderPass<'a> {
    encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some("selected face pattern"),
        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
            view: target,
            depth_slice: None,
            resolve_target: None,
            ops: wgpu::Operations {
                load: wgpu::LoadOp::Load,
                store: wgpu::StoreOp::Store,
            },
        })],
        depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
            view: depth,
            depth_ops: None,
            stencil_ops: None,
        }),
        timestamp_writes: None,
        occlusion_query_set: None,
        multiview_mask: None,
    })
}

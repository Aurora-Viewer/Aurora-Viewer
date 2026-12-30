// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/pipeline.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//     with changes by Kitty Barnett (SL:KB, the resolution multiplier)
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! RenderResolutionDivisor, following LLPipeline::allocateScreenBuffer
//! (pipeline.cpp, originally LGPL 2.1). Only the 3D targets shrink; HUDs,
//! world labels, overlays and viewer controls retain their window resolution.
//! The user scale follows RenderResolutionMultiplier in the same reference:
//! an RLVa divisor takes precedence over the optional multiplier. User scaling
//! combines reconstruction and CAS sharpening; RLVa keeps nearest pixels.

use crate::pipeline_cache::CachedPipelines;

pub(crate) fn size(window: (u32, u32), divisor: u32) -> (u32, u32) {
    let (w, h) = (window.0.max(1), window.1.max(1));
    let divisor = divisor.max(1).min(w.min(h).saturating_sub(1).max(1));
    ((w / divisor).max(1), (h / divisor).max(1))
}

pub(crate) fn pixel(pixel: (u32, u32), window: (u32, u32), scene: (u32, u32)) -> (u32, u32) {
    if pixel.0 >= window.0 || pixel.1 >= window.1 {
        return (u32::MAX, u32::MAX);
    }
    (
        (u64::from(pixel.0) * u64::from(scene.0) / u64::from(window.0.max(1))) as u32,
        (u64::from(pixel.1) * u64::from(scene.1) / u64::from(window.1.max(1))) as u32,
    )
}

pub(crate) fn render_size(window: (u32, u32), divisor: u32, percent: u32) -> (u32, u32) {
    let (w, h) = size(window, divisor);
    if divisor > 1 {
        return (w, h);
    }
    let percent = u64::from(percent.clamp(50, 100));
    (
        ((u64::from(w) * percent / 100) as u32).max(1),
        ((u64::from(h) * percent / 100) as u32).max(1),
    )
}

/// The CAS strength of the post pass and of the world's upscale, in that
/// order: one of them sharpens, never both. `cas` is off without HDR (the
/// Legacy Viewer's gammaCorrect skips CAS) and under FSR (its own RCAS).
pub(crate) fn sharpening(strength: f32, cas: bool, spatial_upscale: bool) -> (f32, f32) {
    let strength = if cas { strength.clamp(0.0, 1.0) } else { 0.0 };
    if spatial_upscale { (0.0, strength) } else { (strength, 0.0) }
}

/// How the upscale reads the reduced world: the format of the view it reads
/// through, whether the shader decodes sRGB itself, and whether it encodes
/// its result. The filter works on linear colours and reads twelve to sixteen
/// texels per pixel: where the window's format has an sRGB twin the GPU
/// decodes them (the same conversion, done by the texture unit), and the
/// shader keeps the one conversion back. Nearest pixels (RLVa) are copied as
/// stored.
pub(crate) fn reading(format: wgpu::TextureFormat, smooth: bool) -> (wgpu::TextureFormat, bool, bool) {
    if !smooth {
        return (format, false, false);
    }
    let twin = format.add_srgb_suffix();
    (twin, !twin.is_srgb(), !format.is_srgb())
}

pub(crate) struct Scaled {
    pub smooth: bool,
    pub texture: wgpu::Texture,
    pub view: wgpu::TextureView,
    pipeline: wgpu::RenderPipeline,
    group: wgpu::BindGroup,
    params: wgpu::Buffer,
}

impl Scaled {
    pub fn new(device: &wgpu::Device, format: wgpu::TextureFormat, size: (u32, u32), smooth: bool) -> Self {
        let (read_format, decode, encode) = reading(format, smooth);
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("RLVa reduced scene"),
            size: wgpu::Extent3d {
                width: size.0.max(1),
                height: size.1.max(1),
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: if read_format == format {
                &[]
            } else {
                std::slice::from_ref(&read_format)
            },
        });
        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        let read = texture.create_view(&wgpu::TextureViewDescriptor {
            format: Some(read_format),
            ..Default::default()
        });
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("RLVa resolution"),
            source: wgpu::ShaderSource::Wgsl(include_str!("../shaders/rlva_resolution.wgsl").into()),
        });
        let pipeline = device.create_render_pipeline_cached(&wgpu::RenderPipelineDescriptor {
            label: Some("RLVa resolution"),
            layout: None,
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_main"),
                compilation_options: wgpu::PipelineCompilationOptions {
                    constants: &[
                        ("spatial_upscale", f64::from(smooth)),
                        ("decode_input", f64::from(decode)),
                        ("encode_output", f64::from(encode)),
                    ],
                    ..Default::default()
                },
                targets: &[Some(wgpu::ColorTargetState {
                    format,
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
        let params = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("world upscale sharpness"),
            size: 16,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("RLVa reduced scene"),
            layout: &pipeline.get_bind_group_layout(0),
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&read),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: params.as_entire_binding(),
                },
            ],
        });
        Self {
            smooth,
            texture,
            view,
            pipeline,
            group,
            params,
        }
    }

    pub fn size(&self) -> (u32, u32) {
        (self.texture.width(), self.texture.height())
    }

    pub fn encode(&self, queue: &wgpu::Queue, encoder: &mut wgpu::CommandEncoder, target: &wgpu::TextureView, sharpness: f32) {
        queue.write_buffer(&self.params, 0, bytemuck::cast_slice(&[sharpness.clamp(0.0, 1.0), 0.0, 0.0, 0.0]));
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("RLVa scene upscale"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: target,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                    store: wgpu::StoreOp::Store,
                },
            })],
            ..Default::default()
        });
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &self.group, &[]);
        pass.draw(0..3, 0..1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rlva_resolution_scales_real_targets_and_maps_window_picks_with_reference_bounds() {
        assert_eq!(size((1440, 1000), 4), (360, 250));
        assert_eq!(size((1441, 1001), 4), (360, 250));
        assert_eq!(size((1440, 1000), 0), (1440, 1000));
        assert_eq!(size((1440, 1000), u32::MAX), (1, 1));
        assert_eq!(size((1, 0), 4), (1, 1));
        assert_eq!(pixel((1439, 999), (1440, 1000), (360, 250)), (359, 249));
        assert_eq!(pixel((720, 500), (1440, 1000), (360, 250)), (180, 125));
        assert_eq!(pixel((1440, 0), (1440, 1000), (360, 250)), (u32::MAX, u32::MAX));
    }

    #[test]
    fn render_scale_preserves_native_size_and_rlva_restrictions() {
        assert_eq!(render_size((3456, 2112), 1, 100), (3456, 2112));
        assert_eq!(render_size((3456, 2112), 1, 50), (1728, 1056));
        assert_eq!(render_size((1441, 1001), 4, 75), (360, 250));
        assert_eq!(render_size((1, 0), u32::MAX, 0), (1, 1));
        assert_eq!(pixel((1728, 1056), (3456, 2112), (1728, 1056)), (864, 528));
    }

    #[test]
    fn the_gpu_decodes_the_reduced_world_where_its_format_has_an_srgb_twin() {
        use wgpu::TextureFormat as F;
        // (the format the filter reads through, the shader decodes, the shader encodes)
        assert_eq!(reading(F::Bgra8Unorm, true), (F::Bgra8UnormSrgb, false, true));
        assert_eq!(reading(F::Rgba8Unorm, true), (F::Rgba8UnormSrgb, false, true));
        assert_eq!(reading(F::Bgra8UnormSrgb, true), (F::Bgra8UnormSrgb, false, false));
        assert_eq!(reading(F::Rgba16Float, true), (F::Rgba16Float, true, true));
        // nearest pixels (RLVa) copy the stored values as they are
        assert_eq!(reading(F::Bgra8Unorm, false), (F::Bgra8Unorm, false, false));
    }

    #[test]
    fn sharpening_runs_once_and_hdr_off_disables_it() {
        assert_eq!(sharpening(0.4, true, false), (0.4, 0.0));
        assert_eq!(sharpening(0.4, true, true), (0.0, 0.4));
        assert_eq!(sharpening(1.5, true, true), (0.0, 1.0));
        assert_eq!(sharpening(-1.0, true, false), (0.0, 0.0));
        for scaled in [false, true] {
            assert_eq!(sharpening(0.8, false, scaled), (0.0, 0.0));
            assert_eq!(sharpening(0.0, true, scaled), (0.0, 0.0));
        }
    }
}

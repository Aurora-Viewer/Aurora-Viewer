//! `AURORA_RT_LIGHTS_DIAG` (docs/TESTING.md): what the traced shadows'
//! history did with each pixel this frame, in colours over the image
//! (shaders/rt_lights_debug.wgsl). The notes are those rt_lights.wgsl
//! `cs_lights_reuse` writes with the diagnosis (rt_shadows.rs
//! `lights_diag`, `Targets::lights_note`). The same pass draws the bar of
//! `AURORA_RT_AB` (rt_shadows.rs `ab_marker`), alone when no view is asked.

use crate::pipeline_cache::CachedPipelines;
use bytemuck::{Pod, Zeroable};

/// The views (rt_lights_debug.wgsl `SUN`; any other number the lamps'):
/// the sun's history, and the local lights' share's.
pub(crate) const SUN: u32 = 1;
pub(crate) const LAMPS: u32 = 2;
/// What stopped the sun's first ray of each pixel (rt_shadows.rs
/// `RAYS_NOTED`); with seconds, what stopped it, how far, which object,
/// then the bare image, each that long.
pub(crate) const RAYS: u32 = 3;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Params {
    /// x: the view, y: `AURORA_RT_AB`'s marker.
    view: [f32; 4],
}

pub(crate) struct LightsDebug {
    layout: wgpu::BindGroupLayout,
    pipeline: wgpu::RenderPipeline,
    buffer: wgpu::Buffer,
    view: u32,
    /// The seconds the view stays on, then off, so that the picture under it
    /// is seen at the same place (0: always on).
    blink: f32,
    since: std::time::Instant,
}

impl LightsDebug {
    pub(crate) fn new(device: &wgpu::Device, format: wgpu::TextureFormat, view: u32, blink: f32) -> Self {
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("rt lights debug"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Uint,
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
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
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("rt lights debug"),
            source: wgpu::ShaderSource::Wgsl(include_str!("shaders/rt_lights_debug.wgsl").into()),
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("rt lights debug"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = device.create_render_pipeline_cached(&wgpu::RenderPipelineDescriptor {
            label: Some("rt lights debug"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some("fs_main"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::COLOR,
                })],
            }),
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            multiview_mask: None,
            cache: None,
        });
        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("rt lights debug"),
            size: std::mem::size_of::<Params>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        Self {
            layout,
            pipeline,
            buffer,
            view,
            blink,
            since: std::time::Instant::now(),
        }
    }

    /// Draw the view over the whole of `output`, from the frame's `notes`.
    pub(crate) fn encode(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        notes: &wgpu::TextureView,
        output: &wgpu::TextureView,
        // `AURORA_RT_AB`'s marker (rt_shadows.rs `ab_marker`)
        marker: f32,
    ) {
        let turn = if self.blink > 0.0 {
            (self.since.elapsed().as_secs_f32() / self.blink) as u64
        } else {
            0
        };
        let (hidden, part) = if self.view == RAYS {
            (turn % 4 == 3, turn % 4)
        } else {
            (turn % 2 == 1, 0)
        };
        let view = if hidden { 0 } else { self.view };
        if view == 0 && marker == 0.0 {
            return;
        }
        let params = Params {
            view: [view as f32, marker, part as f32, 0.0],
        };
        queue.write_buffer(&self.buffer, 0, bytemuck::bytes_of(&params));
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("rt lights debug"),
            layout: &self.layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(notes),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: self.buffer.as_entire_binding(),
                },
            ],
        });
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("rt lights debug"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: output,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Load,
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &group, &[]);
        pass.draw(0..3, 0..1);
    }
}

#[cfg(test)]
mod tests {
    // The view is only built when `AURORA_RT_LIGHTS_DIAG` asks for it: a
    // mistake in its shader would otherwise wait for that launch.
    #[test]
    fn the_views_shader_is_valid() {
        let module = naga::front::wgsl::parse_str(include_str!("shaders/rt_lights_debug.wgsl")).expect("rt_lights_debug.wgsl parses");
        naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::all())
            .validate(&module)
            .expect("rt_lights_debug.wgsl is valid");
    }
}

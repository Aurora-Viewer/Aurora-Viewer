//! Build mode outlines for individual prims, including visible boundaries
//! between touching prims. World and HUD each use their own scene depth.

use crate::pipeline_cache::CachedPipelines;

pub(crate) struct PrimOutlines {
    pub size: [u32; 2],
    ids: wgpu::TextureView,
    depth: Option<wgpu::TextureView>,
    parameters: wgpu::Buffer,
    /// Over the image as it is, and leaving its cover there
    /// (`super::over_image`), each with the group of its own layout.
    composite: [(wgpu::RenderPipeline, wgpu::BindGroup); 2],
    child_color: [f32; 3],
}

impl PrimOutlines {
    pub fn new(device: &wgpu::Device, format: wgpu::TextureFormat, size: [u32; 2]) -> Self {
        Self::make(device, format, size, false)
    }

    pub fn new_transparent(device: &wgpu::Device, format: wgpu::TextureFormat, size: [u32; 2]) -> Self {
        Self::make(device, format, size, true)
    }

    fn make(device: &wgpu::Device, format: wgpu::TextureFormat, size: [u32; 2], transparent: bool) -> Self {
        let target = |label, format, usage| {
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
                    usage: wgpu::TextureUsages::RENDER_ATTACHMENT | usage,
                    view_formats: &[],
                })
                .create_view(&Default::default())
        };
        let ids = target(
            "selected prim IDs",
            if transparent {
                wgpu::TextureFormat::Rgba8Uint
            } else {
                wgpu::TextureFormat::R32Uint
            },
            wgpu::TextureUsages::TEXTURE_BINDING,
        );
        let depth = (!transparent).then(|| {
            target(
                "selected prim depth",
                wgpu::TextureFormat::Depth32Float,
                wgpu::TextureUsages::COPY_DST,
            )
        });
        let parameters = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("selected prim outline parameters"),
            size: 32,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("selected prim outlines"),
            source: wgpu::ShaderSource::Wgsl(include_str!("../shaders/prim_outlines.wgsl").into()),
        });
        let composite = [false, true].map(|covers| {
            let pipeline = device.create_render_pipeline_cached(&wgpu::RenderPipelineDescriptor {
                label: Some("selected prim outlines"),
                layout: None,
                vertex: wgpu::VertexState {
                    module: &module,
                    entry_point: Some("vs_fullscreen"),
                    buffers: &[],
                    compilation_options: Default::default(),
                },
                fragment: Some(wgpu::FragmentState {
                    module: &module,
                    entry_point: Some(if transparent { "fs_transparent_outlines" } else { "fs_outline" }),
                    compilation_options: Default::default(),
                    targets: &[Some(super::over_image(format, covers))],
                }),
                primitive: Default::default(),
                depth_stencil: None,
                multisample: Default::default(),
                multiview_mask: None,
                cache: None,
            });
            let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("selected prim outlines"),
                layout: &pipeline.get_bind_group_layout(0),
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(&ids),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: parameters.as_entire_binding(),
                    },
                ],
            });
            (pipeline, group)
        });
        // Match SilhouetteChildColor (SL-MidBlue).
        let srgb = [0.3_f32, 0.6, 0.9];
        let child_color = if format.is_srgb() {
            srgb.map(|c| ((c + 0.055) / 1.055).powf(2.4))
        } else {
            srgb
        };
        Self {
            size,
            ids,
            depth,
            parameters,
            composite,
            child_color,
        }
    }

    pub fn begin_mask<'a>(&self, encoder: &'a mut wgpu::CommandEncoder, source_depth: &wgpu::TextureView) -> wgpu::RenderPass<'a> {
        // Resolve opaque prim IDs against the scene, without modifying its depth.
        let depth = self.depth.as_ref().expect("opaque outline depth");
        encoder.copy_texture_to_texture(
            source_depth.texture().as_image_copy(),
            depth.texture().as_image_copy(),
            depth.texture().size(),
        );
        self.mask_pass(encoder, depth, true)
    }

    pub fn begin_transparent<'a>(
        &self,
        encoder: &'a mut wgpu::CommandEncoder,
        source_depth: &wgpu::TextureView,
        occlusion: bool,
    ) -> wgpu::RenderPass<'a> {
        // Each channel contains screen-disjoint prims. Faces of one prim all
        // write the same label, so no selected surface has to hide another.
        let mut pass = self.mask_pass(encoder, source_depth, false);
        if !occlusion {
            super::selection_viewport(&mut pass, self.size, false);
        }
        pass
    }

    fn mask_pass<'a>(&self, encoder: &'a mut wgpu::CommandEncoder, depth: &wgpu::TextureView, write_depth: bool) -> wgpu::RenderPass<'a> {
        encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("selected prim IDs"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &self.ids,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: depth,
                depth_ops: write_depth.then_some(wgpu::Operations {
                    load: wgpu::LoadOp::Load,
                    store: wgpu::StoreOp::Discard,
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
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        covers: bool,
        scale: f32,
        timestamps: Option<wgpu::RenderPassTimestampWrites<'_>>,
    ) {
        self.encode_region(
            queue,
            encoder,
            target,
            covers,
            scale,
            timestamps,
            [0, 0, self.size[0], self.size[1]],
        );
    }

    pub fn encode_region(
        &self,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        covers: bool,
        scale: f32,
        timestamps: Option<wgpu::RenderPassTimestampWrites<'_>>,
        scissor: [u32; 4],
    ) {
        self.update(queue, scale, target);
        self.composite(encoder, target, covers, timestamps, scissor);
    }

    pub fn update(&self, queue: &wgpu::Queue, scale: f32, target: &wgpu::TextureView) {
        let [r, g, b] = self.child_color;
        let rx = self.size[0] as f32 / target.texture().width() as f32;
        let ry = self.size[1] as f32 / target.texture().height() as f32;
        queue.write_buffer(
            &self.parameters,
            0,
            bytemuck::bytes_of(&[r, g, b, scale.clamp(0.75, 3.0), rx, ry, 0.0, 0.0]),
        );
    }

    pub fn composite(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        covers: bool,
        timestamps: Option<wgpu::RenderPassTimestampWrites<'_>>,
        scissor: [u32; 4],
    ) {
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("selected prim outlines"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: target,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Load,
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: timestamps,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        let (pipeline, group) = &self.composite[usize::from(covers)];
        pass.set_pipeline(pipeline);
        let [x, y, w, h] = display_scissor(scissor, self.size, [target.texture().width(), target.texture().height()]);
        pass.set_scissor_rect(x, y, w, h);
        pass.set_bind_group(0, group, &[]);
        pass.draw(0..3, 0..1);
    }
}

/// A conservatively rounded display rectangle for a region of the ID mask.
fn display_scissor([x, y, w, h]: [u32; 4], mask: [u32; 2], display: [u32; 2]) -> [u32; 4] {
    if mask == display {
        return [x, y, w, h];
    }
    let axis = |start, len, src: u32, dst: u32| {
        let lo = u64::from(start) * u64::from(dst) / u64::from(src);
        let hi = (u64::from(start + len) * u64::from(dst)).div_ceil(u64::from(src));
        (lo as u32, (hi - lo) as u32)
    };
    let (x, w) = axis(x, w, mask[0], display[0]);
    let (y, h) = axis(y, h, mask[1], display[1]);
    [x, y, w, h]
}

#[test]
fn composition_covers_the_whole_mask_region_at_fractional_ratios() {
    let mask = [5, 7];
    let display = [9, 10];
    assert_eq!(display_scissor([1, 2, 3, 5], mask, display), [1, 2, 7, 8]);
    assert_eq!(display_scissor([4, 6, 1, 1], mask, display), [7, 8, 2, 2]);
    assert_eq!(display_scissor([0, 0, 5, 7], mask, display), [0, 0, 9, 10]);
}

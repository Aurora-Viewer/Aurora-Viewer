//! The HUDs of a cut-out photo (cutout.rs, `FrameParams::cutout`; an Aurora
//! addition). The photo keeps a straight alpha: the color of a pixel is its
//! subject's own, however little of it is covered, and black where nothing
//! is. Blended straight into it, a see-through part of a HUD over the empty
//! background mixed with that black: a white glass at half came out grey.
//! No blend state writes a straight alpha over another, so the HUDs are
//! drawn in a layer of their own, then laid over the photo by a pass that
//! reads both (hud_layer.wgsl). Elsewhere the picture is opaque and the
//! HUDs go straight into it.

use crate::pipeline_cache::CachedPipelines;

pub(crate) struct HudLayer {
    size: (u32, u32),
    format: wgpu::TextureFormat,
    /// The HUDs over nothing, their color multiplied by their coverage.
    pub view: wgpu::TextureView,
    /// The photo under them, copied: a pass does not read what it writes.
    under: wgpu::Texture,
    group: wgpu::BindGroup,
    pipeline: wgpu::RenderPipeline,
}

impl HudLayer {
    pub fn fits(&self, size: (u32, u32), format: wgpu::TextureFormat) -> bool {
        self.size == size && self.format == format
    }

    pub fn new(device: &wgpu::Device, format: wgpu::TextureFormat, size: (u32, u32)) -> Self {
        let texture = |label, usage| {
            device.create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size: wgpu::Extent3d {
                    width: size.0,
                    height: size.1,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage: usage | wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            })
        };
        let under = texture("photo under its HUDs", wgpu::TextureUsages::COPY_DST);
        let view = texture("photo HUDs", wgpu::TextureUsages::RENDER_ATTACHMENT).create_view(&Default::default());
        let entry = |binding| wgpu::BindGroupLayoutEntry {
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
            label: Some("photo HUDs"),
            entries: &[entry(0), entry(1)],
        });
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("photo HUDs"),
            layout: &layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&under.create_view(&Default::default())),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&view),
                },
            ],
        });
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("photo HUDs"),
            source: wgpu::ShaderSource::Wgsl(include_str!("shaders/hud_layer.wgsl").into()),
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("photo HUDs"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = device.create_render_pipeline_cached(&wgpu::RenderPipelineDescriptor {
            label: Some("photo HUDs"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("vs_fullscreen"),
                buffers: &[],
                compilation_options: Default::default(),
            },
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some("fs_over"),
                compilation_options: Default::default(),
                targets: &[Some(format.into())],
            }),
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            multiview_mask: None,
            cache: None,
        });
        HudLayer {
            size,
            format,
            view,
            under,
            group,
            pipeline,
        }
    }

    /// Lay the HUDs drawn in `view` over `photo`, whose view is `target`.
    pub fn encode(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        photo: &wgpu::Texture,
        target: &wgpu::TextureView,
        timestamp_writes: Option<wgpu::RenderPassTimestampWrites>,
    ) {
        encoder.copy_texture_to_texture(photo.as_image_copy(), self.under.as_image_copy(), self.under.size());
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("photo HUDs"),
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
            timestamp_writes,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &self.group, &[]);
        pass.draw(0..3, 0..1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;

    /// `photo` (a row of pixels) once HUDs of the color `huds` everywhere
    /// (multiplied by its alpha) are laid over it; none without an adapter.
    fn laid(photo: &[[u8; 4]], huds: [f64; 4]) -> Option<Vec<[u8; 4]>> {
        let instance = wgpu::Instance::default();
        let adapter = pollster::block_on(instance.request_adapter(&Default::default())).ok()?;
        let (device, queue) = pollster::block_on(adapter.request_device(&Default::default())).ok()?;
        let size = (photo.len() as u32, 1);
        let layer = HudLayer::new(&device, FORMAT, size);
        assert!(layer.fits(size, FORMAT) && !layer.fits((size.0, 2), FORMAT));
        let picture = device.create_texture(&wgpu::TextureDescriptor {
            label: None,
            size: wgpu::Extent3d {
                width: size.0,
                height: 1,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        queue.write_texture(
            picture.as_image_copy(),
            &photo.concat(),
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(size.0 * 4),
                rows_per_image: None,
            },
            picture.size(),
        );
        let out = device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: crate::readback::readback_size(256),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder = device.create_command_encoder(&Default::default());
        drop(encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: None,
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &layer.view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color {
                        r: huds[0],
                        g: huds[1],
                        b: huds[2],
                        a: huds[3],
                    }),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        }));
        layer.encode(&mut encoder, &picture, &picture.create_view(&Default::default()), None);
        encoder.copy_texture_to_buffer(
            picture.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &out,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(256),
                    rows_per_image: None,
                },
            },
            picture.size(),
        );
        queue.submit([encoder.finish()]);
        out.slice(..).map_async(wgpu::MapMode::Read, |r| r.expect("the read back maps"));
        device.poll(wgpu::PollType::wait_indefinitely()).ok()?;
        let bytes = out.slice(..).get_mapped_range().expect("mapped").to_vec();
        Some(bytes.chunks(4).take(photo.len()).map(|p| [p[0], p[1], p[2], p[3]]).collect())
    }

    #[test]
    fn a_see_through_hud_keeps_its_color_over_nothing_and_blends_over_the_subject() {
        let _gpu = crate::test_gpu::lock();
        // nothing, the subject, its soft edge
        let photo = [[0, 0, 0, 0], [200, 0, 0, 255], [100, 50, 20, 128]];
        // a white glass at half
        let Some(got) = laid(&photo, [0.5; 4]) else {
            eprintln!("no GPU adapter: skipped");
            return;
        };
        let near = |a: [u8; 4], b: [u8; 4]| a.iter().zip(b).all(|(a, b)| a.abs_diff(b) <= 2);
        assert!(near(got[0], [255, 255, 255, 128]), "white, not grey: {:?}", got[0]);
        assert!(near(got[1], [228, 128, 128, 255]), "as over an opaque picture: {:?}", got[1]);
        // the edge is a third of what shows there: 0.251 of 0.751
        assert!(near(got[2], [203, 187, 176, 191]), "{:?}", got[2]);
        // an opaque HUD hides what is under it
        let got = laid(&photo, [0.2, 0.4, 0.6, 1.0]).expect("drawn before");
        assert!(got.iter().all(|&px| near(px, [51, 102, 153, 255])), "{got:?}");
    }

    #[test]
    fn a_photo_without_a_hud_over_it_stays_as_it_was() {
        let _gpu = crate::test_gpu::lock();
        let photo = [[0, 0, 0, 0], [7, 201, 90, 255], [100, 50, 20, 3]];
        if let Some(got) = laid(&photo, [0.0; 4]) {
            assert_eq!(got, photo);
        }
    }
}

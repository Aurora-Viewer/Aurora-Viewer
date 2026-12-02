use super::*;

/// Render labeled, depth-tested patches through the real prim mask and composition.
#[test]
#[ignore = "requires a Vulkan device"]
fn prim_outlines_follow_labels_holes_and_visible_depth() {
    let _gpu = crate::test_gpu::lock();
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
        backends: crate::BACKENDS,
        ..wgpu::InstanceDescriptor::new_without_display_handle()
    });
    let adapter = pollster::block_on(instance.request_adapter(&Default::default())).expect("Vulkan adapter");
    let (device, queue) = pollster::block_on(adapter.request_device(&Default::default())).expect("device");
    let outline = PrimOutlines::new(&device, wgpu::TextureFormat::Rgba8Unorm, [64, 64]);
    let size = wgpu::Extent3d {
        width: 64,
        height: 64,
        depth_or_array_layers: 1,
    };
    let texture = |format, usage| {
        device.create_texture(&wgpu::TextureDescriptor {
            label: None,
            size,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage,
            view_formats: &[],
        })
    };
    let depth = texture(
        wgpu::TextureFormat::Depth32Float,
        wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
    );
    let source_depth = depth.create_view(&Default::default());
    let output = texture(
        wgpu::TextureFormat::Rgba8Unorm,
        wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC | wgpu::TextureUsages::COPY_DST,
    );
    let target = output.create_view(&Default::default());
    let layout = wgpu::TexelCopyBufferLayout {
        offset: 0,
        bytes_per_row: Some(256),
        rows_per_image: Some(64),
    };
    let readback = device.create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size: crate::readback::readback_size(64 * 64 * 4),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("selected prim test patches"),
        source: wgpu::ShaderSource::Wgsl(
            r#"
            struct Vertex { @builtin(position) pos: vec4<f32>, @location(0) @interpolate(flat) id: u32 }
            @vertex fn vs(@builtin(vertex_index) i: u32, @builtin(instance_index) id: u32) -> Vertex {
                let p = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
                let z = select(select(0.5, 0.2, id == 7u), 0.8, (id & 0x80000000u) != 0u);
                return Vertex(vec4<f32>(p * 2.0 - 1.0, z, 1.0), id);
            }
            @fragment fn fs(v: Vertex) -> @location(0) u32 { return v.id; }
            @fragment fn fs_transparent(v: Vertex) -> @location(0) vec4<u32> {
                return vec4<u32>(select(1u, 2u, (v.id & 0x80000000u) != 0u));
            }
        "#
            .into(),
        ),
    });
    let mask_pipeline = |entry_point, format, write_mask, depth_write| {
        device.create_render_pipeline_cached(&wgpu::RenderPipelineDescriptor {
            label: None,
            layout: None,
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs"),
                buffers: &[],
                compilation_options: Default::default(),
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some(entry_point),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: None,
                    write_mask,
                })],
            }),
            primitive: Default::default(),
            depth_stencil: Some(wgpu::DepthStencilState {
                format: wgpu::TextureFormat::Depth32Float,
                depth_write_enabled: Some(depth_write),
                depth_compare: Some(wgpu::CompareFunction::GreaterEqual),
                stencil: Default::default(),
                bias: Default::default(),
            }),
            multisample: Default::default(),
            multiview_mask: None,
            cache: None,
        })
    };
    let labels = mask_pipeline("fs", wgpu::TextureFormat::R32Uint, wgpu::ColorWrites::ALL, true);
    let background = [29u8, 41, 71, 255];
    let material = background.repeat(64 * 64);
    let root = |p: &[u8]| p[0] > 200 && p[1] > 200 && p[2] < 30;
    let child = |p: &[u8]| p[0] < 120 && p[1] > 90 && p[2] > 170;
    let read = |mut encoder: wgpu::CommandEncoder| {
        encoder.copy_texture_to_buffer(
            output.as_image_copy(),
            wgpu::TexelCopyBufferInfo { buffer: &readback, layout },
            size,
        );
        queue.submit([encoder.finish()]);
        readback.map_async(wgpu::MapMode::Read, .., |result| result.expect("readback"));
        device.poll(wgpu::PollType::wait_indefinitely()).expect("GPU completion");
        let pixels = readback.get_mapped_range(..).expect("mapped pixels").to_vec();
        readback.unmap();
        pixels
    };
    for scale in [1.0, 1.5, 3.0] {
        queue.write_texture(output.as_image_copy(), &material, layout, size);
        let mut encoder = device.create_command_encoder(&Default::default());
        {
            let _pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: None,
                color_attachments: &[],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &source_depth,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(0.35),
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: None,
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
        }
        {
            let mut pass = outline.begin_mask(&mut encoder, &source_depth);
            pass.set_pipeline(&labels);
            let mut patch = |id, x, y, w, h| {
                pass.set_scissor_rect(x, y, w, h);
                pass.draw(0..3, id..id + 1);
            };
            const CHILD: u32 = 0x8000_0003;
            patch(1, 3, 8, 9, 28);
            patch(1, 12, 8, 9, 28); // another material on the same prim
            patch(2, 21, 8, 14, 8);
            patch(2, 21, 25, 14, 11);
            patch(2, 21, 16, 3, 9);
            patch(2, 31, 16, 4, 9); // four patches around a hole
            patch(CHILD, 35, 8, 19, 28);
            patch(CHILD, 61, 16, 1, 1);
            patch(7, 3, 48, 7, 7); // behind the opaque scene
            patch(CHILD, 43, 44, 9, 10);
            patch(8, 43, 44, 9, 10); // farther selected prim submitted last
        }
        outline.encode(&queue, &mut encoder, &target, scale, None);
        let bytes = read(encoder);
        let pixel = |x: usize, y: usize| &bytes[(y * 64 + x) * 4..(y * 64 + x + 1) * 4];
        assert_eq!(pixel(12, 22), background, "no seam between material faces");
        assert!(root(pixel(20, 12)) && root(pixel(21, 12)), "two touching roots");
        assert!(root(pixel(34, 12)) && child(pixel(35, 12)), "a root touching its child");
        assert!(root(pixel(24, 20)), "inner edge of the hole");
        assert_eq!(pixel(27, 20), background, "the middle of the hole stays clear");
        assert!(child(pixel(61, 16)) && child(pixel(60, 16)), "isolated one-pixel prim");
        assert_eq!(pixel(3, 51), background, "occluded by the original scene depth");
        assert!(child(pixel(43, 49)), "the front selected prim owns the visible contour");
    }

    // See the selected opaque furniture through four selected transparent panes.
    // Each pane owns a separate channel, including both material faces of pane 2.
    let glass = PrimOutlines::new_transparent(&device, wgpu::TextureFormat::Rgba8Unorm, [64, 64]);
    let channels = [
        wgpu::ColorWrites::RED,
        wgpu::ColorWrites::GREEN,
        wgpu::ColorWrites::BLUE,
        wgpu::ColorWrites::ALPHA,
    ]
    .map(|mask| mask_pipeline("fs_transparent", wgpu::TextureFormat::Rgba8Uint, mask, false));
    queue.write_texture(output.as_image_copy(), &material, layout, size);
    let mut encoder = device.create_command_encoder(&Default::default());
    {
        let mut pass = outline.begin_mask(&mut encoder, &source_depth);
        pass.set_pipeline(&labels);
        pass.set_scissor_rect(25, 24, 12, 9);
        pass.draw(0..3, 1..2);
    }
    outline.encode(&queue, &mut encoder, &target, 1.0, None);
    {
        let mut pass = glass.begin_transparent(&mut encoder, &source_depth);
        let mut patch = |channel: usize, id: u32, x, y, w, h| {
            pass.set_pipeline(&channels[channel]);
            pass.set_scissor_rect(x, y, w, h);
            pass.draw(0..3, id..id + 1);
        };
        const CHILD: u32 = 0x8000_0003;
        patch(0, CHILD, 8, 8, 47, 44); // nearest pane submitted first
        patch(1, 2, 12, 12, 15, 35);
        patch(1, 2, 27, 12, 24, 35); // same pane, second material
        patch(2, CHILD, 16, 16, 31, 26);
        patch(3, 4, 20, 20, 23, 17);
        patch(2, 7, 10, 54, 14, 5); // behind the opaque scene at reverse depth 0.35
        patch(1, 2, 58, 6, 4, 8); // outside the composition region
    }
    glass.encode_region(&queue, &mut encoder, &target, 1.0, None, [4, 4, 52, 56]);
    let bytes = read(encoder);
    let pixel = |x: usize, y: usize| &bytes[(y * 64 + x) * 4..(y * 64 + x + 1) * 4];
    assert!(
        child(pixel(8, 28)) && root(pixel(12, 28)),
        "front panes retain their respective colors"
    );
    assert!(child(pixel(16, 28)) && root(pixel(20, 28)), "nested panes remain distinguishable");
    assert!(root(pixel(25, 28)), "furniture outline survives all four transparent panes");
    assert_eq!(
        pixel(27, 14),
        background,
        "adjoining materials of one pane produce no internal line"
    );
    assert_eq!(pixel(30, 28), background, "materials stay visible inside overlapping panes");
    assert_eq!(pixel(10, 56), background, "opaque scene geometry hides the pane behind it");
    assert_eq!(pixel(58, 10), background, "composition respects the supplied region");
}

/// Exercise both actual GPU passes on a ring and disconnected islands:
/// coverage interiors stay byte-identical after the pulse, including holes.
#[test]
#[ignore = "requires a Vulkan device"]
fn halo_preserves_material_and_tracks_holes_and_disconnected_islands() {
    let _gpu = crate::test_gpu::lock();
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
        backends: crate::BACKENDS,
        ..wgpu::InstanceDescriptor::new_without_display_handle()
    });
    let adapter = pollster::block_on(instance.request_adapter(&Default::default())).expect("Vulkan adapter");
    let (device, queue) = pollster::block_on(adapter.request_device(&Default::default())).expect("device");
    let mut overlay = Overlay::new(&device, wgpu::TextureFormat::Rgba8Unorm, [64, 64]);
    let texture = |label, format, usage| {
        device.create_texture(&wgpu::TextureDescriptor {
            label: Some(label),
            size: wgpu::Extent3d {
                width: 64,
                height: 64,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage,
            view_formats: &[],
        })
    };
    let mask = texture(
        "test coverage",
        wgpu::TextureFormat::R8Unorm,
        wgpu::TextureUsages::COPY_DST | wgpu::TextureUsages::TEXTURE_BINDING,
    );
    let mut coverage = vec![0u8; 64 * 64];
    for y in 0..64i32 {
        for x in 0..64i32 {
            let r2 = (x - 22).pow(2) + (y - 32).pow(2);
            let ring = (100..=256).contains(&r2);
            let island = (48..=54).contains(&x) && ((12..=20).contains(&y) || (43..=51).contains(&y));
            if ring || island {
                coverage[y as usize * 64 + x as usize] = 255;
            }
        }
    }
    coverage[33 * 64 + 60] = 255;
    queue.write_texture(
        mask.as_image_copy(),
        &coverage,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(64),
            rows_per_image: Some(64),
        },
        wgpu::Extent3d {
            width: 64,
            height: 64,
            depth_or_array_layers: 1,
        },
    );
    overlay.mask = mask.create_view(&Default::default());
    let layout = overlay.spread.get_bind_group_layout(0);
    for (i, second) in [&overlay.mask, &overlay.horizontal].into_iter().enumerate() {
        overlay.groups[i] = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("test selection"),
            layout: &layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&overlay.mask),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(second),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: overlay.buffer.as_entire_binding(),
                },
            ],
        });
    }
    let output = texture(
        "test material",
        wgpu::TextureFormat::Rgba8Unorm,
        wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
    );
    let view = output.create_view(&Default::default());
    let readback = device.create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size: crate::readback::readback_size(64 * 64 * 4),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let original = [40u8, 80, 120, 255];
    for (pulse, scale) in [(0.0, 1.0), (0.18, 1.0), (0.0, 1.5), (0.0, 2.0)] {
        overlay.update(&queue, [0.4, 0.1, 0.9, 1.0], pulse, scale);
        let mut encoder = device.create_command_encoder(&Default::default());
        {
            let _pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("test original material"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color {
                            r: f64::from(original[0]) / 255.0,
                            g: f64::from(original[1]) / 255.0,
                            b: f64::from(original[2]) / 255.0,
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
        }
        overlay.encode(&mut encoder, &view, None);
        encoder.copy_texture_to_buffer(
            output.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &readback,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(256),
                    rows_per_image: Some(64),
                },
            },
            wgpu::Extent3d {
                width: 64,
                height: 64,
                depth_or_array_layers: 1,
            },
        );
        queue.submit([encoder.finish()]);
        readback.map_async(wgpu::MapMode::Read, .., |result| result.expect("readback"));
        device.poll(wgpu::PollType::wait_indefinitely()).expect("GPU completion");
        let bytes = readback.get_mapped_range(..).expect("mapped pixels");
        let pixel = |x: usize, y: usize| &bytes[(y * 64 + x) * 4..(y * 64 + x + 1) * 4];
        assert_eq!(pixel(0, 0), original, "outside the halo is untouched");
        assert_ne!(pixel(59, 33), original, "thin island at any DPI");
        if scale == 1.0 {
            assert_eq!(pixel(22, 32), original, "centre of the ring hole is untouched");
        }
        assert_ne!(pixel(22, 23), original, "halo follows the inner ring silhouette");
        assert_ne!(pixel(22, 15), original, "halo follows the outer ring silhouette");
        assert_ne!(pixel(47, 16), original, "first disconnected island");
        assert_ne!(pixel(47, 47), original, "second disconnected island");
        for (i, &covered) in coverage.iter().enumerate() {
            if covered != 0 {
                if pulse == 0.0 {
                    assert_eq!(&bytes[i * 4..i * 4 + 4], original, "interior {i}");
                } else {
                    assert_ne!(&bytes[i * 4..i * 4 + 4], original, "pulse {i}");
                }
            }
        }
        drop(bytes);
        readback.unmap();
    }
}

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
    let wire_features = adapter.features() & (wgpu::Features::POLYGON_MODE_LINE | wgpu::Features::SHADER_BARYCENTRICS);
    let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        required_features: wire_features,
        ..Default::default()
    }))
    .expect("device");
    let outline = PrimOutlines::new(&device, wgpu::TextureFormat::Rgba8Unorm, [64, 64]);
    let size = wgpu::Extent3d {
        width: 64,
        height: 64,
        depth_or_array_layers: 1,
    };
    let texture = |size, format, usage| {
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
        size,
        wgpu::TextureFormat::Depth32Float,
        wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
    );
    let source_depth = depth.create_view(&Default::default());
    let output = texture(
        size,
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
    let mut source = String::from(
        r#"
            struct Vertex { @builtin(position) pos: vec4<f32>, @location(0) @interpolate(flat) id: u32 }
            alias VsOut = Vertex;
            // Four pixels wide, rising 0.24 in reverse depth across them:
            // a slope bias of 2 would lift its right edge through the wall
            // at 0.35 even though the entire triangle is at 0.29 or behind.
            fn grazing(i: u32, shown: bool) -> vec4<f32> {
                let p = array(vec3<f32>(-0.125, -0.5, 0.05), vec3<f32>(0.0, -0.5, 0.29), vec3<f32>(0.0, 0.5, 0.29));
                return vec4<f32>(p[i].xy, p[i].z + select(0.0, 0.5, shown), 1.0);
            }
            @vertex fn vs(@builtin(vertex_index) i: u32, @builtin(instance_index) id: u32) -> Vertex {
                if (id == 9u || id == 10u) { return Vertex(grazing(i, id == 10u), id); }
                let p = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
                if (id == 11u) { return Vertex(vec4<f32>(p * 2.0 - 1.0, 0.4 + p.x * 0.2, 1.0), id); }
                let z = select(select(0.5, 0.2, id == 7u), 0.8, (id & 0x80000000u) != 0u);
                return Vertex(vec4<f32>(p * 2.0 - 1.0, z, 1.0), id);
            }
            @fragment fn fs(v: Vertex) -> @location(0) u32 { return v.id; }
            @vertex fn vs_wire(@builtin(vertex_index) i: u32, @builtin(instance_index) id: u32) -> Vertex {
                if (id == 9u || id == 10u) { return Vertex(grazing(i, id == 10u), id); }
                let xy = array(vec2<f32>(-0.6, -0.5), vec2<f32>(0.6, -0.5), vec2<f32>(0.0, 0.6));
                return Vertex(vec4<f32>(xy[i], 0.2, 1.0), id);
            }
            fn debug_flat_color(v: VsOut) -> vec4<f32> { return vec4<f32>(1.0, 1.0, 0.0, 1.0); }
            @fragment fn fs_wire(v: Vertex) -> @location(0) vec4<f32> { return debug_flat_color(v); }
            @fragment fn fs_transparent(v: Vertex) -> @location(0) vec4<u32> {
                return vec4<u32>(select(1u, 2u, (v.id & 0x80000000u) != 0u));
            }
        "#,
    );
    if wire_features.contains(wgpu::Features::SHADER_BARYCENTRICS) {
        source.push_str(crate::renderer::BARYCENTRIC_WIRE_SHADER);
    }
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("selected prim test patches"),
        source: wgpu::ShaderSource::Wgsl(source.into()),
    });
    use crate::renderer::{ObjectHighlight, object_highlight_test_pipeline};
    let pipeline = |kind, fs, format, write_mask| object_highlight_test_pipeline(&device, &shader, kind, fs, format, write_mask);
    let labels = pipeline(
        ObjectHighlight::SolidMask,
        "fs",
        wgpu::TextureFormat::R32Uint,
        wgpu::ColorWrites::RED,
    );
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
        outline.encode(&queue, &mut encoder, &target, false, scale, None);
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
    .map(|mask| pipeline(ObjectHighlight::LayerMask, "fs_transparent", wgpu::TextureFormat::Rgba8Uint, mask));
    queue.write_texture(output.as_image_copy(), &material, layout, size);
    let mut encoder = device.create_command_encoder(&Default::default());
    {
        let mut pass = outline.begin_mask(&mut encoder, &source_depth);
        pass.set_pipeline(&labels);
        pass.set_scissor_rect(25, 24, 12, 9);
        pass.draw(0..3, 1..2);
    }
    outline.encode(&queue, &mut encoder, &target, false, 1.0, None);
    {
        let mut pass = glass.begin_transparent(&mut encoder, &source_depth, true);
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
    glass.encode_region(&queue, &mut encoder, &target, false, 1.0, None, [4, 4, 52, 56]);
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

    // A selected opaque prim behind a wall and a larger selected child.
    // Each must still have its own edge when looking through walls.
    for occlusion in [false, true] {
        queue.write_texture(output.as_image_copy(), &material, layout, size);
        let mut encoder = device.create_command_encoder(&Default::default());
        {
            let mut pass = glass.begin_transparent(&mut encoder, &source_depth, occlusion);
            pass.set_scissor_rect(16, 18, 19, 21);
            pass.set_pipeline(&channels[0]);
            pass.draw(0..3, 7..8); // root, depth 0.2 behind the scene at 0.35
            pass.set_scissor_rect(11, 12, 39, 38);
            pass.set_pipeline(&channels[1]);
            pass.draw(0..3, 0x8000_0003..0x8000_0004); // child, in front of the root
        }
        glass.encode(&queue, &mut encoder, &target, false, 1.0, None);
        let bytes = read(encoder);
        let pixel = |x: usize, y: usize| &bytes[(y * 64 + x) * 4..(y * 64 + x + 1) * 4];
        assert_eq!(root(pixel(16, 25)), !occlusion, "selection behind an opaque wall");
        assert!(child(pixel(11, 25)), "the front child's own contour");
        assert_eq!(pixel(23, 25), background, "no fill between the edges");
    }
    let make_wire = |feature, kind, fragment| {
        wire_features
            .contains(feature)
            .then(|| pipeline(kind, fragment, wgpu::TextureFormat::Rgba8Unorm, wgpu::ColorWrites::COLOR))
    };
    let wire = make_wire(wgpu::Features::POLYGON_MODE_LINE, ObjectHighlight::Wire, "fs_wire");
    let barycentric_wire = make_wire(
        wgpu::Features::SHADER_BARYCENTRICS,
        ObjectHighlight::BarycentricWire,
        "fs_selection_wire",
    );
    for wire in [&wire, &barycentric_wire].into_iter().flatten() {
        for occlusion in [false, true] {
            queue.write_texture(output.as_image_copy(), &material, layout, size);
            let mut encoder = device.create_command_encoder(&Default::default());
            {
                let mut pass = begin_pattern(&mut encoder, &target, &source_depth);
                selection_viewport(&mut pass, [64, 64], occlusion);
                pass.set_pipeline(wire);
                pass.draw(0..3, 0..1);
            }
            let bytes = read(encoder);
            let edges = bytes.as_chunks::<4>().0.iter().filter(|pixel| root(pixel.as_slice())).count();
            if occlusion {
                assert_eq!(edges, 0, "wall hides all selected triangle edges");
            } else {
                assert!(
                    (60..180).contains(&edges),
                    "only the triangle edges show through the wall, saw {edges} pixels"
                );
            }
        }
    }
    // The production solid mask, independent mask and triangle line states
    // must all reject grazing geometry behind the wall. Move precisely the
    // same triangle in front afterwards to verify it covers visible samples.
    for (name, kind, pipe) in [
        ("solid outline", ObjectHighlight::SolidMask, Some(&labels)),
        ("independent outline", ObjectHighlight::LayerMask, Some(&channels[0])),
        ("wire", ObjectHighlight::Wire, wire.as_ref()),
        ("triangle edge", ObjectHighlight::BarycentricWire, barycentric_wire.as_ref()),
    ] {
        let Some(pipe) = pipe else { continue };
        for id in [9, 10] {
            queue.write_texture(output.as_image_copy(), &material, layout, size);
            let mut encoder = device.create_command_encoder(&Default::default());
            let overlay = {
                let (mut pass, overlay) = match kind {
                    ObjectHighlight::SolidMask => (outline.begin_mask(&mut encoder, &source_depth), Some(&outline)),
                    ObjectHighlight::LayerMask => (glass.begin_transparent(&mut encoder, &source_depth, true), Some(&glass)),
                    ObjectHighlight::Wire | ObjectHighlight::BarycentricWire => (begin_pattern(&mut encoder, &target, &source_depth), None),
                };
                pass.set_pipeline(pipe);
                pass.draw(0..3, id..id + 1);
                overlay
            };
            if let Some(o) = overlay {
                o.encode(&queue, &mut encoder, &target, false, 1.0, None);
            }
            let pixels = read(encoder);
            let edges = pixels.as_chunks::<4>().0.iter().filter(|pixel| root(pixel.as_slice())).count();
            if id == 9 {
                assert_eq!(edges, 0, "{name} at grazing incidence leaked through the wall");
            } else {
                assert!(
                    edges >= 12,
                    "{name} at grazing incidence should be visible in front of the wall, saw {edges} pixels"
                );
            }
        }
    }
    // Seed a wall's depth using the same projected triangles as its highlight.
    let fill_depth = |encoder: &mut wgpu::CommandEncoder, depth: &wgpu::TextureView, id: u32| {
        let color = texture(
            depth.texture().size(),
            wgpu::TextureFormat::R32Uint,
            wgpu::TextureUsages::RENDER_ATTACHMENT,
        )
        .create_view(&Default::default());
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &color,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                    store: wgpu::StoreOp::Discard,
                },
            })],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: depth,
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Clear(0.0),
                    store: wgpu::StoreOp::Store,
                }),
                stencil_ops: None,
            }),
            ..Default::default()
        });
        pass.set_pipeline(&labels);
        pass.draw(0..3, id..id + 1);
    };
    if let Some(wire) = &barycentric_wire {
        queue.write_texture(output.as_image_copy(), &material, layout, size);
        let mut encoder = device.create_command_encoder(&Default::default());
        fill_depth(&mut encoder, &source_depth, 10);
        {
            let mut pass = begin_pattern(&mut encoder, &target, &source_depth);
            pass.set_pipeline(wire);
            pass.draw(0..3, 10..11);
        }
        let pixels = read(encoder);
        for y in 21..47 {
            let offset = (64 * y + 31) * 4;
            assert!(
                root(&pixels[offset..offset + 4]),
                "coplanar edge interrupted on the slanted wall at row {y}"
            );
        }
    }

    // The FSR Performance case: the wall's real depth and its mask have
    // half the display resolution. The sloped face should pass everywhere,
    // then draw only a one-display-pixel line on each side of its boundary.
    let low_size = [32, 32];
    let low_extent = wgpu::Extent3d {
        width: low_size[0],
        height: low_size[1],
        depth_or_array_layers: 1,
    };
    let low_depth = texture(
        low_extent,
        wgpu::TextureFormat::Depth32Float,
        wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
    )
    .create_view(&Default::default());
    let solid = PrimOutlines::new(&device, wgpu::TextureFormat::Rgba8Unorm, low_size);
    let layered = PrimOutlines::new_transparent(&device, wgpu::TextureFormat::Rgba8Unorm, low_size);
    for (overlay, pipe, independent) in [(&solid, &labels, false), (&layered, &channels[0], true)] {
        queue.write_texture(output.as_image_copy(), &material, layout, size);
        let mut encoder = device.create_command_encoder(&Default::default());
        fill_depth(&mut encoder, &low_depth, 11);
        {
            let mut pass = if independent {
                overlay.begin_transparent(&mut encoder, &low_depth, true)
            } else {
                overlay.begin_mask(&mut encoder, &low_depth)
            };
            pass.set_scissor_rect(8, 8, 14, 14);
            pass.set_pipeline(pipe);
            pass.draw(0..3, 11..12);
        }
        overlay.encode_region(&queue, &mut encoder, &target, false, 1.0, None, [7, 7, 16, 16]);
        let bytes = read(encoder);
        let pixel = |x: usize, y: usize| &bytes[(y * 64 + x) * 4..(y * 64 + x + 1) * 4];
        for y in 17..43 {
            assert!(
                root(pixel(15, y)) && root(pixel(16, y)) && root(pixel(43, y)) && root(pixel(44, y)),
                "continuous edges at display size"
            );
            for x in 17..43 {
                assert_eq!(pixel(x, y), background, "slanted surface interior at ({x}, {y})");
            }
        }
        // An image nothing covers yet (alpha 0, as the tone mapping leaves a
        // frame that takes the light of HDR screen output): the lines leave
        // their cover in it when asked, the surface between them none; not
        // asked (a cut-out photo's alpha is its subject's), it stays.
        let bare = [background[0], background[1], background[2], 0].repeat(64 * 64);
        for covers in [false, true] {
            queue.write_texture(output.as_image_copy(), &bare, layout, size);
            let mut encoder = device.create_command_encoder(&Default::default());
            overlay.encode_region(&queue, &mut encoder, &target, covers, 1.0, None, [7, 7, 16, 16]);
            let bytes = read(encoder);
            let pixel = |x: usize, y: usize| &bytes[(y * 64 + x) * 4..(y * 64 + x + 1) * 4];
            for y in 17..43 {
                assert!(root(pixel(15, y)) && root(pixel(44, y)), "the edges are drawn either way");
                for x in [15, 44] {
                    if covers {
                        assert!(pixel(x, y)[3] > 150, "an edge's cover at ({x}, {y}): {:?}", pixel(x, y));
                    } else {
                        assert_eq!(pixel(x, y)[3], 0, "no cover asked at ({x}, {y})");
                    }
                }
                assert_eq!(pixel(30, y)[3], 0, "no cover off the lines at row {y}");
            }
        }
    }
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
    set_coverage(&device, &queue, &mut overlay, 64, &coverage);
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
        overlay.encode(&mut encoder, &view, false, None);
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

/// Give `overlay` a coverage of the test's own, `side` pixels square, in
/// place of the mesh pass that draws it.
fn set_coverage(device: &wgpu::Device, queue: &wgpu::Queue, overlay: &mut Overlay, side: u32, coverage: &[u8]) {
    let extent = wgpu::Extent3d {
        width: side,
        height: side,
        depth_or_array_layers: 1,
    };
    let mask = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("test coverage"),
        size: extent,
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::R8Unorm,
        usage: wgpu::TextureUsages::COPY_DST | wgpu::TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
    });
    queue.write_texture(
        mask.as_image_copy(),
        coverage,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(side),
            rows_per_image: Some(side),
        },
        extent,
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
}

/// A selection the colour of what is under it, white on a white image whose
/// alpha is a quarter: the tint and the halo leave their cover in that alpha
/// when asked (a frame that takes the light of HDR screen output hides a
/// highlight by it, edr.rs), composed as the colour is; not asked, the alpha
/// stays the image's own, as a cut-out photo needs.
#[test]
#[ignore = "requires a Vulkan device"]
fn a_selection_leaves_its_cover_in_the_images_alpha_only_when_asked() {
    let _gpu = crate::test_gpu::lock();
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
        backends: crate::BACKENDS,
        ..wgpu::InstanceDescriptor::new_without_display_handle()
    });
    let adapter = pollster::block_on(instance.request_adapter(&Default::default())).expect("Vulkan adapter");
    let (device, queue) = pollster::block_on(adapter.request_device(&Default::default())).expect("device");
    let mut overlay = Overlay::new(&device, wgpu::TextureFormat::Rgba8Unorm, [64, 64]);
    // selected: the left eight columns
    let coverage: Vec<u8> = (0..64 * 64).map(|i| if i % 64 < 8 { 255 } else { 0 }).collect();
    set_coverage(&device, &queue, &mut overlay, 64, &coverage);
    let extent = wgpu::Extent3d {
        width: 64,
        height: 64,
        depth_or_array_layers: 1,
    };
    let output = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("test image"),
        size: extent,
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    let view = output.create_view(&Default::default());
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
    let image = [255u8, 255, 255, 64].repeat(64 * 64);
    overlay.update(&queue, [1.0, 1.0, 1.0, 1.0], 0.5, 1.0);
    for covers in [false, true] {
        queue.write_texture(output.as_image_copy(), &image, layout, extent);
        let mut encoder = device.create_command_encoder(&Default::default());
        overlay.encode(&mut encoder, &view, covers, None);
        encoder.copy_texture_to_buffer(
            output.as_image_copy(),
            wgpu::TexelCopyBufferInfo { buffer: &readback, layout },
            extent,
        );
        queue.submit([encoder.finish()]);
        readback.map_async(wgpu::MapMode::Read, .., |result| result.expect("readback"));
        device.poll(wgpu::PollType::wait_indefinitely()).expect("GPU completion");
        let bytes = readback.get_mapped_range(..).expect("mapped pixels");
        let pixel = |x: usize, y: usize| &bytes[(y * 64 + x) * 4..(y * 64 + x + 1) * 4];
        // the tint, white over white: nothing its colour can show
        assert_eq!(pixel(3, 32)[..3], [255, 255, 255]);
        assert_eq!(pixel(60, 32), [255, 255, 255, 64], "far from the selection: untouched");
        if covers {
            // half over a quarter: 0.5 + 0.25 * 0.5
            assert!((158..=161).contains(&pixel(3, 32)[3]), "the tint's cover: {:?}", pixel(3, 32));
            assert!(pixel(8, 32)[3] > 200, "the halo's cover beside the selection: {:?}", pixel(8, 32));
        } else {
            assert_eq!(pixel(3, 32)[3], 64, "the tint leaves the alpha");
            assert_eq!(pixel(8, 32)[3], 64, "the halo leaves the alpha");
        }
        drop(bytes);
        readback.unmap();
    }
}

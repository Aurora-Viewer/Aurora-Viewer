//! The lookup of the sun's shadow map on the receiver's plane
//! (shaders/shadow_plane.wgsl), run on the GPU over casters drawn as the
//! cascades draw them: without a depth bias.

use crate::pipeline_cache::CachedPipelines;
use glam::{Mat4, Vec3};

/// Side of a cascade, in texels, and its half extent in metres: a texel of
/// 2.3 cm, about that of the middle cascade at the default quality.
const TILE: u32 = 512;
const RADIUS: f32 = 6.0;
const TEXEL: f32 = 2.0 * RADIUS / TILE as f32;
/// The half extent of a far cascade: a texel of 19 cm, that of the last one
/// at the default quality.
const FAR_RADIUS: f32 = 8.0 * RADIUS;
/// The cascade read: its tile is not the first of the atlas.
const CASCADE: u32 = 1;
/// How much finer a texel of the cascade before it is.
const FINER: f32 = 2.3;

const HARNESS: &str = "
struct Receiver { vp: mat4x4<f32>, face: vec4<f32>, cascade: vec4<u32> }
@group(0) @binding(0) var<uniform> receiver: Receiver;
@group(0) @binding(1) var map: texture_depth_2d;
@group(0) @binding(2) var nearest: sampler;
@group(0) @binding(3) var<storage, read> points: array<vec4<f32>>;
@group(0) @binding(4) var<storage, read_write> light: array<f32>;

@compute @workgroup_size(64)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    if (id.x >= arrayLength(&points)) { return; }
    let m = receiver.vp;
    let ndc = (m * vec4<f32>(points[id.x].xyz, 1.0)).xyz;
    let uv = vec2<f32>(ndc.x * 0.5 + 0.5, 0.5 - ndc.y * 0.5);
    let row_x = vec3<f32>(m[0].x, m[1].x, m[2].x);
    let row_y = vec3<f32>(m[0].y, m[1].y, m[2].y);
    let row_z = vec3<f32>(m[0].z, m[1].z, m[2].z);
    let radius = 1.0 / length(row_x);
    let texel = 2.0 / f32(textureDimensions(map).x);
    let span = shadow_span(radius, texel);
    let plane = shadow_plane(receiver.face.xyz, receiver.face.w, receiver.face.xyz, 2.0, row_x, row_y, row_z, 2.0 * radius * texel);
    light[id.x] = shadow_plane_light(map, nearest, receiver.cascade.x, uv, ndc.z, span, shadow_taps(span, texel), plane);
}
";

const CASTERS: &str = "
@group(0) @binding(0) var<storage, read> corners: array<vec4<f32>>;
@vertex fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> { return corners[i]; }
";

struct Gpu {
    device: wgpu::Device,
    queue: wgpu::Queue,
    _lock: std::sync::MutexGuard<'static, ()>,
}

/// The four corners of a parallelogram as two triangles.
fn quad(corner: Vec3, a: Vec3, b: Vec3) -> [Vec3; 6] {
    [corner, corner + a, corner + a + b, corner, corner + a + b, corner + b]
}

/// How the casters come into the map read.
#[derive(Clone, Copy)]
enum Map {
    /// Drawn into it.
    Drawn,
    /// Drawn into the cascade before it and copied (shadow_merge.rs).
    Merged,
}

/// The matrix of a cascade of half extent `radius` for a light travelling
/// along `light`, as `cascade_matrices` builds it, the depth padded on each
/// side.
fn cascade(light: Vec3, radius: f32) -> Mat4 {
    let up = if light.z.abs() > 0.99 { Vec3::X } else { Vec3::Z };
    let pad = crate::shadow_cull::CASCADE_DEPTH_PAD;
    let view = glam::camera::rh::view::look_at_mat4(-light * (radius + pad), Vec3::ZERO, up);
    glam::camera::rh::proj::directx::orthographic(-radius, radius, -radius, radius, 0.1, 2.0 * radius + 2.0 * pad) * view
}

impl Gpu {
    fn new() -> Option<Self> {
        let lock = crate::test_gpu::lock();
        let instance = wgpu::Instance::default();
        let adapter = pollster::block_on(instance.request_adapter(&Default::default())).ok()?;
        let (device, queue) = pollster::block_on(adapter.request_device(&Default::default())).expect("shadow plane GPU device");
        Some(Gpu {
            device,
            queue,
            _lock: lock,
        })
    }

    fn buffer(&self, bytes: &[u8], usage: wgpu::BufferUsages) -> wgpu::Buffer {
        let buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("shadow plane test"),
            size: bytes.len() as u64,
            usage: usage | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        self.queue.write_buffer(&buffer, 0, bytes);
        buffer
    }

    /// The light (1 lit, 0 in the shadow) each of `points` takes, all on a
    /// surface of normal `face` (w: 1 read as flat, 0 as round), under a sun
    /// travelling along `light`.
    fn light(&self, map: Map, light: Vec3, casters: &[Vec3], face: glam::Vec4, points: &[Vec3]) -> Vec<f32> {
        self.light_in(RADIUS, map, light, casters, face, points)
    }

    /// The same in a cascade of half extent `radius`.
    fn light_in(&self, radius: f32, map: Map, light: Vec3, casters: &[Vec3], face: glam::Vec4, points: &[Vec3]) -> Vec<f32> {
        let (device, queue) = (&self.device, &self.queue);
        let from = map;
        let vp = cascade(light, radius);
        let finer = cascade(light, radius / FINER);
        let map = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("shadow plane test map"),
            size: wgpu::Extent3d {
                width: 2 * TILE,
                height: 2 * TILE,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Depth32Float,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
        });
        let map_view = map.create_view(&Default::default());
        let drawn_by = match from {
            Map::Drawn => vp,
            Map::Merged => finer,
        };
        let corners: Vec<[f32; 4]> = casters.iter().map(|c| (drawn_by * c.extend(1.0)).to_array()).collect();
        let corners = self.buffer(bytemuck::cast_slice(&corners), wgpu::BufferUsages::STORAGE);
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("shadow plane test casters"),
            source: wgpu::ShaderSource::Wgsl(CASTERS.into()),
        });
        let draw = device.create_render_pipeline_cached(&wgpu::RenderPipelineDescriptor {
            label: Some("shadow plane test casters"),
            layout: None,
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("vs"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: Default::default(),
            depth_stencil: Some(wgpu::DepthStencilState {
                format: wgpu::TextureFormat::Depth32Float,
                depth_write_enabled: Some(true),
                depth_compare: Some(wgpu::CompareFunction::LessEqual),
                stencil: Default::default(),
                bias: Default::default(),
            }),
            multisample: Default::default(),
            fragment: None,
            multiview_mask: None,
            cache: None,
        });
        let drawn = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &draw.get_bind_group_layout(0),
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: corners.as_entire_binding(),
            }],
        });
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("shadow plane test lookup"),
            source: wgpu::ShaderSource::Wgsl(format!("{HARNESS}\n{}", crate::shadow_plane_wgsl()).into()),
        });
        let read = device.create_compute_pipeline_cached(&wgpu::ComputePipelineDescriptor {
            label: Some("shadow plane test lookup"),
            layout: None,
            module: &module,
            entry_point: Some("main"),
            compilation_options: Default::default(),
            cache: None,
        });
        let mut receiver: Vec<f32> = vp.to_cols_array().to_vec();
        receiver.extend(face.to_array());
        receiver.extend([f32::from_bits(CASCADE), 0.0, 0.0, 0.0]);
        let receiver = self.buffer(bytemuck::cast_slice(&receiver), wgpu::BufferUsages::UNIFORM);
        let at: Vec<[f32; 4]> = points.iter().map(|p| p.extend(0.0).to_array()).collect();
        let at = self.buffer(bytemuck::cast_slice(&at), wgpu::BufferUsages::STORAGE);
        let size = 4 * points.len() as u64;
        let out = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("shadow plane test light"),
            size,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });
        let readback = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("shadow plane test readback"),
            size: crate::readback::readback_size(size),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let nearest = device.create_sampler(&Default::default());
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &read.get_bind_group_layout(0),
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: receiver.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&map_view),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::Sampler(&nearest),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: at.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: out.as_entire_binding(),
                },
            ],
        });
        let mut encoder = device.create_command_encoder(&Default::default());
        let merger = crate::shadow_merge::ShadowMerge::new(device, &map_view, TILE, wgpu::TextureFormat::Depth32Float);
        let merge = crate::shadow_cull::merge_of(&[finer, vp, vp], CASCADE as usize, TILE, merger.scratch_size(), 0.0)
            .expect("the finer cascade fits in the scratch map");
        merger.write(queue, 0, &merge, TILE);
        let atlas_pass = |encoder: &mut wgpu::CommandEncoder, load, work: &dyn Fn(&mut wgpu::RenderPass)| {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: None,
                color_attachments: &[],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &map_view,
                    depth_ops: Some(wgpu::Operations {
                        load,
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: None,
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            work(&mut pass);
        };
        atlas_pass(&mut encoder, wgpu::LoadOp::Clear(1.0), &|pass| {
            let tile = match from {
                Map::Drawn => CASCADE,
                Map::Merged => CASCADE - 1,
            };
            let (x, y) = (tile % 2 * TILE, tile / 2 * TILE);
            pass.set_viewport(x as f32, y as f32, TILE as f32, TILE as f32, 0.0, 1.0);
            pass.set_scissor_rect(x, y, TILE, TILE);
            pass.set_pipeline(&draw);
            pass.set_bind_group(0, &drawn, &[]);
            pass.draw(0..casters.len() as u32, 0..1);
        });
        if let Map::Merged = from {
            merger.extract(&mut encoder, 0, &merge);
            atlas_pass(&mut encoder, wgpu::LoadOp::Load, &|pass| merger.merge(pass, 0, &merge, TILE));
        }
        {
            let mut pass = encoder.begin_compute_pass(&Default::default());
            pass.set_pipeline(&read);
            pass.set_bind_group(0, &group, &[]);
            pass.dispatch_workgroups((points.len() as u32).div_ceil(64), 1, 1);
        }
        encoder.copy_buffer_to_buffer(&out, 0, &readback, 0, size);
        queue.submit([encoder.finish()]);
        let slice = readback.slice(..size);
        slice.map_async(wgpu::MapMode::Read, |_| {});
        let _ = device.poll(wgpu::PollType::wait_indefinitely());
        let data = slice.get_mapped_range().expect("the light is mapped");
        bytemuck::cast_slice(&data).to_vec()
    }
}

/// A face lit by the sun takes all its light whatever its slant and wherever
/// the texels fall on it: it does not shadow itself, though the casters have
/// no bias, whether they were drawn in the cascade or copied from the finer
/// one, and read as flat or, on a body, with the wide margin.
#[test]
fn gpu_a_slanted_face_does_not_shadow_itself() {
    let Some(gpu) = Gpu::new() else {
        eprintln!("no GPU adapter: skipped");
        return;
    };
    let light = Vec3::new(0.35, -0.2, -0.9).normalize();
    let side = light.cross(Vec3::Y).normalize();
    for degrees in [0.0f32, 20.0, 45.0, 60.0, 70.0, 80.0, 84.0] {
        // the face turned away from the sun about an axis of no texel row
        let axis = (side + 0.4 * light.cross(side)).normalize();
        let face = glam::Quat::from_axis_angle(axis, degrees.to_radians()) * -light;
        let a = axis;
        let b = face.cross(axis);
        let casters = quad(-40.0 * a - 40.0 * b, 80.0 * a, 80.0 * b);
        // steps that share nothing with the texels
        let points: Vec<Vec3> = (0..4000)
            .map(|i| {
                let i = i as f32;
                a * ((i * 0.754_877_7).fract() * 3.0 - 1.5) + b * ((i * 0.569_840_3).fract() * 3.0 - 1.5)
            })
            .collect();
        for (name, map, flat) in [("drawn", Map::Drawn, 1.0), ("merged", Map::Merged, 1.0), ("round", Map::Drawn, 0.0)] {
            // (a round surface is read from a little off it: `cascade_shadow`)
            let off = face * (0.02 + 0.04 * CASCADE as f32) * (1.0 - flat);
            let points: Vec<Vec3> = points.iter().map(|p| *p + off).collect();
            let lit = gpu.light(map, light, &casters, face.extend(flat), &points);
            let darkest = lit.iter().copied().fold(1.0f32, f32::min);
            assert!(darkest > 0.999, "{name}, {degrees} degrees from the sun: {darkest}");
        }
    }
}

/// The same in a far cascade, whose texels are wide: from one to the next a
/// steep face goes further along the light than the step the merge takes for
/// the edge of a surface, and its depth is still read at the right place.
#[test]
fn gpu_a_steep_face_copied_from_a_finer_cascade_keeps_its_plane() {
    let Some(gpu) = Gpu::new() else {
        eprintln!("no GPU adapter: skipped");
        return;
    };
    let light = Vec3::new(0.35, -0.2, -0.9).normalize();
    // turned about the map's own axis: the whole slope is along one of them
    let up = Vec3::Z;
    let right = light.cross(up).normalize();
    let mut dark = Vec::new();
    for degrees in [60.0f32, 70.0, 74.0, 76.0, 77.0, 78.0, 80.0, 84.0] {
        let face = glam::Quat::from_axis_angle(right, degrees.to_radians()) * -light;
        let b = face.cross(right);
        let casters = quad(-300.0 * right - 300.0 * b, 600.0 * right, 600.0 * b);
        let points: Vec<Vec3> = (0..4000)
            .map(|i| {
                let i = i as f32;
                right * ((i * 0.754_877_7).fract() * 24.0 - 12.0) + b * ((i * 0.569_840_3).fract() * 24.0 - 12.0)
            })
            .collect();
        let lit = gpu.light_in(FAR_RADIUS, Map::Merged, light, &casters, face.extend(1.0), &points);
        let darkest = lit.iter().copied().fold(1.0f32, f32::min);
        if darkest <= 0.999 {
            dark.push(format!("{degrees} degrees from the sun: {darkest}"));
        }
    }
    assert!(dark.is_empty(), "{dark:#?}");
}

/// The shadow of a ledge begins at the ledge: no lit band is left on the wall
/// under it, and the light comes back where the ledge's shadow ends.
///
/// The ledge is thinner than the filter is wide, seen from a high sun: the lit
/// wall above it is in the filter and leaves some light just under it. The
/// limits are what the same filter gives with an exact ray for each texel's
/// centre (at most 0.302, 0.278, 0.248, 0.196, 0.099 and 0.045 under the high
/// sun), and a hundredth or two more.
#[test]
fn gpu_a_ledge_shadows_the_wall_from_where_they_meet() {
    let Some(gpu) = Gpu::new() else {
        eprintln!("no GPU adapter: skipped");
        return;
    };
    // the wall is the plane x = 0, seen from +x; the ledge comes 25 cm out of
    // it at z = 0, 6 cm thick
    let (out, thick) = (0.25f32, 0.06);
    let mut bright = Vec::new();
    // from a millimetre under the ledge
    let below = [0.001, 0.25 * TEXEL, 0.5 * TEXEL, TEXEL, 2.0 * TEXEL, 3.0 * TEXEL];
    for (name, light, limits) in [
        (
            "high sun",
            Vec3::new(-0.45, 0.25, -1.0).normalize(),
            [0.315, 0.29, 0.26, 0.21, 0.11, 0.06],
        ),
        (
            "sun facing the wall",
            Vec3::new(-1.0, 0.3, -0.7).normalize(),
            [0.08, 0.05, 0.03, 0.02, 0.02, 0.02],
        ),
    ] {
        let mut casters = Vec::new();
        casters.extend(quad(Vec3::new(0.0, -5.0, -5.0), Vec3::Y * 10.0, Vec3::Z * 10.0));
        casters.extend(quad(Vec3::new(0.0, -5.0, 0.0), Vec3::Y * 10.0, Vec3::X * out));
        casters.extend(quad(Vec3::new(0.0, -5.0, -thick), Vec3::Y * 10.0, Vec3::X * out));
        casters.extend(quad(Vec3::new(out, -5.0, -thick), Vec3::Y * 10.0, Vec3::Z * thick));
        // how far down the wall the shadow of the ledge's lower edge goes
        let end = thick + out * light.z / light.x;
        let along = |z: f32| -> Vec<Vec3> { (0..200).map(|i| Vec3::new(0.0, i as f32 * 0.0137 - 1.37, z)).collect() };
        for (below, limit) in below.into_iter().zip(limits) {
            let z = -thick - below;
            assert!(-z < end - 3.0 * TEXEL, "{name}: {below} m is in the shadow");
            let lit = gpu.light(Map::Drawn, light, &casters, Vec3::X.extend(1.0), &along(z));
            let brightest = lit.iter().copied().fold(0.0f32, f32::max);
            if brightest >= limit {
                bright.push(format!("{name}, {below} m under the ledge: {brightest}, not under {limit}"));
            }
        }
        let lit = gpu.light(Map::Drawn, light, &casters, Vec3::X.extend(1.0), &along(-end - 8.0 * TEXEL));
        let darkest = lit.iter().copied().fold(1.0f32, f32::min);
        assert!(darkest > 0.999, "{name}: the light past the end of the shadow: {darkest}");
        if name == "high sun" {
            // the wide margin of a round surface leaves the band this test
            // looks for: it would see it on the wall
            let lit = gpu.light(Map::Drawn, light, &casters, Vec3::X.extend(0.0), &along(-thick - TEXEL));
            assert!(lit.iter().all(|l| *l > 0.9), "the wide margin lights the wall under the ledge");
        }
    }
    assert!(bright.is_empty(), "{bright:#?}");
}

/// Where a lit wall meets a lit floor both keep their light: the filter of a
/// point of one reaches over the other, nearer the sun than its plane, and
/// would draw a dark line along the corner.
#[test]
fn gpu_a_lit_corner_has_no_dark_line() {
    let Some(gpu) = Gpu::new() else {
        eprintln!("no GPU adapter: skipped");
        return;
    };
    // the floor is z = 0, the wall x = 0, half a metre high, seen from +x; the
    // sun comes from that side
    let mut casters = Vec::new();
    casters.extend(quad(Vec3::new(-5.0, -5.0, 0.0), Vec3::X * 10.0, Vec3::Y * 10.0));
    casters.extend(quad(Vec3::new(0.0, -5.0, 0.0), Vec3::Y * 10.0, Vec3::Z * 0.5));
    casters.extend(quad(Vec3::new(-0.5, -5.0, 0.5), Vec3::Y * 10.0, Vec3::X * 0.5));
    let mut dark = Vec::new();
    for (name, light) in [
        ("high sun", Vec3::new(-0.45, 0.25, -1.0).normalize()),
        ("sun facing the wall", Vec3::new(-1.0, 0.3, -0.7).normalize()),
        ("low sun", Vec3::new(-1.0, 0.3, -0.35).normalize()),
    ] {
        // (at the corner itself the texel read may be the wall's)
        for (away, least) in [
            (0.001, 0.68),
            (0.25 * TEXEL, 0.97),
            (0.5 * TEXEL, 0.97),
            (TEXEL, 0.97),
            (2.0 * TEXEL, 0.97),
            (3.0 * TEXEL, 0.97),
            (5.0 * TEXEL, 0.97),
        ] {
            for (part, face, out) in [("floor", Vec3::Z, Vec3::X), ("wall", Vec3::X, Vec3::Z)] {
                let points: Vec<Vec3> = (0..200).map(|i| out * away + Vec3::Y * (i as f32 * 0.0137 - 1.37)).collect();
                let lit = gpu.light(Map::Drawn, light, &casters, face.extend(1.0), &points);
                let darkest = lit.iter().copied().fold(1.0f32, f32::min);
                if darkest <= least {
                    dark.push(format!("{name}, the {part} {away} m from the corner: {darkest}"));
                }
            }
        }
    }
    assert!(dark.is_empty(), "{dark:#?}");
}

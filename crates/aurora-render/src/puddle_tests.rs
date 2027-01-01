//! The puddles of a build's floor around what stands on it (env.wgsl
//! `rain_area_shape`, `rain_build_level`), on the GPU, over a made-up scene:
//! a flat floor, and an avatar of boxes or a ball laid on it.

use crate::compute_modules::ComputeModules;
use crate::pipeline_cache::CachedPipelines;
use glam::{Vec3, Vec4};
use wgpu::util::DeviceExt;

const W: u32 = 640;
const H: u32 = 456;
/// The half height of the view at a metre (a 60 degree view).
const TAN: f32 = 0.577;

/// What stands on the floor (z = 0).
enum Shape {
    /// The lowest and the highest corner.
    Box(Vec3, Vec3),
    Ball(Vec3, f32),
}

impl Shape {
    /// Where the ray from `from` along `d` meets it, and its facing there.
    fn hit(&self, from: Vec3, d: Vec3) -> Option<(f32, Vec3)> {
        match *self {
            Shape::Box(low, high) => {
                let (a, b) = ((low - from) / d, (high - from) / d);
                let (near, far) = (a.min(b), a.max(b));
                let t = near.max_element();
                let axis = Vec3::from(near.to_array().map(|x| if x == t { 1.0 } else { 0.0 }));
                (t > 0.0 && t <= far.min_element()).then(|| (t, -d.signum() * axis))
            }
            Shape::Ball(centre, radius) => {
                let (b, c) = ((from - centre).dot(d), (from - centre).length_squared() - radius * radius);
                let h = b * b - d.length_squared() * c;
                let t = (-b - h.max(0.0).sqrt()) / d.length_squared();
                (h >= 0.0 && t > 0.0).then(|| (t, (from + d * t - centre) / radius))
            }
        }
    }
}

/// An avatar's outline: a waist, arms away from it, shoulders, a neck
/// narrower than the head.
fn avatar() -> Vec<Shape> {
    let part = |x0: f32, x1: f32, z0: f32, z1: f32| Shape::Box(Vec3::new(x0, -0.08, z0), Vec3::new(x1, 0.08, z1));
    vec![
        part(-0.15, 0.15, 0.0, 1.4),
        part(-0.37, -0.28, 0.8, 1.4),
        part(0.28, 0.37, 0.8, 1.4),
        part(-0.37, 0.37, 1.4, 1.5),
        part(-0.05, 0.05, 1.5, 1.62),
        part(-0.11, 0.11, 1.62, 1.85),
    ]
}

/// The two ways the wet ground is drawn: with the G-buffer of the
/// screen-space reflections (`fs_rain_wet_g`), and by the depth alone, the
/// default (`fs_rain_wet`).
const WAYS: [&str; 2] = ["with the G-buffer", "by the depth alone"];

/// For each pixel: whether it is on the floor, its facing, and for each of
/// `WAYS` the share of a puddle that the ground's shape lets stand there.
struct Seen {
    floor: Vec<bool>,
    normal: Vec<Vec3>,
    kept: [Vec<f32>; 2],
}

/// The floor and `shapes` from `from`, looking at `at`; `outline`: by the
/// rule that left a dark outline around avatars. None without a GPU.
fn puddles(shapes: &[Shape], from: Vec3, at: Vec3, outline: bool, unorm: bool) -> Option<Seen> {
    let forward = (at - from).normalize();
    let right = forward.cross(Vec3::Z).normalize();
    let up = right.cross(forward);
    let (right, up) = (right * TAN * W as f32 / H as f32, up * TAN);
    let count = (W * H) as usize;
    let (mut floor, mut normal) = (vec![false; count], vec![Vec3::ZERO; count]);
    // x the depth along the view (0: the sky), yz the facing as the G-buffer
    // packs it
    let mut texels = vec![[0f32; 4]; count];
    for i in 0..count {
        let x = ((i as u32 % W) as f32 + 0.5) / W as f32 * 2.0 - 1.0;
        let y = 1.0 - ((i as u32 / W) as f32 + 0.5) / H as f32 * 2.0;
        let d = forward + right * x + up * y;
        let ground = (d.z < 0.0).then(|| (-from.z / d.z, Vec3::Z));
        let stands = shapes.iter().filter_map(|s| s.hit(from, d)).min_by(|a, b| a.0.total_cmp(&b.0));
        let first = match (ground, stands) {
            (Some(g), Some(s)) => Some(if s.0 < g.0 { s } else { g }),
            (g, s) => g.or(s),
        };
        floor[i] = ground.is_some() && first == ground;
        if let Some((t, n)) = first {
            normal[i] = n;
            let p = n / (n.x.abs() + n.y.abs() + n.z.abs());
            let sign = |v: f32| if v >= 0.0 { 1.0 } else { -1.0 };
            let (ex, ey) = if p.z < 0.0 {
                ((1.0 - p.y.abs()) * sign(p.x), (1.0 - p.x.abs()) * sign(p.y))
            } else {
                (p.x, p.y)
            };
            texels[i] = [t, ex * 0.5 + 0.5, ey * 0.5 + 0.5, 0.0];
        }
    }

    let _guard = crate::test_gpu::lock();
    let instance = wgpu::Instance::default();
    let adapter = pollster::block_on(instance.request_adapter(&Default::default())).ok()?;
    let (device, queue) = pollster::block_on(adapter.request_device(&Default::default())).expect("GPU device");
    let env = crate::env_wgsl();
    let sides = env.find("struct RainSides {").expect("RainSides");
    let sides = &env[sides..sides + env[sides..].find("};").expect("its end") + 2];
    let mut functions = [
        "rain_depth_normal",
        "rain_off_plane",
        "rain_off_ground",
        "rain_sides",
        "rain_area_shape",
        "rain_oct_decode",
        "rain_cleared",
        "rain_build_level",
    ]
    .map(|name| crate::terrain_tests::wgsl_function(env, name))
    .join("\n");
    if outline {
        for (now, before) in [("i < 6", "i < 1"), (" || p.z - world.z > 0.03 + 0.08 * distance(p, world)", "")] {
            assert_eq!(functions.matches(now).count(), 1, "{now}");
            functions = functions.replace(now, before);
        }
    }
    let source = format!(
        "struct Frame {{
    camera_pos: vec4<f32>,
    screen: vec4<f32>,
    forward: vec4<f32>,
    right: vec4<f32>,
    up: vec4<f32>,
}};
@group(0) @binding(0) var<uniform> frame: Frame;
// x the depth, yz the facing
@group(0) @binding(1) var<storage, read> scene: array<vec4<f32>>;
@group(0) @binding(2) var<storage, read_write> kept: array<f32>;
@group(0) @binding(3) var rain_gbuf: texture_2d<f32>;
const RAIN_BUILD_UNORM: bool = {unorm};
fn scene_depth_at(uv: vec2<f32>) -> f32 {{
    let size = vec2<i32>(frame.screen.xy);
    let px = clamp(vec2<i32>(uv * frame.screen.xy), vec2<i32>(0), size - vec2<i32>(1));
    return scene[px.y * size.x + px.x].x;
}}
fn world_from_depth(uv: vec2<f32>, depth: f32) -> vec3<f32> {{
    let ray = frame.forward + frame.right * (uv.x * 2.0 - 1.0) + frame.up * (1.0 - uv.y * 2.0);
    return frame.camera_pos.xyz + ray.xyz * select(1e6, depth, depth > 0.0);
}}
// (no light below zero shines: the channel is the metallic alone)
fn metal_left_of(held: f32) -> vec2<f32> {{ return vec2<f32>(held, 1.0); }}
{sides}
{functions}
@compute @workgroup_size(8, 8)
fn probe(@builtin(global_invocation_id) id: vec3<u32>) {{
    let uv = (vec2<f32>(id.xy) + 0.5) * frame.screen.zw;
    let depth = scene_depth_at(uv);
    if (depth <= 0.0) {{ return; }}
    let world = world_from_depth(uv, depth);
    let n = rain_oct_decode(textureLoad(rain_gbuf, vec2<i32>(id.xy), 0).xy);
    let level = min(rain_build_level(uv, world, n), n.z + 0.1);
    let area = rain_area_shape(uv, world, rain_depth_normal(uv, world));
    // `flat_area` of `rain_wet_surface`, then by the depth alone (its
    // `level_only`): nothing known of the build's level, the wetness by the
    // area's facing
    let flat_area = smoothstep(0.95, 0.98, area.z) * select(0.0, 1.0, area.w < 100.0) * (1.0 - smoothstep(0.0, 0.02, area.w));
    let i = id.y * u32(frame.screen.x) + id.x;
    kept[i] = flat_area * smoothstep(0.985, 0.996, level);
    kept[i + arrayLength(&kept) / 2u] = flat_area * smoothstep(0.95, 0.985, area.z);
}}"
    );
    // the rule tested is the one drawn
    assert!(env.contains("smoothstep(0.95, 0.98, area.z) * select(0.0, 1.0, smooth_area) * (1.0 - smoothstep(0.0, 0.02, area.w))"));
    assert!(env.contains("* smoothstep(0.985, 0.996, build_level);"));
    assert!(env.contains("smoothstep(0.95, 0.985, area.z) * select(0.0, 1.0, smooth_area), level_only);"));
    assert!(env.contains("rain_wet_surface(in.clip.xy, uv, world, n, 0.6, true, 1.0)"));

    let module = device.create_compute_module(wgpu::ShaderModuleDescriptor {
        label: Some("puddles"),
        source: wgpu::ShaderSource::Wgsl(source.into()),
    });
    let pipeline = device.create_compute_pipeline_cached(&wgpu::ComputePipelineDescriptor {
        label: Some("puddles"),
        layout: None,
        module: &module,
        entry_point: Some("probe"),
        compilation_options: Default::default(),
        cache: None,
    });
    let words: Vec<f32> = [
        from.extend(0.0),
        Vec4::new(W as f32, H as f32, 1.0 / W as f32, 1.0 / H as f32),
        forward.extend(0.0),
        right.extend(0.0),
        up.extend(0.0),
    ]
    .iter()
    .flat_map(|v| v.to_array())
    .collect();
    let buffer = |label, contents: &[u8], usage| {
        device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some(label),
            contents,
            usage,
        })
    };
    let frame = buffer("frame", bytemuck::cast_slice(&words), wgpu::BufferUsages::UNIFORM);
    let scene = buffer("scene", bytemuck::cast_slice(&texels), wgpu::BufferUsages::STORAGE);
    let facings: Vec<[f32; 4]> = texels.iter().map(|t| [t[1], t[2], 0.5, 0.0]).collect();
    let gbuf = device.create_texture_with_data(
        &queue,
        &wgpu::TextureDescriptor {
            label: Some("facings"),
            size: wgpu::Extent3d {
                width: W,
                height: H,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba32Float,
            usage: wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        },
        wgpu::util::TextureDataOrder::LayerMajor,
        bytemuck::cast_slice(&facings),
    );
    let size = (count * 2 * 4) as u64;
    let kept = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("kept"),
        size,
        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
        mapped_at_creation: false,
    });
    let read = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("kept readback"),
        size: crate::readback::readback_size(size),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("puddles"),
        layout: &pipeline.get_bind_group_layout(0),
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: frame.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: scene.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 2,
                resource: kept.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 3,
                resource: wgpu::BindingResource::TextureView(&gbuf.create_view(&Default::default())),
            },
        ],
    });
    let mut encoder = device.create_command_encoder(&Default::default());
    {
        let mut pass = encoder.begin_compute_pass(&Default::default());
        pass.set_pipeline(&pipeline);
        pass.set_bind_group(0, &bind, &[]);
        pass.dispatch_workgroups(W.div_ceil(8), H.div_ceil(8), 1);
    }
    encoder.copy_buffer_to_buffer(&kept, 0, &read, 0, size);
    queue.submit([encoder.finish()]);
    read.map_async(wgpu::MapMode::Read, ..size, |_| {});
    device.poll(wgpu::PollType::wait_indefinitely()).expect("poll");
    let kept = crate::readback::f32s(&read.get_mapped_range(..size).expect("mapped"));
    let kept = [kept[..count].to_vec(), kept[count..].to_vec()];
    Some(Seen { floor, normal, kept })
}

/// The pixels within `r` pixels of those of `mask`, along each axis.
fn grown(mask: &[bool], r: i32) -> Vec<bool> {
    let step = |from: &[bool], dx: i32, dy: i32| -> Vec<bool> {
        (0..(W * H) as i32)
            .map(|i| {
                let (x, y) = (i % W as i32, i / W as i32);
                (-r..=r).any(|k| {
                    let (x, y) = (x + k * dx, y + k * dy);
                    (0..W as i32).contains(&x) && (0..H as i32).contains(&y) && from[(y * W as i32 + x) as usize]
                })
            })
            .collect()
    };
    step(&step(mask, 1, 0), 0, 1)
}

/// The floor seen in the hollows of an avatar's outline (between an arm and
/// the waist, beside the neck) keeps its puddle: it stayed dry there, a dark
/// outline around the avatar.
#[test]
fn a_puddle_goes_up_to_the_avatar_before_it_gpu() {
    let views = [
        ("behind", Vec3::new(0.3, -3.0, 2.3), Vec3::new(0.0, 0.0, 1.3)),
        ("above", Vec3::new(0.3, -2.4, 3.5), Vec3::new(0.0, 0.0, 1.2)),
        ("low", Vec3::new(0.3, -4.0, 1.9), Vec3::new(0.0, 0.0, 1.1)),
    ];
    // (for each way, the dry pixels, and all, by the rule before)
    let mut before = [(0, 0); 2];
    for (name, from, at, outline) in views
        .iter()
        .flat_map(|&(name, from, at)| [(name, from, at, false), (name, from, at, true)])
    {
        let Some(seen) = puddles(&avatar(), from, at, outline, true) else {
            eprintln!("skipped: no GPU adapter");
            return;
        };
        // the floor within 25 pixels of the avatar, but for the two pixels
        // against it, where no ground may be left on either side
        let stands: Vec<bool> = (0..seen.floor.len())
            .map(|i| !seen.floor[i] && seen.normal[i] != Vec3::ZERO)
            .collect();
        let (far, against) = (grown(&stands, 25), grown(&stands, 2));
        let ring: Vec<usize> = (0..stands.len()).filter(|&i| seen.floor[i] && far[i] && !against[i]).collect();
        let around = ring.len();
        assert!(around > 5_000, "{name}: {around} pixels of floor around the avatar");
        for (way, kept) in seen.kept.iter().enumerate() {
            let dry = ring.iter().filter(|&&i| kept[i] < 0.9).count();
            if outline {
                before[way] = (before[way].0 + dry, before[way].1 + around);
            } else {
                assert!(
                    dry * 1000 <= around,
                    "{name}, {}: {dry} dry pixels of {around} around the avatar",
                    WAYS[way]
                );
            }
        }
    }
    // (these views do show the defect)
    for (way, (dry, around)) in before.into_iter().enumerate() {
        assert!(dry * 100 > around, "{}: {dry} of {around} by the rule before", WAYS[way]);
    }
}

/// Water still runs off what is round: looking for the ground closer must
/// not find it on a stone, whichever way the wet ground is drawn.
#[test]
fn no_puddle_stands_on_a_round_stone_gpu() {
    for radius in [0.1, 0.2, 0.35, 0.5] {
        for from in [Vec3::new(0.3, -3.0, 2.3), Vec3::new(0.3, -1.5, 1.6), Vec3::new(0.3, -4.0, 1.2)] {
            let stone = [Shape::Ball(Vec3::new(0.0, 0.0, radius * 0.4), radius)];
            let at = Vec3::new(0.0, 0.0, 0.2);
            let (Some(now), Some(before)) = (puddles(&stone, from, at, false, true), puddles(&stone, from, at, true, false)) else {
                eprintln!("skipped: no GPU adapter");
                return;
            };
            let stone: Vec<usize> = (0..now.floor.len()).filter(|&i| !now.floor[i] && now.normal[i].z > 0.5).collect();
            assert!(stone.len() > 30, "{radius} m: {} pixels of the stone", stone.len());
            for (way, name) in WAYS.iter().enumerate() {
                let wet = |seen: &Seen| stone.iter().filter(|&&i| seen.kept[way][i] > 0.05).count();
                let (wet, was) = (wet(&now), wet(&before));
                // (by the depth alone, a few pixels of a large stone's top
                // seen from near pass for level ground, as before)
                let most = if way == 0 { 0 } else { was };
                assert!(
                    wet <= most,
                    "{radius} m from {from}, {name}: {wet} wet pixels of {}, {was} before",
                    stone.len()
                );
            }
        }
    }
}

/// Test all three layers, crossing the seams of the cache and walking
/// past the cached area. This exercises the RGBA32F round trip and the
/// addressing of cells on both sides of zero.
#[test]
fn rain_ring_map_agrees_with_procedural_drops_gpu() {
    let _gpu = crate::test_gpu::lock();
    let instance = wgpu::Instance::default();
    let Ok(adapter) = pollster::block_on(instance.request_adapter(&Default::default())) else {
        return;
    };
    let (device, queue) = pollster::block_on(adapter.request_device(&Default::default())).expect("GPU device");
    // Include a cell boundary and a large clock where a phase can wrap.
    for camera in ["-12.5, 6.75, 2.0, 7.25", "0.0, -0.00001, 2.0, 3600.125"] {
        compare_ring_map(&device, &queue, camera);
    }
}

fn compare_ring_map(device: &wgpu::Device, queue: &wgpu::Queue, camera: &str) {
    let env = crate::env_wgsl();
    let functions = ["rain_hash", "rain_rand", "rain_ring_spacing"]
        .map(|name| crate::terrain_tests::wgsl_function(env, name))
        .join("\n");
    let vs = &env[env.find("struct RainWetOut").unwrap()..env.find("fn rain_quality(").unwrap()];
    let lead = env.lines().find(|line| line.starts_with("const RAIN_RING_LEAD")).unwrap();
    let grid = env[env.find("struct RainRingGrid").unwrap()..env.find("fn rain_chop_layer(").unwrap()]
        .replace("@group(1) @binding(15)", "@group(0) @binding(0)");
    let source = format!(
        "struct Frame {{ camera_pos: vec4<f32> }}
var<private> frame: Frame = Frame(vec4<f32>({camera}));
{vs}
{lead}
{functions}
{grid}
@group(0) @binding(1) var<storage, read_write> diffs: array<vec2<f32>>;
@compute @workgroup_size(8, 8)
fn probe(@builtin(global_invocation_id) id: vec3<u32>) {{
    var layer = RING_LARGE;
    if (id.z == 1u) {{ layer = RING_MEDIUM; }}
    if (id.z == 2u) {{ layer = RING_SMALL; }}
    let xy = frame.camera_pos.xy + (vec2<f32>(id.xy) - 64.0) * (layer.cell * 1.25);
    let bend = vec2<f32>(0.127, -0.347);
    let spacing = 0.003 + f32(id.x % 17u) * 0.002;
    let a = rain_ripples_layer(xy, frame.camera_pos.w, layer, bend, spacing, rain_ring_map, true);
    let b = rain_ripples_layer(xy, frame.camera_pos.w, layer, bend, spacing, rain_ring_map, false);
    var error = length(a - b);
    if (all(abs(vec2<i32>(id.xy) - 64) < vec2<i32>(16))) {{
        // Inside the map, the cached time must win even if the fallback
        // would generate completely different drops.
        let cached = rain_ripples_layer(xy, frame.camera_pos.w + 0.37, layer, bend, spacing, rain_ring_map, true);
        error = max(error, length(cached - a));
    }}
    let cell = rain_ring_origin(layer, rain_ring_turn(layer)) + vec2<i32>(id.xy);
    let index = cell & vec2<i32>(RING_SIDE - 1);
    let texel = vec2<i32>(index.x * 2, index.y + layer.row * RING_SIDE);
    let expected = rain_ring(vec2<f32>(cell), frame.camera_pos.w, layer);
    error = max(error, length(textureLoad(rain_ring_map, texel, 0) - expected.wave));
    error = max(error, length(textureLoad(rain_ring_map, texel + vec2<i32>(1, 0), 0) - expected.train));
    diffs[(id.z * 128u + id.y) * 128u + id.x] = vec2<f32>(error, length(b));
}}"
    );
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("rain ring test"),
        source: wgpu::ShaderSource::Wgsl(source.into()),
    });
    let format = wgpu::TextureFormat::Rgba32Float;
    let draw = device.create_render_pipeline_cached(&wgpu::RenderPipelineDescriptor {
        label: Some("rain ring test"),
        layout: None,
        vertex: wgpu::VertexState {
            module: &module,
            entry_point: Some("vs_rain_wet"),
            compilation_options: Default::default(),
            buffers: &[],
        },
        primitive: Default::default(),
        depth_stencil: None,
        multisample: Default::default(),
        fragment: Some(wgpu::FragmentState {
            module: &module,
            entry_point: Some("fs_rain_rings"),
            compilation_options: Default::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format,
                blend: None,
                write_mask: wgpu::ColorWrites::ALL,
            })],
        }),
        multiview_mask: None,
        cache: None,
    });
    let probe = device.create_compute_pipeline_cached(&wgpu::ComputePipelineDescriptor {
        label: Some("rain ring test"),
        layout: None,
        module: &module,
        entry_point: Some("probe"),
        compilation_options: Default::default(),
        cache: None,
    });
    let (_, map) = crate::renderer::make_view(
        device,
        "rain ring map",
        256,
        384,
        format,
        1,
        wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
    );
    let size = 128 * 128 * 3 * 8;
    let data = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("ring differences"),
        size,
        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
        mapped_at_creation: false,
    });
    let read = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("ring readback"),
        size: crate::readback::readback_size(size),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("rain ring test"),
        layout: &probe.get_bind_group_layout(0),
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(&map),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: data.as_entire_binding(),
            },
        ],
    });
    let mut encoder = device.create_command_encoder(&Default::default());
    {
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("rain ring test"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &map,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_pipeline(&draw);
        pass.draw(0..3, 0..1);
    }
    {
        let mut pass = encoder.begin_compute_pass(&Default::default());
        pass.set_pipeline(&probe);
        pass.set_bind_group(0, &bind, &[]);
        pass.dispatch_workgroups(16, 16, 3);
    }
    encoder.copy_buffer_to_buffer(&data, 0, &read, 0, size);
    queue.submit([encoder.finish()]);
    read.map_async(wgpu::MapMode::Read, ..size, |_| {});
    device.poll(wgpu::PollType::wait_indefinitely()).expect("poll");
    let values = crate::readback::f32s(&read.get_mapped_range(..size).expect("mapped"));
    for (layer, values) in values.as_chunks::<{ 128 * 128 * 2 }>().0.iter().enumerate() {
        let mut peak = 0.0f32;
        let mut error = 0.0f32;
        for pair in values.as_chunks::<2>().0 {
            assert!(pair[0].is_finite() && pair[1].is_finite());
            error = error.max(pair[0]);
            peak = peak.max(pair[1]);
        }
        assert!(
            peak > 0.1 && error < 1e-4,
            "{camera}, ring layer {layer}, peak {peak}, maximum error {error}"
        );
    }
}

/// The four taps in row order, including clamped edges, a missing height
/// and wet texels reaching different heights under the same point.
#[test]
fn rain_gathers_match_four_loads_gpu() {
    use crate::rt_shadows::{storage_entry, texture_entry};
    use wgpu::BindingResource::{Sampler, TextureView};

    let _gpu = crate::test_gpu::lock();
    let Some((device, queue)) = crate::test_gpu::device() else {
        return;
    };
    let env = crate::env_wgsl();
    let functions = ["rain_pool_height", "rain_terrain", "rain_wet_memory"]
        .map(|name| crate::terrain_tests::wgsl_function(env, name))
        .join("\n");
    let source = format!(
        "struct Frame {{ rain: vec4<f32>, rain_wet: vec4<f32> }}
var<private> frame: Frame = Frame(vec4<f32>(1.0, -2.0, 1.0, 4.0), vec4<f32>(-2.0, 1.0, 4.0, 1.0));
@group(0) @binding(0) var rain_ground: texture_2d<f32>;
@group(0) @binding(1) var rain_wetness: texture_2d<f32>;
@group(0) @binding(2) var point_clamp: sampler;
@group(0) @binding(3) var<storage, read_write> taps: array<vec4<f32>>;
{functions}
@compute @workgroup_size(8, 8)
fn probe(@builtin(global_invocation_id) id: vec3<u32>) {{
    // Quarter-texel steps from outside one edge to beyond the other.
    let p = vec2<f32>(id.xy) * 0.25 - 1.0;
    let world = vec3<f32>(p + vec2<f32>(-1.5, 1.5), 32.0);
    var wet = -1.0;
    if (all(p >= vec2<f32>(0.0)) && all(p <= vec2<f32>(3.0))) {{
        var w = vec4<f32>(0.0);
        for (var k = 0; k < 4; k++) {{
            let at = vec2<i32>(floor(p)) + vec2<i32>(k % 2, k / 2);
            let s = textureLoad(rain_wetness, min(at, vec2<i32>(3)), 0);
            w[k] = smoothstep(-0.3, -0.05, world.z - s.x) * s.y;
        }}
        let f = fract(p);
        wet = mix(mix(w.x, w.y, f.x), mix(w.z, w.w, f.x), f.y);
    }}
    // rain_terrain still uses the four original textureLoad calls.
    taps[id.y * 24u + id.x] = vec4<f32>(rain_pool_height(world.xy, 4.0), rain_terrain(world.xy), rain_wet_memory(world), wet);
}}"
    );
    let module = device.create_compute_module(wgpu::ShaderModuleDescriptor {
        label: Some("rain taps"),
        source: wgpu::ShaderSource::Wgsl(source.into()),
    });
    let float = wgpu::TextureSampleType::Float { filterable: false };
    let sampler = wgpu::BindGroupLayoutEntry {
        binding: 2,
        visibility: wgpu::ShaderStages::COMPUTE,
        ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::NonFiltering),
        count: None,
    };
    let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("rain taps"),
        entries: &[texture_entry(0, float), texture_entry(1, float), sampler, storage_entry(3, false)],
    });
    let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("rain taps"),
        bind_group_layouts: &[Some(&layout)],
        immediate_size: 0,
    });
    let pipeline = device.create_compute_pipeline_cached(&wgpu::ComputePipelineDescriptor {
        label: Some("rain taps"),
        layout: Some(&pipeline_layout),
        module: &module,
        entry_point: Some("probe"),
        compilation_options: Default::default(),
        cache: None,
    });
    let map = |format, data: &[u8]| {
        device
            .create_texture_with_data(
                &queue,
                &wgpu::TextureDescriptor {
                    label: Some("rain taps"),
                    size: wgpu::Extent3d {
                        width: 4,
                        height: 4,
                        depth_or_array_layers: 1,
                    },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format,
                    usage: wgpu::TextureUsages::TEXTURE_BINDING,
                    view_formats: &[],
                },
                wgpu::util::TextureDataOrder::LayerMajor,
                data,
            )
            .create_view(&Default::default())
    };
    let heights = [
        2.0f32, 7.0, 3.0, 5.0, 8.0, 9.0, 12.0, 16.0, 21.0, -4000.0, 18.0, 24.0, 6.0, 1.0, 15.0, 4.0,
    ];
    let wet = std::array::from_fn::<_, 16, _>(|i| [32.0 + ((i * 5) % 8) as f32 / 16.0, (i + 1) as f32 / 16.0, 0.0, 0.0]);
    let ground = map(wgpu::TextureFormat::R32Float, bytemuck::cast_slice(&heights));
    let memory = map(wgpu::TextureFormat::Rgba32Float, bytemuck::cast_slice(&wet));
    let point = device.create_sampler(&Default::default());
    let out = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("rain taps"),
        size: 24 * 24 * 16,
        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
        mapped_at_creation: false,
    });
    let entries: Vec<_> = [TextureView(&ground), TextureView(&memory), Sampler(&point), out.as_entire_binding()]
        .into_iter()
        .zip(0..)
        .map(|(resource, binding)| wgpu::BindGroupEntry { binding, resource })
        .collect();
    let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("rain taps"),
        layout: &layout,
        entries: &entries,
    });
    let mut encoder = device.create_command_encoder(&Default::default());
    {
        let mut pass = encoder.begin_compute_pass(&Default::default());
        pass.set_pipeline(&pipeline);
        pass.set_bind_group(0, &bind, &[]);
        pass.dispatch_workgroups(3, 3, 1);
    }
    queue.submit([encoder.finish()]);
    let values: Vec<[f32; 4]> = crate::test_gpu::read(&device, &queue, &out);
    assert_eq!(values[4 * 24 + 4], [2.0, 2.0, 0.0625, 0.0625]);
    assert_eq!(values[12 * 24 + 8][0], -1e9);
    assert_eq!(values[18 * 24 + 18], [4.0, 4.0, -1.0, -1.0]);
    for (i, [h, reference, w, wet]) in values.into_iter().enumerate() {
        assert!((h - reference).abs() < 1e-5, "height at {i}: {h} vs {reference}");
        assert!((w - wet).abs() < 1e-5, "wetness at {i}: {w} vs {wet}");
    }
}

//! env.wgsl `water_mirror` on the GPU: the ray a wave sends off, followed
//! through the mirrored picture. The picture is worked out here from a small
//! scene (a boat's side near the camera, an island far off), so what each
//! ray finds can be compared with what it truly meets.

use crate::pipeline_cache::CachedPipelines;
use glam::Vec3;

/// The picture's stand-ins and the cases: what the shader found, and what
/// tracing the scene itself meets (0 the sky, 1 the boat, 2 the island).
/// `frame.eye.w` is how far off the boat stands (0: no boat).
const HARNESS: &str = r#"
struct Frame { view_proj: mat4x4<f32>, inv_view_proj: mat4x4<f32>, curvature: vec4<f32>, params: vec4<f32>, eye: vec4<f32> };
struct Fx { counts: vec4<u32> };
@group(0) @binding(0) var<uniform> frame: Frame;
@group(0) @binding(1) var<storage, read_write> results: array<vec4<f32>>;
var<private> water_fx: Fx;
const SIZE = vec2<f32>(400.0, 225.0);

// x how far, y what
fn scene(from_at: vec3<f32>, dir: vec3<f32>) -> vec2<f32> {
    let walls = array<vec4<f32>, 2>(vec4<f32>(frame.eye.w, 2.0, 1.5, 1.0), vec4<f32>(60.0, 20.0, 25.0, 2.0));
    for (var i = select(1, 0, frame.eye.w > 0.0); i < 2; i++) {
        let wall = walls[i];
        let t = (wall.x - from_at.y) / dir.y;
        let p = from_at + dir * t;
        if (t > 0.0 && abs(p.x) < wall.y && p.z > 0.0 && p.z < wall.z) { return vec2<f32>(t, wall.w); }
    }
    return vec2<f32>(0.0);
}
// the mirrored scene's: its depth and what is there
fn picture(px: vec2<f32>) -> vec2<f32> {
    let uv = px / SIZE;
    let far_at = frame.inv_view_proj * vec4<f32>(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0, 0.001, 1.0);
    let dir = normalize(far_at.xyz / far_at.w - frame.eye.xyz);
    let flip = vec3<f32>(1.0, 1.0, -1.0);
    let hit = scene(frame.eye.xyz * flip, dir * flip);
    if (hit.y == 0.0) { return vec2<f32>(0.0); }
    let c = frame.view_proj * vec4<f32>(frame.eye.xyz + dir * hit.x, 1.0);
    return vec2<f32>(c.z / c.w, hit.y);
}
fn picture_depth(px: vec2<i32>, level: i32) -> f32 { return picture(vec2<f32>(px) + 0.5).x; }
fn picture_colour(uv: vec2<f32>, level: f32) -> vec4<f32> {
    let px = clamp(floor(uv * SIZE), vec2<f32>(0.0), SIZE - 1.0) + 0.5;
    return vec4<f32>(picture(px).y);
}
fn sky_color(dir: vec3<f32>) -> vec3<f32> { return vec3<f32>(0.0); }
"#;

const CASES: &str = r#"
@compute @workgroup_size(64)
fn cases(@builtin(global_invocation_id) id: vec3<u32>) {
    let i = id.x;
    if (i >= arrayLength(&results)) { return; }
    // (Low water quality has no trace)
    let quality = 1u + i % 3u;
    let tilt = f32((i / 3u) % 8u) * 0.04;
    let at = vec3<f32>(f32((i / 24u) % 13u) - 6.0, 10.0 + f32((i / 312u) % 41u), 0.0);
    water_fx.counts = vec4<u32>(0u, 0u, 0u, quality);
    let view = normalize(at - frame.eye.xyz);
    let dir = reflect(view, normalize(vec3<f32>(0.0, -tilt, 1.0)));
    results[i] = vec4<f32>(water_mirror(at, dir).x, scene(at, dir).y, tilt, f32(quality));
}
"#;

const COUNT: u32 = 3 * 8 * 13 * 41;

#[test]
fn a_waves_ray_finds_what_it_truly_meets_on_gpu() {
    let shader = crate::env_wgsl().to_owned();
    let env = shader.replace("\r\n", "\n");
    let start = env.find("fn water_mirror(").expect("water_mirror");
    let end = start + env[start..].find("\n}\n").expect("the end of water_mirror") + 3;
    let body = env[start..end]
        .replace("textureDimensions(water_refl_depth)", "SIZE")
        .replace("textureLoad(water_refl_depth, ", "picture_depth(")
        .replace("textureSampleLevel(water_refl_tex, lin_clamp, ", "picture_colour(");
    assert!(
        !body.contains("water_refl_"),
        "a read of the picture the test does not stand in for"
    );

    let _gpu = crate::test_gpu::lock();
    let instance = wgpu::Instance::default();
    let Ok(adapter) = pollster::block_on(instance.request_adapter(&Default::default())) else {
        return;
    };
    let (device, queue) = pollster::block_on(adapter.request_device(&Default::default())).expect("GPU device");
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("water mirror test"),
        source: wgpu::ShaderSource::Wgsl(format!("{HARNESS}\n{body}\n{CASES}").into()),
    });
    let pipeline = device.create_compute_pipeline_cached(&wgpu::ComputePipelineDescriptor {
        label: Some("water mirror test"),
        layout: None,
        module: &module,
        entry_point: Some("cases"),
        compilation_options: Default::default(),
        cache: None,
    });

    // The boat stands before every wave looked at, 8 m off or just before
    // the nearest ones (10 m): none of them may show it. (Behind it, the
    // picture lacks part of the island: there the sky is the answer, as a
    // screen-space reflection has nothing else to give.)
    for boat in [8.0, 9.6] {
        let ghosts = run(&device, &queue, &pipeline, boat).iter().filter(|r| r[0] == 1.0).count();
        assert_eq!(ghosts, 0, "waves showing the boat {boat} m off in front of them");
    }

    // With the island alone, every ray finds what it meets: the picture's
    // pixels are coarse, so a few rays along its outline differ.
    let alone = run(&device, &queue, &pipeline, 0.0);
    for quality in 1..4 {
        for flat in [true, false] {
            let rays: Vec<_> = alone.iter().filter(|r| r[3] == quality as f32 && (r[2] == 0.0) == flat).collect();
            let island = rays.iter().filter(|r| r[1] == 2.0).count();
            assert!(island > 100 && island < rays.len(), "the island and the sky are both looked at");
            let wrong = rays.iter().filter(|r| r[0] != r[1]).count();
            assert!(
                wrong * 20 < rays.len(),
                "quality {quality}, flat {flat}: {wrong} of {} rays wrong",
                rays.len()
            );
        }
    }
}

/// Every case, the boat `boat` m off (0: none): `[found, truth, tilt, quality]`.
fn run(device: &wgpu::Device, queue: &wgpu::Queue, pipeline: &wgpu::ComputePipeline, boat: f32) -> Vec<[f32; 4]> {
    let eye = Vec3::new(0.0, 0.0, 3.0);
    let view = glam::camera::rh::view::look_to_mat4(eye, Vec3::new(0.0, 1.0, -0.1).normalize(), Vec3::Z);
    let view_proj = glam::camera::rh::proj::directx::perspective_infinite_reverse(60f32.to_radians(), 400.0 / 225.0, 0.1) * view;
    let mut words = Vec::new();
    words.extend(view_proj.to_cols_array());
    words.extend(view_proj.inverse().to_cols_array());
    words.extend([0.0; 8]);
    words.extend([eye.x, eye.y, eye.z, boat]);
    let uniform = device.create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size: (words.len() * 4) as u64,
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    queue.write_buffer(&uniform, 0, bytemuck::cast_slice(&words));
    let size = u64::from(COUNT) * 16;
    let results = device.create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size,
        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
        mapped_at_creation: false,
    });
    let readback = device.create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size: crate::readback::readback_size(size),
        usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: None,
        layout: &pipeline.get_bind_group_layout(0),
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: uniform.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: results.as_entire_binding(),
            },
        ],
    });
    let mut encoder = device.create_command_encoder(&Default::default());
    {
        let mut pass = encoder.begin_compute_pass(&Default::default());
        pass.set_pipeline(pipeline);
        pass.set_bind_group(0, &group, &[]);
        pass.dispatch_workgroups(COUNT.div_ceil(64), 1, 1);
    }
    encoder.copy_buffer_to_buffer(&results, 0, &readback, 0, size);
    queue.submit([encoder.finish()]);
    readback.slice(..).map_async(wgpu::MapMode::Read, |r| r.expect("map"));
    device.poll(wgpu::PollType::wait_indefinitely()).expect("poll");
    let found: Vec<[f32; 4]> = bytemuck::cast_slice(&readback.slice(..size).get_mapped_range().expect("mapped")).to_vec();
    found
}

/// How much of the flat void sea is left (`water_far_keep`), by the camera's
/// height over it and the distance along the ground. At 300 m the whole sea
/// was gone past 1 km once, for a look only from 10 and 3,000 m; then the view
/// straight down ended in a round patch, the same size from every height.
#[test]
fn the_sea_is_whole_from_a_flying_height_and_ends_softly_from_above_on_gpu() {
    let env = crate::env_wgsl().replace("\r\n", "\n");
    let keep = crate::blend_tests::shader_function(&env, "water_far_keep", &[]);
    let common = include_str!("shaders/common.wgsl").replace("\r\n", "\n");
    let far_terrain = common
        .lines()
        .find(|line| line.starts_with("const FEATURE_FAR_TERRAIN:"))
        .expect("the far terrain's bit");
    // (z: a curved planet, w: the far terrain is drawn)
    let source = format!(
        "struct F {{ curvature: vec4<f32>, features: vec4<u32> }};
var<private> frame: F;
{far_terrain}
{keep}
fn rule(v: vec4<f32>) -> f32 {{
    frame.curvature.z = v.z;
    frame.features.w = u32(v.w);
    return water_far_keep(v.x, v.y);
}}"
    );
    // The sea's far edge, 16 km out, and its corners.
    let (edge, corner) = (16_384.0, 23_170.0);
    // along, height, curved, far terrain; the least and the most that is left
    let cases: [([f32; 4], f32, f32); 23] = [
        // at the water and under it: no division by 0
        ([0.0, 0.0, 0.0, 0.0], 1.0, 1.0),
        ([corner, 0.0, 0.0, 0.0], 1.0, 1.0),
        ([corner, -20.0, 0.0, 0.0], 1.0, 1.0),
        ([1_024.0, 10.0, 0.0, 0.0], 1.0, 1.0),
        ([corner, 10.0, 0.0, 0.0], 1.0, 1.0),
        ([1_024.0, 300.0, 0.0, 0.0], 1.0, 1.0),
        ([corner, 300.0, 0.0, 0.0], 1.0, 1.0),
        ([corner, 512.0, 0.0, 0.0], 1.0, 1.0),
        ([edge, 600.0, 0.0, 0.0], 0.9, 0.95),
        ([800.0, 800.0, 0.0, 0.0], 1.0, 1.0),
        ([edge, 800.0, 0.0, 0.0], 0.35, 0.45),
        // whole as far out as the camera is high, gone at four times that
        ([1_024.0, 1_024.0, 0.0, 0.0], 1.0, 1.0),
        ([4_096.0, 1_024.0, 0.0, 0.0], 0.0, 0.0),
        ([1_500.0, 1_500.0, 0.0, 0.0], 1.0, 1.0),
        ([3_000.0, 1_500.0, 0.0, 0.0], 0.7, 0.78),
        ([6_000.0, 1_500.0, 0.0, 0.0], 0.0, 0.0),
        ([3_000.0, 3_000.0, 0.0, 0.0], 1.0, 1.0),
        ([12_000.0, 3_000.0, 0.0, 0.0], 0.0, 0.0),
        ([corner, 3_000.0, 0.0, 0.0], 0.0, 0.0),
        // never later than at the sea's own edge
        ([4_096.0, 8_000.0, 0.0, 0.0], 1.0, 1.0),
        ([edge, 8_000.0, 0.0, 0.0], 0.0, 0.0),
        // left as it is: a curved planet, and the far terrain's coasts
        ([corner, 3_000.0, 1.0, 0.0], 1.0, 1.0),
        ([corner, 3_000.0, 0.0, 2.0], 1.0, 1.0),
    ];
    let inputs: Vec<[f32; 4]> = cases.iter().map(|case| case.0).collect();
    let Some(kept) = crate::blend_tests::evaluate(&source, &inputs) else {
        return;
    };
    for ((at, least, most), kept) in cases.iter().zip(kept) {
        assert!(
            kept >= least - 1e-4 && kept <= most + 1e-4,
            "{kept} left at {at:?}, not {least} to {most}"
        );
    }
}

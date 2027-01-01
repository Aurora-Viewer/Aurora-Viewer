//! GPU checks of the ray query features the ray-traced shadows build on
//! (task `rt-shadows`, step 0), on every backend of this PC that has ray
//! queries: the TLAS instance flags (facing cull off for double-sided faces,
//! flipped facing for mirrored instances, forced opacity) and the candidate
//! loop of a non-opaque BLAS, where an alpha-masked face accepts or refuses
//! a hit, and where a ray keeps only the faces it meets from their front
//! (rt_gi.wgsl `other_side`); a ray over a stretch of its line, which meets
//! the face that stands in it and none before or past it (rt_gi.wgsl
//! `follows`); a bottom level updated in place, as the
//! skeletons' are (rt_levels.rs `blas_update`); how far a ray from a
//! face turned from the light goes through its own rounded mesh
//! (rt_common.wgsl `own_rounding`); and the old pose of an avatar left
//! waiting, which a shadow ray from that avatar goes by near its start
//! and no further (rt_common.wgsl `late_lets_by`, `late_passes`). Ignored
//! by default, like the
//! crate's other GPU tests: run with
//! `cargo test --workspace rt_flags -- --ignored --nocapture`.
//!
//! The scene: one triangle, counter-clockwise seen from +z, instanced eight
//! times along x, each instance with its own mask bit so that a ray can
//! only meet the one it aims at. Rays come from +z ("front") or -z ("back").

use wgpu::util::DeviceExt;

const SHADER: &str = r#"
enable wgpu_ray_query;

struct Case {
    // (w: where the ray starts along its line, and `dir.w` where it ends)
    origin: vec4<f32>,
    dir: vec4<f32>,
    // x: ray flags, y: cull mask, z: 1 = alpha test in the candidate loop
    // (accept the hit only where the first barycentric is over 0.5), 2 =
    // accept only a face met from its front
    params: vec4<u32>,
}

@group(0) @binding(0) var tlas: acceleration_structure;
@group(0) @binding(1) var<storage, read> cases: array<Case>;
// x: hit (1) and front face (2), y: how far along the ray (mm), z:
// candidates seen, w: instance custom data
@group(0) @binding(2) var<storage, read_write> results: array<vec4<u32>>;

@compute @workgroup_size(1)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    let c = cases[id.x];
    var rq: ray_query;
    rayQueryInitialize(&rq, tlas, RayDesc(c.params.x, c.params.y, c.origin.w, c.dir.w, c.origin.xyz, c.dir.xyz));
    var candidates = 0u;
    while (rayQueryProceed(&rq)) {
        let cand = rayQueryGetCandidateIntersection(&rq);
        candidates += 1u;
        if (c.params.z == 0u || (c.params.z == 1u && cand.barycentrics.x > 0.5) || (c.params.z == 2u && cand.front_face)) {
            rayQueryConfirmIntersection(&rq);
        }
    }
    let hit = rayQueryGetCommittedIntersection(&rq);
    var out = vec4<u32>(0u, 0u, candidates, 0u);
    if (hit.kind != RAY_QUERY_INTERSECTION_NONE) {
        out = vec4<u32>(1u + select(0u, 2u, hit.front_face), u32(hit.t * 1000.0 + 0.5), candidates, hit.instance_custom_data);
    }
    results[id.x] = out;
}
"#;

// RayDesc flags (naga's RAY_FLAG_*).
const NONE: u32 = 0;
const CULL_BACK: u32 = 0x10;
const FORCE_NO_OPAQUE: u32 = 0x02;
/// `Case::params.z`: the candidate loop accepts only a face met from its
/// front.
const FRONT_ONLY: u32 = 2;

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Case {
    origin: [f32; 4],
    dir: [f32; 4],
    params: [u32; 4],
}

/// What one ray met.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Seen {
    hit: bool,
    front: bool,
    /// How far along the ray, in millimetres.
    at: u32,
    candidates: u32,
    custom: u32,
}

/// The instance spacing along x.
const STEP: f32 = 4.0;

/// Barycentrics of the triangle (-1,-1), (1,-1), (0,1): (x, y) = (0.5, -0.8)
/// has u = 0.7 (the alpha test accepts it), (-0.5, -0.8) has u = 0.2 (it
/// refuses it).
const ACCEPTED: (f32, f32) = (0.5, -0.8);
const REFUSED: (f32, f32) = (-0.5, -0.8);

fn case(instance: u32, front: bool, flags: u32, at: (f32, f32), alpha: bool) -> Case {
    let z = if front { 5.0 } else { -5.0 };
    Case {
        origin: [instance as f32 * STEP + at.0, at.1, z, 0.001],
        dir: [0.0, 0.0, -z.signum(), 100.0],
        params: [flags, 1 << instance, alpha as u32, 0],
    }
}

/// A ray from the front at `instance`, 5 m from it, over the stretch of its
/// line from `from` to `to` (m) alone.
fn stretch(instance: u32, from: f32, to: f32) -> Case {
    let mut ray = case(instance, true, NONE, (0.0, -0.5), false);
    ray.origin[3] = from;
    ray.dir[3] = to;
    ray
}

/// A ray at `instance`'s place that meets the instances of `mask`, every
/// face a candidate, and keeps only one met from its front.
fn front_only(instance: u32, mask: u32, front: bool) -> Case {
    Case {
        params: [FORCE_NO_OPAQUE, mask, FRONT_ONLY, 0],
        ..case(instance, front, NONE, (0.0, -0.5), false)
    }
}

/// A device with ray queries on `backend`, or why there is none.
fn device(backend: wgpu::Backends) -> Result<(wgpu::Device, wgpu::Queue, String), String> {
    let mut desc = wgpu::InstanceDescriptor::new_without_display_handle();
    desc.backends = backend;
    let instance = wgpu::Instance::new(desc);
    let adapter = pollster::block_on(instance.request_adapter(&Default::default())).map_err(|e| format!("no adapter: {e}"))?;
    let info = adapter.get_info();
    let name = format!("{:?} {} ({})", info.backend, info.name, info.driver_info);
    if !adapter.features().contains(wgpu::Features::EXPERIMENTAL_RAY_QUERY) {
        return Err(format!("{name}: no ray query"));
    }
    let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        label: Some("rt flags test"),
        required_features: wgpu::Features::EXPERIMENTAL_RAY_QUERY,
        // (two top levels to a pass, the still faces' and the posed ones',
        // as the viewer's passes bind them)
        required_limits: wgpu::Limits {
            max_acceleration_structures_per_shader_stage: 2,
            ..wgpu::Limits::default().using_minimum_supported_acceleration_structure_values()
        },
        // SAFETY: a test of the experimental ray query API itself; the
        // device lives only for this test.
        experimental_features: unsafe { wgpu::ExperimentalFeatures::enabled() },
        ..Default::default()
    }))
    .map_err(|e| format!("{name}: {e}"))?;
    Ok((device, queue, name))
}

struct Scene {
    _vertices: wgpu::Buffer,
    _opaque: wgpu::Blas,
    _masked: wgpu::Blas,
    tlas: wgpu::Tlas,
}

/// The triangle as an opaque BLAS and as a non-opaque one, and a TLAS of
/// the instances (`instances`: BLAS non-opaque?, mirrored?, flags), `step`
/// apart along x: 0 puts them all in one place.
fn scene(device: &wgpu::Device, queue: &wgpu::Queue, instances: &[(bool, bool, wgpu::TlasInstanceFlags)], step: f32) -> Scene {
    let positions: [[f32; 3]; 3] = [[-1.0, -1.0, 0.0], [1.0, -1.0, 0.0], [0.0, 1.0, 0.0]];
    let vertices = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some("rt flags triangle"),
        contents: bytemuck::cast_slice(&positions),
        usage: wgpu::BufferUsages::BLAS_INPUT,
    });
    let size = |flags| wgpu::BlasTriangleGeometrySizeDescriptor {
        vertex_format: wgpu::VertexFormat::Float32x3,
        vertex_count: 3,
        index_format: None,
        index_count: None,
        flags,
    };
    let opaque_size = size(wgpu::AccelerationStructureGeometryFlags::OPAQUE);
    let masked_size = size(wgpu::AccelerationStructureGeometryFlags::empty());
    let blas = |label, size: &wgpu::BlasTriangleGeometrySizeDescriptor| {
        device.create_blas(
            &wgpu::CreateBlasDescriptor {
                label: Some(label),
                flags: wgpu::AccelerationStructureFlags::PREFER_FAST_TRACE,
                update_mode: wgpu::AccelerationStructureUpdateMode::Build,
            },
            wgpu::BlasGeometrySizeDescriptors::Triangles {
                descriptors: vec![size.clone()],
            },
        )
    };
    let opaque = blas("rt flags opaque", &opaque_size);
    let masked = blas("rt flags masked", &masked_size);
    let mut tlas = device.create_tlas(&wgpu::CreateTlasDescriptor {
        label: Some("rt flags tlas"),
        max_instances: instances.len() as u32,
        flags: wgpu::AccelerationStructureFlags::PREFER_FAST_TRACE,
        update_mode: wgpu::AccelerationStructureUpdateMode::Build,
    });
    for (i, &(non_opaque, mirrored, flags)) in instances.iter().enumerate() {
        let sx = if mirrored { -1.0 } else { 1.0 };
        let transform = [sx, 0.0, 0.0, i as f32 * step, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0];
        let blas = if non_opaque { &masked } else { &opaque };
        tlas[i] = Some(wgpu::TlasInstance::new(blas, transform, 100 + i as u32, 1 << i).with_flags(flags));
    }
    let entry = |blas, size| wgpu::BlasBuildEntry {
        blas,
        geometry: wgpu::BlasGeometries::TriangleGeometries(vec![wgpu::BlasTriangleGeometry {
            size,
            vertex_buffer: &vertices,
            first_vertex: 0,
            vertex_stride: std::mem::size_of::<[f32; 3]>() as wgpu::BufferAddress,
            index_buffer: None,
            first_index: None,
            transform_buffer: None,
            transform_buffer_offset: None,
        }]),
    };
    let mut encoder = device.create_command_encoder(&Default::default());
    encoder.build_acceleration_structures([&entry(&opaque, &opaque_size), &entry(&masked, &masked_size)], [&tlas]);
    queue.submit([encoder.finish()]);
    Scene {
        _vertices: vertices,
        _opaque: opaque,
        _masked: masked,
        tlas,
    }
}

/// Traces `cases` through `tlas` and reads back what each ray met.
fn trace(device: &wgpu::Device, queue: &wgpu::Queue, tlas: &wgpu::Tlas, cases: &[Case]) -> Vec<Seen> {
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("rt flags shader"),
        source: wgpu::ShaderSource::Wgsl(SHADER.into()),
    });
    use crate::pipeline_cache::CachedPipelines;
    let pipeline = device.create_compute_pipeline_cached(&wgpu::ComputePipelineDescriptor {
        label: Some("rt flags pipeline"),
        layout: None,
        module: &module,
        entry_point: Some("main"),
        compilation_options: Default::default(),
        cache: None,
    });
    let input = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some("rt flags cases"),
        contents: bytemuck::cast_slice(cases),
        usage: wgpu::BufferUsages::STORAGE,
    });
    let bytes = (cases.len() * 16) as u64;
    let output = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("rt flags results"),
        size: bytes,
        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
        mapped_at_creation: false,
    });
    let read = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("rt flags read"),
        size: crate::readback::readback_size(bytes),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("rt flags bind"),
        layout: &pipeline.get_bind_group_layout(0),
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::AccelerationStructure(tlas),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: input.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 2,
                resource: output.as_entire_binding(),
            },
        ],
    });
    let mut encoder = device.create_command_encoder(&Default::default());
    {
        let mut pass = encoder.begin_compute_pass(&Default::default());
        pass.set_pipeline(&pipeline);
        pass.set_bind_group(0, &bind, &[]);
        pass.dispatch_workgroups(cases.len() as u32, 1, 1);
    }
    encoder.copy_buffer_to_buffer(&output, 0, &read, 0, bytes);
    queue.submit([encoder.finish()]);
    read.slice(..bytes).map_async(wgpu::MapMode::Read, |r| r.expect("map"));
    device.poll(wgpu::PollType::wait_indefinitely()).expect("poll");
    let data = read.slice(..bytes).get_mapped_range().expect("mapped");
    bytemuck::cast_slice::<u8, [u32; 4]>(&data)
        .iter()
        .map(|r| Seen {
            hit: r[0] & 1 == 1,
            front: r[0] & 2 == 2,
            at: r[1],
            candidates: r[2],
            custom: r[3],
        })
        .collect()
}

/// The checks on one backend; `Err` names the first one that failed.
fn check(backend: wgpu::Backends) -> Result<String, String> {
    use wgpu::TlasInstanceFlags as F;
    let (device, queue, name) = match device(backend) {
        Ok(d) => d,
        Err(why) => return Ok(format!("skipped: {why}")),
    };
    let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
    let built = scene(
        &device,
        &queue,
        &[
            (false, false, F::empty()),                      // 0 plain
            (false, false, F::TRIANGLE_FACING_CULL_DISABLE), // 1 double-sided
            (false, false, F::TRIANGLE_FLIP_FACING),         // 2 flipped
            (false, true, F::empty()),                       // 3 mirrored
            (false, true, F::TRIANGLE_FLIP_FACING),          // 4 mirrored, flipped
            (true, false, F::empty()),                       // 5 non-opaque
            (true, false, F::FORCE_OPAQUE),                  // 6 non-opaque, forced opaque
            (false, false, F::FORCE_NO_OPAQUE),              // 7 opaque, forced non-opaque
        ],
        STEP,
    );
    let o = (0.0, -0.5);
    let cases = [
        case(0, true, NONE, o, false),       // 0
        case(0, false, NONE, o, false),      // 1
        case(0, true, CULL_BACK, o, false),  // 2
        case(0, false, CULL_BACK, o, false), // 3
        case(1, true, CULL_BACK, o, false),  // 4
        case(1, false, CULL_BACK, o, false), // 5
        case(2, true, NONE, o, false),       // 6
        case(2, true, CULL_BACK, o, false),  // 7
        case(3, true, NONE, o, false),       // 8
        case(4, true, NONE, o, false),       // 9
        case(5, true, NONE, ACCEPTED, true), // 10
        case(5, true, NONE, REFUSED, true),  // 11
        case(6, true, NONE, REFUSED, true),  // 12
        case(7, true, NONE, REFUSED, true),  // 13
        case(7, true, NONE, ACCEPTED, true), // 14
        front_only(1, 1 << 1, true),         // 15
        front_only(1, 1 << 1, false),        // 16
        stretch(0, 4.5, 5.5),                // 17
        stretch(0, 5.2, 6.2),                // 18
        stretch(0, 3.8, 4.8),                // 19
    ];
    let s = trace(&device, &queue, &built.tlas, &cases);
    // Two faces back to back in one place, as a skeleton's are met: from
    // both sides, the second one's front turned the other way.
    let pair = scene(
        &device,
        &queue,
        &[
            (false, false, F::TRIANGLE_FACING_CULL_DISABLE),
            (false, false, F::TRIANGLE_FACING_CULL_DISABLE | F::TRIANGLE_FLIP_FACING),
        ],
        0.0,
    );
    let p = trace(
        &device,
        &queue,
        &pair.tlas,
        &[front_only(0, 0b11, true), front_only(0, 0b11, false)],
    );
    if let Some(e) = pollster::block_on(scope.pop()) {
        return Err(format!("{name}: validation error: {e}"));
    }
    let fail = |what: &str| Err(format!("{name}: {what}; seen {s:#?}"));
    let front_from_plus_z = s[0].front;

    if !(s[0].hit && s[1].hit) || s[0].front == s[1].front {
        return fail("a plain instance is hit from both sides, front on one side only");
    }
    if s.iter().take(10).any(|r| r.hit && r.candidates != 0) {
        return fail("an opaque BLAS gave a candidate");
    }
    if s[0].custom != 100 || s[6].custom != 102 || s[10].custom != 105 {
        return fail("instance custom data");
    }
    // CULL_BACK keeps the front-facing side only.
    if s[2].hit != front_from_plus_z || s[3].hit == front_from_plus_z {
        return fail("CULL_BACK_FACING on a plain instance");
    }
    // Double-sided: CULL_BACK no longer culls either side.
    if !(s[4].hit && s[5].hit) {
        return fail("TRIANGLE_FACING_CULL_DISABLE");
    }
    // Flipped: the front side changes, and CULL_BACK follows it.
    if !s[6].hit || s[6].front == front_from_plus_z || s[7].hit != s[6].front {
        return fail("TRIANGLE_FLIP_FACING");
    }
    // Mirrored then flipped: the flag inverts whatever the mirror gives.
    if !(s[8].hit && s[9].hit) || s[8].front == s[9].front {
        return fail("TRIANGLE_FLIP_FACING on a mirrored instance");
    }
    // Candidate loop: the alpha test accepts one point and refuses the other.
    if !(s[10].hit && s[10].candidates == 1) || s[11].hit || s[11].candidates != 1 {
        return fail("candidate loop of a non-opaque BLAS");
    }
    // Forced opaque: no candidate, the refused point is hit.
    if !s[12].hit || s[12].candidates != 0 {
        return fail("FORCE_OPAQUE");
    }
    // Forced non-opaque: an opaque BLAS goes through the candidate loop.
    if s[13].hit || s[13].candidates != 1 || !s[14].hit {
        return fail("FORCE_NO_OPAQUE");
    }

    // Front faces only, where no cull flag sorts them (a double-sided
    // instance): the candidate is seen from both sides and kept from one.
    if s[15].hit != front_from_plus_z || s[16].hit == front_from_plus_z || s[15].candidates != 1 || s[16].candidates != 1 {
        return fail("front-facing candidates only, on a double-sided instance");
    }
    if s[15..17].iter().any(|r| r.hit && !r.front) {
        return fail("a candidate kept for its front is not front-facing");
    }
    // A stretch of the ray's line: the face that stands in it is met, at
    // its distance from the ray's start, and none that stands before it or
    // past it.
    if !s[17].hit || !(4999..=5001).contains(&s[17].at) || s[18].hit || s[19].hit {
        return fail("a ray over a stretch of its line");
    }
    // Back to back: each side of the pair keeps the face turned to it,
    // whichever of the two the traversal offers first (the second is no
    // candidate once the first is kept: it is no nearer).
    let (plus, minus) = if front_from_plus_z { (100, 101) } else { (101, 100) };
    let kept = |r: &Seen, custom: u32| r.hit && r.front && (1..=2).contains(&r.candidates) && r.custom == custom;
    if !kept(&p[0], plus) || !kept(&p[1], minus) {
        return Err(format!("{name}: two faces back to back, front-facing candidates only; seen {p:#?}"));
    }

    // Both opacity overrides at once: refused when the TLAS is built.
    let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
    drop(scene(
        &device,
        &queue,
        &[(false, false, F::FORCE_OPAQUE | F::FORCE_NO_OPAQUE)],
        STEP,
    ));
    if pollster::block_on(scope.pop()).is_none() {
        return Err(format!("{name}: FORCE_OPAQUE | FORCE_NO_OPAQUE was not refused"));
    }

    Ok(format!(
        "{name}: ok; seen from +z the counter-clockwise triangle is {}, a mirrored instance {}",
        if front_from_plus_z { "front-facing" } else { "back-facing" },
        if s[8].front == front_from_plus_z {
            "keeps that facing (decided in object space)"
        } else {
            "inverts it"
        }
    ))
}

#[test]
#[ignore]
fn rt_flags_on_every_backend() {
    let _gpu = crate::test_gpu::lock();
    let mut failures = Vec::new();
    for backend in [wgpu::Backends::VULKAN, wgpu::Backends::DX12, wgpu::Backends::METAL] {
        match check(backend) {
            Ok(report) => eprintln!("rt flags, {backend:?}: {report}"),
            Err(failure) => failures.push(failure),
        }
    }
    assert!(failures.is_empty(), "{failures:#?}");
}

/// How far along x the updated level's triangle is moved.
const MOVED: f32 = 10.0;

/// A bottom level made to be updated in place, as a skeleton's is
/// (rt_levels.rs `blas_update`), built three times from the same geometry
/// with its triangle moved in between: the second and third builds are
/// updates (wgpu-core `updates_in_place`), and each time a ray must meet
/// the triangle where it now is and none where it was. `Err` names the
/// first check that failed.
fn check_update(backend: wgpu::Backends) -> Result<String, String> {
    let (device, queue, name) = match device(backend) {
        Ok(d) => d,
        Err(why) => return Ok(format!("skipped: {why}")),
    };
    let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
    let triangle = |x: f32| -> [[f32; 3]; 3] { [[x - 1.0, -1.0, 0.0], [x + 1.0, -1.0, 0.0], [x, 1.0, 0.0]] };
    let vertices = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some("rt update triangle"),
        contents: bytemuck::cast_slice(&triangle(0.0)),
        usage: wgpu::BufferUsages::BLAS_INPUT | wgpu::BufferUsages::COPY_DST,
    });
    let size = wgpu::BlasTriangleGeometrySizeDescriptor {
        vertex_format: wgpu::VertexFormat::Float32x3,
        vertex_count: 3,
        index_format: None,
        index_count: None,
        flags: wgpu::AccelerationStructureGeometryFlags::OPAQUE,
    };
    let (flags, update_mode) = crate::rt_levels::blas_update(wgpu::AccelerationStructureFlags::PREFER_FAST_BUILD, true);
    let blas = device.create_blas(
        &wgpu::CreateBlasDescriptor {
            label: Some("rt update level"),
            flags,
            update_mode,
        },
        wgpu::BlasGeometrySizeDescriptors::Triangles {
            descriptors: vec![size.clone()],
        },
    );
    let mut tlas = device.create_tlas(&wgpu::CreateTlasDescriptor {
        label: Some("rt update tlas"),
        max_instances: 1,
        flags: wgpu::AccelerationStructureFlags::PREFER_FAST_TRACE,
        update_mode: wgpu::AccelerationStructureUpdateMode::Build,
    });
    tlas[0] = Some(wgpu::TlasInstance::new(
        &blas,
        [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0],
        100,
        1,
    ));
    // a ray at the triangle's first place, and one where it is moved to
    let rays = [case(0, true, NONE, (0.0, -0.5), false), case(0, true, NONE, (MOVED, -0.5), false)];
    let mut seen = Vec::new();
    for x in [0.0, MOVED, 0.0] {
        queue.write_buffer(&vertices, 0, bytemuck::cast_slice(&triangle(x)));
        let entry = wgpu::BlasBuildEntry {
            blas: &blas,
            geometry: wgpu::BlasGeometries::TriangleGeometries(vec![wgpu::BlasTriangleGeometry {
                size: &size,
                vertex_buffer: &vertices,
                first_vertex: 0,
                vertex_stride: std::mem::size_of::<[f32; 3]>() as wgpu::BufferAddress,
                index_buffer: None,
                first_index: None,
                transform_buffer: None,
                transform_buffer_offset: None,
            }]),
        };
        let mut encoder = device.create_command_encoder(&Default::default());
        encoder.build_acceleration_structures([&entry], [&tlas]);
        queue.submit([encoder.finish()]);
        let s = trace(&device, &queue, &tlas, &rays);
        seen.push((s[0].hit, s[1].hit));
    }
    if let Some(e) = pollster::block_on(scope.pop()) {
        return Err(format!("{name}: validation error: {e}"));
    }
    // (met at its first place, at the place it moved to, at the first again)
    if seen != [(true, false), (false, true), (true, false)] {
        return Err(format!("{name}: an updated level does not follow its triangle; seen {seen:?}"));
    }
    Ok(format!("{name}: ok"))
}

#[test]
#[ignore]
fn rt_flags_a_level_is_updated_in_place_on_every_backend() {
    let _gpu = crate::test_gpu::lock();
    let mut failures = Vec::new();
    for backend in [wgpu::Backends::VULKAN, wgpu::Backends::DX12, wgpu::Backends::METAL] {
        match check_update(backend) {
            Ok(report) => eprintln!("rt update, {backend:?}: {report}"),
            Err(failure) => failures.push(failure),
        }
    }
    assert!(failures.is_empty(), "{failures:#?}");
}

/// What the test of `own_rounding` stands on, before the rule's own text
/// (`own_shader`): the scene as rt_common.wgsl reads one, here a single
/// record whose triangles are three corners each, in order, placed as they
/// are. The ray is traced as a curved pixel's is (rt_sun_ray.wgsl
/// `sun_ray`: every face a candidate, from either side), and a face is met
/// from behind by its smooth normal, as rt_common.wgsl `shadows_but` has it.
const OWN_SHADER: &str = r#"
enable wgpu_ray_query;

struct Ray {
    origin: vec4<f32>,
    // (w: how far the ray goes, m)
    dir: vec4<f32>,
}

struct CullFace {
    first_index: u32,
    base_vertex: i32,
}

@group(0) @binding(0) var tlas: acceleration_structure;
@group(0) @binding(1) var<storage, read> corners: array<vec4<f32>>;
@group(0) @binding(2) var<storage, read> normals: array<vec4<f32>>;
@group(0) @binding(3) var<storage, read> rays: array<Ray>;
// x: 1 where a face stopped the ray, y: the faces it went through as its
// own rounding
@group(0) @binding(4) var<storage, read_write> results: array<vec4<f32>>;

// (the rule as a launch has it: `AURORA_RT_AB`'s `own` not taken out)
const tex_clock: vec4<u32> = vec4<u32>(0u, 0u, 0u, 0u);

fn cull_face(record: u32) -> CullFace {
    return CullFace(0u, 0);
}
fn index_at(i: u32) -> u32 {
    return i;
}
fn vertex_pos(v: u32) -> vec3<f32> {
    return corners[v].xyz;
}
fn placed_matrix(record: u32, v: u32) -> mat4x4<f32> {
    return mat4x4<f32>(vec4<f32>(1.0, 0.0, 0.0, 0.0), vec4<f32>(0.0, 1.0, 0.0, 0.0), vec4<f32>(0.0, 0.0, 1.0, 0.0), vec4<f32>(0.0, 0.0, 0.0, 1.0));
}

@compute @workgroup_size(1)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    let ray = rays[id.x];
    let dir = ray.dir.xyz;
    var rq: ray_query;
    rayQueryInitialize(&rq, tlas, RayDesc(RAY_FLAG_TERMINATE_ON_FIRST_HIT | RAY_FLAG_FORCE_NO_OPAQUE, 0xffu, 0.0, ray.dir.w, ray.origin.xyz, dir));
    var own = 0.0;
    while (rayQueryProceed(&rq)) {
        let c = rayQueryGetCandidateIntersection(&rq);
        let v = c.primitive_index * 3u;
        let b = c.barycentrics;
        let n = normals[v].xyz * (1.0 - b.x - b.y) + normals[v + 1u].xyz * b.x + normals[v + 2u].xyz * b.y;
        if (dot(n, dir) > 0.0 && own_rounding(c.t, 0u, c.primitive_index)) {
            own += 1.0;
        } else {
            rayQueryConfirmIntersection(&rq);
        }
    }
    let stopped = rayQueryGetCommittedIntersection(&rq).kind != RAY_QUERY_INTERSECTION_NONE;
    results[id.x] = vec4<f32>(select(0.0, 1.0, stopped), own, 0.0, 0.0);
}
"#;

/// `OWN_SHADER` and the rule's own text: rt_common.wgsl's `OWN_REACH` and
/// `OWN_FACES`, `own_rounding` and `face_span`.
fn own_shader() -> String {
    let common = include_str!("shaders/rt_common.wgsl").replace("\r\n", "\n");
    let block = |from: &str, to: &str| {
        let start = common.find(from).expect("the block's first line");
        let end = start + common[start..].find(to).expect("the block's last line") + to.len();
        &common[start..end]
    };
    format!(
        "{OWN_SHADER}{}\n{}\n{}\n",
        block("const OWN_REACH: f32 = ", "const OWN_FACES: f32 = 2.0;"),
        block("fn own_rounding(", "\n}"),
        block("fn face_span(", "\n}")
    )
}

/// The traced shadows sort a curved pixel's own mesh by the rule the GPU
/// test below runs, and the rule keeps the reach the demo and the grid
/// report gave it (rt_common.wgsl `shadows`): 2 sides of the face met.
#[test]
fn a_curved_pixels_ray_passes_its_own_rounding_by_the_rule() {
    let common = include_str!("shaders/rt_common.wgsl").replace("\r\n", "\n");
    // (such a face goes by, kind 1, or under the sun's rule for the faces
    // the culling leaves out is a way out, which stops nothing by itself:
    // rt_shadows.rs `a_turned_faces_ray_passes_what_the_culling_leaves_out`)
    assert!(common.contains(
        "    if (curved) {\n        let left_out = cull_leaves_out(c.front_face);\n        if (s.back && own_rounding(c.t, h.record, h.primitive)) {\n            kind = select(3u, 1u, left_out || !facet_rule());\n"
    ));
    assert!(common.contains("    if (kind == 1u || masked_out(h.record, s.uv)) {\n        return false;\n    }\n"));
    let shader = own_shader();
    assert!(shader.contains("const OWN_REACH: f32 = 4.0;\nconst OWN_FACES: f32 = 2.0;"));
    assert!(shader.contains("    return t < OWN_FACES * face_span(record, primitive);\n}"));
    assert!(shader.contains("    return sqrt(max(dot(ab, ab), max(dot(ac, ac), dot(bc, bc))));\n}"));
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct OwnRay {
    origin: [f32; 4],
    dir: [f32; 4],
}

/// How far the test's rays go (m).
const OWN_RAY: f32 = 100.0;

/// A ray from `at` on a face whose own plane (`flat`) is turned from the
/// light at `to_light`, while the smooth shape it stands for (`smooth`)
/// still catches it: started `lift` off the face, as the traced passes'
/// rays are (rt_view.wgsl `ray_origin`).
fn own_ray(at: glam::Vec3, flat: glam::Vec3, smooth: glam::Vec3, to_light: glam::Vec3, lift: f32) -> OwnRay {
    assert!(flat.dot(to_light) < 0.0 && smooth.dot(to_light) > 0.0, "not a curved pixel");
    OwnRay {
        origin: (at + flat * lift).extend(0.0).to_array(),
        dir: to_light.extend(OWN_RAY).to_array(),
    }
}

/// Triangles of three corners each, every corner with the normal of the
/// smooth shape the triangles stand for.
#[derive(Default)]
struct Soup {
    corners: Vec<[f32; 4]>,
    normals: Vec<[f32; 4]>,
}

impl Soup {
    fn quad(&mut self, corners: [glam::Vec3; 4], normals: [glam::Vec3; 4]) {
        for i in [0, 1, 2, 0, 2, 3] {
            self.corners.push(corners[i].extend(1.0).to_array());
            self.normals.push(normals[i].extend(0.0).to_array());
        }
    }
}

/// The rows of a column, each as high as a face is wide.
const COLUMN_ROWS: i32 = 7;

/// A round column about z of `sides` flat faces, `radius` to their edges,
/// in square rows, with the normals of the round shape; and how wide a face
/// is.
fn column(sides: u32, radius: f32) -> (Soup, f32) {
    let step = std::f32::consts::TAU / sides as f32;
    let width = 2.0 * radius * (step * 0.5).sin();
    let mut soup = Soup::default();
    for side in 0..sides {
        let (a0, a1) = (side as f32 * step, (side + 1) as f32 * step);
        let (n0, n1) = (glam::vec3(a0.cos(), a0.sin(), 0.0), glam::vec3(a1.cos(), a1.sin(), 0.0));
        for row in 0..COLUMN_ROWS {
            let (z0, z1) = (
                (row as f32 - COLUMN_ROWS as f32 * 0.5) * width,
                (row as f32 + 1.0 - COLUMN_ROWS as f32 * 0.5) * width,
            );
            let at = |n: glam::Vec3, z: f32| n * radius + glam::Vec3::Z * z;
            soup.quad([at(n0, z0), at(n1, z0), at(n1, z1), at(n0, z1)], [n0, n1, n1, n0]);
        }
    }
    (soup, width)
}

/// The rays of the pixels of a column's first face past its terminator:
/// the face's own plane turned from the light by `turned` of the half
/// angle between two faces (past that the smooth normals are dark too),
/// the pixel `across` of the way from the lit edge to where its smooth
/// normal turns away, and the light `tilt` (rad) along the column.
fn column_rays(sides: u32, radius: f32, width: f32) -> Vec<OwnRay> {
    let step = std::f32::consts::TAU / sides as f32;
    let (n0, n1) = (glam::Vec3::X, glam::vec3(step.cos(), step.sin(), 0.0));
    let flat = (n0 + n1).normalize();
    let mut rays = Vec::new();
    for turned in [0.2, 0.5, 0.9] {
        let alpha = turned * step * 0.5;
        let to = step * 0.5 - (std::f32::consts::FRAC_PI_2 + alpha);
        let lit = (step * 0.5 - alpha).sin() / ((step * 0.5 - alpha).sin() + (step * 0.5 + alpha).sin());
        for across in [0.2, 0.5, 0.9] {
            let u = across * lit;
            for tilt in [0.0f32, 30.0, 60.0] {
                let tilt = tilt.to_radians();
                let to_light = glam::vec3(to.cos() * tilt.cos(), to.sin() * tilt.cos(), tilt.sin());
                let at = (n0 * radius).lerp(n1 * radius, u) + glam::Vec3::Z * (0.37 * width);
                rays.push(own_ray(at, flat, n0.lerp(n1, u), to_light, 1e-4 * width));
            }
        }
    }
    rays
}

/// The wall of a crease and the lit side of the body it belongs to: two
/// sheets of squares `side` wide, the wall facing down with normals that
/// lean out to the light as a skin's do, the lit side `spans` longest
/// sides of a triangle further along the ray; and the ray of a pixel of
/// the wall.
fn fold(side: f32, spans: f32) -> (Soup, OwnRay) {
    let to_light = glam::vec3(0.2, 0.1, 1.0).normalize();
    let lean = glam::vec3(1.0, 0.0, -0.1).normalize();
    let lift = 1e-4 * side;
    let apart = spans * side * std::f32::consts::SQRT_2 * to_light.z - lift;
    let mut soup = Soup::default();
    for (z, normal) in [(0.0, lean), (apart, glam::Vec3::Z)] {
        for x in -8..8 {
            for y in -8..8 {
                let at = |x: i32, y: i32| glam::vec3(x as f32 * side, y as f32 * side, z);
                soup.quad([at(x, y), at(x + 1, y), at(x + 1, y + 1), at(x, y + 1)], [normal; 4]);
            }
        }
    }
    let pixel = glam::vec3(0.37 * side, 0.21 * side, 0.0);
    (soup, own_ray(pixel, glam::Vec3::NEG_Z, lean, to_light, lift))
}

/// Traces `rays` through `soup` with the rule's shader: for each, whether a
/// face stopped it and how many it went through as its own rounding.
fn own_trace(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    pipeline: &wgpu::ComputePipeline,
    soup: &Soup,
    rays: &[OwnRay],
) -> Vec<(bool, u32)> {
    let buffer = |label, contents: &[u8], usage| {
        device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some(label),
            contents,
            usage,
        })
    };
    let corners = buffer(
        "rt own corners",
        bytemuck::cast_slice(&soup.corners),
        wgpu::BufferUsages::BLAS_INPUT | wgpu::BufferUsages::STORAGE,
    );
    let normals = buffer("rt own normals", bytemuck::cast_slice(&soup.normals), wgpu::BufferUsages::STORAGE);
    let input = buffer("rt own rays", bytemuck::cast_slice(rays), wgpu::BufferUsages::STORAGE);
    let size = wgpu::BlasTriangleGeometrySizeDescriptor {
        vertex_format: wgpu::VertexFormat::Float32x3,
        vertex_count: soup.corners.len() as u32,
        index_format: None,
        index_count: None,
        flags: wgpu::AccelerationStructureGeometryFlags::empty(),
    };
    let blas = device.create_blas(
        &wgpu::CreateBlasDescriptor {
            label: Some("rt own level"),
            flags: wgpu::AccelerationStructureFlags::PREFER_FAST_TRACE,
            update_mode: wgpu::AccelerationStructureUpdateMode::Build,
        },
        wgpu::BlasGeometrySizeDescriptors::Triangles {
            descriptors: vec![size.clone()],
        },
    );
    let mut tlas = device.create_tlas(&wgpu::CreateTlasDescriptor {
        label: Some("rt own tlas"),
        max_instances: 1,
        flags: wgpu::AccelerationStructureFlags::PREFER_FAST_TRACE,
        update_mode: wgpu::AccelerationStructureUpdateMode::Build,
    });
    tlas[0] = Some(wgpu::TlasInstance::new(
        &blas,
        [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0],
        0,
        0xff,
    ));
    let entry = wgpu::BlasBuildEntry {
        blas: &blas,
        geometry: wgpu::BlasGeometries::TriangleGeometries(vec![wgpu::BlasTriangleGeometry {
            size: &size,
            vertex_buffer: &corners,
            first_vertex: 0,
            vertex_stride: std::mem::size_of::<[f32; 4]>() as wgpu::BufferAddress,
            index_buffer: None,
            first_index: None,
            transform_buffer: None,
            transform_buffer_offset: None,
        }]),
    };
    let bytes = (rays.len() * 16) as u64;
    let output = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("rt own results"),
        size: bytes,
        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
        mapped_at_creation: false,
    });
    let read = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("rt own read"),
        size: crate::readback::readback_size(bytes),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut encoder = device.create_command_encoder(&Default::default());
    encoder.build_acceleration_structures([&entry], [&tlas]);
    queue.submit([encoder.finish()]);
    let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("rt own bind"),
        layout: &pipeline.get_bind_group_layout(0),
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::AccelerationStructure(&tlas),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: corners.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 2,
                resource: normals.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 3,
                resource: input.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 4,
                resource: output.as_entire_binding(),
            },
        ],
    });
    let mut encoder = device.create_command_encoder(&Default::default());
    {
        let mut pass = encoder.begin_compute_pass(&Default::default());
        pass.set_pipeline(pipeline);
        pass.set_bind_group(0, &bind, &[]);
        pass.dispatch_workgroups(rays.len() as u32, 1, 1);
    }
    encoder.copy_buffer_to_buffer(&output, 0, &read, 0, bytes);
    queue.submit([encoder.finish()]);
    read.slice(..bytes).map_async(wgpu::MapMode::Read, |r| r.expect("map"));
    device.poll(wgpu::PollType::wait_indefinitely()).expect("poll");
    let data = read.slice(..bytes).get_mapped_range().expect("mapped");
    bytemuck::cast_slice::<u8, [f32; 4]>(&data)
        .iter()
        .map(|r| (r[0] > 0.5, r[1] as u32))
        .collect()
}

/// The rule for a curved pixel's own mesh on one backend (rt_common.wgsl
/// `own_rounding`); `Err` names the first check that failed.
///
/// A rounding's terminator stays lit: on round columns of 6 to 48 faces,
/// from a finger's width to a megaprim's, the rays of the faces just past
/// the terminator go through their own mesh and nothing stops them. And a
/// ray that crosses the mesh itself is stopped: the pale shapes in the
/// small of an avatar's back (2026-12-07, grid report) were the walls of a
/// crease, lit through the body because the far side's normals catch the
/// sun too. A part thinner than its own triangles keeps the light.
fn check_own(backend: wgpu::Backends) -> Result<String, String> {
    use crate::pipeline_cache::CachedPipelines;
    let (device, queue, name) = match device(backend) {
        Ok(d) => d,
        Err(why) => return Ok(format!("skipped: {why}")),
    };
    let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("rt own shader"),
        source: wgpu::ShaderSource::Wgsl(own_shader().into()),
    });
    let pipeline = device.create_compute_pipeline_cached(&wgpu::ComputePipelineDescriptor {
        label: Some("rt own pipeline"),
        layout: None,
        module: &module,
        entry_point: Some("main"),
        compilation_options: Default::default(),
        cache: None,
    });
    let checked = || -> Result<usize, String> {
        let mut traced = 0;
        for sides in [6, 8, 12, 24, 48] {
            for radius in [0.05, 0.5, 4.0] {
                let (soup, width) = column(sides, radius);
                let rays = column_rays(sides, radius, width);
                let came = own_trace(&device, &queue, &pipeline, &soup, &rays);
                traced += rays.len();
                if let Some(n) = came.iter().position(|&(stopped, own)| stopped || own == 0) {
                    return Err(format!(
                        "{name}: a column of {sides} faces, {radius} m: ray {n} of its terminator came to {:?} (stopped, faces passed as its own)",
                        came[n]
                    ));
                }
            }
        }
        for side in [0.005, 0.02, 0.05] {
            for (spans, stops) in [(0.5, false), (2.5, true), (9.0, true)] {
                let (soup, ray) = fold(side, spans);
                let came = own_trace(&device, &queue, &pipeline, &soup, &[ray]);
                traced += 1;
                // (a ray that is stopped ends at the first face that stops
                // it, whichever it met before)
                if came[0].0 != stops || (!stops && came[0].1 == 0) {
                    return Err(format!(
                        "{name}: a fold of {side} m faces, its lit side {spans} sides away: the wall's ray came to {:?} (stopped, faces passed as its own)",
                        came[0]
                    ));
                }
            }
        }
        Ok(traced)
    }();
    // (a pass the device refused leaves its results empty: that first)
    if let Some(e) = pollster::block_on(scope.pop()) {
        return Err(format!("{name}: validation error: {e}"));
    }
    checked.map(|traced| format!("{name}: ok, {traced} rays"))
}

#[test]
#[ignore]
fn rt_flags_a_ray_passes_its_own_rounding_and_no_further_on_every_backend() {
    let _gpu = crate::test_gpu::lock();
    let mut failures = Vec::new();
    for backend in [wgpu::Backends::VULKAN, wgpu::Backends::DX12, wgpu::Backends::METAL] {
        match check_own(backend) {
            Ok(report) => eprintln!("rt own rounding, {backend:?}: {report}"),
            Err(failure) => failures.push(failure),
        }
    }
    assert!(failures.is_empty(), "{failures:#?}");
}

/// What the test of `late_lets_by` stands on, before the rule's own text
/// (`late_shader`): the still and the posed top levels, the posed one's
/// records, here two words an instance (how far its level stands from its
/// pose, then its body), and a shadow ray traced as the sun's and the
/// lamps' are through the posed level (rt_sun_ray.wgsl `sun_ray`,
/// rt_lights.wgsl `lamp_trace`): stopped by the first face that stops it,
/// an opaque one without being a candidate; where the old pose of a late
/// level stopped it near its start, the pixel's own body is looked for
/// under where the ray starts, and for a pixel of the body that stopped
/// the ray the level is traced again with every face a candidate.
const LATE_SHADER: &str = r#"
enable wgpu_ray_query;

struct Ray {
    origin: vec4<f32>,
    // (w: how far the ray goes, m)
    dir: vec4<f32>,
}

@group(0) @binding(0) var posed_tlas: acceleration_structure;
@group(0) @binding(1) var scene_tlas: acceleration_structure;
@group(0) @binding(2) var<storage, read> posed_records: array<u32>;
@group(0) @binding(3) var<storage, read> rays: array<Ray>;
// x: 1 where a face stopped the ray, y: how far along it (mm), z: 1 where
// the level was traced again, plus 2 where the pixel's body was looked
// for, w: the instance that stopped it
@group(0) @binding(4) var<storage, read_write> results: array<vec4<u32>>;

fn caster_body(custom: u32) -> u32 {
    return posed_records[custom - 1u];
}

// The flags of a level's faces (rt_common.wgsl `FLAG_ALPHA_MASK`): after
// the `LEVELS` pairs of words of the posed level.
const LEVELS: u32 = 4u;
const FLAG_ALPHA_MASK: u32 = 2u;
const FLAG_ALPHA_BLEND: u32 = 4u;
fn flags_of(custom: u32) -> u32 {
    return posed_records[LEVELS * 2u + (custom - 2u) / 2u];
}

// How far off its surface a ray starts (rt_view.wgsl `ray_lift`).
fn ray_lift(dist: f32) -> f32 {
    return 0.005;
}

// A rule put to the candidates alone, as the layers lying on the pixel's
// surface are to the sun's ray (rt_view.wgsl `lies_on`): a face nearer
// than this lets the ray by (m).
const LYING: f32 = 0.02;

fn meets(c: RayIntersection) -> bool {
    if (c.kind != RAY_QUERY_INTERSECTION_TRIANGLE) {
        return false;
    }
    if (late_passes(c.instance_custom_data, c.t)) {
        return false;
    }
    // (an opaque face of the level traced again: as the first time)
    if (late_stops(flags_of(c.instance_custom_data), false)) {
        return true;
    }
    return c.t >= LYING;
}

@compute @workgroup_size(1)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    let origin = rays[id.x].origin.xyz;
    let dir = rays[id.x].dir.xyz;
    let reach = rays[id.x].dir.w;
    // (the pixel's own face is turned to the light)
    let n = dir;
    let dist = 0.0;
    let flags = RAY_FLAG_TERMINATE_ON_FIRST_HIT;
    var rq: ray_query;
    rayQueryInitialize(&rq, posed_tlas, RayDesc(flags, 0xffu, 0.0, reach, origin, dir));
    while (rayQueryProceed(&rq)) {
        if (meets(rayQueryGetCandidateIntersection(&rq))) {
            rayQueryConfirmIntersection(&rq);
        }
    }
    var worn = rayQueryGetCommittedIntersection(&rq);
    var did = 0u;
    if (worn.kind != RAY_QUERY_INTERSECTION_NONE && late_lets_by(worn.instance_custom_data, worn.t)) {
        let body = caster_body(worn.instance_custom_data);
        did = 2u;
        rayQueryInitialize(&rq, posed_tlas, RayDesc(RAY_FLAG_FORCE_OPAQUE, 0xFFu, 0.0, LATE_UNDER, origin, -n));
        while (rayQueryProceed(&rq)) {
        }
        let under = rayQueryGetCommittedIntersection(&rq);
        var own = body != 0u && under.kind != RAY_QUERY_INTERSECTION_NONE && caster_body(under.instance_custom_data) == body;
        if (own) {
            rayQueryInitialize(&rq, scene_tlas, RayDesc(RAY_FLAG_TERMINATE_ON_FIRST_HIT | RAY_FLAG_FORCE_OPAQUE, 0xFFu, 0.0, under.t + ray_lift(dist), origin, -n));
            while (rayQueryProceed(&rq)) {
            }
            own = rayQueryGetCommittedIntersection(&rq).kind == RAY_QUERY_INTERSECTION_NONE;
        }
        if (own) {
            did = 3u;
            late_own = body;
            rayQueryInitialize(&rq, posed_tlas, RayDesc(flags | RAY_FLAG_FORCE_NO_OPAQUE, 0xffu, 0.0, reach, origin, dir));
            while (rayQueryProceed(&rq)) {
                if (meets(rayQueryGetCandidateIntersection(&rq))) {
                    rayQueryConfirmIntersection(&rq);
                }
            }
            late_own = 0u;
            worn = rayQueryGetCommittedIntersection(&rq);
        }
    }
    var out = vec4<u32>(0u, 0u, did, 0u);
    if (worn.kind != RAY_QUERY_INTERSECTION_NONE) {
        out = vec4<u32>(1u, u32(worn.t * 1000.0 + 0.5), did, worn.instance_custom_data);
    }
    results[id.x] = out;
}
"#;

/// `LATE_SHADER` and the rule's own text, from rt_common.wgsl:
/// `caster_late`, `LATE_REACH` and `LATE_MARGIN`, `LATE_UNDER`,
/// `late_lets_by`, `late_own`, `late_passes` and `late_stops`.
fn late_shader() -> String {
    let common = include_str!("shaders/rt_common.wgsl").replace("\r\n", "\n");
    fn block<'a>(text: &'a str, from: &str, to: &str) -> &'a str {
        let start = text.find(from).expect("the block's first line");
        let end = start + text[start..].find(to).expect("the block's last line") + to.len();
        &text[start..end]
    }
    [
        LATE_SHADER,
        block(&common, "fn caster_late(", "\n}"),
        block(&common, "const LATE_REACH: f32 = ", "const LATE_MARGIN: f32 = 0.02;"),
        block(&common, "const LATE_UNDER: f32 = ", ";"),
        block(&common, "fn late_lets_by(", "\n}"),
        block(&common, "var<private> late_own: u32;", ";"),
        block(&common, "fn late_passes(", "\n}"),
        block(&common, "fn late_stops(", "\n}"),
    ]
    .join("\n")
}

/// How far the levels of the test's late avatar stand from its pose (m):
/// a dancer left waiting a few frames. The rule lets its faces by as far
/// as 0.02 + 2 x 0.05 = 0.12 m from a ray's start.
const LATE_BY: f32 = 0.05;

/// One level of the test's scene: its faces (column, height over the
/// rays' start in m, turned from the ray?), whether they are opaque, how
/// far it stands from its pose (m), and the body it is part of.
struct LateLevel {
    faces: &'static [(u32, f32, bool)],
    opaque: bool,
    late: f32,
    body: u32,
}

/// The columns of the test's scene, a ray up each.
const LATE_COLUMNS: u32 = 18;

/// The body of the test's late avatar, and another avatar's.
const LATE_BODY: u32 = 7;
const OTHER_BODY: u32 = 9;

/// The test's posed level: each ray has a column of its own, `STEP` apart
/// along x, starts at z = 0 and goes up. The late avatar is three levels
/// of one body: its old pose, opaque (what it wears) or not (its skin),
/// and a part of it in its pose, which is what a pixel of that avatar has
/// under it, a millimetre under where its rays start (columns 0 to 8) or
/// the far side of the old pose the skin went into, 30 cm under (12).
///
/// - 0, 1: the old pose alone, 3 cm over the skin, opaque or not.
/// - 2, 7: the old pose 3 cm over the skin and another part of it 50 cm
///   off (the arm before the chest), opaque or not.
/// - 3: another avatar's level in its pose, 3 cm off.
/// - 4, 5: the old pose 10 cm and 14 cm off, either side of the reach.
/// - 6: the old pose 3 cm off, and another avatar in its pose 30 cm off.
/// - 8: the old pose 3 cm off, its face turned from the ray (a ray that
///   starts under the old skin).
/// - 9, 10: the old pose 3 cm over a floor (`LATE_STILL`), opaque or not.
/// - 11: the old pose 3 cm over nothing that is traced (the ground).
/// - 12: the old pose 3 cm off, the pixel's skin gone into it.
/// - 13: the old pose 3 cm over another avatar's skin.
/// - 14: the old pose 3 cm over a floor, the late avatar under that floor.
/// - 15: a floor and nothing over it.
/// - 16: the old pose 3 cm over a floor whose ray starts 4 mm over it, a
///   sole of the old pose in between.
/// - 17: the old pose 1 cm over the skin, and another avatar's opaque
///   face 18 mm over it, which the candidates' own rule (`LYING`) would
///   let by.
const LATE_SCENE: [LateLevel; 4] = [
    LateLevel {
        faces: &[
            (0, 0.03, false),
            (2, 0.03, false),
            (2, 0.5, false),
            (4, 0.10, false),
            (5, 0.14, false),
            (6, 0.03, false),
            (8, 0.03, true),
            (9, 0.03, false),
            (11, 0.03, false),
            (12, 0.03, false),
            (12, -0.3, false),
            (13, 0.03, false),
            (14, 0.03, false),
            (16, 0.03, false),
            (16, -0.002, false),
            (17, 0.01, false),
        ],
        opaque: true,
        late: LATE_BY,
        body: LATE_BODY,
    },
    LateLevel {
        faces: &[(1, 0.03, false), (7, 0.03, false), (7, 0.5, false), (10, 0.03, false)],
        opaque: false,
        late: LATE_BY,
        body: LATE_BODY,
    },
    LateLevel {
        faces: &[
            (0, -0.001, false),
            (1, -0.001, false),
            (2, -0.001, false),
            (3, -0.001, false),
            (4, -0.001, false),
            (5, -0.001, false),
            (6, -0.001, false),
            (7, -0.001, false),
            (8, -0.001, false),
            (14, -0.2, false),
            (17, -0.001, false),
        ],
        opaque: true,
        late: 0.0,
        body: LATE_BODY,
    },
    LateLevel {
        faces: &[(3, 0.03, false), (6, 0.3, false), (13, -0.001, false), (17, 0.018, false)],
        opaque: true,
        late: 0.0,
        body: OTHER_BODY,
    },
];

/// The test's still level: a floor a millimetre under where the rays of
/// columns 9, 10, 14 and 15 start, and 4 mm under column 16's.
const LATE_STILL: LateLevel = LateLevel {
    faces: &[
        (9, -0.001, false),
        (10, -0.001, false),
        (14, -0.001, false),
        (15, -0.001, false),
        (16, -0.004, false),
    ],
    opaque: true,
    late: 0.0,
    body: 0,
};

/// The posed records' place of level `n`'s instance, as the top level's
/// instances carry it (rt_common.wgsl `caster_late`: two words before).
fn late_custom(n: usize) -> u32 {
    2 * n as u32 + 2
}

/// What a ray of the test came to.
#[derive(Clone, Copy, Debug, PartialEq)]
struct LateSeen {
    stopped: bool,
    /// How far along the ray (mm), and by which instance of the posed level.
    at: u32,
    by: u32,
    /// The pixel's own body was looked for, and the posed level traced
    /// again.
    asked: bool,
    again: bool,
}

/// Traces one ray up each column of `LATE_SCENE`, its levels as late as
/// `told` says of each (`None`: as the scene has them).
fn late_trace(device: &wgpu::Device, queue: &wgpu::Queue, told: Option<f32>) -> Vec<LateSeen> {
    use crate::pipeline_cache::CachedPipelines;
    let mut corners: Vec<[f32; 4]> = Vec::new();
    let mut spans = Vec::new();
    for level in LATE_SCENE.iter().chain([&LATE_STILL]) {
        let first = corners.len() as u32;
        for &(column, z, turned) in level.faces {
            let x = column as f32 * STEP;
            let at = |dx: f32, dy: f32| [x + dx, dy, z, 1.0];
            let mut quad = [
                at(-1.0, -1.0),
                at(1.0, -1.0),
                at(1.0, 1.0),
                at(-1.0, -1.0),
                at(1.0, 1.0),
                at(-1.0, 1.0),
            ];
            if turned {
                quad.swap(1, 2);
                quad.swap(4, 5);
            }
            corners.extend(quad);
        }
        spans.push((first, corners.len() as u32 - first, level.opaque));
    }
    let vertices = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some("rt late corners"),
        contents: bytemuck::cast_slice(&corners),
        usage: wgpu::BufferUsages::BLAS_INPUT,
    });
    let sizes: Vec<_> = spans
        .iter()
        .map(|&(_, count, opaque)| wgpu::BlasTriangleGeometrySizeDescriptor {
            vertex_format: wgpu::VertexFormat::Float32x3,
            vertex_count: count,
            index_format: None,
            index_count: None,
            flags: if opaque {
                wgpu::AccelerationStructureGeometryFlags::OPAQUE
            } else {
                wgpu::AccelerationStructureGeometryFlags::empty()
            },
        })
        .collect();
    let levels: Vec<_> = sizes
        .iter()
        .map(|size| {
            device.create_blas(
                &wgpu::CreateBlasDescriptor {
                    label: Some("rt late level"),
                    flags: wgpu::AccelerationStructureFlags::PREFER_FAST_BUILD,
                    update_mode: wgpu::AccelerationStructureUpdateMode::Build,
                },
                wgpu::BlasGeometrySizeDescriptors::Triangles {
                    descriptors: vec![size.clone()],
                },
            )
        })
        .collect();
    let top = |label, instances: u32| {
        device.create_tlas(&wgpu::CreateTlasDescriptor {
            label: Some(label),
            max_instances: instances,
            flags: wgpu::AccelerationStructureFlags::PREFER_FAST_TRACE,
            update_mode: wgpu::AccelerationStructureUpdateMode::Build,
        })
    };
    let placed = [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0];
    let (posed_levels, still_level) = levels.split_at(LATE_SCENE.len());
    let mut posed = top("rt late posed", posed_levels.len() as u32);
    // (either side of a posed face stops a ray, as in the viewer:
    // rt_shadows.rs `Poser::build`)
    for (n, level) in posed_levels.iter().enumerate() {
        posed[n] = Some(
            wgpu::TlasInstance::new(level, placed, late_custom(n), 0xff).with_flags(wgpu::TlasInstanceFlags::TRIANGLE_FACING_CULL_DISABLE),
        );
    }
    let mut still = top("rt late still", 1);
    still[0] = Some(wgpu::TlasInstance::new(&still_level[0], placed, 0, 0xff));
    let entries: Vec<_> = levels
        .iter()
        .zip(&sizes)
        .zip(&spans)
        .map(|((blas, size), &(first, _, _))| wgpu::BlasBuildEntry {
            blas,
            geometry: wgpu::BlasGeometries::TriangleGeometries(vec![wgpu::BlasTriangleGeometry {
                size,
                vertex_buffer: &vertices,
                first_vertex: first,
                vertex_stride: std::mem::size_of::<[f32; 4]>() as wgpu::BufferAddress,
                index_buffer: None,
                first_index: None,
                transform_buffer: None,
                transform_buffer_offset: None,
            }]),
        })
        .collect();
    let mut encoder = device.create_command_encoder(&Default::default());
    encoder.build_acceleration_structures(&entries, [&posed, &still]);
    queue.submit([encoder.finish()]);

    // (a pair of words a level, then the flags of each: `LATE_SHADER`'s
    // `flags_of`; 2 is rt_common.wgsl `FLAG_ALPHA_MASK`)
    let words: Vec<u32> = LATE_SCENE
        .iter()
        .flat_map(|level| [told.unwrap_or(level.late).to_bits(), level.body])
        .chain(LATE_SCENE.iter().map(|level| if level.opaque { 0 } else { 2 }))
        .collect();
    let records = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some("rt late records"),
        contents: bytemuck::cast_slice(&words),
        usage: wgpu::BufferUsages::STORAGE,
    });
    let rays: Vec<OwnRay> = (0..LATE_COLUMNS)
        .map(|column| OwnRay {
            origin: [column as f32 * STEP, 0.0, 0.0, 0.0],
            dir: [0.0, 0.0, 1.0, 10.0],
        })
        .collect();
    let input = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some("rt late rays"),
        contents: bytemuck::cast_slice(&rays),
        usage: wgpu::BufferUsages::STORAGE,
    });
    let bytes = (rays.len() * 16) as u64;
    let output = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("rt late results"),
        size: bytes,
        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
        mapped_at_creation: false,
    });
    let read = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("rt late read"),
        size: crate::readback::readback_size(bytes),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("rt late shader"),
        source: wgpu::ShaderSource::Wgsl(late_shader().into()),
    });
    let pipeline = device.create_compute_pipeline_cached(&wgpu::ComputePipelineDescriptor {
        label: Some("rt late pipeline"),
        layout: None,
        module: &module,
        entry_point: Some("main"),
        compilation_options: Default::default(),
        cache: None,
    });
    let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("rt late bind"),
        layout: &pipeline.get_bind_group_layout(0),
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::AccelerationStructure(&posed),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::AccelerationStructure(&still),
            },
            wgpu::BindGroupEntry {
                binding: 2,
                resource: records.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 3,
                resource: input.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 4,
                resource: output.as_entire_binding(),
            },
        ],
    });
    let mut encoder = device.create_command_encoder(&Default::default());
    {
        let mut pass = encoder.begin_compute_pass(&Default::default());
        pass.set_pipeline(&pipeline);
        pass.set_bind_group(0, &bind, &[]);
        pass.dispatch_workgroups(rays.len() as u32, 1, 1);
    }
    encoder.copy_buffer_to_buffer(&output, 0, &read, 0, bytes);
    queue.submit([encoder.finish()]);
    read.slice(..bytes).map_async(wgpu::MapMode::Read, |r| r.expect("map"));
    device.poll(wgpu::PollType::wait_indefinitely()).expect("poll");
    let data = read.slice(..bytes).get_mapped_range().expect("mapped");
    bytemuck::cast_slice::<u8, [u32; 4]>(&data)
        .iter()
        .map(|r| LateSeen {
            stopped: r[0] == 1,
            at: r[1],
            by: r[3],
            asked: r[2] & 2 != 0,
            again: r[2] & 1 != 0,
        })
        .collect()
}

/// The rule for the old pose of an avatar left waiting on one backend
/// (rt_common.wgsl `late_lets_by`, `late_passes`); `Err` names the first
/// check that failed.
///
/// The skin of such an avatar is drawn in its pose of now and traced in
/// the one of frames ago, which stands through it: a shadow ray from that
/// avatar's skin goes by the faces of its old pose near its start, opaque
/// or not, from either side, and is stopped as ever by a part of the old
/// pose further off, by what stands past the reach, and by any level in
/// its pose. A ray from a floor, from the ground, from another avatar is
/// stopped by the old pose as by any other: its shadow there is a moment
/// late and nothing else. With no level said to be late (`AURORA_RT_AB`'s
/// `late` taken out), the old pose stops the ray at the skin: the dark
/// patches of the grid report (2026-12-31, a club under lamps).
fn check_late(backend: wgpu::Backends) -> Result<String, String> {
    let (device, queue, name) = match device(backend) {
        Ok(d) => d,
        Err(why) => return Ok(format!("skipped: {why}")),
    };
    let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
    let with = late_trace(&device, &queue, None);
    let without = late_trace(&device, &queue, Some(0.0));
    if let Some(e) = pollster::block_on(scope.pop()) {
        return Err(format!("{name}: validation error: {e}"));
    }
    let (late, late_masked, other) = (late_custom(0), late_custom(1), late_custom(3));
    // (stopped, how far in mm, by which instance)
    let met = |seen: &[LateSeen]| seen.iter().map(|s| (s.stopped, s.at, s.by)).collect::<Vec<_>>();
    let by = (false, 0, 0);
    let wanted = [
        by,                       // 0: the old pose alone, opaque
        by,                       // 1: and not opaque
        (true, 500, late),        // 2: another part of the old pose, far
        (true, 30, other),        // 3: a level in its pose
        by,                       // 4: within the reach
        (true, 140, late),        // 5: past it
        (true, 300, other),       // 6: an avatar in its pose behind
        (true, 500, late_masked), // 7: as 2, not opaque
        by,                       // 8: met from behind
        (true, 30, late),         // 9: as 0, from a floor
        (true, 30, late_masked),  // 10: as 1, from a floor
        (true, 30, late),         // 11: from the ground, which is not traced
        by,                       // 12: the skin gone into the old pose
        (true, 30, late),         // 13: from another avatar's skin
        (true, 30, late),         // 14: from a floor over the late avatar
        by,                       // 15: a floor, nothing over it
        (true, 30, late),         // 16: from a floor, a sole of the old pose under the ray's start
        (true, 18, other),        // 17: another avatar's opaque face, near
    ];
    if met(&with) != wanted {
        return Err(format!(
            "{name}: the old pose of a late level: rays came to {:?}, for {wanted:?}",
            met(&with)
        ));
    }
    // The pixel's body is looked for only where the old pose stopped the
    // ray near its start (2, 6, 7, 17: as the traversal went), and the posed
    // level traced again only for a pixel of that body.
    let asked: Vec<bool> = with.iter().map(|s| s.asked).collect();
    let again: Vec<bool> = with.iter().map(|s| s.again).collect();
    let (t, f) = (true, false);
    let pays = |of: &[bool], sure: [(usize, bool); 14]| sure.iter().all(|&(column, wanted)| of[column] == wanted);
    if !pays(
        &asked,
        [
            (0, t),
            (1, t),
            (3, f),
            (4, t),
            (5, f),
            (8, t),
            (9, t),
            (10, t),
            (11, t),
            (12, t),
            (13, t),
            (14, t),
            (15, f),
            (16, t),
        ],
    ) || !pays(
        &again,
        [
            (0, t),
            (1, t),
            (3, f),
            (4, t),
            (5, f),
            (8, t),
            (9, f),
            (10, f),
            (11, f),
            (12, t),
            (13, f),
            (14, f),
            (15, f),
            (16, f),
        ],
    ) {
        return Err(format!("{name}: what the rays paid for: asked {asked:?}, again {again:?}"));
    }
    // With no level said to be late, the first face met stops every ray:
    // either of two that stand on its way (`RAY_FLAG_TERMINATE_ON_FIRST_HIT`
    // takes whichever the traversal comes to first).
    let before: [&[(bool, u32, u32)]; LATE_COLUMNS as usize] = [
        &[(true, 30, late)],
        &[(true, 30, late_masked)],
        &[(true, 30, late), (true, 500, late)],
        &[(true, 30, other)],
        &[(true, 100, late)],
        &[(true, 140, late)],
        &[(true, 30, late), (true, 300, other)],
        &[(true, 30, late_masked), (true, 500, late_masked)],
        &[(true, 30, late)],
        &[(true, 30, late)],
        &[(true, 30, late_masked)],
        &[(true, 30, late)],
        &[(true, 30, late)],
        &[(true, 30, late)],
        &[(true, 30, late)],
        &[by],
        &[(true, 30, late)],
        &[(true, 10, late), (true, 18, other)],
    ];
    let as_before = met(&without).iter().zip(before).all(|(seen, either)| either.contains(seen));
    if without.len() != before.len() || !as_before || without.iter().any(|s| s.asked || s.again) {
        return Err(format!("{name}: with no level late: rays came to {without:?}, for {before:?}"));
    }
    Ok(format!("{name}: ok, {} rays", with.len() + without.len()))
}

#[test]
#[ignore]
fn rt_flags_a_ray_passes_the_old_pose_of_a_late_level_near_its_start_on_every_backend() {
    let _gpu = crate::test_gpu::lock();
    let mut failures = Vec::new();
    for backend in [wgpu::Backends::VULKAN, wgpu::Backends::DX12, wgpu::Backends::METAL] {
        match check_late(backend) {
            Ok(report) => eprintln!("rt late level, {backend:?}: {report}"),
            Err(failure) => failures.push(failure),
        }
    }
    assert!(failures.is_empty(), "{failures:#?}");
}

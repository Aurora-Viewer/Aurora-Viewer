//! GPU checks of the ray query features the ray-traced shadows build on
//! (task `rt-shadows`, step 0), on every backend of this PC that has ray
//! queries: the TLAS instance flags (facing cull off for double-sided faces,
//! flipped facing for mirrored instances, forced opacity) and the candidate
//! loop of a non-opaque BLAS, where an alpha-masked face accepts or refuses
//! a hit, and where a ray keeps only the faces it meets from their front
//! (rt_gi.wgsl `other_side`); a ray over a stretch of its line, which meets
//! the face that stands in it and none before or past it (rt_gi.wgsl
//! `follows`); a bottom level updated in place, as the
//! skeletons' are (rt_levels.rs `blas_update`); and how far a ray from a
//! face turned from the light goes through its own rounded mesh
//! (rt_common.wgsl `own_rounding`). Ignored by default, like the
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
        required_limits: wgpu::Limits::default().using_minimum_supported_acceleration_structure_values(),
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
    traced(device, queue, tlas, cases, SHADER)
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

/// What `shader` (`SHADER`'s bindings) writes for each of `cases`.
fn traced(device: &wgpu::Device, queue: &wgpu::Queue, tlas: &wgpu::Tlas, cases: &[Case], shader: &str) -> Vec<[u32; 4]> {
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("rt flags shader"),
        source: wgpu::ShaderSource::Wgsl(shader.into()),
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
    bytemuck::cast_slice::<u8, [u32; 4]>(&data).to_vec()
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

/// `SHADER`'s bindings, and the light of a hit (rt_light.wgsl) as the
/// probes and the reflections trace it (`hit_direct`) and as the indirect
/// light does, with its own query (rt_gi.wgsl `gi_trace_pixel`). A case's
/// `params`: x the indirect light's, y the sky's lighting model, z a PBR
/// face, w the light of a lamp in the sun's place.
fn hit_light_shader() -> String {
    let read = |text: &str| text.replace("\r\n", "\n");
    let common = read(include_str!("shaders/rt_common.wgsl"));
    let light = read(include_str!("shaders/rt_light.wgsl"));
    let gi = read(include_str!("shaders/rt_gi.wgsl"));
    let plan = read(include_str!("shaders/rt_hit_plan.wgsl"));
    let own = |text: &str, name: &str| crate::blend_tests::shader_function(text, name, &[]);
    let part = |text: &str, from: &str, to: &str| {
        let start = text.find(from).unwrap_or_else(|| panic!("{from}"));
        text[start..start + text[start..].find(to).unwrap_or_else(|| panic!("{to}"))].to_string() + to
    };
    let constants = |text: &str| {
        text.lines()
            .filter(|l| l.starts_with("const ") && l.trim_end().ends_with(';'))
            .collect::<Vec<_>>()
            .join("\n")
    };
    let gi_loop = part(&gi, "/*HIT_LIGHT_PLAN*/", "direct = d;").replace("direct = d;", "return d;");
    let bindings = SHADER.split("@compute").next().expect("the bindings");
    [
        bindings.replace("var tlas:", "var scene_tlas:"),
        constants(&common),
        constants(&light),
        part(&common, "struct Surface {", "};"),
        part(&common, "struct Hit {", "};"),
        part(&light, "struct HitLight {", "};"),
        part(&light, "struct Lamps {", "};"),
        part(&light, "struct Direct {", "};"),
        "const SHADOW_CULL: u32 = 0u;
fn hit_of(posed: bool, custom: u32, geometry: u32, primitive: u32) -> Hit { return Hit(custom - 100u, primitive); }
// (the scene's second face is the pane)
fn record_vec(record: u32, word: u32) -> vec4<u32> { return vec4<u32>(select(0u, FLAG_ALPHA_BLEND, record == 1u)); }
fn record_vecf(record: u32, word: u32) -> vec4<f32> { return vec4<f32>(1.0); }
fn base_color(record: u32, uv: vec2<f32>, lod: f32) -> vec4<f32> { return vec4<f32>(0.5, 0.25, 1.0, 0.9); }
fn uv_at(record: u32, primitive: u32, bary: vec2<f32>) -> vec2<f32> { return bary; }
fn masked_out(record: u32, uv: vec2<f32>) -> bool { return false; }
fn hit_uses_pbr(record: u32, flags: u32) -> bool { return false; }
fn lamp_light(i: u32, p: vec3<f32>, n: vec3<f32>, pbr: bool) -> vec3<f32> { return vec3<f32>(1.0); }
fn lamp_ray(i: u32, start: vec3<f32>) -> vec4<f32> { return vec4<f32>(0.0, 0.0, 1.0, 50.0); }"
            .to_string(),
        own(&common, "srgb_to_linear"),
        own(&common, "stops"),
        own(&common, "glass_casts"),
        own(&common, "pane_leaves"),
        own(&light, "ll_linear_to_srgb"),
        light[light.find("fn unblocked(").expect("unblocked")..light.find("// The diffuse light point light").expect("after it")]
            .replace("posed_tlas", "scene_tlas"),
        "const tex_clock: vec4<u32> = vec4<u32>(0u);".to_string(),
        own(&light, "hit_stops"),
        own(&light, "hit_direct")
            .replace("/*HIT_LIGHT_PLAN*/", &plan)
            .replace("posed_tlas", "scene_tlas"),
        own(&light, "hit_diffuse"),
        format!(
            "fn gi_direct(lit: HitLight, s: Surface, hit: vec3<f32>, offset: f32, reach: f32, posed: bool, lamps: Lamps) -> Direct {{
    var rq: ray_query;
    {}
}}",
            gi_loop.replace("/*HIT_LIGHT_PLAN*/", &plan).replace("posed_tlas", "scene_tlas")
        ),
        "@compute @workgroup_size(1)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    let c = cases[id.x];
    let lamp = c.params.w == 1u;
    var lit: HitLight;
    lit.light = vec4<f32>(0.0, 0.0, 1.0, select(1.0, 0.0, lamp));
    lit.sun_color = vec4<f32>(1.0);
    lit.sunlit = vec4<f32>(1.0, 1.0, 1.0, f32(c.params.y));
    let s = Surface(9u, vec3<f32>(0.0, 0.0, 1.0), vec2<f32>(0.0), false);
    let lamps = Lamps(select(0u, 1u, lamp), true, 0.5);
    var d: Direct;
    if (c.params.x == 1u) {
        d = gi_direct(lit, s, c.origin.xyz, 0.01, 100.0, false, lamps);
    } else {
        d = hit_direct(lit, s, c.origin.xyz, 0.01, 100.0, false, lamps);
    }
    let light = hit_diffuse(lit, vec3<f32>(1.0), 0.0, c.params.z == 1u, s.normal, vec3<f32>(0.0, 0.0, 1.0), d,
        vec3<f32>(0.0), 0.0, vec3<f32>(0.0));
    results[id.x] = bitcast<vec4<u32>>(vec4<f32>(light, 1.0));
}"
        .to_string(),
    ]
    .join("\n")
}

/// The sun and a lamp at a hit on one backend: `Err` names the first check
/// that failed.
///
/// A pane of glass over a hit leaves it the share of the light it leaves the
/// view's own pixels (rt_common.wgsl `pane_leaves`), in every lighting model.
/// It left all of it: under a sky's shell of clouds that lets a fiftieth of
/// the moon's light by, what bounced off a face the view does not see was
/// fifty times what bounces off one it does, and the ground beside it had
/// bright dots (2026-12-22, grid report).
fn check_hit_light(backend: wgpu::Backends) -> Result<String, String> {
    use wgpu::TlasInstanceFlags as F;
    let (device, queue, name) = match device(backend) {
        Ok(d) => d,
        Err(why) => return Ok(format!("skipped: {why}")),
    };
    let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
    let built = scene(&device, &queue, &[(false, false, F::empty()), (true, false, F::empty())], STEP);
    // in the open, under the opaque face, under the pane, and with the pane
    // lying on the hit's surface, where it casts nothing
    let places = [("open", -4.0, 5.0), ("roof", 0.0, 5.0), ("pane", STEP, 5.0), ("layer", STEP, 0.03)];
    let mut cases = Vec::new();
    for path in 0..2 {
        for (model, pbr) in [(0, 0), (0, 1), (1, 0), (1, 1), (2, 0)] {
            for lamp in 0..2 {
                for (_, x, below) in places {
                    cases.push(Case {
                        origin: [x, -0.5, -below, 0.0],
                        dir: [0.0; 4],
                        params: [path, model, pbr, lamp],
                    });
                }
            }
        }
    }
    let came = traced(&device, &queue, &built.tlas, &cases, &hit_light_shader());
    if let Some(e) = pollster::block_on(scope.pop()) {
        return Err(format!("{name}: validation error: {e}"));
    }
    let leaves = [0.055, 0.0325, 0.1];
    for (at, four) in came.chunks(places.len()).enumerate() {
        let [_, model, _, lamp] = cases[at * places.len()].params;
        let what = format!("{name}: {:?} (indirect, model, PBR, lamp)", cases[at * places.len()].params);
        let light = |place: usize| four[place][..3].iter().map(|v| f32::from_bits(*v)).collect::<Vec<_>>();
        let (open, roof, pane, layer) = (light(0), light(1), light(2), light(3));
        for k in 0..3 {
            if open[k] <= 0.0 || roof[k] > 1e-3 * open[k] || (layer[k] - open[k]).abs() > 1e-3 * open[k] {
                return Err(format!("{what}: open {open:?}, roof {roof:?}, layer {layer:?}"));
            }
            let share = pane[k] / open[k];
            // (a classic sky tints the light before its curve, or
            // recombines it after another, as the view's pixels do)
            let right = if model == 1 && lamp == 0 {
                share > 0.0 && share < 2.0 * leaves[k]
            } else {
                (share - leaves[k]).abs() < 1e-3
            };
            if !right {
                return Err(format!("{what}: the pane leaves {share} of channel {k}, not {}", leaves[k]));
            }
        }
    }
    Ok(format!("{name}: ok, {} hits", cases.len()))
}

#[test]
#[ignore]
fn rt_flags_a_hit_has_the_light_a_pane_leaves_it_on_every_backend() {
    let _gpu = crate::test_gpu::lock();
    let mut failures = Vec::new();
    for backend in [wgpu::Backends::VULKAN, wgpu::Backends::DX12, wgpu::Backends::METAL] {
        match check_hit_light(backend) {
            Ok(report) => eprintln!("rt hit light, {backend:?}: {report}"),
            Err(failure) => failures.push(failure),
        }
    }
    assert!(failures.is_empty(), "{failures:#?}");
}

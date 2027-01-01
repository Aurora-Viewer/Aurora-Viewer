//! The softbox's shadow filter (shaders/softbox_shadow.wgsl), run on the GPU
//! over casters drawn into a projector's map as the viewer draws them, but
//! without a depth bias: the filter must hold with its own margins.

use crate::pipeline_cache::CachedPipelines;
use glam::{Mat4, Quat, Vec3};

/// Side of the map, in texels, and of the atlas that holds it. The map is not
/// the atlas's first square, so that a read at the wrong place shows.
const SIDE: u32 = 2048;
const ATLAS: u32 = 2560;
/// The softbox's radius (m): a metre from edge to edge.
const LIGHT: f32 = 0.5;
/// How many turns of the samples a point is read under.
const TURNS: usize = 64;

const HARNESS: &str = "
struct Lamp { m: mat4x4<f32>, n: vec4<f32>, map: vec4<f32> }
@group(0) @binding(0) var<uniform> lamp: Lamp;
@group(0) @binding(1) var map: texture_depth_2d;
@group(0) @binding(2) var<storage, read> points: array<vec4<f32>>;
@group(0) @binding(3) var<storage, read_write> light: array<f32>;

@compute @workgroup_size(64)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    if (id.x >= arrayLength(&points)) { return; }
    let p = points[id.x];
    light[id.x] = softbox_light(map, lamp.m, p.xyz, lamp.n.xyz, lamp.map.xy, lamp.map.z, lamp.map.w, p.w);
}
";

/// The same for points that each lie on a triangle of a mesh, as the viewer asks
/// the filter for their light (common.wgsl `softbox_share`, whose names this
/// declares): `faces` holds, for each, the triangle's normal and the mesh's
/// smooth one.
const MESH_HARNESS: &str = "
struct Lamp { m: mat4x4<f32>, n: vec4<f32>, map: vec4<f32> }
struct Apex { origin: vec4<f32> }
struct Frame { projectors: array<Apex, 1>, spot_vp: array<mat4x4<f32>, 1> }
@group(0) @binding(0) var<uniform> lamp: Lamp;
@group(0) @binding(1) var shadow_map: texture_depth_2d;
@group(0) @binding(2) var<storage, read> points: array<vec4<f32>>;
@group(0) @binding(3) var<storage, read_write> light: array<f32>;
@group(0) @binding(4) var<storage, read> faces: array<vec4<f32>>;
var<private> shadow_face: vec3<f32>;
var<private> shadow_smooth: vec3<f32>;
var<private> frame: Frame;
fn frame_projector(i: i32) -> Apex { return frame.projectors[i]; }

@compute @workgroup_size(64)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    if (id.x >= arrayLength(&points)) { return; }
    let p = points[id.x];
    shadow_face = faces[2u * id.x].xyz;
    shadow_smooth = faces[2u * id.x + 1u].xyz;
    frame.projectors[0].origin = vec4<f32>(lamp.n.xyz, 0.0);
    frame.spot_vp[0] = lamp.m;
    light[id.x] = softbox_share(0, 0u, p.xyz, shadow_smooth, lamp.map.xyz, lamp.map.w, p.w);
}
";

/// `softbox_share` and what it calls (common.wgsl), but the filter.
fn viewer_share() -> String {
    let common = crate::common_wgsl().replace("\r\n", "\n");
    let functions = ["softbox_face", "softbox_plane", "softbox_share"].map(|name| crate::blend_tests::shader_function(&common, name, &[]));
    functions.concat()
}

/// The casters as object.wgsl `vs_shadow` draws them: the world's corners, and the
/// map's matrix applied to them here. On the processor the products are rounded
/// otherwise, and thousands of metres up that alone darkened a bare floor, which
/// the viewer does not do.
const CASTERS: &str = "
@group(0) @binding(0) var<storage, read> corners: array<vec4<f32>>;
@group(0) @binding(1) var<uniform> m: mat4x4<f32>;
@vertex fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> { return m * vec4<f32>(corners[i].xyz, 1.0); }
";

/// The share of the light that surfaces see past the casters: the exact light,
/// each of [`RAYS`] to the disc against every triangle on its way (Möller and
/// Trumbore, "Fast, Minimum Storage Ray/Triangle Intersection", 1997). It knows
/// nothing of a map nor of the filter. A place is a point and the normal of its
/// surface: the ray starts 1 cm along it, where the filter lifts its points to,
/// and what is under its plane does not count.
const EXACT: &str = "
struct Place { at: vec4<f32>, n: vec4<f32> }
// the middle of the disc and its radius, then the places on it
@group(0) @binding(0) var<storage, read> disc: array<vec4<f32>>;
@group(0) @binding(1) var<storage, read> corners: array<vec4<f32>>;
@group(0) @binding(2) var<storage, read> places: array<Place>;
@group(0) @binding(3) var<storage, read_write> light: array<f32>;

// Whether a ray from `start` may meet the triangle whose first corner is `t`: no
// point of a ray is farther from the line to the middle of the disc than the
// disc's rim is.
fn near(start: vec3<f32>, t: u32) -> bool {
    let middle = (corners[t].xyz + corners[t + 1u].xyz + corners[t + 2u].xyz) / 3.0;
    let around = max(distance(corners[t].xyz, middle), max(distance(corners[t + 1u].xyz, middle), distance(corners[t + 2u].xyz, middle)));
    let axis = disc[0].xyz - start;
    let along = clamp(dot(middle - start, axis) / dot(axis, axis), 0.0, 1.0);
    return distance(middle, start + along * axis) <= around + disc[0].w;
}

fn crosses(start: vec3<f32>, ray: vec3<f32>, t: u32) -> bool {
    let first = corners[t].xyz;
    let a = corners[t + 1u].xyz - first;
    let b = corners[t + 2u].xyz - first;
    let p = cross(ray, b);
    let det = dot(a, p);
    if (abs(det) < 1e-9) { return false; }
    let s = (start - first) / det;
    let u = dot(s, p);
    let q = cross(s, a);
    let v = dot(ray, q);
    let far = dot(b, q);
    return u >= 0.0 && v >= 0.0 && u + v <= 1.0 && far > 0.0 && far < 1.0;
}

@compute @workgroup_size(64)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    if (id.x >= arrayLength(&places)) { return; }
    let n = places[id.x].n.xyz;
    let start = places[id.x].at.xyz + 0.01 * n;
    // (most places have few triangles in their way, or none)
    var way: array<u32, 64>;
    var count = 0u;
    let triangles = arrayLength(&corners) / 3u;
    for (var t = 0u; t < triangles; t++) {
        if (near(start, 3u * t)) { way[count] = 3u * t; count += 1u; }
    }
    var open = 0u;
    var free = 0u;
    let rays = arrayLength(&disc);
    for (var i = 1u; i < rays; i++) {
        let ray = disc[i].xyz - start;
        if (dot(ray, n) <= 0.0) { continue; }
        open += 1u;
        var stopped = false;
        for (var k = 0u; k < count; k++) {
            stopped = crosses(start, ray, way[k]);
            if (stopped) { break; }
        }
        if (!stopped) { free += 1u; }
    }
    light[id.x] = f32(free) / f32(max(open, 1u));
}
";
/// The rays of the exact light, spread evenly over the disc.
const RAYS: usize = 4096;

/// The four corners of a parallelogram as two triangles.
fn quad(corner: Vec3, a: Vec3, b: Vec3) -> [Vec3; 6] {
    [corner, corner + a, corner + a + b, corner, corner + a + b, corner + b]
}

/// The apex of the beam of [`lamp`], which its map is drawn from.
const APEX: Vec3 = Vec3::new(0.0, 0.0, 3.0);

/// The matrix of the lamp's map: a softbox 3 m up that shines straight down,
/// its beam 90 degrees wide, reaching 15 m.
fn lamp() -> Mat4 {
    lamp_at(Vec3::new(0.0, 0.0, 3.0), Quat::IDENTITY)
}

/// The same lamp at `at`, turned by `rotation` from shining straight down.
fn lamp_at(at: Vec3, rotation: Quat) -> Mat4 {
    let fov = std::f32::consts::FRAC_PI_2;
    crate::Projector::new(at, rotation, Vec3::splat(0.1), 15.0, Vec3::new(fov, 30.0, 0.0), 0).shadow_matrix
}

/// The floor z = 0 and, over it, a caster `h` metres up between `left` and
/// `right` in x.
fn strip(h: f32, left: f32, right: f32) -> Vec<Vec3> {
    let mut casters = quad(Vec3::new(-10.0, -10.0, 0.0), Vec3::X * 20.0, Vec3::Y * 20.0).to_vec();
    casters.extend(quad(Vec3::new(left, -10.0, h), Vec3::X * (right - left), Vec3::Y * 20.0));
    casters
}

/// A torso, and an arm `height` metres up laid over its edge as the lamp sees it.
fn arm_over_torso(height: f32) -> Vec<Vec3> {
    let mut casters = block(Vec3::new(-0.8, -0.3, 0.6), Vec3::new(-0.4, 0.3, 0.85));
    // (the edge is 2.15 m under the lamp)
    let edge = -0.4 * (3.0 - height) / 2.15;
    casters.extend(block(
        Vec3::new(edge - 0.045, -0.3, height),
        Vec3::new(edge + 0.035, 0.3, height + 0.08),
    ));
    casters
}

/// The six sides of a block from the corner `low` to the corner `high`, and
/// the floor z = 0.
fn block(low: Vec3, high: Vec3) -> Vec<Vec3> {
    let size = high - low;
    let (x, y, z) = (Vec3::X * size.x, Vec3::Y * size.y, Vec3::Z * size.z);
    let mut casters = quad(Vec3::new(-10.0, -10.0, 0.0), Vec3::X * 20.0, Vec3::Y * 20.0).to_vec();
    for (corner, a, b) in [
        (low, x, y),
        (low, y, z),
        (low, z, x),
        (high, -x, -y),
        (high, -y, -z),
        (high, -z, -x),
    ] {
        casters.extend(quad(corner, a, b));
    }
    casters
}

/// A plate `h` metres up over the half of the floor where x < 0.
fn plate(h: f32) -> Vec<Vec3> {
    strip(h, -10.0, 0.0)
}

/// A pole `width` metres across, `h` metres up, over x = 0.
fn pole(width: f32, h: f32) -> Vec<Vec3> {
    strip(h, -0.5 * width, 0.5 * width)
}

/// The device of a test, and what all its scenes are drawn and read with: made
/// once, since a software adapter (the merge queue's) takes longer to compile the
/// filter than to run it on a small scene.
struct Gpu {
    device: wgpu::Device,
    queue: wgpu::Queue,
    draw: wgpu::RenderPipeline,
    map: wgpu::TextureView,
    filter: std::cell::OnceCell<wgpu::ComputePipeline>,
    filter_on_mesh: std::cell::OnceCell<wgpu::ComputePipeline>,
    exact: std::cell::OnceCell<wgpu::ComputePipeline>,
    _lock: std::sync::MutexGuard<'static, ()>,
}

impl Gpu {
    fn new() -> Option<Self> {
        let lock = crate::test_gpu::lock();
        let instance = wgpu::Instance::default();
        let adapter = pollster::block_on(instance.request_adapter(&Default::default())).ok()?;
        let (device, queue) = pollster::block_on(adapter.request_device(&Default::default())).expect("softbox shadow GPU device");
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("softbox shadow test casters"),
            source: wgpu::ShaderSource::Wgsl(CASTERS.into()),
        });
        let draw = device.create_render_pipeline_cached(&wgpu::RenderPipelineDescriptor {
            label: Some("softbox shadow test casters"),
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
        let map = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("softbox shadow test atlas"),
            size: wgpu::Extent3d {
                width: ATLAS,
                height: ATLAS,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Depth32Float,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
        });
        Some(Gpu {
            map: map.create_view(&Default::default()),
            device,
            queue,
            draw,
            filter: Default::default(),
            filter_on_mesh: Default::default(),
            exact: Default::default(),
            _lock: lock,
        })
    }

    /// The compute shader `source`.
    fn reader(&self, label: &str, source: String) -> wgpu::ComputePipeline {
        let module = self.device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some(label),
            source: wgpu::ShaderSource::Wgsl(source.into()),
        });
        self.device.create_compute_pipeline_cached(&wgpu::ComputePipelineDescriptor {
            label: Some(label),
            layout: None,
            module: &module,
            entry_point: Some("main"),
            compilation_options: Default::default(),
            cache: None,
        })
    }

    /// Runs `read` over `count` places, with `inputs` in its first bindings and
    /// `more` after the light it writes, which comes back; `before` goes first.
    fn run(
        &self,
        read: &wgpu::ComputePipeline,
        count: usize,
        inputs: &[wgpu::BindingResource<'_>],
        more: Option<&wgpu::Buffer>,
        before: impl FnOnce(&mut wgpu::CommandEncoder),
    ) -> Vec<f32> {
        let device = &self.device;
        let size = 4 * count as u64;
        let buffer = |label, size, usage| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size,
                usage,
                mapped_at_creation: false,
            })
        };
        let out = buffer(
            "softbox shadow test light",
            size,
            wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
        );
        let readback = buffer(
            "softbox shadow test readback",
            crate::readback::readback_size(size),
            wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        );
        let mut resources = inputs.to_vec();
        resources.push(out.as_entire_binding());
        resources.extend(more.map(wgpu::Buffer::as_entire_binding));
        let entries: Vec<wgpu::BindGroupEntry<'_>> = (0..)
            .zip(resources)
            .map(|(binding, resource)| wgpu::BindGroupEntry { binding, resource })
            .collect();
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &read.get_bind_group_layout(0),
            entries: &entries,
        });
        let mut encoder = device.create_command_encoder(&Default::default());
        before(&mut encoder);
        {
            let mut pass = encoder.begin_compute_pass(&Default::default());
            pass.set_pipeline(read);
            pass.set_bind_group(0, &group, &[]);
            pass.dispatch_workgroups((count as u32).div_ceil(64), 1, 1);
        }
        encoder.copy_buffer_to_buffer(&out, 0, &readback, 0, size);
        self.queue.submit([encoder.finish()]);
        let slice = readback.slice(..size);
        slice.map_async(wgpu::MapMode::Read, |_| {});
        let _ = device.poll(wgpu::PollType::wait_indefinitely());
        let data = slice.get_mapped_range().expect("the light is mapped");
        bytemuck::cast_slice(&data).to_vec()
    }

    /// The exact light ([`EXACT`]) of a softbox of radius `radius` under
    /// [`lamp`], among `casters`, at each of `places` with its normal.
    fn exact(&self, radius: f32, casters: &[Vec3], places: &[(Vec3, Vec3)]) -> Vec<f32> {
        let read = self.exact.get_or_init(|| self.reader("softbox shadow test rays", EXACT.to_owned()));
        assert!(casters.len() <= 3 * 64, "more triangles than the shader keeps for a place");
        let mut disc = vec![APEX.extend(radius).to_array()];
        disc.extend((0..RAYS).map(|i| {
            let (sin, cos) = (2.399_963_2 * i as f32).sin_cos();
            let away = radius * ((i as f32 + 0.5) / RAYS as f32).sqrt();
            (APEX + Vec3::new(away * cos, away * sin, 0.0)).extend(0.0).to_array()
        }));
        let corners: Vec<[f32; 4]> = casters.iter().map(|c| c.extend(0.0).to_array()).collect();
        let at: Vec<[[f32; 4]; 2]> = places.iter().map(|(at, n)| [at, n].map(|v| v.extend(0.0).to_array())).collect();
        let inputs = [
            bytemuck::cast_slice(&disc),
            bytemuck::cast_slice(&corners),
            bytemuck::cast_slice(&at),
        ]
        .map(|bytes: &[u8]| self.buffer(bytes, wgpu::BufferUsages::STORAGE));
        let inputs = inputs.each_ref().map(wgpu::Buffer::as_entire_binding);
        self.run(read, places.len(), &inputs, None, |_| ())
    }

    /// [`Self::exact`] at places of the floor.
    fn exact_on_floor(&self, radius: f32, casters: &[Vec3], floor: &[Vec3]) -> Vec<f32> {
        let places: Vec<(Vec3, Vec3)> = floor.iter().map(|at| (*at, Vec3::Z)).collect();
        self.exact(radius, casters, &places)
    }

    fn buffer(&self, bytes: &[u8], usage: wgpu::BufferUsages) -> wgpu::Buffer {
        let buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("softbox shadow test"),
            size: bytes.len() as u64,
            usage: usage | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        self.queue.write_buffer(&buffer, 0, bytes);
        buffer
    }

    /// The light (1 lit, 0 in the shadow) each of `points` takes under the
    /// lamp, among `casters`, all on a surface of normal `n`. A point is its
    /// place and the turn of its samples.
    fn light(&self, casters: &[Vec3], n: Vec3, points: &[(Vec3, f32)]) -> Vec<f32> {
        self.light_of(LIGHT, casters, n, points)
    }

    /// [`Self::light`] under a softbox of radius `radius` (m).
    fn light_of(&self, radius: f32, casters: &[Vec3], n: Vec3, points: &[(Vec3, f32)]) -> Vec<f32> {
        self.light_from(lamp(), radius, casters, n, points)
    }

    /// [`Self::light_of`] under the lamp whose map has the matrix `m`.
    fn light_from(&self, m: Mat4, radius: f32, casters: &[Vec3], n: Vec3, points: &[(Vec3, f32)]) -> Vec<f32> {
        self.filtered(m, radius, casters, n, points, None)
    }

    /// The light at points of a mesh, under the lamp of [`lamp`], as the viewer
    /// asks the filter for it: `faces` has the normal of each point's triangle
    /// and the mesh's smooth one there.
    fn light_on_mesh(&self, radius: f32, casters: &[Vec3], points: &[(Vec3, f32)], faces: &[[Vec3; 2]]) -> Vec<f32> {
        self.filtered(lamp(), radius, casters, APEX, points, Some(faces))
    }

    /// The filter's light at `points`: on surfaces of normal `n`, or on the
    /// triangles `faces`, `n` then the lamp's apex.
    fn filtered(&self, m: Mat4, radius: f32, casters: &[Vec3], n: Vec3, points: &[(Vec3, f32)], faces: Option<&[[Vec3; 2]]>) -> Vec<f32> {
        let filter = |harness: &str| self.reader("softbox shadow test filter", format!("{harness}\n{}", crate::softbox_shadow_wgsl()));
        let read = match faces {
            Some(_) => self
                .filter_on_mesh
                .get_or_init(|| filter(&(MESH_HARNESS.to_owned() + &viewer_share()))),
            None => self.filter.get_or_init(|| filter(HARNESS)),
        };
        let corners: Vec<[f32; 4]> = casters.iter().map(|c| c.extend(1.0).to_array()).collect();
        let corners = self.buffer(bytemuck::cast_slice(&corners), wgpu::BufferUsages::STORAGE);
        let matrix = self.buffer(bytemuck::cast_slice(&m.to_cols_array()), wgpu::BufferUsages::UNIFORM);
        let drawn = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &self.draw.get_bind_group_layout(0),
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: corners.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: matrix.as_entire_binding(),
                },
            ],
        });
        let mut lamp: Vec<f32> = m.to_cols_array().to_vec();
        lamp.extend(n.extend(0.0).to_array());
        // the map's square, the last of the atlas, and the light's radius
        lamp.extend([(ATLAS - SIDE) as f32, (ATLAS - SIDE) as f32, SIDE as f32, radius]);
        let lamp = self.buffer(bytemuck::cast_slice(&lamp), wgpu::BufferUsages::UNIFORM);
        let at: Vec<[f32; 4]> = points.iter().map(|(p, turn)| p.extend(*turn).to_array()).collect();
        let at = self.buffer(bytemuck::cast_slice(&at), wgpu::BufferUsages::STORAGE);
        let faces: Vec<[f32; 4]> = faces.unwrap_or(&[]).iter().flatten().map(|n| n.extend(0.0).to_array()).collect();
        let faces = (!faces.is_empty()).then(|| self.buffer(bytemuck::cast_slice(&faces), wgpu::BufferUsages::STORAGE));
        let inputs = [
            lamp.as_entire_binding(),
            wgpu::BindingResource::TextureView(&self.map),
            at.as_entire_binding(),
        ];
        self.run(read, points.len(), &inputs, faces.as_ref(), |encoder| {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: None,
                color_attachments: &[],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &self.map,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(1.0),
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: None,
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            let corner = ATLAS - SIDE;
            pass.set_viewport(corner as f32, corner as f32, SIDE as f32, SIDE as f32, 0.0, 1.0);
            pass.set_scissor_rect(corner, corner, SIDE, SIDE);
            pass.set_pipeline(&self.draw);
            pass.set_bind_group(0, &drawn, &[]);
            pass.draw(0..casters.len() as u32, 0..1);
        })
    }

    /// The light the floor takes at (x, 0, 0) under each of the turns.
    fn over_turns(&self, casters: &[Vec3], x: f32) -> Vec<f32> {
        let points: Vec<(Vec3, f32)> = (0..TURNS).map(|i| (Vec3::new(x, 0.0, 0.0), i as f32 / TURNS as f32)).collect();
        self.light(casters, Vec3::Z, &points)
    }

    fn mean_over_turns(&self, casters: &[Vec3], x: f32) -> f32 {
        self.over_turns(casters, x).iter().sum::<f32>() / TURNS as f32
    }

    /// The standard deviation of the light over the turns: the grain.
    fn deviation_over_turns(&self, casters: &[Vec3], x: f32) -> f32 {
        deviation(&self.over_turns(casters, x))
    }

    /// The mean light over the turns on the floor under `casters`, every 2 mm
    /// along the line [`ALONG`], under a softbox of radius `radius`. The scene
    /// and the line are turned by `angle` about the lamp's axis, which changes
    /// what the texels and the samples meet, but not the light.
    fn along(&self, radius: f32, casters: &[Vec3], angle: f32) -> Vec<f32> {
        let turned = Quat::from_rotation_z(angle);
        let casters: Vec<Vec3> = casters.iter().map(|c| turned * *c).collect();
        let points: Vec<(Vec3, f32)> = ALONG
            .flat_map(|i| (0..TURNS).map(move |turn| (turned * along(i), turn as f32 / TURNS as f32)))
            .collect();
        let lit = self.light_of(radius, &casters, Vec3::Z, &points);
        lit.chunks(TURNS).map(|lit| lit.iter().sum::<f32>() / TURNS as f32).collect()
    }

    /// The light on the floor every centimetre of x from `from` to `to`, under
    /// a softbox of radius `radius`, with the map facing two ways.
    fn places(&self, radius: f32, casters: &[Vec3], from: f32, to: f32) -> Vec<Place> {
        let count = ((to - from) * 100.0).round() as usize;
        let line: Vec<Vec3> = (0..=count).map(|i| Vec3::new(from + i as f32 * 0.01, 0.0, 0.0)).collect();
        self.read(radius, casters, &line)
    }

    /// The light at the places `floor` of the floor, under a softbox of radius
    /// `radius`: all of them with the map facing one way, then another.
    fn read(&self, radius: f32, casters: &[Vec3], floor: &[Vec3]) -> Vec<Place> {
        let exact = self.exact_on_floor(radius, casters, floor);
        [0.0, 2.5]
            .into_iter()
            .flat_map(|angle| {
                let turned = Quat::from_rotation_z(angle);
                let casters: Vec<Vec3> = casters.iter().map(|c| turned * *c).collect();
                let points: Vec<(Vec3, f32)> = floor
                    .iter()
                    .flat_map(|at| (0..TURNS).map(move |turn| (turned * *at, turn as f32 / TURNS as f32)))
                    .collect();
                let lit = self.light_of(radius, &casters, Vec3::Z, &points);
                floor
                    .iter()
                    .zip(&exact)
                    .zip(lit.chunks(TURNS))
                    .map(|((at, exact), lit)| Place {
                        at: *at,
                        exact: *exact,
                        lit: lit.iter().sum::<f32>() / TURNS as f32,
                        grain: deviation(lit),
                    })
                    .collect::<Vec<_>>()
            })
            .collect()
    }

    /// The light on the floor of a skybox `altitude` metres up, under a lamp
    /// `distance` metres above it, at `x` from the edge of a plate `height`
    /// metres over the floor (under it for `x` below 0).
    fn under_plate(&self, altitude: f32, distance: f32, height: f32, x: f32) -> f32 {
        let up = skybox(altitude);
        let m = lamp_at(up + Vec3::Z * distance, Quat::IDENTITY);
        let casters: Vec<Vec3> = plate(height).iter().map(|c| up + *c).collect();
        let points: Vec<(Vec3, f32)> = (0..TURNS).map(|i| (up + Vec3::X * x, i as f32 / TURNS as f32)).collect();
        self.light_from(m, LIGHT, &casters, Vec3::Z, &points).iter().sum::<f32>() / TURNS as f32
    }

    /// The dots in a shadow, under a softbox of radius `radius`: the pixels more
    /// than 5 % of the light off the mean of all the turns, in a thousand. Over
    /// `along` x `across` places of the floor, in x and in y, 4 cm apart, from the
    /// corner `from`.
    fn dots(&self, radius: f32, casters: &[Vec3], (from, [along, across]): (Vec3, [usize; 2])) -> f32 {
        let points: Vec<(Vec3, f32)> = (0..along * across)
            .map(|i| from + 0.04 * Vec3::new((i / across) as f32, (i % across) as f32, 0.0))
            .flat_map(|at| (0..TURNS).map(move |turn| (at, turn as f32 / TURNS as f32)))
            .collect();
        let lit = self.light_of(radius, casters, Vec3::Z, &points);
        let dots: usize = lit
            .chunks(TURNS)
            .map(|lit| {
                let mean = lit.iter().sum::<f32>() / TURNS as f32;
                lit.iter().filter(|l| (**l - mean).abs() > 0.05).count()
            })
            .sum();
        1000.0 * dots as f32 / lit.len() as f32
    }

    /// The largest grain (the standard deviation over the turns) on the floor
    /// every centimetre from 60 cm before x = 0 to 60 cm past it, and where,
    /// under a softbox of radius `radius`. The casters, and the points with
    /// them, are turned by `angle` about the lamp's axis, so that no way the
    /// map faces passes by luck.
    fn worst_grain(&self, radius: f32, casters: &[Vec3], angle: f32) -> (f32, f32) {
        let turned = Quat::from_rotation_z(angle);
        let casters: Vec<Vec3> = casters.iter().map(|c| turned * *c).collect();
        let places: Vec<f32> = (-60..=60).map(|i| i as f32 * 0.01).collect();
        let points: Vec<(Vec3, f32)> = places
            .iter()
            .flat_map(|&x| (0..TURNS).map(move |i| (turned * Vec3::new(x, 0.0, 0.0), i as f32 / TURNS as f32)))
            .collect();
        let lit = self.light_of(radius, &casters, Vec3::Z, &points);
        places.iter().zip(lit.chunks(TURNS)).fold((0.0, 0.0), |worst, (&x, lit)| {
            let grain = deviation(lit);
            if grain > worst.0 { (grain, x) } else { worst }
        })
    }

    /// The light on the floor every `step` metres of x from `from` to `to`,
    /// the samples not turned.
    fn across(&self, casters: &[Vec3], from: f32, to: f32, step: f32) -> Vec<f32> {
        let count = ((to - from) / step).round() as u32;
        let points: Vec<(Vec3, f32)> = (0..=count).map(|i| (Vec3::new(from + i as f32 * step, 0.0, 0.0), 0.0)).collect();
        self.light(casters, Vec3::Z, &points)
    }

    /// The light over a floor tilted by `degrees`, alone in its map, each
    /// point under a turn of its own.
    fn tilted_floor(&self, degrees: f32) -> Vec<f32> {
        // about an axis of no texel row
        let tilt = Quat::from_axis_angle(Vec3::new(0.4, 1.0, 0.0).normalize(), degrees.to_radians());
        let (a, b, n) = (tilt * Vec3::X, tilt * Vec3::Y, tilt * Vec3::Z);
        let casters = quad(-3.0 * a - 3.0 * b, 6.0 * a, 6.0 * b);
        // steps that share nothing with the texels
        let points: Vec<(Vec3, f32)> = (0..4000)
            .map(|i| {
                let i = i as f32;
                let at = a * ((i * 0.754_877_7).fract() * 2.0 - 1.0) + b * ((i * 0.569_840_3).fract() * 2.0 - 1.0);
                (at, (i * 0.618_034).fract())
            })
            .collect();
        self.light(&casters, n, &points)
    }
}

/// Where the light is read under two casters: every 2 mm of x, in steps, from
/// 40 cm before x = 0 to a metre past it.
const ALONG: std::ops::RangeInclusive<i32> = -200..=500;

fn along(step: i32) -> Vec3 {
    Vec3::new(step as f32 * 0.002, 0.0, 0.0)
}

/// The light at a place: the exact one, the filter's mean over the turns, and
/// its standard deviation over them.
struct Place {
    at: Vec3,
    exact: f32,
    lit: f32,
    grain: f32,
}

/// The most grain, and the most light in excess and wanting, over the places
/// of several scenes, each with the scene and the place it is at.
#[derive(Default)]
struct Worst {
    grain: (f32, String),
    light: (f32, String),
    dark: (f32, String),
}

impl Worst {
    fn add(&mut self, scene: &str, places: &[Place]) {
        for place in places {
            let at = || format!("{scene}, at {}: {}, exactly {}", place.at, place.lit, place.exact);
            for (worst, value) in [
                (&mut self.grain, place.grain),
                (&mut self.light, place.lit - place.exact),
                (&mut self.dark, place.exact - place.lit),
            ] {
                if value > worst.0 {
                    *worst = (value, at());
                }
            }
        }
    }

    /// Fails above `grain`, or more than `light` too light or `dark` too dark.
    fn check(&self, grain: f32, light: f32, dark: f32) {
        let found = format!(
            "grain {} ({})\ntoo light by {} ({})\ntoo dark by {} ({})",
            self.grain.0, self.grain.1, self.light.0, self.light.1, self.dark.0, self.dark.1
        );
        assert!(self.grain.0 < grain && self.light.0 < light && self.dark.0 < dark, "{found}");
    }
}

/// Two casters of different heights under a softbox.
struct TwoCasters {
    name: String,
    /// Up to where the near one, if it touches, is over the floor (x).
    touched: Option<f32>,
    /// The exact light along the line ([`ALONG`]).
    exact: Vec<f32>,
    /// The filter's there, with the scene turned by 0 and by 2.5 radians.
    found: [(f32, Vec<f32>); 2],
}

/// The line between two texels of the map nearest to `x`, `h` metres up. An
/// edge laid on it is drawn where it is. Elsewhere the map holds it up to
/// half a texel off (1.5 mm), a good part of the penumbra of a caster that
/// touches: the exact light would then not be that of the map.
fn on_texel(x: f32, h: f32) -> f32 {
    let texel = 2.0 * (3.0 - h) / SIDE as f32;
    (x / texel).round() * texel
}

/// Two casters whose penumbras overlap a little, meet, or nearly meet, under
/// softboxes of 1 m and 2 m: side by side, and the far one over the near one,
/// which goes on past its edge. (Where the far one hides the near one's edge
/// too, the map is that of the far one alone: no filter can tell.)
///
/// Two tests look at the same light: it is worked out for the first.
fn two_casters(gpu: &Gpu) -> &'static [TwoCasters] {
    static SCENES: std::sync::OnceLock<Vec<TwoCasters>> = std::sync::OnceLock::new();
    SCENES.get_or_init(|| two_casters_read(gpu))
}

fn two_casters_read(gpu: &Gpu) -> Vec<TwoCasters> {
    let mut scenes = Vec::new();
    let line: Vec<Vec3> = ALONG.map(along).collect();
    for radius in [0.5, 1.0_f32] {
        for (near, far) in [(0.05, 1.0), (0.2, 1.0), (0.2, 1.5), (0.5, 2.0_f32)] {
            for share in [0.7, 1.0, 1.3_f32] {
                // the far one's edge, over the floor, where its penumbra just
                // reaches x = 0
                let edge = share * radius * far / 3.0;
                let mut beside = plate(near);
                beside.extend(quad(Vec3::new(on_texel(edge, far), -10.0, far), Vec3::X * 9.0, Vec3::Y * 20.0));
                let mut over = strip(near, -10.0, on_texel(edge, near));
                over.extend(quad(Vec3::new(-10.0, -10.0, far), Vec3::X * 10.0, Vec3::Y * 20.0));
                for (how, casters, until) in [("beside", beside, 0.0), ("over", over, edge)] {
                    scenes.push(TwoCasters {
                        name: format!("radius {radius}, {near} m up, one {far} m up {how} it, edges {edge} m apart"),
                        touched: (near < 0.1).then_some(until),
                        exact: gpu.exact_on_floor(radius, &casters, &line),
                        found: [0.0, 2.5].map(|angle| (angle, gpu.along(radius, &casters, angle))),
                    });
                }
            }
        }
    }
    scenes
}

/// The standard deviation of `lit`.
fn deviation(lit: &[f32]) -> f32 {
    let mean = lit.iter().sum::<f32>() / lit.len() as f32;
    (lit.iter().map(|l| (l - mean) * (l - mean)).sum::<f32>() / lit.len() as f32).sqrt()
}

/// Runs `test` where there is a GPU.
fn on_gpu(test: impl FnOnce(&Gpu)) {
    match Gpu::new() {
        Some(gpu) => test(&gpu),
        None => eprintln!("no GPU adapter: skipped"),
    }
}

/// The penumbra has the width the light's size gives it, and the light a
/// round source leaves across it: a plate 1 m up, seen from 2 m above it,
/// spreads its edge over 0.5 x 1 / 2 = 25 cm each way on the floor.
#[test]
fn a_softbox_shadow_is_as_wide_as_its_light_makes_it_gpu() {
    on_gpu(|gpu| {
        for (x, expected) in [(-0.35, 0.0), (0.0, 0.5), (0.125, 0.80), (-0.125, 0.20), (0.35, 1.0)] {
            let lit = gpu.mean_over_turns(&plate(1.0), x);
            assert!((lit - expected).abs() < 0.05, "at {x}: {lit}, not {expected}");
        }
    });
}

#[test]
fn a_softbox_shadow_is_crisp_where_things_touch_gpu() {
    on_gpu(|gpu| {
        // 10 cm up: a penumbra under 2 cm each way
        let (dark, lit) = (gpu.mean_over_turns(&plate(0.1), -0.05), gpu.mean_over_turns(&plate(0.1), 0.05));
        assert!(dark < 0.05 && lit > 0.95, "10 cm up: {dark} under the plate, {lit} beside it");
        // 3 cm up, a nose over a cheek: still a shadow
        let dark = gpu.mean_over_turns(&plate(0.03), -0.05);
        assert!(dark < 0.05, "3 cm up: {dark}");
    });
}

#[test]
fn a_softbox_shadow_has_no_bands_and_little_grain_gpu() {
    on_gpu(|gpu| {
        // across the penumbra, a point every 2 mm, the samples not turned
        for pair in gpu.across(&plate(1.0), -0.3, 0.3, 0.002).windows(2) {
            assert!((pair[1] - pair[0]).abs() < 0.04, "a step: {pair:?}");
        }
        // the same point under 64 turns
        let grain = gpu.deviation_over_turns(&plate(1.0), 0.0);
        assert!(grain < 0.03, "grain in the penumbra: {grain}");
        // a pole 5 cm wide, 1 m up: about a fifth of the light, without breaks
        let lit = gpu.mean_over_turns(&pole(0.05, 1.0), 0.0);
        assert!((lit - 0.81).abs() < 0.06, "under the pole: {lit}");
        let grain = gpu.deviation_over_turns(&pole(0.05, 1.0), 0.15);
        assert!(grain < 0.03, "grain beside the pole: {grain}");
    });
}

/// A surface does not shadow itself, however it is slanted to the light,
/// though the casters have no bias.
#[test]
fn a_surface_alone_is_lit_whole_by_a_softbox_gpu() {
    on_gpu(|gpu| {
        for degrees in [0.0, 30.0, 60.0, 75.0_f32] {
            let darkest = gpu.tilted_floor(degrees).into_iter().fold(1.0f32, f32::min);
            assert!(darkest > 0.999, "tilted by {degrees} degrees: {darkest}");
        }
    });
}

/// Where a skybox may be: far from the region's origin, where a coordinate is
/// held to a quarter of a millimetre only.
fn skybox(altitude: f32) -> Vec3 {
    Vec3::new(128.3, 77.7, altitude + 1.234)
}

/// A surface alone in a skybox, square, and the lamp over it.
struct Lone {
    name: String,
    centre: Vec3,
    /// Half its side (m).
    half: f32,
    normal: Vec3,
    /// The two ways it goes, square to each other.
    ways: [Vec3; 2],
    /// From its centre to the lamp, and how far that is.
    back: Vec3,
    distance: f32,
}

/// A floor drawn at random, one of 1938: its centre, how far the lamp is and by how
/// much it is slanted (radians), and half the side of the floor.
type Floor = (Vec3, f32, f32, f32);

/// Three of the 31 that go dark on a card without the step of a float that the
/// filter leaves between a surface and its caster (softbox_shadow.wgsl `digit`).
const FLOORS: [Floor; 3] = [
    (Vec3::new(134.54884, 92.99187, 2412.3313), 11.124265, 0.22016072, 20.569809),
    (Vec3::new(147.96349, 206.26357, 3431.5603), 11.595737, 0.41936925, 28.25109),
    (Vec3::new(238.14435, 184.67088, 3134.581), 8.322269, 0.40135735, 15.223655),
];

/// The eight that go dark, whole or in part, where the map's corners are placed with
/// each product and sum rounded, as the processor and a software adapter do. NVIDIA's
/// cards and Apple's GPUs fuse them, and light these whole; no other has been tried.
const FUSED: [Floor; 8] = [
    (Vec3::new(212.77753, 185.85278, 2603.525), 13.615559, 0.016131219, 17.534739),
    (Vec3::new(110.645645, 145.75269, 2763.996), 13.869761, 0.6731209, 3.169889),
    (Vec3::new(141.98116, 52.961735, 3732.1826), 11.800826, 0.5334849, 6.080271),
    (Vec3::new(224.18343, 139.48126, 3985.1104), 11.272323, 0.7333265, 7.15157),
    (Vec3::new(45.035526, 223.06702, 2805.6323), 9.314296, 0.20045497, 29.28085),
    (Vec3::new(141.19395, 41.371315, 3618.761), 10.49546, 0.2894037, 12.346594),
    (Vec3::new(44.206123, 13.378098, 2105.5486), 11.408587, 0.10234745, 20.973995),
    (Vec3::new(149.91724, 240.35088, 3791.8035), 13.200201, 0.58649904, 20.816101),
];

/// A surface alone is lit whole in a skybox too, thousands of metres up, where
/// the world's coordinates leave few digits to the depths compared: a floor
/// and a wall, the lamp square to them or slanted, from close and from far, then
/// [`FLOORS`], and on a card [`FUSED`].
#[test]
fn a_surface_alone_is_lit_whole_by_a_softbox_in_a_skybox_gpu() {
    let fused: &[Floor] = if crate::test_gpu::software() { &[] } else { &FUSED };
    on_gpu(|gpu| {
        let mut surfaces = Vec::new();
        // (at 1616 m, slanted by 45 degrees, the depths are just past a power of
        // two, where the steps between two floats are the widest for their size)
        for (altitude, distance) in [1000.0, 1616.4, 2500.0, 4000.0_f32]
            .into_iter()
            .flat_map(|a| [4.0, 6.0, 8.0, 10.0, 14.0_f32].into_iter().map(move |d| (a, d)))
        {
            for (name, normal, along) in [
                ("floor", Vec3::Z, Vec3::new(0.6, 0.8, 0.0)),
                ("wall", Vec3::X, Vec3::new(0.0, 0.6, 0.8)),
            ] {
                for degrees in [0.0, 45.0, 60.0_f32] {
                    let across = normal.cross(along);
                    surfaces.push(Lone {
                        name: format!("{name} {altitude} m up, {distance} m away, slanted by {degrees}"),
                        centre: skybox(altitude),
                        half: 20.0,
                        normal,
                        ways: [across, along],
                        back: Quat::from_axis_angle(across, -degrees.to_radians()) * normal,
                        distance,
                    });
                }
            }
        }
        let along = Vec3::Z.cross(Vec3::new(0.3, 0.5, 0.81)).normalize();
        surfaces.extend(FLOORS.iter().chain(fused).map(|&(centre, distance, slant, half)| Lone {
            name: format!("floor {centre}, {distance} m away, slanted by {slant} radians"),
            centre,
            half,
            normal: Vec3::Z,
            ways: [Vec3::Z.cross(along), along],
            back: Vec3::Z * slant.cos() + along * slant.sin(),
            distance,
        }));
        let mut failed = Vec::new();
        for surface in &surfaces {
            let (centre, half, [a, b]) = (surface.centre, surface.half, surface.ways);
            let m = lamp_at(
                centre + surface.back * surface.distance,
                Quat::from_rotation_arc(Vec3::NEG_Z, -surface.back),
            );
            let casters = quad(centre - a * half - b * half, a * 2.0 * half, b * 2.0 * half);
            let wide = (0.7 * surface.distance).min(half);
            // steps that share nothing with the texels
            let points: Vec<(Vec3, f32)> = (0..4000)
                .map(|i| {
                    let i = i as f32;
                    let (u, v) = ((i * 0.754_877_7).fract() - 0.5, (i * 0.569_840_3).fract() - 0.5);
                    (centre + a * u * wide + b * v * wide, (i * 0.618_034).fract())
                })
                .collect();
            let lit = gpu.light_from(m, LIGHT, &casters, surface.normal, &points);
            let dark = lit.iter().filter(|l| **l < 0.98).count();
            let darkest = lit.iter().copied().fold(1.0f32, f32::min);
            if dark > 0 {
                failed.push(format!("{}: {dark} of 4000, darkest {darkest}", surface.name));
            }
        }
        assert!(failed.is_empty(), "dark points:\n{}", failed.join("\n"));
    });
}

/// What touches still casts its shadow in a skybox: the plate 3 cm up and the
/// one 10 cm up of `a_softbox_shadow_is_crisp_where_things_touch_gpu`.
#[test]
fn a_softbox_shadow_is_crisp_where_things_touch_in_a_skybox_gpu() {
    on_gpu(|gpu| {
        for altitude in [1000.0, 2500.0, 4000.0_f32] {
            let light = |height: f32, x: f32| gpu.under_plate(altitude, 3.0, height, x);
            let (low, dark, lit) = (light(0.03, -0.05), light(0.1, -0.05), light(0.1, 0.05));
            assert!(low < 0.05, "{altitude} m up, a plate at 3 cm: {low} under it");
            assert!(
                dark < 0.05 && lit > 0.95,
                "{altitude} m up, a plate at 10 cm: {dark} under it, {lit} beside it"
            );
        }
    });
}

/// What the filter pays for a clean floor in a skybox: what stands within a step
/// of a 32-bit float of the floor, in the lamp's map, is no caster, and that is
/// more centimetres the farther the lamp is. A plate 3 cm up casts nothing; one as
/// high as the second height casts its shadow whole. In between, the order in which
/// a card rounds the clip z decides: at 8 cm in the last scene, an NVIDIA card has
/// no shadow, and an Apple GPU a whole one (as does the NVIDIA card with the product
/// and the sum of the clip z fused).
#[test]
fn a_low_contact_shadow_is_lost_far_from_the_lamp_in_a_skybox_gpu() {
    on_gpu(|gpu| {
        for (altitude, distance, lost, kept) in [
            (2500.0, 6.0, 0.03, 0.05),
            (4000.0, 10.0, 0.03, 0.08),
            (2040.0, 14.0, 0.03, 0.12_f32),
        ] {
            let (none, whole) = (
                gpu.under_plate(altitude, distance, lost, -0.05),
                gpu.under_plate(altitude, distance, kept, -0.05),
            );
            assert!(
                none > 0.95 && whole < 0.05,
                "{altitude} m up, {distance} m from the lamp: {none} under a plate at {lost} m, {whole} at {kept} m"
            );
        }
    });
}

/// The edge of a shadow on a slanted floor is as light as on a flat one: each
/// sample is compared with the floor's own plane where it falls, or the floor
/// uphill of the point would count as its caster. A surface alone does not
/// show it: none of its texels brings a shadow to the point, so no sample is
/// compared.
#[test]
fn a_softbox_shadow_keeps_its_edge_on_a_slanted_floor_gpu() {
    on_gpu(|gpu| {
        for degrees in [30.0, 60.0, 75.0_f32] {
            let tilt = Quat::from_rotation_x(degrees.to_radians());
            let (a, b, n) = (tilt * Vec3::X, tilt * Vec3::Y, tilt * Vec3::Z);
            let mut casters = quad(-2.0 * a - 1.5 * b, 4.0 * a, 3.0 * b).to_vec();
            // 1.6 m up over the half where x < 0: above the floor's high end
            casters.extend(quad(Vec3::new(-10.0, -10.0, 1.6), Vec3::X * 10.0, Vec3::Y * 20.0));
            let points: Vec<(Vec3, f32)> = (0..TURNS).map(|i| (Vec3::ZERO, i as f32 / TURNS as f32)).collect();
            let lit = gpu.light(&casters, n, &points).iter().sum::<f32>() / TURNS as f32;
            assert!((lit - 0.5).abs() < 0.05, "tilted by {degrees} degrees: {lit}, not 0.5");
        }
    });
}

/// A caster counts only where the light's size brings its shadow to the
/// point: one far above, found by the search but too far to shade the point,
/// does not widen the edge of one that touches.
#[test]
fn a_caster_far_above_does_not_blur_a_shadow_that_touches_gpu() {
    on_gpu(|gpu| {
        let mut casters = plate(0.1);
        // a roof 1 m up, open over x and y within 0.25: the lamp sees its rim
        // at 0.375 on the floor, where the search meets it, but past, from the
        // points read, the 0.25 m its shadow spreads. All round, so that
        // enough of the samples find it to show in the width if it counted.
        casters.extend(quad(Vec3::new(0.25, -10.0, 1.0), Vec3::X * 9.75, Vec3::Y * 20.0));
        casters.extend(quad(Vec3::new(-10.0, -10.0, 1.0), Vec3::X * 9.75, Vec3::Y * 20.0));
        casters.extend(quad(Vec3::new(-0.25, 0.25, 1.0), Vec3::X * 0.5, Vec3::Y * 9.75));
        casters.extend(quad(Vec3::new(-0.25, -10.0, 1.0), Vec3::X * 0.5, Vec3::Y * 9.75));
        let (dark, lit) = (gpu.mean_over_turns(&casters, -0.05), gpu.mean_over_turns(&casters, 0.05));
        assert!(
            dark < 0.05 && lit > 0.95,
            "under a far caster: {dark} under the plate, {lit} beside it"
        );
    });
}

/// The samples turn with the pixel of the whole photo, so that the grain of
/// two tiles is that of the photo drawn in one.
#[test]
fn a_photo_tile_turns_its_samples_as_the_whole_photo_gpu() {
    use crate::blend_tests::{evaluate, frame_accessors, shader_function};
    let common = crate::common_wgsl().replace("\r\n", "\n");
    let source = String::from("struct Frame{photo:vec4<f32>,screen:vec4<f32>}\nvar<private> frame:Frame;\n")
        + &frame_accessors(&common, &["frame_photo"])
        + &shader_function(&common, "photo_pixel", &[])
        + "fn rule(v:vec4<f32>)->f32 {frame.photo=vec4<f32>(v.x); frame.screen=vec4<f32>(640.0,360.0,1.0/640.0,1.0/360.0);
let p=photo_pixel(vec2<f32>(10.5,20.5)); return select(p.x,p.y,v.y>0.0);}";
    // the middle tile of nine, then no tile
    let third = 1.0 / 3.0;
    let inputs = [
        [third, 0.0, 0.0, 0.0],
        [third, 1.0, 0.0, 0.0],
        [0.0, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
    ];
    let Some(values) = evaluate(&source, &inputs) else { return };
    assert_eq!(values, [650.5, 380.5, 10.5, 20.5]);
}

/// The softbox's filter takes the normal of the face the fragment is on,
/// turned to the side of the shading normal, and the shading normal where the
/// face is not known.
#[test]
fn a_softbox_shadow_takes_the_face_on_the_side_of_the_normal_gpu() {
    use crate::blend_tests::{evaluate, shader_function};
    let common = crate::common_wgsl().replace("\r\n", "\n");
    let source = String::from("var<private> shadow_face:vec3<f32>;\n")
        + &shader_function(&common, "softbox_face", &[])
        + "fn rule(v:vec4<f32>)->f32 {shadow_face=v.xyz; return dot(softbox_face(vec3<f32>(0.0,0.0,1.0)),vec3<f32>(100.0,10.0,1.0));}";
    // not known; on the normal's side; away from it (`shadow_face` points
    // from the camera)
    let inputs = [[0.0, 0.0, 0.0, 0.0], [0.6, 0.0, 0.8, 0.0], [-0.6, 0.0, -0.8, 0.0]];
    let Some(values) = evaluate(&source, &inputs) else { return };
    for (value, expected) in values.iter().zip([1.0, 60.8, 60.8]) {
        assert!((value - expected).abs() < 1e-3, "{values:?}");
    }
}

/// The plane of that filter is the face's where the middle of the light is over it
/// by two lifts, else the one it is higher over of that and the mesh's smooth one,
/// never a normal map's, and none if it is over neither. It lifts the point by
/// half that height at most.
#[test]
fn a_softbox_shadow_takes_a_plane_that_faces_the_light_gpu() {
    use crate::blend_tests::{evaluate, shader_function};
    let common = crate::common_wgsl().replace("\r\n", "\n");
    // the light straight up; the face leans to -x and the mesh to +x, by the
    // heights given: over 0, towards the light. `v.z`: as seen from behind
    let filter = crate::softbox_shadow_wgsl().replace("\r\n", "\n");
    let lift = filter.lines().find(|line| line.starts_with("const SOFTBOX_LIFT:"));
    let choice = String::from("var<private> shadow_face:vec3<f32>;\nvar<private> shadow_smooth:vec3<f32>;\n")
        + lift.expect("the lift of the filter")
        + &shader_function(&common, "softbox_face", &[])
        + &shader_function(&common, "softbox_plane", &[]);
    let source = choice.clone()
        + "fn rule(v:vec4<f32>)->f32 {
shadow_face=v.z*normalize(vec3<f32>(-1.0,2.0,v.x)); shadow_smooth=v.w*normalize(vec3<f32>(1.0,2.0,v.y));
let bumped=normalize(vec3<f32>(0.3,2.0,0.4));
let plane=softbox_plane(bumped,vec3<f32>(0.0,0.0,3.0)); return select(sign(plane.x),9.0,abs(plane.x-bumped.x)<1e-4);}";
    let inputs = [
        // the face's, whatever the mesh's; the mesh's; none
        [0.2, 0.3, 1.0, 1.0],
        [0.2, -0.3, 1.0, 1.0],
        [-0.2, 0.3, 1.0, 1.0],
        [-0.2, -0.3, 1.0, 1.0],
        // `shadow_face` from the other side, then the mesh's normal too
        [-0.2, 0.3, -1.0, 1.0],
        [-0.2, 0.3, 1.0, -1.0],
        // the light a millimetre over the face's plane, then over the mesh's
        [0.001, 0.3, 1.0, 1.0],
        [0.3, 0.001, 1.0, 1.0],
    ];
    let Some(values) = evaluate(&source, &inputs) else { return };
    assert_eq!(values, [-1.0, -1.0, 1.0, 0.0, 1.0, 1.0, 1.0, -1.0]);

    // the light 3 m away, `v.x` metres over the plane: the lift is of 1 cm
    let source = choice
        + "fn rule(v:vec4<f32>)->f32 {
shadow_face=normalize(vec3<f32>(-1.0,0.0,v.x/3.0)); shadow_smooth=shadow_face;
return length(softbox_plane(shadow_face,vec3<f32>(0.0,0.0,3.0)));}";
    let heights = [1.0, 0.02, 0.01, 0.001, 0.0, -1.0];
    let Some(lifts) = evaluate(&source, &heights.map(|height| [height, 0.0, 0.0, 0.0])) else {
        return;
    };
    for (lift, expected) in lifts.iter().zip([1.0, 1.0, 0.5, 0.05, 0.0, 0.0]) {
        assert!((lift - expected).abs() < 1e-2, "{lifts:?}");
    }
}

/// A caster close above what it shades (a head over a shoulder): its penumbra
/// is a few centimetres, and whether a pixel finds it must not depend on how
/// its samples are turned, or the edge is dotted.
#[test]
fn a_softbox_shadow_has_little_grain_near_a_caster_close_above_gpu() {
    on_gpu(|gpu| {
        for (radius, height, angle) in [0.5, 1.0].into_iter().flat_map(|r| {
            [0.03, 0.1, 0.2]
                .into_iter()
                .flat_map(move |h| [0.0, 2.5].into_iter().map(move |a| (r, h, a)))
        }) {
            let (grain, x) = gpu.worst_grain(radius, &plate(height), angle);
            assert!(grain < 0.03, "radius {radius}, {height} m up, turned {angle}: grain {grain} at {x}");
        }
    });
}

/// Two casters of different heights whose penumbras meet: the far one, only
/// just within the light's reach of a point, must not widen the blur of the
/// near one's edge for some pixels and not for their neighbours.
#[test]
fn a_softbox_shadow_has_little_grain_under_two_casters_gpu() {
    on_gpu(|gpu| {
        for radius in [0.5, 1.0_f32] {
            for (near, far) in [(0.05, 1.0), (0.2, 1.0), (0.2, 1.5), (0.5, 2.0_f32)] {
                // where the far one's edge is over the floor, in shares of
                // the light's reach past the near one's
                for gap in [0.6, 0.9, 1.0_f32] {
                    let mut casters = plate(near);
                    let edge = gap * radius * (3.0 - far) / 3.0;
                    casters.extend(quad(Vec3::new(edge, -10.0, far), Vec3::X * 9.0, Vec3::Y * 20.0));
                    for angle in [0.0, 2.5] {
                        let (grain, x) = gpu.worst_grain(radius, &casters, angle);
                        assert!(
                            grain < 0.03,
                            "radius {radius}, {near} m and {far} m up, {gap}, turned {angle}: grain {grain} at {x}"
                        );
                    }
                }
            }
        }
    });
}

/// The exact light the tests below measure against, first on a plate alone: its
/// penumbra is worked out by hand (a chord of the light's disc).
#[test]
fn the_exact_light_of_a_plate_is_a_part_of_the_disc_gpu() {
    on_gpu(|gpu| {
        for (x, expected) in [(-0.35, 0.0), (0.0, 0.5), (0.125, 0.80), (-0.125, 0.20), (0.35, 1.0)] {
            let lit = gpu.exact_on_floor(LIGHT, &plate(1.0), &[Vec3::new(x, 0.0, 0.0)])[0];
            assert!((lit - expected).abs() < 0.01, "at {x}: {lit}, not {expected}");
        }
    });
}

/// Where a second caster comes within the light's reach, the light must not
/// jump: from one point to the next, 2 mm on, it changes as the exact light
/// does.
#[test]
fn a_softbox_shadow_has_no_step_where_a_second_caster_comes_in_gpu() {
    on_gpu(|gpu| {
        let mut worst = (0.0f32, String::new());
        for scene in two_casters(gpu) {
            for (angle, lit) in &scene.found {
                for (i, (lit, exact)) in ALONG.zip(lit.windows(2).zip(scene.exact.windows(2))) {
                    let step = (lit[1] - lit[0]).abs() - (exact[1] - exact[0]).abs();
                    if step > worst.0 {
                        let x = along(i).x;
                        worst = (step, format!("{}, turned {angle}, at {x}: {lit:?}, exactly {exact:?}", scene.name));
                    }
                }
            }
        }
        assert!(worst.0 < 0.04, "a step of {}: {}", worst.0, worst.1);
    });
}

/// Under two casters the light is near the exact one, and none leaks under a
/// caster that touches beside the edge of a far one.
#[test]
fn a_softbox_shadow_stays_near_the_real_one_under_two_casters_gpu() {
    on_gpu(|gpu| {
        let (mut worst, mut leak, mut sum, mut count) = ((0.0f32, String::new()), (0.0f32, String::new()), 0.0f32, 0);
        for scene in two_casters(gpu) {
            for (angle, lit) in &scene.found {
                for (i, (lit, exact)) in ALONG.zip(lit.iter().zip(&scene.exact)) {
                    let (x, error) = (along(i).x, (lit - exact).abs());
                    sum += error;
                    count += 1;
                    let at = || format!("{}, turned {angle}, at {x}: {lit}, exactly {exact}", scene.name);
                    if error > worst.0 {
                        worst = (error, at());
                    }
                    if scene.touched.is_some_and(|until| x < until) && lit - exact > leak.0 {
                        leak = (lit - exact, at());
                    }
                }
            }
        }
        let mean = sum / count as f32;
        assert!(worst.0 < 0.05, "an error of {}: {}", worst.0, worst.1);
        assert!(mean < 0.003, "a mean error of {mean}");
        assert!(leak.0 < 0.03, "a leak of {}: {}", leak.0, leak.1);
    });
}

/// A low caster beside the point and out of its reach, a fold of the surface
/// itself, blocks nothing. So narrow that the search misses it, it is met by
/// the first read of a few pixels alone, in reads spaced for a far caster: it
/// must not dot the penumbra.
#[test]
fn a_low_caster_out_of_reach_leaves_no_dots_gpu() {
    on_gpu(|gpu| {
        for radius in [0.5, 1.0] {
            for away in [0.03, 0.06, 0.12] {
                // 2 cm wide, 3 cm up, beside the edge of a far one's shadow
                let mut casters = strip(0.03, -away - 0.02, -away);
                casters.extend(quad(Vec3::new(0.35, -10.0, 1.0), Vec3::X * 9.0, Vec3::Y * 20.0));
                let points: Vec<(Vec3, f32)> = (0..=10)
                    .flat_map(|x| (0..TURNS).map(move |i| (Vec3::new(x as f32 * 0.01, 0.0, 0.0), i as f32 / TURNS as f32)))
                    .collect();
                let lit = gpu.light_of(radius, &casters, Vec3::Z, &points);
                for (at, lit) in points.chunks(TURNS).zip(lit.chunks(TURNS)) {
                    let mean = lit.iter().sum::<f32>() / TURNS as f32;
                    let dot = lit.iter().map(|l| (l - mean).abs()).fold(0.0, f32::max);
                    let x = at[0].0.x;
                    assert!(dot < 0.05, "radius {radius}, {away} m away, at {x}: a dot of {dot} in {mean}");
                }
            }
        }
    });
}

/// Two casters side by side, `near` and `far` metres up, with `gap` metres of
/// floor between their edges as the lamp sees them (an overlap below 0).
fn side_by_side(near: f32, far: f32, gap: f32) -> Vec<Vec3> {
    let mut casters = plate(near);
    let edge = on_texel(gap * (3.0 - far) / 3.0, far);
    casters.extend(quad(Vec3::new(edge, -10.0, far), Vec3::X * 9.0, Vec3::Y * 20.0));
    casters
}

/// The heights of a low caster and a high one (m), of the tests below.
const PAIRS: [(f32, f32); 4] = [(0.05, 1.0), (0.2, 1.0), (0.2, 1.5), (0.5, 2.0)];

/// Two casters side by side with little floor to be seen between them: what
/// comes out from under the high one by that gap is lit, and every pixel must
/// find the gap, or those that miss it dot the shadow.
#[test]
fn a_softbox_shadow_finds_the_gap_between_two_close_edges_gpu() {
    on_gpu(|gpu| {
        let mut worst = Worst::default();
        for radius in [0.5, 1.0_f32] {
            for (near, far) in PAIRS {
                for gap in [0.01, 0.02, 0.03, 0.05, 0.08, 0.1, 0.15_f32] {
                    let name = format!("radius {radius}, {near} m and {far} m up, {gap} m between them");
                    worst.add(&name, &gpu.places(radius, &side_by_side(near, far, gap), -0.4, 1.0));
                }
            }
        }
        worst.check(0.03, 0.04, 0.03);
    });
}

/// A caster nearer the light than a third of the way, as a subject a metre
/// from its softbox with the backdrop two or three metres behind: a penumbra
/// metres wide, neither cut off nor dotted.
#[test]
fn a_softbox_shadow_is_whole_under_a_caster_close_to_the_light_gpu() {
    on_gpu(|gpu| {
        let mut worst = Worst::default();
        for radius in [0.5, 1.0_f32] {
            for height in [2.2, 2.4_f32] {
                let name = format!("radius {radius}, {height} m up");
                worst.add(&name, &gpu.places(radius, &plate(height), -2.4, 2.4));
                for near in [0.05, 0.2] {
                    let name = format!("{name}, beside one {near} m up");
                    worst.add(&name, &gpu.places(radius, &side_by_side(near, height, 0.3), -0.4, 2.4));
                }
            }
        }
        worst.check(0.03, 0.03, 0.03);
    });
}

/// Where the high one of two casters side by side hides the edge of the low
/// one, the map does not tell whether the low one goes on under it. The filter
/// takes it that it does, or a caster that touches would leak: the light is
/// then up to a half too dark, never lighter than it should be, and even.
#[test]
fn a_softbox_shadow_is_too_dark_where_two_edges_overlap_gpu() {
    on_gpu(|gpu| {
        let mut worst = Worst::default();
        for radius in [0.5, 1.0_f32] {
            for (near, far) in PAIRS {
                for overlap in [0.0, 0.005, 0.02, 0.05_f32] {
                    let name = format!("radius {radius}, {near} m and {far} m up, {overlap} m of overlap");
                    worst.add(&name, &gpu.places(radius, &side_by_side(near, far, -overlap), -0.4, 1.0));
                }
            }
        }
        worst.check(0.03, 0.03, 0.5);
    });
}

/// An arm in front of a torso hides the edge of it from the lamp, and two things
/// are lost at once. Beside the arm, the light that passes between them: too
/// dark, for the reason of the test above, but less and over a wider band.
/// Farther back, inside the shadow, what the hidden edge of the torso stops: the
/// rays that come out from under the arm over the floor are lit. How much of
/// each over the whole floor, and how wide in x, so that it is known: the nearer
/// the arm is to the light, the more.
#[test]
fn a_softbox_shadow_errs_beside_an_arm_that_hides_the_edge_of_a_torso_gpu() {
    on_gpu(|gpu| {
        // every 2 cm of x in a row, a row every 12 cm of y: the scene is the same
        // on both sides of y = 0, where the rows of one are between the other's
        const ROW: usize = 160;
        let floor: Vec<Vec3> = (0..22)
            .flat_map(|j| (0..ROW).map(move |i| Vec3::new(-2.0 + 0.02 * i as f32, -1.3 + 0.12 * j as f32, 0.0)))
            .collect();
        // the most grain, then the most too light and too dark, each with the
        // centimetres in a row where it is more than 0.03
        for (radius, height, grain, (light, light_cm), (dark, dark_cm)) in [
            (0.5, 1.2, 0.03, (0.34, 56), (0.07, 10)),
            (0.5, 1.4, 0.035, (0.39, 60), (0.14, 22)),
            (0.5, 1.6, 0.05, (0.43, 58), (0.2, 36)),
            (0.5, 1.8, 0.04, (0.47, 58), (0.23, 54)),
            (1.0, 1.2, 0.03, (0.37, 72), (0.11, 34)),
            (1.0, 1.4, 0.04, (0.42, 70), (0.155, 50)),
            (1.0, 1.6, 0.045, (0.45, 70), (0.185, 70)),
            (1.0, 1.8, 0.05, (0.48, 72), (0.2, 92)),
        ] {
            let places = gpu.read(radius, &arm_over_torso(height), &floor);
            let widest = |off: fn(&Place) -> f32| {
                let stretches = places.chunks(ROW).flat_map(|row| row.split(|place| off(place) <= 0.03));
                2 * stretches.map(<[Place]>::len).max().unwrap_or(0)
            };
            let (over, under) = (widest(|place| place.lit - place.exact), widest(|place| place.exact - place.lit));
            let name = format!("radius {radius}, an arm {height} m up");
            assert!(
                over <= light_cm && under <= dark_cm,
                "{name}: too light over {over} cm, too dark over {under} cm"
            );
            let mut worst = Worst::default();
            worst.add(&name, &places);
            worst.check(grain, light, dark);
        }
    });
}

/// A thin caster over a wide one whose edge shows beside it: the search meets
/// the thin one in every pixel or nearly, and there is no more grain than under
/// a wide one. The wide one is a solid whose far sides are not in the map: too
/// light right behind it, as in the test of a post. Here so that it is known.
#[test]
fn a_softbox_shadow_has_little_grain_under_a_thin_caster_gpu() {
    on_gpu(|gpu| {
        let mut worst = Worst::default();
        for radius in [0.5, 1.0_f32] {
            let mut casters = block(Vec3::new(-0.5, -2.0, 0.6), Vec3::new(0.0, 2.0, 0.85));
            casters.extend(block(Vec3::new(0.012, -2.0, 1.2), Vec3::new(0.1, 2.0, 1.3)));
            worst.add(&format!("radius {radius}"), &gpu.places(radius, &casters, -0.8, 0.8));
        }
        worst.check(0.03, 0.15, 0.03);
    });
}

/// Right behind a post that stands on the floor: its sides turned from the lamp
/// are not in the map, and the light that they stop is let through. How much
/// too light the foot of its shadow is, so that it is known: nothing with a
/// softbox of 30 cm, a third of the light with one of 1 m, a half with one of
/// 2 m.
#[test]
fn a_softbox_shadow_is_too_light_at_the_foot_of_a_post_gpu() {
    on_gpu(|gpu| {
        for (radius, grain, light) in [(0.15, 0.01, 0.02), (0.5, 0.03, 0.33), (1.0, 0.05, 0.5)] {
            let mut worst = Worst::default();
            for (away, height) in [(0.1, 1.7), (0.1, 1.0), (1.0, 1.7), (1.0, 1.0_f32)] {
                // 30 cm wide, its near side `away` from under the lamp
                let post = block(Vec3::new(away, -0.15, 0.0), Vec3::new(away + 0.3, 0.15, height));
                let behind = away + 0.3;
                let name = format!("radius {radius}, a post {height} m high, {away} m from under the lamp");
                worst.add(&name, &gpu.places(radius, &post, behind + 0.01, behind + 0.6));
            }
            worst.check(grain, light, 0.03);
        }
    });
}

/// An arm in the light, alone or over a torso, a thin stand and a pole: a pixel
/// whose search misses it is lit whole, a white dot in the shadow. The deviation
/// hides a few strong dots in many even pixels, so they are counted: the pixels
/// more than 5 % of the light off the mean of all the turns, in a thousand, over
/// a floor of 1.6 m by 1.6 m, or 2.4 m by 2.4 m for what is so near the light
/// that its shadow is wider than the first.
#[test]
fn a_softbox_shadow_has_few_dots_under_thin_casters_gpu() {
    on_gpu(|gpu| {
        let arm = |height: f32, half: f32, width: f32| block(Vec3::new(-0.3 - width, -half, height), Vec3::new(-0.3, half, height + 0.08));
        let mut over_torso = arm(1.2, 0.3, 0.08);
        over_torso.extend(block(Vec3::new(-0.8, -0.3, 0.6), Vec3::new(-0.4, 0.3, 0.85)));
        // the first place of each floor, and how many follow it each way: the half
        // of it before y = 0, the scenes being the same on both sides
        let (near, wide) = ((Vec3::new(-0.6, -0.8, 0.0), [40, 20]), (Vec3::new(-1.6, -1.2, 0.0), [60, 30]));
        let scenes = [
            ("an arm 0.4 m up", arm(0.4, 0.3, 0.08), near),
            ("an arm 0.8 m up", arm(0.8, 0.3, 0.08), near),
            ("an arm 1.2 m up", arm(1.2, 0.3, 0.08), near),
            ("an arm 1.4 m up", arm(1.4, 0.3, 0.08), wide),
            ("an arm 1.6 m up", arm(1.6, 0.3, 0.08), wide),
            ("an arm 1.8 m up", arm(1.8, 0.3, 0.08), wide),
            ("an arm 2.0 m up", arm(2.0, 0.3, 0.08), wide),
            ("an arm over a torso", over_torso, near),
            ("a stand 4 cm wide", arm(1.0, 1.0, 0.04), near),
            ("a pole 5 cm wide 1.8 m up", arm(1.8, 1.0, 0.05), wide),
        ];
        // (the larger the light, the more reads the search has: a size between is
        // here too)
        let mut rates = Vec::new();
        for radius in [0.5, 0.75, 1.0] {
            for (name, casters, floor) in &scenes {
                let rate = gpu.dots(radius, casters, *floor);
                rates.push((rate, format!("radius {radius}, {name}: {rate}")));
            }
        }
        let list: Vec<&str> = rates.iter().map(|(_, text)| text.as_str()).collect();
        assert!(
            rates.iter().all(|(rate, _)| *rate < 1.0),
            "dots in a thousand:\n{}",
            list.join("\n")
        );
    });
}

/// Where the reads are too few: an arm over a torso, both in the way of a pixel,
/// which has its reads to share between two heights; an arm four fifths of the
/// way to the light; a row of slats, whose edges are closer together than the
/// reads of the filter. The dots left, counted as in the test above, so that
/// they are known: a change that adds to them fails.
#[test]
fn a_softbox_shadow_has_some_dots_under_layers_and_rows_of_thin_casters_gpu() {
    on_gpu(|gpu| {
        let slats: Vec<Vec3> = (0..8)
            .map(|i| -0.4 + 0.1 * i as f32)
            .flat_map(|x| block(Vec3::new(x, -0.5, 1.5), Vec3::new(x + 0.04, 0.5, 1.54)))
            .collect();
        let near_light = block(Vec3::new(-0.38, -0.3, 2.4), Vec3::new(-0.3, 0.3, 2.48));
        // (the whole floors here: the limits are close to what is found)
        let wide = (Vec3::new(-1.6, -1.2, 0.0), [60, 60]);
        let mut failed = Vec::new();
        // the most dots in a thousand with a softbox of 1 m, 1.5 m and 2 m
        for (name, casters, floor, most) in [
            ("an arm 1.4 m up over a torso", arm_over_torso(1.4), wide, [0.5, 1.0, 2.3]),
            ("an arm 1.6 m up over a torso", arm_over_torso(1.6), wide, [1.8, 3.4, 8.5]),
            ("an arm 1.8 m up over a torso", arm_over_torso(1.8), wide, [3.9, 9.8, 18.5]),
            ("an arm 2.0 m up over a torso", arm_over_torso(2.0), wide, [9.8, 16.3, 35.5]),
            ("an arm 2.4 m up", near_light, wide, [8.3, 1.0, 1.0]),
            (
                "eight slats 4 cm wide 1.5 m up",
                slats,
                (Vec3::new(-0.6, -0.6, 0.0), [30, 30]),
                [16.5, 49.0, 128.0],
            ),
        ] {
            let rates = [0.5, 0.75, 1.0].map(|radius| gpu.dots(radius, &casters, floor));
            if rates.iter().zip(most).any(|(rate, most)| *rate > most) {
                failed.push(format!("{name}: {rates:?}, {most:?} at most"));
            }
        }
        assert!(
            failed.is_empty(),
            "dots in a thousand with 1 m, 1.5 m and 2 m:\n{}",
            failed.join("\n")
        );
    });
}

/// A round body of few triangles, as a sphere prim: `around` sides, half as many
/// from pole to pole, and its poles off every axis.
struct RoundBody {
    /// The corners of each triangle.
    triangles: Vec<[Vec3; 3]>,
    centre: Vec3,
}

impl RoundBody {
    fn new(centre: Vec3, radius: f32, around: usize) -> RoundBody {
        let rows = around / 2;
        let tilt = Quat::from_rotation_x(0.3);
        let at = |i: usize, j: usize| {
            let (down, about) = (
                std::f32::consts::PI * j as f32 / rows as f32,
                std::f32::consts::TAU * (i % around) as f32 / around as f32 + 0.2,
            );
            let way = Vec3::new(down.sin() * about.cos(), down.sin() * about.sin(), down.cos());
            centre + radius * (tilt * way)
        };
        let triangles = (0..rows)
            .flat_map(|j| (0..around).map(move |i| (i, j)))
            .flat_map(|(i, j)| {
                let (a, b, c, d) = (at(i, j), at(i, j + 1), at(i + 1, j + 1), at(i + 1, j));
                [[a, b, c], [a, c, d]]
            })
            // (the poles: a side of no length)
            .filter(|[a, b, c]| (*b - *a).cross(*c - *a).length() > 1e-6)
            .collect();
        RoundBody { triangles, centre }
    }

    /// The normal of the triangle `k`, and the body's smooth one at `at` on it.
    fn normals(&self, k: usize, at: Vec3) -> [Vec3; 2] {
        let [a, b, c] = self.triangles[k];
        let face = (b - a).cross(c - a);
        let area = face.length();
        let part = |p: Vec3, q: Vec3| (p - at).cross(q - at).length() / area;
        let way = |p: Vec3| (p - self.centre).normalize();
        let smooth = part(b, c) * way(a) + part(c, a) * way(b) + part(a, b) * way(c);
        let face = face / area;
        [face * face.dot(a - self.centre).signum(), smooth.normalize()]
    }

    /// A net of places over the triangles, `fine` along each side, with their
    /// normals.
    fn places(&self, fine: usize) -> impl Iterator<Item = (Vec3, [Vec3; 2])> + '_ {
        let part = move |i: usize| (i as f32 + 0.33) / fine as f32;
        self.triangles.iter().enumerate().flat_map(move |(k, [a, b, c])| {
            (0..fine)
                .flat_map(move |i| (0..fine - i).map(move |j| (part(i), part(j))))
                .map(move |(u, v)| *a + u * (*b - *a) + v * (*c - *a))
                .map(move |at| (at, self.normals(k, at)))
        })
    }

    fn corners(&self) -> Vec<Vec3> {
        self.triangles.iter().flatten().copied().collect()
    }
}

/// The mean of the filter over the turns at places of a mesh.
fn mean_on_mesh(gpu: &Gpu, radius: f32, casters: &[Vec3], places: &[(Vec3, [Vec3; 2])]) -> Vec<f32> {
    mean_over(TURNS, gpu, radius, casters, places)
}

/// The same over `count` turns.
fn mean_over(count: usize, gpu: &Gpu, radius: f32, casters: &[Vec3], places: &[(Vec3, [Vec3; 2])]) -> Vec<f32> {
    let turns = || (0..count).map(|turn| turn as f32 / count as f32);
    let points: Vec<(Vec3, f32)> = places.iter().flat_map(|(at, _)| turns().map(move |turn| (*at, turn))).collect();
    let faces: Vec<[Vec3; 2]> = places.iter().flat_map(|(_, normals)| turns().map(move |_| *normals)).collect();
    let lit = gpu.light_on_mesh(radius, casters, &points, &faces);
    lit.chunks(count).map(|lit| lit.iter().sum::<f32>() / count as f32).collect()
}

/// What the lamp's light shares out over a surface of normal `n`.
fn lamp_on(at: Vec3, n: Vec3) -> f32 {
    n.dot((APEX - at).normalize())
}

/// Along the edge of a softbox's light on a round body, its triangles do not
/// show: some are turned from the lamp while the smooth normal, which lights
/// them, still faces it. Both sides of every edge between two triangles have the
/// same share of the light, nothing being in its way but the body. It is the
/// whole of it from 15 sides on. The triangles of 9 sides are so large that such
/// a body does hide the lamp from their far ends: darker there, but by degrees.
#[test]
fn a_coarse_round_body_shows_no_triangles_at_the_edge_of_the_light_gpu() {
    on_gpu(|gpu| {
        let mut found = Vec::new();
        for (radius, around) in [0.5, 1.0].into_iter().flat_map(|r| [9, 15, 24].into_iter().map(move |a| (r, a))) {
            let body = RoundBody::new(Vec3::new(-0.5, 0.0, 1.5), 0.4, around);
            // three places along each edge, 4 mm to each side of it
            let mut sides: std::collections::HashMap<[[i32; 3]; 2], Vec<(usize, [Vec3; 3])>> = Default::default();
            let key = |p: Vec3| (p * 1e5).round().as_ivec3().to_array();
            for (k, t) in body.triangles.iter().enumerate() {
                for (a, b, c) in [(t[0], t[1], t[2]), (t[1], t[2], t[0]), (t[2], t[0], t[1])] {
                    let mut edge = [(key(a), a), (key(b), b)];
                    edge.sort_by_key(|(key, _)| *key);
                    let places = [0.25, 0.5, 0.75].map(|s| {
                        let on = edge[0].1.lerp(edge[1].1, s);
                        on + (c - on).normalize() * 0.004
                    });
                    sides.entry([edge[0].0, edge[1].0]).or_default().push((k, places));
                }
            }
            let mut places = Vec::new();
            for pair in sides.values().filter(|pair| pair.len() == 2) {
                for i in 0..3 {
                    let two = [pair[0], pair[1]].map(|(k, at)| (at[i], body.normals(k, at[i])));
                    // (under 3 % of the light it gives face on, no step is seen)
                    if two.iter().all(|(at, [_, smooth])| lamp_on(*at, *smooth) > 0.03) {
                        places.extend(two);
                    }
                }
            }
            let turned = places.iter().filter(|(at, [face, _])| lamp_on(*at, *face) < 0.0).count();
            assert!(turned > 20, "{around} sides: {turned} places on triangles turned from the lamp");
            let lit = mean_on_mesh(gpu, radius, &body.corners(), &places);
            let worst = lit.chunks(2).map(|two| (two[0] - two[1]).abs()).fold(0.0, f32::max);
            let least = lit.iter().copied().fold(1.0, f32::min);
            let whole = around == 9 || least > 0.97;
            found.push((
                worst < 0.03 && whole,
                format!("radius {radius}, {around} sides: a step of {worst}, {least} at least"),
            ));
        }
        let list: Vec<&str> = found.iter().map(|(_, text)| text.as_str()).collect();
        assert!(
            found.iter().all(|(even, _)| *even),
            "from a triangle to the next:\n{}",
            list.join("\n")
        );
    });
}

/// The light on that body goes down to nothing where the smooth normal turns
/// from the lamp, and does not stop short of it: the filter lifts the point off
/// the surface, and must not lift it past the lamp. Nearer the lamp, the last of
/// the light is a wider band. Nor is a triangle dark whose plane the lamp is
/// just in, half a millimetre over it: that plane tells nothing of the disc.
#[test]
fn a_coarse_round_body_is_lit_up_to_the_edge_of_the_light_gpu() {
    on_gpu(|gpu| {
        let mut bodies = Vec::new();
        for around in [15, 24] {
            let far = RoundBody::new(Vec3::new(-0.5, 0.0, 1.5), 0.4, around);
            // the triangle that is lit and nearest to have the lamp in its plane
            let over = |k: usize| {
                let middle = far.triangles[k].iter().sum::<Vec3>() / 3.0;
                let [face, smooth] = far.normals(k, middle);
                (face, (APEX - middle).dot(face), lamp_on(middle, smooth))
            };
            let lit = (0..far.triangles.len()).map(over).filter(|(_, _, light)| *light > 0.0);
            let edge_on = lit.min_by(|a, b| a.1.abs().total_cmp(&b.1.abs()));
            let (face, height, _) = edge_on.expect("a triangle in the light");
            let moved = far.centre + face * (height - 0.0005);
            bodies.push((
                format!("{around} sides, the lamp in a triangle's plane"),
                RoundBody::new(moved, 0.4, around),
            ));
            bodies.push((format!("{around} sides, 1.5 m from the lamp"), far));
            let near = RoundBody::new(Vec3::new(-0.35, 0.0, 2.3), 0.4, around);
            bodies.push((format!("{around} sides, 0.7 m from the lamp"), near));
        }
        let mut found = Vec::new();
        for (name, body) in &bodies {
            let places: Vec<(Vec3, [Vec3; 2])> = body.places(6).filter(|(at, [_, smooth])| lamp_on(*at, *smooth) > 0.0).collect();
            for radius in [0.5, 1.0] {
                // (all of the light, or nearly, at every place: a few turns tell)
                let lit = mean_over(16, gpu, radius, &body.corners(), &places);
                let missing = |((at, [_, smooth]), lit): (&(Vec3, [Vec3; 2]), &f32)| (1.0 - lit) * lamp_on(*at, *smooth);
                let worst = places.iter().zip(&lit).map(missing).fold(0.0, f32::max);
                found.push((worst, format!("radius {radius}, {name}: {worst} of the light missing")));
            }
        }
        let list: Vec<&str> = found.iter().map(|(_, text)| text.as_str()).collect();
        assert!(
            found.iter().all(|(missing, _)| *missing < 0.003),
            "at the edge:\n{}",
            list.join("\n")
        );
    });
}

/// The triangles turned from the lamp still take the shadow of what stands in
/// its light: a bar over the same body. Their light is that of the part of the
/// disc over the smooth normal's plane, counted ray by ray, as the traced shadows
/// have it (rt_lights.wgsl `light_ray`).
#[test]
fn a_coarse_round_body_keeps_a_shadow_at_the_edge_of_the_light_gpu() {
    on_gpu(|gpu| {
        let mut found = Vec::new();
        for (radius, around) in [0.5, 1.0].into_iter().flat_map(|r| [15, 24].into_iter().map(move |a| (r, a))) {
            let body = RoundBody::new(Vec3::new(-0.5, 0.0, 1.5), 0.4, around);
            let bar = block(Vec3::new(-0.42, -0.8, 2.2), Vec3::new(-0.34, 0.8, 2.28));
            let turned = |(at, [face, smooth]): &(Vec3, [Vec3; 2])| lamp_on(*at, *face) < 0.0 && lamp_on(*at, *smooth) > 0.03;
            let places: Vec<(Vec3, [Vec3; 2])> = body.places(8).filter(turned).collect();
            let mut casters = body.corners();
            casters.extend(&bar);
            let lit = mean_on_mesh(gpu, radius, &casters, &places);
            let (mut worst, mut shaded) = ((0.0, String::new()), 0);
            let smooth: Vec<(Vec3, Vec3)> = places.iter().map(|(at, [_, smooth])| (*at, *smooth)).collect();
            let exact = gpu.exact(radius, &bar, &smooth);
            for (((at, _), lit), exact) in places.iter().zip(&lit).zip(&exact) {
                shaded += usize::from(*exact < 0.9);
                if (lit - exact).abs() > worst.0 {
                    worst = ((lit - exact).abs(), format!("at {at}: {lit}, exactly {exact}"));
                }
            }
            assert!(shaded > 20, "{around} sides: {shaded} places in the bar's shadow");
            found.push((worst.0, format!("radius {radius}, {around} sides: off by {}, {}", worst.0, worst.1)));
        }
        let list: Vec<&str> = found.iter().map(|(_, text)| text.as_str()).collect();
        assert!(found.iter().all(|(off, _)| *off < 0.06), "under a bar:\n{}", list.join("\n"));
    });
}

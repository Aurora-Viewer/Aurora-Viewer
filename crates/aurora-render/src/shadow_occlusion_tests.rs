//! The sun's cascades drawn on the GPU without the casters the light does
//! not reach, against the same cascades with every caster: the same maps to
//! the bit, frame after frame, whatever moves between two of them.

use super::*;
use crate::gpu_cull::{BIN_SHADOW, BIN_SHADOW_ALPHA, COUNT_SHADOW_LEFT, CullFace, CullObject, FACE_OLD_LEVEL, in_cascade, object_flags};
use crate::shadow_cull::{CASCADE_DEPTH_PAD, MERGE_BIAS_MAX, SHADOW_PLANES, SLOPE_BIAS, merge_of, merged_from_finer};
use crate::shadow_merge::ShadowMerge;
use glam::Vec3;
use wgpu::util::DeviceExt;

/// Side of a cascade in texels: some levels of its pyramid have an odd side.
const TILE: u32 = 480;
const BINS: usize = BIN_SHADOW_ALPHA + CASCADES;
const ANY: [[[f32; 4]; SHADOW_PLANES]; CASCADES] = [[[0.0, 0.0, 0.0, 1.0]; SHADOW_PLANES]; CASCADES];

const CASTERS: &str = "
@group(0) @binding(0) var<uniform> vp: mat4x4<f32>;
@vertex fn vs(@location(0) p: vec4<f32>) -> @builtin(position) vec4<f32> { return vp * p; }
";

/// What the sphere of a caster holds.
#[derive(Clone, Copy, PartialEq)]
enum Sphere {
    Whole,
    /// All of it, as a skeleton poses it.
    Posed,
    /// Its first triangle alone: an avatar's body, a plant...
    Guess,
    /// So too, for a posed mesh whose pose gives nothing sane.
    Unposed,
    /// So too, for the faces of a level the object fades out of.
    OldLevel,
}

struct Object {
    corners: Vec<Vec3>,
    alpha: bool,
    held: Sphere,
}

impl Object {
    fn new(corners: Vec<Vec3>, alpha: bool) -> Self {
        let held = Sphere::Whole;
        Object { corners, alpha, held }
    }

    fn sphere(&self) -> (Vec3, f32) {
        let corners = match self.held {
            Sphere::Whole | Sphere::Posed => &self.corners[..],
            _ => &self.corners[..3],
        };
        let c = corners.iter().sum::<Vec3>() / corners.len() as f32;
        let r = corners.iter().map(|p| p.distance(c)).fold(0.0, f32::max);
        (c, r * 1.00001)
    }

    /// Its entry of the scene's table, its sphere this frame being `sphere`.
    fn entry(&self, sphere: [f32; 4]) -> CullObject {
        use object_flags::{ACTIVE, AVATAR, BOUNDED, POSED, RIGGED};
        let [x, y, z, r] = sphere;
        let (flags, sphere) = match self.held {
            Sphere::Whole | Sphere::OldLevel => (BOUNDED, sphere),
            Sphere::Posed => (RIGGED | POSED | BOUNDED, [x, y, z, r + 2.5]),
            Sphere::Unposed => (RIGGED | POSED | BOUNDED, [0.0, 0.0, 0.0, r]),
            Sphere::Guess => (AVATAR, sphere),
        };
        CullObject {
            sphere,
            flags: ACTIVE | flags,
            ..CullObject::NONE
        }
    }
}

fn random(mut seed: u64) -> impl FnMut() -> f32 {
    move || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed >> 40) as f32 / (1u32 << 24) as f32
    }
}

fn quad(corner: Vec3, a: Vec3, b: Vec3) -> Vec<Vec3> {
    vec![corner, corner + a, corner + a + b, corner, corner + a + b, corner + b]
}

/// How many objects a roof is made of: the scene's first ones.
const ROOF: usize = 36;

/// A roof of panels, and what stands under it, through it and beside it:
/// small faces of any slant, long thin ones.
fn scene() -> Vec<Object> {
    let mut rand = random(0x2545_f491_4f6c_dd1d);
    let mut out = Vec::new();
    for i in 0..ROOF {
        let (x, y) = ((i % 6) as f32, (i / 6) as f32);
        let corner = Vec3::new(-15.0 + 5.0 * x, -15.0 + 5.0 * y, 9.0);
        // (every fifth one seen through its texture: it hides nothing)
        out.push(Object::new(quad(corner, Vec3::X * 5.0, Vec3::Y * 5.0), i % 5 == 4));
    }
    for i in 0..4000 {
        // (three in four under the roofs)
        let (across, up) = if i % 4 > 0 { (28.0, 8.0) } else { (70.0, 12.0) };
        let at = Vec3::new((rand() - 0.5) * across, (rand() - 0.5) * across, rand() * up);
        let mut side = || Vec3::new(rand() - 0.5, rand() - 0.5, rand() - 0.5);
        let long = if i % 9 == 0 { 9.0 } else { 1.2 };
        let corners = (0..3).flat_map(|_| [at, at + side() * long, at + side() * 1.2]).collect();
        let mut o = Object::new(corners, i % 3 == 0);
        if i % 7 == 0 {
            o.held = Sphere::Posed;
        }
        out.push(o);
    }
    // what the sphere holds is under the roof, the rest in the sun
    for i in 0..60 {
        let at = |x: f32, y: f32, z: f32| quad(Vec3::new(x, y, z), Vec3::X * 0.6, Vec3::Y * 0.6);
        let mut corners = at((rand() - 0.5) * 20.0, (rand() - 0.5) * 20.0, 1.0);
        corners.truncate(3);
        corners.extend(at(18.0 + rand() * 8.0, (rand() - 0.5) * 30.0, 13.0));
        let mut o = Object::new(corners, i % 2 == 0);
        o.held = [Sphere::Guess, Sphere::Unposed, Sphere::OldLevel][i % 3];
        out.push(o);
    }
    out.extend(sheet());
    out.extend(ramps());
    // farther than the two finer cascades reach, seen through the holes (small:
    // `in_cascade` takes what is large for nearer than it is)
    for i in 0..400 {
        let at = HERE + noon() * 428.0 + Vec3::new((i % 20) as f32 - 10.0, (i / 20) as f32 - 10.0, 0.0) * 0.9;
        out.push(Object::new(quad(at, Vec3::X * 0.2, Vec3::Y * 0.2), false));
    }
    out
}

/// The finest cascade under a sheet that leaves a strip open along its last
/// columns or rows, which the levels of odd side hold in their last texel
/// with two others, and a plate below whose edge alone is lit there.
fn edge(rows: bool) -> Vec<Object> {
    let m = cascades(noon(), HERE)[0];
    let (right, up) = (m.row(0).truncate().normalize(), m.row(1).truncate().normalize());
    // (rows go down)
    let (out, along) = if rows { (-up, right) } else { (right, up) };
    let middle = HERE + Vec3::new(1.5, 0.45, 0.0);
    let sheet = quad(
        middle - noon() * 20.0 - out * 40.0 - along * 40.0,
        out * (44.0 - 0.33),
        along * 80.0,
    );
    let plate = quad(middle + out * 1.8 - along * 1.2, out * 2.4, along * 2.4);
    vec![Object::new(sheet, false), Object::new(plate, true)]
}

/// Where the cascades of the test look from, and the sun of most frames.
const HERE: Vec3 = Vec3::new(1.0, -2.0, 1.5);
fn noon() -> Vec3 {
    Vec3::new(0.2, -0.15, -0.95).normalize()
}

/// The three cascades around `eye`.
fn cascades(light: Vec3, eye: Vec3) -> [Mat4; CASCADES] {
    [(1.5, 4.0), (4.0, 11.0), (9.0, 34.0)].map(|(ahead, radius)| cascade(light, eye + Vec3::new(ahead, 0.3 * ahead, 0.0), radius))
}

/// Where the light meets the test's sheets, above all else: their middle, and
/// the axes and the side of a texel of the finest cascade.
fn above() -> (Vec3, Vec3, Vec3, f32) {
    let m = cascades(noon(), HERE)[0];
    let (right, up) = (m.row(0).truncate().normalize(), m.row(1).truncate().normalize());
    (HERE + Vec3::new(1.5, 0.45, 0.0) - noon() * 14.0, right, up, 8.0 / TILE as f32)
}

/// The hardest place for what the merge adds: a sheet across the light
/// with a pit of nearly `MERGE_BIAS_MAX` in one texel of the finest cascade
/// out of five, whose slopes the merge goes on with past the bottom
/// (shadow_merge.wgsl), and small alpha-tested plates right behind it.
fn sheet() -> Vec<Object> {
    let mut rand = random(0x9e37_79b9_7f4a_7c15);
    let light = noon();
    let (middle, right, up, texel) = above();
    let deep = 0.98 * MERGE_BIAS_MAX;
    let n = 100;
    let side = n as f32 * texel;
    let corner = middle - (right + up) * side / 2.0;
    let mut corners = quad(corner + light * deep, right * side, up * side);
    for i in 0..n * n {
        if rand() > 0.2 {
            let at = corner + right * ((i % n) as f32 * texel) + up * ((i / n) as f32 * texel);
            corners.extend(quad(at, right * texel, up * texel));
        }
    }
    let mut out = vec![Object::new(corners, false)];
    for _ in 0..400 {
        let plate = 0.05;
        let behind = deep + plate * 0.75 + rand() * 0.25;
        let at = corner + right * rand() * (side - plate) + up * rand() * (side - plate) + light * behind;
        out.push(Object::new(quad(at, right * plate, up * plate), true));
    }
    out
}

/// The same with the biased pipelines' merge, which adds to a depth the slope
/// around it whatever it leads to, and again from the second cascade to the
/// third: steep slats, each ending at its deep side before the next, and
/// plates up to two of these steps behind.
fn ramps() -> Vec<Object> {
    let mut rand = random(0xd1b5_4a32_d192_ed03);
    let light = noon();
    let (middle, right, up, texel) = above();
    let (slats, across, side) = (14, 12.0 * texel, 2.9);
    let deep = 12.0 * 0.055;
    let corner = middle + up * 0.85 - right * slats as f32 * across / 2.0;
    let mut out = Vec::new();
    for i in 0..slats {
        let at = corner + right * (i as f32 * across);
        out.push(Object::new(quad(at, right * across + light * deep, up * side), false));
        for _ in 0..60 {
            let plate = 0.12;
            let behind = deep + plate * 0.75 + rand() * 2.0 * MERGE_BIAS_MAX;
            let at = at + right * (across - plate * rand()) + up * rand() * (side - plate) + light * behind;
            out.push(Object::new(quad(at, right * plate, up * plate), true));
        }
    }
    out
}

/// A cascade of half extent `radius` around `centre`, as `cascade_matrices`
/// builds it.
fn cascade(light: Vec3, centre: Vec3, radius: f32) -> Mat4 {
    let pad = CASCADE_DEPTH_PAD;
    let view = glam::camera::rh::view::look_at_mat4(centre - light * (radius + pad), centre, Vec3::Z);
    glam::camera::rh::proj::directx::orthographic(-radius, radius, -radius, radius, 0.1, 2.0 * radius + 2.0 * pad) * view
}

struct Gpu {
    device: wgpu::Device,
    queue: wgpu::Queue,
    pipeline: wgpu::RenderPipeline,
    atlas: wgpu::Texture,
    view: wgpu::TextureView,
    merger: ShadowMerge,
    _lock: std::sync::MutexGuard<'static, ()>,
}

impl Gpu {
    fn new() -> Option<Self> {
        let lock = crate::test_gpu::lock();
        let features = wgpu::Features::MULTI_DRAW_INDIRECT_COUNT | wgpu::Features::INDIRECT_FIRST_INSTANCE;
        let adapter = pollster::block_on(wgpu::Instance::default().request_adapter(&Default::default()))
            .ok()
            .filter(|a| a.features().contains(features));
        let Some(adapter) = adapter else {
            eprintln!("no GPU adapter that draws by a count it wrote: skipped");
            return None;
        };
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            required_features: features,
            ..Default::default()
        }))
        .expect("shadow occlusion GPU device");
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("shadow occlusion test"),
            source: wgpu::ShaderSource::Wgsl(CASTERS.into()),
        });
        let pipeline = device.create_render_pipeline_cached(&wgpu::RenderPipelineDescriptor {
            label: Some("shadow occlusion test"),
            layout: None,
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("vs"),
                compilation_options: Default::default(),
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: 16,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &wgpu::vertex_attr_array![0 => Float32x4],
                })],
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
        let atlas = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("shadow occlusion test"),
            size: wgpu::Extent3d {
                width: 2 * TILE,
                height: 2 * TILE,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Depth32Float,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let view = atlas.create_view(&Default::default());
        let merger = ShadowMerge::new(&device, &view, TILE, wgpu::TextureFormat::Depth32Float);
        Some(Gpu {
            device,
            queue,
            pipeline,
            atlas,
            view,
            merger,
            _lock: lock,
        })
    }

    fn buffer(&self, bytes: &[u8]) -> wgpu::Buffer {
        use wgpu::BufferUsages as U;
        self.device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("shadow occlusion test"),
            contents: bytes,
            usage: U::STORAGE | U::INDIRECT | U::VERTEX | U::INDEX | U::COPY_SRC | U::UNIFORM,
        })
    }

    /// The cascades of the objects that `there` keeps. `occlusion`: without
    /// the casters the light does not reach. `merged`: with the opaque
    /// casters of a cascade taken from the one before, by the merge made for
    /// pipelines of this slope bias (the casters are drawn without any).
    fn draw(
        &self,
        occlusion: Option<&mut ShadowOcclusion>,
        objects: &[Object],
        there: &dyn Fn(usize) -> bool,
        cascades: &[Mat4; CASCADES],
        merged: Option<f32>,
    ) -> Drawn {
        let (device, queue) = (&self.device, &self.queue);
        let merges = merged.map(|bias| {
            [1, 2]
                .map(|k| merge_of(cascades, k, TILE, self.merger.scratch_size(), bias).expect("the finer cascade fits in the scratch map"))
        });
        // (two faces for an object in three, one record in two free, in
        // another order than the objects)
        let halves = |i: usize, o: &Object| if i.is_multiple_of(3) && o.corners.len() > 3 { 2 } else { 1 };
        let used: usize = objects.iter().enumerate().map(|(i, o)| halves(i, o)).sum();
        let cap = 2 * used + 1;
        let mut free = cap;
        let mut corners: Vec<[f32; 4]> = Vec::new();
        let mut faces = vec![CullFace::NONE; cap];
        let mut table = Vec::new();
        let mut spheres = Vec::new();
        let mut bins = vec![[0u32; 5]; BINS * cap];
        let mut counts = vec![0u32; COUNT_SHADOW_LEFT + 6];
        for (i, o) in objects.iter().enumerate() {
            let (c, r) = o.sphere();
            spheres.push(c.extend(r).to_array());
            table.push(o.entry(c.extend(r).to_array()));
            let triangles = o.corners.len().div_ceil(3).div_ceil(halves(i, o));
            for part in o.corners.chunks(3 * triangles) {
                let (first, n) = (corners.len() as u32, part.len() as u32);
                corners.extend(part.iter().map(|c| c.extend(1.0).to_array()));
                free -= 2;
                faces[free] = CullFace {
                    index_count: n,
                    first_index: first,
                    object: i as u32,
                    bits: if o.held == Sphere::OldLevel { FACE_OLD_LEVEL } else { 0 },
                    ..CullFace::NONE
                };
                for (k, m) in cascades.iter().enumerate() {
                    let finer = merged.is_some() && !o.alpha && merged_from_finer(cascades, &ANY, TILE as f32, k, c, r);
                    if there(i) && in_cascade(m, c, r) && !finer {
                        let bin = k + if o.alpha { BIN_SHADOW_ALPHA } else { BIN_SHADOW };
                        bins[bin * cap + counts[bin] as usize] = [n, 1, first, 0, free as u32];
                        counts[bin] += 1;
                    }
                }
            }
        }
        let cap = cap as u32;
        let binned = std::array::from_fn(|k| [counts[BIN_SHADOW + k], counts[BIN_SHADOW_ALPHA + k]]);
        let indices: Vec<u32> = (0..corners.len() as u32).collect();
        let (corners, indices) = (
            self.buffer(bytemuck::cast_slice(&corners)),
            self.buffer(bytemuck::cast_slice(&indices)),
        );
        let (faces, table, spheres) = (
            self.buffer(bytemuck::cast_slice(&faces)),
            self.buffer(bytemuck::cast_slice(&table)),
            self.buffer(bytemuck::cast_slice(&spheres)),
        );
        let (bins, counts) = (self.buffer(bytemuck::cast_slice(&bins)), self.buffer(bytemuck::cast_slice(&counts)));
        let groups = cascades.map(|m| {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: None,
                layout: &self.pipeline.get_bind_group_layout(0),
                entries: &[wgpu::BindGroupEntry {
                    binding: 0,
                    resource: self.buffer(bytemuck::bytes_of(&m.to_cols_array())).as_entire_binding(),
                }],
            })
        });
        let casters = Casters {
            faces: &faces,
            table: &table,
            bins: &bins,
            counts: &counts,
            cap,
            slots: cap,
            spheres: &spheres,
            objects: objects.len() as u32,
        };
        let begin = |encoder: &mut wgpu::CommandEncoder, load| {
            let mut pass = encoder
                .begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: None,
                    color_attachments: &[],
                    depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                        view: &self.view,
                        depth_ops: Some(wgpu::Operations {
                            load,
                            store: wgpu::StoreOp::Store,
                        }),
                        stencil_ops: None,
                    }),
                    timestamp_writes: None,
                    occlusion_query_set: None,
                    multiview_mask: None,
                })
                .forget_lifetime();
            pass.set_vertex_buffer(0, corners.slice(..));
            pass.set_index_buffer(indices.slice(..), wgpu::IndexFormat::Uint32);
            pass
        };
        let mut encoder = device.create_command_encoder(&Default::default());
        let mut lists = None;
        if let Some(o) = occlusion {
            o.prepare(device, queue, casters, cascades, merges.as_ref(), &self.view, TILE);
            assert!(o.on());
            lists = Some(&*o);
        }
        let draw = |pass: &mut wgpu::RenderPass, list: List, k: usize| {
            let (x, y) = (k as u32 % 2 * TILE, k as u32 / 2 * TILE);
            pass.set_viewport(x as f32, y as f32, TILE as f32, TILE as f32, 0.0, 1.0);
            pass.set_scissor_rect(x, y, TILE, TILE);
            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(0, &groups[k], &[]);
            match lists {
                Some(o) => o.draw(pass, list, k),
                None => {
                    let bin = (k + if let List::Alpha = list { BIN_SHADOW_ALPHA } else { BIN_SHADOW }) as u64;
                    pass.multi_draw_indexed_indirect_count(&bins, bin * u64::from(cap) * 20, &counts, bin * 4, cap);
                }
            }
        };
        let mut load = wgpu::LoadOp::Clear(1.0);
        if let Some(o) = lists {
            o.encode_first(device, &mut encoder, casters);
            let mut pass = begin(&mut encoder, load);
            (0..CASCADES).for_each(|k| draw(&mut pass, List::First, k));
            drop(pass);
            o.encode_test(device, &mut encoder, casters);
            load = wgpu::LoadOp::Load;
        }
        // (the renderer's order: the copy for the next cascade is made
        // between its opaque casters and the alpha-tested ones)
        for k in 0..CASCADES {
            let mut pass = begin(&mut encoder, load);
            load = wgpu::LoadOp::Load;
            if k > 0 {
                draw(&mut pass, List::Alpha, k - 1);
            }
            draw(&mut pass, List::Next, k);
            if let (Some(step), Some(merges)) = (k.checked_sub(1), &merges) {
                self.merger.merge(&mut pass, step, &merges[step], TILE);
            }
            if k == CASCADES - 1 {
                draw(&mut pass, List::Alpha, k);
            }
            drop(pass);
            if let Some(merges) = merges.as_ref().filter(|m| k < m.len()) {
                self.merger.write(queue, k, &merges[k], TILE);
                self.merger.extract(&mut encoder, k, &merges[k]);
            }
        }
        let read = |size| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("shadow occlusion test read"),
                size: crate::readback::readback_size(size),
                usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            })
        };
        let row = 2 * TILE * 4;
        let (map_read, counts_read) = (read(u64::from(row) * 2 * u64::from(TILE)), read(counts.size()));
        let lists_read = lists.map(|o| {
            let buffer = read(o.counts.size());
            encoder.copy_buffer_to_buffer(&o.counts, 0, &buffer, 0, o.counts.size());
            buffer
        });
        encoder.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture: &self.atlas,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::DepthOnly,
            },
            wgpu::TexelCopyBufferInfo {
                buffer: &map_read,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(row),
                    rows_per_image: None,
                },
            },
            self.atlas.size(),
        );
        encoder.copy_buffer_to_buffer(&counts, 0, &counts_read, 0, counts.size());
        queue.submit([encoder.finish()]);
        for b in [Some(&map_read), Some(&counts_read), lists_read.as_ref()].into_iter().flatten() {
            b.map_async(wgpu::MapMode::Read, .., |_| {});
        }
        let _ = device.poll(wgpu::PollType::wait_indefinitely());
        let words = |b: &wgpu::Buffer, bytes: u64| crate::readback::u32s(&b.get_mapped_range(..).expect("it is mapped")[..bytes as usize]);
        let counted = words(&counts_read, counts.size());
        Drawn {
            map: words(&map_read, u64::from(row) * 2 * u64::from(TILE)),
            binned,
            listed: lists_read.map_or(Vec::new(), |b| words(&b, LISTS as u64 * 4)),
            left: std::array::from_fn(|k| counted[COUNT_SHADOW_LEFT + k]),
            left_triangles: counted[COUNT_SHADOW_LEFT + 3..].iter().sum(),
        }
    }
}

impl Gpu {
    /// A frame without the casters the light does not reach, whose map must
    /// be that of every caster.
    fn same(
        &self,
        name: &str,
        occlusion: &mut ShadowOcclusion,
        objects: &[Object],
        there: &dyn Fn(usize) -> bool,
        cascades: &[Mat4; CASCADES],
        merged: Option<f32>,
    ) -> Drawn {
        let whole = self.draw(None, objects, there, cascades, merged).map;
        let drawn = self.draw(Some(occlusion), objects, there, cascades, merged);
        let differ = whole.iter().zip(&drawn.map).filter(|(a, b)| a != b).count();
        assert_eq!(differ, 0, "{name}, merged {merged:?}: texels that differ");
        assert!(
            whole.iter().filter(|d| f32::from_bits(**d) < 1.0).count() > 100_000,
            "{name}: the casters cover the map"
        );
        drawn
    }
}

/// What a frame of the test gave.
struct Drawn {
    map: Vec<u32>,
    /// Per cascade: the casters of its opaque and of its alpha-tested bin.
    binned: [[u32; 2]; CASCADES],
    /// The lists' lengths, in the order of [`List`].
    listed: Vec<u32>,
    /// Per cascade, what the counts say was left out.
    left: [u32; CASCADES],
    left_triangles: u32,
}

/// A frame after the other, each against its cascades drawn whole: nothing
/// known of the casters, the same scene twice again, a roof gone at once, back
/// at once, the camera elsewhere, the sun moved.
#[test]
fn gpu_the_cascades_are_the_same_without_the_casters_no_light_reaches() {
    let Some(gpu) = Gpu::new() else {
        return;
    };
    let objects = scene();
    let noon = noon();
    let evening = Vec3::new(0.75, 0.35, -0.5).normalize();
    let there = Vec3::new(-11.0, 7.0, 2.0);
    for merged in [None, Some(0.0), Some(SLOPE_BIAS)] {
        let mut occlusion = ShadowOcclusion::new(&gpu.device);
        for (name, light, eye, roof) in [
            ("nothing known", noon, HERE, true),
            ("the same again", noon, HERE, true),
            ("once more", noon, HERE, true),
            ("the roof gone", noon, HERE, false),
            ("still open", noon, HERE, false),
            ("the roof back", noon, HERE, true),
            ("elsewhere", noon, there, true),
            ("the sun lower", evening, there, true),
            ("still lower", evening, there, true),
        ] {
            let cascades = cascades(light, eye);
            let kept = |i: usize| roof || i >= ROOF;
            let drawn = gpu.same(name, &mut occlusion, &objects, &kept, &cascades, merged);
            let listed = |list: List, k: usize| drawn.listed[list as usize * CASCADES + k];
            for k in 0..CASCADES {
                let opaque = listed(List::First, k) + listed(List::Next, k);
                assert_eq!(
                    opaque + listed(List::Alpha, k) + drawn.left[k],
                    drawn.binned[k].iter().sum::<u32>(),
                    "{name}, cascade {k}: every caster is drawn or counted"
                );
                // (the finer cascades leave little to the last one)
                if name == "once more" {
                    let [all, alpha] = drawn.binned[k];
                    assert!(
                        opaque < all && listed(List::Alpha, k) < alpha,
                        "merged {merged:?}, cascade {k}: {:?} of {all} and {alpha}",
                        drawn.listed
                    );
                }
            }
            if name == "once more" {
                eprintln!(
                    "merged {merged:?}: {:?} of {:?}, {} triangles left",
                    drawn.listed, drawn.binned, drawn.left_triangles
                );
                assert!(drawn.left_triangles > 3000, "merged {merged:?}: {}", drawn.left_triangles);
            }
        }
    }
}

/// A level of odd side holds its last three texels in one.
#[test]
fn gpu_the_edge_of_an_odd_level_is_tested() {
    let Some(gpu) = Gpu::new() else {
        return;
    };
    for rows in [false, true] {
        let mut occlusion = ShadowOcclusion::new(&gpu.device);
        for name in ["nothing known", "the same again", "once more"] {
            let name = format!("{name}, rows {rows}");
            gpu.same(&name, &mut occlusion, &edge(rows), &|_| true, &cascades(noon(), HERE), None);
        }
    }
}

/// It goes on while it leaves enough out, rests where it does not, and tries
/// again.
#[test]
fn it_rests_where_next_to_nothing_is_hidden() {
    let mut worth = Worth::default();
    let mut seq = 0;
    let mut frames = |left: Option<u32>, n: u32| {
        (0..n)
            .filter(|_| {
                seq += 1;
                worth.next(seq, left)
            })
            .count() as u32
    };
    // counts of a frame that did not test say nothing
    assert_eq!(frames(None, 200), 200);
    assert_eq!(frames(Some(Worth::ENOUGH), 200), 200);
    // now and then a poor frame, never enough of them in a row
    for _ in 0..50 {
        assert_eq!(frames(Some(0), Worth::POOR - 1), Worth::POOR - 1);
        assert_eq!(frames(Some(Worth::ENOUGH), 1), 1);
    }
    // in the open: the rests, and a try of a few frames between two
    let round = Worth::POOR + Worth::REST;
    assert_eq!(frames(Some(Worth::ENOUGH - 1), 10 * round), 10 * (Worth::POOR - 1));
    // the same counts read twice are one frame's
    let mut worth = Worth::default();
    assert!((0..100).all(|_| worth.next(1, Some(0))));
}

#[test]
fn many_light_casters_are_worth_a_few_heavy_ones() {
    let left = |draws, triangles| {
        Worth::left(&CullCounts {
            shadow_left: draws,
            shadow_left_triangles: triangles,
            ..Default::default()
        })
    };
    assert_eq!(left([1, 2, 3], [10, 20, 30]), 6 * Worth::DRAW + 60);
    // a crowd's plain clothes, and a few dense meshes
    assert!(left([3_000, 1_500, 0], [200_000, 100_000, 0]) >= Worth::ENOUGH);
    assert!(left([30, 10, 0], [2_500_000, 900_000, 0]) >= Worth::ENOUGH);
    // the furniture of a room
    assert!(left([300, 200, 100], [400_000, 200_000, 50_000]) < Worth::ENOUGH);
    assert_eq!(left([u32::MAX; 3], [u32::MAX; 3]), u32::MAX);
}

#[test]
fn shader_and_uniform_agree() {
    let src = include_str!("shaders/shadow_occlusion.wgsl");
    assert_eq!(std::mem::size_of::<ParamsU>(), 3 * 64 + 3 * 16 + 3 * 16 + 16);
    for (name, value) in [
        ("BIN_SHADOW", crate::gpu_cull::BIN_SHADOW),
        ("BIN_SHADOW_ALPHA", crate::gpu_cull::BIN_SHADOW_ALPHA),
        ("COUNT_SHADOW_LEFT", COUNT_SHADOW_LEFT),
        ("OBJ_POSED", object_flags::POSED as usize),
        ("OBJ_BOUNDED", object_flags::BOUNDED as usize),
        ("FACE_OLD_LEVEL", FACE_OLD_LEVEL as usize),
        ("LIST_FIRST", List::First as usize * CASCADES),
        ("LIST_NEXT", List::Next as usize * CASCADES),
        ("LIST_ALPHA", List::Alpha as usize * CASCADES),
        ("BLOCK", BLOCK as usize),
    ] {
        assert!(src.contains(&format!("const {name}: u32 = {value}u;")), "{name} = {value}");
    }
    // the culling's own tables
    let fields = |src: &str, name: &str| -> Vec<String> {
        let body = src
            .split_once(&format!("struct {name} {{"))
            .expect(name)
            .1
            .split_once('}')
            .expect(name)
            .0;
        let lines = body.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with("//"));
        lines.map(str::to_owned).collect()
    };
    for name in ["CullFace", "CullObject"] {
        assert_eq!(fields(src, name), fields(include_str!("shaders/cull.wgsl"), name), "{name}");
    }
    for src in [src, include_str!("shaders/shadow_occlusion_check.wgsl")] {
        let mut validator = naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::all());
        let module = naga::front::wgsl::parse_str(src).expect("the shader parses");
        validator.validate(&module).expect("the shader is valid");
    }
}

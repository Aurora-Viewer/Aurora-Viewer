//! Narrow the indirect lists for a drawn pick. The picture under the
//! pointer uses the ordinary vertex shader even for objects nowhere near
//! those four pixels. The cull pass already made the world bounds of
//! this pose. Remove only commands known to miss the whole pick camera.
//! Never change the scene commands, their order or the pick policy.

use crate::compute_modules::ComputeModules;
use crate::gpu_alloc::Backoff;
use crate::gpu_cull::MAIN_BINS;
use crate::pipeline_cache::CachedPipelines;
use crate::shadow_occlusion::Casters;
use crate::types::DrawIndexedIndirect;
use glam::Mat4;
use std::time::Instant;
use wgpu::{Buffer, BufferUsages as U};

type Range = (u64, u32);
const STRIDE: u64 = std::mem::size_of::<DrawIndexedIndirect>() as u64;
/// The main bins, then those of the faces with water or snow on them
/// (`gpu_cull::BIN_WEATHER`), in the order of the output.
const PICK_BINS: usize = 2 * MAIN_BINS;
const SOURCE: &str = include_str!("shaders/pick_bounds.wgsl");
const _: () = assert!(MAIN_BINS == 4 && STRIDE == 20);

#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
#[repr(C)]
struct Bounds {
    planes: [[f32; 4]; 4],
    eye: [f32; 4],
    curve: [f32; 4],
    sizes: [u32; 4],
    alpha: [u32; 4],
}

/// The sides of the actual projection of the pick, in the coordinates
/// of the eye. Double its width and height for rasterization margins.
/// No clipping in depth here: eye_clip also moves layered surfaces in Z.
fn sides(clip: Mat4) -> Option<[[f32; 4]; 4]> {
    let (x, y, w) = (clip.row(0), clip.row(1), clip.row(3) * 2.0);
    let mut planes = [w + x, w - x, w + y, w - y];
    for p in &mut planes {
        let n = p.truncate().length();
        if !n.is_normal() {
            return None;
        }
        *p /= n;
        if !p.is_finite() {
            return None;
        }
    }
    Some(planes.map(|p| p.to_array()))
}

pub(super) struct Cache {
    pipeline: wgpu::ComputePipeline,
    uniform: Buffer,
    out: Option<Buffer>,
    retry: Backoff,
}

pub(super) struct View<'a> {
    pub cull: Casters<'a>,
    pub commands: &'a Buffer,
    pub alpha: [Range; 2],
    pub projection: Mat4,
    pub eye: [f32; 4],
    pub curve: [f32; 4],
}

pub(super) struct Filter {
    pipeline: wgpu::ComputePipeline,
    group: wgpu::BindGroup,
    pub buffer: Buffer,
    pub cap: u32,
    alpha: [Range; 2],
}

impl Filter {
    /// Immediately before the pick. The full view's occlusion pass can
    /// change its instance counts between the early and the late picks.
    pub fn encode(&self, encoder: &mut wgpu::CommandEncoder) {
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("drawn pick bounds"),
            timestamp_writes: None,
        });
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &self.group, &[]);
        let n = self.alpha[0].1 + self.alpha[1].1;
        pass.dispatch_workgroups(self.cap.max(n).div_ceil(128), PICK_BINS as u32 + 1, 1);
    }

    /// Main bin `b`; from `MAIN_BINS`, its faces with water or snow on them.
    pub fn bin(&self, b: usize) -> u64 {
        b as u64 * u64::from(self.cap) * STRIDE
    }

    /// The two sorted lists follow the bins. Other CPU commands,
    /// including the terrain and editor overlays, keep the original buffer.
    pub fn blend(&self, source: Range) -> Option<Range> {
        let idx = self.alpha.iter().position(|&r| r == source && r.1 > 0)?;
        let before = if idx == 0 { 0 } else { self.alpha[0].1 };
        Some((self.bin(PICK_BINS) + u64::from(before) * STRIDE, source.1))
    }
}

impl Cache {
    /// Build with the other picking pipelines, before the first frame.
    /// Only the size of the indirect output depends on the scene.
    pub fn new(device: &wgpu::Device) -> Self {
        let module = device.create_compute_module(wgpu::ShaderModuleDescriptor {
            label: Some("drawn pick bounds"),
            source: wgpu::ShaderSource::Wgsl(SOURCE.into()),
        });
        let pipeline = device.create_compute_pipeline_cached(&wgpu::ComputePipelineDescriptor {
            label: Some("drawn pick bounds"),
            layout: None,
            module: &module,
            entry_point: Some("trim_pick"),
            compilation_options: Default::default(),
            cache: None,
        });
        let uniform = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("drawn pick sides"),
            size: std::mem::size_of::<Bounds>() as u64,
            usage: U::UNIFORM | U::COPY_DST,
            mapped_at_creation: false,
        });
        Self {
            pipeline,
            uniform,
            out: None,
            retry: Backoff::default(),
        }
    }

    pub fn prepare(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, v: View<'_>) -> Option<Filter> {
        let c = v.cull;
        let limits = device.limits();
        let storage = limits.max_storage_buffer_binding_size;
        let inputs = [c.faces, c.table, c.spheres, c.bins, c.counts, v.commands];
        if inputs.iter().any(|b| b.size() > storage || !b.usage().contains(U::STORAGE))
            || c.slots == 0
            || c.slots > c.cap
            || c.objects == 0
            || !v.eye.into_iter().chain(v.curve).all(f32::is_finite)
        {
            return None;
        }
        let first = |(offset, n): Range| -> Option<u32> {
            (offset.is_multiple_of(STRIDE) && offset.checked_add(u64::from(n) * STRIDE)? <= v.commands.size())
                .then_some(u32::try_from(offset / STRIDE).ok()?)
        };
        let [a, b] = v.alpha;
        let n = a.1.checked_add(b.1)?;
        let cap = c.slots;
        let required = (u64::from(cap) * PICK_BINS as u64 + u64::from(n)) * STRIDE;
        // A very large list, a device limit or allocation pressure simply
        // leaves both passes of the pick on the original lists.
        if required > storage.min(limits.max_buffer_size).min(32 << 20)
            || cap.max(n).div_ceil(128) > limits.max_compute_workgroups_per_dimension
        {
            return None;
        }
        let params = Bounds {
            planes: sides(v.projection)?,
            eye: v.eye,
            curve: v.curve,
            sizes: [c.cap, c.slots, c.objects, cap],
            alpha: [first(a)?, a.1, first(b)?, b.1],
        };
        if self.out.as_ref().is_none_or(|out| out.size() < required) {
            let now = Instant::now();
            if !self.retry.ready(now) {
                return None;
            }
            let size = required.next_power_of_two().min(storage).min(limits.max_buffer_size);
            let result = crate::gpu_alloc::try_buffer(
                device,
                &wgpu::BufferDescriptor {
                    label: Some("drawn pick commands"),
                    size,
                    usage: U::INDIRECT | U::STORAGE | U::COPY_DST | U::COPY_SRC,
                    mapped_at_creation: false,
                },
            );
            match result {
                Ok(buffer) => {
                    self.out = Some(buffer);
                    self.retry.succeeded();
                }
                Err(_) => {
                    self.retry.failed(now);
                    return None;
                }
            }
        }
        let out = self.out.as_ref()?;
        queue.write_buffer(&self.uniform, 0, bytemuck::bytes_of(&params));
        let buffers = [&self.uniform, c.faces, c.table, c.spheres, c.bins, c.counts, v.commands, out];
        let entries = std::array::from_fn::<_, 8, _>(|i| wgpu::BindGroupEntry {
            binding: i as u32,
            resource: buffers[i].as_entire_binding(),
        });
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("drawn pick bounds"),
            layout: &self.pipeline.get_bind_group_layout(0),
            entries: &entries,
        });
        Some(Filter {
            pipeline: self.pipeline.clone(),
            group,
            buffer: out.clone(),
            cap,
            alpha: v.alpha,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gpu_cull::{BIN_WEATHER, BINS};
    use crate::gpu_cull::{CullFace, CullObject, FACE_OLD_LEVEL, object_flags};
    use wgpu::util::DeviceExt;

    #[test]
    fn planes_surround_the_pick_and_its_footprint() {
        use glam::Vec4;
        assert!(sides(Mat4::ZERO).is_none());
        // Reverse-Z perspective, near plane at 0.1 and infinite far plane.
        let camera = Mat4::from_cols(Vec4::X * 1.1, Vec4::Y * 1.8, -Vec4::W, Vec4::Z * 0.1);
        for (x, y) in [(0, 0), (200, 820), (1919, 1016)] {
            let m = crate::drawn_pick::narrow(x, y, 1920, 1017) * camera;
            let sides = sides(m).unwrap();
            for z in [0.001, 0.1, 0.9] {
                for dx in [-1.0, 0.0, 1.0] {
                    for dy in [-1.0, 0.0, 1.0] {
                        let p = m.inverse() * Vec4::new(dx, dy, z, 1.0);
                        for plane in sides {
                            let q = Vec4::from_array(plane);
                            assert!((q.truncate().length() - 1.0).abs() < 1e-5);
                            assert!(q.dot(p / p.w) > 0.0);
                        }
                    }
                }
            }
        }
        let sides = sides(Mat4::IDENTITY).unwrap();
        assert!(
            sides
                .into_iter()
                .any(|q| Vec4::from_array(q).dot(Vec4::new(-8.0, 3.0, 1.0, 1.0)) < -1.0)
        );
    }

    #[test]
    fn pick_shader_matches_cull_flags_and_structs() {
        use naga::valid::{Capabilities, ValidationFlags, Validator};
        let m = naga::front::wgsl::parse_str(SOURCE).unwrap_or_else(|e| panic!("{}", e.emit_to_string(SOURCE)));
        Validator::new(ValidationFlags::all(), Capabilities::all())
            .validate(&m)
            .unwrap_or_else(|e| panic!("{}", e.emit_to_string(SOURCE)));
        for (name, value) in [
            ("OBJ_ACTIVE", object_flags::ACTIVE),
            ("OBJ_BOUNDED", object_flags::BOUNDED),
            ("OBJ_POSED", object_flags::POSED),
            ("FACE_OLD_LEVEL", FACE_OLD_LEVEL),
        ] {
            assert!(SOURCE.contains(&format!("const {name}: u32 = {value}u;")));
        }
        assert!(SOURCE.contains(&format!("const BINS: u32 = {PICK_BINS}u;")));
        assert!(SOURCE.contains(&format!("const BIN_WEATHER: u32 = {BIN_WEATHER}u;")));
        for (name, size) in [
            ("CullFace", std::mem::size_of::<CullFace>()),
            ("CullObject", std::mem::size_of::<CullObject>()),
            ("Bounds", std::mem::size_of::<Bounds>()),
            ("Draw", STRIDE as usize),
        ] {
            let (_, ty) = m.types.iter().find(|(_, ty)| ty.name.as_deref() == Some(name)).unwrap();
            assert!(
                matches!(ty.inner, naga::TypeInner::Struct { span, .. } if span as usize == size),
                "{name}"
            );
        }
    }

    #[test]
    fn gpu_pick_keeps_ties_unknown_bounds_and_stale_records_in_order() {
        let _gpu = crate::test_gpu::lock();
        let instance = wgpu::Instance::default();
        let Ok(adapter) = pollster::block_on(instance.request_adapter(&Default::default())) else {
            return;
        };
        let (device, queue) = pollster::block_on(adapter.request_device(&Default::default())).unwrap();
        let upload = |contents: &[u8]| {
            device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: None,
                contents,
                usage: U::STORAGE,
            })
        };
        let mut objects = [CullObject {
            flags: object_flags::ACTIVE | object_flags::BOUNDED,
            sphere: [9.0, 0.0, 0.0, 0.25],
            ..CullObject::NONE
        }; 8];
        let mut spheres = [[9.0f32, 0.0, 0.0, 0.25]; 8];
        spheres[0][0] = 0.0;
        spheres[1][0] = 2.24;
        objects[2].flags &= !object_flags::BOUNDED;
        objects[3].flags |= object_flags::POSED;
        objects[4].flags |= object_flags::POSED;
        spheres[4][3] = 0.7;
        // (the sign: water or snow on it)
        spheres[7][3] = -0.25;
        let mut faces = Vec::new();
        let mut draws = Vec::new();
        for i in 0..8 {
            let f = CullFace {
                index_count: 21,
                first_index: 102 + i * 21,
                base_vertex: i as i32,
                object: i,
                bits: 1,
                ..CullFace::NONE
            };
            draws.push(DrawIndexedIndirect {
                index_count: f.index_count,
                instance_count: 1,
                first_index: f.first_index,
                base_vertex: f.base_vertex,
                first_instance: i,
            });
            faces.push(f);
        }
        faces[5].bits |= FACE_OLD_LEVEL;
        faces[6].first_index += 3;
        let slots = 8;
        let mut cmd = draws.repeat(PICK_BINS);
        cmd[2 * 8 + 4].instance_count = 0;
        cmd[5 * 8 + 4].instance_count = 0;
        // (the other four from `BIN_WEATHER` on, the bins between and after
        // not drawn)
        let mut listed = draws.repeat(BINS);
        listed[..MAIN_BINS * 8].copy_from_slice(&cmd[..MAIN_BINS * 8]);
        listed[BIN_WEATHER * 8..(BIN_WEATHER + MAIN_BINS) * 8].copy_from_slice(&cmd[MAIN_BINS * 8..]);
        let bins = upload(bytemuck::cast_slice(&listed));
        let counts = upload(bytemuck::cast_slice(&[slots; BINS]));
        let table = upload(bytemuck::cast_slice(&objects));
        let spheres = upload(bytemuck::cast_slice(&spheres));
        let faces = upload(bytemuck::cast_slice(&faces));
        let blend = upload(bytemuck::cast_slice(&draws));
        let mut cache = Cache::new(&device);
        assert!(cache.out.is_none());
        let sel = cache
            .prepare(
                &device,
                &queue,
                View {
                    cull: Casters {
                        faces: &faces,
                        table: &table,
                        bins: &bins,
                        counts: &counts,
                        cap: slots,
                        slots,
                        spheres: &spheres,
                        objects: slots,
                    },
                    commands: &blend,
                    alpha: [(4 * STRIDE, 4), (0, 4)],
                    projection: Mat4::IDENTITY,
                    eye: [0.0; 4],
                    curve: [0.0; 4],
                },
            )
            .unwrap();
        assert_eq!(sel.blend((4 * STRIDE, 4)), Some((64 * STRIDE, 4)));
        assert_eq!(sel.blend((0, 4)), Some((68 * STRIDE, 4)));
        assert_eq!(sel.blend((0, 1)), None);
        let size = 72 * STRIDE;
        let dest = device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: crate::readback::readback_size(size),
            usage: U::COPY_DST | U::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder = device.create_command_encoder(&Default::default());
        sel.encode(&mut encoder);
        encoder.copy_buffer_to_buffer(&sel.buffer, 0, &dest, 0, size);
        queue.submit([encoder.finish()]);
        dest.map_async(wgpu::MapMode::Read, .., |result| result.unwrap());
        device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
        let bytes = dest.get_mapped_range(..).unwrap();
        cmd.extend_from_slice(&draws[4..]);
        cmd.extend_from_slice(&draws[..4]);
        for d in &mut cmd {
            if matches!(d.first_instance, 4 | 7) && d.instance_count > 0 {
                d.index_count = 0;
            }
        }
        assert_eq!(bytemuck::cast_slice::<_, u8>(&cmd), &bytes[..size as usize]);
    }
}

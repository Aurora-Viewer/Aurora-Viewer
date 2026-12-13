//! Share a rigged mesh's joint products between its faces and raster
//! passes. Only the mapping changes on the CPU. The GPU recomputes from
//! the actual palettes and inverse binds of each frame, including after a
//! slot is recycled or an avatar changes shape.

use crate::arena::RangeAllocator;
use crate::compute_modules::ComputeModules;
use crate::gpu_alloc::{Backoff, try_buffer};
use crate::gpu_cull::GpuTable;
use crate::pipeline_cache::CachedPipelines;
use crate::types::{AVATAR_WET_BLOCKS, AVATAR_WET_JOINTS, DrawRecord, flags};
use crate::writes::GpuWrites;
use std::collections::HashMap;

// Bound the extra storage to 16 MiB for both poses and 1 MiB of jobs. A
// face without room still takes the original vertex path. identity.z bit
// zero is the foliage marker, bits 1..19 hold the one-based offset and
// the high bits the joint count. Never index a neighbouring mesh.
const CAPACITY: u32 = 1 << 17;
const PAIR_BYTES: u64 = 2 * 64;
const COUNT_SHIFT: u32 = 20;
// Group 1 already uses six vertex storage buffers, with a seventh in
// group 0. Keep one binding for the two avatar tables. Only the fixed
// prefix persists between frames, and the compute pass binds the tail.
const WET_BYTES: u64 = (AVATAR_WET_BLOCKS * AVATAR_WET_JOINTS * 16) as u64;

/// Prioritize the original draw data if the GPU refused an allocation.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Budget {
    /// Missing inputs. Do not mix valid products with zero matrices.
    Direct,
    /// Inputs fit but a different required table is waiting for space.
    Existing,
    Grow,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct Key {
    palette: u32,
    binds: u32,
    count: u32,
}

impl Key {
    fn fill(self, slots: &mut [[u32; 2]]) {
        for (i, slot) in slots.iter_mut().enumerate() {
            *slot = [self.palette + 1, self.binds + i as u32];
        }
    }

    fn new(rec: &DrawRecord, count: u32) -> Self {
        Self {
            palette: rec.flags[1],
            binds: rec.flags[2],
            count,
        }
    }
}

struct Ranges {
    free: RangeAllocator,
    // One entry even for layered garments sharing both the skeleton and mesh.
    users: HashMap<Key, (u32, u32)>,
}

impl Ranges {
    fn new(capacity: u32) -> Self {
        Self {
            free: RangeAllocator::new(capacity),
            users: HashMap::new(),
        }
    }

    fn acquire(&mut self, key: Key, write: impl FnOnce(std::ops::Range<usize>, Key)) -> Option<u32> {
        // The high bit of the one-based palette index stays zero for
        // the rounding barriers in skin_products.wgsl.
        if !(1..=256).contains(&key.count) || key.palette >= 0x7fff_ffff || key.binds.checked_add(key.count).is_none() {
            return None;
        }
        if let Some((base, users)) = self.users.get_mut(&key) {
            *users += 1;
            return Some(*base);
        }
        let base = self.free.alloc(key.count)?;
        write(base as usize..(base + key.count) as usize, key);
        self.users.insert(key, (base, 1));
        Some(base)
    }

    fn release(&mut self, key: Key, clear: impl FnOnce(std::ops::Range<usize>)) {
        let Some((base, users)) = self.users.get_mut(&key) else { return };
        *users -= 1;
        if *users == 0 {
            let base = *base;
            self.users.remove(&key);
            self.free.free(base, key.count);
            clear(base as usize..(base + key.count) as usize);
        }
    }
}

pub(crate) struct Products {
    pub(crate) direct: bool,
    ranges: Ranges,
    jobs: GpuTable<[u32; 2]>,
    pub(crate) buffer: wgpu::Buffer,
    backoff: Backoff,
    limit: u64,
}

impl Products {
    fn desc(n: u64) -> wgpu::BufferDescriptor<'static> {
        wgpu::BufferDescriptor {
            label: Some("avatar wet memory and skin products"),
            size: WET_BYTES + n * PAIR_BYTES,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        }
    }

    pub(crate) fn new(device: &wgpu::Device) -> Self {
        let limits = device.limits();
        let bytes = limits.max_buffer_size.min(limits.max_storage_buffer_binding_size);
        // Compare both paths in the same offline build with identical
        // vertices, draw order, poses and rendering settings. An empty
        // pool exercises the ordinary fallback on every allocation.
        let capacity = if std::env::var_os("AURORA_DEMO").is_some() && std::env::var("AURORA_DEMO_SKIN_DIRECT").as_deref() == Ok("1") {
            log::info!("demo skinning: direct joint products");
            0
        } else {
            CAPACITY
        };
        Self {
            direct: false,
            ranges: Ranges::new(capacity),
            jobs: GpuTable::new(device, "skin jobs", 1024, [0; 2]),
            buffer: device.create_buffer(&Self::desc(1024)),
            backoff: Backoff::default(),
            limit: (bytes.saturating_sub(WET_BYTES) / PAIR_BYTES).min(u64::from(CAPACITY)),
        }
    }

    pub(crate) fn attach(&mut self, rec: &mut DrawRecord, count: u32) {
        if rec.flags[0] & flags::SKINNED != 0
            && let Some(base) = self
                .ranges
                .acquire(Key::new(rec, count), |r, key| key.fill(self.jobs.rewrite_unwatched(r)))
        {
            rec.identity[2] |= ((base + 1) << 1) | (count << COUNT_SHIFT);
        }
    }

    pub(crate) fn detach(&mut self, rec: &mut DrawRecord) {
        let count = rec.identity[2] >> COUNT_SHIFT;
        if count != 0 {
            self.ranges
                .release(Key::new(rec, count), |r| self.jobs.rewrite_unwatched(r).fill([0; 2]));
            rec.identity[2] &= DrawRecord::FOLIAGE;
        }
    }

    /// Bytes of new buffers this frame. A change to either replaces the
    /// bindings cached on the render thread.
    pub(crate) fn flush(&mut self, device: &wgpu::Device, writes: &mut GpuWrites, can_grow: bool) -> u64 {
        self.jobs.trim_fill();
        if self.jobs.is_empty() {
            return 0;
        }
        if !can_grow {
            self.jobs.flush_existing(writes);
            return 0;
        }
        let generation = self.jobs.generation;
        self.jobs.flush(device, writes);
        let job_bytes = self.jobs.buffer().size();
        let mut grown = if generation != self.jobs.generation { job_bytes } else { 0 };
        // Never expose a matrix without a corresponding uploaded job.
        // If a large allocation failed, retry only what is still in use.
        let capacity = (self.jobs.len().next_power_of_two() as u64).min(job_bytes / 8).min(self.limit);
        let needed = self.jobs.len() as u64;
        if WET_BYTES + needed.min(capacity) * PAIR_BYTES > self.buffer.size() && self.backoff.ready(std::time::Instant::now()) {
            let result = try_buffer(device, &Self::desc(capacity)).or_else(|err| {
                if needed < capacity && WET_BYTES + needed * PAIR_BYTES > self.buffer.size() {
                    try_buffer(device, &Self::desc(needed))
                } else {
                    Err(err)
                }
            });
            match result {
                Ok(buffer) => {
                    let mut encoder = device.create_command_encoder(&Default::default());
                    encoder.copy_buffer_to_buffer(&self.buffer, 0, &buffer, 0, WET_BYTES);
                    writes.submit(vec![encoder]);
                    grown += buffer.size();
                    self.buffer = buffer;
                    self.backoff.succeeded();
                }
                Err(_) => self.backoff.failed(std::time::Instant::now()),
            }
        }
        grown
    }

    pub(crate) fn frame(&self) -> Frame {
        let count = if self.direct { 0 } else { self.jobs.len() as u32 };
        Frame {
            jobs: self.jobs.buffer().clone(),
            buffer: self.buffer.clone(),
            groups: count.min(((self.buffer.size() - WET_BYTES) / PAIR_BYTES) as u32).div_ceil(64 / 4),
            direct: self.direct,
        }
    }
}

#[derive(Clone)]
pub(crate) struct Frame {
    jobs: wgpu::Buffer,
    pub(crate) buffer: wgpu::Buffer,
    pub(crate) groups: u32,
    direct: bool,
}

impl Frame {
    pub(crate) fn vertex_binding(&self) -> wgpu::BindingResource<'_> {
        // The shader needs the wet memory and one element of the runtime
        // array. One matrix yields zero pairs, forcing product_start to
        // return zero for every face without another per-vertex branch.
        wgpu::BindingResource::Buffer(wgpu::BufferBinding {
            buffer: &self.buffer,
            offset: 0,
            size: if self.direct { wgpu::BufferSize::new(WET_BYTES + 64) } else { None },
        })
    }
}

pub(crate) struct Prepare {
    pipeline: wgpu::ComputePipeline,
    group: Option<((u64, u64), wgpu::BindGroup)>,
}

impl Prepare {
    pub(crate) fn new(device: &wgpu::Device) -> Self {
        let module = device.create_compute_module(wgpu::ShaderModuleDescriptor {
            label: Some("skin products"),
            source: wgpu::ShaderSource::Wgsl(include_str!("shaders/skin_products.wgsl").into()),
        });
        let pipeline = device.create_compute_pipeline_cached(&wgpu::ComputePipelineDescriptor {
            label: Some("skin products"),
            layout: None,
            module: &module,
            entry_point: Some("prepare"),
            compilation_options: Default::default(),
            cache: None,
        });
        Self { pipeline, group: None }
    }

    pub(crate) fn dispatch(
        &mut self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        (frame, motion): (&Frame, bool),
        records_key: (u64, u64),
        (palettes, previous, skin_binds): (&wgpu::Buffer, &wgpu::Buffer, &wgpu::Buffer),
        timestamp_writes: Option<wgpu::ComputePassTimestampWrites>,
    ) {
        if frame.groups == 0 {
            self.group = None;
            return;
        }
        if self.group.as_ref().is_none_or(|(key, _)| *key != records_key) {
            let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("skin products"),
                layout: &self.pipeline.get_bind_group_layout(0),
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: frame.jobs.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: palettes.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: skin_binds.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 3,
                        resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                            buffer: &frame.buffer,
                            offset: WET_BYTES,
                            size: None,
                        }),
                    },
                    wgpu::BindGroupEntry {
                        binding: 4,
                        resource: previous.as_entire_binding(),
                    },
                ],
            });
            self.group = Some((records_key, group));
        }
        if let Some((_, group)) = &self.group {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("skin products"),
                timestamp_writes,
            });
            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(0, group, &[]);
            pass.dispatch_workgroups(frame.groups, if motion { 2 } else { 1 }, 1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn faces_share_a_product_only_with_the_same_mesh_and_wearer() {
        let mut ranges = Ranges::new(CAPACITY);
        let key = Key {
            palette: 0,
            binds: 3,
            count: 4,
        };
        assert_eq!(Ranges::new(0).acquire(key, |_, _| panic!("no storage")), None);
        let mut jobs = [[0u32; 2]; 12];
        assert_eq!(ranges.acquire(key, |r, key| key.fill(&mut jobs[r])), Some(0));
        assert_eq!(&jobs[..4], &[[1, 3], [1, 4], [1, 5], [1, 6]]);
        assert_eq!(ranges.acquire(key, |_, _| panic!("duplicate upload")), Some(0));
        let other = Key { palette: 277, ..key };
        assert_eq!(ranges.acquire(other, |r, key| key.fill(&mut jobs[r])), Some(4));
        assert_eq!(jobs[4], [278, 3]);
        ranges.release(key, |_| panic!("still shared"));
        assert_eq!(ranges.acquire(Key { binds: 7, ..key }, |r, key| key.fill(&mut jobs[r])), Some(8));
        ranges.release(key, |r| jobs[r].fill([0; 2]));
        assert_eq!(jobs[..4], [[0; 2]; 4]);
        assert_eq!(jobs[4], [278, 3]);
        assert_eq!(ranges.acquire(Key { binds: 11, ..other }, |r, key| key.fill(&mut jobs[r])), Some(0));
        assert_eq!(jobs[3], [278, 14]);
    }

    #[test]
    #[ignore = "requires a GPU"]
    fn gpu_skin_products_follow_records_and_keep_wet_memory_on_growth() {
        let _gpu = crate::test_gpu::lock();
        let instance = wgpu::Instance::default();
        let Ok(adapter) = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default())) else {
            eprintln!("no GPU adapter: skipped");
            return;
        };
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default())).expect("GPU device");
        let mut records = crate::arena::RecordStore::new(&device);
        let rec = DrawRecord {
            flags: [flags::SKINNED, 7, 3, 0],
            ..Default::default()
        };
        let a = records.alloc_rigged(rec, 256);
        let b = records.alloc_rigged(rec, 256);
        let copy = *records.get(a).unwrap();
        assert_eq!(copy.identity[2], (256 << COUNT_SHIFT) | 2);
        let plain = records.alloc(copy);
        assert_eq!(records.get(plain).unwrap().identity[2], 0);
        use crate::RiggedCoverage;
        assert_eq!(records.rigged_coverage(a), RiggedCoverage::UniformOpaque);
        let mut tinted = rec;
        tinted.base_color[3] = 0.35;
        records.set(a, tinted);
        records.set_placement(a, rec.model, Some(99));
        assert_eq!(records.rigged_coverage(a), RiggedCoverage::Fringe);
        tinted.base_color[3] = 0.75;
        records.set_if_changed(a, tinted);
        assert_eq!(records.rigged_coverage(a), RiggedCoverage::UniformHalf);
        tinted.tex[0] = 100;
        records.set_if_changed(a, tinted);
        assert_eq!(records.rigged_coverage(a), RiggedCoverage::Half);
        tinted.flags[0] |= flags::PORTAL_EFFECT;
        records.set_if_changed(a, tinted);
        assert_eq!(records.rigged_coverage(a), RiggedCoverage::Opaque);
        tinted.flags[0] &= !flags::PORTAL_EFFECT;
        records.set_if_changed(a, tinted);
        assert_eq!(records.rigged_coverage(a), RiggedCoverage::Half);
        assert_eq!(records.get(a).unwrap().identity[2], copy.identity[2]);
        records.free(a);
        assert_eq!(records.rigged_coverage(a), RiggedCoverage::Opaque);
        assert_eq!(records.rigged_coverage(u32::MAX), RiggedCoverage::Opaque);
        assert_eq!(records.skin_products.jobs.get(0), Some(&[8, 3]));
        let mut changed = copy;
        changed.flags[1] += 1;
        records.set(b, changed);
        assert_eq!(records.get(b).unwrap().identity[2], 0);
        assert_eq!(records.skin_products.jobs.get(0), Some(&[0; 2]));
        let mut writes = GpuWrites::default();
        let wet = [0x5a_u8; 16];
        writes.write_buffer(&records.skin_products.buffer, WET_BYTES - 16, &wet);
        let mut slots = Vec::new();
        for i in 0..5 {
            let mut r = rec;
            r.flags[2] += i;
            slots.push(records.alloc_rigged(r, 256));
        }
        assert_eq!(slots[0], a);
        assert_eq!(records.rigged_coverage(a), RiggedCoverage::UniformOpaque);
        let before = records.generation;
        // Even when growth has to wait, every existing range has a job.
        records.flush_frame(&device, &mut writes, Budget::Existing);
        assert_eq!(records.generation, before);
        assert_eq!(records.skin_products.frame().groups, 64);
        records.flush(&device, &mut writes);
        assert!(records.generation > before);
        assert_eq!(records.skin_products.frame().groups, 80);
        assert!(records.skin_products.buffer.size() >= WET_BYTES + 1280 * PAIR_BYTES);
        writes.replay(&mut crate::writes::QueueSink(&queue));
        let dst = device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: crate::readback::readback_size(128),
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let mut encoder = device.create_command_encoder(&Default::default());
        encoder.copy_buffer_to_buffer(&records.skin_products.buffer, WET_BYTES - 16, &dst, 0, 16);
        queue.submit([encoder.finish()]);
        dst.map_async(wgpu::MapMode::Read, .., |_| {});
        device.poll(wgpu::PollType::wait_indefinitely()).expect("poll");
        assert_eq!(&dst.get_mapped_range(..).expect("mapped")[..16], &wet);
        dst.unmap();

        // A new pose must reach an existing range even when no CPU
        // mapping changed. Replacing the palette must also rebind it.
        use glam::Mat4;
        let storage = |size| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: None,
                size,
                usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            })
        };
        let binds = storage(4 * 80);
        let identity = Mat4::IDENTITY.to_cols_array();
        let bind = crate::SkinBind {
            inverse_bind: Mat4::IDENTITY.to_cols_array_2d(),
            joint: [0; 4],
        };
        queue.write_buffer(&binds, 3 * 80, bytemuck::bytes_of(&bind));
        let mut palettes = storage(8 * 64);
        let previous = storage(8 * 64);
        let mut prepare = Prepare::new(&device);
        let frame = records.skin_products.frame();
        let mut saved = identity;
        for (generation, x, motion) in [
            (0, 0.25, true),
            (0, 0.625, false),
            (1, -0.5, true),
            (2, 0.125, true),
            (3, -0.375, true),
        ] {
            if generation == 1 {
                palettes = storage(9 * 64);
            }
            let mut pose = identity;
            pose[0] = x;
            queue.write_buffer(&palettes, 7 * 64, bytemuck::bytes_of(&pose));
            let mut last = identity;
            last[1] = -x;
            queue.write_buffer(&previous, 7 * 64, bytemuck::bytes_of(&last));
            // While history allocation is pending both bindings refer
            // to this pose. Recovery must rebind the distinct history.
            let history = if generation == 2 {
                last = pose;
                &palettes
            } else {
                &previous
            };
            let mut encoder = device.create_command_encoder(&Default::default());
            if motion {
                saved = last;
            }
            prepare.dispatch(
                &device,
                &mut encoder,
                (&frame, motion),
                (records.generation, generation),
                (&palettes, history, &binds),
                None,
            );
            encoder.copy_buffer_to_buffer(&frame.buffer, WET_BYTES, &dst, 0, 64);
            let offset = WET_BYTES + (frame.buffer.size() - WET_BYTES) / 2;
            encoder.copy_buffer_to_buffer(&frame.buffer, offset, &dst, 64, 64);
            queue.submit([encoder.finish()]);
            dst.map_async(wgpu::MapMode::Read, .., |_| {});
            device.poll(wgpu::PollType::wait_indefinitely()).expect("poll");
            {
                let bytes = dst.get_mapped_range(..).expect("mapped");
                let values = crate::readback::f32s(&bytes[..128]);
                assert!(values.iter().all(|v| v.is_finite()));
                assert_eq!(&values[..16], &pose);
                assert_eq!(&values[16..], &saved);
            }
            dst.unmap();
        }
        for slot in slots {
            records.free(slot);
        }
        records.flush(&device, &mut writes);
        assert_eq!(records.skin_products.frame().groups, 0);
        assert!(records.skin_products.jobs.is_empty());
        // A short-lived burst must not cause another growth after all
        // but the first mesh have gone away.
        let generation = records.generation;
        let first = records.alloc_rigged(rec, 256);
        let mut burst = Vec::new();
        for i in 1..16 {
            let mut r = rec;
            r.flags[2] += i;
            burst.push(records.alloc_rigged(r, 256));
        }
        for slot in burst {
            records.free(slot);
        }
        records.flush(&device, &mut writes);
        assert_eq!(records.generation, generation);
        assert_eq!(records.skin_products.jobs.len(), 256);
        // A missing source suspends products without losing the job.
        // Recreate the vertex binding only at each transition.
        for _ in 0..2 {
            records.flush_frame(&device, &mut writes, Budget::Direct);
            let frame = records.skin_products.frame();
            assert_eq!(records.generation, generation + 1);
            assert_eq!(frame.groups, 0);
            let wgpu::BindingResource::Buffer(binding) = frame.vertex_binding() else {
                unreachable!()
            };
            assert_eq!(binding.size.unwrap().get(), WET_BYTES + 64);
        }
        records.flush_frame(&device, &mut writes, Budget::Existing);
        let frame = records.skin_products.frame();
        assert_eq!(records.generation, generation + 2);
        assert_eq!(frame.groups, 16);
        let wgpu::BindingResource::Buffer(binding) = frame.vertex_binding() else {
            unreachable!()
        };
        assert!(binding.size.is_none());
        records.free(first);
    }

    #[test]
    fn product_budget_falls_back_without_aliasing_and_recovers() {
        let mut ranges = Ranges::new(CAPACITY);
        let key = Key {
            palette: 0,
            binds: 0,
            count: 256,
        };
        for count in [0, 257] {
            assert_eq!(ranges.acquire(Key { count, ..key }, |_, _| unreachable!()), None);
        }
        for invalid in [
            Key {
                palette: 0x7fff_ffff,
                ..key
            },
            Key { binds: u32::MAX, ..key },
        ] {
            assert_eq!(ranges.acquire(invalid, |_, _| unreachable!()), None);
        }
        for palette in (0..CAPACITY).step_by(256) {
            assert_eq!(ranges.acquire(Key { palette, ..key }, |_, _| {}), Some(palette));
        }
        let extra = Key { palette: CAPACITY, ..key };
        assert_eq!(ranges.acquire(extra, |_, _| unreachable!()), None);
        ranges.release(key, |_| {});
        assert_eq!(ranges.acquire(extra, |_, _| {}), Some(0));
        assert_eq!(WET_BYTES, 8192 * 16);
        assert!(crate::common_wgsl().contains("wet: array<vec4<u32>, 8192>"));
    }
}

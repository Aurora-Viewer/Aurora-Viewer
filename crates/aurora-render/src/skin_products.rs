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

// Bound the extra storage to 24 MiB for the current, previous and shadow
// products and 1 MiB of jobs. A face without room still takes the original
// vertex path. In identity.z, bit zero is the foliage marker, bits 1..18
// hold the one-based offset, bit 19 is the mark of a face that is not rigged
// (`DrawRecord::OWN_NORMALS`) and the high bits hold the joint count.
const CAPACITY: u32 = 1 << 17;
const JOBS_PER_GROUP: usize = 64 / 4;
const PRODUCT_PLANES: u64 = 3;
const JOINT_BYTES: u64 = PRODUCT_PLANES * 64;
const COUNT_SHIFT: u32 = 20;
const _: () = assert!(CAPACITY << 1 < DrawRecord::OWN_NORMALS && DrawRecord::MARKS >> COUNT_SHIFT == 0);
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

/// Keep every product at its stable mesh offset. Each empty group in
/// the dispatched prefix borrows one live group beyond it. Only the
/// first job of a hole carries the redirect, in its unused bind word.
#[derive(Default)]
struct Dispatch {
    live: Vec<u8>,
    changed: bool,
    groups: u32,
}

impl Dispatch {
    fn update(&mut self, range: &std::ops::Range<usize>, added: bool) {
        let end = range.end.div_ceil(JOBS_PER_GROUP);
        if self.live.len() < end {
            self.live.resize(end, 0);
        }
        for i in range.start / JOBS_PER_GROUP..end {
            let start = i * JOBS_PER_GROUP;
            let count = (range.end.min(start + JOBS_PER_GROUP) - range.start.max(start)) as u8;
            let old = self.live[i];
            self.live[i] = if added { old + count } else { old - count };
            self.changed |= (old == 0) != (self.live[i] == 0);
        }
    }

    fn schedule(&mut self, mut redirect: impl FnMut(usize, u32)) {
        if !self.changed {
            return;
        }
        let groups = self.live.iter().filter(|&&n| n != 0).count();
        let mut tail = (groups..self.live.len()).filter(|&i| self.live[i] != 0);
        for (i, &n) in self.live.iter().enumerate() {
            // Also clear old redirects in partially reused groups and
            // past the new end before trimming the job table.
            let target = if i < groups && n == 0 {
                tail.next().expect("one live group per hole") * JOBS_PER_GROUP
            } else {
                0
            };
            redirect(i * JOBS_PER_GROUP, target as u32);
        }
        while self.live.last() == Some(&0) {
            self.live.pop();
        }
        self.groups = groups as u32;
        self.changed = false;
    }
}

pub(crate) struct Products {
    pub(crate) direct: bool,
    ranges: Ranges,
    jobs: GpuTable<[u32; 2]>,
    dispatch: Dispatch,
    pub(crate) buffer: wgpu::Buffer,
    backoff: Backoff,
    limit: u64,
}

impl Products {
    fn desc(n: u64) -> wgpu::BufferDescriptor<'static> {
        wgpu::BufferDescriptor {
            label: Some("avatar wet memory and skin products"),
            // Even a device with no room for a joint needs one matrix
            // for the runtime array in Frame::vertex_binding.
            size: WET_BYTES + (n * JOINT_BYTES).max(64),
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        }
    }

    pub(crate) fn new(device: &wgpu::Device) -> Self {
        let limits = device.limits();
        let bytes = limits.max_buffer_size.min(limits.max_storage_buffer_binding_size);
        let limit = (bytes.saturating_sub(WET_BYTES) / JOINT_BYTES).min(u64::from(CAPACITY));
        // Compare both paths in the same offline build with identical
        // vertices, draw order, poses and rendering settings. An empty
        // pool exercises the ordinary fallback on every allocation.
        let capacity = if std::env::var_os("AURORA_DEMO").is_some() && std::env::var("AURORA_DEMO_SKIN_DIRECT").as_deref() == Ok("1") {
            log::info!("demo skinning: direct joint products");
            0
        } else {
            limit as u32
        };
        Self {
            direct: false,
            ranges: Ranges::new(capacity),
            jobs: GpuTable::new(device, "skin jobs", 1024, [0; 2]),
            dispatch: Dispatch::default(),
            buffer: device.create_buffer(&Self::desc(1024.min(limit))),
            backoff: Backoff::default(),
            limit,
        }
    }

    pub(crate) fn attach(&mut self, rec: &mut DrawRecord, count: u32) {
        if rec.flags[0] & flags::SKINNED != 0
            && let Some(base) = self.ranges.acquire(Key::new(rec, count), |r, key| {
                self.dispatch.update(&r, true);
                key.fill(self.jobs.rewrite_unwatched(r));
            })
        {
            rec.identity[2] |= ((base + 1) << 1) | (count << COUNT_SHIFT);
        }
    }

    pub(crate) fn detach(&mut self, rec: &mut DrawRecord) {
        let count = rec.identity[2] >> COUNT_SHIFT;
        if count != 0 {
            self.ranges.release(Key::new(rec, count), |r| {
                self.dispatch.update(&r, false);
                self.jobs.rewrite_unwatched(r).fill([0; 2]);
            });
            rec.identity[2] &= DrawRecord::MARKS;
        }
    }

    /// Bytes of new buffers this frame. A change to either replaces the
    /// bindings cached on the render thread.
    pub(crate) fn flush(&mut self, device: &wgpu::Device, writes: &mut GpuWrites, can_grow: bool) -> u64 {
        self.dispatch.schedule(|i, target| {
            if self.jobs.get(i).is_some_and(|job| job[0] == 0) {
                self.jobs.set(i, [0, target]);
            }
        });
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
        if WET_BYTES + needed.min(capacity) * JOINT_BYTES > self.buffer.size() && self.backoff.ready(std::time::Instant::now()) {
            let result = try_buffer(device, &Self::desc(capacity)).or_else(|err| {
                if needed < capacity && WET_BYTES + needed * JOINT_BYTES > self.buffer.size() {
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
        // Jobs already in the prefix stay in place. If growth was
        // refused, every group that still fits keeps its dispatch.
        let joints = ((self.buffer.size() - WET_BYTES) / JOINT_BYTES) as u32;
        let groups = self.dispatch.groups.min(joints.div_ceil(JOBS_PER_GROUP as u32));
        Frame {
            jobs: self.jobs.buffer().clone(),
            buffer: self.buffer.clone(),
            groups: if self.direct { 0 } else { groups },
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
    /// The wet memory alone, for the culling (gpu_cull.rs).
    pub(crate) fn wet_binding(&self) -> wgpu::BindingResource<'_> {
        wgpu::BindingResource::Buffer(wgpu::BufferBinding {
            buffer: &self.buffer,
            offset: 0,
            size: wgpu::BufferSize::new(WET_BYTES),
        })
    }

    pub(crate) fn vertex_binding(&self) -> wgpu::BindingResource<'_> {
        // The shader needs the wet memory and one element of the runtime
        // array. One matrix yields zero joints, forcing product_start to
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

    fn product_function() -> &'static str {
        if cfg!(target_os = "macos") {
            "weighted_products"
        } else {
            "weighted_products_sparse"
        }
    }

    #[test]
    fn both_poses_use_the_platform_joint_products() {
        let call = format!("return {}(", product_function());
        for features in [wgpu::Features::empty(), crate::rt_shadows::FEATURES] {
            let shader = crate::object_shader_source(features);
            for pose in ["skin_matrix", "prev_skin_matrix"] {
                let code = crate::blend_tests::shader_function(&shader, pose, &[]);
                assert!(code.contains(&call), "{pose} must use {call} with {features:?}");
            }
        }
    }

    // The Mac runs Metal in the merge queue. Neither the Windows runner
    // (WARP) nor the headless Linux runner guarantees a Vulkan adapter.
    #[test]
    #[cfg_attr(not(target_os = "macos"), ignore = "requires a Vulkan device, run with --include-ignored")]
    fn weighted_joint_products_are_finite_and_match_the_reference_gpu() {
        let _gpu = crate::test_gpu::lock();
        let mut desc = wgpu::InstanceDescriptor::new_without_display_handle();
        desc.backends = crate::BACKENDS;
        compare_joint_products(&wgpu::Instance::new(desc));
    }

    // Keep an automatic check on the Windows runner, independently of
    // the comparison above which requires the viewer's own backend.
    #[cfg(target_os = "windows")]
    #[test]
    fn weighted_joint_products_match_the_reference_on_the_default_windows_adapter() {
        let _gpu = crate::test_gpu::lock();
        compare_joint_products(&wgpu::Instance::default());
    }

    fn compare_joint_products(instance: &wgpu::Instance) {
        use crate::blend_tests::{evaluate_on_adapter, shader_function};
        let adapter =
            pollster::block_on(instance.request_adapter(&Default::default())).expect("the joint matrix comparison requires a wgpu adapter");
        eprintln!("joint matrix comparison on {:?}", adapter.get_info().backend);
        // Keep the previous summation and normalisation as a GPU reference.
        let original = r"fn original(base: u32, j: vec4<u32>, w: vec4<f32>, ws: f32) -> mat4x4<f32> {
    // Preserve the sum's order even with holes in the weights.
    let a = avatar_data.products[base + j.x] * w.x;
    let b = avatar_data.products[base + j.y] * w.y;
    if (w.z == 0.0 && w.w == 0.0) {
        if (w.y > 0.0) { return (a + b) * (1.0 / ws); }
        return a * (1.0 / ws);
    }
    let c = avatar_data.products[base + j.z] * w.z;
    let d = avatar_data.products[base + j.w] * w.w;
    var product = a;
    if (w.y > 0.0) { product += b; }
    if (w.z > 0.0) { product += c; }
    if (w.w > 0.0) { product += d; }
    return product * (1.0 / ws);
}";
        let object = crate::object_shader_source(wgpu::Features::empty());
        let function = product_function();
        let current = shader_function(&object, function, &[]);
        let source = format!(
            "{original}
{current}
struct Data {{products: array<mat4x4<f32>, 5>}}
var<private> avatar_data: Data;
fn compare(v: vec4<f32>, edge: f32) -> f32 {{
    for (var k = 1u; k <= 4u; k++) {{
        let a = f32(k) * 0.125 - 0.32;
        avatar_data.products[k] = mat4x4<f32>(
            vec4<f32>(a, edge, -0.5, 0.0),
            vec4<f32>(select(edge, -edge, k > 2u && edge > 0.0), a, 0.25, 0.0),
            vec4<f32>(-a, 0.9, a, select(0.0, -edge, edge > 0.0)),
            vec4<f32>(a * 100.0, -3.1, 0.1, 1.0));
    }}
    let j = vec4<u32>(2u, 3u, 1u, 0u);
    let sum = max(v.x + v.y + v.z + v.w, 1e-4);
    let reference = original(1u, j, v, sum);
    let candidate = {function}(1u, j, v, sum);
    var result = 1.0;
    for (var k = 0u; k < 4u; k++) {{
        let bits = bitcast<vec4<u32>>(candidate[k]);
        // Matching infinities or NaNs must not pass the comparison.
        let exponent = vec4<u32>(0x7f800000u);
        if (any((bits & exponent) == exponent)) {{ return -1.0; }}
        if (any(bits != bitcast<vec4<u32>>(reference[k]))) {{ result = 0.0; }}
    }}
    return result;
}}
fn rule(v: vec4<f32>) -> f32 {{
    // skin_binds.rs caps both factors at 2^60. A product entry
    // can reach 4 * (2^60)^2 = 2^122, with either sign.
    let largest = bitcast<f32>(0x7c800000u);
    return min(compare(v, 0.0), compare(v, largest));
}}"
        );
        let mut cases = vec![[1.0, 0.0, 0.0, 0.0], [1.0, 1.0 / 65535.0, 0.0, 0.0], [0.0; 4]];
        for n in 0..=u16::MAX {
            let a = f32::from(n) / 65535.0;
            let b = f32::from(u16::MAX - n) / 65535.0;
            cases.push([a, b, 0.0, 0.0]);
            cases.push([0.0, a, 0.0, b]);
            cases.push([a, 0.0, b, 0.0]);
            cases.push([0.5 * a, 0.5 * b, 0.25, 0.25]);
        }
        // All 4,096 combinations include zero, sparse and unnormalised
        // weights. 6/65535 and 7/65535 straddle the denominator floor.
        let steps = [0_u16, 1, 6, 7, 32767, 32768, 65534, 65535];
        for pattern in 0..steps.len().pow(4) {
            cases.push(std::array::from_fn(|i| f32::from(steps[(pattern >> (3 * i)) & 7]) / 65535.0));
        }
        let results = evaluate_on_adapter(&adapter, &source, &cases, None);
        assert_eq!(results.len(), cases.len());
        for (case, passed) in cases.iter().zip(results) {
            assert_ne!(passed, -1.0, "non-finite joint matrix for weights {case:?}");
            assert_eq!(passed, 1.0, "joint matrix differs from the reference for weights {case:?}");
        }
    }

    // Run in a separate process. Only fallible allocations of at least
    // 1 MiB are refused. No real memory exhaustion is needed.
    #[test]
    #[ignore = "requires a GPU and AURORA_GPU_OOM=1"]
    fn gpu_skin_products_retry_exact_size_and_keep_the_last_working_buffer() {
        assert_eq!(std::env::var("AURORA_GPU_OOM").as_deref(), Ok("1"));
        let _gpu = crate::test_gpu::lock();
        let instance = wgpu::Instance::default();
        let adapter = pollster::block_on(instance.request_adapter(&Default::default())).expect("GPU adapter");
        let (device, queue) = pollster::block_on(adapter.request_device(&Default::default())).expect("GPU device");
        let mut products = Products::new(&device);
        let mut writes = GpuWrites::default();
        let validation = device.push_error_scope(wgpu::ErrorFilter::Validation);
        let add = |pool: &mut Products, i: u32| {
            let mut record = DrawRecord {
                flags: [flags::SKINNED, i * 256, 0, 0],
                ..Default::default()
            };
            pool.attach(&mut record, 256);
        };
        // 8,192 joints exceed the limit. The 4,608 in use still fit.
        for i in 0..18 {
            add(&mut products, i);
        }
        products.flush(&device, &mut writes, true);
        assert_eq!(products.buffer.size(), WET_BYTES + 4608 * JOINT_BYTES);
        assert_eq!(products.frame().groups, 288);
        assert!(!products.backoff.waiting());
        // Even a recovered refusal is pressure for the whole renderer.
        assert!(crate::gpu_alloc::full_since().is_some());
        let retained = products.buffer.clone();
        for i in 18..29 {
            add(&mut products, i);
        }
        // Now even the exact size fails. Excess ranges use direct skinning.
        products.flush(&device, &mut writes, true);
        assert_eq!(products.buffer, retained);
        assert_eq!(products.frame().groups, 288);
        assert!(products.backoff.waiting());
        writes.replay(&mut crate::writes::QueueSink(&queue));
        queue.submit([]);
        assert!(pollster::block_on(validation.pop()).is_none());
    }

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
    fn a_crowd_leaves_only_the_last_wearers_groups_to_dispatch() {
        let mut dispatch = Dispatch::default();
        let mut targets = [0; 1024];
        let wearer = |i: usize| i * 128..(i + 1) * 128;
        for i in 0..128 {
            dispatch.update(&wearer(i), true);
        }
        dispatch.schedule(|i, dest| targets[i / JOBS_PER_GROUP] = dest);
        assert_eq!(dispatch.groups, 1024);
        assert_eq!(targets, [0; 1024]);
        for i in 0..127 {
            dispatch.update(&wearer(i), false);
        }
        dispatch.schedule(|i, dest| targets[i / JOBS_PER_GROUP] = dest);
        assert_eq!(dispatch.groups, 8);
        for (i, &dest) in targets[..8].iter().enumerate() {
            assert_eq!(dest as usize, wearer(127).start + i * JOBS_PER_GROUP);
        }
        dispatch.schedule(|_, _| panic!("unchanged frame"));

        // A new mesh spans two groups without occupying the first
        // group's leading job. It must still cancel that redirect.
        dispatch.update(&(3..17), true);
        dispatch.schedule(|i, dest| targets[i / JOBS_PER_GROUP] = dest);
        assert_eq!(dispatch.groups, 10);
        assert_eq!(targets[..2], [0, 0]);
        assert_eq!(targets[2] as usize, wearer(127).start);
        dispatch.update(&wearer(127), false);
        dispatch.schedule(|i, dest| targets[i / JOBS_PER_GROUP] = dest);
        assert_eq!(dispatch.groups, 2);
        assert_eq!(targets, [0; 1024]);
        dispatch.update(&(3..17), false);
        dispatch.schedule(|_, _| {});
        assert_eq!(dispatch.groups, 0);
    }

    #[test]
    fn holes_dispatch_every_live_group_that_fits_exactly_once() {
        let mut dispatch = Dispatch::default();
        let mut targets = [0; 8];
        let mut previous = 0u32;
        for mask in 0u32..256 {
            for i in 0..8 {
                if (mask ^ previous) & (1 << i) != 0 {
                    let start = i * JOBS_PER_GROUP;
                    dispatch.update(&(start..start + JOBS_PER_GROUP), mask & (1 << i) != 0);
                }
            }
            dispatch.schedule(|i, dest| targets[i / JOBS_PER_GROUP] = dest as usize / JOBS_PER_GROUP);
            assert_eq!(dispatch.groups, mask.count_ones());
            // Growth may fail at any prefix. A redirect to a later group
            // is then discarded by the bounds check in the shader.
            for fits in 0usize..=8 {
                let mut seen = 0u32;
                for (i, &target) in targets.iter().take(fits.min(dispatch.groups as usize)).enumerate() {
                    let group = if target == 0 { i } else { target };
                    if group < fits {
                        assert_eq!(seen & (1 << group), 0);
                        seen |= 1 << group;
                    }
                }
                assert_eq!(seen, mask & ((1 << fits) - 1));
            }
            previous = mask;
        }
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
        assert!(records.skin_products.buffer.size() >= WET_BYTES + 1280 * JOINT_BYTES);
        writes.replay(&mut crate::writes::QueueSink(&queue));
        let dst = device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: crate::readback::readback_size(JOINT_BYTES),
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
        let binds = storage(8 * 80);
        let identity = Mat4::IDENTITY.to_cols_array();
        // Binary fractions keep the expected product exact with and without
        // contraction. Exercise the order of multiplication and translation.
        let inverse_bind = Mat4::from_translation(glam::vec3(0.5, 0.25, -0.75));
        let bind = crate::SkinBind {
            inverse_bind: inverse_bind.to_cols_array_2d(),
            joint: [0; 4],
        };
        queue.write_buffer(&binds, 3 * 80, bytemuck::bytes_of(&bind));
        queue.write_buffer(&binds, 7 * 80, bytemuck::bytes_of(&bind));
        let mut palettes = storage(8 * 64);
        let previous = storage(8 * 64);
        let mut prepare = Prepare::new(&device);
        let mut frame = records.skin_products.frame();
        let mut product_offset = 0;
        let mut saved = identity;
        for (generation, x, motion) in [
            (0, 0.25, true),
            (0, 0.625, false),
            (1, -0.5, true),
            (2, 0.125, true),
            (3, -0.375, true),
        ] {
            if generation == 1 {
                // Only the last range remains. The same compact dispatch
                // must reach its original destination in both poses.
                for slot in slots.drain(..4) {
                    records.free(slot);
                }
                records.flush(&device, &mut writes);
                writes.replay(&mut crate::writes::QueueSink(&queue));
                frame = records.skin_products.frame();
                assert_eq!(frame.groups, 16);
                product_offset = 4 * 256 * 64;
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
                saved = (Mat4::from_cols_array(&last) * inverse_bind).to_cols_array();
            }
            prepare.dispatch(
                &device,
                &mut encoder,
                (&frame, motion),
                (records.generation, generation),
                (&palettes, history, &binds),
                None,
            );
            let plane_size = (frame.buffer.size() - WET_BYTES) / PRODUCT_PLANES;
            for i in 0..PRODUCT_PLANES {
                let offset = WET_BYTES + product_offset + i * plane_size;
                encoder.copy_buffer_to_buffer(&frame.buffer, offset, &dst, i * 64, 64);
            }
            queue.submit([encoder.finish()]);
            dst.map_async(wgpu::MapMode::Read, .., |_| {});
            device.poll(wgpu::PollType::wait_indefinitely()).expect("poll");
            {
                let bytes = dst.get_mapped_range(..).expect("mapped");
                let values = crate::readback::f32s(&bytes[..JOINT_BYTES as usize]);
                assert!(values.iter().all(|v| v.is_finite()));
                let expected = (Mat4::from_cols_array(&pose) * inverse_bind).to_cols_array();
                assert_eq!(&values[..16], &expected);
                assert_eq!(&values[16..32], &saved);
                assert_eq!(&values[32..], &expected);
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
        assert_eq!(Products::desc(0).size, WET_BYTES + 64);
        assert_eq!(Products::desc(u64::from(CAPACITY)).size, WET_BYTES + (24 << 20));
        assert!(crate::common_wgsl().contains("wet: array<vec4<u32>, 8192>"));
    }
}

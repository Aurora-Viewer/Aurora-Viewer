//! What the return to a known place asks of the staging memory (upload.rs):
//! manual measures.
//!
//! Thousands of textures and meshes come at once, made by the workers of
//! what the disk cache kept, and the main thread copies them frame after
//! frame as the scene does. What the workers do of each is slept: who waits
//! for whom is measured, whatever else the PC does.

use crate::arena::GeometryArena;
use crate::pipeline_cache::CachedPipelines;
use crate::textures::TextureTable;
use crate::types::{SkinVertex, Vertex};
use crate::upload::{PoolSize, StagedMesh, StagedTexture, TexelFormat, UploadQueue};
use crate::writes::{GpuWrites, QueueSink};
use aurora_mesh::build::Geometry;
use std::collections::{BTreeMap, VecDeque};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering::Relaxed};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

const WORKERS: usize = 22;
const FRAME: Duration = Duration::from_micros(12_500);
/// What the scene copies in a frame at most.
const FRAME_BYTES: u64 = 24 << 20;
/// Frames whose copies are timed.
const TIMED: u32 = 1024;
const FRAME_TIME: Duration = Duration::from_millis(2);
/// A run that lasts longer hangs: the frames stop there, and so do the workers
/// that find no room, which the scope waits for.
const LONGEST: Duration = Duration::from_secs(60);

/// The sides of the textures, and how many meshes: as counted when a user
/// came back to a busy place.
const TEXTURES: usize = 4400;
const MESHES: usize = 4000;

/// A chain that a worker, or a mesh of three faces, waits for its frame.
enum Made {
    Texture(usize, StagedTexture),
    Mesh(Vec<StagedMesh>),
}

struct Dice(u64);

impl Dice {
    fn throw(&mut self, sides: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 % sides
    }
}

fn sides() -> Vec<u32> {
    let mut dice = Dice(0x2545_F491_4F6C_DD1D);
    let side = |n| match n {
        0..420 => 32,
        420..760 => 64,
        760..845 => 128,
        845..910 => 512,
        910..970 => 1024,
        _ => 2048,
    };
    (0..TEXTURES).map(|_| side(dice.throw(1000))).collect()
}

fn dims(side: u32) -> Vec<(u32, u32)> {
    (0..=side.ilog2()).map(|level| (side >> level, side >> level)).collect()
}

fn chain_bytes(side: u32) -> u64 {
    dims(side).iter().map(|&(w, h)| TexelFormat::Bc7.level_bytes(w, h)).sum()
}

/// Sleeps what a worker owes, once it is worth a sleep.
#[derive(Default)]
struct Work(Duration);

impl Work {
    fn take(&mut self, micros: u64) {
        self.0 += Duration::from_micros(micros);
        if self.0 >= Duration::from_millis(2) {
            let began = Instant::now();
            std::thread::sleep(self.0);
            self.0 = self.0.saturating_sub(began.elapsed());
        }
    }
}

/// A frame of the scene keeps the GPU busy, and what it copied from is lent
/// until then.
struct Scene {
    pipeline: wgpu::ComputePipeline,
    group: wgpu::BindGroup,
    rounds: u32,
}

impl Scene {
    fn new(device: &wgpu::Device, queue: &wgpu::Queue) -> Self {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("busy"),
            source: wgpu::ShaderSource::Wgsl(
                "@group(0) @binding(0) var<storage, read_write> cells: array<f32>;
                @compute @workgroup_size(64) fn main(@builtin(global_invocation_id) id: vec3<u32>) {
                    var x = f32(id.x);
                    for (var i = 0u; i < 20000u; i++) { x = fract(x * 1.6180339 + 0.31); }
                    cells[id.x] = x;
                }"
                .into(),
            ),
        });
        let cells = device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: 4 << 16,
            usage: wgpu::BufferUsages::STORAGE,
            mapped_at_creation: false,
        });
        let pipeline = device.create_compute_pipeline_cached(&wgpu::ComputePipelineDescriptor {
            label: None,
            layout: None,
            module: &module,
            entry_point: Some("main"),
            compilation_options: Default::default(),
            cache: None,
        });
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &pipeline.get_bind_group_layout(0),
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: cells.as_entire_binding(),
            }],
        });
        let mut scene = Scene {
            pipeline,
            group,
            rounds: 1,
        };
        // as many as fill three quarters of a frame
        while scene.rounds < 1 << 12 {
            let began = Instant::now();
            for _ in 0..4 {
                queue.submit([scene.draw(device)]);
            }
            device.poll(wgpu::PollType::wait_indefinitely()).expect("poll");
            if began.elapsed() / 4 >= FRAME * 3 / 4 {
                break;
            }
            scene.rounds += scene.rounds.div_ceil(4);
        }
        scene
    }

    fn draw(&self, device: &wgpu::Device) -> wgpu::CommandBuffer {
        let mut encoder = device.create_command_encoder(&Default::default());
        for _ in 0..self.rounds {
            let mut pass = encoder.begin_compute_pass(&Default::default());
            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(0, &self.group, &[]);
            pass.dispatch_workgroups(64, 1, 1);
        }
        encoder.finish()
    }
}

/// When a share of them was copied.
struct Times(Vec<(f32, u64)>);

impl Times {
    fn at(&self, share: f32) -> f32 {
        let all: u64 = self.0.iter().map(|t| t.1).sum();
        let mut sum = 0;
        for &(at, weight) in &self.0 {
            sum += weight;
            if sum as f32 >= all as f32 * share {
                return at;
            }
        }
        f32::NAN
    }

    fn line(&self) -> String {
        format!("{:.2} {:.2} {:.2}", self.at(0.5), self.at(0.9), self.at(0.999))
    }
}

/// How long the GPU takes for the copies of each frame.
struct Clock {
    marks: wgpu::QuerySet,
    frames: u32,
}

impl Clock {
    fn new(device: &wgpu::Device) -> Option<Self> {
        device
            .features()
            .contains(wgpu::Features::TIMESTAMP_QUERY_INSIDE_ENCODERS)
            .then(|| Clock {
                marks: device.create_query_set(&wgpu::QuerySetDescriptor {
                    label: None,
                    ty: wgpu::QueryType::Timestamp,
                    count: 2 * TIMED,
                }),
                frames: 0,
            })
    }

    fn mark(&self, device: &wgpu::Device, after: bool) -> Option<wgpu::CommandBuffer> {
        (self.frames < TIMED).then(|| {
            let mut encoder = device.create_command_encoder(&Default::default());
            encoder.write_timestamp(&self.marks, 2 * self.frames + u32::from(after));
            encoder.finish()
        })
    }

    /// The milliseconds of each frame.
    fn read(self, device: &wgpu::Device, queue: &wgpu::Queue) -> Vec<f32> {
        let frames = self.frames.min(TIMED);
        if frames == 0 {
            return Vec::new();
        }
        let buffer = |usage| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: None,
                size: u64::from(frames) * 16,
                usage,
                mapped_at_creation: false,
            })
        };
        let resolved = buffer(wgpu::BufferUsages::QUERY_RESOLVE | wgpu::BufferUsages::COPY_SRC);
        let read = buffer(wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ);
        let mut encoder = device.create_command_encoder(&Default::default());
        encoder.resolve_query_set(&self.marks, 0..2 * frames, &resolved, 0);
        encoder.copy_buffer_to_buffer(&resolved, 0, &read, 0, read.size());
        queue.submit([encoder.finish()]);
        read.slice(..).map_async(wgpu::MapMode::Read, |done| done.expect("mapped"));
        device.poll(wgpu::PollType::wait_indefinitely()).expect("poll");
        let bytes = read.slice(..).get_mapped_range().expect("mapped");
        let ticks: &[u64] = bytemuck::cast_slice(&bytes);
        let ms = |t: &[u64; 2]| t[1].saturating_sub(t[0]) as f32 * queue.get_timestamp_period() / 1e6;
        ticks.as_chunks().0.iter().map(ms).collect()
    }
}

struct Run<'a> {
    device: &'a wgpu::Device,
    queue: &'a wgpu::Queue,
    scene: &'a Scene,
    /// What a frame copies of the textures at most.
    bytes: u64,
    /// What the main thread gives to the meshes in a frame.
    meshes: Duration,
    small_first: bool,
}

impl Run<'_> {
    fn measure(&self, name: &str, mut uploads: UploadQueue) {
        let (device, queue) = (self.device, self.queue);
        let sides = sides();
        let mut order: Vec<usize> = (0..sides.len()).collect();
        order.sort_by_key(|&n| {
            if self.small_first {
                chain_bytes(sides[n])
            } else {
                u64::MAX - chain_bytes(sides[n])
            }
        });
        let rank: Vec<usize> = {
            let mut rank = vec![0; order.len()];
            for (at, &n) in order.iter().enumerate() {
                rank[n] = at;
            }
            rank
        };
        let mut writes = GpuWrites::default();
        let mut table = TextureTable::new(device, &mut writes, 8192, 512, 8);
        let mut arena = GeometryArena::new(device, device.limits().max_buffer_size);
        let slots: Vec<u32> = sides.iter().map(|_| table.create_placeholder().expect("slot")).collect();
        for side in [32u32, 64, 128, 512, 1024, 2048] {
            table.expect_pages([((TexelFormat::Bc7, side, side, side.ilog2() + 1), 64)]);
        }
        let texels: Arc<Vec<u8>> = Arc::new((0..chain_bytes(2048)).map(|n| (n * 31) as u8).collect());
        let face = || Geometry {
            vertices: vec![Vertex::default(); 500],
            skin: Some(vec![SkinVertex::default(); 500]),
            indices: (0..2400).map(|n| (n % 500) as u16).collect(),
        };
        let faces = Arc::new([Some(face()), Some(face()), Some(face())]);
        let (next_texture, next_mesh) = (AtomicUsize::new(0), AtomicUsize::new(0));
        let (waited, refused) = ([AtomicU64::new(0), AtomicU64::new(0)], AtomicUsize::new(0));
        let (tx, rx) = mpsc::channel();
        let pool = uploads.pool().clone();
        let began = Instant::now();
        let (mut small, mut large, mut meshes) = (Times(Vec::new()), Times(Vec::new()), Times(Vec::new()));
        let (mut busiest, mut busy, mut frames, mut mesh_time) = (Duration::ZERO, Duration::ZERO, 0u32, Duration::ZERO);
        let (mut clock, mut late, mut before) = (Clock::new(device), 0u32, None::<Instant>);
        std::thread::scope(|threads| {
            for worker in 0..WORKERS {
                let (tx, pool, order, sides, texels, faces) = (tx.clone(), &pool, &order, &sides, &texels, &faces);
                let (next_texture, next_mesh, waited, refused) = (&next_texture, &next_mesh, &waited, &refused);
                threads.spawn(move || {
                    let mut work = Work::default();
                    let texture = |work: &mut Work| {
                        let Some(&n) = order.get(next_texture.fetch_add(1, Relaxed)) else {
                            return false;
                        };
                        let side = sides[n];
                        work.take(20 + u64::from(side) * u64::from(side) * 9 / 1000);
                        let mips: Vec<_> = dims(side)
                            .into_iter()
                            .map(|(w, h)| (w, h, &texels[..TexelFormat::Bc7.level_bytes(w, h) as usize]))
                            .collect();
                        let asked = Instant::now();
                        let staged = loop {
                            match StagedTexture::with_format(pool, TexelFormat::Bc7, &mips) {
                                Some(staged) => break staged,
                                None if began.elapsed() >= LONGEST => return false,
                                None => refused.fetch_add(1, Relaxed),
                            };
                        };
                        waited[0].fetch_add(asked.elapsed().as_micros() as u64, Relaxed);
                        tx.send(Made::Texture(n, staged)).is_ok()
                    };
                    let mesh = |work: &mut Work| {
                        let n = next_mesh.fetch_add(1, Relaxed);
                        if n >= MESHES {
                            return false;
                        }
                        // (their objects come during a second)
                        let due = Duration::from_micros(250 * n as u64);
                        std::thread::sleep(due.saturating_sub(began.elapsed()));
                        work.take(2000);
                        let asked = Instant::now();
                        let staged = loop {
                            let staged = StagedMesh::together(pool, &faces[..]).expect("in one region");
                            match staged.into_iter().collect::<Option<Vec<_>>>() {
                                Some(staged) => break staged,
                                None if began.elapsed() >= LONGEST => return false,
                                None => refused.fetch_add(1, Relaxed),
                            };
                        };
                        waited[1].fetch_add(asked.elapsed().as_micros() as u64, Relaxed);
                        tx.send(Made::Mesh(staged)).is_ok()
                    };
                    if worker < WORKERS / 2 {
                        while texture(&mut work) {}
                        while mesh(&mut work) {}
                    } else {
                        while mesh(&mut work) {}
                        while texture(&mut work) {}
                    }
                });
            }
            drop(tx);
            let mut chains: BTreeMap<usize, (usize, StagedTexture)> = BTreeMap::new();
            let mut geometry: VecDeque<Vec<StagedMesh>> = VecDeque::new();
            let mut in_flight = VecDeque::new();
            let mut due = began;
            while small.0.len() + large.0.len() < TEXTURES || meshes.0.len() < MESHES {
                assert!(began.elapsed() < LONGEST, "{name}: it hangs");
                let t0 = Instant::now();
                late += u32::from(before.is_some_and(|last| t0 - last > FRAME * 5 / 4));
                before = Some(t0);
                let now = || began.elapsed().as_secs_f32();
                let starved = !chains.is_empty() && !chains.values().any(|c| c.1.data.ready())
                    || !geometry.is_empty() && !geometry.iter().any(|m| m.iter().all(|f| f.data.ready()));
                uploads.prepare_for(false, starved);
                for made in rx.try_iter() {
                    match made {
                        Made::Texture(n, staged) => drop(chains.insert(rank[n], (n, staged))),
                        Made::Mesh(staged) => geometry.push_back(staged),
                    }
                }
                let mut left = VecDeque::new();
                let t = Instant::now();
                for mesh in geometry.drain(..) {
                    if t.elapsed() >= self.meshes || !mesh.iter().all(|f| f.data.ready()) {
                        left.push_back(mesh);
                        continue;
                    }
                    for face in &mesh {
                        arena.alloc_staged(device, &mut writes, &mut uploads, face).expect("room");
                    }
                    // (what the scene keeps of it)
                    let kept = Instant::now();
                    while kept.elapsed() < Duration::from_micros(10) {
                        std::hint::spin_loop();
                    }
                    meshes.0.push((now(), 1));
                }
                mesh_time += t.elapsed();
                geometry = left;
                uploads.prepare_for(true, starved);
                let (t, mut bytes) = (Instant::now(), 0);
                let ready: Vec<usize> = chains.iter().filter(|(_, c)| c.1.data.ready()).map(|(&at, _)| at).collect();
                for at in ready {
                    if bytes >= self.bytes || t.elapsed() >= FRAME_TIME {
                        break;
                    }
                    let (n, staged) = &chains[&at];
                    let side = sides[*n];
                    if !table.prepare_page(slots[*n], (TexelFormat::Bc7, side, side, side.ilog2() + 1), 8) {
                        continue;
                    }
                    assert!(table.replace_staged(device, &mut uploads, slots[*n], staged));
                    bytes += chain_bytes(side);
                    if side < 256 { &mut small } else { &mut large }.0.push((now(), chain_bytes(side)));
                    chains.remove(&at);
                }
                writes.replay(&mut QueueSink(queue));
                let mut frame = uploads.take_frame();
                let copies = frame.take_commands();
                let mark = |after| clock.as_ref().and_then(|clock| clock.mark(device, after));
                let copies = mark(false).into_iter().chain(copies).chain(mark(true));
                let submitted = queue.submit(copies.chain([self.scene.draw(device)]));
                if let Some(clock) = &mut clock {
                    clock.frames += 1;
                }
                frame.after_submit(queue);
                table.maintain(device, &mut writes, &mut uploads, false);
                let took = t0.elapsed();
                (busiest, busy, frames) = (busiest.max(took), busy + took, frames + 1);
                in_flight.push_back(submitted);
                device.poll(wgpu::PollType::Poll).expect("poll");
                if in_flight.len() > 2 {
                    let submission_index = in_flight.pop_front();
                    device
                        .poll(wgpu::PollType::Wait {
                            submission_index,
                            timeout: None,
                        })
                        .expect("poll");
                }
                due = (due + FRAME).max(Instant::now());
                std::thread::sleep(due.saturating_duration_since(Instant::now()));
            }
        });
        device.poll(wgpu::PollType::wait_indefinitely()).expect("poll");
        let mut copies = clock.map_or_else(Vec::new, |clock| clock.read(device, queue));
        copies.sort_by(f32::total_cmp);
        let of = |share: f32| copies.get((copies.len() as f32 * share) as usize).copied().unwrap_or(f32::NAN);
        eprintln!(
            "{name:20} | {} | {} | {} | {:5.2} {:5.2} {:4} | {:4.1} {:4.1} ms, {:4.1} us a mesh | {:5.2} {:5.2} {:5.2} ms | {late:3} of {frames}",
            Times(small.0.iter().map(|t| (t.0, 1)).collect()).line(),
            large.line(),
            meshes.line(),
            waited[0].load(Relaxed) as f32 / 1e6,
            waited[1].load(Relaxed) as f32 / 1e6,
            refused.load(Relaxed),
            busy.as_secs_f32() * 1e3 / frames as f32,
            busiest.as_secs_f32() * 1e3,
            mesh_time.as_secs_f32() * 1e6 / MESHES as f32,
            of(0.5),
            of(0.9),
            of(0.999),
        );
    }
}

/// The device and the queue of a manual measure.
fn gpu() -> Option<(wgpu::Device, wgpu::Queue)> {
    let instance = wgpu::Instance::default();
    let Ok(adapter) = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        power_preference: wgpu::PowerPreference::HighPerformance,
        ..Default::default()
    })) else {
        eprintln!("no GPU adapter: skipped");
        return None;
    };
    let features = wgpu::Features::TEXTURE_BINDING_ARRAY
        | wgpu::Features::SAMPLED_TEXTURE_AND_STORAGE_BUFFER_ARRAY_NON_UNIFORM_INDEXING
        | wgpu::Features::TEXTURE_COMPRESSION_BC
        | (adapter.features()
            & (wgpu::Features::PARTIALLY_BOUND_BINDING_ARRAY
                | wgpu::Features::TIMESTAMP_QUERY
                | wgpu::Features::TIMESTAMP_QUERY_INSIDE_ENCODERS));
    let device = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        required_features: features,
        required_limits: adapter.limits(),
        ..Default::default()
    }));
    Some(device.expect("GPU device"))
}

const HEAD: &str = "seconds for 50, 90, 99.9 %: small textures | large ones, by weight | meshes | workers' waits: textures, meshes, refusals \
    | main thread: mean, worst | GPU, copies of a frame: 50, 90, 99.9 % | frames a quarter longer than they should be";

/// `cargo test --workspace more_bytes_a_frame -- --ignored --nocapture`: how
/// much a frame may copy, there and back.
#[test]
#[ignore = "manual measure of the staging memory"]
fn more_bytes_a_frame() {
    let _gpu = crate::test_gpu::lock();
    let Some((device, queue)) = gpu() else { return };
    let scene = Scene::new(&device, &queue);
    eprintln!("the scene: {} rounds a frame\n{HEAD}", scene.rounds);
    for size in [128u64, 256] {
        for bytes in [24u64, 48, 96, 96, 48, 24] {
            let run = Run {
                device: &device,
                queue: &queue,
                scene: &scene,
                bytes: bytes << 20,
                meshes: Duration::from_millis(3) / 2,
                small_first: true,
            };
            let uploads = UploadQueue::in_host(&device, size << 20, PoolSize::Large).expect("in the memory of the PC");
            run.measure(&format!("{bytes} MB, one of {size}"), uploads);
        }
    }
}

/// `cargo test --workspace a_return_to_a_known_place -- --ignored --nocapture`:
/// both kinds of memory and several sizes, there and back.
#[test]
#[ignore = "manual measure of the staging memory"]
fn a_return_to_a_known_place() {
    let _gpu = crate::test_gpu::lock();
    let Some((device, queue)) = gpu() else { return };
    let scene = Scene::new(&device, &queue);
    eprintln!("the scene: {} rounds a frame\n{HEAD}", scene.rounds);
    let mb = |n: u64| UploadQueue::in_host(&device, n << 20, PoolSize::Large).expect("in the memory of the PC");
    for (small_first, millis) in [(false, 1), (true, 1), (true, 3)] {
        eprintln!("{} first, {millis} ms for the meshes", if small_first { "small" } else { "large" });
        let run = Run {
            device: &device,
            queue: &queue,
            scene: &scene,
            bytes: FRAME_BYTES,
            meshes: Duration::from_millis(millis) / 2,
            small_first,
        };
        let window = || UploadQueue::sized(&device, PoolSize::Window);
        run.measure("chunks", window());
        run.measure("one of 64 MB", mb(64));
        run.measure("one of 128 MB", mb(128));
        run.measure("one of 256 MB", mb(256));
        run.measure("one of 256 MB", mb(256));
        run.measure("one of 128 MB", mb(128));
        run.measure("one of 64 MB", mb(64));
        run.measure("chunks", window());
    }
}

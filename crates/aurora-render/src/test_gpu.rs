//! One GPU device at a time across this crate's tests. The test harness
//! runs tests on parallel threads, and two tests creating and using a
//! device at once on the CI runner's software adapter ended the whole test
//! binary with an access violation (merge queue of #499, 2026-10-16). A
//! test that creates a device holds this lock until it ends.

use std::sync::{Mutex, MutexGuard};

static GPU: Mutex<()> = Mutex::new(());

/// The lock; a test that panicked while holding it does not block the
/// next ones.
pub fn lock() -> MutexGuard<'static, ()> {
    GPU.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// `fragment` WGSL with each `in.clip.w` read as WGSL defines it, 1/w, on
/// the adapter the test took. WGSL's fragment `@builtin(position).w` is
/// 1/w (as on Vulkan and Metal); D3D's `SV_Position.w` is w, and naga's
/// HLSL output passes it through. The viewer never runs on D3D
/// (`crate::BACKENDS`), but the default adapter is DX12 on the Windows CI
/// runner (WARP), so a test whose fragment depth reads `in.clip.w` gets w
/// there unless the read is inverted.
pub fn fragment_inv_w(fragment: &str, adapter: &wgpu::Adapter) -> String {
    assert!(fragment.contains("in.clip.w"), "no fragment 1/w read to adapt");
    if adapter.get_info().backend == wgpu::Backend::Dx12 {
        fragment.replace("in.clip.w", "(1.0/in.clip.w)")
    } else {
        fragment.to_owned()
    }
}

/// Whether the default adapter is a software one, as Windows' is on the merge
/// queue's runner (WARP). It rounds what a card may not: each product and sum of a
/// matrix, where NVIDIA's fuse them, and its sine is good to a few hundred
/// thousandths. A test that holds a card to the last digits asks first. (Takes
/// [`lock`]: not for a test that holds it.)
pub fn software() -> bool {
    let _gpu = lock();
    let adapter = pollster::block_on(wgpu::Instance::default().request_adapter(&Default::default()));
    adapter.is_ok_and(|adapter| adapter.get_info().device_type == wgpu::DeviceType::Cpu)
}

/// The default adapter's device, with the limits it has; none on a machine
/// without an adapter. The test holds [`lock`] first.
pub fn device() -> Option<(wgpu::Device, wgpu::Queue)> {
    let instance = wgpu::Instance::default();
    let adapter = pollster::block_on(instance.request_adapter(&Default::default())).ok()?;
    Some(pollster::block_on(adapter.request_device(&Default::default())).expect("test device"))
}

/// A pattern of `side` x `side` greys, each `scale` x `scale` pixels: an image
/// with detail at its smallest, and the same drawn `scale` times larger.
pub fn mottled(device: &wgpu::Device, queue: &wgpu::Queue, side: u32, scale: u32) -> wgpu::TextureView {
    let size = side * scale;
    let usage = wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST;
    let (texture, view) = crate::renderer::make_view(device, "mottled", size, size, wgpu::TextureFormat::Rgba8Unorm, 1, usage);
    let grey = |x: u32, y: u32| 60 + (x.wrapping_mul(73) ^ y.wrapping_mul(151)).wrapping_mul(37) % 120;
    let pixels: Vec<[u8; 4]> = (0..size * size)
        .map(|i| {
            let v = grey(i % size / scale, i / size / scale) as u8;
            [v, v, v, 255]
        })
        .collect();
    queue.write_texture(
        texture.as_image_copy(),
        bytemuck::cast_slice(&pixels),
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(size * 4),
            rows_per_image: None,
        },
        texture.size(),
    );
    view
}

/// What the entry point `check` of `source` leaves in its storage buffer (group
/// 0, binding 9, a vec4 a pixel) over a `side` x `side` image: the red of each.
/// `params` is the uniform buffer the shader reads, `entries` the rest of each
/// bind group.
pub fn sharpened<'a>(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    source: &str,
    params: &[u8],
    side: u32,
    entries: impl Fn(u32) -> Vec<wgpu::BindGroupEntry<'a>>,
) -> Vec<f32> {
    use crate::pipeline_cache::CachedPipelines;
    use wgpu::util::DeviceExt;
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: None,
        source: wgpu::ShaderSource::Wgsl(source.into()),
    });
    let pipeline = device.create_compute_pipeline_cached(&wgpu::ComputePipelineDescriptor {
        label: None,
        layout: None,
        module: &module,
        entry_point: Some("check"),
        compilation_options: Default::default(),
        cache: None,
    });
    let uniform = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: None,
        contents: params,
        usage: wgpu::BufferUsages::UNIFORM,
    });
    let out = device.create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size: u64::from(side * side) * 16,
        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
        mapped_at_creation: false,
    });
    // (post.wgsl reads its parameters at 2 and its bloom in a second group;
    // FSR's passes read theirs at 0)
    let rest = entries(1);
    let params_at = if rest.is_empty() { 0 } else { 2 };
    let mut first = entries(0);
    first.push(wgpu::BindGroupEntry {
        binding: params_at,
        resource: uniform.as_entire_binding(),
    });
    first.push(wgpu::BindGroupEntry {
        binding: 9,
        resource: out.as_entire_binding(),
    });
    let mut groups = vec![first];
    if !rest.is_empty() {
        groups.push(rest);
    }
    let mut encoder = device.create_command_encoder(&Default::default());
    {
        let mut pass = encoder.begin_compute_pass(&Default::default());
        pass.set_pipeline(&pipeline);
        for (i, entries) in groups.iter().enumerate() {
            let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: None,
                layout: &pipeline.get_bind_group_layout(i as u32),
                entries,
            });
            pass.set_bind_group(i as u32, &group, &[]);
        }
        pass.dispatch_workgroups(side, side, 1);
    }
    queue.submit([encoder.finish()]);
    let pixels: Vec<[f32; 4]> = read(device, queue, &out);
    pixels.iter().map(|p| p[0]).collect()
}

/// The content of `buffer` (`COPY_SRC`).
pub fn read<T: bytemuck::Pod>(device: &wgpu::Device, queue: &wgpu::Queue, buffer: &wgpu::Buffer) -> Vec<T> {
    let (send, recv) = std::sync::mpsc::channel();
    wgpu::util::DownloadBuffer::read_buffer(device, queue, &buffer.slice(..), move |r| send.send(r).unwrap());
    device.poll(wgpu::PollType::wait_indefinitely()).expect("readback");
    let data = recv.recv().unwrap().expect("the buffer read back");
    bytemuck::cast_slice(&data).to_vec()
}

/// A square image reduced `by` times, each pixel the mean of those drawn (the
/// viewer's `snapshot::save::downscale`).
pub fn reduced(image: &[f32], by: usize) -> Vec<f32> {
    let from = image.len().isqrt();
    let to = from / by;
    (0..to * to)
        .map(|i| {
            let (x, y) = (i % to * by, i / to * by);
            let sum: f32 = (0..by * by).map(|j| image[(y + j / by) * from + x + j % by]).sum();
            sum / (by * by) as f32
        })
        .collect()
}

/// How far apart two images are: the mean of their pixels' differences.
pub fn apart(a: &[f32], b: &[f32]) -> f32 {
    assert_eq!(a.len(), b.len());
    a.iter().zip(b).map(|(a, b)| (a - b).abs()).sum::<f32>() / a.len() as f32
}

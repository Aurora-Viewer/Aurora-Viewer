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

/// A picture of half floats, `size` across, all of one colour: something to
/// draw over, or to read.
pub fn flat(device: &wgpu::Device, queue: &wgpu::Queue, size: (u32, u32), color: [f64; 4]) -> wgpu::TextureView {
    let usage = wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING;
    let format = wgpu::TextureFormat::Rgba16Float;
    let view = crate::renderer::make_view(device, "flat", size.0, size.1, format, 1, usage).1;
    let [r, g, b, a] = color;
    let mut encoder = device.create_command_encoder(&Default::default());
    encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
            view: &view,
            depth_slice: None,
            resolve_target: None,
            ops: wgpu::Operations {
                load: wgpu::LoadOp::Clear(wgpu::Color { r, g, b, a }),
                store: wgpu::StoreOp::Store,
            },
        })],
        ..Default::default()
    });
    queue.submit([encoder.finish()]);
    view
}

/// What a pass that gives the post pass a picture needs of it.
pub struct Post {
    layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    buffer: wgpu::Buffer,
    glow: wgpu::TextureView,
}

impl Post {
    pub fn new(device: &wgpu::Device, queue: &wgpu::Queue) -> Post {
        let tex = |binding| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: true },
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        };
        let entry = |binding, ty| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty,
            count: None,
        };
        let uniform = wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Uniform,
            has_dynamic_offset: false,
            min_binding_size: None,
        };
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: None,
            entries: &[
                tex(0),
                entry(1, wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering)),
                entry(2, uniform),
                tex(3),
            ],
        });
        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: 256,
            usage: wgpu::BufferUsages::UNIFORM,
            mapped_at_creation: false,
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        Post {
            glow: flat(device, queue, (4, 4), [0.0; 4]),
            layout,
            sampler,
            buffer,
        }
    }

    pub fn inputs(&self) -> crate::dof::PostInputs<'_> {
        crate::dof::PostInputs {
            layout: &self.layout,
            sampler: &self.sampler,
            buffer: &self.buffer,
            glow: &self.glow,
        }
    }
}

/// The pixels of a picture of floats, row by row.
pub fn pixels(device: &wgpu::Device, queue: &wgpu::Queue, view: &wgpu::TextureView, size: (u32, u32)) -> Vec<[f32; 4]> {
    use crate::pipeline_cache::CachedPipelines;
    let count = size.0 * size.1;
    let source = format!(
        "@group(0) @binding(0) var t: texture_2d<f32>;
@group(0) @binding(1) var<storage, read_write> out: array<vec4<f32>, {count}>;
@compute @workgroup_size(1)
fn check(@builtin(global_invocation_id) i: vec3<u32>) {{
    out[i.y * {}u + i.x] = textureLoad(t, vec2<i32>(i.xy), 0);
}}",
        size.0
    );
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
    let out = device.create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size: u64::from(count) * 16,
        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
        mapped_at_creation: false,
    });
    let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: None,
        layout: &pipeline.get_bind_group_layout(0),
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(view),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: out.as_entire_binding(),
            },
        ],
    });
    let mut encoder = device.create_command_encoder(&Default::default());
    {
        let mut pass = encoder.begin_compute_pass(&Default::default());
        pass.set_pipeline(&pipeline);
        pass.set_bind_group(0, &group, &[]);
        pass.dispatch_workgroups(size.0, size.1, 1);
    }
    queue.submit([encoder.finish()]);
    read(device, queue, &out)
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

/// The depths of `view`, row by row.
pub fn depths(device: &wgpu::Device, queue: &wgpu::Queue, view: &wgpu::TextureView, size: (u32, u32)) -> Vec<f32> {
    let color = {
        let usage = wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING;
        crate::renderer::make_view(device, "depths", size.0, size.1, wgpu::TextureFormat::Rgba32Float, 1, usage).1
    };
    let source = "@group(0) @binding(0) var t: texture_depth_2d;
@vertex
fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    return vec4<f32>(f32((i << 1u) & 2u) * 2.0 - 1.0, f32(i & 2u) * 2.0 - 1.0, 0.0, 1.0);
}
@fragment
fn fs(@builtin(position) at: vec4<f32>) -> @location(0) vec4<f32> {
    return vec4<f32>(textureLoad(t, vec2<i32>(at.xy), 0));
}";
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: None,
        source: wgpu::ShaderSource::Wgsl(source.into()),
    });
    use crate::pipeline_cache::CachedPipelines;
    let pipeline = device.create_render_pipeline_cached(&wgpu::RenderPipelineDescriptor {
        label: None,
        layout: None,
        vertex: wgpu::VertexState {
            module: &module,
            entry_point: Some("vs"),
            compilation_options: Default::default(),
            buffers: &[],
        },
        fragment: Some(wgpu::FragmentState {
            module: &module,
            entry_point: Some("fs"),
            compilation_options: Default::default(),
            targets: &[Some(wgpu::TextureFormat::Rgba32Float.into())],
        }),
        primitive: Default::default(),
        depth_stencil: None,
        multisample: Default::default(),
        multiview_mask: None,
        cache: None,
    });
    let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: None,
        layout: &pipeline.get_bind_group_layout(0),
        entries: &[wgpu::BindGroupEntry {
            binding: 0,
            resource: wgpu::BindingResource::TextureView(view),
        }],
    });
    let mut encoder = device.create_command_encoder(&Default::default());
    {
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &color,
                depth_slice: None,
                resolve_target: None,
                ops: Default::default(),
            })],
            ..Default::default()
        });
        pass.set_pipeline(&pipeline);
        pass.set_bind_group(0, &group, &[]);
        pass.draw(0..3, 0..1);
    }
    queue.submit([encoder.finish()]);
    pixels(device, queue, &color, size).iter().map(|c| c[0]).collect()
}

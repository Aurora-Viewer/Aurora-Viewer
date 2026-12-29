//! Enhanced water's finer wind-sea maps, worked out on the GPU each frame
//! (shaders/water_ocean.wgsl): the short cascade's waves on a grid twice as
//! fine as the CPU's (the same waves, so the surface the CPU floats
//! boats on is the one drawn), and a finest cascade of ripples down to some
//! 4 cm. The surface reads their slopes and folds per pixel
//! through mips (frame group binding 45, common.wgsl `water_fx_fine`): at
//! 128² the CPU's maps left the short waves two or three texels long, and
//! interpolated they drew round blobs instead of the sharp facets that
//! break the sun into glints.

use crate::compute_modules::ComputeModules;
use crate::pipeline_cache::CachedPipelines;
use crate::water_fft::{FINE_N, FINE_TILE, OCEAN_TILES, OceanMaps};

/// Map layers: per cascade its displacement and its slopes. (The foam the
/// crests leave is the CPU's alone, `water_fft::Ocean::linger`: a fifth
/// layer of the GPU's own foam, kept frame to frame, was never read.)
const LAYERS: u32 = 4;
const MIPS: u32 = FINE_N.trailing_zeros() + 1;

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Params {
    time: [f32; 4],
    wind: [f32; 4],
}

pub(crate) struct OceanGpu {
    h0: wgpu::Texture,
    params: wgpu::Buffer,
    #[cfg_attr(not(test), allow(dead_code))]
    maps: wgpu::Texture,
    /// The maps as the surface reads them (all mips and layers).
    pub view: wgpu::TextureView,
    spectrum: wgpu::ComputePipeline,
    rows: wgpu::ComputePipeline,
    columns: wgpu::ComputePipeline,
    unpack: wgpu::ComputePipeline,
    mip: wgpu::ComputePipeline,
    group: wgpu::BindGroup,
    mip_groups: Vec<wgpu::BindGroup>,
    generation: Option<u64>,
    /// Whether the maps hold this frame's sea (`encode` runs).
    pub ready: bool,
}

impl OceanGpu {
    pub fn new(device: &wgpu::Device) -> Self {
        let n = FINE_N as u32;
        let h0 = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("water fine spectrum"),
            size: wgpu::Extent3d {
                width: n,
                height: n,
                depth_or_array_layers: 2,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba32Float,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let maps = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("water fine maps"),
            size: wgpu::Extent3d {
                width: n,
                height: n,
                depth_or_array_layers: LAYERS,
            },
            mip_level_count: MIPS,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba16Float,
            // (copied out only by the tests)
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::STORAGE_BINDING | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let array = |base: u32, count: u32| {
            maps.create_view(&wgpu::TextureViewDescriptor {
                dimension: Some(wgpu::TextureViewDimension::D2Array),
                base_mip_level: base,
                mip_level_count: Some(count),
                ..Default::default()
            })
        };
        let view = array(0, MIPS);
        let params = crate::gpu_alloc::buffer_init(
            device,
            "water fine maps",
            bytemuck::bytes_of(&Params {
                time: [0.0; 4],
                wind: [1.0, 0.0, OCEAN_TILES[1], FINE_TILE],
            }),
            wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        );
        let complex = (2 * 4 * FINE_N * FINE_N * 8) as u64;
        let buffer = |label: &str, size: u64| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size,
                usage: wgpu::BufferUsages::STORAGE,
                mapped_at_creation: false,
            })
        };
        let fields = buffer("water fine fields", complex);
        let spare = buffer("water fine fields (rows)", complex);
        let module = device.create_compute_module(wgpu::ShaderModuleDescriptor {
            label: Some("water fine maps"),
            source: wgpu::ShaderSource::Wgsl(ocean_shader_source(
                crate::water_shader_source(&["water_ocean.wgsl"], include_str!("shaders/water_ocean.wgsl")),
                device.features().contains(wgpu::Features::SUBGROUP),
            )),
        });
        let mip_module = device.create_compute_module(wgpu::ShaderModuleDescriptor {
            label: Some("water fine maps' mips"),
            source: wgpu::ShaderSource::Wgsl(crate::water_shader_source(
                &["water_ocean_mip.wgsl"],
                include_str!("shaders/water_ocean_mip.wgsl"),
            )),
        });
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("water fine maps"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: false },
                        view_dimension: wgpu::TextureViewDimension::D2Array,
                        multisampled: false,
                    },
                    count: None,
                },
                storage(2),
                storage(3),
                wgpu::BindGroupLayoutEntry {
                    binding: 4,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::StorageTexture {
                        access: wgpu::StorageTextureAccess::WriteOnly,
                        format: wgpu::TextureFormat::Rgba16Float,
                        view_dimension: wgpu::TextureViewDimension::D2Array,
                    },
                    count: None,
                },
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("water fine maps"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = |entry: &str, module: &wgpu::ShaderModule, layout: Option<&wgpu::PipelineLayout>| {
            device.create_compute_pipeline_cached(&wgpu::ComputePipelineDescriptor {
                label: Some(entry),
                layout,
                module,
                entry_point: Some(entry),
                compilation_options: Default::default(),
                cache: None,
            })
        };
        let spectrum = pipeline("cs_spectrum", &module, Some(&pipeline_layout));
        let rows = pipeline("cs_rows", &module, Some(&pipeline_layout));
        let columns = pipeline("cs_columns", &module, Some(&pipeline_layout));
        let unpack = pipeline("cs_unpack", &module, Some(&pipeline_layout));
        let mip = pipeline("cs_mip", &mip_module, None);
        let h0_view = h0.create_view(&wgpu::TextureViewDescriptor {
            dimension: Some(wgpu::TextureViewDimension::D2Array),
            ..Default::default()
        });
        let top = array(0, 1);
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("water fine maps"),
            layout: &layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: params.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&h0_view),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: fields.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: spare.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: wgpu::BindingResource::TextureView(&top),
                },
            ],
        });
        let mip_layout = mip.get_bind_group_layout(0);
        let mip_groups = (1..MIPS)
            .map(|level| {
                device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("water fine maps' mip"),
                    layout: &mip_layout,
                    entries: &[
                        wgpu::BindGroupEntry {
                            binding: 0,
                            resource: wgpu::BindingResource::TextureView(&array(level - 1, 1)),
                        },
                        wgpu::BindGroupEntry {
                            binding: 1,
                            resource: wgpu::BindingResource::TextureView(&array(level, 1)),
                        },
                    ],
                })
            })
            .collect();
        Self {
            h0,
            params,
            maps,
            view,
            spectrum,
            rows,
            columns,
            unpack,
            mip,
            group,
            mip_groups,
            generation: None,
            ready: false,
        }
    }

    /// Take the CPU's maps of this frame (`OceanMaps`): their spectrum when
    /// it was laid out again, and their time, chop, scale and wind. Without
    /// a spectrum nothing runs and the surface keeps the CPU's maps alone.
    pub fn prepare(&mut self, queue: &wgpu::Queue, maps: &OceanMaps) {
        let Some(fine) = maps.fine.as_ref().filter(|f| f.texels.len() == 2 * FINE_N * FINE_N) else {
            self.ready = false;
            return;
        };
        if self.generation != Some(fine.generation) {
            self.generation = Some(fine.generation);
            queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: &self.h0,
                    mip_level: 0,
                    origin: wgpu::Origin3d::ZERO,
                    aspect: wgpu::TextureAspect::All,
                },
                bytemuck::cast_slice(&fine.texels),
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(FINE_N as u32 * 16),
                    rows_per_image: Some(FINE_N as u32),
                },
                wgpu::Extent3d {
                    width: FINE_N as u32,
                    height: FINE_N as u32,
                    depth_or_array_layers: 2,
                },
            );
        }
        let params = Params {
            time: [maps.fine_time as f32, maps.chop, maps.scale, 0.0],
            wind: [maps.toward[0], maps.toward[1], OCEAN_TILES[1], FINE_TILE],
        };
        queue.write_buffer(&self.params, 0, bytemuck::bytes_of(&params));
        self.ready = true;
    }

    pub fn encode(&self, encoder: &mut wgpu::CommandEncoder) {
        if !self.ready {
            return;
        }
        let n = FINE_N as u32;
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("water fine maps"),
            timestamp_writes: None,
        });
        pass.set_bind_group(0, &self.group, &[]);
        pass.set_pipeline(&self.spectrum);
        pass.dispatch_workgroups(n / 16, n / 16, 2);
        pass.set_pipeline(&self.rows);
        pass.dispatch_workgroups(n, 8, 1);
        pass.set_pipeline(&self.columns);
        pass.dispatch_workgroups(n, 8, 1);
        pass.set_pipeline(&self.unpack);
        pass.dispatch_workgroups(n / 16, n / 16, 1);
        pass.set_pipeline(&self.mip);
        for (i, group) in self.mip_groups.iter().enumerate() {
            let size = (n >> (i + 1)).max(1);
            pass.set_bind_group(0, group, &[]);
            pass.dispatch_workgroups(size.div_ceil(8), size.div_ceil(8), 1);
        }
    }
}

/// What the frame groups bind in place of the maps until the waves are first
/// on (`WaterGpu::ocean_view`): one texel per layer, never read (the
/// surface reads the maps only once they are ready, `water_fx.fine.x`). The
/// maps themselves take some 13 MiB and five compute pipelines, made only
/// for a sea that is drawn.
pub fn placeholder(device: &wgpu::Device) -> wgpu::TextureView {
    device
        .create_texture(&wgpu::TextureDescriptor {
            label: Some("water fine maps (none yet)"),
            size: wgpu::Extent3d {
                width: 1,
                height: 1,
                depth_or_array_layers: LAYERS,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba16Float,
            usage: wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        })
        .create_view(&wgpu::TextureViewDescriptor {
            dimension: Some(wgpu::TextureViewDimension::D2Array),
            ..Default::default()
        })
}

fn storage(binding: u32) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::COMPUTE,
        ty: wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Storage { read_only: false },
            has_dynamic_offset: false,
            min_binding_size: None,
        },
        count: None,
    }
}

/// Replaces `cs_rows`/`cs_columns` with a subgroup-shuffle variant
/// when the device supports `Features::SUBGROUP`: stages up to `2 * sg_size`
/// (stages 2..=64 on Apple Silicon / NVIDIA, 2..=128 on AMD) run in registers
/// via `subgroupShuffleXor` with no workgroup barriers or shared-memory traffic,
/// leaving only the scatter and the cross-subgroup stages to synchronize.
pub(crate) fn ocean_shader_source(base: std::borrow::Cow<'static, str>, subgroups: bool) -> std::borrow::Cow<'static, str> {
    if !subgroups {
        return base;
    }
    const START: &str = "// --- line_fft ---";
    const END: &str = "// --- line_fft end ---";
    const SUBGROUP_FFT: &str = r#"fn line_fft_subgroup(t: u32, sg_size: u32, first: vec2<f32>, second: vec2<f32>) {
    // Stage len = 2 (half = 1): w = (1, 0), already in registers.
    var v0 = first + second;
    var v1 = first - second;
    // Stages half = 2, 4, ..., sg_size stay within a single subgroup:
    // each step swaps one value with lane (t ^ m) where m = half / 2 < sg_size.
    let reg_max_half = min(sg_size, N >> 1u);
    for (var half = 2u; half <= reg_max_half; half = half << 1u) {
        let m = half >> 1u;
        let hi = (t & m) != 0u;
        let send = select(v1, v0, hi);
        let recv = subgroupShuffleXor(send, m);
        let a = select(v0, recv, hi);
        let b_in = select(recv, v1, hi);
        let j = t & (half - 1u);
        let len = half << 1u;
        let angle = TAU * f32(j) / f32(len);
        let b = cmul(b_in, vec2<f32>(cos(angle), sin(angle)));
        v0 = a + b;
        v1 = a - b;
    }
    // Scatter register results back to `line` for the remaining cross-subgroup stages.
    let span = reg_max_half << 1u;
    let low = t & (reg_max_half - 1u);
    let base_idx = (t / reg_max_half) * span + low;
    line[base_idx] = v0;
    line[base_idx + reg_max_half] = v1;
    workgroupBarrier();
    for (var len = span << 1u; len <= N; len = len << 1u) {
        let half = len >> 1u;
        let j = t % half;
        let i0 = (t / half) * len + j;
        let i1 = i0 + half;
        let angle = TAU * f32(j) / f32(len);
        let w = vec2<f32>(cos(angle), sin(angle));
        let a = line[i0];
        let b = cmul(line[i1], w);
        line[i0] = a + b;
        line[i1] = a - b;
        workgroupBarrier();
    }
}

// Rows: `fields` into `spare`. One workgroup per row of each field.
@compute @workgroup_size(128, 1, 1)
fn cs_rows(
    @builtin(local_invocation_id) local: vec3<u32>,
    @builtin(workgroup_id) group: vec3<u32>,
    @builtin(subgroup_size) sg_size: u32,
    @builtin(subgroup_id) sg_id: u32,
    @builtin(subgroup_invocation_id) lane: u32,
    @builtin(num_subgroups) count: u32,
) {
    // A shuffle pairs lanes, independent of the order of local invocations.
    // If any subgroup is partial, use the shared-memory FFT for the whole line.
    let full = count * sg_size == 128u;
    let t = select(local.x, sg_id * sg_size + lane, full);
    let y = group.x;
    let slot = group.y;
    let base = (slot * N + y) * N;
    if (full) {
        let i = reverse8(2u * t);
        line_fft_subgroup(t, sg_size, fields[base + i], fields[base + (i + 128u)]);
    } else {
        line[reverse8(t)] = fields[base + t];
        line[reverse8(t + 128u)] = fields[base + (t + 128u)];
        workgroupBarrier();
        line_fft(t);
    }
    spare[base + t] = line[t];
    spare[base + t + 128u] = line[t + 128u];
}

// Columns: `spare` back into `fields`.
@compute @workgroup_size(128, 1, 1)
fn cs_columns(
    @builtin(local_invocation_id) local: vec3<u32>,
    @builtin(workgroup_id) group: vec3<u32>,
    @builtin(subgroup_size) sg_size: u32,
    @builtin(subgroup_id) sg_id: u32,
    @builtin(subgroup_invocation_id) lane: u32,
    @builtin(num_subgroups) count: u32,
) {
    // A shuffle pairs lanes, independent of the order of local invocations.
    // If any subgroup is partial, use the shared-memory FFT for the whole line.
    let full = count * sg_size == 128u;
    let t = select(local.x, sg_id * sg_size + lane, full);
    let x = group.x;
    let slot = group.y;
    let base = slot * N * N + x;
    if (full) {
        let i = reverse8(2u * t);
        line_fft_subgroup(t, sg_size, spare[base + i * N], spare[base + (i + 128u) * N]);
    } else {
        line[reverse8(t)] = spare[base + t * N];
        line[reverse8(t + 128u)] = spare[base + (t + 128u) * N];
        workgroupBarrier();
        line_fft(t);
    }
    fields[base + t * N] = line[t];
    fields[base + (t + 128u) * N] = line[t + 128u];
}"#;
    let Some((head, rest)) = base.split_once(START) else {
        return base;
    };
    let Some((_, tail)) = rest.split_once(END) else {
        return base;
    };
    std::borrow::Cow::Owned(format!("{head}{SUBGROUP_FFT}{tail}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::water_fft::{FETCH, OCEAN_BLOCKS, OCEAN_N, Ocean, Spectrum};
    use glam::Vec2;

    fn half(bits: u16) -> f32 {
        let sign = if bits & 0x8000 != 0 { -1.0 } else { 1.0 };
        let exp = i32::from((bits >> 10) & 0x1f);
        let frac = f32::from(bits & 0x3ff);
        sign * match exp {
            0 => frac * 2f32.powi(-24),
            31 => f32::INFINITY,
            _ => (1.0 + frac / 1024.0) * 2f32.powi(exp - 15),
        }
    }

    /// The GPU's short cascade is the CPU's, sampled twice as finely:
    /// every other texel of it is a texel of the CPU's (boats float on the
    /// surface that is drawn), and its finest cascade has waves of its own.
    #[test]
    fn the_gpu_short_cascade_is_the_cpu_s_and_the_finest_has_ripples() {
        let _gpu = crate::test_gpu::lock();
        let instance = wgpu::Instance::default();
        let Ok(adapter) = pollster::block_on(instance.request_adapter(&Default::default())) else {
            return;
        };
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default())).expect("GPU device");
        let mut ocean = Ocean::new();
        // hours online: the loop keeps the phases the same on both sides
        let maps = ocean.update(
            5.0 * 3600.0 + 7.25,
            Vec2::new(0.8, 0.6),
            12.0,
            Spectrum::Jonswap,
            0.9,
            FETCH,
            1.0,
            true,
        );
        let mut gpu = OceanGpu::new(&device);
        gpu.prepare(&queue, &maps);
        assert!(gpu.ready);
        let n = FINE_N as u32;
        let row = n * 8;
        let readback = device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: crate::readback::readback_size(u64::from(row * n * LAYERS)),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder = device.create_command_encoder(&Default::default());
        gpu.encode(&mut encoder);
        encoder.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture: &gpu.maps,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyBufferInfo {
                buffer: &readback,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(row),
                    rows_per_image: Some(n),
                },
            },
            wgpu::Extent3d {
                width: n,
                height: n,
                depth_or_array_layers: LAYERS,
            },
        );
        queue.submit([encoder.finish()]);
        readback.map_async(wgpu::MapMode::Read, .., |r| r.expect("fine maps readback"));
        device.poll(wgpu::PollType::wait_indefinitely()).expect("GPU completion");
        let bytes = readback.get_mapped_range(..).expect("fine maps");
        let texel = |layer: u32, x: u32, y: u32| -> [f32; 4] {
            let at = ((layer * n + y) * n + x) as usize * 8;
            std::array::from_fn(|k| half(u16::from_le_bytes([bytes[at + 2 * k], bytes[at + 2 * k + 1]])))
        };
        let cpu = |block: usize, x: usize, y: usize| maps.texels[((OCEAN_BLOCKS + block) * OCEAN_N + y) * OCEAN_N + x];
        let mut worst = 0.0f32;
        let mut largest = 0.0f32;
        for y in (0..OCEAN_N).step_by(7) {
            for x in (0..OCEAN_N).step_by(5) {
                for block in 0..2 {
                    let (g, c) = (texel(block as u32, 2 * x as u32, 2 * y as u32), cpu(block, x, y));
                    for k in 0..4 {
                        worst = worst.max((g[k] - c[k]).abs());
                        largest = largest.max(c[k].abs());
                    }
                }
            }
        }
        assert!(largest > 0.01, "the short cascade has waves: {largest}");
        assert!(worst < 0.01 + 0.01 * largest, "GPU vs CPU: {worst} (largest {largest})");
        // the finest cascade: ripples, steep for their size
        let steepest = (0..n)
            .step_by(3)
            .map(|i| {
                let s = texel(3, i, (i * 7) % n);
                s[0].hypot(s[1])
            })
            .fold(0.0f32, f32::max);
        assert!(steepest > 0.02 && steepest.is_finite(), "{steepest}");
        let rms = |layer: u32| {
            let sum: f32 = (0..n * n)
                .map(|i| {
                    let s = texel(layer, i % n, i / n);
                    s[0] * s[0] + s[1] * s[1]
                })
                .sum();
            (sum / (n * n) as f32).sqrt()
        };
        let cpu_rms = |c: usize| {
            let sum: f32 = (0..OCEAN_N * OCEAN_N)
                .map(|i| {
                    let s = maps.texels[(c * OCEAN_BLOCKS + 1) * OCEAN_N * OCEAN_N + i];
                    s[0] * s[0] + s[1] * s[1]
                })
                .sum();
            (sum / (OCEAN_N * OCEAN_N) as f32).sqrt()
        };
        // the sea's slopes as Cox and Munk measured them from the sun's
        // glitter: a mean square slope of 0.003 + 0.00512 U, some 0.25 at
        // 12 m/s, most of it in the short waves
        let total = (cpu_rms(0).powi(2) + rms(1).powi(2) + rms(3).powi(2)).sqrt();
        assert!((0.15..0.4).contains(&total), "{total}");
        assert!((rms(1) - cpu_rms(1)).abs() < 0.01, "{} vs {}", rms(1), cpu_rms(1));
    }

    #[test]
    fn subgroup_ocean_fft_validates_and_matches_portable_on_gpu() {
        use naga::valid::{Capabilities, ValidationFlags, Validator};
        let portable_src = ocean_shader_source(include_str!("shaders/water_ocean.wgsl").into(), false);
        let subgroup_src = ocean_shader_source(include_str!("shaders/water_ocean.wgsl").into(), true);
        assert!(subgroup_src.contains("subgroupShuffleXor"));
        for (src, caps) in [(&*portable_src, Capabilities::empty()), (&*subgroup_src, Capabilities::SUBGROUP)] {
            let module = naga::front::wgsl::parse_str(src).unwrap_or_else(|e| panic!("{}", e.emit_to_string(src)));
            Validator::new(ValidationFlags::all(), caps)
                .validate(&module)
                .unwrap_or_else(|e| panic!("{}", e.emit_to_string(src)));
        }

        let _gpu = crate::test_gpu::lock();
        let instance = wgpu::Instance::default();
        let Ok(adapter) = pollster::block_on(instance.request_adapter(&Default::default())) else {
            return;
        };
        if !adapter.features().contains(wgpu::Features::SUBGROUP) {
            return;
        }
        let mut ocean = Ocean::new();
        let maps = ocean.update(
            5.0 * 3600.0 + 7.25,
            Vec2::new(0.8, 0.6),
            12.0,
            Spectrum::Jonswap,
            0.9,
            FETCH,
            1.0,
            true,
        );
        let run = |features: wgpu::Features| -> Vec<u8> {
            let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
                required_features: features,
                ..Default::default()
            }))
            .expect("GPU device");
            let mut gpu = OceanGpu::new(&device);
            gpu.prepare(&queue, &maps);
            let n = FINE_N as u32;
            let row = n * 8;
            let readback = device.create_buffer(&wgpu::BufferDescriptor {
                label: None,
                size: crate::readback::readback_size(u64::from(row * n * LAYERS)),
                usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                mapped_at_creation: false,
            });
            let mut encoder = device.create_command_encoder(&Default::default());
            gpu.encode(&mut encoder);
            encoder.copy_texture_to_buffer(
                wgpu::TexelCopyTextureInfo {
                    texture: &gpu.maps,
                    mip_level: 0,
                    origin: wgpu::Origin3d::ZERO,
                    aspect: wgpu::TextureAspect::All,
                },
                wgpu::TexelCopyBufferInfo {
                    buffer: &readback,
                    layout: wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(row),
                        rows_per_image: Some(n),
                    },
                },
                wgpu::Extent3d {
                    width: n,
                    height: n,
                    depth_or_array_layers: LAYERS,
                },
            );
            queue.submit([encoder.finish()]);
            readback.map_async(wgpu::MapMode::Read, .., |r| r.expect("readback"));
            device.poll(wgpu::PollType::wait_indefinitely()).expect("GPU completion");
            readback.get_mapped_range(..).expect("mapped").to_vec()
        };
        let portable = run(wgpu::Features::empty());
        let subgroup = run(wgpu::Features::SUBGROUP);
        let n = FINE_N as u32;
        let mut worst = 0.0f32;
        for i in (0..portable.len()).step_by(2) {
            let a = half(u16::from_le_bytes([portable[i], portable[i + 1]]));
            let b = half(u16::from_le_bytes([subgroup[i], subgroup[i + 1]]));
            assert!(a.is_finite() && b.is_finite(), "non-finite ocean sample at {i}");
            worst = worst.max((a - b).abs());
        }
        assert!(worst < 1e-3, "subgroup vs portable FFT diff: {worst} ({n}x{n})");
    }
}

//! Local garment detail. One small GPU graph follows the existing
//! drape. The only output is two reserved ranges of clothing offsets,
//! shared by the raster, shadow, temporal and ray poses.
use crate::gpu_alloc::{try_buffer, try_buffer_init};
use crate::packet::SceneGpu;
use crate::pipeline_cache::CachedPipelines;
use std::sync::Arc;
use wgpu::BufferUsages as Usage;

// Packed checkpoint, in output-major vec4 tiles. See NOTICE.md.
const MODEL: &[u8; 456_224] = include_bytes!("../assets/cloth-nedo.f32");
const NODES: u32 = 32 * 25;
const BIND: u64 = size_of::<crate::SkinBind>() as u64;
const OUTPUT: u64 = ClothStep::BLOCKS as u64 * BIND;

/// Parameters of the local garment at one pose, in pelvis space.
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
pub struct ClothStep {
    /// Seconds, length in metres, activity, reset.
    pub timing: [f32; 4],
    /// First cloth block, row count, occupied columns, first output block.
    pub grid: [u32; 4],
    /// Gravity direction and which output slot the current palette reads.
    pub down: [f32; 4],
    pub rest: [[[f32; 4]; 16]; 9],
    pub guide: [[[f32; 4]; 16]; 9],
}

impl ClothStep {
    /// Four vec4 offsets per SkinBind. Reserve two frames for motion vectors.
    pub const BLOCKS: u32 = NODES / 4;

    fn fits(&self, bytes: u64) -> bool {
        let [first, rows, mask, output] = self.grid.map(u64::from);
        first > 0
            && matches!(rows, 17 | 25)
            && mask != 0
            && output > 0
            && first + 41 <= bytes / BIND
            && (first + 41 <= output || output + 2 * u64::from(Self::BLOCKS) <= first)
            && output * BIND + 2 * OUTPUT <= bytes
            && (self.down[3] == 0.0 || self.down[3] == 1.0)
            && self.timing[0] > 0.0
            && self.timing[0] < 0.1
    }
}

pub(crate) fn source() -> String {
    let cloth = include_str!("shaders/cloth.wgsl");
    let contact = &cloth[cloth.find("fn cloth_unit(").expect("cloth helpers")..cloth.find("fn cloth_pose(").expect("cloth pose")];
    include_str!("shaders/cloth_nedo.wgsl").replace("// CONTACT_FUNCTIONS", contact)
}

#[derive(Default)]
pub(crate) struct Solver {
    pass: Option<Pass>,
    disabled: bool,
    last: Option<Arc<ClothStep>>,
}

impl Solver {
    pub(crate) fn encode(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, encoder: &mut wgpu::CommandEncoder, scene: &SceneGpu) {
        let Some(step) = scene.cloth_step.as_ref().filter(|step| step.fits(scene.skin_binds.size())) else {
            self.last = None;
            return;
        };
        if self.disabled {
            return;
        }
        if self.pass.is_none() {
            match Pass::new(device) {
                Ok(pass) => self.pass = Some(pass),
                Err(reason) => {
                    self.disabled = true;
                    log::warn!("Keeping the coarse garment solve: {reason}");
                    return;
                }
            }
        }
        let Some(pass) = &self.pass else { return };
        // Secondary cameras and repeated frames must not integrate twice.
        if !self.last.as_ref().is_some_and(|last| Arc::ptr_eq(last, step)) {
            let mut input = **step;
            if self.last.as_ref().is_none_or(|last| last.grid[1..] != input.grid[1..]) {
                input.timing[3] = 1.0;
            }
            pass.solve(device, queue, encoder, &scene.skin_binds, &input);
            if self.last.is_none() {
                log::debug!("NeDO clothing: {} nodes, two iterations", 32 * input.grid[1]);
            }
            self.last = Some(step.clone());
        }
        // A skin table growth or coalesced CPU upload may have replaced
        // both ranges. Restore them from the GPU even on a repeated view.
        let base = u64::from(step.grid[3]) * BIND;
        for (i, output) in pass.results.iter().enumerate() {
            encoder.copy_buffer_to_buffer(output, 0, &scene.skin_binds, base + i as u64 * OUTPUT, OUTPUT);
        }
    }
}

struct Pass {
    layout: wgpu::BindGroupLayout,
    kernels: [wgpu::ComputePipeline; 9],
    weights: wgpu::Buffer,
    params: wgpu::Buffer,
    state: wgpu::Buffer,
    features: wgpu::Buffer,
    results: [wgpu::Buffer; 2],
}

impl Pass {
    fn new(device: &wgpu::Device) -> Result<Self, String> {
        let limits = device.limits();
        if limits.max_storage_buffers_per_shader_stage < 6
            || limits.max_compute_invocations_per_workgroup < 128
            || limits.max_compute_workgroup_size_x < 128
            || limits.max_compute_workgroup_storage_size < 8192
            || limits.max_storage_buffer_binding_size < u64::from(NODES) * 72 * 16
        {
            return Err("device limits".into());
        }
        let buffer = |label, size, usage| {
            try_buffer(
                device,
                &wgpu::BufferDescriptor {
                    label: Some(label),
                    size,
                    usage: Usage::STORAGE | usage,
                    mapped_at_creation: false,
                },
            )
        };
        let weights = try_buffer_init(device, "clothing weights", MODEL, Usage::STORAGE)?;
        let params = buffer("cloth step", size_of::<ClothStep>() as u64, Usage::COPY_DST)?;
        let state = buffer("cloth history", (1 + 12 * u64::from(NODES)) * 16, Usage::empty())?;
        let features = buffer("cloth features", u64::from(NODES) * 72 * 16, Usage::empty())?;
        let results = [
            buffer("cloth A", OUTPUT, Usage::COPY_SRC)?,
            buffer("cloth B", OUTPUT, Usage::COPY_SRC)?,
        ];
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("clothing optimizer"),
            entries: &[0, 1, 2, 3, 4, 5].map(|binding| wgpu::BindGroupLayoutEntry {
                binding,
                visibility: wgpu::ShaderStages::COMPUTE,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Storage { read_only: binding < 3 },
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }),
        });
        let pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("clothing optimizer"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("clothing optimizer"),
            source: wgpu::ShaderSource::Wgsl(source().into()),
        });
        let kernels = [
            "predict",
            "contacts",
            "forces",
            "rms",
            "encode_node",
            "graph_node",
            "step_scale",
            "move_node",
            "finish",
        ]
        .map(|name| {
            device.create_compute_pipeline_cached(&wgpu::ComputePipelineDescriptor {
                label: Some(name),
                layout: Some(&pl),
                module: &module,
                entry_point: Some(name),
                compilation_options: Default::default(),
                cache: None,
            })
        });
        Ok(Self {
            layout,
            kernels,
            weights,
            params,
            state,
            features,
            results,
        })
    }

    fn solve(&self, device: &wgpu::Device, queue: &wgpu::Queue, encoder: &mut wgpu::CommandEncoder, skin: &wgpu::Buffer, step: &ClothStep) {
        queue.write_buffer(&self.params, 0, bytemuck::bytes_of(step));
        let buffers = [
            &self.weights,
            &self.params,
            skin,
            &self.state,
            &self.features,
            &self.results[step.down[3] as usize],
        ];
        let bindings = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("clothing step"),
            layout: &self.layout,
            entries: &std::array::from_fn::<_, 6, _>(|i| wgpu::BindGroupEntry {
                binding: i as u32,
                resource: buffers[i].as_entire_binding(),
            }),
        });
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("local garment"),
            timestamp_writes: None,
        });
        pass.set_bind_group(0, &bindings, &[]);
        let n = 32 * step.grid[1];
        let groups = n.div_ceil(64);
        let mut run = |i: usize, count| {
            pass.set_pipeline(&self.kernels[i]);
            pass.dispatch_workgroups(count, 1, 1);
        };
        run(0, groups);
        run(1, groups);
        // Each stage is a separate dispatch for cross-workgroup visibility.
        // One shared contact search, two descent iterations, no readbacks.
        for _ in 0..2 {
            for (i, count) in [groups, 1, n, n, 1, groups].into_iter().enumerate() {
                run(2 + i, count);
            }
        }
        run(8, groups);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bytemuck::Zeroable;

    #[test]
    fn garment_output_cannot_overlap_the_guide_or_run_off_the_table() {
        assert_eq!(size_of::<ClothStep>(), 4656);
        assert_eq!(OUTPUT, 16000);
        let mut step = ClothStep::zeroed();
        step.timing[0] = 1.0 / 60.0;
        step.grid = [1, 25, 0xffff, 42];
        let bytes = 442 * BIND;
        assert!(step.fits(bytes));
        assert!(!step.fits(bytes - BIND));
        for bad in [
            [1, 25, 1, 41],
            [1, 26, 1, 42],
            [1, 17, 0, 42],
            [1, 17, 1, u32::MAX],
            [u32::MAX, 17, 1, 42],
        ] {
            step.grid = bad;
            assert!(!step.fits(bytes));
        }
        step.grid = [401, 17, 0x8383, 1];
        assert!(step.fits(bytes));
    }
}

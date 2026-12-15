//! Reject complete blended draws before the receiver depth passes.
//! The colour and shadow passes always use the original indirect buffer.
//! Keep each command in its slot, including those occlusion already hid.

use super::{Ranges, SceneGpu, uniform_entry};
use crate::pipeline_cache::CachedPipelines;
use crate::rt_shadows::storage_entry;
use crate::types::DrawIndexedIndirect;

pub(super) const MIN_TRIANGLES: u64 = 200_000;
const STRIDE: u64 = std::mem::size_of::<DrawIndexedIndirect>() as u64;

pub(super) struct Filter {
    pipeline: wgpu::ComputePipeline,
    frame: wgpu::BindGroupLayout,
    commands: wgpu::BindGroupLayout,
    ranges: wgpu::Buffer,
}

pub(super) struct Inputs<'a> {
    pub frame: &'a wgpu::Buffer,
    pub scene: &'a SceneGpu,
    pub source: &'a wgpu::Buffer,
    pub output: &'a wgpu::Buffer,
}

// The glow lists may lie between the two runs. Keep the two offsets
// separate and never read or write any commands in between.
fn slots(runs: [(u64, u32); 2], bytes: u64) -> Option<[u32; 4]> {
    let run = |(offset, count): (u64, u32)| {
        let start = u32::try_from(offset / STRIDE).ok()?;
        (offset.is_multiple_of(STRIDE) && u64::from(start.checked_add(count)?) * STRIDE <= bytes).then_some((start, count))
    };
    let (a, n) = run(runs[0])?;
    let (b, m) = run(runs[1])?;
    (n == 0 || m == 0 || a + n <= b).then_some([a, n, b, m])
}

impl Filter {
    pub(super) fn new(device: &wgpu::Device, module: &wgpu::ShaderModule, textures: &wgpu::BindGroupLayout) -> Self {
        let label = Some("blended depth draws");
        let frame = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label,
            entries: &[uniform_entry(0, wgpu::ShaderStages::COMPUTE)],
        });
        let commands = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label,
            entries: &[
                storage_entry(0, true),
                storage_entry(7, true),
                storage_entry(8, false),
                uniform_entry(9, wgpu::ShaderStages::COMPUTE),
            ],
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label,
            bind_group_layouts: &[Some(&frame), Some(&commands), Some(textures)],
            immediate_size: 0,
        });
        let pipeline = device.create_compute_pipeline_cached(&wgpu::ComputePipelineDescriptor {
            label,
            layout: Some(&layout),
            module,
            entry_point: Some("cs_depth_commands"),
            compilation_options: wgpu::PipelineCompilationOptions {
                constants: &[("DEPTH_FACE_CULL", 1.0)],
                ..Default::default()
            },
            cache: None,
        });
        let ranges = device.create_buffer(&wgpu::BufferDescriptor {
            label,
            size: 16,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        Self {
            pipeline,
            frame,
            commands,
            ranges,
        }
    }

    pub(super) fn encode(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        rg: &Ranges,
        input: Inputs<'_>,
    ) -> bool {
        let Inputs {
            frame,
            scene,
            source,
            output,
        } = input;
        let limits = device.limits();
        let count = (rg.blend.1 + rg.blend_under.1).div_ceil(64);
        if count == 0
            || count > limits.max_compute_workgroups_per_dimension
            || source.size().max(output.size()) > limits.max_storage_buffer_binding_size
        {
            return false;
        }
        let Some(ranges) = slots([rg.blend, rg.blend_under], source.size().min(output.size())) else {
            return false;
        };
        queue.write_buffer(&self.ranges, 0, bytemuck::cast_slice(&ranges));
        fn buf(binding: u32, buffer: &wgpu::Buffer) -> wgpu::BindGroupEntry<'_> {
            wgpu::BindGroupEntry {
                binding,
                resource: buffer.as_entire_binding(),
            }
        }
        let label = Some("blended depth draws");
        let globals = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label,
            layout: &self.frame,
            entries: &[buf(0, frame)],
        });
        let commands = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label,
            layout: &self.commands,
            entries: &[buf(0, &scene.records), buf(7, source), buf(8, output), buf(9, &self.ranges)],
        });
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label,
            timestamp_writes: None,
        });
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &globals, &[]);
        pass.set_bind_group(1, &commands, &[]);
        pass.set_bind_group(2, &scene.textures, &[]);
        pass.dispatch_workgroups(count, 1, 1);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_complete_nonoverlapping_depth_runs_can_reuse_the_prepass_buffer() {
        let bytes = 24 * STRIDE;
        let a = (2 * STRIDE, 6);
        let b = (21 * STRIDE, 3);
        assert_eq!(slots([a, b], bytes), Some([2, 6, 21, 3]));
        assert_eq!(slots([(0, 0), b], bytes), Some([0, 0, 21, 3]));
        assert_eq!(slots([a, (0, 0)], bytes), Some([2, 6, 0, 0]));
        assert_eq!(slots([a, b], bytes - 1), None);
        assert_eq!(slots([a, (STRIDE + 1, 2)], bytes), None);
        assert_eq!(slots([a, (7 * STRIDE, 3)], bytes), None);
        assert_eq!(slots([a, (u64::MAX, 1)], bytes), None);
    }
}

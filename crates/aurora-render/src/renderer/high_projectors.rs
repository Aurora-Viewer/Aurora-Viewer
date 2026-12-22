//! Extra projector shadow maps, allocated only above the upstream 16-map limit.
//!
//! Each GPU batch reuses the original sixteen-bin culler. Separate frame
//! snapshots keep later batches from overwriting earlier dispatch parameters.

use super::*;
use bytemuck::{Pod, Zeroable};
use rayon::prelude::*;
use wgpu::util::DeviceExt;

pub(super) const LIMIT: usize = 256;
const BATCH: usize = 16;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct MapU {
    matrix: [[f32; 4]; 4],
    fade: [f32; 4],
}

pub(super) fn array_view(device: &wgpu::Device, size: u32, layers: u32) -> (wgpu::Texture, wgpu::TextureView, Vec<wgpu::TextureView>) {
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("extended projector shadows"),
        size: wgpu::Extent3d {
            width: size,
            height: size,
            depth_or_array_layers: layers,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: SHADOW_FORMAT,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT
            | wgpu::TextureUsages::TEXTURE_BINDING
            | if cfg!(test) {
                wgpu::TextureUsages::COPY_SRC
            } else {
                wgpu::TextureUsages::empty()
            },
        view_formats: &[],
    });
    let view = texture.create_view(&wgpu::TextureViewDescriptor {
        dimension: Some(wgpu::TextureViewDimension::D2Array),
        ..Default::default()
    });
    let targets = (0..layers)
        .map(|layer| {
            texture.create_view(&wgpu::TextureViewDescriptor {
                dimension: Some(wgpu::TextureViewDimension::D2),
                base_array_layer: layer,
                array_layer_count: Some(1),
                ..Default::default()
            })
        })
        .collect();
    (texture, view, targets)
}

pub(super) struct HighProjectors {
    pub view: wgpu::TextureView,
    pub metadata: wgpu::Buffer,
    pub count: u16,
    pub capacity: u16,
    pub size: u32,
    targets: Vec<wgpu::TextureView>,
    uniforms: Vec<wgpu::Buffer>,
    groups: Vec<wgpu::BindGroup>,
    cull: GpuCull,
    active: std::cell::Cell<usize>,
    traced: usize,
}

impl HighProjectors {
    pub fn new(device: &wgpu::Device, layout: &wgpu::BindGroupLayout, sampler: &wgpu::Sampler, count: u16, size: u32) -> Option<Self> {
        let limits = device.limits();
        if usize::from(count) > LIMIT || u32::from(count) > limits.max_texture_array_layers || size > limits.max_texture_dimension_2d {
            log::error!("extended projector shadows: {count} maps of {size}px exceed device limits");
            return None;
        }
        let (result, refused) = crate::gpu_alloc::scoped(device, || {
            let capacity = count.div_ceil(BATCH as u16) * BATCH as u16;
            let (_, view, targets) = array_view(device, size, u32::from(capacity));
            let metadata = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("extended projector metadata"),
                size: (LIMIT * std::mem::size_of::<MapU>()) as u64,
                usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            let uniforms: Vec<_> = (0..capacity)
                .map(|_| {
                    device.create_buffer(&wgpu::BufferDescriptor {
                        label: Some("extended projector view"),
                        size: std::mem::size_of::<ShadowU>() as u64,
                        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                        mapped_at_creation: false,
                    })
                })
                .collect();
            let groups = uniforms
                .iter()
                .map(|buffer| shadow_bind_group(device, layout, buffer, sampler))
                .collect();
            Self {
                view,
                metadata,
                count,
                capacity,
                size,
                targets,
                uniforms,
                groups,
                cull: GpuCull::new(device),
                active: std::cell::Cell::new(usize::MAX),
                traced: 0,
            }
        });
        if refused {
            log::error!(
                "extended projector shadow allocation refused; requested {count} maps of {size}px ({} MiB raw depth)",
                u64::from(count) * u64::from(size) * u64::from(size) * 4 / 1048576
            );
            None
        } else {
            log::info!(
                "extended projector shadows: budget {count}, capacity {}, map {size}px ({} MiB raw depth)",
                result.capacity,
                u64::from(result.capacity) * u64::from(size) * u64::from(size) * 4 / 1048576
            );
            Some(result)
        }
    }

    pub fn matrices(&self, frame: &FrameParams) -> Vec<Option<(SpotShadow, Mat4)>> {
        frame
            .spot_shadows
            .iter()
            .take(usize::from(self.count))
            .map(|spot| {
                let spot = (*spot)?;
                if !frame.shadows || !projector_map_drawn(spot.light, self.traced) {
                    return None;
                }
                Some((spot, frame.lights.get(spot.light as usize)?.projector?.shadow_matrix))
            })
            .collect()
    }

    pub fn upload(&mut self, queue: &wgpu::Queue, frame: &FrameParams, clock: [u32; 4], sides: bool, traced: usize) {
        self.traced = traced;
        let mut maps = vec![MapU::zeroed(); LIMIT];
        let matrices = self.matrices(frame);
        let active = matrices.iter().filter(|entry| entry.is_some()).count();
        if self.active.replace(active) != active {
            log::info!(
                "extended projector shadow maps active: {active}, budget {}, map {}px",
                self.count,
                self.size
            );
        }
        for (slot, entry) in matrices.into_iter().enumerate() {
            let Some((spot, matrix)) = entry else { continue };
            maps[slot] = MapU {
                matrix: matrix.to_cols_array_2d(),
                fade: [1.0 - spot.fade.clamp(0.0, 1.0), 0.0, 0.0, 0.0],
            };
            let uniform = ShadowU {
                vp: matrix.to_cols_array_2d(),
                anim_clock: clock,
                kind: [0, 0, u32::from(sides), 0],
            };
            queue.write_buffer(&self.uniforms[slot], 0, bytemuck::bytes_of(&uniform));
        }
        queue.write_buffer(&self.metadata, 0, bytemuck::cast_slice(&maps));
    }

    #[allow(clippy::too_many_arguments)]
    pub fn encode(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        frame: &FrameParams,
        scene: &crate::packet::SceneGpu,
        base: Option<CullFrame>,
        visibility: &wgpu::Buffer,
        records: &wgpu::BindGroup,
        pipelines: &Pipelines,
        casters: &[ShadowCaster],
        terrain: &[ShadowCaster],
    ) {
        let matrices = self.matrices(frame);
        // CPU-only casters (including terrain) retain the original frustum test;
        // scene meshes stay on the GPU. All views are computed in parallel.
        let cpu: Vec<_> = matrices
            .par_iter()
            .map(|entry| {
                let Some((_, matrix)) = entry else {
                    return (Vec::new(), Vec::new());
                };
                let planes = crate::gpu_cull::view_planes(*matrix).map(|p| p.to_array());
                let list = |source: &[ShadowCaster]| {
                    source
                        .iter()
                        .filter(|c| crate::gpu_cull::sphere_in(&planes, c.center, c.radius))
                        .map(|c| DrawIndexedIndirect::from(&c.cmd))
                        .collect::<Vec<_>>()
                };
                (list(terrain), list(casters))
            })
            .collect();
        let mut indirect = Vec::new();
        let ranges: Vec<_> = cpu
            .iter()
            .map(|(terrain, objects)| {
                let a = (indirect.len() as u64 * 20, terrain.len() as u32);
                indirect.extend_from_slice(terrain);
                let b = (indirect.len() as u64 * 20, objects.len() as u32);
                indirect.extend_from_slice(objects);
                (a, b)
            })
            .collect();
        let index_limit = (scene.indices.size() / 2).min(u64::from(u32::MAX)) as u32;
        for draw in &mut indirect {
            crate::gpu_cull::bound_cpu_draw(draw, index_limit, scene.record_slots);
        }
        let cpu_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("extended projector CPU casters"),
            contents: if indirect.is_empty() {
                &[0; 20]
            } else {
                bytemuck::cast_slice(&indirect)
            },
            usage: wgpu::BufferUsages::INDIRECT,
        });
        let input = crate::gpu_cull::CullInputs {
            faces: &scene.faces,
            objects: &scene.objects,
            palettes: &scene.palettes,
            skin_binds: &scene.skin_binds,
            boxes: &scene.joint_boxes,
        };
        for first in (0..matrices.len()).step_by(BATCH) {
            let end = (first + BATCH).min(matrices.len());
            if matrices[first..end].iter().all(Option::is_none) {
                continue;
            }
            if let Some(mut cull_frame) = base {
                cull_frame.sizes[3] &= 0xffff;
                cull_frame.sizes[3] &= !(frame_flags::OCCLUSION | frame_flags::SPOT_SHELTER);
                cull_frame.sizes[3] |= frame_flags::SHADOWS | frame_flags::SHADOW_ALPHA_ALL;
                for k in 0..BATCH {
                    cull_frame.spots[k] = [[0.0; 4]; 6];
                    if let Some((_, matrix)) = matrices.get(first + k).and_then(|entry| *entry) {
                        cull_frame.spots[k] = crate::gpu_cull::view_planes(matrix).map(|p| p.to_array());
                        cull_frame.sizes[3] |= frame_flags::SPOT << k;
                    }
                }
                let snapshot = self
                    .cull
                    .prepare(device, queue, scene.face_count, scene.object_count, index_limit, cull_frame);
                let buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: Some("projector culling batch snapshot"),
                    contents: bytemuck::bytes_of(&snapshot),
                    usage: wgpu::BufferUsages::UNIFORM,
                });
                self.cull.encode_frame(device, encoder, &input, visibility, None, &buffer);
            }
            for slot in first..end {
                if matrices[slot].is_none() {
                    continue;
                }
                let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("extended projector shadow"),
                    color_attachments: &[],
                    depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                        view: &self.targets[slot],
                        depth_ops: Some(wgpu::Operations {
                            load: wgpu::LoadOp::Clear(1.0),
                            store: wgpu::StoreOp::Store,
                        }),
                        stencil_ops: None,
                    }),
                    timestamp_writes: None,
                    occlusion_query_set: None,
                    multiview_mask: None,
                });
                pass.set_bind_group(1, records, &[]);
                pass.set_bind_group(2, &scene.textures, &[]);
                pass.set_bind_group(3, &self.groups[slot], &[]);
                pass.set_vertex_buffer(0, scene.vertices.slice(..));
                pass.set_vertex_buffer(1, scene.skin.slice(..));
                pass.set_index_buffer(scene.indices.slice(..), wgpu::IndexFormat::Uint16);
                for (pipeline, range) in [(&pipelines.shadow_terrain, ranges[slot].0), (&pipelines.shadow, ranges[slot].1)] {
                    pass.set_pipeline(pipeline);
                    if range.1 != 0 {
                        pass.multi_draw_indexed_indirect(&cpu_buffer, range.0, range.1);
                    }
                }
                if base.is_some() {
                    let bin = BIN_SPOT + slot - first;
                    pass.multi_draw_indexed_indirect_count(
                        self.cull.args(),
                        self.cull.region_offset(bin),
                        self.cull.counts(),
                        GpuCull::count_offset(bin),
                        self.cull.cap(),
                    );
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_256_projector_layers_retain_distinct_depths_on_gpu() {
        let _gpu = crate::test_gpu::lock();
        let instance = wgpu::Instance::default();
        let Ok(adapter) = pollster::block_on(instance.request_adapter(&Default::default())) else {
            return;
        };
        let (device, queue) = pollster::block_on(adapter.request_device(&Default::default())).expect("projector test device");
        let (texture, _view, targets) = array_view(&device, 8, 256);
        let readback = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("projector layer readback"),
            size: crate::readback::readback_size(256 * 8 * 256),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder = device.create_command_encoder(&Default::default());
        for (index, target) in targets.iter().enumerate() {
            let pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("projector layer sentinel"),
                color_attachments: &[],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: target,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear((index + 1) as f32 / 257.0),
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: None,
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            drop(pass);
        }
        let mut source = texture.as_image_copy();
        source.aspect = wgpu::TextureAspect::DepthOnly;
        encoder.copy_texture_to_buffer(
            source,
            wgpu::TexelCopyBufferInfo {
                buffer: &readback,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(256),
                    rows_per_image: Some(8),
                },
            },
            texture.size(),
        );
        queue.submit([encoder.finish()]);
        readback.map_async(wgpu::MapMode::Read, .., |result| result.expect("projector depth readback"));
        device.poll(wgpu::PollType::wait_indefinitely()).expect("projector GPU completion");
        let bytes = readback.get_mapped_range(..).expect("projector depth data");
        for index in 0..256 {
            let offset = index * 8 * 256;
            let actual = f32::from_le_bytes(bytes[offset..offset + 4].try_into().expect("one depth value"));
            assert!(
                (actual - (index + 1) as f32 / 257.0).abs() < 1e-6,
                "projector layer {index}: {actual}"
            );
        }
    }
}

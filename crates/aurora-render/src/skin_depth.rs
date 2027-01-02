//! PRE1 for large, anchored meshes with repeated joint weights.
//!
//! The cached mesh table contains **indices** only. The first compute
//! pass identifies matching visible draws in the current indirect list.
//! A point draw per admitted record evaluates its representatives from
//! this frame's palette, using the mesh's original vertex attributes.
//! This preserves the hardware conversion of the normalized weights.
//! The regular depth shader consumes every ineligible draw, in place.

use super::*;
use crate::gpu_cull::COUNT_SKIN_JOBS;

const PAIRS: u32 = 32;
const MAX_DRAWS: u32 = 65536;
const MAX_JOBS: u32 = 256;
const MAX_MATRICES: u32 = 65535;

// The alpha-tested casters of the sun and the projectors have all been
// drawn. Rain and fog can read the shelter's commands again. Use the
// longest contiguous range that leaves those commands intact.
fn spare(shelter: Option<usize>) -> (usize, usize) {
    const { assert!(BIN_SHADOW_ALPHA + 3 == BIN_SPOT && SPOT_SHADOWS == 16 && BIN_SPOT + SPOT_SHADOWS == BIN_WATER_EXCLUSION) }
    let start = BIN_SHADOW_ALPHA;
    let end = BIN_WATER_EXCLUSION;
    let Some(slot) = shelter else { return (start, end - start) };
    let used = BIN_SPOT + slot;
    if used - start >= end - (used + 1) {
        (start, used - start)
    } else {
        (used + 1, end - (used + 1))
    }
}

pub(super) struct SkinDepth {
    classify: wgpu::ComputePipeline,
    depth: wgpu::RenderPipeline,
    bake: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
}

#[derive(Default)]
pub(super) struct Tables {
    // The scene owns the faces. Inserting or removing a mesh dissociates
    // this weak pointer even if the vertex offset is immediately reused.
    data: Option<(std::sync::Weak<Vec<crate::skin_slots::Face>>, wgpu::Buffer)>,
    scratch: Option<Scratch>,
    retry: crate::gpu_alloc::Backoff,
}

struct Scratch {
    jobs: wgpu::Buffer,
    discard: wgpu::TextureView,
}

const HEADER_WORDS: usize = 4 + MAX_JOBS as usize * 2;

fn table_len(faces: &[crate::skin_slots::Face]) -> usize {
    HEADER_WORDS + 8 * faces.len() + faces.iter().map(|f| f.data.words.len()).sum::<usize>()
}

fn write_table(faces: &[crate::skin_slots::Face], mut write: impl FnMut(&[u32])) {
    // Four header words, two link words per admitted job,
    // sorted eight-word face records, then packed u8 or u16 group indices
    // and local u16 representatives for each mesh. Write sequentially.
    let mut header = [0u32; HEADER_WORDS];
    header[0] = faces.len() as u32;
    header[1] = HEADER_WORDS as u32;
    write(&header);
    let mut cursor = HEADER_WORDS + 8 * faces.len();
    for face in faces {
        let mesh = face.mesh;
        let w = &face.data;
        // vertex_index already includes the draw's base vertex.
        // Add a wrapping offset in units of slots. The point draw
        // reads u16 mesh indices from the following word boundary.
        let per_word = if w.key_count > 256 { 2 } else { 4 };
        let delta = (cursor as u32 * per_word).wrapping_sub(mesh.vertex_offset);
        let indices = (cursor as u32 + mesh.vertex_count.div_ceil(per_word)) * 2;
        write(&[
            mesh.vertex_offset,
            mesh.index_offset,
            mesh.index_count,
            mesh.vertex_count,
            delta,
            indices,
            w.key_count,
            w.covered,
        ]);
        cursor += w.words.len();
    }
    for face in faces {
        write(&face.data.words);
    }
}

fn upload_table(device: &wgpu::Device, faces: &[crate::skin_slots::Face]) -> Result<wgpu::Buffer, String> {
    let len = table_len(faces);
    if len > 1024 * 1024 {
        return Err("asset limit".into());
    }
    let data = crate::gpu_alloc::try_buffer(
        device,
        &wgpu::BufferDescriptor {
            label: Some("per-vertex pose indices"),
            size: len as u64 * 4,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::INDEX,
            mapped_at_creation: true,
        },
    )?;
    {
        let mut view = data.get_mapped_range_mut(..).map_err(|why| why.to_string())?;
        let mut at = 0;
        write_table(faces, |words| {
            let bytes = bytemuck::cast_slice(words);
            view.slice(at..at + bytes.len()).copy_from_slice(bytes);
            at += bytes.len();
        });
        debug_assert_eq!(at, 4 * len);
    }
    data.unmap();
    Ok(data)
}

impl Tables {
    fn prepare(&mut self, device: &wgpu::Device, scene: &SceneGpu) -> Result<(), String> {
        use crate::gpu_alloc::{try_buffer, try_texture};
        const { assert!(MAX_JOBS == 256) } // low eight instance bits in the two private command lists
        if scene.record_slots > 262_144 {
            return Err("record limit".into());
        }
        let buffer = |size, usage| {
            try_buffer(
                device,
                &wgpu::BufferDescriptor {
                    label: Some("pose scratch"),
                    size,
                    usage,
                    mapped_at_creation: false,
                },
            )
        };
        let faces = scene.skin_slots.as_ref().unwrap();
        let snap = std::sync::Arc::downgrade(faces);
        if self.data.as_ref().is_some_and(|(key, _)| std::sync::Weak::ptr_eq(key, &snap)) {
            return Ok(());
        }
        self.data = None;

        // A refusal after the early frame check (UI, weather or geometry)
        // takes priority over rebuilding these optional tables. Leave
        // data empty so this draw uses the ordinary prepass.
        if crate::gpu_alloc::full_since().is_some_and(|at| at.elapsed() < WATER_COPY_IDLE) {
            self.scratch = None;
            return Ok(());
        }
        if self.scratch.is_none() {
            let jobs = buffer(
                5 * 4 * u64::from(MAX_JOBS),
                wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::INDIRECT,
            )?;
            let (_, discard) = try_texture(
                device,
                &wgpu::TextureDescriptor {
                    label: Some("point pass"),
                    size: wgpu::Extent3d {
                        width: 256,
                        height: 256,
                        depth_or_array_layers: 1,
                    },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: wgpu::TextureFormat::R8Unorm,
                    usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
                    view_formats: &[],
                },
                &Default::default(),
                256 * 256,
                false,
            )?;
            self.scratch = Some(Scratch { jobs, discard });
        }
        let data = upload_table(device, faces)?;
        self.data = Some((snap, data));
        Ok(())
    }
}

impl SkinDepth {
    /// Keep a bad pipeline local to this optional path.
    pub(super) fn make(
        device: &wgpu::Device,
        frame_layout: &wgpu::BindGroupLayout,
        scene_layout: &wgpu::PipelineLayout,
        module: Option<&wgpu::ShaderModule>,
        desc: PipeDesc,
    ) -> Option<Self> {
        let module = module?;
        let (made, error) = crate::gpu_alloc::scoped_error(device, || {
            let depth = make_pipeline_folded(device, module, None, scene_layout, desc, &[], true);
            Self::new(device, frame_layout, module, depth)
        });
        if let Some(error) = error {
            log::warn!("shared skin depth unavailable: {error}");
            return None;
        }
        Some(made)
    }

    fn new(device: &wgpu::Device, frame_layout: &wgpu::BindGroupLayout, module: &wgpu::ShaderModule, depth: wgpu::RenderPipeline) -> Self {
        use crate::compute_modules::ComputeModules;
        let src = include_str!("shaders/skin_depth.wgsl");
        let classify = device.create_compute_pipeline_cached(&wgpu::ComputePipelineDescriptor {
            label: Some("point ranges"),
            layout: None,
            module: &device.create_compute_module(wgpu::ShaderModuleDescriptor {
                label: Some("point ranges"),
                source: wgpu::ShaderSource::Wgsl(src.into()),
            }),
            entry_point: Some("runs"),
            compilation_options: Default::default(),
            cache: None,
        });
        let entries = [0u32, 1, 2, 3, 4, 5, 6].map(|binding| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: if binding == 6 {
                wgpu::ShaderStages::FRAGMENT
            } else {
                wgpu::ShaderStages::VERTEX
            },
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Storage { read_only: binding != 6 },
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        });
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("point keys"),
            entries: &entries,
        });
        let bake_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("point keys"),
            bind_group_layouts: &[Some(frame_layout), Some(&layout)],
            immediate_size: 0,
        });
        let bake = device.create_render_pipeline_cached(&wgpu::RenderPipelineDescriptor {
            label: Some("key points"),
            layout: Some(&bake_layout),
            vertex: wgpu::VertexState {
                module,
                entry_point: Some("vs_key_bake"),
                compilation_options: Default::default(),
                buffers: &[Some(vertex_layout()), Some(skin_layout())],
            },
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::PointList,
                ..Default::default()
            },
            depth_stencil: None,
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module,
                entry_point: Some("fs_key_bake"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: wgpu::TextureFormat::R8Unorm,
                    blend: None,
                    write_mask: wgpu::ColorWrites::empty(),
                })],
            }),
            multiview_mask: None,
            cache: None,
        });
        Self {
            classify,
            depth,
            bake,
            layout,
        }
    }

    pub(super) fn can_encode(cap: u32) -> bool {
        // The narrowest spare argument region must fit the eligibility
        // mask and two words per draw. Keep the matrix binding aligned.
        cap >= 4096 && cap.is_multiple_of(128)
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn encode(
        &self,
        cache: &mut Tables,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        cull: &GpuCull,
        scene: &SceneGpu,
        layout: &wgpu::BindGroupLayout,
        frame: &wgpu::BindGroup,
        shelter: Option<usize>,
    ) -> Option<wgpu::BindGroup> {
        let cap = cull.cap();
        debug_assert!(Self::can_encode(cap));
        let now = std::time::Instant::now();
        if !cache.retry.ready(now) {
            return None;
        }
        if let Err(why) = cache.prepare(device, scene) {
            cache.data = None;
            cache.scratch = None;
            cache.retry.failed(now);
            log::warn!("shared skin tables unavailable: {why}");
            return None;
        }
        let (_, data) = cache.data.as_ref()?;
        let temp = cache.scratch.as_ref()?;
        let pipe = &self.classify;
        let (first, width) = spare(shelter);
        let ((find, draw, write), error) = crate::gpu_alloc::scoped_error(device, || {
            let find = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("point classifier"),
                layout: &pipe.get_bind_group_layout(0),
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: cull.args().as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: cull.counts().as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: scene.records.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 3,
                        resource: data.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 4,
                        resource: temp.jobs.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 5,
                        resource: scene.palettes.as_entire_binding(),
                    },
                ],
            });
            // One argument is five words, a matrix sixteen.
            let matrices_count = (cap * width as u32 * 5 / 16).min(MAX_MATRICES);
            let matrices = || {
                wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                    buffer: cull.args(),
                    offset: cull.region_offset(first),
                    size: wgpu::BufferSize::new(u64::from(matrices_count) * 64),
                })
            };
            let group = |layout: &wgpu::BindGroupLayout, write: bool| {
                device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("key vertices"),
                    layout,
                    entries: &[
                        wgpu::BindGroupEntry {
                            binding: 0,
                            resource: scene.records.as_entire_binding(),
                        },
                        wgpu::BindGroupEntry {
                            binding: 1,
                            resource: scene.palettes.as_entire_binding(),
                        },
                        wgpu::BindGroupEntry {
                            binding: 2,
                            resource: scene.skin_binds.as_entire_binding(),
                        },
                        wgpu::BindGroupEntry {
                            binding: 3,
                            resource: if write { scene.palettes.as_entire_binding() } else { matrices() },
                        },
                        wgpu::BindGroupEntry {
                            binding: 4,
                            resource: data.as_entire_binding(),
                        },
                        wgpu::BindGroupEntry {
                            binding: 5,
                            resource: scene.skin_products.vertex_binding(),
                        },
                        wgpu::BindGroupEntry {
                            binding: 6,
                            resource: if write { matrices() } else { cull.masks().0.as_entire_binding() },
                        },
                    ],
                })
            };
            let draw = group(layout, false);
            let write = group(&self.layout, true);
            (find, draw, write)
        });
        if let Some(error) = error {
            cache.data = None;
            cache.scratch = None;
            cache.retry.failed(now);
            log::warn!("skin depth bindings unavailable: {error}");
            return None;
        }
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("point split"),
            timestamp_writes: None,
        });
        pass.set_pipeline(pipe);
        pass.set_bind_group(0, &find, &[]);
        // Encode the available span in the dispatch width. Eighteen
        // groups suffice even at the 65536 command limit.
        pass.dispatch_workgroups(2 * width as u32, 1, 1);
        pass.dispatch_workgroups(1, 1, 1);
        pass.dispatch_workgroups(1, PAIRS, 1);
        drop(pass);

        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("one point per set of weights"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &temp.discard,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                    store: wgpu::StoreOp::Discard,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_pipeline(&self.bake);
        pass.set_bind_group(0, frame, &[]);
        pass.set_bind_group(1, &write, &[]);
        pass.set_vertex_buffer(0, scene.vertices.slice(..));
        pass.set_vertex_buffer(1, scene.skin.slice(..));
        pass.set_index_buffer(data.slice(..), wgpu::IndexFormat::Uint16);
        pass.multi_draw_indexed_indirect_count(&temp.jobs, 0, cull.counts(), GpuCull::count_offset(COUNT_SKIN_JOBS), MAX_JOBS);
        drop(pass);
        cache.retry.succeeded();
        Some(draw)
    }

    /// The classifier never moves or overwrites the original draws. For
    /// each pair the ordinary range precedes a run of at most 32 shared
    /// draws. Pair zero can read its ordinary prefix from PRE1. The last
    /// pair has only an ordinary tail. Large scenes keep any excess.
    pub(super) fn draw(
        &self,
        pass: &mut wgpu::RenderPass,
        cull: &GpuCull,
        ordinary: &wgpu::RenderPipeline,
        records: &wgpu::BindGroup,
        shared: &wgpu::BindGroup,
    ) -> u32 {
        let step = (cull.cap() * 2 / PAIRS).min(4096) & !31;
        let head = cull.region_offset(REGION_PRE2 + 3);
        let base = cull.region_offset(REGION_PRE2);
        for i in 0..PAIRS {
            for part in 0..2u32 {
                if part == 1 && i + 1 == PAIRS {
                    break;
                }
                let (at, max) = if part == 0 && i == 0 {
                    (cull.region_offset(REGION_PRE1), cull.cap())
                } else if part == 0 {
                    (base + u64::from(i * step) * 20, step)
                } else {
                    (base + u64::from(cull.cap() * 2 + i * 32) * 20, 32)
                };
                pass.set_pipeline(if part == 0 { ordinary } else { &self.depth });
                pass.set_bind_group(1, if part == 0 { records } else { shared }, &[]);
                let count = head + 4 * u64::from(i * 3 + part + 1);
                pass.multi_draw_indexed_indirect_count(cull.args(), at, cull.args(), count, max);
            }
        }
        if cull.cap() > MAX_DRAWS {
            let at = cull.region_offset(REGION_PRE1) + u64::from(MAX_DRAWS) * 20;
            pass.multi_draw_indexed_indirect_count(cull.args(), at, cull.args(), head + 129 * 4, cull.cap() - MAX_DRAWS);
        }
        // Include the single multi-draw that produced the matrices.
        PAIRS * 2 + u32::from(cull.cap() > MAX_DRAWS)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn gpu_lookup_matches_the_imported_weights_at_large_vertex_offsets() {
        use crate::skin_slots::{Face, SkinSlotWeights};
        let weights = SkinSlotWeights::configure(true).unwrap();
        // Both slot widths and odd tails. The vertex offset is much larger
        // than the table, so its vertex-to-slot translation must wrap.
        let make = |keys: u16, base: u32| {
            let skin: Vec<_> = (0..9011u16)
                .map(|i| {
                    let k = i % keys;
                    crate::SkinVertex {
                        joints: [4, 3, 7, 5],
                        weights: [u16::MAX - k, 0, k, 0],
                    }
                })
                .collect();
            let indices: Vec<_> = (0..27_033u16).map(|i| i % 9011).collect();
            Face {
                mesh: crate::MeshAlloc {
                    vertex_offset: base,
                    index_offset: 2 * base,
                    vertex_count: skin.len() as u32,
                    index_count: indices.len() as u32,
                },
                data: std::sync::Arc::new(weights.prepare(&skin, &indices).unwrap()),
            }
        };
        let faces = [make(256, 210_000), make(257, 330_017)];
        let mut words = Vec::new();
        write_table(&faces, |w| words.extend_from_slice(w));
        assert_eq!(words.len(), table_len(&faces));
        assert_eq!(words[0], 2);
        let start = words[1] as usize;
        assert_eq!(start, 4 + 2 * MAX_JOBS as usize);
        assert!(words[4..start].iter().all(|v| *v == 0));
        for (i, face) in faces.iter().enumerate() {
            let row = &words[start + i * 8..][..8];
            let n = face.data.key_count;
            let wide = u32::from(n > 256);
            for local in 0..face.mesh.vertex_count {
                let vertex = face.mesh.vertex_offset + local;
                let v = row[4].wrapping_add(vertex);
                let word = words[(v >> (2 - wide)) as usize];
                let mask = if wide == 1 { 65535 } else { 255 };
                let id = (word >> (((v << wide) & 3) * 8)) & mask;
                assert_eq!(id, local % n);
                let at = row[5] + id;
                assert_eq!((words[(at >> 1) as usize] >> ((at & 1) * 16)) & 65535, local % n);
            }
        }
    }

    #[test]
    fn scratch_stays_between_the_shadow_passes_and_the_water_mask() {
        for slot in (0..SPOT_SHADOWS).map(Some).chain([None]) {
            let (start, width) = spare(slot);
            assert!((9..=19).contains(&width));
            assert!(start >= BIN_SHADOW_ALPHA && start + width <= BIN_WATER_EXCLUSION);
            if let Some(slot) = slot {
                assert!(!(start..start + width).contains(&(BIN_SPOT + slot)));
            }
            // One group covers 128 lanes and 32 blocks per lane.
            assert!(2 * width * 128 * 32 >= MAX_DRAWS as usize);
        }
    }
}

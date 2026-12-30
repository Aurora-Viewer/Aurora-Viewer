//! Share the costly current hair pose between draws. The work list and
//! output belong to a frame packet, just like the vertex and palette
//! buffers. There is no GPU readback or reuse of an earlier simulation.
//! Index expansion in the ray tracer can pose a strand vertex six times
//! before the raster passes even use it. Only share those faces on the
//! frames they are actually rebuilt. A single draw is cheaper inline.

use crate::arena::{GeometryArena, RecordStore};
use crate::gpu_alloc::{Backoff, try_buffer};
use crate::packet::SceneGpu;
use crate::pipeline_cache::CachedPipelines;
use crate::types::{AVATAR_HAIR_MARK, AVATAR_HAIR_PHYSICS, DrawRecord, PALETTE_STRIDE, SKELETON_ANCHOR, SkinVertex, Vertex, flags};
use crate::writes::GpuWrites;
use glam::Vec3;
use std::time::Instant;

// Spend at most 16 MiB on vertex data, nearest wearers first. A distant
// or over-budget face still gets the full solver whenever it is drawn.
const MAX_VERTICES: u32 = 512 * 1024;
const MIN_VERTICES: u32 = 2048;
const MAX_FACES: usize = 4096;
const RANGE: f32 = 12.0;
// The depth command pass reserves group 1 bindings 7 through 9 in object.wgsl.
pub(crate) const RESULT_BINDING: u32 = 10;

#[derive(Clone)]
pub(crate) struct Frame {
    pub output: wgpu::Buffer,
    jobs: wgpu::Buffer,
    groups: u32,
}

pub(crate) struct Pool {
    enabled: bool,
    empty: wgpu::Buffer,
    output: wgpu::Buffer,
    jobs: wgpu::Buffer,
    groups: u32,
    candidates: Vec<(f32, u32, u32, u32)>,
    work: Vec<[u32; 4]>,
    backoff: Backoff,
}

fn desc(label: &'static str, size: u64) -> wgpu::BufferDescriptor<'static> {
    wgpu::BufferDescriptor {
        label: Some(label),
        size,
        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    }
}

fn distance(rec: &DrawRecord, palettes: &[[[f32; 4]; 4]], eye: Vec3) -> Option<f32> {
    let [bits, joint, ..] = rec.flags;
    if bits & flags::ANCHORED == 0 || rec.hair[3] != 0 {
        return None;
    }
    let base = match rec.hair[0] {
        1 if bits & flags::SKINNED != 0 => joint,
        2 if bits & flags::SKINNED == 0 => joint - joint % PALETTE_STRIDE,
        _ => return None,
    } as usize;
    if palettes.get(base + AVATAR_HAIR_PHYSICS as usize)?[3][3] != AVATAR_HAIR_MARK {
        return None;
    }
    let origin = palettes.get(base + SKELETON_ANCHOR as usize)?[3];
    let d = Vec3::from_slice(&origin).distance_squared(eye);
    (d <= RANGE * RANGE).then_some(d)
}

fn reusable(mesh: &crate::MeshAlloc, base_vertex: u32, first_index: u32, index_count: u32) -> bool {
    mesh.vertex_offset == base_vertex && mesh.index_offset == first_index && index_count >= mesh.vertex_count.saturating_mul(2)
}

// First row is the header. Each following row describes a contiguous
// range in the arena and in the packed output. Never cache half a face.
fn plan(candidates: &mut [(f32, u32, u32, u32)], slots: u32, work: &mut Vec<[u32; 4]>) -> u32 {
    candidates.sort_unstable_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
    work.clear();
    work.push([0; 4]);
    let mut vertices = 0;
    for &(_, record, first, count) in candidates.iter() {
        if work.len() > MAX_FACES || vertices == MAX_VERTICES {
            break;
        }
        if count != 0 && count <= MAX_VERTICES - vertices && (work.len() == 1 || work.last().is_some_and(|row| row[0] != record)) {
            work.push([record, first, count, vertices]);
            vertices += count;
        }
    }
    work[0] = [work.len() as u32 - 1, slots, vertices, 0];
    vertices
}

impl Pool {
    pub(crate) fn new(device: &wgpu::Device) -> Self {
        let empty = device.create_buffer(&desc("empty hair pose", 16));
        Self {
            enabled: device.features().contains(crate::rt_shadows::FEATURES) && std::env::var("AURORA_HAIR_CACHE").as_deref() != Ok("0"),
            output: empty.clone(),
            jobs: empty.clone(),
            empty,
            groups: 0,
            candidates: Vec::new(),
            work: Vec::new(),
            backoff: Backoff::default(),
        }
    }

    pub(crate) fn frame(&self) -> Frame {
        Frame {
            output: if self.groups == 0 { &self.empty } else { &self.output }.clone(),
            jobs: self.jobs.clone(),
            groups: self.groups,
        }
    }

    /// True when the records bind group needs a different output buffer.
    pub(crate) fn prepare(
        &mut self,
        device: &wgpu::Device,
        writes: &mut GpuWrites,
        records: &RecordStore,
        arena: &GeometryArena,
        palettes: &[[[f32; 4]; 4]],
        rt: Option<&crate::rt_shadows::Faces>,
    ) -> bool {
        let active = std::mem::take(&mut self.groups) != 0;
        let Some(rt) = rt.filter(|rt| !rt.posed.is_empty()) else {
            return active;
        };
        let eye = Vec3::from_array(rt.eye);
        if !self.enabled || records.hair_meshes.is_empty() {
            return active;
        }
        let limit = device.limits().max_storage_buffer_binding_size.min(device.limits().max_buffer_size);
        if arena.vertex_buffer.size() > limit || arena.skin_buffer.size() > limit {
            return active;
        }
        // Match the directory cleared by Pass::encode even if the GPU record buffer could not grow.
        let slots = records.gpu_slots().0 as u32;
        let bound =
            (arena.vertex_buffer.size() / size_of::<Vertex>() as u64).min(arena.skin_buffer.size() / size_of::<SkinVertex>() as u64);
        self.candidates.clear();
        for face in &rt.posed {
            let id = face.record;
            if let Some(mesh) = records.hair_meshes.get(&id)
                && reusable(mesh, face.base_vertex, face.first_index, face.index_count)
                && id < slots
                && u64::from(mesh.vertex_offset) + u64::from(mesh.vertex_count) <= bound
                && let Some(d) = records.get(id).and_then(|rec| distance(rec, palettes, eye))
            {
                self.candidates.push((d, id, mesh.vertex_offset, mesh.vertex_count));
            }
        }
        let vertices = plan(&mut self.candidates, slots, &mut self.work);
        // Amortise the dispatch, binding and directory clear for tiny accessories.
        if vertices < MIN_VERTICES {
            return active;
        }
        let bytes = (u64::from(slots) + 2 * u64::from(vertices)) * 16;
        if bytes > limit {
            return active;
        }
        let grow = self.output.size() < bytes;
        let job_bytes = self.work.len() as u64 * 16;
        if grow || self.jobs.size() < job_bytes {
            let now = Instant::now();
            if !self.backoff.ready(now) {
                return active;
            }
            for (buffer, size, label) in [(&mut self.jobs, job_bytes, "hair work"), (&mut self.output, bytes, "hair pose")] {
                if buffer.size() < size {
                    match try_buffer(device, &desc(label, size.next_power_of_two().min(limit))) {
                        Ok(new) => *buffer = new,
                        Err(e) => {
                            log::warn!("{label} allocation failed ({e}), using inline hair");
                            self.backoff.failed(now);
                            return active;
                        }
                    }
                }
            }
            self.backoff.succeeded();
        }
        writes.write_buffer(&self.jobs, 0, bytemuck::cast_slice(&self.work));
        self.groups = vertices.div_ceil(64);
        if !active || grow {
            log::debug!(
                "hair pose: {} faces, {vertices} vertices, {} bytes",
                self.work.len() - 1,
                self.output.size()
            );
        }
        !active || grow
    }
}

/// Keep the original vertex-stage limits and layout on devices whose
/// geometry arena cannot be read by a compute shader.
pub(crate) fn with_lookup(object: &str) -> String {
    let mut src = object.replace(
        "// HAIR_POSE_LOOKUP",
        r#"
    let row = hair_row(in.instance, in.vertex);
    if (row != 0u) {
        return HairEval(bitcast<vec3<f32>>(hair_result[row].xyz), bitcast<vec3<f32>>(hair_result[row + 1u].xyz));
    }"#,
    );
    src.push_str(&format!(
        "\n@group(1) @binding({RESULT_BINDING}) var<storage, read> hair_result: array<vec4<u32>>;\n"
    ));
    src.push_str(include_str!("shaders/hair_read.wgsl"));
    src
}

pub(crate) fn source(features: wgpu::Features) -> String {
    let mut src = crate::renderer::scene_shader_source(features, crate::shader_paths::ShaderPaths::ALL);
    src.push_str(include_str!("shaders/hair_pose.wgsl"));
    src
}

pub(crate) struct Pass {
    pipeline: wgpu::ComputePipeline,
    inputs: wgpu::BindGroupLayout,
    records: wgpu::BindGroupLayout,
}

impl Pass {
    pub(crate) fn new(device: &wgpu::Device) -> Option<Self> {
        if !device.features().contains(crate::rt_shadows::FEATURES) {
            return None;
        }
        let layout = |label, start: u32, writable: bool| {
            let entries = [0u32, 1, 2, 3].map(|i| wgpu::BindGroupLayoutEntry {
                binding: start + i,
                visibility: wgpu::ShaderStages::COMPUTE,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Storage {
                        read_only: !writable || i != 3,
                    },
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            });
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some(label),
                entries: &entries,
            })
        };
        let inputs = layout("hair inputs", 50, true);
        let records = layout("hair records", 0, false);
        let pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("hair pose"),
            bind_group_layouts: &[Some(&inputs), Some(&records)],
            immediate_size: 0,
        });
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("hair pose"),
            source: wgpu::ShaderSource::Wgsl(source(device.features()).into()),
        });
        let pipeline = device.create_compute_pipeline_cached(&wgpu::ComputePipelineDescriptor {
            label: Some("hair pose"),
            layout: Some(&pl),
            module: &module,
            entry_point: Some("cs_hair_pose"),
            compilation_options: Default::default(),
            cache: None,
        });
        Some(Self { pipeline, inputs, records })
    }

    pub(crate) fn encode(&self, device: &wgpu::Device, encoder: &mut wgpu::CommandEncoder, scene: &SceneGpu) {
        let frame = &scene.hair;
        if frame.groups == 0 {
            return;
        }
        // Clear just the record directory, so a changed LOD, re-used
        // record, or a wearer going out of range can never hit old data.
        encoder.clear_buffer(&frame.output, 0, Some(scene.record_slots as u64 * 16));
        let bind = |layout, start: u32, buffers: [&wgpu::Buffer; 4]| {
            let entries = [0u32, 1, 2, 3].map(|i| wgpu::BindGroupEntry {
                binding: start + i,
                resource: buffers[i as usize].as_entire_binding(),
            });
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("hair pose"),
                layout,
                entries: &entries,
            })
        };
        let inputs = bind(&self.inputs, 50, [&scene.vertices, &scene.skin, &frame.jobs, &frame.output]);
        let records = bind(
            &self.records,
            0,
            [&scene.records, &scene.palettes, &scene.skin_binds, &scene.prev_palettes],
        );
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("hair pose"),
            timestamp_writes: None,
        });
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &inputs, &[]);
        pass.set_bind_group(1, &records, &[]);
        pass.dispatch_workgroups(frame.groups, 1, 1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn two_wearers_of_one_mesh_get_distinct_output_ranges() {
        let mut faces = [(9.0, 22, 451, 17), (1.0, 41, 451, 17), (0.0, 8, 40, 0), (1.0, 41, 451, 17)];
        let mut work = Vec::new();
        assert_eq!(plan(&mut faces, 44, &mut work), 34);
        assert_eq!(work, [[2, 44, 34, 0], [41, 451, 17, 0], [22, 451, 17, 17]]);
        assert_eq!(plan(&mut [], 44, &mut work), 0);
        assert_eq!(work, [[0, 44, 0, 0]]);
    }

    #[test]
    fn a_face_that_does_not_fit_stays_entirely_inline() {
        let mut faces = [(1.0, 1, 70, MAX_VERTICES - 3), (2.0, 2, 90, 4), (3.0, 3, 150, 3)];
        let mut work = Vec::new();
        assert_eq!(plan(&mut faces, 4, &mut work), MAX_VERTICES);
        assert_eq!(work.len(), 3);
        assert_eq!(work[2], [3, 150, 3, MAX_VERTICES - 3]);
    }

    #[test]
    fn sparse_or_replaced_ray_geometry_is_not_prepared() {
        let mesh = crate::MeshAlloc {
            vertex_offset: 20,
            index_offset: 90,
            vertex_count: 200,
            index_count: 540,
        };
        assert!(reusable(&mesh, 20, 90, 540));
        assert!(!reusable(&mesh, 20, 90, 201));
        assert!(!reusable(&mesh, 21, 90, 540));
        assert!(!reusable(&mesh, 20, 91, 540));
    }

    #[test]
    fn raster_and_ray_tracing_unpack_the_same_neck_and_shoulder_contacts() {
        fn contact(shader: &str) -> String {
            shader
                .split_once("fn hair_collar_read")
                .unwrap()
                .1
                .split_once("fn hair_live_push")
                .unwrap()
                .0
                .replace("rt_soft_ramp(", "soft_ramp(")
                .replace("\r\n", "\n")
        }
        let raster = include_str!("shaders/object.wgsl");
        let traced = include_str!("shaders/rt_common.wgsl");
        assert_eq!(contact(raster), contact(traced));
        for source in [raster, traced] {
            assert!(source.contains("select(body_map_1 + 31u, live_slot + 191u, live_slot != 0u)"));
            assert!(source.contains("bm = mix(bm, collar.xyz * clamp(1.0 - spent, 0.0, 1.0), collar.w)"));
        }
    }

    #[test]
    fn only_nearby_active_hair_uses_the_cache() {
        let mut rec = DrawRecord {
            flags: [flags::ANCHORED | flags::SKINNED, PALETTE_STRIDE, 0, 0],
            hair: [1, 0, 0, 0],
            ..Default::default()
        };
        let mut palettes = vec![[[0.0; 4]; 4]; 2 * PALETTE_STRIDE as usize];
        let header = (PALETTE_STRIDE + AVATAR_HAIR_PHYSICS) as usize;
        palettes[header][3][1] = 360.0; // saved joint pose only
        assert_eq!(distance(&rec, &palettes, Vec3::ZERO), None);
        palettes[header][3][3] = AVATAR_HAIR_MARK;
        assert_eq!(distance(&rec, &palettes, Vec3::X), Some(1.0));
        assert_eq!(distance(&rec, &palettes, Vec3::Y * (RANGE + 1.0)), None);
        rec.flags = [flags::ANCHORED, PALETTE_STRIDE + 219, 0, 0];
        rec.hair = [2, 0, 0, 0];
        assert_eq!(distance(&rec, &palettes, Vec3::X), Some(1.0));
        rec.hair[3] = 2;
        assert_eq!(distance(&rec, &palettes, Vec3::X), None);
        rec.hair = [0; 4];
        assert_eq!(distance(&rec, &palettes, Vec3::X), None);
        rec.hair[0] = 2;
        rec.flags[1] = u32::MAX;
        assert_eq!(distance(&rec, &palettes, Vec3::X), None);
    }
}

//! The shards a gift breaks off what a resident wears: the grand form of its
//! flakes (`flakes`), for a card with mesh shaders. An Aurora addition, drawn
//! on this viewer only.
//!
//! No vertex of it is ever stored. A task shader goes over the resident's own
//! triangles as they stand in this frame (shaders/shards.wgsl) and says how
//! many shards break off each; mesh shaders cut every one into a solid
//! crystal on the card, and draw behind some of them a ribbon of light: the
//! same shard's places over the last third of a second, worked out afresh.
//! They burst off, whirl around the resident and snap home.
//!
//! wgpu's mesh shaders are experimental: `AURORA_MESH_SHADERS=0` opens the
//! device without them, and the flakes are drawn instead, as on a card that
//! has none.

use crate::flakes::{FACES, Face, Flakes, Inputs, Params};
use bytemuck::{Pod, Zeroable};
use glam::{Mat4, Vec3};

pub(crate) const FEATURE: wgpu::Features = wgpu::Features::EXPERIMENTAL_MESH_SHADER;

/// What the device is opened with, of what the card has.
pub(crate) fn feature(card: wgpu::Features) -> wgpu::Features {
    let refused = std::env::var("AURORA_MESH_SHADERS").is_ok_and(|v| v.trim() == "0");
    if refused { wgpu::Features::empty() } else { card & FEATURE }
}

/// Shards a square metre of surface: what is worn is several surfaces deep.
const DENSITY: f32 = 4_200.0;

/// Triangles a task group goes over (`TRIANGLES` in shards.wgsl).
const TRIANGLES: u32 = 32;

/// What the shader draws a group at most (`Drawn` in shards.wgsl).
const VERTICES: u32 = 160;
const PRIMITIVES: u32 = 192;

fn source() -> String {
    // (the scene's own groups stay where they are in the pass)
    format!(
        "enable wgpu_mesh_shader;\n{}\n{}",
        include_str!("shaders/flakes_pose.wgsl"),
        include_str!("shaders/shards.wgsl")
    )
    .replace("@group(0)", "@group(3)")
}

/// The view they are drawn in (`Eye` in shards.wgsl).
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub(crate) struct Eye {
    pub view_proj: [[f32; 4]; 4],
    pub place: [f32; 4],
    pub middle: [f32; 4],
    pub zenith: [f32; 4],
    pub horizon: [f32; 4],
    pub sun: [f32; 4],
    pub sun_way: [f32; 4],
}

/// The scene pass they are drawn in.
#[derive(Clone, Copy, PartialEq)]
pub(crate) struct Target {
    pub color: wgpu::TextureFormat,
    pub depth: wgpu::TextureFormat,
    pub samples: u32,
}

pub(crate) struct ShardsPass {
    crystals: wgpu::RenderPipeline,
    ribbons: wgpu::RenderPipeline,
    target: Target,
    layout: wgpu::BindGroupLayout,
    params: wgpu::Buffer,
    eye: wgpu::Buffer,
    faces: wgpu::Buffer,
    /// This frame's: its buffers, and its task groups.
    draw: Option<(wgpu::BindGroup, [u32; 2])>,
}

impl ShardsPass {
    /// Whether the device can draw them.
    pub fn supported(device: &wgpu::Device) -> bool {
        let l = device.limits();
        device.features().contains(FEATURE)
            && l.max_mesh_output_vertices >= VERTICES
            && l.max_mesh_output_primitives >= PRIMITIVES
            && l.max_mesh_invocations_per_workgroup >= 32
            && l.max_task_invocations_per_workgroup >= TRIANGLES
            && l.max_task_payload_size >= 1040
            && l.max_storage_buffers_per_shader_stage >= 7
    }

    /// `blend`: the scene's, light over what it covers.
    pub fn new(device: &wgpu::Device, target: Target, blend: wgpu::BlendState) -> ShardsPass {
        let started = std::time::Instant::now();
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("shards"),
            source: wgpu::ShaderSource::Wgsl(source().into()),
        });
        let mesh = wgpu::ShaderStages::TASK | wgpu::ShaderStages::MESH;
        let entries: [wgpu::BindGroupLayoutEntry; 9] = std::array::from_fn(|i| {
            let uniform = i == 0 || i == 8;
            wgpu::BindGroupLayoutEntry {
                binding: i as u32,
                visibility: if uniform { mesh | wgpu::ShaderStages::FRAGMENT } else { mesh },
                ty: wgpu::BindingType::Buffer {
                    ty: if uniform {
                        wgpu::BufferBindingType::Uniform
                    } else {
                        wgpu::BufferBindingType::Storage { read_only: true }
                    },
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }
        });
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("shards"),
            entries: &entries,
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("shards"),
            bind_group_layouts: &[None, None, None, Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = |label, mesh, fragment, ribbons: bool| {
            let constants = [("RIBBONS", f64::from(u8::from(ribbons)))];
            let options = wgpu::PipelineCompilationOptions {
                constants: &constants,
                // (what a group draws is written whole before it is counted)
                zero_initialize_workgroup_memory: true,
            };
            device.create_mesh_pipeline(&wgpu::MeshPipelineDescriptor {
                label: Some(label),
                layout: Some(&pipeline_layout),
                task: Some(wgpu::TaskState {
                    module: &module,
                    entry_point: Some("ts_shards"),
                    compilation_options: options.clone(),
                }),
                mesh: wgpu::MeshState {
                    module: &module,
                    entry_point: Some(mesh),
                    compilation_options: options.clone(),
                },
                primitive: wgpu::PrimitiveState {
                    cull_mode: (!ribbons).then_some(wgpu::Face::Back),
                    ..Default::default()
                },
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: target.depth,
                    // (the pass reads the depth only, as for the debris)
                    depth_write_enabled: Some(false),
                    depth_compare: Some(wgpu::CompareFunction::Greater),
                    stencil: Default::default(),
                    bias: Default::default(),
                }),
                multisample: wgpu::MultisampleState {
                    count: target.samples,
                    ..Default::default()
                },
                fragment: Some(wgpu::FragmentState {
                    module: &module,
                    entry_point: Some(fragment),
                    compilation_options: options,
                    targets: &[Some(wgpu::ColorTargetState {
                        format: target.color,
                        blend: Some(blend),
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                multiview: None,
                cache: None,
            })
        };
        let buffer = |label, size: usize, usage| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size: size as u64,
                usage: usage | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            })
        };
        let pass = ShardsPass {
            crystals: pipeline("shards", "ms_crystals", "fs_crystals", false),
            ribbons: pipeline("shard ribbons", "ms_ribbons", "fs_ribbons", true),
            target,
            layout,
            params: buffer("shards params", std::mem::size_of::<Params>(), wgpu::BufferUsages::UNIFORM),
            eye: buffer("shards eye", std::mem::size_of::<Eye>(), wgpu::BufferUsages::UNIFORM),
            faces: buffer("shards faces", FACES * std::mem::size_of::<Face>(), wgpu::BufferUsages::STORAGE),
            draw: None,
        };
        log::info!("gift shards: mesh shaders ready in {} ms", started.elapsed().as_millis());
        pass
    }

    pub fn fits(&self, target: Target) -> bool {
        self.target == target
    }

    /// Ready this frame's shards of `look`; nothing is drawn without.
    pub fn prepare(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, look: &Flakes, eye: &Eye, scene: &Inputs) {
        self.draw = None;
        let limits = device.limits();
        if look.time < 0.0 || look.faces.is_empty() || !scene.readable(&limits) {
            return;
        }
        let faces = &look.faces[..look.faces.len().min(FACES)];
        let triangles = look.faces.get(FACES).map_or(look.triangles, |f| f.start);
        let groups = triangles.div_ceil(TRIANGLES);
        let row = limits.max_task_workgroups_per_dimension.min(groups).max(1);
        let rows = groups.div_ceil(row);
        if row.saturating_mul(rows) > limits.max_task_workgroup_total_count {
            return;
        }
        let [first, second] = look.colours.map(|[r, g, b]| [r, g, b, 0.0]);
        let params = Params {
            from: look.from.extend(look.time).to_array(),
            first,
            second,
            look: [DENSITY, look.apart, 0.0, 0.0],
            counts: [faces.len() as u32, triangles, row, 0],
        };
        queue.write_buffer(&self.params, 0, bytemuck::bytes_of(&params));
        queue.write_buffer(&self.eye, 0, bytemuck::bytes_of(eye));
        queue.write_buffer(&self.faces, 0, bytemuck::cast_slice(faces));
        let entries: Vec<_> = [&self.params, &self.faces]
            .into_iter()
            .chain(scene.all())
            .chain([&self.eye])
            .enumerate()
            .map(|(i, buffer)| wgpu::BindGroupEntry {
                binding: i as u32,
                resource: buffer.as_entire_binding(),
            })
            .collect();
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("shards"),
            layout: &self.layout,
            entries: &entries,
        });
        self.draw = Some((group, [row, rows]));
    }

    pub fn draw(&self, pass: &mut wgpu::RenderPass<'_>) {
        let Some((group, [row, rows])) = &self.draw else {
            return;
        };
        for pipeline in [&self.ribbons, &self.crystals] {
            pass.set_pipeline(pipeline);
            pass.set_bind_group(3, group, &[]);
            pass.draw_mesh_tasks(*row, *rows, 1);
        }
    }
}

impl Eye {
    pub fn new(view_proj: Mat4, place: Vec3, pixel: f32, middle: Vec3, sky: [Vec3; 2], sun: [Vec3; 2], up: f32) -> Eye {
        let four = |v: Vec3, w: f32| v.extend(w).to_array();
        Eye {
            view_proj: view_proj.to_cols_array_2d(),
            place: four(place, pixel),
            middle: four(middle, 0.0),
            zenith: four(sky[0], 0.0),
            horizon: four(sky[1], 0.0),
            sun: four(sun[0], 0.0),
            sun_way: four(sun[1], up),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_mesh_shaders_compile_and_agree_with_the_limits_asked_for() {
        let src = source();
        let module = naga::front::wgsl::parse_str(&src).unwrap_or_else(|e| panic!("{}", e.emit_to_string(&src)));
        let mut v = naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::all());
        if let Err(e) = v.validate(&module) {
            panic!("{}", e.emit_to_string(&src));
        }
        let span = |name: &str| {
            module.types.iter().find_map(|(_, t)| match &t.inner {
                naga::TypeInner::Struct { span, .. } if t.name.as_deref() == Some(name) => Some(*span as usize),
                _ => None,
            })
        };
        assert_eq!(span("Eye"), Some(std::mem::size_of::<Eye>()));
        assert_eq!(span("Params"), Some(std::mem::size_of::<Params>()));
        assert!(span("Payload").is_some_and(|bytes| bytes <= 1040));
        assert!(src.contains(&format!("array<Corner, {VERTICES}>")) && src.contains(&format!("array<Side, {PRIMITIVES}>")));
        assert!(src.contains(&format!("const TRIANGLES: u32 = {TRIANGLES}u;")));
    }
}

//! What a gift does as it reaches a resident: a light spreads over them from
//! where it touched, and what they wear lifts off as thousands of small
//! flakes that flutter, glow in the gift's colours and settle back, while a
//! soft wave in the air bends the view around them ([`Flakes::ripple`], drawn
//! by the final pass, under the interface). An Aurora addition, drawn on this viewer only; nothing of it is sent.
//!
//! The flakes have no life of their own: each frame a compute pass
//! (shaders/flakes_place.wgsl) places them on the resident's triangles as
//! they stand in that frame, joints included, so they follow whatever the
//! resident does. A triangle gets flakes by its area, chosen by its own
//! numbers. They are written into an instance buffer drawn with the debris
//! (shaders/flakes.wgsl), whose count the card writes itself. No mesh
//! shaders: every card that runs the viewer can do this, the Macs' too.

use crate::compute_modules::ComputeModules;
use crate::pipeline_cache::CachedPipelines;
use bytemuck::{Pod, Zeroable};
use glam::{Mat4, Vec3};

/// How long it lasts (s): the light's way over a tall resident, then the
/// slowest shard's flight (shards.wgsl `motion`; the flakes end sooner).
pub const LASTS: f32 = 4.4;

/// A flake's bytes: four vec4.
pub const STRIDE: u64 = 64;

/// The module that places them.
const PLACE: &str = concat!(
    include_str!("shaders/flakes_pose.wgsl"),
    "\n",
    include_str!("shaders/flakes_place.wgsl")
);

/// The most drawn at once.
const MOST: u32 = 120_000;

/// Flakes a square metre of surface: what is worn over a body is several
/// surfaces deep.
const DENSITY: f32 = 14_000.0;

/// One face of the resident: its record, its place in the arena, and where
/// its triangles start among all (`Face` in flakes_place.wgsl).
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
pub struct Face {
    pub record: u32,
    pub base_vertex: u32,
    pub first_index: u32,
    pub start: u32,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Flakes {
    /// The resident's slot in the scene's objects.
    pub avatar: u32,
    /// Where the light touched them, in the world.
    pub from: Vec3,
    /// The middle of the resident, around which the shards turn.
    pub middle: Vec3,
    /// Seconds since; negative while the light is on its way.
    pub time: f32,
    /// How far the eye is from them (m).
    pub apart: f32,
    /// The light's two colours (linear).
    pub colours: [[f32; 3]; 2],
    /// Drawn as shards by the card's mesh shaders (shards.rs): set by the
    /// renderer's host, where the card has them.
    pub shards: bool,
    /// What they wear, body included, and its triangles: filled as the frame
    /// is handed over (main_thread.rs).
    pub faces: Vec<Face>,
    pub triangles: u32,
}

/// The wave in the air that leaves with the light: how long (s) and how far
/// (m) it goes, its width and how much it bends the view at its strongest
/// (m, where the resident stands).
const WAVE_LASTS: f32 = 1.7;
const WAVE_FAR: f32 = 2.3;
const WAVE_WIDE: f32 = 0.34;
const WAVE_BEND: f32 = 0.075;
/// When the shards' second one leaves (s).
const WAVE_AGAIN: f32 = 2.95;
/// The most it bends, from right beside them (heights of the image).
const WAVE_MOST: f32 = 0.03;

impl Flakes {
    /// The wave as the final pass takes it (post.wgsl `PostParams::ripple`),
    /// on an image `aspect` times as wide as high; zeros: none.
    pub(crate) fn ripple(&self, view_proj: Mat4, aspect: f32) -> [[f32; 4]; 2] {
        let none = [[0.0; 4]; 2];
        // (a second one, as the last shards are home)
        let since = if self.shards && self.time >= WAVE_AGAIN {
            self.time - WAVE_AGAIN
        } else {
            self.time
        };
        let t = since / WAVE_LASTS;
        let clip = view_proj * self.from.extend(1.0);
        if !(0.0..1.0).contains(&t) || !(clip.w > 0.2) {
            return none;
        }
        // (heights of the image a metre covers there)
        let metre = view_proj.row(1).truncate().length() * 0.5 / clip.w;
        // fast at first, then slower and fainter to nothing
        let far = WAVE_FAR * (1.0 - (1.0 - t).powi(2));
        let left = (t / 0.2).min(1.0) * (1.0 - t).powf(1.5);
        let look = [
            [
                0.5 + 0.5 * clip.x / clip.w,
                0.5 - 0.5 * clip.y / clip.w,
                far * metre,
                WAVE_WIDE * (0.6 + 0.8 * t) * metre,
            ],
            [(WAVE_BEND * metre).min(WAVE_MOST) * left, aspect, self.time, left],
        ];
        if look.as_flattened().iter().all(|v| v.is_finite()) {
            look
        } else {
            none
        }
    }

    /// Take the faces of the resident, each with its record.
    pub(crate) fn gather(&mut self, faces: impl Iterator<Item = (u32, crate::gpu_cull::CullFace)>) {
        self.faces.clear();
        self.triangles = 0;
        for (record, face) in faces {
            let triangles = face.index_count / 3;
            if triangles == 0 {
                continue;
            }
            self.faces.push(Face {
                record,
                base_vertex: face.base_vertex as u32,
                first_index: face.first_index,
                start: self.triangles,
            });
            self.triangles += triangles;
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub(crate) struct Params {
    pub from: [f32; 4],
    pub first: [f32; 4],
    pub second: [f32; 4],
    pub look: [f32; 4],
    pub counts: [u32; 4],
}

/// The scene's buffers the flakes are placed from.
#[derive(Clone, Copy)]
pub(crate) struct Inputs<'a> {
    pub records: &'a wgpu::Buffer,
    pub palettes: &'a wgpu::Buffer,
    pub skin_binds: &'a wgpu::Buffer,
    pub vertices: &'a wgpu::Buffer,
    pub skin: &'a wgpu::Buffer,
    pub indices: &'a wgpu::Buffer,
}

impl<'a> Inputs<'a> {
    /// In the order of flakes_pose.wgsl's bindings, from 2.
    pub fn all(&self) -> [&'a wgpu::Buffer; 6] {
        [self.records, self.palettes, self.skin_binds, self.vertices, self.skin, self.indices]
    }

    /// Whether a shader of this device can read them whole.
    pub fn readable(&self, limits: &wgpu::Limits) -> bool {
        self.all()
            .iter()
            .all(|b| b.usage().contains(wgpu::BufferUsages::STORAGE) && b.size() <= limits.max_storage_buffer_binding_size)
    }
}

/// Whether a device can place the flakes: one with fewer storage buffers a
/// stage goes without.
pub(crate) fn supported(device: &wgpu::Device) -> bool {
    device.limits().max_storage_buffers_per_shader_stage >= 9
}

pub(crate) struct FlakesPass {
    place: wgpu::ComputePipeline,
    count: wgpu::ComputePipeline,
    layout: wgpu::BindGroupLayout,
    params: wgpu::Buffer,
    faces: wgpu::Buffer,
    flakes: wgpu::Buffer,
    args: wgpu::Buffer,
}

/// The most faces of one resident taken.
pub(crate) const FACES: usize = 4096;

impl FlakesPass {
    pub fn new(device: &wgpu::Device) -> FlakesPass {
        let module = device.create_compute_module(wgpu::ShaderModuleDescriptor {
            label: Some("flakes"),
            source: wgpu::ShaderSource::Wgsl(PLACE.into()),
        });
        let entries: [wgpu::BindGroupLayoutEntry; 10] = std::array::from_fn(|i| wgpu::BindGroupLayoutEntry {
            binding: i as u32,
            visibility: wgpu::ShaderStages::COMPUTE,
            ty: wgpu::BindingType::Buffer {
                ty: if i == 0 {
                    wgpu::BufferBindingType::Uniform
                } else {
                    wgpu::BufferBindingType::Storage { read_only: i < 8 }
                },
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        });
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("flakes"),
            entries: &entries,
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("flakes"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = |entry| {
            device.create_compute_pipeline_cached(&wgpu::ComputePipelineDescriptor {
                label: Some("flakes"),
                layout: Some(&pipeline_layout),
                module: &module,
                entry_point: Some(entry),
                compilation_options: Default::default(),
                cache: None,
            })
        };
        let buffer = |label, size, usage| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size,
                usage,
                mapped_at_creation: false,
            })
        };
        use wgpu::BufferUsages as U;
        FlakesPass {
            place: pipeline("cs_place"),
            count: pipeline("cs_count"),
            params: buffer("flakes params", std::mem::size_of::<Params>() as u64, U::UNIFORM | U::COPY_DST),
            faces: buffer(
                "flakes faces",
                (FACES * std::mem::size_of::<Face>()) as u64,
                U::STORAGE | U::COPY_DST,
            ),
            flakes: buffer("flakes", u64::from(MOST) * STRIDE, U::STORAGE | U::VERTEX),
            args: buffer("flakes args", 20, U::STORAGE | U::INDIRECT | U::COPY_DST),
            layout,
        }
    }

    /// Place this frame's flakes; false when the scene cannot be read so.
    pub fn encode(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        look: &Flakes,
        scene: &Inputs,
    ) -> bool {
        let limits = device.limits();
        let read = scene.all();
        if look.time < 0.0 || look.faces.is_empty() || !scene.readable(&limits) {
            return false;
        }
        let faces = &look.faces[..look.faces.len().min(FACES)];
        // (the triangles of the faces left out)
        let triangles = look.faces.get(FACES).map_or(look.triangles, |f| f.start);
        let groups = triangles.div_ceil(64);
        let row = limits.max_compute_workgroups_per_dimension.min(groups);
        let [first, second] = look.colours.map(|[r, g, b]| [r, g, b, 0.0]);
        let params = Params {
            from: look.from.extend(look.time).to_array(),
            first,
            second,
            look: [DENSITY, look.apart, 0.0, 0.0],
            counts: [faces.len() as u32, triangles, row * 64, MOST],
        };
        queue.write_buffer(&self.params, 0, bytemuck::bytes_of(&params));
        queue.write_buffer(&self.faces, 0, bytemuck::cast_slice(faces));
        encoder.clear_buffer(&self.args, 0, None);
        let buffers = [&self.params, &self.faces]
            .into_iter()
            .chain(read)
            .chain([&self.flakes, &self.args]);
        let entries: Vec<_> = buffers
            .enumerate()
            .map(|(i, buffer)| wgpu::BindGroupEntry {
                binding: i as u32,
                resource: buffer.as_entire_binding(),
            })
            .collect();
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("flakes"),
            layout: &self.layout,
            entries: &entries,
        });
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("flakes"),
            timestamp_writes: None,
        });
        pass.set_bind_group(0, &group, &[]);
        pass.set_pipeline(&self.place);
        pass.dispatch_workgroups(row, groups.div_ceil(row), 1);
        pass.set_pipeline(&self.count);
        pass.dispatch_workgroups(1, 1, 1);
        true
    }

    /// The flakes and how many, for `vs_flake`.
    pub fn draw(&self, pass: &mut wgpu::RenderPass<'_>) {
        pass.set_vertex_buffer(0, self.flakes.slice(..));
        pass.draw_indirect(&self.args, 0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gpu_cull::CullFace;

    fn face(index_count: u32, first_index: u32) -> CullFace {
        CullFace {
            index_count,
            first_index,
            base_vertex: 7,
            ..CullFace::NONE
        }
    }

    #[test]
    fn the_triangles_of_the_faces_follow_one_another() {
        let mut flakes = Flakes::default();
        flakes.gather([(4, face(30, 100)), (5, face(0, 0)), (9, face(12, 400))].into_iter());
        assert_eq!(flakes.triangles, 14);
        let starts: Vec<_> = flakes.faces.iter().map(|f| (f.record, f.first_index, f.start)).collect();
        assert_eq!(starts, [(4, 100, 0), (9, 400, 10)]);
        // taken afresh each frame
        flakes.gather(std::iter::once((2, face(3, 0))));
        assert_eq!((flakes.faces.len(), flakes.triangles), (1, 1));
    }

    #[test]
    fn the_wave_leaves_from_where_the_light_touched_and_dies_out() {
        let proj = Mat4::perspective_infinite_reverse_rh(1.0, 1.6, 0.1);
        let view_proj = proj * Mat4::look_at_rh(Vec3::new(-5.0, 0.0, 1.0), Vec3::new(0.0, 0.0, 1.0), Vec3::Z);
        let at = |from, time| {
            Flakes {
                from,
                time,
                ..Default::default()
            }
            .ripple(view_proj, 1.6)
        };
        let middle = Vec3::new(0.0, 0.0, 1.0);
        let [early, late] = [0.3, 1.2].map(|time| at(middle, time));
        assert!((early[0][0] - 0.5).abs() < 1e-4 && (early[0][1] - 0.5).abs() < 1e-4);
        assert!(late[0][2] > early[0][2] && late[1][0] < early[1][0] && late[1][0] > 0.0);
        // over, not left yet, or behind the eye: none
        for none in [at(middle, WAVE_LASTS), at(middle, -0.1), at(Vec3::new(-9.0, 0.0, 1.0), 0.3)] {
            assert_eq!(none, [[0.0; 4]; 2]);
        }
        // up close it bends no more than so much
        assert!(at(Vec3::new(-4.6, 0.0, 1.0), 0.14)[1][0] <= WAVE_MOST);
    }

    #[test]
    fn the_shaders_compile() {
        let scene = format!(
            "{}\n{}\n{}\n{}\n{}",
            crate::common_shader(),
            crate::object_wgsl(),
            crate::env_wgsl(),
            include_str!("shaders/debris.wgsl"),
            include_str!("shaders/flakes.wgsl")
        );
        for src in [PLACE.to_string(), scene] {
            let module = naga::front::wgsl::parse_str(&src).unwrap_or_else(|e| panic!("{}", e.emit_to_string(&src)));
            let mut v = naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::all());
            if let Err(e) = v.validate(&module) {
                panic!("{}", e.emit_to_string(&src));
            }
        }
    }
}

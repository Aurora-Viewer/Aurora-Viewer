//! Light objects on the far terrain (Aurora's own, off by default): what
//! stands on the regions seen before, as one small mesh a region.
//!
//! The viewer (far_terrain/objects.rs there) makes the meshes in the
//! background from what it drew of a region while it was loaded. Here each
//! is kept in its own buffers and drawn with one call, the biggest objects
//! first, so that a shorter draw leaves out what is too small to see
//! (far_terrain.wgsl, the models). An object of a loaded region shows only
//! where the scene's own objects end.

use crate::far_terrain::buffer;
use bytemuck::{Pod, Zeroable};
use glam::{Vec3, Vec4};
use std::collections::HashMap;
use std::sync::Arc;

/// Where an object's vertices may be, from its region's corner (m).
pub const LOWEST: f32 = -64.0;
pub const SPAN: f32 = 384.0;
/// Regions drawn at most.
pub const MAX_MODELS: usize = 128;
/// Regions sent to the GPU in one frame at most.
const UPLOADS: usize = 2;
/// Frames a region no longer drawn keeps its buffers.
const KEPT_FRAMES: u64 = 240;
/// Their video memory at most (bytes).
const MEMORY: u64 = 160 << 20;
/// An object smaller on screen than that (pixels across) is left out.
pub const PIXELS: f32 = 4.0;

#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Pod, Zeroable)]
pub struct ModelVertex {
    /// From `LOWEST` (0) to `LOWEST + SPAN` (65535).
    pub xy: [u16; 2],
    pub z: f32,
    /// Its object, in `FarModel::objects`.
    pub object: u32,
    /// sRGB; alpha is how much of the surface is there.
    pub color: [u8; 4],
}

impl ModelVertex {
    pub fn new(p: Vec3, object: u32, color: [u8; 4]) -> ModelVertex {
        let unit = |v: f32| ((v - LOWEST) / SPAN * 65535.0).round().clamp(0.0, 65535.0) as u16;
        ModelVertex {
            xy: [unit(p.x), unit(p.y)],
            z: p.z,
            object,
            color,
        }
    }

    /// Where it is, from its region's corner (m).
    fn place(&self) -> Vec3 {
        let [x, y] = self.xy.map(|v| f32::from(v) / 65535.0 * SPAN + LOWEST);
        Vec3::new(x, y, self.z)
    }
}

/// One region's objects. Built off the frame.
pub struct FarModel {
    /// Never given twice: what the GPU's copy is known by.
    pub id: u64,
    /// Each object's centre from the region's corner, and radius (m), the
    /// biggest first.
    pub objects: Vec<[f32; 4]>,
    /// Where each object's indices end.
    pub ends: Vec<u32>,
    pub vertices: Vec<ModelVertex>,
    pub indices: Vec<u32>,
    /// The box around them all, from the region's corner.
    pub min: Vec3,
    pub max: Vec3,
}

impl FarModel {
    /// None when there is nothing to draw, or it does not hold together.
    pub fn new(id: u64, objects: Vec<[f32; 4]>, ends: Vec<u32>, vertices: Vec<ModelVertex>, indices: Vec<u32>) -> Option<FarModel> {
        let sound = objects.len() == ends.len()
            && ends.is_sorted()
            && ends.last().copied() == Some(indices.len() as u32)
            && objects.is_sorted_by(|a, b| a[3] >= b[3])
            && objects.iter().flatten().all(|v| v.is_finite())
            && indices.len().is_multiple_of(3)
            && indices.iter().all(|i| (*i as usize) < vertices.len())
            && vertices.iter().all(|v| (v.object as usize) < objects.len() && v.z.is_finite());
        if !sound || indices.is_empty() {
            return None;
        }
        let (mut min, mut max) = (Vec3::MAX, Vec3::MIN);
        for o in &objects {
            let (c, r) = (Vec3::new(o[0], o[1], o[2]), Vec3::splat(o[3]));
            min = min.min(c - r);
            max = max.max(c + r);
        }
        Some(FarModel {
            id,
            objects,
            ends,
            vertices,
            indices,
            min,
            max,
        })
    }

    fn bytes(&self) -> u64 {
        (self.vertices.len() * size_of::<ModelVertex>() + self.indices.len() * 4 + self.objects.len() * 16) as u64
    }

    /// Whether a triangle of the object `k` is within `near` (m) of `p`
    /// (from the region's corner).
    fn touches(&self, k: usize, p: Vec3, near: f32) -> bool {
        let start = k.checked_sub(1).map_or(0, |before| self.ends[before] as usize);
        let triangles = self.indices[start..self.ends[k] as usize].as_chunks::<3>().0;
        triangles
            .iter()
            .any(|t| from_triangle(p, t.map(|i| self.vertices[i as usize].place())) <= near)
    }

    /// How many indices to draw: those of the objects at least `radius` (m).
    fn until(&self, radius: f32) -> u32 {
        match self.objects.partition_point(|o| o[3] >= radius) {
            0 => 0,
            n => self.ends[n - 1],
        }
    }
}

/// A region's objects where a frame draws them.
#[derive(Clone)]
pub struct FarModelDraw {
    pub model: Arc<FarModel>,
    /// The region's corner (region m).
    pub origin: [f32; 2],
    /// It is loaded: the scene draws its objects up to the draw distance.
    pub loaded: bool,
}

impl FarModelDraw {
    fn corner(&self) -> Vec3 {
        Vec3::new(self.origin[0], self.origin[1], 0.0)
    }

    /// Whether `p`, read from the depth, is on one of its objects that is
    /// drawn: on its surface, not only in the sphere around it. A landscape
    /// in one piece is hundreds of metres across, and its sphere holds the
    /// camera and all that is near it: nothing there could be pointed at,
    /// and the photo mode focused at infinity (#7170).
    pub(crate) fn covers(&self, eye: Vec3, p: Vec3, draw_distance: f32) -> bool {
        let (at, eye) = (p - self.corner(), eye - self.corner());
        // (an object drawn farther than it is, `PUSH`, is read past it)
        let near = NEAR + eye.distance(at) * PUSH;
        if at.cmplt(self.model.min - near).any() || at.cmpgt(self.model.max + near).any() {
            return false;
        }
        self.model.objects.iter().enumerate().any(|(k, o)| {
            let c = Vec3::new(o[0], o[1], o[2]);
            let shown = !self.loaded || eye.distance(c) - o[3] > draw_distance;
            shown && at.distance(c) <= o[3] + near && self.model.touches(k, at, near)
        })
    }
}

/// How far `p` is from a triangle (from its sides when it has no area).
fn from_triangle(p: Vec3, [a, b, c]: [Vec3; 3]) -> f32 {
    let normal = (b - a).cross(c - a);
    let inside = |from: Vec3, to: Vec3| (to - from).cross(p - from).dot(normal) >= 0.0;
    if let Some(n) = normal.try_normalize()
        && inside(a, b)
        && inside(b, c)
        && inside(c, a)
    {
        return (p - a).dot(n).abs();
    }
    let side = |from: Vec3, to: Vec3| {
        let along = to - from;
        let share = (p - from).dot(along) / along.length_squared().max(1e-12);
        p.distance(from + along * share.clamp(0.0, 1.0))
    };
    side(a, b).min(side(b, c)).min(side(c, a))
}

/// How near its surface a point read from the depth is a light object's (m).
const NEAR: f32 = 0.5;

/// How much farther a light object is drawn where the scene's own may be
/// too: 1 m at 250 m, enough that the real one wins the depth test.
const PUSH: f32 = 0.004;

/// What the shader reads of a region drawn.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Place {
    origin: [f32; 2],
    /// Objects nearer than that are the scene's (m; negative: none are).
    hidden: f32,
    /// How much farther its objects are drawn than they are (part of the
    /// distance): behind the scene's own where both are.
    push: f32,
}

struct Kept {
    vertices: wgpu::Buffer,
    indices: wgpu::Buffer,
    group: wgpu::BindGroup,
    bytes: u64,
    used: u64,
}

pub(crate) struct FarObjects {
    layout: wgpu::BindGroupLayout,
    places: wgpu::Buffer,
    kept: HashMap<u64, Kept>,
    bytes: u64,
    frame: u64,
    /// Regions to draw: their model, and how many of its indices.
    draws: Vec<(u64, u32)>,
    refused: Option<std::time::Instant>,
}

/// The frame's camera.
pub(crate) struct Camera {
    pub eye: Vec3,
    pub planes: [Vec4; 6],
    pub pixels_per_radian: f32,
    /// The smallest object drawn (pixels across).
    pub smallest: f32,
    /// Planet curvature's 1 / 2R.
    pub curvature: f32,
}

/// Where the vertices' values are for the shader.
pub(crate) const ATTRIBUTES: [wgpu::VertexAttribute; 4] = wgpu::vertex_attr_array![
    0 => Unorm16x2, 1 => Float32, 2 => Uint32, 3 => Unorm8x4
];

/// How many of a region's indices are worth drawing: none out of view, and
/// only what is big enough to see.
fn wanted(draw: &FarModelDraw, camera: &Camera) -> u32 {
    let model = &draw.model;
    let (lo, hi) = (model.min + draw.corner(), model.max + draw.corner());
    let outside = (lo - camera.eye).max(camera.eye - hi).max(Vec3::ZERO);
    let farthest = (lo - camera.eye).abs().max((hi - camera.eye).abs()).truncate().length();
    // (a curved planet lowers it)
    let lo = lo - Vec3::Z * (farthest * farthest * camera.curvature);
    let (center, half) = ((lo + hi) * 0.5, (hi - lo) * 0.5);
    // (the far plane is at infinity)
    for p in &camera.planes[..5] {
        let n = p.truncate();
        if n.dot(center) + p.w + n.abs().dot(half) < 0.0 {
            return 0;
        }
    }
    model.until(camera.smallest * 0.5 * outside.length() / camera.pixels_per_radian.max(1.0))
}

impl FarObjects {
    pub fn new(device: &wgpu::Device) -> FarObjects {
        use wgpu::ShaderStages as S;
        let storage = |binding| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: S::VERTEX,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Storage { read_only: true },
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        };
        FarObjects {
            layout: device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("far objects"),
                entries: &[
                    wgpu::BindGroupLayoutEntry {
                        binding: 3,
                        visibility: S::VERTEX_FRAGMENT,
                        ty: wgpu::BindingType::Buffer {
                            ty: wgpu::BufferBindingType::Uniform,
                            has_dynamic_offset: false,
                            min_binding_size: None,
                        },
                        count: None,
                    },
                    storage(7),
                    storage(8),
                ],
            }),
            places: buffer(
                device,
                "far objects places",
                (MAX_MODELS * size_of::<Place>()) as u64,
                wgpu::BufferUsages::STORAGE,
            ),
            kept: HashMap::new(),
            bytes: 0,
            frame: 0,
            draws: Vec::new(),
            refused: None,
        }
    }

    pub fn layout(&self) -> &wgpu::BindGroupLayout {
        &self.layout
    }

    /// The frame's regions, the nearest first: the new ones sent to the GPU,
    /// those in view kept for `draw`.
    #[allow(clippy::too_many_arguments)]
    pub fn prepare(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        params: &wgpu::Buffer,
        models: &[FarModelDraw],
        objects_end: f32,
        behind: bool,
        camera: &Camera,
        wait: bool,
    ) {
        self.frame += 1;
        self.draws.clear();
        let frame = self.frame;
        let mut uploads = 0;
        let mut places = Vec::new();
        for draw in models.iter().take(MAX_MODELS) {
            let count = wanted(draw, camera);
            if count == 0 {
                // (kept a while: the camera may turn back)
                continue;
            }
            let id = draw.model.id;
            if !self.kept.contains_key(&id) {
                if (uploads >= UPLOADS && !wait) || self.bytes + draw.model.bytes() > MEMORY {
                    continue;
                }
                uploads += 1;
                self.upload(device, queue, params, &draw.model);
            }
            let Some(kept) = self.kept.get_mut(&id) else { continue };
            kept.used = frame;
            places.push(Place {
                origin: draw.origin,
                hidden: if draw.loaded { objects_end } else { -1.0 },
                push: if draw.loaded && behind { PUSH } else { 0.0 },
            });
            self.draws.push((id, count));
        }
        if !places.is_empty() {
            queue.write_buffer(&self.places, 0, bytemuck::cast_slice(&places));
        }
        if frame.is_multiple_of(60) {
            self.kept.retain(|_, k| k.used + KEPT_FRAMES >= frame);
            self.bytes = self.kept.values().map(|k| k.bytes).sum();
        }
    }

    fn upload(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, params: &wgpu::Buffer, model: &FarModel) {
        if self.refused.is_some_and(|t| t.elapsed().as_secs() < 30) {
            return;
        }
        let (made, refused) = crate::gpu_alloc::scoped(device, || {
            let of = |label, size: usize, usage| buffer(device, label, size as u64, usage);
            let vertices = of("far objects vertices", size_of_val(&model.vertices[..]), wgpu::BufferUsages::VERTEX);
            let indices = of("far objects indices", size_of_val(&model.indices[..]), wgpu::BufferUsages::INDEX);
            let objects = of("far objects", size_of_val(&model.objects[..]), wgpu::BufferUsages::STORAGE);
            (vertices, indices, objects)
        });
        if refused {
            log::warn!("far objects: the video memory refused a region");
            self.refused = Some(std::time::Instant::now());
            return;
        }
        let (vertices, indices, objects) = made;
        queue.write_buffer(&vertices, 0, bytemuck::cast_slice(&model.vertices));
        queue.write_buffer(&indices, 0, bytemuck::cast_slice(&model.indices));
        queue.write_buffer(&objects, 0, bytemuck::cast_slice(&model.objects));
        let bind = |binding, resource| wgpu::BindGroupEntry { binding, resource };
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("far objects"),
            layout: &self.layout,
            entries: &[
                bind(3, params.as_entire_binding()),
                bind(7, self.places.as_entire_binding()),
                bind(8, objects.as_entire_binding()),
            ],
        });
        let bytes = model.bytes();
        self.bytes += bytes;
        self.kept.insert(
            model.id,
            Kept {
                vertices,
                indices,
                group,
                bytes,
                used: self.frame,
            },
        );
    }

    /// In scene pass A, with the scene's groups 0 to 2 and the pipeline bound.
    pub fn draw(&self, pass: &mut wgpu::RenderPass<'_>) {
        for (place, (id, count)) in self.draws.iter().enumerate() {
            let Some(kept) = self.kept.get(id) else { continue };
            pass.set_bind_group(3, &kept.group, &[]);
            pass.set_vertex_buffer(0, kept.vertices.slice(..));
            pass.set_index_buffer(kept.indices.slice(..), wgpu::IndexFormat::Uint32);
            let place = place as u32;
            pass.draw_indexed(0..*count, 0, place..place + 1);
        }
    }

    pub fn is_empty(&self) -> bool {
        self.draws.is_empty()
    }

    /// Triangles drawn, and video memory held (bytes).
    pub fn stats(&self) -> (u32, u64) {
        (self.draws.iter().map(|(_, n)| n / 3).sum(), self.bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vertex(object: u32) -> ModelVertex {
        ModelVertex::new(Vec3::new(10.0, 20.0, 30.0), object, [255; 4])
    }

    /// A triangle facing west, through the centre of an object and as large
    /// as its sphere.
    fn wall([x, y, z, r]: [f32; 4], object: u32) -> [ModelVertex; 3] {
        [(-0.8, -0.6), (0.8, -0.6), (0.0, 1.0)]
            .map(|(across, up)| ModelVertex::new(Vec3::new(x, y + across * r, z + up * r), object, [255; 4]))
    }

    /// Objects of one wall each, the biggest first.
    fn walls(objects: Vec<[f32; 4]>) -> FarModel {
        let vertices: Vec<_> = objects.iter().zip(0..).flat_map(|(o, k)| wall(*o, k)).collect();
        let ends = (1..=objects.len() as u32).map(|n| n * 3).collect();
        let indices = (0..vertices.len() as u32).collect();
        FarModel::new(1, objects, ends, vertices, indices).expect("model")
    }

    /// Two objects of one triangle each.
    fn model() -> FarModel {
        walls(vec![[100.0, 100.0, 30.0, 20.0], [50.0, 50.0, 30.0, 2.0]])
    }

    fn draw(origin: [f32; 2], loaded: bool) -> FarModelDraw {
        FarModelDraw {
            model: Arc::new(model()),
            origin,
            loaded,
        }
    }

    fn camera(eye: Vec3) -> Camera {
        let view = glam::camera::rh::view::look_to_mat4(eye, Vec3::Y, Vec3::Z);
        let proj = glam::camera::rh::proj::directx::perspective_infinite_reverse(1.0, 1.5, 0.1);
        Camera {
            eye,
            planes: crate::gpu_cull::view_planes(proj * view),
            pixels_per_radian: 1000.0,
            smallest: PIXELS,
            curvature: 0.0,
        }
    }

    #[test]
    fn what_does_not_hold_together_is_no_model() {
        let o = vec![[0.0, 0.0, 0.0, 1.0]];
        let v = vec![vertex(0); 3];
        let ok = |o: &[[f32; 4]], ends: &[u32], v: &[ModelVertex], i: &[u32]| {
            FarModel::new(1, o.to_vec(), ends.to_vec(), v.to_vec(), i.to_vec()).is_some()
        };
        assert!(ok(&o, &[3], &v, &[0, 1, 2]));
        assert!(!ok(&o, &[3], &v, &[0, 1, 3]), "a vertex that is not there");
        assert!(!ok(&o, &[2], &v, &[0, 1, 2]), "an end that is not the indices'");
        assert!(!ok(&o, &[3], &[vertex(1); 3], &[0, 1, 2]), "an object that is not there");
        assert!(!ok(&[[f32::NAN, 0.0, 0.0, 1.0]], &[3], &v, &[0, 1, 2]));
        assert!(!ok(&[], &[], &[], &[]), "nothing");
        let small_first = [[0.0, 0.0, 0.0, 1.0], [0.0, 0.0, 0.0, 2.0]];
        assert!(!ok(&small_first, &[3, 3], &v, &[0, 1, 2]));
    }

    /// The shader reads what the layout and the vertices give it: a
    /// difference would only show when the pipeline is made.
    #[test]
    fn the_shader_takes_what_it_is_given() {
        let source = crate::far_terrain::shader_source(wgpu::Features::empty(), crate::shader_paths::ShaderPaths::NONE);
        let module = naga::front::wgsl::parse_str(&source).expect("parsed");
        let info = naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::all())
            .validate(&module)
            .expect("valid");
        let mut seen = std::collections::BTreeMap::new();
        for (k, entry) in module.entry_points.iter().enumerate() {
            if !entry.name.contains("far_model") {
                continue;
            }
            for (handle, global) in module.global_variables.iter() {
                let Some(binding) = global.binding.as_ref().filter(|b| b.group == 3) else {
                    continue;
                };
                if !info.get_entry_point(k)[handle].is_empty() {
                    let in_fragments = entry.stage == naga::ShaderStage::Fragment;
                    *seen.entry(binding.binding).or_insert(false) |= in_fragments;
                }
            }
            if entry.name == "vs_far_model" {
                let given: Vec<u32> = entry
                    .function
                    .arguments
                    .iter()
                    .filter_map(|a| match a.binding {
                        Some(naga::Binding::Location { location, .. }) => Some(location),
                        _ => None,
                    })
                    .collect();
                assert_eq!(given, [0, 1, 2, 3]);
                assert_eq!(ATTRIBUTES.map(|a| a.shader_location).to_vec(), given);
            }
        }
        // (the camera's values are read in both stages, the rest in the first)
        assert_eq!(seen.into_iter().collect::<Vec<_>>(), [(3, true), (7, false), (8, false)]);
        let last = ATTRIBUTES[3];
        assert_eq!(last.offset + last.format.size(), size_of::<ModelVertex>() as u64);
    }

    #[test]
    fn places_fit_their_sixteen_bits() {
        let back = |v: u16| f32::from(v) / 65535.0 * SPAN + LOWEST;
        let v = ModelVertex::new(Vec3::new(-12.5, 300.0, 4000.0), 7, [1, 2, 3, 4]);
        assert!((back(v.xy[0]) + 12.5).abs() < 0.01 && (back(v.xy[1]) - 300.0).abs() < 0.01);
        assert_eq!((v.z, v.object, v.color), (4000.0, 7, [1, 2, 3, 4]));
        assert!(v.place().distance(Vec3::new(-12.5, 300.0, 4000.0)) < 0.02);
        assert_eq!(size_of::<ModelVertex>(), 16);
        assert_eq!(size_of::<Place>(), 16);
    }

    #[test]
    fn far_away_only_the_big_objects_are_drawn() {
        let eye = Vec3::new(64.0, -100.0, 30.0);
        assert_eq!(wanted(&draw([0.0, 0.0], false), &camera(eye)), 6);
        assert_eq!(
            wanted(&draw([0.0, 1500.0], false), &camera(eye)),
            3,
            "the small one is under four pixels"
        );
        assert_eq!(wanted(&draw([0.0, 60_000.0], false), &camera(eye)), 0);
        assert_eq!(wanted(&draw([0.0, -800.0], false), &camera(eye)), 0, "behind the camera");
    }

    #[test]
    fn a_loaded_region_s_objects_start_where_the_scene_s_end() {
        let eye = Vec3::new(0.0, 0.0, 30.0);
        let on_it = Vec3::new(100.0, 105.0, 35.0);
        assert!(draw([0.0, 0.0], false).covers(eye, on_it, 128.0));
        assert!(!draw([0.0, 0.0], true).covers(eye, on_it, 128.0), "the scene draws it");
        assert!(draw([0.0, 0.0], true).covers(eye, on_it, 64.0));
        assert!(!draw([0.0, 0.0], false).covers(eye, Vec3::new(10.0, 100.0, 35.0), 64.0));
    }

    /// #7170: a landscape in one piece on a region that has not come. The
    /// sphere around it holds the camera and all that is near it, and every
    /// point clicked there was taken for the landscape's: the photo mode
    /// focused at infinity.
    #[test]
    fn a_huge_object_covers_its_surface_not_all_that_its_sphere_holds() {
        let huge = FarModelDraw {
            model: Arc::new(walls(vec![[128.0, 128.0, 30.0, 180.0], [128.0, 10.0, 30.0, 3.0]])),
            origin: [0.0, 0.0],
            loaded: false,
        };
        let eye = Vec3::new(-20.0, 128.0, 40.0);
        let avatar = eye + Vec3::new(3.0, 0.0, 0.0);
        assert!(avatar.distance(Vec3::new(128.0, 128.0, 30.0)) < 180.0, "in its sphere");
        assert!(
            !huge.covers(eye, avatar, 350.0),
            "three metres from the camera, 145 m from the rock"
        );
        assert!(huge.covers(eye, Vec3::new(128.0, 140.0, 60.0), 350.0), "the rock");
        assert!(huge.covers(eye, Vec3::new(128.0, 10.0, 30.0), 350.0), "the small one beside it");
    }

    #[test]
    fn a_triangle_is_as_far_as_its_nearest_point() {
        let t = [Vec3::ZERO, Vec3::new(4.0, 0.0, 0.0), Vec3::new(0.0, 4.0, 0.0)];
        let far = |x: f32, y: f32, z: f32| from_triangle(Vec3::new(x, y, z), t);
        assert!((far(1.0, 1.0, 3.0) - 3.0).abs() < 1e-5, "over its face");
        assert!((far(1.0, 1.0, -3.0) - 3.0).abs() < 1e-5, "under it");
        assert!((far(2.0, -5.0, 0.0) - 5.0).abs() < 1e-5, "beside a side");
        assert!((far(-3.0, -4.0, 0.0) - 5.0).abs() < 1e-5, "past a corner");
        assert!((far(4.0, 4.0, 0.0) - 8.0f32.sqrt()).abs() < 1e-5, "past the long side");
        // no area: the line it is, and a point
        let line = [Vec3::ZERO, Vec3::X, Vec3::new(2.0, 0.0, 0.0)];
        assert!((from_triangle(Vec3::new(1.5, 2.0, 0.0), line) - 2.0).abs() < 1e-5);
        assert!((from_triangle(Vec3::Z, [Vec3::ZERO; 3]) - 1.0).abs() < 1e-5);
    }

    /// A light object behind the scene's own is drawn a little farther than
    /// it is (`PUSH`): the point read there is still its.
    #[test]
    fn a_point_of_an_object_drawn_farther_is_still_its() {
        let far = draw([0.0, 0.0], true);
        let eye = Vec3::new(-900.0, 100.0, 35.0);
        let on_it = Vec3::new(100.0, 105.0, 35.0);
        let read = eye + (on_it - eye) * (1.0 + PUSH);
        assert!(far.covers(eye, read, 128.0));
        assert!(!far.covers(eye, on_it + Vec3::new(9.0, 0.0, 0.0), 128.0), "9 m behind it");
    }
}

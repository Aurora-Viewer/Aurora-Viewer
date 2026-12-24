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

/// How far `p` is from a triangle.
fn from_triangle(p: Vec3, [a, b, c]: [Vec3; 3]) -> f32 {
    let normal = (b - a).cross(c - a).normalize_or_zero();
    let edges = [(a, b), (b, c), (c, a)];
    // (over its inside; one without area has none)
    if normal != Vec3::ZERO && edges.iter().all(|&(from, to)| (to - from).cross(p - from).dot(normal) >= 0.0) {
        return (p - a).dot(normal).abs();
    }
    let from_edge = |&(from, to): &(Vec3, Vec3)| {
        let along = to - from;
        let share = (p - from).dot(along) / along.length_squared().max(f32::MIN_POSITIVE);
        p.distance(from + along * share.clamp(0.0, 1.0))
    };
    edges.iter().map(from_edge).fold(f32::MAX, f32::min)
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

    /// Whether `p` (from the region's corner) is within `near` (m) of the
    /// surface of its object `k`.
    fn touches(&self, k: usize, p: Vec3, near: f32) -> bool {
        let from = if k == 0 { 0 } else { self.ends[k - 1] };
        let (triangles, _) = self.indices[from as usize..self.ends[k] as usize].as_chunks::<3>();
        triangles.iter().any(|t| {
            let t = t.map(|i| self.vertices[i as usize].place());
            // (most are nowhere near)
            let (lo, hi) = (t[0].min(t[1]).min(t[2]) - near, t[0].max(t[1]).max(t[2]) + near);
            p.cmpge(lo).all() && p.cmple(hi).all() && from_triangle(p, t) <= near
        })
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

    /// Whether `p` is on the surface of one of its objects that is drawn.
    /// Inside an object's sphere is not enough: a sky dome's, or a region
    /// surround's, holds the land of the regions around it, whose points were
    /// then all lost (#7096).
    pub(crate) fn covers(&self, eye: Vec3, p: Vec3, draw_distance: f32) -> bool {
        let at = p - self.corner();
        let near = NEAR + eye.distance(p) * NEAR_FAR;
        // (its vertices are all within the span, however far its spheres
        // reach: the hover asks each frame, and none of a far dome is read)
        let lo = self.model.min.max(Vec3::new(LOWEST, LOWEST, f32::MIN)) - near;
        let hi = self.model.max.min(Vec3::new(LOWEST + SPAN, LOWEST + SPAN, f32::MAX)) + near;
        if at.cmplt(lo).any() || at.cmpgt(hi).any() {
            return false;
        }
        let eye = eye - self.corner();
        self.model.objects.iter().enumerate().any(|(k, o)| {
            let c = Vec3::new(o[0], o[1], o[2]);
            let shown = !self.loaded || eye.distance(c) - o[3] > draw_distance;
            shown && at.distance(c) <= o[3] + near && self.model.touches(k, at, near)
        })
    }
}

/// How much farther a light object is drawn where the scene's own may be
/// too: 1 m at 250 m, enough that the real one wins the depth test.
const PUSH: f32 = 0.004;

/// How far from an object's surface a point read back from the depth is still
/// its own (m), and how much more for each metre from the camera: `PUSH`, and
/// the width of a pixel.
const NEAR: f32 = 0.5;
const NEAR_FAR: f32 = PUSH + 0.002;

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

    /// Two objects of one triangle each, standing across the way north.
    fn model() -> FarModel {
        let objects = vec![[100.0, 100.0, 30.0, 20.0], [50.0, 50.0, 30.0, 2.0]];
        let at = |x, y, z, object| ModelVertex::new(Vec3::new(x, y, z), object, [255; 4]);
        let vertices = vec![
            at(85.0, 90.0, 30.0, 0),
            at(115.0, 90.0, 30.0, 0),
            at(100.0, 90.0, 45.0, 0),
            at(48.5, 50.0, 29.0, 1),
            at(51.5, 50.0, 29.0, 1),
            at(50.0, 50.0, 31.0, 1),
        ];
        FarModel::new(1, objects, vec![3, 6], vertices, vec![0, 1, 2, 3, 4, 5]).expect("model")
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
        let on_it = Vec3::new(100.0, 90.0, 35.0);
        assert!(draw([0.0, 0.0], false).covers(eye, on_it, 128.0));
        assert!(!draw([0.0, 0.0], true).covers(eye, on_it, 128.0), "the scene draws it");
        assert!(draw([0.0, 0.0], true).covers(eye, on_it, 64.0));
        assert!(!draw([0.0, 0.0], false).covers(eye, Vec3::new(10.0, 100.0, 35.0), 64.0));
        // the small one's, not the big one's, whose sphere is elsewhere
        assert!(draw([0.0, 0.0], false).covers(eye, Vec3::new(50.0, 50.0, 29.0), 64.0));
        // (drawn that much farther behind the scene's own)
        let pushed = eye + (on_it + Vec3::new(0.0, 0.0, 4.0) - eye) * (1.0 + PUSH);
        assert!(draw([0.0, 0.0], true).covers(eye, pushed, 64.0));
        let beside = Vec3::new(100.0, 90.0, 22.0);
        assert!(!draw([0.0, 0.0], false).covers(eye, beside, 64.0), "in its sphere, under it");
    }

    #[test]
    fn the_distance_to_a_triangle_is_to_its_inside_an_edge_or_a_corner() {
        let t = [Vec3::ZERO, Vec3::X, Vec3::Y];
        let far = |x, y, z, t| from_triangle(Vec3::new(x, y, z), t);
        for t in [t, [t[0], t[2], t[1]]] {
            assert!((far(0.25, 0.25, -0.5, t) - 0.5).abs() < 1e-6, "its inside");
            assert!((far(0.5, -1.0, 0.0, t) - 1.0).abs() < 1e-6, "an edge");
            assert!((far(1.0, 1.0, 0.0, t) - 0.5f32.sqrt()).abs() < 1e-6, "the long edge");
            assert!((far(-3.0, -4.0, 0.0, t) - 5.0).abs() < 1e-6, "a corner");
        }
        assert!((far(0.0, 3.0, 4.0, [Vec3::ZERO; 3]) - 5.0).abs() < 1e-6, "no area");
        assert!(
            (far(0.5, 2.0, 0.0, [Vec3::ZERO, Vec3::X, Vec3::X * 0.5]) - 2.0).abs() < 1e-6,
            "a segment"
        );
    }

    /// A sky dome on a region over 1 km away: its sphere holds the land around
    /// the camera, its surface is nowhere near (#7096).
    #[test]
    fn the_land_inside_a_far_dome_is_not_the_dome() {
        let top = |x, y| ModelVertex::new(Vec3::new(x, y, 1500.0), 0, [255; 4]);
        let model = FarModel::new(
            1,
            vec![[128.0, 128.0, 0.0, 1500.0]],
            vec![3],
            vec![top(0.0, 0.0), top(256.0, 0.0), top(128.0, 256.0)],
            vec![0, 1, 2],
        );
        let dome = FarModelDraw {
            model: Arc::new(model.expect("model")),
            origin: [-1280.0, 0.0],
            loaded: false,
        };
        let eye = Vec3::new(40.0, 128.0, 30.0);
        assert!(
            !dome.covers(eye, Vec3::new(30.0, 128.0, 22.0), 128.0),
            "the land at the camera's feet"
        );
        assert!(dome.covers(eye, Vec3::new(-1152.0, 100.0, 1500.0), 128.0), "the dome itself");
    }
}

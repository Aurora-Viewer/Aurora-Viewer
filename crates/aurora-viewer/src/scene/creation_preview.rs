// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/lltoolplacer.cpp, newview/lltoolplacer.h
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Render-only placement hologram (#854). Geometry is prepared once per
//! shape on rayon; pointer motion only updates one GPU placement record.
//! Uses the loading shader's own HOLOGRAM mode, independently of Rez::enabled.
//! The import window's preview anchor shows the mesh it will carry instead
//! of its cube (human request, 2026-12-04): that local mesh's finest level,
//! decoded on rayon once per asset, in a cube of the mesh's own size.

use crate::build::BuildSettings;
use crate::world::World;
use aurora_render::{DrawCmd, DrawLists, DrawRecord, MeshAlloc, Renderer, rez_mode};
use crossbeam_channel::{Receiver, TryRecvError};
use glam::{Mat4, Quat, Vec3};
use std::collections::HashMap;
use std::time::Instant;

#[derive(Debug, Clone, Copy)]
pub struct Placement {
    /// The shape's geometry, prepared once (`shape_key`).
    shape: aurora_prim::RawShape,
    position: Vec3,
    rotation: Quat,
    scale: Vec3,
    bottom: f32,
    height: f32,
    /// The mesh drawn in place of the shape (a local mesh asset).
    mesh: Option<uuid::Uuid>,
}

impl Placement {
    /// LLToolPlacer's shape, orientation and size, for the click `hit`
    /// (`BuildSettings::creation_pose`: the Aurora window's Center and
    /// Rotate).
    pub fn new(world: &World, settings: &BuildSettings, hit: crate::build::CreationHit) -> Option<Self> {
        let point = hit.point;
        if !point.is_finite()
            || settings
                .select_limit()
                .is_some_and(|max| point.distance(world.agent.position) > max)
        {
            return None;
        }
        crate::build::BuildTool::region_at(world, point)?;
        let (shape, rotation, own_size) = settings.create_volume()?;
        let scale = world
            .prim_limits()
            .clamp3(own_size.unwrap_or(Vec3::from_array(settings.new_prim_size)));
        let (position, rotation) = settings.creation_pose(rotation, scale, hit);
        let axes = glam::Mat3::from_quat(rotation);
        let half_height = Vec3::new(axes.x_axis.z, axes.y_axis.z, axes.z_axis.z).abs().dot(scale) * 0.5;
        Some(Self {
            shape,
            position,
            rotation,
            scale,
            bottom: position.z - half_height,
            height: half_height * 2.0,
            mesh: None,
        })
    }

    /// The same placement showing `mesh` (a local mesh fills its prim:
    /// the placement already has the mesh's size).
    pub fn with_mesh(mut self, mesh: uuid::Uuid) -> Self {
        self.mesh = Some(mesh);
        self
    }

    fn record(self, start: u32) -> DrawRecord {
        DrawRecord {
            model: Mat4::from_scale_rotation_translation(self.scale, self.rotation, self.position).to_cols_array_2d(),
            base_color: [0.5, 0.5, 0.5, 1.0],
            // Own look: the loading effect's chosen fine wire grid, even
            // when the frame's rez effect or animation preference is off.
            rez: [start, rez_mode::HOLOGRAM | (3 << 20), self.bottom.to_bits(), self.height.to_bits()],
            ..DrawRecord::default()
        }
    }
}

type Prepared = Vec<super::jobs::FaceGeom>;

/// The key of a shape's prepared geometry: its quantized fields, the same
/// for every choice that rezzes the same shape (a captured one included).
fn shape_key(shape: &aurora_prim::RawShape) -> [u32; 6] {
    let s = shape;
    [
        u32::from_le_bytes([s.path_curve, s.profile_curve, s.path_scale_x, s.path_scale_y]),
        u32::from_le_bytes([s.path_shear_x, s.path_shear_y, s.path_twist as u8, s.path_twist_begin as u8]),
        u32::from_le_bytes([
            s.path_radius_offset as u8,
            s.path_taper_x as u8,
            s.path_taper_y as u8,
            s.path_revolutions,
        ]),
        u32::from(s.path_skew as u8) | u32::from(s.profile_hollow) << 8,
        u32::from(s.path_begin) | u32::from(s.path_end) << 16,
        u32::from(s.profile_begin) | u32::from(s.profile_end) << 16,
    ]
}

/// What a hologram's geometry is prepared from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Key {
    Shape([u32; 6]),
    Mesh(uuid::Uuid),
}

/// A mesh's finest level, decoded into faces (`mesh_to_faces`); empty when
/// it cannot be read.
fn mesh_faces(view: &super::meshes::MeshView) -> Prepared {
    let Some(section) = view.lod_section(3) else { return Vec::new() };
    let Ok(faces) = aurora_assets::decode_mesh_lod(section) else {
        return Vec::new();
    };
    let (faces, _, _) = super::jobs::mesh_to_faces(&faces, None, None);
    faces.into_iter().flatten().collect()
}

enum Geometry {
    Pending(Receiver<Prepared>),
    /// Made, but the geometry arena had no room: tried again later, a few
    /// times, as room may be freed (`RETRIES`).
    Waiting {
        faces: Prepared,
        at: Instant,
        tries: u8,
    },
    Ready(Vec<MeshAlloc>),
}

/// How many times a shape the arena had no room for is tried again, and
/// how long apart.
const RETRIES: u8 = 5;
const RETRY_EVERY: std::time::Duration = std::time::Duration::from_secs(2);

/// After `tries` failed uploads: when to try again, or None to stop.
fn next_try(now: Instant, tries: u8) -> Option<Instant> {
    (tries < RETRIES).then(|| now + RETRY_EVERY)
}

/// What the placement draws: its mesh once drawable, its shape (the cube)
/// until then, and when the mesh cannot be drawn at all.
fn shown(mesh: Option<Key>, mesh_drawable: bool, shape: Key) -> Key {
    match mesh {
        Some(mesh) if mesh_drawable => mesh,
        _ => shape,
    }
}

#[derive(Default)]
pub struct CreationPreview {
    shapes: HashMap<Key, Geometry>,
    record: Option<u32>,
    start: Option<u32>,
    active: Option<Key>,
    pub candidates: Vec<usize>,
}

impl CreationPreview {
    /// `mesh`: the bytes of the placement's mesh, when it shows one (a
    /// placement whose mesh is not held yet shows its shape meanwhile).
    pub fn update(&mut self, renderer: &mut Renderer, placement: Option<Placement>, mesh: Option<super::meshes::MeshView>) {
        self.active = None;
        let Some(placement) = placement else {
            self.start = None;
            return;
        };
        let start = *self.start.get_or_insert_with(|| renderer.anim_clock().ms(Instant::now()));
        let mesh_key = match (placement.mesh, mesh) {
            (Some(asset), Some(view)) => {
                let key = Key::Mesh(asset);
                if !self.shapes.contains_key(&key) {
                    // one mesh at a time: a new generation of the local mesh
                    // has a new asset, the old one is not drawn again
                    self.free_meshes(renderer);
                    let (send, receive) = crossbeam_channel::bounded(1);
                    rayon::spawn(move || {
                        let faces = mesh_faces(&view);
                        log::info!("creation preview: mesh {asset} with {} faces", faces.len());
                        let _ = send.send(faces);
                    });
                    self.shapes.insert(key, Geometry::Pending(receive));
                }
                Some(key)
            }
            _ => None,
        };
        let mesh_drawable = mesh_key.is_some_and(|key| self.poll(renderer, key));
        let shape = Key::Shape(shape_key(&placement.shape));
        let key = shown(mesh_key, mesh_drawable, shape);
        if key == shape {
            self.shapes.entry(shape).or_insert_with(|| {
                let params = placement.shape.to_params();
                let (send, receive) = crossbeam_channel::bounded(1);
                rayon::spawn(move || {
                    let mesh = aurora_prim::generate_volume(&params, aurora_prim::volume::DETAIL_SCALES[2]);
                    let (faces, _, _) = super::jobs::volume_to_faces(&mesh);
                    let _ = send.send(faces.into_iter().flatten().collect());
                });
                Geometry::Pending(receive)
            });
            if !self.poll(renderer, shape) {
                return;
            }
        }
        let record = placement.record(start);
        if let Some(slot) = self.record {
            renderer.records.set(slot, record);
        } else {
            self.record = Some(renderer.records.alloc(record));
        }
        self.active = Some(key);
    }

    /// Brings `key`'s geometry on (its preparation done, its upload tried
    /// again when the arena had no room); whether it has something to draw.
    fn poll(&mut self, renderer: &mut Renderer, key: Key) -> bool {
        let Some(geometry) = self.shapes.get_mut(&key) else { return false };
        let now = Instant::now();
        let (faces, tries) = match geometry {
            Geometry::Ready(meshes) => return !meshes.is_empty(),
            Geometry::Waiting { at, .. } if *at > now => return false,
            Geometry::Waiting { faces, tries, .. } => (std::mem::take(faces), *tries),
            Geometry::Pending(receive) => match receive.try_recv() {
                Ok(faces) => (faces, 0),
                Err(TryRecvError::Empty) => return false,
                Err(TryRecvError::Disconnected) => {
                    log::warn!("creation preview: geometry preparation failed");
                    *geometry = Geometry::Ready(Vec::new());
                    return false;
                }
            },
        };
        // an unreadable mesh has no faces: nothing to upload, never retried
        let meshes: Vec<_> = faces.iter().filter_map(|f| renderer.upload_mesh(&f.vertices, &f.indices)).collect();
        if meshes.len() == faces.len() {
            let drawable = !meshes.is_empty();
            *geometry = Geometry::Ready(meshes);
            return drawable;
        }
        for mesh in meshes {
            renderer.free_mesh(mesh);
        }
        let tries = tries + 1;
        *geometry = match next_try(now, tries) {
            Some(at) => {
                log::warn!("creation preview: geometry arena full, trying again ({tries}/{RETRIES})");
                Geometry::Waiting { faces, at, tries }
            }
            None => {
                log::warn!("creation preview: geometry arena full, giving up");
                Geometry::Ready(Vec::new())
            }
        };
        false
    }

    pub fn append(&self, lists: &mut DrawLists) {
        let Some(Geometry::Ready(meshes)) = self.active.and_then(|shape| self.shapes.get(&shape)) else {
            return;
        };
        let Some(record) = self.record else { return };
        lists.creation_preview.extend(meshes.iter().map(|m| DrawCmd {
            index_count: m.index_count,
            first_index: m.index_offset,
            base_vertex: m.vertex_offset as i32,
            record,
            bounds: [0.0; 4],
        }));
    }

    /// Frees the meshes' geometry (the shapes' stays: there are few).
    fn free_meshes(&mut self, renderer: &mut Renderer) {
        self.shapes.retain(|key, geometry| {
            if !matches!(key, Key::Mesh(_)) {
                return true;
            }
            if let Geometry::Ready(meshes) = geometry {
                for mesh in meshes.drain(..) {
                    renderer.free_mesh(mesh);
                }
            }
            false
        });
    }

    pub fn clear(&mut self, renderer: &mut Renderer) {
        for (_, geometry) in self.shapes.drain() {
            if let Geometry::Ready(meshes) = geometry {
                for mesh in meshes {
                    renderer.free_mesh(mesh);
                }
            }
        }
        if let Some(record) = self.record.take() {
            renderer.records.free(record);
        }
        self.active = None;
        self.start = None;
        self.candidates.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::build::shapes;
    use std::sync::Arc;

    /// The cube stands in for a local mesh until the mesh can be drawn,
    /// and a shape the arena had no room for is tried again a few times.
    #[test]
    fn the_cube_stands_in_until_the_mesh_draws_and_a_full_arena_is_tried_again() {
        let shape = Key::Shape(Default::default());
        let mesh = Key::Mesh(uuid::Uuid::new_v4());
        assert_eq!(shown(Some(mesh), false, shape), shape, "decoding: the cube");
        assert_eq!(shown(Some(mesh), true, shape), mesh);
        assert_eq!(shown(None, false, shape), shape);
        let now = Instant::now();
        assert_eq!(next_try(now, 1), Some(now + RETRY_EVERY));
        assert_eq!(next_try(now, RETRIES), None, "bounded");
    }

    fn flat(point: Vec3) -> crate::build::CreationHit {
        crate::build::CreationHit {
            point,
            normal: Vec3::Z,
            prim: None,
        }
    }

    #[test]
    fn an_object_draws_nothing_only_when_every_face_is_invisible() {
        use super::super::Pass;
        use super::super::tests::test_face;
        let (_, mut scene, idx, _) = super::super::picking::tests::scene_with_two_objects();
        let mut nothing = |faces| {
            scene.gpu[idx].faces = faces;
            scene.draws_nothing(idx)
        };
        assert!(nothing(Vec::new()), "not loaded, or its invisible faces left out");
        assert!(nothing(vec![test_face(Pass::Hidden, false), test_face(Pass::Hidden, false)]));
        assert!(!nothing(vec![test_face(Pass::Hidden, false), test_face(Pass::Opaque, false)]));
        assert!(!nothing(vec![test_face(Pass::Blend, false)]), "see-through still shows");
        let mut water = test_face(Pass::Opaque, false);
        water.tex_id = aurora_prim::te::WATER_EXCLUSION_TEXTURE;
        assert!(nothing(vec![water]), "it cuts the water out and shows nothing itself");
        assert!(scene.draws_nothing(usize::MAX), "not in the scene yet");
        // its invisible new level is in, the old one still fades out
        scene.gpu[idx].faces = vec![test_face(Pass::Hidden, false)];
        let fade = super::super::lod_fade::Fade {
            old_geom: super::super::GeomKey::Prim { hash: 0, lod: 0 },
            old_faces: vec![test_face(Pass::Opaque, false)],
            old_tex: Vec::new(),
            start_ms: 0,
            end: std::time::Instant::now(),
        };
        assert!(scene.lod_fade.start(idx, fade).is_none());
        assert!(!scene.draws_nothing(idx), "the level that goes is still seen");
    }

    #[test]
    fn invisible_mesh_selection_shares_records_between_wireframe_and_contour() {
        let (mut world, mut scene, idx, _) = super::super::picking::tests::scene_with_two_objects();
        let object = world.objects.get_mut(idx).unwrap();
        for face in &mut Arc::make_mut(object.te.as_mut().unwrap()).faces {
            face.color[3] = 0.0;
        }
        object.material_dirty = false;
        object.render.needs_records = false;
        scene.set_object_selection(&mut world, HashMap::from([(idx, true)]), Default::default(), true);
        assert!(
            world.objects.get(idx).unwrap().render.needs_records,
            "A selected invisible mesh needs wireframe draw records"
        );
        let object = world.objects.get_mut(idx).unwrap();
        object.material_dirty = false;
        object.render.needs_records = false;
        scene.set_object_selection(&mut world, HashMap::from([(idx, true)]), Default::default(), true);
        assert!(
            !world.objects.get(idx).unwrap().render.needs_records,
            "Steady selection must not rebuild each frame"
        );
        let contours = HashMap::from([(idx, true)]);
        scene.set_object_selection(&mut world, HashMap::new(), contours.clone(), true);
        assert!(
            !world.objects.get(idx).unwrap().render.needs_records,
            "Switching styles reuses the records"
        );
        assert_eq!(scene.selection_pulse(Instant::now(), false), 0.0, "A contour has no fill");
        scene.set_object_selection(&mut world, HashMap::new(), Default::default(), true);
        assert!(
            world.objects.get(idx).unwrap().render.needs_records,
            "Deselection removes temporary invisible records"
        );
        world.objects.get_mut(idx).unwrap().render.needs_records = false;
        scene.set_object_selection(&mut world, HashMap::new(), contours.clone(), true);
        assert!(
            world.objects.get(idx).unwrap().render.needs_records,
            "Contour alone requests invisible records"
        );
        world.objects.get_mut(idx).unwrap().render.needs_records = false;
        scene.set_object_selection(&mut world, HashMap::new(), contours, true);
        assert!(
            !world.objects.get(idx).unwrap().render.needs_records,
            "A steady contour reuses its records"
        );
        scene.set_object_selection(&mut world, HashMap::new(), [(idx, false)].into(), true);
        assert!(
            !world.objects.get(idx).unwrap().render.needs_records,
            "Changing the outline color reuses the same prim identity"
        );
    }

    #[test]
    fn creation_hologram_uses_each_rezzed_shape_and_rejects_invalid_placement() {
        let mut world = World::new(Arc::new(super::super::avatar::AvatarLibrary::load()));
        for event in crate::demo::events() {
            world.apply(event);
        }
        let point = world.agent.position + Vec3::new(4.0, 3.0, 0.0);
        for (i, shape) in shapes::shapes().iter().enumerate() {
            let settings = BuildSettings {
                create_shape: i,
                new_prim_size: [1.0, 2.0, 3.0],
                ..Default::default()
            };
            let placement = Placement::new(&world, &settings, flat(point)).expect("valid demo surface");
            assert_eq!(placement.rotation, shape.rotation());
            assert_eq!(placement.scale, Vec3::new(1.0, 2.0, 3.0));
            let record = placement.record(123);
            assert_eq!(record.rez[0], 123);
            assert_eq!(record.rez[1] & 0xff, rez_mode::HOLOGRAM);
            assert_eq!(record.rez[1] >> 20, 3, "Own loading style is independent of the global rez setting");
            let model = Mat4::from_cols_array_2d(&record.model);
            let lowest = [-1.0, 1.0]
                .into_iter()
                .flat_map(|x| {
                    [-1.0, 1.0]
                        .into_iter()
                        .flat_map(move |y| [-1.0, 1.0].map(move |z| Vec3::new(x, y, z) * 0.5))
                })
                .map(|p| model.transform_point3(p).z)
                .fold(f32::INFINITY, f32::min);
            assert!((lowest - point.z).abs() < 1e-4);
        }
        let settings = BuildSettings::default();
        assert!(Placement::new(&world, &settings, flat(Vec3::NAN)).is_none());
        // LimitSelectDistance refuses a far surface
        let far = point + Vec3::X * (crate::build::MAX_SELECT_DISTANCE + 10.0);
        let limited = BuildSettings {
            limit_select_distance: true,
            ..settings.clone()
        };
        assert!(Placement::new(&world, &limited, flat(far)).is_none());
        let settings = BuildSettings {
            create_shape: shapes::shapes().len(),
            ..settings
        };
        assert!(
            Placement::new(&world, &settings, flat(point)).is_none(),
            "Plants have no primitive hologram"
        );
        // a captured shape: its own shape and size, upright
        let torus = shapes::shapes()[10].raw();
        let captured = BuildSettings {
            create_shape: shapes::shapes().len() + 2,
            captured_shapes: vec![shapes::CapturedShape {
                shape: torus,
                scale: [0.5, 1.5, 2.5],
            }],
            new_prim_size: [1.0; 3],
            ..settings.clone()
        };
        let placement = Placement::new(&world, &captured, flat(point)).expect("valid demo surface");
        assert_eq!(placement.shape, torus);
        assert_eq!(placement.rotation, Quat::IDENTITY);
        assert_eq!(placement.scale, Vec3::new(0.5, 1.5, 2.5));
        assert!((placement.position.z - (point.z + 1.25)).abs() < 1e-4);
        assert_ne!(shape_key(&torus), shape_key(&shapes::shapes()[0].raw()));
        let gone = BuildSettings {
            create_shape: shapes::shapes().len() + 3,
            ..captured
        };
        assert!(
            Placement::new(&world, &gone, flat(point)).is_none(),
            "a captured shape no longer there"
        );
    }
}

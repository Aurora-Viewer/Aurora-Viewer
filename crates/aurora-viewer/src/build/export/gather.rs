// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/daeexport.cpp
//     Copyright (C) 2013 Latif Khalifa
//     Authors: Latif Khalifa, Cinder Biscuits
//     originally LGPL 2.1 or later
//   newview/fsexportperms.cpp
//     Copyright (C) 2013 Cinder Biscuits
//     Authors: Cinder Biscuits
//     originally LGPL 2.1 or later
//   newview/llviewerobject.cpp, newview/llviewerobject.h
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! The selection's prims for an export: which ones (the menu's selection,
//! ColladaExportFloater::addSelectedObjects), what the rights read of each
//! (`rights::PrimFacts`), and their geometry, copied on the frame thread
//! then generated on a worker (`generate`).

use super::model::{Pbr, SourceFace, SourcePrim};
use super::rights::{Context, PrimFacts, Shape};
use super::storage::Stored;
use crate::build::BuildTool;
use crate::scene::Scene;
use crate::scene::jobs::SculptMap;
use crate::scene::meshes::MeshView;
use crate::world::World;
use crate::world::objects::{ObjKey, Object};
use aurora_net::build::ObjectProps;
use aurora_prim::params::VolumeParams;
use aurora_prim::te::{TextureEntry, TextureFace};
use glam::{Quat, Vec3};
use std::sync::Arc;
use std::time::Instant;
use uuid::Uuid;

/// A simulator may reassign a local key while the dialog is open, or while
/// another prim waits for its texture. Keep the identity from the menu.
pub struct Target {
    key: ObjKey,
    object: Uuid,
}

impl Target {
    pub fn resolve<'a>(&self, world: &'a World) -> Option<&'a Object> {
        let o = world.objects.get(world.objects.index_of(&self.key)?)?;
        (o.full_id == self.object).then_some(o)
    }
}

/// The prims a menu on `idx` exports: those of the selection when `idx`
/// is in it (every prim of each linkset; only the selected prims with
/// "Edit linked"), else `idx`'s own linkset. The first is the root the
/// file is centred on.
pub fn prims_of(build: &BuildTool, world: &World, idx: usize) -> Vec<Target> {
    let key = world.objects.get(idx).map(|o| o.key);
    let in_selection = build.selection_linked && key.is_some_and(|k| build.selection.contains(&k));
    let indices: Vec<usize> = if in_selection {
        build.selection.iter().filter_map(|k| world.objects.index_of(k)).collect()
    } else {
        build
            .menu_roots(world, idx)
            .into_iter()
            .flat_map(|root| crate::build::family(world, root))
            .collect()
    };
    let mut seen = std::collections::HashSet::new();
    indices
        .into_iter()
        .filter_map(|i| world.objects.get(i))
        .filter(|o| !o.is_avatar() && !o.full_id.is_nil() && seen.insert(o.key))
        .map(|o| Target {
            key: o.key,
            object: o.full_id,
        })
        .collect()
}

/// What a prim still waits for before the rule can be read or its
/// geometry made.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Waiting {
    /// Its ObjectProperties (creator, owner, masks).
    Properties,
    /// Its mesh header or the mesh's highest detail held.
    Mesh,
    /// Its sculpt map's pixels, or its comment.
    Sculpt,
}

/// The rule's facts of a prim, or what they wait for; `None` for no
/// volume (a tree, grass: getVolume() is null, never exported).
pub fn facts(
    o: &Object,
    scene: &Scene,
    props: &dyn Fn(Uuid) -> Option<ObjectProps>,
    cx: &Context<'_>,
    comment: impl Fn(Uuid) -> Option<Option<Uuid>>,
) -> Option<Result<PrimFacts, Waiting>> {
    if o.pcode != aurora_prim::params::LL_PCODE_VOLUME || o.is_tree() {
        return None;
    }
    let Some(p) = props(o.full_id).filter(|p| p.full) else {
        return Some(Err(Waiting::Properties));
    };
    let shape = match o.volume.sculpt {
        Some(s) if s.is_mesh() => Shape::Mesh {
            creator: scene.meshes.view(&s.texture).map(|v| v.header.creator),
        },
        Some(s) => {
            let uploader = if cx.needs_comment(s.texture, true) {
                let Some(uploader) = comment(s.texture) else {
                    return Some(Err(Waiting::Sculpt));
                };
                uploader
            } else {
                None
            };
            Shape::Sculpt { map: s.texture, uploader }
        }
        None => Shape::Prim,
    };
    let facts = PrimFacts {
        creator: p.creator_id,
        owner: p.owner_id,
        owner_mask: p.owner_mask,
        everyone_mask: p.everyone_mask,
        group_owned: !p.owner_id.is_nil() && p.owner_id == p.group_id,
        shape,
    };
    if cx.needs_mesh_header(&facts)
        && let Some(s) = o.volume.sculpt
        && !s.texture.is_nil()
        && !scene.meshes.failed(&s.texture)
    {
        return Some(Err(Waiting::Mesh));
    }
    Some(Ok(facts))
}

/// A prim's geometry as held, to make on a worker.
pub enum Geometry {
    Volume(VolumeParams),
    Sculpt(VolumeParams, Arc<SculptMap>),
    Uploaded(VolumeParams, Arc<UploadedSculpt>),
    Mesh(MeshView),
}

/// Pixels decoded from the verified original share its export's byte budget.
pub struct UploadedSculpt {
    pub width: u32,
    pub height: u32,
    pub components: u8,
    pub pixels: Arc<Stored>,
}

/// What `generate` needs of a prim.
pub struct PrimInput {
    pub position: Vec3,
    pub rotation: Quat,
    pub scale: Vec3,
    pub faces: Vec<TextureFace>,
    pub geometry: Geometry,
    /// Each face's PBR material as it will be written (`Selection::set_pbr`).
    pub pbr: Vec<Option<Arc<Pbr>>>,
}

/// Object keys can be reused and the sculpt reference can change while
/// another shape loads. Bind the input to the object and shape we checked.
#[derive(Clone)]
pub struct Selection {
    pub key: ObjKey,
    pub object: Uuid,
    // A cut or hollow can change which face each texture entry belongs to.
    // Keep the shape that determined face_count alongside those entries.
    volume: VolumeParams,
    uploaded: Option<Arc<UploadedSculpt>>,
    // On Second Life the creator must also match the view actually used.
    mesh_creator: Option<Uuid>,
    te: Option<Arc<TextureEntry>>,
    face_count: usize,
    /// Each face's PBR material as the file writes it (`set_pbr`).
    pbr: Vec<Option<Arc<Pbr>>>,
}

impl Selection {
    pub fn new(o: &Object, uploaded: Option<Arc<UploadedSculpt>>, mesh_creator: Option<Uuid>) -> Self {
        let face_count = match o.volume.sculpt {
            Some(s) if s.is_mesh() => aurora_prim::te::MAX_TES,
            _ => aurora_prim::volume::num_faces(&o.volume).max(1),
        };
        Self {
            key: o.key,
            object: o.full_id,
            volume: o.volume,
            uploaded,
            mesh_creator,
            te: o.te.clone(),
            face_count,
            pbr: vec![None; face_count],
        }
    }

    /// Write `face` with this material instead of its texture entry: only
    /// one the rights let through, without the textures they do not. False
    /// when the shape has no such face.
    pub fn set_pbr(&mut self, face: usize, pbr: Pbr) -> bool {
        let Some(slot) = self.pbr.get_mut(face) else { return false };
        *slot = Some(Arc::new(pbr));
        true
    }

    /// How many faces its shape has.
    pub fn face_count(&self) -> usize {
        self.face_count
    }

    /// The file list and the model must see the same texture entries even
    /// if an object update arrives while we wait for geometry.
    pub fn faces(&self) -> impl Iterator<Item = &TextureFace> {
        self.te.iter().flat_map(|te| (0..self.face_count).map(move |i| te.face(i)))
    }
}

/// The highest detail of a prim's geometry, copied from the scene, or what
/// it waits for (and asked for: the mesh's highest level of detail, the
/// sculpt map's pixels). The position and rotation are the drawn ones
/// (getRenderPosition, getRenderRotation), the scale the network's.
/// `rigging`: the file holds the skin weights (glTF), so a rigged mesh waits
/// for its skin block too; Collada and OBJ take the geometry without it.
pub fn input(world: &World, scene: &mut Scene, selected: &Selection, rigging: bool, now: Instant) -> Result<PrimInput, Waiting> {
    let idx = world.objects.index_of(&selected.key).ok_or(Waiting::Properties)?;
    let o = world.objects.get(idx).ok_or(Waiting::Properties)?;
    let volume = selected.volume;
    if o.full_id != selected.object || o.volume.sculpt != volume.sculpt {
        return Err(Waiting::Properties);
    }
    let (position, rotation, _) = Scene::object_transform(world, idx, now, 0).ok_or(Waiting::Properties)?;
    let geometry = match volume.sculpt {
        Some(s) if s.is_mesh() => {
            scene.meshes.want(s.texture, 3);
            let view = scene.meshes.view(&s.texture).ok_or(Waiting::Mesh)?;
            if selected.mesh_creator.is_some_and(|creator| view.header.creator != creator) {
                return Err(Waiting::Mesh);
            }
            let best = view.header.actual_lod(3).and_then(|l| view.header.lods[l]);
            if !best.is_some_and(|range| view.bytes.holds(range)) {
                return Err(Waiting::Mesh);
            }
            if rigging && view.header.skin.is_some() && view.skin.is_none() && !view.skin_bad {
                return Err(Waiting::Mesh);
            }
            Geometry::Mesh(view)
        }
        Some(s) => match &selected.uploaded {
            Some(map) => Geometry::Uploaded(volume, map.clone()),
            None => {
                scene.textures.want_sculpt(&s.texture);
                Geometry::Sculpt(volume, scene.textures.sculpt_map(&s.texture).ok_or(Waiting::Sculpt)?)
            }
        },
        None => Geometry::Volume(volume),
    };
    Ok(PrimInput {
        position,
        rotation,
        scale: o.scale,
        faces: selected.faces().copied().collect(),
        geometry,
        pbr: selected.pbr.clone(),
    })
}

/// Return one result per input in selection order, including failed reads.
/// Keep disk-backed sculpts on the dedicated export thread. Never queue
/// disk reads on the global Rayon pool that also helps render frames.
pub fn generate_all(inputs: Vec<PrimInput>) -> Vec<std::io::Result<SourcePrim>> {
    use rayon::prelude::*;
    if inputs
        .iter()
        .any(|i| matches!(&i.geometry, Geometry::Uploaded(_, map) if map.pixels.on_disk()))
    {
        inputs.into_iter().map(generate).collect()
    } else {
        inputs.into_par_iter().map(generate).collect()
    }
}

/// The prim's faces at the highest detail (DETAIL_SCALES[3], the mesh's
/// high LOD or the finest held): heavy, on a worker.
fn generate(input: PrimInput) -> std::io::Result<SourcePrim> {
    let detail = aurora_prim::volume::DETAIL_SCALES[3];
    let te = |i: usize| input.faces.get(i).copied().unwrap_or_default();
    let pbr = |i: usize| input.pbr.get(i).cloned().flatten();
    let faces = match &input.geometry {
        Geometry::Volume(params) => volume_faces(aurora_prim::generate_volume(params, detail), &te, &pbr),
        Geometry::Sculpt(params, map) => volume_faces(
            aurora_prim::generate_sculpt(params, detail, map.width, map.height, map.components, &map.pixels),
            &te,
            &pbr,
        ),
        Geometry::Uploaded(params, map) => {
            let pixels = map.pixels.read()?;
            let mesh = aurora_prim::generate_sculpt(params, detail, map.width, map.height, map.components, &pixels);
            volume_faces(mesh, &te, &pbr)
        }
        Geometry::Mesh(view) => {
            let lod = view.lod_section(3).ok_or_else(|| std::io::Error::other("mesh LOD missing"))?;
            aurora_assets::mesh::decode_mesh_lod(lod)
                .map_err(|e| std::io::Error::other(format!("mesh LOD unreadable: {e}")))?
                .into_iter()
                .enumerate()
                .map(|(i, f)| SourceFace {
                    positions: f.positions,
                    normals: f.normals,
                    uvs: f.uvs,
                    indices: f.indices.into_iter().map(u32::from).collect(),
                    te: te(i),
                    joints: f.joints,
                    weights: f.weights,
                    pbr: pbr(i),
                })
                .collect()
        }
    };
    let skin = match &input.geometry {
        Geometry::Mesh(view) => view.skin.clone(),
        _ => None,
    };
    Ok(SourcePrim {
        position: input.position,
        rotation: input.rotation,
        scale: input.scale,
        faces,
        skin,
    })
}

fn volume_faces(
    mesh: aurora_prim::VolumeMesh,
    te: &dyn Fn(usize) -> TextureFace,
    pbr: &dyn Fn(usize) -> Option<Arc<Pbr>>,
) -> Vec<SourceFace> {
    mesh.faces
        .into_iter()
        .enumerate()
        .map(|(i, f)| SourceFace {
            positions: f.positions,
            normals: f.normals,
            uvs: f.uvs,
            indices: f.indices.into_iter().map(u32::from).collect(),
            te: te(i),
            pbr: pbr(i),
            ..Default::default()
        })
        .collect()
}

#[cfg(test)]
fn lamp_root() -> (World, Scene, usize) {
    use crate::demo::object_export as lamp;
    use crate::scene::avatar::AvatarLibrary;

    let mut world = World::new(Arc::new(AvatarLibrary::load()));
    world.main_region = Some(crate::demo::HANDLE);
    for event in lamp::events(Vec3::ZERO) {
        world.apply(event);
    }
    let scene = Scene::new(std::env::temp_dir(), world.avatar_lib.clone());
    let idx = world.objects.index_of_uuid(&lamp::id(lamp::ROOT)).unwrap();
    (world, scene, idx)
}

#[test]
fn a_reused_local_key_cannot_replace_the_object_offered_before_save() {
    let (mut world, _, idx) = lamp_root();
    let targets = prims_of(&BuildTool::default(), &world, idx);
    let root = &targets[0];
    let original = root.resolve(&world).unwrap().full_id;
    world.objects.get_mut(idx).unwrap().full_id = Uuid::new_v4();
    assert!(root.resolve(&world).is_none());
    assert!(targets.iter().skip(1).any(|t| t.resolve(&world).is_some()));
    world.objects.get_mut(idx).unwrap().full_id = original;
    assert_eq!(root.resolve(&world).unwrap().full_id, original);
}

#[test]
fn a_mesh_waits_for_its_header_and_checks_the_creator_again_when_gathered() {
    use crate::world::inventory::actions::ExportGrid;
    use aurora_prim::params::{LL_SCULPT_TYPE_MESH, SculptParams};

    let (mut world, mut scene, idx) = lamp_root();
    let (me, id) = (Uuid::new_v4(), Uuid::new_v4());
    world.objects.get_mut(idx).unwrap().volume.sculpt = Some(SculptParams {
        texture: id,
        sculpt_type: LL_SCULPT_TYPE_MESH,
    });
    let prim = world.objects.get(idx).unwrap();
    let props = |object_id| {
        Some(ObjectProps {
            object_id,
            full: true,
            creator_id: me,
            owner_id: me,
            ..Default::default()
        })
    };
    let sl = Context::new(me, ExportGrid::SecondLife, &world.inventory, &Default::default());
    let os = Context::new(
        me,
        ExportGrid::OpenSim { export_supported: false },
        &world.inventory,
        &Default::default(),
    );
    let check = |scene: &Scene, cx: &Context| facts(prim, scene, &props, cx, |_| unreachable!()).unwrap();
    assert_eq!(check(&scene, &sl), Err(Waiting::Mesh));
    assert!(super::rights::prim(&os, &check(&scene, &os).unwrap()));
    scene.meshes.insert_demo_unavailable(id);
    assert!(!super::rights::prim(&sl, &check(&scene, &sl).unwrap()));

    // The local mesh fixture lets us replace the header under the same id.
    scene.meshes.insert_demo_static(id);
    let install = |scene: &mut Scene, creator| {
        let mut header = scene.meshes.view(&id).unwrap().header;
        header.creator = creator;
        scene.meshes.insert_local(id, Arc::new(vec![0]), header, None);
    };
    install(&mut scene, me);
    assert!(super::rights::prim(&sl, &check(&scene, &sl).unwrap()));
    let selected = Selection::new(prim, None, Some(me));
    let now = Instant::now();
    assert!(input(&world, &mut scene, &selected, false, now).is_ok());
    install(&mut scene, Uuid::new_v4());
    assert!(matches!(input(&world, &mut scene, &selected, false, now), Err(Waiting::Mesh)));
    let any = Selection::new(prim, None, None);
    assert!(input(&world, &mut scene, &any, false, now).is_ok());

    // A rigged mesh whose skin block is not held: only a file with the
    // rigging (glTF) waits for it.
    assert!(input(&world, &mut scene, &any, true, now).is_ok(), "not rigged");
    let mut header = scene.meshes.view(&id).unwrap().header;
    header.skin = Some((0, 1));
    scene.meshes.insert_local(id, Arc::new(vec![0]), header, None);
    assert!(input(&world, &mut scene, &any, false, now).is_ok());
    assert!(matches!(input(&world, &mut scene, &any, true, now), Err(Waiting::Mesh)));
}

#[test]
fn an_unreadable_mesh_or_spilled_sculpt_fails_only_its_own_input() {
    let (world, mut scene, idx) = lamp_root();
    let selected = Selection::new(world.objects.get(idx).unwrap(), None, None);
    let id = Uuid::new_v4();
    scene.meshes.insert_demo_static(id);
    let header = scene.meshes.view(&id).unwrap().header;
    scene.meshes.insert_local(id, Arc::new(vec![0]), header, None);
    let mesh = Geometry::Mesh(scene.meshes.view(&id).unwrap());
    let storage = super::storage::Storage::disk_only();
    let map = Arc::new(UploadedSculpt {
        width: 2,
        height: 2,
        components: 3,
        pixels: storage.store(Arc::new(vec![42; 12])).unwrap(),
    });
    storage.truncate_spill();

    // Both the parallel and the dedicated disk path must preserve the order.
    let mut prim = || input(&world, &mut scene, &selected, false, Instant::now()).unwrap();
    for geometry in [mesh, Geometry::Uploaded(selected.volume, map)] {
        let first = prim();
        let broken = PrimInput { geometry, ..prim() };
        let mut last = prim();
        last.position += Vec3::X;
        let results = generate_all(vec![first, broken, last]);
        let [Ok(first), Err(_), Ok(last)] = results.as_slice() else {
            panic!("expected one error in input order");
        };
        assert_eq!(last.position, first.position + Vec3::X);
    }
}

#[test]
fn a_face_changed_after_verification_keeps_its_checked_texture_and_parameters() {
    let (mut world, mut scene, idx) = lamp_root();
    let prim = world.objects.get_mut(idx).unwrap();
    let selected = Selection::new(prim, None, None);
    let checked: Vec<_> = selected.faces().copied().collect();
    assert_eq!(checked.len(), 6);
    let live = &mut Arc::make_mut(prim.te.as_mut().unwrap()).faces[0];
    live.texture = Uuid::new_v4();
    live.scale_s = 0.25;
    live.color = [0.5; 4];
    assert_ne!(checked[0].texture, live.texture);

    let gathered = input(&world, &mut scene, &selected, false, Instant::now()).unwrap();
    assert_eq!(gathered.faces, checked);
    let exported = generate(gathered).unwrap();
    assert_eq!(exported.faces[0].te, checked[0]);
}

#[test]
fn hollowing_or_filling_a_verified_box_keeps_its_shape_and_face_entries_together() {
    let (mut world, mut scene, idx) = lamp_root();
    for (before, after, count) in [(0.0, 0.5, 6), (0.5, 0.0, 7)] {
        let prim = world.objects.get_mut(idx).unwrap();
        prim.volume.profile.hollow = before;
        let selected = Selection::new(prim, None, None);
        assert_eq!(selected.faces().count(), count);

        prim.volume.profile.hollow = after;
        assert_ne!(aurora_prim::volume::num_faces(&prim.volume), count);
        let gathered = input(&world, &mut scene, &selected, false, Instant::now()).unwrap();
        let exported = generate(gathered).unwrap();
        assert_eq!(exported.faces.len(), count);
        assert!(exported.faces.iter().map(|face| &face.te).eq(selected.faces()));
    }
}

#[test]
fn a_face_arriving_after_verification_cannot_supply_a_new_texture() {
    let (mut world, mut scene, idx) = lamp_root();
    let prim = world.objects.get_mut(idx).unwrap();
    let live = prim.te.take().unwrap();
    let selected = Selection::new(prim, None, None);
    assert!(selected.faces().next().is_none());
    prim.te = Some(live);

    let gathered = input(&world, &mut scene, &selected, false, Instant::now()).unwrap();
    assert_eq!(generate(gathered).unwrap().faces[0].te, TextureFace::default());
}

#[test]
fn sculpt_input_uses_the_checked_pixels_and_rejects_a_changed_map() {
    use crate::scene::{jobs::AlphaKind, textures::texture_result};
    use aurora_prim::params::{LL_SCULPT_TYPE_PLANE, SculptParams};

    let (mut world, mut scene, idx) = lamp_root();
    let prim = world.objects.get_mut(idx).unwrap();
    let map = SculptParams {
        texture: Uuid::from_u128(17),
        sculpt_type: LL_SCULPT_TYPE_PLANE,
    };
    prim.volume.sculpt = Some(map);
    let pixels = |value| {
        Arc::new(SculptMap {
            width: 2,
            height: 2,
            components: 3,
            pixels: vec![value; 12],
        })
    };
    let storage = super::storage::Storage::disk_only();
    let checked = Arc::new(UploadedSculpt {
        width: 2,
        height: 2,
        components: 3,
        pixels: storage.store(Arc::new(vec![42; 12])).unwrap(),
    });
    let selected = Selection::new(prim, Some(checked.clone()), None);

    // The renderer holds different pixels for the same asset.
    scene.textures.test_used(map.texture, 1, Some(0));
    scene.textures.on_job(texture_result(
        map.texture,
        0,
        Vec::new(),
        (AlphaKind::Opaque, false),
        Some(pixels(99)),
        None,
    ));
    let now = Instant::now();
    let gathered = input(&world, &mut scene, &selected, false, now).unwrap();
    assert!(matches!(&gathered.geometry, Geometry::Uploaded(_, pixels) if Arc::ptr_eq(pixels, &checked)));
    assert!(matches!(generate_all(vec![gathered]).as_slice(), [Ok(_)]));

    world.objects.get_mut(idx).unwrap().volume.sculpt = Some(SculptParams {
        texture: Uuid::from_u128(18),
        ..map
    });
    assert!(matches!(input(&world, &mut scene, &selected, false, now), Err(Waiting::Properties)));

    // The first part of a map gives no shape to a file: its rest is waited for.
    let other = Uuid::from_u128(18);
    let selected = Selection::new(world.objects.get(idx).unwrap(), None, None);
    scene.textures.test_used(other, 1, Some(2));
    scene.textures.test_sculpt_part(other);
    assert!(scene.textures.sculpt_part(&other).is_some());
    assert!(matches!(input(&world, &mut scene, &selected, false, now), Err(Waiting::Sculpt)));
}

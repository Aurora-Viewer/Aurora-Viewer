use super::layout::{self, Bounds};
use super::{Group, Input, Place, Standing, Steady};
use glam::{Mat4, Vec3};
use std::sync::Arc;

fn cube(center: Vec3, size: f32) -> Bounds {
    let h = Vec3::splat(size / 2.0);
    Bounds {
        lo: center - h,
        hi: center + h,
    }
}

fn moved(b: &Bounds, by: Vec3) -> Bounds {
    Bounds {
        lo: b.lo + by,
        hi: b.hi + by,
    }
}

fn apart(boxes: &[Bounds], moves: &[Vec3]) {
    let moved: Vec<Bounds> = boxes.iter().zip(moves).map(|(b, m)| moved(b, *m)).collect();
    for (i, a) in moved.iter().enumerate() {
        for b in &moved[i + 1..] {
            let over = (a.hi.min(b.hi) - a.lo.max(b.lo)).min_element();
            assert!(over <= 1e-4, "{a:?} over {b:?}");
        }
    }
}

#[test]
fn objects_of_the_world_stand_side_by_side_on_the_same_ground() {
    let boxes = [
        cube(Vec3::new(3.0, 8.0, 20.0), 2.0),
        cube(Vec3::ZERO, 0.5),
        cube(Vec3::new(-4.0, 1.0, 1.0), 4.0),
    ];
    let moves = layout::side_by_side(&boxes);
    apart(&boxes, &moves);
    for (b, m) in boxes.iter().zip(&moves) {
        assert!(moved(b, *m).lo.z.abs() < 1e-4);
    }
    assert!(layout::side_by_side(&[]).is_empty());
}

#[test]
fn a_ray_finds_a_box_in_front_of_it_only() {
    let b = cube(Vec3::new(5.0, 0.0, 0.0), 2.0);
    let hit = b.hit(Vec3::ZERO, Vec3::X).expect("in front");
    assert!((hit - 4.0).abs() < 1e-4);
    assert!(b.hit(Vec3::ZERO, -Vec3::X).is_none());
    assert!(b.hit(Vec3::ZERO, Vec3::Y).is_none());
    assert_eq!(b.hit(Vec3::new(5.0, 0.0, 0.0), Vec3::X), Some(0.0), "from inside");
    assert!(Bounds::default().empty());
}

/// The wolf's outfit to show, before it is made.
fn worn_input() -> (crate::world::World, Input) {
    let mut world = crate::world::World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
    for event in crate::demo::events() {
        world.apply(event);
    }
    let wearer = world.objects.index_of_uuid(&crate::demo::DEMO_LOUP).expect("the wolf");
    let key = world.objects.get(wearer).expect("avatar").key;
    let groups: Vec<Group> = world
        .objects
        .children_of(&key)
        .iter()
        .filter_map(|i| Some((*i, world.objects.get(*i)?)))
        .filter(|(_, o)| !o.is_avatar())
        .map(|(i, o)| Group {
            root: o.full_id,
            prims: crate::build::family(&world, i),
        })
        .collect();
    let scene = crate::scene::Scene::new(
        std::env::temp_dir().join(format!("aurora-stage-{}", uuid::Uuid::new_v4())),
        world.avatar_lib.clone(),
    );
    let input = Input::capture(&world, &scene, &groups, Place::Worn(wearer));
    (world, input)
}

/// What an avatar of the demo wears, as a model.
fn worn_model() -> (crate::world::World, super::StageModel) {
    let (world, input) = worn_input();
    let model = input.prepare(&world.avatar_lib, None).model.expect("something worn");
    (world, model)
}

/// What came of a sculpt's map shows until the whole of it does, and a model is
/// made once of each.
#[test]
fn a_sculpt_is_made_again_for_another_map_only() {
    use crate::scene::jobs::{AlphaKind, JobResult, SculptMap};
    use aurora_prim::{params::*, te::BLANK_TEXTURE};
    let mut world = crate::world::World::new(Arc::new(crate::scene::avatar::AvatarLibrary::load()));
    let mut scene = crate::scene::Scene::new(Default::default(), world.avatar_lib.clone());
    let mut look = |scene: &crate::scene::Scene, texture| {
        let mut update = crate::demo::action_avatar(false);
        update.pcode = LL_PCODE_VOLUME;
        update.volume.path.curve_type = LL_PCODE_PATH_CIRCLE;
        update.volume.profile.curve_type = LL_PCODE_PROFILE_CIRCLE;
        update.volume.sculpt = Some(SculptParams {
            texture,
            sculpt_type: LL_SCULPT_TYPE_PLANE,
        });
        let root = update.full_id;
        let prims = vec![world.objects.upsert(1, update)];
        let groups = [Group { root, prims }];
        let [input, again] = [(); 2].map(|()| Input::capture(&world, scene, &groups, Place::World));
        assert_eq!(input.key, again.key, "{texture}");
        (input.key, input.prepare(&world.avatar_lib, None).model.is_some())
    };
    // (the viewer paints this one itself)
    assert!(look(&scene, BLANK_TEXTURE).1);
    let texture = uuid::Uuid::from_u128(587);
    scene.textures.test_used(texture, 1, Some(2));
    let mut came = |whole| {
        let map = SculptMap {
            width: 16,
            height: 16,
            components: 3,
            pixels: (0..=255u8).flat_map(|i| [i % 16 * 17, i / 16 * 17, i]).collect(),
        };
        scene.textures.on_job(JobResult::Texture {
            id: texture,
            discard: if whole { 0 } else { 2 },
            from: if whole { usize::MAX } else { 600 },
            mips: Vec::new(),
            staged: None,
            alpha: AlphaKind::Opaque,
            alpha_channel: false,
            pick_mask: None,
            sculpt: Some((Arc::new(map), whole)),
        });
        look(&scene, texture)
    };
    let [part, whole] = [came(false), came(true)];
    assert!(part.1 && whole.1 && part.0 != whole.0);
}

/// The import window's rigged mesh, worn on the stage after the outfit
/// (`Extra`): a group of its own that follows the wearer's joints its skin
/// names, its guides left out.
#[test]
fn an_extra_rigged_mesh_is_worn_on_the_wearers_joints() {
    use aurora_render::preview::{Guide, Material, Model, Part, Skin, Vertex};
    let (world, mut input) = worn_input();
    let rig = &world.avatar_lib.rig;
    let head = rig.names["mHead"];
    let vertex = |x: f32, y: f32, z: f32| Vertex {
        position: [x, y, z],
        normal: [0.0, 0.0, 1.0],
        uv: [0.0; 2],
        joints: [0; 4],
        weights: [1.0, 0.0, 0.0, 0.0],
    };
    let skin = Arc::new(Skin {
        joints: vec![head],
        inverse_bind: vec![rig.default_world_inv[head]],
        rest: vec![Mat4::IDENTITY],
    });
    let at = rig.default_world_inv[head].inverse().w_axis.truncate();
    let part = |guide: Option<Guide>| Part {
        diagnostic: false,
        guide,
        vertices: vec![
            vertex(at.x - 0.1, at.y, at.z),
            vertex(at.x + 0.1, at.y, at.z),
            vertex(at.x, at.y + 0.1, at.z),
        ]
        .into(),
        indices: vec![0, 1, 2].into(),
        textures: std::array::from_fn(|_| None),
        material: Material::default(),
        skin: Some(skin.clone()),
    };
    let guide = Guide {
        color: 0,
        lines: true,
        on_top: true,
    };
    let id = uuid::Uuid::new_v4();
    input.extra = Some(super::Extra {
        id,
        model: Arc::new(Model {
            parts: vec![part(None), part(Some(guide))],
            center: Vec3::ZERO,
            radius: 1.0,
        }),
    });
    let model = input.prepare(&world.avatar_lib, None).model.expect("worn");
    let group = model.groups.iter().position(|g| g.root == id).expect("a group of its own");
    // a piece the file left unrigged stands still, where it is drawn
    let (_, mut loose) = worn_input();
    let mut unrigged = part(None);
    unrigged.skin = None;
    loose.extra = Some(super::Extra {
        id,
        model: Arc::new(Model {
            parts: vec![part(None), unrigged],
            center: Vec3::ZERO,
            radius: 1.0,
        }),
    });
    let both = loose.prepare(&world.avatar_lib, None).model.expect("worn");
    let unit = both.units.iter().find(|u| u.id == id).expect("the mesh");
    let drawn = both.model.parts.len() - model.model.parts.len();
    assert_eq!(drawn, 1, "the unrigged piece too: {unit:?}", unit = unit.id);
    assert_eq!(group, model.groups.len() - 1, "after the outfit");
    let units: Vec<_> = model.units.iter().filter(|u| u.group == group).collect();
    assert_eq!(units.len(), 1);
    assert_eq!(units[0].id, id);
    let drawn = model.model.parts.iter().filter(|p| p.guide.is_some()).count();
    assert_eq!(drawn, 0, "its guides stay the import preview's own");
    // it follows the head as the wearer moves it, and only the head
    let rest = super::build::rest(&world.avatar_lib, &[], None);
    let center = |joints: &[Mat4]| model.frame(Some((group, 1.0)), &model.bones(joints)).center;
    let still = center(&rest);
    let mut moved = rest.clone();
    moved[head] = Mat4::from_translation(Vec3::new(0.0, 0.0, 0.5)) * moved[head];
    assert!((center(&moved) - still - Vec3::new(0.0, 0.0, 0.5)).length() < 0.001);
    let mut other = rest.clone();
    other[rig.pelvis] = Mat4::from_translation(Vec3::new(0.0, 0.0, 0.5)) * other[rig.pelvis];
    assert!((center(&other) - still).length() < 0.001, "the pelvis alone does not move it");
}

/// Limbs, tails and small sways never move the picture; a body that leaves its
/// place does.
#[test]
fn a_moving_avatar_does_not_glide_in_the_view() {
    let (world, model) = worn_model();
    let rest = super::build::rest(&world.avatar_lib, &[], None);
    let pelvis = world.avatar_lib.rig.pelvis;
    let moved = |by: Vec3, sway: f32| -> Vec<Mat4> {
        rest.iter()
            .enumerate()
            .map(|(joint, m)| {
                // all but the body sways, up to several metres
                let sway = if joint == pelvis { 0.0 } else { sway };
                Mat4::from_translation(by + Vec3::Y * sway) * *m
            })
            .collect()
    };
    let bounds = |joints: &[Mat4]| model.bounds(&model.bones(joints));
    let start = Steady::of(&bounds(&rest), model.body(&rest));
    for sway in [0.05, 0.4, 2.0, -2.0] {
        let joints = moved(Vec3::ZERO, sway);
        let mut steady = start;
        steady.follow(&bounds(&joints), model.body(&joints), 1.0);
        assert_eq!(steady.frame.center, start.frame.center, "swaying by {sway}");
        assert_eq!(steady.frame.radius, start.frame.radius, "swaying by {sway}");
    }
    let joints = moved(Vec3::Y * 5.0, 0.0);
    let mut steady = start;
    steady.follow(&bounds(&joints), model.body(&joints), 1.0);
    let away = steady.frame.center.y - start.frame.center.y;
    assert!(away > 3.0 && away < 5.0, "a body elsewhere is followed: {away}");
}

/// An upright figure's frame stays still while it sits or walks, and goes with
/// a body an animation moved away: the view would turn about an empty spot and
/// its reset show nothing (the import window's preview, 2026-12-21).
#[test]
fn an_upright_figure_moved_away_is_framed_again() {
    let (world, model) = worn_model();
    let rest: Vec<Mat4> = world.avatar_lib.rig.default_world_inv.iter().map(|m| m.inverse()).collect();
    let shown = |by: Vec3| {
        let joints: Vec<Mat4> = rest.iter().map(|m| Mat4::from_translation(by) * *m).collect();
        (model.bounds(&model.bones(&joints)), model.body(&joints))
    };
    let (bounds, body) = shown(Vec3::ZERO);
    let start = Steady::upright(None, &bounds, body, 1.0);
    let radius = start.frame.radius;
    let (bounds, body) = shown(Vec3::NEG_Z * radius * 0.45);
    assert_eq!(
        Steady::upright(Some(start), &bounds, body, 1.0),
        start,
        "a lowered hip: the picture holds still"
    );
    for away in [Vec3::NEG_Z, Vec3::Z, Vec3::X] {
        let by = away * radius * 3.0;
        let (bounds, body) = shown(by);
        let frame = Steady::upright(Some(start), &bounds, body, 1.0).frame;
        assert!(
            frame.center.distance(start.frame.center + by) < 1e-3,
            "moved by {by}: in the middle again, not {}",
            frame.center
        );
    }
    // it glides there, and holds still again once there
    let by = Vec3::X * radius * 3.0;
    let (bounds, body) = shown(by);
    let first = Steady::upright(Some(start), &bounds, body, 0.1);
    let moved = first.frame.center.distance(start.frame.center);
    assert!(first.gliding() && moved > 0.0 && moved < radius, "no jump: {moved}");
    let mut steady = first;
    for _ in 0..80 {
        steady = Steady::upright(Some(steady), &bounds, body, 0.1);
    }
    assert!(!steady.gliding());
    assert!(steady.frame.center.distance(start.frame.center + by) < radius * 0.1);
}

/// A worn animesh follows the joints of its own skeleton, from the place of its
/// attachment; on the ground too.
#[test]
fn an_animesh_stands_on_its_own_skeleton() {
    for (local, worn) in [(9203, true), (9200, false)] {
        let mut world = crate::world::World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        for event in crate::demo::events().into_iter().chain(crate::demo::animesh_events()) {
            world.apply(event);
        }
        let root = world.objects.iter().find(|(_, o)| o.key.local_id == local).expect("animesh").0;
        let group = Group {
            root: world.objects.get(root).expect("root").full_id,
            prims: crate::build::family(&world, root),
        };
        let mut scene = crate::scene::Scene::new(
            std::env::temp_dir().join(format!("aurora-stage-{}", uuid::Uuid::new_v4())),
            world.avatar_lib.clone(),
        );
        // a head, rigged to mHead
        let mesh = crate::shape_editor::demo::asset(&world.avatar_lib, true).expect("head");
        scene
            .meshes
            .insert_local(crate::demo::ANIMESH_MESH, mesh.data, mesh.header, mesh.skin);
        let wearer = worn
            .then(|| world.objects.parent_of(world.objects.get(root).expect("root")))
            .flatten();
        assert_eq!(wearer.is_some(), worn);
        let place = wearer.map_or(Place::World, Place::Worn);
        let input = Input::capture(&world, &scene, std::slice::from_ref(&group), place);
        let model = input.prepare(&world.avatar_lib, None).model.expect("the head");
        let own: Vec<(uuid::Uuid, Vec<Mat4>)> = model.own().map(|(id, still)| (*id, still.to_vec())).collect();
        assert_eq!(own.len(), 1);
        assert_eq!(own[0].0, group.root);
        let rest = super::build::rest(&world.avatar_lib, &[], None);
        let middle = |skeleton: &[Mat4]| model.bounds(&model.bones(skeleton)).center();
        let mut joints = rest.clone();
        joints.extend(&own[0].1);
        let start = middle(&joints);
        assert!((middle(&rest) - start).length() < 1e-4, "at rest without its joints");
        let by = Mat4::from_translation(Vec3::Z * 0.5);
        let head = world.avatar_lib.rig.names["mHead"];
        // the wearer's head: not its own
        let mut other = joints.clone();
        other[head] = by * other[head];
        assert!((middle(&other) - start).length() < 1e-4, "not on the wearer's skeleton");
        other = joints.clone();
        other[rest.len() + head] = by * other[rest.len() + head];
        let moved = middle(&other) - start;
        assert!((moved.length() - 0.5).abs() < 1e-3, "on its own: {moved}");
        if worn {
            // the hand that holds it
            other = joints
                .iter()
                .enumerate()
                .map(|(j, m)| if j < rest.len() { by * *m } else { *m })
                .collect();
            assert!((middle(&other) - start - Vec3::Z * 0.5).length() < 1e-3, "held by the wearer");
        }
    }
}

/// The parts of the avatar's own body show unless a bake hides them.
#[test]
fn the_avatars_own_eyes_show_until_a_bake_hides_them() {
    let mut world = crate::world::World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
    for event in crate::demo::events() {
        world.apply(event);
    }
    let scene = crate::scene::Scene::new(
        std::env::temp_dir().join(format!("aurora-stage-{}", uuid::Uuid::new_v4())),
        world.avatar_lib.clone(),
    );
    let wearer = world.objects.index_of_uuid(&world.agent_id).expect("avatar");
    let names = |world: &crate::world::World| -> Vec<&'static str> {
        super::own::body_parts(world, &scene, wearer)
            .into_iter()
            .map(|(i, _)| world.avatar_lib.parts[i].name)
            .collect()
    };
    assert!(names(&world).contains(&"eye_left"));
    world.preview_bakes([(11, crate::scene::avatar::IMG_INVISIBLE)].into());
    assert!(!names(&world).iter().any(|n| n.starts_with("eye_")));
    for part in [0, 1] {
        let faces = super::own::body_faces(&world.avatar_lib, &[part], &[]);
        assert!(faces[0].0.iter().all(|v| {
            let sum: f32 = v.weights.iter().sum();
            (sum - 1.0).abs() < 0.01 && v.joints.iter().all(|j| *j as usize <= world.avatar_lib.rig.len())
        }));
    }
}

/// A ray finds the prim it meets whatever the bones do, in their own space.
#[test]
fn picking_follows_the_bones() {
    let (world, model) = worn_model();
    let standing = Standing::default();
    for shift in [Vec3::ZERO, Vec3::new(0.4, -0.7, 0.2)] {
        let joints: Vec<Mat4> = super::build::rest(&world.avatar_lib, &[], None)
            .into_iter()
            .map(|m| Mat4::from_translation(shift) * m)
            .collect();
        let bones = model.bones(&joints);
        let frame = model.frame(None, &bones);
        for unit in &model.units {
            // the middle of the unit, looked at from far in front
            let group = model.groups[unit.group].root;
            let at = model
                .frame(model.groups.iter().position(|g| g.root == group).map(|g| (g, 1.0)), &bones)
                .center;
            let target = (at - frame.center) / frame.radius;
            let from = target + Vec3::X * 5.0;
            let hit = model.pick(standing, &frame, &bones, from, Vec3::NEG_X);
            assert!(hit.is_some(), "{group}: something is there");
        }
        assert!(
            model
                .pick(standing, &frame, &bones, Vec3::new(5.0, 40.0, 0.0), Vec3::NEG_X)
                .is_none()
        );
    }
}

/// A stage made with one import row's mesh is shown for that row alone.
#[test]
fn a_stage_is_shown_only_for_the_extra_it_was_made_with() {
    let (world, model) = worn_model();
    let scene = crate::scene::Scene::new(
        std::env::temp_dir().join(format!("aurora-stage-{}", uuid::Uuid::new_v4())),
        world.avatar_lib.clone(),
    );
    let (row, other) = (uuid::Uuid::new_v4(), uuid::Uuid::new_v4());
    let mut stage = super::Stage::default();
    (stage.asked, stage.extra_asked) = (Some(5), Some(row));
    let made = super::Prepared {
        model: Some(model),
        gone: Vec::new(),
    };
    stage.tx.send((5, made)).expect("the stage listens");
    assert!(!stage.shows(Some(row)), "still being made");
    let now = std::time::Instant::now();
    stage.update(&world, &scene, &[], |_| None, Place::World, &egui::Context::default(), now);
    assert!(stage.shows(Some(row)));
    assert!(
        !stage.shows(Some(other)) && !stage.shows(None),
        "not for another row nor an animation"
    );
    stage.clear(&scene);
    assert!(!stage.shows(Some(row)) && !stage.shows(None));
}

/// Closing or hiding the window keeps no model that was still on its way.
#[test]
fn a_model_on_its_way_is_not_kept_once_the_window_goes() {
    let lib = std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load());
    let scene = crate::scene::Scene::new(Default::default(), lib);
    let mut stage = super::Stage::default();
    let job = stage.tx.clone();
    assert!(job.send((1, None)).is_ok());
    stage.clear(&scene);
    assert!(stage.rx.try_recv().is_err(), "the waiting result is not kept");
    // the channel is freed off the main thread: then a late result finds no one
    let until = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while job.send((2, None)).is_ok() {
        assert!(std::time::Instant::now() < until, "a late result is still taken");
        std::thread::yield_now();
    }
}

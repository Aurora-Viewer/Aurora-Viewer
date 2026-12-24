//! Grid snap of the move handles: the prim the Object tab shows lands on a
//! grid step, even when the gizmo sits on a linkset's bounding-box centre.

use super::*;
use crate::scene::Scene;

const ROOT: u32 = 99620;
const CHILD: u32 = 99621;
const OTHER: u32 = 99622;

fn world() -> World {
    let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
    for ev in crate::demo::events() {
        world.apply(ev);
    }
    for ev in crate::demo::face_selection_events(false) {
        world.apply(ev);
    }
    world
}

fn idx(world: &World, id: u32) -> usize {
    world.objects.index_of_uuid(&crate::demo::action_id(id)).expect("demo prim")
}

fn key(world: &World, id: u32) -> ObjKey {
    world.objects.get(idx(world, id)).unwrap().key
}

fn edit_pos(world: &World, id: u32) -> Vec3 {
    Scene::object_edit_pivot(world, idx(world, id), Instant::now()).unwrap().as_vec3()
}

fn tab_pos(world: &World, id: u32) -> Vec3 {
    let key = world.objects.get(idx(world, id)).unwrap().key;
    edit_pos(world, id) - world.region_offset(key.region).unwrap()
}

fn camera(at: Vec3) -> Cam {
    let eye = at + Vec3::new(6.0, -8.0, 5.0);
    let fov = 60f32.to_radians();
    let projection = glam::camera::rh::proj::directx::perspective_infinite_reverse(fov, 1280.0 / 720.0, 0.01);
    Cam::new(
        eye,
        at,
        projection * glam::camera::rh::view::look_at_mat4(eye, at, Vec3::Z),
        fov,
        1280.0,
        720.0,
        1.0,
    )
}

fn settings(actual_root: bool, linked: bool, grid_mode: u8) -> BuildSettings {
    BuildSettings {
        snap: true,
        object_snap: false,
        actual_root,
        edit_linked: linked,
        grid_mode,
        grid_resolution: 1.0,
        grid_sub_unit: false,
        ..Default::default()
    }
}

fn grab(manip: &mut Manip, world: &mut World, s: &BuildSettings, cam: &Cam, sel: &[ObjKey], linked: bool, part: Part) -> (f32, f32) {
    let now = Instant::now();
    let f = frame(world, s, sel, linked, now, manip.grid_ref.as_ref()).expect("frame");
    let g = f.grid.rotation;
    let len = arrow_length(cam, &f, f.pivot);
    let points: Vec<(f32, f32)> = match part {
        Part::Arrow(i) => [0.9, 0.75, 1.0, 0.6]
            .iter()
            .filter_map(|k| cam.project_px(f.pivot + g * unit(i) * len * k))
            .collect(),
        Part::Plane(i) => {
            let q = plane_handles(cam, &f)[i].expect("plane handle");
            let p = q[0].lerp(q[2], 0.5);
            vec![(p.x * cam.ppp, p.y * cam.ppp)]
        }
        _ => unreachable!("move handles only"),
    };
    let cursor = points
        .into_iter()
        .find(|c| manip.pick(cam, &f, EditMode::Move, *c) == Some(part))
        .expect("visible handle");
    assert!(manip.try_grab(world, s, cam, sel, linked, EditMode::Move, cursor, now));
    assert_eq!(manip.drag.as_ref().map(|d| d.part), Some(part));
    cursor
}

fn drag(manip: &mut Manip, world: &mut World, s: &BuildSettings, cam: &Cam, sel: &[ObjKey], linked: bool, cursor: (f32, f32)) {
    let mut out = Vec::new();
    manip.update(
        world,
        s,
        cam,
        sel,
        linked,
        EditMode::Move,
        cursor,
        false,
        Mods::default(),
        Instant::now(),
        &mut out,
        None,
    );
}

fn on_step(value: f32, unit: f32) -> bool {
    let n = value / unit;
    (n - n.round()).abs() < 2e-3
}

fn assert_on_grid(pos: Vec3, grid: Grid, axes: &[usize]) {
    let local = grid.rotation.inverse() * (pos - grid.origin);
    for &k in axes {
        let unit = grid.scale[k];
        assert!(
            on_step(local[k], unit),
            "axis {k} of {pos:?} (local {local:?}) is not on a {unit} step"
        );
    }
}

/// Offset the child so the linkset centre is not on the same X as the root,
/// and park the root off the 1 m world grid.
fn offset_linkset(world: &mut World) {
    world.objects.get_mut(idx(world, ROOT)).unwrap().position.x = 10.134;
    world.objects.get_mut(idx(world, CHILD)).unwrap().position.x = 0.4;
}

fn with_grid_ref(s: &BuildSettings, pivot: Vec3) -> Manip {
    Manip {
        grid_ref: (s.grid_mode == 2).then_some(Bounds {
            center: pivot + Vec3::new(3.0, 1.0, 0.5),
            rotation: Quat::from_rotation_z(0.4),
            half: Vec3::splat(1.0),
        }),
        ..Default::default()
    }
}

fn arrow_cursor(cam: &Cam, manip: &Manip, extra: f32) -> (f32, f32) {
    let d = manip.drag.as_ref().unwrap();
    let current = (d.snap_point - d.grid.origin).dot(d.axis);
    let target_along = current + extra;
    let pivot_along = (d.pivot - d.grid.origin).dot(d.axis);
    let mouse = d.pivot + d.axis * (target_along - pivot_along) + d.snap_axis * (d.snap_offset + 0.5);
    cam.project_px(mouse).expect("arrow snap cursor")
}

fn plane_cursor(cam: &Cam, manip: &Manip, extra: Vec3) -> (f32, f32) {
    let d = manip.drag.as_ref().unwrap();
    let mouse = d.pivot + extra;
    let p = cam.project_px(mouse).expect("plane snap cursor");
    let offset = plane_cursor_offset(&d.camera, d.pivot, d.start_cursor);
    (p.0 + offset.0, p.1 + offset.1)
}

fn drag_arrow(world: &mut World, s: &BuildSettings, sel: &[ObjKey], linked: bool, axis: usize, extra: f32) -> Grid {
    let pivot = frame(world, s, sel, linked, Instant::now(), None).unwrap().pivot;
    let cam = camera(pivot);
    let mut manip = with_grid_ref(s, pivot);
    grab(&mut manip, world, s, &cam, sel, linked, Part::Arrow(axis));
    let grid = manip.drag.as_ref().unwrap().grid;
    let cursor = arrow_cursor(&cam, &manip, extra);
    drag(&mut manip, world, s, &cam, sel, linked, cursor);
    assert!(manip.drag.as_ref().unwrap().in_snap, "arrow drag entered grid snap");
    grid
}

fn drag_plane(world: &mut World, s: &BuildSettings, sel: &[ObjKey], linked: bool, plane: usize, extra: Vec3) -> Grid {
    let pivot = frame(world, s, sel, linked, Instant::now(), None).unwrap().pivot;
    let cam = camera(pivot);
    let mut manip = with_grid_ref(s, pivot);
    grab(&mut manip, world, s, &cam, sel, linked, Part::Plane(plane));
    let grid = manip.drag.as_ref().unwrap().grid;
    let cursor = plane_cursor(&cam, &manip, extra);
    drag(&mut manip, world, s, &cam, sel, linked, cursor);
    assert!(manip.drag.as_ref().unwrap().in_snap, "plane drag entered grid snap");
    grid
}

#[test]
fn linkset_arrow_snap_lands_the_root_on_the_world_grid() {
    for axis in 0..3 {
        let mut w = world();
        offset_linkset(&mut w);
        let s = settings(false, false, 0);
        let sel = [key(&w, ROOT)];
        let child_local = w.objects.get(idx(&w, CHILD)).unwrap().position;
        let start = tab_pos(&w, ROOT);
        assert!(!on_step(start.x, 1.0), "root starts off the grid");
        let extra = if axis == 0 { 12.2 - start.x } else { 2.2 };
        let grid = drag_arrow(&mut w, &s, &sel, false, axis, extra);
        let root = tab_pos(&w, ROOT);
        assert_on_grid(edit_pos(&w, ROOT), grid, &[axis]);
        assert!(on_step(root[axis], 1.0), "root axis {axis} = {}", root[axis]);
        if axis == 0 {
            assert!((root.x - 12.0).abs() < 2e-3, "root X landed on 12.000, got {}", root.x);
        }
        assert_eq!(w.objects.get(idx(&w, CHILD)).unwrap().position, child_local);
        let f = frame(&w, &s, &sel, false, Instant::now(), None).unwrap();
        assert!(
            (f.bounds.center.x - edit_pos(&w, ROOT).x).abs() > 0.05,
            "the gizmo centre stays offset from the root"
        );
    }
}

#[test]
fn linkset_plane_snap_lands_the_root_on_both_world_axes() {
    let mut w = world();
    offset_linkset(&mut w);
    let s = settings(false, false, 0);
    let sel = [key(&w, ROOT)];
    let child_local = w.objects.get(idx(&w, CHILD)).unwrap().position;
    let grid = drag_plane(&mut w, &s, &sel, false, 2, Vec3::new(2.2, 1.3, 0.0));
    let root = tab_pos(&w, ROOT);
    assert_on_grid(edit_pos(&w, ROOT), grid, &[0, 1]);
    assert!(on_step(root.x, 1.0) && on_step(root.y, 1.0), "root XY {root:?}");
    assert_eq!(w.objects.get(idx(&w, CHILD)).unwrap().position, child_local);
}

#[test]
fn actual_root_and_single_prim_keep_snapping_the_object_tab_prim() {
    let mut w = world();
    offset_linkset(&mut w);
    let s = settings(true, false, 0);
    let sel = [key(&w, ROOT)];
    let start = tab_pos(&w, ROOT);
    let grid = drag_arrow(&mut w, &s, &sel, false, 0, 12.2 - start.x);
    let f = frame(&w, &s, &sel, false, Instant::now(), None).unwrap();
    assert!(
        f.pivot.abs_diff_eq(edit_pos(&w, ROOT), 1e-4),
        "actual root puts the gizmo on the root"
    );
    assert_on_grid(edit_pos(&w, ROOT), grid, &[0]);
    assert!((tab_pos(&w, ROOT).x - 12.0).abs() < 2e-3);

    let mut w = world();
    w.objects.get_mut(idx(&w, OTHER)).unwrap().position.x = 20.134;
    let s = settings(false, false, 0);
    let sel = [key(&w, OTHER)];
    let start = tab_pos(&w, OTHER);
    let grid = drag_arrow(&mut w, &s, &sel, false, 0, 22.2 - start.x);
    assert_on_grid(edit_pos(&w, OTHER), grid, &[0]);
    assert!((tab_pos(&w, OTHER).x - 22.0).abs() < 2e-3);
}

#[test]
fn edit_linked_arrow_snap_lands_the_child_prim() {
    let mut w = world();
    offset_linkset(&mut w);
    let root_before = w.objects.get(idx(&w, ROOT)).unwrap().position;
    let s = settings(false, true, 0);
    let sel = [key(&w, CHILD)];
    let start = tab_pos(&w, CHILD);
    assert!(!on_step(start.x, 1.0));
    let grid = drag_arrow(&mut w, &s, &sel, true, 0, 13.2 - start.x);
    assert_on_grid(edit_pos(&w, CHILD), grid, &[0]);
    assert!(on_step(tab_pos(&w, CHILD).x, 1.0));
    assert_eq!(w.objects.get(idx(&w, ROOT)).unwrap().position, root_before);
}

#[test]
fn multi_object_arrow_snap_lands_the_primary_root() {
    let mut w = world();
    offset_linkset(&mut w);
    w.objects.get_mut(idx(&w, OTHER)).unwrap().position.x = 30.4;
    let s = settings(false, false, 0);
    let sel = [key(&w, ROOT), key(&w, OTHER)];
    let other_before = tab_pos(&w, OTHER);
    let root_before = tab_pos(&w, ROOT);
    let grid = drag_arrow(&mut w, &s, &sel, false, 0, 12.2 - root_before.x);
    assert_on_grid(edit_pos(&w, ROOT), grid, &[0]);
    assert!((tab_pos(&w, ROOT).x - 12.0).abs() < 2e-3);
    let delta = tab_pos(&w, ROOT) - root_before;
    assert!((tab_pos(&w, OTHER) - other_before - delta).length() < 2e-3);
}

#[test]
fn local_and_reference_grids_snap_the_same_prim_as_the_world_grid() {
    for grid_mode in [1u8, 2] {
        let mut w = world();
        offset_linkset(&mut w);
        let s = settings(false, false, grid_mode);
        let sel = [key(&w, ROOT)];
        let child_local = w.objects.get(idx(&w, CHILD)).unwrap().position;
        let grid = drag_arrow(&mut w, &s, &sel, false, 0, 1.2);
        assert!(!grid.world);
        assert_on_grid(edit_pos(&w, ROOT), grid, &[0]);
        assert_eq!(w.objects.get(idx(&w, CHILD)).unwrap().position, child_local);

        let mut w = world();
        offset_linkset(&mut w);
        let grid = drag_plane(&mut w, &s, &sel, false, 2, Vec3::new(1.2, 0.8, 0.0));
        assert_on_grid(edit_pos(&w, ROOT), grid, &[0, 1]);
        assert_eq!(w.objects.get(idx(&w, CHILD)).unwrap().position, child_local);
    }
}

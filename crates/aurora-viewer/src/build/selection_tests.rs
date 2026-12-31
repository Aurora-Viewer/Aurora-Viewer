// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   [Firestorm] newview/fscommon.cpp, newview/fscommon.h
//     Copyright (c) 2012 Ansariel Hiller @ Second Life
//     originally LGPL 2.1 only
//     with changes by Techwolf Lupindo (default build preferences of new objects)
//   newview/llglsandbox.cpp, llprimitive/llprimitive.cpp,
//   llprimitive/llprimitive.h, newview/llselectmgr.cpp, newview/llselectmgr.h,
//   newview/lltoolselect.cpp, newview/lltoolselect.h,
//   newview/lltoolselectrect.cpp, newview/lltoolselectrect.h,
//   llmath/llvolume.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//     with changes by Kitty Barnett (RLVa:KB, selection checks) and Ansariel
//     Hiller (FS:Ansariel, group-owned selection option)
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Selection regressions for LLToolSelect::handleObjectSelection.

use super::*;
use aurora_net::NetEvent;
use std::sync::Arc;

fn fixture() -> (World, BuildTool, BuildSettings) {
    let mut world = World::new(Arc::new(crate::scene::avatar::AvatarLibrary::load()));
    for event in crate::demo::events().into_iter().chain(crate::demo::selection_cycle_events()) {
        world.apply(event);
    }
    let mut tool = BuildTool::default();
    tool.open_build(Tool::Edit);
    (world, tool, BuildSettings::default())
}

fn object(world: &World, local_id: u32) -> usize {
    world.objects.index_of_uuid(&crate::demo::action_id(local_id)).unwrap()
}

fn selected(tool: &BuildTool) -> Vec<u32> {
    tool.selection.iter().map(|key| key.local_id).collect()
}

#[test]
fn multi_mesh_materials_selects_both_roots_with_owned_only() {
    let spec = "multi-mesh-materials ,138,126";
    assert!(demo::uses_multi_mesh_materials(spec));
    assert!(!demo::uses_multi_mesh_materials("multi-mesh-materials-extra,138,126"));
    let (mut world, mut tool, mut settings) = fixture();
    settings.select_owned_only = true;
    for event in crate::demo::multi_mesh_materials_events() {
        world.apply(event);
    }
    let steps = demo::steps(spec, demo::start_frame() + 5, &tool, &world, &settings);
    let [demo::Step::SelectMany(roots)] = steps.as_slice() else {
        panic!("expected the multi-mesh selection step");
    };
    tool.select_many(&mut world, &settings, roots);
    assert_eq!(selected(&tool), [99620, 99622]);
}

#[test]
fn hud_edit_zoom_resets_on_world_body_empty_selection_and_close() {
    for target in [SelectType::World, SelectType::Attachment, SelectType::Hud] {
        let (mut world, mut tool, mut settings) = seated_fixture(false);
        let hud_id = crate::demo::hud::object(31, false).full_id;
        let hud = world.objects.index_of_uuid(&hud_id).unwrap();
        world.hud_scales = crate::world::hud_scale::HudScales::default();
        world.hud_scales.set(hud_id, 2.0);
        world.hud_scales.set_offset(hud_id, Vec3::Y * 0.2);
        let position = world.objects.get(hud).unwrap().position;
        tool.click_select(&mut world, &settings, Some(hud), false);
        tool.update(&mut world, &settings, None, (0.0, 0.0), true, Mods::default());
        world.hud_zoom = 0.4;
        let next = world
            .objects
            .iter()
            .find(|(idx, _)| root_of(&world, *idx) != hud && selectable(&world, *idx) && select_type(&world, *idx) == target)
            .unwrap()
            .0;
        tool.click_select(&mut world, &settings, Some(next), false);
        tool.update(&mut world, &settings, None, (0.0, 0.0), true, Mods::default());
        assert_eq!(world.hud_zoom, if target == SelectType::Hud { 0.4 } else { 1.0 });
        tool.click_select(&mut world, &settings, Some(hud), false);
        tool.update(&mut world, &settings, None, (0.0, 0.0), true, Mods::default());
        world.hud_zoom = 0.3;
        tool.deselect_all(&world);
        tool.update(&mut world, &settings, None, (0.0, 0.0), true, Mods::default());
        assert_eq!(world.hud_zoom, 1.0);
        tool.click_select(&mut world, &settings, Some(hud), false);
        tool.update(&mut world, &settings, None, (0.0, 0.0), true, Mods::default());
        world.hud_zoom = 0.2;
        tool.close(&mut world, &mut settings);
        assert_eq!(world.hud_zoom, 1.0);
        assert_eq!(world.hud_scale(hud), 2.0);
        assert_eq!(world.hud_scales.offset(hud_id), Vec3::Y * 0.2);
        assert_eq!(world.objects.get(hud).unwrap().position, position);
        // The explicit World > HUDs zoom remains usable outside HUD editing.
        world.hud_zoom = 0.5;
        tool.update(&mut world, &settings, None, (0.0, 0.0), true, Mods::default());
        assert_eq!(world.hud_zoom, 0.5);
    }
}

#[test]
fn removed_hud_selection_restores_view_zoom() {
    let (mut world, mut tool, settings) = seated_fixture(false);
    let hud = world.objects.index_of_uuid(&crate::demo::hud::object(31, false).full_id).unwrap();
    tool.click_select(&mut world, &settings, Some(hud), false);
    tool.update(&mut world, &settings, None, (0.0, 0.0), true, Mods::default());
    world.hud_zoom = 0.1;
    world.apply(NetEvent::ObjectsKilled {
        handle: world.objects.get(hud).unwrap().key.region,
        local_ids: vec![world.objects.get(hud).unwrap().key.local_id],
    });
    tool.update(&mut world, &settings, None, (0.0, 0.0), true, Mods::default());
    assert_eq!(world.hud_zoom, 1.0);
}

#[test]
fn creation_preview_follows_tool_state_and_defers_to_selection_modifiers() {
    let (_, mut tool, mut settings) = fixture();
    let mods = Mods::default();
    assert!(!tool.creation_preview_enabled(&settings, false, mods));
    tool.open_build(Tool::Create);
    assert!(tool.creation_preview_enabled(&settings, false, mods));
    assert!(!tool.creation_preview_enabled(&settings, true, mods));
    for mods in [
        Mods { shift: true, ..mods },
        Mods { ctrl: true, ..mods },
        Mods { alt: true, ..mods },
    ] {
        assert!(!tool.creation_preview_enabled(&settings, false, mods));
    }
    settings.copy_selection = true;
    assert!(!tool.creation_preview_enabled(&settings, false, mods));
    settings.copy_selection = false;
    settings.create_shape = shapes::shapes().len();
    assert!(!tool.creation_preview_enabled(&settings, false, mods));
    settings.create_shape = 8;
    assert!(tool.creation_preview_enabled(&settings, false, mods));
    tool.open = false;
    assert!(!tool.creation_preview_enabled(&settings, false, mods));
}

#[test]
fn transparent_selection_keeps_its_outline_during_a_real_move_drag() {
    let (mut world, mut tool, mut settings) = fixture();
    let idx = object(&world, 99614);
    let owner = world.agent_id;
    let o = world.objects.get_mut(idx).unwrap();
    o.owner_id = owner;
    o.update_flags = crate::ui::context::flags::OBJECT_MOVE | crate::ui::context::flags::OBJECT_MODIFY;
    let te = Arc::make_mut(o.te.as_mut().unwrap());
    for face in &mut te.faces {
        face.color[3] = 0.0;
    }
    let position = o.position;
    let eye = position + Vec3::new(8.0, -8.0, 6.0);
    let view = glam::camera::rh::view::look_at_mat4(eye, position, Vec3::Z);
    let projection = glam::camera::rh::proj::directx::perspective_infinite_reverse(1.0, 1.0, 0.1);
    tool.cam = geom::Cam::new(eye, position, projection * view, 1.0, 800.0, 800.0, 1.0);
    world.agent.position = eye;
    settings.snap = false;
    settings.show_detailed_selection = true;
    tool.click_select(&mut world, &settings, Some(idx), false);
    let before = tool.prepare_highlights(&world, &settings, false).wire;
    assert!(before.contains_key(&idx));
    let handle = position + Vec3::Z * tool.cam.meters_for_pixels(position, 50.0) * 0.9;
    let cursor = tool.cam.project_px(handle).unwrap();
    assert!(tool.mouse_down(&mut world, &mut settings, None, None, None, cursor, Mods::default()));
    tool.update(
        &mut world,
        &settings,
        None,
        (cursor.0 + 30.0, cursor.1 - 30.0),
        false,
        Mods::default(),
    );
    assert!(tool.manip.dragging(), "The regression must exercise an active manipulation");
    assert_eq!(tool.prepare_highlights(&world, &settings, false).wire, before);
    assert!(
        tool.highlight_put_away(&world, |_| true).is_empty(),
        "nothing else shows where it is"
    );
    settings.show_highlight = false;
    assert!(tool.prepare_highlights(&world, &settings, false).wire.is_empty());
}

/// The reference viewers' three manipulators hide the silhouettes from the
/// press on a handle to its release.
#[test]
fn a_held_handle_puts_the_highlight_of_the_prims_that_show_away() {
    for mode in [EditMode::Move, EditMode::Rotate, EditMode::Stretch] {
        let (mut world, mut tool, mut settings) = fixture();
        let (root, child) = (object(&world, 99610), object(&world, 99611));
        let owner = world.agent_id;
        for idx in [root, child] {
            let o = world.objects.get_mut(idx).unwrap();
            o.owner_id = owner;
            o.update_flags = crate::ui::context::flags::OBJECT_MOVE | crate::ui::context::flags::OBJECT_MODIFY;
        }
        settings.snap = false;
        tool.edit_mode = mode;
        tool.click_select(&mut world, &settings, Some(root), false);
        let bounds = bounds_of(&world, &tool.selection, false, Instant::now()).unwrap();
        let center = bounds.center;
        let eye = center + Vec3::new(8.0, -8.0, 6.0);
        let view = glam::camera::rh::view::look_at_mat4(eye, center, Vec3::Z);
        let projection = glam::camera::rh::proj::directx::perspective_infinite_reverse(1.0, 1.0, 0.1);
        tool.cam = geom::Cam::new(eye, center, projection * view, 1.0, 800.0, 800.0, 1.0);
        world.agent.position = eye;
        assert!(tool.highlight_put_away(&world, |_| false).is_empty(), "{mode:?}: no handle held");

        // the first handle the mouse finds around the selection
        let cursor = (0..800)
            .step_by(4)
            .flat_map(|y| (0..800).step_by(4).map(move |x| (x as f32, y as f32)))
            .find(|&at| tool.manipulator_at(&world, &settings, at, Mods::default()))
            .unwrap_or_else(|| panic!("{mode:?}: no handle on screen"));
        assert!(tool.mouse_down(&mut world, &mut settings, None, None, None, cursor, Mods::default()));
        let mut away = tool.highlight_put_away(&world, |_| false);
        away.sort_unstable();
        let mut both = vec![root, child];
        both.sort_unstable();
        assert_eq!(away, both, "{mode:?}: from the press on");
        assert_eq!(
            tool.highlight_put_away(&world, |idx| idx == child),
            [root],
            "{mode:?}: an invisible part keeps its highlight"
        );

        tool.mouse_up(&mut world, &settings, None, cursor, Mods::default());
        assert!(tool.highlight_put_away(&world, |_| false).is_empty(), "{mode:?}: back on release");
    }
}

#[test]
fn selected_mesh_or_contour_follows_the_preference_for_every_prim() {
    let (mut world, mut tool, mut settings) = fixture();
    let root = object(&world, 99610);
    let child = object(&world, 99611);
    let other = object(&world, 99614);
    tool.click_select(&mut world, &settings, Some(child), false);
    tool.click_select(&mut world, &settings, Some(other), true);
    let all = HashMap::from([(root, true), (child, false), (other, true)]);
    for occlude in [false, true] {
        settings.occlude_selection = occlude;
        settings.show_detailed_selection = true;
        let detailed = tool.prepare_highlights(&world, &settings, false);
        assert_eq!(detailed.through_walls, !occlude);
        assert_eq!(detailed.wire, all);
        assert!(detailed.contours.is_empty());
        settings.show_detailed_selection = false;
        let light = tool.prepare_highlights(&world, &settings, false);
        assert_eq!(light.through_walls, !occlude);
        assert_eq!(light.contours, all);
        assert!(light.wire.is_empty());
    }
    tool.wireframe_supported = false;
    settings.show_detailed_selection = true;
    assert_eq!(tool.prepare_highlights(&world, &settings, false).contours, all);
    tool.wireframe_supported = true;
    settings.show_detailed_selection = false;
    tool.set_edit_linked(&mut world, &mut settings, true);
    assert_eq!(tool.prepare_highlights(&world, &settings, false).contours, all);
    tool.click_select(&mut world, &settings, Some(child), false);
    assert_eq!(
        tool.prepare_highlights(&world, &settings, false).contours,
        HashMap::from([(child, false)])
    );
    assert!(tool.prepare_highlights(&world, &settings, true).contours.is_empty());
    let key = world.objects.get(root).unwrap().key;
    world.land.highlight.insert((key.region, key.local_id));
    assert_eq!(
        tool.prepare_highlights(&world, &settings, false).contours,
        HashMap::from([(child, false)])
    );
    assert_eq!(
        tool.prepare_highlights(&world, &settings, false).wire,
        HashMap::from([(root, true)])
    );
    settings.show_highlight = false;
    settings.occlude_selection = false;
    assert!(!tool.prepare_highlights(&world, &settings, false).through_walls);
    assert!(tool.prepare_highlights(&world, &settings, false).contours.is_empty());
    assert_eq!(
        tool.prepare_highlights(&world, &settings, false).wire,
        HashMap::from([(root, true), (child, false)])
    );
}

#[test]
fn edit_pointing_tracks_selected_prims_and_clears_on_close_and_for_attachments() {
    let (mut world, mut tool, mut settings) = seated_fixture(false);
    let idx = world.objects.iter().find(|(_, o)| o.key.local_id == 950).unwrap().0;
    let child = family(&world, idx)[1];
    let now = Instant::now();
    tool.click_select(&mut world, &settings, Some(idx), false);
    let t = tool.pointing_target(&world, now).expect("selected object");
    assert_eq!(t.object, Some(world.objects.get(idx).unwrap().full_id));
    tool.point_pick = Some((world.objects.get(child).unwrap().key, glam::DVec3::new(0.2, -0.1, 0.3)));
    let picked = tool.pointing_target(&world, now).expect("picked child");
    assert_eq!(picked.object, Some(world.objects.get(child).unwrap().full_id));
    assert_eq!(picked.offset, tool.point_pick.unwrap().1);
    tool.close(&mut world, &mut settings);
    assert!(tool.pointing_target(&world, now).is_none());
    tool.open_build(Tool::Edit);
    let attachment = world
        .objects
        .iter()
        .find(|(i, _)| select_type(&world, *i) == SelectType::Attachment)
        .unwrap()
        .0;
    tool.click_select(&mut world, &settings, Some(attachment), false);
    assert!(tool.pointing_target(&world, now).is_none());
}

pub(super) fn seated_fixture(on_child: bool) -> (World, BuildTool, BuildSettings) {
    let (mut world, tool, settings) = fixture();
    for event in crate::demo::worn::events()
        .into_iter()
        .chain(crate::demo::hud::events())
        .chain(crate::demo::sit_events(250))
        .chain(crate::demo::sit_events(300))
    {
        let event = match event {
            NetEvent::ObjectUpdates { handle, mut objects } => {
                if on_child {
                    for object in &mut objects {
                        if object.full_id == world.agent_id {
                            object.parent_id = 951;
                        }
                    }
                }
                NetEvent::ObjectUpdates { handle, objects }
            }
            event => event,
        };
        world.apply(event);
    }
    (world, tool, settings)
}

#[test]
fn seated_linkset_selection_excludes_avatars_and_their_body_and_hud_attachments() {
    for on_child in [false, true] {
        let (mut world, mut tool, mut settings) = seated_fixture(on_child);
        let root = world.objects.iter().find(|(_, o)| o.key.local_id == 950).unwrap().0;
        let child = world.objects.index_of_uuid(&Uuid::from_u128(951)).unwrap();
        let root_key = world.objects.get(root).unwrap().key;
        let child_key = world.objects.get(child).unwrap().key;
        let now = Instant::now();
        assert_eq!(family(&world, root), [root, child]);
        assert_eq!(select_type(&world, root), SelectType::World);
        assert_eq!(select_type(&world, child), SelectType::World);
        for clicked in [root, child] {
            tool.click_select(&mut world, &settings, Some(clicked), false);
            tool.prune(&world, &settings, now);
            assert_eq!(tool.selection, [root_key]);
            assert_eq!(tool.highlighted(&world), [(root, true), (child, false)]);
            assert_eq!(tool.linkset_prims(&world), [root, child]);
            let bounds = tool.bounds(&world, now).unwrap();
            assert!(bounds.half.max_element() <= 0.51, "Avatar and HUD bounds cannot enlarge the seat");
            tool.set_edit_linked(&mut world, &mut settings, true);
            assert_eq!(tool.selection.len(), 2);
            assert!(tool.selection.contains(&root_key) && tool.selection.contains(&child_key));
            tool.click_select(&mut world, &settings, Some(child), false);
            assert_eq!(tool.selection, [child_key]);
            tool.set_edit_linked(&mut world, &mut settings, false);
            assert_eq!(tool.selection, [root_key]);
            tool.deselect_all(&world);
        }
        assert!(tool.select_for_menu(&mut world, &settings, root));
        tool.deselect_all(&world);
        for command in &tool.out {
            if let NetCommand::Build(BuildCmd::Select { local_ids, .. } | BuildCmd::Deselect { local_ids, .. }) = command {
                assert!(
                    local_ids.iter().all(|id| [950, 951].contains(id)),
                    "Unexpected selected occupant: {local_ids:?}"
                );
            }
        }
        let avatar = world.objects.index_of_uuid(&world.agent_id).unwrap();
        assert!(!selectable(&world, avatar));
        let backpack = world.objects.index_of_uuid(&crate::demo::worn::item_id()).unwrap();
        assert!(selectable(&world, backpack));
        assert_eq!(select_type(&world, backpack), SelectType::Attachment);
    }
}

#[test]
fn reflection_probe_selection_toggle_controls_rectangles_and_resets_at_startup() {
    let (mut world, mut tool, mut settings) = fixture();
    let probe = object(&world, 99614);
    let position = world.objects.get(probe).unwrap().position;
    world.objects.get_mut(probe).unwrap().extra.reflection_probe = Some(edits::PROBE_DEFAULT);
    let eye = position - Vec3::X * 10.0;
    let view = glam::camera::rh::view::look_at_mat4(eye, position, Vec3::Z);
    let projection = glam::camera::rh::proj::directx::perspective_infinite_reverse(1.0, 1.0, 0.1);
    tool.cam = geom::Cam::new(eye, position, projection * view, 1.0, 800.0, 800.0, 1.0);
    world.agent.position = eye;
    assert!(!settings.select_probes);
    for enabled in [false, true, false] {
        settings.select_probes = enabled;
        tool.deselect_all(&world);
        tool.rect_select(&mut world, &settings, None, (0.0, 0.0), (800.0, 800.0), false);
        assert_eq!(selected(&tool).contains(&99614), enabled);
        assert!(!tool.selection.is_empty(), "Ordinary objects remain selectable");
    }
    settings.select_probes = true;
    let saved = serde_json::to_value(&settings).unwrap();
    assert!(saved.get("select_probes").is_none());
    let restored: BuildSettings = serde_json::from_value(saved).unwrap();
    assert!(!restored.select_probes);
    let restored: BuildSettings = serde_json::from_str(r#"{"select_probes":true}"#).unwrap();
    assert!(
        !restored.select_probes,
        "Old saved values must not enable probe selection at startup"
    );
}

fn receive_link_properties(world: &World, tool: &mut BuildTool) {
    let mut sim = demo_sim::DemoSim::default();
    for (handle, local_ids) in tool.group_by_region(world, &tool.roots(world)) {
        for event in sim.reply(world, &BuildCmd::Select { handle, local_ids }) {
            if let NetEvent::ObjectProperties(props) = event {
                tool.on_properties(world, props, std::iter::empty());
            }
        }
    }
}

#[test]
fn confirmed_link_reconciles_selection_colors_and_packet_order() {
    let (mut world, mut tool, settings) = fixture();
    let first = object(&world, 99610);
    let handle = world.objects.get(first).unwrap().key.region;
    let mut updates = Vec::new();
    for local_id in [99870, 99871] {
        let mut update = crate::demo::action_avatar(false);
        update.pcode = aurora_prim::params::LL_PCODE_VOLUME;
        update.local_id = local_id;
        update.full_id = crate::demo::action_id(local_id);
        update.parent_id = 0;
        update.owner_id = world.agent_id;
        updates.push(update);
    }
    world.apply(NetEvent::ObjectUpdates { handle, objects: updates });
    for (id, extend) in [(99870, false), (99871, true)] {
        let idx = object(&world, id);
        tool.click_select(&mut world, &settings, Some(idx), extend);
    }
    receive_link_properties(&world, &mut tool);
    tool.link(&mut world);
    assert_eq!(tool.status, aurora_i18n::tr!("build-link-pending"));
    assert_eq!(tool.highlighted(&world).iter().filter(|(_, root)| *root).count(), 2);
    let mut sim = demo_sim::DemoSim::default();
    for command in std::mem::take(&mut tool.out) {
        if let NetCommand::Build(command) = command {
            for mut event in sim.reply(&world, &command) {
                if let NetEvent::ObjectUpdates { objects, .. } = &mut event {
                    objects.reverse();
                }
                world.apply(event);
            }
        }
    }
    let highlighted = tool.highlighted(&world);
    assert_eq!(highlighted.len(), 2);
    assert_eq!(highlighted.iter().filter(|(_, root)| *root).count(), 1);
    tool.advance_link(&mut world, Instant::now());
    tool.prune(&world, &settings, Instant::now());
    assert_eq!(selected(&tool), [99871]);
    assert!(tool.pending_link.is_none());
    let root = object(&world, 99871);
    assert_eq!(family(&world, root), vec![root, object(&world, 99870)]);
    assert_eq!(tool.highlighted(&world), highlighted);
}

/// Three free prims of ours, linked through the demo simulator with
/// `99882` as root; the tool keeps the linkset selected.
fn linked_three(world: &mut World, tool: &mut BuildTool, settings: &BuildSettings, sim: &mut demo_sim::DemoSim) -> Vec<u32> {
    let handle = world.objects.get(object(world, 99610)).unwrap().key.region;
    let ids = [99880, 99881, 99882];
    let mut updates = Vec::new();
    for local_id in ids {
        let mut update = crate::demo::action_avatar(false);
        update.pcode = aurora_prim::params::LL_PCODE_VOLUME;
        update.local_id = local_id;
        update.full_id = crate::demo::action_id(local_id);
        update.parent_id = 0;
        update.owner_id = world.agent_id;
        updates.push(update);
    }
    world.apply(NetEvent::ObjectUpdates { handle, objects: updates });
    for (i, id) in ids.iter().enumerate() {
        let idx = object(world, *id);
        tool.click_select(world, settings, Some(idx), i > 0);
    }
    receive_link_properties(world, tool);
    tool.link(world);
    run_sim(world, tool, sim);
    tool.advance_link(world, Instant::now());
    tool.prune(world, settings, Instant::now());
    assert_eq!(selected(tool), [99882]);
    assert_eq!(family(world, object(world, 99882)).len(), 3);
    ids.to_vec()
}

fn run_sim(world: &mut World, tool: &mut BuildTool, sim: &mut demo_sim::DemoSim) {
    for command in std::mem::take(&mut tool.out) {
        if let NetCommand::Build(command) = command {
            for event in sim.reply(world, &command) {
                world.apply(event);
            }
        }
    }
}

#[test]
fn unlink_keeps_every_former_prim_selected() {
    let (mut world, mut tool, settings) = fixture();
    let mut sim = demo_sim::DemoSim::default();
    linked_three(&mut world, &mut tool, &settings, &mut sim);
    tool.unlink(&mut world);
    // nothing changes before the simulator answers
    tool.prune(&world, &settings, Instant::now());
    assert_eq!(selected(&tool), [99882]);
    run_sim(&mut world, &mut tool, &mut sim);
    tool.prune(&world, &settings, Instant::now());
    // LLSelectMgr::sendDelink: each prim stays selected as its own object,
    // the former root first
    let mut ids = selected(&tool);
    assert_eq!(ids[0], 99882);
    ids.sort_unstable();
    assert_eq!(ids, [99880, 99881, 99882]);
    assert!(tool.highlighted(&world).iter().all(|(_, root)| *root));
    assert_eq!(tool.highlighted(&world).len(), 3);
    assert!(tool.pending_unlink.is_none());
    // and once more: the selection stays as it is
    tool.prune(&world, &settings, Instant::now());
    assert_eq!(tool.selection.len(), 3);
}

#[test]
fn unlink_leaves_a_selection_changed_before_the_reply_alone() {
    let (mut world, mut tool, settings) = fixture();
    let mut sim = demo_sim::DemoSim::default();
    linked_three(&mut world, &mut tool, &settings, &mut sim);
    tool.unlink(&mut world);
    let delink = std::mem::take(&mut tool.out);
    tool.deselect_all(&world);
    tool.out = delink;
    run_sim(&mut world, &mut tool, &mut sim);
    tool.prune(&world, &settings, Instant::now());
    assert!(tool.selection.is_empty());
    assert!(tool.pending_unlink.is_none());
}

#[test]
fn typed_transforms_require_effective_move_rights_before_local_preview_or_commit() {
    use crate::ui::context::flags::{OBJECT_MODIFY, OBJECT_MOVE};
    let (mut world, mut tool, mut settings) = fixture();
    let idx = object(&world, 99610);
    tool.click_select(&mut world, &settings, Some(idx), false);
    for linked in [false, true] {
        settings.edit_linked = linked;
        for flags in [0, OBJECT_MODIFY, OBJECT_MOVE, OBJECT_MOVE | OBJECT_MODIFY] {
            world.objects.get_mut(idx).unwrap().update_flags = flags;
            for operation in 0..3 {
                for commit in [false, true] {
                    let object = world.objects.get(idx).unwrap();
                    let before = (object.position, object.scale, object.rotation);
                    let (pos, size, rot) = match operation {
                        0 => (Some(before.0 + Vec3::X), None, None),
                        1 => (None, Some(before.1 + Vec3::splat(0.1)), None),
                        _ => (None, None, Some(before.2 * Quat::from_rotation_z(0.1))),
                    };
                    tool.out.clear();
                    tool.set_transform(&mut world, &settings, pos, size, rot, commit);
                    let allowed = flags & OBJECT_MOVE != 0 && (!(linked || operation == 1) || flags & OBJECT_MODIFY != 0);
                    let object = world.objects.get(idx).unwrap();
                    assert_eq!((object.position, object.scale, object.rotation) != before, allowed);
                    assert_eq!(!tool.out.is_empty(), allowed && commit);
                }
            }
        }
    }
}

#[test]
fn linked_world_transforms_inherit_root_rights_even_when_child_flags_differ() {
    use crate::ui::context::flags::{OBJECT_MODIFY, OBJECT_MOVE};
    let (mut world, mut tool, mut settings) = fixture();
    let root = object(&world, 99610);
    let child = object(&world, 99611);
    settings.edit_linked = true;
    tool.click_select(&mut world, &settings, Some(child), false);
    world.objects.get_mut(child).unwrap().update_flags = OBJECT_MOVE | OBJECT_MODIFY;
    world.objects.get_mut(root).unwrap().update_flags = 0;
    tool.out.clear();
    let before = world.objects.get(child).unwrap().position;
    let key = world.objects.get(child).unwrap().key;
    let target = crate::scene::Scene::object_transform(&world, child, Instant::now(), 0).unwrap().0
        - world.region_offset(key.region).unwrap()
        + Vec3::X;
    tool.set_transform(&mut world, &settings, Some(target), None, None, true);
    assert_eq!(world.objects.get(child).unwrap().position, before);
    assert!(tool.out.is_empty());
    world.objects.get_mut(child).unwrap().update_flags = 0;
    world.objects.get_mut(root).unwrap().update_flags = OBJECT_MOVE | OBJECT_MODIFY;
    tool.set_transform(&mut world, &settings, Some(target), None, None, true);
    assert_ne!(world.objects.get(child).unwrap().position, before);
    assert_eq!(tool.out.len(), 1);
}

#[test]
fn first_plain_click_after_enabling_linked_edit_selects_only_the_clicked_part() {
    let (mut world, mut tool, mut settings) = fixture();
    let root = object(&world, 99610);
    let child = object(&world, 99611);
    tool.click_select(&mut world, &settings, Some(root), false);
    tool.set_edit_linked(&mut world, &mut settings, true);
    assert_eq!(tool.selection.len(), 2);
    tool.out.clear();
    tool.click_select(&mut world, &settings, Some(child), false);
    assert_eq!(selected(&tool), [99611]);
    assert!(tool.selection_linked);
    assert!(matches!(&tool.out[..],
        [NetCommand::Build(BuildCmd::Deselect { local_ids: old, .. }),
         NetCommand::Build(BuildCmd::Select { local_ids: new, .. })]
         if old.len() == 2 && old.contains(&99610) && old.contains(&99611) && new == &[99611]));
    tool.set_edit_linked(&mut world, &mut settings, false);
    assert_eq!(selected(&tool), [99610]);
    assert_eq!(tool.highlighted(&world).len(), 2);
}

#[test]
fn linked_extension_toggles_parts_and_plain_click_reduces_a_multiple_selection() {
    let (mut world, mut tool, mut settings) = fixture();
    let root = object(&world, 99610);
    let child = object(&world, 99611);
    tool.set_edit_linked(&mut world, &mut settings, true);
    tool.click_select(&mut world, &settings, Some(root), false);
    tool.click_select(&mut world, &settings, Some(child), true);
    assert_eq!(selected(&tool), [99611, 99610]);
    tool.click_select(&mut world, &settings, Some(child), true);
    assert_eq!(selected(&tool), [99610]);
    tool.click_select(&mut world, &settings, Some(child), true);
    tool.click_select(&mut world, &settings, Some(root), false);
    assert_eq!(selected(&tool), [99610]);
}

#[test]
fn plain_click_on_a_selected_whole_object_keeps_the_other_selected_objects() {
    let (mut world, mut tool, settings) = fixture();
    let first = object(&world, 99610);
    let other = object(&world, 99612);
    tool.click_select(&mut world, &settings, Some(first), false);
    tool.click_select(&mut world, &settings, Some(other), true);
    tool.out.clear();
    tool.click_select(&mut world, &settings, Some(first), false);
    assert_eq!(selected(&tool), [99610, 99612]);
    assert!(tool.out.is_empty());
    assert!(!tool.selection_linked);
}

#[test]
fn face_click_and_shift_toggle_faces_across_prims_and_objects() {
    let (mut world, mut tool, mut settings) = fixture();
    tool.set_edit_mode(&mut world, &mut settings, EditMode::Face);
    let a = object(&world, 99610);
    let child = object(&world, 99611);
    let b = object(&world, 99612);
    tool.face_click(&mut world, Some(a), Some(1), false);
    tool.face_click(&mut world, Some(a), Some(3), true);
    tool.face_click(&mut world, Some(child), Some(2), true);
    tool.face_click(&mut world, Some(b), Some(4), true);
    let faces = |tool: &BuildTool, idx| tool.sel_faces(&world, idx);
    assert_eq!(faces(&tool, a), [1, 3]);
    assert_eq!(faces(&tool, child), [2]);
    assert_eq!(faces(&tool, b), [4]);
    assert_eq!(tool.sel_te(&world).len(), 4);
    tool.face_click(&mut world, Some(a), Some(3), true);
    tool.out.clear();
    tool.face_click(&mut world, Some(child), Some(2), true);
    assert_eq!(tool.sel_faces(&world, a), [1]);
    assert_eq!(tool.sel_faces(&world, b), [4]);
    assert!(!tool.is_selected(&world.objects.get(child).unwrap().key));
    assert!(matches!(&tool.out[..], [NetCommand::Build(BuildCmd::Deselect { local_ids, .. })] if local_ids == &[99611]));
    tool.face_click(&mut world, Some(b), Some(4), false);
    assert_eq!(selected(&tool), [99612]);
    assert_eq!(tool.sel_te(&world), [(b, 4)]);
}

#[test]
fn first_shift_face_click_preserves_the_other_faces_of_whole_linksets() {
    let (mut world, mut tool, mut settings) = fixture();
    let root = object(&world, 99610);
    let child = object(&world, 99611);
    let other = object(&world, 99612);
    tool.click_select(&mut world, &settings, Some(root), false);
    tool.click_select(&mut world, &settings, Some(other), true);
    let prims = tool.sel_prims(&world);
    tool.set_edit_mode(&mut world, &mut settings, EditMode::Face);
    tool.face_click(&mut world, Some(child), Some(2), true);
    assert_eq!(tool.sel_prims(&world).len(), prims.len());
    assert!(!tool.sel_faces(&world, child).contains(&2));
    assert_eq!(tool.sel_faces(&world, root).len(), tool.num_faces(&world, root));
    assert_eq!(tool.sel_faces(&world, other).len(), tool.num_faces(&world, other));
    tool.face_click(&mut world, Some(child), Some(2), true);
    assert_eq!(tool.sel_faces(&world, child).len(), tool.num_faces(&world, child));
    assert!(!settings.edit_linked);
}

#[test]
fn removing_the_last_face_clears_the_selection_and_its_highlight() {
    let (mut world, mut tool, mut settings) = fixture();
    let idx = object(&world, 99610);
    tool.set_edit_mode(&mut world, &mut settings, EditMode::Face);
    tool.face_click(&mut world, Some(idx), Some(1), false);
    assert_eq!(tool.face_selection(&world, &settings)[&idx], 1 << 1);
    tool.face_click(&mut world, Some(idx), Some(1), true);
    assert!(tool.selection.is_empty());
    assert!(tool.faces.is_empty());
    assert!(tool.face_selection(&world, &settings).is_empty());
    assert!(tool.sel_te(&world).is_empty());
}

#[test]
fn face_highlights_replace_whole_object_outlines_only_in_face_mode() {
    let (mut world, mut tool, mut settings) = fixture();
    let idx = object(&world, 99610);
    tool.set_edit_mode(&mut world, &mut settings, EditMode::Face);
    tool.face_click(&mut world, Some(idx), Some(1), false);
    tool.face_click(&mut world, Some(idx), Some(3), true);
    assert_eq!(tool.face_selection(&world, &settings)[&idx], (1 << 1) | (1 << 3));
    for detailed in [false, true] {
        settings.show_detailed_selection = detailed;
        let highlights = tool.prepare_highlights(&world, &settings, false);
        assert!(highlights.wire.is_empty() && highlights.contours.is_empty());
    }
    settings.show_highlight = false;
    assert!(tool.face_selection(&world, &settings).is_empty());
    // the face-select pattern is not gated by Show highlight
    assert_eq!(tool.face_picks(&world)[&idx], (1 << 1) | (1 << 3));
    settings.show_highlight = true;
    tool.set_edit_mode(&mut world, &mut settings, EditMode::Move);
    assert!(tool.face_selection(&world, &settings).is_empty());
    assert!(tool.face_picks(&world).is_empty());
    assert!(tool.faces.is_empty());
}

#[test]
fn face_masks_keep_texture_entry_indices_across_the_32_bit_boundary() {
    let (mut world, mut tool, mut settings) = fixture();
    let idx = object(&world, 99610);
    let id = world.objects.get(idx).unwrap().full_id;
    tool.face_counts.insert(id, aurora_prim::te::MAX_TES);
    tool.set_edit_mode(&mut world, &mut settings, EditMode::Face);
    for (n, face) in [0, 31, 32, 44].into_iter().enumerate() {
        tool.face_click(&mut world, Some(idx), Some(face), n != 0);
    }
    assert_eq!(
        tool.face_selection(&world, &settings)[&idx],
        1 | (1u64 << 31) | (1u64 << 32) | (1u64 << 44)
    );
    tool.face_click(&mut world, Some(idx), Some(32), true);
    assert_eq!(tool.face_selection(&world, &settings)[&idx], 1 | (1u64 << 31) | (1u64 << 44));
}

#[test]
fn face_stepping_reaches_every_face_of_a_local_mesh_preview() {
    // #1353: the preview replaces the volume (VJLocalMeshObject), so ◄ ►
    // walks the local mesh's faces, not the fewer ones of the worn prim.
    let (mut world, mut tool, mut settings) = fixture();
    let idx = object(&world, 99610);
    let prim_faces = tool.num_faces(&world, idx);
    let o = world.objects.get_mut(idx).unwrap();
    let mut volume = o.volume;
    volume.sculpt = Some(aurora_prim::params::SculptParams {
        texture: uuid::Uuid::from_u128(0x1353),
        sculpt_type: aurora_prim::params::LL_SCULPT_TYPE_MESH,
    });
    o.render.local_volume = Some(Box::new(volume));
    // before the local asset is counted: the mesh default
    assert!(prim_faces < 8);
    assert_eq!(tool.num_faces(&world, idx), 8);
    tool.set_edit_mode(&mut world, &mut settings, EditMode::Face);
    tool.face_click(&mut world, Some(idx), Some(0), false);
    for face in 1..8u8 {
        tool.select_next_part(&mut world, &mut settings, true, false);
        assert_eq!(tool.sel_te(&world), [(idx, face)]);
    }
    tool.select_next_part(&mut world, &mut settings, true, false);
    assert_eq!(tool.sel_te(&world), [(idx, 0)]);
    tool.select_next_part(&mut world, &mut settings, false, false);
    assert_eq!(tool.sel_te(&world), [(idx, 7)]);
}

#[test]
fn invalid_face_and_shift_click_on_empty_space_preserve_selection() {
    let (mut world, mut tool, mut settings) = fixture();
    let idx = object(&world, 99610);
    tool.set_edit_mode(&mut world, &mut settings, EditMode::Face);
    tool.face_click(&mut world, Some(idx), Some(1), false);
    tool.face_click(&mut world, Some(idx), Some(255), false);
    tool.face_click(&mut world, None, None, true);
    assert_eq!(tool.sel_te(&world), [(idx, 1)]);
    tool.face_click(&mut world, None, None, false);
    assert!(tool.sel_te(&world).is_empty());
}

#[test]
fn new_prim_is_selected_once_without_update_owner_id_and_deleted_without_false_warning() {
    let (mut world, mut tool, settings) = fixture();
    tool.expect_created(&world);
    let mut update = crate::demo::action_avatar(false);
    update.pcode = aurora_prim::params::LL_PCODE_VOLUME;
    update.local_id = 99940;
    update.full_id = crate::demo::action_id(99940);
    update.parent_id = 0;
    update.owner_id = Uuid::nil();
    update.update_flags = FLAGS_CREATE_SELECTED | crate::ui::context::flags::OBJECT_YOU_OWNER;
    let handle = world.objects.get(object(&world, 99610)).unwrap().key.region;
    world.apply(NetEvent::ObjectUpdates {
        handle,
        objects: vec![update],
    });
    tool.pick_up_created(&mut world, &settings);
    assert_eq!(selected(&tool), [99940]);
    let sends = tool.out.len();
    tool.pick_up_created(&mut world, &settings);
    assert_eq!(tool.out.len(), sends);
    tool.delete(&mut world);
    assert!(tool.status.is_empty());
    assert!(tool.selection.is_empty());
}

/// A prim the Create tool made arriving, ours with `rights`.
fn arrive_created(world: &mut World, local_id: u32, rights: u32) -> usize {
    let mut update = crate::demo::action_avatar(false);
    update.pcode = aurora_prim::params::LL_PCODE_VOLUME;
    update.local_id = local_id;
    update.full_id = crate::demo::action_id(local_id);
    update.parent_id = 0;
    update.update_flags = FLAGS_CREATE_SELECTED | rights;
    let handle = world.objects.get(object(world, 99610)).unwrap().key.region;
    world.apply(NetEvent::ObjectUpdates {
        handle,
        objects: vec![update],
    });
    object(world, local_id)
}

fn sent_defaults(tool: &BuildTool) -> (usize, usize) {
    use aurora_net::build::BuildCmd;
    let count = |f: fn(&BuildCmd) -> bool| tool.out.iter().filter(|c| matches!(c, NetCommand::Build(b) if f(b))).count();
    (
        count(|b| matches!(b, BuildCmd::SetTextures { .. })),
        count(|b| matches!(b, BuildCmd::SetFlags { .. })),
    )
}

#[test]
fn a_created_prim_takes_the_new_objects_look_once_when_ours_with_full_rights() {
    use crate::ui::context::flags::{OBJECT_COPY, OBJECT_MODIFY, OBJECT_TRANSFER, OBJECT_YOU_OWNER};
    let full = OBJECT_YOU_OWNER | OBJECT_MODIFY | OBJECT_COPY | OBJECT_TRANSFER;
    let (mut world, mut tool, mut settings) = fixture();
    settings.new_prim_color = [255, 0, 0, 255];
    settings.new_prim_glow = 0.5;
    settings.new_prim_phantom = true;

    // not asked for by the Create tool (a duplicate, an import): untouched
    tool.expect_created(&world);
    arrive_created(&mut world, 99950, full);
    tool.pick_up_created(&mut world, &settings);
    assert_eq!(sent_defaults(&tool), (0, 0));

    // asked for, but not ours with every right: untouched, still awaited
    tool.out.clear();
    tool.expect_created(&world);
    tool.expect_new_defaults(None);
    arrive_created(&mut world, 99951, OBJECT_YOU_OWNER | OBJECT_MODIFY);
    tool.pick_up_created(&mut world, &settings);
    assert_eq!(sent_defaults(&tool), (0, 0));

    // ours with full rights: one look and one flags update, then no more
    let idx = arrive_created(&mut world, 99952, full);
    tool.pick_up_created(&mut world, &settings);
    assert_eq!(sent_defaults(&tool), (1, 1));
    let face = world.objects.get(idx).unwrap().te.as_deref().unwrap().faces[0];
    assert_eq!(face.color[..3], [1.0, 0.0, 0.0]);
    assert_eq!(face.glow, 0.5);
    arrive_created(&mut world, 99953, full);
    tool.pick_up_created(&mut world, &settings);
    assert_eq!(sent_defaults(&tool), (1, 1));

    // an inventory rez clears what the Create tool still awaited
    tool.out.clear();
    tool.expect_created(&world);
    tool.expect_new_defaults(None);
    tool.forget_new_defaults();
    assert!(tool.creating(std::time::Instant::now()), "its prim is still awaited");
    arrive_created(&mut world, 99954, full);
    tool.pick_up_created(&mut world, &settings);
    assert_eq!(sent_defaults(&tool), (0, 0));
    assert!(!tool.creating(std::time::Instant::now()), "answered, untouched");
}

/// A Create request answers only a prim of its size where it was asked: a
/// copy made elsewhere while it is on its way (refused, say) never takes
/// its look nor its place, with the build tools open or closed.
#[test]
fn a_create_request_never_styles_a_copy_made_elsewhere() {
    for open in [true, false] {
        let (mut world, mut tool, mut settings) = fixture();
        let point = anchor_point(&world);
        let scale = Vec3::new(0.3, 0.4, 0.5);
        tool.expect_new_defaults(None);
        tool.note_placed(scale, point);
        tool.expect_created(&world);
        tool.expect_copies(&world, 1);
        if !open {
            tool.close(&mut world, &mut settings);
        }
        tool.out.clear();
        arrive_at(&mut world, 99957, scale, point + Vec3::new(20.0, 0.0, 0.0));
        tool.update(&mut world, &settings, None, (0.0, 0.0), true, Mods::default());
        assert_eq!(sent_defaults(&tool), (0, 0), "open {open}: the copy keeps its look");
        assert!(tool.copies_asked.is_empty(), "open {open}: it answers the copy");
        assert_eq!(tool.new_asked.len(), 1, "open {open}: the Create request still awaited");
        arrive_at(&mut world, 99958, Vec3::splat(1.0), point);
        tool.update(&mut world, &settings, None, (0.0, 0.0), true, Mods::default());
        assert_eq!(sent_defaults(&tool), (0, 0), "open {open}: nor one of another size");
    }
}

/// With the build tools closed, a Create prim answers its own request, not
/// the copy asked after it: the copy is still awaited, and the prim takes
/// the new objects' look as with the tools open.
#[test]
fn a_create_prim_with_the_tools_closed_answers_no_copy() {
    use crate::ui::context::flags::{OBJECT_COPY, OBJECT_MODIFY, OBJECT_TRANSFER, OBJECT_YOU_OWNER};
    let full = OBJECT_YOU_OWNER | OBJECT_MODIFY | OBJECT_COPY | OBJECT_TRANSFER;
    let (mut world, mut tool, mut settings) = fixture();
    tool.expect_new_defaults(None);
    tool.expect_copies(&world, 1);
    tool.close(&mut world, &mut settings);
    tool.out.clear();
    let prim = arrive_created(&mut world, 99955, full);
    tool.update(&mut world, &settings, None, (0.0, 0.0), true, Mods::default());
    assert!(tool.new_asked.is_empty(), "the Create request is answered");
    assert_eq!(tool.copies_asked.len(), 1, "the copy is still awaited");
    assert_eq!(sent_defaults(&tool), (1, 1));
    assert!(tool.selection.is_empty(), "nothing selected with the tools closed");
    assert!(tool.copies_known.contains(&world.objects.get(prim).unwrap().full_id));
    arrive_created(&mut world, 99956, full);
    tool.update(&mut world, &settings, None, (0.0, 0.0), true, Mods::default());
    assert!(tool.copies_asked.is_empty(), "then the copy");
    assert!(!tool.creating(std::time::Instant::now()));
}

/// A prim asked for and not back yet holds the import preview's anchor
/// (any size: the region's answer names no request) until it arrives, or
/// for the build tools' 15 s at most.
#[test]
fn a_prim_on_its_way_holds_the_preview_anchor() {
    use crate::ui::context::flags::{OBJECT_COPY, OBJECT_MODIFY, OBJECT_TRANSFER, OBJECT_YOU_OWNER};
    let full = OBJECT_YOU_OWNER | OBJECT_MODIFY | OBJECT_COPY | OBJECT_TRANSFER;
    let (mut world, mut tool, settings) = fixture();
    let now = std::time::Instant::now();
    assert!(!tool.creating(now));
    tool.expect_created(&world);
    tool.expect_new_defaults(None);
    assert!(tool.creating(std::time::Instant::now()), "on its way");
    arrive_created(&mut world, 99970, full);
    tool.pick_up_created(&mut world, &settings);
    assert!(!tool.creating(std::time::Instant::now()), "arrived");
    tool.expect_new_defaults(None);
    let later = std::time::Instant::now() + std::time::Duration::from_secs(16);
    assert!(!tool.creating(later), "refused by the region: given up after 15 s");
    // an inventory rez: the Create tool's prim takes no look, and is still
    // awaited until it comes
    tool.expect_new_defaults(None);
    tool.forget_new_defaults();
    assert!(tool.creating(std::time::Instant::now()));
    arrive_created(&mut world, 99971, full);
    tool.pick_up_created(&mut world, &settings);
    assert!(!tool.creating(std::time::Instant::now()));
    // a given-up anchor's prim, claimed by the import window
    tool.expect_new_defaults(None);
    tool.mark_anchor();
    tool.created_elsewhere();
    assert!(!tool.creating(std::time::Instant::now()));
}

/// A dropped anchor's prim, in a frame's order: the build tools' update
/// leaves it to the anchor, then the import window's claim answers the
/// anchor's request with it, so a later prim of the same size and place is
/// never taken for the anchor.
#[test]
fn a_dropped_anchors_prim_answers_its_request_in_the_frames_order() {
    let (mut world, mut tool, mut settings) = fixture();
    tool.close(&mut world, &mut settings);
    let point = anchor_point(&world);
    let scale = Vec3::new(0.3, 0.4, 0.5);
    tool.expect_new_defaults(None);
    tool.note_placed(scale, point);
    tool.mark_anchor();
    tool.expect_created(&world);
    let first = arrive_at(&mut world, 99993, scale, point);
    tool.update(&mut world, &settings, None, (0.0, 0.0), true, Mods::default());
    assert!(tool.awaited_anchor(&world, first), "left to the anchor");
    let mut dropped = vec![crate::imports::local::Unclaimed {
        at: std::time::Instant::now(),
        scale,
        point,
        known: Default::default(),
    }];
    let mut claimed = std::collections::HashSet::new();
    let created = crate::imports::local::created_prims(&world);
    tool.claim_dropped(&mut dropped, &mut claimed, &created, std::time::Instant::now());
    assert!(dropped.is_empty(), "claimed");
    assert!(!tool.new_asked.iter().any(|asked| asked.anchor), "the anchor's request is answered");
    let second = arrive_at(&mut world, 99994, scale, point);
    assert!(!tool.awaited_anchor(&world, second), "a later prim is not the anchor's");
}

/// A copy or a rez asked while a preview anchor is on its way gives the
/// anchor up: nothing tells their prims apart (the anchor may be refused,
/// the rez of its size nearby). Each prim answers a request untouched (no
/// anchor look, not taken for the anchor), with the build tools open or
/// closed, and the hold lasts until both came.
#[test]
fn a_rez_while_an_anchor_is_on_its_way_gives_the_anchor_up() {
    for open in [true, false] {
        let (mut world, mut tool, mut settings) = fixture();
        if !open {
            tool.close(&mut world, &mut settings);
        }
        let point = anchor_point(&world);
        let scale = Vec3::new(0.3, 0.4, 0.5);
        tool.expect_new_defaults(None);
        tool.note_placed(scale, point);
        tool.mark_anchor();
        tool.expect_created(&world);
        tool.forget_new_defaults();
        tool.expect_copies(&world, 1);
        assert!(tool.take_anchor_abandoned(), "open {open}: given up");
        assert!(!tool.take_anchor_abandoned(), "open {open}: said once");
        tool.out.clear();
        // a prim of the anchor's size and place: not the anchor's any more
        let first = arrive_at(&mut world, 99990, scale, point);
        tool.update(&mut world, &settings, None, (0.0, 0.0), true, Mods::default());
        assert!(!tool.awaited_anchor(&world, first), "open {open}");
        assert_eq!(sent_defaults(&tool), (0, 0), "open {open}: no look");
        assert!(tool.creating(std::time::Instant::now()), "open {open}: one more on its way");
        arrive_at(&mut world, 99991, scale, point);
        tool.update(&mut world, &settings, None, (0.0, 0.0), true, Mods::default());
        assert_eq!(sent_defaults(&tool), (0, 0), "open {open}");
        assert!(
            tool.copies_asked.is_empty() && tool.new_asked.is_empty(),
            "open {open}: both answered"
        );
    }
}
/// Copies selected as they come (Ctrl+D) hold the anchor until they
/// arrive: they come created-selected too.
#[test]
fn selected_copies_hold_the_preview_anchor_until_they_arrive() {
    use crate::ui::context::flags::{OBJECT_COPY, OBJECT_MODIFY, OBJECT_MOVE, OBJECT_TRANSFER, OBJECT_YOU_OWNER};
    let full = OBJECT_YOU_OWNER | OBJECT_MODIFY | OBJECT_COPY | OBJECT_TRANSFER;
    let (mut world, mut tool, settings) = fixture();
    let handle = world.main_region.unwrap();
    let mut update = crate::demo::action_avatar(false);
    update.local_id = 99990;
    update.full_id = Uuid::new_v4();
    update.parent_id = 0;
    update.pcode = aurora_prim::params::LL_PCODE_VOLUME;
    update.update_flags = OBJECT_MOVE | full;
    let original = world.objects.upsert(handle, update);
    tool.click_select(&mut world, &settings, Some(original), false);
    tool.duplicate(&mut world, &settings, Vec3::X, true);
    assert!(tool.creating(std::time::Instant::now()), "the copy is on its way");
    arrive_created(&mut world, 99992, full);
    tool.pick_up_created(&mut world, &settings);
    assert!(!tool.creating(std::time::Instant::now()), "the copy arrived");
    assert_eq!(sent_defaults(&tool), (0, 0), "a copy takes no new look");
}

/// With the build tools closed, a copy or a rez that arrives answers its
/// wait as it does with them open, and the anchor is free at once.
#[test]
fn copies_arriving_while_the_build_tools_are_closed_free_the_anchor() {
    use crate::ui::context::flags::{OBJECT_COPY, OBJECT_MODIFY, OBJECT_TRANSFER, OBJECT_YOU_OWNER};
    let full = OBJECT_YOU_OWNER | OBJECT_MODIFY | OBJECT_COPY | OBJECT_TRANSFER;
    let (mut world, mut tool, mut settings) = fixture();
    tool.close(&mut world, &mut settings);
    tool.expect_copies(&world, 2);
    tool.update(&mut world, &settings, None, (0.0, 0.0), true, Mods::default());
    assert!(tool.creating(std::time::Instant::now()), "nothing arrived yet");
    arrive_created(&mut world, 99995, full);
    tool.update(&mut world, &settings, None, (0.0, 0.0), true, Mods::default());
    assert!(tool.creating(std::time::Instant::now()), "one still to come");
    arrive_created(&mut world, 99996, full);
    tool.update(&mut world, &settings, None, (0.0, 0.0), true, Mods::default());
    assert!(!tool.creating(std::time::Instant::now()), "both arrived");
}

/// The prims flagged created-selected, as the app lists them for the
/// import window (`App::created_prims`).
fn created_prims(world: &World) -> Vec<crate::imports::local::Created> {
    world
        .objects
        .iter()
        .filter(|(_, o)| o.parent_id == 0 && o.update_flags & FLAGS_CREATE_SELECTED != 0)
        .map(|(_, o)| crate::imports::local::Created {
            id: o.full_id,
            local_id: o.key.local_id,
            scale: o.scale,
            position: world.region_offset(o.key.region).unwrap_or_default() + o.position,
        })
        .collect()
}

/// Ctrl+D with the build tools closed, then the anchor: it waits until the
/// copy arrives, is armed and sent with the copy known, and its own prim is
/// the one the preview goes on.
#[test]
fn a_copy_made_before_the_anchor_is_never_its_prim() {
    use crate::imports::local::{Anchor, Rez};
    use crate::ui::context::flags::{OBJECT_COPY, OBJECT_MODIFY, OBJECT_TRANSFER, OBJECT_YOU_OWNER};
    let full = OBJECT_YOU_OWNER | OBJECT_MODIFY | OBJECT_COPY | OBJECT_TRANSFER;
    let (mut world, mut tool, mut settings) = fixture();
    tool.expect_copies(&world, 1);
    tool.close(&mut world, &mut settings);
    let now = std::time::Instant::now();
    assert!(tool.creating(now), "no anchor while the copy is on its way");
    // armed meanwhile; the copy arrives
    let mut rez = Rez {
        entry: Uuid::new_v4(),
        known: Default::default(),
        anchor: Some(Anchor::Armed),
        scale: None,
        point: None,
    };
    let copy = arrive_created(&mut world, 99991, full);
    tool.update(&mut world, &settings, None, (0.0, 0.0), true, Mods::default());
    assert!(!tool.creating(now), "the copy came: the anchor may go");
    // placed where the copy stands, of its size: the worst case
    let (scale, point) = {
        let o = world.objects.get(copy).unwrap();
        (o.scale, world.region_offset(o.key.region).unwrap_or_default() + o.position)
    };
    let known = created_prims(&world).iter().map(|prim| prim.id).collect();
    rez.sent(now, scale, point, known);
    tool.expect_new_defaults(None);
    tool.note_placed(scale, point);
    tool.mark_anchor();
    let mut claimed = std::collections::HashSet::new();
    let mut target = |tool: &mut BuildTool, world: &World| tool.anchor_target(&rez, &mut claimed, &created_prims(world), now);
    assert_eq!(target(&mut tool, &world), None, "the copy is not the anchor");
    // the anchor's own prim, of the same size, at the same place
    let own = arrive_created(&mut world, 99990, full);
    {
        let (copy_position, copy_scale) = {
            let o = world.objects.get(copy).unwrap();
            (o.position, o.scale)
        };
        let o = world.objects.get_mut(own).unwrap();
        o.position = copy_position;
        o.scale = copy_scale;
    }
    tool.update(&mut world, &settings, None, (0.0, 0.0), true, Mods::default());
    let own_id = world.objects.get(own).unwrap().full_id;
    assert_eq!(target(&mut tool, &world), Some(own_id));
}

/// The import window with a Preview armed for one row, as `App` holds it:
/// the anchor flow below runs through `Imports::send_anchor` and
/// `Imports::poll_rez`, the calls `App::place_preview_anchor` and
/// `App::poll_local_rez` make each frame.
fn armed_preview(world: &World) -> crate::imports::Imports {
    // a mesh row, as the Preview places: its prim found takes the row's
    // preview (`local_targets`)
    let draft = crate::imports::tests::mesh_fixture();
    let source = Ok(crate::imports::Source::Mesh(Box::new(draft)));
    let entry = crate::imports::Entry::new("anchor.dae".into(), source, Default::default());
    let mut imports = crate::imports::Imports::default();
    imports.local_rez = Some(crate::imports::local::Rez {
        entry: entry.id,
        known: crate::imports::local::created_known(world),
        anchor: Some(crate::imports::local::Anchor::Armed),
        scale: None,
        point: None,
    });
    imports.entries.push(entry);
    imports
}

/// The last request asked `seconds` ago (the clock cannot be moved).
fn asked_ago(tool: &mut BuildTool, seconds: u64) {
    let ago = std::time::Instant::now().checked_sub(std::time::Duration::from_secs(seconds));
    if let (Some(asked), Some(ago)) = (tool.new_asked.back_mut(), ago) {
        asked.at = ago;
    }
}

/// A point of the demo region, in the world frame, near the agent.
fn anchor_point(world: &World) -> Vec3 {
    let o = world.objects.get(object(world, 99610)).unwrap();
    world.region_offset(o.key.region).unwrap_or_default() + o.position + Vec3::new(1.0, 0.0, 0.0)
}

/// A created prim of ours of `scale`, standing at `point` (world frame).
fn arrive_at(world: &mut World, local_id: u32, scale: Vec3, point: Vec3) -> usize {
    use crate::ui::context::flags::{OBJECT_COPY, OBJECT_MODIFY, OBJECT_TRANSFER, OBJECT_YOU_OWNER};
    let idx = arrive_created(world, local_id, OBJECT_YOU_OWNER | OBJECT_MODIFY | OBJECT_COPY | OBJECT_TRANSFER);
    let region = world.objects.get(idx).unwrap().key.region;
    let offset = world.region_offset(region).unwrap_or_default();
    let o = world.objects.get_mut(idx).unwrap();
    o.scale = scale;
    o.position = point - offset;
    idx
}

/// The rez's size as sent (`Rez::sent`).
fn sent_scale(imports: &crate::imports::Imports) -> Vec3 {
    imports.local_rez.as_ref().and_then(|rez| rez.scale).expect("anchor sent")
}

/// The whole sequence through the app's calls: Ctrl+D, Build closed,
/// Preview armed, a click while the copy is on its way (waits), the copy
/// arriving at the very place and size the anchor will have, the click
/// again (sent, the copy known), then the anchor's own prim: the preview
/// goes on it, never on the copy.
#[test]
fn a_duplicate_before_the_preview_anchor_never_takes_the_preview() {
    use crate::ui::context::flags::{OBJECT_COPY, OBJECT_MODIFY, OBJECT_MOVE, OBJECT_TRANSFER, OBJECT_YOU_OWNER};
    let full = OBJECT_YOU_OWNER | OBJECT_MODIFY | OBJECT_COPY | OBJECT_TRANSFER;
    let (mut world, mut tool, mut settings) = fixture();
    let handle = world.main_region.unwrap();
    let mut update = crate::demo::action_avatar(false);
    update.local_id = 99980;
    update.full_id = Uuid::new_v4();
    update.parent_id = 0;
    update.pcode = aurora_prim::params::LL_PCODE_VOLUME;
    update.update_flags = OBJECT_MOVE | full;
    let original = world.objects.upsert(handle, update);
    tool.click_select(&mut world, &settings, Some(original), false);
    tool.duplicate(&mut world, &settings, Vec3::X, true);
    tool.close(&mut world, &mut settings);
    let mut imports = armed_preview(&world);
    let (point, size, now) = (anchor_point(&world), Some(Vec3::new(0.3, 0.4, 0.5)), std::time::Instant::now());
    let click = |imports: &mut crate::imports::Imports, tool: &mut BuildTool, world: &mut World| {
        imports.send_anchor(tool, world, &settings, size, point, None, (0.0, 0.0), now)
    };
    assert!(!click(&mut imports, &mut tool, &mut world), "the copy is on its way");
    assert_eq!(imports.message, aurora_i18n::tr!("import-try-anchor-wait"));
    // the copy arrives where the anchor will stand, of its size
    let scale = Vec3::new(0.3, 0.4, 0.5);
    let copy = arrive_at(&mut world, 99981, scale, point);
    tool.update(&mut world, &settings, None, (0.0, 0.0), true, Mods::default());
    assert!(click(&mut imports, &mut tool, &mut world), "sent");
    assert!(imports.message.is_empty());
    assert!((sent_scale(&imports) - scale).abs().max_element() < 1e-4, "the size the copy has");
    // the app's frame: the build tools, then `place_rez`
    let poll = |imports: &mut crate::imports::Imports, tool: &mut BuildTool, world: &mut World| {
        tool.update(world, &settings, None, (0.0, 0.0), true, Mods::default());
        imports.place_rez(tool, world, &settings, false, now)
    };
    let row = imports.entries[0].id;
    let copy_id = world.objects.get(copy).unwrap().full_id;
    assert_eq!(poll(&mut imports, &mut tool, &mut world), None, "the copy is not the anchor");
    assert!(imports.local_targets.is_empty(), "the copy shows no preview");
    let own = arrive_at(&mut world, 99982, scale, point);
    let own_id = world.objects.get(own).unwrap().full_id;
    assert_eq!(poll(&mut imports, &mut tool, &mut world), Some(row), "placed");
    assert_eq!(
        imports.local_targets.keys().copied().collect::<Vec<_>>(),
        vec![own_id],
        "the preview goes on its own prim"
    );
    assert_eq!(imports.local_targets[&own_id].entry, row);
    assert!(!imports.local_targets.contains_key(&copy_id));
    assert!(imports.local_rez.is_none());
    assert!(!tool.selection.iter().any(|key| world.objects.index_of(key) == Some(copy)));
}

/// A Create request given up (15 s) can still be answered: the Preview's
/// click near where it was asked, with its size, sends nothing until it no
/// longer counts; the anchor sent then takes its own prim.
#[test]
fn a_late_create_request_keeps_the_preview_from_its_place() {
    let (mut world, mut tool, mut settings) = fixture();
    let point = anchor_point(&world);
    let size = Some(Vec3::new(0.3, 0.4, 0.5));
    let start = std::time::Instant::now();
    // a Create click of that size there, its prim not back
    tool.expect_new_defaults(None);
    tool.note_placed(Vec3::new(0.3, 0.4, 0.5), point);
    tool.close(&mut world, &mut settings);
    let mut imports = armed_preview(&world);
    let later = start + std::time::Duration::from_secs(20);
    assert!(!imports.send_anchor(&mut tool, &mut world, &settings, size, point, None, (0.0, 0.0), later));
    assert_eq!(imports.message, aurora_i18n::tr!("import-try-anchor-wait"));
    let elsewhere = point + Vec3::new(9.0, 0.0, 0.0);
    // past a minute its prim is not expected, but could still come: never
    // taken for the anchor's, and the anchor waits for a confirming click
    let much_later = start + std::time::Duration::from_secs(80);
    let click = |imports: &mut crate::imports::Imports, tool: &mut BuildTool, world: &mut World, at, place| {
        imports.send_anchor(tool, world, &settings, size, place, None, (0.0, 0.0), at)
    };
    assert!(!click(&mut imports, &mut tool, &mut world, much_later, point), "asks first");
    assert_eq!(imports.message, aurora_i18n::tr!("import-try-anchor-unsure"));
    // a click elsewhere confirms nothing; one too late neither
    assert!(!click(
        &mut imports,
        &mut tool,
        &mut world,
        much_later,
        point + Vec3::new(3.0, 0.0, 0.0)
    ));
    let too_late = much_later + crate::imports::local::ANCHOR_CONFIRM;
    assert!(!click(&mut imports, &mut tool, &mut world, too_late, point), "a new question");
    // confirmed by a second click: sent, and the old request forgotten so
    // the anchor's own prim is taken
    let (mut world, mut tool, mut settings) = fixture();
    tool.expect_new_defaults(None);
    tool.note_placed(Vec3::new(0.3, 0.4, 0.5), point);
    asked_ago(&mut tool, 80);
    tool.close(&mut world, &mut settings);
    let mut imports = armed_preview(&world);
    let click = |imports: &mut crate::imports::Imports, tool: &mut BuildTool, world: &mut World, at| {
        imports.send_anchor(tool, world, &settings, size, point, None, (0.0, 0.0), at)
    };
    let now = std::time::Instant::now();
    assert!(!click(&mut imports, &mut tool, &mut world, now));
    let second = now + std::time::Duration::from_secs(2);
    assert!(click(&mut imports, &mut tool, &mut world, second), "confirmed");
    assert!(imports.message.is_empty());
    let scale = sent_scale(&imports);
    let own = arrive_at(&mut world, 99988, scale, point);
    let own_id = world.objects.get(own).unwrap().full_id;
    tool.update(&mut world, &settings, None, (0.0, 0.0), true, Mods::default());
    let found = imports.poll_rez(&mut tool, &mut world, &settings, false, second);
    assert_eq!(found.map(|(_, target)| target), Some(own_id));
    // an earlier prim arriving after the anchor is sent, past a minute and
    // unconfirmed: the anchor waits, so it is never the anchor's
    let (mut world, mut tool, mut settings) = fixture();
    tool.expect_new_defaults(None);
    tool.note_placed(Vec3::new(0.3, 0.4, 0.5), point);
    asked_ago(&mut tool, 80);
    tool.close(&mut world, &mut settings);
    let mut imports = armed_preview(&world);
    let now = std::time::Instant::now();
    assert!(!click(&mut imports, &mut tool, &mut world, now));
    let stray = arrive_at(&mut world, 99989, Vec3::new(0.3, 0.4, 0.5), point);
    tool.update(&mut world, &settings, None, (0.0, 0.0), true, Mods::default());
    assert!(imports.poll_rez(&mut tool, &mut world, &settings, false, now).is_none());
    assert!(!tool.awaited_anchor(&world, stray));
    // and elsewhere at once, while one is late here
    let (mut world, mut tool, mut settings) = fixture();
    tool.expect_new_defaults(None);
    tool.note_placed(Vec3::new(0.3, 0.4, 0.5), point);
    tool.close(&mut world, &mut settings);
    let mut imports = armed_preview(&world);
    assert!(imports.send_anchor(&mut tool, &mut world, &settings, size, elsewhere, None, (0.0, 0.0), later));
}

/// More late requests than are remembered: the oldest one's place is
/// gone, but not its size, so an anchor of that size asks first wherever it
/// goes, and a confirmed one takes its own prim; another size is placed at
/// once.
#[test]
fn an_evicted_late_request_still_asks_before_the_preview() {
    let (mut world, mut tool, mut settings) = fixture();
    let point = anchor_point(&world);
    let size = Some(Vec3::new(0.3, 0.4, 0.5));
    // the oldest at the anchor's place, sixteen more far from it
    for n in 0..17u64 {
        tool.expect_new_defaults(None);
        tool.note_placed(Vec3::new(0.3, 0.4, 0.5), point + Vec3::new(0.0, 40.0 * n as f32, 0.0));
        asked_ago(&mut tool, 200 - n);
    }
    tool.close(&mut world, &mut settings);
    let mut imports = armed_preview(&world);
    let now = std::time::Instant::now();
    let click = |imports: &mut crate::imports::Imports, tool: &mut BuildTool, world: &mut World, size, at| {
        imports.send_anchor(tool, world, &settings, size, point, None, (0.0, 0.0), at)
    };
    assert!(
        !click(&mut imports, &mut tool, &mut world, size, now),
        "its place is gone: asks first"
    );
    assert_eq!(imports.message, aurora_i18n::tr!("import-try-anchor-unsure"));
    assert!(!tool.late.iter().any(|late| late.point.distance(point) < 1.0), "evicted");
    // another size is placed at once
    let mut other = armed_preview(&world);
    let bigger = Some(Vec3::new(0.6, 0.6, 0.6));
    assert!(click(&mut other, &mut tool, &mut world, bigger, now));
    let other_scale = sent_scale(&other);
    let other_prim = arrive_at(&mut world, 99970, other_scale, point);
    tool.update(&mut world, &settings, None, (0.0, 0.0), true, Mods::default());
    let other_id = world.objects.get(other_prim).unwrap().full_id;
    assert_eq!(
        other.poll_rez(&mut tool, &mut world, &settings, false, now).map(|(_, t)| t),
        Some(other_id)
    );
    // the evicted size, confirmed: sent, its own prim taken
    let second = now + std::time::Duration::from_secs(2);
    assert!(click(&mut imports, &mut tool, &mut world, size, second), "confirmed");
    let scale = sent_scale(&imports);
    let own = arrive_at(&mut world, 99971, scale, point);
    tool.update(&mut world, &settings, None, (0.0, 0.0), true, Mods::default());
    let own_id = world.objects.get(own).unwrap().full_id;
    assert_eq!(
        imports.poll_rez(&mut tool, &mut world, &settings, false, second).map(|(_, t)| t),
        Some(own_id)
    );
    assert!(!tool.late_unsure_near(Vec3::new(0.3, 0.4, 0.5), point, second), "acknowledged");
}

/// Evicted sizes within a millimetre of each other are each kept: an
/// anchor whose size only the second one matches still asks first.
#[test]
fn evicted_sizes_close_together_are_each_kept() {
    let (mut world, mut tool, mut settings) = fixture();
    let point = anchor_point(&world);
    let sizes = [Vec3::new(0.3, 0.4, 0.5), Vec3::new(0.3008, 0.4, 0.5)];
    for n in 0..18u64 {
        tool.expect_new_defaults(None);
        let size = sizes.get(n as usize).copied().unwrap_or(Vec3::splat(0.9));
        tool.note_placed(size, point + Vec3::new(0.0, 40.0 * (n + 1) as f32, 0.0));
        asked_ago(&mut tool, 200 - n);
    }
    tool.close(&mut world, &mut settings);
    let mut imports = armed_preview(&world);
    let now = std::time::Instant::now();
    let size = Some(Vec3::new(0.3016, 0.4, 0.5));
    assert!(!imports.send_anchor(&mut tool, &mut world, &settings, size, point, None, (0.0, 0.0), now));
    assert_eq!(imports.message, aurora_i18n::tr!("import-try-anchor-unsure"));
    // the second, evicted request's prim arriving: not the preview
    let stray = arrive_at(&mut world, 99972, sizes[1], point);
    tool.update(&mut world, &settings, None, (0.0, 0.0), true, Mods::default());
    assert!(imports.poll_rez(&mut tool, &mut world, &settings, false, now).is_none());
    assert!(!tool.awaited_anchor(&world, stray));
}

/// The frame's order through the app's calls: an anchor dropped while its
/// prim is on its way, then a rez dropped selected, which gives the anchor
/// up (`BuildTool::expect_copies`), then a prim of the anchor's size and
/// place: the build tools' update answers the anchor's request with it,
/// untouched, the rez stays awaited, the import window's poll forgets the
/// dropped anchor, and the hold covers the rest; the next prim answers the
/// rez. A sent anchor given up this way says it was not placed.
#[test]
fn a_given_up_anchor_and_a_rez_settle_in_the_frames_order() {
    let (mut world, mut tool, mut settings) = fixture();
    tool.close(&mut world, &mut settings);
    let mut imports = armed_preview(&world);
    let (point, now) = (anchor_point(&world), std::time::Instant::now());
    let size = Some(Vec3::new(0.3, 0.4, 0.5));
    assert!(imports.send_anchor(&mut tool, &mut world, &settings, size, point, None, (0.0, 0.0), now));
    let scale = sent_scale(&imports);
    imports.drop_local_rez();
    assert_eq!(imports.anchors_dropped.len(), 1);
    tool.forget_new_defaults();
    tool.expect_copies(&world, 1);
    arrive_at(&mut world, 99984, scale, point);
    tool.update(&mut world, &settings, None, (0.0, 0.0), true, Mods::default());
    assert!(imports.poll_rez(&mut tool, &mut world, &settings, false, now).is_none());
    assert!(imports.anchors_dropped.is_empty(), "forgotten");
    assert!(imports.message.is_empty(), "a dropped anchor says nothing");
    assert!(!tool.new_asked.iter().any(|asked| asked.anchor), "the anchor's request is answered");
    assert_eq!(tool.copies_asked.len(), 1, "the rez is still awaited");
    assert!(tool.creating(std::time::Instant::now()));
    arrive_at(&mut world, 99985, scale, point);
    tool.update(&mut world, &settings, None, (0.0, 0.0), true, Mods::default());
    assert!(tool.copies_asked.is_empty(), "then the rez");
    // a sent anchor, then a rez: the window says it was not placed
    let (mut world, mut tool, mut settings) = fixture();
    tool.close(&mut world, &mut settings);
    let mut imports = armed_preview(&world);
    assert!(imports.send_anchor(&mut tool, &mut world, &settings, size, point, None, (0.0, 0.0), now));
    tool.expect_copies(&world, 1);
    arrive_at(&mut world, 99986, scale, point);
    tool.update(&mut world, &settings, None, (0.0, 0.0), true, Mods::default());
    assert!(
        imports.poll_rez(&mut tool, &mut world, &settings, false, now).is_none(),
        "not the preview's"
    );
    assert!(imports.local_rez.is_none());
    assert_eq!(imports.message, aurora_i18n::tr!("import-try-anchor-overlap"));
}

/// A prim of the anchor's size and place that an earlier request also fits,
/// one the build tools stopped waiting for, is that request's (the region
/// answers in order): the anchor waits for the next one. Each late request
/// answers once, and only for a while.
#[test]
fn a_late_request_at_the_anchors_place_keeps_its_prim() {
    use crate::imports::local::{Anchor, Created, Rez};
    let (_world, mut tool, _settings) = fixture();
    let size = Vec3::new(0.3, 0.4, 0.5);
    let point = Vec3::new(120.0, 80.0, 22.0);
    let start = std::time::Instant::now();
    // an earlier anchor (or Create click) at the same place, given up
    tool.expect_new_defaults(None);
    tool.note_placed(size, point);
    tool.mark_anchor();
    let later = start + std::time::Duration::from_secs(20);
    assert!(!tool.creating(later), "given up after 15 s");
    // the window does not send the anchor there meanwhile (`late_near`):
    // the earlier request may have been refused and leave no prim
    assert!(tool.late_near(size, point + Vec3::new(1.5, 0.0, 0.0), later));
    assert!(!tool.late_near(size, point + Vec3::new(9.0, 0.0, 0.0), later), "farther away");
    assert!(!tool.late_near(size * 1.01, point, later), "of another size");
    // what stands behind it, should an anchor be sent there anyway
    let mut rez = Rez {
        entry: Uuid::new_v4(),
        known: Default::default(),
        anchor: Some(Anchor::Armed),
        scale: None,
        point: None,
    };
    rez.sent(later, size, point, Default::default());
    let prim = |local_id: u32| Created {
        id: Uuid::from_u128(local_id as u128),
        local_id,
        scale: size,
        position: point + Vec3::new(0.0, 0.0, 0.25),
    };
    let mut claimed = std::collections::HashSet::new();
    let mut target = |tool: &mut BuildTool, created: &[Created], now| tool.anchor_target(&rez, &mut claimed, created, now);
    assert_eq!(target(&mut tool, &[prim(11)], later), None, "the earlier request's prim");
    assert_eq!(target(&mut tool, &[prim(11), prim(12)], later), Some(prim(12).id), "then its own");
    assert_eq!(
        target(&mut tool, &[prim(13)], later),
        Some(prim(13).id),
        "the late request answered once"
    );
    // past a minute a late request keeps the anchor waiting no more, but
    // its prim could still come: it still answers it, never the anchor
    tool.expect_new_defaults(None);
    tool.note_placed(size, point);
    let much_later = later + std::time::Duration::from_secs(16 + 60);
    assert!(!tool.creating(later + std::time::Duration::from_secs(16)));
    assert!(!tool.late_near(size, point, much_later), "no wait past a minute");
    assert!(tool.late_unsure_near(size, point, much_later), "but it could still come");
    assert_eq!(target(&mut tool, &[prim(14)], much_later), None, "its prim, even past a minute");
    assert_eq!(target(&mut tool, &[prim(14), prim(15)], much_later), Some(prim(15).id));
    // forgotten once the person places the anchor there anyway
    tool.expect_new_defaults(None);
    tool.note_placed(size, point);
    let last = much_later + std::time::Duration::from_secs(80);
    assert!(tool.late_unsure_near(size, point, last));
    tool.forget_late_near(size, point);
    assert!(!tool.late_unsure_near(size, point, last));
}

/// A prim taken for a given-up anchor's while a rez is also on its way may
/// have been the rez: the anchor stays held until its own wait ends.
#[test]
fn an_unsure_anchor_claim_keeps_the_hold() {
    let (world, mut tool, _settings) = fixture();
    tool.expect_new_defaults(None);
    tool.mark_anchor();
    tool.forget_new_defaults();
    tool.expect_copies(&world, 1);
    // the import window claims a prim for the given-up anchor
    tool.created_elsewhere();
    // then the build tools take the rez's reply
    tool.copies_asked.pop_front();
    assert!(tool.creating(std::time::Instant::now()), "the anchor's own prim may still come");
    assert!(!tool.creating(std::time::Instant::now() + std::time::Duration::from_secs(16)));
    // with nothing else on its way the claim is sure
    tool.expect_new_defaults(None);
    tool.mark_anchor();
    tool.created_elsewhere();
    assert!(!tool.creating(std::time::Instant::now()));
}

/// A Create request the region refused takes its place and rotation away
/// with it: the next prim does not move there.
#[test]
fn a_refused_prim_takes_its_place_away_with_it() {
    use crate::ui::context::flags::{OBJECT_COPY, OBJECT_MODIFY, OBJECT_TRANSFER, OBJECT_YOU_OWNER};
    let full = OBJECT_YOU_OWNER | OBJECT_MODIFY | OBJECT_COPY | OBJECT_TRANSFER;
    let (mut world, mut tool, settings) = fixture();
    let anchor = arrive_created(&mut world, 99994, full);
    let (handle, before) = {
        let o = world.objects.get(anchor).unwrap();
        (o.key.region, o.position)
    };
    tool.expect_new_defaults(Some((handle, Vec3::new(9.0, 9.0, 9.0), Quat::IDENTITY)));
    tool.mark_anchor();
    assert!(
        !tool.creating(std::time::Instant::now() + std::time::Duration::from_secs(16)),
        "refused: given up"
    );
    tool.expect_new_defaults(None);
    tool.mark_anchor();
    tool.apply_anchor_defaults(&mut world, anchor, &settings);
    assert_eq!(
        world.objects.get(anchor).unwrap().position,
        before,
        "not moved to the refused prim's place"
    );
    assert_eq!(sent_defaults(&tool), (1, 1), "its own look and flags");
}

#[test]
fn a_created_prim_takes_the_object_next_owner_rights_only_while_the_region_lacks_them() {
    use crate::ui::context::flags::{OBJECT_COPY, OBJECT_MODIFY, OBJECT_TRANSFER, OBJECT_YOU_OWNER};
    use aurora_net::build::BuildCmd;
    let full = OBJECT_YOU_OWNER | OBJECT_MODIFY | OBJECT_COPY | OBJECT_TRANSFER;
    let (mut world, mut tool, settings) = fixture();
    let next_owner = |tool: &BuildTool| {
        tool.out
            .iter()
            .filter_map(|c| match c {
                NetCommand::Build(BuildCmd::SetNewObjectNextOwner {
                    modify, copy, transfer, ..
                }) => Some((*modify, *copy, *transfer)),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    // The region has them (posted this session, Second Life): nothing sent.
    tool.expect_created(&world);
    tool.expect_new_defaults(None);
    arrive_created(&mut world, 99960, full);
    tool.pick_up_created(&mut world, &settings);
    assert!(next_owner(&tool).is_empty());
    // Not posted yet, or OpenSim: the Legacy defaults, no copy keeps transfer.
    tool.out.clear();
    tool.default_object_perms = Some(crate::creation_permissions::Defaults::default().objects);
    tool.expect_created(&world);
    tool.expect_new_defaults(None);
    arrive_created(&mut world, 99961, full);
    tool.pick_up_created(&mut world, &settings);
    assert_eq!(next_owner(&tool), [(false, false, true)]);
    // It goes before the flags, as applyDefaultBuildPreferences sends them.
    let order: Vec<_> = tool
        .out
        .iter()
        .filter_map(|c| match c {
            NetCommand::Build(BuildCmd::SetNewObjectNextOwner { .. }) => Some(0),
            NetCommand::Build(BuildCmd::SetFlags { .. }) => Some(1),
            _ => None,
        })
        .collect();
    assert_eq!(order, [0, 1]);
}

#[test]
fn preexisting_create_flags_are_never_selected_after_ownership_arrives() {
    let (mut world, mut tool, settings) = fixture();
    let idx = object(&world, 99610);
    let o = world.objects.get_mut(idx).unwrap();
    o.owner_id = Uuid::nil();
    o.update_flags |= FLAGS_CREATE_SELECTED;
    tool.expect_created(&world);
    world.objects.get_mut(idx).unwrap().owner_id = world.agent_id;
    tool.pick_up_created(&mut world, &settings);
    assert!(tool.selection.is_empty());
}

#[test]
fn inventory_rez_leaves_create_and_edits_only_the_new_object() {
    for keep_tool in [false, true] {
        let (mut world, mut tool, mut settings) = fixture();
        settings.keep_tool = keep_tool;
        let old = object(&world, 99610);
        world.objects.get_mut(old).unwrap().update_flags |= FLAGS_CREATE_SELECTED;
        tool.click_select(&mut world, &settings, Some(old), false);
        tool.set_tool(Tool::Create);
        assert!(tool.creation_preview_enabled(&settings, false, Mods::default()));
        tool.edit_inventory_rez(&world);
        assert_eq!(tool.tool, Tool::Edit);
        assert!(!tool.creation_preview_enabled(&settings, false, Mods::default()));
        assert!(tool.open && tool.selection.is_empty());
        // The old flagged object is not mistaken for a delayed rez reply.
        tool.update(&mut world, &settings, None, (0.0, 0.0), true, Mods::default());
        assert!(tool.selection.is_empty());

        let mut update = crate::demo::action_avatar(false);
        update.pcode = aurora_prim::params::LL_PCODE_VOLUME;
        update.local_id = 99940;
        update.full_id = crate::demo::action_id(99940);
        update.parent_id = 0;
        update.owner_id = Uuid::nil();
        update.update_flags = FLAGS_CREATE_SELECTED | crate::ui::context::flags::OBJECT_YOU_OWNER;
        let handle = world.objects.get(old).unwrap().key.region;
        world.apply(NetEvent::ObjectUpdates {
            handle,
            objects: vec![update],
        });
        tool.update(&mut world, &settings, None, (0.0, 0.0), true, Mods::default());
        assert_eq!(tool.tool, Tool::Edit);
        assert_eq!(selected(&tool), [99940]);
        assert_eq!(settings.keep_tool, keep_tool);
        assert!(tool.out.iter().any(|command| matches!(
            command,
            NetCommand::Build(BuildCmd::Select { local_ids, .. }) if local_ids == &[99940]
        )));
    }
}

#[test]
fn primitive_creation_still_honors_keep_tool() {
    for keep_tool in [false, true] {
        let (mut world, mut tool, mut settings) = fixture();
        settings.keep_tool = keep_tool;
        tool.set_tool(Tool::Create);
        let point = world.agent.position + Vec3::X * 5.0;
        tool.place(&mut world, &settings, Some(point), None, (0.0, 0.0));
        assert_eq!(tool.tool, if keep_tool { Tool::Create } else { Tool::Edit });
    }
}

#[test]
fn creation_rez_group_reaches_prim_plant_and_demo_properties() {
    let (mut world, mut tool, mut settings) = fixture();
    for event in crate::demo::demo_reply(&NetCommand::RequestGroups) {
        world.apply(event);
    }
    let land = world.groups.groups[0].id;
    let active = Uuid::from_u128(8800);
    let other = Uuid::from_u128(8899);
    let nil = Uuid::nil();
    for (active, parcel, under_land, expected) in [
        (active, Some(land), true, land),
        (active, Some(land), false, active),
        (active, Some(other), true, active),
        (active, Some(nil), true, active),
        (active, None, true, active),
        (nil, Some(land), true, land),
        (nil, Some(land), false, nil),
        (nil, Some(other), true, nil),
        (nil, None, true, nil),
    ] {
        world.apply(NetEvent::ActiveGroup {
            id: active,
            name: "Active group".into(),
            title: "Builder".into(),
        });
        world.parcel = parcel.map(|group_id| {
            Arc::new(aurora_net::ParcelInfo {
                group_id,
                ..Default::default()
            })
        });
        settings.rez_under_land_group = under_land;
        for shape in [0, shapes::shapes().len(), shapes::shapes().len() + 1] {
            settings.create_shape = shape;
            let point = world.agent.position + Vec3::X * 5.0;
            tool.place(&mut world, &settings, Some(point), None, (0.0, 0.0));
            let commands = std::mem::take(&mut tool.out);
            let prims: Vec<_> = commands
                .iter()
                .filter_map(|command| match command {
                    NetCommand::Build(BuildCmd::Add(prim)) => Some(prim),
                    _ => None,
                })
                .collect();
            assert_eq!(prims.len(), 1);
            let prim = prims[0];
            assert_eq!(prim.group_id, expected, "shape {shape}, land mode {under_land}");
            let mut sim = demo_sim::DemoSim::default();
            let command = BuildCmd::Add(prim.clone());
            let events = sim.reply(&world, &command);
            let NetEvent::ObjectUpdates { objects, .. } = &events[0] else {
                panic!("expected created object");
            };
            let id = objects[0].full_id;
            let local_id = objects[0].local_id;
            for event in events {
                world.apply(event);
            }
            let replies = sim.reply(
                &world,
                &BuildCmd::Select {
                    handle: prim.handle,
                    local_ids: vec![local_id],
                },
            );
            let props = replies
                .iter()
                .find_map(|event| match event {
                    NetEvent::ObjectProperties(props) => props.iter().find(|props| props.object_id == id),
                    _ => None,
                })
                .expect("created object properties");
            assert_eq!(props.group_id, expected, "demo must preserve even an empty group");
        }
    }
}

#[test]
fn copy_selection_uses_the_current_rez_group_on_land_and_objects() {
    let (mut world, mut tool, mut settings) = fixture();
    for event in crate::demo::demo_reply(&NetCommand::RequestGroups) {
        world.apply(event);
    }
    let land = world.groups.groups[0].id;
    let active = Uuid::from_u128(8800);
    let nil = Uuid::nil();
    let source = object(&world, 99610);
    let source_key = world.objects.get(source).unwrap().key;
    world.objects.get_mut(source).unwrap().update_flags |= crate::ui::context::flags::OBJECT_COPY;
    let target = object(&world, 99614);
    settings.copy_selection = true;
    settings.copy_centers = true;
    settings.copy_rotates = false;
    for (active, parcel, under_land, expected) in [
        (active, Some(land), true, land),
        (active, Some(land), false, active),
        (active, Some(Uuid::from_u128(8899)), true, active),
        (active, Some(nil), true, active),
        (active, None, true, active),
        (nil, Some(land), true, land),
        (nil, Some(land), false, nil),
        (nil, None, true, nil),
    ] {
        world.apply(NetEvent::ActiveGroup {
            id: active,
            name: "Active group".into(),
            title: "Builder".into(),
        });
        world.parcel = parcel.map(|group_id| {
            Arc::new(aurora_net::ParcelInfo {
                group_id,
                ..Default::default()
            })
        });
        settings.rez_under_land_group = under_land;
        for target in [None, Some(target)] {
            tool.click_select(&mut world, &settings, Some(source), false);
            tool.open_build(Tool::Create);
            tool.out.clear();
            let point = world.agent.position + Vec3::X * 5.0;
            assert!(tool.mouse_down(&mut world, &mut settings, Some(point), target, None, (0.0, 0.0), Mods::default()));
            let copies: Vec<_> = tool
                .out
                .iter()
                .filter_map(|command| match command {
                    NetCommand::Build(BuildCmd::DuplicateOnRay {
                        group_id,
                        local_ids,
                        bypass_raycast,
                        ray_target,
                        copy_centers,
                        copy_rotates,
                        ..
                    }) => {
                        assert_eq!(local_ids, &[99610]);
                        assert_eq!(*bypass_raycast, target.is_none());
                        assert_eq!(*ray_target, target.map_or(nil, |idx| world.objects.get(idx).unwrap().full_id));
                        assert!(*copy_centers && !*copy_rotates);
                        Some(*group_id)
                    }
                    _ => None,
                })
                .collect();
            assert_eq!(copies, [expected]);
            assert_eq!(tool.selection, [source_key], "Copy selection retains the original selection");
        }
    }
}

#[test]
fn primitive_placement_and_deletion_round_trip_through_the_demo_simulator() {
    let (mut world, mut tool, mut settings) = fixture();
    tool.open_build(Tool::Create);
    settings.copy_selection = false;
    let x = world.agent.position.x + 5.0;
    let y = world.agent.position.y + 3.0;
    let point = Vec3::new(x, y, crate::demo::floor_at(x, y));
    tool.mouse_down(&mut world, &mut settings, Some(point), None, None, (0.0, 0.0), Mods::default());
    let mut sim = demo_sim::DemoSim::default();
    for cmd in std::mem::take(&mut tool.out) {
        if let NetCommand::Build(cmd) = cmd {
            for event in sim.reply(&world, &cmd) {
                world.apply(event);
            }
        }
    }
    tool.pick_up_created(&mut world, &settings);
    assert_eq!(tool.selection.len(), 1);
    let key = tool.selection[0];
    assert!(world.objects.get(world.objects.index_of(&key).unwrap()).unwrap().owner_id.is_nil());
    tool.out.clear();
    tool.delete(&mut world);
    assert!(tool.status.is_empty());
    for cmd in std::mem::take(&mut tool.out) {
        if let NetCommand::Build(cmd) = cmd {
            for event in sim.reply(&world, &cmd) {
                world.apply(event);
            }
        }
    }
    assert!(world.objects.index_of(&key).is_none());
}

#[test]
fn select_many_takes_each_linkset_once_in_one_message_and_leaves_attachments_out() {
    let (mut world, mut tool, settings) = seated_fixture(false);
    let root = world.objects.iter().find(|(_, o)| o.key.local_id == 950).unwrap().0;
    let child = world.objects.index_of_uuid(&Uuid::from_u128(951)).unwrap();
    let other = object(&world, 99614);
    let attachment = world
        .objects
        .iter()
        .find(|(i, _)| select_type(&world, *i) == SelectType::Attachment)
        .unwrap()
        .0;
    tool.click_select(&mut world, &settings, Some(other), false);
    tool.out.clear();
    assert!(tool.select_many(&mut world, &settings, &[child, other, root, attachment]));
    // what the Delete question is about: no object that is left out
    assert_eq!(selected_together(&world, &settings, &[child, attachment, other]), [child, other]);
    assert_eq!(selected_together(&world, &settings, &[attachment, child]), [attachment]);
    assert!(selected_together(&world, &settings, &[]).is_empty());
    let keys = |idxs: &[usize]| idxs.iter().map(|&i| world.objects.get(i).unwrap().key).collect::<Vec<_>>();
    assert_eq!(
        tool.selection,
        keys(&[root, other]),
        "the first row is primary, a linkset counts once"
    );
    let selects: Vec<_> = tool
        .out
        .iter()
        .filter_map(|c| match c {
            NetCommand::Build(BuildCmd::Select { local_ids, .. }) => Some(local_ids.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(selects.len(), 1, "one ObjectSelect for the region: {selects:?}");
    let mut sent = selects[0].clone();
    sent.sort_unstable();
    assert_eq!(sent, [950, 951, 99614]);
}

/// "Edit linked" on: a row is still its whole linkset (selectObjectAndFamily).
#[test]
fn select_many_takes_whole_linksets_with_edit_linked_on() {
    let (mut world, mut tool, mut settings) = seated_fixture(false);
    settings.edit_linked = true;
    let root = world.objects.iter().find(|(_, o)| o.key.local_id == 950).unwrap().0;
    let child = world.objects.index_of_uuid(&Uuid::from_u128(951)).unwrap();
    assert!(tool.select_many(&mut world, &settings, &[child]));
    assert!(!tool.selection_linked);
    assert_eq!(tool.selection, [world.objects.get(root).unwrap().key]);
}

/// Area Search's Edit, Delete and Return go through it: the rows chosen, or
/// nothing at all.
#[test]
fn select_many_takes_nothing_while_replace_holds_the_selection() {
    let (mut world, mut tool, settings) = fixture();
    let (edited, row) = (object(&world, 99610), object(&world, 99614));
    let key = |world: &World, idx| world.objects.get(idx).unwrap().key;
    tool.click_select(&mut world, &settings, Some(edited), false);
    let target = world.objects.get(edited).unwrap().full_id;
    tool.replacement.draft = Some(super::replace::Draft {
        target,
        number: 1,
        source: None,
        picking: false,
    });
    assert!(!tool.select_many(&mut world, &settings, &[row]));
    assert_eq!(tool.selection, [key(&world, edited)], "still the object being replaced");
    tool.cancel_replacement(&world);
    // faces picked on the row earlier do not narrow what follows
    tool.faces.insert(key(&world, row), vec![2]);
    assert!(tool.select_many(&mut world, &settings, &[row]));
    assert_eq!(tool.selection, [key(&world, row)]);
    assert!(tool.faces.is_empty());
    // none that can be taken: what was selected stays
    world.rlva_configure(true);
    assert!(world.rlva.receive(&aurora_net::ChatMessage {
        from_name: "Controller".to_owned(),
        source_id: Uuid::from_u128(1),
        owner_id: world.agent_id,
        source_type: aurora_net::ChatSourceType::Object,
        chat_type: aurora_net::ChatType::OwnerSay,
        region: None,
        position: glam::Vec3::ZERO,
        message: "@edit=n".to_owned(),
    }));
    assert!(!tool.select_many(&mut world, &settings, &[edited]));
    assert!(!tool.select_many(&mut world, &settings, &[]));
    assert_eq!(tool.selection, [key(&world, row)]);
}

#[test]
fn far_selection_stays_unless_the_select_distance_is_limited() {
    let (mut world, mut tool, mut settings) = fixture();
    let idx = object(&world, 99610);
    tool.click_select(&mut world, &settings, Some(idx), false);
    let key = tool.selection.clone();
    assert_eq!(key.len(), 1);
    let home = world.agent.position;
    world.agent.position = home + Vec3::X * (MAX_SELECT_DISTANCE + 50.0);
    // LimitSelectDistance off: nothing is deselected
    settings.limit_select_distance = false;
    tool.prune(&world, &settings, Instant::now());
    assert_eq!(tool.selection, key);
    // on, LLSelectMgr::updateSelectionCenter deselects past MaxSelectDistance
    settings.limit_select_distance = true;
    settings.max_select_distance = MAX_SELECT_DISTANCE + 100.0;
    tool.prune(&world, &settings, Instant::now());
    assert_eq!(tool.selection, key);
    settings.max_select_distance = 20.0;
    tool.prune(&world, &settings, Instant::now());
    assert!(tool.selection.is_empty());
    assert_eq!(tool.status, aurora_i18n::tr!("build-mod-selection-too-far-away-deselected"));
}

#[test]
fn distance_limits_follow_their_switches_and_stay_in_range() {
    let mut s = BuildSettings::default();
    assert_eq!(s.select_limit(), Some(MAX_SELECT_DISTANCE));
    assert_eq!(s.drag_limit(), Some(MAX_DRAG_DISTANCE));
    s.limit_select_distance = false;
    assert_eq!(s.select_limit(), None);
    s.limit_select_distance = true;
    s.max_select_distance = 5000.0;
    assert_eq!(s.select_limit(), Some(1024.0));
    s.max_select_distance = f32::NAN;
    assert_eq!(s.select_limit(), Some(MAX_SELECT_DISTANCE));
    s.limit_drag_distance = false;
    assert_eq!(s.drag_limit(), None);
    // older settings files read the new fields' defaults
    let old: BuildSettings = serde_json::from_str("{}").unwrap();
    assert!(old.limit_select_distance && old.limit_drag_distance);
}

/// Gives `idx`'s root the update flags `flags`.
fn set_root_flags(world: &mut World, idx: usize, flags: u32) {
    let root = root_of(world, idx);
    world.objects.get_mut(root).unwrap().update_flags = flags;
}

#[test]
fn select_only_my_objects_filters_clicks_lists_and_wheel_but_not_the_menu() {
    use crate::ui::context::flags::{OBJECT_MOVE, OBJECT_YOU_OWNER};
    let (mut world, mut tool, mut settings) = fixture();
    let mine = object(&world, 99610);
    let theirs = object(&world, 99614);
    set_root_flags(&mut world, mine, OBJECT_YOU_OWNER | OBJECT_MOVE);
    set_root_flags(&mut world, theirs, OBJECT_MOVE);
    let id = |world: &World, idx: usize| world.objects.get(root_of(world, idx)).unwrap().key.local_id;
    let (mine_id, theirs_id) = (id(&world, mine), id(&world, theirs));
    let click = |tool: &mut BuildTool, world: &mut World, s: &mut BuildSettings, idx: usize, shift: bool| {
        let mods = Mods { shift, ..Mods::default() };
        tool.mouse_down(world, s, None, Some(idx), None, (0.0, 0.0), mods);
        tool.mouse_up(world, s, None, (0.0, 0.0), Mods::default());
    };
    // off by default: anything editable is selected
    assert!(!settings.select_owned_only);
    click(&mut tool, &mut world, &mut settings, theirs, false);
    assert_eq!(selected(&tool), [theirs_id]);
    settings.select_owned_only = true;
    // a click on someone else's object selects nothing and drops the rest
    click(&mut tool, &mut world, &mut settings, theirs, false);
    assert!(tool.selection.is_empty());
    click(&mut tool, &mut world, &mut settings, mine, false);
    assert_eq!(selected(&tool), [mine_id]);
    click(&mut tool, &mut world, &mut settings, theirs, true);
    assert_eq!(selected(&tool), [mine_id], "Shift does not add it either");
    assert!(tool.select_many(&mut world, &settings, &[theirs, mine]));
    assert_eq!(selected(&tool), [mine_id], "Area Search keeps only our own");
    tool.deselect_all(&world);
    tool.cycle_under_cursor(&mut world, &settings, &[theirs, mine], -1);
    assert_eq!(selected(&tool), [mine_id], "the wheel skips what may not be selected");
    // the right-click menu's temporary selection ignores the filter (temp_select)
    assert!(tool.select_for_menu(&mut world, &settings, theirs));
    assert_eq!(selected(&tool), [theirs_id]);
}

#[test]
fn select_only_my_objects_filters_rectangles() {
    use crate::ui::context::flags::{OBJECT_MOVE, OBJECT_YOU_OWNER};
    let (mut world, mut tool, mut settings) = fixture();
    let mine = object(&world, 99614);
    let position = world.objects.get(mine).unwrap().position;
    let eye = position - Vec3::X * 10.0;
    let view = glam::camera::rh::view::look_at_mat4(eye, position, Vec3::Z);
    let projection = glam::camera::rh::proj::directx::perspective_infinite_reverse(1.0, 1.0, 0.1);
    tool.cam = geom::Cam::new(eye, position, projection * view, 1.0, 800.0, 800.0, 1.0);
    world.agent.position = eye;
    let all: Vec<usize> = world.objects.iter().map(|(i, _)| i).collect();
    for idx in all {
        set_root_flags(&mut world, idx, OBJECT_MOVE);
    }
    set_root_flags(&mut world, mine, OBJECT_YOU_OWNER | OBJECT_MOVE);
    tool.rect_select(&mut world, &settings, None, (0.0, 0.0), (800.0, 800.0), false);
    assert!(tool.selection.len() > 1, "without the filter the rectangle takes several objects");
    tool.deselect_all(&world);
    settings.select_owned_only = true;
    tool.rect_select(&mut world, &settings, None, (0.0, 0.0), (800.0, 800.0), false);
    let root = world.objects.get(root_of(&world, mine)).unwrap().key;
    assert_eq!(tool.selection, [root]);
}

#[test]
fn select_only_movable_objects_follows_root_rights_and_permanent_objects() {
    use crate::ui::context::flags::{AFFECTS_NAVMESH, OBJECT_MOVE, OBJECT_YOU_OWNER};
    let (mut world, _, mut settings) = seated_fixture(false);
    let root = world.objects.iter().find(|(_, o)| o.key.local_id == 950).unwrap().0;
    let child = world.objects.index_of_uuid(&Uuid::from_u128(951)).unwrap();
    world.objects.get_mut(child).unwrap().update_flags = 0;
    world.objects.get_mut(root).unwrap().update_flags = OBJECT_YOU_OWNER;
    assert!(passes_select_filters(&world, &settings, child), "no filter on");
    settings.select_owned_only = true;
    assert!(passes_select_filters(&world, &settings, child), "a part follows its root's owner");
    settings.select_owned_only = false;
    settings.select_movable_only = true;
    assert!(!passes_select_filters(&world, &settings, child));
    world.objects.get_mut(root).unwrap().update_flags = OBJECT_MOVE;
    assert!(passes_select_filters(&world, &settings, child));
    // a permanent (pathfinding) object only moves in the agent's region
    world.objects.get_mut(root).unwrap().update_flags = OBJECT_MOVE | AFFECTS_NAVMESH;
    world.main_region = Some(world.objects.get(root).unwrap().key.region);
    assert!(passes_select_filters(&world, &settings, root));
    world.main_region = None;
    assert!(!passes_select_filters(&world, &settings, root));
}

#[test]
fn select_only_locked_and_copyable_objects_follow_the_root_rights() {
    use crate::ui::context::flags::{AFFECTS_NAVMESH, OBJECT_COPY, OBJECT_MOVE};
    let (mut world, _, mut settings) = seated_fixture(false);
    let root = world.objects.iter().find(|(_, o)| o.key.local_id == 950).unwrap().0;
    let child = world.objects.index_of_uuid(&Uuid::from_u128(951)).unwrap();
    world.objects.get_mut(child).unwrap().update_flags = OBJECT_MOVE | OBJECT_COPY;
    world.objects.get_mut(root).unwrap().update_flags = OBJECT_MOVE;
    settings.select_locked_only = true;
    assert!(!passes_select_filters(&world, &settings, child), "a part follows its movable root");
    world.objects.get_mut(root).unwrap().update_flags = 0;
    assert!(passes_select_filters(&world, &settings, child));
    // a permanent object is locked outside the agent's region only
    world.objects.get_mut(root).unwrap().update_flags = OBJECT_MOVE | AFFECTS_NAVMESH;
    world.main_region = Some(world.objects.get(root).unwrap().key.region);
    assert!(!passes_select_filters(&world, &settings, root));
    world.main_region = None;
    assert!(passes_select_filters(&world, &settings, root));
    settings.select_locked_only = false;
    settings.select_copyable_only = true;
    assert!(!passes_select_filters(&world, &settings, child), "the root may not be copied");
    world.objects.get_mut(root).unwrap().update_flags = OBJECT_COPY;
    assert!(passes_select_filters(&world, &settings, child));
    // both locked and movable: nothing passes, as in the Legacy Viewer
    settings.select_copyable_only = false;
    settings.select_locked_only = true;
    settings.select_movable_only = true;
    world.objects.get_mut(root).unwrap().update_flags = OBJECT_MOVE;
    assert!(!passes_select_filters(&world, &settings, root));
    world.objects.get_mut(root).unwrap().update_flags = 0;
    assert!(!passes_select_filters(&world, &settings, root));
}

#[test]
fn group_owned_objects_leave_only_the_rectangle_and_the_menu_round_trips() {
    use crate::ui::context::flags::{OBJECT_GROUP_OWNED, OBJECT_MOVE};
    let (mut world, _, mut settings) = seated_fixture(false);
    let root = world.objects.iter().find(|(_, o)| o.key.local_id == 950).unwrap().0;
    let child = world.objects.index_of_uuid(&Uuid::from_u128(951)).unwrap();
    world.objects.get_mut(root).unwrap().update_flags = OBJECT_MOVE | OBJECT_GROUP_OWNED;
    assert!(settings.select_group_owned, "FSSelectIncludeGroupOwned is on by default");
    assert!(passes_rect_filters(&world, &settings, child));
    settings.select_group_owned = false;
    assert!(
        !passes_rect_filters(&world, &settings, child),
        "a part follows its group-owned root"
    );
    assert!(passes_select_filters(&world, &settings, child), "a click still takes it");
    world.objects.get_mut(root).unwrap().update_flags = OBJECT_MOVE;
    assert!(passes_rect_filters(&world, &settings, child));
    // Build › Options reads and writes the same switches
    let mut options = MenuOptions::of(&settings);
    assert!(!options.group_owned && options.highlight && !options.probe_volumes);
    assert!(!options.hidden_selection && settings.occlude_selection);
    options.hidden_selection = true;
    options.locked_only = true;
    options.light_radius = true;
    options.probe_volumes = true;
    options.apply(&mut settings);
    assert!(settings.select_locked_only && settings.show_light_radius && settings.show_probe_volumes);
    assert!(!settings.occlude_selection);
    assert_eq!(MenuOptions::of(&settings), options);
    // saved, except the probe volumes (Persist=0)
    let restored: BuildSettings = serde_json::from_value(serde_json::to_value(&settings).unwrap()).unwrap();
    assert!(restored.select_locked_only && restored.show_light_radius && !restored.select_group_owned);
    assert!(!restored.occlude_selection && MenuOptions::of(&restored).hidden_selection);
    options.hidden_selection = false;
    options.apply(&mut settings);
    assert!(settings.occlude_selection);
    assert!(!restored.show_probe_volumes);
    let old: BuildSettings = serde_json::from_str("{}").unwrap();
    assert!(!old.select_locked_only && !old.select_copyable_only && old.select_group_owned);
    assert!(old.occlude_selection && !old.show_light_radius);
    // SelectInvisibleObjects: on by default in the three reference viewers (#6696)
    assert!(old.select_invisible && BuildSettings::default().select_invisible);
}

#[test]
fn selection_filters_persist_and_use_the_current_settings_defaults() {
    use layout::{Item, Layout, Panel};
    let mut settings = BuildSettings::default();
    assert!(!settings.select_owned_only && !settings.select_movable_only);
    settings.select_owned_only = true;
    settings.select_movable_only = true;
    let restored: BuildSettings = serde_json::from_value(serde_json::to_value(&settings).unwrap()).unwrap();
    assert!(restored.select_owned_only && restored.select_movable_only);
    let old: BuildSettings = serde_json::from_str("{}").unwrap();
    assert!(!old.select_owned_only && !old.select_movable_only);
    // Missing filters return to Settings without losing the other entries' order.
    let mut saved = Layout::default();
    saved.place(Item::Probes, Panel::Settings, Some(Item::FollowEdit), true);
    let existing: Vec<_> = saved
        .in_panel(Panel::Settings)
        .into_iter()
        .filter(|item| !matches!(item, Item::OwnedOnly | Item::MovableOnly))
        .collect();
    saved.order.retain(|item| !matches!(item, Item::OwnedOnly | Item::MovableOnly));
    saved.locations.remove(&Item::OwnedOnly);
    saved.locations.remove(&Item::MovableOnly);
    saved.normalize();
    let panel = saved.in_panel(Panel::Settings);
    assert_eq!(panel[..2], [Item::OwnedOnly, Item::MovableOnly]);
    assert_eq!(
        panel
            .into_iter()
            .filter(|item| !matches!(item, Item::OwnedOnly | Item::MovableOnly))
            .collect::<Vec<_>>(),
        existing
    );
    assert_eq!(
        Layout::default().in_panel(Panel::Settings)[..8],
        [
            Item::OwnedOnly,
            Item::MovableOnly,
            Item::Surrounding,
            Item::SelectInvisible,
            Item::ShowDetailedSelection,
            Item::OccludeSelection,
            Item::LandGroup,
            Item::FollowEdit
        ]
    );
    // notecards exported before them still load, with the filters off
    let (_, tool, _) = fixture();
    let mut profile = serde_json::to_value(layout::Profile::capture(&tool, &settings)).unwrap();
    let options = profile["options"].as_object_mut().unwrap();
    assert_eq!(options["ownedOnly"], true);
    options.remove("ownedOnly");
    options.remove("movableOnly");
    let read = layout::Profile::read(&profile.to_string()).unwrap();
    assert!(!read.options.owned_only && !read.options.movable_only);
}

/// A camera 10 m in front of `target`, on an 800 × 800 viewport.
fn camera_on(target: Vec3) -> geom::Cam {
    let eye = target - Vec3::X * 10.0;
    let view = glam::camera::rh::view::look_at_mat4(eye, target, Vec3::Z);
    let projection = glam::camera::rh::proj::directx::perspective_infinite_reverse(1.0, 1.0, 0.1);
    geom::Cam::new(eye, target, projection * view, 1.0, 800.0, 800.0, 1.0)
}

/// The screen rectangle around prim `idx`, as the selection rectangle sees
/// it without the scene (its box); none when it is behind the camera.
fn screen_footprint(tool: &BuildTool, world: &World, idx: usize) -> Option<egui::Rect> {
    let now = Instant::now();
    let (position, rot, _) = Scene::object_transform(world, idx, now, 0)?;
    let model = glam::Mat4::from_scale_rotation_translation(world.visual_scale_at(idx, now), rot, position);
    let mut rect = egui::Rect::NOTHING;
    for i in 0..8 {
        let corner = Vec3::new([-0.5, 0.5][i & 1], [-0.5, 0.5][(i >> 1) & 1], [-0.5, 0.5][(i >> 2) & 1]);
        let (x, y) = tool.cam.project_px(model.transform_point3(corner))?;
        rect.extend_with(egui::pos2(x, y));
    }
    Some(rect)
}

#[test]
fn rectangle_cover_of_a_box_and_its_vertices() {
    use geom::RectCover;
    let cam = camera_on(Vec3::ZERO);
    let model = glam::Mat4::IDENTITY;
    let (min, max) = (Vec3::splat(-0.5), Vec3::splat(0.5));
    let rect = |x0: f32, y0: f32, x1: f32, y1: f32| egui::Rect::from_min_max(egui::pos2(x0, y0), egui::pos2(x1, y1));
    assert_eq!(cam.box_in_rect(model, min, max, rect(0.0, 0.0, 800.0, 800.0)), RectCover::Inside);
    assert_eq!(cam.box_in_rect(model, min, max, rect(0.0, 0.0, 100.0, 100.0)), RectCover::Outside);
    assert_eq!(cam.box_in_rect(model, min, max, rect(0.0, 0.0, 400.0, 400.0)), RectCover::Across);
    // a rectangle inside the box's footprint touches it without a corner in it
    assert_eq!(
        cam.box_in_rect(model, min, max, rect(395.0, 395.0, 405.0, 405.0)),
        RectCover::Across
    );
    let behind = glam::Mat4::from_translation(-Vec3::X * 20.0);
    assert_eq!(cam.box_in_rect(behind, min, max, rect(0.0, 0.0, 800.0, 800.0)), RectCover::Outside);
    // areVertsVisible: all of them with Select by surrounding, one without
    assert!(geom::verts_in_rect([true, true], true));
    assert!(!geom::verts_in_rect([true, false], true));
    assert!(geom::verts_in_rect([false, true], false));
    assert!(!geom::verts_in_rect([false, false], false));
}

#[test]
fn select_by_surrounding_takes_only_what_the_rectangle_surrounds() {
    let (mut world, mut tool, mut settings) = fixture();
    assert!(settings.select_surrounding, "on by default, as RectangleSelectInclusive");
    let target = object(&world, 99614);
    let (position, _, _) = Scene::object_transform(&world, target, Instant::now(), 0).unwrap();
    tool.cam = camera_on(position);
    world.agent.position = tool.cam.eye;
    let footprint = screen_footprint(&tool, &world, target).unwrap();
    let around = footprint.expand(2.0);
    let half = egui::Rect::from_min_max(around.min, footprint.center());
    for (surround, rect, taken) in [
        (true, around, true),
        (true, half, false),
        (false, around, true),
        (false, half, true),
    ] {
        settings.select_surrounding = surround;
        tool.deselect_all(&world);
        tool.rect_select(
            &mut world,
            &settings,
            None,
            (rect.min.x, rect.min.y),
            (rect.max.x, rect.max.y),
            false,
        );
        let root = world.objects.get(root_of(&world, target)).unwrap().key;
        assert_eq!(tool.selection.contains(&root), taken, "surround {surround}, rect {rect:?}");
    }
}

#[test]
fn a_hand_that_moves_a_little_still_clicks_with_any_keys() {
    let (mut world, mut tool, mut settings) = fixture();
    let first = object(&world, 99610);
    let other = object(&world, 99614);
    let id = |world: &World, idx: usize| world.objects.get(root_of(world, idx)).unwrap().key.local_id;
    let (first_id, other_id) = (id(&world, first), id(&world, other));
    // one UI point is two pixels: the slop is in points
    tool.cam = geom::Cam::new(Vec3::ZERO, Vec3::X, glam::Mat4::IDENTITY, 1.0, 800.0, 800.0, 2.0);
    let (shift, ctrl) = (
        Mods {
            shift: true,
            ..Mods::default()
        },
        Mods {
            ctrl: true,
            ..Mods::default()
        },
    );
    let both = Mods { shift: true, ..ctrl };
    for mods in [Mods::default(), shift, ctrl, both] {
        tool.deselect_all(&world);
        tool.click_select(&mut world, &settings, Some(other), false);
        tool.mouse_down(&mut world, &mut settings, None, Some(first), None, (100.0, 100.0), mods);
        // 9 points away, out and back: never a rectangle
        tool.update(&mut world, &settings, None, (112.0, 112.0), false, mods);
        assert_eq!(selected(&tool), [other_id], "{mods:?}: a wobble deselects nothing");
        tool.update(&mut world, &settings, None, (101.0, 99.0), false, mods);
        tool.mouse_up(&mut world, &settings, None, (101.0, 99.0), Mods::default());
        let want: &[u32] = if mods.shift || mods.ctrl {
            &[first_id, other_id]
        } else {
            &[first_id]
        };
        let mut got = selected(&tool);
        got.sort_unstable();
        let mut want = want.to_vec();
        want.sort_unstable();
        assert_eq!(got, want, "{mods:?}: the wobble is the click it was");
    }

    // once out of the slop it is a rectangle, even back on the press
    tool.deselect_all(&world);
    tool.click_select(&mut world, &settings, Some(other), false);
    tool.mouse_down(&mut world, &mut settings, None, Some(first), None, (100.0, 100.0), Mods::default());
    tool.update(&mut world, &settings, None, (121.0, 100.0), false, Mods::default());
    assert!(tool.selection.is_empty(), "10 points out, the rectangle starts");
    tool.update(&mut world, &settings, None, (100.0, 100.0), false, Mods::default());
    tool.mouse_up(&mut world, &settings, None, (100.0, 100.0), Mods::default());
    assert!(
        !selected(&tool).contains(&first_id),
        "back on the press it stays a rectangle, not a click"
    );
}

#[test]
fn a_rectangle_started_on_an_object_takes_it_only_if_the_rectangle_does() {
    let (mut world, mut tool, mut settings) = fixture();
    let first = object(&world, 99610);
    let other = object(&world, 99614);
    tool.cam = geom::Cam::new(Vec3::ZERO, Vec3::X, glam::Mat4::IDENTITY, 1.0, 800.0, 800.0, 1.0);
    let id = |world: &World, idx: usize| world.objects.get(root_of(world, idx)).unwrap().key.local_id;
    let (first_id, other_id) = (id(&world, first), id(&world, other));
    settings.select_surrounding = true;
    let press = |tool: &mut BuildTool, world: &mut World, s: &mut BuildSettings, mods: Mods| {
        tool.mouse_down(world, s, None, Some(first), None, (10.0, 10.0), mods);
    };
    let hover = |tool: &mut BuildTool, world: &mut World, s: &BuildSettings, to: (f32, f32), mods: Mods| {
        tool.update(world, s, None, to, false, mods);
    };

    // a click selects the object under it, on release
    press(&mut tool, &mut world, &mut settings, Mods::default());
    assert!(tool.selection.is_empty(), "the press alone selects nothing");
    hover(&mut tool, &mut world, &settings, (11.0, 11.0), Mods::default());
    tool.mouse_up(&mut world, &settings, None, (11.0, 11.0), Mods::default());
    assert_eq!(selected(&tool), [first_id], "a movement inside the slop is still a click");

    // a drag starts over: nothing is left of the press or of the selection
    tool.click_select(&mut world, &settings, Some(other), false);
    press(&mut tool, &mut world, &mut settings, Mods::default());
    hover(&mut tool, &mut world, &settings, (30.0, 30.0), Mods::default());
    assert!(
        tool.selection.is_empty(),
        "a drag clears the selection, as LLToolSelectRect::handleHover"
    );
    tool.mouse_up(&mut world, &settings, None, (30.0, 30.0), Mods::default());
    assert!(
        !selected(&tool).contains(&first_id),
        "the object under the press is not taken for being there"
    );

    // Shift keeps what was selected, and does not toggle the press's object
    tool.deselect_all(&world);
    tool.click_select(&mut world, &settings, Some(other), false);
    let shift = Mods {
        shift: true,
        ..Mods::default()
    };
    press(&mut tool, &mut world, &mut settings, shift);
    hover(&mut tool, &mut world, &settings, (30.0, 30.0), shift);
    tool.mouse_up(&mut world, &settings, None, (30.0, 30.0), Mods::default());
    assert_eq!(selected(&tool), [other_id]);

    // a click with Shift still adds
    press(&mut tool, &mut world, &mut settings, shift);
    tool.mouse_up(&mut world, &settings, None, (10.0, 10.0), Mods::default());
    assert!(selected(&tool).contains(&first_id));
}

#[test]
fn a_press_ends_with_the_build_tools() {
    let (mut world, mut tool, mut settings) = fixture();
    let idx = object(&world, 99610);
    tool.mouse_down(&mut world, &mut settings, None, Some(idx), None, (10.0, 10.0), Mods::default());
    tool.close(&mut world, &mut settings);
    tool.mouse_up(&mut world, &settings, None, (10.0, 10.0), Mods::default());
    assert!(tool.selection.is_empty(), "the release does not select after the tools closed");
}

/// #4876: a Ctrl+drag takes the selected prims its rectangle surrounds out of
/// the selection (LLToolSelectRect's deselect mode) and leaves the rest.
#[test]
fn a_ctrl_rectangle_takes_only_the_selected_prims_it_surrounds() {
    let (mut world, mut tool, mut settings) = fixture();
    // C is a small prim inside the screen footprint of the larger linkset A
    let boxed = object(&world, 99614);
    let kept = object(&world, 99610);
    let (position, _, _) = Scene::object_transform(&world, boxed, Instant::now(), 0).unwrap();
    tool.cam = camera_on(position);
    world.agent.position = tool.cam.eye;
    let rect = screen_footprint(&tool, &world, boxed).unwrap().expand(2.0);
    let (boxed_key, kept_key) = (
        world.objects.get(root_of(&world, boxed)).unwrap().key,
        world.objects.get(root_of(&world, kept)).unwrap().key,
    );
    let (boxed_idx, kept_idx) = (
        world.objects.index_of(&boxed_key).unwrap(),
        world.objects.index_of(&kept_key).unwrap(),
    );
    tool.click_select(&mut world, &settings, Some(boxed_idx), false);
    tool.click_select(&mut world, &settings, Some(kept_idx), true);
    assert_eq!(tool.selection.len(), 2);
    tool.out.clear();

    let ctrl = Mods {
        ctrl: true,
        ..Mods::default()
    };
    tool.mouse_down(&mut world, &mut settings, None, None, None, (rect.min.x, rect.min.y), ctrl);
    tool.update(&mut world, &settings, None, (rect.max.x, rect.max.y), false, ctrl);
    tool.mouse_up(&mut world, &settings, None, (rect.max.x, rect.max.y), ctrl);

    assert_eq!(tool.selection, [kept_key], "the boxed prim leaves, the larger one stays");
    assert!(
        tool.out
            .iter()
            .any(|c| matches!(c, NetCommand::Build(BuildCmd::Deselect { local_ids, .. }) if local_ids == &[boxed_key.local_id])),
        "the simulator hears the Deselect: {:?}",
        tool.out
    );
    assert!(
        !tool
            .out
            .iter()
            .any(|c| matches!(c, NetCommand::Build(BuildCmd::Select { local_ids, .. }) if local_ids.contains(&boxed_key.local_id))),
        "a deselect rectangle selects nothing: {:?}",
        tool.out
    );
}

/// Three independent prims, with room for a drag around just the middle one.
fn three_prims_in_a_row(world: &mut World, tool: &mut BuildTool) -> [usize; 3] {
    let center = Vec3::new(128.0, 128.0, 300.0);
    let prims = [(99891, -3.0), (99892, 0.0), (99893, 3.0)].map(|(id, offset)| {
        world.apply(crate::demo::action_overlay(id, center + offset * Vec3::Y, glam::Quat::IDENTITY));
        object(world, id)
    });
    let (middle, _, _) = Scene::object_transform(world, prims[1], Instant::now(), 0).unwrap();
    tool.cam = camera_on(middle);
    world.agent.position = tool.cam.eye;
    prims
}

#[test]
fn a_rectangle_uses_ctrl_at_the_drag_threshold_to_keep_the_existing_selection() {
    let (mut world, mut tool, mut settings) = fixture();
    let prims = three_prims_in_a_row(&mut world, &mut tool);
    let rect = screen_footprint(&tool, &world, prims[1]).unwrap().expand(20.0);
    let ctrl = Mods {
        ctrl: true,
        ..Mods::default()
    };
    let plain = Mods::default();
    for (press, threshold) in [(plain, ctrl), (ctrl, plain)] {
        assert!(tool.select_many(&mut world, &settings, &prims));
        assert_eq!(selected(&tool), [99891, 99892, 99893]);
        tool.mouse_down(&mut world, &mut settings, None, None, None, (rect.min.x, rect.min.y), press);
        tool.update(&mut world, &settings, None, (rect.max.x, rect.max.y), false, threshold);
        tool.mouse_up(&mut world, &settings, None, (rect.max.x, rect.max.y), threshold);
        if threshold.ctrl {
            assert_eq!(selected(&tool), [99891, 99893]);
        } else {
            assert_eq!(selected(&tool), [99892]);
        }
    }
}

#[test]
fn a_fast_ctrl_rectangle_uses_the_button_up_position() {
    let (mut world, mut tool, mut settings) = fixture();
    let prims = three_prims_in_a_row(&mut world, &mut tool);
    let rect = screen_footprint(&tool, &world, prims[1]).unwrap().expand(20.0);
    let ctrl = Mods {
        ctrl: true,
        ..Mods::default()
    };
    for partial_frame in [false, true] {
        assert!(tool.select_many(&mut world, &settings, &prims));
        tool.mouse_down(&mut world, &mut settings, None, None, None, (rect.min.x, rect.min.y), ctrl);
        if partial_frame {
            // The last frame drew only a strip above the middle prim.
            tool.update(&mut world, &settings, None, (rect.max.x, rect.min.y + 12.0), false, ctrl);
        }
        tool.mouse_up(&mut world, &settings, None, (rect.max.x, rect.max.y), ctrl);
        assert_eq!(selected(&tool), [99891, 99893], "partial frame: {partial_frame}");
    }
}

#[test]
fn losing_capture_during_a_ctrl_rectangle_keeps_the_selection() {
    let (mut world, mut tool, mut settings) = fixture();
    let [left, middle, right] = three_prims_in_a_row(&mut world, &mut tool);
    assert!(tool.select_many(&mut world, &settings, &[left, right]));
    tool.out.clear();
    let rect = screen_footprint(&tool, &world, left)
        .unwrap()
        .union(screen_footprint(&tool, &world, middle).unwrap())
        .expand(20.0);
    let ctrl = Mods {
        ctrl: true,
        ..Mods::default()
    };
    tool.mouse_down(&mut world, &mut settings, None, None, None, (rect.min.x, rect.min.y), ctrl);
    tool.update(&mut world, &settings, None, (rect.max.x, rect.max.y), false, ctrl);
    assert!(tool.rect_walked);
    // Focus loss cancels capture and synthesizes a release with all keys up.
    tool.drop_press();
    tool.mouse_up(&mut world, &settings, None, (rect.max.x, rect.max.y), Mods::default());
    assert_eq!(selected(&tool), [99891, 99893]);
    assert!(
        !tool
            .out
            .iter()
            .any(|cmd| matches!(cmd, NetCommand::Build(BuildCmd::Select { .. } | BuildCmd::Deselect { .. })))
    );
}

/// LLToolSelectRect::handleMouseUp: `mask == MASK_CONTROL` at the release
/// decides, not the press (#4876).
#[test]
fn a_rectangle_deselects_only_with_ctrl_at_its_release() {
    let (mut world, mut tool, mut settings) = fixture();
    let target = object(&world, 99614);
    let (position, _, _) = Scene::object_transform(&world, target, Instant::now(), 0).unwrap();
    tool.cam = camera_on(position);
    world.agent.position = tool.cam.eye;
    let rect = screen_footprint(&tool, &world, target).unwrap().expand(2.0);
    let key = world.objects.get(root_of(&world, target)).unwrap().key;
    let idx = world.objects.index_of(&key).unwrap();
    let ctrl = Mods {
        ctrl: true,
        ..Mods::default()
    };
    let both = Mods {
        shift: true,
        ctrl: true,
        ..Mods::default()
    };
    let drag = |tool: &mut BuildTool, world: &mut World, s: &mut BuildSettings, at: Mods, release: Mods| {
        tool.click_select(world, s, Some(idx), false);
        tool.mouse_down(world, s, None, None, None, (rect.min.x, rect.min.y), at);
        tool.update(world, s, None, (rect.max.x, rect.max.y), false, at);
        tool.mouse_up(world, s, None, (rect.max.x, rect.max.y), release);
    };

    // Ctrl at the press but not at the release: the rectangle selects, it
    // does not take the prim it surrounds out
    drag(&mut tool, &mut world, &mut settings, ctrl, Mods::default());
    assert!(tool.is_selected(&key), "the release has no Ctrl: nothing leaves");

    // Ctrl at the release alone: the drag started from an empty selection,
    // which stays empty
    drag(&mut tool, &mut world, &mut settings, Mods::default(), ctrl);
    assert!(tool.selection.is_empty(), "the press had no Ctrl: the drag cleared the selection");

    // Ctrl with Shift is not `mask == MASK_CONTROL`: it adds
    drag(&mut tool, &mut world, &mut settings, both, both);
    assert!(tool.is_selected(&key), "Shift with Ctrl still adds");
}

#[test]
fn a_ctrl_rectangle_never_selects_what_it_was_not_given() {
    let (mut world, mut tool, mut settings) = fixture();
    let target = object(&world, 99614);
    let (position, _, _) = Scene::object_transform(&world, target, Instant::now(), 0).unwrap();
    tool.cam = camera_on(position);
    world.agent.position = tool.cam.eye;
    tool.click_select(&mut world, &settings, Some(target), false);
    tool.out.clear();
    let ctrl = Mods {
        ctrl: true,
        ..Mods::default()
    };
    tool.mouse_down(&mut world, &mut settings, None, None, None, (0.0, 0.0), ctrl);
    tool.update(&mut world, &settings, None, (800.0, 800.0), false, ctrl);
    tool.mouse_up(&mut world, &settings, None, (800.0, 800.0), ctrl);
    assert!(tool.selection.is_empty(), "the whole view takes only the selected prim");
    assert!(
        !tool.out.iter().any(|c| matches!(c, NetCommand::Build(BuildCmd::Select { .. }))),
        "a deselect rectangle selects nothing: {:?}",
        tool.out
    );
}

#[test]
fn a_ctrl_rectangle_in_linked_editing_takes_only_the_prim_it_surrounds() {
    // a two-prim linkset with the parts 3 m apart, so a box can surround
    // the upper one from empty space above it
    let (mut world, mut tool, mut settings) = fixture();
    for event in crate::demo::face_selection_events(false) {
        world.apply(event);
    }
    let root = object(&world, 99620);
    let child = object(&world, 99621);
    assert_eq!(root_of(&world, child), root);
    let (root_key, child_key) = (world.objects.get(root).unwrap().key, world.objects.get(child).unwrap().key);
    tool.click_select(&mut world, &settings, Some(child), false);
    tool.set_edit_linked(&mut world, &mut settings, true);
    assert_eq!(tool.selection.len(), 2);
    let (position, _, _) = Scene::object_transform(&world, child, Instant::now(), 0).unwrap();
    tool.cam = camera_on(position);
    world.agent.position = tool.cam.eye;
    // 20 px outside the part: outside the rotate handles of the pair
    let rect = screen_footprint(&tool, &world, child).unwrap().expand(20.0);
    let ctrl = Mods {
        ctrl: true,
        ..Mods::default()
    };
    tool.mouse_down(&mut world, &mut settings, None, None, None, (rect.min.x, rect.min.y), ctrl);
    tool.update(&mut world, &settings, None, (rect.max.x, rect.max.y), false, ctrl);
    tool.mouse_up(&mut world, &settings, None, (rect.max.x, rect.max.y), ctrl);
    assert_eq!(tool.selection, [root_key], "only the part the rectangle surrounds leaves");
    assert!(
        tool.out
            .iter()
            .any(|c| matches!(c, NetCommand::Build(BuildCmd::Deselect { local_ids, .. }) if local_ids == &[child_key.local_id]))
    );
}

#[test]
fn a_ctrl_rectangle_leaves_a_selection_its_picking_filters_refuse() {
    use crate::ui::context::flags::OBJECT_GROUP_OWNED;
    let (mut world, mut tool, mut settings) = fixture();
    let target = object(&world, 99614);
    let (position, _, _) = Scene::object_transform(&world, target, Instant::now(), 0).unwrap();
    tool.cam = camera_on(position);
    world.agent.position = tool.cam.eye;
    let key = world.objects.get(root_of(&world, target)).unwrap().key;
    tool.click_select(&mut world, &settings, Some(target), false);
    // neither ours nor group-owned-selected
    set_root_flags(&mut world, target, OBJECT_GROUP_OWNED);
    settings.select_owned_only = true;
    settings.select_group_owned = false;
    tool.out.clear();
    let rect = screen_footprint(&tool, &world, target).unwrap().expand(2.0);
    let ctrl = Mods {
        ctrl: true,
        ..Mods::default()
    };
    tool.mouse_down(&mut world, &mut settings, None, None, None, (rect.min.x, rect.min.y), ctrl);
    tool.update(&mut world, &settings, None, (rect.max.x, rect.max.y), false, ctrl);
    tool.mouse_up(&mut world, &settings, None, (rect.max.x, rect.max.y), ctrl);
    // LLSelectMgr::highlightObjectOnly applies the picking filters in the
    // deselect mode too (llselectmgr.cpp)
    assert!(tool.is_selected(&key), "a picking filter keeps it in: {:?}", tool.out);
    assert!(
        !tool
            .out
            .iter()
            .any(|c| matches!(c, NetCommand::Build(BuildCmd::Deselect { local_ids, .. }) if local_ids.contains(&key.local_id)))
    );
}

#[test]
fn a_rectangle_from_a_hud_stays_in_hud_space_after_clearing_the_selection() {
    let (mut world, mut tool, mut settings) = seated_fixture(false);
    let hud = world.objects.index_of_uuid(&crate::demo::hud::object(31, false).full_id).unwrap();
    tool.click_select(&mut world, &settings, Some(hud), false);
    assert!(tool.hud_selected(&world));
    tool.mouse_down(&mut world, &mut settings, None, Some(hud), None, (10.0, 10.0), Mods::default());
    tool.update(&mut world, &settings, None, (40.0, 40.0), false, Mods::default());
    assert!(tool.selection.is_empty(), "the drag cleared it");
    assert!(tool.hud_selected(&world), "the rectangle is still drawn over the HUD");
    tool.mouse_up(&mut world, &settings, None, (40.0, 40.0), Mods::default());
    assert!(!tool.hud_selected(&world), "it was only for the drag");
}

#[test]
fn a_rectangle_keeps_to_the_space_of_its_press_and_never_mixes_two() {
    let shift = Mods {
        shift: true,
        ..Mods::default()
    };
    let (mut world, mut tool, mut settings) = seated_fixture(false);
    let hud = world.objects.index_of_uuid(&crate::demo::hud::object(31, false).full_id).unwrap();
    let floor = world
        .objects
        .iter()
        .find(|(idx, _)| selectable(&world, *idx) && select_type(&world, *idx) == SelectType::World)
        .unwrap()
        .0;

    // from the world, or from nothing, a selected HUD does not keep it in HUD space
    for target in [Some(floor), None] {
        tool.click_select(&mut world, &settings, Some(hud), false);
        tool.mouse_down(&mut world, &mut settings, None, target, None, (10.0, 10.0), Mods::default());
        tool.update(&mut world, &settings, None, (40.0, 40.0), false, Mods::default());
        assert!(tool.selection.is_empty());
        assert!(!tool.hud_selected(&world), "the rectangle is drawn in the world");
        tool.mouse_up(&mut world, &settings, None, (40.0, 40.0), Mods::default());
    }

    // Shift from the HUD drops a world selection instead of adding to it
    tool.click_select(&mut world, &settings, Some(floor), false);
    tool.mouse_down(&mut world, &mut settings, None, Some(hud), None, (10.0, 10.0), shift);
    tool.update(&mut world, &settings, None, (40.0, 40.0), false, shift);
    assert!(tool.selection.is_empty());
    assert!(tool.hud_selected(&world), "the rectangle is drawn over the HUD");
    tool.mouse_up(&mut world, &settings, None, (40.0, 40.0), Mods::default());

    // Shift from the world drops a HUD selection the same way
    tool.click_select(&mut world, &settings, Some(hud), false);
    tool.mouse_down(&mut world, &mut settings, None, Some(floor), None, (10.0, 10.0), shift);
    tool.update(&mut world, &settings, None, (40.0, 40.0), false, shift);
    assert!(tool.selection.is_empty());
    assert!(!tool.hud_selected(&world));
    tool.mouse_up(&mut world, &settings, None, (40.0, 40.0), Mods::default());

    // A Ctrl rectangle can only remove selected objects in its own space.
    let ctrl = Mods {
        ctrl: true,
        ..Mods::default()
    };
    for (selected_idx, pressed_idx) in [(hud, floor), (floor, hud)] {
        tool.click_select(&mut world, &settings, Some(selected_idx), false);
        let before = tool.selection.clone();
        tool.out.clear();
        tool.mouse_down(&mut world, &mut settings, None, Some(pressed_idx), None, (10.0, 10.0), ctrl);
        tool.update(&mut world, &settings, None, (40.0, 40.0), false, ctrl);
        assert!(tool.rect_walked);
        assert_eq!(tool.selection, before);
        tool.mouse_up(&mut world, &settings, None, (40.0, 40.0), ctrl);
        assert_eq!(tool.selection, before);
        assert!(
            !tool
                .out
                .iter()
                .any(|cmd| matches!(cmd, NetCommand::Build(BuildCmd::Select { .. } | BuildCmd::Deselect { .. })))
        );
    }

    // Shift from nothing keeps the selection and its space
    tool.click_select(&mut world, &settings, Some(hud), false);
    tool.mouse_down(&mut world, &mut settings, None, None, None, (10.0, 10.0), shift);
    tool.update(&mut world, &settings, None, (40.0, 40.0), false, shift);
    assert!(!tool.selection.is_empty());
    assert!(tool.hud_selected(&world));
}

#[test]
fn a_press_ended_without_its_release_selects_nothing() {
    let (mut world, mut tool, mut settings) = fixture();
    let idx = object(&world, 99610);
    // the focus goes with the button down: the release that follows is the app's own
    tool.mouse_down(&mut world, &mut settings, None, Some(idx), None, (10.0, 10.0), Mods::default());
    tool.drop_press();
    tool.mouse_up(&mut world, &settings, None, (10.0, 10.0), Mods::default());
    assert!(tool.selection.is_empty());
    // the tool changes with the button down
    tool.mouse_down(&mut world, &mut settings, None, Some(idx), None, (10.0, 10.0), Mods::default());
    tool.set_tool(Tool::Grab);
    tool.mouse_up(&mut world, &settings, None, (10.0, 10.0), Mods::default());
    assert!(tool.selection.is_empty());
    assert!(tool.rect.is_none());
}

#[test]
fn select_by_surrounding_is_saved_and_on_when_a_profile_lacks_it() {
    let settings = BuildSettings {
        select_surrounding: false,
        ..BuildSettings::default()
    };
    let restored: BuildSettings = serde_json::from_value(serde_json::to_value(&settings).unwrap()).unwrap();
    assert!(!restored.select_surrounding, "persisted, as RectangleSelectInclusive");
    let restored: BuildSettings = serde_json::from_str("{}").unwrap();
    assert!(restored.select_surrounding);
    let tool = BuildTool::default();
    let mut text = serde_json::to_value(layout::Profile::capture(&tool, &settings)).unwrap();
    assert_eq!(text["options"]["surrounding"], false);
    text["options"].as_object_mut().unwrap().remove("surrounding");
    let profile = layout::Profile::read(&text.to_string()).unwrap();
    assert!(profile.options.surrounding, "a notecard from before the option keeps the default");
}

/// #6696: a layout profile carries Select invisible objects, like the
/// selection style; a notecard from before the option leaves it as it is.
#[test]
fn select_invisible_travels_with_a_layout_profile() {
    let (mut world, mut tool, _) = fixture();
    let saved = BuildSettings {
        select_invisible: false,
        ..BuildSettings::default()
    };
    let mut text = serde_json::to_value(layout::Profile::capture(&tool, &saved)).unwrap();
    assert_eq!(text["options"]["selectInvisible"], false);
    let mut settings = BuildSettings {
        select_invisible: true,
        ..BuildSettings::default()
    };
    layout::Profile::read(&text.to_string())
        .unwrap()
        .apply(&mut tool, &mut world, &mut settings);
    assert!(!settings.select_invisible);
    text["options"].as_object_mut().unwrap().remove("selectInvisible");
    let mut settings = BuildSettings {
        select_invisible: true,
        ..BuildSettings::default()
    };
    layout::Profile::read(&text.to_string())
        .unwrap()
        .apply(&mut tool, &mut world, &mut settings);
    assert!(settings.select_invisible, "an older notecard keeps the current choice");
}

#[test]
fn scripts_and_derez_send_the_current_active_group_instead_of_the_parcel_group() {
    let (mut world, mut tool, settings) = fixture();
    for event in crate::demo::demo_reply(&NetCommand::RequestGroups) {
        world.apply(event);
    }
    let land = world.groups.groups[0].id;
    world.parcel = Some(Arc::new(aurora_net::ParcelInfo {
        group_id: land,
        ..Default::default()
    }));
    assert!(settings.rez_under_land_group);
    let roots = [object(&world, 99610), object(&world, 99614)];
    let keys: Vec<_> = roots.iter().map(|&idx| world.objects.get(idx).unwrap().key).collect();
    // RezScript is the fallback of a region without CreateTaskInventoryItem
    Arc::make_mut(&mut world.regions.get_mut(&keys[0].region).unwrap().caps).remove(contents::CREATE_TASK_ITEM_CAP);
    for active in [Uuid::from_u128(8800), Uuid::from_u128(8801), Uuid::nil()] {
        world.apply(NetEvent::ActiveGroup {
            id: active,
            name: "Active group".into(),
            title: "Builder".into(),
        });
        assert_eq!(
            world.group_for_rez(true),
            land,
            "the parcel group must differ from the message group"
        );
        tool.out.clear();
        tool.new_script(&world, roots[0], false);
        let scripts: Vec<_> = tool
            .out
            .iter()
            .filter_map(|command| match command {
                NetCommand::Build(BuildCmd::RezScript {
                    handle,
                    local_id,
                    enabled,
                    group_id,
                    item,
                }) => Some((*handle, *local_id, *enabled, *group_id, item)),
                _ => None,
            })
            .collect();
        assert_eq!(scripts.len(), 1);
        let (handle, local_id, enabled, group, item) = scripts[0];
        assert_eq!((handle, local_id, enabled, group), (keys[0].region, keys[0].local_id, true, active));
        assert_eq!(item.parent_id, world.objects.get(roots[0]).unwrap().full_id);
        assert_eq!(
            (item.owner_id, item.group_id, item.asset_type),
            (world.agent_id, Uuid::nil(), contents::AT_LSL_TEXT)
        );
        assert_eq!(item.flags, 0, "LSL");
        // an SLua script carries SST_LUA in its flags
        tool.out.clear();
        tool.new_script(&world, roots[0], true);
        assert!(tool.out.iter().any(|command| matches!(
            command,
            NetCommand::Build(BuildCmd::RezScript { item, .. }) if aurora_net::scripts::is_slua_item(item.flags)
        )));
        for action in 0..5 {
            tool.selection = keys.clone();
            tool.out.clear();
            let copy = action == 2 || action == 4;
            let folder = if action == 0 {
                BuildTool::folder_of_type(&world, 14)
            } else {
                tool.take_destination(&world, &roots, copy)
            };
            match action {
                0 => tool.delete(&mut world),
                1 | 2 => tool.take(&mut world, copy),
                _ => tool.take_separate(&mut world, copy),
            }
            let commands: Vec<_> = tool
                .out
                .iter()
                .filter_map(|command| match command {
                    NetCommand::Build(BuildCmd::DeRez {
                        handle,
                        local_ids,
                        destination,
                        destination_id,
                        group_id,
                    }) => Some((*handle, local_ids, *destination, *destination_id, *group_id)),
                    _ => None,
                })
                .collect();
            assert_eq!(commands.len(), if action >= 3 { 2 } else { 1 });
            let mut ids = Vec::new();
            for (handle, local_ids, destination, destination_id, group) in commands {
                assert_eq!((handle, group, destination_id), (keys[0].region, active, folder));
                assert_eq!(
                    destination,
                    if action == 0 {
                        derez::TRASH
                    } else if copy {
                        derez::ACQUIRE_TO_AGENT_INVENTORY
                    } else {
                        derez::TAKE_INTO_AGENT_INVENTORY
                    }
                );
                if action >= 3 {
                    assert_eq!(local_ids.len(), 1);
                }
                ids.extend(local_ids.iter().copied());
            }
            ids.sort_unstable();
            let mut expected: Vec<_> = keys.iter().map(|key| key.local_id).collect();
            expected.sort_unstable();
            assert_eq!(ids, expected);
            assert_eq!(tool.selection, if copy { keys.clone() } else { Vec::new() });
        }
    }
}

#[test]
fn duplicate_copies_only_roots_with_copy_and_link_needs_modify() {
    use crate::ui::context::flags::{OBJECT_COPY, OBJECT_MODIFY, OBJECT_MOVE};
    let (mut world, mut tool, settings) = fixture();
    let a = object(&world, 99610);
    let b = object(&world, 99614);
    for idx in [a, b] {
        world.objects.get_mut(idx).unwrap().update_flags = OBJECT_MOVE;
    }
    tool.click_select(&mut world, &settings, Some(a), false);
    tool.click_select(&mut world, &settings, Some(b), true);
    let duplicates = |tool: &BuildTool| -> Vec<Vec<u32>> {
        tool.out
            .iter()
            .filter_map(|c| match c {
                NetCommand::Build(BuildCmd::Duplicate { local_ids, .. }) => Some(local_ids.clone()),
                _ => None,
            })
            .collect()
    };
    tool.out.clear();
    assert!(tool.copyable_roots(&world).is_empty());
    tool.duplicate(&mut world, &settings, Vec3::X, false);
    assert!(duplicates(&tool).is_empty());
    assert_eq!(tool.status, aurora_i18n::tr!("build-mod-no-copyable-object"));
    world.objects.get_mut(a).unwrap().update_flags |= OBJECT_COPY;
    assert!(copyable_object(&world, a) && !copyable_object(&world, b));
    tool.duplicate(&mut world, &settings, Vec3::X, false);
    assert_eq!(duplicates(&tool), [vec![99610]], "the no-copy object stays behind");
    receive_link_properties(&world, &mut tool);
    // Link and Unlink: one object we may modify
    assert!(!tool.can_link(&world) && !tool.can_unlink(&world));
    tool.out.clear();
    tool.unlink(&mut world);
    assert!(!tool.out.iter().any(|c| matches!(c, NetCommand::Build(BuildCmd::Delink { .. }))));
    world.objects.get_mut(b).unwrap().update_flags |= OBJECT_MODIFY;
    assert!(tool.can_link(&world) && tool.can_unlink(&world));
}

#[test]
fn local_duplicates_follow_the_real_build_command_and_copy_permission_gate() {
    use crate::ui::context::flags::{OBJECT_COPY, OBJECT_MOVE};
    for allowed in [false, true] {
        let (mut world, mut tool, settings) = fixture();
        let handle = world.main_region.unwrap();
        let mut update = crate::demo::action_avatar(false);
        update.local_id = 99990;
        update.full_id = Uuid::new_v4();
        update.parent_id = 0;
        update.pcode = aurora_prim::params::LL_PCODE_VOLUME;
        update.update_flags = OBJECT_MOVE | if allowed { OBJECT_COPY } else { 0 };
        let index = world.objects.upsert(handle, update.clone());
        let local = LocalAppearance::Texture(Uuid::new_v4());
        world.objects.get_mut(index).unwrap().render.local_appearance.insert(Some(2), local);
        tool.click_select(&mut world, &settings, Some(index), false);
        tool.duplicate(&mut world, &settings, Vec3::X, true);
        update.local_id += 1;
        update.full_id = Uuid::new_v4();
        update.position += Vec3::X;
        update.update_flags |= FLAGS_CREATE_SELECTED;
        let copy = world.objects.upsert(handle, update);
        assert_eq!(world.objects.get(copy).unwrap().local_appearance(2), allowed.then_some(local));
        assert_eq!(world.objects.take_local_duplicate_changes().len(), usize::from(allowed));
    }
}

#[test]
fn right_click_extends_with_shift_or_ctrl_alone() {
    // pick.mKeyMask == MASK_SHIFT || pick.mKeyMask == MASK_CONTROL
    for (shift, ctrl, alt, extends) in [
        (false, false, false, false),
        (true, false, false, true),
        (false, true, false, true),
        (true, true, false, false),
        (true, false, true, false),
        (false, true, true, false),
        (false, false, true, false),
        (true, true, true, false),
    ] {
        assert_eq!(
            BuildTool::menu_extends(shift, ctrl, alt),
            extends,
            "shift {shift} ctrl {ctrl} alt {alt}"
        );
    }
}

#[test]
fn right_click_in_edit_adds_and_removes_linksets() {
    let (mut world, mut tool, settings) = fixture();
    let (a, a2, b, c) = (
        object(&world, 99610),
        object(&world, 99611),
        object(&world, 99612),
        object(&world, 99614),
    );
    assert!(tool.select_for_menu_with(&mut world, &settings, a, false));
    assert!(tool.select_for_menu_with(&mut world, &settings, b, true));
    assert!(tool.select_for_menu_with(&mut world, &settings, c, true));
    assert_eq!(selected(&tool), [99614, 99612, 99610]);
    // a plain right click on a selected object keeps the selection, and
    // the menu's entries take every selected linkset (derenderObject)
    assert!(tool.select_for_menu_with(&mut world, &settings, b, false));
    assert_eq!(selected(&tool), [99612, 99614, 99610]);
    assert_eq!(tool.menu_roots(&world, b), [b, c, a]);
    // a child prim stands for its linkset
    assert_eq!(tool.menu_roots(&world, a2), [b, c, a]);
    // extending on a selected linkset takes it out
    assert!(tool.select_for_menu_with(&mut world, &settings, a2, true));
    assert_eq!(selected(&tool), [99612, 99614]);
    assert_eq!(tool.menu_roots(&world, a), [a]);
    // a plain right click elsewhere starts again from that object
    assert!(tool.select_for_menu_with(&mut world, &settings, a, false));
    assert_eq!(selected(&tool), [99610]);
}

#[test]
fn right_click_outside_build_selects_one_object_at_a_time() {
    // LLSelectMgr::deselectUnused drops a menu's selection once the menu
    // closes, so Shift has nothing to add to outside the build window
    let (mut world, mut tool, settings) = fixture();
    tool.open = false;
    let (a, b) = (object(&world, 99610), object(&world, 99612));
    assert!(tool.select_for_menu_with(&mut world, &settings, a, false));
    tool.release_menu_selection(&world);
    assert!(tool.selection.is_empty());
    assert!(tool.select_for_menu_with(&mut world, &settings, b, true));
    assert_eq!(selected(&tool), [99612]);
    assert_eq!(tool.menu_roots(&world, b), [b]);
}

#[test]
fn select_same_faces_picks_the_matching_faces_of_the_whole_linkset() {
    let (mut world, mut tool, settings) = seated_fixture(false);
    let root = world.objects.iter().find(|(_, o)| o.key.local_id == 950).unwrap().0;
    let child = family(&world, root)[1];
    let (other, wanted) = (uuid::Uuid::from_u128(5), uuid::Uuid::from_u128(77));
    for (idx, face) in [(root, 0), (child, 1)] {
        let o = world.objects.get_mut(idx).unwrap();
        let mut te = o.te.as_deref().unwrap().clone();
        te.faces.resize(aurora_prim::te::MAX_TES, te.faces[0]);
        te.faces.iter_mut().for_each(|f| f.texture = other);
        te.faces[face].texture = wanted;
        o.te = Some(Arc::new(te));
    }
    tool.click_select(&mut world, &settings, Some(child), false);
    let diffuse = |_: &mut BuildTool, w: &World, idx: usize, f: u8| w.objects.get(idx)?.te.as_ref().map(|te| te.face(f as usize).texture);
    tool.select_same_faces(&world, uuid::Uuid::from_u128(404), diffuse);
    assert_eq!(selected(&tool), [950], "no matching face keeps the selection");
    tool.select_same_faces(&world, wanted, diffuse);
    let (root_key, child_key) = (world.objects.get(root).unwrap().key, world.objects.get(child).unwrap().key);
    assert_eq!(tool.selection, [root_key, child_key], "the root stays primary");
    assert!(tool.selection_linked);
    assert_eq!(tool.faces[&root_key], [0]);
    assert_eq!(tool.faces[&child_key], [1]);
}

#[test]
fn photo_mode_releases_menu_selection_and_deselects_objects() {
    let (mut world, mut tool, settings) = fixture();
    tool.open = false;
    let a = object(&world, 99610);
    assert!(tool.select_for_menu_with(&mut world, &settings, a, false));
    assert_eq!(selected(&tool), [99610]);
    // Entering photo mode or right-clicking/clicking/escaping in photo mode releases the selection
    tool.release_menu_selection(&world);
    assert!(tool.selection.is_empty());
    // Active selections can be cleared via deselect_all without affecting settings
    tool.click_select(&mut world, &settings, Some(a), false);
    assert_eq!(selected(&tool), [99610]);
    tool.deselect_all(&world);
    assert!(tool.selection.is_empty());
}

/// #1956, LLSelectMgr::selectionSetAlphaOnly over LLSelectNode::isTESelected
/// (indra/newview/llselectmgr.cpp): a linked part selected whole under Edit
/// linked parts edits all its faces, even after one of them was edited alone
/// in face mode; a picked face edits that face only.
#[test]
fn face_edits_cover_a_whole_linked_part_or_only_the_picked_face() {
    let (mut world, mut tool, mut settings) = fixture();
    let root = object(&world, 99610);
    let child = object(&world, 99611);
    world.objects.get_mut(root).unwrap().update_flags |= crate::ui::context::flags::OBJECT_MODIFY;
    let n = tool.num_faces(&world, child);
    let alphas = |world: &World| -> Vec<f32> {
        let te = world.objects.get(child).unwrap().te.clone().unwrap();
        te.faces[..n].iter().map(|f| f.color[3]).collect()
    };
    let before = alphas(&world);
    tool.set_edit_mode(&mut world, &mut settings, EditMode::Face);
    tool.face_click(&mut world, Some(child), Some(2), false);
    assert_eq!(tool.sel_te(&world), [(child, 2)]);
    tool.edit_faces(&mut world, |f, _, _| f.color[3] = 0.0);
    let mut expected = before.clone();
    expected[2] = 0.0;
    assert_eq!(alphas(&world), expected);

    tool.set_edit_mode(&mut world, &mut settings, EditMode::Move);
    settings.edit_linked = true;
    tool.click_select(&mut world, &settings, Some(child), false);
    assert_eq!(tool.sel_faces(&world, child), (0..n as u8).collect::<Vec<_>>());
    tool.out.clear();
    tool.edit_faces(&mut world, |f, _, _| f.color[3] = 1.0);
    assert!(alphas(&world).iter().all(|a| *a == 1.0));
    assert!(matches!(
        &tool.out[..],
        [NetCommand::Build(BuildCmd::SetTextures { local_id: 99611, .. })]
    ));
}

/// The hollow face of a hollow sphere is its own texture entry: LLProfile::
/// generate (indra/llmath/llvolume.cpp) adds the outer face, the hole, then
/// the two degenerate profile edges of the open half circle, so the inner
/// face is TE 1 of 4. Picking it edits it alone; the whole prim edits all.
#[test]
fn face_edits_on_a_hollow_sphere_keep_the_inner_face_separate() {
    use aurora_prim::params::{LL_PCODE_PATH_CIRCLE, LL_PCODE_PROFILE_CIRCLE_HALF};
    let (mut world, mut tool, mut settings) = fixture();
    let idx = object(&world, 99612);
    let o = world.objects.get_mut(idx).unwrap();
    o.update_flags |= crate::ui::context::flags::OBJECT_MODIFY;
    o.volume.profile.curve_type = LL_PCODE_PROFILE_CIRCLE_HALF;
    o.volume.profile.hollow = 0.5;
    o.volume.path.curve_type = LL_PCODE_PATH_CIRCLE;
    let n = tool.num_faces(&world, idx);
    assert_eq!(n, 4);
    let colors = |world: &World| -> Vec<[f32; 4]> {
        let te = world.objects.get(idx).unwrap().te.clone().unwrap();
        te.faces[..n].iter().map(|f| f.color).collect()
    };
    let mut expected = colors(&world);
    tool.set_edit_mode(&mut world, &mut settings, EditMode::Face);
    tool.face_click(&mut world, Some(idx), Some(1), false);
    tool.edit_faces(&mut world, |f, _, _| f.color = [1.0, 0.0, 0.0, 0.0]);
    expected[1] = [1.0, 0.0, 0.0, 0.0];
    assert_eq!(colors(&world), expected);

    tool.set_edit_mode(&mut world, &mut settings, EditMode::Move);
    settings.edit_linked = true;
    tool.click_select(&mut world, &settings, Some(idx), false);
    assert_eq!(tool.sel_te(&world), (0..n as u8).map(|f| (idx, f)).collect::<Vec<_>>());
    tool.edit_faces(&mut world, |f, _, _| f.color = [0.0, 0.0, 1.0, 0.5]);
    assert_eq!(colors(&world), vec![[0.0, 0.0, 1.0, 0.5]; n]);
}

/// Two linked mesh prims (root 970000, child 970001) and a lone mesh 970002.
fn mesh_linkset_fixture(update_flags: u32) -> (World, BuildTool, BuildSettings, [usize; 3]) {
    let (mut world, tool, settings) = fixture();
    let handle = world.main_region.expect("demo region");
    let updates = [(970_000, 0), (970_001, 970_000), (970_002, 0)]
        .map(|(local_id, parent_id)| {
            let mut update = crate::demo::action_avatar(false);
            update.pcode = aurora_prim::params::LL_PCODE_VOLUME;
            update.local_id = local_id;
            update.full_id = Uuid::from_u128(u128::from(local_id));
            update.parent_id = parent_id;
            update.update_flags = update_flags;
            update.extra = Default::default();
            update.volume.sculpt = Some(aurora_prim::params::SculptParams {
                texture: Uuid::from_u128(1),
                sculpt_type: 5,
            });
            update
        })
        .to_vec();
    world.apply(NetEvent::ObjectUpdates { handle, objects: updates });
    let idx = [970_000u32, 970_001, 970_002].map(|id| world.objects.index_of_uuid(&Uuid::from_u128(u128::from(id))).unwrap());
    (world, tool, settings, idx)
}

#[test]
fn animated_mesh_checkbox_takes_a_whole_linkset_like_the_legacy_panel() {
    use crate::ui::context::flags::{OBJECT_MODIFY, OBJECT_MOVE};
    let (mut world, mut tool, mut settings, [root, child, lone]) = mesh_linkset_fixture(OBJECT_MODIFY | OBJECT_MOVE);
    assert_eq!(root_of(&world, child), root);
    // A whole two-prim linkset: one root, its two prims.
    tool.click_select(&mut world, &settings, Some(child), false);
    assert_eq!(tool.sel_prims(&world).len(), 2);
    assert_eq!(tool.animated_mesh_root(&world), Some((root, 0, true)));
    // A lone mesh prim.
    tool.click_select(&mut world, &settings, Some(lone), false);
    assert_eq!(tool.animated_mesh_root(&world), Some((lone, 0, true)));
    // Two linksets.
    tool.click_select(&mut world, &settings, Some(root), true);
    assert_eq!(tool.animated_mesh_root(&world), None);
    // A plain prim root is eligible and owns the flags in either selection.
    let root_object = world.objects.get_mut(root).unwrap();
    root_object.volume.sculpt = None;
    root_object.extra.extended_mesh_flags = Some(1);
    settings.edit_linked = true;
    tool.click_select(&mut world, &settings, Some(root), false);
    assert_eq!(tool.animated_mesh_root(&world), Some((root, 1, true)));
    tool.click_select(&mut world, &settings, Some(child), false);
    assert_eq!(tool.animated_mesh_root(&world), Some((root, 1, true)));

    // No modify right on the linkset.
    let (mut world, mut tool, settings, [root, child, _]) = mesh_linkset_fixture(OBJECT_MOVE);
    tool.click_select(&mut world, &settings, Some(child), false);
    assert_eq!(tool.animated_mesh_root(&world), Some((root, 0, false)));
}

#[test]
fn creator_navigation_crosses_single_face_links_and_wraps_both_ways() {
    let (mut world, mut tool, mut settings) = fixture();
    let root = object(&world, 99610);
    let child = object(&world, 99611);
    tool.face_counts.insert(world.objects.get(root).unwrap().full_id, 3);
    tool.face_counts.insert(world.objects.get(child).unwrap().full_id, 1);
    settings.edit_linked = true;
    tool.set_edit_mode(&mut world, &mut settings, EditMode::Face);
    tool.face_click(&mut world, Some(root), Some(2), false);
    for expected in [(child, 0), (root, 0), (root, 1), (root, 2), (child, 0)] {
        tool.select_next_part(&mut world, &mut settings, true, false);
        assert_eq!(tool.sel_te(&world), [expected]);
    }
    tool.select_next_part(&mut world, &mut settings, false, false);
    assert_eq!(tool.sel_te(&world), [(root, 2)]);
}

#[test]
fn creator_navigation_shift_skips_selected_neighbors_in_both_directions() {
    for next in [true, false] {
        let (mut world, mut tool, mut settings) = fixture();
        let root = object(&world, 99610);
        let child = object(&world, 99611);
        let handle = world.objects.get(root).unwrap().key.region;
        let mut extra = crate::demo::worn::root();
        extra.local_id = 99615;
        extra.full_id = crate::demo::action_id(99615);
        extra.parent_id = 99610;
        extra.name_values.clear();
        let last = world.objects.upsert(handle, extra);
        settings.edit_linked = true;
        tool.selection_linked = true;
        let anchor = if next { root } else { last };
        let wanted = if next { last } else { root };
        tool.add(&world, world.objects.get(child).unwrap().key);
        tool.add(&world, world.objects.get(anchor).unwrap().key);
        tool.select_next_link(&mut world, &mut settings, next, true);
        assert_eq!(tool.selection.first(), Some(&world.objects.get(wanted).unwrap().key));
        assert_eq!(tool.selection.len(), 3);
        let full = tool.selection.clone();
        tool.select_next_link(&mut world, &mut settings, next, true);
        assert_eq!(tool.selection, full);
    }
}

/// LLToolSelectRect::handleRectangleSelection (llglsandbox.cpp): under
/// @fartouch its distance stands for MaxSelectDistance, limit or no limit,
/// and under @interact no rectangle selects anything.
#[test]
fn rlva_rectangles_follow_fartouch_and_select_nothing_under_interact() {
    use crate::ui::context::flags::{OBJECT_MOVE, OBJECT_YOU_OWNER};
    let (mut world, mut tool, mut settings) = fixture();
    let mine = object(&world, 99614);
    let position = world.objects.get(mine).unwrap().position;
    let eye = position - Vec3::X * 10.0;
    let view = glam::camera::rh::view::look_at_mat4(eye, position, Vec3::Z);
    let projection = glam::camera::rh::proj::directx::perspective_infinite_reverse(1.0, 1.0, 0.1);
    tool.cam = geom::Cam::new(eye, position, projection * view, 1.0, 800.0, 800.0, 1.0);
    world.agent.position = eye;
    set_root_flags(&mut world, mine, OBJECT_YOU_OWNER | OBJECT_MOVE);
    let root = world.objects.get(root_of(&world, mine)).unwrap().key;
    let issuer = world.objects.get(mine).unwrap().full_id;
    let agent = world.agent_id;
    world.rlva_configure(true);
    let restrict = |world: &mut World, text: &str| {
        assert!(world.rlva.receive(&aurora_net::ChatMessage {
            from_name: "Controller".to_owned(),
            source_id: issuer,
            owner_id: agent,
            source_type: aurora_net::ChatSourceType::Object,
            chat_type: aurora_net::ChatType::OwnerSay,
            region: None,
            position: glam::Vec3::ZERO,
            message: text.to_owned(),
        }));
    };
    let take = |world: &mut World, tool: &mut BuildTool, settings: &BuildSettings| {
        tool.deselect_all(world);
        tool.rect_select(world, settings, None, (0.0, 0.0), (800.0, 800.0), false);
        tool.selection.contains(&root)
    };
    settings.select_owned_only = true;
    (settings.limit_select_distance, settings.max_select_distance) = (true, 5.0);
    assert!(!take(&mut world, &mut tool, &settings), "farther than MaxSelectDistance");
    restrict(&mut world, "@fartouch:12=n");
    assert!(take(&mut world, &mut tool, &settings), "the @fartouch distance stands for it");
    restrict(&mut world, "@fartouch:12=y");
    settings.limit_select_distance = false;
    assert!(take(&mut world, &mut tool, &settings));
    restrict(&mut world, "@fartouch:5=n");
    assert!(!take(&mut world, &mut tool, &settings), "@fartouch limits with the setting off");
    restrict(&mut world, "@fartouch:5=y");
    restrict(&mut world, "@interact=n");
    assert!(!take(&mut world, &mut tool, &settings) && tool.selection.is_empty());
}

#[test]
fn large_selections_keep_face_counts_and_follow_mesh_arrival_and_shape_changes() {
    let (mut world, mut tool, mut settings) = fixture();
    let handle = world.main_region.unwrap();
    let prim = cycle_update(99614);
    let mesh = uuid::Uuid::from_u128(52);
    let objects = (0..1030)
        .map(|n| {
            let mut object = prim.clone();
            object.local_id = 980_000 + n;
            object.full_id = uuid::Uuid::from_u128(u128::from(object.local_id));
            object.parent_id = 0;
            if n == 0 {
                object.volume.sculpt = Some(aurora_prim::params::SculptParams {
                    texture: mesh,
                    sculpt_type: aurora_prim::params::LL_SCULPT_TYPE_MESH,
                });
            }
            object
        })
        .collect();
    world.apply(NetEvent::ObjectUpdates { handle, objects });
    tool.selection = (980_000..981_030).map(|local_id| ObjKey { region: handle, local_id }).collect();
    settings.show_detailed_selection = true;
    assert_eq!(tool.prepare_highlights(&world, &settings, false).wire.len(), tool.selection.len());
    settings.show_detailed_selection = false;
    assert_eq!(
        tool.prepare_highlights(&world, &settings, false).contours.len(),
        tool.selection.len()
    );
    let first = world.objects.index_of(&tool.selection[0]).unwrap();
    let second = world.objects.index_of(&tool.selection[1]).unwrap();

    tool.refresh_selection_face_counts(&world, |_| None);
    assert_eq!(tool.face_counts.len(), 1029);
    assert!(!tool.face_count_known(&world, first));
    assert_eq!(tool.num_faces(&world, second), 6);
    for count in [2, 4, 4] {
        tool.refresh_selection_face_counts(&world, |id| (*id == mesh).then_some(count));
        assert_eq!(tool.num_faces(&world, first), count);
        assert_eq!(tool.face_counts.len(), 1030);
    }
    tool.refresh_selection_face_counts(&world, |_| None);
    assert!(!tool.face_count_known(&world, first), "a rejected LOD revokes its previous count");
    assert_eq!(tool.num_faces(&world, first), 8);

    world.objects.get_mut(second).unwrap().volume.profile.hollow = 0.5;
    tool.selection.truncate(2);
    tool.refresh_selection_face_counts(&world, |_| Some(4));
    assert_eq!(tool.num_faces(&world, second), 7);
    assert_eq!(tool.face_counts.len(), 2);
    assert_eq!(tool.face_count_shapes.len(), 2);
}

#[test]
fn a_prim_is_counted_again_when_a_hollow_gives_it_a_seventh_face() {
    let (mut world, mut tool, mut settings) = fixture();
    let idx = object(&world, 99614);
    // the box's count, kept by the app for its shape
    let count = tool.num_faces(&world, idx);
    assert_eq!(count, 6);
    tool.set_face_count(&world, idx, count);
    assert!(tool.face_count_known(&world, idx));
    // LLPrimitive::setVolume: the TE count follows the new volume
    world.objects.get_mut(idx).unwrap().volume.profile.hollow = 0.5;
    assert!(!tool.face_count_known(&world, idx));
    assert_eq!(tool.num_faces(&world, idx), 7);
    tool.set_edit_mode(&mut world, &mut settings, EditMode::Face);
    tool.face_click(&mut world, Some(idx), Some(6), false);
    assert_eq!(tool.sel_te(&world), [(idx, 6)]);
    tool.set_face_count(&world, idx, 7);
    assert!(tool.face_count_known(&world, idx));
    tool.forget_face_count(&world.objects.get(idx).unwrap().full_id);
    assert!(!tool.face_count_known(&world, idx));
}

/// The demo object `local_id` of the selection cycle, as the simulator
/// sends it.
pub(super) fn cycle_update(local_id: u32) -> aurora_net::objects::ObjectUpdate {
    crate::demo::selection_cycle_events()
        .into_iter()
        .find_map(|event| match event {
            NetEvent::ObjectUpdates { objects, .. } => objects.into_iter().find(|o| o.local_id == local_id),
            _ => None,
        })
        .expect("demo object")
}

/// The object of `update` comes from the region east of its own under a
/// new number, as after a border crossing; its new key.
pub(super) fn cross_east(world: &mut World, mut update: aurora_net::objects::ObjectUpdate, new_local_id: u32) -> ObjKey {
    let idx = world.objects.index_of_uuid(&update.full_id).expect("object");
    let old = world.objects.get(idx).unwrap().key;
    let there = old.region + (256u64 << 32);
    update.local_id = new_local_id;
    update.position.x -= 256.0;
    world.apply(NetEvent::ObjectUpdates {
        handle: there,
        objects: vec![update],
    });
    let new = ObjKey {
        region: there,
        local_id: new_local_id,
    };
    assert_eq!(world.objects.index_of(&new), Some(idx), "the same object, rekeyed");
    new
}

#[test]
fn a_selected_object_stays_selected_when_it_crosses_into_another_region() {
    // #4483: LLSelectMgr keeps the same LLViewerObject across the border
    let (mut world, mut tool, settings) = fixture();
    let idx = object(&world, 99614);
    tool.click_select(&mut world, &settings, Some(idx), false);
    let old = world.objects.get(idx).unwrap().key;
    assert_eq!(tool.selection, [old]);
    tool.faces.insert(old, vec![2]);
    tool.grid_objects = vec![old];
    tool.point_pick = Some((old, glam::DVec3::new(0.1, 0.2, 0.3)));
    tool.update(&mut world, &settings, None, (0.0, 0.0), true, Mods::default());

    let new = cross_east(&mut world, cycle_update(99614), 7614);
    tool.update(&mut world, &settings, None, (0.0, 0.0), true, Mods::default());
    assert_eq!(tool.selection, [new]);
    assert_eq!(tool.faces.get(&new), Some(&vec![2]));
    assert!(!tool.faces.contains_key(&old));
    assert_eq!(tool.grid_objects, [new]);
    assert_eq!(tool.point_pick.map(|(k, _)| k), Some(new));
    assert!(world.take_rekeyed().is_empty(), "taken by the build tool");
}

/// Two prims of the same local id in two regions keep their own physics
/// values, and a prim takes its own over a border.
#[test]
fn physics_values_are_kept_by_object_not_by_local_id() {
    let (mut world, mut tool, _) = fixture();
    let idx = object(&world, 99614);
    let (id, key) = world.objects.get(idx).map(|o| (o.full_id, o.key)).unwrap();
    let params = |density| aurora_net::build::PhysicsParams {
        density,
        ..Default::default()
    };
    tool.on_physics_properties(&world, key.region, vec![(key.local_id, params(1200.0))]);
    // the same local id in another region, whose prim is not known
    tool.on_physics_properties(&world, key.region + (512u64 << 32), vec![(key.local_id, params(5.0))]);
    assert_eq!(tool.physics.len(), 1);
    assert_eq!(tool.physics[&id].density, 1200.0);
    let new = cross_east(&mut world, cycle_update(99614), 7614);
    tool.on_physics_properties(&world, new.region, vec![(new.local_id, params(900.0))]);
    assert_eq!(tool.physics.len(), 1);
    assert_eq!(tool.physics[&id].density, 900.0);
    // a large answer trims the properties held: the physics of an object
    // still there stay, selected or not
    let gone = Uuid::from_u128(7);
    tool.physics.insert(gone, params(1.0));
    tool.physics_materials_known.insert(gone);
    let props = (0..4200u128)
        .map(|n| ObjectProps {
            object_id: Uuid::from_u128(10_000 + n),
            ..Default::default()
        })
        .collect();
    tool.selection.clear();
    tool.on_properties(&world, props, []);
    assert!(tool.physics.contains_key(&id) && tool.physics_materials_known.contains(&id));
    assert!(!tool.physics.contains_key(&gone) && !tool.physics_materials_known.contains(&gone));
}

/// Area Search's Edit takes the whole object, not the face picked in it
/// before.
#[test]
fn select_many_forgets_the_faces_picked_before() {
    let (mut world, mut tool, settings) = fixture();
    let idx = object(&world, 99614);
    let key = world.objects.get(idx).unwrap().key;
    let other = ObjKey { region: 1, local_id: 1 };
    tool.faces = HashMap::from([(key, vec![2]), (other, vec![3])]);
    assert!(tool.select_many(&mut world, &settings, &[idx]));
    assert_eq!(tool.selection, [key]);
    assert_eq!(tool.faces, HashMap::from([(other, vec![3])]));
}

#[test]
fn rekeys_are_followed_in_order_and_leave_other_keys_alone() {
    let key = |region: u64, local_id: u32| ObjKey { region, local_id };
    let pairs = [(key(1, 10), key(2, 50)), (key(2, 50), key(3, 7))];
    assert_eq!(rekeyed(key(1, 10), &pairs), key(3, 7), "two crossings between two frames");
    assert_eq!(rekeyed(key(1, 11), &pairs), key(1, 11));
    let mut keys = [key(1, 10), key(2, 9)];
    rekey_all(&mut keys, &pairs);
    assert_eq!(keys, [key(3, 7), key(2, 9)]);
    let mut faces = HashMap::from([(key(1, 10), vec![1u8]), (key(4, 4), vec![3])]);
    rekey_map(&mut faces, &pairs);
    assert_eq!(faces, HashMap::from([(key(3, 7), vec![1u8]), (key(4, 4), vec![3])]));
}

#[test]
fn a_grab_follows_its_object_into_the_next_region() {
    // #4483: LLToolGrab reads the object's region and local ID each time
    let (mut world, mut tool, _) = fixture();
    let idx = object(&world, 99614);
    let movable = 1 << 8; // FLAGS_OBJECT_MOVE
    world.objects.get_mut(idx).unwrap().update_flags |= movable;
    let old = world.objects.get(idx).unwrap().key;
    let point = world.objects.get(idx).unwrap().position + world.region_offset(old.region).unwrap();
    tool.grab_down(
        &mut world,
        idx,
        point,
        aurora_net::TouchSurface::default(),
        (0.0, 0.0),
        Mods::default(),
    );
    let mut update = cycle_update(99614);
    update.update_flags |= movable;
    let new = cross_east(&mut world, update, 7614);
    let rekeys = world.take_rekeyed();
    tool.follow_rekeyed(&world, &rekeys);
    tool.out.clear();
    tool.grab_hover(&world, (12.0, 0.0), Mods::default());
    let Some(aurora_net::NetCommand::ObjectGrabUpdate { handle, position, .. }) = tool.out.last() else {
        panic!("the drag goes on: {:?}", tool.out);
    };
    assert_eq!(*handle, new.region);
    // the demo object stands at x = 138 of the region left: about 118 m
    // west of the corner of the one it entered
    assert!((-130.0..-100.0).contains(&position.x), "{position}");
    tool.grab_up();
    assert!(
        matches!(tool.out.last(), Some(aurora_net::NetCommand::ObjectRelease { handle, local_id, .. })
        if *handle == new.region && *local_id == new.local_id)
    );
}

/// #5499: LLSelectMgr::selectDuplicate's NoCopyPermsNoObject names the
/// first root as its properties gave it, and leaves the name out before
/// they come (the reference viewers show '' there). One notification, as
/// the reference viewers' toast, and no nearby chat line to toast twice.
#[test]
fn a_refused_shift_drag_copy_names_the_object_when_its_name_is_known() {
    let (mut world, mut tool, _) = fixture();
    let (_, o) = world.objects.iter().find(|(_, o)| o.parent_id == 0 && !o.is_avatar()).unwrap();
    let (key, full_id) = (o.key, o.full_id);
    let (notices, chat) = (world.notifications.list.len(), world.chat.len());
    tool.copy_refused_notice(&mut world, key);
    assert_eq!(
        world.notifications.list.last().map(|n| n.body.clone()),
        Some(aurora_i18n::tr!("build-copy-no-permission-unnamed").to_string())
    );
    tool.props.insert(
        full_id,
        ObjectProps {
            object_id: full_id,
            name: "Garden bench".into(),
            ..Default::default()
        },
    );
    tool.copy_refused_notice(&mut world, key);
    let text = world.notifications.list.last().map(|n| n.body.clone()).unwrap_or_default();
    assert!(text.contains("Garden bench"), "{text}");
    assert_eq!(world.notifications.list.len(), notices + 2);
    assert_eq!(world.chat.len(), chat, "no nearby chat line");
}

/// The region puts a Create prim where its own raycast lands, which may be
/// away from the clicked point (a phantom prim, a mesh's physics shape):
/// with nothing else on its way, the prim of the requested size still takes
/// the new objects' look, as Firestorm gives it to every created prim.
#[test]
fn a_create_prim_the_region_put_elsewhere_still_takes_its_look() {
    let (mut world, mut tool, settings) = fixture();
    let point = anchor_point(&world);
    let scale = Vec3::new(0.3, 0.4, 0.5);
    tool.expect_new_defaults(None);
    tool.note_placed(scale, point);
    tool.expect_created(&world);
    tool.out.clear();
    arrive_at(&mut world, 99941, scale, point + Vec3::new(6.0, 0.0, 0.0));
    tool.update(&mut world, &settings, None, (0.0, 0.0), true, Mods::default());
    assert_eq!(sent_defaults(&tool), (1, 1), "the look is given");
    assert!(tool.new_asked.is_empty(), "the request answered");
}

/// The places of the prims asked for move with the world frame: after a
/// teleport the same local coordinates in another region are not the place
/// of a request asked in the last one; a logout forgets them all.
#[test]
fn a_teleport_moves_the_places_asked_and_a_logout_forgets_them() {
    let (mut world, mut tool, settings) = fixture();
    let point = anchor_point(&world);
    let scale = Vec3::new(0.3, 0.4, 0.5);
    tool.update(&mut world, &settings, None, (0.0, 0.0), true, Mods::default());
    tool.expect_new_defaults(None);
    tool.note_placed(scale, point);
    asked_ago(&mut tool, 20);
    let now = std::time::Instant::now();
    assert!(tool.late_near(scale, point, now), "a late request there");
    // another region, 2 km east, is now the main one
    let (x, y) = world.main_origin().expect("main region");
    world.main_region = Some(aurora_net::origin_to_handle(x + 2048, y));
    tool.update(&mut world, &settings, None, (0.0, 0.0), true, Mods::default());
    assert!(!tool.late_near(scale, point, now), "not this region's place");
    assert!(
        tool.late_near(scale, point - Vec3::new(2048.0, 0.0, 0.0), now),
        "still where it was asked"
    );
    world.main_region = None;
    tool.update(&mut world, &settings, None, (0.0, 0.0), true, Mods::default());
    assert!(tool.new_asked.is_empty() && tool.late.is_empty() && tool.late_evicted.is_empty());
}

/// A confirmed placement the build tools then refuse (beyond the
/// selection distance) leaves the late requests there in place: the next
/// click asks again.
#[test]
fn a_refused_confirmed_placement_keeps_the_late_requests() {
    let (mut world, mut tool, mut settings) = fixture();
    let point = anchor_point(&world);
    let size = Some(Vec3::new(0.3, 0.4, 0.5));
    tool.expect_new_defaults(None);
    tool.note_placed(Vec3::new(0.3, 0.4, 0.5), point);
    asked_ago(&mut tool, 80);
    tool.close(&mut world, &mut settings);
    let mut imports = armed_preview(&world);
    let mut limited = settings.clone();
    limited.limit_select_distance = true;
    limited.max_select_distance = 0.1;
    let now = std::time::Instant::now();
    let click = |imports: &mut crate::imports::Imports, tool: &mut BuildTool, world: &mut World, s: &BuildSettings, at| {
        imports.send_anchor(tool, world, s, size, point, None, (0.0, 0.0), at)
    };
    assert!(!click(&mut imports, &mut tool, &mut world, &limited, now), "asks first");
    let second = now + std::time::Duration::from_secs(2);
    assert!(!click(&mut imports, &mut tool, &mut world, &limited, second), "refused: too far");
    assert!(!tool.late.is_empty(), "the late request is still remembered");
    let third = second + std::time::Duration::from_secs(1);
    assert!(!click(&mut imports, &mut tool, &mut world, &settings, third), "asks again");
    assert_eq!(imports.message, aurora_i18n::tr!("import-try-anchor-unsure"));
}

/// The armed preview's click belongs to the import window: closed (by
/// Ctrl+U before its close runs), the next click is the world's.
#[test]
fn a_preview_is_placed_only_while_the_import_window_is_open() {
    let (world, _, _) = fixture();
    let mut imports = armed_preview(&world);
    imports.open = true;
    assert!(imports.anchor_armed());
    imports.open = false;
    assert!(!imports.anchor_armed(), "closed: the click is the world's");
}

/// The anchor's cube takes the mesh's own size: before its preparation has
/// given it, nothing is sent, and the window says to click again.
#[test]
fn a_preview_waits_for_the_size_of_its_mesh() {
    let (mut world, mut tool, settings) = fixture();
    let point = anchor_point(&world);
    let mut imports = armed_preview(&world);
    let now = std::time::Instant::now();
    assert!(!imports.send_anchor(&mut tool, &mut world, &settings, None, point, None, (0.0, 0.0), now));
    assert!(tool.new_asked.is_empty(), "no cube of another size sent");
    assert_eq!(imports.message, aurora_i18n::tr!("import-try-anchor-preparing"));
    let size = Some(Vec3::new(0.3, 0.4, 0.5));
    assert!(imports.send_anchor(&mut tool, &mut world, &settings, size, point, None, (0.0, 0.0), now));
    assert!(imports.message.is_empty(), "then placed");
}

/// A Create click while the anchor is on its way: the anchor refused by
/// the region would leave that prim to be taken for it, so the anchor is
/// given up and neither prim takes the preview nor the anchor's look.
#[test]
fn a_create_click_while_a_preview_is_on_its_way_gives_the_preview_up() {
    let (mut world, mut tool, settings) = fixture();
    let point = anchor_point(&world);
    let size = Vec3::new(0.3, 0.4, 0.5);
    let mut imports = armed_preview(&world);
    let now = std::time::Instant::now();
    assert!(imports.send_anchor(&mut tool, &mut world, &settings, Some(size), point, None, (0.0, 0.0), now));
    tool.expect_new_defaults(None);
    tool.note_placed(size, point);
    assert!(tool.take_anchor_abandoned(), "the anchor is given up");
    let idx = arrive_at(&mut world, 99957, size, point);
    assert!(!tool.awaited_anchor(&world, idx), "no prim of that place is the anchor's");
}

/// A copy or a rez the build tools stopped waiting for can still come,
/// anywhere: it holds the preview back for a minute, then asks the person
/// first, as a late Create does.
#[test]
fn a_late_copy_holds_the_preview_back_like_a_late_create() {
    let (world, mut tool, _) = fixture();
    let point = anchor_point(&world);
    let size = Vec3::new(0.3, 0.4, 0.5);
    tool.expect_copies(&world, 1);
    let start = std::time::Instant::now();
    let after = start + std::time::Duration::from_secs(20);
    assert!(tool.late_near(size, point, after), "its prim could still come");
    let past = start + std::time::Duration::from_secs(90);
    assert!(!tool.late_near(size, point, past), "not expected any more");
    assert!(tool.late_unsure_near(size, point, past), "but the person is asked first");
    tool.forget_late_near(size, point);
    assert!(!tool.late_unsure_near(size, point, past), "then forgotten");
}

/// A scene preview's cube takes the size its current preparation gave: a
/// size kept from before a reload with other bounds makes the click wait.
#[test]
fn a_scene_preview_waits_for_the_size_of_its_current_preparation() {
    let (world, _, _) = fixture();
    let mut imports = armed_preview(&world);
    let entry = &mut imports.entries[0];
    entry.local_scene = true;
    entry.local_scene_size = Some(Vec3::new(1.0, 2.0, 3.0));
    entry.local_published = true;
    entry.local_generation = entry.preview_generation;
    assert_eq!(imports.anchor_size(), Some(Vec3::new(1.0, 2.0, 3.0)));
    imports.entries[0].preview_generation += 1;
    assert_eq!(imports.anchor_size(), None, "reloaded: the old size is not used");
}

/// `local_model` is the instance chosen in the list: with two instances of
/// one model, the second gives the anchor its own size and the hologram
/// that model's mesh.
#[test]
fn a_preview_anchor_follows_the_instance_chosen() {
    let (world, _, _) = fixture();
    let mut imports = armed_preview(&world);
    imports.open = true;
    let mesh = uuid::Uuid::from_u128(7);
    let entry = &mut imports.entries[0];
    entry.local_mesh_ids = vec![mesh];
    entry.local_model = 1;
    entry.local_scene = false;
    let Some(crate::imports::Source::Mesh(draft)) = &mut entry.source else {
        panic!("mesh")
    };
    let scene = std::sync::Arc::make_mut(&mut draft.scene);
    scene.instances.truncate(1);
    scene.instances[0].model = 0;
    let mut second = scene.instances[0].clone();
    second.transform = glam::Mat4::from_scale(Vec3::new(2.0, 3.0, 4.0));
    scene.instances.push(second);
    let scale = draft.options.scale;
    assert_eq!(
        imports.anchor_size(),
        Some(Vec3::new(2.0, 3.0, 4.0) * scale),
        "the second instance's size"
    );
    assert_eq!(imports.anchor_mesh(), Some(mesh), "its model's mesh");
}

/// A Create placed where a given-up anchor's prim could stand, of its
/// size, takes no look nor place: either prim may answer either request.
/// One of another size is told apart by its size and keeps both.
#[test]
fn a_create_beside_a_given_up_preview_takes_no_look_of_its_own() {
    let (mut world, mut tool, settings) = fixture();
    let point = anchor_point(&world);
    let size = Vec3::new(0.3, 0.4, 0.5);
    let mut imports = armed_preview(&world);
    let now = std::time::Instant::now();
    assert!(imports.send_anchor(&mut tool, &mut world, &settings, Some(size), point, None, (0.0, 0.0), now));
    let region = world.objects.get(object(&world, 99610)).unwrap().key.region;
    let pose = Some((region, Vec3::ONE, glam::Quat::IDENTITY));
    tool.expect_new_defaults(pose);
    tool.note_placed(size, point + Vec3::X);
    let last = tool.new_asked.back().unwrap();
    assert!(last.no_defaults && last.pose.is_none(), "ambiguous: nothing of its own");
    tool.expect_new_defaults(pose);
    tool.note_placed(Vec3::splat(2.0), point + Vec3::X);
    let last = tool.new_asked.back().unwrap();
    assert!(!last.no_defaults && last.pose.is_some(), "another size: its look and place");
}

/// Inspect open beside a Pay, Buy or Open window of the same object: the row
/// highlighted in Inspect keeps the root's colour, the others the children's,
/// in each outline style.
#[test]
fn a_window_outline_leaves_the_prims_inspect_marks_as_they_are() {
    let (world, mut tool, mut settings) = fixture();
    let (root, child, other) = (object(&world, 99610), object(&world, 99612), object(&world, 99614));
    settings.show_highlight = true;
    for (supported, detailed) in [(true, true), (true, false), (false, true), (false, false)] {
        tool.wireframe_supported = supported;
        settings.show_detailed_selection = detailed;
        let mut highlights = tool.prepare_highlights(&world, &settings, false);
        let window = vec![(root, true), (child, false), (other, false)];
        tool.add_outlines(&mut highlights, &settings, [(root, false), (child, true)], || window);
        assert_eq!(highlights.wire.get(&root), Some(&false));
        assert_eq!(highlights.wire.get(&child), Some(&true));
        assert!(!highlights.contours.contains_key(&root) && !highlights.contours.contains_key(&child));
        let drawn = if supported && detailed {
            &highlights.wire
        } else {
            &highlights.contours
        };
        assert_eq!(drawn.get(&other), Some(&false), "the window's other prims are outlined");
    }
}

/// A Pay, Buy or Open window outlines its object in the selection's style,
/// with "Show highlight" on, unless something is selected: its prims are not
/// even gathered then.
#[test]
fn a_window_outline_follows_the_selection_options_and_yields_to_a_selection() {
    let (mut world, mut tool, mut settings) = fixture();
    let (paid, other) = (object(&world, 99612), object(&world, 99614));
    let drawn = |tool: &BuildTool, world: &World, settings: &BuildSettings| {
        let mut highlights = tool.prepare_highlights(world, settings, false);
        let mut gathered = false;
        tool.add_window_outline(&mut highlights, settings, || {
            gathered = true;
            vec![(paid, true)]
        });
        assert_eq!(gathered, settings.show_highlight && tool.selection.is_empty());
        highlights
    };
    settings.show_highlight = true;
    settings.occlude_selection = false;
    for (supported, detailed) in [(true, true), (true, false), (false, true), (false, false)] {
        tool.wireframe_supported = supported;
        settings.show_detailed_selection = detailed;
        let highlights = drawn(&tool, &world, &settings);
        let wire = supported && detailed;
        assert_eq!(highlights.wire.get(&paid), wire.then_some(&true));
        assert_eq!(highlights.contours.get(&paid), (!wire).then_some(&true));
        assert!(!highlights.through_walls, "never seen through walls");
    }

    settings.show_highlight = false;
    let highlights = drawn(&tool, &world, &settings);
    assert!(highlights.wire.is_empty() && highlights.contours.is_empty());
    settings.show_highlight = true;

    tool.click_select(&mut world, &settings, Some(other), false);
    assert!(!tool.selection.is_empty());
    let highlights = drawn(&tool, &world, &settings);
    assert!(highlights.contours.contains_key(&other));
    assert!(!highlights.contours.contains_key(&paid) && !highlights.wire.contains_key(&paid));
    tool.click_select(&mut world, &settings, None, false);
    assert!(tool.selection.is_empty());
    assert!(drawn(&tool, &world, &settings).contours.contains_key(&paid));
}

// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   llmath/m3math.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//   newview/fsfloaterposer.cpp, newview/fsjointpose.h,
//   newview/fsposeranimator.cpp, newview/fsposeranimator.h
//     Copyright (c) 2024 Angeldark Raymaker @ Second Life
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

use super::*;

#[test]
fn poser_sensitivity_is_persisted_and_scales_the_shared_gizmo_setting() {
    let mut editor = Editor {
        poser: State {
            active: true,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut config = crate::settings::Settings::default().poser;
    assert!(!editor.sync_poser_settings(&mut config));
    editor.set_poser_sensitivity(0.8);
    assert!(editor.sync_poser_settings(&mut config));
    assert_eq!(config.sensitivity, 0.8);
    assert_eq!(editor.poser.sensitivity, 0.8);
    assert!(!editor.sync_poser_settings(&mut config));

    editor.set_poser_sensitivity(f32::NAN);
    assert_eq!(editor.poser.sensitivity, super::super::gizmo::DEFAULT_SENSITIVITY);
    assert_eq!(editor.poser.config.sensitivity, super::super::gizmo::DEFAULT_SENSITIVITY);
}
use crate::{demo, scene::avatar::AvatarLibrary};
use aurora_net::NetEvent;

fn fixture() -> (World, Editor) {
    let lib = Arc::new(AvatarLibrary::load());
    let mut world = World::new(lib.clone());
    world.agent_id = demo::DEMO_AGENT;
    world.main_region = Some(1);
    world.apply(NetEvent::ObjectUpdates {
        handle: 1,
        objects: vec![demo::action_avatar(false)],
    });
    world.apply(NetEvent::ObjectUpdates {
        handle: 1,
        objects: vec![demo::poser::peer()],
    });
    let rig = &lib.rig;
    world.avatar_poses.insert(
        world.agent_id,
        rig.world_with(&rig.local_rot, Vec3::ZERO, &rig.local_pos, &rig.scale)
            .iter()
            .zip(&rig.default_world_inv)
            .map(|(p, i)| *p * *i)
            .collect(),
    );
    let mut editor = Editor::default();
    editor.open_poser();
    editor.pose_layers(&world);
    (world, editor)
}
pub(super) fn render(world: &mut World, editor: &Editor) {
    let rig = &world.avatar_lib.rig;
    let frame = editor.editor_frame(world).unwrap();
    let pose = &editor.poser.sessions[&world.agent_id].pose;
    world.avatar_poses.insert(
        world.agent_id,
        pose.matrices(rig, frame.model)
            .iter()
            .zip(&rig.default_world_inv)
            .map(|(p, i)| *p * *i)
            .collect(),
    );
}
pub(super) fn selected_fixture() -> (World, Editor) {
    let (world, mut editor) = fixture();
    let frame = Frame::new(&world).unwrap();
    let rig = &world.avatar_lib.rig;
    editor.select(rig.names["mHead"], rig, &frame);
    (world, editor)
}
/// An animation loaded into the poser drives the joints it keys: a joint
/// switched off is posed again and switched on (a selective load too, as a
/// pose file's selective load re-enables what it applies), and a selective
/// load still leaves a joint the user posed.
#[test]
fn a_loaded_animation_switches_its_joints_back_on_and_selective_keeps_posed_ones() {
    use aurora_assets::anim::{JointMotion, RotKey};
    let (world, _) = fixture();
    let rig = &world.avatar_lib.rig;
    let frame = Frame::new(&world).unwrap();
    let (head, chest) = (rig.names["mHead"], rig.names["mChest"]);
    let keyed = Quat::from_rotation_y(0.5);
    let mut animation = clip::document::Document::new().meta;
    for name in ["mHead", "mChest"] {
        animation.joints.push(JointMotion {
            joint_name: name.to_owned(),
            priority: -1,
            rot_keys: [0.0, animation.duration].map(|time| RotKey { time, rotation: keyed }).to_vec(),
            pos_keys: Vec::new(),
        });
    }
    for (mode, chest_loaded) in [(document::LoadMode::All, true), (document::LoadMode::Selective, false)] {
        let mut session = data::Session::new(SubjectPose::capture(rig, &frame).unwrap());
        let pose = Arc::make_mut(&mut session.pose);
        let own = Quat::from_rotation_x(0.3);
        pose.rotations[head] = (pose.rotations[head] * own).normalize();
        pose.enabled[head] = false;
        pose.rotations[chest] = (pose.rotations[chest] * own).normalize();
        assert!(session.edited(head) && session.edited(chest));
        let chest_before = session.pose.rotations[chest];
        super::load_animation(rig, &mut session, animation.clone(), mode);
        assert!(session.pose.enabled[head], "{mode:?}: the head is posed again");
        assert!(
            session.pose.rotations[head].dot(keyed).abs() > 0.9999,
            "{mode:?}: the head takes the file's"
        );
        let chest_kept = session.pose.rotations[chest].dot(chest_before).abs() > 0.9999;
        assert_eq!(!chest_kept, chest_loaded, "{mode:?}: the posed chest");
    }
}
/// A joint switched off comes back only when the file gives it a value: an
/// empty track gives none, nor does a position in a load of the rotations.
#[test]
fn a_loaded_animation_leaves_off_the_joints_it_gives_no_value() {
    use aurora_assets::anim::{JointMotion, PosKey, RotKey};
    let (world, _) = fixture();
    let rig = &world.avatar_lib.rig;
    let frame = Frame::new(&world).unwrap();
    let mut animation = clip::document::Document::new().meta;
    let track = |name: &str| JointMotion {
        joint_name: name.to_owned(),
        priority: -1,
        rot_keys: Vec::new(),
        pos_keys: Vec::new(),
    };
    let mut turned = track("mHead");
    turned.rot_keys.push(RotKey {
        time: 0.0,
        rotation: Quat::from_rotation_y(0.5),
    });
    let mut moved = track("mPelvis");
    moved.pos_keys.push(PosKey {
        time: 0.0,
        position: Vec3::new(0.0, 0.0, 0.2),
    });
    animation.joints.extend([turned, moved, track("mNeck")]);
    let joints = ["mHead", "mPelvis", "mNeck"].map(|name| rig.names[name]);
    for (mode, positions) in [
        (document::LoadMode::All, true),
        (document::LoadMode::Selective, true),
        (document::LoadMode::Rotations, false),
        (document::LoadMode::SelectiveRotations, false),
    ] {
        let mut session = data::Session::new(SubjectPose::capture(rig, &frame).unwrap());
        session.set_joints_enabled(joints, false);
        super::load_animation(rig, &mut session, animation.clone(), mode);
        assert_eq!(joints.map(|b| session.pose.enabled[b]), [true, positions, false], "{mode:?}");
    }
}
/// A file that moves a wrist bends its arm, but never a joint switched off
/// above it, and a switched-off joint the file does not name keeps the place
/// it was moved to.
#[test]
fn a_loaded_translation_leaves_the_stored_pose_of_switched_off_joints() {
    use aurora_assets::anim::{JointMotion, PosKey};
    let (world, _) = fixture();
    let rig = &world.avatar_lib.rig;
    let frame = Frame::new(&world).unwrap();
    let (wrist, elbow, shoulder) = (rig.names["mWristLeft"], rig.names["mElbowLeft"], rig.names["mShoulderLeft"]);
    let other = rig.names["mWristRight"];
    let mut animation = clip::document::Document::new().meta;
    animation.joints.push(JointMotion {
        joint_name: "mWristLeft".to_owned(),
        priority: -1,
        rot_keys: Vec::new(),
        pos_keys: vec![PosKey {
            time: 0.0,
            position: rig.local_pos[wrist] + Vec3::new(0.05, -0.12, -0.05),
        }],
    });
    let load = |off: &[usize]| {
        let mut session = data::Session::new(SubjectPose::capture(rig, &frame).unwrap());
        Arc::make_mut(&mut session.pose).positions[other] += Vec3::new(0.0, 0.0, -0.1);
        session.set_joints_enabled(off.iter().copied(), false);
        let before = session.pose.clone();
        super::load_animation(rig, &mut session, animation.clone(), document::LoadMode::All);
        assert!(session.pose.valid(rig));
        (before, session.pose)
    };
    let (before, all_on) = load(&[]);
    assert!(!near(before.rotations[elbow], all_on.rotations[elbow]), "the arm reaches for it");
    for off in [elbow, shoulder] {
        let (before, after) = load(&[off, other]);
        for bone in [off, other] {
            assert_eq!(before.rotations[bone], after.rotations[bone]);
            assert_eq!(before.positions[bone], after.positions[bone]);
            assert!(!after.enabled[bone]);
        }
        let right = rig.names["mElbowRight"];
        assert!(near(before.rotations[right], after.rotations[right]), "nothing to reach for");
        assert!(
            after.positions[wrist].abs_diff_eq(before.positions[wrist], 1e-5),
            "the wrist keeps its shaped offset"
        );
    }
}
/// The same for a pose file: a joint switched off that it does not place
/// keeps the place it was moved to, and the arm above it does not bend.
#[test]
fn a_loaded_pose_file_leaves_the_place_of_a_switched_off_joint_it_does_not_name() {
    let (world, _) = fixture();
    let rig = &world.avatar_lib.rig;
    let frame = Frame::new(&world).unwrap();
    let (wrist, elbow, head) = (rig.names["mWristLeft"], rig.names["mElbowLeft"], rig.names["mHead"]);
    let fresh = || data::Session::new(SubjectPose::capture(rig, &frame).unwrap());
    let mut source = fresh();
    Arc::make_mut(&mut source.pose).rotations[head] = Quat::from_rotation_z(0.5);
    let whole = document::Document::capture(rig, &source, "Head".into(), 4);
    let mut partial = serde_json::to_value(&whole).unwrap();
    let joints = partial["joints"].as_array_mut().unwrap();
    joints.retain(|j| j["name"] == "mHead" || j["name"] == "mWristLeft");
    joints.iter_mut().find(|j| j["name"] == "mWristLeft").unwrap()["enabled"] = false.into();
    let with_wrist: document::Document = serde_json::from_value(partial.clone()).unwrap();
    partial["joints"].as_array_mut().unwrap().retain(|j| j["name"] == "mHead");
    let head_only: document::Document = serde_json::from_value(partial).unwrap();
    for (document, mode) in [
        (&head_only, document::LoadMode::All),
        (&head_only, document::LoadMode::Selective),
        (&head_only, document::LoadMode::Rotations),
        // the wrist named and off in the file too, but its place not taken
        (&with_wrist, document::LoadMode::Rotations),
    ] {
        let mut session = fresh();
        Arc::make_mut(&mut session.pose).positions[wrist] += Vec3::new(0.0, 0.0, -0.1);
        session.set_joints_enabled([wrist], false);
        let before = session.pose.clone();
        assert!(document.apply(rig, &mut session, mode, Mat4::IDENTITY));
        assert_eq!(session.pose.positions[wrist], before.positions[wrist], "{mode:?}");
        assert!(near(session.pose.rotations[elbow], before.rotations[elbow]), "{mode:?}");
        assert!(near(session.pose.rotations[head], source.pose.rotations[head]), "{mode:?}");
    }
}
/// A saved pose gives a switched-off joint its moved place back, its parent
/// switched off or not.
#[test]
fn a_saved_pose_brings_back_the_place_of_a_switched_off_joint() {
    let (world, _) = fixture();
    let rig = &world.avatar_lib.rig;
    let frame = Frame::new(&world).unwrap();
    let (wrist, elbow) = (rig.names["mWristLeft"], rig.names["mElbowLeft"]);
    let fresh = || data::Session::new(SubjectPose::capture(rig, &frame).unwrap());
    for off in [vec![wrist], vec![elbow, wrist]] {
        let mut source = fresh();
        Arc::make_mut(&mut source.pose).positions[wrist] += Vec3::new(0.0, 0.0, -0.1);
        source.set_joints_enabled(off.iter().copied(), false);
        let saved = document::Document::capture(rig, &source, "Off".into(), 4);
        for mode in [document::LoadMode::All, document::LoadMode::Rotations] {
            let mut session = fresh();
            assert!(saved.apply(rig, &mut session, mode, Mat4::IDENTITY));
            assert!(off.iter().all(|b| !session.pose.enabled[*b]));
            let expected = if matches!(mode, document::LoadMode::All) {
                source.pose.positions[wrist]
            } else {
                session.base.positions[wrist]
            };
            assert!(session.pose.positions[wrist].abs_diff_eq(expected, 1e-5), "{mode:?} {off:?}");
            assert!(
                near(session.pose.rotations[elbow], source.pose.rotations[elbow]),
                "{mode:?} {off:?}"
            );
        }
    }
}
/// A file's joint both switched off and pinned gets no pin, and one whose place
/// comes from another body bends nothing above it.
#[test]
fn a_loaded_switched_off_joint_neither_pins_nor_bends_the_arm() {
    let (world, _) = fixture();
    let rig = &world.avatar_lib.rig;
    let frame = Frame::new(&world).unwrap();
    let (wrist, elbow, shoulder) = (rig.names["mWristLeft"], rig.names["mElbowLeft"], rig.names["mShoulderLeft"]);
    let fresh = || data::Session::new(SubjectPose::capture(rig, &frame).unwrap());
    let base = fresh();
    let mut value = serde_json::to_value(document::Document::capture(rig, &base, "Wrist".into(), 4)).unwrap();
    let joints = value["joints"].as_array_mut().unwrap();
    joints.retain(|j| j["name"] == "mWristLeft");
    joints[0]["enabled"] = false.into();
    joints[0]["locked"] = true.into();
    let place = base.base.positions[wrist] + Vec3::new(0.0, 0.0, -0.1);
    joints[0]["translation"] = serde_json::to_value(place.to_array()).unwrap();
    let mut document: document::Document = serde_json::from_value(value).unwrap();
    document.channels = document::Channels::LegacyAbsolute;
    for mode in [document::LoadMode::All, document::LoadMode::Rotations] {
        let mut session = fresh();
        assert!(document.apply(rig, &mut session, mode, Mat4::IDENTITY));
        assert!(!session.pose.enabled[wrist] && session.pose.locks.is_empty(), "{mode:?}");
        for joint in [elbow, shoulder] {
            assert!(near(session.pose.rotations[joint], base.pose.rotations[joint]), "{mode:?}");
        }
        assert_eq!(session.pose.positions[wrist], base.base.positions[wrist], "{mode:?}");
    }
    // a shoulder of another body, switched off, does not carry the wrist's
    // place away: the elbow does not bend after it
    let mut value = serde_json::to_value(document::Document::capture(rig, &base, "Lengths".into(), 4)).unwrap();
    let joints = value["joints"].as_array_mut().unwrap();
    joints.retain(|j| j["name"] == "mWristLeft" || j["name"] == "mShoulderLeft");
    for joint in joints.iter_mut() {
        let off = joint["name"] == "mShoulderLeft";
        let own = base.base.positions[if off { shoulder } else { wrist }];
        // the wrist's offset differs a little too, or it would not be solved
        let place = own
            + if off {
                Vec3::new(0.0, 0.0, 0.2)
            } else {
                Vec3::new(0.0, -0.001, 0.0)
            };
        joint["enabled"] = (!off).into();
        joint["translation"] = serde_json::to_value(place.to_array()).unwrap();
    }
    let mut lengths: document::Document = serde_json::from_value(value).unwrap();
    lengths.channels = document::Channels::LegacyAbsolute;
    let mut session = fresh();
    assert!(lengths.apply(rig, &mut session, document::LoadMode::All, Mat4::IDENTITY));
    let bend = session.pose.rotations[elbow].angle_between(base.pose.rotations[elbow]);
    assert!(bend < 0.1, "the elbow bends by {bend}");
    // a selective load switches it on again: pinned as the file says
    let mut session = fresh();
    assert!(document.apply(rig, &mut session, document::LoadMode::SelectiveRotations, Mat4::IDENTITY));
    assert!(session.pose.enabled[wrist] && session.pose.locks.contains_key(&wrist));
}
/// A joint switched off keeps its pose, unseen, through what changes the
/// whole pose, and shows it again once switched on.
#[test]
fn a_switched_off_joint_keeps_its_pose_through_whole_pose_changes() {
    for step in ["reset", "t-pose", "preset"] {
        let (world, mut editor) = fixture();
        let rig = world.avatar_lib.rig.clone();
        let frame = Frame::new(&world).unwrap();
        let (finger, other) = (rig.names["mHandIndex1Left"], rig.names["mHandMiddle1Left"]);
        editor.select(finger, &rig, &frame);
        let session = editor.poser.sessions.get_mut(&world.agent_id).unwrap();
        let own = Quat::from_rotation_z(0.37);
        for bone in [finger, other] {
            Arc::make_mut(&mut session.pose).rotations[bone] = own;
        }
        session.set_joints_enabled([finger], false);
        let before = session.pose.clone();
        match step {
            "reset" => editor.pose_operation(&rig, &frame, controls::Operation::ResetAll),
            "t-pose" => editor.pose_operation(&rig, &frame, controls::Operation::TPose),
            _ => {
                editor.poser.preset = 1;
                editor.hand_preset(&rig, Some(true));
            }
        }
        let pose = &editor.poser.sessions[&world.agent_id].pose;
        assert!(!pose.enabled[finger], "{step}: still off");
        assert_eq!(pose.rotations[finger], own, "{step}");
        assert_eq!(pose.origin[finger], before.origin[finger], "{step}");
        assert_eq!(pose.hold_rotation[finger], before.hold_rotation[finger], "{step}");
        assert!(!near(pose.rotations[other], own), "{step}: the others change");
        if step == "reset" {
            assert!(!editor.reset_available(true), "nothing is left to reset");
        }
        let session = editor.poser.sessions.get_mut(&world.agent_id).unwrap();
        session.set_joints_enabled([finger], true);
        let pose = &session.pose;
        assert!(pose.enabled[finger], "{step}: on again");
        assert!(near(pose.rotations[finger], own), "{step}: its pose is back");
        assert_eq!(pose.origin[finger], before.origin[finger], "{step}");
        assert_eq!(pose.hold_rotation[finger], before.hold_rotation[finger], "{step}");
    }
}
/// A selective load fits a whole place without turning the joints above it
/// that it keeps.
#[test]
fn a_selective_load_never_bends_a_joint_it_keeps() {
    let (world, _) = fixture();
    let rig = &world.avatar_lib.rig;
    let frame = Frame::new(&world).unwrap();
    let (wrist, elbow, shoulder) = (rig.names["mWristLeft"], rig.names["mElbowLeft"], rig.names["mShoulderLeft"]);
    let fresh = || data::Session::new(SubjectPose::capture(rig, &frame).unwrap());
    let base = fresh();
    let mut value = serde_json::to_value(document::Document::capture(rig, &base, "Wrist".into(), 4)).unwrap();
    let joints = value["joints"].as_array_mut().unwrap();
    joints.retain(|j| j["name"] == "mWristLeft");
    let place = base.base.positions[wrist] + Vec3::new(0.0, 0.0, -0.1);
    joints[0]["translation"] = serde_json::to_value(place.to_array()).unwrap();
    let mut document: document::Document = serde_json::from_value(value).unwrap();
    document.channels = document::Channels::LegacyAbsolute;
    let own = Quat::from_rotation_z(0.4);
    for (mode, held) in [(document::LoadMode::All, false), (document::LoadMode::Selective, true)] {
        for kept in [elbow, shoulder] {
            let mut session = fresh();
            Arc::make_mut(&mut session.pose).rotations[kept] = own;
            assert!(document.apply(rig, &mut session, mode, Mat4::IDENTITY));
            if held {
                assert!(near(session.pose.rotations[kept], own), "{mode:?} {kept}");
            }
            assert!(
                session.pose.positions[wrist].abs_diff_eq(base.base.positions[wrist], 1e-5),
                "{mode:?}"
            );
        }
    }
    // without it, the arm does bend to reach the file's place
    let mut session = fresh();
    assert!(document.apply(rig, &mut session, document::LoadMode::Selective, Mat4::IDENTITY));
    assert!(
        !near(session.pose.rotations[shoulder], base.pose.rotations[shoulder])
            || !near(session.pose.rotations[elbow], base.pose.rotations[elbow])
    );
}
/// The place a file stores for a switched-off pelvis moves the whole body as
/// one: the joints below are solved the same with it or without it.
#[test]
fn a_switched_off_pelvis_s_stored_place_changes_no_joint_below() {
    let (world, _) = fixture();
    let rig = &world.avatar_lib.rig;
    let frame = Frame::new(&world).unwrap();
    let (pelvis, wrist) = (rig.pelvis, rig.names["mWristLeft"]);
    let base = data::Session::new(SubjectPose::capture(rig, &frame).unwrap());
    let load = |shift: Vec3| {
        let mut value = serde_json::to_value(document::Document::capture(rig, &base, "Arm".into(), 4)).unwrap();
        let joints = value["joints"].as_array_mut().unwrap();
        let names = [&rig.canonical_names[pelvis], &rig.canonical_names[wrist]];
        joints.retain(|j| names.iter().any(|name| j["name"] == name.as_str()));
        for joint in joints.iter_mut() {
            let off = joint["name"] == names[0].as_str();
            joint["enabled"] = (!off).into();
            let place = if off { shift } else { base.base.positions[wrist] * 0.8 };
            joint["translation"] = serde_json::to_value(place.to_array()).unwrap();
        }
        let mut document: document::Document = serde_json::from_value(value).unwrap();
        document.channels = document::Channels::LegacyAbsolute;
        let mut session = data::Session::new(SubjectPose::capture(rig, &frame).unwrap());
        assert!(document.apply(rig, &mut session, document::LoadMode::All, Mat4::IDENTITY));
        session.pose
    };
    let (still, moved) = (load(Vec3::ZERO), load(Vec3::new(0.3, -0.2, 0.5)));
    assert!(
        moved.positions[pelvis].distance(still.positions[pelvis]) > 0.5,
        "the place is stored"
    );
    assert!(
        !near(
            still.rotations[rig.names["mElbowLeft"]],
            base.pose.rotations[rig.names["mElbowLeft"]]
        ),
        "the arm is solved"
    );
    let world_of = |pose: &SubjectPose| rig.world_with(&pose.rotations, Vec3::ZERO, &pose.positions, &pose.scales);
    let (a, b) = (world_of(&still), world_of(&moved));
    for joint in (0..rig.len()).filter(|j| rig.parent[*j].is_some()) {
        assert!(moved.rotations[joint].angle_between(still.rotations[joint]) < 1e-3, "{joint}");
        let from_pelvis = |m: &[Mat4]| m[joint].w_axis.truncate() - m[pelvis].w_axis.truncate();
        assert!(from_pelvis(&a).abs_diff_eq(from_pelvis(&b), 1e-3), "{joint}");
    }
}
/// A saved or exported pose bakes the pins, but a joint switched off above
/// a pinned one keeps its stored pose; the joints that are on keep the solve.
#[test]
fn a_snapshot_keeps_the_stored_pose_of_a_joint_switched_off_above_a_pin() {
    let (world, editor) = fixture();
    let rig = &world.avatar_lib.rig;
    let mut pose = (*editor.poser.sessions[&world.agent_id].base).clone();
    let (wrist, elbow, shoulder) = (rig.names["mWristLeft"], rig.names["mElbowLeft"], rig.names["mShoulderLeft"]);
    let mut bent = pose.clone();
    let at = pose.matrices(rig, Mat4::IDENTITY)[wrist].w_axis.truncate();
    assert!(bent.move_joint(rig, wrist, at + Vec3::new(0.1, -0.15, -0.2), false));
    pose.locks.insert(wrist, bent.matrices(rig, Mat4::IDENTITY)[wrist]);
    let solved = pose.resolved(rig, Mat4::IDENTITY);
    assert!(!near(solved.rotations[elbow], pose.rotations[elbow]), "the pin bends the elbow");
    pose.enabled[elbow] = false;
    let saved = pose.snapshot(rig, Mat4::IDENTITY).unwrap();
    assert_eq!(saved.rotations[elbow], pose.rotations[elbow]);
    assert_eq!(saved.positions[elbow], pose.positions[elbow]);
    assert!(near(saved.rotations[shoulder], solved.rotations[shoulder]));
}
/// Also .bvh shows the changed joints as an export writes them; a joint
/// switched off is not exported and keeps its stored pose until it is on.
#[test]
fn showing_the_export_leaves_a_switched_off_joint_as_stored() {
    let (world, editor, left, _, played) = captured_animation();
    let rig = &world.avatar_lib.rig;
    let mut pose = (*editor.poser.sessions[&world.agent_id].base).clone();
    pose.rotations[left] = (pose.rotations[left] * Quat::from_rotation_y(0.4)).normalize();
    pose.enabled[left] = false;
    let stored = pose.clone();
    assert!(!pose.shows_more_than_export(rig));
    assert!(!pose.release_changed(rig) && pose == stored);
    assert!(near(pose.origin[left], played));
    pose.enabled[left] = true;
    assert!(pose.shows_more_than_export(rig) && pose.release_changed(rig));
    assert!(near(pose.origin[left], rig.local_rot[left]) && !near(pose.rotations[left], stored.rotations[left]));
}

#[test]
fn poser_joint_toggle_falls_back_tracks_undo_and_survives_saved_pose_loads() {
    let (world, _) = fixture();
    let rig = &world.avatar_lib.rig;
    let frame = Frame::new(&world).unwrap();
    let bone = rig.names["mHead"];
    let mut session = data::Session::new(SubjectPose::capture(rig, &frame).unwrap());
    let animated_rotation = (rig.local_rot[bone] * Quat::from_rotation_z(0.42)).normalize();
    let animated_position = rig.local_pos[bone] + Vec3::new(0.03, 0.0, 0.0);
    let mut rotations = rig.local_rot.clone();
    let mut positions = rig.local_pos.clone();
    rotations[bone] = animated_rotation;
    positions[bone] = animated_position;
    session.set_joints_enabled([bone], false);
    assert!(!session.pose.enabled[bone]);
    let actual = session
        .pose
        .matrices_with_animation(rig, frame.model, &rotations, &positions, Vec3::ZERO);
    let mut expected_rotations = session.pose.rotations.clone();
    let mut expected_positions = session.pose.positions.clone();
    expected_rotations[bone] = animated_rotation;
    expected_positions[bone] = animated_position;
    let expected = rig.world_with(&expected_rotations, Vec3::ZERO, &expected_positions, &session.pose.scales);
    assert!(
        actual[bone].abs_diff_eq(expected[bone], 1e-5),
        "disabled joint follows its live animation"
    );
    let pelvis_offset = Vec3::new(0.08, -0.03, 0.02);
    let mut pelvis_pose = (*session.pose).clone();
    pelvis_pose.enabled[rig.pelvis] = false;
    let actual = pelvis_pose.matrices_with_animation(rig, frame.model, &rotations, &positions, pelvis_offset);
    let expected = rig.world_with(&rotations, pelvis_offset, &positions, &pelvis_pose.scales);
    assert!(
        actual[rig.pelvis].abs_diff_eq(expected[rig.pelvis], 1e-5),
        "disabled pelvis keeps the live offset"
    );

    session.history(false);
    assert!(session.pose.enabled[bone], "undo restores the enabled state");
    session.history(true);
    assert!(!session.pose.enabled[bone], "redo restores the disabled state");

    let document = document::Document::capture(rig, &session, "Disabled head".into(), 4);
    let encoded = serde_json::to_string(&document).unwrap();
    assert!(encoded.contains("\"enabled\":false"));
    let decoded: document::Document = serde_json::from_str(&encoded).unwrap();
    let mut loaded = data::Session::new(SubjectPose::capture(rig, &frame).unwrap());
    assert!(decoded.apply(rig, &mut loaded, document::LoadMode::All, frame.model));
    assert!(!loaded.pose.enabled[bone], "saved pose keeps a disabled joint");
    loaded = data::Session::new(SubjectPose::capture(rig, &frame).unwrap());
    assert!(decoded.apply(rig, &mut loaded, document::LoadMode::Selective, frame.model));
    assert!(loaded.pose.enabled[bone], "selective load enables joints it applies");

    let authored = session.authored(rig, frame.model).unwrap();
    // the head alone, switched off: nothing to write, refused like an
    // untouched pose
    assert!(storage::native(rig, &authored, "Disabled head".into(), 4).is_err());
    // with a posed chest beside it: the chest's track, none for the head
    let mut with_chest = authored.clone();
    let chest = rig.names["mChest"];
    with_chest.rotations[chest] = (with_chest.rotations[chest] * Quat::from_rotation_x(0.3)).normalize();
    let names = storage::native(rig, &with_chest, "Disabled head".into(), 4)
        .unwrap()
        .animation
        .joints
        .iter()
        .map(|joint| joint.joint_name.clone())
        .collect::<Vec<_>>();
    assert!(
        names.contains(&"mChest".to_owned()) && !names.contains(&"mHead".to_owned()),
        "{names:?}"
    );
    let bvh = bvh::encode(rig, &authored, false).unwrap();
    let mut neutral_head = authored.clone();
    neutral_head.enabled[bone] = true;
    neutral_head.rotations[bone] = Quat::IDENTITY;
    assert_eq!(
        bvh,
        bvh::encode(rig, &neutral_head, false).unwrap(),
        "disabled head exports neutral rotation"
    );
}
#[test]
fn poser_joint_rework_selective_load_reenables_an_already_off_edited_joint() {
    let (world, _) = fixture();
    let rig = &world.avatar_lib.rig;
    let frame = Frame::new(&world).unwrap();
    let head = rig.names["mHead"];
    let neck = rig.names["mNeck"];
    let mut source = data::Session::new(SubjectPose::capture(rig, &frame).unwrap());
    let saved = Arc::make_mut(&mut source.pose);
    saved.rotations[head] = (rig.local_rot[head] * Quat::from_rotation_z(0.35)).normalize();
    saved.origin[head] = rig.local_rot[head];
    saved.enabled[head] = false;
    let expected = saved.rotations[head];
    let document = document::Document::capture(rig, &source, "Selective disabled joint".into(), 4);
    for mode in [document::LoadMode::Selective, document::LoadMode::SelectiveRotations] {
        let mut destination = data::Session::new(SubjectPose::capture(rig, &frame).unwrap());
        destination.set_joints_enabled([head], false);
        let pose = Arc::make_mut(&mut destination.pose);
        pose.rotations[head] = (rig.local_rot[head] * Quat::from_rotation_x(-0.5)).normalize();
        pose.rotations[neck] = (rig.local_rot[neck] * Quat::from_rotation_y(0.2)).normalize();
        let keep = pose.rotations[neck];
        assert!(destination.edited(head));
        assert!(document.apply(rig, &mut destination, mode, frame.model));
        assert!(destination.pose.enabled[head], "selective load must re-enable an already off joint");
        assert!(destination.pose.rotations[head].abs_diff_eq(expected, 1e-6));
        assert!(
            destination.pose.rotations[neck].abs_diff_eq(keep, 1e-6),
            "edited posed joints stay untouched"
        );
    }
}

#[test]
fn poser_joint_rework_disabled_pelvis_exports_no_bvh_translation_when_unlocked() {
    let (world, _) = fixture();
    let rig = &world.avatar_lib.rig;
    let frame = Frame::new(&world).unwrap();
    let mut pose = SubjectPose::capture(rig, &frame).unwrap();
    pose.enabled[rig.pelvis] = false;
    pose.positions[rig.pelvis] += Vec3::new(0.4, -0.2, 0.3);
    pose.rotations[rig.pelvis] = Quat::from_rotation_z(0.7);
    let actual = bvh::encode(rig, &pose, true).unwrap();
    pose.positions[rig.pelvis] = rig.local_pos[rig.pelvis];
    pose.rotations[rig.pelvis] = Quat::IDENTITY;
    assert_eq!(actual, bvh::encode(rig, &pose, true).unwrap());
}

#[test]
fn poser_joint_rework_row_and_finger_checkboxes_toggle_without_selecting_and_mirror_in_one_undo() {
    use crate::ui::widgets::elide_tests::Frames;
    for hands in [false, true] {
        for side in [Side::Left, Side::Right, Side::Mirror] {
            let (world, mut editor) = selected_fixture();
            let rig = &world.avatar_lib.rig;
            let frame = editor.editor_frame(&world).unwrap();
            editor.set_pose_side(side, rig, &frame);
            editor.poser.filter = if hands { "mHandIndex" } else { "mElbow" }.into();
            let name = match (hands, side) {
                (false, Side::Right) => "mElbowRight",
                (false, _) => "mElbowLeft",
                (true, Side::Right) => "mHandIndex1Right",
                (true, _) => "mHandIndex1Left",
            };
            let bone = rig.names[name];
            let other = editor.mirrors.counterpart(bone).unwrap();
            let selected = editor.selected;
            let before = editor.poser.sessions[&world.agent_id].pose.clone();
            let mut frames = Frames::new();
            let p = crate::theme::Theme::default().palette();
            let right_edge = std::cell::Cell::new(0.0);
            let side_px = std::cell::Cell::new(0.0);
            let mut draw = |ui: &mut egui::Ui| {
                ui.set_width(240.0);
                right_edge.set(ui.max_rect().right());
                side_px.set(ui.spacing().icon_width);
                if hands {
                    editor.hands_panel(ui, &p, rig, &frame);
                } else {
                    editor.bone_list(ui, &p, rig, &frame);
                }
            };
            for _ in 0..3 {
                frames.run(Vec::new(), &mut draw);
            }
            let shapes = frames.shapes(Vec::new(), &mut draw);
            let checks: Vec<_> = shapes
                .iter()
                .filter_map(|shape| match shape {
                    egui::Shape::Rect(r) if r.rect.size() == egui::Vec2::splat(side_px.get()) => Some(r.rect),
                    _ => None,
                })
                .collect();
            assert_eq!(checks.len(), if hands { 3 } else { 1 });
            assert!(
                checks.iter().all(|r| r.right() <= right_edge.get() + 0.01),
                "finger checkboxes fit the narrow joint column"
            );
            // past the end of its row, further than the 5 points egui forgives,
            // nothing is clicked (in the grid, the next cell is there)
            if !hands {
                let past = egui::pos2(checks[0].right() + 12.5, checks[0].center().y);
                frames.run(click(past), &mut draw);
            }
            frames.run(click(checks[0].center()), &mut draw);
            assert_eq!(editor.selected, selected, "the checkbox must not select its row");
            let session = editor.poser.sessions.get_mut(&world.agent_id).unwrap();
            assert!(!session.pose.enabled[bone]);
            assert_eq!(session.pose.enabled[other], side != Side::Mirror);
            assert_eq!(session.undo.len(), 1, "Mirror toggles both in one history entry");
            assert_eq!(session.pose.rotations, before.rotations, "the stored pose is retained");
            session.history(false);
            assert!(session.pose.enabled[bone] && session.pose.enabled[other]);
            session.history(true);
            assert!(!session.pose.enabled[bone]);
            assert_eq!(session.pose.enabled[other], side != Side::Mirror);
            let mut draw = |ui: &mut egui::Ui| {
                ui.set_width(240.0);
                if hands {
                    editor.hands_panel(ui, &p, rig, &frame);
                } else {
                    editor.bone_list(ui, &p, rig, &frame);
                }
            };
            frames.run(click(egui::pos2(checks[0].left() - 12.0, checks[0].center().y)), &mut draw);
            assert_eq!(editor.selected, Some(bone), "the rest of the cell still selects");
            assert!(!editor.poser.sessions[&world.agent_id].pose.enabled[bone]);
        }
    }
}

/// On the Mirror side one checkbox stands for both joints: with either side
/// off it shows off, and a click switches both on; the Left and Right sides
/// each show their own joint.
#[test]
fn poser_mirror_checkbox_shows_and_turns_round_both_sides() {
    for name in ["mElbow", "mHandIndex1"] {
        for off in ["Left", "Right"] {
            let (world, mut editor) = selected_fixture();
            let rig = &world.avatar_lib.rig;
            let frame = editor.editor_frame(&world).unwrap();
            let [left, right] = ["Left", "Right"].map(|side| rig.names[format!("{name}{side}").as_str()]);
            let single = if off == "Left" { Side::Left } else { Side::Right };
            editor.set_pose_side(single, rig, &frame);
            editor.toggle_pose_joint(if off == "Left" { left } else { right });
            assert_eq!([left, right].map(|b| editor.joint_shown_posed(b)), [off != "Left", off != "Right"]);
            editor.set_pose_side(Side::Mirror, rig, &frame);
            assert_eq!(
                [left, right].map(|b| editor.joint_shown_posed(b)),
                [false; 2],
                "{name}: {off} is off"
            );
            for on in [true, false] {
                editor.toggle_pose_joint(left);
                let session = &editor.poser.sessions[&world.agent_id];
                assert_eq!([left, right].map(|b| session.pose.enabled[b]), [on; 2], "{name}: {off} was off");
                assert_eq!(editor.joint_shown_posed(left), on);
            }
        }
    }
}

#[test]
fn poser_joint_rework_duplicate_pelvis_rows_have_independent_checkbox_hit_targets() {
    use crate::ui::widgets::elide_tests::Frames;
    let (world, mut editor) = selected_fixture();
    let rig = &world.avatar_lib.rig;
    let frame = editor.editor_frame(&world).unwrap();
    let p = crate::theme::Theme::default().palette();
    let mut frames = Frames::new();
    let side_px = std::cell::Cell::new(0.0);
    let mut draw = |ui: &mut egui::Ui| {
        ui.set_width(300.0);
        side_px.set(ui.spacing().icon_width);
        editor.bone_list(ui, &p, rig, &frame);
    };
    for _ in 0..3 {
        frames.run(Vec::new(), &mut draw);
    }
    let shapes = frames.shapes(Vec::new(), &mut draw);
    let first = shapes
        .iter()
        .find_map(|shape| match shape {
            egui::Shape::Rect(r) if r.rect.size() == egui::Vec2::splat(side_px.get()) => Some(r.rect),
            _ => None,
        })
        .unwrap();
    frames.run(click(first.center()), &mut draw);
    let session = &editor.poser.sessions[&world.agent_id];
    assert!(
        !session.pose.enabled[rig.pelvis],
        "the avatar-position row changes the pelvis exactly once"
    );
    assert_eq!(session.undo.len(), 1);
}

#[test]
fn poser_joint_rework_off_joint_slider_ignores_pointer_edits() {
    use crate::ui::widgets::elide_tests::{Frames, painted};
    for enabled in [true, false] {
        let (world, mut editor) = selected_fixture();
        let rig = &world.avatar_lib.rig;
        let frame = editor.editor_frame(&world).unwrap();
        let bone = editor.selected.unwrap();
        if !enabled {
            editor.toggle_pose_joint(bone);
        }
        let before = editor.poser.sessions[&world.agent_id].pose.rotations[bone];
        let undo = editor.poser.sessions[&world.agent_id].undo.len();
        let mut frames = Frames::new();
        let p = crate::theme::Theme::default().palette();
        let mut draw = |ui: &mut egui::Ui| {
            ui.set_width(650.0);
            editor.joint_controls(ui, &p, rig, &frame);
        };
        for _ in 0..3 {
            frames.run(Vec::new(), &mut draw);
        }
        let texts = frames.run(Vec::new(), &mut draw);
        let x = painted(&texts, "X").rect;
        // Sliders change while the pointer is held, unlike a button's release click.
        let events = click(egui::pos2(x.right() + 20.0, x.center().y));
        frames.run(events[..2].to_vec(), &mut draw);
        frames.run(events[2..].to_vec(), &mut draw);
        let session = &editor.poser.sessions[&world.agent_id];
        assert_eq!(!session.pose.rotations[bone].abs_diff_eq(before, 1e-6), enabled);
        assert_eq!(session.undo.len(), undo + usize::from(enabled));
    }
}

#[test]
fn poser_joint_rework_live_ancestor_keeps_animation_priority_over_child_pin() {
    let (world, _) = fixture();
    let rig = &world.avatar_lib.rig;
    let frame = Frame::new(&world).unwrap();
    let neck = rig.names["mNeck"];
    let head = rig.names["mHead"];
    let mut pose = SubjectPose::capture(rig, &frame).unwrap();
    pose.locks.insert(head, frame.joints[head]);
    pose.enabled[neck] = false;
    let mut animated = rig.local_rot.clone();
    animated[neck] = (animated[neck] * Quat::from_rotation_z(0.3)).normalize();
    let mut positions = rig.local_pos.clone();
    positions[neck] += Vec3::new(0.03, -0.02, 0.01);
    let actual = pose.matrices_with_animation(rig, frame.model, &animated, &positions, Vec3::ZERO);
    let parent = rig.parent[neck].unwrap();
    let expected = actual[parent] * Mat4::from_scale_rotation_translation(pose.scales[neck], animated[neck], positions[neck]);
    assert!(
        actual[neck].abs_diff_eq(expected, 1e-5),
        "a descendant pin cannot pose an off ancestor"
    );
    assert!(actual[head].is_finite());
}

/// Pinning a joint below one switched off leaves every joint where it shows,
/// whatever the animation does above it: the head under the neck, a wrist
/// under the elbow with the shoulder animated too, and with a second pin.
/// (Nearly: the solver settles a limb's middle joint on its own bend plane at
/// any pin, with every joint posed too. The pin on the place shown, which this
/// replaced, moved the joints several times further.)
#[test]
fn pinning_below_a_switched_off_joint_does_not_move_the_joint() {
    for (off, pins) in [
        (vec!["mNeck"], vec!["mHead"]),
        (vec!["mElbowRight"], vec!["mWristRight"]),
        (vec!["mElbowRight", "mShoulderRight"], vec!["mWristRight"]),
        (vec!["mElbowRight"], vec!["mWristRight", "mWristLeft"]),
        (vec!["mNeck", "mElbowRight"], vec!["mWristRight", "mHead"]),
    ] {
        let (mut world, mut editor) = fixture();
        let lib = world.avatar_lib.clone();
        let rig = &lib.rig;
        editor.mirrors.initialize(rig);
        for name in &off {
            editor.toggle_pose_joint(rig.names[*name]);
        }
        let stored = editor.poser.sessions[&world.agent_id].pose.clone();
        let mut live = stored.rotations.clone();
        for name in &off {
            let bone = rig.names[*name];
            assert!(!stored.enabled[bone]);
            live[bone] = (live[bone] * Quat::from_rotation_z(0.6)).normalize();
        }
        let shown = render_live(&mut world, &editor, &live, &stored.positions);
        for (at, name) in pins.iter().enumerate() {
            let frame = Frame::new(&world).unwrap();
            let bone = rig.names[*name];
            editor.select(bone, rig, &frame);
            let mut on_shown = (*editor.poser.sessions[&world.agent_id].pose).clone();
            on_shown.locks.insert(bone, frame.joints[bone]);
            let on_shown = on_shown.matrices_with_animation(rig, frame.model, &live, &stored.positions, Vec3::ZERO);
            editor.pose_operation(rig, &frame, controls::Operation::WorldLock);
            assert!(editor.poser.sessions[&world.agent_id].pose.locks.contains_key(&bone));
            let pinned = render_live(&mut world, &editor, &live, &stored.positions);
            let moved = |after: &[Mat4]| {
                let far = after.iter().zip(&shown).map(|(a, s)| a.w_axis.distance(s.w_axis));
                far.fold(0.0f32, f32::max)
            };
            let (now, then) = (moved(&pinned), moved(&on_shown));
            assert!(now < 0.02, "{off:?} off, {name} pinned: a joint moved {now} m");
            // (the first pin alone: a second one is solved beside it)
            assert!(
                at > 0 || now * 3.0 < then,
                "{off:?} off, {name} pinned: {now} m, {then} m on the place shown"
            );
        }
    }
}

/// Joints a saved pose loads switched off are, once switched on, as in a load
/// of the same joints posed: at the place saved, bending nothing above. One
/// still off above or below them changes nothing, and keeps its own place.
#[test]
fn joints_loaded_off_come_back_as_saved_when_switched_on() {
    let (world, _) = fixture();
    let rig = &world.avatar_lib.rig;
    let frame = Frame::new(&world).unwrap();
    let base = SubjectPose::capture(rig, &frame).unwrap();
    for (names, still_off) in [
        (&["mWristRight"][..], "mShoulderRight"),
        (&["mElbowRight", "mHandIndex3Right"][..], "mWristRight"),
    ] {
        let joints: Vec<usize> = names.iter().map(|n| rig.names[*n]).collect();
        let off = rig.names[still_off];
        let kept = base.positions[off] + Vec3::new(-0.04, 0.06, 0.05);
        let step = Vec3::new(0.01, 0.03, -0.02);
        let loaded = |on: bool| {
            let mut source = data::Session::new(base.clone());
            let pose = Arc::make_mut(&mut source.pose);
            for &bone in &joints {
                pose.positions[bone] += step;
                pose.enabled[bone] = on;
            }
            pose.positions[off] = kept;
            pose.enabled[off] = false;
            let document = document::Document::capture(rig, &source, "Arm".into(), 4);
            let mut session = data::Session::new(base.clone());
            assert!(document.apply(rig, &mut session, document::LoadMode::All, frame.model));
            session
        };
        let mut session = loaded(false);
        session.set_joints_enabled(joints.iter().copied(), true);
        let posed = loaded(true);
        for bone in 0..rig.len() {
            let (late, at_once) = (&session.pose, &posed.pose);
            let what = format!("{names:?}, {}", rig.canonical_names[bone]);
            assert!(near(late.rotations[bone], at_once.rotations[bone]), "{what}");
            assert!(near(late.rotations[bone], base.rotations[bone]), "{what}: nothing bends");
            assert!(late.positions[bone].abs_diff_eq(at_once.positions[bone], 1e-5), "{what}");
            assert_eq!(
                (late.scales[bone], late.enabled[bone]),
                (at_once.scales[bone], at_once.enabled[bone]),
                "{what}"
            );
        }
        for &bone in &joints {
            assert!(session.pose.positions[bone].abs_diff_eq(base.positions[bone] + step, 1e-5));
        }
        assert!(session.pose.positions[off].abs_diff_eq(kept, 1e-5) && !session.pose.enabled[off]);
    }
}

/// While the pose shows what an export writes, a pin whose solve bends a
/// joint switched off goes: the export would leave that share out.
#[test]
fn an_exported_pose_keeps_no_pin_through_a_switched_off_joint() {
    let (world, _) = fixture();
    let rig = &world.avatar_lib.rig;
    let frame = Frame::new(&world).unwrap();
    let (wrist, elbow) = (rig.names["mWristRight"], rig.names["mElbowRight"]);
    let mut pose = SubjectPose::capture(rig, &frame).unwrap();
    pose.rotations.clone_from(&rig.local_rot);
    pose.origin.clone_from(&rig.local_rot);
    pose.locks.insert(wrist, frame.joints[wrist]);
    assert!(!pose.release_changed(rig) && pose.locks.contains_key(&wrist));
    pose.enabled[elbow] = false;
    assert!(pose.shows_more_than_export(rig));
    assert_eq!(pose.lock_holders(rig, wrist), [elbow]);
    assert!(pose.release_changed(rig) && pose.locks.is_empty());
}

/// Whether `bone`'s rotation, position, scale or pin differ between two poses.
fn differs(a: &SubjectPose, b: &SubjectPose, bone: usize) -> bool {
    !a.rotations[bone].abs_diff_eq(b.rotations[bone], 1e-6)
        || !a.positions[bone].abs_diff_eq(b.positions[bone], 1e-6)
        || a.scales[bone] != b.scales[bone]
        || a.locks.contains_key(&bone) != b.locks.contains_key(&bone)
}

/// The skeleton drawn with these live animation channels under the poser
/// (`Pose::matrices_with_animation`), left in `world` as the renderer does;
/// returns the drawn matrices (without the avatar's model).
fn render_live(world: &mut World, editor: &Editor, live: &[Quat], positions: &[Vec3]) -> Vec<Mat4> {
    let rig = &world.avatar_lib.rig;
    let frame = editor.editor_frame(world).unwrap();
    let pose = &editor.poser.sessions[&world.agent_id].pose;
    let drawn = pose.matrices_with_animation(rig, frame.model, live, positions, Vec3::ZERO);
    world.avatar_poses.insert(
        world.agent_id,
        drawn.iter().zip(&rig.default_world_inv).map(|(p, i)| *p * *i).collect(),
    );
    drawn
}

/// The reviewer's case: the neck switched off while its animation turns it
/// 0.6 rad away from the pose kept for it, the head selected. An edit asking
/// for no change leaves the drawn head where it is and never rewrites the
/// neck's kept pose, in Rotation and in Position; a real edit lands where
/// asked, under the animated neck; the Position readout is the head's own
/// change, whatever the neck's animation does.
///
/// Also with a neck a shape slider mirrors (a negative scale) animated far
/// from rest, where a matrix alone does not tell the mirrored axis.
#[test]
fn poser_joint_off_parent_edits_work_in_the_drawn_frame_and_keep_the_off_pose() {
    for (rotate, neck_scale, turn, head_scale) in [
        (true, Vec3::ONE, 0.6),
        (false, Vec3::ONE, 0.6),
        (true, Vec3::new(-1.0, 1.0, 1.0), 2.1),
        (false, Vec3::new(-1.0, 1.0, 1.0), 2.1),
        (true, Vec3::new(1.0, -1.0, 1.0), 2.1),
        (false, Vec3::new(1.0, -1.0, 1.0), 2.1),
        (true, Vec3::new(1.0, 1.0, -1.0), 2.1),
        (false, Vec3::new(1.0, 1.0, -1.0), 2.1),
    ]
    .into_iter()
    .flat_map(|(rotate, neck_scale, turn)| {
        // the selected head mirrored too, as the neck or on another axis
        [Vec3::ONE, neck_scale, Vec3::new(1.0, -1.0, 1.0)]
            .into_iter()
            .map(move |head_scale| (rotate, neck_scale, turn, head_scale))
    }) {
        let (mut world, mut editor) = fixture();
        let lib = world.avatar_lib.clone();
        let rig = &lib.rig;
        let (neck, head) = (rig.names["mNeck"], rig.names["mHead"]);
        editor.mirrors.initialize(rig);
        {
            // the shape's own scales: the pose the poser began from has them
            let session = editor.poser.sessions.get_mut(&world.agent_id).unwrap();
            for pose in [Arc::make_mut(&mut session.base), Arc::make_mut(&mut session.pose)] {
                pose.scales[neck] = neck_scale;
                pose.scales[head] = head_scale;
            }
        }
        editor.toggle_pose_joint(neck);
        let stored = editor.poser.sessions[&world.agent_id].pose.clone();
        assert!(!stored.enabled[neck]);
        let mut live = stored.rotations.clone();
        live[neck] = (live[neck] * Quat::from_rotation_z(turn)).normalize();
        let positions = stored.positions.clone();
        let drawn = render_live(&mut world, &editor, &live, &positions);
        let frame = Frame::new(&world).unwrap();
        editor.poser.transform = if rotate { 0 } else { 1 };
        editor.select(head, rig, &frame);
        if !rotate {
            let shown = editor.joint_value(rig, &frame, head).unwrap();
            assert!(
                shown.abs_diff_eq(Vec3::ZERO, 1e-4),
                "the neck's animation is no change of the head's: {shown:?}"
            );
        }
        assert!(editor.commit_poser_manipulation(rig, &frame, rotate));
        let kept = |editor: &Editor| {
            let pose = &editor.poser.sessions[&world.agent_id].pose;
            assert!(
                pose.rotations[neck].abs_diff_eq(stored.rotations[neck], 1e-6)
                    && pose.positions[neck].abs_diff_eq(stored.positions[neck], 1e-6),
                "rotate {rotate}, neck scale {neck_scale}, head scale {head_scale}: the off neck keeps its pose"
            );
            pose.matrices_with_animation(rig, frame.model, &live, &positions, Vec3::ZERO)
        };
        let after = kept(&editor);
        assert!(
            after[head].abs_diff_eq(drawn[head], 1e-4),
            "rotate {rotate}, neck scale {neck_scale}, head scale {head_scale}: no change asked, the drawn head stays"
        );
        // a real edit lands where asked under the animated neck
        if rotate {
            let q = kinematics::signed_rotation(drawn[head], head_scale).unwrap();
            let wanted = (Quat::from_rotation_x(0.3) * q).normalize();
            editor.set_rotation(wanted);
            assert!(editor.commit_poser_manipulation(rig, &frame, true));
            let got = kinematics::signed_rotation(kept(&editor)[head], head_scale).unwrap();
            assert!(got.dot(wanted).abs() > 0.99999, "the head turns as the gizmo asks");
        } else {
            let target = drawn[head].w_axis.truncate() + Vec3::new(0.0, 0.03, 0.02);
            editor.position = target;
            assert!(editor.commit_poser_manipulation(rig, &frame, false));
            let got = kept(&editor)[head].w_axis.truncate();
            assert!(got.abs_diff_eq(target, 1e-4), "the head goes where it is dragged: {got:?}");
            render_live(&mut world, &editor, &live, &positions);
            let shown = editor.joint_value(rig, &Frame::new(&world).unwrap(), head).unwrap();
            assert!(
                shown.abs_diff_eq(Vec3::new(0.0, 0.03, 0.02), 1e-4),
                "the Position readout is the change asked: {shown:?}"
            );
        }
    }
}

/// A position drag never solves through a switched-off joint: the chain
/// starts below it (here the elbow is off, so the wrist moves alone and the
/// elbow and shoulder keep their kept pose).
#[test]
fn poser_joint_off_ancestor_stops_the_position_chain() {
    let (world, mut editor) = fixture();
    let rig = &world.avatar_lib.rig;
    let frame = Frame::new(&world).unwrap();
    let (wrist, elbow, shoulder) = (rig.names["mWristLeft"], rig.names["mElbowLeft"], rig.names["mShoulderLeft"]);
    editor.mirrors.initialize(rig);
    editor.toggle_pose_joint(elbow);
    let before = editor.poser.sessions[&world.agent_id].pose.clone();
    editor.poser.transform = 1;
    editor.select(wrist, rig, &frame);
    editor.position += Vec3::new(0.05, 0.0, 0.05);
    assert!(editor.commit_poser_manipulation(rig, &frame, false));
    let pose = &editor.poser.sessions[&world.agent_id].pose;
    for joint in [elbow, shoulder] {
        assert!(
            pose.rotations[joint].abs_diff_eq(before.rotations[joint], 1e-6),
            "{}",
            rig.canonical_names[joint]
        );
    }
    let place = pose.matrices(rig, frame.model)[wrist].w_axis.truncate();
    assert!(place.abs_diff_eq(editor.position, 1e-4), "the wrist still goes there");
}

/// Together: a follower switched off takes none of the leader's change
/// (Rotation from the gizmo and the sliders, Position, Scale), and a Position
/// drag bends none of the joints above it; Reset joint and the world pin
/// leave it; Mirror never copies its kept pose onto its opposite, nor onto an
/// opposite that is off (Firestorm: `if (!currentlyPosingJoint) continue;`).
#[test]
fn poser_joint_off_followers_take_no_change() {
    let (world, mut editor) = fixture();
    let rig = &world.avatar_lib.rig;
    let frame = Frame::new(&world).unwrap();
    let names = |list: &[&str]| list.iter().map(|n| rig.names[*n]).collect::<Vec<_>>();
    let [head, wrist, elbow, shoulder, left_wrist] = names(&["mHead", "mWristRight", "mElbowRight", "mShoulderRight", "mWristLeft"])[..]
    else {
        unreachable!()
    };
    editor.mirrors.initialize(rig);
    editor.select(head, rig, &frame);
    editor.poser.together.push(wrist);
    // the off wrist keeps a pose of its own
    {
        let session = editor.poser.sessions.get_mut(&world.agent_id).unwrap();
        let pose = Arc::make_mut(&mut session.pose);
        pose.rotations[wrist] = (pose.rotations[wrist] * Quat::from_rotation_y(0.4)).normalize();
    }
    editor.toggle_pose_joint(wrist);
    let start = editor.poser.sessions[&world.agent_id].pose.clone();
    let unchanged = |editor: &Editor, what: &str| {
        let pose = &editor.poser.sessions[&world.agent_id].pose;
        for joint in [wrist, elbow, shoulder] {
            assert!(
                pose.rotations[joint].abs_diff_eq(start.rotations[joint], 1e-6)
                    && pose.positions[joint].abs_diff_eq(start.positions[joint], 1e-6)
                    && pose.scales[joint] == start.scales[joint]
                    && !pose.locks.contains_key(&joint),
                "{what}: {}",
                rig.canonical_names[joint]
            );
        }
        assert!(!pose.enabled[wrist], "{what}");
    };
    // Position: the head moved 5 cm
    editor.poser.transform = 1;
    editor.position += Vec3::new(0.0, 0.05, 0.0);
    assert!(editor.commit_poser_manipulation(rig, &frame, false));
    let place = |pose: &SubjectPose| pose.matrices(rig, frame.model)[head].w_axis.truncate();
    assert!(
        place(&editor.poser.sessions[&world.agent_id].pose).distance(place(&start)) > 0.01,
        "the leader moves"
    );
    unchanged(&editor, "position");
    // Rotation: the gizmo, then the sliders
    editor.poser.drag_checkpoint = false;
    editor.poser.transform = 0;
    editor.select(head, rig, &frame);
    editor.poser.together.push(wrist);
    editor.set_rotation(Quat::from_rotation_z(0.3) * editor.rotation());
    assert!(editor.commit_poser_manipulation(rig, &frame, true));
    unchanged(&editor, "gizmo rotation");
    editor.apply_joint_value(rig, &frame, head, Vec3::new(12.0, 0.0, 0.0));
    unchanged(&editor, "slider rotation");
    // Scale
    editor.poser.transform = 2;
    editor.set_pose_scale(rig, head, Vec3::splat(1.2));
    unchanged(&editor, "scale");
    // the world pin, then Reset joint
    editor.pose_operation(rig, &frame, controls::Operation::WorldLock);
    assert!(editor.poser.sessions[&world.agent_id].pose.locks.contains_key(&head));
    unchanged(&editor, "world lock");
    editor.pose_operation(rig, &frame, controls::Operation::ResetJoint);
    let session = &editor.poser.sessions[&world.agent_id];
    assert!(!differs(&session.pose, &session.base, head), "the head is reset");
    unchanged(&editor, "reset joint");
    // Mirror: the off follower's kept pose does not go to its (on) opposite
    let left_before = editor.poser.sessions[&world.agent_id].pose.rotations[left_wrist];
    editor.pose_operation(rig, &frame, controls::Operation::Mirror);
    let pose = &editor.poser.sessions[&world.agent_id].pose;
    assert!(
        pose.rotations[left_wrist].abs_diff_eq(left_before, 1e-6),
        "an off joint's kept pose is not mirrored"
    );
    // Mirror from an on joint to an opposite that is off leaves the opposite
    editor.clear_together();
    editor.select(left_wrist, rig, &frame);
    {
        let session = editor.poser.sessions.get_mut(&world.agent_id).unwrap();
        let pose = Arc::make_mut(&mut session.pose);
        pose.rotations[left_wrist] = (pose.rotations[left_wrist] * Quat::from_rotation_x(0.5)).normalize();
    }
    editor.pose_operation(rig, &frame, controls::Operation::Mirror);
    unchanged(&editor, "mirror onto an off opposite");
}

/// The Mirror side (the counterpart following each change) never writes to
/// a counterpart that is switched off: gizmo, sliders and scale.
#[test]
fn poser_joint_off_counterpart_takes_no_mirrored_change() {
    let (world, mut editor) = fixture();
    let rig = &world.avatar_lib.rig;
    let frame = Frame::new(&world).unwrap();
    let (left, right) = (rig.names["mElbowLeft"], rig.names["mElbowRight"]);
    editor.select(left, rig, &frame);
    editor.set_pose_side(Side::Mirror, rig, &frame);
    assert_eq!(editor.selected, Some(left));
    {
        let session = editor.poser.sessions.get_mut(&world.agent_id).unwrap();
        Arc::make_mut(&mut session.pose).enabled[right] = false;
    }
    // each edit is a drag of its own, held against the pose it began on, in
    // the channel it edits: an edit that did nothing cannot pass on the
    // change of the one before
    let begin = |editor: &mut Editor, transform: usize| {
        end_drag(editor);
        editor.poser.transform = transform;
        editor.select(left, rig, &frame);
        editor.poser.sessions[&world.agent_id].pose.clone()
    };
    let check = |editor: &Editor, before: &SubjectPose, what: &str, changed: &dyn Fn(&SubjectPose) -> bool| {
        let pose = &editor.poser.sessions[&world.agent_id].pose;
        assert!(changed(pose), "{what}: the selected elbow changes");
        assert!(!differs(pose, before, right), "{what}: the off opposite does not");
    };
    let turned = |pose: &SubjectPose, before: &SubjectPose| !near(pose.rotations[left], before.rotations[left]);

    let before = begin(&mut editor, 0);
    editor.set_rotation(Quat::from_rotation_z(0.3) * editor.rotation());
    assert!(editor.commit_poser_manipulation(rig, &frame, true));
    check(&editor, &before, "gizmo", &|pose| turned(pose, &before));

    let before = begin(&mut editor, 0);
    editor.apply_joint_value(rig, &frame, left, Vec3::new(20.0, 5.0, 0.0));
    check(&editor, &before, "sliders", &|pose| turned(pose, &before));

    let before = begin(&mut editor, 1);
    editor.position += Vec3::new(0.02, 0.0, 0.03);
    assert!(editor.commit_poser_manipulation(rig, &frame, false));
    check(&editor, &before, "position", &|pose| {
        place(rig, pose, left).distance(place(rig, &before, left)) > 0.01
    });

    let before = begin(&mut editor, 2);
    editor.set_pose_scale(rig, left, Vec3::splat(1.3));
    check(&editor, &before, "scale", &|pose| {
        pose.scales[left].abs_diff_eq(Vec3::splat(1.3), 1e-5) && pose.scales[left] != before.scales[left]
    });
    // Reset joint in Mirror leaves the off opposite too
    let kept = Arc::make_mut(&mut editor.poser.sessions.get_mut(&world.agent_id).unwrap().pose);
    kept.rotations[right] = (kept.rotations[right] * Quat::from_rotation_y(0.2)).normalize();
    let right_kept = kept.rotations[right];
    editor.pose_operation(rig, &frame, controls::Operation::ResetJoint);
    assert_eq!(editor.poser.sessions[&world.agent_id].pose.rotations[right], right_kept);
}

/// Every editing entry (the compact window's sliders and the full window's
/// share `apply_joint_value`; the gizmo and the markers commit through
/// `commit_poser_manipulation`; the scale gizmo `set_pose_scale`) refuses a
/// selected joint that is switched off: nothing changes, no undo step.
#[test]
fn poser_joint_off_selected_joint_takes_no_edit_from_any_window() {
    let (world, mut editor) = selected_fixture();
    let rig = &world.avatar_lib.rig;
    let frame = Frame::new(&world).unwrap();
    let head = rig.names["mHead"];
    editor.toggle_pose_joint(head);
    let start = editor.poser.sessions[&world.agent_id].pose.clone();
    let undo = editor.poser.sessions[&world.agent_id].undo.len();
    for transform in 0..3 {
        editor.poser.transform = transform;
        editor.poser.drag_checkpoint = false;
        editor.apply_joint_value(rig, &frame, head, Vec3::new(0.3, 0.2, 1.4));
        if transform < 2 {
            editor.position += Vec3::splat(0.05);
            editor.set_rotation(Quat::from_rotation_z(0.5));
            assert!(editor.commit_poser_manipulation(rig, &frame, transform == 0));
        } else {
            editor.set_pose_scale(rig, head, Vec3::splat(1.5));
        }
        let session = &editor.poser.sessions[&world.agent_id];
        assert!(Arc::ptr_eq(&session.pose, &start), "transform {transform}: the pose is untouched");
        assert_eq!(session.undo.len(), undo, "transform {transform}: no undo step");
    }
}

/// The joint pane's switch changes every selected joint, the followers too
/// and in Mirror their opposites, in one undo step
/// (FSFloaterPoser::onClickToggleSelectedBoneEnabled).
#[test]
fn poser_joint_pane_switch_toggles_every_selected_joint() {
    for mirror in [false, true] {
        let (world, mut editor) = fixture();
        let rig = &world.avatar_lib.rig;
        let frame = Frame::new(&world).unwrap();
        let (elbow, wrist) = (rig.names["mElbowLeft"], rig.names["mWristLeft"]);
        editor.select(elbow, rig, &frame);
        editor.set_pose_side(if mirror { Side::Mirror } else { Side::Left }, rig, &frame);
        editor.poser.together.push(wrist);
        let mut joints = vec![elbow, wrist];
        if mirror {
            joints.extend([rig.names["mElbowRight"], rig.names["mWristRight"]]);
        }
        let undo = editor.poser.sessions[&world.agent_id].undo.len();
        for (step, on) in [false, true].into_iter().enumerate() {
            editor.toggle_selected_pose_joints();
            let session = &editor.poser.sessions[&world.agent_id];
            for &joint in &joints {
                assert_eq!(session.pose.enabled[joint], on, "{}", rig.canonical_names[joint]);
            }
            if !mirror {
                assert!(session.pose.enabled[rig.names["mElbowRight"]]);
            }
            assert_eq!(session.undo.len(), undo + step + 1, "one undo step");
        }
    }
}

pub(super) fn projector(point: Vec3) -> Projector {
    let eye = point + Vec3::new(-2.0, -3.0, 0.3);
    Projector {
        view_proj: glam::camera::rh::proj::directx::perspective_infinite_reverse(0.8, 800.0 / 900.0, 0.05)
            * glam::camera::rh::view::look_to_mat4(eye, (point - eye).normalize(), Vec3::Z),
        width: 800.0,
        height: 900.0,
        ppp: 1.0,
    }
}
#[test]
fn poser_face_position_press_keeps_the_value_and_drag_moves_in_tenths_of_a_millimetre() {
    use crate::ui::widgets::elide_tests::{Frames, painted};
    let mut editor = Editor::default();
    editor.poser.transform = 1;
    let p = crate::theme::Theme::default().palette();
    // a Position value is a change: it counts from zero
    for initial in [1.637, -0.016] {
        let mut frames = Frames::new();
        let mut value = Vec3::splat(initial);
        let draw = |ui: &mut egui::Ui, value: &mut Vec3| {
            ui.set_width(320.0);
            editor.axis_sliders(ui, &p, value, "mFaceLipCornerLeft");
        };
        let rows = frames.run(Vec::new(), |ui| draw(ui, &mut value));
        let at = painted(&rows, "X").rect.right_center() + egui::vec2(60.0, 0.0);
        let button = |pos, pressed| egui::Event::PointerButton {
            pos,
            pressed,
            button: egui::PointerButton::Primary,
            modifiers: egui::Modifiers::NONE,
        };
        frames.run(vec![egui::Event::PointerMoved(at), button(at, true)], |ui| draw(ui, &mut value));
        assert_eq!(value, Vec3::splat(initial), "pressing away from the center leaves the pose alone");
        let end = at + egui::vec2(20.0, 0.0);
        frames.run(vec![egui::Event::PointerMoved(end)], |ui| draw(ui, &mut value));
        frames.run(vec![button(end, false)], |ui| draw(ui, &mut value));
        assert!((value.x - initial - 0.002).abs() < 0.00011, "{value:?}");
        assert_eq!((value.y, value.z), (initial, initial));
    }
}

#[test]
fn poser_tabs_replace_visible_joints_and_selection_without_editing_the_pose() {
    use crate::ui::widgets::elide_tests::{Frames, painted};
    let (world, mut editor) = selected_fixture();
    let rig = &world.avatar_lib.rig;
    let frame = editor.editor_frame(&world).unwrap();
    let proj = projector(frame.joints[rig.pelvis].w_axis.truncate());
    let mut frames = Frames::new();
    let p = crate::theme::Theme::default().palette();
    let initial = editor.poser.sessions[&world.agent_id].pose.clone();
    // as if a worn mesh used every Other bone: the tab shows them all but
    // the spine, the groin and the skull (the full window's list alone)
    editor.poser.rigged = (0..rig.len()).filter(|b| group(&rig.canonical_names[*b]) == OTHER_GROUP).collect();
    let mut texts = Vec::new();
    for _ in 0..5 {
        texts = frames.run(Vec::new(), |ui| editor.show(ui.ctx(), &p, &world, &proj));
    }
    for (tab, key) in [
        (1, "poser-face"),
        (2, "poser-hands"),
        (3, "poser-misc"),
        (4, "poser-physics"),
        (0, "poser-body"),
    ] {
        let pointer = painted(&texts, aurora_i18n::text(key)).rect.center();
        for pressed in [true, false] {
            texts = frames.run(
                vec![
                    egui::Event::PointerMoved(pointer),
                    egui::Event::PointerButton {
                        pos: pointer,
                        pressed,
                        button: egui::PointerButton::Primary,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
                |ui| editor.show(ui.ctx(), &p, &world, &proj),
            );
        }
        assert_eq!(editor.poser.group, tab);
        assert_eq!(group(&rig.canonical_names[editor.selected.unwrap()]), tab);
        let shapes = frames.shapes(Vec::new(), |ui| editor.show(ui.ctx(), &p, &world, &proj));
        let markers = shapes
            .iter()
            .filter(|s| matches!(s, egui::Shape::Circle(c) if c.radius == 2.5 || c.radius == 4.5))
            .count();
        assert_eq!(
            markers,
            (0..rig.len())
                .filter(|b| group(&rig.canonical_names[*b]) == tab && proj.project(frame.joints[*b].w_axis.truncate()).is_some())
                .filter(|b| !inner_bone(&rig.canonical_names[*b]))
                .count(),
            "only active tab markers are painted"
        );
        for name in &rig.canonical_names {
            assert_eq!(editor.bone_visible(name), group(name) == tab && !inner_bone(name), "{name}");
        }
        for segment in editor.skeleton_segments(&world, &proj, &frame) {
            assert_eq!(group(&rig.canonical_names[segment.bone]), tab);
        }
        assert!(editor.poser.sessions[&world.agent_id].undo.is_empty());
        assert_eq!(editor.poser.sessions[&world.agent_id].pose.rotations, initial.rotations);
        assert_eq!(editor.poser.sessions[&world.agent_id].pose.positions, initial.positions);
    }
}
#[test]
fn poser_ignores_stale_ik_edit_state() {
    use crate::ui::widgets::elide_tests::Frames;
    let (world, mut editor) = fixture();
    let rig = &world.avatar_lib.rig;
    let bone = rig.names["mHead"];
    editor.object_handles = true;
    editor.limb_controls = true;
    let frame = editor.editor_frame(&world).unwrap();
    editor.select(bone, rig, &frame);
    assert_eq!(editor.root, bone);
    assert!(editor.mode == Mode::Direct);
    assert_eq!(editor.contact, Vec3::ZERO);
    let proj = projector(frame.joints[bone].w_axis.truncate());
    let mut frames = Frames::new();
    let p = crate::theme::Theme::default().palette();
    for _ in 0..3 {
        frames.run(Vec::new(), |ui| editor.show(ui.ctx(), &p, &world, &proj));
    }
    assert!(
        frames
            .ctx
            .memory(|m| m.area_rect(egui::Id::unique(("poser-joint", bone))))
            .is_some()
    );
    assert!(!editor.request().active);
    // Losing a subject during a drag must never fall through to IK authoring.
    editor.poser.sessions.clear();
    editor.commit_manipulation(rig, &frame, true);
    assert!(editor.goals.is_empty());
}
#[test]
fn poser_bone_marker_drag_rotates_the_pose_without_creating_a_binding_or_ik_goal() {
    use crate::ui::widgets::elide_tests::Frames;
    for mode in [0, 1] {
        let (mut world, mut editor) = selected_fixture();
        let bone = world.avatar_lib.rig.names[if mode == 0 { "mHead" } else { "mWristLeft" }];
        let frame = editor.editor_frame(&world).unwrap();
        editor.poser.transform = mode;
        editor.select(bone, &world.avatar_lib.rig, &frame);
        let proj = projector(frame.joints[bone].w_axis.truncate());
        let pointer = proj.project(frame.joints[bone].w_axis.truncate()).unwrap().0;
        let mut frames = Frames::new();
        // the window minimized to its bar: the joint is in the middle of a
        // screen narrower than the window and the drag happens in the world
        crate::ui::widgets::minimize_floater(&frames.ctx, "poser");
        let p = crate::theme::Theme::default().palette();
        let initial = editor.poser.sessions[&world.agent_id].pose.rotations[bone];
        let button = |pos, pressed| egui::Event::PointerButton {
            pos,
            pressed,
            button: egui::PointerButton::Primary,
            modifiers: egui::Modifiers::NONE,
        };
        let end = pointer + egui::vec2(35.0, -20.0);
        for (step, events) in [
            Vec::new(),
            Vec::new(),
            Vec::new(),
            vec![egui::Event::PointerMoved(pointer), button(pointer, true)],
            vec![egui::Event::PointerMoved(end)],
            vec![button(end, false)],
        ]
        .into_iter()
        .enumerate()
        {
            frames.run(events, |ui| editor.show(ui.ctx(), &p, &world, &proj));
            render(&mut world, &editor);
            if step < 3 {
                assert_eq!(editor.poser.sessions[&world.agent_id].pose.rotations[bone], initial);
                assert!(editor.poser.sessions[&world.agent_id].undo.is_empty());
            }
        }
        assert_eq!(editor.selected, Some(bone));
        if mode == 0 {
            assert!(initial.dot(editor.poser.sessions[&world.agent_id].pose.rotations[bone]).abs() < 0.999);
        } else {
            let session = &editor.poser.sessions[&world.agent_id];
            let moved = editor.editor_frame(&world).unwrap();
            assert!(moved.joints[bone].w_axis.distance(frame.joints[bone].w_axis) > 0.001);
            assert_attached(&world.avatar_lib.rig, &session.pose, &session.base, frame.model);
        }
        assert_eq!(editor.poser.sessions[&world.agent_id].undo.len(), 1);
        assert!(editor.goals.is_empty());
        editor.poser.sessions.get_mut(&world.agent_id).unwrap().history(false);
        assert_eq!(editor.poser.sessions[&world.agent_id].pose.rotations[bone], initial);
    }
}

#[test]
fn poser_pelvis_marker_drag_rotates_the_root_without_breaking_its_children() {
    use crate::ui::widgets::elide_tests::Frames;
    let (mut world, mut editor) = fixture();
    let rig = world.avatar_lib.rig.clone();
    let pelvis = rig.pelvis;
    let frame = editor.editor_frame(&world).unwrap();
    let proj = projector(frame.joints[pelvis].w_axis.truncate());
    let pointer = proj.project(frame.joints[pelvis].w_axis.truncate()).unwrap().0;
    let initial = editor.poser.sessions[&world.agent_id].pose.rotations[pelvis];
    let base = editor.poser.sessions[&world.agent_id].base.clone();
    let mut frames = Frames::new();
    crate::ui::widgets::minimize_floater(&frames.ctx, "poser");
    let p = crate::theme::Theme::default().palette();
    let button = |pos, pressed| egui::Event::PointerButton {
        pos,
        pressed,
        button: egui::PointerButton::Primary,
        modifiers: egui::Modifiers::NONE,
    };
    let end = pointer + egui::vec2(35.0, -20.0);
    for events in [
        Vec::new(),
        Vec::new(),
        vec![egui::Event::PointerMoved(pointer), button(pointer, true)],
        vec![egui::Event::PointerMoved(end)],
        vec![button(end, false)],
    ] {
        frames.run(events, |ui| editor.show(ui.ctx(), &p, &world, &proj));
        render(&mut world, &editor);
    }

    assert_eq!(editor.selected, Some(pelvis));
    let session = &editor.poser.sessions[&world.agent_id];
    assert!(initial.dot(session.pose.rotations[pelvis]).abs() < 0.999);
    assert_attached(&rig, &session.pose, &base, frame.model);
    assert_eq!(session.undo.len(), 1);
    assert!(editor.goals.is_empty());
}

#[test]
fn poser_static_layer_keeps_fk_ancestors_scales_and_world_locks() {
    let (mut world, mut editor) = fixture();
    let rig = world.avatar_lib.rig.clone();
    let head = rig.names["mHead"];
    let frame = Frame::new(&world).unwrap();
    let base = editor.poser.sessions[&world.agent_id].pose.clone();
    editor.select(head, &rig, &frame);
    editor.poser_transform(&rig, &frame, base.positions[head], Quat::from_rotation_z(0.4), true);
    render(&mut world, &editor);
    let result = &editor.poser.sessions[&world.agent_id].pose;
    assert!(result.rotations[head].dot(Quat::from_rotation_z(0.4)).abs() > 0.99999);
    assert_eq!(
        result.rotations[rig.parent[head].unwrap()],
        base.rotations[rig.parent[head].unwrap()]
    );
    let frame = Frame::new(&world).unwrap();
    editor.pose_operation(&rig, &frame, controls::Operation::WorldLock);
    let pose = editor.poser.sessions[&world.agent_id].pose.clone();
    let shifted = Mat4::from_translation(Vec3::new(2.0, 3.0, 4.0)) * frame.model;
    let locked = shifted * pose.matrices(&rig, shifted)[head];
    assert!(
        !locked.abs_diff_eq(frame.joints[head], 1e-4),
        "an unreachable lock must yield instead of detaching the head"
    );
    let resolved = pose.resolved(&rig, shifted);
    assert_eq!(resolved.positions, base.positions);
    let snapshot = pose.snapshot(&rig, shifted).unwrap();
    assert!(snapshot.matrices(&rig, Mat4::IDENTITY)[head].abs_diff_eq(pose.matrices(&rig, shifted)[head], 1e-4));
    let chest = rig.names["CHEST"];
    let mut scaled = (*pose).clone();
    scaled.scales[chest] *= 1.4;
    assert!(scaled.valid(&rig));
    assert!(
        scaled.matrices(&rig, frame.model)[chest]
            .to_scale_rotation_translation()
            .0
            .abs_diff_eq(scaled.scales[chest], 1e-5)
    );
}

#[test]
fn poser_shape_changes_rebase_pose_and_undo_onto_the_new_rest() {
    let (world, mut editor) = fixture();
    let rig = world.avatar_lib.rig.clone();
    let head = rig.names["mHead"];
    let chest = rig.names["CHEST"];
    let hip = rig.pelvis;
    let initial_rest = Arc::new(crate::scene::anim::SkeletonBase {
        local_pos: rig.local_pos.clone(),
        scale: rig.scale.clone(),
    });
    editor.poser.sessions.get_mut(&world.agent_id).unwrap().rebase(initial_rest.clone());
    let frame = Frame::new(&world).unwrap();
    editor.select(head, &rig, &frame);
    let head_position = editor.poser.sessions[&world.agent_id].pose.positions[head];
    editor.poser_transform(&rig, &frame, head_position, Quat::from_rotation_z(0.4), true);
    let session = editor.poser.sessions.get_mut(&world.agent_id).unwrap();
    session.checkpoint();
    let posed_head = session.pose.rotations[head];
    let old_hip = session.pose.positions[hip];
    let old_hip_world = session.pose.matrices(&rig, frame.model)[hip].w_axis.z;
    let mut changed_rest = (*initial_rest).clone();
    changed_rest.scale[chest] *= 1.3;
    changed_rest.local_pos[hip].z += 0.12;
    session.rebase(Arc::new(changed_rest));

    let session = &editor.poser.sessions[&world.agent_id];
    assert_eq!(session.pose.rotations[head], posed_head);
    assert!((session.pose.scales[chest] - rig.scale[chest] * 1.3).length() < 1e-5);
    assert!((session.pose.positions[hip] - (old_hip + Vec3::new(0.0, 0.0, 0.12))).length() < 1e-5);
    assert!(session.edited(head));
    assert!(!session.edited(chest));
    let matrices = session.pose.matrices(&rig, frame.model);
    assert!((matrices[hip].w_axis.z - old_hip_world - 0.12).abs() < 1e-4);

    let session = editor.poser.sessions.get_mut(&world.agent_id).unwrap();
    session.history(false);
    assert!((session.pose.scales[chest] - rig.scale[chest] * 1.3).length() < 1e-5);
    assert!((session.pose.positions[hip] - (rig.local_pos[hip] + Vec3::new(0.0, 0.0, 0.12))).length() < 1e-5);
    session.history(true);
    assert_eq!(session.pose.rotations[head], posed_head);
    assert!((session.pose.scales[chest] - rig.scale[chest] * 1.3).length() < 1e-5);
    assert!((session.pose.positions[hip] - (old_hip + Vec3::new(0.0, 0.0, 0.12))).length() < 1e-5);

    // A redo entry follows the rest too: undo, return to the first shape, redo.
    session.history(false);
    session.rebase(initial_rest);
    session.history(true);
    assert_eq!(session.pose.rotations[head], posed_head);
    assert!((session.pose.scales[chest] - rig.scale[chest]).length() < 1e-5);
    assert!((session.pose.positions[hip] - old_hip).length() < 1e-5);
}

#[test]
fn poser_rebase_from_a_flat_rest_axis_takes_the_new_rest_scale() {
    // Shape sliders can drive a joint's rest scale to zero on one axis
    // (#1249); the pose's ratio to it must not blow the joint up.
    let (world, mut editor) = fixture();
    let rig = world.avatar_lib.rig.clone();
    let chest = rig.names["CHEST"];
    let rest = crate::scene::anim::SkeletonBase {
        local_pos: rig.local_pos.clone(),
        scale: rig.scale.clone(),
    };
    let mut flat = rest.clone();
    flat.scale[chest].x = 0.0;
    let session = editor.poser.sessions.get_mut(&world.agent_id).unwrap();
    session.rebase(Arc::new(flat));
    session.rebase(Arc::new(rest));
    assert!(session.pose.scales[chest].is_finite());
    assert!((session.pose.scales[chest] - rig.scale[chest]).length() < 1e-5);
}

#[test]
fn poser_a_rest_axis_still_flat_after_another_shape_change_keeps_the_pose_valid() {
    // Pose, a slider flattens the chest's X (#1249), then another slider
    // changes the rest while that axis stays flat: the pose and its undo
    // steps must stay usable, not be dropped for a zero scale.
    let (world, mut editor) = fixture();
    let rig = world.avatar_lib.rig.clone();
    let chest = rig.names["CHEST"];
    let neck = rig.names["NECK"];
    let rest = crate::scene::anim::SkeletonBase {
        local_pos: rig.local_pos.clone(),
        scale: rig.scale.clone(),
    };
    let mut flat = rest.clone();
    flat.scale[chest].x = 0.0;
    let mut flat_taller = flat.clone();
    flat_taller.scale[neck] *= 1.2;
    let session = editor.poser.sessions.get_mut(&world.agent_id).unwrap();
    session.rebase(Arc::new(flat));
    session.rebase(Arc::new(flat_taller));
    let scale = session.pose.scales[chest];
    assert!(super::data::scale_valid(scale), "chest scale {scale} is out of the poser's bounds");
    assert!(session.pose.scales.iter().all(|s| super::data::scale_valid(*s)));
}
fn assert_attached(rig: &Rig, pose: &SubjectPose, reference: &SubjectPose, model: Mat4) {
    let matrices = pose.matrices(rig, model);
    for (bone, parent) in rig.parent.iter().enumerate() {
        if let Some(parent) = parent {
            assert_eq!(
                pose.positions[bone], reference.positions[bone],
                "{} offset changed",
                rig.canonical_names[bone]
            );
            let offset = matrices[*parent].inverse().transform_point3(matrices[bone].w_axis.truncate());
            assert!(
                offset.abs_diff_eq(reference.positions[bone], 0.0001),
                "{} detached",
                rig.canonical_names[bone]
            );
        }
    }
}
#[test]
fn poser_moving_wrists_fingers_and_ankles_preserves_the_complete_shaped_hierarchy() {
    let (world, mut editor) = fixture();
    let rig = &world.avatar_lib.rig;
    let parents = rig.parent.clone();
    let base = editor.poser.sessions[&world.agent_id].base.clone();
    let frame = editor.editor_frame(&world).unwrap();
    editor.symmetry = true;
    for name in ["mWristLeft", "mHandIndex3Left", "mAnkleRight"] {
        let bone = rig.names[name];
        editor.select(bone, rig, &frame);
        editor.position = frame.model.inverse().transform_point3(frame.joints[bone].w_axis.truncate()) + Vec3::new(0.1, -0.15, -0.2);
        editor.commit_manipulation(rig, &frame, false);
        assert_attached(rig, &editor.poser.sessions[&world.agent_id].pose, &base, frame.model);
    }
    let wrist = rig.names["mWristLeft"];
    editor.select(wrist, rig, &frame);
    editor.position = Vec3::splat(20.0);
    editor.commit_manipulation(rig, &frame, false);
    let pose = &editor.poser.sessions[&world.agent_id].pose;
    assert_attached(rig, pose, &base, frame.model);
    assert!(pose.matrices(rig, frame.model)[wrist].w_axis.truncate().distance(editor.position) > 10.0);
    assert_eq!(rig.parent, parents);
    assert!(editor.request().goals.is_empty());
    editor.select(rig.pelvis, rig, &frame);
    editor.position += Vec3::new(0.2, 0.0, 0.0);
    editor.commit_manipulation(rig, &frame, false);
    assert_attached(rig, &editor.poser.sessions[&world.agent_id].pose, &base, frame.model);
}

#[test]
fn poser_shoulder_chains_stop_before_the_spine_and_joint_only_moves_no_other_joint() {
    let (world, mut editor) = fixture();
    let rig = &world.avatar_lib.rig;
    let base = editor.poser.sessions[&world.agent_id].base.clone();
    let mut chain_pose = (*base).clone();
    for name in ["mShoulderLeft", "mShoulderRight"] {
        let shoulder = rig.names[name];
        let collar = rig.parent[shoulder].unwrap();
        let before = chain_pose.clone();
        let world_pose = chain_pose.matrices(rig, Mat4::IDENTITY);
        let target = world_pose[shoulder].w_axis.truncate() + Vec3::new(0.05, 0.03, -0.02);
        assert!(chain_pose.move_joint(rig, shoulder, target, false));
        for ancestor in ["mChest", "mTorso", "mSpine1", "mSpine2", "mSpine3", "mSpine4"] {
            if let Some(&bone) = rig.names.get(ancestor) {
                assert_eq!(chain_pose.rotations[bone], before.rotations[bone], "{ancestor} rotated for {name}");
            }
        }
        assert_ne!(
            chain_pose.rotations[collar], before.rotations[collar],
            "the collar should bend for {name}"
        );
    }

    let shoulder = rig.names["mShoulderLeft"];
    let before = (*base).clone();
    let matrices = before.matrices(rig, Mat4::IDENTITY);
    let target = matrices[shoulder].w_axis.truncate() + Vec3::new(0.08, -0.04, 0.02);
    let mut direct = before.clone();
    assert!(direct.move_joint(rig, shoulder, target, true));
    assert_eq!(direct.rotations, before.rotations);
    for bone in 0..rig.len() {
        if bone != shoulder {
            assert_eq!(
                direct.positions[bone], before.positions[bone],
                "{} position changed",
                rig.canonical_names[bone]
            );
        }
    }
    assert_ne!(direct.positions[shoulder], before.positions[shoulder]);

    editor.symmetry = true;
    editor.poser.move_joint_only = true;
    let frame = editor.editor_frame(&world).unwrap();
    editor.select(shoulder, rig, &frame);
    editor.position = frame.model.inverse().transform_point3(frame.joints[shoulder].w_axis.truncate()) + Vec3::new(0.1, 0.0, 0.0);
    assert!(editor.commit_poser_manipulation(rig, &frame, false));
    let pose = &editor.poser.sessions[&world.agent_id].pose;
    let right = rig.names["mShoulderRight"];
    assert_ne!(pose.positions[shoulder], base.positions[shoulder]);
    assert_ne!(pose.positions[right], base.positions[right], "mirror mode moves the opposite joint");
    assert_eq!(pose.rotations, base.rotations);
}

/// Both shoulders selected, the switch on: Mirror must not replace the
/// follower's own move with the reflection of the leader.
#[test]
fn poser_joint_only_does_not_mirror_over_a_selected_follower() {
    let run = |symmetry: bool| {
        let (world, mut editor) = fixture();
        let rig = &world.avatar_lib.rig;
        let frame = editor.editor_frame(&world).unwrap();
        let left = rig.names["mShoulderLeft"];
        let right = rig.names["mShoulderRight"];
        editor.symmetry = symmetry;
        editor.poser.move_joint_only = true;
        editor.select(left, rig, &frame);
        editor.click_pose_bone(right, rig, &frame, true);
        assert_eq!(editor.followers(), vec![right]);
        let base = editor.poser.sessions[&world.agent_id].base.clone();
        // A Y component: the mirror reflection flips Y, so it cannot match
        // the follower's own offset.
        editor.position = frame.model.inverse().transform_point3(frame.joints[left].w_axis.truncate()) + Vec3::new(0.05, 0.04, -0.02);
        assert!(editor.commit_poser_manipulation(rig, &frame, false));
        let pose = &editor.poser.sessions[&world.agent_id].pose;
        assert_eq!(pose.rotations[rig.parent[left].unwrap()], base.rotations[rig.parent[left].unwrap()]);
        assert_eq!(
            pose.rotations[rig.parent[right].unwrap()],
            base.rotations[rig.parent[right].unwrap()]
        );
        (
            pose.positions[left] - base.positions[left],
            pose.positions[right] - base.positions[right],
        )
    };
    let (off_left, off_right) = run(false);
    let (on_left, on_right) = run(true);
    let reflected = crate::ik_edit::rig_controls::reflect(on_left);
    assert!(on_left.distance(off_left) < 1e-4, "leader {on_left} vs {off_left}");
    assert!(
        on_right.distance(off_right) < 1e-4,
        "follower was replaced: {on_right} vs {off_right}"
    );
    assert!(
        on_right.distance(reflected) > 1e-3,
        "mirror wrote the reflection {reflected} over the follower {on_right}"
    );
}

/// A joint whose parent is a spine joint moves directly even with the switch
/// off: Mirror must still reflect its move onto the opposite joint.
#[test]
fn poser_mirror_reflects_a_joint_that_moves_directly_with_the_switch_off() {
    let (world, mut editor) = fixture();
    let rig = &world.avatar_lib.rig;
    let frame = editor.editor_frame(&world).unwrap();
    let base = editor.poser.sessions[&world.agent_id].base.clone();
    let (left, right) = (rig.names["mCollarLeft"], rig.names["mCollarRight"]);
    editor.symmetry = true;
    editor.poser.move_joint_only = false;
    editor.select(left, rig, &frame);
    editor.position = frame.model.inverse().transform_point3(frame.joints[left].w_axis.truncate()) + Vec3::new(0.02, 0.03, 0.04);
    assert!(editor.commit_poser_manipulation(rig, &frame, false));
    let pose = &editor.poser.sessions[&world.agent_id].pose;
    let moved = pose.positions[left] - base.positions[left];
    assert!(moved.length() > 1e-3, "the collar should move directly");
    let mirrored = pose.positions[right] - base.positions[right];
    let expected = crate::ik_edit::rig_controls::reflect(moved);
    assert!(mirrored.distance(expected) < 1e-5, "{mirrored} instead of {expected}");
    assert_eq!(pose.rotations, base.rotations, "a direct move turns no joint");
}

/// Shoulder and elbow selected together, the switch on: every joint the drag
/// moved is reflected (whichever leads), and a selected opposite joint keeps
/// its own move.
#[test]
fn poser_mirror_reflects_every_follower_moved_with_the_switch_on() {
    let run = |symmetry: bool, lead: &str, others: &[&str]| {
        let (world, mut editor) = fixture();
        let rig = &world.avatar_lib.rig;
        let frame = editor.editor_frame(&world).unwrap();
        let lead = rig.names[lead];
        editor.symmetry = symmetry;
        editor.poser.move_joint_only = true;
        editor.select(lead, rig, &frame);
        for name in others {
            editor.click_pose_bone(rig.names[*name], rig, &frame, true);
        }
        let base = editor.poser.sessions[&world.agent_id].base.clone();
        editor.position = frame.model.inverse().transform_point3(frame.joints[lead].w_axis.truncate()) + Vec3::new(0.05, 0.04, -0.02);
        assert!(editor.commit_poser_manipulation(rig, &frame, false));
        let pose = editor.poser.sessions[&world.agent_id].pose.clone();
        let delta = |name: &str| pose.positions[rig.names[name]] - base.positions[rig.names[name]];
        ["mShoulderLeft", "mElbowLeft", "mShoulderRight", "mElbowRight"].map(delta)
    };
    let reflect = crate::ik_edit::rig_controls::reflect;
    for (lead, others) in [("mShoulderLeft", ["mElbowLeft"]), ("mElbowLeft", ["mShoulderLeft"])] {
        let [shoulder, elbow, shoulder_r, elbow_r] = run(true, lead, &others);
        assert!(shoulder.length() > 1e-3 || elbow.length() > 1e-3, "{lead} should move");
        assert!(
            shoulder_r.distance(reflect(shoulder)) < 1e-5,
            "{lead}: right shoulder {shoulder_r} vs {}",
            reflect(shoulder)
        );
        assert!(
            elbow_r.distance(reflect(elbow)) < 1e-5,
            "{lead}: right elbow {elbow_r} vs {}",
            reflect(elbow)
        );
    }
    // the right elbow selected too: it keeps its own move, not the reflection
    let others = ["mShoulderLeft", "mElbowRight"];
    let [_, off_elbow, _, off_elbow_r] = run(false, "mElbowLeft", &others);
    let [_, on_elbow, shoulder, on_elbow_r] = run(true, "mElbowLeft", &others);
    assert!(on_elbow.distance(off_elbow) < 1e-5);
    assert!(on_elbow_r.distance(off_elbow_r) < 1e-5, "{on_elbow_r} vs {off_elbow_r}");
    assert!(
        on_elbow_r.distance(reflect(on_elbow)) > 1e-3,
        "mirror wrote over the selected right elbow"
    );
    // its unselected parent still mirrors the left shoulder
    assert!(shoulder.length() > 1e-3);
}

/// A direct position move keeps the joint's stored rotation bit for bit, so
/// the rotation mirror does not take it for a turn.
#[test]
fn a_direct_position_move_keeps_the_stored_rotation() {
    let (world, editor) = fixture();
    let rig = &world.avatar_lib.rig;
    let mut pose = (*editor.poser.sessions[&world.agent_id].base).clone();
    let (chest, collar) = (rig.names["mChest"], rig.names["mCollarLeft"]);
    pose.rotations[chest] = (pose.rotations[chest] * Quat::from_euler(EulerRot::ZYX, 0.31, -0.23, 0.17)).normalize();
    pose.rotations[collar] = (pose.rotations[collar] * Quat::from_euler(EulerRot::ZYX, -0.41, 0.27, 0.13)).normalize();
    let placed = pose.matrices(rig, Mat4::IDENTITY);
    for only in [false, true] {
        let mut moved = pose.clone();
        assert!(moved.move_joint(rig, collar, placed[collar].w_axis.truncate() + Vec3::new(0.03, -0.02, 0.05), only));
        assert_ne!(moved.positions[collar], pose.positions[collar]);
        assert_eq!(moved.rotations, pose.rotations, "only = {only}");
    }
}

#[test]
fn a_head_position_drag_bends_the_neck_and_the_neck_itself_moves_directly() {
    let (world, editor) = fixture();
    let rig = &world.avatar_lib.rig;
    let base = editor.poser.sessions[&world.agent_id].base.clone();
    let head = rig.names["mHead"];
    let neck = rig.names["mNeck"];
    let chest = rig.names["mChest"];
    let mut pose = (*base).clone();
    let before = pose.clone();
    let placed = pose.matrices(rig, Mat4::IDENTITY);
    assert!(pose.move_joint(rig, head, placed[head].w_axis.truncate() + Vec3::new(0.04, 0.02, 0.03), false));
    assert_ne!(pose.rotations[neck], before.rotations[neck], "a head drag should bend the neck");
    assert_eq!(
        pose.rotations[chest], before.rotations[chest],
        "a head drag should stop at the neck"
    );
    let mut pose = before.clone();
    assert!(pose.move_joint(rig, neck, placed[neck].w_axis.truncate() + Vec3::new(0.03, -0.02, 0.02), false));
    assert_ne!(pose.positions[neck], before.positions[neck], "the neck itself moves directly");
    assert_eq!(pose.rotations[neck], before.rotations[neck]);
    assert_eq!(pose.rotations[chest], before.rotations[chest]);
}

#[test]
fn poser_joint_only_setting_defaults_off_and_persists() {
    let default = Config::default();
    assert!(!default.move_joint_only);
    let mut enabled = default;
    enabled.move_joint_only = true;
    let encoded = serde_json::to_vec(&enabled).unwrap();
    let decoded: Config = serde_json::from_slice(&encoded).unwrap();
    assert!(decoded.move_joint_only);
    let old: Config = serde_json::from_str("{}").unwrap();
    assert!(!old.move_joint_only, "older saved preferences default the new option off");
}

#[test]
fn poser_rotating_the_pelvis_moves_the_body_as_one_attached_hierarchy() {
    let (world, mut editor) = fixture();
    let rig = &world.avatar_lib.rig;
    let base = editor.poser.sessions[&world.agent_id].base.clone();
    let frame = editor.editor_frame(&world).unwrap();
    let pelvis = rig.pelvis;
    let torso = rig.names["mTorso"];
    let before = editor.poser.sessions[&world.agent_id].pose.matrices(rig, frame.model);
    let rotation = Quat::from_rotation_x(0.45);

    editor.select(pelvis, rig, &frame);
    editor.set_rotation(rotation);
    editor.commit_manipulation(rig, &frame, true);

    let session = &editor.poser.sessions[&world.agent_id];
    let after = session.pose.matrices(rig, frame.model);
    assert!(session.pose.rotations[pelvis].dot(rotation).abs() > 0.99999);
    assert!(
        after[torso].w_axis.truncate().distance(before[torso].w_axis.truncate()) > 0.01,
        "the torso follows the root rotation"
    );
    assert_attached(rig, &session.pose, &base, frame.model);
}

#[test]
fn poser_selects_and_rotates_every_animation_joint_without_breaking_the_hierarchy() {
    let (mut world, mut editor) = fixture();
    let rig = world.avatar_lib.rig.clone();
    let base = editor.poser.sessions[&world.agent_id].base.clone();
    let animated: Vec<_> = rig
        .canonical_names
        .iter()
        .enumerate()
        .filter_map(|(bone, name)| name.starts_with('m').then_some(bone))
        .collect();
    assert!(animated.len() > 100, "the rig includes the full Bento skeleton");

    for bone in animated {
        let frame = editor.editor_frame(&world).unwrap();
        editor.select_pose_bone(bone, &rig, &frame);
        assert_eq!(editor.selected, Some(bone), "select {}", rig.canonical_names[bone]);
        let before = editor.poser.sessions[&world.agent_id].pose.rotations[bone];
        let world_rotation = (frame.model.inverse() * frame.joints[bone]).to_scale_rotation_translation().1;
        editor.set_rotation(Quat::from_rotation_z(0.02) * world_rotation);
        editor.poser.drag_checkpoint = false;
        assert!(
            editor.commit_poser_manipulation(&rig, &frame, true),
            "edit {}",
            rig.canonical_names[bone]
        );
        render(&mut world, &editor);

        let pose = &editor.poser.sessions[&world.agent_id].pose;
        assert!(pose.rotations[bone].is_finite(), "rotation of {}", rig.canonical_names[bone]);
        assert!(
            before.dot(pose.rotations[bone]).abs() < 0.999999,
            "rotation changed for {}",
            rig.canonical_names[bone]
        );
        assert!(pose.valid(&rig), "valid pose after {}", rig.canonical_names[bone]);
        assert_attached(&rig, pose, &base, frame.model);
    }

    assert!(editor.goals.is_empty());
}

#[test]
fn poser_world_pins_and_imported_translations_cannot_detach_children() {
    let (world, editor) = fixture();
    let rig = &world.avatar_lib.rig;
    let base = editor.poser.sessions[&world.agent_id].base.clone();
    let mut pose = (*base).clone();
    let wrist = rig.names["mWristLeft"];
    let before = pose.matrices(rig, Mat4::IDENTITY);
    let target = before[wrist].w_axis.truncate() + Vec3::new(0.1, -0.15, -0.2);
    assert!(pose.move_joint(rig, wrist, target, false));
    let pinned = pose.matrices(rig, Mat4::IDENTITY)[wrist];
    pose.locks.insert(wrist, pinned);
    for model in [Mat4::IDENTITY, Mat4::from_translation(Vec3::splat(10.0))] {
        assert_attached(rig, &pose, &base, model);
        let snapshot = pose.snapshot(rig, model).unwrap();
        assert_attached(rig, &snapshot, &base, Mat4::IDENTITY);
    }
    // a pose file of the old formats gives the wrist's whole position
    let position = pose.positions[wrist] + Vec3::new(0.0, 0.0, -0.5);
    let joint = document::Joint::new("mWristLeft".into(), pose.rotations[wrist], position, rig.scale[wrist], false, false);
    let document = document::Document::new("Old translated wrist".into(), 4, vec![joint], document::Channels::LegacyAbsolute);
    let mut destination = data::Session::new((*base).clone());
    assert!(document.apply(rig, &mut destination, document::LoadMode::All, Mat4::IDENTITY));
    assert_attached(rig, &destination.pose, &base, Mat4::IDENTITY);
}
/// `bone` moved with the Position controls, with "Move this joint only" when
/// `only`: the subject's session after the drag.
fn moved_joint(world: &World, name: &str, step: Vec3, only: bool) -> data::Session {
    let (_, mut editor) = fixture();
    let rig = &world.avatar_lib.rig;
    let frame = Frame::new(world).unwrap();
    editor.poser.move_joint_only = only;
    editor.select(rig.names[name], rig, &frame);
    editor.position += step;
    editor.commit_poser_manipulation(rig, &frame, false);
    editor.poser.sessions[&world.agent_id].clone()
}
/// Every joint of `loaded` stands and turns as in `saved`.
fn assert_loaded_as_saved(rig: &Rig, what: &str, saved: &SubjectPose, loaded: &SubjectPose) {
    for joint in 0..rig.len() {
        let name = &rig.canonical_names[joint];
        assert!(
            near(saved.rotations[joint], loaded.rotations[joint]),
            "{what}: the load turns {name}"
        );
        let (at, back) = (place(rig, saved, joint), place(rig, loaded, joint));
        assert!(at.abs_diff_eq(back, 1e-4), "{what}: {name} saved at {at}, loaded at {back}");
    }
}
#[test]
fn a_joint_moved_by_position_comes_back_from_a_saved_pose_as_it_was() {
    let (world, _) = fixture();
    let rig = &world.avatar_lib.rig;
    let body = ["mTorso", "mChest", "mNeck", "mCollarLeft", "mHipLeft", "mTail1"];
    let limbs = ["mShoulderLeft", "mElbowLeft", "mWristLeft", "mKneeLeft", "mAnkleLeft", "mHead"];
    let direct = body.map(|name| (name, false)).into_iter().chain(limbs.map(|name| (name, true)));
    // the wrist without the switch bends its arm, which saves no
    // translation: the control
    for (name, only) in direct.chain([("mWristLeft", false)]) {
        for step in [Vec3::X * 0.001, Vec3::X * 0.05, Vec3::Y * 0.05, Vec3::Z * 0.05] {
            let what = format!("{name} moved by {step}");
            let saved = moved_joint(&world, name, step, only);
            let bone = rig.names[name];
            assert_eq!(
                saved.pose.positions[bone] != saved.base.positions[bone],
                only || name != "mWristLeft",
                "{what}"
            );
            let document = document::Document::capture(rig, &saved, "Moved".into(), 4);
            let mut loaded = data::Session::new((*saved.base).clone());
            assert!(document.apply(rig, &mut loaded, document::LoadMode::All, Mat4::IDENTITY));
            assert_loaded_as_saved(rig, &what, &saved.pose, &loaded.pose);
        }
    }
}
/// A saved change needs no fitting to the body it is loaded on: on longer
/// bones it is the same move, a Firestorm file (version 4 and later) holds
/// the same change, and a wrist held in place ends where it was held.
#[test]
fn a_saved_move_of_a_limb_is_the_same_move_on_another_shape_from_firestorm_and_under_a_lock() {
    let (world, _) = fixture();
    let rig = &world.avatar_lib.rig;
    let (elbow, wrist) = (rig.names["mElbowLeft"], rig.names["mWristLeft"]);
    let step = Vec3::Z * 0.05;
    let mut saved = moved_joint(&world, "mElbowLeft", step, true);
    let load = |document: &document::Document, base: &SubjectPose| {
        let mut loaded = data::Session::new(base.clone());
        assert!(document.apply(rig, &mut loaded, document::LoadMode::All, Mat4::IDENTITY));
        loaded.pose
    };

    let mut taller = (*saved.base).clone();
    for bone in (0..rig.len()).filter(|b| rig.parent[*b].is_some()) {
        taller.positions[bone] *= 1.25;
    }
    let mut there = taller.clone();
    let target = place(rig, &taller, elbow) + step;
    assert!(there.move_joint(rig, elbow, target, true));
    let document = document::Document::capture(rig, &saved, "Moved".into(), 4);
    assert_loaded_as_saved(rig, "another shape", &there, &load(&document, &taller));

    let change = saved.pose.positions[elbow] - saved.base.positions[elbow];
    let joint = document::Joint::new("mElbowLeft".into(), rig.local_rot[elbow], change, Vec3::ZERO, false, false);
    let firestorm = document::Document::new("Moved".into(), 4, vec![joint], document::Channels::LegacyDelta);
    assert_loaded_as_saved(rig, "Firestorm", &saved.pose, &load(&firestorm, &saved.base));

    let held = saved.base.matrices(rig, Mat4::IDENTITY)[wrist];
    Arc::make_mut(&mut saved.pose).locks.insert(wrist, held);
    // Save writes the pose with its locks resolved
    let resolved = saved.pose.snapshot(rig, Mat4::IDENTITY).unwrap();
    saved.pose = Arc::new(resolved.clone());
    let document = document::Document::capture(rig, &saved, "Held".into(), 4);
    let loaded = load(&document, &saved.base);
    assert!(loaded.locks.contains_key(&wrist));
    assert_loaded_as_saved(rig, "a held wrist", &resolved, &loaded);
}
/// A joint moved by hand stays as it is when something without its position
/// is loaded, and a position the file gives whole (an animation's, a pose
/// file's of the old formats) never becomes the joint's own offset: here a
/// neck at zero, which would put the neck in the chest.
#[test]
fn a_load_keeps_a_joint_moved_by_hand_and_the_shape_of_a_joint_with_a_whole_position() {
    let (world, mut editor) = fixture();
    let rig = &world.avatar_lib.rig;
    let (torso, neck) = (rig.names["mTorso"], rig.names["mNeck"]);
    let frame = Frame::new(&world).unwrap();
    editor.select(torso, rig, &frame);
    editor.position += Vec3::X * 0.01;
    editor.commit_poser_manipulation(rig, &frame, false);
    editor.poser.move_joint_only = true;
    editor.select(rig.names["mElbowLeft"], rig, &frame);
    editor.position += Vec3::Z * 0.05;
    editor.commit_poser_manipulation(rig, &frame, false);
    let moved = editor.poser.sessions[&world.agent_id].clone();
    let untouched = document::Document::capture(rig, &data::Session::new((*moved.base).clone()), "Rest".into(), 4);
    for mode in [document::LoadMode::Rotations, document::LoadMode::Selective] {
        let mut loaded = moved.clone();
        assert!(untouched.apply(rig, &mut loaded, mode, Mat4::IDENTITY));
        assert_eq!(loaded.pose.positions, moved.pose.positions, "{mode:?}");
        assert!(
            moved.pose.rotations.iter().zip(&loaded.pose.rotations).all(|(a, b)| near(*a, *b)),
            "{mode:?} over a moved torso and elbow turns no joint"
        );
    }

    let old = document::Joint::new("mNeck".into(), rig.local_rot[neck], Vec3::ZERO, rig.scale[neck], false, false);
    let old = document::Document::new("Old".into(), 4, vec![old], document::Channels::LegacyAbsolute);
    let mut from_pose = moved.clone();
    assert!(old.apply(rig, &mut from_pose, document::LoadMode::All, Mat4::IDENTITY));

    let file = std::env::temp_dir().join(format!("aurora-poser-whole-{}.bvh", Uuid::new_v4()));
    let channels = "CHANNELS 6 Xposition Yposition Zposition Zrotation Xrotation Yrotation";
    std::fs::write(
        &file,
        format!(
            "HIERARCHY ROOT hip {{ OFFSET 0 0 0 {channels} JOINT mNeck {{ OFFSET 0 0 0 {channels} \
             End Site {{ OFFSET 0 1 0 }} }} }} MOTION Frames: 1 Frame Time: 0.1 0 0 0 0 0 0 0 0 0 0 0 0"
        ),
    )
    .unwrap();
    let (jobs, _) = Jobs::new();
    let _inline = crate::scene::jobs::execute_inline_on_this_thread();
    let ctx = egui::Context::default();
    editor.poser.storage.ready = true;
    editor.poser.storage.job = Some(storage::Job::Load(Some(file.clone()), document::LoadMode::All, world.agent_id));
    editor.tick_pose_storage(&jobs, &ctx, &world);
    editor.tick_pose_storage(&jobs, &ctx, &world);
    std::fs::remove_file(&file).unwrap();
    assert_eq!(editor.poser.storage.message, None, "the file is read");
    let from_bvh = &editor.poser.sessions[&world.agent_id];
    assert!(!Arc::ptr_eq(&from_bvh.pose, &moved.pose), "the file is loaded");

    for (what, loaded) in [("old pose file", &from_pose), ("BVH", from_bvh)] {
        assert_eq!(
            loaded.pose.positions[torso], moved.pose.positions[torso],
            "{what}: the torso stays moved"
        );
        assert_eq!(
            loaded.pose.positions[neck], moved.base.positions[neck],
            "{what}: the neck keeps its length"
        );
    }
}
#[test]
fn poser_documents_are_identity_free_and_load_modes_preserve_previously_edited_joints() {
    let (world, editor) = fixture();
    let rig = &world.avatar_lib.rig;
    let mut session = editor.poser.sessions[&world.agent_id].clone();
    let head = rig.names["mHead"];
    let hand = rig.names["mHandIndex1Right"];
    Arc::make_mut(&mut session.pose).rotations[head] = Quat::from_rotation_z(0.5);
    Arc::make_mut(&mut session.pose).positions[hand] += Vec3::new(0.01, 0.0, 0.0);
    Arc::make_mut(&mut session.pose).scales[hand] *= 1.2;
    let document = document::Document::capture(rig, &session, "Portrait".into(), 4);
    let bytes = serde_json::to_vec(&document).unwrap();
    let text = String::from_utf8(bytes.clone()).unwrap();
    assert!(!text.contains(&world.agent_id.to_string()));
    assert!(document.valid(rig));
    let decoded: document::Document = serde_json::from_slice(&bytes).unwrap();
    let mut destination = data::Session::new((*session.base).clone());
    Arc::make_mut(&mut destination.pose).rotations[head] = Quat::from_rotation_x(0.7);
    assert!(decoded.apply(rig, &mut destination, document::LoadMode::Selective, Mat4::IDENTITY));
    assert!(destination.pose.rotations[head].dot(Quat::from_rotation_x(0.7)).abs() > 0.99999);
    assert!(destination.pose.scales[hand].abs_diff_eq(session.pose.scales[hand], 1e-5));
    let mut rotations = data::Session::new((*session.base).clone());
    assert!(decoded.apply(rig, &mut rotations, document::LoadMode::Rotations, Mat4::IDENTITY));
    assert_eq!(rotations.pose.positions[hand], session.base.positions[hand]);
    assert_eq!(rotations.pose.scales[hand], session.base.scales[hand]);
    let mut bad = decoded;
    bad.joints[0].name = "unknown".into();
    assert!(!bad.valid(rig));
}
#[test]
fn poser_mirror_undo_hand_presets_reset_and_native_export_use_real_bento_channels() {
    let (mut world, mut editor) = fixture();
    let rig = world.avatar_lib.rig.clone();
    let frame = Frame::new(&world).unwrap();
    let left = rig.names["mElbowLeft"];
    let right = rig.names["mElbowRight"];
    editor.select(left, &rig, &frame);
    let base = editor.poser.sessions[&world.agent_id].pose.clone();
    editor.poser_transform(&rig, &frame, base.positions[left], Quat::from_rotation_z(0.6), true);
    render(&mut world, &editor);
    editor.pose_operation(&rig, &Frame::new(&world).unwrap(), controls::Operation::Mirror);
    let session = editor.poser.sessions.get_mut(&world.agent_id).unwrap();
    assert!(session.edited(right));
    session.history(false);
    assert!(!session.edited(right));
    session.history(true);
    assert!(session.edited(right));
    editor.poser.preset = 1;
    editor.hand_preset(&rig, Some(true));
    let session = &editor.poser.sessions[&world.agent_id];
    assert!(session.edited(rig.names["mHandIndex1Left"]));
    let native = storage::native(&rig, &session.authored(&rig, frame.model).unwrap(), "Pose".into(), 4).unwrap();
    assert!(native.animation.looping);
    assert_eq!(native.animation.base_priority, 4);
    assert!(native.animation.joints.iter().any(|j| j.joint_name == "mHandIndex1Left"));
    editor.pose_operation(&rig, &frame, controls::Operation::ResetAll);
    assert!((0..rig.len()).all(|b| !editor.poser.sessions[&world.agent_id].edited(b)));
}
#[test]
fn poser_native_export_only_keys_the_channels_the_user_changed() {
    let (world, mut editor, left, _, _) = captured_animation();
    let rig = &world.avatar_lib.rig;
    let session = editor.poser.sessions.get_mut(&world.agent_id).unwrap();
    let pose = Arc::make_mut(&mut session.pose);
    pose.rotations[left] *= Quat::from_rotation_y(0.07);
    pose.positions[rig.pelvis].z += 0.125;
    let lip = rig.names["mFaceLipCornerLeft"];
    pose.positions[lip].y += 0.002;
    let authored = session.authored(rig, Mat4::IDENTITY).unwrap();
    let upload = storage::native(rig, &authored, "Pose".into(), 4).unwrap();
    let tracks = &upload.animation.joints;
    assert_eq!(tracks.len(), 3, "untouched joints are available to attachments");
    let elbow = tracks.iter().find(|j| j.joint_name == "mElbowLeft").unwrap();
    assert!(near(elbow.rot_keys[0].rotation, authored.rotations[left]));
    assert!(elbow.pos_keys.is_empty());
    for (name, expected) in [("mPelvis", Vec3::Z * 0.125), ("mFaceLipCornerLeft", authored.positions[lip])] {
        let joint = tracks.iter().find(|j| j.joint_name == name).unwrap();
        assert!(joint.rot_keys.is_empty());
        assert!(joint.pos_keys[0].position.abs_diff_eq(expected, 0.0002));
    }
}
#[test]
fn poser_bvh_export_round_trips_axis_order_and_pelvis_unlock_through_the_real_importer() {
    let (world, editor) = fixture();
    let rig = &world.avatar_lib.rig;
    let mut pose = (*editor.poser.sessions[&world.agent_id].pose).clone();
    let head = rig.names["mHead"];
    pose.rotations[head] = Quat::from_euler(EulerRot::ZYX, 0.3, -0.2, 0.4);
    pose.positions[rig.pelvis] += Vec3::new(0.1, 0.2, 0.3);
    pose.rotations[rig.pelvis] = Quat::from_rotation_z(0.2);
    let bvh = bvh::encode(rig, &pose, true).unwrap();
    let imported = aurora_assets::import_animation::parse_bvh(bvh.as_bytes(), world.avatar_lib.skeleton.as_ref().unwrap()).unwrap();
    let head_track = imported.animation.joints.iter().find(|j| j.joint_name == "mHead").unwrap();
    assert!(head_track.rot_keys[0].rotation.dot(pose.rotations[head]).abs() > 0.99999);
    let pelvis = imported.animation.joints.iter().find(|j| j.joint_name == "mPelvis").unwrap();
    assert!(pelvis.pos_keys[0].position.abs_diff_eq(Vec3::new(0.1, 0.2, 0.3), 1e-5));
    let locked = bvh::encode(rig, &pose, false).unwrap();
    let imported = aurora_assets::import_animation::parse_bvh(locked.as_bytes(), world.avatar_lib.skeleton.as_ref().unwrap()).unwrap();
    assert!(
        imported
            .animation
            .joints
            .iter()
            .find(|j| j.joint_name == "mPelvis")
            .is_none_or(|j| j.pos_keys.is_empty())
    );
}
#[test]
fn poser_closing_and_ik_switch_release_every_subject_unless_keep_pose_is_explicit() {
    let (world, mut editor) = fixture();
    assert!(!editor.pose_layers(&world).is_empty());
    editor.close_poser();
    assert!(editor.pose_layers(&world).is_empty());
    editor.open_poser();
    editor.pose_layers(&world);
    editor.poser.stop_on_close = false;
    editor.close_poser();
    assert!(!editor.pose_layers(&world).is_empty());
    editor.open_ik();
    assert!(!editor.poser.active);
    assert!(editor.pose_layers(&world).is_empty());
}
/// The demo animesh without DemoSim's "you own this" update flag, so only
/// its OwnerID decides whose it is.
fn animesh_not_flagged_ours() -> Vec<aurora_net::objects::ObjectUpdate> {
    demo::animesh_objects(demo::ANIMESH_MESH)
        .into_iter()
        .map(|mut o| {
            o.update_flags &= !crate::ui::context::flags::OBJECT_YOU_OWNER;
            o
        })
        .collect()
}
#[test]
fn an_animesh_whose_owner_id_is_not_sent_is_ours_by_its_update_flags() {
    // the simulator sends OwnerID only with ObjectProperties: a rezzed
    // animesh not selected yet is known as ours by OBJECT_YOU_OWNER alone
    let (mut world, _) = fixture();
    world.apply(NetEvent::ObjectUpdates {
        handle: 1,
        objects: demo::animesh_objects(demo::ANIMESH_MESH),
    });
    let (index, id) = world
        .objects
        .iter()
        .find(|(_, o)| o.key.local_id == 9200)
        .map(|(i, o)| (i, o.full_id))
        .unwrap();
    assert!(world.objects.get(index).unwrap().owner_id.is_nil());
    assert_eq!(subjects::eligibility_reason(&world, id), None);
    world.objects.get_mut(index).unwrap().update_flags &= !crate::ui::context::flags::OBJECT_YOU_OWNER;
    assert_eq!(subjects::eligibility_reason(&world, id), Some("not-owned"));
    world.objects.get_mut(index).unwrap().owner_id = Uuid::from_u128(77);
    world.objects.get_mut(index).unwrap().update_flags |= crate::ui::context::flags::OBJECT_YOU_OWNER;
    assert_eq!(
        subjects::eligibility_reason(&world, id),
        Some("not-owned"),
        "a known other owner wins"
    );
}
#[test]
fn poser_subjects_require_ownership_or_consent_and_losing_ownership_drops_only_that_layer() {
    let (mut world, mut editor) = fixture();
    world.apply(NetEvent::ObjectUpdates {
        handle: 1,
        objects: animesh_not_flagged_ours(),
    });
    let (index, id) = world
        .objects
        .iter()
        .find(|(_, o)| o.key.local_id == 9200)
        .map(|(i, o)| (i, o.full_id))
        .unwrap();
    assert!(!subjects::allowed(&world, id));
    world.objects.get_mut(index).unwrap().owner_id = world.agent_id;
    assert!(
        !world.avatar_poses.contains_key(&id) && subjects::allowed(&world, id),
        "a still owned animesh, never posed by an animation yet, is offered"
    );
    world.avatar_poses.insert(id, world.avatar_poses[&world.agent_id].clone());
    assert!(subjects::allowed(&world, id));
    editor.pick_subject(&world, id);
    assert_eq!(editor.pose_layers(&world).len(), 2);
    let head = world.avatar_lib.rig.names["mHead"];
    Arc::make_mut(&mut editor.poser.sessions.get_mut(&id).unwrap().pose).rotations[head] = Quat::from_rotation_z(0.7);
    assert!(!editor.poser.sessions[&world.agent_id].edited(head));
    let stranger = world
        .objects
        .iter()
        .find(|(_, o)| o.is_avatar() && o.full_id != world.agent_id)
        .unwrap()
        .1
        .full_id;
    editor.pick_subject(&world, stranger);
    assert_eq!(editor.poser.subject, id);
    world.objects.get_mut(index).unwrap().owner_id = Uuid::nil();
    let layers = editor.pose_layers(&world);
    assert_eq!(layers.len(), 1);
    assert!(layers.contains_key(&world.agent_id));
    assert_eq!(editor.poser.subject, world.agent_id);
}
#[test]
fn poser_animesh_menu_has_a_name_instead_of_a_local_id_when_properties_are_missing() {
    use crate::ui::widgets::elide_tests::{Frames, painted};
    let (mut world, mut editor) = fixture();
    world.apply(NetEvent::ObjectUpdates {
        handle: 1,
        objects: animesh_not_flagged_ours(),
    });
    let (index, id) = world
        .objects
        .iter()
        .find(|(_, o)| o.key.local_id == 9200)
        .map(|(i, o)| (i, o.full_id))
        .unwrap();
    world.objects.get_mut(index).unwrap().owner_id = world.agent_id;
    world.avatar_poses.insert(id, world.avatar_poses[&world.agent_id].clone());
    let mut frames = Frames::new();
    let p = crate::theme::Theme::default().palette();
    crate::ui::widgets::place_floater(&frames.ctx, "poser", egui::pos2(30.0, 30.0), egui::vec2(880.0, 760.0));
    let frame = editor.editor_frame(&world).unwrap();
    let mut draw = |ui: &mut egui::Ui| editor.poser_ui(ui.ctx(), &p, &world, &frame);
    for _ in 0..3 {
        frames.run(Vec::new(), &mut draw);
    }
    frames
        .ctx
        .data_mut(|d| d.insert_temp(egui::Id::unique("poser-subjects-open"), true));
    let mut texts = Vec::new();
    for _ in 0..3 {
        texts = frames.run(Vec::new(), &mut draw);
    }
    assert!(painted(&texts, aurora_i18n::tr!("poser-animesh")).rect.is_positive());
}
/// An owned demo animesh (local id 9200) and its index and id; posed
/// like you when `posed`, else as one whose rigged mesh is still loading.
fn owned_animesh(world: &mut World, posed: bool) -> (usize, Uuid) {
    world.apply(NetEvent::ObjectUpdates {
        handle: 1,
        objects: animesh_not_flagged_ours(),
    });
    let (index, id) = world
        .objects
        .iter()
        .find(|(_, o)| o.key.local_id == 9200)
        .map(|(i, o)| (i, o.full_id))
        .unwrap();
    world.objects.get_mut(index).unwrap().owner_id = world.agent_id;
    if posed {
        world.avatar_poses.insert(id, world.avatar_poses[&world.agent_id].clone());
    }
    (index, id)
}
/// Draws the poser window with its subject menu open, and the texts painted.
fn draw_subject_menu(editor: &mut Editor, world: &World) -> Vec<crate::ui::widgets::elide_tests::Text> {
    use crate::ui::widgets::elide_tests::Frames;
    let mut frames = Frames::new();
    let p = crate::theme::Theme::default().palette();
    crate::ui::widgets::place_floater(&frames.ctx, "poser", egui::pos2(30.0, 30.0), egui::vec2(880.0, 760.0));
    let frame = editor.editor_frame(world).unwrap();
    let mut draw = |ui: &mut egui::Ui| editor.poser_ui(ui.ctx(), &p, world, &frame);
    for _ in 0..3 {
        frames.run(Vec::new(), &mut draw);
    }
    frames
        .ctx
        .data_mut(|d| d.insert_temp(egui::Id::unique("poser-subjects-open"), true));
    let mut texts = Vec::new();
    for _ in 0..3 {
        texts = frames.run(Vec::new(), &mut draw);
    }
    texts
}
#[test]
fn an_owned_animesh_with_no_pose_yet_is_neither_offered_nor_picked() {
    // its rigged mesh still loading: no skeleton pose, so no frame, and
    // the poser window would vanish on it
    let (mut world, mut editor) = fixture();
    let (_, id) = owned_animesh(&mut world, false);
    assert!(
        subjects::allowed(&world, id),
        "it stays allowed: a session is not dropped while its mesh reloads"
    );
    let texts = draw_subject_menu(&mut editor, &world);
    assert!(
        !texts.iter().any(|t| t.source == aurora_i18n::tr!("poser-animesh")),
        "not in the subject menu yet"
    );
    assert!(editor.take_poser_requests().is_empty(), "nor its name asked for");
    editor.pick_subject(&world, id);
    assert_eq!(editor.poser.subject, world.agent_id, "a pick without a frame is refused");
    assert!(editor.editor_frame(&world).is_some(), "the poser keeps a frame to draw");
    world.avatar_poses.insert(id, world.avatar_poses[&world.agent_id].clone());
    let texts = draw_subject_menu(&mut editor, &world);
    assert!(
        texts.iter().any(|t| t.source == aurora_i18n::tr!("poser-animesh")),
        "offered once posed"
    );
    editor.pick_subject(&world, id);
    assert_eq!(editor.poser.subject, id);
    assert!(editor.editor_frame(&world).is_some());
}
#[test]
fn the_subject_name_cache_keeps_only_requested_names_of_objects_still_there() {
    let (mut world, mut editor) = fixture();
    let (index, id) = owned_animesh(&mut world, true);
    let props = |object_id: Uuid, name: &str| aurora_net::build::ObjectProps {
        object_id,
        name: name.to_owned(),
        ..Default::default()
    };
    // hover tips, area search, the build selection: not asked by the poser
    let other = Uuid::from_u128(0x5eed);
    editor.update_poser_subject_names(&[props(other, "A chair"), props(id, "Early name")]);
    assert!(editor.poser.subject_names.is_empty(), "names nobody asked for are not kept");
    draw_subject_menu(&mut editor, &world);
    assert_eq!(editor.take_poser_requests(), vec![Request::ObjectName(id)]);
    editor.update_poser_subject_names(&[props(other, "A chair"), props(id, "My Animesh Subject")]);
    assert_eq!(editor.poser.subject_names.len(), 1);
    assert_eq!(editor.poser.subject_names[&id], "My Animesh Subject");
    let local = world.objects.get(index).unwrap().key.local_id;
    world.apply(NetEvent::ObjectsKilled {
        handle: 1,
        local_ids: vec![local],
    });
    assert!(world.objects.index_of_uuid(&id).is_none());
    draw_subject_menu(&mut editor, &world);
    assert!(editor.poser.subject_names.is_empty(), "the name of an object gone is dropped");
}
#[test]
fn a_pick_in_the_world_asks_for_the_animesh_name_without_the_menu() {
    // Ctrl + click on a rezzed animesh: the compact window's head and the
    // tip name it without the subject menu ever being opened
    let (mut world, mut editor) = fixture();
    let (_, id) = owned_animesh(&mut world, true);
    editor.pick_subject(&world, id);
    assert_eq!(editor.poser.subject, id);
    assert_eq!(editor.take_poser_requests(), vec![Request::ObjectName(id)]);
    editor.pick_subject(&world, world.agent_id);
    editor.pick_subject(&world, id);
    assert!(editor.take_poser_requests().is_empty(), "asked once every 30 seconds");
    editor.update_poser_subject_names(&[aurora_net::build::ObjectProps {
        object_id: id,
        name: "Picked Animesh".to_owned(),
        ..Default::default()
    }]);
    assert_eq!(
        subjects::subject_short_name(&world, &editor.poser.subject_names, id),
        "Picked Animesh"
    );
    editor.pick_subject(&world, world.agent_id);
    editor.pick_subject(&world, id);
    assert!(editor.take_poser_requests().is_empty(), "a known name is not asked again");
}
#[test]
fn an_animesh_row_shows_its_distance() {
    // several animesh not named yet all read "Animesh": the distance tells
    // them apart, as on the nearby residents' rows
    let (mut world, mut editor) = fixture();
    let (index, _) = owned_animesh(&mut world, true);
    let at = |i: usize| Scene::object_transform(&world, i, Instant::now(), 0).unwrap().0;
    let own = world.objects.index_of_uuid(&world.agent_id).unwrap();
    let distance = at(index).distance(at(own));
    let away = aurora_i18n::tr!("poser-distance", distance = aurora_i18n::number(f64::from(distance), 1)).to_string();
    let texts = draw_subject_menu(&mut editor, &world);
    assert!(texts.iter().any(|t| t.source == away), "{away} on the animesh row");
}
#[test]
fn a_renamed_animesh_takes_its_new_name_from_any_incoming_properties() {
    let (mut world, mut editor) = fixture();
    let (_, id) = owned_animesh(&mut world, true);
    let props = |object_id: Uuid, name: &str| aurora_net::build::ObjectProps {
        object_id,
        name: name.to_owned(),
        ..Default::default()
    };
    editor.pick_subject(&world, id);
    assert_eq!(editor.take_poser_requests(), vec![Request::ObjectName(id)]);
    editor.update_poser_subject_names(&[props(id, "Old Name")]);
    // the build window's properties after a rename, not asked by the poser
    let other = Uuid::from_u128(0x5eed);
    editor.update_poser_subject_names(&[props(other, "A chair"), props(id, "New Name")]);
    assert_eq!(subjects::subject_name(&world, &editor.poser.subject_names, id), "New Name");
    assert!(!editor.poser.subject_names.contains_key(&other), "other objects are still not kept");
    editor.update_poser_subject_names(&[props(id, "  ")]);
    assert_eq!(editor.poser.subject_names[&id], "New Name", "an empty name changes nothing");
}
#[test]
fn a_group_owned_animesh_flagged_yours_stays_offered_once_its_owner_is_known() {
    let (mut world, mut editor) = fixture();
    world.apply(NetEvent::ObjectUpdates {
        handle: 1,
        objects: demo::animesh_objects(demo::ANIMESH_MESH),
    });
    let (index, id) = world
        .objects
        .iter()
        .find(|(_, o)| o.key.local_id == 9200)
        .map(|(i, o)| (i, o.full_id))
        .unwrap();
    world.avatar_poses.insert(id, world.avatar_poses[&world.agent_id].clone());
    let group = Uuid::from_u128(0x6409);
    world.groups.groups.push(aurora_net::GroupMembership {
        id: group,
        name: "Builders".to_owned(),
        insignia: Uuid::nil(),
        powers: 0,
        accept_notices: true,
        list_in_profile: true,
        contribution: 0,
    });
    assert_eq!(subjects::eligibility_reason(&world, id), None, "flagged yours, owner not sent yet");
    // the simulator then names its group as owner (deeded): the flag is
    // still trusted, so the row does not appear and then disappear
    world.objects.get_mut(index).unwrap().owner_id = group;
    assert_eq!(subjects::eligibility_reason(&world, id), None);
    editor.pick_subject(&world, id);
    assert_eq!(editor.poser.subject, id);
    world.objects.get_mut(index).unwrap().update_flags &= !crate::ui::context::flags::OBJECT_YOU_OWNER;
    assert_eq!(
        subjects::eligibility_reason(&world, id),
        Some("not-owned"),
        "a group's animesh you may not manage carries no flag"
    );
    world.objects.get_mut(index).unwrap().update_flags |= crate::ui::context::flags::OBJECT_YOU_OWNER;
    world.objects.get_mut(index).unwrap().owner_id = Uuid::from_u128(0x6410);
    assert_eq!(
        subjects::eligibility_reason(&world, id),
        Some("not-owned"),
        "an owner neither you nor one of your groups still wins"
    );
}
#[test]
fn poser_animesh_subject_uses_object_name_in_menu_and_requests_missing_properties_once() {
    use crate::ui::widgets::elide_tests::{Frames, painted};
    let (mut world, mut editor) = fixture();
    world.apply(NetEvent::ObjectUpdates {
        handle: 1,
        objects: animesh_not_flagged_ours(),
    });
    let (index, id) = world
        .objects
        .iter()
        .find(|(_, o)| o.key.local_id == 9200)
        .map(|(i, o)| (i, o.full_id))
        .unwrap();
    world.objects.get_mut(index).unwrap().owner_id = world.agent_id;
    world.avatar_poses.insert(id, world.avatar_poses[&world.agent_id].clone());
    let mut frames = Frames::new();
    let p = crate::theme::Theme::default().palette();
    crate::ui::widgets::place_floater(&frames.ctx, "poser", egui::pos2(30.0, 30.0), egui::vec2(880.0, 760.0));
    let frame = editor.editor_frame(&world).unwrap();
    let mut draw = |ui: &mut egui::Ui| editor.poser_ui(ui.ctx(), &p, &world, &frame);
    for _ in 0..3 {
        frames.run(Vec::new(), &mut draw);
    }
    frames
        .ctx
        .data_mut(|d| d.insert_temp(egui::Id::unique("poser-subjects-open"), true));
    let mut texts = Vec::new();
    for _ in 0..3 {
        texts = frames.run(Vec::new(), &mut draw);
    }
    assert!(painted(&texts, aurora_i18n::tr!("poser-animesh")).rect.is_positive());
    drop(draw);
    assert_eq!(editor.take_poser_requests(), vec![Request::ObjectName(id)]);
    let mut draw = |ui: &mut egui::Ui| editor.poser_ui(ui.ctx(), &p, &world, &frame);
    for _ in 0..3 {
        texts = frames.run(Vec::new(), &mut draw);
    }
    drop(draw);
    assert!(
        editor.take_poser_requests().is_empty(),
        "the outstanding property request is rate-limited"
    );
    let props = aurora_net::build::ObjectProps {
        object_id: id,
        name: "My Animesh Subject".to_owned(),
        ..Default::default()
    };
    editor.update_poser_subject_names(&[props]);
    let mut draw = |ui: &mut egui::Ui| editor.poser_ui(ui.ctx(), &p, &world, &frame);
    for _ in 0..3 {
        texts = frames.run(Vec::new(), &mut draw);
    }
    assert!(painted(&texts, "My Animesh Subject").rect.is_positive());
    assert!(
        !texts
            .iter()
            .any(|t| t.source == format!("Animesh {}", world.objects.get(index).unwrap().key.local_id))
    );
    assert!(
        editor.take_poser_requests().is_empty(),
        "the property request is rate-limited while the response is pending"
    );
}
fn click(pos: egui::Pos2) -> Vec<egui::Event> {
    vec![
        egui::Event::PointerMoved(pos),
        egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: egui::Modifiers::NONE,
        },
        egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: egui::Modifiers::NONE,
        },
    ]
}
#[test]
fn poser_hand_tab_and_preset_apply_through_actual_pointer_events() {
    use crate::ui::widgets::elide_tests::{Frames, painted};
    let (world, mut editor) = fixture();
    let mut frames = Frames::new();
    let p = crate::theme::Theme::default().palette();
    crate::ui::widgets::place_floater(&frames.ctx, "poser", egui::pos2(30.0, 30.0), egui::vec2(880.0, 760.0));
    let frame = editor.editor_frame(&world).unwrap();
    let mut draw = |ui: &mut egui::Ui| editor.poser_ui(ui.ctx(), &p, &world, &frame);
    let mut texts = Vec::new();
    for _ in 0..3 {
        texts = frames.run(Vec::new(), &mut draw);
    }
    let hands = painted(&texts, aurora_i18n::text("poser-hands")).rect.center();
    frames.run(click(hands), &mut draw);
    texts = frames.run(Vec::new(), &mut draw);
    // the left side is the default one: the preset reaches the left hand only
    let relaxed = painted(&texts, aurora_i18n::text("poser-hand-relaxed")).rect.center();
    frames.run(click(relaxed), &mut draw);
    assert_eq!(editor.poser.group, 2);
    let rig = &world.avatar_lib.rig;
    assert!(editor.poser.sessions[&world.agent_id].edited(rig.names["mHandIndex1Left"]));
    assert!(!editor.poser.sessions[&world.agent_id].edited(rig.names["mHandIndex1Right"]));
    let mut draw = |ui: &mut egui::Ui| editor.poser_ui(ui.ctx(), &p, &world, &frame);
    let texts = frames.run(Vec::new(), &mut draw);
    let right = painted(&texts, aurora_i18n::text("poser-side-right")).rect.center();
    frames.run(click(right), &mut draw);
    let texts = frames.run(Vec::new(), &mut draw);
    let fist = painted(&texts, aurora_i18n::text("poser-hand-fist")).rect.center();
    frames.run(click(fist), &mut draw);
    assert_eq!(editor.poser.side, Side::Right);
    assert!(editor.poser.sessions[&world.agent_id].edited(rig.names["mHandIndex1Right"]));
    // Mirror: one preset on both hands, one undo step
    editor.poser.side = Side::Mirror;
    let session = editor.poser.sessions.get_mut(&world.agent_id).unwrap();
    session.history(false);
    session.history(false);
    assert!(!session.edited(rig.names["mHandIndex1Left"]));
    let steps = session.undo.len();
    editor.poser.preset = 2;
    editor.hand_preset(rig, None);
    let session = &editor.poser.sessions[&world.agent_id];
    assert_eq!(session.undo.len(), steps + 1);
    assert!(session.edited(rig.names["mHandIndex1Left"]) && session.edited(rig.names["mHandIndex1Right"]));
}
#[test]
fn the_poser_frames_only_on_an_explicit_click_select() {
    use crate::camera::PoserFraming;
    let (world, mut editor) = fixture();
    let rig = world.avatar_lib.rig.clone();
    let frame = Frame::new(&world).unwrap();
    let (head, neck) = (rig.names["mHead"], rig.names["mNeck"]);
    let (left, right) = (rig.names["mElbowLeft"], rig.names["mElbowRight"]);
    // a selection the code makes (the first pick, the Avatar position row)
    editor.select_pose_bone(left, &rig, &frame);
    assert_eq!(editor.take_poser_focus_request(), None);
    // a click that selects another joint asks once
    editor.click_pose_bone(head, &rig, &frame, false);
    assert_eq!(editor.take_poser_focus_request(), Some((head, PoserFraming::Joint)));
    editor.click_pose_bone(head, &rig, &frame, false);
    assert_eq!(editor.take_poser_focus_request(), None, "the joint already selected");
    // Shift + click adds a follower: the lead and the camera stay
    editor.click_pose_bone(neck, &rig, &frame, true);
    assert_eq!(editor.take_poser_focus_request(), None);
    // a drag begun on another joint selects it, the camera stays
    editor.grab_pose_bone(left, &rig, &frame);
    assert_eq!(editor.selected, Some(left));
    assert_eq!(editor.take_poser_focus_request(), None, "never under a drag");
    // a side switch
    editor.set_pose_side(Side::Right, &rig, &frame);
    assert_eq!(editor.selected, Some(right));
    assert_eq!(editor.take_poser_focus_request(), None, "never on a side switch");
    editor.set_pose_side(Side::Mirror, &rig, &frame);
    assert_eq!(editor.take_poser_focus_request(), None, "never on Mirror");
    // a tab change that picks the tab's first joint
    editor.select_pose_group(1, &rig, &frame);
    assert_ne!(editor.selected, Some(right));
    assert_eq!(editor.take_poser_focus_request(), None, "never on a tab change");
    // in the photo viewfinder, the shot is the user's
    editor.over_viewfinder = true;
    let chest = rig.names["mChest"];
    editor.click_pose_bone(chest, &rig, &frame, false);
    assert_eq!(editor.selected, Some(chest));
    assert_eq!(editor.take_poser_focus_request(), None, "never in the viewfinder");
}
#[test]
fn poser_side_selector_chooses_the_edited_bone_and_mirror_is_the_symmetry() {
    let (world, mut editor) = fixture();
    let rig = world.avatar_lib.rig.clone();
    let frame = Frame::new(&world).unwrap();
    let left = rig.names["mElbowLeft"];
    let right = rig.names["mElbowRight"];
    editor.select_pose_bone(left, &rig, &frame);
    editor.set_pose_side(Side::Right, &rig, &frame);
    assert_eq!(editor.selected, Some(right), "the selected pair moves to the chosen side");
    assert!(!editor.symmetry);
    editor.set_pose_side(Side::Left, &rig, &frame);
    assert_eq!(editor.selected, Some(left));
    // a marker picked in the world shows its side in the selector
    editor.select_pose_bone(right, &rig, &frame);
    editor.follow_selected_side(&rig);
    assert_eq!(editor.poser.side, Side::Right);
    // Mirror keeps the selection and edits both sides
    editor.select_pose_bone(left, &rig, &frame);
    editor.set_pose_side(Side::Mirror, &rig, &frame);
    assert_eq!(editor.selected, Some(left));
    assert!(editor.symmetry);
    editor.follow_selected_side(&rig);
    assert_eq!(editor.poser.side, Side::Mirror, "Mirror stays as chosen");
    let base = editor.poser.sessions[&world.agent_id].pose.clone();
    editor.poser_transform(&rig, &frame, base.positions[left], Quat::from_rotation_z(0.5), true);
    let session = &editor.poser.sessions[&world.agent_id];
    assert!(session.edited(left) && session.edited(right), "Mirror moves the counterpart too");
    // Left alone: the counterpart stays
    let (world, mut editor) = fixture();
    let frame = Frame::new(&world).unwrap();
    editor.select_pose_bone(left, &rig, &frame);
    editor.set_pose_side(Side::Left, &rig, &frame);
    let base = editor.poser.sessions[&world.agent_id].pose.clone();
    editor.poser_transform(&rig, &frame, base.positions[left], Quat::from_rotation_z(0.5), true);
    let session = &editor.poser.sessions[&world.agent_id];
    assert!(session.edited(left) && !session.edited(right));
}
#[test]
fn poser_finger_grid_maps_each_cell_to_the_chosen_side() {
    let (world, _) = fixture();
    let rig = &world.avatar_lib.rig;
    for (stem, _) in bones::FINGERS {
        for joint in 1..=3 {
            for (side, suffix) in [(Side::Left, "Left"), (Side::Right, "Right"), (Side::Mirror, "Left")] {
                let bone = bones::finger_bone(rig, stem, joint, side).unwrap();
                assert_eq!(rig.canonical_names[bone], format!("{stem}{joint}{suffix}"));
                assert_eq!(group(&rig.canonical_names[bone]), 2, "every cell is a Hands joint");
            }
        }
    }
}
#[test]
fn poser_whole_pose_actions_work_from_their_new_group() {
    use crate::ui::widgets::elide_tests::{Frames, painted};
    let (world, mut editor) = selected_fixture();
    let rig = world.avatar_lib.rig.clone();
    let frame = editor.editor_frame(&world).unwrap();
    let base = editor.poser.sessions[&world.agent_id].pose.clone();
    editor.poser_transform(&rig, &frame, base.positions[rig.names["mHead"]], Quat::from_rotation_z(0.4), true);
    assert!(editor.poser.sessions[&world.agent_id].edited(rig.names["mHead"]));
    let mut frames = Frames::new();
    let p = crate::theme::Theme::default().palette();
    crate::ui::widgets::place_floater(&frames.ctx, "poser", egui::pos2(30.0, 30.0), egui::vec2(880.0, 760.0));
    let mut draw = |ui: &mut egui::Ui| editor.poser_ui(ui.ctx(), &p, &world, &frame);
    let mut texts = Vec::new();
    for _ in 0..3 {
        texts = frames.run(Vec::new(), &mut draw);
    }
    let reset = painted(&texts, aurora_i18n::text("ik-edit-reset-all")).rect.center();
    frames.run(click(reset), &mut draw);
    assert!(
        (0..rig.len()).all(|b| !editor.poser.sessions[&world.agent_id].edited(b)),
        "Reset all is in the Whole pose group"
    );
    let mut draw = |ui: &mut egui::Ui| editor.poser_ui(ui.ctx(), &p, &world, &frame);
    let texts = frames.run(Vec::new(), &mut draw);
    let t_pose = painted(&texts, aurora_i18n::text("poser-t-pose")).rect.center();
    frames.run(click(t_pose), &mut draw);
    assert_eq!(editor.poser.sessions[&world.agent_id].pose.rotations, rig.local_rot);
    // the settings no longer hold Reset all, and open over the joint
    editor.poser.settings_open = true;
    let mut draw = |ui: &mut egui::Ui| editor.poser_ui(ui.ctx(), &p, &world, &frame);
    let texts = frames.run(Vec::new(), &mut draw);
    assert!(
        texts
            .iter()
            .any(|t| t.source == aurora_i18n::text("poser-settings-files").to_uppercase())
    );
    assert_eq!(
        texts.iter().filter(|t| t.source == aurora_i18n::text("ik-edit-reset-all")).count(),
        1
    );
}
#[test]
fn poser_subject_menu_queues_consent_actions_for_the_app_and_waits_for_the_bridge() {
    use crate::ui::widgets::elide_tests::{Frames, painted};
    let (world, mut editor) = fixture();
    let peer = demo::poser::PEER;
    assert!(
        crate::world::poser_consent::nearby(&world, peer),
        "the fixture's peer stands nearby"
    );
    let mut frames = Frames::new();
    let p = crate::theme::Theme::default().palette();
    crate::ui::widgets::place_floater(&frames.ctx, "poser", egui::pos2(30.0, 30.0), egui::vec2(880.0, 760.0));
    let frame = editor.editor_frame(&world).unwrap();
    use crate::world::bridge::QueryState;
    for (bridge, hint) in [
        (QueryState::Starting, Some("poser-bridge-starting")),
        (QueryState::Silent, Some("poser-bridge-silent")),
        (QueryState::Failed, Some("poser-bridge-failed")),
        (QueryState::Detached, Some("poser-bridge-needed")),
        (QueryState::Off, Some("poser-bridge-disabled")),
        (QueryState::Ready, None),
    ] {
        editor.poser.requests.clear();
        editor.set_poser_bridge(bridge);
        let mut draw = |ui: &mut egui::Ui| editor.poser_ui(ui.ctx(), &p, &world, &frame);
        for _ in 0..3 {
            frames.run(Vec::new(), &mut draw);
        }
        frames
            .ctx
            .data_mut(|d| d.insert_temp(egui::Id::unique("poser-subjects-open"), true));
        let mut texts = Vec::new();
        for _ in 0..3 {
            texts = frames.run(Vec::new(), &mut draw);
        }
        for key in [
            "poser-bridge-starting",
            "poser-bridge-silent",
            "poser-bridge-failed",
            "poser-bridge-needed",
            "poser-bridge-disabled",
        ] {
            assert_eq!(
                texts.iter().any(|t| t.source == aurora_i18n::text(key)),
                hint == Some(key),
                "{bridge:?}: the menu says why Ask waits ({key})"
            );
        }
        let repair = texts
            .iter()
            .find(|t| t.source == aurora_i18n::text("bridge-repair"))
            .map(|t| t.rect.center());
        assert_eq!(
            repair.is_some(),
            matches!(bridge, QueryState::Silent | QueryState::Failed),
            "{bridge:?}: Repair only when a worn bridge does not answer"
        );
        let ask = painted(&texts, aurora_i18n::text("poser-consent-ask")).rect.center();
        frames.run(click(ask), &mut draw);
        let requests = editor.take_poser_requests();
        if bridge == QueryState::Ready {
            assert_eq!(requests, vec![Request::Ask(peer)]);
        } else {
            assert!(requests.is_empty(), "{bridge:?}: no request without the bridge");
        }
        if let Some(repair) = repair {
            let mut draw = |ui: &mut egui::Ui| editor.poser_ui(ui.ctx(), &p, &world, &frame);
            frames
                .ctx
                .data_mut(|d| d.insert_temp(egui::Id::unique("poser-subjects-open"), true));
            for _ in 0..3 {
                frames.run(Vec::new(), &mut draw);
            }
            frames.run(click(repair), &mut draw);
            assert_eq!(editor.take_poser_requests(), vec![Request::RepairBridge]);
        }
    }
}
#[test]
fn poser_window_stays_steady_at_scaled_fonts_and_keeps_the_upload_footer_visible() {
    for library in [false, true] {
        for settings in [false, true] {
            crate::ui::widgets::steady_tests::assert_window_steady(
                "poser",
                &[egui::vec2(880.0, 760.0), egui::vec2(720.0, 480.0)],
                aurora_i18n::text("poser-upload"),
                || {
                    let (world, mut editor) = selected_fixture();
                    editor.poser.library_open = library;
                    editor.poser.settings_open = settings;
                    editor.poser.storage.message = Some(
                        aurora_i18n::tr!(
                            "poser-saved-to",
                            path = format!(
                                "/a-long-local-profile-directory/{}/Portrait.aurora-pose.json",
                                "nested-directory/".repeat(12)
                            )
                        )
                        .to_string(),
                    );
                    (world, editor)
                },
                |(world, editor), ctx, p| {
                    let frame = editor.editor_frame(world).unwrap();
                    editor.poser_ui(ctx, p, world, &frame);
                },
            );
        }
    }
}
#[test]
fn poser_bone_rows_and_xyz_controls_are_painted_inside_their_scroll_clips() {
    fn visible(shape: &egui::Shape, clip: egui::Rect, source: &str) -> bool {
        match shape {
            egui::Shape::Vec(shapes) => shapes.iter().any(|s| visible(s, clip, source)),
            egui::Shape::Text(text) => {
                text.galley.text() == source
                    && clip
                        .expand(1.0)
                        .contains_rect(egui::Rect::from_min_size(text.pos, text.galley.size()))
            }
            _ => false,
        }
    }
    for (library, hands, font) in [
        (false, false, 1.0),
        (true, false, 1.0),
        (false, true, 1.0),
        (true, true, 1.0),
        (false, true, 1.5),
    ] {
        let (world, mut editor) = selected_fixture();
        editor.poser.library_open = library;
        if hands {
            editor.poser.group = 2;
            let frame = Frame::new(&world).unwrap();
            let rig = &world.avatar_lib.rig;
            editor.select(rig.names["mHandIndex1Right"], rig, &frame);
            // Scale alone keeps the choice between the whole value and the
            // change: Rotation and Position always show the change
            editor.poser.transform = 2;
        }
        let ctx = egui::Context::default();
        let theme = crate::theme::Theme::default();
        theme.apply(&ctx, font);
        let p = theme.palette();
        crate::ui::fonts::apply(&ctx, crate::ui::fonts::DEFAULT);
        widgets::place_floater(&ctx, "poser", egui::pos2(30.0, 30.0), egui::vec2(880.0, 760.0));
        let frame = Frame::new(&world).unwrap();
        let mut shapes = Vec::new();
        for tick in 0..20 {
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1600.0, 900.0))),
                    time: Some(tick as f64 / 60.0),
                    ..Default::default()
                },
                |ui| editor.poser_ui(ui.ctx(), &p, &world, &frame),
            );
            output.textures_delta.clear();
            shapes = output.shapes;
        }
        let mut labels = if font == 1.0 { vec!["X", "Y", "Z"] } else { Vec::new() };
        if font == 1.0 {
            let switch = aurora_i18n::text("poser-scale-change");
            assert_eq!(
                shapes.iter().any(|s| visible(&s.shape, s.clip_rect, switch)),
                hands,
                "library {library}, hands {hands}: the change switch is there for Scale only"
            );
        }
        if library {
            labels.push(aurora_i18n::text("poser-library"));
        } else if hands {
            labels.extend([
                aurora_i18n::text("poser-hand-relaxed"),
                aurora_i18n::text("poser-side-right"),
                aurora_i18n::text("poser-finger-index"),
            ]);
        } else {
            labels.push(aurora_i18n::text("poser-bone-chest"));
        }
        for label in labels {
            assert!(
                shapes.iter().any(|s| visible(&s.shape, s.clip_rect, label)),
                "library {library}, hands {hands}, font {font}: {label} is visible inside the body clip"
            );
        }
    }
}
#[test]
fn poser_name_can_be_replaced_and_survives_idle_frames() {
    use crate::ui::widgets::elide_tests::{Frames, painted};
    let (world, mut editor) = selected_fixture();
    let frame = editor.editor_frame(&world).unwrap();
    let p = crate::theme::Theme::default().palette();
    let mut frames = Frames::new();
    let mut texts = Vec::new();
    for _ in 0..5 {
        texts = frames.run(Vec::new(), |ui| editor.poser_ui(ui.ctx(), &p, &world, &frame));
    }
    let pointer = painted(&texts, &editor.poser.name).rect.center();
    for pressed in [true, false] {
        frames.run(
            vec![
                egui::Event::PointerMoved(pointer),
                egui::Event::PointerButton {
                    pos: pointer,
                    pressed,
                    button: egui::PointerButton::Primary,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
            |ui| editor.poser_ui(ui.ctx(), &p, &world, &frame),
        );
    }
    let modifiers = egui::Modifiers {
        ctrl: true,
        command: true,
        ..Default::default()
    };
    frames.run(
        vec![egui::Event::Key {
            key: egui::Key::A,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers,
        }],
        |ui| editor.poser_ui(ui.ctx(), &p, &world, &frame),
    );
    frames.run(
        vec![
            egui::Event::Text("Portrait".into()),
            egui::Event::Ime(egui::ImeEvent::Preedit {
                text: String::new(),
                active_range_chars: None,
            }),
        ],
        |ui| editor.poser_ui(ui.ctx(), &p, &world, &frame),
    );
    assert_eq!(editor.poser.name, "Portrait");
    for _ in 0..30 {
        frames.run(Vec::new(), |ui| editor.poser_ui(ui.ctx(), &p, &world, &frame));
        assert_eq!(editor.poser.name, "Portrait");
    }
}
#[test]
fn poser_load_menu_opens_the_existing_library_without_a_file_picker() {
    use crate::ui::widgets::elide_tests::{Frames, painted};
    let (world, mut editor) = selected_fixture();
    let frame = editor.editor_frame(&world).unwrap();
    let p = crate::theme::Theme::default().palette();
    editor.poser.storage.ready = true;
    let mut frames = Frames::new();
    let mut texts = Vec::new();
    for _ in 0..5 {
        texts = frames.run(Vec::new(), |ui| editor.poser_ui(ui.ctx(), &p, &world, &frame));
    }
    for label in ["poser-load-menu", "poser-library"] {
        let pointer = painted(&texts, aurora_i18n::text(label)).rect.center();
        for pressed in [true, false] {
            frames.run(
                vec![
                    egui::Event::PointerMoved(pointer),
                    egui::Event::PointerButton {
                        pos: pointer,
                        pressed,
                        button: egui::PointerButton::Primary,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
                |ui| editor.poser_ui(ui.ctx(), &p, &world, &frame),
            );
        }
        texts = frames.run(Vec::new(), |ui| editor.poser_ui(ui.ctx(), &p, &world, &frame));
    }
    assert!(editor.poser.library_open);
    assert!(!editor.poser.storage.ready);
    assert!(
        editor.poser.storage.job.is_none(),
        "opening the library must not launch a file picker"
    );
}
#[test]
fn poser_library_saves_bvh_confirms_overwrite_and_correlates_loads_to_the_original_subject() {
    let (world, editor) = fixture();
    let owner = Uuid::new_v4();
    let subject = Uuid::new_v4();
    let root = crate::settings::account_dir(&owner);
    assert!(root.starts_with(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/unit-test-user-data")));
    let rig = world.avatar_lib.rig.clone();
    let session = &editor.poser.sessions[&world.agent_id];
    let document = document::Document::capture(&rig, session, "Portrait".into(), 4);
    let (jobs, _) = Jobs::new();
    let _inline = crate::scene::jobs::execute_inline_on_this_thread();
    let ctx = egui::Context::default();
    let mut service = storage::Service::default();
    let tick = |service: &mut storage::Service| service.tick(&jobs, &ctx, owner, rig.clone(), world.avatar_lib.skeleton.as_ref());
    service.filter = "does not match Portrait".into();
    service.job = Some(storage::Job::Save(storage::Save {
        document: document.clone(),
        pose: session.pose.clone(),
        bvh: true,
        unlock: true,
        confirm: false,
        pick: false,
        to: None,
        agreed: Vec::new(),
    }));
    for _ in 0..3 {
        tick(&mut service);
    }
    assert_eq!(service.entries.len(), 1);
    let path = service.entries[0].path.clone();
    assert_eq!(service.saved_path, None);
    assert_eq!(service.selected, Some(0));
    assert!(service.filter.is_empty(), "a search that hides the saved pose is cleared");
    assert!(service.scroll_to_selected, "the list scrolls to the saved pose once");
    assert!(service.message.as_ref().unwrap().contains(path.to_string_lossy().as_ref()));

    // A search the saved pose matches stays.
    service.filter = "PORT".into();
    service.scroll_to_selected = false;
    service.job = Some(storage::Job::Save(storage::Save {
        document: document.clone(),
        pose: session.pose.clone(),
        bvh: true,
        unlock: true,
        confirm: false,
        pick: false,
        to: None,
        agreed: Vec::new(),
    }));
    for _ in 0..3 {
        tick(&mut service);
    }
    if let Some((save, _)) = service.overwrite.take() {
        // saving the same name again asks to overwrite: confirm it
        service.job = Some(storage::Job::Save(save));
        for _ in 0..3 {
            tick(&mut service);
        }
    }
    assert_eq!(service.selected, Some(0));
    assert_eq!(service.filter, "PORT", "a search the saved pose matches is kept");
    assert!(service.scroll_to_selected);
    service.scroll_to_selected = false;

    // A user can select an existing row while the post-save refresh is pending.
    service.saved_path = Some(path.clone());
    service.ready = false;
    for _ in 0..3 {
        tick(&mut service);
    }
    assert_eq!(service.selected, Some(0));
    assert_eq!(service.saved_path, None, "a current selection must consume the pending saved path");

    service.selected = None;
    service.ready = false;
    for _ in 0..3 {
        tick(&mut service);
    }
    assert_eq!(service.selected, None, "a later library refresh must not reuse the saved path");
    let bvh = std::fs::read(root.join("poses/Portrait.bvh")).unwrap();
    let imported = aurora_assets::import_animation::parse_bvh_pose(&bvh, world.avatar_lib.skeleton.as_ref().unwrap()).unwrap();
    assert!(
        imported
            .animation
            .joints
            .iter()
            .any(|j| j.joint_name == "mHead" && !j.rot_keys.is_empty())
    );
    service.job = Some(storage::Job::Save(storage::Save {
        document,
        pose: session.pose.clone(),
        bvh: false,
        unlock: false,
        confirm: true,
        pick: false,
        to: None,
        agreed: Vec::new(),
    }));
    tick(&mut service);
    tick(&mut service);
    let (save, files) = service.overwrite.take().expect("asked first");
    assert_eq!(files, std::slice::from_ref(&path), "without its .bvh, that file is not replaced");
    // the user agrees: saved there, without a second question
    std::fs::write(&path, "older").unwrap();
    service.job = Some(storage::Job::Save(save));
    for _ in 0..3 {
        tick(&mut service);
    }
    assert!(service.overwrite.is_none());
    assert_ne!(std::fs::read(&path).unwrap(), b"older");
    service.selected = None;
    service.job = Some(storage::Job::Load(Some(path), document::LoadMode::All, subject));
    tick(&mut service);
    let loaded = tick(&mut service);
    assert_eq!(loaded.len(), 1);
    assert_eq!(loaded[0].0, subject);
    assert!(matches!(loaded[0].1, storage::Loaded::Pose(_, document::LoadMode::All)));
    assert!(root.file_name().is_some_and(|n| n == owner.to_string().as_str()));
    std::fs::remove_dir_all(root).unwrap();
}
#[test]
fn poser_handles_own_the_pointer_and_leave_the_rest_of_the_scene_to_huds() {
    use crate::ui::widgets::elide_tests::Frames;
    let (world, mut editor) = selected_fixture();
    let rig = &world.avatar_lib.rig;
    let frame = editor.editor_frame(&world).unwrap();
    let proj = projector(frame.joints[rig.pelvis].w_axis.truncate());
    let at = |name: &str| proj.project(frame.joints[rig.names[name]].w_axis.truncate()).unwrap().0;
    let mut frames = Frames::new();
    crate::ui::widgets::minimize_floater(&frames.ctx, "poser");
    crate::ui::widgets::minimize_floater(&frames.ctx, "poser-compact");
    let p = crate::theme::Theme::default().palette();
    let mut hover = |editor: &mut Editor, pointer: egui::Pos2| {
        for _ in 0..3 {
            frames.run(vec![egui::Event::PointerMoved(pointer)], |ui| {
                editor.show(ui.ctx(), &p, &world, &proj)
            });
        }
        editor.poser_owns_pointer()
    };
    // mHead is selected: its gizmo is away from the leg.
    assert!(hover(&mut editor, at("mKneeLeft")), "a joint marker takes the press");
    let shaft = at("mKneeLeft").lerp(at("mAnkleLeft"), 0.5);
    assert!(hover(&mut editor, shaft), "a bone shaft takes the press");
    assert!(
        !hover(&mut editor, egui::pos2(790.0, 890.0)),
        "empty scene: a HUD there gets the press"
    );
    editor.poser.markers = false;
    assert!(!hover(&mut editor, at("mKneeLeft")), "hidden markers own nothing");
}

#[test]
fn poser_poses_a_shape_whose_sliders_mirror_face_joints() {
    // #1249: shape sliders at their ends give eyelids, nose, forehead and
    // pectorals a negative scale on one axis; the poser refused the whole
    // pose of such an avatar, which then neither froze nor moved.
    let (mut world, mut editor) = fixture();
    let lib = world.avatar_lib.clone();
    let rig = &lib.rig;
    let shape = lib.shape_params.shape(&[0; 260], rig);
    let mirrored: Vec<usize> = (0..rig.len()).filter(|b| shape.scale[*b].min_element() < 0.0).collect();
    assert!(!mirrored.is_empty(), "the fixture shape mirrors no joint");
    let joints = rig.world_with(&rig.local_rot, Vec3::ZERO, &shape.local_pos, &shape.scale);
    world.avatar_poses.insert(
        world.agent_id,
        joints.iter().zip(&rig.default_world_inv).map(|(p, i)| *p * *i).collect(),
    );
    editor.poser.sessions.clear();
    let layers = editor.pose_layers(&world);
    let pose = layers.get(&world.agent_id).expect("the mirrored shape is posed");
    // the shape's own axis keeps the sign, so the rest rotation stays the
    // rest rotation and the T-pose or a preset does not turn the joint over
    for &bone in &mirrored {
        assert!(
            pose.scales[bone].abs_diff_eq(shape.scale[bone], 1e-4),
            "scale of {}",
            rig.canonical_names[bone]
        );
        assert!(
            pose.rotations[bone].dot(rig.local_rot[bone]).abs() > 0.9999,
            "rotation of {}",
            rig.canonical_names[bone]
        );
    }
    // the captured channels rebuild the shaped skeleton (skeleton space)
    let model = Frame::new(&world).expect("frame").model;
    for (bone, (posed, shaped)) in pose.matrices(rig, model).iter().zip(&joints).enumerate() {
        assert!(shaped.abs_diff_eq(*posed, 1e-4), "{} moved", rig.canonical_names[bone]);
    }
    // an edit reaches the layer, and a scale edit keeps the mirrored axis
    let frame = Frame::new(&world).expect("frame");
    editor.select(rig.names["mHead"], rig, &frame);
    editor.set_rotation(Quat::from_rotation_z(0.4));
    assert!(editor.commit_poser_manipulation(rig, &frame, true));
    assert!(
        editor.pose_layers(&world)[&world.agent_id].rotations[rig.names["mHead"]]
            .dot(pose.rotations[rig.names["mHead"]])
            .abs()
            < 0.999
    );
    editor.set_pose_scale(rig, mirrored[0], shape.scale[mirrored[0]] * 2.0);
    let scaled = editor.pose_layers(&world)[&world.agent_id].scales[mirrored[0]];
    assert!(
        scaled.abs_diff_eq(data::bounded_scale(shape.scale[mirrored[0]] * 2.0), 1e-5),
        "{scaled:?}"
    );
    assert_eq!(data::bounded_scale(Vec3::new(-20.0, 0.0, -1e-6)), Vec3::new(-10.0, 0.001, -0.001));
}

#[test]
fn poser_poses_and_exports_a_shape_that_leaves_a_joint_almost_flat() {
    // A slider crossing zero left both pectorals at this scale on a real
    // avatar: the capture took it, the check behind 0.001 refused the pose,
    // and neither edits nor Save and Upload did anything.
    let (mut world, mut editor) = fixture();
    let lib = world.avatar_lib.clone();
    let rig = &lib.rig;
    let mut shape = lib.shape_params.shape(&[0; 260], rig);
    for name in ["LEFT_PEC", "RIGHT_PEC"] {
        shape.scale[rig.names[name]].x = -0.00019;
    }
    let joints = rig.world_with(&rig.local_rot, Vec3::ZERO, &shape.local_pos, &shape.scale);
    world.avatar_poses.insert(
        world.agent_id,
        joints.iter().zip(&rig.default_world_inv).map(|(p, i)| *p * *i).collect(),
    );
    editor.poser.sessions.clear();
    assert!(editor.pose_layers(&world).contains_key(&world.agent_id), "the avatar is posed");
    let frame = Frame::new(&world).expect("frame");
    editor.select(rig.names["mHead"], rig, &frame);
    editor.set_rotation(Quat::from_rotation_z(0.4));
    assert!(editor.commit_poser_manipulation(rig, &frame, true));
    let session = &editor.poser.sessions[&world.agent_id];
    let authored = session.authored(rig, frame.model).expect("the export has a pose");
    let moved = authored.rotations[rig.names["mHead"]].dot(rig.local_rot[rig.names["mHead"]]).abs();
    assert!(moved < 0.999, "the edit is exported");
    assert!(storage::native(rig, &authored, "Flat".into(), 4).is_ok(), "the upload is prepared");
    assert!(
        document::Document::capture(rig, session, "Flat".into(), 4).valid(rig),
        "the pose can be saved"
    );
}

#[test]
fn poser_upload_keeps_both_subjects_and_prepares_the_next_without_restarting() {
    let (mut world, mut editor) = fixture();
    let peer = demo::poser::PEER;
    world.avatar_poses.insert(peer, world.avatar_poses[&world.agent_id].clone());
    let mut consent = std::mem::take(&mut world.poser_consent);
    consent.request(&world, peer, Instant::now());
    consent.demo_accept(&world, peer, std::time::Duration::ZERO);
    world.poser_consent = consent;
    let rig = world.avatar_lib.rig.clone();
    let head = rig.names["mHead"];
    let mut expected = Vec::new();
    for (subject, angle) in [(world.agent_id, 0.4), (peer, -0.6)] {
        editor.pick_subject(&world, subject);
        let session = editor.poser.sessions.get_mut(&subject).unwrap();
        session.checkpoint();
        Arc::make_mut(&mut session.pose).rotations[head] = Quat::from_rotation_z(angle) * rig.local_rot[head];
        expected.push((subject, session.pose.clone(), session.undo.len()));
    }
    let (jobs, _) = Jobs::new();
    let _inline = crate::scene::jobs::execute_inline_on_this_thread();
    let ctx = egui::Context::default();
    editor.poser.storage.ready = true;
    // The import preview may be cancelled, or stay open while the second
    // subject is prepared. Neither case should release either pose.
    for (subject, name) in [(world.agent_id, "Our pose"), (peer, "Their pose")] {
        editor.pick_subject(&world, subject);
        editor.poser.name = name.into();
        let frame = editor.editor_frame(&world).unwrap();
        editor.import_pose(&rig, &frame);
        editor.tick_pose_storage(&jobs, &ctx, &world);
        editor.tick_pose_storage(&jobs, &ctx, &world);
        let prepared = editor.take_clip_imports();
        assert_eq!(prepared.len(), 1, "the selected subject reaches the import preview");
        assert_eq!(prepared[0].name, name);
        assert!(!prepared[0].bytes.is_empty());
        assert!(editor.open && editor.poser.active, "the Poser stays open and active");
        assert!(!editor.animation_editor_return_pending(), "a pose export needs no Studio return");
        assert_eq!(editor.poser.subject, subject);
        let layers = editor.pose_layers(&world);
        assert_eq!(layers.len(), 2, "both avatars keep their poses");
        for (id, pose, undo_len) in &expected {
            assert!(Arc::ptr_eq(&layers[id], pose), "the displayed pose is unchanged");
            assert_eq!(editor.poser.sessions[id].undo.len(), *undo_len);
        }
        assert!(editor.take_clip_imports().is_empty(), "each prepared pose is handed over once");
        assert!(editor.open && editor.poser.active);
    }
}

/// The fixture on a pose it did not make: an animation plays on the avatar
/// when the poser captures it.
fn captured_animation() -> (World, Editor, usize, usize, Quat) {
    captured_with(&[])
}
/// `captured_animation`, the animation also holding `more` joints turned.
fn captured_with(more: &[(&str, Quat)]) -> (World, Editor, usize, usize, Quat) {
    let (mut world, mut editor) = fixture();
    let rig = world.avatar_lib.rig.clone();
    let (left, right) = (rig.names["mElbowLeft"], rig.names["mElbowRight"]);
    let played = Quat::from_euler(EulerRot::ZYX, 0.9, -0.4, 0.7);
    let mut rotations = rig.local_rot.clone();
    rotations[left] = played;
    rotations[rig.names["mHead"]] = Quat::from_rotation_x(0.8);
    for (name, rotation) in more {
        rotations[rig.names[*name]] = *rotation;
    }
    let mut positions = rig.local_pos.clone();
    positions[rig.pelvis] += Vec3::new(0.1, -0.2, 0.3);
    world.avatar_poses.insert(
        world.agent_id,
        rig.world_with(&rotations, Vec3::ZERO, &positions, &rig.scale)
            .iter()
            .zip(&rig.default_world_inv)
            .map(|(p, i)| *p * *i)
            .collect(),
    );
    editor.poser.sessions.clear();
    editor.pose_layers(&world);
    (world, editor, left, right, played)
}
fn near(a: Quat, b: Quat) -> bool {
    a.dot(b).abs() > 0.9999
}
#[test]
fn poser_upload_exports_an_explicit_t_pose_in_full_and_undo_restores_sparse_export() {
    let (world, mut editor, left, _, _) = captured_animation();
    let rig = &world.avatar_lib.rig;
    let frame = Frame::new(&world).unwrap();
    let export = |session: &data::Session| storage::native(rig, &session.authored(rig, frame.model).unwrap(), "Pose".into(), 4);
    assert!(export(&editor.poser.sessions[&world.agent_id]).is_err());
    editor.pose_operation(rig, &frame, controls::Operation::TPose);
    let session = editor.poser.sessions.get_mut(&world.agent_id).unwrap();
    let expected = rig.canonical_names.iter().filter(|name| name.starts_with('m')).count();
    let neutral = export(session).expect("an explicit neutral pose has rotation tracks");
    assert_eq!(neutral.animation.joints.len(), expected);
    for track in &neutral.animation.joints {
        assert!(near(track.rot_keys[0].rotation, rig.local_rot[rig.names[&track.joint_name]]));
        if track.joint_name == "mPelvis" {
            assert!(track.pos_keys[0].position.abs_diff_eq(Vec3::ZERO, 0.0002));
        } else {
            assert!(track.pos_keys.is_empty());
        }
    }
    session.checkpoint();
    Arc::make_mut(&mut session.pose).rotations[left] = Quat::from_rotation_y(0.5);
    let built = export(session).unwrap();
    assert_eq!(built.animation.joints.len(), expected, "the other bones keep the T-pose");
    let elbow = built
        .animation
        .joints
        .iter()
        .find(|track| track.joint_name == "mElbowLeft")
        .unwrap();
    assert!(near(elbow.rot_keys[0].rotation, Quat::from_rotation_y(0.5)));
    session.history(false);
    session.history(false);
    assert!(export(session).is_err(), "undoing T-pose restores the captured baseline");
    session.history(true);
    assert_eq!(export(session).unwrap().animation.joints.len(), expected);
    editor.pose_operation(rig, &frame, controls::Operation::ResetAll);
    assert!(export(&editor.poser.sessions[&world.agent_id]).is_err());
}

#[test]
fn poser_saved_t_pose_round_trips_neutral_keys_and_released_joints() {
    let (world, mut editor, left, _, _) = captured_animation();
    let rig = &world.avatar_lib.rig;
    let frame = Frame::new(&world).unwrap();
    editor.select(left, rig, &frame);
    editor.pose_operation(rig, &frame, controls::Operation::TPose);
    editor.pose_operation(rig, &frame, controls::Operation::ResetJoint);
    let session = &editor.poser.sessions[&world.agent_id];
    let document = document::Document::capture(rig, session, "T-pose".into(), 4);
    let saved = serde_json::to_vec(&document).unwrap();
    let reopened: document::Document = serde_json::from_slice(&saved).unwrap();
    let mut fresh = data::Session::new((*session.base).clone());
    assert!(reopened.apply(rig, &mut fresh, document::LoadMode::All, frame.model));
    let upload = storage::native(rig, &fresh.authored(rig, frame.model).unwrap(), "T-pose".into(), 4).unwrap();
    let names: std::collections::HashSet<_> = upload.animation.joints.iter().map(|j| j.joint_name.as_str()).collect();
    for (bone, name) in rig.canonical_names.iter().enumerate().filter(|(_, name)| name.starts_with('m')) {
        assert_eq!(names.contains(name.as_str()), bone != left, "{name}");
    }
}

#[test]
fn poser_exports_nothing_of_a_captured_animation_through_any_format() {
    let (world, editor, left, _, played) = captured_animation();
    let rig = &world.avatar_lib.rig;
    let session = &editor.poser.sessions[&world.agent_id];
    assert!(near(session.pose.rotations[left], played), "the avatar keeps showing its animation");
    let authored = session.authored(rig, Mat4::IDENTITY).unwrap();
    for bone in 0..rig.len() {
        assert!(near(authored.rotations[bone], rig.local_rot[bone]), "{}", rig.canonical_names[bone]);
        assert!(authored.positions[bone].abs_diff_eq(rig.local_pos[bone], 1e-5));
    }
    assert!(
        storage::native(rig, &authored, "Pose".into(), 4).is_err(),
        "there is no authored channel to upload"
    );
    let bvh = bvh::encode(rig, &authored, true).unwrap();
    assert!(
        aurora_assets::import_animation::parse_bvh(bvh.as_bytes(), world.avatar_lib.skeleton.as_ref().unwrap()).is_err(),
        "nothing moves in the file"
    );
    let document = document::Document::capture(rig, session, "Pose".into(), 4);
    let text = serde_json::to_string(&document).unwrap();
    let decoded: document::Document = serde_json::from_str(&text).unwrap();
    let mut other = data::Session::new(SubjectPose {
        rotations: rig.local_rot.clone(),
        positions: rig.local_pos.clone(),
        scales: rig.scale.clone(),
        locks: Default::default(),
        origin: rig.local_rot.clone(),
        enabled: vec![true; rig.len()],
        hold_rotation: vec![false; rig.len()],
    });
    assert!(decoded.apply(rig, &mut other, document::LoadMode::All, Mat4::IDENTITY));
    assert!(
        (0..rig.len()).all(|b| near(other.pose.rotations[b], rig.local_rot[b])),
        "a saved file brings none of it to another avatar"
    );
    assert!(storage::native(rig, &other.authored(rig, Mat4::IDENTITY).unwrap(), "Pose".into(), 4).is_err());
}
/// A joint switched off keeps its animation through Flip and the side
/// copies, and so does its opposite (FSPoserAnimator::flipEntirePose,
/// symmetrizeLeftToRightOrRightToLeft); T-pose keeps which joints are posed.
#[test]
fn flip_and_side_copies_leave_a_switched_off_pair_and_t_pose_keeps_it_off() {
    let (world, mut editor, left, right, played) = captured_animation();
    let rig = world.avatar_lib.rig.clone();
    let frame = Frame::new(&world).unwrap();
    let session = editor.poser.sessions.get_mut(&world.agent_id).unwrap();
    let pose = Arc::make_mut(&mut session.pose);
    pose.rotations[left] = played * Quat::from_rotation_z(0.2);
    pose.enabled[right] = false;
    let before = session.pose.clone();
    for operation in [
        controls::Operation::LeftToRight,
        controls::Operation::RightToLeft,
        controls::Operation::Flip,
    ] {
        editor.pose_operation(&rig, &frame, operation);
        let pose = &editor.poser.sessions[&world.agent_id].pose;
        assert!(
            near(pose.rotations[right], before.rotations[right]),
            "{operation:?}: the right side"
        );
        assert!(near(pose.rotations[left], before.rotations[left]), "{operation:?}: the left side");
    }
    editor.pose_operation(&rig, &frame, controls::Operation::TPose);
    let pose = &editor.poser.sessions[&world.agent_id].pose;
    assert!(!pose.enabled[right] && pose.enabled[left], "T-pose keeps the switches");
}
#[test]
fn poser_touching_or_mirroring_joints_exports_the_change_and_not_the_captured_rotation() {
    let (world, mut editor, left, right, played) = captured_animation();
    let rig = world.avatar_lib.rig.clone();
    let frame = Frame::new(&world).unwrap();
    let change = Quat::from_rotation_z(0.2);
    let session = editor.poser.sessions.get_mut(&world.agent_id).unwrap();
    Arc::make_mut(&mut session.pose).rotations[left] = played * change;
    let authored = session.authored(&rig, frame.model).unwrap();
    assert!(near(authored.rotations[left], rig.local_rot[left] * change));
    editor.select(left, &rig, &frame);
    editor.pose_operation(&rig, &frame, controls::Operation::Mirror);
    let session = &editor.poser.sessions[&world.agent_id];
    assert!(session.edited(right), "the right arm shows the mirrored pose");
    let authored = session.authored(&rig, frame.model).unwrap();
    let mirrored = data::mirrored(&rig, rig.local_rot[left] * change, left, right);
    assert!(near(authored.rotations[right], mirrored), "the mirror carries the change only");
    editor.pose_operation(&rig, &frame, controls::Operation::Flip);
    let authored = editor.poser.sessions[&world.agent_id].authored(&rig, frame.model).unwrap();
    assert!(near(authored.rotations[rig.names["mHead"]], rig.local_rot[rig.names["mHead"]]));
    assert!(near(authored.rotations[left], rig.local_rot[left] * change));
    editor.poser.preset = 1;
    editor.hand_preset(&rig, Some(true));
    let session = &editor.poser.sessions[&world.agent_id];
    let authored = session.authored(&rig, frame.model).unwrap();
    let finger = rig.names["mHandIndex1Left"];
    assert!(
        near(authored.rotations[finger], session.pose.rotations[finger]),
        "a preset is the user's"
    );
}
/// The drag of a rotation handle, as the handle gives it: every frame the
/// joint's whole rotation in its parent's frame, read from where the joint
/// stood when the drag began.
fn drag_rotation(editor: &mut Editor, world: &World, bone: usize, targets: &[Quat]) {
    let rig = world.avatar_lib.rig.clone();
    let frame = Frame::new(world).unwrap();
    let at = editor.poser.sessions[&world.agent_id].base.positions[bone];
    for target in targets {
        editor.poser_transform(&rig, &frame, at, *target, true);
    }
    end_drag(editor);
}
/// The button is up: what `poser_ui` does on the next frame.
fn end_drag(editor: &mut Editor) {
    editor.poser.drag_checkpoint = false;
    editor.poser.gesture = None;
    editor.poser.move_shift = None;
}
/// Where `bone` stands in `pose` (avatar frame).
fn place(rig: &Rig, pose: &SubjectPose, bone: usize) -> Vec3 {
    pose.matrices(rig, Mat4::IDENTITY)[bone].w_axis.truncate()
}
/// Where `bone` stands on the rest skeleton an export is written on, with
/// `turned` joints off their rest rotation.
fn exported_place(rig: &Rig, turned: &[(usize, Quat)], bone: usize) -> Vec3 {
    let mut rotations = rig.local_rot.clone();
    for (joint, rotation) in turned {
        rotations[*joint] = *rotation;
    }
    rig.world_with(&rotations, Vec3::ZERO, &rig.local_pos, &rig.scale)[bone]
        .w_axis
        .truncate()
}
#[test]
fn poser_with_also_bvh_an_edited_joint_shows_what_the_export_writes() {
    let (world, mut editor, left, _, played) = captured_animation();
    let rig = world.avatar_lib.rig.clone();
    let frame = Frame::new(&world).unwrap();
    let head = rig.names["mHead"];
    editor.poser.also_bvh = true;
    editor.select(left, &rig, &frame);
    editor.set_pose_side(Side::Left, &rig, &frame);
    // two frames of one drag: the second target still counts from the
    // captured rotation, as the handle's does
    let (first, second) = (Quat::from_rotation_z(0.1), Quat::from_rotation_z(0.2));
    drag_rotation(&mut editor, &world, left, &[played * first, played * second]);
    let session = &editor.poser.sessions[&world.agent_id];
    // the drag's turn, about the axis its ring shows, on the rest skeleton
    let turned = played * second * played.inverse() * rig.local_rot[left];
    assert!(
        near(session.pose.rotations[left], turned),
        "the joint shows the change on the rest skeleton, from the first frame to the last"
    );
    assert!(
        !near(session.pose.rotations[left], played * second),
        "and no longer the animation under it"
    );
    let authored = session.authored(&rig, frame.model).unwrap();
    for bone in 0..rig.len() {
        if session.edited(bone) {
            assert!(
                near(authored.rotations[bone], session.pose.rotations[bone]),
                "{}: on screen as exported",
                rig.canonical_names[bone]
            );
        }
    }
    assert!(!session.pose.shows_more_than_export(&rig));
    assert!(
        near(session.pose.rotations[head], Quat::from_rotation_x(0.8)),
        "a joint left alone keeps following the animation"
    );
    assert!(
        near(authored.rotations[head], rig.local_rot[head]),
        "and the export has nothing of it"
    );
    assert_eq!(session.undo.len(), 1, "one drag, one undo step");
    // the next drag starts from what is shown, and is the user's in full
    let third = turned * Quat::from_rotation_x(0.3);
    drag_rotation(&mut editor, &world, left, &[third]);
    let session = &editor.poser.sessions[&world.agent_id];
    assert!(near(session.pose.rotations[left], third));
    assert!(near(session.authored(&rig, frame.model).unwrap().rotations[left], third));
    // undo: the first drag's result, then the captured pose with its origin
    editor.step_history(&rig, false);
    assert!(near(editor.poser.sessions[&world.agent_id].pose.rotations[left], turned));
    editor.step_history(&rig, false);
    let session = &editor.poser.sessions[&world.agent_id];
    assert!(near(session.pose.rotations[left], played) && near(session.pose.origin[left], played));
    assert!(storage::native(&rig, &session.authored(&rig, frame.model).unwrap(), "Pose".into(), 4).is_err());
}
#[test]
fn poser_with_also_bvh_sliders_moves_and_operations_show_the_export_too() {
    let (world, mut editor, left, right, played) = captured_animation();
    let rig = world.avatar_lib.rig.clone();
    let frame = Frame::new(&world).unwrap();
    editor.poser.also_bvh = true;
    editor.select(left, &rig, &frame);
    editor.set_pose_side(Side::Left, &rig, &frame);
    editor.poser.transform = 0;
    // a slider dragged over three frames: the joint shows the export from
    // the first one, and its value stays what was set
    let start = editor.joint_value(&rig, &frame, left).unwrap();
    let mut set = start;
    for _ in 0..3 {
        set.x += 4.0;
        editor.apply_joint_value(&rig, &frame, left, set);
        let read = editor.joint_value(&rig, &frame, left).unwrap();
        assert!((read - set).length() < 1e-3, "the slider keeps its value: {read:?}");
        assert!(!editor.poser.sessions[&world.agent_id].pose.shows_more_than_export(&rig));
    }
    // the value is the change alone: the export writes it on the rest pose
    let dragged = Quat::from_euler(EulerRot::ZYX, set.z.to_radians(), set.y.to_radians(), set.x.to_radians());
    let shown = rig.local_rot[left] * dragged;
    editor.poser.drag_checkpoint = false;
    editor.poser.gesture = None;
    let session = &editor.poser.sessions[&world.agent_id];
    assert!(near(session.pose.rotations[left], shown));
    assert_eq!(session.undo.len(), 1);
    // Mirror hands the change over, shown as exported on the other side too
    editor.pose_operation(&rig, &frame, controls::Operation::Mirror);
    editor.pose_layers(&world);
    let session = &editor.poser.sessions[&world.agent_id];
    let mirrored = data::mirrored(&rig, shown, left, right);
    assert!(near(session.pose.rotations[right], mirrored));
    assert!(near(session.authored(&rig, frame.model).unwrap().rotations[right], mirrored));
    // Flip turns every joint over: the ones left alone still follow the
    // (flipped) animation, and the export still has nothing of them
    editor.pose_operation(&rig, &frame, controls::Operation::Flip);
    editor.pose_layers(&world);
    let session = &editor.poser.sessions[&world.agent_id];
    let head = rig.names["mHead"];
    assert!(!near(session.pose.rotations[head], rig.local_rot[head]));
    assert!(near(
        session.authored(&rig, frame.model).unwrap().rotations[head],
        rig.local_rot[head]
    ));
    // a reset gives the joint back to the animation
    editor.select(left, &rig, &frame);
    editor.pose_operation(&rig, &frame, controls::Operation::ResetJoint);
    editor.pose_layers(&world);
    let session = &editor.poser.sessions[&world.agent_id];
    assert!(near(session.pose.rotations[left], played) && near(session.pose.origin[left], played));
    assert!(near(
        session.authored(&rig, frame.model).unwrap().rotations[left],
        rig.local_rot[left]
    ));
}
/// Two rotations within a twentieth of a degree.
fn same(a: Quat, b: Quat) -> bool {
    a.dot(b).abs() > 0.999_999_9
}
/// With Also .bvh on, a joint turned by a handle shows what an export
/// writes from the drag's first step, and that holds the turn alone: the
/// same turn writes the same rotation whatever the animation gives the
/// joint. A ring of the joint's own axes turns the exported joint about
/// that axis; any other turn is the world's, given to the exported joint.
#[test]
fn poser_with_also_bvh_a_handle_turn_writes_nothing_of_the_joints_captured_rotation() {
    let animations = [
        Quat::from_euler(EulerRot::ZYX, 0.9, -0.4, 0.7),
        Quat::from_euler(EulerRot::ZYX, -0.3, 0.6, 0.2),
    ];
    for own_axis in [true, false] {
        let mut written = Vec::new();
        for played in animations {
            let (world, mut editor, left, right, _) =
                captured_with(&[("mElbowLeft", played), ("mElbowRight", Quat::from_rotation_z(-0.7))]);
            let rig = world.avatar_lib.rig.clone();
            let frame = Frame::new(&world).unwrap();
            editor.poser.also_bvh = true;
            editor.select(left, &rig, &frame);
            editor.set_pose_side(Side::Mirror, &rig, &frame);
            let session = &editor.poser.sessions[&world.agent_id];
            assert!(!session.pose.exports_in_full(&rig, left));
            let at = session.pose.positions[left];
            let parent = session.pose.matrices(&rig, frame.model)[rig.parent[left].unwrap()]
                .to_scale_rotation_translation()
                .1;
            // one drag over two frames: the handle turns the rotation the
            // drag found on the joint, further at each frame
            for angle in [0.5_f32, 0.8] {
                let (handle, expected) = if own_axis {
                    let turn = Quat::from_rotation_y(angle);
                    (played * turn, rig.local_rot[left] * turn)
                } else {
                    let turn = parent.inverse() * Quat::from_rotation_z(angle) * parent;
                    (turn * played, turn * rig.local_rot[left])
                };
                editor.poser.own_axis_turn = own_axis;
                editor.poser_transform(&rig, &frame, at, handle, true);
                let session = &editor.poser.sessions[&world.agent_id];
                assert!(session.pose.exports_in_full(&rig, left) && !session.pose.shows_more_than_export(&rig));
                assert!(
                    same(session.pose.rotations[left], expected),
                    "own axis {own_axis}, {angle}: {:?} for {expected:?}",
                    session.pose.rotations[left]
                );
                let authored = session.authored(&rig, frame.model).unwrap();
                assert!(same(authored.rotations[left], expected), "the export holds what is shown");
                // Mirror: the other elbow is the reflection of what is shown
                assert!(session.pose.exports_in_full(&rig, right));
                assert!(same(
                    session.pose.rotations[right],
                    data::mirrored(&rig, session.pose.rotations[left], left, right)
                ));
            }
            if own_axis {
                // the Rotation values read the turn
                editor.poser.transform = 0;
                let value = editor.joint_value(&rig, &frame, left).unwrap();
                assert!(
                    (value - Vec3::new(0.0, 0.8_f32.to_degrees(), 0.0)).abs().max_element() < 0.05,
                    "{value:?}"
                );
            }
            written.push(editor.poser.sessions[&world.agent_id].pose.rotations[left]);
        }
        assert!(same(written[0], written[1]), "own axis {own_axis}: {written:?}");
    }
}
/// The ball of the window turns about the camera's axes. With Also .bvh on
/// its first step gives the turn to the joint as an export writes it.
#[test]
fn poser_with_also_bvh_the_ball_writes_nothing_of_the_joints_captured_rotation() {
    let proj = Projector {
        view_proj: glam::camera::rh::proj::directx::perspective_infinite_reverse(0.8, 1.0, 0.05)
            * glam::camera::rh::view::look_to_mat4(Vec3::new(-3.0, -4.0, 2.0), Vec3::new(3.0, 4.0, -2.0).normalize(), Vec3::Z),
        width: 900.0,
        height: 900.0,
        ppp: 1.5,
    };
    let cam = crate::ik_edit::gizmo::camera(&proj).unwrap();
    let drag = egui::vec2(0.3, -0.2);
    let mut written = Vec::new();
    for played in [
        Quat::from_euler(EulerRot::ZYX, 0.9, -0.4, 0.7),
        Quat::from_euler(EulerRot::ZYX, -0.3, 0.6, 0.2),
    ] {
        let (world, mut editor, left, _, _) = captured_with(&[("mElbowLeft", played)]);
        let rig = world.avatar_lib.rig.clone();
        let frame = Frame::new(&world).unwrap();
        editor.poser.also_bvh = true;
        editor.poser.transform = 0;
        editor.select(left, &rig, &frame);
        editor.set_pose_side(Side::Left, &rig, &frame);
        let pose = editor.poser.sessions[&world.agent_id].pose.clone();
        let parent = frame.joints[rig.parent[left].unwrap()].to_scale_rotation_translation().1;
        let q = controls::ball_turn(&rig, &pose, left, &cam, parent, drag, true);
        let (z, y, x) = q.to_euler(EulerRot::ZYX);
        editor.apply_joint_value(&rig, &frame, left, Vec3::new(x, y, z) * 180.0 / std::f32::consts::PI);
        let session = &editor.poser.sessions[&world.agent_id];
        assert!(session.pose.exports_in_full(&rig, left));
        let expected = trackball::rotate(&cam, parent, rig.local_rot[left], drag);
        assert!(same(session.pose.rotations[left], expected), "{:?}", session.pose.rotations[left]);
        written.push(session.pose.rotations[left]);
        // with the option off the ball turns the joint the animation holds
        let off = controls::ball_turn(&rig, &pose, left, &cam, parent, drag, false);
        assert!(same(played * off, trackball::rotate(&cam, parent, played, drag)));
    }
    assert!(same(written[0], written[1]), "{written:?}");
}
/// What a drag aims at was read on the pose it began on. Once another pose
/// took that one's place under it (an undo), the drag ends: its next steps
/// change nothing, with the option on or off.
#[test]
fn poser_a_drag_ends_once_another_pose_took_the_place_of_its_own() {
    for also_bvh in [false, true] {
        let (world, mut editor, left, _, played) = captured_animation();
        let rig = world.avatar_lib.rig.clone();
        let frame = Frame::new(&world).unwrap();
        editor.select(left, &rig, &frame);
        editor.set_pose_side(Side::Left, &rig, &frame);
        // the T-pose, then the animation again: the history holds a pose
        // whose elbow an export writes in full
        editor.pose_operation(&rig, &frame, controls::Operation::TPose);
        editor.pose_operation(&rig, &frame, controls::Operation::ResetAll);
        end_drag(&mut editor);
        editor.poser.also_bvh = also_bvh;
        editor.select(left, &rig, &frame);
        let session = &editor.poser.sessions[&world.agent_id];
        assert!(!session.pose.exports_in_full(&rig, left), "the elbow follows the animation again");
        let at = session.pose.positions[left];
        let wrist = place(&rig, &session.pose, rig.names["mWristLeft"]);
        // a handle's drag begins on that elbow
        editor.poser_transform(&rig, &frame, at, played * Quat::from_rotation_y(0.2), true);
        // two undo steps under the drag: the T-pose is back
        editor.step_history(&rig, false);
        editor.step_history(&rig, false);
        let before = editor.poser.sessions[&world.agent_id].pose.clone();
        assert!(before.exports_in_full(&rig, left) && near(before.rotations[left], rig.local_rot[left]));
        // the drag's next steps: a turn, then a place, both read on the
        // animation's arm
        editor.poser_transform(&rig, &frame, at, played * Quat::from_rotation_y(0.3), true);
        assert!(
            *editor.poser.sessions[&world.agent_id].pose == *before,
            "bvh {also_bvh}: the turn is dropped"
        );
        editor.position = wrist + Vec3::new(0.0, 0.02, 0.0);
        assert!(editor.commit_poser_manipulation(&rig, &frame, false));
        assert!(
            *editor.poser.sessions[&world.agent_id].pose == *before,
            "bvh {also_bvh}: the move is dropped"
        );
        // the next drag edits again
        end_drag(&mut editor);
        editor.poser_transform(&rig, &frame, at, rig.local_rot[left] * Quat::from_rotation_y(0.3), true);
        assert!(*editor.poser.sessions[&world.agent_id].pose != *before);
    }
}
#[test]
fn poser_with_also_bvh_a_moved_joint_starts_from_the_exported_pose() {
    let (world, mut editor, left, _, played) = captured_animation();
    let rig = world.avatar_lib.rig.clone();
    let frame = Frame::new(&world).unwrap();
    editor.poser.also_bvh = true;
    let (wrist, shoulder) = (rig.names["mWristLeft"], rig.names["mShoulderLeft"]);
    editor.select(wrist, &rig, &frame);
    editor.set_pose_side(Side::Left, &rig, &frame);
    let session = &editor.poser.sessions[&world.agent_id];
    // the wrist on the animation, and with its arm as an export starts
    // from: at rest
    let captured = place(&rig, &session.pose, wrist);
    let mut rest = (*session.base).clone();
    rest.rotations[left] = rig.local_rot[left];
    let (released, toward) = (place(&rig, &rest, wrist), place(&rig, &rest, shoulder));
    assert!(captured.distance(released) > 0.1, "the animation holds the wrist away from there");
    let exported_rest = exported_place(&rig, &[], wrist);
    let exported_captured = exported_place(&rig, &[(left, played)], wrist);
    // dragged toward the shoulder, within reach, over three frames
    let along = (toward - released).normalize() * 0.03;
    for step in 1..=3 {
        let offset = along * step as f32;
        // a handle gives its place from where the joint stood when the
        // drag began
        editor.position = captured + offset;
        assert!(editor.commit_poser_manipulation(&rig, &frame, false));
        let session = &editor.poser.sessions[&world.agent_id];
        assert!(!session.pose.shows_more_than_export(&rig), "step {step}");
        for joint in [shoulder, left, wrist] {
            assert!(
                session.pose.exports_in_full(&rig, joint),
                "step {step}: {} shows what the export writes",
                rig.canonical_names[joint]
            );
        }
        let reached = place(&rig, &session.pose, wrist);
        assert!(
            reached.distance(released + offset) < 0.005,
            "step {step}: the wrist is {reached:?}, the drag's offset from the exported pose is {:?}",
            released + offset
        );
        let authored = session.authored(&rig, frame.model).unwrap();
        let exported = place(&rig, &authored, wrist);
        assert!(
            exported.distance(exported_rest + offset) < 0.005,
            "step {step}: the export holds the same move"
        );
        assert!(
            exported.distance(exported_captured + offset) > 0.1,
            "step {step}: and not a move from where the animation held the wrist"
        );
        assert!(!near(authored.rotations[left], played));
        for bone in 0..rig.len() {
            if session.edited(bone) {
                assert!(
                    near(authored.rotations[bone], session.pose.rotations[bone]),
                    "{}",
                    rig.canonical_names[bone]
                );
            }
        }
    }
    assert_eq!(editor.poser.sessions[&world.agent_id].undo.len(), 1, "one drag, one undo step");
    end_drag(&mut editor);
    // the next drag starts on what is shown: the chain has nothing left to
    // jump from, and the joint follows the pointer
    let at = place(&rig, &editor.poser.sessions[&world.agent_id].pose, wrist);
    let target = at + (toward - at).normalize() * 0.02;
    editor.position = target;
    assert!(editor.commit_poser_manipulation(&rig, &frame, false));
    end_drag(&mut editor);
    let session = &editor.poser.sessions[&world.agent_id];
    assert!(place(&rig, &session.pose, wrist).distance(target) < 0.005);
    // the Position values count from the exported pose too: zero is the
    // wrist's place with the arm at rest
    editor.poser.transform = 1;
    editor.apply_joint_value(&rig, &frame, wrist, Vec3::ZERO);
    end_drag(&mut editor);
    let session = &editor.poser.sessions[&world.agent_id];
    assert!(place(&rig, &session.pose, wrist).distance(released) < 0.005);
    let exported = place(&rig, &session.authored(&rig, frame.model).unwrap(), wrist);
    assert!(exported.distance(exported_rest) < 0.005);
    assert!(exported.distance(exported_captured) > 0.1);
    assert!(editor.joint_value(&rig, &frame, wrist).unwrap().length() < 0.005);
}
#[test]
fn poser_with_also_bvh_a_joint_moved_alone_releases_nothing() {
    let (world, mut editor, left, _, played) = captured_animation();
    let rig = world.avatar_lib.rig.clone();
    let frame = Frame::new(&world).unwrap();
    editor.poser.also_bvh = true;
    editor.poser.move_joint_only = true;
    let wrist = rig.names["mWristLeft"];
    editor.select(wrist, &rig, &frame);
    editor.set_pose_side(Side::Left, &rig, &frame);
    let captured = place(&rig, &editor.poser.sessions[&world.agent_id].pose, wrist);
    let target = captured + Vec3::new(0.0, 0.02, 0.03);
    editor.position = target;
    assert!(editor.commit_poser_manipulation(&rig, &frame, false));
    end_drag(&mut editor);
    let session = &editor.poser.sessions[&world.agent_id];
    // it bends no joint: the arm keeps following the animation, and the
    // export holds the wrist's own offset only
    assert!(near(session.pose.rotations[left], played) && near(session.pose.origin[left], played));
    assert!(place(&rig, &session.pose, wrist).distance(target) < 1e-4);
    let authored = session.authored(&rig, frame.model).unwrap();
    assert!(near(authored.rotations[left], rig.local_rot[left]));
}
#[test]
fn poser_with_also_bvh_joints_moved_together_start_from_the_exported_pose() {
    // the wrist and the elbow moved together: their chains share the elbow
    // and the shoulder, named twice, and the move still begins on the pose
    // an export writes
    let (world, mut editor, left, _, played) = captured_animation();
    let rig = world.avatar_lib.rig.clone();
    let frame = Frame::new(&world).unwrap();
    let mut twice = (*editor.poser.sessions[&world.agent_id].pose).clone();
    assert!(
        twice.release_joints(&rig, &[left, left]),
        "a joint named twice still counts as shown"
    );
    assert!(twice.exports_in_full(&rig, left));
    editor.poser.also_bvh = true;
    let (wrist, shoulder) = (rig.names["mWristLeft"], rig.names["mShoulderLeft"]);
    editor.select(wrist, &rig, &frame);
    editor.set_pose_side(Side::Left, &rig, &frame);
    editor.click_pose_bone(left, &rig, &frame, true);
    assert_eq!(editor.followers(), vec![left]);
    let session = &editor.poser.sessions[&world.agent_id];
    let captured = place(&rig, &session.pose, wrist);
    let mut rest = (*session.base).clone();
    rest.rotations[left] = rig.local_rot[left];
    let (released, toward) = (place(&rig, &rest, wrist), place(&rig, &rest, shoulder));
    let exported_captured = exported_place(&rig, &[(left, played)], wrist);
    let offset = (toward - released).normalize() * 0.03;
    editor.position = captured + offset;
    assert!(editor.commit_poser_manipulation(&rig, &frame, false));
    assert!(
        editor.poser_move_shift().distance(released - captured) < 1e-4,
        "the move began where the export holds the wrist"
    );
    end_drag(&mut editor);
    let session = &editor.poser.sessions[&world.agent_id];
    assert!(!session.pose.shows_more_than_export(&rig));
    assert!(session.pose.exports_in_full(&rig, left));
    let exported = place(&rig, &session.authored(&rig, frame.model).unwrap(), wrist);
    assert!(
        exported.distance(exported_captured + offset) > 0.1,
        "and not where the animation held it"
    );
}
#[test]
fn poser_a_marker_drag_that_turns_after_moving_keeps_the_move() {
    // Ctrl held on a marker in the middle of its drag: the move becomes a
    // turn, which begins on the pose the move left
    let (world, mut editor, ..) = captured_animation();
    let rig = world.avatar_lib.rig.clone();
    let frame = Frame::new(&world).unwrap();
    editor.poser.also_bvh = true;
    editor.poser.move_joint_only = true;
    let wrist = rig.names["mWristLeft"];
    editor.select(wrist, &rig, &frame);
    editor.set_pose_side(Side::Left, &rig, &frame);
    let session = &editor.poser.sessions[&world.agent_id];
    let target = place(&rig, &session.pose, wrist) + Vec3::new(0.0, 0.02, 0.03);
    let (at, before) = (session.base.positions[wrist], session.pose.rotations[wrist]);
    editor.position = target;
    assert!(editor.commit_poser_manipulation(&rig, &frame, false));
    editor.poser_transform(&rig, &frame, at, before * Quat::from_rotation_z(0.3), true);
    let session = &editor.poser.sessions[&world.agent_id];
    assert!(
        place(&rig, &session.pose, wrist).distance(target) < 1e-4,
        "the wrist stays where it was moved"
    );
    assert!(!near(session.pose.rotations[wrist], before), "and is turned there");
    assert_eq!(session.undo.len(), 1, "one drag, one undo step");
    // and back to a move: it goes on from the turned wrist
    let further = target + Vec3::new(0.0, 0.0, 0.02);
    let turned = session.pose.rotations[wrist];
    editor.position = further;
    assert!(editor.commit_poser_manipulation(&rig, &frame, false));
    end_drag(&mut editor);
    let session = &editor.poser.sessions[&world.agent_id];
    assert!(place(&rig, &session.pose, wrist).distance(further) < 1e-4);
    assert!(near(session.pose.rotations[wrist], turned));
}
#[test]
fn poser_with_also_bvh_undo_passes_every_step_that_shows_the_same_pose() {
    let (world, mut editor, left, _, played) = captured_with(&[("mElbowRight", Quat::from_rotation_z(-0.7))]);
    let rig = world.avatar_lib.rig.clone();
    let frame = Frame::new(&world).unwrap();
    editor.poser.also_bvh = true;
    editor.select(left, &rig, &frame);
    editor.set_pose_side(Side::Left, &rig, &frame);
    drag_rotation(&mut editor, &world, left, &[played * Quat::from_rotation_z(0.2)]);
    // two locks the window refuses: the right arm still follows the
    // animation. Each left a step that shows the pose already on screen
    editor.select(rig.names["mWristRight"], &rig, &frame);
    for _ in 0..2 {
        editor.pose_operation(&rig, &frame, controls::Operation::WorldLock);
        assert!(editor.poser.sessions[&world.agent_id].pose.locks.is_empty());
    }
    assert_eq!(editor.poser.sessions[&world.agent_id].undo.len(), 3);
    // one undo takes the turn back, one redo brings it again
    editor.step_history(&rig, false);
    let session = &editor.poser.sessions[&world.agent_id];
    assert!(near(session.pose.rotations[left], played) && near(session.pose.origin[left], played));
    editor.step_history(&rig, true);
    let session = &editor.poser.sessions[&world.agent_id];
    assert!(!near(session.pose.rotations[left], played));
    assert!(session.pose.exports_in_full(&rig, left));
}
#[test]
fn poser_a_refused_lock_names_the_joints_that_still_follow_the_animation() {
    // the animation turns the chest: a shoulder's lock bends up to it, and a
    // move of the shoulder stops at the collar
    let (world, mut editor, ..) = captured_with(&[("mChest", Quat::from_rotation_z(0.3))]);
    let rig = world.avatar_lib.rig.clone();
    let frame = Frame::new(&world).unwrap();
    editor.poser.also_bvh = true;
    let (shoulder, chest) = (rig.names["mShoulderLeft"], rig.names["mChest"]);
    let turned = editor.poser.sessions[&world.agent_id].pose.rotations[chest];
    assert_eq!(
        editor.poser.sessions[&world.agent_id].pose.lock_holders(&rig, shoulder),
        vec![chest]
    );
    editor.select(shoulder, &rig, &frame);
    editor.pose_operation(&rig, &frame, controls::Operation::WorldLock);
    assert!(editor.poser.sessions[&world.agent_id].pose.locks.is_empty());
    let name = bones::sided_label(&rig.canonical_names[chest]);
    assert_eq!(
        name,
        bones::label(&rig.canonical_names[chest]),
        "a joint without a side keeps its label"
    );
    let notice = aurora_i18n::tr!("poser-lock-needs-export", joints = name.as_str()).to_string();
    assert_eq!(editor.poser.storage.message.as_deref(), Some(notice.as_str()));
    // once the chest is turned, it shows what the export writes and the
    // lock takes
    editor.poser.storage.message = None;
    editor.select(chest, &rig, &frame);
    drag_rotation(&mut editor, &world, chest, &[turned * Quat::from_rotation_z(0.1)]);
    editor.select(shoulder, &rig, &frame);
    editor.pose_operation(&rig, &frame, controls::Operation::WorldLock);
    assert!(editor.poser.sessions[&world.agent_id].pose.locks.contains_key(&shoulder));
    assert!(editor.poser.storage.message.is_none());
    // both wrists asked together, each elbow bent by the animation: each is
    // named with its side
    let (world, mut editor, left, right, _) = captured_with(&[("mElbowRight", Quat::from_rotation_z(-0.7))]);
    let frame = Frame::new(&world).unwrap();
    editor.poser.also_bvh = true;
    editor.select(rig.names["mWristLeft"], &rig, &frame);
    editor.click_pose_bone(rig.names["mWristRight"], &rig, &frame, true);
    editor.pose_operation(&rig, &frame, controls::Operation::WorldLock);
    let both = [left, right].map(|b| bones::sided_label(&rig.canonical_names[b])).join(", ");
    let notice = aurora_i18n::tr!("poser-lock-needs-export", joints = both.as_str()).to_string();
    assert_eq!(editor.poser.storage.message.as_deref(), Some(notice.as_str()));
    assert!(both.contains(aurora_i18n::text("poser-side-word-left")) && both.contains(aurora_i18n::text("poser-side-word-right")));
}
#[test]
fn a_press_right_after_a_release_begins_a_drag_of_its_own() {
    // nothing held: what the last drag kept goes
    assert!(overlay::drag_state_ends(false, false, false));
    // held, and the frame of the release, whose last step still reads it
    assert!(!overlay::drag_state_ends(true, false, false));
    assert!(!overlay::drag_state_ends(false, false, true));
    // a press, with no idle frame since the release or in the same frame
    assert!(overlay::drag_state_ends(true, true, false));
    assert!(overlay::drag_state_ends(true, true, true));
}
#[test]
fn poser_values_of_a_joint_exported_in_full_count_from_the_rest_pose() {
    let (world, mut editor, left, _, played) = captured_animation();
    let rig = world.avatar_lib.rig.clone();
    let frame = Frame::new(&world).unwrap();
    let wrist = rig.names["mWristLeft"];
    let exported_captured = exported_place(&rig, &[(left, played)], wrist);
    assert!(exported_captured.distance(exported_place(&rig, &[], wrist)) > 0.1);
    // a joint still on the animation counts its change from it
    editor.select(left, &rig, &frame);
    editor.set_pose_side(Side::Left, &rig, &frame);
    editor.poser.transform = 0;
    assert!(editor.joint_value(&rig, &frame, left).unwrap().length() < 0.01);
    editor.apply_joint_value(&rig, &frame, left, Vec3::new(0.0, 0.0, 20.0));
    end_drag(&mut editor);
    let session = &editor.poser.sessions[&world.agent_id];
    let change = Quat::from_rotation_z(20f32.to_radians());
    assert!(near(session.pose.rotations[left], played * change));
    assert!(near(
        session.authored(&rig, frame.model).unwrap().rotations[left],
        rig.local_rot[left] * change
    ));
    // T-pose: the whole pose exports in full, and nothing has changed yet
    editor.pose_operation(&rig, &frame, controls::Operation::TPose);
    for (transform, bone, small) in [(0, left, 0.01), (1, wrist, 1e-4)] {
        editor.select(bone, &rig, &frame);
        editor.poser.transform = transform;
        let read = editor.joint_value(&rig, &frame, bone).unwrap();
        assert!(read.length() < small, "{}: {read:?}", rig.canonical_names[bone]);
        // zero leaves the joint where T-pose put it
        editor.apply_joint_value(&rig, &frame, bone, Vec3::ZERO);
        end_drag(&mut editor);
        let session = &editor.poser.sessions[&world.agent_id];
        assert!(near(session.pose.rotations[left], rig.local_rot[left]));
        let authored = session.authored(&rig, frame.model).unwrap();
        assert!(near(authored.rotations[left], rig.local_rot[left]));
        assert!(place(&rig, &authored, wrist).distance(exported_captured) > 0.1);
    }
}
#[test]
fn poser_rotation_and_position_values_show_nothing_of_the_animation() {
    let (world, mut editor, left, _, played) = captured_animation();
    let rig = world.avatar_lib.rig.clone();
    let frame = Frame::new(&world).unwrap();
    let wrist = rig.names["mWristLeft"];
    assert!(played.angle_between(rig.local_rot[left]) > 0.3, "the animation bends the joint");
    editor.set_pose_side(Side::Left, &rig, &frame);
    // an untouched joint reads zero whatever the animation gives it, with
    // the Values choice (kept for Scale) on either side
    for delta in [false, true] {
        editor.poser.delta = delta;
        for (transform, bone) in [(0, left), (1, wrist)] {
            editor.select(bone, &rig, &frame);
            editor.poser.transform = transform;
            let read = editor.joint_value(&rig, &frame, bone).unwrap();
            assert!(read.length() < 1e-3, "{}: {read:?}", rig.canonical_names[bone]);
        }
    }
    // a value set is the change alone, on the pose and in the export
    editor.poser.delta = false;
    editor.select(left, &rig, &frame);
    editor.poser.transform = 0;
    let set = Vec3::new(0.0, 0.0, 20.0);
    editor.apply_joint_value(&rig, &frame, left, set);
    end_drag(&mut editor);
    let read = editor.joint_value(&rig, &frame, left).unwrap();
    assert!((read - set).length() < 1e-2, "{read:?}");
    let change = Quat::from_rotation_z(20f32.to_radians());
    let session = &editor.poser.sessions[&world.agent_id];
    assert!(near(session.pose.rotations[left], played * change));
    assert!(near(
        session.authored(&rig, frame.model).unwrap().rotations[left],
        rig.local_rot[left] * change
    ));
}
#[test]
fn poser_values_after_a_hand_preset_count_from_the_straight_finger() {
    let bent = Quat::from_euler(EulerRot::ZYX, 0.5, 0.6, 0.4);
    let (world, mut editor, ..) = captured_with(&[("mHandIndex1Left", bent), ("mHandIndex2Left", bent)]);
    let rig = world.avatar_lib.rig.clone();
    let frame = Frame::new(&world).unwrap();
    let (first, second, tip) = (
        rig.names["mHandIndex1Left"],
        rig.names["mHandIndex2Left"],
        rig.names["mHandIndex3Left"],
    );
    let exported_straight = exported_place(&rig, &[], tip);
    let exported_captured = exported_place(&rig, &[(first, bent), (second, bent)], tip);
    assert!(exported_captured.distance(exported_straight) > 0.01);
    editor.hand_preset(&rig, Some(true));
    assert!(editor.poser.sessions[&world.agent_id].pose.exports_in_full(&rig, first));
    editor.select(tip, &rig, &frame);
    editor.set_pose_side(Side::Left, &rig, &frame);
    editor.poser.transform = 1;
    editor.apply_joint_value(&rig, &frame, tip, Vec3::ZERO);
    end_drag(&mut editor);
    let session = &editor.poser.sessions[&world.agent_id];
    let exported = place(&rig, &session.authored(&rig, frame.model).unwrap(), tip);
    assert!(
        exported.distance(exported_straight) < 0.003,
        "zero is the fingertip of the straight finger: {exported:?}"
    );
    assert!(exported.distance(exported_captured) > 0.01);
}
#[test]
fn poser_a_world_lock_holds_only_a_chain_that_shows_the_export() {
    // Also .bvh on: a joint whose chain still follows the animation cannot
    // be locked, and the window says why
    let (world, mut editor, left, _, _) = captured_animation();
    let rig = world.avatar_lib.rig.clone();
    let frame = Frame::new(&world).unwrap();
    editor.poser.also_bvh = true;
    let wrist = rig.names["mWristLeft"];
    editor.select(wrist, &rig, &frame);
    editor.pose_operation(&rig, &frame, controls::Operation::WorldLock);
    assert!(editor.poser.sessions[&world.agent_id].pose.locks.is_empty());
    // the window names the joint to turn first: the elbow the animation bends
    let elbow = bones::sided_label(&rig.canonical_names[left]);
    assert!(elbow.contains(aurora_i18n::text("poser-side-word-left")), "with its side");
    let notice = aurora_i18n::tr!("poser-lock-needs-export", joints = elbow.as_str()).to_string();
    assert_eq!(editor.poser.storage.message.as_deref(), Some(notice.as_str()));
    assert!(notice.contains(&elbow));
    // once the whole pose exports in full the lock takes, and an edit of
    // its chain keeps it
    editor.poser.storage.message = None;
    editor.pose_operation(&rig, &frame, controls::Operation::TPose);
    editor.pose_operation(&rig, &frame, controls::Operation::WorldLock);
    assert!(editor.poser.storage.message.is_none());
    editor.select(left, &rig, &frame);
    editor.set_pose_side(Side::Left, &rig, &frame);
    drag_rotation(&mut editor, &world, left, &[rig.local_rot[left] * Quat::from_rotation_z(0.2)]);
    editor.pose_layers(&world);
    assert!(editor.poser.sessions[&world.agent_id].pose.locks.contains_key(&wrist));

    // Also .bvh off: both wrists locked where the animation holds them, and
    // an edit keeps them, as before
    let bent = Quat::from_rotation_z(-0.7);
    let (world, mut editor, left, _, played) = captured_with(&[("mElbowRight", bent)]);
    let rig = world.avatar_lib.rig.clone();
    let frame = Frame::new(&world).unwrap();
    let (wrist, other) = (rig.names["mWristLeft"], rig.names["mWristRight"]);
    for bone in [wrist, other] {
        editor.select(bone, &rig, &frame);
        editor.pose_operation(&rig, &frame, controls::Operation::WorldLock);
    }
    editor.select(left, &rig, &frame);
    editor.set_pose_side(Side::Left, &rig, &frame);
    drag_rotation(&mut editor, &world, left, &[played * Quat::from_rotation_z(0.2)]);
    editor.pose_layers(&world);
    let locks = &editor.poser.sessions[&world.agent_id].pose.locks;
    assert!(locks.contains_key(&wrist) && locks.contains_key(&other));
    // Upload as animation shows the export in one step: the locks go, the
    // one of the arm left on the animation too, and the export does not
    // hold the wrist where it was locked
    assert!(editor.show_export(&rig));
    let session = &editor.poser.sessions[&world.agent_id];
    assert!(session.pose.locks.is_empty());
    let authored = session.authored(&rig, frame.model).unwrap();
    assert!(near(authored.rotations[left], session.pose.rotations[left]));
    assert!(place(&rig, &authored, wrist).distance(exported_place(&rig, &[(left, played)], wrist)) > 0.1);
    // a lock alone on a chain that follows the animation is shown as
    // exported too: it goes at the click
    let (world, mut editor, ..) = captured_animation();
    let frame = Frame::new(&world).unwrap();
    editor.select(wrist, &rig, &frame);
    editor.pose_operation(&rig, &frame, controls::Operation::WorldLock);
    assert!(editor.show_export(&rig));
    assert!(editor.poser.sessions[&world.agent_id].pose.locks.is_empty());
}
#[test]
fn poser_a_world_lock_goes_when_mirror_makes_its_chain_export_in_full() {
    let (world, mut editor, left, right, played) = captured_with(&[("mElbowRight", Quat::from_rotation_z(-0.7))]);
    let rig = world.avatar_lib.rig.clone();
    let frame = Frame::new(&world).unwrap();
    // the left joint shown as exported, then the option off again
    editor.poser.also_bvh = true;
    editor.select(left, &rig, &frame);
    editor.set_pose_side(Side::Left, &rig, &frame);
    drag_rotation(&mut editor, &world, left, &[played * Quat::from_rotation_z(0.2)]);
    editor.pose_layers(&world);
    editor.poser.also_bvh = false;
    editor.pose_layers(&world);
    let pose = &editor.poser.sessions[&world.agent_id].pose;
    assert!(pose.exports_in_full(&rig, left) && !pose.exports_in_full(&rig, right));
    // the other wrist locked where the animation holds it
    let other = rig.names["mWristRight"];
    editor.select(other, &rig, &frame);
    editor.pose_operation(&rig, &frame, controls::Operation::WorldLock);
    assert!(editor.poser.sessions[&world.agent_id].pose.locks.contains_key(&other));
    // Mirror hands the left joint over: its counterpart exports in full
    // from here on, and its chain is not bent back to the locked place
    editor.select(left, &rig, &frame);
    editor.pose_operation(&rig, &frame, controls::Operation::Mirror);
    let session = &editor.poser.sessions[&world.agent_id];
    assert!(session.pose.exports_in_full(&rig, right));
    assert!(!session.pose.locks.contains_key(&other));
    // a mirrored edit does the same
    editor.select(other, &rig, &frame);
    editor.pose_operation(&rig, &frame, controls::Operation::ResetJoint);
    editor.select(right, &rig, &frame);
    editor.pose_operation(&rig, &frame, controls::Operation::ResetJoint);
    editor.select(other, &rig, &frame);
    editor.pose_operation(&rig, &frame, controls::Operation::WorldLock);
    assert!(editor.poser.sessions[&world.agent_id].pose.locks.contains_key(&other));
    editor.select(left, &rig, &frame);
    editor.set_pose_side(Side::Mirror, &rig, &frame);
    editor.poser.transform = 0;
    editor.apply_joint_value(&rig, &frame, left, Vec3::new(0.0, 0.0, 25.0));
    end_drag(&mut editor);
    let session = &editor.poser.sessions[&world.agent_id];
    assert!(session.pose.exports_in_full(&rig, right));
    assert!(!session.pose.locks.contains_key(&other));
}
#[test]
fn poser_turning_also_bvh_on_shows_the_joints_already_changed_as_exported() {
    let (world, mut editor, left, _, played) = captured_animation();
    let rig = world.avatar_lib.rig.clone();
    let frame = Frame::new(&world).unwrap();
    let change = Quat::from_rotation_z(0.2);
    // posed with the option off: the screen keeps the animation under it
    editor.select(left, &rig, &frame);
    editor.set_pose_side(Side::Left, &rig, &frame);
    drag_rotation(&mut editor, &world, left, &[played * change]);
    editor.pose_layers(&world);
    let session = &editor.poser.sessions[&world.agent_id];
    assert!(
        near(session.pose.rotations[left], played * change),
        "nothing changes while the option is off"
    );
    let exported = session.authored(&rig, frame.model).unwrap();
    assert!(near(exported.rotations[left], rig.local_rot[left] * change));
    assert!(editor.poser.storage.message.is_none());
    // ticked: the same export, now on screen, as one undo step
    editor.poser.also_bvh = true;
    editor.pose_layers(&world);
    editor.pose_layers(&world);
    let session = &editor.poser.sessions[&world.agent_id];
    assert!(near(session.pose.rotations[left], rig.local_rot[left] * change));
    let after = session.authored(&rig, frame.model).unwrap();
    assert!(
        (0..rig.len()).all(|b| near(after.rotations[b], exported.rotations[b])),
        "the export itself is the same"
    );
    assert_eq!(session.undo.len(), 2, "the drag, then the option");
    assert!(editor.poser.storage.message.is_some(), "and the window says what happened");
    // undo with the option still on: back to the captured pose in one step,
    // not to the same pose shown again
    editor.step_history(&rig, false);
    editor.pose_layers(&world);
    let session = &editor.poser.sessions[&world.agent_id];
    assert!(near(session.pose.rotations[left], played) && near(session.pose.origin[left], played));
    // unticked, redo brings back the pose as it was posed on the animation
    editor.poser.also_bvh = false;
    editor.step_history(&rig, true);
    editor.pose_layers(&world);
    let session = &editor.poser.sessions[&world.agent_id];
    assert!(near(session.pose.rotations[left], played * change) && near(session.pose.origin[left], played));
}
#[test]
fn poser_upload_as_animation_shows_the_pose_it_uploads() {
    let (world, mut editor, left, _, played) = captured_animation();
    let rig = world.avatar_lib.rig.clone();
    let frame = Frame::new(&world).unwrap();
    let change = Quat::from_rotation_z(0.2);
    editor.select(left, &rig, &frame);
    editor.set_pose_side(Side::Left, &rig, &frame);
    drag_rotation(&mut editor, &world, left, &[played * change]);
    let session = &editor.poser.sessions[&world.agent_id];
    assert!(near(session.pose.rotations[left], played * change));
    let before = storage::native(&rig, &session.authored(&rig, frame.model).unwrap(), "Pose".into(), 4).unwrap();
    editor.import_pose(&rig, &frame);
    let session = &editor.poser.sessions[&world.agent_id];
    assert!(
        near(session.pose.rotations[left], rig.local_rot[left] * change),
        "the screen shows the uploaded pose"
    );
    assert!(
        matches!(editor.poser.storage.job, Some(storage::Job::Import(..))),
        "and the upload still starts"
    );
    assert!(editor.poser.storage.message.is_some());
    let after = storage::native(&rig, &session.authored(&rig, frame.model).unwrap(), "Pose".into(), 4).unwrap();
    assert_eq!(before.animation.joints.len(), after.animation.joints.len());
    for (a, b) in before.animation.joints.iter().zip(&after.animation.joints) {
        assert_eq!(a.joint_name, b.joint_name);
        assert!(
            near(a.rot_keys[0].rotation, b.rot_keys[0].rotation),
            "the upload itself is the same"
        );
    }
    // one undo step brings the view on the animation back
    assert_eq!(session.undo.len(), 2);
    editor.step_history(&rig, false);
    let session = &editor.poser.sessions[&world.agent_id];
    assert!(near(session.pose.rotations[left], played * change) && near(session.pose.origin[left], played));
    // nothing to show again once the pose is the export: no step, no notice
    let (world, mut editor, _, _, _) = captured_animation();
    editor.import_pose(&rig, &frame);
    assert!(editor.poser.sessions[&world.agent_id].undo.is_empty());
}
#[test]
fn poser_save_names_the_bvh_it_wrote() {
    let pose = std::path::Path::new("poses").join("Portrait.aurora-pose.json");
    assert!(storage::saved_message(&pose, true).contains("Portrait.bvh"));
    let alone = storage::saved_message(&pose, false);
    assert!(alone.contains("Portrait.aurora-pose.json") && !alone.contains(".bvh"));
}
#[test]
fn poser_t_pose_makes_the_whole_pose_the_users_until_undo_or_reset() {
    let (world, mut editor, left, _, played) = captured_animation();
    let rig = world.avatar_lib.rig.clone();
    let frame = Frame::new(&world).unwrap();
    editor.select(left, &rig, &frame);
    editor.pose_operation(&rig, &frame, controls::Operation::TPose);
    let built = Quat::from_rotation_y(0.5);
    let session = editor.poser.sessions.get_mut(&world.agent_id).unwrap();
    session.checkpoint();
    Arc::make_mut(&mut session.pose).rotations[left] = built;
    let authored = session.authored(&rig, frame.model).unwrap();
    assert!(near(authored.rotations[left], built), "built from the T-pose, it exports in full");
    let document = document::Document::capture(&rig, session, "Built".into(), 4);
    let mut other = data::Session::new((*session.base).clone());
    assert!(document.apply(&rig, &mut other, document::LoadMode::All, Mat4::IDENTITY));
    assert!(near(other.pose.rotations[left], built), "a complete file reloads as it was");
    assert!(
        near(other.authored(&rig, frame.model).unwrap().rotations[left], built),
        "and stays the user's on the avatar it is loaded on"
    );
    session.history(false);
    session.history(false);
    assert!(near(session.pose.rotations[left], played));
    assert!(
        near(session.authored(&rig, frame.model).unwrap().rotations[left], rig.local_rot[left]),
        "undo restores the origin"
    );
    session.history(true);
    editor.pose_operation(&rig, &frame, controls::Operation::ResetJoint);
    let session = &editor.poser.sessions[&world.agent_id];
    assert!(near(session.pose.rotations[left], played));
    assert!(near(
        session.authored(&rig, frame.model).unwrap().rotations[left],
        rig.local_rot[left]
    ));
    editor.pose_operation(&rig, &frame, controls::Operation::ResetAll);
    assert!(near(editor.poser.sessions[&world.agent_id].pose.origin[left], played));
}
#[test]
fn poser_a_saved_change_applies_on_the_destinations_own_pose_and_older_files_still_load() {
    let (world, editor, left, _, played) = captured_animation();
    let rig = &world.avatar_lib.rig;
    let change = Quat::from_rotation_z(0.2);
    let mut session = editor.poser.sessions[&world.agent_id].clone();
    Arc::make_mut(&mut session.pose).rotations[left] = played * change;
    let document = document::Document::capture(rig, &session, "Change".into(), 4);
    let mut same = data::Session::new((*session.base).clone());
    assert!(document.apply(rig, &mut same, document::LoadMode::All, Mat4::IDENTITY));
    assert!(near(same.pose.rotations[left], played * change), "reloaded over the same pose");
    let older = br#"{"name":"mElbowLeft","rotation":[0.0,0.0,0.0,1.0],"translation":[0.0,0.0,0.0],"scale":[1.0,1.0,1.0],"locked":false}"#;
    let older: document::Joint = serde_json::from_slice(older).unwrap();
    assert_eq!(older.name, "mElbowLeft");
}
#[test]
fn poser_title_eye_hides_and_shows_the_markers_and_gizmos() {
    use crate::ui::widgets::elide_tests::Frames;
    let (world, mut editor) = selected_fixture();
    let frame = editor.editor_frame(&world).unwrap();
    let mut frames = Frames::new();
    let p = crate::theme::Theme::default().palette();
    // the full window's title (the compact one has its markers button in its
    // last row)
    editor.poser.window_override = Some(false);
    crate::ui::widgets::place_floater(&frames.ctx, "poser", egui::pos2(30.0, 30.0), egui::vec2(880.0, 760.0));
    assert!(editor.poser.markers);
    // the eye shows what is on screen: open, then struck through once hidden
    for (icon, after) in [("eye-filled", false), ("eye-off", true)] {
        for _ in 0..3 {
            frames.run(Vec::new(), |ui: &mut egui::Ui| editor.poser_ui(ui.ctx(), &p, &world, &frame));
        }
        let eye = frames
            .ctx
            .data(|d| d.get_temp::<egui::Rect>(egui::Id::unique(("floater_action", "poser", icon))))
            .unwrap_or_else(|| panic!("the title shows {icon}"))
            .center();
        frames.run(click(eye), |ui: &mut egui::Ui| editor.poser_ui(ui.ctx(), &p, &world, &frame));
        assert_eq!(editor.poser.markers, after, "{icon} toggles the settings' switch");
        assert!(!editor.poser.settings_open, "no detour through the settings");
    }
}

#[test]
fn hover_markers_follow_the_silhouette_with_a_wider_margin_to_leave() {
    use compact::{REVEAL_ENTER, REVEAL_LEAVE, markers_shown};
    assert!(markers_shown(false, None, false, false, false), "Always mode shows them");
    assert!(markers_shown(true, Some(5.0), false, false, false), "on the body");
    assert!(
        markers_shown(true, Some(-REVEAL_ENTER + 1.0), false, false, false),
        "just beside it"
    );
    let between = -(REVEAL_ENTER + REVEAL_LEAVE) / 2.0;
    assert!(!markers_shown(true, Some(between), false, false, false), "too far to come");
    assert!(
        markers_shown(true, Some(between), true, false, false),
        "but near enough to stay: no flicker at the edge"
    );
    assert!(
        !markers_shown(true, Some(-REVEAL_LEAVE - 1.0), true, false, false),
        "gone past the wider margin"
    );
    assert!(
        !markers_shown(true, Some(5.0), false, true, false),
        "a window over the avatar hides them"
    );
    assert!(!markers_shown(true, None, true, false, false), "pointer outside the viewer");
    assert!(
        markers_shown(true, Some(-500.0), false, false, true),
        "a drag that leaves keeps them"
    );
}

#[test]
fn a_click_picks_the_nearest_posed_avatar_under_the_pointer() {
    let (near, far) = (Uuid::from_u128(1), Uuid::from_u128(2));
    let near_area = compact::body_area([egui::pos2(100.0, 100.0), egui::pos2(140.0, 300.0)]).unwrap();
    let far_area = compact::body_area([egui::pos2(110.0, 120.0), egui::pos2(130.0, 220.0)]).unwrap();
    let others = [(far, far_area, 9.0), (near, near_area, 3.0)];
    assert_eq!(
        compact::clicked_subject(&others, egui::pos2(120.0, 150.0)),
        Some(near),
        "the nearer one in front"
    );
    assert_eq!(compact::clicked_subject(&others, egui::pos2(120.0, 290.0)), Some(near));
    assert_eq!(
        compact::clicked_subject(&others, egui::pos2(600.0, 150.0)),
        None,
        "the ground beside"
    );
    assert_eq!(compact::clicked_subject(&[], egui::pos2(120.0, 150.0)), None);
}

#[test]
fn a_click_beside_the_joints_unselects_and_the_pelvis_is_not_picked_again() {
    use crate::ui::widgets::elide_tests::Frames;
    let (world, mut editor) = selected_fixture();
    let rig = &world.avatar_lib.rig;
    let frame = editor.editor_frame(&world).unwrap();
    let proj = projector(frame.joints[rig.pelvis].w_axis.truncate());
    let at = |name: &str| proj.project(frame.joints[rig.names[name]].w_axis.truncate()).unwrap().0;
    let mut frames = Frames::new();
    crate::ui::widgets::minimize_floater(&frames.ctx, "poser");
    crate::ui::widgets::minimize_floater(&frames.ctx, "poser-compact");
    let p = crate::theme::Theme::default().palette();
    let mut click = |editor: &mut Editor, pointer: egui::Pos2| {
        let button = |pressed| egui::Event::PointerButton {
            pos: pointer,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        for events in [
            vec![egui::Event::PointerMoved(pointer)],
            vec![button(true)],
            vec![button(false)],
            vec![],
            vec![],
        ] {
            frames.run(events, |ui| editor.show(ui.ctx(), &p, &world, &proj));
        }
    };
    assert!(editor.selected.is_some());
    click(&mut editor, egui::pos2(790.0, 890.0));
    assert_eq!(editor.selected, None, "the ground beside unselects");
    assert!(editor.poser.unselected);
    click(&mut editor, egui::pos2(790.0, 880.0));
    assert_eq!(editor.selected, None, "the pelvis is not chosen again by itself");
    click(&mut editor, at("mKneeLeft"));
    assert_eq!(editor.selected, Some(rig.names["mKneeLeft"]), "a joint's marker selects it");
    assert!(!editor.poser.unselected);
}

#[test]
fn reset_joint_in_mirror_resets_both_sides_and_one_side_otherwise() {
    let (mut world, mut editor) = fixture();
    let rig = world.avatar_lib.rig.clone();
    let left = rig.names["mElbowLeft"];
    let right = rig.names["mElbowRight"];
    let bend_both = |world: &mut World, editor: &mut Editor| {
        let frame = Frame::new(world).unwrap();
        // a new drag: one whose pose an operation replaced does not go on
        end_drag(editor);
        editor.select(left, &rig, &frame);
        let base = editor.poser.sessions[&world.agent_id].pose.clone();
        editor.poser_transform(&rig, &frame, base.positions[left], Quat::from_rotation_z(0.6), true);
        render(world, editor);
        editor.pose_operation(&rig, &Frame::new(world).unwrap(), controls::Operation::Mirror);
        let session = &editor.poser.sessions[&world.agent_id];
        assert!(session.edited(left) && session.edited(right));
    };
    // Left: the reset leaves the right elbow as it is
    bend_both(&mut world, &mut editor);
    editor.poser.side = Side::Left;
    editor.pose_operation(&rig, &Frame::new(&world).unwrap(), controls::Operation::ResetJoint);
    let session = &editor.poser.sessions[&world.agent_id];
    assert!(!session.edited(left) && session.edited(right));
    // Mirror: both elbows go back (FSPoserAnimator::resetJoint)
    bend_both(&mut world, &mut editor);
    editor.poser.side = Side::Mirror;
    editor.select(left, &rig, &Frame::new(&world).unwrap());
    editor.pose_operation(&rig, &Frame::new(&world).unwrap(), controls::Operation::ResetJoint);
    let session = &editor.poser.sessions[&world.agent_id];
    assert!(!session.edited(left) && !session.edited(right));
}

#[test]
fn an_avatar_who_accepted_can_be_posed_by_a_click_before_any_menu_choice() {
    let (mut world, editor) = fixture();
    let peer = demo::poser::PEER;
    assert!(
        !editor.poseable_others(&world).contains(&peer),
        "not asked yet: a click only unselects"
    );
    let mut consent = std::mem::take(&mut world.poser_consent);
    consent.request(&world, peer, Instant::now());
    assert!(!editor.poseable_others(&world).contains(&peer), "asked, no answer yet");
    consent.demo_accept(&world, peer, std::time::Duration::ZERO);
    world.poser_consent = consent;
    assert!(editor.poseable_others(&world).contains(&peer), "accepted: a click poses them");
    assert!(
        !editor.poseable_others(&world).contains(&world.agent_id),
        "the subject itself is not listed"
    );
}

#[test]
fn another_groups_part_is_offered_only_when_clearly_nearer() {
    use world_hints::offered_joint;
    // joints 0 and 1 are Body, 2 Hands, 3 Physics (never offered)
    let groups = [0, 0, 2, 4];
    let offer = [true, true, true, false];
    let joints = [
        (0, egui::pos2(0.0, 0.0)),
        (1, egui::pos2(100.0, 0.0)),
        (2, egui::pos2(100.0, 40.0)),
        (3, egui::pos2(100.0, 41.0)),
    ];
    assert_eq!(
        offered_joint(&joints, &groups, &offer, 0, egui::pos2(100.0, 45.0)),
        Some(2),
        "on the hand: Hands"
    );
    assert_eq!(
        offered_joint(&joints, &groups, &offer, 0, egui::pos2(100.0, 22.0)),
        None,
        "between wrist and hand: Body keeps it"
    );
    assert_eq!(
        offered_joint(&joints, &groups, &offer, 2, egui::pos2(100.0, 45.0)),
        None,
        "already in Hands"
    );
    assert_eq!(
        offered_joint(&joints, &groups, &offer, 2, egui::pos2(2.0, 0.0)),
        Some(0),
        "from Hands, the body offers Body"
    );
    // a joint that may not be offered does not hide the current group's
    let none = [true, true, false, false];
    assert_eq!(offered_joint(&joints, &groups, &none, 0, egui::pos2(100.0, 45.0)), None);
}

#[test]
fn wings_and_tail_are_their_own_parts_offered_only_when_a_mesh_uses_them() {
    use world_hints::{TAIL, WINGS, offerable, part, part_key};
    let (world, _) = fixture();
    let rig = &world.avatar_lib.rig;
    let keys: Vec<usize> = rig.canonical_names.iter().map(|n| part_key(n)).collect();
    let wing = rig.names["mWing1Left"];
    let tail = rig.names["mTail1"];
    assert_eq!(keys[wing], WINGS);
    assert_eq!(keys[tail], TAIL);
    let wings = part(&rig.parent, &keys, wing);
    assert!(!wings.contains(&tail), "the tail is apart from the wings");
    assert!(wings.iter().all(|j| keys[*j] == WINGS));
    assert!(part(&rig.parent, &keys, tail).iter().all(|j| keys[*j] == TAIL));
    assert!(
        !offerable(WINGS, false) && offerable(WINGS, true),
        "wings only when a mesh uses them"
    );
    assert!(!offerable(TAIL, false) && offerable(TAIL, true));
    let hind = keys[rig.names["mHindLimb1Left"]];
    assert!(!offerable(hind, true), "the hind limbs lie over the legs: never offered");
    assert!(!offerable(keys[rig.names["mSkull"]], true));
    assert!(!offerable(4, true), "physics is never offered");
    assert!(offerable(keys[rig.names["mHandIndex1Left"]], false), "the hands always");
}

#[test]
fn a_part_is_one_hand_one_face_and_stops_at_other_groups() {
    let (world, _) = fixture();
    let rig = &world.avatar_lib.rig;
    let groups: Vec<usize> = rig.canonical_names.iter().map(|n| world_hints::part_key(n)).collect();
    let left = world_hints::part(&rig.parent, &groups, rig.names["mHandIndex1Left"]);
    assert!(left.contains(&rig.names["mHandThumb3Left"]), "the whole left hand");
    assert!(!left.contains(&rig.names["mHandIndex1Right"]), "not the other hand");
    assert!(!left.contains(&rig.names["mWristLeft"]), "the wrist is Body's");
    assert!(left.iter().all(|j| groups[*j] == 2));
    let face = world_hints::part(&rig.parent, &groups, rig.names["mFaceLipUpperCenter"]);
    assert!(
        face.contains(&rig.names["mFaceEyeAltLeft"]) || face.len() > 20,
        "the face is one part"
    );
    assert!(face.iter().all(|j| groups[*j] == 1));
}

#[test]
fn the_tint_is_the_union_of_the_bones_capsules_painted_once() {
    use silhouette::{Capsule, depth, trace};
    // an upper arm and a forearm, thinner at the wrist
    let arm = [
        Capsule {
            a: egui::pos2(0.0, 0.0),
            b: egui::pos2(100.0, 0.0),
            ra: 12.0,
            rb: 9.0,
        },
        Capsule {
            a: egui::pos2(100.0, 0.0),
            b: egui::pos2(100.0, 90.0),
            ra: 9.0,
            rb: 6.0,
        },
    ];
    assert!(depth(&arm, egui::pos2(50.0, 5.0)) > 0.0, "on the upper arm");
    assert!(depth(&arm, egui::pos2(103.0, 85.0)) > 0.0, "on the forearm near the wrist");
    assert!(
        depth(&arm, egui::pos2(50.0, 40.0)) < 0.0,
        "in the elbow's crook: not a hull's triangle"
    );
    assert!(depth(&arm, egui::pos2(100.0, 92.0 + 8.0)) < 0.0, "past the wrist");
    let shape = trace(&arm);
    assert!(!shape.triangles.is_empty() && !shape.edge.is_empty());
    // every triangle lies on the arm: the inside is clipped, nothing doubles
    let area: f32 = shape
        .triangles
        .iter()
        .map(|[a, b, c]| ((b.x - a.x) * (c.y - a.y) - (c.x - a.x) * (b.y - a.y)).abs() / 2.0)
        .sum();
    let expected = 100.0 * 21.0 + 90.0 * 15.0 + std::f32::consts::PI * 9.0 * 9.0 / 2.0;
    assert!(
        (area - expected).abs() / expected < 0.2,
        "area {area} near {expected}: painted once"
    );
    assert!(trace::<Capsule>(&[]).triangles.is_empty());
}

#[test]
fn the_face_part_has_no_links_and_a_hand_reaches_its_wrist() {
    use silhouette::{Links, capsules, links_of};
    let (world, _) = fixture();
    let rig = &world.avatar_lib.rig;
    let frame = Frame::new(&world).unwrap();
    let proj = projector(frame.joints[rig.pelvis].w_axis.truncate());
    let at: Vec<glam::Vec3> = frame.joints.iter().map(|m| m.w_axis.truncate()).collect();
    let project = |w: glam::Vec3| proj.project(w).map(|(p, _)| p);
    let keys: Vec<usize> = rig.canonical_names.iter().map(|n| world_hints::part_key(n)).collect();
    assert_eq!(links_of(1), Links::None);
    let face = world_hints::part(&rig.parent, &keys, rig.names["mFaceLipUpperCenter"]);
    let face_caps = capsules(&rig.parent, &rig.canonical_names, &at, &face, links_of(1), project);
    assert!(face_caps.iter().all(|c| c.a == c.b), "the face: joints only, no star from the head");
    let hand = world_hints::part(&rig.parent, &keys, rig.names["mHandIndex1Left"]);
    let hand_caps = capsules(&rig.parent, &rig.canonical_names, &at, &hand, links_of(2), project);
    let wrist = project(at[rig.names["mWristLeft"]]).unwrap();
    assert!(hand_caps.iter().any(|c| c.a == wrist), "the fingers reach the wrist: the palm");
}

#[test]
fn the_other_tab_shows_only_the_bones_a_mesh_uses_or_the_pose_moved() {
    let (mut world, mut editor) = fixture();
    let rig = world.avatar_lib.rig.clone();
    let tail = rig.names["mTail1"];
    let wing = rig.names["mWing1Left"];
    let hind = rig.names["mHindLimb1Left"];
    editor.poser.group = OTHER_GROUP;
    editor.refresh_other_bones(&rig);
    assert!(editor.poser.other_used.is_empty(), "nothing worn: the tab is empty");
    // the spine's collapsed pairs too (the human's choice, 2026-11-10: their
    // markers sit upside down and moving them tears the body apart)
    assert!(!editor.poser_bone_visible("mSpine1") && !editor.poser_bone_visible("mSpine4"));
    // a worn tail
    editor.poser.rigged = [tail].into();
    editor.refresh_other_bones(&rig);
    assert!(editor.poser_bone_visible("mTail1"));
    assert!(!editor.poser_bone_visible("mWing1Left") && !editor.poser_bone_visible("mHindLimb1Left"));
    // a pose that bends a wing keeps it reachable
    let frame = Frame::new(&world).unwrap();
    editor.select(wing, &rig, &frame);
    let base = editor.poser.sessions[&world.agent_id].pose.clone();
    editor.poser_transform(&rig, &frame, base.positions[wing], Quat::from_rotation_z(0.4), true);
    render(&mut world, &editor);
    editor.refresh_other_bones(&rig);
    assert!(editor.poser_bone_visible("mWing1Left"), "an edited wing stays shown");
    assert!(!editor.poser_bone_visible(&rig.canonical_names[hind]));
    // the other tabs are untouched
    editor.poser.group = 0;
    assert!(editor.poser_bone_visible("mElbowLeft"));
}

#[test]
fn an_empty_other_tab_stays_open_instead_of_going_back_to_body() {
    use crate::ui::widgets::elide_tests::Frames;
    let (world, mut editor) = selected_fixture();
    let rig = &world.avatar_lib.rig;
    let frame = editor.editor_frame(&world).unwrap();
    let proj = projector(frame.joints[rig.pelvis].w_axis.truncate());
    let mut frames = Frames::new();
    let p = crate::theme::Theme::default().palette();
    editor.refresh_other_bones(rig);
    editor.select_pose_group(OTHER_GROUP, rig, &frame);
    assert_eq!(editor.selected, None, "nothing worn: no Other joint to select");
    for _ in 0..3 {
        frames.run(Vec::new(), |ui| editor.show(ui.ctx(), &p, &world, &proj));
    }
    assert_eq!(editor.poser.group, OTHER_GROUP, "the tab stays open");
    assert_eq!(editor.selected, None, "the pelvis is not picked again");
}

#[test]
fn a_click_on_the_ground_unselects_with_the_markers_hidden_on_hover() {
    use crate::ui::widgets::elide_tests::Frames;
    let (world, mut editor) = selected_fixture();
    let rig = &world.avatar_lib.rig;
    let frame = editor.editor_frame(&world).unwrap();
    let proj = projector(frame.joints[rig.pelvis].w_axis.truncate());
    let mut frames = Frames::new();
    crate::ui::widgets::minimize_floater(&frames.ctx, "poser");
    crate::ui::widgets::minimize_floater(&frames.ctx, "poser-compact");
    let p = crate::theme::Theme::default().palette();
    editor.poser.markers_hover = true;
    let ground = egui::pos2(790.0, 890.0);
    // away from the avatar for a second: the markers fade out
    for _ in 0..60 {
        frames.run(vec![egui::Event::PointerMoved(ground)], |ui| {
            editor.show(ui.ctx(), &p, &world, &proj)
        });
    }
    assert!(editor.selected.is_some());
    let button = |pressed| egui::Event::PointerButton {
        pos: ground,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    for events in [vec![button(true)], vec![button(false)], vec![], vec![]] {
        frames.run(events, |ui| editor.show(ui.ctx(), &p, &world, &proj));
    }
    assert_eq!(editor.selected, None, "the ground unselects, markers hidden or not");
}

#[test]
fn the_body_is_one_part_from_the_head_to_the_feet() {
    let (world, _) = fixture();
    let rig = &world.avatar_lib.rig;
    let keys: Vec<usize> = rig.canonical_names.iter().map(|n| world_hints::part_key(n)).collect();
    for start in ["mChest", "mKneeLeft", "mPelvis", "mHead"] {
        let body = world_hints::part(&rig.parent, &keys, rig.names[start]);
        for joint in ["mPelvis", "mTorso", "mChest", "mHead", "mAnkleLeft", "mAnkleRight", "mWristLeft"] {
            assert!(body.contains(&rig.names[joint]), "hovering {start} shows {joint}");
        }
    }
    // the torso joins the pelvis across the spine joints, which are Other's
    let frame = Frame::new(&world).unwrap();
    let proj = projector(frame.joints[rig.pelvis].w_axis.truncate());
    let at: Vec<glam::Vec3> = frame.joints.iter().map(|m| m.w_axis.truncate()).collect();
    let project = |w: glam::Vec3| proj.project(w).map(|(p, _)| p);
    let body = world_hints::part(&rig.parent, &keys, rig.pelvis);
    let caps = silhouette::capsules(&rig.parent, &rig.canonical_names, &at, &body, silhouette::Links::Inside, project);
    let waist = project(at[rig.pelvis])
        .unwrap()
        .lerp(project(at[rig.names["mTorso"]]).unwrap(), 0.5);
    assert!(silhouette::depth(&caps, waist) > 0.0, "no gap at the waist");
}

#[test]
fn a_ctrl_click_on_an_avatar_who_accepted_poses_them_and_a_plain_click_does_not() {
    use crate::ui::widgets::elide_tests::Frames;
    let (mut world, mut editor) = selected_fixture();
    let peer = demo::poser::PEER;
    // the peer stands posed beside us, and has accepted
    let own = world.avatar_poses[&world.agent_id].clone();
    world.avatar_poses.insert(peer, own);
    let mut consent = std::mem::take(&mut world.poser_consent);
    consent.request(&world, peer, Instant::now());
    consent.demo_accept(&world, peer, std::time::Duration::ZERO);
    world.poser_consent = consent;
    let peer_frame = Frame::subject(&world, peer).expect("the peer's skeleton");
    let rig = &world.avatar_lib.rig;
    let frame = editor.editor_frame(&world).unwrap();
    let proj = projector(frame.joints[rig.pelvis].w_axis.truncate());
    let on_peer = proj.project(peer_frame.joints[rig.names["mChest"]].w_axis.truncate()).unwrap().0;
    let mut frames = Frames::new();
    crate::ui::widgets::minimize_floater(&frames.ctx, "poser");
    crate::ui::widgets::minimize_floater(&frames.ctx, "poser-compact");
    let p = crate::theme::Theme::default().palette();
    editor.poser.markers_hover = true;
    let me = editor.poser.subject;
    for (keys, expected, why) in [
        (
            egui::Modifiers::NONE,
            me,
            "a plain click stays the world's (a photo's focus, a HUD)",
        ),
        (egui::Modifiers::CTRL, peer, "Ctrl + click poses them"),
    ] {
        // a second over them: our own markers fade out, their preview
        // (with Ctrl) stays
        for _ in 0..60 {
            frames.run(
                vec![egui::Event::ModifiersChanged(keys), egui::Event::PointerMoved(on_peer)],
                |ui| editor.show(ui.ctx(), &p, &world, &proj),
            );
        }
        let button = |pressed| egui::Event::PointerButton {
            pos: on_peer,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: keys,
        };
        for events in [vec![button(true)], vec![button(false)], vec![], vec![]] {
            frames.run(events, |ui| editor.show(ui.ctx(), &p, &world, &proj));
        }
        assert_eq!(editor.poser.subject, expected, "{why}");
    }
}

#[test]
fn a_y_angle_past_ninety_degrees_stays_as_set() {
    let (world, mut editor) = fixture();
    let rig = world.avatar_lib.rig.clone();
    let frame = Frame::new(&world).unwrap();
    let elbow = rig.names["mElbowLeft"];
    editor.select(elbow, &rig, &frame);
    editor.poser.transform = 0;
    // a slider dragged from 85° to 120°, one frame at a time
    for y in [85.0, 95.0, 105.0, 120.0] {
        let set = Vec3::new(10.0, y, -20.0);
        editor.apply_joint_value(&rig, &frame, elbow, set);
        let shown = editor.joint_value(&rig, &frame, elbow).unwrap();
        assert!(
            (shown - set).length() < 1e-3,
            "Y {y}: shows {shown:?}, not the same turn read the other way"
        );
    }
    // the same rotation still: Y 120° with X and Z as set
    let q = editor.poser.sessions[&world.agent_id].pose.rotations[elbow];
    let expected = Quat::from_euler(EulerRot::ZYX, (-20f32).to_radians(), 120f32.to_radians(), 10f32.to_radians());
    assert!(q.dot(expected).abs() > 0.9999);
    // once something else turns the joint, the angles are read from it again
    editor.poser.sessions.get_mut(&world.agent_id).unwrap().history(false);
    let after = editor.joint_value(&rig, &frame, elbow).unwrap();
    assert!(after.y.abs() <= 90.0 + 1e-3, "read back from the rotation: {after:?}");
}

#[test]
fn compact_reset_greys_out_when_it_would_change_nothing() {
    let (world, mut editor) = fixture();
    let rig = world.avatar_lib.rig.clone();
    let left = rig.names["mElbowLeft"];
    let right = rig.names["mElbowRight"];
    let frame = Frame::new(&world).unwrap();
    editor.select(left, &rig, &frame);
    editor.poser.side = Side::Left;
    assert!(!editor.reset_available(false), "an untouched joint has nothing to reset");
    assert!(!editor.reset_available(true), "nor an untouched pose");
    // only the counterpart bent: one side has nothing, Mirror resets it too
    let session = editor.poser.sessions.get_mut(&world.agent_id).unwrap();
    Arc::make_mut(&mut session.pose).rotations[right] = Quat::from_rotation_z(0.6) * session.base.rotations[right];
    assert!(!editor.reset_available(false));
    editor.poser.side = Side::Mirror;
    assert!(
        editor.reset_available(false),
        "Mirror resets both sides (FSPoserAnimator::resetJoint)"
    );
    assert!(editor.reset_available(true), "Shift: the whole pose has an edit");
    // a lock alone is something the reset removes
    editor.poser.side = Side::Left;
    editor.pose_operation(&rig, &frame, controls::Operation::ResetAll);
    assert!(!editor.reset_available(true));
    editor.pose_operation(&rig, &frame, controls::Operation::WorldLock);
    assert!(editor.reset_available(false) && editor.reset_available(true));
}

#[test]
fn an_ellipse_is_inside_to_its_edge_and_a_tilted_one_follows_its_axes() {
    use silhouette::{Ellipse, Field};
    let c = egui::pos2(100.0, 100.0);
    let round = Ellipse::of_axes(c, [egui::vec2(20.0, 0.0), egui::vec2(0.0, 20.0), egui::Vec2::ZERO]).unwrap();
    assert!((round.depth(c) - 20.0).abs() < 1e-3, "its centre is a radius deep");
    assert!(round.depth(c + egui::vec2(19.5, 0.0)) > 0.0);
    assert!(round.depth(c + egui::vec2(20.5, 0.0)) < 0.0);
    // tall and thin: inside up the long axis, outside as far to the side
    let tall = Ellipse::of_axes(c, [egui::vec2(10.0, 0.0), egui::vec2(0.0, 30.0), egui::Vec2::ZERO]).unwrap();
    assert!(tall.depth(c + egui::vec2(0.0, 25.0)) > 0.0);
    assert!(tall.depth(c + egui::vec2(25.0, 0.0)) < 0.0);
    assert_eq!(tall.bounds(), egui::Rect::from_center_size(c, egui::vec2(20.0, 60.0)));
    // seen edge on, there is no outline
    assert!(Ellipse::of_axes(c, [egui::vec2(10.0, 0.0), egui::vec2(20.0, 0.0), egui::Vec2::ZERO]).is_none());
}

#[test]
fn the_face_tint_is_an_oval_over_the_face_and_not_the_neck() {
    use silhouette::Field;
    let (world, _) = fixture();
    let rig = &world.avatar_lib.rig;
    let frame = Frame::new(&world).unwrap();
    let head = frame.joints[rig.names["mHead"]];
    let proj = projector(head.w_axis.truncate());
    let at: Vec<glam::Vec3> = frame.joints.iter().map(|m| m.w_axis.truncate()).collect();
    let project = |w: glam::Vec3| proj.project(w).map(|(p, _)| p);
    let keys: Vec<usize> = rig.canonical_names.iter().map(|n| world_hints::part_key(n)).collect();
    let face = world_hints::part(&rig.parent, &keys, rig.names["mFaceLipUpperCenter"]);
    let oval = silhouette::face(&rig.canonical_names, &at, &face, head, project).expect("the face faces the camera");
    for joint in [
        "mFaceLipUpperCenter",
        "mFaceEyeAltLeft",
        "mFaceEyeAltRight",
        "mFaceNoseBase",
        "mFaceForeheadCenter",
    ] {
        let point = project(at[rig.names[joint]]).unwrap();
        assert!(oval.depth(point) > 0.0, "{joint} is inside the oval");
    }
    for joint in ["mNeck", "mChest"] {
        let point = project(at[rig.names[joint]]).unwrap();
        assert!(oval.depth(point) < 0.0, "{joint} is not");
    }
    // one smooth closed outline on its edge, not a cloud of dots
    let outline = oval.outline(64);
    assert_eq!(outline.len(), 64);
    assert!(outline.iter().all(|p| oval.depth(*p).abs() < 0.05), "the outline lies on the edge");
}

#[test]
fn another_part_shows_and_takes_the_click_only_while_ctrl_is_held() {
    use crate::ui::widgets::elide_tests::Frames;
    let (world, mut editor) = fixture();
    let rig = &world.avatar_lib.rig;
    let frame = Frame::new(&world).unwrap();
    let proj = projector(frame.joints[rig.pelvis].w_axis.truncate());
    let p = crate::theme::Theme::default().palette();
    editor.poser.group = 0;
    // a fingertip while posing the Body: the Hands part
    let finger = proj
        .project(frame.joints[rig.names["mHandMiddle3Left"]].w_axis.truncate())
        .unwrap()
        .0;
    let mut frames = Frames::new();
    let hint = |frames: &mut Frames, editor: &mut Editor, keys: egui::Modifiers| -> world_hints::Hint {
        let mut out = world_hints::Hint::None;
        let events = vec![egui::Event::ModifiersChanged(keys), egui::Event::PointerMoved(finger)];
        frames.run(events, |ui| {
            out = editor.world_hint(ui.ctx(), &p, &world, &proj, &frame, true);
        });
        out
    };
    assert_eq!(
        hint(&mut frames, &mut editor, egui::Modifiers::NONE),
        world_hints::Hint::None,
        "no Ctrl: no tint, the click stays the world's"
    );
    assert!(
        matches!(
            hint(&mut frames, &mut editor, egui::Modifiers::CTRL),
            world_hints::Hint::Group(j) if group(&rig.canonical_names[j]) == 2
        ),
        "Ctrl: the hand is offered"
    );
}

#[test]
fn a_click_a_worn_hud_took_keeps_the_joint_and_the_next_one_on_the_ground_unselects() {
    use crate::ui::widgets::elide_tests::Frames;
    let (world, mut editor) = selected_fixture();
    let rig = &world.avatar_lib.rig;
    let frame = editor.editor_frame(&world).unwrap();
    let proj = projector(frame.joints[rig.pelvis].w_axis.truncate());
    let mut frames = Frames::new();
    crate::ui::widgets::minimize_floater(&frames.ctx, "poser");
    crate::ui::widgets::minimize_floater(&frames.ctx, "poser-compact");
    let p = crate::theme::Theme::default().palette();
    let ground = egui::pos2(790.0, 890.0);
    let button = |pressed| egui::Event::PointerButton {
        pos: ground,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    let click = |editor: &mut Editor, frames: &mut Frames| {
        for events in [
            vec![egui::Event::PointerMoved(ground)],
            vec![button(true)],
            vec![button(false)],
            vec![],
        ] {
            frames.run(events, |ui| editor.show(ui.ctx(), &p, &world, &proj));
        }
    };
    assert!(editor.selected.is_some());
    // the app's press path gave this press to a HUD button
    editor.press_on_hud = true;
    click(&mut editor, &mut frames);
    assert!(editor.selected.is_some(), "the HUD's click leaves the joint selected");
    assert!(!editor.press_on_hud, "read once");
    // a drag on a HUD (no click) does not leave its press to the next click
    editor.press_on_hud = true;
    for events in [
        vec![egui::Event::PointerMoved(ground)],
        vec![button(true)],
        vec![egui::Event::PointerMoved(ground + egui::vec2(80.0, 40.0))],
        vec![egui::Event::PointerButton {
            pos: ground + egui::vec2(80.0, 40.0),
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: egui::Modifiers::NONE,
        }],
        vec![],
    ] {
        frames.run(events, |ui| editor.show(ui.ctx(), &p, &world, &proj));
    }
    assert!(!editor.press_on_hud, "the HUD's press ends with its release");
    assert!(editor.selected.is_some(), "a drag is no click beside");
    click(&mut editor, &mut frames);
    assert_eq!(editor.selected, None, "a click on the ground still unselects");
}

#[test]
fn the_reset_greys_out_once_posing_is_stopped() {
    let (world, mut editor) = fixture();
    let rig = world.avatar_lib.rig.clone();
    let elbow = rig.names["mElbowLeft"];
    let frame = Frame::new(&world).unwrap();
    editor.select(elbow, &rig, &frame);
    editor.poser.side = Side::Left;
    let session = editor.poser.sessions.get_mut(&world.agent_id).unwrap();
    session.enabled = true;
    Arc::make_mut(&mut session.pose).rotations[elbow] = Quat::from_rotation_z(0.6) * session.base.rotations[elbow];
    assert!(editor.reset_available(false) && editor.reset_available(true), "posing, edited: lit");
    editor.poser.sessions.get_mut(&world.agent_id).unwrap().enabled = false;
    assert!(
        !editor.reset_available(false) && !editor.reset_available(true),
        "stopped: the reset would change nothing (pose_operation leaves a stopped pose)"
    );
}

#[test]
fn from_the_other_tab_ctrl_over_the_chest_offers_the_body_past_the_hidden_spine() {
    use crate::ui::widgets::elide_tests::Frames;
    let (world, mut editor) = fixture();
    let rig = &world.avatar_lib.rig;
    let frame = Frame::new(&world).unwrap();
    let proj = projector(frame.joints[rig.pelvis].w_axis.truncate());
    let p = crate::theme::Theme::default().palette();
    // the Other tab, nothing worn: the spine is hidden, but mSpine3 sits on
    // mChest and would count as the tab's own, nearer than the body's
    editor.poser.group = OTHER_GROUP;
    editor.refresh_other_bones(rig);
    assert!(!editor.poser_bone_visible("mSpine3"));
    let chest = proj.project(frame.joints[rig.names["mChest"]].w_axis.truncate()).unwrap().0;
    let mut frames = Frames::new();
    let mut hint = world_hints::Hint::None;
    frames.run(
        vec![
            egui::Event::ModifiersChanged(egui::Modifiers::CTRL),
            egui::Event::PointerMoved(chest),
        ],
        |ui| {
            hint = editor.world_hint(ui.ctx(), &p, &world, &proj, &frame, true);
        },
    );
    assert!(
        matches!(hint, world_hints::Hint::Group(j) if group(&rig.canonical_names[j]) == 0),
        "the Body is offered: {hint:?}"
    );
}

#[test]
fn the_handles_give_way_to_ctrl_only_over_a_part_or_avatar_it_shows() {
    let (_world, mut editor) = fixture();
    editor.poser.active = true;
    // Ctrl with nothing to pick under the pointer: the handles keep it (its
    // temporary rotation, a handle's click in the photo mode)
    editor.poser.ctrl_hint = false;
    assert!(!editor.poser_ctrl_picks(egui::Modifiers::CTRL));
    // a part or an avatar shown under the pointer last frame: they give way
    editor.poser.ctrl_hint = true;
    assert!(editor.poser_ctrl_picks(egui::Modifiers::CTRL));
    assert!(editor.poser_ctrl_picks(egui::Modifiers::COMMAND));
    // no Ctrl: the handles, always
    assert!(!editor.poser_ctrl_picks(egui::Modifiers::NONE));
}

#[test]
fn a_bone_inside_the_body_is_listed_in_the_full_window_and_dropped_by_the_compact_one() {
    use crate::ui::widgets::elide_tests::Frames;
    let (world, mut editor) = selected_fixture();
    let rig = &world.avatar_lib.rig;
    let frame = editor.editor_frame(&world).unwrap();
    let proj = projector(frame.joints[rig.pelvis].w_axis.truncate());
    let p = crate::theme::Theme::default().palette();
    let skull = rig.names["mSkull"];
    // hair rigged to the skull: in the full window's Other list
    editor.poser.rigged = [skull].into();
    editor.poser.window_override = Some(false);
    editor.refresh_other_bones(rig);
    editor.select_pose_group(OTHER_GROUP, rig, &frame);
    assert!(editor.poser.other_inner_used.contains("mSkull") && !editor.poser_bone_visible("mSkull"));
    let mut frames = Frames::new();
    crate::ui::widgets::place_floater(&frames.ctx, "poser", egui::pos2(30.0, 30.0), egui::vec2(880.0, 760.0));
    let mut texts = Vec::new();
    for _ in 0..3 {
        texts = frames.run(Vec::new(), |ui| editor.show(ui.ctx(), &p, &world, &proj));
    }
    assert!(
        texts.iter().any(|t| t.source == bones::label("mSkull")),
        "the full window lists the skull"
    );
    // chosen there, then the compact window: dropped, as a click beside
    editor.selected = Some(skull);
    editor.poser.window_override = Some(true);
    for _ in 0..2 {
        frames.run(Vec::new(), |ui| editor.show(ui.ctx(), &p, &world, &proj));
    }
    assert_eq!(editor.selected, None, "no bone inside the body in the compact window");
}

/// One frame of the poser with `keys` held and the pointer at `at`, the
/// primary button pressed or let go there when `button` says so.
fn pose_frame(
    frames: &mut crate::ui::widgets::elide_tests::Frames,
    editor: &mut Editor,
    world: &World,
    proj: &Projector,
    keys: egui::Modifiers,
    at: egui::Pos2,
    button: Option<bool>,
) {
    let p = crate::theme::Theme::default().palette();
    let mut events = vec![egui::Event::ModifiersChanged(keys), egui::Event::PointerMoved(at)];
    if let Some(pressed) = button {
        events.push(egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: keys,
        });
    }
    frames.run(events, |ui| editor.show(ui.ctx(), &p, world, proj));
}

/// A point around `center` (rings out to 120 points, every 15 degrees)
/// where, with Ctrl newly held, the selected joint's handles take the
/// pointer and `want` holds after that frame.
fn point_on_handles(
    frames: &mut crate::ui::widgets::elide_tests::Frames,
    editor: &mut Editor,
    world: &World,
    proj: &Projector,
    center: egui::Pos2,
    want: impl Fn(&Editor, egui::Pos2) -> bool,
) -> Option<egui::Pos2> {
    for radius in (4..=120).step_by(4) {
        for k in 0..24 {
            let angle = k as f32 * std::f32::consts::TAU / 24.0;
            let at = center + egui::vec2(angle.cos(), angle.sin()) * radius as f32;
            pose_frame(frames, editor, world, proj, egui::Modifiers::NONE, at, None);
            pose_frame(frames, editor, world, proj, egui::Modifiers::CTRL, at, None);
            if editor.poser.gizmo_hover && want(editor, at) {
                return Some(at);
            }
        }
    }
    None
}

/// Nothing of the open tab's skeleton (marker or shaft) under `at`, read
/// from the segments themselves, whatever the poser reports.
fn bare(editor: &Editor, world: &World, proj: &Projector, at: egui::Pos2) -> bool {
    let frame = Frame::new(world).unwrap();
    !editor.poser.marker_hover && segments::pick(&editor.skeleton_segments(world, proj, &frame), at).is_none()
}

/// The left wrist chosen in the Body tab: its handles around it, the
/// fingers (Hands) under some of them.
fn wrist_fixture() -> (World, Editor, usize, Projector, crate::ui::widgets::elide_tests::Frames) {
    let (world, mut editor) = fixture();
    let rig = &world.avatar_lib.rig;
    let frame = Frame::new(&world).unwrap();
    let proj = projector(frame.joints[rig.pelvis].w_axis.truncate());
    let wrist = rig.names["mWristLeft"];
    editor.select(wrist, rig, &frame);
    editor.poser.group = 0;
    let frames = crate::ui::widgets::elide_tests::Frames::new();
    crate::ui::widgets::minimize_floater(&frames.ctx, "poser");
    crate::ui::widgets::minimize_floater(&frames.ctx, "poser-compact");
    (world, editor, wrist, proj, frames)
}

#[test]
fn a_ctrl_click_through_the_handles_reaches_the_part_under_them_across_frames() {
    let (world, mut editor, wrist, proj, mut frames) = wrist_fixture();
    let rig = &world.avatar_lib.rig;
    let center = proj.project(Frame::new(&world).unwrap().joints[wrist].w_axis.truncate()).unwrap().0;
    let at = point_on_handles(&mut frames, &mut editor, &world, &proj, center, |e, _| e.poser.ctrl_hint)
        .expect("a point of the wrist's handles over the fingers");
    // hovered, then pressed, held and let go on separate frames
    let ctrl = egui::Modifiers::CTRL;
    for button in [None, Some(true), None, None, Some(false), None] {
        pose_frame(&mut frames, &mut editor, &world, &proj, ctrl, at, button);
    }
    assert!(
        editor.selected.is_some_and(|b| group(&rig.canonical_names[b]) == 2),
        "the Ctrl + click picks the hand: {:?}",
        editor.selected.map(|b| rig.canonical_names[b].clone())
    );
}

#[test]
fn ctrl_on_the_handles_with_nothing_under_them_keeps_them_and_the_joint() {
    let (world, mut editor, wrist, proj, mut frames) = wrist_fixture();
    let center = proj.project(Frame::new(&world).unwrap().joints[wrist].w_axis.truncate()).unwrap().0;
    let at = point_on_handles(&mut frames, &mut editor, &world, &proj, center, |e, at| {
        !e.poser.ctrl_hint && bare(e, &world, &proj, at)
    })
    .expect("a point of the wrist's handles with nothing to pick");
    // the handles keep the pointer with Ctrl: in the photo mode the press
    // stays the poser's (`poser_owns_pointer`), not the world's
    assert!(editor.poser_owns_pointer(), "the handles own the pointer");
    for button in [Some(true), None, Some(false), None] {
        pose_frame(&mut frames, &mut editor, &world, &proj, egui::Modifiers::CTRL, at, button);
    }
    assert_eq!(editor.selected, Some(wrist), "the Ctrl + click on the handles does not unselect");
}

#[test]
fn a_press_moved_from_a_part_onto_the_handles_alone_keeps_the_joint() {
    let ctrl = egui::Modifiers::CTRL;
    // points of the handles with nothing to pick, the nearest first; one
    // where no marker takes the pointer during the press either (a marker
    // would take the click whatever the handles do)
    let (world, mut editor, wrist, proj, mut frames) = wrist_fixture();
    let center = proj.project(Frame::new(&world).unwrap().joints[wrist].w_axis.truncate()).unwrap().0;
    let on_part = point_on_handles(&mut frames, &mut editor, &world, &proj, center, |e, _| e.poser.ctrl_hint)
        .expect("a point of the handles over the fingers");
    let mut tried = 0;
    for radius in (4..=120).step_by(4) {
        for k in 0..24 {
            let angle = k as f32 * std::f32::consts::TAU / 24.0;
            let alone = center + egui::vec2(angle.cos(), angle.sin()) * radius as f32;
            let (world, mut editor, wrist, proj, mut frames) = wrist_fixture();
            pose_frame(&mut frames, &mut editor, &world, &proj, egui::Modifiers::NONE, alone, None);
            pose_frame(&mut frames, &mut editor, &world, &proj, ctrl, alone, None);
            if !(editor.poser.gizmo_hover && !editor.poser.ctrl_hint && bare(&editor, &world, &proj, alone)) {
                continue;
            }
            tried += 1;
            // Ctrl over the hand (the handles give way), then in one frame
            // the pointer moves onto the handles alone and presses; held;
            // let go
            pose_frame(&mut frames, &mut editor, &world, &proj, ctrl, on_part, None);
            pose_frame(&mut frames, &mut editor, &world, &proj, ctrl, on_part, None);
            assert!(editor.poser.ctrl_hint);
            let mut marker = false;
            for button in [Some(true), None, None, Some(false), None] {
                pose_frame(&mut frames, &mut editor, &world, &proj, ctrl, alone, button);
                marker |= editor.poser.marker_hover;
            }
            if marker {
                continue;
            }
            assert_eq!(
                editor.selected,
                Some(wrist),
                "decided where the press lands: the handles, no unselect"
            );
            return;
        }
    }
    panic!("no point of the handles free of markers during a press ({tried} tried)");
}

#[test]
fn the_body_outline_stops_at_the_neck_and_leaves_the_head_to_the_face() {
    let (world, _) = fixture();
    let rig = &world.avatar_lib.rig;
    let frame = Frame::new(&world).unwrap();
    let proj = projector(frame.joints[rig.names["mHead"]].w_axis.truncate());
    let at: Vec<glam::Vec3> = frame.joints.iter().map(|m| m.w_axis.truncate()).collect();
    let project = |w: glam::Vec3| proj.project(w).map(|(p, _)| p);
    let keys: Vec<usize> = rig.canonical_names.iter().map(|n| world_hints::part_key(n)).collect();
    let body = world_hints::part(&rig.parent, &keys, rig.pelvis);
    assert!(body.contains(&rig.names["mHead"]), "the head is still a Body bone to pose");
    let outline = world_hints::outline_members(0, &body, &rig.canonical_names);
    let caps = silhouette::capsules(&rig.parent, &rig.canonical_names, &at, &outline, silhouette::Links::Inside, project);
    // inside the head (its sphere is 9.5 cm): outside the body's outline;
    // the neck: inside
    let crown = project(at[rig.names["mHead"]] + glam::Vec3::Z * 0.05).unwrap();
    assert!(silhouette::depth(&caps, crown) < 0.0, "the head is not the body's outline");
    assert!(
        silhouette::depth(&caps, project(at[rig.names["mNeck"]]).unwrap()) > 0.0,
        "the neck is"
    );
}

#[test]
fn compact_reset_counts_the_joints_selected_together() {
    let (world, mut editor) = fixture();
    let rig = world.avatar_lib.rig.clone();
    let (left, right) = (rig.names["mEyeLeft"], rig.names["mEyeRight"]);
    let frame = Frame::new(&world).unwrap();
    editor.poser.group = 1;
    editor.click_pose_bone(left, &rig, &frame, false);
    editor.click_pose_bone(right, &rig, &frame, true);
    editor.poser.side = Side::Left;
    assert_eq!(editor.reset_joints(), vec![left, right]);
    assert!(!editor.reset_available(false), "nothing edited yet");
    // only the follower turned: Reset joint resets it with the lead
    let session = editor.poser.sessions.get_mut(&world.agent_id).unwrap();
    Arc::make_mut(&mut session.pose).rotations[right] = Quat::from_rotation_z(0.4) * session.base.rotations[right];
    assert!(editor.reset_available(false), "a follower's edit is the reset's");
    editor.pose_operation(&rig, &frame, controls::Operation::ResetJoint);
    assert!(!editor.reset_available(false), "both reset in one step");
}

#[test]
fn a_joint_picked_alone_leaves_no_joint_following() {
    let (world, mut editor) = fixture();
    let rig = world.avatar_lib.rig.clone();
    let (left, right) = (rig.names["mEyeLeft"], rig.names["mEyeRight"]);
    let frame = Frame::new(&world).unwrap();
    editor.poser.group = 1;
    editor.click_pose_bone(left, &rig, &frame, false);
    editor.click_pose_bone(right, &rig, &frame, true);
    assert_eq!(editor.followers(), vec![right]);
    // Ctrl + click on another group's part selects that joint alone
    editor.click_pose_bone(rig.pelvis, &rig, &frame, false);
    assert!(editor.followers().is_empty());
    assert_eq!(editor.selected, Some(rig.pelvis));
}

#[test]
fn the_compact_window_drops_inner_followers_and_hands_an_inner_lead_over() {
    let (world, mut editor) = fixture();
    let rig = world.avatar_lib.rig.clone();
    let (skull, spine, eye) = (rig.names["mSkull"], rig.names["mSpine1"], rig.names["mEyeLeft"]);
    // an inner follower goes, the lead stays
    editor.selected = Some(eye);
    editor.poser.together = vec![skull];
    editor.drop_inner_selection(&rig);
    assert_eq!((editor.selected, editor.followers()), (Some(eye), vec![]));
    // an inner lead hands over to a follower the window shows
    editor.selected = Some(spine);
    editor.poser.together = vec![skull, eye];
    editor.drop_inner_selection(&rig);
    assert_eq!((editor.selected, editor.followers()), (Some(eye), vec![]));
    assert!(!editor.poser.unselected);
    // alone, it is unselected as before
    editor.selected = Some(skull);
    editor.drop_inner_selection(&rig);
    assert_eq!(editor.selected, None);
    assert!(editor.poser.unselected);
}

#[test]
fn ctrl_over_the_subject_stays_the_subjects_with_a_partner_close_behind() {
    use crate::ui::widgets::elide_tests::Frames;
    let (mut world, mut editor) = selected_fixture();
    let peer = demo::poser::PEER;
    let own = world.avatar_poses[&world.agent_id].clone();
    world.avatar_poses.insert(peer, own);
    let mut consent = std::mem::take(&mut world.poser_consent);
    consent.request(&world, peer, Instant::now());
    consent.demo_accept(&world, peer, std::time::Duration::ZERO);
    world.poser_consent = consent;
    let rig = &world.avatar_lib.rig;
    let frame = editor.editor_frame(&world).unwrap();
    let peer_frame = Frame::subject(&world, peer).expect("the peer's skeleton");
    // the camera in front of us, the peer straight behind us on screen
    let chest = frame.joints[rig.names["mChest"]].w_axis.truncate();
    let away = peer_frame.joints[rig.names["mChest"]].w_axis.truncate() - chest;
    let eye = chest - away.normalize() * 3.0;
    let proj = Projector {
        view_proj: glam::camera::rh::proj::directx::perspective_infinite_reverse(0.8, 800.0 / 900.0, 0.05)
            * glam::camera::rh::view::look_to_mat4(eye, (chest - eye).normalize(), Vec3::Z),
        width: 800.0,
        height: 900.0,
        ppp: 1.0,
    };
    // on the torso, beside the chest's marker (a marker takes its own click)
    let on_me = proj.project(chest).unwrap().0 + egui::vec2(14.0, 18.0);
    let mut frames = Frames::new();
    crate::ui::widgets::minimize_floater(&frames.ctx, "poser");
    crate::ui::widgets::minimize_floater(&frames.ctx, "poser-compact");
    let p = crate::theme::Theme::default().palette();
    let me = editor.poser.subject;
    for _ in 0..3 {
        frames.run(
            vec![
                egui::Event::ModifiersChanged(egui::Modifiers::CTRL),
                egui::Event::PointerMoved(on_me),
            ],
            |ui| editor.show(ui.ctx(), &p, &world, &proj),
        );
    }
    let button = |pressed| egui::Event::PointerButton {
        pos: on_me,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::CTRL,
    };
    for events in [vec![button(true)], vec![button(false)], vec![], vec![]] {
        frames.run(events, |ui| editor.show(ui.ctx(), &p, &world, &proj));
    }
    assert_eq!(editor.poser.subject, me, "the partner behind is not picked through us");
}

/// Bit `joint` of a renderer part mask (`world_hints::mask_joints`).
fn in_mask(mask: &[u32; 8], joint: usize) -> bool {
    joint < 256 && mask[joint >> 5] & (1 << (joint & 31)) != 0
}

#[test]
fn the_body_mask_carries_its_volumes_and_spine_and_leaves_the_head_and_wrists() {
    let (world, _) = fixture();
    let rig = &world.avatar_lib.rig;
    let keys: Vec<usize> = rig.canonical_names.iter().map(|n| world_hints::part_key(n)).collect();
    let body = world_hints::part(&rig.parent, &keys, rig.pelvis);
    let joints = world_hints::mask_members(0, &body, &rig.parent, &keys, &rig.canonical_names, &Default::default());
    let mask = world_hints::mask_joints(&rig.parent, &rig.canonical_names, &joints);
    // a fitted body's volumes and a Bento body's spine tint with the body
    for name in [
        "mTorso",
        "mChest",
        "mElbowLeft",
        "BELLY",
        "LEFT_PEC",
        "UPPER_BACK",
        "L_UPPER_ARM",
        "mSpine1",
        "mSpine3",
        "NECK",
    ] {
        assert!(in_mask(&mask, rig.names[name]), "{name} is the body's");
    }
    // the head (its volume and the skull follow it) is the face's, a wrist
    // (its hand's volume) its hand's; the fingers and the face's own bones
    for name in ["mHead", "HEAD", "mSkull", "mWristLeft", "L_HAND", "mHandMiddle1Left", "mFaceRoot"] {
        assert!(!in_mask(&mask, rig.names[name]), "{name} is not the body's");
    }
}

#[test]
fn the_face_takes_the_head_and_a_hand_its_wrist_rigged_or_not() {
    let (world, _) = fixture();
    let rig = &world.avatar_lib.rig;
    let keys: Vec<usize> = rig.canonical_names.iter().map(|n| world_hints::part_key(n)).collect();
    let mask_of = |start: &str, rigged: &std::collections::HashSet<usize>| {
        let members = world_hints::part(&rig.parent, &keys, rig.names[start]);
        let key = keys[rig.names[start]];
        let joints = world_hints::mask_members(key, &members, &rig.parent, &keys, &rig.canonical_names, rigged);
        world_hints::mask_joints(&rig.parent, &rig.canonical_names, &joints)
    };
    let none = std::collections::HashSet::new();
    // a Bento head weights the face's bones; the system head mHead alone:
    // either way the whole head lights, the skull and its volume with it
    let bento: std::collections::HashSet<usize> = (0..rig.len()).filter(|j| keys[*j] == 1).collect();
    for rigged in [&none, &bento] {
        let face = mask_of("mFaceLipUpperCenter", rigged);
        for name in ["mFaceLipUpperCenter", "mHead", "HEAD", "mSkull"] {
            assert!(in_mask(&face, rig.names[name]), "{name} lights with the face");
        }
        assert!(!in_mask(&face, rig.names["mNeck"]), "the neck is the body's");
    }
    // a hand: its fingers and its wrist (the palm), not the other hand
    let fingers: std::collections::HashSet<usize> = (0..rig.len()).filter(|j| keys[*j] == 2).collect();
    for rigged in [&none, &fingers] {
        let hand = mask_of("mHandIndex1Left", rigged);
        for name in ["mHandIndex1Left", "mHandThumb1Left", "mWristLeft", "L_HAND"] {
            assert!(in_mask(&hand, rig.names[name]), "{name} lights with the left hand");
        }
        for name in ["mWristRight", "mHandIndex1Right", "mElbowLeft"] {
            assert!(!in_mask(&hand, rig.names[name]), "{name} is not the left hand's");
        }
    }
}

#[test]
fn the_mesh_pick_offers_the_part_its_joint_follows() {
    let (world, _) = fixture();
    let rig = &world.avatar_lib.rig;
    let names = &rig.canonical_names;
    let keys: Vec<usize> = names.iter().map(|n| world_hints::part_key(n)).collect();
    let offer: Vec<bool> = (0..rig.len()).map(|j| world_hints::offerable(keys[j], false)).collect();
    let classes = world_hints::pick_classes(&rig.parent, names);
    let class = |j: usize| (classes[j >> 3] >> ((j & 7) * 4)) & 15;
    let joints: Vec<_> = (0..rig.len()).map(|j| (j, egui::pos2(j as f32, 0.0))).collect();
    let picked = |joint: &str, current: usize| {
        world_hints::picked_part(
            class(rig.names[joint]),
            &joints,
            &rig.parent,
            names,
            &offer,
            current,
            egui::Pos2::ZERO,
        )
        .map(|j| group(&names[j]))
    };
    // posing the Hands: a fitted body's volume, a Bento spine: the body
    assert_eq!(picked("BELLY", 2), Some(0));
    assert_eq!(picked("mSpine2", 2), Some(0));
    // posing the Body: the head is the face's, a wrist its hand's
    assert_eq!(picked("mHead", 0), Some(1));
    assert_eq!(picked("HEAD", 0), Some(1), "the head's volume follows the head");
    assert_eq!(picked("mWristLeft", 0), Some(2));
    // the open group's own: nothing to offer
    assert_eq!(picked("mChest", 0), None);
    assert_eq!(picked("mHead", 1), None, "posing the face, the head is its own");
    // a wing nobody wears: not offered
    assert_eq!(picked("mWing1Left", 0), None);
    assert_eq!(class(rig.len()), 1, "the identity slot is the body's");
    for name in ["mChest", "BELLY", "mSpine2"] {
        assert_eq!(class(rig.names[name]), 1);
    }
    for name in ["mHead", "HEAD", "mSkull", "mEyeLeft"] {
        assert_eq!(class(rig.names[name]), 2);
    }
    for name in ["mWristLeft", "L_HAND", "mHandIndex1Left"] {
        assert_eq!(class(rig.names[name]), 3);
    }
    assert_eq!(class(rig.names["mWristRight"]), 4);
    assert_eq!(class(rig.names["mWing1Left"]), 5);
    assert_eq!(class(rig.names["mTail1"]), 6);
    assert_eq!(class(rig.names["mHindLimb1Left"]), 0);
    // Within the mesh-picked left hand choose the bone at the cursor,
    // never the first finger in the skeleton nor a right-hand finger.
    let finger = rig.names["mHandIndex2Left"];
    let near = world_hints::picked_part(3, &joints, &rig.parent, names, &offer, 0, joints[finger].1);
    assert_eq!(near, Some(finger));
    assert_eq!(
        world_hints::picked_part(0, &joints, &rig.parent, names, &offer, 1, egui::Pos2::ZERO),
        None
    );
    assert_eq!(
        world_hints::picked_part(99, &joints, &rig.parent, names, &offer, 1, egui::Pos2::ZERO),
        None
    );
}

#[test]
fn a_mesh_pick_stands_only_for_its_subject_near_where_it_was_read() {
    let (me, other) = (Uuid::from_u128(1), Uuid::from_u128(2));
    let stored = Some((me, 13, [400.0, 300.0]));
    let at = |x: f32, y: f32| egui::pos2(x, y);
    assert_eq!(
        world_hints::fresh_pick(stored, me, at(402.0, 301.0)),
        Some(13),
        "a frame or two late, still there"
    );
    assert_eq!(
        world_hints::fresh_pick(stored, me, at(440.0, 300.0)),
        None,
        "the pointer moved on: the bones decide"
    );
    assert_eq!(
        world_hints::fresh_pick(stored, other, at(400.0, 300.0)),
        None,
        "another subject since"
    );
    assert_eq!(world_hints::fresh_pick(None, me, at(400.0, 300.0)), None);
}

#[test]
fn closing_the_window_clears_the_part_and_the_pick() {
    let (world, mut editor) = fixture();
    editor.poser.active = true;
    editor.open = true;
    editor.poser.part_overlay = Some((world.agent_id, [1; 8]));
    editor.poser.pick_wanted = true;
    editor.poser.mesh_pick = Some((world.agent_id, 13, [1.0, 1.0]));
    assert!(editor.poser_part_overlay().is_some() && editor.poser_pick_subject().is_some());
    // "stop posing when closed" off: the pose goes on, the part does not
    editor.poser.stop_on_close = false;
    editor.close_poser();
    assert!(editor.poser.active, "the pose goes on");
    assert_eq!(editor.poser_part_overlay(), None);
    assert_eq!(editor.poser_pick_subject(), None);
    assert_eq!(editor.poser.mesh_pick, None);
}

#[test]
fn an_avatar_not_drawn_as_meshes_keeps_the_bone_outline() {
    use crate::ui::widgets::elide_tests::Frames;
    let (world, mut editor) = fixture();
    let rig = &world.avatar_lib.rig;
    let frame = Frame::new(&world).unwrap();
    let proj = projector(frame.joints[rig.pelvis].w_axis.truncate());
    let p = crate::theme::Theme::default().palette();
    editor.poser.active = true;
    editor.open = true;
    editor.poser.group = 2;
    // the chest while posing the Hands: the Body
    let chest = proj.project(frame.joints[rig.names["mChest"]].w_axis.truncate()).unwrap().0;
    let mut frames = Frames::new();
    let mut hint_with = |drawn: Option<bool>, editor: &mut Editor| {
        editor.set_poser_meshes_drawn(drawn);
        editor.poser.part_overlay = None;
        let mut hint = world_hints::Hint::None;
        frames.run(
            vec![
                egui::Event::ModifiersChanged(egui::Modifiers::CTRL),
                egui::Event::PointerMoved(chest),
            ],
            |ui| {
                hint = editor.world_hint(ui.ctx(), &p, &world, &proj, &frame, true);
            },
        );
        hint
    };
    // drawn as meshes: the renderer gets the part, the identity slot (the
    // system body's root vertices) with the body
    assert!(matches!(hint_with(Some(true), &mut editor), world_hints::Hint::Group(_)));
    let (_, mask) = editor.poser_part_overlay().expect("the renderer draws the body");
    let root = rig.len();
    assert!(mask[root >> 5] & (1 << (root & 31)) != 0, "the identity slot is the body's");
    // an impostor, a jelly doll, first person: no meshes drawn, the bones'
    // outline instead (the renderer gets nothing)
    assert!(matches!(hint_with(Some(false), &mut editor), world_hints::Hint::Group(_)));
    assert_eq!(editor.poser_part_overlay(), None, "the bone outline, painted by the poser");
}

#[test]
fn the_drawn_state_and_the_pick_follow_the_subject() {
    let (world, mut editor) = fixture();
    let other = Uuid::from_u128(77);
    editor.poser.subject = world.agent_id;
    // not drawn as meshes: kept while the scene is not asked, so the outline
    // does not flicker; another subject starts unknown (taken as drawn)
    editor.set_poser_meshes_drawn(Some(false));
    editor.set_poser_meshes_drawn(None);
    assert!(!editor.poser_meshes_drawn());
    editor.poser.subject = other;
    assert!(editor.poser_meshes_drawn());
    // the pick: after a switch, the answers still in flight (drawn from the
    // former subject) are dropped, then the new subject's are kept
    editor.poser.pick_wanted = true;
    editor.set_poser_mesh_pick(None);
    for _ in 0..3 {
        editor.set_poser_mesh_pick(Some((13, [10, 10])));
        assert_eq!(editor.poser.mesh_pick, None, "the former subject's answer");
    }
    editor.set_poser_mesh_pick(Some((21, [10, 10])));
    assert_eq!(editor.poser.mesh_pick, Some((other, 21, [10.0, 10.0])));
}
#[test]
fn hand_presets_turn_each_finger_as_the_legacy_viewer_does() {
    // #3602: LLMatrix3(roll, pitch, yaw) (indra/llmath/m3math.cpp, setRot),
    // as FSPoserAnimator::translateRotationToQuaternion builds a preset
    // joint's rotation, turns X, then Y, then Z: Rx · Ry · Rz in column form.
    let presets: HashMap<String, HashMap<String, [f32; 3]>> = serde_json::from_str(include_str!("presets.json")).unwrap();
    let (world, mut editor) = fixture();
    let rig = world.avatar_lib.rig.clone();
    for (index, name) in ["Relaxed", "Tight_Grip", "Flat", "Pointing", "Okay"].into_iter().enumerate() {
        editor.poser.preset = index;
        editor.hand_preset(&rig, None);
        let pose = &editor.poser.sessions[&world.agent_id].pose;
        for (joint, [x, y, z]) in &presets[name] {
            let Some(&bone) = rig.names.get(joint) else { continue };
            let legacy = Quat::from_rotation_x(*x) * Quat::from_rotation_y(*y) * Quat::from_rotation_z(*z);
            // the angle of the difference, read with atan2: acos near 1
            // (angle_between) cannot tell 0.1° from 0 in f32
            let diff = pose.rotations[bone].inverse() * legacy;
            let off = (2.0 * diff.xyz().length().atan2(diff.w.abs())).to_degrees();
            assert!(off < 0.01, "{name} {joint}: {off:.1}° away from the Legacy Viewer's rotation");
        }
    }
}

/// Its button closing the poser, full or compact, forgets that it was
/// outside; not when it only asks about the edited joints.
#[test]
fn the_poser_closed_by_its_button_opens_inside_the_next_time() {
    let ctx = egui::Context::default();
    let mut editor = Editor::default();
    for compact in [false, true] {
        assert!(editor.toggle_poser(&ctx));
        editor.poser.window_override = Some(compact);
        let window = egui::Id::unique(window_id(compact));
        crate::outside::want(&ctx, window, true);
        editor.poser.edited_total = 1;
        assert!(!editor.toggle_poser(&ctx));
        assert!(editor.open && editor.poser.close_asked, "it asks first");
        assert!(crate::outside::wanted(&ctx, window), "and stays where it is");
        editor.poser.edited_total = 0;
        assert!(!editor.toggle_poser(&ctx));
        assert!(!editor.open);
        assert!(!crate::outside::wanted(&ctx, window));
    }
}

#[test]
fn the_poser_fields_read_a_comma_as_a_decimal_separator_too() {
    // #3115: "3,85" kept the 3
    assert_eq!(controls::typed_number("-3.85"), Some(-3.85));
    assert_eq!(controls::typed_number("-3,85"), Some(-3.85));
    assert_eq!(controls::typed_number("3,85"), Some(3.85));
    assert_eq!(controls::typed_number(" 0 ,06 "), Some(0.06));
    assert_eq!(controls::typed_number("\u{2212}3,5"), Some(-3.5));
    assert_eq!(controls::typed_number("12"), Some(12.0));
    assert_eq!(controls::typed_number("1,2,3"), None);
    assert_eq!(controls::typed_number("abc"), None);
    assert_eq!(controls::typed_number(""), None);
}

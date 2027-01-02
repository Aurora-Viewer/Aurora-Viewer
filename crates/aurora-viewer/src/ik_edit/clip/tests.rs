use super::*;
use crate::{demo, scene::avatar::AvatarLibrary};
use aurora_net::NetEvent;
use document::Channel;

#[test]
fn animation_playback_hides_bone_overlays_and_pause_restores_them() {
    let mut editor = Editor::default();
    editor.clip.active = true;
    assert!(editor.bone_overlays_visible());

    editor.clip.playing = true;
    assert!(!editor.bone_overlays_visible());

    editor.clip.playing = false;
    assert!(editor.bone_overlays_visible());
}

#[test]
fn timeline_opens_at_the_lower_right_and_fits_the_available_width() {
    let content = egui::Rect::from_min_size(egui::pos2(10.0, 20.0), egui::vec2(1536.0, 864.0));
    let size = timeline::timeline_default_size(content);
    let pos = timeline::timeline_default_position(content, size);

    assert_eq!(size, egui::vec2(836.0, 440.0));
    assert_eq!(pos.x, 694.0);
    assert_eq!(pos.y, 428.0);
    assert!(pos.x >= 10.0 + 24.0 + 530.0);
    assert_eq!(pos.x + size.x, content.right() - 16.0);
    assert_eq!(pos.y + size.y, content.bottom() - 16.0);

    let compact = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1280.0, 720.0));
    assert_eq!(timeline::timeline_default_size(compact), egui::vec2(700.0, 440.0));
}

#[test]
fn timeline_zoom_keeps_a_clamped_visible_frame_window() {
    assert_eq!(timeline::timeline_view(0, 1800, 1.0, 900), (0, 1800));
    let (start, end) = timeline::timeline_view(0, 1800, 64.0, 900);
    assert!(start <= 900 && 900 <= end);
    assert_eq!(end - start, 28);
    assert_eq!(timeline::timeline_view(10, 70, 8.0, u32::MAX), (62, 70));
    assert_eq!(timeline::timeline_view(0, 3600, 64.0, 0), (0, 56));
}

#[test]
fn timeline_zoom_centers_on_the_playhead_and_pan_can_reach_the_ends() {
    let start = timeline::timeline_start_around(0, 1800, 8.0, 900);
    let (left, right) = timeline::timeline_view(0, 1800, 8.0, start);
    assert_eq!((left + right) / 2, 900);
    assert_eq!(timeline::timeline_view(0, 1800, 8.0, u32::MAX).1, 1800);
}

#[test]
fn timeline_navigation_reveals_remote_seeks_but_keeps_visible_seeks_stable() {
    assert_eq!(timeline::reveal_timeline_frame(0, 1800, 8.0, 0, 100), 0);
    let start = timeline::reveal_timeline_frame(0, 1800, 8.0, 0, 1200);
    let (left, right) = timeline::timeline_view(0, 1800, 8.0, start);
    assert!(left <= 1200 && 1200 <= right);
    assert_eq!(timeline::reveal_timeline_frame(0, 1800, 8.0, 1600, 0), 0);
}

#[test]
fn timeline_follows_playback_without_moving_the_view_during_scrubbing() {
    assert_eq!(timeline::follow_timeline_playhead(0, 1800, 8.0, 0, 500, false), 0);
    assert_eq!(timeline::follow_timeline_playhead(0, 1800, 8.0, 0, 100, true), 0);
    let start = timeline::follow_timeline_playhead(0, 1800, 8.0, 0, 300, true);
    let (left, right) = timeline::timeline_view(0, 1800, 8.0, start);
    assert!(left < 300 && 300 <= right);
    assert_eq!(right - 300, 23, "keep the playhead near the right edge while advancing");
}

#[test]
fn changing_auto_advance_step_retimes_all_joint_keys_and_extends_the_timeline() {
    let lib = AvatarLibrary::load();
    let rig = &lib.rig;
    let bone = rig.names["mShoulderLeft"];
    let mut document = Document::new();
    document.range(0, 30);
    document.tracks.push(document::Track {
        bone,
        enabled: true,
        authored: true,
        motion: aurora_assets::anim::JointMotion {
            joint_name: rig.canonical_names[bone].clone(),
            priority: 3,
            rot_keys: [0.0, 0.5, 1.0]
                .into_iter()
                .map(|time| aurora_assets::anim::RotKey {
                    time,
                    rotation: Quat::IDENTITY,
                })
                .collect(),
            pos_keys: [0.0, 0.5, 1.0]
                .into_iter()
                .map(|time| aurora_assets::anim::PosKey {
                    time,
                    position: Vec3::ZERO,
                })
                .collect(),
        },
        interpolation: document::Interpolation::Linear,
        curve: document::Curve::default(),
        base_position: rig.local_pos[bone],
    });

    assert!(document.retime_keys_to_step(0.5, 1.5));
    let track = &document.tracks[0];
    assert_eq!(
        track.motion.rot_keys.iter().map(|key| key.time).collect::<Vec<_>>(),
        [0.0, 1.5, 3.0]
    );
    assert_eq!(
        track.motion.pos_keys.iter().map(|key| key.time).collect::<Vec<_>>(),
        [0.0, 1.5, 3.0]
    );
    assert_eq!(document.end, 90);
}

#[test]
fn retiming_rejects_collapsed_keys_without_partial_changes() {
    let lib = AvatarLibrary::load();
    let rig = &lib.rig;
    let bone = rig.names["mHead"];
    let mut document = Document::new();
    document.tracks.push(document::Track {
        bone,
        enabled: true,
        authored: true,
        motion: aurora_assets::anim::JointMotion {
            joint_name: rig.canonical_names[bone].clone(),
            priority: 3,
            rot_keys: [0.0, 1.0 / 30.0]
                .into_iter()
                .map(|time| aurora_assets::anim::RotKey {
                    time,
                    rotation: Quat::IDENTITY,
                })
                .collect(),
            pos_keys: Vec::new(),
        },
        interpolation: document::Interpolation::Linear,
        curve: document::Curve::default(),
        base_position: rig.local_pos[bone],
    });
    let before = document.tracks[0].motion.rot_keys.clone();

    assert!(!document.retime_keys_to_step(1.5, 0.1));
    assert_eq!(document.tracks[0].motion.rot_keys, before);
}

#[test]
fn studio_animation_timeline_stays_inside_narrow_viewports() {
    let world = World::new(Arc::new(AvatarLibrary::load()));
    let palette = crate::theme::Theme::default().palette();
    let mut editor = Editor {
        open: true,
        clip: State {
            active: true,
            document: Some(Arc::new(Document::new())),
            ..Default::default()
        },
        ..Default::default()
    };
    let id = egui::Id::unique("avatar-studio-animation-timeline-window-v3");
    for (width, height, zoom) in [
        (360.0, 720.0, 1.0),
        (640.0, 720.0, 1.0),
        (1280.0, 720.0, 1.0),
        (640.0, 720.0, 1.25),
        (800.0, 720.0, 1.5),
        (640.0, 480.0, 1.0),
        (640.0, 360.0, 1.0),
    ] {
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width, height));
        let mut input = egui::RawInput {
            screen_rect: Some(screen),
            ..Default::default()
        };
        if let Some(viewport) = input.viewports.get_mut(&egui::ViewportId::ROOT) {
            viewport.inner_rect = Some(screen);
        }
        let ctx = egui::Context::default();
        let mut run_frame = || {
            let mut output = ctx.run_ui(input.clone(), |ui| editor.studio_timeline_overlay(ui.ctx(), &palette, &world));
            output.textures_delta.clear();
        };
        run_frame();
        ctx.set_zoom_factor(zoom);
        run_frame();
        let timeline = ctx.memory(|memory| memory.area_rect(id)).expect("timeline overlay");
        let visible = ctx.content_rect();
        assert!(
            timeline.left() >= visible.left(),
            "left edge at {width}px at {zoom}x (context {visible:?}): {timeline:?}"
        );
        assert!(
            timeline.right() <= visible.right(),
            "right edge at {width}px at {zoom}x (context {visible:?}): {timeline:?}"
        );
        assert!(
            timeline.top() >= visible.top(),
            "top edge in {height}px-high window at {zoom}x (context {visible:?}): {timeline:?}"
        );
        assert!(
            timeline.bottom() <= visible.bottom(),
            "bottom edge in {height}px-high window at {zoom}x (context {visible:?}): {timeline:?}"
        );
    }
}

#[test]
fn closing_studio_timeline_releases_its_egui_hit_layer() {
    let world = World::new(Arc::new(AvatarLibrary::load()));
    let palette = crate::theme::Theme::default().palette();
    let mut editor = Editor {
        open: true,
        clip: State {
            active: true,
            document: Some(Arc::new(Document::new())),
            ..Default::default()
        },
        ..Default::default()
    };
    let ctx = egui::Context::default();
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1280.0, 720.0));
    let input = egui::RawInput {
        screen_rect: Some(screen),
        ..Default::default()
    };
    let id = egui::Id::unique("avatar-studio-animation-timeline-window-v3");
    let run_frame = |editor: &mut Editor| {
        let mut output = ctx.run_ui(input.clone(), |ui| editor.studio_timeline_overlay(ui.ctx(), &palette, &world));
        output.textures_delta.clear();
    };
    run_frame(&mut editor);
    assert!(ctx.memory(|memory| memory.areas().visible_layer_ids().iter().any(|layer| layer.id == id)));

    editor.clip.timeline_open = false;
    run_frame(&mut editor);
    run_frame(&mut editor);
    assert!(!ctx.memory(|memory| memory.areas().visible_layer_ids().iter().any(|layer| layer.id == id)));
}

#[test]
fn studio_timeline_key_hover_and_drag_move_the_key_under_the_pointer() {
    use crate::ui::widgets::elide_tests::Frames;
    let lib = Arc::new(AvatarLibrary::load());
    let rig = &lib.rig;
    let world = World::new(lib.clone());
    let head = rig.names["mHead"];
    let mut document = Document::new();
    document.range(0, 30);
    document
        .record(rig, &frame(&lib, &rig.local_rot, &rig.local_pos, &rig.scale), 0, &[head], &[])
        .unwrap();
    let mut rotations = rig.local_rot.clone();
    rotations[head] = Quat::from_rotation_z(0.4) * rotations[head];
    document
        .record(rig, &frame(&lib, &rotations, &rig.local_pos, &rig.scale), 30, &[head], &[])
        .unwrap();
    let mut editor = Editor {
        open: true,
        selected: Some(head),
        clip: State {
            active: true,
            document: Some(Arc::new(document)),
            ..Default::default()
        },
        ..Default::default()
    };
    editor.clip_seek(20);
    let palette = crate::theme::Theme::default().palette();
    let mut frames = Frames::new();
    let mut draw = |ui: &mut egui::Ui| editor.studio_timeline_overlay(ui.ctx(), &palette, &world);
    frames.run(Vec::new(), &mut draw);
    let shapes = frames.shapes(Vec::new(), &mut draw);
    let baseline = shapes
        .iter()
        .filter_map(|shape| {
            let egui::Shape::LineSegment { points, .. } = shape else {
                return None;
            };
            ((points[0].y - points[1].y).abs() < 0.1 && (points[1].x - points[0].x) > 80.0).then_some(*points)
        })
        .max_by(|a, b| a[0].y.total_cmp(&b[0].y))
        .expect("timeline track baseline");
    let key = egui::pos2(baseline[0].x + 1.0, baseline[0].y);
    let (_, hover) = frames.run_with_output(vec![egui::Event::PointerMoved(key)], &mut draw);
    assert_eq!(hover.cursor_icon, egui::CursorIcon::Grab);
    let texts = frames.hover(key, &mut draw);
    // the catalogue's text: the tests run in the system language
    let tip = aurora_i18n::tr!("anim-edit-keyframe-at", frame = 0);
    assert!(texts.iter().any(|text| text.source.contains(&tip)));
    let stable_shapes = frames.shapes(Vec::new(), &mut draw);
    let stable_baseline = stable_shapes
        .iter()
        .filter_map(|shape| {
            let egui::Shape::LineSegment { points, .. } = shape else {
                return None;
            };
            ((points[0].y - points[1].y).abs() < 0.1 && (points[1].x - points[0].x) > 80.0).then_some(*points)
        })
        .max_by(|a, b| a[0].y.total_cmp(&b[0].y))
        .expect("stable timeline track baseline");
    let destination = egui::pos2((stable_baseline[0].x + stable_baseline[1].x) * 0.5, stable_baseline[0].y);

    let button = |pos, pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    frames.run(vec![egui::Event::PointerMoved(key), button(key, true)], &mut draw);
    frames.run(vec![egui::Event::PointerMoved(key + egui::vec2(7.0, 0.0))], &mut draw);
    drop(draw);
    assert_eq!(editor.clip.drag_key, Some(((head, Channel::Both), 0, 0)));
    let mut draw = |ui: &mut egui::Ui| editor.studio_timeline_overlay(ui.ctx(), &palette, &world);
    let (_, dragging) = frames.run_with_output(vec![egui::Event::PointerMoved(destination)], &mut draw);
    assert_eq!(dragging.cursor_icon, egui::CursorIcon::Grabbing);
    frames.run(vec![button(destination, false)], &mut draw);

    let document = editor.clip.document.as_ref().unwrap();
    assert_eq!(document.frames(Some(head)), vec![15, 30]);
    assert_eq!(editor.clip.drag_key, None);
    // the playhead's line stays put instead of following the key over the lane
    assert_eq!(editor.clip.frame, 20);
}

/// The playhead's frames while the pointer drags along the frame ruler,
/// from a tenth to nine tenths of the lanes' width.
pub(super) fn ruler_drag_frames(editor: &mut Editor, world: &World) -> Vec<u32> {
    use crate::ui::widgets::elide_tests::Frames;
    let palette = crate::theme::Theme::default().palette();
    let mut frames = Frames::new();
    let (baseline, y) = {
        let mut draw = |ui: &mut egui::Ui| editor.studio_timeline_overlay(ui.ctx(), &palette, world);
        frames.run(Vec::new(), &mut draw);
        let shapes = frames.shapes(Vec::new(), &mut draw);
        let baseline = shapes
            .iter()
            .filter_map(|shape| {
                let egui::Shape::LineSegment { points, .. } = shape else {
                    return None;
                };
                ((points[0].y - points[1].y).abs() < 0.1 && (points[1].x - points[0].x) > 80.0).then_some(*points)
            })
            .max_by(|a, b| a[0].y.total_cmp(&b[0].y))
            .expect("lane baseline");
        // the ruler's middle: its visible range ("0–30") is written there
        let y = shapes
            .iter()
            .find_map(|shape| match shape {
                egui::Shape::Text(text) if text.galley.text().contains('\u{2013}') => Some(text.visual_bounding_rect().center().y),
                _ => None,
            })
            .expect("the ruler's range label");
        (baseline, y)
    };
    let button = |pos, pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    let at = |t: f32| egui::pos2(baseline[0].x + (baseline[1].x - baseline[0].x) * t, y);
    let mut reached = Vec::new();
    {
        let mut draw = |ui: &mut egui::Ui| editor.studio_timeline_overlay(ui.ctx(), &palette, world);
        frames.run(vec![egui::Event::PointerMoved(at(0.1)), button(at(0.1), true)], &mut draw);
    }
    for step in 2..=9 {
        {
            let mut draw = |ui: &mut egui::Ui| editor.studio_timeline_overlay(ui.ctx(), &palette, world);
            frames.run(vec![egui::Event::PointerMoved(at(step as f32 / 10.0))], &mut draw);
        }
        reached.push(editor.clip.frame);
    }
    let mut draw = |ui: &mut egui::Ui| editor.studio_timeline_overlay(ui.ctx(), &palette, world);
    frames.run(vec![button(at(0.9), false)], &mut draw);
    reached
}

#[test]
fn dragging_the_ruler_stops_on_every_frame_between_keys() {
    let lib = Arc::new(AvatarLibrary::load());
    let rig = &lib.rig;
    let world = World::new(lib.clone());
    let head = rig.names["mHead"];
    let mut document = Document::new();
    document.range(0, 30);
    let mut rotations = rig.local_rot.clone();
    for key in [0, 30] {
        rotations[head] = Quat::from_rotation_z(key as f32 * 0.01) * rig.local_rot[head];
        document
            .record(rig, &frame(&lib, &rotations, &rig.local_pos, &rig.scale), key, &[head], &[])
            .unwrap();
    }
    let mut editor = Editor {
        open: true,
        selected: Some(head),
        clip: State {
            active: true,
            document: Some(Arc::new(document)),
            ..Default::default()
        },
        ..Default::default()
    };
    let reached = ruler_drag_frames(&mut editor, &world);
    assert!(reached.windows(2).all(|w| w[0] < w[1]), "{reached:?}");
    assert!(reached.iter().any(|f| *f != 0 && *f != 30), "{reached:?}");
}

#[test]
fn studio_timeline_scrolls_when_the_animation_has_many_tracks() {
    use crate::ui::widgets::elide_tests::Frames;
    let lib = Arc::new(AvatarLibrary::load());
    let rig = &lib.rig;
    let world = World::new(lib.clone());
    let bones = (0..rig.len()).collect::<Vec<_>>();
    let mut document = Document::new();
    document.range(0, 30);
    let pose = frame(&lib, &rig.local_rot, &rig.local_pos, &rig.scale);
    document.record(rig, &pose, 0, &bones, &[]).unwrap();
    document.record(rig, &pose, 30, &bones, &[]).unwrap();
    let track_names = document
        .tracks
        .iter()
        .map(|track| track.motion.joint_name.clone())
        .collect::<std::collections::HashSet<_>>();
    let first_bone = bones[0];
    let mut editor = Editor {
        open: true,
        selected: Some(first_bone),
        clip: State {
            active: true,
            document: Some(Arc::new(document)),
            ..Default::default()
        },
        ..Default::default()
    };
    let palette = crate::theme::Theme::default().palette();
    let mut frames = Frames::new();
    let mut draw = |ui: &mut egui::Ui| editor.studio_timeline_overlay(ui.ctx(), &palette, &world);
    for _ in 0..3 {
        frames.run(Vec::new(), &mut draw);
    }
    let before = frames.run(Vec::new(), &mut draw);
    let visible_before = before.iter().filter(|text| track_names.contains(&text.source)).collect::<Vec<_>>();
    assert!(visible_before.len() < track_names.len(), "the timeline should clip excess tracks");
    let first_visible = visible_before.first().expect("a visible animation track");
    let pointer = first_visible.rect.center();
    let scroll = egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta: egui::vec2(0.0, -800.0),
        phase: egui::TouchPhase::Move,
        source: egui::MouseWheelSource::Wheel,
        modifiers: egui::Modifiers::NONE,
    };
    frames.run(vec![egui::Event::PointerMoved(pointer), scroll], &mut draw);
    let mut after = Vec::new();
    for _ in 0..6 {
        after = frames.run(Vec::new(), &mut draw);
    }
    let visible_after = after.iter().filter(|text| track_names.contains(&text.source)).collect::<Vec<_>>();
    assert_ne!(
        visible_after.first().map(|text| text.source.as_str()),
        visible_before.first().map(|text| text.source.as_str()),
        "scrolling over the timeline tracks should reveal later bones"
    );
}

#[test]
fn selected_avatar_frame_values_stay_still_until_the_playhead_moves() {
    let lib = Arc::new(AvatarLibrary::load());
    let rig = &lib.rig;
    let pelvis = rig.pelvis;
    let mut editor = Editor {
        selected: Some(pelvis),
        clip: State {
            active: true,
            document: Some(Arc::new(Document::new())),
            ..Default::default()
        },
        ..Default::default()
    };
    let mut live = frame(&lib, &rig.local_rot, &rig.local_pos, &rig.scale);

    editor.sync_clip_selection(&live);
    let paused_position = editor.position;
    let (scale, rotation, position) = live.joints[pelvis].to_scale_rotation_translation();
    live.joints[pelvis] = Mat4::from_scale_rotation_translation(scale, rotation, position + live.model.transform_vector3(Vec3::Z * 0.4));
    editor.sync_clip_selection(&live);
    assert_eq!(
        editor.position, paused_position,
        "live idle motion must not overwrite a paused edit value"
    );

    editor.clip.cursor = 15.0;
    editor.clip.frame = 15;
    editor.sync_clip_selection(&live);
    assert!(
        (editor.position.z - paused_position.z - 0.4).abs() < 0.0001,
        "seeking the playhead refreshes the selected joint's position"
    );

    editor.clip.playing = true;
    live.joints[pelvis] = Mat4::from_scale_rotation_translation(scale, rotation, position + live.model.transform_vector3(Vec3::Z * 0.8));
    editor.sync_clip_selection(&live);
    assert!(
        (editor.position.z - paused_position.z - 0.8).abs() < 0.0001,
        "playing preview continues to refresh the selected joint"
    );
}

#[test]
fn avatar_center_preview_and_project_round_trip_keep_root_relative_keys() {
    use aurora_assets::{JointMotion, anim::PosKey};

    let lib = AvatarLibrary::load();
    let rig = &lib.rig;
    let center = rig.names["Avatar Center"];
    let key = Vec3::new(0.4, -0.1, 0.2);
    let mut imported = Document::new().meta;
    imported.joints = vec![JointMotion {
        joint_name: "Avatar Center".to_owned(),
        priority: 4,
        rot_keys: Vec::new(),
        pos_keys: vec![PosKey { time: 0.0, position: key }],
    }];
    let document = Document::from_animation(imported, rig).unwrap();
    let saved = document.project_json().unwrap();
    let reopened = Document::from_project_json(&saved, rig).unwrap();
    assert_eq!(reopened.tracks[0].motion.pos_keys[0].position, key);
    let bytes = aurora_assets::import_animation::encode(&reopened.animation().unwrap()).unwrap();
    let exported = aurora_assets::anim::parse_animation_upload(&bytes).unwrap();
    assert!(exported.joints[0].pos_keys[0].position.abs_diff_eq(key, 0.0002));
    let sample = ik::animations::Sample {
        animation: Arc::new(BoundAnim::bind(exported, rig)),
        frame: 0,
        time_seconds: None,
    };
    let mut pose = ik::LocalPose {
        rotations: rig.local_rot.clone(),
        positions: rig.local_pos.clone(),
    };
    ik::animations::apply(rig, &mut pose, Vec3::Z * 0.37, &[sample]);
    assert!(pose.positions[center].abs_diff_eq(rig.local_pos[rig.pelvis] + key, 0.0002));
}

#[test]
fn pelvis_height_keys_lift_the_whole_avatar_in_the_native_animation() {
    let lib = AvatarLibrary::load();
    let rig = &lib.rig;
    let pelvis = rig.pelvis;
    let head = rig.names["mHead"];
    let mut document = Document::new();
    document.range(0, 30);
    document
        .record(rig, &frame(&lib, &rig.local_rot, &rig.local_pos, &rig.scale), 0, &[pelvis], &[])
        .unwrap();
    let mut jumping = rig.local_pos.clone();
    jumping[pelvis].z += 0.7;
    document
        .record(rig, &frame(&lib, &rig.local_rot, &jumping, &rig.scale), 15, &[pelvis], &[pelvis])
        .unwrap();
    document
        .record(
            rig,
            &frame(&lib, &rig.local_rot, &rig.local_pos, &rig.scale),
            30,
            &[pelvis],
            &[pelvis],
        )
        .unwrap();

    let encoded = aurora_assets::import_animation::encode(&document.animation().unwrap()).unwrap();
    let animation = aurora_assets::anim::parse_animation_upload(&encoded).unwrap();
    let sample = crate::scene::ik::animations::Sample {
        animation: Arc::new(crate::scene::anim::BoundAnim::bind(animation, rig)),
        frame: 15,
        time_seconds: Some(0.5),
    };
    let mut pose = ik::LocalPose {
        rotations: rig.local_rot.clone(),
        positions: rig.local_pos.clone(),
    };
    crate::scene::ik::animations::apply(rig, &mut pose, Vec3::ZERO, &[sample]);
    let baseline = rig.world_with(&rig.local_rot, Vec3::ZERO, &rig.local_pos, &rig.scale);
    let lifted = rig.world_with(&pose.rotations, Vec3::ZERO, &pose.positions, &rig.scale);
    assert!((lifted[head].w_axis.z - baseline[head].w_axis.z - 0.7).abs() < 0.001);
}

#[test]
fn animation_timeline_shortcuts_match_the_documented_commands() {
    use timeline::TimelineShortcut as Shortcut;
    let none = egui::Modifiers::NONE;
    let ctrl = egui::Modifiers {
        ctrl: true,
        ..Default::default()
    };
    let ctrl_shift = egui::Modifiers {
        ctrl: true,
        shift: true,
        ..Default::default()
    };
    let ctrl_alt = egui::Modifiers {
        ctrl: true,
        alt: true,
        ..Default::default()
    };

    assert_eq!(timeline::timeline_shortcut(egui::Key::Space, none), Some(Shortcut::PlayPause));
    assert_eq!(timeline::timeline_shortcut(egui::Key::Home, none), Some(Shortcut::Rewind));
    assert_eq!(timeline::timeline_shortcut(egui::Key::Delete, none), Some(Shortcut::DeleteKey));
    assert_eq!(timeline::timeline_shortcut(egui::Key::Z, ctrl), Some(Shortcut::Undo));
    assert_eq!(timeline::timeline_shortcut(egui::Key::Y, ctrl), Some(Shortcut::Redo));
    assert_eq!(timeline::timeline_shortcut(egui::Key::Z, ctrl_shift), Some(Shortcut::Redo));
    assert_eq!(timeline::timeline_shortcut(egui::Key::C, ctrl), Some(Shortcut::CopyPose));
    assert_eq!(timeline::timeline_shortcut(egui::Key::V, ctrl), Some(Shortcut::PastePose));
    assert_eq!(timeline::timeline_shortcut(egui::Key::S, ctrl), Some(Shortcut::SaveProject));
    assert_eq!(
        timeline::timeline_shortcut(egui::Key::ArrowLeft, none),
        Some(Shortcut::PreviousFrame)
    );
    assert_eq!(timeline::timeline_shortcut(egui::Key::ArrowRight, none), Some(Shortcut::NextFrame));
    assert_eq!(timeline::timeline_shortcut(egui::Key::K, none), Some(Shortcut::KeyBone));
    assert_eq!(timeline::timeline_shortcut(egui::Key::A, ctrl), Some(Shortcut::SelectAllKeys));
    assert_eq!(
        timeline::timeline_shortcut(egui::Key::Escape, none),
        Some(Shortcut::ClearKeySelection)
    );
    assert_eq!(timeline::timeline_shortcut(egui::Key::R, none), Some(Shortcut::ToggleTool));
    assert_eq!(timeline::timeline_shortcut(egui::Key::R, ctrl), None);
    assert_eq!(timeline::timeline_shortcut(egui::Key::A, none), None);
    assert_eq!(timeline::timeline_shortcut(egui::Key::Z, ctrl_alt), None);
    assert_eq!(timeline::timeline_shortcut(egui::Key::V, none), None);
    assert_eq!(timeline::timeline_shortcut(egui::Key::K, ctrl), None);
    assert_eq!(timeline::timeline_shortcut(egui::Key::ArrowLeft, ctrl), None);
}

#[test]
fn animation_timeline_shortcut_keys_follow_the_typed_character() {
    use winit::keyboard::{Key, NamedKey};

    for (typed, expected) in [
        ("z", egui::Key::Z),
        ("Z", egui::Key::Z),
        ("y", egui::Key::Y),
        ("Y", egui::Key::Y),
        ("c", egui::Key::C),
        ("v", egui::Key::V),
        ("s", egui::Key::S),
        ("k", egui::Key::K),
        ("K", egui::Key::K),
    ] {
        assert_eq!(timeline::timeline_key(&Key::Character(typed.into())), Some(expected));
    }
    assert_eq!(timeline::timeline_key(&Key::Named(NamedKey::Space)), Some(egui::Key::Space));
    assert_eq!(timeline::timeline_key(&Key::Named(NamedKey::Home)), Some(egui::Key::Home));
    assert_eq!(timeline::timeline_key(&Key::Named(NamedKey::Delete)), Some(egui::Key::Delete));
    assert_eq!(timeline::timeline_key(&Key::Named(NamedKey::ArrowLeft)), Some(egui::Key::ArrowLeft));
    assert_eq!(
        timeline::timeline_key(&Key::Named(NamedKey::ArrowRight)),
        Some(egui::Key::ArrowRight)
    );
    assert_eq!(timeline::timeline_key(&Key::Character("ß".into())), None);
}

#[test]
fn arrow_keys_step_one_frame_within_the_range_and_k_keys_the_selected_bone() {
    let mut document = Document::new();
    document.range(0, 30);
    let mut editor = Editor {
        open: true,
        selected: Some(7),
        clip: State {
            active: true,
            document: Some(Arc::new(document)),
            ..Default::default()
        },
        ..Default::default()
    };
    let ctx = egui::Context::default();
    let press = |editor: &mut Editor, key| assert!(editor.handle_timeline_shortcut(&ctx, key, egui::Modifiers::NONE));
    editor.clip_seek(10);

    press(&mut editor, egui::Key::ArrowRight);
    assert_eq!(editor.clip.frame, 11);
    press(&mut editor, egui::Key::ArrowLeft);
    press(&mut editor, egui::Key::ArrowLeft);
    assert_eq!(editor.clip.frame, 9);
    assert_eq!(editor.clip.cursor, 9.0, "the continuous playhead follows the step");

    editor.clip_seek(30);
    press(&mut editor, egui::Key::ArrowRight);
    assert_eq!(editor.clip.frame, 30, "stepping stops at the end of the range");
    editor.clip_seek(0);
    press(&mut editor, egui::Key::ArrowLeft);
    assert_eq!(editor.clip.frame, 0, "and at its start");
    assert_eq!(editor.clip.document.as_ref().unwrap().end, 30, "stepping never extends the range");

    editor.studio_toggle_clip_playback();
    press(&mut editor, egui::Key::ArrowRight);
    assert!(!editor.clip.playing, "stepping pauses playback");

    assert!(editor.clip.capture.is_none());
    press(&mut editor, egui::Key::K);
    assert!(matches!(editor.clip.capture, Some(Capture::Bone(7))));
    editor.clip.capture = None;
    editor.selected = None;
    assert!(
        !editor.handle_timeline_shortcut(&ctx, egui::Key::K, egui::Modifiers::NONE),
        "K without a selected bone is not the timeline's"
    );
    assert!(editor.clip.capture.is_none(), "K keys nothing without a selected bone");
}

#[test]
fn timeline_ruler_labels_stay_apart_at_every_zoom() {
    let steps = [1, 5, 10, 30, 60, 150, 300, 600];
    assert_eq!(timeline::ruler_tick_step(60.0), 1);
    assert_eq!(timeline::ruler_tick_step(20.0), 5);
    assert_eq!(timeline::ruler_tick_step(1.0), 60);
    assert_eq!(timeline::ruler_tick_step(0.01), 6000, "past the longest step, a multiple of it");
    assert_eq!(timeline::ruler_tick_step(0.0), 600);
    assert_eq!(timeline::ruler_tick_step(f32::NAN), 600);
    for points_per_frame in [0.03, 0.1, 0.17, 0.5, 2.0, 7.3, 16.6, 33.0, 80.0] {
        let step = timeline::ruler_tick_step(points_per_frame);
        assert!(step as f32 * points_per_frame >= 60.0, "{step} frames at {points_per_frame} points");
        if let Some(index) = steps.iter().position(|candidate| *candidate == step)
            && index > 0
        {
            assert!(
                steps[index - 1] as f32 * points_per_frame < 60.0,
                "the closest step that fits at {points_per_frame} points"
            );
        }
    }
    assert_eq!(timeline::ruler_minor_step(1), None);
    for step in steps.into_iter().skip(1).chain([1200, 6000]) {
        let minor = timeline::ruler_minor_step(step).expect("a minor step");
        assert!(minor < step && step % minor == 0, "{minor} divides {step}");
    }
}

#[test]
fn ctrl_wheel_zoom_keeps_the_frame_under_the_pointer() {
    let (zoom, start) = timeline::zoom_timeline_around(0, 1800, 1.0, 0, 0.25, 2.0);
    assert_eq!(zoom, 2.0);
    let (left, right) = timeline::timeline_view(0, 1800, zoom, start);
    let under_pointer = left as f32 + 0.25 * (right - left) as f32;
    assert!(
        (under_pointer - 450.0).abs() <= 1.0,
        "frame 450 stays under the pointer: {under_pointer}"
    );

    // frame 1035 sits at 90 % of the view 225..1125
    let (zoom, start) = timeline::zoom_timeline_around(0, 1800, zoom, start, 0.9, 1.5);
    assert_eq!(zoom, 3.0);
    let (left, right) = timeline::timeline_view(0, 1800, zoom, start);
    assert!((left as f32 + 0.9 * (right - left) as f32 - 1035.0).abs() <= 1.0);

    assert_eq!(timeline::zoom_timeline_around(0, 1800, 64.0, 0, 0.5, 4.0).0, 64.0);
    assert_eq!(timeline::zoom_timeline_around(0, 1800, 1.0, 0, 0.5, 0.25), (1.0, 0));
    assert_eq!(timeline::zoom_timeline_around(0, 1800, 2.0, 100, 0.5, f32::NAN), (2.0, 100));
    let (_, edge) = timeline::zoom_timeline_around(0, 1800, 1.0, 0, 1.0, 8.0);
    assert_eq!(
        timeline::timeline_view(0, 1800, 8.0, edge).1,
        1800,
        "zooming at the end keeps the end in view"
    );
}

#[test]
fn shift_wheel_pans_within_the_animation() {
    assert_eq!(timeline::pan_timeline(0, 1800, 4.0, 0, 100), 100);
    assert_eq!(timeline::pan_timeline(0, 1800, 4.0, 100, -500), 0);
    assert_eq!(timeline::pan_timeline(0, 1800, 4.0, 1000, 5000), 1350, "the view stops at the end");
    assert_eq!(timeline::pan_timeline(0, 1800, 1.0, 0, 300), 0, "nothing to pan at full view");
}

#[test]
fn ruler_and_lanes_share_one_frame_scale() {
    let lane = egui::Rect::from_min_size(egui::pos2(100.0, 0.0), egui::vec2(314.0, 20.0));
    let scale = timeline::FrameScale::new(lane, 0, 30);
    assert_eq!(scale.x(0.0), 107.0, "the first frame sits inside the lane's padding");
    assert_eq!(scale.x(30.0), 407.0);
    assert_eq!(scale.points_per_frame(), 10.0);
    assert!((scale.x(12.5) - 232.0).abs() < 1e-3, "a playing playhead sits between frames");
    assert_eq!(scale.frame_at(151.0), 4);
    assert_eq!(scale.frame_at(0.0), 0);
    assert_eq!(scale.frame_at(1000.0), 30);

    let keys = [0, 10, 20, 30];
    assert_eq!(timeline::key_under(&keys, &scale, 108.0), Some(0));
    assert_eq!(timeline::key_under(&keys, &scale, 212.0), Some(10));
    assert_eq!(
        timeline::key_under(&keys, &scale, 213.0),
        None,
        "beyond half a frame past the diamond"
    );
    assert_eq!(timeline::key_under(&keys, &scale, 157.0), None);
    let zoomed = timeline::FrameScale::new(lane, 10, 20);
    assert_eq!(timeline::key_under(&keys, &zoomed, 100.0), Some(10), "only the visible keys");
    assert_eq!(timeline::key_under(&[0, 30], &zoomed, 107.0), None);
    assert_eq!(
        timeline::key_under(&keys, &zoomed, 115.0),
        Some(10),
        "the full reach when zoomed in"
    );
    // keys a few frames apart, zoomed out: a click between two keys is the
    // frame under it, not the nearest key
    let packed = timeline::FrameScale::new(lane, 0, 120);
    assert_eq!(packed.points_per_frame(), 2.5);
    assert_eq!(timeline::key_under(&[0, 4, 8], &packed, 112.0), None, "frame 2");
    assert_eq!(timeline::key_under(&[0, 4, 8], &packed, 111.0), Some(0), "on the diamond");
    // the playhead line takes a press before a key under it
    assert!(timeline::on_playhead(&scale, 10.0, 211.0));
    assert!(timeline::on_playhead(&scale, 12.5, 228.0), "between frames while playing");
    assert!(!timeline::on_playhead(&scale, 10.0, 213.0));
}

#[test]
fn previous_and_next_key_follow_the_selected_bone_or_every_keyed_bone() {
    let track = |bone, authored, keys: &[u32]| TimelineTrack {
        bone,
        name: format!("bone {bone}"),
        enabled: true,
        authored,
        keys: keys.to_vec(),
        rotation: keys.to_vec(),
        location: Vec::new(),
    };
    let tracks = [track(1, true, &[0, 30, 60]), track(2, true, &[0, 45]), track(3, false, &[0, 10])];
    assert_eq!(timeline::neighbour_key(&tracks, Some(1), 30, true), Some(60));
    assert_eq!(timeline::neighbour_key(&tracks, Some(1), 30, false), Some(0));
    assert_eq!(timeline::neighbour_key(&tracks, Some(1), 60, true), None);
    assert_eq!(
        timeline::neighbour_key(&tracks, Some(3), 0, true),
        Some(10),
        "a selected bone's own track"
    );
    assert_eq!(timeline::neighbour_key(&tracks, None, 30, true), Some(45));
    assert_eq!(timeline::neighbour_key(&tracks, None, 50, false), Some(45));
    assert_eq!(
        timeline::neighbour_key(&tracks, None, 5, true),
        Some(30),
        "the hidden rest key of an untouched bone is skipped"
    );
    assert_eq!(
        timeline::neighbour_key(&tracks, Some(9), 5, true),
        Some(30),
        "a bone without a track"
    );
}

#[test]
fn frame_keys_ignore_the_hidden_rest_pose_of_a_fresh_draft() {
    let lib = Arc::new(AvatarLibrary::load());
    let rig = &lib.rig;
    let head = rig.names["mHead"];
    let bones = (0..rig.len()).collect::<Vec<_>>();
    let mut document = Document::new();
    document
        .record(rig, &frame(&lib, &rig.local_rot, &rig.local_pos, &rig.scale), 0, &bones, &[])
        .unwrap();
    for track in &mut document.tracks {
        track.authored = false;
    }
    let mut editor = Editor {
        open: true,
        selected: Some(head),
        clip: State {
            active: true,
            document: Some(Arc::new(document)),
            ..Default::default()
        },
        ..Default::default()
    };
    assert!(!editor.clip.has_key(None, 0), "no key of the frame on a fresh draft");
    assert!(
        editor.clip.has_key(Some(head), 0),
        "the selected bone's lane still shows its rest key"
    );

    let tracks = editor.clip.document.as_ref().unwrap().tracks.len();
    editor.studio_delete_clip_keyframe();
    let document = editor.clip.document.as_ref().unwrap();
    assert_eq!(document.tracks.len(), tracks);
    assert!(
        document.tracks.iter().all(|track| !track.motion.rot_keys.is_empty()),
        "deleting the frame's keys keeps the rest pose of the untouched bones"
    );
    assert_eq!(document.frames(None), vec![0]);

    // Delete on the selected bone leaves its rest key too: it is not a key
    // the user recorded, and nothing is added to the undo history.
    assert!(!editor.clip.has_authored_key(head, 0));
    editor.studio_delete_selected_clip_bone_keyframe();
    assert!(editor.clip.has_key(Some(head), 0));
    assert!(editor.clip.undo.len() <= 1, "only the frame delete above may have checkpointed");
}

#[test]
fn releasing_a_key_drag_commits_the_frame_it_reached() {
    let lib = Arc::new(AvatarLibrary::load());
    let rig = &lib.rig;
    let head = rig.names["mHead"];
    let mut document = Document::new();
    document.range(0, 30);
    let mut rotations = rig.local_rot.clone();
    for at in [0, 30] {
        rotations[head] = Quat::from_rotation_z(at as f32 / 60.0) * rig.local_rot[head];
        document
            .record(rig, &frame(&lib, &rotations, &rig.local_pos, &rig.scale), at, &[head], &[])
            .unwrap();
    }
    let mut editor = Editor {
        open: true,
        clip: State {
            active: true,
            document: Some(Arc::new(document)),
            drag_key: Some(((head, Channel::Both), 0, 15)),
            ..Default::default()
        },
        ..Default::default()
    };

    editor.finish_timeline_key_drag(true);
    assert_eq!(
        editor.clip.drag_key,
        Some(((head, Channel::Both), 0, 15)),
        "the drag goes on while the button is down"
    );
    assert!(editor.clip.undo.is_empty());

    // no pointer position is needed at the release: the drag's frame is kept
    editor.finish_timeline_key_drag(false);
    assert_eq!(editor.clip.document.as_ref().unwrap().frames(Some(head)), vec![15, 30]);
    assert_eq!(editor.clip.drag_key, None);
    assert_eq!(editor.clip.undo.len(), 1);
    assert_eq!(editor.clip.frame, 0, "moving a key leaves the playhead where it was");
}

#[test]
fn dragging_the_auto_key_step_fills_one_undo_entry() {
    use crate::ui::widgets::elide_tests::Frames;
    let world = World::new(Arc::new(AvatarLibrary::load()));
    let mut document = Document::new();
    document.auto_keyframe = true;
    let mut editor = Editor {
        open: true,
        clip: State {
            active: true,
            document: Some(Arc::new(document)),
            ..Default::default()
        },
        ..Default::default()
    };
    let palette = crate::theme::Theme::default().palette();
    let mut frames = Frames::new();
    let mut draw = |ui: &mut egui::Ui| editor.studio_timeline_overlay(ui.ctx(), &palette, &world);
    frames.run(Vec::new(), &mut draw);
    let texts = frames.run(Vec::new(), &mut draw);
    let step = texts
        .iter()
        .find(|text| text.source.starts_with("0.5"))
        .expect("the auto-key step value")
        .rect
        .center();
    let button = |pos, pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    frames.run(vec![egui::Event::PointerMoved(step), button(step, true)], &mut draw);
    for offset in 1..=6 {
        frames.run(
            vec![egui::Event::PointerMoved(step + egui::vec2(8.0 * offset as f32, 0.0))],
            &mut draw,
        );
    }
    frames.run(vec![button(step + egui::vec2(48.0, 0.0), false)], &mut draw);
    drop(draw);

    let seconds = editor.clip.document.as_ref().unwrap().auto_key_advance_seconds;
    assert!(seconds > 0.5, "the drag changed the step: {seconds}");
    assert_eq!(editor.clip.undo.len(), 1, "one undo entry for the whole drag");
}

#[test]
fn the_playhead_crosses_the_ruler_and_the_lanes_at_the_frame_scale_of_both() {
    use crate::ui::widgets::elide_tests::Frames;
    let lib = Arc::new(AvatarLibrary::load());
    let rig = &lib.rig;
    let world = World::new(lib.clone());
    let head = rig.names["mHead"];
    let mut document = Document::new();
    document.range(0, 30);
    document
        .record(rig, &frame(&lib, &rig.local_rot, &rig.local_pos, &rig.scale), 0, &[head], &[])
        .unwrap();
    let mut editor = Editor {
        open: true,
        selected: Some(head),
        clip: State {
            active: true,
            document: Some(Arc::new(document)),
            frame: 10,
            cursor: 10.5,
            ..Default::default()
        },
        ..Default::default()
    };
    let palette = crate::theme::Theme::default().palette();
    let mut frames = Frames::new();
    let mut draw = |ui: &mut egui::Ui| editor.studio_timeline_overlay(ui.ctx(), &palette, &world);
    frames.run(Vec::new(), &mut draw);
    let shapes = frames.shapes(Vec::new(), &mut draw);
    let segments = shapes
        .iter()
        .filter_map(|shape| match shape {
            egui::Shape::LineSegment { points, stroke } => Some((*points, *stroke)),
            _ => None,
        })
        .collect::<Vec<_>>();
    let baseline = segments
        .iter()
        .map(|(points, _)| *points)
        .filter(|points| (points[0].y - points[1].y).abs() < 0.1 && (points[1].x - points[0].x) > 80.0)
        .max_by(|a, b| a[0].y.total_cmp(&b[0].y))
        .expect("the head lane's baseline");
    let playhead = segments
        .iter()
        .find(|(points, stroke)| stroke.color == palette.teal && (points[0].x - points[1].x).abs() < 0.1)
        .map(|(points, _)| *points)
        .expect("the playhead line");
    let expected = baseline[0].x + (baseline[1].x - baseline[0].x) * 10.5 / 30.0;
    assert!(
        (playhead[0].x - expected).abs() < 0.5,
        "the playhead sits at the continuous cursor on the lane's scale: {} vs {expected}",
        playhead[0].x
    );
    let (top, bottom) = (playhead[0].y.min(playhead[1].y), playhead[0].y.max(playhead[1].y));
    assert!(
        top < baseline[0].y - 20.0 && bottom > baseline[0].y,
        "one line from the ruler down through the lane"
    );

    let texts = frames.run(Vec::new(), &mut draw);
    let zero = texts
        .iter()
        .find(|text| text.source == "0")
        .expect("the ruler's first frame number");
    assert!(
        (zero.rect.center().x - baseline[0].x).abs() < 1.0,
        "the ruler's frame 0 stands over the lane's frame 0"
    );
}

#[test]
fn automatic_key_capture_waits_for_release_and_scrubbing_cancels_pending_capture() {
    let mut clip = State {
        auto_key_pending: true,
        ..Default::default()
    };
    clip.modified.insert(17);

    clip.finish_auto_key_on_release(true);
    assert!(clip.auto_key_pending, "hold the edit until the drag ends");
    assert!(clip.capture.is_none(), "do not key intermediate drag samples");

    clip.finish_auto_key_on_release(false);
    assert!(!clip.auto_key_pending);
    assert!(matches!(clip.capture, Some(Capture::AutoKeyModified)));

    clip.seek(30);
    assert!(!clip.auto_key_pending, "moving the playhead cancels stale auto-key work");
    assert!(clip.modified.is_empty());
    assert!(clip.capture.is_none());
}

#[test]
fn leaving_the_clip_editor_discards_pending_auto_key_work() {
    let mut editor = Editor {
        clip: State {
            active: true,
            auto_key_pending: true,
            ..Default::default()
        },
        ..Default::default()
    };
    editor.clip.modified.insert(17);
    editor.clip.translations.insert(17);
    editor.clip.capture = Some(Capture::Modified);

    editor.leave_clip();

    assert!(!editor.clip.active);
    assert!(!editor.clip.auto_key_pending);
    assert!(editor.clip.modified.is_empty());
    assert!(editor.clip.translations.is_empty());
    assert!(editor.clip.capture.is_none());
}

#[test]
fn animation_editor_disables_pose_only_scale_mode_and_restores_it_on_exit() {
    let lib = Arc::new(AvatarLibrary::load());
    let rig = lib.rig.clone();
    let mut world = World::new(lib.clone());
    based(&mut world, &rig.local_rot, &rig.local_pos);
    let frame = frame(&lib, &rig.local_rot, &rig.local_pos, &rig.scale);
    let mut editor = Editor::default();
    editor.toggle();
    editor.poser.transform = 2;

    editor.enter_clip(&world, &frame);

    assert!(editor.clip.active);
    assert_eq!(editor.poser.transform, 0, "native clips cannot key joint scale");
    assert!(matches!(editor.tool, Tool::Rotate));
    assert_eq!(editor.clip.saved_pose_transform, Some(2));

    editor.leave_clip();

    assert_eq!(editor.poser.transform, 2, "restore the static Poser tool the user selected");
    assert!(matches!(editor.tool, Tool::Move));
    assert_eq!(editor.clip.saved_pose_transform, None);
}

#[test]
fn timeline_shortcuts_yield_to_focused_controls_and_run_when_the_editor_owns_input() {
    let mut editor = Editor {
        open: true,
        clip: State {
            active: true,
            document: Some(Arc::new(Document::new())),
            ..Default::default()
        },
        ..Default::default()
    };
    let ctx = egui::Context::default();
    let text_field = egui::Id::unique("animation-name-field");
    ctx.memory_mut(|memory| memory.request_focus(text_field));

    assert!(
        !editor.handle_timeline_shortcut(&ctx, egui::Key::Space, egui::Modifiers::NONE),
        "a focused editor field owns Space"
    );
    assert!(!editor.clip.playing);

    ctx.memory_mut(|memory| memory.surrender_focus(text_field));
    assert!(editor.handle_timeline_shortcut(&ctx, egui::Key::Space, egui::Modifiers::NONE));
    assert!(editor.clip.playing, "the editor handles Space when no control owns focus");
}

#[test]
fn undo_and_redo_history_is_scoped_to_the_current_animation_draft() {
    let mut state = State {
        document: Some(Arc::new(Document::new())),
        ..Default::default()
    };
    state.checkpoint();
    if let Some(document) = &mut state.document {
        Arc::make_mut(document).name = "Edited draft".into();
    }
    assert!(state.undo());
    assert_eq!(state.document.as_ref().unwrap().name, aurora_i18n::tr!("anim-edit-new-name"));
    assert!(state.redo());
    assert_eq!(state.document.as_ref().unwrap().name, "Edited draft");

    state.document = Some(Arc::new(Document::new()));
    state.clear_undo_history();
    assert!(!state.undo(), "a new draft must not restore the previous draft");
    assert!(!state.redo(), "a new draft must not replay the previous draft");
}

#[test]
fn cancelling_a_file_dialog_keeps_the_active_draft_and_clears_busy_state() {
    let lib = Arc::new(AvatarLibrary::load());
    let document = Arc::new(Document::new());
    let name = document.name.clone();
    let mut state = State {
        document: Some(document.clone()),
        busy: true,
        preview_revision: Some(0),
        ..Default::default()
    };
    state.tx.send(files::Output::Cancelled).unwrap();

    let (jobs, _) = Jobs::new();
    let context = egui::Context::default();
    state.tick(&jobs, &context, lib.rig.clone(), lib.skeleton.as_ref());

    assert!(!state.busy);
    assert!(
        Arc::ptr_eq(state.document.as_ref().unwrap(), &document),
        "cancelling load or save leaves the current draft untouched"
    );
    assert_eq!(state.document.as_ref().unwrap().name, name);
}

#[test]
fn starting_a_file_action_clears_feedback_from_the_previous_operation() {
    let mut editor = Editor::default();
    editor.clip.message = Some("Saved old project".into());
    editor.clip.error = Some("Old error".into());

    editor.queue_studio_file_action(files::Action::LoadProject);

    assert!(editor.clip.busy);
    assert!(editor.clip.export.is_some());
    assert!(editor.clip.message.is_none());
    assert!(editor.clip.error.is_none());
}

#[test]
fn timeline_interpolation_modes_are_distinct_and_native_easing_is_baked_at_sixty_hz() {
    let lib = AvatarLibrary::load();
    let rig = &lib.rig;
    let head = rig.names["mHead"];
    let mut rotations = rig.local_rot.clone();
    let mut doc = Document::new();
    doc.range(0, 60);
    doc.record(rig, &frame(&lib, &rotations, &rig.local_pos, &rig.scale), 0, &[head], &[])
        .unwrap();
    rotations[head] = Quat::from_rotation_z(1.0) * rotations[head];
    doc.record(rig, &frame(&lib, &rotations, &rig.local_pos, &rig.scale), 60, &[head], &[])
        .unwrap();
    {
        let track = &mut doc.tracks[0];
        track.interpolation = document::Interpolation::Smooth;
        let quarter = track.rotation_at(0.5).expect("quarter sample");
        assert!(quarter.dot(Quat::from_rotation_z(0.15625) * rig.local_rot[head]).abs() > 0.9999);
        track.interpolation = document::Interpolation::Linear;
        let quarter = track.rotation_at(0.5).expect("linear quarter sample");
        assert!(quarter.dot(Quat::from_rotation_z(0.25) * rig.local_rot[head]).abs() > 0.9999);
        track.interpolation = document::Interpolation::Stepped;
        let quarter = track.rotation_at(0.5).expect("stepped quarter sample");
        assert!(quarter.dot(rig.local_rot[head]).abs() > 0.99999);
        track.interpolation = document::Interpolation::Curve;
        track.curve = document::Curve { start: 0.1, end: 0.2 };
        let quarter = track.rotation_at(0.5).expect("custom curve quarter sample");
        assert!(quarter.dot(Quat::from_rotation_z(0.0859375) * rig.local_rot[head]).abs() > 0.9999);
    }
    let custom_curve = doc.animation().unwrap();
    assert_eq!(custom_curve.joints[0].rot_keys.len(), 121);
    assert!(
        custom_curve.joints[0].rot_keys[30]
            .rotation
            .dot(Quat::from_rotation_z(0.0859375) * rig.local_rot[head])
            .abs()
            > 0.9999
    );
    let encoded = aurora_assets::import_animation::encode(&custom_curve).unwrap();
    let exported = aurora_assets::anim::parse_animation_upload(&encoded).unwrap();
    let exported_joint = exported
        .joints
        .iter()
        .find(|joint| joint.joint_name == rig.canonical_names[head])
        .expect("exported head track");
    assert_eq!(exported_joint.rot_keys.len(), 121);
    assert!(
        exported_joint.rot_keys[30]
            .rotation
            .dot(Quat::from_rotation_z(0.0859375) * rig.local_rot[head])
            .abs()
            > 0.999
    );
    doc.tracks[0].interpolation = document::Interpolation::Smooth;
    let baked = doc.animation().unwrap();
    assert_eq!(baked.joints[0].rot_keys.len(), 121);
    assert_eq!(baked.joints[0].rot_keys[30].time, 0.5);
}

#[test]
fn animation_preview_samples_the_fractional_playhead_between_timeline_frames() {
    let lib = Arc::new(AvatarLibrary::load());
    let rig = &lib.rig;
    let head = rig.names["mHead"];
    let mut rotations = rig.local_rot.clone();
    let mut document = Document::new();
    document
        .record(rig, &frame(&lib, &rotations, &rig.local_pos, &rig.scale), 0, &[head], &[])
        .unwrap();
    rotations[head] = Quat::from_rotation_z(1.0) * rig.local_rot[head];
    document
        .record(rig, &frame(&lib, &rotations, &rig.local_pos, &rig.scale), 30, &[head], &[])
        .unwrap();
    let bound = Arc::new(BoundAnim::bind(document.preview().unwrap(), rig));
    let mut state = State {
        active: true,
        document: Some(Arc::new(document)),
        preview: Some(Preview {
            revision: 0,
            start: 0,
            end: 900,
            bound,
        }),
        ..Default::default()
    };
    state.frame = 0;
    state.cursor = 0.5;

    let sample = state.sample().pop().unwrap();
    assert_eq!(sample.frame, 1);
    assert!((sample.time_seconds.unwrap() - (0.5 / FPS)).abs() < 1e-6);
}

#[test]
fn timeline_playback_loop_supports_full_range_or_last_authored_key() {
    let lib = AvatarLibrary::load();
    let rig = &lib.rig;
    let head = rig.names["mHead"];
    let mut rotations = rig.local_rot.clone();
    let mut document = Document::new();
    document.fps = 10;
    document.start = 10;
    document.end = 40;
    document
        .record(rig, &frame(&lib, &rotations, &rig.local_pos, &rig.scale), 10, &[head], &[])
        .unwrap();
    rotations[head] = Quat::from_rotation_z(0.5) * rotations[head];
    document
        .record(rig, &frame(&lib, &rotations, &rig.local_pos, &rig.scale), 25, &[head], &[])
        .unwrap();

    let (cursor, playing) = advance_playhead(15.0, 4.0, &document, true, true);
    assert!(playing);
    assert!(
        (cursor - 23.0).abs() < 1e-9,
        "playback wraps after the last key, not the timeline end"
    );

    let (cursor, playing) = advance_playhead(35.0, 0.7, &document, true, false);
    assert!(playing);
    assert!((cursor - 12.0).abs() < 1e-9, "full-timeline mode keeps the existing loop range");

    let (cursor, playing) = advance_playhead(35.0, 0.7, &document, false, false);
    assert!(!playing);
    assert_eq!(cursor, 40.0);
}

#[test]
fn auto_key_advance_uses_the_selected_step_and_extends_the_timeline_when_needed() {
    let mut document = Document::new();
    document.fps = 30;
    document.range(0, 30);
    assert_eq!(document.auto_key_advance_seconds, 0.5);
    assert_eq!(next_auto_key_frame(&mut document, 0), Some(15));
    assert_eq!(document.end, 30);

    document.auto_key_advance_seconds = 0.2;
    assert_eq!(next_auto_key_frame(&mut document, 15), Some(21));
    assert_eq!(document.end, 30, "the next pose remains inside the visible timeline range");

    let mut at_limit = Document::new();
    at_limit.fps = 30;
    let max_frame = at_limit.max_frame();
    assert_eq!(next_auto_key_frame(&mut at_limit, max_frame), None);
}

#[test]
fn loop_end_uses_the_last_enabled_authored_rotation_or_position_key() {
    let lib = AvatarLibrary::load();
    let rig = &lib.rig;
    let head = rig.names["mHead"];
    let pelvis = rig.pelvis;
    let mut rotations = rig.local_rot.clone();
    let mut document = Document::new();
    document.end = 1800;
    document
        .record(rig, &frame(&lib, &rotations, &rig.local_pos, &rig.scale), 0, &[head], &[])
        .unwrap();
    rotations[head] = Quat::from_rotation_z(0.8) * rotations[head];
    document
        .record(rig, &frame(&lib, &rotations, &rig.local_pos, &rig.scale), 30, &[head], &[])
        .unwrap();
    document
        .record(rig, &frame(&lib, &rotations, &rig.local_pos, &rig.scale), 75, &[pelvis], &[pelvis])
        .unwrap();

    assert_eq!(document.last_authored_keyframe(), Some(75));
    document.tracks.iter_mut().find(|track| track.bone == pelvis).unwrap().enabled = false;
    assert_eq!(document.last_authored_keyframe(), Some(30));
    document.tracks.iter_mut().find(|track| track.bone == head).unwrap().authored = false;
    assert_eq!(
        document.last_authored_keyframe(),
        None,
        "untouched baseline tracks do not shorten the loop"
    );
}

#[test]
fn upload_export_ends_at_the_last_authored_key_when_last_key_looping_is_selected() {
    let lib = AvatarLibrary::load();
    let rig = &lib.rig;
    let head = rig.names["mHead"];
    let mut document = Document::new();
    document.range(0, 30 * 30);
    document
        .record(rig, &frame(&lib, &rig.local_rot, &rig.local_pos, &rig.scale), 0, &[head], &[])
        .unwrap();
    let mut rotations = rig.local_rot.clone();
    rotations[head] = Quat::from_rotation_z(0.6) * rotations[head];
    document
        .record(rig, &frame(&lib, &rotations, &rig.local_pos, &rig.scale), 30, &[head], &[])
        .unwrap();

    let full = document.animation_for_export(false).unwrap();
    assert_eq!(full.duration, 30.0);
    assert_eq!(document.end, 900, "export preparation must not shorten the editable project");

    let last_key_loop = document.animation_for_export(true).unwrap();
    let expected_duration = 31.0 / 30.0;
    assert!((last_key_loop.duration - expected_duration).abs() < 0.0001);
    assert_eq!(last_key_loop.loop_out, last_key_loop.duration);
    assert!(last_key_loop.looping);
    let encoded = aurora_assets::import_animation::encode(&last_key_loop).unwrap();
    let uploaded = aurora_assets::anim::parse_animation_upload(&encoded).unwrap();
    assert!((uploaded.duration - expected_duration).abs() < 0.0001);
    assert_eq!(document.end, 900, "the editor timeline remains at its original length");
}

/// A photo of a frozen world is drawn in several frames, of one pose.
#[test]
fn a_clip_waits_while_the_world_is_frozen() {
    let lib = std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load());
    let world = World::new(lib);
    let mut document = Document::new();
    document.range(0, 300);
    let mut editor = Editor {
        clip: State {
            active: true,
            document: Some(Arc::new(document)),
            cursor: 10.0,
            frame: 10,
            playing: true,
            ..Default::default()
        },
        ..Default::default()
    };
    let ctx = egui::Context::default();
    let (jobs, _) = Jobs::new();
    let _inline = crate::scene::jobs::execute_inline_on_this_thread();
    let tick = |editor: &mut Editor, seconds: f32| {
        // (as if the last frame was so long ago)
        editor.clip.at = Instant::now().checked_sub(std::time::Duration::from_secs_f32(seconds));
        editor.tick_clip(&jobs, &ctx, &world);
        editor.clip.cursor
    };
    let start = tick(&mut editor, 0.1);
    assert!(start > 10.5, "it plays");
    editor.hold_clip(true);
    for _ in 0..3 {
        assert_eq!(tick(&mut editor, 1.0), start);
    }
    assert!(editor.clip.playing);
    editor.hold_clip(false);
    let after = tick(&mut editor, 0.1);
    assert!(after > start && after < start + 6.0, "from there, without a jump: {start} {after}");
}

#[test]
fn playback_pause_resumes_fractional_time_and_restarts_from_clip_start_at_the_end() {
    let mut document = Document::new();
    document.range(10, 40);
    let mut editor = Editor {
        clip: State {
            active: true,
            document: Some(Arc::new(document)),
            frame: 15,
            cursor: 15.25,
            ..Default::default()
        },
        ..Default::default()
    };

    editor.studio_toggle_clip_playback();
    assert!(editor.clip.playing);
    assert_eq!(editor.clip.cursor, 15.25, "play starts from the selected sub-frame time");

    editor.clip.cursor = 17.5;
    editor.clip.frame = 18;
    editor.studio_toggle_clip_playback();
    assert!(!editor.clip.playing);
    assert_eq!(editor.clip.cursor, 17.5, "pause preserves sub-frame progress");
    editor.studio_toggle_clip_playback();
    assert!(editor.clip.playing);
    assert_eq!(editor.clip.cursor, 17.5, "resume continues from the same sub-frame time");

    editor.clip.playing = false;
    editor.clip.frame = 40;
    editor.clip.cursor = 39.75;
    editor.studio_toggle_clip_playback();
    assert!(editor.clip.playing);
    assert_eq!(editor.clip.frame, 40, "the rounded display may reach the end early");
    assert_eq!(editor.clip.cursor, 39.75, "playback must preserve the actual pre-end cursor");
    editor.studio_toggle_clip_playback();

    editor.clip.playing = false;
    editor.clip.frame = 40;
    editor.clip.cursor = 40.0;
    editor.studio_toggle_clip_playback();
    assert!(editor.clip.playing);
    assert_eq!(editor.clip.frame, 10);
    assert_eq!(editor.clip.cursor, 10.0, "a completed clip restarts at its trimmed start");
}

#[test]
fn one_frame_loop_preserves_fades_longer_than_its_period() {
    let mut document = Document::new();
    document.range(0, 1);
    document.meta.looping = true;
    document.meta.ease_in = 1.25;
    document.meta.ease_out = 12.5;
    document.timing();
    let animation = document.preview().expect("loop preview");
    assert_eq!((animation.ease_in, animation.ease_out), (1.25, 12.5));
    document.meta.looping = false;
    document.timing();
    assert!(document.meta.ease_in + document.meta.ease_out <= document.meta.duration + 1e-6);
}

/// A second couple of the same name in the same folder takes its own name.
#[test]
fn a_couple_never_replaces_an_earlier_one() {
    let dir = std::env::temp_dir().join(format!("aurora-couple-{}", Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    assert_eq!(files::free_couple_name(&dir, "Hug", "anim"), "Hug");
    std::fs::write(dir.join("Hug B.anim"), "older").unwrap();
    assert_eq!(files::free_couple_name(&dir, "Hug", "anim"), "Hug 2");
    assert_eq!(files::free_couple_name(&dir, "Hug", "bvh"), "Hug");
    std::fs::write(dir.join("Hug placement.txt"), "older").unwrap();
    std::fs::write(dir.join("Hug 2 A.anim"), "older").unwrap();
    assert_eq!(files::free_couple_name(&dir, "Hug", "anim"), "Hug 3");
    assert_eq!(files::free_couple_name(&dir, "Hug", "bvh"), "Hug 2");
    std::fs::remove_dir_all(&dir).unwrap();
}

/// The last frame's start plus a frame can round past the end of the clip.
#[test]
fn the_loop_window_holds_at_every_rate_and_length() {
    for fps in 1..=60 {
        for frames in 1..=120 {
            let mut document = Document::new();
            document.set_fps(fps);
            document.range(0, frames);
            document.meta.looping = true;
            document.meta.loop_in = f32::MAX;
            document.meta.loop_out = 0.0;
            document.timing();
            let meta = &document.meta;
            assert!(
                0.0 <= meta.loop_in && meta.loop_in < meta.loop_out && meta.loop_out <= meta.duration,
                "{fps} fps, {frames} frames: {} to {} of {}",
                meta.loop_in,
                meta.loop_out,
                meta.duration
            );
        }
    }
}

#[test]
fn edited_loop_metadata_keeps_a_valid_loop_window() {
    let mut document = Document::new();
    document.range(0, 30);
    document.meta.looping = true;
    document.meta.loop_in = 0.8;
    document.meta.loop_out = 0.4;
    document.timing();

    let animation = document.preview().expect("an empty preview is valid");
    let (start, end) = animation.loop_range().expect("looping needs a valid window");
    assert_eq!(start, 0.8);
    assert!(end > start);
    assert!(end - start + 1.0e-6 >= 1.0 / document.fps as f32);
}

#[test]
fn animation_file_reads_stop_at_the_configured_size_limit() {
    assert_eq!(files::read_bounded(&b"1234"[..], 4).unwrap(), b"1234");
    assert_eq!(
        files::read_bounded(&b"12345"[..], 4).unwrap_err(),
        aurora_i18n::text("anim-edit-file-too-large")
    );
}

#[test]
fn timeline_track_rows_are_reused_until_the_document_changes() {
    let lib = Arc::new(AvatarLibrary::load());
    let rig = &lib.rig;
    let head = rig.names["mHead"];
    let mut rotations = rig.local_rot.clone();
    let mut document = Document::new();
    for (at, angle) in [(0, 0.0), (30, 0.4)] {
        rotations[head] = Quat::from_rotation_z(angle) * rig.local_rot[head];
        document
            .record(rig, &frame(&lib, &rotations, &rig.local_pos, &rig.scale), at, &[head], &[])
            .unwrap();
    }
    let mut state = State {
        document: Some(Arc::new(document)),
        ..Default::default()
    };
    let first = state.timeline_tracks().unwrap();
    let second = state.timeline_tracks().unwrap();
    assert!(Arc::ptr_eq(&first, &second), "unchanged timeline rows reuse the same snapshot");
    assert_eq!(first[0].keys, [0, 30]);
    assert!(state.has_key(Some(head), 30));
    assert!(!state.has_key(None, 15));

    rotations[head] = Quat::from_rotation_z(-0.7) * rig.local_rot[head];
    Arc::make_mut(state.document.as_mut().unwrap())
        .record(rig, &frame(&lib, &rotations, &rig.local_pos, &rig.scale), 60, &[head], &[])
        .unwrap();
    state.changed();
    let updated = state.timeline_tracks().unwrap();
    assert!(!Arc::ptr_eq(&first, &updated), "an edit invalidates the cached snapshot");
    assert_eq!(updated[0].keys, [0, 30, 60]);
    assert!(state.has_key(None, 60));
}

#[test]
fn binary_timeline_sampling_keeps_first_duplicate_key_and_uses_the_last_before_the_next_time() {
    let lib = AvatarLibrary::load();
    let rig = &lib.rig;
    let head = rig.names["mHead"];
    let mut document = Document::new();
    document
        .record(rig, &frame(&lib, &rig.local_rot, &rig.local_pos, &rig.scale), 0, &[head], &[])
        .unwrap();
    document
        .record(rig, &frame(&lib, &rig.local_rot, &rig.local_pos, &rig.scale), 30, &[head], &[])
        .unwrap();
    document.tracks[0].motion.rot_keys = vec![
        aurora_assets::anim::RotKey {
            time: 0.0,
            rotation: Quat::IDENTITY,
        },
        aurora_assets::anim::RotKey {
            time: 0.5,
            rotation: Quat::from_rotation_z(0.3),
        },
        aurora_assets::anim::RotKey {
            time: 0.5,
            rotation: Quat::from_rotation_z(0.6),
        },
        aurora_assets::anim::RotKey {
            time: 1.0,
            rotation: Quat::from_rotation_z(1.0),
        },
    ];

    let at_duplicate = document.tracks[0].rotation_at(0.5).unwrap();
    let after_duplicate = document.tracks[0].rotation_at(0.75).unwrap();
    assert!(at_duplicate.dot(Quat::from_rotation_z(0.3)).abs() > 0.9999);
    assert!(after_duplicate.dot(Quat::from_rotation_z(0.8)).abs() > 0.9999);
}

#[test]
fn custom_curve_parameters_persist_and_older_projects_keep_the_default_curve() {
    let lib = AvatarLibrary::load();
    let rig = &lib.rig;
    let head = rig.names["mHead"];
    let mut rotations = rig.local_rot.clone();
    let mut document = Document::new();
    document
        .record(rig, &frame(&lib, &rotations, &rig.local_pos, &rig.scale), 0, &[head], &[])
        .unwrap();
    rotations[head] = Quat::from_rotation_z(0.8) * rotations[head];
    document
        .record(rig, &frame(&lib, &rotations, &rig.local_pos, &rig.scale), 30, &[head], &[])
        .unwrap();
    document.tracks[0].interpolation = document::Interpolation::Curve;
    document.tracks[0].curve = document::Curve { start: 0.12, end: 0.86 };

    let encoded = document.project_json().unwrap();
    let reopened = Document::from_project_json(&encoded, rig).unwrap();
    assert_eq!(reopened.tracks[0].interpolation, document::Interpolation::Curve);
    assert_eq!(reopened.tracks[0].curve, document::Curve { start: 0.12, end: 0.86 });

    let mut older: serde_json::Value = serde_json::from_slice(&encoded).unwrap();
    older["tracks"][0].as_object_mut().unwrap().remove("curve");
    older["tracks"][0].as_object_mut().unwrap().remove("authored");
    older.as_object_mut().unwrap().remove("auto_key_advance_seconds");
    let older = serde_json::to_vec(&older).unwrap();
    let reopened = Document::from_project_json(&older, rig).unwrap();
    assert_eq!(reopened.tracks[0].curve, document::Curve::default());
    assert_eq!(
        reopened.auto_key_advance_seconds, 0.5,
        "older projects use the new default advance step"
    );
    assert!(reopened.tracks[0].authored, "older projects keep their existing export behavior");
}

#[test]
fn fresh_draft_preview_keeps_the_rest_pose_but_export_includes_only_authored_tracks() {
    let lib = AvatarLibrary::load();
    let rig = &lib.rig;
    let bones: Vec<_> = (0..rig.len()).collect();
    let mut document = Document::new();
    document
        .record(rig, &frame(&lib, &rig.local_rot, &rig.local_pos, &rig.scale), 0, &bones, &[])
        .unwrap();
    for track in &mut document.tracks {
        track.authored = false;
    }
    let baseline_track_count = document.tracks.len();

    assert_eq!(
        document.preview().unwrap().joints.len(),
        baseline_track_count,
        "the live preview stays isolated at rest"
    );
    assert_eq!(
        document.animation().unwrap_err(),
        "anim-edit-no-bones",
        "an untouched baseline is not an animation track"
    );
    assert!(
        !document.has_exportable_tracks(),
        "a rest-pose preview cannot be uploaded as an animation"
    );

    let head = rig.names["mHead"];
    let mut rotations = rig.local_rot.clone();
    rotations[head] = Quat::from_rotation_z(0.6) * rotations[head];
    document
        .record(rig, &frame(&lib, &rotations, &rig.local_pos, &rig.scale), 30, &[head], &[])
        .unwrap();
    let encoded = document.project_json().unwrap();
    let reopened = Document::from_project_json(&encoded, rig).unwrap();
    assert_eq!(
        reopened.preview().unwrap().joints.len(),
        baseline_track_count,
        "the project retains its rest-pose preview"
    );
    let exported = reopened.animation().unwrap();
    assert!(reopened.has_exportable_tracks());
    assert_eq!(exported.joints.len(), 1, "unchanged baseline bones are omitted from upload");
    assert_eq!(exported.joints[0].joint_name, rig.canonical_names[head]);
    assert!(
        reopened
            .tracks
            .iter()
            .filter(|track| track.bone != head)
            .all(|track| !track.authored)
    );
}

#[test]
fn whole_pose_keyframes_copy_paste_and_delete_across_bone_tracks() {
    let lib = AvatarLibrary::load();
    let rig = &lib.rig;
    let head = rig.names["mHead"];
    let wrist = rig.names["mWristRight"];
    let mut rotations = rig.local_rot.clone();
    let mut doc = Document::new();
    doc.record(rig, &frame(&lib, &rotations, &rig.local_pos, &rig.scale), 0, &[head, wrist], &[])
        .unwrap();
    rotations[head] = Quat::from_rotation_z(0.5) * rotations[head];
    rotations[wrist] = Quat::from_rotation_x(-0.4) * rotations[wrist];
    doc.record(rig, &frame(&lib, &rotations, &rig.local_pos, &rig.scale), 30, &[head, wrist], &[])
        .unwrap();
    let copied = doc.copy_keyframe(30);
    assert_eq!(copied.len(), 2);
    doc.paste_keyframe(45, &copied);
    assert_eq!(doc.frames(None), vec![0, 30, 45]);
    assert_eq!(doc.copy_keyframe(45).len(), 2);
    doc.move_track_keyframe(head, Channel::Both, 45, 60);
    doc.move_track_keyframe(wrist, Channel::Both, 45, 60);
    assert_eq!(doc.frames(None), vec![0, 30, 60]);
    doc.remove_keyframe(60);
    assert_eq!(doc.frames(None), vec![0, 30]);
}

#[test]
fn dragging_a_timeline_key_moves_only_the_bone_track_that_was_grabbed() {
    let lib = AvatarLibrary::load();
    let rig = &lib.rig;
    let head = rig.names["mHead"];
    let wrist = rig.names["mWristRight"];
    let mut rotations = rig.local_rot.clone();
    let mut doc = Document::new();
    doc.record(rig, &frame(&lib, &rotations, &rig.local_pos, &rig.scale), 0, &[head, wrist], &[])
        .unwrap();
    rotations[head] = Quat::from_rotation_z(0.5) * rotations[head];
    rotations[wrist] = Quat::from_rotation_x(-0.4) * rotations[wrist];
    doc.record(rig, &frame(&lib, &rotations, &rig.local_pos, &rig.scale), 30, &[head, wrist], &[])
        .unwrap();

    doc.move_track_keyframe(head, Channel::Both, 30, 45);

    assert_eq!(doc.frames(Some(head)), vec![0, 45]);
    assert_eq!(doc.frames(Some(wrist)), vec![0, 30]);
    assert_eq!(doc.frames(None), vec![0, 30, 45]);
}

#[test]
fn moving_onto_an_occupied_frame_replaces_it_in_either_drag_direction() {
    let lib = AvatarLibrary::load();
    let rig = &lib.rig;
    let head = rig.names["mHead"];
    let mut rotations = rig.local_rot.clone();
    let mut document = Document::new();
    for (frame_number, angle) in [(0, 0.0), (30, 0.4), (60, -0.8)] {
        rotations[head] = Quat::from_rotation_z(angle) * rig.local_rot[head];
        document
            .record(
                rig,
                &frame(&lib, &rotations, &rig.local_pos, &rig.scale),
                frame_number,
                &[head],
                &[],
            )
            .unwrap();
    }
    document.tracks[0].motion.pos_keys = [0.0, 1.0, 2.0]
        .into_iter()
        .enumerate()
        .map(|(frame, x)| aurora_assets::anim::PosKey {
            time: frame as f32,
            position: Vec3::new(x, 0.0, 0.0),
        })
        .collect();
    let middle = document.tracks[0].rotation_at(1.0).unwrap();
    let late = document.tracks[0].rotation_at(2.0).unwrap();

    let mut forward = document.clone();
    forward.move_track_keyframe(head, Channel::Both, 30, 60);
    let track = forward.tracks.iter().find(|track| track.bone == head).unwrap();
    assert!(
        track.rotation_at(2.0).unwrap().dot(middle).abs() > 0.99999,
        "the dragged key replaces its target"
    );
    assert_eq!(track.position_at(2.0).unwrap(), Vec3::new(1.0, 0.0, 0.0));
    assert_eq!(forward.frames(Some(head)), vec![0, 60]);

    let mut backward = document;
    backward.move_track_keyframe(head, Channel::Both, 60, 30);
    let track = backward.tracks.iter().find(|track| track.bone == head).unwrap();
    assert!(
        track.rotation_at(1.0).unwrap().dot(late).abs() > 0.99999,
        "the result is independent of drag direction"
    );
    assert_eq!(track.position_at(1.0).unwrap(), Vec3::new(2.0, 0.0, 0.0));
    assert_eq!(backward.frames(Some(head)), vec![0, 30]);
}

#[test]
fn deleting_a_timeline_key_from_one_bone_keeps_other_tracks_at_that_frame() {
    let lib = AvatarLibrary::load();
    let rig = &lib.rig;
    let head = rig.names["mHead"];
    let wrist = rig.names["mWristRight"];
    let mut rotations = rig.local_rot.clone();
    let mut doc = Document::new();
    doc.record(rig, &frame(&lib, &rotations, &rig.local_pos, &rig.scale), 0, &[head, wrist], &[])
        .unwrap();
    rotations[head] = Quat::from_rotation_z(0.5) * rotations[head];
    rotations[wrist] = Quat::from_rotation_x(-0.4) * rotations[wrist];
    doc.record(rig, &frame(&lib, &rotations, &rig.local_pos, &rig.scale), 30, &[head, wrist], &[])
        .unwrap();

    doc.remove_track_keyframe(head, Channel::Both, 30);

    assert_eq!(doc.frames(Some(head)), vec![0]);
    assert_eq!(doc.frames(Some(wrist)), vec![0, 30]);
    assert_eq!(doc.frames(None), vec![0, 30]);
}

#[test]
fn frame_rate_changes_preserve_timeline_seconds_and_imported_native_animations_become_editable_tracks() {
    let lib = AvatarLibrary::load();
    let rig = &lib.rig;
    let head = rig.names["mHead"];
    let mut rotations = rig.local_rot.clone();
    let mut doc = Document::new();
    doc.range(0, 60);
    doc.record(rig, &frame(&lib, &rotations, &rig.local_pos, &rig.scale), 0, &[head], &[])
        .unwrap();
    rotations[head] = Quat::from_rotation_z(0.7) * rotations[head];
    doc.record(rig, &frame(&lib, &rotations, &rig.local_pos, &rig.scale), 30, &[head], &[])
        .unwrap();
    doc.set_fps(60);
    assert_eq!(doc.frames(Some(head)), vec![0, 60]);
    assert_eq!(doc.tracks[0].motion.rot_keys[1].time, 1.0);
    assert_eq!(doc.meta.duration, 2.0);

    doc.tracks[0].interpolation = document::Interpolation::Linear;
    doc.auto_keyframe = true;
    doc.auto_key_advance_seconds = 0.3;
    let project = doc.project_json().unwrap();
    let reopened = Document::from_project_json(&project, rig).unwrap();
    assert_eq!(reopened.fps, 60);
    assert!(reopened.auto_keyframe);
    assert_eq!(reopened.auto_key_advance_seconds, 0.3);
    assert_eq!(reopened.frames(Some(head)), vec![0, 60]);
    assert_eq!(reopened.tracks[0].interpolation, document::Interpolation::Linear);
    assert!(Document::from_project_json(b"{invalid", rig).is_err());
    let encoded = aurora_assets::import_animation::encode(&doc.animation().unwrap()).unwrap();
    let imported = aurora_assets::anim::parse_animation_upload(&encoded).unwrap();
    let editable = Document::from_animation(imported, rig).unwrap();
    assert_eq!(editable.tracks.len(), 1);
    assert_eq!(editable.tracks[0].bone, head);
    assert_eq!(editable.tracks[0].interpolation, document::Interpolation::Linear);
    assert_eq!(editable.frames(Some(head)), vec![0, 30, 60]);
}

#[test]
fn zero_duration_native_pose_imports_as_one_editable_frame() {
    let lib = AvatarLibrary::load();
    let rotation = Quat::from_rotation_z(0.4);
    let animation = aurora_assets::Animation {
        base_priority: 3,
        duration: 0.0,
        emote_name: String::new(),
        loop_in: 0.0,
        loop_out: 0.0,
        looping: false,
        ends_after: None,
        ease_in: 0.0,
        ease_out: 0.0,
        hand_pose: 0,
        joints: vec![aurora_assets::anim::JointMotion {
            joint_name: "mHead".into(),
            priority: 3,
            rot_keys: vec![aurora_assets::anim::RotKey { time: 0.0, rotation }],
            pos_keys: Vec::new(),
        }],
    };

    let document = Document::from_animation(animation, &lib.rig).expect("static native pose is editable");
    assert_eq!((document.start, document.end), (0, 1));
    assert!((document.meta.duration - 1.0 / FPS).abs() < 0.0001);
    assert!(document.tracks[0].rotation_at(0.0).unwrap().dot(rotation).abs() > 0.999);
    assert!((document.animation().unwrap().duration - 1.0 / FPS).abs() < 0.0001);
}

#[test]
fn native_animation_import_rejects_unknown_bones_instead_of_silently_dropping_them() {
    let lib = AvatarLibrary::load();
    let mut document = Document::new();
    let head = lib.rig.names["mHead"];
    document
        .record(
            &lib.rig,
            &frame(&lib, &lib.rig.local_rot, &lib.rig.local_pos, &lib.rig.scale),
            0,
            &[head],
            &[],
        )
        .unwrap();
    let mut animation = document.animation().unwrap();
    animation.joints.push(aurora_assets::anim::JointMotion {
        joint_name: "unsupported_custom_joint".into(),
        priority: 3,
        rot_keys: vec![aurora_assets::anim::RotKey {
            time: 0.0,
            rotation: Quat::IDENTITY,
        }],
        pos_keys: Vec::new(),
    });

    assert!(matches!(
        Document::from_animation(animation, &lib.rig),
        Err("anim-edit-unsupported-bones")
    ));
}

#[test]
fn project_import_rejects_unknown_bones_instead_of_silently_dropping_tracks() {
    let lib = AvatarLibrary::load();
    let mut document = Document::new();
    let head = lib.rig.names["mHead"];
    document
        .record(
            &lib.rig,
            &frame(&lib, &lib.rig.local_rot, &lib.rig.local_pos, &lib.rig.scale),
            0,
            &[head],
            &[],
        )
        .unwrap();
    let mut project: serde_json::Value = serde_json::from_slice(&document.project_json().unwrap()).unwrap();
    project["tracks"][0]["joint_name"] = serde_json::Value::String("unsupported_custom_joint".into());
    let bytes = serde_json::to_vec(&project).unwrap();

    assert!(matches!(
        Document::from_project_json(&bytes, &lib.rig),
        Err("anim-edit-unsupported-bones")
    ));
}

#[test]
fn project_import_rejects_duplicate_tracks_for_the_same_bone() {
    let lib = AvatarLibrary::load();
    let mut document = Document::new();
    let head = lib.rig.names["mHead"];
    document
        .record(
            &lib.rig,
            &frame(&lib, &lib.rig.local_rot, &lib.rig.local_pos, &lib.rig.scale),
            0,
            &[head],
            &[],
        )
        .unwrap();
    let mut project: serde_json::Value = serde_json::from_slice(&document.project_json().unwrap()).unwrap();
    let duplicate = project["tracks"][0].clone();
    project["tracks"].as_array_mut().unwrap().push(duplicate);
    let bytes = serde_json::to_vec(&project).unwrap();

    assert!(matches!(Document::from_project_json(&bytes, &lib.rig), Err("anim-edit-invalid")));
}

#[test]
fn dense_sixty_second_projects_round_trip_beyond_the_old_sixteen_mib_limit() {
    let lib = AvatarLibrary::load();
    let rig = &lib.rig;
    let mut document = Document::new();
    document.fps = 60;
    document.range(0, 3600);
    for bone in 0..20 {
        let keys = (0..16_384)
            .map(|index| {
                let time = index as f32 * (60.0 / 16_383.0);
                (time, Quat::from_rotation_z((index % 360) as f32 * 0.01))
            })
            .collect::<Vec<_>>();
        document.tracks.push(document::Track {
            bone,
            enabled: true,
            authored: true,
            motion: aurora_assets::anim::JointMotion {
                joint_name: rig.canonical_names[bone].clone(),
                priority: 3,
                rot_keys: keys
                    .iter()
                    .map(|(time, rotation)| aurora_assets::anim::RotKey {
                        time: *time,
                        rotation: *rotation,
                    })
                    .collect(),
                pos_keys: keys
                    .iter()
                    .map(|(time, _)| aurora_assets::anim::PosKey {
                        time: *time,
                        position: Vec3::ZERO,
                    })
                    .collect(),
            },
            interpolation: document::Interpolation::Linear,
            curve: document::Curve::default(),
            base_position: rig.local_pos[bone],
        });
    }

    let bytes = document.project_json().expect("dense project fits the supported file limit");
    assert!(bytes.len() > 16 * 1024 * 1024, "the fixture exceeds the previous limit");
    assert!(bytes.len() <= document::MAX_PROJECT_BYTES);
    let reopened = Document::from_project_json(&bytes, rig).expect("saved project opens again");
    assert_eq!(reopened.tracks.len(), 20);
    assert_eq!(reopened.tracks[0].motion.rot_keys.len(), 16_384);
    assert_eq!(reopened.tracks[0].motion.pos_keys.len(), 16_384);
    assert_eq!(reopened.meta.duration, 60.0);
}

#[test]
fn project_save_stops_serializing_at_its_size_limit() {
    let large = "x".repeat(1_024);
    assert!(matches!(
        document::serialize_project(&large, 32),
        Err("anim-edit-project-too-large")
    ));
    assert_eq!(document::serialize_project(&"small", 32).unwrap(), br#""small""#);
}

#[test]
fn bvh_file_import_creates_editable_tracks_for_the_native_rig() {
    let lib = AvatarLibrary::load();
    let rig = &lib.rig;
    let bvh = br#"HIERARCHY
ROOT hip {
  OFFSET 0 0 0
  CHANNELS 6 Xposition Yposition Zposition Zrotation Xrotation Yrotation
  JOINT mHead {
    OFFSET 0 0 1
    CHANNELS 3 Zrotation Xrotation Yrotation
    End Site { OFFSET 0 1 0 }
  }
}
MOTION
Frames: 3
Frame Time: 0.5
0 0 0 0 0 0 0 0 0
0 0 0 0 0 0 0 0 0
0 0 0 0 0 0 20 0 0"#;
    let document = files::load_document(bvh, "bvh", rig, lib.skeleton.as_ref()).expect("BVH tracks");
    assert_eq!(document.meta.duration, 0.5);
    let head = rig.names["mHead"];
    assert_eq!(document.tracks.len(), 1);
    assert_eq!(document.tracks[0].bone, head);
    assert_eq!(document.frames(Some(head)), vec![0, 15]);
    assert!(files::load_document(bvh, "bvh", rig, None).is_err());
}

#[test]
fn animation_editor_bvh_import_rejects_unmapped_joint_tracks() {
    let lib = AvatarLibrary::load();
    let bvh = br#"HIERARCHY
ROOT hip {
  OFFSET 0 0 0
  CHANNELS 6 Xposition Yposition Zposition Zrotation Xrotation Yrotation
  JOINT mHead {
    OFFSET 0 0 1
    CHANNELS 3 Zrotation Xrotation Yrotation
  }
  JOINT customJoint {
    OFFSET 0 0 1
    CHANNELS 3 Zrotation Xrotation Yrotation
  }
}
MOTION
Frames: 2
Frame Time: 0.5
0 0 0 0 0 0 0 0 0 0 0 0
0 0 0 0 0 0 10 0 0 10 0 0"#;

    let error = match files::load_document(bvh, "bvh", &lib.rig, lib.skeleton.as_ref()) {
        Ok(_) => panic!("the editor must reject unmapped joint tracks"),
        Err(error) => error,
    };
    assert!(error.contains("unknown to the avatar rig"));
}

#[test]
fn returning_from_upload_preparation_resumes_the_same_studio_draft() {
    let lib = Arc::new(AvatarLibrary::load());
    let mut world = World::new(lib.clone());
    world.agent_id = demo::DEMO_AGENT;
    world.main_region = Some(1);
    world.apply(NetEvent::ObjectUpdates {
        handle: 1,
        objects: vec![demo::action_avatar(false)],
    });
    let rig = &lib.rig;
    world.avatar_poses.insert(
        world.agent_id,
        rig.world_with(&rig.local_rot, Vec3::ZERO, &rig.local_pos, &rig.scale)
            .iter()
            .zip(&rig.default_world_inv)
            .map(|(pose, inverse)| *pose * *inverse)
            .collect(),
    );
    let head = rig.names["mHead"];
    let mut editor = Editor::default();
    let mut draft = Document::new();
    let rest = frame(&lib, &rig.local_rot, &rig.local_pos, &rig.scale);
    draft.record(rig, &rest, 0, &[head], &[]).unwrap();
    let mut rotations = rig.local_rot.clone();
    rotations[head] = Quat::from_rotation_z(0.5) * rotations[head];
    draft
        .record(rig, &frame(&lib, &rotations, &rig.local_pos, &rig.scale), 30, &[head], &[])
        .unwrap();
    editor.clip.document = Some(Arc::new(draft));
    editor.clip.active = true;
    editor.open = true;
    editor.clip.from_avatar_studio = true;
    let original_frames = editor.clip.document.as_ref().unwrap().frames(Some(head));
    editor.clip.prepared.push(Prepared {
        name: "Wave".into(),
        bytes: Arc::new(Vec::new()),
        animation: Arc::new(editor.clip.document.as_ref().unwrap().animation().unwrap()),
    });

    assert_eq!(editor.take_clip_imports().len(), 1);
    assert!(!editor.clip.active);
    assert!(editor.animation_editor_return_pending());
    editor.poser.active = true;
    assert!(editor.resume_after_upload(&world));

    assert!(editor.clip.active);
    assert!(
        !editor.poser.active,
        "the animation editor uses its own posing and key capture path"
    );
    assert_eq!(editor.clip.document.as_ref().unwrap().frames(Some(head)), original_frames);
    assert!(
        editor.clip.history.is_empty(),
        "reopening does not hide the draft behind a fresh one"
    );
}

#[test]
fn sixty_second_timeline_limit_is_preserved_at_every_supported_fps() {
    let mut document = Document::new();
    document.range(0, MAX_FRAME);
    assert_eq!(document.end, 1800);
    assert_eq!(document.meta.duration, 60.0);

    document.set_fps(60);
    assert_eq!(document.end, 3600);
    assert_eq!(document.max_frame(), 3600);
    assert_eq!(document.meta.duration, 60.0);

    document.range(0, MAX_FRAME);
    assert_eq!(document.end, 3600);
    assert_eq!(document.meta.duration, 60.0);

    document.set_fps(1);
    assert_eq!(document.end, 60);
    assert_eq!(document.max_frame(), 60);
    assert_eq!(document.meta.duration, 60.0);
}

#[test]
fn bento_finger_joint_names_survive_animation_import_and_export() {
    let lib = AvatarLibrary::load();
    let rig = &lib.rig;
    let finger = rig.names["mHandIndex3Left"];
    let head = rig.names["mHead"];
    let animation = Animation {
        base_priority: 3,
        duration: 1.0,
        emote_name: "Finger test".into(),
        loop_in: 0.0,
        loop_out: 1.0,
        looping: true,
        ends_after: None,
        ease_in: 0.0,
        ease_out: 0.0,
        hand_pose: 0,
        joints: vec![aurora_assets::anim::JointMotion {
            joint_name: "mHandIndex3Left".into(),
            priority: 3,
            rot_keys: vec![aurora_assets::anim::RotKey {
                time: 0.0,
                rotation: rig.local_rot[finger],
            }],
            pos_keys: Vec::new(),
        }],
    };
    let mut document = Document::from_animation(animation, rig).unwrap();
    assert_eq!(document.tracks[0].bone, finger);

    let mut rotations = rig.local_rot.clone();
    document
        .record(rig, &frame(&lib, &rotations, &rig.local_pos, &rig.scale), 0, &[head], &[])
        .unwrap();
    rotations[finger] = Quat::from_rotation_x(0.35) * rotations[finger];
    rotations[head] = Quat::from_rotation_z(0.45) * rotations[head];
    document
        .record(rig, &frame(&lib, &rotations, &rig.local_pos, &rig.scale), 30, &[finger, head], &[])
        .unwrap();

    let bytes = aurora_assets::import_animation::encode(&document.animation().unwrap()).unwrap();
    let exported = aurora_assets::anim::parse_animation_upload(&bytes).unwrap();
    let finger_track = exported
        .joints
        .iter()
        .find(|track| track.joint_name == "mHandIndex3Left")
        .expect("Bento finger track");
    let head_track = exported
        .joints
        .iter()
        .find(|track| track.joint_name == "mHead")
        .expect("head track");
    assert_eq!(finger_track.rot_keys.len(), 2);
    assert_eq!(head_track.rot_keys.len(), 2);
    assert!(finger_track.rot_keys[1].rotation.dot(rotations[finger]).abs() > 0.999);
    assert!(head_track.rot_keys[1].rotation.dot(rotations[head]).abs() > 0.999);
}

#[test]
fn avatar_studio_wave_fixture_survives_project_save_and_anim_export() {
    let lib = AvatarLibrary::load();
    let rig = &lib.rig;
    let bones = wave_demo_bones(rig).expect("the avatar rig includes the wave's Bento joints");
    let names: Vec<_> = bones.iter().map(|bone| rig.canonical_names[*bone].as_str()).collect();
    assert_eq!(
        names,
        [
            "mShoulderRight",
            "mElbowRight",
            "mWristRight",
            "mHandIndex1Right",
            "mHandMiddle1Right",
            "mHandRing1Right",
            "mHandPinky1Right",
            "mHandThumb1Right",
        ]
    );

    let mut document = Document::new();
    document
        .record(rig, &frame(&lib, &rig.local_rot, &rig.local_pos, &rig.scale), 0, &bones, &[])
        .unwrap();
    let mut rotations = rig.local_rot.clone();
    for (bone, axis, angle) in [
        (bones[0], Vec3::X, 1.15),
        (bones[1], Vec3::X, -0.25),
        (bones[2], Vec3::Z, 0.65),
        (bones[3], Vec3::X, -0.25),
        (bones[4], Vec3::X, -0.225),
        (bones[5], Vec3::X, -0.2),
        (bones[6], Vec3::X, -0.175),
        (bones[7], Vec3::Y, 0.1125),
    ] {
        rotations[bone] = Quat::from_axis_angle(axis, angle) * rotations[bone];
    }
    document
        .record(rig, &frame(&lib, &rotations, &rig.local_pos, &rig.scale), 30, &bones, &[])
        .unwrap();

    let project = document.project_json().unwrap();
    document = Document::from_project_json(&project, rig).unwrap();
    assert_eq!(
        document.tracks.len(),
        bones.len(),
        "the saved project retains every authored bone track"
    );
    let exported =
        aurora_assets::anim::parse_animation_upload(&aurora_assets::import_animation::encode(&document.animation().unwrap()).unwrap())
            .unwrap();
    for bone in bones {
        let track = exported
            .joints
            .iter()
            .find(|track| track.joint_name == rig.canonical_names[bone])
            .expect("every wave joint is exported");
        assert_eq!(
            track.rot_keys.len(),
            3,
            "{} has both wave poses and the clip boundary",
            track.joint_name
        );
        assert!(
            track.rot_keys[1].rotation.dot(rotations[bone]).abs() > 0.999,
            "{} keeps its authored pose",
            track.joint_name
        );
        let editor_track = document.tracks.iter().find(|track| track.bone == bone).unwrap();
        for time in [0.25, 0.5, 0.75] {
            let preview = editor_track.rotation_at(time).unwrap();
            let uploaded = track.rotation_at(time).unwrap();
            assert!(
                preview.dot(uploaded).abs() > 0.99999,
                "{} matches the saved editor preview at {time}s",
                track.joint_name
            );
        }
    }
}

#[test]
fn encoded_pose_reapplies_captured_hierarchy_and_pelvis_to_the_rest_rig() {
    let lib = AvatarLibrary::load();
    let rig = &lib.rig;
    let bones = [
        rig.pelvis,
        rig.names["mTorso"],
        rig.names["mShoulderRight"],
        rig.names["mElbowRight"],
        rig.names["mWristRight"],
        rig.names["mHandIndex1Right"],
        rig.names["mHead"],
    ];
    let mut document = Document::new();
    document.range(0, 30);
    document
        .record(rig, &frame(&lib, &rig.local_rot, &rig.local_pos, &rig.scale), 0, &bones, &[])
        .unwrap();

    let mut rotations = rig.local_rot.clone();
    for (bone, axis, angle) in [
        (bones[0], Vec3::Z, 0.14),
        (bones[1], Vec3::X, 0.2),
        (bones[2], Vec3::Y, 0.45),
        (bones[3], Vec3::X, -0.3),
        (bones[4], Vec3::Z, 0.35),
        (bones[5], Vec3::Y, 0.22),
        (bones[6], Vec3::X, -0.18),
    ] {
        rotations[bone] = Quat::from_axis_angle(axis, angle) * rotations[bone];
    }
    let mut positions = rig.local_pos.clone();
    positions[rig.pelvis] += Vec3::new(0.02, -0.03, 0.08);
    document
        .record(rig, &frame(&lib, &rotations, &positions, &rig.scale), 30, &bones, &[])
        .unwrap();

    let bytes = aurora_assets::import_animation::encode(&document.animation().unwrap()).unwrap();
    let animation = aurora_assets::anim::parse_animation_upload(&bytes).unwrap();
    let sample = crate::scene::ik::animations::Sample {
        animation: Arc::new(crate::scene::anim::BoundAnim::bind(animation, rig)),
        frame: 30,
        time_seconds: Some(1.0),
    };
    let mut pose = ik::LocalPose {
        rotations: rig.local_rot.clone(),
        positions: rig.local_pos.clone(),
    };
    crate::scene::ik::animations::apply(rig, &mut pose, Vec3::ZERO, &[sample]);

    for bone in bones {
        assert!(
            pose.rotations[bone].dot(rotations[bone]).abs() > 0.9999,
            "{} rotation survives capture, native encoding, and avatar playback",
            rig.canonical_names[bone]
        );
    }
    assert!(pose.positions[rig.pelvis].abs_diff_eq(positions[rig.pelvis], 0.0002));
}

#[test]
fn exported_animation_matches_editor_preview_between_keyframes() {
    let lib = AvatarLibrary::load();
    let rig = &lib.rig;
    let head = rig.names["mHead"];
    let bones = [head, rig.pelvis];
    for interpolation in [
        document::Interpolation::Linear,
        document::Interpolation::Smooth,
        document::Interpolation::Stepped,
        document::Interpolation::Curve,
    ] {
        let mut document = Document::new();
        document.range(0, 45);
        document
            .record(rig, &frame(&lib, &rig.local_rot, &rig.local_pos, &rig.scale), 0, &bones, &[])
            .unwrap();
        let mut rotations = rig.local_rot.clone();
        rotations[head] = Quat::from_rotation_z(0.5) * rotations[head];
        let mut positions = rig.local_pos.clone();
        positions[rig.pelvis].z += 0.2;
        document
            .record(rig, &frame(&lib, &rotations, &positions, &rig.scale), 15, &bones, &[rig.pelvis])
            .unwrap();
        rotations[head] = Quat::from_rotation_z(1.2) * rig.local_rot[head];
        positions[rig.pelvis] = rig.local_pos[rig.pelvis];
        document
            .record(rig, &frame(&lib, &rotations, &positions, &rig.scale), 45, &bones, &[rig.pelvis])
            .unwrap();
        for track in &mut document.tracks {
            track.interpolation = interpolation;
            track.curve = document::Curve { start: 0.25, end: 0.8 };
        }
        let expected: Vec<_> = document.tracks.clone();
        let exported = aurora_assets::import_animation::encode(&document.animation().unwrap()).unwrap();
        let animation = aurora_assets::anim::parse_animation_upload(&exported).unwrap();

        for time in [0.0, 0.05, 0.25, 0.49, 0.5, 0.75, 1.0, 1.49, 1.5] {
            let preview = expected.iter().find(|track| track.bone == head).unwrap().rotation_at(time).unwrap();
            let uploaded = animation
                .joints
                .iter()
                .find(|joint| joint.joint_name == "mHead")
                .unwrap()
                .rotation_at(time)
                .unwrap();
            let difference = 2.0 * preview.dot(uploaded).abs().clamp(0.0, 1.0).acos();
            assert!(difference < 0.002, "{interpolation:?} differs by {difference} radians at {time}s");

            let preview = expected
                .iter()
                .find(|track| track.bone == rig.pelvis)
                .unwrap()
                .position_at(time)
                .unwrap();
            let uploaded = animation
                .joints
                .iter()
                .find(|joint| joint.joint_name == "mPelvis")
                .unwrap()
                .position_at(time)
                .unwrap();
            assert!(
                preview.distance(uploaded) < 0.001,
                "{interpolation:?} pelvis motion differs by {} metres at {time}s",
                preview.distance(uploaded)
            );
        }
    }
}

#[test]
fn smooth_export_matches_preview_between_low_fps_timeline_keys() {
    let lib = AvatarLibrary::load();
    let rig = &lib.rig;
    let head = rig.names["mHead"];
    let bones = [head, rig.pelvis];
    for interpolation in [document::Interpolation::Smooth, document::Interpolation::Curve] {
        let mut document = Document::new();
        document.set_fps(1);
        document.range(0, 2);
        document
            .record(rig, &frame(&lib, &rig.local_rot, &rig.local_pos, &rig.scale), 0, &bones, &[])
            .unwrap();
        let mut rotations = rig.local_rot.clone();
        rotations[head] = Quat::from_rotation_z(0.8) * rotations[head];
        let mut positions = rig.local_pos.clone();
        positions[rig.pelvis].z += 0.15;
        document
            .record(rig, &frame(&lib, &rotations, &positions, &rig.scale), 2, &bones, &[rig.pelvis])
            .unwrap();
        for track in &mut document.tracks {
            track.interpolation = interpolation;
            track.curve = document::Curve { start: 0.2, end: 0.75 };
            if track.bone == head {
                track.motion.rot_keys.insert(
                    1,
                    aurora_assets::anim::RotKey {
                        time: 0.7,
                        rotation: Quat::from_rotation_z(0.3) * rig.local_rot[head],
                    },
                );
            } else if track.bone == rig.pelvis {
                track.motion.pos_keys.insert(
                    1,
                    aurora_assets::anim::PosKey {
                        time: 0.7,
                        position: Vec3::new(0.0, 0.0, 0.05),
                    },
                );
            }
        }
        let expected = document.tracks.clone();
        let bytes = aurora_assets::import_animation::encode(&document.animation().unwrap()).unwrap();
        let animation = aurora_assets::anim::parse_animation_upload(&bytes).unwrap();

        for time in [0.1, 0.25, 0.5, 0.65, 0.7, 0.71, 0.75, 1.0, 1.25, 1.5, 1.75, 1.9] {
            let preview = expected.iter().find(|track| track.bone == head).unwrap().rotation_at(time).unwrap();
            let uploaded = animation
                .joints
                .iter()
                .find(|joint| joint.joint_name == "mHead")
                .unwrap()
                .rotation_at(time)
                .unwrap();
            let difference = 2.0 * preview.dot(uploaded).abs().clamp(0.0, 1.0).acos();
            assert!(
                difference < 0.002,
                "{interpolation:?} rotation differs by {difference} radians at {time}s"
            );

            let preview = expected
                .iter()
                .find(|track| track.bone == rig.pelvis)
                .unwrap()
                .position_at(time)
                .unwrap();
            let uploaded = animation
                .joints
                .iter()
                .find(|joint| joint.joint_name == "mPelvis")
                .unwrap()
                .position_at(time)
                .unwrap();
            assert!(
                preview.distance(uploaded) < 0.001,
                "{interpolation:?} pelvis motion differs by {} metres at {time}s",
                preview.distance(uploaded)
            );
        }
    }
}

#[test]
fn eased_export_keeps_single_pose_tracks_compact() {
    let lib = AvatarLibrary::load();
    let rig = &lib.rig;
    let head = rig.names["mHead"];
    let pelvis = rig.pelvis;
    let bones = [head, pelvis];
    let mut document = Document::new();
    document.range(0, 60);
    document
        .record(rig, &frame(&lib, &rig.local_rot, &rig.local_pos, &rig.scale), 0, &bones, &[pelvis])
        .unwrap();
    for track in &mut document.tracks {
        track.interpolation = document::Interpolation::Curve;
    }

    let animation = document.animation().unwrap();
    assert!(animation.joints.iter().all(|joint| joint.rot_keys.len() == 2));
    assert!(animation.joints.iter().all(|joint| joint.pos_keys.len() <= 2));
}

#[test]
fn eased_export_reserves_the_native_key_limit_for_dense_authored_tracks() {
    let lib = AvatarLibrary::load();
    let rig = &lib.rig;
    let head = rig.names["mHead"];
    let mut document = Document::new();
    document.set_fps(60);
    document.range(0, 60 * 60);
    document
        .record(rig, &frame(&lib, &rig.local_rot, &rig.local_pos, &rig.scale), 0, &[head], &[])
        .unwrap();
    let track = document.tracks.iter_mut().find(|track| track.bone == head).unwrap();
    track.interpolation = document::Interpolation::Curve;
    track.motion.rot_keys = (0..document::MAX_ANIM_KEYS)
        .map(|index| aurora_assets::anim::RotKey {
            time: index as f32 * 60.0 / (document::MAX_ANIM_KEYS - 1) as f32,
            rotation: rig.local_rot[head],
        })
        .collect();

    let animation = document.animation().unwrap();
    assert_eq!(animation.joints[0].rot_keys.len(), document::MAX_ANIM_KEYS);
}

#[test]
fn walking_cycle_round_trips_pelvis_bob_and_opposing_hip_swings() {
    let lib = AvatarLibrary::load();
    let rig = &lib.rig;
    let pelvis = rig.pelvis;
    let left_hip = rig.names["mHipLeft"];
    let right_hip = rig.names["mHipRight"];
    let bones = [pelvis, left_hip, right_hip];
    let mut document = Document::new();
    document.range(0, 30);

    let mut rotations = rig.local_rot.clone();
    let mut positions = rig.local_pos.clone();
    document
        .record(rig, &frame(&lib, &rotations, &positions, &rig.scale), 0, &bones, &[])
        .unwrap();

    rotations[left_hip] = Quat::from_rotation_x(0.3) * rig.local_rot[left_hip];
    rotations[right_hip] = Quat::from_rotation_x(-0.3) * rig.local_rot[right_hip];
    positions[pelvis].z += 0.05;
    document
        .record(rig, &frame(&lib, &rotations, &positions, &rig.scale), 15, &bones, &[])
        .unwrap();

    rotations[left_hip] = rig.local_rot[left_hip];
    rotations[right_hip] = rig.local_rot[right_hip];
    positions[pelvis] = rig.local_pos[pelvis];
    document
        .record(rig, &frame(&lib, &rotations, &positions, &rig.scale), 30, &bones, &[])
        .unwrap();

    let bytes = aurora_assets::import_animation::encode(&document.animation().unwrap()).unwrap();
    let exported = aurora_assets::anim::parse_animation_upload(&bytes).unwrap();
    assert!(exported.looping);
    assert_eq!(exported.duration, 1.0);
    let track = |name: &str| {
        exported
            .joints
            .iter()
            .find(|joint| joint.joint_name == name)
            .expect("walking track")
    };
    let pelvis_track = track("mPelvis");
    let left_track = track("mHipLeft");
    let right_track = track("mHipRight");
    assert_eq!(pelvis_track.pos_keys.len(), 3);
    assert_eq!(left_track.rot_keys.len(), 3);
    assert_eq!(right_track.rot_keys.len(), 3);
    assert!(pelvis_track.pos_keys[1].position.abs_diff_eq(Vec3::new(0.0, 0.0, 0.05), 0.0001));
    assert!(left_track.rot_keys[1].rotation.dot(rotations[left_hip]).abs() < 0.999);
    assert!(right_track.rot_keys[1].rotation.dot(rotations[right_hip]).abs() < 0.999);
}

/// The edit session's base the scene hands over (`World::ik_edit_base`):
/// the pose `frame` shows under the editor.
fn based(world: &mut World, rot: &[Quat], positions: &[Vec3]) {
    world.ik_edit_base = Some(Arc::new(ik::EditBase {
        pose: ik::LocalPose {
            rotations: rot.to_vec(),
            positions: positions.to_vec(),
        },
        rest: world.avatar_lib.rig.local_pos.clone(),
    }));
}
fn frame(lib: &AvatarLibrary, rot: &[Quat], positions: &[Vec3], scale: &[Vec3]) -> Frame {
    let model = Mat4::from_rotation_translation(Quat::from_euler(EulerRot::ZYX, 0.4, -0.2, 0.1), Vec3::new(132.0, 126.0, 40.0));
    Frame {
        model,
        joints: lib
            .rig
            .world_with(rot, Vec3::ZERO, positions, scale)
            .iter()
            .map(|m| model * *m)
            .collect(),
        at: Instant::now(),
    }
}
#[test]
fn native_capture_preserves_local_rotations_scaled_offsets_and_pelvis_position_without_locking_other_shape_positions() {
    let lib = AvatarLibrary::load();
    let rig = &lib.rig;
    let shoulder = rig.names["mShoulderLeft"];
    let elbow = rig.names["mElbowLeft"];
    let mut rot = rig.local_rot.clone();
    rot[shoulder] = Quat::from_rotation_x(0.4);
    rot[elbow] = Quat::from_rotation_z(-0.6);
    let mut positions = rig.local_pos.clone();
    positions[rig.pelvis] += Vec3::new(0.1, -0.2, 0.3);
    let mut scale = rig.scale.clone();
    scale[shoulder] = Vec3::new(1.2, 0.8, 1.4);
    let f = frame(&lib, &rot, &positions, &scale);
    let mut doc = Document::new();
    doc.record(rig, &f, 0, &[shoulder, elbow, rig.pelvis], &[]).unwrap();
    let animation = doc.animation().unwrap();
    let track = animation.joints.iter().find(|j| j.joint_name == "mElbowLeft").unwrap();
    assert!(track.rot_keys[0].rotation.dot(rot[elbow]).abs() > 0.99999);
    assert!(track.pos_keys.is_empty());
    let pelvis = animation.joints.iter().find(|j| j.joint_name == "mPelvis").unwrap();
    assert!(pelvis.pos_keys[0].position.abs_diff_eq(Vec3::new(0.1, -0.2, 0.3), 3e-5));
    rot[elbow] = Quat::from_rotation_z(-0.8);
    doc.record(rig, &frame(&lib, &rot, &positions, &scale), 60, &[elbow], &[elbow])
        .unwrap();
    assert!(
        doc.tracks.iter().find(|t| t.bone == elbow).unwrap().motion.pos_keys.is_empty(),
        "direct rotation alone must not freeze this shape's joint positions"
    );
    positions[elbow] += Vec3::new(0.02, 0.0, -0.01);
    let f = frame(&lib, &rot, &positions, &scale);
    doc.record(rig, &f, 30, &[elbow], &[elbow]).unwrap();
    let track = &doc.tracks.iter().find(|t| t.bone == elbow).unwrap().motion;
    assert_eq!(track.pos_keys.len(), 2);
    assert!(track.pos_keys[0].position.abs_diff_eq(rig.local_pos[elbow], 4e-5));
    assert!(track.pos_keys[1].position.abs_diff_eq(positions[elbow], 4e-5));
}
#[test]
fn crop_and_native_codec_round_trip_priorities_timing_keys_and_classic_metadata() {
    let lib = AvatarLibrary::load();
    let rig = &lib.rig;
    let bone = rig.names["mHead"];
    let mut rotations = rig.local_rot.clone();
    let mut doc = Document::new();
    doc.record(rig, &frame(&lib, &rotations, &rig.local_pos, &rig.scale), 0, &[bone], &[])
        .unwrap();
    rotations[bone] = Quat::from_rotation_z(1.0);
    doc.record(rig, &frame(&lib, &rotations, &rig.local_pos, &rig.scale), 60, &[bone], &[])
        .unwrap();
    doc.tracks[0].motion.priority = 5;
    doc.meta.base_priority = 3;
    doc.meta.ease_in = 0.2;
    doc.meta.ease_out = 0.3;
    doc.meta.hand_pose = 2;
    doc.meta.emote_name = "express_smile".into();
    doc.range(15, 45);
    doc.meta.loop_in = 0.1;
    doc.meta.loop_out = 0.9;
    let animation = doc.animation().unwrap();
    assert_eq!(animation.duration, 1.0);
    assert!(animation.joints[0].rot_keys[0].rotation.dot(Quat::from_rotation_z(0.25)).abs() > 0.9999);
    let bytes = aurora_assets::import_animation::encode(&animation).unwrap();
    let decoded = aurora_assets::anim::parse_animation_upload(&bytes).unwrap();
    assert_eq!(decoded.base_priority, 3);
    assert_eq!(decoded.joints[0].priority, 5);
    assert_eq!(decoded.duration, 1.0);
    assert_eq!(decoded.hand_pose, 2);
    assert_eq!(decoded.emote_name, "express_smile");
    assert_eq!(decoded.loop_in, 0.1);
    assert_eq!(decoded.loop_out, 0.9);
    assert_eq!(decoded.ease_in, 0.2);
    assert_eq!(decoded.ease_out, 0.3);
    assert_eq!(doc.frames(Some(bone)), vec![0, 60]);
    assert!(decoded.joints[0].rot_keys[1].rotation.dot(Quat::from_rotation_z(0.75)).abs() > 0.9999);
    doc.tracks[0].enabled = false;
    assert!(doc.animation().is_err());
    assert!(
        doc.preview().unwrap().joints.is_empty(),
        "the last disabled track releases its preview channel"
    );
}
#[test]
fn native_capture_rejects_out_of_range_positions_atomically() {
    let lib = AvatarLibrary::load();
    let rig = &lib.rig;
    let mut positions = rig.local_pos.clone();
    positions[rig.pelvis].x += 5.1;
    let mut doc = Document::new();
    assert!(
        doc.record(
            rig,
            &frame(&lib, &rig.local_rot, &positions, &rig.scale),
            0,
            &[rig.names["mHead"], rig.pelvis],
            &[]
        )
        .is_err()
    );
    assert!(doc.tracks.is_empty());
}

#[test]
fn keying_a_manually_rotated_bone_keeps_the_pose_after_preview_rebuilds() {
    let lib = Arc::new(AvatarLibrary::load());
    let rig = lib.rig.clone();
    let world = World::new(lib.clone());
    let original = frame(&lib, &rig.local_rot, &rig.local_pos, &rig.scale);
    let head = rig.names["mHead"];
    let mut editor = Editor::default();
    editor.toggle();
    editor.clip.active = true;
    editor.clip.rig = Some(rig.clone());
    editor.clip.document = Some(Arc::new(Document::new()));
    editor.mode = Mode::Direct;
    editor.select(head, &rig, &original);
    editor.orient = true;
    editor.degrees.z += 35.0;
    let expected = editor.rotation();
    editor.commit_manipulation(&rig, &original, true);
    assert!(editor.authoring.owns(head), "manual bone edits are retained as authored channels");

    editor.clip.capture = Some(Capture::Bone(head));
    editor.capture_clip(&world, &original);
    let keyed = editor
        .clip
        .document
        .as_ref()
        .unwrap()
        .tracks
        .iter()
        .find(|track| track.bone == head)
        .unwrap()
        .motion
        .rot_keys
        .iter()
        .find(|key| key.time == 0.0)
        .unwrap()
        .rotation;
    assert!(keyed.dot(expected).abs() > 0.9999, "the key records the edited rotation");

    let ctx = egui::Context::default();
    let (jobs, _) = Jobs::new();
    let _inline = crate::scene::jobs::execute_inline_on_this_thread();
    editor.tick_clip(&jobs, &ctx, &world);
    editor.tick_clip(&jobs, &ctx, &world);
    assert!(!editor.authoring.owns(head), "the rebuilt preview replaces its temporary pose edit");
    let keyed_after_rebuild = editor
        .clip
        .document
        .as_ref()
        .unwrap()
        .tracks
        .iter()
        .find(|track| track.bone == head)
        .unwrap()
        .motion
        .rot_keys
        .iter()
        .find(|key| key.time == 0.0)
        .unwrap()
        .rotation;
    assert!(
        keyed_after_rebuild.dot(expected).abs() > 0.9999,
        "the preview retains the pose after the temporary edit is cleared"
    );
}

#[test]
fn a_joint_switched_to_fk_stays_fk_after_it_is_keyed() {
    let lib = Arc::new(AvatarLibrary::load());
    let rig = lib.rig.clone();
    let world = World::new(lib.clone());
    let original = frame(&lib, &rig.local_rot, &rig.local_pos, &rig.scale);
    let (wrist, head) = (rig.names["mWristLeft"], rig.names["mHead"]);
    let mut editor = Editor::default();
    editor.toggle();
    editor.clip.active = true;
    editor.clip.rig = Some(rig.clone());
    editor.clip.document = Some(Arc::new(Document::new()));
    editor.select(wrist, &rig, &original);
    assert_eq!(editor.mode, Mode::Ik, "a limb end starts in its chain");
    editor.set_chain_ik(false, &rig, &original);
    assert_eq!(editor.mode, Mode::Direct);
    editor.orient = true;
    editor.degrees.z += 30.0;
    editor.commit_manipulation(&rig, &original, true);

    editor.clip.capture = Some(Capture::Bone(wrist));
    editor.capture_clip(&world, &original);
    let ctx = egui::Context::default();
    let (jobs, _) = Jobs::new();
    let _inline = crate::scene::jobs::execute_inline_on_this_thread();
    editor.tick_clip(&jobs, &ctx, &world);
    editor.tick_clip(&jobs, &ctx, &world);
    assert!(
        !editor.goals.iter().any(|g| g.bone == wrist),
        "the key bakes the wrist's goal into the clip"
    );
    // the refresh after the key picks the same joint again (#5358)
    editor.select(wrist, &rig, &original);
    assert_eq!(editor.mode, Mode::Direct, "the FK choice survives the key");
    assert!(editor.pole.is_none());

    // another joint starts in its chain, and the wrist keeps its FK choice
    editor.select(head, &rig, &original);
    assert_eq!(editor.mode, Mode::Ik);
    editor.select(wrist, &rig, &original);
    assert_eq!(editor.mode, Mode::Direct, "the FK choice is kept per joint");

    // choosing IK again forgets the FK choice
    editor.set_chain_ik(false, &rig, &original);
    editor.set_chain_ik(true, &rig, &original);
    editor.goals.retain(|g| g.bone != wrist);
    editor.select(wrist, &rig, &original);
    assert_eq!(editor.mode, Mode::Ik);
}

#[test]
fn each_joint_keeps_its_fk_choice_while_others_are_selected() {
    let lib = Arc::new(AvatarLibrary::load());
    let rig = lib.rig.clone();
    let original = frame(&lib, &rig.local_rot, &rig.local_pos, &rig.scale);
    let (wrist, elbow, head) = (rig.names["mWristLeft"], rig.names["mElbowLeft"], rig.names["mHead"]);
    let mut editor = Editor::default();
    editor.toggle();
    editor.clip.active = true;
    editor.clip.rig = Some(rig.clone());
    editor.clip.document = Some(Arc::new(Document::new()));
    // wrist, then elbow, each switched to FK (#5358)
    editor.select(wrist, &rig, &original);
    editor.set_chain_ik(false, &rig, &original);
    assert_eq!(editor.mode, Mode::Direct);
    editor.select(elbow, &rig, &original);
    assert_eq!(editor.mode, Mode::Ik, "a joint not switched starts in its chain");
    editor.set_chain_ik(false, &rig, &original);
    assert_eq!(editor.mode, Mode::Direct);
    // keys bake both goals into the clip: from here on only the FK choices
    // say how each joint is picked again (#5358)
    editor.goals.clear();
    // back to the wrist, through a joint that was never switched
    editor.select(head, &rig, &original);
    assert_eq!(editor.mode, Mode::Ik);
    editor.select(wrist, &rig, &original);
    assert_eq!(editor.mode, Mode::Direct, "the wrist kept its FK choice");
    editor.select(elbow, &rig, &original);
    assert_eq!(editor.mode, Mode::Direct, "the elbow kept its FK choice");

    // IK asked for on the elbow ends its choice only
    editor.set_chain_ik(true, &rig, &original);
    editor.goals.retain(|g| g.bone != elbow);
    editor.select(wrist, &rig, &original);
    assert_eq!(editor.mode, Mode::Direct, "the wrist is still FK");
    editor.select(elbow, &rig, &original);
    assert_eq!(editor.mode, Mode::Ik, "the elbow is back in its chain");

    // the limb's checkbox ends the wrist's choice
    editor.enable_limb(wrist, true, &rig, &original);
    editor.goals.retain(|g| g.bone != wrist);
    editor.select(wrist, &rig, &original);
    assert_eq!(editor.mode, Mode::Ik, "the checkbox put the wrist back in its chain");
}

#[test]
fn the_mirror_joint_keeps_the_fk_choice_made_with_symmetry_on() {
    let lib = Arc::new(AvatarLibrary::load());
    let rig = lib.rig.clone();
    let original = frame(&lib, &rig.local_rot, &rig.local_pos, &rig.scale);
    let (left, right) = (rig.names["mWristLeft"], rig.names["mWristRight"]);
    let mut editor = Editor::default();
    editor.toggle();
    editor.clip.active = true;
    editor.clip.rig = Some(rig.clone());
    editor.clip.document = Some(Arc::new(Document::new()));
    editor.symmetry = true;
    editor.select(left, &rig, &original);
    editor.set_chain_ik(false, &rig, &original);
    assert!(
        editor.goals.iter().any(|g| g.bone == right && g.mode == Mode::Direct),
        "symmetry gives the mirror wrist the FK goal too"
    );
    // a key bakes both goals into the clip: the mirror wrist picked again
    // shows the mode its keyed pose was made in (#5358)
    editor.goals.clear();
    editor.select(right, &rig, &original);
    assert_eq!(editor.mode, Mode::Direct, "the mirror wrist kept the FK choice");

    // IK asked for on the mirror wrist ends the choice on both sides
    editor.set_chain_ik(true, &rig, &original);
    editor.goals.clear();
    editor.select(left, &rig, &original);
    assert_eq!(editor.mode, Mode::Ik, "the left wrist is back in its chain");
    editor.select(right, &rig, &original);
    assert_eq!(editor.mode, Mode::Ik, "the right wrist is back in its chain");

    // with symmetry off the other side keeps its own choice
    editor.symmetry = false;
    editor.set_chain_ik(false, &rig, &original);
    editor.goals.clear();
    editor.select(left, &rig, &original);
    assert_eq!(editor.mode, Mode::Ik, "symmetry off leaves the left wrist alone");
}

#[test]
fn a_joint_picked_with_the_selected_one_remembers_the_mode_it_was_edited_in() {
    let lib = Arc::new(AvatarLibrary::load());
    let rig = lib.rig.clone();
    let original = frame(&lib, &rig.local_rot, &rig.local_pos, &rig.scale);
    let (left, right) = (rig.names["mShoulderLeft"], rig.names["mShoulderRight"]);
    let mut editor = Editor::default();
    editor.toggle();
    editor.clip.active = true;
    editor.clip.rig = Some(rig.clone());
    editor.clip.document = Some(Arc::new(Document::new()));
    // the right shoulder was switched to FK earlier and keyed
    editor.select(right, &rig, &original);
    editor.set_chain_ik(false, &rig, &original);
    editor.goals.clear();
    editor.authoring = Default::default();

    // the left shoulder, in its chain, leads the right one picked with it
    editor.clip_click_bone(left, &rig, &original, false);
    assert_eq!(editor.mode, Mode::Ik);
    editor.clip_click_bone(right, &rig, &original, true);
    editor.orient = true;
    editor.degrees.x += 40.0;
    editor.commit_manipulation(&rig, &original, true);
    assert!(
        editor.goals.iter().any(|g| g.bone == right && g.mode == Mode::Ik),
        "the follower takes the leader's mode"
    );
    // a key bakes the goals: the follower picked again shows that mode, not
    // the FK choice made before the edit (#5358)
    editor.goals.clear();
    editor.clip_click_bone(right, &rig, &original, false);
    assert_eq!(editor.mode, Mode::Ik, "the grouped IK edit ended the follower's FK choice");

    // and a leader in FK gives its followers the FK choice
    editor.authoring = Default::default();
    editor.clip_click_bone(left, &rig, &original, false);
    editor.set_chain_ik(false, &rig, &original);
    editor.clip_click_bone(right, &rig, &original, true);
    editor.orient = true;
    editor.degrees.x += 20.0;
    editor.commit_manipulation(&rig, &original, true);
    editor.goals.clear();
    editor.clip_click_bone(right, &rig, &original, false);
    assert_eq!(editor.mode, Mode::Direct, "the grouped FK edit is remembered for the follower");
}

#[test]
fn a_symmetric_edit_gives_the_mirror_joint_the_fk_choice() {
    let lib = Arc::new(AvatarLibrary::load());
    let rig = lib.rig.clone();
    let original = frame(&lib, &rig.local_rot, &rig.local_pos, &rig.scale);
    let (left, right) = (rig.names["mWristLeft"], rig.names["mWristRight"]);
    let mut editor = Editor::default();
    editor.toggle();
    editor.clip.active = true;
    editor.clip.rig = Some(rig.clone());
    editor.clip.document = Some(Arc::new(Document::new()));
    // FK chosen on the left wrist with symmetry off, then keyed
    editor.select(left, &rig, &original);
    editor.set_chain_ik(false, &rig, &original);
    editor.goals.clear();
    // symmetry turned on, the left wrist edited again in its FK
    editor.symmetry = true;
    editor.select(left, &rig, &original);
    assert_eq!(editor.mode, Mode::Direct);
    editor.orient = true;
    editor.degrees.x += 30.0;
    editor.commit();
    assert!(
        editor.goals.iter().any(|g| g.bone == right && g.mode == Mode::Direct),
        "symmetry gives the mirror wrist the FK goal"
    );
    // a key bakes both goals: the mirror wrist picked again shows the mode
    // its keyed pose was made in (#5358)
    editor.goals.clear();
    editor.select(right, &rig, &original);
    assert_eq!(editor.mode, Mode::Direct, "the edit remembered FK for the mirror wrist");

    // an IK edit with symmetry on ends the mirror's FK choice the same way
    editor.select(left, &rig, &original);
    editor.set_chain_ik(true, &rig, &original);
    editor.select(right, &rig, &original);
    editor.symmetry = false;
    editor.set_chain_ik(false, &rig, &original);
    editor.goals.clear();
    editor.symmetry = true;
    editor.select(left, &rig, &original);
    assert_eq!(editor.mode, Mode::Ik);
    editor.position += Vec3::new(0.02, 0.0, 0.0);
    editor.commit();
    editor.goals.clear();
    editor.select(right, &rig, &original);
    assert_eq!(editor.mode, Mode::Ik, "the symmetric IK edit ended the mirror wrist's FK choice");
}

#[test]
fn location_keying_leaves_the_fk_choices_of_the_mirror_and_the_followers_alone() {
    let lib = Arc::new(AvatarLibrary::load());
    let rig = lib.rig.clone();
    let original = frame(&lib, &rig.local_rot, &rig.local_pos, &rig.scale);
    let (left, right) = (rig.names["mShoulderLeft"], rig.names["mShoulderRight"]);
    let mut editor = Editor::default();
    editor.toggle();
    editor.clip.active = true;
    editor.clip.rig = Some(rig.clone());
    editor.clip.document = Some(Arc::new(Document::new()));
    editor.clip.keying = document::Keying::LocationRotation;

    // symmetry on: Location keying forces the left shoulder to FK and the
    // commit mirrors that goal, but no one chose FK on the right
    editor.symmetry = true;
    editor.select(left, &rig, &original);
    assert_eq!(editor.mode, Mode::Direct, "Location keying moves the joint alone");
    editor.orient = true;
    editor.degrees.x += 30.0;
    editor.commit();
    assert!(editor.goals.iter().any(|g| g.bone == right && g.mode == Mode::Direct));
    editor.goals.clear();
    editor.clip.keying = document::Keying::Auto;
    editor.select(right, &rig, &original);
    assert_eq!(editor.mode, Mode::Ik, "the forced FK of the mirror is not remembered");

    // the right shoulder picked with the left one under Location keying
    editor.symmetry = false;
    editor.authoring = Default::default();
    editor.clip.keying = document::Keying::LocationRotation;
    editor.clip_click_bone(left, &rig, &original, false);
    assert_eq!(editor.mode, Mode::Direct);
    editor.clip_click_bone(right, &rig, &original, true);
    editor.orient = true;
    editor.degrees.x += 40.0;
    editor.commit_manipulation(&rig, &original, true);
    // the keys bake the goals; back in Auto, both return to their chains
    editor.goals.clear();
    editor.clip.keying = document::Keying::Auto;
    editor.clip_click_bone(left, &rig, &original, false);
    assert_eq!(editor.mode, Mode::Ik, "the leader is back in its chain");
    editor.clip_click_bone(right, &rig, &original, false);
    assert_eq!(editor.mode, Mode::Ik, "the follower's forced FK is not remembered");
}

#[test]
fn ik_turned_on_by_the_limb_checkbox_ends_the_fk_choice() {
    let lib = Arc::new(AvatarLibrary::load());
    let rig = lib.rig.clone();
    let original = frame(&lib, &rig.local_rot, &rig.local_pos, &rig.scale);
    let wrist = rig.names["mWristLeft"];
    let mut editor = Editor::default();
    editor.toggle();
    editor.clip.active = true;
    editor.clip.rig = Some(rig.clone());
    editor.clip.document = Some(Arc::new(Document::new()));
    editor.select(wrist, &rig, &original);
    editor.set_chain_ik(false, &rig, &original);
    editor.orient = true;
    editor.degrees.z += 30.0;
    editor.commit_manipulation(&rig, &original, true);
    assert_eq!(editor.mode, Mode::Direct, "FK chosen and posed");

    // the limb's checkbox turns IK on for the wrist (#5358)
    editor.enable_limb(wrist, true, &rig, &original);
    assert_eq!(editor.mode, Mode::Ik, "the checkbox puts the wrist in its chain");
    // a key bakes the goal into the clip; the wrist picked again stays IK
    editor.goals.retain(|g| g.bone != wrist);
    editor.select(wrist, &rig, &original);
    assert_eq!(editor.mode, Mode::Ik, "the FK choice ended with the checkbox");
}

#[test]
fn recorded_ik_chains_release_only_their_pose_goals_after_the_new_sample_and_leaving_restores_contacts() {
    let lib = Arc::new(AvatarLibrary::load());
    let rig = lib.rig.clone();
    let mut world = World::new(lib.clone());
    based(&mut world, &rig.local_rot, &rig.local_pos);
    let original = frame(&lib, &rig.local_rot, &rig.local_pos, &rig.scale);
    let mut editor = Editor::default();
    editor.toggle();
    editor.select(rig.names["mWristLeft"], &rig, &original);
    editor.commit();
    let saved = editor.goals[0].clone();
    editor.enter_clip(&world, &original);
    let ctx = egui::Context::default();
    let (jobs, _) = Jobs::new();
    let _inline = crate::scene::jobs::execute_inline_on_this_thread();
    editor.tick_clip(&jobs, &ctx, &world);
    editor.tick_clip(&jobs, &ctx, &world);
    assert!(editor.goals.is_empty());
    editor.clip_seek(30);
    editor.select(rig.names["mWristLeft"], &rig, &original);
    editor.position += Vec3::new(0.04, 0.02, -0.01);
    editor.weight = 0.5;
    editor.commit();
    let wrist = editor.goals[0].clone();
    let path = ik::chain(&rig, wrist.bone, wrist.root).unwrap();
    editor.select(rig.names["mHead"], &rig, &original);
    editor.mode = Mode::Direct;
    editor.degrees.z += 20.0;
    editor.orient = true;
    editor.commit();
    let mut solved = ik::LocalPose {
        rotations: rig.local_rot.clone(),
        positions: rig.local_pos.clone(),
    };
    assert!(ik::apply_goal(&rig, &mut solved, Vec3::ZERO, &rig.scale, &wrist));
    editor.clip.capture = Some(Capture::Bone(wrist.bone));
    editor.capture_clip(&world, &original);
    assert_eq!(editor.goals.len(), 2, "hold the pose while the new preview is building");
    let wrist_key = editor
        .clip
        .document
        .as_ref()
        .unwrap()
        .tracks
        .iter()
        .find(|track| track.bone == wrist.bone)
        .unwrap()
        .motion
        .rot_keys
        .iter()
        .find(|key| key.time == 1.0)
        .unwrap();
    assert!(wrist_key.rotation.dot(solved.rotations[wrist.bone]).abs() > 0.9999);
    for bone in &path {
        assert!(editor.clip.document.as_ref().unwrap().frames(Some(*bone)).contains(&30));
    }
    editor.tick_clip(&jobs, &ctx, &world);
    editor.tick_clip(&jobs, &ctx, &world);
    assert!(editor.goals.iter().all(|g| g.bone != wrist.bone));
    assert!(editor.goals.iter().any(|g| g.bone == rig.names["mHead"]));
    editor.leave_clip();
    assert_eq!(editor.goals.len(), 1);
    assert_eq!(editor.goals[0].bone, saved.bone);
    assert_eq!(editor.goals[0].position, saved.position);
    editor.clip.clear_after = Some(editor.clip.revision);
    editor.clip.clear_bones = vec![saved.bone];
    let document = editor.clip.document.as_ref().unwrap();
    editor
        .clip
        .tx
        .send(files::Output::Preview {
            revision: editor.clip.revision,
            start: document.start,
            end: document.end,
            result: Ok(Arc::new(BoundAnim::bind(document.animation().unwrap(), &rig))),
        })
        .unwrap();
    editor.tick_clip(&jobs, &ctx, &world);
    assert_eq!(editor.goals.len(), 1, "inactive creation cannot remove restored contacts");
    editor.toggle();
    editor.toggle();
    assert!(editor.clip.document.is_some());
    assert!(!editor.clip.active);
}

#[test]
fn current_ik_pose_can_be_added_to_an_existing_draft_and_new_drafts_preserve_previous_keys() {
    let lib = Arc::new(AvatarLibrary::load());
    let rig = lib.rig.clone();
    let mut world = World::new(lib.clone());
    based(&mut world, &rig.local_rot, &rig.local_pos);
    let original = frame(&lib, &rig.local_rot, &rig.local_pos, &rig.scale);
    let mut editor = Editor::default();
    editor.toggle();
    editor.select(rig.names["mHead"], &rig, &original);
    editor.new_clip(&world, &original);
    editor.leave_clip();
    let old = editor.clip.document.as_ref().unwrap().clone();
    editor.clip.frame = 30;
    let mut rotations = rig.local_rot.clone();
    rotations[rig.names["mHead"]] = Quat::from_rotation_z(0.6);
    let posed = frame(&lib, &rotations, &rig.local_pos, &rig.scale);
    editor.capture_ik_clip(&world, &posed);
    assert!(editor.clip.active);
    assert!(editor.clip.waiting_source());
    assert_eq!(editor.clip.document.as_ref().unwrap().frames(Some(rig.names["mHead"])), vec![0, 30]);
    assert_eq!(
        old.frames(Some(rig.names["mHead"])),
        vec![0],
        "worker snapshots and retained drafts are immutable"
    );
    editor.leave_clip();
    editor.new_clip(&world, &original);
    assert_eq!(editor.clip.history.len(), 1);
    assert_eq!(editor.clip.history[0].frames(Some(rig.names["mHead"])), vec![0, 30]);
    assert_eq!(editor.clip.document.as_ref().unwrap().frames(Some(rig.names["mHead"])), vec![0]);
}

#[test]
fn creation_records_the_rest_skeleton_never_the_animation_playing_on_the_avatar() {
    let lib = Arc::new(AvatarLibrary::load());
    let rig = lib.rig.clone();
    let mut world = World::new(lib.clone());
    let elbow = rig.names["mElbowLeft"];
    let mut rotations = rig.local_rot.clone();
    rotations[elbow] = Quat::from_euler(EulerRot::ZYX, 0.9, -0.4, 0.7);
    let mut positions = rig.local_pos.clone();
    positions[rig.pelvis] += Vec3::new(0.1, -0.2, 0.3);
    let playing = frame(&lib, &rotations, &positions, &rig.scale);
    // the scene freezes that animation as the edit session's base
    based(&mut world, &rotations, &positions);
    let at_rest = |editor: &Editor, time: f32| {
        let document = editor.clip.document.as_ref().unwrap();
        let track = document.tracks.iter().find(|t| t.bone == elbow).unwrap();
        track.motion.rotation_at(time).unwrap().dot(rig.local_rot[elbow]).abs() > 0.9999
    };
    let mut editor = Editor::default();
    editor.toggle();
    editor.new_clip(&world, &playing);
    assert!(at_rest(&editor, 0.0), "a new animation");
    let document = editor.clip.document.as_ref().unwrap();
    let pelvis = document.tracks.iter().find(|t| t.bone == rig.pelvis).unwrap();
    assert!(pelvis.motion.position_at(0.0).unwrap().abs_diff_eq(Vec3::ZERO, 1e-4));
    editor.leave_clip();
    editor.clip.frame = 30;
    editor.capture_ik_clip(&world, &playing);
    assert!(at_rest(&editor, 1.0), "the IK capture");
    editor.leave_clip();
    editor.clip.document = None;
    editor.enter_clip(&world, &playing);
    assert!(at_rest(&editor, 0.0), "entering without a draft");

    // while the first preview builds the avatar still shows its source, and
    // a key cannot read it
    assert!(editor.clip.waiting_source());
    assert!(!editor.request().suppress_live);
    editor.clip.frame = 45;
    editor.clip.capture = Some(Capture::Pose);
    editor.capture_clip(&world, &playing);
    assert_eq!(editor.clip.document.as_ref().unwrap().frames(Some(elbow)), vec![0]);
    let ctx = egui::Context::default();
    let (jobs, _) = Jobs::new();
    let _inline = crate::scene::jobs::execute_inline_on_this_thread();
    editor.tick_clip(&jobs, &ctx, &world);
    editor.tick_clip(&jobs, &ctx, &world);
    assert!(!editor.clip.waiting_source());
    assert!(
        editor.request().suppress_live,
        "disabled tracks show the rest skeleton, not the animation"
    );
}

#[test]
fn creation_bakes_the_contacts_the_user_set_on_the_rest_skeleton() {
    let lib = Arc::new(AvatarLibrary::load());
    let rig = lib.rig.clone();
    let mut world = World::new(lib.clone());
    based(&mut world, &rig.local_rot, &rig.local_pos);
    let wrist = rig.names["mWristLeft"];
    let original = frame(&lib, &rig.local_rot, &rig.local_pos, &rig.scale);
    let mut editor = Editor::default();
    editor.toggle();
    editor.select(wrist, &rig, &original);
    editor.position += Vec3::new(0.04, 0.02, -0.01);
    editor.commit();
    let goal = editor.request().goals[0].clone();
    let mut solved = ik::LocalPose {
        rotations: rig.local_rot.clone(),
        positions: rig.local_pos.clone(),
    };
    assert!(ik::apply_goal(&rig, &mut solved, Vec3::ZERO, &rig.scale, &goal));
    let mut rotations = rig.local_rot.clone();
    rotations[rig.names["mHead"]] = Quat::from_rotation_x(0.8);
    editor.new_clip(&world, &frame(&lib, &rotations, &rig.local_pos, &rig.scale));
    let document = editor.clip.document.as_ref().unwrap();
    let key = |bone: usize| {
        let track = document.tracks.iter().find(|t| t.bone == bone).unwrap();
        track.motion.rotation_at(0.0).unwrap()
    };
    let elbow = rig.names["mElbowLeft"];
    assert!(
        solved.rotations[elbow].dot(rig.local_rot[elbow]).abs() < 0.99999,
        "the contact moves the arm"
    );
    assert!(key(elbow).dot(solved.rotations[elbow]).abs() > 0.9999, "and is in the key");
    let head = rig.names["mHead"];
    assert!(key(head).dot(rig.local_rot[head]).abs() > 0.9999, "the played head is not");
}

/// A world with our avatar standing in its rest pose, as the scene stores it.
fn agent_world(lib: &Arc<AvatarLibrary>) -> World {
    let mut world = World::new(lib.clone());
    world.agent_id = demo::DEMO_AGENT;
    world.main_region = Some(1);
    world.apply(NetEvent::ObjectUpdates {
        handle: 1,
        objects: vec![demo::action_avatar(false)],
    });
    let rig = &lib.rig;
    world.avatar_poses.insert(
        world.agent_id,
        rig.world_with(&rig.local_rot, Vec3::ZERO, &rig.local_pos, &rig.scale)
            .iter()
            .zip(&rig.default_world_inv)
            .map(|(pose, inverse)| *pose * *inverse)
            .collect(),
    );
    world
}

fn rotation_track(rig: &Rig, bone: usize, frames: &[u32]) -> document::Track {
    document::Track {
        bone,
        enabled: true,
        authored: true,
        motion: aurora_assets::anim::JointMotion {
            joint_name: rig.canonical_names[bone].clone(),
            priority: 3,
            rot_keys: frames
                .iter()
                .map(|frame| aurora_assets::anim::RotKey {
                    time: *frame as f32 / FPS,
                    rotation: Quat::from_rotation_z(*frame as f32 / 100.0),
                })
                .collect(),
            pos_keys: Vec::new(),
        },
        interpolation: document::Interpolation::Linear,
        curve: document::Curve::default(),
        base_position: rig.local_pos[bone],
    }
}

fn native_animation(joints: Vec<aurora_assets::anim::JointMotion>) -> aurora_assets::Animation {
    aurora_assets::Animation {
        base_priority: 3,
        duration: 2.0,
        emote_name: String::new(),
        loop_in: 0.0,
        loop_out: 2.0,
        looping: true,
        ends_after: None,
        ease_in: 0.0,
        ease_out: 0.0,
        hand_pose: 0,
        joints,
    }
}

#[test]
fn resetting_the_animation_keeps_the_rest_pose_out_of_the_export() {
    let lib = Arc::new(AvatarLibrary::load());
    let world = agent_world(&lib);
    let rig = &lib.rig;
    let mut editor = Editor::default();
    editor.clip.document = Some(Arc::new(Document::new()));
    editor.clip.drag_key = Some(((0, Channel::Both), 0, 5));
    // a bone posed by hand and not keyed yet
    editor.clip.active = true;
    editor.clip.frame = 40;
    editor.clip.playing = true;
    editor.clip.modified.insert(rig.names["mElbowLeft"]);
    editor.goals.push(Goal {
        weight: 1.0,
        bone: rig.names["mElbowLeft"],
        root: rig.names["mElbowLeft"],
        position: Vec3::ZERO,
        rotation: Some(Quat::from_rotation_y(0.6)),
        contact: Vec3::ZERO,
        pole: None,
        mode: Mode::Direct,
    });

    editor.reset_animation_from_studio(&world);

    assert!(
        editor.goals.is_empty(),
        "the staged pose edits go with the keys: the avatar is back at rest"
    );
    assert!(editor.clip.modified.is_empty());
    assert_eq!(editor.clip.frame, 0);
    assert!(!editor.clip.playing);

    let document = editor.clip.document.clone().expect("the reset leaves a document");
    assert!(document.tracks.len() > 100, "every bone keeps its rest baseline for the preview");
    assert!(
        document.tracks.iter().all(|track| !track.authored),
        "the rest pose of a reset is the hidden baseline of a fresh draft"
    );
    assert!(!document.has_exportable_tracks());
    assert!(matches!(document.animation(), Err("anim-edit-no-bones")));
    assert_eq!(editor.clip.drag_key, None, "a key drag does not outlive the document it started on");
    assert_eq!(editor.clip.undo.len(), 1, "the reset can be undone");

    // key one arm: the export carries that joint only, not the frozen body
    let elbow = rig.names["mElbowLeft"];
    let mut rotations = rig.local_rot.clone();
    rotations[elbow] = Quat::from_rotation_y(0.6) * rotations[elbow];
    let mut keyed = Document::clone(&document);
    keyed
        .record(rig, &frame(&lib, &rotations, &rig.local_pos, &rig.scale), 30, &[elbow], &[])
        .unwrap();
    let exported = keyed.animation().expect("one authored track exports");
    assert_eq!(exported.joints.len(), 1);
    assert_eq!(exported.joints[0].joint_name, "mElbowLeft");
}

#[test]
fn opening_a_file_with_every_draft_in_use_keeps_the_current_document() {
    let lib = Arc::new(AvatarLibrary::load());
    let current = Arc::new(Document::new());
    let mut loaded = Document::new();
    loaded.name = "Opened".into();
    let mut state = State {
        document: Some(current.clone()),
        history: (0..MAX_DRAFTS).map(|_| Arc::new(Document::new())).collect(),
        busy: true,
        preview_revision: Some(0),
        ..Default::default()
    };
    state.checkpoint();
    assert!(state.drafts_full());
    assert!(!state.file_action_allowed(files::Action::Load));
    assert!(!state.file_action_allowed(files::Action::LoadProject));
    state.tx.send(files::Output::Loaded(loaded.clone())).unwrap();

    let (jobs, _) = Jobs::new();
    let context = egui::Context::default();
    state.tick(&jobs, &context, lib.rig.clone(), lib.skeleton.as_ref());

    assert!(
        Arc::ptr_eq(state.document.as_ref().unwrap(), &current),
        "the unsaved current document is never dropped for the opened file"
    );
    assert_eq!(state.history.len(), MAX_DRAFTS);
    assert_eq!(state.undo.len(), 1, "and its undo history stays");
    assert!(!state.busy);
    assert_eq!(state.error.as_deref(), Some(aurora_i18n::text("anim-edit-drafts-full")));

    // with one place left, the current document becomes a draft
    state.history.pop();
    state.error = None;
    assert!(state.file_action_allowed(files::Action::Load));
    state.tx.send(files::Output::Loaded(loaded)).unwrap();
    state.tick(&jobs, &context, lib.rig.clone(), lib.skeleton.as_ref());
    assert_eq!(state.document.as_ref().unwrap().name, "Opened");
    assert_eq!(state.history.len(), MAX_DRAFTS);
    assert!(Arc::ptr_eq(&state.history[0], &current), "the document left keeps its place");
    assert!(state.error.is_none());

    // and the buttons refuse before the file dialog opens
    let mut editor = Editor {
        clip: state,
        ..Default::default()
    };
    editor.clip.message = Some("Saved".into());
    editor.queue_studio_file_action(files::Action::LoadProject);
    assert!(editor.clip.export.is_none());
    assert!(!editor.clip.busy);
    assert!(editor.clip.message.is_none());
    assert_eq!(editor.clip.error.as_deref(), Some(aurora_i18n::text("anim-edit-drafts-full")));
    editor.queue_studio_file_action(files::Action::SaveProject);
    assert!(editor.clip.busy, "saving is not concerned by the draft limit");
}

#[test]
fn opening_a_file_needs_no_draft_and_a_save_without_one_frees_the_buttons() {
    for action in [files::Action::Load, files::Action::LoadProject] {
        let mut editor = Editor::default();
        assert!(editor.clip.document.is_none());
        assert!(editor.clip.file_action_allowed(action));
        editor.queue_studio_file_action(action);
        assert!(editor.clip.busy);

        let (taken, document) = editor.clip.take_file_action().expect("the dialog opens with no draft");
        assert!(taken.loads());
        assert!(document.is_none());
        assert!(
            editor.clip.export.is_none(),
            "the request runs once, not later when a draft appears"
        );
        assert!(editor.clip.busy, "busy until the dialog answers");
        assert!(editor.clip.take_file_action().is_none());
    }

    let mut editor = Editor::default();
    editor.queue_studio_file_action(files::Action::SaveProject);
    assert!(editor.clip.take_file_action().is_none(), "nothing to save");
    assert!(!editor.clip.busy, "and the buttons are not left greyed out");
    assert!(editor.clip.export.is_none());

    let document = Arc::new(Document::new());
    editor.clip.document = Some(document.clone());
    editor.queue_studio_file_action(files::Action::Save { last_key_only: false });
    let (taken, saved) = editor.clip.take_file_action().expect("a save has its document");
    assert!(!taken.loads());
    assert!(Arc::ptr_eq(&saved.unwrap(), &document));
}

#[test]
fn keying_a_loaded_pelvis_track_without_position_keys_keeps_the_avatar_on_the_ground() {
    let lib = AvatarLibrary::load();
    let rig = &lib.rig;
    let pelvis = rig.pelvis;
    let rotation_only = || aurora_assets::anim::JointMotion {
        joint_name: "mPelvis".into(),
        priority: 3,
        rot_keys: [0.0, 2.0]
            .into_iter()
            .map(|time| aurora_assets::anim::RotKey {
                time,
                rotation: rig.local_rot[pelvis],
            })
            .collect(),
        pos_keys: Vec::new(),
    };
    let imported = Document::from_animation(native_animation(vec![rotation_only()]), rig).unwrap();
    let reopened = Document::from_project_json(&imported.project_json().unwrap(), rig).unwrap();
    assert!(rig.local_pos[pelvis].z > 0.5, "the fixture's pelvis rests well above the root");

    let mut positions = rig.local_pos.clone();
    positions[pelvis].z += 0.1;
    let posed = frame(&lib, &rig.local_rot, &positions, &rig.scale);
    for (source, mut document) in [("anim", imported), ("project", reopened)] {
        document.record(rig, &posed, 30, &[pelvis], &[pelvis]).unwrap();
        let track = document.tracks.iter().find(|track| track.bone == pelvis).unwrap();
        let keys = &track.motion.pos_keys;
        assert_eq!(keys.len(), 2, "{source}: a start key and the recorded one");
        assert_eq!(keys[0].time, 0.0);
        assert!(
            keys[0].position.abs_diff_eq(Vec3::ZERO, 1e-5),
            "{source}: the start key is no offset, not the pelvis rest height ({:?})",
            keys[0].position
        );
        assert!(keys[1].position.abs_diff_eq(Vec3::new(0.0, 0.0, 0.1), 1e-4), "{source}");
        let animation = document.animation().unwrap();
        assert!(
            animation.joints[0]
                .pos_keys
                .iter()
                .all(|key| key.position.abs().max_element() < 0.11),
            "{source}: the exported pelvis never jumps by its rest height"
        );
    }

    // every other joint still starts from its rest position under its parent
    let head = rig.names["mHead"];
    let other = Document::from_animation(
        native_animation(vec![aurora_assets::anim::JointMotion {
            joint_name: "mHead".into(),
            ..rotation_only()
        }]),
        rig,
    )
    .unwrap();
    assert_eq!(other.tracks[0].base_position, rig.local_pos[head]);
}

#[test]
fn retiming_scales_around_a_clip_start_after_frame_zero() {
    let lib = AvatarLibrary::load();
    let rig = &lib.rig;
    let head = rig.names["mHead"];
    let chest = rig.names["mChest"];
    let mut document = Document::new();
    // the hidden rest key of a fresh draft at frame 0, then the clip's keys
    document.tracks.push(rotation_track(rig, head, &[0, 30, 45, 60]));
    document.tracks.push(document::Track {
        authored: false,
        ..rotation_track(rig, chest, &[0])
    });
    document.range(30, 60);

    assert!(
        document.retime_keys_to_step(0.5, 1.0),
        "a key before the clip start does not fail the retime"
    );
    assert_eq!(document.frames(Some(head)), vec![0, 30, 60, 90], "scaled around frame 30");
    assert_eq!(document.frames(Some(chest)), vec![0], "the rest key stays at frame 0");
    assert_eq!((document.start, document.end), (30, 90), "the range grows with the last key");

    // a real collision is still refused, without partial changes
    let before = document.frames(Some(head));
    assert!(!document.retime_keys_to_step(1.0, 0.01));
    assert_eq!(document.frames(Some(head)), before);
}

#[test]
fn timeline_shortcuts_that_do_nothing_leave_their_key_to_the_viewer() {
    let lib = Arc::new(AvatarLibrary::load());
    let rig = &lib.rig;
    let head = rig.names["mHead"];
    let mut document = Document::new();
    document.range(0, 30);
    document
        .record(rig, &frame(&lib, &rig.local_rot, &rig.local_pos, &rig.scale), 10, &[head], &[])
        .unwrap();
    let mut editor = Editor {
        open: true,
        clip: State {
            active: true,
            document: Some(Arc::new(document)),
            ..Default::default()
        },
        ..Default::default()
    };
    let ctx = egui::Context::default();
    let none = egui::Modifiers::NONE;
    let ctrl = egui::Modifiers {
        ctrl: true,
        ..Default::default()
    };
    let ctrl_shift = egui::Modifiers {
        ctrl: true,
        shift: true,
        ..Default::default()
    };
    editor.clip_seek(10);
    let untouched = editor.clip.document.clone().unwrap();

    for (key, modifiers, what) in [
        (egui::Key::Z, ctrl, "nothing to undo"),
        (egui::Key::Y, ctrl, "nothing to redo"),
        (egui::Key::Z, ctrl_shift, "nothing to redo"),
        (egui::Key::V, ctrl, "an empty clipboard"),
        (egui::Key::Delete, none, "no selected bone"),
        (egui::Key::K, none, "no bone to key"),
    ] {
        assert!(!editor.handle_timeline_shortcut(&ctx, key, modifiers), "{what}");
    }
    editor.selected = Some(head);
    editor.clip_seek(11);
    assert!(
        !editor.handle_timeline_shortcut(&ctx, egui::Key::Delete, none),
        "the selected bone has no key on this frame"
    );
    editor.clip.busy = true;
    assert!(
        !editor.handle_timeline_shortcut(&ctx, egui::Key::S, ctrl),
        "a save is already under way"
    );
    editor.clip.busy = false;
    assert!(Arc::ptr_eq(editor.clip.document.as_ref().unwrap(), &untouched));
    assert!(editor.clip.capture.is_none() && editor.clip.export.is_none());
    assert!(editor.take_timeline_keys().is_empty(), "no press was taken from egui either");

    // without its timeline the editor takes no key at all: outside Avatar
    // Studio the arrows walk, Home flies and Ctrl+S resynchronizes
    editor.clip.timeline_open = false;
    for (key, modifiers) in [
        (egui::Key::ArrowLeft, none),
        (egui::Key::ArrowRight, none),
        (egui::Key::Home, none),
        (egui::Key::Space, none),
        (egui::Key::S, ctrl),
    ] {
        assert!(
            !editor.handle_timeline_shortcut(&ctx, key, modifiers),
            "{key:?} with the timeline closed"
        );
    }
    assert_eq!(editor.clip.frame, 11);
    assert!(!editor.clip.playing && editor.clip.export.is_none());
    editor.clip.timeline_open = true;

    // the same keys are the timeline's once they have something to do
    editor.clip_seek(10);
    assert!(editor.handle_timeline_shortcut(&ctx, egui::Key::C, ctrl));
    assert!(editor.handle_timeline_shortcut(&ctx, egui::Key::Delete, none));
    assert!(editor.clip.document.as_ref().unwrap().frames(Some(head)).is_empty());
    assert!(editor.handle_timeline_shortcut(&ctx, egui::Key::Z, ctrl));
    assert_eq!(editor.clip.document.as_ref().unwrap().frames(Some(head)), vec![10]);
    assert!(editor.handle_timeline_shortcut(&ctx, egui::Key::Y, ctrl));
    assert!(editor.handle_timeline_shortcut(&ctx, egui::Key::V, ctrl));
    assert!(editor.handle_timeline_shortcut(&ctx, egui::Key::K, none));
    assert!(editor.handle_timeline_shortcut(&ctx, egui::Key::S, ctrl));
    assert!(editor.clip.busy);
    assert_eq!(
        editor.take_timeline_keys(),
        vec![
            (egui::Key::C, ctrl),
            (egui::Key::Delete, none),
            (egui::Key::Z, ctrl),
            (egui::Key::Y, ctrl),
            (egui::Key::V, ctrl),
            (egui::Key::K, none),
            (egui::Key::S, ctrl),
        ],
        "each press that ran is taken out of egui's input, away from the build tools"
    );
    assert!(editor.take_timeline_keys().is_empty());
}

#[test]
fn a_key_drag_ends_with_the_document_it_started_on() {
    let document = Arc::new(Document::new());
    let dragging = || State {
        active: true,
        document: Some(document.clone()),
        drag_key: Some(((3, Channel::Both), 10, 20)),
        ..Default::default()
    };

    let mut state = dragging();
    state.checkpoint();
    assert!(state.undo());
    assert_eq!(state.drag_key, None, "undo");
    state.drag_key = Some(((3, Channel::Both), 10, 20));
    assert!(state.redo());
    assert_eq!(state.drag_key, None, "redo");

    let mut state = dragging();
    state.clear_undo_history();
    assert_eq!(state.drag_key, None, "another draft or an opened file");

    let mut editor = Editor {
        open: true,
        clip: dragging(),
        ..Default::default()
    };
    editor.leave_clip();
    assert_eq!(editor.clip.drag_key, None, "leaving the editor");
    let before = editor.clip.document.clone().unwrap();
    editor.finish_timeline_key_drag(false);
    assert!(
        Arc::ptr_eq(editor.clip.document.as_ref().unwrap(), &before),
        "no key moves on the next timeline draw"
    );
    assert!(editor.clip.undo.is_empty());
}

#[test]
fn an_editor_closed_with_its_own_button_is_no_longer_avatar_studios() {
    let mut state = State {
        from_avatar_studio: true,
        ..Default::default()
    };
    state.forget_avatar_studio();
    assert!(
        !state.from_avatar_studio,
        "resumed from IK Edit, it draws its own timeline and Return"
    );

    let mut state = State {
        from_avatar_studio: true,
        return_after_upload: true,
        ..Default::default()
    };
    state.forget_avatar_studio();
    assert!(state.from_avatar_studio, "an upload under way still returns to Avatar Studio");
}

#[test]
fn native_values_outside_the_editor_ranges_import_as_editable_ones() {
    let lib = AvatarLibrary::load();
    let mut animation = native_animation(vec![aurora_assets::anim::JointMotion {
        joint_name: "mHead".into(),
        priority: 7,
        rot_keys: vec![aurora_assets::anim::RotKey {
            time: 0.0,
            rotation: Quat::IDENTITY,
        }],
        pos_keys: Vec::new(),
    }]);
    animation.base_priority = -1;
    animation.hand_pose = 14;

    let document = Document::from_animation(animation, &lib.rig).unwrap();

    assert_eq!(document.meta.base_priority, 0);
    assert_eq!(document.meta.hand_pose, 0);
    assert_eq!(document.tracks[0].motion.priority, 6);
    assert!(document.preview().is_ok(), "the clip previews as opened");
    let exported = document.animation().expect("and exports without an edit");
    assert!(aurora_assets::import_animation::encode(&exported).is_ok());
}

#[test]
fn saving_replaces_the_file_whole_and_leaves_no_temporary_file() {
    let folder = std::env::temp_dir().join(format!("aurora-anim-save-{}", Uuid::new_v4()));
    std::fs::create_dir_all(&folder).unwrap();
    let path = folder.join("wave.auroraanim");
    std::fs::write(&path, b"previous project").unwrap();

    files::write_atomic(&path, b"new project").unwrap();

    assert_eq!(std::fs::read(&path).unwrap(), b"new project");
    let names: Vec<_> = std::fs::read_dir(&folder)
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    assert_eq!(names, vec![std::ffi::OsString::from("wave.auroraanim")]);

    // a save that cannot land leaves the previous file as it was
    let missing = folder.join("missing").join("wave.auroraanim");
    assert!(files::write_atomic(&missing, b"lost").is_err());
    assert_eq!(std::fs::read(&path).unwrap(), b"new project");
    std::fs::remove_dir_all(&folder).unwrap();
}

#[test]
fn studio_hover_height_stays_out_of_the_frame_the_editors_read() {
    let lib = Arc::new(AvatarLibrary::load());
    let mut world = agent_world(&lib);
    let rig = &lib.rig;
    let model = Mat4::from_rotation_translation(Quat::from_rotation_z(0.8), Vec3::new(120.0, 90.0, 25.0));
    world.avatar_models.insert(world.agent_id, model);
    let grounded = Frame::new(&world).unwrap();

    // what the scene stores with Hover Height at 0.35 m
    let lift = crate::scene::avatar_studio::display_lift(model, 0.35).unwrap();
    for pose in world.avatar_poses.get_mut(&world.agent_id).unwrap() {
        *pose = Mat4::from_translation(lift) * *pose;
    }
    world.avatar_studio = true;
    world.avatar_studio_lift = 0.35;
    let hovering = Frame::new(&world).unwrap();

    let pelvis = rig.pelvis;
    let shown = hovering.joints[pelvis].w_axis.truncate() - grounded.joints[pelvis].w_axis.truncate();
    assert!(shown.abs_diff_eq(Vec3::Z * 0.35, 1e-4), "the handles draw on the lifted avatar");
    for bone in [pelvis, rig.names["mHead"], rig.names["mWristLeft"]] {
        let authored = hovering.model.inverse() * hovering.joints[bone];
        let expected = grounded.model.inverse() * grounded.joints[bone];
        assert!(
            authored.abs_diff_eq(expected, 1e-4),
            "the pose read back in model space has no hover in it"
        );
    }

    // so a pelvis key recorded while hovering holds no translation
    let mut document = Document::new();
    document.record(rig, &hovering, 10, &[pelvis], &[pelvis]).unwrap();
    let keys = &document.tracks[0].motion.pos_keys;
    assert!(keys.iter().all(|key| key.position.abs_diff_eq(Vec3::ZERO, 1e-4)), "{keys:?}");
}

#[test]
fn a_click_picks_one_key_ctrl_toggles_and_shift_adds() {
    let mut picked = BTreeSet::new();
    let none = egui::Modifiers::NONE;
    let ctrl = egui::Modifiers {
        ctrl: true,
        ..Default::default()
    };
    let shift = egui::Modifiers {
        shift: true,
        ..Default::default()
    };
    timeline::pick_key(&mut picked, (1, 10), none, false);
    timeline::pick_key(&mut picked, (2, 20), shift, false);
    timeline::pick_key(&mut picked, (3, 30), ctrl, false);
    assert_eq!(picked, BTreeSet::from([(1, 10), (2, 20), (3, 30)]));
    timeline::pick_key(&mut picked, (2, 20), ctrl, false);
    assert_eq!(picked, BTreeSet::from([(1, 10), (3, 30)]), "Ctrl+click takes a picked key out");
    // grabbing a picked key keeps the others, to drag them along
    timeline::pick_key(&mut picked, (3, 30), none, true);
    assert_eq!(picked, BTreeSet::from([(1, 10), (3, 30)]));
    // grabbing another key, or a plain click, picks it alone
    timeline::pick_key(&mut picked, (4, 40), none, true);
    assert_eq!(picked, BTreeSet::from([(4, 40)]));
    timeline::pick_key(&mut picked, (4, 50), shift, false);
    timeline::pick_key(&mut picked, (4, 40), none, false);
    assert_eq!(picked, BTreeSet::from([(4, 40)]));
}

#[test]
fn a_box_over_the_lanes_takes_the_keys_it_touches() {
    let lane = egui::Rect::from_min_size(egui::pos2(100.0, 50.0), egui::vec2(314.0, 22.0));
    // frames 0..=30, ten points apart past the lane's padding
    let scale = timeline::FrameScale::new(lane, 0, 30);
    let x = |frame: f64| scale.x(frame);
    let keys = [0, 10, 12, 20, 30];
    let area = egui::Rect::from_min_max(egui::pos2(x(9.0), 0.0), egui::pos2(x(13.0), 60.0));
    assert_eq!(timeline::keys_in_box(&keys, &scale, lane, area), vec![10, 12]);
    let touching = egui::Rect::from_min_max(egui::pos2(x(20.0) + 4.0, 55.0), egui::pos2(x(25.0), 56.0));
    assert_eq!(
        timeline::keys_in_box(&keys, &scale, lane, touching),
        vec![20],
        "a diamond the box touches"
    );
    let above = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(500.0, 40.0));
    assert!(
        timeline::keys_in_box(&keys, &scale, lane, above).is_empty(),
        "a lane the box misses"
    );
}

#[test]
fn dragging_one_of_several_picked_keys_moves_them_all() {
    use crate::ui::widgets::elide_tests::Frames;
    let lib = Arc::new(AvatarLibrary::load());
    let rig = &lib.rig;
    let world = World::new(lib.clone());
    let head = rig.names["mHead"];
    let mut document = Document::new();
    document.range(0, 30);
    for (at, angle) in [(0, 0.0), (10, 0.2), (30, 0.4)] {
        let mut rotations = rig.local_rot.clone();
        rotations[head] = Quat::from_rotation_z(angle) * rotations[head];
        document
            .record(rig, &frame(&lib, &rotations, &rig.local_pos, &rig.scale), at, &[head], &[])
            .unwrap();
    }
    let mut editor = Editor {
        open: true,
        selected: Some(head),
        clip: State {
            active: true,
            document: Some(Arc::new(document)),
            selected_keys: BTreeSet::from([(head, Channel::Both, 0), (head, Channel::Both, 10)]),
            ..Default::default()
        },
        ..Default::default()
    };
    let palette = crate::theme::Theme::default().palette();
    let mut frames = Frames::new();
    let mut draw = |ui: &mut egui::Ui| editor.studio_timeline_overlay(ui.ctx(), &palette, &world);
    frames.run(Vec::new(), &mut draw);
    let shapes = frames.shapes(Vec::new(), &mut draw);
    let baseline = shapes
        .iter()
        .filter_map(|shape| {
            let egui::Shape::LineSegment { points, .. } = shape else {
                return None;
            };
            ((points[0].y - points[1].y).abs() < 0.1 && (points[1].x - points[0].x) > 80.0).then_some(*points)
        })
        .max_by(|a, b| a[0].y.total_cmp(&b[0].y))
        .expect("timeline track baseline");
    let at = |frame: f32| egui::pos2(baseline[0].x + (baseline[1].x - baseline[0].x) * frame / 30.0, baseline[0].y);
    let button = |pos, pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    frames.run(vec![egui::Event::PointerMoved(at(10.0)), button(at(10.0), true)], &mut draw);
    frames.run(vec![egui::Event::PointerMoved(at(10.0) + egui::vec2(7.0, 0.0))], &mut draw);
    frames.run(vec![egui::Event::PointerMoved(at(15.0))], &mut draw);
    frames.run(vec![button(at(15.0), false)], &mut draw);
    frames.run(Vec::new(), &mut draw);

    let document = editor.clip.document.as_ref().unwrap();
    assert_eq!(document.frames(Some(head)), vec![5, 15, 30], "both picked keys moved five frames");
    assert_eq!(
        editor.clip.selected_keys,
        BTreeSet::from([(head, Channel::Both, 5), (head, Channel::Both, 15)]),
        "and stay picked"
    );
    assert_eq!(editor.clip.undo.len(), 1, "one step of the undo history");
}

#[test]
fn a_group_drag_that_cannot_move_leaves_undo_and_redo_alone() {
    let lib = Arc::new(AvatarLibrary::load());
    let rig = &lib.rig;
    let head = rig.names["mHead"];
    let mut document = Document::new();
    document.range(0, 30);
    for at in [0, 10, 30] {
        let mut rotations = rig.local_rot.clone();
        rotations[head] = Quat::from_rotation_z(at as f32 / 50.0) * rotations[head];
        document
            .record(rig, &frame(&lib, &rotations, &rig.local_pos, &rig.scale), at, &[head], &[])
            .unwrap();
    }
    let document = Arc::new(document);
    let mut editor = Editor {
        open: true,
        clip: State {
            active: true,
            document: Some(document.clone()),
            redo: vec![document.clone()],
            // the group holds a key at frame 0, dragged five frames left
            selected_keys: BTreeSet::from([(head, Channel::Both, 0), (head, Channel::Both, 10)]),
            drag_key: Some(((head, Channel::Both), 10, 5)),
            ..Default::default()
        },
        ..Default::default()
    };
    editor.finish_timeline_key_drag(false);
    assert_eq!(editor.clip.document.as_ref().unwrap().frames(Some(head)), vec![0, 10, 30]);
    assert!(editor.clip.undo.is_empty(), "nothing moved, nothing to undo");
    assert_eq!(editor.clip.redo.len(), 1, "the redo history is kept");
    assert_eq!(editor.clip.drag_key, None);
}

#[test]
fn delete_removes_every_picked_key_in_one_undo_step() {
    let lib = Arc::new(AvatarLibrary::load());
    let rig = &lib.rig;
    let head = rig.names["mHead"];
    let mut document = Document::new();
    document.range(0, 30);
    for at in [0, 10, 20, 30] {
        let mut rotations = rig.local_rot.clone();
        rotations[head] = Quat::from_rotation_z(at as f32 / 50.0) * rotations[head];
        document
            .record(rig, &frame(&lib, &rotations, &rig.local_pos, &rig.scale), at, &[head], &[])
            .unwrap();
    }
    let mut editor = Editor {
        open: true,
        clip: State {
            active: true,
            document: Some(Arc::new(document)),
            selected_keys: BTreeSet::from([(head, Channel::Both, 10), (head, Channel::Both, 20)]),
            ..Default::default()
        },
        ..Default::default()
    };
    let ctx = egui::Context::default();
    assert!(editor.handle_timeline_shortcut(&ctx, egui::Key::Delete, egui::Modifiers::NONE));
    assert_eq!(editor.clip.document.as_ref().unwrap().frames(Some(head)), vec![0, 30]);
    assert!(editor.clip.selected_keys.is_empty());
    assert_eq!(editor.clip.undo.len(), 1);
    // with nothing picked and no bone selected, Delete is left to the viewer
    assert!(!editor.handle_timeline_shortcut(&ctx, egui::Key::Delete, egui::Modifiers::NONE));
    assert!(editor.handle_timeline_shortcut(&ctx, egui::Key::A, egui::Modifiers::COMMAND));
    assert_eq!(
        editor.clip.selected_keys,
        BTreeSet::from([(head, Channel::Both, 0), (head, Channel::Both, 30)])
    );
    assert!(editor.handle_timeline_shortcut(&ctx, egui::Key::Escape, egui::Modifiers::NONE));
    assert!(editor.clip.selected_keys.is_empty());
    assert!(!editor.handle_timeline_shortcut(&ctx, egui::Key::Escape, egui::Modifiers::NONE));
}

#[test]
fn shift_and_a_drag_from_a_key_boxes_keys_instead_of_moving_it() {
    use crate::ui::widgets::elide_tests::Frames;
    let lib = Arc::new(AvatarLibrary::load());
    let rig = &lib.rig;
    let world = World::new(lib.clone());
    let head = rig.names["mHead"];
    let mut document = Document::new();
    document.range(0, 30);
    for at in [0, 10, 20, 30] {
        let mut rotations = rig.local_rot.clone();
        rotations[head] = Quat::from_rotation_z(at as f32 / 50.0) * rotations[head];
        document
            .record(rig, &frame(&lib, &rotations, &rig.local_pos, &rig.scale), at, &[head], &[])
            .unwrap();
    }
    let mut editor = Editor {
        open: true,
        selected: Some(head),
        clip: State {
            active: true,
            document: Some(Arc::new(document)),
            ..Default::default()
        },
        ..Default::default()
    };
    let palette = crate::theme::Theme::default().palette();
    let mut frames = Frames::new();
    let mut draw = |ui: &mut egui::Ui| editor.studio_timeline_overlay(ui.ctx(), &palette, &world);
    frames.run(Vec::new(), &mut draw);
    let baseline = frames
        .shapes(Vec::new(), &mut draw)
        .into_iter()
        .filter_map(|shape| {
            let egui::Shape::LineSegment { points, .. } = shape else {
                return None;
            };
            ((points[0].y - points[1].y).abs() < 0.1 && (points[1].x - points[0].x) > 80.0).then_some(points)
        })
        .max_by(|a, b| a[0].y.total_cmp(&b[0].y))
        .expect("timeline track baseline");
    let at = |frame: f32| egui::pos2(baseline[0].x + (baseline[1].x - baseline[0].x) * frame / 30.0, baseline[0].y);
    let shift = egui::Modifiers {
        shift: true,
        ..Default::default()
    };
    let button = |pos, pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: shift,
    };
    let end = at(21.0) + egui::vec2(0.0, 8.0);
    // pressed right on the key of frame 10, then dragged past frame 20
    frames.run(
        vec![
            egui::Event::ModifiersChanged(shift),
            egui::Event::PointerMoved(at(10.0)),
            button(at(10.0), true),
        ],
        &mut draw,
    );
    frames.run(vec![egui::Event::PointerMoved(at(14.0) + egui::vec2(0.0, 6.0))], &mut draw);
    frames.run(vec![egui::Event::PointerMoved(end)], &mut draw);
    frames.run(vec![button(end, false)], &mut draw);
    frames.run(vec![egui::Event::ModifiersChanged(egui::Modifiers::NONE)], &mut draw);

    assert_eq!(
        editor.clip.selected_keys,
        BTreeSet::from([(head, Channel::Both, 10), (head, Channel::Both, 20)])
    );
    assert!(editor.clip.key_box.is_none());
    let document = editor.clip.document.as_ref().unwrap();
    assert_eq!(document.frames(Some(head)), vec![0, 10, 20, 30], "no key moved");
    assert!(editor.clip.undo.is_empty());
}

#[test]
fn ctrl_c_with_several_picked_keys_copies_them_and_ctrl_v_pastes_them_at_the_playhead() {
    let lib = Arc::new(AvatarLibrary::load());
    let rig = &lib.rig;
    let head = rig.names["mHead"];
    let mut document = Document::new();
    document.range(0, 60);
    for at in [0, 10, 20] {
        let mut rotations = rig.local_rot.clone();
        rotations[head] = Quat::from_rotation_z(at as f32 / 50.0) * rotations[head];
        document
            .record(rig, &frame(&lib, &rotations, &rig.local_pos, &rig.scale), at, &[head], &[])
            .unwrap();
    }
    let mut editor = Editor {
        open: true,
        clip: State {
            active: true,
            document: Some(Arc::new(document)),
            selected_keys: BTreeSet::from([(head, Channel::Both, 10), (head, Channel::Both, 20)]),
            ..Default::default()
        },
        ..Default::default()
    };
    let ctx = egui::Context::default();
    assert!(editor.handle_timeline_shortcut(&ctx, egui::Key::C, egui::Modifiers::COMMAND));
    assert!(editor.clip.clipboard.is_empty(), "the keys, not the pose");
    editor.clip.frame = 40;
    assert!(editor.handle_timeline_shortcut(&ctx, egui::Key::V, egui::Modifiers::COMMAND));
    assert_eq!(editor.clip.document.as_ref().unwrap().frames(Some(head)), vec![0, 10, 20, 40, 50]);
    assert_eq!(
        editor.clip.selected_keys,
        BTreeSet::from([(head, Channel::Both, 40), (head, Channel::Both, 50)]),
        "the pasted keys are picked"
    );
    // one picked key (a plain click) still copies the frame's pose
    editor.clip.selected_keys = BTreeSet::from([(head, Channel::Both, 10)]);
    editor.clip.frame = 10;
    assert!(editor.handle_timeline_shortcut(&ctx, egui::Key::C, egui::Modifiers::COMMAND));
    assert!(!editor.clip.clipboard.is_empty());
    assert!(editor.clip.key_clipboard.is_empty());
}

#[test]
fn a_box_dragged_from_under_the_lanes_does_not_move_the_window() {
    use crate::ui::widgets::elide_tests::Frames;
    let lib = Arc::new(AvatarLibrary::load());
    let rig = &lib.rig;
    let world = World::new(lib.clone());
    let head = rig.names["mHead"];
    let mut document = Document::new();
    document.range(0, 30);
    for at in [0, 10, 20, 30] {
        let mut rotations = rig.local_rot.clone();
        rotations[head] = Quat::from_rotation_z(at as f32 / 50.0) * rotations[head];
        document
            .record(rig, &frame(&lib, &rotations, &rig.local_pos, &rig.scale), at, &[head], &[])
            .unwrap();
    }
    let mut editor = Editor {
        open: true,
        selected: Some(head),
        clip: State {
            active: true,
            document: Some(Arc::new(document)),
            ..Default::default()
        },
        ..Default::default()
    };
    let palette = crate::theme::Theme::default().palette();
    let mut frames = Frames::new();
    let mut draw = |ui: &mut egui::Ui| editor.studio_timeline_overlay(ui.ctx(), &palette, &world);
    let baseline = |frames: &mut Frames, draw: &mut dyn FnMut(&mut egui::Ui)| {
        frames
            .shapes(Vec::new(), draw)
            .into_iter()
            .filter_map(|shape| {
                let egui::Shape::LineSegment { points, .. } = shape else {
                    return None;
                };
                ((points[0].y - points[1].y).abs() < 0.1 && (points[1].x - points[0].x) > 80.0).then_some(points)
            })
            .max_by(|a, b| a[0].y.total_cmp(&b[0].y))
            .expect("timeline track baseline")
    };
    frames.run(Vec::new(), &mut draw);
    let before = baseline(&mut frames, &mut draw);
    let at = |frame: f32, below: f32| egui::pos2(before[0].x + (before[1].x - before[0].x) * frame / 30.0, before[0].y + below);
    let ctrl = egui::Modifiers {
        ctrl: true,
        ..Default::default()
    };
    let button = |pos, pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: ctrl,
    };
    // from under the only lane, up and across the keys of frames 10 and 20
    let start = at(8.0, 60.0);
    let end = at(22.0, -6.0);
    frames.run(
        vec![
            egui::Event::ModifiersChanged(ctrl),
            egui::Event::PointerMoved(start),
            button(start, true),
        ],
        &mut draw,
    );
    frames.run(vec![egui::Event::PointerMoved(start + egui::vec2(10.0, -10.0))], &mut draw);
    frames.run(vec![egui::Event::PointerMoved(end)], &mut draw);
    frames.run(vec![button(end, false)], &mut draw);
    frames.run(vec![egui::Event::ModifiersChanged(egui::Modifiers::NONE)], &mut draw);
    let after = baseline(&mut frames, &mut draw);

    assert_eq!(before, after, "the window stays where it was");
    assert_eq!(
        editor.clip.selected_keys,
        BTreeSet::from([(head, Channel::Both, 10), (head, Channel::Both, 20)])
    );
}

#[test]
fn a_right_click_over_the_lanes_drops_the_picked_keys() {
    use crate::ui::widgets::elide_tests::Frames;
    let lib = Arc::new(AvatarLibrary::load());
    let rig = &lib.rig;
    let world = World::new(lib.clone());
    let head = rig.names["mHead"];
    let mut document = Document::new();
    document.range(0, 30);
    for at in [0, 10, 20, 30] {
        let mut rotations = rig.local_rot.clone();
        rotations[head] = Quat::from_rotation_z(at as f32 / 50.0) * rotations[head];
        document
            .record(rig, &frame(&lib, &rotations, &rig.local_pos, &rig.scale), at, &[head], &[])
            .unwrap();
    }
    let mut editor = Editor {
        open: true,
        selected: Some(head),
        clip: State {
            active: true,
            document: Some(Arc::new(document)),
            selected_keys: BTreeSet::from([(head, Channel::Both, 10), (head, Channel::Both, 20)]),
            ..Default::default()
        },
        ..Default::default()
    };
    let palette = crate::theme::Theme::default().palette();
    let mut frames = Frames::new();
    let mut draw = |ui: &mut egui::Ui| editor.studio_timeline_overlay(ui.ctx(), &palette, &world);
    frames.run(Vec::new(), &mut draw);
    let lane = frames
        .shapes(Vec::new(), &mut draw)
        .into_iter()
        .filter_map(|shape| {
            let egui::Shape::LineSegment { points, .. } = shape else {
                return None;
            };
            ((points[0].y - points[1].y).abs() < 0.1 && (points[1].x - points[0].x) > 80.0).then_some(points)
        })
        .max_by(|a, b| a[0].y.total_cmp(&b[0].y))
        .expect("timeline track baseline");
    let at = egui::pos2((lane[0].x + lane[1].x) / 2.0, lane[0].y - 4.0);
    let button = |pressed| egui::Event::PointerButton {
        pos: at,
        button: egui::PointerButton::Secondary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    frames.run(vec![egui::Event::PointerMoved(at), button(true)], &mut draw);
    frames.run(vec![button(false)], &mut draw);
    frames.run(Vec::new(), &mut draw);
    assert!(editor.clip.selected_keys.is_empty());
}

#[test]
fn ctrl_or_shift_click_adds_a_joint_in_the_animation_editor_and_a_plain_click_resets() {
    let lib = Arc::new(AvatarLibrary::load());
    let rig = lib.rig.clone();
    let original = frame(&lib, &rig.local_rot, &rig.local_pos, &rig.scale);
    let (head, left, right) = (rig.names["mHead"], rig.names["mEyeLeft"], rig.names["mEyeRight"]);
    let mut editor = Editor::default();
    editor.toggle();
    editor.clip.active = true;
    editor.clip.rig = Some(rig.clone());
    editor.clip.document = Some(Arc::new(Document::new()));
    editor.clip_click_bone(left, &rig, &original, false);
    editor.clip_click_bone(right, &rig, &original, true);
    assert_eq!(editor.selected, Some(left));
    assert_eq!(editor.clip_followers(), vec![right]);
    assert!(editor.clip_follows(right) && !editor.clip_follows(left));
    // a second click with the modifier takes it out again
    editor.clip_click_bone(right, &rig, &original, true);
    assert!(editor.clip_followers().is_empty());
    // the selected joint taken out: the follower leads alone
    editor.clip_click_bone(right, &rig, &original, true);
    editor.clip_click_bone(left, &rig, &original, true);
    assert_eq!(editor.selected, Some(right));
    assert!(editor.clip_followers().is_empty());
    // a drag on a follower makes it lead and keeps the others
    editor.clip_click_bone(left, &rig, &original, true);
    editor.clip_grab_bone(left, &rig, &original);
    assert_eq!((editor.selected, editor.clip_followers()), (Some(left), vec![right]));
    // a plain click selects that joint alone
    editor.clip_click_bone(head, &rig, &original, false);
    assert_eq!(editor.selected, Some(head));
    assert!(editor.clip_followers().is_empty());
}

#[test]
fn a_joint_selected_from_the_timeline_never_takes_over_the_joints_picked_with_another() {
    let lib = Arc::new(AvatarLibrary::load());
    let rig = lib.rig.clone();
    let original = frame(&lib, &rig.local_rot, &rig.local_pos, &rig.scale);
    let (head, left, right) = (rig.names["mHead"], rig.names["mEyeLeft"], rig.names["mEyeRight"]);
    let mut editor = Editor::default();
    editor.toggle();
    editor.clip.active = true;
    editor.clip.rig = Some(rig.clone());
    editor.clip.document = Some(Arc::new(Document::new()));
    editor.clip_click_bone(left, &rig, &original, false);
    editor.clip_click_bone(right, &rig, &original, true);
    // a row or a key of another joint: that joint alone, the eyes no longer follow
    editor.clip_lead_bone(head, &rig, &original);
    assert_eq!(editor.selected, Some(head));
    assert!(editor.clip_followers().is_empty());
    // a row or a key of a joint of the selection: it leads, the other still follows
    editor.clip_click_bone(left, &rig, &original, false);
    editor.clip_click_bone(right, &rig, &original, true);
    editor.clip_lead_bone(right, &rig, &original);
    assert_eq!((editor.selected, editor.clip_followers()), (Some(right), vec![left]));
    // the selected joint's own row or key keeps its followers
    editor.clip_lead_bone(right, &rig, &original);
    assert_eq!(editor.clip_followers(), vec![left]);
    // leaving the animation editor forgets them
    editor.leave_clip();
    assert!(editor.clip.together.is_empty());
}

#[test]
fn every_other_way_of_selecting_a_joint_keeps_the_joints_picked_together_right() {
    let lib = Arc::new(AvatarLibrary::load());
    let rig = lib.rig.clone();
    let original = frame(&lib, &rig.local_rot, &rig.local_pos, &rig.scale);
    let (head, left, right) = (rig.names["mHead"], rig.names["mEyeLeft"], rig.names["mEyeRight"]);
    let mut editor = Editor::default();
    editor.toggle();
    editor.clip.active = true;
    editor.clip.rig = Some(rig.clone());
    editor.clip.document = Some(Arc::new(Document::new()));
    // the joint list, a pole, a binding or a link select through `select`
    editor.clip_click_bone(left, &rig, &original, false);
    editor.clip_click_bone(right, &rig, &original, true);
    editor.select(head, &rig, &original);
    assert_eq!(editor.selected, Some(head));
    assert!(editor.clip_followers().is_empty(), "the eyes do not follow the head");
    editor.clip_click_bone(left, &rig, &original, false);
    editor.clip_click_bone(right, &rig, &original, true);
    editor.select(right, &rig, &original);
    assert_eq!((editor.selected, editor.clip_followers()), (Some(right), vec![left]));
    // Shift + click on the selected joint still hands the lead to a follower
    editor.clip_click_bone(right, &rig, &original, true);
    assert_eq!((editor.selected, editor.clip_followers()), (Some(left), vec![]));
}

#[test]
fn a_joint_added_to_the_selection_does_not_give_the_selected_joint_its_limbs_pole() {
    let lib = Arc::new(AvatarLibrary::load());
    let rig = lib.rig.clone();
    let original = frame(&lib, &rig.local_rot, &rig.local_pos, &rig.scale);
    let (chest, wrist) = (rig.names["mChest"], rig.names["mWristLeft"]);
    let mut editor = Editor::default();
    editor.toggle();
    editor.clip.active = true;
    editor.clip.rig = Some(rig.clone());
    editor.clip.document = Some(Arc::new(Document::new()));
    editor.clip_click_bone(chest, &rig, &original, false);
    // Ctrl + click on the wrist's handle adds it: the chest stays selected
    // and must not start with the arm's pole
    editor.clip_click_bone(wrist, &rig, &original, true);
    assert_eq!(editor.selected, Some(chest));
    assert!(!editor.takes_limb_pole(wrist));
    // selected alone, the wrist takes its own limb's pole as before
    editor.clip_click_bone(wrist, &rig, &original, false);
    assert!(editor.takes_limb_pole(wrist));
}

#[test]
fn joints_selected_together_turn_with_the_selected_one_and_are_keyed_with_it() {
    let lib = Arc::new(AvatarLibrary::load());
    let rig = lib.rig.clone();
    let world = World::new(lib.clone());
    let original = frame(&lib, &rig.local_rot, &rig.local_pos, &rig.scale);
    let (left, right) = (rig.names["mShoulderLeft"], rig.names["mShoulderRight"]);
    let mut editor = Editor::default();
    editor.toggle();
    editor.clip.active = true;
    editor.clip.rig = Some(rig.clone());
    editor.clip.document = Some(Arc::new(Document::new()));
    editor.clip_click_bone(left, &rig, &original, false);
    editor.clip_click_bone(right, &rig, &original, true);
    editor.mode = Mode::Direct;
    editor.orient = true;
    editor.degrees.x += 40.0;
    editor.commit_manipulation(&rig, &original, true);
    assert!(editor.authoring.owns(right), "the follower's turn is an authored edit of its own");
    assert!(editor.clip.modified.contains(&right), "and it counts as changed for Key changes");

    editor.clip.capture = Some(Capture::Bone(left));
    editor.capture_clip(&world, &original);
    let mut rest = Document::new();
    rest.record(&rig, &original, 0, &[left, right], &[]).unwrap();
    let key = |document: &Document, bone: usize| {
        document
            .tracks
            .iter()
            .find(|track| track.bone == bone)
            .and_then(|track| track.motion.rot_keys.iter().find(|key| key.time == 0.0))
            .map(|key| key.rotation)
            .expect("a key at frame 0")
    };
    let document = editor.clip.document.as_ref().unwrap();
    let (turned_left, turned_right) = (
        key(document, left).angle_between(key(&rest, left)),
        key(document, right).angle_between(key(&rest, right)),
    );
    assert!(turned_left > 0.6, "the selected joint turned: {turned_left}");
    assert!((turned_left - turned_right).abs() < 0.01, "{turned_left} vs {turned_right}");
}

#[test]
fn turning_a_joint_with_its_parent_picked_holds_steady_over_a_drag() {
    let lib = Arc::new(AvatarLibrary::load());
    let rig = lib.rig.clone();
    let original = frame(&lib, &rig.local_rot, &rig.local_pos, &rig.scale);
    let (elbow, wrist) = (rig.names["mElbowLeft"], rig.names["mWristLeft"]);
    let mut editor = Editor::default();
    editor.toggle();
    editor.clip.active = true;
    editor.clip.rig = Some(rig.clone());
    editor.clip.document = Some(Arc::new(Document::new()));
    editor.clip_click_bone(wrist, &rig, &original, false);
    editor.clip_click_bone(elbow, &rig, &original, true);
    editor.mode = Mode::Direct;
    editor.orient = true;
    // the shown pose follows the edits a frame later, as in the viewer
    let mut shown = frame(&lib, &rig.local_rot, &rig.local_pos, &rig.scale);
    let mut turns = Vec::new();
    for _ in 0..8 {
        editor.degrees.x += 5.0;
        editor.commit_manipulation(&rig, &shown, true);
        let mut rotations = rig.local_rot.clone();
        for edit in editor.authoring.request(&editor.goals, &[]) {
            if let Some(rotation) = edit.rotation {
                rotations[edit.bone] = rotation;
            }
        }
        shown = frame(&lib, &rotations, &rig.local_pos, &rig.scale);
        turns.push(rotations[elbow].angle_between(rig.local_rot[elbow]));
    }
    // the parent turns with the handle on every frame of the drag, instead
    // of every other one (the joint shook between a turned and a held pose)
    assert!(turns.windows(2).all(|pair| pair[1] - pair[0] > 0.05), "{turns:?}");
    // and the selected joint holds the handle's rotation under it
    let goal = editor.goals.iter().find(|goal| goal.bone == wrist).expect("the wrist's goal");
    let held = (shown.model.inverse() * shown.joints[wrist]).to_scale_rotation_translation().1;
    let wanted = goal.rotation.expect("a rotation goal");
    assert!(held.angle_between(wanted) < 0.01, "{held} vs {wanted}");
}

#[test]
fn the_animation_editor_keeps_its_tool_and_shift_does_not_turn_rotate_into_move() {
    let lib = Arc::new(AvatarLibrary::load());
    let rig = lib.rig.clone();
    let original = frame(&lib, &rig.local_rot, &rig.local_pos, &rig.scale);
    let mut editor = Editor::default();
    editor.toggle();
    editor.clip.active = true;
    editor.clip.timeline_open = true;
    editor.clip.rig = Some(rig.clone());
    editor.clip.document = Some(Arc::new(Document::new()));
    editor.select(rig.names["mHead"], &rig, &original);
    assert_eq!(editor.tool, Tool::Move);
    // R switches the gizmo to Rotate
    let ctx = egui::Context::default();
    assert!(editor.handle_timeline_shortcut(&ctx, egui::Key::R, egui::Modifiers::NONE));
    assert_eq!(editor.tool, Tool::Rotate);
    // another joint keeps it, and Shift (finer) keeps it
    editor.select(rig.names["mNeck"], &rig, &original);
    assert_eq!(editor.tool, Tool::Rotate);
    assert_eq!(editor.active_tool(egui::Modifiers::SHIFT), Tool::Rotate);
    assert!(editor.gizmo_visible(egui::Modifiers::SHIFT));
    assert_eq!(editor.active_tool(egui::Modifiers::CTRL), Tool::Rotate);
    assert!(editor.handle_timeline_shortcut(&ctx, egui::Key::R, egui::Modifiers::NONE));
    assert_eq!(editor.tool, Tool::Move);
    // outside the animation editor, Shift still means a free point move
    editor.clip.active = false;
    editor.tool = Tool::Rotate;
    assert_eq!(editor.active_tool(egui::Modifiers::SHIFT), Tool::Move);
    assert!(!editor.gizmo_visible(egui::Modifiers::SHIFT));
}

#[test]
fn an_edited_joints_fields_hold_still_while_the_shown_pose_only_jitters() {
    let lib = Arc::new(AvatarLibrary::load());
    let rig = lib.rig.clone();
    let original = frame(&lib, &rig.local_rot, &rig.local_pos, &rig.scale);
    let head = rig.names["mHead"];
    let mut editor = Editor::default();
    editor.toggle();
    editor.clip.active = true;
    editor.clip.rig = Some(rig.clone());
    editor.clip.document = Some(Arc::new(Document::new()));
    editor.mode = Mode::Direct;
    editor.select(head, &rig, &original);
    editor.orient = true;
    editor.degrees.z += 20.0;
    editor.commit_manipulation(&rig, &original, true);
    assert!(editor.authoring.owns(head));
    for _ in 0..4 {
        editor.sync_authored_selection(&original);
    }
    let (position, degrees) = (editor.position, editor.degrees);
    // the shown pose moves by a hair (another motion, rounding): nothing was edited
    let mut rotations = rig.local_rot.clone();
    rotations[rig.pelvis] = Quat::from_rotation_z(0.002) * rotations[rig.pelvis];
    let jittered = frame(&lib, &rotations, &rig.local_pos, &rig.scale);
    for _ in 0..4 {
        editor.sync_authored_selection(&jittered);
    }
    assert_eq!((editor.position, editor.degrees), (position, degrees));
    // a seek reads them again
    editor.clip.cursor += 1.0;
    editor.sync_authored_selection(&jittered);
    assert_ne!(editor.degrees, degrees);
}

#[test]
fn the_drafts_list_shows_every_draft_in_its_place_while_switching() {
    let named = |name: &str| {
        let mut document = Document::new();
        document.name = name.into();
        Arc::new(document)
    };
    let mut state = State {
        document: Some(named("A")),
        ..Default::default()
    };
    let old = std::mem::replace(state.document.as_mut().unwrap(), named("B"));
    state.shelve(old);
    let old = std::mem::replace(state.document.as_mut().unwrap(), named("C"));
    state.shelve(old);
    let names = |state: &State| {
        state
            .draft_order()
            .into_iter()
            .map(|entry| match entry {
                Some(index) => state.history[index].name.clone(),
                None => format!("[{}]", state.document.as_ref().unwrap().name),
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(names(&state), ["A", "B", "[C]"]);
    assert!(state.pick_draft(0));
    assert_eq!(names(&state), ["[A]", "B", "C"]);
    assert!(state.pick_draft(1));
    assert_eq!(names(&state), ["A", "[B]", "C"]);
    assert!(!state.pick_draft(1), "the open draft is already open");
    assert!(state.pick_draft(2));
    assert_eq!(names(&state), ["A", "B", "[C]"]);
}

#[test]
fn the_animation_editor_buttons_use_icons_the_viewer_carries() {
    for icon in [
        "bone-filled",
        "keyframe-filled",
        "key-filled",
        "device-floppy-filled",
        "file-export",
        "upload",
        "restore",
        "refresh",
    ] {
        assert!(crate::ui::icons::embedded(icon), "{icon}");
    }
}

/// Joints a pose stand's or an animation layer's animation turns under the
/// editor, each its own way.
const ANIMATED: [&str; 7] = [
    "mShoulderLeft",
    "mElbowLeft",
    "mWristLeft",
    "mNeck",
    "mHead",
    "mHipLeft",
    "mKneeLeft",
];
fn animation(rig: &Rig) -> Vec<Quat> {
    let mut rotations = rig.local_rot.clone();
    for (i, name) in ANIMATED.iter().enumerate() {
        let bone = rig.names[*name];
        rotations[bone] = (rig.local_rot[bone] * Quat::from_euler(EulerRot::ZYX, 0.5 + 0.1 * i as f32, -0.3, 0.4)).normalize();
    }
    rotations
}
/// Turn `name` by `touch` in its own frame, as a short gizmo drag does.
fn nudge(editor: &mut Editor, rig: &Rig, shown: &Frame, name: &str, touch: Quat) {
    let bone = rig.names[name];
    editor.select(bone, rig, shown);
    let turned = (shown.model.inverse() * shown.joints[bone]).to_scale_rotation_translation().1;
    editor.set_rotation(turned * touch);
    editor.commit_manipulation(rig, shown, true);
}
fn key_at_start(editor: &Editor, bone: usize) -> Quat {
    let document = editor.clip.document.as_ref().expect("a recorded animation");
    let track = document.tracks.iter().find(|t| t.bone == bone).expect("every joint is recorded");
    track.motion.rotation_at(0.0).expect("a key at the start")
}

#[test]
fn touching_every_joint_over_an_animation_records_the_touches_only() {
    let lib = Arc::new(AvatarLibrary::load());
    let rig = lib.rig.clone();
    let mut world = World::new(lib.clone());
    let playing = animation(&rig);
    based(&mut world, &playing, &rig.local_pos);
    let shown = frame(&lib, &playing, &rig.local_pos, &rig.scale);
    let touch = Quat::from_rotation_x(0.01);
    let mut editor = Editor::default();
    editor.toggle();
    for name in ANIMATED {
        nudge(&mut editor, &rig, &shown, name, touch);
    }
    // "Capture current IK pose" and "Create" record through the same frame
    editor.new_clip(&world, &shown);
    for name in ANIMATED {
        let bone = rig.names[name];
        let key = key_at_start(&editor, bone);
        assert!(key.dot(rig.local_rot[bone] * touch).abs() > 0.9999, "{name} keeps the touch");
        assert!(key.dot(playing[bone]).abs() < 0.99, "{name} leaves the animation out");
    }
}

#[test]
fn edits_follow_the_animation_under_them_when_it_is_excluded() {
    let lib = Arc::new(AvatarLibrary::load());
    let rig = lib.rig.clone();
    let mut world = World::new(lib.clone());
    let playing = animation(&rig);
    based(&mut world, &playing, &rig.local_pos);
    let mut editor = Editor::default();
    editor.toggle();
    editor.follow_edit_base(&world);
    let shown = frame(&lib, &playing, &rig.local_pos, &rig.scale);
    let touch = Quat::from_rotation_x(0.01);
    for name in ANIMATED {
        nudge(&mut editor, &rig, &shown, name, touch);
    }
    // Exclude current avatar animations: the base is the rest skeleton
    based(&mut world, &rig.local_rot, &rig.local_pos);
    editor.follow_edit_base(&world);
    editor.new_clip(&world, &frame(&lib, &rig.local_rot, &rig.local_pos, &rig.scale));
    for name in ANIMATED {
        let bone = rig.names[name];
        let key = key_at_start(&editor, bone);
        assert!(key.dot(rig.local_rot[bone] * touch).abs() > 0.9999, "{name} keeps the touch");
        assert!(key.dot(playing[bone]).abs() < 0.99, "{name} leaves the animation out");
    }
}

#[test]
fn a_contact_set_over_an_animation_follows_it_away() {
    let lib = Arc::new(AvatarLibrary::load());
    let rig = lib.rig.clone();
    let mut world = World::new(lib.clone());
    let playing = animation(&rig);
    based(&mut world, &playing, &rig.local_pos);
    let mut editor = Editor::default();
    editor.toggle();
    editor.follow_edit_base(&world);
    let shown = frame(&lib, &playing, &rig.local_pos, &rig.scale);
    // a wrist contact left where the animation holds the hand
    editor.select(rig.names["mWristLeft"], &rig, &shown);
    editor.commit();
    assert_eq!(editor.request().goals.len(), 1);
    based(&mut world, &rig.local_rot, &rig.local_pos);
    editor.follow_edit_base(&world);
    editor.new_clip(&world, &frame(&lib, &rig.local_rot, &rig.local_pos, &rig.scale));
    for name in ["mShoulderLeft", "mElbowLeft"] {
        let bone = rig.names[name];
        assert!(
            key_at_start(&editor, bone).dot(rig.local_rot[bone]).abs() > 0.999,
            "{name} does not reach for the animation's hand"
        );
    }
}

#[test]
fn a_new_animation_with_no_edit_yet_needs_no_base() {
    // Avatar Studio's first Animate, before any edit session gave a base
    let lib = Arc::new(AvatarLibrary::load());
    let rig = lib.rig.clone();
    let world = World::new(lib.clone());
    assert!(world.ik_edit_base.is_none());
    let shown = frame(&lib, &animation(&rig), &rig.local_pos, &rig.scale);
    let mut editor = Editor::default();
    editor.toggle();
    editor.new_clip(&world, &shown);
    assert!(editor.clip.error.is_none(), "{:?}", editor.clip.error);
    assert!(editor.clip.active, "the animation editor opens on the first press");
    let elbow = rig.names["mElbowLeft"];
    assert!(
        key_at_start(&editor, elbow).dot(rig.local_rot[elbow]).abs() > 0.9999,
        "it starts from the rest skeleton"
    );
}

#[test]
fn edits_without_their_base_are_not_recorded() {
    let lib = Arc::new(AvatarLibrary::load());
    let rig = lib.rig.clone();
    let world = World::new(lib.clone());
    let shown = frame(&lib, &animation(&rig), &rig.local_pos, &rig.scale);
    let mut editor = Editor::default();
    editor.toggle();
    nudge(&mut editor, &rig, &shown, "mElbowLeft", Quat::from_rotation_x(0.01));
    editor.new_clip(&world, &shown);
    assert!(editor.clip.document.is_none());
    assert!(editor.clip.error.is_some());
}

#[test]
fn the_scene_hands_the_editor_the_pose_under_its_edits() {
    let lib = AvatarLibrary::load();
    let rig = &lib.rig;
    let playing = animation(rig);
    let pelvis = Vec3::new(0.0, 0.0, 0.2);
    let mut pose = ik::Pose::default();
    pose.edit = ik::EditRequest {
        active: true,
        joints: vec![ik::JointEdit {
            bone: rig.names["mHead"],
            rotation: Some(Quat::from_rotation_x(0.7)),
            translation: None,
            weight: 1.0,
        }],
        ..Default::default()
    };
    let now = Instant::now();
    pose.apply(rig, &playing, &rig.local_pos, pelvis, &rig.scale, now, true).unwrap();
    let base = pose.edit_base.clone().expect("an edit session has a base");
    assert_eq!(base.pose.rotations, playing, "the animation, without the edit");
    let offset = pelvis / rig.parent_scale[rig.pelvis];
    assert!(base.pose.positions[rig.pelvis].abs_diff_eq(rig.local_pos[rig.pelvis] + offset, 1e-6));
    pose.apply(rig, &playing, &rig.local_pos, pelvis, &rig.scale, now, true).unwrap();
    assert!(
        Arc::ptr_eq(&base, pose.edit_base.as_ref().unwrap()),
        "an unchanged base is not copied again"
    );
    pose.edit = ik::EditRequest::default();
    let _ = pose.apply(rig, &playing, &rig.local_pos, pelvis, &rig.scale, now, true);
    assert!(pose.edit_base.is_none(), "no base outside an edit session");
}

#[test]
fn location_keying_moves_a_joint_out_of_its_ik_chain() {
    let lib = Arc::new(AvatarLibrary::load());
    let rig = lib.rig.clone();
    let original = frame(&lib, &rig.local_rot, &rig.local_pos, &rig.scale);
    let wrist = rig.names["mWristLeft"];
    let mut editor = Editor::default();
    editor.clip.active = true;

    editor.select(wrist, &rig, &original);
    assert_eq!(editor.mode, Mode::Ik, "Auto keeps the chain");

    for keying in [document::Keying::Location, document::Keying::LocationRotation] {
        editor.clip.keying = keying;
        editor.select(wrist, &rig, &original);
        assert_eq!(editor.mode, Mode::Direct, "{keying:?} moves the wrist alone");
        assert!(editor.pole.is_none());
    }

    // an IK goal kept from before is taken alone too
    editor.clip.keying = document::Keying::Auto;
    editor.select(wrist, &rig, &original);
    editor.commit();
    editor.clip.keying = document::Keying::Location;
    editor.select(wrist, &rig, &original);
    assert_eq!(editor.mode, Mode::Direct);

    // Rotation keys only turn: the chain is offered again
    editor.clip.keying = document::Keying::Rotation;
    editor.select(rig.names["mHead"], &rig, &original);
    assert_eq!(editor.mode, Mode::Ik);
    // and outside the animation editor the choice does nothing
    editor.clip.keying = document::Keying::Location;
    editor.clip.active = false;
    editor.select(wrist, &rig, &original);
    assert_eq!(editor.mode, Mode::Ik);
}

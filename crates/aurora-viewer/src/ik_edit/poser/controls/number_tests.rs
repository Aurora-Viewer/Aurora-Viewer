//! The X / Y / Z number fields through real frames of the whole poser.

use super::super::tests::{projector, render, selected_fixture};
use super::super::*;
use super::{Typed, typed_id};
use crate::ui::widgets::elide_tests::{Frames, Text, painted};
use egui::{Event, Key, Modifiers, Pos2};

struct Bench {
    frames: Frames,
    world: World,
    editor: Editor,
    p: Palette,
    texts: Vec<Text>,
}

impl Bench {
    /// `joint` selected in `transform`, in the full or the compact window.
    fn new(joint: &str, transform: usize, compact: bool) -> Self {
        let (mut world, mut editor) = selected_fixture();
        let bone = world.avatar_lib.rig.names[joint];
        editor.poser.group = visibility::Group::of(joint) as usize;
        editor.poser.transform = transform;
        editor.poser.move_joint_only = true;
        editor.poser.compact = compact;
        editor.poser.joint_open = true;
        render(&mut world, &editor);
        let frame = editor.editor_frame(&world).unwrap();
        editor.select_pose_bone(bone, &world.avatar_lib.rig, &frame);
        let frames = Frames::new();
        let theme = crate::theme::Theme::default();
        theme.apply(&frames.ctx, 1.0);
        crate::ui::fonts::apply(&frames.ctx, crate::ui::fonts::DEFAULT);
        let mut bench = Self {
            frames,
            world,
            editor,
            p: theme.palette(),
            texts: Vec::new(),
        };
        for _ in 0..20 {
            bench.run(Vec::new());
        }
        bench
    }
    fn run(&mut self, events: Vec<Event>) {
        let Self {
            frames, world, editor, p, ..
        } = self;
        let proj = projector(glam::Vec3::Z);
        let texts = frames.run(events, |ui| editor.show_poser(ui.ctx(), p, world, &proj));
        self.texts = texts;
        render(&mut self.world, &self.editor);
    }
    fn idle(&mut self) {
        for _ in 0..4 {
            self.run(Vec::new());
        }
    }
    fn bone(&self, joint: &str) -> usize {
        self.world.avatar_lib.rig.names[joint]
    }
    fn session(&self) -> &data::Session {
        &self.editor.poser.sessions[&self.world.agent_id]
    }
    /// The value the fields show for `joint`, as it is kept.
    fn value(&self, joint: &str) -> Vec3 {
        let frame = self.editor.editor_frame(&self.world).unwrap();
        self.editor
            .joint_value(&self.world.avatar_lib.rig, &frame, self.bone(joint))
            .unwrap()
    }
    /// The label of a row of fields: the handles in the world, painted under
    /// the window, have the same letters.
    fn axis(&self, label: &str) -> egui::Rect {
        self.texts.iter().rfind(|t| t.source == label).expect("the axis").rect
    }
    /// The middle of the X field.
    fn field(&self) -> Pos2 {
        self.field_text().rect.center()
    }
    fn field_text(&self) -> &Text {
        let x = self.axis("X");
        self.texts
            .iter()
            .find(|t| {
                controls::typed_number(&t.source).is_some() && (t.rect.center().y - x.center().y).abs() < 6.0 && t.rect.left() > x.right()
            })
            .expect("the X field")
    }
    fn button(pos: Pos2, pressed: bool) -> Event {
        Event::PointerButton {
            pos,
            pressed,
            button: egui::PointerButton::Primary,
            modifiers: Modifiers::NONE,
        }
    }
    /// A click; a touchpad's tap has its press and release in one frame.
    fn click(&mut self, pos: Pos2, tap: bool) {
        self.run(vec![Event::PointerMoved(pos)]);
        if tap {
            self.run(vec![Self::button(pos, true), Self::button(pos, false)]);
        } else {
            self.run(vec![Self::button(pos, true)]);
            self.run(vec![Self::button(pos, false)]);
        }
        self.run(Vec::new());
    }
    fn key(&mut self, key: Key) {
        self.run(vec![Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        }]);
    }
    /// Click the X field and type `text`, a key at each frame.
    fn type_in(&mut self, text: &str) {
        let at = self.field();
        self.click(at, false);
        assert!(self.frames.ctx.text_edit_focused(), "the field has the keyboard");
        for c in text.chars() {
            self.run(vec![Event::Text(c.into())]);
        }
    }
}

/// A joint for each transform; the face's Position has a field of its own.
const CASES: [(&str, usize, &str, f32); 4] = [
    ("mHead", 0, "12.5", 12.5),
    ("mHead", 1, "-0.0125", -0.0125),
    ("mHead", 2, "1.25", 1.25),
    ("mFaceLipCornerLeft", 1, "0.05", 0.05),
];

#[test]
fn a_typed_number_is_applied_once_on_enter_and_is_one_undo_step() {
    for compact in [false, true] {
        for (joint, transform, text, expected) in CASES {
            let case = format!("{joint}, transform {transform}, compact {compact}");
            let mut b = Bench::new(joint, transform, compact);
            let start = b.session().pose.clone();
            b.type_in(text);
            b.idle();
            assert_eq!(b.field_text().source, text, "{case}: every digit stays");
            assert!(*b.session().pose == *start, "{case}: nothing moves while it is typed");
            assert!(b.session().undo.is_empty(), "{case}");
            b.key(Key::Enter);
            b.idle();
            let value = b.value(joint);
            assert!((value.x - expected).abs() < 1e-4, "{case}: {value:?}");
            assert_eq!(b.session().undo.len(), 1, "{case}: one undo step");
            assert!(*b.session().undo[0] == *start, "{case}: back to before it was typed");
        }
    }
}

#[test]
fn the_last_digit_and_enter_in_one_frame_count() {
    let mut b = Bench::new("mHead", 0, false);
    b.type_in("1");
    b.run(vec![
        Event::Text("5".into()),
        Event::Key {
            key: Key::Enter,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        },
    ]);
    b.idle();
    assert_eq!((b.value("mHead").x, b.session().undo.len()), (15.0, 1));
}

#[test]
fn the_number_shown_typed_again_is_the_exact_one() {
    // 0.004° reads 0°: a 0 typed there is a 0
    let mut b = Bench::new("mTorso", 0, false);
    let rig = b.world.avatar_lib.rig.clone();
    let frame = b.editor.editor_frame(&b.world).unwrap();
    let bone = b.bone("mTorso");
    b.editor.apply_joint_value(&rig, &frame, bone, Vec3::new(0.004, 0.0, 0.0));
    render(&mut b.world, &b.editor);
    b.idle();
    b.type_in("0.0");
    b.key(Key::Enter);
    b.idle();
    assert_eq!((b.value("mTorso").x, b.session().undo.len()), (0.0, 2));
}

#[test]
fn a_number_past_the_end_adds_no_undo_step_when_the_joint_is_there_already() {
    let mut b = Bench::new("mHead", 1, false);
    for _ in 0..2 {
        b.type_in("7");
        b.key(Key::Enter);
        b.idle();
        assert_eq!((b.value("mHead").x, b.session().undo.len()), (5.0, 1));
    }
}

#[test]
fn tab_applies_the_number_and_goes_on_to_the_next_field() {
    let mut b = Bench::new("mHead", 0, false);
    b.type_in("12.5");
    // the track of Y, then its field, the first digit in the same frame
    b.key(Key::Tab);
    b.run(vec![
        Event::Key {
            key: Key::Tab,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        },
        Event::Text("3".into()),
    ]);
    b.key(Key::Enter);
    b.idle();
    let value = b.value("mHead");
    assert!((value - Vec3::new(12.5, 3.0, 0.0)).abs().max_element() < 1e-3, "{value:?}");
    assert_eq!(b.session().undo.len(), 2);
    // an Escape right after Tab is not for the number left behind
    let mut b = Bench::new("mHead", 0, false);
    b.type_in("12.5");
    b.key(Key::Tab);
    b.key(Key::Escape);
    b.idle();
    assert!((b.value("mHead").x - 12.5).abs() < 1e-3, "{:?}", b.value("mHead"));
}

#[test]
fn escape_gives_a_typed_number_up() {
    for (joint, transform, text, _) in CASES {
        let mut b = Bench::new(joint, transform, false);
        let start = b.session().pose.clone();
        b.type_in(text);
        b.key(Key::Escape);
        b.idle();
        assert!(*b.session().pose == *start, "{joint}, transform {transform}");
        assert!(b.session().undo.is_empty(), "{joint}, transform {transform}");
    }
}

#[test]
fn escape_right_after_enter_is_not_for_the_number() {
    let mut b = Bench::new("mHead", 0, false);
    b.type_in("12.5");
    b.key(Key::Enter);
    b.key(Key::Escape);
    b.idle();
    assert!((b.value("mHead").x - 12.5).abs() < 0.01, "{:?}", b.value("mHead"));
    assert_eq!(b.session().undo.len(), 1);
}

#[test]
fn a_number_half_typed_waits_while_another_program_has_the_keyboard() {
    for key in [Key::Enter, Key::Escape] {
        let mut b = Bench::new("mHead", 0, false);
        let start = b.session().pose.clone();
        b.type_in("12");
        b.frames.focused = false;
        b.idle();
        assert!(*b.session().pose == *start, "{key:?}");
        assert!(b.field_text().source.starts_with("12"), "{key:?}: {}", b.field_text().source);
        // keys that arrive all the same, as in an automated run
        b.run(vec![Event::Text(".5".into())]);
        b.frames.focused = true;
        b.idle();
        b.key(key);
        b.idle();
        let expected = if key == Key::Enter { (12.5, 1) } else { (0.0, 0) };
        assert!((b.value("mHead").x - expected.0).abs() < 0.01, "{key:?}: {:?}", b.value("mHead"));
        assert_eq!(b.session().undo.len(), expected.1, "{key:?}");
    }
}

#[test]
fn a_press_on_a_window_over_the_field_applies_the_number() {
    let mut b = Bench::new("mHead", 0, false);
    b.type_in("12.5");
    let at = b.field();
    let ctx = b.frames.ctx.clone();
    let over = |ctx: &egui::Context| {
        egui::Area::new(egui::Id::unique("over the field"))
            .order(egui::Order::Foreground)
            .fixed_pos(at - egui::vec2(40.0, 40.0))
            .show(ctx, |ui| ui.allocate_response(egui::vec2(80.0, 80.0), egui::Sense::click()));
    };
    for events in [vec![], vec![], vec![Event::PointerMoved(at)], vec![Bench::button(at, true)], vec![]] {
        let Bench {
            frames, world, editor, p, ..
        } = &mut b;
        let proj = projector(glam::Vec3::Z);
        frames.run(events, |ui| {
            editor.show_poser(ui.ctx(), p, world, &proj);
            over(ui.ctx());
        });
    }
    assert!(!ctx.text_edit_focused());
    assert!((b.value("mHead").x - 12.5).abs() < 0.01, "{:?}", b.value("mHead"));
}

#[test]
fn a_field_left_without_a_number_changes_nothing() {
    for text in ["", "nan", "inf", "-"] {
        let mut b = Bench::new("mHead", 0, false);
        let start = b.session().pose.clone();
        b.type_in("5");
        b.key(Key::Backspace);
        for c in text.chars() {
            b.run(vec![Event::Text(c.into())]);
        }
        b.key(Key::Enter);
        b.idle();
        assert!(*b.session().pose == *start, "{text:?}");
        assert!(b.session().undo.is_empty(), "{text:?}");
    }
}

#[test]
fn a_field_left_without_typing_keeps_the_exact_value() {
    for (joint, transform, ..) in CASES {
        for tab in [false, true] {
            let mut b = Bench::new(joint, transform, false);
            let bone = b.bone(joint);
            let rig = b.world.avatar_lib.rig.clone();
            let frame = b.editor.editor_frame(&b.world).unwrap();
            let exact = [Vec3::splat(12.345_678), Vec3::splat(0.012_345_6), Vec3::splat(1.234_567_8)][transform];
            b.editor.apply_joint_value(&rig, &frame, bone, exact);
            render(&mut b.world, &b.editor);
            b.idle();
            let (pose, steps) = (b.session().pose.clone(), b.session().undo.len());
            let at = b.field();
            b.click(at, false);
            if tab {
                b.key(Key::Tab);
            } else {
                b.click(at + egui::vec2(0.0, 150.0), false);
            }
            b.idle();
            assert!(*b.session().pose == *pose, "{joint}, transform {transform}, tab {tab}");
            assert_eq!(b.session().undo.len(), steps, "{joint}, transform {transform}, tab {tab}");
        }
    }
}

#[test]
fn a_number_goes_to_the_joint_it_was_typed_for_when_another_is_clicked() {
    // the other joint's value equal to this one's, then not: egui drops the
    // text of a field whose value changed, and keeps it when it is the same
    for other in [0.0, 30.0] {
        for tap in [false, true] {
            let case = format!("the other at {other}, tap {tap}");
            let mut b = Bench::new("mHead", 0, false);
            let chest = b.bone("mChest");
            let rig = b.world.avatar_lib.rig.clone();
            if other != 0.0 {
                let turn = Quat::from_rotation_x(f32::to_radians(other));
                let session = b.editor.poser.sessions.get_mut(&b.world.agent_id).unwrap();
                let pose = Arc::make_mut(&mut session.pose);
                pose.rotations[chest] = pose.origin[chest] * turn;
                render(&mut b.world, &b.editor);
                b.idle();
            }
            let chest_before = b.session().pose.rotations[chest];
            b.type_in("12.5");
            let row = painted(&b.texts, aurora_i18n::text("poser-bone-chest")).rect.center();
            b.click(row, tap);
            b.idle();
            assert_eq!(b.editor.selected.map(|j| rig.canonical_names[j].as_str()), Some("mChest"), "{case}");
            assert_eq!(
                b.session().pose.rotations[chest],
                chest_before,
                "{case}: the joint clicked is left alone"
            );
            assert!((b.value("mHead").x - 12.5).abs() < 0.01, "{case}: {:?}", b.value("mHead"));
            assert_eq!(b.session().undo.len(), 1, "{case}");
        }
    }
}

#[test]
fn a_number_goes_to_the_transform_it_was_typed_in_when_another_is_clicked() {
    for tap in [false, true] {
        let mut b = Bench::new("mHead", 0, false);
        b.type_in("4");
        let tab = painted(&b.texts, aurora_i18n::text("poser-mode-position")).rect.center();
        b.click(tab, tap);
        b.idle();
        assert_eq!(b.editor.poser.transform, 1, "tap {tap}");
        assert_eq!(b.value("mHead"), Vec3::ZERO, "tap {tap}: not a position");
        b.editor.poser.transform = 0;
        assert!((b.value("mHead").x - 4.0).abs() < 0.01, "tap {tap}: {:?}", b.value("mHead"));
        assert_eq!(b.session().undo.len(), 1, "tap {tap}");
    }
}

fn pressed(key: Key) -> Event {
    Event::Key {
        key,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: Modifiers::NONE,
    }
}

#[test]
fn keys_that_come_with_the_click_beside_are_part_of_the_number() {
    // a slow frame brings the last keys and the click together
    let text = |t: &str| Event::Text(t.into());
    let cases = [
        ("1", vec![text("5")], 15.0),
        ("", vec![text("1"), text("5")], 15.0),
        ("12", vec![pressed(Key::Backspace), text("5")], 15.0),
        ("-", vec![text("5")], -5.0),
        ("1", vec![Event::Paste("2,5".into())], 12.5),
        ("1", vec![text("5"), pressed(Key::Enter)], 15.0),
    ];
    for (typed, keys, expected) in cases {
        for tap in [false, true] {
            for world in [false, true] {
                let case = format!("{typed:?} then {keys:?}, tap {tap}, world {world}");
                let mut b = Bench::new("mHead", 0, false);
                let start = b.session().pose.clone();
                let chest = b.bone("mChest");
                b.type_in(typed);
                let at = if world {
                    // app.rs takes the keyboard before the frame of a press in the world
                    let ctx = b.frames.ctx.clone();
                    ctx.memory_mut(|m| {
                        let field = m.focused().expect("the field");
                        m.surrender_focus(field);
                    });
                    egui::pos2(5.0, 890.0)
                } else {
                    painted(&b.texts, aurora_i18n::text("poser-bone-chest")).rect.center()
                };
                let mut events = keys.clone();
                events.extend([Event::PointerMoved(at), Bench::button(at, true)]);
                if tap {
                    events.push(Bench::button(at, false));
                }
                // no field has the keyboard any more
                events.push(text("9"));
                b.run(events);
                if !tap {
                    b.run(vec![Bench::button(at, false)]);
                }
                b.idle();
                assert_eq!(b.editor.selected, (!world).then_some(chest), "{case}: the click acts");
                assert!((b.value("mHead").x - expected).abs() < 0.01, "{case}: {:?}", b.value("mHead"));
                assert_eq!(b.session().pose.rotations[chest], start.rotations[chest], "{case}");
                assert_eq!(b.session().undo.len(), 1, "{case}: one undo step");
                assert!(*b.session().undo[0] == *start, "{case}");
            }
        }
    }
}

#[test]
fn a_key_that_comes_with_the_click_beside_goes_where_the_caret_is() {
    let mut b = Bench::new("mHead", 0, false);
    b.type_in("12");
    b.key(Key::Enter);
    b.idle();
    // the caret put at the end of the number shown, nothing typed yet
    b.type_in("");
    b.key(Key::End);
    let chest = painted(&b.texts, aurora_i18n::text("poser-bone-chest")).rect.center();
    b.run(vec![
        Event::Text(".5".into()),
        Event::PointerMoved(chest),
        Bench::button(chest, true),
        Bench::button(chest, false),
    ]);
    b.idle();
    assert!((b.value("mHead").x - 12.5).abs() < 0.01, "{:?}", b.value("mHead"));
    // what is left is no number: nothing changes
    let mut b = Bench::new("mHead", 0, false);
    b.type_in("5");
    let chest = painted(&b.texts, aurora_i18n::text("poser-bone-chest")).rect.center();
    b.run(vec![
        pressed(Key::Backspace),
        Event::PointerMoved(chest),
        Bench::button(chest, true),
    ]);
    b.run(vec![Bench::button(chest, false)]);
    b.idle();
    assert!(b.session().undo.is_empty());
}

#[test]
fn a_key_after_enter_or_tab_is_not_part_of_the_number_when_the_click_comes_with_it() {
    // Enter or Tab left the field: what was typed next was not for it
    let text = |t: &str| Event::Text(t.into());
    for leave in [Key::Enter, Key::Tab] {
        for (before, expected) in [(None, 1.0), (Some(text("2")), 12.0)] {
            for next in [text("5"), pressed(Key::Backspace)] {
                let case = format!("\"1\", {before:?}, {leave:?}, {next:?}");
                let mut b = Bench::new("mHead", 0, false);
                b.type_in("1");
                let at = painted(&b.texts, aurora_i18n::text("poser-bone-chest")).rect.center();
                let mut events: Vec<_> = before.clone().into_iter().collect();
                events.extend([
                    pressed(leave),
                    next,
                    Event::PointerMoved(at),
                    Bench::button(at, true),
                    Bench::button(at, false),
                ]);
                b.run(events);
                b.idle();
                let value = b.value("mHead");
                assert!((value - Vec3::new(expected, 0.0, 0.0)).length() < 0.01, "{case}: {value:?}");
                assert_eq!(b.session().undo.len(), 1, "{case}: one undo step");
                assert_eq!(b.editor.selected, Some(b.bone("mChest")), "{case}: the click acts");
            }
        }
    }
}

#[test]
fn keys_read_for_the_number_are_not_typed_again_where_the_click_goes() {
    // the lines of a conversation take the keyboard on the press, and what
    // is typed in that frame goes to its draft
    let mut b = Bench::new("mHead", 0, false);
    b.type_in("1");
    let at = painted(&b.texts, aurora_i18n::text("poser-bone-chest")).rect.center();
    b.run(vec![
        Event::Text("2".into()),
        pressed(Key::Backspace),
        Event::Text("5".into()),
        Event::PointerMoved(at),
        Bench::button(at, true),
        Event::Text("9".into()),
    ]);
    let left: Vec<_> = b.frames.ctx.input(|i| {
        let typed = |e: &&Event| matches!(e, Event::Text(_) | Event::Key { .. });
        i.events.iter().filter(typed).cloned().collect()
    });
    assert_eq!(left, [Event::Text("9".into())]);
    assert!((b.value("mHead").x - 15.0).abs() < 0.01, "{:?}", b.value("mHead"));
}

#[test]
fn keys_that_come_without_a_click_are_not_for_a_field_left_before() {
    // another field took the keyboard, and the key is typed there
    let mut b = Bench::new("mHead", 0, false);
    b.type_in("12");
    let ctx = b.frames.ctx.clone();
    ctx.memory_mut(|m| {
        let field = m.focused().expect("the field");
        m.surrender_focus(field);
    });
    b.run(vec![Event::Text("5".into())]);
    b.idle();
    assert!((b.value("mHead").x - 12.0).abs() < 0.01, "{:?}", b.value("mHead"));
    assert_eq!(b.session().undo.len(), 1);
}

#[test]
fn the_face_position_is_written_as_the_other_numbers_of_the_language() {
    let mut b = Bench::new("mFaceLipCornerLeft", 1, false);
    let comma = egui::style::NumberFormatter::new(|v, d| egui::emath::format_with_decimals_in_range(v, d).replace('.', ","));
    b.frames.ctx.all_styles_mut(|s| s.number_formatter = comma.clone());
    let rig = b.world.avatar_lib.rig.clone();
    let bone = b.bone("mFaceLipCornerLeft");
    for (x, text) in [(0.0, "0,0000"), (-0.0125, "-0,0125"), (-0.00002, "-0,0000")] {
        let frame = b.editor.editor_frame(&b.world).unwrap();
        b.editor.apply_joint_value(&rig, &frame, bone, Vec3::new(x, 0.0, 0.0));
        render(&mut b.world, &b.editor);
        b.idle();
        assert_eq!(b.field_text().source, text);
    }
}

#[test]
fn a_pose_loaded_while_a_number_is_typed_replaces_it() {
    let (jobs, _) = crate::scene::jobs::Jobs::new();
    let _inline = crate::scene::jobs::execute_inline_on_this_thread();
    let folder = crate::settings::account_dir(&Uuid::new_v4());
    std::fs::create_dir_all(&folder).unwrap();
    let path = folder.join("Loaded.aurora-pose.json");
    for (loaded, end) in [(30.0, Some(Key::Enter)), (30.0, None), (0.0, Some(Key::Enter))] {
        let case = format!("{loaded} loaded, then {end:?}");
        let mut b = Bench::new("mHead", 0, false);
        let rig = b.world.avatar_lib.rig.clone();
        let (head, me) = (b.bone("mHead"), b.world.agent_id);
        let mut saved = b.session().clone();
        let pose = Arc::make_mut(&mut saved.pose);
        pose.rotations[head] = pose.origin[head] * Quat::from_rotation_x(f32::to_radians(loaded));
        let document = document::Document::capture(&rig, &saved, "Loaded".into(), 4);
        std::fs::write(&path, serde_json::to_vec(&document).unwrap()).unwrap();
        b.type_in("12");
        let steps = b.session().undo.len();
        b.editor.poser.storage.ready = true;
        b.editor.poser.storage.job = Some(storage::Job::Load(Some(path.clone()), document::LoadMode::All, me));
        let ctx = b.frames.ctx.clone();
        for _ in 0..2 {
            b.editor.tick_pose_storage(&jobs, &ctx, &b.world);
        }
        render(&mut b.world, &b.editor);
        b.idle();
        assert_eq!(b.session().undo.len(), steps + 1, "{case}: the load");
        assert_eq!(
            controls::typed_number(&b.field_text().source),
            Some(f64::from(loaded)),
            "{case}: the box shows the pose loaded"
        );
        match end {
            Some(key) => b.key(key),
            None => {
                let chest = painted(&b.texts, aurora_i18n::text("poser-bone-chest")).rect.center();
                b.click(chest, true);
            }
        }
        b.idle();
        assert!((b.value("mHead").x - loaded).abs() < 0.01, "{case}: {:?}", b.value("mHead"));
        assert_eq!(b.session().undo.len(), steps + 1, "{case}: no edit after the load");
    }
    std::fs::remove_dir_all(folder).unwrap();
}

#[test]
fn a_number_is_given_up_when_a_person_not_drawn_yet_is_shown() {
    // show_poser returns before settle_typed while their body has no frame
    let mut b = Bench::new("mHead", 0, false);
    let (me, other) = (b.world.agent_id, Uuid::from_u128(77));
    let start = b.session().pose.clone();
    let theirs = b.session().clone();
    b.editor.poser.sessions.insert(other, theirs);
    b.type_in("12.5");
    let Bench {
        frames, world, editor, p, ..
    } = &mut b;
    editor.poser.subject = other;
    assert!(editor.editor_frame(world).is_none(), "no frame");
    let proj = projector(glam::Vec3::Z);
    for _ in 0..3 {
        frames.run(Vec::new(), |ui| editor.show_poser(ui.ctx(), p, world, &proj));
    }
    editor.poser.subject = me;
    b.idle();
    for id in [me, other] {
        assert!(*b.editor.poser.sessions[&id].pose == *start, "{id}");
        assert!(b.editor.poser.sessions[&id].undo.is_empty(), "{id}");
    }
}

#[test]
fn a_number_goes_to_the_joint_it_was_typed_for_when_the_world_is_clicked() {
    // app.rs takes the keyboard before the frame of a press in the world
    let mut b = Bench::new("mHead", 0, false);
    b.type_in("12.5");
    let ctx = b.frames.ctx.clone();
    ctx.memory_mut(|m| {
        if let Some(id) = m.focused() {
            m.surrender_focus(id);
        }
    });
    let beside = egui::pos2(5.0, 890.0);
    b.click(beside, true);
    b.idle();
    assert_eq!(b.editor.selected, None, "a click beside unselects");
    assert!((b.value("mHead").x - 12.5).abs() < 0.01, "{:?}", b.value("mHead"));
    assert_eq!(b.session().undo.len(), 1);
}

#[test]
fn a_number_stays_with_the_person_it_was_typed_for() {
    let mut b = Bench::new("mHead", 0, false);
    let (me, other) = (b.world.agent_id, Uuid::from_u128(77));
    let theirs = b.session().clone();
    b.editor.poser.sessions.insert(other, theirs);
    b.world.social.avatar_names.on_legacy(me, "Poser", "Tester");
    b.type_in("12.5");
    // the menu's button takes the press; a person is picked in it later
    let name = subjects::subject_name(&b.world, &b.editor.poser.subject_names, me);
    let menu = painted(&b.texts, &name).rect.center();
    b.click(menu, true);
    b.idle();
    assert!((b.value("mHead").x - 12.5).abs() < 0.01, "{:?}", b.value("mHead"));
    assert_eq!(b.session().undo.len(), 1);
    assert!(b.editor.poser.sessions[&other].undo.is_empty());
}

#[test]
fn a_number_is_given_up_when_another_person_is_shown_without_a_click() {
    // their pose stopped by them, or picked in the world's own menu
    let mut b = Bench::new("mHead", 0, false);
    let me = b.world.agent_id;
    let other = Uuid::from_u128(77);
    let theirs = b.session().clone();
    b.editor.poser.sessions.insert(other, theirs);
    b.type_in("12.5");
    let ctx = b.frames.ctx.clone();
    let rig = b.world.avatar_lib.rig.clone();
    b.editor.poser.subject = me;
    let mut frame = b.editor.editor_frame(&b.world).unwrap();
    b.editor.poser.subject = other;
    b.editor.settle_typed(&ctx, &rig, &mut frame);
    assert!(!ctx.text_edit_focused(), "the next key is not for the other person");
    for id in [me, other] {
        assert!(b.editor.poser.sessions[&id].undo.is_empty(), "{id}");
    }
}

#[test]
fn a_number_typed_before_the_window_closed_is_not_applied_when_it_opens_again() {
    let mut b = Bench::new("mHead", 0, false);
    let start = b.session().pose.clone();
    b.type_in("12.5");
    for _ in 0..3 {
        b.frames.run(Vec::new(), |_| {});
    }
    b.idle();
    assert!(*b.session().pose == *start);
}

#[test]
fn the_track_stays_live_and_its_drag_is_a_step_apart_from_the_number_typed() {
    for (joint, transform, text, expected) in [CASES[0], CASES[1], CASES[2]] {
        let case = format!("transform {transform}");
        let mut b = Bench::new(joint, transform, false);
        b.type_in(text);
        // the Y track, under the X one
        let y = b.axis("Y");
        let at = y.right_center() + egui::vec2(30.0, 0.0);
        b.run(vec![Event::PointerMoved(at)]);
        b.run(vec![Bench::button(at, true)]);
        b.run(Vec::new());
        let pressed = b.value(joint);
        assert!((pressed.x - expected).abs() < 0.01, "{case}: {pressed:?}");
        b.run(vec![Event::PointerMoved(at + egui::vec2(9.0, 0.0))]);
        let dragged = b.value(joint);
        assert!(
            dragged.y > pressed.y,
            "{case}: the pose follows the drag: {pressed:?} then {dragged:?}"
        );
        b.run(vec![Event::PointerMoved(at + egui::vec2(18.0, 0.0))]);
        assert!(b.value(joint).y > dragged.y, "{case}");
        b.run(vec![Bench::button(at + egui::vec2(18.0, 0.0), false)]);
        b.idle();
        assert_eq!(b.session().undo.len(), 2, "{case}: the number, then the drag");
    }
}

#[test]
fn dragging_a_number_stays_live_and_is_one_step() {
    for (joint, transform, ..) in CASES {
        let case = format!("{joint}, transform {transform}");
        let mut b = Bench::new(joint, transform, false);
        let at = b.field();
        b.run(vec![Event::PointerMoved(at)]);
        b.run(vec![Bench::button(at, true)]);
        let mut last = b.value(joint).x;
        for step in 1..4 {
            b.run(vec![Event::PointerMoved(at + egui::vec2(20.0 * step as f32, 0.0))]);
            let now = b.value(joint).x;
            assert!(now > last, "{case}: the pose follows the drag: {last} then {now}");
            last = now;
        }
        b.run(vec![Bench::button(at + egui::vec2(60.0, 0.0), false)]);
        b.idle();
        assert_eq!(b.session().undo.len(), 1, "{case}");
    }
}

#[test]
fn a_small_turn_is_no_longer_shown_once_it_is_reset_undone_or_replaced() {
    use controls::Operation;
    for typed in ["0.01", "0.1", "0.15", "12.5"] {
        for way in ["reset", "reset all", "undo", "another pose"] {
            let case = format!("{typed}, {way}");
            let mut b = Bench::new("mTorso", 0, false);
            let rest = b.session().pose.clone();
            b.type_in(typed);
            b.key(Key::Enter);
            b.idle();
            assert_eq!(
                b.value("mTorso").x,
                typed.parse::<f32>().unwrap(),
                "{case}: the number typed, to the digit"
            );
            let rig = b.world.avatar_lib.rig.clone();
            let frame = b.editor.editor_frame(&b.world).unwrap();
            match way {
                "reset" => b.editor.pose_operation(&rig, &frame, Operation::ResetJoint),
                "reset all" => b.editor.pose_operation(&rig, &frame, Operation::ResetAll),
                "undo" => b.editor.step_history(&rig, false),
                _ => b.editor.poser.sessions.get_mut(&b.world.agent_id).unwrap().pose = rest.clone(),
            }
            render(&mut b.world, &b.editor);
            b.idle();
            assert_eq!(b.session().pose.rotations, rest.rotations, "{case}: the joint is back");
            assert!(b.value("mTorso").abs().max_element() < 0.001, "{case}: {:?}", b.value("mTorso"));
        }
    }
}

#[test]
fn angles_past_a_quarter_turn_stay_as_they_were_typed() {
    // read back from the rotation, a Y of 120° is X and Z half a turn away
    // and Y at 60°
    let mut b = Bench::new("mTorso", 0, false);
    let rig = b.world.avatar_lib.rig.clone();
    let bone = b.bone("mTorso");
    for value in [Vec3::new(10.0, 120.0, -20.0), Vec3::new(-170.01, -100.0, 179.99)] {
        let frame = b.editor.editor_frame(&b.world).unwrap();
        b.editor.apply_joint_value(&rig, &frame, bone, value);
        render(&mut b.world, &b.editor);
        b.idle();
        assert_eq!(b.value("mTorso"), value);
    }
}

/// Every text painted, with the clip it is painted in.
fn clipped(shape: &egui::Shape, clip: egui::Rect, out: &mut Vec<(String, egui::Rect, egui::Rect)>) {
    match shape {
        egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| clipped(s, clip, out)),
        egui::Shape::Text(t) => out.push((t.galley.text().to_owned(), egui::Rect::from_min_size(t.pos, t.galley.size()), clip)),
        _ => {}
    }
}

#[test]
fn the_longest_number_and_its_unit_fit_in_both_windows() {
    let theme = crate::theme::Theme::default();
    let p = theme.palette();
    let longest = [Vec3::splat(-178.88), Vec3::splat(-4.8888), Vec3::splat(9.8888)];
    let shown = [("-178.88", "°"), ("-4.8888", "m"), ("9.8888", "×")];
    for (window, size) in [
        // (the narrowest; at the least height the largest text scrolls to Z)
        ("poser", egui::vec2(720.0, 560.0)),
        ("poser", egui::vec2(880.0, 760.0)),
        ("poser-compact", compact::COMPACT_SIZE),
    ] {
        for (zoom, font) in [(1.0, 1.0), (1.25, 1.0), (1.5, 1.0), (1.0, 1.25), (1.0, 1.5)] {
            for transform in 0..3 {
                let case = format!("{window} {size:?}, zoom {zoom}, text {font}, transform {transform}");
                let (world, mut editor) = selected_fixture();
                editor.poser.compact = window != "poser";
                editor.poser.joint_open = true;
                editor.poser.transform = transform;
                let ctx = egui::Context::default();
                theme.apply(&ctx, font);
                crate::ui::fonts::apply(&ctx, crate::ui::fonts::DEFAULT);
                ctx.set_zoom_factor(zoom);
                widgets::place_floater(&ctx, window, egui::pos2(20.0, 20.0), size);
                let mut shapes = Vec::new();
                let frame = editor.editor_frame(&world).unwrap();
                let rig = world.avatar_lib.rig.clone();
                let head = rig.names["mHead"];
                editor.poser.move_joint_only = true;
                // the size itself is limited in the pose: what the fields
                // show is what counts here
                editor.apply_joint_value(&rig, &frame, head, longest[transform]);
                for tick in 0..20 {
                    let mut output = ctx.run_ui(
                        egui::RawInput {
                            screen_rect: Some(egui::Rect::from_min_size(Pos2::ZERO, egui::vec2(1600.0, 1200.0))),
                            time: Some(tick as f64 / 60.0),
                            ..Default::default()
                        },
                        |ui| editor.poser_ui(ui.ctx(), &p, &world, &frame),
                    );
                    output.textures_delta.clear();
                    shapes = output.shapes;
                }
                let mut texts = Vec::new();
                for s in &shapes {
                    clipped(&s.shape, s.clip_rect, &mut texts);
                }
                let (number, unit) = shown[transform];
                let fields: Vec<_> = texts.iter().filter(|(text, ..)| text == number).collect();
                assert_eq!(fields.len(), 3, "{case}: {:?}", texts.iter().map(|(t, ..)| t).collect::<Vec<_>>());
                for (text, rect, clip) in fields {
                    // the unit is a text of its own, right after the number
                    let after = |r: &egui::Rect| (r.center().y - rect.center().y).abs() < 6.0 && r.left() >= rect.right() - 1.0;
                    let (.., unit, _) = texts
                        .iter()
                        .find(|(t, r, _)| t.trim() == unit && after(r))
                        .unwrap_or_else(|| panic!("{case}: no unit"));
                    let rect = rect.union(*unit);
                    // the button around the number too, not its text alone
                    let button = rect.expand2(ctx.global_style().spacing.button_padding);
                    assert!(
                        button.left() >= clip.left() && button.right() <= clip.right() + 0.5,
                        "{case}: {text} at {button:?} in {clip:?}"
                    );
                }
            }
        }
    }
}

/// The frame a typed number is applied in goes on with the joints switched
/// off where the animation has them, not at their stored place.
#[test]
fn a_number_applied_below_a_switched_off_joint_keeps_the_animations_place() {
    for (transform, text) in [(0, "12.5"), (1, "-0.0125"), (2, "1.25")] {
        let mut b = Bench::new("mHead", transform, false);
        let (neck, head) = (b.bone("mNeck"), b.bone("mHead"));
        b.editor.toggle_pose_joint(neck);
        b.idle();
        b.type_in(text);
        let rig = b.world.avatar_lib.rig.clone();
        let mut frame = b.editor.editor_frame(&b.world).unwrap();
        // the animation turns the neck
        let pose = b.session().pose.clone();
        assert!(!pose.enabled[neck] && pose.enabled[head]);
        let mut shown = pose.resolved(&rig, frame.model);
        shown.rotations[neck] = (shown.rotations[neck] * Quat::from_rotation_z(0.6)).normalize();
        let joints = rig.world_with(&shown.rotations, Vec3::ZERO, &shown.positions, &pose.scales);
        frame.joints = joints.into_iter().map(|joint| frame.model * joint).collect();
        let before = frame.joints.clone();

        let ctx = b.frames.ctx.clone();
        let typed = ctx.data(|d| d.get_temp::<Typed>(typed_id(0))).expect("typed");
        ctx.memory_mut(|m| m.surrender_focus(typed.field));
        ctx.data_mut(|d| {
            d.insert_temp(
                typed_id(0),
                Typed {
                    left: true,
                    apply: true,
                    ..typed
                },
            )
        });
        b.editor.settle_typed(&ctx, &rig, &mut frame);
        assert!(b.session().pose != pose, "transform {transform}: applied");
        assert!(
            frame.joints[neck].abs_diff_eq(before[neck], 1e-4),
            "transform {transform}: the neck stays"
        );
        assert!(
            !frame.joints[head].abs_diff_eq(before[head], 1e-4),
            "transform {transform}: the head follows"
        );
    }
}

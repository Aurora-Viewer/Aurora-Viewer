use super::*;
use crate::shape_editor::{catalog::PARAMS, studio as core, tests::fixture};

fn draw(
    ctx: &egui::Context,
    world: &mut World,
    state: &mut State,
    events: Vec<egui::Event>,
    _modifiers: egui::Modifiers,
) -> (Vec<Action>, egui::FullOutput) {
    let input = egui::RawInput {
        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1600.0, 900.0))),
        events,
        ..Default::default()
    };
    let mut actions = Vec::new();
    let joints = HashMap::new();
    let projector = crate::ui::hud::Projector {
        view_proj: glam::Mat4::IDENTITY,
        width: 1600.0,
        height: 900.0,
        ppp: 1.0,
    };
    let mut output = ctx.run_ui(input, |ui| {
        let frame = Frame {
            projector: &projector,
            joints: &joints,
            eye: Vec3::new(3.0, 0.0, 1.5),
            focus: Vec3::new(0.0, 0.0, 1.5),
            suspended: false,
            unix_now: 1_800_000_000,
        };
        actions = show(ui.ctx(), &crate::theme::Theme::default().palette(), world, state, &frame).0;
    });
    // headless: no renderer takes the font and icon uploads
    output.textures_delta.clear();
    (actions, output)
}

fn studio() -> (World, State) {
    let (mut world, mut state) = fixture();
    state.studio.active = true;
    state.studio.fade = 1.0;
    state.studio.begin(&world.avatar_lib.shape_params, state.draft.as_ref(), 0.0);
    state.changed(&mut world);
    (world, state)
}

fn texts(output: &egui::FullOutput) -> Vec<String> {
    output
        .shapes
        .iter()
        .filter_map(|s| match &s.shape {
            egui::Shape::Text(t) => Some(t.galley.text().to_owned()),
            _ => None,
        })
        .collect()
}

fn key(key: egui::Key, pressed: bool, modifiers: egui::Modifiers) -> egui::Event {
    egui::Event::Key {
        key,
        physical_key: None,
        pressed,
        repeat: false,
        modifiers,
    }
}

#[test]
fn the_studio_shows_twelve_categories_and_leaves_the_draft_alone() {
    let (mut world, mut state) = studio();
    let ctx = egui::Context::default();
    let original = state.draft.as_ref().expect("draft").edited.params.clone();
    let mut output = None;
    for _ in 0..4 {
        output = Some(draw(&ctx, &mut world, &mut state, Vec::new(), Default::default()).1);
    }
    let shown = texts(&output.expect("frame"));
    for cat in core::Cat::ALL {
        assert!(shown.iter().any(|t| t == cat.label()), "{}", cat.label());
    }
    assert!(shown.iter().any(|t| t == aurora_i18n::tr!("shape-studio-saved")));
    assert!(shown.iter().any(|t| t == aurora_i18n::tr!("shape-studio-live")));
    // Body's four sliders (Height, Body Thickness, Body Fat, Hover)
    for id in [33, 34, 637, 11001] {
        let label = PARAMS.iter().find(|p| p.id == id).expect("param").labels().0;
        assert!(shown.iter().any(|t| t == label), "{label}");
    }
    assert_eq!(state.draft.as_ref().expect("draft").edited.params, original);
}

#[test]
fn undo_redo_and_hold_to_compare_from_the_keyboard() {
    let (mut world, mut state) = studio();
    let ctx = egui::Context::default();
    draw(&ctx, &mut world, &mut state, Vec::new(), Default::default());
    let height = PARAMS.iter().find(|p| p.id == 33).expect("height");
    let (d, h) = state.studio_parts().expect("draft");
    core::set(d, height, 90);
    h.commit(d);
    state.changed(&mut world);
    let edited = world.visual_params(&world.agent_id).expect("preview").to_vec();
    // B held: the saved shape shows, the edit stays
    draw(
        &ctx,
        &mut world,
        &mut state,
        vec![key(egui::Key::B, true, Default::default())],
        Default::default(),
    );
    assert!(state.studio.history.comparing());
    assert_ne!(world.visual_params(&world.agent_id).expect("preview").to_vec(), edited);
    assert_eq!(core::value(state.draft.as_ref().expect("draft"), height), 90);
    draw(
        &ctx,
        &mut world,
        &mut state,
        vec![key(egui::Key::B, false, Default::default())],
        Default::default(),
    );
    assert!(!state.studio.history.comparing());
    assert_eq!(world.visual_params(&world.agent_id).expect("preview").to_vec(), edited);
    // Ctrl+Z, Ctrl+Y
    let ctrl = egui::Modifiers::COMMAND;
    draw(&ctx, &mut world, &mut state, vec![key(egui::Key::Z, true, ctrl)], ctrl);
    let d = state.draft.as_ref().expect("draft");
    assert_eq!(core::value(d, height), core::saved(d, height));
    draw(&ctx, &mut world, &mut state, vec![key(egui::Key::Y, true, ctrl)], ctrl);
    assert_eq!(core::value(state.draft.as_ref().expect("draft"), height), 90);
    // the header counts the change
    let (_, output) = draw(&ctx, &mut world, &mut state, Vec::new(), Default::default());
    let changes = aurora_i18n::tr!("shape-studio-changes", count = 1_i64);
    assert!(texts(&output).contains(&changes));
}

fn pointer(pos: Pos2, pressed: Option<bool>) -> Vec<egui::Event> {
    let mut events = vec![egui::Event::PointerMoved(pos)];
    if let Some(pressed) = pressed {
        events.push(egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        });
    }
    events
}

/// Each drag of a slider is one undo step, undone and redone one at a
/// time, through the window itself (the pointer on the slider, Ctrl+Z).
#[test]
fn each_drag_is_one_undo_step_in_the_window() {
    let (mut world, mut state) = studio();
    let ctx = egui::Context::default();
    for _ in 0..3 {
        draw(&ctx, &mut world, &mut state, Vec::new(), Default::default());
    }
    let track = ctx
        .read_response(Id::unique("shape_studio_track").with(33))
        .expect("the Height slider")
        .rect;
    let at = |v: f32| Pos2::new(track.left() + 7.0 + (track.width() - 14.0) * v / 100.0, track.center().y);
    let height = PARAMS.iter().find(|p| p.id == 33).expect("height");
    let saved = core::saved(state.draft.as_ref().expect("draft"), height);
    let drag = |world: &mut World, state: &mut State, from: f32, to: f32| {
        draw(&ctx, world, state, pointer(at(from), Some(true)), Default::default());
        for k in 1..=4 {
            let v = from + (to - from) * k as f32 / 4.0;
            draw(&ctx, world, state, pointer(at(v), None), Default::default());
        }
        draw(&ctx, world, state, pointer(at(to), Some(false)), Default::default());
        draw(&ctx, world, state, Vec::new(), Default::default());
    };
    drag(&mut world, &mut state, 20.0, 60.0);
    let value = |state: &State| core::value(state.draft.as_ref().expect("draft"), height);
    assert_eq!(value(&state), 60);
    drag(&mut world, &mut state, 60.0, 85.0);
    assert_eq!(value(&state), 85);
    let ctrl = egui::Modifiers::COMMAND;
    let keys = |world: &mut World, state: &mut State, key: egui::Key| {
        draw(&ctx, world, state, vec![self::key(key, true, ctrl)], ctrl);
        draw(&ctx, world, state, Vec::new(), Default::default());
    };
    keys(&mut world, &mut state, egui::Key::Z);
    assert_eq!(value(&state), 60, "the second drag only");
    keys(&mut world, &mut state, egui::Key::Z);
    assert_eq!(value(&state), saved, "then the first");
    keys(&mut world, &mut state, egui::Key::Z);
    assert_eq!(value(&state), saved, "nothing more to undo");
    keys(&mut world, &mut state, egui::Key::Y);
    assert_eq!(value(&state), 60);
    keys(&mut world, &mut state, egui::Key::Y);
    assert_eq!(value(&state), 85);
}

#[test]
fn a_no_modify_shape_cannot_be_edited_from_the_keyboard() {
    let (mut world, mut state) = studio();
    let id = crate::shape_editor::worn_shape(&world).expect("shape");
    world.inventory.items.get_mut(&id).expect("item").owner_mask = 0x8000;
    let height = PARAMS.iter().find(|p| p.id == 33).expect("height");
    let (d, h) = state.studio_parts().expect("draft");
    core::set(d, height, 90);
    h.commit(d);
    let ctx = egui::Context::default();
    let ctrl = egui::Modifiers::COMMAND;
    draw(&ctx, &mut world, &mut state, vec![key(egui::Key::Z, true, ctrl)], ctrl);
    assert_eq!(
        core::value(state.draft.as_ref().expect("draft"), height),
        90,
        "no undo without Modify"
    );
    assert!(state.save(&world, None).is_none(), "the same save rule as the Legacy style");
}

#[test]
fn escape_on_unsaved_changes_asks_first_as_in_the_legacy_style() {
    let (mut world, mut state) = studio();
    let ctx = egui::Context::default();
    let height = PARAMS.iter().find(|p| p.id == 33).expect("height");
    core::set(state.draft.as_mut().expect("draft"), height, 90);
    draw(
        &ctx,
        &mut world,
        &mut state,
        vec![key(egui::Key::Escape, true, Default::default())],
        Default::default(),
    );
    assert!(state.close_confirmation && state.open);
    let (mut world, mut state) = studio();
    draw(
        &ctx,
        &mut world,
        &mut state,
        vec![key(egui::Key::Escape, true, Default::default())],
        Default::default(),
    );
    assert!(!state.open, "a saved shape closes at once");
}

#[test]
fn the_studio_icons_are_embedded() {
    for icon in [
        "arrow-left",
        "man-filled",
        "x",
        "photo-filled",
        "file-import",
        "file-export",
        "restore",
        "arrow-back-up",
        "arrow-forward-up",
        "contrast-filled",
        "device-floppy-filled",
        "copy-filled",
        "refresh",
        "mood-smile-filled",
        "user-filled",
        "rotate-360",
    ] {
        assert!(crate::ui::icons::embedded(icon), "{icon}");
    }
}

/// Undo and redo go through the shape's and Advanced Deformation's steps
/// in the order they were made, whichever tab is shown; a new step drops
/// the other history's redo.
#[test]
fn undo_and_redo_span_the_shape_and_advanced_deformation() {
    let (_world, mut st) = fixture();
    st.studio.history.reset(st.draft.as_ref());
    st.deform.open(uuid::Uuid::from_u128(5), || None);
    let height = PARAMS.iter().find(|p| p.id == 33).expect("height");
    let shape_edit = |st: &mut State, value: i32| {
        let (d, h) = st.studio_parts().expect("draft");
        core::set(d, height, value);
        assert!(h.commit(d));
    };
    let deform_edit = |st: &mut State, value: f32| {
        let before = st.deform.values.clone();
        st.deform.values.set("leg_length", 0, value, true);
        st.deform.begin_edit(&before);
        st.deform.end_edit();
    };
    let height_now = |st: &State| core::value(st.draft.as_ref().expect("draft"), height);
    let start = height_now(&st);
    shape_edit(&mut st, 80);
    deform_edit(&mut st, 20.0);
    shape_edit(&mut st, 10);
    assert!(undo_any(&mut st) && height_now(&st) == 80, "the newest: the shape");
    assert!(undo_any(&mut st) && st.deform.values.is_neutral(), "then Advanced");
    assert!(undo_any(&mut st) && height_now(&st) == start, "then the shape again");
    assert!(!undo_any(&mut st));
    assert!(redo_any(&mut st) && height_now(&st) == 80);
    assert!(redo_any(&mut st) && st.deform.values.value("leg_length", 0) == 20.0);
    assert!(redo_any(&mut st) && height_now(&st) == 10);
    assert!(!redo_any(&mut st));
    // undo the shape, then edit Advanced: the shape's redo is gone
    assert!(undo_any(&mut st));
    deform_edit(&mut st, 40.0);
    assert!(!redo_any(&mut st), "an edit since drops the other history's redo");
    assert!(undo_any(&mut st) && st.deform.values.value("leg_length", 0) == 20.0);
}

/// Revert and a draft loaded change the shape and Advanced Deformation
/// together: one undo takes both back to what was there before, one redo
/// brings both again (the author's grid test of 2026-12-04).
#[test]
fn revert_and_a_draft_are_one_step_of_the_shape_and_advanced() {
    let (_world, mut st) = fixture();
    st.studio.history.reset(st.draft.as_ref());
    st.deform.open(uuid::Uuid::from_u128(5), || None);
    st.deform.store.unlocked = true;
    let height = PARAMS.iter().find(|p| p.id == 33).expect("height");
    let height_now = |st: &State| core::value(st.draft.as_ref().expect("draft"), height);
    let start = height_now(&st);
    {
        let (d, h) = st.studio_parts().expect("draft");
        core::set(d, height, start + 30);
        assert!(h.commit(d));
    }
    let before = st.deform.values.clone();
    st.deform.values.set("leg_length", 0, 25.0, true);
    st.deform.begin_edit(&before);
    st.deform.end_edit();
    let opened = st.deform.enabled;
    st.deform.enabled = !opened;
    // Revert: both back to the save, both undone at once
    assert!(revert_all(&mut st));
    assert!(height_now(&st) == start && st.deform.values.is_neutral() && st.deform.enabled == opened);
    assert!(undo_any(&mut st));
    assert_eq!(height_now(&st), start + 30, "the shape came back");
    assert_eq!(st.deform.values.value("leg_length", 0), 25.0, "and Advanced with it");
    assert!(st.deform.enabled != opened, "with its On / Off");
    assert!(redo_any(&mut st));
    assert!(height_now(&st) == start && st.deform.values.is_neutral());
    assert!(undo_any(&mut st));
    // a draft: saved now, then the shape and Advanced changed again
    let part = st.deform.draft_part();
    st.studio.drafts.save(st.draft.as_ref().expect("draft"), part, 1);
    {
        let (d, h) = st.studio_parts().expect("draft");
        core::set(d, height, start - 20);
        assert!(h.commit(d));
    }
    let before = st.deform.values.clone();
    st.deform.values.set("leg_length", 0, -40.0, true);
    st.deform.begin_edit(&before);
    st.deform.enabled = true;
    // the draft loaded: both its parts, one undo back to just before
    assert!(load_draft(&mut st, 0, 0.0));
    assert_eq!(height_now(&st), start + 30);
    assert!(st.deform.values.value("leg_length", 0) == 25.0 && st.deform.enabled != opened);
    assert!(undo_any(&mut st));
    assert_eq!(height_now(&st), start - 20, "the shape before the draft");
    assert_eq!(st.deform.values.value("leg_length", 0), -40.0, "and Advanced before it");
    assert!(st.deform.enabled);
}

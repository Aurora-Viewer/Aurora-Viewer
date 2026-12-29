//! The compact window's eye and the gear menu's hover choice, through real
//! frames of the whole poser.

use super::super::tests::{projector, render, selected_fixture};
use super::super::*;
use super::{COMPACT_SIZE, COMPACT_WINDOW};
use crate::ui::widgets::elide_tests::{Frames, Text, painted};
use egui::{Event, Pos2, Rect};

/// The width of the view the avatar is drawn in (`projector`); the window
/// is placed on its right.
const VIEW: f32 = 800.0;

struct Bench {
    frames: Frames,
    world: World,
    editor: Editor,
    p: Palette,
}

impl Bench {
    /// The head selected and posed in the compact window.
    fn new() -> Self {
        let (mut world, mut editor) = selected_fixture();
        editor.poser.compact = true;
        editor.poser.group = visibility::Group::of("mHead") as usize;
        render(&mut world, &editor);
        let mut frames = Frames::new();
        frames.screen_size.x = 1600.0;
        widgets::place_floater(&frames.ctx, COMPACT_WINDOW, egui::pos2(1000.0, 90.0), COMPACT_SIZE);
        // the icon-only buttons are found by their names
        frames.ctx.enable_accesskit();
        let theme = crate::theme::Theme::default();
        theme.apply(&frames.ctx, 1.0);
        crate::ui::fonts::apply(&frames.ctx, crate::ui::fonts::DEFAULT);
        let mut bench = Self {
            frames,
            world,
            editor,
            p: theme.palette(),
        };
        bench.idle();
        bench
    }
    fn idle(&mut self) {
        for _ in 0..20 {
            self.shapes(Vec::new());
        }
    }
    fn shapes(&mut self, events: Vec<Event>) -> Vec<egui::Shape> {
        let Self { frames, world, editor, p } = self;
        let proj = projector(Vec3::Z);
        let shapes = frames.shapes(events, |ui| editor.show_poser(ui.ctx(), p, world, &proj));
        render(&mut self.world, &self.editor);
        shapes
    }
    /// What is drawn over the avatar: bones, dots, handles.
    fn armature(&mut self) -> usize {
        self.shapes(Vec::new())
            .iter()
            .map(egui::Shape::visual_bounding_rect)
            .filter(|r| r.is_finite() && r.center().x < VIEW)
            .count()
    }
    /// The button named `key`, if the window shows one.
    fn button(&mut self, key: &'static str) -> Option<Rect> {
        let Self { frames, world, editor, p } = self;
        let proj = projector(Vec3::Z);
        let (_, platform) = frames.run_with_output(Vec::new(), |ui| editor.show_poser(ui.ctx(), p, world, &proj));
        let name = aurora_i18n::text(key);
        platform.accesskit_update?.nodes.iter().find_map(|(_, node)| {
            let b = node
                .bounds()
                .filter(|_| node.role() == egui::accesskit::Role::Button && node.label() == Some(name))?;
            Some(Rect::from_min_max(
                egui::pos2(b.x0 as f32, b.y0 as f32),
                egui::pos2(b.x1 as f32, b.y1 as f32),
            ))
        })
    }
    fn click(&mut self, at: Pos2) {
        let Self { frames, world, editor, p } = self;
        let proj = projector(Vec3::Z);
        frames.click(at, |ui| editor.show_poser(ui.ctx(), p, world, &proj));
        self.idle();
    }
    fn press(&mut self, key: &'static str) {
        let button = self.button(key).unwrap_or_else(|| panic!("no button named {key}"));
        self.click(button.center());
    }
    /// Click the title bar's gear.
    fn press_gear(&mut self) {
        let id = egui::Id::unique(("floater_action", "poser-compact", "settings-filled"));
        let gear = self.frames.ctx.data(|d| d.get_temp::<Rect>(id)).expect("the title's gear");
        self.click(gear.center());
    }
    fn texts(&mut self) -> Vec<Text> {
        let Self { frames, world, editor, p } = self;
        let proj = projector(Vec3::Z);
        frames.run(Vec::new(), |ui| editor.show_poser(ui.ctx(), p, world, &proj))
    }
    fn reads(&mut self, key: &'static str) -> bool {
        self.texts().iter().any(|t| t.source == aurora_i18n::text(key))
    }
    /// Click the row (a menu's, a switch's) that reads `key`.
    fn press_row(&mut self, key: &'static str) {
        let row = painted(&self.texts(), aurora_i18n::text(key)).rect.center();
        self.click(row);
    }
    /// Whether a press on the selected joint would be the poser's.
    fn owns_the_joint(&mut self) -> bool {
        let frame = self.editor.editor_frame(&self.world).unwrap();
        let joint = frame.joints[self.editor.selected.unwrap()].w_axis.truncate();
        let at = projector(Vec3::Z).project(joint).unwrap().0;
        for _ in 0..3 {
            self.shapes(vec![Event::PointerMoved(at)]);
        }
        self.editor.poser_owns_pointer()
    }
}

#[test]
fn one_click_on_the_eye_hides_the_armature_and_the_next_brings_it_back() {
    let mut bench = Bench::new();
    let head = bench.editor.selected;
    assert!(head.is_some());
    let shown = bench.armature();
    assert!(shown > 0, "bones, dots and handles over the avatar");
    assert!(bench.owns_the_joint(), "its handles take the press");

    bench.press("poser-markers-hide");
    assert_eq!(bench.armature(), 0, "nothing is left over the avatar");
    assert!(!bench.owns_the_joint(), "a press there is the photo's focus");

    bench.press("poser-markers");
    assert_eq!(bench.armature(), shown);
    assert_eq!(bench.editor.selected, head, "the same joint is selected");
    assert!(bench.owns_the_joint());
}

#[test]
fn an_armature_hidden_from_the_full_window_comes_back_in_one_click() {
    let mut bench = Bench::new();
    bench.editor.poser.markers = false;
    bench.idle();
    bench.press("poser-markers");
    assert!(bench.editor.poser.markers && !bench.editor.poser.markers_hover);
}

#[test]
fn hiding_the_armature_keeps_the_hover_choice() {
    let mut bench = Bench::new();
    bench.editor.poser.markers_hover = true;
    bench.idle();
    bench.press("poser-markers-hide");
    assert!(!bench.editor.poser.markers, "one click hides, on hover too");
    bench.press("poser-markers");
    assert!(bench.editor.poser.markers && bench.editor.poser.markers_hover);
}

#[test]
fn the_pose_is_still_edited_and_undone_while_the_armature_is_hidden() {
    let mut bench = Bench::new();
    bench.press("poser-markers-hide");
    let rig = bench.world.avatar_lib.rig.clone();
    let head = bench.editor.selected.unwrap();
    let frame = bench.editor.editor_frame(&bench.world).unwrap();
    bench.editor.apply_joint_value(&rig, &frame, head, Vec3::new(0.0, 0.0, 20.0));
    bench.idle();
    assert!(bench.editor.poser_edited(head));
    bench.press("poser-undo");
    assert!(!bench.editor.poser_edited(head));
    assert_eq!(bench.armature(), 0, "and it stays hidden");
}

#[test]
fn the_gear_menu_holds_the_hover_choice() {
    let mut bench = Bench::new();
    bench.press_gear();
    bench.press_row("poser-markers-hover");
    assert!(bench.editor.poser.markers_hover);
    bench.press_row("poser-markers-hover");
    assert!(!bench.editor.poser.markers_hover);
    // hidden, there is nothing to show on hover: the row is greyed
    bench.editor.poser.markers = false;
    bench.idle();
    bench.press_row("poser-markers-hover");
    assert!(!bench.editor.poser.markers_hover);
}

#[test]
fn the_ctrl_click_choices_wait_while_the_armature_is_hidden() {
    let mut bench = Bench::new();
    bench.press("poser-markers-hide");
    for key in ["poser-tip-parts", "poser-tip-switch"] {
        bench.press(key);
    }
    assert!(bench.editor.poser.part_hints && bench.editor.poser.avatar_hints);
    bench.press("poser-markers");
    bench.press("poser-tip-parts");
    assert!(!bench.editor.poser.part_hints, "shown, they answer again");
}

/// AURORA_DEMO_POSER=compact-hidden: every viewer of the PC reads the same
/// saved settings, so a demo never changes them.
#[test]
fn the_hidden_demo_leaves_the_saved_choice_alone() {
    let mut bench = Bench::new();
    bench.editor.poser_demo(&bench.world, 420, "poser-compact-hidden");
    bench.idle();
    assert_eq!(bench.armature(), 0);
    assert!(bench.editor.poser.config.markers, "the setting stays as saved");
    bench.press("poser-markers");
    assert!(bench.armature() > 0, "the eye brings it back");
    assert!(bench.editor.poser.config.markers);
}

#[test]
fn without_a_joint_the_window_never_asks_to_click_a_hidden_one() {
    let mut bench = Bench::new();
    // as a click beside the avatar leaves it
    bench.editor.selected = None;
    bench.editor.poser.unselected = true;
    bench.idle();
    assert!(bench.reads("poser-pick-joint"));
    bench.press("poser-markers-hide");
    assert!(!bench.reads("poser-pick-joint"), "there is no joint to click");
    assert!(bench.reads("poser-pick-joint-hidden"));
    bench.press("poser-markers");
    assert!(bench.reads("poser-pick-joint"));
}

#[test]
fn the_full_windows_switch_shows_what_the_eye_shows() {
    let mut bench = Bench::new();
    bench.editor.poser_demo(&bench.world, 420, "poser-compact-hidden");
    bench.editor.poser.window_override = Some(false);
    bench.editor.poser.settings_open = true;
    bench.frames.screen_size.x = 2000.0;
    widgets::place_floater(&bench.frames.ctx, "poser", egui::pos2(1000.0, 60.0), egui::vec2(880.0, 760.0));
    bench.idle();
    assert_eq!(bench.armature(), 0);
    bench.press_row("poser-markers");
    assert!(bench.armature() > 0, "the switch turns on what was hidden");
    assert!(bench.editor.poser.config.markers);
}

//! Q / E, A / D and W / S turn the selected joint while the pointer is over
//! the Poser's window: 1° a press, 10° with Shift, 0.1° with Ctrl, held
//! keys repeating; Quit keeps its chord (Ctrl+Q), and so do Undo and Redo
//! (Ctrl+Z, Ctrl+Y: `history_key` reads them first). The six keys are the
//! user's (Preferences › Shortcuts › Photo, `keybinds::is_poser`). Aurora's
//! own, after Anamnesis's QuaternionEditor hotkeys
//! (Anamnesis/Services/Settings.cs, `QuaternionEditor_Rotate*`).
//!
//!   key   axis      key   axis      key   axis
//!   A     X +       Q     Y +       S     Z +
//!   D     X -       E     Y -       W     Z -
//!
//! Elsewhere the keys walk the avatar and fly the camera as before: the
//! app asks `poser_takes_key` before it moves anything.
use super::*;
use crate::keybinds::{Action, Binding, Input, KeyBindings, Mods};
use winit::keyboard::KeyCode;

/// Degrees a press turns the joint (Anamnesis's steps).
const STEP: f32 = 1.0;
const STEP_FAST: f32 = 10.0;
const STEP_SLOW: f32 = 0.1;

/// The axis (X, Y, Z) and the direction each action turns, a pair per axis
/// in the order the hint names them (Y, X, Z).
const TURNS: [(Action, usize, f32); 6] = [
    (Action::PoserTurnYPlus, 1, 1.0),
    (Action::PoserTurnYMinus, 1, -1.0),
    (Action::PoserTurnXPlus, 0, 1.0),
    (Action::PoserTurnXMinus, 0, -1.0),
    (Action::PoserTurnZMinus, 2, -1.0),
    (Action::PoserTurnZPlus, 2, 1.0),
];

/// A press's step: none with Alt or with Ctrl and Shift together, which
/// stay the shortcuts' they are.
fn step_of(ctrl: bool, shift: bool, alt: bool) -> Option<f32> {
    match (ctrl, shift, alt) {
        (false, false, false) => Some(STEP),
        (false, true, false) => Some(STEP_FAST),
        (true, false, false) => Some(STEP_SLOW),
        _ => None,
    }
}

/// The turn keys as the user set them, with Quit's chords, which they
/// leave alone.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct TurnKeys {
    turns: Vec<(Action, Binding)>,
    quit: Vec<Binding>,
}

impl TurnKeys {
    pub(crate) fn of(kb: &KeyBindings) -> TurnKeys {
        let bound = |a: Action| kb.get(a).into_iter().flatten().map(move |b| (a, b));

        TurnKeys {
            turns: TURNS.iter().flat_map(|(a, ..)| bound(*a)).collect(),
            quit: kb.get(Action::Quit).into_iter().flatten().collect(),
        }
    }

    /// The axis and direction of a key the interface read.
    fn turn_of(&self, key: egui::Key, physical: Option<egui::Key>) -> Option<(usize, f32)> {
        // Shift and Ctrl choose the step: the key alone names the turn
        let (action, _) = self
            .turns
            .iter()
            .find(|(_, b)| b.matches_egui(key, physical, egui::Modifiers::NONE))?;

        TURNS.iter().find(|(a, ..)| a == action).map(|(_, axis, sign)| (*axis, *sign))
    }

    /// Whether the key `input`, as the app reads it, is a turn key: by the
    /// interface's name for it, as `turn_of` matches (the keypad's 1 is the
    /// digit row's there).
    fn turns(&self, input: &Input) -> bool {
        let named = |input: &Input| match input {
            Input::Key(name) => egui::Key::from_name(name),
            Input::Mouse(_) => None,
        };
        let Some(key) = named(input) else {
            return false;
        };

        self.turns.iter().any(|(_, b)| named(&b.input) == Some(key))
    }

    fn quits(&self, input: &Input, mods: Mods) -> bool {
        self.quit
            .iter()
            .any(|b| &b.input == input && b.ctrl == mods.ctrl && b.shift == mods.shift && b.alt == mods.alt)
    }

    /// The keys for the window's hint: "Q/E, A/D, W/S", an unbound one "–".
    pub(super) fn label(&self) -> String {
        let key = |action: Action| {
            self.turns
                .iter()
                .find(|(a, _)| *a == action)
                .map_or_else(|| "–".to_owned(), |(_, b)| b.label())
        };

        TURNS
            .chunks(2)
            .map(|pair| format!("{}/{}", key(pair[0].0), key(pair[1].0)))
            .collect::<Vec<_>>()
            .join(", ")
    }
}

fn id() -> egui::Id {
    egui::Id::unique("poser_turn_keys")
}

/// The user's turn keys, for this frame's Poser.
pub(crate) fn publish(ctx: &egui::Context, kb: &KeyBindings) {
    let keys = TurnKeys::of(kb);

    ctx.data_mut(|d| {
        if d.get_temp::<TurnKeys>(id()).as_ref() != Some(&keys) {
            d.insert_temp(id(), keys);
        }
    });
}

/// The keys published, else the defaults.
pub(super) fn get(ctx: &egui::Context) -> TurnKeys {
    ctx.data(|d| d.get_temp::<TurnKeys>(id()))
        .unwrap_or_else(|| TurnKeys::of(&KeyBindings::default()))
}

/// The side after the Mirror shortcut and the side to come back to: Mirror
/// takes the place of Left or Right, and gives it back.
fn mirror_switched(side: Side, kept: Side) -> (Side, Side) {
    match side {
        Side::Mirror if kept == Side::Mirror => (Side::Left, Side::Left),
        Side::Mirror => (kept, kept),
        side => (Side::Mirror, side),
    }
}

/// Whether a press goes into the undo step of the turn before it: a repeat
/// of the key that made that turn. A key held before the pointer came over
/// the window repeats too, and its first turn is a step of its own.
fn joins(turned: Option<egui::Key>, key: egui::Key, repeat: bool) -> bool {
    repeat && turned == Some(key)
}

impl Editor {
    /// A frame begins: the keys are the app's until the window, drawn with
    /// the pointer over it, holds them again (`turn_keys`). Closed, or the
    /// interface hidden, they walk.
    pub fn release_turn_keys(&mut self) {
        self.poser.turn_keys = false;
    }

    /// The Mirror shortcut (`Action::PoserMirror`), while the Poser is open:
    /// the Side selector goes to Mirror, or back to the side it had.
    pub fn poser_mirror_shortcut(&mut self) {
        self.poser.mirror_asked = self.open && self.poser.active;
    }

    /// The markers shortcut (`Action::PoserMarkers`), while the Poser is
    /// open: the window's eye button.
    pub fn poser_markers_shortcut(&mut self) {
        if self.open && self.poser.active {
            self.poser.markers = !self.poser.markers;
        }
    }

    /// Applies a Mirror shortcut asked since the last frame.
    pub(super) fn mirror_shortcut(&mut self, rig: &Rig, frame: &Frame) {
        if !std::mem::take(&mut self.poser.mirror_asked) {
            return;
        }

        let (side, kept) = mirror_switched(self.poser.side, self.poser.side_kept);
        self.poser.side_kept = kept;
        self.set_pose_side(side, rig, frame);
    }

    /// Whether the app leaves the key `code` to the Poser: one of its turn
    /// keys, while it holds them (`turn_keys`, last frame).
    pub fn poser_takes_key(&self, kb: &KeyBindings, code: KeyCode, mods: Mods) -> bool {
        if !self.poser.active || !self.poser.turn_keys {
            return false;
        }

        let (keys, input) = (TurnKeys::of(kb), Input::key(code));
        keys.turns(&input) && !keys.quits(&input, mods) && step_of(mods.ctrl, mods.shift, mods.alt).is_some()
    }

    /// This frame's turn keys: held while the pointer is over the window,
    /// a joint selected and posing on, no text field nor menu in the way.
    pub(super) fn turn_keys(&mut self, ctx: &egui::Context, rig: &Rig, frame: &Frame) {
        let window = egui::Id::unique(window_id(self.compact_mode()));
        let over = ctx
            .pointer_hover_pos()
            .and_then(|pos| ctx.layer_id_at(pos))
            .is_some_and(|layer| layer.id == window);
        let posing = self.poser.sessions.get(&self.poser.subject).is_some_and(|s| s.enabled);
        self.poser.turn_keys = over
            && posing
            && self.selected.is_some()
            && !self.poser.close_asked
            && !ctx.egui_wants_keyboard_input()
            && !egui::Popup::is_any_open(ctx)
            && ctx.memory(|m| m.top_modal_layer()).is_none();
        if !self.poser.turn_keys {
            self.poser.turned = None;
            return;
        }

        // a key let go ends its undo step
        if self.poser.turned.is_some_and(|key| !ctx.input(|i| i.key_down(key))) {
            self.poser.turned = None;
        }

        let keys = get(ctx);
        let presses: Vec<_> = ctx.input(|i| {
            i.events
                .iter()
                .filter_map(|e| match *e {
                    egui::Event::Key {
                        key,
                        physical_key,
                        pressed: true,
                        repeat,
                        modifiers: m,
                        ..
                    } => {
                        let (axis, sign) = keys.turn_of(key, physical_key)?;
                        // Quit keeps its chord, wherever the pointer is
                        if keys.quit.iter().any(|b| b.matches_egui(key, physical_key, m)) {
                            return None;
                        }
                        let step = step_of(m.command || m.ctrl, m.shift, m.alt)?;
                        Some((key, m, repeat, axis, sign * step))
                    }
                    _ => None,
                })
                .collect()
        });
        for (key, modifiers, repeat, axis, degrees) in presses {
            ctx.input_mut(|i| i.consume_key(modifiers, key));
            let joined = joins(self.poser.turned, key, repeat);
            self.poser.turned = Some(key);
            self.turn_joint(rig, frame, axis, degrees, joined);
        }
    }

    /// Turns the selected joint `degrees` about `axis`, as its X / Y / Z
    /// sliders do (the joints selected with it and Mirror follow). A held
    /// key's repeats make one undo step with its press.
    pub(super) fn turn_joint(&mut self, rig: &Rig, frame: &Frame, axis: usize, degrees: f32, repeat: bool) {
        let Some(bone) = self.selected else {
            return;
        };
        if repeat {
            self.poser.drag_checkpoint = true;
        }

        // the sliders' rotation, whichever transform the window shows
        let transform = std::mem::replace(&mut self.poser.transform, 0);
        if let Some(mut value) = self.joint_value(rig, frame, bone) {
            value[axis] += degrees;
            self.apply_joint_value(rig, frame, bone, value);
        }
        self.poser.transform = transform;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use KeyCode as K;

    /// A key with no modifier.
    fn alone(code: KeyCode) -> Binding {
        Binding {
            input: Input::key(code),
            ctrl: false,
            shift: false,
            alt: false,
        }
    }

    /// The hint for these pairs of keys, as this PC's layout names them.
    fn named<const N: usize>(pairs: [[KeyCode; 2]; N]) -> String {
        pairs
            .iter()
            .map(|[a, b]| format!("{}/{}", alone(*a).label(), alone(*b).label()))
            .collect::<Vec<_>>()
            .join(", ")
    }

    /// The defaults at their US QWERTY places, whatever this PC's layout.
    fn us_keys() -> KeyBindings {
        let mut kb = KeyBindings::default();
        for (action, code) in [
            (Action::PoserTurnXPlus, KeyCode::KeyA),
            (Action::PoserTurnXMinus, KeyCode::KeyD),
            (Action::PoserTurnYPlus, KeyCode::KeyQ),
            (Action::PoserTurnYMinus, KeyCode::KeyE),
            (Action::PoserTurnZPlus, KeyCode::KeyS),
            (Action::PoserTurnZMinus, KeyCode::KeyW),
        ] {
            kb.set(action, 0, Some(alone(code)));
        }
        kb.set(
            Action::Quit,
            0,
            Some(Binding {
                input: Input::key(KeyCode::KeyQ),
                ctrl: true,
                shift: false,
                alt: false,
            }),
        );
        kb
    }

    #[test]
    fn each_key_turns_one_axis_both_ways() {
        let keys = TurnKeys::of(&us_keys());
        let pressed = [egui::Key::A, egui::Key::D, egui::Key::Q, egui::Key::E, egui::Key::S, egui::Key::W];
        let turns: Vec<_> = pressed.iter().filter_map(|k| keys.turn_of(*k, Some(*k))).collect();
        assert_eq!(turns, vec![(0, 1.0), (0, -1.0), (1, 1.0), (1, -1.0), (2, 1.0), (2, -1.0)]);
        assert_eq!(keys.turn_of(egui::Key::Z, Some(egui::Key::Z)), None);
        assert_eq!(keys.label(), named([[K::KeyQ, K::KeyE], [K::KeyA, K::KeyD], [K::KeyW, K::KeyS]]));
    }

    #[test]
    fn a_rebound_key_turns_and_the_old_one_walks_again() {
        let mut kb = us_keys();
        kb.set(Action::PoserTurnXPlus, 0, Some(alone(KeyCode::KeyJ)));
        kb.set(Action::PoserTurnXMinus, 0, None);
        let keys = TurnKeys::of(&kb);

        assert_eq!(keys.turn_of(egui::Key::J, Some(egui::Key::J)), Some((0, 1.0)));
        assert_eq!(keys.turn_of(egui::Key::A, Some(egui::Key::A)), None);
        assert_eq!(keys.turn_of(egui::Key::D, Some(egui::Key::D)), None, "unbound");
        let j = alone(K::KeyJ).label();
        let rest = named([[K::KeyQ, K::KeyE], [K::KeyW, K::KeyS]]);
        let (y, z) = rest.split_once(", ").expect("two pairs");
        assert_eq!(keys.label(), format!("{y}, {j}/–, {z}"));

        let editor = Editor {
            poser: State {
                active: true,
                turn_keys: true,
                ..Default::default()
            },
            ..Default::default()
        };
        assert!(editor.poser_takes_key(&kb, KeyCode::KeyJ, Mods::default()));
        assert!(!editor.poser_takes_key(&kb, KeyCode::KeyA, Mods::default()), "A walks again");
    }

    #[test]
    fn the_mirror_shortcut_goes_to_mirror_and_back_to_the_side_it_had() {
        // from Right: Mirror, then Right again
        let (side, kept) = mirror_switched(Side::Right, Side::Left);
        assert_eq!((side, kept), (Side::Mirror, Side::Right));
        assert_eq!(mirror_switched(side, kept).0, Side::Right);

        // Mirror chosen in the selector, nothing kept: Left
        assert_eq!(mirror_switched(Side::Mirror, Side::Mirror).0, Side::Left);
    }

    #[test]
    fn the_toggles_act_only_while_the_poser_is_open() {
        let mut editor = Editor::default();
        let shown = editor.poser.markers;
        editor.poser_markers_shortcut();
        editor.poser_mirror_shortcut();
        assert_eq!(editor.poser.markers, shown);
        assert!(!editor.poser.mirror_asked);

        // posing goes on, the window closed ("stop when closed" off)
        editor.poser.active = true;
        editor.poser_markers_shortcut();
        editor.poser_mirror_shortcut();
        assert_eq!(editor.poser.markers, shown);
        assert!(!editor.poser.mirror_asked);

        editor.open = true;
        editor.poser_markers_shortcut();
        editor.poser_mirror_shortcut();
        assert_eq!(editor.poser.markers, !shown);
        assert!(editor.poser.mirror_asked);
    }

    #[test]
    fn the_keys_walk_again_once_the_window_is_not_drawn() {
        let kb = us_keys();
        let mut editor = Editor {
            poser: State {
                active: true,
                turn_keys: true,
                ..Default::default()
            },
            ..Default::default()
        };
        assert!(editor.poser_takes_key(&kb, KeyCode::KeyW, Mods::default()));

        // a frame begins: the window closed or the interface hidden, nothing
        // holds the keys again
        editor.release_turn_keys();
        assert!(!editor.poser_takes_key(&kb, KeyCode::KeyW, Mods::default()));
    }

    #[test]
    fn a_repeat_joins_only_the_press_this_hold_turned() {
        use egui::Key::{A, D};

        assert!(joins(Some(A), A, true));
        assert!(!joins(Some(A), A, false), "a new press");
        assert!(!joins(None, A, true), "held before the pointer came: its first turn");
        assert!(!joins(Some(D), A, true));
    }

    #[test]
    fn the_keypad_digit_is_the_digit_rows_key() {
        let mut kb = us_keys();
        kb.set(Action::PoserTurnYPlus, 0, Some(alone(KeyCode::Digit1)));
        let editor = Editor {
            poser: State {
                active: true,
                turn_keys: true,
                ..Default::default()
            },
            ..Default::default()
        };

        // the interface reads both as "1": the app leaves both to the Poser
        assert!(editor.poser_takes_key(&kb, KeyCode::Digit1, Mods::default()));
        assert!(editor.poser_takes_key(&kb, KeyCode::Numpad1, Mods::default()));
    }

    #[test]
    fn shift_is_fast_ctrl_is_slow_and_other_chords_stay_shortcuts() {
        assert_eq!(step_of(false, false, false), Some(STEP));
        assert_eq!(step_of(false, true, false), Some(STEP_FAST));
        assert_eq!(step_of(true, false, false), Some(STEP_SLOW));
        assert_eq!(step_of(true, true, false), None);
        assert_eq!(step_of(false, false, true), None);
        assert_eq!(step_of(false, true, true), None, "Alt+Shift: the photo mode's chords");
    }

    #[test]
    fn the_app_keeps_the_keys_unless_the_poser_holds_them_and_ctrl_q_quits() {
        let kb = us_keys();
        let mut editor = Editor {
            poser: State {
                active: true,
                ..Default::default()
            },
            ..Default::default()
        };
        let (plain, ctrl) = (
            Mods::default(),
            Mods {
                ctrl: true,
                ..Default::default()
            },
        );
        assert!(!editor.poser_takes_key(&kb, KeyCode::KeyW, plain), "the pointer elsewhere: W walks");

        editor.poser.turn_keys = true;
        assert!(editor.poser_takes_key(&kb, KeyCode::KeyW, plain));
        assert!(editor.poser_takes_key(&kb, KeyCode::KeyE, ctrl));
        assert!(!editor.poser_takes_key(&kb, KeyCode::KeyQ, ctrl), "Ctrl+Q stays Quit");
        assert!(!editor.poser_takes_key(&kb, KeyCode::KeyF, plain));
    }
}

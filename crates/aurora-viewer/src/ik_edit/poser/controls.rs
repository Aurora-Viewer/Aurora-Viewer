// Original copyright notices of the code this file ports or follows, from the
// Firestorm sources (indra/):
//   [Firestorm] llmath/m3math.cpp, llui/llbutton.cpp, llui/lllineeditor.cpp,
//   llui/llscrolllistctrl.cpp, llui/llslider.cpp, llui/llspinctrl.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//   [Firestorm] newview/fsfloaterposer.cpp, newview/fsfloaterposer.h,
//   newview/fsjointpose.cpp, newview/fsjointpose.h,
//   newview/fsposeranimator.cpp, newview/fsposeranimator.h
//     Copyright (c) 2024 Angeldark Raymaker @ Second Life
//     originally LGPL 2.1 only
//   [Firestorm] newview/skins/default/xui/en/floater_fs_poser.xml,
//   newview/app_settings/poses/hand_presets/*.xml (Flat, Okay, Pointing,
//   Relaxed, Tight_Grip)
//     Copyright (C) Linden Research, Inc. and The Phoenix Firestorm Project, Inc.
//     originally the sources' LICENSE (LGPL 2.1)
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Pose operations and hand presets from app_settings/poses/hand_presets/*.xml.
use super::*;
use std::collections::HashMap;

/// A number typed in a Poser field. The field's own parser takes only a dot,
/// so that "3,85" kept the 3 and lost the rest (#3115): a comma is read as the
/// decimal separator too, whatever the language, then the language's own
/// separator and the dot as in the other fields (`aurora_i18n::parse_number`).
pub(super) fn typed_number(text: &str) -> Option<f64> {
    let text: String = text
        .chars()
        // spaces anywhere, as in the default parser
        .filter(|c| !c.is_whitespace())
        // the special minus (U+2212) as a hyphen, and a comma as a dot
        .map(|c| match c {
            '\u{2212}' => '-',
            ',' => '.',
            c => c,
        })
        .collect();
    aurora_i18n::parse_number(&text)
}

/// The X / Y / Z field (`Editor::axis_sliders`) that has the keyboard, and the
/// number typed in it, kept beside the pose until it is applied once
/// (`Editor::settle_typed`): applied at each key, typing 0.05 took the joint
/// through every number on the way.
#[derive(Clone)]
struct Typed {
    /// The person, joint, transform and way to count it was typed for.
    of: (Uuid, Option<usize>, usize, bool),
    field: egui::Id,
    /// What the field reads.
    text: String,
    /// The joint's own value, and the number typed: the field is given that
    /// one, or egui takes the text for an old one and drops it.
    from: f32,
    to: f64,
    /// `to` is to be applied: not when the text is no number, nor when nothing
    /// was typed (a field only passed through does not round the value).
    apply: bool,
    /// The field was left with Enter or Tab: a later Escape is not for it.
    left: bool,
}
impl Typed {
    /// The keys before the event at `press`, which the field had no frame to
    /// read: a slow frame brings the last digit and the click beside together.
    /// They are taken from the frame, or what the click gives the keyboard to
    /// (the lines of a conversation) has them too.
    fn read(&mut self, ctx: &egui::Context, press: usize) {
        use egui::{Event, Key, TextBuffer as _, text::CCursorRange};
        let caret = egui::text_edit::TextEditState::load(ctx, self.field).and_then(|s| s.cursor.char_range());
        let Some(mut at) = caret else { return };
        let keys: Vec<_> = ctx.input_mut(|i| {
            // Enter or Tab leaves the field: what comes after is not for it
            let end = i.events[..press]
                .iter()
                .position(|e| {
                    matches!(
                        e,
                        Event::Key {
                            key: Key::Enter | Key::Tab,
                            pressed: true,
                            ..
                        }
                    )
                })
                .unwrap_or(press);
            i.events
                .extract_if(..end, |event| match event {
                    Event::Text(_) | Event::Paste(_) => true,
                    Event::Key {
                        key, pressed, modifiers, ..
                    } => *key == Key::Backspace && *pressed && !modifiers.any(),
                    _ => false,
                })
                .collect()
        });
        if keys.is_empty() {
            return;
        }
        for key in keys {
            at = CCursorRange::one(match key {
                Event::Text(text) | Event::Paste(text) => {
                    let mut caret = self.text.delete_selected(&at);
                    self.text.insert_text_at(&mut caret, &text, usize::MAX);
                    caret
                }
                _ if at.is_empty() => self.text.delete_previous_char(at.primary),
                _ => self.text.delete_selected(&at),
            });
        }
        let number = field_number(&self.text);
        let range = axis_range(self.of.2);
        self.to = number.map_or(self.to, |n| n.clamp(*range.start(), *range.end()));
        self.apply = number.is_some();
    }
}
fn typed_id(axis: usize) -> egui::Id {
    egui::Id::unique("poser-typed-number").with(axis)
}
/// A pose loaded for the person shown replaces a number half typed: applied
/// later, it would undo a part of the load. The field gives the keyboard
/// back, so that the next key does not go into the number loaded.
pub(super) fn forget_typed(ctx: &egui::Context) {
    for axis in 0..3 {
        if let Some(typed) = ctx.data(|d| d.get_temp::<Typed>(typed_id(axis))) {
            ctx.data_mut(|d| d.remove::<Typed>(typed_id(axis)));
            ctx.memory_mut(|m| m.surrender_focus(typed.field));
        }
    }
}
/// `typed_number`, but for "nan" and "inf", which read as numbers.
fn field_number(text: &str) -> Option<f64> {
    typed_number(text).filter(|n| n.is_finite())
}
/// The ends of the X / Y / Z sliders of a transform.
fn axis_range(transform: usize) -> std::ops::RangeInclusive<f64> {
    match transform {
        0 => -180.0..=180.0,
        1 => -5.0..=5.0,
        _ => 0.001..=10.0,
    }
}

/// The width of the X / Y / Z number boxes: the longest number the sliders
/// give with its unit, or a longer one of `value` (a drag in the world and a
/// loaded pose go past the sliders' ends).
fn number_box_width(ui: &egui::Ui, value: Vec3, longest: f32, decimals: usize, unit: &str) -> f32 {
    let font = ui.style().drag_value_text_style.resolve(ui.style());
    let width = |text: String| ui.painter().layout_no_wrap(text, font.clone(), egui::Color32::PLACEHOLDER).size().x;
    // the digits of a proportional font are not all as wide
    let digit = ('0'..='9')
        .max_by(|a, b| width(a.to_string()).total_cmp(&width(b.to_string())))
        .unwrap_or('0');
    let text = value
        .to_array()
        .into_iter()
        .chain([longest])
        .map(|v| format!("{v:.decimals$}{unit}").replace(|c: char| c.is_ascii_digit(), &digit.to_string()))
        .map(width)
        .fold(0.0, f32::max);
    (text + 2.0 * ui.spacing().button_padding.x).ceil().max(72.0)
}

fn reflected(q: Quat) -> Quat {
    Quat::from_xyzw(-q.x, q.y, -q.z, q.w)
}
#[derive(Clone, Copy, Debug)]
pub(super) enum Operation {
    Mirror,
    Flip,
    LeftToRight,
    RightToLeft,
    ResetJoint,
    ResetAll,
    TPose,
    WorldLock,
}
impl Editor {
    /// One undo step for the chosen joint and, in Mirror mode, its counterpart.
    pub(super) fn toggle_pose_joint(&mut self, bone: usize) {
        let on = !self.joint_shown_posed(bone);
        self.set_pose_joints(&[bone], on);
    }
    /// The joint pane's switch: the selected joint and those selected with
    /// it all take its new state (Firestorm's
    /// FSFloaterPoser::onClickToggleSelectedBoneEnabled loops over
    /// getUiSelectedPoserJoints, indra/newview/fsfloaterposer.cpp; it flips
    /// each joint on its own, here they follow the one switch shown).
    pub(super) fn toggle_selected_pose_joints(&mut self) {
        let Some(bone) = self.selected else { return };
        let on = !self.joint_shown_posed(bone);
        let joints: Vec<usize> = std::iter::once(bone).chain(self.followers()).collect();
        self.set_pose_joints(&joints, on);
    }
    /// Switch `joints` (and in Mirror their counterparts) on or off, in one
    /// undo step; a gizmo drag under way ends.
    fn set_pose_joints(&mut self, joints: &[usize], on: bool) {
        let mirror = self.poser.side == Side::Mirror;
        let counterparts: Vec<usize> = joints
            .iter()
            .filter(|_| mirror)
            .filter_map(|b| self.mirrors.counterpart(*b))
            .collect();
        if let Some(session) = self.poser.sessions.get_mut(&self.poser.subject) {
            session.set_joints_enabled(joints.iter().copied().chain(counterparts), on);
            self.refresh = true;
            self.gizmo.cancel();
            self.poser.scale_gizmo.cancel();
            self.poser.drag_checkpoint = false;
        }
    }
    pub(super) fn pose_operation(&mut self, rig: &Rig, frame: &Frame, operation: Operation) {
        self.mirrors.initialize(rig);
        // the joint actions go to every selected joint that is posed, as
        // Firestorm's loop over FSFloaterPoser::getUiSelectedPoserJoints
        // (`if (!currentlyPosingJoint) continue;`)
        let chosen: Vec<usize> = self
            .selected
            .into_iter()
            .chain(self.followers())
            .filter(|b| self.joint_posed(*b))
            .collect();
        let reset = self.reset_joints();
        let release = self.poser.export_on_screen();
        let mut held: Vec<usize> = Vec::new();
        let Some(session) = self.poser.sessions.get_mut(&self.poser.subject) else {
            return;
        };
        if !session.enabled {
            return;
        }
        let before = session.pose.clone();
        session.checkpoint();
        let pose = Arc::make_mut(&mut session.pose);
        let copy = |pose: &mut SubjectPose, from: usize, to: usize| {
            pose.rotations[to] = data::mirrored(rig, before.rotations[from], from, to);
            pose.origin[to] = data::mirrored(rig, before.origin[from], from, to);
            pose.hold_rotation[to] = before.hold_rotation[from];
            pose.positions[to] = session.base.positions[to] + rig_controls::reflect(before.positions[from] - session.base.positions[from]);
            pose.scales[to] = session.base.scales[to] * (before.scales[from] / session.base.scales[from]);
            pose.locks.remove(&to);
        };
        match operation {
            // an opposite switched off keeps its animation, as in Flip below
            Operation::Mirror => {
                for &b in &chosen {
                    if let Some(other) = self.mirrors.counterpart(b)
                        && !chosen.contains(&other)
                        && before.enabled[other]
                    {
                        copy(pose, b, other);
                    }
                }
            }
            // a joint left out of the pose, or whose opposite is, keeps
            // its animation: FSPoserAnimator::flipEntirePose and
            // symmetrizeLeftToRightOrRightToLeft skip it (isPosingAvatarJoint,
            // indra/newview/fsposeranimator.cpp)
            Operation::Flip | Operation::LeftToRight | Operation::RightToLeft => {
                for b in 0..rig.len() {
                    if !before.enabled[b] {
                        continue;
                    }
                    if let Some(other) = self.mirrors.counterpart(b) {
                        if !before.enabled[other] {
                            continue;
                        }
                        let name = &rig.canonical_names[b];
                        let left = name.ends_with("Left") || name.starts_with("L_") || name.starts_with("LEFT_");
                        if matches!(operation, Operation::Flip)
                            || matches!(operation, Operation::LeftToRight) && left
                            || matches!(operation, Operation::RightToLeft) && !left
                        {
                            copy(pose, b, other);
                        }
                    } else if matches!(operation, Operation::Flip) {
                        pose.rotations[b] = reflected(before.rotations[b]);
                        pose.origin[b] = reflected(before.origin[b]);
                        pose.positions[b] =
                            session.base.positions[b] + rig_controls::reflect(before.positions[b] - session.base.positions[b]);
                        pose.locks.remove(&b);
                    }
                }
            }
            // in Mirror the counterpart is reset too, as the Legacy Viewer's
            // mirror style does (FSPoserAnimator::resetJoint,
            // indra/newview/fsposeranimator.cpp)
            Operation::ResetJoint => {
                for &b in &reset {
                    pose.rotations[b] = session.base.rotations[b];
                    pose.origin[b] = session.base.origin[b];
                    pose.hold_rotation[b] = session.base.hold_rotation[b];
                    pose.positions[b] = session.base.positions[b];
                    pose.scales[b] = session.base.scales[b];
                    pose.locks.remove(&b);
                }
            }
            Operation::ResetAll => {
                *pose = (*session.base).clone();
                pose.leave_switched_off(&before);
            }
            Operation::TPose => {
                // which joints are posed stays as it was
                // (FSPoserAnimator::setAllAvatarStartingRotationsToZero)
                *pose = (*session.base).clone();
                pose.rotations.clone_from(&rig.local_rot);
                // from here on the whole pose is the user's: it exports in
                // full (FSPoserAnimator::setAllAvatarStartingRotationsToZero)
                pose.origin.clone_from(&rig.local_rot);
                pose.hold_rotation.fill(true);
                pose.locks.clear();
                pose.leave_switched_off(&before);
            }
            Operation::WorldLock => {
                // one state for all: the selected joint's decides
                let lock = self.selected.is_some_and(|b| !pose.locks.contains_key(&b));
                // read before any is set
                let targets: Vec<_> = chosen.iter().map(|&b| (b, pose.pin_target(rig, frame, b))).collect();
                for (b, target) in targets {
                    if lock {
                        pose.locks.insert(b, target);
                    } else {
                        pose.locks.remove(&b);
                    }
                }
                // while the pose shows what an export writes, a lock holds
                // only a chain that exports in full (`release_changed`):
                // say why the others did not take, and which joints of
                // their chains still follow the animation
                if lock && release {
                    pose.release_changed(rig);
                    for &b in chosen.iter().filter(|b| !pose.locks.contains_key(b)) {
                        for joint in pose.lock_holders(rig, b) {
                            if !held.contains(&joint) {
                                held.push(joint);
                            }
                        }
                    }
                }
            }
        }
        // a counterpart that now exports in full no longer holds the pose
        // the locks of its chain were read on
        pose.forget_locks_since(rig, &before);
        if !held.is_empty() {
            // a joint switched off cannot be turned: those come first, alone
            let off: Vec<usize> = held.iter().copied().filter(|&b| !pose.enabled[b]).collect();
            let switched_off = !off.is_empty();
            let held = if switched_off { off } else { held };
            let joints: Vec<String> = held.iter().map(|&b| bones::sided_label(&rig.canonical_names[b])).collect();
            let joints = joints.join(", ");
            self.poser.storage.message = Some(if switched_off {
                aurora_i18n::tr!("poser-lock-needs-switched-on", joints = joints.as_str()).to_string()
            } else {
                aurora_i18n::tr!("poser-lock-needs-export", joints = joints.as_str()).to_string()
            });
        }
        self.refresh = true;
    }
    /// The joints Reset joint resets: the selected one and those selected
    /// with it (the Legacy Viewer's loop over
    /// FSFloaterPoser::getUiSelectedPoserJoints), and in Mirror their
    /// counterparts too (FSPoserAnimator::resetJoint,
    /// indra/newview/fsposeranimator.cpp). `mirrors` must be initialised.
    /// A joint switched off is left as it is (Firestorm's onResetJoint skips
    /// a joint it is not posing).
    pub(super) fn reset_joints(&self) -> Vec<usize> {
        let chosen: Vec<usize> = self
            .selected
            .into_iter()
            .chain(self.followers())
            .filter(|b| self.joint_posed(*b))
            .collect();
        let mirrored: Vec<usize> = if self.poser.side == Side::Mirror {
            chosen
                .iter()
                .filter_map(|&b| self.mirrors.counterpart(b))
                .filter(|o| !chosen.contains(o) && self.joint_posed(*o))
                .collect()
        } else {
            Vec::new()
        };
        chosen.into_iter().chain(mirrored).collect()
    }
    /// A hand preset on one hand (`Some(true)`: the left), or both in one
    /// undo step.
    pub(super) fn hand_preset(&mut self, rig: &Rig, left: Option<bool>) {
        static PRESETS: std::sync::OnceLock<HashMap<String, HashMap<String, [f32; 3]>>> = std::sync::OnceLock::new();
        let presets = PRESETS.get_or_init(|| serde_json::from_str(include_str!("presets.json")).unwrap_or_default());
        let name = ["Relaxed", "Tight_Grip", "Flat", "Pointing", "Okay"][self.poser.preset.min(4)];
        let Some(preset) = presets.get(name) else { return };
        let Some(session) = self.poser.sessions.get_mut(&self.poser.subject) else {
            return;
        };
        session.checkpoint();
        let pose = Arc::make_mut(&mut session.pose);
        let mut released = vec![false; rig.len()];
        for (name, xyz) in preset {
            let applies = match left {
                Some(true) => name.ends_with("Left"),
                Some(false) => name.ends_with("Right"),
                None => name.ends_with("Left") || name.ends_with("Right"),
            };
            // (a finger switched off keeps the pose it has: `leave_switched_off`)
            if applies
                && let Some(&bone) = rig.names.get(name)
                && pose.enabled[bone]
            {
                // X, then Y, then Z, like LLMatrix3(roll, pitch, yaw)
                // (indra/llmath/m3math.cpp, setRot) in
                // FSPoserAnimator::translateRotationToQuaternion: the curled
                // presets (Fist, Point) were up to 105° off in Z-Y-X (#3602)
                pose.rotations[bone] = Quat::from_euler(EulerRot::XYZ, xyz[0], xyz[1], xyz[2]);
                released[bone] = !pose.exports_in_full(rig, bone);
                pose.origin[bone] = rig.local_rot[bone];
                pose.locks.remove(&bone);
            }
        }
        pose.forget_locks(rig, &released);
        self.refresh = true;
    }
    /// The selected joint: its name and Bento code, its own actions (world
    /// pin, mirror, reset), the transform, the trackball and the X / Y / Z
    /// values, then the actions of the whole pose.
    /// The X / Y / Z sliders of the selected joint for the transform
    /// (`joint_value`'s units), as in the full window and the compact
    /// window's joint row; a right click puts an axis back. True when one
    /// changed: `apply_joint_value` then sets it. A number typed changes
    /// nothing here: `settle_typed` applies it.
    pub(super) fn axis_sliders(&self, ui: &mut egui::Ui, p: &Palette, value: &mut Vec3, bone_name: &str) -> bool {
        let mut edited = false;
        let decimals = if self.poser.transform == 0 { 2 } else { 4 };
        // below the last decimal shown: 0, never -0
        let zero = if self.poser.transform == 0 { 0.005 } else { 0.00005 };
        let unit = ["°", " m", " ×"][self.poser.transform.min(2)];
        let fine_position = self.poser.transform == 1 && visibility::Group::of(bone_name) == visibility::Group::Face;
        // one width for the three boxes: they do not move as a number grows
        // and shrinks
        let longest = [-180.0, -5.0, 10.0][self.poser.transform.min(2)];
        let box_width = number_box_width(ui, *value, longest, decimals, unit);
        for axis in 0..3 {
            ui.horizontal(|ui| {
                ui.label(
                    egui::RichText::new(["X", "Y", "Z"][axis])
                        .strong()
                        .color(crate::build::draw::axis_color(p, axis)),
                );
                let range = axis_range(self.poser.transform);
                ui.spacing_mut().item_spacing.x = 8.0;
                ui.spacing_mut().interact_size.x = box_width;
                // the number comes before the length of the track
                ui.spacing_mut().slider_width = (ui.available_width() - box_width - 8.0).max(24.0);
                let typed = ui
                    .data(|d| d.get_temp::<Typed>(typed_id(axis)))
                    .filter(|t| t.of == self.typed_for());
                let read = typed.as_ref().map(|t| t.text.clone());
                let typed = typed.filter(|t| t.apply || t.to != f64::from(t.from));
                let from = typed.as_ref().map_or(value[axis], |t| t.from);
                let start = typed.as_ref().map_or(f64::from(from), |t| t.to);
                let mut number = start;
                let focused = ui.memory(|m| m.focused());
                // egui asks for the number of a text, and for nothing else
                let parsed = std::cell::Cell::new(None);
                // what the field reads: the number shown until a key changes it
                let reads = std::cell::RefCell::new(String::new());
                let parser = |text: &str| {
                    let number = field_number(text);
                    parsed.set(Some(number));
                    reads.replace(text.to_owned());
                    number
                };
                let written = ui.style().number_formatter.clone();
                let formatter = |v: f64, decimals| {
                    let text = if fine_position {
                        written.format(v, decimals)
                    } else {
                        // a tiny negative reads 0, never -0
                        egui::emath::format_with_decimals_in_range(if v.abs() < zero { 0.0 } else { v }, decimals)
                    };
                    reads.replace(read.clone().unwrap_or_else(|| text.clone()));
                    text
                };
                // Display precision must not round the captured pose on idle
                // frames or add another undo step when a gizmo drag ends.
                let response = if fine_position {
                    // An absolute track moves the lip as soon as it is pressed.
                    // A relative field starts at the displayed change and
                    // moves a tenth of a millimetre per logical pixel.
                    ui.add(
                        egui::DragValue::new(&mut number)
                            .min_size(egui::vec2(ui.available_width(), ui.spacing().interact_size.y))
                            .speed(0.0001)
                            .range(-5.0..=5.0)
                            .clamp_existing_to_range(false)
                            .fixed_decimals(4)
                            .custom_parser(parser)
                            .custom_formatter(formatter)
                            .suffix(unit),
                    )
                    .on_hover_text(aurora_i18n::tr!("poser-face-position-drag"))
                } else {
                    ui.add(
                        egui::Slider::new(&mut number, range.clone())
                            .clamping(egui::SliderClamping::Edits)
                            .step_by(if self.poser.transform == 0 { 0.01 } else { 0.001 })
                            .custom_parser(parser)
                            .suffix(unit)
                            .max_decimals(decimals)
                            .custom_formatter(formatter),
                    )
                };
                let parsed = parsed.get();
                // The field with the keyboard, if in this row. The slider's
                // response is the field's only while the window has the
                // keyboard too: a number half typed waits for it to be back.
                let here = |id: &egui::Id| {
                    *id == response.id
                        || ui
                            .ctx()
                            .read_response(*id)
                            .is_some_and(|r| r.layer_id == response.layer_id && response.rect.contains(r.rect.center()))
                };
                let held = focused.filter(here);
                let holds = ui.memory(|m| m.focused()).filter(here);
                if parsed.is_none() && number != start {
                    // a drag, or an arrow key in the field
                    value[axis] = number as f32;
                    edited = true;
                    ui.data_mut(|d| d.remove::<Typed>(typed_id(axis)));
                } else if let Some(field) = holds.or(held.filter(|_| parsed.is_some())) {
                    // the field has the keyboard, or left it in this frame;
                    // egui reads the text once more in the next one, when
                    // the number is applied already, or given up
                    let before = typed.as_ref().is_some_and(|t| t.apply);
                    let shown = egui::emath::round_to_decimals(f64::from(from), decimals);
                    let typed = Typed {
                        of: self.typed_for(),
                        field,
                        text: reads.take(),
                        from,
                        // as it was typed: the steps are the track's
                        to: parsed.flatten().map_or(start, |n| n.clamp(*range.start(), *range.end())),
                        apply: match parsed {
                            None => before,
                            Some(None) => false,
                            Some(Some(n)) => before || holds.is_some() || n != shown,
                        },
                        left: holds.is_none(),
                    };
                    ui.data_mut(|d| d.insert_temp(typed_id(axis), typed));
                } else if let Some(typed) = typed {
                    // Enter, its text read in an earlier frame
                    ui.data_mut(|d| d.insert_temp(typed_id(axis), Typed { left: true, ..typed }));
                }
                if response.secondary_clicked() {
                    value[axis] = if self.poser.transform == 2 { 1.0 } else { 0.0 };
                    edited = true;
                    ui.data_mut(|d| d.remove::<Typed>(typed_id(axis)));
                }
            });
        }
        edited
    }
    fn typed_for(&self) -> (Uuid, Option<usize>, usize, bool) {
        (self.poser.subject, self.selected, self.poser.transform, self.poser.delta)
    }
    /// Apply the number typed in an X / Y / Z field once its field is left,
    /// as one undo step of its own (Firestorm's LLSpinCtrl::onEditorCommit,
    /// llui/llspinctrl.cpp); Escape gives it up. Before anything of the frame
    /// acts: a press elsewhere takes the keyboard first, so that the number
    /// goes to the joint, the transform and the person it was typed for, not
    /// to those the click then picks. In Firestorm the joint list, the buttons
    /// and the sliders do so, each in its handleMouseDown (LLScrollListCtrl,
    /// llui/llscrolllistctrl.cpp; LLButton, llui/llbutton.cpp; LLSlider,
    /// llui/llslider.cpp); here every press outside the field does. `frame`
    /// becomes the new pose's, which a handle grabbed by that press starts
    /// from.
    pub(super) fn settle_typed(&mut self, ctx: &egui::Context, rig: &Rig, frame: &mut Frame) {
        // Tab leaves one field and enters the next in the same frame
        for axis in 0..3 {
            self.settle_axis(ctx, rig, frame, axis);
        }
    }
    fn settle_axis(&mut self, ctx: &egui::Context, rig: &Rig, frame: &mut Frame, axis: usize) {
        let Some(mut typed) = ctx.data(|d| d.get_temp::<Typed>(typed_id(axis))) else {
            return;
        };
        let field = ctx.read_response(typed.field);
        // the field's own menu (Paste) is part of the typing
        let menu = egui::Popup::is_any_open(ctx);
        let kept = |pos: egui::Pos2| {
            field.as_ref().is_some_and(|f| {
                let layer = ctx.layer_id_at(pos);
                (f.interact_rect.contains(pos) && layer.is_none_or(|l| l == f.layer_id))
                    || (menu && layer.is_some_and(|l| l.order >= egui::Order::Foreground && l != f.layer_id))
            })
        };
        let events = ctx.input(|i| i.events.clone());
        let left = events
            .iter()
            .position(|e| matches!(e, egui::Event::PointerButton { pos, pressed: true, .. } if !kept(*pos)));
        if ctx.memory(|m| m.focused()) == Some(typed.field) {
            if typed.of == self.typed_for() && left.is_none() {
                return;
            }
            ctx.memory_mut(|m| m.surrender_focus(typed.field));
        }
        // without a press, the keys are for whatever took the keyboard
        if let Some(left) = left.filter(|_| !typed.left) {
            typed.read(ctx, left);
        }
        ctx.data_mut(|d| d.remove::<Typed>(typed_id(axis)));
        let to = typed.to as f32;
        let escape = ctx.input(|i| {
            i.raw
                .events
                .iter()
                .any(|e| matches!(e, egui::Event::Key { key: egui::Key::Escape, pressed: true, modifiers, .. } if !modifiers.any()))
        });
        // no field any more: the window closed on it (a shortcut), and the
        // number does not wait for the next time it opens
        if (escape && !typed.left) || field.is_none() || typed.of != self.typed_for() || !typed.apply || to == typed.from {
            return;
        }
        let Some((bone, mut value)) = self.selected.and_then(|b| Some((b, self.joint_value(rig, frame, b)?))) else {
            return;
        };
        value[axis] = to;
        // the joints switched off stay where the animation shows them
        let shown = self.poser.sessions.get(&self.poser.subject).map(|s| s.pose.drawn(rig, frame));
        // neither the last drag's undo step nor that of the one this press
        // begins
        self.end_drag_state();
        self.apply_joint_value(rig, frame, bone, value);
        self.end_drag_state();
        if let (Some(session), Some(shown)) = (self.poser.sessions.get(&self.poser.subject), shown) {
            let (model, pose) = (frame.model, &session.pose);
            let mut now = pose.resolved(rig, model);
            for bone in (0..rig.len()).filter(|b| !pose.enabled[*b]) {
                now.rotations[bone] = shown.rotations[bone];
                now.positions[bone] = shown.positions[bone];
            }
            let joints = rig.world_with(&now.rotations, Vec3::ZERO, &now.positions, &pose.scales);
            frame.joints = joints.into_iter().map(|joint| model * joint).collect();
        }
    }
    fn end_drag_state(&mut self) {
        self.poser.drag_checkpoint = false;
        self.poser.gesture = None;
        self.poser.move_shift = None;
    }
    /// Set the selected joint to `value` (`joint_value`'s units), with the
    /// rules of the full window's fields: one undo step per drag, the
    /// counterpart following in Mirror.
    pub(super) fn apply_joint_value(&mut self, rig: &Rig, frame: &Frame, bone: usize, value: Vec3) {
        let Some(session) = self.poser.sessions.get(&self.poser.subject) else {
            return;
        };
        // a joint switched off follows the animation: no window edits it
        if !session.pose.enabled.get(bone).copied().unwrap_or(true) {
            return;
        }
        let base = session.base.clone();
        let scale_signs = session.pose.scales[bone].signum();
        let mut set_angles = None;
        if self.poser.transform == 1 {
            // counted on the pose the move starts from
            self.commit_poser_edit(rig, frame, false, Some(value));
            self.refresh = true;
        } else if self.poser.transform == 2 {
            self.set_pose_scale(
                rig,
                bone,
                if self.poser.delta {
                    base.scales[bone] * value
                } else {
                    value * scale_signs
                },
            );
        } else {
            // the joints selected with it follow the change (`together`)
            let followers = self.posed_followers();
            let release = self.poser.export_on_screen();
            let Some(session) = self.poser.sessions.get_mut(&self.poser.subject) else {
                return;
            };
            if !self.poser.drag_checkpoint {
                session.checkpoint();
                self.poser.drag_checkpoint = true;
            }
            let before = session.pose.clone();
            let mut edited = (*before).clone();
            let pose = &mut edited;
            let change = match self.poser.transform {
                0 => {
                    let q = Quat::from_euler(EulerRot::ZYX, value.z.to_radians(), value.y.to_radians(), value.x.to_radians());
                    pose.rotations[bone] = (before.origin[bone] * q).normalize();
                    set_angles = Some(q);
                    together::Change::Rotate
                }
                _ => {
                    pose.scales[bone] = if self.poser.delta { base.scales[bone] * value } else { value };
                    together::Change::Scale
                }
            };
            pose.locks.remove(&bone);
            together::follow(rig, &before, pose, bone, &followers, change, false);
            if self.symmetry {
                for changed in std::iter::once(bone).chain(followers.iter().copied()) {
                    if let Some(other) = self.mirrors.counterpart(changed)
                        && other != bone
                        && !followers.contains(&other)
                        && pose.enabled[other]
                    {
                        pose.rotations[other] = data::mirrored(rig, pose.rotations[changed], changed, other);
                        pose.origin[other] = data::mirrored(rig, pose.origin[changed], changed, other);
                        pose.hold_rotation[other] = pose.hold_rotation[changed];
                        pose.scales[other] = base.scales[other] * (pose.scales[changed] / base.scales[changed]);
                        pose.locks.remove(&other);
                    }
                }
            }
            if release {
                // a value is the joint's own change, which the export
                // writes on the rest rotation: shown as exported, the joint
                // keeps the value it was given (FSJointPose::
                // setPublicRotation zeroes the base and keeps the rotation
                // set, indra/newview/fsjointpose.cpp, originally LGPL 2.1)
                edited.release_changed(rig);
            }
            data::store(&mut self.poser.gesture, self.poser.subject, session, rig, edited, None);
            self.refresh = true;
        }
        if let Some(rotation) = set_angles {
            self.poser.angles = Some(Angles {
                subject: self.poser.subject,
                bone,
                rotation,
                degrees: value,
            });
        }
    }
    /// The X / Y / Z the transform shows for `bone`: degrees for Rotation
    /// (the joint's own frame), metres for Position (avatar frame), both
    /// as the change the export writes (`data::reference`); times for
    /// Scale, from the starting pose when `delta`. Shared by the full
    /// window's fields and the compact window's readout.
    pub(super) fn joint_value(&self, rig: &Rig, frame: &Frame, bone: usize) -> Option<Vec3> {
        let session = self.poser.sessions.get(&self.poser.subject)?;
        let pose = &session.pose;
        let base = &session.base;
        Some(match self.poser.transform {
            0 => {
                let q = (pose.origin[bone].inverse() * pose.rotations[bone]).normalize();
                // the angles the sliders set, while the joint keeps them
                if let Some(a) = self
                    .poser
                    .angles
                    .filter(|a| a.subject == self.poser.subject && a.bone == bone && same_turn(a.rotation, q))
                {
                    return Some(a.degrees);
                }
                let (z, y, x) = q.to_euler(EulerRot::ZYX);
                Vec3::new(x, y, z) * 180.0 / std::f32::consts::PI
            }
            // where the joint is drawn: under a switched-off parent, the
            // animation's place (`SubjectPose::drawn`)
            1 => {
                pose.drawn_matrices(rig, frame)[bone].w_axis.truncate()
                    - data::reference_drawn(base, pose, rig, frame)[bone].w_axis.truncate()
            }
            // a mirrored axis (a shape slider's) shows its size, and keeps
            // its sign when edited
            _ => {
                if self.poser.delta {
                    pose.scales[bone] / base.scales[bone]
                } else {
                    pose.scales[bone].abs()
                }
            }
        })
    }
    /// The joint's reset: a click resets the selected joint (both sides in
    /// Mirror), Shift + click the whole pose, as Whole pose › Reset all
    /// (Aurora's shortcut; Ctrl+Z undoes either).
    pub(super) fn reset_button(&mut self, ui: &mut egui::Ui, p: &Palette, rig: &Rig, frame: &Frame) {
        let tip = format!(
            "{}\n{}",
            aurora_i18n::text("poser-tip-reset"),
            aurora_i18n::text("poser-tip-reset-detail")
        );
        if widgets::icon_button(ui, p, "restore", &tip, true) {
            let whole = ui.input(|i| i.modifiers.shift);
            self.pose_operation(rig, frame, if whole { Operation::ResetAll } else { Operation::ResetJoint });
        }
    }
    pub(super) fn joint_controls(&mut self, ui: &mut egui::Ui, p: &Palette, rig: &Rig, frame: &Frame) {
        let Some(bone) = self.selected else { return };
        let name = &rig.canonical_names[bone];
        let locked = self
            .poser
            .sessions
            .get(&self.poser.subject)
            .is_some_and(|s| s.pose.locks.contains_key(&bone));
        let enabled = self.poser.sessions.get(&self.poser.subject).is_some_and(|s| s.pose.enabled[bone]);
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                let title = if bones::side_of(name).is_some() {
                    aurora_i18n::tr!("poser-joint-side", joint = bones::label(name), side = self.side_word()).to_string()
                } else {
                    bones::label(name)
                };
                ui.label(egui::RichText::new(title).size(16.0).strong().color(p.ink));
                ui.label(egui::RichText::new(name).size(11.5).monospace().color(p.muted_dim));
                // (as the joint's checkbox: a Mirror pair with one side off
                // shows as off, while the values below stay this joint's own)
                let mut joint_enabled = self.joint_shown_posed(bone);
                if widgets::switch_labeled(ui, p, &mut joint_enabled, aurora_i18n::tr!("poser-joint-pose"))
                    .on_hover_text(aurora_i18n::tr!("poser-joints-pose-tip"))
                    .changed()
                {
                    self.toggle_selected_pose_joints();
                }
                if !self.joint_posed(bone) {
                    ui.label(egui::RichText::new(aurora_i18n::tr!("poser-joint-off")).size(11.5).color(p.muted));
                }
                let followers = self.followers();
                if !followers.is_empty() {
                    let names = followers
                        .iter()
                        .map(|b| bones::label(&rig.canonical_names[*b]))
                        .collect::<Vec<_>>()
                        .join(", ");
                    ui.add_space(2.0);
                    ui.horizontal(|ui| {
                        ui.label(
                            egui::RichText::new(aurora_i18n::tr!("poser-together", count = followers.len()))
                                .size(12.0)
                                .color(p.teal),
                        )
                        .on_hover_text(names);
                        if ui
                            .button(aurora_i18n::text("poser-together-clear"))
                            .on_hover_text(aurora_i18n::text("poser-together-clear-tip"))
                            .clicked()
                        {
                            self.clear_together();
                        }
                    });
                }
            });
            let enabled = self.poser.sessions.get(&self.poser.subject).is_some_and(|s| s.pose.enabled[bone]);
            ui.add_enabled_ui(enabled, |ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    self.reset_button(ui, p, rig, frame);
                    let paired = self.mirrors.counterpart(bone).is_some();
                    if widgets::icon_button(ui, p, "arrows-horizontal", aurora_i18n::text("poser-mirror"), paired) {
                        self.pose_operation(rig, frame, Operation::Mirror);
                    }
                    let pin_tip = format!(
                        "{}\n{}",
                        aurora_i18n::tr!("poser-world-lock"),
                        aurora_i18n::tr!("poser-world-lock-animation-tip")
                    );
                    if widgets::icon_toggle(ui, p, "pin-filled", &pin_tip, locked) {
                        self.pose_operation(rig, frame, Operation::WorldLock);
                    }
                });
            });
        });
        ui.add_space(4.0);
        // a joint left out of the pose keeps its values shown, not editable
        let enabled = self.poser.sessions.get(&self.poser.subject).is_some_and(|s| s.pose.enabled[bone]);
        ui.add_enabled_ui(enabled, |ui| {
            // wrapped: a hint too long for the row made the whole panel wider than
            // the window, and the number boxes ran out of it
            ui.horizontal_wrapped(|ui| {
                let modes = [
                    (aurora_i18n::text("poser-mode-rotation"), false),
                    (aurora_i18n::text("poser-mode-position"), false),
                    (aurora_i18n::text("poser-mode-scale"), false),
                ];
                let animation_active = self.clip.active;
                if animation_active && self.clip.restrict_pose_transform(&mut self.poser.transform) {
                    self.tool = Tool::Rotate;
                    self.poser.cancel_scale_gizmo();
                }
                let available_modes = if animation_active { &modes[..2] } else { &modes[..] };
                let changed = widgets::segmented(ui, p, &mut self.poser.transform, available_modes);
                if changed {
                    self.tool = if self.poser.transform == 0 { Tool::Rotate } else { Tool::Move };
                    self.gizmo.cancel();
                    self.poser.scale_gizmo.cancel();
                }
                ui.label(
                    egui::RichText::new(aurora_i18n::text(match self.poser.transform.min(2) {
                        0 => "poser-hint-rotation",
                        1 if self.poser.move_joint_only => "poser-hint-position-only",
                        1 => "poser-hint-position",
                        _ => "poser-hint-scale",
                    }))
                    .size(12.0)
                    .color(p.muted),
                );
            });
            if self.poser.transform == 1 {
                widgets::switch_labeled(ui, p, &mut self.poser.move_joint_only, aurora_i18n::tr!("poser-move-joint-only"))
                    .on_hover_text(aurora_i18n::text("poser-move-joint-only-hint"));
            }
            ui.add_space(6.0);
            let Some(session) = self.poser.sessions.get(&self.poser.subject) else {
                return;
            };
            let pose = session.pose.clone();
            let release = self.poser.export_on_screen();
            let Some(mut value) = self.joint_value(rig, frame, bone) else {
                return;
            };
            let mut edited = false;
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 16.0;
                ui.vertical(|ui| {
                    let (rect, response) = ui.allocate_exact_size(egui::vec2(TRACKBALL, TRACKBALL), Sense::drag());
                    if self.poser.transform == 0 {
                        response.clone().on_hover_text(aurora_i18n::tr!("poser-fine-adjustment"));
                    }
                    let painter = ui.painter();
                    let center = rect.center();
                    let radius = TRACKBALL / 2.0 - 14.0;
                    painter.circle_filled(center, TRACKBALL / 2.0, p.bar);
                    painter.circle_stroke(center, TRACKBALL / 2.0, Stroke::new(1.0, p.raised));
                    if let Some(cam) = self.poser.camera {
                        let parent = rig.parent[bone]
                            .map_or(frame.model, |b| frame.joints[b])
                            .to_scale_rotation_translation()
                            .1;
                        // the joint's own axes for rotation and scale, the
                        // avatar's for position (its values' frame)
                        let axes = match self.poser.transform {
                            1 => frame.model.to_scale_rotation_translation().1,
                            _ => (parent * pose.rotations[bone]).normalize(),
                        };
                        if self.poser.transform == 0 {
                            painter.circle_stroke(center, radius, Stroke::new(1.5, p.muted_dim));
                        }
                        for axis in 0..3 {
                            let dir = axes * Vec3::AXES[axis];
                            let end = center + trackball::project(&cam, dir) * radius;
                            let color = crate::build::draw::fade(
                                crate::build::draw::axis_color(p, axis),
                                if dir.dot(cam.at) > 0.0 { 0.45 } else { 1.0 },
                            );
                            painter.line_segment([center, end], Stroke::new(2.5, color));
                            if self.poser.transform == 2 {
                                painter.rect_filled(
                                    egui::Rect::from_center_size(end, egui::Vec2::splat(10.0)),
                                    0.0, // theme-guard: content — the scale gizmo's square handles
                                    color,
                                );
                            } else if self.poser.transform == 1 {
                                painter.circle_filled(end, 3.5, color);
                            }
                        }
                        painter.circle_filled(center, 4.0, p.ink);
                        if self.poser.transform == 0 && response.dragged() {
                            let (pointer_delta, fine) = ui.input(|i| (i.pointer.delta(), i.modifiers.shift));
                            let d = trackball::drag_delta(pointer_delta, self.poser.sensitivity, fine);
                            let q = ball_turn(rig, &pose, bone, &cam, parent, d, release);
                            let (z, y, x) = q.to_euler(EulerRot::ZYX);
                            value = Vec3::new(x, y, z) * 180.0 / std::f32::consts::PI;
                            edited = true;
                        }
                    }
                    ui.allocate_ui_with_layout(egui::vec2(TRACKBALL, 30.0), egui::Layout::top_down(egui::Align::Center), |ui| {
                        ui.set_width(TRACKBALL);
                        ui.label(
                            egui::RichText::new(aurora_i18n::text(match self.poser.transform.min(2) {
                                0 => "poser-ball-rotation",
                                1 if self.poser.move_joint_only => "poser-ball-position-only",
                                1 => "poser-ball-position",
                                _ => "poser-ball-scale",
                            }))
                            .size(11.0)
                            .color(p.muted_dim),
                        );
                    });
                });
                ui.vertical(|ui| {
                    ui.add_space(TRACKBALL / 2.0 - 60.0);
                    edited |= self.axis_sliders(ui, p, &mut value, name);
                    // Rotation and Position always show the change
                    // (`data::reference`); a size holds nothing of the animation
                    if self.poser.transform == 2 {
                        ui.add_space(4.0);
                        // beside the trackball the column is narrow: the French and a
                        // larger font take two lines
                        widgets::switch_labeled_wrapped(ui, p, &mut self.poser.delta, aurora_i18n::tr!("poser-scale-change"));
                    }
                });
            });
            if edited {
                self.apply_joint_value(rig, frame, bone, value);
            }
        });
        ui.add_space(14.0);
        bones::caption(ui, p, aurora_i18n::text("poser-whole-pose"));
        ui.horizontal_wrapped(|ui| {
            for (operation, key) in [
                (Operation::Flip, "poser-flip"),
                (Operation::LeftToRight, "poser-symmetry-lr"),
                (Operation::RightToLeft, "poser-symmetry-rl"),
                (Operation::TPose, "poser-t-pose"),
                (Operation::ResetAll, "ik-edit-reset-all"),
            ] {
                if ui.button(aurora_i18n::text(key)).clicked() {
                    self.pose_operation(rig, frame, operation);
                }
            }
        });
    }
}
/// Whether two turns are one but for the rounding of a pose: no part of the
/// quaternions further apart than 8e-6, a turn of about 0.001° to 0.002° by
/// its axis. The Rotation fields show 0.01°. Their dot product cannot tell: at
/// 1 - 1e-6 a joint back at rest passed for one turned by up to 0.16°, and its
/// field still showed that after a reset.
fn same_turn(a: Quat, b: Quat) -> bool {
    a.abs_diff_eq(if a.dot(b) < 0.0 { -b } else { b }, 8e-6)
}
/// The Rotation value (`Editor::joint_value`'s frame) a drag of the ball by
/// `delta` gives `bone`: the camera's turn on the joint as `pose` shows it.
/// With Also .bvh on (`release`) the turn is given to the joint as an export
/// writes it, which `apply_joint_value` then shows: what the animation gave
/// the joint has no part in the value.
pub(super) fn ball_turn(
    rig: &Rig,
    pose: &SubjectPose,
    bone: usize,
    cam: &crate::build::geom::Cam,
    parent: Quat,
    delta: egui::Vec2,
    release: bool,
) -> Quat {
    let (turned, origin) = if release {
        (pose.authored_rotation(rig, bone), rig.local_rot[bone])
    } else {
        (pose.rotations[bone], pose.origin[bone])
    };
    (origin.inverse() * trackball::rotate(cam, parent, turned, delta)).normalize()
}
/// The trackball's side, its caption under it.
const TRACKBALL: f32 = 200.0;

#[cfg(test)]
mod number_tests;

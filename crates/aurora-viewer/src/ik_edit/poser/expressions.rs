//! Facial expressions for the Face tab: a smile, a frown, a wink… in one
//! click, made from the Bento face joints. Aurora's own, after Anamnesis's
//! expression pose library (Anamnesis/Actor/Utilities/
//! ExpressionPoseLibraryGenerator.cs); the values are Aurora's.
//!
//! An expression is a change from the pose captured when posing started,
//! as a hand preset is for the fingers: it first takes every face joint
//! back there, then turns and moves the joints it names. So expressions
//! do not pile up, and they fit any face shape.
//!
//!   joint                turn (degrees)        move (millimetres)
//!   eyelids              about Y: + closes the upper lid, - the lower
//!   jaw                  about Y: + opens the mouth
//!   brows, lips, cheeks                        X forward, Y left, Z up
//!
//! The Bento skeleton names the lip corners the other way round:
//! `mFaceLipCornerLeft` sits on the avatar's right (avatar_skeleton.xml).
//!
//! The built-ins below are only the first slots: the user adds the face
//! being posed, renames, replaces and deletes any slot, and restores the
//! deleted built-ins; `expression_store` keeps them per account.
use super::*;
use serde::{Deserialize, Serialize};

/// One joint of an expression: its turn in degrees about X, Y, Z (the
/// sliders' order) and its move in millimetres, in its parent's axes.
struct Key {
    joint: &'static str,
    turn: [f32; 3],
    shift: [f32; 3],
}

/// A turn only.
const fn turn(joint: &'static str, y: f32) -> Key {
    Key {
        joint,
        turn: [0.0, y, 0.0],
        shift: [0.0; 3],
    }
}

/// A move only.
const fn shift(joint: &'static str, x: f32, y: f32, z: f32) -> Key {
    Key {
        joint,
        turn: [0.0; 3],
        shift: [x, y, z],
    }
}

/// An expression: its label, its icon and its joints. `sided`: one side of
/// the face only (the left one), mirrored to the right with the Side
/// selector on Right.
pub(super) struct Expression {
    pub label: &'static str,
    pub icon: &'static str,
    pub sided: bool,
    keys: &'static [Key],
}

/// The eyelids shut.
const LID_CLOSED: f32 = 32.0;
const LOWER_LID_CLOSED: f32 = -10.0;
/// The mouth a little or wide open.
const JAW_PARTED: f32 = 8.0;
const JAW_OPEN: f32 = 15.0;

pub(super) const EXPRESSIONS: [Expression; 8] = [
    Expression {
        label: "poser-expression-smile",
        icon: "mood-smile-filled",
        sided: false,
        keys: &[
            // the corners up, back and apart (the left corner is "Right")
            shift("mFaceLipCornerRight", -2.0, 1.5, 4.0),
            shift("mFaceLipCornerLeft", -2.0, -1.5, 4.0),
            shift("mFaceCheekUpperLeft", 0.0, 0.0, 2.0),
            shift("mFaceCheekUpperRight", 0.0, 0.0, 2.0),
            shift("mFaceCheekLowerLeft", 0.0, 1.0, 1.5),
            shift("mFaceCheekLowerRight", 0.0, -1.0, 1.5),
            turn("mFaceEyeLidLowerLeft", -6.0),
            turn("mFaceEyeLidLowerRight", -6.0),
        ],
    },
    Expression {
        label: "poser-expression-laugh",
        icon: "mood-happy-filled",
        sided: false,
        keys: &[
            shift("mFaceLipCornerRight", -2.5, 2.0, 5.0),
            shift("mFaceLipCornerLeft", -2.5, -2.0, 5.0),
            shift("mFaceLipUpperCenter", 0.0, 0.0, 1.5),
            shift("mFaceCheekUpperLeft", 0.0, 0.0, 3.0),
            shift("mFaceCheekUpperRight", 0.0, 0.0, 3.0),
            shift("mFaceCheekLowerLeft", 0.0, 1.5, 2.0),
            shift("mFaceCheekLowerRight", 0.0, -1.5, 2.0),
            turn("mFaceEyeLidLowerLeft", -10.0),
            turn("mFaceEyeLidLowerRight", -10.0),
            turn("mFaceJaw", JAW_OPEN),
        ],
    },
    Expression {
        label: "poser-expression-sad",
        icon: "mood-sad-filled",
        sided: false,
        keys: &[
            shift("mFaceLipCornerRight", 0.0, 0.0, -3.0),
            shift("mFaceLipCornerLeft", 0.0, 0.0, -3.0),
            shift("mFaceLipLowerCenter", 0.5, 0.0, 0.0),
            // the inner brows up, the outer ones down
            shift("mFaceEyebrowInnerLeft", 0.0, 0.0, 3.0),
            shift("mFaceEyebrowInnerRight", 0.0, 0.0, 3.0),
            shift("mFaceEyebrowOuterLeft", 0.0, 0.0, -1.5),
            shift("mFaceEyebrowOuterRight", 0.0, 0.0, -1.5),
            turn("mFaceEyeLidUpperLeft", 8.0),
            turn("mFaceEyeLidUpperRight", 8.0),
        ],
    },
    Expression {
        label: "poser-expression-angry",
        icon: "mood-angry-filled",
        sided: false,
        keys: &[
            // the inner brows down and together
            shift("mFaceEyebrowInnerLeft", 0.0, -2.0, -3.0),
            shift("mFaceEyebrowInnerRight", 0.0, 2.0, -3.0),
            shift("mFaceEyebrowCenterLeft", 0.0, 0.0, -2.0),
            shift("mFaceEyebrowCenterRight", 0.0, 0.0, -2.0),
            shift("mFaceEyebrowOuterLeft", 0.0, 0.0, 0.5),
            shift("mFaceEyebrowOuterRight", 0.0, 0.0, 0.5),
            turn("mFaceEyeLidLowerLeft", -6.0),
            turn("mFaceEyeLidLowerRight", -6.0),
            shift("mFaceNoseLeft", 0.0, 0.0, 1.0),
            shift("mFaceNoseRight", 0.0, 0.0, 1.0),
            shift("mFaceLipCornerRight", 0.0, 0.0, -1.5),
            shift("mFaceLipCornerLeft", 0.0, 0.0, -1.5),
        ],
    },
    Expression {
        label: "poser-expression-surprised",
        icon: "mood-surprised",
        sided: false,
        keys: &[
            shift("mFaceEyebrowInnerLeft", 0.0, 0.0, 5.0),
            shift("mFaceEyebrowInnerRight", 0.0, 0.0, 5.0),
            shift("mFaceEyebrowCenterLeft", 0.0, 0.0, 5.0),
            shift("mFaceEyebrowCenterRight", 0.0, 0.0, 5.0),
            shift("mFaceEyebrowOuterLeft", 0.0, 0.0, 4.0),
            shift("mFaceEyebrowOuterRight", 0.0, 0.0, 4.0),
            shift("mFaceForeheadLeft", 0.0, 0.0, 1.5),
            shift("mFaceForeheadRight", 0.0, 0.0, 1.5),
            // the eyes wide open, the mouth open and rounder
            turn("mFaceEyeLidUpperLeft", -10.0),
            turn("mFaceEyeLidUpperRight", -10.0),
            turn("mFaceEyeLidLowerLeft", 5.0),
            turn("mFaceEyeLidLowerRight", 5.0),
            turn("mFaceJaw", JAW_OPEN),
            shift("mFaceLipCornerRight", 0.0, -1.0, 0.0),
            shift("mFaceLipCornerLeft", 0.0, 1.0, 0.0),
        ],
    },
    Expression {
        label: "poser-expression-wink",
        icon: "mood-wink",
        sided: true,
        keys: &[
            turn("mFaceEyeLidUpperLeft", LID_CLOSED),
            turn("mFaceEyeLidLowerLeft", LOWER_LID_CLOSED),
            shift("mFaceCheekUpperLeft", 0.0, 0.0, 2.5),
            shift("mFaceEyebrowOuterLeft", 0.0, 0.0, -1.5),
            // a half smile on the same side
            shift("mFaceLipCornerRight", -1.5, 1.0, 3.5),
        ],
    },
    Expression {
        label: "poser-expression-eyes-closed",
        icon: "eye-closed",
        sided: false,
        keys: &[
            turn("mFaceEyeLidUpperLeft", LID_CLOSED),
            turn("mFaceEyeLidUpperRight", LID_CLOSED),
            turn("mFaceEyeLidLowerLeft", LOWER_LID_CLOSED),
            turn("mFaceEyeLidLowerRight", LOWER_LID_CLOSED),
        ],
    },
    Expression {
        label: "poser-expression-kiss",
        icon: "mood-heart",
        sided: false,
        keys: &[
            // the lips forward, the corners together
            shift("mFaceLipUpperCenter", 4.0, 0.0, 0.0),
            shift("mFaceLipLowerCenter", 4.0, 0.0, 0.0),
            shift("mFaceLipUpperLeft", 3.0, 0.0, 0.0),
            shift("mFaceLipUpperRight", 3.0, 0.0, 0.0),
            shift("mFaceLipLowerLeft", 3.0, 0.0, 0.0),
            shift("mFaceLipLowerRight", 3.0, 0.0, 0.0),
            shift("mFaceLipCornerRight", 2.0, -3.0, 0.0),
            shift("mFaceLipCornerLeft", 2.0, 3.0, 0.0),
            turn("mFaceJaw", JAW_PARTED / 2.0),
        ],
    },
];

/// Millimetres in a metre.
const MM: f32 = 1000.0;
/// The icon of a slot the user made.
const USER_ICON: &str = "mood-edit";

/// One joint of a slot, as `Key` but owned: what the file holds.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(super) struct Joint {
    pub joint: String,
    /// Degrees about X, Y, Z (Euler XYZ), from the captured pose.
    #[serde(default)]
    pub turn: [f32; 3],
    /// Millimetres in the parent's axes, from the captured pose.
    #[serde(default)]
    pub shift: [f32; 3],
}

/// An expression slot of the Face tab.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(super) struct Slot {
    /// The built-in it came from (its label key), kept through a rename or
    /// a replace so that Restore knows it is there.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub builtin: Option<String>,
    /// The user's name; empty: the built-in's.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub name: String,
    #[serde(default)]
    pub sided: bool,
    #[serde(default)]
    pub joints: Vec<Joint>,
}

impl Slot {
    fn expression(&self) -> Option<&'static Expression> {
        EXPRESSIONS.iter().find(|e| Some(e.label) == self.builtin.as_deref())
    }
    pub fn label(&self) -> String {
        if !self.name.is_empty() {
            return self.name.clone();
        }
        self.expression()
            .map_or_else(String::new, |e| aurora_i18n::text(e.label).to_string())
    }
    pub fn icon(&self) -> &'static str {
        self.expression().map_or(USER_ICON, |e| e.icon)
    }
}

impl From<&Expression> for Slot {
    fn from(expression: &Expression) -> Self {
        Self {
            builtin: Some(expression.label.to_string()),
            name: String::new(),
            sided: expression.sided,
            joints: expression
                .keys
                .iter()
                .map(|k| Joint {
                    joint: k.joint.to_string(),
                    turn: k.turn,
                    shift: k.shift,
                })
                .collect(),
        }
    }
}

/// The built-in slots, in order.
pub(super) fn defaults() -> Vec<Slot> {
    EXPRESSIONS.iter().map(Slot::from).collect()
}

/// What a click on the Face tab's expressions asks.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Action {
    Apply(usize),
    /// The face being posed, as a new slot.
    Add,
    Rename(usize),
    /// The slot's joints replaced by the face being posed.
    Replace(usize),
    Delete(usize),
    Restore,
}

/// Two turns apart by less than this are the same (`Session::edited`).
const SAME_TURN: f32 = 0.9999999;

impl Editor {
    /// Do what the expressions panel asked.
    pub(super) fn expression_action(&mut self, rig: &Rig, action: Action) {
        match action {
            Action::Apply(index) => self.face_expression(rig, index),
            Action::Add => {
                let Some(joints) = self.captured_face(rig) else {
                    return;
                };
                let name = aurora_i18n::tr!("poser-expression-new", n = self.poser.expressions.slots().len() + 1).to_string();
                let slot = Slot {
                    builtin: None,
                    name: name.clone(),
                    sided: false,
                    joints,
                };
                if let Some(index) = self.poser.expressions.add(slot) {
                    self.poser.expression_rename = Some((index, name));
                }
            }
            Action::Rename(index) => {
                let Some(slot) = self.poser.expressions.slots().get(index) else {
                    return;
                };
                self.poser.expression_rename = Some((index, slot.label()));
            }
            Action::Replace(index) => {
                if let Some(joints) = self.captured_face(rig) {
                    self.poser.expressions.replace(index, joints);
                }
            }
            Action::Delete(index) => {
                self.poser.expression_rename = None;
                self.poser.expressions.remove(index);
            }
            Action::Restore => self.poser.expressions.restore(),
        }
    }

    /// The subject's face as a slot's joints: each face joint changed from
    /// the captured pose (a turn or a move; not a scale). `None` while
    /// posing is stopped. The turn is the one on screen, counted from the
    /// joint's origin (Also .bvh moves it to the rest), and written from the
    /// captured pose's, where `face_expression` replays it.
    pub(super) fn captured_face(&self, rig: &Rig) -> Option<Vec<Joint>> {
        let session = self.poser.sessions.get(&self.poser.subject).filter(|s| s.enabled)?;
        // a joint Also .bvh released counts even back at its captured
        // turn: its origin moved, so the turn on screen is not the base's
        let released = |b: usize| session.pose.origin[b].dot(session.base.origin[b]).abs() < SAME_TURN;
        let joints = (0..rig.len())
            .filter(|&b| group(&rig.canonical_names[b]) == FACE_GROUP && (session.edited(b) || released(b)))
            .map(|bone| {
                let shown = session.pose.origin[bone].inverse() * session.pose.rotations[bone];
                let change = (session.base.rotations[bone].inverse() * session.base.origin[bone] * shown).normalize();
                let (x, y, z) = change.to_euler(EulerRot::XYZ);
                Joint {
                    joint: rig.canonical_names[bone].to_string(),
                    turn: [x, y, z].map(f32::to_degrees),
                    shift: ((session.pose.positions[bone] - session.base.positions[bone]) * MM).to_array(),
                }
            })
            .collect();
        Some(joints)
    }

    /// The slot `index` on the subject's face, in one undo step: the face
    /// back to its captured pose, then the slot's joints. A one-sided one
    /// goes to the right side with Side on Right.
    pub(super) fn face_expression(&mut self, rig: &Rig, index: usize) {
        let Some(expression) = self.poser.expressions.slots().get(index).cloned() else {
            return;
        };
        self.mirrors.initialize(rig);
        let mirror = expression.sided && self.poser.side == Side::Right;
        let Some(session) = self.poser.sessions.get_mut(&self.poser.subject) else {
            return;
        };
        if !session.enabled {
            return;
        }
        session.checkpoint();
        let base = session.base.clone();
        let pose = Arc::make_mut(&mut session.pose);

        // the face as it started: expressions replace each other
        for bone in (0..rig.len()).filter(|&b| group(&rig.canonical_names[b]) == FACE_GROUP) {
            pose.rotations[bone] = base.rotations[bone];
            pose.origin[bone] = base.origin[bone];
            pose.hold_rotation[bone] = base.hold_rotation[bone];
            pose.positions[bone] = base.positions[bone];
            pose.scales[bone] = base.scales[bone];
            pose.locks.remove(&bone);
        }

        for key in &expression.joints {
            let Some(&named) = rig.names.get(key.joint.as_str()) else {
                continue;
            };
            // a file edited by hand: the next expression takes back the face only
            if group(&rig.canonical_names[named]) != FACE_GROUP {
                continue;
            }
            let [x, y, z] = key.turn.map(f32::to_radians);
            let mut change = Quat::from_euler(EulerRot::XYZ, x, y, z);
            let mut shift = Vec3::from_array(key.shift) / MM;
            let bone = if mirror {
                change = Quat::from_xyzw(-change.x, change.y, -change.z, change.w);
                shift = rig_controls::reflect(shift);
                self.mirrors.counterpart(named).unwrap_or(named)
            } else {
                named
            };
            pose.rotations[bone] = (base.rotations[bone] * change).normalize();
            pose.positions[bone] = base.positions[bone] + shift;
        }
        self.refresh = true;
    }
}

/// The Face tab's group (`group`).
const FACE_GROUP: usize = 1;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_expression_names_face_joints_only_once() {
        for expression in &EXPRESSIONS {
            let mut seen = std::collections::HashSet::new();
            for key in expression.keys {
                assert!(key.joint.starts_with("mFace"), "{}: {}", expression.label, key.joint);
                assert_eq!(group(key.joint), FACE_GROUP, "{}", key.joint);
                assert!(seen.insert(key.joint), "{} twice in {}", key.joint, expression.label);
            }
        }
    }

    #[test]
    fn only_the_wink_is_one_sided() {
        let sided: Vec<_> = EXPRESSIONS.iter().filter(|e| e.sided).map(|e| e.label).collect();
        assert_eq!(sided, vec!["poser-expression-wink"]);
    }
}

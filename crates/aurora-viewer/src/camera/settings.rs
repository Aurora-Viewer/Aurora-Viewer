// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer, Firestorm and Megapahit sources (indra/):
//   newview/fsfloaterposer.cpp, newview/fsfloaterposer.h
//     Copyright (c) 2024 Angeldark Raymaker @ Second Life
//     originally LGPL 2.1 only
//   newview/llagent.cpp, newview/llagent.h, llmath/llcamera.cpp,
//   llmath/llcamera.h, newview/llfloatercamera.cpp, newview/llfloatercamera.h,
//   newview/llfloatersavecamerapreset.cpp,
//   newview/llfloatersavecamerapreset.h, newview/llpresetsmanager.cpp,
//   newview/llpresetsmanager.h, newview/llviewercamera.cpp,
//   newview/llviewercamera.h, newview/llviewermenu.cpp
//     Copyright (C) 2010-2020, Linden Research, Inc.
//     originally LGPL 2.1 only
//     with changes by Ansariel Hiller (FS:Ansariel, zoom time and smoothing
//     in camera presets)
//   newview/app_settings/camera/Front.xml,
//   newview/app_settings/camera/Rear.xml,
//   newview/app_settings/camera/Side.xml, newview/app_settings/camera/TPP.xml,
//   newview/app_settings/settings.xml,
//   newview/skins/default/xui/en/floater_phototools.xml,
//   newview/skins/default/xui/en/floater_phototools_camera.xml,
//   newview/skins/default/xui/en/panel_preferences_move.xml
//     Copyright (C) Linden Research, Inc. and The Phoenix Firestorm Project, Inc.
//     originally the sources' LICENSE (LGPL 2.1)
//     with changes by PanteraPolnocy (FS:PP, camera and mouselook options),
//     Ansariel Hiller (FS:Ansariel, mouselook options), Cinder Roxley (FS:CR,
//     no camera reset on movement), Liny Odell (no camera reset on teleport),
//     JogiTE Clip (patch provided, that option's checkbox), Zi Ree (FS:Zi,
//     view reset turns the avatar; FIRE-360, camera kept on a click on
//     oneself), Selo Jacobus (patch provided, mouselook
//     instructions), nya (Exodus Viewer, mouselook combat),
//     Chalice Yao (NaCl viewer, mouselook zoom) and paperwork (FIRE-6004,
//     Phototools camera smoothing)
//   [Megapahit] newview/app_settings/settings.xml,
//     newview/skins/default/xui/en/panel_preferences_move.xml
//     no copyright line in its header: the sources' authors
//     no licence in its header: originally the sources' LICENSE (LGPL 2.1)
//     with changes by HadetTheUndying (Megapahit viewer#23, over-the-shoulder camera)
// Megapahit's changes to these sources: by HadetTheUndying (Megapahit viewer#23).
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Camera preferences, with Firestorm's setting names and defaults
//! (indra/newview/app_settings/settings.xml, app_settings/camera/*.xml and
//! panel_preferences_move.xml).

use glam::Vec3;
use serde::{Deserialize, Serialize};

impl CameraSettings {
    /// While posing with "Keep the camera still while posing" on (Aurora,
    /// #2477): the camera does not move on its own.
    pub fn keeps_still(&self, posing: bool) -> bool {
        posing && self.still_while_posing
    }

    /// The settings a camera frame uses: while the camera keeps still for
    /// the poser, the focus tracking, the movement reset, the body-part
    /// follow and the first-person eye follow are off; otherwise unchanged.
    pub fn while_posing(&self, posing: bool) -> CameraSettings {
        let mut s = self.clone();
        if self.keeps_still(posing) {
            s.track_focus_object = false;
            s.reset_on_movement = false;
            s.third_person_follow_joint = None;
            s.mouselook_follow_eyes = false;
        }
        s
    }
}

#[cfg(test)]
mod first_person_tests {
    use super::*;

    #[test]
    fn posing_with_the_camera_kept_still_stops_every_automatic_follow() {
        let chosen = CameraSettings {
            track_focus_object: true,
            reset_on_movement: true,
            mouselook_follow_eyes: true,
            third_person_follow_joint: Some(CameraFollowJoint::Head),
            still_while_posing: true,
            ..CameraSettings::default()
        };
        assert!(chosen.keeps_still(true));
        let still = chosen.while_posing(true);
        assert!(!still.track_focus_object && !still.reset_on_movement && !still.mouselook_follow_eyes);
        assert_eq!(still.third_person_follow_joint, None, "the camera does not follow a posed joint");
        // not posing, or the option at its default: today's follows stay
        let default_still = CameraSettings {
            still_while_posing: false,
            ..chosen.clone()
        };
        assert!(!chosen.keeps_still(false) && !default_still.keeps_still(true));
        for unchanged in [chosen.while_posing(false), default_still.while_posing(true)] {
            assert!(unchanged.track_focus_object && unchanged.reset_on_movement && unchanged.mouselook_follow_eyes);
            assert_eq!(unchanged.third_person_follow_joint, Some(CameraFollowJoint::Head));
        }
    }

    #[test]
    fn the_poser_camera_options_default_to_todays_behaviour_and_keep_a_saved_choice() {
        // an existing settings file, and a fresh one: no framing, the
        // camera's own moves while posing as before (#2477)
        let migrated: CameraSettings = serde_json::from_str("{}").unwrap();
        for s in [&migrated, &CameraSettings::default()] {
            assert!(!s.frame_while_posing, "the poser does not frame unless asked");
            assert!(!s.still_while_posing, "the automatic moves while posing stay as before");
            assert!(!s.keeps_still(true));
        }
        let chosen = CameraSettings {
            frame_while_posing: true,
            still_while_posing: true,
            ..migrated
        };
        let loaded: CameraSettings = serde_json::from_str(&serde_json::to_string(&chosen).unwrap()).unwrap();
        assert!(loaded.frame_while_posing && loaded.still_while_posing);
    }

    #[test]
    fn vr_preferences_ignore_old_view_and_keep_comfort_options() {
        let defaults: CameraSettings = serde_json::from_str("{}").expect("defaults");
        assert!(!defaults.vr.mouse_look);
        assert_eq!(defaults.vr.resolution, None);
        assert!(serde_json::from_str::<CameraSettings>(r#"{"vr_view":"DesktopCamera"}"#).is_ok());
        let saved = CameraSettings {
            vr: VrSettings {
                mouse_look: true,
                resolution: Some([2048, 2304]),
                resolution_custom: true,
                gamma: 0.8,
                vibrancy: 1.1,
            },
            ..defaults
        };
        let document = serde_json::to_value(&saved).expect("saved document");
        assert_eq!(document["vr_resolution"], serde_json::json!([2048, 2304]));
        let loaded: CameraSettings = serde_json::from_str(&serde_json::to_string(&saved).expect("save")).expect("load");
        assert!(loaded.vr.mouse_look && loaded.vr.resolution_custom);
        assert_eq!(loaded.vr.resolution, Some([2048, 2304]));
    }

    #[test]
    fn first_person_options_default_off_and_keep_a_saved_choice() {
        let migrated: CameraSettings = serde_json::from_str("{}").unwrap();
        assert!(!migrated.show_avatar_in_mouselook);
        assert!(!migrated.mouselook_follow_eyes);
        assert_eq!(migrated.third_person_follow_joint, None);
        assert_eq!(migrated.third_person_follow_intensity, 100);
        let chosen = CameraSettings {
            show_avatar_in_mouselook: true,
            mouselook_follow_eyes: true,
            third_person_follow_joint: Some(CameraFollowJoint::Head),
            third_person_follow_intensity: 75,
            ..migrated
        };
        let saved = serde_json::to_string(&chosen).unwrap();
        let loaded: CameraSettings = serde_json::from_str(&saved).unwrap();
        assert!(loaded.show_avatar_in_mouselook);
        assert!(loaded.mouselook_follow_eyes);
        assert_eq!(loaded.third_person_follow_joint, Some(CameraFollowJoint::Head));
        assert_eq!(loaded.third_person_follow_intensity, 75);
    }
}

/// Firestorm camera presets (app_settings/camera/*.xml).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum CameraPreset {
    /// Rear.xml (SL default).
    #[default]
    Rear,
    /// Front.xml: the camera faces the avatar.
    Front,
    /// Side.xml.
    Side,
    /// TPP.xml ("Shoulder View").
    Shoulder,
    /// Offsets edited by hand.
    Custom,
}

impl CameraPreset {
    pub const ALL: [CameraPreset; 5] = [
        CameraPreset::Rear,
        CameraPreset::Front,
        CameraPreset::Side,
        CameraPreset::Shoulder,
        CameraPreset::Custom,
    ];

    pub fn label(self) -> &'static str {
        match self {
            CameraPreset::Rear => aurora_i18n::tr!("camera-settings-rear-view"),
            CameraPreset::Front => aurora_i18n::tr!("camera-settings-front-view"),
            CameraPreset::Side => aurora_i18n::tr!("camera-settings-side-view"),
            CameraPreset::Shoulder => aurora_i18n::tr!("camera-settings-shoulder-view"),
            CameraPreset::Custom => aurora_i18n::tr!("camera-settings-custom"),
        }
    }

    /// CameraOffsetRearView, FocusOffsetRearView and CameraOffsetScale of the
    /// preset's template (app_settings/camera/<Name>.xml).
    pub fn values(self) -> Option<([f32; 3], [f32; 3], f32)> {
        Some(match self {
            CameraPreset::Rear => ([-3.0, 0.0, 0.75], [1.0, 0.0, 1.0], 1.0),
            CameraPreset::Front => ([2.2, 0.0, 0.0], [0.0, 0.0, 0.0], 1.0),
            CameraPreset::Side => ([-1.0, 0.7, 0.5], [1.5, 0.7, 1.0], 1.0),
            CameraPreset::Shoulder => ([-3.0, -0.4, -0.2], [0.9, -0.7, 0.2], 1.1),
            CameraPreset::Custom => return None,
        })
    }

    /// The view as the user saved it, else its template: the Legacy Viewer
    /// loads "<Name> View.xml" of user_settings/presets/camera, a copy of
    /// the template until "Save as preset" replaced it
    /// (LLFloaterCamera::switchToPreset, LLPresetsManager::loadPreset and
    /// createDefaultCameraPreset).
    pub fn view(self, saved: &SavedViews) -> Option<ViewValues> {
        saved.get(self).or_else(|| {
            self.values().map(|(camera_offset, focus_offset, offset_scale)| ViewValues {
                camera_offset,
                focus_offset,
                offset_scale,
            })
        })
    }

    /// The view a preset name stands for: the Legacy Viewer's file names
    /// ("Front View", PRESETS_FRONT_VIEW; "TPP View" for the shoulder) or
    /// the view's own label, whatever the case. Saving a new preset under
    /// such a name replaces the view (LLFloaterSaveCameraPreset::onBtnSave
    /// hides the views from its name check, LLPresetsManager::savePreset
    /// then writes over "Front View.xml").
    pub fn from_preset_name(name: &str) -> Option<CameraPreset> {
        let name = name.trim();
        [
            (CameraPreset::Rear, "Rear View"),
            (CameraPreset::Front, "Front View"),
            (CameraPreset::Side, "Side View"),
            (CameraPreset::Shoulder, "TPP View"),
        ]
        .into_iter()
        .find(|(view, legacy)| name.eq_ignore_ascii_case(legacy) || name.to_lowercase() == view.label().to_lowercase())
        .map(|(view, _)| view)
    }
}

/// What a view holds: CameraOffsetRearView, FocusOffsetRearView and
/// CameraOffsetScale, the parts of a Legacy Viewer camera preset that place
/// the camera behind the avatar.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ViewValues {
    pub camera_offset: [f32; 3],
    pub focus_offset: [f32; 3],
    pub offset_scale: f32,
}

/// The user's own Rear, Front, Side and Shoulder views, saved over their
/// templates (the Legacy Viewer's "Rear View.xml", "Front View.xml",
/// "Side View.xml" and "TPP View.xml"); none: the template. Kept apart
/// from `CameraSettings`, which "Reset" sets back, as the Legacy Viewer's
/// reset keeps its preset files.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SavedViews {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rear: Option<ViewValues>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub front: Option<ViewValues>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub side: Option<ViewValues>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub shoulder: Option<ViewValues>,
}

impl SavedViews {
    fn slot(&mut self, view: CameraPreset) -> Option<&mut Option<ViewValues>> {
        match view {
            CameraPreset::Rear => Some(&mut self.rear),
            CameraPreset::Front => Some(&mut self.front),
            CameraPreset::Side => Some(&mut self.side),
            CameraPreset::Shoulder => Some(&mut self.shoulder),
            CameraPreset::Custom => None,
        }
    }

    pub fn get(&self, view: CameraPreset) -> Option<ViewValues> {
        match view {
            CameraPreset::Rear => self.rear,
            CameraPreset::Front => self.front,
            CameraPreset::Side => self.side,
            CameraPreset::Shoulder => self.shoulder,
            CameraPreset::Custom => None,
        }
    }

    /// Replace `view` with `values`; false for Custom, which is no view.
    pub fn set(&mut self, view: CameraPreset, values: ViewValues) -> bool {
        self.slot(view).map(|slot| *slot = Some(values)).is_some()
    }

    /// Back to the template (LLPresetsManager::resetCameraPreset); true if
    /// the view had been saved.
    pub fn restore(&mut self, view: CameraPreset) -> bool {
        self.slot(view).and_then(Option::take).is_some()
    }

    /// Values from an edited file: a broken view goes back to its template.
    pub fn sanitize(&mut self) {
        for view in CameraPreset::ALL {
            if let Some(slot) = self.slot(view)
                && slot.is_some_and(|v| !v.is_sound())
            {
                *slot = None;
            }
        }
    }
}

impl ViewValues {
    fn is_sound(&self) -> bool {
        let finite = |v: [f32; 3]| v.iter().all(|x| x.is_finite());
        finite(self.camera_offset)
            && finite(self.focus_offset)
            && Vec3::from(self.camera_offset).length() >= 0.01
            && self.offset_scale.is_finite()
            && (0.5..=3.0).contains(&self.offset_scale)
    }
}

/// Skeleton joint available as the anchor for the third-person bone camera.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum CameraFollowJoint {
    Head,
    Neck,
    Chest,
    Torso,
    Pelvis,
    LeftCollar,
    RightCollar,
    LeftShoulder,
    RightShoulder,
    LeftElbow,
    RightElbow,
    LeftWrist,
    RightWrist,
    LeftHip,
    RightHip,
    LeftKnee,
    RightKnee,
    LeftAnkle,
    RightAnkle,
    LeftFoot,
    RightFoot,
    LeftToe,
    RightToe,
}

impl CameraFollowJoint {
    pub const ALL: [Self; 23] = [
        Self::Head,
        Self::Neck,
        Self::Chest,
        Self::Torso,
        Self::Pelvis,
        Self::LeftCollar,
        Self::RightCollar,
        Self::LeftShoulder,
        Self::RightShoulder,
        Self::LeftElbow,
        Self::RightElbow,
        Self::LeftWrist,
        Self::RightWrist,
        Self::LeftHip,
        Self::RightHip,
        Self::LeftKnee,
        Self::RightKnee,
        Self::LeftAnkle,
        Self::RightAnkle,
        Self::LeftFoot,
        Self::RightFoot,
        Self::LeftToe,
        Self::RightToe,
    ];

    pub const fn rig_name(self) -> &'static str {
        match self {
            Self::Head => "mHead",
            Self::Neck => "mNeck",
            Self::Chest => "mChest",
            Self::Torso => "mTorso",
            Self::Pelvis => "mPelvis",
            Self::LeftCollar => "mCollarLeft",
            Self::RightCollar => "mCollarRight",
            Self::LeftShoulder => "mShoulderLeft",
            Self::RightShoulder => "mShoulderRight",
            Self::LeftElbow => "mElbowLeft",
            Self::RightElbow => "mElbowRight",
            Self::LeftWrist => "mWristLeft",
            Self::RightWrist => "mWristRight",
            Self::LeftHip => "mHipLeft",
            Self::RightHip => "mHipRight",
            Self::LeftKnee => "mKneeLeft",
            Self::RightKnee => "mKneeRight",
            Self::LeftAnkle => "mAnkleLeft",
            Self::RightAnkle => "mAnkleRight",
            Self::LeftFoot => "mFootLeft",
            Self::RightFoot => "mFootRight",
            Self::LeftToe => "mToeLeft",
            Self::RightToe => "mToeRight",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Head => aurora_i18n::tr!("ui-options-camera-joint-head"),
            Self::Neck => aurora_i18n::tr!("ui-options-camera-joint-neck"),
            Self::Chest => aurora_i18n::tr!("ui-options-camera-joint-chest"),
            Self::Torso => aurora_i18n::tr!("ui-options-camera-joint-torso"),
            Self::Pelvis => aurora_i18n::tr!("ui-options-camera-joint-pelvis"),
            Self::LeftCollar => aurora_i18n::tr!("ui-options-camera-joint-left-collar"),
            Self::RightCollar => aurora_i18n::tr!("ui-options-camera-joint-right-collar"),
            Self::LeftShoulder => aurora_i18n::tr!("ui-options-camera-joint-left-shoulder"),
            Self::RightShoulder => aurora_i18n::tr!("ui-options-camera-joint-right-shoulder"),
            Self::LeftElbow => aurora_i18n::tr!("ui-options-camera-joint-left-elbow"),
            Self::RightElbow => aurora_i18n::tr!("ui-options-camera-joint-right-elbow"),
            Self::LeftWrist => aurora_i18n::tr!("ui-options-camera-joint-left-wrist"),
            Self::RightWrist => aurora_i18n::tr!("ui-options-camera-joint-right-wrist"),
            Self::LeftHip => aurora_i18n::tr!("ui-options-camera-joint-left-hip"),
            Self::RightHip => aurora_i18n::tr!("ui-options-camera-joint-right-hip"),
            Self::LeftKnee => aurora_i18n::tr!("ui-options-camera-joint-left-knee"),
            Self::RightKnee => aurora_i18n::tr!("ui-options-camera-joint-right-knee"),
            Self::LeftAnkle => aurora_i18n::tr!("ui-options-camera-joint-left-ankle"),
            Self::RightAnkle => aurora_i18n::tr!("ui-options-camera-joint-right-ankle"),
            Self::LeftFoot => aurora_i18n::tr!("ui-options-camera-joint-left-foot"),
            Self::RightFoot => aurora_i18n::tr!("ui-options-camera-joint-right-foot"),
            Self::LeftToe => aurora_i18n::tr!("ui-options-camera-joint-left-toe"),
            Self::RightToe => aurora_i18n::tr!("ui-options-camera-joint-right-toe"),
        }
    }

    pub fn choices() -> [(Option<Self>, &'static str); 24] {
        let mut choices: [(Option<Self>, &'static str); 24] = [(None, aurora_i18n::tr!("common-disabled")); 24];
        for (choice, joint) in choices[1..].iter_mut().zip(Self::ALL) {
            *choice = (Some(joint), joint.label());
        }
        choices
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CameraSettings {
    /// Fine camera buttons and photo-pad movement, off for existing controls.
    pub precision: bool,
    pub preset: CameraPreset,
    /// CameraOffsetRearView: camera offset from the avatar (x forward, y left, z up).
    pub camera_offset: [f32; 3],
    /// FocusOffsetRearView: point looked at, relative to the avatar.
    pub focus_offset: [f32; 3],
    /// CameraOffsetScale ("Distance").
    pub offset_scale: f32,
    /// CameraAngle: vertical field of view, radians ("Viewing angle").
    pub fov: f32,
    /// ZoomTime: seconds of a transition between camera modes.
    pub zoom_time: f32,
    /// CameraPositionSmoothing ("Smoothing"), × 0.02 s half-life. Limits:
    /// `SMOOTHING_RANGE`.
    pub smoothing: f32,
    /// DynamicCameraStrength: lag behind the avatar in the air (0 = none, 30 = avatar velocity).
    pub dynamic_strength: f32,
    /// DisableCameraConstraints.
    pub disable_constraints: bool,
    /// FSIgnoreSimulatorCameraConstraints: ignore the simulator's push out of objects.
    pub ignore_sim_constraints: bool,
    /// FSDisableMouseWheelCameraZoom.
    pub disable_wheel_zoom: bool,
    /// ClickOnAvatarKeepsCamera.
    pub click_avatar_keeps_camera: bool,
    /// Aurora's, not the Legacy Viewer's (#2477; its poser, FSFloaterPoser,
    /// never moves the camera): opening the poser frames the avatar, and a
    /// click that selects a joint frames that joint. Off by default.
    pub frame_while_posing: bool,
    /// Aurora's, not the Legacy Viewer's (#2477): while a pose is edited the
    /// camera stops moving on its own (focus tracking, the reset on
    /// movement, the body-part and eye follows). Off by default: those moves
    /// stay as in the Legacy Viewer.
    pub still_while_posing: bool,
    /// FSResetCameraOnMovement.
    pub reset_on_movement: bool,
    /// FSResetCameraOnTP.
    pub reset_on_teleport: bool,
    /// ResetViewTurnsAvatar: Escape turns the avatar to the camera direction.
    pub reset_view_turns_avatar: bool,
    /// HoverHeightAffectsCamera.
    pub hover_affects_camera: bool,
    /// TrackFocusObject: the camera follows the moving object it is focused on.
    pub track_focus_object: bool,
    /// EnableMouselook.
    pub enable_mouselook: bool,
    /// FirstPersonAvatarVisible (Legacy Viewer), off by default.
    pub show_avatar_in_mouselook: bool,
    /// Optional animated eye position; mouse aim never follows head rotation.
    pub mouselook_follow_eyes: bool,
    /// Over-the-shoulder aim: mouselook's controls with the camera behind the
    /// avatar's shoulder (`OTSEnabled`, Megapahit viewer). M and the
    /// mouselook commands enter it instead of the first-person view.
    pub over_the_shoulder: bool,
    /// OTSCameraDistance: how far behind the avatar the camera sits (m).
    pub ots_distance: f32,
    /// OTSCameraSide: to the side of the avatar (m), negative to its right.
    pub ots_side: f32,
    /// OTSCameraHeight: above the avatar's centre (m).
    pub ots_height: f32,
    /// OTSFocusDistance: how far in front of the avatar the view converges (m).
    pub ots_focus_distance: f32,
    /// Move the third-person avatar camera and focus with this animated joint.
    pub third_person_follow_joint: Option<CameraFollowJoint>,
    /// Strength of the selected joint's translation, in percent (100 = full).
    pub third_person_follow_intensity: u16,
    /// FSScrollWheelExitsMouselook.
    pub wheel_exits_mouselook: bool,
    /// The angle of the right-button zoom in mouselook, remembered from one
    /// hold to the next (`_NACL_MLFovValues` y; mouselook_zoom.rs); none
    /// until the wheel set one, the hold then keeping the normal angle.
    pub mouselook_zoom_fov: Option<f32>,
    /// FSEnableRightclickMenuInMouselook: Alt + right click opens the
    /// context menu in mouselook (otherwise the right button only zooms).
    pub mouselook_alt_right_menu: bool,
    /// FSShowMouselookInstructions: "Press Esc to return to world view".
    pub show_mouselook_instructions: bool,
    /// FSMouselookCombatFeatures (off): the name and distance of the avatar
    /// ahead under the crosshair; ExodusMouselookIFF (off): arrows toward
    /// the avatars out of view within ExodusMouselookIFFRange (380 m)
    /// (`ui::mouselook_combat`).
    pub mouselook_combat: bool,
    pub mouselook_iff: bool,
    pub mouselook_iff_range: f32,
    /// FSShowInterfaceInMouselook (FIRE-8868, off): the bars stay in
    /// mouselook; otherwise they go (LLAgent::changeCameraToMouselook) and
    /// the chat bar only shows with text in it.
    pub show_interface_in_mouselook: bool,
    pub vr_at_start: bool,
    /// Kept flat in the saved file for compatibility with earlier VR builds.
    #[serde(flatten)]
    pub vr: VrSettings,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct VrSettings {
    #[serde(rename = "vr_mouse_look")]
    pub mouse_look: bool,
    #[serde(rename = "vr_resolution")]
    pub resolution: Option<[u32; 2]>,
    #[serde(rename = "vr_resolution_custom")]
    pub resolution_custom: bool,
    #[serde(rename = "vr_gamma")]
    pub gamma: f32,
    #[serde(rename = "vr_vibrancy")]
    pub vibrancy: f32,
}

impl Default for VrSettings {
    fn default() -> Self {
        Self {
            mouse_look: false,
            resolution: None,
            resolution_custom: false,
            gamma: 1.0,
            vibrancy: 1.0,
        }
    }
}

/// Headset camera mode.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum VrView {
    /// At the avatar's eyes, as in mouselook: the head and what is worn on
    /// it are hidden the same way.
    #[default]
    FirstPerson,
    /// Native avatar orbit, pan and target travel with level headset viewing
    /// and translation-only automatic framing.
    Avatar,
    Flycam,
}

impl Default for CameraSettings {
    fn default() -> Self {
        let (camera_offset, focus_offset, offset_scale) = CameraPreset::Rear.values().unwrap_or_default();
        CameraSettings {
            precision: false,
            preset: CameraPreset::Rear,
            camera_offset,
            focus_offset,
            offset_scale,
            fov: DEFAULT_FOV,
            zoom_time: 0.4,
            smoothing: 1.0,
            dynamic_strength: 2.0,
            // both off, as DisableCameraConstraints and
            // FSIgnoreSimulatorCameraConstraints in the Second Life viewer
            // and Firestorm: the camera stays above ground and a little
            // away from objects, and stops in front of walls. A camera
            // aimed at its own focus can still leave the draw-distance
            // sphere around the avatar (deliberate; they do not). They were
            // on from 2026-10-16; version 33 of the settings turns them off
            // once (`Settings::sanitized`).
            disable_constraints: false,
            ignore_sim_constraints: false,
            disable_wheel_zoom: false,
            click_avatar_keeps_camera: false,
            frame_while_posing: false,
            still_while_posing: false,
            reset_on_movement: true,
            reset_on_teleport: true,
            reset_view_turns_avatar: false,
            hover_affects_camera: false,
            track_focus_object: true,
            enable_mouselook: true,
            show_avatar_in_mouselook: false,
            mouselook_follow_eyes: false,
            over_the_shoulder: false,
            ots_distance: 3.0,
            ots_side: -0.5,
            ots_height: 0.5,
            ots_focus_distance: 10.0,
            third_person_follow_joint: None,
            third_person_follow_intensity: 100,
            wheel_exits_mouselook: true,
            // no zoom until the wheel is turned once while the button is held
            mouselook_zoom_fov: None,
            mouselook_alt_right_menu: false,
            show_mouselook_instructions: true,
            mouselook_combat: false,
            mouselook_iff: false,
            mouselook_iff_range: 380.0,
            show_interface_in_mouselook: false,
            vr_at_start: false,
            vr: VrSettings::default(),
        }
    }
}

/// A camera preset saved by name (LLFloaterSaveCameraPreset: the camera
/// and its focus where they are, in the avatar's frame), used again as a
/// custom view; Aurora's may hold the camera elsewhere and keep the lens,
/// the looks and the light too (`presets`, issue #1164).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CameraShot {
    pub name: String,
    /// Optional quick-access slot (zero-based), sharing ordinary preset storage.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quick_slot: Option<u8>,
    /// Numbered quick views keep roll; ordinary presets use only their photo lens tilt.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub roll: Option<f32>,
    /// Quick views keep the Ctrl-0/Ctrl-8 lens without photo DOF or exposure.
    /// Missing in older slots: leave the current lens unchanged.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quick_fov: Option<f32>,
    /// The focus object saved with a Legacy Viewer world-positioned quick view.
    /// Its global camera and focus cannot be converted to an Object anchor.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quick_focus_object: Option<uuid::Uuid>,
    pub camera_offset: [f32; 3],
    pub focus_offset: [f32; 3],
    /// What holds the camera; None: the preset leaves it where it is. A
    /// position saved before presets is on the avatar.
    #[serde(default = "avatar_anchor")]
    pub anchor: Option<super::presets::Anchor>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lens: Option<super::presets::Lens>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub looks: Option<super::presets::Looks>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub light: Option<super::presets::Light>,
    /// The photo mode's studio lights, kept with the light, their positions
    /// in the frame of what holds the camera (`presets::LightFrame`). None:
    /// saved without the light, or with no studio light: applied, it leaves
    /// those there are alone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub placed: Option<Vec<crate::snapshot::placed_lights::PlacedLight>>,
    /// "Only studio lights" as it was, kept with the studio lights. None:
    /// saved without any, or before the switch: applied, it leaves the
    /// switch alone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub placed_only: Option<bool>,
    /// The angles of the studio lights are measured from the level of what
    /// holds the camera, as their positions are. False in a preset of the
    /// 0.9.16 betas of December 2026: from the level of the world.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub placed_beams: bool,
}

fn avatar_anchor() -> Option<super::presets::Anchor> {
    Some(super::presets::Anchor::Avatar)
}

impl CameraShot {
    /// A camera position in the avatar's frame, nothing else (the Legacy
    /// Viewer's camera preset).
    pub fn at_avatar(name: String, camera_offset: [f32; 3], focus_offset: [f32; 3]) -> CameraShot {
        CameraShot {
            name,
            quick_slot: None,
            roll: None,
            quick_fov: None,
            quick_focus_object: None,
            camera_offset,
            focus_offset,
            anchor: avatar_anchor(),
            lens: None,
            looks: None,
            light: None,
            placed: None,
            placed_only: None,
            placed_beams: false,
        }
    }

    /// The preset keeps something to apply.
    pub fn has_any(&self) -> bool {
        self.anchor.is_some() || self.lens.is_some() || self.looks.is_some() || self.light.is_some() || self.placed.is_some()
    }
}

/// LLZoomer (indra/newview/llviewermenu.cpp) changes the saved default lens,
/// bounded by LLCamera::getMinView/getMaxView and any RLVa limits.
pub fn zoom_lens(fov: f32, factor: Option<f32>, aspect: f32, limits: Option<(f32, f32)>) -> f32 {
    let aspect = if aspect.is_finite() && aspect > 0.0 { aspect } else { 1.0 };
    let low = (5.0f32.to_radians() / aspect.min(1.0)).min(175.0f32.to_radians());
    let high = (175.0f32.to_radians() / aspect.max(1.0)).max(low);
    let (low, high) = limits.map_or((low, high), |(a, b)| {
        let a = a.clamp(low, high);
        (a, b.clamp(a, high))
    });
    factor.map_or(DEFAULT_FOV, |factor| fov * factor).clamp(low, high)
}

impl CameraSettings {
    /// The view of `shot` (Firestorm loads the preset's offsets).
    pub fn apply_shot(&mut self, shot: &CameraShot) {
        self.preset = CameraPreset::Custom;
        self.camera_offset = shot.camera_offset;
        self.focus_offset = shot.focus_offset;
        // the saved offset is where the camera was: at its own distance
        self.offset_scale = 1.0;
    }
}

/// DEFAULT_FIELD_OF_VIEW (60°).
pub const DEFAULT_FOV: f32 = std::f32::consts::FRAC_PI_3;
/// LLViewerCamera min / max view angles of the "Viewing angle" slider.
pub const FOV_RANGE: std::ops::RangeInclusive<f32> = 0.17..=2.97;
/// CameraPositionSmoothing: the limits of Phototools' "Cam. Smoothing" slider
/// (floater_phototools_camera.xml, floater_phototools.xml), up to a half-life
/// of 6 s, and not the 9 of panel_preferences_move.xml: both sliders drive the
/// same setting, and Aurora has one.
pub const SMOOTHING_RANGE: std::ops::RangeInclusive<f32> = 0.0..=300.0;

/// Ranges of the over-the-shoulder camera's sliders, as the Megapahit
/// viewer's Preferences › Move & View › Over-The-Shoulder offers them.
pub const OTS_DISTANCE_RANGE: std::ops::RangeInclusive<f32> = 1.0..=10.0;
pub const OTS_SIDE_RANGE: std::ops::RangeInclusive<f32> = -1.0..=1.0;
pub const OTS_HEIGHT_RANGE: std::ops::RangeInclusive<f32> = 0.0..=2.0;
pub const OTS_FOCUS_RANGE: std::ops::RangeInclusive<f32> = 2.0..=30.0;

impl CameraSettings {
    pub fn camera_offset(&self) -> Vec3 {
        Vec3::from(self.camera_offset)
    }

    pub fn focus_offset(&self) -> Vec3 {
        Vec3::from(self.focus_offset)
    }

    /// Switch to `preset`: its offsets as the user saved them, else its
    /// template (`CameraPreset::view`); Custom keeps the offsets.
    pub fn apply_view(&mut self, preset: CameraPreset, saved: &SavedViews) {
        self.preset = preset;
        if let Some(v) = preset.view(saved) {
            self.camera_offset = v.camera_offset;
            self.focus_offset = v.focus_offset;
            self.offset_scale = v.offset_scale;
        }
    }

    /// The Controls window's reset (#4725, #5221): the Rear view, as the
    /// Rear button gives it (its offsets as the user saved them, else its
    /// template: CameraOffsetRearView, FocusOffsetRearView,
    /// CameraOffsetScale), and nothing else. Firestorm's button means to load
    /// app_settings/camera/Rear.xml (switchToPreset("rear_view")) but never
    /// does, the name not matching its "Rear View" preset (`App::
    /// reset_camera_to_rear_view`); even loaded, that preset carries the
    /// user's own CameraAngle and TrackFocusObject. So the Viewing angle,
    /// the tracking, the camera's limits, its follows and the rest of
    /// Preferences › Camera stay as chosen. The camera's zoom is
    /// `Camera::reset_to_defaults`'s.
    pub fn reset_view(&mut self, saved: &SavedViews) {
        self.apply_view(CameraPreset::Rear, saved);
    }

    /// The camera where it is becomes `view` (LLFloaterSaveCameraPreset::
    /// onBtnSave over "Front View"): the offsets of the camera as it is,
    /// at its own distance, which the view shows from now on. False for
    /// Custom.
    pub fn save_view(&mut self, view: CameraPreset, camera_offset: [f32; 3], focus_offset: [f32; 3], saved: &mut SavedViews) -> bool {
        let values = ViewValues {
            camera_offset,
            focus_offset,
            offset_scale: 1.0,
        };
        if !values.is_sound() || !saved.set(view, values) {
            return false;
        }
        self.apply_view(view, saved);
        true
    }

    /// Settings coming from an edited or older file: finite and in range.
    pub fn sanitized(mut self) -> CameraSettings {
        let d = CameraSettings::default();
        let finite3 = |v: [f32; 3]| v.iter().all(|x| x.is_finite());
        if !finite3(self.camera_offset) || Vec3::from(self.camera_offset).length() < 0.01 {
            self.camera_offset = d.camera_offset;
        }
        if !finite3(self.focus_offset) {
            self.focus_offset = d.focus_offset;
        }
        let fix = |v: f32, lo: f32, hi: f32, def: f32| if v.is_finite() { v.clamp(lo, hi) } else { def };
        self.offset_scale = fix(self.offset_scale, 0.5, 3.0, d.offset_scale);
        self.fov = fix(self.fov, 5.0f32.to_radians(), 175.0f32.to_radians(), d.fov);
        self.mouselook_zoom_fov = super::mouselook_zoom::sanitize(self.mouselook_zoom_fov);
        self.zoom_time = fix(self.zoom_time, 0.0, 4.0, d.zoom_time);
        self.smoothing = fix(self.smoothing, *SMOOTHING_RANGE.start(), *SMOOTHING_RANGE.end(), d.smoothing);
        self.dynamic_strength = fix(self.dynamic_strength, 0.0, 30.0, d.dynamic_strength);
        self.mouselook_iff_range = fix(self.mouselook_iff_range, 0.0, 500.0, d.mouselook_iff_range);
        let range = |v: f32, r: &std::ops::RangeInclusive<f32>, def: f32| fix(v, *r.start(), *r.end(), def);
        self.ots_distance = range(self.ots_distance, &OTS_DISTANCE_RANGE, d.ots_distance);
        self.ots_side = range(self.ots_side, &OTS_SIDE_RANGE, d.ots_side);
        self.ots_height = range(self.ots_height, &OTS_HEIGHT_RANGE, d.ots_height);
        self.ots_focus_distance = range(self.ots_focus_distance, &OTS_FOCUS_RANGE, d.ots_focus_distance);
        self
    }
}

#[cfg(test)]
mod saved_view_tests {
    use super::*;

    /// Issue #2755: a Front view saved by the user is the one the Front
    /// button gives back, after a restart too, until it is restored.
    #[test]
    fn a_saved_view_comes_back_after_a_restart_until_restored() {
        let mut camera = CameraSettings::default();
        let mut saved = SavedViews::default();
        let (cam, focus) = ([1.8, -0.6, 0.4], [0.2, 0.1, 0.9]);
        assert!(camera.save_view(CameraPreset::Front, cam, focus, &mut saved));
        assert_eq!(
            (camera.preset, camera.camera_offset, camera.focus_offset, camera.offset_scale),
            (CameraPreset::Front, cam, focus, 1.0)
        );

        // elsewhere, then back to the Front view
        camera.apply_view(CameraPreset::Rear, &saved);
        assert_eq!(camera.camera_offset, CameraPreset::Rear.values().unwrap().0);
        camera.apply_view(CameraPreset::Front, &saved);
        assert_eq!((camera.camera_offset, camera.focus_offset), (cam, focus));

        // the settings file keeps it
        let json = serde_json::to_string(&saved).unwrap();
        let mut loaded: SavedViews = serde_json::from_str(&json).unwrap();
        loaded.sanitize();
        assert_eq!(loaded, saved);
        let mut fresh = CameraSettings::default();
        fresh.apply_view(CameraPreset::Front, &loaded);
        assert_eq!((fresh.camera_offset, fresh.focus_offset), (cam, focus));

        // restored: the template again; the other views never moved
        assert!(loaded.restore(CameraPreset::Front));
        assert!(!loaded.restore(CameraPreset::Front));
        fresh.apply_view(CameraPreset::Front, &loaded);
        let (t_cam, t_focus, t_scale) = CameraPreset::Front.values().unwrap();
        assert_eq!(
            (fresh.camera_offset, fresh.focus_offset, fresh.offset_scale),
            (t_cam, t_focus, t_scale)
        );
        assert_eq!(loaded, SavedViews::default());
    }

    #[test]
    fn custom_and_broken_views_are_never_kept() {
        let mut camera = CameraSettings::default();
        let mut saved = SavedViews::default();
        assert!(!camera.save_view(CameraPreset::Custom, [1.0, 0.0, 0.0], [0.0; 3], &mut saved));
        assert!(!camera.save_view(CameraPreset::Side, [f32::NAN, 0.0, 0.0], [0.0; 3], &mut saved));
        assert!(!camera.save_view(CameraPreset::Side, [0.0; 3], [0.0; 3], &mut saved));
        assert_eq!(saved, SavedViews::default());
        assert_eq!(camera, CameraSettings::default());
        // an edited file: the broken view goes back to its template
        let mut edited: SavedViews =
            serde_json::from_str(r#"{"side":{"camera_offset":[0,0,0],"focus_offset":[0,0,0],"offset_scale":1},"rear":{"camera_offset":[-2,0,1],"focus_offset":[1,0,1],"offset_scale":9}}"#)
                .unwrap();
        edited.sanitize();
        assert_eq!(edited, SavedViews::default());
        // older settings have none
        let old: SavedViews = serde_json::from_str("{}").unwrap();
        assert_eq!(old, SavedViews::default());
    }

    #[test]
    fn the_legacy_view_names_and_the_labels_name_the_views() {
        assert_eq!(CameraPreset::from_preset_name("Front View"), Some(CameraPreset::Front));
        assert_eq!(CameraPreset::from_preset_name(" rear view "), Some(CameraPreset::Rear));
        assert_eq!(CameraPreset::from_preset_name("TPP View"), Some(CameraPreset::Shoulder));
        assert_eq!(CameraPreset::from_preset_name(CameraPreset::Side.label()), Some(CameraPreset::Side));
        // the templates' own names and the custom presets are not views
        assert_eq!(CameraPreset::from_preset_name("Front"), None);
        assert_eq!(CameraPreset::from_preset_name("My front"), None);
        assert_eq!(CameraPreset::from_preset_name(CameraPreset::Custom.label()), None);
    }
}

#[cfg(test)]
mod reset_view_tests {
    use super::*;

    /// #4725, #5221: the Controls window's reset gives the Rear view back,
    /// never the Viewing angle, the tracking, the camera's limits or its
    /// follows (#4725 review).
    #[test]
    fn the_controls_reset_keeps_every_setting_outside_the_rear_view() {
        let chosen = CameraSettings {
            preset: CameraPreset::Front,
            camera_offset: [2.0, 0.5, 1.0],
            focus_offset: [-1.0, 0.0, 0.5],
            offset_scale: 2.0,
            fov: 30.0f32.to_radians(),
            track_focus_object: false,
            disable_constraints: true,
            ignore_sim_constraints: true,
            disable_wheel_zoom: true,
            click_avatar_keeps_camera: true,
            reset_on_movement: false,
            reset_on_teleport: false,
            smoothing: 40.0,
            dynamic_strength: 0.0,
            third_person_follow_joint: Some(CameraFollowJoint::Head),
            third_person_follow_intensity: 60,
            enable_mouselook: false,
            ..Default::default()
        };
        let mut reset = chosen.clone();
        reset.reset_view(&SavedViews::default());
        let defaults = CameraSettings::default();
        // the Rear view, as the Rear button gives it
        assert_eq!(reset.preset, CameraPreset::Rear);
        assert_eq!(reset.camera_offset, defaults.camera_offset);
        assert_eq!(reset.focus_offset, defaults.focus_offset);
        assert_eq!(reset.offset_scale, defaults.offset_scale);
        // the Viewing angle and the tracking survive
        assert_eq!(reset.fov, 30.0f32.to_radians());
        assert_ne!(reset.fov, defaults.fov);
        assert!(!reset.track_focus_object);
        // everything else as the user chose it
        let kept = CameraSettings {
            preset: reset.preset,
            camera_offset: reset.camera_offset,
            focus_offset: reset.focus_offset,
            offset_scale: reset.offset_scale,
            ..chosen.clone()
        };
        assert_eq!(reset, kept);
        assert!(reset.disable_constraints && reset.ignore_sim_constraints);
        assert_eq!(reset.third_person_follow_joint, Some(CameraFollowJoint::Head));
        // the same settings as the Rear button
        let mut rear_button = chosen.clone();
        rear_button.apply_view(CameraPreset::Rear, &SavedViews::default());
        assert_eq!(reset, rear_button);
    }

    /// A Rear view the user saved is the one the reset gives back, as
    /// switchToPreset loads the user's "Rear View" preset over the template.
    #[test]
    fn the_controls_reset_uses_the_saved_rear_view() {
        let mut camera = CameraSettings::default();
        let mut saved = SavedViews::default();
        let (cam, focus) = ([-2.5, 0.4, 1.2], [0.5, 0.0, 1.1]);
        assert!(camera.save_view(CameraPreset::Rear, cam, focus, &mut saved));
        camera.apply_view(CameraPreset::Side, &saved);
        camera.reset_view(&saved);
        assert_eq!(camera.preset, CameraPreset::Rear);
        assert_eq!(camera.camera_offset, cam);
        assert_eq!(camera.focus_offset, focus);
    }
}

#[cfg(test)]
mod smoothing_range_tests {
    use super::*;

    #[test]
    fn a_saved_smoothing_keeps_the_whole_range_and_only_the_range() {
        let saved = |smoothing| {
            CameraSettings {
                smoothing,
                ..Default::default()
            }
            .sanitized()
            .smoothing
        };
        assert_eq!(saved(300.0), 300.0);
        assert_eq!(saved(301.0), 300.0);
        assert_eq!(saved(-1.0), 0.0);
        assert_eq!(saved(f32::NAN), CameraSettings::default().smoothing);
        // the default stays the Legacy Viewer's
        assert_eq!(CameraSettings::default().smoothing, 1.0);
    }
}

#[cfg(test)]
mod lens_zoom_tests {
    use super::*;

    #[test]
    fn lens_steps_reset_and_respect_window_and_script_limits() {
        let wide = 16.0 / 9.0;
        let inside = zoom_lens(DEFAULT_FOV, Some(1.0 / 1.2), wide, None);
        assert!((inside - DEFAULT_FOV / 1.2).abs() < 1e-6);
        assert!((zoom_lens(inside, Some(1.2), wide, None) - DEFAULT_FOV).abs() < 1e-6);
        assert_eq!(zoom_lens(inside, None, wide, None), DEFAULT_FOV);
        assert_eq!(zoom_lens(0.001, Some(1.0), wide, None), 5.0f32.to_radians());
        assert_eq!(zoom_lens(10.0, Some(1.0), wide, None), 175.0f32.to_radians() / wide);
        assert_eq!(zoom_lens(0.001, Some(1.0), 0.5, None), 10.0f32.to_radians());
        assert_eq!(zoom_lens(DEFAULT_FOV, None, wide, Some((0.3, 0.7))), 0.7);
        let saved = CameraSettings {
            fov: 5.0f32.to_radians(),
            ..Default::default()
        };
        assert_eq!(saved.sanitized().fov, 5.0f32.to_radians());
    }
}

// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/llfloatersavecamerapreset.cpp,
//   newview/llfloatersavecamerapreset.h, newview/llpresetsmanager.cpp,
//   newview/llpresetsmanager.h
//     Copyright (C) 2010-2020, Linden Research, Inc.
//     originally LGPL 2.1 only
//     with changes by Jonathan Yap (STORM-2145, camera presets)
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Camera presets (issue #1164): a saved camera position grown into a
//! whole shot. The Legacy Viewer's camera presets (LLFloaterSaveCameraPreset,
//! LLPresetsManager::getControlNames, indra/newview, originally LGPL 2.1)
//! keep the camera and its focus in the avatar's frame; Aurora's also choose
//! what holds the camera (the avatar, a fixed place in the world, or an
//! object it follows) and may keep the photo mode's lens (focal length,
//! aperture and focus, exposure), its looks and the light (the local
//! environment and the time of day). Every part is optional: a preset can
//! hold only a look and a light, and leave the camera where it is.
//!
//! A preset is a `CameraShot` (`settings.rs`), so the positions saved before
//! stay presets anchored on the avatar. What the app captures and applies is
//! `app::camera_presets`.

use super::CameraShot;
use crate::dof::PhotoDof;
use crate::snapshot::looks::Layer;
use crate::snapshot::placed_lights::{LightTexture, PlacedLight, Stage, Stays};
use glam::{Quat, Vec3};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use uuid::Uuid;

/// What holds a preset's camera.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Anchor {
    /// The avatar: the shot's `camera_offset` and `focus_offset`, in its
    /// frame, wherever it goes (the Legacy Viewer's camera preset).
    Avatar,
    /// A fixed place: the camera and its focus in global metres (the
    /// region's corner plus the position in it), the same from any region.
    World { camera: [f64; 3], focus: [f64; 3] },
    /// An object (a linkset or an avatar): the camera and its focus in its
    /// frame; the camera follows it as it moves and turns (TrackFocusObject).
    Object {
        id: Uuid,
        name: String,
        camera: [f32; 3],
        focus: [f32; 3],
    },
}

/// The anchor chosen when a preset is saved.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AnchorKind {
    #[default]
    Avatar,
    World,
    Object,
}

impl Anchor {
    pub fn kind(&self) -> AnchorKind {
        match self {
            Anchor::Avatar => AnchorKind::Avatar,
            Anchor::World { .. } => AnchorKind::World,
            Anchor::Object { .. } => AnchorKind::Object,
        }
    }
}

/// The photo mode's lens. The field of view is the view's (the Legacy
/// Viewer's preset keeps CameraAngle); while the viewfinder is open it is
/// the photo's, given back when it closes. The exposure is the photo's
/// (`snapshot::light`): None, Preferences' own. The tilt is the camera's
/// roll in degrees (the viewfinder's, positive clockwise); a preset saved
/// before it was kept reads as level.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Lens {
    pub fov: f32,
    pub dof: PhotoDof,
    pub exposure: Option<f32>,
    #[serde(default)]
    pub tilt: f32,
}

/// The photo's looks (`snapshot::looks`): the stack and the settings of
/// the looks in it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Looks {
    pub layers: Vec<Layer>,
    pub settings: BTreeMap<String, Vec<f32>>,
}

/// The light: the local environment (`EnvSelector::saved_local`, in LLSD
/// notation; None, the shared one) and the time of day preset (0: none).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Light {
    pub environment: Option<String>,
    pub time_of_day: u8,
}

/// What a preset keeps, chosen when it is saved.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Include {
    /// The camera's position and what holds it; None: left out.
    pub anchor: Option<AnchorKind>,
    pub lens: bool,
    pub looks: bool,
    pub light: bool,
}

impl Default for Include {
    fn default() -> Self {
        Include {
            anchor: Some(AnchorKind::Avatar),
            lens: true,
            looks: true,
            light: true,
        }
    }
}

impl Include {
    /// Something to save.
    pub fn any(&self) -> bool {
        self.anchor.is_some() || self.lens || self.looks || self.light
    }
}

/// Only numbered quick views keep position roll. Ordinary avatar presets
/// level the camera (LLFloaterSaveCameraPreset); their optional photo lens
/// still applies its own tilt afterwards. Failed placement keeps current roll.
pub fn position_roll(shot: &CameraShot, placed: bool) -> Option<f32> {
    if placed && shot.quick_slot.is_some() && shot.anchor.is_some() {
        shot.roll
    } else {
        None
    }
}

/// Render-space `p` in global metres, the main region's corner at `origin`.
pub fn to_global(origin: (u32, u32), p: Vec3) -> [f64; 3] {
    [origin.0 as f64 + p.x as f64, origin.1 as f64 + p.y as f64, p.z as f64]
}

/// Global metres back in render space.
pub fn from_global(origin: (u32, u32), g: [f64; 3]) -> Vec3 {
    Vec3::new((g[0] - origin.0 as f64) as f32, (g[1] - origin.1 as f64) as f32, g[2] as f32)
}

/// `p` in the frame of an object at `position` turned by `rotation`.
pub fn into_frame(position: Vec3, rotation: Quat, p: Vec3) -> [f32; 3] {
    (rotation.inverse() * (p - position)).to_array()
}

/// A point of an object's frame back in render space.
pub fn out_of_frame(position: Vec3, rotation: Quat, local: [f32; 3]) -> Vec3 {
    position + rotation * Vec3::from(local)
}

/// How far a studio light may be from what its place is measured from (m):
/// the avatar or the object that holds a preset's camera, our avatar or the
/// podium for a light that stays with it. Wide of any place the camera
/// reaches from there (the highest skybox is 4,096 m up, the largest region
/// of OpenSimulator 8,192 m wide), and far under the grid's own metres, which
/// a damaged file may have there.
pub(crate) const HELD_REACH: f64 = 16_384.0;

/// What a preset's studio lights (`CameraShot::placed`) are placed in: what
/// holds its camera, so that they stay around the subject with it. Those of
/// the Avatar Studio, and those that follow our avatar, are kept as the
/// world's are, from where they shine: a preset is given back on either stage.
#[derive(Debug, Clone, Copy)]
pub enum LightFrame {
    /// A fixed place: global metres, as the world's lights themselves.
    World,
    /// The avatar or an object, in render space.
    Held { position: Vec3, rotation: Quat },
}

impl LightFrame {
    /// A light of `stage`, as the preset keeps it; None for one of the other
    /// stage. Whether it is kept on is not the picture's, but the light's.
    pub fn keep(&self, stage: &Stage, light: &PlacedLight) -> Option<PlacedLight> {
        let space = stage.space(light.stays)?;
        let kept = |p: [f64; 3]| match *self {
            LightFrame::World => space.world(p),
            LightFrame::Held { position, rotation } => into_frame(position, rotation, space.render(p)).map(f64::from),
        };
        Some(PlacedLight {
            keep: false,
            other_place: None,
            // (without an image of this PC, the spot comes back with its
            // round beam)
            texture: light.texture.filter(LightTexture::lasts),
            ..light.moved(self.turn().inverse() * space.turn(), kept)
        })
    }

    /// How far its axes are turned from the world's.
    fn turn(&self) -> Quat {
        match *self {
            LightFrame::World => Quat::IDENTITY,
            LightFrame::Held { rotation, .. } => rotation,
        }
    }

    /// A light the preset kept, back on `stage`: with our avatar if it
    /// followed it, else where the stage's own lights stay. `beams`: its
    /// angles are the frame's too (`CameraShot::placed_beams`).
    pub fn give(&self, stage: &Stage, light: &PlacedLight, beams: bool) -> Option<PlacedLight> {
        let stays = match light.stays {
            Stays::Avatar => Stays::Avatar,
            Stays::Place | Stays::Studio => stage.own(),
        };
        let space = stage.space(stays)?;
        let given = |p: [f64; 3]| match *self {
            LightFrame::World => space.store_world(p),
            LightFrame::Held { position, rotation } => space.store(out_of_frame(position, rotation, p.map(|v| v as f32))),
        };
        let light = if beams {
            light.moved(space.turn().inverse() * self.turn(), given)
        } else {
            PlacedLight {
                position: given(light.position),
                target: given(light.target),
                ..*light
            }
        };
        Some(PlacedLight {
            stays,
            keep: false,
            ..light
        })
    }
}

/// Save `shot` in `list`: quick views replace their slot; ordinary presets
/// replace their name. The two never overwrite each other by name.
pub fn store(list: &mut Vec<CameraShot>, shot: CameraShot) {
    match list.iter_mut().find(|s| match shot.quick_slot {
        Some(slot) => s.quick_slot == Some(slot),
        None => s.quick_slot.is_none() && s.name == shot.name,
    }) {
        Some(old) => *old = shot,
        None => list.push(shot),
    }
}

/// Keep only the looks' settings of the looks in `layers`.
pub fn looks_of(layers: &[Layer], settings: &BTreeMap<String, Vec<f32>>) -> Looks {
    Looks {
        layers: layers.to_vec(),
        settings: settings
            .iter()
            .filter(|(id, _)| layers.iter().any(|l| &l.id == *id))
            .map(|(id, v)| (id.clone(), v.clone()))
            .collect(),
    }
}

fn finite3<T: Copy + Into<f64>>(v: [T; 3]) -> bool {
    v.iter().all(|x| (*x).into().is_finite())
}

/// Presets read from a file: values in their ranges, a part that cannot be
/// used dropped (an anchor with a broken position, a light whose
/// environment does not parse).
pub fn sanitize(list: &mut Vec<CameraShot>) {
    list.retain(|s| !s.name.trim().is_empty());
    let mut slots = [false; 8];
    for shot in list {
        shot.quick_slot = shot.quick_slot.filter(|slot| {
            if let Some(seen) = slots.get_mut(usize::from(*slot)) {
                !std::mem::replace(seen, true)
            } else {
                false
            }
        });
        shot.roll = shot
            .roll
            .filter(|roll| roll.is_finite())
            .map(|roll| (roll + std::f32::consts::PI).rem_euclid(std::f32::consts::TAU) - std::f32::consts::PI);
        shot.quick_fov = shot
            .quick_fov
            .filter(|fov| fov.is_finite())
            .map(|fov| fov.clamp(5.0f32.to_radians(), 175.0f32.to_radians()));
        shot.quick_focus_object = shot.quick_focus_object.filter(|id| !id.is_nil() && shot.quick_slot.is_some());
        if !finite3(shot.camera_offset) || !finite3(shot.focus_offset) {
            shot.camera_offset = super::CameraSettings::default().camera_offset;
            shot.focus_offset = super::CameraSettings::default().focus_offset;
        }
        let broken = match &shot.anchor {
            Some(Anchor::World { camera, focus }) => !finite3(*camera) || !finite3(*focus),
            Some(Anchor::Object { id, camera, focus, .. }) => id.is_nil() || !finite3(*camera) || !finite3(*focus),
            Some(Anchor::Avatar) | None => false,
        };
        if broken {
            shot.anchor = None;
            // (their places were in its frame)
            shot.placed = None;
        }
        if let Some(lens) = &mut shot.lens {
            lens.fov = if lens.fov.is_finite() {
                lens.fov.clamp(5.0f32.to_radians(), 175.0f32.to_radians())
            } else {
                super::DEFAULT_FOV
            };
            lens.dof.sanitize();
            lens.exposure = lens
                .exposure
                .filter(|e| e.is_finite())
                .map(|e| e.clamp(*crate::snapshot::light::EXPOSURE.start(), *crate::snapshot::light::EXPOSURE.end()));
            let max = crate::snapshot::viewfinder::ROLL_MAX;
            lens.tilt = if lens.tilt.is_finite() { lens.tilt.clamp(-max, max) } else { 0.0 };
        }
        if let Some(looks) = &mut shot.looks {
            crate::snapshot::looks::sanitize(&mut looks.layers);
        }
        if let Some(light) = &mut shot.light {
            light.time_of_day = light.time_of_day.min(crate::world::env::TIME_OF_DAY_PRESETS);
            if light
                .environment
                .as_ref()
                .is_some_and(|e| aurora_llsd::from_notation(e.as_bytes()).map_or(true, |d| !d.is_map()))
            {
                shot.light = None;
            }
        }
        if let Some(placed) = &mut shot.placed {
            // global metres where what held the camera was a place, and its
            // anchor did not come back from a damaged file: nowhere near
            if !matches!(shot.anchor, Some(Anchor::World { .. })) {
                let near = |g: &[f64; 3]| g.iter().all(|v| v.abs() < HELD_REACH);
                placed.retain(|l| near(&l.position) && near(&l.target));
            }
            crate::snapshot::placed_lights::sanitize(placed);
        }
        if shot.placed.as_ref().is_none_or(Vec::is_empty) {
            shot.placed_only = None;
            shot.placed_beams = false;
        }
        if !shot.has_any() {
            shot.anchor = Some(Anchor::Avatar);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shot(name: &str) -> CameraShot {
        CameraShot::at_avatar(name.to_owned(), [-3.0, 0.0, 0.75], [1.0, 0.0, 1.0])
    }

    #[test]
    fn only_quick_views_restore_position_roll_after_successful_placement() {
        let mut shot = CameraShot::at_avatar("View".into(), [0.0; 3], [0.0; 3]);
        shot.roll = Some(0.4); // Older private builds also wrote this on ordinary presets.
        assert_eq!(position_roll(&shot, true), None);
        shot.quick_slot = Some(0);
        assert_eq!(position_roll(&shot, true), Some(0.4));
        assert_eq!(position_roll(&shot, false), None);
        shot.anchor = None;
        assert_eq!(position_roll(&shot, true), None);
        shot.anchor = Some(Anchor::World {
            camera: [1.0; 3],
            focus: [2.0; 3],
        });
        shot.roll = None;
        assert_eq!(position_roll(&shot, true), None);
    }

    #[test]
    fn positions_saved_before_presets_are_presets_on_the_avatar() {
        let old = r#"{"name":"Close up","camera_offset":[-1.0,0.0,0.5],"focus_offset":[0.5,0.0,0.8]}"#;
        let s: CameraShot = serde_json::from_str(old).unwrap();
        assert_eq!(s.anchor, Some(Anchor::Avatar));
        assert_eq!((s.quick_slot, s.roll), (None, None));
        assert_eq!(s.quick_fov, None);
        assert!(s.lens.is_none() && s.looks.is_none() && s.light.is_none());
        assert_eq!(s.camera_offset, [-1.0, 0.0, 0.5]);
    }

    #[test]
    fn a_preset_keeps_every_part_through_the_settings_file() {
        let mut s = shot("Product");
        s.roll = Some(0.4);
        s.quick_slot = Some(7);
        s.anchor = Some(Anchor::Object {
            id: Uuid::from_u128(7),
            name: "Chair".into(),
            camera: [2.0, 0.5, 1.0],
            focus: [0.0, 0.0, 0.4],
        });
        s.lens = Some(Lens {
            fov: 0.5,
            dof: PhotoDof::default(),
            exposure: Some(1.5),
            tilt: -12.5,
        });
        s.looks = Some(Looks {
            layers: vec![Layer::new("Sepia")],
            settings: BTreeMap::new(),
        });
        s.light = Some(Light {
            environment: None,
            time_of_day: 3,
        });
        let text = serde_json::to_string(&s).unwrap();
        let back: CameraShot = serde_json::from_str(&text).unwrap();
        assert_eq!(back, s);
    }

    /// Two studio lights around a subject, in global metres.
    fn lights(subject: [f64; 3]) -> Vec<PlacedLight> {
        let light = |slot: u8, offset: [f64; 3]| PlacedLight {
            slot,
            id: Uuid::from_u128(u128::from(slot) + 1),
            position: std::array::from_fn(|i| subject[i] + offset[i]),
            target: subject,
            ..Default::default()
        };
        vec![light(0, [-3.0, 0.5, 0.2]), light(1, [1.0, 2.0, 1.0])]
    }

    /// The world, our avatar at `avatar`.
    fn world(origin: (u32, u32), avatar: (Vec3, Quat)) -> Stage {
        Stage {
            origin,
            avatar,
            podium: None,
            near: avatar.0,
            range: 128.0,
        }
    }

    #[test]
    fn studio_lights_are_kept_and_older_presets_have_none() {
        let mut s = shot("Backlit");
        // (held by the avatar: metres from it)
        let mut placed = lights([0.2, 0.0, 0.8]);
        // (one of them takes light away)
        placed[1].brightness = -0.4;
        s.placed = Some(placed);
        let text = serde_json::to_string(&s).unwrap();
        let mut list = vec![serde_json::from_str::<CameraShot>(&text).unwrap()];
        sanitize(&mut list);
        assert_eq!(list[0], s);
        // saved before: the lights are left alone
        let old = r#"{"name":"Old","camera_offset":[-1.0,0.0,0.5],"focus_offset":[0.5,0.0,0.8],
            "light":{"environment":null,"time_of_day":3}}"#;
        assert_eq!(serde_json::from_str::<CameraShot>(old).unwrap().placed, None);
    }

    /// "Only studio lights" is part of the light of the picture: without it,
    /// the lamps of the place would be back in it.
    #[test]
    fn the_switch_is_kept_with_the_studio_lights() {
        for only in [true, false] {
            let mut s = shot("Backlit");
            s.placed = Some(lights([0.2, 0.0, 0.8]));
            s.placed_only = Some(only);
            let text = serde_json::to_string(&s).unwrap();
            let mut list = vec![serde_json::from_str::<CameraShot>(&text).unwrap()];
            sanitize(&mut list);
            assert_eq!(list[0].placed_only, Some(only));
        }
        // saved before the switch: it is left alone
        let mut before = shot("Before");
        before.placed = Some(lights([0.2, 0.0, 0.8]));
        let text = serde_json::to_string(&before).unwrap();
        assert!(!text.contains("placed_only"));
        assert_eq!(serde_json::from_str::<CameraShot>(&text).unwrap().placed_only, None);
        // and it does not outlive the lights it came with: none, or all of
        // them broken
        let nowhere = PlacedLight {
            position: [f64::NAN; 3],
            ..Default::default()
        };
        for placed in [None, Some(Vec::new()), Some(vec![nowhere])] {
            let mut s = shot("Broken");
            (s.placed, s.placed_only) = (placed, Some(true));
            let mut list = vec![s];
            sanitize(&mut list);
            assert_eq!(list[0].placed_only, None);
        }
    }

    /// Saved on the avatar, the lights are found again around it wherever it
    /// went and whichever way it turned.
    #[test]
    fn studio_lights_follow_what_holds_the_camera() {
        let origin = (256_000, 256_000);
        let world = world(origin, (Vec3::ZERO, Quat::IDENTITY));
        let held = |position: Vec3, yaw: f32| LightFrame::Held {
            position,
            rotation: Quat::from_rotation_z(yaw),
        };
        let again = |from: LightFrame, to: LightFrame, l: &PlacedLight| {
            let kept = from.keep(&world, l).expect("a light of the world");
            to.give(&world, &kept, true).expect("back in the world")
        };
        let (here, there) = (Vec3::new(128.0, 128.0, 25.0), Vec3::new(20.0, 200.0, 60.0));
        let placed = lights(to_global(origin, here));
        let quarter = std::f32::consts::FRAC_PI_2;
        for l in &placed {
            let back = again(held(here, 0.4), held(here, 0.4), l);
            let moved = again(held(here, 0.0), held(there, quarter), l);
            for (from, back, moved) in [(l.position, back.position, moved.position), (l.target, back.target, moved.target)] {
                let [from, back, moved] = [from, back, moved].map(|g| from_global(origin, g));
                assert!(from.distance(back) < 1e-3, "{from} {back}");
                let turned = there + Quat::from_rotation_z(quarter) * (from - here);
                assert!(turned.distance(moved) < 1e-3, "{turned} {moved}");
            }
            assert_eq!(again(LightFrame::World, LightFrame::World, l), *l);
        }
    }

    /// A spot goes with what holds the camera as if it were fixed to it: a
    /// vehicle that leans, a seat, our avatar whichever way it is turned. Its
    /// beam and its texture turn with it, whatever the light is measured from.
    #[test]
    fn a_studio_spot_leans_with_what_holds_the_camera() {
        let origin = (256_000, 256_000);
        let at = Vec3::new(128.0, 128.0, 25.0);
        let level = Quat::from_rotation_z(0.4);
        let leans = Quat::from_euler(glam::EulerRot::ZYX, 0.7, 1.1, -0.9);
        let stood = Quat::from_rotation_x(std::f32::consts::FRAC_PI_2);
        let held = |rotation: Quat| LightFrame::Held { position: at, rotation };
        let shines = |stage: &Stage, l: &PlacedLight| {
            let light = l.frame_light(&stage.space(l.stays).unwrap(), 0, None).unwrap().light;
            let projector = light.projector.unwrap();
            [projector.direction, projector.up]
        };
        let frames = [
            (held(level), held(level), Quat::IDENTITY),
            (held(stood), held(stood), Quat::IDENTITY),
            (held(level), held(leans), leans * level.inverse()),
            (held(leans), held(stood), stood * leans.inverse()),
            (LightFrame::World, LightFrame::World, Quat::IDENTITY),
        ];
        // (on the side, turned from its subject, and straight above it)
        let spots = [
            ([-3.0, 0.5, 0.2], (0.0, 0.0)),
            ([1.0, 2.0, 1.0], (20.0, -35.0)),
            ([0.0, 0.0, 3.0], (0.0, 0.0)),
        ];
        for (then, now) in [(level, level), (leans, level), (level, stood)] {
            let (then, now) = (world(origin, (at, then)), world(origin, (at, now)));
            for ((offset, (tilt, turn)), stays) in spots.into_iter().zip([Stays::Place, Stays::Avatar, Stays::Place]) {
                let space = then.space(stays).unwrap();
                let l = PlacedLight {
                    kind: crate::snapshot::placed_lights::Kind::Spot,
                    stays,
                    position: space.store(at + Vec3::from(offset)),
                    target: space.store(at),
                    tilt,
                    turn,
                    roll: 40.0,
                    ..Default::default()
                };
                for (from, to, turned) in frames {
                    let kept = from.keep(&then, &l).unwrap();
                    let back = to.give(&now, &kept, true).unwrap();
                    let (before, after) = (shines(&then, &l).map(|v| turned * v), shines(&now, &back));
                    let same = before.iter().zip(&after).all(|(b, a)| b.distance(*a) < 3e-3);
                    assert!(same, "{from:?} {to:?} {l:?}: {before:?} {after:?}");
                }
            }
        }
    }

    /// A preset of the first betas has the angles of its lights from the
    /// world's level: they are given back as they are.
    #[test]
    fn the_beams_of_an_older_preset_are_as_they_were() {
        let old = r#"{"name":"Old","camera_offset":[-1.0,0.0,0.5],"focus_offset":[0.5,0.0,0.8],
            "placed":[{"slot":0,"kind":"Spot","position":[1.0,2.0,1.0],"target":[0.0,0.0,0.0],"tilt":20.0,"turn":-35.0,"roll":40.0}]}"#;
        let mut list = vec![serde_json::from_str::<CameraShot>(old).unwrap()];
        sanitize(&mut list);
        assert!(!list[0].placed_beams);
        let light = list[0].placed.as_ref().unwrap()[0];
        let stage = world((0, 0), (Vec3::ZERO, Quat::IDENTITY));
        let leaning = LightFrame::Held {
            position: Vec3::ZERO,
            rotation: Quat::from_rotation_x(1.2),
        };
        let given = leaning.give(&stage, &light, list[0].placed_beams).unwrap();
        assert_eq!((given.tilt, given.turn, given.roll), (20.0, -35.0, 40.0));
        // a preset saved from now on says how its own are measured
        let mut s = shot("New");
        (s.placed, s.placed_beams) = (Some(lights([0.2, 0.0, 0.8])), true);
        let text = serde_json::to_string(&s).unwrap();
        let mut list = vec![serde_json::from_str::<CameraShot>(&text).unwrap()];
        sanitize(&mut list);
        assert!(list[0].placed_beams);
        // and it does not outlive them
        list[0].placed = None;
        sanitize(&mut list);
        assert!(!list[0].placed_beams);
    }

    /// A preset saved in the Avatar Studio's photo mode is given back in the
    /// world, and one of the world in the Studio: around the avatar, or where
    /// it was for a place.
    #[test]
    fn studio_lights_of_the_avatar_studio_are_kept_as_the_worlds() {
        let origin = (256_000, 256_000);
        let avatar = (Vec3::new(20.0, 200.0, 61.0), Quat::from_rotation_z(1.1));
        let world = world(origin, avatar);
        let podium = Stage {
            podium: Some((Vec3::new(20.0, 200.0, 60.0), 1.1)),
            ..world
        };
        let render = |stage: &Stage, l: &PlacedLight, p: [f64; 3]| stage.space(l.stays).expect("on the stage").render(p);
        let at = |yaw: f32| LightFrame::Held {
            position: Vec3::new(20.0, 200.0, 61.0),
            rotation: Quat::from_rotation_z(yaw),
        };
        for (stays, in_world) in [(Stays::Studio, Stays::Place), (Stays::Avatar, Stays::Avatar)] {
            let subject = podium.space(stays).expect("on the stage").store(Vec3::new(20.2, 200.0, 61.6));
            for l in lights(subject) {
                let l = PlacedLight { stays, keep: true, ..l };
                for frame in [LightFrame::World, at(0.3)] {
                    let kept = frame.keep(&podium, &l).expect("a light of the stage");
                    let (there, back) = (frame.give(&world, &kept, true).unwrap(), frame.give(&podium, &kept, true).unwrap());
                    assert_eq!((there.stays, back.stays, there.id), (in_world, stays, l.id));
                    assert!(!kept.keep && !there.keep && !back.keep, "kept on by the user alone");
                    for (from, there_at, back_at) in [(l.position, there.position, back.position), (l.target, there.target, back.target)] {
                        let from = render(&podium, &l, from);
                        assert!(from.distance(render(&world, &there, there_at)) < 1e-2, "{frame:?}: {from}");
                        assert!(from.distance(render(&podium, &back, back_at)) < 1e-2, "{frame:?}: {from}");
                    }
                }
            }
        }
        // the lights of the stage that is not on screen are not the picture's
        assert!(LightFrame::World.keep(&podium, &lights([256_128.0, 256_128.0, 25.0])[0]).is_none());
    }

    /// A preset keeps the inventory item of a spot's texture, not an image of
    /// this PC, and says nothing of the asset.
    #[test]
    fn a_kept_studio_light_has_the_item_of_its_texture() {
        let item = LightTexture::Item(uuid::Uuid::from_u128(7));
        let gobo = LightTexture::Gobo(crate::snapshot::gobos::Gobo::Window);
        let mut light = lights([256_128.0, 256_128.0, 25.0])[0];
        for (texture, kept) in [
            (Some(item), Some(item)),
            (Some(gobo), Some(gobo)),
            (Some(LightTexture::Local(uuid::Uuid::from_u128(8))), None),
        ] {
            light.texture = texture;
            (light.roll, light.blur) = (30.0, 0.5);
            let world = world((0, 0), (Vec3::ZERO, Quat::IDENTITY));
            let saved = LightFrame::World.keep(&world, &light).unwrap();
            let back = LightFrame::World.give(&world, &saved, true).unwrap();
            assert_eq!((back.texture, back.roll, back.blur), (kept, 30.0, 0.5));
        }
    }

    /// The lights of a place are in the grid's metres: read as if around the
    /// avatar, they would shine 256 km away, in the place of those there are.
    #[test]
    fn studio_lights_go_with_the_anchor_they_were_placed_in() {
        let place = lights([256_128.0, 256_128.0, 25.0]);
        let mut broken = shot("Broken place");
        broken.anchor = Some(Anchor::World {
            camera: [f64::NAN, 0.0, 0.0],
            focus: [0.0; 3],
        });
        broken.lens = Some(Lens {
            fov: 1.0,
            dof: PhotoDof::default(),
            exposure: None,
            tilt: 0.0,
        });
        broken.placed = Some(place.clone());
        // its anchor not read back at all: the avatar, by default
        let mut lost = shot("Lost place");
        lost.placed = Some(place.clone());
        let mut sound = shot("Place");
        sound.anchor = Some(Anchor::World {
            camera: [256_120.0, 256_128.0, 25.0],
            focus: [256_128.0, 256_128.0, 25.0],
        });
        sound.placed = Some(place.clone());
        let mut list = vec![broken, lost, sound];
        sanitize(&mut list);
        assert_eq!(list[0].placed, None);
        assert_eq!(list[1].placed.as_ref().map(Vec::len), Some(0));
        assert_eq!(list[2].placed, Some(place));
    }

    #[test]
    fn a_broken_sky_and_broken_studio_lights_do_not_take_each_other_away() {
        let mut sky = shot("Broken sky");
        sky.light = Some(Light {
            environment: Some("not llsd {".into()),
            time_of_day: 2,
        });
        sky.placed = Some(lights([10.0, 10.0, 25.0]));
        let mut broken = shot("Broken lights");
        broken.light = Some(Light {
            environment: None,
            time_of_day: 2,
        });
        broken.placed = Some(vec![PlacedLight {
            position: [f64::NAN; 3],
            ..Default::default()
        }]);
        let mut list = vec![sky, broken];
        sanitize(&mut list);
        assert!(list[0].light.is_none());
        assert_eq!(list[0].placed.as_ref().map(Vec::len), Some(2));
        assert!(list[1].light.is_some());
        assert_eq!(list[1].placed.as_ref().map(Vec::len), Some(0));
    }

    #[test]
    fn a_preset_without_a_position_reads_back_without_one() {
        let mut s = shot("Look only");
        s.anchor = None;
        s.light = Some(Light {
            environment: None,
            time_of_day: 0,
        });
        let back: CameraShot = serde_json::from_str(&serde_json::to_string(&s).unwrap()).unwrap();
        assert_eq!(back.anchor, None);
    }

    #[test]
    fn global_positions_hold_across_regions() {
        let p = Vec3::new(12.5, 200.25, 31.0);
        let g = to_global((256_000, 512_256), p);
        assert_eq!(g, [256_012.5, 512_456.25, 31.0]);
        // seen from the region to the east, the same place is 256 m west
        let east = from_global((256_256, 512_256), g);
        assert!((east - Vec3::new(12.5 - 256.0, 200.25, 31.0)).length() < 1e-3);
        assert!((from_global((256_000, 512_256), g) - p).length() < 1e-3);
    }

    #[test]
    fn an_object_frame_follows_the_object() {
        let at = Vec3::new(10.0, 20.0, 5.0);
        let turned = Quat::from_rotation_z(std::f32::consts::FRAC_PI_2);
        let camera = Vec3::new(10.0, 23.0, 6.0);
        let local = into_frame(at, turned, camera);
        assert!((Vec3::from(local) - Vec3::new(3.0, 0.0, 1.0)).length() < 1e-4);
        assert!((out_of_frame(at, turned, local) - camera).length() < 1e-4);
        // the object moved and turned back: the camera goes with it
        let moved = out_of_frame(Vec3::new(50.0, 0.0, 5.0), Quat::IDENTITY, local);
        assert!((moved - Vec3::new(53.0, 0.0, 6.0)).length() < 1e-4);
    }

    #[test]
    fn quick_slots_replace_by_slot_without_overwriting_same_named_presets() {
        let mut list = vec![shot("Portrait")];
        for slot in 0..8 {
            let mut s = shot("Portrait");
            s.quick_slot = Some(slot);
            s.quick_fov = Some(0.3 + f32::from(slot) * 0.1);
            store(&mut list, s);
        }
        let mut replacement = shot("Renamed");
        replacement.quick_slot = Some(3);
        replacement.roll = Some(-0.7);
        replacement.quick_fov = Some(0.45);
        store(&mut list, replacement);
        store(&mut list, shot("Portrait"));
        assert_eq!(list.len(), 9);
        assert_eq!(list[0].quick_slot, None);
        assert_eq!(list[4].name, "Renamed");
        assert_eq!(list[4].roll, Some(-0.7));
        assert_eq!(list[4].quick_fov, Some(0.45));
        list.remove(1);
        assert_eq!(list.iter().find(|s| s.quick_slot == Some(3)).unwrap().name, "Renamed");
        let back: Vec<CameraShot> = serde_json::from_str(&serde_json::to_string(&list).unwrap()).unwrap();
        assert_eq!(back, list);
    }

    #[test]
    fn corrupt_slot_metadata_and_nonfinite_roll_do_not_break_named_presets() {
        let mut list = vec![shot("A"), shot("B"), shot("C")];
        list[0].quick_slot = Some(7);
        list[0].roll = Some(3.0 * std::f32::consts::PI);
        list[0].quick_fov = Some(0.0);
        list[1].quick_slot = Some(7);
        list[1].roll = Some(f32::NAN);
        list[1].quick_fov = Some(f32::NAN);
        list[2].quick_slot = Some(255);
        list[2].quick_fov = Some(100.0);
        sanitize(&mut list);
        assert_eq!(list.len(), 3);
        assert_eq!(list[0].quick_slot, Some(7));
        assert!(list[0].roll.unwrap().abs() <= std::f32::consts::PI);
        assert_eq!((list[1].quick_slot, list[1].roll), (None, None));
        assert_eq!(list[2].quick_slot, None);
        assert_eq!(list[0].quick_fov, Some(5.0f32.to_radians()));
        assert_eq!(list[1].quick_fov, None);
        assert_eq!(list[2].quick_fov, Some(175.0f32.to_radians()));
    }

    #[test]
    fn saving_a_known_name_replaces_it_in_place() {
        let mut list = vec![shot("A"), shot("B")];
        let mut b = shot("B");
        b.camera_offset = [1.0, 2.0, 3.0];
        store(&mut list, b.clone());
        store(&mut list, shot("C"));
        assert_eq!(list.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(), ["A", "B", "C"]);
        assert_eq!(list[1], b);
    }

    #[test]
    fn a_preset_keeps_only_the_settings_of_its_looks() {
        let mut settings = BTreeMap::new();
        settings.insert("aurora:film".to_owned(), vec![0.5]);
        settings.insert("aurora:vignette".to_owned(), vec![0.2]);
        let looks = looks_of(&[Layer::new("aurora:film")], &settings);
        assert_eq!(looks.settings.keys().collect::<Vec<_>>(), ["aurora:film"]);
    }

    #[test]
    fn broken_parts_of_an_edited_file_are_dropped() {
        let mut bad = shot("Bad");
        bad.anchor = Some(Anchor::World {
            camera: [f64::NAN, 0.0, 0.0],
            focus: [0.0; 3],
        });
        bad.lens = Some(Lens {
            fov: 40.0,
            dof: PhotoDof::default(),
            exposure: Some(f32::INFINITY),
            tilt: f32::NAN,
        });
        bad.light = Some(Light {
            environment: Some("not llsd {".into()),
            time_of_day: 99,
        });
        let mut list = vec![bad, shot("  ")];
        sanitize(&mut list);
        assert_eq!(list.len(), 1, "a preset without a name goes");
        let s = &list[0];
        // nothing left to hold the camera but the lens: no anchor
        assert_eq!(s.anchor, None);
        let lens = s.lens.as_ref().unwrap();
        assert_eq!(lens.fov, 175.0f32.to_radians());
        assert_eq!(lens.exposure, None);
        assert_eq!(lens.tilt, 0.0, "a broken tilt is level");
        assert!(s.light.is_none());
    }

    #[test]
    fn a_lens_saved_before_the_tilt_reads_level_and_a_tilt_stays_in_range() {
        let old = r#"{"name":"Portrait","camera_offset":[-1.0,0.0,0.5],"focus_offset":[0.5,0.0,0.8],
            "lens":{"fov":0.6,"dof":{},"exposure":null}}"#;
        let mut list = vec![serde_json::from_str::<CameraShot>(old).unwrap()];
        assert_eq!(list[0].lens.as_ref().unwrap().tilt, 0.0);
        list[0].lens.as_mut().unwrap().tilt = 500.0;
        sanitize(&mut list);
        assert_eq!(list[0].lens.as_ref().unwrap().tilt, crate::snapshot::viewfinder::ROLL_MAX);
    }

    #[test]
    fn a_preset_left_with_nothing_falls_back_to_its_avatar_position() {
        let mut s = shot("Empty");
        s.anchor = Some(Anchor::Object {
            id: Uuid::nil(),
            name: String::new(),
            camera: [0.0; 3],
            focus: [0.0; 3],
        });
        let mut list = vec![s];
        sanitize(&mut list);
        assert_eq!(list[0].anchor, Some(Anchor::Avatar));
    }

    #[test]
    fn a_saved_local_environment_survives_the_notation() {
        let env = aurora_llsd::llsd_map! { "sky_id" => Uuid::from_u128(42) };
        let mut s = shot("Sunset");
        s.light = Some(Light {
            environment: Some(aurora_llsd::to_notation(&env)),
            time_of_day: 0,
        });
        let mut list = vec![s];
        sanitize(&mut list);
        let text = list[0].light.as_ref().and_then(|l| l.environment.clone()).unwrap();
        let back = aurora_llsd::from_notation(text.as_bytes()).unwrap();
        assert_eq!(back["sky_id"].as_uuid(), Uuid::from_u128(42));
    }
}

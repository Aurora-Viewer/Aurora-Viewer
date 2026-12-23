// Ported from MCD Next (MCDSLCore/include/mcdsl/appearance.h, MCDSLCore/src/appearance.cpp,
// MCDUnreal/Source/MCDNext/MCDAppearance.cpp),
// Copyright (C) 2026 novamcdowell (McDowells), contributed by the author under GPL-3.0-or-later.

//! The Shape Studio's logic, the Aurora style of the shape editor
//! (`Settings::classic_shape_editor` off): Firestorm's nine categories with
//! their region pictograms, the slider values 0..100, the search over every
//! slider, the edit history (undo / redo, revert, reset of a category, hold
//! to compare), the camera framing of each category and its glide without
//! overshoot, and the timing of the region's glow. The window itself is
//! `ui/shape_studio`; the draft, the rights and the save are the shape
//! editor's own (`shape_editor::State`), shared with the Legacy style.

use super::{Draft, catalog::Param};
use crate::scene::shape::ShapeParams;
use glam::Vec3;
use std::collections::BTreeMap;

// ---------------------------------------------------------------- regions

/// Where a slider acts: its pictogram and where the avatar glows
/// (MCD `appearance::Region`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Region {
    Head,
    Brow,
    Eyes,
    Ears,
    Nose,
    Mouth,
    Chin,
    Cheeks,
    Jaw,
    Neck,
    Height,
    Thick,
    Shoulders,
    Chest,
    Belly,
    Arms,
    Hands,
    Hips,
    Butt,
    Legs,
    Knees,
    Feet,
}

/// A region's place on the body: up to two joints (left / right pairs) and
/// the radius of the glow around each, in metres (MCD `RegionSpot`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spot {
    pub joints: [Option<&'static str>; 2],
    pub radius: f32,
}

impl Region {
    #[cfg(test)]
    pub const ALL: [Region; 22] = [
        Region::Head,
        Region::Brow,
        Region::Eyes,
        Region::Ears,
        Region::Nose,
        Region::Mouth,
        Region::Chin,
        Region::Cheeks,
        Region::Jaw,
        Region::Neck,
        Region::Height,
        Region::Thick,
        Region::Shoulders,
        Region::Chest,
        Region::Belly,
        Region::Arms,
        Region::Hands,
        Region::Hips,
        Region::Butt,
        Region::Legs,
        Region::Knees,
        Region::Feet,
    ];

    /// MCD `toString(Region)`: the search finds a slider by its region too.
    pub fn name(self) -> &'static str {
        match self {
            Region::Head => "head",
            Region::Brow => "brow",
            Region::Eyes => "eyes",
            Region::Ears => "ears",
            Region::Nose => "nose",
            Region::Mouth => "mouth",
            Region::Chin => "chin",
            Region::Cheeks => "cheeks",
            Region::Jaw => "jaw",
            Region::Neck => "neck",
            Region::Height => "height",
            Region::Thick => "thick",
            Region::Shoulders => "shoulders",
            Region::Chest => "chest",
            Region::Belly => "belly",
            Region::Arms => "arms",
            Region::Hands => "hands",
            Region::Hips => "hips",
            Region::Butt => "butt",
            Region::Legs => "legs",
            Region::Knees => "knees",
            Region::Feet => "feet",
        }
    }

    /// The face's regions draw over the head silhouette, the others over
    /// the body's (MCD `IsFaceRegion`).
    pub fn face(self) -> bool {
        (self as u8) <= (Region::Neck as u8)
    }

    /// MCD `regionSpot`: the Bento face joints and the collision volumes
    /// where they exist (they sit on the surface the user looks at), else
    /// the body joints.
    pub fn spot(self) -> Spot {
        let one = |j: &'static str, radius| Spot {
            joints: [Some(j), None],
            radius,
        };
        let two = |a: &'static str, b: &'static str, radius| Spot {
            joints: [Some(a), Some(b)],
            radius,
        };
        match self {
            Region::Head => one("mHead", 0.15),
            Region::Brow => one("mFaceForeheadCenter", 0.06),
            Region::Eyes => two("mEyeLeft", "mEyeRight", 0.03),
            Region::Ears => two("mFaceEar1Left", "mFaceEar1Right", 0.035),
            Region::Nose => one("mFaceNoseBase", 0.035),
            Region::Mouth => one("mFaceLipLowerCenter", 0.04),
            Region::Chin => one("mFaceChin", 0.04),
            Region::Cheeks => two("mFaceCheekUpperLeft", "mFaceCheekUpperRight", 0.035),
            Region::Jaw => one("mFaceJaw", 0.07),
            Region::Neck => one("mNeck", 0.07),
            Region::Height => one("mTorso", 0.55),
            Region::Thick => one("mTorso", 0.30),
            Region::Shoulders => two("mShoulderLeft", "mShoulderRight", 0.08),
            Region::Chest => two("LEFT_PEC", "RIGHT_PEC", 0.08),
            Region::Belly => one("BELLY", 0.14),
            Region::Arms => two("mElbowLeft", "mElbowRight", 0.13),
            Region::Hands => two("mWristLeft", "mWristRight", 0.07),
            Region::Hips => two("mHipLeft", "mHipRight", 0.11),
            Region::Butt => one("BUTT", 0.14),
            Region::Legs => two("mKneeLeft", "mKneeRight", 0.20),
            Region::Knees => two("mKneeLeft", "mKneeRight", 0.07),
            Region::Feet => two("mFootLeft", "mFootRight", 0.08),
        }
    }
}

// ---------------------------------------------------------------- camera

/// What the camera frames (MCD `CamTarget`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CamTarget {
    Full,
    Upper,
    Face,
    Eyes,
    Ears,
    Nose,
    Mouth,
    Chin,
    Torso,
    Legs,
}

/// MCD `CamFrame`: the point looked at, the height the picture shows and
/// the side the camera looks from.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CamFrame {
    /// The joint looked at; None: the middle of the body (head to feet).
    pub joint: Option<&'static str>,
    /// Metres above the joint.
    pub up: f32,
    /// Metres the picture shows from top to bottom; 0: the body's height
    /// × 1.3.
    pub frame_height: f32,
    /// Around the avatar: 0 in front of it, + towards its left side.
    pub azimuth_deg: f32,
    /// The eye above (+) the target.
    pub elevation_deg: f32,
}

impl CamTarget {
    /// MCD `camFrame`: each region framed by a picture height instead of
    /// a fixed offset, so the distance follows the avatar's size.
    pub fn frame(self) -> CamFrame {
        let f = |joint: Option<&'static str>, up, frame_height, azimuth_deg, elevation_deg| CamFrame {
            joint,
            up,
            frame_height,
            azimuth_deg,
            elevation_deg,
        };
        match self {
            CamTarget::Full => f(None, 0.0, 0.0, 0.0, 5.0),
            // (the chest views aim 0.1 m over the chest joint, not MCD's 0.05
            // and 0: the head stays clear of the camera lock)
            CamTarget::Upper => f(Some("mChest"), 0.1, 0.95, 0.0, 5.0),
            CamTarget::Face => f(Some("mHead"), 0.08, 0.42, 0.0, 3.0),
            CamTarget::Eyes => f(Some("mHead"), 0.10, 0.24, 0.0, 2.0),
            CamTarget::Ears => f(Some("mHead"), 0.08, 0.36, 50.0, 3.0),
            CamTarget::Nose => f(Some("mHead"), 0.06, 0.30, 0.0, 2.0),
            CamTarget::Mouth => f(Some("mHead"), 0.02, 0.30, 0.0, 2.0),
            CamTarget::Chin => f(Some("mHead"), -0.01, 0.34, 0.0, 0.0),
            CamTarget::Torso => f(Some("mChest"), 0.1, 0.95, 0.0, 4.0),
            CamTarget::Legs => f(Some("mPelvis"), -0.45, 1.25, 0.0, 0.0),
        }
    }

    /// MCD `TargetFov`: a longer lens than the normal camera, no wide-angle
    /// distortion, the face like a portrait. Horizontal degrees.
    pub fn lens_deg(self) -> f32 {
        match self {
            CamTarget::Face | CamTarget::Eyes | CamTarget::Nose | CamTarget::Mouth | CamTarget::Chin | CamTarget::Ears => 24.0,
            CamTarget::Upper | CamTarget::Torso => 32.0,
            CamTarget::Legs => 34.0,
            CamTarget::Full => 38.0,
        }
    }
}

/// MCD `frameCamera`: eye and focus for a target point, the body's facing
/// (radians, 0 along +X) and the view. The distance follows from the frame
/// height and the vertical field of view, so tall and small avatars are
/// framed alike. `screen_shift` moves the avatar sideways on screen (a
/// fraction of the half width, + to the right: room for the panel on the
/// left); `hfov` is the horizontal field of view.
#[allow(clippy::too_many_arguments)]
pub fn frame_camera(
    f: &CamFrame,
    target: Vec3,
    body_yaw: f32,
    body_height: f32,
    vfov: f32,
    hfov: f32,
    screen_shift: f32,
    orbit_deg: f32,
) -> (Vec3, Vec3) {
    let fh = if f.frame_height > 0.0 {
        f.frame_height
    } else {
        body_height.max(0.5) * 1.3
    };
    let half_v = (vfov * 0.5).max(0.05);
    let dist = fh * 0.5 / half_v.tan();
    let az = body_yaw + (f.azimuth_deg + orbit_deg).to_radians();
    let el = f.elevation_deg.to_radians();
    let to_eye = Vec3::new(az.cos() * el.cos(), az.sin() * el.cos(), el.sin());
    let mut eye = target + to_eye * dist;
    let mut focus = target;
    // view right = view × up; moving eye and focus to the left puts the
    // avatar to the right on screen
    let view = focus - eye;
    let right = Vec3::new(view.y, -view.x, 0.0);
    let len = right.length();
    if len > 1e-5 && screen_shift != 0.0 {
        let half_w = dist * (hfov * 0.5).max(0.05).tan();
        let off = right / len * (-screen_shift * half_w);
        eye += off;
        focus += off;
    }
    (eye, focus)
}

/// MCD `WidenedFov`: the same picture from closer is a wider lens
/// (tan(fov / 2) grows like 1 / distance), opened at most to 48°; closer
/// than that the picture gets tighter instead (`tightening`). Degrees.
pub fn widened_fov(deg: f32, dist_scale: f32) -> f32 {
    if dist_scale >= 0.999 {
        return deg;
    }
    let wide = (2.0 * ((deg.to_radians() * 0.5).tan() / dist_scale.max(0.2)).atan()).to_degrees();
    deg.max(48.0).min(wide)
}

/// How much tighter the picture gets when the lens could not open enough
/// for the camera's nearer place (1: not at all).
pub fn tightening(deg: f32, dist_scale: f32) -> f32 {
    let wide = widened_fov(deg, dist_scale).to_radians();
    let t = dist_scale * (wide * 0.5).tan() / (deg.to_radians() * 0.5).tan().max(1e-3);
    if t < 0.999 { t.max(0.2) } else { 1.0 }
}

/// The sides MCD's wall check tries, in order, when the wanted view is
/// blocked (degrees around the avatar).
pub const FREE_SIDES: [f32; 8] = [35.0, -35.0, 70.0, -70.0, 105.0, -105.0, 140.0, -140.0];

/// MCD's screen shift: the avatar in the middle of the free area, between
/// the panel on the left (`left` points) and the camera pill on the right.
pub fn screen_shift(width: f32, left: f32, right: f32) -> f32 {
    if width <= 1.0 {
        return 0.0;
    }
    ((left + (width - right)) * 0.5 - width * 0.5) / (width * 0.5)
}

/// Room for the Studio's bars over and under the picture, for the views that
/// fill it (the whole body, the trunk, the legs): the factor the framed
/// height grows by, and how far the avatar moves up, as a share of that
/// height. `top` and `bottom` are the shares of the screen's height the bars
/// take. A face has room around it and keeps MCD's framing; the zoom crosses
/// from one to the other smoothly.
pub fn clear_of_bars(frame_height: f32, top: f32, bottom: f32) -> (f32, f32) {
    let fills = ((frame_height - 0.6) / 0.3).clamp(0.0, 1.0);
    let clear = (1.0 - top - bottom).clamp(0.6, 1.0);
    (1.0 + fills * (1.0 / clear - 1.0), fills * ((bottom - top) * 0.5).clamp(-0.2, 0.2))
}

/// MCD `CameraGlide`: a critically damped follow, the camera glides to a
/// new target and never goes past it.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CameraGlide {
    pub eye: Vec3,
    pub focus: Vec3,
    eye_vel: Vec3,
    focus_vel: Vec3,
    pub valid: bool,
}

impl CameraGlide {
    pub fn reset(&mut self, eye: Vec3, focus: Vec3) {
        *self = CameraGlide {
            eye,
            focus,
            eye_vel: Vec3::ZERO,
            focus_vel: Vec3::ZERO,
            valid: true,
        };
    }

    /// The "smooth damp" form of a critically damped spring.
    pub fn step(&mut self, eye: Vec3, focus: Vec3, dt: f32, smooth_time: f32) {
        if !self.valid {
            self.reset(eye, focus);
            return;
        }
        let omega = 2.0 / smooth_time.max(0.01);
        let x = omega * dt.max(0.0);
        let e = 1.0 / (1.0 + x + 0.48 * x * x + 0.235 * x * x * x);
        let damp = |cur: Vec3, target: Vec3, vel: &mut Vec3| {
            let change = cur - target;
            let temp = (*vel + omega * change) * dt;
            *vel = (*vel - omega * temp) * e;
            let next = target + (change + temp) * e;
            // the target moved to just ahead of a fast glide (another
            // category): stop on it rather than carry past
            if change.dot(next - target) < 0.0 {
                *vel = Vec3::ZERO;
                return target;
            }
            next
        };
        self.eye = damp(self.eye, eye, &mut self.eye_vel);
        self.focus = damp(self.focus, focus, &mut self.focus_vel);
    }

    /// Close enough to stop (the glide back of Done).
    pub fn arrived(&self, eye: Vec3, focus: Vec3) -> bool {
        self.eye.distance(eye) < 0.02 && self.focus.distance(focus) < 0.02
    }
}

// ---------------------------------------------------------------- catalogue

/// The nine Linden panels, as Firestorm shows them (MCD Next split Torso
/// and Legs into Neck, Torso, Arms, Hips and Legs; its author chose
/// Firestorm's grouping for Aurora: neck and arms are in Torso, the hips
/// and the butt in Legs).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Cat {
    Body,
    Head,
    Eyes,
    Ears,
    Nose,
    Mouth,
    Chin,
    Torso,
    Legs,
}

impl Cat {
    pub const ALL: [Cat; 9] = [
        Cat::Body,
        Cat::Head,
        Cat::Eyes,
        Cat::Ears,
        Cat::Nose,
        Cat::Mouth,
        Cat::Chin,
        Cat::Torso,
        Cat::Legs,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Cat::Body => aurora_i18n::tr!("shape-group-body"),
            Cat::Head => aurora_i18n::tr!("shape-group-head"),
            Cat::Eyes => aurora_i18n::tr!("shape-group-eyes"),
            Cat::Ears => aurora_i18n::tr!("shape-group-ears"),
            Cat::Nose => aurora_i18n::tr!("shape-group-nose"),
            Cat::Mouth => aurora_i18n::tr!("shape-group-mouth"),
            Cat::Chin => aurora_i18n::tr!("shape-group-chin"),
            // "Chest" in the Studio, at its author's request (2026-12-03); the
            // Legacy window keeps Firestorm's "Torso"
            Cat::Torso => aurora_i18n::tr!("shape-studio-cat-chest"),
            Cat::Legs => aurora_i18n::tr!("shape-group-legs"),
        }
    }

    /// MCD `buildShapeCatalog`'s icons.
    pub fn icon(self) -> Region {
        match self {
            Cat::Body => Region::Height,
            Cat::Head => Region::Head,
            Cat::Eyes => Region::Eyes,
            Cat::Ears => Region::Ears,
            Cat::Nose => Region::Nose,
            Cat::Mouth => Region::Mouth,
            Cat::Chin => Region::Chin,
            Cat::Torso => Region::Chest,
            Cat::Legs => Region::Legs,
        }
    }

    /// MCD `buildShapeCatalog`'s cameras.
    pub fn camera(self) -> CamTarget {
        match self {
            Cat::Body => CamTarget::Full,
            Cat::Head => CamTarget::Face,
            Cat::Eyes => CamTarget::Eyes,
            Cat::Ears => CamTarget::Ears,
            Cat::Nose => CamTarget::Nose,
            Cat::Mouth => CamTarget::Mouth,
            Cat::Chin => CamTarget::Chin,
            Cat::Torso => CamTarget::Torso,
            Cat::Legs => CamTarget::Legs,
        }
    }

    /// The camera of "Auto" in MCD's Gentle mode (`mcd.Appearance.Follow`
    /// 1, its default): the small face categories share the face's framing,
    /// every other category its own.
    pub fn gentle_camera(self) -> CamTarget {
        match self.camera() {
            CamTarget::Eyes | CamTarget::Nose | CamTarget::Mouth | CamTarget::Chin => CamTarget::Face,
            other => other,
        }
    }
}

/// The Linden panel names (Firestorm's nine groups, `catalog::Param::group`).
pub fn linden_group_label(group: usize) -> &'static str {
    match group {
        0 => aurora_i18n::tr!("shape-group-body"),
        1 => aurora_i18n::tr!("shape-group-head"),
        2 => aurora_i18n::tr!("shape-group-eyes"),
        3 => aurora_i18n::tr!("shape-group-ears"),
        4 => aurora_i18n::tr!("shape-group-nose"),
        5 => aurora_i18n::tr!("shape-group-mouth"),
        6 => aurora_i18n::tr!("shape-group-chin"),
        7 => aurora_i18n::tr!("shape-group-torso"),
        _ => aurora_i18n::tr!("shape-group-legs"),
    }
}

/// One slider of the Studio.
#[derive(Clone, Copy)]
pub struct Slider {
    pub param: &'static Param,
    pub region: Region,
    /// Moves neither a bone nor a collision volume: only the classic system
    /// body or head follows (a mesh body does not).
    pub system_only: bool,
}

pub struct Category {
    pub cat: Cat,
    /// In the Linden panel order (edit_group_order).
    pub sliders: Vec<Slider>,
}

/// MCD `buildShapeCatalog`: every shape control of `catalog::PARAMS`
/// sorted into the nine categories, each with its pictogram.
pub fn catalogue(lad: &ShapeParams) -> Vec<Category> {
    let mut cats: Vec<Category> = Cat::ALL.iter().map(|&cat| Category { cat, sliders: Vec::new() }).collect();
    for param in super::catalog::PARAMS {
        let cat = category_of(param);
        cats[cat as usize].sliders.push(Slider {
            param,
            region: region_of(param.id).unwrap_or(cat.icon()),
            // Hover lifts every avatar (the render root), not a bone
            system_only: param.id != 11001 && !lad.moves_skeleton(param.id),
        });
    }
    for c in &mut cats {
        c.sliders
            .sort_by(|a, b| a.param.order.total_cmp(&b.param.order).then(a.param.id.cmp(&b.param.id)));
    }
    cats.retain(|c| !c.sliders.is_empty());
    cats
}

/// The Linden panel of a parameter (Firestorm's grouping).
fn category_of(param: &Param) -> Cat {
    match param.group {
        0 => Cat::Body,
        1 => Cat::Head,
        2 => Cat::Eyes,
        3 => Cat::Ears,
        4 => Cat::Nose,
        5 => Cat::Mouth,
        6 => Cat::Chin,
        7 => Cat::Torso,
        _ => Cat::Legs,
    }
}

/// MCD's pictogram of single sliders (else their category's).
fn region_of(id: i32) -> Option<Region> {
    Some(match id {
        33 | 11001 => Region::Height,
        34 | 38 => Region::Thick,
        637 | 676 | 157 => Region::Belly,
        629 | 1 => Region::Brow,
        18 | 10 | 14 => Region::Cheeks,
        17 | 760 | 665 | 12 => Region::Jaw,
        36 => Region::Shoulders,
        678 | 649 | 685 | 105 | 507 | 684 => Region::Chest,
        693 => Region::Arms,
        675 => Region::Hands,
        37 | 842 | 753 | 879 => Region::Hips,
        795 => Region::Butt,
        652 | 692 => Region::Legs,
        841 => Region::Knees,
        515 => Region::Feet,
        _ => return None,
    })
}

/// LLScrollingPanelParam's slider: a weight as a percent of its range,
/// rounded like the slider shows it (MCD `toSlider`).
pub fn to_slider(weight: f32, min: f32, max: f32) -> i32 {
    if max - min <= 1e-6 || !weight.is_finite() {
        return 0;
    }
    (((weight - min) / (max - min) * 100.0).round() as i32).clamp(0, 100)
}

/// MCD `fromSlider`.
pub fn from_slider(value: i32, min: f32, max: f32) -> f32 {
    min + (max - min) * value.clamp(0, 100) as f32 / 100.0
}

/// MCD `matches`: the label, the min / max labels, the category, the
/// Linden panel and the region, case-insensitive.
pub fn matches(slider: &Slider, cat: Cat, query: &str) -> bool {
    let q = query.trim().to_lowercase();
    if q.is_empty() {
        return true;
    }
    let (label, lo, hi) = slider.param.labels();
    let hay = format!(
        "{label} {lo} {hi} {} {} {}",
        cat.label(),
        linden_group_label(slider.param.group),
        slider.region.name()
    )
    .to_lowercase();
    hay.contains(&q)
}

/// The slider applies to this sex (`param.sex`: 1 female, 2 male, 3 both).
pub fn for_sex(param: &Param, male: bool) -> bool {
    param.sex & if male { 2 } else { 1 } != 0
}

// ---------------------------------------------------------------- the edit session

type Params = BTreeMap<i32, f32>;

/// The undo depth (MCD keeps 200 steps).
const UNDO_DEPTH: usize = 200;

/// MCD `ShapeEditor`'s history on the shape editor's draft: a drag is one
/// step (`commit` at its end), undo / redo, revert and the reset of a
/// category are steps too; "hold to compare" shows the saved shape while
/// it is held, the edits stay.
#[derive(Default)]
pub struct History {
    undo: Vec<Params>,
    redo: Vec<Params>,
    committed: Option<Params>,
    compare: bool,
}

impl History {
    /// A new draft: no history.
    pub fn reset(&mut self, draft: Option<&Draft>) {
        *self = History {
            committed: draft.map(|d| d.edited.params.clone()),
            ..Default::default()
        };
    }

    /// A drag ended or a value was typed: one undo step when anything
    /// changed since the last one.
    pub fn commit(&mut self, draft: &Draft) -> bool {
        let committed = self.committed.get_or_insert_with(|| draft.edited.params.clone());
        if *committed == draft.edited.params {
            return false;
        }
        let before = std::mem::replace(committed, draft.edited.params.clone());
        self.push_undo(before);
        self.redo.clear();
        true
    }

    fn push_undo(&mut self, params: Params) {
        self.undo.push(params);
        if self.undo.len() > UNDO_DEPTH {
            self.undo.remove(0);
        }
    }

    pub fn can_undo(&self, draft: &Draft) -> bool {
        !self.undo.is_empty() || self.committed.as_ref().is_some_and(|c| *c != draft.edited.params)
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    pub fn undo(&mut self, draft: &mut Draft) -> bool {
        self.commit(draft);
        let Some(previous) = self.undo.pop() else {
            return false;
        };
        let now = std::mem::replace(&mut draft.edited.params, previous.clone());
        self.redo.push(now);
        self.committed = Some(previous);
        true
    }

    pub fn redo(&mut self, draft: &mut Draft) -> bool {
        let Some(next) = self.redo.pop() else {
            return false;
        };
        let now = std::mem::replace(&mut draft.edited.params, next.clone());
        self.push_undo(now);
        self.committed = Some(next);
        true
    }

    /// Back to the saved shape, as one step.
    pub fn revert(&mut self, draft: &mut Draft) -> bool {
        self.commit(draft);
        if draft.edited.params == draft.original.params {
            return false;
        }
        let now = std::mem::replace(&mut draft.edited.params, draft.original.params.clone());
        self.push_undo(now);
        self.redo.clear();
        self.committed = Some(draft.edited.params.clone());
        true
    }

    /// "Reset category": these sliders back to their saved values, as one
    /// step.
    pub fn revert_params(&mut self, draft: &mut Draft, ids: &[i32]) -> bool {
        self.commit(draft);
        let mut next = draft.edited.params.clone();
        for id in ids {
            match draft.original.params.get(id) {
                Some(v) => next.insert(*id, *v),
                None => next.remove(id),
            };
        }
        if next == draft.edited.params {
            return false;
        }
        let now = std::mem::replace(&mut draft.edited.params, next);
        self.push_undo(now);
        self.redo.clear();
        self.committed = Some(draft.edited.params.clone());
        true
    }

    /// Female / Male (param 80), as one step.
    pub fn set_male(&mut self, draft: &mut Draft, male: bool) -> bool {
        if is_male(&draft.edited.params) == male {
            return false;
        }
        self.commit(draft);
        draft.edited.params.insert(80, f32::from(male));
        self.commit(draft)
    }

    /// Hold to compare: the avatar shows the saved shape while on.
    pub fn set_compare(&mut self, on: bool) -> bool {
        std::mem::replace(&mut self.compare, on) != on
    }

    pub fn comparing(&self) -> bool {
        self.compare
    }
}

pub fn is_male(params: &Params) -> bool {
    params.get(&80).copied().unwrap_or(0.0) > 0.5
}

/// A slider's value now (0..100).
pub fn value(draft: &Draft, param: &Param) -> i32 {
    to_slider(draft.value(param), param.min, param.max)
}

/// A slider's value in the saved shape (0..100): the yellow mark.
pub fn saved(draft: &Draft, param: &Param) -> i32 {
    let w = draft
        .original
        .params
        .get(&param.id)
        .copied()
        .unwrap_or(param.default)
        .clamp(param.min, param.max);
    to_slider(w, param.min, param.max)
}

/// A slider set to a value 0..100 (a drag, a typed number, the wheel).
/// Back on the saved mark it takes the saved weight itself, not the step
/// nearest to it: a slider taken away and back leaves nothing to save.
pub fn set(draft: &mut Draft, param: &Param, value: i32) {
    if value != saved(draft, param) {
        draft.set(param, from_slider(value, param.min, param.max));
        return;
    }
    match draft.original.params.get(&param.id) {
        Some(&weight) => draft.edited.params.insert(param.id, weight),
        None => draft.edited.params.remove(&param.id),
    };
}

pub fn changed(draft: &Draft, param: &Param) -> bool {
    value(draft, param) != saved(draft, param)
}

/// MCD `changes()`: the sliders that differ from the saved shape, and the
/// sex.
pub fn changes(draft: &Draft) -> usize {
    super::catalog::PARAMS.iter().filter(|p| changed(draft, p)).count()
        + usize::from(is_male(&draft.edited.params) != is_male(&draft.original.params))
}

/// MCD `changes(Category)`: the badge of a category.
pub fn changes_in(draft: &Draft, category: &Category) -> usize {
    category.sliders.iter().filter(|s| changed(draft, s.param)).count()
}

// ---------------------------------------------------------------- feedback

/// MCD's glow of the edited region: up in 0.18 s, then down in 0.9 s;
/// held at 45 % while a slider is dragged.
pub fn glow_alpha(age: f32, dragging: bool) -> f32 {
    let a = if age < 0.0 {
        0.0
    } else if age < 0.18 {
        age / 0.18
    } else {
        (1.0 - (age - 0.18) / 0.9).max(0.0)
    };
    if dragging { a.max(0.45) } else { a }
}

/// The hover pin's hint: the end the value is near (MCD: under 35 the
/// minimum's label, over 65 the maximum's).
pub fn pin_hint(param: &Param, value: i32) -> Option<&'static str> {
    let (_, lo, hi) = param.labels();
    if value < 35 {
        Some(lo)
    } else if value > 65 {
        Some(hi)
    } else {
        None
    }
}

/// The height ruler's feet and inches (MCD: `%d' %d"` of the rounded inches).
pub fn feet_inches(height: f32) -> (i32, i32) {
    let inches = (height / 0.0254).round() as i32;
    (inches / 12, inches % 12)
}

/// The Studio's depth of field: the zone kept sharp around the avatar
/// (MCD `mcd.Appearance.DofDepth` 1 = half a metre).
pub const SHARP_DEPTH: f32 = 0.5;

/// The lens aperture of the Studio's blur, softened while it fades in or
/// out (`weight` 0..1): f/2 at full strength, closing down to f/64.
pub fn blur_f_number(weight: f32) -> f32 {
    (2.0 / weight.clamp(0.03, 1.0)).min(64.0)
}

// ---------------------------------------------------------------- the Studio's state

/// The closest the wheel and the zoom slider go (frame height over the
/// category's).
pub const ZOOM_MIN: f32 = 0.45;

/// What the Studio remembers while it is open (MCD `FState`'s shape part):
/// the category, the search, the slider under the mouse and the one being
/// dragged, the glow, the camera's choices and its glide, the fades.
pub struct Session {
    /// The Studio draws this editor (the style is chosen when it opens).
    pub active: bool,
    pub history: History,
    pub catalogue: Vec<Category>,
    pub category: usize,
    pub query: String,
    /// The slider under the mouse: the pin on the avatar.
    pub hover: Option<i32>,
    /// The slider being dragged: the glow stays on.
    pub drag: Option<i32>,
    pub glow: Region,
    /// When the region last lit up (egui time, seconds).
    pub glow_at: f64,
    /// A framing picked on the camera pill; None: Auto.
    pub manual: Option<CamTarget>,
    /// The camera stays where it is: picking a category or a slider no
    /// longer moves it. Only its button locks it, at the author's request
    /// (turning or zooming by hand leaves it as it is).
    pub locked: bool,
    /// Drag in the 3D view (degrees around the avatar) and wheel zoom.
    pub orbit_deg: f32,
    pub zoom: f32,
    /// Dragging in the 3D view turns the camera.
    pub turning: bool,
    /// The world dimmed and blurred behind the avatar (the pill's
    /// "Background").
    pub background: bool,
    /// The HUDs are drawn while the Studio is open (the pill's "HUDs"):
    /// off on every opening, so that nothing covers the avatar. Only this
    /// view: the World › Show HUDs setting is left as it is, and comes back
    /// when the Studio closes. An Aurora addition, at the author's request.
    pub huds: bool,
    /// The app's last answer to "the Studio hides the HUDs": a HUD drag,
    /// hold or media focus ends once when they go.
    pub huds_hidden: bool,
    pub glide: CameraGlide,
    pub fov: Option<f32>,
    /// The Studio's look fading in (0..1) and the background's own fade.
    pub fade: f32,
    pub background_fade: f32,
    /// Done: the camera glides back to the normal one before it is handed
    /// over.
    pub returning: bool,
    /// The Studio was open at the last pass of its window: a save's answer
    /// can close it between two passes, and it still glides back.
    pub shown: bool,
    /// The focus distance of the last framing (the depth of field).
    pub focus_distance: f32,
    /// A message at the top of the free area (saved, refused…) and when.
    pub toast: Option<(String, f64)>,
    /// MCD's walls: the camera turns to a free side (`auto_orbit`, degrees)
    /// or comes closer with a wider lens (`dist_scale`), both gliding; the
    /// check runs a few times a second.
    pub auto_orbit: f32,
    pub auto_orbit_goal: f32,
    pub dist_scale: f32,
    pub dist_scale_goal: f32,
    pub wall_check_at: f64,
    pub free_since: Option<f64>,
    /// B is held (compare).
    pub compare_key: bool,
    /// The Background switch was clicked: the app keeps the choice.
    pub background_changed: bool,
    /// The pill's pose (Standard, A, T, AO), drawn on this viewer only
    /// (`shape_editor::pose`).
    pub pose: super::pose::Pose,
    /// A pose button was clicked: the app keeps the choice.
    pub pose_changed: bool,
    /// The local pose drawn and since when (its animation's start).
    pub pose_playing: Option<(uuid::Uuid, std::time::Instant)>,
    /// Until when the "customise done" turn stays hidden after closing.
    pub pose_grace: Option<std::time::Instant>,
    /// The pose drawn now (None: the AO) and its animations, and what was
    /// drawn before a change, kept until the instant given while the new
    /// pose eases in (the crossfade).
    pub pose_key: Option<Option<uuid::Uuid>>,
    pub pose_target: Vec<crate::world::PlayingAnimation>,
    pub pose_from: Option<(Vec<crate::world::PlayingAnimation>, std::time::Instant)>,
    /// A demo keeps the hovered and dragged slider of its scenario.
    pub demo_hold: bool,
    /// A demo holds "compare" on.
    pub demo_compare: bool,
    /// Demo: open the Drafts menu once (`AURORA_DEMO_SHAPE_STUDIO=drafts-menu`).
    pub demo_drafts_menu: bool,
    /// The editor's message last turned into a toast.
    pub toast_source: String,
    /// The local drafts of the account (`drafts.rs`).
    pub drafts: super::drafts::Drafts,
    /// A draft of the worn shape found on opening: offered to continue.
    pub draft_offer: Option<usize>,
    /// The draft being renamed and the name typed so far.
    pub draft_rename: Option<(usize, String)>,
    /// Aurora's Avatar Studio has the view: the Shape Studio waits, its
    /// edits kept.
    pub suspended: bool,
    /// The wheel zooms out at most to show the whole body (the frame
    /// height of Full over the category's).
    pub zoom_max: f32,
    /// `AURORA_DEMO_SHAPE_STUDIO=drag`: sliders swept as a hand drags them,
    /// what it costs measured and logged.
    pub demo_drag: Option<DemoDrag>,
    /// The framing held while a slider is dragged (eye, focus).
    pub held_view: Option<(Vec3, Vec3)>,
    /// The stature last computed and the key of the weights it came from
    /// (`ui::shape_studio::stature_cached`).
    pub stature: Option<(u64, f32)>,
}

/// The drag demo's clock and its measures since the last log line.
#[derive(Clone, Debug, Default)]
pub struct DemoDrag {
    pub start: f64,
    pub last_log: f64,
    /// Frames whose slider value changed (each one rebuilds the avatar).
    pub changes: u32,
    pub frames: u32,
    /// The scene's counters when the second began (`Scene::morph_fallbacks`).
    pub fallbacks: (u64, u64),
    /// The largest move of the camera's eye from one frame to the next (m).
    pub eye_step: f32,
    pub last_eye: Option<Vec3>,
    /// The longest frame (s).
    pub frame_max: f32,
    pub done: bool,
}

impl Default for Session {
    fn default() -> Self {
        Session {
            active: false,
            history: History::default(),
            catalogue: Vec::new(),
            category: 0,
            query: String::new(),
            hover: None,
            drag: None,
            glow: Region::Height,
            glow_at: f64::NEG_INFINITY,
            manual: None,
            locked: false,
            orbit_deg: 0.0,
            zoom: 1.0,
            turning: false,
            background: true,
            huds: false,
            huds_hidden: false,
            glide: CameraGlide::default(),
            fov: None,
            fade: 0.0,
            background_fade: 0.0,
            returning: false,
            shown: false,
            focus_distance: 2.0,
            toast: None,
            auto_orbit: 0.0,
            auto_orbit_goal: 0.0,
            dist_scale: 1.0,
            dist_scale_goal: 1.0,
            wall_check_at: f64::NEG_INFINITY,
            free_since: None,
            compare_key: false,
            background_changed: false,
            pose: Default::default(),
            pose_changed: false,
            pose_playing: None,
            pose_grace: None,
            pose_key: None,
            pose_target: Vec::new(),
            pose_from: None,
            demo_hold: false,
            demo_compare: false,
            demo_drafts_menu: false,
            toast_source: String::new(),
            drafts: Default::default(),
            draft_offer: None,
            draft_rename: None,
            suspended: false,
            zoom_max: 2.2,
            demo_drag: None,
            held_view: None,
            stature: None,
        }
    }
}

impl Session {
    /// A new Studio: the Body category first (the whole avatar), the camera
    /// on Auto, the history empty.
    pub fn begin(&mut self, lad: &ShapeParams, draft: Option<&Draft>, now: f64) {
        if self.catalogue.is_empty() {
            self.catalogue = catalogue(lad);
        }
        self.history.reset(draft);
        self.category = 0;
        self.query.clear();
        self.hover = None;
        self.drag = None;
        self.manual = None;
        self.locked = false;
        self.huds = false;
        self.orbit_deg = 0.0;
        self.zoom = 1.0;
        self.turning = false;
        self.returning = false;
        self.toast = None;
        self.light(Region::Height, now);
    }

    pub fn current(&self) -> Option<&Category> {
        self.catalogue.get(self.category.min(self.catalogue.len().saturating_sub(1)))
    }

    /// MCD `PickCategory`: the search is cleared, the camera follows again
    /// and the category's region lights up.
    pub fn pick(&mut self, index: usize, now: f64) {
        self.category = index.min(self.catalogue.len().saturating_sub(1));
        self.query.clear();
        if !self.locked {
            self.manual = None;
            self.orbit_deg = 0.0;
            self.zoom = 1.0;
        }
        if let Some(icon) = self.current().map(|c| c.cat.icon()) {
            self.light(icon, now);
        }
    }

    /// MCD `Glow`.
    pub fn light(&mut self, region: Region, now: f64) {
        self.glow = region;
        self.glow_at = now;
    }

    /// The zoom slider's position: 0 as far out as the wheel goes, 1 as
    /// close (log scale, so each step of it zooms alike).
    pub fn zoom_closeness(&self) -> f32 {
        let span = (self.zoom_max / ZOOM_MIN).ln();
        if span <= 0.0 {
            return 1.0;
        }
        ((self.zoom_max / self.zoom.clamp(ZOOM_MIN, self.zoom_max)).ln() / span).clamp(0.0, 1.0)
    }

    /// Zooms from the slider, as the wheel does.
    pub fn set_zoom_closeness(&mut self, closeness: f32) {
        self.zoom = (self.zoom_max * (ZOOM_MIN / self.zoom_max).powf(closeness.clamp(0.0, 1.0))).clamp(ZOOM_MIN, self.zoom_max);
    }

    /// Turns the avatar on the stage by `degrees` (positive: to its left,
    /// counter-clockwise seen from above), as dragging the view does.
    pub fn turn(&mut self, degrees: f32) {
        self.orbit_deg += degrees;
    }

    /// How far the avatar is turned to its left on the stage, −180..180
    /// (degrees; 0: facing the camera).
    pub fn turn_angle(&self) -> f32 {
        (self.orbit_deg + 180.0).rem_euclid(360.0) - 180.0
    }

    /// Turns the avatar to `degrees` to its left (the turn slider), as
    /// dragging the view does.
    pub fn set_turn_angle(&mut self, degrees: f32) {
        self.orbit_deg = (degrees + 180.0).rem_euclid(360.0) - 180.0;
    }

    /// Locks the camera on what it shows now, or lets it follow the
    /// categories again (from the view as it is, until the next pick).
    pub fn set_locked(&mut self, locked: bool) {
        if locked && !self.locked {
            self.manual = Some(self.camera_target());
        } else if !locked {
            self.manual = None;
        }
        self.locked = locked;
    }

    /// The framing: the pill's choice, else the category's (Gentle).
    pub fn camera_target(&self) -> CamTarget {
        self.manual
            .or_else(|| self.current().map(|c| c.cat.gentle_camera()))
            .unwrap_or(CamTarget::Full)
    }

    pub fn slider(&self, id: i32) -> Option<(Cat, &Slider)> {
        self.catalogue
            .iter()
            .find_map(|c| c.sliders.iter().find(|s| s.param.id == id).map(|s| (c.cat, s)))
    }

    pub fn say(&mut self, text: impl Into<String>, now: f64) {
        self.toast = Some((text.into(), now));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shape_editor::catalog::PARAMS;

    fn lad() -> std::sync::Arc<crate::scene::avatar::AvatarLibrary> {
        std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load())
    }

    fn find(cats: &[Category], id: i32) -> Option<(Cat, &Slider)> {
        cats.iter()
            .find_map(|c| c.sliders.iter().find(|s| s.param.id == id).map(|s| (c.cat, s)))
    }

    /// The zoom and turn sliders move the camera as the wheel and a drag
    /// do, and leave the lock to its button.
    #[test]
    fn zoom_slider_and_turn_buttons() {
        let mut s = Session {
            zoom_max: 3.0,
            ..Default::default()
        };
        s.set_zoom_closeness(0.0);
        assert!((s.zoom - 3.0).abs() < 1e-4 && !s.locked, "all the way out; only the button locks");
        s.set_zoom_closeness(1.0);
        assert!((s.zoom - ZOOM_MIN).abs() < 1e-4, "all the way in");
        s.set_zoom_closeness(0.4);
        assert!((s.zoom_closeness() - 0.4).abs() < 1e-4, "the slider reads back its zoom");
        s.zoom = 99.0;
        assert_eq!(s.zoom_closeness(), 0.0);
        let mut s = Session::default();
        s.turn(45.0);
        s.turn(45.0);
        s.turn(-30.0);
        assert!((s.orbit_deg - 60.0).abs() < 1e-4 && !s.locked);
        // the slider reads the turn back, a half turn either way
        assert!((s.turn_angle() - 60.0).abs() < 1e-4);
        s.turn(150.0);
        assert!((s.turn_angle() + 150.0).abs() < 1e-3, "past a half turn it comes round");
        s.set_turn_angle(-90.0);
        assert!((s.turn_angle() + 90.0).abs() < 1e-4);
    }

    /// MCD test `shape_catalogue_twelve_categories` (nine categories here).
    #[test]
    fn shape_catalogue_nine_categories() {
        let lib = lad();
        let cats = catalogue(&lib.shape_params);
        assert_eq!(cats.len(), 9);
        let want = [
            Cat::Body,
            Cat::Head,
            Cat::Eyes,
            Cat::Ears,
            Cat::Nose,
            Cat::Mouth,
            Cat::Chin,
            Cat::Torso,
            Cat::Legs,
        ];
        assert_eq!(cats.iter().map(|c| c.cat).collect::<Vec<_>>(), want);
        // every tweakable shape param of the nine Linden panels, once
        assert_eq!(cats.iter().map(|c| c.sliders.len()).sum::<usize>(), 82);
        assert_eq!(PARAMS.len(), 82);
        let (cat, s) = find(&cats, 2).expect("nose size");
        assert!(cat == Cat::Nose && s.region == Region::Nose && !s.system_only && s.param.group == 4);
        assert_eq!(find(&cats, 683).map(|(c, s)| (c, s.param.group)), Some((Cat::Torso, 7)));
        let (cat, s) = find(&cats, 675).expect("hand size");
        assert!(cat == Cat::Torso && s.region == Region::Hands);
        // a volume morph: mesh bodies follow
        let (cat, s) = find(&cats, 795).expect("butt size");
        assert!(cat == Cat::Legs && s.region == Region::Butt && !s.system_only);
        let (cat, s) = find(&cats, 105).expect("breast size");
        assert!(cat == Cat::Torso && s.param.sex == 1 && !s.system_only);
        // Jowls: a morph of the system head only
        let (cat, s) = find(&cats, 12).expect("jowls");
        assert!(cat == Cat::Chin && s.system_only);
        let (cat, s) = find(&cats, 33).expect("height");
        assert!(cat == Cat::Body && s.region == Region::Height);
        // Hover moves the avatar
        let (cat, s) = find(&cats, 11001).expect("hover");
        assert!(cat == Cat::Body && !s.system_only);
        // Linden panel order inside a category: Nose Size first, Crooked Nose last
        let nose = cats.iter().find(|c| c.cat == Cat::Nose).expect("nose");
        assert_eq!(nose.sliders.len(), 11);
        assert_eq!(nose.sliders.first().map(|s| s.param.id), Some(2));
        assert_eq!(nose.sliders.last().map(|s| s.param.id), Some(656));
        let (_, s) = find(&cats, 2).expect("nose size");
        // (the labels follow the language of the process: the queries come
        // from them, so the test holds in every language)
        let (label, _, high) = s.param.labels();
        assert!(matches(s, Cat::Nose, Cat::Nose.label()) && matches(s, Cat::Nose, label));
        assert!(matches(s, Cat::Nose, &high.to_uppercase()), "the search ignores the case");
        assert!(!matches(s, Cat::Nose, "no such slider"));
        assert!(matches(s, Cat::Nose, "  "));
    }

    /// MCD test `slider_values`.
    #[test]
    fn slider_values() {
        assert_eq!(to_slider(0.0, -1.0, 1.0), 50);
        assert_eq!(to_slider(1.0, -1.0, 1.0), 100);
        assert_eq!(to_slider(-2.0, -1.0, 1.0), 0);
        assert!(from_slider(50, -1.0, 1.0).abs() < 1e-3);
        assert!((from_slider(100, -2.3, 2.0) - 2.0).abs() < 1e-3);
        for v in 0..=100 {
            assert_eq!(to_slider(from_slider(v, -2.3, 2.0), -2.3, 2.0), v);
        }
        // what is saved (two decimals) comes back to the same slider position
        for v in (0..=100).step_by(7) {
            let saved: f32 = format!("{:.2}", from_slider(v, -2.3, 2.0)).parse().expect("number");
            assert_eq!(to_slider(saved, -2.3, 2.0), v);
        }
    }

    fn param(id: i32) -> &'static Param {
        PARAMS.iter().find(|p| p.id == id).expect("param")
    }

    /// MCD test `shape_editor_session`, on the shape editor's draft.
    #[test]
    fn shape_editor_session() {
        let (mut world, mut state) = crate::shape_editor::tests::fixture();
        let (d, h) = state.studio_parts().expect("draft");
        assert_eq!(changes(d), 0);
        assert!(!h.can_undo(d));
        let nose0 = value(d, param(2));
        // a drag: several values, one step
        set(d, param(2), 70);
        set(d, param(2), 80);
        assert_eq!(value(d, param(2)), 80);
        assert_eq!(saved(d, param(2)), nose0);
        assert_eq!(changes(d), 1);
        assert!(changed(d, param(2)));
        assert!(h.commit(d));
        assert!(h.can_undo(d));
        assert!(!h.commit(d), "nothing new: no step");
        set(d, param(682), 100);
        h.commit(d);
        assert_eq!(changes(d), 2);
        assert!(h.undo(d));
        assert_eq!(value(d, param(682)), saved(d, param(682)));
        assert_eq!(value(d, param(2)), 80);
        assert!(h.can_redo());
        assert!(h.redo(d));
        assert_eq!(value(d, param(682)), 100);
        // compare shows the saved shape without losing the edits
        assert!(h.set_compare(true));
        assert!(h.comparing());
        state.changed(&mut world);
        let shown = world.visual_params(&world.agent_id).expect("preview");
        let (d, h) = state.studio_parts().expect("draft");
        let saved_values = world
            .avatar_lib
            .shape_params
            .edit_values(world.server_visual_params(), &d.original.params);
        assert_eq!(shown, saved_values, "the avatar shows the saved shape");
        assert!(h.set_compare(false));
        assert!(!h.set_compare(false) && !h.comparing());
        assert_eq!(value(d, param(682)), 100);
        // reset of one category, revert of all, both undoable
        assert!(h.revert_params(d, &[682]));
        assert_eq!(value(d, param(682)), saved(d, param(682)));
        assert_eq!(value(d, param(2)), 80);
        assert!(h.revert(d));
        assert_eq!(changes(d), 0);
        assert!(h.undo(d));
        assert_eq!(value(d, param(2)), 80);
        // saving makes the values the new baseline
        d.original = d.edited.clone();
        assert_eq!(changes(d), 0);
        assert_eq!(saved(d, param(2)), 80);
        // sex switch (param 80)
        let m = is_male(&d.edited.params);
        assert!(h.set_male(d, !m));
        assert_eq!(is_male(&d.edited.params), !m);
        assert_eq!(changes(d), 1, "the sex counts as a change");
        assert!(h.can_undo(d) && h.undo(d));
        assert_eq!(is_male(&d.edited.params), m);
        // a new step clears the redo
        set(d, param(2), 10);
        h.commit(d);
        assert!(!h.can_redo());
    }

    #[test]
    fn the_undo_history_is_bounded() {
        let (_, mut state) = crate::shape_editor::tests::fixture();
        let (d, h) = state.studio_parts().expect("draft");
        for k in 0..(UNDO_DEPTH + 20) {
            set(d, param(2), if k % 2 == 0 { 10 } else { 20 });
            assert!(h.commit(d));
        }
        let mut steps = 0;
        while h.undo(d) {
            steps += 1;
        }
        assert_eq!(steps, UNDO_DEPTH);
    }

    /// MCD test `camera_framing_and_glide`.
    #[test]
    fn camera_framing_and_glide() {
        // the face from the front: eye in front of the avatar (yaw 0 = +x),
        // as far away as the frame height needs
        let f = CamTarget::Face.frame();
        let (vfov, hfov) = (0.8, 1.3);
        let (eye, focus) = frame_camera(&f, Vec3::new(10.0, 20.0, 30.0), 0.0, 1.8, vfov, hfov, 0.0, 0.0);
        let dist = f.frame_height * 0.5 / (vfov * 0.5).tan();
        assert!((focus.x - 10.0).abs() < 1e-3 && (focus.y - 20.0).abs() < 1e-3 && eye.x > 10.0);
        assert!(((eye.x - 10.0).hypot(eye.z - 30.0) - dist).abs() < 1e-3);
        // turned avatar (yaw 90°): the camera is north of it
        let (eye, _) = frame_camera(&f, Vec3::ZERO, std::f32::consts::FRAC_PI_2, 1.8, vfov, hfov, 0.0, 0.0);
        assert!(eye.y > 0.0 && eye.x.abs() < 1e-3);
        // the whole body: taller avatars are farther away
        let (e1, _) = frame_camera(&CamTarget::Full.frame(), Vec3::ZERO, 0.0, 1.6, vfov, hfov, 0.0, 0.0);
        let (e2, _) = frame_camera(&CamTarget::Full.frame(), Vec3::ZERO, 0.0, 2.2, vfov, hfov, 0.0, 0.0);
        assert!(e2.x > e1.x);
        // a shift to the right on screen moves eye and focus together to the
        // camera's left (seen from the front: -y is the camera's left)
        let (eye, focus) = frame_camera(&f, Vec3::ZERO, 0.0, 1.8, vfov, hfov, 0.3, 0.0);
        assert!(focus.y < 0.0 && (eye.y - focus.y).abs() < 1e-4);
        // an orbit of 90° goes round to the avatar's left side
        let (eye, _) = frame_camera(&f, Vec3::ZERO, 0.0, 1.8, vfov, hfov, 0.0, 90.0);
        assert!(eye.y > 0.0 && eye.x.abs() < 1e-3);
        // the glide reaches the target and never goes past it
        let mut g = CameraGlide::default();
        g.reset(Vec3::ZERO, Vec3::ZERO);
        let mut max_x: f32 = 0.0;
        for _ in 0..120 {
            g.step(Vec3::new(10.0, 0.0, 0.0), Vec3::new(5.0, 0.0, 0.0), 1.0 / 60.0, 0.28);
            max_x = max_x.max(g.eye.x);
        }
        assert!((g.eye.x - 10.0).abs() < 0.05 && max_x <= 10.0001 && (g.focus.x - 5.0).abs() < 0.05);
        // a slower frame rate glides the same way, still without overshoot
        let mut g = CameraGlide::default();
        g.reset(Vec3::ZERO, Vec3::ZERO);
        for _ in 0..40 {
            g.step(Vec3::new(10.0, 0.0, 0.0), Vec3::ZERO, 1.0 / 20.0, 0.28);
            assert!(g.eye.x <= 10.0001);
        }
        assert!(g.arrived(Vec3::new(10.0, 0.0, 0.0), Vec3::ZERO));
        // a new target just ahead of a fast glide: it stops on it
        let mut g = CameraGlide::default();
        g.reset(Vec3::ZERO, Vec3::ZERO);
        for _ in 0..10 {
            g.step(Vec3::new(10.0, 0.0, 0.0), Vec3::ZERO, 1.0 / 60.0, 0.28);
        }
        let near = g.eye.x + 0.001;
        for _ in 0..30 {
            g.step(Vec3::new(near, 0.0, 0.0), Vec3::ZERO, 1.0 / 60.0, 0.28);
            assert!(g.eye.x <= near + 1e-5);
        }
        assert!((g.eye.x - near).abs() < 1e-4);
        // an invalid glide jumps to its first target
        let mut g = CameraGlide::default();
        g.step(Vec3::ONE, Vec3::ZERO, 0.016, 0.3);
        assert_eq!(g.eye, Vec3::ONE);
        // regions and frames name a joint the skeleton has
        let lib = lad();
        for r in Region::ALL {
            for j in r.spot().joints.into_iter().flatten() {
                assert!(lib.rig.names.contains_key(j), "{j}");
            }
        }
        for c in Cat::ALL {
            if let Some(j) = c.camera().frame().joint {
                assert!(lib.rig.names.contains_key(j), "{j}");
            }
        }
        assert!(CamTarget::Upper.frame().joint.is_some_and(|j| lib.rig.names.contains_key(j)));
    }

    #[test]
    fn a_nearer_camera_takes_a_wider_lens_up_to_48_degrees_then_a_tighter_picture() {
        assert_eq!(widened_fov(24.0, 1.0), 24.0);
        assert_eq!(tightening(24.0, 1.0), 1.0);
        // half the distance: the lens that keeps the picture, capped at 48°
        let w = widened_fov(24.0, 0.5);
        assert!(w > 24.0 && w <= 48.0);
        assert!(((w.to_radians() * 0.5).tan() - (24f32.to_radians() * 0.5).tan() / 0.5).abs() < 1e-4);
        // a fifth: 48° at most, the picture tighter
        assert_eq!(widened_fov(24.0, 0.2), 48.0);
        assert!(tightening(24.0, 0.2) < 1.0 && tightening(24.0, 0.2) >= 0.2);
    }

    #[test]
    fn the_avatar_sits_in_the_middle_of_the_free_area() {
        assert_eq!(screen_shift(1000.0, 0.0, 0.0), 0.0);
        // a 440 px panel on the left, a 96 px pill on the right
        let s = screen_shift(1600.0, 440.0, 96.0);
        assert!((s - (((440.0 + 1504.0) * 0.5 - 800.0) / 800.0)).abs() < 1e-6 && s > 0.0);
        assert_eq!(screen_shift(0.0, 440.0, 96.0), 0.0);
    }

    #[test]
    fn categories_frame_their_region_and_gentle_shares_the_face() {
        assert_eq!(Cat::Nose.camera(), CamTarget::Nose);
        assert_eq!(Cat::Nose.gentle_camera(), CamTarget::Face);
        assert_eq!(Cat::Ears.gentle_camera(), CamTarget::Ears);
        assert_eq!(Cat::Legs.gentle_camera(), CamTarget::Legs);
        assert!(CamTarget::Face.lens_deg() < CamTarget::Full.lens_deg());
    }

    #[test]
    fn glow_pin_and_ruler_feedback() {
        assert_eq!(glow_alpha(0.0, false), 0.0);
        assert!((glow_alpha(0.18, false) - 1.0).abs() < 1e-5);
        assert!(glow_alpha(0.6, false) > 0.0 && glow_alpha(0.6, false) < 1.0);
        assert_eq!(glow_alpha(2.0, false), 0.0);
        assert_eq!(glow_alpha(2.0, true), 0.45, "held while dragging");
        let nose = param(2);
        assert_eq!(pin_hint(nose, 88), Some(nose.labels().2));
        assert_eq!(pin_hint(nose, 10), Some(nose.labels().1));
        assert_eq!(pin_hint(nose, 50), None);
        assert_eq!(feet_inches(1.77), (5, 10));
        assert_eq!(feet_inches(1.83), (6, 0));
        assert!(blur_f_number(1.0) == 2.0 && blur_f_number(0.0) == 64.0);
        assert!(Region::Nose.face() && Region::Neck.face() && !Region::Height.face());
    }

    #[test]
    fn a_slider_taken_away_and_back_leaves_nothing_to_save() {
        let (_, mut state) = crate::shape_editor::tests::fixture();
        let draft = state.draft.as_mut().expect("draft");
        let height = PARAMS.iter().find(|p| p.id == 33).expect("height");
        // a saved weight between two slider steps
        let weight = from_slider(40, height.min, height.max) + (height.max - height.min) * 0.003;
        draft.original.params.insert(33, weight);
        draft.edited = draft.original.clone();
        let mark = saved(draft, height);
        set(draft, height, mark + 5);
        assert!(draft.dirty());
        set(draft, height, mark);
        assert!(!draft.dirty());
        assert_eq!(draft.edited.params[&33], weight);
    }

    #[test]
    fn a_view_that_fills_the_picture_stands_clear_of_the_bars() {
        // bars over 10 % of the top and 20 % of the bottom
        let (fit, rise) = clear_of_bars(2.3, 0.1, 0.2);
        // the framed height fits the 70 % between them, in its middle
        assert!((fit - 1.0 / 0.7).abs() < 1e-4 && (rise - 0.05).abs() < 1e-4);
        // a face keeps its framing
        assert_eq!(clear_of_bars(0.42, 0.1, 0.2), (1.0, 0.0));
        // between the two the zoom glides
        let (between, _) = clear_of_bars(0.75, 0.1, 0.2);
        assert!(between > 1.0 && between < fit);
    }
}

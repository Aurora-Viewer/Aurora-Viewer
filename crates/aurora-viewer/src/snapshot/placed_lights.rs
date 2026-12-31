//! The studio lights ("placed lights" in the code: "studio" is the Avatar
//! Studio's): up to [`MAX`] lights the photographer puts around the subject
//! from the viewfinder's Light panel, instead of leaving the photo mode to
//! rez a prim. Each stays with a place of the world, with our avatar, or with
//! the Avatar Studio, which has as many of its own ([`Stays`]). One that is
//! kept ([`PlacedLight::keep`]) shines outside the photo mode too, and is
//! saved for the next sessions (`snapshot::kept_lights`). They exist in this
//! viewer only: nothing of them is sent, and no one else sees them.
//!
//! This module is their data and their arithmetic. The app turns them into
//! the frame's lights (`app::placed_lights`), the scene puts them before the
//! world's (`scene::lights`), a camera preset keeps them
//! (`camera::presets::Light`).
//!
//! Aurora's own: neither the Second Life viewer, Firestorm's Phototools nor
//! Alchemy's Lightbox has a light to place. A light of brightness 1 with a
//! white colour is the brightest prim light, and `reach` is a prim light's
//! radius, so the values known from the Build window give the same light.
//!
//! Below 0 a light takes light away where it would give it, down to as much as
//! that prim light gives: the photographer deepens a shadow, or calms what is
//! too bright. It dims what is there and leaves its hue, where K-Aurora's
//! takes its own colour from it: a new light's daylight is a warm white, and
//! its shade would be blue. The renderer leaves the highlights out of it and
//! stops at black (common.wgsl `lamp_glint`, `darkened`).
//!
//! Three ideas come from other viewers, written anew here (NOTICE.md). Lights
//! that follow the avatar, shine at any time and are saved for the account are
//! chanayane's, the "My Lights" of AyaneStorm; kiss-spicoli's KStorm extended
//! it with lights that stay in a place. "Only studio lights"
//! ([`PlacedLights::only`]) is kiss-spicoli's, the "Only My Lights" of KStorm
//! and K-Aurora (issue #7289), and so is a light below 0.

pub mod cloud;

use crate::camera::presets::{HELD_REACH, from_global, to_global};
use aurora_render::{PointLight, Projector};
use glam::{DVec3, Mat3, Quat, Vec3};
use serde::{Deserialize, Deserializer, Serialize};
use std::ops::RangeInclusive;
use uuid::Uuid;

/// The most lights at once around the camera. Every one may be a spot or a
/// softbox, which asks for a projector shadow map
/// (`snapshot::light::projector_budget`): no more than the renderer has.
pub const MAX: usize = 8;
/// The most lights kept, wherever they stay: past them, no other can be.
pub const MAX_KEPT: usize = 64;
/// The most that are read from the file. There can be more than [`MAX_KEPT`]
/// in it: those kept while it could not be read came on top of its own.
pub const MOST_READ: usize = 2 * MAX_KEPT;
const _: () = assert!(MAX <= aurora_render::projector_shadows::MAX_PROJECTOR_SHADOWS);
/// 1: the brightest prim light (white, intensity 1). Below 0 the light takes
/// as much away, but for a cloud ([`PlacedLight::strength`]).
pub const BRIGHTNESS: RangeInclusive<f32> = -1.0..=4.0;
/// Colour temperature (K).
pub const KELVIN: RangeInclusive<f32> = 2000.0..=10000.0;
/// A prim light's radius (m).
pub const REACH: RangeInclusive<f32> = 1.0..=20.0;
/// A spot's or a softbox's beam, edge to edge (degrees).
pub const BEAM: RangeInclusive<f32> = 10.0..=120.0;
/// A softbox from edge to edge (m).
pub const SIZE: RangeInclusive<f32> = 0.3..=2.0;
/// A spot or a softbox turned away from its subject, up or down and to either
/// side (degrees).
pub const ANGLE: RangeInclusive<f32> = -90.0..=90.0;
/// A spot's texture turned around its beam (degrees).
pub const ROLL: RangeInclusive<f32> = -180.0..=180.0;
/// A spot's texture, from sharp to the most blurred.
pub const BLUR: RangeInclusive<f32> = 0.0..=1.0;
/// From the subject to the light (m).
pub const DISTANCE: RangeInclusive<f32> = 0.3..=20.0;
/// Above or under the subject (degrees): short of straight up and down,
/// where "around" would lose its direction.
pub const HEIGHT: RangeInclusive<f32> = -89.0..=89.0;
/// Where a light brought to the camera goes, as a share of the camera's
/// distance from the subject: just in front of the camera, where its handles
/// can be seen and held (kiss-spicoli, issue #7289). On the camera itself
/// there are none.
const AT_CAMERA: f64 = 0.9;
/// It stays this near the subject all the same (m), when the photo is taken
/// from afar: the farthest where a new light still lights it as from 5 m
/// ([`reach_for`], within [`REACH`]).
const FROM_SUBJECT: f64 = 10.0;
/// The side of the face a spot leaves (m): a small one, its beam starts at
/// the light. A softbox's face is as deep.
const SPOT_FACE: f32 = 0.1;
/// How far down its smaller versions the most blurred texture is read (0 to
/// 1): at 1 nothing would be left of it but its mean colour.
const MOST_BLURRED: f32 = 0.6;
/// Where a sharp spot's image starts to blur (m): past any reach.
const SHARP: f32 = 1.0e6;
/// The depth a projector's blur grows over (m, `Projector::range`): so long
/// that a spot's texture is as blurred on the subject as on the wall behind.
const BLUR_DEPTH: f32 = 10_000.0;
/// A new prim light's falloff (LLLightParams: 0.75), halved like every
/// local light's (`scene::lights`, DEFERRED_LIGHT_FALLOFF).
const FALLOFF: f32 = 0.75 * 0.5;
/// `PointLight::source_id` of the first placed light: past the ids the
/// traced shadows compare with the faces' objects (rt_shadows.rs
/// `emitter_key`), still followed from a frame to the next as it is moved.
const SOURCE_ID: u32 = 1 << 24;
/// Added to it for the lights of a Director's track (`director::lights`): past
/// any slot, so that none is followed as the user's own of the same number.
pub const TRACK_IDS: u32 = 1 << 8;

/// What a light shines like.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Kind {
    /// All round.
    #[default]
    Bulb,
    /// A round beam, which casts shadows.
    Spot,
    /// A wide beam from a light with a size, whose shadows are soft.
    Softbox,
    /// A cloud of small glowing points, which lights nothing ([`cloud`]).
    Bokeh,
}

impl Kind {
    /// Whether it shines in a beam, which is a projector.
    pub fn beams(self) -> bool {
        matches!(self, Kind::Spot | Kind::Softbox)
    }

    /// What `brightness` is to it: never below 0 for a cloud, which is only
    /// seen. The lamp it was, or will be again, keeps its own.
    pub fn strength(self, brightness: f32) -> f32 {
        if self == Kind::Bokeh { brightness.max(0.0) } else { brightness }
    }
}

/// A light's colour.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum Tint {
    /// From warm to cool, by temperature.
    Kelvin(f32),
    /// Any colour (sRGB).
    Rgb([u8; 3]),
}

/// A new light's temperature (K): a photographer's daylight.
pub const DAYLIGHT: f32 = 5500.0;

impl Default for Tint {
    fn default() -> Self {
        Tint::Kelvin(DAYLIGHT)
    }
}

/// What a spot projects in place of its round beam. Never an asset id: the
/// app looks the texture up each frame, with the rights the agent holds then
/// (`world::inventory::actions::light_texture`), and none is written in the
/// settings with a camera preset.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum LightTexture {
    /// A texture or a snapshot of the inventory, by its item.
    Item(Uuid),
    /// An image of this PC (`World::local_assets`).
    Local(Uuid),
    /// A gobo built into the viewer.
    Gobo(super::gobos::Gobo),
}

impl LightTexture {
    /// Whether a camera preset keeps it: not an image of this PC, a file that
    /// changes, moves, or leaves the list.
    pub fn lasts(&self) -> bool {
        !matches!(self, LightTexture::Local(_))
    }
}

/// A texture read from a file; none for one that cannot be read, rather than
/// no light at all.
fn read_texture<'de, D: Deserializer<'de>>(file: D) -> Result<Option<LightTexture>, D::Error> {
    let value = serde_json::Value::deserialize(file)?;
    Ok(serde_json::from_value(value).ok())
}

/// A studio light of the frame.
#[derive(Debug, Clone, Copy)]
pub struct FrameLight {
    pub light: PointLight,
    /// The texture a spot projects; None, its round beam.
    pub texture: Option<Uuid>,
}

/// What a light stays with.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Stays {
    /// A fixed spot of the world.
    #[default]
    Place,
    /// Our avatar's body, as it moves and turns, in the world and in the
    /// Avatar Studio. Not its animation: a light would shake with it.
    Avatar,
    /// A fixed spot around the Avatar Studio's podium, wherever our avatar is
    /// in the world.
    Studio,
}

impl Stays {
    /// Whether lights of the two can be on one stage: they have then a number
    /// of their own each.
    fn meets(self, other: Stays) -> bool {
        self == other || self == Stays::Avatar || other == Stays::Avatar
    }
}

/// What the position of a light is measured in, and where that is in this
/// frame.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Space {
    /// The world: global metres (the region's corner plus the position in
    /// it), as a camera preset's; the main region's corner is at `origin`.
    World { origin: (u32, u32) },
    /// Metres from `at` (render space), its axes turned by `turn` from the
    /// world's. Our avatar: its root, X ahead of it, tilted with the vehicle it
    /// sits on. Or the Avatar Studio: the middle of its podium's top, X the way
    /// the avatar faced as the Studio opened. So its lights stay on the same
    /// side of the avatar wherever the Studio is opened again, and go with a
    /// seat that moves.
    Held { origin: (u32, u32), at: Vec3, turn: Quat },
}

impl Space {
    /// A light's position in render space, the main region's metres.
    pub fn render(&self, p: [f64; 3]) -> Vec3 {
        match *self {
            Space::World { origin } => from_global(origin, p),
            Space::Held { at, turn, .. } => at + turn * Vec3::from(p.map(|v| v as f32)),
        }
    }

    /// A place of the render space, as a light's position.
    pub fn store(&self, p: Vec3) -> [f64; 3] {
        match *self {
            Space::World { origin } => to_global(origin, p),
            Space::Held { at, turn, .. } => (turn.inverse() * (p - at)).as_dvec3().to_array(),
        }
    }

    /// A light's position in global metres.
    pub fn world(&self, p: [f64; 3]) -> [f64; 3] {
        match *self {
            Space::World { .. } => p,
            Space::Held { origin, .. } => to_global(origin, self.render(p)),
        }
    }

    /// Global metres, as a light's position.
    pub fn store_world(&self, p: [f64; 3]) -> [f64; 3] {
        match *self {
            Space::World { .. } => p,
            Space::Held { origin, .. } => self.store(from_global(origin, p)),
        }
    }

    /// How far its axes are turned from the world's.
    pub fn turn(&self) -> Quat {
        match *self {
            Space::World { .. } => Quat::IDENTITY,
            Space::Held { turn, .. } => turn,
        }
    }
}

/// The stage on screen, the world or the Avatar Studio: where what the lights
/// stay with is in this frame, and which of them are around.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Stage {
    /// The main region's corner.
    pub origin: (u32, u32),
    /// Our avatar's root as it is drawn, and how it is turned (render space).
    pub avatar: (Vec3, Quat),
    /// The Avatar Studio is on screen: the middle of its podium's top, and the
    /// way the avatar faced as it opened (radians).
    pub podium: Option<(Vec3, f32)>,
    /// Where the lights are near or far from: the camera, or the podium.
    pub near: Vec3,
    /// How far from there a light of the world is around.
    pub range: f32,
}

impl Stage {
    /// What a new light stays with.
    pub fn own(&self) -> Stays {
        if self.podium.is_some() { Stays::Studio } else { Stays::Place }
    }

    /// What the position of a light that stays with `stays` is measured in;
    /// None when it is not on this stage: the Avatar Studio does not draw the
    /// places of the world, nor the world the podium.
    pub fn space(&self, stays: Stays) -> Option<Space> {
        let held = |at: Vec3, turn: Quat| Space::Held {
            origin: self.origin,
            at,
            turn,
        };
        match stays {
            Stays::Place => self.podium.is_none().then_some(Space::World { origin: self.origin }),
            Stays::Avatar => Some(held(self.avatar.0, self.avatar.1)),
            Stays::Studio => self.podium.map(|(floor, facing)| held(floor, Quat::from_rotation_z(facing))),
        }
    }

    /// How far `light` is (m); None when it is not around: on the other stage,
    /// or in another place of the world, its light starting further than
    /// `range`. One that stays with the avatar or the podium always is.
    fn away(&self, light: &PlacedLight) -> Option<f32> {
        let at = self.space(light.stays)?.render(light.position);
        let away = at.distance(self.near);
        (light.stays != Stays::Place || away - light.radius() < self.range).then_some(away)
    }

    /// Whether `light` is around.
    pub fn has(&self, light: &PlacedLight) -> bool {
        self.away(light).is_some()
    }
}

/// One studio light. The positions are in the [`Space`] of what it stays
/// with; in a camera preset, metres in the frame of what holds its camera.
///
/// Read from a file, a light without a place (a damaged settings file) is
/// nowhere, and `sanitize` drops it: at the zero of its frame it would shine
/// on the avatar's feet.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PlacedLight {
    /// Its number less one, kept while the others come and go: no other light
    /// that can be on the same stage has it.
    pub slot: u8,
    /// Which light it is, for a camera preset not to give a second time one
    /// that was kept since. The same in every place where a preset gave it;
    /// nil in a file from before, until it is read ([`PlacedLight::name`]).
    #[serde(skip_serializing_if = "Uuid::is_nil")]
    pub id: Uuid,
    pub stays: Stays,
    /// Kept on: it shines outside the photo mode too, and is saved for the
    /// next sessions.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub keep: bool,
    pub on: bool,
    pub kind: Kind,
    pub brightness: f32,
    pub tint: Tint,
    pub reach: f32,
    /// A spot's beam ([`BEAM`]).
    pub beam: f32,
    /// A softbox's own, so that each keeps its width when comparing them.
    pub softbox_beam: f32,
    /// A softbox from edge to edge (m, [`SIZE`]).
    pub size: f32,
    /// How far a spot or a softbox points above its subject (degrees), and to
    /// the right of it seen from the light; 0 and 0, straight at it.
    pub tilt: f32,
    pub turn: f32,
    /// What a spot projects; None, its round beam.
    #[serde(skip_serializing_if = "Option::is_none", deserialize_with = "read_texture")]
    pub texture: Option<LightTexture>,
    /// How far its texture is turned (degrees), clockwise seen from the
    /// light; 0, upright.
    pub roll: f32,
    /// How blurred its texture is ([`BLUR`]).
    pub blur: f32,
    /// What a cloud of bokeh lights is like.
    pub cloud: cloud::Cloud,
    /// Where it was before it became a cloud, or was one no more: the one is
    /// behind the subject and the other lights it, and comparing the types
    /// loses neither place. Of the session only.
    #[serde(skip)]
    pub other_place: Option<[f64; 3]>,
    #[serde(default = "nowhere")]
    pub position: [f64; 3],
    /// What it is aimed at, and what it turns around.
    #[serde(default = "nowhere")]
    pub target: [f64; 3],
}

fn nowhere() -> [f64; 3] {
    [f64::NAN; 3]
}

impl Default for PlacedLight {
    fn default() -> Self {
        Self {
            slot: 0,
            id: Uuid::nil(),
            stays: Stays::Place,
            keep: false,
            on: true,
            kind: Kind::Bulb,
            // (half a prim's most: a face at two or three metres is not
            // burnt out by the first light)
            brightness: 0.5,
            tint: Tint::default(),
            reach: 10.0,
            beam: 45.0,
            softbox_beam: 90.0,
            size: 1.0,
            tilt: 0.0,
            turn: 0.0,
            texture: None,
            roll: 0.0,
            blur: 0.0,
            cloud: cloud::Cloud::default(),
            other_place: None,
            position: [0.0; 3],
            target: [0.0; 3],
        }
    }
}

/// Where a light is, seen from its subject.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Orbit {
    /// Degrees around the subject: 0 on the camera's side, positive to the
    /// camera's right, 180 behind the subject.
    pub around: f32,
    /// Degrees above the subject's level.
    pub height: f32,
    /// Metres from the subject.
    pub distance: f32,
}

/// The reach that lights a subject `away` metres from the light as brightly
/// from near and from far: a light fades with the part of its reach it has
/// come (5 m away, the 10 m of a new light).
fn reach_for(away: f32) -> f32 {
    (away * 2.0).clamp(*REACH.start(), *REACH.end())
}

/// `degrees` within -180 (left out) to 180.
fn wrapped(degrees: f64) -> f64 {
    let turned = degrees.rem_euclid(360.0);
    if turned > 180.0 { turned - 360.0 } else { turned }
}

/// The compass direction of `v`, in degrees; 0 for one straight up or down.
fn azimuth(v: DVec3) -> f64 {
    v.y.atan2(v.x).to_degrees()
}

/// The level direction on the right of someone who looks along `ahead`; None
/// for straight up or down, or so near (0.06 degrees) that rounding would
/// choose it.
fn level_right(ahead: Vec3) -> Option<Vec3> {
    let right = ahead.cross(Vec3::Z);
    (right.length() > 1e-3).then(|| right.normalize())
}

impl PlacedLight {
    /// How far it shines (m): 1.5 times its reach, as a prim light
    /// (`Scene::light_candidates`). A cloud is seen, however far.
    fn radius(&self) -> f32 {
        if self.kind == Kind::Bokeh {
            self.cloud.spread * 0.5
        } else {
            self.reach * 1.5
        }
    }

    /// What follows its light from a frame to the next
    /// (`PointLight::source_id`).
    pub fn source_id(&self) -> u32 {
        SOURCE_ID + u32::from(self.slot)
    }

    /// An id for a light saved before they had one: the same each time it is
    /// read, for a preset to know it again (FNV-1a over what the file says).
    fn name(&mut self) {
        if self.id.is_nil() {
            let text = serde_json::to_vec(self).unwrap_or_default();
            let hash = text.iter().fold(0x6c62_272e_07bb_0142_62b8_2175_6295_c58d_u128, |hash, byte| {
                (hash ^ u128::from(*byte)).wrapping_mul(0x0000_0000_0100_0000_0000_0000_0000_013b)
            });
            self.id = Uuid::from_u128(hash);
        }
    }

    /// Its brightness, as its type has it ([`Kind::strength`]).
    pub fn strength(&self) -> f32 {
        self.kind.strength(self.brightness)
    }

    /// Whether it takes light away.
    pub fn darkens(&self) -> bool {
        self.strength() < 0.0
    }

    /// The light it gives, 1 the brightest prim light's; below 0 what it takes,
    /// of every colour alike.
    fn emitted(&self) -> Vec3 {
        let strength = self.strength();
        if strength < 0.0 {
            Vec3::splat(strength)
        } else {
            tint_linear(self.tint) * strength
        }
    }

    /// Whether it shines: it is on, and neither dark nor black. One that
    /// darkens does.
    pub fn shines(&self) -> bool {
        self.on && self.emitted().abs().max_element() >= 0.001
    }

    /// Whether what is around it has light of it: a cloud is only seen.
    pub fn gives_light(&self) -> bool {
        self.shines() && self.kind != Kind::Bokeh
    }

    /// From the subject to the light; the camera's side of nowhere when the
    /// light is on it.
    fn offset(&self) -> DVec3 {
        DVec3::from(self.position) - DVec3::from(self.target)
    }

    /// At `distance` from the subject along `direction`; the light keeps the
    /// side it is on when `direction` has no length.
    fn place(&mut self, direction: DVec3, distance: f64) {
        let side = self.offset().try_normalize().unwrap_or(DVec3::X);
        let direction = direction.try_normalize().unwrap_or(side);
        let distance = distance.clamp(f64::from(*DISTANCE.start()), f64::from(*DISTANCE.end()));
        self.position = (DVec3::from(self.target) + direction * distance).to_array();
    }

    /// Where it is around its subject, the camera at `eye`.
    pub fn orbit(&self, eye: [f64; 3]) -> Orbit {
        let offset = self.offset();
        let distance = offset.length();
        if distance < 1e-6 {
            return Orbit {
                around: 0.0,
                height: 0.0,
                distance: 0.0,
            };
        }
        let camera = DVec3::from(eye) - DVec3::from(self.target);
        Orbit {
            around: wrapped(azimuth(offset) - azimuth(camera)) as f32,
            height: (offset.z / distance).clamp(-1.0, 1.0).asin().to_degrees() as f32,
            distance: distance as f32,
        }
    }

    /// Move it to `o` around its subject, the camera at `eye`.
    pub fn set_orbit(&mut self, o: Orbit, eye: [f64; 3]) {
        let camera = DVec3::from(eye) - DVec3::from(self.target);
        let around = (azimuth(camera) + f64::from(o.around)).to_radians();
        let height = f64::from(o.height.clamp(*HEIGHT.start(), *HEIGHT.end())).to_radians();
        let direction = DVec3::new(height.cos() * around.cos(), height.cos() * around.sin(), height.sin());
        self.place(direction, f64::from(o.distance));
    }

    /// Put it just in front of the camera (`eye`, [`AT_CAMERA`]), or on the
    /// way to it when the camera is far from the subject ([`FROM_SUBJECT`]).
    /// The reach chosen stays, unless the subject is now out of it.
    pub fn move_to_camera(&mut self, eye: [f64; 3]) {
        let camera = DVec3::from(eye) - DVec3::from(self.target);
        self.place(camera, (camera.length() * AT_CAMERA).min(FROM_SUBJECT));
        let away = self.offset().length() as f32;
        if self.reach < away {
            self.reach = reach_for(away);
        }
    }

    /// Move it to `position` (its handles), kept within [`DISTANCE`] of its
    /// subject.
    pub fn move_to(&mut self, position: [f64; 3]) {
        let offset = DVec3::from(position) - DVec3::from(self.target);
        self.place(offset, offset.length());
    }

    /// Point it straight at `subject`, from where it is.
    pub fn aim_at(&mut self, subject: [f64; 3]) {
        self.target = subject;
        (self.tilt, self.turn) = (0.0, 0.0);
    }

    /// A subject on the light itself (a file: [`DISTANCE`] keeps them apart)
    /// goes a little away, the way the light points from there, straight down
    /// when they are on the very same place ([`PlacedLight::aim`]): down is
    /// another way in a space that leans. The light and its beam stay.
    fn part_from_subject(&mut self) {
        let least = f64::from(*DISTANCE.start());
        if self.offset().length() < least {
            let ahead = (-self.offset()).try_normalize().unwrap_or(DVec3::NEG_Z);
            self.target = (DVec3::from(self.position) + ahead * least).to_array();
        }
    }

    /// The beam of its type ([`BEAM`]); a bulb has none, and gives the spot's.
    pub fn beam_mut(&mut self) -> &mut f32 {
        match self.kind {
            Kind::Softbox => &mut self.softbox_beam,
            Kind::Bulb | Kind::Spot | Kind::Bokeh => &mut self.beam,
        }
    }

    /// Make it a light of type `kind`, the camera at `eye`. One that becomes a
    /// cloud goes behind its subject, and one that is no longer a cloud back to
    /// the camera's side: where it was the last time, if it was.
    pub fn become_kind(&mut self, kind: Kind, eye: [f64; 3]) {
        let turns = (self.kind == Kind::Bokeh) != (kind == Kind::Bokeh);
        self.kind = kind;
        if !turns {
            return;
        }
        match self.other_place.replace(self.position) {
            Some(back) => self.move_to(back),
            None if kind == Kind::Bokeh => self.move_behind(eye, cloud::BEHIND),
            None => self.move_to_camera(eye),
        }
    }

    /// Where a spot or a softbox points: its subject, then `turn` to the side
    /// and `tilt` up from there. And the direction on its right, level with
    /// the light.
    fn aim(&self) -> (Vec3, Vec3) {
        let ahead = (-self.offset()).as_vec3().try_normalize().unwrap_or(Vec3::NEG_Z);
        // (straight up or down there is no side: any will do)
        let right = level_right(ahead).unwrap_or(Vec3::X);
        let up = right.cross(ahead);
        let (tilt, turn) = (self.tilt.to_radians(), self.turn.to_radians());
        let aim = (ahead * turn.cos() + right * turn.sin()) * tilt.cos() + up * tilt.sin();
        (aim.normalize(), right * turn.cos() - ahead * turn.sin())
    }

    /// A spot's or a softbox's rotation, as a prim projector's: it shines
    /// along its -Z, the top of a spot's texture at its +Y. The texture stands
    /// upright wherever the light is and wherever it points, then `roll` turns
    /// it.
    fn rotation(&self) -> Quat {
        let (ahead, side) = self.aim();
        // (pointing straight up or down nothing is upright: its own side)
        let right = level_right(ahead).unwrap_or(side);
        let upright = Quat::from_mat3(&Mat3::from_cols(right, right.cross(ahead), -ahead));
        Quat::from_axis_angle(ahead, self.roll.to_radians()) * upright
    }

    /// The light as it is measured from something else: `place` gives its
    /// position and its subject there, `turn` how the axes it was measured in
    /// are turned from the new ones. Its beam and its texture stay as they are.
    pub fn moved(mut self, turn: Quat, place: impl Fn([f64; 3]) -> [f64; 3]) -> Self {
        self.part_from_subject();
        let rotation = turn * self.rotation();
        (self.position, self.target) = (place(self.position), place(self.target));
        self.other_place = self.other_place.map(&place);
        self.point(rotation);
        self
    }

    /// The angles that give it `rotation` ([`PlacedLight::rotation`]) from
    /// where it is now, for a beam and a texture that stay as they are when
    /// what the light is measured from leans another way: `tilt` and `turn`
    /// count from the level of that space, and its texture stands upright in
    /// it.
    fn point(&mut self, rotation: Quat) {
        if self.rotation().angle_between(rotation) < 1e-3 {
            return;
        }
        (self.tilt, self.turn, self.roll) = (0.0, 0.0, 0.0);
        let (ahead, right) = self.aim();
        let beam = rotation * Vec3::NEG_Z;
        self.tilt = beam.dot(right.cross(ahead)).clamp(-1.0, 1.0).asin().to_degrees();
        // (a beam never points behind its light, [`ANGLE`]: one at a right
        // angle must not come out past it by a rounding, for `mend` would
        // turn its texture)
        self.turn = beam.dot(right).atan2(beam.dot(ahead).max(0.0)).to_degrees();
        let rolled = rotation * self.rotation().inverse();
        let half = rolled.xyz().dot(beam).atan2(rolled.w);
        self.roll = wrapped(f64::from(2.0 * half.to_degrees())) as f32;
    }

    /// The frame's light, its positions in `space`, a spot through
    /// `texture`, else the round beam, in texture slot `beam` (the scene
    /// gives the texture its own slot); None for one that is off or gives
    /// no light, as a cloud. The arithmetic of a prim's light
    /// (`Scene::light_candidates`): 1.5 times its radius, 3.25 for the PBR
    /// intensity.
    pub fn frame_light(&self, space: &Space, beam: u32, texture: Option<Uuid>) -> Option<FrameLight> {
        if !self.gives_light() {
            return None;
        }
        let color = self.emitted();
        let position = space.render(self.position);
        let radius = self.radius();
        let texture = texture.filter(|_| self.kind == Kind::Spot);
        let projector = self.kind.beams().then(|| {
            let softbox = self.kind == Kind::Softbox;
            let angle = if softbox { self.softbox_beam } else { self.beam }.to_radians();
            // The apex stands behind the face by half its side over the
            // tangent of half the beam. A softbox's shadows are measured
            // from the apex, and its traced rays go up to it, so it has to be
            // at the lamp: its face's sides follow its beam.
            let face = if softbox {
                let side = SPOT_FACE * (angle * 0.5).tan();
                Vec3::new(side, side, SPOT_FACE)
            } else {
                Vec3::splat(SPOT_FACE)
            };
            let params = Vec3::new(angle, SHARP, 0.0);
            let mut projector = Projector::new(position, space.turn() * self.rotation(), face, radius, params, beam);
            if softbox {
                projector.light_radius = self.size * 0.5;
            }
            if texture.is_some() && self.blur > 0.0 {
                projector.focus = -self.blur * MOST_BLURRED * BLUR_DEPTH;
                projector.range = BLUR_DEPTH;
            }
            projector
        });
        Some(FrameLight {
            light: PointLight {
                position,
                radius,
                color: color * 3.25,
                falloff: FALLOFF,
                projector,
                source_radius: 0.0,
                source_id: self.source_id(),
            },
            texture,
        })
    }
}

/// A spot goes back to the round beam (its texture is not there): sharp all
/// along, as it has its own soft edge, and a blurred one would show the
/// square of the frustum.
pub fn sharpen(projector: &mut Projector) {
    projector.focus = SHARP;
}

/// A softbox casts a spot's plain shadow (`App::placed_soft`): it keeps its
/// wide beam, without the size that softens its shadows.
pub fn harden(projector: &mut Projector) {
    projector.light_radius = 0.0;
}

/// Whether a frame's light is a studio light's.
pub fn is_placed(light: &PointLight) -> bool {
    light.source_id >= SOURCE_ID
}

/// Every studio light of the session, wherever it stays, and what the page
/// shows of the stage on screen.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct PlacedLights {
    pub lights: Vec<PlacedLight>,
    /// The slot of the light the page's rows and the handles move, on the
    /// stage on screen.
    pub selected: Option<u8>,
    /// "Only studio lights" of the stage on screen: the world's lights, prims'
    /// and worn, are left out while these shine or could (`App::placed_only`).
    /// Of the stage, not of a light: it stays when the last one goes.
    pub only: bool,
    /// The same two of the other stage.
    away: (Option<u8>, bool),
    /// The stage on screen is the Avatar Studio.
    studio: bool,
}

impl PlacedLights {
    /// Lights of the world to be shown or edited apart from the user's own (a
    /// Director's track, `director::lights`), the one of slot `selected` open.
    pub fn of(lights: Vec<PlacedLight>, selected: Option<u8>) -> Self {
        Self {
            lights,
            selected,
            ..Self::default()
        }
    }

    /// The stage on screen, the Avatar Studio or the world: the page shows
    /// its own light and its own switch. True when it was the other.
    pub fn show(&mut self, studio: bool) -> bool {
        if self.studio == studio {
            return false;
        }
        self.studio = studio;
        let shown = (self.selected, self.only);
        (self.selected, self.only) = std::mem::replace(&mut self.away, shown);
        true
    }

    /// No light is left on either stage, nor a switch on.
    pub fn clear(&mut self) {
        *self = Self {
            studio: self.studio,
            ..Self::default()
        };
    }

    /// Where the light `slot` of the stage on screen is in the list: the
    /// other stage's lights have numbers of their own.
    fn index(&self, slot: u8) -> Option<usize> {
        let away = if self.studio { Stays::Place } else { Stays::Studio };
        self.lights.iter().position(|l| l.slot == slot && l.stays != away)
    }

    /// The light `slot` of the stage on screen.
    pub fn light_mut(&mut self, slot: u8) -> Option<&mut PlacedLight> {
        let i = self.index(slot)?;
        self.lights.get_mut(i)
    }

    /// The light the page shows.
    pub fn current(&mut self) -> Option<&mut PlacedLight> {
        self.light_mut(self.selected?)
    }

    /// The lights around, by their number.
    pub fn here<'a>(&'a self, stage: &'a Stage) -> impl Iterator<Item = &'a PlacedLight> {
        self.lights.iter().filter(|l| stage.has(l))
    }

    /// A number for a light that stays with `stays`: `wished`, or the first
    /// one free.
    fn number(&self, stays: Stays, wished: u8) -> Option<u8> {
        let free = |slot: &u8| self.lights.iter().all(|l| l.slot != *slot || !l.stays.meets(stays));
        std::iter::once(wished).chain(0..=u8::MAX).find(free)
    }

    fn put(&mut self, light: PlacedLight) {
        self.lights.push(light);
        self.lights.sort_by_key(|l| l.slot);
    }

    /// A new light at the camera (`eye`) aimed at `subject` (render space),
    /// which it reaches from there, selected; None when there are [`MAX`]
    /// around already.
    pub fn add(&mut self, stage: &Stage, eye: Vec3, subject: Vec3) -> Option<u8> {
        if self.here(stage).count() >= MAX {
            return None;
        }
        let stays = stage.own();
        let space = stage.space(stays)?;
        let slot = self.number(stays, 0)?;
        let subject = space.store(subject);
        let mut light = PlacedLight {
            slot,
            id: Uuid::new_v4(),
            stays,
            position: subject,
            target: subject,
            ..Default::default()
        };
        light.move_to_camera(space.store(eye));
        light.reach = light.reach.max(reach_for(light.offset().length() as f32));
        self.put(light);
        self.selected = Some(slot);
        Some(slot)
    }

    /// The light `slot` stays with `stays` from now on, where it is at this
    /// moment. It is left as it was when no number is free for it there.
    pub fn stay(&mut self, stage: &Stage, slot: u8, stays: Stays) {
        let Some(i) = self.index(slot).filter(|i| self.lights[*i].stays != stays) else {
            return;
        };
        let (Some(from), Some(to)) = (stage.space(self.lights[i].stays), stage.space(stays)) else {
            return;
        };
        let mut light = self.lights.remove(i);
        // (the other stage may have a light of this number, which it meets now)
        let Some(number) = self.number(stays, slot) else {
            self.put(light);
            return;
        };
        light = light.moved(to.turn().inverse() * from.turn(), |p| to.store(from.render(p)));
        light.stays = stays;
        light.slot = number;
        if self.selected == Some(slot) {
            self.selected = Some(light.slot);
        }
        self.put(light);
    }

    /// Take a light away. No other one opens in its place: its bin would come
    /// under the pointer, and a double-click would remove two.
    pub fn remove(&mut self, slot: u8) {
        if let Some(i) = self.index(slot) {
            self.lights.remove(i);
        }
        if self.selected == Some(slot) {
            self.selected = None;
        }
    }

    /// Whether `light` was left in another place of the world. In the Avatar
    /// Studio, none is told of: its lights are counted apart.
    fn left(stage: &Stage, light: &PlacedLight) -> bool {
        stage.podium.is_none() && light.stays == Stays::Place && !stage.has(light)
    }

    /// How many lights were left in other places.
    pub fn elsewhere(&self, stage: &Stage) -> usize {
        self.lights.iter().filter(|l| Self::left(stage, l)).count()
    }

    /// Take those away.
    pub fn remove_elsewhere(&mut self, stage: &Stage) {
        self.lights.retain(|l| !Self::left(stage, l));
    }

    /// A camera preset's lights, measured from what they stay with, in the
    /// place of those around that are not kept; the first one is shown. A light
    /// kept around is not given a second time. How many had no room.
    pub fn give(&mut self, stage: &Stage, lights: Vec<PlacedLight>) -> usize {
        self.lights.retain(|l| l.keep || !stage.has(l));
        self.selected = None;
        let mut left_out = 0;
        for light in lights {
            let kept = |l: &PlacedLight| l.keep && l.id == light.id && !l.id.is_nil();
            if self.here(stage).any(kept) {
                continue;
            }
            let room = self.here(stage).count() < MAX;
            let Some(slot) = self.number(light.stays, light.slot).filter(|_| room) else {
                left_out += 1;
                continue;
            };
            self.put(PlacedLight {
                slot,
                id: if light.id.is_nil() { Uuid::new_v4() } else { light.id },
                keep: false,
                ..light
            });
            self.selected = self.selected.or(Some(slot));
        }
        left_out
    }

    /// The lights kept for the next sessions.
    pub fn kept(&self) -> impl Iterator<Item = &PlacedLight> {
        self.lights.iter().filter(|l| l.keep)
    }

    /// The lights around for a camera preset to keep: when there are more than
    /// it can, those that shine, the nearest first.
    pub fn picture(&self, stage: &Stage) -> Vec<PlacedLight> {
        let mut lights: Vec<_> = self.lights.iter().filter_map(|l| Some((stage.away(l)?, *l))).collect();
        if lights.len() > MAX {
            lights.sort_by(|a, b| b.1.shines().cmp(&a.1.shines()).then(a.0.total_cmp(&b.0)));
            lights.truncate(MAX);
            lights.sort_by_key(|(_, l)| l.slot);
        }
        lights.into_iter().map(|(_, l)| l).collect()
    }

    /// The lights kept in an earlier session ([`mend_kept`]), beside those
    /// placed since. None of these is one of those, even with the same id: a
    /// preset gives the same light in several places. Those no number is free
    /// for are given back.
    #[must_use]
    pub fn restore(&mut self, mut lights: Vec<PlacedLight>) -> Vec<PlacedLight> {
        lights.retain(|light| {
            let slot = self.number(light.stays, light.slot);
            if let Some(slot) = slot {
                self.put(PlacedLight { slot, ..*light });
            }
            slot.is_none()
        });
        lights
    }

    /// A number is free for a light that stays with `stays`: `number`, in one
    /// pass over the list, for what asks at every frame.
    pub fn has_number(&self, stays: Stays) -> bool {
        let mut taken = [false; u8::MAX as usize + 1];
        for light in self.lights.iter().filter(|l| l.stays.meets(stays)) {
            taken[usize::from(light.slot)] = true;
        }
        taken.contains(&false)
    }

    /// The lights that shine around, kept ones alone with `kept_only`, and what
    /// each one's place is measured in; the nearest [`MAX`].
    fn shining(&self, stage: &Stage, kept_only: bool) -> impl Iterator<Item = (&PlacedLight, Space)> {
        let shines = |l: &'_ PlacedLight| stage.away(l).filter(|_| l.shines() && (l.keep || !kept_only));
        let mut lights: Vec<_> = self
            .lights
            .iter()
            .filter_map(|l| Some((shines(l)?, l, stage.space(l.stays)?)))
            .collect();
        if lights.len() > MAX {
            lights.sort_by(|a, b| a.0.total_cmp(&b.0));
            lights.truncate(MAX);
        }
        lights.into_iter().map(|(_, light, space)| (light, space))
    }

    /// The points of the frame's clouds of bokeh lights, of those that shine
    /// ([`PlacedLights::frame_lights`]).
    pub fn glows(&self, stage: &Stage, kept_only: bool) -> Vec<cloud::Glow> {
        let mut points = Vec::new();
        for (light, space) in self.shining(stage, kept_only) {
            light.glows(&space, &mut points);
        }
        points
    }

    /// The frame's lights (`PlacedLight::frame_light`): those that shine
    /// around, kept ones alone with `kept_only`, as the world's lights
    /// (`Scene::light_candidates`); the nearest [`MAX`], a cloud being one of
    /// them. `texture` looks up what a spot projects.
    pub fn frame_lights(
        &self,
        stage: &Stage,
        beam: u32,
        kept_only: bool,
        texture: &dyn Fn(LightTexture) -> Option<Uuid>,
    ) -> Vec<FrameLight> {
        self.shining(stage, kept_only)
            .filter_map(|(l, space)| l.frame_light(&space, beam, l.texture.and_then(texture)))
            .collect()
    }
}

/// A camera preset's lights as read from a file: [`mend`], [`MAX`] at most,
/// each with a slot of its own.
pub fn sanitize(lights: &mut Vec<PlacedLight>) {
    mend(lights);
    lights.truncate(MAX);
    for (slot, l) in lights.iter_mut().enumerate() {
        l.slot = slot as u8;
        l.name();
    }
}

/// Lights kept in an earlier session, as read from their file: [`mend`],
/// [`MOST_READ`] at most. One measured from the avatar or the podium and
/// further than anything can be put from there ([`HELD_REACH`]) is damaged.
pub fn mend_kept(lights: &mut Vec<PlacedLight>) {
    mend(lights);
    lights.retain(within_reach);
    lights.truncate(MOST_READ);
    for l in lights {
        l.keep = true;
        l.name();
    }
}

/// The lights of a Director's track, as read from its file
/// (`director::lights`): as those kept, but none of the Avatar Studio, and by
/// their slots, one each, of the [`MAX`] first.
pub fn mend_track(lights: &mut Vec<PlacedLight>) {
    mend(lights);
    lights.retain(|l| usize::from(l.slot) < MAX && l.stays != Stays::Studio && within_reach(l));
    lights.sort_by_key(|l| l.slot);
    lights.dedup_by_key(|l| l.slot);
    for l in lights {
        l.keep = false;
        l.name();
    }
}

/// A light measured from the avatar or the podium is where something can be put
/// from there.
fn within_reach(light: &PlacedLight) -> bool {
    let near = |p: &[f64; 3]| p.iter().all(|v| v.abs() < HELD_REACH);
    light.stays == Stays::Place || near(&light.position) && near(&light.target)
}

/// `v` in `range`, or `or` for what is no number.
fn within(v: f32, range: RangeInclusive<f32>, or: f32) -> f32 {
    if v.is_finite() { v.clamp(*range.start(), *range.end()) } else { or }
}

/// A brightness read from a file.
pub fn mend_brightness(brightness: f32) -> f32 {
    within(brightness, BRIGHTNESS, PlacedLight::default().brightness)
}

/// A colour read from a file.
pub fn mend_tint(tint: Tint) -> Tint {
    match tint {
        Tint::Kelvin(k) => Tint::Kelvin(within(k, KELVIN, DAYLIGHT)),
        Tint::Rgb(_) => tint,
    }
}

/// Lights read from a file: the values in their ranges, those without a
/// place dropped.
fn mend(lights: &mut Vec<PlacedLight>) {
    lights.retain(|l| l.position.iter().chain(&l.target).all(|v| v.is_finite()));
    let fresh = PlacedLight::default();
    for l in lights {
        l.brightness = mend_brightness(l.brightness);
        l.tint = mend_tint(l.tint);
        l.reach = within(l.reach, REACH, fresh.reach);
        l.beam = within(l.beam, BEAM, fresh.beam);
        l.softbox_beam = within(l.softbox_beam, BEAM, fresh.softbox_beam);
        l.size = within(l.size, SIZE, fresh.size);
        l.tilt = within(l.tilt, ANGLE, fresh.tilt);
        l.turn = within(l.turn, ANGLE, fresh.turn);
        l.roll = within(l.roll, ROLL, fresh.roll);
        l.blur = within(l.blur, BLUR, fresh.blur);
        l.cloud.mend();
        l.texture = l.texture.filter(LightTexture::lasts);
    }
}

/// A light's colour in linear light. A temperature has its largest channel
/// at 1: the brightness alone says how much light there is. A colour of one's
/// own is taken as it is, like a prim light's: a dark one gives less light.
pub fn tint_linear(tint: Tint) -> Vec3 {
    match tint {
        Tint::Kelvin(k) => kelvin_linear(k),
        Tint::Rgb(c) => Vec3::from(c.map(egui::ecolor::linear_f32_from_gamma_u8)),
    }
}

/// The colour nearest to `linear` there is ([`tint_linear`]).
pub fn tint_of(linear: Vec3) -> Tint {
    Tint::Rgb(linear.to_array().map(egui::ecolor::gamma_u8_from_linear_f32))
}

/// The sRGB swatch of a colour ([`tint_linear`]).
pub fn tint_srgb(tint: Tint) -> [u8; 3] {
    match tint {
        Tint::Rgb(c) => c,
        Tint::Kelvin(k) => kelvin_linear(k).to_array().map(egui::ecolor::gamma_u8_from_linear_f32),
    }
}

/// The colour of a black body at `kelvin`, in linear sRGB: the cubic
/// approximation of the Planckian locus of Kim et al. (2002), good from
/// 1,667 to 25,000 K, then CIE xyY to sRGB (IEC 61966-2-1).
fn kelvin_linear(kelvin: f32) -> Vec3 {
    let t = f64::from(kelvin.clamp(*KELVIN.start(), *KELVIN.end()));
    let (i, i2, i3) = (1e3 / t, 1e6 / (t * t), 1e9 / (t * t * t));
    let x = if t <= 4000.0 {
        -0.266_123_9 * i3 - 0.234_358_9 * i2 + 0.877_695_6 * i + 0.179_910
    } else {
        -3.025_846_9 * i3 + 2.107_037_9 * i2 + 0.222_634_7 * i + 0.240_390
    };
    let y = if t <= 2222.0 {
        ((-1.106_381_4 * x - 1.348_110_2) * x + 2.185_558_32) * x - 0.202_196_83
    } else if t <= 4000.0 {
        ((-0.954_947_6 * x - 1.374_185_93) * x + 2.091_370_15) * x - 0.167_488_67
    } else {
        ((3.081_758 * x - 5.873_386_7) * x + 3.751_129_97) * x - 0.370_014_83
    };
    let (cx, cz) = (x / y, (1.0 - x - y) / y);
    let rgb = DVec3::new(
        3.240_6 * cx - 1.537_2 - 0.498_6 * cz,
        -0.968_9 * cx + 1.875_8 + 0.041_5 * cz,
        0.055_7 * cx - 0.204_0 + 1.057_0 * cz,
    )
    .max(DVec3::ZERO);
    (rgb / rgb.max_element()).as_vec3()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A subject at the middle of a region far from the grid's corner, and a
    /// camera 4 m west of it: it looks east, its right is south.
    const SUBJECT: [f64; 3] = [256_128.0, 256_128.0, 25.0];
    const EYE: [f64; 3] = [256_124.0, 256_128.0, 25.0];
    const ORIGIN: (u32, u32) = (256_000, 256_000);
    const WORLD: Space = Space::World { origin: ORIGIN };
    /// The world, seen from [`EYE`], our avatar at the subject and facing east.
    const STAGE: Stage = Stage {
        origin: ORIGIN,
        avatar: (Vec3::new(128.0, 128.0, 24.0), Quat::IDENTITY),
        podium: None,
        near: Vec3::new(124.0, 128.0, 25.0),
        range: 128.0,
    };

    /// The Avatar Studio, its podium's top at `floor`.
    fn podium(floor: Vec3, facing: f32) -> Stage {
        Stage {
            podium: Some((floor, facing)),
            near: floor,
            range: f32::INFINITY,
            ..STAGE
        }
    }

    fn add(lights: &mut PlacedLights, eye: [f64; 3], subject: [f64; 3]) -> Option<u8> {
        lights.add(&STAGE, from_global(ORIGIN, eye), from_global(ORIGIN, subject))
    }

    /// One light at the camera, the same each time.
    fn one() -> PlacedLight {
        let mut lights = PlacedLights::default();
        add(&mut lights, EYE, SUBJECT).expect("room for one");
        assert!(!lights.lights[0].id.is_nil());
        PlacedLight {
            id: Uuid::from_u128(0x11D),
            ..lights.lights[0]
        }
    }

    fn drawn(l: &PlacedLight) -> Option<PointLight> {
        l.frame_light(&WORLD, 7, None).map(|f| f.light)
    }

    fn near(a: [f64; 3], b: [f64; 3]) -> bool {
        DVec3::from(a).distance(DVec3::from(b)) < 1e-3
    }

    /// Just in front of the camera, at nine tenths of its 4 m.
    #[test]
    fn a_new_light_is_at_the_camera_and_never_far_from_the_subject() {
        assert!(near(one().position, [256_124.4, 256_128.0, 25.0]), "{:?}", one().position);
        assert_eq!(one().target, SUBJECT);
        // a photo taken from 40 m: 10 m from the subject, on the camera's side
        let mut lights = PlacedLights::default();
        add(&mut lights, [256_088.0, 256_128.0, 25.0], SUBJECT);
        assert!(near(lights.lights[0].position, [256_118.0, 256_128.0, 25.0]));
        // the camera on the subject: somewhere, at the least distance
        add(&mut lights, SUBJECT, SUBJECT);
        let o = lights.lights[1].orbit(EYE);
        assert!((o.distance - 0.3).abs() < 1e-4, "{o:?}");
    }

    /// Past 5 m, a new light's reach grows with its distance from the subject,
    /// which is as brightly lit wherever the camera is. Nearer, the reach is a
    /// new light's own.
    #[test]
    fn a_new_light_reaches_the_subject_from_any_camera() {
        let from = |away: f64| {
            let mut lights = PlacedLights::default();
            add(&mut lights, [SUBJECT[0] - away, SUBJECT[1], SUBJECT[2]], SUBJECT);
            let l = lights.lights[0];
            (l.orbit(EYE).distance, l.reach)
        };
        for away in [0.5, 2.0, 5.5] {
            assert_eq!(from(away).1, PlacedLight::default().reach, "{away}");
        }
        for away in [6.0, 9.0, 11.0, 12.0, 40.0, 500.0] {
            let (distance, reach) = from(away);
            assert!(
                (reach / distance - 2.0).abs() < 1e-3,
                "{away}: {reach} m of reach from {distance} m"
            );
            assert!(REACH.contains(&reach), "{away}: {reach}");
        }
    }

    /// Moved to the camera, a light keeps the reach chosen for it as long as
    /// it gets to the subject.
    #[test]
    fn moved_to_the_camera_a_light_keeps_its_reach_or_gets_to_the_subject() {
        let moved = |reach: f32, away: f64| {
            let mut l = PlacedLight { reach, ..one() };
            l.move_to_camera([SUBJECT[0] - away, SUBJECT[1], SUBJECT[2]]);
            l.reach
        };
        // 3.6 m, then 9 m, then 10 m from it
        assert_eq!(moved(4.0, 4.0), 4.0);
        assert_eq!(moved(20.0, 4.0), 20.0);
        assert_eq!(moved(9.5, 10.0), 9.5);
        assert!((moved(4.0, 10.0) - 18.0).abs() < 1e-3);
        assert_eq!(moved(4.0, 60.0), 20.0);
    }

    #[test]
    fn around_counts_from_the_camera_towards_its_right() {
        let mut l = one();
        let at = |around: f32, height: f32, distance: f32| Orbit { around, height, distance };
        l.set_orbit(at(90.0, 0.0, 2.0), EYE);
        assert!(near(l.position, [256_128.0, 256_126.0, 25.0]), "south: {:?}", l.position);
        l.set_orbit(at(180.0, 0.0, 2.0), EYE);
        assert!(near(l.position, [256_130.0, 256_128.0, 25.0]), "behind: {:?}", l.position);
        l.set_orbit(at(0.0, 30.0, 2.0), EYE);
        assert!((l.position[2] - 26.0).abs() < 1e-3, "above: {:?}", l.position);
    }

    #[test]
    fn the_sliders_read_back_what_they_set() {
        let mut l = one();
        for around in [-179.0, -120.0, -45.0, 0.0, 15.0, 90.0, 135.0, 180.0] {
            for (height, distance) in [(-60.0, 0.5), (0.0, 2.5), (45.0, 7.0), (89.0, 20.0)] {
                let asked = Orbit { around, height, distance };
                l.set_orbit(asked, EYE);
                let o = l.orbit(EYE);
                let turned = wrapped(f64::from(o.around - around)).abs();
                assert!(turned < 0.05, "{asked:?} read {o:?}");
                assert!((o.height - height).abs() < 0.01, "{asked:?} read {o:?}");
                assert!((o.distance - distance).abs() < 0.01, "{asked:?} read {o:?}");
            }
        }
    }

    #[test]
    fn a_camera_above_or_on_the_subject_still_gives_a_place() {
        for eye in [[SUBJECT[0], SUBJECT[1], 45.0], SUBJECT] {
            let mut l = one();
            let asked = Orbit {
                around: 30.0,
                height: 20.0,
                distance: 3.0,
            };
            l.set_orbit(asked, eye);
            let o = l.orbit(eye);
            assert!((o.around - 30.0).abs() < 0.05 && (o.height - 20.0).abs() < 0.05, "{o:?}");
        }
    }

    #[test]
    fn a_light_dragged_onto_its_subject_keeps_its_side() {
        let mut l = one();
        l.kind = Kind::Spot;
        l.move_to(SUBJECT);
        assert!(near(l.position, [256_127.7, 256_128.0, 25.0]), "{:?}", l.position);
        l.move_to([256_028.0, 256_128.0, 25.0]);
        assert!(near(l.position, [256_108.0, 256_128.0, 25.0]), "20 m at most: {:?}", l.position);
        // on it all the same (a file): it still has a direction
        l.position = l.target;
        assert_eq!(l.orbit(EYE).distance, 0.0);
        let p = drawn(&l).unwrap().projector.unwrap();
        assert!(p.direction.is_finite() && p.matrix.is_finite());
    }

    #[test]
    fn slots_are_kept_and_one_light_too_many_is_refused() {
        let mut lights = PlacedLights::default();
        for slot in 0..8 {
            assert_eq!(add(&mut lights, EYE, SUBJECT), Some(slot));
        }
        assert_eq!(add(&mut lights, EYE, SUBJECT), None);
        lights.selected = Some(1);
        lights.remove(1);
        assert_eq!(lights.lights.iter().map(|l| l.slot).collect::<Vec<_>>(), [0, 2, 3, 4, 5, 6, 7]);
        assert_eq!(lights.selected, None, "no other light opens under the pointer");
        assert_eq!(add(&mut lights, EYE, SUBJECT), Some(1), "the free number is taken again");
        assert_eq!(lights.lights.iter().map(|l| l.slot).collect::<Vec<_>>(), [0, 1, 2, 3, 4, 5, 6, 7]);
        // another one removed leaves the open one open
        lights.selected = Some(2);
        lights.remove(3);
        assert_eq!(lights.selected, Some(2));
        for slot in 0..8 {
            lights.remove(slot);
        }
        assert_eq!((lights.lights.len(), lights.selected), (0, None));
        assert!(lights.current().is_none());
    }

    /// A gobo of a newer viewer, unknown here: the light keeps its beam.
    #[test]
    fn a_gobo_is_read_by_its_name_and_an_unknown_one_is_no_texture() {
        use crate::snapshot::gobos::Gobo;
        let light = PlacedLight {
            kind: Kind::Spot,
            texture: Some(LightTexture::Gobo(Gobo::Window)),
            position: EYE,
            target: SUBJECT,
            ..Default::default()
        };
        let text = serde_json::to_string(&light).unwrap();
        assert!(text.contains(r#"{"Gobo":"Window"}"#), "{text}");
        assert_eq!(serde_json::from_str::<PlacedLight>(&text).unwrap(), light);
        let newer = text.replace(r#""Window""#, r#""Lighthouse""#);
        let read = serde_json::from_str::<PlacedLight>(&newer).unwrap();
        assert_eq!(read, PlacedLight { texture: None, ..light });
    }

    #[test]
    fn the_switch_stays_whatever_lights_come_and_go() {
        let mut lights = PlacedLights::default();
        assert!(!lights.only, "the world's lights shine by default");
        lights.only = true;
        add(&mut lights, EYE, SUBJECT);
        let given = lights.lights.clone();
        lights.remove(0);
        assert!(lights.only && lights.lights.is_empty());
        assert_eq!(lights.give(&STAGE, given), 0);
        assert!(lights.only && lights.lights.len() == 1);
    }

    /// Each stage keeps its lights and the one open, whatever is done to the
    /// other's: eight each.
    #[test]
    fn the_studios_lights_and_the_worlds_do_not_mix() {
        let floor = Vec3::new(128.0, 128.0, 24.0);
        let stage = podium(floor, 0.4);
        let mut lights = PlacedLights::default();
        for _ in 0..MAX {
            add(&mut lights, EYE, SUBJECT);
        }
        (lights.selected, lights.only) = (Some(3), true);
        let here = |lights: &PlacedLights, stage: &Stage| lights.here(stage).map(|l| (l.slot, l.stays)).collect::<Vec<_>>();
        let world = here(&lights, &STAGE);
        assert_eq!(world.len(), MAX);
        assert!(!lights.show(false), "it is the world already");
        assert!(lights.show(true));
        assert!(here(&lights, &stage).is_empty(), "the Studio starts with none");
        assert_eq!((lights.selected, lights.only), (None, false));
        let added = lights.add(&stage, floor + Vec3::new(3.0, 0.0, 2.0), floor + Vec3::Z * 1.6);
        assert_eq!(added, Some(0), "counted apart");
        assert_eq!(here(&lights, &stage), [(0, Stays::Studio)]);
        assert_eq!(lights.elsewhere(&stage), 0, "the world's are not told of there");
        assert_eq!(
            lights.current().map(|l| l.stays),
            Some(Stays::Studio),
            "not the world's of the same number"
        );
        assert!(!lights.show(true));
        assert!(lights.show(false));
        assert_eq!((here(&lights, &STAGE), lights.selected, lights.only), (world, Some(3), true));
        assert_eq!(lights.current().map(|l| (l.slot, l.stays)), Some((3, Stays::Place)));
        // the world's taken away, one by one or by a preset without a light
        lights.remove(0);
        lights.give(&STAGE, Vec::new());
        assert!(here(&lights, &STAGE).is_empty());
        lights.show(true);
        assert_eq!((here(&lights, &stage), lights.selected), (vec![(0, Stays::Studio)], Some(0)));
        // the logout, from the Studio or the world, with lights in both
        for studio in [true, false] {
            lights.show(false);
            add(&mut lights, EYE, SUBJECT);
            lights.show(true);
            (lights.selected, lights.only) = (Some(0), true);
            lights.show(studio);
            lights.clear();
            for shown in [true, false] {
                lights.show(shown);
                let left = (lights.lights.len(), lights.selected, lights.only);
                assert_eq!(left, (0, None, false), "from the Studio: {studio}, in the Studio: {shown}");
            }
        }
    }

    fn shown(lights: &PlacedLights, stage: &Stage, kept_only: bool) -> Vec<u32> {
        let drawn = lights.frame_lights(stage, 7, kept_only, &|_| None);
        drawn.iter().map(|l| l.light.source_id - SOURCE_ID).collect()
    }

    /// Where a light shines, by what it stays with, and when, by "Keep on":
    /// the two tables of the design (AV-5322).
    #[test]
    fn a_light_shines_where_it_stays_and_when_it_is_asked_to() {
        let studio = podium(Vec3::new(128.0, 128.0, 24.0), 0.0);
        let elsewhere = Stage {
            origin: (300_032, 280_064),
            ..STAGE
        };
        for (stays, world, away, in_studio) in [
            (Stays::Place, true, false, false),
            (Stays::Avatar, true, true, true),
            (Stays::Studio, false, false, true),
        ] {
            for keep in [false, true] {
                let position = match stays {
                    Stays::Place => EYE,
                    _ => [3.0, 0.0, 1.0],
                };
                let light = PlacedLight {
                    stays,
                    keep,
                    position,
                    ..one()
                };
                let lights = PlacedLights {
                    lights: vec![light],
                    ..Default::default()
                };
                for (stage, expected) in [(&STAGE, world), (&elsewhere, away), (&studio, in_studio)] {
                    let asked = [false, true].map(|kept_only| shown(&lights, stage, kept_only).len());
                    assert_eq!(
                        asked,
                        [usize::from(expected), usize::from(expected && keep)],
                        "{stays:?} {keep} {stage:?}"
                    );
                }
            }
        }
    }

    /// Between two lit places more than eight are around: the nearest shine,
    /// and a light left out there does not count.
    #[test]
    fn past_eight_the_nearest_shine() {
        let mut lights = PlacedLights::default();
        for i in 0..12u8 {
            let position = [EYE[0] + 5.0 * f64::from(i), EYE[1], EYE[2]];
            let light = PlacedLight {
                slot: i,
                position,
                keep: true,
                ..one()
            };
            lights.put(light);
        }
        assert_eq!(shown(&lights, &STAGE, true), [0, 1, 2, 3, 4, 5, 6, 7]);
        lights.lights[2].on = false;
        assert_eq!(
            shown(&lights, &STAGE, true),
            [0, 1, 3, 4, 5, 6, 7, 8],
            "one that is off leaves its turn"
        );
        let far = Stage {
            near: STAGE.near + Vec3::X * 55.0,
            ..STAGE
        };
        assert_eq!(shown(&lights, &far, true), [11, 10, 9, 8, 7, 6, 5, 4]);
        // near is near, however far each one shines
        lights.lights.iter_mut().for_each(|l| (l.on, l.reach) = (true, 20.0));
        lights.lights[0].reach = 1.0;
        assert_eq!(shown(&lights, &STAGE, true), [0, 1, 2, 3, 4, 5, 6, 7]);
        // a preset keeps the eight that shine
        lights.lights[1].on = false;
        let kept: Vec<_> = lights.picture(&STAGE).iter().map(|l| l.slot).collect();
        assert_eq!(kept, [0, 2, 3, 4, 5, 6, 7, 8]);
        assert_eq!(lights.picture(&far).len(), MAX);
        // in reach of twelve, no more can be added; away from them, eight more
        assert_eq!(add(&mut lights, EYE, SUBJECT), None);
        let elsewhere = Stage {
            near: STAGE.near + Vec3::Z * 1000.0,
            ..STAGE
        };
        assert_eq!((lights.elsewhere(&STAGE), lights.elsewhere(&elsewhere)), (0, 12));
        for slot in 12..20 {
            assert_eq!(lights.add(&elsewhere, elsewhere.near, elsewhere.near + Vec3::X * 2.0), Some(slot));
        }
        assert_eq!(lights.add(&elsewhere, elsewhere.near, elsewhere.near), None);
        lights.remove_elsewhere(&elsewhere);
        assert_eq!(lights.lights.len(), 8);
        assert_eq!((lights.elsewhere(&STAGE), lights.elsewhere(&elsewhere)), (8, 0));
    }

    /// What a light stays with changes nothing to where it is at that moment;
    /// from then on it goes with it.
    #[test]
    fn a_light_stays_with_something_else_from_where_it_is() {
        // the avatar on a boat that leans, and the Studio opened somewhere
        let boat = Quat::from_euler(glam::EulerRot::ZYX, 0.7, 0.1, -0.15);
        let world = Stage {
            avatar: (Vec3::new(127.0, 129.5, 24.0), boat),
            ..STAGE
        };
        let studio = Stage {
            avatar: world.avatar,
            ..podium(Vec3::new(127.0, 129.5, 23.0), 0.7)
        };
        for (stage, own) in [(world, Stays::Place), (studio, Stays::Studio)] {
            let mut lights = PlacedLights::default();
            lights.show(own == Stays::Studio);
            let slot = lights
                .add(&stage, Vec3::new(124.0, 128.0, 25.0), Vec3::new(127.0, 129.5, 25.0))
                .unwrap();
            let light = lights.current().unwrap();
            (light.kind, light.stays) = (Kind::Spot, own);
            let place = |lights: &PlacedLights, stage: &Stage| {
                let l = lights.frame_lights(stage, 7, false, &|_| None)[0].light;
                (l.position, l.projector.unwrap().direction)
            };
            // (what falls on a point of the wall: the beam, and its texture)
            let same = |a: &PlacedLights, b: &PlacedLights, stage: &Stage| {
                let [a, b] = [a, b].map(|l| l.frame_lights(stage, 7, false, &|_| Some(ASSET))[0].light.projector.unwrap());
                [Vec3::ZERO, Vec3::new(0.3, -0.2, 0.4)].iter().all(|offset| {
                    let at = a.origin + a.direction * 3.0 + *offset;
                    let [a, b] = [&a, &b].map(|p| p.matrix * at.extend(1.0));
                    (a / a.w).distance(b / b.w) < 2e-3
                })
            };
            for (tilt, turn, roll) in [(0.0, 0.0, 0.0), (-20.0, 35.0, 50.0), (60.0, -80.0, -170.0)] {
                let light = lights.current().unwrap();
                (light.tilt, light.turn, light.roll) = (tilt, turn, roll);
                let before = lights.clone();
                lights.stay(&stage, slot, Stays::Avatar);
                assert_eq!(lights.current().unwrap().stays, Stays::Avatar);
                assert!(same(&before, &lights, &stage), "{tilt} {turn} {roll}: {:?}", lights.lights);
                lights.stay(&stage, slot, own);
                assert!(same(&before, &lights, &stage), "{tilt} {turn} {roll}, back: {:?}", lights.lights);
            }
            let light = lights.current().unwrap();
            (light.tilt, light.turn, light.roll) = (0.0, 0.0, 0.0);
            let before = place(&lights, &stage);
            lights.stay(&stage, slot, Stays::Avatar);
            let with = place(&lights, &stage);
            assert!(
                before.0.distance(with.0) < 1e-3 && before.1.distance(with.1) < 1e-3,
                "{before:?} {with:?}"
            );
            // the avatar goes and turns: the light with it
            let (to, turn) = (Vec3::new(40.0, 60.0, 30.0), Quat::from_rotation_z(-2.0));
            let gone = Stage {
                avatar: (to, turn),
                ..stage
            };
            let followed = place(&lights, &gone);
            let offset = boat.inverse() * (with.0 - stage.avatar.0);
            assert!(followed.0.distance(to + turn * offset) < 1e-3, "{followed:?}");
            // and back to its place, from where it is now
            lights.stay(&gone, slot, own);
            assert!(place(&lights, &gone).0.distance(followed.0) < 1e-3);
            let left = Stage {
                avatar: stage.avatar,
                ..gone
            };
            assert!(place(&lights, &left).0.distance(followed.0) < 1e-3, "the avatar goes without it");
            // what is not on this stage cannot be chosen
            let other = if own == Stays::Place { Stays::Studio } else { Stays::Place };
            lights.stay(&gone, slot, other);
            assert_eq!(lights.current().unwrap().stays, own);
        }
    }

    /// Turned as far as it goes, a light's angles stay within their range when
    /// what it stays with leans: read again at the next login, it shines where
    /// it did, its texture the same way up.
    #[test]
    fn a_light_turned_right_aside_comes_back_as_it_was() {
        let leans = [
            Quat::from_rotation_x(90f32.to_radians()),
            Quat::from_rotation_y(-90f32.to_radians()),
            Quat::from_euler(glam::EulerRot::ZYX, 0.7, 1.1, -0.9),
        ];
        for lean in leans {
            let stage = Stage {
                avatar: (Vec3::new(128.0, 128.0, 25.0), lean),
                ..STAGE
            };
            for (tilt, turn) in [(0.0, -90.0), (0.0, 90.0), (90.0, 0.0), (-90.0, 90.0), (45.0, -90.0)] {
                let mut lights = PlacedLights::default();
                let slot = lights
                    .add(&stage, Vec3::new(124.0, 128.0, 25.0), Vec3::new(128.0, 128.0, 25.0))
                    .unwrap();
                let light = lights.current().unwrap();
                (light.kind, light.tilt, light.turn) = (Kind::Spot, tilt, turn);
                let before = light.rotation();
                lights.stay(&stage, slot, Stays::Avatar);
                let light = *lights.current().unwrap();
                assert!(
                    ANGLE.contains(&light.tilt) && ANGLE.contains(&light.turn),
                    "{tilt} {turn}: {light:?}"
                );
                let mut read = vec![light];
                mend_kept(&mut read);
                let after = lean * read[0].rotation();
                assert!(before.angle_between(after) < 2e-3, "{tilt} {turn}: {before:?} {after:?}");
            }
        }
    }

    /// A light on its very subject, as only a file has it, points straight
    /// down: it still does once it follows an avatar that is upside down.
    #[test]
    fn a_light_on_its_subject_points_the_same_way_with_the_avatar() {
        let lean = Quat::from_rotation_x(180f32.to_radians());
        let stage = Stage {
            avatar: (Vec3::new(128.0, 128.0, 25.0), lean),
            ..STAGE
        };
        // (from its position to its subject; the second is lost in rounding)
        for apart in [0.0, 1e-7] {
            let mut lights = PlacedLights::default();
            let slot = add(&mut lights, EYE, SUBJECT).unwrap();
            let light = lights.current().unwrap();
            light.kind = Kind::Spot;
            light.target = light.position;
            light.target[0] += apart;
            let (before, place) = (light.rotation(), Space::World { origin: STAGE.origin }.render(light.position));
            lights.stay(&stage, slot, Stays::Avatar);
            let light = *lights.current().unwrap();
            let after = lean * light.rotation();
            assert!(before.angle_between(after) < 2e-3, "{apart}: {before:?} {after:?}");
            let now = stage.space(Stays::Avatar).unwrap().render(light.position);
            assert!(place.distance(now) < 1e-3, "{apart}: it stays where it is, {place} {now}");
        }
    }

    /// Kept with the avatar from as far as the camera goes, a light is back
    /// at the next login.
    #[test]
    fn a_light_kept_far_from_the_avatar_comes_back() {
        let stage = Stage {
            near: Vec3::new(128.0, 128.0, 4000.0),
            ..STAGE
        };
        let mut lights = PlacedLights::default();
        let slot = lights
            .add(&stage, Vec3::new(124.0, 128.0, 4000.0), Vec3::new(128.0, 128.0, 4000.0))
            .unwrap();
        lights.stay(&stage, slot, Stays::Avatar);
        let light = lights.current().unwrap();
        light.keep = true;
        let light = *light;
        let mut read = vec![light];
        mend_kept(&mut read);
        assert_eq!(read, [light]);
    }

    /// A light that follows the avatar is on both stages: it takes a number
    /// that neither has, and stays the one the page shows.
    #[test]
    fn a_light_that_goes_to_both_stages_has_a_number_of_its_own() {
        let studio = podium(Vec3::new(128.0, 128.0, 24.0), 0.0);
        let mut lights = PlacedLights::default();
        lights.show(true);
        for _ in 0..3 {
            lights.add(&studio, Vec3::new(131.0, 128.0, 26.0), Vec3::new(128.0, 128.0, 25.6));
        }
        lights.show(false);
        assert_eq!(add(&mut lights, EYE, SUBJECT), Some(0));
        lights.stay(&STAGE, 0, Stays::Avatar);
        assert_eq!(lights.selected, Some(3));
        assert_eq!(lights.current().map(|l| (l.slot, l.stays)), Some((3, Stays::Avatar)));
        assert_eq!(add(&mut lights, EYE, SUBJECT), Some(0), "the world's own can be the first again");
        for (stage, expected) in [(&STAGE, vec![0, 3]), (&studio, vec![0, 1, 2, 3])] {
            assert_eq!(lights.here(stage).map(|l| l.slot).collect::<Vec<_>>(), expected);
        }
        lights.show(true);
        lights.remove(3);
        assert_eq!(lights.lights.len(), 4, "the one that follows, from the Studio");
        // with every number taken in the world, one of the Studio stays there
        let taken: Vec<_> = (0..=u8::MAX).map(|slot| PlacedLight { slot, ..one() }).collect();
        lights.lights.retain(|l| l.stays == Stays::Studio);
        lights.lights.extend(taken);
        lights.selected = Some(1);
        let before = lights.current().copied();
        lights.stay(&studio, 1, Stays::Avatar);
        assert_eq!((lights.current().copied(), lights.selected), (before, Some(1)));
    }

    /// A preset takes the place of the lights around that are not kept.
    #[test]
    fn a_preset_leaves_the_kept_lights_and_does_not_double_them() {
        let saved = |count: u128| {
            let light = |n| PlacedLight {
                id: Uuid::from_u128(n),
                ..one()
            };
            (1..=count).map(light).collect::<Vec<_>>()
        };
        let ids = |lights: &PlacedLights| lights.here(&STAGE).map(|l| (l.id.as_u128(), l.keep)).collect::<Vec<_>>();
        let mut lights = PlacedLights::default();
        assert_eq!(lights.give(&STAGE, saved(3)), 0);
        assert_eq!(ids(&lights), [(1, false), (2, false), (3, false)]);
        assert_eq!(lights.selected, Some(0));
        // the second is kept, moved, and the preset applied again
        let moved = [EYE[0], EYE[1] + 1.0, EYE[2]];
        let light = lights.light_mut(1).unwrap();
        (light.keep, light.position) = (true, moved);
        add(&mut lights, EYE, SUBJECT);
        assert_eq!(lights.give(&STAGE, saved(3)), 0);
        assert_eq!(ids(&lights), [(1, false), (2, true), (3, false)], "the light added since goes");
        assert_eq!(lights.light_mut(1).unwrap().position, moved, "a kept light is left where it is");
        // eight at most, the last ones left out, whatever is kept
        assert_eq!(lights.give(&STAGE, saved(8)), 0);
        for id in [20, 21, 22] {
            lights.put(PlacedLight {
                slot: id as u8,
                id: Uuid::from_u128(id),
                keep: true,
                ..one()
            });
        }
        assert_eq!(lights.give(&STAGE, saved(8)), 3);
        assert_eq!(lights.here(&STAGE).count(), MAX);
        assert!(ids(&lights).iter().all(|(id, _)| ![6, 7, 8].contains(id)), "{:?}", ids(&lights));
        // kept in another place, the light is not here: the preset gives it,
        // and it can be kept here too
        let far = Stage {
            near: STAGE.near + Vec3::Z * 1000.0,
            ..STAGE
        };
        let there = PlacedLight {
            position: [EYE[0], EYE[1], EYE[2] + 1000.0],
            ..saved(2)[1]
        };
        let before = lights.lights.len();
        for _ in 0..2 {
            assert_eq!(lights.give(&far, vec![there]), 0);
            assert_eq!(lights.lights.len(), before + 1);
            let given: Vec<_> = lights.here(&far).map(|l| l.slot).collect();
            lights.light_mut(given[0]).unwrap().keep = true;
        }
        // a preset saved before the ids: its lights are known again each time
        // it is read, each on its own
        let old = PlacedLight { id: Uuid::nil(), ..one() };
        let read = || {
            let mut list = vec![old, old];
            sanitize(&mut list);
            list
        };
        assert_eq!(read(), read());
        let mut lights = PlacedLights::default();
        lights.give(&STAGE, read());
        lights.light_mut(1).unwrap().keep = true;
        lights.give(&STAGE, read());
        assert_eq!(lights.lights.iter().map(|l| l.keep).collect::<Vec<_>>(), [false, true]);
        assert_ne!(lights.lights[0].id, lights.lights[1].id);
    }

    #[test]
    fn a_light_is_written_as_before_until_it_is_kept_or_follows() {
        let plain = PlacedLight { id: Uuid::nil(), ..one() };
        let text = serde_json::to_string(&plain).unwrap();
        assert!(!text.contains("keep") && !text.contains("\"id\""), "{text}");
        // from before: a place of the world, not kept
        let old: PlacedLight = serde_json::from_str(r#"{"slot":1,"position":[1,2,3],"target":[0,0,0]}"#).unwrap();
        assert_eq!((old.stays, old.keep, old.id), (Stays::Place, false, Uuid::nil()));
        let kept = PlacedLight {
            stays: Stays::Avatar,
            keep: true,
            ..one()
        };
        let back: PlacedLight = serde_json::from_str(&serde_json::to_string(&kept).unwrap()).unwrap();
        assert_eq!(back, kept);
    }

    #[test]
    fn kept_lights_from_a_damaged_file_are_repaired() {
        let bad = |light: PlacedLight| PlacedLight {
            brightness: 70.0,
            slot: 3,
            ..light
        };
        // (a place of the world is not one beside an avatar)
        let lost = PlacedLight {
            stays: Stays::Avatar,
            ..one()
        };
        let mut lights = vec![lost, bad(one())];
        lights.extend(std::iter::repeat_n(bad(PlacedLight { id: Uuid::nil(), ..one() }), 200));
        mend_kept(&mut lights);
        assert_eq!(lights.len(), MOST_READ);
        assert!(
            lights
                .iter()
                .all(|l| l.keep && l.brightness == 4.0 && !l.id.is_nil() && l.stays == Stays::Place)
        );
        assert_eq!(lights[0].id, one().id, "a sound id stays");
        // beside the lights placed meanwhile, each has a number, those that
        // share an id too: a preset gave them in several places
        let mut placed = PlacedLights::default();
        add(&mut placed, EYE, SUBJECT);
        assert!(placed.restore(lights).is_empty());
        assert_eq!(placed.lights.len(), MOST_READ + 1);
        let slots: std::collections::HashSet<_> = placed.lights.iter().map(|l| l.slot).collect();
        assert_eq!(slots.len(), MOST_READ + 1);
        assert_eq!(placed.kept().count(), MOST_READ);
    }

    /// What the frame draws, and what asks for a shadow map: not the lights
    /// that are off or dark, nor those left in another place.
    #[test]
    fn only_the_lights_that_shine_here_are_in_the_frame() {
        let mut lights = PlacedLights::default();
        for _ in 0..4 {
            add(&mut lights, EYE, SUBJECT);
        }
        lights.lights.iter_mut().for_each(|l| l.kind = Kind::Spot);
        let from = |away: f32| Stage {
            near: STAGE.near + Vec3::X * away,
            ..STAGE
        };
        assert_eq!(shown(&lights, &STAGE, false), [0, 1, 2, 3]);
        lights.lights[0].on = false;
        lights.lights[1].brightness = 0.0;
        assert_eq!(shown(&lights, &STAGE, false), [2, 3]);
        // 142 m away their 15 m still reach the range, not from 144 m
        assert_eq!(shown(&lights, &from(142.0), false), [2, 3]);
        assert_eq!(shown(&lights, &from(144.0), false), [0; 0]);
        // seen from the region to the east, 256 m away
        let east = Stage {
            origin: (256_256, 256_000),
            ..STAGE
        };
        assert!(shown(&lights, &east, false).is_empty());
    }

    /// The Avatar Studio's: around the podium, on the same side of the avatar
    /// whichever way it faced as it came in, beams and textures too.
    #[test]
    fn the_studios_lights_turn_and_go_with_the_podium() {
        let space = |floor: Vec3, facing: f32| podium(floor, facing).space(Stays::Studio).unwrap();
        let (here, there) = (Vec3::new(128.0, 128.0, 24.0), Vec3::new(20.0, 200.0, 60.0));
        let before = space(here, 0.0);
        let mut lights = PlacedLights::default();
        // before the avatar, which faces east, and on its left; at its head
        lights.add(&podium(here, 0.0), here + Vec3::new(3.0, 1.0, 2.0), here + Vec3::Z * 1.6);
        let mut l = lights.lights[0];
        (l.kind, l.tilt, l.turn, l.roll) = (Kind::Spot, -10.0, 15.0, 20.0);
        let from = l.frame_light(&before, 7, Some(ASSET)).unwrap().light;
        // (nine tenths of the way from the head to the camera)
        assert!(from.position.distance(here + Vec3::new(2.7, 0.9, 1.96)) < 1e-4, "{}", from.position);
        for facing in [0.4, std::f32::consts::FRAC_PI_2, -2.9] {
            let turned = Quat::from_rotation_z(facing);
            let to = l.frame_light(&space(there, facing), 7, Some(ASSET)).unwrap().light;
            let expected = there + turned * (from.position - here);
            assert!(to.position.distance(expected) < 1e-4, "{facing}: {} {expected}", to.position);
            // (the same point of the subject under the same point of the texture)
            let (a, b) = (from.projector.unwrap(), to.projector.unwrap());
            assert!(b.direction.distance(turned * a.direction) < 1e-4, "{facing}");
            for point in [Vec3::new(0.0, 0.0, 1.6), Vec3::new(0.2, -0.1, 1.2)] {
                let uv = |p: &Projector, at: Vec3| {
                    let c = p.matrix * at.extend(1.0);
                    (c.truncate() / c.w).truncate()
                };
                let (a, b) = (uv(&a, here + point), uv(&b, there + turned * point));
                assert!(a.distance(b) < 1e-3, "{facing} {point}: {a} {b}");
            }
        }
    }

    #[test]
    fn a_place_goes_to_a_space_and_back() {
        let studio = podium(Vec3::new(20.0, 200.0, 60.0), 2.2);
        let avatar = Stage {
            avatar: (Vec3::new(20.0, 200.0, 60.0), Quat::from_euler(glam::EulerRot::ZYX, 1.1, 0.3, -0.6)),
            ..STAGE
        };
        for space in [WORLD, studio.space(Stays::Studio).unwrap(), avatar.space(Stays::Avatar).unwrap()] {
            for at in [Vec3::new(19.0, 203.5, 61.0), Vec3::new(0.0, 255.0, 4000.0)] {
                let stored = space.store(at);
                assert!(space.render(stored).distance(at) < 1e-2, "{space:?} {at}");
                let world = space.world(stored);
                assert!(from_global(ORIGIN, world).distance(at) < 1e-2, "{space:?} {at}");
                assert!(space.render(space.store_world(world)).distance(at) < 1e-2, "{space:?} {at}");
            }
        }
        // the world's own go through untouched, to the bit
        let p = [256_128.123_456_789, 256_001.5, 25.25];
        assert_eq!((WORLD.world(p), WORLD.store_world(p)), (p, p));
    }

    /// A light left somewhere else is brought here: at the camera, on the
    /// subject of now, whatever it was aimed at.
    #[test]
    fn moved_to_the_camera_a_light_comes_from_anywhere() {
        let mut l = one();
        (l.tilt, l.turn) = (20.0, 30.0);
        let (subject, eye) = ([500_000.0, 300_000.0, 30.0], [500_003.0, 300_000.0, 30.0]);
        l.aim_at(subject);
        l.move_to_camera(eye);
        assert!(near(l.position, [500_002.7, 300_000.0, 30.0]), "{:?}", l.position);
        assert_eq!((l.target, l.tilt, l.turn), (subject, 0.0, 0.0));
    }

    #[test]
    fn the_frame_gets_a_prim_like_light_in_the_regions_metres() {
        let mut l = one();
        (l.tint, l.brightness) = (Tint::Rgb([255; 3]), 1.0);
        let p = drawn(&l).expect("on");
        assert!(p.position.distance(Vec3::new(124.4, 128.0, 25.0)) < 1e-4, "{}", p.position);
        assert_eq!((p.radius, p.falloff), (15.0, 0.375));
        assert!((p.color - Vec3::splat(3.25)).length() < 1e-3, "{}", p.color);
        assert!(p.projector.is_none() && is_placed(&p));
        l.on = false;
        assert!(drawn(&l).is_none());
        (l.on, l.brightness) = (true, 0.0);
        assert!(drawn(&l).is_none(), "black takes no place in the list");
    }

    /// Below zero a light takes light away, every colour alike whatever its
    /// own, and is a light like another for all the rest.
    #[test]
    fn a_light_below_zero_takes_every_colour_alike() {
        let texture = Uuid::from_u128(9);
        for tint in [Tint::Kelvin(2000.0), Tint::Rgb([255, 0, 0]), Tint::Rgb([0; 3])] {
            let mut l = PlacedLight {
                tint,
                brightness: -0.5,
                kind: Kind::Spot,
                ..one()
            };
            assert!(l.shines() && l.gives_light() && l.darkens(), "{tint:?}");
            let frame = l.frame_light(&WORLD, 7, Some(texture)).expect("on");
            assert_eq!(frame.light.color, Vec3::splat(-0.5 * 3.25), "{tint:?}");
            assert!(frame.light.takes_light() && frame.light.projector.is_some());
            assert_eq!(frame.texture, Some(texture));
            l.brightness = -0.0005;
            assert!(!l.shines(), "too little to see, as above zero");
            l.on = false;
            assert!(drawn(&l).is_none());
        }
        assert!(!one().darkens());
    }

    /// A cloud is only seen: there is nothing of it below zero. The lamp it was
    /// keeps its brightness.
    #[test]
    fn a_cloud_is_never_below_zero() {
        let mut l = PlacedLight { brightness: -0.5, ..one() };
        l.become_kind(Kind::Bokeh, EYE);
        assert!(!l.shines() && !l.darkens());
        assert_eq!(l.strength(), 0.0);
        assert!(PlacedLights::of(vec![l], None).glows(&STAGE, false).is_empty());
        l.become_kind(Kind::Bulb, EYE);
        assert_eq!((l.brightness, l.strength()), (-0.5, -0.5));
        assert!(l.shines() && l.darkens());
    }

    #[test]
    fn a_brightness_read_from_a_file_is_mended() {
        for (read, mended) in [(-9.0, -1.0), (-0.4, -0.4), (0.0, 0.0), (0.8, 0.8), (70.0, 4.0), (f32::NAN, 0.5)] {
            assert_eq!(mend_brightness(read), mended, "{read}");
        }
    }

    #[test]
    fn a_spot_points_at_its_subject_from_every_side() {
        let mut l = one();
        l.kind = Kind::Spot;
        let subject = from_global(ORIGIN, SUBJECT);
        for offset in [DVec3::X, DVec3::NEG_Y, DVec3::Z, DVec3::NEG_Z, DVec3::new(1.0, 2.0, -0.5)] {
            l.position = (DVec3::from(SUBJECT) + offset * 2.0).to_array();
            let p = drawn(&l).unwrap().projector.expect("a beam");
            assert_eq!((p.texture, p.ambiance), (7, 0.0));
            let c = p.matrix * subject.extend(1.0);
            let uv = c.truncate() / c.w;
            assert!((uv.x - 0.5).abs() < 1e-3 && (uv.y - 0.5).abs() < 1e-3, "{offset}: {uv}");
        }
    }

    #[test]
    fn a_spot_points_off_its_subject_by_its_angles() {
        // at the camera, west of the subject: ahead is east, right is south
        let mut l = one();
        l.kind = Kind::Spot;
        let points = |l: &PlacedLight| drawn(l).unwrap().projector.unwrap().direction;
        let (s, c) = 30f32.to_radians().sin_cos();
        for (tilt, turn, expected) in [
            (0.0, 0.0, Vec3::X),
            (30.0, 0.0, Vec3::new(c, 0.0, s)),
            (-90.0, 0.0, Vec3::NEG_Z),
            (0.0, 30.0, Vec3::new(c, -s, 0.0)),
            (0.0, -90.0, Vec3::Y),
            (30.0, 30.0, Vec3::new(c * c, -s * c, s)),
        ] {
            (l.tilt, l.turn) = (tilt, turn);
            assert!(points(&l).distance(expected) < 1e-4, "{tilt} {turn}: {}", points(&l));
        }
        // moved around, it keeps its angles; aimed at a subject, it drops them
        l.set_orbit(
            Orbit {
                around: 90.0,
                height: 0.0,
                distance: 2.0,
            },
            EYE,
        );
        assert_eq!((l.tilt, l.turn), (30.0, 30.0));
        let place = l.position;
        l.aim_at(EYE);
        assert_eq!((l.tilt, l.turn, l.position, l.target), (0.0, 0.0, place, EYE));
        // over its subject, whatever the side: a direction still
        l.position = [SUBJECT[0], SUBJECT[1], SUBJECT[2] + 2.0];
        l.target = SUBJECT;
        (l.tilt, l.turn) = (40.0, -70.0);
        assert!((points(&l).length() - 1.0).abs() < 1e-4);
    }

    const ASSET: Uuid = Uuid::from_u128(0xA55E7);

    fn textured(l: &PlacedLight) -> Projector {
        let given = l.frame_light(&WORLD, 7, Some(ASSET)).unwrap();
        assert_eq!(given.texture, Some(ASSET));
        given.light.projector.unwrap()
    }

    /// Where the point `at` falls in a spot's texture: to the right and up
    /// from its middle, half a texture at most.
    fn in_texture(l: &PlacedLight, at: Vec3) -> (f32, f32) {
        let c = textured(l).matrix * at.extend(1.0);
        (c.x / c.w - 0.5, c.y / c.w - 0.5)
    }

    /// Whatever its side and its angles, past straight down included: what
    /// is above the middle of the beam shows the top of the texture, what is
    /// on the light's right its right side.
    #[test]
    fn a_texture_stands_upright_wherever_the_spot_is_and_points() {
        let mut l = PlacedLight { kind: Kind::Spot, ..one() };
        for around in [-135.0, 0.0, 60.0, 180.0] {
            for height in [-60.0, 0.0, 35.0, 80.0] {
                let distance = 3.0;
                l.set_orbit(Orbit { around, height, distance }, EYE);
                for (tilt, turn) in [(0.0, 0.0), (-20.0, 30.0), (25.0, -70.0)] {
                    (l.tilt, l.turn) = (tilt, turn);
                    let p = textured(&l);
                    let middle = p.origin + p.direction * 2.0;
                    let right = p.direction.cross(Vec3::Z).normalize() * 0.1;
                    let (x, y) = in_texture(&l, middle + Vec3::Z * 0.1);
                    assert!(x.abs() < 1e-3 && y > 1e-3, "{around} {height} {tilt} {turn}: above {x} {y}");
                    let (x, y) = in_texture(&l, middle + right);
                    assert!(x > 0.01 && y.abs() < 1e-3, "{around} {height} {tilt} {turn}: right {x} {y}");
                }
            }
        }
        // straight down no side is up: one is kept, not rounding's
        l.position = [SUBJECT[0], SUBJECT[1], SUBJECT[2] + 2.0];
        (l.tilt, l.turn) = (0.0, 0.0);
        let still = l.rotation();
        assert!(still.is_finite() && still.is_normalized());
        l.position[0] += 1e-9;
        assert!(l.rotation().angle_between(still) < 1e-3);
    }

    #[test]
    fn a_texture_turns_clockwise_seen_from_the_light() {
        let mut l = PlacedLight {
            kind: Kind::Spot,
            roll: 90.0,
            ..one()
        };
        // at the camera: the subject ahead to the east, the right is south
        let on_the_right = from_global(ORIGIN, SUBJECT) + Vec3::NEG_Y * 0.2;
        let (x, y) = in_texture(&l, on_the_right);
        assert!(x.abs() < 1e-3 && y > 0.01, "the top went to the right: {x} {y}");
        l.roll = -90.0;
        let (x, y) = in_texture(&l, on_the_right);
        assert!(x.abs() < 1e-3 && y < -0.01, "and to the left: {x} {y}");
        assert!(textured(&l).direction.distance(Vec3::X) < 1e-4, "the beam stays where it points");
    }

    /// The part of its smaller versions the shaders read a projector's
    /// texture at, `distance` metres from the light (common.wgsl
    /// `projector_at`).
    fn blurred(p: &Projector, distance: f32) -> f32 {
        ((distance - p.focus) / p.range).clamp(0.0, 1.0)
    }

    #[test]
    fn a_texture_is_as_blurred_near_and_far() {
        let mut l = PlacedLight {
            kind: Kind::Spot,
            reach: *REACH.end(),
            ..one()
        };
        for (blur, expected) in [(0.0, 0.0), (0.5, 0.5 * MOST_BLURRED), (1.0, MOST_BLURRED)] {
            l.blur = blur;
            for distance in [0.3, 5.0, 30.0] {
                let read = blurred(&textured(&l), distance);
                assert!((read - expected).abs() < 5e-3, "{blur} at {distance} m: {read}");
            }
        }
        // the round beam is never blurred: the square around it would show
        let round = drawn(&l).unwrap().projector.unwrap();
        assert_eq!(blurred(&round, 30.0), 0.0);
        // nor while it stands in for a texture on its way
        let mut waiting = textured(&l);
        assert!(blurred(&waiting, 30.0) > 0.5);
        sharpen(&mut waiting);
        assert_eq!(blurred(&waiting, 30.0), 0.0);
        // and a bulb has no texture to project
        l.kind = Kind::Bulb;
        let bulb = l.frame_light(&WORLD, 7, Some(ASSET)).unwrap();
        assert!(bulb.texture.is_none() && bulb.light.projector.is_none());
    }

    /// The texture is looked up for each frame: gone from the inventory, or
    /// no longer ours to copy, the spot has its round beam again.
    #[test]
    fn a_spot_without_its_texture_keeps_shining() {
        let item = Uuid::from_u128(1);
        let mut lights = PlacedLights::default();
        add(&mut lights, EYE, SUBJECT);
        lights.lights[0].kind = Kind::Spot;
        lights.lights[0].texture = Some(LightTexture::Item(item));
        let found = |t: LightTexture| (t == LightTexture::Item(item)).then_some(ASSET);
        let drawn = lights.frame_lights(&STAGE, 7, false, &found);
        assert_eq!(drawn[0].texture, Some(ASSET));
        let drawn = lights.frame_lights(&STAGE, 7, false, &|_| None);
        assert_eq!((drawn.len(), drawn[0].texture), (1, None));
        assert_eq!(drawn[0].light.projector.unwrap().texture, 7);
    }

    #[test]
    fn a_light_read_from_a_file_keeps_its_texture_only_when_it_can() {
        let read = |text: &str| {
            let mut lights = vec![serde_json::from_str::<PlacedLight>(text).unwrap()];
            sanitize(&mut lights);
            lights[0]
        };
        let light = PlacedLight {
            kind: Kind::Spot,
            texture: Some(LightTexture::Item(Uuid::from_u128(5))),
            roll: -40.0,
            blur: 0.25,
            ..one()
        };
        assert_eq!(read(&serde_json::to_string(&light).unwrap()), light);
        // saved before the textures, or without one: nothing of it is written
        let plain = serde_json::to_string(&one()).unwrap();
        assert!(!plain.contains("texture"), "{plain}");
        assert_eq!(read(&plain), one());
        // an image of this PC, a kind of a later version, a damaged id: the
        // light stays, with its round beam
        let place = r#""position":[1.0,2.0,3.0],"target":[1.0,2.0,2.0]"#;
        for texture in [
            r#"{"Local":"00000000-0000-0000-0000-000000000005"}"#,
            r#"{"Pattern":"blinds"}"#,
            r#"{"Item":"not an id"}"#,
            "null",
            "7",
        ] {
            let l = read(&format!(r#"{{"texture":{texture},"kind":"Spot",{place}}}"#));
            assert_eq!((l.texture, l.kind, l.position), (None, Kind::Spot, [1.0, 2.0, 3.0]), "{texture}");
        }
        let l = read(&format!(r#"{{"roll":900.0,"blur":-2.0,{place}}}"#));
        assert_eq!((l.roll, l.blur), (180.0, 0.0));
    }

    #[test]
    fn a_softbox_is_a_wide_beam_with_a_size_and_no_texture() {
        let l = PlacedLight {
            kind: Kind::Softbox,
            ..one()
        };
        let drawn = l.frame_light(&WORLD, 7, Some(Uuid::from_u128(1))).unwrap();
        let p = drawn.light.projector.unwrap();
        assert_eq!((p.light_radius, p.texture, drawn.texture), (0.5, 7, None));
        // where it is too heavy, the same beam with a plain shadow
        let mut plain = p;
        harden(&mut plain);
        assert_eq!(plain, Projector { light_radius: 0.0, ..p });
        // half of its size, whatever that is
        let radius = |l: &PlacedLight| l.frame_light(&WORLD, 7, None).unwrap().light.projector.unwrap().light_radius;
        assert_eq!(radius(&PlacedLight { size: 1.6, ..l }), 0.8);
        // 45 degrees off its axis is the edge of its beam
        let edge = p.matrix * (p.origin + p.direction + Vec3::Z).extend(1.0);
        assert!((edge.y / edge.w - 1.0).abs() < 1e-3);
        // a spot has none but what `AURORA_PROJECTOR_SIZE` gives every projector
        let plain = Projector::new(Vec3::ZERO, Quat::IDENTITY, Vec3::ONE, 1.0, Vec3::ONE, 0);
        assert_eq!(radius(&PlacedLight { kind: Kind::Spot, ..l }), plain.light_radius);
    }

    /// Its shadows are measured from the apex, and its traced rays go up to
    /// it: behind the lamp, what stands there would shade it.
    #[test]
    fn a_softbox_has_its_apex_at_the_lamp_whatever_its_beam() {
        let mut l = PlacedLight {
            kind: Kind::Softbox,
            ..one()
        };
        for beam in [10.0, 45.0, 90.0, 120.0] {
            l.softbox_beam = beam;
            let light = drawn(&l).unwrap();
            let p = light.projector.unwrap();
            assert!(p.origin.distance(light.position) < 1e-3, "{beam}: {}", p.origin - light.position);
        }
    }

    /// The face a spot has always left, whatever the softbox's own values.
    #[test]
    fn a_spot_is_not_changed_by_the_softbox() {
        let l = PlacedLight {
            kind: Kind::Spot,
            beam: 10.0,
            softbox_beam: 110.0,
            size: 2.0,
            ..one()
        };
        let light = drawn(&l).unwrap();
        let params = Vec3::new(10f32.to_radians(), SHARP, 0.0);
        let before = Projector::new(light.position, l.rotation(), Vec3::splat(SPOT_FACE), light.radius, params, 7);
        let p = light.projector.unwrap();
        assert_eq!(p, before);
        // half a metre behind the lamp at this beam
        assert!((light.position - p.origin).dot(p.direction) > 0.5);
    }

    #[test]
    fn each_type_keeps_its_own_beam() {
        let mut l = PlacedLight { kind: Kind::Spot, ..one() };
        *l.beam_mut() = 30.0;
        l.kind = Kind::Softbox;
        assert_eq!(*l.beam_mut(), 90.0);
        *l.beam_mut() = 110.0;
        l.kind = Kind::Spot;
        assert_eq!(*l.beam_mut(), 30.0);
    }

    /// Going to the softbox and back to compare, the spot's texture is there.
    #[test]
    fn a_spot_made_a_softbox_and_back_has_its_texture() {
        let mut lights = PlacedLights::default();
        add(&mut lights, EYE, SUBJECT);
        lights.lights[0].texture = Some(LightTexture::Item(Uuid::from_u128(1)));
        for (kind, shown) in [(Kind::Spot, Some(ASSET)), (Kind::Softbox, None), (Kind::Spot, Some(ASSET))] {
            lights.lights[0].kind = kind;
            let drawn = lights.frame_lights(&STAGE, 7, false, &|_| Some(ASSET));
            assert_eq!(drawn[0].texture, shown, "{kind:?}");
        }
    }

    #[test]
    fn a_softbox_comes_back_from_a_file_with_a_valid_size() {
        let kept = PlacedLight {
            kind: Kind::Softbox,
            size: 1.6,
            ..one()
        };
        let read: PlacedLight = serde_json::from_str(&serde_json::to_string(&kept).unwrap()).unwrap();
        assert_eq!(read, kept);
        // a preset from before the softbox
        let old: PlacedLight = serde_json::from_str(r#"{"kind":"Spot","position":[1,2,3],"target":[0,0,0]}"#).unwrap();
        assert_eq!((old.size, old.softbox_beam), (1.0, 90.0));
        let mut bad = vec![
            PlacedLight {
                size: f32::NAN,
                softbox_beam: f32::NAN,
                ..kept
            },
            PlacedLight {
                size: 50.0,
                softbox_beam: 500.0,
                ..kept
            },
        ];
        sanitize(&mut bad);
        let read = bad.iter().map(|l| (l.size, l.softbox_beam)).collect::<Vec<_>>();
        assert_eq!(read, [(1.0, 90.0), (2.0, 120.0)]);
    }

    #[test]
    fn warm_is_red_and_cool_is_blue() {
        let [warm, white, cool] = [2000.0, 6500.0, 10000.0].map(|k| tint_linear(Tint::Kelvin(k)));
        assert!(warm.x == 1.0 && warm.x > warm.y && warm.y > warm.z, "{warm}");
        assert!(cool.z == 1.0 && cool.x < 0.8, "{cool}");
        assert!(white.min_element() > 0.9, "{white}");
        // no step where the approximation changes formula
        for k in [2222.0, 4000.0] {
            let (a, b) = (tint_linear(Tint::Kelvin(k - 1.0)), tint_linear(Tint::Kelvin(k + 1.0)));
            assert!(a.distance(b) < 0.02, "{k}: {a} {b}");
        }
        assert_eq!(tint_srgb(Tint::Rgb([1, 2, 3])), [1, 2, 3]);
        assert_eq!(tint_srgb(Tint::Kelvin(2000.0))[0], 255);
    }

    #[test]
    fn lights_from_a_damaged_file_are_repaired() {
        let bad = PlacedLight {
            slot: 9,
            brightness: f32::NAN,
            tint: Tint::Kelvin(f32::INFINITY),
            reach: 5000.0,
            beam: -3.0,
            tilt: f32::NAN,
            turn: 400.0,
            ..one()
        };
        let nowhere = PlacedLight {
            position: [f64::NAN, 0.0, 0.0],
            ..one()
        };
        let mut lights = vec![nowhere];
        lights.extend([bad; 50]);
        sanitize(&mut lights);
        assert_eq!(lights.iter().map(|l| l.slot).collect::<Vec<_>>(), [0, 1, 2, 3, 4, 5, 6, 7]);
        let l = lights[0];
        assert_eq!((l.brightness, l.tint, l.reach, l.beam), (0.5, Tint::Kelvin(DAYLIGHT), 20.0, 10.0));
        assert_eq!((l.tilt, l.turn), (0.0, 90.0));
        // a file has no NaN: a place that is missing, whole or in part, is
        // what is left of a damaged one
        for text in [r#"{"slot":1,"target":[1.0,2.0,3.0]}"#, r#"{"slot":1,"position":[1.0,2.0,3.0]}"#] {
            let mut lights = vec![serde_json::from_str::<PlacedLight>(text).unwrap()];
            sanitize(&mut lights);
            assert!(lights.is_empty(), "{text}");
        }
        // a sound light is left as it is
        let mut lights = vec![one()];
        sanitize(&mut lights);
        assert_eq!(lights, [one()]);
    }
}

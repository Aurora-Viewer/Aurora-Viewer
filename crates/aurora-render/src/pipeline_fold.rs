//! The frame's switches folded into the main view's scene pipelines (#5563).
//!
//! What a frame turns on or off reaches the scene's shaders as uniforms: the
//! ambient occlusion in use, the contact and soft shadows, the probes' walk,
//! the traced passes, a reflection pass or not. A pipeline compiled once
//! tests them at every fragment. NVIDIA's driver compiles, by itself and in
//! the background, a variant of such a pipeline with the uniforms' values
//! folded in as constants, swaps it in, and drops it again: the same
//! fragments were shaded at two speeds, a quarter apart, from one minute to
//! the next. This module makes the fast one ours and keeps it: the scene's
//! heaviest pipelines of the main view (scene pass A's sky, terrain, opaque
//! and masked faces, and the active transparency method's colour passes) are compiled
//! again with the frame's switches as constants of their fragment stage
//! (`FOLD_*`, common.wgsl), on worker threads, and drawn in the place of the
//! generic ones while the frame's switches are the ones they were made for.
//!
//! - **The image is the generic pipelines'.** Each frame constant holds the
//!   value of its uniform ([`Switches`]). The optional blend passes fold
//!   material inputs shared by the draw too ([`diffuse_source`]). On dry
//!   faces the vertex shader may omit unused outputs after calculating
//!   exactly the same position, without any of the frame constants.
//! - **The frame never waits.** A combination of switches is compiled once it
//!   has held [`HOLD_FRAMES`] frames; until its set is made, and whenever the
//!   switches are not those of a set made, the frame draws with the generic
//!   pipelines. The last [`MAX_SETS`] sets are kept: a switch that goes back
//!   and forth (the water's reflection in and out of view) costs nothing.
//! - **Only the world's switches have a set compiled** ([`settled`]): the
//!   login and loading screens draw without the sun's shadows.
//! - **Every other view keeps the generic pipelines**: the reflections, the
//!   probes' captures, the shadows, a photo's tiles.
//!
//! The water's surface (scene pass B) has sets of its own ([`Folder::water`]),
//! for the frame's switches and two more of its own ([`WaterSwitches`]): its
//! fragment shader holds the view from under the water and the rain's rings,
//! which most frames take neither of. Apart, so that the rain, or an eye that
//! goes under, makes the one pipeline again and not the scene's set, and so
//! that a driver which refuses the one's still draws the other's. A set is
//! compiled only while the frame draws water.
//! `AURORA_PIPELINE_FOLD_WATER=off` or `alt` is `AURORA_PIPELINE_FOLD`'s, for
//! the water alone.
//!
//! `AURORA_PIPELINE_FOLD=off` turns it off, `alt` five seconds in ten, to
//! measure it in one session ([`Mode`]).
//!
//! The frame's other switches are folded too, in groups ([`more`]): the
//! other mode words, the shadows on or off, the fog's mode, a mirror or
//! none, the probes. `AURORA_PIPELINE_FOLD_MORE` chooses the groups, or
//! alternates them with the first folding alone ([`More`]). Three switches
//! stay uniforms: folded, each was measured to slow `blend once` down
//! (common.wgsl, above `MORE_MODES`).

use super::pipeline_batch::{self, Resolve as _};
use super::{PipeDesc, SidedPipelines};
use crate::device_lost::DeviceLost;
use crate::packet::AvatarMarks;
use crate::types::{BlendClass, flags};
use parking_lot::Mutex;
use std::cell::RefCell;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, SyncSender, TryRecvError};
use std::thread::JoinHandle;
use std::time::SystemTime;

/// Frames in a row a combination of switches holds before its pipelines are
/// compiled: one that only passes (a transition, the first frames) is not
/// worth a set of pipelines.
const HOLD_FRAMES: u32 = 15;

/// An Exact material only costs a pair. On a slow GPU, waiting for the
/// whole scene's interval can cost several seconds of shading each time
/// the scene is rebuilt.
const HOLD_PAIR: u32 = 4;

/// Sets kept, the most recently drawn last.
const MAX_SETS: usize = 6;

/// The line of the scene's module that says its frame switches can be
/// folded ([`overridable`]).
const SWITCH: &str = "override FOLD_FRAME: bool";

/// The scene's source with the fold constants of common.wgsl as pipeline
/// constants. Every other module keeps them as written, `const` and off.
pub(super) fn overridable(src: &str) -> String {
    src.replace("\nconst FOLD_", "\noverride FOLD_")
}

/// Whether `src` (a scene module's) declares the fold constants: a pipeline
/// given a constant its module lacks is refused.
pub(super) fn foldable(src: &str) -> bool {
    src.contains(SWITCH)
        && src.contains("override FOLD_AVATAR_NO_WATER: bool")
        && src.contains("override FOLD_AVATAR_NO_SNOW: bool")
        && src.contains("override FOLD_BLEND_POINTS: bool")
}

/// `AURORA_PIPELINE_FOLD`.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum Mode {
    On,
    /// `off`: the generic pipelines, as before.
    Off,
    /// `alt`: five seconds each (`AURORA_ALT_SECONDS`), generic while the
    /// seconds of the clock, divided by five, are even, as
    /// `AURORA_LIGHT_SKIP=alt`: long enough for whole `perf summary` lines,
    /// one a second, to fall in each.
    Alternate,
}

impl Mode {
    fn parse(value: Option<&str>) -> Self {
        match value.map(str::trim) {
            Some("off") => Self::Off,
            Some("alt") => Self::Alternate,
            _ => Self::On,
        }
    }

    fn from_env() -> Self {
        static MODE: std::sync::OnceLock<Mode> = std::sync::OnceLock::new();
        *MODE.get_or_init(|| Self::parse(std::env::var("AURORA_PIPELINE_FOLD").ok().as_deref()))
    }

    /// `AURORA_PIPELINE_FOLD_WATER`.
    fn water_from_env() -> Self {
        static MODE: std::sync::OnceLock<Mode> = std::sync::OnceLock::new();
        *MODE.get_or_init(|| Self::parse(std::env::var("AURORA_PIPELINE_FOLD_WATER").ok().as_deref()))
    }

    /// Whether a frame drawn at `now` folds.
    fn folds(self, now: SystemTime) -> bool {
        match self {
            Self::On => true,
            Self::Off => false,
            Self::Alternate => !even_five(now),
        }
    }
}

/// `AURORA_ALT_SECONDS`: how long each half of an alternation of this
/// module lasts, five seconds unless a whole number from 1 to 3600 is given
/// (a long one leaves out of a measure the seconds that follow a change).
fn stretch(value: Option<&str>) -> u64 {
    value
        .and_then(|v| v.trim().parse::<u64>().ok())
        .filter(|seconds| (1..=3600).contains(seconds))
        .unwrap_or(5)
}

/// Whether the seconds of the clock, divided by a half's length, are even:
/// the half of an alternation that draws as before.
fn even_stretch(now: SystemTime, seconds: u64) -> bool {
    (now.duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs()) / seconds).is_multiple_of(2)
}

/// [`even_stretch`], for the length asked (five seconds by default).
fn even_five(now: SystemTime) -> bool {
    static SECONDS: std::sync::OnceLock<u64> = std::sync::OnceLock::new();
    even_stretch(
        now,
        *SECONDS.get_or_init(|| stretch(std::env::var("AURORA_ALT_SECONDS").ok().as_deref())),
    )
}

/// The groups of the frame's other switches (common.wgsl `MORE_*`).
pub(super) mod more {
    /// `light_mode.y` and `.z`.
    pub const MODES: u32 = 1;
    /// `params.z`: the sun's shadows are drawn.
    pub const SHADOWS: u32 = 2;
    /// `features.x` and `.y`.
    pub const FEATURES: u32 = 4;
    /// `fog_look[2].w`: Aurora Weather's fog.
    pub const FOG: u32 = 8;
    /// `sky_obj_light.w` and `tex_lod.x`.
    pub const VALUES: u32 = 16;
    /// Whether `mirror_plane` holds a mirror.
    pub const MIRROR: u32 = 32;
    /// The probes' set: `probe_set.enabled`.
    pub const PROBES: u32 = 64;
    pub const ALL: u32 = 127;
}

/// `AURORA_PIPELINE_FOLD_MORE`: the groups of [`more`] that are folded.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) struct More {
    groups: u32,
    /// `alt`: none of them on the seconds [`Mode::Alternate`] draws generic,
    /// to measure them against the first folding in one session.
    alternate: bool,
}

impl More {
    /// `off`, a mask of groups in hexadecimal, `alt`, or `alt:` and a mask.
    fn parse(value: Option<&str>) -> Self {
        let value = value.map_or("", str::trim);
        let (alternate, mask) = match value.strip_prefix("alt") {
            Some(rest) => (true, rest.strip_prefix(':').unwrap_or(rest)),
            None => (false, value),
        };
        let groups = match mask {
            "off" => 0,
            mask => u32::from_str_radix(mask.trim_start_matches("0x"), 16).map_or(more::ALL, |m| m & more::ALL),
        };
        Self { groups, alternate }
    }

    fn from_env() -> Self {
        static MORE: std::sync::OnceLock<More> = std::sync::OnceLock::new();
        *MORE.get_or_init(|| Self::parse(std::env::var("AURORA_PIPELINE_FOLD_MORE").ok().as_deref()))
    }

    /// The groups a frame drawn at `now` folds.
    fn groups(self, now: SystemTime) -> u32 {
        if self.alternate && even_five(now) { 0 } else { self.groups }
    }
}

/// `AURORA_WEATHER_APART`: whether the faces that show water or snow on an
/// avatar are drawn apart from the rest (gpu_cull.rs `BIN_WEATHER`).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Apart {
    /// `off`: a mark on one avatar and the whole scene is drawn with the
    /// code for it.
    No,
    Yes,
    /// `all`: every face is drawn as if it showed some.
    All,
}

impl Apart {
    /// For a frame drawn at `now`; `alt`: off, then on, as [`Mode`]'s.
    fn parse(value: Option<&str>, now: SystemTime) -> Self {
        match value.map(str::trim) {
            Some("off") => Self::No,
            Some("all") => Self::All,
            Some("alt") if even_five(now) => Self::No,
            _ => Self::Yes,
        }
    }

    pub(super) fn from_env() -> Self {
        static APART: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
        let value = APART.get_or_init(|| std::env::var("AURORA_WEATHER_APART").ok());
        Self::parse(value.as_deref(), SystemTime::now())
    }
}

/// The words of a frame's uniforms that hold its switches (`FrameUniforms`,
/// `Frame` in common.wgsl).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Words {
    pub blend: Blend,
    /// What the avatars drawn with the set may show.
    pub avatars: AvatarMarks,
    /// cam_right.w is zero. Only the material sets use this switch.
    pub no_rain_veil: bool,
    pub light_mode_w: u32,
    /// The two masks actually bound to the transparent pass. Changes
    /// between projectors never change the scene or water keys.
    pub projectors: [u32; 2],
    /// The long list has a projector, possibly past both masks.
    pub listed_projectors: bool,
    pub sky_ll: [f32; 4],
    pub contact: [f32; 4],
    pub misc: [f32; 4],
    pub soft: [f32; 4],
    pub photo: [f32; 4],
    pub water_air: [f32; 4],
    /// `light_mode.y` and `.z`.
    pub light_mode: [u32; 2],
    pub params_z: f32,
    /// `features.x` and `.y`.
    pub features: [u32; 2],
    /// `fog_look[2].w`.
    pub fog_mode: f32,
    pub sky_obj_light_w: f32,
    pub tex_lod_x: f32,
    /// `mirror_plane.xyz`.
    pub mirror_normal: [f32; 3],
    /// As uploaded by Probes, except 2 for a view with only the sky slot.
    pub probes_enabled: u32,
    /// Whether the login / avatar studio backdrop or white reveal is active.
    pub studio_active: bool,
}

/// The folded elements of the float words: the constant's name and where it
/// is read. What is left out slides and stays a uniform: `sky_ll.y` (the
/// sky's distance multiplier), `soft.y` and `soft.z` (the shadows' intensity
/// and softness), and the words' unused elements.
const FLOATS: [(&str, fn(&Words) -> f32); 14] = [
    ("FOLD_SKY_LL_X", |w| w.sky_ll[0]),
    ("FOLD_SKY_LL_Z", |w| w.sky_ll[2]),
    ("FOLD_SKY_LL_W", |w| w.sky_ll[3]),
    ("FOLD_CONTACT_X", |w| w.contact[0]),
    ("FOLD_CONTACT_Y", |w| w.contact[1]),
    ("FOLD_CONTACT_Z", |w| w.contact[2]),
    ("FOLD_MISC_X", |w| w.misc[0]),
    ("FOLD_MISC_Y", |w| w.misc[1]),
    ("FOLD_MISC_Z", |w| w.misc[2]),
    ("FOLD_MISC_W", |w| w.misc[3]),
    ("FOLD_SOFT_X", |w| w.soft[0]),
    ("FOLD_SOFT_W", |w| w.soft[3]),
    ("FOLD_WATER_AIR_X", |w| w.water_air[0]),
    ("FOLD_WATER_AIR_Y", |w| w.water_air[1]),
];

/// The constants of the groups of [`more`]: the name, the group, and whether
/// the value is a float (its bits are kept) or a word.
const EXTRA: [(&str, u32, bool); 10] = [
    ("FOLD_LIGHT_MODE_Y", more::MODES, false),
    ("FOLD_LIGHT_MODE_Z", more::MODES, false),
    ("FOLD_PARAMS_Z", more::SHADOWS, true),
    ("FOLD_FEATURES_X", more::FEATURES, false),
    ("FOLD_FEATURES_Y", more::FEATURES, false),
    ("FOLD_FOG_MODE", more::FOG, true),
    ("FOLD_SKY_OBJ_LIGHT_W", more::VALUES, true),
    ("FOLD_TEX_LOD_X", more::VALUES, true),
    ("FOLD_MIRROR_UNSET", more::MIRROR, false),
    ("FOLD_PROBES_ENABLED", more::PROBES, false),
];

/// What the uniforms say of the water the camera sees.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct WaterWords {
    /// `cam_up.w`: the water's height at the camera.
    pub level: f32,
    /// `camera_pos.z`.
    pub eye: f32,
    /// `rain.x`.
    pub rain: f32,
    /// `rain_look.w`.
    pub rain_look_w: f32,
}

/// The water's own switches: what its surface's fragment stage is compiled
/// without. Off, the uniforms are read.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
pub(super) struct WaterSwitches {
    /// The eye is over the water, past what a wake can raise it by: no
    /// `camera_underwater` (common.wgsl).
    above: bool,
    /// No rain falls on it: no `rain_liquid` (env.wgsl).
    dry: bool,
}

/// How far over the water the eye is above it (m): `camera_underwater` reads
/// the wakes within 0.16 m of it, and needs no margin past that. An eye that
/// was not must rise to the second, so that one bobbing at the line does not
/// go from a set to another at each frame.
const WATER_ABOVE: f32 = 0.2;
const WATER_ABOVE_AGAIN: f32 = 0.3;

impl WaterSwitches {
    /// Those of a frame with these words, where `was_above` is the last
    /// one's `above`.
    fn of(words: &WaterWords, was_above: bool) -> Self {
        let over = words.eye - words.level;
        let line = if was_above { WATER_ABOVE } else { WATER_ABOVE_AGAIN };
        Self {
            above: over.is_finite() && over > line,
            // (env.wgsl `snowing`)
            dry: words.rain <= 0.0 || (words.rain.is_finite() && words.rain_look_w > 0.25),
        }
    }
}

/// The constants of [`WaterSwitches`], off in the scene's sets.
const WATER: [(&str, fn(&WaterSwitches) -> bool); 2] = [("FOLD_WATER_ABOVE", |w| w.above), ("FOLD_WATER_DRY", |w| w.dry)];

/// The values of [`EXTRA`] for a frame with these words, none where the
/// value cannot be folded: the group is then read from the uniforms.
fn extra_values(words: &Words) -> [Option<u32>; EXTRA.len()] {
    // (-0 and 0 are one switch)
    let float = |v: f32| v.is_finite().then(|| (v + 0.0).to_bits());
    // common.wgsl `frame_mirror_unset` tests the squared length against a
    // half: only a zero normal and a unit one are folded, which no rounding
    // of that sum on the GPU can take across it
    let n = words.mirror_normal;
    let length2 = n[0] * n[0] + n[1] * n[1] + n[2] * n[2];
    let mirror_unset = if n == [0.0; 3] {
        Some(1)
    } else if length2.is_finite() && length2 > 0.9 {
        Some(0)
    } else {
        None
    };
    [
        Some(words.light_mode[0]),
        Some(words.light_mode[1]),
        float(words.params_z),
        Some(words.features[0]),
        Some(words.features[1]),
        float(words.fog_mode),
        float(words.sky_obj_light_w),
        float(words.tex_lod_x),
        mirror_unset,
        Some(words.probes_enabled),
    ]
}

/// Dry material sets can drop all projector lookups while both masks are empty.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
enum BlendLights {
    All,
    Points,
}

/// A frame's switches: what a set of folded pipelines is compiled for, and
/// drawn with only on frames that have exactly these.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub(super) struct Switches {
    blend: Blend,
    avatars: AvatarMarks,
    no_rain_veil: bool,
    /// Separate failure tracking even when every shader constant matches.
    material: BlendClass,
    blend_lights: BlendLights,
    light_mode_w: u32,
    /// The bits of [`FLOATS`]' values.
    floats: [u32; FLOATS.len()],
    /// The groups of [`more`] folded with them.
    more: u32,
    /// The values of [`EXTRA`], zero for a group that is not folded: frames
    /// that differ only by a switch read from the uniforms share a set.
    extra: [u32; EXTRA.len()],
    /// The set's fragment stages have a module of their own, made without
    /// the code these switches turn off (`shader_prune::folded_module`),
    /// the same image from less code: a set of its own, so that
    /// `AURORA_SHADER_PRUNE=alt` measures the two in one session.
    pruned: bool,
    /// The water's, in its sets: none in the scene's, which are never taken
    /// for one of them.
    water: Option<WaterSwitches>,
}

impl Switches {
    /// The switches of a frame with these words, or none for a frame that
    /// is not folded: a photo's tile (`frame_photo` folds to none), or a
    /// value that is not a number. `groups` are the groups of [`more`] asked
    /// for; one with a value that cannot be folded is left to the uniforms.
    pub(super) fn of(words: &Words, groups: u32) -> Option<Self> {
        if words.photo != [0.0; 4] || words.studio_active {
            return None;
        }
        let mut floats = [0; FLOATS.len()];
        for (bits, (_, read)) in floats.iter_mut().zip(FLOATS) {
            let value = read(words);
            if !value.is_finite() {
                return None;
            }
            // (-0 and 0 are one switch)
            *bits = (value + 0.0).to_bits();
        }
        let values = extra_values(words);
        let mut more = groups & more::ALL;
        for ((_, group, _), value) in EXTRA.iter().zip(values) {
            if value.is_none() {
                more &= !group;
            }
        }
        let mut extra = [0; EXTRA.len()];
        for (kept, ((_, group, _), value)) in extra.iter_mut().zip(EXTRA.iter().zip(values)) {
            if more & group != 0 {
                *kept = value.unwrap_or(0);
            }
        }
        Some(Self {
            blend: words.blend,
            avatars: words.avatars,
            no_rain_veil: false,
            material: BlendClass::Full,
            blend_lights: BlendLights::All,
            light_mode_w: words.light_mode_w,
            floats,
            more,
            extra,
            pruned: false,
            water: None,
        })
    }

    /// These switches, for a set whose fragment stages have their own
    /// module or the generic one.
    fn pruned(self, pruned: bool) -> Self {
        Self { pruned, ..self }
    }

    /// These switches, for a set of the water's.
    fn with_water(self, water: WaterSwitches) -> Self {
        Self {
            // Neither the transparent passes nor the avatars' weather
            // affects the water surface.
            blend: Blend::default(),
            avatars: AvatarMarks::BOTH,
            no_rain_veil: false,
            material: BlendClass::Full,
            blend_lights: BlendLights::All,
            water: Some(water),
            ..self
        }
    }

    /// Exact tests the palette of each face separately at submission.
    /// A wet avatar elsewhere need not change its shader. Split keeps its
    /// existing weather-aware variant when any avatar carries snow or water.
    fn for_material(mut self, class: BlendClass, dry_enabled: bool, broken: Break) -> Option<Self> {
        if broken != Break::None || class == BlendClass::Full {
            return None;
        }
        self.material = class;
        match self.blend {
            Blend::Exact if dry_enabled => Some(Self {
                avatars: AvatarMarks::DRY,
                ..self
            }),
            Blend::Split if class == BlendClass::Diffuse => Some(self),
            // Dry mapped surfaces, even when another avatar is wet.
            Blend::Split if dry_enabled => Some(Self {
                avatars: AvatarMarks::DRY,
                ..self
            }),
            _ => None,
        }
    }

    /// The pipeline constants of a fragment stage folded for these.
    pub(super) fn constants(&self) -> Vec<(&'static str, f64)> {
        let mut constants = vec![("FOLD_FRAME", 1.0), ("FOLD_LIGHT_MODE_W", f64::from(self.light_mode_w))];
        constants.push(("FOLD_AVATAR_NO_WATER", f64::from(u8::from(!self.avatars.water))));
        constants.push(("FOLD_AVATAR_NO_SNOW", f64::from(u8::from(!self.avatars.snow))));
        constants.push(("FOLD_BLEND_POINTS", f64::from(u8::from(self.blend_lights == BlendLights::Points))));
        if self.no_rain_veil {
            constants.push(("BLEND_NO_RAIN_VEIL", 1.0));
        }
        constants.extend(
            FLOATS
                .iter()
                .zip(self.floats)
                .map(|((name, _), bits)| (*name, f64::from(f32::from_bits(bits)))),
        );
        constants.push(("FOLD_MORE", f64::from(self.more)));
        constants.extend(
            EXTRA
                .iter()
                .zip(self.extra)
                .map(|((name, _, float), bits)| (*name, if *float { f64::from(f32::from_bits(bits)) } else { f64::from(bits) })),
        );
        let water = self.water.unwrap_or_default();
        constants.extend(WATER.iter().map(|(name, on)| (*name, f64::from(u8::from(on(&water))))));
        constants.push(("FOLD_BLEND_SHADE", 1.0));
        constants
    }
}

/// The pipelines that are folded, in the order of a [`Set`]'s making.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum Slot {
    Sky,
    Terrain,
    TerrainPbr,
    Opaque,
    Opaque2s,
    Mask,
    Mask2s,
    /// The full-screen pass that shades once (`fs_once`).
    Once,
    OncePlanes,
    BlendOnce,
    BlendOnce2s,
    Colour,
    Colour2s,
    Solid,
    Solid2s,
    Fringe,
    Fringe2s,
}

const SLOTS: usize = Slot::Fringe2s as usize + 1;

/// Keep just the colour passes of the active method. The stochastic
/// accumulation uses the sorted colour shader and its own render target.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Default, Debug)]
pub(super) enum Blend {
    #[default]
    Exact,
    Sorted,
    /// Sorted with the optional solid and fringe variants for Layers / Split.
    Split,
    Stochastic(u32),
}

impl Blend {
    fn includes(self, i: usize) -> bool {
        if i < Slot::BlendOnce as usize {
            return true;
        }
        match self {
            Self::Exact => i < Slot::Colour as usize,
            Self::Sorted | Self::Split => i >= Slot::Colour as usize,
            Self::Stochastic(_) => (Slot::Colour as usize..Slot::Solid as usize).contains(&i),
        }
    }
}

/// How a generic pipeline was described, to make it again folded.
struct Source {
    module: wgpu::ShaderModule,
    layout: wgpu::PipelineLayout,
    desc: pipeline_batch::Owned,
}

impl Source {
    fn new(module: &wgpu::ShaderModule, layout: &wgpu::PipelineLayout, d: PipeDesc<'_>) -> Self {
        Self {
            module: module.clone(),
            layout: layout.clone(),
            desc: pipeline_batch::Owned::new(d),
        }
    }
}

/// Takes the description of each pipeline to fold as `make_pipelines`
/// writes it.
#[derive(Default)]
pub(super) struct Recorder {
    sources: RefCell<[Option<Source>; SLOTS]>,
    /// The water's: its surface's, then the one that clamps its depth
    /// itself where the device cannot.
    water: RefCell<Vec<Source>>,
}

impl Recorder {
    pub(super) fn note(&self, slot: Slot, module: &wgpu::ShaderModule, layout: &wgpu::PipelineLayout, d: PipeDesc<'_>) {
        self.sources.borrow_mut()[slot as usize] = Some(Source::new(module, layout, d));
    }

    /// One of the water's, in the order of a [`WaterSet`]'s.
    pub(super) fn note_water(&self, module: &wgpu::ShaderModule, layout: &wgpu::PipelineLayout, d: PipeDesc<'_>) {
        self.water.borrow_mut().push(Source::new(module, layout, d));
    }

    /// The folding of a `Pipelines` made from a module that is `foldable`
    /// ([`foldable`]).
    /// `read`: the scene's module as `shader_prune` read it, for the sets'
    /// own fragment modules (none: the pruning is off).
    pub(super) fn finish(self, foldable: bool, read: Option<Arc<naga::Module>>, paths: super::ShaderPaths) -> Folder {
        let sources: Vec<Source> = self.sources.into_inner().into_iter().flatten().collect();
        let water = self.water.into_inner();
        let whole = foldable && sources.len() == SLOTS && !water.is_empty();
        if !whole {
            // (the tests fail on it; at run time the generic pipelines draw)
            log::warn!("pipeline fold: the scene's module or a pipeline to fold is missing, nothing is folded");
        }
        Folder {
            paths,
            sources: whole.then(|| Arc::from(sources)),
            water_sources: whole.then(|| Arc::from(water)),
            read,
            fold: Fold::default(),
            weather: Fold::default(),
            materials: Materials::default(),
            water: Fold::default(),
            above: false,
            mode: Mode::from_env(),
            water_mode: Mode::water_from_env(),
            more: More::from_env(),
            prune: crate::shader_prune::Mode::from_env(),
        }
    }
}

/// The folded pipelines of one combination of switches.
pub(super) struct Set {
    pub sky: wgpu::RenderPipeline,
    pub terrain: wgpu::RenderPipeline,
    pub terrain_pbr: wgpu::RenderPipeline,
    pub opaque: wgpu::RenderPipeline,
    pub opaque_2s: wgpu::RenderPipeline,
    pub mask: wgpu::RenderPipeline,
    pub mask_2s: wgpu::RenderPipeline,
    pub once: wgpu::RenderPipeline,
    pub once_planes: wgpu::RenderPipeline,
    pub blend: Blended,
}

/// Each material compiles and becomes usable independently. Turning a
/// camera does not create cache keys for every combination in view.
#[derive(Default)]
pub(super) struct Materials<T> {
    pub diffuse: T,
    pub pbr: T,
    pub legacy: T,
}

impl<T> Materials<T> {
    fn update<U>(&mut self, mut f: impl FnMut(BlendClass, &mut T) -> U) -> Materials<U> {
        Materials {
            diffuse: f(BlendClass::Diffuse, &mut self.diffuse),
            pbr: f(BlendClass::Pbr, &mut self.pbr),
            legacy: f(BlendClass::Legacy, &mut self.legacy),
        }
    }
}

pub(super) type Ready = Materials<Option<Arc<MaterialSet>>>;

/// Compiled only for the active method. The split mode also draws static
/// faces with a single colour pass.
pub(super) enum MaterialSet {
    Exact(SidedPipelines),
    Split {
        colour: SidedPipelines,
        solid: SidedPipelines,
        fringe: SidedPipelines,
    },
}

/// The target and coverage both matter. In particular a failed Exact
/// allocation can change the order after this frame chose its folded set.
#[derive(Clone, Copy)]
pub(super) enum MaterialPass {
    Disabled,
    Exact,
    Colour,
    Solid,
    Fringe,
}

impl MaterialSet {
    pub(super) fn select(&self, pass: MaterialPass) -> Option<&SidedPipelines> {
        match (self, pass) {
            (Self::Exact(pair), MaterialPass::Exact) => Some(pair),
            (Self::Split { colour, .. }, MaterialPass::Colour) => Some(colour),
            (Self::Split { solid, .. }, MaterialPass::Solid) => Some(solid),
            (Self::Split { fringe, .. }, MaterialPass::Fringe) => Some(fringe),
            _ => None,
        }
    }
}

/// Only substitute a pair for its own draw. A target allocation can
/// fail after the set was chosen, sending a frame to another method.
pub(super) enum Blended {
    Exact(SidedPipelines),
    Sorted {
        colour: SidedPipelines,
        solid: SidedPipelines,
        fringe: SidedPipelines,
    },
    Stochastic(u32, SidedPipelines),
}

impl Blended {
    fn new(made: &mut impl Iterator<Item = wgpu::RenderPipeline>, blend: Blend) -> Option<Self> {
        Some(match blend {
            Blend::Exact => Self::Exact([made.next()?, made.next()?]),
            Blend::Sorted | Blend::Split => Self::Sorted {
                colour: [made.next()?, made.next()?],
                solid: [made.next()?, made.next()?],
                fringe: [made.next()?, made.next()?],
            },
            Blend::Stochastic(samples) => Self::Stochastic(samples, [made.next()?, made.next()?]),
        })
    }

    /// The sorted order's colour pass.
    pub fn colour(&self) -> Option<&SidedPipelines> {
        match self {
            Self::Sorted { colour, .. } => Some(colour),
            _ => None,
        }
    }
}

impl Set {
    fn new(made: Vec<wgpu::RenderPipeline>, blend: Blend) -> Option<Self> {
        let mut made = made.into_iter();
        let set = Self {
            sky: made.next()?,
            terrain: made.next()?,
            terrain_pbr: made.next()?,
            opaque: made.next()?,
            opaque_2s: made.next()?,
            mask: made.next()?,
            mask_2s: made.next()?,
            once: made.next()?,
            once_planes: made.next()?,
            blend: Blended::new(&mut made, blend)?,
        };
        made.next().is_none().then_some(set)
    }
}

/// What draws the faces that show water or snow on an avatar, apart from
/// the rest of a scene drawn with a set that knows neither.
pub(super) struct WeatherSet {
    /// In the order of the main bins (gpu_cull.rs `MAIN_BINS`).
    pub solid: [wgpu::RenderPipeline; 4],
    pub blend: Blended,
}

impl WeatherSet {
    fn takes(i: usize, blend: Blend) -> bool {
        i >= Slot::Opaque as usize && i != Slot::Once as usize && i != Slot::OncePlanes as usize && blend.includes(i)
    }

    fn new(made: Vec<wgpu::RenderPipeline>, blend: Blend) -> Option<Self> {
        let mut made = made.into_iter();
        let set = Self {
            solid: [made.next()?, made.next()?, made.next()?, made.next()?],
            blend: Blended::new(&mut made, blend)?,
        };
        made.next().is_none().then_some(set)
    }
}

/// The water's folded pipelines for one combination of switches.
pub(super) struct WaterSet {
    /// The surface's.
    pub water: wgpu::RenderPipeline,
    /// The one that clamps its depth itself, on a device that cannot.
    pub unclipped: Option<wgpu::RenderPipeline>,
}

impl WaterSet {
    fn new(made: Vec<wgpu::RenderPipeline>) -> Option<Self> {
        let mut made = made.into_iter();
        Some(Self {
            water: made.next()?,
            unclipped: made.next(),
        })
    }
}

/// The labels of the water's pipelines (`make_pipelines`).
pub(super) const WATER_LABELS: [&str; 2] = ["water", "portable water depth clamp"];

/// Optional rain pipelines are built with the scene, but need the same
/// fallback as a folded set if the driver invalidates one on first use.
pub(super) const RAIN_LABELS: [&str; 3] = ["rain rings", "rain only", "rain only (G-buffer)"];
static RAIN_REFUSED: AtomicBool = AtomicBool::new(false);

pub(super) fn rain_available() -> bool {
    !RAIN_REFUSED.load(Ordering::Relaxed)
}

const DIFFUSE_LABEL: &str = "blend diffuse";
const PBR_LABEL: &str = "blend PBR";
const LEGACY_LABEL: &str = "blend legacy";

fn material_label(class: BlendClass) -> &'static str {
    match class {
        BlendClass::Diffuse => DIFFUSE_LABEL,
        BlendClass::Pbr => PBR_LABEL,
        BlendClass::Legacy => LEGACY_LABEL,
        BlendClass::Full => unreachable!("only specialised materials compile separately"),
    }
}

/// What ends the label of a folded pipeline (`Batch::add_folded`): an
/// error wgpu reports for one names it apart from its generic pipeline
/// ([`note_gpu_error`]).
const LABEL_MARK: &str = " (folded)";

/// The label of the folded copy of the pipeline labelled `label`.
pub(super) fn folded_label(label: &str) -> String {
    format!("{label}{LABEL_MARK}")
}

/// The scene's folding is off for the rest of the session, in every renderer
/// of the process: [`MAX_REFUSED`] of its sets were refused, or a worker
/// could not start ([`Folder::frame`]), or a frame was rejected for one of
/// its pipelines ([`note_gpu_error`]).
static SCENE_REFUSED: AtomicBool = AtomicBool::new(false);

/// Optional blend pipelines have their own failure budget.
static MATERIAL_REFUSED: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);

/// The water's, for the same reasons ([`MAX_WATER_REFUSED`],
/// [`Folder::frame_water`]). Apart: a compiler that refuses the one's sets
/// takes the other's (an M5, in the demo without the sun's shadows: every
/// water set, and none of the scene's), and either alone is worth keeping.
static WATER_REFUSED: AtomicBool = AtomicBool::new(false);

/// What the workers of every renderer of the process compile and were
/// refused.
static SESSION: Mutex<Session> = Mutex::new(Session::new());

/// The scene's sets refused before its folding is off for the session. Apple's compiler
/// crashes on some sets and takes the others: on an M5 (macOS 27.2), it
/// refuses those without the sun's shadows, and the ones with them draw the
/// world a tenth faster. But each refusal is a crash of that compiler, and
/// a change of graphics preset makes new pipelines and a new folding (26
/// crash reports in one session on an M3, 2026-12-09): a set refused once
/// is not compiled again, and a second one is the last.
const MAX_REFUSED: usize = 2;

/// The water's: its sets differ by little.
const MAX_WATER_REFUSED: usize = 1;

/// The sets compiled in this session, by their switches. The pipelines made
/// again (other shader paths, another graphics preset) do not bring back a
/// set that was refused: Apple's compiler refused it there too. And they do
/// not wait for the worker of the ones before them, so it is the worker that
/// says what came of its set.
///
/// They compile one at a time, the scene's and the water's alike: where
/// Apple's compiler dies on a pipeline, every pipeline it was compiling for
/// the process fails with it, and two sets at once would each be blamed for
/// the other's.
struct Session {
    refused: Vec<Switches>,
    compiling: Option<Switches>,
}

impl Session {
    const fn new() -> Self {
        Self {
            refused: Vec::new(),
            compiling: None,
        }
    }

    /// Whether the set of `switches` may be compiled now.
    fn allows(&self, switches: Switches) -> bool {
        self.compiling.is_none() && !self.over(switches) && !self.refused.contains(&switches)
    }

    /// Whether the folding is off for sets of the kind of `switches`' own:
    /// the scene, diffuse blends and water are counted separately.
    fn over(&self, switches: Switches) -> bool {
        if switches.material != BlendClass::Full {
            return self.refused.iter().any(|s| s.material == switches.material);
        }
        let water = switches.water.is_some();
        let refused = self
            .refused
            .iter()
            .filter(|s| s.material == BlendClass::Full && s.water.is_some() == water)
            .count();
        refused >= if water { MAX_WATER_REFUSED } else { MAX_REFUSED }
    }

    fn begin(&mut self, switches: Switches) {
        self.compiling = Some(switches);
    }

    /// The set of `switches` is made, or `refused`; whether the folding of
    /// its kind ends there.
    fn end(&mut self, switches: Switches, refused: bool) -> bool {
        self.compiling = None;
        if refused {
            self.refused.push(switches);
        }
        self.over(switches)
    }
}

/// Whether a frame may have a set compiled. `remade`: the pipelines are
/// being made again, and the folding with them. `paused` and
/// `shadows_to_come` (`FrameParams`): the frame's sun shadows are off where
/// the scene's are on, a set no scene would be drawn with.
pub(super) fn settled(remade: bool, paused: bool, shadows_to_come: bool) -> bool {
    !remade && !paused && !shadows_to_come
}

fn refuse_scene_for_session(why: &str) {
    if !SCENE_REFUSED.swap(true, Ordering::Relaxed) {
        log::warn!("pipeline fold: the scene's off for the rest of the session ({why}), its generic pipelines draw");
    }
}

fn refuse_material_for_session(class: BlendClass, why: &str) {
    let bit = 1 << (class as u8);
    if MATERIAL_REFUSED.fetch_or(bit, Ordering::Relaxed) & bit == 0 {
        log::warn!(
            "pipeline fold: {} off for the rest of the session ({why}), using full materials",
            material_label(class)
        );
    }
}

fn refuse_water_for_session(why: &str) {
    if !WATER_REFUSED.swap(true, Ordering::Relaxed) {
        log::warn!("pipeline fold: the water's off for the rest of the session ({why}), its generic pipeline draws");
    }
}

/// Called with the text of every error that reaches the device's handler
/// (main_thread.rs). The safety net behind [`compile`]'s check: a set the
/// check let through with a pipeline the device holds invalid voids every
/// frame drawn with it ("RenderPipeline with 'opaque' label is invalid"
/// once a frame, the screen black: an M3 before the check caught the
/// internal errors). The frame after it draws with the generic pipelines.
pub(crate) fn note_gpu_error(text: &str) {
    let why = "a frame was rejected for a folded pipeline";
    match rejected_pipeline(text) {
        Some(label) if RAIN_LABELS.contains(&label) => {
            if !RAIN_REFUSED.swap(true, Ordering::Relaxed) {
                log::warn!("wet ground: the device rejected '{label}', using the full shader for the rest of the session");
            }
        }
        Some(DIFFUSE_LABEL) => refuse_material_for_session(BlendClass::Diffuse, why),
        Some(PBR_LABEL) => refuse_material_for_session(BlendClass::Pbr, why),
        Some(LEGACY_LABEL) => refuse_material_for_session(BlendClass::Legacy, why),
        Some(label) if WATER_LABELS.contains(&label) => refuse_water_for_session(why),
        Some(_) => refuse_scene_for_session(why),
        None => {}
    }
}

/// Identify only pipelines with a fallback. For a folded pipeline, return
/// the label of its generic one.
fn rejected_pipeline(text: &str) -> Option<&str> {
    text.lines().find_map(|l| {
        let (_, label) = l.split_once("RenderPipeline with '")?;
        let label = label.trim_end().strip_suffix("' label is invalid")?;
        label
            .strip_suffix(LABEL_MARK)
            .or_else(|| RAIN_LABELS.contains(&label).then_some(label))
    })
}

/// `AURORA_PIPELINE_FOLD_BREAK`: every set's opaque pipeline made with a
/// fragment entry point its module lacks, which any device refuses, to
/// meet on any PC what a Mac whose compiler fails meets (docs/TESTING.md).
#[derive(Clone, Copy, PartialEq, Debug)]
enum Break {
    None,
    /// `refused`: the set is refused, the generic pipelines draw.
    Refused,
    /// `accepted`: the set is drawn anyway, as before the check caught
    /// Metal's failures: the safety net ([`note_gpu_error`]) turns it off.
    Accepted,
    /// `water`: the water's sets alone are refused.
    Water,
    /// `all`: the water's and the scene's.
    All,
}

impl Break {
    fn parse(value: Option<&str>) -> Self {
        match value.map(str::trim) {
            Some("refused") => Self::Refused,
            Some("accepted") => Self::Accepted,
            Some("water") => Self::Water,
            Some("all") => Self::All,
            _ => Self::None,
        }
    }

    /// Whether the scene's sets are broken.
    fn scene(self) -> bool {
        matches!(self, Self::Refused | Self::Accepted | Self::All)
    }

    /// Whether the water's are.
    fn water(self) -> bool {
        matches!(self, Self::Water | Self::All)
    }

    fn from_env() -> Self {
        static BREAK: std::sync::OnceLock<Break> = std::sync::OnceLock::new();
        *BREAK.get_or_init(|| Self::parse(std::env::var("AURORA_PIPELINE_FOLD_BREAK").ok().as_deref()))
    }
}

/// Only for the split fragment stages. Substitute the facts guaranteed by
/// DrawRecord::blend_class for diffuse faces, leaving the full shader
/// (including its vertex stage) intact. The shader tests check these
/// predicates on the baked source with and without optional paths.
fn color_only_source(mut s: String) -> Option<String> {
    const _: () = assert!(crate::textures::FLAT_NORMAL == 1 && crate::textures::WHITE == 0);
    fn patch(s: &mut String, entry: &str, values: &[(&str, &str)]) -> Option<()> {
        let start = s.find(&format!("fn {entry}("))?;
        let end = start + s[start..].find("\n}")?;
        let mut part = s[start..end].to_owned();
        if !part.contains("let rec = &records[in.record];") {
            return None;
        }
        for &(from, to) in values {
            if !part.contains(from) {
                return None;
            }
            part = part.replace(from, to);
        }
        s.replace_range(start..end, &part);
        Some(())
    }
    patch(
        &mut s,
        "eval_material_base",
        &[
            ("rec.tex.y", "1u"),
            ("rec.tex.z", "0u"),
            ("rec.tex.w", "0u"),
            // Simplified glTF keeps its linear face tint on wet avatars too.
            ("(rec.flags.x & (FLAG_PBR | FLAG_ALPHA_BLEND)) == FLAG_PBR", "false"),
            ("(rec.flags.x & FLAG_LEGACY_MAT) != 0u", "false"),
            ("(rec.flags.x & FLAG_LEGACY_MAT) == 0u", "true"),
            ("(rec.flags.x & FLAG_EMISSIVE_MASK) != 0u", "false"),
        ],
    )?;
    patch(
        &mut s,
        "shade_material",
        &[
            ("(rec.flags.x & FLAG_ALPHA_BLEND) != 0u", "true"),
            ("(rec.flags.x & FLAG_PBR) != 0u && rec.legacy.w >= 0.0", "false"),
            (
                "(rec.flags.x & (FLAG_LEGACY_MAT | FLAG_ALPHA_BLEND)) == (FLAG_LEGACY_MAT | FLAG_ALPHA_BLEND)",
                "false",
            ),
        ],
    )?;
    patch(
        &mut s,
        "fs_blend",
        &[
            // Diffuse may still be alpha-tested, including simplified glTF.
            // Keep the mask and the single depth-dependent exit intact.
            ("(rec.flags.x & FLAG_PORTAL_EFFECT) != 0u", "false"),
            (
                "legacy_may_glare(in.record, m.legacy_env, m.legacy_spec.a, in.world_pos, in.clip.xy)",
                "false",
            ),
        ],
    )?;
    Some(s)
}

/// Only dry diffuse runs may use these stages. Set the constant before
/// pruning so generic stages never have to carry both material paths.
/// Check the declaration independently of checkout line endings.
fn diffuse_source(mut s: String) -> Option<String> {
    const _: () = assert!(crate::textures::FLAT_NORMAL == 1 && crate::textures::WHITE == 0);
    const DECL: &str = "const BLEND_DIFFUSE: bool = false;";
    let (before, after) = s.split_once(DECL)?;
    if after.contains(DECL) {
        return None;
    }
    let start = before.len();
    s.replace_range(start..start + DECL.len(), "const BLEND_DIFFUSE: bool = true;");
    Some(s)
}

/// The worker can only reproduce the baked scene.
fn materials_available() -> bool {
    static DEMO_WATER: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    !crate::shader_reload::active() && !*DEMO_WATER.get_or_init(|| std::env::var("AURORA_DEMO_WATER_SHADERS").as_deref() == Ok("1"))
}

fn compile_material(
    device: &wgpu::Device,
    sources: &[Source],
    read: Option<&naga::Module>,
    paths: super::ShaderPaths,
    switches: Switches,
) -> Option<MaterialSet> {
    if !materials_available() {
        return None;
    }
    let label = material_label(switches.material);
    let mut constants = switches.constants();
    let flag = match switches.material {
        BlendClass::Pbr => flags::PBR,
        BlendClass::Legacy => flags::LEGACY_MAT,
        _ => 0,
    };
    constants.push(("BLEND_CLASS", f64::from(flag)));
    // Mapped materials keep the scene vertex shader, layout, and parsed
    // module. Only diffuse needs a new module with narrower inputs.
    let source = if switches.material == BlendClass::Diffuse {
        let scene = super::exact_writes(super::scene_shader_source(device.features(), paths), &device.adapter_info());
        Some(if !switches.avatars.any() {
            diffuse_source(scene)?
        } else {
            color_only_source(scene)?
        })
    } else {
        None
    };
    let (pipes, error) = crate::gpu_alloc::scoped_error(device, || {
        let fresh = source
            .as_ref()
            .map(|src| crate::shader_prune::create_shader_module_read(device, label, src));
        let (module, read) = match &fresh {
            Some((module, read)) => (Some(module), read.as_deref()),
            None => (None, read),
        };
        let pruned = read
            .filter(|_| switches.pruned)
            .and_then(|r| crate::shader_prune::folded_module(device, &folded_label(label), r, &constants));
        let fragment = pruned.as_ref().or(module);
        let batch = pipeline_batch::Batch::default();
        let pair = |first: Slot| {
            std::array::from_fn(|side| {
                let s = &sources[first as usize + side];
                // The diffuse module skips tangents and weather after
                // computing exactly the same invariant vertex position.
                let vertex = module.filter(|_| !switches.avatars.any()).unwrap_or(&s.module);
                let desc = s.desc.with_label(label);
                batch.add_folded(vertex, fragment, &s.layout, &desc, &constants)
            })
        };
        if switches.blend == Blend::Exact {
            let once = pair(Slot::BlendOnce);
            MaterialSet::Exact(once.resolve(&mut batch.run(device)))
        } else {
            let slots = [Slot::Colour, Slot::Solid, Slot::Fringe].map(pair);
            let [colour, solid, fringe] = slots.resolve(&mut batch.run(device));
            MaterialSet::Split { colour, solid, fringe }
        }
    });
    if let Some(error) = error {
        log::warn!("pipeline fold: {label} pipelines refused, using full materials: {error}");
        return None;
    }
    Some(pipes)
}

/// On a worker: the pipelines of `sources` folded for `switches`, or none
/// when the device refused one of them (a validation, memory or internal
/// error: Metal's compiler failing is an internal one,
/// `gpu_alloc::scoped_error`).
/// `read`: the scene's module, to make the set's fragment module from.
/// `broken`: which of them is made to be refused ([`Break`]); `takes`:
/// `Job::takes`.
fn compile(
    device: &wgpu::Device,
    what: &str,
    sources: &[Source],
    read: Option<&naga::Module>,
    switches: Switches,
    (broken, takes): (Option<usize>, fn(usize, Blend) -> bool),
) -> Option<Vec<wgpu::RenderPipeline>> {
    let constants = switches.constants();
    let solid_constants = (what == "scene").then(|| {
        constants
            .iter()
            .map(|&(k, v)| (k, if k == "FOLD_BLEND_SHADE" { 0.0 } else { v }))
            .collect::<Vec<_>>()
    });
    let (made, error) = crate::gpu_alloc::scoped_error(device, || {
        // the fragment stages' module, for the set's constants and no
        // others. Both scene modules use the generic blend class.
        // Solid slots also drop the translucent receiver and lighting paths.
        let folded = |label: &str, values: &[(&str, f64)]| {
            let read = read.filter(|_| switches.pruned)?;
            let mut given = values.to_vec();
            if switches.water.is_none() {
                given.push(("BLEND_CLASS", 0.0));
            }
            crate::shader_prune::folded_module(device, label, read, &given)
        };
        let fragment = folded(&format!("{what} folded"), &constants);
        let solid_fragment = solid_constants.as_deref().and_then(|values| folded("scene solid folded", values));
        let batch = pipeline_batch::Batch::default();
        let slots: Vec<pipeline_batch::Slot> = sources
            .iter()
            .enumerate()
            .filter(|(i, _)| takes(*i, switches.blend))
            .map(|(i, s)| {
                let changed;
                let desc = if broken == Some(i) {
                    changed = s.desc.without_fragment_entry();
                    &changed
                } else if let Blend::Stochastic(samples) = switches.blend
                    && i >= Slot::Colour as usize
                {
                    changed = s.desc.with_target(samples, super::st_additive());
                    &changed
                } else {
                    &s.desc
                };
                let is_solid = solid_constants.is_some() && i < Slot::BlendOnce as usize;
                let (frag_mod, slot_consts) = if is_solid {
                    (solid_fragment.as_ref(), solid_constants.as_deref().unwrap_or(&constants))
                } else {
                    (fragment.as_ref(), constants.as_slice())
                };
                batch.add_folded(&s.module, frag_mod, &s.layout, desc, slot_consts)
            })
            .collect();
        let mut done = batch.run(device);
        slots.into_iter().map(|slot| slot.resolve(&mut done)).collect()
    });
    if let Some(error) = error {
        if Break::from_env() != Break::Accepted {
            log::warn!("pipeline fold: a folded pipeline was refused (the {what}), the generic ones draw: {error}");
            return None;
        }
        log::warn!("pipeline fold: a refused set drawn anyway (AURORA_PIPELINE_FOLD_BREAK=accepted): {error}");
    }
    Some(made)
}

/// Which set a frame draws with, and when one is compiled. `P` is a
/// [`Set`]; the tests fold numbers.
pub(super) struct Fold<P> {
    /// The sets made, the most recently drawn last.
    made: Vec<(Switches, Arc<P>)>,
    /// The set being compiled.
    pending: Option<(Switches, Receiver<Option<P>>)>,
    /// The switches of the last frame, and for how many frames in a row.
    held: Option<(Switches, u32)>,
    /// A set's worker failed, or the folding is off for the session:
    /// nothing more is compiled for these pipelines.
    refused: bool,
}

impl<P> Default for Fold<P> {
    fn default() -> Self {
        Self {
            made: Vec::new(),
            pending: None,
            held: None,
            refused: false,
        }
    }
}

impl<P> Fold<P> {
    /// The set a frame with the switches `now` draws with, or none: the
    /// generic pipelines. `start` starts the compiling of a set and gives
    /// where it will arrive (none: it could not start).
    pub(super) fn frame(&mut self, now: Option<Switches>, start: impl FnOnce(Switches) -> Option<Receiver<Option<P>>>) -> Option<Arc<P>> {
        self.frame_when(now, true, start)
    }

    /// Keep counting stable frames while another set has the compiler.
    fn frame_when(
        &mut self,
        now: Option<Switches>,
        available: bool,
        start: impl FnOnce(Switches) -> Option<Receiver<Option<P>>>,
    ) -> Option<Arc<P>> {
        self.collect();
        let Some(now) = now else {
            self.held = None;
            return None;
        };
        let frames = match self.held {
            Some((held, frames)) if held == now => frames.saturating_add(1),
            _ => 1,
        };
        self.held = Some((now, frames));
        if let Some(drawn) = self.made_for(now) {
            return Some(drawn);
        }
        let pair = now.blend == Blend::Exact && now.material != BlendClass::Full;
        if available && self.pending.is_none() && !self.refused && frames >= if pair { HOLD_PAIR } else { HOLD_FRAMES } {
            match start(now) {
                Some(done) => self.pending = Some((now, done)),
                None => self.refused = true,
            }
        }
        None
    }

    /// [`Self::frame`] while the pipelines are being made again, this
    /// folding with them: a set made still draws, none is compiled, which
    /// would be for pipelines about to be dropped.
    pub(super) fn frame_idle(&mut self, now: Option<Switches>) -> Option<Arc<P>> {
        self.collect();
        self.held = None;
        self.made_for(now?)
    }

    /// A projector can reappear on any frame. Immediately use a shader
    /// which handles it, even when the point-light set has just finished.
    /// Keep building the general set through brief projector-free gaps.
    fn material_target(&self, mut general: Switches, words: &Words) -> Switches {
        if general.material == BlendClass::Full {
            return general;
        }
        // Even a wet palette can go without a veil, and dry faces may
        // need one. Keep it independent of the avatar marks.
        general.no_rain_veil = words.no_rain_veil;
        if words.projectors != [0, 0]
            || words.listed_projectors
            || general.avatars.any()
            || (self.held.is_some_and(|(key, _)| key == general) && !self.made.iter().any(|(key, _)| *key == general))
        {
            return general;
        }
        Switches {
            blend_lights: BlendLights::Points,
            ..general
        }
    }

    /// While a narrower set is compiling, a set that still checks for
    /// projectors or distant rain can draw. Never the other way round.
    fn material_fallback(&mut self, target: Switches) -> Option<Arc<P>> {
        let lamps = Switches {
            blend_lights: BlendLights::All,
            ..target
        };
        let rain = Switches {
            no_rain_veil: false,
            ..target
        };
        let both = Switches {
            no_rain_veil: false,
            ..lamps
        };
        [lamps, rain, both]
            .into_iter()
            .filter(|s| *s != target)
            .find_map(|s| self.made_for(s))
    }

    /// The set made for `now`, which becomes the most recently drawn.
    fn made_for(&mut self, now: Switches) -> Option<Arc<P>> {
        let at = self.made.iter().position(|(s, _)| *s == now)?;
        let set = self.made.remove(at);
        let drawn = set.1.clone();
        self.made.push(set);
        Some(drawn)
    }

    /// Every set dropped and none compiled any more: the generic pipelines
    /// draw from now on.
    fn refuse(&mut self) {
        self.made.clear();
        self.pending = None;
        self.refused = true;
    }

    /// Takes the set a worker finished.
    fn collect(&mut self) {
        let Some((switches, done)) = &self.pending else { return };
        match done.try_recv() {
            Ok(Some(set)) => {
                self.made.retain(|(s, _)| s != switches);
                self.made.push((*switches, Arc::new(set)));
                // Two variants per material (e.g. with and without projectors)
                // keep as many Exact pairs as one scene cache holds sets.
                let limit = if switches.material == BlendClass::Full { MAX_SETS } else { 2 };
                if self.made.len() > limit {
                    self.made.remove(0);
                }
                // (how long it took: pipeline_batch's line before this one)
                let kind = match switches.material {
                    BlendClass::Full => "a set",
                    BlendClass::Diffuse => "a diffuse set",
                    BlendClass::Pbr => "a PBR set",
                    BlendClass::Legacy => "a legacy set",
                };
                log::info!(
                    "pipeline fold: {kind} made for the frame's switches ({} kept), avatars: {:?}, blend: {:?}",
                    self.made.len(),
                    switches.avatars,
                    switches.water.is_none().then_some(switches.blend)
                );
                self.pending = None;
            }
            // (refused, said by the worker: [`SESSION`] keeps it)
            Ok(None) => self.pending = None,
            // (the worker is gone)
            Err(TryRecvError::Disconnected) => {
                self.refused = true;
                self.pending = None;
            }
            Err(TryRecvError::Empty) => {}
        }
    }

    #[cfg(test)]
    fn sets(&self) -> usize {
        self.made.len()
    }
}

/// The folding of one `Pipelines`: dropped and made again with them (a
/// settings change, a shader reload), its sets with it.
pub(super) struct Folder {
    /// Rebuild the split fragments on their worker only, without retaining
    /// another copy of the scene source for every transparency method.
    paths: super::ShaderPaths,
    /// None: nothing is folded (`Recorder::finish`).
    sources: Option<Arc<[Source]>>,
    water_sources: Option<Arc<[Source]>>,
    /// The scene's module read, for the sets' own fragment modules.
    read: Option<Arc<naga::Module>>,
    fold: Fold<Set>,
    /// The faces with water or snow on them, where they are drawn apart.
    weather: Fold<WeatherSet>,
    materials: Materials<Fold<MaterialSet>>,
    water: Fold<WaterSet>,
    /// The last frame's [`WaterSwitches::above`].
    above: bool,
    mode: Mode,
    /// The water's, on top of `mode`.
    water_mode: Mode,
    more: More,
    prune: crate::shader_prune::Mode,
}

impl Folder {
    /// Both sets use the same switches. The small set can be ready much
    /// sooner than the full scene. The session still serializes workers.
    pub(super) fn frame(
        &mut self,
        device: &wgpu::Device,
        lost: &DeviceLost,
        workers: &mut Vec<JoinHandle<()>>,
        words: &Words,
        settled: bool,
        visible: &[BlendClass],
    ) -> (Option<Arc<Set>>, Ready) {
        if SCENE_REFUSED.load(Ordering::Relaxed) {
            self.fold.refuse();
            self.materials.update(|_, fold| fold.refuse());
            return (None, Ready::default());
        }
        let Some(sources) = self.sources.as_ref() else {
            return (None, Ready::default());
        };
        let clock = SystemTime::now();
        let mut now = self.switches(words, clock);
        // Off/alt retain every other folded switch for an A/B measurement.
        static DRY: std::sync::OnceLock<Mode> = std::sync::OnceLock::new();
        let mode = DRY.get_or_init(|| Mode::parse(std::env::var("AURORA_PIPELINE_FOLD_DRY").ok().as_deref()));
        let dry_enabled = mode.folds(clock);
        if let Some(s) = &mut now
            && !dry_enabled
        {
            s.avatars = AvatarMarks::BOTH;
        }
        let enabled = !visible.is_empty() && materials_available();
        let wanted = now.filter(|_| enabled);
        let broken = if enabled { Break::from_env() } else { Break::None };
        // One compiler for the process. Count consecutive visible frames
        // for every class even while another one has the compiler.
        let materials = self.materials.update(|class, fold| {
            if MATERIAL_REFUSED.load(Ordering::Relaxed) & (1 << class as u8) != 0 {
                fold.refuse();
                return None;
            }
            let target = wanted
                .filter(|_| visible.contains(&class))
                .and_then(|s| s.for_material(class, dry_enabled, broken))
                .map(|s| fold.material_target(s, words));
            let available = target.is_some_and(|s| SESSION.lock().allows(s));
            let made = fold.frame_when(target, available, |switches| {
                let (device, lost, sources, paths) = (device.clone(), lost.clone(), sources.clone(), self.paths);
                let read = self.read.clone();
                let cache = crate::pipeline_cache::capture(&device);
                let (done, worker) = start_worker(
                    &SESSION,
                    switches,
                    move || lost.get() || !materials_available(),
                    move || {
                        let _lowered = pipeline_batch::Schedule::Background.set_priority();
                        let _cache = crate::pipeline_cache::enter(&cache);
                        compile_material(&device, &sources, read.as_deref(), paths, switches)
                    },
                )?;
                workers.retain(|w| !w.is_finished());
                workers.push(worker);
                Some(done)
            });
            if fold.refused {
                refuse_material_for_session(class, "a set's worker failed");
                return None;
            }
            made.or_else(|| target.and_then(|key| fold.material_fallback(key)))
        });
        if !settled {
            return (self.fold.frame_idle(now), materials);
        }
        let mut available = true;
        if let Some(key) = now {
            let session = SESSION.lock();
            available = session.allows(key);
            if !available && !session.compiling.is_some_and(|s| s.material != BlendClass::Full) {
                return (self.fold.frame_idle(now), materials);
            }
        }
        let read = &self.read;
        let scene = self.fold.frame_when(now, available, |switches| {
            let job = Job {
                what: "scene",
                sources,
                broken: Break::from_env().scene().then_some(Slot::Opaque as usize),
                takes: |i, blend| blend.includes(i),
            };
            let (done, worker) = start(device, lost, job, read.clone(), switches, move |made| {
                Set::new(made, switches.blend)
            })?;
            workers.retain(|w| !w.is_finished());
            workers.push(worker);
            Some(done)
        });
        if self.fold.refused {
            refuse_scene_for_session("a set's worker failed");
            return (None, Ready::default());
        }
        (scene, materials)
    }

    /// The set that draws the faces with water or snow on them, `words` with
    /// the scene's marks: as [`Self::frame`], after it in a frame. None for a
    /// frame that draws none apart.
    pub(super) fn frame_weather(
        &mut self,
        device: &wgpu::Device,
        lost: &DeviceLost,
        workers: &mut Vec<JoinHandle<()>>,
        words: Option<&Words>,
        settled: bool,
    ) -> Option<Arc<WeatherSet>> {
        if SCENE_REFUSED.load(Ordering::Relaxed) {
            self.weather.refuse();
            return None;
        }
        let sources = self.sources.as_ref()?;
        let now = words.and_then(|w| self.switches(w, SystemTime::now()));
        if !settled || now.is_some_and(|s| !SESSION.lock().allows(s)) {
            return self.weather.frame_idle(now);
        }
        let read = &self.read;
        let drawn = self.weather.frame(now, |switches| {
            let job = Job {
                what: "avatars' weather",
                sources,
                broken: Break::from_env().scene().then_some(Slot::Opaque as usize),
                takes: WeatherSet::takes,
            };
            let (done, worker) = start(device, lost, job, read.clone(), switches, move |made| {
                WeatherSet::new(made, switches.blend)
            })?;
            workers.retain(|w| !w.is_finished());
            workers.push(worker);
            Some(done)
        });
        if self.weather.refused {
            refuse_scene_for_session("a set's worker failed");
            return None;
        }
        drawn
    }

    /// The set the water of the frame of `words` is drawn with, as
    /// [`Self::frame`]; `water` is none on a frame that draws none of it.
    pub(super) fn frame_water(
        &mut self,
        device: &wgpu::Device,
        lost: &DeviceLost,
        workers: &mut Vec<JoinHandle<()>>,
        words: &Words,
        water: Option<&WaterWords>,
        settled: bool,
    ) -> Option<Arc<WaterSet>> {
        if WATER_REFUSED.load(Ordering::Relaxed) {
            self.water.refuse();
            return None;
        }
        let drawn = self.frame_water_folding(device, lost, workers, words, water, settled);
        if self.water.refused {
            refuse_water_for_session("a set's worker failed");
            return None;
        }
        drawn
    }

    fn frame_water_folding(
        &mut self,
        device: &wgpu::Device,
        lost: &DeviceLost,
        workers: &mut Vec<JoinHandle<()>>,
        words: &Words,
        water: Option<&WaterWords>,
        settled: bool,
    ) -> Option<Arc<WaterSet>> {
        let clock = SystemTime::now();
        let water = water.map(|water| WaterSwitches::of(water, self.above));
        self.above = water.is_some_and(|water| water.above);
        let now = water
            .filter(|_| self.water_mode.folds(clock))
            .and_then(|water| Some(self.switches(words, clock)?.with_water(water)));
        let sources = self.water_sources.as_ref()?;
        if !settled || now.is_some_and(|s| !SESSION.lock().allows(s)) {
            return self.water.frame_idle(now);
        }
        let read = &self.read;
        self.water.frame(now, |switches| {
            let job = Job {
                what: "water",
                sources,
                broken: Break::from_env().water().then_some(0),
                takes: |_, _| true,
            };
            let (done, worker) = start(device, lost, job, read.clone(), switches, WaterSet::new)?;
            workers.retain(|w| !w.is_finished());
            workers.push(worker);
            Some(done)
        })
    }

    /// The switches of the frame of `words`, drawn at `clock`; none: it is
    /// not folded.
    fn switches(&self, words: &Words, clock: SystemTime) -> Option<Switches> {
        let even = even_five(clock);
        let folds = self.mode.folds(clock) && self.prune.folds(even);
        let pruned = self.read.is_some() && self.prune.sets(even);
        Switches::of(words, self.more.groups(clock))
            .filter(|_| folds)
            .map(|s| s.pruned(pruned))
    }
}

/// What a worker compiles sets of.
struct Job<'a> {
    /// The scene, marked avatars or the water, for the log.
    what: &'static str,
    sources: &'a Arc<[Source]>,
    /// The source made to be refused ([`Break`]).
    broken: Option<usize>,
    /// Which of the sources the set is made of, for its `Blend`.
    takes: fn(usize, Blend) -> bool,
}

/// Starts the compiling of the set of `switches` on a thread of its own,
/// which hands the pipelines to [`pipeline_batch`]'s workers.
/// `set` makes the set of them.
fn start<P: Send + 'static>(
    device: &wgpu::Device,
    lost: &DeviceLost,
    job: Job<'_>,
    read: Option<Arc<naga::Module>>,
    switches: Switches,
    set: impl FnOnce(Vec<wgpu::RenderPipeline>) -> Option<P> + Send + 'static,
) -> Option<(Receiver<Option<P>>, JoinHandle<()>)> {
    let (device, lost) = (device.clone(), lost.clone());
    let (what, sources, broken, takes) = (job.what, job.sources.clone(), job.broken, job.takes);
    // this renderer's cache, as `start_pipeline_build` takes it
    let cache = crate::pipeline_cache::capture(&device);
    start_worker(
        &SESSION,
        switches,
        move || lost.get(),
        move || {
            let _cache = crate::pipeline_cache::enter(&cache);
            compile(&device, what, &sources, read.as_deref(), switches, (broken, takes)).and_then(set)
        },
    )
}

/// Runs `make`, which makes the set of `switches`, on a thread of its own,
/// and tells `session` what came of it. `lost`: whether the device is.
fn start_worker<P: Send + 'static>(
    session: &'static Mutex<Session>,
    switches: Switches,
    lost: impl Fn() -> bool + Send + 'static,
    make: impl FnOnce() -> Option<P> + Send + 'static,
) -> Option<(Receiver<Option<P>>, JoinHandle<()>)> {
    let (tx, done) = std::sync::mpsc::sync_channel(1);
    session.lock().begin(switches);
    let underway = Underway {
        session,
        switches,
        lost,
        running: false,
        made: None,
        done: tx,
    };
    std::thread::Builder::new()
        .name("aurora-pipeline-fold".into())
        .spawn(move || underway.run(make))
        .inspect_err(|e| log::warn!("pipeline fold: cannot start the worker, the generic pipelines draw: {e}"))
        .ok()
        .map(|worker| (done, worker))
}

/// A set being made. Dropped with its worker, however that ends, it tells
/// the session and the folding what came of it: a worker that panicked
/// (naga can, #5810) and said nothing would hold every later set back.
struct Underway<P, L: Fn() -> bool> {
    session: &'static Mutex<Session>,
    switches: Switches,
    lost: L,
    /// The worker started.
    running: bool,
    made: Option<P>,
    done: SyncSender<Option<P>>,
}

impl<P, L: Fn() -> bool> Underway<P, L> {
    fn run(mut self, make: impl FnOnce() -> Option<P>) {
        self.running = true;
        self.made = make();
    }
}

impl<P, L: Fn() -> bool> Drop for Underway<P, L> {
    fn drop(&mut self) {
        // (a lost device refuses them all, and the one after it may not)
        let refused = self.running && self.made.is_none() && !(self.lost)();
        if self.session.lock().end(self.switches, refused) {
            if self.switches.material != BlendClass::Full {
                refuse_material_for_session(self.switches.material, "a set was refused");
            } else if self.switches.water.is_some() {
                refuse_water_for_session("a set was refused");
            } else {
                refuse_scene_for_session("a second set was refused");
            }
        }
        // (the pipelines made again meanwhile: dropped)
        let _ = self.done.send(self.made.take());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::sync_channel;

    fn words() -> Words {
        Words {
            blend: Blend::Exact,
            avatars: AvatarMarks::BOTH,
            no_rain_veil: false,
            light_mode_w: 0x0903,
            projectors: [0; 2],
            listed_projectors: false,
            sky_ll: [1.0, 0.8, 1.0, 0.0],
            contact: [1.0, 0.0, 1.0, 0.0],
            misc: [2.0, 1.0, 0.0, 0.0],
            soft: [1.0, 0.25, 0.4, 0.0],
            photo: [0.0; 4],
            water_air: [1.0, 0.0, 0.0, 0.0],
            light_mode: [0, 0x8100_8402],
            params_z: 1.0,
            features: [1, 2],
            fog_mode: 3.0,
            sky_obj_light_w: 1.0,
            tex_lod_x: -0.5,
            mirror_normal: [0.0, 0.0, 1.0],
            probes_enabled: 1,
            studio_active: false,
        }
    }

    /// The switches of `words` with every group asked for.
    fn of(words: &Words) -> Option<Switches> {
        Switches::of(words, more::ALL)
    }

    #[test]
    fn split_color_only_keeps_the_fragment_interface_and_removes_unused_paths() {
        use crate::shader_prune::{prune, prune_given, staged};
        let check = |m: &naga::Module| {
            naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::all())
                .validate(m)
                .expect("valid scene module")
        };
        let build = |src: &str| {
            let mut module = naga::front::wgsl::parse_str(src).unwrap_or_else(|e| panic!("{}", e.emit_to_string(src)));
            check(&module);
            prune(&mut module);
            let generic = check(&module);
            let constants = switches(0x0903).constants();
            let sizes = |module: &naga::Module, info: &naga::valid::ModuleInfo| {
                [1., 2.].map(|part| {
                    let mut values = constants.clone();
                    values.extend([
                        ("WATER_CLIP", 1.),
                        ("BLEND_EARLY_DISCARD", 1.),
                        ("BLEND_SPLIT", part),
                        ("BLEND_WRITES_DEPTH", if part == 1.0 { 1.0 } else { 0.0 }),
                    ]);
                    staged(module, info, naga::ShaderStage::Fragment, "fs_blend", &values).1
                })
            };
            let full = sizes(&module, &generic);
            prune_given(&mut module, &constants);
            (full, sizes(&module, &check(&module)))
        };
        for (f, paths) in [
            (wgpu::Features::SHADER_EARLY_DEPTH_TEST, super::super::ShaderPaths::ALL),
            (wgpu::Features::empty(), super::super::ShaderPaths::NONE),
        ] {
            let scene = super::super::scene_shader_source(f, paths);
            assert!(color_only_source(scene.replace("fn shade_material(", "fn other(")).is_none());
            assert!(color_only_source(scene.replace("rec.tex.z", "other.tex.z")).is_none());
            let plain = color_only_source(scene.clone()).expect("split fragment inputs");
            let (generic, folded) = build(&plain);
            let (_, normal) = build(&scene);
            for i in 0..2 {
                assert!(generic[i] > 0 && folded[i] > 0 && folded[i] < normal[i]);
            }
        }
    }

    #[test]
    fn mapped_blends_keep_their_lighting_and_drop_only_the_unused_effects() {
        use super::super::{ShaderPaths, scene_shader_source};
        use crate::shader_prune::{functions_of, prune, prune_given};
        use crate::types::flags::{LEGACY_MAT, PBR};
        let source = scene_shader_source(crate::blend_exact::EARLY_TEST, ShaderPaths::ALL);
        let mut scene = naga::front::wgsl::parse_str(&source).unwrap_or_else(|e| panic!("{}", e.emit_to_string(&source)));
        prune(&mut scene);
        // Both classes share the original vertex shader and all three map coordinates.
        let vertex = functions_of(&scene, naga::ShaderStage::Vertex, "vs_main", &[]);
        for name in ["vertex_tangent", "tangent_space_transform", "pbr_uv", "ll_uv"] {
            assert!(vertex.iter().any(|f| f == name), "vertex lost {name}");
        }
        assert!(!vertex.iter().any(|f| f == "blend_class"));
        for (classic, dry, points) in [
            (true, true, false),
            (false, true, false),
            (true, false, false),
            (true, true, true),
            (false, true, true),
        ] {
            let mut frame = words();
            frame.avatars = if dry { AvatarMarks::DRY } else { AvatarMarks::BOTH };
            frame.sky_ll[0] = if classic { 1.0 } else { 0.0 };
            for class in [0, PBR, LEGACY_MAT] {
                if points && class == 0 {
                    // The full scene always uses the projector-capable set.
                    continue;
                }
                let mut switches = of(&frame).unwrap();
                if points {
                    switches.blend_lights = BlendLights::Points;
                }
                switches.no_rain_veil = dry && class != 0 && classic;
                let mut constants = switches.constants();
                constants.push(("BLEND_CLASS", f64::from(class)));
                let mut module = scene.clone();
                prune_given(&mut module, &constants);
                constants.push(("WATER_CLIP", 1.0));
                // Only dry faces with a specialised shader can take all
                // three material passes. Keep the general Exact reference.
                for split in [None, Some(0.0), Some(1.0), Some(2.0)] {
                    if split.is_some() && (!dry || class == 0) {
                        continue;
                    }
                    let (entry, values) = match split {
                        Some(part) => {
                            let mut values = constants.clone();
                            values.extend([
                                ("BLEND_EARLY_DISCARD", 1.0),
                                ("BLEND_SPLIT", part),
                                ("BLEND_WRITES_DEPTH", if part == 1.0 { 1.0 } else { 0.0 }),
                            ]);
                            ("fs_blend", values)
                        }
                        None => ("fs_blend_once", constants.clone()),
                    };
                    let left = functions_of(&module, naga::ShaderStage::Fragment, entry, &values);
                    let check = |name: &str, expected: bool| {
                        let kept = left.iter().any(|f| f == name);
                        assert_eq!(kept, expected, "{class} {split:?} classic={classic} dry={dry} {name}");
                    };
                    let generic = !dry || class == 0;
                    check("rain_far_open", !switches.no_rain_veil);
                    check("projector_at", !points);
                    for name in ["perturb_normal", "shared_light"] {
                        check(name, true);
                    }
                    for name in ["portal_clip", "portal_surface", "rez_alpha", "rez_apply"] {
                        check(name, generic);
                    }
                    check("blend_glow", split.is_none());
                    check("rez_glow", split.is_none() && generic);
                    check("blend_sample", split.is_none() && (generic || class == LEGACY_MAT));
                    check("avatar_wet_on", !dry);
                    check("avatar_snow_on", !dry);
                    for name in ["legacy_may_glare", "legacy_glare_alpha", "legacy_light", "legacy_finite3"] {
                        check(name, generic || class == LEGACY_MAT);
                    }
                    check("ll_classic_pbr", classic && (generic || class == PBR));
                    check("shade_pbr", !classic);
                }
            }
        }
    }

    #[test]
    fn diffuse_blends_keep_their_lighting_without_material_maps_or_legacy_glare() {
        use super::super::{ShaderPaths, scene_shader_source};
        use crate::shader_prune::{kept_of, prune, prune_given, staged};
        let read = |s: &str| {
            let mut m = naga::front::wgsl::parse_str(s).unwrap_or_else(|e| panic!("{}", e.emit_to_string(s)));
            naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::all())
                .validate(&m)
                .expect("valid scene module");
            prune(&mut m);
            m
        };
        for (features, paths, classic, larger) in [
            (crate::blend_exact::EARLY_TEST, ShaderPaths::ALL, false, false),
            (crate::blend_exact::EARLY_TEST, ShaderPaths::ALL, false, true),
            (wgpu::Features::empty(), ShaderPaths::NONE, true, false),
        ] {
            let scene = scene_shader_source(features, paths);
            let switch = "const BLEND_DIFFUSE: bool = false;";
            assert!(diffuse_source(scene.replace(switch, "")).is_none());
            assert!(diffuse_source(format!("{scene}\n{switch}")).is_none());
            assert!(diffuse_source(scene.lines().collect::<Vec<_>>().join("\r\n")).is_some());
            let diffuse = diffuse_source(scene.clone()).expect("diffuse fragment inputs");
            let mut words = words();
            words.avatars = AvatarMarks::DRY;
            words.sky_ll[0] = if classic { 1.0 } else { 0.0 };
            if larger {
                words.light_mode_w |= 0x20000; // TRACED_LARGER
            }
            let vertex = read(&diffuse);
            let functions = kept_of(&vertex, naga::ShaderStage::Vertex, "vs_main", &[]).0;
            for removed in ["avatar_water", "avatar_snow", "vertex_tangent", "tangent_space_transform"] {
                assert!(!functions.iter().any(|f| f == removed), "diffuse vertex still calls {removed}");
            }
            for kept in ["eye_model", "eye_clip", "vertex_normal", "diffuse_uv"] {
                assert!(functions.iter().any(|f| f == kept), "diffuse vertex lost {kept}");
            }
            let size = |src: &str, lights: Option<BlendLights>| {
                let mut switches = of(&words).unwrap();
                switches.blend_lights = lights.unwrap_or(BlendLights::All);
                switches.no_rain_veil = lights.is_some() && !larger;
                let constants = switches.constants();
                let mut m = read(src);
                prune_given(&mut m, &constants);
                let info = naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::all())
                    .validate(&m)
                    .unwrap();
                [("fs_blend", 1.), ("fs_blend", 2.), ("fs_blend_once", 0.)].map(|(entry, split)| {
                    let mut values = constants.clone();
                    values.push(("WATER_CLIP", 1.));
                    if split != 0. {
                        values.extend([
                            ("BLEND_EARLY_DISCARD", 1.),
                            ("BLEND_SPLIT", split),
                            ("BLEND_WRITES_DEPTH", if split == 1.0 { 1.0 } else { 0.0 }),
                        ]);
                    }
                    let stage = naga::ShaderStage::Fragment;
                    if let Some(lights) = lights {
                        let (functions, globals) = kept_of(&m, stage, entry, &values);
                        assert!(functions.iter().any(|f| f == "shared_light"), "{entry} lost point lights");
                        assert_eq!(functions.iter().any(|f| f == "rain_far_open"), !switches.no_rain_veil);
                        assert_eq!(functions.iter().any(|f| f == "projector_at"), lights == BlendLights::All);
                        for removed in [
                            "eval_material_base",
                            "perturb_normal",
                            "legacy_light",
                            "legacy_local",
                            "legacy_local_spec",
                            "legacy_may_glare",
                            "avatar_wet_local_light",
                        ] {
                            assert!(!functions.iter().any(|f| f == removed), "{entry} still calls {removed}");
                        }
                        let light = if classic { "ll_local_diffuse" } else { "shade_pbr" };
                        assert!(functions.iter().any(|f| f == light), "{entry} lost {light}");
                        assert!(functions.iter().any(|f| f == "diffuse_material"));
                        assert!(!globals.iter().any(|g| g == "probe_tex"));
                        if !classic {
                            assert!(globals.iter().any(|g| g == "probe_irr_tex"));
                            assert_eq!(functions.iter().any(|f| f == "irradiance_lit"), larger);
                        }
                    }
                    staged(&m, &info, stage, entry, &values).1
                })
            };
            let full = size(&scene, None);
            let reduced = size(&diffuse, Some(BlendLights::All));
            let point_only = size(&diffuse, Some(BlendLights::Points));
            for ((f, r), p) in full.into_iter().zip(reduced).zip(point_only) {
                assert!(p > 0 && p < r && r < f, "points {p} vs diffuse {r} vs full {f} SPIR-V words");
            }
        }
    }

    #[test]
    fn diffuse_split_translates_to_metal() {
        let mut switches = of(&Words {
            avatars: AvatarMarks::DRY,
            ..words()
        })
        .unwrap();
        switches.blend_lights = BlendLights::Points;
        crate::metal_shader_tests::check_split_pair(diffuse_source, &switches.constants());
    }

    #[test]
    fn mapped_solid_and_fringe_variants_translate_to_metal() {
        let scene = of(&Words {
            blend: Blend::Split,
            light_mode_w: 2,
            ..words()
        })
        .unwrap();
        for (class, flag) in [(BlendClass::Pbr, flags::PBR), (BlendClass::Legacy, flags::LEGACY_MAT)] {
            let mut mapped = scene.for_material(class, true, Break::None).unwrap();
            mapped.blend_lights = BlendLights::Points;
            mapped.no_rain_veil = true;
            let mut constants = mapped.constants();
            constants.push(("BLEND_CLASS", f64::from(flag)));
            crate::metal_shader_tests::check_split_pair(Some, &constants);
        }
    }

    #[test]
    fn split_color_only_translates_to_metal() {
        crate::metal_shader_tests::check_split_pair(color_only_source, &switches(0x0903).constants());
    }

    #[test]
    fn diffuse_selection_uses_only_the_weather_that_reaches_that_pass() {
        let wet = of(&Words {
            blend: Blend::Exact,
            avatars: AvatarMarks::BOTH,
            ..words()
        })
        .unwrap();
        let dry = Switches {
            avatars: AvatarMarks::DRY,
            ..wet
        };
        let exact = dry.for_material(BlendClass::Diffuse, true, Break::None).unwrap();
        assert_ne!(exact, dry);
        assert_eq!(exact.constants(), dry.constants());
        assert_eq!(wet.for_material(BlendClass::Diffuse, true, Break::None), Some(exact));
        assert_eq!(dry.for_material(BlendClass::Diffuse, false, Break::None), None);
        let split = Switches {
            blend: Blend::Split,
            ..wet
        };
        assert_eq!(
            split.for_material(BlendClass::Diffuse, true, Break::None).unwrap().constants(),
            split.constants()
        );
        for broken in [Break::Refused, Break::Accepted, Break::Water, Break::All] {
            assert_eq!(dry.for_material(BlendClass::Diffuse, true, broken), None);
            assert_eq!(split.for_material(BlendClass::Diffuse, true, broken), None);
        }
        for blend in [Blend::Sorted, Blend::Stochastic(4)] {
            assert_eq!(Switches { blend, ..dry }.for_material(BlendClass::Diffuse, true, Break::None), None);
        }
    }

    #[test]
    fn a_projector_in_either_mask_or_beyond_restores_the_general_diffuse_shader() {
        let w = words();
        let scene = of(&w).unwrap();
        let general = scene.for_material(BlendClass::Diffuse, true, Break::None).unwrap();
        let mut fold = Fold::<u32>::default();
        let points = fold.material_target(general, &w);
        assert_ne!(points, general);
        assert_ne!(points.constants(), general.constants());
        assert!(points.constants().contains(&("FOLD_BLEND_POINTS", 1.0)));
        fold.made.push((points, Arc::new(1)));
        // The only projector can be the 65th light or later.
        for (projectors, listed_projectors) in [([1, 0], false), ([0, 1 << 31], false), ([0, 0], true)] {
            let projected = Words {
                projectors,
                listed_projectors,
                ..w
            };
            let frame = of(&projected).unwrap();
            assert_eq!(frame, scene);
            let target = fold.material_target(frame.for_material(BlendClass::Diffuse, true, Break::None).unwrap(), &projected);
            assert_eq!(target, general);
            assert!(fold.frame_when(Some(target), false, |_| panic!("busy")).is_none());
        }
        // Keep counting towards the general set when the mask flickers.
        assert_eq!(fold.material_target(general, &w), general);
        fold.made.push((general, Arc::new(2)));
        assert_eq!(fold.material_target(general, &w), points);
        let wet = Switches {
            blend: Blend::Split,
            ..scene
        }
        .for_material(BlendClass::Diffuse, true, Break::None)
        .unwrap();
        assert_eq!(fold.material_target(wet, &w), wet);
        for class in [BlendClass::Pbr, BlendClass::Legacy] {
            let key = scene.for_material(class, true, Break::None).unwrap();
            assert_eq!(key.avatars, AvatarMarks::DRY);
            assert_eq!(fold.material_target(key, &w).blend_lights, BlendLights::Points);
            assert_eq!(fold.material_target(key, &Words { projectors: [0, 1], ..w }), key);
            assert_eq!(scene.for_material(class, false, Break::None), None);
            let mapped = wet.for_material(class, true, Break::None).unwrap();
            assert_eq!(mapped.avatars, AvatarMarks::DRY);
            assert_eq!(mapped.blend, Blend::Split);
            assert_eq!(wet.for_material(class, false, Break::None), None);
            assert_eq!(
                Switches {
                    blend: Blend::Sorted,
                    ..wet
                }
                .for_material(class, true, Break::None),
                None
            );
        }
    }

    #[test]
    fn only_a_material_with_no_distant_rain_can_skip_the_veil() {
        for blend in [Blend::Exact, Blend::Split] {
            let rain = Words { blend, ..words() };
            let clear = Words {
                no_rain_veil: true,
                ..rain
            };
            let scene = of(&rain).unwrap();
            assert_eq!(of(&clear), Some(scene));
            for class in [BlendClass::Diffuse, BlendClass::Pbr, BlendClass::Legacy] {
                let mut fold = Fold::<u32>::default();
                let material = scene.for_material(class, true, Break::None).unwrap();
                let wet = fold.material_target(material, &rain);
                let bare = fold.material_target(material, &clear);
                assert_eq!(bare.avatars, wet.avatars);
                assert_ne!(wet, bare);
                assert!(bare.constants().contains(&("BLEND_NO_RAIN_VEIL", 1.0)));
                assert!(!wet.no_rain_veil);
                // A late worker result cannot remove the veil after rain starts.
                fold.pending = Some((bare, made(1).unwrap()));
                assert!(fold.frame_idle(Some(wet)).is_none());
                assert!(fold.material_fallback(wet).is_none());
                fold.made.clear();
                fold.made.push((wet, Arc::new(2)));
                assert_eq!(fold.material_fallback(bare).as_deref(), Some(&2));
                // Rain support alone cannot replace a missing projector.
                let projected = fold.material_target(
                    material,
                    &Words {
                        projectors: [1, 0],
                        ..clear
                    },
                );
                if wet.blend_lights == BlendLights::Points {
                    assert!(fold.material_fallback(projected).is_none());
                }
            }
        }
    }

    #[test]
    fn blend_sets_only_compile_their_own_colour_passes() {
        let selected = |mode: Blend| (Slot::BlendOnce as usize..SLOTS).filter(|&i| mode.includes(i)).collect::<Vec<_>>();
        assert_eq!(selected(Blend::Exact), [Slot::BlendOnce as usize, Slot::BlendOnce2s as usize]);
        assert_eq!(selected(Blend::Split), selected(Blend::Sorted));
        assert_eq!(Slot::Solid as usize + 1, Slot::Solid2s as usize);
        assert_eq!(Slot::Fringe as usize + 1, Slot::Fringe2s as usize);
        assert_eq!(selected(Blend::Stochastic(4)), [Slot::Colour as usize, Slot::Colour2s as usize]);
        assert_eq!(
            selected(Blend::Sorted),
            [
                Slot::Colour as usize,
                Slot::Colour2s as usize,
                Slot::Solid as usize,
                Slot::Solid2s as usize,
                Slot::Fringe as usize,
                Slot::Fringe2s as usize,
            ]
        );
        let mut sets = Fold::default();
        let mut switches = Vec::new();
        for blend in [
            Blend::Exact,
            Blend::Sorted,
            Blend::Split,
            Blend::Stochastic(4),
            Blend::Stochastic(8),
        ] {
            let key = of(&Words { blend, ..words() }).unwrap();
            assert!(!switches.contains(&key));
            assert_eq!(
                key.with_water(WaterSwitches::default()),
                of(&words()).unwrap().with_water(WaterSwitches::default())
            );
            assert!(sets.frame_idle(Some(key)).is_none());
            sets.made.push((key, Arc::new(blend)));
            assert_eq!(*sets.frame_idle(Some(key)).unwrap(), blend);
            switches.push(key);
        }
    }

    fn switches(light_mode_w: u32) -> Switches {
        of(&Words { light_mode_w, ..words() }).expect("plain words fold")
    }

    /// A set arriving at once, as a worker that has finished.
    fn made(value: u32) -> Option<Receiver<Option<u32>>> {
        let (tx, rx) = sync_channel(1);
        tx.send(Some(value)).expect("room for one");
        Some(rx)
    }

    #[test]
    fn the_mode_reads_off_and_the_alternation() {
        assert_eq!(Mode::parse(None), Mode::On);
        assert_eq!(Mode::parse(Some("1")), Mode::On);
        assert_eq!(Mode::parse(Some(" off ")), Mode::Off);
        assert_eq!(Mode::parse(Some("alt")), Mode::Alternate);
        let at = |s: u64| std::time::UNIX_EPOCH + std::time::Duration::from_secs(s);
        assert!(Mode::On.folds(at(10)) && !Mode::Off.folds(at(15)));
        // generic on the seconds `AURORA_LIGHT_SKIP=alt` is off
        assert!((10..15).all(|s| !Mode::Alternate.folds(at(s))));
        assert!((15..20).all(|s| Mode::Alternate.folds(at(s))));
        assert!(!Mode::Alternate.folds(at(20)));
        // a longer half, asked for: the same halves, wider
        assert_eq!(stretch(None), 5);
        assert_eq!(stretch(Some(" 30 ")), 30);
        assert_eq!(
            (
                stretch(Some("0")),
                stretch(Some("3601")),
                stretch(Some("2.5")),
                stretch(Some("alt"))
            ),
            (5, 5, 5, 5)
        );
        assert!((0..30).all(|s| even_stretch(at(600 + s), 30)));
        assert!((30..60).all(|s| !even_stretch(at(600 + s), 30)));
        assert!(even_stretch(at(660), 30));
    }

    #[test]
    fn the_switches_keep_each_folded_value_as_the_uniform_has_it() {
        let w = words();
        let constants = of(&w).expect("plain words fold").constants();
        let value = |name: &str| {
            let found: Vec<f64> = constants.iter().filter(|(n, _)| *n == name).map(|(_, v)| *v).collect();
            assert_eq!(found.len(), 1, "{name}");
            found[0]
        };
        assert_eq!(value("FOLD_FRAME"), 1.0);
        assert_eq!(value("FOLD_LIGHT_MODE_W"), f64::from(0x0903_u32));
        assert_eq!(value("FOLD_SKY_LL_X"), 1.0);
        assert_eq!(value("FOLD_SKY_LL_Z"), 1.0);
        assert_eq!(value("FOLD_CONTACT_Z"), 1.0);
        assert_eq!(value("FOLD_MISC_X"), 2.0);
        assert_eq!(value("FOLD_MISC_Y"), 1.0);
        assert_eq!(value("FOLD_SOFT_X"), 1.0);
        assert_eq!(value("FOLD_WATER_AIR_X"), 1.0);
        assert_eq!(value("FOLD_AVATAR_NO_WATER"), 0.0);
        assert_eq!(value("FOLD_AVATAR_NO_SNOW"), 0.0);
        assert_eq!(value("FOLD_BLEND_POINTS"), 0.0);
        assert_eq!(value("FOLD_BLEND_SHADE"), 1.0);
        assert_eq!(constants.len(), 7 + FLOATS.len() + EXTRA.len() + WATER.len());
        // the other switches: words whole, floats by their value
        assert_eq!(value("FOLD_MORE"), f64::from(more::ALL));
        assert_eq!(value("FOLD_LIGHT_MODE_Y"), 0.0);
        assert_eq!(value("FOLD_LIGHT_MODE_Z"), f64::from(0x8100_8402_u32));
        assert_eq!(value("FOLD_PARAMS_Z"), 1.0);
        assert_eq!(value("FOLD_FEATURES_X"), 1.0);
        assert_eq!(value("FOLD_FEATURES_Y"), 2.0);
        assert_eq!(value("FOLD_FOG_MODE"), 3.0);
        assert_eq!(value("FOLD_SKY_OBJ_LIGHT_W"), 1.0);
        assert_eq!(value("FOLD_TEX_LOD_X"), -0.5);
        assert_eq!(value("FOLD_MIRROR_UNSET"), 0.0);
        assert_eq!(value("FOLD_PROBES_ENABLED"), 1.0);
        // a word's highest bit goes through the constant's f64 whole
        let high = of(&Words {
            light_mode_w: u32::MAX,
            ..w
        })
        .expect("folds")
        .constants();
        assert_eq!(high[1], ("FOLD_LIGHT_MODE_W", 4_294_967_295.0));
    }

    /// Dry weather, the eye two metres over the water.
    fn water_words() -> WaterWords {
        WaterWords {
            level: 20.0,
            eye: 22.0,
            rain: 0.0,
            rain_look_w: 0.0,
        }
    }

    #[test]
    fn the_water_is_folded_dry_only_where_no_rain_falls_on_it() {
        let dry = |w: WaterWords| WaterSwitches::of(&w, true).dry;
        assert!(dry(water_words()));
        assert!(!dry(WaterWords {
            rain: 0.01,
            ..water_words()
        }));
        // what falls is snow: it wets nothing (env.wgsl `rain_liquid`)
        let snow = WaterWords {
            rain: 1.0,
            rain_look_w: 0.5,
            ..water_words()
        };
        assert!(dry(snow));
        assert!(!dry(WaterWords { rain_look_w: 0.25, ..snow }));
        // what is no number is left to the uniforms
        assert!(!dry(WaterWords {
            rain: f32::NAN,
            ..water_words()
        }));
        assert!(!dry(WaterWords {
            rain_look_w: f32::NAN,
            ..snow
        }));
    }

    #[test]
    fn the_water_is_folded_seen_from_above_only_past_what_a_wake_raises() {
        let above = |eye: f32| WaterSwitches::of(&WaterWords { eye, ..water_words() }, true).above;
        assert!(above(22.0) && above(4000.0));
        // under the water
        assert!(!above(19.0) && !above(-5.0));
        // within the wakes' reach of it, either side: the shader reads them
        // (common.wgsl `camera_underwater`, 0.16 m)
        assert!(!above(20.0) && !above(20.1) && !above(20.16) && !above(19.9));
        assert!(!above(f32::NAN) && !above(f32::INFINITY));
        let level = |level: f32| WaterSwitches::of(&WaterWords { level, ..water_words() }, true).above;
        assert!(!level(f32::NAN) && !level(f32::NEG_INFINITY));
    }

    /// An eye that goes up and down across the line a few centimetres at a
    /// time changes sets once, not at each frame.
    #[test]
    fn an_eye_bobbing_at_the_water_s_line_keeps_its_set() {
        let mut above = true;
        let mut changes = 0;
        for frame in 0..600 {
            let eye = 20.2 + 0.05 * (frame as f32 * 0.5).sin();
            let now = WaterSwitches::of(&WaterWords { eye, ..water_words() }, above).above;
            changes += u32::from(now != above);
            above = now;
            // over the line it must be, never under it
            assert!(!above || eye - 20.0 > WATER_ABOVE);
        }
        assert_eq!(changes, 1);
        assert!(!above);
        assert!(WaterSwitches::of(&water_words(), above).above, "well over it again");
    }

    /// The frame the eye goes under, or the rain starts, is already drawn
    /// by the generic pipeline, and back by the set kept.
    #[test]
    fn a_frame_that_needs_the_code_left_out_never_draws_without_it() {
        let set = |w: WaterWords| of(&words()).expect("folds").with_water(WaterSwitches::of(&w, true));
        let dry = water_words();
        let mut fold = Fold::<u32>::default();
        for _ in 0..HOLD_FRAMES {
            fold.frame(Some(set(dry)), |_| made(1));
        }
        assert_eq!(fold.frame(Some(set(dry)), |_| panic!("made")).as_deref(), Some(&1));
        for wet in [
            WaterWords { eye: 20.1, ..dry },
            WaterWords { eye: 18.0, ..dry },
            WaterWords { rain: 0.01, ..dry },
        ] {
            assert!(fold.frame(Some(set(wet)), |_| panic!("not held")).is_none(), "{wet:?}");
            assert_eq!(fold.frame(Some(set(dry)), |_| panic!("kept")).as_deref(), Some(&1));
        }
        assert_eq!(fold.sets(), 1);
    }

    /// Never side by side, whichever they are: the refusal of one names it.
    #[test]
    fn sets_compile_one_at_a_time() {
        let scene = switches(1);
        let water = scene.with_water(WaterSwitches::default());
        // (the scene's and the water's are never one, whatever its switches)
        assert_ne!(scene, water);
        for (first, then) in [(scene, water), (water, scene)] {
            let mut session = Session::new();
            assert!(session.allows(first));
            session.begin(first);
            assert!(!session.allows(then));
            session.end(first, true);
            assert!(session.allows(then), "once it is through");
            assert!(!session.allows(first), "refused");
        }
    }

    /// Two of the scene's end the scene's folding alone: a water set that
    /// works still draws, and others are made.
    #[test]
    fn the_scene_s_refusals_leave_the_water_its_folding() {
        let mut session = Session::new();
        for (set, last) in [(switches(1), false), (switches(2), true)] {
            session.begin(set);
            assert_eq!(session.end(set, true), last);
        }
        assert!(!session.allows(switches(3)));
        for scene in [1, 3] {
            let water = switches(scene).with_water(WaterSwitches::default());
            assert!(session.allows(water));
            session.begin(water);
            assert!(!session.end(water, false), "the water's goes on");
        }
    }

    /// One of the water's ends the water's alone: the scene keeps its
    /// second try.
    #[test]
    fn the_water_s_refusal_leaves_the_scene_its_second_try() {
        let mut session = Session::new();
        let water = switches(1).with_water(WaterSwitches::default());
        session.begin(water);
        assert!(session.end(water, true), "the water's only one");
        assert!(!session.allows(switches(2).with_water(WaterSwitches::default())));
        for (set, last) in [(switches(1), false), (switches(2), true)] {
            assert!(session.allows(set));
            session.begin(set);
            assert_eq!(session.end(set, true), last);
        }
        assert!(!session.allows(switches(3)));
    }

    #[test]
    fn the_water_s_switches_are_the_water_s_alone() {
        let scene = of(&words()).expect("folds");
        let water = scene.with_water(WaterSwitches::of(&water_words(), true));
        assert_ne!(scene, water);
        for (switches, value) in [(scene, 0.0), (water, 1.0)] {
            let constants = switches.constants();
            for name in ["FOLD_WATER_ABOVE", "FOLD_WATER_DRY"] {
                assert!(constants.contains(&(name, value)), "{name}");
            }
        }
        // the rest is the frame's, as the scene's sets have it
        let rest = |s: Switches| -> Vec<_> {
            s.constants()
                .into_iter()
                .filter(|(name, _)| !name.starts_with("FOLD_WATER_ABOVE") && !name.starts_with("FOLD_WATER_DRY"))
                .collect()
        };
        assert_eq!(rest(scene), rest(water));
    }

    #[test]
    fn the_faces_with_weather_are_drawn_apart_unless_told_not_to() {
        let at = |s| std::time::UNIX_EPOCH + std::time::Duration::from_secs(s);
        let clocks = [at(0), at(5)];
        for (value, wanted) in [
            (None, [Apart::Yes; 2]),
            (Some("something"), [Apart::Yes; 2]),
            (Some("off"), [Apart::No; 2]),
            (Some(" all "), [Apart::All; 2]),
            (Some("alt"), [Apart::No, Apart::Yes]),
        ] {
            assert_eq!(clocks.map(|now| Apart::parse(value, now)), wanted, "{value:?}");
        }
    }

    /// Their set: the main bins' pipelines, then the blended faces' of the
    /// frame's method, in the order `WeatherSet::new` takes them.
    #[test]
    fn the_weather_set_takes_the_faces_pipelines_alone() {
        let taken = |blend| (0..SLOTS).filter(|&i| WeatherSet::takes(i, blend)).collect::<Vec<_>>();
        let slots = |blended: &[Slot]| {
            let solid = [Slot::Opaque, Slot::Opaque2s, Slot::Mask, Slot::Mask2s];
            solid.iter().chain(blended).map(|s| *s as usize).collect::<Vec<_>>()
        };
        assert_eq!(taken(Blend::Exact), slots(&[Slot::BlendOnce, Slot::BlendOnce2s]));
        assert_eq!(taken(Blend::Stochastic(4)), slots(&[Slot::Colour, Slot::Colour2s]));
        let sorted = [
            Slot::Colour,
            Slot::Colour2s,
            Slot::Solid,
            Slot::Solid2s,
            Slot::Fringe,
            Slot::Fringe2s,
        ];
        assert_eq!(taken(Blend::Sorted), slots(&sorted));
        assert_eq!(taken(Blend::Split), slots(&sorted));
    }

    #[test]
    fn a_dry_set_never_draws_the_first_wet_frame() {
        let dry = of(&Words {
            avatars: AvatarMarks::DRY,
            ..words()
        })
        .unwrap();
        let wet = of(&words()).unwrap();
        let water = WaterSwitches::default();
        assert_eq!(dry.with_water(water), wet.with_water(water));
        let mut fold = Fold::<u32>::default();
        for _ in 0..HOLD_FRAMES {
            fold.frame(Some(dry), |_| made(1));
        }
        assert!(fold.frame(Some(wet), |_| panic!("still settling")).is_none());
        assert_eq!(fold.frame_idle(Some(dry)).as_deref(), Some(&1));
        assert!(fold.frame_idle(Some(wet)).is_none());
    }

    #[test]
    fn the_sky_slot_keeps_its_texture_without_walking_local_probes() {
        use crate::shader_prune::{functions_of, prune, prune_given};
        let source = super::super::scene_shader_source(crate::blend_exact::EARLY_TEST, super::super::ShaderPaths::ALL);
        let mut generic = naga::front::wgsl::parse_str(&source).unwrap_or_else(|e| panic!("{}", e.emit_to_string(&source)));
        prune(&mut generic);
        for probes_enabled in [1, 2] {
            let frame = Words {
                light_mode_w: 2, // tiled probe walk
                sky_ll: [0.0, 0.8, 1.0, 0.0],
                probes_enabled,
                ..words()
            };
            let constants = of(&frame).expect("folds").constants();
            let mut module = generic.clone();
            prune_given(&mut module, &constants);
            let left = functions_of(&module, naga::ShaderStage::Fragment, "fs_blend_once", &constants);
            assert!(left.iter().any(|f| f == "probe_tap"));
            for lookup in ["probe_word", "probe_box_exit", "probe_sphere_exit"] {
                assert_eq!(left.iter().any(|f| f == lookup), probes_enabled == 1, "{lookup}");
            }
        }
    }

    #[test]
    fn a_set_holds_the_avatar_effects_its_scene_is_marked_with_alone() {
        use crate::shader_prune::{functions_of, prune, prune_given};
        let source = super::super::scene_shader_source(crate::blend_exact::EARLY_TEST, super::super::ShaderPaths::ALL);
        let mut generic = naga::front::wgsl::parse_str(&source).unwrap_or_else(|e| panic!("{}", e.emit_to_string(&source)));
        prune(&mut generic);
        for (water, snow) in [(false, false), (true, false), (false, true), (true, true)] {
            let avatars = AvatarMarks { water, snow };
            let constants = of(&Words { avatars, ..words() }).unwrap().constants();
            let mut module = generic.clone();
            prune_given(&mut module, &constants);
            for entry in ["fs_opaque", "fs_mask_g", "fs_blend_once", "fs_blend"] {
                let left = functions_of(&module, naga::ShaderStage::Fragment, entry, &constants);
                for (effect, on) in [("avatar_snow_on", snow), ("avatar_wet_on", water)] {
                    assert_eq!(left.iter().any(|f| f == effect), on, "{entry} {effect} {avatars:?}");
                }
                assert!(left.iter().any(|f| f == "eval_material_base"));
            }
        }
    }

    /// The water's own fragment module, for a dry day seen from above: no
    /// code of the rain's rings nor of the view from under the water is left
    /// in it, and a set with neither switch keeps both.
    #[test]
    fn the_water_s_set_leaves_out_the_rain_and_the_view_from_below() {
        use crate::shader_prune::{functions_of, prune, prune_given};
        let source = super::super::scene_shader_source(wgpu::Features::empty(), super::super::ShaderPaths::ALL);
        let mut generic = naga::front::wgsl::parse_str(&source).unwrap_or_else(|e| panic!("{}", e.emit_to_string(&source)));
        prune(&mut generic);
        let left = |water: WaterSwitches| {
            let constants = of(&words()).expect("folds").with_water(water).constants();
            let mut module = generic.clone();
            prune_given(&mut module, &constants);
            functions_of(&module, naga::ShaderStage::Fragment, "fs_water", &constants)
        };
        const RAIN: &str = "rain_water_churn";
        const BELOW: &str = "water_underside";
        let both = left(WaterSwitches { above: true, dry: true });
        assert!(!both.iter().any(|f| f == RAIN || f == BELOW), "{both:?}");
        let neither = left(WaterSwitches::default());
        assert!(
            neither.iter().any(|f| f == RAIN) && neither.iter().any(|f| f == BELOW),
            "{neither:?}"
        );
    }

    #[test]
    fn what_slides_is_not_a_switch() {
        let w = words();
        let base = of(&w);
        // the sky's distance multiplier, the shadows' intensity and softness
        let mut slid = w;
        slid.sky_ll[1] = 3.7;
        slid.soft[1] = 0.9;
        slid.soft[2] = 0.05;
        assert_eq!(of(&slid), base);
        // each folded element is one
        for (name, _) in FLOATS {
            let mut other = w;
            let element = match name {
                "FOLD_SKY_LL_X" => &mut other.sky_ll[0],
                "FOLD_SKY_LL_Z" => &mut other.sky_ll[2],
                "FOLD_SKY_LL_W" => &mut other.sky_ll[3],
                "FOLD_CONTACT_X" => &mut other.contact[0],
                "FOLD_CONTACT_Y" => &mut other.contact[1],
                "FOLD_CONTACT_Z" => &mut other.contact[2],
                "FOLD_MISC_X" => &mut other.misc[0],
                "FOLD_MISC_Y" => &mut other.misc[1],
                "FOLD_MISC_Z" => &mut other.misc[2],
                "FOLD_MISC_W" => &mut other.misc[3],
                "FOLD_SOFT_X" => &mut other.soft[0],
                "FOLD_SOFT_W" => &mut other.soft[3],
                "FOLD_WATER_AIR_X" => &mut other.water_air[0],
                "FOLD_WATER_AIR_Y" => &mut other.water_air[1],
                _ => panic!("{name} has no element here"),
            };
            *element += 1.0;
            assert_ne!(of(&other), base, "{name}");
        }
        assert_ne!(of(&Words { light_mode_w: 0x0803, ..w }), base);
        // -0 is the switch 0
        let mut negative = w;
        negative.misc[2] = -0.0;
        assert_eq!(of(&negative), base);
    }

    #[test]
    fn a_photo_tile_or_a_value_that_is_no_number_is_not_folded() {
        let w = words();
        assert!(of(&w).is_some());
        assert!(
            of(&Words {
                photo: [0.25, 0.0, 0.5, 0.5],
                ..w
            })
            .is_none()
        );
        for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            assert!(
                of(&Words {
                    photo: [bad, 0.0, 0.0, 0.0],
                    ..w
                })
                .is_none()
            );
            for (name, _) in FLOATS {
                let mut other = w;
                match name {
                    n if n.starts_with("FOLD_SKY_LL") => other.sky_ll = [bad; 4],
                    n if n.starts_with("FOLD_CONTACT") => other.contact = [bad; 4],
                    n if n.starts_with("FOLD_MISC") => other.misc = [bad; 4],
                    n if n.starts_with("FOLD_SOFT") => other.soft = [bad; 4],
                    _ => other.water_air = [bad; 4],
                }
                assert!(of(&other).is_none(), "{name} {bad}");
            }
        }
        // what stays a uniform may be anything: the generic shader reads it too
        let mut slid = w;
        slid.sky_ll[1] = f32::NAN;
        slid.soft[2] = f32::INFINITY;
        assert_eq!(of(&slid), of(&w));
    }

    #[test]
    fn the_other_switches_are_asked_for_by_groups() {
        assert_eq!(More::parse(None).groups, more::ALL);
        assert_eq!(More::parse(Some(" off ")).groups, 0);
        assert_eq!(More::parse(Some("41")).groups, more::MODES | more::PROBES);
        assert_eq!(More::parse(Some("0x1ff")).groups, more::ALL);
        assert_eq!(More::parse(Some("ff")).groups, more::ALL);
        assert_eq!(More::parse(Some("what")).groups, more::ALL);
        let at = |s: u64| std::time::UNIX_EPOCH + std::time::Duration::from_secs(s);
        assert!(!More::parse(Some("3")).alternate && More::parse(Some("3")).groups(at(10)) == 3);
        // the alternation: the first folding alone on the seconds
        // `AURORA_PIPELINE_FOLD=alt` draws generic
        for (text, groups) in [("alt", more::ALL), ("alt:22", 0x22), ("alt:off", 0)] {
            let asked = More::parse(Some(text));
            assert!(asked.alternate, "{text}");
            assert!((10..15).all(|s| asked.groups(at(s)) == 0), "{text}");
            assert!((15..20).all(|s| asked.groups(at(s)) == groups), "{text}");
        }
        // every group has constants, and no constant is of a group unknown
        let named = EXTRA.iter().fold(0, |all, (_, group, _)| all | group);
        assert_eq!(named, more::ALL);
    }

    #[test]
    fn a_group_that_is_not_folded_is_no_switch() {
        let w = words();
        let mut changes: [(u32, Words); 11] = [(0, w); 11];
        changes[0] = (
            more::MODES,
            Words {
                light_mode: [1, 0x8100_8402],
                ..w
            },
        );
        changes[1] = (
            more::MODES,
            Words {
                light_mode: [0, 0x8300_8402],
                ..w
            },
        );
        changes[2] = (
            more::MIRROR,
            Words {
                mirror_normal: [0.0; 3],
                ..w
            },
        );
        changes[3] = (more::SHADOWS, Words { params_z: 0.0, ..w });
        changes[4] = (more::FEATURES, Words { features: [0, 2], ..w });
        changes[5] = (more::FEATURES, Words { features: [1, 0], ..w });
        changes[6] = (more::FOG, Words { fog_mode: 0.0, ..w });
        changes[7] = (more::VALUES, Words { sky_obj_light_w: 0.0, ..w });
        changes[8] = (more::VALUES, Words { tex_lod_x: 0.0, ..w });
        changes[9] = (more::PROBES, Words { probes_enabled: 0, ..w });
        changes[10] = (more::PROBES, Words { probes_enabled: 2, ..w });
        for (n, (group, other)) in changes.iter().enumerate() {
            // folded: another set
            assert_ne!(Switches::of(other, more::ALL), Switches::of(&w, more::ALL), "change {n}");
            assert_ne!(Switches::of(other, *group), Switches::of(&w, *group), "change {n}");
            // read from the uniforms: the same set, which names no value of it
            let without = more::ALL & !group;
            assert_eq!(Switches::of(other, without), Switches::of(&w, without), "change {n}");
            assert_eq!(Switches::of(other, 0), Switches::of(&w, 0), "change {n}");
        }
        // no group: the first folding's constants, the others at their zero
        let first = Switches::of(&w, 0).expect("folds").constants();
        for (name, _, _) in EXTRA {
            assert!(first.contains(&(name, 0.0)), "{name}");
        }
        assert!(first.contains(&("FOLD_MORE", 0.0)));
        // and the groups asked for differ from none
        assert_ne!(Switches::of(&w, more::ALL), Switches::of(&w, 0));
    }

    #[test]
    fn a_value_that_cannot_be_folded_leaves_its_group_to_the_uniforms() {
        let w = words();
        let groups = |words: &Words| Switches::of(words, more::ALL).expect("still folded").more;
        assert_eq!(groups(&w), more::ALL);
        for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            assert_eq!(groups(&Words { params_z: bad, ..w }), more::ALL & !more::SHADOWS);
            assert_eq!(groups(&Words { fog_mode: bad, ..w }), more::ALL & !more::FOG);
            assert_eq!(groups(&Words { sky_obj_light_w: bad, ..w }), more::ALL & !more::VALUES);
            assert_eq!(groups(&Words { tex_lod_x: bad, ..w }), more::ALL & !more::VALUES);
            let mirror = Words {
                mirror_normal: [bad, 0.0, 0.0],
                ..w
            };
            assert_eq!(groups(&mirror), more::ALL & !more::MIRROR);
            // and its constants stay at their zero, whatever the value was
            let left = Switches::of(&Words { params_z: bad, ..w }, more::ALL);
            assert_eq!(left, Switches::of(&Words { params_z: 7.0, ..w }, more::ALL & !more::SHADOWS));
        }
        // a mirror: no normal at all, or a unit one; nothing in between
        let mirror = |n: [f32; 3]| {
            let s = Switches::of(&Words { mirror_normal: n, ..w }, more::MIRROR).expect("folds");
            (s.more == more::MIRROR).then(|| s.constants().iter().find(|(name, _)| *name == "FOLD_MIRROR_UNSET").map(|(_, v)| *v))
        };
        assert_eq!(mirror([0.0; 3]), Some(Some(1.0)));
        assert_eq!(mirror([-0.0, 0.0, -0.0]), Some(Some(1.0)));
        assert_eq!(mirror([0.0, 0.0, 1.0]), Some(Some(0.0)));
        assert_eq!(mirror([0.6, -0.8, 0.0]), Some(Some(0.0)));
        for between in [[0.0, 0.0, 0.3], [0.5, 0.5, 0.0], [0.0, 0.7, 0.0], [0.0, 0.94, 0.0]] {
            assert_eq!(mirror(between), None, "{between:?}");
        }
        // -0 is the switch 0
        assert_eq!(of(&Words { fog_mode: -0.0, ..w }), of(&Words { fog_mode: 0.0, ..w }));
    }

    #[test]
    fn a_set_is_compiled_once_its_switches_have_held() {
        let mut fold = Fold::<u32>::default();
        let a = switches(1);
        for frame in 1..HOLD_FRAMES {
            let drawn = fold.frame(Some(a), |_| panic!("compiled at frame {frame}"));
            assert!(drawn.is_none());
        }
        // the frame that starts it still draws generic, the next has the set
        let mut started = 0;
        assert!(
            fold.frame(Some(a), |s| {
                started += 1;
                assert_eq!(s, a);
                made(7)
            })
            .is_none()
        );
        assert_eq!(started, 1);
        assert_eq!(fold.frame(Some(a), |_| panic!("made already")).as_deref(), Some(&7));
        assert_eq!(fold.sets(), 1);
    }

    /// A set's own fragment module (`shader_prune::folded_module`) on the
    /// scene's shader: the generic module less the code the set's switches
    /// turn off, each fragment entry point still translated with the set's
    /// constants.
    #[test]
    fn a_sets_own_fragment_module_is_the_generic_one_less_its_dead_code() {
        use crate::shader_prune::{prune, prune_given, staged};
        let check = |module: &naga::Module| {
            naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::all())
                .validate(module)
                .unwrap_or_else(|e| panic!("the module is not valid: {e:?}"))
        };
        for (name, paths) in [
            ("all paths", super::super::ShaderPaths::ALL),
            ("no path", super::super::ShaderPaths::NONE),
        ] {
            let source = super::super::scene_shader_source(wgpu::Features::empty(), paths);
            assert!(foldable(&source));
            let mut generic = naga::front::wgsl::parse_str(&source).unwrap_or_else(|e| panic!("{}", e.emit_to_string(&source)));
            check(&generic);
            prune(&mut generic);
            let generic_info = check(&generic);
            let constants = switches(0x0903).constants();
            let mut folded = generic.clone();
            let started = std::time::Instant::now();
            let stats = prune_given(&mut folded, &constants);
            let took = started.elapsed();
            assert!(stats.branches > 0, "{name}: {stats:?}");
            let info = check(&folded);
            assert_eq!(folded.overrides.len(), generic.overrides.len());
            let (mut was_total, mut now_total, mut entries) = (0, 0, 0);
            for entry in generic.entry_points.iter().filter(|e| e.stage == naga::ShaderStage::Fragment) {
                let was = staged(&generic, &generic_info, entry.stage, &entry.name, &constants);
                let now = staged(&folded, &info, entry.stage, &entry.name, &constants);
                assert!(now.0 <= was.0, "{}: functions {} -> {}", entry.name, was.0, now.0);
                assert!(now.1 <= was.1, "{}: words {} -> {}", entry.name, was.1, now.1);
                was_total += was.1;
                now_total += now.1;
                entries += 1;
            }
            eprintln!("scene, {name}: {stats:?} in {took:?}; {entries} fragment entry points, words {was_total} -> {now_total}");
            assert!(now_total < was_total, "{name}: {was_total} -> {now_total} words");
        }
    }

    #[test]
    fn switches_that_only_pass_compile_nothing() {
        let mut fold = Fold::<u32>::default();
        let (a, b) = (switches(1), switches(2));
        for _ in 0..4 * HOLD_FRAMES {
            for s in [a, b] {
                for _ in 0..HOLD_FRAMES - 1 {
                    assert!(fold.frame(Some(s), |_| panic!("never held")).is_none());
                }
            }
        }
        // a frame that is not folded breaks the run too
        for _ in 0..HOLD_FRAMES - 1 {
            assert!(fold.frame(Some(a), |_| panic!("not yet")).is_none());
        }
        assert!(fold.frame(None, |_| panic!("nothing to fold")).is_none());
        for _ in 0..HOLD_FRAMES - 1 {
            assert!(fold.frame(Some(a), |_| panic!("started over")).is_none());
        }
    }

    #[test]
    fn a_frame_draws_only_the_set_of_its_own_switches() {
        let mut fold = Fold::<u32>::default();
        let (a, b) = (switches(1), switches(2));
        for _ in 0..HOLD_FRAMES {
            fold.frame(Some(a), |_| made(1));
        }
        assert_eq!(fold.frame(Some(a), |_| None).as_deref(), Some(&1));
        // other switches: generic at once, and until their own set is made
        for _ in 0..HOLD_FRAMES - 1 {
            assert!(fold.frame(Some(b), |_| panic!("not held yet")).is_none());
        }
        assert!(fold.frame(Some(b), |_| made(2)).is_none());
        assert_eq!(fold.frame(Some(b), |_| None).as_deref(), Some(&2));
        // back: the set kept is drawn at the first frame, nothing compiled
        assert_eq!(fold.frame(Some(a), |_| panic!("kept")).as_deref(), Some(&1));
        assert_eq!(fold.frame(Some(b), |_| panic!("kept")).as_deref(), Some(&2));
        assert!(fold.frame(None, |_| panic!("not folded")).is_none());
    }

    #[test]
    fn waiting_for_diffuse_preserves_only_consecutive_scene_frames() {
        let mut fold = Fold::<u32>::default();
        let (a, b) = (switches(1), switches(2));
        for _ in 1..HOLD_FRAMES {
            assert!(fold.frame(Some(a), |_| panic!("not held yet")).is_none());
        }
        assert!(fold.frame_when(Some(a), false, |_| panic!("busy")).is_none());
        assert!(fold.frame(Some(a), |_| made(3)).is_none());
        assert_eq!(fold.frame_when(Some(a), false, |_| panic!("cached")).as_deref(), Some(&3));
        assert!(fold.frame_when(Some(b), false, |_| panic!("changed")).is_none());
        assert!(fold.frame(Some(b), |_| panic!("not held yet")).is_none());
    }

    #[test]
    fn nothing_is_compiled_while_the_pipelines_are_made_again() {
        let mut fold = Fold::<u32>::default();
        let a = switches(1);
        // held as long as it likes: no set is started
        for _ in 0..3 * HOLD_FRAMES {
            assert!(fold.frame_idle(Some(a)).is_none());
        }
        // and the frames that follow hold again from the first
        for _ in 0..HOLD_FRAMES - 1 {
            assert!(fold.frame(Some(a), |_| panic!("not held yet")).is_none());
        }
        assert!(fold.frame(Some(a), |_| made(3)).is_none());
        // a set made is still drawn meanwhile, for its own switches only
        assert_eq!(fold.frame_idle(Some(a)).as_deref(), Some(&3));
        assert!(fold.frame_idle(Some(switches(2))).is_none());
        assert!(fold.frame_idle(None).is_none());
    }

    #[test]
    fn a_set_still_compiling_leaves_the_generic_pipelines() {
        let mut fold = Fold::<u32>::default();
        let (a, b) = (switches(1), switches(2));
        let (tx, rx) = sync_channel(1);
        let mut rx = Some(rx);
        for _ in 0..HOLD_FRAMES {
            assert!(fold.frame(Some(a), |_| rx.take()).is_none());
        }
        // not made yet: generic, and no second worker for it
        for _ in 0..3 * HOLD_FRAMES {
            assert!(fold.frame(Some(a), |_| panic!("one at a time")).is_none());
        }
        // nor for other switches meanwhile
        for _ in 0..3 * HOLD_FRAMES {
            assert!(fold.frame(Some(b), |_| panic!("one at a time")).is_none());
        }
        // it arrives while the frame has other switches: kept for its own
        tx.send(Some(5)).expect("room for one");
        assert!(fold.frame(Some(b), |_| made(6)).is_none());
        assert_eq!(fold.frame(Some(a), |_| None).as_deref(), Some(&5));
        assert_eq!(fold.frame(Some(b), |_| None).as_deref(), Some(&6));
    }

    #[test]
    fn the_oldest_set_leaves_when_there_are_too_many() {
        let mut fold = Fold::<u32>::default();
        let all: Vec<Switches> = (0..MAX_SETS as u32 + 1).map(switches).collect();
        for (n, s) in all.iter().enumerate() {
            for _ in 0..=HOLD_FRAMES {
                fold.frame(Some(*s), |_| made(n as u32));
            }
            assert_eq!(fold.frame(Some(*s), |_| None).as_deref(), Some(&(n as u32)));
            // the first stays the most recently drawn
            assert_eq!(fold.frame(Some(all[0]), |_| None).as_deref(), Some(&0));
        }
        assert_eq!(fold.sets(), MAX_SETS);
        // the second made is the one that left
        assert!(fold.frame(Some(all[1]), |_| panic!("not held")).is_none());
        for s in all.iter().skip(2) {
            assert!(fold.frame(Some(*s), |_| None).is_some());
        }
    }

    /// A set the device refused, arriving at once.
    fn refused() -> Option<Receiver<Option<u32>>> {
        let (tx, rx) = sync_channel(1);
        tx.send(None).expect("room for one");
        Some(rx)
    }

    #[test]
    fn a_refused_set_leaves_the_folding_to_the_others() {
        let mut fold = Fold::<u32>::default();
        let (a, b) = (switches(1), switches(2));
        for _ in 0..HOLD_FRAMES {
            assert!(fold.frame(Some(a), |_| refused()).is_none());
        }
        // (the session keeps `a` from here on: `Session::allows`)
        for _ in 0..HOLD_FRAMES {
            assert!(fold.frame(Some(b), |_| made(2)).is_none());
        }
        assert!(!fold.refused);
        assert_eq!(fold.frame(Some(b), |_| panic!("made already")).as_deref(), Some(&2));
    }

    #[test]
    fn a_worker_that_fails_stops_the_folding() {
        // it could not start
        let mut fold = Fold::<u32>::default();
        let a = switches(1);
        for _ in 0..HOLD_FRAMES {
            assert!(fold.frame(Some(a), |_| None).is_none());
        }
        assert!(fold.frame(Some(a), |_| panic!("could not start once")).is_none());
        assert!(fold.refused);
        // it is gone without an answer
        let mut fold = Fold::<u32>::default();
        for _ in 0..HOLD_FRAMES {
            assert!(fold.frame(Some(a), |_| Some(sync_channel(1).1)).is_none());
        }
        assert!(fold.frame(Some(a), |_| panic!("gone once")).is_none());
        assert!(fold.refused);
        assert_eq!(fold.sets(), 0);
    }

    /// A worker that panics (naga can: #5810) is its set's refusal: the
    /// next set is compiled, and this one is not again.
    #[test]
    fn a_worker_that_panics_is_one_refusal() {
        static SESSION: Mutex<Session> = Mutex::new(Session::new());
        let (a, b) = (switches(1), switches(2));
        let run = |s, lost: bool, make: fn() -> Option<u32>| {
            let (done, worker) = start_worker(&SESSION, s, move || lost, make).expect("starts");
            // (an error for a panic)
            let _ = worker.join();
            done.try_recv()
        };
        assert_eq!(run(a, false, || panic!("this test's")), Ok(None));
        assert!(!SESSION.lock().allows(a), "refused");
        assert!(SESSION.lock().allows(b), "the next");
        // a lost device's is not
        assert_eq!(run(b, true, || panic!("this test's")), Ok(None));
        assert!(SESSION.lock().allows(b));
        assert_eq!(run(b, false, || Some(7)), Ok(Some(7)));
        assert!(SESSION.lock().allows(b));
    }

    #[test]
    fn a_refused_diffuse_set_spares_the_scene_and_water() {
        let scene = Switches {
            avatars: AvatarMarks::DRY,
            ..switches(1)
        };
        let plain = scene.for_material(BlendClass::Diffuse, true, Break::None).unwrap();
        let mut session = Session::new();
        session.begin(plain);
        assert!(!session.allows(scene));
        assert!(session.end(plain, true));
        assert!(!session.allows(switches(2).for_material(BlendClass::Diffuse, true, Break::None).unwrap()));
        assert!(session.allows(scene));
        assert!(session.allows(scene.with_water(WaterSwitches::default())));
        session.begin(scene);
        assert!(!session.end(scene, true), "first scene refusal");
        assert!(session.allows(switches(2)));
    }

    #[test]
    fn a_second_refused_set_ends_the_folding() {
        let (a, b, c) = (switches(1), switches(2), switches(3));
        let mut session = Session::new();
        session.begin(a);
        assert!(!session.end(a, true), "the first");
        assert!(!session.allows(a));
        assert!(session.allows(b), "other switches");
        session.begin(b);
        assert!(session.end(b, true), "the second");
        for s in [a, b, c] {
            assert!(!session.allows(s));
        }
    }

    #[test]
    fn a_set_made_may_be_made_again() {
        let mut session = Session::new();
        for s in [1, 2, 3, 1].map(switches) {
            assert!(session.allows(s));
            session.begin(s);
            assert!(!session.allows(s), "compiling");
            assert!(!session.end(s, false));
        }
    }

    /// A worker outlives the pipelines it compiles for: the next set waits
    /// for it.
    #[test]
    fn a_set_waits_for_the_one_still_compiling() {
        let (a, b, c) = (switches(1), switches(2), switches(3));
        let mut session = Session::new();
        session.begin(a);
        assert!(!session.allows(b), "a may be refused");
        session.end(a, true);
        session.begin(b);
        assert!(!session.allows(c), "b may be the second");
        session.end(b, false);
        assert!(session.allows(c));
        assert!(!session.allows(a), "refused");
    }

    /// The graphics preset changed over and over, each time with other
    /// switches and before the last set's worker is through, on a device
    /// that refuses every set.
    #[test]
    fn pipelines_made_again_and_again_see_two_refusals_at_the_most() {
        let mut session = Session::new();
        let mut compiling = Vec::new();
        let mut refusals = 0;
        for change in 0..100 {
            let now = switches(change % 7);
            if session.allows(now) {
                session.begin(now);
                compiling.push(now);
            }
            // (a worker ends five changes later, its pipelines long gone)
            if change % 5 == 4 {
                for s in compiling.drain(..) {
                    session.end(s, true);
                    refusals += 1;
                }
            }
        }
        assert_eq!(refusals, MAX_REFUSED);
    }

    #[test]
    fn no_set_is_compiled_for_switches_no_scene_is_drawn_with() {
        assert!(settled(false, false, false));
        assert!(!settled(true, false, false), "the pipelines are being made again");
        assert!(!settled(false, true, false), "the 3D drawing is paused");
        assert!(!settled(false, false, true), "the world's sun shadows are to come");
    }

    #[test]
    fn a_refused_folding_drops_its_sets_and_compiles_no_more() {
        let mut fold = Fold::<u32>::default();
        let (a, b) = (switches(1), switches(2));
        for _ in 0..HOLD_FRAMES {
            fold.frame(Some(a), |_| made(7));
        }
        assert_eq!(fold.frame(Some(a), |_| panic!("made already")).as_deref(), Some(&7));
        // (a set still compiling is dropped with the others)
        let (_compiling, done) = sync_channel(1);
        let mut done = Some(done);
        for _ in 0..HOLD_FRAMES {
            fold.frame(Some(b), |_| done.take());
        }
        assert!(done.is_none() && !fold.refused, "b compiling");
        fold.refuse();
        assert_eq!(fold.sets(), 0);
        for s in [a, b, a] {
            for _ in 0..2 * HOLD_FRAMES {
                assert!(fold.frame(Some(s), |_| panic!("refused")).is_none());
            }
        }
        assert!(fold.frame_idle(Some(a)).is_none());
    }

    #[test]
    fn a_frame_rejected_for_a_folded_pipeline_is_told_from_the_others() {
        assert_eq!(folded_label("opaque"), "opaque (folded)");
        let rejected = |label: &str| {
            rejected_pipeline(&format!(
                "Validation Error\n\nCaused by:\n  In a pass parameter\n    RenderPipeline with '{label}' label is invalid\n"
            ))
            .is_some()
        };
        assert!(rejected(&folded_label("opaque")));
        assert!(rejected(&folded_label("blend once 2s")));
        for label in RAIN_LABELS {
            assert!(rejected(label));
        }
        assert!(!rejected("wet ground"));
        assert_eq!(
            rejected_pipeline(&format!("RenderPipeline with '{}' label is invalid", folded_label(DIFFUSE_LABEL))),
            Some(DIFFUSE_LABEL)
        );
        assert_eq!(
            rejected_pipeline("RenderPipeline with 'water (folded)' label is invalid"),
            Some("water")
        );
        // the generic pipeline, another object, another error
        assert!(!rejected("opaque"));
        assert_eq!(rejected_pipeline("Blas with 'rt mesh (folded)' label is invalid"), None);
        assert_eq!(
            rejected_pipeline("Error in Device::create_render_pipeline, label = 'opaque (folded)'"),
            None
        );
    }

    #[test]
    fn the_break_reads_its_modes() {
        assert_eq!(Break::parse(None), Break::None);
        assert_eq!(Break::parse(Some(" refused ")), Break::Refused);
        assert_eq!(Break::parse(Some("accepted")), Break::Accepted);
        assert_eq!(Break::parse(Some("water")), Break::Water);
        assert_eq!(Break::parse(Some("1")), Break::None);
    }

    /// wgpu's own words for a frame drawn with an invalid folded pipeline
    /// are those [`rejected_pipeline`] reads (on a GPU: skipped
    /// without one).
    #[test]
    fn wgpu_names_an_invalid_folded_pipeline_as_the_net_reads_it() {
        let _gpu = crate::test_gpu::lock();
        let instance = wgpu::Instance::default();
        let Ok(adapter) = pollster::block_on(instance.request_adapter(&Default::default())) else {
            return;
        };
        let Ok((device, _queue)) = pollster::block_on(adapter.request_device(&Default::default())) else {
            return;
        };
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("net check"),
            source: wgpu::ShaderSource::Wgsl(
                "@vertex fn vs() -> @builtin(position) vec4<f32> { return vec4<f32>(0.0); }
                 @fragment fn fs() -> @location(0) vec4<f32> { return vec4<f32>(1.0); }"
                    .into(),
            ),
        });
        let format = wgpu::TextureFormat::Rgba8Unorm;
        let label = folded_label("opaque");
        let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
        // (refused: an entry point the module lacks, as the break makes it)
        use crate::pipeline_cache::CachedPipelines as _;
        let pipeline = device.create_render_pipeline_cached(&wgpu::RenderPipelineDescriptor {
            label: Some(&label),
            layout: None,
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("vs"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some("fs_absent_for_a_test"),
                compilation_options: Default::default(),
                targets: &[Some(format.into())],
            }),
            multiview_mask: None,
            cache: None,
        });
        assert!(pollster::block_on(scope.pop()).is_some(), "the pipeline is refused");
        let target = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("net check"),
            size: wgpu::Extent3d {
                width: 4,
                height: 4,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
        });
        let view = target.create_view(&Default::default());
        let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
        let mut encoder = device.create_command_encoder(&Default::default());
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: Default::default(),
                })],
                ..Default::default()
            });
            pass.set_pipeline(&pipeline);
            pass.draw(0..3, 0..1);
        }
        drop(encoder.finish());
        let error = pollster::block_on(scope.pop()).expect("the frame is rejected");
        let text = crate::main_thread::error_text(&error);
        assert_eq!(rejected_pipeline(&text), Some("opaque"), "{text}");
        assert_eq!(rejected_pipeline(&text.replace(LABEL_MARK, "")), None, "{text}");
    }

    /// A shader's code, without its comments.
    fn code(src: &str) -> String {
        src.lines()
            .map(|l| l.split("//").next().unwrap_or(""))
            .collect::<Vec<_>>()
            .join("\n")
    }

    #[test]
    fn the_scene_shaders_read_the_folded_words_through_their_accessors() {
        let common = code(crate::common_wgsl());
        // the accessors' own reads: each word's whole value and what slides
        let (start, end) = (
            common.find("fn frame_light_mode_w()").expect("the accessors"),
            common.find("fn curvature_drop(").expect("what follows them"),
        );
        assert!(start < end);
        let outside = format!("{}{}", &common[..start], &common[end..]);
        let shaders = [
            ("common.wgsl", outside),
            ("object.wgsl", code(crate::object_wgsl())),
            ("env.wgsl", code(crate::env_wgsl())),
        ];
        for (file, src) in &shaders {
            for word in ["sky_ll", "contact", "misc", "soft", "photo", "water_air"] {
                let read = format!("frame.{word}");
                for (at, _) in src.match_indices(&read) {
                    // (a longer field, `frame.water_air_vp`, is another)
                    let next = src[at + read.len()..].chars().next();
                    assert!(
                        next.is_some_and(|c| c.is_alphanumeric() || c == '_'),
                        "{file} reads {read} itself: a folded pipeline would not, use frame_{word}()"
                    );
                }
            }
            assert!(
                !src.contains("frame.light_mode.w"),
                "{file} reads frame.light_mode.w itself: use frame_light_mode_w()"
            );
            // the other switches (`more`)
            for (read, accessor) in [
                ("frame.light_mode.y", "frame_light_mode_y()"),
                ("frame.light_mode.z", "frame_light_mode_z()"),
                ("frame.params.z", "frame_params_z()"),
                ("frame.features.x", "frame_features_x()"),
                ("frame.features.y", "frame_features_y()"),
                ("frame.fog_look[2].w", "frame_fog_mode()"),
                ("frame.sky_obj_light.w", "frame_sky_obj_light_w()"),
                ("frame.tex_lod.x", "frame_tex_lod_x()"),
                ("frame.mirror_plane.xyz, frame.mirror_plane.xyz", "frame_mirror_unset()"),
                ("probe_set.enabled", "probe_set_enabled()"),
            ] {
                assert!(
                    !src.contains(read),
                    "{file} reads {read} itself: a folded pipeline would not, use {accessor}"
                );
            }
        }
        // and the accessors are in use
        assert!(shaders[1].1.contains("frame_light_mode_w()") && shaders[2].1.contains("frame_misc()"));
        assert!(shaders[1].1.contains("frame_light_mode_z()") && shaders[0].1.contains("probe_set_enabled()"));
        assert!(shaders[0].1.contains("frame_mirror_unset()"));
        // what stays a uniform on purpose is read where the comments say
        assert!(shaders[0].1.contains("(frame_light_mode_z_uniform() & LOCAL_TRACED)"));
        assert_eq!(shaders[0].1.matches("frame_light_mode_z_uniform()").count(), 1);
        assert!(shaders[0].1.contains("if (frame.light_mode.x != 0u)") && shaders[0].1.contains("(water_fx.counts.z & bit)"));
    }

    #[test]
    fn studio_frames_do_not_fold_and_solid_folding_prunes_studio_and_rt_csm() {
        assert_eq!(
            of(&Words {
                studio_active: true,
                ..words()
            }),
            None
        );
        let mut solid_consts = switches(0x0903).constants();
        solid_consts.push(("BLEND_CLASS", 0.0));
        for (k, v) in &mut solid_consts {
            if *k == "FOLD_BLEND_SHADE" {
                *v = 0.0;
            }
        }
        let rt_paths = super::super::ShaderPaths::SHADOW
            | super::super::ShaderPaths::TRACED
            | super::super::ShaderPaths::SCREEN
            | super::super::ShaderPaths::PROBE;
        let src = super::super::scene_shader_source(wgpu::Features::empty(), rt_paths);
        let mut module = naga::front::wgsl::parse_str(&src).unwrap_or_else(|e| panic!("{}", e.emit_to_string(&src)));
        crate::shader_prune::prune_given(&mut module, &solid_consts);
        let info = naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::all())
            .validate(&module)
            .unwrap();
        let given: naga::back::PipelineConstants = solid_consts.iter().map(|(k, v)| ((*k).to_owned(), *v)).collect();
        let (compacted, _) =
            naga::back::pipeline_constants::process_overrides(&module, &info, Some((naga::ShaderStage::Fragment, "fs_opaque")), &given)
                .expect("process_overrides fs_opaque");
        let names: Vec<&str> = compacted.functions.iter().filter_map(|(_, f)| f.name.as_deref()).collect();
        assert!(
            !names.contains(&"studio_sky_color"),
            "studio_sky_color kept in folded fs_opaque: {names:?}"
        );
        assert!(
            !names.contains(&"read_layer_direct"),
            "read_layer_direct kept in solid fs_opaque: {names:?}"
        );
        assert!(
            !names.contains(&"shadow_factor"),
            "shadow_factor kept in RT solid fs_opaque: {names:?}"
        );
        assert!(
            !names.contains(&"cascade_shadow"),
            "cascade_shadow kept in RT solid fs_opaque: {names:?}"
        );
    }

    #[test]
    fn the_scene_module_declares_every_constant_and_takes_a_set_of_them() {
        use naga::valid::{Capabilities, ValidationFlags, Validator};
        let common = crate::common_wgsl();
        let constants = switches(0x0903).constants();
        for (name, _) in &constants {
            assert_eq!(common.matches(&format!("\nconst {name}: ")).count(), 1, "{name} in common.wgsl");
        }
        // nothing else is named like them
        assert_eq!(common.matches("\nconst FOLD_").count(), constants.len());
        // every other module keeps them off
        assert!(!foldable(common) && common.contains("\nconst FOLD_FRAME: bool = false;"));
        // with every optional path compiled in, and with none (`ShaderPaths`)
        for paths in [super::super::ShaderPaths::NONE, super::super::ShaderPaths::ALL] {
            let src = super::super::scene_shader_source(wgpu::Features::empty(), paths);
            assert!(foldable(&src), "{paths:?}");
            assert!(!src.contains("\nconst FOLD_"));
            let module = naga::front::wgsl::parse_str(&src).unwrap_or_else(|e| panic!("{}", e.emit_to_string(&src)));
            let info = Validator::new(ValidationFlags::all(), Capabilities::all())
                .validate(&module)
                .unwrap_or_else(|e| panic!("{}", e.emit_to_string(&src)));
            let given: naga::back::PipelineConstants = constants.iter().map(|(k, v)| ((*k).to_owned(), *v)).collect();
            // each fragment stage that is folded takes them, as wgpu will
            for entry in [
                "fs_sky",
                "fs_terrain",
                "fs_terrain_pbr",
                "fs_opaque",
                "fs_mask",
                "fs_blend_once",
                "fs_water",
                "fs_water_unclipped",
            ] {
                let stage = Some((naga::ShaderStage::Fragment, entry));
                if let Err(e) = naga::back::pipeline_constants::process_overrides(&module, &info, stage, &given) {
                    panic!("{entry}, {paths:?}: {e}");
                }
            }
        }
    }
}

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
//! and masked faces, and the exact blend order's `blend once`) are compiled
//! again with the frame's switches as constants of their fragment stage
//! (`FOLD_*`, common.wgsl), on worker threads, and drawn in the place of the
//! generic ones while the frame's switches are the ones they were made for.
//!
//! - **The image is the generic pipelines'.** Only switches are folded: each
//!   constant holds the very value the uniform has, read by the same code
//!   ([`Switches`]). The vertex stage takes none of them
//!   (`make_pipeline_folded`), so a folded pipeline's positions and depths
//!   are those of the prepass and of the generic pipeline.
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
//! `AURORA_PIPELINE_FOLD=off` turns it off, `alt` five seconds in ten, to
//! measure it in one session ([`Mode`]).
//!
//! The frame's other switches are folded too, in groups ([`more`]): the
//! other mode words, the shadows on or off, the fog's mode, a mirror or
//! none, the probes. `AURORA_PIPELINE_FOLD_MORE` chooses the groups, or
//! alternates them with the first folding alone ([`More`]). Three switches
//! stay uniforms: folded, each was measured to slow `blend once` down
//! (common.wgsl, above `MORE_MODES`).

use super::PipeDesc;
use super::pipeline_batch::{self, Resolve as _};
use crate::device_lost::DeviceLost;
use parking_lot::Mutex;
use std::cell::RefCell;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, TryRecvError};
use std::thread::JoinHandle;
use std::time::SystemTime;

/// Frames in a row a combination of switches holds before its pipelines are
/// compiled: one that only passes (a transition, the first frames) is not
/// worth nine pipelines.
const HOLD_FRAMES: u32 = 15;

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

/// The words of a frame's uniforms that hold its switches (`FrameUniforms`,
/// `Frame` in common.wgsl).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Words {
    pub light_mode_w: u32,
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
    /// The `enabled` of the probes' set, as `Probes::upload` writes it.
    pub probes_enabled: u32,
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

/// A frame's switches: what a set of folded pipelines is compiled for, and
/// drawn with only on frames that have exactly these.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub(super) struct Switches {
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
}

impl Switches {
    /// The switches of a frame with these words, or none for a frame that
    /// is not folded: a photo's tile (`frame_photo` folds to none), or a
    /// value that is not a number. `groups` are the groups of [`more`] asked
    /// for; one with a value that cannot be folded is left to the uniforms.
    pub(super) fn of(words: &Words, groups: u32) -> Option<Self> {
        if words.photo != [0.0; 4] {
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
            light_mode_w: words.light_mode_w,
            floats,
            more,
            extra,
            pruned: false,
        })
    }

    /// These switches, for a set whose fragment stages have their own
    /// module or the generic one.
    fn pruned(self, pruned: bool) -> Self {
        Self { pruned, ..self }
    }

    /// The pipeline constants of a fragment stage folded for these.
    pub(super) fn constants(&self) -> Vec<(&'static str, f64)> {
        let mut constants = vec![("FOLD_FRAME", 1.0), ("FOLD_LIGHT_MODE_W", f64::from(self.light_mode_w))];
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
    BlendOnce,
    BlendOnce2s,
}

const SLOTS: usize = 9;

/// How a generic pipeline was described, to make it again folded.
struct Source {
    module: wgpu::ShaderModule,
    layout: wgpu::PipelineLayout,
    desc: pipeline_batch::Owned,
}

/// Takes the description of each pipeline to fold as `make_pipelines`
/// writes it.
#[derive(Default)]
pub(super) struct Recorder {
    sources: RefCell<[Option<Source>; SLOTS]>,
}

impl Recorder {
    pub(super) fn note(&self, slot: Slot, module: &wgpu::ShaderModule, layout: &wgpu::PipelineLayout, d: PipeDesc<'_>) {
        self.sources.borrow_mut()[slot as usize] = Some(Source {
            module: module.clone(),
            layout: layout.clone(),
            desc: pipeline_batch::Owned::new(d),
        });
    }

    /// The folding of a `Pipelines` made from a module that is `foldable`
    /// ([`foldable`]).
    /// `read`: the scene's module as `shader_prune` read it, for the sets'
    /// own fragment modules (none: the pruning is off).
    pub(super) fn finish(self, foldable: bool, read: Option<Arc<naga::Module>>) -> Folder {
        let sources: Vec<Source> = self.sources.into_inner().into_iter().flatten().collect();
        let sources = <[Source; SLOTS]>::try_from(sources).ok().filter(|_| foldable);
        if sources.is_none() {
            // (the tests fail on it; at run time the generic pipelines draw)
            log::warn!("pipeline fold: the scene's module or a pipeline to fold is missing, nothing is folded");
        }
        Folder {
            sources: sources.map(Arc::new),
            read,
            fold: Fold::default(),
            mode: Mode::from_env(),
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
    pub blend_once: [wgpu::RenderPipeline; 2],
}

/// What ends the label of a folded pipeline (`Batch::add_folded`): an
/// error wgpu reports for one names it apart from its generic pipeline
/// ([`note_gpu_error`]).
const LABEL_MARK: &str = " (folded)";

/// The label of the folded copy of the pipeline labelled `label`.
pub(super) fn folded_label(label: &str) -> String {
    format!("{label}{LABEL_MARK}")
}

/// The folding is off for the rest of the session, in every renderer of
/// the process: [`MAX_REFUSED`] sets were refused, or a set's worker failed
/// ([`Folder::frame`]), or a frame was rejected for a folded pipeline
/// ([`note_gpu_error`]).
static SESSION_REFUSED: AtomicBool = AtomicBool::new(false);

/// What the workers of every renderer of the process compile and were
/// refused.
static SESSION: Mutex<Session> = Mutex::new(Session::new());

/// Sets refused before the folding is off for the session. Apple's compiler
/// crashes on some sets and takes the others: on an M5 (macOS 27.2), it
/// refuses those without the sun's shadows, and the ones with them draw the
/// world a tenth faster. But each refusal is a crash of that compiler, and
/// a change of graphics preset makes new pipelines and a new folding (26
/// crash reports in one session on an M3, 2026-12-09): a set refused once
/// is not compiled again, and a second one is the last.
const MAX_REFUSED: usize = 2;

/// The sets compiled in this session, by their switches. The pipelines made
/// again (other shader paths, another graphics preset) do not bring back a
/// set that was refused: Apple's compiler refused it there too. And they do
/// not wait for the worker of the ones before them, so it is the worker that
/// says what came of its set.
struct Session {
    refused: Vec<Switches>,
    compiling: Vec<Switches>,
}

impl Session {
    const fn new() -> Self {
        Self {
            refused: Vec::new(),
            compiling: Vec::new(),
        }
    }

    /// Whether the set of `switches` may be compiled: were all those still
    /// compiling refused, this one would be the [`MAX_REFUSED`]th at the
    /// most.
    fn allows(&self, switches: Switches) -> bool {
        self.refused.len() + self.compiling.len() < MAX_REFUSED && !self.refused.contains(&switches) && !self.compiling.contains(&switches)
    }

    fn begin(&mut self, switches: Switches) {
        self.compiling.push(switches);
    }

    /// The set of `switches` is made, or `refused`; whether the folding
    /// ends there.
    fn end(&mut self, switches: Switches, refused: bool) -> bool {
        self.compiling.retain(|s| *s != switches);
        if refused {
            self.refused.push(switches);
        }
        self.refused.len() >= MAX_REFUSED
    }
}

/// Whether a frame may have a set compiled. `remade`: the pipelines are
/// being made again, and the folding with them. `paused` and
/// `shadows_to_come` (`FrameParams`): the frame's sun shadows are off where
/// the scene's are on, a set no scene would be drawn with.
pub(super) fn settled(remade: bool, paused: bool, shadows_to_come: bool) -> bool {
    !remade && !paused && !shadows_to_come
}

fn refuse_for_session(why: &str) {
    if !SESSION_REFUSED.swap(true, Ordering::Relaxed) {
        log::warn!("pipeline fold: off for the rest of the session ({why}), the generic pipelines draw");
    }
}

/// Called with the text of every error that reaches the device's handler
/// (main_thread.rs). The safety net behind [`compile`]'s check: a set the
/// check let through with a pipeline the device holds invalid voids every
/// frame drawn with it ("RenderPipeline with 'opaque' label is invalid"
/// once a frame, the screen black: an M3 before the check caught the
/// internal errors). The frame after it draws with the generic pipelines.
pub(crate) fn note_gpu_error(text: &str) {
    if folded_pipeline_rejected(text) {
        refuse_for_session("a frame was rejected for a folded pipeline");
    }
}

/// Whether wgpu rejected a frame for an invalid folded pipeline.
fn folded_pipeline_rejected(text: &str) -> bool {
    let invalid = format!("{LABEL_MARK}' label is invalid");
    text.lines()
        .any(|l| l.contains("RenderPipeline with '") && l.trim_end().ends_with(&invalid))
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
}

impl Break {
    fn parse(value: Option<&str>) -> Self {
        match value.map(str::trim) {
            Some("refused") => Self::Refused,
            Some("accepted") => Self::Accepted,
            _ => Self::None,
        }
    }

    fn from_env() -> Self {
        static BREAK: std::sync::OnceLock<Break> = std::sync::OnceLock::new();
        *BREAK.get_or_init(|| Self::parse(std::env::var("AURORA_PIPELINE_FOLD_BREAK").ok().as_deref()))
    }
}

/// On a worker: the set of `switches`, or none when the device refused one
/// of its pipelines (a validation, memory or internal error: Metal's
/// compiler failing is an internal one, `gpu_alloc::scoped_error`).
/// `read`: the scene's module, to make the set's fragment module from.
fn compile(device: &wgpu::Device, sources: &[Source; SLOTS], read: Option<&naga::Module>, switches: Switches) -> Option<Set> {
    let constants = switches.constants();
    let broken = Break::from_env();
    let (made, error) = crate::gpu_alloc::scoped_error(device, || {
        // the fragment stages' module, for the set's constants and no
        // others; none: the generic module
        let fragment = read
            .filter(|_| switches.pruned)
            .and_then(|read| crate::shader_prune::folded_module(device, "scene folded", read, &constants));
        let batch = pipeline_batch::Batch::default();
        let slots: [pipeline_batch::Slot; SLOTS] = std::array::from_fn(|i| {
            let s = &sources[i];
            let without;
            let desc = if broken != Break::None && i == Slot::Opaque as usize {
                without = s.desc.without_fragment_entry();
                &without
            } else {
                &s.desc
            };
            batch.add_folded(&s.module, fragment.as_ref(), &s.layout, desc, &constants)
        });
        let mut done = batch.run(device);
        slots.resolve(&mut done)
    });
    if let Some(error) = error {
        if broken != Break::Accepted {
            log::warn!("pipeline fold: a folded pipeline was refused, the generic ones draw: {error}");
            return None;
        }
        log::warn!("pipeline fold: a refused set drawn anyway (AURORA_PIPELINE_FOLD_BREAK=accepted): {error}");
    }
    let [sky, terrain, terrain_pbr, opaque, opaque_2s, mask, mask_2s, once, once_2s] = made;
    Some(Set {
        sky,
        terrain,
        terrain_pbr,
        opaque,
        opaque_2s,
        mask,
        mask_2s,
        blend_once: [once, once_2s],
    })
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
        if self.pending.is_none() && !self.refused && frames >= HOLD_FRAMES {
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
                if self.made.len() > MAX_SETS {
                    self.made.remove(0);
                }
                // (how long it took: pipeline_batch's line before this one)
                log::info!("pipeline fold: a set made for the frame's switches ({} kept)", self.made.len());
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
    /// None: nothing is folded (`Recorder::finish`).
    sources: Option<Arc<[Source; SLOTS]>>,
    /// The scene's module read, for the sets' own fragment modules.
    read: Option<Arc<naga::Module>>,
    fold: Fold<Set>,
    mode: Mode,
    more: More,
    prune: crate::shader_prune::Mode,
}

impl Folder {
    /// The set the frame of `words` draws with (none: the generic
    /// pipelines). A worker it starts joins `workers`, which the renderer
    /// waits for before it closes; none is started unless `settled`
    /// ([`settled`]), nor for a set refused ([`Session`]). None once the
    /// folding is off for the session ([`SESSION_REFUSED`]).
    pub(super) fn frame(
        &mut self,
        device: &wgpu::Device,
        lost: &DeviceLost,
        workers: &mut Vec<JoinHandle<()>>,
        words: &Words,
        settled: bool,
    ) -> Option<Arc<Set>> {
        if SESSION_REFUSED.load(Ordering::Relaxed) {
            self.fold.refuse();
            return None;
        }
        let drawn = self.frame_folding(device, lost, workers, words, settled);
        if self.fold.refused {
            refuse_for_session("a set's worker failed");
            return None;
        }
        drawn
    }

    fn frame_folding(
        &mut self,
        device: &wgpu::Device,
        lost: &DeviceLost,
        workers: &mut Vec<JoinHandle<()>>,
        words: &Words,
        settled: bool,
    ) -> Option<Arc<Set>> {
        let sources = self.sources.as_ref()?;
        let clock = SystemTime::now();
        let even = even_five(clock);
        let folds = self.mode.folds(clock) && self.prune.folds(even);
        let pruned = self.read.is_some() && self.prune.sets(even);
        let now = Switches::of(words, self.more.groups(clock))
            .filter(|_| folds)
            .map(|s| s.pruned(pruned));
        if !settled || now.is_some_and(|s| !SESSION.lock().allows(s)) {
            return self.fold.frame_idle(now);
        }
        let read = &self.read;
        self.fold.frame(now, |switches| {
            let (done, worker) = start(device, lost, sources, read.clone(), switches)?;
            workers.retain(|w| !w.is_finished());
            workers.push(worker);
            Some(done)
        })
    }
}

/// Starts the compiling of the set of `switches` on a thread of its own,
/// which hands the pipelines to [`pipeline_batch`]'s workers.
fn start(
    device: &wgpu::Device,
    lost: &DeviceLost,
    sources: &Arc<[Source; SLOTS]>,
    read: Option<Arc<naga::Module>>,
    switches: Switches,
) -> Option<(Receiver<Option<Set>>, JoinHandle<()>)> {
    let (tx, done) = std::sync::mpsc::sync_channel(1);
    let (device, lost, sources) = (device.clone(), lost.clone(), sources.clone());
    SESSION.lock().begin(switches);
    // this renderer's cache, as `start_pipeline_build` takes it
    let cache = crate::pipeline_cache::capture(&device);
    std::thread::Builder::new()
        .name("aurora-pipeline-fold".into())
        .spawn(move || {
            let _cache = crate::pipeline_cache::enter(&cache);
            let set = compile(&device, &sources, read.as_deref(), switches);
            // (a lost device refuses them all, and the one after it may not)
            let refused = set.is_none() && !lost.get();
            if SESSION.lock().end(switches, refused) {
                refuse_for_session("a second set was refused");
            }
            // (the pipelines made again meanwhile: dropped)
            let _ = tx.send(set);
        })
        .inspect_err(|e| {
            SESSION.lock().end(switches, false);
            log::warn!("pipeline fold: cannot start the worker, the generic pipelines draw: {e}");
        })
        .ok()
        .map(|worker| (done, worker))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::sync_channel;

    fn words() -> Words {
        Words {
            light_mode_w: 0x0903,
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
        }
    }

    /// The switches of `words` with every group asked for.
    fn of(words: &Words) -> Option<Switches> {
        Switches::of(words, more::ALL)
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
        assert_eq!(constants.len(), 3 + FLOATS.len() + EXTRA.len());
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
        let mut changes: [(u32, Words); 10] = [(0, w); 10];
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

    /// A worker outlives the pipelines it compiles for: one that may still
    /// be refused counts as if it were.
    #[test]
    fn the_sets_still_compiling_count_among_those_refused() {
        let (a, b, c) = (switches(1), switches(2), switches(3));
        let mut session = Session::new();
        session.begin(a);
        session.begin(b);
        assert!(!session.allows(c), "both may be refused");
        session.end(a, false);
        assert!(session.allows(c));
        session.end(b, true);
        session.begin(c);
        assert!(!session.allows(a), "c may be the second");
        session.end(c, false);
        assert!(session.allows(a));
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
            folded_pipeline_rejected(&format!(
                "Validation Error\n\nCaused by:\n  In a pass parameter\n    RenderPipeline with '{label}' label is invalid\n"
            ))
        };
        assert!(rejected(&folded_label("opaque")));
        assert!(rejected(&folded_label("blend once 2s")));
        // the generic pipeline, another object, another error
        assert!(!rejected("opaque"));
        assert!(!folded_pipeline_rejected("Blas with 'rt mesh (folded)' label is invalid"));
        assert!(!folded_pipeline_rejected(
            "Error in Device::create_render_pipeline, label = 'opaque (folded)'"
        ));
    }

    #[test]
    fn the_break_reads_its_two_modes() {
        assert_eq!(Break::parse(None), Break::None);
        assert_eq!(Break::parse(Some(" refused ")), Break::Refused);
        assert_eq!(Break::parse(Some("accepted")), Break::Accepted);
        assert_eq!(Break::parse(Some("1")), Break::None);
    }

    /// wgpu's own words for a frame drawn with an invalid folded pipeline
    /// are those [`folded_pipeline_rejected`] reads (on a GPU: skipped
    /// without one).
    #[test]
    fn wgpu_names_an_invalid_folded_pipeline_as_the_net_reads_it() {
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
        assert!(folded_pipeline_rejected(&text), "{text}");
        assert!(!folded_pipeline_rejected(&text.replace(LABEL_MARK, "")), "{text}");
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
        let common = code(include_str!("shaders/common.wgsl"));
        // the accessors' own reads: each word's whole value and what slides
        let (start, end) = (
            common.find("fn frame_light_mode_w()").expect("the accessors"),
            common.find("fn curvature_drop(").expect("what follows them"),
        );
        assert!(start < end);
        let outside = format!("{}{}", &common[..start], &common[end..]);
        let shaders = [
            ("common.wgsl", outside),
            ("object.wgsl", code(include_str!("shaders/object.wgsl"))),
            ("env.wgsl", code(include_str!("shaders/env.wgsl"))),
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
    fn the_scene_module_declares_every_constant_and_takes_a_set_of_them() {
        use naga::valid::{Capabilities, ValidationFlags, Validator};
        let common = include_str!("shaders/common.wgsl");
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
            for entry in ["fs_sky", "fs_terrain", "fs_terrain_pbr", "fs_opaque", "fs_mask", "fs_blend_once"] {
                let stage = Some((naga::ShaderStage::Fragment, entry));
                if let Err(e) = naga::back::pipeline_constants::process_overrides(&module, &info, stage, &given) {
                    panic!("{entry}, {paths:?}: {e}");
                }
            }
        }
    }
}

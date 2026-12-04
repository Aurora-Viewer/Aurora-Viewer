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
//! - **Every other view keeps the generic pipelines**: the reflections, the
//!   probes' captures, the shadows, a photo's tiles.
//!
//! `AURORA_PIPELINE_FOLD=off` turns it off, `alt` five seconds in ten, to
//! measure it in one session ([`Mode`]).

use super::PipeDesc;
use super::pipeline_batch::{self, Resolve as _};
use std::cell::RefCell;
use std::sync::Arc;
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
    /// `alt`: five seconds each, generic while the seconds of the clock,
    /// divided by five, are even, as `AURORA_LIGHT_SKIP=alt`: long enough
    /// for whole `perf summary` lines, one a second, to fall in each.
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
            Self::Alternate => !(now.duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs()) / 5).is_multiple_of(2),
        }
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

/// A frame's switches: what a set of folded pipelines is compiled for, and
/// drawn with only on frames that have exactly these.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub(super) struct Switches {
    light_mode_w: u32,
    /// The bits of [`FLOATS`]' values.
    floats: [u32; FLOATS.len()],
}

impl Switches {
    /// The switches of a frame with these words, or none for a frame that
    /// is not folded: a photo's tile (`frame_photo` folds to none), or a
    /// value that is not a number.
    pub(super) fn of(words: &Words) -> Option<Self> {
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
        Some(Self {
            light_mode_w: words.light_mode_w,
            floats,
        })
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
    pub(super) fn finish(self, foldable: bool) -> Folder {
        let sources: Vec<Source> = self.sources.into_inner().into_iter().flatten().collect();
        let sources = <[Source; SLOTS]>::try_from(sources).ok().filter(|_| foldable);
        if sources.is_none() {
            // (the tests fail on it; at run time the generic pipelines draw)
            log::warn!("pipeline fold: the scene's module or a pipeline to fold is missing, nothing is folded");
        }
        Folder {
            sources: sources.map(Arc::new),
            fold: Fold::default(),
            mode: Mode::from_env(),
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

/// On a worker: the set of `switches`, or none when the device refused one
/// of its pipelines.
fn compile(device: &wgpu::Device, sources: &[Source; SLOTS], switches: Switches) -> Option<Set> {
    let constants = switches.constants();
    let (made, error) = crate::gpu_alloc::scoped_error(device, || {
        let batch = pipeline_batch::Batch::default();
        let slots = sources
            .each_ref()
            .map(|s| batch.add_folded(&s.module, &s.layout, &s.desc, &constants));
        let mut done = batch.run(device);
        slots.resolve(&mut done)
    });
    if let Some(error) = error {
        log::warn!("pipeline fold: a folded pipeline was refused, the generic ones draw: {error}");
        return None;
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
    /// A set was refused, or its worker could not start: nothing more is
    /// compiled for these pipelines.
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
            // (refused, said by the worker; or the worker is gone)
            Ok(None) | Err(TryRecvError::Disconnected) => {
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
    fold: Fold<Set>,
    mode: Mode,
}

impl Folder {
    /// The set the frame of `words` draws with (none: the generic
    /// pipelines). A worker it starts joins `workers`, which the renderer
    /// waits for before it closes; none is started unless `settled`: the
    /// pipelines are being made again, and this folding with them.
    pub(super) fn frame(
        &mut self,
        device: &wgpu::Device,
        workers: &mut Vec<JoinHandle<()>>,
        words: &Words,
        settled: bool,
    ) -> Option<Arc<Set>> {
        let sources = self.sources.as_ref()?;
        let folds = self.mode.folds(SystemTime::now());
        let now = Switches::of(words).filter(|_| folds);
        if !settled {
            return self.fold.frame_idle(now);
        }
        self.fold.frame(now, |switches| {
            let (done, worker) = start(device, sources, switches)?;
            workers.retain(|w| !w.is_finished());
            workers.push(worker);
            Some(done)
        })
    }
}

/// Starts the compiling of the set of `switches` on a thread of its own,
/// which hands the pipelines to [`pipeline_batch`]'s workers.
fn start(device: &wgpu::Device, sources: &Arc<[Source; SLOTS]>, switches: Switches) -> Option<(Receiver<Option<Set>>, JoinHandle<()>)> {
    let (tx, done) = std::sync::mpsc::sync_channel(1);
    let (device, sources) = (device.clone(), sources.clone());
    // this renderer's cache, as `start_pipeline_build` takes it
    let cache = crate::pipeline_cache::capture(&device);
    std::thread::Builder::new()
        .name("aurora-pipeline-fold".into())
        .spawn(move || {
            let _cache = crate::pipeline_cache::enter(&cache);
            // (refused when the pipelines were made again meanwhile: dropped)
            let _ = tx.send(compile(&device, &sources, switches));
        })
        .inspect_err(|e| log::warn!("pipeline fold: cannot start the worker, the generic pipelines draw: {e}"))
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
        }
    }

    fn switches(light_mode_w: u32) -> Switches {
        Switches::of(&Words { light_mode_w, ..words() }).expect("plain words fold")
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
    }

    #[test]
    fn the_switches_keep_each_folded_value_as_the_uniform_has_it() {
        let w = words();
        let constants = Switches::of(&w).expect("plain words fold").constants();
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
        assert_eq!(constants.len(), 2 + FLOATS.len());
        // a word's highest bit goes through the constant's f64 whole
        let high = Switches::of(&Words {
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
        let base = Switches::of(&w);
        // the sky's distance multiplier, the shadows' intensity and softness
        let mut slid = w;
        slid.sky_ll[1] = 3.7;
        slid.soft[1] = 0.9;
        slid.soft[2] = 0.05;
        assert_eq!(Switches::of(&slid), base);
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
            assert_ne!(Switches::of(&other), base, "{name}");
        }
        assert_ne!(Switches::of(&Words { light_mode_w: 0x0803, ..w }), base);
        // -0 is the switch 0
        let mut negative = w;
        negative.misc[2] = -0.0;
        assert_eq!(Switches::of(&negative), base);
    }

    #[test]
    fn a_photo_tile_or_a_value_that_is_no_number_is_not_folded() {
        let w = words();
        assert!(Switches::of(&w).is_some());
        assert!(
            Switches::of(&Words {
                photo: [0.25, 0.0, 0.5, 0.5],
                ..w
            })
            .is_none()
        );
        for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            assert!(
                Switches::of(&Words {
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
                assert!(Switches::of(&other).is_none(), "{name} {bad}");
            }
        }
        // what stays a uniform may be anything: the generic shader reads it too
        let mut slid = w;
        slid.sky_ll[1] = f32::NAN;
        slid.soft[2] = f32::INFINITY;
        assert_eq!(Switches::of(&slid), Switches::of(&w));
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

    #[test]
    fn a_refused_set_stops_the_folding() {
        // the device refused a pipeline
        let mut fold = Fold::<u32>::default();
        let a = switches(1);
        let refused = || {
            let (tx, rx) = sync_channel(1);
            tx.send(None).expect("room for one");
            Some(rx)
        };
        for _ in 0..HOLD_FRAMES {
            assert!(fold.frame(Some(a), |_| refused()).is_none());
        }
        for _ in 0..3 * HOLD_FRAMES {
            assert!(fold.frame(Some(a), |_| panic!("refused once")).is_none());
        }
        // the worker could not start
        let mut fold = Fold::<u32>::default();
        for _ in 0..HOLD_FRAMES {
            assert!(fold.frame(Some(a), |_| None).is_none());
        }
        assert!(fold.frame(Some(a), |_| panic!("could not start once")).is_none());
        // the worker is gone without an answer
        let mut fold = Fold::<u32>::default();
        for _ in 0..HOLD_FRAMES {
            assert!(fold.frame(Some(a), |_| Some(sync_channel(1).1)).is_none());
        }
        assert!(fold.frame(Some(a), |_| panic!("gone once")).is_none());
        assert_eq!(fold.sets(), 0);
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
        }
        // and the accessors are in use
        assert!(shaders[1].1.contains("frame_light_mode_w()") && shaders[2].1.contains("frame_misc()"));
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
        for soft in [false, true] {
            let src = super::super::scene_shader_source(wgpu::Features::empty(), soft);
            assert!(foldable(&src), "soft {soft}");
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
                    panic!("{entry}, soft {soft}: {e}");
                }
            }
        }
    }
}

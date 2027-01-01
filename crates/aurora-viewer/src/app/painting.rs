//! Light painting with the pointer, in the photo mode's viewfinder
//! (`snapshot::painting`, AV-5525): what a press, the wheel and Escape do, and
//! what each frame of the view draws of the strokes (`snapshot::sum_plan`).
//! Nothing of it leaves the viewer. Aurora's own.

use super::exposure::Exposure;
use super::*;
use crate::snapshot::Effect;
use crate::snapshot::light::{PhotoLight, projector_budget};
use crate::snapshot::painting::lamps::{self, Lamp, SHARE};
use crate::snapshot::painting::{Brush, BrushKind, Painting, Stroke};
use crate::snapshot::placed_lights::{FrameLight, Space};
use crate::snapshot::sum_plan::{ViewInput, ViewStep, ViewSum};
use crate::snapshot::true_lens::Step;
use aurora_render::{FrameParams, LensPicture, LensShown, LensStep, PictureSum, StrobeFrame, StrobeStep, SumShown, SumStep, TrailSegment};
use glam::{DVec3, Mat3};
use std::ops::Range;
use std::sync::Arc;

/// The nearest the light comes to the camera (m), and the farthest it goes.
const DEPTH: std::ops::RangeInclusive<f32> = 0.3..=64.0;
/// How far a notch of the wheel moves it (m).
const NOTCH: f32 = 0.1;
/// Sums the renderer could not make in a row before the view does without for
/// [`POOR`].
const MISSES: u8 = 3;
const POOR: Duration = Duration::from_secs(10);

/// What a frame draws of the painting.
#[derive(Debug, Clone, Default)]
pub(super) struct PaintedFrame {
    pub sum: Option<PictureSum>,
    /// The frame's part in a strobe instead (`app::strobe`).
    pub strobe: Option<StrobeFrame>,
    /// The painted lamps, after the studio lights in the frame's list. Never a
    /// reflection probe's.
    pub lights: Vec<FrameLight>,
    pub trails: Arc<[TrailSegment]>,
    /// The frame is compared with others: nothing but the painted lamps may
    /// differ (`LightView::steady`, no capture of a probe).
    pub steady: bool,
    /// Its part in a picture seen through a true lens instead (`app::true_lens`).
    pub lens: Option<Step>,
}

impl PaintedFrame {
    /// The frame `sum` of a picture, lit with the lamps `range` of `lamps`,
    /// their places in `space` and a torch's round beam in the slot `beam`. Each
    /// that is compared with others has `share` of them, dark ones included: the
    /// farthest lamps of the scene make room for them, in all or in none.
    pub fn of_sum(
        sum: PictureSum,
        lamps: &[Lamp],
        range: Range<usize>,
        share: usize,
        space: &Space,
        beam: u32,
        trails: &Arc<[TrailSegment]>,
    ) -> PaintedFrame {
        let steady = sum.step.plain();
        let lit = range
            .clone()
            .zip(&lamps[range.clone()])
            .map(|(k, lamp)| lamps::frame_light(lamp, k, space, beam));
        let dark = (range.len()..share).map(|k| lamps::dark(lamps.len() + k));
        PaintedFrame {
            sum: Some(sum),
            strobe: None,
            lights: if steady { lit.chain(dark).collect() } else { Vec::new() },
            trails: trails.clone(),
            steady,
            lens: None,
        }
    }

    /// The lights of the frame: the studio's (`placed`), then the painted ones. One
    /// below zero is the scene's alone: where it leaves nothing, it would take from the
    /// light of each frame that is added to it as well. It stays in the list, giving
    /// nothing: its shadow map and its picture are those of the scene's next frame.
    pub fn lit(&self, placed: &[FrameLight]) -> Vec<FrameLight> {
        let added = self.sum.is_some_and(|sum| sum.step.plain());
        let mut lit: Vec<FrameLight> = placed.iter().chain(&self.lights).copied().collect();
        for light in lit.iter_mut().filter(|l| added && l.light.takes_light()) {
            light.light.color = Vec3::ZERO;
        }
        lit
    }

    /// The frame `strobe` of a picture with several poses.
    pub fn of_strobe(strobe: StrobeFrame) -> PaintedFrame {
        PaintedFrame {
            strobe: Some(strobe),
            steady: strobe.step.compared(),
            ..Default::default()
        }
    }

    /// The frame `step` of a picture seen through a lens: nothing but the place it is
    /// seen from may differ from one of its points to the next.
    pub fn of_lens(step: Step) -> PaintedFrame {
        PaintedFrame {
            lens: Some(step),
            steady: step.point.is_some(),
            ..Default::default()
        }
    }
}

/// The place of a frame among those it is compared with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Place {
    First,
    Later,
    /// The window's, between two of a photo's.
    Between,
}

/// None for a frame like any other.
fn place(sum: Option<PictureSum>, strobe: Option<StrobeFrame>, lens: Option<LensPicture>, of: &mut Option<u64>) -> Option<Place> {
    if let Some(lens) = lens {
        return Some(match lens.step {
            LensStep::Over => Place::Between,
            // (those of a photo's next parts too)
            LensStep::Point(_) if of.replace(lens.id) == Some(lens.id) => Place::Later,
            LensStep::Point(_) => Place::First,
        });
    }
    let sum = sum.map(|sum| match sum.step {
        SumStep::Base | SumStep::Rebase => Some(Place::First),
        SumStep::Add => Some(Place::Later),
        SumStep::Over => Some(Place::Between),
        SumStep::Scene => None,
    });
    let strobe = strobe.map(|strobe| match strobe.step {
        StrobeStep::Empty => Some(Place::First),
        StrobeStep::Pose { .. } => Some(Place::Later),
        StrobeStep::Over => Some(Place::Between),
    });
    sum.or(strobe).flatten()
}

/// The first of the frames that are compared, for the others to be the same:
/// what a clock moves in a frozen world (the fog, the hour of the day) would be
/// left on the picture, once for each.
struct Compared<T>(Option<T>);

impl<T> Default for Compared<T> {
    fn default() -> Self {
        Compared(None)
    }
}

impl<T: Clone> Compared<T> {
    /// The frame to draw in the place of `now`: `lit` puts what is its own into
    /// the first one's copy.
    fn frame(&mut self, place: Option<Place>, now: T, lit: impl FnOnce(&mut T, T)) -> T {
        match (place, &self.0) {
            (Some(Place::First), _) => self.0 = Some(now.clone()),
            (Some(Place::Later), Some(first)) => {
                let mut same = first.clone();
                lit(&mut same, now);
                return same;
            }
            (Some(Place::Between), _) => {}
            _ => self.0 = None,
        }
        now
    }
}

/// The view of the painting, from a frame to the next.
#[derive(Default)]
pub(super) struct Canvas {
    sum: ViewSum,
    /// As it was before the last frame, which the renderer may leave out.
    before: Option<ViewSum>,
    drawn: Drawn,
    /// The picture the sum is of, and its number.
    look: Option<Look>,
    key: u64,
    /// How far before the camera the light in the hand moves (m).
    depth: f32,
    /// The main region's corner the strokes were made from.
    origin: Option<(u32, u32)>,
    /// How many lamps a frame is lit with.
    share: usize,
    /// The scene of the last frame was still coming.
    pub busy: bool,
    /// The last frame was one of a sum: nothing may change until it is whole.
    pub exposing: bool,
    /// A photo has the renderer's sum.
    lent: bool,
    compared: Compared<FrameParams>,
    /// The picture through a lens whose first frame that is.
    lens: Option<u64>,
    misses: u8,
    /// Until then the view does without the sum, which the video memory has no
    /// room for.
    poor: Option<Instant>,
}

/// What the strokes give, made again when they change.
#[derive(Default)]
struct Drawn {
    of: Option<(u64, usize, usize, bool, Space)>,
    lamps: Vec<Lamp>,
    /// A few in place of all of them.
    few: Vec<Lamp>,
    trails: Arc<[TrailSegment]>,
    /// How many times the lamps are twice as far apart.
    sparse: u64,
}

impl Drawn {
    fn follow(&mut self, painting: &Painting, space: &Space) {
        let strokes = painting.strokes();
        let grown = strokes.last().map_or(0, |s| s.path.len());
        let of = (painting.revision(), strokes.len(), grown, painting.drawing(), *space);
        if self.of.replace(of) == Some(of) {
            return;
        }
        self.lamps = lamps::lamps(strokes, painting.drawing());
        self.few = lamps::merged(&self.lamps);
        self.trails = lamps::trails(strokes, space).into();
        self.sparse = (lamps::spacing(strokes) / lamps::SPACING).log2().round() as u64;
    }
}

/// The picture of the view.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Look {
    eye: Vec3,
    view: Mat4,
    proj: Mat4,
    size: (u32, u32),
    /// The photo's shadows, and how large the world is drawn (%).
    shadows: u32,
    scale: u32,
}

impl Look {
    /// The same picture, to a fraction of a pixel: a camera that comes to rest
    /// goes on by less than that for a long while.
    fn same(&self, other: &Look) -> bool {
        let turned = Mat3::from_mat4(self.view) - Mat3::from_mat4(other.view);
        let near = |m: &[f32], most: f32| m.iter().all(|v| v.abs() <= most);
        self.eye.distance(other.eye) <= 2e-4
            && near(&turned.to_cols_array(), 2e-5)
            && near(&(self.proj - other.proj).to_cols_array(), 1e-5)
            && (self.size, self.shadows, self.scale) == (other.size, other.shadows, other.scale)
    }
}

/// The view's frame, for [`Canvas::next`].
struct Sight {
    look: Look,
    /// What the strokes are measured in.
    space: Space,
    /// The shadow maps no lamp of the scene holds.
    free: usize,
    loading: bool,
    frozen: bool,
    /// The slot of a torch's round beam.
    beam: u32,
    now: Instant,
}

impl Canvas {
    fn next(&mut self, painting: &Painting, s: &Sight) -> PaintedFrame {
        self.before = Some(self.sum.clone());
        self.drawn.follow(painting, &s.space);
        if self.look.as_ref().is_none_or(|look| !look.same(&s.look)) {
            self.look = Some(s.look);
            self.key += 1;
        }
        let Drawn {
            lamps,
            few,
            trails,
            sparse,
            ..
        } = &self.drawn;
        // a torch's shadow is what it is for: no more of them at a time than
        // there are maps, unless there is none
        let torches = lamps.iter().any(|l| l.torch);
        let share = if torches && s.free > 0 { s.free.min(SHARE) } else { SHARE };
        self.share = share;
        self.poor = self.poor.filter(|until| s.now < *until);
        let step = match self.poor {
            Some(_) if s.frozen && !lamps.is_empty() => ViewStep::Merged,
            Some(_) => ViewStep::Dark,
            None => self.sum.next(&ViewInput {
                key: self.key,
                revision: painting.revision() << 8 | sparse,
                lamps: lamps.len(),
                share,
                loading: s.loading,
                frozen: s.frozen,
                now: s.now,
            }),
        };
        let light = |(k, lamp): (usize, &Lamp)| lamps::frame_light(lamp, k, &s.space, s.beam);
        let over = PictureSum {
            id: 0,
            step: SumStep::Over,
            shown: SumShown::Frame,
            nth: 0,
        };
        let (sum, lights) = match step {
            ViewStep::Off | ViewStep::Dark => ((!trails.is_empty()).then_some(over), Vec::new()),
            // (with none to lay, its picture is kept all the same: the next
            // sum is made behind it)
            ViewStep::Merged => (Some(over), few.iter().enumerate().map(light).collect()),
            ViewStep::Draw { sum, lamps: range } => {
                return PaintedFrame::of_sum(sum, lamps, range, share, &s.space, s.beam, trails);
            }
        };
        PaintedFrame {
            sum,
            strobe: None,
            lights,
            trails: trails.clone(),
            steady: false,
            lens: None,
        }
    }

    /// The parameters of the frame to draw: its own, or those of the first of the
    /// frames it is compared with, but for the painted lamps.
    pub(super) fn params(&mut self, params: FrameParams) -> FrameParams {
        let place = place(params.sum, params.strobe, params.lens, &mut self.lens);
        self.compared.frame(place, params, |same, now| {
            if let Some(lens) = now.lens {
                // (a point of a lens: its place, and the part of the photo it is of)
                (same.view, same.proj, same.camera_pos) = (now.view, now.proj, now.camera_pos);
                (same.photo_tile, same.photo_context, same.photo_job) = (now.photo_tile, now.photo_context, now.photo_job);
                same.lens = now.lens;
                if matches!(lens.shown, LensShown::Nothing | LensShown::Final) {
                    // (nor may what comes after them differ from a part to the next)
                    (same.dof, same.look, same.rlva_overlays) = (now.dof, now.look, now.rlva_overlays);
                    return;
                }
            } else {
                // (what names a light by its place goes with them)
                (same.lights, same.lights_merged) = (now.lights, now.lights_merged);
                same.spot_shadows = now.spot_shadows;
                same.sum = now.sum;
                same.strobe = now.strobe;
                same.trails = now.trails;
            }
            // what comes after the sum is of now: the view goes from one of
            // these frames to an ordinary one and back
            same.dof = now.dof;
            same.look = now.look;
            (same.exposure, same.exposure_lock) = (now.exposure, now.exposure_lock);
            (same.tonemap_mix, same.sharpen) = (now.tonemap_mix, now.sharpen);
            (same.bloom, same.sun_rays) = (now.bloom, now.sun_rays);
            same.rlva_overlays = now.rlva_overlays;
            // and what is asked once
            same.look_thumbs = now.look_thumbs;
            same.exposure_cut = now.exposure_cut;
            same.part_pick = now.part_pick;
            (same.rain_look.clean, same.rain_look.fill) = (now.rain_look.clean, now.rain_look.fill);
        })
    }

    /// The whole light shows: a photo can begin.
    pub(super) fn rests(&self) -> bool {
        self.sum.rests()
    }

    /// Whether the renderer built the last frame. One is left out while the card
    /// still has the frame before: its lamps are asked again.
    pub(super) fn built(&mut self, built: bool) {
        let before = self.before.take();
        if let Some(before) = before.filter(|_| !built) {
            self.sum = before;
        }
    }

    /// What the renderer says of the last frame's sum: made again when a frame
    /// of it is missing, and left out for a while when it never comes whole.
    pub(super) fn told(&mut self, said: Option<(u64, bool)>, now: Instant) {
        let of_now = |(id, _): &(u64, bool)| self.sum.under_way() == Some(*id);
        match said.filter(of_now) {
            Some((_, false)) => {
                self.sum.lost();
                self.misses += 1;
                if self.misses >= MISSES {
                    self.misses = 0;
                    self.poor = Some(now + POOR);
                    log::warn!(
                        "light painting: no room for its light in the video memory, approximate for {} s",
                        POOR.as_secs()
                    );
                }
            }
            _ if self.sum.rests() => self.misses = 0,
            _ => {}
        }
    }

    /// Nothing of the painting is drawn: the renderer lets its images go.
    fn away(&mut self) {
        self.sum.lost();
        self.look = None;
    }
}

/// Where the button is held with a stroke in the hand.
#[derive(Debug, Clone, Copy)]
struct Hand {
    /// Paint is on, in a photo that can be painted in.
    able: bool,
    focused: bool,
    /// The pointer is in the window, and on the picture.
    inside: bool,
    over_ui: bool,
}

impl Hand {
    /// The stroke goes on.
    fn holds(self) -> bool {
        self.able && self.focused && self.inside && !self.over_ui
    }
}

/// Whether the textures and the videos wait while light is added up
/// (`exposing`): not once the 3D drawing is `paused`, which ends by them.
fn waits(exposing: bool, paused: bool) -> bool {
    exposing && !paused
}

/// Where `ray` meets the plane that faces the camera `depth` metres before it.
fn plane_point(ray: (Vec3, Vec3), eye: Vec3, forward: Vec3, depth: f32) -> Option<Vec3> {
    let (from, along) = ray;
    let ahead = along.dot(forward);
    if ahead <= 1e-3 {
        return None;
    }
    let at = from + along * ((depth - (from - eye).dot(forward)) / ahead);
    at.is_finite().then_some(at)
}

/// Escape: the stroke in the hand ends where it is (Undo takes it back), else
/// Paint is off. False with neither.
fn escape(painting: &mut Painting, paint: &mut bool) -> bool {
    if painting.drawing() {
        painting.end();
        return true;
    }
    std::mem::take(paint)
}

impl App {
    /// RLVa holds the scene's light: no painting, as no studio light.
    pub(super) fn painting_locked(&self) -> bool {
        self.placed_locked()
    }

    /// The viewfinder shows a photo that can be painted in.
    pub(super) fn painting_able(&self) -> bool {
        self.open_shutter_able() && !self.painting_locked() && self.snapshots.ui.effect == Effect::Painting
    }

    /// The viewfinder shows a photo that can be made of several frames: not a
    /// 360° one, nor one without its background.
    pub(super) fn open_shutter_able(&self) -> bool {
        self.viewfinder_on()
            && self.in_world()
            && !self.outfit_photo_mode()
            && !self.pano_open()
            && !self.world.photo_isolation.empty_background()
            && !self.director_playing()
            && !self.director_filming()
    }

    /// A stroke is there to draw in the photo.
    pub(super) fn painting_active(&self) -> bool {
        self.painting_able() && self.snapshots.ui.painting.strokes().iter().any(|s| !s.hidden)
    }

    /// What the panel is told (`ui::viewfinder::open_shutter`).
    pub(super) fn painting_here(&self) -> Option<crate::ui::viewfinder::open_shutter::Here> {
        self.in_world().then(|| crate::ui::viewfinder::open_shutter::Here {
            locked: self.painting_locked(),
            able: self.open_shutter_able(),
            shadows: self.placed_shadows(),
            strobe: self.strobe_here(),
        })
    }

    /// The exposure is held: the picture does not darken as light is painted in
    /// it, from the panel's opening on.
    pub(super) fn painting_exposure_held(&self) -> bool {
        self.painting_able() && (self.snapshots.vf.open_shutter || self.painting_active())
    }

    /// How many torches of the painting a frame may have: as many maps are
    /// kept for them from the first one on, which the renderer makes once.
    pub(super) fn painting_torches(&self) -> u8 {
        let torch = |s: &Stroke| !s.hidden && s.brush.kind == BrushKind::Torch;
        // (a photo has those of its press, cleared since or not)
        let any = self
            .photo_torches()
            .unwrap_or_else(|| self.painting_active() && self.snapshots.ui.painting.strokes().iter().any(torch));
        if any { SHARE as u8 } else { 0 }
    }

    /// How many shadow maps the projectors of a frame have, and how many of
    /// them are the painted torches' alone.
    pub(super) fn projector_maps(&self, max_dimension: u32) -> (u8, u8) {
        let size = Settings::shadow_params_of(self.photo_shadow_quality()).0;
        let maps = |light: &PhotoLight| {
            let budget = projector_budget(&self.settings, light, self.panels.snapshot);
            aurora_render::projector_shadows::effective_limit(size, budget, max_dimension)
        };
        let light = &self.snapshots.ui.light;
        let all = maps(light);
        let others = maps(&PhotoLight {
            painted_torches: 0,
            ..*light
        });
        (all, all.saturating_sub(others))
    }

    /// The button went down on the picture with Paint on: a stroke begins, and
    /// the world holds still for it. False when Paint is off.
    pub(super) fn painting_press(&mut self) -> bool {
        if !self.snapshots.ui.paint || !self.painting_able() || self.ctrl || self.alt {
            return false;
        }
        let (eye, forward) = (self.camera.position, self.camera.forward());
        let subject = self.placed_subject();
        let brush = self.settings.snapshot.brush;
        let depth = (subject - eye).dot(forward) + brush.depth;
        self.snapshots.canvas.depth = if depth.is_finite() {
            depth.clamp(*DEPTH.start(), *DEPTH.end())
        } else {
            *DEPTH.start()
        };
        let (Some(origin), Some(space)) = (self.world.main_origin(), self.painting_space()) else {
            return true;
        };
        let aim = space.store(subject);
        let at = self.gfx.as_ref().and_then(|gfx| self.painting_point(&gfx.renderer));
        if let Some(at) = at {
            self.snapshots.ui.freeze_world = true;
            self.snapshots.canvas.origin = Some(origin);
            self.snapshots.ui.painting.begin(brush, at, DVec3::from(aim));
        }
        true
    }

    /// What the strokes are measured in: the world, or the Avatar Studio's podium.
    fn painting_space(&self) -> Option<Space> {
        let stage = self.placed_on()?;
        stage.space(stage.own())
    }

    /// The place of the light in the hand, as a stroke's.
    fn painting_point(&self, renderer: &Renderer) -> Option<DVec3> {
        let space = self.painting_space()?;
        let ray = renderer.cursor_ray(self.cursor_pos.0, self.cursor_pos.1)?;
        let at = plane_point(ray, self.camera.position, self.camera.forward(), self.snapshots.canvas.depth)?;
        Some(DVec3::from(space.store(at)))
    }

    /// The button is let go, or the focus. False without a stroke in the hand.
    pub(super) fn painting_release(&mut self) -> bool {
        let painting = &mut self.snapshots.ui.painting;
        let drawing = painting.drawing();
        painting.end();
        drawing
    }

    /// The wheel with a stroke in the hand: up takes the light away from the
    /// camera.
    pub(super) fn painting_wheel(&mut self, steps: f32) -> bool {
        if !self.snapshots.ui.painting.drawing() {
            return false;
        }
        let depth = &mut self.snapshots.canvas.depth;
        *depth = (*depth + steps * NOTCH).clamp(*DEPTH.start(), *DEPTH.end());
        true
    }

    /// Escape: the photo of several frames stops, or a recording, a stroke, Paint.
    pub(super) fn painting_escape(&mut self) -> bool {
        if self.photo_stop_exposing() {
            return true;
        }
        if self.strobe_escape() {
            return true;
        }
        let ui = &mut self.snapshots.ui;
        self.panels.snapshot && escape(&mut ui.painting, &mut ui.paint)
    }

    /// Another place or another session: nothing painted is left.
    pub(super) fn painting_forget(&mut self) {
        self.photo_stop_exposing();
        self.strobe_forget();
        let s = &mut self.snapshots;
        s.canvas.origin = None;
        s.ui.paint = false;
        s.ui.forget_exposed();
    }

    /// The Avatar Studio opened or closed: what is painted and recorded is its own,
    /// or the world's again. What is under way ends, a photo of several frames too:
    /// its next ones would be of another place.
    pub(super) fn open_shutter_stage(&mut self, renderer: &mut Renderer) {
        self.painting_release();
        if self.photo_stop_exposing() {
            renderer.drop_snapshot();
        }
        self.strobe_leave();
        let s = &mut self.snapshots;
        s.canvas.away();
        s.canvas.drawn.of = None;
        s.ui.paint = false;
        s.ui.show_exposed(self.avatar_studio.active);
    }

    /// Every frame, before the lights are asked for: the strokes stay in the
    /// region they were made in, and a stroke whose photo closes ends.
    pub(super) fn painting_update(&mut self) {
        let origin = self.world.main_origin();
        let left = |from| origin.is_some_and(|origin| origin != from);
        if self.snapshots.canvas.origin.is_some_and(left) {
            self.painting_forget();
        }
        if self.snapshots.ui.painting.drawing() && !self.painting_able() {
            self.painting_release();
        }
        self.snapshots.ui.painted = self.painting_active();
    }

    /// `AURORA_DEMO_LIGHT_PAINTING=<scenario>[:<word>…]`, with the viewfinder
    /// open (`AURORA_DEMO_SNAPSHOT=viewfinder`): at frame 605 the world is
    /// frozen and a stroke drawn, as the pointer would, around our avatar:
    /// `orb` a wave before it, `torch` a beam moved beside the camera, `torch-side`
    /// one on its left, `around`
    /// an orb circling it twice, `behind` an arc behind it, `long` 24 m
    /// around, `far` a stroke 60 m behind the camera, which lights nothing in
    /// view: the picture must be the one without a painting. `panel` opens the panel with Paint on, `edit` gives the stroke
    /// another color at 760, `second` turns a studio light on at 760 and draws
    /// another stroke at 800, `undo` takes the last one back at 800, `light-<percent>`
    /// sets the brightness of the light (a new one's without it), `stop`
    /// stops the photo after 40 frames. `save-<width>x<height>:<folder>`, last, saves a
    /// photo at `AURORA_DEMO_SNAPSHOT_FRAME` (900 by default).
    pub(super) fn painting_demo(&mut self, renderer: &mut Renderer) {
        let (frame, late) = self.demo_stage_frame();
        if !self.demo || frame < 605 {
            return;
        }
        let Ok(asked) = std::env::var("AURORA_DEMO_LIGHT_PAINTING") else {
            return;
        };
        let mut words = asked.split(':');
        let scenario = words.next().unwrap_or_default();
        let has = |word: &str| asked.split(':').any(|w| w == word);
        let light = asked.split(':').find_map(|w| w.strip_prefix("light-")?.parse::<f32>().ok());
        let light = light.map_or(Brush::default().brightness, |percent| percent / 100.0);
        let shot = std::env::var("AURORA_DEMO_SNAPSHOT_FRAME")
            .ok()
            .and_then(|v| v.parse::<u64>().ok())
            .map_or(900, |shot| shot.saturating_sub(late));
        match frame {
            605 => {
                self.snapshots.ui.freeze_world = true;
                self.snapshots.vf.open_shutter = has("panel");
                self.snapshots.ui.paint = has("panel");
                if scenario != "none" {
                    self.painting_demo_stroke(scenario, light);
                }
            }
            760 if has("second") => {
                // (a lamp of the scene turned on between two strokes)
                let (eye, subject) = (self.camera.position, self.placed_subject());
                if let Some(stage) = self.placed_on() {
                    self.snapshots.ui.placed.add(&stage, eye, subject);
                }
            }
            800 if has("second") => self.painting_demo_stroke("behind", light),
            760 if has("edit") => {
                let painting = &mut self.snapshots.ui.painting;
                if let Some((id, mut brush)) = painting.strokes().first().map(|s| (s.id, s.brush)) {
                    brush.tint = crate::snapshot::placed_lights::Tint::Rgb([40, 120, 255]);
                    painting.edit(id, brush);
                    painting.select(Some(id));
                }
            }
            800 if has("undo") => {
                self.snapshots.ui.painting.undo();
            }
            frame if frame == shot => {
                let Some(size) = words.clone().find_map(|w| w.strip_prefix("save-")?.split_once('x')) else {
                    return;
                };
                let folder: Vec<&str> = words.skip_while(|w| !w.starts_with("save-")).skip(1).collect();
                let s = &mut self.settings.snapshot;
                s.resolution = crate::snapshot::Resolution::Custom;
                s.keep_ratio = false;
                s.custom = [size.0.parse().unwrap_or(3840), size.1.parse().unwrap_or(2160)];
                s.format = crate::snapshot::FileFormat::Png;
                s.folder = (!folder.is_empty()).then(|| folder.join(":").into());
                self.photo_action(crate::ui::snapshot::Action::Take, renderer);
            }
            frame if frame == shot + 40 && has("stop") => {
                let stopped = self.painting_escape();
                log::info!("light painting demo: the photo stopped: {stopped}");
            }
            _ => {}
        }
    }

    /// The word `hand` of `AURORA_DEMO_LIGHT_PAINTING`: a stroke by the pointer's
    /// own events, from frame 650 to 700, pushed away by the wheel halfway; then
    /// another one that Escape ends, and Escape again, which turns Paint off.
    pub(super) fn painting_hand_demo(&mut self) {
        let (frame, _) = self.demo_stage_frame();
        if !self.demo || !(640..=760).contains(&frame) {
            return;
        }
        if !std::env::var("AURORA_DEMO_LIGHT_PAINTING").is_ok_and(|asked| asked.split(':').any(|word| word == "hand")) {
            return;
        }
        let Some((w, h)) = self.gfx.as_ref().map(|gfx| gfx.renderer.size()) else {
            return;
        };
        // (an automated window is behind the others)
        self.focused = true;
        let button = |app: &mut App, pressed: bool| {
            let over_ui = app.ui_takes_pointer();
            app.mouse_input(MouseButton::Left, pressed, over_ui);
        };
        let escape = Input::key(winit::keyboard::KeyCode::Escape);
        match frame {
            640 => {
                self.snapshots.vf.open_shutter = true;
                self.snapshots.ui.paint = true;
                return;
            }
            650..=700 | 720..=730 => {
                let t = (frame - if frame < 710 { 650 } else { 700 }) as f32 / 50.0;
                let up = (t * std::f32::consts::PI).sin();
                self.cursor_pos = (w as f32 * (0.2 + 0.4 * t), h as f32 * (0.75 - 0.35 * up));
            }
            _ => {}
        }
        match frame {
            650 | 720 => button(self, true),
            675 => {
                self.painting_wheel(5.0);
            }
            701 => button(self, false),
            731 | 740 => self.on_input(escape, true),
            _ => return,
        }
        let ui = &self.snapshots.ui;
        let points: Vec<usize> = ui.painting.strokes().iter().map(|s| s.path.len()).collect();
        log::info!(
            "light painting demo: frame {frame}, points {points:?}, in the hand {}, paint {}, frozen {}, depth {:.2} m",
            ui.painting.drawing(),
            ui.paint,
            ui.freeze_world,
            self.snapshots.canvas.depth
        );
    }

    fn painting_demo_stroke(&mut self, scenario: &str, brightness: f32) {
        let (Some(origin), Some(space)) = (self.world.main_origin(), self.painting_space()) else {
            return;
        };
        let (forward, subject) = (self.camera.forward(), self.placed_subject());
        let ahead = Vec3::new(forward.x, forward.y, 0.0).normalize_or(Vec3::X);
        let right = ahead.cross(Vec3::Z);
        let mut brush = Brush {
            brightness,
            ..Default::default()
        };
        // (metres to the right of the subject, above its head and beyond it, at
        // `t` from 0 to 1 along the stroke)
        let turn = |turns: f32, radius: f32, t: f32| {
            let (s, c) = (t * turns * std::f32::consts::TAU).sin_cos();
            (s * radius, c * radius)
        };
        let (metres, path): (f32, Box<dyn Fn(f32) -> Vec3>) = match scenario {
            "torch" => {
                brush.set_kind(BrushKind::Torch);
                (1.0, Box::new(|t| Vec3::new(1.4 - 0.6 * t, 0.2 + 0.8 * t, -1.6)))
            }
            "torch-side" => {
                brush.set_kind(BrushKind::Torch);
                (0.6, Box::new(|t| Vec3::new(-1.6, 0.9, 0.6 * t - 0.3)))
            }
            "around" => {
                let at = move |t: f32| {
                    let (x, y) = turn(2.0, 0.7, t);
                    Vec3::new(x, -1.3 + 1.2 * t, y)
                };
                (8.9, Box::new(at))
            }
            "behind" => {
                let at = move |t: f32| {
                    let (x, z) = turn(0.6, 0.9, t - 0.5);
                    Vec3::new(x, z - 0.6, 0.6)
                };
                (3.4, Box::new(at))
            }
            "long" => {
                let at = move |t: f32| {
                    let (x, y) = turn(3.0, 1.27, t);
                    Vec3::new(x, -1.5 + 2.2 * t, y)
                };
                (24.0, Box::new(at))
            }
            "far" => {
                brush.trail = false;
                (3.0, Box::new(|t: f32| Vec3::new(3.0 * t, 1.0, -60.0)))
            }
            _ => (
                3.1,
                Box::new(|t: f32| Vec3::new(1.2 - 2.4 * t, 0.35 * (t * std::f32::consts::TAU).sin(), -0.5)),
            ),
        };
        let place = |t: f32| {
            let p = path(t);
            DVec3::from(space.store(subject + right * p.x + Vec3::Z * p.y + ahead * p.z))
        };
        let steps = (metres / 0.04) as usize;
        let painting = &mut self.snapshots.ui.painting;
        painting.begin(brush, place(0.0), DVec3::from(space.store(subject)));
        (1..=steps).for_each(|k| painting.extend(place(k as f32 / steps as f32)));
        painting.end();
        self.snapshots.canvas.origin = Some(origin);
        log::info!("light painting demo: {scenario}, {metres} m");
    }

    /// The stroke in the hand follows the pointer.
    fn painting_hand(&mut self, renderer: &Renderer) {
        if !self.snapshots.ui.painting.drawing() {
            return;
        }
        let (w, h) = renderer.size();
        let (x, y) = self.cursor_pos;
        let hand = Hand {
            able: self.snapshots.ui.paint && self.painting_able(),
            focused: self.focused,
            inside: x >= 0.0 && y >= 0.0 && x < w as f32 && y < h as f32,
            over_ui: self.ui_takes_pointer(),
        };
        if !hand.holds() {
            self.painting_release();
        } else if let Some(at) = self.painting_point(renderer) {
            self.snapshots.ui.painting.extend(at);
        }
    }

    /// What the `job`-th photo is exposed to, as it is now: the painting, or the
    /// poses of the strobe; None without any.
    pub(super) fn painting_exposure(&mut self, job: u64) -> Option<Exposure> {
        self.painting_release();
        if let Some((style, poses, recording)) = self.strobe_exposed() {
            return Some(Exposure::strobe(job, style, poses, recording, Instant::now()));
        }
        let space = self.painting_space().filter(|_| self.painting_active())?;
        let frozen = self.photo_world_frozen();
        let s = &mut self.snapshots;
        s.canvas.drawn.follow(&s.ui.painting, &space);
        let Drawn { lamps, trails, .. } = &s.canvas.drawn;
        // (as in the view: a world let go again has the trails alone)
        let lamps = if frozen { lamps.clone() } else { Vec::new() };
        Some(Exposure::new(
            job,
            lamps,
            trails.clone(),
            s.canvas.share.max(1),
            space,
            Instant::now(),
        ))
    }

    /// What the frame draws of the painting, from the camera `view` and
    /// `proj`; `maps`: the projectors' shadow maps it may have.
    pub(super) fn painting_frame(&mut self, renderer: &mut Renderer, view: Mat4, proj: Mat4, maps: u8) -> PaintedFrame {
        self.painting_hand(renderer);
        let frame = self.photo_painting(renderer);
        let frame = frame.or_else(|| self.strobe_frame().map(PaintedFrame::of_strobe));
        let frame = frame.or_else(|| self.snapshots.lens.frame.map(PaintedFrame::of_lens));
        let canvas = &mut self.snapshots.canvas;
        let lent = std::mem::replace(&mut canvas.lent, frame.is_some());
        if lent && frame.is_none() {
            canvas.sum.taken();
        }
        let frame = frame.unwrap_or_else(|| self.painting_view(renderer, view, proj, maps));
        // (what comes before the first frame of a strobe's picture is in all of
        // them: with one picture after the other, nothing would ever come)
        let begins = frame.strobe.is_some_and(|strobe| strobe.step == StrobeStep::Empty) || frame.lens.is_some_and(|step| step.begins());
        self.snapshots.canvas.exposing = frame.steady && !begins || self.photo_adds_up();
        frame
    }

    /// The same for a frame without the world: nothing is added up.
    pub(super) fn painting_none(&mut self) -> PaintedFrame {
        self.snapshots.canvas.exposing = false;
        PaintedFrame::default()
    }

    /// The textures and the videos wait ([`waits`]).
    pub(super) fn painting_waits(&self) -> bool {
        waits(self.snapshots.canvas.exposing, self.drawing_paused())
    }

    /// The same for a frame of the view.
    fn painting_view(&mut self, renderer: &mut Renderer, view: Mat4, proj: Mat4, maps: u8) -> PaintedFrame {
        let space = self.painting_space().filter(|_| self.painting_active());
        // (a photo's frame, or a 360° snapshot's face, is not the view's)
        let Some(space) = space.filter(|_| self.snapshots.capturing.is_none() && !self.capture_360.capturing()) else {
            self.snapshots.canvas.away();
            return PaintedFrame::default();
        };
        let torches = self
            .snapshots
            .ui
            .painting
            .strokes()
            .iter()
            .any(|s| s.brush.kind == BrushKind::Torch);
        let sight = Sight {
            look: Look {
                eye: self.camera.position,
                view,
                proj,
                size: renderer.size(),
                shadows: self.photo_shadow_quality().into(),
                scale: self.settings.render_scale_percent,
            },
            space,
            free: self.scene.free_shadow_maps(maps),
            loading: self.snapshots.canvas.busy || self.scene.textures.pending_in_view() > 0 || self.studio_settles(),
            frozen: self.photo_world_frozen(),
            beam: if torches { self.scene.light_beam.slot(renderer) } else { 0 },
            now: Instant::now(),
        };
        self.snapshots.canvas.next(&self.snapshots.ui.painting, &sight)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ORIGIN: (u32, u32) = (256_000, 256_000);

    fn at(x: f64) -> DVec3 {
        DVec3::new(256_128.0 + x, 256_128.0, 25.0)
    }

    /// A stroke of `metres` along X.
    fn painted(kind: BrushKind, metres: f64) -> Painting {
        let mut brush = Brush::default();
        brush.set_kind(kind);
        let mut p = Painting::default();
        p.begin(brush, at(0.0), at(0.0) + DVec3::Y);
        for k in 1..=(metres / 0.05).round() as usize {
            p.extend(at(k as f64 * 0.05));
        }
        p.end();
        p
    }

    /// The view of a still camera in a frozen world, at 60 frames a second.
    struct View {
        canvas: Canvas,
        sight: Sight,
    }

    impl View {
        fn new(free: usize) -> View {
            let eye = Vec3::new(128.0, 120.0, 26.0);
            View {
                canvas: Canvas::default(),
                sight: Sight {
                    look: Look {
                        eye,
                        view: glam::camera::rh::view::look_to_mat4(eye, Vec3::Y, Vec3::Z),
                        proj: glam::camera::rh::proj::directx::perspective_infinite_reverse(1.0, 1.6, 0.1),
                        size: (1600, 1000),
                        shadows: 3,
                        scale: 100,
                    },
                    space: Space::World { origin: ORIGIN },
                    free,
                    loading: false,
                    frozen: true,
                    beam: 0,
                    now: Instant::now(),
                },
            }
        }

        fn next(&mut self, painting: &Painting) -> PaintedFrame {
            self.sight.now += Duration::from_nanos(16_666_667);
            self.canvas.next(painting, &self.sight)
        }
    }

    #[test]
    fn the_light_moves_on_a_plane_before_the_camera() {
        let eye = Vec3::new(130.0, 120.0, 30.0);
        let forward = Vec3::new(0.6, 0.8, 0.0);
        let aside = Vec3::new(-0.8, 0.6, 0.0);
        for (across, up) in [(0.0, 0.0), (0.5, 0.0), (-0.7, 0.4), (0.2, -0.9)] {
            // (a ray may begin past the eye, and is not of length 1)
            let along = (forward + aside * across + Vec3::Z * up) * 2.0;
            let p = plane_point((eye + along * 0.1, along), eye, forward, 2.5).expect("ahead");
            assert!(((p - eye).dot(forward) - 2.5).abs() < 1e-3, "{p}");
            assert!((p - eye).normalize().dot(along.normalize()) > 0.99999, "under the pointer: {p}");
        }
        assert_eq!(plane_point((eye, -forward), eye, forward, 2.5), None);
        assert_eq!(plane_point((eye, Vec3::Z), eye, forward, 2.5), None);
    }

    #[test]
    fn escape_undoes_one_thing_at_a_time() {
        let mut p = painted(BrushKind::Orb, 0.2);
        let mut paint = true;
        p.begin(Brush::default(), at(0.0), at(0.0));
        p.extend(at(0.5));
        assert!(escape(&mut p, &mut paint), "the stroke in the hand");
        assert!(paint && !p.drawing());
        assert_eq!(p.strokes().len(), 2, "it ends there, it is not lost");
        assert!(escape(&mut p, &mut paint), "then Paint");
        assert!(!paint);
        assert!(!escape(&mut p, &mut paint), "then it is someone else's");
        assert!(p.undo());
        assert_eq!(p.strokes().len(), 1);
    }

    /// The pause of the 3D drawing ends by the textures' own pass: held for the
    /// painting, it would never.
    #[test]
    fn a_paused_drawing_lets_the_textures_go_on() {
        assert!(waits(true, false));
        assert!(!waits(true, true) && !waits(false, true) && !waits(false, false));
    }

    /// What the renderer says comes a frame late: said twice of one sum, or of a
    /// frame that is of none, it is not another miss.
    #[test]
    fn what_is_said_of_another_sum_is_old_news() {
        let p = painted(BrushKind::Orb, 1.0);
        let mut v = View::new(16);
        v.next(&p);
        assert_eq!(v.canvas.sum.under_way(), None, "the scene alone");
        let id = v.next(&p).sum.map(|s| s.id);
        assert_eq!(v.canvas.sum.under_way(), id);
        v.canvas.told(Some((0, false)), v.sight.now);
        assert_eq!((v.canvas.sum.under_way(), v.canvas.misses), (id, 0));
        for _ in 0..2 {
            v.canvas.told(id.map(|id| (id, false)), v.sight.now);
            assert_eq!((v.canvas.sum.under_way(), v.canvas.misses), (None, 1));
        }
    }

    /// Nobody holds the button any more, or it holds something else: the
    /// stroke is over, whatever the release says or never says.
    #[test]
    fn a_stroke_ends_when_the_focus_goes() {
        let hand = Hand {
            able: true,
            focused: true,
            inside: true,
            over_ui: false,
        };
        assert!(hand.holds());
        assert!(!Hand { focused: false, ..hand }.holds());
        assert!(!Hand { inside: false, ..hand }.holds());
        assert!(!Hand { over_ui: true, ..hand }.holds());
        assert!(!Hand { able: false, ..hand }.holds(), "the photo mode closes, RLVa takes the light");
    }

    /// A studio light below zero takes from the scene, once. In the frames that are
    /// compared it would take from what each of them adds as well: painted where it
    /// leaves nothing, a stroke of sixty frames was hardly seen.
    #[test]
    fn a_light_that_darkens_takes_nothing_from_what_is_painted() {
        let p = painted(BrushKind::Orb, 1.0);
        let light = |color: f32| {
            let mut light = lamps::dark(0);
            light.light.color = Vec3::splat(color);
            light.light.source_id = 7;
            light
        };
        let placed = [light(2.0), light(-3.0), light(0.5)];
        let studio = |f: &PaintedFrame| -> Vec<f32> {
            let lit = f.lit(&placed);
            assert_eq!(lit.len() - f.lights.len(), lit.iter().filter(|l| l.light.source_id == 7).count());
            lit.iter().filter(|l| l.light.source_id == 7).map(|l| l.light.color.x).collect()
        };
        let mut v = View::new(0);
        let mut plain = 0;
        for _ in 0..200 {
            let f = v.next(&p);
            if f.steady {
                plain += 1;
                // (it is still there, giving nothing: left out, it would lose its shadow
                // map to these frames, and the next part of a photo would begin without)
                assert_eq!(studio(&f), [2.0, 0.0, 0.5], "{:?}", f.sum);
            } else {
                assert_eq!(studio(&f), [2.0, -3.0, 0.5], "the scene has them all");
            }
        }
        assert!(plain > 1);
        // (a pose, or a point of a lens, is a whole picture of the scene)
        let whole = PaintedFrame {
            steady: true,
            ..Default::default()
        };
        assert_eq!(studio(&whole), [2.0, -3.0, 0.5]);
    }

    /// The farthest lamps of the place make room for the painted ones: with
    /// more of them in one frame than in another, it is their light that would
    /// be added or lost.
    #[test]
    fn every_frame_of_an_exposure_has_as_many_lights() {
        for (kind, free, share) in [
            (BrushKind::Orb, 0, SHARE),
            (BrushKind::Torch, 3, 3),
            (BrushKind::Torch, 12, SHARE),
            // (no shadow at all rather than no light)
            (BrushKind::Torch, 0, SHARE),
        ] {
            let p = painted(kind, 1.0);
            let mut v = View::new(free);
            let (mut plain, mut added) = (0, Vec3::ZERO);
            for _ in 0..200 {
                let f = v.next(&p);
                let sum = f.sum.expect("a frozen painting is always under way");
                assert_eq!(f.steady, sum.step.plain());
                assert_eq!(f.trails.is_empty(), kind == BrushKind::Torch, "a torch shows none by itself");
                if !f.steady {
                    assert!(f.lights.is_empty(), "the scene is lit by its own lamps");
                    continue;
                }
                plain += 1;
                assert_eq!(f.lights.len(), share);
                let ids: std::collections::HashSet<u32> = f.lights.iter().map(|l| l.light.source_id).collect();
                assert_eq!(ids.len(), share, "each one is itself");
                let light: Vec3 = f.lights.iter().map(|l| l.light.color).sum();
                assert!(sum.step != SumStep::Base || light == Vec3::ZERO);
                added += light;
            }
            assert!(v.canvas.sum.rests());
            assert_eq!(plain, 1 + 20usize.div_ceil(share), "made once");
            // (a torch is brighter in its beam, as a studio spot)
            let space = Space::World { origin: ORIGIN };
            let given = |l: &Lamp| lamps::frame_light(l, 0, &space, 0).light.color;
            let all: Vec3 = v.canvas.drawn.lamps.iter().map(given).sum();
            assert!((added - all).length() < 1e-3 * all.length(), "{added} of {all}");
        }
    }

    /// Frame after frame, a clock goes on: the frames that are compared all show
    /// the first one's, with lamps of their own.
    #[test]
    fn the_frames_that_are_compared_are_the_same_but_for_their_lamps() {
        let mut compared = Compared::default();
        let mut clock = 0;
        let mut draw = |step: Option<SumStep>, lamp: char| {
            clock += 1;
            let sum = step.map(|step| PictureSum {
                id: 1,
                step,
                shown: SumShown::Kept,
                nth: 0,
            });
            compared.frame(place(sum, None, None, &mut None), (clock, lamp), |same: &mut (i32, char), now| {
                same.1 = now.1
            })
        };
        assert_eq!(draw(Some(SumStep::Scene), 'a'), (1, 'a'));
        assert_eq!(draw(Some(SumStep::Base), 'b'), (2, 'b'));
        assert_eq!(draw(Some(SumStep::Add), 'c'), (2, 'c'));
        assert_eq!(draw(Some(SumStep::Over), 'd'), (4, 'd'), "the window's, between two of a photo's");
        assert_eq!(draw(Some(SumStep::Add), 'e'), (2, 'e'));
        assert_eq!(draw(Some(SumStep::Rebase), 'x'), (6, 'x'), "a new first one");
        assert_eq!(draw(Some(SumStep::Add), 'y'), (6, 'y'));
        assert_eq!(draw(None, 'f'), (8, 'f'));
        assert_eq!(draw(Some(SumStep::Add), 'g'), (9, 'g'), "none to be compared with");
    }

    /// The points of a lens, those of every part of a photo.
    #[test]
    fn the_points_of_a_lens_are_the_same_but_for_their_place() {
        let (mut compared, mut of, mut clock) = (Compared::default(), None, 0);
        let mut draw = |id: u64, nth: u32, eye: char| {
            clock += 1;
            let point = aurora_render::lens_point(32, 0, Default::default());
            let lens = LensPicture {
                id,
                step: if nth > 0 { LensStep::Point(point) } else { LensStep::Over },
                shown: aurora_render::LensShown::Nothing,
                nth,
            };
            let place = place(None, None, Some(lens), &mut of);
            compared.frame(place, (clock, eye), |same: &mut (i32, char), now| same.1 = now.1)
        };
        assert_eq!(draw(0, 0, 'a'), (1, 'a'), "the whole photo, small");
        assert_eq!(draw(7, 1, 'b'), (2, 'b'));
        assert_eq!(draw(7, 2, 'c'), (2, 'c'));
        assert_eq!(draw(0, 0, 'd'), (4, 'd'), "the window's, between two of a photo's");
        assert_eq!(draw(7, 32, 'e'), (2, 'e'));
        assert_eq!(draw(7, 1, 'f'), (2, 'f'), "the next part");
        assert_eq!(draw(8, 1, 'g'), (7, 'g'), "another picture");
        assert_eq!(draw(8, 2, 'h'), (7, 'h'));
    }

    #[test]
    fn a_trail_shows_before_its_light() {
        let mut p = Painting::default();
        p.begin(Brush::default(), at(0.0), at(0.0));
        let mut v = View::new(16);
        // (the first centimetres of a stroke have no lamp yet)
        let f = v.next(&p);
        assert_eq!(f.sum.map(|s| (s.step, s.shown)), Some((SumStep::Over, SumShown::Frame)));
        assert!(f.lights.is_empty() && !f.trails.is_empty());
        // nor has a world let go again, whose light would lag behind it
        let p = painted(BrushKind::Orb, 1.0);
        v.sight.frozen = false;
        let f = v.next(&p);
        assert_eq!(f.sum.map(|s| (s.step, s.shown)), Some((SumStep::Over, SumShown::Frame)));
        assert!(f.lights.is_empty() && !f.trails.is_empty());
        // and without a painting, a frame is what it was
        let f = v.next(&Painting::default());
        assert!(f.sum.is_none() && f.lights.is_empty() && f.trails.is_empty() && !f.steady);
    }

    /// In the Avatar Studio a painting is around its podium, wherever it stands and
    /// however it is turned: opened again elsewhere, it has it on the same side.
    #[test]
    fn a_painting_stays_with_the_podium() {
        let mut brush = Brush::default();
        brush.set_kind(BrushKind::Torch);
        brush.trail = true;
        let mut p = Painting::default();
        p.begin(brush, DVec3::new(1.2, -0.4, 1.0), DVec3::new(0.0, 0.0, 1.6));
        (1..=20).for_each(|k| p.extend(DVec3::new(1.2, -0.4 + f64::from(k) * 0.05, 1.0)));
        p.end();
        // (a light of the frame, its beam's end, and both ends of the trail,
        // from the podium)
        let seen = |at: Vec3, yaw: f32| {
            let mut v = View::new(16);
            let turn = glam::Quat::from_rotation_z(yaw);
            let origin = ORIGIN;
            v.sight.space = Space::Held { origin, at, turn };
            let from = |p: Vec3| turn.inverse() * (p - at);
            let mut lights = Vec::new();
            for _ in 0..12 {
                let f = v.next(&p);
                let trail = [f.trails.first().expect("one").a, f.trails.last().expect("one").b];
                assert!(
                    trail.map(from)[0].distance(Vec3::new(1.2, -0.4, 1.0)) < 1e-3,
                    "{:?}",
                    trail.map(from)
                );
                assert!(trail.map(from)[1].distance(Vec3::new(1.2, 0.6, 1.0)) < 1e-3);
                let lit = f.lights.iter().map(|l| l.light).filter(|l| l.color != Vec3::ZERO);
                lights.extend(lit.map(|l| (from(l.position), l.color, l.radius)));
            }
            lights
        };
        let here = seen(Vec3::new(128.0, 128.0, 25.0), 0.4);
        let there = seen(Vec3::new(30.0, 200.0, 60.0), -2.0);
        assert_eq!((here.len(), there.len()), (20, 20));
        for (a, b) in here.iter().zip(&there) {
            assert!(
                a.0.distance(b.0) < 1e-3 && a.0.distance(Vec3::new(1.2, 0.1, 1.0)) < 0.6,
                "{a:?} {b:?}"
            );
            assert_eq!((a.1, a.2), (b.1, b.2));
        }
    }

    /// A camera that glides to a stop ends in steps far below a pixel.
    #[test]
    fn a_camera_at_rest_does_not_begin_again() {
        let p = painted(BrushKind::Orb, 1.0);
        let mut v = View::new(16);
        (0..100).for_each(|_| drop(v.next(&p)));
        assert!(v.canvas.sum.rests());
        v.sight.look.eye.x += 1e-4;
        v.next(&p);
        assert!(v.canvas.sum.rests());
        // (its steps add up: the picture is not another one bit by bit)
        for _ in 0..3 {
            v.sight.look.eye.x += 1e-4;
            v.next(&p);
        }
        assert!(!v.canvas.sum.rests());
        // a few lamps meanwhile, with all of the light
        let f = v.next(&p);
        assert_eq!(f.sum.map(|s| (s.step, s.shown)), Some((SumStep::Over, SumShown::Frame)));
        assert_eq!(f.lights.len(), SHARE);
        assert!(!f.steady);
        // nor is the world drawn larger the same picture
        (0..100).for_each(|_| drop(v.next(&p)));
        assert!(v.canvas.sum.rests());
        v.sight.look.scale = 150;
        v.next(&p);
        assert!(!v.canvas.sum.rests());
    }

    /// A card that still has the frame before leaves one out now and then: its
    /// lamps are not lost.
    #[test]
    fn a_frame_the_renderer_left_out_is_asked_again() {
        let p = painted(BrushKind::Orb, 1.0);
        let mut v = View::new(16);
        let (mut plain, mut numbers) = (Vec::new(), Vec::new());
        for k in 0..200 {
            let f = v.next(&p);
            let built = k % 3 != 1;
            if built && f.steady {
                plain.extend(f.lights.iter().map(|l| l.light.source_id - lamps::SOURCE_ID).filter(|k| *k < 20));
                numbers.push(f.sum.map(|s| s.nth));
            }
            v.canvas.built(built);
        }
        assert_eq!(numbers, [Some(0), Some(1), Some(2), Some(3)]);
        assert_eq!(plain, (0..20).collect::<Vec<u32>>(), "each lamp, once");
        assert!(v.canvas.sum.rests());
    }

    #[test]
    fn a_full_video_memory_leaves_the_light_approximate() {
        let p = painted(BrushKind::Orb, 1.0);
        let mut v = View::new(16);
        let few = |f: &PaintedFrame| f.lights.len() == SHARE && !f.steady;
        // (the next sum, as far as its base, and a frame of it is missing)
        let miss = |v: &mut View| loop {
            let f = v.next(&p);
            assert!(!few(&f), "tried again");
            if f.steady {
                v.canvas.told(f.sum.map(|sum| (sum.id, false)), v.sight.now);
                return;
            }
        };
        (0..MISSES).for_each(|_| miss(&mut v));
        for _ in 0..300 {
            assert!(few(&v.next(&p)));
        }
        // room again, perhaps
        v.sight.now += POOR;
        for _ in 0..100 {
            assert!(!few(&v.next(&p)));
            v.canvas.told(Some((1, true)), v.sight.now);
        }
        assert!(v.canvas.sum.rests());
        // one frame missed in a long while is no lack of room
        let id = v.canvas.sum.under_way();
        v.canvas.told(id.map(|id| (id, false)), v.sight.now);
        assert!(!few(&v.next(&p)));
    }
}

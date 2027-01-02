//! Strobe in the photo mode's viewfinder (`snapshot::strobe`, AV-5562): a dance
//! recorded, then the frames of the view that show its poses, each of them of a
//! moment put back in the frozen world (`scene::replay`). `app::exposure` does
//! the same for the photo. Nothing of it leaves the viewer. Aurora's own.

use super::*;
use crate::camera::Camera;
use crate::scene::replay::Replay;
use crate::snapshot::Effect;
use crate::snapshot::strobe::plan::{Figures, Pose, ViewInput, ViewStrobe};
use crate::snapshot::strobe::{LONGEST, Look, MOST_FIGURES, Moment, Recording, Strobe, Style};
use crate::snapshot::viewfinder::Subject;
use aurora_render::{DepthOfField, FrameParams, PointLight, RenderSettings, StrobeFrame, StrobeStyle};
use glam::Quat;
use std::collections::HashMap;
use std::sync::Arc;
use uuid::Uuid;

/// Pictures the renderer could not make in a row before the view does without
/// for [`POOR`].
pub(super) const MISSES: u8 = 3;
pub(super) const POOR: Duration = Duration::from_secs(10);
/// A pose whose rays take longer than this has fewer of them in the view (ms).
const SLOW_MS: f32 = 100.0;

/// What the panel asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ask {
    Record,
    Stop,
}

/// A recording under way.
struct Take {
    recording: Recording,
    /// Its first moment: the world may still have to be let go.
    began: Option<Instant>,
}

impl Take {
    /// What this frame does of it, at `now`: whether a moment is kept, how long
    /// after the start, and whether it is the last.
    fn frame(&mut self, now: Instant, stop: bool) -> (bool, Duration, bool) {
        let at = now.saturating_duration_since(*self.began.get_or_insert(now));
        let last = stop || at >= LONGEST;
        (last || self.recording.due(at), at.min(LONGEST), last)
    }
}

/// Where the picture is taken from, and how. A camera that comes to rest goes on
/// by less than a fraction of a pixel for a long while.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Sight {
    eye: Vec3,
    view: Mat4,
    fov: f32,
    size: (u32, u32),
    /// The photo's shadows, and how large the world is drawn (%).
    shadows: u32,
    scale: u32,
    /// The lens, where each pose has its own.
    lens: Option<DepthOfField>,
    made: Made,
}

/// What the scene is drawn with and without: none of it sends anything of the
/// scene again.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Made {
    /// `Isolation::version`.
    isolated: u64,
    hidden: crate::scene::render_types::Hidden,
    render: RenderSettings,
    /// The shadows' softness and strength.
    shadows: (f32, f32),
}

impl Sight {
    pub(super) fn same(&self, other: &Sight) -> bool {
        let turned = glam::Mat3::from_mat4(self.view) - glam::Mat3::from_mat4(other.view);
        self.eye.distance(other.eye) <= 2e-4
            && turned.to_cols_array().iter().all(|v| v.abs() <= 2e-5)
            && (self.fov - other.fov).abs() <= 1e-5
            && self.same_size(other)
            && (self.shadows, self.lens, self.made) == (other.shadows, other.lens, other.made)
    }

    pub(super) fn same_size(&self, other: &Sight) -> bool {
        (self.size, self.scale) == (other.size, other.scale)
    }

    /// From `eye`, with everything else as it is by default.
    #[cfg(test)]
    pub(super) fn of_test(eye: Vec3) -> Sight {
        Sight {
            eye,
            view: Mat4::from_translation(-eye),
            fov: 1.0,
            size: (1600, 900),
            shadows: 1,
            scale: 100,
            lens: None,
            made: Made {
                isolated: 0,
                hidden: Default::default(),
                render: Default::default(),
                shadows: (0.0, 1.0),
            },
        }
    }
}

/// The light of the scene, as of a frame of the world's own: the picture kept is
/// made again when it is another.
#[derive(Debug, Clone)]
pub(super) struct Lit {
    lights: Arc<Vec<PointLight>>,
    sun: Vec3,
    colors: [Vec3; 5],
    fog: f32,
    /// Light balance's ambient and reflection gains (the sunlight's is in the
    /// sun's colour).
    gains: [f32; 2],
    water: aurora_render::WaterParams,
    sky: aurora_render::SkyParams,
    /// The rain or the snow, whether there are clouds, the volumetric fog.
    weather: (f32, bool, Option<(f32, f32)>),
}

impl Lit {
    pub(super) fn of(f: &FrameParams) -> Lit {
        Lit {
            lights: f.lights.clone(),
            sun: f.sun_dir,
            colors: [f.sun_color, f.sky_zenith, f.sky_horizon, f.ground_color, f.fog_color],
            fog: f.fog_density,
            gains: [f.ambient_gain, f.reflection_gain],
            water: f.water,
            sky: f.sky,
            weather: (f.rain, f.clouds.is_some(), f.fog.map(|fog| (fog.density, fog.height))),
        }
    }

    /// The same to the eye: the sun goes on in a frozen world.
    pub(super) fn same(&self, other: &Lit) -> bool {
        let near = |a: Vec3, b: Vec3| (a - b).abs().max_element() <= 0.005 * (a.abs().max_element() + 0.02);
        let lamp = |(a, b): (&PointLight, &PointLight)| {
            let rest = |l: &PointLight| (l.radius, l.falloff, l.source_radius, l.projector);
            a.position.distance(b.position) < 1e-3 && near(a.color, b.color) && rest(a) == rest(b)
        };
        let close = |a: f32, b: f32| (a - b).abs() <= 0.005 * a.abs();
        self.lights.len() == other.lights.len()
            && self.lights.iter().zip(other.lights.iter()).all(lamp)
            && self.sun.distance(other.sun) < 2e-3
            && self.colors.iter().zip(&other.colors).all(|(a, b)| near(*a, *b))
            && close(self.fog, other.fog)
            && self.gains == other.gains
            && alike(&self.sky, &other.sky)
            && close(self.weather.0, other.weather.0)
            && (self.weather.1, self.weather.2) == (other.weather.1, other.weather.2)
            && self.water.fog_color.distance(other.water.fog_color) < 2e-3
            && close(self.water.fog_density, other.water.fog_density)
    }
}

/// The skies are the same to the eye; what moves in a frozen world (the sun and the
/// moon) by less than it sees.
fn alike(a: &aurora_render::SkyParams, b: &aurora_render::SkyParams) -> bool {
    let close = |a: f32, b: f32| (a - b).abs() <= 0.005 * a.abs() + 1e-4;
    let near = |a: Vec3, b: Vec3| (a - b).abs().max_element() <= 0.005 * a.abs().max_element() + 1e-4;
    let numbers = |s: &aurora_render::SkyParams| {
        [
            s.gamma,
            s.haze_horizon,
            s.haze_density,
            s.density_multiplier,
            s.distance_multiplier,
            s.max_y,
            s.cloud_shadow,
            s.cloud_scale,
            s.cloud_variance,
            s.sun_scale,
            s.moon_scale,
            s.moon_brightness,
            s.star_brightness,
            s.probe_ambiance,
            s.moisture_level,
            s.droplet_radius,
            s.ice_level,
        ]
    };
    let textures = |s: &aurora_render::SkyParams| {
        let sky = [s.cloud_texture, s.sun_texture, s.moon_texture, s.rainbow_texture, s.halo_texture];
        (sky, s.classic)
    };
    numbers(a).iter().zip(numbers(b)).all(|(a, b)| close(*a, b))
        && near(a.blue_horizon, b.blue_horizon)
        && near(a.blue_density, b.blue_density)
        && near(a.cloud_color, b.cloud_color)
        && near(a.glow, b.glow)
        && a.moon_dir.distance(b.moon_dir) < 2e-3
        && textures(a) == textures(b)
}

/// The camera of a picture that takes several frames: each of them is drawn from
/// where the first one was, whatever the hand does meanwhile.
#[derive(Default)]
pub(super) struct Tripod(Option<Camera>);

impl Tripod {
    /// A frame of the picture, its `first` or not, takes its `camera`. What it
    /// gives is the one in the hand, to put back once the frame is laid out.
    pub(super) fn frame(&mut self, first: bool, camera: &mut Camera) -> Option<Camera> {
        match &self.0 {
            Some(held) if !first => Some(std::mem::replace(camera, held.clone())),
            _ => {
                self.0 = Some(camera.clone());
                None
            }
        }
    }

    /// The camera of the first frame was placed again since.
    fn moved(&mut self, camera: &Camera) {
        if let Some(held) = &mut self.0 {
            *held = camera.clone();
        }
    }
}

/// The strobe of the view, from a frame to the next.
#[derive(Default)]
pub(super) struct StrobeView {
    take: Option<Take>,
    stop: bool,
    /// The main region's corner the recording was made from.
    origin: Option<(u32, u32)>,
    plan: ViewStrobe,
    /// As it was before the last frame, which the renderer may leave out.
    before: Option<ViewStrobe>,
    /// The poses shown, of which recording and how, and their number.
    of: Option<(u64, Look)>,
    poses: Arc<[Pose]>,
    revision: u64,
    /// The picture they are in, and its number.
    sight: Option<Sight>,
    lens: Option<DepthOfField>,
    lit: Option<Lit>,
    key: u64,
    /// The frame under way, and what the avatars look like in it.
    frame: Option<StrobeFrame>,
    figures: Figures,
    /// The camera of the picture under way, and the one in the hand while a frame
    /// of it, or of a photo, is laid out.
    tripod: Tripod,
    live: Option<Camera>,
    /// Where the avatars stand in the frame, put aside while the lens and the
    /// studio lights are placed: these follow the avatar the world has.
    places: HashMap<Uuid, (Vec3, Quat)>,
    /// Something of the scene is still coming, as of the last frame that says;
    /// the last frame was the world's own.
    loading: bool,
    was_own: bool,
    /// How many pictures in a row could not be made.
    misses: u8,
    poor: Option<Instant>,
}

/// What the view's frame is made of, for [`StrobeView::next`].
struct Input<'a> {
    strobe: &'a Strobe,
    look: Look,
    sight: Sight,
    pending: bool,
    traced: bool,
    slow: bool,
    frozen: bool,
    now: Instant,
}

impl StrobeView {
    fn next(&mut self, i: &Input) -> Option<(StrobeFrame, Figures)> {
        self.before = Some(self.plan.clone());
        let of = (i.strobe.revision(), i.look);
        if self.of.replace(of) != Some(of) {
            self.poses = i.strobe.poses(&i.look).into();
            self.revision += 1;
        }
        if self.sight.as_ref().is_none_or(|sight| !sight.same(&i.sight)) {
            if self.sight.as_ref().is_some_and(|sight| !sight.same_size(&i.sight)) {
                self.plan.lost();
            }
            self.sight = Some(i.sight);
            self.key += 1;
        }
        self.poor = self.poor.filter(|until| i.now < *until);
        if self.poor.is_some() {
            self.plan.lost();
            return None;
        }
        self.plan.next(&ViewInput {
            key: self.key,
            revision: self.revision,
            style: i.look.style.into(),
            poses: self.poses.clone(),
            loading: self.loading || i.pending,
            traced: i.traced,
            slow: i.slow,
            frozen: i.frozen,
            now: i.now,
        })
    }

    /// Whether the renderer built the last frame. One is left out while the card
    /// still has the frame before: its pose is asked again.
    pub(super) fn built(&mut self, built: bool) {
        let before = self.before.take();
        if let Some(before) = before.filter(|_| !built) {
            self.plan = before;
        }
    }

    /// What the renderer says of the last frame's picture: made again when a pose
    /// is missing, or when it was let go, and left out for a while when it never
    /// comes whole. True: from now on.
    pub(super) fn told(&mut self, said: Option<(u64, bool)>, now: Instant) -> bool {
        let Some((id, false)) = said else {
            return false;
        };
        // (one came whole before this one)
        let anew = self.plan.whole();
        if !self.plan.refused(id) {
            return false;
        }
        self.misses = if anew { 1 } else { self.misses + 1 };
        if self.misses < MISSES {
            return false;
        }
        self.misses = 0;
        self.poor = Some(now + POOR);
        log::warn!(
            "strobe: no room for its poses in the video memory, not shown for {} s",
            POOR.as_secs()
        );
        true
    }

    /// Something of the scene was sent again for the last frame, or not (`changed`).
    /// In the first one after a pose, it is the avatar that came back.
    fn scene_changed(&mut self, changed: bool) {
        let own = self.figures == Figures::Own;
        let was_own = std::mem::replace(&mut self.was_own, own);
        self.loading = own && was_own && changed;
    }

    /// What the frame is drawn with. Only the world's own frames say whether the
    /// light is another: in the others what the avatars wear shines from elsewhere.
    pub(super) fn drawn(&mut self, params: &FrameParams) {
        self.lens = params.dof;
        if self.frame.is_none() || self.figures != Figures::Own {
            return;
        }
        let lit = Lit::of(params);
        if self.lit.as_ref().is_some_and(|was| !was.same(&lit)) {
            self.key += 1;
            self.lit = None;
        } else if self.lit.is_none() {
            self.lit = Some(lit);
        }
    }

    /// How far a recording is, for the line of progress.
    pub(super) fn recording_line(&self) -> Option<(f32, String)> {
        let began = self.take.as_ref()?.began?;
        let gone = began.elapsed().as_secs_f32().min(LONGEST.as_secs_f32());
        let seconds = aurora_i18n::number(f64::from(gone), 1);
        let most = LONGEST.as_secs();
        let text = aurora_i18n::tr!("photo-strobe-recording", seconds = seconds, most = most);
        Some((gone / LONGEST.as_secs_f32(), text.to_owned()))
    }

    /// The whole picture shows: a photo can begin.
    pub(super) fn rests(&self) -> bool {
        self.plan.rests()
    }
}

impl App {
    /// The viewfinder shows a photo that can have several poses. (No light is
    /// changed: RLVa has nothing to say.)
    pub(super) fn strobe_able(&self) -> bool {
        self.open_shutter_able() && self.snapshots.ui.effect == Effect::Strobe
    }

    /// Several poses are there to draw in the photo.
    pub(super) fn strobe_active(&self) -> bool {
        self.strobe_able() && self.snapshots.ui.strobe.recording().is_some()
    }

    /// What the panel is told of it.
    pub(super) fn strobe_here(&self) -> crate::ui::viewfinder::strobe_page::Here {
        let take = self.snapshots.strobe.take.as_ref();
        crate::ui::viewfinder::strobe_page::Here {
            able: self.open_shutter_able(),
            recording: take.map(|take| take.began.map_or(0.0, |began| began.elapsed().as_secs_f32())),
            focused: self.strobe_focused().len(),
            busy: self.photo_busy(),
            click: self.settings.snapshot.dof.focus == crate::dof::PhotoFocus::Click,
        }
    }

    /// The avatars in focus, the first [`MOST_FIGURES`] of a group.
    fn strobe_focused(&self) -> Vec<Uuid> {
        focused(&self.snapshots.vf.subjects, |id| seen(&self.world, id))
    }

    /// Every frame, before the photo's: what the panel asked, and what ends a
    /// recording.
    pub(super) fn strobe_update(&mut self) {
        let origin = self.world.main_origin();
        let left = |from| origin.is_some_and(|origin| origin != from);
        if self.snapshots.strobe.origin.is_some_and(left) {
            self.strobe_forget();
        }
        match self.snapshots.ui.strobe_ask.take() {
            // (a photo that is being taken holds the world)
            Some(Ask::Record) if self.strobe_able() && !self.photo_busy() => {
                let mut subjects = self.strobe_focused();
                if subjects.is_empty() {
                    subjects.push(self.world.agent_id);
                }
                log::info!("strobe: recording {} avatars", subjects.len());
                self.snapshots.ui.strobe.clear();
                self.snapshots.ui.freeze_world = false;
                let strobe = &mut self.snapshots.strobe;
                strobe.origin = origin;
                strobe.stop = false;
                strobe.take = Some(Take {
                    recording: Recording::new(&subjects),
                    began: None,
                });
            }
            Some(Ask::Stop) => self.snapshots.strobe.stop = true,
            Some(Ask::Record) | None => {}
        }
        // (the photo mode closed, or another photo: what is recorded is kept)
        if self.snapshots.strobe.take.is_some() && !self.strobe_able() {
            self.snapshots.strobe.stop = true;
            if !self.in_world() {
                self.snapshots.strobe.take = None;
            }
        }
        // (nor while it records: a transparent background or a panorama would end it)
        self.snapshots.ui.strobed = self.strobe_active() || self.snapshots.strobe.take.is_some();
    }

    /// The poses a photo is exposed to, as they are now; None without any. (As in
    /// the view: a world let go again has none.)
    pub(super) fn strobe_exposed(&self) -> Option<(StrobeStyle, Arc<[Pose]>, Recording)> {
        let look = self.settings.snapshot.strobe;
        if !self.strobe_active() || !self.photo_world_frozen() {
            return None;
        }
        let strobe = &self.snapshots.ui.strobe;
        let (poses, recording) = (strobe.poses(&look), strobe.recording()?);
        (!poses.is_empty()).then(|| (look.style.into(), poses.into(), recording.clone()))
    }

    /// Escape: the recording stops, as its button does. False without one.
    pub(super) fn strobe_escape(&mut self) -> bool {
        let strobe = &mut self.snapshots.strobe;
        strobe.stop |= strobe.take.is_some();
        strobe.take.is_some()
    }

    /// Another place or another session: nothing recorded is left.
    pub(super) fn strobe_forget(&mut self) {
        let s = &mut self.snapshots;
        (s.strobe.take, s.strobe.origin) = (None, None);
        s.ui.forget_recordings();
    }

    /// Another stage, with a recording of its own: the one under way is let go, and
    /// no picture of the other's is kept.
    pub(super) fn strobe_leave(&mut self) {
        self.strobe_end();
        let s = &mut self.snapshots;
        (s.strobe.take, s.strobe.of) = (None, None);
        s.strobe.plan.lost();
        s.ui.strobe_ask = None;
    }

    /// After the poses and the sync of a frame at `now`: a moment of the recording
    /// under way.
    pub(super) fn strobe_record(&mut self, now: Instant) {
        let frozen = self.photo_world_frozen();
        let stage = self.studio_podium();
        let strobe = &mut self.snapshots.strobe;
        let Some(take) = &mut strobe.take else {
            return;
        };
        // (the world is let go at the next frame; held again, there is nothing
        // more to record)
        if frozen && take.began.is_none() && !strobe.stop {
            return;
        }
        let (keep, at, last) = take.frame(now, strobe.stop || frozen);
        if keep {
            let figures = self.scene.figures(&self.world, take.recording.subjects(), now);
            if !figures.is_empty() {
                let moment = Moment { at, figures };
                take.recording.add(match stage {
                    Some(stage) => moment.on(stage),
                    None => moment,
                });
            }
        }
        if !last {
            return;
        }
        let Some(take) = strobe.take.take() else {
            return;
        };
        let (moments, seconds) = (take.recording.moments().len(), take.recording.seconds());
        log::info!("strobe: {moments} moments in {seconds:.2} s");
        self.snapshots.ui.strobe.set(take.recording);
        if self.strobe_able() {
            self.snapshots.ui.freeze_world = true;
            if self.snapshots.ui.strobe.recording().is_none() {
                let now = self.egui_ctx.input(|i| i.time);
                self.snapshots.vf.say(aurora_i18n::tr!("photo-strobe-too-short"), true, now);
            }
        }
    }

    /// Before the poses of a frame: what the avatars recorded look like in it,
    /// and the camera it is drawn from.
    pub(super) fn strobe_begin(&mut self, renderer: &Renderer) {
        self.strobe_end();
        self.strobe_demo_turn();
        self.snapshots.strobe.live = self.photo_tripod();
        let step = if self.scene_paused() { None } else { self.strobe_step(renderer) };
        let figures = step.map_or(Figures::Own, |(_, figures)| figures);
        // (a photo has the recording of its press, cleared since or not)
        let recording = self.photo_recording().or(self.snapshots.ui.strobe.recording());
        let subjects = match (&self.snapshots.strobe.take, recording) {
            (Some(take), _) => take.recording.subjects().clone(),
            (None, Some(recording)) if step.is_some() => recording.subjects().clone(),
            _ => Arc::from([]),
        };
        let moment = match figures {
            Figures::Own => None,
            Figures::Gone => Some(None),
            Figures::At(k) => recording.and_then(|r| r.moments().get(k)).map(|m| Some(m.clone())),
        };
        let stage = self.studio_podium();
        let replay = moment.map(|moment| Replay {
            subjects: subjects.clone(),
            moment,
            stage,
        });
        let strobe = &mut self.snapshots.strobe;
        (strobe.frame, strobe.figures) = (step.map(|(frame, _)| frame), figures);
        self.scene.strobe_subjects = subjects;
        self.scene.set_replay(&mut self.world, replay);
    }

    /// Where the view's picture is taken from, and how, through `lens`.
    pub(super) fn sight(&self, renderer: &Renderer, lens: Option<DepthOfField>) -> Sight {
        Sight {
            eye: self.camera.position,
            view: self.camera.view(),
            fov: self.camera.fov_y,
            size: renderer.size(),
            shadows: self.photo_shadow_quality().into(),
            scale: self.settings.render_scale_percent,
            lens,
            made: Made {
                isolated: self.world.photo_isolation.version,
                hidden: self.settings.debug.hidden_types,
                render: self.photo_render_settings(),
                shadows: self.photo_shadows(),
            },
        }
    }

    /// What moves the camera while a frame is laid out moves the one in the hand: what
    /// this gives is the one the frame is drawn from, for [`App::camera_drawn`].
    pub(super) fn camera_in_hand(&mut self) -> Option<Camera> {
        let live = self.snapshots.strobe.live.take()?;
        Some(std::mem::replace(&mut self.camera, live))
    }

    /// The camera the frame is drawn from is back. Without one, the first frame of a
    /// picture may be drawn: its others are from where this one is now.
    pub(super) fn camera_drawn(&mut self, from: Option<Camera>) {
        let s = &mut self.snapshots;
        if let Some(from) = from {
            s.strobe.live = Some(std::mem::replace(&mut self.camera, from));
            return;
        }
        s.strobe.tripod.moved(&self.camera);
        s.lens.tripod.moved(&self.camera);
        let part = s.capturing.is_some();
        if let Some(exposure) = s.exposure_mut().filter(|_| part) {
            exposure.tripod.moved(&self.camera);
        }
    }

    /// The camera in the hand, while a frame is laid out with another.
    pub(super) fn camera_lent(&mut self, live: Option<Camera>) {
        if live.is_some() {
            self.snapshots.strobe.live = live;
        }
    }

    /// The step of the photo under way, else of the view.
    fn strobe_step(&mut self, renderer: &Renderer) -> Option<(StrobeFrame, Figures)> {
        if let Some(step) = self.photo_strobe() {
            // (it has the renderer's pictures: the view's is to make again)
            self.snapshots.strobe.plan.taken();
            return Some(step);
        }
        let shown = self.strobe_active() && self.snapshots.capturing.is_none() && !self.capture_360.capturing();
        if !shown {
            self.snapshots.strobe.plan.lost();
            self.snapshots.strobe.tripod = Tripod::default();
            return None;
        }
        let look = self.settings.snapshot.strobe;
        let ghosts = StrobeStyle::from(look.style) == StrobeStyle::Ghosts;
        let sight = self.sight(renderer, self.snapshots.strobe.lens.filter(|_| ghosts));
        let input = Input {
            strobe: &self.snapshots.ui.strobe,
            look,
            sight,
            pending: self.scene.textures.pending_in_view() > 0 || self.studio_settles(),
            traced: self.last_render.traced,
            slow: slow(self.last_render.gpu_photo_ms),
            frozen: self.photo_world_frozen(),
            now: Instant::now(),
        };
        let strobe = &mut self.snapshots.strobe;
        let step = strobe.next(&input);
        match step {
            Some((_, Figures::Own)) | None => strobe.tripod = Tripod::default(),
            Some((_, figures)) => strobe.live = strobe.tripod.frame(figures == Figures::Gone, &mut self.camera),
        }
        step
    }

    /// The camera in the hand is back: once a frame is laid out, before the
    /// interface, whose controls move it.
    pub(super) fn strobe_end(&mut self) {
        if let Some(live) = self.snapshots.strobe.live.take() {
            self.camera = live;
        }
    }

    /// After the sync, which placed the avatars as they were: what follows them
    /// (the focus, the studio lights that stay with them) follows the world's.
    pub(super) fn strobe_places_aside(&mut self) {
        self.snapshots.strobe.places = std::mem::take(&mut self.world.replayed);
    }

    /// For the lights they wear, and for them alone.
    pub(super) fn strobe_places_back(&mut self) {
        self.world.replayed = std::mem::take(&mut self.snapshots.strobe.places);
    }

    /// Our avatar's head is where the last frame's pose of the recording had it: in
    /// T-Pose and A-Pose the Avatar Studio reads it from what was drawn. A lens that
    /// followed it would make another picture, and so on.
    pub(super) fn strobe_poses_head(&self) -> bool {
        let still = self.scene.studio_pose != crate::avatar_studio::Pose::Animated;
        self.world.avatar_studio && still && self.snapshots.strobe.figures != Figures::Own
    }

    /// The frame's part in the strobe, for the renderer.
    pub(super) fn strobe_frame(&self) -> Option<StrobeFrame> {
        self.snapshots.strobe.frame
    }

    /// After the frame: what the renderer says of it. `changed`: something of the
    /// scene was sent again.
    pub(super) fn strobe_told(&mut self, built: bool, said: Option<(u64, bool)>, changed: bool) {
        let strobe = &mut self.snapshots.strobe;
        strobe.built(built);
        let given_up = strobe.told(said, Instant::now());
        strobe.scene_changed(changed);
        if given_up {
            let now = self.egui_ctx.input(|i| i.time);
            let text = aurora_i18n::tr!("photo-strobe-no-memory", seconds = POOR.as_secs());
            self.snapshots.vf.say(text, true, now);
        }
    }
}

impl App {
    /// `AURORA_DEMO_STROBE=<scenario>[:<word>…]`, with the viewfinder open
    /// (`AURORA_DEMO_SNAPSHOT=viewfinder`): from frame 600 our avatar dances
    /// across the plaza in a flexible skirt, with a flexible ponytail and a veil;
    /// it is recorded from 700 to 940, as the panel's button would. `solid` and
    /// `ghosts`: how its poses are shown; `still`: it does not dance, which must
    /// look like the world without a strobe; `couple`: another avatar is recorded
    /// with it; `none`: no recording. `poses-<n>`, `fade`, `panel` (the page open),
    /// `move` (the camera turns from 1000 on), `thaw` (the world let go at 1000),
    /// `stop` (the photo stopped after 4 frames). `save-<width>x<height>:<folder>`,
    /// last, saves a photo at `AURORA_DEMO_SNAPSHOT_FRAME` (1060 by default).
    pub(super) fn strobe_demo(&mut self, renderer: &mut Renderer) {
        let (frame, late) = self.demo_stage_frame();
        if !self.demo || frame < 600 {
            return;
        }
        let Ok(asked) = std::env::var("AURORA_DEMO_STROBE") else {
            return;
        };
        let has = |word: &str| asked.split(':').any(|w| w == word);
        let number = |prefix: &str| asked.split(':').find_map(|w| w.strip_prefix(prefix)?.parse::<u8>().ok());
        let shot = std::env::var("AURORA_DEMO_SNAPSHOT_FRAME").ok();
        let shot = shot
            .and_then(|v| v.parse::<u64>().ok())
            .map_or(1060, |shot| shot.saturating_sub(late));
        match frame {
            600 => {
                self.settings.snapshot.strobe = Look {
                    poses: number("poses-").unwrap_or(Look::default().poses),
                    style: if has("ghosts") { Style::Ghosts } else { Style::Solid },
                    fade: if has("fade") { 0.8 } else { 0.0 },
                    ..Default::default()
                };
                self.snapshots.ui.effect = Effect::Strobe;
                self.snapshots.vf.open_shutter = has("panel");
                let agent = self.world.agent_id;
                let mut dancers = vec![agent];
                if has("couple") {
                    dancers.extend(
                        self.world
                            .objects
                            .avatars()
                            .map(|(_, o)| o.full_id)
                            .filter(|id| *id != agent)
                            .take(1),
                    );
                    self.snapshots.vf.subjects = dancers.iter().copied().map(Subject::Avatar).collect();
                }
                for event in crate::demo::strobe_outfit() {
                    self.world.apply(event);
                }
                if !has("still") {
                    let dance = crate::demo::CROWD_DANCE_ANIM;
                    let bound = crate::scene::anim::BoundAnim::bind(crate::demo::strobe_dance(), &self.scene.avatar_lib.rig);
                    self.scene.anims.insert(dance, Arc::new(bound));
                    for avatar in dancers {
                        self.world.apply(NetEvent::AvatarAnimations {
                            sources: Vec::new(),
                            avatar,
                            anims: vec![(dance, 1)],
                        });
                    }
                }
            }
            700 if !has("none") => self.snapshots.ui.strobe_ask = Some(Ask::Record),
            940 => self.snapshots.ui.strobe_ask = Some(Ask::Stop),
            1000 if has("thaw") => self.snapshots.ui.freeze_world = false,
            1000 | 1050 | 1200 => log::info!("strobe demo: frame {frame}, {} pictures made", self.snapshots.strobe.plan.made()),
            _ => {}
        }
        if frame == shot
            && let Some(size) = asked.split(':').find_map(|w| w.strip_prefix("save-")?.split_once('x'))
        {
            let folder: Vec<&str> = asked.split(':').skip_while(|w| !w.starts_with("save-")).skip(1).collect();
            let s = &mut self.settings.snapshot;
            s.resolution = crate::snapshot::Resolution::Custom;
            s.keep_ratio = false;
            s.custom = [size.0.parse().unwrap_or(3840), size.1.parse().unwrap_or(2160)];
            s.format = crate::snapshot::FileFormat::Png;
            s.folder = (!folder.is_empty()).then(|| folder.join(":").into());
            self.photo_action(crate::ui::snapshot::Action::Take, renderer);
        }
        if frame == shot + 4 && has("stop") {
            let stopped = self.painting_escape();
            log::info!("strobe demo: the photo stopped: {stopped}");
        }
    }
}

impl App {
    /// The word `move` of `AURORA_DEMO_STROBE`: the camera goes around what it
    /// looks at from frame 1000 to 1100, once the photo mode has placed it.
    fn strobe_demo_turn(&mut self) {
        let turned = self.demo_stage_frame().0.min(1100).saturating_sub(1000);
        if !self.demo || turned == 0 || !std::env::var("AURORA_DEMO_STROBE").is_ok_and(|asked| asked.split(':').any(|w| w == "move")) {
            return;
        }
        let turn = Quat::from_rotation_z(turned as f32 * 0.004);
        self.camera.position = self.camera.target + turn * (self.camera.position - self.camera.target);
    }
}

/// All the rays of a pose take too long on this card, of which the renderer says
/// how long a photo of the view would take (`RenderStats::gpu_photo_ms`).
fn slow(ms: Option<f32>) -> bool {
    ms.is_some_and(|ms| ms > SLOW_MS)
}

/// The avatar `id` can be seen: the Avatar Studio shows us, and who sits with us.
fn seen(world: &World, id: &Uuid) -> bool {
    let idx = world.objects.index_of_uuid(id);
    idx.is_some_and(|idx| crate::snapshot::isolate::object_visible(world, idx))
}

/// The avatars of a group focus that are `there`, the first [`MOST_FIGURES`].
fn focused(subjects: &[Subject], there: impl Fn(&Uuid) -> bool) -> Vec<Uuid> {
    let mut all: Vec<Uuid> = Vec::new();
    for subject in subjects {
        if let Subject::Avatar(id) = subject
            && there(id)
            && !all.contains(id)
        {
            all.push(*id);
        }
    }
    all.truncate(MOST_FIGURES);
    all
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::snapshot::strobe::Figure;
    use aurora_render::{StrobeShown, StrobeStep};

    const FRAME: Duration = Duration::from_nanos(16_666_667);

    fn id(k: u128) -> Uuid {
        Uuid::from_u128(k)
    }

    #[test]
    fn a_group_focus_is_recorded_the_first_four_of_it() {
        let point = Subject::Point(Vec3::ONE);
        let of = |ids: &[u128]| ids.iter().map(|&k| Subject::Avatar(id(k))).collect::<Vec<_>>();
        let there = |who: &Uuid| *who != id(9);
        assert!(focused(&[point], there).is_empty());
        assert_eq!(
            focused(&of(&[3, 1, 3, 2]), there),
            [3, 1, 2].map(id),
            "each of them once, in their order"
        );
        let mut group = of(&[1, 9, 2, 3, 4, 5]);
        group.insert(1, point);
        assert_eq!(focused(&group, there), [1, 2, 3, 4].map(id), "one has left");
    }

    /// Someone in focus who is not drawn would be recorded in our place, and leave
    /// a photo without anybody.
    #[test]
    fn who_is_not_on_the_stage_is_not_recorded() {
        let lib = Arc::new(crate::scene::avatar::AvatarLibrary::load());
        let mut world = World::new(lib);
        for event in crate::demo::events() {
            world.apply(event);
        }
        let (me, other) = (world.agent_id, crate::demo::DEMO_LOUP);
        assert_eq!([me, other, id(77)].map(|id| seen(&world, &id)), [true, true, false]);
        world.avatar_studio = true;
        assert_eq!([me, other].map(|id| seen(&world, &id)), [true, false]);
    }

    /// Ten seconds from the first frame of the world let go, at most.
    #[test]
    fn a_recording_ends_by_itself() {
        let start = Instant::now();
        let mut take = Take {
            recording: Recording::new(&[id(1)]),
            began: None,
        };
        let mut kept = Vec::new();
        for k in 0..2000 {
            let (keep, at, last) = take.frame(start + FRAME * k, false);
            if keep {
                take.recording.add(Moment { at, figures: Vec::new() });
                kept.push(at);
            }
            if last {
                break;
            }
        }
        assert_eq!((kept[0], *kept.last().expect("one")), (Duration::ZERO, LONGEST));
        assert!((295..=302).contains(&kept.len()), "{}", kept.len());
        // stopped at once: the last instant is kept whatever the pace
        let mut take = Take {
            recording: Recording::new(&[id(1)]),
            began: None,
        };
        assert_eq!(take.frame(start, false), (true, Duration::ZERO, false));
        take.recording.add(Moment {
            at: Duration::ZERO,
            figures: Vec::new(),
        });
        assert_eq!(take.frame(start + FRAME, false), (false, FRAME, false));
        assert_eq!(take.frame(start + FRAME * 2, true), (true, FRAME * 2, true));
    }

    #[test]
    fn another_sky_is_seen() {
        let sky = aurora_render::SkyParams::default();
        assert!(alike(&sky, &sky));
        let moved = |by: f32| aurora_render::SkyParams {
            moon_dir: (sky.moon_dir + Vec3::new(0.0, by, 0.0)).normalize_or(Vec3::Y),
            ..sky
        };
        assert!(alike(&sky, &moved(1e-4)), "the hour goes on");
        assert!(!alike(&sky, &moved(0.2)));
        for other in [
            aurora_render::SkyParams {
                cloud_shadow: sky.cloud_shadow + 0.3,
                ..sky
            },
            aurora_render::SkyParams {
                cloud_texture: sky.cloud_texture + 1,
                ..sky
            },
            aurora_render::SkyParams {
                star_brightness: sky.star_brightness + 100.0,
                ..sky
            },
            aurora_render::SkyParams {
                haze_density: sky.haze_density + 1.0,
                ..sky
            },
            aurora_render::SkyParams {
                moisture_level: sky.moisture_level + 0.5,
                ..sky
            },
            aurora_render::SkyParams {
                sun_texture: sky.sun_texture + 1,
                ..sky
            },
        ] {
            assert!(!alike(&sky, &other), "{other:?}");
        }
    }

    /// The hand goes on meanwhile, the interface's buttons too: nothing of it is
    /// lost, nor seen before the next picture.
    #[test]
    fn the_frames_of_a_picture_have_one_camera() {
        let mut tripod = Tripod::default();
        let mut camera = Camera::default();
        let start = camera.position;
        assert!(tripod.frame(false, &mut camera).is_none(), "it stands where the first one is");
        for k in 1..4 {
            camera.position.x += 1.0;
            let live = tripod.frame(false, &mut camera).expect("the one in the hand");
            assert_eq!(camera.position, start);
            camera = live;
            assert_eq!(camera.position.x, start.x + k as f32);
        }
        assert!(tripod.frame(true, &mut camera).is_none(), "another picture");
        let at = camera.position;
        camera.position.y += 1.0;
        tripod.frame(false, &mut camera).expect("the hand's");
        assert_eq!(camera.position, at);
    }

    /// Rays that take a tenth of a second a pose hold the interface up.
    #[test]
    fn a_slow_card_traces_fewer_rays() {
        assert_eq!([None, Some(60.0), Some(101.0)].map(slow), [false, false, true]);
    }

    fn lamp(x: f32) -> PointLight {
        PointLight {
            position: Vec3::new(x, 0.0, 2.0),
            radius: 5.0,
            color: Vec3::new(1.0, 0.8, 0.5),
            falloff: 0.5,
            projector: None,
            source_radius: 0.0,
            source_id: 0,
        }
    }

    fn lit() -> Lit {
        Lit {
            lights: Arc::new(vec![lamp(1.0), lamp(2.0)]),
            sun: Vec3::new(0.6, 0.0, 0.8),
            colors: [Vec3::splat(0.5); 5],
            fog: 0.01,
            gains: [1.0; 2],
            water: aurora_render::WaterParams::default(),
            sky: aurora_render::SkyParams {
                gamma: 1.0,
                ..Default::default()
            },
            weather: (0.0, true, None),
        }
    }

    /// The sun goes on by itself in a frozen world: only what the eye sees makes
    /// another picture.
    #[test]
    fn another_light_is_another_picture() {
        let was = lit();
        assert!(was.same(&lit()));
        let sun = Lit {
            sun: Vec3::new(0.6005, 0.0, 0.7996),
            ..lit()
        };
        assert!(was.same(&sun), "a few seconds later");
        let mut other = [(); 11].map(|()| lit());
        other[9].gains = [0.0, 1.0];
        other[10].gains = [1.0, 1.01];
        Arc::make_mut(&mut other[5].lights)[0].falloff = 0.8;
        Arc::make_mut(&mut other[6].lights)[0].source_radius = 0.3;
        other[7].water.fog_color.x += 0.1;
        other[8].sky.gamma *= 1.2;
        other[0].sun = Vec3::new(0.62, 0.0, 0.78);
        Arc::make_mut(&mut other[1].lights).pop();
        Arc::make_mut(&mut other[2].lights)[1].color *= 1.1;
        Arc::make_mut(&mut other[3].lights)[0].position.x += 0.05;
        other[4].colors[2] = Vec3::splat(0.55);
        assert!(other.iter().all(|other| !was.same(other)));
    }

    /// A view of a recording of ten moments, at 60 frames a second.
    struct View {
        view: StrobeView,
        strobe: Strobe,
        sight: Sight,
        look: Look,
        now: Instant,
    }

    impl View {
        fn new() -> View {
            let mut recording = Recording::new(&[id(1)]);
            for k in 0..10 {
                let figure = Figure {
                    place: (Vec3::ZERO, Quat::IDENTITY),
                    skeletons: Vec::new(),
                    flexible: Vec::new(),
                };
                recording.add(Moment {
                    at: Duration::from_millis(100 * k),
                    figures: vec![(id(1), figure)],
                });
            }
            let mut strobe = Strobe::default();
            strobe.set(recording);
            View {
                view: StrobeView::default(),
                strobe,
                sight: Sight {
                    eye: Vec3::ONE,
                    view: Mat4::IDENTITY,
                    fov: 1.0,
                    size: (1600, 900),
                    shadows: 2,
                    scale: 100,
                    lens: None,
                    made: Made {
                        isolated: 0,
                        hidden: Default::default(),
                        render: RenderSettings::default(),
                        shadows: (1.0, 1.0),
                    },
                },
                look: Look {
                    poses: 3,
                    ..Default::default()
                },
                now: Instant::now(),
            }
        }

        fn frame(&mut self) -> Option<(StrobeFrame, Figures)> {
            self.now += FRAME;
            let input = Input {
                strobe: &self.strobe,
                look: self.look,
                sight: self.sight,
                pending: false,
                traced: false,
                slow: false,
                frozen: true,
                now: self.now,
            };
            self.view.next(&input)
        }

        /// Frames until the picture rests, and how many there were.
        fn settle(&mut self) -> usize {
            (0..100).find(|_| self.frame().is_some() && self.view.rests()).expect("it rests")
        }
    }

    /// The camera glides to a stop for a while: less than a pixel is no move. Nor
    /// is another choice of the poses that gives the same ones.
    #[test]
    fn what_makes_a_new_picture() {
        let mut v = View::new();
        v.settle();
        v.sight.eye.x += 1e-4;
        assert_eq!(v.settle(), 0, "at rest");
        v.sight.eye.x += 0.01;
        assert!(v.settle() > 0);
        v.look.poses = 4;
        assert!(v.settle() > 0);
        v.strobe.set_to(0.5);
        assert!(v.settle() > 0);
        assert_eq!(v.settle(), 0);
        // someone hidden, a kind of object left out, other shadows: nothing of
        // the scene is sent again for these
        let changes: [fn(&mut Made); 4] = [
            |made| made.isolated += 1,
            |made| made.hidden.trees = true,
            |made| made.render.render_scale_percent = 50,
            |made| made.shadows.0 = 0.3,
        ];
        for change in changes {
            change(&mut v.sight.made);
            assert!(v.settle() > 0);
            assert_eq!(v.settle(), 0);
        }
    }

    /// The renderer has no picture of another size to show meanwhile: the world
    /// shows, not a scene without its dancers.
    #[test]
    fn another_size_begins_with_the_world() {
        let mut v = View::new();
        v.settle();
        for size in [(800, 600), (801, 600), (802, 600), (803, 600)] {
            v.sight.size = size;
            let (frame, figures) = v.frame().expect("a frame of it");
            assert_eq!(
                (frame.step, frame.shown, figures),
                (StrobeStep::Over, StrobeShown::Frame, Figures::Own)
            );
        }
        assert!(v.settle() > 0);
    }

    /// The renderer has let the picture go (a photo that needed the memory, a
    /// drawing paused behind): it says so of the frames that ask for it, and the
    /// last of them are drawn before the first is heard.
    #[test]
    fn a_picture_lost_at_rest_is_made_again() {
        let mut v = View::new();
        v.settle();
        for time in 0..10 {
            let lost = v.frame().expect("the kept one").0;
            assert_eq!(lost.shown, StrobeShown::Kept);
            v.view.told(Some((lost.id, false)), v.now);
            assert!(!v.view.rests(), "{time}");
            let (frame, figures) = v.frame().expect("not given up, however often");
            assert_eq!((frame.shown, figures), (StrobeShown::Frame, Figures::Own), "{time}");
            v.view.told(Some((lost.id, false)), v.now);
            let (frame, _) = v.frame().expect("its first");
            assert_eq!(frame.step, StrobeStep::Empty, "old news changes nothing");
            v.settle();
        }
    }

    /// The avatar goes back to where it stands after the last pose: that is no change
    /// of the scene, and makes no other picture.
    #[test]
    fn the_avatar_that_comes_back_makes_no_new_picture() {
        let mut v = View::new();
        let mut was = Figures::Own;
        let mut frame = |v: &mut View, arrives: bool| {
            let (_, figures) = v.frame().expect("a frame of it");
            v.view.figures = figures;
            // (what it wears is placed again each time it moves)
            v.view.scene_changed(figures != was || arrives);
            was = figures;
        };
        (0..200).for_each(|_| frame(&mut v, false));
        assert_eq!(v.view.plan.made(), 1);
        // an object that arrives does, until all of it is there
        frame(&mut v, true);
        (0..200).for_each(|_| frame(&mut v, false));
        let made = v.view.plan.made();
        assert!(made > 1);
        (0..200).for_each(|_| frame(&mut v, false));
        assert_eq!(v.view.plan.made(), made);
    }

    /// One left out by a busy card is asked again.
    #[test]
    fn a_frame_not_built_is_asked_again() {
        let mut v = View::new();
        let seen: Vec<_> = (0..12)
            .filter_map(|k| {
                let (frame, figures) = v.frame().expect("a frame of it");
                let built = k % 3 != 1;
                v.view.built(built);
                built.then_some((frame.shown, figures))
            })
            .collect();
        let poses = [Figures::Gone, Figures::At(0), Figures::At(4), Figures::At(9)];
        let wanted = poses.map(|figures| {
            (
                if figures == Figures::At(9) {
                    StrobeShown::Whole
                } else {
                    StrobeShown::Kept
                },
                figures,
            )
        });
        assert_eq!(seen[0], (StrobeShown::Frame, Figures::Own));
        assert_eq!(seen[1..5], wanted);
    }

    /// No room for it in the video memory: the world as it is for a while, then
    /// another try.
    #[test]
    fn short_of_memory_the_view_does_without() {
        let mut v = View::new();
        let mut begun = 0;
        while let Some((frame, _)) = v.frame() {
            begun += usize::from(frame.step == StrobeStep::Empty);
            // (the world's own frame comes whole)
            v.view.told(Some((frame.id, !frame.step.compared())), v.now);
            assert!(begun <= 3);
        }
        assert_eq!(begun, usize::from(MISSES));
        assert_eq!(v.frame(), None);
        v.now += POOR;
        assert!(v.settle() > 0);
        // what is said of another picture is old news
        let was = v.view.misses;
        v.view.told(Some((0, false)), v.now);
        assert_eq!(v.view.misses, was);
    }
}

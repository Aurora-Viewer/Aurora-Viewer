//! A true lens in the photo mode (`snapshot::true_lens`, AV-5614): the view of a
//! camera at rest in a frozen world, and the photo, are made of pictures taken from
//! many points of the lens. Here: when it is, the frames of the view, and where each
//! frame is seen from. `app::exposure` asks those of the photo. Aurora's own.

use super::strobe::{Lit, MISSES, POOR, Sight, Tripod};
use super::*;
use crate::snapshot::true_lens::{self, Held, Here, Pace, Step, ViewInput, ViewLens, Why, Work};
use aurora_render::{DepthOfField, FrameParams, LensPicture, LensPoint, LensStep, Opening, lens_point};
use glam::Vec2;

/// How many directions of the lens are tried for something in the way.
const WAYS: usize = 8;
/// Room left around the lens (m).
const SPARE: f32 = 0.06;

/// The lens of the view, from a frame to the next.
#[derive(Default)]
pub(super) struct LensView {
    plan: ViewLens,
    /// As it was before the last frame, which the renderer may leave out.
    before: Option<ViewLens>,
    /// What the picture is of, through which lens, and its number.
    sight: Option<(Sight, DepthOfField)>,
    /// How many pictures it takes.
    count: u32,
    /// The lens it is taken through, once it has begun.
    held: Option<(u64, Held)>,
    /// How wide the lens of the last frame is, and where it focuses (m).
    reach: Option<(f32, f32)>,
    lit: Option<Lit>,
    key: u64,
    /// The whole lens, as of the last frame; none without one.
    whole: Option<DepthOfField>,
    /// The frame under way.
    pub frame: Option<Step>,
    pub tripod: Tripod,
    /// Something of the scene is still coming, as of the last frame.
    loading: bool,
    /// How many pictures in a row could not be made.
    misses: u8,
    poor: Option<Instant>,
    /// The picture the room around the lens was looked for, and how much of it there
    /// is.
    room: Option<(u64, f32)>,
    /// The people in focus are at several distances: those the lens leaves soft are sharp
    /// at this f-number.
    sharp_at: Option<f32>,
    pub pace: Pace,
}

impl LensView {
    fn next(&mut self, sight: Sight, lens: DepthOfField, i: ViewInput) -> Option<Step> {
        self.before = Some(self.plan.clone());
        // (a focus on the pointer is read from the picture, a hair off from one to the next)
        let same = |(was, through): &(Sight, DepthOfField)| was.same(&sight) && true_lens::alike(through, &lens);
        if self.sight.as_ref().is_none_or(|was| !same(was)) {
            if self.sight.as_ref().is_some_and(|(was, _)| !was.same_size(&sight)) {
                self.plan.lost();
            }
            self.sight = Some((sight, lens));
            self.count = i.count;
            self.key += 1;
        }
        self.poor = self.poor.filter(|until| i.now < *until);
        if self.poor.is_some() {
            self.plan.lost();
            return None;
        }
        self.plan.next(&ViewInput {
            key: self.key,
            // (as its lens asked: the focus trembles, and a picture more or less is
            // another one)
            count: self.count,
            loading: self.loading || i.loading,
            ..i
        })
    }

    /// The view has no such lens, or not now.
    fn off(&mut self) {
        self.plan.lost();
        self.tripod = Tripod::default();
        self.room = None;
    }

    /// What the frame is drawn with: another light makes another picture.
    pub(super) fn drawn(&mut self, params: &FrameParams) {
        if self.frame.is_none() {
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

    /// After the frame: whether the renderer `built` it (one is left out while the card
    /// still has the one before: its point is asked again), what it says of the picture,
    /// and whether something of the scene was sent again. True: the picture never comes
    /// whole, and is done without for a while.
    fn told(&mut self, built: bool, said: Option<(u64, bool)>, changed: bool, now: Instant) -> bool {
        self.loading = changed;
        let before = self.before.take();
        if let Some(before) = before.filter(|_| !built) {
            self.plan = before;
        }
        let Some((id, false)) = said else {
            return false;
        };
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
            "true lens: no room for its pictures in the video memory, the quick blur for {} s",
            POOR.as_secs()
        );
        true
    }

    /// The largest circle far behind the focus (pixels of the window).
    fn circle(&self) -> Option<f32> {
        self.whole.map(|lens| lens.coc_scale / lens.pixel.max(1.0))
    }
}

impl App {
    /// The photo mode's lens is asked to be a true one.
    fn true_lens_asked(&self) -> bool {
        let photo = &self.settings.snapshot.dof;
        photo.true_lens && photo.enabled && self.panels.snapshot && self.in_world() && self.director_dof().is_none()
    }

    /// Why it has the quick blur all the same.
    pub(super) fn true_lens_why(&self) -> Option<Why> {
        if self.pano_open() || self.capture_360.capturing() {
            Some(Why::Pano)
        } else if self.outfit_photo_mode() {
            Some(Why::Outfit)
        } else if self.world.rlva.second_camera_blocked() {
            Some(Why::Held)
        } else if self.painting_active() || self.strobe_active() {
            Some(Why::Effect)
        } else {
            None
        }
    }

    /// The photo is seen through a true lens, and the view at rest.
    pub(super) fn true_lens_on(&self) -> bool {
        self.true_lens_asked() && self.true_lens_why().is_none()
    }

    /// How many pictures it takes, with the lens as the last frame had it.
    pub(super) fn true_lens_count(&self) -> u32 {
        if let Some(count) = self.demo.then(demo).flatten().flatten() {
            return count;
        }
        let quality = self.settings.snapshot.dof.applied(&self.settings.dof).0.quality;
        true_lens::count(self.snapshots.lens.circle().unwrap_or(0.0), quality)
    }

    /// What the panel is told of it, for a photo drawn in parts of so many `pixels` in all;
    /// None when it is not asked.
    pub(super) fn true_lens_here(&self, pixels: u64, parts: usize) -> Option<Here> {
        if !self.true_lens_asked() {
            return None;
        }
        let why = self.true_lens_why();
        let lens = &self.snapshots.lens;
        let count = self.true_lens_count();
        Some(Here {
            why,
            seconds: lens.pace.seconds(Work { pixels, parts, count }),
            moving: !self.photo_world_frozen(),
            close: lens.room.is_some_and(|(_, room)| room < 1.0),
            sharp_at: lens.sharp_at,
        })
    }

    /// Before a frame is laid out: what it is of the view's picture, and the camera it
    /// is drawn from.
    pub(super) fn true_lens_begin(&mut self, renderer: &Renderer) {
        let step = self.true_lens_step(renderer);
        self.snapshots.lens.frame = step;
    }

    fn true_lens_step(&mut self, renderer: &Renderer) -> Option<Step> {
        if self.photo_through_lens() {
            // (it has the renderer's sums: the view's picture is to make again)
            self.snapshots.lens.plan.taken();
            return None;
        }
        // (nor while the sharp edges are painted, in manual focus)
        let whole = self.snapshots.lens.whole.filter(|lens| lens.peaking.is_none());
        // (nor with outlines over it, which each point has a little aside, nor in a
        // headset, where a picture that is kept would not follow the head)
        let outlined = self.build.open || self.world.photo_isolation.picking || self.snapshots.isolate_hover.is_some();
        let shown =
            self.snapshots.capturing.is_none() && !self.scene_paused() && !outlined && !renderer.vr_engaged() && self.true_lens_on();
        let Some(whole) = whole.filter(|_| shown) else {
            self.snapshots.lens.off();
            return None;
        };
        let sight = self.sight(renderer, None);
        let input = ViewInput {
            key: 0,
            count: self.true_lens_count(),
            // (the Avatar Studio has no reflection probe, and updates none of the world's)
            loading: self.scene.textures.pending_in_view() > 0
                || self.studio_settles()
                || (!self.avatar_studio.active && self.probes.waits()),
            frozen: self.photo_world_frozen(),
            now: Instant::now(),
        };
        let lens = &mut self.snapshots.lens;
        let step = lens.next(sight, whole, input);
        match step {
            Some(step) if step.point.is_some() => {
                let live = lens.tripod.frame(step.begins(), &mut self.camera);
                self.camera_lent(live);
            }
            _ => lens.tripod = Tripod::default(),
        }
        step
    }

    /// The parameters of the frame, once they are laid out: with a true lens, the depth
    /// of field is that of one, and a frame of its picture (`step`) is seen from its
    /// point. `height`: the whole image's (pixels).
    pub(super) fn true_lens_frame(&mut self, params: &mut FrameParams, step: Option<Step>, height: u32) {
        let own = params.dof.filter(|_| self.true_lens_on());
        let whole = own.map(|own| true_lens::whole(own, *crate::dof::MAX_COC.end()));
        self.snapshots.lens.whole = whole;
        self.snapshots.lens.sharp_at = own.zip(whole).and_then(|(own, whole)| {
            let f_number = self.settings.snapshot.dof.f_number;
            let ends = (own.focus, own.focus_far);
            (ends.1 > ends.0).then(|| true_lens::sharp_at(&whole, f_number, ends.0, ends.1))?
        });
        let proj = if params.photo_tile == Mat4::IDENTITY {
            params.proj
        } else {
            params.photo_tile.inverse() * params.proj
        };
        self.snapshots.lens.reach = whole.map(|lens| (true_lens::radius(&lens, proj, height), lens.focus));
        if whole.is_some() {
            params.dof = whole;
        }
        let Some(step) = step else {
            return;
        };
        let picture = |step_of| LensPicture {
            id: step.id,
            step: step_of,
            shown: step.shown,
            nth: step.point.map_or(0, |(nth, _)| nth + 1),
        };
        let Some((nth, count)) = step.point else {
            params.lens = Some(picture(LensStep::Over));
            return;
        };
        let (middle, middle_proj) = (params.view, params.proj);
        // (all of the picture is of one lens, whatever is clicked meanwhile)
        let held = self.true_lens_held(step.id).or_else(|| {
            let whole = whole?;
            let radius = true_lens::radius(&whole, proj, height);
            let room = self.true_lens_room(params.camera_pos, middle, radius);
            log::debug!(
                "true lens: {count} pictures, {:.1} mm wide at {:.2} m ({:.0} % of it), circles of {:.1} px at most behind",
                radius * room * 2000.0,
                whole.focus,
                room * 100.0,
                whole.coc_scale * room
            );
            let held = Held { whole, room };
            self.true_lens_hold(step.id, held);
            Some(held)
        });
        let Some(Held { whole: mut lens, room }) = held else {
            // (the lens went meanwhile: the same picture from every point)
            let point = LensPoint {
                middle,
                middle_proj,
                ..lens_point(count, nth, Opening::default())
            };
            params.lens = Some(picture(LensStep::Point(point)));
            return;
        };
        let radius = true_lens::radius(&lens, proj, height) * room;
        lens.coc_scale *= room;
        self.snapshots.lens.reach = Some((radius, lens.focus));
        let opening = Opening {
            blades: lens.blades,
            rim: lens.rim,
        };
        let point = LensPoint {
            highlights: lens.highlights,
            circle: [lens.coc_scale, lens.focus],
            pixel: lens.pixel,
            radius,
            middle,
            middle_proj,
            ..lens_point(count, nth, opening)
        };
        let by = Vec2::from(point.at) * radius;
        let (view, proj, moved) = true_lens::aim(params.view, params.proj, lens.focus, by);
        (params.view, params.proj) = (view, proj);
        params.camera_pos += moved;
        params.dof = Some(true_lens::left(lens, count));
        params.lens = Some(picture(LensStep::Point(point)));
    }

    /// The lens the picture `id` is taken through, of the photo under way or of the view.
    fn true_lens_held(&mut self, id: u64) -> Option<Held> {
        if self.photo_through_lens() {
            return *self.snapshots.exposure_mut()?.held()?;
        }
        self.snapshots.lens.held.filter(|(of, _)| *of == id).map(|(_, held)| held)
    }

    fn true_lens_hold(&mut self, id: u64, held: Held) {
        self.snapshots.lens.room = Some((id, held.room));
        if !self.photo_through_lens() {
            self.snapshots.lens.held = Some((id, held));
        } else if let Some(own) = self.snapshots.exposure_mut().and_then(|exposure| exposure.held()) {
            *own = Some(held);
        }
    }

    /// The frame is seen from a point of a lens: how wide that is and where it focuses
    /// (m), as of the last frame.
    pub(super) fn true_lens_reach(&self) -> Option<(f32, f32)> {
        let lens = &self.snapshots.lens;
        let point = lens.frame.is_some_and(|step| step.point.is_some());
        let part = self.snapshots.capturing.is_some() && self.photo_through_lens();
        lens.reach.filter(|_| point || part)
    }

    /// There is a lens to be a true one: the depth of field was on in the last frame.
    pub(super) fn true_lens_there(&self) -> bool {
        self.true_lens_on() && self.snapshots.lens.whole.is_some()
    }

    /// How much of a lens of `radius` metres at `eye` there is room for: something in
    /// the way would be seen from its other side.
    fn true_lens_room(&self, eye: Vec3, view: Mat4, radius: f32) -> f32 {
        let turn = view.inverse();
        let now = Instant::now();
        let ways: Vec<Vec3> = (0..WAYS)
            .map(|k| Vec2::from_angle(k as f32 / WAYS as f32 * std::f32::consts::TAU))
            .map(|way| turn.transform_vector3(way.extend(0.0)))
            .collect();
        true_lens::room(radius, |far| {
            ways.iter()
                .all(|way| self.scene.in_sight(&self.world, eye, &[eye + *way * (far + SPARE)], now))
        })
    }

    /// After the frame: what the renderer says of it. `changed`: something of the scene
    /// was sent again.
    pub(super) fn true_lens_told(&mut self, built: bool, stats: &aurora_render::RenderStats, changed: bool) {
        if let Some(ms) = stats.gpu_ms {
            self.snapshots.lens.pace.frame(ms, stats.gpu_pixels);
        }
        let said = stats.lens;
        if let Some((id, false)) = said
            && let Some(exposure) = self.snapshots.exposure_mut()
        {
            exposure.refused(id);
        }
        if self.snapshots.lens.told(built, said, changed, Instant::now()) {
            let now = self.egui_ctx.input(|i| i.time);
            let text = aurora_i18n::tr!("photo-true-lens-no-memory", seconds = POOR.as_secs());
            self.snapshots.vf.say(text, true, now);
        }
    }
}

/// `AURORA_DEMO_TRUE_LENS=1` or `<pictures>`: the photo mode's lens is a true one, of
/// that many pictures.
pub(super) fn demo() -> Option<Option<u32>> {
    static DEMO: std::sync::OnceLock<Option<Option<u32>>> = std::sync::OnceLock::new();
    *DEMO.get_or_init(|| {
        let v = std::env::var("AURORA_DEMO_TRUE_LENS").ok()?;
        let count = v.trim().parse::<u32>().ok().filter(|n| *n > 1);
        Some(count.map(|n| n.clamp(*true_lens::PICTURES.start(), *true_lens::PICTURES.end())))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn view() -> LensView {
        LensView::default()
    }

    fn sight(x: f32) -> Sight {
        Sight::of_test(Vec3::new(x, 0.0, 0.0))
    }

    fn focused(at: f32) -> DepthOfField {
        let settings = crate::dof::Settings {
            f_number: 1.4,
            ..Default::default()
        };
        true_lens::whole(crate::dof::lens(&settings, at, crate::dof::View::window(0.9, 900), false), 64.0)
    }

    /// As many pictures as the lens asked for when its picture began: one more or less, as
    /// the focus trembles, made it again for ever.
    #[test]
    fn a_count_that_trembles_lets_the_picture_rest() {
        let (mut v, start) = (view(), Instant::now());
        let mut points = 0;
        for k in 0..600 {
            let now = start + Duration::from_millis(k * 16);
            let asked = ViewInput {
                count: 60 + (k % 2) as u32,
                ..input(now)
            };
            let step = v.next(sight(0.0), focused(3.0), asked);
            points += usize::from(step.is_some_and(|s| s.point.is_some()));
            v.told(true, step.map(|s| (s.id, true)), false, now);
        }
        assert_eq!(points, 32 + 60);
    }

    #[test]
    fn what_was_in_the_way_is_forgotten_with_the_lens() {
        let mut v = view();
        v.room = Some((1, 0.4));
        v.off();
        assert!(v.room.is_none());
    }

    /// The focus on what is under the pointer, read from pictures each a hair off.
    #[test]
    fn a_focus_that_trembles_lets_the_picture_be_made() {
        let (mut v, start) = (view(), Instant::now());
        let mut points = 0;
        for k in 0..60 {
            let now = start + Duration::from_millis(k * 16);
            let at = 3.0 + 0.004 * (k as f32 * 1.7).sin();
            let step = v.next(sight(0.0), focused(at), input(now));
            points += usize::from(step.is_some_and(|s| s.point.is_some()));
            v.told(true, step.map(|s| (s.id, true)), false, now);
        }
        assert_eq!(points, 32);
        assert!(v.plan.rests(32));
        // focused elsewhere, it is another
        let now = start + Duration::from_secs(2);
        assert_eq!(v.next(sight(0.0), focused(3.4), input(now)), None);
    }

    fn input(now: Instant) -> ViewInput {
        ViewInput {
            key: 0,
            count: 32,
            loading: false,
            frozen: true,
            now,
        }
    }

    /// A frame at rest: its step, told back as the renderer would.
    fn frame(v: &mut LensView, x: f32, now: Instant, built: bool, changed: bool) -> Option<Step> {
        let step = v.next(sight(x), focused(3.0), input(now));
        v.told(built, step.map(|s| (s.id, true)), changed, now);
        step
    }

    #[test]
    fn a_frame_left_out_is_asked_again() {
        let (mut v, now) = (view(), Instant::now());
        frame(&mut v, 0.0, now, true, false);
        let first = frame(&mut v, 0.0, now, false, false);
        assert_eq!(first.and_then(|s| s.point), Some((0, 32)));
        assert_eq!(frame(&mut v, 0.0, now, true, false), first);
        assert_eq!(frame(&mut v, 0.0, now, true, false).and_then(|s| s.point), Some((1, 32)));
    }

    #[test]
    fn another_sight_is_another_picture() {
        let (mut v, start) = (view(), Instant::now());
        let at = |k: u32| start + Duration::from_millis(u64::from(k) * 16);
        for k in 0..60 {
            frame(&mut v, 0.0, at(k), true, false);
        }
        assert!(v.plan.rests(32));
        assert_eq!(frame(&mut v, 0.5, at(60), true, false), None, "it moves");
        // what comes with a frame is for the picture after this one
        for k in 61..120 {
            frame(&mut v, 0.5, at(k), true, false);
        }
        assert!(v.plan.rests(32));
        frame(&mut v, 0.5, at(200), true, true);
        assert!(frame(&mut v, 0.5, at(201), true, false).and_then(|s| s.point).is_some());
    }

    #[test]
    fn a_full_video_memory_leaves_the_quick_blur_for_a_while() {
        let (mut v, now) = (view(), Instant::now());
        let mut given_up = 0;
        for _ in 0..20 {
            let step = v.next(sight(0.0), focused(3.0), input(now));
            let refused = step.map(|s| (s.id, s.point.is_none()));
            given_up += u32::from(v.told(true, refused, false, now));
        }
        assert_eq!(given_up, 1, "said once");
        assert_eq!(v.next(sight(0.0), focused(3.0), input(now + Duration::from_secs(5))), None);
        assert!(
            v.next(sight(0.0), focused(3.0), input(now + POOR + Duration::from_secs(1)))
                .is_some()
        );
    }
}

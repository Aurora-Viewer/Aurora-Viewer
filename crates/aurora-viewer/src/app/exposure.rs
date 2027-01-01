//! A light painting in a photo (`snapshot::painting`, AV-5525): each part of the
//! photo is drawn several times, with a few of the painted lamps at a time,
//! and the renderer adds their light up (`snapshot::sum_plan::PhotoSum`). Or a
//! strobe (`snapshot::strobe`, AV-5562): each part is drawn without the avatars
//! recorded, then once with each of their poses. `app::snapshot` asks the frames
//! one after the other; the world waits from the first to the last. Aurora's own.

use super::painting::PaintedFrame;
use super::snapshot::Purpose;
use super::strobe::Tripod;
use crate::snapshot::ContextPass;
use crate::snapshot::painting::lamps::Lamp;
use crate::snapshot::placed_lights::Space;
use crate::snapshot::strobe::Recording;
use crate::snapshot::strobe::plan::{Figures, PhotoStrobe, Pose};
use crate::snapshot::sum_plan::PhotoSum;
use crate::snapshot::true_lens::{Held, PhotoLens, Step};
use aurora_render::{LensShown, PictureSum, StrobeFrame, StrobeShown, StrobeStep, StrobeStyle, SumShown, SumStep, TrailSegment};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// What tells a photo's sum from the view's (`PictureSum::id`).
const PHOTO: u64 = 1 << 63;
/// How long a photo waits for the view to be whole: its indirect light is read
/// from the view, where a few lamps may still stand for all of them.
const LIGHT_WAIT: Duration = Duration::from_secs(5);
/// The window is drawn this often meanwhile, for the progress to show: between
/// two parts, and within one, where its targets are made again for it.
const BETWEEN_PARTS: Duration = Duration::from_millis(250);
const WITHIN_A_PART: Duration = Duration::from_secs(1);

/// Bytes of video memory a pixel of a photo takes for its painting: the sum's,
/// and the trail's image.
pub(super) const BYTES: u64 = aurora_render::SUM_BYTES + 8;

/// Whether a photo for `purpose` has the painting: not one drawn again and
/// again, nor an outfit's picture.
pub(super) fn exposed(purpose: &Purpose) -> bool {
    !purpose.quiet() && !purpose.outfit()
}

/// The painting as it was at the press.
struct Light {
    sum: PhotoSum,
    lamps: Vec<Lamp>,
    trails: Arc<[TrailSegment]>,
    /// How many lamps a frame is lit with.
    share: usize,
    /// What they are measured in.
    space: Space,
}

enum To {
    Light(Light),
    /// The recording as it was: it may be cleared before the photo is drawn.
    Poses(PhotoStrobe, StrobeStyle, Recording),
    /// The points of a true lens.
    Lens(PhotoLens),
}

/// What the photo is exposed to, and where it is.
pub(super) struct Exposure {
    to: To,
    pub tripod: Tripod,
    /// Since the press.
    pressed: Instant,
    /// The photo's first frame is asked.
    began: Option<Instant>,
    /// The window's last frame, and whether the photo's turn comes after it.
    window: Instant,
    turned: bool,
}

impl Exposure {
    /// The `job`-th photo's.
    pub fn new(job: u64, lamps: Vec<Lamp>, trails: Arc<[TrailSegment]>, share: usize, space: Space, now: Instant) -> Exposure {
        let light = Light {
            sum: PhotoSum::new(PHOTO | job, lamps.len(), share),
            lamps,
            trails,
            share,
            space,
        };
        Exposure::to(To::Light(light), now)
    }

    /// The same of the `poses` of a strobe's `recording`, the oldest first.
    pub fn strobe(job: u64, style: StrobeStyle, poses: Arc<[Pose]>, recording: Recording, now: Instant) -> Exposure {
        let strobe = PhotoStrobe::new(PHOTO | job, style, poses);
        Exposure::to(To::Poses(strobe, style, recording), now)
    }

    /// The same seen from `count` points of a true lens.
    pub fn lens(job: u64, count: u32, now: Instant) -> Exposure {
        Exposure::to(To::Lens(PhotoLens::new(PHOTO | job, count)), now)
    }

    fn to(to: To, now: Instant) -> Exposure {
        Exposure {
            to,
            tripod: Tripod::default(),
            pressed: now,
            began: None,
            window: now,
            turned: false,
        }
    }

    /// The frames each part takes, and those of the part under way that are done.
    fn frames(&self) -> (usize, usize) {
        match &self.to {
            To::Light(light) => (light.sum.frames(), light.sum.done()),
            To::Poses(strobe, ..) => (strobe.frames(), strobe.done()),
            To::Lens(lens) => lens.frames(),
        }
    }

    /// The photo can begin: the view `rests`, or takes too long to; never while the
    /// Avatar Studio `settles`, whose white reveal would be in it.
    pub fn ready(&mut self, rests: bool, settles: bool, now: Instant) -> bool {
        let waited = now.saturating_duration_since(self.pressed) >= LIGHT_WAIT;
        // (nor is there a light of the view to wait for with a lens: each of its
        // pictures has a few rays of its own)
        let alone = match &self.to {
            To::Light(light) => light.lamps.is_empty(),
            To::Poses(..) => false,
            To::Lens(_) => true,
        };
        if self.began.is_none() && !settles && (rests || waited || alone) {
            self.began = Some(now);
            self.window = now;
        }
        self.began.is_some()
    }

    pub fn began(&self) -> bool {
        self.began.is_some()
    }

    /// The photo's next frame, and how many it has: the whole photo's small
    /// one, if it has one, then those of each part.
    pub fn count(&self, context: ContextPass, next: usize, tiles: usize) -> (usize, usize) {
        let (part, parts) = context.part(next, tiles);
        let small = parts - tiles;
        let (each, done) = self.frames();
        let frame = if part < small { part } else { small + next * each + done };
        (frame, small + tiles * each)
    }

    /// The seconds left once `frame` of `count` frames are done; None before
    /// there is an idea of it.
    pub fn left(&self, (frame, count): (usize, usize), now: Instant) -> Option<f32> {
        let gone = now.saturating_duration_since(self.began?).as_secs_f32();
        (frame >= 2).then(|| gone / frame as f32 * (count - frame) as f32)
    }

    /// The window's turn, between two frames of the photo.
    pub fn window_due(&mut self, now: Instant) -> bool {
        let every = if self.begins() { BETWEEN_PARTS } else { WITHIN_A_PART };
        // (one frame, however long it took: with slow ones it would be due for ever)
        self.turned = !self.turned && now.saturating_duration_since(self.window) >= every;
        if self.turned {
            self.window = now;
        }
        self.turned
    }

    /// What the part's next frame draws of the painting, or of the strobe;
    /// `beam`: the slot of a torch's round beam.
    pub fn frame(&self, beam: u32) -> PaintedFrame {
        let light = match &self.to {
            To::Light(light) => light,
            To::Poses(strobe, ..) => return PaintedFrame::of_strobe(strobe.step().0),
            To::Lens(lens) => return PaintedFrame::of_lens(lens.step()),
        };
        let (sum, lamps, _) = light.sum.step();
        PaintedFrame::of_sum(sum, &light.lamps, lamps, light.share, &light.space, beam, &light.trails)
    }

    /// What the avatars recorded look like in the part's next frame; None
    /// without a strobe.
    pub fn figures(&self) -> Option<Figures> {
        match &self.to {
            To::Light(_) | To::Lens(_) => None,
            To::Poses(strobe, ..) => Some(strobe.step().1),
        }
    }

    /// The recording these are moments of.
    pub fn recording(&self) -> Option<&Recording> {
        match &self.to {
            To::Light(_) | To::Lens(_) => None,
            To::Poses(.., recording) => Some(recording),
        }
    }

    /// It is seen through a true lens.
    pub fn through_lens(&self) -> bool {
        self.pictures().is_some()
    }

    /// That lens, as it was at the photo's first point; None without one.
    pub fn held(&mut self) -> Option<&mut Option<Held>> {
        match &mut self.to {
            To::Lens(lens) => Some(&mut lens.held),
            To::Light(_) | To::Poses(..) => None,
        }
    }

    /// The renderer had no room for the picture `id`.
    pub fn refused(&mut self, id: u64) {
        if let To::Lens(lens) = &mut self.to {
            lens.refused(id);
        }
    }

    /// How many pictures each part takes through that lens.
    pub fn pictures(&self) -> Option<u32> {
        match &self.to {
            To::Lens(lens) => Some(lens.frames().0 as u32),
            To::Light(_) | To::Poses(..) => None,
        }
    }

    pub fn torches(&self) -> bool {
        matches!(&self.to, To::Light(light) if light.lamps.iter().any(|l| l.torch))
    }

    /// The part's next frame is its first.
    pub fn begins(&self) -> bool {
        self.frames().1 == 0
    }

    /// Another frame of the part follows its next one.
    pub fn more(&self) -> bool {
        let (each, done) = self.frames();
        done + 1 < each
    }

    /// The part's frame is drawn, the last one or not.
    pub fn drawn(&mut self) {
        match &mut self.to {
            To::Light(light) => {
                light.sum.advance();
            }
            To::Poses(strobe, ..) => strobe.advance(),
            To::Lens(lens) => lens.advance(),
        }
    }

    /// Within a part, from the first of the frames compared on: nothing may
    /// change, not even in the window's frames between.
    pub fn holds(&self) -> bool {
        let first = match &self.to {
            To::Light(_) => 1,
            To::Poses(..) | To::Lens(_) => 0,
        };
        self.frames().1 > first
    }

    /// The part is to draw again.
    pub fn restart(&mut self) {
        match &mut self.to {
            To::Light(light) => light.sum.restart(),
            To::Poses(strobe, ..) => strobe.restart(),
            To::Lens(lens) => lens.restart(),
        }
    }

    /// The frame of a strobe that joins nothing.
    fn beside(style: StrobeStyle, shown: StrobeShown) -> PaintedFrame {
        PaintedFrame::of_strobe(StrobeFrame {
            id: 0,
            step: StrobeStep::Over,
            shown,
            style,
            nth: 0,
            quick: false,
        })
    }

    /// The frame of a lens that is none of its points.
    fn beside_lens(shown: LensShown) -> PaintedFrame {
        PaintedFrame::of_lens(Step { id: 0, shown, point: None })
    }

    /// The frame of the whole photo drawn small: the sums are let be.
    pub fn small(&self) -> PaintedFrame {
        if self.through_lens() {
            return Self::beside_lens(LensShown::Nothing);
        }
        if let To::Poses(_, style, _) = &self.to {
            return Self::beside(*style, StrobeShown::Nothing);
        }
        PaintedFrame {
            sum: Some(PictureSum {
                id: 0,
                step: SumStep::Over,
                shown: SumShown::Nothing,
                nth: 0,
            }),
            ..Default::default()
        }
    }

    /// The window's frame between two of the photo's: the picture it had.
    pub fn view(&self) -> PaintedFrame {
        let light = match &self.to {
            To::Light(light) => light,
            To::Poses(_, style, _) => return Self::beside(*style, StrobeShown::Kept),
            To::Lens(_) => return Self::beside_lens(LensShown::Kept),
        };
        PaintedFrame {
            sum: Some(PictureSum {
                id: 0,
                step: SumStep::Over,
                shown: SumShown::Kept,
                nth: 0,
            }),
            trails: light.trails.clone(),
            ..Default::default()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::snapshot::Hold;
    use crate::snapshot::painting::lamps::{self, SHARE};
    use crate::snapshot::strobe::Moment;
    use glam::{DVec3, Vec3};

    fn exposure(lamps: usize) -> Exposure {
        let lamp = |k: usize| Lamp {
            at: DVec3::new(256_128.0 + k as f64 * 0.05, 256_128.0, 25.0),
            aim: DVec3::new(256_128.0, 256_130.0, 25.0),
            color: Vec3::splat(0.05),
            reach: 5.0,
            torch: false,
        };
        let trails = Arc::from([TrailSegment {
            a: Vec3::ZERO,
            b: Vec3::X,
            width: 0.02,
            color: Vec3::ONE,
        }]);
        let origin = (256_000, 256_000);
        Exposure::new(
            3,
            (0..lamps).map(lamp).collect(),
            trails,
            SHARE,
            Space::World { origin },
            Instant::now(),
        )
    }

    /// Every frame of a photo of `tiles` parts, with what `each` sees of it.
    fn shoot(
        e: &mut Exposure,
        mut context: ContextPass,
        tiles: usize,
        mut each: impl FnMut(&Exposure, (usize, usize), Option<PaintedFrame>),
    ) {
        if let ContextPass::Pending(_) = context {
            each(e, e.count(context, 0, tiles), None);
            context = ContextPass::Drawn;
        }
        for next in 0..tiles {
            loop {
                let more = e.more();
                each(e, e.count(context, next, tiles), Some(e.frame(0)));
                e.drawn();
                if !more {
                    break;
                }
            }
        }
    }

    #[test]
    fn a_painted_photo_counts_its_frames() {
        // 60 lamps, 8 at a time: the scene, the base and 8 more
        for (context, tiles, frames) in [
            (ContextPass::Pending((64, 64)), 15, 151),
            (ContextPass::None, 15, 150),
            (ContextPass::None, 1, 10),
        ] {
            let mut seen = Vec::new();
            shoot(&mut exposure(60), context, tiles, |_, count, _| seen.push(count));
            assert_eq!(seen, (0..frames).map(|k| (k, frames)).collect::<Vec<_>>());
        }
        // a trail alone takes no more frames than a photo without it
        let mut seen = Vec::new();
        shoot(&mut exposure(0), ContextPass::None, 2, |_, count, _| seen.push(count));
        assert_eq!(seen, [(0, 2), (1, 2)]);
    }

    #[test]
    fn each_part_has_all_of_the_light() {
        let mut parts = Vec::new();
        shoot(&mut exposure(60), ContextPass::None, 2, |_, _, frame| {
            let f = frame.expect("a part's");
            let sum = f.sum.expect("a sum's");
            assert_eq!(sum.id, PHOTO | 3, "no sum of the view has it");
            if sum.step == SumStep::Scene {
                parts.push((0.0, None));
            }
            let light: f32 = f.lights.iter().map(|l| l.light.color.x).sum();
            let part = parts.last_mut().expect("the scene comes first");
            part.0 += light;
            part.1 = Some(sum.shown);
            assert_eq!(f.lights.len(), if sum.step.plain() { SHARE } else { 0 });
        });
        assert_eq!(parts.len(), 2);
        let To::Light(Light { lamps, .. }) = exposure(1).to else {
            unreachable!("a painting")
        };
        let one = lamps[0];
        let one: f32 = lamps::frame_light(
            &one,
            0,
            &Space::World {
                origin: (256_000, 256_000),
            },
            0,
        )
        .light
        .color
        .x;
        for (light, shown) in parts {
            assert!((light - one * 60.0).abs() < 1e-3 * light, "{light}, {one} each");
            assert_eq!(shown, Some(SumShown::Final));
        }
    }

    /// Nothing moves from the photo's first frame to its last: the frames are
    /// compared, and what moved would be left on it as a ghost.
    #[test]
    fn the_world_waits_from_the_first_frame_to_the_last() {
        let start = Instant::now();
        let mut kept = None;
        let mut frames = 0;
        shoot(&mut exposure(20), ContextPass::Pending((64, 64)), 2, |_, (frame, count), _| {
            let now = Hold {
                at: start + Duration::from_millis(100 * frame as u64),
                clock: frame as f32,
                later: false,
            };
            let hold = Hold::for_part(count, frame, &mut kept, now).expect("held");
            assert_eq!((hold.at, hold.clock), (start, 0.0));
            assert_eq!(hold.later, frame > 0);
            frames += 1;
        });
        assert_eq!(frames, 11);
        // in one part too
        let mut e = exposure(20);
        e.drawn();
        let (frame, count) = e.count(ContextPass::None, 0, 1);
        assert!(count > 1 && frame == 1);
    }

    /// The window has its frames within a long part: a video, a texture or a
    /// reflection that came with one would be added by each frame after it.
    #[test]
    fn nothing_comes_within_a_part() {
        let mut e = exposure(20);
        let held: Vec<bool> = (0..10)
            .map(|_| {
                let held = e.holds();
                e.drawn();
                held
            })
            .collect();
        // the scene, the base, and three more, twice
        let part = [false, false, true, true, true];
        assert_eq!(held, [part, part].concat());
        assert!(!exposure(0).holds());
    }

    /// The video memory refused a frame of the sum: smaller parts, each from
    /// its first frame.
    #[test]
    fn a_sum_refused_plans_the_photo_again() {
        let mut e = exposure(60);
        (0..9).for_each(|_| e.drawn());
        assert!(!e.more(), "the last frame, which says what is missing");
        e.restart();
        assert_eq!(e.count(ContextPass::None, 0, 4), (0, 40));
        assert_eq!(e.frame(0).sum.map(|s| s.step), Some(SumStep::Scene));
    }

    /// Five poses.
    fn strobe() -> Exposure {
        let poses = (0..5).map(|k| Pose {
            moment: k * 10,
            strength: 1.0,
        });
        let mut recording = Recording::new(&[uuid::Uuid::from_u128(1)]);
        for k in 0..=40 {
            recording.add(Moment {
                at: Duration::from_millis(k * 40),
                figures: Vec::new(),
            });
        }
        Exposure::strobe(4, StrobeStyle::Solid, poses.collect(), recording, Instant::now())
    }

    /// Every part of the photo has the scene without the avatars, then each pose,
    /// and is read back after the last one.
    #[test]
    fn each_part_of_a_strobe_has_every_pose() {
        let mut seen = Vec::new();
        let mut parts = Vec::new();
        shoot(&mut strobe(), ContextPass::Pending((64, 64)), 15, |e, count, frame| {
            seen.push(count);
            let Some(frame) = frame else {
                let small = e.small();
                assert_eq!(
                    small.strobe.map(|s| (s.step, s.shown)),
                    Some((StrobeStep::Over, StrobeShown::Nothing))
                );
                return;
            };
            let strobe = frame.strobe.expect("a strobe's");
            assert!(frame.steady && frame.sum.is_none() && frame.lights.is_empty());
            assert_eq!(strobe.id, PHOTO | 4, "no picture of the view has it");
            assert_eq!(e.more(), strobe.shown == StrobeShown::Nothing);
            parts.push(e.figures().expect("a strobe's"));
        });
        assert_eq!(
            seen,
            (0..91).map(|k| (k, 91)).collect::<Vec<_>>(),
            "6 frames a part, and the small one"
        );
        let part = [
            Figures::Gone,
            Figures::At(0),
            Figures::At(10),
            Figures::At(20),
            Figures::At(30),
            Figures::At(40),
        ];
        assert_eq!(parts, part.repeat(15));
        assert_eq!(exposure(3).figures(), None);
    }

    /// The recording cleared, or another one begun, while the photo is drawn: it
    /// has the poses there were at the press.
    #[test]
    fn a_photo_keeps_the_recording_it_was_taken_of() {
        let e = strobe();
        let recording = e.recording().expect("a strobe's");
        assert_eq!(recording.subjects()[..], [uuid::Uuid::from_u128(1)]);
        assert_eq!(recording.moments().len(), 41);
        assert!(exposure(3).recording().is_none());
    }

    /// Between two of its frames the window shows the picture it had, and nothing
    /// of the scene may come from the first of a part to its last.
    #[test]
    fn a_strobes_scene_waits_for_every_pose() {
        let mut e = strobe();
        let held: Vec<bool> = (0..12)
            .map(|_| {
                let held = e.holds();
                e.drawn();
                held
            })
            .collect();
        let part = [false, true, true, true, true, true];
        assert_eq!(held, [part, part].concat());
        let window = e.view().strobe.expect("a strobe's");
        assert_eq!((window.step, window.shown), (StrobeStep::Over, StrobeShown::Kept));
        // refused by the video memory: each part from its first frame
        (0..3).for_each(|_| e.drawn());
        e.restart();
        assert_eq!((e.count(ContextPass::None, 0, 4), e.figures()), ((0, 24), Some(Figures::Gone)));
        assert!(
            !e.ready(false, false, e.pressed),
            "it waits for the view's light as a painting does"
        );
        assert!(e.ready(true, false, e.pressed));
    }

    /// Every part of the photo is seen from every point, then read back; between two of
    /// its frames the window shows the picture it had, of a world that waits.
    #[test]
    fn each_part_is_seen_from_every_point_of_the_lens() {
        let lens = || Exposure::lens(6, 32, Instant::now());
        let mut seen = Vec::new();
        shoot(&mut lens(), ContextPass::Pending((64, 64)), 3, |e, count, frame| {
            assert_eq!(count.1, 1 + 3 * 32);
            assert!(e.figures().is_none() && e.recording().is_none() && !e.torches());
            let Some(frame) = frame else {
                let small = e.small().lens.expect("a lens's");
                assert_eq!((small.shown, small.point), (LensShown::Nothing, None));
                return;
            };
            let step = frame.lens.expect("a lens's");
            assert!(frame.steady && frame.sum.is_none() && frame.strobe.is_none() && frame.lights.is_empty());
            assert_eq!(step.id, PHOTO | 6, "no picture of the view has it");
            assert_eq!(e.more(), step.shown == LensShown::Nothing);
            seen.push(step.point.expect("a point"));
        });
        let part: Vec<(u32, u32)> = (0..32).map(|k| (k, 32)).collect();
        assert_eq!(seen, part.repeat(3));
        let mut e = lens();
        assert!(e.ready(false, false, e.pressed), "at once");
        assert!(!e.holds());
        e.drawn();
        assert!(e.holds());
        let window = e.view().lens.expect("a lens's");
        assert_eq!((window.shown, window.point), (LensShown::Kept, None));
        e.restart();
        assert_eq!(e.count(ContextPass::None, 0, 1), (0, 32));
    }

    #[test]
    fn a_quick_photo_shows_no_painting() {
        assert!(!exposed(&Purpose::Preview));
        assert!(!exposed(&Purpose::Portrait { preview: true }));
        assert!(!exposed(&Purpose::Portrait { preview: false }));
        assert!(exposed(&Purpose::Save(None)) && exposed(&Purpose::Profile) && exposed(&Purpose::Hold));
    }

    #[test]
    fn a_photo_waits_for_the_light_of_the_view() {
        let mut e = exposure(60);
        let t = e.pressed;
        assert!(!e.ready(false, false, t + Duration::from_secs(1)));
        assert!(e.ready(true, false, t + Duration::from_secs(2)));
        assert!(e.ready(false, false, t + Duration::from_secs(3)), "it began");
        let mut e = exposure(60);
        assert!(e.ready(false, false, t + LIGHT_WAIT + Duration::from_secs(1)), "nor for ever");
        assert!(exposure(0).ready(false, false, Instant::now()), "with no light to wait for");
    }

    /// The Avatar Studio opens in white: a photo pressed then waits for its stage, one
    /// that waits for no light too.
    #[test]
    fn no_photo_begins_while_the_studio_settles() {
        let t = Instant::now();
        for mut e in [exposure(60), exposure(0), Exposure::lens(1, 32, t)] {
            assert!(!e.ready(true, true, t));
            assert!(!e.ready(false, true, t + LIGHT_WAIT + Duration::from_secs(1)));
            assert!(e.ready(true, false, t + Duration::from_secs(1)));
            assert!(e.ready(true, true, t + Duration::from_secs(2)), "it began");
        }
    }

    /// With frames as long as the time between two of the window's, the photo has its
    /// own after each: it waited for ever.
    #[test]
    fn a_slow_window_does_not_hold_the_photo() {
        for slow in [BETWEEN_PARTS, WITHIN_A_PART * 3] {
            let mut e = exposure(60);
            let mut now = e.window;
            let mut turns = Vec::new();
            for _ in 0..8 {
                now += slow;
                turns.push(e.window_due(now));
            }
            assert_eq!(turns, [true, false, true, false, true, false, true, false], "{slow:?}");
        }
    }

    #[test]
    fn the_window_is_drawn_meanwhile() {
        let mut e = exposure(60);
        let t = e.window;
        assert!(!e.window_due(t + BETWEEN_PARTS / 2));
        assert!(e.window_due(t + BETWEEN_PARTS));
        assert!(!e.window_due(t + BETWEEN_PARTS), "one frame");
        e.drawn();
        assert!(!e.window_due(t + BETWEEN_PARTS * 2), "seldom within a part");
        assert!(e.window_due(t + BETWEEN_PARTS + WITHIN_A_PART));
        assert_eq!(e.view().sum.map(|s| s.shown), Some(SumShown::Kept));
        // and says how long it will be
        e.ready(true, false, t);
        assert_eq!(e.left((1, 10), t + Duration::from_secs(1)), None);
        let left = e.left((4, 10), t + Duration::from_secs(2)).expect("an idea of it");
        assert!((left - 3.0).abs() < 1e-3, "{left}");
    }
}

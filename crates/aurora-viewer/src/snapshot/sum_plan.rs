//! What each frame of a light painting draws (`painting`, AV-5525): the scene
//! first, as good as any other frame, then the same scene drawn plainly, without
//! and with a few of the lamps at a time, whose light the renderer adds up
//! (aurora-render's picture_sum.rs). The view does it behind the picture it
//! shows, the photo over frames of its own. Pure: `app::painting` and
//! `app::snapshot` say what there is to draw and follow what is said here.
//! Aurora's own.

use aurora_render::{PictureSum, SumShown, SumStep};
use std::ops::Range;
use std::time::{Duration, Instant};

/// How long the camera rests before the light is added up again: until then a
/// few lamps stand for all of them.
const SETTLE: Duration = Duration::from_millis(150);
/// A scene that still loads is drawn again this often at most.
const AGAIN: Duration = Duration::from_secs(1);
/// After plain frames, the view's own take this many to gather what they keep
/// from one to the next again (the anti-aliasing, the traced light): the last
/// picture shows meanwhile, of a world that holds still.
const WARM: u32 = 24;

/// The view's frame, for [`ViewSum::next`].
#[derive(Debug, Clone, Copy)]
pub struct ViewInput {
    /// Another number when the picture is another one: the camera, its size,
    /// the scene's own light.
    pub key: u64,
    /// Another number when lamps already drawn are no longer right
    /// (`Painting::revision`).
    pub revision: u64,
    pub lamps: usize,
    /// How many of them a frame is lit with at most, one at least.
    pub share: usize,
    /// Something of the scene is still coming.
    pub loading: bool,
    /// The world holds still.
    pub frozen: bool,
    pub now: Instant,
}

/// What the view's frame is.
#[derive(Debug, Clone, PartialEq)]
pub enum ViewStep {
    /// Nothing to add: a frame like any other.
    Off,
    /// The world moves: the trails alone, their light comes back with the
    /// freeze.
    Dark,
    /// Lit with a few lamps that stand for all of them.
    Merged,
    /// Lit with these lamps, and taken as `sum` says.
    Draw { sum: PictureSum, lamps: Range<usize> },
}

/// A sum under way, or whole.
#[derive(Debug, Clone)]
struct Sum {
    revision: u64,
    share: usize,
    /// The lamps in it, the first ones.
    done: usize,
    /// The frames that added them.
    adds: u32,
    since: Instant,
    /// It is made behind the last picture, which shows until it is whole.
    behind: bool,
    /// Something of the scene came since its first frame.
    stale: bool,
    /// It has been shown over the scene of now.
    rested: bool,
}

/// The light of the view, added up over its frames.
#[derive(Debug, Clone, Default)]
pub struct ViewSum {
    /// The number of the last sum begun.
    id: u64,
    sum: Option<Sum>,
    /// The picture's key, and when it last became another.
    key: Option<u64>,
    moved: Option<Instant>,
    /// The scene kept is this one, without the painting's light.
    scene: bool,
    /// The picture shown has that light, which must not go out while the next
    /// one is made.
    lit: bool,
    /// Frames of the view left before its own is as good as before.
    warm: u32,
    /// The last frame was one of those that are compared: the next can be
    /// compared with the same base.
    plain: bool,
}

impl ViewSum {
    pub fn next(&mut self, i: &ViewInput) -> ViewStep {
        let plain = std::mem::take(&mut self.plain);
        if self.key != Some(i.key) {
            // (the first one is no move: there was no picture before it)
            self.moved = self.key.is_some().then_some(i.now);
            self.key = Some(i.key);
            self.sum = None;
            self.scene = false;
        }
        if i.lamps == 0 || !i.frozen {
            self.lost();
            return if i.lamps == 0 { ViewStep::Off } else { ViewStep::Dark };
        }
        let share = i.share.max(1);
        let begins = match &mut self.sum {
            None => {
                if self.moved.is_some_and(|at| i.now.saturating_duration_since(at) < SETTLE) {
                    self.lit = true;
                    return ViewStep::Merged;
                }
                if !self.scene && !self.lit {
                    self.scene = true;
                    return self.draw(SumStep::Scene, SumShown::Frame, 0..0);
                }
                true
            }
            Some(s) => {
                s.stale |= i.loading;
                let wrong = s.revision != i.revision || s.share != share || s.done > i.lamps;
                // (what comes is waited for until the sum has been shown:
                // begun again each time, it never would be)
                wrong || (s.rested && s.stale && i.now.saturating_duration_since(s.since) >= AGAIN)
            }
        };
        if begins {
            self.id += 1;
            self.sum = Some(Sum {
                revision: i.revision,
                share,
                done: 0,
                adds: 0,
                since: i.now,
                behind: self.lit,
                stale: false,
                rested: false,
            });
            return self.draw(SumStep::Base, SumShown::Kept, 0..0);
        }
        let Some(s) = &mut self.sum else {
            return ViewStep::Off;
        };
        if s.done < i.lamps && !plain {
            // (ordinary frames came since the last base, a second of them or
            // an hour: what the scene has more by now is not the painting's)
            s.rested = false;
            return self.draw(SumStep::Rebase, SumShown::Kept, 0..0);
        }
        if s.done < i.lamps {
            let lamps = s.done..(s.done + share).min(i.lamps);
            s.done = lamps.end;
            s.adds += 1;
            s.rested = false;
            self.warm = WARM;
            // (over the scene kept, if it is this one)
            s.behind = !self.scene || s.behind && lamps.end < i.lamps;
            let shown = if s.behind { SumShown::Kept } else { SumShown::Sum };
            self.lit |= !s.behind;
            return self.draw(SumStep::Add, shown, lamps);
        }
        if self.warm > 0 {
            self.warm -= 1;
            return self.draw(SumStep::Over, SumShown::Kept, 0..0);
        }
        (s.behind, s.rested) = (false, true);
        (self.scene, self.lit) = (true, true);
        self.draw(SumStep::Scene, SumShown::Sum, 0..0)
    }

    fn draw(&mut self, step: SumStep, shown: SumShown, lamps: Range<usize>) -> ViewStep {
        self.plain = step.plain();
        let nth = self.sum.as_ref().map_or(0, |s| s.adds);
        let sum = PictureSum {
            id: self.id,
            step,
            shown,
            nth,
        };
        ViewStep::Draw { sum, lamps }
    }

    /// The whole light shows over the scene of now, and the view's frames are
    /// as good as any: a photo can start from here.
    pub fn rests(&self) -> bool {
        self.sum.as_ref().is_some_and(|s| s.rested) && self.warm == 0
    }

    /// A photo made its own sum in the renderer: the view's is to make again,
    /// behind the picture it shows.
    pub fn taken(&mut self) {
        self.sum = None;
        self.scene = false;
    }

    /// The sum under way: what is said of another one is old news.
    pub fn under_way(&self) -> Option<u64> {
        self.sum.as_ref().map(|_| self.id)
    }

    /// The renderer has let the sum go (a lost device, a full video memory).
    pub fn lost(&mut self) {
        self.taken();
        self.lit = false;
    }
}

/// The frames of a photo, for each of its parts.
#[derive(Debug, Clone, PartialEq)]
pub struct PhotoSum {
    id: u64,
    lamps: usize,
    share: usize,
    /// The frames of the part that are done.
    done: usize,
}

impl PhotoSum {
    pub fn new(id: u64, lamps: usize, share: usize) -> PhotoSum {
        PhotoSum {
            id,
            lamps,
            share: share.max(1),
            done: 0,
        }
    }

    /// How many frames a part takes.
    pub fn frames(&self) -> usize {
        if self.lamps == 0 {
            // (the trail alone)
            return 1;
        }
        2 + self.lamps.div_ceil(self.share)
    }

    /// How many of them are done.
    pub fn done(&self) -> usize {
        self.done
    }

    /// The part's next frame, the lamps that light it, and whether another one
    /// follows.
    pub fn step(&self) -> (PictureSum, Range<usize>, bool) {
        let more = self.done + 1 < self.frames();
        let (step, lamps) = match self.done {
            0 if self.lamps == 0 => (SumStep::Over, 0..0),
            0 => (SumStep::Scene, 0..0),
            1 => (SumStep::Base, 0..0),
            k => (SumStep::Add, (k - 2) * self.share..((k - 1) * self.share).min(self.lamps)),
        };
        let shown = match step {
            SumStep::Over => SumShown::Frame,
            _ if more => SumShown::Nothing,
            _ => SumShown::Final,
        };
        // (past the scene and the base)
        let nth = self.done.saturating_sub(1) as u32;
        let sum = PictureSum {
            id: self.id,
            step,
            shown,
            nth,
        };
        (sum, lamps, more)
    }

    /// The frame is drawn. True when the part is: the next one starts over.
    pub fn advance(&mut self) -> bool {
        self.done += 1;
        let whole = self.done == self.frames();
        if whole {
            self.done = 0;
        }
        whole
    }

    /// The part is drawn again from its first frame.
    pub fn restart(&mut self) {
        self.done = 0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FRAME: Duration = Duration::from_nanos(16_666_667);

    /// A view at 60 frames a second.
    struct View {
        sum: ViewSum,
        i: ViewInput,
    }

    impl View {
        fn new(lamps: usize) -> View {
            View {
                sum: ViewSum::default(),
                i: ViewInput {
                    key: 1,
                    revision: 1,
                    lamps,
                    share: 8,
                    loading: false,
                    frozen: true,
                    now: Instant::now(),
                },
            }
        }

        fn frame(&mut self) -> ViewStep {
            self.i.now += FRAME;
            self.sum.next(&self.i)
        }

        /// The next frame, which adds to the sum or shows it.
        fn drawn(&mut self) -> (PictureSum, Range<usize>) {
            match self.frame() {
                ViewStep::Draw { sum, lamps } => (sum, lamps),
                other => panic!("{other:?}"),
            }
        }

        /// Frames until the sum rests, and what was shown before: the view's
        /// frames warm up in the end, behind the picture.
        fn settle(&mut self) -> Vec<(SumStep, SumShown, Range<usize>)> {
            let mut frames = Vec::new();
            let mut warm = 0;
            for _ in 0..200 {
                let (sum, lamps) = self.drawn();
                match (sum.step, sum.shown) {
                    (SumStep::Scene, SumShown::Sum) => {
                        assert_eq!(lamps, 0..0);
                        assert!(warm == WARM || frames.is_empty(), "{warm}");
                        assert!(self.sum.rests());
                        return frames;
                    }
                    (SumStep::Over, SumShown::Kept) => warm += 1,
                    _ => frames.push((sum.step, sum.shown, lamps)),
                }
                assert!(!self.sum.rests());
            }
            panic!("never rests: {frames:?}");
        }
    }

    /// The renderer counts them too, and tells the one that never came.
    #[test]
    fn the_frames_of_a_sum_are_numbered() {
        let mut v = View::new(20);
        let mut plain = Vec::new();
        for _ in 0..60 {
            let (sum, _) = v.drawn();
            match sum.step {
                SumStep::Base | SumStep::Add => plain.push(sum.nth),
                _ if plain.is_empty() => {}
                _ => assert_eq!(sum.nth, 3, "all of them show"),
            }
        }
        assert_eq!(plain, [0, 1, 2, 3]);
        // (a stroke that grows adds to it)
        v.i.lamps = 21;
        let (sum, _) = v.drawn();
        assert_eq!((sum.step, sum.nth), (SumStep::Rebase, 3), "none is added by it");
        let (sum, _) = v.drawn();
        assert_eq!((sum.step, sum.nth), (SumStep::Add, 4));
        let mut photo = PhotoSum::new(9, 20, 8);
        let numbers: Vec<(SumStep, u32)> = (0..photo.frames())
            .map(|_| {
                let (sum, ..) = photo.step();
                photo.advance();
                (sum.step, sum.nth)
            })
            .collect();
        use SumStep::{Add, Base, Scene};
        assert_eq!(numbers, [(Scene, 0), (Base, 0), (Add, 1), (Add, 2), (Add, 3)]);
    }

    #[test]
    fn a_first_stroke_shows_the_scene_then_its_light() {
        let mut v = View::new(20);
        assert_eq!(
            v.settle(),
            [
                (SumStep::Scene, SumShown::Frame, 0..0),
                (SumStep::Base, SumShown::Kept, 0..0),
                (SumStep::Add, SumShown::Sum, 0..8),
                (SumStep::Add, SumShown::Sum, 8..16),
                (SumStep::Add, SumShown::Sum, 16..20),
            ]
        );
        assert_eq!(v.settle(), [], "at rest");
    }

    #[test]
    fn nothing_painted_is_a_frame_like_any_other() {
        let mut v = View::new(0);
        assert_eq!(v.frame(), ViewStep::Off);
        v.i.lamps = 3;
        v.settle();
        v.i.lamps = 0;
        v.i.revision += 1;
        assert_eq!(v.frame(), ViewStep::Off);
        // and the next stroke begins with the scene, not an old picture
        v.i.lamps = 1;
        assert_eq!(v.settle()[0], (SumStep::Scene, SumShown::Frame, 0..0));
    }

    #[test]
    fn new_lamps_are_added_without_starting_over() {
        let mut v = View::new(5);
        v.settle();
        let id = v.drawn().0.id;
        v.i.lamps = 7;
        let (sum, lamps) = v.drawn();
        // (compared with the scene of now: a lamp may be on that was not)
        assert_eq!((sum.id, sum.step, sum.shown, lamps), (id, SumStep::Rebase, SumShown::Kept, 0..0));
        let (sum, lamps) = v.drawn();
        assert_eq!((sum.id, sum.step, sum.shown, lamps), (id, SumStep::Add, SumShown::Sum, 5..7));
        // (while the view warms up too)
        assert_eq!(v.drawn().0.step, SumStep::Over);
        v.i.lamps = 30;
        assert_eq!(v.drawn().0.step, SumStep::Rebase);
        assert!(!v.sum.rests());
        assert_eq!(v.drawn().1, 7..15);
        v.i.lamps = 31;
        assert_eq!(v.drawn().1, 15..23);
        assert_eq!(v.settle(), [(SumStep::Add, SumShown::Sum, 23..31)]);
    }

    #[test]
    fn an_edit_starts_over_behind_the_last_picture() {
        let mut v = View::new(20);
        v.settle();
        let id = v.drawn().0.id;
        v.i.revision += 1;
        v.i.lamps = 12;
        assert_eq!(
            v.settle(),
            [
                (SumStep::Base, SumShown::Kept, 0..0),
                (SumStep::Add, SumShown::Kept, 0..8),
                (SumStep::Add, SumShown::Sum, 8..12),
            ]
        );
        assert_ne!(v.drawn().0.id, id);
        // in the middle of one too
        v.i.revision += 1;
        v.drawn();
        v.i.revision += 1;
        assert_eq!(v.drawn().0.step, SumStep::Base);
        // and when fewer lamps fit in a frame
        v.settle();
        v.i.share = 3;
        assert_eq!(v.settle().len(), 1 + 4);
    }

    #[test]
    fn a_moving_camera_shows_merged_lamps_and_settles() {
        let mut v = View::new(20);
        v.settle();
        for _ in 0..30 {
            v.i.key += 1;
            assert_eq!(v.frame(), ViewStep::Merged);
        }
        let mut merged = 0;
        while v.frame() == ViewStep::Merged {
            merged += 1;
            assert!(merged < 20);
        }
        assert!((8..=10).contains(&merged), "150 ms: {merged} frames");
        // (the first frame after them was the base)
        assert_eq!(
            v.settle(),
            [
                (SumStep::Add, SumShown::Kept, 0..8),
                (SumStep::Add, SumShown::Kept, 8..16),
                (SumStep::Add, SumShown::Kept, 16..20),
            ],
            "the scene kept is seen from elsewhere: nothing is laid over it"
        );
    }

    /// Review focus 2.
    #[test]
    fn a_resize_in_the_middle_starts_over() {
        let mut v = View::new(100);
        v.drawn();
        v.drawn();
        let (sum, _) = v.drawn();
        assert_eq!(sum.step, SumStep::Add);
        v.i.key += 1;
        assert_eq!(v.frame(), ViewStep::Merged);
        v.i.now += SETTLE;
        let (again, lamps) = v.drawn();
        assert_eq!((again.step, lamps), (SumStep::Base, 0..0));
        assert_ne!(again.id, sum.id);
        assert_eq!(v.settle()[0].2, 0..8, "from the first lamp");
    }

    /// Review focus 1.
    #[test]
    fn a_place_that_loads_settles_all_the_same() {
        let mut v = View::new(480);
        v.i.loading = true;
        let (mut bases, mut rests, mut whole) = (0, 0, false);
        for k in 0..600 {
            let (sum, lamps) = v.drawn();
            bases += usize::from(sum.step == SumStep::Base);
            rests += usize::from(sum.step == SumStep::Scene && sum.shown == SumShown::Sum);
            // once it was whole, no frame shows less
            if whole {
                let less = sum.shown == SumShown::Frame || (sum.shown == SumShown::Sum && sum.step == SumStep::Add && lamps.end < 480);
                assert!(!less, "frame {k}: {sum:?} {lamps:?}");
            }
            whole |= sum.step == SumStep::Add && lamps.end == 480;
        }
        assert!(whole && (5..=10).contains(&bases), "{bases} times in 10 s");
        assert!(rests + 1 >= bases, "each shows over the scene of then: {rests} of {bases}");
        v.i.loading = false;
        let (mut frames, mut still) = (0, 0);
        while still < 90 {
            frames += 1;
            assert!(frames < 180 + 90, "within three seconds");
            still = if v.drawn().0.step == SumStep::Scene { still + 1 } else { 0 };
        }
        for _ in 0..200 {
            assert_eq!(v.drawn().0.step, SumStep::Scene, "nothing comes any more");
        }
    }

    #[test]
    fn without_the_freeze_only_the_trail_shows() {
        let mut v = View::new(20);
        v.settle();
        v.i.frozen = false;
        for _ in 0..20 {
            assert_eq!(v.frame(), ViewStep::Dark);
        }
        v.i.frozen = true;
        assert_eq!(v.settle()[0].0, SumStep::Scene, "the world has moved");
    }

    #[test]
    fn a_sum_that_was_lost_is_drawn_again() {
        let mut v = View::new(20);
        v.settle();
        v.sum.lost();
        assert!(!v.sum.rests());
        assert_eq!(v.settle()[0], (SumStep::Scene, SumShown::Frame, 0..0), "no picture is left to show");
    }

    #[test]
    fn after_a_photo_the_view_makes_its_sum_again_behind_its_picture() {
        let mut v = View::new(10);
        v.settle();
        v.sum.taken();
        assert!(!v.sum.rests());
        let frames = v.settle();
        assert_eq!(frames.len(), 3);
        assert!(frames.iter().all(|f| f.1 == SumShown::Kept), "{frames:?}");
    }

    #[test]
    fn a_photo_does_every_frame_for_every_part() {
        let mut p = PhotoSum::new(7, 60, 8);
        assert_eq!(p.frames(), 10);
        for part in 0..3 {
            let mut lit = Vec::new();
            for k in 0..10 {
                assert_eq!(p.done(), k);
                let (sum, lamps, more) = p.step();
                assert_eq!(sum.id, 7);
                let step = [SumStep::Scene, SumStep::Base, SumStep::Add][k.min(2)];
                assert_eq!(sum.step, step);
                assert_eq!(sum.shown, if k == 9 { SumShown::Final } else { SumShown::Nothing }, "{part} {k}");
                assert_eq!(more, k < 9);
                lit.extend(lamps);
                assert_eq!(p.advance(), k == 9);
            }
            assert_eq!(lit, (0..60).collect::<Vec<_>>(), "each lamp once");
        }
        p.advance();
        p.advance();
        p.restart();
        assert_eq!(p.step().0.step, SumStep::Scene);
        assert_eq!(PhotoSum::new(1, 480, 1).frames(), 482);
        assert_eq!(PhotoSum::new(1, 3, 0).frames(), 5, "one at least");
    }

    #[test]
    fn a_trail_without_light_is_one_frame() {
        let p = PhotoSum::new(7, 0, 8);
        let (sum, lamps, more) = p.step();
        assert_eq!((p.frames(), sum.step, sum.shown), (1, SumStep::Over, SumShown::Frame));
        assert!(lamps.is_empty() && !more);
    }
}

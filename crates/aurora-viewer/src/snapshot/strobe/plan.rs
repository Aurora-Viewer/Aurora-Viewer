//! Which frame draws what of a strobe (`super`, AV-5562): the scene without the
//! avatars recorded, then one frame a pose, which the renderer joins into one
//! picture (aurora-render's strobe.rs). The view makes one after the other while
//! the camera moves, behind the picture it shows, and keeps the last one at rest;
//! the photo makes one for each of its parts. Pure: `app::strobe` and
//! `app::snapshot` say what there is to draw and follow what is said here.
//! Aurora's own.

use aurora_render::{StrobeFrame, StrobeShown, StrobeStep, StrobeStyle};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// How long the camera rests before the picture is made in full again, where the
/// light of a moving one is traced with a few rays.
const SETTLE: Duration = Duration::from_millis(150);
/// A scene that still loads is drawn again this often at most.
const AGAIN: Duration = Duration::from_secs(1);

/// A pose of the picture: a moment of the recording, and how strong it is.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Pose {
    pub moment: usize,
    pub strength: f32,
}

/// What the avatars recorded look like in a frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Figures {
    /// As the world has them.
    #[default]
    Own,
    /// Not there.
    Gone,
    /// As they were at this moment of the recording.
    At(usize),
}

/// The poses a picture is made of, as they were when it was begun.
#[derive(Debug, Clone)]
struct Poses {
    id: u64,
    style: StrobeStyle,
    poses: Arc<[Pose]>,
    /// The frames that are done.
    done: usize,
    quick: bool,
}

impl Poses {
    fn frames(&self) -> usize {
        self.poses.len() + 1
    }

    /// The next frame, which shows `last` when it is the last one, else `until`.
    fn frame(&self, until: StrobeShown, last: StrobeShown) -> (StrobeFrame, Figures) {
        let (step, figures) = match self.done.checked_sub(1).and_then(|k| self.poses.get(k)) {
            None => (StrobeStep::Empty, Figures::Gone),
            Some(p) => (StrobeStep::Pose { strength: p.strength }, Figures::At(p.moment)),
        };
        let frame = StrobeFrame {
            id: self.id,
            step,
            shown: if self.done + 1 == self.frames() { last } else { until },
            style: self.style,
            nth: self.done as u32,
            quick: self.quick,
        };
        (frame, figures)
    }
}

/// The view's frame, for [`ViewStrobe::next`].
#[derive(Debug, Clone)]
pub struct ViewInput {
    /// Another number when the picture is another one: the camera, its size, the
    /// scene's light.
    pub key: u64,
    /// Another number when the poses are others, or shown another way.
    pub revision: u64,
    pub style: StrobeStyle,
    pub poses: Arc<[Pose]>,
    /// Something of the scene is still coming.
    pub loading: bool,
    /// Rays are traced: fewer of them while the picture changes.
    pub traced: bool,
    /// The card takes long to trace them all: fewer of them at rest too.
    pub slow: bool,
    /// The world holds still.
    pub frozen: bool,
    pub now: Instant,
}

/// The picture shown.
#[derive(Debug, Clone, Copy)]
struct Shown {
    key: u64,
    revision: u64,
    quick: bool,
    began: Instant,
    /// Something of the scene came since it was begun.
    stale: bool,
}

/// The pictures of the view, from a frame to the next.
#[derive(Debug, Clone, Default)]
pub struct ViewStrobe {
    /// The number of the last picture begun.
    id: u64,
    /// The one being made, and what it will be once shown.
    making: Option<(Poses, Shown)>,
    shown: Option<Shown>,
    /// The renderer has a picture to show meanwhile.
    begun: bool,
    /// What the last frame was asked for, and since when.
    asked: Option<(u64, u64)>,
    changed: Option<Instant>,
    /// Few rays are all there will be: something loads, or the card is slow.
    few: bool,
}

impl ViewStrobe {
    /// What the frame draws, and what the avatars look like in it; None: a frame
    /// like any other.
    pub fn next(&mut self, i: &ViewInput) -> Option<(StrobeFrame, Figures)> {
        let of = (i.key, i.revision);
        if self.asked != Some(of) {
            // (the first one is no change: there was no picture before it)
            self.changed = self.asked.is_some().then_some(i.now);
            self.asked = Some(of);
        }
        if i.poses.is_empty() || !i.frozen {
            self.lost();
            return None;
        }
        let own = |shown| {
            let frame = StrobeFrame {
                id: self.id,
                step: StrobeStep::Over,
                shown,
                style: i.style,
                nth: 0,
                quick: false,
            };
            Some((frame, Figures::Own))
        };
        if !self.begun {
            // (the scene without the avatars must not show while the first
            // picture is made)
            self.begun = true;
            return own(StrobeShown::Frame);
        }
        if self.making.is_none() {
            let since = |at: Instant| i.now.saturating_duration_since(at);
            self.few = i.traced && (i.loading || i.slow);
            let quick = self.few || i.traced && self.changed.is_some_and(|at| since(at) < SETTLE);
            if let Some(shown) = &mut self.shown {
                shown.stale |= i.loading;
                let old = (shown.key, shown.revision) != of;
                let better = shown.quick && !quick;
                let grown = shown.stale && since(shown.began) >= AGAIN;
                if !(old || better || grown) {
                    return own(StrobeShown::Kept);
                }
            }
            self.id += 1;
            let poses = Poses {
                id: self.id,
                style: i.style,
                poses: i.poses.clone(),
                done: 0,
                quick,
            };
            let shown = Shown {
                key: i.key,
                revision: i.revision,
                quick,
                began: i.now,
                stale: false,
            };
            self.making = Some((poses, shown));
        }
        let (poses, shown) = self.making.as_mut()?;
        shown.stale |= i.loading;
        let frame = poses.frame(StrobeShown::Kept, StrobeShown::Whole);
        poses.done += 1;
        if poses.done == poses.frames() {
            self.shown = self.making.take().map(|(_, shown)| shown);
        }
        Some(frame)
    }

    /// The next frame is one of a picture under way: it has the place of its
    /// first, whatever the camera does.
    #[cfg(test)]
    fn under_way(&self) -> bool {
        self.making.as_ref().is_some_and(|(p, _)| p.done > 0)
    }

    /// The picture shown is of now, and as good as it gets: a photo can start
    /// from here.
    pub fn rests(&self) -> bool {
        let now = |s: &Shown| (self.few || !s.quick) && self.asked == Some((s.key, s.revision));
        self.making.is_none() && self.shown.as_ref().is_some_and(now)
    }

    /// There is a picture of the poses, of now or not.
    pub fn whole(&self) -> bool {
        self.shown.is_some()
    }

    /// How many pictures were begun.
    pub fn made(&self) -> u64 {
        self.id
    }

    /// A photo made its own picture in the renderer: the one under way is to make
    /// again.
    pub fn taken(&mut self) {
        self.making = None;
    }

    /// The renderer had not all it needed for the picture `id`, a pose or the
    /// picture it was to keep: the next one starts from the world's own frame.
    /// False: that is old news.
    pub fn refused(&mut self, id: u64) -> bool {
        let of_now = id == self.id;
        if of_now {
            self.lost();
            // (what the frames drawn meanwhile say is of another one)
            self.id += 1;
        }
        of_now
    }

    /// The renderer has let the pictures go (a lost device, another size, a full
    /// video memory).
    pub fn lost(&mut self) {
        *self = ViewStrobe {
            id: self.id,
            ..Default::default()
        };
    }
}

/// The frames of a photo, for each of its parts.
#[derive(Debug, Clone)]
pub struct PhotoStrobe(Poses);

impl PhotoStrobe {
    pub fn new(id: u64, style: StrobeStyle, poses: Arc<[Pose]>) -> PhotoStrobe {
        PhotoStrobe(Poses {
            id,
            style,
            poses,
            done: 0,
            quick: false,
        })
    }

    /// How many frames a part takes.
    pub fn frames(&self) -> usize {
        self.0.frames()
    }

    /// How many of them are done.
    pub fn done(&self) -> usize {
        self.0.done
    }

    /// The part's next frame, and what the avatars look like in it.
    pub fn step(&self) -> (StrobeFrame, Figures) {
        self.0.frame(StrobeShown::Nothing, StrobeShown::Final)
    }

    /// The frame is drawn; the part's last one: the next one starts over.
    pub fn advance(&mut self) {
        self.0.done = (self.0.done + 1) % self.frames();
    }

    /// The part is drawn again from its first frame.
    pub fn restart(&mut self) {
        self.0.done = 0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use StrobeShown::{Final, Frame, Kept, Nothing, Whole};
    use StrobeStep::{Empty, Over};

    const FRAME: Duration = Duration::from_nanos(16_666_667);

    fn poses(moments: &[usize]) -> Arc<[Pose]> {
        let pose = |&moment: &usize| Pose { moment, strength: 0.5 };
        moments.iter().map(pose).collect()
    }

    /// A view at 60 frames a second.
    struct View {
        strobe: ViewStrobe,
        i: ViewInput,
    }

    impl View {
        fn new(moments: &[usize]) -> View {
            View {
                strobe: ViewStrobe::default(),
                i: ViewInput {
                    key: 1,
                    revision: 1,
                    style: StrobeStyle::Solid,
                    poses: poses(moments),
                    loading: false,
                    traced: false,
                    slow: false,
                    frozen: true,
                    now: Instant::now(),
                },
            }
        }

        fn frame(&mut self) -> (StrobeFrame, Figures) {
            self.i.now += FRAME;
            self.strobe.next(&self.i).expect("a frame of it")
        }

        /// The frames until the picture shown is of now.
        fn settle(&mut self) -> Vec<(StrobeStep, StrobeShown, u32, Figures)> {
            let mut frames = Vec::new();
            for _ in 0..200 {
                let (f, figures) = self.frame();
                if self.strobe.rests() && f.step == Over {
                    assert_eq!((f.shown, figures), (Kept, Figures::Own));
                    return frames;
                }
                frames.push((f.step, f.shown, f.nth, figures));
            }
            panic!("never rests: {frames:?}");
        }
    }

    fn pose() -> StrobeStep {
        StrobeStep::Pose { strength: 0.5 }
    }

    #[test]
    fn the_first_picture_is_made_behind_the_world() {
        let mut v = View::new(&[3, 8, 20]);
        assert_eq!(
            v.settle(),
            [
                (Over, Frame, 0, Figures::Own),
                (Empty, Kept, 0, Figures::Gone),
                (pose(), Kept, 1, Figures::At(3)),
                (pose(), Kept, 2, Figures::At(8)),
                (pose(), Whole, 3, Figures::At(20)),
            ]
        );
        assert_eq!(v.settle(), [], "at rest nothing is made");
    }

    #[test]
    fn nothing_recorded_is_a_frame_like_any_other() {
        let mut v = View::new(&[]);
        assert_eq!(v.strobe.next(&v.i), None);
        v.i.poses = poses(&[1, 2]);
        v.settle();
        // the world let go: the avatar moves again
        v.i.frozen = false;
        assert_eq!(v.strobe.next(&v.i), None);
        assert!(!v.strobe.rests());
        v.i.frozen = true;
        assert_eq!(v.settle()[0], (Over, Frame, 0, Figures::Own), "not an old picture");
    }

    /// Each picture is of one place, and they go by without a pause.
    #[test]
    fn a_moving_camera_makes_one_picture_after_the_other() {
        let mut v = View::new(&[1, 2, 3, 4, 5]);
        v.settle();
        let mut whole = 0;
        let mut ids = std::collections::BTreeSet::new();
        for _ in 0..60 {
            v.i.key += 1;
            let under_way = v.strobe.under_way();
            let (f, _) = v.frame();
            assert_eq!(under_way, f.nth > 0, "the camera is free between two pictures only");
            assert!(f.step.compared());
            ids.insert(f.id);
            whole += usize::from(f.shown == Whole);
        }
        assert_eq!((whole, ids.len()), (10, 10), "ten a second");
    }

    /// The scene without the avatars and the poses are all of the same recording,
    /// whatever the sliders do meanwhile.
    #[test]
    fn a_picture_begun_is_finished_as_it_was_begun() {
        let mut v = View::new(&[1, 2, 3]);
        v.frame();
        v.frame();
        v.i.poses = poses(&[7, 9]);
        v.i.revision += 1;
        v.i.style = StrobeStyle::Ghosts;
        let mut last = v.frame();
        assert_eq!((last.0.style, last.1), (StrobeStyle::Solid, Figures::At(1)));
        (0..2).for_each(|_| last = v.frame());
        assert_eq!((last.0.shown, last.1), (Whole, Figures::At(3)));
        assert!(!v.strobe.rests());
        let next = v.settle();
        assert_eq!(next.len(), 3);
        assert_eq!(next[2], (pose(), Whole, 2, Figures::At(9)));
    }

    #[test]
    fn traced_light_is_quick_until_the_camera_rests() {
        let mut v = View::new(&[1, 2]);
        v.i.traced = true;
        v.settle();
        for _ in 0..30 {
            v.i.key += 1;
            assert!(v.frame().0.quick);
        }
        let mut quick = 0;
        let mut full = 0;
        while !v.strobe.rests() {
            let (f, _) = v.frame();
            quick += usize::from(f.step.compared() && f.quick);
            full += usize::from(f.step.compared() && !f.quick);
            assert!(quick + full < 60);
        }
        assert_eq!(full, 3, "one more, in full");
        // without rays the last one is as good as any
        let mut v = View::new(&[1, 2]);
        v.settle();
        v.i.key += 1;
        assert_eq!(v.settle().len(), 3);
        assert_eq!(v.settle(), []);
    }

    /// All the rays of every pose take a moment, and the interface waits for them:
    /// not each second while a place loads, nor ever on a card they take too long
    /// on. The photo has them all.
    #[test]
    fn rays_are_few_while_a_place_loads_and_on_a_slow_card() {
        let mut v = View::new(&[1, 2]);
        v.i.traced = true;
        v.settle();
        v.i.loading = true;
        let full = |v: &mut View, frames: usize| {
            let frames = (0..frames).map(|_| v.frame().0).filter(|f| f.step.compared());
            let (quick, full): (Vec<_>, Vec<_>) = frames.partition(|f| f.quick);
            (quick.len(), full.len())
        };
        let (quick, all) = full(&mut v, 200);
        assert!(quick >= 6 && all == 0, "{quick} {all}");
        assert!(v.strobe.rests(), "a photo need not wait for the place");
        v.i.loading = false;
        assert_eq!(full(&mut v, 120), (0, 3), "then once, in full");
        v.i.slow = true;
        v.i.key += 1;
        assert_eq!(full(&mut v, 120), (3, 0));
        assert!(v.strobe.rests());
    }

    #[test]
    fn what_still_loads_makes_a_new_picture_once_a_second() {
        let mut v = View::new(&[1, 2]);
        v.settle();
        v.i.loading = true;
        let begun = (0..300).filter(|_| v.frame().0.step == Empty).count();
        assert!((4..=5).contains(&begun), "{begun} in five seconds");
        // and one last, once all of it is there
        v.i.loading = false;
        let last = (0..120).filter(|_| v.frame().0.step == Empty).count();
        assert_eq!(last, 1);
    }

    /// The card was busy, or the video memory full.
    #[test]
    fn a_picture_given_up_is_made_again() {
        let mut v = View::new(&[1, 2, 3]);
        v.settle();
        v.i.key += 1;
        v.frame();
        let id = v.strobe.made();
        v.strobe.taken();
        assert!(!v.strobe.under_way());
        let (f, figures) = v.frame();
        assert_eq!((f.step, f.shown, figures), (Empty, Kept, Figures::Gone), "behind the last one");
        assert!(f.id > id);
        assert!(!v.strobe.refused(id) && v.strobe.under_way(), "old news");
        assert!(v.strobe.refused(f.id));
        assert_eq!(v.frame().0.shown, Frame, "there is none to show any more");
        assert!(v.frame().0.id > f.id);
    }

    #[test]
    fn a_photo_takes_a_frame_more_than_its_poses() {
        let mut p = PhotoStrobe::new(9, StrobeStyle::Ghosts, poses(&[4, 6]));
        assert_eq!(p.frames(), 3);
        for _ in 0..2 {
            let part: Vec<_> = (0..3)
                .map(|k| {
                    assert_eq!(p.done(), k);
                    let (f, figures) = p.step();
                    p.advance();
                    assert_eq!((f.id, f.style, f.quick), (9, StrobeStyle::Ghosts, false));
                    (f.step, f.shown, f.nth, figures)
                })
                .collect();
            assert_eq!(
                part,
                [
                    (Empty, Nothing, 0, Figures::Gone),
                    (pose(), Nothing, 1, Figures::At(4)),
                    (pose(), Final, 2, Figures::At(6)),
                ]
            );
        }
        p.advance();
        p.restart();
        assert_eq!((p.done(), p.step().1), (0, Figures::Gone));
    }
}

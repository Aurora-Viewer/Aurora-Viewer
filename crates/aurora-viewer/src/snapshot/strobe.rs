//! Strobe: a few seconds of a dance recorded, then several of its poses in one
//! photo, as a flash that goes off while the shutter stays open (AV-5562). What
//! each avatar looked like is kept, not its picture (`scene::replay` puts it
//! back): the view and the photo are both drawn from it (`plan`), at any size and
//! from anywhere, and the poses can still be chosen afterwards. Aurora's own:
//! none of the reference viewers has it.
//!
//! It is what this viewer already draws of them. Nothing is sent or saved: a
//! recording lasts until the next one, until it is cleared, a teleport, another
//! region or the logout (`app::strobe`).

pub mod plan;

use aurora_prim::flexible::FlexiblePoint;
use aurora_render::StrobeStyle;
use glam::{Quat, Vec3};
use serde::{Deserialize, Serialize};
use std::ops::RangeInclusive;
use std::sync::Arc;
use std::time::Duration;
use uuid::Uuid;

/// How many poses a photo shows.
pub const POSES: RangeInclusive<u8> = 2..=12;
/// How strong each earlier pose is among the Ghosts, and how much weaker the
/// oldest of them.
pub const STRENGTH: RangeInclusive<f32> = 0.1..=1.0;
pub const FADE: RangeInclusive<f32> = 0.0..=1.0;
/// The longest recording.
pub const LONGEST: Duration = Duration::from_secs(10);
/// The most avatars of one.
pub const MOST_FIGURES: usize = 4;
/// The least of a recording that can be used (s).
pub const SHORTEST: f32 = 0.1;
/// A moment is kept this often at first: 30 a second.
const EVERY: Duration = Duration::from_nanos(33_333_333);
/// The most memory of one: past it, half of the moments go, and those to come
/// are kept half as often.
const MOST_BYTES: usize = 64 << 20;

pub type Matrix = [[f32; 4]; 4];

/// How the poses make one picture ([`StrobeStyle`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Style {
    #[default]
    Solid,
    Ghosts,
}

impl From<Style> for StrobeStyle {
    fn from(style: Style) -> StrobeStyle {
        match style {
            Style::Solid => StrobeStyle::Solid,
            Style::Ghosts => StrobeStyle::Ghosts,
        }
    }
}

/// How a recording is shown; kept between sessions.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Look {
    /// [`POSES`].
    pub poses: u8,
    pub style: Style,
    /// [`STRENGTH`] and [`FADE`], of the Ghosts.
    pub strength: f32,
    pub fade: f32,
}

impl Default for Look {
    fn default() -> Self {
        Look {
            poses: 5,
            style: Style::Solid,
            strength: 0.5,
            fade: 0.0,
        }
    }
}

impl Look {
    /// Read from a file: the values in their ranges.
    pub fn sanitize(&mut self) {
        let fresh = Look::default();
        let within = |v: &mut f32, range: RangeInclusive<f32>, or: f32| {
            *v = if v.is_finite() { v.clamp(*range.start(), *range.end()) } else { or };
        };
        self.poses = self.poses.clamp(*POSES.start(), *POSES.end());
        within(&mut self.strength, STRENGTH, fresh.strength);
        within(&mut self.fade, FADE, fresh.fade);
    }

    /// How strong each of `count` poses is, the oldest first: the last one in
    /// full, and every one of them when Solid.
    pub fn strengths(&self, count: usize) -> Vec<f32> {
        // (the last of the earlier ones, which has all of its strength)
        let newest = count.saturating_sub(2);
        let of = |k: usize| {
            if self.style == Style::Solid || k + 1 == count {
                return 1.0;
            }
            let age = (newest - k) as f32 / newest.max(1) as f32;
            self.strength * (1.0 - self.fade * age)
        };
        (0..count).map(of).collect()
    }
}

/// The joints of a skeleton and the weights of its live morphs, as the shaders
/// read them (`scene::anim::PALETTE_JOINTS`).
#[derive(Debug, Clone, PartialEq)]
pub struct Skeleton {
    pub joints: Box<[Matrix]>,
    pub weights: Box<[Matrix]>,
}

/// What an avatar looked like at a moment, with all it wears.
#[derive(Debug, Clone, PartialEq)]
pub struct Figure {
    /// Its root in render space, or from the podium in the Avatar Studio
    /// ([`Moment::on`]): the ground may move under it, or what it sat on.
    pub place: (Vec3, Quat),
    /// Its own skeleton, and those of the animated objects it wears.
    pub skeletons: Vec<(Uuid, Skeleton)>,
    /// The bend of its flexible prims, in their own space.
    pub flexible: Vec<(Uuid, [FlexiblePoint; 9])>,
}

impl Figure {
    fn bytes(&self) -> usize {
        let skeletons: usize = self
            .skeletons
            .iter()
            .map(|(_, s)| (s.joints.len() + s.weights.len()) * size_of::<Matrix>() + size_of::<(Uuid, Skeleton)>())
            .sum();
        skeletons + size_of_val(&self.flexible[..]) + size_of::<Figure>()
    }
}

/// The avatars at an instant of the recording.
#[derive(Debug, Clone, PartialEq)]
pub struct Moment {
    /// Since its start.
    pub at: Duration,
    pub figures: Vec<(Uuid, Figure)>,
}

impl Moment {
    /// The same with its places measured from the Avatar Studio's podium, which is
    /// at `stage` and turned so.
    pub fn on(mut self, (at, turn): (Vec3, Quat)) -> Moment {
        let back = turn.inverse();
        for (_, figure) in &mut self.figures {
            let (p, r) = figure.place;
            figure.place = (back * (p - at), back * r);
        }
        self
    }
}

/// The moments of a dance, the oldest first.
#[derive(Debug, Clone)]
pub struct Recording {
    subjects: Arc<[Uuid]>,
    moments: Vec<Arc<Moment>>,
    /// How far apart they are kept.
    every: Duration,
    /// When the next one is due.
    next: Duration,
    bytes: usize,
}

impl Recording {
    /// Of the avatars `subjects`, [`MOST_FIGURES`] at most.
    pub fn new(subjects: &[Uuid]) -> Recording {
        Recording {
            subjects: subjects.iter().copied().take(MOST_FIGURES).collect(),
            moments: Vec::new(),
            every: EVERY,
            next: Duration::ZERO,
            bytes: 0,
        }
    }

    pub fn subjects(&self) -> &Arc<[Uuid]> {
        &self.subjects
    }

    pub fn moments(&self) -> &[Arc<Moment>] {
        &self.moments
    }

    /// A moment is to be kept, `at` since the start.
    pub fn due(&self, at: Duration) -> bool {
        at >= self.next
    }

    pub fn add(&mut self, moment: Moment) {
        let at = moment.at;
        if self.moments.last().is_some_and(|last| last.at >= at) {
            return;
        }
        // (a frame that took long is not made up for)
        let late = at >= self.next + self.every;
        self.next = if late { at } else { self.next } + self.every;
        self.bytes += bytes(&moment);
        self.moments.push(Arc::new(moment));
        if self.bytes > MOST_BYTES {
            let mut k = 0;
            self.moments.retain(|_| {
                k += 1;
                k % 2 == 1
            });
            self.bytes = self.moments.iter().map(|m| bytes(m)).sum();
            self.every *= 2;
            self.next = self.moments.last().map_or(at, |last| last.at) + self.every;
        }
    }

    /// From its first moment to its last (s).
    pub fn seconds(&self) -> f32 {
        let (Some(first), Some(last)) = (self.moments.first(), self.moments.last()) else {
            return 0.0;
        };
        (last.at - first.at).as_secs_f32()
    }

    /// `poses` moments evenly spaced in time from `from` to `to` (s), both ends
    /// among them; fewer when there are not as many.
    pub fn picks(&self, from: f32, to: f32, poses: usize) -> Vec<usize> {
        let Some(first) = self.moments.first().map(|m| m.at) else {
            return Vec::new();
        };
        let whole = self.seconds();
        let end = |v: f32, or: f32| if v.is_finite() { v.clamp(0.0, whole) } else { or };
        let (a, b) = (end(from, 0.0), end(to, whole));
        let (from, to) = (a.min(b), a.max(b));
        let nearest = |at: f32| {
            let at = first + Duration::from_secs_f32(at);
            let after = self.moments.partition_point(|m| m.at < at).min(self.moments.len() - 1);
            let before = after.saturating_sub(1);
            let far = |k: usize| self.moments[k].at.abs_diff(at);
            if far(before) < far(after) { before } else { after }
        };
        let steps = poses.saturating_sub(1).max(1) as f32;
        let mut picks: Vec<usize> = (0..poses).map(|k| nearest(from + (to - from) * k as f32 / steps)).collect();
        picks.dedup();
        picks
    }
}

fn bytes(moment: &Moment) -> usize {
    moment.figures.iter().map(|(_, f)| f.bytes()).sum::<usize>() + size_of::<Moment>()
}

/// The recording of the session, and the part of it the photo takes.
#[derive(Debug, Default)]
pub struct Strobe {
    recording: Option<Recording>,
    /// Of the recording (s).
    from: f32,
    to: f32,
    revision: u64,
}

impl Strobe {
    pub fn recording(&self) -> Option<&Recording> {
        self.recording.as_ref()
    }

    /// Another recording takes the place of the last one, all of it used. One
    /// without two moments is none.
    pub fn set(&mut self, recording: Recording) {
        (self.from, self.to) = (0.0, recording.seconds());
        self.recording = Some(recording).filter(|r| r.moments().len() > 1);
        self.revision += 1;
    }

    pub fn clear(&mut self) {
        if self.recording.take().is_some() {
            self.revision += 1;
        }
    }

    pub fn from(&self) -> f32 {
        self.from
    }

    pub fn to(&self) -> f32 {
        self.to
    }

    /// The part used, kept in the recording, [`SHORTEST`] at least: what moved
    /// pushes the other end.
    pub fn set_from(&mut self, from: f32) {
        let whole = self.recording.as_ref().map_or(0.0, Recording::seconds);
        if from.is_finite() {
            let from = from.clamp(0.0, (whole - SHORTEST).max(0.0));
            self.part(from, self.to.max(from + SHORTEST).min(whole));
        }
    }

    pub fn set_to(&mut self, to: f32) {
        let whole = self.recording.as_ref().map_or(0.0, Recording::seconds);
        if to.is_finite() {
            let to = to.clamp(SHORTEST.min(whole), whole);
            self.part(self.from.min(to - SHORTEST).max(0.0), to);
        }
    }

    fn part(&mut self, from: f32, to: f32) {
        if (self.from, self.to) != (from, to) {
            (self.from, self.to) = (from, to);
            self.revision += 1;
        }
    }

    /// Another number once the recording or its part is another.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// The poses of the photo with `look`, the oldest first: which moment, and
    /// how strong.
    pub fn poses(&self, look: &Look) -> Vec<plan::Pose> {
        let Some(recording) = &self.recording else {
            return Vec::new();
        };
        let picks = recording.picks(self.from, self.to, look.poses.into());
        let strengths = look.strengths(picks.len());
        picks
            .into_iter()
            .zip(strengths)
            .map(|(moment, strength)| plan::Pose { moment, strength })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ME: Uuid = Uuid::from_u128(1);

    fn figure(joints: usize) -> Figure {
        Figure {
            place: (Vec3::ZERO, Quat::IDENTITY),
            skeletons: vec![(
                ME,
                Skeleton {
                    joints: vec![[[0.0; 4]; 4]; joints].into(),
                    weights: Box::default(),
                },
            )],
            flexible: Vec::new(),
        }
    }

    /// Recorded for `seconds` at `fps` frames a second.
    fn recorded(seconds: f32, fps: f32, joints: usize) -> Recording {
        let mut r = Recording::new(&[ME]);
        for k in 0..=(seconds * fps).round() as u32 {
            let at = Duration::from_secs_f64(f64::from(k) / f64::from(fps));
            if r.due(at) {
                r.add(Moment {
                    at,
                    figures: vec![(ME, figure(joints))],
                });
            }
        }
        r
    }

    fn times(r: &Recording, picks: &[usize]) -> Vec<f32> {
        picks.iter().map(|&k| r.moments()[k].at.as_secs_f32()).collect()
    }

    fn close(a: &[f32], b: &[f32], by: f32) -> bool {
        a.len() == b.len() && a.iter().zip(b).all(|(a, b)| (a - b).abs() <= by)
    }

    #[test]
    fn thirty_moments_a_second_whatever_the_frame_rate() {
        for fps in [30.0, 47.0, 60.0, 144.0, 500.0] {
            let r = recorded(3.0, fps, 1);
            let count = r.moments().len();
            assert!((84..=91).contains(&count), "{count} at {fps}");
            assert!((r.seconds() - 3.0).abs() < 0.04);
        }
        // slower, every frame
        assert_eq!(recorded(3.0, 10.0, 1).moments().len(), 31);
    }

    /// A frame that took long is not made up for: the moments after it are as far
    /// apart as before.
    #[test]
    fn a_long_frame_does_not_bunch_the_moments() {
        let mut r = Recording::new(&[ME]);
        let mut at = Duration::ZERO;
        let mut kept = Vec::new();
        for k in 0..60 {
            at += Duration::from_millis(if k == 20 { 700 } else { 8 });
            if r.due(at) {
                r.add(Moment { at, figures: Vec::new() });
                kept.push(at);
            }
        }
        assert!(kept.windows(2).all(|w| w[1] - w[0] >= Duration::from_millis(24)), "{kept:?}");
    }

    #[test]
    fn the_poses_are_evenly_spaced_with_both_ends() {
        let r = recorded(4.0, 60.0, 1);
        let picks = r.picks(0.0, r.seconds(), 5);
        assert!(
            close(&times(&r, &picks), &[0.0, 1.0, 2.0, 3.0, 4.0], 0.02),
            "{:?}",
            times(&r, &picks)
        );
        assert_eq!((picks[0], picks[4]), (0, r.moments().len() - 1));
        let part = r.picks(1.0, 2.5, 4);
        assert!(close(&times(&r, &part), &[1.0, 1.5, 2.0, 2.5], 0.02), "{:?}", times(&r, &part));
    }

    #[test]
    fn no_moment_is_taken_twice() {
        let r = recorded(0.1, 30.0, 1);
        assert_eq!(r.moments().len(), 4);
        assert_eq!(r.picks(0.0, 0.1, 12), [0, 1, 2, 3]);
        assert!(Recording::new(&[ME]).picks(0.0, 1.0, 5).is_empty());
        for (from, to) in [(f32::NAN, 1.0), (0.0, f32::INFINITY), (3.0, 1.0), (-5.0, 99.0)] {
            let picks = r.picks(from, to, 3);
            assert!(!picks.is_empty() && picks.windows(2).all(|w| w[0] < w[1]), "{from} {to}: {picks:?}");
        }
    }

    /// Four avatars with animated tails, for ten seconds.
    #[test]
    fn a_heavy_recording_keeps_fewer_moments() {
        let joints = 4000;
        let r = recorded(10.0, 60.0, joints);
        let one = figure(joints).bytes();
        assert!(r.moments().len() * one <= MOST_BYTES, "{} of {one}", r.moments().len());
        assert!(r.moments().len() > 100, "{}", r.moments().len());
        assert!((r.seconds() - 10.0).abs() < 0.15, "to the end: {}", r.seconds());
        let gaps: Vec<_> = r.moments().windows(2).map(|w| (w[1].at - w[0].at).as_secs_f32()).collect();
        let (least, most) = gaps.iter().fold((9.0f32, 0.0f32), |(l, m), g| (l.min(*g), m.max(*g)));
        assert!(most <= least * 2.6, "{least} to {most}");
        assert!(r.moments().windows(2).all(|w| w[0].at < w[1].at));
    }

    #[test]
    fn four_avatars_at_most() {
        let many: Vec<Uuid> = (1..=7).map(Uuid::from_u128).collect();
        assert_eq!(Recording::new(&many).subjects()[..], many[..4]);
    }

    #[test]
    fn the_part_used_stays_in_the_recording() {
        let mut s = Strobe::default();
        s.set(recorded(4.0, 60.0, 1));
        assert_eq!(s.from(), 0.0);
        assert!((s.to() - 4.0).abs() < 0.04, "all of it at first");
        let was = s.revision();
        s.set_from(3.0);
        s.set_to(2.0);
        assert!(
            (s.to() - 2.0).abs() < 1e-6 && (s.from() - (2.0 - SHORTEST)).abs() < 1e-6,
            "{} {}",
            s.from(),
            s.to()
        );
        s.set_from(3.5);
        assert!((s.from() - 3.5).abs() < 1e-6 && (s.to() - (3.5 + SHORTEST)).abs() < 1e-6);
        assert!(s.revision() > was);
        s.set_from(99.0);
        assert!(s.to() <= 4.04 && s.to() - s.from() >= SHORTEST - 1e-4);
        s.set_to(-1.0);
        assert!(s.from() >= 0.0 && s.to() - s.from() >= SHORTEST - 1e-4);
        s.set_to(f32::NAN);
        assert!(s.to().is_finite() && s.from().is_finite());
        // the same again is no change
        let (to, was) = (s.to(), s.revision());
        s.set_to(to);
        assert_eq!(s.revision(), was);
        // and the next recording is used whole
        s.set(recorded(2.0, 60.0, 1));
        assert!(s.from() == 0.0 && (s.to() - 2.0).abs() < 0.04);
        s.clear();
        assert!(s.recording().is_none() && s.poses(&Look::default()).is_empty());
    }

    #[test]
    fn a_press_too_short_records_nothing() {
        let mut s = Strobe::default();
        s.set(recorded(2.0, 60.0, 1));
        s.set(recorded(0.0, 60.0, 1));
        assert!(s.recording().is_none(), "one moment is no dance, and the last one is gone");
    }

    #[test]
    fn the_last_pose_is_in_full_and_the_oldest_fades_the_most() {
        let mut look = Look::default();
        assert_eq!((look.poses, look.style, look.strength, look.fade), (5, Style::Solid, 0.5, 0.0));
        assert_eq!(look.strengths(3), [1.0, 1.0, 1.0]);
        look.style = Style::Ghosts;
        assert_eq!(look.strengths(4), [0.5, 0.5, 0.5, 1.0]);
        look.fade = 1.0;
        assert!(
            close(&look.strengths(5), &[0.0, 0.5 / 3.0, 1.0 / 3.0, 0.5, 1.0], 1e-6),
            "{:?}",
            look.strengths(5)
        );
        look.fade = 0.5;
        assert!(close(&look.strengths(3), &[0.25, 0.5, 1.0], 1e-6));
        assert_eq!(look.strengths(2), [0.5, 1.0]);
        assert_eq!(look.strengths(1), [1.0]);
        assert!(look.strengths(0).is_empty());
    }

    #[test]
    fn the_poses_of_the_photo_have_their_strength() {
        let mut s = Strobe::default();
        s.set(recorded(4.0, 60.0, 1));
        let look = Look {
            poses: 3,
            style: Style::Ghosts,
            ..Default::default()
        };
        let poses = s.poses(&look);
        assert_eq!(poses.len(), 3);
        assert_eq!(poses.iter().map(|p| p.strength).collect::<Vec<_>>(), [0.5, 0.5, 1.0]);
        assert_eq!(poses[0].moment, 0);
        assert_eq!(poses[2].moment, s.recording().expect("one").moments().len() - 1);
    }

    #[test]
    fn a_look_read_from_a_file_is_put_right() {
        let read = |json: &str| {
            let mut look: Look = serde_json::from_str(json).expect("a look");
            look.sanitize();
            look
        };
        assert_eq!(read("{}"), Look::default());
        let wild = read(r#"{"poses":200,"style":"Ghosts","strength":-3.0,"fade":7.0}"#);
        assert_eq!((wild.poses, wild.strength, wild.fade), (12, 0.1, 1.0));
        assert_eq!(read(r#"{"poses":0}"#).poses, 2);
        let look = Look {
            poses: 9,
            style: Style::Ghosts,
            strength: 0.7,
            fade: 0.25,
        };
        assert_eq!(read(&serde_json::to_string(&look).expect("written")), look);
    }
}

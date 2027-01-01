//! A true lens in the photo mode (AV-5614): a real one is as wide as its glass,
//! and each point of it sees the scene from another place. The photo is made of
//! pictures taken from many of these points, averaged by the renderer
//! (aurora-render's true_lens.rs). What is behind a strand of hair, in a mirror or
//! in a glass is then really seen, where the depth of field of a single picture
//! has to guess it. Each picture has a little of that blur too, which hides the
//! gaps between the points.
//!
//! Here: where the points are, how many, and where each is seen from. Pure:
//! `app::true_lens` draws them in the view, `app::exposure` in a photo. Aurora's
//! own: none of the reference viewers has it.

use aurora_render::{DepthOfField, LensShown, joined_by, own_blur};
use glam::{Mat4, Vec2, Vec3};
use std::ops::RangeInclusive;
use std::time::{Duration, Instant};

/// How many pictures there are. The view shows the fewest first.
pub const PICTURES: RangeInclusive<u32> = 32..=256;
/// The largest blur a picture has of its own (pixels of the window): something very near
/// has as much, and its gaps show less than its edges would.
const MOST_OWN: f32 = 32.0;
/// How long the camera rests before the view is seen through the lens.
const SETTLE: Duration = Duration::from_millis(150);
/// A scene that still loads is drawn again this often at most.
const AGAIN: Duration = Duration::from_secs(1);
/// The largest blur each picture has of its own (pixels of the window), at the
/// quality it starts with.
const OWN_BLUR: f32 = 8.0;
const QUALITY: f32 = 0.7;
/// A circle that looks sharp (pixels of the window).
const SHARP: f32 = 1.5;

/// How many pictures a lens takes whose circle is `circle` pixels of the window far
/// behind the focus, at the blur's `quality` (`dof::QUALITY`).
pub fn count(circle: f32, quality: f32) -> u32 {
    let (least, most) = (*PICTURES.start(), *PICTURES.end());
    // (what is no number is 0 once cast)
    let joined = joined_by(OWN_BLUR / circle.abs());
    ((joined * quality / QUALITY).ceil() as u32).clamp(least, most)
}

/// The lens's radius (m): what makes the circles `lens` has in an image `height`
/// pixels high, drawn whole with `proj`.
pub fn radius(lens: &DepthOfField, proj: Mat4, height: u32) -> f32 {
    // (the circle is `coc_scale` times (s - z) / z; the lens's radius over the
    // focus distance spans as many pixels)
    lens.coc_scale * lens.focus / (proj.y_axis.y.abs() * height.max(1) as f32 * 0.5).max(1e-6)
}

/// `view` and `proj` moved by `by` metres (to the right, up) across a lens focused
/// `focus` metres away, and how far the eye goes: what is at that distance stays
/// where it is in the image.
pub fn aim(view: Mat4, proj: Mat4, focus: f32, by: Vec2) -> (Mat4, Mat4, Vec3) {
    let axis = |row: usize| Vec3::new(view.x_axis[row], view.y_axis[row], view.z_axis[row]);
    let moved = Mat4::from_translation(-by.extend(0.0)) * view;
    // The image shifted back by as much as what is in focus went: as far for every
    // distance (the clip space's w is the depth, -z). `proj` may hold a part of
    // the image, larger: its own scale counts.
    let mut shifted = proj;
    shifted.z_axis.x -= proj.x_axis.x * by.x / focus;
    shifted.z_axis.y -= proj.y_axis.y * by.y / focus;
    (moved, shifted, axis(0) * by.x + axis(1) * by.y)
}

/// Where a lens focuses for what goes from `near` to `far` (m): both ends are as
/// sharp.
pub fn midway(near: f32, far: f32) -> f32 {
    2.0 / (1.0 / near.max(1e-3) + 1.0 / far.max(1e-3))
}

/// The f-number at which both ends of `near` to `far` look sharp, from `lens` at
/// `f_number`; None when they do already.
pub fn sharp_at(lens: &DepthOfField, f_number: f32, near: f32, far: f32) -> Option<f32> {
    let circle = |z: f32| (lens.coc_scale * (lens.focus - z) / z.max(1e-3)).abs() / lens.pixel.max(1.0);
    let most = circle(near).max(circle(far));
    // (a hair past it is no blur to speak of)
    (most > SHARP * 1.01).then(|| f_number * most / SHARP)
}

/// The lens `own`, which may keep a zone sharp and stop its blur somewhere, as a true
/// one: it is sharp at one distance, and its blur has no limit but the quick one's
/// `largest` (pixels of the window), which stands for it while the view moves.
pub fn whole(own: DepthOfField, largest: f32) -> DepthOfField {
    let focus = midway(own.focus, own.focus_far.max(own.focus));
    DepthOfField {
        // (the same lens: its circle is measured from where it focuses)
        coc_scale: own.coc_scale * own.focus / focus,
        focus,
        focus_far: focus,
        max_coc: largest * own.pixel.max(1.0),
        ..own
    }
}

/// What is left to each of `count` pictures of the depth of field of `whole`.
pub fn left(whole: DepthOfField, count: u32) -> DepthOfField {
    DepthOfField {
        coc_scale: whole.coc_scale * own_blur(count),
        max_coc: MOST_OWN * whole.pixel.max(1.0),
        // (its small circles are drawn too: they join the pictures)
        pixel: 1.0,
        // (soft, or each edge would show)
        rim: -1.0,
        blades: 0,
        // (the lamps are drawn apart, for all of the lens)
        highlights: 0.0,
        peaking: None,
        ..whole
    }
}

/// How much of a lens of `radius` metres there is room for, all around: 1, or less when
/// something is in the way. `clear`: nothing is within so many metres of its middle.
pub fn room(radius: f32, clear: impl Fn(f32) -> bool) -> f32 {
    const TRIES: [f32; 7] = [1.0, 0.8, 0.6, 0.45, 0.3, 0.2, 0.1];
    let fits = |share: &&f32| clear(radius * **share);
    TRIES.iter().find(fits).copied().unwrap_or(0.05)
}

/// Why the photo has the quick blur though a true lens is asked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Why {
    /// A light painting or a strobe is in the photo: each of its frames would have to
    /// be drawn from every point.
    Effect,
    /// A 360° photo has no lens.
    Pano,
    Outfit,
    /// RLVa holds the camera or what is seen: the lens would see around it.
    Held,
}

/// What the panel is told of the lens while it is on.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Here {
    pub why: Option<Why>,
    /// How long a photo of the size chosen takes (s), once there is an idea of it.
    pub seconds: Option<f32>,
    /// The world moves: the view keeps the quick blur.
    pub moving: bool,
    /// Something is in the way: the lens is made smaller.
    pub close: bool,
    /// Some of the people in focus are soft; they are sharp at this f-number.
    pub sharp_at: Option<f32>,
}

impl Here {
    /// What there is to say of it, one line each.
    pub fn lines(&self) -> Vec<String> {
        use aurora_i18n::tr;
        if let Some(why) = self.why {
            let text = match why {
                Why::Effect => tr!("photo-true-lens-effect"),
                Why::Outfit => tr!("photo-true-lens-outfit"),
                Why::Held => tr!("photo-true-lens-held"),
                // (the whole section says so)
                Why::Pano => return Vec::new(),
            };
            return vec![text.to_owned()];
        }
        let mut lines = Vec::new();
        lines.extend(self.seconds.map(|s| match about(s) {
            About::Seconds(n) => tr!("photo-true-lens-seconds", seconds = n),
            About::Minutes(n) => tr!("photo-true-lens-minutes", minutes = n),
        }));
        if self.moving {
            lines.push(tr!("photo-true-lens-freeze").to_owned());
        }
        if self.close {
            lines.push(tr!("photo-true-lens-close").to_owned());
        }
        lines.extend(self.sharp_at.map(|f| {
            // (closed a hair more than needed, never less)
            let f = aurora_i18n::number(f64::from((f * 10.0).ceil() / 10.0), 1);
            tr!("photo-true-lens-group", aperture = format!("f/{f}"))
        }));
        lines
    }
}

/// A time as it is said: to the second under 10, then by fives, then in minutes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum About {
    Seconds(u32),
    Minutes(u32),
}

fn about(seconds: f32) -> About {
    // (what is no number is 0 once cast)
    let up = |by: f32| ((seconds / by).ceil() * by) as u32;
    match seconds {
        s if s > 90.0 => About::Minutes(((s / 60.0).round() as u32).max(2)),
        s if s > 10.0 => About::Seconds(up(5.0)),
        _ => About::Seconds(up(1.0).max(1)),
    }
}

/// The pictures through `a` and `b` are the same to the eye: no circle of theirs differs
/// by half a pixel.
pub fn alike(a: &DepthOfField, b: &DepthOfField) -> bool {
    let half = 0.5 * a.pixel.max(1.0);
    let focus = a.coc_scale * (a.focus - b.focus).abs() / a.focus;
    let rest = DepthOfField {
        coc_scale: a.coc_scale,
        focus: a.focus,
        focus_far: a.focus_far,
        ..*b
    };
    // (what is no number is like nothing)
    *a == rest && (a.coc_scale - b.coc_scale).abs() < half && focus < half
}

/// How long the pictures of a photo take the card.
#[derive(Debug, Clone, Copy, Default)]
pub struct Pace {
    /// A pixel of a frame of the view (ns), its rays included as in a picture.
    ns: Option<f32>,
    /// How much longer the last photo took than was thought.
    more: Option<f32>,
}

/// What a photo draws: the pixels of its parts, how many of these, how many pictures.
#[derive(Debug, Clone, Copy)]
pub struct Work {
    pub pixels: u64,
    pub parts: usize,
    pub count: u32,
}

impl Pace {
    /// A frame of the view of so many `pixels` took the card `ms`.
    pub fn frame(&mut self, ms: f32, pixels: u64) {
        // (how much of a new measure counts)
        const NEWS: f32 = 0.1;
        if ms > 0.0 && pixels > 0 {
            let ns = ms * 1e6 / pixels as f32;
            self.ns = Some(self.ns.map_or(ns, |was| was + (ns - was) * NEWS));
        }
    }

    /// A photo took `seconds`.
    pub fn photo(&mut self, seconds: f32, work: Work) {
        if let Some(thought) = self.thought(work) {
            self.more = Some((seconds / thought).clamp(0.3, 6.0));
        }
    }

    /// How long one takes, once there is an idea of it.
    pub fn seconds(&self, work: Work) -> Option<f32> {
        Some(self.thought(work)? * self.more.unwrap_or(1.0))
    }

    fn thought(&self, work: Work) -> Option<f32> {
        // (and a moment for each picture, whatever its size)
        const EACH: f32 = 0.003;
        let ns = self.ns?;
        Some((work.pixels as f32 * ns * 1e-9 + work.parts as f32 * EACH) * work.count as f32)
    }
}

/// How far around each part of a photo the pictures of `whole` read (pixels): their own
/// blur, and the lamps.
pub fn reach(whole: &DepthOfField) -> u32 {
    let own = left(*whole, *PICTURES.start());
    aurora_render::dof_tile_reach(own.max_coc, whole.pixel, whole.highlights > 0.0)
}

/// A frame of a picture seen through a lens.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Step {
    /// `LensPicture::id` and `shown`.
    pub id: u64,
    pub shown: LensShown,
    /// The point it is seen from, and of how many; none, a frame like any other.
    pub point: Option<(u32, u32)>,
}

impl Step {
    /// The first of its picture.
    pub fn begins(&self) -> bool {
        self.point.is_some_and(|(nth, _)| nth == 0)
    }
}

/// The view's frame, for [`ViewLens::next`].
#[derive(Debug, Clone, Copy)]
pub struct ViewInput {
    /// Another number when the picture is another one: the camera, its size, the lens,
    /// the scene's light.
    pub key: u64,
    /// How many pictures the lens takes ([`count`]).
    pub count: u32,
    /// Something of the scene is still coming.
    pub loading: bool,
    /// The world holds still.
    pub frozen: bool,
    pub now: Instant,
}

/// The picture shown, or being made.
#[derive(Debug, Clone, Copy)]
struct Made {
    count: u32,
    /// Since when: its first point, or once it shows its last.
    began: Instant,
    /// Something of the scene came since it was begun.
    stale: bool,
}

/// The pictures of the view, from a frame to the next: the quick blur while it moves,
/// a picture of few points once it rests, then one of all of them, which is kept.
#[derive(Debug, Clone, Default)]
pub struct ViewLens {
    /// The number of the last picture begun.
    id: u64,
    /// The one being made, and how many of its points are drawn.
    making: Option<(Made, u32)>,
    shown: Option<Made>,
    /// The renderer has the quick picture, to show meanwhile.
    begun: bool,
    /// What the last frame was asked for, and since when.
    asked: Option<u64>,
    changed: Option<Instant>,
}

impl ViewLens {
    /// What the frame draws; None: a frame like any other, with the quick blur.
    pub fn next(&mut self, i: &ViewInput) -> Option<Step> {
        if self.asked != Some(i.key) {
            // (the first one is no move: there was no picture before it)
            self.changed = self.asked.is_some().then_some(i.now);
            self.asked = Some(i.key);
            (self.making, self.shown, self.begun) = (None, None, false);
        }
        if !i.frozen {
            self.lost();
            return None;
        }
        let since = |at: Instant| i.now.saturating_duration_since(at);
        if self.changed.is_some_and(|at| since(at) < SETTLE) {
            return None;
        }
        let own = |shown| {
            Some(Step {
                id: self.id,
                shown,
                point: None,
            })
        };
        if !self.begun {
            self.begun = true;
            return own(LensShown::Frame);
        }
        if self.making.is_none() {
            let count = match &mut self.shown {
                None => i.count.min(*PICTURES.start()),
                Some(shown) => {
                    shown.stale |= i.loading;
                    let grown = shown.stale && since(shown.began) >= AGAIN;
                    if shown.count == i.count && !grown {
                        return own(LensShown::Kept);
                    }
                    i.count
                }
            };
            self.id += 1;
            let made = Made {
                count,
                began: i.now,
                stale: false,
            };
            self.making = Some((made, 0));
        }
        let (made, done) = self.making.as_mut()?;
        made.stale |= i.loading;
        let nth = *done;
        *done += 1;
        let count = made.count;
        let last = *done == count;
        if last {
            // (the next one is waited for from now on)
            made.began = i.now;
            self.shown = self.making.take().map(|(made, _)| made);
        }
        Some(Step {
            id: self.id,
            shown: if last { LensShown::Whole } else { LensShown::Kept },
            point: Some((nth, count)),
        })
    }

    /// The picture shown is of all the `count` points, and none is being made.
    #[cfg(test)]
    pub fn rests(&self, count: u32) -> bool {
        self.making.is_none() && self.shown.is_some_and(|s| s.count == count)
    }

    /// There is a picture seen through the lens, of now or not.
    pub fn whole(&self) -> bool {
        self.shown.is_some()
    }

    /// A photo made its own picture in the renderer: the one under way is to make again.
    pub fn taken(&mut self) {
        self.making = None;
    }

    /// The renderer had not all it needed for the picture `id`: the next one starts
    /// over. False: that is old news.
    pub fn refused(&mut self, id: u64) -> bool {
        let of_now = id == self.id;
        if of_now {
            self.lost();
            self.id += 1;
        }
        of_now
    }

    /// The renderer has let the pictures go, or they are no longer wanted.
    pub fn lost(&mut self) {
        *self = ViewLens {
            id: self.id,
            ..Default::default()
        };
    }
}

/// The lens a picture is taken through: as it was at the first of its points, whatever
/// the hand does to it meanwhile, or they would be of several.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Held {
    /// All of it, and how much of it there is room for.
    pub whole: DepthOfField,
    pub room: f32,
}

/// The frames of a photo, for each of its parts.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PhotoLens {
    id: u64,
    count: u32,
    done: u32,
    /// Since its first point.
    pub held: Option<Held>,
    refused: bool,
}

impl PhotoLens {
    pub fn new(id: u64, count: u32) -> PhotoLens {
        let count = count.clamp(*PICTURES.start(), *PICTURES.end());
        PhotoLens {
            id,
            count,
            done: 0,
            held: None,
            refused: false,
        }
    }

    /// How many frames a part takes, and how many of them are done.
    pub fn frames(&self) -> (usize, usize) {
        (self.count as usize, self.done as usize)
    }

    /// The part's next frame.
    pub fn step(&self) -> Step {
        let last = self.done + 1 == self.count;
        Step {
            id: self.id,
            shown: if last { LensShown::Final } else { LensShown::Nothing },
            point: Some((self.done, self.count)),
        }
    }

    /// The frame is drawn; the part's last one: the next one starts over.
    pub fn advance(&mut self) {
        if !self.refused {
            self.done = (self.done + 1) % self.count;
        }
    }

    /// The part is drawn again from its first frame.
    pub fn restart(&mut self) {
        // (another number: what is still said of these is not of the next)
        const AGAIN: u64 = 1 << 40;
        (self.done, self.refused) = (0, false);
        self.id += AGAIN;
    }

    /// The renderer had no room for the picture `id`: the points left would be drawn for
    /// nothing. The last one, which tells that the part is missing, comes next.
    pub fn refused(&mut self, id: u64) {
        if id == self.id {
            (self.done, self.refused) = (self.count - 1, true);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dof;
    use LensShown::{Frame, Kept, Whole};
    use aurora_render::{Opening, lens_point};

    fn proj(degrees: f32) -> Mat4 {
        glam::camera::rh::proj::directx::perspective_infinite_reverse(degrees.to_radians(), 16.0 / 9.0, 0.1)
    }

    /// Where `p` is in an image of 2400 x 1350 pixels.
    fn seen(view: Mat4, proj: Mat4, p: Vec3) -> Vec2 {
        let ndc = (proj * view).project_point3(p);
        Vec2::new(ndc.x * 1200.0, ndc.y * 675.0)
    }

    fn view() -> Mat4 {
        glam::camera::rh::view::look_at_mat4(Vec3::new(3.0, -2.0, 1.5), Vec3::new(9.0, 4.0, 1.0), Vec3::Z)
    }

    /// `z` metres in front of that camera, `off` metres to its right and up.
    fn ahead(z: f32, off: Vec2) -> Vec3 {
        view().inverse().transform_point3(Vec3::new(off.x, off.y, -z))
    }

    #[test]
    fn a_larger_blur_takes_more_pictures() {
        assert_eq!(count(2.0, 0.7), 32, "never fewer");
        assert_eq!(count(500.0, 1.0), 256, "never more");
        assert_eq!(count(f32::NAN, 0.7), 32);
        assert_eq!(count(f32::INFINITY, 0.7), 256);
        let counts: Vec<u32> = [10.0, 20.0, 30.0, 40.0, 50.0].iter().map(|c| count(*c, 0.7)).collect();
        assert!(counts.windows(2).all(|w| w[0] <= w[1]), "{counts:?}");
        assert!(counts[1] < counts[3], "{counts:?}");
        // as many as leave each one a blur of 8 pixels of its own
        let n = count(35.0, 0.7);
        let own = own_blur(n) * 35.0;
        assert!((7.8..=8.05).contains(&own), "{own} px with {n} pictures");
        // the quality asks for more or fewer
        assert!(count(35.0, 1.0) > n && count(35.0, 0.35) < n);
        assert!((count(35.0, 1.0) as f32 / n as f32 - 1.0 / 0.7).abs() < 0.02);
    }

    #[test]
    fn what_is_in_focus_stays_in_place() {
        let (view, proj, focus) = (view(), proj(50.0), 3.0);
        // a part of a photo of twice the size, and the whole
        let part = Mat4::from_translation(Vec3::new(1.0, -1.0, 0.0)) * Mat4::from_scale(Vec3::new(2.0, 2.0, 1.0));
        for proj in [proj, part * proj] {
            for k in 0..32 {
                let at = Vec2::from(lens_point(32, k, Opening::default()).at) * 0.2;
                let (v, p, by) = aim(view, proj, focus, at);
                assert!((by.length() - at.length()).abs() < 1e-5);
                for off in [Vec2::ZERO, Vec2::new(1.2, -0.6), Vec2::new(-0.9, 0.7)] {
                    let here = ahead(focus, off);
                    let moved = seen(v, p, here).distance(seen(view, proj, here));
                    assert!(moved < 0.05, "{moved} px at {off}");
                }
                // the eye is where it says
                let eye = v.inverse().transform_point3(Vec3::ZERO);
                assert!(eye.distance(view.inverse().transform_point3(Vec3::ZERO) + by) < 1e-4);
            }
        }
    }

    /// The same aperture blurs as much as the depth of field of a single picture,
    /// at any zoom.
    #[test]
    fn the_circles_are_those_of_the_depth_of_field() {
        for degrees in [12.0f32, 35.0, 60.0, 100.0] {
            let s = dof::Settings {
                f_number: 2.0,
                ..Default::default()
            };
            let (focus, proj) = (3.0, proj(degrees));
            let lens = dof::lens(&s, focus, dof::View::window(degrees.to_radians(), 1350), false);
            let radius = radius(&lens, proj, 1350);
            for z in [1.0, 2.0, 5.0, 40.0, 4000.0] {
                let here = ahead(z, Vec2::new(0.1, 0.05));
                let (v, p, _) = aim(view(), proj, focus, Vec2::new(radius, 0.0));
                let by = seen(v, p, here) - seen(view(), proj, here);
                let circle = dof::coc(lens.coc_scale, focus, z, f32::MAX);
                // behind the focus, the image goes with the eye
                assert!(
                    (by.x + circle).abs() < 0.01 * circle.abs() + 0.05,
                    "{degrees}°, {z} m: {by} for {circle}"
                );
                assert!(by.y.abs() < 0.05);
            }
        }
    }

    /// The view of a still camera in a frozen world, at 60 frames a second.
    struct View {
        lens: ViewLens,
        i: ViewInput,
        start: Instant,
    }

    impl View {
        fn new(count: u32) -> View {
            let start = Instant::now();
            View {
                lens: ViewLens::default(),
                i: ViewInput {
                    key: 1,
                    count,
                    loading: false,
                    frozen: true,
                    now: start,
                },
                start,
            }
        }

        fn frame(&mut self) -> Option<Step> {
            let step = self.lens.next(&self.i);
            self.i.now += Duration::from_micros(16_667);
            step
        }

        fn frames(&mut self, n: usize) -> Vec<Option<Step>> {
            (0..n).map(|_| self.frame()).collect()
        }

        fn rests(&self) -> bool {
            self.lens.rests(self.i.count)
        }

        fn seconds(&self) -> f32 {
            (self.i.now - self.start).as_secs_f32()
        }
    }

    fn points(steps: &[Option<Step>]) -> Vec<(u32, u32)> {
        steps.iter().flatten().filter_map(|s| s.point).collect()
    }

    /// First the few, which show together, then all of them behind these, and then
    /// nothing more is drawn for it.
    #[test]
    fn a_view_at_rest_is_seen_through_the_lens() {
        let mut v = View::new(128);
        let own = v.frame().expect("its own, kept");
        assert_eq!((own.shown, own.point), (Frame, None));
        let few = v.frames(32);
        assert_eq!(points(&few), (0..32).map(|k| (k, 32)).collect::<Vec<_>>());
        let shown: Vec<LensShown> = few.iter().flatten().map(|s| s.shown).collect();
        assert_eq!((&shown[..31], shown[31]), (&[Kept; 31][..], Whole));
        assert!(few[0].is_some_and(|s| s.begins()) && few[1].is_some_and(|s| !s.begins()));
        assert!(!v.rests() && v.lens.whole());
        assert!(v.seconds() < 0.6, "half a second");
        let all = v.frames(128);
        assert_eq!(points(&all), (0..128).map(|k| (k, 128)).collect::<Vec<_>>());
        let ids: Vec<u64> = few.iter().chain(&all).flatten().map(|s| s.id).collect();
        assert!(ids[..32].iter().all(|id| *id == ids[0]) && ids[32..].iter().all(|id| *id == ids[0] + 1));
        assert_eq!(all[127].map(|s| s.shown), Some(Whole));
        assert!(v.rests());
        for step in v.frames(600) {
            assert_eq!(step.map(|s| (s.shown, s.point)), Some((Kept, None)));
        }
        // a small blur has no more than the few
        let mut v = View::new(32);
        assert_eq!(points(&v.frames(400)).len(), 32);
        assert!(v.rests());
    }

    #[test]
    fn the_quick_blur_shows_while_the_camera_moves() {
        let mut v = View::new(64);
        v.frames(200);
        assert!(v.rests());
        for _ in 0..60 {
            v.i.key += 1;
            assert_eq!(v.frame(), None, "as it is, at once");
            assert!(!v.rests());
        }
        // still for a moment first
        assert!(v.frames(7).iter().all(Option::is_none));
        let after = v.frames(200);
        assert_eq!(points(&after).len(), 32 + 64);
        assert!(v.rests());
        // and half way through one
        v.i.key += 1;
        v.frames(20);
        v.i.key += 1;
        assert_eq!(v.frame(), None);
        assert_eq!(
            points(&v.frames(200)),
            (0..32).map(|k| (k, 32)).chain((0..64).map(|k| (k, 64))).collect::<Vec<_>>()
        );
    }

    #[test]
    fn a_world_that_moves_has_the_quick_blur() {
        let mut v = View::new(64);
        v.i.frozen = false;
        assert!(v.frames(100).iter().all(Option::is_none));
        v.i.frozen = true;
        v.frames(200);
        assert!(v.rests());
        v.i.frozen = false;
        assert_eq!(v.frame(), None);
        assert!(!v.lens.whole());
    }

    /// What arrives is waited for, then the picture is made again behind the one shown.
    #[test]
    fn a_scene_that_loads_is_drawn_again_now_and_then() {
        let mut v = View::new(64);
        v.frames(150);
        v.i.loading = true;
        let steps = v.frames(600);
        let begun = steps.iter().flatten().filter(|s| s.begins()).count();
        assert!((3..=6).contains(&begun), "{begun} pictures in 10 s");
        assert!(steps.iter().all(|s| s.is_some_and(|s| s.shown != Frame)), "never the quick one");
        v.i.loading = false;
        v.frames(300);
        assert!(v.rests());
        assert!(points(&v.frames(200)).is_empty());
        // more pictures asked (the quality): the same
        v.i.count = 100;
        let more = v.frames(100);
        assert_eq!(points(&more).len(), 100);
        assert!(v.rests());
    }

    #[test]
    fn a_picture_refused_starts_over() {
        let mut v = View::new(64);
        let steps = v.frames(20);
        let id = steps[19].expect("a point").id;
        assert!(v.lens.refused(id));
        assert!(!v.lens.refused(id), "said once");
        let again = v.frames(3);
        assert_eq!(again[0].map(|s| (s.shown, s.point)), Some((Frame, None)));
        assert_eq!(again[1].and_then(|s| s.point), Some((0, 32)));
        assert!(again[1].expect("a point").id > id);
        // a photo took its place in the renderer
        v.lens.taken();
        assert_eq!(v.frame().and_then(|s| s.point), Some((0, 32)));
    }

    #[test]
    fn a_photo_is_seen_from_every_point_once() {
        let mut p = PhotoLens::new(9, 40);
        assert_eq!(p.frames(), (40, 0));
        for part in 0..2 {
            for k in 0..40 {
                let step = p.step();
                assert_eq!((step.id, step.point), (9, Some((k, 40))), "part {part}");
                assert_eq!(step.shown == LensShown::Final, k == 39);
                assert_ne!(step.shown, Kept);
                p.advance();
            }
        }
        p.advance();
        p.restart();
        assert_eq!(p.frames(), (40, 0));
        assert_eq!(PhotoLens::new(1, 1).frames().0, 32);
        assert_eq!(PhotoLens::new(1, 9999).frames().0, 256);
    }

    /// The lens of the photo mode as a true one, and what each picture has of it.
    #[test]
    fn each_picture_has_a_small_soft_blur() {
        let settings = dof::Settings {
            f_number: 1.4,
            max_coc: 10.0,
            ..Default::default()
        };
        let view = dof::View::photo(0.9, (1600, 900), 16.0 / 9.0, 2700);
        let mut own = dof::lens(&settings, 2.0, view, false);
        (own.focus_far, own.highlights, own.blades, own.rim) = (6.0, 0.6, 6, 0.3);
        let lens = whole(own, 64.0);
        // one distance, between the two, and the blur as large at each end
        assert!((lens.focus - 3.0).abs() < 1e-4 && lens.focus_far == lens.focus);
        let plain = dof::lens(&settings, lens.focus, view, false);
        assert!((lens.coc_scale - plain.coc_scale).abs() < 1e-3 * plain.coc_scale);
        assert_eq!(lens.max_coc, 64.0 * 3.0, "of the photo's pixels");
        assert_eq!((lens.highlights, lens.blades, lens.rim, lens.pixel), (0.6, 6, 0.3, 3.0));
        let left = left(lens, 128);
        assert!((left.coc_scale / lens.coc_scale - own_blur(128)).abs() < 1e-5);
        assert_eq!((left.focus, left.focus_far), (lens.focus, lens.focus));
        // a soft disc, joined to the next: no discs of its own, and nothing left out
        assert_eq!((left.rim, left.blades, left.highlights, left.pixel), (-1.0, 0, 0.0, 1.0));
        assert_eq!(left.max_coc, MOST_OWN * 3.0);
        assert!(left.peaking.is_none());
    }

    /// Less far than a blur of 64 pixels drawn in one picture: what is as blurred here is
    /// so by where each picture is seen from.
    #[test]
    fn the_parts_of_a_photo_read_no_farther_than_with_the_quick_blur() {
        let settings = dof::Settings::default();
        let lens = whole(dof::lens(&settings, 3.0, dof::View::window(0.9, 1350), false), 64.0);
        let quick = aurora_render::dof_tile_reach(lens.max_coc, lens.pixel, false);
        let own = reach(&lens);
        assert!(own as f32 >= MOST_OWN && own < quick, "{own} of {quick}");
        let lit = DepthOfField { highlights: 0.5, ..lens };
        assert!(reach(&lit) > own, "what the lamps stand among");
    }

    /// A part refused at its first points is not drawn to the end, and what is said of it
    /// late is not of the parts drawn in its place.
    #[test]
    fn a_photo_refused_is_told_at_once() {
        let mut photo = PhotoLens::new(5, 128);
        let first = photo.step().id;
        photo.advance();
        photo.advance();
        photo.refused(first + 1);
        assert_eq!(photo.frames(), (128, 2), "another's");
        photo.refused(first);
        assert_eq!((photo.step().shown, photo.step().point), (LensShown::Final, Some((127, 128))));
        // (one of them was on its way)
        photo.advance();
        assert_eq!(photo.frames(), (128, 127));
        photo.restart();
        assert_ne!(photo.step().id, first);
        photo.refused(first);
        assert_eq!(photo.step().point, Some((0, 128)));
    }

    #[test]
    fn a_focus_a_hair_off_is_the_same_lens() {
        let settings = dof::Settings {
            f_number: 1.4,
            ..Default::default()
        };
        let at = |z: f32| whole(dof::lens(&settings, z, dof::View::window(0.9, 1350), false), 64.0);
        let lens = at(3.0);
        assert!(alike(&lens, &lens) && alike(&lens, &at(3.003)));
        assert!(!alike(&lens, &at(3.2)));
        // a wider one, another opening, brighter discs
        let wider = DepthOfField {
            coc_scale: lens.coc_scale + 1.0,
            ..lens
        };
        assert!(!alike(&lens, &wider));
        assert!(!alike(&lens, &DepthOfField { blades: 6, ..lens }));
        assert!(!alike(&lens, &DepthOfField { highlights: 0.4, ..lens }));
        let nowhere = DepthOfField { focus: f32::NAN, ..lens };
        assert!(!alike(&lens, &nowhere));
    }

    #[test]
    fn the_time_of_a_photo_is_learnt_from_the_last() {
        let work = |pixels, parts, count| Work { pixels, parts, count };
        let photo = work(3_000_000, 1, 128);
        let mut pace = Pace::default();
        assert_eq!(pace.seconds(photo), None);
        for wrong in [(0.0, 100), (f32::NAN, 100), (4.0, 0)] {
            pace.frame(wrong.0, wrong.1);
        }
        assert_eq!(pace.seconds(photo), None);
        for _ in 0..50 {
            pace.frame(6.0, 3_000_000);
        }
        let thought = pace.seconds(photo).expect("an idea");
        assert!((0.768..2.0).contains(&thought), "{thought}");
        // four times the pixels in four parts, half the pictures
        let large = pace.seconds(work(12_000_000, 4, 64)).expect("an idea");
        assert!((large / thought - 2.0).abs() < 0.01, "{large}");
        pace.photo(thought * 3.0, photo);
        assert!((pace.seconds(photo).expect("an idea") / thought - 3.0).abs() < 0.01);
        // a computer that slept in between teaches little
        pace.photo(thought * 1e4, photo);
        assert!(pace.seconds(photo).expect("an idea") < thought * 10.0);
    }

    #[test]
    fn a_time_is_said_in_round_numbers() {
        let said = [0.2, 3.1, 9.9, 11.0, 42.0, 88.0, 95.0, 200.0].map(about);
        use About::{Minutes, Seconds};
        let expected = [
            Seconds(1),
            Seconds(4),
            Seconds(10),
            Seconds(15),
            Seconds(45),
            Seconds(90),
            Minutes(2),
            Minutes(3),
        ];
        assert_eq!(said, expected);
        assert_eq!(about(f32::NAN), Seconds(1));
    }

    #[test]
    fn the_panel_says_what_the_lens_needs() {
        use aurora_i18n::tr;
        assert!(Here::default().lines().is_empty());
        let here = Here {
            seconds: Some(12.0),
            moving: true,
            sharp_at: Some(5.51),
            ..Default::default()
        };
        let f = format!("f/{}", aurora_i18n::number_text("5.6"));
        assert_eq!(
            here.lines(),
            [
                tr!("photo-true-lens-seconds", seconds = 15),
                tr!("photo-true-lens-freeze").to_owned(),
                tr!("photo-true-lens-group", aperture = f),
            ]
        );
        // with the quick blur, only why
        let why = |why| Here { why: Some(why), ..here }.lines();
        assert_eq!(why(Why::Effect), [tr!("photo-true-lens-effect")]);
        assert_eq!(why(Why::Held), [tr!("photo-true-lens-held")]);
        assert!(why(Why::Pano).is_empty());
    }

    #[test]
    fn something_in_the_way_makes_the_lens_smaller() {
        assert_eq!(room(0.3, |_| true), 1.0);
        let wall = |at: f32| move |r: f32| r < at;
        let some = room(0.3, wall(0.2));
        assert!((0.4..=0.67).contains(&some), "{some}");
        assert!(0.3 * some < 0.2);
        // against the glass: a hole that sees through nothing
        assert!(room(0.3, |_| false) <= 0.1);
        assert!(room(0.3, |_| false) > 0.0);
    }

    #[test]
    fn several_people_are_as_sharp_as_each_other() {
        let s = midway(2.0, 6.0);
        assert!((s - 3.0).abs() < 1e-5, "{s}");
        assert!((midway(4.0, 4.0) - 4.0).abs() < 1e-6);
        let settings = dof::Settings {
            f_number: 1.4,
            ..Default::default()
        };
        let view = dof::View::window(0.9, 1350);
        let lens = dof::lens(&settings, s, view, false);
        let circle = |lens: &DepthOfField, z| dof::coc(lens.coc_scale, s, z, f32::MAX).abs();
        assert!((circle(&lens, 2.0) - circle(&lens, 6.0)).abs() < 0.01);
        assert!(circle(&lens, 2.0) > 3.0);
        let f = sharp_at(&lens, 1.4, 2.0, 6.0).expect("they are blurred");
        let closed = dof::Settings { f_number: f, ..settings };
        let circle = circle(&dof::lens(&closed, s, view, false), 2.0);
        assert!((circle - SHARP).abs() < 0.02, "f/{f}: {circle} px");
        assert_eq!(sharp_at(&lens, 1.4, s, s), None);
        assert_eq!(sharp_at(&dof::lens(&closed, s, view, false), f, 2.2, 5.0), None);
    }
}

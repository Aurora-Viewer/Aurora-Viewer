//! When a frame lights each pixel once (object.wgsl `fs_once`) instead of
//! each face (the forward pass).
//!
//! A card shades by groups of two by two pixels: a triangle a pixel or two
//! wide pays for pixels it does not cover, so a crowd of detailed avatars is
//! lit about twice for each pixel seen. The shade-once pass lights them once,
//! for a price that follows the size of the picture (its targets are written,
//! then read back whole): it wins with many triangles for each pixel and
//! loses with few. The choice therefore follows the solid triangles in view
//! for each pixel of the world. Both passes draw the same picture but for
//! rounding (docs/TESTING.md, `AURORA_SHADE_ONCE`), so that the change does
//! not show.

use std::time::{Duration, Instant};

/// Solid triangles in view for each pixel of the world from which the
/// shade-once pass is taken, and under which it is left. Apart, so that a
/// camera that turns around the limit does not change the pass each second.
/// Set for the old cards, which have the most to win: on a GTX 660 the pass
/// won 2.8 ms of 20 at 0.4, 8.5 of 31 at 0.8, 16 of 50 at 2, 35 of 97 at
/// 4.5, and lost about 1 of 10 in a scene without a crowd (0.04). On an RTX
/// 3090 the two were even at 0.8 with every effect off, at 1.4 with them; it
/// lost 0.1 to 0.15 ms under that, and won 0.2 ms at 1.8, 0.5 ms at 3.1.
const TAKEN_FROM: f64 = 0.6;
const LEFT_UNDER: f64 = 0.4;

/// How long the scene has to stay on the other side before the pass changes.
const HOLD: Duration = Duration::from_secs(1);

/// How long the targets are kept unused before their video memory is given
/// back: an avatar walking in and out does not make them anew each time.
const KEPT_UNUSED: Duration = Duration::from_secs(60);

/// The draw records `ThinOut::b` can name (object.wgsl `ONCE_RECORD`).
pub(crate) const RECORDS: u64 = 0x1f_ffff + 1;

/// `AURORA_SHADE_ONCE`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Mode {
    /// By the scene (default).
    Scene,
    /// `0`: the forward pass.
    Off,
    /// `1`: wherever it can.
    On,
    /// `alt`: every other so many seconds (`AURORA_ALT_SECONDS`, 5).
    Alternate(u64),
}

impl Mode {
    fn parse(value: Option<&str>, seconds: Option<&str>) -> Self {
        match value.map(str::trim) {
            Some("0") => Self::Off,
            Some("1") => Self::On,
            Some("alt") => Self::Alternate(seconds.and_then(|v| v.trim().parse().ok()).unwrap_or(5).max(1)),
            _ => Self::Scene,
        }
    }

    pub(crate) fn from_env() -> Self {
        static MODE: std::sync::OnceLock<Mode> = std::sync::OnceLock::new();
        *MODE.get_or_init(|| {
            let read = |name| std::env::var(name).ok();
            Self::parse(read("AURORA_SHADE_ONCE").as_deref(), read("AURORA_ALT_SECONDS").as_deref())
        })
    }
}

/// What a frame has that the shade-once pass does not light, or not as
/// closely as the forward pass.
#[derive(Clone, Copy, Default)]
pub(crate) struct Limits {
    /// More than one sample.
    pub multisampled: bool,
    /// The sun's shadows without the prepass's normals, which the faces'
    /// planes go with (`set_shadow_surface`).
    pub shadows_alone: bool,
    /// The prepass cuts the faces at a portal.
    pub portal: bool,
    /// Water or snow on some avatar (`eval_material`), its faces not drawn
    /// apart from the others (gpu_cull.rs `BIN_WEATHER`).
    pub wet_avatars: bool,
    /// Terrain drawn through a mask.
    pub terrain_mask: bool,
    /// The world is drawn smaller than the window: its textures are read
    /// with a bias (`fsr::mip_bias`), which a card applies to the steps it
    /// takes itself and not as closely to those it is given.
    pub mip_bias: bool,
    /// `AURORA_TANGENTS=derivative`: the frame of a normal map keeps the
    /// lengths of its axes, which the pass does not carry.
    pub derived_tangents: bool,
    /// A photo, or a tile of one: drawn once, at a size of its own, where
    /// time does not count.
    pub still: bool,
    /// The draw records of the scene.
    pub records: u64,
}

impl Limits {
    pub(crate) fn fits(self) -> bool {
        let refused = self.multisampled
            || self.shadows_alone
            || self.portal
            || self.wet_avatars
            || self.terrain_mask
            || self.mip_bias
            || self.derived_tangents
            || self.still;
        !refused && self.records <= RECORDS
    }
}

/// One opportunity as a scene fills. Before the pass asks for the
/// images, keep them for at most 15 seconds of loading, and
/// six seconds near the limit, plus the confirmation already under
/// way. A refusal or a competing allocation takes priority immediately.
#[derive(Default)]
pub(crate) enum Reservation {
    #[default]
    Available,
    Waiting {
        since: Instant,
        tight_since: Option<(Instant, u64)>,
    },
    Done,
    Sparse(Instant),
    Upload(Instant),
}

impl Reservation {
    /// A busy scene can follow a quiet one at the same window size.
    /// Require a full idle interval below the preparation threshold
    /// before trying again, even if a reservation failed or was returned.
    pub(crate) fn follow(&mut self, choice: &Choice, now: Instant) {
        match *self {
            Self::Done if !choice.gathering => *self = Self::Sparse(now),
            Self::Sparse(since) if now.saturating_duration_since(since) >= KEPT_UNUSED => *self = Self::Available,
            Self::Sparse(_) if choice.gathering => *self = Self::Done,
            _ => {}
        }
    }

    pub(crate) fn waiting(&self) -> bool {
        matches!(self, Self::Waiting { .. })
    }

    pub(crate) fn rebuilt(&self, same_order: bool) -> Self {
        match *self {
            Self::Upload(at) => Self::Upload(at),
            Self::Available => Self::Available,
            Self::Sparse(at) if same_order => Self::Sparse(at),
            _ if same_order => Self::Done,
            _ => Self::Available,
        }
    }

    fn upload_grace() -> Duration {
        crate::gpu_alloc::Backoff::FIRST + Duration::from_secs(1)
    }

    /// Only for the original refusal. Tickets from a retry are outside
    /// the interval, even if several frames still report this release.
    pub(crate) fn retry_window(
        (released, until): (Instant, Instant),
        now: Instant,
        last_full: impl FnOnce() -> Option<Instant>,
    ) -> Option<(Instant, Instant)> {
        if now < until || now >= released + Self::upload_grace() {
            return None;
        }
        let full = last_full()?;
        (full <= released).then_some((full, until))
    }

    /// A growth can be refused just as the pass asks for the images.
    /// Leave room through the first growth backoff (two seconds, plus
    /// a second to submit). Mesh tickets have their own, longer delay.
    /// Do not delay the other optional effects.
    pub(crate) fn yield_to_upload(&mut self, now: Instant, full: Option<Instant>) -> bool {
        match *self {
            Self::Waiting { since, .. } => {
                let Some(at) = full.filter(|at| *at >= since) else {
                    return false;
                };
                // A worker can report the refusal after the frame took
                // its timestamp. The release cannot precede that refusal.
                *self = Self::Upload(now.max(at));
                true
            }
            Self::Upload(at) if now.saturating_duration_since(at) < Self::upload_grace() => true,
            Self::Upload(_) => {
                *self = Self::Done;
                false
            }
            _ => false,
        }
    }

    /// Keep room for another pair when loading first enters the last
    /// tenth of the budget. A sudden shortage gives the images back.
    /// Only gradual growth at a stable or rising budget can finish the
    /// wait. Small changes in the estimate (seen up to 384 KiB plus a few
    /// bytes) can interrupt loading. Allow 512 KiB below the high, only
    /// when keeping images we already have and the other limits allow it.
    pub(crate) fn fits(&self, room: crate::vram::AheadRoom, bytes: u64) -> bool {
        const DRIFT: u64 = 512 << 10;
        match self {
            Self::Available => room.allowance >= bytes,
            Self::Waiting { tight_since, .. } => {
                room.free >= bytes
                    || (room.tight && room.can_wait && tight_since.is_some_and(|(_, budget)| budget.saturating_sub(room.budget) <= DRIFT))
            }
            _ => false,
        }
    }

    pub(crate) fn made(&mut self, early: bool, now: Instant) {
        *self = if early {
            Self::Waiting {
                since: now,
                tight_since: None,
            }
        } else {
            Self::Done
        };
    }

    /// Stop reserving the images, without changing how the pass uses
    /// images it would have made on demand.
    /// A pause or a request for other targets can precede the usual
    /// pressure check. Keep the same grace on a quick return.
    pub(crate) fn interrupt(&mut self, now: Instant, full: Option<Instant>) {
        if self.waiting() && !self.yield_to_upload(now, full) {
            self.cancel();
        }
    }

    fn cancel(&mut self) -> bool {
        if !self.waiting() {
            return false;
        }
        *self = Self::Done;
        true
    }

    pub(crate) fn release(&mut self, now: Instant, needed: bool, room: Option<crate::vram::AheadRoom>, choice: &Choice) -> bool {
        let Self::Waiting { since, tight_since } = self else { return false };
        if needed {
            *self = Self::Done;
            return false;
        }
        if let Some(room) = room
            && now.saturating_duration_since(*since) < Duration::from_secs(15)
        {
            if !room.tight {
                *tight_since = None;
                return false;
            }
            // The last frame may already have crossed the threshold.
            // Finish that confirmation instead of discarding the images
            // only to allocate them again in the very next frames.
            let grace = Duration::from_secs(6) + if choice.changing.is_some() { HOLD } else { Duration::ZERO };
            let (start, high) = tight_since.get_or_insert((now, room.budget));
            *high = (*high).max(room.budget);
            if now.saturating_duration_since(*start) < grace {
                return false;
            }
        }
        self.cancel()
    }
}

/// The pass of the frames, from one to the next.
#[derive(Default)]
pub(crate) struct Choice {
    /// The scene has the triangles for it.
    dense: bool,
    /// Enough opaque work to consider reserving the targets while the
    /// scene is still loading. This never selects a different pass.
    gathering: bool,
    /// Since when it is on the other side.
    changing: Option<Instant>,
    /// The last frame was one it can light (`Limits`), so that its targets
    /// are not made for nothing.
    fits: bool,
    /// The last frame took the pass.
    taken: bool,
    /// Since when the targets have gone unused.
    unused: Option<Instant>,
}

impl Choice {
    /// Follows the solid triangles in view of the last frame, for each of
    /// the `pixels` of the world.
    pub(crate) fn follow(&mut self, triangles: u64, pixels: u64, now: Instant) {
        let density = triangles as f64 / pixels.max(1) as f64;
        self.gathering = density >= LEFT_UNDER / 2.0;
        let dense = density >= if self.dense { LEFT_UNDER } else { TAKEN_FROM };
        if dense == self.dense {
            self.changing = None;
        } else if now.saturating_duration_since(*self.changing.get_or_insert(now)) >= HOLD {
            self.dense = dense;
            self.changing = None;
        }
    }

    /// Whether the frame asks for the pass, if it can light it.
    pub(crate) fn wanted(&self, mode: Mode) -> bool {
        match mode {
            Mode::Scene => self.dense,
            Mode::Off => false,
            Mode::On => true,
            Mode::Alternate(seconds) => {
                let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
                now.map_or(0, |t| t.as_secs()) / seconds % 2 == 1
            }
        }
    }

    /// Reserve during loading, before the one second confirmation. The
    /// actual draw still goes through wanted() and the current frame's limits.
    pub(crate) fn may_prepare(&self, mode: Mode) -> bool {
        mode == Mode::Scene && self.fits && self.gathering && !self.dense
    }

    /// Whether to make its targets, when they are missing.
    pub(crate) fn makes_targets(&self, mode: Mode) -> bool {
        self.fits && self.wanted(mode)
    }

    /// The pass of this frame, noted for the next one.
    pub(crate) fn takes(&mut self, mode: Mode, limits: Limits) -> bool {
        let takes = limits.fits() && self.wanted(mode);
        // (a photo says nothing of the view's next frame)
        if !limits.still {
            self.fits = limits.fits();
            self.taken = takes;
        }
        takes
    }

    /// Whether the targets, used by the last frame or not, are to be let go.
    pub(crate) fn lets_go(&mut self, now: Instant) -> bool {
        if self.taken {
            self.unused = None;
            return false;
        }
        let since = *self.unused.get_or_insert(now);
        let over = now.saturating_duration_since(since) >= KEPT_UNUSED;
        if over {
            self.unused = None;
        }
        over
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PIXELS: u64 = 1920 * 1080;

    fn triangles(density: f64) -> u64 {
        (density * PIXELS as f64) as u64
    }

    #[test]
    fn the_modes_are_read_from_their_names() {
        let mode = |value| Mode::parse(value, None);
        assert_eq!(mode(None), Mode::Scene);
        assert_eq!(mode(Some("")), Mode::Scene);
        assert_eq!(mode(Some("auto")), Mode::Scene);
        assert_eq!(mode(Some(" 0 ")), Mode::Off);
        assert_eq!(mode(Some("1")), Mode::On);
        assert_eq!(mode(Some("alt")), Mode::Alternate(5));
        assert_eq!(Mode::parse(Some("alt"), Some("30")), Mode::Alternate(30));
        // (never a division by zero)
        assert_eq!(Mode::parse(Some("alt"), Some("0")), Mode::Alternate(1));
    }

    #[test]
    fn a_dense_scene_takes_the_pass_after_a_moment() {
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let mut choice = Choice::default();
        choice.follow(triangles(12.0), PIXELS, at(0));
        assert!(!choice.wanted(Mode::Scene), "not at the first frame");
        choice.follow(triangles(12.0), PIXELS, at(990));
        assert!(!choice.wanted(Mode::Scene));
        choice.follow(triangles(12.0), PIXELS, at(1000));
        assert!(choice.wanted(Mode::Scene));
        // a glance at the sky does not leave it, an empty scene does
        choice.follow(0, PIXELS, at(1100));
        choice.follow(triangles(12.0), PIXELS, at(1900));
        choice.follow(0, PIXELS, at(2200));
        assert!(choice.wanted(Mode::Scene));
        choice.follow(0, PIXELS, at(3200));
        assert!(!choice.wanted(Mode::Scene));
    }

    #[test]
    fn between_the_two_limits_the_pass_stays_as_it_is() {
        let start = Instant::now();
        let between = triangles((TAKEN_FROM + LEFT_UNDER) / 2.0);
        for (first, dense) in [(0, false), (triangles(12.0), true)] {
            let mut choice = Choice::default();
            for s in 0..3 {
                choice.follow(first, PIXELS, start + Duration::from_secs(s));
            }
            for s in 3..60 {
                choice.follow(between, PIXELS, start + Duration::from_secs(s));
                assert_eq!(choice.wanted(Mode::Scene), dense);
            }
        }
    }

    #[test]
    fn a_picture_without_pixels_is_no_division_by_zero() {
        let mut choice = Choice::default();
        let start = Instant::now();
        choice.follow(0, 0, start);
        choice.follow(0, 0, start + HOLD);
        assert!(!choice.wanted(Mode::Scene));
    }

    #[test]
    fn a_frame_the_pass_cannot_light_keeps_the_forward_pass() {
        let plain = Limits {
            records: 40_000,
            ..Default::default()
        };
        assert!(plain.fits());
        let refusals: [fn(&mut Limits); 9] = [
            |l| l.multisampled = true,
            |l| l.shadows_alone = true,
            |l| l.portal = true,
            |l| l.wet_avatars = true,
            |l| l.terrain_mask = true,
            |l| l.mip_bias = true,
            |l| l.derived_tangents = true,
            |l| l.still = true,
            |l| l.records = RECORDS + 1,
        ];
        for refuse in refusals {
            let mut limits = plain;
            refuse(&mut limits);
            assert!(!limits.fits());
            assert!(!Choice::default().takes(Mode::On, limits));
        }
        assert!(Choice::default().takes(Mode::On, plain));
        assert!(!Choice::default().takes(Mode::Off, plain));
        // the word of a pixel holds them all, and no lit pixel reads as an
        // empty one: its hand is never ONCE_HAND_PIXEL
        let object = include_str!("shaders/object.wgsl");
        assert!(object.contains(&format!("const ONCE_RECORD: u32 = {:#x}u;", RECORDS - 1)));
        assert!(object.contains(&format!("const ONCE_FRONT: u32 = {RECORDS:#x}u;")));
    }

    /// The G-buffer the traced reflections read is the forward pass's: the
    /// roughness of a grainy map, and the depth a polished face is seen from.
    #[test]
    fn the_lit_pixels_keep_what_the_reflections_read() {
        let object = include_str!("shaders/object.wgsl").replace("\r\n", "\n");
        let body = |name: &str| crate::blend_tests::shader_function(&object, name, &[]);
        for name in ["eval_material_base", "once_material_noinline"] {
            assert!(
                body(name).contains("m.own_roughness = grain_roughness(rec, m.roughness, in.uv_n,"),
                "{name}"
            );
        }
        assert!(body("eye_clip").contains("f32(rank) * LAYER_DEPTH_STEP"));
        let shade = body("once_shade");
        assert!(shade.contains("(1.0 + rank * LAYER_DEPTH_STEP)"));
        assert!(shade.contains("vec4<f32>(in.clip.xy, depth, bitcast<f32>(b.w))"));
        assert!(body("fs_once_g").contains("o.gbuf = gbuffer(s);"));
    }

    /// The normal the prepass stores for a pixel, read back by the lighting
    /// pass, both through their production functions: exact along the axes,
    /// a hair away elsewhere. In a compute pass, where a Mac was right with
    /// `pack2x16snorm` too: only a drawn frame shows the fault it had in the
    /// prepass.
    #[test]
    fn a_stored_normal_comes_back_as_it_was_gpu() {
        let object = include_str!("shaders/object.wgsl").replace("\r\n", "\n");
        let functions: String = ["oct_encode", "once_oct_decode", "once_normal_bits", "once_normal"]
            .map(|name| crate::blend_tests::shader_function(&object, name, &[]))
            .concat();
        let source = format!("{functions}fn rule(v: vec4<f32>) -> f32 {{ return once_normal(once_normal_bits(v.xyz))[u32(v.w)]; }}");
        let mut normals = Vec::new();
        for x in -4..=4 {
            for y in -4..=4 {
                for z in -4..=4 {
                    if (x, y, z) != (0, 0, 0) {
                        normals.push(glam::Vec3::new(x as f32, y as f32, z as f32).normalize());
                    }
                }
            }
        }
        let inputs: Vec<[f32; 4]> = normals
            .iter()
            .flat_map(|n| [0.0, 1.0, 2.0].map(|axis| [n.x, n.y, n.z, axis]))
            .collect();
        let Some(values) = crate::blend_tests::evaluate(&source, &inputs) else {
            return;
        };
        for (n, back) in normals.iter().zip(values.as_chunks::<3>().0) {
            let back = glam::Vec3::from_array(*back);
            let along_an_axis = n.abs().max_element() == 1.0;
            let allowed = if along_an_axis { 0.0 } else { 1e-4 };
            assert!((back - *n).length() <= allowed, "{n} came back as {back}");
        }
    }

    #[test]
    fn the_targets_are_made_only_where_the_pass_can_light() {
        let fits = Limits::default();
        let msaa = Limits {
            multisampled: true,
            ..fits
        };
        let photo = Limits { still: true, ..fits };
        let mut choice = Choice::default();
        assert!(!choice.makes_targets(Mode::On), "not before a frame said it fits");
        choice.takes(Mode::On, fits);
        assert!(choice.makes_targets(Mode::On));
        assert!(!choice.makes_targets(Mode::Off));
        choice.takes(Mode::On, photo);
        assert!(choice.makes_targets(Mode::On), "a photo changes nothing");
        choice.takes(Mode::On, msaa);
        assert!(!choice.makes_targets(Mode::On));
    }

    #[test]
    fn loading_can_prepare_images_without_switching_the_pass() {
        let now = Instant::now();
        let mut choice = Choice::default();
        choice.follow(triangles(0.25), PIXELS, now);
        assert!(!choice.may_prepare(Mode::Scene), "no previous frame");
        assert!(!choice.takes(Mode::Scene, Limits::default()));
        assert!(choice.may_prepare(Mode::Scene));
        assert!(!choice.makes_targets(Mode::Scene));
        for mode in [Mode::Off, Mode::On, Mode::Alternate(5)] {
            assert!(!choice.may_prepare(mode));
        }
        choice.takes(
            Mode::Scene,
            Limits {
                multisampled: true,
                ..Default::default()
            },
        );
        assert!(!choice.may_prepare(Mode::Scene));
        choice.takes(Mode::Scene, Limits::default());
        choice.follow(triangles(0.1), PIXELS, now);
        assert!(!choice.may_prepare(Mode::Scene));
        choice.follow(PIXELS, PIXELS, now);
        assert!(choice.may_prepare(Mode::Scene));
        assert!(!choice.makes_targets(Mode::Scene));
        choice.follow(PIXELS, PIXELS, now + HOLD);
        assert!(!choice.may_prepare(Mode::Scene));
        assert!(choice.makes_targets(Mode::Scene));
    }

    #[test]
    fn a_reservation_is_tried_once_and_gives_way_to_the_view() {
        use Reservation::*;
        let start = Instant::now();
        let mut slot = Reservation::default();
        assert!(matches!(slot, Available));
        assert!(!slot.cancel());
        slot.made(false, start);
        assert!(matches!(slot, Done), "no retry of a failed reservation");
        slot.made(true, start);
        assert!(slot.waiting());
        assert!(slot.release(start, false, None, &Choice::default()), "Exact needs room");
        assert!(matches!(slot, Done));
        assert!(!slot.cancel());
        slot.made(true, start);
        assert!(!slot.release(start + HOLD, true, None, &Choice::default()));
        assert!(matches!(slot, Done), "needed by the ordinary pass");
        assert!(!slot.cancel(), "ordinary targets keep their idle interval");
    }

    #[test]
    fn the_same_exact_pool_does_not_buy_a_second_attempt() {
        use Reservation::*;
        let at = Instant::now();
        let mut slot = Reservation::default();
        assert!(matches!(slot.rebuilt(true), Available));
        slot.made(true, at);
        assert!(matches!(slot.rebuilt(true), Done));
        slot.interrupt(at, None);
        assert!(matches!(slot.rebuilt(true), Done));
        assert!(matches!(slot.rebuilt(false), Available));
        assert!(matches!(Sparse(at).rebuilt(true),Sparse(t) if t==at));
        for same in [false, true] {
            assert!(matches!(Upload(at).rebuilt(same),Upload(t) if t==at));
        }
    }

    #[test]
    fn a_refusal_before_first_use_leaves_room_for_the_next_growth() {
        let start = Instant::now();
        let mut slot = Reservation::default();
        slot.made(true, start + HOLD);
        assert!(!slot.yield_to_upload(start + HOLD, Some(start)));
        let refused = start + HOLD * 2;
        assert!(slot.yield_to_upload(refused, Some(refused)));
        assert!(!slot.waiting());
        assert!(slot.yield_to_upload(refused + Duration::from_secs(2), None));
        assert!(!slot.yield_to_upload(refused + Duration::from_secs(3), None));
        assert!(!slot.yield_to_upload(refused + Duration::from_secs(4), Some(refused)));
        assert!(matches!(slot, Reservation::Done));
    }

    #[test]
    fn a_refusal_racing_the_clock_still_gets_one_retry_window() {
        let start = Instant::now();
        let now = start + HOLD;
        let refused = now + Duration::from_micros(10);
        let mut slot = Reservation::default();
        slot.made(true, start);
        assert!(slot.yield_to_upload(now, Some(refused)));
        let Reservation::Upload(at) = slot else { unreachable!() };
        let retry = refused + crate::gpu_alloc::Backoff::FIRST;
        assert_eq!(
            Reservation::retry_window((at, retry), retry, || Some(refused)),
            Some((refused, retry))
        );
        assert!(Reservation::retry_window((at, retry), retry, || Some(refused + HOLD)).is_none());
    }

    #[test]
    fn only_a_current_release_can_advance_retries_after_the_growth_backoff() {
        let full = Instant::now();
        let released = full + Duration::from_millis(4);
        let retry = released + crate::gpu_alloc::Backoff::FIRST;
        let window = |now| Reservation::retry_window((released, retry), now, || Some(full));
        assert!(window(retry - Duration::from_millis(1)).is_none());
        assert_eq!(window(retry), Some((full, retry)));
        assert_eq!(window(retry + Duration::from_millis(999)), Some((full, retry)));
        assert!(window(retry + Duration::from_secs(1)).is_none());
        assert!(Reservation::retry_window((released, retry), retry, || Some(released + Duration::from_millis(1))).is_none());
    }

    #[test]
    fn early_growth_excludes_the_tickets_it_issues() {
        let full = Instant::now();
        let released = full + Duration::from_millis(5);
        let ready = full + Duration::from_millis(140);
        let window = |now, since| Reservation::retry_window((released, ready), now, || Some(since));
        assert!(window(released, full).is_none());
        assert_eq!(window(ready, full), Some((full, ready)));
        assert_eq!(window(ready + HOLD, full), Some((full, ready)));
        assert!(window(ready + HOLD, ready).is_none());
        assert!(window(released + Reservation::upload_grace(), full).is_none());
        assert!(Reservation::retry_window((released, ready), released + Reservation::upload_grace(), || panic!("inactive")).is_none());
    }

    #[test]
    fn a_pause_during_a_refusal_keeps_the_grace_for_the_allocator() {
        let start = Instant::now();
        let mut slot = Reservation::default();
        slot.interrupt(start, Some(start));
        assert!(matches!(slot, Reservation::Available));
        slot.made(true, start + HOLD);
        slot.interrupt(start + HOLD, Some(start));
        assert!(matches!(slot, Reservation::Done));
        slot.made(true, start + HOLD);
        let refused = start + HOLD * 2;
        slot.interrupt(refused, Some(refused));
        assert!(!slot.waiting());
        slot.interrupt(refused + HOLD, None);
        assert!(slot.yield_to_upload(refused + Duration::from_secs(2), None));
        assert!(!slot.yield_to_upload(refused + Duration::from_secs(3), None));
    }

    #[test]
    fn small_changes_in_the_memory_estimate_do_not_restart_the_wait() {
        let start = Instant::now();
        let mut slot = Reservation::default();
        slot.made(true, start);
        // Two consecutive samples from the same scene differed by 8 bytes.
        let room = crate::vram::AheadRoom {
            allowance: 0,
            free: 70 << 20,
            tight: true,
            budget: 1_645_697_432,
            can_wait: true,
        };
        let images = 1920 * 1017 * 32;
        assert!(!slot.release(start, false, Some(room), &Choice::default()));
        let mut close = crate::vram::AheadRoom { free: 0, ..room };
        close.budget -= 8;
        assert!(slot.fits(close, images));
        // The budget changed by 384 KiB plus two bytes during
        // a real upload. Completed images still have room to wait.
        close.budget = room.budget - (384 << 10) - 2;
        assert!(slot.fits(close, images));
        close.budget = room.budget + (1 << 20);
        assert!(slot.fits(close, images));
        // Compare with the high reading. Small drops must not add
        // up to unlimited headroom or extend the grace.
        for n in 1..=16 {
            close.budget = room.budget - (n << 15);
            assert!(slot.fits(close, images));
            assert!(!slot.release(start + Duration::from_millis(n * 200), false, Some(close), &Choice::default()));
        }
        close.budget -= 1;
        assert!(!slot.fits(close, images));
        assert!(!slot.release(start + Duration::from_millis(5999), false, Some(room), &Choice::default()));
        assert!(slot.release(start + Duration::from_secs(6), false, Some(room), &Choice::default()));
    }

    #[test]
    fn falling_back_to_the_initial_budget_can_still_be_a_drop() {
        let start = Instant::now();
        let mut slot = Reservation::default();
        slot.made(true, start);
        let room = crate::vram::AheadRoom {
            allowance: 0,
            free: 70 << 20,
            tight: true,
            budget: 1550 << 20,
            can_wait: true,
        };
        let images = 60 << 20;
        assert!(!slot.release(start, false, Some(room), &Choice::default()));
        let higher = crate::vram::AheadRoom {
            budget: 1600 << 20,
            free: 20 << 20,
            ..room
        };
        assert!(slot.fits(higher, images));
        assert!(!slot.release(start + HOLD, false, Some(higher), &Choice::default()));
        assert!(!slot.fits(crate::vram::AheadRoom { free: 20 << 20, ..room }, images));
        assert!(slot.release(start + HOLD * 6, false, Some(higher), &Choice::default()));
    }

    #[test]
    fn only_a_gradual_rise_at_a_stable_budget_can_keep_the_reservation() {
        let start = Instant::now();
        let mut slot = Reservation::default();
        let mut room = crate::vram::AheadRoom {
            allowance: 0,
            free: 80,
            tight: true,
            budget: 1500 << 20,
            can_wait: true,
        };
        assert!(!slot.fits(room, 60));
        slot.made(true, start);
        assert!(slot.fits(room, 60));
        let tight = crate::vram::AheadRoom { free: 20, ..room };
        assert!(!slot.fits(tight, 60), "a sudden shortage gives priority to the meshes");
        assert!(!slot.release(start, false, Some(room), &Choice::default()));
        assert!(slot.fits(tight, 60));
        assert!(!slot.fits(
            crate::vram::AheadRoom {
                budget: 1499 << 20,
                ..tight
            },
            60
        ));
        // The budget changes while a second pair would still fit.
        // A later shortage must not get a fresh grace at the new budget.
        let changed = crate::vram::AheadRoom {
            budget: 1499 << 20,
            free: 70,
            ..room
        };
        assert!(slot.fits(changed, 60));
        assert!(!slot.release(start + HOLD, false, Some(changed), &Choice::default()));
        assert!(!slot.fits(crate::vram::AheadRoom { free: 20, ..changed }, 60));
        assert!(!slot.fits(crate::vram::AheadRoom { can_wait: false, ..tight }, 60));
        room.tight = false;
        assert!(!slot.release(start + HOLD, false, Some(room), &Choice::default()));
        assert!(!slot.fits(tight, 60), "a new rise needs its own headroom");
    }

    #[test]
    fn unused_reservations_age_faster_when_memory_stays_tight() {
        let room = |tight| {
            Some(crate::vram::AheadRoom {
                allowance: 0,
                free: 80,
                tight,
                budget: 1500,
                can_wait: true,
            })
        };
        let start = Instant::now();
        let mut slot = Reservation::default();
        slot.made(true, start);
        assert!(!slot.release(start, false, room(true), &Choice::default()));
        assert!(!slot.release(start + HOLD * 2, false, room(false), &Choice::default()));
        assert!(!slot.release(start + HOLD * 3, false, room(true), &Choice::default()));
        assert!(!slot.release(start + HOLD * 8, false, room(true), &Choice::default()));
        assert!(slot.release(start + HOLD * 9, false, room(true), &Choice::default()));
        assert!(!slot.waiting());
        slot.made(true, start);
        assert!(!slot.release(start + Duration::from_secs(14), false, room(false), &Choice::default()));
        assert!(slot.release(start + Duration::from_secs(15), false, room(false), &Choice::default()));
        assert!(!slot.waiting());
    }

    #[test]
    fn tight_memory_allows_one_last_confirmation_but_not_another_wait() {
        let start = Instant::now();
        let tight = Some(crate::vram::AheadRoom {
            allowance: 0,
            free: 80,
            tight: true,
            budget: 1500,
            can_wait: true,
        });
        let mut slot = Reservation::default();
        let mut choice = Choice::default();
        slot.made(true, start);
        assert!(!slot.release(start, false, tight, &choice));
        let near = start + Duration::from_millis(5900);
        choice.follow(PIXELS, PIXELS, near);
        assert!(!slot.release(near + HOLD / 2, false, tight, &choice));
        assert!(slot.release(near + HOLD / 2, false, None, &choice), "Exact still goes first");
        slot.made(true, start);
        assert!(!slot.release(start, false, tight, &choice));
        assert!(slot.release(start + Duration::from_secs(6) + HOLD, false, tight, &choice));
        slot.made(true, start);
        assert!(!slot.release(start + Duration::from_secs(13), false, tight, &choice));
        assert!(slot.release(start + Duration::from_secs(15), false, tight, &choice));
    }

    #[test]
    fn only_a_sustained_quiet_view_rearms_a_reservation() {
        let start = Instant::now();
        let mut slot = Reservation::Done;
        let mut choice = Choice::default();
        choice.follow(PIXELS / 4, PIXELS, start);
        slot.follow(&choice, start + KEPT_UNUSED);
        assert!(matches!(slot, Reservation::Done));
        let quiet = start + KEPT_UNUSED;
        choice.follow(0, PIXELS, quiet);
        slot.follow(&choice, quiet);
        let back = quiet + KEPT_UNUSED / 2;
        choice.follow(PIXELS / 4, PIXELS, back);
        slot.follow(&choice, back);
        assert!(matches!(slot, Reservation::Done));
        choice.follow(0, PIXELS, back);
        slot.follow(&choice, back);
        slot.follow(&choice, quiet + KEPT_UNUSED);
        assert!(!matches!(slot, Reservation::Available));
        slot.follow(&choice, back + KEPT_UNUSED);
        assert!(matches!(slot, Reservation::Available));
    }

    #[test]
    fn unused_targets_are_let_go_after_a_while() {
        let start = Instant::now();
        let mut choice = Choice::default();
        assert!(!choice.lets_go(start));
        assert!(!choice.lets_go(start + KEPT_UNUSED / 2));
        choice.takes(Mode::On, Limits::default());
        assert!(!choice.lets_go(start + KEPT_UNUSED));
        choice.takes(Mode::Off, Limits::default());
        assert!(!choice.lets_go(start + KEPT_UNUSED));
        assert!(choice.lets_go(start + KEPT_UNUSED * 2));
        assert!(!choice.lets_go(start + KEPT_UNUSED * 2));
    }
}

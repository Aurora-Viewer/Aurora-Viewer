//! Ray tracing put aside while the video memory is full (#7166).
//!
//! Ray tracing's render targets are made with the world's, as one set, and a
//! refused set shows the interface alone. When the memory has no room for the
//! set with them but has for the world, the frames are drawn as if ray tracing
//! were turned off (`Backend::make_room`), until there is room for it again
//! ([`RtAside::due`]). The user's setting is left as it is.
//!
//! What is here only decides when to try again; the renderer does the rest.

use crate::RayTracing;
use std::time::{Duration, Instant};

/// The bytes of a texture of one level and one sample.
pub(crate) fn texture_bytes(texture: &wgpu::Texture) -> u64 {
    let texel = texture.format().block_copy_size(None).unwrap_or(4);
    u64::from(texture.width()) * u64::from(texture.height()) * u64::from(texel)
}

/// What the user asks to be traced, and the grid of the traced indirect light
/// (`RtTuning::gi_step`), which sets the size of its targets.
pub(crate) type Asked = (RayTracing, u32);

/// Whether ray tracing is aside, and when it may come back.
#[derive(Debug, Default)]
pub(crate) struct RtAside {
    aside: Option<Aside>,
    /// How long the last wait was, and when ray tracing came back after it:
    /// put aside again soon after, it waits longer ([`Self::put`]).
    wait: Duration,
    back: Option<Instant>,
}

#[derive(Debug, Clone, Copy)]
struct Aside {
    /// What was asked: a change is a try at once.
    asked: Asked,
    /// The memory its targets take, and the pixels they were for.
    bytes: u64,
    pixels: u64,
    /// The pixels of the view a smaller one is measured against
    /// ([`RtAside::sized`]).
    seen: u64,
    /// The last time it was refused: only a reading of the memory begun after
    /// it counts, the ones before were taken with its targets in place.
    refused: Instant,
    /// When the world's targets were last made again ([`RtAside::remade`]).
    remade: Option<Instant>,
}

impl RtAside {
    /// The first wait, and the longest.
    const FIRST: Duration = Duration::from_secs(10);
    const LONGEST: Duration = Duration::from_secs(300);
    /// Back for that long, it starts from the first wait when it is refused
    /// again: the place or another program changed, not the same squeeze.
    const HELD: Duration = Duration::from_secs(300);
    /// Room asked beyond its targets: for Ray Reconstruction's own, which come
    /// back with them, for the levels it builds of the scene, and for what the
    /// frames go on allocating.
    const MARGIN: u64 = 256 << 20;
    /// The wait once the user made room: longer than the steps of a window or
    /// a slider being dragged, so that one try follows the last of them. And
    /// the pause after the world's targets were made again ([`Self::remade`]).
    const SOONER: Duration = Duration::from_secs(1);

    pub fn on(&self) -> bool {
        self.aside.is_some()
    }

    /// Ray tracing goes aside: its targets, `bytes` for `pixels`, were in a
    /// set the memory refused. True when it had come back a short while ago
    /// only: it then waits longer than the last time.
    pub fn put(&mut self, asked: Asked, bytes: u64, pixels: u64, now: Instant) -> bool {
        let again = self.back.take().is_some_and(|back| now.duration_since(back) < Self::HELD);
        self.wait = if again { self.longer() } else { Self::FIRST };
        self.aside = Some(Aside {
            asked,
            bytes,
            pixels,
            seen: pixels,
            refused: now,
            remade: None,
        });
        again
    }

    /// The world's targets were made again. Those before them may hold their
    /// room a moment longer: a try beside both would be refused for that alone
    /// and lengthen the wait. No try for [`Self::SOONER`], nor on a reading of
    /// the memory begun before.
    pub fn remade(&mut self, now: Instant) {
        if let Some(aside) = &mut self.aside {
            aside.remade = Some(now);
        }
    }

    /// The user asks for `asked`: another choice than the one put aside is
    /// tried at once, as when nothing had been refused.
    pub fn asks(&mut self, asked: Asked) {
        if self.aside.is_some_and(|a| a.asked != asked) {
            *self = Self::default();
        }
    }

    /// The world is drawn at `pixels`: at clearly fewer than before, its
    /// targets need less, and the wait is over ([`Self::sooner`]). (DLSS may
    /// draw at a slightly other size without Ray Reconstruction: no room made.)
    pub fn sized(&mut self, pixels: u64, now: Instant) {
        let Some(aside) = &mut self.aside else { return };
        if pixels > aside.seen {
            aside.seen = pixels;
        } else if pixels < aside.seen - aside.seen / 20 {
            aside.seen = pixels;
            self.sooner(now);
        }
    }

    /// The user made room: the next reading of the memory with room for its
    /// targets brings it back, however long it had still to wait.
    pub fn sooner(&mut self, now: Instant) {
        if let Some(aside) = &mut self.aside {
            aside.refused = now;
            self.wait = Self::SOONER;
        }
    }

    /// The memory its targets need at `pixels`, with the margin.
    fn need(aside: &Aside, pixels: u64) -> u64 {
        let bytes = u128::from(aside.bytes) * u128::from(pixels) / u128::from(aside.pixels.max(1));
        u64::try_from(bytes).unwrap_or(u64::MAX).saturating_add(Self::MARGIN)
    }

    /// Ray tracing may be tried again in a view of `pixels`: its wait is over,
    /// and the memory `free` (in bytes, and when that reading began) has room
    /// for it. Where the memory cannot be read, the wait alone decides. (Free
    /// by the budget the driver reports now, `VideoMemoryProbe::free_reported`:
    /// a rise of a moment costs one refused try, and a longer wait.)
    pub fn due(&self, pixels: u64, free: Option<(i64, Instant)>, now: Instant) -> bool {
        self.aside.is_some_and(|a| {
            let since = a.remade.map_or(a.refused, |remade| remade.max(a.refused));
            now.duration_since(a.refused) >= self.wait
                && a.remade.is_none_or(|remade| now.duration_since(remade) >= Self::SOONER)
                && free.is_none_or(|(free, began)| began > since && u64::try_from(free).is_ok_and(|free| free >= Self::need(&a, pixels)))
        })
    }

    /// Tried, and refused again: it stays aside, for longer.
    pub fn refused(&mut self, now: Instant) {
        self.wait = self.longer();
        if let Some(aside) = &mut self.aside {
            aside.refused = now;
        }
    }

    /// Tried, and there is room: it comes back.
    pub fn back(&mut self, now: Instant) {
        self.aside = None;
        self.back = Some(now);
    }

    fn longer(&self) -> Duration {
        (self.wait * 2).clamp(Self::FIRST, Self::LONGEST)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: Asked = (
        RayTracing {
            shadows: true,
            lights: true,
            indirect: true,
            reflections: true,
        },
        2,
    );
    const SUN: Asked = (
        RayTracing {
            shadows: true,
            lights: false,
            indirect: false,
            reflections: false,
        },
        2,
    );
    const GB: u64 = 1 << 30;
    const VIEW: u64 = 3840 * 2160;

    fn seconds(s: u64) -> Duration {
        Duration::from_secs(s)
    }

    fn room(bytes: u64, began: Instant) -> Option<(i64, Instant)> {
        Some((bytes as i64, began))
    }

    #[test]
    fn it_comes_back_once_its_wait_is_over_and_there_is_room() {
        let t = Instant::now();
        let mut rt = RtAside::default();
        assert!(!rt.on() && !rt.due(VIEW, room(8 * GB, t), t), "nothing aside");
        assert!(!rt.put(ALL, 2 * GB, VIEW, t));
        assert!(rt.on());
        let later = t + seconds(11);
        assert!(!rt.due(VIEW, room(8 * GB, t + seconds(1)), t + seconds(5)), "its wait first");
        assert!(rt.due(VIEW, room(8 * GB, t + seconds(1)), later));
        assert!(
            !rt.due(VIEW, room(2 * GB, t + seconds(1)), later),
            "its targets alone fill the card again"
        );
        assert!(rt.due(VIEW, room(2 * GB + RtAside::MARGIN, t + seconds(1)), later));
        assert!(!rt.due(VIEW, Some((-1, t + seconds(1))), later), "past the budget");
        assert!(!rt.due(VIEW, room(8 * GB, t), later), "a reading of before it left");
        assert!(rt.due(VIEW, None, later), "no reading: the wait alone");
        rt.back(later);
        assert!(!rt.on());
    }

    #[test]
    fn a_smaller_view_needs_less_room() {
        let t = Instant::now();
        let mut rt = RtAside::default();
        rt.put(ALL, 2 * GB, VIEW, t);
        let free = room(GB, t + seconds(1));
        assert!(!rt.due(VIEW, free, t + seconds(11)));
        assert!(rt.due(VIEW / 4, free, t + seconds(11)));
    }

    #[test]
    fn it_does_not_come_and_go() {
        let t = Instant::now();
        let mut rt = RtAside::default();
        rt.put(ALL, GB, VIEW, t);
        // refused again soon after each return: each wait twice the last
        let mut now = t;
        let mut waits = Vec::new();
        for _ in 0..8 {
            let since = now;
            while !rt.due(VIEW, None, now) {
                now += seconds(1);
            }
            waits.push(now.duration_since(since).as_secs());
            rt.back(now);
            now += seconds(2);
            assert!(rt.put(ALL, GB, VIEW, now), "again, right after it came back");
        }
        assert_eq!(waits, [10, 20, 40, 80, 160, 300, 300, 300]);
        // held long enough, it starts again from the first
        now += seconds(300);
        rt.back(now);
        now += RtAside::HELD;
        assert!(!rt.put(ALL, GB, VIEW, now));
        assert!(rt.due(VIEW, None, now + RtAside::FIRST));
    }

    #[test]
    fn a_refused_try_waits_longer_and_for_a_new_reading() {
        let t = Instant::now();
        let mut rt = RtAside::default();
        rt.put(ALL, GB, VIEW, t);
        let tried = t + seconds(10);
        rt.refused(tried);
        assert!(rt.on());
        assert!(!rt.due(VIEW, None, tried + seconds(19)));
        assert!(rt.due(VIEW, None, tried + seconds(20)));
        assert!(!rt.due(VIEW, room(8 * GB, tried), tried + seconds(20)));
    }

    /// Room that comes for a moment only: tried once, refused, and the next
    /// try waits longer, also when there seems to be room again. Meanwhile the
    /// world is drawn without ray tracing (`Backend::with_rt_aside`).
    #[test]
    fn room_of_a_moment_costs_one_try_and_a_longer_wait() {
        let t = Instant::now();
        let mut rt = RtAside::default();
        rt.put(ALL, 2 * GB, VIEW, t);
        // no room for minutes: nothing is tried, the wait does not grow
        assert!((11..200).all(|s| !rt.due(VIEW, room(GB, t + seconds(s)), t + seconds(s))));
        let mut now = t + seconds(200);
        for wait in [20, 40, 80] {
            assert!(rt.due(VIEW, room(8 * GB, now), now), "a rise, tried at once");
            // gone again before its targets were made
            rt.refused(now);
            assert!(rt.on(), "the world is drawn on without it");
            let early = now + seconds(wait - 1);
            assert!(!rt.due(VIEW, room(8 * GB, early), early), "{wait} s to wait");
            now += seconds(wait);
            assert!(!rt.due(VIEW, room(GB, now), now), "no room: not tried");
        }
        // it stays: back at the first reading
        assert!(rt.due(VIEW, room(8 * GB, now), now));
        rt.back(now);
        assert!(!rt.on());
    }

    #[test]
    fn it_is_not_tried_beside_targets_that_still_go() {
        let t = Instant::now();
        let mut rt = RtAside::default();
        rt.put(ALL, GB, VIEW, t);
        // the window resized just as the wait ends: not in that frame, whose
        // world's old targets are still held
        let end = t + RtAside::FIRST;
        let before = room(4 * GB, t + seconds(5));
        rt.remade(end);
        assert!(!rt.due(VIEW, before, end) && !rt.due(VIEW, None, end));
        // a moment later, on a reading of what is left
        let later = end + RtAside::SOONER;
        assert!(!rt.due(VIEW, before, later));
        assert!(rt.due(VIEW, room(4 * GB, end + RtAside::SOONER / 2), later));
        assert!(rt.due(VIEW, None, later));
    }

    #[test]
    fn room_made_by_hand_ends_the_wait() {
        let t = Instant::now();
        let long = |now| {
            let mut rt = RtAside::default();
            rt.put(ALL, 2 * GB, VIEW, now);
            for _ in 0..6 {
                rt.refused(now);
            }
            assert!(!rt.due(VIEW, None, now + seconds(299)), "minutes to wait");
            rt
        };
        // a smaller world, at the next reading that has room for it
        let mut rt = long(t);
        let now = t + seconds(20);
        rt.sized(VIEW, now);
        assert!(!rt.due(VIEW, room(8 * GB, now + seconds(1)), now + seconds(1)), "the same size");
        rt.sized(VIEW / 4, now);
        assert!(!rt.due(VIEW / 4, room(8 * GB, t), now), "read before");
        assert!(!rt.due(VIEW / 4, room(GB / 2, now + seconds(1)), now + seconds(1)), "no room yet");
        assert!(rt.due(VIEW / 4, room(GB, now + seconds(2)), now + seconds(2)));
        // a larger one waits, and is what a smaller one is measured against
        let mut rt = long(t);
        rt.sized(VIEW * 2, now);
        assert!(!rt.due(VIEW * 2, None, now + seconds(1)));
        rt.sized(VIEW, now + seconds(1));
        assert!(rt.due(VIEW, None, now + seconds(2)));
        // dragged smaller step by step: one try, after the last step
        let mut rt = long(t);
        let mut drag = now;
        for step in 1..=10 {
            drag += Duration::from_millis(200);
            rt.sized(VIEW * (20 - step) / 20, drag);
            assert!(!rt.due(VIEW, None, drag), "in the middle of the drag");
        }
        assert!(rt.due(VIEW, None, drag + seconds(1)));
        // a size of DLSS's own, without Ray Reconstruction, is no room made
        let mut rt = long(t);
        rt.sized(VIEW * 97 / 100, now);
        assert!(!rt.due(VIEW, None, now + seconds(10)));
        // the textures' memory lowered
        let mut rt = long(t);
        rt.sooner(now);
        assert!(rt.due(VIEW, room(3 * GB, now + seconds(1)), now + seconds(1)));
        // refused all the same, it waits again
        rt.refused(now + seconds(1));
        assert!(!rt.due(VIEW, None, now + seconds(10)) && rt.due(VIEW, None, now + seconds(11)));
        // and nothing is aside for a world made smaller at any other time
        let mut rt = RtAside::default();
        rt.sized(VIEW, now);
        rt.sooner(now);
        assert!(!rt.on() && !rt.due(VIEW, None, now));
    }

    #[test]
    fn another_choice_by_hand_is_tried_at_once() {
        let t = Instant::now();
        let mut rt = RtAside::default();
        rt.put(ALL, GB, VIEW, t);
        rt.asks(ALL);
        assert!(rt.on(), "the same choice, at every frame");
        rt.asks(SUN);
        assert!(!rt.on());
        rt.put(SUN, GB, VIEW, t);
        rt.asks(Asked::default());
        assert!(!rt.on(), "turned off");
        rt.put(ALL, GB, VIEW, t);
        rt.asks((ALL.0, 4));
        assert!(!rt.on(), "a lower quality, which takes less");
        // and what it had waited is forgotten
        rt.put(ALL, GB, VIEW, t);
        assert!(rt.due(VIEW, None, t + RtAside::FIRST));
    }
}

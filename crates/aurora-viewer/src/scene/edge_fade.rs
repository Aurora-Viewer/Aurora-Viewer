//! Objects fading at the draw distance (Preferences › Graphics, Aurora's own,
//! on by default): an object that comes within it, or goes past it, does so
//! over a moment. Firestorm draws it whole or not at all.
//!
//! The GPU's culling keeps how much of each face is gone
//! (`aurora_render::gpu_cull::edge_fade`) and the shaders leave it out
//! (object.wgsl `edge_out`). Avatars, what they wear and rigged meshes are
//! left whole, and so is everything with the CPU lists (`AURORA_CPU_CULL=1`).
//! An object that arrives (a region's objects streaming in as one explores)
//! fades in the same way once its shape is there (`Arrivals`), under the
//! rez effect's grid or grey while its textures load (rez.rs). Firestorm
//! pops it in.

use std::collections::HashMap;
use std::time::{Duration, Instant};

/// An arrival whose shape has not come in that long is forgotten: it
/// appears at once when it does.
const SHAPE_WAIT: Duration = Duration::from_secs(30);

/// Whether the objects fade: `AURORA_OBJECT_FADE` (1 or 0) over the setting.
pub fn on(setting: bool) -> bool {
    static FORCED: std::sync::OnceLock<Option<bool>> = std::sync::OnceLock::new();
    let forced = *FORCED.get_or_init(|| forced(std::env::var("AURORA_OBJECT_FADE").ok().as_deref()));
    forced.unwrap_or(setting)
}

fn forced(value: Option<&str>) -> Option<bool> {
    match value.map(str::trim) {
        Some("1") => Some(true),
        Some("0") => Some(false),
        _ => None,
    }
}

#[derive(Default)]
pub struct EdgeFade {
    pub on: bool,
    last: Option<Instant>,
}

impl EdgeFade {
    /// This frame's fade (`GpuCullView::edge`): zero while off.
    pub fn next(&mut self, draw_distance: f32, now: Instant) -> [f32; 2] {
        if !self.on {
            self.last = None;
            return [0.0; 2];
        }
        let dt = self.last.map_or(0.0, |t| now.saturating_duration_since(t).as_secs_f32());
        self.last = Some(now);
        aurora_render::gpu_cull::edge(draw_distance, dt)
    }
}

/// The instant the arrivals fade at, this frame; None: the sync's own. In the
/// photo mode's `frozen` world, whose instant never moves, they go on with the
/// clock (`real`): a prop dropped there stayed invisible until the thaw. They
/// hold at `last` between a photo's parts and a 360° snapshot's faces
/// (`still`), which must match. The Director's `film` keeps its own clock,
/// frozen world or not: they fade at its pace, not the rendering's.
pub fn arrivals_at(frozen: bool, film: bool, still: bool, last: Option<Instant>, real: Instant) -> Option<Instant> {
    if !frozen || film {
        None
    } else if still {
        last
    } else {
        Some(real)
    }
}

/// Objects that arrived, fading in from the moment their shape is there.
#[derive(Default)]
pub struct Arrivals {
    /// Arrived, no shape yet: since when.
    waiting: HashMap<usize, Instant>,
    /// Coming in: since when, and how much of it was still to come.
    coming: HashMap<usize, (Instant, u32)>,
}

impl Arrivals {
    /// Object `idx` was synced for the first time.
    pub fn arrived(&mut self, idx: usize, now: Instant) {
        self.coming.remove(&idx);
        self.waiting.insert(idx, now);
    }

    /// Its slot was let go.
    pub fn forget(&mut self, idx: usize) {
        self.waiting.remove(&idx);
        self.coming.remove(&idx);
    }

    /// This frame's: each object whose share still to come changed, with it
    /// (0 once it has all come). `shaped`: whether an object has faces.
    /// While the fade is off nothing comes in, and what was coming is there.
    pub fn step(&mut self, on: bool, now: Instant, shaped: impl Fn(usize) -> bool) -> Vec<(usize, u32)> {
        let mut changed = Vec::new();
        if !on {
            self.waiting.clear();
            changed.extend(self.coming.drain().map(|(idx, _)| (idx, 0)));
            return changed;
        }
        self.waiting.retain(|&idx, since| {
            if shaped(idx) {
                self.coming.insert(idx, (now, u32::MAX));
                return false;
            }
            now.saturating_duration_since(*since) < SHAPE_WAIT
        });
        self.coming.retain(|&idx, (since, was)| {
            let left = aurora_render::gpu_cull::arrival(now.saturating_duration_since(*since).as_secs_f32());
            if left != *was {
                *was = left;
                changed.push((idx, left));
            }
            left > 0
        });
        changed
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn an_arrival_fades_in_from_when_its_shape_comes() {
        let start = Instant::now();
        let mut a = Arrivals::default();
        a.arrived(4, start);
        assert!(a.step(true, start, |_| false).is_empty(), "no shape yet");
        let later = start + Duration::from_secs(2);
        let first = a.step(true, later, |_| true);
        assert_eq!(first, vec![(4, aurora_render::gpu_cull::EDGE_GONE)], "none of it shown at first");
        let half = a.step(true, later + Duration::from_millis(200), |_| true);
        assert!(half[0].1 > 0 && half[0].1 < aurora_render::gpu_cull::EDGE_GONE, "{half:?}");
        assert_eq!(a.step(true, later + Duration::from_secs(1), |_| true), vec![(4, 0)], "all there");
        assert!(a.step(true, later + Duration::from_secs(2), |_| true).is_empty(), "nothing more");
    }

    #[test]
    fn an_arrival_comes_in_while_the_photo_mode_holds_the_world_still() {
        let froze = Instant::now();
        let after = |ms| froze + Duration::from_millis(ms);
        let mut a = Arrivals::default();
        a.arrived(4, after(5_000));
        let mut at = None;
        let mut frame = |still: bool, ms: u64| {
            at = arrivals_at(true, false, still, at, after(ms));
            a.step(true, at.unwrap_or(froze), |_| true)
        };
        assert_eq!(frame(false, 5_000), vec![(4, aurora_render::gpu_cull::EDGE_GONE)]);
        let half = frame(false, 5_200);
        assert!(half[0].1 > 0 && half[0].1 < aurora_render::gpu_cull::EDGE_GONE, "{half:?}");
        assert!(frame(true, 5_900).is_empty(), "the same in every part of a photo");
        assert_eq!(frame(false, 6_500), vec![(4, 0)], "all there, the world still frozen");
        // the world moving, or the Director's film: the sync's instant
        assert_eq!(arrivals_at(false, false, false, Some(froze), after(1)), None);
        for frozen in [false, true] {
            assert_eq!(arrivals_at(frozen, true, false, Some(froze), after(1)), None, "a film: {frozen}");
        }
    }

    #[test]
    fn an_arrival_without_a_shape_is_forgotten_and_off_shows_everything() {
        let start = Instant::now();
        let mut a = Arrivals::default();
        a.arrived(1, start);
        assert!(a.step(true, start + SHAPE_WAIT, |_| false).is_empty());
        assert!(a.step(true, start + SHAPE_WAIT, |_| true).is_empty(), "forgotten: appears at once");
        a.arrived(2, start);
        a.step(true, start, |_| true);
        assert_eq!(a.step(false, start, |_| true), vec![(2, 0)], "turned off: there at once");
        a.arrived(3, start);
        a.forget(3);
        assert!(a.step(true, start, |_| true).is_empty());
    }

    #[test]
    fn the_variable_wins_over_the_setting() {
        assert_eq!(forced(None), None);
        assert_eq!(forced(Some(" 1 ")), Some(true));
        assert_eq!(forced(Some("0")), Some(false));
        assert_eq!(forced(Some("maybe")), None);
    }

    #[test]
    fn the_fade_follows_the_frames_and_stops_when_off() {
        let start = Instant::now();
        let mut fade = EdgeFade::default();
        assert_eq!(fade.next(128.0, start), [0.0; 2]);
        fade.on = true;
        assert!(fade.next(128.0, start)[0] > 0.0);
        let slow = fade.next(128.0, start + Duration::from_millis(100))[1];
        let fast = fade.next(128.0, start + Duration::from_millis(110))[1];
        assert!(slow > fast * 8.0, "{slow} {fast}");
        fade.on = false;
        assert_eq!(fade.next(128.0, start + Duration::from_millis(120)), [0.0; 2]);
    }
}

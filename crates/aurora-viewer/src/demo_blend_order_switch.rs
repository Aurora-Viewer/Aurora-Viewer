//! AURORA_DEMO_BLEND_ORDER_SWITCH=<frame>:<order>[,<frame>:<order>…]: the
//! order of transparent surfaces changed at those frames while the world
//! shows, as Preferences › Graphics would and, for the photo mode's own, the
//! photo window (orders of `AURORA_BLEND_ORDER`: 0 sorted, 1 to 4 exact, 5
//! stochastic, exact in a photo). The stochastic order's pipelines
//! are made the first time it is on (aurora-render's renderer.rs
//! `Backend::ensure_st`): the log gives the longest frame before each
//! change and after it, where a picture held by them shows (#4822).

use std::time::{Duration, Instant};

use crate::graphics_presets::BLEND_ORDER_STOCHASTIC;

/// Frames watched before the first change.
const BEFORE: u64 = 240;
/// Frames watched after a change, unless the next one comes first: long
/// enough for pipelines compiled with every cache empty.
const AFTER: u64 = 1800;

pub struct BlendOrderSwitch {
    /// The changes still to come, by frame.
    changes: Vec<(u64, u8)>,
    last: Option<Instant>,
    /// The longest frame of the watch going on (ms).
    longest: f32,
    /// The last change's frame and order, while its frames are watched.
    watched: Option<(u64, u8)>,
}

/// None when the variable is unset, or holds no change that can be read (a
/// bad one is skipped and logged).
pub fn from_env() -> Option<BlendOrderSwitch> {
    BlendOrderSwitch::new(parse(&std::env::var("AURORA_DEMO_BLEND_ORDER_SWITCH").ok()?))
}

fn parse(v: &str) -> Vec<(u64, u8)> {
    let mut out: Vec<(u64, u8)> = v
        .split(',')
        .map(str::trim)
        .filter(|e| !e.is_empty())
        .filter_map(|e| {
            let parsed = e.split_once(':').and_then(|(frame, order)| {
                let order = order.trim().parse().ok().filter(|o: &u8| *o <= BLEND_ORDER_STOCHASTIC)?;
                Some((frame.trim().parse().ok()?, order))
            });
            if parsed.is_none() {
                log::warn!("AURORA_DEMO_BLEND_ORDER_SWITCH: `{e}` skipped (expected <frame>:<order 0-5>)");
            }
            parsed
        })
        .collect();
    out.sort_by_key(|(frame, _)| *frame);
    out
}

impl BlendOrderSwitch {
    fn new(changes: Vec<(u64, u8)>) -> Option<Self> {
        (!changes.is_empty()).then_some(Self {
            changes,
            last: None,
            longest: 0.0,
            watched: None,
        })
    }

    /// Once per frame: the order to change to now, if any. `held`: how long
    /// the render thread has held the last picture (`Renderer::stalled_for`),
    /// while the window's own frames go on and look short.
    pub fn tick(&mut self, frame: u64, now: Instant, held: Option<Duration>) -> Option<u8> {
        let spent = self.last.replace(now).map_or(Duration::ZERO, |t| now.duration_since(t));
        let spent = spent.max(held.unwrap_or_default()).as_secs_f32() * 1000.0;
        let next = self.changes.first().copied();
        if self.watched.is_some() || next.is_some_and(|(at, _)| frame + BEFORE > at) {
            self.longest = self.longest.max(spent);
        }
        let change = next.filter(|(at, _)| frame >= *at);
        if let Some((since, order)) = self.watched
            && (change.is_some() || frame >= since + AFTER)
        {
            log::info!(
                "demo blend order: the longest of the {} frames after order {order} was chosen took {:.1} ms",
                frame - since,
                self.longest
            );
            self.watched = None;
            self.longest = 0.0;
        } else if change.is_some() {
            log::info!("demo blend order: the longest frame before the change took {:.1} ms", self.longest);
            self.longest = 0.0;
        }
        let (_, order) = change?;
        self.changes.remove(0);
        log::info!("demo blend order: order {order} chosen at frame {frame}");
        self.watched = Some((frame, order));
        Some(order)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_sorted_and_skips_bad_entries() {
        assert_eq!(parse("900:5, 700:0,x:3,800:6,1000:"), vec![(700, 0), (900, 5)]);
        assert!(BlendOrderSwitch::new(parse("")).is_none());
    }

    #[test]
    fn each_change_comes_once_and_its_longest_frame_is_kept() {
        let mut d = BlendOrderSwitch::new(parse("700:5,1000:0")).expect("two changes");
        let start = Instant::now();
        let mut changes = Vec::new();
        for frame in 0..4000u64 {
            // the frame that starts at 700 is held for half a second
            let ms = frame * 4 + if frame > 700 { 500 } else { 0 };
            if let Some(order) = d.tick(frame, start + Duration::from_millis(ms), None) {
                changes.push((frame, order));
            }
            if frame == 999 {
                assert!((d.longest - 504.0).abs() < 0.01, "{}", d.longest);
            }
            if frame == 1001 {
                assert!((d.longest - 4.0).abs() < 0.01, "{}", d.longest);
            }
        }
        assert_eq!(changes, vec![(700, 5), (1000, 0)]);
        assert!(d.watched.is_none(), "the last watch ends");
    }

    #[test]
    fn a_picture_held_while_the_window_goes_on_counts_whole() {
        let mut d = BlendOrderSwitch::new(parse("10:5")).expect("a change");
        let start = Instant::now();
        for frame in 0..200u64 {
            let held = (50..150).contains(&frame).then(|| Duration::from_millis((frame - 49) * 16));
            d.tick(frame, start + Duration::from_millis(frame * 16), held);
        }
        assert!((d.longest - 1600.0).abs() < 0.01, "{}", d.longest);
    }
}

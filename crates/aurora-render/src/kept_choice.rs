//! Whether the sun's cascades are kept (held_cascades.rs), chosen from the
//! GPU's own pass timings.
//!
//! A kept cascade costs a copy of its layer at every frame, whatever stands
//! in it: where little stands still in the light, or on a card whose fill
//! rate is low, drawing the cascade whole is quicker. What wins depends on
//! the place and on the card, so nothing is assumed: now and then a short
//! trial draws a few frames the other way, and the cascades go the way
//! that took the GPU less time. A trial is four blocks of frames, the way
//! in use, the other, the other, the way in use, so that a load that drifts
//! during it weighs on both alike (as depth_choice.rs does for the depth
//! pass). While the answer stays the same the trials space out.
//!
//! A card that does not time its passes never starts a trial and keeps its
//! cascades. `AURORA_KEPT_SUN=1` keeps them without trials, `0` never keeps
//! them (docs/TESTING.md).

use std::time::{Duration, Instant};

/// The frames of one block of a trial, and those left out at its start:
/// the first frames of a way pay for the change (the layers made again).
const BLOCK: u32 = 12;
const WARM: u32 = 4;
const TIMED: usize = (BLOCK - WARM) as usize;
/// The frames a finished trial waits for its last timings (they come back
/// a few frames late, renderer.rs `GpuTimer`).
const LATE: u32 = 6;
/// Before the first trial, and between two: doubled while the answer stays
/// the same, up to the most of the way in use. Cascades drawn whole are
/// tried again sooner: they are what a walk into a town changes.
const FIRST: Duration = Duration::from_secs(3);
const WAIT: Duration = Duration::from_secs(15);
const WAIT_KEPT_MOST: Duration = Duration::from_secs(120);
const WAIT_WHOLE_MOST: Duration = Duration::from_secs(30);
/// The other way wins when it is quicker by this share, and by this much
/// (ms): two ways that cost the same do not take turns.
const MARGIN: f32 = 0.1;
const MARGIN_MS: f32 = 0.02;
/// The two blocks of one way agree within this share, and this much (ms):
/// otherwise the load changed during the trial, and it says nothing.
const ALIKE: f32 = 0.25;
const ALIKE_MS: f32 = 0.02;

/// `AURORA_KEPT_SUN`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Mode {
    /// `0`: never kept.
    Off,
    /// `1`, `check`, `part`: always kept.
    On,
    /// Kept where the timings say it is quicker.
    Measured,
}

pub(crate) fn mode() -> Mode {
    static MODE: std::sync::OnceLock<Mode> = std::sync::OnceLock::new();
    *MODE.get_or_init(|| mode_of(std::env::var("AURORA_KEPT_SUN").ok().as_deref()))
}

fn mode_of(value: Option<&str>) -> Mode {
    match value {
        Some("0") => Mode::Off,
        Some("1" | "check" | "check-ways" | "part") => Mode::On,
        _ => Mode::Measured,
    }
}

/// What a frame was drawn as, for its timing when it comes back.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) struct Tag {
    /// The trial it belongs to (0: none).
    trial: u32,
    turn: u32,
}

struct Trial {
    id: u32,
    /// The frames it has drawn.
    turn: u32,
    /// The shadow passes' time of each timed frame of each block (0: not
    /// come back).
    ms: [[f32; TIMED]; 4],
}

impl Trial {
    /// The time of the way in use and of the other, when the trial tells.
    fn told(&self) -> Option<(f32, f32)> {
        let mut blocks = [0.0f32; 4];
        for (block, ms) in blocks.iter_mut().zip(&self.ms) {
            let mut came: Vec<f32> = ms.iter().copied().filter(|&t| t > 0.0).collect();
            if came.len() < TIMED / 2 {
                return None;
            }
            came.sort_unstable_by(f32::total_cmp);
            *block = came[came.len() / 2];
        }
        let [a, b, c, d] = blocks;
        let alike = |x: f32, y: f32| (x - y).abs() <= ALIKE * x.min(y) + ALIKE_MS;
        (alike(a, d) && alike(b, c)).then_some(((a + d) * 0.5, (b + c) * 0.5))
    }
}

/// What a trial found (`Choice::frame`), for the log.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) struct Verdict {
    /// The shadow passes' time with the cascades kept, and drawn whole (ms).
    pub kept_ms: f32,
    pub whole_ms: f32,
    pub keep: bool,
}

pub(crate) struct Choice {
    keep: bool,
    /// A timing came back: the card times its passes.
    timed: bool,
    trials: u32,
    trial: Option<Trial>,
    /// When the next trial starts (none: `FIRST` after the next frame).
    next: Option<Instant>,
    wait: Duration,
}

impl Default for Choice {
    fn default() -> Self {
        Choice {
            keep: true,
            timed: false,
            trials: 0,
            trial: None,
            next: None,
            wait: WAIT,
        }
    }
}

impl Choice {
    /// A frame that can keep its cascades: whether it does, the tag its
    /// timing comes back with (`record`), and what a trial that ended found.
    pub(crate) fn frame(&mut self, now: Instant) -> (bool, Tag, Option<Verdict>) {
        let next = *self.next.get_or_insert(now + FIRST);
        if self.trial.is_none() && self.timed && now >= next {
            self.trials = self.trials.wrapping_add(1).max(1);
            self.trial = Some(Trial {
                id: self.trials,
                turn: 0,
                ms: [[0.0; TIMED]; 4],
            });
        }
        let mut verdict = None;
        if let Some(t) = &mut self.trial {
            let turn = t.turn;
            t.turn += 1;
            if turn < 4 * BLOCK {
                let other = matches!(turn / BLOCK, 1 | 2);
                return (self.keep != other, Tag { trial: t.id, turn }, None);
            }
            if turn >= 4 * BLOCK + LATE {
                verdict = self.decide(now);
            }
        }
        (self.keep, Tag { trial: 0, turn: 0 }, verdict)
    }

    /// The frame cannot keep its cascades (no shadows, no GPU culling): a
    /// trial under way says nothing.
    pub(crate) fn idle(&mut self) {
        self.trial = None;
        self.next = None;
    }

    /// The shadow passes' time of a frame `frame` tagged.
    pub(crate) fn record(&mut self, tag: Tag, ms: f32) {
        if !(ms > 0.0 && ms.is_finite()) {
            return;
        }
        self.timed = true;
        let Some(t) = self.trial.as_mut().filter(|t| t.id == tag.trial) else {
            return;
        };
        let (block, at) = ((tag.turn / BLOCK) as usize, tag.turn % BLOCK);
        if block < 4 && at >= WARM {
            t.ms[block][(at - WARM) as usize] = ms;
        }
    }

    fn decide(&mut self, now: Instant) -> Option<Verdict> {
        let told = self.trial.take()?.told();
        let verdict = told.map(|(used, other)| {
            let (kept_ms, whole_ms) = if self.keep { (used, other) } else { (other, used) };
            let turn = other < used - (MARGIN * used).max(MARGIN_MS);
            Verdict {
                kept_ms,
                whole_ms,
                keep: self.keep != turn,
            }
        });
        self.wait = match verdict {
            Some(v) if v.keep == self.keep => (self.wait * 2).min(if self.keep { WAIT_KEPT_MOST } else { WAIT_WHOLE_MOST }),
            _ => WAIT,
        };
        if let Some(v) = verdict {
            self.keep = v.keep;
        }
        self.next = Some(now + self.wait);
        verdict
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Runs `choice` for `frames` frames 10 ms apart from `now`, each timed
    /// by `cost(kept)` and read back `late` frames after it was drawn.
    fn run(choice: &mut Choice, now: &mut Instant, frames: u32, late: usize, cost: impl Fn(bool, u32) -> f32) -> Vec<Verdict> {
        let mut verdicts = Vec::new();
        let mut sent = std::collections::VecDeque::new();
        for i in 0..frames {
            *now += Duration::from_millis(10);
            let (kept, tag, verdict) = choice.frame(*now);
            verdicts.extend(verdict);
            sent.push_back((tag, cost(kept, i)));
            if sent.len() > late {
                let (tag, ms) = sent.pop_front().expect("a frame");
                choice.record(tag, ms);
            }
        }
        verdicts
    }

    #[test]
    fn the_variable_names_the_three_modes() {
        assert_eq!(mode_of(None), Mode::Measured);
        assert_eq!(mode_of(Some("0")), Mode::Off);
        assert_eq!(mode_of(Some("1")), Mode::On);
        assert_eq!(mode_of(Some("check")), Mode::On);
        assert_eq!(mode_of(Some("part")), Mode::On);
        assert_eq!(mode_of(Some("check-ways")), Mode::On);
        assert_eq!(mode_of(Some("yes")), Mode::Measured);
    }

    #[test]
    fn the_cascades_go_the_way_that_takes_the_gpu_less_time() {
        // an empty place: the copy of the layers is all there is to pay
        let (mut choice, mut now) = (Choice::default(), Instant::now());
        let verdicts = run(&mut choice, &mut now, 1000, 2, |kept, _| if kept { 0.09 } else { 0.02 });
        assert_eq!(
            verdicts.first(),
            Some(&Verdict {
                kept_ms: 0.09,
                whole_ms: 0.02,
                keep: false
            })
        );
        assert!(!choice.keep);
        // ... and a town reached later: kept again at the next trial
        let verdicts = run(&mut choice, &mut now, 3200, 2, |kept, _| if kept { 0.4 } else { 1.5 });
        assert!(verdicts.last().is_some_and(|v| v.keep) && choice.keep);
        // the same answer again and again: the trials space out
        let before = choice.wait;
        let verdicts = run(&mut choice, &mut now, 20_000, 2, |kept, _| if kept { 0.4 } else { 1.5 });
        assert!(verdicts.iter().all(|v| v.keep) && verdicts.len() >= 2);
        assert!(choice.wait > before && choice.wait <= WAIT_KEPT_MOST);
    }

    #[test]
    fn a_trial_draws_the_other_way_in_its_two_middle_blocks_only() {
        let (mut choice, mut now) = (Choice::default(), Instant::now());
        assert!(choice.frame(now).0);
        choice.record(Tag { trial: 0, turn: 0 }, 1.0);
        now += FIRST;
        let mut kept = Vec::new();
        for _ in 0..4 * BLOCK + LATE + 2 {
            now += Duration::from_millis(10);
            kept.push(choice.frame(now).0);
        }
        let b = BLOCK as usize;
        assert!(kept[..b].iter().all(|&k| k) && kept[3 * b..].iter().all(|&k| k));
        assert!(kept[b..3 * b].iter().all(|&k| !k));
        // no timing came back: the trial told nothing, and nothing changed
        assert!(choice.keep && choice.trial.is_none() && choice.wait == WAIT);
    }

    #[test]
    fn two_ways_that_cost_the_same_do_not_take_turns() {
        let (mut choice, mut now) = (Choice::default(), Instant::now());
        let verdicts = run(&mut choice, &mut now, 6000, 2, |kept, _| if kept { 0.50 } else { 0.47 });
        assert!(!verdicts.is_empty() && verdicts.iter().all(|v| v.keep));
        // by the share, on a heavy scene; by the time, on a light one
        let (mut choice, mut now) = (Choice::default(), Instant::now());
        let verdicts = run(&mut choice, &mut now, 6000, 2, |kept, _| if kept { 0.030 } else { 0.015 });
        assert!(!verdicts.is_empty() && verdicts.iter().all(|v| v.keep));
    }

    #[test]
    fn a_load_that_changes_during_a_trial_says_nothing() {
        // the scene grows heavier frame after frame, as on arrival: the
        // first and the last block of one way no longer agree
        let (mut choice, mut now) = (Choice::default(), Instant::now());
        let verdicts = run(&mut choice, &mut now, 500, 2, |kept, i| {
            (if kept { 0.09 } else { 0.02 }) + i.saturating_sub(300) as f32 * 0.01
        });
        assert!(verdicts.is_empty() && choice.keep && choice.trial.is_none());
        assert_eq!(choice.wait, WAIT);
    }

    #[test]
    fn a_card_that_times_nothing_keeps_its_cascades_without_trials() {
        let (mut choice, mut now) = (Choice::default(), Instant::now());
        for _ in 0..2000 {
            now += Duration::from_millis(10);
            let (kept, tag, verdict) = choice.frame(now);
            assert!(kept && tag.trial == 0 && verdict.is_none());
        }
    }

    #[test]
    fn frames_that_cannot_keep_end_a_trial_and_late_timings_are_left_out() {
        let (mut choice, mut now) = (Choice::default(), Instant::now());
        run(&mut choice, &mut now, 320, 2, |_, _| 1.0);
        let stale = choice
            .trial
            .as_ref()
            .map(|t| Tag { trial: t.id, turn: WARM })
            .expect("a trial under way");
        choice.idle();
        assert!(choice.trial.is_none() && choice.next.is_none());
        // the next trial is another: a timing of the old one is not its own
        let verdicts = run(&mut choice, &mut now, 300 + BLOCK / 2, 2, |_, _| 1.0);
        assert!(verdicts.is_empty());
        let trial = choice.trial.as_ref().expect("the next trial");
        assert_ne!(trial.id, stale.trial);
        choice.record(stale, 9.0);
        assert!(choice.trial.as_ref().is_some_and(|t| t.ms.iter().flatten().all(|&ms| ms != 9.0)));
        // timings that come back many frames late still find their frames
        let (mut choice, mut now) = (Choice::default(), Instant::now());
        let verdicts = run(&mut choice, &mut now, 1000, 5, |kept, _| if kept { 0.09 } else { 0.02 });
        assert!(verdicts.first().is_some_and(|v| !v.keep));
    }
}

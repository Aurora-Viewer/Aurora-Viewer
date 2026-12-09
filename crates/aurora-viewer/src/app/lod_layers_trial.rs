//! A trial of the layers that would merge into the face under them
//! (scene/worn_layers.rs), started from the bar of AURORA_LOD_REPAIR_BAR:
//! the scene hides them and shows them by turns (`Scene::hide_layers`),
//! [`HALVES`] turns of [`half`] each, and the frames of each turn are kept
//! once what it changed has settled (its first third is left out). What
//! hiding them saves is the most that merging them could: a merged layer
//! costs nothing more to draw than the face it went into. The picture is
//! wrong while they are hidden: this is a measure, not a way to draw.

use aurora_render::GpuElement;
use std::time::{Duration, Instant};

/// The turns of a trial: the layers are shown in the even ones, hidden in
/// the odd ones.
pub const HALVES: u32 = 8;
/// How long a turn lasts, unless `AURORA_LOD_LAYERS_HALF` says otherwise.
const HALF: Duration = Duration::from_secs(30);
const ELEMENTS: usize = GpuElement::ALL.len();

/// `AURORA_LOD_LAYERS_HALF=<seconds>`: how long a turn lasts (30 s), for a
/// demo to run a whole trial in a few seconds.
pub fn half() -> Duration {
    std::env::var("AURORA_LOD_LAYERS_HALF")
        .ok()
        .and_then(|v| v.trim().parse::<f32>().ok())
        .filter(|s| s.is_finite())
        .map_or(HALF, |s| Duration::from_secs_f32(s.clamp(0.5, 600.0)))
}

/// A frame as a trial keeps it.
#[derive(Clone, Copy, Debug, Default)]
pub struct Frame {
    pub ms: f32,
    /// The time of the graphics card, and its share by kind of element
    /// (`RenderStats::gpu_ms`, `gpu_elements`).
    pub gpu_ms: Option<f32>,
    pub elements: Option<[f32; ELEMENTS]>,
    pub triangles: u64,
    /// Triangles of the blended faces (`RenderStats::blend_triangles`).
    pub blended: u64,
}

/// The frames kept of one or several turns.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Sum {
    frames: u32,
    ms: f64,
    gpu_frames: u32,
    gpu_ms: f64,
    element_frames: u32,
    elements: [f64; ELEMENTS],
    triangles: f64,
    blended: f64,
}

impl Sum {
    fn add(&mut self, frame: &Frame) {
        if !frame.ms.is_finite() || frame.ms <= 0.0 {
            return;
        }
        self.frames += 1;
        self.ms += f64::from(frame.ms);
        self.triangles += frame.triangles as f64;
        self.blended += frame.blended as f64;
        if let Some(gpu) = frame.gpu_ms.filter(|g| g.is_finite() && *g > 0.0) {
            self.gpu_frames += 1;
            self.gpu_ms += f64::from(gpu);
        }
        if let Some(elements) = frame.elements.filter(|e| e.iter().all(|ms| ms.is_finite() && *ms >= 0.0)) {
            self.element_frames += 1;
            for (sum, ms) in self.elements.iter_mut().zip(elements) {
                *sum += f64::from(ms);
            }
        }
    }

    fn join(&mut self, other: &Sum) {
        self.frames += other.frames;
        self.ms += other.ms;
        self.gpu_frames += other.gpu_frames;
        self.gpu_ms += other.gpu_ms;
        self.element_frames += other.element_frames;
        for (mine, theirs) in self.elements.iter_mut().zip(other.elements) {
            *mine += theirs;
        }
        self.triangles += other.triangles;
        self.blended += other.blended;
    }

    #[cfg(test)]
    fn frames(&self) -> u32 {
        self.frames
    }

    /// The mean time of a frame (ms): None without a frame.
    pub fn ms(&self) -> Option<f64> {
        (self.frames > 0).then(|| self.ms / f64::from(self.frames))
    }

    /// The mean time of the graphics card (ms): None when no frame gave
    /// one.
    pub fn gpu_ms(&self) -> Option<f64> {
        (self.gpu_frames > 0).then(|| self.gpu_ms / f64::from(self.gpu_frames))
    }

    /// The mean time of the graphics card for a kind of element (ms).
    pub fn element(&self, element: GpuElement) -> Option<f64> {
        let at = GpuElement::ALL.iter().position(|e| *e == element)?;
        (self.element_frames > 0).then(|| self.elements[at] / f64::from(self.element_frames))
    }

    /// The mean triangles of a frame, all of them and the blended ones.
    pub fn triangles(&self) -> (f64, f64) {
        let frames = f64::from(self.frames.max(1));
        (self.triangles / frames, self.blended / frames)
    }

    /// The means as the log writes them.
    fn text(&self) -> String {
        let Some(ms) = self.ms() else {
            return "no frame kept".to_owned();
        };
        let gpu = match self.gpu_ms() {
            Some(gpu) => {
                let parts: Vec<String> = GpuElement::ALL
                    .iter()
                    .filter_map(|e| Some(format!("{} {:.2}", e.key(), self.element(*e)?)))
                    .collect();
                if parts.is_empty() {
                    format!("{gpu:.2} ms")
                } else {
                    format!("{gpu:.2} ms ({})", parts.join(", "))
                }
            }
            None => "-".to_owned(),
        };
        let (triangles, blended) = self.triangles();
        format!(
            "{} frames, {:.1} fps, frame {ms:.2} ms, gpu {gpu}, {triangles:.0} triangles of which {blended:.0} blended",
            self.frames,
            1000.0 / ms.max(0.01)
        )
    }
}

/// What a frame did to a trial.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Step {
    Same,
    /// A turn started: the layers are hidden in it, or shown.
    Turn(bool),
    /// The last turn ended.
    Done,
}

/// A trial under way.
pub struct Trial {
    started: Instant,
    half: Duration,
    /// The turn of the last frame.
    at: u32,
    halves: [Sum; HALVES as usize],
}

impl Trial {
    /// A trial that starts at `now` with the layers shown.
    pub fn new(now: Instant, half: Duration) -> Trial {
        Trial {
            started: now,
            half: half.max(Duration::from_millis(1)),
            at: 0,
            halves: [Sum::default(); HALVES as usize],
        }
    }

    /// The layers are hidden in the odd turns.
    pub fn hides(turn: u32) -> bool {
        turn % 2 == 1
    }

    /// The turn under way, from 0.
    pub fn turn(&self) -> u32 {
        self.at
    }

    /// A frame ended at `now`: kept for its turn past the first third of
    /// it, unless a turn starts with it.
    pub fn frame(&mut self, now: Instant, frame: &Frame) -> Step {
        let elapsed = now.saturating_duration_since(self.started);
        let turn = (elapsed.as_secs_f64() / self.half.as_secs_f64()) as u32;
        if turn != self.at {
            if let Some(ended) = self.halves.get(self.at as usize) {
                log::info!(
                    "worn layers trial: turn {} of {HALVES}, layers {}: {}",
                    self.at + 1,
                    if Self::hides(self.at) { "hidden" } else { "shown" },
                    ended.text()
                );
            }
            self.at = turn;
            return if turn >= HALVES {
                Step::Done
            } else {
                Step::Turn(Self::hides(turn))
            };
        }
        let into = elapsed.saturating_sub(self.half * turn);
        if into >= self.half / 3
            && let Some(sum) = self.halves.get_mut(turn as usize)
        {
            sum.add(frame);
        }
        Step::Same
    }

    /// The frames kept so far, with the layers shown and hidden.
    pub fn result(&self) -> Tried {
        let mut tried = Tried::default();
        for (turn, sum) in self.halves.iter().enumerate() {
            if Self::hides(turn as u32) {
                tried.hidden.join(sum);
            } else {
                tried.shown.join(sum);
            }
        }
        tried
    }
}

/// The answer of a trial: the frames with the layers shown, and hidden.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Tried {
    pub shown: Sum,
    pub hidden: Sum,
}

impl Tried {
    /// How much less (negative) or more the hidden turns took than the
    /// shown ones, in percent: the time of the graphics card when it was
    /// measured on both sides, and whether it is; the time of the frame
    /// otherwise. None when a side kept no frame.
    pub fn change(&self) -> Option<(f64, bool)> {
        let percent = |hidden: f64, shown: f64| 100.0 * (hidden - shown) / shown.max(1e-6);
        match (self.hidden.gpu_ms(), self.shown.gpu_ms()) {
            (Some(hidden), Some(shown)) => Some((percent(hidden, shown), true)),
            _ => Some((percent(self.hidden.ms()?, self.shown.ms()?), false)),
        }
    }

    /// The answer in the log, with the `faces` the trial hid.
    pub fn log(&self, faces: usize) {
        log::info!(
            "worn layers trial: {faces} faces hidden by turns; shown: {}; hidden: {}; {}",
            self.shown.text(),
            self.hidden.text(),
            match self.change() {
                Some((percent, true)) => format!("the graphics card takes {percent:+.1} % without them"),
                Some((percent, false)) => format!("the frame takes {percent:+.1} % without them (no time of the graphics card)"),
                None => "nothing measured".to_owned(),
            }
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(ms: f32, gpu: f32, blended: u64) -> Frame {
        let mut elements = [0.0; ELEMENTS];
        elements[GpuElement::ALL.iter().position(|e| *e == GpuElement::Transparent).expect("element")] = gpu * 0.5;
        Frame {
            ms,
            gpu_ms: Some(gpu),
            elements: Some(elements),
            triangles: 1000 + blended,
            blended,
        }
    }

    /// A trial of turns of 3 s run at ten frames a second, the hidden
    /// turns faster: what each frame does to it.
    fn run(mut each: impl FnMut(u32, Step)) -> Trial {
        let start = Instant::now();
        let mut trial = Trial::new(start, Duration::from_secs(3));
        let mut hidden = false;
        for tick in 1..=(HALVES * 30) {
            let now = start + Duration::from_millis(u64::from(tick) * 100);
            let step = trial.frame(now, &if hidden { frame(10.0, 4.0, 0) } else { frame(12.0, 6.0, 500) });
            if let Step::Turn(hides) = step {
                hidden = hides;
            }
            each(tick, step);
        }
        trial
    }

    #[test]
    fn the_layers_are_hidden_every_other_turn_and_shown_at_the_end() {
        let mut turns = Vec::new();
        let mut done = None;
        run(|tick, step| match step {
            Step::Turn(hides) => turns.push((tick, hides)),
            Step::Done => done = Some(tick),
            Step::Same => {}
        });
        assert_eq!(
            turns,
            [
                (30, true),
                (60, false),
                (90, true),
                (120, false),
                (150, true),
                (180, false),
                (210, true)
            ]
        );
        assert_eq!(done, Some(240));
    }

    #[test]
    fn each_side_keeps_its_frames_past_the_first_third_of_a_turn() {
        let tried = run(|_, _| {}).result();
        // (of the 30 frames of a turn: 10 left out, and the one a turn
        // starts with after the first)
        assert_eq!(tried.shown.frames(), 4 * 20);
        assert_eq!(tried.hidden.frames(), 4 * 20);
        assert!((tried.shown.ms().expect("frames") - 12.0).abs() < 1e-6);
        assert!((tried.hidden.ms().expect("frames") - 10.0).abs() < 1e-6);
        assert!((tried.hidden.gpu_ms().expect("gpu") - 4.0).abs() < 1e-6);
        assert!((tried.shown.element(GpuElement::Transparent).expect("element") - 3.0).abs() < 1e-6);
        assert_eq!(tried.shown.triangles(), (1500.0, 500.0));
        assert_eq!(tried.hidden.triangles(), (1000.0, 0.0));
        let (percent, gpu) = tried.change().expect("both sides");
        assert!(gpu && (percent + 100.0 / 3.0).abs() < 1e-6, "{percent}");
    }

    #[test]
    fn a_frame_without_a_time_is_left_out() {
        let mut sum = Sum::default();
        for ms in [f32::NAN, f32::INFINITY, 0.0, -1.0] {
            sum.add(&frame(ms, 5.0, 0));
        }
        assert_eq!(sum, Sum::default());
        sum.add(&Frame {
            ms: 8.0,
            gpu_ms: Some(f32::NAN),
            elements: Some([f32::NAN; ELEMENTS]),
            triangles: 10,
            blended: 0,
        });
        assert_eq!((sum.frames(), sum.gpu_ms(), sum.element(GpuElement::Objects)), (1, None, None));
        // without the graphics card's time the frames tell
        let tried = Tried { shown: sum, hidden: sum };
        assert_eq!(tried.change(), Some((0.0, false)));
        assert_eq!(Tried::default().change(), None);
    }

    #[test]
    fn a_long_frame_skips_turns_without_losing_the_side() {
        let start = Instant::now();
        let mut trial = Trial::new(start, Duration::from_secs(3));
        assert_eq!(trial.frame(start + Duration::from_secs(1), &frame(10.0, 4.0, 0)), Step::Same);
        // (seven seconds later: the third turn, layers shown)
        assert_eq!(trial.frame(start + Duration::from_secs(8), &frame(10.0, 4.0, 0)), Step::Turn(false));
        assert_eq!(trial.turn(), 2);
        assert_eq!(trial.frame(start + Duration::from_secs(100), &frame(10.0, 4.0, 0)), Step::Done);
    }
}

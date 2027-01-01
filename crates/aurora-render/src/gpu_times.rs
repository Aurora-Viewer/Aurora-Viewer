//! GPU times of the frames the timer read back (`GpuTimer`, renderer.rs).
//!
//! A frame's times come back a frame or more after it was drawn: none for
//! one frame, two together for the next, not always in the order sent. Two
//! kinds of readers want them:
//! - those that follow the GPU's pace (pacing.rs, the performance window, a
//!   photo's tiles) take the newest frame's times, the same again until
//!   newer ones come ([`Readings::last`]);
//! - averages (the profile's summary, the resource monitor) take
//!   [`GpuSums`], where each frame measured is added once and those that
//!   gave no time are counted apart ([`Readings::take`]).

use crate::types::{BlendDraw, GpuElement, ProbeFaceTimes};

/// GPU times of one frame (ms).
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct GpuTimes {
    pub blend_draw: BlendDraw,
    /// From its first pass to the end of its post passes.
    pub ms: f32,
    /// The world pixels it drew (a photo frame's are the photo's).
    pub pixels: u64,
    /// What a photo of `pixels` is planned by: `ms` and the rounds its
    /// traced passes run that the view's frame does not (rt_shadows.rs
    /// `STILL_ROUNDS`).
    pub photo_ms: f32,
    /// None on a card without timestamps between passes.
    pub passes: Option<PassTimes>,
    /// DLSS frame generation's work, after `ms`; None in a frame without it.
    pub fg: Option<f32>,
}

/// The parts of a frame's GPU time (ms).
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct PassTimes {
    /// In [`GpuElement::ALL`] order.
    pub elements: [f32; GpuElement::ALL.len()],
    /// `GpuElement::ShadowsDepth` in parts (`GPU_SHADOW_PARTS`).
    pub shadow: [f32; 5],
    /// The depth prepasses (`GPU_DEPTH`).
    pub depth: [f32; 2],
    pub ssao: f32,
    pub contact: f32,
    /// The ray-traced passes: their depth layer, the levels' builds, the
    /// traced shadows and lights and the indirect light. The traced
    /// reflections come later, in `MARK_COPY_END`'s range. None for a frame
    /// that traced nothing.
    pub traced: Option<f32>,
    /// The volumetric clouds' compute; None for a frame without them.
    pub clouds: Option<f32>,
    /// The far terrain's draws; None for a frame without it.
    pub far: Option<f32>,
    /// The soft sun shadows.
    pub soft: f32,
    pub bloom: f32,
    /// The automatic exposure's dispatch, then the local exposure's.
    pub exposure: [f32; 2],
    /// The rest of the effects (`GPU_EFFECT_PARTS`).
    pub effects: [f32; 4],
    /// The weather (`GPU_WEATHER_PARTS`).
    pub weather: [f32; 7],
    /// The probe face the frame captured.
    pub probe: Option<ProbeFaceTimes>,
    /// The stochastic transparency: alpha, depth, accumulation, resolve.
    pub stochastic: Option<[f32; 4]>,
}

/// GPU times summed over the frames measured since the last result (ms):
/// each frame is in it once.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct GpuSums {
    /// The order of the measured frames, Mixed if more than one.
    pub blend_draw: BlendDraw,
    /// The frames measured.
    pub frames: u32,
    /// The frames drawn that gave no time: every readback was still waiting
    /// for the GPU, the card refused the frame, or the timestamps read made
    /// no sense.
    pub missed: u32,
    pub ms: f32,
    /// Of the frames measured, those timed pass by pass: what the times
    /// below are divided by (0 without timestamps between passes).
    pub pass_frames: u32,
    /// In [`GpuElement::ALL`] order.
    pub elements: [f32; GpuElement::ALL.len()],
    pub shadow: [f32; 5],
    pub depth: [f32; 2],
    pub ssao: f32,
    pub contact: f32,
    pub traced: f32,
    pub clouds: f32,
    pub far: f32,
    pub soft: f32,
    pub bloom: f32,
    pub exposure: [f32; 2],
    pub fg: f32,
    pub effects: [f32; 4],
    pub weather: [f32; 7],
    pub probe: [f32; 4],
}

impl GpuSums {
    fn add(&mut self, t: &GpuTimes) {
        self.blend_draw.include(t.blend_draw);
        self.frames += 1;
        self.ms += t.ms;
        self.fg += t.fg.unwrap_or(0.0);
        let Some(p) = &t.passes else {
            return;
        };
        self.pass_frames += 1;
        sum(&mut self.elements, &p.elements);
        sum(&mut self.shadow, &p.shadow);
        sum(&mut self.depth, &p.depth);
        self.ssao += p.ssao;
        self.contact += p.contact;
        self.traced += p.traced.unwrap_or(0.0);
        self.clouds += p.clouds.unwrap_or(0.0);
        self.far += p.far.unwrap_or(0.0);
        self.soft += p.soft;
        self.bloom += p.bloom;
        sum(&mut self.exposure, &p.exposure);
        sum(&mut self.effects, &p.effects);
        sum(&mut self.weather, &p.weather);
        if let Some(probe) = &p.probe {
            sum(&mut self.probe, &probe.ms);
        }
    }

    /// The frames of `other` too.
    pub fn merge(&mut self, other: &GpuSums) {
        self.blend_draw.include(other.blend_draw);
        self.frames += other.frames;
        self.missed += other.missed;
        self.ms += other.ms;
        self.pass_frames += other.pass_frames;
        sum(&mut self.elements, &other.elements);
        sum(&mut self.shadow, &other.shadow);
        sum(&mut self.depth, &other.depth);
        self.ssao += other.ssao;
        self.contact += other.contact;
        self.traced += other.traced;
        self.clouds += other.clouds;
        self.far += other.far;
        self.soft += other.soft;
        self.bloom += other.bloom;
        sum(&mut self.exposure, &other.exposure);
        self.fg += other.fg;
        sum(&mut self.effects, &other.effects);
        sum(&mut self.weather, &other.weather);
        sum(&mut self.probe, &other.probe);
    }
}

fn sum<const N: usize>(into: &mut [f32; N], ms: &[f32; N]) {
    for (into, ms) in into.iter_mut().zip(ms) {
        *into += ms;
    }
}

/// The frames' times as they come back.
#[derive(Debug, Default)]
pub(crate) struct Readings {
    /// The newest frame measured, and its place among those sent.
    last: Option<(u64, GpuTimes)>,
    new: GpuSums,
}

impl Readings {
    /// The times of the frame sent `sent`th.
    pub fn read(&mut self, sent: u64, times: GpuTimes) {
        self.new.add(&times);
        if self.last.is_none_or(|(newest, _)| newest < sent) {
            self.last = Some((sent, times));
        }
    }

    /// A frame drawn that gives no time.
    pub fn miss(&mut self) {
        self.new.missed += 1;
    }

    /// The newest frame measured.
    pub fn last(&self) -> Option<&GpuTimes> {
        self.last.as_ref().map(|(_, times)| times)
    }

    /// The frames measured since the last call.
    pub fn take(&mut self) -> GpuSums {
        std::mem::take(&mut self.new)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::{CapturePass, ProbeFaceTag};

    fn frame(ms: f32) -> GpuTimes {
        GpuTimes { ms, ..Default::default() }
    }

    fn last_ms(r: &Readings) -> Option<f32> {
        r.last().map(|t| t.ms)
    }

    /// One result, none, two that come back in the wrong order, one: each of
    /// the four frames is in the sums once.
    #[test]
    fn each_frame_is_summed_once_however_the_results_come() {
        let mut r = Readings::default();
        let mut sums = Vec::new();
        for results in [&[(40, 2.0)][..], &[], &[(42, 8.0), (41, 4.0)], &[(43, 6.0)]] {
            for &(sent, ms) in results {
                r.read(sent, frame(ms));
            }
            sums.push(r.take());
        }
        assert_eq!(sums.iter().map(|s| s.frames).collect::<Vec<_>>(), [1, 0, 2, 1]);
        assert_eq!(sums.iter().map(|s| s.ms).collect::<Vec<_>>(), [2.0, 0.0, 12.0, 6.0]);
        let mut all = GpuSums::default();
        for s in &sums {
            all.merge(s);
        }
        assert_eq!((all.frames, all.missed), (4, 0));
        assert_eq!(all.ms / all.frames as f32, 5.0);
    }

    /// The pacing keeps a time while nothing new comes, and an older frame
    /// read later does not replace a newer one's.
    #[test]
    fn the_last_time_stays_and_is_the_newest_frame_sent() {
        let mut r = Readings::default();
        assert_eq!(last_ms(&r), None);
        r.read(40, frame(2.0));
        r.take();
        r.take();
        assert_eq!(last_ms(&r), Some(2.0));
        r.read(42, frame(8.0));
        r.read(41, frame(4.0));
        assert_eq!(last_ms(&r), Some(8.0));
    }

    /// A frame without a time is told as missed: not a zero in the sums, and
    /// the last time stays.
    #[test]
    fn a_frame_without_a_time_is_missed_not_zero() {
        let mut r = Readings::default();
        r.read(1, frame(4.0));
        r.miss();
        r.miss();
        let s = r.take();
        assert_eq!((s.frames, s.missed, s.ms), (1, 2, 4.0));
        assert_eq!(last_ms(&r), Some(4.0));
        assert_eq!(r.take(), GpuSums::default());
    }

    #[test]
    fn blend_precision_is_from_the_frames_timed_even_when_their_readbacks_cross() {
        use crate::types::BlendPrecision::{Fast, Full};
        let draw = |order| GpuTimes {
            blend_draw: order,
            ..frame(4.0)
        };
        let mut r = Readings::default();
        r.read(8, draw(BlendDraw::Exact(Full)));
        r.read(7, draw(BlendDraw::Exact(Fast)));
        assert_eq!(r.last().unwrap().blend_draw, BlendDraw::Exact(Full));
        assert_eq!(r.take().blend_draw, BlendDraw::Mixed);
        r.miss();
        let mut sum = r.take();
        assert_eq!(sum.blend_draw, BlendDraw::Unmeasured);
        for sent in 9..=10 {
            r.read(sent, draw(BlendDraw::StandardMemory));
            sum.merge(&r.take());
            assert_eq!(sum.blend_draw, BlendDraw::StandardMemory);
        }
        r.read(11, draw(BlendDraw::Standard));
        sum.merge(&r.take());
        sum.merge(&GpuSums::default());
        assert_eq!(sum.blend_draw, BlendDraw::Mixed);
    }

    /// What a frame did not run adds nothing, and the frames of a card
    /// without timestamps between passes count for the whole time only.
    #[test]
    fn the_parts_are_summed_with_their_own_frames() {
        let passes = PassTimes {
            elements: [1.0; GpuElement::ALL.len()],
            shadow: [0.5; 5],
            depth: [0.25, 0.5],
            ssao: 0.5,
            contact: 0.25,
            traced: Some(2.0),
            clouds: Some(0.75),
            far: Some(0.125),
            soft: 1.5,
            bloom: 0.375,
            exposure: [0.5, 0.25],
            effects: [1.0, 2.0, 3.0, 4.0],
            weather: [0.5; 7],
            probe: Some(ProbeFaceTimes {
                tag: ProbeFaceTag {
                    slot: 0,
                    face: 0,
                    pass: CapturePass::Both,
                    first: true,
                    finish: true,
                },
                ms: [0.5, 1.0, 1.5, 2.0],
            }),
            stochastic: None,
        };
        let with = |passes| GpuTimes {
            ms: 8.0,
            passes,
            fg: Some(1.0),
            ..Default::default()
        };
        let without = PassTimes {
            traced: None,
            clouds: None,
            far: None,
            probe: None,
            ..passes
        };
        let mut r = Readings::default();
        r.read(1, with(Some(passes)));
        r.read(2, with(Some(without)));
        r.read(3, frame(8.0));
        let s = r.take();
        assert_eq!((s.frames, s.pass_frames, s.ms), (3, 2, 24.0));
        assert_eq!(s.elements, [2.0; GpuElement::ALL.len()]);
        assert_eq!((s.shadow, s.depth, s.weather), ([1.0; 5], [0.5, 1.0], [1.0; 7]));
        assert_eq!((s.ssao, s.contact, s.soft, s.bloom), (1.0, 0.5, 3.0, 0.75));
        assert_eq!((s.traced, s.clouds, s.far, s.fg), (2.0, 0.75, 0.125, 2.0));
        assert_eq!((s.exposure, s.effects), ([1.0, 0.5], [2.0, 4.0, 6.0, 8.0]));
        assert_eq!(s.probe, [0.5, 1.0, 1.5, 2.0]);
        // every field of one result is in the merge of two
        let mut twice = s;
        twice.merge(&s);
        assert_eq!((twice.frames, twice.pass_frames, twice.ms), (6, 4, 48.0));
        assert_eq!((twice.elements, twice.shadow), ([4.0; GpuElement::ALL.len()], [2.0; 5]));
        assert_eq!(
            (twice.depth, twice.weather, twice.effects),
            ([1.0, 2.0], [2.0; 7], [4.0, 8.0, 12.0, 16.0])
        );
        assert_eq!((twice.ssao, twice.contact, twice.soft, twice.bloom), (2.0, 1.0, 6.0, 1.5));
        assert_eq!((twice.traced, twice.clouds, twice.far, twice.fg), (4.0, 1.5, 0.25, 4.0));
        assert_eq!((twice.exposure, twice.probe), ([2.0, 1.0], [1.0, 2.0, 3.0, 4.0]));
    }
}

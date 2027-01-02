//! Choose the depth pass from timings already collected by GpuTimer.
//! Measurements are tagged at submission. A skipped readback, an allocation
//! failure or a change of pass cannot supply a sample of the other path.

const BLOCK: u64 = 10;
const WARM: u64 = 2;
const START_MS: f32 = 4.0;
const STOP_MS: f32 = 2.0;
const STABLE: u8 = 16;

#[derive(Default)]
pub(super) struct Choice {
    enabled: bool,
    after: u64,
    stable: u8,
    absent: u8,
    reference: Option<(f32, Sample)>,
    trial: Option<Trial>,
}

#[derive(Clone, Copy, Default)]
pub(super) struct Sample {
    pub faces: usize,
    pub shared: bool,
    // Selected triangles in shared mode or all solids otherwise. The
    // current frame during trials, the latest culling result between trials.
    pub recent: u32,
    // Cumulative number of tables installed on this device.
    pub installed: u64,
    pub eye: glam::Vec3,
    pub back: glam::Vec3,
}

impl Sample {
    // A turn to another group of already resident meshes can leave
    // both depth time and solid triangle count nearly unchanged.
    fn new_scene(self, old: Self) -> bool {
        self.installed != old.installed
            || self.faces != old.faces
            || self.eye.distance_squared(old.eye) > 15.0 * 15.0
            || self.back.distance_squared(old.back) > 1.0 // over 60 degrees
    }

    fn replaced(self, old: Self) -> bool {
        let limit = old.faces.div_ceil(4).max(1);
        self.faces.abs_diff(old.faces) >= limit || self.installed.abs_diff(old.installed) >= limit as u64
    }
}

struct Trial {
    start: u64,
    before: Sample,
    work: [[u32; (BLOCK - WARM) as usize]; 4],
    blocks: [[(f32, f32); (BLOCK - WARM) as usize]; 4],
}

impl Trial {
    fn medians(&self) -> Option<[(f32, f32); 4]> {
        let mut ms = [(0.0, 0.0); 4];
        for (i, samples) in self.blocks.iter().enumerate() {
            if samples.iter().any(|&(d, _)| d == 0.0) {
                return None;
            }
            let median = |mut a: [f32; (BLOCK - WARM) as usize]| {
                a.sort_unstable_by(f32::total_cmp);
                (a[a.len() / 2 - 1] + a[a.len() / 2]) * 0.5
            };
            ms[i] = (median(samples.map(|pair| pair.0)), median(samples.map(|pair| pair.1)));
        }
        Some(ms)
    }
}

fn consistent_depth([a, b, c, d]: [(f32, f32); 4]) -> bool {
    let consistent = |x: f32, y: f32| (x - y).abs() <= 0.1 * x.min(y);
    consistent(a.0, d.0) && consistent(b.0, c.0)
}

fn wins(t: [(f32, f32); 4]) -> bool {
    let [a, b, c, d] = t;
    let quicker = |before: f32, after: f32| before - after > (before * 0.05).max(0.5);
    consistent_depth(t) && quicker(a.0, b.0) && quicker(d.0, c.0) && b.1 + c.1 < a.1 + d.1
}

impl Choice {
    pub(super) fn evaluating(&self) -> bool {
        self.trial.is_some()
    }

    pub(super) fn keep_tables(&self) -> bool {
        self.enabled || self.evaluating()
    }

    /// Keep a settled choice even if a readback slot is unavailable.
    pub(super) fn share(&self, frame: Option<u64>) -> bool {
        self.enabled
            || self
                .trial
                .as_ref()
                .zip(frame)
                .is_some_and(|(t, f)| (BLOCK..3 * BLOCK).contains(&f.saturating_sub(t.start)))
    }

    pub(super) fn record(&mut self, frame: u64, sample: Sample, depth: f32, total: f32) {
        if frame < self.after {
            return;
        }
        let Sample { faces, shared, recent, .. } = sample;
        let valid = faces != 0 && 0.0 < depth && depth <= total && total.is_finite();
        if let Some(t) = &mut self.trial {
            let Some(turn) = frame.checked_sub(t.start) else { return };
            if turn < 4 * BLOCK {
                let part = (turn / BLOCK) as usize;
                if valid && shared == (part == 1 || part == 2) && turn % BLOCK >= WARM {
                    t.blocks[part][(turn % BLOCK - WARM) as usize] = (depth, total);
                    t.work[part][(turn % BLOCK - WARM) as usize] = recent;
                }
            }
            if turn >= 4 * BLOCK - 1 {
                // Up to three readbacks may arrive out of order. Continue
                // drawing normally while a missing timing can still arrive.
                let medians = t.medians();
                if medians.is_none() && turn < 4 * BLOCK + 2 {
                    return;
                }
                // Let an inconclusive trial run again after the cooldown.
                let samples = medians.filter(|s| !sample.replaced(t.before) && consistent_depth(*s));
                // The lower median requires positive work in a majority of
                // both shared blocks.
                let load = t.work.map(|mut block| {
                    block.sort_unstable();
                    block[block.len() / 2 - 1]
                });
                self.enabled = load[1] != 0 && load[2] != 0 && samples.is_some_and(wins);
                self.after = frame + if self.enabled { 4 } else { 120 };
                self.trial = None;
                let reference = usize::from(self.enabled);
                self.reference = samples.map(|s| {
                    (
                        s[reference].0,
                        Sample {
                            recent: load[reference],
                            ..sample
                        },
                    )
                });
                self.stable = 0;
            }
            return;
        }
        if !self.enabled && !valid {
            if self.reference.is_some() {
                self.absent = self.absent.saturating_add(1);
                if self.absent >= STABLE {
                    self.reference = None;
                }
            }
            self.stable = 0;
            return;
        }
        self.absent = 0;
        let changed = self.reference.is_none_or(|(ms, old)| {
            (ms - depth).abs() > 0.25 * ms
                || sample.replaced(old)
                || old.recent.abs_diff(recent) >= old.recent.div_ceil(2).max(1)
                // Only revisit a loss on smaller scene changes after 600 timed
                // frames in total, including the 120-frame cooldown.
                || (!self.enabled && frame - self.after >= 480 && sample.new_scene(old))
        });
        let count = if self.enabled {
            !valid || !shared || recent == 0 || depth < STOP_MS || changed
        } else {
            valid && depth >= START_MS && changed
        };
        if !count {
            self.stable = 0;
            return;
        }
        self.stable += 1;
        if self.stable == STABLE {
            if self.enabled {
                *self = Self {
                    after: frame + 4,
                    ..Self::default()
                };
            } else {
                // Three slots can still be in flight. Start on a future
                // frame, then compare ordinary, shared, shared, ordinary.
                self.trial = Some(Trial {
                    start: frame + 4,
                    before: sample,
                    work: Default::default(),
                    blocks: Default::default(),
                });
            }
            self.stable = 0;
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn run(mut load: impl FnMut(u64, bool) -> (Sample, f32, f32), frames: u64) -> Choice {
        let mut c = Choice::default();
        for f in 1..=frames {
            let (s, d, t) = load(f, c.share(Some(f)));
            c.record(f, s, d, t);
        }
        c
    }

    fn heavy(shared: bool) -> (Sample, f32, f32) {
        let d = if shared { 12.0 } else { 15.0 };
        (
            Sample {
                faces: 4,
                shared,
                recent: 1,
                installed: 4,
                ..Default::default()
            },
            d,
            d + 22.0,
        )
    }

    #[test]
    fn a_late_timestamp_can_finish_a_trial_without_waiting_for_it() {
        for arrives in [true, false] {
            let mut c = run(|_, shared| heavy(shared), 57);
            let ordinary = |c: &mut Choice, frame| {
                assert!(!c.share(Some(frame)));
                let (s, depth, total) = heavy(false);
                c.record(frame, s, depth, total);
            };
            ordinary(&mut c, 59);
            assert!(c.evaluating());
            if arrives {
                ordinary(&mut c, 58);
            }
            ordinary(&mut c, 60);
            if !arrives {
                ordinary(&mut c, 61);
                ordinary(&mut c, 62);
            }
            assert_eq!(c.share(None), arrives);
            assert!(!c.evaluating());
        }
    }

    #[test]
    fn only_a_sustained_win_switches() {
        let c = run(
            |f, shared| {
                assert_eq!(shared, (30..50).contains(&f) || f >= 60);
                heavy(shared)
            },
            62,
        );
        assert!(c.share(None));
        let c = run(
            |_, shared| {
                assert!(!shared);
                (heavy(shared).0, 3.8, 24.0)
            },
            600,
        );
        assert!(!c.evaluating());
        for miss in 0..4 {
            let c = run(
                |f, shared| {
                    let (mut s, d, t) = heavy(shared);
                    match miss {
                        0 => s.recent = 0,
                        1 if f == 36 => s.shared = false,
                        2 if f == 53 => return (s, 0.0, t),
                        3 if f == 42 => return (s, d, f32::NAN),
                        _ => {}
                    }
                    (s, d, t)
                },
                62,
            );
            assert!(!c.share(None) && !c.evaluating());
        }
    }

    #[test]
    fn consider_a_new_crowd_with_the_same_solid_count() {
        for change in 0..4 {
            let c = run(
                |f, b| {
                    let mut s = heavy(b).0;
                    s.faces = 12;
                    s.back = glam::Vec3::Z;
                    if f >= 300 {
                        match change {
                            0 => s.eye.x = 16.0,
                            1 => s.back = glam::Vec3::X,
                            2 => s.installed += 1,
                            _ => s.eye.x = 1.0,
                        }
                    }
                    if b && f > 50 {
                        assert!(f >= 659);
                    }
                    let eligible = f >= 300 && change != 3;
                    s.recent = if b { u32::from(eligible) * 300 } else { 1000 };
                    (s, if b && eligible { 12.0 } else { 15.0 }, if b && eligible { 34.0 } else { 37.0 })
                },
                2000,
            );
            assert_eq!(c.share(None), change != 3);
            assert!(!c.evaluating());
        }
    }

    #[test]
    fn no_retries_for_a_consistently_poor_fit() {
        let mut c = run(
            |f, shared| {
                assert_eq!(shared, (30..50).contains(&f));
                let (s, d, _) = heavy(shared);
                (s, d, if shared { 40.0 } else { 37.0 })
            },
            500,
        );
        for f in 501..=520 {
            c.record(f, heavy(false).0, 24.0, 45.0);
        }
        assert!(c.evaluating());
    }

    #[test]
    fn return_to_ordinary_when_load_or_coverage_falls() {
        for empty in [true, false] {
            let mut c = run(|_, shared| heavy(shared), 70);
            assert!(c.share(None));
            for f in 71..=86 {
                let (mut s, d, t) = heavy(true);
                s.recent = u32::from(!empty);
                c.record(f, s, if empty { d } else { 1.0 }, t);
            }
            assert!(!c.share(None));
        }
    }

    #[test]
    fn discard_drift_small_gains_and_buying_depth_with_a_longer_frame() {
        let a = (12.0, 40.0);
        let b = (10.0, 38.0);
        assert!(wins([a, b, b, a]));
        assert!(!wins([a, b, b, (15.0, 43.0)]));
        assert!(!wins([a, b, (9.0, 36.0), a]));
        assert!(!wins([a, b, (10.0, 42.0), a]));
        assert!(!wins([a, (11.5, 39.0), (11.5, 39.0), a]));
    }
}

#[cfg(test)]
mod dynamic {
    use super::*;
    fn run(steps: u64, ticks: impl Fn(u64, bool) -> (usize, u64, u32, u32, f32)) -> (usize, bool) {
        let mut c = Choice::default();
        let mut tries = 0;
        for f in 1..=steps {
            let b = c.share(Some(f));
            let (faces, installed, solid, work, depth) = ticks(f, b);
            let before = c.evaluating();
            let sample = Sample {
                faces,
                installed,
                shared: b,
                recent: if b { work } else { solid },
                ..Default::default()
            };
            c.record(f, sample, depth, depth + 22.);
            if !before && c.evaluating() {
                tries += 1;
            }
        }
        (tries, c.share(None))
    }

    #[test]
    fn reconsider_after_inactivity_a_new_outfit_or_a_changed_view() {
        for case in 0..3 {
            let result = run(1500, |f, b| {
                let faces = if case == 0 && (200..300).contains(&f) { 0 } else { 4 };
                let installed = if case == 1 && f >= 300 { 8 } else { 4 };
                let solid = if case == 2 && f >= 300 { 500 } else { 1000 };
                let work = if f >= 300 { 300 } else { 0 };
                let ms = if b && work > 0 { 12.0 } else { 15.0 };
                (faces, installed, solid, work, ms)
            });
            assert_eq!(result, (2, true));
        }
    }

    #[test]
    fn drift_cannot_turn_into_a_permanent_decision() {
        let result = run(1500, |f, b| {
            let ms = if b {
                if f <= 50 { 12. } else { 10. }
            } else if f < 50 {
                15.
            } else {
                13.
            };
            (4, 4, 1000, 300, ms)
        });
        assert_eq!(result, (2, true));
    }

    #[test]
    fn falling_selected_work_retests_the_new_fit() {
        let result = run(1500, |f, b| {
            let ms = if b {
                12.0
            } else if f < 100 {
                15.
            } else {
                11.0
            };
            (4, 4, 1000, if f < 100 { 800 } else { 10 }, ms)
        });
        assert_eq!(result, (2, false));
    }

    #[test]
    fn only_a_majority_of_the_timed_frames_confirms_a_win() {
        for first in [false, true] {
            let result = run(1500, |f, b| {
                // Both ten-frame blocks have work on five frames. The first
                // two are warm-up, so an early burst counts only four times.
                let busy = f >= 50 || if first { (1..=5).contains(&(f % 10)) } else { f % 10 >= 5 };
                (4, 4, 1000, u32::from(busy) * 300, if b && busy { 12. } else { 15. })
            });
            assert_eq!(result, (1, !first));
        }
    }

    #[test]
    fn isolated_positive_counts_cannot_confirm_a_win() {
        let result = run(1500, |f, b| (4, 4, 1000, u32::from(f % 16 == 0), if b { 12. } else { 15. }));
        assert_eq!(result, (1, false));
    }
}

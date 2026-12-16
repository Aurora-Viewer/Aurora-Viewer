//! Profile timeline (AURORA_PROFILE_TRACE, Dev Toolbox P7): the per-frame
//! records `FrameProfile` measures — main-thread laps and sub-parts,
//! render-thread phases, GPU element spans — kept in a bounded ring and
//! written as Chrome trace JSON, which Perfetto opens with one lane per
//! thread. The summary lines stay the log's; this is the same data at
//! frame grain, for hitches and thread interaction the averages hide.
//!
//! Alignment: main frames carry their start instant; render samples carry
//! the renderer's own start instant and their packet index, GPU samples
//! their packet index. A GPU sample is placed at its packet's render
//! start plus the offset to its submit step, then each span's start from
//! the frame's first GPU timestamp. On Apple GPUs the marks are pass
//! boundaries, so the GPU lane is pass-grained there, as the `g_*` times
//! already are. Render and GPU samples arrive frames after their frame
//! and are deduplicated by packet index: a result repeated because no
//! new one came back attaches once.

use crate::frame_profile::{Lap, Part, Parts};
use aurora_render::{GpuElement, RENDER_PHASES, RenderStats, thread_cpu};
use std::collections::{HashMap, VecDeque};
use std::fmt::Write as _;
use std::time::Instant;

/// How much timeline the ring keeps (seconds of frames).
const WINDOW_US: u64 = 20_000_000;

struct MainFrame {
    seq: u64,
    start_us: u64,
    /// (lap, ms, ms spent off the processor)
    laps: Vec<(Lap, f32, f32)>,
    /// (part, ms); parts of zero are left out when recorded.
    parts: Vec<(Part, f32)>,
}

struct RenderSample {
    index: u64,
    start_us: u64,
    /// (phase, ms, ms spent off the processor), in frame order.
    phases: Vec<(&'static str, f32, f32)>,
    /// Offset of the end of the submit step from `start_us` (µs): the GPU
    /// work of this packet starts there.
    submit_us: u64,
}

struct GpuSample {
    index: u64,
    /// When the sample arrived (µs), for the ring's pruning.
    at_us: u64,
    /// (element in `GpuElement::ALL` order, start and duration, ms from
    /// the frame's first GPU timestamp).
    spans: Vec<(u16, f32, f32)>,
}

/// The last [`WINDOW_US`] of frames, in arrival order in each lane.
#[derive(Default)]
pub struct Recorder {
    epoch: Option<Instant>,
    seq: u64,
    frames: VecDeque<MainFrame>,
    renders: VecDeque<RenderSample>,
    gpus: VecDeque<GpuSample>,
    last_render: Option<u64>,
    last_gpu: Option<u64>,
}

fn us(ms: f32) -> u64 {
    if ms.is_finite() && ms > 0.0 {
        (ms * 1000.0).round() as u64
    } else {
        0
    }
}

impl Recorder {
    fn at(&self, t: Instant) -> u64 {
        self.epoch
            .and_then(|e| t.checked_duration_since(e))
            .map_or(0, |d| d.as_micros() as u64)
    }

    /// One main-thread frame: its laps (with the off-CPU share of each)
    /// and its sub-parts, as `FrameProfile::end_frame_at` collected them.
    pub fn record_main(&mut self, began: Instant, frame_ms: &[f32], frame_cycles: &[u64], parts: &Parts) {
        if self.epoch.is_none() {
            self.epoch = Some(began);
        }
        let start_us = self.at(began);
        self.seq += 1;
        let laps = Lap::ALL
            .iter()
            .map(|&lap| {
                let i = lap as usize;
                let ms = frame_ms.get(i).copied().unwrap_or(0.0);
                let off = thread_cpu::waited_ms(ms, frame_cycles.get(i).copied().unwrap_or(0));
                (lap, ms, off)
            })
            .collect();
        let parts = Part::ALL
            .iter()
            .filter_map(|&part| {
                let ms = parts.ms(part);
                (ms > 0.0).then_some((part, ms))
            })
            .collect();
        self.frames.push_back(MainFrame {
            seq: self.seq,
            start_us,
            laps,
            parts,
        });
        self.prune(start_us);
    }

    /// The render thread's phases of one packet, by packet index.
    pub fn record_render(&mut self, stats: &RenderStats) {
        let (Some(started), index) = (stats.render_started, stats.frame_index) else {
            return;
        };
        if self.last_render == Some(index) {
            return;
        }
        self.last_render = Some(index);
        let mut phases = Vec::new();
        let mut submit_us = None;
        let mut cursor = 0.0f32;
        for (i, &name) in RENDER_PHASES.iter().enumerate() {
            let ms = stats.cpu_phases[i];
            cursor += ms.max(0.0);
            if name == "submit" {
                submit_us = Some(us(cursor));
            }
            if us(ms) > 0 {
                phases.push((name, ms, stats.cpu_waits[i]));
            }
        }
        if phases.is_empty() {
            return;
        }
        self.renders.push_back(RenderSample {
            index,
            start_us: self.at(started),
            phases,
            submit_us: submit_us.unwrap_or(u64::MAX),
        });
    }

    /// One GPU timestamp readback, by the packet index it measures.
    pub fn record_gpu(&mut self, stats: &RenderStats, at: Instant) {
        let (Some(index), Some(spans)) = (stats.gpu_frame_index, stats.gpu_spans) else {
            return;
        };
        if self.last_gpu == Some(index) {
            return;
        }
        self.last_gpu = Some(index);
        let spans = spans.spans[..spans.len as usize]
            .iter()
            .filter(|s| s.dur_ms > 0.0 && (s.element as usize) < GpuElement::ALL.len())
            .map(|s| (s.element, s.start_ms, s.dur_ms))
            .collect();
        self.gpus.push_back(GpuSample {
            index,
            at_us: self.at(at),
            spans,
        });
    }

    fn prune(&mut self, latest_start_us: u64) {
        let cutoff = latest_start_us.saturating_sub(WINDOW_US);
        while self.frames.front().is_some_and(|f| f.start_us < cutoff) {
            self.frames.pop_front();
        }
        while self.renders.front().is_some_and(|r| r.start_us < cutoff) {
            self.renders.pop_front();
        }
        while self.gpus.front().is_some_and(|g| g.at_us < cutoff) {
            self.gpus.pop_front();
        }
    }

    pub fn frame_count(&self) -> usize {
        self.frames.len()
    }

    /// Chrome trace JSON: complete (`X`) events in microseconds, one
    /// thread per lane (main, aurora-render, GPU), thread names as
    /// metadata events. Sub-parts nest inside their lap, laid in order
    /// from the lap's start: their durations are exact, their start
    /// inside the lap is the order the code runs them in.
    pub fn to_json(&self) -> String {
        let mut out = String::with_capacity((self.frames.len() + 1) * 4096);
        out.push_str("{\"traceEvents\":[");
        let mut first = false;
        let event = |out: &mut String, first: &mut bool, name: &str, cat: &str, tid: u32, ts: u64, dur: u64, args: &str| {
            if !*first {
                out.push(',');
            }
            *first = false;
            let _ = write!(
                out,
                "{{\"name\":\"{name}\",\"cat\":\"{cat}\",\"ph\":\"X\",\"ts\":{ts},\"dur\":{dur},\"pid\":1,\"tid\":{tid},\"args\":{args}}}"
            );
        };
        let meta = |out: &mut String, first: &mut bool, name: &str, tid: u32| {
            if !*first {
                out.push(',');
            }
            *first = false;
            let _ = write!(
                out,
                "{{\"name\":\"thread_name\",\"ph\":\"M\",\"pid\":1,\"tid\":{tid},\"args\":{{\"name\":\"{name}\"}}}}"
            );
        };
        out.push_str("{\"name\":\"process_name\",\"ph\":\"M\",\"pid\":1,\"args\":{\"name\":\"aurora-viewer\"}}");
        meta(&mut out, &mut first, "main", 1);
        meta(&mut out, &mut first, "aurora-render", 2);
        meta(&mut out, &mut first, "GPU", 3);
        for frame in &self.frames {
            let mut cursor = frame.start_us;
            for &(lap, ms, off) in &frame.laps {
                let dur = us(ms);
                let lap_start = cursor;
                if dur > 0 {
                    let args = format!("{{\"frame\":{},\"off_cpu_ms\":{:.3}}}", frame.seq, off.max(0.0));
                    event(&mut out, &mut first, lap.key(), "main", 1, lap_start, dur, &args);
                }
                let mut part_cursor = lap_start;
                for &(part, pms) in &frame.parts {
                    if part.parent_lap() != lap {
                        continue;
                    }
                    let pdur = us(pms);
                    if pdur > 0 {
                        let args = format!("{{\"frame\":{}}}", frame.seq);
                        event(&mut out, &mut first, part.trace_name(), "main", 1, part_cursor, pdur, &args);
                    }
                    part_cursor += pdur;
                }
                cursor += dur;
            }
        }
        for sample in &self.renders {
            let mut cursor = sample.start_us;
            for &(name, ms, waited) in &sample.phases {
                let dur = us(ms);
                if dur > 0 {
                    let args = format!("{{\"frame\":{},\"off_cpu_ms\":{:.3}}}", sample.index, waited.max(0.0));
                    event(&mut out, &mut first, name, "render", 2, cursor, dur, &args);
                }
                cursor += dur;
            }
        }
        let submit_at: HashMap<u64, u64> = self
            .renders
            .iter()
            .filter(|r| r.submit_us != u64::MAX)
            .map(|r| (r.index, r.start_us + r.submit_us))
            .collect();
        for sample in &self.gpus {
            let Some(&base) = submit_at.get(&sample.index) else {
                continue;
            };
            for &(el, start_ms, dur_ms) in &sample.spans {
                let name = GpuElement::ALL[el as usize].key();
                let args = format!("{{\"frame\":{}}}", sample.index);
                event(&mut out, &mut first, name, "gpu", 3, base + us(start_ms), us(dur_ms), &args);
            }
        }
        out.push_str("]}");
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use aurora_render::{GpuSpan, GpuSpans};
    use std::time::Duration;

    fn frame(ms_events: f32, ms_ui: f32) -> (Vec<f32>, Vec<u64>) {
        let mut laps = vec![0.0; Lap::ALL.len()];
        laps[Lap::Events as usize] = ms_events;
        laps[Lap::Ui as usize] = ms_ui;
        (laps, vec![0; Lap::ALL.len()])
    }

    #[test]
    fn main_lane_tiles_frames_and_parts_nest_in_their_lap() {
        let t0 = Instant::now();
        let mut rec = Recorder::default();
        let (laps, cycles) = frame(2.0, 5.0);
        let mut parts = Parts::default();
        parts.add(Part::UiInventory, 3.0);
        parts.add(Part::UiBars, 1.0);
        rec.record_main(t0, &laps, &cycles, &parts);
        let (laps2, _) = frame(1.0, 0.0);
        rec.record_main(t0 + Duration::from_millis(10), &laps2, &cycles, &Parts::default());
        let json = rec.to_json();
        assert!(json.starts_with("{\"traceEvents\":["));
        assert!(json.contains("\"name\":\"thread_name\""));
        assert!(json.contains("\"name\":\"events\""));
        assert!(json.contains("\"name\":\"u_inventory\""));
        assert!(json.contains("\"frame\":1"));
        assert!(json.contains("\"frame\":2"));
        // frame 1: events + ui + its two parts; frame 2: events
        assert_eq!(json.matches("\"ph\":\"X\"").count(), 5, "{json}");
        // the bars part starts where the ui lap starts (after events)
        assert!(
            json.contains("\"name\":\"u_bars\",\"cat\":\"main\",\"ph\":\"X\",\"ts\":2000,\"dur\":1000"),
            "{json}"
        );
    }

    #[test]
    fn render_and_gpu_samples_dedupe_and_align_by_packet() {
        let t0 = Instant::now();
        let mut rec = Recorder::default();
        let (laps, cycles) = frame(1.0, 0.0);
        rec.record_main(t0, &laps, &cycles, &Parts::default());
        let phase = |n: &str| RENDER_PHASES.iter().position(|p| *p == n).expect("phase");
        let mut phases = [0.0; RENDER_PHASES.len()];
        phases[phase("acquire")] = 1.0;
        phases[phase("submit")] = 2.0;
        phases[phase("present")] = 1.0;
        let mut spans = GpuSpans::default();
        spans.spans[0] = GpuSpan {
            element: 3,
            start_ms: 0.5,
            dur_ms: 1.5,
        };
        spans.len = 1;
        let stats = RenderStats {
            frame_index: 7,
            render_started: Some(t0 + Duration::from_millis(1)),
            cpu_phases: phases,
            gpu_frame_index: Some(7),
            gpu_spans: Some(spans),
            ..Default::default()
        };
        rec.record_render(&stats);
        rec.record_gpu(&stats, t0 + Duration::from_millis(3));
        // the same result delivered again (no new one came back): once
        rec.record_render(&stats);
        rec.record_gpu(&stats, t0 + Duration::from_millis(4));
        // the renderer made again: packet indices restart at 0, attach anew
        let mut phases = [0.0; RENDER_PHASES.len()];
        phases[phase("acquire")] = 1.0;
        let again = RenderStats {
            frame_index: 0,
            render_started: Some(t0 + Duration::from_millis(20)),
            cpu_phases: phases,
            ..Default::default()
        };
        rec.record_render(&again);
        let json = rec.to_json();
        // GPU span: render start (1 ms) + to the end of submit (1 + 2 ms)
        // + the span's start (0.5 ms), duration 1.5 ms
        assert!(json.contains("\"ts\":4500,\"dur\":1500"), "{json}");
        // acquire, submit, present and the GPU span carry frame 7
        assert_eq!(json.matches("\"frame\":7").count(), 4, "{json}");
        assert!(json.contains("\"frame\":0"), "{json}");
    }

    #[test]
    fn the_ring_drops_frames_older_than_the_window() {
        let t0 = Instant::now();
        let mut rec = Recorder::default();
        let (laps, cycles) = frame(1.0, 0.0);
        rec.record_main(t0, &laps, &cycles, &Parts::default());
        rec.record_main(t0 + Duration::from_secs(21), &laps, &cycles, &Parts::default());
        let json = rec.to_json();
        assert_eq!(rec.frame_count(), 1);
        assert!(!json.contains("\"frame\":1,"), "{json}");
        assert!(json.contains("\"frame\":2,"), "{json}");
    }

    #[test]
    fn an_empty_recorder_writes_only_lane_names() {
        let json = Recorder::default().to_json();
        assert!(json.contains("thread_name"));
        assert!(!json.contains("\"ph\":\"X\""), "{json}");
        assert!(json.ends_with("]}"));
    }
}

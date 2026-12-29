//! GPU time of a frame outside its timed passes (AURORA_PROFILE).
//!
//! The frame's timestamps (`GpuTimer`, renderer.rs) run from its first pass
//! to the end of its post passes: that is `gpu` in the profile. What the
//! GPU runs before and after them is not in it: the streamed copies of the
//! upload encoder, just before the frame's submit; the interface, its glass and
//! frame generation, after the post passes; and between two frames the
//! presentation, the journal's writes and its own submits (a buffer grown),
//! and whatever the driver puts on the queue (video memory made resident,
//! cleared or moved). A wait of the main thread for the GPU (`pace`) much
//! longer than `gpu` is in one of these.
//!
//! While profiling, where timestamps can be written between passes, each
//! timed frame writes two more: one in a command buffer before all its
//! others, its uploads included, one in a command buffer last. With the
//! frame's first and last pass timestamps they give three times
//! ([`GpuOutside::KEYS`]):
//! - `between`: from the last command of the frame before (when it was
//!   measured too) to this frame's first one. It holds the presentation and
//!   the journal of this frame, and the GPU's idle time when the GPU is not
//!   the limit;
//! - `copies`: from the first command to the first pass (the streamed
//!   copies, compaction included). The frame that goes over to the geometry's
//!   other buffers (geometry_memory.rs) has them in `between`: they go right
//!   after its journal, before its first command, with the copies of that
//!   change;
//! - `interface`: from the end of the post passes to the last command.

use std::cell::Cell;

/// Bytes of a frame's span timestamps in its readback buffer.
pub(crate) const SPAN_BYTES: u64 = 16;

/// GPU time outside the timed passes of the frames read back since the
/// last result, per part of [`GpuOutside::KEYS`]: the frames measured, their
/// sum and the longest (ms).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct GpuOutside {
    pub frames: [u32; 3],
    pub sum_ms: [f32; 3],
    pub max_ms: [f32; 3],
}

impl GpuOutside {
    /// The parts, in the order of the arrays.
    pub const KEYS: [&'static str; 3] = ["between", "copies", "interface"];

    /// One frame's times (a part it could not measure is None).
    pub fn add(&mut self, times: [Option<f32>; 3]) {
        for (i, t) in times.into_iter().enumerate() {
            if let Some(ms) = t {
                self.frames[i] += 1;
                self.sum_ms[i] += ms;
                self.max_ms[i] = self.max_ms[i].max(ms);
            }
        }
    }

    /// The frames of `other` too.
    pub fn merge(&mut self, other: &GpuOutside) {
        for i in 0..3 {
            self.frames[i] += other.frames[i];
            self.sum_ms[i] += other.sum_ms[i];
            self.max_ms[i] = self.max_ms[i].max(other.max_ms[i]);
        }
    }
}

/// The GPU ticks of one frame: its first command, its first pass, the end
/// of its post passes, its last command.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct FrameSpan {
    pub frame: u64,
    pub ticks: [u64; 4],
}

/// The times of `span` (ms), in [`GpuOutside::KEYS`] order. `between` only
/// when `before` (index and last command of the frame read before it) is
/// the frame just before; a part whose ticks go backwards (a timestamp not
/// written, a counter reset) is None.
pub(crate) fn times(span: &FrameSpan, before: Option<(u64, u64)>, period_ns: f32) -> [Option<f32>; 3] {
    let ms = |a: u64, b: u64| (b >= a).then(|| (b - a) as f64 * period_ns as f64 / 1e6).map(|v| v as f32);
    let [begin, first, post, end] = span.ticks;
    let between = before
        .filter(|&(frame, _)| frame + 1 == span.frame)
        .and_then(|(_, last)| ms(last, begin));
    [between, ms(begin, first), ms(post, end)]
}

/// The two timestamps of each frame and what has been read of them.
pub(crate) struct SpanTimer {
    /// `[first command, last command]` of the frame being drawn.
    pub query: wgpu::QuerySet,
    pub resolve: wgpu::Buffer,
    /// The frame each readback slot holds the span of (None: the slot's
    /// frame wrote none).
    pub slot_frame: [Cell<Option<u64>>; 3],
    /// The newest frame read: its index and its last command's tick.
    last: Option<(u64, u64)>,
    /// Frames read by the current harvest, in any order.
    read: Vec<FrameSpan>,
    /// Their times since the last frame result.
    pending: GpuOutside,
}

impl SpanTimer {
    pub fn new(device: &wgpu::Device) -> Self {
        SpanTimer {
            query: device.create_query_set(&wgpu::QuerySetDescriptor {
                label: Some("frame span timer"),
                ty: wgpu::QueryType::Timestamp,
                count: 2,
            }),
            resolve: device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("frame span resolve"),
                size: SPAN_BYTES,
                usage: wgpu::BufferUsages::QUERY_RESOLVE | wgpu::BufferUsages::COPY_SRC,
                mapped_at_creation: false,
            }),
            slot_frame: Default::default(),
            last: None,
            read: Vec::new(),
            pending: GpuOutside::default(),
        }
    }

    /// A command buffer with the frame's first timestamp, to submit first,
    /// before its uploads.
    pub fn begin(&self, device: &wgpu::Device) -> wgpu::CommandBuffer {
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("frame span begin"),
        });
        encoder.write_timestamp(&self.query, 0);
        encoder.finish()
    }

    /// A command buffer with the frame's last timestamp, to submit last:
    /// both are copied into `readback` at `at`, mapped with the frame's
    /// other timestamps.
    pub fn end(&self, device: &wgpu::Device, readback: &wgpu::Buffer, at: u64) -> wgpu::CommandBuffer {
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("frame span end"),
        });
        encoder.write_timestamp(&self.query, 1);
        encoder.resolve_query_set(&self.query, 0..2, &self.resolve, 0);
        encoder.copy_buffer_to_buffer(&self.resolve, 0, readback, at, SPAN_BYTES);
        encoder.finish()
    }

    /// A frame read back: `bytes` its span, `first` and `post` the ticks of
    /// its first pass and of the end of its post passes.
    pub fn read(&mut self, frame: u64, bytes: &[u8], first: u64, post: u64) {
        let [begin, end] = crate::readback::u64_array::<2>(bytes);
        self.read.push(FrameSpan {
            frame,
            ticks: [begin, first, post, end],
        });
    }

    /// After a harvest: the times of the frames read, in frame order (a
    /// frame's `between` needs the one before it), logged one line each
    /// with AURORA_PROFILE_FRAMES.
    pub fn finish_harvest(&mut self, period_ns: f32, log_frames: bool) {
        if self.read.is_empty() {
            return;
        }
        self.read.sort_by_key(|s| s.frame);
        for span in std::mem::take(&mut self.read) {
            let t = times(&span, self.last, period_ns);
            self.pending.add(t);
            if log_frames {
                let show = |v: Option<f32>| v.map_or("-".to_string(), |ms| format!("{ms:.3}"));
                log::info!(
                    "gpu outside: frame={} between={} copies={} interface={}",
                    span.frame,
                    show(t[0]),
                    show(t[1]),
                    show(t[2])
                );
            }
            self.last = Some((span.frame, span.ticks[3]));
        }
    }

    /// The times read since the last call; None when no frame was read.
    pub fn take(&mut self) -> Option<GpuOutside> {
        let out = std::mem::take(&mut self.pending);
        (out.frames.iter().any(|&n| n > 0)).then_some(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 1 ns a tick: 1 ms is 1,000,000 ticks.
    fn span(frame: u64, ticks_ms: [f64; 4]) -> FrameSpan {
        FrameSpan {
            frame,
            ticks: ticks_ms.map(|ms| (ms * 1e6) as u64),
        }
    }

    #[test]
    fn the_three_parts_of_a_frame() {
        let s = span(11, [20.0, 21.5, 27.0, 28.25]);
        let t = times(&s, Some((10, (14.0 * 1e6) as u64)), 1.0);
        assert_eq!(t, [Some(6.0), Some(1.5), Some(1.25)]);
    }

    #[test]
    fn between_needs_the_frame_just_before() {
        let s = span(12, [20.0, 21.0, 27.0, 28.0]);
        // the frame before was not measured: no between, the rest stays
        assert_eq!(times(&s, Some((10, 0)), 1.0), [None, Some(1.0), Some(1.0)]);
        assert_eq!(times(&s, None, 1.0), [None, Some(1.0), Some(1.0)]);
    }

    #[test]
    fn ticks_going_backwards_give_no_time() {
        let s = span(11, [20.0, 19.0, 27.0, 26.0]);
        assert_eq!(times(&s, Some((10, (25.0 * 1e6) as u64)), 1.0), [None, None, None]);
    }

    #[test]
    fn the_period_scales_the_ticks() {
        // 2 ns a tick
        let s = FrameSpan {
            frame: 1,
            ticks: [0, 500_000, 1_000_000, 1_500_000],
        };
        assert_eq!(times(&s, None, 2.0), [None, Some(1.0), Some(1.0)]);
    }

    #[test]
    fn sums_and_longest_by_part() {
        let mut out = GpuOutside::default();
        out.add([Some(2.0), Some(1.0), None]);
        out.add([Some(6.0), Some(0.5), Some(0.25)]);
        assert_eq!(out.frames, [2, 2, 1]);
        assert_eq!(out.sum_ms, [8.0, 1.5, 0.25]);
        assert_eq!(out.max_ms, [6.0, 1.0, 0.25]);
        let mut all = GpuOutside::default();
        all.merge(&out);
        all.merge(&out);
        assert_eq!(all.frames, [4, 4, 2]);
        assert_eq!(all.max_ms, [6.0, 1.0, 0.25]);
    }
}

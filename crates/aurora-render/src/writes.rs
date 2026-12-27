//! Write journal of a frame.
//!
//! `Queue::write_buffer` / `write_texture` take effect at the next
//! `Queue::submit`, whoever calls it. With the frame encoded and submitted
//! by the render thread while the main thread already prepares the next one
//! (render_thread.rs), a write made directly by the main thread for frame
//! N+1 would land in frame N: records moved before their palette, geometry
//! overwritten under draws that still read the old mesh.
//!
//! So the main thread never touches the queue. Everything it would have
//! written or submitted is recorded here, in order, with the frame being
//! built; the render thread replays the journal of frame N right before it
//! encodes frame N. The replay makes exactly the queue calls the main
//! thread used to make, in the same order, so uploads keep their place
//! relative to each other and to the draws that use them (a copy submitted
//! mid-frame, as an arena growth, still sees the writes recorded before it
//! and not those recorded after).
//!
//! Small writes share a buffer reused from frame to frame. A streamed
//! texture can hand over its large levels instead of copying them into it.

use std::ops::Range;

/// Where tightly packed RGBA8 rows go in a texture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TexelDst {
    pub mip: u32,
    pub x: u32,
    pub y: u32,
    pub layer: u32,
    pub width: u32,
    pub height: u32,
}

impl TexelDst {
    /// Bytes of the rectangle.
    pub fn bytes(&self) -> usize {
        self.width as usize * self.height as usize * 4
    }
}

/// A journal keeps the memory of a frame up to this size for the next ones
/// (a busy region writes about a megabyte of records and palettes a frame).
const KEEP_BYTES: usize = 8 << 20;

#[derive(Debug)]
enum Texels {
    Copied(Range<usize>),
    Owned(Vec<u8>),
}

/// One recorded queue call.
#[derive(Debug)]
enum Op<B, T, E> {
    Buffer {
        buffer: B,
        offset: u64,
        data: Range<usize>,
    },
    Texture {
        texture: T,
        dst: TexelDst,
        data: Texels,
        /// The texture table's slot whose texels these are ([`NO_SLOT`]
        /// when none is named).
        slot: u32,
    },
    /// Copies submitted before the end of the frame (an arena growth, with
    /// the staged copies recorded before it): they must see the writes
    /// above and none of those below.
    Submit(Vec<E>),
}

/// A texture write that names no slot of the texture table.
pub const NO_SLOT: u32 = u32::MAX;

/// What replays a journal: the queue, or a recorder in the tests.
pub trait WriteSink<B, T, E> {
    fn write_buffer(&mut self, buffer: &B, offset: u64, data: &[u8]);
    fn write_texture(&mut self, texture: &T, dst: TexelDst, data: &[u8]);
    /// A texture write and the texture table's slot its texels belong to
    /// ([`NO_SLOT`] for none): a sink that cannot make the write reports
    /// the slot, for the texture to be sent again (write_staging.rs).
    fn write_slot_texture(&mut self, texture: &T, dst: TexelDst, data: &[u8], _slot: u32) {
        self.write_texture(texture, dst, data);
    }
    fn submit(&mut self, encoders: Vec<E>);
}

/// Ordered queue calls of one frame, generic over the GPU handles so the
/// ordering is tested without a device.
#[derive(Debug)]
pub struct Journal<B, T, E> {
    ops: Vec<Op<B, T, E>>,
    data: Vec<u8>,
    owned_bytes: usize,
}

impl<B, T, E> Default for Journal<B, T, E> {
    fn default() -> Self {
        Journal {
            ops: Vec::new(),
            data: Vec::new(),
            owned_bytes: 0,
        }
    }
}

impl<B: Clone, T: Clone, E> Journal<B, T, E> {
    fn push_data(&mut self, data: &[u8]) -> Range<usize> {
        let start = self.data.len();
        self.data.extend_from_slice(data);
        start..self.data.len()
    }

    /// As `Queue::write_buffer`. Nothing is recorded for empty data.
    pub fn write_buffer(&mut self, buffer: &B, offset: u64, data: &[u8]) {
        if data.is_empty() {
            return;
        }
        let data = self.push_data(data);
        self.ops.push(Op::Buffer {
            buffer: buffer.clone(),
            offset,
            data,
        });
    }

    /// One write, gathering the values directly into the journal.
    pub(crate) fn write_buffer_values<P: bytemuck::Pod>(&mut self, buffer: &B, offset: u64, values: impl ExactSizeIterator<Item = P>) {
        let start = self.data.len();
        self.data.reserve(values.len() * std::mem::size_of::<P>());
        for v in values {
            self.data.extend_from_slice(bytemuck::bytes_of(&v));
        }
        if self.data.len() != start {
            self.ops.push(Op::Buffer {
                buffer: buffer.clone(),
                offset,
                data: start..self.data.len(),
            });
        }
    }

    /// As `Queue::write_texture` for RGBA8 rows of `dst.width` pixels;
    /// `data` must hold the whole rectangle (longer data is cut).
    pub fn write_texture(&mut self, texture: &T, dst: TexelDst, data: &[u8]) {
        self.write_slot_texture(texture, dst, data, NO_SLOT);
    }

    /// [`Self::write_texture`] of the texels of the texture table's `slot`,
    /// which the replay reports if the write cannot be made.
    pub fn write_slot_texture(&mut self, texture: &T, dst: TexelDst, data: &[u8], slot: u32) {
        let Some(data) = data.get(..dst.bytes()).filter(|d| !d.is_empty()) else {
            return;
        };
        let data = self.push_data(data);
        self.ops.push(Op::Texture {
            texture: texture.clone(),
            dst,
            data: Texels::Copied(data),
            slot,
        });
    }

    /// Keep a decoded RGBA level until replay, with the same length and
    /// lost-write reporting as a copied level. Leave short inputs alone.
    pub(crate) fn take_slot_texture(&mut self, texture: &T, dst: TexelDst, pixels: &mut Vec<u8>, slot: u32) {
        let n = dst.bytes();
        if n == 0 || pixels.len() < n {
            return;
        }
        let mut data = std::mem::take(pixels);
        data.truncate(n);
        self.owned_bytes += n;
        self.ops.push(Op::Texture {
            texture: texture.clone(),
            dst,
            data: Texels::Owned(data),
            slot,
        });
    }

    /// As `Queue::submit`, at this point of the frame.
    pub fn submit(&mut self, encoders: Vec<E>) {
        if !encoders.is_empty() {
            self.ops.push(Op::Submit(encoders));
        }
    }

    pub fn is_empty(&self) -> bool {
        self.ops.is_empty()
    }

    /// Forget what was recorded (nobody is left to replay it).
    pub fn clear(&mut self) {
        self.ops.clear();
        self.owned_bytes = 0;
        self.data.clear();
    }

    /// Bytes recorded since the last replay.
    pub fn bytes(&self) -> usize {
        self.data.len() + self.owned_bytes
    }

    /// Bytes of the buffer writes recorded since the last replay: what a
    /// staging buffer must hold for them (write_staging.rs).
    pub fn buffer_bytes(&self) -> usize {
        self.ops
            .iter()
            .map(|op| match op {
                Op::Buffer { data, .. } => data.len(),
                _ => 0,
            })
            .sum()
    }

    /// Bytes the texture writes recorded since the last replay take staged
    /// for a buffer-to-texture copy, rows padded (write_staging.rs).
    pub fn texture_staged_bytes(&self) -> u64 {
        self.ops
            .iter()
            .map(|op| match op {
                Op::Texture { dst, .. } => crate::write_staging::staged_len(dst.width, dst.height),
                _ => 0,
            })
            .sum()
    }

    /// Recorded buffer writes, texture writes and submits (diagnostics).
    pub fn counts(&self) -> [usize; 3] {
        let mut n = [0; 3];
        for op in &self.ops {
            match op {
                Op::Buffer { .. } => n[0] += 1,
                Op::Texture { .. } => n[1] += 1,
                Op::Submit(_) => n[2] += 1,
            }
        }
        n
    }

    /// Make the recorded calls, in order; the journal comes back empty with
    /// its memory kept for the next frame. The memory of an unusual frame
    /// (a burst of texture writes: tens of megabytes) is given back instead
    /// of staying with every packet buffer.
    pub fn replay(&mut self, sink: &mut impl WriteSink<B, T, E>) {
        for op in self.ops.drain(..) {
            match op {
                Op::Buffer { buffer, offset, data } => sink.write_buffer(&buffer, offset, &self.data[data]),
                Op::Texture { texture, dst, data, slot } => {
                    let bytes = match &data {
                        Texels::Copied(range) => &self.data[range.clone()],
                        Texels::Owned(pixels) => pixels.as_slice(),
                    };
                    sink.write_slot_texture(&texture, dst, bytes, slot);
                }
                Op::Submit(encoders) => sink.submit(encoders),
            }
        }
        self.owned_bytes = 0;
        if self.data.len() > KEEP_BYTES {
            self.data = Vec::new();
        }
        self.data.clear();
    }
}

/// The journal of the renderer: what the main thread records for a frame.
pub type GpuWrites = Journal<wgpu::Buffer, wgpu::Texture, wgpu::CommandEncoder>;

/// Replays a journal on the queue (tests).
pub struct QueueSink<'a>(pub &'a wgpu::Queue);

/// [`QueueSink`] of the render thread: its submits (the arenas' growth
/// copies) are noted for the line of a device loss, as the frame's own
/// submit is (device_lost.rs `submit_tracked`).
pub struct TrackedSink<'a> {
    pub queue: &'a wgpu::Queue,
    pub lost: &'a crate::device_lost::DeviceLost,
    pub frame: u64,
}

impl WriteSink<wgpu::Buffer, wgpu::Texture, wgpu::CommandEncoder> for TrackedSink<'_> {
    fn write_buffer(&mut self, buffer: &wgpu::Buffer, offset: u64, data: &[u8]) {
        QueueSink(self.queue).write_buffer(buffer, offset, data);
    }

    fn write_texture(&mut self, texture: &wgpu::Texture, dst: TexelDst, data: &[u8]) {
        QueueSink(self.queue).write_texture(texture, dst, data);
    }

    fn submit(&mut self, encoders: Vec<wgpu::CommandEncoder>) {
        crate::device_lost::submit_tracked(self.lost, self.queue, self.frame, encoders.into_iter().map(|e| e.finish()));
    }
}

impl WriteSink<wgpu::Buffer, wgpu::Texture, wgpu::CommandEncoder> for QueueSink<'_> {
    fn write_buffer(&mut self, buffer: &wgpu::Buffer, offset: u64, data: &[u8]) {
        self.0.write_buffer(buffer, offset, data);
    }

    fn write_texture(&mut self, texture: &wgpu::Texture, dst: TexelDst, data: &[u8]) {
        self.0.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture,
                mip_level: dst.mip,
                origin: wgpu::Origin3d {
                    x: dst.x,
                    y: dst.y,
                    z: dst.layer,
                },
                aspect: wgpu::TextureAspect::All,
            },
            data,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(dst.width * 4),
                rows_per_image: Some(dst.height),
            },
            wgpu::Extent3d {
                width: dst.width,
                height: dst.height,
                depth_or_array_layers: 1,
            },
        );
    }

    fn submit(&mut self, encoders: Vec<wgpu::CommandEncoder>) {
        self.0.submit(encoders.into_iter().map(|e| e.finish()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What a replay did, in order.
    #[derive(Debug, PartialEq)]
    enum Call {
        Buffer(u32, u64, Vec<u8>),
        Texture(u32, TexelDst, Vec<u8>),
        Submit(Vec<&'static str>),
    }

    #[derive(Default)]
    struct Recorder(Vec<Call>);

    impl WriteSink<u32, u32, &'static str> for Recorder {
        fn write_buffer(&mut self, buffer: &u32, offset: u64, data: &[u8]) {
            self.0.push(Call::Buffer(*buffer, offset, data.to_vec()));
        }

        fn write_texture(&mut self, texture: &u32, dst: TexelDst, data: &[u8]) {
            self.0.push(Call::Texture(*texture, dst, data.to_vec()));
        }

        fn submit(&mut self, encoders: Vec<&'static str>) {
            self.0.push(Call::Submit(encoders));
        }
    }

    fn texel(layer: u32) -> TexelDst {
        TexelDst {
            mip: 0,
            x: 0,
            y: 0,
            layer,
            width: 1,
            height: 2,
        }
    }

    #[test]
    fn gathered_values_form_one_ordered_write() {
        let mut j: Journal<u32, u32, &'static str> = Journal::default();
        let data = [[-0.0, 1.0], [f32::from_bits(0x7fc08001), -2.0]];
        j.write_buffer(&7, 0, &[3; 4]);
        j.write_buffer_values(&5, 4, std::iter::empty::<f32>());
        j.write_buffer_values(&6, 16, data.into_iter());
        j.submit(vec!["copy"]);
        j.write_buffer(&8, 8, &[9; 4]);
        let mut r = Recorder::default();
        j.replay(&mut r);
        assert_eq!(
            r.0,
            vec![
                Call::Buffer(7, 0, vec![3; 4]),
                Call::Buffer(6, 16, bytemuck::cast_slice(&data).to_vec()),
                Call::Submit(vec!["copy"]),
                Call::Buffer(8, 8, vec![9; 4]),
            ]
        );
    }

    #[test]
    fn replay_keeps_the_recorded_order() {
        let mut j: Journal<u32, u32, &'static str> = Journal::default();
        // a mesh written, then the arena grows (copy of the old buffer,
        // after the staged copies recorded so far), then a write into the
        // new buffer: the growth must see the first write and not the last
        j.write_buffer(&1, 16, &[1, 2, 3, 4]);
        j.submit(vec!["staged copies", "grow"]);
        j.write_buffer(&2, 32, &[5, 6]);
        j.write_texture(&7, texel(3), &[9; 8]);
        assert_eq!(j.bytes(), 14);
        let mut r = Recorder::default();
        j.replay(&mut r);
        assert_eq!(
            r.0,
            vec![
                Call::Buffer(1, 16, vec![1, 2, 3, 4]),
                Call::Submit(vec!["staged copies", "grow"]),
                Call::Buffer(2, 32, vec![5, 6]),
                Call::Texture(7, texel(3), vec![9; 8]),
            ]
        );
    }

    #[test]
    fn a_replayed_journal_is_empty_and_reusable() {
        let mut j: Journal<u32, u32, &'static str> = Journal::default();
        j.write_buffer(&1, 0, &[1; 64]);
        let mut r = Recorder::default();
        j.replay(&mut r);
        assert!(j.is_empty());
        assert_eq!(j.bytes(), 0);
        // the next frame starts from offset 0 of the same memory
        let cap = j.data.capacity();
        j.write_buffer(&2, 8, &[2; 64]);
        assert_eq!(j.data.capacity(), cap);
        j.replay(&mut r);
        assert_eq!(r.0[1], Call::Buffer(2, 8, vec![2; 64]));
        // nothing recorded twice
        j.replay(&mut r);
        assert_eq!(r.0.len(), 2);
    }

    #[test]
    fn the_memory_of_a_burst_is_given_back() {
        let mut j: Journal<u32, u32, &'static str> = Journal::default();
        let mut r = Recorder::default();
        j.write_buffer(&1, 0, &vec![7; KEEP_BYTES + 1]);
        j.replay(&mut r);
        assert_eq!(j.data.capacity(), 0);
        // an ordinary frame keeps its memory
        j.write_buffer(&1, 0, &vec![7; 1 << 20]);
        j.replay(&mut r);
        assert!(j.data.capacity() >= 1 << 20);
    }

    #[test]
    fn empty_calls_are_not_recorded() {
        let mut j: Journal<u32, u32, &'static str> = Journal::default();
        j.write_buffer(&1, 0, &[]);
        j.submit(Vec::new());
        // data shorter than the rectangle: refused, as the texture table
        // checks before; longer: cut to the rectangle
        j.write_texture(&1, texel(0), &[0; 7]);
        assert!(j.is_empty());
        j.write_texture(&1, texel(0), &[4; 12]);
        let mut r = Recorder::default();
        j.replay(&mut r);
        assert_eq!(r.0, vec![Call::Texture(1, texel(0), vec![4; 8])]);
    }

    #[test]
    fn writes_of_two_frames_never_mix() {
        // frame N is handed over (its journal taken), frame N+1 records
        // while N is still to be replayed: N's replay holds only N's writes
        let mut building: Journal<u32, u32, &'static str> = Journal::default();
        building.write_buffer(&1, 0, &[10]);
        let mut frame_n = std::mem::take(&mut building);
        building.write_buffer(&1, 0, &[11]);
        let mut r = Recorder::default();
        frame_n.replay(&mut r);
        assert_eq!(r.0, vec![Call::Buffer(1, 0, vec![10])]);
        building.replay(&mut r);
        assert_eq!(r.0[1], Call::Buffer(1, 0, vec![11]));
    }

    #[test]
    fn texture_writes_are_counted_with_their_rows_padded() {
        let mut j: Journal<u32, u32, &'static str> = Journal::default();
        j.write_buffer(&1, 0, &[0; 12]);
        // 1 x 2 texels: a row padded to 256 bytes, then the last row's 4
        j.write_texture(&7, texel(0), &[9; 8]);
        // 64 x 3 texels: rows of 256 bytes already
        let wide = TexelDst {
            width: 64,
            height: 3,
            ..texel(1)
        };
        j.write_texture(&7, wide, &[1; 64 * 3 * 4]);
        assert_eq!(j.texture_staged_bytes(), 260 + 768);
        assert_eq!(j.buffer_bytes(), 12);
    }

    #[test]
    fn owned_levels_keep_their_allocation_and_replay_in_order() {
        let mut j: Journal<u32, u32, &'static str> = Journal::default();
        let mut short = vec![3; 7];
        j.take_slot_texture(&1, texel(0), &mut short, 13);
        assert_eq!(short, [3; 7]);
        assert!(j.is_empty());
        let mut large = vec![11; 9];
        let ptr = large.as_ptr();
        j.write_texture(&4, texel(0), &[1; 8]);
        j.take_slot_texture(&5, texel(1), &mut large, 14);
        assert!(large.is_empty());
        assert!(matches!(&j.ops[1], Op::Texture { data: Texels::Owned(v), .. } if v.as_ptr() == ptr));
        j.submit(vec!["copy"]);
        j.write_buffer(&2, 4, &[8; 4]);
        assert_eq!(j.bytes(), 20);
        assert_eq!(j.buffer_bytes(), 4);
        assert_eq!(j.texture_staged_bytes(), 520);
        assert_eq!(j.counts(), [1, 2, 1]);
        let mut r = Recorder::default();
        j.replay(&mut r);
        assert_eq!(
            r.0,
            vec![
                Call::Texture(4, texel(0), vec![1; 8]),
                Call::Texture(5, texel(1), vec![11; 8]),
                Call::Submit(vec!["copy"]),
                Call::Buffer(2, 4, vec![8; 4]),
            ]
        );
        assert_eq!(j.bytes(), 0);
        j.take_slot_texture(&1, texel(0), &mut vec![3; 8], 13);
        assert_eq!(j.bytes(), 8);
        j.clear();
        assert!(j.is_empty());
        assert_eq!(j.bytes(), 0);
    }

    #[test]
    fn texture_writes_carry_their_slot_to_the_sink() {
        #[derive(Default)]
        struct Slots(Vec<u32>);
        impl WriteSink<u32, u32, &'static str> for Slots {
            fn write_buffer(&mut self, _: &u32, _: u64, _: &[u8]) {}
            fn write_texture(&mut self, _: &u32, _: TexelDst, _: &[u8]) {
                unreachable!("the slot is passed along");
            }
            fn write_slot_texture(&mut self, _: &u32, _: TexelDst, _: &[u8], slot: u32) {
                self.0.push(slot);
            }
            fn submit(&mut self, _: Vec<&'static str>) {}
        }
        let mut j: Journal<u32, u32, &'static str> = Journal::default();
        j.write_slot_texture(&7, texel(0), &[1; 8], 42);
        j.write_texture(&7, texel(1), &[2; 8]);
        j.take_slot_texture(&7, texel(2), &mut vec![4; 8], 17);
        let mut s = Slots::default();
        j.replay(&mut s);
        assert_eq!(s.0, vec![42, NO_SLOT, 17]);
        // a sink that names no slot gets the plain write
        j.write_slot_texture(&7, texel(0), &[3; 8], 5);
        let mut r = Recorder::default();
        j.replay(&mut r);
        assert_eq!(r.0, vec![Call::Texture(7, texel(0), vec![3; 8])]);
    }
}

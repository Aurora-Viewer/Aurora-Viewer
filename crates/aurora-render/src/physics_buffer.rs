//! Dedicated multi-channel GPU side-buffer for active-avatar physics payloads.
//!
//! Keeps `PALETTE_STRIDE` at stock 277 when physics is off or for idle
//! skeletons. Layout (all indexed in `mat4x4<f32>` units, ABI v1):
//! - Matrix `0`:
//!   - Column `0`: `vec4<u32>(skel_count, ch0_curr_base, ch0_prev_base, abi_flags)`
//!     where `abi_flags = (ch0_stride << 16) | (channel_mask << 8) | PHYSICS_ABI_VERSION`.
//!   - Columns `1..=3`: `vec4<u32>(curr_base, prev_base, stride_mats, active_count)`
//!     for channels `1..=3` (all zeroes when a channel is inactive).
//! - Matrices `1 .. 1 + ceil(skel_count / 4)`: per-skeleton `vec4<u32>` slot
//!   directory (`.x` = ch0 body/face/groin, `.y` = ch1 extended colliders/zones,
//!   `.z` = ch2 cloth/hair strands, `.w` = ch3 custom/auxiliary; `PHYSICS_SLOT_NONE` = inactive).
//! - Dense channel slices: for each active channel `c`, `[curr_base .. prev_base]`
//!   holds current-frame blocks (`active_count * stride_mats`) and
//!   `[prev_base .. prev_base + active_count * stride_mats]` holds previous-frame
//!   blocks for motion vectors.

use crate::gpu_alloc::{Backoff, grow_upload_buffer};
use crate::types::{AVATAR_PHYSICS_EXTRA_ENTRIES, AVATAR_SOFT_TISSUE_ENTRIES};
use crate::writes::GpuWrites;
use std::collections::HashMap;

pub const PHYSICS_SLOT_NONE: u32 = u32::MAX;
pub const PHYSICS_ABI_VERSION: u32 = 1;
#[allow(dead_code)]
pub const PHYSICS_CHANNEL_BODY: usize = 0;
#[allow(dead_code)]
pub const PHYSICS_CHANNEL_EXTRA: usize = 1;
#[allow(dead_code)]
pub const PHYSICS_CHANNEL_STRANDS: usize = 2;
#[allow(dead_code)]
pub const PHYSICS_CHANNEL_CUSTOM: usize = 3;
pub const PHYSICS_CHANNEL_COUNT: usize = 4;

const BODY_MATS: usize = AVATAR_SOFT_TISSUE_ENTRIES as usize;
const EXTRA_MATS: usize = AVATAR_PHYSICS_EXTRA_ENTRIES as usize;

/// Active skeleton payloads for a single physics side-buffer channel.
#[derive(Clone, Copy)]
pub(crate) struct PhysicsChannelSlice<'a> {
    pub stride_mats: usize,
    pub blocks: &'a [(u32, &'a [[[f32; 4]; 4]])],
}

impl<'a> PhysicsChannelSlice<'a> {
    pub const EMPTY: Self = Self {
        stride_mats: 0,
        blocks: &[],
    };
}

pub(crate) struct PhysicsSideBuffer {
    empty: wgpu::Buffer,
    buffer: wgpu::Buffer,
    using_empty: bool,
    backoff: Backoff,
    scratch: Vec<[[f32; 4]; 4]>,
    prev_channels: [HashMap<u32, Vec<[[f32; 4]; 4]>>; PHYSICS_CHANNEL_COUNT],
}

impl PhysicsSideBuffer {
    pub(crate) fn new(device: &wgpu::Device) -> Self {
        let empty = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("empty physics side-buffer"),
            size: 64,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        Self {
            buffer: empty.clone(),
            empty,
            using_empty: true,
            backoff: Backoff::default(),
            scratch: Vec::new(),
            prev_channels: std::array::from_fn(|_| HashMap::new()),
        }
    }

    pub(crate) fn buffer(&self) -> &wgpu::Buffer {
        if self.using_empty { &self.empty } else { &self.buffer }
    }

    /// Pack active-avatar body blocks (channel 0) into the dense side-buffer.
    /// Returns `true` if the bound buffer handle changed (caller must bump `bind_generation`).
    #[allow(dead_code)]
    pub(crate) fn update_body(
        &mut self,
        device: &wgpu::Device,
        writes: &mut GpuWrites,
        skel_count: usize,
        blocks: &[(u32, [[[f32; 4]; 4]; BODY_MATS])],
    ) -> bool {
        self.update_body_and_extra(device, writes, skel_count, blocks, &[])
    }

    /// Pack active-avatar Channel 0 (`BODY`) and Channel 1 (`EXTRA` unquantized colliders/planes).
    /// Returns `true` if the bound buffer handle changed (caller must bump `bind_generation`).
    pub(crate) fn update_body_and_extra(
        &mut self,
        device: &wgpu::Device,
        writes: &mut GpuWrites,
        skel_count: usize,
        body_blocks: &[(u32, [[[f32; 4]; 4]; BODY_MATS])],
        extra_blocks: &[(u32, [[[f32; 4]; 4]; EXTRA_MATS])],
    ) -> bool {
        if (body_blocks.is_empty() && extra_blocks.is_empty()) || skel_count == 0 {
            return self.update_channels(device, writes, skel_count, &[PhysicsChannelSlice::EMPTY; PHYSICS_CHANNEL_COUNT]);
        }
        let body_refs: Vec<(u32, &[[[f32; 4]; 4]])> = body_blocks.iter().map(|(slot, blk)| (*slot, blk.as_slice())).collect();
        let extra_refs: Vec<(u32, &[[[f32; 4]; 4]])> = extra_blocks.iter().map(|(slot, blk)| (*slot, blk.as_slice())).collect();
        let ch0 = if body_refs.is_empty() {
            PhysicsChannelSlice::EMPTY
        } else {
            PhysicsChannelSlice {
                stride_mats: BODY_MATS,
                blocks: &body_refs,
            }
        };
        let ch1 = if extra_refs.is_empty() {
            PhysicsChannelSlice::EMPTY
        } else {
            PhysicsChannelSlice {
                stride_mats: EXTRA_MATS,
                blocks: &extra_refs,
            }
        };
        let channels = [ch0, ch1, PhysicsChannelSlice::EMPTY, PhysicsChannelSlice::EMPTY];
        self.update_channels(device, writes, skel_count, &channels)
    }

    /// Pack up to 4 independent active-avatar physics channels into the dense side-buffer.
    /// Returns `true` if the bound buffer handle changed (caller must bump `bind_generation`).
    pub(crate) fn update_channels(
        &mut self,
        device: &wgpu::Device,
        writes: &mut GpuWrites,
        skel_count: usize,
        channels: &[PhysicsChannelSlice<'_>; PHYSICS_CHANNEL_COUNT],
    ) -> bool {
        if !pack_channels(skel_count, channels, &mut self.prev_channels, &mut self.scratch) {
            let changed = !self.using_empty;
            self.using_empty = true;
            return changed;
        }

        let bytes = (self.scratch.len() * 64) as u64;
        let mut rebound = self.using_empty;
        if self.using_empty || bytes > self.buffer.size() {
            if self.buffer.size() < bytes {
                if grow_upload_buffer(device, &mut self.buffer, &mut self.backoff, "physics side-buffer", bytes) {
                    rebound = true;
                } else {
                    self.using_empty = true;
                    return !rebound;
                }
            }
            self.using_empty = false;
        }
        writes.write_buffer(&self.buffer, 0, bytemuck::cast_slice(&self.scratch));
        rebound
    }
}

/// Pure CPU packer for the multi-channel ABI v1 side-buffer layout.
/// Returns `false` when no channel has any valid active blocks.
pub(crate) fn pack_channels(
    skel_count: usize,
    channels: &[PhysicsChannelSlice<'_>; PHYSICS_CHANNEL_COUNT],
    prev_channels: &mut [HashMap<u32, Vec<[[f32; 4]; 4]>>; PHYSICS_CHANNEL_COUNT],
    out: &mut Vec<[[f32; 4]; 4]>,
) -> bool {
    if skel_count == 0 {
        for prev in prev_channels.iter_mut() {
            prev.clear();
        }
        out.clear();
        return false;
    }

    let mut active_counts = [0usize; PHYSICS_CHANNEL_COUNT];
    let mut channel_mask = 0u32;
    for (ch, slice) in channels.iter().enumerate() {
        if slice.stride_mats == 0 || slice.blocks.is_empty() {
            continue;
        }
        let valid = slice
            .blocks
            .iter()
            .filter(|(slot, blk)| (*slot as usize) < skel_count && blk.len() == slice.stride_mats)
            .count();
        if valid > 0 {
            active_counts[ch] = valid;
            channel_mask |= 1u32 << ch;
        }
    }

    if channel_mask == 0 {
        for prev in prev_channels.iter_mut() {
            prev.clear();
        }
        out.clear();
        return false;
    }

    let dir_mats = skel_count.div_ceil(4);
    let dir_end = 1 + dir_mats;

    let mut curr_bases = [0usize; PHYSICS_CHANNEL_COUNT];
    let mut prev_bases = [0usize; PHYSICS_CHANNEL_COUNT];
    let mut cursor = dir_end;
    for ch in 0..PHYSICS_CHANNEL_COUNT {
        let count = active_counts[ch];
        if count == 0 {
            continue;
        }
        let slice_mats = count * channels[ch].stride_mats;
        curr_bases[ch] = cursor;
        prev_bases[ch] = cursor + slice_mats;
        cursor += slice_mats * 2;
    }

    out.clear();
    out.resize(cursor, [[0.0; 4]; 4]);

    // Matrix 0, col 0: core header + ABI flags (ch0 stride in high 16 bits, channel mask in bits 8..12, version in bits 0..8).
    let ch0_stride_u32 = if active_counts[0] > 0 {
        (channels[0].stride_mats as u32).min(u16::MAX as u32)
    } else {
        0u32
    };
    let abi_flags = (ch0_stride_u32 << 16) | (channel_mask << 8) | PHYSICS_ABI_VERSION;
    out[0][0] = [
        f32::from_bits(skel_count as u32),
        f32::from_bits(curr_bases[0] as u32),
        f32::from_bits(prev_bases[0] as u32),
        f32::from_bits(abi_flags),
    ];

    // Matrix 0, cols 1..=3: per-channel descriptors (curr_base, prev_base, stride_mats, active_count).
    for ch in 1..PHYSICS_CHANNEL_COUNT {
        if active_counts[ch] > 0 {
            out[0][ch] = [
                f32::from_bits(curr_bases[ch] as u32),
                f32::from_bits(prev_bases[ch] as u32),
                f32::from_bits(channels[ch].stride_mats as u32),
                f32::from_bits(active_counts[ch] as u32),
            ];
        }
    }

    // Initialize slot directory with PHYSICS_SLOT_NONE across all 4 channel lanes.
    let none = f32::from_bits(PHYSICS_SLOT_NONE);
    for m in &mut out[1..dir_end] {
        *m = [[none; 4]; 4];
    }

    // Write dense current + previous payloads and populate directory offsets.
    for ch in 0..PHYSICS_CHANNEL_COUNT {
        let count = active_counts[ch];
        if count == 0 {
            prev_channels[ch].clear();
            continue;
        }
        let stride = channels[ch].stride_mats;
        let mut next_prev = HashMap::with_capacity(count);
        let mut packed_i = 0usize;
        for &(slot, curr) in channels[ch].blocks {
            let s = slot as usize;
            if s >= skel_count || curr.len() != stride {
                continue;
            }
            let rel = packed_i * stride;
            out[1 + s / 4][s % 4][ch] = f32::from_bits(rel as u32);

            let c_off = curr_bases[ch] + rel;
            out[c_off..c_off + stride].copy_from_slice(curr);

            let prev_slice = prev_channels[ch]
                .get(&slot)
                .filter(|p| p.len() == stride)
                .map(|p| p.as_slice())
                .unwrap_or(curr);
            let p_off = prev_bases[ch] + rel;
            out[p_off..p_off + stride].copy_from_slice(prev_slice);

            next_prev.insert(slot, curr.to_vec());
            packed_i += 1;
        }
        prev_channels[ch] = next_prev;
    }

    true
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mat_tag(v: f32) -> [[f32; 4]; 4] {
        [
            [v, 0.0, 0.0, 0.0],
            [0.0, v, 0.0, 0.0],
            [0.0, 0.0, v, 0.0],
            [0.0, 0.0, 0.0, 1.0],
        ]
    }

    fn u32_col(m: &[[f32; 4]; 4], col: usize) -> [u32; 4] {
        [
            m[col][0].to_bits(),
            m[col][1].to_bits(),
            m[col][2].to_bits(),
            m[col][3].to_bits(),
        ]
    }

    #[test]
    fn pack_channels_empty_clears_history_and_returns_false() {
        let mut prev: [HashMap<u32, Vec<[[f32; 4]; 4]>>; PHYSICS_CHANNEL_COUNT] =
            std::array::from_fn(|_| HashMap::new());
        prev[0].insert(0, vec![mat_tag(1.0); 2]);
        let mut out = vec![mat_tag(9.0)];
        let ok = pack_channels(4, &[PhysicsChannelSlice::EMPTY; PHYSICS_CHANNEL_COUNT], &mut prev, &mut out);
        assert!(!ok);
        assert!(out.is_empty());
        assert!(prev[0].is_empty());
    }

    #[test]
    fn pack_channels_body_header_and_prev_history() {
        let mut prev: [HashMap<u32, Vec<[[f32; 4]; 4]>>; PHYSICS_CHANNEL_COUNT] =
            std::array::from_fn(|_| HashMap::new());
        let mut out = Vec::new();

        let b1 = [mat_tag(1.0), mat_tag(2.0)];
        let ch = [
            PhysicsChannelSlice { stride_mats: 2, blocks: &[(3, &b1)] },
            PhysicsChannelSlice::EMPTY,
            PhysicsChannelSlice::EMPTY,
            PhysicsChannelSlice::EMPTY,
        ];
        assert!(pack_channels(5, &ch, &mut prev, &mut out));
        let hdr0 = u32_col(&out[0], 0);
        assert_eq!(hdr0[0], 5); // skel_count
        assert_eq!(hdr0[1], 3); // 1 header + ceil(5/4)=2 dir mats
        assert_eq!(hdr0[2], 5); // curr_base(3) + 1*2
        assert_eq!(hdr0[3] & 0xff, PHYSICS_ABI_VERSION);
        assert_eq!((hdr0[3] >> 8) & 0xf, 0b0001);
        assert_eq!(hdr0[3] >> 16, 2);

        // First frame seeds prev == curr.
        assert_eq!(out[3][0][0], 1.0);
        assert_eq!(out[5][0][0], 1.0);

        // Second frame puts new data in curr and frame-1 data in prev.
        let b2 = [mat_tag(7.0), mat_tag(8.0)];
        let ch2 = [
            PhysicsChannelSlice { stride_mats: 2, blocks: &[(3, &b2)] },
            PhysicsChannelSlice::EMPTY,
            PhysicsChannelSlice::EMPTY,
            PhysicsChannelSlice::EMPTY,
        ];
        assert!(pack_channels(5, &ch2, &mut prev, &mut out));
        assert_eq!(out[3][0][0], 7.0);
        assert_eq!(out[5][0][0], 1.0);
    }

    #[test]
    fn pack_channels_multi_channel_independent_strides_and_directory_lanes() {
        let mut prev: [HashMap<u32, Vec<[[f32; 4]; 4]>>; PHYSICS_CHANNEL_COUNT] =
            std::array::from_fn(|_| HashMap::new());
        let mut out = Vec::new();

        let body_a = [mat_tag(10.0), mat_tag(11.0)];
        let extra_b = [mat_tag(20.0), mat_tag(21.0), mat_tag(22.0)];
        let strand_a = [mat_tag(30.0)];

        let ch = [
            PhysicsChannelSlice { stride_mats: 2, blocks: &[(1, &body_a)] },
            PhysicsChannelSlice { stride_mats: 3, blocks: &[(6, &extra_b)] },
            PhysicsChannelSlice { stride_mats: 1, blocks: &[(1, &strand_a)] },
            PhysicsChannelSlice::EMPTY,
        ];
        assert!(pack_channels(8, &ch, &mut prev, &mut out));

        // Header checks.
        let h0 = u32_col(&out[0], 0);
        let h1 = u32_col(&out[0], 1);
        let h2 = u32_col(&out[0], 2);
        let h3 = u32_col(&out[0], 3);
        assert_eq!((h0[3] >> 8) & 0xf, 0b0111);
        assert_eq!(h0[1], 3); // 1 header + 2 dir mats
        assert_eq!(h1, [7, 10, 3, 1]); // after ch0 (4 mats): curr=7, prev=10, stride=3, count=1
        assert_eq!(h2, [13, 14, 1, 1]); // after ch1 (6 mats): curr=13, prev=14, stride=1, count=1
        assert_eq!(h3, [0, 0, 0, 0]);

        // Directory lookup for slot 1 (dir mat 1, col 1) and slot 6 (dir mat 2, col 2).
        let dir1 = u32_col(&out[1], 1);
        assert_eq!(dir1, [0, PHYSICS_SLOT_NONE, 0, PHYSICS_SLOT_NONE]);
        let dir6 = u32_col(&out[2], 2);
        assert_eq!(dir6, [PHYSICS_SLOT_NONE, 0, PHYSICS_SLOT_NONE, PHYSICS_SLOT_NONE]);

        // Verify payloads at resolved addresses.
        assert_eq!(out[(h0[1] + dir1[0]) as usize][0][0], 10.0);
        assert_eq!(out[(h1[0] + dir6[1]) as usize][0][0], 20.0);
        assert_eq!(out[(h2[0] + dir1[2]) as usize][0][0], 30.0);
    }

    #[test]
    fn pack_channels_out_of_range_and_stride_change_are_safe() {
        let mut prev: [HashMap<u32, Vec<[[f32; 4]; 4]>>; PHYSICS_CHANNEL_COUNT] =
            std::array::from_fn(|_| HashMap::new());
        let mut out = Vec::new();

        let bad = [mat_tag(99.0)];
        let good = [mat_tag(4.0), mat_tag(5.0)];
        let ch = [
            PhysicsChannelSlice { stride_mats: 2, blocks: &[(9, &good), (2, &bad), (1, &good)] },
            PhysicsChannelSlice::EMPTY,
            PhysicsChannelSlice::EMPTY,
            PhysicsChannelSlice::EMPTY,
        ];
        assert!(pack_channels(4, &ch, &mut prev, &mut out));
        let h0 = u32_col(&out[0], 0);
        assert_eq!(h0[1], 2); // 1 header + 1 dir mat
        assert_eq!(h0[2], 4); // only 1 valid block * stride 2
        assert_eq!(u32_col(&out[1], 1)[0], 0);
        assert_eq!(u32_col(&out[1], 2)[0], PHYSICS_SLOT_NONE);

        // Changing stride for slot 1 on next frame reseeds prev from curr safely.
        let wider = [mat_tag(40.0), mat_tag(50.0), mat_tag(60.0)];
        let ch_wide = [
            PhysicsChannelSlice { stride_mats: 3, blocks: &[(1, &wider)] },
            PhysicsChannelSlice::EMPTY,
            PhysicsChannelSlice::EMPTY,
            PhysicsChannelSlice::EMPTY,
        ];
        assert!(pack_channels(4, &ch_wide, &mut prev, &mut out));
        let h0 = u32_col(&out[0], 0);
        assert_eq!(h0[3] >> 16, 3);
        assert_eq!(out[h0[1] as usize][0][0], 40.0);
        assert_eq!(out[h0[2] as usize][0][0], 40.0);
    }
}

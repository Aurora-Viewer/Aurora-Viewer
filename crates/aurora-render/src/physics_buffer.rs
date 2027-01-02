//! Dedicated GPU side-buffer for active-avatar physics payloads.
//!
//! Keeps `PALETTE_STRIDE` at stock 277 when physics is off or for idle
//! skeletons. Layout (all indexed in `mat4x4<f32>` units):
//! - Matrix `0`: header `vec4<u32>` (`skel_count`, `curr_base`, `prev_base`, `flags`)
//!   packed in column 0 via `f32::from_bits`.
//! - Matrices `1 .. 1 + ceil(skel_count / 4)`: per-skeleton `vec4<u32>` slot
//!   directory (`.x` body/face/groin, `.y` hair, `.z` jewelry, `.w` saved pelvic
//!   pose; `PHYSICS_SLOT_NONE` = inactive).
//! - `curr_base .. prev_base`: dense current-frame active blocks.
//! - `prev_base ..`: dense previous-frame active blocks for motion vectors.

use crate::gpu_alloc::{Backoff, grow_upload_buffer};
use crate::types::AVATAR_SOFT_TISSUE_ENTRIES;
use crate::writes::GpuWrites;
use std::collections::HashMap;

pub const PHYSICS_SLOT_NONE: u32 = u32::MAX;
const BODY_MATS: usize = AVATAR_SOFT_TISSUE_ENTRIES as usize;

pub(crate) struct PhysicsSideBuffer {
    empty: wgpu::Buffer,
    buffer: wgpu::Buffer,
    using_empty: bool,
    backoff: Backoff,
    scratch: Vec<[[f32; 4]; 4]>,
    prev_body: HashMap<u32, [[[f32; 4]; 4]; BODY_MATS]>,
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
            prev_body: HashMap::new(),
        }
    }

    pub(crate) fn buffer(&self) -> &wgpu::Buffer {
        if self.using_empty { &self.empty } else { &self.buffer }
    }

    /// Pack active-avatar body blocks into the dense side-buffer.
    /// Returns `true` if the bound buffer handle changed (caller must bump `bind_generation`).
    pub(crate) fn update_body(
        &mut self,
        device: &wgpu::Device,
        writes: &mut GpuWrites,
        skel_count: usize,
        blocks: &[(u32, [[[f32; 4]; 4]; BODY_MATS])],
    ) -> bool {
        if blocks.is_empty() || skel_count == 0 {
            self.prev_body.clear();
            let changed = !self.using_empty;
            self.using_empty = true;
            return changed;
        }

        let dir_mats = skel_count.div_ceil(4);
        let curr_base = 1 + dir_mats;
        let slice_mats = blocks.len() * BODY_MATS;
        let prev_base = curr_base + slice_mats;
        let total_mats = prev_base + slice_mats;

        self.scratch.clear();
        self.scratch.resize(total_mats, [[0.0; 4]; 4]);

        // Matrix 0: header in col 0.
        self.scratch[0][0] = [
            f32::from_bits(skel_count as u32),
            f32::from_bits(curr_base as u32),
            f32::from_bits(prev_base as u32),
            f32::from_bits(0u32),
        ];

        // Fill slot directory with PHYSICS_SLOT_NONE.
        let none = f32::from_bits(PHYSICS_SLOT_NONE);
        for m in &mut self.scratch[1..curr_base] {
            *m = [[none; 4]; 4];
        }

        // Write active body blocks (current + previous) and record directory offsets.
        let mut next_prev = HashMap::with_capacity(blocks.len());
        for (i, &(slot, ref curr)) in blocks.iter().enumerate() {
            let s = slot as usize;
            if s >= skel_count {
                continue;
            }
            let rel = (i * BODY_MATS) as u32;
            self.scratch[1 + s / 4][s % 4][0] = f32::from_bits(rel);
            let c_off = curr_base + i * BODY_MATS;
            self.scratch[c_off..c_off + BODY_MATS].copy_from_slice(curr);
            let prev = self.prev_body.get(&slot).unwrap_or(curr);
            let p_off = prev_base + i * BODY_MATS;
            self.scratch[p_off..p_off + BODY_MATS].copy_from_slice(prev);
            next_prev.insert(slot, *curr);
        }
        self.prev_body = next_prev;

        let bytes = (total_mats * 64) as u64;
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
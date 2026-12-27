//! The planar water reflection's gate. The reflection redraws the scene
//! into a target of its own, a quarter of the frame's GPU time in a busy
//! region (2.1 of 8.3 ms in a grid reading of 2026-12-22, 117 fps, and 155
//! with the gate), whether or not a pixel of water shows: the water's draw
//! list is culled to the view, not by what hides it.
//!
//! After the depth prepass, the main view's water draws are tested against
//! its depth (`fs_water_seen`, env.wgsl, the depth test before the shader):
//! the first fragment that passes opens the gate. The reflection's draws read
//! their count from the gate (`multi_draw_indexed_indirect_count`), so a
//! frame with no water in view draws the reflection's sky alone, on the GPU
//! and in the same frame. Only the water's own shader reads the reflection
//! (`water_pixel`, where water shows), so the image is the same.
//!
//! Each draw's count, once open, is its own: a list's length (written by
//! the CPU) or the GPU bin's count (copied from the culling), never more
//! than the draw's maximum, as with every other draw of the viewer. (Vulkan
//! clamps a larger count to the maximum; the gate does not rely on the
//! driver for it.)
//!
//! An Aurora addition: the Second Life viewer has no planar water reflection
//! (its water reflects the probes and the screen).
//!
//! Where the frame is not gated, the reflection is drawn as before: without
//! the GPU culling (its count buffers), without the early depth test (a
//! hidden fragment would open the gate), with multisampling (the test
//! samples the pixel centres), and with the camera at the water's surface
//! where the device cannot leave the water's depth unclipped (the water's
//! depth then comes from its fragments).
//!
//! `AURORA_REFL_GATE=0` draws the reflection in every frame as before, `alt`
//! one second in three (`xmode=old` on its perf summary lines).

use std::sync::atomic::{AtomicBool, Ordering};

// Byte offsets of the counts the reflection's draws read: 0 while shut,
// their own once open.
/// The reflection's terrain list.
pub(crate) const TERRAIN: u64 = 0;
/// Its PBR terrain list.
pub(crate) const TERRAIN_PBR: u64 = 4;
/// Its objects list.
pub(crate) const OBJECTS: u64 = 8;
/// Its GPU bin.
pub(crate) const BIN: u64 = 12;
/// The same four counts, kept for the fragment that opens the gate.
const KEPT: u64 = 16;
/// Whether the gate is open (cleared with the counts).
const OPEN: u64 = 32;
const SIZE: u64 = 48;
/// The binding of the gate in its group (group 3 of `fs_water_seen`).
const BINDING: u32 = 40;

/// `AURORA_REFL_GATE`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Mode {
    On,
    /// `0`: the reflection drawn in every frame, as before.
    Off,
    /// `alt`: as before one second in three.
    Alternate,
}

impl Mode {
    fn parse(v: Option<&str>) -> Mode {
        match v.map(str::trim) {
            Some("0") => Mode::Off,
            Some("alt") => Mode::Alternate,
            _ => Mode::On,
        }
    }
}

fn mode() -> Mode {
    static MODE: std::sync::OnceLock<Mode> = std::sync::OnceLock::new();
    *MODE.get_or_init(|| Mode::parse(std::env::var("AURORA_REFL_GATE").ok().as_deref()))
}

/// The old way this second, with `alt`.
static OLD_NOW: AtomicBool = AtomicBool::new(false);

/// `AURORA_REFL_GATE=alt`: the way of second `n` (true: the reflection drawn
/// in every frame, one second in three). None without `alt`.
pub fn alternate(n: u64) -> Option<bool> {
    (mode() == Mode::Alternate).then(|| {
        let old = n.is_multiple_of(3);
        OLD_NOW.store(old, Ordering::Relaxed);
        old
    })
}

fn on_now(mode: Mode, old_now: bool) -> bool {
    match mode {
        Mode::On => true,
        Mode::Off => false,
        Mode::Alternate => !old_now,
    }
}

/// What a frame's gate depends on.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Frame {
    /// The water reflection is drawn this frame (`do_water_refl`).
    pub reflection: bool,
    /// The device runs the test (`Pipelines::water_seen`) and the GPU
    /// culling (the count buffers).
    pub supported: bool,
    /// The scene is multisampled.
    pub multisampled: bool,
    /// The water pass takes the water's depth from its fragments: the
    /// camera at the surface where the device cannot leave the depth
    /// unclipped (`Pipelines::water_unclipped`).
    pub fragment_depth: bool,
}

/// Whether this frame tests its water and gates its reflection.
pub(crate) fn gated(frame: Frame) -> bool {
    gated_in(frame, mode(), OLD_NOW.load(Ordering::Relaxed))
}

fn gated_in(frame: Frame, mode: Mode, old_now: bool) -> bool {
    on_now(mode, old_now) && frame.reflection && frame.supported && !frame.multisampled && !frame.fragment_depth
}

pub(crate) struct WaterGate {
    layout: wgpu::BindGroupLayout,
    buffer: wgpu::Buffer,
    group: wgpu::BindGroup,
}

impl WaterGate {
    pub fn new(device: &wgpu::Device) -> WaterGate {
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("water reflection gate"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: BINDING,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Storage { read_only: false },
                    has_dynamic_offset: false,
                    min_binding_size: wgpu::BufferSize::new(SIZE),
                },
                count: None,
            }],
        });
        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("water reflection gate"),
            size: SIZE,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::INDIRECT | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("water reflection gate"),
            layout: &layout,
            entries: &[wgpu::BindGroupEntry {
                binding: BINDING,
                resource: buffer.as_entire_binding(),
            }],
        });
        WaterGate { layout, buffer, group }
    }

    pub fn layout(&self) -> &wgpu::BindGroupLayout {
        &self.layout
    }

    pub fn buffer(&self) -> &wgpu::Buffer {
        &self.buffer
    }

    pub fn group(&self) -> &wgpu::BindGroup {
        &self.group
    }

    /// Shut, with the counts the fragment that opens it hands on: the
    /// lengths of the reflection's terrain, PBR terrain and objects lists,
    /// and its bin's count (`counts` at `offset`). Before the test's pass.
    pub fn shut(&self, queue: &wgpu::Queue, encoder: &mut wgpu::CommandEncoder, lists: [u32; 3], counts: &wgpu::Buffer, offset: u64) {
        // (the lists' lengths reach the buffer before this frame's commands;
        // the clears leave them)
        queue.write_buffer(&self.buffer, KEPT, bytemuck::cast_slice(&lists));
        encoder.clear_buffer(&self.buffer, TERRAIN, Some(KEPT));
        encoder.clear_buffer(&self.buffer, OPEN, Some(SIZE - OPEN));
        encoder.copy_buffer_to_buffer(counts, offset, &self.buffer, KEPT + BIN, 4);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: Frame = Frame {
        reflection: true,
        supported: true,
        multisampled: false,
        fragment_depth: false,
    };

    #[test]
    fn the_switch_reads_off_and_alt_and_is_on_otherwise() {
        assert_eq!(Mode::parse(None), Mode::On);
        assert_eq!(Mode::parse(Some("1")), Mode::On);
        assert_eq!(Mode::parse(Some(" 0 ")), Mode::Off);
        assert_eq!(Mode::parse(Some("alt")), Mode::Alternate);
        assert_eq!(Mode::parse(Some("other")), Mode::On);
    }

    #[test]
    fn a_frame_is_gated_only_where_the_test_matches_the_water_drawn() {
        assert!(gated_in(ALL, Mode::On, false));
        assert!(
            !gated_in(Frame { reflection: false, ..ALL }, Mode::On, false),
            "no reflection to gate"
        );
        assert!(!gated_in(Frame { supported: false, ..ALL }, Mode::On, false), "no count buffers");
        assert!(
            !gated_in(Frame { multisampled: true, ..ALL }, Mode::On, false),
            "samples off the centre"
        );
        assert!(
            !gated_in(
                Frame {
                    fragment_depth: true,
                    ..ALL
                },
                Mode::On,
                false
            ),
            "depth from the fragments"
        );
        assert!(!gated_in(ALL, Mode::Off, false));
        assert!(gated_in(ALL, Mode::Alternate, false));
        assert!(!gated_in(ALL, Mode::Alternate, true), "the old way's second");
    }

    #[test]
    fn the_gate_buffer_holds_the_counts_then_the_kept_ones_then_the_flag() {
        // the shader's array<u32, 12>: [0..4) the counts read,
        // [4..8) the same kept, [8] open (fs_water_seen)
        assert_eq!([TERRAIN, TERRAIN_PBR, OBJECTS, BIN], [0, 4, 8, 12]);
        assert_eq!((KEPT, OPEN, SIZE), (16, 32, 48));
        let shader = crate::env_wgsl().replace("\r\n", "\n");
        assert!(shader.contains(&format!(
            "@group(3) @binding({BINDING}) var<storage, read_write> water_gate: array<u32, 12>;"
        )));
        assert!(shader.contains("if (water_gate[8] == 0u) {"));
        assert!(shader.contains("water_gate[i] = water_gate[4u + i];"));
    }
}

//! The planar water reflection's gate. The reflection redraws the scene
//! into a target of its own, a quarter of the frame's GPU time in a busy
//! region (2.4 of 9.4 ms in a grid reading of 2026-12-16), whether or not a
//! pixel of water shows: the water's draw list is culled to the view, not
//! by what hides it.
//!
//! After the depth prepass, the main view's water draws are tested against
//! its depth (`fs_water_seen`, env.wgsl, the depth test before the shader):
//! the first fragment that passes opens the gate. The reflection's draws read
//! their count from the gate (`multi_draw_indexed_indirect_count`), so a
//! frame with no water in view draws the reflection's sky alone, on the GPU
//! and in the same frame. Only the water's own shader reads the reflection
//! (`water_pixel`, where water shows), so the image is the same.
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

/// Byte offset of the count the reflection's indirect lists read: 0 (shut)
/// or `u32::MAX` (open: each list's own length caps it).
pub(crate) const LISTS: u64 = 0;
/// Byte offset of the count the reflection's GPU bin reads: 0 (shut) or the
/// bin's count.
pub(crate) const BIN: u64 = 4;
/// Where the bin's count is kept for an opening fragment to copy.
const KEPT: u64 = 8;
const SIZE: u64 = 16;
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

    /// Shut, with the reflection bin's count (`counts` at `offset`) kept for
    /// the fragment that opens it. Before the test's pass.
    pub fn shut(&self, encoder: &mut wgpu::CommandEncoder, counts: &wgpu::Buffer, offset: u64) {
        encoder.clear_buffer(&self.buffer, 0, None);
        encoder.copy_buffer_to_buffer(counts, offset, &self.buffer, KEPT, 4);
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
        assert!(!gated_in(Frame { reflection: false, ..ALL }, Mode::On, false), "no reflection to gate");
        assert!(!gated_in(Frame { supported: false, ..ALL }, Mode::On, false), "no count buffers");
        assert!(!gated_in(Frame { multisampled: true, ..ALL }, Mode::On, false), "samples off the centre");
        assert!(!gated_in(Frame { fragment_depth: true, ..ALL }, Mode::On, false), "depth from the fragments");
        assert!(!gated_in(ALL, Mode::Off, false));
        assert!(gated_in(ALL, Mode::Alternate, false));
        assert!(!gated_in(ALL, Mode::Alternate, true), "the old way's second");
    }

    #[test]
    fn the_gate_buffer_holds_both_counts_and_the_kept_one() {
        // the shader's array<atomic<u32>, 4>: [0] lists, [1] bin, [2] kept
        assert_eq!((LISTS, BIN, KEPT), (0, 4, 8));
        assert_eq!(SIZE, 16);
        let shader = crate::env_wgsl();
        assert!(shader.contains(&format!("@group(3) @binding({BINDING}) var<storage, read_write> water_gate: array<atomic<u32>, 4>;")));
    }
}

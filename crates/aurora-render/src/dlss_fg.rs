//! DLSS frame generation's images (prototype, Linux's sl-ngx; dlss.rs
//! `Dlss::generate`): the setting `RenderSettings::dlss_fg`, which
//! `AURORA_DLSS_FG=1` or `0` overrides for a run.
//!
//! Each frame DLSS draws, the window's image is copied twice: before the
//! interface (`hudless`) and as shown (`back`). NGX makes from the first,
//! with the frame's depth and motion, the frame halfway between the last
//! frame and this one, without the interface (`out`); the shown frame is
//! `out` with the real frame's pixels wherever the two copies differ,
//! which is where the interface drew (shaders/dlss_fg_mix.wgsl), drawn
//! straight into the image presented.
//! NGX can take the interface from that difference itself, but smeared the
//! dock and chat bar at some window sizes (1226x2055, not 1226x2050 or
//! 1836x995). One format for the images NGX reads and writes, as storage: the
//! window's (BGRA) is not storage without a device feature that changes
//! every shader (spirv_fix.rs), so they are RGBA, drawn by a blit.
//!
//! The frame is drawn aside (`real`, the window's format) and presented
//! at its end: the generated frame first, in the window image acquired at
//! the frame's start, then the real one, in a second (renderer.rs). Under
//! Fifo, which the renderer sets while frame generation runs, the two
//! presents pace the real frames at half the refresh rate at most; the
//! viewer's frame cap counts the frames shown, so it draws half of it
//! (aurora-viewer app.rs `drawn_cap`).
//!
//! With sl-ngx's presenter (dlss.rs `Presenter`, Linux), the window's
//! surface is the presenter's instead: the frames are drawn into a ring of
//! [`RING`] slots, each a real frame and the generated ones as shown (the
//! window's format), handed over at the frame's end and kept until the
//! presenter has read them. It presents them evenly over the time of a drawn
//! frame, on a queue of its own, with Reflex on its swapchain. While the compositor
//! gives it no window image (the window not on screen, at times), it keeps
//! each frame for up to a second: the viewer then skips its own frames and
//! goes on ([`Backlog`]).
//!
//! It takes up to five generated frames for a drawn one (multi frame
//! generation; how many: fg_count.rs). They are made one after the other,
//! each a part of the way from the last frame to this one, into the one
//! image NGX writes (`out`), which is laid under the interface into its own
//! image of the slot before the next is made. The prototype's way shows one.
//!
//! Windows' frame generation (Streamline's DLSS-G, at the present) uses
//! only [`Interface`]: the image before the interface and the interface
//! alone, tagged for it (dlss.rs `fg_present`).
//!
//! `AURORA_DLSS_FG_DUMP=<folder>` writes the three images of three frames
//! in a row as PPM, from the `AURORA_DLSS_FG_DUMP_AT`-th generation (300
//! by default): the test of what generation makes, before it is shown.

use crate::pipeline_cache::CachedPipelines;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// Frame generation ran on the last frame drawn for the window.
static RUNNING: AtomicBool = AtomicBool::new(false);

pub(crate) fn set_running(on: bool) {
    RUNNING.store(on, Ordering::Relaxed);
}

/// Whether the window frame counts frame generation running: on it
/// (`on`), and neither held for video memory or waiting for a reading of
/// it (`no_feature`: none made) nor owed a release (its evaluate
/// skipped, the frame as drawn).
pub(crate) fn runs_on_frame(on: bool, no_feature: bool, resize_owed: bool) -> bool {
    on && !no_feature && !resize_owed
}

/// DLSS frame generation runs in the window, under Fifo (the crash
/// report names it).
pub fn running() -> bool {
    RUNNING.load(Ordering::Relaxed)
}

/// What shows frame generation's frames, for Preferences ([`status`]).
#[derive(Clone, Debug, Default, PartialEq)]
pub enum FgShown {
    /// not running on the last frames drawn for the window
    #[default]
    Off,
    /// Linux: sl-ngx's presenter, on a swapchain of its own
    Presenter,
    /// Linux: the viewer's own two presents a frame (the prototype), and
    /// why sl-ngx's presenter does not show them
    TwoPresents(Option<FgRefusal>),
    /// Windows: Streamline, at the present; with the status it gave when
    /// it turned frame generation off at this window size
    Streamline(Option<String>),
    /// Windows: frame generation asked off by the viewer, for this reason
    StreamlineHeld(FgHeld),
    /// frame generation's feature not made for want of video memory, the
    /// frames as drawn shown alone until there is room
    HeldForMemory,
    /// turned off by the viewer after failures in a row ([`GaveUp`]), the
    /// frames as drawn shown alone; whether it will be tried again by itself
    GaveUp { retries: bool },
}

/// Why the viewer asks Streamline's frame generation off (Windows) while
/// the setting is on.
#[derive(Clone, Debug, PartialEq)]
pub enum FgHeld {
    /// the window is smaller than this many pixels on a side, the least
    /// Streamline takes (DLSS-G guide §17)
    Small(u32),
    /// the video memory refused frame generation's copies of the depth
    /// and the motion
    Memory,
    /// the depth or the motion DLSS reads cannot be copied
    NoCopy,
}

/// Why sl-ngx's presenter does not show frame generation's frames
/// (Linux): the viewer presents them the prototype's way instead.
#[derive(Clone, Debug, PartialEq)]
pub enum FgRefusal {
    /// the sl-ngx loaded predates the presenter (updated, it runs from
    /// the next start)
    OldSlNgx,
    /// the device was opened without the presenter's queue (no second
    /// queue in the graphics family)
    NoQueue,
    /// the second camera holds the window's surface (tried again once
    /// it lets go)
    SecondCamera,
    /// no frame handed over was released for [`STALLED_AFTER`], or not in
    /// time for the images to be made again at another size
    Stalled,
    /// `AURORA_PRESENT_MODE` forces another presentation mode than the
    /// presenter's Fifo: the viewer presents, in that mode
    PresentMode,
    /// anything else, as the log says it (a Vulkan result, a call)
    Failed(String),
}

/// Frame generation as it runs in the window, over the last second.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FgStatus {
    pub shown: FgShown,
    /// Reflex in low-latency mode on the swapchain that shows the frames
    pub reflex: bool,
    /// Reflex stopped as one of its calls failed (the log says which);
    /// with `reflex` false and this false, the driver lacks it
    pub reflex_failed: bool,
    /// frames shown per frame drawn (2: one generated for each); 0 not
    /// known yet
    pub per_drawn: f32,
    /// frames drawn and frames shown per second; `shown_fps` 0 not known
    /// yet. Both count what was presented (the viewer asks sl-ngx's
    /// presenter for no present timing, which would count what the screen
    /// showed): on Linux the presenter's or the prototype's presents, on
    /// Windows what Streamline says it presented at each present.
    pub drawn_fps: f32,
    pub shown_fps: f32,
}

static STATUS: std::sync::Mutex<Option<FgStatus>> = std::sync::Mutex::new(None);

/// Frame generation as it runs in the window (Preferences says it under
/// the switch); [`FgShown::Off`] while it does not.
pub fn status() -> FgStatus {
    STATUS.lock().ok().and_then(|s| s.clone()).unwrap_or_default()
}

pub(crate) fn set_status(status: Option<FgStatus>) {
    if let Ok(mut s) = STATUS.lock() {
        *s = status;
    }
}

/// Linux: Reflex without frame generation, which runs on sl-ngx's
/// presenter (renderer.rs `reflex_alone`), for Preferences
/// ([`reflex_alone`]).
#[derive(Clone, Debug, PartialEq)]
pub enum ReflexAlone {
    /// the presenter runs, and Reflex on its swapchain
    Running,
    /// the presenter runs, but Reflex is off: one of its calls failed (the
    /// log says which)
    Failed,
    /// the presenter cannot run, so Reflex is off; why
    Refused(FgRefusal),
}

static REFLEX_ALONE: std::sync::Mutex<Option<ReflexAlone>> = std::sync::Mutex::new(None);

/// Reflex without frame generation as it runs in the window (Linux);
/// None while it is not wanted there.
pub fn reflex_alone() -> Option<ReflexAlone> {
    REFLEX_ALONE.lock().ok().and_then(|s| s.clone())
}

pub(crate) fn set_reflex_alone(status: Option<ReflexAlone>) {
    if let Ok(mut s) = REFLEX_ALONE.lock() {
        *s = status;
    }
}

/// Frame generation's frames counted over about a second, for [`status`].
pub(crate) struct Meter {
    since: std::time::Instant,
    /// frames drawn since `since`, frames generated among them
    drawn: u64,
    /// the shown and the real frames' running totals at `since`, where
    /// they are counted
    totals: Option<(u64, u64)>,
}

/// What a [`Meter`] measured over its second.
pub(crate) struct Measured {
    pub drawn_fps: f32,
    /// frames shown and real frames shown per second, from the totals
    /// given at both ends of the second
    pub shown_fps: f32,
    pub per_drawn: f32,
}

impl Meter {
    pub(crate) fn new(now: std::time::Instant, totals: Option<(u64, u64)>) -> Self {
        Self {
            since: now,
            drawn: 0,
            totals,
        }
    }

    /// One frame drawn with frame generation on. Once a second has
    /// passed, true: the caller reads its totals and calls [`Meter::take`].
    pub(crate) fn frame(&mut self, now: std::time::Instant) -> bool {
        self.drawn += 1;
        now.duration_since(self.since) >= std::time::Duration::from_secs(1)
    }

    /// The second's numbers, from the shown and real frames' running
    /// totals now (None where they are not counted: shown 0, per drawn
    /// 0), and the next second started.
    pub(crate) fn take(&mut self, now: std::time::Instant, totals: Option<(u64, u64)>) -> Measured {
        let secs = now.duration_since(self.since).as_secs_f32().max(1e-3);
        let (shown, real) = match (self.totals, totals) {
            (Some((s0, r0)), Some((s1, r1))) => (s1.saturating_sub(s0), r1.saturating_sub(r0)),
            _ => (0, 0),
        };
        let measured = Measured {
            drawn_fps: self.drawn as f32 / secs,
            shown_fps: shown as f32 / secs,
            per_drawn: if real == 0 { 0.0 } else { shown as f32 / real as f32 },
        };
        *self = Self::new(now, totals);
        measured
    }
}

pub(crate) const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;

const GENERATED_LABEL: &str = "DLSS FG generated frame for the presenter";

/// An image of the window's `size` and `format` to draw a frame into, which
/// sl-ngx's presenter copies from.
fn window_image(device: &wgpu::Device, label: &str, size: (u32, u32), format: wgpu::TextureFormat) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d {
            width: size.0,
            height: size.1,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    })
}

/// The bytes of `images` of [`window_image`].
fn generated_bytes(size: (u32, u32), images: usize) -> i64 {
    i64::from(size.0) * i64::from(size.1) * 4 * images as i64
}

/// The images still to make for `count` in every slot of the ring, which
/// have `have`: the slots grow in frames in a row, and the first asks for
/// all, so that none is made where the last would find no room.
fn still_missing(have: impl IntoIterator<Item = usize>, count: usize) -> usize {
    have.into_iter().map(|have| count.saturating_sub(have)).sum()
}

/// frames dumped in a row
const DUMP_FRAMES: u64 = 3;

/// the slots handed to sl-ngx's presenter in turn (its header asks at
/// least three: one drawn, one waiting, one being read)
pub(crate) const RING: usize = 3;

/// One frame's images: the frame as drawn (`real`), and with the
/// presenter the generated frames as shown (`shown`, the window's format, in
/// the order they are shown), all read by it until `released`.
struct Slot {
    real: wgpu::Texture,
    real_view: wgpu::TextureView,
    shown: Vec<wgpu::Texture>,
    /// the presenter's `released` value these images wait for, 0 if none
    released: u64,
}

pub(crate) struct FrameGen {
    size: (u32, u32),
    format: wgpu::TextureFormat,
    /// the frames as drawn, presented after the generated ones: one, or
    /// with the presenter a ring of [`RING`] (`slot` this frame's)
    slots: Vec<Slot>,
    slot: usize,
    /// more generated frames a slot refused by the video memory: tried
    /// again later, and every slot kept to as many as that one had meanwhile
    shown_backoff: crate::gpu_alloc::Backoff,
    shown_most: usize,
    pub back: wgpu::TextureView,
    pub hudless: wgpu::TextureView,
    pub out: wgpu::TextureView,
    /// the generated frame as shown (`out` under the real frame's
    /// interface) drawn into an image of the window's format
    mix_pipeline: wgpu::RenderPipeline,
    mix_group: wgpu::BindGroup,
    mix_layout: wgpu::BindGroupLayout,
    /// The world labels moved onto the generated frame (fg_labels.rs): its
    /// images, made at the first frame with labels
    labelled: Option<Labelled>,
    /// a refusal of the video memory is tried again later, the frames
    /// shown as before meanwhile
    labelled_backoff: crate::gpu_alloc::Backoff,
    /// this frame's window image after its labels is in `labelled`
    labelled_now: bool,
    /// `AURORA_DLSS_FG_DUMP`: the frame as shown drawn aside in [`FORMAT`]
    /// instead, for the dump, then copied into the window's image
    dump_mix: Option<(wgpu::TextureView, wgpu::RenderPipeline)>,
    /// The frame as shown for the dump, where `back` is not it
    /// ([`Self::copy_shown`]), and an image of the window's format the
    /// generated one is drawn in; whether the first holds this frame's.
    dump_shown: Option<(wgpu::TextureView, wgpu::TextureView)>,
    dump_apart: std::cell::Cell<bool>,
    blit: wgpu::util::TextureBlitter,
    /// into a window image (its format)
    present_blit: wgpu::util::TextureBlitter,
    /// the index of the last frame generation ran on
    last: Option<u64>,
    /// generations run, and those that made a frame
    pub runs: u64,
    pub generated: u64,
    /// generations that failed in a row ([`FrameGen::failed`])
    failures: Failures,
    /// presents of generated and of real frames
    pub presented_generated: u64,
    pub presented_real: u64,
    /// frames the presenter did not take (paused, or still busy)
    pub not_taken: u64,
    dump: Option<Dump>,
}

/// [`FrameGen`]'s images for the world labels moved onto the generated
/// frame (fg_labels.rs): the window's image right after its labels
/// (`labelled`, [`FORMAT`], blitted as `hudless` and `back` are, so that
/// the three compare as they are), and NGX's frame with its labels moved
/// (`moved`, the window's format, the labels drawn on it as on the window);
/// the mix reads them in the place of `hudless` and `out`.
struct Labelled {
    labelled: wgpu::TextureView,
    moved: wgpu::TextureView,
    group: wgpu::BindGroup,
}

struct Dump {
    folder: PathBuf,
    at: u64,
    /// this frame's readbacks: (name, buffer, padded row)
    pending: Vec<(String, wgpu::Buffer, u32)>,
}

impl FrameGen {
    /// The images at `size`, the window's `format`; `ring`: for sl-ngx's
    /// presenter ([`RING`] slots, each with its generated frame as shown).
    pub fn new(device: &wgpu::Device, queue: &wgpu::Queue, size: (u32, u32), format: wgpu::TextureFormat, ring: bool) -> Self {
        let make = |label, usage| {
            device
                .create_texture(&wgpu::TextureDescriptor {
                    label: Some(label),
                    size: wgpu::Extent3d {
                        width: size.0,
                        height: size.1,
                        depth_or_array_layers: 1,
                    },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: FORMAT,
                    usage: usage | wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_SRC,
                    view_formats: &[],
                })
                .create_view(&wgpu::TextureViewDescriptor::default())
        };
        let dump = std::env::var_os("AURORA_DLSS_FG_DUMP").map(|folder| Dump {
            folder: PathBuf::from(folder),
            at: std::env::var("AURORA_DLSS_FG_DUMP_AT")
                .ok()
                .and_then(|v| v.parse().ok())
                .unwrap_or(300),
            pending: Vec::new(),
        });
        // NGX writes the output behind wgpu's back: wgpu would zero it at its
        // first read as never written (a black first frame), so it is
        // written once here
        let out = make(
            "DLSS FG output",
            wgpu::TextureUsages::STORAGE_BINDING | wgpu::TextureUsages::COPY_DST,
        );
        queue.write_texture(
            out.texture().as_image_copy(),
            &vec![0; size.0 as usize * size.1 as usize * 4],
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(size.0 * 4),
                rows_per_image: Some(size.1),
            },
            out.texture().size(),
        );
        let slots = (0..if ring { RING } else { 1 })
            .map(|_| {
                let real = window_image(device, "DLSS FG real frame", size, format);
                Slot {
                    real_view: real.create_view(&wgpu::TextureViewDescriptor::default()),
                    real,
                    // (the first of them: `fit_shown` makes the others)
                    shown: ring
                        .then(|| window_image(device, GENERATED_LABEL, size, format))
                        .into_iter()
                        .collect(),
                    released: 0,
                }
            })
            .collect();
        let back = make("DLSS FG shown", wgpu::TextureUsages::RENDER_ATTACHMENT);
        let hudless = make("DLSS FG hudless", wgpu::TextureUsages::RENDER_ATTACHMENT);
        let formats = [format, FORMAT];
        let (mut pipelines, mix_group, mix_layout) = mix(device, [&back, &hudless, &out], &formats[..1 + usize::from(dump.is_some())]);
        let dump_mix = (pipelines.len() > 1).then(|| {
            let pipeline = pipelines.remove(1);
            (make("DLSS FG generated as shown", wgpu::TextureUsages::RENDER_ATTACHMENT), pipeline)
        });
        let dump_shown = dump.is_some().then(|| {
            let aside = window_image(device, "DLSS FG generated for the dump", size, format);
            (
                make("DLSS FG shown for the dump", wgpu::TextureUsages::RENDER_ATTACHMENT),
                aside.create_view(&wgpu::TextureViewDescriptor::default()),
            )
        });
        let mix_pipeline = pipelines.remove(0);
        log::info!(
            "DLSS frame generation: images made at {}x{}{}",
            size.0,
            size.1,
            if ring { ", a ring of 3 for sl-ngx's presenter" } else { "" }
        );
        Self {
            size,
            format,
            slots,
            slot: 0,
            shown_backoff: Default::default(),
            shown_most: usize::MAX,
            present_blit: wgpu::util::TextureBlitter::new(device, format),
            back,
            hudless,
            out,
            mix_pipeline,
            mix_group,
            mix_layout,
            labelled: None,
            labelled_backoff: Default::default(),
            labelled_now: false,
            dump_mix,
            dump_shown,
            dump_apart: std::cell::Cell::new(false),
            blit: wgpu::util::TextureBlitter::new(device, FORMAT),
            last: None,
            runs: 0,
            failures: Failures::default(),
            generated: 0,
            presented_generated: 0,
            presented_real: 0,
            not_taken: 0,
            dump,
        }
    }

    pub fn fits(&self, size: (u32, u32), format: wgpu::TextureFormat, ring: bool) -> bool {
        self.size == size && self.format == format && (self.slots.len() > 1) == ring
    }

    /// This frame's real frame, drawn into.
    pub fn real(&self) -> &wgpu::Texture {
        &self.slots[self.slot].real
    }

    /// This frame's generated frames as shown, for the presenter, in the
    /// order they are shown.
    pub fn shown(&self) -> &[wgpu::Texture] {
        &self.slots[self.slot].shown
    }

    /// This frame's slot, the presenter through with it
    /// ([`FrameGen::advance`]), with `count` generated frames: the others
    /// let go, those missing made where the video memory has `room` for
    /// them. How many there are: fewer while it has not, or while its
    /// reading is waited for; never none.
    #[cfg_attr(
        not(all(feature = "dlss", target_os = "linux")),
        allow(dead_code, reason = "sl-ngx's presenter only")
    )]
    pub fn fit_shown(&mut self, device: &wgpu::Device, count: usize, room: impl FnOnce() -> crate::dlss::FgRoom) -> usize {
        let now = Instant::now();
        let count = if self.shown_backoff.ready(now) {
            count
        } else {
            count.min(self.shown_most)
        }
        .max(1);
        let have = self.slots[self.slot].shown.len();
        if count <= have {
            self.slots[self.slot].shown.truncate(count);
            // (the whole ring has them: the next refusal waits from the start)
            if self.slots.iter().all(|slot| slot.shown.len() == count) {
                self.shown_backoff.settle();
            }
            return count;
        }
        let missing = count - have;
        let short = match room() {
            // (nothing refused: asked again on the next frame)
            crate::dlss::FgRoom::Waiting => return have,
            crate::dlss::FgRoom::Unknown => false,
            crate::dlss::FgRoom::Free(free) => {
                let ring = still_missing(self.slots.iter().map(|slot| slot.shown.len()), count);
                free < generated_bytes(self.size, ring)
            }
        };
        let refused = short || {
            let (made, refused) = crate::gpu_alloc::scoped(device, || {
                (0..missing)
                    .map(|_| window_image(device, GENERATED_LABEL, self.size, self.format))
                    .collect::<Vec<_>>()
            });
            if !refused {
                self.slots[self.slot].shown.extend(made);
            }
            refused
        };
        if refused {
            log::warn!(
                "DLSS frame generation: no video memory for {count} generated frames at {}x{}: {have} for now",
                self.size.0,
                self.size.1
            );
            self.shown_backoff.failed_try(now);
            self.shown_most = have;
            return have;
        }
        self.shown_backoff.made();
        count
    }

    /// The size of the images.
    #[cfg_attr(
        not(all(feature = "dlss", target_os = "linux")),
        allow(dead_code, reason = "sl-ngx's presenter only")
    )]
    pub fn size(&self) -> (u32, u32) {
        self.size
    }

    /// The presenter's `released` value to wait for before
    /// [`FrameGen::advance`], 0 if none.
    #[cfg_attr(
        not(all(feature = "dlss", target_os = "linux")),
        allow(dead_code, reason = "sl-ngx's presenter only")
    )]
    pub fn waits_for(&self) -> u64 {
        self.slots[self.next()].released
    }

    /// The next slot becomes this frame's, its images free to be written
    /// (`waits_for` reached).
    #[cfg_attr(
        not(all(feature = "dlss", target_os = "linux")),
        allow(dead_code, reason = "sl-ngx's presenter only")
    )]
    pub fn advance(&mut self) {
        self.slot = self.next();
        self.slots[self.slot].released = 0;
    }

    #[cfg_attr(
        not(all(feature = "dlss", target_os = "linux")),
        allow(dead_code, reason = "sl-ngx's presenter only")
    )]
    fn next(&self) -> usize {
        next_slot(self.slot, self.slots[self.slot].released, self.slots.len())
    }

    /// This frame's images were taken by the presenter, until `released`
    /// reaches `value`.
    #[cfg_attr(
        not(all(feature = "dlss", target_os = "linux")),
        allow(dead_code, reason = "sl-ngx's presenter only")
    )]
    pub fn handed(&mut self, value: u64) {
        self.slots[self.slot].released = value;
    }

    /// The images handed to the presenter left in the layout it reads
    /// them in (transfer source; it leaves them so): the real frame, and
    /// the first `generated` of the generated ones as shown. Last in the
    /// frame.
    pub fn for_presenter(&self, encoder: &mut wgpu::CommandEncoder, generated: usize) {
        let slot = &self.slots[self.slot];
        encoder.transition_resources(
            std::iter::empty(),
            std::iter::once(&slot.real)
                .chain(slot.shown.iter().take(generated))
                .map(|texture| wgpu::TextureTransition {
                    texture,
                    selector: None,
                    state: wgpu::TextureUses::COPY_SRC,
                }),
        );
    }

    /// The generated frame (`generated`), under the real frame's
    /// interface, or the real one into a window image. After generation's
    /// commands; `moved`: after the labels were drawn on it
    /// ([`Self::moved_target`]), they are the generated frame's and the
    /// rest of the interface the real frame's.
    pub fn present_into(
        &self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        window: &wgpu::Texture,
        generated: bool,
        moved: bool,
    ) {
        let target = window.create_view(&wgpu::TextureViewDescriptor::default());
        if !generated {
            self.present_blit.copy(device, encoder, &self.slots[self.slot].real_view, &target);
            return;
        }
        // (drawn into the window's image itself, its format's pipeline;
        // aside for the dump, then copied)
        let (view, pipeline) = match &self.dump_mix {
            Some((mixed, pipeline)) => (mixed, pipeline),
            None => (&target, &self.mix_pipeline),
        };
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("DLSS FG interface"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_pipeline(pipeline);
        let group = match &self.labelled {
            Some(labelled) if moved && self.labelled_now => &labelled.group,
            _ => &self.mix_group,
        };
        pass.set_bind_group(0, group, &[]);
        pass.draw(0..3, 0..1);
        drop(pass);
        if let Some((mixed, _)) = &self.dump_mix {
            self.present_blit.copy(device, encoder, mixed, &target);
        }
    }

    /// The window's image before the interface.
    pub fn copy_hudless(&mut self, device: &wgpu::Device, encoder: &mut wgpu::CommandEncoder, scene: &wgpu::TextureView) {
        self.labelled_now = false;
        self.blit.copy(device, encoder, scene, &self.hudless);
    }

    /// The window's image right after its world labels, before the HUD
    /// attachments and the windows, after [`Self::copy_hudless`] in the same
    /// frame: its labels are moved onto the generated frame
    /// ([`Self::moved_target`]). Nothing while the video memory refuses its
    /// images (`lost`: the device is lost, not the memory full).
    pub fn copy_labelled(&mut self, device: &wgpu::Device, encoder: &mut wgpu::CommandEncoder, window: &wgpu::TextureView, lost: bool) {
        // (an sRGB window, which the renderer takes only when the surface
        // offers no other 8-bit format, would have the labels drawn in
        // another encoding than NGX's frame they are drawn on: as before)
        if self.format.is_srgb() {
            return;
        }
        if self.labelled.is_none() {
            let now = std::time::Instant::now();
            if !self.labelled_backoff.ready(now) {
                return;
            }
            let (made, refused) = crate::gpu_alloc::scoped(device, || self.make_labelled(device));
            if refused {
                if !lost {
                    log::warn!(
                        "DLSS frame generation: the video memory refused the copies that move the name tags: they show as before for now"
                    );
                    self.labelled_backoff.failed_try(now);
                }
                return;
            }
            self.labelled_backoff.succeeded();
            self.labelled = Some(made);
        }
        if let Some(labelled) = &self.labelled {
            self.blit.copy(device, encoder, window, &labelled.labelled);
            self.labelled_now = true;
        }
    }

    fn make_labelled(&self, device: &wgpu::Device) -> Labelled {
        let image = |label, format| {
            device
                .create_texture(&wgpu::TextureDescriptor {
                    label: Some(label),
                    size: wgpu::Extent3d {
                        width: self.size.0,
                        height: self.size.1,
                        depth_or_array_layers: 1,
                    },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format,
                    usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
                    view_formats: &[],
                })
                .create_view(&wgpu::TextureViewDescriptor::default())
        };
        let labelled = image("DLSS FG labelled", FORMAT);
        let moved = image("DLSS FG labels moved", self.format);
        let entry = |binding, view| wgpu::BindGroupEntry {
            binding,
            resource: wgpu::BindingResource::TextureView(view),
        };
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("DLSS FG interface, labels moved"),
            layout: &self.mix_layout,
            entries: &[entry(0, &self.back), entry(1, &labelled), entry(2, &moved)],
        });
        Labelled { labelled, moved, group }
    }

    /// With this frame's window image after its labels kept
    /// ([`Self::copy_labelled`]): NGX's frame copied into the image the
    /// labels are drawn on, moved (label_depth.rs `render_moved`), after
    /// generation's commands; that image, in the window's format. None
    /// otherwise: the frame is shown as before.
    pub fn moved_target(&self, device: &wgpu::Device, encoder: &mut wgpu::CommandEncoder) -> Option<&wgpu::TextureView> {
        let labelled = self.labelled.as_ref().filter(|_| self.labelled_now)?;
        self.present_blit.copy(device, encoder, &self.out, &labelled.moved);
        Some(&labelled.moved)
    }

    /// For the windows drawn apart (fg_interface.rs, `moved` as for
    /// [`Self::present_into`]): the window's image before the HUD
    /// attachments and the windows, and the generated frame to show under
    /// them.
    pub fn under_windows(&self, moved: bool) -> (&wgpu::TextureView, &wgpu::TextureView) {
        match &self.labelled {
            Some(labelled) if moved && self.labelled_now => (&labelled.labelled, &labelled.moved),
            _ => (&self.hudless, &self.out),
        }
    }

    /// A generated frame as shown, drawn by `draw` into a window image, and
    /// copied for the dump.
    pub fn shown_by(
        &self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        window: &wgpu::Texture,
        draw: impl FnOnce(&mut wgpu::CommandEncoder, &wgpu::TextureView),
    ) {
        let target = window.create_view(&wgpu::TextureViewDescriptor::default());
        // (a window image cannot be read: aside for the dump, then copied)
        let (Some((mixed, _)), Some((_, aside))) = (&self.dump_mix, &self.dump_shown) else {
            draw(encoder, &target);
            return;
        };
        draw(encoder, aside);
        self.blit.copy(device, encoder, aside, mixed);
        self.present_blit.copy(device, encoder, aside, &target);
    }

    /// With the windows drawn apart, `back` is the window's image before
    /// them: the frame as shown for the dump, kept aside.
    pub fn copy_shown(&self, device: &wgpu::Device, encoder: &mut wgpu::CommandEncoder, shown: &wgpu::TextureView) {
        if let Some((dumped, _)) = &self.dump_shown {
            self.blit.copy(device, encoder, shown, dumped);
            self.dump_apart.set(true);
        }
    }

    /// The window's image as shown, or right before the windows where these
    /// are drawn apart.
    pub fn copy_back(&self, device: &wgpu::Device, encoder: &mut wgpu::CommandEncoder, shown: &wgpu::TextureView) {
        self.blit.copy(device, encoder, shown, &self.back);
        self.dump_apart.set(false);
    }

    /// Generation ran on the frame before `index`: its history goes on.
    /// Marks `index` as the last.
    pub fn chained(&mut self, index: u64) -> bool {
        let chained = self.last.is_some_and(|last| last + 1 == index);
        self.last = Some(index);
        chained
    }

    /// A frame generation did not run on: the next starts afresh.
    pub fn broken(&mut self) {
        self.last = None;
    }

    /// Generation made what the frame asked: a failure after it starts a
    /// new run of them.
    pub fn ran(&mut self) {
        self.failures.ran();
    }

    /// Generation failed on this frame (a [`FrameGen::broken`] one): the
    /// failures in a row so far, when the log is to say so.
    pub fn failed(&mut self) -> Option<u64> {
        self.broken();
        self.failures.failed()
    }

    /// The readbacks of a dumped frame, submitted after `present_into`'s
    /// commands: `generated` is the frame as shown, `between` NGX's, the
    /// `index`-th (from 1) of `count` for this frame drawn.
    pub fn encode_dump(&mut self, device: &wgpu::Device, index: u32, count: u32) -> Option<wgpu::CommandBuffer> {
        let n = self.runs;
        let dump = self.dump.as_mut().filter(|d| n >= d.at && n < d.at + DUMP_FRAMES)?;
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("DLSS FG dump"),
        });
        let (w, h) = self.size;
        let row = (w * 4).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
        let names = [
            (
                "shown",
                self.dump_shown
                    .as_ref()
                    .map(|(shown, _)| shown)
                    .filter(|_| self.dump_apart.get())
                    .or(Some(&self.back)),
            ),
            ("hudless", Some(&self.hudless)),
            ("between", Some(&self.out)),
            ("generated", self.dump_mix.as_ref().map(|(mixed, _)| mixed)),
        ];
        // (the frame drawn once)
        let names = names.into_iter().skip(if index > 1 { 2 } else { 0 });
        for (name, view) in names.filter_map(|(name, view)| Some((name, view?))) {
            let buffer = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("DLSS FG dump"),
                size: crate::readback::readback_size(u64::from(row) * u64::from(h)),
                usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                mapped_at_creation: false,
            });
            encoder.copy_texture_to_buffer(
                view.texture().as_image_copy(),
                wgpu::TexelCopyBufferInfo {
                    buffer: &buffer,
                    layout: wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(row),
                        rows_per_image: Some(h),
                    },
                },
                view.texture().size(),
            );
            let nth = if count > 1 && matches!(name, "between" | "generated") {
                format!("-{index}of{count}")
            } else {
                String::new()
            };
            dump.pending.push((format!("fg-{n:04}-{name}{nth}.ppm"), buffer, row));
        }
        Some(encoder.finish())
    }

    /// Writes a dumped frame's images, once submitted. Waits for the GPU:
    /// a test's frames only.
    pub fn write_dump(&mut self, device: &wgpu::Device) {
        let Some(dump) = self.dump.as_mut().filter(|d| !d.pending.is_empty()) else {
            return;
        };
        let (w, h) = self.size;
        for (_, buffer, _) in &dump.pending {
            buffer.slice(..).map_async(wgpu::MapMode::Read, |_| {});
        }
        if let Err(e) = device.poll(wgpu::PollType::wait_indefinitely()) {
            log::error!("DLSS FG dump: {e}");
            dump.pending.clear();
            return;
        }
        if let Err(e) = std::fs::create_dir_all(&dump.folder) {
            log::error!("DLSS FG dump: {}: {e}", dump.folder.display());
        }
        for (name, buffer, row) in dump.pending.drain(..) {
            let mut ppm = format!("P6\n{w} {h}\n255\n").into_bytes();
            {
                let data = match buffer.slice(..).get_mapped_range() {
                    Ok(data) => data,
                    Err(e) => {
                        log::error!("DLSS FG dump: {name}: {e}");
                        continue;
                    }
                };
                for y in 0..h as usize {
                    let line = &data[y * row as usize..][..w as usize * 4];
                    for px in line.as_chunks::<4>().0 {
                        ppm.extend_from_slice(&px[..3]);
                    }
                }
            }
            buffer.unmap();
            let path = dump.folder.join(&name);
            match std::fs::write(&path, ppm) {
                Ok(()) => log::info!("DLSS FG dump: {}", path.display()),
                Err(e) => log::error!("DLSS FG dump: {}: {e}", path.display()),
            }
        }
    }
}

/// The pass that lays the real frame's interface over the generated frame:
/// its pipeline for each of `formats`, its images bound (shown, hudless,
/// generated), which live as long as the `FrameGen`, and their layout.
fn mix(
    device: &wgpu::Device,
    views: [&wgpu::TextureView; 3],
    formats: &[wgpu::TextureFormat],
) -> (Vec<wgpu::RenderPipeline>, wgpu::BindGroup, wgpu::BindGroupLayout) {
    let entry = |binding| wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::FRAGMENT,
        ty: wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Float { filterable: false },
            view_dimension: wgpu::TextureViewDimension::D2,
            multisampled: false,
        },
        count: None,
    };
    let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("DLSS FG interface"),
        entries: &[entry(0), entry(1), entry(2)],
    });
    let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("DLSS FG interface"),
        layout: &layout,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(views[0]),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::TextureView(views[1]),
            },
            wgpu::BindGroupEntry {
                binding: 2,
                resource: wgpu::BindingResource::TextureView(views[2]),
            },
        ],
    });
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("DLSS FG interface"),
        source: wgpu::ShaderSource::Wgsl(include_str!("shaders/dlss_fg_mix.wgsl").into()),
    });
    let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("DLSS FG interface"),
        bind_group_layouts: &[Some(&layout)],
        immediate_size: 0,
    });
    let pipeline = |format| {
        device.create_render_pipeline_cached(&wgpu::RenderPipelineDescriptor {
            label: Some("DLSS FG interface"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            multiview_mask: None,
            cache: None,
        })
    };
    (formats.iter().map(|&f| pipeline(f)).collect(), group, layout)
}

/// `AURORA_DLSS_FG_UI=0` (or `off`) for a test: Windows' frame generation
/// gets the image before the interface alone, as before [`Interface`] had
/// the interface tagged apart; unset, it is.
#[cfg_attr(not(windows), allow(dead_code, reason = "Windows' frame generation only"))]
pub(crate) fn interface_apart() -> bool {
    static APART: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *APART.get_or_init(|| {
        std::env::var("AURORA_DLSS_FG_UI")
            .map(|v| !matches!(v.trim().to_ascii_lowercase().as_str(), "0" | "off"))
            .unwrap_or(true)
    })
}

/// Windows' frame generation (Streamline's, at the present; dlss.rs
/// `fg_present`): its images, in the window's format and size. `hudless`
/// is the window's image before the interface. `ui` is the interface
/// alone, for Streamline's "UI colour and alpha" (DLSS-G guide, UI
/// handling): without it Streamline takes the interface from where the
/// frame as shown and `hudless` differ, as NGX did on Linux, and smeared
/// the dock and chat bar in the generated frames (module doc); with it,
/// and the interface recomposition it allows (guide §6.6), the scene and
/// the interface are interpolated apart. `ui` is drawn after the interface
/// from a copy of the frame as shown (`shown`), by
/// shaders/dlss_fg_ui.wgsl: the pixels the interface changed, opaque, the
/// rest transparent, as the Linux frames mix them (dlss_fg_mix.wgsl).
/// Streamline reads `hudless` and `ui` at the present, on its own queue:
/// they go through `dlss::after_streamline`, as the whole.
#[cfg_attr(not(windows), allow(dead_code, reason = "Windows' frame generation only"))]
pub(crate) struct Interface {
    hudless: wgpu::Texture,
    hudless_view: wgpu::TextureView,
    /// None with `AURORA_DLSS_FG_UI=0` ([`interface_apart`])
    ui: Option<InterfaceUi>,
}

/// [`Interface`]'s interface alone and what draws it.
#[cfg_attr(not(windows), allow(dead_code, reason = "Windows' frame generation only"))]
struct InterfaceUi {
    shown: wgpu::Texture,
    /// kept with its view, which Streamline is given
    _ui: wgpu::Texture,
    ui_view: wgpu::TextureView,
    pipeline: wgpu::RenderPipeline,
    group: wgpu::BindGroup,
}

#[cfg_attr(not(windows), allow(dead_code, reason = "Windows' frame generation only"))]
impl Interface {
    /// The images for a window of `size` in `format`, the interface's with
    /// `apart` ([`interface_apart`]).
    pub fn new(device: &wgpu::Device, size: wgpu::Extent3d, format: wgpu::TextureFormat, apart: bool) -> Self {
        let image = |label, usage| {
            device.create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size,
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage,
                view_formats: &[],
            })
        };
        let read = wgpu::TextureUsages::COPY_DST | wgpu::TextureUsages::TEXTURE_BINDING;
        let hudless = image("DLSS FG hudless", read);
        let hudless_view = hudless.create_view(&wgpu::TextureViewDescriptor::default());
        let ui = apart.then(|| {
            let shown = image("DLSS FG shown", read);
            // (read by Streamline as a shader resource, as `hudless`; a
            // copy source for the test that reads it back)
            let ui = image(
                "DLSS FG interface alone",
                wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_SRC,
            );
            let shown_view = shown.create_view(&wgpu::TextureViewDescriptor::default());
            let (pipeline, group) = interface_pass(device, format, [&shown_view, &hudless_view]);
            InterfaceUi {
                ui_view: ui.create_view(&wgpu::TextureViewDescriptor::default()),
                shown,
                _ui: ui,
                pipeline,
                group,
            }
        });
        Self { hudless, hudless_view, ui }
    }

    /// Made for a window of `size` in `format`, with the interface apart or
    /// not as `apart`.
    pub fn fits(&self, size: wgpu::Extent3d, format: wgpu::TextureFormat, apart: bool) -> bool {
        self.hudless.size() == size && self.hudless.format() == format && self.ui.is_some() == apart
    }

    /// The window's image before the interface, copied as it is.
    pub fn copy_hudless(&self, encoder: &mut wgpu::CommandEncoder, window: &wgpu::Texture) {
        encoder.copy_texture_to_texture(window.as_image_copy(), self.hudless.as_image_copy(), self.hudless.size());
    }

    /// The interface alone, from the window's image as shown, after the
    /// interface and after [`Self::copy_hudless`] in the same frame.
    pub fn encode_ui(&self, encoder: &mut wgpu::CommandEncoder, window: &wgpu::Texture) {
        let Some(ui) = &self.ui else {
            return;
        };
        encoder.copy_texture_to_texture(window.as_image_copy(), ui.shown.as_image_copy(), ui.shown.size());
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("DLSS FG interface alone"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &ui.ui_view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_pipeline(&ui.pipeline);
        pass.set_bind_group(0, &ui.group, &[]);
        pass.draw(0..3, 0..1);
    }

    /// The image before the interface, as Streamline is given it.
    pub fn hudless(&self) -> &wgpu::TextureView {
        &self.hudless_view
    }

    /// The interface alone, as Streamline is given it; None with
    /// `AURORA_DLSS_FG_UI=0`.
    pub fn ui(&self) -> Option<&wgpu::TextureView> {
        self.ui.as_ref().map(|ui| &ui.ui_view)
    }
}

/// [`Interface`]'s pass: its pipeline for the window's `format`, and its
/// images bound (shown, hudless), which live as long as the `Interface`.
fn interface_pass(
    device: &wgpu::Device,
    format: wgpu::TextureFormat,
    views: [&wgpu::TextureView; 2],
) -> (wgpu::RenderPipeline, wgpu::BindGroup) {
    let entry = |binding| wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::FRAGMENT,
        ty: wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Float { filterable: false },
            view_dimension: wgpu::TextureViewDimension::D2,
            multisampled: false,
        },
        count: None,
    };
    let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("DLSS FG interface alone"),
        entries: &[entry(0), entry(1)],
    });
    let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("DLSS FG interface alone"),
        layout: &layout,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(views[0]),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::TextureView(views[1]),
            },
        ],
    });
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("DLSS FG interface alone"),
        source: wgpu::ShaderSource::Wgsl(include_str!("shaders/dlss_fg_ui.wgsl").into()),
    });
    let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("DLSS FG interface alone"),
        bind_group_layouts: &[Some(&layout)],
        immediate_size: 0,
    });
    let pipeline = device.create_render_pipeline_cached(&wgpu::RenderPipelineDescriptor {
        label: Some("DLSS FG interface alone"),
        layout: Some(&pipeline_layout),
        vertex: wgpu::VertexState {
            module: &shader,
            entry_point: Some("vs"),
            compilation_options: Default::default(),
            buffers: &[],
        },
        fragment: Some(wgpu::FragmentState {
            module: &shader,
            entry_point: Some("fs"),
            compilation_options: Default::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format,
                blend: None,
                write_mask: wgpu::ColorWrites::ALL,
            })],
        }),
        primitive: Default::default(),
        depth_stencil: None,
        multisample: Default::default(),
        multiview_mask: None,
        cache: None,
    });
    (pipeline, group)
}

/// Frame generation's failures in a row. Each frame tries again, so a
/// failure that does not clear (NGX refusing to make the feature after a
/// GPU recovery, #6254) wrote a line a frame: the first of a run is
/// logged, then one in [`FAILURES_LOGGED_EVERY`].
#[derive(Default)]
struct Failures(u64);

impl Failures {
    /// A generation ran: the next failure starts a new run.
    fn ran(&mut self) {
        self.0 = 0;
    }

    /// A generation failed: the failures in a row, when it is logged.
    fn failed(&mut self) -> Option<u64> {
        self.0 += 1;
        (self.0 == 1 || self.0.is_multiple_of(FAILURES_LOGGED_EVERY)).then_some(self.0)
    }
}

/// One failure line in this many, after the first of a run: about ten
/// seconds of frames.
const FAILURES_LOGGED_EVERY: u64 = 600;

/// Frame generation turned off after failures in a row (the renderer's, as
/// [`FrameGen`], and Windows' DLSS, are made again at each size). A failure that
/// does not clear (#6254) kept the presenter, Fifo and the window-size
/// images running with nothing generated, and tried again at every frame.
/// On Windows a failure is a Streamline call that failed (dlss.rs
/// `Dlss::fg_outcome`).
///
/// [`GIVE_UP_AFTER`] failures in a row turn it off: the window presents as
/// with the setting off. As Windows' (dlss.rs `FG_RETRY`) and a stalled
/// presenter, it is tried again once, [`GIVE_UP_RETRY`] later (counted from
/// the first frame with it off, which lets go of the presenter and of the
/// feature that failed, and not before the window can run it), so that a
/// short trouble does not keep it off; failing again, it stays off until
/// the setting is off or the window takes another size.
/// [`GIVE_UP_OK_RUN`] generations without a failure give it that try anew.
#[derive(Default)]
pub(crate) struct GaveUp {
    /// failures in a row, and generations since the last one
    failures: u32,
    ran: u32,
    /// turned off
    off: bool,
    /// the first frame that started with it off
    since: Option<Instant>,
    /// its one try again is used
    retried: bool,
    /// the window's size all this is for
    size: (u32, u32),
}

/// Failures in a row that turn frame generation off.
const GIVE_UP_AFTER: u32 = 10;
/// How long after that it is tried again, once.
const GIVE_UP_RETRY: Duration = Duration::from_secs(5);
/// Generations without a failure that give that try anew: about ten
/// seconds of frames.
const GIVE_UP_OK_RUN: u32 = 600;

impl GaveUp {
    /// A window frame starts, `size` the window's and `wanted` the setting:
    /// forgotten when it is off or the window took another size. True when
    /// frame generation is tried again from this frame, one that `can_run`
    /// it (the window in front, not minimised).
    pub fn frame(&mut self, wanted: bool, size: (u32, u32), can_run: bool, now: Instant) -> bool {
        if !wanted || size != self.size {
            *self = Self { size, ..Self::default() };
            return false;
        }
        if !self.off {
            return false;
        }
        // (never due on the first one: a stall of 5 seconds after the
        // failures would try again with the feature that failed)
        let since = *self.since.get_or_insert(now);
        let due = !self.retried && can_run && now.saturating_duration_since(since) >= GIVE_UP_RETRY;
        if due {
            (self.off, self.since, self.failures, self.retried) = (false, None, 0, true);
        }
        due
    }

    /// Turned off: the window's frames are presented as drawn.
    pub fn is_off(&self) -> bool {
        self.off
    }

    /// A generation ran.
    pub fn ran(&mut self) {
        self.failures = 0;
        self.ran = self.ran.saturating_add(1);
        if self.ran >= GIVE_UP_OK_RUN {
            self.retried = false;
        }
    }

    /// A generation failed: true when this one turns frame generation off.
    pub fn failed(&mut self) -> bool {
        self.ran = 0;
        self.failures = self.failures.saturating_add(1);
        let gives_up = !self.off && self.failures >= GIVE_UP_AFTER;
        self.off |= gives_up;
        gives_up
    }

    /// It will be tried again by itself (the log's line as it turns off, and
    /// Preferences').
    pub fn will_retry(&self) -> bool {
        self.off && !self.retried
    }

    /// The log's line as it turns off, for the last failure's `error`.
    pub fn off_line(&self, error: &str) -> String {
        let next = if self.will_retry() {
            "tried once more in a few seconds"
        } else {
            "tried again at another window size, or once its setting is turned off and on"
        };
        format!("DLSS frame generation: turned off after failures in a row ({error}): {next}")
    }
}

/// The slot of the next frame after `slot`'s, which waits for `released`
/// (0: none) in a ring of `len`: the same one when the presenter did not
/// take its frame. The presenter holds two at most (one it presents, one
/// waiting): the viewer always has one to draw into, where moving on from a
/// frame not taken came to one the presenter still held.
#[cfg_attr(
    not(all(feature = "dlss", target_os = "linux")),
    allow(dead_code, reason = "sl-ngx's presenter only")
)]
fn next_slot(slot: usize, released: u64, len: usize) -> usize {
    if released == 0 { slot } else { (slot + 1) % len }
}

/// How long a frame waits for the presenter to have room for it. Under
/// Fifo it takes one every two refreshes (33 ms at 60 Hz).
#[cfg_attr(
    not(all(feature = "dlss", target_os = "linux")),
    allow(dead_code, reason = "sl-ngx's presenter only")
)]
pub(crate) const KEEPS_UP: Duration = Duration::from_millis(100);

/// The same where a wait ran out, or the window took no frames, less than
/// [`WARY_FOR`] ago: past the two refreshes of a frame with one generated
/// before it, and a window that takes frames now and then costs no hitch
/// each time it stops. More generated frames take longer to show, and are
/// waited for longer ([`Backlog::patience`]).
#[cfg_attr(
    not(all(feature = "dlss", target_os = "linux")),
    allow(dead_code, reason = "sl-ngx's presenter only")
)]
const WARY_WAIT: Duration = Duration::from_millis(40);

#[cfg_attr(
    not(all(feature = "dlss", target_os = "linux")),
    allow(dead_code, reason = "sl-ngx's presenter only")
)]
const WARY_FOR: Duration = Duration::from_secs(5);

/// How often, in that wait, the presenter is asked whether its window
/// still takes frames.
#[cfg_attr(
    not(all(feature = "dlss", target_os = "linux")),
    allow(dead_code, reason = "sl-ngx's presenter only")
)]
pub(crate) const WINDOW_ASKED_EVERY: Duration = Duration::from_millis(8);

/// How long the presenter may go without releasing a frame, while it has
/// no room, before it counts as behind ([`Backlog`]): past the hitches of a
/// compositor that shows the window (up to 0.2 s seen), where a frame that
/// waits is better than some skipped. Only for an sl-ngx that does not say
/// itself whether its window takes frames.
#[cfg_attr(
    not(all(feature = "dlss", target_os = "linux")),
    allow(dead_code, reason = "sl-ngx's presenter only")
)]
pub(crate) const BEHIND_AFTER: Duration = Duration::from_millis(300);

/// How long a frame waits for a presenter that is behind, before it is
/// skipped: the pace of the frames meanwhile, of which the windows outside
/// the viewer's are still drawn.
#[cfg_attr(
    not(all(feature = "dlss", target_os = "linux")),
    allow(dead_code, reason = "sl-ngx's presenter only")
)]
pub(crate) const BEHIND_WAIT: Duration = Duration::from_millis(16);

/// How long without a frame released before the presenter counts as
/// stopped ([`FgRefusal::Stalled`]). One without window images releases each
/// frame after its waits of 1 s each (the frame ready, its slot's last copy,
/// the two images): about 4 s at most.
#[cfg_attr(
    not(all(feature = "dlss", target_os = "linux")),
    allow(dead_code, reason = "sl-ngx's presenter only")
)]
pub(crate) const STALLED_AFTER: Duration = Duration::from_secs(10);

/// What a frame does with sl-ngx's presenter ([`Backlog::turn`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(
    not(all(feature = "dlss", target_os = "linux")),
    allow(dead_code, reason = "sl-ngx's presenter only")
)]
pub(crate) enum Turn {
    /// drawn, and handed over at its end
    Draw,
    /// skipped: the presenter has no room for it
    Skip,
    /// the presenter releases nothing any more
    Stalled,
}

/// Whether sl-ngx's presenter takes the frames as they come. It presents
/// them one by one and waits up to a second for each window image, which a
/// compositor may not give while the window is not on screen: the viewer
/// waited with it, then took it for stopped. Behind, it is asked for room
/// before each frame, and a frame it has none for is skipped, as a
/// minimised window's. The presenter says when it is behind
/// (slngxPresenterGetWindow); for an sl-ngx built before that, the time
/// between its releases does.
#[derive(Default)]
#[cfg_attr(
    not(all(feature = "dlss", target_os = "linux")),
    allow(dead_code, reason = "sl-ngx's presenter only")
)]
pub(crate) struct Backlog {
    /// since when it is behind, and the frames skipped
    behind: Option<(Instant, u64)>,
    /// its last `released` value, and when it last got on: released a
    /// frame, or took one
    released: u64,
    since: Option<Instant>,
    /// the last frame that asked, and the times since it got on that none
    /// did for a second or more
    asked: Option<Instant>,
    gaps: u32,
    /// when it last took a frame, and whether none asked for room since
    handed: Option<Instant>,
    first: bool,
    /// a frame was not taken, or had no room, and the presenter has not
    /// got on since
    refused: bool,
    /// the presenter says itself whether it is behind
    told: bool,
    /// when a wait last ran out or the window took no frames, and whether
    /// nothing was released since
    late: Option<(Instant, bool)>,
    /// with more than one generated frame: how long the presenter shows a
    /// drawn frame and those before it, as the time between two frames it
    /// took one after the other, a longer one at once and a shorter one
    /// bit by bit. None with one or none
    set: Option<Duration>,
    /// when it took the last such frame, if none was refused since
    set_taken: Option<Instant>,
}

#[cfg_attr(
    not(all(feature = "dlss", target_os = "linux")),
    allow(dead_code, reason = "sl-ngx's presenter only")
)]
impl Backlog {
    pub fn is_behind(&self) -> bool {
        self.behind.is_some()
    }

    /// How long a frame waits for room, or to be taken: less once one
    /// waited in vain. Where the presenter does not say whether it is
    /// behind, the time of these waits does, and they stay whole.
    ///
    /// The presenter has room again once it has shown a drawn frame with
    /// all those generated before it: the shorter waits last half as long
    /// again as that, or each frame after one hitch waited in vain too, and
    /// kept the waits short for the next. Not while the window takes no
    /// frames: what it shows then is not worth a wait.
    pub fn patience(&self, now: Instant) -> Duration {
        let Some(wait) = self.short_wait(now) else {
            return KEEPS_UP;
        };
        let set = self.set.filter(|_| !self.is_behind()).unwrap_or_default();
        wait.max(set * 3 / 2).min(KEEPS_UP)
    }

    /// The wait of a frame after one waited in vain, with one generated
    /// frame; None: a whole one.
    fn short_wait(&self, now: Instant) -> Option<Duration> {
        match self.late.filter(|_| self.told)? {
            (_, true) => Some(BEHIND_WAIT),
            (at, false) => (now.saturating_duration_since(at) < WARY_FOR).then_some(WARY_WAIT),
        }
    }

    /// Whether the presenter's pace before the input is left out: a frame
    /// waited in vain a moment ago, or the presenter is behind, and the
    /// pace would only wait its bound for a frame that was skipped.
    pub fn holds_pace(&self, now: Instant) -> bool {
        self.is_behind() || self.short_wait(now).is_some()
    }

    /// A frame was taken, with `generated` ones before it.
    pub fn handed_set(&mut self, generated: usize, now: Instant) {
        if generated > 1 {
            if let Some(at) = self.set_taken.replace(now) {
                let took = now.saturating_duration_since(at).min(KEEPS_UP);
                let set = self.set.unwrap_or_default();
                self.set = Some(took.max((set * 7 + took) / 8));
            }
        } else {
            (self.set, self.set_taken) = (None, None);
        }
        self.handed(now);
    }

    /// A frame was taken.
    pub fn handed(&mut self, now: Instant) {
        self.handed = Some(now);
        self.since = Some(now);
        self.gaps = 0;
        self.refused = false;
        self.first = true;
    }

    /// How long the presenter has not got on, `released` its value now.
    fn held(&mut self, released: u64, now: Instant) -> Duration {
        // (nothing asked for a second, as minimised: not the presenter's
        // time)
        let idle = self
            .asked
            .is_none_or(|at| now.saturating_duration_since(at) >= Duration::from_secs(1));
        if released != self.released {
            self.gaps = 0;
            self.refused = false;
            if let Some((_, waits)) = &mut self.late {
                *waits = false;
            }
        } else if idle && self.asked.is_some() {
            self.gaps += 1;
        }
        self.asked = Some(now);
        if idle || released != self.released || self.since.is_none() {
            (self.released, self.since) = (released, Some(now));
        }
        self.since.map_or(Duration::ZERO, |at| now.saturating_duration_since(at))
    }

    /// Whether the presenter, not getting on for `held`, counts as stopped.
    /// One gap between the frames is a window minimised; more are a viewer
    /// held to a frame a second (a background limit), and count.
    fn stopped(&self, held: Duration) -> bool {
        held + Duration::from_secs(u64::from(self.gaps.saturating_sub(1))) >= STALLED_AFTER
    }

    /// No room for a frame, or it was drawn and not taken: `released` is
    /// the presenter's value. How long it has not got on.
    pub fn not_taken(&mut self, released: u64, now: Instant) -> Duration {
        let held = self.held(released, now);
        self.late = Some((now, true));
        self.set_taken = None;
        self.refused = true;
        if !self.told && held >= BEHIND_AFTER {
            self.fall_behind(now);
        }
        held
    }

    fn fall_behind(&mut self, now: Instant) {
        if self.behind.is_none() {
            self.behind = Some((now, 0));
            log::info!("DLSS: sl-ngx's presenter is behind: frames skipped while it has no room");
        }
    }

    fn keep_up(&mut self, now: Instant) {
        if let Some((from, skipped)) = self.behind.take() {
            log::info!(
                "DLSS: sl-ngx's presenter keeps up again after {:.1} s, {skipped} frames skipped",
                now.saturating_duration_since(from).as_secs_f32()
            );
        }
    }

    /// The frame that starts: `room`, the presenter has some for it
    /// (waited for); `blocked`, whether it says its window takes no
    /// frames (None: it does not say); `released`, its value now.
    pub fn turn(&mut self, room: bool, blocked: Option<bool>, released: u64, now: Instant) -> Turn {
        let first = std::mem::take(&mut self.first);
        self.told = blocked.is_some();
        match blocked {
            Some(true) => {
                self.late = Some((now, false));
                self.fall_behind(now);
            }
            Some(false) => self.keep_up(now),
            None => {}
        }
        if !room {
            let held = self.not_taken(released, now);
            if let Some((_, skipped)) = &mut self.behind {
                *skipped += 1;
            }
            return if self.stopped(held) { Turn::Stalled } else { Turn::Skip };
        }
        // (a frame not taken leaves its slot free: there is room, and the
        // presenter may have stopped all the same)
        let held = self.held(released, now);
        if self.refused && self.stopped(held) {
            return Turn::Stalled;
        }
        // (room soon after the last frame it took: it keeps up again)
        if !self.told && self.handed.is_some_and(|at| first || now.saturating_duration_since(at) < KEEPS_UP) {
            self.keep_up(now);
        }
        Turn::Draw
    }
}

#[cfg(test)]
mod tests {
    use super::{
        BEHIND_WAIT, Backlog, FAILURES_LOGGED_EVERY, Failures, GIVE_UP_AFTER, GIVE_UP_OK_RUN, GIVE_UP_RETRY, GaveUp, KEEPS_UP, Meter, RING,
        STALLED_AFTER, Turn, WARY_FOR, WARY_WAIT, generated_bytes, next_slot, runs_on_frame, still_missing,
    };
    use std::time::{Duration, Instant};

    /// The room asked for is that of the images the whole ring still lacks:
    /// all of them for the first slot, what is left for the next ones, whose
    /// room the images just made have already been taken from.
    #[test]
    fn the_ring_asks_room_for_what_it_still_lacks() {
        assert_eq!(still_missing([1; RING], 5), 4 * RING, "the first slot of three");
        assert_eq!(still_missing([5, 1, 1], 5), 8, "the second");
        assert_eq!(still_missing([5, 5, 1], 5), 4, "the last: not twelve");
        assert_eq!(still_missing([5; RING], 5), 0);
        // (one with more, let go in its turn, makes up for no other)
        assert_eq!(still_missing([5, 1, 2], 3), 3);
        assert_eq!(generated_bytes((1920, 1080), 4), 4 * 1920 * 1080 * 4);
    }

    /// The Meter's `per_drawn` is the ratio of the shown and real
    /// totals over its second: 120 shown for 60 real is 2, the value
    /// `publish_fg_status` publishes and `fg_shown_per_drawn` reads
    /// back for the frame cap. Without totals it stays unknown.
    #[test]
    fn the_meter_counts_frames_shown_per_frame_drawn() {
        let start = Instant::now();
        let mut meter = Meter::new(start, Some((0, 0)));
        assert!(meter.frame(start + Duration::from_secs(1)));
        let measured = meter.take(start + Duration::from_secs(1), Some((120, 60)));
        assert_eq!(measured.per_drawn, 2.0);
        assert_eq!(measured.shown_fps, 120.0);

        let mut meter = Meter::new(start, None);
        assert!(meter.frame(start + Duration::from_secs(1)));
        let measured = meter.take(start + Duration::from_secs(1), None);
        assert_eq!(measured.per_drawn, 0.0);
        assert_eq!(measured.shown_fps, 0.0);
    }

    /// A frame the presenter did not take is drawn again in its slot; one
    /// it took leaves it for the next.
    #[test]
    fn a_frame_not_taken_keeps_its_slot() {
        assert_eq!(next_slot(1, 0, RING), 1);
        assert_eq!(next_slot(1, 7, RING), 2);
        assert_eq!(next_slot(2, 8, RING), 0);
    }

    /// The compositor gives no image: each frame is kept a second. One is
    /// drawn a second, the others are skipped, the presenter never counts
    /// as stopped, and it keeps up again once the images come.
    #[test]
    fn a_presenter_without_images_is_waited_for_not_stopped() {
        let start = Instant::now();
        let at = |ms: u64| start + Duration::from_millis(ms);
        let mut b = Backlog::default();
        assert_eq!(b.turn(true, None, 0, at(0)), Turn::Draw);
        b.handed(at(0));
        // drawn and not taken, a wait each, until it counts as behind
        for ms in [100, 200, 300] {
            assert!(!b.is_behind(), "at {ms}");
            assert_eq!(b.turn(true, None, 0, at(ms - 99)), Turn::Draw);
            b.not_taken(0, at(ms));
        }
        assert!(b.is_behind());
        let (mut drawn, mut skipped) = (0, 0);
        // a minute, a frame each 20 ms, a release each second
        for i in 1..3000_u64 {
            let now = at(300 + i * 20);
            match b.turn(i % 50 == 0, None, i / 50, now) {
                Turn::Draw => {
                    b.handed(now);
                    drawn += 1;
                }
                Turn::Skip => skipped += 1,
                Turn::Stalled => panic!("stopped at frame {i}"),
            }
            assert!(b.is_behind(), "frame {i}");
        }
        assert_eq!((drawn, skipped), (59, 2940));
        let now = at(61_000);
        assert_eq!(b.turn(true, None, 61, now), Turn::Draw);
        b.handed(now);
        assert_eq!(b.turn(false, None, 61, now + Duration::from_millis(16)), Turn::Skip);
        assert_eq!(b.turn(true, None, 62, now + Duration::from_millis(33)), Turn::Draw);
        assert!(!b.is_behind());
    }

    /// A compositor that shows the window may hold a frame for 0.2 s, again
    /// and again: the frames wait, as they did, and none is skipped.
    #[test]
    fn a_hitch_is_waited_for() {
        let start = Instant::now();
        let mut b = Backlog::default();
        for i in 0..50_u64 {
            let now = start + Duration::from_millis(i * 220);
            assert_eq!(b.turn(true, None, i, now), Turn::Draw);
            b.not_taken(i, now + Duration::from_millis(100));
            assert_eq!(b.turn(true, None, i, now + Duration::from_millis(101)), Turn::Draw);
            b.not_taken(i, now + Duration::from_millis(201));
            assert!(!b.is_behind(), "hitch {i}");
            b.handed(now + Duration::from_millis(210));
        }
    }

    /// Where the presenter says whether its window takes frames, its word
    /// counts and not the time: behind at once, for as long as it says so
    /// (a frame taken now and then does not end it), and not behind for a
    /// frame that waits without it. Without a word any more, the time
    /// counts again.
    #[test]
    fn the_presenters_word_goes_before_the_time() {
        let start = Instant::now();
        let at = |ms: u64| start + Duration::from_millis(ms);
        let mut b = Backlog::default();
        assert_eq!(b.turn(true, Some(false), 0, at(0)), Turn::Draw);
        b.handed(at(0));
        // the GPU is late, not the window
        for i in 1..20 {
            assert_eq!(b.turn(false, Some(false), 0, at(i * 100)), Turn::Skip);
            assert!(!b.is_behind(), "at {i}");
        }
        assert_eq!(b.turn(false, Some(true), 0, at(2000)), Turn::Skip);
        assert!(b.is_behind());
        // frames taken and released soon after one another
        for i in 1..5 {
            assert_eq!(b.turn(true, Some(true), i, at(2000 + i * 16)), Turn::Draw);
            b.handed(at(2000 + i * 16));
            assert!(b.is_behind(), "frame {i}");
        }
        assert_eq!(b.turn(true, Some(false), 5, at(2100)), Turn::Draw);
        assert!(!b.is_behind());
        b.handed(at(2100));
        b.turn(false, None, 5, at(2200));
        b.turn(false, None, 5, at(2500));
        assert!(b.is_behind());
    }

    /// Where the presenter says whether it is behind, only the first wait
    /// in vain is a whole one, and those of the next seconds are short: a
    /// window that stops again and again costs one hitch.
    #[test]
    fn a_window_that_stops_again_is_waited_for_less() {
        let start = Instant::now();
        let at = |ms: u64| start + Duration::from_millis(ms);
        let mut b = Backlog::default();
        assert_eq!(b.turn(true, Some(false), 1, at(0)), Turn::Draw);
        assert_eq!(b.patience(at(0)), KEEPS_UP);
        assert_eq!(b.turn(false, Some(false), 1, at(100)), Turn::Skip);
        assert_eq!(b.patience(at(100)), BEHIND_WAIT);
        assert_eq!(b.turn(false, Some(true), 1, at(250)), Turn::Skip);
        assert_eq!(b.patience(at(250)), BEHIND_WAIT);
        // released and taken again, then kept up with for long
        assert_eq!(b.turn(true, Some(false), 2, at(1000)), Turn::Draw);
        assert_eq!(b.patience(at(1000)), WARY_WAIT);
        assert_eq!(b.turn(true, Some(false), 3, at(5000)), Turn::Draw);
        assert_eq!(b.patience(at(5000)), WARY_WAIT);
        assert_eq!(b.patience(at(6000)), KEEPS_UP);
        // a frame drawn and not taken counts too
        b.not_taken(3, at(7000));
        assert_eq!(b.patience(at(7000)), BEHIND_WAIT);
        // an sl-ngx that does not say: whole waits
        assert_eq!(b.turn(false, None, 3, at(7100)), Turn::Skip);
        assert_eq!(b.patience(at(7100)), KEEPS_UP);
    }

    /// A viewer that draws faster than the presenter shows, `generated`
    /// frames before each drawn one, for 12 s: the presenter takes a frame
    /// each `set`, but for a hitch of 150 ms after 2 s. The frames not
    /// taken, and the state at the end.
    fn after_a_hitch(generated: usize, set: Duration) -> (u32, Backlog, Instant) {
        let start = Instant::now();
        let ms = Duration::from_millis;
        let mut b = Backlog::default();
        let (mut now, mut lost, mut taken, mut hitch) = (start, 0, 0, Some(start + ms(2000)));
        // when it has room for a frame again
        let mut room = start;
        while now < start + ms(12_000) {
            assert_eq!(b.turn(true, Some(false), taken, now), Turn::Draw);
            now += ms(5);
            if hitch.is_some_and(|at| now >= at) {
                hitch = None;
                room += ms(150);
            }
            let wait = b.patience(now);
            if room <= now + wait {
                now = now.max(room);
                room = now + set;
                taken += 1;
                b.handed_set(generated, now);
            } else {
                now += wait;
                lost += 1;
                b.not_taken(taken, now);
            }
        }
        (lost, b, now)
    }

    /// A set of frames that takes longer than the short waits is waited
    /// for all the same: a hitch costs the frames it lasted for, and none
    /// after it. (At 120 Hz: 3x to 6x.)
    #[test]
    fn a_hitch_costs_no_frames_after_it() {
        for generated in 2..=5_u32 {
            let set = Duration::from_micros(8333) * (generated + 1);
            let (lost, b, end) = after_a_hitch(generated as usize, set);
            assert!((1..=2).contains(&lost), "{generated} generated: {lost} lost");
            assert_eq!(b.patience(end), KEEPS_UP, "{generated} generated");
            assert!(!b.holds_pace(end), "{generated} generated");
        }
    }

    /// The short waits follow the time a set takes, up to the whole wait,
    /// and leave the pace out as before; with one generated frame, or
    /// without a hitch, nothing changes.
    #[test]
    fn the_short_waits_follow_the_set() {
        let ms = Duration::from_millis;
        for (generated, set, wary, behind) in [
            (0, 50, WARY_WAIT, BEHIND_WAIT),
            (1, 50, WARY_WAIT, BEHIND_WAIT),
            (2, 24, WARY_WAIT, ms(36)),
            (5, 50, ms(75), ms(75)),
            (5, 100, KEEPS_UP, KEEPS_UP),
        ] {
            let start = Instant::now();
            let mut b = Backlog::default();
            for i in 0..10 {
                let now = start + ms(i * set);
                assert_eq!(b.turn(true, Some(false), i, now), Turn::Draw);
                b.handed_set(generated, now);
                assert_eq!(b.patience(now), KEEPS_UP);
                assert!(!b.holds_pace(now));
            }
            let hitch = start + ms(9 * set + 100);
            b.not_taken(9, hitch);
            assert_eq!(b.patience(hitch), behind, "{generated} generated");
            assert!(b.holds_pace(hitch));
            // released again: the time over the hitch is not a set's
            let on = hitch + ms(500);
            assert_eq!(b.turn(true, Some(false), 10, on), Turn::Draw);
            b.handed_set(generated, on);
            assert_eq!(b.patience(on), wary, "{generated} generated");
            assert!(b.holds_pace(on));
            // the window takes no frames: the shortest, whatever the set
            assert_eq!(b.turn(false, Some(true), 10, on), Turn::Skip);
            assert_eq!(b.patience(on), BEHIND_WAIT, "{generated} generated");
            let shown = on + ms(20);
            assert_eq!(b.turn(true, Some(true), 11, shown), Turn::Draw);
            assert_eq!(b.patience(shown), WARY_WAIT, "{generated} generated");
            // back to one generated frame
            assert_eq!(b.turn(true, Some(false), 11, shown), Turn::Draw);
            b.handed_set(1, shown);
            assert_eq!(b.patience(shown), WARY_WAIT, "{generated} generated");
            assert_eq!(b.patience(shown + WARY_FOR), KEEPS_UP);
            assert!(!b.holds_pace(shown + WARY_FOR));
        }
    }

    /// A presenter that says its window takes no frames and releases
    /// nothing at all is stopped too.
    #[test]
    fn a_blocked_window_does_not_hide_a_stopped_presenter() {
        let start = Instant::now();
        let mut b = Backlog::default();
        for i in 0..500 {
            assert_eq!(b.turn(false, Some(true), 3, start + Duration::from_millis(i * 20)), Turn::Skip);
        }
        assert_eq!(b.turn(false, Some(true), 3, start + STALLED_AFTER), Turn::Stalled);
    }

    /// A presenter that takes no frame, with a slot free for each (its
    /// thread held up elsewhere than at its window), is stopped too,
    /// whatever it says of the window; not while it takes one now and then.
    #[test]
    fn frames_refused_with_room_for_them_are_a_stopped_presenter() {
        for blocked in [Some(false), Some(true), None] {
            let start = Instant::now();
            let at = |ms: u64| start + Duration::from_millis(ms);
            let mut b = Backlog::default();
            let mut last = 0;
            for i in 0..1000_u64 {
                let now = at(i * 20);
                assert_eq!(b.turn(true, blocked, 5, now), Turn::Draw, "frame {i}");
                if i % 400 == 0 {
                    b.handed(now);
                    last = i * 20;
                } else {
                    b.not_taken(5, now + Duration::from_millis(10));
                }
            }
            let stall = last + u64::try_from(STALLED_AFTER.as_millis()).unwrap();
            for ms in (20_000..stall).step_by(20) {
                assert_eq!(b.turn(true, blocked, 5, at(ms)), Turn::Draw, "at {ms}");
                b.not_taken(5, at(ms + 10));
            }
            assert_eq!(b.turn(true, blocked, 5, at(stall)), Turn::Stalled);
        }
    }

    /// Held to a frame a second (a background limit), a presenter that
    /// releases nothing is stopped too, and one that goes on is not.
    #[test]
    fn a_frame_a_second_does_not_hide_a_stopped_presenter() {
        let start = Instant::now();
        let at = |s: u64| start + Duration::from_secs(s);
        let mut b = Backlog::default();
        for s in 0..60 {
            assert_eq!(b.turn(false, Some(true), s / 3, at(s)), Turn::Skip, "at {s}");
        }
        // (the last release was seen at 57 s)
        for s in 60..68 {
            assert_eq!(b.turn(false, Some(true), 19, at(s)), Turn::Skip, "at {s}");
        }
        assert_eq!(b.turn(false, Some(true), 19, at(68)), Turn::Stalled);
    }

    /// The pace before the input is left out while the presenter is behind,
    /// also for an sl-ngx that does not say so, whose waits stay whole.
    #[test]
    fn no_pace_for_a_presenter_behind() {
        let start = Instant::now();
        let at = |ms: u64| start + Duration::from_millis(ms);
        for blocked in [Some(true), None] {
            let mut b = Backlog::default();
            assert_eq!(b.turn(true, blocked.map(|_| false), 1, at(0)), Turn::Draw);
            b.handed(at(0));
            assert!(!b.holds_pace(at(0)));
            assert_eq!(b.turn(false, blocked, 1, at(400)), Turn::Skip);
            assert!(b.holds_pace(at(400)));
        }
    }

    /// Idle for long (minimised, or a slow viewer), the presenter's first
    /// frame not taken is not a presenter behind.
    #[test]
    fn idle_time_is_not_the_presenters() {
        let now = Instant::now();
        let mut b = Backlog::default();
        assert_eq!(b.turn(true, None, 1, now), Turn::Draw);
        b.handed(now);
        b.not_taken(1, now + Duration::from_secs(60));
        assert!(!b.is_behind());
    }

    /// A presenter that releases nothing is stopped, after
    /// [`STALLED_AFTER`] of frames that asked: a minimised window's time
    /// does not count.
    #[test]
    fn a_presenter_that_releases_nothing_is_stalled() {
        let start = Instant::now();
        let mut b = Backlog::default();
        assert_eq!(b.turn(false, None, 3, start), Turn::Skip);
        let back = start + STALLED_AFTER * 6;
        assert_eq!(b.turn(false, None, 3, back), Turn::Skip);
        let step = Duration::from_millis(20);
        let mut now = back;
        while now + step < back + STALLED_AFTER {
            now += step;
            assert_eq!(b.turn(false, None, 3, now), Turn::Skip);
        }
        assert_eq!(b.turn(false, None, 3, back + STALLED_AFTER), Turn::Stalled);
    }

    const SIZE: (u32, u32) = (1920, 1080);

    /// At [`SIZE`] with the setting on, failed until it turned off, and a
    /// first frame with it off at `now`.
    fn gave_up(now: Instant) -> GaveUp {
        let mut state = GaveUp::default();
        state.frame(true, SIZE, true, now);
        fail_until_off(&mut state);
        assert!(!state.frame(true, SIZE, true, now));
        state
    }

    /// Only the last of [`GIVE_UP_AFTER`] failures in a row turns it off.
    fn fail_until_off(state: &mut GaveUp) {
        for _ in 1..GIVE_UP_AFTER {
            assert!(!state.failed());
            assert!(!state.is_off());
        }
        assert!(state.failed());
        assert!(state.is_off());
    }

    /// Failures with a generation between them never turn it off, however
    /// many there are.
    #[test]
    fn gives_up_only_on_failures_in_a_row() {
        let mut state = GaveUp::default();
        state.frame(true, SIZE, true, Instant::now());
        for _ in 0..100 {
            for _ in 1..GIVE_UP_AFTER {
                assert!(!state.failed());
            }
            state.ran();
        }
        assert!(!state.is_off());
        fail_until_off(&mut state);
    }

    /// Off, it is tried again once, 5 seconds later; failing again, it
    /// stays off however long it waits.
    #[test]
    fn gave_up_tried_again_once() {
        let now = Instant::now();
        let mut state = gave_up(now);
        assert!(state.will_retry());
        assert!(!state.frame(true, SIZE, true, now + GIVE_UP_RETRY - Duration::from_millis(1)));
        assert!(state.is_off());
        let again = now + GIVE_UP_RETRY;
        assert!(state.frame(true, SIZE, true, again));
        assert!(!state.is_off());
        // (the whole run of failures again, not the first)
        fail_until_off(&mut state);
        assert!(!state.will_retry());
        for later in [1, 100] {
            assert!(!state.frame(true, SIZE, true, again + GIVE_UP_RETRY * later));
            assert!(state.is_off());
        }
    }

    /// The log says what comes next: a try by itself, then none.
    #[test]
    fn gave_up_line_says_what_comes_next() {
        let now = Instant::now();
        let mut state = gave_up(now);
        let line = state.off_line("slDLSSGSetOptions: eErrorInvalidState");
        assert!(
            line.contains("slDLSSGSetOptions: eErrorInvalidState") && line.contains("once more"),
            "{line}"
        );
        state.frame(true, SIZE, true, now + GIVE_UP_RETRY);
        fail_until_off(&mut state);
        let line = state.off_line("x");
        assert!(line.contains("another window size") && !line.contains("once more"), "{line}");
    }

    /// However late the first frame after the failures comes, it runs with
    /// it off (the presenter and the feature go there); the 5 seconds count
    /// from it.
    #[test]
    fn gave_up_is_off_for_a_frame_before_its_try_again() {
        let now = Instant::now();
        let mut state = GaveUp::default();
        state.frame(true, SIZE, true, now);
        fail_until_off(&mut state);
        let late = now + GIVE_UP_RETRY * 10;
        assert!(!state.frame(true, SIZE, true, late));
        assert!(state.is_off());
        assert!(state.frame(true, SIZE, true, late + GIVE_UP_RETRY));
    }

    /// The window behind or minimised when the 5 seconds end, it stays
    /// off, its try again kept for the first frame that can run it.
    #[test]
    fn gave_up_waits_for_the_window_to_try_again() {
        let now = Instant::now();
        let mut state = gave_up(now);
        for later in [1, 2, 100] {
            assert!(!state.frame(true, SIZE, false, now + GIVE_UP_RETRY * later));
            assert!(state.is_off());
            assert!(state.will_retry());
        }
        assert!(state.frame(true, SIZE, true, now + GIVE_UP_RETRY * 100));
        assert!(!state.is_off());
    }

    /// The setting off, or another window size, forgets it all: on again,
    /// with its try again.
    #[test]
    fn gave_up_forgotten_with_the_setting_off_or_at_another_size() {
        let now = Instant::now();
        for (wanted, size) in [(false, SIZE), (true, (1920, 1081))] {
            let mut state = gave_up(now);
            assert!(state.frame(true, SIZE, true, now + GIVE_UP_RETRY));
            fail_until_off(&mut state);
            // (nothing is "tried again": it starts afresh)
            assert!(!state.frame(wanted, size, true, now));
            assert!(!state.is_off());
            state.frame(true, size, true, now);
            fail_until_off(&mut state);
            assert!(state.will_retry());
        }
    }

    /// A run of 600 generations after the try again gives it anew; a
    /// failure among them starts the run over.
    #[test]
    fn gave_up_try_given_anew_by_a_run_without_failure() {
        let now = Instant::now();
        let mut state = gave_up(now);
        assert!(state.frame(true, SIZE, true, now + GIVE_UP_RETRY));
        for _ in 1..GIVE_UP_OK_RUN {
            state.ran();
        }
        state.failed();
        state.ran();
        fail_until_off(&mut state);
        assert!(!state.will_retry());

        let mut state = gave_up(now);
        assert!(state.frame(true, SIZE, true, now + GIVE_UP_RETRY));
        for _ in 0..GIVE_UP_OK_RUN {
            state.ran();
        }
        fail_until_off(&mut state);
        assert!(state.will_retry());
    }

    /// A frame held for video memory, or owed a release, does not
    /// count frame generation running (the crash report's `dlss-fg`).
    #[test]
    fn running_not_while_held_or_owed() {
        assert!(runs_on_frame(true, false, false));
        assert!(!runs_on_frame(false, false, false));
        assert!(!runs_on_frame(true, true, false));
        assert!(!runs_on_frame(true, false, true));
    }

    /// The first failure of a run is logged, then one in 600, never the
    /// frames between: 3 lines for 1,476 failures in a row, not 1,476.
    #[test]
    fn failures_logged_first_then_one_in_600() {
        let mut failures = Failures::default();
        let logged: Vec<u64> = (0..1476).filter_map(|_| failures.failed()).collect();
        assert_eq!(logged, [1, FAILURES_LOGGED_EVERY, FAILURES_LOGGED_EVERY * 2]);
    }

    /// A generation that ran starts the count again: the next failure is
    /// logged as the first of a new run.
    #[test]
    fn failures_counted_again_after_a_run() {
        let mut failures = Failures::default();
        assert_eq!(failures.failed(), Some(1));
        assert_eq!(failures.failed(), None);
        failures.ran();
        assert_eq!(failures.failed(), Some(1));
    }
}

#[cfg(test)]
mod interface_tests {
    use super::Interface;

    const W: u32 = 64;
    const H: u32 = 32;
    const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Bgra8UnormSrgb;

    fn window(device: &wgpu::Device, queue: &wgpu::Queue, pixel: impl Fn(u32, u32) -> [u8; 4]) -> wgpu::Texture {
        let size = wgpu::Extent3d {
            width: W,
            height: H,
            depth_or_array_layers: 1,
        };
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("window"),
            size,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: FORMAT,
            usage: wgpu::TextureUsages::COPY_SRC | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let data: Vec<u8> = (0..H)
            .flat_map(|y| (0..W).map(move |x| (x, y)))
            .flat_map(|(x, y)| pixel(x, y))
            .collect();
        queue.write_texture(
            texture.as_image_copy(),
            &data,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(W * 4),
                rows_per_image: Some(H),
            },
            size,
        );
        texture
    }

    /// The interface alone on a GPU, as Windows' frame generation draws it
    /// each frame (renderer.rs): the copies, the pass and the move to a
    /// shader resource Streamline reads (dlss.rs `fg_present`), without a
    /// validation error, twice in a row (the second frame moves the images
    /// back from what Streamline read), and the pixels the interface drew
    /// opaque with the shown colour, the rest transparent black.
    #[test]
    #[ignore = "needs a GPU"]
    fn interface_alone_on_a_gpu() {
        let _gpu = crate::test_gpu::lock();
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
        let adapter = pollster::block_on(instance.request_adapter(&Default::default())).expect("adapter");
        let (device, queue) = pollster::block_on(adapter.request_device(&Default::default())).expect("device");
        let scene = |x: u32, y: u32| [(x * 4) as u8, (y * 8) as u8, 90, 255];
        let drew = |x: u32, y: u32| (10..30).contains(&x) && (5..20).contains(&y);
        let before = window(&device, &queue, scene);
        let shown = window(&device, &queue, |x, y| if drew(x, y) { [250, 20, 200, 255] } else { scene(x, y) });
        let interface = Interface::new(&device, before.size(), FORMAT, true);
        let ui = interface.ui().expect("the interface apart").texture().clone();
        let read = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("read"),
            size: crate::readback::readback_size(u64::from(W * H * 4)),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        for _ in 0..2 {
            let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
            let mut encoder = device.create_command_encoder(&Default::default());
            interface.copy_hudless(&mut encoder, &before);
            interface.encode_ui(&mut encoder, &shown);
            let resource = |texture| wgpu::TextureTransition {
                texture,
                selector: None,
                state: wgpu::TextureUses::RESOURCE,
            };
            encoder.transition_resources(
                std::iter::empty(),
                [resource(interface.hudless().texture()), resource(&ui)].into_iter(),
            );
            queue.submit([encoder.finish()]);
            let error = pollster::block_on(scope.pop());
            assert!(error.is_none(), "{error:?}");
        }
        let mut encoder = device.create_command_encoder(&Default::default());
        encoder.copy_texture_to_buffer(
            ui.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &read,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(W * 4),
                    rows_per_image: Some(H),
                },
            },
            ui.size(),
        );
        queue.submit([encoder.finish()]);
        read.slice(..).map_async(wgpu::MapMode::Read, |r| r.expect("map"));
        device.poll(wgpu::PollType::wait_indefinitely()).expect("poll");
        let bytes = read.slice(..).get_mapped_range().expect("mapped").to_vec();
        for y in 0..H {
            for x in 0..W {
                let at = ((y * W + x) * 4) as usize;
                let got = &bytes[at..at + 4];
                let want = if drew(x, y) { [250, 20, 200, 255] } else { [0, 0, 0, 0] };
                let close = got.iter().zip(want).all(|(g, w)| g.abs_diff(w) <= 1);
                assert!(close, "at {x},{y}: {got:?}, not {want:?}");
            }
        }
    }
}

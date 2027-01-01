//! Frame generation's world labels (avatar name tags, floating texts, the
//! labels of beacons and guides): drawn on the generated frame where that
//! frame has them.
//!
//! Frame generation (FSR's or MetalFX's, frame_gen.rs; DLSS's on Linux,
//! dlss_fg.rs) makes its frame half way between the last real frame and
//! this one (DLSS up to five of them, spread evenly), from the scene before
//! the interface, and the frame shown has the real frame's interface over it
//! (shaders/frame_gen_present.wgsl, shaders/dlss_fg_mix.wgsl). The world
//! labels are drawn with the interface: on the generated frame they stood
//! where the next real frame has them, half a frame ahead of the heads they
//! follow, so they stepped once every two frames shown while the scene
//! moved at each, and every name tag juddered while the camera moved
//! (reported 2026-12-18).
//!
//! So the window's image is copied right after the world labels, before the
//! HUD attachments and the windows (`labelled`). The generated frame is
//! copied (`moved`) and the labels drawn on it again, each moved to where
//! the generated frame has it (label_depth.rs `render_moved`,
//! `render_moved_at`). The frame
//! shown is `moved` under what was drawn after `labelled` (the HUD
//! attachments and the windows), by how much of each pixel that covers
//! (fg_interface.rs), or else the real frame's pixel where it differs from
//! `labelled`: the same present pass, given these two images in the place of
//! the generated frame and the scene before the interface.
//!
//! Frame generation's own: Firestorm, Alchemy and the Second Life viewer
//! have none. Without labels, under a modal's blur (its whole frame is
//! interface), while video memory refuses the copies, or with
//! `AURORA_FG_LABELS=0`, nothing is copied and the frames are shown as
//! before.

use crate::gpu_alloc::Backoff;
use std::time::Instant;

/// `AURORA_FG_LABELS=0` (or `off`): the labels laid over the generated
/// frame where the next real frame has them, as before, for a comparison;
/// unset, they are moved (read once).
pub(crate) fn enabled() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("AURORA_FG_LABELS").map_or(true, |v| !matches!(v.trim().to_ascii_lowercase().as_str(), "0" | "off")))
}

/// The two images, at the window's size and in its format.
struct Images {
    /// The window's image right after the world labels.
    labelled: wgpu::Texture,
    /// Its values as they are, whatever the format's encoding (read by the
    /// present pass beside the real frame's).
    labelled_raw: wgpu::TextureView,
    /// The generated frame with its labels moved.
    moved: wgpu::Texture,
    /// In the window's format: the labels are drawn through it, blended
    /// as on the real frame.
    moved_view: wgpu::TextureView,
    /// Its values as they are: the generated frame is copied in, and the
    /// present pass reads it, through it.
    moved_raw: wgpu::TextureView,
    blit: wgpu::util::TextureBlitter,
}

impl Images {
    fn new(device: &wgpu::Device, size: wgpu::Extent3d, format: wgpu::TextureFormat) -> Images {
        let raw_format = format.remove_srgb_suffix();
        let raw_formats = [raw_format];
        let view_formats: &[wgpu::TextureFormat] = if raw_format == format { &[] } else { &raw_formats };
        let image = |label, usage| {
            device.create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size,
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                // (a copy source for the test modes' files, frame_gen.rs)
                usage: usage | wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_SRC,
                view_formats,
            })
        };
        let raw = |texture: &wgpu::Texture| {
            texture.create_view(&wgpu::TextureViewDescriptor {
                format: Some(raw_format),
                ..Default::default()
            })
        };
        let labelled = image("frame gen labelled", wgpu::TextureUsages::COPY_DST);
        let moved = image("frame gen labels moved", wgpu::TextureUsages::RENDER_ATTACHMENT);
        Images {
            labelled_raw: raw(&labelled),
            labelled,
            moved_view: moved.create_view(&wgpu::TextureViewDescriptor::default()),
            moved_raw: raw(&moved),
            moved,
            blit: wgpu::util::TextureBlitter::new(device, raw_format),
        }
    }

    fn fits(&self, size: wgpu::Extent3d, format: wgpu::TextureFormat) -> bool {
        self.labelled.size() == size && self.labelled.format() == format
    }
}

/// The images, and the frame they hold.
#[derive(Default)]
pub(crate) struct FgLabels {
    images: Option<Images>,
    /// A refusal of the video memory is tried again later; meanwhile the
    /// frames are shown as before.
    backoff: Backoff,
    /// The frame whose window image `labelled` holds.
    captured: Option<u64>,
    /// The frame whose generated frame and labels `moved` holds.
    moved: Option<u64>,
}

impl FgLabels {
    /// Frame `frame`'s window image (`window`), right after its world
    /// labels: kept, the images made first at its size and format. Nothing
    /// while the video memory refuses them (`lost`: the device is lost,
    /// which is not the memory's refusal).
    pub(crate) fn capture(
        &mut self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        window: &wgpu::Texture,
        frame: u64,
        lost: bool,
    ) {
        self.captured = None;
        let (size, format) = (window.size(), window.format());
        if !self.images.as_ref().is_some_and(|images| images.fits(size, format)) {
            self.images = None;
            let now = Instant::now();
            if !self.backoff.ready(now) {
                return;
            }
            let (made, refused) = crate::gpu_alloc::scoped(device, || Images::new(device, size, format));
            if refused {
                if !lost {
                    log::warn!(
                        "frame generation: the video memory refused the copies that move the name tags ({} x {}): they show as before for now",
                        size.width,
                        size.height
                    );
                    self.backoff.failed_try(now);
                }
                return;
            }
            self.backoff.succeeded();
            self.images = Some(made);
        }
        if let Some(images) = &self.images {
            encoder.copy_texture_to_texture(window.as_image_copy(), images.labelled.as_image_copy(), size);
            self.captured = Some(frame);
        }
    }

    /// Whether frame `frame`'s window image was kept.
    pub(crate) fn kept(&self, frame: u64) -> bool {
        self.captured == Some(frame)
    }

    /// Frame `frame`'s generated frame (`generated`, the window's values
    /// as they are, at its size) copied, and its labels drawn on it by
    /// `draw` (into the view it is given, in the window's format; false
    /// when it drew nothing). The commands, to submit after those that make
    /// the generated frame; None when the frame's window image was not
    /// kept, or nothing was drawn: the frame is shown as before.
    pub(crate) fn encode_moved(
        &mut self,
        device: &wgpu::Device,
        frame: u64,
        generated: &wgpu::TextureView,
        draw: impl FnOnce(&mut wgpu::CommandEncoder, &wgpu::TextureView) -> bool,
    ) -> Option<wgpu::CommandBuffer> {
        self.moved = None;
        let images = self.images.as_ref().filter(|_| self.captured == Some(frame))?;
        if generated.texture().size() != images.moved.size() {
            return None;
        }
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("frame gen labels moved"),
        });
        images.blit.copy(device, &mut encoder, generated, &images.moved_raw);
        if !draw(&mut encoder, &images.moved_view) {
            return None;
        }
        self.moved = Some(frame);
        Some(encoder.finish())
    }

    /// For frame `frame`'s present: the generated frame with its labels
    /// moved and the window image after the labels, both as their values
    /// are; None when [`Self::encode_moved`] did not make them.
    pub(crate) fn shown(&self, frame: u64) -> Option<(&wgpu::TextureView, &wgpu::TextureView)> {
        let images = self.images.as_ref().filter(|_| self.moved == Some(frame))?;
        Some((&images.moved_raw, &images.labelled_raw))
    }

    /// Frame generation is off: the images go, their memory the world's.
    pub(crate) fn free(&mut self) {
        if self.images.take().is_some() {
            self.captured = None;
            self.moved = None;
        }
    }
}

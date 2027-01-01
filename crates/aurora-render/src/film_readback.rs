//! The Director's film frames, read back without waiting for the GPU.
//!
//! Aurora's own (the Legacy Viewer records no film). A photo's capture is
//! waited for: the main thread holds its frame until the pixels are back
//! (`CAPTURE_WAIT`). A film asks for a frame every 1 / fps second, or every
//! frame of an offline render: waiting for each would stall the frame loop
//! on the GPU. Here the frame's picture is copied into a readback buffer,
//! its mapping begun after the submit, and the pixels handed back with a
//! later frame's result once the GPU is done (`FrameResult::films`), in the
//! order they were asked. The buffers are kept in a small ring and used
//! again: a film's frames all have one size. A live film's are all made with
//! its first frame, and go once it is over (`FilmReads::let_go`).
//!
//! The main thread bounds the frames in flight (`LIVE_FILM_FRAMES`, the
//! render's own count): a film whose encoder or GPU is behind waits, it does
//! not queue frames.

use crate::readback::readback_size;
use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};
use std::time::Instant;

const MAPPING: u8 = 0;
const MAPPED: u8 = 1;
const FAILED: u8 = 2;

/// Readback buffers kept for the next frames of a film.
const POOL: usize = 4;

/// The frames a live film has on their way at once. One comes back in time
/// for the third frame of the window after its own, so three of them let every
/// frame of the window be one of the film's, and two of them two in three:
/// enough at 24 to 30 frames a second in a window at 60, not at 60. With a
/// single one a film at 24 repeated every sixth picture there.
pub const LIVE_FILM_FRAMES: usize = 3;

/// What a film asks of the renderer for one frame.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FilmRequest {
    /// The caller's number for the frame: its answer carries it.
    pub tag: u64,
    /// `None`: the 3D view of the window's frame, before the interface (a
    /// live film). `Some`: the whole frame drawn offscreen at this size
    /// instead of the window's, never presented (an offline render), with
    /// the HUD attachments or not.
    pub size: Option<(u32, u32)>,
    pub huds: bool,
    /// The first frame of a live film: what an earlier one left waiting is
    /// not its own (packet.rs `FilmImage::begin`).
    pub first: bool,
    /// An offline frame drawn as sub-frames over the time its shutter
    /// stays open (shutter.rs): this one's place among them. Only the last
    /// is read back and answered, with their average.
    pub shutter: Option<Shutter>,
    /// An offline frame: the film's time since the one before it
    /// (`FrameParams::film_dt`). Kept here, as the request waits for a
    /// frame the render thread takes, while the film's clock has gone on.
    pub dt: Option<f32>,
}

/// A sub-frame of an offline film frame (shutter.rs).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Shutter {
    pub index: u32,
    pub count: u32,
}

impl Shutter {
    /// The frame's last sub-frame: it writes their average and is read back.
    pub fn last(&self) -> bool {
        self.index + 1 >= self.count
    }
}

/// A film frame read back: its tag, and its pixels (width, height, RGBA8),
/// `None` when it could not be drawn or read (no swapchain image, a lost
/// device, a full video memory).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FilmFrame {
    pub tag: u64,
    pub pixels: Option<(u32, u32, Vec<u8>)>,
}

/// How the rows of a readback are laid out, and how its texels read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Layout {
    pub width: u32,
    pub height: u32,
    /// Bytes from a row to the next (a multiple of 256).
    pub row: u32,
    /// The texture is BGRA: red and blue swap.
    pub bgra: bool,
    /// Keep the alpha (a cut-out picture); else every pixel is opaque.
    pub cutout: bool,
}

impl Layout {
    pub fn new(width: u32, height: u32, bgra: bool, cutout: bool) -> Layout {
        Layout {
            width,
            height,
            row: (width * 4).div_ceil(256) * 256,
            bgra,
            cutout,
        }
    }

    pub fn bytes(&self) -> u64 {
        readback_size(u64::from(self.row) * u64::from(self.height))
    }

    /// A buffer made for one holds the other.
    fn same_buffer(&self, other: &Layout) -> bool {
        self.row == other.row && self.height == other.height
    }
}

/// The RGBA8 pixels of a mapped readback, without its rows' padding (the
/// same reading as `Backend::read_capture`).
pub(crate) fn decode(view: &[u8], layout: Layout) -> Option<Vec<u8>> {
    let (w, h, row) = (layout.width as usize, layout.height as usize, layout.row as usize);
    if view.len() < row * h.saturating_sub(1) + w * 4 {
        return None;
    }
    let opaque = if layout.cutout { 0 } else { 0xff00_0000 };
    let mut out = vec![0; w * h * 4];
    for (y, to) in out.chunks_exact_mut((w * 4).max(1)).enumerate() {
        let from = view[y * row..y * row + w * 4].as_chunks::<4>().0;
        for (to, px) in to.as_chunks_mut::<4>().0.iter_mut().zip(from) {
            let v = u32::from_le_bytes(*px) | opaque;
            *to = if layout.bgra {
                // (red and blue change places)
                (v & 0xff00_ff00) | ((v >> 16) & 0xff) | ((v & 0xff) << 16)
            } else {
                v
            }
            .to_le_bytes();
        }
    }
    Some(out)
}

struct Pending {
    tag: u64,
    buffer: wgpu::Buffer,
    layout: Layout,
    state: Arc<AtomicU8>,
    /// Its mapping was begun (after the frame's submit).
    mapping: bool,
}

/// The film frames on their way back, and the buffers kept for the next.
#[derive(Default)]
pub(crate) struct FilmReads {
    pending: VecDeque<Pending>,
    pool: Vec<(Layout, wgpu::Buffer)>,
    /// The film frame the frame being drawn carries, until its copy is
    /// encoded (`encode`): a frame that ends before (no swapchain image)
    /// answers it as failed.
    wanted: Option<u64>,
    /// The frame being drawn carries a film frame.
    this_frame: bool,
    answers: Vec<FilmFrame>,
    /// When the buffers made for a live film were last used, by it or by a
    /// render that took them over: they go some time after (`let_go`).
    /// `None`: a render's own, or none.
    live: Option<Instant>,
}

impl FilmReads {
    /// A frame begins: the film frame it carries, if any.
    pub fn begin(&mut self, tag: Option<u64>) {
        if let Some(old) = std::mem::replace(&mut self.wanted, tag) {
            // (a frame that never reached its capture)
            self.answers.push(FilmFrame { tag: old, pixels: None });
        }
        self.this_frame = tag.is_some();
    }

    /// The frame ends, however (`Backend::result`): whether it carried a
    /// film frame; one it did not copy is answered as failed.
    pub fn end_frame(&mut self) -> bool {
        let carried = self.this_frame;
        self.begin(None);
        carried
    }

    /// The frame being drawn carries a film frame (it is drawn offscreen
    /// at the film's size when that was asked).
    pub fn carried(&self) -> bool {
        self.wanted.is_some()
    }

    /// How many buffers a frame of `layout` makes when none is kept for it,
    /// one of them its own: all of a live film's with its first frame, so
    /// that no later one stops to make one.
    fn to_make(&self, layout: Layout, live: bool) -> usize {
        if live && !self.pending.iter().any(|p| p.layout.same_buffer(&layout)) {
            LIVE_FILM_FRAMES
        } else {
            1
        }
    }

    /// A frame uses the buffers, one of the live film (`live`) or of a
    /// render. A render of the same size begun right after a live film takes
    /// its buffers over, and they still go once it is over.
    fn used(&mut self, live: bool, now: Instant) {
        self.live = (live || self.live.is_some()).then_some(now);
    }

    /// Copy `texture` (the frame's picture) into a readback buffer; its
    /// mapping begins with `map`, after the frame's submit. `live`: a frame
    /// of the live film, not of a render.
    pub fn encode(
        &mut self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        texture: &wgpu::Texture,
        bgra: bool,
        cutout: bool,
        live: bool,
    ) {
        let Some(tag) = self.wanted.take() else {
            return;
        };
        self.used(live, Instant::now());
        let layout = Layout::new(texture.width(), texture.height(), bgra, cutout);
        let make = || {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("film frame"),
                size: readback_size(layout.bytes()),
                usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                mapped_at_creation: false,
            })
        };
        let buffer = match self.pool.iter().position(|(l, _)| l.same_buffer(&layout)) {
            Some(kept) => self.pool.swap_remove(kept).1,
            None => {
                for _ in 1..self.to_make(layout, live) {
                    self.pool.push((layout, make()));
                }
                make()
            }
        };
        encoder.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(layout.row),
                    rows_per_image: Some(layout.height),
                },
            },
            wgpu::Extent3d {
                width: layout.width,
                height: layout.height,
                depth_or_array_layers: 1,
            },
        );
        self.pending.push_back(Pending {
            tag,
            buffer,
            layout,
            state: Arc::new(AtomicU8::new(MAPPING)),
            mapping: false,
        });
    }

    /// After the frame's submit: the mappings of the copies it carried
    /// begin (a buffer cannot be submitted while a mapping is pending).
    pub fn map(&mut self) {
        for p in self.pending.iter_mut().filter(|p| !p.mapping) {
            p.mapping = true;
            let done = p.state.clone();
            p.buffer.map_async(wgpu::MapMode::Read, .., move |result| {
                done.store(if result.is_ok() { MAPPED } else { FAILED }, Ordering::Release);
            });
        }
    }

    /// How many copies are on their way.
    pub fn on_their_way(&self) -> usize {
        self.pending.len()
    }

    /// Some readback is on its way: the device is to be polled.
    pub fn busy(&self) -> bool {
        self.pending.iter().any(|p| p.mapping)
    }

    /// The frames whose pixels are back, in the order they were asked
    /// (and those that failed). Never waits.
    pub fn answers(&mut self) -> Vec<FilmFrame> {
        while let Some(front) = self.pending.front() {
            if !front.mapping {
                break;
            }
            match front.state.load(Ordering::Acquire) {
                MAPPED => {
                    let Some(p) = self.pending.pop_front() else {
                        break;
                    };
                    let pixels = p
                        .buffer
                        .get_mapped_range(..)
                        .ok()
                        .and_then(|view| decode(&view, p.layout))
                        .map(|rgba| (p.layout.width, p.layout.height, rgba));
                    p.buffer.unmap();
                    if pixels.is_some() {
                        // the next frame of the film takes it again
                        self.pool.retain(|(l, _)| l.same_buffer(&p.layout));
                        if self.pool.len() < POOL {
                            self.pool.push((p.layout, p.buffer));
                        }
                    }
                    self.answers.push(FilmFrame { tag: p.tag, pixels });
                }
                FAILED => {
                    if let Some(p) = self.pending.pop_front() {
                        self.answers.push(FilmFrame { tag: p.tag, pixels: None });
                    }
                }
                _ => break,
            }
        }
        std::mem::take(&mut self.answers)
    }

    /// Each frame: the buffers go once the live film is over, none of its
    /// frames asked for a while (`packet::film_image_goes`).
    pub fn let_go(&mut self) {
        if self.pending.is_empty() && self.live.is_some_and(|last| crate::packet::film_image_goes(false, last.elapsed())) {
            self.live = None;
            self.pool.clear();
        }
    }
}

/// An overlay's rectangle (`OverlayEffect::texture`'s `y`, `z` and `w`): its
/// corners in the frame, 0 to 1 from the top left, as 16-bit fractions; `w`
/// is 1 for a rectangle, 0 for the whole frame (RLVa's overlays).
pub fn overlay_rect(min: [f32; 2], max: [f32; 2]) -> [u32; 3] {
    let unorm = |v: f32| (v.clamp(0.0, 1.0) * 65535.0).round() as u32;
    [unorm(min[0]) | (unorm(min[1]) << 16), unorm(max[0]) | (unorm(max[1]) << 16), 1]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_readback_is_read_without_its_rows_padding() {
        // 3 x 2 pixels: rows of 12 bytes padded to 256
        let layout = Layout::new(3, 2, true, false);
        assert_eq!(layout.row, 256);
        assert!(layout.bytes() >= 512);
        let mut view = vec![0u8; 512];
        for y in 0..2 {
            for x in 0..3 {
                let at = y * 256 + x * 4;
                view[at..at + 4].copy_from_slice(&[10 + x as u8, 20, 30 + y as u8, 7]);
            }
        }
        let rgba = decode(&view, layout).expect("pixels");
        assert_eq!(rgba.len(), 3 * 2 * 4);
        // BGRA to RGBA, opaque
        assert_eq!(&rgba[..4], &[30, 20, 10, 255]);
        assert_eq!(&rgba[20..24], &[31, 20, 12, 255]);
        // a cut-out keeps its alpha, an RGBA texture its order
        let keep = decode(&view, Layout::new(3, 2, false, true)).expect("pixels");
        assert_eq!(&keep[..4], &[10, 20, 30, 7]);
        // a view too short is no picture
        assert_eq!(decode(&view[..267], layout), None);
        assert!(decode(&view[..268], layout).is_some(), "the last row needs no padding");
    }

    #[test]
    fn a_frame_that_never_reached_its_capture_is_answered_as_failed() {
        let mut reads = FilmReads::default();
        reads.begin(Some(4));
        assert!(reads.carried());
        // the frame ends before its capture (no swapchain image)
        assert!(reads.end_frame());
        assert!(!reads.carried());
        assert!(!reads.end_frame());
        assert_eq!(reads.answers(), [FilmFrame { tag: 4, pixels: None }]);
        assert!(reads.answers().is_empty());
        assert!(!reads.busy());
    }

    #[test]
    fn a_failed_frame_does_not_wait_for_the_one_before_it() {
        // two frames of a live film: neither reached its capture
        let mut reads = FilmReads::default();
        reads.begin(Some(1));
        reads.begin(Some(2));
        reads.end_frame();
        let tags: Vec<u64> = reads.answers().iter().map(|f| f.tag).collect();
        assert_eq!(tags, [1, 2]);
        // (a render keeps its own number of buffers)
        let layout = Layout::new(3, 2, false, false);
        assert_eq!((reads.to_make(layout, true), reads.to_make(layout, false)), (LIVE_FILM_FRAMES, 1));
    }

    #[test]
    fn a_live_films_buffers_still_go_after_a_render_took_them_over() {
        let mut reads = FilmReads::default();
        let t0 = Instant::now();
        let later = t0 + std::time::Duration::from_secs(1);
        reads.used(false, t0);
        assert_eq!(reads.live, None, "a render's own stay, as before");
        reads.used(true, t0);
        reads.used(false, later);
        assert_eq!(reads.live, Some(later));
    }

    /// The live film's buffers: all made with its first frame, its frames on
    /// their way at once and answered in their order, and none left once it is
    /// over.
    #[test]
    #[ignore]
    fn a_live_films_buffers_are_made_with_its_first_frame_and_go_after_it() {
        let _gpu = crate::test_gpu::lock();
        let instance = wgpu::Instance::default();
        let Ok(adapter) = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default())) else {
            eprintln!("no GPU adapter: skipped");
            return;
        };
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default())).expect("GPU device");
        let picture = |color: f64| {
            let texture = device.create_texture(&wgpu::TextureDescriptor {
                label: None,
                size: wgpu::Extent3d {
                    width: 5,
                    height: 3,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba8Unorm,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
                view_formats: &[],
            });
            let view = texture.create_view(&Default::default());
            let mut encoder = device.create_command_encoder(&Default::default());
            encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    resolve_target: None,
                    depth_slice: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color {
                            r: color,
                            g: 0.0,
                            b: 0.0,
                            a: 1.0,
                        }),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                ..Default::default()
            });
            (texture, encoder)
        };
        let mut reads = FilmReads::default();
        let film_frame = |reads: &mut FilmReads, tag: u64, color: f64| {
            let (texture, mut encoder) = picture(color);
            reads.begin(Some(tag));
            reads.encode(&device, &mut encoder, &texture, false, false, true);
            queue.submit([encoder.finish()]);
            reads.map();
            reads.end_frame();
        };
        film_frame(&mut reads, 1, 1.0);
        assert_eq!((reads.pending.len(), reads.pool.len()), (1, 2), "the others are there already");
        film_frame(&mut reads, 2, 0.0);
        film_frame(&mut reads, 3, 1.0);
        assert_eq!((reads.pending.len(), reads.pool.len()), (3, 0), "no other was made");
        device.poll(wgpu::PollType::wait_indefinitely()).expect("poll");
        let films = reads.answers();
        let red: Vec<(u64, u8)> = films.iter().map(|f| (f.tag, f.pixels.as_ref().expect("pixels").2[0])).collect();
        assert_eq!(red, [(1, 255), (2, 0), (3, 255)]);
        assert_eq!(reads.pool.len(), LIVE_FILM_FRAMES);
        // between two frames of the film they stay; once it is over they go
        reads.let_go();
        assert_eq!(reads.pool.len(), LIVE_FILM_FRAMES);
        reads.live = Instant::now().checked_sub(std::time::Duration::from_secs(3));
        reads.let_go();
        assert!(reads.pool.is_empty());
    }

    #[test]
    fn an_overlay_rectangle_packs_its_corners() {
        let [a, b, flag] = overlay_rect([0.0, 0.5], [1.0, 2.0]);
        assert_eq!(flag, 1);
        assert_eq!(a & 0xffff, 0);
        assert_eq!(a >> 16, 32768);
        // (clamped to the frame)
        assert_eq!(b, 65535 | (65535 << 16));
    }
}

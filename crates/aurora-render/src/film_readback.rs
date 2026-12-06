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
//! again: a film's frames all have one size.
//!
//! The main thread bounds the frames in flight (`Renderer::films_in_flight`):
//! a film whose encoder or GPU is behind waits, it does not queue frames.

use crate::readback::readback_size;
use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};

const MAPPING: u8 = 0;
const MAPPED: u8 = 1;
const FAILED: u8 = 2;

/// Readback buffers kept for the next frames of a film.
const POOL: usize = 4;

/// Optional GPU-side crop and downscale for a live film frame.
///
/// When present, the renderer crops `crop` (`[x, y, width, height]` in source
/// pixels) and, if `output != (crop[2], crop[3])`, bilinearly scales it on the
/// GPU into `output` (`(width, height)`) before reading back to CPU memory.
/// This dramatically reduces PCIe readback bandwidth on 4K/8K viewports.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FilmTarget {
    /// Source rectangle `[x, y, width, height]` in pixels.
    pub crop: [u32; 4],
    /// Output dimensions `(width, height)` in pixels.
    pub output: (u32, u32),
}

/// What a film asks of the renderer for one frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FilmRequest {
    /// The caller's number for the frame: its answer carries it.
    pub tag: u64,
    /// `None`: the 3D view of the window's frame, before the interface (a
    /// live film). `Some`: the whole frame drawn offscreen at this size
    /// instead of the window's, never presented (an offline render), with
    /// the HUD attachments or not.
    pub size: Option<(u32, u32)>,
    pub huds: bool,
    /// An offline frame drawn as sub-frames over the time its shutter
    /// stays open (shutter.rs): this one's place among them. Only the last
    /// is read back and answered, with their average.
    pub shutter: Option<Shutter>,
    /// Optional GPU-side crop and downscale for live capture.
    pub target: Option<FilmTarget>,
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
}

/// The RGBA8 pixels of a mapped readback, without its rows' padding (the
/// same reading as `Backend::read_capture`).
///
/// Copies rows contiguously out of mapped GPU memory first (avoiding slow
/// per-pixel reads from write-combined memory on 4K/8K captures), then runs
/// an in-place, auto-vectorisable BGRA/alpha pass in cached RAM only if needed.
pub(crate) fn decode(view: &[u8], layout: Layout) -> Option<Vec<u8>> {
    let (w, h, row) = (layout.width as usize, layout.height as usize, layout.row as usize);
    let row_bytes = w.checked_mul(4)?;
    let total = row_bytes.checked_mul(h)?;
    if h > 0 && view.len() < row * (h - 1) + row_bytes {
        return None;
    }
    let mut out = vec![0u8; total];
    if row == row_bytes {
        out.copy_from_slice(&view[..total]);
    } else {
        for (y, dst) in out.chunks_exact_mut(row_bytes).enumerate() {
            let src_start = y * row;
            dst.copy_from_slice(&view[src_start..src_start + row_bytes]);
        }
    }
    match (layout.bgra, layout.cutout) {
        (false, true) => {}
        (false, false) => {
            for px in out.as_chunks_mut::<4>().0 {
                px[3] = 255;
            }
        }
        (true, true) => {
            for px in out.as_chunks_mut::<4>().0 {
                px.swap(0, 2);
            }
        }
        (true, false) => {
            for px in out.as_chunks_mut::<4>().0 {
                px.swap(0, 2);
                px[3] = 255;
            }
        }
    }
    Some(out)
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct BlitParams {
    uv_rect: [f32; 4],
    opaque: f32,
    _pad: [f32; 3],
}

/// Cached GPU resources for cropping and bilinearly downscaling a frame before
/// CPU readback (`shaders/film_blit.wgsl`).
struct FilmBlit {
    bind_group_layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    params: wgpu::Buffer,
    pipeline_unorm: wgpu::RenderPipeline,
    pipeline_srgb: wgpu::RenderPipeline,
    /// Offscreen RGBA8 destination texture of the last scaled output size.
    dst: Option<(u32, u32, bool, wgpu::Texture, wgpu::TextureView)>,
    /// Intermediate `TEXTURE_BINDING` copy used only when the source swapchain
    /// texture does not advertise `TEXTURE_BINDING`.
    src_copy: Option<(u32, u32, wgpu::TextureFormat, wgpu::Texture, wgpu::TextureView)>,
}

impl FilmBlit {
    fn new(device: &wgpu::Device) -> FilmBlit {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("film blit shader"),
            source: wgpu::ShaderSource::Wgsl(include_str!("shaders/film_blit.wgsl").into()),
        });
        let bind_group_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("film blit bgl"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("film blit layout"),
            bind_group_layouts: &[Some(&bind_group_layout)],
            immediate_size: 0,
        });
        let make_pipeline = |format: wgpu::TextureFormat| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("film blit pipeline"),
                layout: Some(&pipeline_layout),
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: Some("vs_main"),
                    buffers: &[],
                    compilation_options: Default::default(),
                },
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some("fs_main"),
                    targets: &[Some(wgpu::ColorTargetState {
                        format,
                        blend: None,
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                    compilation_options: Default::default(),
                }),
                primitive: wgpu::PrimitiveState::default(),
                depth_stencil: None,
                multisample: wgpu::MultisampleState::default(),
                multiview_mask: None,
                cache: None,
            })
        };
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("film blit sampler"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let params = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("film blit params"),
            size: std::mem::size_of::<BlitParams>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        FilmBlit {
            bind_group_layout,
            sampler,
            params,
            pipeline_unorm: make_pipeline(wgpu::TextureFormat::Rgba8Unorm),
            pipeline_srgb: make_pipeline(wgpu::TextureFormat::Rgba8UnormSrgb),
            dst: None,
            src_copy: None,
        }
    }

    /// Crop `crop` (`[x, y, w, h]`) from `texture` and bilinearly scale it into
    /// a cached RGBA8 texture of `output` (`(w, h)`). Returns the output texture.
    #[allow(clippy::too_many_arguments)]
    fn run(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        texture: &wgpu::Texture,
        crop: [u32; 4],
        output: (u32, u32),
        cutout: bool,
    ) -> &wgpu::Texture {
        let srgb = texture.format().is_srgb();
        let dst_format = if srgb {
            wgpu::TextureFormat::Rgba8UnormSrgb
        } else {
            wgpu::TextureFormat::Rgba8Unorm
        };
        let need_dst = self
            .dst
            .as_ref()
            .is_none_or(|(w, h, s, _, _)| *w != output.0 || *h != output.1 || *s != srgb);
        if need_dst {
            let tex = device.create_texture(&wgpu::TextureDescriptor {
                label: Some("film blit target"),
                size: wgpu::Extent3d {
                    width: output.0,
                    height: output.1,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: dst_format,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
                view_formats: &[],
            });
            let view = tex.create_view(&Default::default());
            self.dst = Some((output.0, output.1, srgb, tex, view));
        }

        let (src_view, uv_rect) = if texture.usage().contains(wgpu::TextureUsages::TEXTURE_BINDING) {
            let tw = texture.width().max(1) as f32;
            let th = texture.height().max(1) as f32;
            (
                texture.create_view(&Default::default()),
                [crop[0] as f32 / tw, crop[1] as f32 / th, crop[2] as f32 / tw, crop[3] as f32 / th],
            )
        } else {
            let fmt = texture.format();
            let need_src = self
                .src_copy
                .as_ref()
                .is_none_or(|(w, h, f, _, _)| *w != crop[2] || *h != crop[3] || *f != fmt);
            if need_src {
                let tex = device.create_texture(&wgpu::TextureDescriptor {
                    label: Some("film blit src copy"),
                    size: wgpu::Extent3d {
                        width: crop[2],
                        height: crop[3],
                        depth_or_array_layers: 1,
                    },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: fmt,
                    usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                    view_formats: &[],
                });
                let view = tex.create_view(&Default::default());
                self.src_copy = Some((crop[2], crop[3], fmt, tex, view));
            }
            let (_, _, _, src_tex, src_view) = self.src_copy.as_ref().expect("created above");
            encoder.copy_texture_to_texture(
                wgpu::TexelCopyTextureInfo {
                    texture,
                    mip_level: 0,
                    origin: wgpu::Origin3d {
                        x: crop[0],
                        y: crop[1],
                        z: 0,
                    },
                    aspect: wgpu::TextureAspect::All,
                },
                wgpu::TexelCopyTextureInfo {
                    texture: src_tex,
                    mip_level: 0,
                    origin: wgpu::Origin3d::ZERO,
                    aspect: wgpu::TextureAspect::All,
                },
                wgpu::Extent3d {
                    width: crop[2],
                    height: crop[3],
                    depth_or_array_layers: 1,
                },
            );
            (src_view.clone(), [0.0, 0.0, 1.0, 1.0])
        };

        let params = BlitParams {
            uv_rect,
            opaque: if cutout { 0.0 } else { 1.0 },
            _pad: [0.0; 3],
        };
        queue.write_buffer(&self.params, 0, bytemuck::bytes_of(&params));

        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("film blit bg"),
            layout: &self.bind_group_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&src_view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&self.sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: self.params.as_entire_binding(),
                },
            ],
        });

        let (_, _, _, dst_tex, dst_view) = self.dst.as_ref().expect("created above");
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("film blit"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: dst_view,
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
        pass.set_pipeline(if srgb { &self.pipeline_srgb } else { &self.pipeline_unorm });
        pass.set_bind_group(0, &bind_group, &[]);
        pass.draw(0..3, 0..1);
        drop(pass);
        dst_tex
    }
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
    blit: Option<FilmBlit>,
    /// The film frame the frame being drawn carries, until its copy is
    /// encoded (`encode`): a frame that ends before (no swapchain image)
    /// answers it as failed.
    wanted: Option<u64>,
    /// The frame being drawn carries a film frame.
    this_frame: bool,
    answers: Vec<FilmFrame>,
}

/// Clamp `crop` (`[x, y, w, h]`) into a texture of `(tw, th)`.
pub(crate) fn clamp_crop(crop: [u32; 4], tw: u32, th: u32) -> [u32; 4] {
    let x = crop[0].min(tw.saturating_sub(1));
    let y = crop[1].min(th.saturating_sub(1));
    let w = crop[2].clamp(1, tw.saturating_sub(x).max(1));
    let h = crop[3].clamp(1, th.saturating_sub(y).max(1));
    [x, y, w, h]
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

    /// Copy `texture` (the frame's picture) into a readback buffer; its
    /// mapping begins with `map`, after the frame's submit. When `target` is
    /// `Some`, crops and optionally downscales on the GPU first.
    #[allow(clippy::too_many_arguments)]
    pub fn encode(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        texture: &wgpu::Texture,
        bgra: bool,
        cutout: bool,
        target: Option<FilmTarget>,
    ) {
        let Some(tag) = self.wanted.take() else {
            return;
        };
        let (src_tex, origin, layout) = match target {
            Some(t) if t.output.0 > 0 && t.output.1 > 0 && t.crop[2] > 0 && t.crop[3] > 0 => {
                let crop = clamp_crop(t.crop, texture.width(), texture.height());
                if t.output == (crop[2], crop[3]) {
                    // Crop-only: copy the exact sub-rectangle directly with no extra GPU pass.
                    (
                        texture,
                        wgpu::Origin3d {
                            x: crop[0],
                            y: crop[1],
                            z: 0,
                        },
                        Layout::new(crop[2], crop[3], bgra, cutout),
                    )
                } else {
                    // Crop + bilinear downscale on the GPU into Rgba8 (alpha already finalised).
                    let blit = self.blit.get_or_insert_with(|| FilmBlit::new(device));
                    let scaled = blit.run(device, queue, encoder, texture, crop, t.output, cutout);
                    (scaled, wgpu::Origin3d::ZERO, Layout::new(t.output.0, t.output.1, false, true))
                }
            }
            _ => (
                texture,
                wgpu::Origin3d::ZERO,
                Layout::new(texture.width(), texture.height(), bgra, cutout),
            ),
        };
        let kept = self.pool.iter().position(|(l, _)| l.row == layout.row && l.height == layout.height);
        let buffer = match kept {
            Some(i) => self.pool.swap_remove(i).1,
            None => device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("film frame"),
                size: readback_size(layout.bytes()),
                usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                mapped_at_creation: false,
            }),
        };
        encoder.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture: src_tex,
                mip_level: 0,
                origin,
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
                        self.pool.retain(|(l, _)| l.row == p.layout.row && l.height == p.layout.height);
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
    fn an_overlay_rectangle_packs_its_corners() {
        let [a, b, flag] = overlay_rect([0.0, 0.5], [1.0, 2.0]);
        assert_eq!(flag, 1);
        assert_eq!(a & 0xffff, 0);
        assert_eq!(a >> 16, 32768);
        // (clamped to the frame)
        assert_eq!(b, 65535 | (65535 << 16));
    }

    #[test]
    fn film_blit_wgsl_parses_and_validates_with_naga() {
        let src = include_str!("shaders/film_blit.wgsl");
        let module = naga::front::wgsl::parse_str(src).expect("film_blit.wgsl parses");
        let mut validator = naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::all());
        validator.validate(&module).expect("film_blit.wgsl validates");
    }

    #[test]
    fn decode_handles_all_four_channel_modes_and_unpadded_fast_path() {
        // Width 64 -> row_bytes = 256 == row (hits the single-memcpy fast path)
        let w = 64u32;
        let h = 2u32;
        let mut src = vec![0u8; (w * h * 4) as usize];
        for i in 0..(w * h) as usize {
            src[i * 4..i * 4 + 4].copy_from_slice(&[10, 20, 30, 40]);
        }
        // RGBA + cutout (zero swizzle)
        let a = decode(&src, Layout::new(w, h, false, true)).unwrap();
        assert_eq!(&a[..4], &[10, 20, 30, 40]);
        // RGBA + opaque
        let b = decode(&src, Layout::new(w, h, false, false)).unwrap();
        assert_eq!(&b[..4], &[10, 20, 30, 255]);
        // BGRA + cutout
        let c = decode(&src, Layout::new(w, h, true, true)).unwrap();
        assert_eq!(&c[..4], &[30, 20, 10, 40]);
        // BGRA + opaque
        let d = decode(&src, Layout::new(w, h, true, false)).unwrap();
        assert_eq!(&d[..4], &[30, 20, 10, 255]);
        assert_eq!(d.len(), (w * h * 4) as usize);
    }

    #[test]
    fn clamp_crop_bounds_out_of_range_rectangles() {
        assert_eq!(clamp_crop([0, 0, 1920, 1080], 1920, 1080), [0, 0, 1920, 1080]);
        assert_eq!(clamp_crop([100, 50, 5000, 5000], 1920, 1080), [100, 50, 1820, 1030]);
        assert_eq!(clamp_crop([9999, 9999, 100, 100], 1920, 1080), [1919, 1079, 1, 1]);
    }
}

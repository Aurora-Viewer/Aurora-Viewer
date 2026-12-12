//! The interface's textures (egui's font atlas, its images), sent to the
//! GPU through egui-wgpu so that a full video memory cannot void every
//! frame after it (#5550).
//!
//! egui-wgpu makes the texture of a whole image with `create_texture` and
//! keeps whatever comes back. A texture the memory refused comes back
//! invalid, and so does the bind group made from it: every later frame that
//! draws with it is refused, once at `CommandEncoder::finish` and again at
//! `Queue::submit` ("BindGroup with 'egui_texid_Managed(0)' label is
//! invalid"), and the window keeps its last picture for good. The crash
//! reports of that freeze show one refused `create_texture`, its view and
//! its bind group, then thousands of refused submits. The font atlas is
//! drawn by every frame, and egui sends it whole only when it grows: the
//! glyphs after that come as writes into the refused texture.
//!
//! [`UiTextures::apply`] makes a whole image inside error scopes
//! ([`gpu_alloc::try_made`]). A refused one is replaced by one transparent
//! texel, so the frames stay valid and draw nothing of it, and its image is
//! kept here: what egui writes into it meanwhile is written into that copy.
//! One the memory refused is tried again after [`Backoff`]'s wait; one the
//! device can never take as it is (wider than it allows) waits for egui to
//! send it whole again, as retrying would not cure it (#3751).

use crate::gpu_alloc::{self, Backoff, MadeRefused};
use egui::epaint::{ClippedPrimitive, ImageData, ImageDelta, Primitive};
use egui::{Color32, ColorImage, TextureId, TextureOptions, TexturesDelta};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Instant;

/// The interface's textures video memory refused, until they are made.
#[derive(Default)]
pub struct UiTextures {
    refused: HashMap<TextureId, Refused>,
}

/// A whole image the device refused, with what egui wrote into it since
/// (shared with egui's delta until a write needs its own copy).
struct Refused {
    image: Arc<ColorImage>,
    options: TextureOptions,
    /// When to try again; `None` when only a new whole image can be made.
    backoff: Option<Backoff>,
}

impl UiTextures {
    /// Sends a frame's texture changes to `egui`, then tries again the
    /// images the memory refused whose wait is over.
    pub fn apply(
        &mut self,
        egui: &mut egui_wgpu::Renderer,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        delta: &TexturesDelta,
        now: Instant,
    ) {
        let mut notes = Notes::default();
        for (id, deltas) in &delta.set {
            for image_delta in deltas {
                self.set(egui, device, queue, *id, image_delta, now, &mut notes);
            }
        }
        for id in &delta.free {
            self.refused.remove(id);
            egui.free_texture(id);
        }
        self.refused.retain(|id, refused| {
            let Some(backoff) = refused.backoff.as_mut().filter(|b| b.ready(now)) else {
                return true;
            };
            let image_delta = ImageDelta::full(refused.image.clone(), refused.options);
            match make_whole(egui, device, queue, *id, &image_delta) {
                Ok(()) => {
                    notes.made(*id);
                    false
                }
                Err(e) => {
                    if e.memory {
                        backoff.failed(now);
                    } else {
                        refused.backoff = None;
                    }
                    true
                }
            }
        });
        notes.finish();
    }

    fn set(
        &mut self,
        egui: &mut egui_wgpu::Renderer,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        id: TextureId,
        image_delta: &ImageDelta,
        now: Instant,
        notes: &mut Notes,
    ) {
        let ImageData::Color(image) = &image_delta.image;
        // refused before: its warning was given then
        let mut warned = false;
        if let Some(refused) = self.refused.get_mut(&id) {
            match image_delta.pos {
                // a new whole image the device may take: tried now, unless
                // the memory refused the last one and its wait is not over
                None if refused.backoff.is_none() => {
                    self.refused.remove(&id);
                    warned = true;
                }
                None => {
                    refused.image = image.clone();
                    refused.options = image_delta.options;
                    return;
                }
                Some(pos) => {
                    patch(Arc::make_mut(&mut refused.image), pos, image);
                    refused.options = image_delta.options;
                    return;
                }
            }
        }
        if image_delta.pos.is_some() {
            egui.update_texture(device, queue, id, image_delta);
            return;
        }
        let made = make_whole(egui, device, queue, id, image_delta);
        if made.is_ok() && warned {
            notes.made(id);
        }
        if let Err(e) = made {
            let [w, h] = image.size;
            let backoff = e.memory.then(|| {
                let mut backoff = Backoff::default();
                backoff.failed(now);
                backoff
            });
            if !warned {
                notes.refused(id, [w, h], &e);
            }
            self.refused.insert(
                id,
                Refused {
                    image: image.clone(),
                    options: image_delta.options,
                    backoff,
                },
            );
        }
    }
}

/// The log lines of one [`UiTextures::apply`]: each texture is named once
/// when it is refused and once when it is made again, but a full memory
/// refuses every image of a frame at once (a window of thumbnails is
/// hundreds), so past [`Notes::NAMED`] of either the rest are counted in
/// one line.
#[derive(Default)]
struct Notes {
    refused: usize,
    made: usize,
}

impl Notes {
    const NAMED: usize = 3;

    fn refused(&mut self, id: TextureId, [w, h]: [usize; 2], e: &MadeRefused) {
        self.refused += 1;
        if self.refused <= Self::NAMED {
            let until = if e.memory {
                "until memory frees up"
            } else {
                "until it is sent again"
            };
            log::warn!("interface texture {id:?} ({w}x{h}): {}, drawn without it {until}", e.reason);
        }
    }

    fn made(&mut self, id: TextureId) {
        self.made += 1;
        if self.made <= Self::NAMED {
            log::info!("interface texture {id:?}: made again");
        }
    }

    fn finish(&self) {
        if self.refused > Self::NAMED {
            log::warn!(
                "{} more interface textures refused in the same frame, drawn without them",
                self.refused - Self::NAMED
            );
        }
        if self.made > Self::NAMED {
            log::info!("{} more interface textures made again", self.made - Self::NAMED);
        }
    }
}

impl UiTextures {
    /// Leaves out of the draw the meshes of a texture egui-wgpu does not
    /// hold (its stand-in was refused too, [`make_whole`]): egui-wgpu, and
    /// `label_depth` for the world's labels, would skip each one with a
    /// warning, for every mesh of every frame, and the font atlas draws
    /// nearly all of them. Each becomes an empty mesh with an empty clip,
    /// which keeps its place in the frame and only advances egui-wgpu's
    /// buffers (as `ui_glass::skip` does). Right after the tessellation,
    /// before anything takes meshes out of the frame.
    pub fn skip_missing(&self, egui: &egui_wgpu::Renderer, primitives: &mut [ClippedPrimitive]) {
        if self.refused.is_empty() {
            return;
        }
        for p in primitives {
            if let Primitive::Mesh(mesh) = &p.primitive
                && self.refused.contains_key(&mesh.texture_id)
                && egui.texture(&mesh.texture_id).is_none()
            {
                p.primitive = Primitive::Mesh(egui::Mesh::default());
                p.clip_rect = egui::Rect::NOTHING;
            }
        }
    }
}

/// egui-wgpu's texture of a whole image, or why it was refused. A refused
/// one leaves `id` a transparent texel, which every frame can draw; if even
/// that is refused, `id` leaves egui-wgpu, and what draws with it is left
/// out ([`UiTextures::skip_missing`]) rather than voiding the frame.
fn make_whole(
    egui: &mut egui_wgpu::Renderer,
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    id: TextureId,
    image_delta: &ImageDelta,
) -> Result<(), MadeRefused> {
    let [w, h] = image_delta.image.size();
    let bytes = w as u64 * h as u64 * 4;
    gpu_alloc::try_made(device, bytes, || egui.update_texture(device, queue, id, image_delta)).inspect_err(|_| {
        let blank = ImageDelta::full(ColorImage::filled([1, 1], Color32::TRANSPARENT), image_delta.options);
        if gpu_alloc::try_made(device, 4, || egui.update_texture(device, queue, id, &blank)).is_err() {
            egui.free_texture(&id);
        }
    })
}

/// `part` written into `image` at `pos`; what falls outside it is left out
/// (egui never sends it: epaint checks the bounds).
fn patch(image: &mut ColorImage, [x, y]: [usize; 2], part: &ColorImage) {
    let [w, h] = image.size;
    if x >= w {
        return;
    }
    let n = part.size[0].min(w - x);
    for row in 0..part.size[1].min(h.saturating_sub(y)) {
        let to = (y + row) * w + x;
        let from = row * part.size[0];
        image.pixels[to..to + n].copy_from_slice(&part.pixels[from..from + n]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::epaint::{ClippedPrimitive, Primitive};
    use egui::{Mesh, Pos2, Rect, pos2, vec2};
    use std::sync::Mutex;
    use std::time::Duration;

    #[test]
    fn a_patch_is_written_where_egui_writes_it() {
        let mut image = ColorImage::filled([4, 3], Color32::BLACK);
        patch(&mut image, [1, 1], &ColorImage::filled([2, 1], Color32::RED));
        let red: Vec<usize> = (0..12).filter(|&i| image.pixels[i] == Color32::RED).collect();
        assert_eq!(red, [5, 6]);
        // past the right and bottom edges: the part inside only
        patch(&mut image, [3, 2], &ColorImage::filled([2, 2], Color32::WHITE));
        assert_eq!(image.pixels.iter().filter(|&&c| c == Color32::WHITE).count(), 1);
        assert_eq!(image.pixels[11], Color32::WHITE);
        patch(&mut image, [4, 0], &ColorImage::filled([1, 1], Color32::BLUE));
        patch(&mut image, [0, 3], &ColorImage::filled([1, 1], Color32::BLUE));
        assert!(!image.pixels.contains(&Color32::BLUE));
    }

    /// One frame that draws a square with `id`, submitted.
    fn frame(device: &wgpu::Device, queue: &wgpu::Queue, egui: &mut egui_wgpu::Renderer, id: TextureId) {
        let mut mesh = Mesh::with_texture(id);
        mesh.add_rect_with_uv(
            Rect::from_min_size(pos2(4.0, 4.0), vec2(20.0, 20.0)),
            Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
            Color32::WHITE,
        );
        let primitives = [ClippedPrimitive {
            clip_rect: Rect::from_min_size(Pos2::ZERO, vec2(32.0, 32.0)),
            primitive: Primitive::Mesh(mesh),
        }];
        let target = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("ui textures test"),
            size: wgpu::Extent3d {
                width: 32,
                height: 32,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
        });
        let view = target.create_view(&Default::default());
        let sd = egui_wgpu::ScreenDescriptor {
            size_in_pixels: [32, 32],
            pixels_per_point: 1.0,
        };
        let mut encoder = device.create_command_encoder(&Default::default());
        let mut cmds = egui.update_buffers(device, queue, &mut encoder, &primitives, &sd);
        {
            let mut pass = encoder
                .begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("ui textures test"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &view,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    ..Default::default()
                })
                .forget_lifetime();
            egui.render(&mut pass, &primitives, &sd);
        }
        cmds.push(encoder.finish());
        queue.submit(cmds);
        let _ = device.poll(wgpu::PollType::wait_indefinitely());
    }

    /// A whole image the device refuses (wider than it allows: the invalid
    /// texture a full memory leaves, without filling the card).
    fn refused_image(device: &wgpu::Device) -> ImageDelta {
        let too_wide = device.limits().max_texture_dimension_2d as usize + 1;
        ImageDelta::full(ColorImage::filled([too_wide, 1], Color32::WHITE), TextureOptions::default())
    }

    fn glyph() -> ImageDelta {
        ImageDelta::partial([0, 0], ColorImage::filled([1, 1], Color32::RED), TextureOptions::default())
    }

    /// The freeze of #5550, and what [`UiTextures`] makes of it: egui-wgpu
    /// alone keeps the refused texture and every frame after it is refused;
    /// through `apply`, no frame is, the writes meanwhile land in the copy,
    /// and the image is made once egui sends one the device takes. (The
    /// refusal here is the device's limit, which retrying cannot cure: the
    /// memory's, retried after a wait, is `AURORA_GPU_OOM`'s demo run.)
    #[test]
    fn a_refused_interface_texture_voids_no_frame() {
        let _gpu = crate::test_gpu::lock();
        let instance = wgpu::Instance::default();
        let Ok(adapter) = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default())) else {
            return;
        };
        let (device, queue) = pollster::block_on(adapter.request_device(&Default::default())).expect("GPU device");
        let errors = Arc::new(Mutex::new(Vec::<String>::new()));
        let sink = errors.clone();
        device.on_uncaptured_error(Arc::new(move |e: wgpu::Error| {
            sink.lock().expect("errors").push(e.to_string());
        }));
        let taken = || std::mem::take(&mut *errors.lock().expect("errors"));
        let format = wgpu::TextureFormat::Rgba8Unorm;
        let id = TextureId::Managed(0);
        // one frame's changes, applied, then cleared as the renderer does
        // (a delta dropped unapplied fails epaint's debug assertion)
        let apply = |textures: &mut UiTextures, egui: &mut egui_wgpu::Renderer, set: Vec<ImageDelta>, now| {
            let mut delta = TexturesDelta::default();
            if !set.is_empty() {
                delta.set.insert(id, set.into_iter().collect());
            }
            textures.apply(egui, &device, &queue, &delta, now);
            delta.clear();
        };

        // egui-wgpu alone
        let mut egui = egui_wgpu::Renderer::new(&device, format, Default::default());
        egui.update_texture(&device, &queue, id, &refused_image(&device));
        egui.update_texture(&device, &queue, id, &glyph());
        let _ = taken();
        for _ in 0..3 {
            frame(&device, &queue, &mut egui, id);
        }
        let voided = taken();
        assert_eq!(voided.len(), 6, "{voided:#?}");
        assert!(
            voided
                .iter()
                .all(|e| e.contains("BindGroup with 'egui_texid_Managed(0)' label is invalid"))
        );

        // through UiTextures
        let mut egui = egui_wgpu::Renderer::new(&device, format, Default::default());
        let mut textures = UiTextures::default();
        let start = Instant::now();
        apply(&mut textures, &mut egui, vec![refused_image(&device), glyph()], start);
        assert_eq!(textures.refused.len(), 1);
        assert!(textures.refused[&id].backoff.is_none(), "not the memory's refusal");
        assert_eq!(taken(), Vec::<String>::new(), "the scopes catch the refusal");
        for _ in 0..3 {
            frame(&device, &queue, &mut egui, id);
            apply(&mut textures, &mut egui, vec![], start);
        }
        assert_eq!(taken(), Vec::<String>::new(), "no frame is refused");
        assert_eq!(textures.refused[&id].image.pixels[0], Color32::RED, "the glyph is in the copy");

        // never tried again as it is; made as soon as egui sends it whole at
        // a size the device takes, the glyph after it written into it
        let later = start + Duration::from_secs(60);
        apply(&mut textures, &mut egui, vec![], later);
        assert_eq!(textures.refused.len(), 1);
        assert_eq!(taken(), Vec::<String>::new(), "not tried again");
        let atlas = ImageDelta::full(ColorImage::filled([64, 16], Color32::WHITE), TextureOptions::default());
        apply(&mut textures, &mut egui, vec![atlas, glyph()], later);
        assert_eq!(textures.refused.len(), 0);
        let made = egui.texture(&id).and_then(|t| t.texture.as_ref()).expect("made");
        assert_eq!([made.width(), made.height()], [64, 16]);
        frame(&device, &queue, &mut egui, id);
        assert_eq!(taken(), Vec::<String>::new());

        // freed while refused: forgotten
        apply(&mut textures, &mut egui, vec![refused_image(&device)], later);
        assert_eq!(textures.refused.len(), 1);
        let mut delta = TexturesDelta::default();
        delta.free.insert(id);
        textures.apply(&mut egui, &device, &queue, &delta, later);
        delta.clear();
        assert_eq!(textures.refused.len(), 0);
        assert!(egui.texture(&id).is_none());
        assert_eq!(taken(), Vec::<String>::new());

        // a refused texture egui-wgpu does not hold (its stand-in refused
        // too): its meshes keep their place with an empty clip; those of a
        // texture egui-wgpu holds, or of a refused one with its stand-in,
        // are drawn
        let held = TextureId::Managed(1);
        let mut delta = TexturesDelta::default();
        delta.set.insert(
            held,
            [ImageDelta::full(
                ColorImage::filled([2, 2], Color32::WHITE),
                TextureOptions::default(),
            )]
            .into_iter()
            .collect(),
        );
        textures.apply(&mut egui, &device, &queue, &delta, later);
        delta.clear();
        let missing = TextureId::Managed(2);
        for gone in [missing, id] {
            textures.refused.insert(
                gone,
                Refused {
                    image: Arc::new(ColorImage::filled([1, 1], Color32::WHITE)),
                    options: TextureOptions::default(),
                    backoff: None,
                },
            );
        }
        apply(&mut textures, &mut egui, vec![refused_image(&device)], later);
        assert!(egui.texture(&id).is_some(), "the stand-in");
        let clip = Rect::from_min_size(Pos2::ZERO, vec2(32.0, 32.0));
        let mut primitives: Vec<ClippedPrimitive> = [missing, held, id]
            .into_iter()
            .map(|t| ClippedPrimitive {
                clip_rect: clip,
                primitive: Primitive::Mesh(Mesh::with_texture(t)),
            })
            .collect();
        textures.skip_missing(&egui, &mut primitives);
        let left: Vec<(Rect, bool)> = primitives
            .iter()
            .map(|p| (p.clip_rect, matches!(&p.primitive, Primitive::Mesh(m) if m.texture_id == missing)))
            .collect();
        assert_eq!(left, [(Rect::NOTHING, false), (clip, false), (clip, false)]);
        assert_eq!(taken(), Vec::<String>::new());
    }
}

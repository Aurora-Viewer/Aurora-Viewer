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
//! kept here: what egui writes into it meanwhile is written into that copy,
//! and the whole is tried again after [`Backoff`]'s wait.

use crate::gpu_alloc::{self, Backoff};
use egui::epaint::{ImageData, ImageDelta};
use egui::{Color32, ColorImage, TextureId, TextureOptions, TexturesDelta};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Instant;

/// The interface's textures video memory refused, until they are made.
#[derive(Default)]
pub struct UiTextures {
    refused: HashMap<TextureId, Refused>,
}

/// A whole image the memory refused, with what egui wrote into it since.
struct Refused {
    image: ColorImage,
    options: TextureOptions,
    backoff: Backoff,
}

impl UiTextures {
    /// Sends a frame's texture changes to `egui`, then tries again the
    /// refused images whose wait is over.
    pub fn apply(
        &mut self,
        egui: &mut egui_wgpu::Renderer,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        delta: &TexturesDelta,
        now: Instant,
    ) {
        for (id, deltas) in &delta.set {
            for image_delta in deltas {
                self.set(egui, device, queue, *id, image_delta, now);
            }
        }
        for id in &delta.free {
            self.refused.remove(id);
            egui.free_texture(id);
        }
        self.refused.retain(|id, refused| {
            if !refused.backoff.ready(now) {
                return true;
            }
            let image_delta = ImageDelta::full(refused.image.clone(), refused.options);
            match make_whole(egui, device, queue, *id, &image_delta) {
                Ok(()) => {
                    log::info!("interface texture {id:?}: made again");
                    false
                }
                Err(_) => {
                    refused.backoff.failed(now);
                    true
                }
            }
        });
    }

    fn set(
        &mut self,
        egui: &mut egui_wgpu::Renderer,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        id: TextureId,
        image_delta: &ImageDelta,
        now: Instant,
    ) {
        let ImageData::Color(image) = &image_delta.image;
        if let Some(refused) = self.refused.get_mut(&id) {
            match image_delta.pos {
                None => refused.image = (**image).clone(),
                Some(pos) => patch(&mut refused.image, pos, image),
            }
            refused.options = image_delta.options;
            return;
        }
        if image_delta.pos.is_some() {
            egui.update_texture(device, queue, id, image_delta);
            return;
        }
        if let Err(e) = make_whole(egui, device, queue, id, image_delta) {
            let [w, h] = image.size;
            log::warn!("interface texture {id:?} ({w}x{h}): {e}, drawn without it until memory frees up");
            let mut backoff = Backoff::default();
            backoff.failed(now);
            self.refused.insert(
                id,
                Refused {
                    image: (**image).clone(),
                    options: image_delta.options,
                    backoff,
                },
            );
        }
    }
}

/// egui-wgpu's texture of a whole image, or why it was refused; a refused
/// one leaves `id` a transparent texel, which every frame can draw.
fn make_whole(
    egui: &mut egui_wgpu::Renderer,
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    id: TextureId,
    image_delta: &ImageDelta,
) -> Result<(), String> {
    let [w, h] = image_delta.image.size();
    let bytes = w as u64 * h as u64 * 4;
    gpu_alloc::try_made(device, bytes, || egui.update_texture(device, queue, id, image_delta)).inspect_err(|_| {
        let blank = ColorImage::filled([1, 1], Color32::TRANSPARENT);
        egui.update_texture(device, queue, id, &ImageDelta::full(Arc::new(blank), image_delta.options));
    })
}

/// `part` written into `image` at `pos`, as egui-wgpu writes it into the
/// texture (what falls outside is left out).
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
    /// and the image is made once the device takes it.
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
        let mut delta = TexturesDelta::default();
        delta.set.insert(id, [refused_image(&device), glyph()].into_iter().collect());
        textures.apply(&mut egui, &device, &queue, &delta, start);
        assert_eq!(textures.refused.len(), 1);
        assert_eq!(taken(), Vec::<String>::new(), "the scopes catch the refusal");
        for _ in 0..3 {
            frame(&device, &queue, &mut egui, id);
            textures.apply(&mut egui, &device, &queue, &TexturesDelta::default(), start);
        }
        assert_eq!(taken(), Vec::<String>::new(), "no frame is refused");
        assert_eq!(textures.refused[&id].image.pixels[0], Color32::RED, "the glyph is in the copy");

        // the atlas sent whole again at a size the device takes: kept for
        // the next try, made once the wait is over, the glyph after it
        // written into the texture
        let mut delta = TexturesDelta::default();
        let atlas = ImageDelta::full(ColorImage::filled([64, 16], Color32::WHITE), TextureOptions::default());
        delta.set.insert(id, [atlas, glyph()].into_iter().collect());
        textures.apply(&mut egui, &device, &queue, &delta, start);
        assert_eq!(textures.refused.len(), 1, "tried again only after the wait");
        let later = start + Duration::from_secs(3);
        textures.apply(&mut egui, &device, &queue, &TexturesDelta::default(), later);
        assert_eq!(textures.refused.len(), 0);
        let made = egui.texture(&id).and_then(|t| t.texture.as_ref()).expect("made");
        assert_eq!([made.width(), made.height()], [64, 16]);
        let mut delta = TexturesDelta::default();
        delta.set.insert(id, [glyph()].into_iter().collect());
        textures.apply(&mut egui, &device, &queue, &delta, later);
        frame(&device, &queue, &mut egui, id);
        assert_eq!(taken(), Vec::<String>::new());

        // freed while refused: forgotten
        let mut delta = TexturesDelta::default();
        delta.set.insert(id, [refused_image(&device)].into_iter().collect());
        textures.apply(&mut egui, &device, &queue, &delta, later);
        assert_eq!(textures.refused.len(), 1);
        let mut delta = TexturesDelta::default();
        delta.free.insert(id);
        textures.apply(&mut egui, &device, &queue, &delta, later);
        assert_eq!(textures.refused.len(), 0);
        assert!(egui.texture(&id).is_none());
        assert_eq!(taken(), Vec::<String>::new());
    }
}

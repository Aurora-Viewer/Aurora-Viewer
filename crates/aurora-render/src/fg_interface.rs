//! Frame generation's interface: the windows drawn on the generated frame as
//! that frame has them.
//!
//! Frame generation (FSR's or MetalFX's, frame_gen.rs; DLSS's on Linux,
//! dlss_fg.rs) makes its frames between the last real frame and this one
//! from the scene before the interface. The frame shown took the real
//! frame's pixel wherever the interface drew. Two things showed:
//!
//! - a window dragged by its title bar stood where the next real frame has
//!   it, on every generated frame: it moved at the rate of the frames drawn
//!   (30 a second for 120 shown at 4x) over a world that moved at each;
//! - a window's soft shadow and its glass edge change the world's pixels a
//!   little, so these were the real frame's too: a strip of world from the
//!   wrong moment stood around every window while the camera turned.
//!
//! So the windows are drawn once more, alone, on a transparent image
//! (`still`), and the generated frame is shown under it with their own
//! transparency. A window being dragged goes to an image of its own
//! (`moving`), laid on each generated frame at the place between the last
//! two that this frame's moment asks for, in whole pixels: its text stays as
//! sharp. What is drawn over the dragged window (a tooltip, a bar) is drawn
//! again on the generated frame itself.
//!
//! Only a drag moves a window this way: the pointer holds it, its size is that
//! of the last frame, and it went no further than the pointer. The windows glued
//! to it, which move as one block with it, go along (`ui/layout`). One
//! that opens, closes, is resized, snaps to an edge or comes back from
//! elsewhere is shown where the real frame has it, and a drag that stops is
//! at its place on the next frame. What scrolls inside a window still moves
//! at the rate of the frames drawn, and so does the blurred world a window's
//! glass shows.
//!
//! Frame generation's own: Firestorm, Alchemy and the Second Life viewer
//! have none. Under a modal's blur, on a window with an sRGB image, while
//! video memory refuses the images, or with `AURORA_FG_INTERFACE=0`, the
//! frames are shown as before.

use crate::gpu_alloc::Backoff;
use egui::epaint::{ClippedPrimitive, Primitive};
use std::ops::Range;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

/// `AURORA_FG_INTERFACE=0` (or `off`): the interface of the next real frame
/// laid over the generated one, as before, for a comparison (read once).
pub(crate) fn enabled() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| {
        std::env::var("AURORA_FG_INTERFACE").map_or(true, |v| !matches!(v.trim().to_ascii_lowercase().as_str(), "0" | "off"))
    })
}

/// Whether the last frame's windows were drawn apart: a dragged window is
/// marked in the interface only then ([`DraggedWindow::mark`]).
static WANTED: AtomicBool = AtomicBool::new(false);

/// Around the shapes of a window on its way, in its layer.
struct Marker {
    start: bool,
    /// How far it went since the last frame, in points.
    went: egui::Vec2,
    /// The window's place.
    at: egui::Rect,
}

/// The window the pointer drags, from frame to frame.
#[derive(Default)]
pub struct DraggedWindow {
    /// egui's number of the frame `now` is of.
    frame: u64,
    /// The dragged area, then the others shown, and their rectangles, in the
    /// last frame and in this one (written again by a second pass of the same
    /// frame). Empty without a drag.
    last: Vec<(egui::LayerId, egui::Rect)>,
    now: Vec<(egui::LayerId, egui::Rect)>,
    /// How far the pointer went in this frame: its first pass has it all.
    pointer: egui::Vec2,
}

/// The farthest a dragged window goes beyond the pointer's own way in a
/// frame, in points (egui rounds its place to pixels). More is a jump.
const SLACK: f32 = 2.0;

fn same_size(last: egui::Rect, now: egui::Rect) -> bool {
    (now.size() - last.size()).abs().max_elem() < 0.5
}

/// How far a window went between two frames, `last` and `now`, dragged by a
/// pointer that went `pointer` meanwhile. None when it did not move, changed
/// size, or jumped.
fn went(last: egui::Rect, now: egui::Rect, pointer: egui::Vec2) -> Option<egui::Vec2> {
    let by = now.min - last.min;
    // (no further than the pointer, nor the other way: a window held at the
    // viewer's edge goes less far, one that snaps further)
    let follows = |by: f32, pointer: f32| (pointer.min(0.0) - SLACK..=pointer.max(0.0) + SLACK).contains(&by);
    (by != egui::Vec2::ZERO && same_size(last, now) && follows(by.x, pointer.x) && follows(by.y, pointer.y)).then_some(by)
}

impl DraggedWindow {
    /// At the end of the interface's pass, every window laid out: the one
    /// the pointer drags is marked in its layer, with how far it went since
    /// the last frame. Nothing without a drag, nor while no frame is
    /// generated.
    pub fn mark(&mut self, ctx: &egui::Context) {
        let frame = ctx.cumulative_frame_nr();
        if frame != self.frame {
            self.last = std::mem::take(&mut self.now);
            if frame != self.frame + 1 {
                self.last.clear();
            }
            (self.frame, self.pointer) = (frame, egui::Vec2::ZERO);
        }
        self.pointer += ctx.input(|i| i.pointer.delta());
        self.now.clear();
        if !WANTED.load(Ordering::Relaxed) {
            return;
        }
        let Some(dragged) = ctx.dragged_id() else { return };
        self.now = ctx.memory(|m| {
            let shown = m.areas().visible_layer_ids().into_iter();
            shown.filter_map(|layer| Some((layer, m.area_rect(layer.id)?))).collect()
        });
        // (egui moves an area by the drag of this widget: `Area::begin`)
        let Some(held) = self.now.iter().position(|(layer, _)| layer.id.with("move") == dragged) else {
            self.now.clear();
            return;
        };
        self.now.swap(0, held);
        if self.last.first().is_none_or(|(layer, _)| *layer != self.now[0].0) {
            return;
        }
        let Some(went) = went(self.last[0].1, self.now[0].1, self.pointer) else {
            return;
        };
        // it, and what moved as it did: the windows glued to it (each is
        // rounded to pixels on its own)
        let pixel = 1.0 / ctx.pixels_per_point() + 0.01;
        for &(layer, now) in &self.now {
            let Some((_, last)) = self.last.iter().find(|(l, _)| *l == layer) else {
                continue;
            };
            let by = now.min - last.min;
            if by != egui::Vec2::ZERO && (by - went).abs().max_elem() < pixel && same_size(*last, now) {
                mark(ctx, layer, went, now);
            }
        }
    }
}

/// `layer`'s shapes put between two markers.
fn mark(ctx: &egui::Context, layer: egui::LayerId, went: egui::Vec2, at: egui::Rect) {
    let everywhere = egui::Rect::EVERYTHING;
    let marker = |start| {
        egui::Shape::Callback(egui::PaintCallback {
            rect: egui::Rect::ZERO,
            callback: std::sync::Arc::new(Marker { start, went, at }),
        })
    };
    ctx.graphics_mut(|graphics| {
        let list = graphics.entry(layer);
        if list.is_empty() {
            return;
        }
        // (egui offers no insertion: the first shape becomes a pair, and
        // the tessellator takes a pair apart)
        list.mutate_shape(egui::layers::ShapeIdx(0), |first| {
            let shape = std::mem::replace(&mut first.shape, egui::Shape::Noop);
            first.shape = egui::Shape::Vec(vec![marker(true), shape]);
        });
        list.add(everywhere, marker(false));
    });
}

/// The dragged window in a frame's primitives, with those glued to it.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Moving {
    /// The primitives of each.
    pub windows: Vec<Range<usize>>,
    /// How far they went since the last frame, in pixels.
    pub went: [i32; 2],
    /// Where they are, all together, in pixels: left, top, right, bottom.
    /// Outside the viewer's window too.
    pub at: [i32; 4],
    /// The first primitive drawn over one of them, on its way: it and those
    /// that follow are drawn over the generated frame.
    pub over: Option<usize>,
}

impl Moving {
    fn has(&self, i: usize) -> bool {
        self.windows.iter().any(|w| w.contains(&i))
    }
}

/// The windows [`DraggedWindow::mark`] marked in `primitives`, their markers
/// taken out: egui-wgpu does not know them. Their places stay, as meshes of
/// nothing. None also where a window that stays is over one of them and under
/// another: they are shown where the real frame has them.
pub(crate) fn take_moving(primitives: &mut [ClippedPrimitive], scale: f32) -> Option<Moving> {
    let (mut start, mut windows, mut went) = (None, Vec::new(), [0, 0]);
    let mut at = egui::Rect::NOTHING;
    for (i, p) in primitives.iter_mut().enumerate() {
        let Primitive::Callback(c) = &p.primitive else { continue };
        let Some(marker) = c.callback.downcast_ref::<Marker>() else {
            continue;
        };
        if marker.start {
            start = Some(i + 1);
        } else if let Some(start) = start.take() {
            let by = marker.went * scale;
            went = [by.x.round() as i32, by.y.round() as i32];
            windows.push(start..i);
            at = at.union(marker.at * scale);
        }
        p.primitive = Primitive::Mesh(egui::Mesh::default());
        // (an empty clip only advances egui-wgpu's buffers: ui_glass.rs `skip`)
        p.clip_rect = egui::Rect::NOTHING;
    }
    if went == [0, 0] {
        return None;
    }
    let back = egui::vec2(-went[0] as f32, -went[1] as f32) / scale;
    let ways: Vec<_> = windows
        .iter()
        .map(|w| {
            let at = primitives[w.clone()].iter().map(drawn_in);
            let at = at.fold(egui::Rect::NOTHING, egui::Rect::union);
            (w.end, at.union(at.translate(back)))
        })
        .collect();
    let mut moving = Moving {
        windows,
        went,
        at: [at.min.x, at.min.y, at.max.x, at.max.y].map(|v| v.round() as i32),
        over: None,
    };
    moving.over = (ways.first()?.0..primitives.len()).find(|&i| {
        !moving.has(i)
            && ways
                .iter()
                .any(|(end, way)| *end <= i && primitives[i].clip_rect.intersects(*way) && drawn_in(&primitives[i]).intersects(*way))
    });
    let under = moving.over.is_some_and(|over| moving.windows.iter().any(|w| w.start > over));
    (!under).then_some(moving)
}

/// Where a primitive draws.
fn drawn_in(p: &ClippedPrimitive) -> egui::Rect {
    let drawn = match &p.primitive {
        Primitive::Mesh(mesh) => mesh.calc_bounds(),
        Primitive::Callback(c) => c.rect,
    };
    let drawn = drawn.intersect(p.clip_rect);
    if drawn.is_positive() { drawn } else { egui::Rect::NOTHING }
}

/// How far from its place on the real frame the `nth` of `count` generated
/// frames (from 1, evenly spread) has a window that went `went` pixels.
fn behind(went: [i32; 2], (nth, count): (u32, u32)) -> [i32; 2] {
    let left = 1.0 - nth as f32 / (count + 1) as f32;
    went.map(|by| (by as f32 * left).round() as i32)
}

/// `primitives` with those `keep` refuses under an empty clip while `draw`
/// draws them: egui-wgpu counts its buffers by what it is given.
pub(crate) fn only<T>(primitives: &mut [ClippedPrimitive], keep: impl Fn(usize) -> bool, draw: impl FnOnce(&[ClippedPrimitive]) -> T) -> T {
    let mut clips = Vec::new();
    for (i, p) in primitives.iter_mut().enumerate() {
        if !keep(i) {
            clips.push((i, std::mem::replace(&mut p.clip_rect, egui::Rect::NOTHING)));
        }
    }
    let drawn = draw(primitives);
    for (i, clip) in clips {
        primitives[i].clip_rect = clip;
    }
    drawn
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Shown {
    shift: [i32; 2],
    moving: u32,
    pad: u32,
    at: [i32; 4],
}

/// The uniforms of the generated frames of one real frame, each at its own
/// offset: they are written before the frame's one submission.
const STEP: u64 = 256;

struct Images {
    size: wgpu::Extent3d,
    format: wgpu::TextureFormat,
    still: wgpu::TextureView,
    /// Made at the first drag.
    moving: Option<wgpu::TextureView>,
    shown: wgpu::Buffer,
    layout: wgpu::BindGroupLayout,
    pipeline: wgpu::RenderPipeline,
    /// FSR's and MetalFX's frames only (DLSS's has images of its own): the
    /// window's image right before the windows, and the generated frame as
    /// shown.
    aside: Option<(wgpu::Texture, wgpu::TextureView, wgpu::TextureView)>,
}

/// The images of the windows alone, and what they hold.
#[derive(Default)]
pub(crate) struct FgInterface {
    images: Option<Images>,
    /// A refusal of the video memory is tried again later; meanwhile the
    /// frames are shown as before.
    backoff: Backoff,
    /// This frame's dragged window, drawn into `moving`.
    moving: Option<Moving>,
    /// This frame's windows are in the images.
    drawn: bool,
}

impl Images {
    fn new(device: &wgpu::Device, size: wgpu::Extent3d, format: wgpu::TextureFormat, aside: bool) -> Images {
        let layout = {
            let texture = |binding| wgpu::BindGroupLayoutEntry {
                binding,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: false },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            };
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("frame gen interface"),
                entries: &[
                    wgpu::BindGroupLayoutEntry {
                        binding: 0,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Buffer {
                            ty: wgpu::BufferBindingType::Uniform,
                            has_dynamic_offset: true,
                            min_binding_size: wgpu::BufferSize::new(size_of::<Shown>() as u64),
                        },
                        count: None,
                    },
                    texture(1),
                    texture(2),
                    texture(3),
                    texture(4),
                    texture(5),
                ],
            })
        };
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("frame gen interface"),
            source: wgpu::ShaderSource::Wgsl(include_str!("shaders/fg_interface.wgsl").into()),
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("frame gen interface"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        use crate::pipeline_cache::CachedPipelines as _;
        let pipeline = device.create_render_pipeline_cached(&wgpu::RenderPipelineDescriptor {
            label: Some("frame gen interface"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("vs"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            fragment: Some(wgpu::FragmentState {
                module: &module,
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
        Images {
            size,
            format,
            still: layer(device, "frame gen windows", size, format),
            moving: None,
            shown: device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("frame gen interface"),
                size: STEP * u64::from(crate::fg_count::FG_FRAMES_MOST),
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }),
            layout,
            pipeline,
            aside: aside.then(|| {
                let before = image(device, "frame gen before the windows", size, format, wgpu::TextureUsages::COPY_DST);
                let view = before.create_view(&wgpu::TextureViewDescriptor::default());
                (before, view, layer(device, "frame gen as shown", size, format))
            }),
        }
    }
}

fn image(
    device: &wgpu::Device,
    label: &str,
    size: wgpu::Extent3d,
    format: wgpu::TextureFormat,
    usage: wgpu::TextureUsages,
) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size,
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: usage | wgpu::TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
    })
}

fn layer(device: &wgpu::Device, label: &str, size: wgpu::Extent3d, format: wgpu::TextureFormat) -> wgpu::TextureView {
    image(device, label, size, format, wgpu::TextureUsages::RENDER_ATTACHMENT).create_view(&wgpu::TextureViewDescriptor::default())
}

/// Draws primitives into a view, its content kept or not: the renderer's
/// `draw_ui`.
type DrawUi<'a> = &'a dyn Fn(&mut wgpu::CommandEncoder, &wgpu::TextureView, &[ClippedPrimitive], wgpu::LoadOp<wgpu::Color>);

impl FgInterface {
    /// A frame whose windows are drawn apart, at the window's `size` and
    /// `format`: the images made first where they do not fit. False when the
    /// frame is shown as before (`lost`: the device is lost, which is not
    /// the memory's refusal). `aside`: for FSR's and MetalFX's frames.
    pub(crate) fn begin(
        &mut self,
        device: &wgpu::Device,
        (size, format): (wgpu::Extent3d, wgpu::TextureFormat),
        aside: bool,
        moving: Option<Moving>,
        lost: bool,
    ) -> bool {
        (self.drawn, self.moving) = (false, None);
        // (the transparency takes 8 bits; an sRGB image would blend the
        // windows in another encoding than the generated frame's values)
        let taken = matches!(format, wgpu::TextureFormat::Rgba8Unorm | wgpu::TextureFormat::Bgra8Unorm);
        if !enabled() || !taken {
            return false;
        }
        let fits = |i: &Images| i.size == size && i.format == format && i.aside.is_some() == aside;
        if !self.images.as_ref().is_some_and(fits) {
            self.images = None;
            if !self.made(
                device,
                lost,
                |_| Images::new(device, size, format, aside),
                |this, made| this.images = Some(made),
            ) {
                return false;
            }
        }
        WANTED.store(true, Ordering::Relaxed);
        if moving.is_some() && self.images.as_ref().is_some_and(|i| i.moving.is_none()) {
            // (refused: the window moves at the rate of the frames drawn)
            let make = |_: &Self| layer(device, "frame gen dragged window", size, format);
            self.made(device, lost, make, |this, made| {
                if let Some(images) = &mut this.images {
                    images.moving = Some(made);
                }
            });
        }
        self.moving = moving.filter(|_| self.images.as_ref().is_some_and(|i| i.moving.is_some()));
        self.drawn = true;
        true
    }

    /// Video memory asked for what `make` makes, `keep` given it; false when
    /// it is refused or was a moment ago.
    fn made<T>(&mut self, device: &wgpu::Device, lost: bool, make: impl FnOnce(&Self) -> T, keep: impl FnOnce(&mut Self, T)) -> bool {
        let now = Instant::now();
        if !self.backoff.ready(now) {
            return false;
        }
        let (made, refused) = crate::gpu_alloc::scoped(device, || make(self));
        if refused {
            if !lost {
                log::warn!("frame generation: the video memory refused the images of the windows: they show as before for now");
                self.backoff.failed_try(now);
            }
            return false;
        }
        self.backoff.succeeded();
        keep(self, made);
        true
    }

    /// The window's image right before the windows, for FSR's and MetalFX's
    /// frames.
    pub(crate) fn copy_before(&self, encoder: &mut wgpu::CommandEncoder, window: &wgpu::Texture) {
        if let Some((before, ..)) = self.images.as_ref().filter(|_| self.drawn).and_then(|i| i.aside.as_ref()) {
            encoder.copy_texture_to_texture(window.as_image_copy(), before.as_image_copy(), before.size());
        }
    }

    /// The windows alone, `primitives` drawn by `draw`; `first`: onto
    /// nothing, then over the ones already drawn.
    pub(crate) fn draw(&self, encoder: &mut wgpu::CommandEncoder, primitives: &mut [ClippedPrimitive], first: bool, draw: DrawUi) {
        let Some(images) = self.images.as_ref().filter(|_| self.drawn) else {
            return;
        };
        let load = if first {
            wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT)
        } else {
            wgpu::LoadOp::Load
        };
        let Some(moving) = &self.moving else {
            draw(encoder, &images.still, primitives, load);
            return;
        };
        let over = moving.over.unwrap_or(usize::MAX);
        only(
            primitives,
            |i| i < over && !moving.has(i),
            |p| draw(encoder, &images.still, p, load),
        );
        if let Some(view) = &images.moving {
            only(primitives, |i| moving.has(i), |p| draw(encoder, view, p, load));
        }
    }

    /// A frame none is generated with, or shown as before.
    pub(crate) fn none(&mut self) {
        (self.drawn, self.moving) = (false, None);
    }

    /// Whether this frame's windows were drawn apart.
    pub(crate) fn drawn(&self) -> bool {
        self.drawn
    }

    /// The `nth` of `count` generated frames (from 1) as shown, into
    /// `target` (the window's format): `between` under the windows.
    /// `before_windows` and `world`: the window's image right before them,
    /// and before the HUD attachments. `draw` draws what is over the dragged
    /// window.
    #[expect(clippy::too_many_arguments, reason = "the pass's images, by name")]
    pub(crate) fn compose(
        &self,
        (device, queue): (&wgpu::Device, &wgpu::Queue),
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        before_windows: &wgpu::TextureView,
        world: &wgpu::TextureView,
        between: &wgpu::TextureView,
        nth: (u32, u32),
        primitives: Option<&mut [ClippedPrimitive]>,
        draw: DrawUi,
    ) {
        let Some(images) = self.images.as_ref().filter(|_| self.drawn) else {
            return;
        };
        let at = STEP * u64::from((nth.0 - 1).min(crate::fg_count::FG_FRAMES_MOST - 1));
        let shown = Shown {
            shift: self.moving.as_ref().map_or([0, 0], |m| behind(m.went, nth)),
            moving: u32::from(self.moving.is_some()),
            pad: 0,
            at: self.moving.as_ref().map_or([0; 4], |m| m.at),
        };
        queue.write_buffer(&images.shown, at, bytemuck::bytes_of(&shown));
        let view = |binding, view| wgpu::BindGroupEntry {
            binding,
            resource: wgpu::BindingResource::TextureView(view),
        };
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("frame gen interface"),
            layout: &images.layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                        buffer: &images.shown,
                        offset: 0,
                        size: wgpu::BufferSize::new(size_of::<Shown>() as u64),
                    }),
                },
                view(1, before_windows),
                view(2, world),
                view(3, between),
                view(4, &images.still),
                view(5, images.moving.as_ref().filter(|_| self.moving.is_some()).unwrap_or(&images.still)),
            ],
        });
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("frame gen interface"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: target,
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
        pass.set_pipeline(&images.pipeline);
        pass.set_bind_group(0, &group, &[at as u32]);
        pass.draw(0..3, 0..1);
        drop(pass);
        if let Some(over) = self.moving.as_ref().and_then(|m| m.over)
            && let Some(primitives) = primitives
        {
            only(primitives, |i| i >= over, |p| draw(encoder, target, p, wgpu::LoadOp::Load));
        }
    }

    /// FSR's and MetalFX's generated frame as shown, from `between` and
    /// `world` ([`Self::compose`]): an image of its own. None when this
    /// frame's windows were not drawn apart.
    pub(crate) fn compose_aside(
        &self,
        (device, queue): (&wgpu::Device, &wgpu::Queue),
        world: &wgpu::TextureView,
        between: &wgpu::TextureView,
        primitives: Option<&mut [ClippedPrimitive]>,
        draw: DrawUi,
    ) -> Option<wgpu::CommandBuffer> {
        let (_, before, shown) = self.images.as_ref().filter(|_| self.drawn)?.aside.as_ref()?;
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("frame gen interface"),
        });
        self.compose(
            (device, queue),
            &mut encoder,
            shown,
            before,
            world,
            between,
            (1, 1),
            primitives,
            draw,
        );
        Some(encoder.finish())
    }

    /// The image [`Self::compose_aside`] drew.
    pub(crate) fn shown_aside(&self) -> Option<&wgpu::TextureView> {
        self.images.as_ref().filter(|_| self.drawn)?.aside.as_ref().map(|(.., shown)| shown)
    }

    /// Frame generation is off: the images go, their memory the world's.
    pub(crate) fn free(&mut self) {
        self.images = None;
        (self.drawn, self.moving) = (false, None);
        WANTED.store(false, Ordering::Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Pos2, Rect, Vec2, pos2, vec2};

    #[test]
    fn a_window_goes_with_the_pointer_or_is_not_dragged() {
        let at = |x, y| Rect::from_min_size(pos2(x, y), vec2(200.0, 100.0));
        let from = at(50.0, 60.0);
        // with the pointer, or less far at the viewer's edge
        assert_eq!(went(from, at(66.0, 57.0), vec2(16.0, -3.0)), Some(vec2(16.0, -3.0)));
        assert_eq!(went(from, at(60.0, 60.0), vec2(16.0, -3.0)), Some(vec2(10.0, 0.0)));
        // it stopped: at once
        assert_eq!(went(from, from, vec2(4.0, 0.0)), None);
        // further than the pointer, or the other way: it snapped
        assert_eq!(went(from, at(80.0, 60.0), vec2(16.0, 0.0)), None);
        assert_eq!(went(from, at(40.0, 60.0), vec2(16.0, 0.0)), None);
        assert_eq!(went(from, at(66.0, 90.0), vec2(16.0, 0.0)), None);
        // resized
        let wider = Rect::from_min_size(pos2(66.0, 60.0), vec2(216.0, 100.0));
        assert_eq!(went(from, wider, vec2(16.0, 0.0)), None);
    }

    #[test]
    fn a_generated_frame_has_the_window_on_its_way() {
        // 2x: half way
        assert_eq!(behind([16, -6], (1, 1)), [8, -3]);
        // 4x: a quarter of the way at each
        let left: Vec<_> = (1..=3).map(|nth| behind([16, 0], (nth, 3))[0]).collect();
        assert_eq!(left, [12, 8, 4]);
        // 6x, the last of five
        assert_eq!(behind([12, 6], (5, 5)), [2, 1]);
    }

    /// A pass of two windows and a tooltip, "Dragged" at `at`, `pointer`
    /// held on its title, with the primitives and the dragged window in them.
    struct Desk {
        ctx: egui::Context,
        dragged: DraggedWindow,
        time: f64,
        /// a second pass in every frame
        twice: bool,
        size: f32,
        open: bool,
        /// the window is kept to the right of and below here, wherever the
        /// pointer has it (a jump)
        put: Option<Pos2>,
        /// a window glued to its left goes along, from here
        glued: Option<Pos2>,
        /// one that stays, over the glued one
        between: bool,
    }

    impl Desk {
        fn new() -> Desk {
            WANTED.store(true, Ordering::Relaxed);
            Desk {
                ctx: egui::Context::default(),
                dragged: DraggedWindow::default(),
                time: 0.0,
                twice: false,
                size: 120.0,
                open: true,
                put: None,
                glued: None,
                between: false,
            }
        }

        fn frame(&mut self, events: Vec<egui::Event>) -> (Vec<ClippedPrimitive>, Option<Moving>) {
            self.time += 1.0 / 60.0;
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(900.0, 700.0))),
                time: Some(self.time),
                events,
                ..Default::default()
            };
            let (dragged, twice, size) = (&mut self.dragged, self.twice, self.size);
            let (open, put, glued, between) = (self.open, self.put, self.glued, self.between);
            let mut out = self.ctx.run_ui(input, |ui| {
                let ctx = ui.ctx().clone();
                egui::Window::new("Below")
                    .default_pos([40.0, 40.0])
                    .fixed_size([80.0, 40.0])
                    .show(&ctx, |ui| ui.label("stays"));
                let block = |name: &'static str, at: Pos2| {
                    egui::Window::new(name)
                        .current_pos(at)
                        .title_bar(false)
                        .resizable(false)
                        .show(&ctx, |ui| ui.allocate_space(Vec2::splat(60.0)));
                };
                if let Some(at) = glued {
                    block("Glued", at);
                }
                if between {
                    block("Between", pos2(230.0, 240.0));
                }
                let mut window = egui::Window::new("Dragged")
                    .default_pos([300.0, 200.0])
                    // (as the viewer's windows: it draws their titles)
                    .title_bar(false)
                    .resizable(false);
                if let Some(put) = put {
                    window = window.constrain_to(Rect::from_min_max(put, pos2(900.0, 700.0)));
                }
                if open {
                    window.show(&ctx, |ui| ui.allocate_space(Vec2::splat(size)));
                }
                egui::Area::new(egui::Id::unique("over"))
                    .order(egui::Order::Tooltip)
                    .fixed_pos([320.0, 220.0])
                    .show(&ctx, |ui| ui.label("over it"));
                dragged.mark(&ctx);
                if twice && ctx.current_pass_index() == 0 {
                    ctx.request_discard("a second pass");
                }
            });
            out.textures_delta.clear();
            let mut primitives = self.ctx.tessellate(out.shapes, out.pixels_per_point);
            let moving = take_moving(&mut primitives, out.pixels_per_point);
            (primitives, moving)
        }

        fn press(&mut self, at: Pos2) {
            self.frame(vec![]);
            self.frame(vec![egui::Event::PointerMoved(at)]);
            self.frame(vec![
                egui::Event::PointerMoved(at),
                egui::Event::PointerButton {
                    pos: at,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: Default::default(),
                },
            ]);
        }

        fn to(&mut self, at: Pos2) -> (Vec<ClippedPrimitive>, Option<Moving>) {
            self.frame(vec![egui::Event::PointerMoved(at)])
        }
    }

    /// Where the title of "Dragged" is held.
    const TITLE: Pos2 = pos2(390.0, 212.0);

    #[test]
    fn a_dragged_window_is_found_between_what_is_under_and_over_it() {
        for twice in [false, true] {
            let mut desk = Desk::new();
            desk.twice = twice;
            desk.press(TITLE);
            desk.to(TITLE + vec2(20.0, 0.0));
            let (primitives, moving) = desk.to(TITLE + vec2(36.0, 4.0));
            let moving = moving.expect("dragged");
            assert_eq!(moving.went, [16, 4], "two passes: {twice}");
            assert_eq!(moving.at[..2], [336, 204], "where it is");
            assert!(moving.at[2] > 450 && moving.at[2] < 500, "its own width: {:?}", moving.at);
            let drawn = |range: Range<usize>| primitives[range].iter().map(drawn_in).fold(Rect::NOTHING, Rect::union);
            let window = drawn(moving.windows[0].clone());
            assert!(window.min.x > 300.0 && window.max.x < 600.0, "{window:?}");
            assert!(drawn(0..moving.windows[0].start).max.x < 300.0, "the window under it is not in it");
            assert_eq!(moving.over, Some(moving.windows[0].end + 1), "the tooltip, after the marker");
            // no callback is left for egui-wgpu
            assert!(primitives.iter().all(|p| matches!(p.primitive, Primitive::Mesh(_))));
            // held still: at its place
            assert_eq!(desk.to(TITLE + vec2(36.0, 4.0)).1, None);
        }
    }

    #[test]
    fn the_windows_glued_to_the_dragged_one_go_with_it() {
        let mut desk = Desk::new();
        desk.glued = Some(pos2(200.0, 200.0));
        desk.press(TITLE);
        let on = |desk: &mut Desk, x: f32| {
            desk.glued = Some(pos2(200.0 + x, 200.0));
            desk.to(TITLE + vec2(x, 0.0))
        };
        on(&mut desk, 20.0);
        let (primitives, moving) = on(&mut desk, 30.0);
        let moving = moving.expect("dragged");
        assert_eq!((moving.windows.len(), moving.went), (2, [10, 0]));
        let left = |w: &Range<usize>| {
            let at = primitives[w.clone()].iter().map(drawn_in);
            at.fold(Rect::NOTHING, Rect::union).min.x
        };
        let mut lefts: Vec<_> = moving.windows.iter().map(left).collect();
        lefts.sort_by(f32::total_cmp);
        assert!(
            (200.0..=230.5).contains(&lefts[0]) && (300.0..=330.5).contains(&lefts[1]),
            "both, where the real frame has them: {lefts:?}"
        );
        // one that stays, over the glued one and under the dragged one: no
        // image holds what is between the two
        desk.between = true;
        on(&mut desk, 40.0);
        assert_eq!(on(&mut desk, 50.0).1, None);
        desk.between = false;
        on(&mut desk, 60.0);
        assert_eq!(on(&mut desk, 70.0).1.map(|m| m.windows.len()), Some(2));
    }

    #[test]
    fn a_window_is_not_moved_but_by_a_drag() {
        let mut desk = Desk::new();
        // opened, and the pointer passing over it
        assert_eq!(desk.frame(vec![]).1, None);
        assert_eq!(desk.to(TITLE).1, None);
        assert_eq!(desk.to(TITLE + vec2(9.0, 0.0)).1, None);
        desk.press(TITLE);
        assert!(desk.to(TITLE + vec2(20.0, 0.0)).1.is_some(), "dragged");
        // let go, moved by the code
        desk.frame(vec![egui::Event::PointerButton {
            pos: TITLE + vec2(20.0, 0.0),
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: Default::default(),
        }]);
        desk.put = Some(pos2(330.0, 0.0));
        assert_eq!(desk.to(TITLE + vec2(60.0, 0.0)).1, None);
    }

    #[test]
    fn a_window_that_changes_while_it_is_held_is_where_the_real_frame_has_it() {
        for twice in [false, true] {
            let mut desk = Desk::new();
            desk.twice = twice;
            let mut x = 0.0;
            let mut on = |desk: &mut Desk, by: f32| {
                x += by;
                desk.to(TITLE + vec2(x, 0.0)).1.map(|m| m.went)
            };
            desk.press(TITLE);
            on(&mut desk, 20.0);
            assert_eq!(on(&mut desk, 10.0), Some([10, 0]), "two passes: {twice}");
            // it snaps: further than the pointer went
            desk.put = Some(pos2(500.0, 0.0));
            assert_eq!(on(&mut desk, 10.0), None, "snapped, two passes: {twice}");
            // held there, the pointer going on
            assert_eq!(on(&mut desk, 10.0), None, "held");
            // off again, to under the pointer
            desk.put = None;
            assert_eq!(on(&mut desk, 10.0), None, "off again");
            assert_eq!(on(&mut desk, 10.0), Some([10, 0]), "dragged on");
            // it grows: egui gives the area its new size within two frames
            desk.size = 160.0;
            let grown = [on(&mut desk, 10.0), on(&mut desk, 10.0)];
            assert!(grown.contains(&None), "resized: {grown:?}");
            assert_eq!(on(&mut desk, 10.0), Some([10, 0]), "at its new size");
            // it closes, and comes back while the button is still down
            desk.open = false;
            assert_eq!(on(&mut desk, 10.0), None, "closed");
            desk.open = true;
            assert_eq!(on(&mut desk, 10.0), None, "open again");
        }
    }

    #[test]
    fn what_is_left_out_of_a_draw_comes_back() {
        let quad = |x: f32| ClippedPrimitive {
            clip_rect: Rect::from_min_size(pos2(x, 0.0), vec2(5.0, 5.0)),
            primitive: Primitive::Mesh(egui::Mesh::default()),
        };
        let mut primitives = [quad(0.0), quad(10.0), quad(20.0)];
        let before = primitives.each_ref().map(|p| p.clip_rect);
        let drawn = only(
            &mut primitives,
            |i| i == 1,
            |p| p.iter().map(|p| p.clip_rect.is_positive()).collect::<Vec<_>>(),
        );
        assert_eq!(drawn, [false, true, false]);
        assert_eq!(primitives.each_ref().map(|p| p.clip_rect), before);
    }

    const SIDE: u32 = 64;
    const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;

    /// The generated frame as shown, on a GPU: a world that is one colour on
    /// the real frame and another on the generated one, a HUD attachment, a
    /// window that stays with a soft shadow, and a dragged one.
    #[test]
    fn the_windows_are_over_the_generated_frame_gpu() {
        let _gpu = crate::test_gpu::lock();
        let Some((device, queue)) = crate::test_gpu::device() else {
            return;
        };
        let size = wgpu::Extent3d {
            width: SIDE,
            height: SIDE,
            depth_or_array_layers: 1,
        };
        let filled = |pixel: &dyn Fn(u32, u32) -> [u8; 4]| {
            let texture = image(&device, "filled", size, FORMAT, wgpu::TextureUsages::COPY_DST);
            let data: Vec<u8> = (0..SIDE * SIDE).flat_map(|i| pixel(i % SIDE, i / SIDE)).collect();
            queue.write_texture(
                texture.as_image_copy(),
                &data,
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(SIDE * 4),
                    rows_per_image: None,
                },
                size,
            );
            texture.create_view(&Default::default())
        };
        let (real, generated, hud) = ([200, 40, 40, 255], [40, 200, 40, 255], [10, 10, 250, 255]);
        let world = filled(&|_, _| real);
        let before = filled(&|x, y| if x < 8 && y < 8 { hud } else { real });
        let between = filled(&|_, _| generated);

        let mut egui = egui_wgpu::Renderer::new(&device, FORMAT, Default::default());
        let white = egui::ColorImage::filled([1, 1], egui::Color32::WHITE);
        let texture = egui::TextureId::User(9);
        egui.update_texture(&device, &queue, texture, &egui::epaint::ImageDelta::full(white, Default::default()));
        let quad = |at: Rect, color| {
            let mut mesh = egui::Mesh::with_texture(texture);
            let white = Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0));
            mesh.add_rect_with_uv(at, white, color);
            ClippedPrimitive {
                clip_rect: Rect::EVERYTHING,
                primitive: Primitive::Mesh(mesh),
            }
        };
        let square = |x: f32, y: f32, side: f32| Rect::from_min_size(pos2(x, y), Vec2::splat(side));
        let shadow = egui::Color32::from_black_alpha(128);
        let mut primitives = [
            quad(square(20.0, 0.0, 16.0), shadow),
            quad(square(24.0, 4.0, 8.0), egui::Color32::WHITE),
            quad(square(40.0, 40.0, 10.0), egui::Color32::YELLOW),
            // (glued to it, partly outside)
            quad(square(58.0, 28.0, 10.0), egui::Color32::YELLOW),
            quad(square(38.0, 48.0, 4.0), egui::Color32::WHITE),
        ];
        let sd = egui_wgpu::ScreenDescriptor {
            size_in_pixels: [SIDE, SIDE],
            pixels_per_point: 1.0,
        };
        let moving = Moving {
            windows: vec![2..3, 3..4],
            went: [16, 0],
            at: [40, 28, 68, 50],
            over: Some(4),
        };
        let mut windows = FgInterface::default();
        assert!(windows.begin(&device, (size, FORMAT), false, Some(moving), false));
        let mut encoder = device.create_command_encoder(&Default::default());
        let mut commands = egui.update_buffers(&device, &queue, &mut encoder, &primitives, &sd);
        let draw = |encoder: &mut wgpu::CommandEncoder, view: &wgpu::TextureView, p: &[ClippedPrimitive], load| {
            let pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load,
                        store: wgpu::StoreOp::Store,
                    },
                })],
                ..Default::default()
            });
            egui.render(&mut pass.forget_lifetime(), p, &sd);
        };
        windows.draw(&mut encoder, &mut primitives, true, &draw);
        let usage = wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC;
        // both frames of 3x in one submission, each with its own place
        let shown: Vec<_> = (1..=2u32)
            .map(|nth| {
                let shown = image(&device, "shown", size, FORMAT, usage);
                let view = shown.create_view(&Default::default());
                windows.compose(
                    (&device, &queue),
                    &mut encoder,
                    &view,
                    &before,
                    &world,
                    &between,
                    (nth, 2),
                    Some(&mut primitives),
                    &draw,
                );
                let read = device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("read"),
                    size: u64::from(SIDE * SIDE * 4),
                    usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::COPY_SRC | wgpu::BufferUsages::STORAGE,
                    mapped_at_creation: false,
                });
                encoder.copy_texture_to_buffer(
                    shown.as_image_copy(),
                    wgpu::TexelCopyBufferInfo {
                        buffer: &read,
                        layout: wgpu::TexelCopyBufferLayout {
                            offset: 0,
                            bytes_per_row: Some(SIDE * 4),
                            rows_per_image: None,
                        },
                    },
                    size,
                );
                read
            })
            .collect();
        commands.push(encoder.finish());
        queue.submit(commands);
        for (nth, read) in shown.iter().enumerate() {
            let pixels: Vec<[u8; 4]> = crate::test_gpu::read(&device, &queue, read);
            let at = |x: u32, y: u32| pixels[(y * SIDE + x) as usize];
            let near = |x, y, wanted: [u8; 4], what: &str| {
                let got = at(x, y);
                let far = got.iter().zip(&wanted).map(|(a, b)| a.abs_diff(*b)).max();
                assert!(far <= Some(1), "{what} on frame {nth}: {got:?}, not {wanted:?}");
            };
            near(60, 20, generated, "the world");
            near(4, 4, hud, "the HUD attachment");
            near(26, 6, [255; 4], "the window that stays");
            // the shadow darkens the generated frame's own world: it showed
            // the real frame's, a strip of another moment around the window
            near(21, 1, [20, 100, 20, 255], "the shadow");
            // 16 pixels in three steps: 11, then 5, short of its place
            let left = [11, 5][nth];
            let yellow = [255, 255, 0, 255];
            near(40 - left, 44, yellow, "the dragged window");
            near(49 - left, 44, yellow, "the dragged window's other side");
            near(39 - left, 44, generated, "the world before it");
            near(50 - left, 44, generated, "the world it left");
            near(40, 50, [255; 4], "what is over it stays");
            // what the viewer's edge cuts off is not drawn: on its way the
            // window still reaches its own side
            near(58 - left, 32, yellow, "the window over the edge");
            near((67 - left).min(SIDE - 1), 32, yellow, "its side over the edge");
            if 68 - left < SIDE {
                near(68 - left, 32, generated, "the world beside it");
            }
        }
    }

    /// What the graphics card spends on the windows drawn alone and on each
    /// generated frame, at 3840 x 2160: a run of its own, on a card that does
    /// nothing else.
    #[test]
    #[ignore = "a measurement: cargo test --release --workspace fg_interface_cost -- --ignored --nocapture"]
    fn fg_interface_cost_gpu() {
        const ROUNDS: u32 = 300;
        let _gpu = crate::test_gpu::lock();
        let instance = wgpu::Instance::default();
        let adapter = pollster::block_on(instance.request_adapter(&Default::default())).expect("adapter");
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            required_features: wgpu::Features::TIMESTAMP_QUERY | wgpu::Features::TIMESTAMP_QUERY_INSIDE_ENCODERS,
            required_limits: adapter.limits(),
            ..Default::default()
        }))
        .expect("device");
        let size = wgpu::Extent3d {
            width: 3840,
            height: 2160,
            depth_or_array_layers: 1,
        };
        let sd = egui_wgpu::ScreenDescriptor {
            size_in_pixels: [size.width, size.height],
            pixels_per_point: 2.0,
        };
        // a busy interface: eight windows full of text, one of them dragged
        let ctx = egui::Context::default();
        let input = || egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1920.0, 1080.0))),
            ..Default::default()
        };
        ctx.set_pixels_per_point(2.0);
        let mut egui = egui_wgpu::Renderer::new(&device, FORMAT, Default::default());
        let mut primitives = Vec::new();
        for _ in 0..3 {
            let mut out = ctx.run_ui(input(), |ui| {
                for i in 0..8 {
                    egui::Window::new(format!("Window {i}"))
                        .fixed_pos([40.0 + 230.0 * i as f32, 40.0 + 60.0 * i as f32])
                        .fixed_size([420.0, 560.0])
                        .show(ui.ctx(), |ui| {
                            for n in 0..34 {
                                ui.label(format!("Line {n} of a window full of text, as a chat log is"));
                            }
                        });
                }
            });
            for (id, deltas) in &out.textures_delta.set {
                for delta in deltas {
                    egui.update_texture(&device, &queue, *id, delta);
                }
            }
            out.textures_delta.clear();
            primitives = ctx.tessellate(out.shapes, out.pixels_per_point);
        }
        let end = primitives.len();
        let moving = Moving {
            windows: std::iter::once(end - 1..end).collect(),
            went: [24, 8],
            at: [0, 0, size.width as i32, size.height as i32],
            over: None,
        };
        let queries = device.create_query_set(&wgpu::QuerySetDescriptor {
            label: None,
            ty: wgpu::QueryType::Timestamp,
            count: 3,
        });
        let resolved = device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: 24,
            usage: wgpu::BufferUsages::QUERY_RESOLVE | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });
        let usage = wgpu::TextureUsages::RENDER_ATTACHMENT;
        let views =
            ["before", "world", "between", "shown"].map(|name| image(&device, name, size, FORMAT, usage).create_view(&Default::default()));
        println!("{}", adapter.get_info().name);
        for dragged in [false, true] {
            let mut windows = FgInterface::default();
            assert!(windows.begin(&device, (size, FORMAT), false, dragged.then(|| moving.clone()), false));
            let (mut drawn, mut composed) = (Vec::new(), Vec::new());
            for _ in 0..ROUNDS {
                let mut encoder = device.create_command_encoder(&Default::default());
                let mut commands = egui.update_buffers(&device, &queue, &mut encoder, &primitives, &sd);
                let draw = |encoder: &mut wgpu::CommandEncoder, view: &wgpu::TextureView, p: &[ClippedPrimitive], load| {
                    let pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                            view,
                            depth_slice: None,
                            resolve_target: None,
                            ops: wgpu::Operations {
                                load,
                                store: wgpu::StoreOp::Store,
                            },
                        })],
                        ..Default::default()
                    });
                    egui.render(&mut pass.forget_lifetime(), p, &sd);
                };
                encoder.write_timestamp(&queries, 0);
                windows.draw(&mut encoder, &mut primitives, true, &draw);
                encoder.write_timestamp(&queries, 1);
                let [before, world, between, shown] = &views;
                windows.compose(
                    (&device, &queue),
                    &mut encoder,
                    shown,
                    before,
                    world,
                    between,
                    (1, 1),
                    Some(&mut primitives),
                    &draw,
                );
                encoder.write_timestamp(&queries, 2);
                encoder.resolve_query_set(&queries, 0..3, &resolved, 0);
                commands.push(encoder.finish());
                queue.submit(commands);
                let ticks: Vec<u64> = crate::test_gpu::read(&device, &queue, &resolved);
                let ms = |from: usize| ticks[from + 1].saturating_sub(ticks[from]) as f64 * f64::from(queue.get_timestamp_period()) / 1e6;
                drawn.push(ms(0));
                composed.push(ms(1));
            }
            let median = |mut all: Vec<f64>| {
                all.sort_by(f64::total_cmp);
                all[all.len() / 2]
            };
            println!(
                "dragged {dragged}: windows alone {:.3} ms a drawn frame, {:.3} ms a generated frame",
                median(drawn),
                median(composed)
            );
        }
    }
}

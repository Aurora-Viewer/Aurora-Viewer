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
//! So the window's image keeps in its alpha, which nobody looks at on an
//! opaque window, how much of each pixel the interface covers: emptied before
//! the HUD attachments and the windows ([`FgInterface::begin`]), it fills as
//! they are drawn, their colours the same. The pass that lays the real frame's
//! interface over the generated one then changes the world under it by what
//! changed between the two, as far as it shows through (`over_generated` in
//! shaders/dlss_fg_mix.wgsl, frame_gen_present.wgsl and fg_interface.wgsl).
//! Without a drag nothing is drawn twice.
//!
//! A window being dragged is: it goes to an image of its own (`moving`), laid
//! on each generated frame at the place between the last two that this frame's
//! moment asks for, in whole pixels: its text stays as sharp. What is under it
//! is copied before it is drawn (`under`), and what is drawn over it (a
//! tooltip, a bar) is drawn again on the generated frame itself. All of that
//! only on the pixels it passes. Its two images are made at the first drag and
//! let go once none has been for a while ([`IDLE`]).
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
//! have none. Under a modal's blur, on a window with an sRGB image or one
//! the desktop shows through, or with `AURORA_FG_INTERFACE=0`, the frames are
//! shown as before; while video memory refuses its two images, a dragged window
//! moves with the frames drawn.

use crate::gpu_alloc::Backoff;
use egui::epaint::{ClippedPrimitive, Primitive};
use std::ops::Range;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// `AURORA_FG_INTERFACE=0` (or `off`): the interface of the next real frame
/// laid over the generated one, as before, for a comparison (read once).
pub(crate) fn enabled() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| {
        std::env::var("AURORA_FG_INTERFACE").map_or(true, |v| !matches!(v.trim().to_ascii_lowercase().as_str(), "0" | "off"))
    })
}

/// Whether the last frame's interface left what it covers: a dragged window is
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
    /// generated. `dropped`: the last frame was never drawn
    /// ([`crate::Renderer::frame_dropped`]), so the way from it is not the one
    /// between two frames on the screen.
    pub fn mark(&mut self, ctx: &egui::Context, dropped: bool) {
        let frame = ctx.cumulative_frame_nr();
        if frame != self.frame {
            self.last = std::mem::take(&mut self.now);
            if dropped || frame != self.frame + 1 {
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
    /// All the pixels they pass from where the last frame had them, their
    /// shadows too: left, top, right, bottom.
    pub way: [i32; 4],
    /// Pixels to a point.
    pub scale: f32,
}

impl Moving {
    /// [`Self::way`] in points.
    fn way_points(&self) -> egui::Rect {
        let [left, top, right, bottom] = self.way.map(|v| v as f32 / self.scale);
        egui::Rect::from_min_max(egui::pos2(left, top), egui::pos2(right, bottom))
    }

    /// The part of [`Self::way`] inside an image of `size`: left, top, width,
    /// height. None when nothing of it is.
    fn way_in(&self, size: wgpu::Extent3d) -> Option<[u32; 4]> {
        let (w, h) = (size.width as i32, size.height as i32);
        let [left, top, right, bottom] = self.way;
        let (x, y, right, bottom) = (left.clamp(0, w), top.clamp(0, h), right.clamp(0, w), bottom.clamp(0, h));
        (right > x && bottom > y).then(|| [x, y, right - x, bottom - y].map(|v| v as u32))
    }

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
    let all = ways.iter().fold(egui::Rect::NOTHING, |all, (_, way)| all.union(*way)) * scale;
    let mut moving = Moving {
        windows,
        went,
        at: [at.min.x, at.min.y, at.max.x, at.max.y].map(|v| v.round() as i32),
        over: None,
        way: [all.min.x.floor(), all.min.y.floor(), all.max.x.ceil(), all.max.y.ceil()].map(|v| v as i32),
        scale,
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

/// `primitives` with those `keep` refuses under an empty clip, and the others
/// cut to `within` (points), while `draw` draws them: egui-wgpu counts its
/// buffers by what it is given.
pub(crate) fn only<T>(
    primitives: &mut [ClippedPrimitive],
    within: egui::Rect,
    keep: impl Fn(usize) -> bool,
    draw: impl FnOnce(&[ClippedPrimitive]) -> T,
) -> T {
    let clips: Vec<_> = primitives.iter().map(|p| p.clip_rect).collect();
    for (i, p) in primitives.iter_mut().enumerate() {
        p.clip_rect = if keep(i) {
            p.clip_rect.intersect(within)
        } else {
            egui::Rect::NOTHING
        };
    }
    let drawn = draw(primitives);
    for (p, clip) in primitives.iter_mut().zip(clips) {
        p.clip_rect = clip;
    }
    drawn
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Shown {
    shift: [i32; 2],
    pad: [i32; 2],
    at: [i32; 4],
}

/// The uniforms of the generated frames of one real frame, each at its own
/// offset: they are written before the frame's one submission.
const STEP: u64 = 256;

/// How long a dragged window's images are kept after the last drag: who drags
/// one window after another has them made once.
const IDLE: Duration = Duration::from_secs(10);

/// What draws, for the window's format: made with the first frame generated,
/// so that a drag's first frame waits for none of it.
struct Passes {
    format: wgpu::TextureFormat,
    /// Empties the window's alpha.
    empty: wgpu::RenderPipeline,
    /// Lays the dragged windows on a generated frame.
    layout: wgpu::BindGroupLayout,
    pipeline: wgpu::RenderPipeline,
}

/// The images of a dragged window and its places, made at the first drag.
struct Drag {
    size: wgpu::Extent3d,
    /// The last frame with a drag.
    used: Instant,
    /// The real frame without the dragged windows, where they are and where
    /// they come from ([`Moving::way`]).
    under: wgpu::Texture,
    under_view: wgpu::TextureView,
    /// The dragged windows alone.
    moving: wgpu::TextureView,
    shown: wgpu::Buffer,
}

/// The windows over the generated frames.
#[derive(Default)]
pub(crate) struct FgInterface {
    passes: Option<Passes>,
    drag: Option<Drag>,
    /// A refusal of the video memory is tried again later; meanwhile a
    /// dragged window moves at the rate of the frames drawn.
    backoff: Backoff,
    /// This frame's dragged windows.
    moving: Option<Moving>,
    /// This frame's window image holds in its alpha what its interface covers.
    apart: bool,
}

/// A full-screen pass: `shader` (its `vs` and `fs`) into `format`, the
/// channels of `write_mask`.
fn full_screen(
    device: &wgpu::Device,
    shader: &str,
    layout: Option<&wgpu::BindGroupLayout>,
    format: wgpu::TextureFormat,
    write_mask: wgpu::ColorWrites,
) -> wgpu::RenderPipeline {
    use crate::pipeline_cache::CachedPipelines as _;
    let label = Some("frame gen interface");
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label,
        source: wgpu::ShaderSource::Wgsl(shader.into()),
    });
    let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label,
        bind_group_layouts: layout.map(Some).as_slice(),
        immediate_size: 0,
    });
    device.create_render_pipeline_cached(&wgpu::RenderPipelineDescriptor {
        label,
        layout: Some(&layout),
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
                write_mask,
            })],
        }),
        primitive: Default::default(),
        depth_stencil: None,
        multisample: Default::default(),
        multiview_mask: None,
        cache: None,
    })
}

/// A pass over what `view` holds.
fn over<'a>(encoder: &'a mut wgpu::CommandEncoder, view: &wgpu::TextureView) -> wgpu::RenderPass<'a> {
    encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some("frame gen interface"),
        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
            view,
            depth_slice: None,
            resolve_target: None,
            ops: wgpu::Operations {
                load: wgpu::LoadOp::Load,
                store: wgpu::StoreOp::Store,
            },
        })],
        depth_stencil_attachment: None,
        timestamp_writes: None,
        occlusion_query_set: None,
        multiview_mask: None,
    })
}

impl Passes {
    fn new(device: &wgpu::Device, format: wgpu::TextureFormat) -> Passes {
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
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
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
            ],
        });
        let shader = include_str!("shaders/fg_interface.wgsl");
        let pipeline = full_screen(device, shader, Some(&layout), format, wgpu::ColorWrites::ALL);
        let shader = include_str!("shaders/fg_interface_empty.wgsl");
        Passes {
            format,
            empty: full_screen(device, shader, None, format, wgpu::ColorWrites::ALPHA),
            layout,
            pipeline,
        }
    }
}

impl Drag {
    fn new(device: &wgpu::Device, size: wgpu::Extent3d, format: wgpu::TextureFormat, used: Instant) -> Drag {
        let under = image(
            device,
            "frame gen under a dragged window",
            size,
            format,
            wgpu::TextureUsages::COPY_DST,
        );
        let moving = image(
            device,
            "frame gen dragged window",
            size,
            format,
            wgpu::TextureUsages::RENDER_ATTACHMENT,
        );
        Drag {
            size,
            used,
            under_view: under.create_view(&Default::default()),
            under,
            moving: moving.create_view(&Default::default()),
            shown: device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("frame gen interface"),
                size: STEP * u64::from(crate::fg_count::FG_FRAMES_MOST),
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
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

/// Draws primitives into a view, its content kept or not: the renderer's
/// `draw_ui`.
type DrawUi<'a> = &'a dyn Fn(&mut wgpu::CommandEncoder, &wgpu::TextureView, &[ClippedPrimitive], wgpu::LoadOp<wgpu::Color>);

/// What is drawn over a generated frame laid under the windows, for the
/// passes that lay it there ([`FgInterface::over_generated`]): given the
/// image to draw into, the real frame before its interface and the generated
/// one. None for a frame shown as before.
pub(crate) type Over<'a> = Option<&'a mut dyn FnMut(&mut wgpu::CommandEncoder, [&wgpu::TextureView; 3])>;

/// The window's image a frame is drawn into.
pub(crate) struct Window<'a> {
    pub texture: &'a wgpu::Texture,
    pub view: &'a wgpu::TextureView,
    /// Nobody looks at its alpha once it is shown.
    pub opaque: bool,
}

impl FgInterface {
    /// A frame the next ones are generated to, its world and labels drawn in
    /// `window`, its HUD attachments and windows not yet: the alpha emptied,
    /// so that they leave there what they cover. Where that cannot be, the
    /// frame is shown as before. `lost`: the device is lost, which is not the
    /// memory's refusal.
    pub(crate) fn begin(
        &mut self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        window: &Window,
        moving: Option<Moving>,
        lost: bool,
    ) {
        self.none();
        let (size, format) = (window.texture.size(), window.texture.format());
        // (8 bits of alpha; an sRGB image would blend in another encoding
        // than the generated frame's values)
        let taken = matches!(format, wgpu::TextureFormat::Rgba8Unorm | wgpu::TextureFormat::Bgra8Unorm);
        if !enabled() || !taken || !window.opaque {
            return;
        }
        if self.passes.as_ref().is_some_and(|passes| passes.format != format) {
            (self.passes, self.drag) = (None, None);
        }
        let passes = self.passes.get_or_insert_with(|| Passes::new(device, format));
        let mut pass = over(encoder, window.view);
        pass.set_pipeline(&passes.empty);
        pass.draw(0..3, 0..1);
        drop(pass);
        self.apart = true;
        WANTED.store(true, Ordering::Relaxed);
        let now = Instant::now();
        self.let_go(size, now);
        // (a window image that cannot be copied: as the glass, not there)
        let Some(moving) = moving.filter(|_| window.texture.usage().contains(wgpu::TextureUsages::COPY_SRC)) else {
            return;
        };
        if let Some(drag) = &mut self.drag {
            drag.used = now;
        } else {
            if !self.backoff.ready(now) {
                return;
            }
            let (made, refused) = crate::gpu_alloc::scoped(device, || Drag::new(device, size, format, now));
            if refused {
                if !lost {
                    log::warn!(
                        "frame generation: the video memory refused the images of a dragged window: it moves with the frames drawn for now"
                    );
                    self.backoff.failed_try(now);
                }
                return;
            }
            self.backoff.succeeded();
            self.drag = Some(made);
        }
        self.moving = Some(moving);
    }

    /// The images of a dragged window go once no drag has used them for
    /// [`IDLE`], or the window has another `size`.
    fn let_go(&mut self, size: wgpu::Extent3d, now: Instant) {
        self.rest(now);
        self.drag.take_if(|drag| drag.size != size);
    }

    /// The same for every frame, one that is not laid under its windows too:
    /// a modal's blur can stay over the view for as long as it is open.
    pub(crate) fn rest(&mut self, now: Instant) {
        self.drag.take_if(|drag| now.duration_since(drag.used) > IDLE);
    }

    /// The windows drawn into the window's image by `draw`, once; the
    /// dragged ones also alone, and what is under them kept. The image holds
    /// what it would without a drag: nothing that changes its turn touches
    /// what it passes ([`take_moving`]).
    pub(crate) fn draw(&self, encoder: &mut wgpu::CommandEncoder, window: &Window, primitives: &mut [ClippedPrimitive], draw: DrawUi) {
        let (Some(moving), Some(drag)) = (&self.moving, &self.drag) else {
            draw(encoder, window.view, primitives, wgpu::LoadOp::Load);
            return;
        };
        let everywhere = egui::Rect::EVERYTHING;
        let before = |i| i < moving.over.unwrap_or(usize::MAX) && !moving.has(i);
        only(primitives, everywhere, before, |p| {
            draw(encoder, window.view, p, wgpu::LoadOp::Load);
        });
        if let Some([x, y, width, height]) = moving.way_in(drag.size) {
            let origin = wgpu::Origin3d { x, y, z: 0 };
            let part = |texture| wgpu::TexelCopyTextureInfo {
                texture,
                mip_level: 0,
                origin,
                aspect: wgpu::TextureAspect::All,
            };
            let size = wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            };
            encoder.copy_texture_to_texture(part(window.texture), part(&drag.under), size);
        }
        only(
            primitives,
            everywhere,
            |i| !before(i),
            |p| {
                draw(encoder, window.view, p, wgpu::LoadOp::Load);
            },
        );
        only(
            primitives,
            everywhere,
            |i| moving.has(i),
            |p| {
                draw(encoder, &drag.moving, p, wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT));
            },
        );
    }

    /// A frame none is generated with, or shown as before.
    pub(crate) fn none(&mut self) {
        (self.apart, self.moving) = (false, None);
    }

    /// Whether this frame's window image holds in its alpha what its
    /// interface covers.
    pub(crate) fn apart(&self) -> bool {
        self.apart
    }

    /// The dragged windows on the `nth` of `count` generated frames (from 1),
    /// in `target` (the window's format), where the real frame's windows were
    /// laid over it: drawn again there, each at its place on this frame.
    /// `world` and `between`: the real frame before its interface, and the
    /// generated one. `draw` draws what is over the dragged windows.
    pub(crate) fn over_generated(
        &self,
        (device, queue): (&wgpu::Device, &wgpu::Queue),
        encoder: &mut wgpu::CommandEncoder,
        [target, world, between]: [&wgpu::TextureView; 3],
        nth: (u32, u32),
        primitives: Option<&mut [ClippedPrimitive]>,
        draw: DrawUi,
    ) {
        let (Some(moving), Some(drag), Some(passes)) = (&self.moving, &self.drag, &self.passes) else {
            return;
        };
        let Some([x, y, width, height]) = moving.way_in(drag.size) else {
            return;
        };
        let at = STEP * u64::from((nth.0 - 1).min(crate::fg_count::FG_FRAMES_MOST - 1));
        let shown = Shown {
            shift: behind(moving.went, nth),
            pad: [0; 2],
            at: moving.at,
        };
        queue.write_buffer(&drag.shown, at, bytemuck::bytes_of(&shown));
        let view = |binding, view| wgpu::BindGroupEntry {
            binding,
            resource: wgpu::BindingResource::TextureView(view),
        };
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("frame gen interface"),
            layout: &passes.layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                        buffer: &drag.shown,
                        offset: 0,
                        size: wgpu::BufferSize::new(size_of::<Shown>() as u64),
                    }),
                },
                view(1, &drag.under_view),
                view(2, world),
                view(3, between),
                view(4, &drag.moving),
            ],
        });
        let mut pass = over(encoder, target);
        pass.set_scissor_rect(x, y, width, height);
        pass.set_pipeline(&passes.pipeline);
        pass.set_bind_group(0, &group, &[at as u32]);
        pass.draw(0..3, 0..1);
        drop(pass);
        if let (Some(over), Some(primitives)) = (moving.over, primitives) {
            only(
                primitives,
                moving.way_points(),
                |i| i >= over && !moving.has(i),
                |p| {
                    draw(encoder, target, p, wgpu::LoadOp::Load);
                },
            );
        }
    }

    /// Frame generation is off: the images go, their memory the world's.
    pub(crate) fn free(&mut self) {
        self.drag = None;
        self.none();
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
        /// the frame before was never drawn
        dropped: bool,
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
                dropped: false,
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
            let dropped = self.dropped;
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
                dragged.mark(&ctx, dropped);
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
            // from where the last frame had it
            let from = window.union(window.translate(vec2(-16.0, -4.0)));
            assert!(moving.way_points().contains_rect(from), "{:?} in {from:?}", moving.way);
            assert!(from.expand(1.0).contains_rect(moving.way_points()), "{:?} in {from:?}", moving.way);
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
    fn a_dragged_window_stays_after_a_frame_that_was_not_drawn() {
        for twice in [false, true] {
            let mut desk = Desk::new();
            desk.twice = twice;
            let on = |desk: &mut Desk, x: f32| desk.to(TITLE + vec2(x, 0.0)).1.map(|m| m.went);
            desk.press(TITLE);
            on(&mut desk, 10.0);
            assert_eq!(on(&mut desk, 20.0), Some([10, 0]), "two passes: {twice}");
            // the frame at 40 never reached the screen: the one at 60 is not
            // between 40 and 60 there
            on(&mut desk, 40.0);
            desk.dropped = true;
            assert_eq!(on(&mut desk, 60.0), None, "two passes: {twice}");
            desk.dropped = false;
            assert_eq!(on(&mut desk, 70.0), Some([10, 0]), "two passes: {twice}");
        }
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
    fn the_way_is_cut_to_the_image() {
        let size = wgpu::Extent3d {
            width: 100,
            height: 50,
            depth_or_array_layers: 1,
        };
        let way = |way| {
            let moving = Moving {
                windows: Vec::new(),
                went: [1, 0],
                at: way,
                over: None,
                way,
                scale: 2.0,
            };
            moving.way_in(size)
        };
        assert_eq!(way([10, 20, 30, 45]), Some([10, 20, 20, 25]));
        assert_eq!(way([-10, -20, 130, 145]), Some([0, 0, 100, 50]));
        assert_eq!(way([100, 20, 130, 45]), None, "beside it");
        assert_eq!(way([-30, 20, 0, 45]), None, "on its other side");
    }

    #[test]
    fn what_is_left_out_of_a_draw_comes_back() {
        let quad = |x: f32| ClippedPrimitive {
            clip_rect: Rect::from_min_size(pos2(x, 0.0), vec2(5.0, 5.0)),
            primitive: Primitive::Mesh(egui::Mesh::default()),
        };
        let mut primitives = [quad(0.0), quad(10.0), quad(20.0)];
        let before = primitives.each_ref().map(|p| p.clip_rect);
        let within = Rect::from_min_max(pos2(12.0, -9.0), pos2(99.0, 2.0));
        let clips = |p: &[ClippedPrimitive]| p.iter().map(|p| p.clip_rect).collect::<Vec<_>>();
        let drawn = only(&mut primitives, Rect::EVERYTHING, |i| i == 1, clips);
        assert_eq!(drawn, [Rect::NOTHING, before[1], Rect::NOTHING]);
        let drawn = only(&mut primitives, within, |i| i == 1, clips);
        assert_eq!(drawn[1], Rect::from_min_max(pos2(12.0, 0.0), pos2(15.0, 2.0)));
        assert_eq!(primitives.each_ref().map(|p| p.clip_rect), before);
    }

    const SIDE: u32 = 64;
    const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;

    /// A dragged window's images outlive a drag by a while, not by the rest of
    /// the run, and what draws them is there before the first drag.
    #[test]
    fn a_dragged_windows_images_go_once_idle_gpu() {
        let _gpu = crate::test_gpu::lock();
        let Some((device, _queue)) = crate::test_gpu::device() else {
            return;
        };
        let size = |width| wgpu::Extent3d {
            width,
            height: SIDE,
            depth_or_array_layers: 1,
        };
        let usage = wgpu::TextureUsages::COPY_SRC | wgpu::TextureUsages::RENDER_ATTACHMENT;
        let texture = image(&device, "window", size(SIDE), FORMAT, usage);
        let view = texture.create_view(&Default::default());
        let window = Window {
            texture: &texture,
            view: &view,
            opaque: true,
        };
        let moving = || Moving {
            windows: Vec::new(),
            went: [1, 0],
            at: [0, 0, 8, 8],
            over: None,
            way: [0, 0, 8, 8],
            scale: 1.0,
        };
        let mut windows = FgInterface::default();
        let frame = |windows: &mut FgInterface, moving| {
            let mut encoder = device.create_command_encoder(&Default::default());
            windows.begin(&device, &mut encoder, &window, moving, false);
        };
        frame(&mut windows, None);
        assert!(windows.passes.is_some() && windows.drag.is_none(), "no drag yet");
        frame(&mut windows, Some(moving()));
        let first = windows.drag.as_ref().map(|d| d.used).expect("dragged");
        frame(&mut windows, Some(moving()));
        let used = windows.drag.as_ref().map(|d| d.used).expect("dragged on");
        assert!(used > first, "used again");
        frame(&mut windows, None);
        assert_eq!(windows.drag.as_ref().map(|d| d.used), Some(used), "kept for the next drag");
        windows.let_go(size(SIDE), used + IDLE);
        assert!(windows.drag.is_some(), "not yet idle");
        windows.let_go(size(SIDE), used + IDLE + Duration::from_millis(1));
        assert!(windows.drag.is_none(), "idle");
        frame(&mut windows, Some(moving()));
        assert!(windows.drag.is_some(), "dragged again");
        windows.let_go(size(SIDE * 2), used);
        assert!(windows.drag.is_none(), "the window resized");
        // under a modal's blur no frame begins: they go all the same
        frame(&mut windows, Some(moving()));
        let used = windows.drag.as_ref().map(|d| d.used).expect("dragged again");
        windows.none();
        windows.rest(used + IDLE);
        assert!(windows.drag.is_some(), "not yet idle under the blur");
        windows.rest(used + IDLE + Duration::from_millis(1));
        assert!(windows.drag.is_none(), "idle under the blur");
    }

    /// The three shaders that lay the real frame's interface over a generated
    /// one do it by the same rule.
    #[test]
    fn the_rule_is_the_same_in_every_shader() {
        let rule = |shader: &'static str| {
            let from = shader.find("fn over_generated").expect("the rule");
            let to = from + shader[from..].find("\n}").expect("its end");
            shader[from..to].replace("\r\n", "\n")
        };
        let here = rule(include_str!("shaders/fg_interface.wgsl"));
        assert_eq!(here, rule(include_str!("shaders/dlss_fg_mix.wgsl")));
        assert_eq!(here, rule(include_str!("shaders/frame_gen_present.wgsl")));
    }

    /// egui's pass for the tests.
    fn egui_pass(
        egui: &egui_wgpu::Renderer,
        sd: &egui_wgpu::ScreenDescriptor,
        encoder: &mut wgpu::CommandEncoder,
        view: &wgpu::TextureView,
        primitives: &[ClippedPrimitive],
        load: wgpu::LoadOp<wgpu::Color>,
    ) {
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
        egui.render(&mut pass.forget_lifetime(), primitives, sd);
    }

    /// The generated frame laid under the windows (dlss_fg.rs, `present_into`).
    fn lay(encoder: &mut wgpu::CommandEncoder, view: &wgpu::TextureView, pipeline: &wgpu::RenderPipeline, group: &wgpu::BindGroup) {
        let mut pass = over(encoder, view);
        pass.set_pipeline(pipeline);
        pass.set_bind_group(0, group, &[]);
        pass.draw(0..3, 0..1);
    }

    /// The frames as shown, on a GPU: a world that is one colour on the real
    /// frame and another on the generated one, two HUD attachments, a window
    /// that stays with a soft shadow, and a dragged one.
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
        let all = wgpu::TextureUsages::COPY_DST | wgpu::TextureUsages::COPY_SRC | wgpu::TextureUsages::RENDER_ATTACHMENT;
        let filled = |pixel: &dyn Fn(u32, u32) -> [u8; 4]| {
            let texture = image(&device, "filled", size, FORMAT, all);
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
            let view = texture.create_view(&Default::default());
            (texture, view)
        };
        let (real, generated) = ([200, 40, 40, 255], [40, 200, 40, 255]);
        let world = filled(&|_, _| real);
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
        let glow = egui::Color32::from_rgba_premultiplied(20, 10, 30, 0);
        let glassy = egui::Color32::from_rgba_unmultiplied(10, 10, 250, 128);
        let mut primitives = [
            // the HUD attachments, one seen through, under the window's shadow
            quad(square(0.0, 0.0, 8.0), egui::Color32::BLUE),
            quad(square(10.0, 0.0, 14.0), glassy),
            quad(square(20.0, 0.0, 16.0), shadow),
            quad(square(24.0, 4.0, 8.0), egui::Color32::WHITE),
            quad(square(40.0, 40.0, 10.0), egui::Color32::YELLOW),
            // (glued to it, partly outside)
            quad(square(58.0, 28.0, 10.0), egui::Color32::YELLOW),
            // over the dragged one, and past where it goes
            quad(square(38.0, 48.0, 4.0), egui::Color32::WHITE),
            quad(Rect::from_min_max(pos2(44.0, 42.0), pos2(48.0, 62.0)), shadow),
            // light added to what is under it
            quad(square(10.0, 60.0, 4.0), glow),
            quad(square(24.0, 10.0, 4.0), glow),
        ];
        let huds = 2;
        let sd = egui_wgpu::ScreenDescriptor {
            size_in_pixels: [SIDE, SIDE],
            pixels_per_point: 1.0,
        };
        let dragged = Moving {
            windows: vec![4..5, 5..6],
            went: [16, 0],
            at: [40, 28, 68, 50],
            over: Some(6),
            way: [24, 28, 68, 50],
            scale: 1.0,
        };
        let draw =
            |egui: &egui_wgpu::Renderer, encoder: &mut wgpu::CommandEncoder, view: &wgpu::TextureView, p: &[ClippedPrimitive], load| {
                egui_pass(egui, &sd, encoder, view, p, load);
            };
        let read = |encoder: &mut wgpu::CommandEncoder, shown: &wgpu::Texture| {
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
        };
        for moving in [None, Some(dragged)] {
            let drags = moving.is_some();
            let plain = filled(&|_, _| real);
            let (window, view) = filled(&|_, _| real);
            let target = Window {
                texture: &window,
                view: &view,
                opaque: true,
            };
            let mut encoder = device.create_command_encoder(&Default::default());
            let mut commands = egui.update_buffers(&device, &queue, &mut encoder, &primitives, &sd);
            let draw = |encoder: &mut wgpu::CommandEncoder, view: &wgpu::TextureView, p: &[ClippedPrimitive], load| {
                draw(&egui, encoder, view, p, load);
            };
            draw(&mut encoder, &plain.1, &primitives, wgpu::LoadOp::Load);
            let plainly = read(&mut encoder, &plain.0);
            let mut windows = FgInterface::default();
            windows.begin(&device, &mut encoder, &target, moving, false);
            assert!(windows.apart());
            assert_eq!(windows.moving.is_some(), drags);
            only(
                &mut primitives,
                Rect::EVERYTHING,
                |i| i < huds,
                |p| {
                    draw(&mut encoder, &view, p, wgpu::LoadOp::Load);
                },
            );
            let clips = primitives.each_ref().map(|p| p.clip_rect);
            for hud in &mut primitives[..huds] {
                hud.clip_rect = Rect::NOTHING;
            }
            windows.draw(&mut encoder, &target, &mut primitives, &draw);
            let drawn = read(&mut encoder, &window);
            // both frames of 3x in one submission, each with its own place,
            // then one whose world did not move
            let mixes = [&between.1, &world.1].map(|between| crate::dlss_fg::mix(&device, [&view, &world.1, between], FORMAT));
            let shown: Vec<_> = [(&between.1, &mixes[0], 1), (&between.1, &mixes[0], 2), (&world.1, &mixes[1], 1)]
                .into_iter()
                .map(|(between, ([_, apart], group, _), nth)| {
                    let (shown, shown_view) = filled(&|_, _| [9; 4]);
                    lay(&mut encoder, &shown_view, apart, group);
                    windows.over_generated(
                        (&device, &queue),
                        &mut encoder,
                        [&shown_view, &world.1, between],
                        (nth, 2),
                        Some(&mut primitives),
                        &draw,
                    );
                    read(&mut encoder, &shown)
                })
                .collect();
            for (p, clip) in primitives.iter_mut().zip(clips) {
                p.clip_rect = clip;
            }
            commands.push(encoder.finish());
            queue.submit(commands);
            let pixels = |buffer| crate::test_gpu::read::<[u8; 4]>(&device, &queue, buffer);
            let (plainly, drawn) = (pixels(&plainly), pixels(&drawn));
            let color = |p: &[u8; 4]| [p[0], p[1], p[2]];
            // the real frame: to the bit what it is without frame generation
            assert!(
                plainly.iter().map(color).eq(drawn.iter().map(color)),
                "drag {drags}: the real frame"
            );
            let index = |x: u32, y: u32| (y * SIDE + x) as usize;
            assert_eq!(drawn[index(60, 10)][3], 0, "nothing covers the world");
            assert_eq!(drawn[index(26, 6)][3], 255, "a window does");
            if !drags {
                // a world that did not move: the real frame, to the bit
                let still = pixels(&shown[2]);
                let same = still.iter().zip(&drawn).all(|(a, b)| color(a) == color(b) && a[3] == 255);
                assert!(same, "a still world");
            }
            for (nth, read) in shown[..2].iter().enumerate() {
                let pixels = pixels(read);
                let near = |x, y, wanted: [u8; 4], what: &str| {
                    let got = pixels[index(x, y)];
                    let far = got.iter().zip(&wanted).map(|(a, b)| a.abs_diff(*b)).max();
                    assert!(far <= Some(1), "{what} on frame {nth}, drag {drags}: {got:?}, not {wanted:?}");
                };
                near(60, 20, generated, "the world");
                near(4, 4, [0, 0, 255, 255], "the HUD attachment");
                near(12, 62, [60, 210, 70, 255], "a glow that covers nothing");
                near(26, 11, [255, 255, 255, 255], "the glow on a window");
                near(26, 6, [255; 4], "the window that stays");
                // the shadow darkens the generated frame's own world: it showed
                // the real frame's, a strip of another moment around the window
                near(34, 1, [20, 100, 20, 255], "the shadow");
                // (5, 5 and 125 of its own)
                near(12, 2, [25, 105, 145, 255], "the HUD attachment seen through");
                near(21, 2, [12, 52, 73, 255], "the shadow over it");
                let yellow = [255, 255, 0, 255];
                // over the dragged window: it stays, drawn once where the
                // window does not pass
                near(40, 50, [255; 4], "what is over it stays");
                near(46, 56, [20, 100, 20, 255], "a shadow over it, past its way");
                if !drags {
                    near(42, 44, yellow, "a window");
                    continue;
                }
                // 16 pixels in three steps: 11, then 5, short of its place
                let left = [11, 5][nth];
                near(40 - left, 44, yellow, "the dragged window");
                near(49 - left, 41, yellow, "the dragged window's other side");
                near(39 - left, 44, generated, "the world before it");
                near(50 - left, 41, generated, "the world it left");
                // what the viewer's edge cuts off is not drawn: on its way the
                // window still reaches its own side
                near(58 - left, 32, yellow, "the window over the edge");
                near((67 - left).min(SIDE - 1), 32, yellow, "its side over the edge");
                if 68 - left < SIDE {
                    near(68 - left, 32, generated, "the world beside it");
                }
            }
        }
    }

    /// Glass, a menu over it and a softened view read the window's image while
    /// its alpha fills: the real frame is to the bit what it is with the
    /// alpha left alone.
    #[test]
    fn glass_draws_the_same_over_an_empty_alpha_gpu() {
        let _gpu = crate::test_gpu::lock();
        let Some((device, queue)) = crate::test_gpu::device() else {
            return;
        };
        let size = wgpu::Extent3d {
            width: SIDE,
            height: SIDE,
            depth_or_array_layers: 1,
        };
        let sd = egui_wgpu::ScreenDescriptor {
            size_in_pixels: [SIDE, SIDE],
            pixels_per_point: 1.0,
        };
        let mut egui = egui_wgpu::Renderer::new(&device, FORMAT, Default::default());
        let white = egui::ColorImage::filled([1, 1], egui::Color32::WHITE);
        let texture = egui::TextureId::User(9);
        egui.update_texture(&device, &queue, texture, &egui::epaint::ImageDelta::full(white, Default::default()));
        let quad = |at: Rect, color| {
            let mut mesh = egui::Mesh::with_texture(texture);
            mesh.add_rect_with_uv(at, Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0)), color);
            ClippedPrimitive {
                clip_rect: Rect::EVERYTHING,
                primitive: Primitive::Mesh(mesh),
            }
        };
        let region = |shape: egui::Shape| {
            let callback = match shape {
                egui::Shape::Callback(callback) => callback,
                egui::Shape::Vec(shapes) => match &shapes[0] {
                    egui::Shape::Callback(callback) => callback.clone(),
                    other => panic!("{other:?}"),
                },
                other => panic!("{other:?}"),
            };
            ClippedPrimitive {
                clip_rect: Rect::EVERYTHING,
                primitive: Primitive::Callback(callback),
            }
        };
        let rect = |x: f32, y: f32, w: f32, h: f32| Rect::from_min_size(pos2(x, y), vec2(w, h));
        let tint = egui::Color32::from_rgba_unmultiplied(20, 30, 60, 120);
        let made = || {
            vec![
                // a shadow, a window of glass on it, its text
                quad(rect(4.0, 4.0, 40.0, 40.0), egui::Color32::from_black_alpha(60)),
                region(crate::ui_glass::glass_region(rect(8.0, 8.0, 32.0, 32.0), 6.0, 0.9, 1.0)),
                quad(rect(8.0, 8.0, 32.0, 32.0), tint),
                quad(rect(12.0, 12.0, 9.0, 3.0), egui::Color32::WHITE),
                // a menu over it and past it
                region(crate::ui_glass::glass_panel_over(
                    rect(24.0, 20.0, 32.0, 20.0),
                    4.0,
                    tint,
                    0.8,
                    egui::Color32::BLACK,
                )),
                quad(rect(24.0, 20.0, 32.0, 20.0), tint),
                // and a softened view over all
                region(crate::ui_soft::soften(rect(2.0, 2.0, 60.0, 60.0), 0.4)),
                quad(rect(30.0, 30.0, 6.0, 6.0), egui::Color32::RED),
            ]
        };
        let glass = crate::ui_glass::Glass::new(
            &device,
            &mut egui,
            std::sync::Arc::new(crate::ui_blur::Blur::new(&device, FORMAT, [SIDE, SIDE], 1.0)),
        );
        let mut soft = crate::ui_soft::UiSoft::new(&device, FORMAT);
        let pyramid = soft.make(&device, [SIDE, SIDE]);
        soft.keep(Some(pyramid));
        let frames = [false, true].map(|apart| {
            let usage = wgpu::TextureUsages::COPY_DST | wgpu::TextureUsages::COPY_SRC | wgpu::TextureUsages::RENDER_ATTACHMENT;
            let texture = image(&device, "window", size, FORMAT, usage);
            let data: Vec<u8> = (0..SIDE * SIDE)
                .flat_map(|i| [(i * 7 % 251) as u8, (i / SIDE * 3) as u8, (i % 61 * 4) as u8, 255])
                .collect();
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
            let view = texture.create_view(&Default::default());
            let window = Window {
                texture: &texture,
                view: &view,
                opaque: true,
            };
            // (as the renderer draws them: resolved, uploaded, then in parts,
            // each blurring what is under it)
            let mut primitives = made();
            let (menu, over) = crate::ui_glass::over(&primitives, 1.0, [SIDE, SIDE]).expect("the menu");
            glass.resolve(&mut primitives, 1.0, glass.texture);
            let (softened, under) = soft.resolve(&queue, &mut primitives, 1.0).expect("the softened view");
            let mut encoder = device.create_command_encoder(&Default::default());
            let mut commands = egui.update_buffers(&device, &queue, &mut encoder, &primitives, &sd);
            let mut windows = FgInterface::default();
            if apart {
                windows.begin(&device, &mut encoder, &window, None, false);
            }
            assert_eq!(windows.apart(), apart);
            glass.encode(&mut encoder, &texture, windows.apart());
            for (first, soften) in [(menu, false), (softened, true)] {
                egui_pass(&egui, &sd, &mut encoder, &view, &primitives[..first], wgpu::LoadOp::Load);
                if soften {
                    soft.encode(&mut encoder, &texture, under);
                } else {
                    glass.encode_over(&mut encoder, &texture, over, windows.apart());
                }
                for primitive in &mut primitives[..first] {
                    primitive.clip_rect = Rect::NOTHING;
                }
            }
            windows.draw(&mut encoder, &window, &mut primitives, &|encoder, view, p, load| {
                egui_pass(&egui, &sd, encoder, view, p, load);
            });
            let read = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("read"),
                size: u64::from(SIDE * SIDE * 4),
                usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::COPY_SRC | wgpu::BufferUsages::STORAGE,
                mapped_at_creation: false,
            });
            encoder.copy_texture_to_buffer(
                texture.as_image_copy(),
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
            commands.push(encoder.finish());
            queue.submit(commands);
            crate::test_gpu::read::<[u8; 4]>(&device, &queue, &read)
        });
        let [alone, apart] = &frames;
        // without frame generation the alpha is left as it was
        assert!(alone.iter().all(|p| p[3] == 255), "the alpha is not touched");
        assert!(apart.iter().any(|p| p[3] < 255), "emptied for the generated frames");
        let differs = alone.iter().zip(apart).position(|(a, b)| a[..3] != b[..3]);
        let at = differs.map(|i| (i as u32 % SIDE, i as u32 / SIDE, alone[i], apart[i]));
        assert_eq!(at, None, "where, as it is without, with");
    }

    /// What the graphics card spends on a drawn frame's windows and on laying
    /// a generated frame under them, at 3840 x 2160, as before and with the
    /// windows over the generated frame: a run of its own, on a card that does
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
        let at = drawn_in(&primitives[end - 1]) * 2.0;
        let way = [at.min.x as i32 - 24, at.min.y as i32 - 8, at.max.x as i32, at.max.y as i32];
        let moving = Moving {
            windows: std::iter::once(end - 1..end).collect(),
            went: [24, 8],
            at: way,
            over: None,
            way,
            scale: 2.0,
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
        let usage = wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC;
        let images = ["window", "world", "between", "shown"].map(|name| image(&device, name, size, FORMAT, usage));
        let [view, world, between, shown] = images.each_ref().map(|image| image.create_view(&Default::default()));
        let ([before, apart], group, _) = crate::dlss_fg::mix(&device, [&view, &world, &between], FORMAT);
        let window = Window {
            texture: &images[0],
            view: &view,
            opaque: true,
        };
        println!("{}", adapter.get_info().name);
        // (in turns: the card's clock is the same for the three)
        let ways = [
            ("as before", false, false),
            ("windows over it", true, false),
            ("one dragged", true, true),
        ];
        let mut windows = ways.map(|_| FgInterface::default());
        let mut taken = ways.map(|_| [Vec::new(), Vec::new()]);
        for _ in 0..ROUNDS {
            for ((&(_, on, dragged), windows), taken) in ways.iter().zip(&mut windows).zip(&mut taken) {
                let mut encoder = device.create_command_encoder(&Default::default());
                let mut commands = egui.update_buffers(&device, &queue, &mut encoder, &primitives, &sd);
                let draw = |encoder: &mut wgpu::CommandEncoder, view: &wgpu::TextureView, p: &[ClippedPrimitive], load| {
                    egui_pass(&egui, &sd, encoder, view, p, load);
                };
                encoder.write_timestamp(&queries, 0);
                if on {
                    windows.begin(&device, &mut encoder, &window, dragged.then(|| moving.clone()), false);
                }
                windows.draw(&mut encoder, &window, &mut primitives, &draw);
                encoder.write_timestamp(&queries, 1);
                lay(&mut encoder, &shown, if on { &apart } else { &before }, &group);
                windows.over_generated(
                    (&device, &queue),
                    &mut encoder,
                    [&shown, &world, &between],
                    (1, 1),
                    Some(&mut primitives),
                    &draw,
                );
                encoder.write_timestamp(&queries, 2);
                encoder.resolve_query_set(&queries, 0..3, &resolved, 0);
                commands.push(encoder.finish());
                queue.submit(commands);
                let ticks: Vec<u64> = crate::test_gpu::read(&device, &queue, &resolved);
                let period = f64::from(queue.get_timestamp_period()) / 1e6;
                for (i, taken) in taken.iter_mut().enumerate() {
                    taken.push(ticks[i + 1].saturating_sub(ticks[i]) as f64 * period);
                }
            }
        }
        for ((name, ..), taken) in ways.iter().zip(taken) {
            let [drawn, laid] = taken.map(|mut all| {
                all.sort_by(f64::total_cmp);
                all[all.len() / 2]
            });
            println!("{name}: {drawn:.3} ms a drawn frame, {laid:.3} ms a generated frame");
        }
    }
}

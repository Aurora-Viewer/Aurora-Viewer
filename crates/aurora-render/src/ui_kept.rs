//! Meshes of the interface kept on the GPU between frames.
//!
//! A mesh painted through egui is copied twice on its way to the screen,
//! every frame: by the tessellator into the frame's primitives, then by
//! egui-wgpu into its vertex buffer. That is nothing for a window's few
//! hundred vertices. For the objects of a mini-map that shows a whole busy
//! region it was 0.37 ms of every frame (61 000 vertices, 300 frames a
//! second down to 275; a grid reading of 2026-12-11), and those vertices
//! are the same from one frame to the next: only where they go on the
//! screen changes, with the camera.
//!
//! Such a mesh is handed over once ([`Kept`]) and painted with [`paint`]:
//! the frame carries who paints it ([`Slot`]), which mesh it is and where
//! it goes ([`Place`]), not its vertices. The renderer uploads a mesh it
//! has not seen yet ([`UiKept::resolve`]) and draws it inside egui-wgpu's
//! pass, in its turn among the other shapes, with a pipeline of this module
//! (shaders/ui_kept.wgsl): the triangles and the colours egui-wgpu would
//! draw, placed by the vertex shader.
//!
//! Where that cannot be (the video memory refused its buffers, or a frame
//! drawn without the renderer's passes), the mesh is placed here and goes
//! to egui-wgpu like any other ([`flatten`]).

use crate::gpu_alloc::{Backoff, grow_upload_buffer, try_buffer};
use crate::pipeline_cache::CachedPipelines;
use bytemuck::{Pod, Zeroable};
use egui::emath::TSTransform;
use egui::epaint::{ClippedPrimitive, Primitive, Vertex};
use egui::{Mesh, Pos2, Rect, Vec2, pos2};
use std::collections::HashMap;
use std::collections::hash_map::Entry;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

/// How long the buffers of a slot that is no longer painted are kept: a
/// window closed for a moment finds them again.
const KEPT: Duration = Duration::from_secs(10);

/// What the buffers of a slot start with: a first mesh usually grows them.
const FIRST_VERTICES: u64 = 64 * 1024;
const FIRST_INDICES: u64 = 16 * 1024;

fn next_id() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

/// Where the points of a kept mesh go on the screen, in points of the
/// interface: its origin at `at`, a step of one along its x at `at + x`,
/// along its y at `at + y`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Place {
    pub at: Pos2,
    pub x: Vec2,
    pub y: Vec2,
}

impl Place {
    /// Where the point `p` of the mesh goes.
    pub fn of(&self, p: Pos2) -> Pos2 {
        pos2(
            self.at.x + p.x * self.x.x + p.y * self.y.x,
            self.at.y + p.x * self.x.y + p.y * self.y.y,
        )
    }

    /// This place on a layer that `layer` moves.
    fn through(self, layer: TSTransform) -> Place {
        Place {
            at: layer * self.at,
            x: self.x * layer.scaling,
            y: self.y * layer.scaling,
        }
    }
}

/// A mesh to keep on the GPU: what its vertices and their colours draw,
/// without a texture. Another mesh, however alike, is another `Kept`.
#[derive(Clone)]
pub struct Kept {
    id: u64,
    mesh: Arc<Mesh>,
}

impl Kept {
    pub fn new(mesh: Mesh) -> Kept {
        Kept {
            id: next_id(),
            mesh: Arc::new(mesh),
        }
    }

    pub fn mesh(&self) -> &Mesh {
        &self.mesh
    }
}

/// Who paints kept meshes, one at a time: the buffers that held its last
/// mesh hold the next one.
#[derive(Debug)]
pub struct Slot(u64);

impl Default for Slot {
    fn default() -> Slot {
        Slot(next_id())
    }
}

/// What a frame carries of a kept mesh.
struct Painted {
    slot: u64,
    kept: Kept,
    place: Place,
    /// The rectangle it was painted for, as the painter had it.
    rect: Rect,
    /// `Painter::opacity`: egui fades the colours of the shapes it knows,
    /// and leaves a callback as it is.
    opacity: f32,
}

impl Painted {
    /// Where the mesh goes in the frame. egui moves a layer once it is
    /// painted (the scale of the bars, a window that opens:
    /// `ClippedShape::transform_after_tessellation`), and of a callback it
    /// moves the rectangle alone: `shown`, which tells how the layer moved.
    /// None for a rectangle with no width, which shows nothing.
    fn shown(&self, shown: Rect) -> Option<Place> {
        let (was, now) = (self.rect.width(), shown.width());
        if !(was > 0.0 && now > 0.0 && now.is_finite()) {
            return None;
        }
        let scaling = now / was;
        let layer = TSTransform::new(shown.min.to_vec2() - self.rect.min.to_vec2() * scaling, scaling);
        Some(self.place.through(layer))
    }

    /// The mesh as egui-wgpu draws one: placed, and faded as egui fades.
    fn flat(&self, place: Place) -> Mesh {
        let mesh = &self.kept.mesh;
        Mesh {
            indices: mesh.indices.clone(),
            vertices: mesh
                .vertices
                .iter()
                .map(|v| Vertex {
                    pos: place.of(v.pos),
                    uv: v.uv,
                    color: if self.opacity < 1.0 {
                        v.color.gamma_multiply(self.opacity)
                    } else {
                        v.color
                    },
                })
                .collect(),
            texture_id: mesh.texture_id,
        }
    }
}

/// Paint `kept` in `rect`, each of its points where `place` puts it. What
/// the painter clips is clipped, and its opacity fades the mesh; a painter
/// that tints what it paints (a disabled `Ui`) cannot tint this: such a
/// mesh goes to it as a shape.
pub fn paint(painter: &egui::Painter, rect: Rect, slot: &Slot, kept: &Kept, place: Place) {
    if kept.mesh.is_empty() || !painter.is_visible() {
        return;
    }
    painter.add(egui::Shape::Callback(egui::PaintCallback {
        rect,
        callback: Arc::new(Painted {
            slot: slot.0,
            kept: kept.clone(),
            place,
            rect,
            opacity: painter.opacity(),
        }),
    }));
}

/// Whether two callbacks paint the same kept mesh at the same place; None
/// unless both are of this module (`outside::same_picture`).
pub(crate) fn same(a: &egui::PaintCallback, b: &egui::PaintCallback) -> Option<bool> {
    let (a, b) = (a.callback.downcast_ref::<Painted>()?, b.callback.downcast_ref::<Painted>()?);
    Some(a.slot == b.slot && a.kept.id == b.kept.id && a.place == b.place && a.opacity == b.opacity)
}

/// The primitive of a kept mesh, placed on the CPU.
fn flattened(painted: &Painted, shown: Rect) -> (Primitive, bool) {
    match painted.shown(shown) {
        Some(place) => (Primitive::Mesh(painted.flat(place)), true),
        None => (Primitive::Mesh(Mesh::default()), false),
    }
}

/// What a kept mesh of `primitive` is to become, and its callback's
/// rectangle; None for any other primitive.
fn painted_of(primitive: &Primitive) -> Option<(Arc<dyn std::any::Any + Send + Sync>, Rect)> {
    let Primitive::Callback(callback) = primitive else {
        return None;
    };
    callback
        .callback
        .is::<Painted>()
        .then(|| (callback.callback.clone(), callback.rect))
}

/// Every kept mesh of `primitives` as a mesh of the frame: for a frame
/// drawn without [`UiKept::resolve`]. egui-wgpu gets no callback it does
/// not know.
pub(crate) fn flatten(primitives: &mut [ClippedPrimitive]) {
    for p in primitives {
        let Some((callback, shown)) = painted_of(&p.primitive) else {
            continue;
        };
        let Some(painted) = callback.downcast_ref::<Painted>() else {
            continue;
        };
        let (primitive, drawn) = flattened(painted, shown);
        p.primitive = primitive;
        if !drawn {
            // (an empty mesh must have an empty clip, label_depth.rs)
            p.clip_rect = Rect::NOTHING;
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Locals {
    at: [f32; 2],
    x: [f32; 2],
    y: [f32; 2],
    /// The surface, in points.
    screen: [f32; 2],
    fade: [f32; 4],
}

/// The buffers of a slot.
struct Held {
    /// The mesh the buffers hold, if any.
    content: Option<u64>,
    count: u32,
    vertices: wgpu::Buffer,
    indices: wgpu::Buffer,
    vertex_backoff: Backoff,
    index_backoff: Backoff,
    locals: wgpu::Buffer,
    bind_group: wgpu::BindGroup,
    seen: Instant,
    /// The `resolve` that last wrote where the mesh goes: the buffers place
    /// it once a frame.
    placed: u64,
}

impl Held {
    /// None when the video memory refuses them.
    fn new(device: &wgpu::Device, layout: &wgpu::BindGroupLayout, now: Instant) -> Option<Held> {
        let buffer = |label: &str, size: u64, usage: wgpu::BufferUsages| {
            try_buffer(
                device,
                &wgpu::BufferDescriptor {
                    label: Some(label),
                    size,
                    usage: usage | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                },
            )
            .ok()
        };
        let locals = buffer("kept locals", std::mem::size_of::<Locals>() as u64, wgpu::BufferUsages::UNIFORM)?;
        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("kept"),
            layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: locals.as_entire_binding(),
            }],
        });
        Some(Held {
            content: None,
            count: 0,
            vertices: buffer("kept vertices", FIRST_VERTICES, wgpu::BufferUsages::VERTEX)?,
            indices: buffer("kept indices", FIRST_INDICES, wgpu::BufferUsages::INDEX)?,
            vertex_backoff: Backoff::default(),
            index_backoff: Backoff::default(),
            locals,
            bind_group,
            seen: now,
            placed: 0,
        })
    }
}

/// A kept mesh drawn inside egui-wgpu's pass. It holds what it draws with:
/// handles to the buffers of its slot, which stay alive with it.
struct Draw {
    pipeline: wgpu::RenderPipeline,
    bind_group: wgpu::BindGroup,
    vertices: wgpu::Buffer,
    indices: wgpu::Buffer,
    count: u32,
}

impl egui_wgpu::CallbackTrait for Draw {
    fn paint(&self, info: egui::PaintCallbackInfo, pass: &mut wgpu::RenderPass<'static>, _: &egui_wgpu::CallbackResources) {
        // egui-wgpu narrows the viewport to the callback's rectangle and
        // has set the scissor to its clip: the mesh is placed on the whole
        // surface, and clipped
        let [width, height] = info.screen_size_px;
        pass.set_viewport(0.0, 0.0, width as f32, height as f32, 0.0, 1.0);
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &self.bind_group, &[]);
        pass.set_vertex_buffer(0, self.vertices.slice(..));
        pass.set_index_buffer(self.indices.slice(..), wgpu::IndexFormat::Uint32);
        pass.draw_indexed(0..self.count, 0, 0..1);
    }
}

/// The kept meshes of the renderer.
pub(crate) struct UiKept {
    pipeline: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
    held: HashMap<u64, Held>,
    /// A slot whose buffers were refused: not tried again at every frame.
    refused: Backoff,
    /// Counts the calls of `resolve`.
    pass: u64,
}

impl UiKept {
    /// `format`: the surface the interface is drawn on, egui-wgpu's.
    pub fn new(device: &wgpu::Device, format: wgpu::TextureFormat) -> UiKept {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("kept"),
            source: wgpu::ShaderSource::Wgsl(include_str!("shaders/ui_kept.wgsl").into()),
        });
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("kept"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: wgpu::BufferSize::new(std::mem::size_of::<Locals>() as u64),
                },
                count: None,
            }],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("kept"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        // egui's vertex: position, texture coordinates (not read here), colour
        let (colour_at, stride) = (std::mem::offset_of!(Vertex, color) as u64, std::mem::size_of::<Vertex>() as u64);
        let pipeline = device.create_render_pipeline_cached(&wgpu::RenderPipelineDescriptor {
            label: Some("kept"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("vs_main"),
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: stride,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &[
                        wgpu::VertexAttribute {
                            format: wgpu::VertexFormat::Float32x2,
                            offset: 0,
                            shader_location: 0,
                        },
                        wgpu::VertexAttribute {
                            format: wgpu::VertexFormat::Uint32,
                            offset: colour_at,
                            shader_location: 1,
                        },
                    ],
                })],
                compilation_options: Default::default(),
            },
            // as egui-wgpu's own pipeline: no culling, one sample, no depth
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some(if format.is_srgb() { "fs_linear" } else { "fs_gamma" }),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    // egui's: premultiplied alpha
                    blend: Some(wgpu::BlendState {
                        color: wgpu::BlendComponent {
                            src_factor: wgpu::BlendFactor::One,
                            dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
                            operation: wgpu::BlendOperation::Add,
                        },
                        alpha: wgpu::BlendComponent {
                            src_factor: wgpu::BlendFactor::OneMinusDstAlpha,
                            dst_factor: wgpu::BlendFactor::One,
                            operation: wgpu::BlendOperation::Add,
                        },
                    }),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
                compilation_options: Default::default(),
            }),
            multiview_mask: None,
            cache: None,
        });
        UiKept {
            pipeline,
            layout,
            held: HashMap::new(),
            refused: Backoff::default(),
            pass: 0,
        }
    }

    /// Get the kept meshes of `primitives` ready for egui-wgpu's pass on a
    /// surface of `size` pixels: each becomes a callback of egui-wgpu that
    /// draws the buffers of its slot, uploaded here when the mesh is a new
    /// one, or a mesh of the frame when the memory has no room for them.
    /// Before `egui_wgpu::Renderer::update_buffers`.
    pub fn resolve(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        primitives: &mut [ClippedPrimitive],
        size: [u32; 2],
        pixels_per_point: f32,
    ) {
        let now = Instant::now();
        self.pass += 1;
        let screen = size.map(|side| side.max(1) as f32 / pixels_per_point);
        for p in primitives {
            let Some((callback, shown)) = painted_of(&p.primitive) else {
                continue;
            };
            let Some(painted) = callback.downcast_ref::<Painted>() else {
                continue;
            };
            let draw = painted
                .shown(shown)
                .and_then(|place| self.hold(device, queue, painted, place, screen, now));
            match draw {
                Some(draw) => p.primitive = Primitive::Callback(egui_wgpu::Callback::new_paint_callback(shown, draw)),
                None => {
                    let (primitive, drawn) = flattened(painted, shown);
                    p.primitive = primitive;
                    if !drawn {
                        // (an empty mesh must have an empty clip, label_depth.rs)
                        p.clip_rect = Rect::NOTHING;
                    }
                }
            }
        }
        self.held.retain(|_, held| now.duration_since(held.seen) < KEPT);
    }

    /// The buffers of the slot of `painted`, holding its mesh, and where it
    /// goes this frame; None when they cannot be made or grown, and for a
    /// slot painted a second time in the frame (its buffers say one place).
    fn hold(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        painted: &Painted,
        place: Place,
        screen: [f32; 2],
        now: Instant,
    ) -> Option<Draw> {
        let pass = self.pass;
        let held = match self.held.entry(painted.slot) {
            Entry::Occupied(held) => held.into_mut(),
            Entry::Vacant(free) => {
                if !self.refused.ready(now) {
                    return None;
                }
                let Some(held) = Held::new(device, &self.layout, now) else {
                    if !self.refused.waiting() {
                        log::warn!("kept interface mesh: out of video memory, drawn by the interface's own buffers for now");
                    }
                    self.refused.failed(now);
                    return None;
                };
                self.refused.succeeded();
                free.insert(held)
            }
        };
        held.seen = now;
        if held.placed == pass {
            return None;
        }
        if held.content != Some(painted.kept.id) {
            // (a buffer grown is a new one: what it held is gone)
            held.content = None;
            let mesh = &painted.kept.mesh;
            let (vertices, indices): (&[u8], &[u8]) = (bytemuck::cast_slice(&mesh.vertices), bytemuck::cast_slice(&mesh.indices));
            if !grow_upload_buffer(
                device,
                &mut held.vertices,
                &mut held.vertex_backoff,
                "kept vertices",
                vertices.len() as u64,
            ) || !grow_upload_buffer(
                device,
                &mut held.indices,
                &mut held.index_backoff,
                "kept indices",
                indices.len() as u64,
            ) {
                return None;
            }
            queue.write_buffer(&held.vertices, 0, vertices);
            queue.write_buffer(&held.indices, 0, indices);
            (held.content, held.count) = (Some(painted.kept.id), mesh.indices.len() as u32);
        }
        let locals = Locals {
            at: [place.at.x, place.at.y],
            x: [place.x.x, place.x.y],
            y: [place.y.x, place.y.y],
            screen,
            fade: [painted.opacity; 4],
        };
        queue.write_buffer(&held.locals, 0, bytemuck::bytes_of(&locals));
        held.placed = pass;
        Some(Draw {
            pipeline: self.pipeline.clone(),
            bind_group: held.bind_group.clone(),
            vertices: held.vertices.clone(),
            indices: held.indices.clone(),
            count: held.count,
        })
    }

    /// How many slots have buffers.
    #[cfg(test)]
    fn held(&self) -> usize {
        self.held.len()
    }
}

/// Whether `primitive` is a kept mesh that [`UiKept::resolve`] or
/// [`flatten`] has yet to take.
pub(crate) fn is_kept(primitive: &Primitive) -> bool {
    painted_of(primitive).is_some()
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::Color32;

    /// What [`UiKept::resolve`] leaves of a kept mesh it holds.
    fn drawn_by_egui(primitive: &Primitive) -> bool {
        matches!(primitive, Primitive::Callback(callback) if callback.callback.is::<egui_wgpu::Callback>())
    }

    /// A square of 10, a smaller one half see-through over its corner, and
    /// a triangle.
    fn mesh() -> Mesh {
        let mut mesh = Mesh::default();
        mesh.add_colored_rect(
            Rect::from_min_size(pos2(-5.0, -5.0), egui::vec2(10.0, 10.0)),
            Color32::from_rgb(200, 120, 40),
        );
        mesh.add_colored_rect(
            Rect::from_min_size(pos2(2.0, 2.0), egui::vec2(6.0, 6.0)),
            Color32::from_rgba_unmultiplied(20, 60, 220, 128),
        );
        mesh.add_triangle(0, 1, 2);
        mesh
    }

    /// A pass of 64 x 64 points that paints `frame`: its primitives, and
    /// the font atlas for the renderer that draws them.
    fn pass(frame: &dyn Fn(&egui::Painter)) -> (Vec<ClippedPrimitive>, egui::TexturesDelta) {
        let ctx = egui::Context::default();
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(64.0, 64.0))),
            ..Default::default()
        };
        let mut out = ctx.run_ui(input, |ui| frame(ui.painter()));
        let textures = std::mem::take(&mut out.textures_delta);
        (ctx.tessellate(out.shapes, out.pixels_per_point), textures)
    }

    /// The primitives of [`pass`], where no renderer takes the font atlas.
    fn painted(frame: impl Fn(&egui::Painter)) -> Vec<ClippedPrimitive> {
        let (primitives, mut textures) = pass(&frame);
        textures.clear();
        primitives
    }

    fn place() -> Place {
        // turned a quarter, twice as large, around (30, 20)
        Place {
            at: pos2(30.0, 20.0),
            x: egui::vec2(0.0, 2.0),
            y: egui::vec2(-2.0, 0.0),
        }
    }

    #[test]
    fn the_shader_is_valid() {
        let src = include_str!("shaders/ui_kept.wgsl");
        let module = match naga::front::wgsl::parse_str(src) {
            Ok(m) => m,
            Err(e) => panic!("{}", e.emit_to_string(src)),
        };
        let mut v = naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::all());
        if let Err(e) = v.validate(&module) {
            panic!("{}", e.emit_to_string(src));
        }
    }

    #[test]
    fn a_point_goes_where_its_place_puts_it() {
        let place = place();
        assert_eq!(place.of(pos2(0.0, 0.0)), pos2(30.0, 20.0));
        assert_eq!(place.of(pos2(5.0, 0.0)), pos2(30.0, 30.0));
        assert_eq!(place.of(pos2(0.0, 5.0)), pos2(20.0, 20.0));
        // on a layer shown at half its size from (10, 10)
        let half = place.through(TSTransform::new(egui::vec2(10.0, 10.0), 0.5));
        assert_eq!(half.of(pos2(5.0, 0.0)), pos2(25.0, 25.0));
    }

    #[test]
    fn a_frame_without_the_renderer_gets_the_mesh_placed_and_faded() {
        let rect = Rect::from_min_size(pos2(8.0, 8.0), egui::vec2(48.0, 48.0));
        let (slot, kept) = (Slot::default(), Kept::new(mesh()));
        let mut primitives = painted(|painter| {
            let mut faded = painter.clone();
            faded.set_opacity(0.5);
            paint(&faded, rect, &slot, &kept, place());
        });
        let at = primitives
            .iter()
            .position(|p| painted_of(&p.primitive).is_some())
            .expect("the callback");
        flatten(&mut primitives);
        let Primitive::Mesh(flat) = &primitives[at].primitive else {
            panic!("a mesh of the frame")
        };
        assert_eq!(flat.indices, kept.mesh().indices);
        for (v, kept) in flat.vertices.iter().zip(&kept.mesh().vertices) {
            assert_eq!(v.pos, place().of(kept.pos));
            assert_eq!(v.color, kept.color.gamma_multiply(0.5));
        }
        assert!(primitives[at].clip_rect.is_positive());
    }

    #[test]
    fn a_layer_that_egui_moves_takes_the_mesh_along() {
        let rect = Rect::from_min_size(pos2(8.0, 8.0), egui::vec2(48.0, 48.0));
        let painted = Painted {
            slot: 1,
            kept: Kept::new(mesh()),
            place: place(),
            rect,
            opacity: 1.0,
        };
        // as painted: where its place says
        assert_eq!(painted.shown(rect), Some(place()));
        // the layer drawn at one and a half its size, moved by (4, -2)
        let layer = TSTransform::new(egui::vec2(4.0, -2.0), 1.5);
        let moved = painted.shown(layer.mul_rect(rect)).expect("shown");
        for p in [pos2(0.0, 0.0), pos2(5.0, -3.0), pos2(-7.0, 2.5)] {
            let (got, expected) = (moved.of(p), layer * place().of(p));
            assert!((got - expected).length() < 1e-3, "{got:?} for {expected:?}");
        }
        // a rectangle with no width shows nothing, and never divides by it
        assert_eq!(painted.shown(Rect::from_min_size(pos2(8.0, 8.0), egui::vec2(0.0, 48.0))), None);
        let flat = Painted {
            rect: Rect::from_min_size(pos2(8.0, 8.0), egui::vec2(0.0, 48.0)),
            ..painted
        };
        assert_eq!(flat.shown(rect), None);
    }

    #[test]
    fn nothing_is_painted_of_an_empty_mesh_or_by_a_painter_that_shows_nothing() {
        let rect = Rect::from_min_size(pos2(8.0, 8.0), egui::vec2(48.0, 48.0));
        let slot = Slot::default();
        let primitives = painted(|painter| {
            paint(painter, rect, &slot, &Kept::new(Mesh::default()), place());
            let mut hidden = painter.clone();
            hidden.set_invisible();
            paint(&hidden, rect, &slot, &Kept::new(mesh()), place());
        });
        assert!(primitives.iter().all(|p| painted_of(&p.primitive).is_none()));
    }

    #[test]
    fn two_frames_show_the_same_picture_only_with_the_same_mesh_at_the_same_place() {
        let rect = Rect::from_min_size(pos2(8.0, 8.0), egui::vec2(48.0, 48.0));
        let (slot, kept) = (Slot::default(), Kept::new(mesh()));
        let callback = |kept: &Kept, place: Place| -> egui::PaintCallback {
            let primitives = painted(|painter| paint(painter, rect, &slot, kept, place));
            primitives
                .into_iter()
                .find_map(|p| match p.primitive {
                    Primitive::Callback(c) => Some(c),
                    Primitive::Mesh(_) => None,
                })
                .expect("the callback")
        };
        let first = callback(&kept, place());
        assert_eq!(same(&first, &callback(&kept, place())), Some(true));
        // moved with the camera
        let moved = Place {
            at: pos2(31.0, 20.0),
            ..place()
        };
        assert_eq!(same(&first, &callback(&kept, moved)), Some(false));
        // the same triangles made again are another mesh: the objects moved
        assert_eq!(same(&first, &callback(&Kept::new(mesh()), place())), Some(false));
        // nothing to say of a callback of another kind
        let other = egui::PaintCallback {
            rect,
            callback: Arc::new(()),
        };
        assert_eq!(same(&first, &other), None);
    }

    /// The pixels of a 64 x 64 surface after `primitives` are drawn on it
    /// by egui-wgpu, over a grey that shows what is see-through.
    fn drawn(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        egui: &mut egui_wgpu::Renderer,
        format: wgpu::TextureFormat,
        primitives: &[ClippedPrimitive],
    ) -> Vec<u8> {
        let sd = egui_wgpu::ScreenDescriptor {
            size_in_pixels: [64, 64],
            pixels_per_point: 1.0,
        };
        let size = wgpu::Extent3d {
            width: 64,
            height: 64,
            depth_or_array_layers: 1,
        };
        let target = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("kept mesh test"),
            size,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let view = target.create_view(&Default::default());
        let read = device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: crate::readback::readback_size(64 * 256),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder = device.create_command_encoder(&Default::default());
        let mut cmds = egui.update_buffers(device, queue, &mut encoder, primitives, &sd);
        {
            let mut pass = encoder
                .begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("egui"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &view,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color {
                                r: 0.2,
                                g: 0.2,
                                b: 0.2,
                                a: 1.0,
                            }),
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    ..Default::default()
                })
                .forget_lifetime();
            let jobs = crate::ui_frame::paint_jobs(primitives, crate::ui_frame::meshes_uploaded(primitives));
            egui.render(&mut pass, &jobs, &sd);
        }
        encoder.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture: &target,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyBufferInfo {
                buffer: &read,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(256),
                    rows_per_image: Some(64),
                },
            },
            size,
        );
        cmds.push(encoder.finish());
        queue.submit(cmds);
        read.slice(..).map_async(wgpu::MapMode::Read, |_| {});
        let _ = device.poll(wgpu::PollType::wait_indefinitely());
        read.slice(..).get_mapped_range().expect("mapped read-back").to_vec()
    }

    /// The primitives of a frame that paints `frame`, its font atlas given
    /// to `egui`, which draws no mesh without its texture.
    fn frame_of(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        egui: &mut egui_wgpu::Renderer,
        frame: &dyn Fn(&egui::Painter),
    ) -> Vec<ClippedPrimitive> {
        let (primitives, mut textures) = pass(frame);
        for (id, deltas) in &textures.set {
            for delta in deltas {
                egui.update_texture(device, queue, *id, delta);
            }
        }
        textures.clear();
        primitives
    }

    /// The mesh drawn from the buffers it is kept in is the picture
    /// egui-wgpu draws of it placed on the CPU, on a surface that is sRGB
    /// and on one that is not, turned, clipped and faded; it is uploaded
    /// once, however many frames show it; and a slot painted twice in a
    /// frame shows its mesh at both places.
    #[test]
    fn a_kept_mesh_is_drawn_as_egui_draws_it() {
        let _gpu = crate::test_gpu::lock();
        let instance = wgpu::Instance::default();
        let Ok(adapter) = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default())) else {
            return;
        };
        let (device, queue) = pollster::block_on(adapter.request_device(&Default::default())).expect("GPU device");
        let rect = Rect::from_min_size(pos2(4.0, 4.0), egui::vec2(40.0, 44.0));
        let turned = Place {
            at: pos2(22.5, 31.25),
            x: egui::vec2(1.7, 0.9),
            y: egui::vec2(-0.9, 1.7),
        };
        for format in [wgpu::TextureFormat::Rgba8Unorm, wgpu::TextureFormat::Rgba8UnormSrgb] {
            let mut egui = egui_wgpu::Renderer::new(&device, format, Default::default());
            let mut kept_meshes = UiKept::new(&device, format);
            let (slot, kept) = (Slot::default(), Kept::new(mesh()));
            // The frame drawn both ways: how many of its kept meshes were
            // drawn from their buffers.
            let mut both_ways = |what: &str, frame: &dyn Fn(&egui::Painter)| -> usize {
                let mut on_cpu = frame_of(&device, &queue, &mut egui, frame);
                flatten(&mut on_cpu);
                let expected = drawn(&device, &queue, &mut egui, format, &on_cpu);
                let mut on_gpu = frame_of(&device, &queue, &mut egui, frame);
                kept_meshes.resolve(&device, &queue, &mut on_gpu, [64, 64], 1.0);
                assert!(
                    on_gpu.iter().all(|p| !is_kept(&p.primitive)),
                    "nothing left for egui-wgpu to refuse"
                );
                let got = drawn(&device, &queue, &mut egui, format, &on_gpu);
                // (egui-wgpu dithers its own by less than a step of a
                // colour; and a pixel whose centre lies on a side may fall
                // on either side of it, placed by another arithmetic)
                let off = got.iter().zip(&expected).filter(|(a, b)| a.abs_diff(**b) > 2).count();
                assert!(off <= 8, "{format:?}, {what}: {off} channels differ");
                // and something of it is there: the orange of its square
                let seen = expected
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .filter(|p| p[0] > p[2].saturating_add(40))
                    .count();
                assert!(seen > 100, "{format:?}, {what}: {seen} pixels of the square");
                on_gpu.iter().filter(|p| drawn_by_egui(&p.primitive)).count()
            };
            for (what, opacity, place) in [("as it is", 1.0, place()), ("turned and faded", 0.5, turned)] {
                let from_buffers = both_ways(what, &|painter| {
                    // under it and over it, as a map's tiles and dots
                    painter.rect_filled(rect, 0.0, Color32::from_rgb(30, 70, 50));
                    let mut clipped = painter.with_clip_rect(rect);
                    clipped.set_opacity(opacity);
                    paint(&clipped, rect, &slot, &kept, place);
                    painter.circle_filled(pos2(30.0, 20.0), 7.0, Color32::from_rgb(240, 240, 250));
                });
                assert_eq!(from_buffers, 1, "{what}: drawn from its own buffers");
            }
            // twice in a frame: the buffers place one, the other is placed here
            let from_buffers = both_ways("twice", &|painter| {
                paint(painter, rect, &slot, &kept, place());
                paint(painter, rect, &slot, &kept, turned);
            });
            assert_eq!(from_buffers, 1, "one place a frame for the buffers of a slot");
            assert_eq!(kept_meshes.held(), 1);
            // a slot that is no longer painted lets its buffers go
            let later = Instant::now() + KEPT;
            kept_meshes.held.retain(|_, held| later.duration_since(held.seen) < KEPT);
            assert_eq!(kept_meshes.held(), 0);
        }
    }
}

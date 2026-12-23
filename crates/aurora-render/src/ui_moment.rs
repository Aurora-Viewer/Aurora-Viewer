//! The light of a moment: what a resident gave opens on one line of light
//! in the middle of the view (`ui::gift_moment` in the viewer). An Aurora
//! addition; nothing of it leaves this viewer.
//!
//! The spark, the line, the northern lights and the shade under them are
//! one procedural drawing (shaders/ui_moment.wgsl), in its turn among the
//! shapes of the interface: the viewer hands over where each of them is
//! this frame ([`paint`]) and the renderer turns it into a callback of
//! egui-wgpu ([`UiMoment::resolve`]). One moment is drawn at a time.

use crate::gpu_alloc::try_buffer;
use crate::pipeline_cache::CachedPipelines;
use bytemuck::{Pod, Zeroable};
use egui::epaint::{ClippedPrimitive, Primitive};
use egui::{Mesh, Pos2, Rect};
use std::sync::Arc;

/// What a frame shows of a moment. Positions are in points, the other
/// lengths in `unit`s; every amount goes from 0 to 1.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Moment {
    /// The middle of the line.
    pub centre: Pos2,
    pub pointer: Pos2,
    /// Points in one unit: the size of it all.
    pub unit: f32,
    pub half_line: f32,
    /// Seconds, for what moves by itself.
    pub time: f32,
    /// The spark: from, to, and the point its way bends toward.
    pub flight: [Pos2; 3],
    /// How far the spark is on its way, and its light.
    pub travel: f32,
    pub spark: f32,
    /// How far the line has run from its middle to its ends.
    pub split: f32,
    /// How high the northern lights stand.
    pub rise: f32,
    /// What is left of it all as it leaves.
    pub fade: f32,
    /// How far under the line the shade reaches, and its strength.
    pub shade_reach: f32,
    pub shade: f32,
    /// The gift's two colours (gamma-encoded), and how much of them.
    pub colours: [[f32; 3]; 2],
    pub coloured: f32,
    /// The picture whose edge is lit, the radius of its corners (points).
    pub picture: Rect,
    pub radius: f32,
    pub edge: f32,
    /// Where that light looks (radians, on the picture as a square), and how
    /// near the pointer is, 0 to 1.
    pub look: [f32; 2],
}

/// Draw `moment` in `rect`, under what the painter adds next.
pub fn paint(painter: &egui::Painter, rect: Rect, moment: Moment) {
    if painter.is_visible() {
        painter.add(egui::Shape::Callback(egui::PaintCallback {
            rect,
            callback: Arc::new(moment),
        }));
    }
}

fn moment_of(primitive: &Primitive) -> Option<Moment> {
    let Primitive::Callback(callback) = primitive else {
        return None;
    };
    callback.callback.downcast_ref::<Moment>().copied()
}

/// Take the moments out of a frame drawn without [`UiMoment::resolve`]:
/// egui-wgpu gets no callback it does not know.
pub(crate) fn skip(primitives: &mut [ClippedPrimitive]) {
    for p in primitives {
        if moment_of(&p.primitive).is_some() {
            hide(p);
        }
    }
}

fn hide(p: &mut ClippedPrimitive) {
    p.primitive = Primitive::Mesh(Mesh::default());
    // (an empty mesh must have an empty clip, label_depth.rs)
    p.clip_rect = Rect::NOTHING;
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Locals {
    scale: [f32; 4],
    centre: [f32; 4],
    flight: [f32; 4],
    bend: [f32; 4],
    stage: [f32; 4],
    shade: [f32; 4],
    first: [f32; 4],
    second: [f32; 4],
    picture: [f32; 4],
    look: [f32; 4],
}

impl Locals {
    fn new(m: &Moment, pixels_per_point: f32) -> Locals {
        let [from, to, bend] = m.flight;
        let half = m.picture.size() * 0.5;
        Locals {
            scale: [pixels_per_point, m.unit.max(1.0), m.time, 1.0],
            centre: [m.centre.x, m.centre.y, m.pointer.x, m.pointer.y],
            flight: [from.x, from.y, to.x, to.y],
            bend: [bend.x, bend.y, m.travel, m.spark],
            stage: [m.rise, m.split, m.fade, m.half_line.max(0.01)],
            shade: [m.shade_reach.max(0.01), m.shade, m.coloured, m.edge],
            first: [m.colours[0][0], m.colours[0][1], m.colours[0][2], half.y],
            second: [m.colours[1][0], m.colours[1][1], m.colours[1][2], 0.0],
            picture: [m.picture.center().x, m.picture.center().y, half.x, m.radius],
            look: [m.look[0], m.look[1], 0.0, 0.0],
        }
    }
}

struct Draw {
    pipeline: wgpu::RenderPipeline,
    bind_group: wgpu::BindGroup,
}

impl egui_wgpu::CallbackTrait for Draw {
    fn paint(&self, info: egui::PaintCallbackInfo, pass: &mut wgpu::RenderPass<'static>, _: &egui_wgpu::CallbackResources) {
        // a triangle over the whole surface; the scissor keeps the rectangle
        let [width, height] = info.screen_size_px;
        pass.set_viewport(0.0, 0.0, width as f32, height as f32, 0.0, 1.0);
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &self.bind_group, &[]);
        pass.draw(0..3, 0..1);
    }
}

pub(crate) struct UiMoment {
    pipeline: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
    /// Made with the first moment; None while the memory refuses it.
    locals: Option<(wgpu::Buffer, wgpu::BindGroup)>,
}

impl UiMoment {
    /// `format`: the surface the interface is drawn on, egui-wgpu's.
    pub fn new(device: &wgpu::Device, format: wgpu::TextureFormat) -> UiMoment {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("moment"),
            source: wgpu::ShaderSource::Wgsl(include_str!("shaders/ui_moment.wgsl").into()),
        });
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("moment"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: wgpu::BufferSize::new(std::mem::size_of::<Locals>() as u64),
                },
                count: None,
            }],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("moment"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = device.create_render_pipeline_cached(&wgpu::RenderPipelineDescriptor {
            label: Some("moment"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("vs_main"),
                buffers: &[],
                compilation_options: Default::default(),
            },
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some(if format.is_srgb() { "fs_linear" } else { "fs_gamma" }),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    // premultiplied alpha: light adds, the shade covers
                    blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
                compilation_options: Default::default(),
            }),
            multiview_mask: None,
            cache: None,
        });
        UiMoment {
            pipeline,
            layout,
            locals: None,
        }
    }

    /// Turn the moment of `primitives` into a callback of egui-wgpu. Its
    /// buffer says one place: a second one in the frame is not drawn.
    pub fn resolve(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, primitives: &mut [ClippedPrimitive], pixels_per_point: f32) {
        let mut drawn = false;
        for p in primitives {
            let Some(moment) = moment_of(&p.primitive) else {
                continue;
            };
            let Primitive::Callback(callback) = &p.primitive else {
                continue;
            };
            let shown = callback.rect;
            if drawn || !self.hold(device) {
                hide(p);
                continue;
            }
            let Some((buffer, bind_group)) = &self.locals else {
                continue;
            };
            queue.write_buffer(buffer, 0, bytemuck::bytes_of(&Locals::new(&moment, pixels_per_point)));
            drawn = true;
            let draw = Draw {
                pipeline: self.pipeline.clone(),
                bind_group: bind_group.clone(),
            };
            p.primitive = Primitive::Callback(egui_wgpu::Callback::new_paint_callback(shown, draw));
            p.clip_rect = p.clip_rect.intersect(shown);
        }
    }

    fn hold(&mut self, device: &wgpu::Device) -> bool {
        if self.locals.is_none()
            && let Ok(buffer) = try_buffer(
                device,
                &wgpu::BufferDescriptor {
                    label: Some("moment locals"),
                    size: std::mem::size_of::<Locals>() as u64,
                    usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                },
            )
        {
            let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("moment"),
                layout: &self.layout,
                entries: &[wgpu::BindGroupEntry {
                    binding: 0,
                    resource: buffer.as_entire_binding(),
                }],
            });
            self.locals = Some((buffer, bind_group));
        }
        self.locals.is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_shader_is_valid_and_takes_the_locals_as_they_are() {
        let src = include_str!("shaders/ui_moment.wgsl");
        let module = match naga::front::wgsl::parse_str(src) {
            Ok(m) => m,
            Err(e) => panic!("{}", e.emit_to_string(src)),
        };
        let mut v = naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::all());
        if let Err(e) = v.validate(&module) {
            panic!("{}", e.emit_to_string(src));
        }
        let span = module.types.iter().find_map(|(_, t)| match &t.inner {
            naga::TypeInner::Struct { span, .. } if t.name.as_deref() == Some("Locals") => Some(*span as usize),
            _ => None,
        });
        assert_eq!(span, Some(std::mem::size_of::<Locals>()));
    }

    #[test]
    fn a_frame_without_the_renderer_draws_nothing_of_it() {
        let moment = Moment {
            centre: Pos2::ZERO,
            pointer: Pos2::ZERO,
            unit: 900.0,
            half_line: 0.34,
            time: 0.0,
            flight: [Pos2::ZERO; 3],
            travel: 0.0,
            spark: 0.0,
            split: 1.0,
            rise: 1.0,
            fade: 1.0,
            shade_reach: 0.2,
            shade: 0.76,
            colours: [[1.0; 3]; 2],
            coloured: 0.0,
            picture: Rect::ZERO,
            radius: 4.0,
            edge: 1.0,
            look: [0.0; 2],
        };
        let rect = Rect::from_min_size(Pos2::ZERO, egui::vec2(10.0, 10.0));
        let mut primitives = vec![ClippedPrimitive {
            clip_rect: rect,
            primitive: Primitive::Callback(egui::PaintCallback {
                rect,
                callback: Arc::new(moment),
            }),
        }];
        skip(&mut primitives);
        assert!(matches!(&primitives[0].primitive, Primitive::Mesh(m) if m.is_empty()));
        assert!(!primitives[0].clip_rect.is_positive());
    }
}

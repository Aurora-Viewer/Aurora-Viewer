//! The light of a moment: what a resident gave opens on one line of light
//! in the middle of the view (`ui::gift_moment` in the viewer). An Aurora
//! addition; nothing of it leaves this viewer.
//!
//! The spark, the line, the northern lights and the shade under them are
//! one procedural drawing (shaders/ui_moment.wgsl), in its turn among the
//! shapes of the interface: the viewer hands over where each of them is
//! this frame ([`paint`]) and the renderer turns it into a callback of
//! egui-wgpu ([`UiMoment::resolve`]). One moment is drawn at a time.

use crate::gpu_alloc::{try_buffer, try_texture};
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

impl Moment {
    /// What is drawn of the line and round it: past it, nothing is left of
    /// the shade nor of the northern lights.
    fn stage_box(&self) -> Rect {
        let side = self.half_line * 1.9 * self.unit;
        Rect::from_min_max(
            self.centre - egui::vec2(side, 0.8 * self.unit),
            // (the shade is as long in points in a small view)
            self.centre + egui::vec2(side, SHADE_ENDS * self.shade_reach * self.unit),
        )
    }

    fn has_stage(&self) -> bool {
        self.fade > 0.0 && (self.rise > 0.0 || self.split > 0.0 || self.edge > 0.0)
    }

    fn has_spark(&self) -> bool {
        self.fade > 0.0 && self.spark > 0.001
    }

    /// The spark, its trail and what they shed.
    fn spark_box(&self) -> Rect {
        let [from, to, bend] = self.flight;
        let mut spark = Rect::NOTHING;
        for k in 0..=TRAIL {
            let t = (self.travel - TRAIL_LONG * k as f32 / TRAIL as f32).max(0.0);
            spark.extend_with(from.lerp(bend, t).lerp(bend.lerp(to, t), t));
        }
        spark.expand2(egui::vec2(0.3, 0.2) * self.unit)
    }
}

/// Draw `moment`, under what the painter adds next.
pub fn paint(painter: &egui::Painter, moment: Moment) {
    if painter.is_visible() && (moment.has_stage() || moment.has_spark()) {
        painter.add(egui::Shape::Callback(egui::PaintCallback {
            rect: painter.clip_rect(),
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
    stage_box: [f32; 4],
    spark_box: [f32; 4],
}

/// The table (`fs_table`): its texels along the line, a row for each sheet
/// of the northern lights and one for the spark's trail.
const TABLE: [u32; 2] = [512, 4];
const TABLE_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;

/// The steps of the trail, and how much of the way it is long.
const TRAIL: u32 = 30;
const TRAIL_LONG: f32 = 0.34;

const SPECKS: u32 = 18;

/// Where nothing is left of the shade under the line, for `shade_reach`.
const SHADE_ENDS: f32 = 2.2;

impl Locals {
    /// `size`: the surface's, in pixels.
    fn new(m: &Moment, size: [u32; 2], pixels_per_point: f32) -> Locals {
        let corners = |r: Rect| [r.min.x, r.min.y, r.max.x, r.max.y];
        let [width, height] = size.map(|n| n.max(1) as f32 / pixels_per_point);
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
            look: [m.look[0], m.look[1], width, height],
            stage_box: corners(m.stage_box()),
            spark_box: corners(m.spark_box()),
        }
    }
}

#[derive(Clone)]
struct Pipelines {
    table: wgpu::RenderPipeline,
    stage: wgpu::RenderPipeline,
    speck: wgpu::RenderPipeline,
    spark: wgpu::RenderPipeline,
}

/// Made with the first moment.
#[derive(Clone)]
struct Held {
    locals: wgpu::Buffer,
    table: wgpu::TextureView,
    fill: wgpu::BindGroup,
    draw: wgpu::BindGroup,
}

struct Draw {
    pipelines: Pipelines,
    held: Held,
    stage: bool,
    specks: bool,
    spark: bool,
}

impl egui_wgpu::CallbackTrait for Draw {
    /// What the pixels share, once for all of them.
    fn prepare(
        &self,
        _: &wgpu::Device,
        _: &wgpu::Queue,
        _: &egui_wgpu::ScreenDescriptor,
        encoder: &mut wgpu::CommandEncoder,
        _: &mut egui_wgpu::CallbackResources,
    ) -> Vec<wgpu::CommandBuffer> {
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("moment table"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &self.held.table,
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
        pass.set_pipeline(&self.pipelines.table);
        pass.set_bind_group(0, &self.held.fill, &[]);
        pass.draw(0..4, 0..1);
        Vec::new()
    }

    fn paint(&self, info: egui::PaintCallbackInfo, pass: &mut wgpu::RenderPass<'static>, _: &egui_wgpu::CallbackResources) {
        let [width, height] = info.screen_size_px;
        pass.set_viewport(0.0, 0.0, width as f32, height as f32, 0.0, 1.0);
        pass.set_bind_group(0, &self.held.draw, &[]);
        // each part only where it is
        for (shown, pipeline, count) in [
            (self.stage, &self.pipelines.stage, 1),
            (self.specks, &self.pipelines.speck, SPECKS),
            (self.spark, &self.pipelines.spark, 1),
        ] {
            if shown {
                pass.set_pipeline(pipeline);
                pass.draw(0..4, 0..count);
            }
        }
    }
}

pub(crate) struct UiMoment {
    pipelines: Pipelines,
    fill_layout: wgpu::BindGroupLayout,
    draw_layout: wgpu::BindGroupLayout,
    /// None until the first moment, and while the memory refuses it.
    held: Option<Held>,
}

impl UiMoment {
    /// `format`: the surface the interface is drawn on, egui-wgpu's.
    pub fn new(device: &wgpu::Device, format: wgpu::TextureFormat) -> UiMoment {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("moment"),
            source: wgpu::ShaderSource::Wgsl(include_str!("shaders/ui_moment.wgsl").into()),
        });
        let locals = wgpu::BindGroupLayoutEntry {
            binding: 0,
            visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: false,
                min_binding_size: wgpu::BufferSize::new(std::mem::size_of::<Locals>() as u64),
            },
            count: None,
        };
        let entries = [
            locals,
            wgpu::BindGroupLayoutEntry {
                binding: 1,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: true },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 2,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                count: None,
            },
        ];
        let layout = |entries| {
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("moment"),
                entries,
            })
        };
        let (fill_layout, draw_layout) = (layout(&entries[..1]), layout(&entries[..]));
        let pipeline = |layout: &wgpu::BindGroupLayout, vertex: &str, fragment: &str, target: wgpu::ColorTargetState| {
            let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("moment"),
                bind_group_layouts: &[Some(layout)],
                immediate_size: 0,
            });
            let constants = [("LINEAR", f64::from(u8::from(format.is_srgb())))];
            device.create_render_pipeline_cached(&wgpu::RenderPipelineDescriptor {
                label: Some(fragment),
                layout: Some(&layout),
                vertex: wgpu::VertexState {
                    module: &module,
                    entry_point: Some(vertex),
                    buffers: &[],
                    compilation_options: Default::default(),
                },
                primitive: wgpu::PrimitiveState {
                    topology: wgpu::PrimitiveTopology::TriangleStrip,
                    ..Default::default()
                },
                depth_stencil: None,
                multisample: wgpu::MultisampleState::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &module,
                    entry_point: Some(fragment),
                    targets: &[Some(target)],
                    compilation_options: wgpu::PipelineCompilationOptions {
                        constants: &constants,
                        ..Default::default()
                    },
                }),
                multiview_mask: None,
                cache: None,
            })
        };
        let over = || wgpu::ColorTargetState {
            format,
            // premultiplied alpha: light adds, the shade covers
            blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
            write_mask: wgpu::ColorWrites::ALL,
        };
        let pipelines = Pipelines {
            table: pipeline(&fill_layout, "vs_table", "fs_table", TABLE_FORMAT.into()),
            stage: pipeline(&draw_layout, "vs_stage", "fs_stage", over()),
            speck: pipeline(&draw_layout, "vs_speck", "fs_speck", over()),
            spark: pipeline(&draw_layout, "vs_spark", "fs_spark", over()),
        };
        UiMoment {
            pipelines,
            fill_layout,
            draw_layout,
            held: None,
        }
    }

    /// Turn the moment of `primitives` into a callback of egui-wgpu, on a
    /// surface of `size` pixels. Its buffer says one place: a second one in
    /// the frame is not drawn.
    pub fn resolve(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        primitives: &mut [ClippedPrimitive],
        size: [u32; 2],
        pixels_per_point: f32,
    ) {
        let mut drawn = false;
        for p in primitives {
            let Some(moment) = moment_of(&p.primitive) else {
                continue;
            };
            let Primitive::Callback(callback) = &p.primitive else {
                continue;
            };
            let shown = callback.rect;
            if self.held.is_none() {
                self.held = self.hold(device);
            }
            let Some(held) = self.held.as_ref().filter(|_| !drawn) else {
                hide(p);
                continue;
            };
            queue.write_buffer(&held.locals, 0, bytemuck::bytes_of(&Locals::new(&moment, size, pixels_per_point)));
            drawn = true;
            let draw = Draw {
                pipelines: self.pipelines.clone(),
                held: held.clone(),
                stage: moment.has_stage(),
                specks: moment.has_stage() && moment.rise > 0.001,
                spark: moment.has_spark(),
            };
            p.primitive = Primitive::Callback(egui_wgpu::Callback::new_paint_callback(shown, draw));
            p.clip_rect = p.clip_rect.intersect(shown);
        }
    }

    fn hold(&self, device: &wgpu::Device) -> Option<Held> {
        let locals = try_buffer(
            device,
            &wgpu::BufferDescriptor {
                label: Some("moment locals"),
                size: std::mem::size_of::<Locals>() as u64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            },
        )
        .ok()?;
        let (_, table) = try_texture(
            device,
            &wgpu::TextureDescriptor {
                label: Some("moment table"),
                size: wgpu::Extent3d {
                    width: TABLE[0],
                    height: TABLE[1],
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: TABLE_FORMAT,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            },
            &Default::default(),
            u64::from(TABLE[0] * TABLE[1] * 8),
            false,
        )
        .ok()?;
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("moment"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let entries = [
            wgpu::BindGroupEntry {
                binding: 0,
                resource: locals.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::TextureView(&table),
            },
            wgpu::BindGroupEntry {
                binding: 2,
                resource: wgpu::BindingResource::Sampler(&sampler),
            },
        ];
        let group = |layout, entries| {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("moment"),
                layout,
                entries,
            })
        };
        let (fill, draw) = (group(&self.fill_layout, &entries[..1]), group(&self.draw_layout, &entries[..]));
        Some(Held { locals, table, fill, draw })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn moment() -> Moment {
        Moment {
            centre: egui::pos2(800.0, 400.0),
            pointer: egui::pos2(800.0, 400.0),
            unit: 700.0,
            half_line: 0.3,
            time: 3600.0,
            flight: [egui::pos2(100.0, 700.0), egui::pos2(800.0, 400.0), egui::pos2(300.0, 200.0)],
            travel: 0.0,
            spark: 0.0,
            split: 0.0,
            rise: 0.0,
            fade: 1.0,
            shade_reach: 0.2,
            shade: 0.8,
            colours: [[1.0; 3]; 2],
            coloured: 0.0,
            picture: Rect::ZERO,
            radius: 0.0,
            edge: 0.0,
            look: [0.0; 2],
        }
    }

    /// Each part is drawn only where it is: the spark's box goes with it.
    #[test]
    fn a_part_that_is_not_there_costs_nothing_and_the_box_of_the_spark_follows_it() {
        let away = moment();
        assert!(!away.has_stage() && !away.has_spark());
        let flying = Moment {
            spark: 1.0,
            travel: 0.5,
            ..away
        };
        assert!(flying.has_spark() && !flying.has_stage());
        for travel in [0.0, 0.2, 0.6, 1.0] {
            let flying = Moment { travel, ..flying };
            let at = |t: f32| {
                let [from, to, bend] = flying.flight;
                from.lerp(bend, t).lerp(bend.lerp(to, t), t)
            };
            let shed = flying.spark_box();
            assert!(shed.shrink(100.0).contains(at(travel)) && shed.shrink(100.0).contains(at((travel - TRAIL_LONG).max(0.0))));
        }
        assert!(Moment { rise: 1.0, ..away }.has_stage());
        assert!(
            !Moment {
                rise: 1.0,
                spark: 1.0,
                fade: 0.0,
                ..away
            }
            .has_stage()
        );
    }

    /// No edge of its own under the line, in the smallest view either.
    #[test]
    fn the_shade_is_gone_where_its_box_ends() {
        for unit in [439.0, 494.0, 686.0] {
            let m = Moment {
                unit,
                shade_reach: 135.0 / unit,
                ..moment()
            };
            let y = (m.stage_box().bottom() - m.centre.y) / unit;
            // `down` in fs_stage
            let d = (y - m.shade_reach * 0.45) / (m.shade_reach * 0.7);
            assert!(m.shade * (-d * d).exp() < 1.0 / 255.0, "{unit}");
        }
        assert!(include_str!("shaders/ui_moment.wgsl").contains("max(u.y - l.shade.x * 0.45, 0.0) / (l.shade.x * 0.7)"));
    }

    #[test]
    fn the_steps_agree_with_the_shader() {
        let src = include_str!("shaders/ui_moment.wgsl");
        for line in [
            format!("const TABLE: f32 = {:?};", TABLE[0] as f32),
            format!("const SHEETS: u32 = {}u;", TABLE[1] - 1),
            format!("const TRAIL: i32 = {TRAIL};"),
            format!("l.bend.z - f * {TRAIL_LONG:?};"),
        ] {
            assert!(src.contains(&line), "{line}");
        }
    }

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

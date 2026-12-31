//! The pulse of a gift: as the line of light of a moment opens
//! (`ui_moment`), a band of light goes down the resident's body, then
//! spreads from their feet over the ground and the walls around, uncovering
//! the grid things rez in. Each gift has its own. An Aurora addition;
//! nothing of it leaves this viewer.
//!
//! It is drawn on the finished view, under the interface, where the scene's
//! depth says each pixel stands (shaders/ui_pulse.wgsl): the viewer hands
//! over whose feet and since when ([`paint`]), and the renderer turns it
//! into a callback of egui-wgpu ([`UiPulse::resolve`]). Those of one
//! resident are drawn at a time.
//!
//! A gift's wave goes with the light that winds around who receives it, and
//! draws what that lays on them and on the ground ([`Pulse::wrap`],
//! `gift_light`).

use crate::gpu_alloc::try_buffer;
use crate::pipeline_cache::CachedPipelines;
use bytemuck::{Pod, Zeroable};
use egui::epaint::{ClippedPrimitive, Primitive};
use egui::{Mesh, Rect};
use glam::{Mat4, Vec3};
use std::sync::Arc;

/// How long one lasts (s), down the body and out over the ground.
pub const LASTS: f32 = 2.8;

/// Past all it reaches over the ground (m), its tongues left out: how far the
/// shader looks.
const REACH: f32 = 2.6;

/// The shader, with the way a gift's light goes.
pub(crate) const SOURCE: &str = concat!(include_str!("shaders/gift_wrap.wgsl"), "\n", include_str!("shaders/ui_pulse.wgsl"));

/// The most drawn at once: the oldest ones, faint by then, go first.
const WAVES: usize = 4;

/// Those drawn in a frame: around us, and around who a gift of ours reaches.
const DRAWN: usize = 2;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Wave {
    /// Seconds since it left.
    pub time: f32,
    /// Its colour at the resident and far from them (gamma-encoded).
    pub colours: [[f32; 3]; 2],
}

#[derive(Clone, Debug, PartialEq)]
pub struct Pulse {
    /// The feet of the resident, in the world's coordinates, and how tall
    /// they are (m).
    pub feet: Vec3,
    pub height: f32,
    /// From 0 to 1.
    pub strength: f32,
    /// The latest first.
    pub waves: Vec<Wave>,
    /// The light of gifts: the side it came from (`GiftLight::side`) and the
    /// middle of the chest it touched, from the feet (m). Each wave is one's,
    /// with the light that winds around the resident on its way.
    pub wrap: Option<(f32, Vec3)>,
    /// Seconds, for the mist they all share.
    pub clock: f32,
}

/// The part of a surface of `size` points where the pulses around `feet` can
/// be: the whole of it from inside them.
fn seen(view_proj: Mat4, feet: Vec3, size: egui::Vec2) -> Rect {
    let screen = Rect::from_min_size(egui::Pos2::ZERO, size);
    // (as far as the shader looks)
    let far = REACH + 1.5;
    let mut found = Rect::NOTHING;
    for corner in 0..8u8 {
        let side = |bit: u8| if corner & bit == 0 { -far } else { far };
        let clip = view_proj * (feet + Vec3::new(side(1), side(2), side(4))).extend(1.0);
        if clip.w <= 0.05 {
            return screen;
        }
        found.extend_with(egui::pos2(
            (clip.x / clip.w * 0.5 + 0.5) * size.x,
            (0.5 - clip.y / clip.w * 0.5) * size.y,
        ));
    }
    found.intersect(screen)
}

/// Draw `pulse` in `rect`, over the view and under what comes next.
pub fn paint(painter: &egui::Painter, rect: Rect, mut pulse: Pulse) {
    let lasts = if pulse.wrap.is_some() { crate::gift_light::LASTS } else { LASTS };
    pulse.waves.retain(|wave| (0.0..lasts).contains(&wave.time));
    if !pulse.waves.is_empty() {
        painter.add(egui::Shape::Callback(egui::PaintCallback {
            rect,
            callback: Arc::new(pulse),
        }));
    }
}

fn pulse_of(primitive: &Primitive) -> Option<(Rect, &Pulse)> {
    let Primitive::Callback(callback) = primitive else {
        return None;
    };
    Some((callback.rect, callback.callback.downcast_ref::<Pulse>()?))
}

/// Take the pulses out of a frame drawn without [`UiPulse::resolve`].
pub(crate) fn skip(primitives: &mut [ClippedPrimitive]) {
    for p in primitives {
        if pulse_of(&p.primitive).is_some() {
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
    to_world: [[f32; 4]; 4],
    feet: [f32; 4],
    /// The surface's size, the strength, how far they go.
    screen: [f32; 4],
    /// Two for each wave: its first colour and its time (negative: none),
    /// its second colour.
    waves: [[f32; 4]; 2 * WAVES],
    /// Whether they are gifts' light (1), the side it came from; the clock.
    wrap: [f32; 4],
    chest: [f32; 4],
}

struct Draw {
    pipeline: wgpu::RenderPipeline,
    bind_group: wgpu::BindGroup,
}

impl egui_wgpu::CallbackTrait for Draw {
    fn paint(&self, info: egui::PaintCallbackInfo, pass: &mut wgpu::RenderPass<'static>, _: &egui_wgpu::CallbackResources) {
        let [width, height] = info.screen_size_px;
        pass.set_viewport(0.0, 0.0, width as f32, height as f32, 0.0, 1.0);
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &self.bind_group, &[]);
        pass.draw(0..3, 0..1);
    }
}

pub(crate) struct UiPulse {
    pipeline: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
    /// Made with the first pulse; None while the memory refuses it.
    locals: [Option<wgpu::Buffer>; DRAWN],
}

impl UiPulse {
    /// `format`: the surface the interface is drawn on, egui-wgpu's.
    pub fn new(device: &wgpu::Device, format: wgpu::TextureFormat) -> UiPulse {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("pulse"),
            source: wgpu::ShaderSource::Wgsl(SOURCE.into()),
        });
        let entry = |binding, ty| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty,
            count: None,
        };
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("pulse"),
            entries: &[
                entry(
                    0,
                    wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: wgpu::BufferSize::new(std::mem::size_of::<Locals>() as u64),
                    },
                ),
                entry(
                    1,
                    wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Depth,
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                ),
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("pulse"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        // laid over the surface it darkens, so that the grid shows on a bright
        // one too
        let over = wgpu::BlendComponent {
            src_factor: wgpu::BlendFactor::One,
            dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
            operation: wgpu::BlendOperation::Add,
        };
        let pipeline = device.create_render_pipeline_cached(&wgpu::RenderPipelineDescriptor {
            label: Some("pulse"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("vs"),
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
                    blend: Some(wgpu::BlendState {
                        color: over,
                        alpha: wgpu::BlendComponent::OVER,
                    }),
                    // (its alpha too: the interface is also drawn alone, on
                    // nothing, for frame generation, fg_interface.rs)
                    write_mask: wgpu::ColorWrites::ALL,
                })],
                compilation_options: Default::default(),
            }),
            multiview_mask: None,
            cache: None,
        });
        UiPulse {
            pipeline,
            layout,
            locals: [const { None }; DRAWN],
        }
    }

    /// Turn the pulse of `primitives` into a callback of egui-wgpu, on the
    /// scene `depth` seen through `view_proj`. `to_world`: from what the
    /// depth was drawn with, its jitter included, to the world; `jitter`:
    /// from a pixel of the surface to where the depth has it.
    pub fn resolve(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        primitives: &mut [ClippedPrimitive],
        depth: &wgpu::TextureView,
        view_proj: Mat4,
        to_world: Mat4,
        jitter: glam::Vec2,
        size: [u32; 2],
        pixels_per_point: f32,
    ) {
        let mut slots = self.locals.iter_mut();
        for p in primitives {
            let Some((shown, pulse)) = pulse_of(&p.primitive) else {
                continue;
            };
            let part = seen(view_proj, pulse.feet, egui::vec2(size[0] as f32, size[1] as f32) / pixels_per_point);
            if !part.is_positive() {
                hide(p);
                continue;
            }
            let Some(slot) = slots.next() else {
                hide(p);
                continue;
            };
            if slot.is_none() {
                *slot = try_buffer(
                    device,
                    &wgpu::BufferDescriptor {
                        label: Some("pulse locals"),
                        size: std::mem::size_of::<Locals>() as u64,
                        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                        mapped_at_creation: false,
                    },
                )
                .ok();
            }
            let Some(buffer) = slot.as_ref() else {
                hide(p);
                continue;
            };
            let mut waves = [[-1.0; 4]; 2 * WAVES];
            for (slot, wave) in waves.as_chunks_mut::<2>().0.iter_mut().zip(&pulse.waves) {
                let [[r, g, b], [r2, g2, b2]] = wave.colours;
                slot[0] = [r, g, b, wave.time];
                slot[1] = [r2, g2, b2, 0.0];
            }
            let (winds, side, chest) = pulse.wrap.map_or((0.0, 0.0, Vec3::Z), |(side, chest)| (1.0, side, chest));
            let locals = Locals {
                to_world: to_world.to_cols_array_2d(),
                feet: pulse.feet.extend(pulse.height).to_array(),
                screen: [size[0] as f32, size[1] as f32, pulse.strength, REACH],
                waves,
                wrap: [winds, side, jitter.x, pulse.clock],
                chest: chest.extend(jitter.y).to_array(),
            };
            queue.write_buffer(buffer, 0, bytemuck::bytes_of(&locals));
            // (a few seconds of frames: not kept, the depth may be made again)
            let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("pulse"),
                layout: &self.layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: buffer.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::TextureView(depth),
                    },
                ],
            });
            let draw = Draw {
                pipeline: self.pipeline.clone(),
                bind_group,
            };
            p.primitive = Primitive::Callback(egui_wgpu::Callback::new_paint_callback(shown, draw));
            p.clip_rect = p.clip_rect.intersect(shown).intersect(part);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_shader_is_valid_and_agrees_on_the_locals_and_the_times() {
        let src = SOURCE;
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
        assert!(src.contains(&format!("const SWEEP: f32 = {LASTS:?};")) && src.contains(&format!("array<Wave, {WAVES}>")));
    }

    #[test]
    fn only_the_part_of_the_view_around_the_resident_is_drawn() {
        let eye = Vec3::new(-20.0, 0.0, 1.5);
        let camera = |eye: Vec3, toward: Vec3| {
            glam::camera::rh::proj::directx::perspective_infinite_reverse(1.0, 1.6, 0.1)
                * glam::camera::rh::view::look_to_mat4(eye, toward, Vec3::Z)
        };
        let size = egui::vec2(1600.0, 1000.0);
        let part = seen(camera(eye, Vec3::X), Vec3::ZERO, size);
        assert!(
            part.contains(egui::pos2(800.0, 500.0)) && part.area() < 0.5 * size.x * size.y,
            "{part:?}"
        );
        // among them: anywhere; behind the camera or beside the view: nothing
        // there to draw, or the whole when it cannot be told
        assert_eq!(seen(camera(Vec3::new(1.0, 0.0, 1.5), Vec3::X), Vec3::ZERO, size).size(), size);
        assert!(!seen(camera(eye, Vec3::X), Vec3::new(0.0, 60.0, 0.0), size).is_positive());
    }

    #[test]
    fn a_pulse_that_ended_is_not_drawn_and_a_frame_without_the_renderer_hides_it() {
        let ctx = egui::Context::default();
        let rect = Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(10.0, 10.0));
        let pulse = |time| Pulse {
            feet: Vec3::ZERO,
            height: 1.8,
            strength: 1.0,
            waves: vec![Wave {
                time,
                colours: [[1.0; 3]; 2],
            }],
            wrap: None,
            clock: 0.0,
        };
        let mut output = ctx.run_ui(Default::default(), |_| {
            for time in [-0.1, 1.0, LASTS] {
                paint(&ctx.layer_painter(egui::LayerId::background()), rect, pulse(time));
            }
        });
        output.textures_delta.clear();
        let mut primitives = ctx.tessellate(output.shapes, output.pixels_per_point);
        let drawn = |list: &[ClippedPrimitive]| list.iter().filter(|p| pulse_of(&p.primitive).is_some()).count();
        assert_eq!(drawn(&primitives), 1);
        skip(&mut primitives);
        assert_eq!(drawn(&primitives), 0);
    }
}

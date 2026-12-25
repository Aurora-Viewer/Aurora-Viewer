//! What lies behind a moment (`ui_moment`) softens: the view and the
//! interface drawn so far, blurred in an ellipse with no edge of its own.
//! An Aurora addition, like the glass (ui_glass.rs), and off with it
//! (Preferences › Accessibility › Disable glass).
//!
//! The glass blurs by a few points with taps wider apart than the letters
//! under it, which a tint hides. Here nothing covers the blur, and it is
//! several times wider: the screen is copied into a texture whose levels
//! halve it (shaders/ui_soft.wgsl), read back smoothly, from the sharp
//! level at the rim to the widest in the middle.

use crate::pipeline_cache::CachedPipelines;
use bytemuck::{Pod, Zeroable};
use egui::epaint::{ClippedPrimitive, Primitive};
use egui::{Mesh, Rect};
use std::sync::Arc;

/// The levels under the full size: the last one's texels are 32 pixels
/// wide.
const LEVELS: u32 = 5;

/// The widest level read, for a point of one pixel.
const WIDEST: f32 = 3.5;

/// The region: how much of the blur is there, from 0 to 1.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Soft(f32);

/// Blur what is drawn so far in the ellipse filling `rect`, most in its
/// middle and not at all at its rim. `amount` widens it, from 0 to 1.
pub fn soften(rect: Rect, amount: f32) -> egui::Shape {
    if !super::ui_blur::enabled() || amount <= 0.0 {
        return egui::Shape::Noop;
    }
    egui::Shape::Callback(egui::PaintCallback {
        rect,
        callback: Arc::new(Soft(amount.min(1.0))),
    })
}

fn soft_of(primitive: &Primitive) -> Option<(Rect, Soft)> {
    let Primitive::Callback(callback) = primitive else {
        return None;
    };
    Some((callback.rect, *callback.callback.downcast_ref::<Soft>()?))
}

/// Take the regions out of a frame that cannot blur what it draws.
pub(crate) fn skip(primitives: &mut [ClippedPrimitive]) {
    for p in primitives {
        if soft_of(&p.primitive).is_some() {
            hide(p);
        }
    }
}

fn hide(p: &mut ClippedPrimitive) {
    p.primitive = Primitive::Mesh(Mesh::default());
    // (an empty mesh must have an empty clip, label_depth.rs)
    p.clip_rect = Rect::NOTHING;
}

/// Whether the frame asks for one.
pub(crate) fn requested(primitives: &[ClippedPrimitive]) -> bool {
    primitives.iter().any(|p| soft_of(&p.primitive).is_some())
}

/// The pixels of `area` ([x, y, width, height]) a level is written in, with
/// what the next ones read around it.
fn level_area(area: [u32; 4], size: [u32; 2], level: u32) -> [u32; 4] {
    // two texels of the last level on each side, for its halving and its
    // spline, and one for the rounding
    let around = 5 << LEVELS;
    let side = |from: u32, length: u32, limit: u32| {
        let last = (limit >> level).max(1);
        let start = (from.saturating_sub(around) >> level).min(last - 1);
        let end = ((from + length + around) >> level).saturating_add(1).clamp(start + 1, last);
        (start, end - start)
    };
    let (x, width) = side(area[0], area[2], size[0]);
    let (y, height) = side(area[1], area[3], size[1]);
    [x, y, width, height]
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Locals {
    ellipse: [f32; 4],
    screen: [f32; 4],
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

/// The textures of one surface size, kept while a region is on the screen.
pub(crate) struct Pyramid {
    texture: wgpu::Texture,
    views: Vec<wgpu::TextureView>,
    halves: Vec<wgpu::BindGroup>,
    locals: wgpu::Buffer,
    soft: wgpu::BindGroup,
    size: [u32; 2],
}

pub(crate) struct UiSoft {
    format: wgpu::TextureFormat,
    halve_layout: wgpu::BindGroupLayout,
    soft_layout: wgpu::BindGroupLayout,
    halve: wgpu::RenderPipeline,
    soft: wgpu::RenderPipeline,
    sampler: wgpu::Sampler,
    pyramid: Option<Pyramid>,
}

impl UiSoft {
    /// `format`: the surface the interface is drawn on.
    pub fn new(device: &wgpu::Device, format: wgpu::TextureFormat) -> UiSoft {
        let texture = wgpu::BindGroupLayoutEntry {
            binding: 0,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: true },
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        };
        let sampler = wgpu::BindGroupLayoutEntry {
            binding: 1,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
            count: None,
        };
        let uniform = |binding, size: usize| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: false,
                min_binding_size: wgpu::BufferSize::new(size as u64),
            },
            count: None,
        };
        let layout = |last| {
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("soft"),
                entries: &[texture, sampler, last],
            })
        };
        let halve_layout = layout(uniform(2, 16));
        let soft_layout = layout(uniform(3, std::mem::size_of::<Locals>()));
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("soft"),
            source: wgpu::ShaderSource::Wgsl(include_str!("shaders/ui_soft.wgsl").into()),
        });
        let pipeline = |layout: &wgpu::BindGroupLayout, entry: &str| {
            let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("soft"),
                bind_group_layouts: &[Some(layout)],
                immediate_size: 0,
            });
            device.create_render_pipeline_cached(&wgpu::RenderPipelineDescriptor {
                label: Some(entry),
                layout: Some(&layout),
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
                    entry_point: Some(entry),
                    targets: &[Some(wgpu::ColorTargetState {
                        format,
                        blend: None,
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                    compilation_options: Default::default(),
                }),
                multiview_mask: None,
                cache: None,
            })
        };
        let (halve, soft) = (pipeline(&halve_layout, "fs_halve"), pipeline(&soft_layout, "fs_soft"));
        UiSoft {
            format,
            halve_layout,
            soft_layout,
            halve,
            soft,
            sampler: device.create_sampler(&wgpu::SamplerDescriptor {
                label: Some("soft"),
                mag_filter: wgpu::FilterMode::Linear,
                min_filter: wgpu::FilterMode::Linear,
                ..Default::default()
            }),
            pyramid: None,
        }
    }

    /// The textures for a surface of `size` are there.
    pub fn holds(&self, size: [u32; 2]) -> bool {
        self.pyramid.as_ref().is_some_and(|p| p.size == size)
    }

    pub fn keep(&mut self, pyramid: Option<Pyramid>) {
        self.pyramid = pyramid;
    }

    pub fn make(&self, device: &wgpu::Device, size: [u32; 2]) -> Pyramid {
        // (a surface too small for every level has fewer)
        let levels = (LEVELS + 1).min(size[0].max(size[1]).max(1).ilog2() + 1);
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("soft"),
            size: wgpu::Extent3d {
                width: size[0],
                height: size[1],
                depth_or_array_layers: 1,
            },
            mip_level_count: levels,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: self.format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let views: Vec<_> = (0..levels)
            .map(|level| {
                texture.create_view(&wgpu::TextureViewDescriptor {
                    base_mip_level: level,
                    mip_level_count: Some(1),
                    ..Default::default()
                })
            })
            .collect();
        let group = |layout, view: &wgpu::TextureView, binding, buffer: &wgpu::Buffer| {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("soft"),
                layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::Sampler(&self.sampler),
                    },
                    wgpu::BindGroupEntry {
                        binding,
                        resource: buffer.as_entire_binding(),
                    },
                ],
            })
        };
        let halves = (1..levels)
            .map(|level| {
                let texel = |n: u32| 1.0 / (n >> (level - 1)).max(1) as f32;
                let uniform = crate::gpu_alloc::buffer_init(
                    device,
                    "soft texel",
                    bytemuck::cast_slice(&[texel(size[0]), texel(size[1]), 0.0, 0.0]),
                    wgpu::BufferUsages::UNIFORM,
                );
                group(&self.halve_layout, &views[level as usize - 1], 2, &uniform)
            })
            .collect();
        let locals = crate::gpu_alloc::buffer_init(
            device,
            "soft locals",
            bytemuck::bytes_of(&Locals::zeroed()),
            wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        );
        let soft = group(&self.soft_layout, &texture.create_view(&Default::default()), 3, &locals);
        Pyramid {
            texture,
            views,
            halves,
            locals,
            soft,
            size,
        }
    }

    /// Turn the first region of `primitives` into a callback of egui-wgpu,
    /// the others into nothing: where it is in the list, and the pixels it
    /// covers. What comes before it is drawn, then [`Self::encode`]d.
    pub fn resolve(&self, queue: &wgpu::Queue, primitives: &mut [ClippedPrimitive], scale: f32) -> Option<(usize, [u32; 4])> {
        let mut found = None;
        for (i, p) in primitives.iter_mut().enumerate() {
            let Some((rect, soft)) = soft_of(&p.primitive) else {
                continue;
            };
            let Some(pyramid) = self.pyramid.as_ref().filter(|_| found.is_none()) else {
                hide(p);
                continue;
            };
            let [width, height] = pyramid.size.map(|n| n as f32);
            let screen = Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width, height) / scale);
            let shown = p.clip_rect.intersect(rect).intersect(screen);
            if !shown.is_positive() {
                hide(p);
                continue;
            }
            let (middle, half) = (rect.center(), rect.size() * 0.5);
            let widest = (WIDEST + scale.log2()).clamp(1.0, (pyramid.views.len() as f32 - 1.01).max(1.0));
            let locals = Locals {
                ellipse: [middle.x * scale, middle.y * scale, half.x * scale, half.y * scale],
                // `amount` of the width, as the shader counts it
                screen: [
                    width,
                    height,
                    (1.0 + soft.0 * (widest.exp2() - 1.0)).log2(),
                    if self.format.is_srgb() { 0.0 } else { 1.0 / 255.0 },
                ],
            };
            queue.write_buffer(&pyramid.locals, 0, bytemuck::bytes_of(&locals));
            let min = [shown.left() * scale, shown.top() * scale].map(|v| v.floor().max(0.0) as u32);
            let max = [
                (shown.right() * scale).ceil().min(width),
                (shown.bottom() * scale).ceil().min(height),
            ]
            .map(|v| v as u32);
            found = Some((i, [min[0], min[1], max[0].saturating_sub(min[0]), max[1].saturating_sub(min[1])]));
            let draw = Draw {
                pipeline: self.soft.clone(),
                bind_group: pyramid.soft.clone(),
            };
            p.primitive = Primitive::Callback(egui_wgpu::Callback::new_paint_callback(shown, draw));
            p.clip_rect = shown;
        }
        found
    }

    /// Halve what `shown` has in `area`, level after level.
    pub fn encode(&self, encoder: &mut wgpu::CommandEncoder, shown: &wgpu::Texture, area: [u32; 4]) {
        let Some(pyramid) = &self.pyramid else {
            return;
        };
        let [x, y, width, height] = level_area(area, pyramid.size, 0);
        let origin = wgpu::Origin3d { x, y, z: 0 };
        encoder.copy_texture_to_texture(
            wgpu::TexelCopyTextureInfo {
                origin,
                ..shown.as_image_copy()
            },
            wgpu::TexelCopyTextureInfo {
                origin,
                ..pyramid.texture.as_image_copy()
            },
            wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
        );
        for (level, group) in (1..).zip(&pyramid.halves) {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("soft"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &pyramid.views[level as usize],
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        // nothing is read outside what is written
                        load: wgpu::LoadOp::Load,
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            let [x, y, width, height] = level_area(area, pyramid.size, level);
            pass.set_scissor_rect(x, y, width, height);
            pass.set_pipeline(&self.halve);
            pass.set_bind_group(0, group, &[]);
            pass.draw(0..3, 0..1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_shader_is_valid_and_takes_the_locals_as_they_are() {
        let src = include_str!("shaders/ui_soft.wgsl");
        let module = match naga::front::wgsl::parse_str(src) {
            Ok(m) => m,
            Err(e) => panic!("{}", e.emit_to_string(src)),
        };
        let mut v = naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::all());
        if let Err(e) = v.validate(&module) {
            panic!("{}", e.emit_to_string(src));
        }
        let span = module.types.iter().find_map(|(_, t)| match &t.inner {
            naga::TypeInner::Struct { span, .. } if t.name.as_deref() == Some("Soft") => Some(*span as usize),
            _ => None,
        });
        assert_eq!(span, Some(std::mem::size_of::<Locals>()));
    }

    #[test]
    fn every_level_is_written_inside_itself_and_around_the_region() {
        for size in [[1920, 1080], [2561, 1441], [640, 33], [40, 40]] {
            for area in [[0, 0, size[0], size[1]], [size[0] - 1, size[1] - 1, 1, 1], [size[0] / 3, 7, 20, 12]] {
                for level in 0..=LEVELS {
                    let [x, y, width, height] = level_area(area, size, level);
                    assert!(width > 0 && height > 0);
                    assert!(x + width <= (size[0] >> level).max(1), "{size:?} {area:?} {level}");
                    assert!(y + height <= (size[1] >> level).max(1), "{size:?} {area:?} {level}");
                    // (a full-size level reaches the last pixel)
                    if area[2] == size[0] {
                        assert_eq!([x, width], [0, (size[0] >> level).max(1)]);
                    }
                }
            }
        }
        let [x, _, width, _] = level_area([800, 400, 100, 100], [1920, 1080], 0);
        assert!(x <= 640 && x + width >= 1060);
    }

    #[test]
    fn a_frame_that_cannot_blur_draws_nothing_of_it() {
        let rect = Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(10.0, 10.0));
        let mut primitives = vec![ClippedPrimitive {
            clip_rect: rect,
            primitive: Primitive::Callback(egui::PaintCallback {
                rect,
                callback: Arc::new(Soft(1.0)),
            }),
        }];
        assert!(requested(&primitives));
        skip(&mut primitives);
        assert!(!requested(&primitives));
        assert!(!primitives[0].clip_rect.is_positive());
    }
}

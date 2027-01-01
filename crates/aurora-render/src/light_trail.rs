//! The trail a light leaves in a photo as it is moved through it
//! (`shaders/light_trail.wgsl`; the photo mode's light painting, AV-5525).
//! Aurora's own: none of the reference viewers has it.
//!
//! It is drawn after the depth of field, not with the scene: a line of light
//! writes no depth, and the lens would blur it as it blurs the wall behind it.
//! Here each segment is as blurred as the lens makes it where it is, and hidden
//! by what stands before it. It is laid over the picture before the exposure and
//! the bloom, which take it for the bright light it is.

use crate::dof::PostInputs;
use crate::pipeline_cache::CachedPipelines;
use crate::types::{DepthOfField, TrailSegment};
use bytemuck::{Pod, Zeroable};
use glam::Mat4;

const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;

/// The shader, joined to the lens it shares with the depth of field.
pub(crate) fn source() -> String {
    format!(
        "{}\n{}",
        include_str!("shaders/iris.wgsl"),
        include_str!("shaders/light_trail.wgsl")
    )
}

/// A line `width_px` wide under a lens's circle of `circle_px`: how wide it is
/// drawn, a pixel at least, and what is left of its brightness for as much
/// light (light_trail.wgsl `blurred`).
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn blurred(width_px: f32, circle_px: f32) -> (f32, f32) {
    let drawn = width_px.max(1.0).hypot(circle_px);
    (drawn, width_px / drawn)
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct TrailU {
    inv_proj: [[f32; 4]; 4],
    lens: [f32; 4],
    sizes: [f32; 4],
    band: [f32; 4],
    view: [[f32; 4]; 4],
    proj: [[f32; 4]; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Instance {
    a: [f32; 4],
    b: [f32; 4],
    color: [f32; 4],
}

/// The frame a trail is drawn in: its picture, the depth and the camera of
/// that picture, and its lens (None: all sharp).
pub(crate) struct TrailFrame<'a> {
    pub picture: &'a wgpu::TextureView,
    pub depth: &'a wgpu::TextureView,
    pub view: Mat4,
    pub proj: Mat4,
    pub size: (u32, u32),
    pub lens: Option<&'a DepthOfField>,
}

pub(crate) struct Trails {
    draw_layout: wgpu::BindGroupLayout,
    lay_layout: wgpu::BindGroupLayout,
    uniform: wgpu::Buffer,
    draw: wgpu::RenderPipeline,
    lay: wgpu::RenderPipeline,
    with: wgpu::RenderPipeline,
    /// The segments, and how many the buffer holds.
    instances: Option<(wgpu::Buffer, usize)>,
    /// The trails' light alone.
    target: Option<((u32, u32), wgpu::TextureView)>,
    /// The picture with them, and the post pass's bind group reading it.
    out: Option<((u32, u32), wgpu::TextureView, wgpu::BindGroup)>,
}

impl Trails {
    pub(crate) fn new(device: &wgpu::Device) -> Trails {
        let entry = |binding, visibility, ty| wgpu::BindGroupLayoutEntry {
            binding,
            visibility,
            ty,
            count: None,
        };
        let texture = |sample_type| wgpu::BindingType::Texture {
            sample_type,
            view_dimension: wgpu::TextureViewDimension::D2,
            multisampled: false,
        };
        let uniform = wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Uniform,
            has_dynamic_offset: false,
            min_binding_size: None,
        };
        let draw_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("light trail"),
            entries: &[
                entry(0, wgpu::ShaderStages::VERTEX_FRAGMENT, uniform),
                entry(1, wgpu::ShaderStages::FRAGMENT, texture(wgpu::TextureSampleType::Depth)),
            ],
        });
        let lay_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("light trail over"),
            entries: &[2, 3].map(|binding| {
                let float = wgpu::TextureSampleType::Float { filterable: false };
                entry(binding, wgpu::ShaderStages::FRAGMENT, texture(float))
            }),
        });
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("light trail"),
            source: wgpu::ShaderSource::Wgsl(source().into()),
        });
        let attributes = wgpu::vertex_attr_array![0 => Float32x4, 1 => Float32x4, 2 => Float32x4];
        let segments = [Some(wgpu::VertexBufferLayout {
            array_stride: std::mem::size_of::<Instance>() as u64,
            step_mode: wgpu::VertexStepMode::Instance,
            attributes: &attributes,
        })];
        let pipeline = |vs: &str, fs: &str, layout: &wgpu::BindGroupLayout, buffers: &[Option<wgpu::VertexBufferLayout>], blend| {
            let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some(fs),
                bind_group_layouts: &[Some(layout)],
                immediate_size: 0,
            });
            device.create_render_pipeline_cached(&wgpu::RenderPipelineDescriptor {
                label: Some(fs),
                layout: Some(&layout),
                vertex: wgpu::VertexState {
                    module: &module,
                    entry_point: Some(vs),
                    compilation_options: Default::default(),
                    buffers,
                },
                fragment: Some(wgpu::FragmentState {
                    module: &module,
                    entry_point: Some(fs),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: FORMAT,
                        blend,
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                primitive: wgpu::PrimitiveState::default(),
                depth_stencil: None,
                multisample: wgpu::MultisampleState::default(),
                multiview_mask: None,
                cache: None,
            })
        };
        let part = |src_factor, dst_factor, operation| wgpu::BlendComponent {
            src_factor,
            dst_factor,
            operation,
        };
        let one = wgpu::BlendFactor::One;
        let brightest = part(one, one, wgpu::BlendOperation::Max);
        // (the picture's alpha is the scene's glow amount, and the trail has
        // its own)
        let added = part(one, one, wgpu::BlendOperation::Add);
        let over = wgpu::BlendState {
            color: added,
            alpha: added,
        };
        Trails {
            draw: pipeline(
                "vs_trail",
                "fs_trail",
                &draw_layout,
                &segments,
                Some(wgpu::BlendState {
                    color: brightest,
                    alpha: brightest,
                }),
            ),
            lay: pipeline("vs_lay", "fs_lay", &lay_layout, &[], Some(over)),
            with: pipeline("vs_lay", "fs_with", &lay_layout, &[], None),
            uniform: device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("light trail"),
                size: std::mem::size_of::<TrailU>() as u64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }),
            draw_layout,
            lay_layout,
            instances: None,
            target: None,
            out: None,
        }
    }

    /// The images for `size` are made: the trails', and with `own` the
    /// picture's with them.
    pub(crate) fn has_targets(&self, size: (u32, u32), own: bool) -> bool {
        let out = self.out.as_ref().is_some_and(|(s, ..)| *s == size);
        self.target.as_ref().is_some_and(|(s, _)| *s == size) && (out || !own)
    }

    /// They are made if needed (the renderer makes them first, checked:
    /// renderer.rs `first_use`). `own`: what the post pass reads, for a
    /// picture that must stay as it is.
    pub(crate) fn ensure_targets(&mut self, device: &wgpu::Device, size: (u32, u32), own: Option<&PostInputs>) {
        let usage = wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING;
        let view = |label: &str| crate::renderer::make_view(device, label, size.0, size.1, FORMAT, 1, usage).1;
        if !self.has_targets(size, false) {
            self.target = None;
            self.target = Some((size, view("light trail")));
        }
        let Some(post) = own else {
            self.out = None;
            return;
        };
        if !self.has_targets(size, true) {
            self.out = None;
            let out = view("light trail over the picture");
            let bg = post.group(device, "post (light trail)", &out);
            self.out = Some((size, out, bg));
        }
    }

    pub(crate) fn release(&mut self) {
        self.target = None;
        self.instances = None;
        self.out = None;
    }

    /// `trails` over the picture of `frame`: in it, or in a picture of their
    /// own when that was asked (`ensure_targets`), which is given back with the
    /// post pass's bind group. Nothing without the images.
    pub(crate) fn encode(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        frame: &TrailFrame,
        trails: &[TrailSegment],
    ) -> Option<(&wgpu::BindGroup, &wgpu::TextureView)> {
        if trails.is_empty() || !self.has_targets(frame.size, false) {
            return None;
        }
        let segments: Vec<Instance> = trails
            .iter()
            .map(|t| Instance {
                a: t.a.extend(t.width).to_array(),
                b: t.b.extend(0.0).to_array(),
                color: t.color.extend(0.0).to_array(),
            })
            .collect();
        if self.instances.as_ref().is_none_or(|(_, held)| *held < segments.len()) {
            let held = segments.len().next_power_of_two();
            let buffer = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("light trail segments"),
                size: (held * std::mem::size_of::<Instance>()) as u64,
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            self.instances = Some((buffer, held));
        }
        let (Some((instances, _)), Some((_, target))) = (&self.instances, &self.target) else {
            return None;
        };
        let own = self.out.as_ref().filter(|(size, ..)| *size == frame.size);
        queue.write_buffer(instances, 0, bytemuck::cast_slice(&segments));
        let (width, height) = (frame.size.0 as f32, frame.size.1 as f32);
        let (lens, band) = match frame.lens {
            Some(l) => (
                [l.coc_scale, l.focus, l.max_coc.max(0.5), 0.0],
                [l.focus_far.max(l.focus), 0.0, 0.0, 0.0],
            ),
            None => ([0.0, 1.0, 0.0, 0.0], [1.0, 0.0, 0.0, 0.0]),
        };
        let uniform = TrailU {
            inv_proj: frame.proj.inverse().to_cols_array_2d(),
            lens,
            sizes: [width, height, frame.proj.y_axis.y * height * 0.5, 0.0],
            band,
            view: frame.view.to_cols_array_2d(),
            proj: frame.proj.to_cols_array_2d(),
        };
        queue.write_buffer(&self.uniform, 0, bytemuck::bytes_of(&uniform));
        let draw = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("light trail"),
            layout: &self.draw_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: self.uniform.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(frame.depth),
                },
            ],
        });
        let lay = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("light trail over"),
            layout: &self.lay_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::TextureView(target),
                },
                // (drawn into, it cannot be read: `fs_lay` does not)
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::TextureView(if own.is_some() { frame.picture } else { target }),
                },
            ],
        });
        let begin = |encoder: &mut wgpu::CommandEncoder, view: &wgpu::TextureView, load| {
            encoder
                .begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("light trail"),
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
                })
                .forget_lifetime()
        };
        {
            let mut pass = begin(encoder, target, wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT));
            pass.set_pipeline(&self.draw);
            pass.set_bind_group(0, &draw, &[]);
            pass.set_vertex_buffer(0, instances.slice(..));
            pass.draw(0..6, 0..segments.len() as u32);
        }
        let (into, load, pipeline) = match own {
            Some((_, out, _)) => (out, wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT), &self.with),
            None => (frame.picture, wgpu::LoadOp::Load, &self.lay),
        };
        let mut pass = begin(encoder, into, load);
        pass.set_pipeline(pipeline);
        pass.set_bind_group(0, &lay, &[]);
        pass.draw(0..3, 0..1);
        own.map(|(_, out, bg)| (bg, out))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The most a trail glows (light_trail.wgsl).
    const GLOW: f32 = 0.6;
    use crate::test_gpu::{flat, pixels};
    use glam::Vec3;

    const SIZE: (u32, u32) = (64, 64);
    const NEAR: f32 = 0.1;

    #[test]
    fn a_blurred_trail_keeps_its_light() {
        assert_eq!(blurred(10.0, 0.0), (10.0, 1.0));
        let (width, left) = blurred(3.0, 4.0);
        assert!((width - 5.0).abs() < 1e-6 && (left - 0.6).abs() < 1e-6);
        // thinner than a pixel: a pixel, and as much light
        let (width, left) = blurred(0.25, 0.0);
        assert_eq!((width, left), (1.0, 0.25));
    }

    /// The trail is blurred by the depth of field's own circle: the two
    /// shaders have the same function, word for word.
    #[test]
    fn the_trails_circle_is_the_lens_own() {
        fn body(source: &str) -> String {
            let from = source.find("fn coc(z: f32) -> f32 {").expect("coc");
            let body = &source[from..from + source[from..].find("\n}").expect("its end")];
            // (either line ending, as Git checked each file out)
            body.replace('\r', "")
        }
        let (dof, trail) = (include_str!("shaders/dof.wgsl"), include_str!("shaders/light_trail.wgsl"));
        assert_eq!(body(dof), body(trail));
    }

    fn proj() -> Mat4 {
        glam::camera::rh::proj::directx::perspective_infinite_reverse(1.0, 1.0, NEAR)
    }

    /// The view's pixels a metre away, for a metre.
    fn metre() -> f32 {
        proj().y_axis.y * SIZE.1 as f32 * 0.5
    }

    fn segment(a: Vec3, b: Vec3, width: f32) -> TrailSegment {
        TrailSegment {
            a,
            b,
            width,
            color: Vec3::new(4.0, 2.0, 1.0),
        }
    }

    /// `trails` over a grey wall `wall` metres away, seen from the origin
    /// along -Z.
    fn drawn(device: &wgpu::Device, queue: &wgpu::Queue, wall: f32, lens: Option<&DepthOfField>, trails: &[TrailSegment]) -> Vec<[f32; 4]> {
        let picture = flat(device, queue, SIZE, [0.1, 0.1, 0.1, 0.7]);
        let usage = wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING;
        let depth = crate::renderer::make_view(device, "wall", SIZE.0, SIZE.1, wgpu::TextureFormat::Depth32Float, 1, usage).1;
        let mut encoder = device.create_command_encoder(&Default::default());
        encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &depth,
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Clear(NEAR / wall),
                    store: wgpu::StoreOp::Store,
                }),
                stencil_ops: None,
            }),
            ..Default::default()
        });
        let mut t = Trails::new(device);
        t.ensure_targets(device, SIZE, None);
        let frame = TrailFrame {
            picture: &picture,
            depth: &depth,
            view: Mat4::IDENTITY,
            proj: proj(),
            size: SIZE,
            lens,
        };
        assert!(
            t.encode(device, queue, &mut encoder, &frame, trails).is_none(),
            "in the picture itself"
        );
        // and in a picture of its own: the same, the one under it untouched
        let post = crate::test_gpu::Post::new(device, queue);
        t.ensure_targets(device, SIZE, Some(&post.inputs()));
        let again = flat(device, queue, SIZE, [0.1, 0.1, 0.1, 0.7]);
        let frame = TrailFrame { picture: &again, ..frame };
        let own = t.encode(device, queue, &mut encoder, &frame, trails).map(|(_, view)| view.clone());
        queue.submit([encoder.finish()]);
        let image = pixels(device, queue, &picture, SIZE);
        if let Some(own) = own {
            let own = pixels(device, queue, &own, SIZE);
            let apart = image
                .iter()
                .flatten()
                .zip(own.iter().flatten())
                .map(|(a, b)| (a - b).abs())
                .fold(0.0, f32::max);
            assert!(apart < 0.01, "{apart}");
            let under = pixels(device, queue, &again, SIZE);
            assert!(under.iter().all(|p| (p[0] - 0.1).abs() < 1e-3), "it is shown again next frame");
        } else {
            assert!(trails.is_empty());
        }
        image
    }

    fn at(image: &[[f32; 4]], x: u32, y: u32) -> [f32; 4] {
        image[(y * SIZE.0 + x) as usize]
    }

    macro_rules! gpu {
        () => {{
            let Some(gpu) = crate::test_gpu::device() else {
                return;
            };
            gpu
        }};
    }

    /// A level line across the view, 2 m away, 6 pixels wide.
    fn level(z: f32) -> TrailSegment {
        segment(Vec3::new(-0.5, 0.0, -z), Vec3::new(0.5, 0.0, -z), 6.0 * z / metre())
    }

    #[test]
    fn a_trail_is_added_to_the_picture() {
        let _gpu = crate::test_gpu::lock();
        let (device, queue) = gpu!();
        let image = drawn(&device, &queue, 10.0, None, &[level(2.0)]);
        let middle = at(&image, 32, 32);
        // (its glow amount over the scene's)
        for (v, wanted) in middle.iter().zip([4.1, 2.1, 1.1, 0.7 + GLOW * 0.8]) {
            assert!((v - wanted).abs() < 0.01, "{middle:?}");
        }
        let beside = at(&image, 32, 50);
        assert!((beside[0] - 0.1).abs() < 1e-3 && (beside[3] - 0.7).abs() < 1e-3, "{beside:?}");
        // 6 pixels wide
        let light: f32 = (0..SIZE.1).map(|y| (at(&image, 32, y)[0] - 0.1) / 4.0).sum();
        assert!((light - 6.0).abs() < 0.5, "{light}");
    }

    /// It glows as an object that gives light does, by as much light as it has:
    /// a trail turned down leaves what is behind it as it is.
    #[test]
    fn a_trail_glows_with_its_own_light() {
        let _gpu = crate::test_gpu::lock();
        let (device, queue) = gpu!();
        let glow = |light: f32| {
            let trail = TrailSegment {
                color: Vec3::splat(light),
                ..level(2.0)
            };
            at(&drawn(&device, &queue, 10.0, None, &[trail]), 32, 32)[3] - 0.7
        };
        let (dark, dim, usual, bright) = (glow(0.0), glow(0.1), glow(4.0), glow(7.0));
        assert!(dark.abs() < 1e-3 && dim < GLOW * 0.1, "{dark} {dim}");
        assert!(usual > GLOW * 0.75 && bright > usual && bright <= GLOW, "{usual} {bright}");
        let source = include_str!("shaders/light_trail.wgsl");
        assert!(source.contains(&format!("const GLOW: f32 = {GLOW};")));
    }

    #[test]
    fn a_trail_is_hidden_behind_the_scene() {
        let _gpu = crate::test_gpu::lock();
        let (device, queue) = gpu!();
        let hidden = drawn(&device, &queue, 5.0, None, &[level(6.0)]);
        assert!(hidden.iter().all(|p| (p[0] - 0.1).abs() < 1e-3));
        let seen = drawn(&device, &queue, 5.0, None, &[level(4.0)]);
        assert!(at(&seen, 32, 32)[0] > 4.0);
        // nothing behind it (the sky has no depth)
        let sky = drawn(&device, &queue, f32::INFINITY, None, &[level(4.0)]);
        assert!(at(&sky, 32, 32)[0] > 4.0);
    }

    #[test]
    fn joined_segments_have_no_beads() {
        let _gpu = crate::test_gpu::lock();
        let (device, queue) = gpu!();
        let straight = drawn(&device, &queue, 10.0, None, &[level(2.0)]);
        let width = level(2.0).width;
        let points: Vec<Vec3> = (0..=12)
            .map(|k| {
                let t = k as f32 / 12.0 - 0.5;
                Vec3::new(t, (t * 9.0).sin() * 0.2, -2.0)
            })
            .collect();
        let bent: Vec<TrailSegment> = points.windows(2).map(|p| segment(p[0], p[1], width)).collect();
        let bent = drawn(&device, &queue, 10.0, None, &bent);
        let brightest = |image: &[[f32; 4]]| image.iter().map(|p| p[0]).fold(0.0f32, f32::max);
        let (a, b) = (brightest(&straight), brightest(&bent));
        assert!((a - b).abs() < a * 0.02, "{a} {b}");
    }

    #[test]
    fn out_of_focus_it_is_wide_and_soft_with_as_much_light() {
        let _gpu = crate::test_gpu::lock();
        let (device, queue) = gpu!();
        let lens = DepthOfField {
            coc_scale: 16.0,
            focus: 1.0,
            focus_far: 1.0,
            max_coc: 32.0,
            pixel: 1.0,
            samples: 32,
            debug: false,
            peaking: None,
            highlights: 0.0,
            blades: 0,
            rim: 0.0,
        };
        let sharp = drawn(&device, &queue, 10.0, None, &[level(2.0)]);
        let soft = drawn(&device, &queue, 10.0, Some(&lens), &[level(2.0)]);
        let column = |image: &[[f32; 4]]| -> f32 { (0..SIZE.1).map(|y| at(image, 32, y)[0] - 0.1).sum() };
        // a circle of 8 pixels over a line of 6: 10 wide, at 0.6
        let peak = at(&soft, 32, 32)[0] - 0.1;
        assert!((peak / 4.0 - 0.6).abs() < 0.05, "{peak}");
        let (a, b) = (column(&sharp), column(&soft));
        assert!(b < a * 1.05 && b > a * 0.6, "{a} {b}");
    }

    #[test]
    fn a_segment_through_the_camera_is_cut_before_it() {
        let _gpu = crate::test_gpu::lock();
        let (device, queue) = gpu!();
        let through = segment(Vec3::new(0.0, 0.1, 3.0), Vec3::new(0.0, 0.0, -3.0), 0.05);
        let behind = segment(Vec3::new(0.0, 0.0, 3.0), Vec3::new(1.0, 0.0, 1.0), 0.05);
        let image = drawn(&device, &queue, 10.0, None, &[through, behind]);
        assert!(image.iter().flatten().all(|v| v.is_finite()));
        // (its far end is in the middle, a pixel wide, and it comes nearer
        // above it)
        assert!(at(&image, 32, 24)[0] > 2.0, "what is before the camera shows");
        assert!((at(&image, 2, 60)[0] - 0.1).abs() < 1e-3, "and does not fill the view");
    }

    #[test]
    fn a_click_is_a_dot() {
        let _gpu = crate::test_gpu::lock();
        let (device, queue) = gpu!();
        let here = Vec3::new(0.0, 0.0, -2.0);
        let image = drawn(&device, &queue, 10.0, None, &[segment(here, here, level(2.0).width)]);
        assert!(at(&image, 32, 32)[0] > 4.0);
        assert!((at(&image, 40, 32)[0] - 0.1).abs() < 1e-3);
        assert!((at(&image, 32, 40)[0] - 0.1).abs() < 1e-3);
    }

    #[test]
    fn no_trail_draws_nothing() {
        let _gpu = crate::test_gpu::lock();
        let (device, queue) = gpu!();
        let image = drawn(&device, &queue, 10.0, None, &[]);
        assert!(image.iter().all(|p| (p[0] - 0.1).abs() < 1e-3));
        let mut t = Trails::new(&device);
        t.ensure_targets(&device, SIZE, None);
        assert!(t.has_targets(SIZE, false) && !t.has_targets(SIZE, true) && !t.has_targets((32, 32), false));
        t.release();
        assert!(!t.has_targets(SIZE, false));
    }

    #[test]
    fn the_shader_is_valid_for_vulkan_and_metal_and_reads_what_is_written() {
        let source = &source();
        let module = naga::front::wgsl::parse_str(source).unwrap_or_else(|e| panic!("{}", e.emit_to_string(source)));
        let info = naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::empty())
            .validate(&module)
            .unwrap_or_else(|e| panic!("{}", e.emit_to_string(source)));
        for ep in &module.entry_points {
            let spv = naga::back::spv::PipelineOptions {
                shader_stage: ep.stage,
                entry_point: ep.name.clone(),
            };
            naga::back::spv::write_vec(&module, &info, &naga::back::spv::Options::default(), Some(&spv))
                .unwrap_or_else(|e| panic!("{}: {e:?}", ep.name));
            let msl = naga::back::msl::PipelineOptions {
                entry_point: Some((ep.stage, ep.name.clone())),
                ..Default::default()
            };
            let options = naga::back::msl::Options {
                lang_version: (2, 4),
                ..Default::default()
            };
            naga::back::msl::write_string(&module, &info, &options, &msl).unwrap_or_else(|e| panic!("{}: {e:?}", ep.name));
        }
        let span = module
            .types
            .iter()
            .find(|(_, t)| t.name.as_deref() == Some("Dof"))
            .map(|(_, t)| match &t.inner {
                naga::TypeInner::Struct { span, .. } => *span,
                other => panic!("{other:?}"),
            });
        assert_eq!(span, Some(std::mem::size_of::<TrailU>() as u32));
    }
}

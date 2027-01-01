//! One picture made of several frames: the light each one has more than the
//! scene is added up, as a camera's sensor gathers it while it is open
//! (`shaders/picture_sum.wgsl`; the photo mode's light painting, AV-5525).
//! Aurora's own: none of the reference viewers has it.
//!
//! It stands between the anti-aliasing and the depth of field (renderer.rs):
//! in linear light, before the exposure and the tone mapping, so that a lamp
//! brighter than white adds all it has. The Director's shutter (shutter.rs)
//! averages finished pictures instead, where it is already cut to white.
//!
//! [`SumStep`] says what a frame is for, [`SumShown`] which picture the passes
//! after it read. Its targets exist only while a frame asks for them.

use crate::dof::PostInputs;
use crate::pipeline_cache::CachedPipelines;
use crate::types::{PictureSum, SumShown, SumStep};

const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;

/// A picture the post pass can read.
struct Picture {
    view: wgpu::TextureView,
    post_bg: wgpu::BindGroup,
}

/// The scene without the light being added, drawn plainly, and that light.
struct Layers {
    size: (u32, u32),
    base: wgpu::TextureView,
    sum: wgpu::TextureView,
    /// Whose they are, and how many frames are added to the base; none once one
    /// is missing.
    held: Option<(u64, u32)>,
}

pub(crate) struct Sums {
    layout: wgpu::BindGroupLayout,
    copy: wgpu::RenderPipeline,
    more: wgpu::RenderPipeline,
    with: wgpu::RenderPipeline,
    /// `fs_copy` added to what the target has, its alpha left as it is.
    over: wgpu::RenderPipeline,
    layers: Option<Layers>,
    /// The scene the sum is laid over, and whether it holds one.
    scene: Option<Held>,
    /// The view's own: the last picture shown.
    shown: Option<Held>,
    /// Which of them the last frame shows.
    out: Out,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Out {
    None,
    /// The scene, with the sum in it.
    Scene,
    Shown,
}

/// A picture of that size, once it holds one.
type Held = ((u32, u32), Picture, bool);

/// `held` has the size, if it is made.
fn fits(held: &Option<Held>, size: (u32, u32)) -> bool {
    held.as_ref().is_some_and(|(s, ..)| *s == size)
}

impl Sums {
    pub(crate) fn new(device: &wgpu::Device) -> Sums {
        let tex = |binding| wgpu::BindGroupLayoutEntry {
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
            label: Some("picture sum"),
            entries: &[tex(0), tex(1)],
        });
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("picture sum"),
            source: wgpu::ShaderSource::Wgsl(include_str!("shaders/picture_sum.wgsl").into()),
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("picture sum"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = |fs: &str, blend: Option<wgpu::BlendState>| {
            device.create_render_pipeline_cached(&wgpu::RenderPipelineDescriptor {
                label: Some(fs),
                layout: Some(&pipeline_layout),
                vertex: wgpu::VertexState {
                    module: &module,
                    entry_point: Some("vs_sum"),
                    compilation_options: Default::default(),
                    buffers: &[],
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
        Sums {
            copy: pipeline("fs_copy", None),
            more: pipeline("fs_more", Some(added())),
            with: pipeline("fs_with", None),
            over: pipeline("fs_copy", Some(added())),
            layout,
            layers: None,
            scene: None,
            shown: None,
            out: Out::None,
        }
    }

    /// Whether `ensure_targets` would make any for `what`.
    pub(crate) fn needs(&self, what: &PictureSum, size: (u32, u32)) -> bool {
        self.needs_layers(what, size) || self.needs_scene(what, size) || self.needs_shown(what, size)
    }

    fn needs_scene(&self, what: &PictureSum, size: (u32, u32)) -> bool {
        what.step == SumStep::Scene && !fits(&self.scene, size)
    }

    fn needs_layers(&self, what: &PictureSum, size: (u32, u32)) -> bool {
        what.step == SumStep::Base && self.layers.as_ref().is_none_or(|l| l.size != size)
    }

    fn needs_shown(&self, what: &PictureSum, size: (u32, u32)) -> bool {
        let shows = matches!(what.shown, SumShown::Frame | SumShown::Sum | SumShown::Kept);
        shows && !fits(&self.shown, size)
    }

    /// The targets `what` takes at `size` (the renderer makes them first,
    /// checked: renderer.rs `first_use`).
    pub(crate) fn ensure_targets(&mut self, device: &wgpu::Device, what: &PictureSum, size: (u32, u32), post: &PostInputs) {
        let usage = wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING;
        let view = |label: &str| crate::renderer::make_view(device, label, size.0, size.1, FORMAT, 1, usage).1;
        let picture = |label: &str| {
            let view = view(label);
            let post_bg = post.group(device, "post (picture sum)", &view);
            Picture { view, post_bg }
        };
        if self.needs_layers(what, size) {
            self.layers = None;
            self.layers = Some(Layers {
                size,
                base: view("picture sum base"),
                sum: view("picture sum"),
                held: None,
            });
        }
        if self.needs_scene(what, size) {
            self.scene = None;
            self.scene = Some((size, picture("picture sum scene"), false));
        }
        if self.needs_shown(what, size) {
            self.shown = None;
            self.shown = Some((size, picture("picture sum shown"), false));
        }
    }

    /// The picture to go on with after the frame [`Sums::encode`] took last, and
    /// the post pass's bind group reading it. None when there is none to show,
    /// or its targets are missing.
    pub(crate) fn picture(&self) -> Option<(&wgpu::BindGroup, &wgpu::TextureView)> {
        let held = match self.out {
            Out::None => None,
            Out::Scene => self.scene.as_ref(),
            Out::Shown => self.shown.as_ref(),
        };
        held.map(|(_, picture, _)| (&picture.post_bg, &picture.view))
    }

    /// The frame `input` taken as `what` says ([`Sums::picture`] is what comes
    /// out).
    pub(crate) fn encode(
        &mut self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        input: &wgpu::TextureView,
        size: (u32, u32),
        what: &PictureSum,
    ) {
        use wgpu::LoadOp::{Clear, Load};
        let Sums { layout, layers, scene, .. } = self;
        self.out = Out::None;
        let empty = Clear(wgpu::Color::TRANSPARENT);
        let mut run = |target: &wgpu::TextureView, load, pipeline: &wgpu::RenderPipeline, a: &wgpu::TextureView, b: &wgpu::TextureView| {
            let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("picture sum"),
                layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(a),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::TextureView(b),
                    },
                ],
            });
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("picture sum"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: target,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load,
                        store: wgpu::StoreOp::Store,
                    },
                })],
                ..Default::default()
            });
            pass.set_pipeline(pipeline);
            pass.set_bind_group(0, &group, &[]);
            pass.draw(0..3, 0..1);
        };
        let here = layers.as_mut().filter(|l| l.size == size);
        match (what.step, here) {
            (SumStep::Base, Some(l)) => {
                run(&l.base, empty, &self.copy, input, input);
                // (nothing more than itself: the sum is empty)
                run(&l.sum, empty, &self.more, input, input);
                l.held = Some((what.id, what.nth));
            }
            (SumStep::Rebase, Some(l)) if l.held == Some((what.id, what.nth)) => {
                run(&l.base, empty, &self.copy, input, input);
            }
            (SumStep::Add, Some(l)) if what.nth > 0 && l.held == Some((what.id, what.nth - 1)) => {
                run(&l.sum, Load, &self.more, input, &l.base);
                l.held = Some((what.id, what.nth));
            }
            // (another picture's, another size, or none: this one misses a
            // frame)
            (SumStep::Base | SumStep::Rebase | SumStep::Add, _) => {
                if let Some(l) = layers {
                    l.held = None;
                }
            }
            (SumStep::Scene | SumStep::Over, _) => {}
        }
        let scene = scene.as_mut().filter(|(s, ..)| *s == size);
        let mut under = None;
        if let Some((_, picture, kept)) = scene {
            if what.step == SumStep::Scene {
                run(&picture.view, empty, &self.copy, input, input);
                *kept = true;
            }
            under = kept.then_some(&*picture);
        }
        let layers = layers.as_ref().filter(|l| l.size == size && l.held == Some((what.id, what.nth)));
        if what.shown == SumShown::Final {
            if let Some((l, scene)) = layers.zip(under) {
                run(&scene.view, Load, &self.over, &l.sum, &l.sum);
                self.out = Out::Scene;
            }
            return;
        }
        if what.shown == SumShown::Nothing {
            return;
        }
        let Some((_, picture, kept)) = self.shown.as_mut().filter(|(s, ..)| *s == size) else {
            return;
        };
        match (what.shown, layers.zip(under)) {
            (SumShown::Kept, _) if *kept => {}
            (SumShown::Sum, Some((l, scene))) => run(&picture.view, empty, &self.with, &scene.view, &l.sum),
            _ => run(&picture.view, empty, &self.copy, input, input),
        }
        *kept = true;
        self.out = Out::Shown;
    }

    /// The scene is kept, and every frame of exposure `id` asked so far is in
    /// its sum.
    pub(crate) fn complete(&self, id: u64, nth: u32) -> bool {
        let size = self.scene.as_ref().filter(|(.., kept)| *kept).map(|(size, ..)| *size);
        self.layers
            .as_ref()
            .is_some_and(|l| l.held == Some((id, nth)) && Some(l.size) == size)
    }

    /// The last frame was never drawn: what it added is not there.
    pub(crate) fn spoiled(&mut self) {
        if let Some(layers) = &mut self.layers {
            layers.held = None;
        }
        for (.., kept) in [&mut self.scene, &mut self.shown].into_iter().flatten() {
            *kept = false;
        }
    }

    /// The targets are let go.
    pub(crate) fn release(&mut self) {
        self.layers = None;
        self.scene = None;
        self.shown = None;
    }
}

/// Colours are added, the target's alpha stays.
fn added() -> wgpu::BlendState {
    let part = |src_factor| wgpu::BlendComponent {
        src_factor,
        dst_factor: wgpu::BlendFactor::One,
        operation: wgpu::BlendOperation::Add,
    };
    wgpu::BlendState {
        color: part(wgpu::BlendFactor::One),
        alpha: part(wgpu::BlendFactor::Zero),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_gpu::{Post, flat, pixels};

    const SIZE: (u32, u32) = (32, 4);

    struct Bench {
        device: wgpu::Device,
        queue: wgpu::Queue,
        post: Post,
        sums: Sums,
        /// The frames added since the last base.
        nth: u32,
    }

    impl Bench {
        fn new(device: wgpu::Device, queue: wgpu::Queue) -> Bench {
            let (post, sums) = (Post::new(&device, &queue), Sums::new(&device));
            Bench {
                device,
                queue,
                post,
                sums,
                nth: 0,
            }
        }

        /// Every frame of exposure `id` so far is in.
        fn complete(&self, id: u64) -> bool {
            self.sums.complete(id, self.nth)
        }

        /// A frame of one colour, of exposure `id`: the picture after it.
        fn frame_of(&mut self, size: (u32, u32), color: [f64; 4], id: u64, step: SumStep, shown: SumShown) -> Option<[f32; 4]> {
            let input = flat(&self.device, &self.queue, size, color);
            self.nth = match step {
                SumStep::Base => 0,
                SumStep::Add => self.nth + 1,
                _ => self.nth,
            };
            let nth = self.nth;
            let what = PictureSum { id, step, shown, nth };
            if self.sums.needs(&what, size) {
                self.sums.ensure_targets(&self.device, &what, size, &self.post.inputs());
            }
            assert!(!self.sums.needs(&what, size));
            let mut encoder = self.device.create_command_encoder(&Default::default());
            self.sums.encode(&self.device, &mut encoder, &input, size, &what);
            let picture = self.sums.picture().map(|(_, view)| view.clone());
            self.queue.submit([encoder.finish()]);
            picture.map(|view| pixel(&self.device, &self.queue, &view, size))
        }

        fn frame(&mut self, color: [f64; 4], id: u64, step: SumStep, shown: SumShown) -> Option<[f32; 4]> {
            self.frame_of(SIZE, color, id, step, shown)
        }
    }

    /// The colour of `view`, the same in every pixel.
    fn pixel(device: &wgpu::Device, queue: &wgpu::Queue, view: &wgpu::TextureView, size: (u32, u32)) -> [f32; 4] {
        let all = pixels(device, queue, view, size);
        assert!(all.iter().all(|p| *p == all[0]), "one colour all over: {all:?}");
        all[0]
    }

    fn near(a: [f32; 4], b: [f32; 4], by: f32) -> bool {
        a.iter().zip(&b).all(|(a, b)| (a - b).abs() <= by)
    }

    macro_rules! bench {
        () => {{
            let Some((device, queue)) = crate::test_gpu::device() else {
                return;
            };
            Bench::new(device, queue)
        }};
    }

    #[test]
    fn the_light_of_each_frame_is_added_to_the_scene() {
        let _gpu = crate::test_gpu::lock();
        let mut b = bench!();
        // (the scene is drawn better than the frames compared: a little apart)
        assert_eq!(b.frame([0.5, 0.25, 0.1, 0.3], 1, SumStep::Scene, SumShown::Nothing), None);
        assert_eq!(b.frame([0.48, 0.27, 0.1, 0.2], 1, SumStep::Base, SumShown::Nothing), None);
        assert_eq!(b.frame([0.68, 0.47, 0.3, 0.9], 1, SumStep::Add, SumShown::Nothing), None);
        let last = b
            .frame([0.53, 0.32, 0.15, 0.0], 1, SumStep::Add, SumShown::Final)
            .expect("a picture");
        assert!(near(last, [0.75, 0.5, 0.35, 0.3], 1e-3), "{last:?}");
        assert!(b.complete(1));
    }

    #[test]
    fn lamps_brighter_than_white_stay_so() {
        let _gpu = crate::test_gpu::lock();
        let mut b = bench!();
        b.frame([0.5, 0.5, 0.5, 1.0], 1, SumStep::Scene, SumShown::Nothing);
        b.frame([0.5, 0.5, 0.5, 1.0], 1, SumStep::Base, SumShown::Nothing);
        b.frame([6.5, 6.5, 6.5, 1.0], 1, SumStep::Add, SumShown::Nothing);
        let last = b.frame([6.5, 6.5, 6.5, 1.0], 1, SumStep::Add, SumShown::Final).expect("a picture");
        assert!(near(last, [12.5, 12.5, 12.5, 1.0], 0.02), "{last:?}");
    }

    #[test]
    fn a_scene_where_nothing_changed_comes_out_the_same() {
        let _gpu = crate::test_gpu::lock();
        let mut b = bench!();
        let scene = [0.123, 0.456, 3.21, 0.25];
        let alone = b.frame(scene, 1, SumStep::Scene, SumShown::Frame).expect("a picture");
        let plain = [0.12, 0.46, 3.2, 0.25];
        b.frame(plain, 1, SumStep::Base, SumShown::Nothing);
        for _ in 0..60 {
            b.frame(plain, 1, SumStep::Add, SumShown::Nothing);
        }
        assert_eq!(b.frame(plain, 1, SumStep::Add, SumShown::Final), Some(alone));
    }

    /// Review focus 2: the window resized in the middle.
    #[test]
    fn a_frame_of_another_size_or_exposure_adds_nothing() {
        let _gpu = crate::test_gpu::lock();
        let mut b = bench!();
        let grey = [0.5, 0.5, 0.5, 1.0];
        let more = [0.9, 0.9, 0.9, 1.0];
        b.frame(grey, 1, SumStep::Scene, SumShown::Nothing);
        assert!(!b.complete(1), "no base yet");
        b.frame(grey, 1, SumStep::Base, SumShown::Nothing);
        assert!(b.complete(1));
        assert_eq!(b.frame(more, 2, SumStep::Add, SumShown::Final), None, "another picture's");
        assert!(!b.complete(2) && !b.complete(1), "one of its frames is missing");
        b.frame(grey, 3, SumStep::Base, SumShown::Nothing);
        assert!(b.complete(3));
        let other = b.frame_of((16, 8), more, 3, SumStep::Add, SumShown::Sum).expect("a picture");
        assert!(near(other, [0.9, 0.9, 0.9, 1.0], 1e-3), "the frame alone: {other:?}");
        assert!(!b.complete(3));
        // and it starts again at the new size
        b.frame_of((16, 8), [0.4, 0.4, 0.4, 1.0], 4, SumStep::Scene, SumShown::Kept);
        b.frame_of((16, 8), grey, 4, SumStep::Base, SumShown::Kept);
        let again = b.frame_of((16, 8), more, 4, SumStep::Add, SumShown::Sum).expect("a picture");
        assert!(near(again, [0.8, 0.8, 0.8, 1.0], 1e-3), "{again:?}");
        assert!(b.complete(4));
    }

    /// A stroke, a lamp of the scene turned on, another stroke: the light of the
    /// strokes alone is added.
    #[test]
    fn a_base_drawn_again_keeps_the_sum() {
        let _gpu = crate::test_gpu::lock();
        let mut b = bench!();
        let grey = |v: f64| [v, v, v, 1.0];
        b.frame(grey(0.5), 1, SumStep::Scene, SumShown::Nothing);
        b.frame(grey(0.5), 1, SumStep::Base, SumShown::Nothing);
        b.frame(grey(0.6), 1, SumStep::Add, SumShown::Nothing);
        b.frame(grey(0.9), 1, SumStep::Scene, SumShown::Sum);
        b.frame(grey(0.9), 1, SumStep::Rebase, SumShown::Kept);
        assert!(b.complete(1));
        b.frame(grey(1.0), 1, SumStep::Add, SumShown::Kept);
        let rest = b.frame(grey(0.9), 1, SumStep::Scene, SumShown::Sum).expect("a picture");
        assert!(near(rest, [1.1, 1.1, 1.1, 1.0], 2e-3), "{rest:?}");
        assert!(b.complete(1));
        // none to go on with: a frame of the sum is missing
        b.frame(grey(0.9), 7, SumStep::Rebase, SumShown::Kept);
        assert!(!b.complete(7) && !b.complete(1));
    }

    /// The card was busy, and one of the frames was left out: less light, that
    /// nothing else would tell.
    #[test]
    fn a_frame_that_never_came_is_told() {
        let _gpu = crate::test_gpu::lock();
        let mut b = bench!();
        let (grey, more) = ([0.5, 0.5, 0.5, 1.0], [0.6, 0.6, 0.6, 1.0]);
        b.frame(grey, 1, SumStep::Scene, SumShown::Nothing);
        b.frame(grey, 1, SumStep::Base, SumShown::Nothing);
        b.frame(more, 1, SumStep::Add, SumShown::Nothing);
        assert!(b.complete(1));
        b.nth += 1;
        assert_eq!(b.frame(more, 1, SumStep::Add, SumShown::Final), None, "it is no photo");
        assert!(!b.complete(1));
        // the last one of them, told by the frame that shows them
        b.frame(grey, 2, SumStep::Base, SumShown::Nothing);
        b.frame(more, 2, SumStep::Add, SumShown::Nothing);
        b.nth += 1;
        b.frame(grey, 2, SumStep::Scene, SumShown::Sum);
        assert!(!b.complete(2));
        // nor is the base's own absence hidden by another picture's
        b.nth = 1;
        b.frame(more, 3, SumStep::Add, SumShown::Nothing);
        assert!(!b.complete(3));
        // one the card refused to draw is as if it never came
        b.frame(grey, 4, SumStep::Scene, SumShown::Nothing);
        b.frame(grey, 4, SumStep::Base, SumShown::Nothing);
        b.frame(more, 4, SumStep::Add, SumShown::Nothing);
        assert!(b.complete(4));
        b.sums.spoiled();
        assert!(!b.complete(4));
        assert_eq!(b.frame(more, 4, SumStep::Add, SumShown::Final), None);
    }

    #[test]
    fn the_last_picture_is_shown_while_a_new_one_builds() {
        let _gpu = crate::test_gpu::lock();
        let mut b = bench!();
        let first = b.frame([0.2, 0.2, 0.2, 1.0], 1, SumStep::Over, SumShown::Kept).expect("a picture");
        assert!(near(first, [0.2, 0.2, 0.2, 1.0], 1e-3), "none is kept yet: the frame, {first:?}");
        b.frame([0.8, 0.4, 0.2, 1.0], 1, SumStep::Over, SumShown::Frame);
        for step in [SumStep::Base, SumStep::Add, SumStep::Over, SumStep::Scene] {
            let kept = b.frame([0.1, 0.1, 0.1, 1.0], 2, step, SumShown::Kept).expect("a picture");
            assert!(near(kept, [0.8, 0.4, 0.2, 1.0], 1e-3), "{step:?}: {kept:?}");
        }
        b.frame([0.3, 0.1, 0.1, 1.0], 2, SumStep::Add, SumShown::Kept);
        // at rest: the light over the frame of now
        let rest = b.frame([0.5, 0.5, 0.5, 1.0], 2, SumStep::Scene, SumShown::Sum).expect("a picture");
        assert!(near(rest, [0.7, 0.5, 0.5, 1.0], 1e-3), "{rest:?}");
        let grown = b.frame([0.1, 0.2, 0.1, 1.0], 2, SumStep::Add, SumShown::Sum).expect("a picture");
        assert!(near(grown, [0.7, 0.6, 0.5, 1.0], 1e-3), "the scene kept and its light: {grown:?}");
    }

    /// The frames of the window between those of a photo show the last
    /// picture, at the window's size: they leave the photo's alone.
    #[test]
    fn the_windows_frames_leave_a_photos_sum_alone() {
        let _gpu = crate::test_gpu::lock();
        let mut b = bench!();
        let window = (16, 8);
        b.frame_of(window, [0.8, 0.8, 0.8, 1.0], 1, SumStep::Over, SumShown::Frame);
        b.frame([0.5, 0.5, 0.5, 1.0], 9, SumStep::Scene, SumShown::Nothing);
        b.frame([0.5, 0.5, 0.5, 1.0], 9, SumStep::Base, SumShown::Nothing);
        let kept = b.frame_of(window, [0.1; 4], 1, SumStep::Over, SumShown::Kept).expect("a picture");
        assert!(near(kept, [0.8, 0.8, 0.8, 1.0], 1e-3), "{kept:?}");
        assert!(b.complete(9));
        let last = b.frame([0.6, 0.6, 0.6, 1.0], 9, SumStep::Add, SumShown::Final).expect("a picture");
        assert!(near(last, [0.6, 0.6, 0.6, 1.0], 1e-3), "{last:?}");
    }

    #[test]
    fn a_pixel_that_is_no_number_leaves_no_hole() {
        let _gpu = crate::test_gpu::lock();
        let mut b = bench!();
        let burnt = [f64::from(f32::MAX), 0.5, 0.5, 1.0];
        b.frame([0.5, 0.5, 0.5, 1.0], 1, SumStep::Scene, SumShown::Nothing);
        b.frame(burnt, 1, SumStep::Base, SumShown::Nothing);
        b.frame(burnt, 1, SumStep::Add, SumShown::Nothing);
        let last = b.frame(burnt, 1, SumStep::Add, SumShown::Final).expect("a picture");
        assert!(near(last, [0.5, 0.5, 0.5, 1.0], 1e-3), "{last:?}");
    }

    #[test]
    fn let_go_nothing_is_held() {
        let _gpu = crate::test_gpu::lock();
        let mut b = bench!();
        b.frame([0.5; 4], 1, SumStep::Scene, SumShown::Sum);
        b.frame([0.5; 4], 1, SumStep::Base, SumShown::Sum);
        b.sums.release();
        assert!(!b.complete(1));
        let what = PictureSum {
            id: 1,
            step: SumStep::Add,
            shown: SumShown::Final,
            nth: 1,
        };
        let input = flat(&b.device, &b.queue, SIZE, [0.5; 4]);
        let mut encoder = b.device.create_command_encoder(&Default::default());
        b.sums.encode(&b.device, &mut encoder, &input, SIZE, &what);
        assert!(b.sums.picture().is_none());
        assert!(!b.complete(1));
    }

    #[test]
    fn the_shader_is_valid_for_vulkan_and_metal() {
        let source = include_str!("shaders/picture_sum.wgsl");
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
    }
}

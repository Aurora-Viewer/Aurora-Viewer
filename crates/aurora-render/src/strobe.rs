//! One picture made of several poses of the same avatars, as a flash that goes
//! off several times while the shutter stays open (`shaders/strobe.wgsl`; the
//! photo mode's strobe, AV-5562). Aurora's own: none of the reference viewers
//! has it.
//!
//! A frame shows the scene without the avatars ([`StrobeStep::Empty`]), then one
//! frame shows it with each of their poses, and what each pose has that the
//! scene has not is joined to those before it: the nearest body covers the
//! others (Solid), or each is laid over the last, see-through (Ghosts). Nothing
//! is added up, as light painting does (picture_sum.rs): two shadows that
//! overlap are no darker than one, and a body that holds still is one body.
//!
//! It stands between the anti-aliasing and the depth of field for Solid, whose
//! poses make one scene with a depth of its own, and after it for Ghosts, each
//! with the blur of its own (renderer.rs). Its targets exist only while a frame
//! asks for them.

use crate::curvature::Curvature;
use crate::dof::PostInputs;
use crate::pipeline_cache::CachedPipelines;
use crate::renderer::DEPTH_FORMAT;
use crate::types::{StrobeFrame, StrobeShown, StrobeStep, StrobeStyle};
use bytemuck::{Pod, Zeroable};
use glam::Mat4;

const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
/// How much of a pixel the body in it covers, and how far that body is: the depth of
/// the picture is that of a window before it.
const COVER_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rg16Float;

/// The share of its light a pixel must change by to be a pose's: not at all
/// under the first, whole from the second. What a pose does not touch comes out
/// the same in every frame, to the last bit, but where rays are traced: their
/// noise is not a change, and it is larger with fewer of them.
const CHANGE: (f32, f32) = (0.004, 0.03);
const CHANGE_TRACED: (f32, f32) = (0.02, 0.06);
const CHANGE_QUICK: (f32, f32) = (0.05, 0.12);

/// How the light of a strobe's frames is traced.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Rays {
    None,
    /// As many as a photo's.
    All,
    Few,
}

impl Rays {
    fn change(self) -> (f32, f32) {
        match self {
            Rays::None => CHANGE,
            Rays::All => CHANGE_TRACED,
            Rays::Few => CHANGE_QUICK,
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Rule {
    strength: f32,
    least: f32,
    whole: f32,
    first: f32,
}

/// The poses joined so far, or a whole picture: its colours, its depth, and how
/// much of each pixel the body in it covers.
struct Layer {
    color: wgpu::TextureView,
    depth: wgpu::TextureView,
    cover: wgpu::TextureView,
    /// The scene under the Ghosts, with their light and their shadows.
    floor: Option<wgpu::TextureView>,
    post_bg: wgpu::BindGroup,
}

/// The picture under way.
struct Work {
    size: (u32, u32),
    /// The scene without the avatars, and the depth of what is solid in it.
    empty: (wgpu::TextureView, wgpu::TextureView),
    layers: [Layer; 2],
    /// The layer the last pose is in.
    last: usize,
    /// Whose it is, and how many poses are in; none once one is missing.
    held: Option<(u64, u32)>,
}

/// A frame to join: its colours, its depth, and the depth of what is solid in it
/// (a see-through face is not), all of the same size or smaller.
#[derive(Clone, Copy)]
pub(crate) struct Input<'a> {
    pub color: &'a wgpu::TextureView,
    pub depth: &'a wgpu::TextureView,
    pub solid: &'a wgpu::TextureView,
}

/// A picture to go on with: the post pass's bind group that reads it, its
/// colours, and its depth where it is no longer the frame's.
pub(crate) type Joined<'a> = (&'a wgpu::BindGroup, &'a wgpu::TextureView, &'a wgpu::TextureView);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Out {
    None,
    Work,
    Shown,
}

pub(crate) struct Strobe {
    layout: wgpu::BindGroupLayout,
    rule: wgpu::Buffer,
    empty: wgpu::RenderPipeline,
    frame: wgpu::RenderPipeline,
    solid: wgpu::RenderPipeline,
    ghosts: wgpu::RenderPipeline,
    work: Option<Work>,
    /// The view's own: the last whole picture, its size, and whether it holds
    /// one.
    shown: Option<((u32, u32), Layer, bool)>,
    /// The depth of what is solid in the frame ([`Strobe::keep_solid`]).
    kept: Option<(wgpu::Texture, wgpu::TextureView)>,
    /// It is the depth of the frame under way.
    fresh: bool,
    out: Out,
    /// The camera of the picture shown, and whether the last frame renewed it.
    camera: Option<Camera>,
    renewed: bool,
}

/// What a point of a picture is placed with: from its image to the scene, and how
/// the world was bent.
pub(crate) type Camera = (Mat4, Curvature);

impl Strobe {
    pub(crate) fn new(device: &wgpu::Device) -> Strobe {
        let entry = |binding, ty| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty,
            count: None,
        };
        let tex = |binding, sample_type| {
            let ty = wgpu::BindingType::Texture {
                sample_type,
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            };
            entry(binding, ty)
        };
        let color = wgpu::TextureSampleType::Float { filterable: false };
        let depth = wgpu::TextureSampleType::Depth;
        let uniform = wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Uniform,
            has_dynamic_offset: false,
            min_binding_size: None,
        };
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("strobe"),
            entries: &[
                tex(0, color),
                tex(1, depth),
                tex(2, depth),
                tex(3, color),
                tex(4, depth),
                tex(5, color),
                tex(6, depth),
                tex(7, color),
                tex(8, color),
                entry(9, uniform),
            ],
        });
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("strobe"),
            source: wgpu::ShaderSource::Wgsl(include_str!("shaders/strobe.wgsl").into()),
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("strobe"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = |fs: &str, targets: &[Option<wgpu::ColorTargetState>]| {
            device.create_render_pipeline_cached(&wgpu::RenderPipelineDescriptor {
                label: Some(fs),
                layout: Some(&pipeline_layout),
                vertex: wgpu::VertexState {
                    module: &module,
                    entry_point: Some("vs_strobe"),
                    compilation_options: Default::default(),
                    buffers: &[],
                },
                fragment: Some(wgpu::FragmentState {
                    module: &module,
                    entry_point: Some(fs),
                    compilation_options: Default::default(),
                    targets,
                }),
                primitive: wgpu::PrimitiveState::default(),
                // (each depth is written as the shader gives it)
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: DEPTH_FORMAT,
                    depth_write_enabled: Some(true),
                    depth_compare: Some(wgpu::CompareFunction::Always),
                    stencil: Default::default(),
                    bias: Default::default(),
                }),
                multisample: wgpu::MultisampleState::default(),
                multiview_mask: None,
                cache: None,
            })
        };
        let all = [Some(FORMAT.into()), Some(COVER_FORMAT.into()), Some(FORMAT.into())];
        Strobe {
            empty: pipeline("fs_empty", &all[..1]),
            frame: pipeline("fs_frame", &all[..1]),
            solid: pipeline("fs_solid", &all[..2]),
            ghosts: pipeline("fs_ghosts", &all),
            rule: device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("strobe"),
                size: std::mem::size_of::<Rule>() as u64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }),
            layout,
            work: None,
            shown: None,
            kept: None,
            fresh: false,
            out: Out::None,
            camera: None,
            renewed: false,
        }
    }

    /// Whether `keep_solid` would make a texture for a scene of `size`.
    pub(crate) fn needs_solid(&self, size: wgpu::Extent3d) -> bool {
        self.kept.as_ref().is_none_or(|(texture, _)| texture.size() != size)
    }

    /// The texture `keep_solid` copies into.
    pub(crate) fn make_solid(&mut self, device: &wgpu::Device, size: wgpu::Extent3d) {
        let usage = wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST;
        let made = crate::renderer::make_view(device, "strobe solid", size.width, size.height, DEPTH_FORMAT, 1, usage);
        self.kept = Some(made);
    }

    /// No room for it: the frame's whole depth stands for it.
    pub(crate) fn refused_solid(&mut self) {
        self.kept = None;
    }

    /// `depth` is that of what is solid in the frame about to be drawn.
    pub(crate) fn keep_solid(&mut self, encoder: &mut wgpu::CommandEncoder, depth: &wgpu::Texture) {
        let kept = self.kept.as_ref().filter(|(kept, _)| kept.size() == depth.size());
        self.fresh = kept.is_some();
        if let Some((kept, _)) = kept {
            encoder.copy_texture_to_texture(depth.as_image_copy(), kept.as_image_copy(), depth.size());
        }
    }

    /// It, once a frame: another frame's says nothing of this one.
    pub(crate) fn take_solid(&mut self) -> Option<&wgpu::TextureView> {
        let fresh = std::mem::take(&mut self.fresh);
        self.kept.as_ref().filter(|_| fresh).map(|(_, view)| view)
    }

    /// Whether `ensure_targets` would make any for `what`.
    pub(crate) fn needs(&self, what: &StrobeFrame, size: (u32, u32)) -> bool {
        self.needs_work(what, size) || self.needs_shown(what, size)
    }

    fn needs_work(&self, what: &StrobeFrame, size: (u32, u32)) -> bool {
        let ghosts = what.style == StrobeStyle::Ghosts;
        let fits = |w: &Work| w.size == size && w.layers.iter().all(|layer| layer.floor.is_some() >= ghosts);
        what.step == StrobeStep::Empty && !self.work.as_ref().is_some_and(fits)
    }

    fn needs_shown(&self, what: &StrobeFrame, size: (u32, u32)) -> bool {
        let shows = matches!(what.shown, StrobeShown::Frame | StrobeShown::Kept | StrobeShown::Whole);
        shows && self.shown.as_ref().is_none_or(|(s, ..)| *s != size)
    }

    /// The targets `what` takes at `size` (the renderer makes them first,
    /// checked: renderer.rs `first_use`).
    pub(crate) fn ensure_targets(&mut self, device: &wgpu::Device, what: &StrobeFrame, size: (u32, u32), post: &PostInputs) {
        let view = |label: &str, format| {
            // (the depth goes on as the scene's own does: read, tested against
            // and copied)
            let usage = wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_SRC;
            crate::renderer::make_view(device, label, size.0, size.1, format, 1, usage).1
        };
        let ghosts = what.style == StrobeStyle::Ghosts;
        let layer = |label: &str, floor: bool| {
            let color = view(label, FORMAT);
            Layer {
                post_bg: post.group(device, "post (strobe)", &color),
                color,
                depth: view("strobe depth", DEPTH_FORMAT),
                cover: view("strobe cover", COVER_FORMAT),
                floor: floor.then(|| view("strobe floor", FORMAT)),
            }
        };
        if self.needs_work(what, size) {
            self.work = None;
            self.work = Some(Work {
                size,
                empty: (view("strobe empty", FORMAT), view("strobe empty depth", DEPTH_FORMAT)),
                layers: [layer("strobe a", ghosts), layer("strobe b", ghosts)],
                last: 0,
                held: None,
            });
        }
        if self.needs_shown(what, size) {
            self.shown = None;
            self.shown = Some((size, layer("strobe shown", false), false));
        }
    }

    /// The video memory has no room for what `what` takes: the poses under way
    /// are let go, and the picture shown if it is not whole either.
    pub(crate) fn refused(&mut self, what: &StrobeFrame) {
        if what.step == StrobeStep::Empty {
            self.work = None;
        }
        if self.shown.as_ref().is_some_and(|(.., kept)| !kept) {
            self.shown = None;
        }
    }

    /// The picture to go on with after the frame [`Strobe::join`] took last.
    /// None when there is none to show, or its targets are missing.
    pub(crate) fn picture(&self) -> Option<Joined<'_>> {
        let layer = match self.out {
            Out::None => None,
            Out::Work => self.work.as_ref().map(|w| &w.layers[w.last]),
            Out::Shown => self.shown.as_ref().map(|(_, layer, _)| layer),
        };
        layer.map(|l| (&l.post_bg, &l.color, &l.depth))
    }

    /// The depth of the picture the last frame showed, its size and the camera it was
    /// drawn with; none when it showed another.
    pub(crate) fn shown_depth(&self) -> Option<(&wgpu::TextureView, (u32, u32), Camera)> {
        let (size, layer, _) = self.shown.as_ref().filter(|(.., kept)| *kept && self.out == Out::Shown)?;
        Some((&layer.depth, *size, self.camera?))
    }

    /// The last frame was drawn with `camera`.
    pub(crate) fn seen(&mut self, camera: Camera) {
        if std::mem::take(&mut self.renewed) || self.camera.is_none() {
            self.camera = Some(camera);
        }
    }

    /// The last frame was never drawn: what it joined is not there.
    pub(crate) fn spoiled(&mut self) {
        if let Some(work) = &mut self.work {
            work.held = None;
        }
        if let Some((.., kept)) = &mut self.shown {
            *kept = false;
        }
    }

    /// The frame `input` taken as `what` says
    /// ([`Strobe::picture`] is what comes out). False when a frame of the
    /// picture asked is missing.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn join(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        input: Input,
        size: (u32, u32),
        what: &StrobeFrame,
        rays: Rays,
    ) -> bool {
        self.out = Out::None;
        self.renewed = false;
        let Strobe {
            renewed,
            layout,
            rule,
            empty,
            frame,
            solid,
            ghosts,
            work,
            shown,
            out,
            ..
        } = self;
        let mut run = |pipeline: &wgpu::RenderPipeline,
                       scene: (&wgpu::TextureView, &wgpu::TextureView),
                       before: Option<&Layer>,
                       target: (&wgpu::TextureView, &wgpu::TextureView, &[&wgpu::TextureView])| {
            let views = [
                input.color,
                input.depth,
                input.solid,
                scene.0,
                scene.1,
                before.map_or(input.color, |b| &b.color),
                before.map_or(input.depth, |b| &b.depth),
                before.map_or(input.color, |b| &b.cover),
                before.and_then(|b| b.floor.as_ref()).unwrap_or(input.color),
            ];
            let mut entries: Vec<_> = views
                .iter()
                .enumerate()
                .map(|(k, view)| wgpu::BindGroupEntry {
                    binding: k as u32,
                    resource: wgpu::BindingResource::TextureView(view),
                })
                .collect();
            entries.push(wgpu::BindGroupEntry {
                binding: 9,
                resource: rule.as_entire_binding(),
            });
            let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("strobe"),
                layout,
                entries: &entries,
            });
            let color = |view| {
                Some(wgpu::RenderPassColorAttachment {
                    view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                        store: wgpu::StoreOp::Store,
                    },
                })
            };
            let mut colors = vec![color(target.0)];
            colors.extend(target.2.iter().copied().map(color));
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("strobe"),
                color_attachments: &colors,
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: target.1,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(0.0),
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: None,
                }),
                ..Default::default()
            });
            pass.set_pipeline(pipeline);
            pass.set_bind_group(0, &group, &[]);
            pass.draw(0..3, 0..1);
        };
        let here = work.as_mut().filter(|w| w.size == size);
        match (what.step, here) {
            (StrobeStep::Empty, Some(w)) => {
                // (what is not before it is not read)
                run(empty, (input.color, input.depth), None, (&w.empty.0, &w.empty.1, &[]));
                w.held = Some((what.id, 0));
            }
            (StrobeStep::Pose { strength }, Some(w)) if what.nth > 0 && w.held == Some((what.id, what.nth - 1)) => {
                let (least, whole) = rays.change();
                let own = Rule {
                    strength,
                    least,
                    whole,
                    first: if what.nth == 1 { 1.0 } else { 0.0 },
                };
                queue.write_buffer(rule, 0, bytemuck::bytes_of(&own));
                let pipeline = match what.style {
                    StrobeStyle::Solid => solid,
                    StrobeStyle::Ghosts => ghosts,
                };
                let next = 1 - w.last;
                let (was, to) = (&w.layers[w.last], &w.layers[next]);
                let mut more = vec![&to.cover];
                if what.style == StrobeStyle::Ghosts {
                    more.extend(&to.floor);
                }
                run(pipeline, (&w.empty.0, &w.empty.1), Some(was), (&to.color, &to.depth, &more));
                w.last = next;
                w.held = Some((what.id, what.nth));
            }
            // (another picture's, another size, or none: this one misses a
            // frame)
            (StrobeStep::Empty | StrobeStep::Pose { .. }, _) => {
                if let Some(w) = work {
                    w.held = None;
                }
            }
            (StrobeStep::Over, _) => {}
        }
        let mut held = work.as_mut().filter(|w| w.size == size && w.held == Some((what.id, what.nth)));
        let complete = held.is_some() || !what.step.compared();
        let whole = held.take_if(|_| what.nth > 0);
        match what.shown {
            StrobeShown::Nothing => return complete,
            StrobeShown::Final => {
                if whole.is_some() {
                    *out = Out::Work;
                }
                return complete && whole.is_some();
            }
            _ => {}
        }
        let Some((_, layer, kept)) = shown.as_mut().filter(|(s, ..)| *s == size) else {
            return false;
        };
        *out = Out::Shown;
        match (what.shown, whole) {
            // (the same size and the same formats: no copy)
            (StrobeShown::Whole, Some(w)) => {
                let last = &mut w.layers[w.last];
                std::mem::swap(layer, last);
                std::mem::swap(&mut layer.floor, &mut last.floor);
                // (it is not there to go on with)
                w.held = None;
                *renewed = true;
            }
            (StrobeShown::Kept | StrobeShown::Whole, _) if *kept => return complete,
            // (none is kept: the frame stands for it, and is not one to keep)
            _ => {
                run(frame, (input.color, input.depth), None, (&layer.color, &layer.depth, &[]));
                *renewed = true;
                *kept = what.shown == StrobeShown::Frame;
                return complete && *kept;
            }
        }
        *kept = true;
        complete
    }

    /// The targets are let go.
    pub(crate) fn release(&mut self) {
        self.work = None;
        self.shown = None;
        self.kept = None;
        self.out = Out::None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_gpu::{Post, pixels};

    const SIZE: (u32, u32) = (16, 12);
    const COUNT: usize = (SIZE.0 * SIZE.1) as usize;

    /// A frame: its colours and its depths, row by row.
    #[derive(Clone)]
    struct Shot {
        color: Vec<[f32; 4]>,
        depth: Vec<f32>,
        solid: Vec<f32>,
    }

    impl Shot {
        /// A wall 10 m away, of one colour.
        fn wall(rgb: [f32; 3]) -> Shot {
            Shot {
                color: vec![[rgb[0], rgb[1], rgb[2], 0.1]; COUNT],
                depth: vec![0.01; COUNT],
                solid: vec![0.01; COUNT],
            }
        }

        /// The same with a see-through face at `depth` in columns `x`, that writes
        /// it as some orders do.
        fn veiled(&self, x: std::ops::Range<u32>, rgb: [f32; 3], depth: f32) -> Shot {
            let mut shot = self.with(x, rgb, Some(depth));
            shot.solid.clone_from(&self.solid);
            shot
        }

        /// The same with `rgb` in columns `x`, at `depth` where it is a body, else
        /// on the wall.
        fn with(&self, x: std::ops::Range<u32>, rgb: [f32; 3], depth: Option<f32>) -> Shot {
            let mut shot = self.clone();
            for k in (0..COUNT).filter(|k| x.contains(&(*k as u32 % SIZE.0))) {
                shot.color[k] = [rgb[0], rgb[1], rgb[2], 0.5];
                if let Some(d) = depth {
                    (shot.depth[k], shot.solid[k]) = (d, d);
                }
            }
            shot
        }
    }

    struct Bench {
        device: wgpu::Device,
        queue: wgpu::Queue,
        post: Post,
        strobe: Strobe,
    }

    impl Bench {
        fn new(device: wgpu::Device, queue: wgpu::Queue) -> Bench {
            let (post, strobe) = (Post::new(&device, &queue), Strobe::new(&device));
            Bench {
                device,
                queue,
                post,
                strobe,
            }
        }

        /// The frame's colours as a texture of whole floats, and its depths.
        fn upload(&self, shot: &Shot) -> [wgpu::TextureView; 3] {
            let color = self.upload_one(bytemuck::cast_slice(&shot.color), &shot.depth);
            let solid = self.upload_one(bytemuck::cast_slice(&shot.color), &shot.solid);
            [color.0, color.1, solid.1]
        }

        /// The depth is one only a pass can write.
        fn upload_one(&self, colors: &[u8], depths: &[f32]) -> (wgpu::TextureView, wgpu::TextureView) {
            let make = |format, usage| {
                let usage = usage | wgpu::TextureUsages::TEXTURE_BINDING;
                crate::renderer::make_view(&self.device, "shot", SIZE.0, SIZE.1, format, 1, usage)
            };
            let write = |texture: &wgpu::Texture, bytes: &[u8], pixel: u32| {
                self.queue.write_texture(
                    texture.as_image_copy(),
                    bytes,
                    wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(SIZE.0 * pixel),
                        rows_per_image: None,
                    },
                    texture.size(),
                );
            };
            let (color, color_view) = make(wgpu::TextureFormat::Rgba32Float, wgpu::TextureUsages::COPY_DST);
            write(&color, colors, 16);
            let (flat, flat_view) = make(wgpu::TextureFormat::R32Float, wgpu::TextureUsages::COPY_DST);
            write(&flat, bytemuck::cast_slice(depths), 4);
            let (_, depth_view) = make(DEPTH_FORMAT, wgpu::TextureUsages::RENDER_ATTACHMENT);
            let source = "@group(0) @binding(0) var t: texture_2d<f32>;
@vertex fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    return vec4<f32>(f32((i << 1u) & 2u) * 2.0 - 1.0, f32(i & 2u) * 2.0 - 1.0, 0.0, 1.0);
}
@fragment fn fs(@builtin(position) at: vec4<f32>) -> @builtin(frag_depth) f32 {
    return textureLoad(t, vec2<i32>(at.xy), 0).x;
}";
            let module = self.device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: None,
                source: wgpu::ShaderSource::Wgsl(source.into()),
            });
            let pipeline = self.device.create_render_pipeline_cached(&wgpu::RenderPipelineDescriptor {
                label: None,
                layout: None,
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
                    targets: &[],
                }),
                primitive: Default::default(),
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: DEPTH_FORMAT,
                    depth_write_enabled: Some(true),
                    depth_compare: Some(wgpu::CompareFunction::Always),
                    stencil: Default::default(),
                    bias: Default::default(),
                }),
                multisample: Default::default(),
                multiview_mask: None,
                cache: None,
            });
            let group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: None,
                layout: &pipeline.get_bind_group_layout(0),
                entries: &[wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&flat_view),
                }],
            });
            let mut encoder = self.device.create_command_encoder(&Default::default());
            {
                let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                        view: &depth_view,
                        depth_ops: Some(wgpu::Operations {
                            load: wgpu::LoadOp::Clear(0.0),
                            store: wgpu::StoreOp::Store,
                        }),
                        stencil_ops: None,
                    }),
                    ..Default::default()
                });
                pass.set_pipeline(&pipeline);
                pass.set_bind_group(0, &group, &[]);
                pass.draw(0..3, 0..1);
            }
            self.queue.submit([encoder.finish()]);
            (color_view, depth_view)
        }

        /// A frame taken: whether none is missing, and the picture after it.
        fn frame(&mut self, shot: &Shot, what: StrobeFrame, rays: Rays) -> (bool, Option<Vec<[f32; 4]>>) {
            let [color, depth, solid] = self.upload(shot);
            let input = Input {
                color: &color,
                depth: &depth,
                solid: &solid,
            };
            if self.strobe.needs(&what, SIZE) {
                self.strobe.ensure_targets(&self.device, &what, SIZE, &self.post.inputs());
            }
            assert!(!self.strobe.needs(&what, SIZE));
            let mut encoder = self.device.create_command_encoder(&Default::default());
            let whole = self.strobe.join(&self.device, &self.queue, &mut encoder, input, SIZE, &what, rays);
            let picture = self.strobe.picture().map(|(_, color, _)| color.clone());
            self.queue.submit([encoder.finish()]);
            (whole, picture.map(|view| pixels(&self.device, &self.queue, &view, SIZE)))
        }

        /// The photo of `poses`, oldest first, each with its strength.
        fn photo(&mut self, style: StrobeStyle, empty: &Shot, poses: &[(Shot, f32)], rays: Rays) -> Vec<[f32; 4]> {
            let what = |step, nth: usize, last| StrobeFrame {
                id: 7,
                step,
                shown: if last { StrobeShown::Final } else { StrobeShown::Nothing },
                style,
                nth: nth as u32,
                quick: false,
            };
            assert_eq!(self.frame(empty, what(StrobeStep::Empty, 0, false), rays), (true, None));
            let mut picture = None;
            for (k, (shot, strength)) in poses.iter().enumerate() {
                let step = StrobeStep::Pose { strength: *strength };
                let (whole, shown) = self.frame(shot, what(step, k + 1, k + 1 == poses.len()), rays);
                assert!(whole);
                picture = shown;
            }
            picture.expect("the photo")
        }
    }

    macro_rules! bench {
        () => {{
            let Some((device, queue)) = crate::test_gpu::device() else {
                return;
            };
            Bench::new(device, queue)
        }};
    }

    /// A depth texture's pixels, row by row.
    fn depth_of(device: &wgpu::Device, queue: &wgpu::Queue, depth: &wgpu::TextureView) -> Vec<f32> {
        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: u64::from(256 * SIZE.1),
            usage: wgpu::BufferUsages::COPY_SRC | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let mut encoder = device.create_command_encoder(&Default::default());
        encoder.copy_texture_to_buffer(
            depth.texture().as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(256),
                    rows_per_image: None,
                },
            },
            depth.texture().size(),
        );
        queue.submit([encoder.finish()]);
        let all: Vec<f32> = crate::test_gpu::read(device, queue, &buffer);
        all.chunks(64).flat_map(|row| &row[..SIZE.0 as usize]).copied().collect()
    }

    /// The pixel at column `x`, the same in each row.
    fn column(picture: &[[f32; 4]], x: u32) -> [f32; 3] {
        let own = |y: u32| picture[(y * SIZE.0 + x) as usize];
        assert!((0..SIZE.1).all(|y| own(y) == own(0)));
        let [r, g, b, _] = own(0);
        [r, g, b]
    }

    fn near(a: [f32; 3], b: [f32; 3], by: f32) -> bool {
        a.iter().zip(&b).all(|(a, b)| (a - b).abs() <= by)
    }

    const WALL: [f32; 3] = [0.5, 0.4, 0.3];
    const SKIN: [f32; 3] = [0.9, 0.6, 0.5];
    const DRESS: [f32; 3] = [0.1, 0.2, 0.7];
    const SHADE: [f32; 3] = [0.2, 0.16, 0.12];
    const SOLID: StrobeStyle = StrobeStyle::Solid;
    const GHOSTS: StrobeStyle = StrobeStyle::Ghosts;

    #[test]
    fn an_empty_scene_comes_out_as_it_is() {
        let _gpu = crate::test_gpu::lock();
        let mut b = bench!();
        let mut scene = Shot::wall(WALL);
        // a sky (no depth), and a lamp brighter than white
        (scene.depth[5], scene.solid[5]) = (0.0, 0.0);
        scene.color[9] = [40.0, 30.0, 20.0, 0.9];
        for style in [SOLID, GHOSTS] {
            let poses = vec![(scene.clone(), 0.5); 4];
            let picture = b.photo(style, &scene, &poses, Rays::None);
            for (got, was) in picture.iter().zip(&scene.color) {
                assert!(
                    got.iter().zip(was).all(|(a, b)| (a - b).abs() <= 1e-3 * b.abs().max(0.1)),
                    "{got:?} {was:?}"
                );
            }
        }
    }

    /// Someone who stands still for the whole recording.
    #[test]
    fn a_body_that_does_not_move_is_one_body() {
        let _gpu = crate::test_gpu::lock();
        let mut b = bench!();
        let scene = Shot::wall(WALL);
        let pose = scene.with(4..9, SKIN, Some(0.05)).with(9..12, SHADE, None);
        for style in [SOLID, GHOSTS] {
            let poses = [(pose.clone(), 0.5), (pose.clone(), 0.5), (pose.clone(), 0.5), (pose.clone(), 1.0)];
            let picture = b.photo(style, &scene, &poses, Rays::None);
            for (got, was) in picture.iter().zip(&pose.color) {
                assert!(got.iter().zip(was).all(|(a, b)| (a - b).abs() <= 1e-3), "{style:?} {got:?} {was:?}");
            }
        }
    }

    #[test]
    fn the_nearer_pose_covers_the_farther_one() {
        let _gpu = crate::test_gpu::lock();
        let mut b = bench!();
        let scene = Shot::wall(WALL);
        let far = (scene.with(2..9, DRESS, Some(0.04)), 1.0);
        let close = (scene.with(6..13, SKIN, Some(0.06)), 1.0);
        for poses in [[far.clone(), close.clone()], [close.clone(), far.clone()]] {
            let picture = b.photo(SOLID, &scene, &poses, Rays::None);
            assert!(near(column(&picture, 0), WALL, 1e-3));
            assert!(near(column(&picture, 4), DRESS, 1e-3));
            assert!(near(column(&picture, 7), SKIN, 1e-3), "{:?}", column(&picture, 7));
            assert!(near(column(&picture, 11), SKIN, 1e-3));
            // the lens, after it, needs the depth of what shows
            let (_, _, depth) = b.strobe.picture().expect("the photo");
            let depth = depth_of(&b.device, &b.queue, depth);
            for (x, d) in [(0, 0.01), (4, 0.04), (7, 0.06), (11, 0.06)] {
                assert_eq!(depth[x], d, "{x}");
            }
        }
    }

    /// A veil, thin hair: some orders of the see-through faces write the depth and
    /// others do not, the view's and the photo's among them. It is no body either
    /// way: over another pose's face it would show the wall, not the face.
    #[test]
    fn a_see_through_face_is_no_body() {
        let _gpu = crate::test_gpu::lock();
        let mut b = bench!();
        let scene = Shot::wall(WALL);
        let face = (scene.with(6..13, SKIN, Some(0.04)), 1.0);
        let tint = [0.5, 0.3, 0.5];
        for written in [true, false] {
            let veil = if written {
                scene.veiled(2..9, tint, 0.06)
            } else {
                scene.with(2..9, tint, None)
            };
            for poses in [[face.clone(), (veil.clone(), 1.0)], [(veil, 1.0), face.clone()]] {
                let picture = b.photo(SOLID, &scene, &poses, Rays::None);
                assert!(near(column(&picture, 4), tint, 1e-3), "over the wall: {:?}", column(&picture, 4));
                assert!(near(column(&picture, 7), SKIN, 1e-3), "{written}: {:?}", column(&picture, 7));
            }
        }
    }

    /// Someone who dances behind a window: the panes are nearer than the body, and
    /// are there in every frame.
    #[test]
    fn a_body_behind_a_window_is_one() {
        let _gpu = crate::test_gpu::lock();
        let mut b = bench!();
        let window = Shot::wall(WALL).veiled(0..16, WALL, 0.08);
        let behind = |x, rgb, depth: f32| {
            let mut shot = window.with(x, rgb, Some(depth));
            shot.depth.fill(0.08);
            (shot, 1.0)
        };
        let poses = [behind(2..9, DRESS, 0.05), behind(6..13, SKIN, 0.04)];
        let picture = b.photo(SOLID, &window, &poses, Rays::None);
        assert!(near(column(&picture, 3), DRESS, 1e-3) && near(column(&picture, 11), SKIN, 1e-3));
        assert!(near(column(&picture, 0), WALL, 1e-3));
        // where two of them cross, the nearer one is before the other, though the panes
        // are as far in both
        for poses in [poses.clone(), [poses[1].clone(), poses[0].clone()]] {
            let picture = b.photo(SOLID, &window, &poses, Rays::None);
            assert!(near(column(&picture, 7), DRESS, 1e-3), "{:?}", column(&picture, 7));
        }
    }

    /// Two dancers' shadows cross on the floor.
    #[test]
    fn overlapping_shadows_are_no_darker_than_one() {
        let _gpu = crate::test_gpu::lock();
        let mut b = bench!();
        let scene = Shot::wall(WALL);
        let shadows = [scene.with(2..9, SHADE, None), scene.with(6..13, SHADE, None)];
        for style in [SOLID, GHOSTS] {
            let poses = [(shadows[0].clone(), 0.5), (shadows[1].clone(), 1.0)];
            let picture = b.photo(style, &scene, &poses, Rays::None);
            assert!(near(column(&picture, 7), SHADE, 1e-3), "{style:?}: {:?}", column(&picture, 7));
            let alone = column(&picture, 3);
            let half = std::array::from_fn(|k| 0.5 * (WALL[k] + SHADE[k]));
            assert!(near(alone, if style == SOLID { SHADE } else { half }, 1e-3), "{alone:?}");
        }
    }

    /// Traced light is never twice the same: no pose is chosen for it.
    #[test]
    fn noise_under_the_threshold_leaves_no_trace() {
        let _gpu = crate::test_gpu::lock();
        let mut b = bench!();
        let scene = Shot::wall(WALL);
        let noisy = |by: f32| scene.with(0..16, WALL.map(|v| v * (1.0 + by)), None);
        for (rays, by) in [(Rays::All, 0.015), (Rays::Few, 0.04), (Rays::None, 0.003)] {
            for style in [SOLID, GHOSTS] {
                let picture = b.photo(style, &scene, &[(noisy(-by), 0.5), (noisy(by), 1.0)], rays);
                assert!(near(column(&picture, 3), WALL, 1e-3), "{rays:?} {:?}", column(&picture, 3));
            }
        }
        // and a shadow stays one
        let picture = b.photo(SOLID, &scene, &[(scene.with(2..9, SHADE, None), 1.0)], Rays::Few);
        assert!(near(column(&picture, 5), SHADE, 1e-3));
    }

    /// An arm drawn over the scene, its outline mixed with the bright wall behind
    /// it by the anti-aliasing: over the dark dress of another pose, the wall must
    /// not show between them.
    #[test]
    fn an_edge_over_another_pose_shows_no_background() {
        let _gpu = crate::test_gpu::lock();
        let mut b = bench!();
        let wall = [0.9, 0.9, 0.9];
        let scene = Shot::wall(wall);
        let half = |c: [f32; 3]| std::array::from_fn(|k| 0.5 * (c[k] + wall[k]));
        let dress = (scene.with(0..16, DRESS, Some(0.04)), 1.0);
        let arm = [0.15, 0.1, 0.1];
        let arm = (
            scene
                .with(4..5, half(arm), Some(0.06))
                .with(5..10, arm, Some(0.06))
                .with(10..11, half(arm), Some(0.06)),
            1.0,
        );
        let wanted: [f32; 3] = std::array::from_fn(|k| 0.5 * ([0.15, 0.1, 0.1][k] + DRESS[k]));
        for poses in [[dress.clone(), arm.clone()], [arm.clone(), dress.clone()]] {
            let picture = b.photo(SOLID, &scene, &poses, Rays::None);
            for x in [4, 10] {
                let got = column(&picture, x);
                // (kept between the two colours drawn there, it is not quite the
                // one an anti-aliasing of the two would give; as drawn, the
                // wall is 0.4 off)
                assert!(near(got, wanted, 0.11), "{x}: {got:?} for {wanted:?}");
            }
            assert!(near(column(&picture, 3), DRESS, 1e-3) && near(column(&picture, 7), [0.15, 0.1, 0.1], 1e-3));
        }
        // over the scene alone it is as it was drawn
        let picture = b.photo(SOLID, &scene, &[arm], Rays::None);
        assert!(near(column(&picture, 4), half([0.15, 0.1, 0.1]), 1e-3));
    }

    #[test]
    fn ghosts_are_laid_from_the_oldest_to_the_newest() {
        let _gpu = crate::test_gpu::lock();
        let mut b = bench!();
        let scene = Shot::wall(WALL);
        // (whoever is nearer)
        let poses = [
            (scene.with(2..9, DRESS, Some(0.06)), 0.5),
            (scene.with(5..12, SKIN, Some(0.04)), 0.5),
            (scene.with(8..15, SHADE, Some(0.05)), 1.0),
        ];
        let picture = b.photo(GHOSTS, &scene, &poses, Rays::None);
        let mix = |a: [f32; 3], b: [f32; 3]| std::array::from_fn(|k| 0.5 * (a[k] + b[k]));
        assert!(near(column(&picture, 3), mix(WALL, DRESS), 1e-3));
        assert!(near(column(&picture, 6), mix(mix(WALL, DRESS), SKIN), 1e-3));
        assert!(near(column(&picture, 10), SHADE, 1e-3), "the last one in full");
        assert!(near(column(&picture, 15), WALL, 1e-3));
        // the amount of glow goes with the colours
        assert!((picture[10][3] - 0.5).abs() < 0.01 && (picture[15][3] - 0.1).abs() < 0.01);
        assert!((picture[3][3] - 0.3).abs() < 0.01);
    }

    /// A lamp in the last pose's hand lights the whole floor: that is a change of
    /// the floor, which must not wipe out the ghosts that stand on it. Nor does
    /// their shadow, twice.
    #[test]
    fn light_and_shadows_change_the_floor_under_the_ghosts() {
        let _gpu = crate::test_gpu::lock();
        let mut b = bench!();
        let scene = Shot::wall(WALL);
        let lit = [0.8, 0.7, 0.4];
        let half = |a: [f32; 3], b: [f32; 3]| std::array::from_fn(|k| 0.5 * (a[k] + b[k]));
        let last = Shot::wall(lit).with(10..14, SKIN, Some(0.05));
        let ghost = scene.with(2..7, DRESS, Some(0.05));
        let picture = b.photo(GHOSTS, &scene, &[(ghost.clone(), 0.5), (last, 1.0)], Rays::None);
        assert!(near(column(&picture, 4), half(DRESS, lit), 2e-3), "{:?}", column(&picture, 4));
        assert!(near(column(&picture, 0), lit, 1e-3) && near(column(&picture, 12), SKIN, 1e-3));
        // two shadows on the floor behind a ghost
        let shaded = Shot::wall(SHADE);
        let picture = b.photo(GHOSTS, &scene, &[(ghost, 0.5), (shaded.clone(), 1.0), (shaded, 1.0)], Rays::None);
        assert!(near(column(&picture, 4), half(DRESS, SHADE), 2e-3), "{:?}", column(&picture, 4));
        assert!((picture[4][3] - 0.3).abs() < 0.01, "nor does it lose its glow: {:?}", picture[4]);
    }

    /// Whatever the poses, each colour lies between two that were drawn: nothing
    /// is burnt out, nothing is darker than its darkest. (Drawn there; or right beside,
    /// for the outline of a ghost, which has the colour of the body it is of.)
    #[test]
    fn no_colour_leaves_the_range_of_those_drawn() {
        let _gpu = crate::test_gpu::lock();
        let mut b = bench!();
        let mut seed = 0x2545_f491_u32;
        let mut next = || {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            seed as f32 / u32::MAX as f32
        };
        for round in 0..24 {
            let mut shot = |scene: Option<&Shot>| {
                let depth: Vec<f32> = (0..COUNT).map(|_| 0.01 + 0.02 * next()).collect();
                let mut s = Shot {
                    color: (0..COUNT).map(|_| [next() * 3.0, next(), next() * 0.2, next()]).collect(),
                    solid: depth.clone(),
                    depth,
                };
                if let Some(scene) = scene {
                    for k in 0..COUNT {
                        // (a pixel in three as in the scene, one a shadow on it)
                        let kind = next();
                        if kind < 0.33 {
                            (s.color[k], s.depth[k], s.solid[k]) = (scene.color[k], scene.depth[k], scene.solid[k]);
                        } else if kind < 0.66 {
                            (s.depth[k], s.solid[k]) = (scene.depth[k], scene.solid[k]);
                        }
                    }
                }
                s
            };
            let scene = shot(None);
            let poses: Vec<_> = (0..5).map(|k| (shot(Some(&scene)), if k == 4 { 1.0 } else { 0.4 })).collect();
            let style = if round % 2 == 0 { SOLID } else { GHOSTS };
            let picture = b.photo(style, &scene, &poses, Rays::None);
            for (k, got) in picture.iter().enumerate() {
                let (x, y, far) = (k as i32 % SIZE.0 as i32, k as i32 / SIZE.0 as i32, i32::from(style == GHOSTS));
                let there = |k: &usize| {
                    let (dx, dy) = (*k as i32 % SIZE.0 as i32 - x, *k as i32 / SIZE.0 as i32 - y);
                    dx.abs().max(dy.abs()) <= far
                };
                let around: Vec<usize> = (0..COUNT).filter(there).collect();
                for (c, got) in got.iter().enumerate() {
                    let colors = |p: &Shot| around.iter().map(|k| p.color[*k][c]).collect::<Vec<_>>();
                    let drawn = poses.iter().flat_map(|(p, _)| colors(p)).chain([scene.color[k][c]]);
                    let (low, high) = drawn.fold((f32::MAX, 0.0f32), |(l, h), v| (l.min(v), h.max(v)));
                    assert!(
                        *got >= low - 2e-3 && *got <= high + 2e-3,
                        "{style:?} {k}.{c}: {got}, {low} to {high}"
                    );
                }
            }
        }
    }

    /// The card was busy and left a frame out: a pose less, that nothing else
    /// would tell.
    #[test]
    fn a_pose_missing_is_told() {
        let _gpu = crate::test_gpu::lock();
        let mut b = bench!();
        let scene = Shot::wall(WALL);
        let pose = scene.with(4..9, SKIN, Some(0.05));
        let what = |id, step, nth, shown| StrobeFrame {
            id,
            step,
            shown,
            style: SOLID,
            nth,
            quick: false,
        };
        let full = StrobeStep::Pose { strength: 1.0 };
        assert!(b.frame(&scene, what(1, StrobeStep::Empty, 0, StrobeShown::Nothing), Rays::None).0);
        assert_eq!(b.frame(&pose, what(1, full, 2, StrobeShown::Final), Rays::None), (false, None));
        // nor does another picture go on with it
        assert!(b.frame(&scene, what(2, StrobeStep::Empty, 0, StrobeShown::Nothing), Rays::None).0);
        assert_eq!(b.frame(&pose, what(3, full, 1, StrobeShown::Final), Rays::None), (false, None));
        // a picture without a pose is none
        assert!(b.frame(&scene, what(4, StrobeStep::Empty, 0, StrobeShown::Nothing), Rays::None).0);
        assert_eq!(
            b.frame(&scene, what(4, StrobeStep::Over, 0, StrobeShown::Final), Rays::None).1,
            None
        );
    }

    /// The video memory was needed elsewhere, or the window has another size: the
    /// picture is gone. The frame shows meanwhile, and says so each time: it is no
    /// picture to keep.
    #[test]
    fn a_picture_let_go_is_told() {
        let _gpu = crate::test_gpu::lock();
        let mut b = bench!();
        let scene = Shot::wall(WALL);
        let live = scene.with(0..16, SHADE, Some(0.05));
        let what = |step, nth, shown| StrobeFrame {
            id: 5,
            step,
            shown,
            style: SOLID,
            nth,
            quick: false,
        };
        let full = StrobeStep::Pose { strength: 1.0 };
        let over = StrobeStep::Over;
        assert!(b.frame(&live, what(over, 0, StrobeShown::Frame), Rays::None).0);
        assert!(b.frame(&live, what(over, 0, StrobeShown::Kept), Rays::None).0);
        b.strobe.release();
        for shot in [&live, &scene, &live] {
            let (whole, picture) = b.frame(shot, what(over, 0, StrobeShown::Kept), Rays::None);
            assert!(!whole, "there is none");
            assert!(near(column(&picture.expect("the frame"), 3), column(&shot.color, 3), 1e-3));
        }
        // the last pose came alone: the picture before it stays
        assert!(b.frame(&live, what(over, 0, StrobeShown::Frame), Rays::None).0);
        let pose = scene.with(1..4, SKIN, Some(0.05));
        let (whole, picture) = b.frame(&pose, what(full, 2, StrobeShown::Whole), Rays::None);
        assert!(!whole && near(column(&picture.expect("the last one"), 2), SHADE, 1e-3));
    }

    /// RLVa's spheres hide what is far, by its depth: through a ghost at a tenth
    /// of its strength they must hide it too.
    #[test]
    fn a_ghost_leaves_the_depth_of_what_shows_through_it() {
        let _gpu = crate::test_gpu::lock();
        let mut b = bench!();
        let scene = Shot::wall(WALL);
        let poses = [
            (scene.with(2..9, DRESS, Some(0.06)), 0.1),
            (scene.with(6..12, SKIN, Some(0.04)), 1.0),
            (scene.with(8..14, DRESS, Some(0.08)), 0.9),
        ];
        b.photo(GHOSTS, &scene, &poses, Rays::None);
        let (_, _, depth) = b.strobe.picture().expect("the photo");
        let depth = depth_of(&b.device, &b.queue, depth);
        for (x, d) in [(0, 0.01), (4, 0.01), (7, 0.04), (10, 0.04), (13, 0.01)] {
            assert_eq!(depth[x], d, "{x}");
        }
    }

    /// The view shows the last picture until the next one is whole.
    #[test]
    fn the_last_picture_is_kept_while_the_next_is_made() {
        let _gpu = crate::test_gpu::lock();
        let mut b = bench!();
        let scene = Shot::wall(WALL);
        let live = scene.with(0..16, SHADE, Some(0.05));
        let pose = |x| scene.with(x..x + 3, SKIN, Some(0.05));
        let frame = |b: &mut Bench, shot: &Shot, id, step, nth, shown| {
            let what = StrobeFrame {
                id,
                step,
                shown,
                style: SOLID,
                nth,
                quick: false,
            };
            b.frame(shot, what, Rays::None)
        };
        let full = StrobeStep::Pose { strength: 1.0 };
        let (over, kept, whole) = (StrobeStep::Over, StrobeShown::Kept, StrobeShown::Whole);
        let shown = |b: &mut Bench, shot: &Shot, id, step, nth, how| {
            let (complete, picture) = frame(b, shot, id, step, nth, how);
            assert!(complete);
            let picture = picture.expect("a picture");
            [2, 6, 10].map(|x| column(&picture, x))
        };
        assert!(near(shown(&mut b, &live, 1, over, 0, StrobeShown::Frame)[0], SHADE, 1e-3));
        for (id, first) in [(1, 1), (2, 5), (3, 9)] {
            let was = shown(&mut b, &live, id, over, 0, kept);
            assert_eq!(shown(&mut b, &scene, id, StrobeStep::Empty, 0, kept), was);
            assert_eq!(shown(&mut b, &pose(first), id, full, 1, kept), was);
            let now = shown(&mut b, &pose(5), id, full, 2, whole);
            assert!(
                near(now[(first as usize - 1) / 4], SKIN, 1e-3) && near(now[1], SKIN, 1e-3),
                "{id}: {now:?}"
            );
            assert_eq!(shown(&mut b, &live, id, over, 2, kept), now);
            // a click on the pose finds it, not the world's own avatar
            b.strobe.seen((Mat4::IDENTITY, FLAT));
            let (depth, size, _) = b.strobe.shown_depth().expect("the picture's");
            assert_eq!(size, SIZE);
            assert_eq!(depth_of(&b.device, &b.queue, depth)[first as usize + 1], 0.05);
        }
        b.strobe.release();
        assert!(b.strobe.picture().is_none() && b.strobe.shown_depth().is_none());
    }

    const FLAT: Curvature = Curvature {
        centre: glam::Vec2::ZERO,
        inv_2r: 0.0,
    };

    fn of(id: u64, step: StrobeStep, nth: u32, shown: StrobeShown) -> StrobeFrame {
        StrobeFrame {
            id,
            step,
            shown,
            style: SOLID,
            nth,
            quick: false,
        }
    }

    /// The camera moves, and the picture shown is still that of its last place until
    /// the next one is whole: a click on it is placed with the camera it was drawn with.
    #[test]
    fn a_click_is_placed_with_the_camera_of_the_picture_shown() {
        let _gpu = crate::test_gpu::lock();
        let mut b = bench!();
        let eye = |x: f32| (Mat4::from_translation(glam::Vec3::X * x), FLAT);
        let (scene, full) = (Shot::wall(WALL), StrobeStep::Pose { strength: 1.0 });
        let pose = scene.with(2..6, SKIN, Some(0.05));
        let mut placed = |shot: &Shot, what: StrobeFrame, x: f32| {
            b.frame(shot, what, Rays::None);
            b.strobe.seen(eye(x));
            b.strobe.shown_depth().map(|(.., camera)| camera)
        };
        assert_eq!(placed(&scene, of(1, StrobeStep::Over, 0, StrobeShown::Frame), 1.0), Some(eye(1.0)));
        assert_eq!(placed(&scene, of(1, StrobeStep::Empty, 0, StrobeShown::Kept), 2.0), Some(eye(1.0)));
        assert_eq!(placed(&pose, of(1, full, 1, StrobeShown::Whole), 2.0), Some(eye(2.0)));
        assert_eq!(placed(&scene, of(2, StrobeStep::Empty, 0, StrobeShown::Kept), 3.0), Some(eye(2.0)));
        assert_eq!(placed(&pose, of(2, full, 1, StrobeShown::Whole), 3.0), Some(eye(3.0)));
    }

    /// A frame the card refused to draw is in no picture: the photo is not saved
    /// without it, and the view's picture is made again.
    #[test]
    fn a_pose_that_was_never_drawn_is_told() {
        let _gpu = crate::test_gpu::lock();
        let mut b = bench!();
        let (scene, full) = (Shot::wall(WALL), StrobeStep::Pose { strength: 1.0 });
        let pose = scene.with(2..6, SKIN, Some(0.05));
        b.frame(&scene, of(1, StrobeStep::Empty, 0, StrobeShown::Nothing), Rays::None);
        b.frame(&pose, of(1, full, 1, StrobeShown::Nothing), Rays::None);
        b.strobe.spoiled();
        let (whole, picture) = b.frame(&pose, of(1, full, 2, StrobeShown::Final), Rays::None);
        assert!(!whole && picture.is_none(), "a pose is missing");
        // (and the next one is whole)
        b.frame(&scene, of(2, StrobeStep::Empty, 0, StrobeShown::Nothing), Rays::None);
        assert!(b.frame(&pose, of(2, full, 1, StrobeShown::Final), Rays::None).0);
    }

    /// The outline of a ghost, mixed with the bright wall behind it by the
    /// anti-aliasing: over an older ghost, the wall must not show between them.
    #[test]
    fn the_edge_of_a_ghost_shows_no_background() {
        let _gpu = crate::test_gpu::lock();
        let mut b = bench!();
        let (wall, arm) = ([0.9, 0.9, 0.9], [0.15, 0.1, 0.1]);
        let scene = Shot::wall(wall);
        let half: [f32; 3] = std::array::from_fn(|k| 0.5 * (arm[k] + wall[k]));
        let dress = scene.with(0..16, DRESS, Some(0.04));
        let arms = scene
            .with(4..5, half, Some(0.06))
            .with(5..10, arm, Some(0.06))
            .with(10..11, half, Some(0.06));
        for strength in [1.0, 0.5] {
            let picture = b.photo(GHOSTS, &scene, &[(dress.clone(), 1.0), (arms.clone(), strength)], Rays::None);
            let over = |share: f32| -> [f32; 3] { std::array::from_fn(|k| DRESS[k] + share * (arm[k] - DRESS[k])) };
            for x in [4, 10] {
                let got = column(&picture, x);
                assert!(near(got, over(0.5 * strength), 0.02), "{strength}, {x}: {got:?}");
            }
            assert!(near(column(&picture, 7), over(strength), 1e-3), "whole in the middle");
        }
    }
}
